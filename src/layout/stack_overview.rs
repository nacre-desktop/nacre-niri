//! Shared stack-column geometry for rendering, pointer selection, and drag targets.

#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::iter;
use std::time::Duration;

use niri_config::WorkspaceReference;
use pangocairo::cairo::{self, ImageSurface};
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::utils::{
    CropRenderElement, Relocate, RelocateRenderElement, RescaleRenderElement,
};
use smithay::backend::renderer::element::{Id, Kind};
use smithay::backend::renderer::gles::GlesTexture;
use smithay::backend::renderer::utils::CommitCounter;
use smithay::backend::renderer::{Color32F, ContextId, Renderer as _};
use smithay::output::Output;
use smithay::utils::{Logical, Point, Rectangle, Size, Transform};

use super::insert_hint_element::{InsertHintElement, InsertHintRenderElement};
use super::monitor::{InsertPosition, MonitorAddWindowTarget};
use super::stacks::{automatic_name, is_automatic_name};
use super::workspace::{Workspace, WorkspaceAddWindowTarget, WorkspaceId, WorkspaceRenderElement};
use super::{
    ActivateWindow, HitType, InteractiveMoveData, InteractiveMoveState, Layout, LayoutElement,
};
use crate::animation::Animation;
use crate::niri_render_elements;
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::shadow::ShadowRenderElement;
use crate::render_helpers::solid_color::{SolidColorBuffer, SolidColorRenderElement};
use crate::render_helpers::texture::{TextureBuffer, TextureRenderElement};
use crate::render_helpers::xray::XrayPos;
use crate::render_helpers::{render_to_texture, RenderCtx, RenderTarget};
use crate::utils::{output_size, round_logical_in_physical, round_logical_in_physical_max1};

const SCRATCHPAD_COLUMN_ID: u64 = u64::MAX;

#[derive(Debug, Default)]
pub(super) struct Overview {
    labels: RefCell<HashMap<(u64, String, u64), TextureBuffer<GlesTexture>>>,
    /// The four sides of the line around each workspace in the overview. One that is
    /// drawn twice has a line for each.
    outlines: RefCell<HashMap<(Output, WorkspaceId, bool), [SolidColorBuffer; 4]>>,
    preview_geometry: RefCell<HashMap<Vec<u64>, Vec<PreviewGeometry>>>,
    prepared_revisions: RefCell<HashMap<WorkspaceId, u64>>,
    textures: RefCell<Vec<PreviewTexture>>,
    drop_hints: RefCell<HashMap<Output, InsertHintElement>>,
    /// Where the buttons and names of the stacks view were drawn last.
    hits: RefCell<HashMap<Output, HitAreas>>,
    active_prewarm_open: RefCell<bool>,
    active_prewarm: RefCell<HashMap<Output, ActivePrewarmState>>,
    #[cfg(test)]
    preparations: Cell<u64>,
    #[cfg(test)]
    texture_builds: Cell<u64>,
    #[cfg(test)]
    active_preparations: Cell<u64>,
    #[cfg(test)]
    active_warm_attempts: Cell<u64>,
    #[cfg(test)]
    active_warm_successes: Cell<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ActivePrewarmKey {
    workspace: WorkspaceId,
    revision: u64,
}

#[derive(Debug, Clone, Copy)]
struct ActivePrewarm {
    workspace: WorkspaceId,
    revision: u64,
}

#[derive(Debug, Default)]
struct ActivePrewarmState {
    identity: Option<(ContextId<GlesTexture>, u64)>,
    attempted: HashSet<ActivePrewarmKey>,
    candidates: Option<Vec<ActivePrewarm>>,
    pending: Option<ActivePrewarm>,
}

#[derive(Debug, Clone, Copy)]
struct PreviewGeometry {
    stack: u64,
    workspace: WorkspaceId,
    is_scratchpad: bool,
    geometry: Rectangle<f64, Logical>,
    zoom: f64,
    copy: bool,
}

niri_render_elements! {
    StackOverviewRenderElement<R> => {
        Workspace = CropRenderElement<RelocateRenderElement<RescaleRenderElement<WorkspaceRenderElement<R>>>>,
        Background = CropRenderElement<RelocateRenderElement<RescaleRenderElement<SolidColorRenderElement>>>,
        Shadow = CropRenderElement<RelocateRenderElement<RescaleRenderElement<ShadowRenderElement>>>,
        Label = PrimaryGpuTextureRenderElement,
        CachedPreview = CropRenderElement<RelocateRenderElement<RescaleRenderElement<PrimaryGpuTextureRenderElement>>>,
        InsertHint = CropRenderElement<InsertHintRenderElement>,
        Outline = SolidColorRenderElement,
    }
}

niri_render_elements! {
    HiddenSnapshotRenderElement<R> => {
        Workspace = WorkspaceRenderElement<R>,
        Background = SolidColorRenderElement,
    }
}

/// The target and renderer are part of identity: output and capture privacy rules must never
/// share snapshots, nor may a texture from one GL context be used in another.
#[derive(Debug, PartialEq)]
struct TextureKey {
    output: Output,
    context: ContextId<GlesTexture>,
    target: RenderTarget,
    workspace: WorkspaceId,
    copy: bool,
    revision: u64,
    scale: f64,
    location: Point<f64, Logical>,
    zoom: f64,
    xray: Option<[(Id, CommitCounter); 2]>,
    xray_geometry: Option<XrayGeometry>,
}

#[derive(Debug, PartialEq)]
struct XrayGeometry {
    backdrop_color: Color32F,
    workspaces: Vec<(Rectangle<f64, Logical>, Color32F)>,
}

#[derive(Debug)]
struct PreviewTexture {
    key: TextureKey,
    buffer: TextureBuffer<GlesTexture>,
}

/// The overview zoomed out until every stack fits (NN0056).
#[derive(Debug)]
pub(super) struct StacksView {
    /// Overview zoom, moving to `zoom_to`.
    zoom: Animation,
    zoom_to: f64,
    /// How far the other stacks still are outside their place, from 1 to 0. They come in from the
    /// sides when the plain overview, which has only the shown stack, zooms out to this view.
    arrival: Animation,
    /// Turning into the plain overview.
    leaving: bool,
    /// The stack shown when the view opened; cancelling returns to it.
    origin: Option<u64>,
    /// Which side a stack exactly opposite the shown one is drawn on. It follows the last
    /// rotation, so that the stack just left stays where it went.
    opposite_left: bool,
    /// Whether the switch being handled comes from a key that is held down.
    held: bool,
    /// The stack being dragged by its name, and where the pointer is.
    drag: Option<StackDrag>,
    /// The name being typed.
    rename: Option<StackRename>,
    /// The stack to delete, when that is asked, and since when.
    deleting: Option<(u64, Duration)>,
}

#[derive(Debug, Clone)]
struct StackDrag {
    stack: u64,
    output: Output,
    pos: Point<f64, Logical>,
}

#[derive(Debug, Clone)]
struct StackRename {
    stack: u64,
    text: String,
    /// Where typing goes, as a byte index into `text`.
    caret: usize,
    /// The old name is still selected, so that typing replaces it.
    selected: bool,
}

/// A button at the bottom of the stacks view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StacksControl {
    Next,
    New,
    Rename,
    Remove,
    RotateScreens,
    Open,
    Back,
    /// The question whether to delete a stack; not a button.
    Question,
    Delete,
    Keep,
}

/// What is under the pointer in the stacks view, other than workspaces and windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StacksHit {
    Control(StacksControl),
    Name(u64),
}

impl StacksHit {
    pub fn name(self) -> Option<u64> {
        match self {
            Self::Name(stack) => Some(stack),
            Self::Control(_) => None,
        }
    }
}

/// A change to the name being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackNameEdit {
    Insert(char),
    Backspace,
    Delete,
    Left,
    Right,
    Home,
    End,
    Commit,
    Cancel,
}

type HitAreas = Vec<(StacksHit, Rectangle<f64, Logical>)>;

/// How a name or a button is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PillStyle {
    /// What a key does, after the key itself.
    Button,
    /// Like the name of the stack in Nacre's bar.
    Name,
    /// Where the dragged stack will go.
    Target,
    /// A name being typed, with the caret before this byte.
    Edit(usize),
    /// A name being typed that the next key replaces.
    EditSelected,
}

/// Where a stack is among the others: a row of dashes under its name, its own one long. Nacre's bar
/// draws the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    index: usize,
    count: usize,
}

impl Place {
    /// As many as there are keys for. With more stacks, those around this one.
    const MAX: usize = 9;
    const SHORT: f64 = 5.;
    const LONG: f64 = 14.;
    const GAP: f64 = 3.;
    const HEIGHT: f64 = 3.;

    /// The dashes, and which of them is the long one.
    fn dashes(self) -> (usize, usize) {
        let count = self.count.min(Self::MAX);
        let first = self.index.saturating_sub(count / 2).min(self.count - count);
        (count, self.index - first)
    }

    fn width(self) -> f64 {
        (self.dashes().0 - 1) as f64 * (Self::SHORT + Self::GAP) + Self::LONG
    }
}

type Rgb = [f64; 3];

fn mix(from: Rgb, to: Rgb, amount: f64) -> Rgb {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * amount)
}

/// WCAG contrast ratio.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let luminance = |color: Rgb| {
        let [r, g, b] = color.map(|c| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Colors of the names and buttons: those in the config, or else made from the color of the focused
/// window's border, which a theme already sets.
#[derive(Debug, Clone, Copy, PartialEq)]
struct PillColors {
    accent: Rgb,
    /// Near black with a hint of the accent.
    dark: Rgb,
    /// Near white with a hint of the accent.
    light: Rgb,
    /// What the pills are filled with, and how opaque.
    background: Rgb,
    opacity: f64,
    /// For names: the accent, lightened until it reads on `background`.
    accent_text: Rgb,
    /// For everything else on `background`.
    ink: Rgb,
}

impl PillColors {
    /// How much of `ink` is over the background under the pointer. The same as in Nacre's bar.
    const HOVER: f64 = 0.06;

    fn new(layout: &niri_config::Layout, names: &niri_config::StackNames) -> Self {
        let color = if layout.border.off {
            layout.focus_ring.active_color
        } else {
            layout.border.active_color
        };
        let accent = [color.r, color.g, color.b].map(|c| f64::from(c).clamp(0., 1.));
        let dark = mix([0.03; 3], accent, 0.08);
        let light = mix([1.; 3], accent, 0.12);
        let rgb = |color: niri_config::Color| {
            [color.r, color.g, color.b].map(|c| f64::from(c).clamp(0., 1.))
        };
        let (background, opacity) = match names.background {
            Some(color) => (rgb(color), f64::from(color.a).clamp(0., 1.)),
            None => (dark, 0.88),
        };
        let mut colors = Self {
            accent,
            dark,
            light,
            background,
            opacity,
            accent_text: accent,
            ink: light,
        };
        colors.ink = colors.text_on(background);
        // Towards white on a dark background, and towards black on a light one.
        let end = if contrast([1.; 3], background) > contrast([0.; 3], background) {
            [1.; 3]
        } else {
            [0.; 3]
        };
        colors.accent_text = names.color.map(rgb).unwrap_or_else(|| {
            (0..=10)
                .map(|step| mix(accent, end, f64::from(step) / 10.))
                .find(|text| contrast(*text, background) >= 6.)
                .unwrap_or(end)
        });
        colors
    }

    /// Whichever of `dark` and `light` reads better on a background, or black or white where the
    /// hint of the accent makes both too weak.
    fn text_on(&self, background: Rgb) -> Rgb {
        let better = |a, b| {
            if contrast(a, background) >= contrast(b, background) {
                a
            } else {
                b
            }
        };
        let tinted = better(self.dark, self.light);
        if contrast(tinted, background) >= 4.5 {
            tinted
        } else {
            better([0.; 3], [1.; 3])
        }
    }
}

impl StacksView {
    pub(super) fn is_animating(&self) -> bool {
        !self.zoom.is_done() || !self.arrival.is_done()
    }
}

const CONTROL_ID: u64 = u64::MAX - 1;
const DRAG_ID: u64 = u64::MAX - 2;
/// Longest name that can be typed here.
const MAX_TYPED_NAME: usize = 40;

const STACKS_CONTROLS: [(StacksControl, &str); 7] = [
    (StacksControl::Next, "← →\u{2002}Browse"),
    (StacksControl::New, "N\u{2002}New"),
    (StacksControl::Rename, "R\u{2002}Rename"),
    (StacksControl::Remove, "Del\u{2002}Delete"),
    (StacksControl::RotateScreens, "S\u{2002}Rotate screens"),
    (StacksControl::Open, "Enter\u{2002}Open"),
    (StacksControl::Back, "Esc\u{2002}Back"),
];
/// These take the place of the others while there is a question.
const DELETE_CONTROLS: [(StacksControl, &str); 2] = [
    (StacksControl::Delete, "Enter\u{2002}Delete"),
    (StacksControl::Keep, "Esc\u{2002}Keep"),
];
/// The second press of a double click must not answer the question that the first one opened.
const ANSWER_DELAY: Duration = Duration::from_millis(500);

/// Space between two stacks in the overview.
const COLUMN_GAP: f64 = 24.;

/// The zoom at which `count` stacks fit across `width` with the active one in the middle. Past five
/// the outer ones stay off-screen until rotated to, so that a preview never gets too small to
/// recognise.
fn stacks_fit_zoom(count: usize, width: f64, normal: f64) -> f64 {
    // At most `COLUMN_GAP`: then a stack coming round the back starts right outside the view.
    const MARGIN: f64 = 24.;
    const SMALLEST: f64 = 0.18;
    let columns = (count / 2 * 2 + 1) as f64;
    let fit = (width - 2. * MARGIN - (columns - 1.) * COLUMN_GAP) / (columns * width.max(1.));
    let normal = normal.clamp(0.0001, 0.75);
    let largest = normal * 0.7;
    fit.clamp(SMALLEST.min(largest), largest)
}

pub(super) struct Preview<'a, W: LayoutElement> {
    pub(super) id: u64,
    pub(super) workspace: &'a Workspace<W>,
    pub(super) geometry: Rectangle<f64, Logical>,
    pub(super) zoom: f64,
    pub(super) is_scratchpad: bool,
    /// See [`ColumnGeometry::copy`].
    pub(super) copy: bool,
}

