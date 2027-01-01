//! Shared collection-column geometry for rendering, pointer selection, and drag targets.

#[cfg(test)]
use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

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
use super::workspace::{Workspace, WorkspaceAddWindowTarget, WorkspaceId, WorkspaceRenderElement};
use super::{
    ActivateWindow, HitType, InteractiveMoveData, InteractiveMoveState, Layout, LayoutElement,
};
use crate::animation::Animation;
use crate::niri_render_elements;
use crate::render_helpers::primary_gpu_texture::PrimaryGpuTextureRenderElement;
use crate::render_helpers::renderer::NiriRenderer;
use crate::render_helpers::shadow::ShadowRenderElement;
use crate::render_helpers::solid_color::SolidColorRenderElement;
use crate::render_helpers::texture::{TextureBuffer, TextureRenderElement};
use crate::render_helpers::xray::XrayPos;
use crate::render_helpers::{render_to_texture, RenderCtx, RenderTarget};
use crate::utils::{output_size, round_logical_in_physical, round_logical_in_physical_max1};

const SCRATCHPAD_COLUMN_ID: u64 = u64::MAX;

#[derive(Debug, Default)]
pub(super) struct Overview {
    labels: RefCell<HashMap<(u64, String, u64), TextureBuffer<GlesTexture>>>,
    preview_geometry: RefCell<HashMap<Vec<u64>, Vec<PreviewGeometry>>>,
    prepared_revisions: RefCell<HashMap<WorkspaceId, u64>>,
    textures: RefCell<Vec<PreviewTexture>>,
    drop_hints: RefCell<HashMap<Output, InsertHintElement>>,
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
    collection: u64,
    workspace: WorkspaceId,
    is_scratchpad: bool,
    geometry: Rectangle<f64, Logical>,
    zoom: f64,
}

niri_render_elements! {
    CollectionOverviewRenderElement<R> => {
        Workspace = CropRenderElement<RelocateRenderElement<RescaleRenderElement<WorkspaceRenderElement<R>>>>,
        Background = CropRenderElement<RelocateRenderElement<RescaleRenderElement<SolidColorRenderElement>>>,
        Shadow = CropRenderElement<RelocateRenderElement<RescaleRenderElement<ShadowRenderElement>>>,
        Label = PrimaryGpuTextureRenderElement,
        CachedPreview = CropRenderElement<RelocateRenderElement<RescaleRenderElement<PrimaryGpuTextureRenderElement>>>,
        InsertHint = CropRenderElement<InsertHintRenderElement>,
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
    /// The stack shown when the view opened; cancelling returns to it.
    origin: Option<u64>,
    /// Which side a stack exactly opposite the shown one is drawn on. It follows the last
    /// rotation, so that the stack just left stays where it went.
    opposite_left: bool,
    /// Whether the switch being handled comes from a key that is held down.
    held: bool,
}

impl StacksView {
    pub(super) fn is_animating(&self) -> bool {
        !self.zoom.is_done() || !self.arrival.is_done()
    }
}

const HINT_ID: u64 = u64::MAX - 1;
const STACKS_HINT: &str =
    "← →  Rotate     ↑ ↓  Workspace     Enter  Open     N  New     Del  Remove     Esc  Back";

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
}

impl<W: LayoutElement> Layout<W> {
    pub(super) fn stacks_zoom(&self) -> Option<f64> {
        self.stacks_view.as_ref().map(|view| view.zoom.value())
    }

    pub fn stacks_view_is_open(&self) -> bool {
        self.stacks_view.is_some() && self.overview_open
    }

    /// Whether the overview draws all stacks, also while it closes.
    pub fn stacks_view_is_shown(&self) -> bool {
        self.stacks_view.is_some()
    }