impl<W: LayoutElement> Layout<W> {
    pub(super) fn stacks_zoom(&self) -> Option<f64> {
        self.stacks_view.as_ref().map(|view| view.zoom.value())
    }

    pub fn stacks_view_is_open(&self) -> bool {
        self.overview_open && self.stacks_view.as_ref().is_some_and(|view| !view.leaving)
    }

    /// Whether the overview draws all stacks, also while it closes.
    pub fn stacks_view_is_shown(&self) -> bool {
        self.stacks_view.is_some()
    }

    fn stacks_zoom_target(&self) -> f64 {
        let normal = self.options.overview.zoom;
        let shown = self.monitors().count();
        let count = (self.stacks.len() + usize::from(self.scratchpad.has_windows()) + 1)
            .saturating_sub(shown)
            .max(1);
        self.monitors()
            .map(|monitor| stacks_fit_zoom(count, output_size(monitor.output()).w, normal))
            .reduce(f64::min)
            .unwrap_or(normal)
    }

    fn animate_stacks_zoom(&self, from: f64, to: f64) -> Animation {
        let config = self.options.animations.overview_open_close.0;
        Animation::new(self.clock.clone(), from, to, 0., config)
    }

    /// Open the overview zoomed out to all stacks, zoom an open overview out to them, or close this
    /// view.
    pub fn toggle_stacks_view(&mut self) {
        if !self.options.layout.stacks.enabled {
            self.toggle_overview();
            return;
        }
        if self.stacks_view_is_open() {
            self.close_overview();
            return;
        }
        self.update_hidden_stack_sizes();
        let to = self.stacks_zoom_target();
        let (from, arrival) = match (&self.stacks_view, &self.overview_progress) {
            (Some(view), _) => (view.zoom.value(), view.arrival.value().max(0.)),
            (None, Some(_)) => (self.plain_overview_zoom(), 1.),
            (None, None) => (to, 0.),
        };
        self.stacks_view = Some(StacksView {
            zoom: self.animate_stacks_zoom(from, to),
            zoom_to: to,
            arrival: self.animate_stacks_zoom(arrival, 0.),
            leaving: false,
            origin: self.active_monitor_ref().and_then(|m| m.stack_id),
            opposite_left: false,
            held: false,
            drag: None,
            rename: None,
            deleting: None,
        });
        if self.overview_open {
            self.stack_overview.clear();
            self.set_monitors_overview_state();
        } else {
            self.open_or_close_overview();
        }
    }

    fn plain_overview_zoom(&self) -> f64 {
        self.options.overview.zoom.clamp(0.0001, 0.75)
    }

    /// Turn the view into the plain overview: the other stacks go out at the sides.
    pub(super) fn leave_stacks_view(&mut self) {
        let Some(view) = &self.stacks_view else {
            return;
        };
        let zoom_to = self.plain_overview_zoom();
        let zoom = self.animate_stacks_zoom(view.zoom.value(), zoom_to);
        let arrival = self.animate_stacks_zoom(view.arrival.value().max(0.), 1.);
        self.stacks_view = Some(StacksView {
            zoom,
            zoom_to,
            arrival,
            leaving: true,
            origin: None,
            opposite_left: view.opposite_left,
            held: false,
            drag: None,
            rename: None,
            deleting: None,
        });
    }

    /// Close the view of all stacks on the stack it was opened from.
    pub fn cancel_stacks_view(&mut self) {
        if !self.stacks_view_is_open() {
            return;
        }
        if let Some(origin) = self.stacks_view.as_ref().and_then(|view| view.origin) {
            self.focus_stack_animated(&niri_config::WorkspaceReference::Id(origin), None);
        }
        self.close_overview();
    }

    /// Drop the view once the overview has closed, and refit it when the number of stacks changes.
    pub(super) fn advance_stacks_view(&mut self) {
        let Some(view) = &self.stacks_view else {
            return;
        };
        let left = view.leaving && !view.is_animating();
        if self.overview_progress.is_none() || left {
            self.stacks_view = None;
            return;
        }
        if view.leaving {
            return;
        }
        let to = self.stacks_zoom_target();
        let refit = self
            .stacks_view
            .as_ref()
            .filter(|view| self.overview_open && (view.zoom_to - to).abs() > 0.0001)
            .map(|view| self.animate_stacks_zoom(view.zoom.value(), to));
        if let (Some(zoom), Some(view)) = (refit, &mut self.stacks_view) {
            view.zoom = zoom;
            view.zoom_to = to;
        }
    }

    /// The button or name drawn at `pos` of the stacks view.
    pub fn stacks_hit(&self, output: &Output, pos: Point<f64, Logical>) -> Option<StacksHit> {
        if !self.stacks_view_is_open() {
            return None;
        }
        let hits = self.stack_overview.hits.borrow();
        let (hit, _) = hits
            .get(output)?
            .iter()
            .find(|(_, area)| area.contains(pos))?;
        let asked = self.stacks_view.as_ref().and_then(|view| view.deleting);
        let just_asked =
            asked.is_some_and(|(_, since)| self.clock.now_unadjusted() < since + ANSWER_DELAY);
        if just_asked {
            return Some(StacksHit::Control(StacksControl::Question));
        }
        Some(*hit)
    }

    /// Ask in the view of all stacks whether to delete one, by default the focused one.
    pub fn ask_to_delete_stack(&mut self, reference: Option<&WorkspaceReference>) -> bool {
        let Some(id) = self.stack_to_change(reference) else {
            return false;
        };
        if !self.can_delete_stack(id) || self.interactive_move.is_some() {
            return false;
        }
        if !self.stacks_view_is_open() {
            self.toggle_stacks_view();
        }
        let now = self.clock.now_unadjusted();
        let Some(view) = &mut self.stacks_view else {
            return false;
        };
        view.rename = None;
        view.drag = None;
        view.deleting = Some((id, now));
        true
    }

    /// The stack that the question is about.
    pub fn stack_to_delete(&self) -> Option<u64> {
        if !self.stacks_view_is_open() {
            return None;
        }
        let (id, _) = self.stacks_view.as_ref()?.deleting?;
        self.can_delete_stack(id).then_some(id)
    }

    /// Take the question away without deleting anything.
    pub fn keep_stack(&mut self) {
        if let Some(view) = &mut self.stacks_view {
            view.deleting = None;
        }
    }

    pub(super) fn delete_question(&self) -> Option<String> {
        let id = self.stack_to_delete()?;
        let name = self.stack_label(id);
        Some(match self.stack_window_count(id) {
            0 => format!("Delete {name}?"),
            1 => format!("Delete {name} and close its window?"),
            count => format!("Delete {name} and close its {count} windows?"),
        })
    }

    /// The stack that a dragged one would trade places with at `pos`.
    fn stack_drop_target(
        &self,
        dragged: u64,
        output: &Output,
        pos: Point<f64, Logical>,
    ) -> Option<u64> {
        let column = self
            .stack_columns(output)
            .into_iter()
            .find(|c| pos.x >= c.bounds.loc.x && pos.x < c.bounds.loc.x + c.bounds.size.w)
            .map(|c| c.id);
        // Anywhere else on another screen means the stack shown there.
        column
            .or_else(|| self.stack_for_output(output))
            .filter(|id| *id != dragged && *id != SCRATCHPAD_COLUMN_ID)
    }

    /// Move the dragged stack to `pos`.
    pub fn stack_drag_to(&mut self, stack: u64, output: Output, pos: Point<f64, Logical>) {
        if !self.stacks_view_is_open() || !self.stacks.iter().any(|s| s.id == stack) {
            return;
        }
        if let Some(view) = &mut self.stacks_view {
            view.drag = Some(StackDrag { stack, output, pos });
        }
    }

    pub fn stack_drag_cancel(&mut self) {
        if let Some(view) = &mut self.stacks_view {
            view.drag = None;
        }
    }

    /// Let go of the dragged stack: it trades places with the one under it.
    pub fn stack_drop(&mut self) -> bool {
        let Some(drag) = self.stacks_view.as_mut().and_then(|view| view.drag.take()) else {
            return false;
        };
        match self.stack_drop_target(drag.stack, &drag.output, drag.pos) {
            Some(target) => self.trade_stacks(drag.stack, target),
            None => false,
        }
    }

    pub fn is_renaming_stack(&self) -> bool {
        self.stacks_view_is_open()
            && self
                .stacks_view
                .as_ref()
                .is_some_and(|view| view.rename.is_some())
    }

    /// Start typing a name for a stack, by default the focused one.
    pub fn start_stack_rename(&mut self, stack: Option<u64>) {
        let stack = stack.or_else(|| self.active_monitor_ref().and_then(|m| m.stack_id));
        let Some(stack) = self.stacks.iter().find(|s| Some(s.id) == stack) else {
            return;
        };
        let text = self.stack_label(stack.id);
        let rename = StackRename {
            stack: stack.id,
            caret: text.len(),
            selected: true,
            text,
        };
        if self.stacks_view_is_open() {
            if let Some(view) = &mut self.stacks_view {
                view.rename = Some(rename);
            }
        }
    }

    pub fn cancel_stack_rename(&mut self) {
        if let Some(view) = &mut self.stacks_view {
            view.rename = None;
        }
    }

    /// Put the caret where the name being typed was pressed. Returns whether it was.
    pub fn place_stack_name_caret(&mut self, output: &Output, pos: Point<f64, Logical>) -> bool {
        let Some(rename) = self.stacks_view.as_ref().and_then(|v| v.rename.as_ref()) else {
            return false;
        };
        let area = self
            .stack_overview
            .hits
            .borrow()
            .get(output)
            .and_then(|hits| {
                let name = StacksHit::Name(rename.stack);
                let names = hits.iter().filter(|(hit, _)| *hit == name);
                names.map(|(_, area)| *area).find(|area| area.contains(pos))
            });
        let Some(area) = area else {
            return false;
        };
        let family = self.options.overview.stack_names.font.as_deref();
        let caret = caret_at(family, &rename.text, pos.x - area.loc.x, area.size.w);
        if let Some(rename) = self.stacks_view.as_mut().and_then(|v| v.rename.as_mut()) {
            rename.caret = caret.unwrap_or(rename.text.len());
            rename.selected = false;
        }
        true
    }

    /// Change the name being typed. Returns whether a stack got a new name.
    pub fn edit_stack_name(&mut self, edit: StackNameEdit) -> bool {
        let Some(rename) = self
            .stacks_view
            .as_mut()
            .and_then(|view| view.rename.as_mut())
        else {
            return false;
        };
        let selected = std::mem::replace(&mut rename.selected, false);
        match edit {
            StackNameEdit::Insert(c) => {
                if selected {
                    rename.text.clear();
                    rename.caret = 0;
                }
                if rename.text.chars().count() < MAX_TYPED_NAME {
                    rename.text.insert(rename.caret, c);
                    rename.caret += c.len_utf8();
                }
                false
            }
            StackNameEdit::Backspace | StackNameEdit::Delete if selected => {
                rename.text.clear();
                rename.caret = 0;
                false
            }
            StackNameEdit::Backspace => {
                if let Some(c) = rename.text[..rename.caret].chars().next_back() {
                    rename.caret -= c.len_utf8();
                    rename.text.remove(rename.caret);
                }
                false
            }
            StackNameEdit::Delete => {
                if rename.caret < rename.text.len() {
                    rename.text.remove(rename.caret);
                }
                false
            }
            // As in a text field, the arrows first leave a selected name at its ends.
            StackNameEdit::Left if !selected => {
                let before = rename.text[..rename.caret].chars().next_back();
                rename.caret -= before.map_or(0, char::len_utf8);
                false
            }
            StackNameEdit::Right if !selected => {
                let after = rename.text[rename.caret..].chars().next();
                rename.caret += after.map_or(0, char::len_utf8);
                false
            }
            StackNameEdit::Left | StackNameEdit::Home => {
                rename.caret = 0;
                false
            }
            StackNameEdit::Right | StackNameEdit::End => {
                rename.caret = rename.text.len();
                false
            }
            StackNameEdit::Cancel => {
                self.cancel_stack_rename();
                false
            }
            StackNameEdit::Commit => {
                let (stack, name) = (rename.stack, rename.text.trim().to_owned());
                let unchanged = name == self.stack_label(stack);
                let name = (!name.is_empty()).then_some(name);
                let made_on_purpose = self.stacks.iter().any(|s| {
                    s.id == stack
                        && s.user_named
                        && s.original_output.is_none()
                        && s.configured_name.is_none()
                });
                let name =
                    name.or_else(|| made_on_purpose.then(|| self.default_stack_name(Some(stack))));
                let reference = niri_config::WorkspaceReference::Id(stack);
                let renamed = !unchanged && self.set_stack_name(&reference, name);
                self.cancel_stack_rename();
                renamed
            }
        }
    }

    /// Mark the next switches as coming from a held key, which turns the carousel evenly.
    pub fn set_stacks_rotation_held(&mut self, held: bool) {
        if let Some(view) = &mut self.stacks_view {
            view.held = held;
        }
    }

    pub(super) fn stacks_rotation_held(&self) -> bool {
        self.stacks_view.as_ref().is_some_and(|view| view.held)
    }

    /// How far the carousel turns to bring `target` to the middle, in the units of a switch offset.
    /// Without a direction it takes the shorter way.
    pub(super) fn stacks_turn_to(
        &self,
        output: &Output,
        target: u64,
        next: Option<bool>,
    ) -> Option<f64> {
        let columns = self.resting_columns(output);
        let active = self.stack_for_output(output)?;
        let center = |id| {
            columns
                .iter()
                .find(|c| c.id == id)
                .map(ColumnGeometry::center)
        };
        let distance = center(target)? - center(active)?;
        let turn = full_turn(&columns);
        let distance = match next {
            Some(true) => distance.rem_euclid(turn),
            Some(false) => distance.rem_euclid(turn) - turn,
            None => nearest_way(distance, turn),
        };
        Some(distance / self.stacks_switch_scale(output))
    }

    /// The same place of the carousel within half a turn of the middle.
    pub(super) fn wrap_stacks_offset(&self, output: &Output, offset: f64) -> f64 {
        if self.stacks_view.is_none() {
            return offset;
        }
        nearest_way(offset, full_turn(&self.resting_columns(output)))
    }

    pub(super) fn note_stacks_rotation(&mut self, offset: f64) {
        if let Some(view) = &mut self.stacks_view {
            if offset != 0. {
                view.opposite_left = offset > 0.;
            }
        }
    }

    /// A stack switch slides by a whole output; between the previews of all stacks it is one
    /// preview's step.
    pub(super) fn stacks_switch_scale(&self, output: &Output) -> f64 {
        if self.stacks_view.is_none() {
            return 1.;
        }
        let width = output_size(output).w.max(1.);
        (width * self.overview_zoom() + COLUMN_GAP) / width
    }

    pub fn overview_prewarm_pending(&self, output: &Output) -> bool {
        self.stack_overview.active_prewarm_pending(output)
    }

    #[cfg(test)]
    pub(crate) fn active_overview_prewarm_candidate_count(&self, output: &Output) -> usize {
        self.stack_overview.active_prewarm_candidate_count(output)
    }

    /// Warm one already-prepared, offscreen adjacent workspace into a throwaway texture.
    /// Rendering uses the regular workspace elements and output target, so imports and GPU draw
    /// paths run before the workspace is revealed. The returned sync point is intentionally
    /// dropped without waiting or reading back.
    pub fn prewarm_overview<R: NiriRenderer>(&self, mut ctx: RenderCtx<R>, output: &Output) {
        if ctx.target != RenderTarget::Output || !self.overview_open {
            return;
        }
        let scale = output.current_scale().fractional_scale();
        let context = ctx.renderer.as_gles_renderer().context_id();
        self.stack_overview
            .observe_active_prewarm_identity(output, context, scale);
        let Some(prewarm) = self.stack_overview.take_active_prewarm(output) else {
            return;
        };
        let Some(monitor) = self.monitor_for_output(output) else {
            return;
        };
        let Some((workspace, geometry)) = monitor
            .workspaces
            .iter()
            .zip(monitor.workspaces_render_geo())
            .find(|(workspace, _)| workspace.id() == prewarm.workspace)
        else {
            return;
        };
        if workspace.overview_revision() != prewarm.revision {
            // A changing client must not turn this finite opening queue into continuous work.
            // Its current buffer will use the normal, correctness-preserving reveal path.
            return;
        }

        let zoom = monitor.overview_zoom();
        // Use the settled overview zoom for scratch resolution while retaining the current
        // geometry/zoom for source positioning during the open animation.
        let preview_scale = scale * self.options.overview.zoom.clamp(0.0001, 0.75);
        let xray_pos = XrayPos::new(geometry.loc, zoom);
        let mut ctx = ctx.as_gles();
        let mut elements: Vec<
            HiddenSnapshotRenderElement<smithay::backend::renderer::gles::GlesRenderer>,
        > = Vec::new();
        workspace.render_floating(ctx.r(), xray_pos, false, &mut |elem| {
            elements.push(elem.into())
        });
        workspace.render_scrolling(ctx.r(), xray_pos, false, &mut |elem| {
            elements.push(elem.into())
        });
        elements.push(workspace.render_background().into());
        let size = workspace
            .view_size()
            .to_physical_precise_ceil(preview_scale);
        #[cfg(test)]
        self.stack_overview
            .active_warm_attempts
            .set(self.stack_overview.active_warm_attempts.get() + 1);
        // A failed prewarm needs no handling: the normal reveal path renders the workspace.
        #[cfg_attr(not(test), allow(unused_variables))]
        let result = render_to_texture(
            ctx.renderer,
            size,
            preview_scale.into(),
            Transform::Normal,
            Fourcc::Abgr8888,
            elements.iter().rev(),
        );
        #[cfg(test)]
        if result.is_ok() {
            self.stack_overview
                .active_warm_successes
                .set(self.stack_overview.active_warm_successes.get() + 1);
        }
    }