    fn stacks_zoom_target(&self) -> f64 {
        let normal = self.options.overview.zoom;
        let shown = self.monitors().count();
        let count = (self.collections.len() + usize::from(self.scratchpad.has_windows()) + 1)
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
        if !self.options.layout.collections.enabled || self.stacks_view_is_open() {
            self.toggle_overview();
            return;
        }
        let to = self.stacks_zoom_target();
        let from = match (self.stacks_zoom(), &self.overview_progress) {
            (Some(zoom), _) => zoom,
            (None, Some(_)) => self.options.overview.zoom.clamp(0.0001, 0.75),
            (None, None) => to,
        };
        let from_plain = self.stacks_view.is_none() && self.overview_progress.is_some();
        self.stacks_view = Some(StacksView {
            zoom: self.animate_stacks_zoom(from, to),
            zoom_to: to,
            arrival: self.animate_stacks_zoom(if from_plain { 1. } else { 0. }, 0.),
            origin: self.active_monitor_ref().and_then(|m| m.collection_id),
            opposite_left: false,
            held: false,
        });
        if self.overview_open {
            self.collection_overview.clear();
            self.set_monitors_overview_state();
        } else {
            self.toggle_overview();
        }
    }

    /// Close the view of all stacks on the stack it was opened from.
    pub fn cancel_stacks_view(&mut self) {
        if !self.stacks_view_is_open() {
            return;
        }
        if let Some(origin) = self.stacks_view.as_ref().and_then(|view| view.origin) {
            self.focus_collection_animated(&niri_config::WorkspaceReference::Id(origin), None);
        }
        self.toggle_overview();
    }