    fn scratchpad_preview(&self, output: &Output) -> Option<Preview<'_, W>> {
        if !self.overview_open || !self.scratchpad.has_windows() {
            return None;
        }
        let size = output_size(output);
        let width = (size.w * 0.46).min(720.).max(1.);
        let height = (size.h * 0.32).min(300.).max(1.);
        let bounds = Rectangle::new(
            (size.w - width - 16., size.h - height - 16.).into(),
            Size::from((width, height)),
        );
        let zoom = (width / self.scratchpad.view_size().w.max(1.))
            .min(height / self.scratchpad.view_size().h.max(1.));
        let rendered = Size::from((
            self.scratchpad.view_size().w * zoom,
            self.scratchpad.view_size().h * zoom,
        ));
        let geometry = Rectangle::new(
            bounds.loc + (bounds.size.to_point() - rendered.to_point()).downscale(2.),
            rendered,
        );
        Some(Preview {
            id: SCRATCHPAD_COLUMN_ID,
            workspace: &self.scratchpad,
            geometry,
            zoom,
            is_scratchpad: true,
            copy: false,
        })
    }

    pub(super) fn scratchpad_overview_window_under(
        &self,
        output: &Output,
        pos: Point<f64, Logical>,
    ) -> Option<(&W, HitType)> {
        let preview = self.scratchpad_preview(output)?;
        if !preview.geometry.contains(pos) {
            return None;
        }
        let (window, hit) = preview
            .workspace
            .window_under((pos - preview.geometry.loc).downscale(preview.zoom))?;
        Some((window, hit.to_activate()))
    }

    pub fn render_scratchpad_overview<R: NiriRenderer>(
        &self,
        mut ctx: RenderCtx<R>,
        output: &Output,
        _focus_ring: bool,
        push: &mut dyn FnMut(StackOverviewRenderElement<R>),
    ) {
        if self.stack_overview_is_open() {
            return;
        }
        let Some(preview) = self.scratchpad_preview(output) else {
            return;
        };
        let scale = output.current_scale().fractional_scale();
        let crop = Rectangle::from_size(output_size(output)).to_physical_precise_round(scale);
        let location = preview.geometry.loc.to_physical_precise_round(scale);
        if let Some(label) = self.stack_overview.label(
            ctx.renderer,
            SCRATCHPAD_COLUMN_ID,
            "Scratchpad",
            scale,
            (
                preview.geometry.loc.x,
                (preview.geometry.loc.y - 32.).max(0.),
            )
                .into(),
            preview.geometry.size.w,
        ) {
            push(label.into());
        }
        if let Some(buffer) = self.stack_overview.texture(ctx.r(), output, &preview) {
            let elem = PrimaryGpuTextureRenderElement(TextureRenderElement::from_texture_buffer(
                buffer,
                (0., 0.),
                1.,
                None,
                Some(preview.workspace.view_size()),
                Kind::Unspecified,
            ));
            let elem = RescaleRenderElement::from_element(elem, (0, 0).into(), preview.zoom);
            let elem = RelocateRenderElement::from_element(elem, location, Relocate::Relative);
            if let Some(elem) = CropRenderElement::from_element(elem, scale, crop) {
                push(StackOverviewRenderElement::CachedPreview(elem));
            }
        } else {
            let mut render = |elem| {
                let elem = RescaleRenderElement::from_element(elem, (0, 0).into(), preview.zoom);
                let elem = RelocateRenderElement::from_element(elem, location, Relocate::Relative);
                if let Some(elem) = CropRenderElement::from_element(elem, scale, crop) {
                    push(StackOverviewRenderElement::Workspace(elem));
                }
            };
            let xray_pos = XrayPos::new(preview.geometry.loc, preview.zoom);
            preview
                .workspace
                .render_floating(ctx.r(), xray_pos, false, &mut render);
            preview
                .workspace
                .render_scrolling(ctx.r(), xray_pos, false, &mut render);
            let background = preview.workspace.render_background();
            let background =
                RescaleRenderElement::from_element(background, (0, 0).into(), preview.zoom);
            let background =
                RelocateRenderElement::from_element(background, location, Relocate::Relative);
            if let Some(background) = CropRenderElement::from_element(background, scale, crop) {
                push(StackOverviewRenderElement::Background(background));
            }
        }
        let alpha = self
            .overview_progress
            .as_ref()
            .map_or(1., |p| p.value().clamp(0., 1.)) as f32;
        preview.workspace.render_shadow(ctx.renderer, &mut |elem| {
            let elem = elem.with_alpha(alpha);
            let elem = RescaleRenderElement::from_element(elem, (0, 0).into(), preview.zoom);
            let elem = RelocateRenderElement::from_element(elem, location, Relocate::Relative);
            if let Some(elem) = CropRenderElement::from_element(elem, scale, crop) {
                push(StackOverviewRenderElement::Shadow(elem));
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn stack_overview_cache_counts(&self) -> (u64, u64) {
        (
            self.stack_overview.preparations.get(),
            self.stack_overview.texture_builds.get(),
        )
    }

    #[cfg(test)]
    pub(crate) fn active_overview_prewarm_counts(&self) -> (u64, u64, u64) {
        self.stack_overview.active_prewarm_counts()
    }

    pub fn stack_overview_is_enabled(&self) -> bool {
        self.options.layout.stacks.enabled
    }

    pub fn show_workspace_stack(&mut self, reference: &niri_config::WorkspaceReference) {
        let workspace = match reference {
            niri_config::WorkspaceReference::Id(id) => {
                self.find_workspace_by_id(WorkspaceId::specific(*id))
            }
            niri_config::WorkspaceReference::Name(name) => self.find_workspace_by_name(name),
            niri_config::WorkspaceReference::Index(_) => None,
        };
        let Some((_, workspace)) = workspace else {
            return;
        };
        let workspace = workspace.id();
        let stack = self
            .stacks
            .iter()
            .find(|c| c.workspaces.iter().any(|ws| ws.id() == workspace))
            .map(|c| c.id);
        if let Some(id) = stack {
            self.focus_stack(&niri_config::WorkspaceReference::Id(id));
        }
    }

    pub fn stack_overview_is_open(&self) -> bool {
        self.options.layout.stacks.enabled && self.overview_open
    }

    pub fn stack_overview_has_side_columns(&self, output: &Output) -> bool {
        self.stack_overview_is_open()
            && self.stacks_view.is_some()
            && self.stack_columns(output).len() > 1
    }

    /// The columns without the movement of a switch or of the opening view.
    fn resting_columns(&self, output: &Output) -> Vec<ColumnGeometry> {
        let Some(active) = self.stack_for_output(output) else {
            return Vec::new();
        };
        let size = output_size(output);
        let zoom = self.overview_zoom();
        let scale = output.current_scale().fractional_scale();
        let ids = self
            .stacks
            .iter()
            .map(|stack| stack.id)
            .chain(
                self.scratchpad
                    .has_windows()
                    .then_some(SCRATCHPAD_COLUMN_ID),
            )
            .filter(|id| {
                // The plain overview shows one stack; the others belong to the stacks view.
                *id == active
                    || self.stacks_view.is_some()
                        && !self.monitors().any(|monitor| monitor.stack_id == Some(*id))
            })
            .map(|id| {
                let source_width = if id == active {
                    size.w
                } else if id == SCRATCHPAD_COLUMN_ID {
                    self.scratchpad.view_size().w
                } else {
                    self.stack_workspaces(id)
                        .next()
                        .map_or(size.w, |workspace| workspace.view_size().w)
                };
                let width = Size::<f64, Logical>::from((source_width, 0.))
                    .upscale(zoom)
                    .to_physical_precise_ceil(scale)
                    .to_logical(scale)
                    .w;
                (id, width)
            });
        columns(ids, active, size, scale, self.stacks_view.is_some())
    }

    fn stack_columns(&self, output: &Output) -> Vec<ColumnGeometry> {
        let mut columns = self.resting_columns(output);
        let Some(active) = self.stack_for_output(output) else {
            return columns;
        };
        let size = output_size(output);
        let scale = output.current_scale().fractional_scale();
        if let Some(view) = &self.stacks_view {
            let (offset, turning) = self.monitor_for_output(output).map_or((0., false), |m| {
                (m.stack_switch_offset_x, m.stack_switch_active)
            });
            // Of two stacks, the other one is on both sides: it is the next and the previous one.
            // Any other even number also has one stack opposite the shown one, but at rest it is
            // drawn on one side, and on both only for a turn that keeps going.
            let pair = columns.len() == 2 && columns.iter().all(|c| c.id != SCRATCHPAD_COLUMN_ID);
            let held = self.stack_switch.as_ref().is_some_and(|t| t.held);
            let copies = if pair {
                Some(size.w / 2.)
            } else if !turning {
                None
            } else if columns.len() % 2 == 1 {
                Some((full_turn(&columns) + COLUMN_GAP) / 2. - 1.)
            } else {
                held.then_some(size.w / 2.)
            };
            wrap_columns(
                &mut columns,
                active,
                offset,
                view.opposite_left,
                copies,
                scale,
            );
            let away = size.w / 2. * view.arrival.value().max(0.);
            if let Some(shown) = columns.iter().find(|c| c.id == active).map(|c| c.bounds) {
                for column in columns.iter_mut().filter(|c| c.id != active || c.copy) {
                    let x = &mut column.bounds.loc.x;
                    *x += away.copysign(*x - shown.loc.x);
                    *x = round_logical_in_physical(scale, *x);
                }
            }
        }
        columns
    }

    /// Windows that are on no output but can be seen in a preview. Of several outputs that show a
    /// workspace, only the first counts, so that its windows draw at the rate of one.
    pub fn preview_windows_mut(&mut self, output: &Output) -> impl Iterator<Item = &mut W> + '_ {
        let mut shown = HashSet::new();
        if self.overview_progress.is_some() {
            let visible = |output: &Output| -> HashSet<WorkspaceId> {
                let area = Rectangle::from_size(output_size(output));
                self.stack_previews(output)
                    .into_iter()
                    .filter(|preview| preview.geometry.overlaps(area))
                    .map(|preview| preview.workspace.id())
                    .collect()
            };
            shown = visible(output);
            for other in self.outputs().take_while(|other| *other != output) {
                let earlier = visible(other);
                shown.retain(|id| !earlier.contains(id));
            }
        }
        self.stacks
            .iter_mut()
            .flat_map(|stack| stack.workspaces.iter_mut())
            .chain([&mut self.scratchpad])
            .filter(move |workspace| shown.contains(&workspace.id()))
            .flat_map(|workspace| workspace.windows_mut())
    }

    #[cfg(test)]
    pub(crate) fn stack_centers_for_test(&self, output: &Output) -> Vec<(u64, f64)> {
        let columns = self.stack_columns(output);
        columns.iter().map(|c| (c.id, c.center())).collect()
    }

    pub(super) fn stack_previews(&self, output: &Output) -> Vec<Preview<'_, W>> {
        let size = output_size(output);
        let active = self.stack_for_output(output);
        let columns = self.stack_columns(output);
        let mut key = vec![
            size.w.to_bits(),
            size.h.to_bits(),
            self.overview_zoom().to_bits(),
            output.current_scale().fractional_scale().to_bits(),
        ];
        // The monitor draws the shown stack itself, except for its copy on the other side.
        let skip = |column: &ColumnGeometry| {
            Some(column.id) == active && !column.copy || column.bounds.size.w <= 0.
        };
        for column in &columns {
            if skip(column) {
                continue;
            }
            key.extend([
                column.id,
                column.bounds.loc.x.to_bits(),
                column.bounds.size.w.to_bits(),
            ]);
            let workspaces: Vec<_> = if column.id == SCRATCHPAD_COLUMN_ID {
                vec![&self.scratchpad]
            } else {
                self.stack_workspaces(column.id).collect()
            };
            key.push(workspaces.len() as u64);
            key.push(if column.id == SCRATCHPAD_COLUMN_ID {
                self.scratchpad.id().get()
            } else {
                self.stack_active_workspace(column.id)
                    .map_or(0, WorkspaceId::get)
            });
            for workspace in workspaces {
                key.extend([
                    workspace.id().get(),
                    workspace.view_size().w.to_bits(),
                    workspace.view_size().h.to_bits(),
                ]);
            }
        }
        let cached = self
            .stack_overview
            .preview_geometry
            .borrow()
            .get(&key)
            .cloned();
        let geometries = if let Some(cached) = cached {
            cached
        } else {
            let mut geometries = Vec::new();
            for column in &columns {
                if skip(column) {
                    continue;
                }
                let workspaces: Vec<_> = if column.id == SCRATCHPAD_COLUMN_ID {
                    vec![&self.scratchpad]
                } else {
                    self.stack_workspaces(column.id).collect()
                };
                let active_ws = if column.id == SCRATCHPAD_COLUMN_ID {
                    Some(self.scratchpad.id())
                } else {
                    self.stack_active_workspace(column.id)
                };
                let active_idx = workspaces
                    .iter()
                    .position(|ws| Some(ws.id()) == active_ws)
                    .unwrap_or(0);
                let scale = output.current_scale().fractional_scale();
                let zoom = self.overview_zoom();
                let sizes: Vec<_> = workspaces
                    .iter()
                    .map(|ws| {
                        ws.view_size()
                            .upscale(zoom)
                            .to_physical_precise_ceil(scale)
                            .to_logical(scale)
                    })
                    .collect();
                let heights: Vec<_> = sizes.iter().map(|size| size.h).collect();
                let gaps: Vec<_> = workspaces
                    .iter()
                    .map(|ws| round_logical_in_physical_max1(scale, ws.view_size().h * 0.1 * zoom))
                    .collect();
                let mut positions = vec![0.; workspaces.len()];
                if let Some(height) = heights.get(active_idx) {
                    let static_offset = round_logical_in_physical(scale, (size.h - height) / 2.);
                    if heights.iter().all(|other| *other == *height)
                        && gaps.iter().all(|gap| *gap == gaps[active_idx])
                    {
                        // Match Monitor::workspaces_render_geo_at: round the initial stack
                        // offset and each workspace offset in physical pixels independently.
                        let step = height + gaps[active_idx];
                        let first_y = round_logical_in_physical(scale, -(active_idx as f64) * step);
                        for (idx, position) in positions.iter_mut().enumerate() {
                            *position =
                                round_logical_in_physical(scale, first_y + idx as f64 * step)
                                    + static_offset;
                        }
                    } else {
                        positions[active_idx] = static_offset;
                        for idx in active_idx + 1..workspaces.len() {
                            positions[idx] = positions[idx - 1] + heights[idx - 1] + gaps[idx - 1];
                        }
                        for idx in (0..active_idx).rev() {
                            positions[idx] = positions[idx + 1] - heights[idx] - gaps[idx];
                        }
                    }
                }
                for (idx, workspace) in workspaces.into_iter().enumerate() {
                    geometries.push(PreviewGeometry {
                        stack: column.id,
                        workspace: workspace.id(),
                        is_scratchpad: column.id == SCRATCHPAD_COLUMN_ID,
                        copy: column.copy,
                        geometry: Rectangle::new(
                            (
                                column.bounds.loc.x + (column.bounds.size.w - sizes[idx].w) / 2.,
                                positions[idx],
                            )
                                .into(),
                            sizes[idx],
                        ),
                        zoom,
                    });
                }
            }
            let mut cache = self.stack_overview.preview_geometry.borrow_mut();
            if cache.len() > 64 {
                cache.clear();
            }
            cache.insert(key, geometries.clone());
            geometries
        };
        let mut previews = Vec::new();
        for geometry in geometries {
            let workspace = if geometry.is_scratchpad {
                Some(&self.scratchpad)
            } else {
                self.stack_workspaces(geometry.stack)
                    .find(|workspace| workspace.id() == geometry.workspace)
            };
            if let Some(workspace) = workspace {
                previews.push(Preview {
                    id: geometry.stack,
                    workspace,
                    geometry: geometry.geometry,
                    zoom: geometry.zoom,
                    is_scratchpad: geometry.is_scratchpad,
                    copy: geometry.copy,
                });
            }
        }
        previews
    }

    #[cfg(test)]
    pub(crate) fn overview_workspace_geometries_for_test(
        &self,
        output: &Output,
    ) -> (
        Vec<Rectangle<f64, Logical>>,
        Vec<(Rectangle<f64, Logical>, Size<f64, Logical>, f64)>,
    ) {
        let native = self
            .monitor_for_output(output)
            .map(|monitor| monitor.workspaces_render_geo().collect())
            .unwrap_or_default();
        let side = self
            .stack_previews(output)
            .into_iter()
            .map(|preview| {
                (
                    preview.geometry,
                    preview.workspace.view_size(),
                    preview.zoom,
                )
            })
            .collect();
        (native, side)
    }

    pub(super) fn stack_workspace_under(
        &self,
        output: &Output,
        pos: Point<f64, Logical>,
        extended: bool,
    ) -> Option<&Workspace<W>> {
        let columns = self.stack_columns(output);
        let active_column_contains = columns.len() <= 1
            || columns
                .first()
                .is_some_and(|column| column.bounds.contains(pos));
        if let Some(workspace) = self.monitor_for_output(output).and_then(|monitor| {
            active_column_contains
                .then(|| monitor.workspace_under(pos))
                .flatten()
                .map(|(workspace, _)| workspace)
        }) {
            return Some(workspace);
        }
        if (16. ..56.).contains(&pos.y) {
            if let Some(column) = self
                .stack_columns(output)
                .into_iter()
                .find(|c| c.bounds.contains(pos))
            {
                let active = if column.id == SCRATCHPAD_COLUMN_ID {
                    Some(self.scratchpad.id())
                } else {
                    self.stack_active_workspace(column.id)
                };
                return self
                    .stack_workspaces(column.id)
                    .find(|ws| Some(ws.id()) == active)
                    .or_else(|| (column.id == SCRATCHPAD_COLUMN_ID).then_some(&self.scratchpad));
            }
        }
        let previews = self.stack_previews(output);
        previews
            .into_iter()
            .find(|p| {
                let mut bounds = p.geometry;
                if extended {
                    bounds.loc.x -= 12.;
                    bounds.size.w += 24.;
                }
                bounds.contains(pos)
            })
            .map(|p| p.workspace)
    }

    pub(super) fn stack_window_under(
        &self,
        output: &Output,
        pos: Point<f64, Logical>,
    ) -> Option<(&W, HitType)> {
        if let Some(preview) = self
            .stack_previews(output)
            .into_iter()
            .find(|p| p.geometry.contains(pos))
        {
            let (window, hit) = preview
                .workspace
                .window_under((pos - preview.geometry.loc).downscale(preview.zoom))?;
            return Some((window, hit.to_activate()));
        }
        let columns = self.stack_columns(output);
        // Stock niri resolves the active workspace over the full output width. Keep that
        // behavior when there are no side columns. With side columns, reserve their horizontal
        // lanes so the active monitor's full-width workspace hit test cannot steal their input.
        let active_column_contains = columns.len() <= 1
            || columns
                .first()
                .is_some_and(|column| column.bounds.contains(pos));
        if !active_column_contains {
            return None;
        }
        self.monitor_for_output(output)
            .and_then(|monitor| monitor.window_under(pos))
    }

    pub(super) fn stack_window_preview(
        &self,
        output: &Output,
        window: &W::Id,
    ) -> Option<(&Workspace<W>, Rectangle<f64, Logical>, f64)> {
        if let Some((workspace, geometry, zoom)) =
            self.monitor_for_output(output).and_then(|monitor| {
                monitor
                    .workspaces_with_render_geo()
                    .find(|(workspace, _)| workspace.has_window(window))
                    .map(|(workspace, geometry)| (workspace, geometry, monitor.overview_zoom()))
            })
        {
            return Some((workspace, geometry, zoom));
        }
        self.stack_previews(output)
            .into_iter()
            .find(|p| p.workspace.has_window(window))
            .map(|p| (p.workspace, p.geometry, p.zoom))
    }

    pub(super) fn drop_in_stack(
        &mut self,
        mut moving: InteractiveMoveData<W>,
    ) -> Option<InteractiveMoveData<W>> {
        let pos = moving.pointer_pos_within_output;
        let previews = self.stack_previews(&moving.output);
        let Some(index) = preview_drop_target(&previews, pos) else {
            return Some(moving);
        };
        let preview = &previews[index];
        let id = preview.id;
        let workspace_id = preview.workspace.id();
        let local = (pos - preview.geometry.loc).downscale(preview.zoom);
        let position = if moving.is_floating {
            InsertPosition::Floating
        } else {
            preview.workspace.scrolling_insert_position(local)
        };
        if moving.is_floating {
            moving.tile.floating_pos = Some(preview.workspace.floating_logical_to_size_frac(local));
            if let Some(size) = moving.tile.window().expected_size() {
                moving.tile.floating_window_size = Some(size);
            }
        }
        moving.tile.window().output_leave(&moving.output);
        let shown = self.monitors().any(|m| m.stack_id == Some(id));
        if shown {
            let mon = self
                .monitors_mut()
                .find(|m| m.stack_id == Some(id))
                .unwrap();
            let idx = mon
                .workspaces
                .iter()
                .position(|ws| ws.id() == workspace_id)
                .unwrap();
            match position {
                InsertPosition::InColumn(col, tile) => {
                    mon.add_tile_to_column(idx, col, Some(tile), moving.tile, true, false)
                }
                other => mon.add_tile(
                    moving.tile,
                    MonitorAddWindowTarget::Workspace {
                        id: workspace_id,
                        column_idx: match other {
                            InsertPosition::NewColumn(col) => Some(col),
                            _ => None,
                        },
                    },
                    ActivateWindow::No,
                    false,
                    moving.width,
                    moving.is_full_width,
                    moving.is_floating,
                ),
            }
        } else {
            let stack = self.stacks.iter_mut().find(|c| c.id == id).unwrap();
            let ws = stack
                .workspaces
                .iter_mut()
                .find(|ws| ws.id() == workspace_id)
                .unwrap();
            match position {
                InsertPosition::InColumn(col, tile) => {
                    ws.add_tile_to_column(col, Some(tile), moving.tile, false)
                }
                other => ws.add_tile(
                    moving.tile,
                    match other {
                        InsertPosition::NewColumn(col) => {
                            WorkspaceAddWindowTarget::NewColumnAt(col)
                        }
                        _ => WorkspaceAddWindowTarget::Auto,
                    },
                    ActivateWindow::No,
                    moving.width,
                    moving.is_full_width,
                    moving.is_floating,
                ),
            }
            ws.refresh(false, false);
        }
        self.clean_up_stacks();
        None
    }

    /// Select a workspace by identity so a click in another stack cannot resolve against
    /// the current monitor's unrelated workspace index.
    pub fn select_overview_workspace(&mut self, output: &Output, workspace: WorkspaceId) {
        self.focus_output(output);
        if self.stack_overview_is_open() {
            let stack = self
                .stacks
                .iter()
                .find(|c| self.stack_workspaces(c.id).any(|ws| ws.id() == workspace))
                .map(|c| c.id);
            if let Some(id) = stack {
                let reference = niri_config::WorkspaceReference::Id(id);
                if self.stacks_view_is_open() {
                    self.focus_stack_animated(&reference, None);
                } else {
                    self.focus_stack(&reference);
                }
            }
        }
        if let Some(idx) = self
            .monitor_for_output(output)
            .and_then(|m| m.workspaces.iter().position(|ws| ws.id() == workspace))
        {
            self.toggle_overview_to_workspace(idx);
        }
    }

    pub fn render_stack_overview<R: NiriRenderer>(
        &self,
        mut ctx: RenderCtx<R>,
        output: &Output,
        _focus_ring: bool,
        pointer: Option<Point<f64, Logical>>,
        push: &mut dyn FnMut(StackOverviewRenderElement<R>),
    ) {
        let scale = output.current_scale().fractional_scale();
        let crop = Rectangle::from_size(output_size(output)).to_physical_precise_round(scale);
        let active = self.stack_for_output(output);
        let columns = self.stack_columns(output);
        let previews = self.stack_previews(output);
        let stacks_view = self.stacks_view.is_some();
        let alpha = self
            .overview_progress
            .as_ref()
            .map_or(1., |progress| progress.value().clamp(0., 1.)) as f32;
        // The plain overview has no names and buttons: they fade on the way from and to it.
        let arrival = self.stacks_view.as_ref().map(|v| v.arrival.value());
        let label_alpha = alpha * (1. - arrival.unwrap_or(0.).clamp(0., 1.)) as f32;
        let shown_top = self
            .monitor_for_output(output)
            .and_then(|monitor| monitor.workspaces_render_geo().next())
            .map(|geo| geo.loc.y);
        // In the view of all stacks a name sits right above its stack.
        let name_center = |column: &ColumnGeometry| {
            let top = if active == Some(column.id) {
                shown_top
            } else {
                previews
                    .iter()
                    .filter(|preview| preview.id == column.id)
                    .map(|preview| preview.geometry.loc.y)
                    .reduce(f64::min)
            };
            let y = (top.unwrap_or(0.) - 32.).max(32.);
            Point::from((column.bounds.loc.x + column.bounds.size.w / 2., y))
        };
        let mut hits = Vec::new();
        let names = &self.options.overview.stack_names;
        let colors = PillColors::new(&self.options.layout, names);
        let font = names.font.as_deref();
        let (drag, rename) = self.stacks_view.as_ref().map_or((None, None), |view| {
            (view.drag.as_ref(), view.rename.as_ref())
        });
        // The same while a stack is dragged over another screen, to show that both change.
        let target = drag.and_then(|d| self.stack_drop_target(d.stack, &d.output, d.pos));
        if let Some(drag) = drag.filter(|drag| drag.output == *output) {
            // Drawn first, so above everything else.
            if let Some(pill) = self.stack_overview.pill(
                ctx.renderer,
                DRAG_ID,
                &self.stack_label(drag.stack),
                scale,
                output_size(output).w - 32.,
                PillStyle::Name,
                true,
                self.stack_place(drag.stack),
                &colors,
                font,
            ) {
                push(place_pill(pill, scale, drag.pos, label_alpha).0.into());
            }
        }
        // A dragged name covers what is under the pointer.
        let pointer = pointer.filter(|_| drag.is_none() && self.stacks_view_is_open());
        if stacks_view {
            let size = output_size(output);
            let screens = self.monitors().count();
            let mut buttons = Vec::new();
            let question = self.delete_question();
            let can_delete = active.is_some_and(|id| self.can_delete_stack(id));
            let controls: Vec<(StacksControl, &str)> = match &question {
                Some(question) => iter::once((StacksControl::Question, question.as_str()))
                    .chain(DELETE_CONTROLS)
                    .collect(),
                None => STACKS_CONTROLS
                    .into_iter()
                    .filter(|(control, _)| match control {
                        // Only with something to rotate.
                        StacksControl::RotateScreens => screens > 1,
                        StacksControl::Remove => can_delete,
                        _ => true,
                    })
                    .collect(),
            };
            for (control, text) in controls {
                let id = CONTROL_ID - 16 - control as u64;
                let style = if control == StacksControl::Question {
                    PillStyle::Target
                } else {
                    PillStyle::Button
                };
                let pill = move |renderer: &mut R, hovered| {
                    self.stack_overview.pill(
                        renderer,
                        id,
                        text,
                        scale,
                        size.w - 32.,
                        style,
                        hovered,
                        None,
                        &colors,
                        font,
                    )
                };
                if let Some(plain) = pill(ctx.renderer, false) {
                    buttons.push((control, plain, pill));
                }
            }
            const GAP: f64 = 8.;
            let width = |pill: &TextureBuffer<GlesTexture>| pill.logical_size().w;
            let total = buttons
                .iter()
                .map(|(_, plain, _)| width(plain) + GAP)
                .sum::<f64>()
                - GAP;
            let mut x = ((size.w - total) / 2.).max(16.);
            for (control, plain, pill) in buttons {
                let center = Point::from((x + width(&plain) / 2., size.h - 40.));
                x += width(&plain) + GAP;
                let (mut elem, area) = place_pill(plain, scale, center, label_alpha);
                if control != StacksControl::Question
                    && pointer.is_some_and(|pointer| area.contains(pointer))
                {
                    if let Some(hovered) = pill(ctx.renderer, true) {
                        elem = place_pill(hovered, scale, center, label_alpha).0;
                    }
                }
                hits.push((StacksHit::Control(control), area));
                push(elem.into());
            }
        }
        for (stack, column) in self.stacks.iter().flat_map(|stack| {
            columns
                .iter()
                .filter(|column| column.id == stack.id)
                .map(move |column| (stack, column))
        }) {
            if stacks_view {
                let rename = rename.filter(|rename| rename.stack == stack.id);
                let (name, style) = match rename {
                    Some(rename) if rename.selected => {
                        (rename.text.clone(), PillStyle::EditSelected)
                    }
                    Some(rename) => (rename.text.clone(), PillStyle::Edit(rename.caret)),
                    None if target == Some(stack.id) => {
                        (self.stack_label(stack.id), PillStyle::Target)
                    }
                    None => (self.stack_label(stack.id), PillStyle::Name),
                };
                // Two drawings of a name are two elements, which need an id each.
                let id = stack.id | u64::from(column.copy) << 62;
                let pill = |renderer: &mut R, hovered| {
                    self.stack_overview.pill(
                        renderer,
                        id,
                        &name,
                        scale,
                        column.bounds.size.w,
                        style,
                        hovered,
                        self.stack_place(stack.id),
                        &colors,
                        font,
                    )
                };
                if let Some(plain) = pill(ctx.renderer, false) {
                    let center = name_center(column);
                    let (mut elem, area) = place_pill(plain, scale, center, label_alpha);
                    if style == PillStyle::Name
                        && pointer.is_some_and(|pointer| area.contains(pointer))
                    {
                        if let Some(hovered) = pill(ctx.renderer, true) {
                            elem = place_pill(hovered, scale, center, label_alpha).0;
                        }
                    }
                    hits.push((StacksHit::Name(stack.id), area));
                    push(elem.into());
                }
                continue;
            }
            let name = self.stack_label(stack.id);
            let text = if active == Some(stack.id) {
                format!("● {name}")
            } else {
                name
            };
            if let Some(label) = self.stack_overview.label(
                ctx.renderer,
                stack.id,
                &text,
                scale,
                (column.bounds.loc.x, 24.).into(),
                column.bounds.size.w,
            ) {
                push(label.into());
            }
        }
        for column in columns
            .iter()
            .filter(|column| column.id == SCRATCHPAD_COLUMN_ID)
        {
            let label = if stacks_view {
                self.stack_overview
                    .pill(
                        ctx.renderer,
                        SCRATCHPAD_COLUMN_ID,
                        "Scratchpad",
                        scale,
                        column.bounds.size.w,
                        PillStyle::Name,
                        false,
                        None,
                        &colors,
                        font,
                    )
                    .map(|pill| place_pill(pill, scale, name_center(column), label_alpha).0)
            } else {
                self.stack_overview.label(
                    ctx.renderer,
                    SCRATCHPAD_COLUMN_ID,
                    "Scratchpad",
                    scale,
                    (column.bounds.loc.x, 24.).into(),
                    column.bounds.size.w,
                )
            };
            if let Some(label) = label {
                push(label.into());
            }
        }
        self.stack_overview
            .hits
            .borrow_mut()
            .insert(output.clone(), hits);
        // The same lines in the plain overview and in the view of all stacks.
        {
            let on_screen = |area: &Rectangle<f64, Logical>| {
                area.overlaps(Rectangle::from_size(output_size(output)))
            };
            let color = |[r, g, b]: Rgb, a: f32| {
                Color32F::from([r as f32 * a, g as f32 * a, b as f32 * a, a])
            };
            let mut drawn = HashSet::new();
            let mut outline = |workspace: &Workspace<W>, copy, loc, zoom: f64, color| {
                // The size it is drawn at; the space kept for it is rounded up.
                let area = Rectangle::new(loc, workspace.view_size().upscale(zoom));
                if on_screen(&area) {
                    drawn.insert((workspace.id(), copy));
                    let key = (output.clone(), workspace.id(), copy);
                    self.stack_overview.outline(key, area, color, alpha, push);
                }
            };
            // The accent for the shown stack, strongest around the workspace it would open.
            if let Some(monitor) = self.monitor_for_output(output) {
                let current = monitor.active_workspace_ref().id();
                let zoom = monitor.overview_zoom();
                for (workspace, area) in monitor.workspaces_with_render_geo() {
                    let strength = if workspace.id() == current { 1. } else { 0.5 };
                    outline(
                        workspace,
                        false,
                        area.loc,
                        zoom,
                        color(colors.accent, strength),
                    );
                }
            }
            for preview in &previews {
                let faint = color(colors.light, 0.3);
                outline(
                    preview.workspace,
                    preview.copy,
                    preview.geometry.loc,
                    preview.zoom,
                    faint,
                );
            }
            self.stack_overview
                .outlines
                .borrow_mut()
                .retain(|(other, id, copy), _| other != output || drawn.contains(&(*id, *copy)));
        }
        // The stack currently shown on this output uses the monitor's normal render path so
        // its windows, workspace layers, shadows, hover behavior, and animation share one
        // transform. The previews are the side columns only.
        for preview in previews {
            // Invisible rows need neither render-element traversal nor GPU allocation.
            if preview
                .geometry
                .intersection(Rectangle::from_size(output_size(output)))
                .is_none()
            {
                continue;
            }
            let location = preview.geometry.loc.to_physical_precise_round(scale);
            let xray_pos = XrayPos::new(preview.geometry.loc, preview.zoom);
            if let Some(buffer) = self.stack_overview.texture(ctx.r(), output, &preview) {
                let elem =
                    PrimaryGpuTextureRenderElement(TextureRenderElement::from_texture_buffer(
                        buffer,
                        (0., 0.),
                        1.,
                        None,
                        Some(preview.workspace.view_size()),
                        Kind::Unspecified,
                    ));
                let elem = RescaleRenderElement::from_element(elem, (0, 0).into(), preview.zoom);
                let elem = RelocateRenderElement::from_element(elem, location, Relocate::Relative);
                if let Some(elem) = CropRenderElement::from_element(elem, scale, crop) {
                    push(StackOverviewRenderElement::CachedPreview(elem));
                }
            } else {
                // Allocation/render failure preserves a correct native rendering path.
                let mut render = |elem| {
                    let elem =
                        RescaleRenderElement::from_element(elem, (0, 0).into(), preview.zoom);
                    let elem =
                        RelocateRenderElement::from_element(elem, location, Relocate::Relative);
                    if let Some(elem) = CropRenderElement::from_element(elem, scale, crop) {
                        push(StackOverviewRenderElement::Workspace(elem));
                    }
                };
                preview
                    .workspace
                    .render_floating(ctx.r(), xray_pos, false, &mut render);
                preview
                    .workspace
                    .render_scrolling(ctx.r(), xray_pos, false, &mut render);
                let background = preview.workspace.render_background();
                let background =
                    RescaleRenderElement::from_element(background, (0, 0).into(), preview.zoom);
                let background =
                    RelocateRenderElement::from_element(background, location, Relocate::Relative);
                if let Some(background) = CropRenderElement::from_element(background, scale, crop) {
                    push(StackOverviewRenderElement::Background(background));
                }
            }
            let alpha =
                self.overview_progress
                    .as_ref()
                    .map_or(1., |progress| progress.value().clamp(0., 1.)) as f32;
            preview.workspace.render_shadow(ctx.renderer, &mut |elem| {
                let elem = elem.with_alpha(alpha);
                let elem = RescaleRenderElement::from_element(elem, (0, 0).into(), preview.zoom);
                let elem = RelocateRenderElement::from_element(elem, location, Relocate::Relative);
                if let Some(elem) = CropRenderElement::from_element(elem, scale, crop) {
                    push(StackOverviewRenderElement::Shadow(elem));
                }
            });
        }
        self.render_stack_drop_hint(ctx.renderer, output, push);
    }

    /// The stack's name, or its place for one without a name of its own.
    pub(super) fn stack_label(&self, id: u64) -> String {
        let Some(index) = self.stacks.iter().position(|stack| stack.id == id) else {
            return String::new();
        };
        let name = self.stacks[index].name.clone();
        name.filter(|name| !is_automatic_name(name))
            .unwrap_or_else(|| automatic_name(index))
    }

    /// The stack's place for the dashes under its name, which say nothing with a single stack.
    fn stack_place(&self, id: u64) -> Option<Place> {
        let index = self.stacks.iter().position(|stack| stack.id == id)?;
        (self.stacks.len() > 1).then_some(Place {
            index,
            count: self.stacks.len(),
        })
    }

    fn render_stack_drop_hint<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        output: &Output,
        push: &mut dyn FnMut(StackOverviewRenderElement<R>),
    ) {
        let Some(InteractiveMoveState::Moving(moving)) = &self.interactive_move else {
            return;
        };
        if moving.output != *output || self.options.layout.insert_hint.off {
            return;
        }
        let pos = moving.pointer_pos_within_output;
        let previews = self.stack_previews(output);
        let Some(index) = preview_drop_target(&previews, pos) else {
            return;
        };
        let preview = &previews[index];
        let local = (pos - preview.geometry.loc).downscale(preview.zoom);
        let position = if moving.is_floating {
            InsertPosition::Floating
        } else {
            preview.workspace.scrolling_insert_position(local)
        };
        let Some(area) = preview.workspace.insert_hint_area(position) else {
            return;
        };
        let scale = output.current_scale().fractional_scale();
        let transformed_area = Rectangle::new(
            preview.geometry.loc + area.loc.upscale(preview.zoom),
            area.size.upscale(preview.zoom),
        )
        .to_physical_precise_round(scale)
        .to_logical(scale);
        let transformed_view = Rectangle::new(
            preview.geometry.loc - transformed_area.loc,
            preview.workspace.view_size().upscale(preview.zoom),
        );
        let border_width = moving.tile.effective_border_width().unwrap_or(0.);
        let source_radius = moving
            .tile
            .window()
            .geometry_corner_radius()
            .expanded_by(border_width as f32);
        let radius = niri_config::CornerRadius {
            top_left: source_radius.top_left * preview.zoom as f32,
            top_right: source_radius.top_right * preview.zoom as f32,
            bottom_right: source_radius.bottom_right * preview.zoom as f32,
            bottom_left: source_radius.bottom_left * preview.zoom as f32,
        };
        let mut hint_cache = self.stack_overview.drop_hints.borrow_mut();
        let hint = hint_cache
            .entry(output.clone())
            .or_insert_with(|| InsertHintElement::new(self.options.layout.insert_hint));
        hint.update_config(self.options.layout.insert_hint);
        hint.update_render_elements(transformed_area.size, transformed_view, radius, scale);
        let crop = preview
            .geometry
            .intersection(Rectangle::from_size(output_size(output)))
            .map(|geometry| geometry.to_physical_precise_round(scale));
        hint.render(renderer, transformed_area.loc, &mut |elem| {
            if let Some(elem) =
                crop.and_then(|crop| CropRenderElement::from_element(elem, scale, crop))
            {
                push(StackOverviewRenderElement::InsertHint(elem));
            }
        });
    }
}

/// Space beside the text of a pill.
const PILL_PADDING: f64 = 14.;

fn pill_font(family: Option<&str>, scale: f64, name: bool) -> pango::FontDescription {
    let mut font = pango::FontDescription::from_string(LABEL_FONT);
    if let Some(family) = family {
        font.set_family(&format!("{family}, sans"));
    }
    font.set_absolute_size(15. * scale * pango::SCALE as f64);
    if name {
        font.set_weight(pango::Weight::Medium);
    }
    font
}

/// The byte in a name being typed that is closest to `x` in a pill of this width.
fn caret_at(family: Option<&str>, text: &str, x: f64, width: f64) -> Option<usize> {
    let surface = ImageSurface::create(cairo::Format::ARgb32, 1, 1).ok()?;
    let layout = pangocairo::functions::create_layout(&cairo::Context::new(&surface).ok()?);
    layout.set_font_description(Some(&pill_font(family, 1., true)));
    layout.set_single_paragraph_mode(true);
    layout.set_text(text);
    let start = ((width - f64::from(layout.pixel_size().0)) / 2.).max(PILL_PADDING);
    let (_, index, trailing) =
        layout.xy_to_index(((x - start) * f64::from(pango::SCALE)) as i32, 0);
    let index = index as usize;
    let inside = text.get(index..)?.chars().take(trailing as usize);
    Some(index + inside.map(char::len_utf8).sum::<usize>())
}