    /// Drop the view once the overview has closed, and refit it when the number of stacks changes.
    pub(super) fn advance_stacks_view(&mut self) {
        if self.stacks_view.is_none() {
            return;
        }
        if self.overview_progress.is_none() {
            self.stacks_view = None;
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
        let active = self.collection_for_output(output)?;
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
        self.collection_overview.active_prewarm_pending(output)
    }

    #[cfg(test)]
    pub(crate) fn active_overview_prewarm_candidate_count(&self, output: &Output) -> usize {
        self.collection_overview
            .active_prewarm_candidate_count(output)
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
        self.collection_overview
            .observe_active_prewarm_identity(output, context, scale);
        let Some(prewarm) = self.collection_overview.take_active_prewarm(output) else {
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
        self.collection_overview
            .active_warm_attempts
            .set(self.collection_overview.active_warm_attempts.get() + 1);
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
            self.collection_overview
                .active_warm_successes
                .set(self.collection_overview.active_warm_successes.get() + 1);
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
        push: &mut dyn FnMut(CollectionOverviewRenderElement<R>),
    ) {
        if self.collection_overview_is_open() {
            return;
        }
        let Some(preview) = self.scratchpad_preview(output) else {
            return;
        };
        let scale = output.current_scale().fractional_scale();
        let crop = Rectangle::from_size(output_size(output)).to_physical_precise_round(scale);
        let location = preview.geometry.loc.to_physical_precise_round(scale);
        if let Some(label) = self.collection_overview.label(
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
        if let Some(buffer) = self.collection_overview.texture(ctx.r(), output, &preview) {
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
                push(CollectionOverviewRenderElement::CachedPreview(elem));
            }
        } else {
            let mut render = |elem| {
                let elem = RescaleRenderElement::from_element(elem, (0, 0).into(), preview.zoom);
                let elem = RelocateRenderElement::from_element(elem, location, Relocate::Relative);
                if let Some(elem) = CropRenderElement::from_element(elem, scale, crop) {
                    push(CollectionOverviewRenderElement::Workspace(elem));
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
                push(CollectionOverviewRenderElement::Background(background));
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
                push(CollectionOverviewRenderElement::Shadow(elem));
            }
        });
    }

    #[cfg(test)]
    pub(crate) fn collection_overview_cache_counts(&self) -> (u64, u64) {
        (
            self.collection_overview.preparations.get(),
            self.collection_overview.texture_builds.get(),
        )
    }

    #[cfg(test)]
    pub(crate) fn active_overview_prewarm_counts(&self) -> (u64, u64, u64) {
        self.collection_overview.active_prewarm_counts()
    }

    pub fn collection_overview_is_enabled(&self) -> bool {
        self.options.layout.collections.enabled
    }

    pub fn show_workspace_collection(&mut self, reference: &niri_config::WorkspaceReference) {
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
        let collection = self
            .collections
            .iter()
            .find(|c| c.workspaces.iter().any(|ws| ws.id() == workspace))
            .map(|c| c.id);
        if let Some(id) = collection {
            self.focus_collection(&niri_config::WorkspaceReference::Id(id));
        }
    }

    pub fn collection_overview_is_open(&self) -> bool {
        self.options.layout.collections.enabled && self.overview_open
    }

    pub fn collection_overview_has_side_columns(&self, output: &Output) -> bool {
        self.collection_overview_is_open()
            && self.stacks_view.is_some()
            && self.collection_columns(output).len() > 1
    }

    /// The columns without the movement of a switch or of the opening view.
    fn resting_columns(&self, output: &Output) -> Vec<ColumnGeometry> {
        let Some(active) = self.collection_for_output(output) else {
            return Vec::new();
        };
        let size = output_size(output);
        let zoom = self.overview_zoom();
        let scale = output.current_scale().fractional_scale();
        let ids = self
            .collections
            .iter()
            .map(|collection| collection.id)
            .chain(
                self.scratchpad
                    .has_windows()
                    .then_some(SCRATCHPAD_COLUMN_ID),
            )
            .filter(|id| {
                // The plain overview shows one stack; the others belong to the stacks view.
                *id == active
                    || self.stacks_view.is_some()
                        && !self
                            .monitors()
                            .any(|monitor| monitor.collection_id == Some(*id))
            })
            .map(|id| {
                let source_width = if id == active {
                    size.w
                } else if id == SCRATCHPAD_COLUMN_ID {
                    self.scratchpad.view_size().w
                } else {
                    self.collection_workspaces(id)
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

    fn collection_columns(&self, output: &Output) -> Vec<ColumnGeometry> {
        let mut columns = self.resting_columns(output);
        let Some(active) = self.collection_for_output(output) else {
            return columns;
        };
        let size = output_size(output);
        let scale = output.current_scale().fractional_scale();
        if let Some(view) = &self.stacks_view {
            let (offset, turning) = self.monitor_for_output(output).map_or((0., false), |m| {
                (m.collection_switch_offset_x, m.collection_switch_active)
            });
            // An even number has one stack opposite the shown one, at rest drawn on one side only.
            // Drawing it on both is worth it only for a turn that keeps going.
            let held = self.collection_switch.as_ref().is_some_and(|t| t.held);
            let copies = if !turning {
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

    pub(super) fn collection_previews(&self, output: &Output) -> Vec<Preview<'_, W>> {
        let size = output_size(output);
        let active = self.collection_for_output(output);
        let columns = self.collection_columns(output);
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
                self.collection_workspaces(column.id).collect()
            };
            key.push(workspaces.len() as u64);
            key.push(if column.id == SCRATCHPAD_COLUMN_ID {
                self.scratchpad.id().get()
            } else {
                self.collection_active_workspace(column.id)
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
            .collection_overview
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
                    self.collection_workspaces(column.id).collect()
                };
                let active_ws = if column.id == SCRATCHPAD_COLUMN_ID {
                    Some(self.scratchpad.id())
                } else {
                    self.collection_active_workspace(column.id)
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
                        collection: column.id,
                        workspace: workspace.id(),
                        is_scratchpad: column.id == SCRATCHPAD_COLUMN_ID,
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
            let mut cache = self.collection_overview.preview_geometry.borrow_mut();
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
                self.collection_workspaces(geometry.collection)
                    .find(|workspace| workspace.id() == geometry.workspace)
            };
            if let Some(workspace) = workspace {
                previews.push(Preview {
                    id: geometry.collection,
                    workspace,
                    geometry: geometry.geometry,
                    zoom: geometry.zoom,
                    is_scratchpad: geometry.is_scratchpad,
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
            .collection_previews(output)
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

    pub(super) fn collection_workspace_under(
        &self,
        output: &Output,
        pos: Point<f64, Logical>,
        extended: bool,
    ) -> Option<&Workspace<W>> {
        let columns = self.collection_columns(output);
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
                .collection_columns(output)
                .into_iter()
                .find(|c| c.bounds.contains(pos))
            {
                let active = if column.id == SCRATCHPAD_COLUMN_ID {
                    Some(self.scratchpad.id())
                } else {
                    self.collection_active_workspace(column.id)
                };
                return self
                    .collection_workspaces(column.id)
                    .find(|ws| Some(ws.id()) == active)
                    .or_else(|| (column.id == SCRATCHPAD_COLUMN_ID).then_some(&self.scratchpad));
            }
        }
        let previews = self.collection_previews(output);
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

    pub(super) fn collection_window_under(
        &self,
        output: &Output,
        pos: Point<f64, Logical>,
    ) -> Option<(&W, HitType)> {
        if let Some(preview) = self
            .collection_previews(output)
            .into_iter()
            .find(|p| p.geometry.contains(pos))
        {
            let (window, hit) = preview
                .workspace
                .window_under((pos - preview.geometry.loc).downscale(preview.zoom))?;
            return Some((window, hit.to_activate()));
        }
        let columns = self.collection_columns(output);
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

    pub(super) fn collection_window_preview(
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
        self.collection_previews(output)
            .into_iter()
            .find(|p| p.workspace.has_window(window))
            .map(|p| (p.workspace, p.geometry, p.zoom))
    }

    pub(super) fn drop_in_collection(
        &mut self,
        mut moving: InteractiveMoveData<W>,
    ) -> Option<InteractiveMoveData<W>> {
        let pos = moving.pointer_pos_within_output;
        let previews = self.collection_previews(&moving.output);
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
        let shown = self.monitors().any(|m| m.collection_id == Some(id));
        if shown {
            let mon = self
                .monitors_mut()
                .find(|m| m.collection_id == Some(id))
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
            let collection = self.collections.iter_mut().find(|c| c.id == id).unwrap();
            let ws = collection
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
        self.clean_up_collections();
        None
    }

    /// Select a workspace by identity so a click in another collection cannot resolve against
    /// the current monitor's unrelated workspace index.
    pub fn select_overview_workspace(&mut self, output: &Output, workspace: WorkspaceId) {
        self.focus_output(output);
        if self.collection_overview_is_open() {
            let collection = self
                .collections
                .iter()
                .find(|c| {
                    self.collection_workspaces(c.id)
                        .any(|ws| ws.id() == workspace)
                })
                .map(|c| c.id);
            if let Some(id) = collection {
                let reference = niri_config::WorkspaceReference::Id(id);
                if self.stacks_view_is_open() {
                    self.focus_collection_animated(&reference, None);
                } else {
                    self.focus_collection(&reference);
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

    pub fn render_collection_overview<R: NiriRenderer>(
        &self,
        mut ctx: RenderCtx<R>,
        output: &Output,
        _focus_ring: bool,
        push: &mut dyn FnMut(CollectionOverviewRenderElement<R>),
    ) {
        let scale = output.current_scale().fractional_scale();
        let crop = Rectangle::from_size(output_size(output)).to_physical_precise_round(scale);
        let active = self.collection_for_output(output);
        let columns = self.collection_columns(output);
        let previews = self.collection_previews(output);
        let stacks_view = self.stacks_view.is_some();
        let alpha = self
            .overview_progress
            .as_ref()
            .map_or(1., |progress| progress.value().clamp(0., 1.)) as f32;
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
        if stacks_view {
            let size = output_size(output);
            if let Some(hint) = self.collection_overview.pill(
                ctx.renderer,
                HINT_ID,
                STACKS_HINT,
                scale,
                (size.w / 2., size.h - 40.).into(),
                size.w - 32.,
                false,
                alpha,
            ) {
                push(hint.into());
            }
        }
        for (collection, column) in self.collections.iter().flat_map(|collection| {
            columns
                .iter()
                .filter(|column| column.id == collection.id)
                .map(move |column| (collection, column))
        }) {
            let name = collection.name.clone().unwrap_or_else(|| {
                collection.original_output.clone().unwrap_or_else(|| {
                    format!(
                        "Collection {}",
                        self.collections
                            .iter()
                            .position(|c| c.id == collection.id)
                            .unwrap()
                            + 1
                    )
                })
            });
            if stacks_view {
                // Unnamed ones are numbered as in Nacre's desk menu.
                let index = self.collections.iter().position(|c| c.id == collection.id);
                let name = collection
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("Desk {}", index.unwrap_or(0) + 1));
                if let Some(label) = self.collection_overview.pill(
                    ctx.renderer,
                    collection.id,
                    &name,
                    scale,
                    name_center(column),
                    column.bounds.size.w,
                    active == Some(collection.id),
                    alpha,
                ) {
                    push(label.into());
                }
                continue;
            }
            let text = if active == Some(collection.id) {
                format!("● {name}")
            } else {
                name
            };
            if let Some(label) = self.collection_overview.label(
                ctx.renderer,
                collection.id,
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
                self.collection_overview.pill(
                    ctx.renderer,
                    SCRATCHPAD_COLUMN_ID,
                    "Scratchpad",
                    scale,
                    name_center(column),
                    column.bounds.size.w,
                    false,
                    alpha,
                )
            } else {
                self.collection_overview.label(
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
        // The collection currently shown on this output uses the monitor's normal render path so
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
            if let Some(buffer) = self.collection_overview.texture(ctx.r(), output, &preview) {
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
                    push(CollectionOverviewRenderElement::CachedPreview(elem));
                }
            } else {
                // Allocation/render failure preserves a correct native rendering path.
                let mut render = |elem| {
                    let elem =
                        RescaleRenderElement::from_element(elem, (0, 0).into(), preview.zoom);
                    let elem =
                        RelocateRenderElement::from_element(elem, location, Relocate::Relative);
                    if let Some(elem) = CropRenderElement::from_element(elem, scale, crop) {
                        push(CollectionOverviewRenderElement::Workspace(elem));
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
                    push(CollectionOverviewRenderElement::Background(background));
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
                    push(CollectionOverviewRenderElement::Shadow(elem));
                }
            });
        }
        self.render_collection_drop_hint(ctx.renderer, output, push);
    }

    fn render_collection_drop_hint<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        output: &Output,
        push: &mut dyn FnMut(CollectionOverviewRenderElement<R>),
    ) {
        let Some(InteractiveMoveState::Moving(moving)) = &self.interactive_move else {
            return;
        };
        if moving.output != *output || self.options.layout.insert_hint.off {
            return;
        }
        let pos = moving.pointer_pos_within_output;
        let previews = self.collection_previews(output);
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
        let mut hint_cache = self.collection_overview.drop_hints.borrow_mut();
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
                push(CollectionOverviewRenderElement::InsertHint(elem));
            }
        });
    }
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
    pub(super) fn has_collection_drop_target(
        &self,
        output: &Output,
        pos: Point<f64, Logical>,
    ) -> bool {
        let previews = self.collection_previews(output);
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
                && entry.key.workspace == key.workspace)
        });
        // One entry per live output/target/workspace. Clearing by entry count would thrash
        // every steady frame when many small hidden previews are visible.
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
        self.textures.borrow_mut().retain(|entry| {
            workspaces.contains(&entry.key.workspace) && outputs.contains(&entry.key.output)
        });
        self.active_prewarm
            .borrow_mut()
            .retain(|output, _| outputs.contains(output));
    }

    /// A line of text on a rounded background, centered on `center`.
    #[allow(clippy::too_many_arguments)]
    fn pill<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        id: u64,
        text: &str,
        scale: f64,
        center: Point<f64, Logical>,
        max_width: f64,
        active: bool,
        alpha: f32,
    ) -> Option<PrimaryGpuTextureRenderElement> {
        const PADDING: f64 = 14.;
        const HEIGHT: f64 = 32.;
        let max_text = (((max_width - 2. * PADDING) * scale).floor() as i32).max(1);
        let key = (id, format!("{text}\0{max_text}\0{active}"), scale.to_bits());
        let mut labels = self.labels.borrow_mut();
        if labels.len() > 128 {
            labels.clear();
        }
        if !labels.contains_key(&key) {
            let mut font = pango::FontDescription::from_string("sans 15");
            font.set_absolute_size(15. * scale * pango::SCALE as f64);
            if active {
                font.set_weight(pango::Weight::Bold);
            }
            let prepare = |cr: &cairo::Context| {
                let layout = pangocairo::functions::create_layout(cr);
                layout.set_font_description(Some(&font));
                layout.set_single_paragraph_mode(true);
                layout.set_text(text);
                if layout.pixel_size().0 > max_text {
                    layout.set_width(max_text * pango::SCALE);
                    layout.set_ellipsize(pango::EllipsizeMode::End);
                }
                layout
            };
            let probe = ImageSurface::create(cairo::Format::ARgb32, 1, 1).ok()?;
            let (text_w, text_h) = prepare(&cairo::Context::new(&probe).ok()?).pixel_size();
            let width = f64::from(text_w) + (2. * PADDING * scale).ceil();
            let height = (HEIGHT * scale).ceil();
            let surface =
                ImageSurface::create(cairo::Format::ARgb32, width as i32, height as i32).ok()?;
            let cr = cairo::Context::new(&surface).ok()?;
            let radius = height / 2.;
            let quarter = std::f64::consts::FRAC_PI_2;
            cr.arc(width - radius, radius, radius, -quarter, quarter);
            cr.arc(radius, radius, radius, quarter, 3. * quarter);
            cr.close_path();
            if active {
                cr.set_source_rgba(1., 1., 1., 0.92);
            } else {
                cr.set_source_rgba(0., 0., 0., 0.55);
            }
            cr.fill().ok()?;
            if active {
                cr.set_source_rgba(0.08, 0.08, 0.1, 1.);
            } else {
                cr.set_source_rgba(1., 1., 1., 0.92);
            }
            cr.move_to(
                (PADDING * scale).ceil(),
                ((height - f64::from(text_h)) / 2.).round(),
            );
            pangocairo::functions::show_layout(&cr, &prepare(&cr));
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
        let buffer = labels[&key].clone();
        let size = buffer.logical_size();
        let location = Point::from((
            round_logical_in_physical(scale, center.x - size.w / 2.),
            round_logical_in_physical(scale, center.y - size.h / 2.),
        ));
        Some(PrimaryGpuTextureRenderElement(
            TextureRenderElement::from_texture_buffer(
                buffer,
                location,
                alpha,
                None,
                None,
                Kind::Unspecified,
            ),
        ))
    }

    fn label<R: NiriRenderer>(
        &self,
        renderer: &mut R,
        collection_id: u64,
        text: &str,
        scale: f64,
        location: Point<f64, Logical>,
        width: f64,
    ) -> Option<PrimaryGpuTextureRenderElement> {
        let width = (width * scale).ceil().max(1.) as i32;
        let key = (collection_id, format!("{text}\0{width}"), scale.to_bits());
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
    /// A second drawing of a stack that is going round the back, on the other side of the view.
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
        if copies.is_some_and(|reach| other.abs() < reach + width / 2.) {
            let mut copy = *column;
            copy.copy = true;
            copy.bounds.loc.x = x(other);
            others.push(copy);
        }
    }
    columns.extend(others);
}

/// Keep every collection at the native monitor workspace width, centered on the active
/// collection and alternating other collections to either side. A `carousel` keeps the list's order
/// around the active one instead: the next collections to its right, the previous ones to its left.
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
        // After rotation the tail holds the previous collections, the nearest one last.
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