/// Nacre's font, then the system's.
const LABEL_FONT: &str = "Commissioner, IBM Plex Sans, sans 15";

/// Between a key and what it does.
const KEY_GAP: char = '\u{2002}';

/// Draw a pill around `center`, and tell which area it covers.
fn place_pill(
    pill: TextureBuffer<GlesTexture>,
    scale: f64,
    center: Point<f64, Logical>,
    alpha: f32,
) -> (PrimaryGpuTextureRenderElement, Rectangle<f64, Logical>) {
    let size = pill.logical_size();
    let location = Point::from((
        round_logical_in_physical(scale, center.x - size.w / 2.),
        round_logical_in_physical(scale, center.y - size.h / 2.),
    ));
    let elem = PrimaryGpuTextureRenderElement(TextureRenderElement::from_texture_buffer(
        pill,
        location,
        alpha,
        None,
        None,
        Kind::Unspecified,
    ));
    (elem, Rectangle::new(location, size))
}

fn preview_drop_target<W: LayoutElement>(
    previews: &[Preview<'_, W>],
    pos: Point<f64, Logical>,
) -> Option<usize> {
    preview_drop_target_geometry(
        previews
            .iter()
            .enumerate()
            .map(|(index, preview)| (index, preview.is_scratchpad, preview.geometry)),
        pos,
    )
}

fn preview_drop_target_geometry(
    previews: impl Iterator<Item = (usize, bool, Rectangle<f64, Logical>)>,
    pos: Point<f64, Logical>,
) -> Option<usize> {
    previews
        .filter_map(|(index, is_scratchpad, geometry)| {
            (!is_scratchpad && pos.x >= geometry.loc.x && pos.x < geometry.loc.x + geometry.size.w)
                .then_some((index, geometry))
        })
        .min_by(|(_, a), (_, b)| {
            let distance = |geometry: &Rectangle<f64, Logical>| {
                (pos.y - geometry.loc.y - geometry.size.h / 2.).abs()
            };
            distance(a).total_cmp(&distance(b))
        })
        .map(|(index, _)| index)
}

impl<W: LayoutElement> Layout<W> {
    pub(super) fn has_stack_drop_target(&self, output: &Output, pos: Point<f64, Logical>) -> bool {
        let previews = self.stack_previews(output);
        preview_drop_target(&previews, pos).is_some()
    }
}

impl Overview {
    pub(super) fn observe_active_prewarm_open(&self, open: bool) {
        let mut was_open = self.active_prewarm_open.borrow_mut();
        if !open || !*was_open {
            self.active_prewarm.borrow_mut().clear();
        }
        *was_open = open;
    }

    pub(super) fn schedule_active_prewarm(
        &self,
        output: &Output,
        candidates: Vec<(WorkspaceId, u64)>,
    ) -> Option<WorkspaceId> {
        let mut all = self.active_prewarm.borrow_mut();
        let state = all.entry(output.clone()).or_default();
        if state.pending.is_some() {
            return None;
        }
        let candidates = candidates
            .into_iter()
            .map(|(workspace, revision)| ActivePrewarm {
                workspace,
                revision,
            })
            .collect::<Vec<_>>();
        state.candidates.get_or_insert(candidates);
        let candidate = state
            .candidates
            .as_ref()?
            .iter()
            .copied()
            .find(|candidate| {
                !state.attempted.contains(&ActivePrewarmKey {
                    workspace: candidate.workspace,
                    revision: candidate.revision,
                })
            })?;
        state.attempted.insert(ActivePrewarmKey {
            workspace: candidate.workspace,
            revision: candidate.revision,
        });
        state.pending = Some(candidate);
        #[cfg(test)]
        self.active_preparations
            .set(self.active_preparations.get() + 1);
        Some(candidate.workspace)
    }

    pub(super) fn needs_active_prewarm_candidates(&self, output: &Output) -> bool {
        self.active_prewarm
            .borrow()
            .get(output)
            .is_none_or(|state| state.candidates.is_none())
    }

    pub(super) fn active_prewarm_pending(&self, output: &Output) -> bool {
        self.active_prewarm
            .borrow()
            .get(output)
            .is_some_and(|state| {
                state.pending.is_some()
                    || state.candidates.as_ref().is_some_and(|candidates| {
                        candidates.iter().any(|candidate| {
                            !state.attempted.contains(&ActivePrewarmKey {
                                workspace: candidate.workspace,
                                revision: candidate.revision,
                            })
                        })
                    })
            })
    }

    #[cfg(test)]
    pub(super) fn active_prewarm_candidate_count(&self, output: &Output) -> usize {
        self.active_prewarm
            .borrow()
            .get(output)
            .and_then(|state| state.candidates.as_ref())
            .map_or(0, Vec::len)
    }

    fn observe_active_prewarm_identity(
        &self,
        output: &Output,
        context: ContextId<GlesTexture>,
        scale: f64,
    ) {
        let mut all = self.active_prewarm.borrow_mut();
        let state = all.entry(output.clone()).or_default();
        let current = (context, scale.to_bits());
        if state
            .identity
            .as_ref()
            .is_some_and(|previous| previous != &current)
        {
            state.attempted.clear();
            state.pending = None;
        }
        state.identity = Some(current);
    }

    fn take_active_prewarm(&self, output: &Output) -> Option<ActivePrewarm> {
        self.active_prewarm
            .borrow_mut()
            .get_mut(output)
            .and_then(|state| state.pending.take())
    }

    fn texture<W: LayoutElement, R: NiriRenderer>(
        &self,
        mut ctx: RenderCtx<R>,
        output: &Output,
        preview: &Preview<'_, W>,
    ) -> Option<TextureBuffer<GlesTexture>> {
        let mut ctx = ctx.as_gles();
        // fill_xray_elements marks content pending; its commit changes only on preparation.
        // Flush pending damage before the cache lookup or a changed wallpaper could stay stale.
        if let Some(xray) = ctx.xray {
            for buffer in [
                &xray.background[ctx.target as usize],
                &xray.backdrop[ctx.target as usize],
            ] {
                if !buffer.borrow_mut().prepare(ctx.renderer, false) {
                    return None;
                }
            }
        }
        let xray_stamp = |ctx: &RenderCtx<_>| {
            ctx.xray.map(|xray| {
                let background = xray.background[ctx.target as usize].borrow();
                let backdrop = xray.backdrop[ctx.target as usize].borrow();
                [
                    (background.id().clone(), background.commit()),
                    (backdrop.id().clone(), backdrop.commit()),
                ]
            })
        };
        let mut key = TextureKey {
            output: output.clone(),
            context: ctx.renderer.context_id(),
            target: ctx.target,
            workspace: preview.workspace.id(),
            copy: preview.copy,
            revision: preview.workspace.overview_revision(),
            scale: output.current_scale().fractional_scale(),
            location: preview.geometry.loc,
            zoom: preview.zoom,
            xray: xray_stamp(&ctx),
            xray_geometry: ctx.xray.map(|xray| XrayGeometry {
                backdrop_color: xray.backdrop_color,
                workspaces: xray.workspaces.clone(),
            }),
        };
        if let Some(cached) = self.textures.borrow().iter().find(|entry| entry.key == key) {
            return Some(cached.buffer.clone());
        }
        let mut elements: Vec<
            HiddenSnapshotRenderElement<smithay::backend::renderer::gles::GlesRenderer>,
        > = Vec::new();
        let xray_pos = XrayPos::new(preview.geometry.loc, preview.zoom);
        let scale = key.scale * preview.zoom;
        ctx.scale_override = Some(scale.into());
        preview
            .workspace
            .render_floating(ctx.r(), xray_pos, false, &mut |elem| {
                elements.push(elem.into())
            });
        preview
            .workspace
            .render_scrolling(ctx.r(), xray_pos, false, &mut |elem| {
                elements.push(elem.into())
            });
        elements.push(preview.workspace.render_background().into());
        // Render at the final preview resolution, keeping source logical coordinates intact.
        let size = preview
            .workspace
            .view_size()
            .to_physical_precise_ceil(scale);
        let (texture, _sync) = render_to_texture(
            ctx.renderer,
            size,
            scale.into(),
            Transform::Normal,
            Fourcc::Abgr8888,
            elements.iter().rev(),
        )
        .ok()?;
        let buffer = TextureBuffer::from_texture(
            ctx.renderer,
            texture,
            scale,
            Transform::Normal,
            Vec::new(),
        );
        // Xray preparation can update buffer commits while collecting the elements.
        key.xray = xray_stamp(&ctx);
        let mut textures = self.textures.borrow_mut();
        textures.retain(|entry| {
            !(entry.key.output == key.output
                && entry.key.target == key.target
                && entry.key.workspace == key.workspace
                && entry.key.copy == key.copy)
        });
        // One entry per live output/target/workspace and drawing of it. Clearing by entry count
        // would thrash every steady frame when many small hidden previews are visible.
        textures.push(PreviewTexture {
            key,
            buffer: buffer.clone(),
        });
        #[cfg(test)]
        self.texture_builds.set(self.texture_builds.get() + 1);
        Some(buffer)
    }

    pub(super) fn needs_prepare(&self, workspace: WorkspaceId, revision: u64) -> bool {
        let previous = self
            .prepared_revisions
            .borrow_mut()
            .insert(workspace, revision);
        let needs = previous != Some(revision);
        #[cfg(test)]
        if needs {
            self.preparations.set(self.preparations.get() + 1);
        }
        needs
    }

    pub(super) fn clear(&self) {
        self.labels.borrow_mut().clear();
        self.preview_geometry.borrow_mut().clear();
        self.prepared_revisions.borrow_mut().clear();
        self.textures.borrow_mut().clear();
        for hint in self.drop_hints.borrow_mut().values_mut() {
            hint.update_shaders();
        }
        self.active_prewarm_open.replace(false);
        self.active_prewarm.borrow_mut().clear();
    }

    #[cfg(test)]
    pub(super) fn active_prewarm_counts(&self) -> (u64, u64, u64) {
        (
            self.active_preparations.get(),
            self.active_warm_attempts.get(),
            self.active_warm_successes.get(),
        )
    }

    pub(super) fn retain_sources(
        &self,
        workspaces: impl Iterator<Item = WorkspaceId>,
        outputs: impl Iterator<Item = Output>,
    ) {
        let workspaces: HashSet<_> = workspaces.collect();
        let outputs: HashSet<_> = outputs.collect();
        self.drop_hints
            .borrow_mut()
            .retain(|output, _| outputs.contains(output));
        self.prepared_revisions
            .borrow_mut()
            .retain(|id, _| workspaces.contains(id));
        self.outlines
            .borrow_mut()
            .retain(|(output, _, _), _| outputs.contains(output));
        self.textures.borrow_mut().retain(|entry| {
            workspaces.contains(&entry.key.workspace) && outputs.contains(&entry.key.output)
        });
        self.active_prewarm
            .borrow_mut()
            .retain(|output, _| outputs.contains(output));
    }

    /// A thin line just outside `area`, which sets a workspace apart from a backdrop that shows the
    /// same wallpaper.
    fn outline<R: NiriRenderer>(
        &self,
        key: (Output, WorkspaceId, bool),
        area: Rectangle<f64, Logical>,
        color: Color32F,
        alpha: f32,
        push: &mut dyn FnMut(StackOverviewRenderElement<R>),
    ) {
        let scale = key.0.current_scale().fractional_scale();
        let line = (1.5 * scale).round().max(1.) / scale;
        let area = area
            .to_physical_precise_round::<f64, i32>(scale)
            .to_f64()
            .to_logical(scale);
        let (Point { x, y, .. }, Size { w, h, .. }) = (area.loc, area.size);
        let sides = [
            (x - line, y - line, w + 2. * line, line),
            (x - line, y + h, w + 2. * line, line),
            (x - line, y, line, h),
            (x + w, y, line, h),
        ];
        let mut outlines = self.outlines.borrow_mut();
        let buffers = outlines.entry(key).or_default();
        for (buffer, (x, y, w, h)) in buffers.iter_mut().zip(sides) {
            buffer.update((w, h), color);
            push(
                SolidColorRenderElement::from_buffer(buffer, (x, y), alpha, Kind::Unspecified)
                    .into(),
            );
        }
    }

    /// A line of text on a rounded background, centered on `center`.
    #[allow(clippy::too_many_arguments)]
    fn pill<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        id: u64,
        text: &str,
        scale: f64,
        max_width: f64,
        style: PillStyle,
        hovered: bool,
        place: Option<Place>,
        colors: &PillColors,
        family: Option<&str>,
    ) -> Option<TextureBuffer<GlesTexture>> {
        const PADDING: f64 = PILL_PADDING;
        // What the dashes and the space above them add, and how far that lifts the text.
        let (extra, lift) = if place.is_some() { (6., 3.) } else { (0., 0.) };
        let full_height = 32. + extra;
        let max_text = (((max_width - 2. * PADDING) * scale).floor() as i32).max(1);
        let key = (
            id,
            format!("{text}\0{max_text}\0{style:?}\0{hovered}\0{place:?}\0{colors:?}\0{family:?}",),
            scale.to_bits(),
        );
        let mut labels = self.labels.borrow_mut();
        if labels.len() > 128 {
            labels.clear();
        }
        if !labels.contains_key(&key) {
            let font = pill_font(family, scale, style != PillStyle::Button);
            let prepare = |cr: &cairo::Context| {
                let layout = pangocairo::functions::create_layout(cr);
                layout.set_font_description(Some(&font));
                layout.set_single_paragraph_mode(true);
                layout.set_text(text);
                // The key before the gap stands apart from what it does.
                let typing = matches!(style, PillStyle::Edit(_) | PillStyle::EditSelected);
                if let Some(end) = text.find(KEY_GAP).filter(|_| !typing) {
                    let attributes = pango::AttrList::new();
                    let [r, g, b] = colors.accent_text.map(|c| (c * 65535.).round() as u16);
                    let mut color = pango::AttrColor::new_foreground(r, g, b);
                    color.set_start_index(0);
                    color.set_end_index(end as u32);
                    attributes.insert(color);
                    layout.set_attributes(Some(&attributes));
                }
                if layout.pixel_size().0 > max_text {
                    layout.set_width(max_text * pango::SCALE);
                    layout.set_ellipsize(pango::EllipsizeMode::End);
                }
                layout
            };
            let probe = ImageSurface::create(cairo::Format::ARgb32, 1, 1).ok()?;
            let (text_w, text_h) = prepare(&cairo::Context::new(&probe).ok()?).pixel_size();
            let dashes_w = place.map_or(0., |place| (place.width() * scale).ceil());
            let width = f64::from(text_w).max(dashes_w) + (2. * PADDING * scale).ceil();
            let height = (full_height * scale).ceil();
            let text_x = ((width - f64::from(text_w)) / 2.).round();
            let text_y = ((height - f64::from(text_h)) / 2. - lift * scale).round();
            let surface =
                ImageSurface::create(cairo::Format::ARgb32, width as i32, height as i32).ok()?;
            let cr = cairo::Context::new(&surface).ok()?;
            let radius = height / 2.;
            let quarter = std::f64::consts::FRAC_PI_2;
            cr.arc(width - radius, radius, radius, -quarter, quarter);
            cr.arc(radius, radius, radius, quarter, 3. * quarter);
            cr.close_path();
            let (background, opacity) = match style {
                PillStyle::Target => (colors.accent_text, 1.),
                _ if hovered => (
                    mix(colors.background, colors.ink, PillColors::HOVER),
                    colors.opacity,
                ),
                _ => (colors.background, colors.opacity),
            };
            let set_color = |[r, g, b]: Rgb, a| cr.set_source_rgba(r, g, b, a);
            set_color(background, opacity);
            cr.fill().ok()?;
            let mut color = match style {
                PillStyle::Button => colors.ink,
                PillStyle::Name | PillStyle::Edit(_) => colors.accent_text,
                PillStyle::Target | PillStyle::EditSelected => colors.text_on(background),
            };
            if matches!(style, PillStyle::Edit(_) | PillStyle::EditSelected) {
                // An outline like a text field's.
                let line = (2. * scale).round();
                let radius = (height - line) / 2.;
                cr.arc(width - height / 2., height / 2., radius, -quarter, quarter);
                cr.arc(height / 2., height / 2., radius, quarter, 3. * quarter);
                cr.close_path();
                cr.set_line_width(line);
                set_color(colors.accent, 1.);
                cr.stroke().ok()?;
            }
            if style == PillStyle::EditSelected {
                cr.rectangle(
                    text_x - 2.,
                    text_y,
                    f64::from(text_w) + 4.,
                    f64::from(text_h),
                );
                set_color(colors.accent, 1.);
                cr.fill().ok()?;
                color = colors.text_on(colors.accent);
            }
            set_color(color, 1.);
            cr.move_to(text_x, text_y);
            let layout = prepare(&cr);
            pangocairo::functions::show_layout(&cr, &layout);
            if let PillStyle::Edit(caret) = style {
                let line = (1.5 * scale).round().max(1.);
                let x = f64::from(layout.index_to_pos(caret as i32).x()) / f64::from(pango::SCALE);
                // Always visible, also past a name that is too long to show.
                let x = text_x + x.min(f64::from(text_w)) - (line / 2.).floor();
                // Clear of the dashes.
                let inset = (3. * scale).round();
                let height = f64::from(text_h) - 2. * inset;
                cr.rectangle(x.round(), text_y + inset, line, height);
                set_color(colors.accent_text, 1.);
                cr.fill().ok()?;
            }
            if let Some(place) = place {
                let (light, dark) = match style {
                    PillStyle::Target => (colors.text_on(background), colors.text_on(background)),
                    _ => (colors.accent_text, colors.ink),
                };
                let (count, long) = place.dashes();
                let dash_h = (Place::HEIGHT * scale).round();
                let y = height - (8. * scale).round() - dash_h / 2.;
                let mut x = (width - place.width() * scale) / 2.;
                cr.set_line_width(dash_h);
                cr.set_line_cap(cairo::LineCap::Round);
                for dash in 0..count {
                    let w = scale
                        * if dash == long {
                            Place::LONG
                        } else {
                            Place::SHORT
                        };
                    cr.move_to(x + dash_h / 2., y);
                    cr.line_to(x + w - dash_h / 2., y);
                    x += w + Place::GAP * scale;
                    if dash == long {
                        set_color(light, 1.);
                    } else {
                        set_color(dark, 0.4);
                    }
                    cr.stroke().ok()?;
                }
            }
            drop(layout);
            drop(cr);
            let size = (surface.width(), surface.height());
            let data = surface.take_data().ok()?;
            let buffer = TextureBuffer::from_memory(
                renderer.as_gles_renderer(),
                &data,
                Fourcc::Argb8888,
                size,
                false,
                scale,
                Transform::Normal,
                Vec::new(),
            )
            .ok()?;
            labels.insert(key.clone(), buffer);
        }
        Some(labels[&key].clone())
    }

    fn label<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        stack_id: u64,
        text: &str,
        scale: f64,
        location: Point<f64, Logical>,
        width: f64,
    ) -> Option<PrimaryGpuTextureRenderElement> {
        let width = (width * scale).ceil().max(1.) as i32;
        let key = (stack_id, format!("{text}\0{width}"), scale.to_bits());
        let mut labels = self.labels.borrow_mut();
        // Config reloads and output scale changes should not grow the cache without bound.
        if labels.len() > 128 {
            labels.clear();
        }
        if !labels.contains_key(&key) {
            let surface =
                ImageSurface::create(cairo::Format::ARgb32, width, (32. * scale).ceil() as i32)
                    .ok()?;
            let cr = cairo::Context::new(&surface).ok()?;
            let layout = pangocairo::functions::create_layout(&cr);
            let mut font = pango::FontDescription::from_string("sans 13");
            font.set_absolute_size(13. * scale * pango::SCALE as f64);
            layout.set_font_description(Some(&font));
            layout.set_width(width * pango::SCALE);
            layout.set_ellipsize(pango::EllipsizeMode::End);
            layout.set_text(text);
            cr.set_source_rgba(1., 1., 1., 0.95);
            pangocairo::functions::show_layout(&cr, &layout);
            drop(layout);
            drop(cr);
            let size = (surface.width(), surface.height());
            let data = surface.take_data().ok()?;
            let buffer = TextureBuffer::from_memory(
                renderer.as_gles_renderer(),
                &data,
                Fourcc::Argb8888,
                size,
                false,
                scale,
                Transform::Normal,
                Vec::new(),
            )
            .ok()?;
            labels.insert(key.clone(), buffer);
        }
        Some(PrimaryGpuTextureRenderElement(
            TextureRenderElement::from_texture_buffer(
                labels[&key].clone(),
                location,
                1.,
                None,
                None,
                Kind::Unspecified,
            ),
        ))
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ColumnGeometry {
    pub id: u64,
    pub bounds: Rectangle<f64, Logical>,
    /// A second drawing of a stack on the other side of the view: one that is going round the
    /// back, or the only other one.
    pub copy: bool,
}

impl ColumnGeometry {
    fn center(&self) -> f64 {
        self.bounds.loc.x + self.bounds.size.w / 2.
    }
}

/// The length of the carousel all the way round.
fn full_turn(columns: &[ColumnGeometry]) -> f64 {
    columns
        .iter()
        .map(|c| c.bounds.size.w + COLUMN_GAP)
        .sum::<f64>()
        .max(1.)
}

/// The shorter of the two ways round to the same place.
fn nearest_way(distance: f64, turn: f64) -> f64 {
    distance - turn * (distance / turn).round()
}

/// Slide the carousel by `offset`, at most half a turn. Each stack is drawn on whichever side is
/// then nearer to the middle. With `copies`, one going round the back is drawn on both sides as far
/// as that distance from the middle, so that it leaves at one edge of the view while it comes in at
/// the other.
fn wrap_columns(
    columns: &mut Vec<ColumnGeometry>,
    active: u64,
    offset: f64,
    opposite_left: bool,
    copies: Option<f64>,
    scale: f64,
) {
    let Some(middle) = columns
        .iter()
        .find(|c| c.id == active)
        .map(ColumnGeometry::center)
    else {
        return;
    };
    let turn = full_turn(columns);
    let mut others = Vec::new();
    for column in columns.iter_mut() {
        let width = column.bounds.size.w;
        let mut distance = offset;
        if column.id != active {
            distance = nearest_way(column.center() + offset - middle, turn);
            // Rounding to pixels must not decide between two equally near sides.
            let tied = turn / 2. - distance.abs() < 2.;
            if tied && (distance < 0.) != opposite_left {
                distance -= turn.copysign(distance);
            }
        }
        let x = |distance: f64| round_logical_in_physical(scale, middle + distance - width / 2.);
        column.bounds.loc.x = x(distance);
        let other = distance - turn.copysign(distance);
        // At rest, rounding must not put a copy of the shown one right outside the view.
        let centered = column.id == active && offset == 0.;
        if !centered && copies.is_some_and(|reach| other.abs() < reach + width / 2.) {
            let mut copy = *column;
            copy.copy = true;
            copy.bounds.loc.x = x(other);
            others.push(copy);
        }
    }
    columns.extend(others);
}

/// Keep every stack at the native monitor workspace width, centered on the active
/// stack and alternating other stacks to either side. A `carousel` keeps the list's order
/// around the active one instead: the next stacks to its right, the previous ones to its left.
pub(super) fn columns(
    ids: impl IntoIterator<Item = (u64, f64)>,
    active: u64,
    size: Size<f64, Logical>,
    scale: f64,
    carousel: bool,
) -> Vec<ColumnGeometry> {
    let mut ids: Vec<_> = ids.into_iter().collect();
    if ids.is_empty() {
        return Vec::new();
    }
    if let Some(idx) = ids.iter().position(|(id, _)| *id == active) {
        ids.rotate_left(idx);
    }
    let active_width = ids[0].1;
    if active_width >= size.w {
        return vec![ColumnGeometry {
            id: ids[0].0,
            bounds: Rectangle::new(Point::from((0., 0.)), size),
            copy: false,
        }];
    }
    let active_left = round_logical_in_physical(scale, (size.w - active_width) / 2.);
    let last_right = ids.len() / 2;
    if carousel {
        // After rotation the tail holds the previous stacks, the nearest one last.
        ids[last_right + 1..].reverse();
    }
    let gap = if ids.len() > 1 { COLUMN_GAP } else { 0. };
    let mut right_x = active_left + active_width + gap;
    let mut left_x = active_left - gap;
    let mut result = Vec::with_capacity(ids.len());
    for (idx, (id, width)) in ids.into_iter().enumerate() {
        let x = if idx == 0 {
            active_left
        } else if (carousel && idx <= last_right) || (!carousel && idx % 2 == 1) {
            let x = right_x;
            right_x += width + gap;
            x
        } else {
            left_x -= width;
            let x = left_x;
            left_x -= gap;
            x
        };
        result.push(ColumnGeometry {
            id,
            bounds: Rectangle::new(Point::from((x, 0.)), Size::from((width, size.h))),
            copy: false,
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_stay_readable_with_any_accent() {
        for color in 0..=0xFFF_u32 {
            let [r, g, b] = [8, 4, 0].map(|shift| ((color >> shift) & 0xF) as f32 / 15.);
            let mut layout = niri_config::Layout::default();
            layout.border.off = false;
            layout.border.active_color = niri_config::Color::new_unpremul(r, g, b, 1.);
            for background in [None, Some([0.08, 0.07, 0.08]), Some([0.97, 0.95, 0.96])] {
                let names = niri_config::StackNames {
                    background: background
                        .map(|[r, g, b]| niri_config::Color::new_unpremul(r, g, b, 1.)),
                    ..Default::default()
                };
                let colors = super::PillColors::new(&layout, &names);
                let hovered = mix(colors.background, colors.ink, PillColors::HOVER);
                for (text, background) in [
                    (colors.accent_text, colors.background),
                    (colors.accent_text, hovered),
                    (colors.ink, colors.background),
                    (colors.ink, hovered),
                    (colors.text_on(colors.accent), colors.accent),
                    (colors.text_on(colors.accent_text), colors.accent_text),
                ] {
                    let contrast = super::contrast(text, background);
                    assert!(contrast >= 4.5, "{color:03x}: {contrast:.2}");
                }
            }
        }
    }

    #[test]
    fn names_have_the_configured_colors() {
        let hex = |text: &str| text.parse::<niri_config::Color>().unwrap();
        let names = niri_config::StackNames {
            color: Some(hex("#ff9e7b")),
            background: Some(hex("#141215")),
            font: None,
        };
        let colors = super::PillColors::new(&niri_config::Layout::default(), &names);
        let bytes = |color: Rgb| color.map(|c| (c * 255.).round() as u8);
        assert_eq!(bytes(colors.accent_text), [0xff, 0x9e, 0x7b]);
        assert_eq!(bytes(colors.background), [0x14, 0x12, 0x15]);
        assert_eq!(colors.opacity, 1.);
    }

    #[test]
    fn overview_columns_keep_native_workspace_size_at_each_scale_and_progress() {
        let size = Size::<f64, Logical>::from((1280., 720.));
        for scale in [1., 1.5] {
            for progress in [0., 0.25, 0.5, 0.75, 1.] {
                // Same interpolation used by stock niri's monitor overview zoom.
                let zoom = 1. - progress * (1. - 0.35);
                let native_width = size
                    .upscale(zoom)
                    .to_physical_precise_ceil(scale)
                    .to_logical(scale)
                    .w;
                let alone = columns([(7, native_width)], 7, size, scale, false);
                assert_eq!(alone.len(), 1);
                assert_eq!(alone[0].bounds.size.w, native_width);
                assert_eq!(
                    alone[0].bounds.loc.x,
                    round_logical_in_physical(scale, (size.w - native_width) / 2.)
                );
                if native_width >= size.w {
                    continue;
                }

                let side_by_side = columns(
                    [7, 8, 9, 10].map(|id| (id, native_width)),
                    7,
                    size,
                    scale,
                    false,
                );
                assert_eq!(side_by_side[0].id, 7);
                for column in &side_by_side {
                    assert_eq!(column.bounds.size.w, native_width);
                    let center = column.bounds.loc + column.bounds.size.to_point().downscale(2.);
                    assert_eq!(
                        side_by_side
                            .iter()
                            .filter(|candidate| candidate.bounds.contains(center))
                            .count(),
                        1,
                        "columns must remain independently targetable"
                    );
                }
                assert_eq!(
                    side_by_side[0].bounds.loc.x + native_width / 2.,
                    size.w / 2.
                );
                assert!(
                    side_by_side[1].bounds.loc.x >= side_by_side[0].bounds.loc.x + native_width
                );
            }
        }
    }
}
