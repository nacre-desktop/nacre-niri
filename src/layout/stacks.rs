//! Workspace stack identity and lookup helpers.
//!
//! The workspace stack continues to be driven by the layout's presentation engines. This module
//! keeps the stable stack identity separate from an output name so it survives hotplug.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::workspace::{OutputId, Workspace, WorkspaceId};
use super::LayoutElement;

static STACK_ID: AtomicU64 = AtomicU64::new(1);

/// How long a stack being deleted waits for its windows to close. A program may ask about unsaved
/// work; without a limit, closing its last window hours later would still delete the stack.
const STACK_CLOSING_TIME: Duration = Duration::from_secs(60);

#[derive(Debug)]
pub(super) struct Stack<W: LayoutElement> {
    /// Stack owned here while the stack is not leased to a monitor.
    pub workspaces: Vec<Workspace<W>>,
    pub id: u64,
    pub name: Option<String>,
    /// Output whose stack this was originally, when applicable.
    pub original_output: Option<String>,
    home_output: Option<OutputId>,
    /// Last active workspace, used when a stack is shown again.
    pub active_workspace: Option<WorkspaceId>,
    /// Whether this stack is declared in config and therefore persistent while empty.
    pub persistent: bool,
    /// Whether persistence comes from a runtime-created or renamed stack.
    pub user_named: bool,
    /// Config declaration that originally created this stack, if any.
    pub configured_name: Option<String>,
    /// Read back from the state file at startup.
    pub restored: bool,
    /// Made for a screen that was added to others. It has as many workspaces as a stack made on
    /// purpose, but does not outlive the screen while it is empty.
    pub for_screen: bool,
}

/// What a stack without a name of its own is called: its place, which `focus-stack 2` uses.
pub(super) fn automatic_name(idx: usize) -> String {
    format!("Stack {}", idx + 1)
}

/// "Stack 2", also typed as "stack2" or just "stack". Nobody can give a stack such a name, since it
/// would contradict the stack's place.
pub(super) fn is_automatic_name(name: &str) -> bool {
    let start = name.get(..5);
    start.is_some_and(|start| start.eq_ignore_ascii_case("stack"))
        && name[5..]
            .trim_start()
            .bytes()
            .all(|byte| byte.is_ascii_digit())
}

/// Equal for names that look the same.
fn name_key(name: &str) -> String {
    if is_automatic_name(name) {
        name.replace(char::is_whitespace, "").to_lowercase()
    } else {
        name.to_lowercase()
    }
}

impl<W: LayoutElement> Stack<W> {
    pub fn new(name: Option<String>, original_output: Option<String>, persistent: bool) -> Self {
        Self {
            workspaces: Vec::new(),
            id: STACK_ID.fetch_add(1, Ordering::Relaxed),
            name,
            original_output,
            home_output: None,
            active_workspace: None,
            persistent,
            user_named: false,
            configured_name: None,
            restored: false,
            for_screen: false,
        }
    }

    pub fn matches_reference(
        &self,
        reference: &niri_config::WorkspaceReference,
        idx: usize,
    ) -> bool {
        match reference {
            niri_config::WorkspaceReference::Id(id) => self.id == *id,
            niri_config::WorkspaceReference::Index(index) => {
                *index != 0 && usize::from(*index) == idx + 1
            }
            niri_config::WorkspaceReference::Name(name) => {
                // An automatic name is the one shown, which has the stack's place.
                let shown = match self.name.as_deref().filter(|own| !is_automatic_name(own)) {
                    Some(own) => own == name,
                    None => name_key(name) == name_key(&automatic_name(idx)),
                };
                shown || self.configured_name.as_ref() == Some(name)
            }
        }
    }
}

use niri_config::{LayoutPart, WorkspaceReference};
use smithay::output::Output;

use super::monitor::{Monitor, MonitorAddWindowTarget, WORKSPACE_GESTURE_MOVEMENT};
use super::workspace::WorkspaceAddWindowTarget;
use super::{
    output_size, ActivateWindow, InteractiveMoveState, Layout, MonitorSet, StackSwitchOffset,
    StackSwitchTransition,
};
use crate::animation::Animation;
use crate::input::swipe_tracker::SwipeTracker;
use crate::utils::transaction::Transaction;

/// Time between two stacks while a key that turns the stacks view is held.
pub const STACKS_HOLD_STEP: Duration = Duration::from_millis(170);

/// Slow enough to still be moving when the next step of a held key arrives, so that the steps
/// merge into one even turn.
const STACKS_HOLD_ANIMATION: niri_config::Animation = niri_config::Animation {
    off: false,
    kind: niri_config::animations::Kind::Spring(niri_config::animations::SpringParams {
        damping_ratio: 1.,
        stiffness: 180,
        epsilon: 0.0001,
    }),
};

/// Finger travel on a touchpad that turns the stacks view by one stack.
const TURN_GESTURE_MOVEMENT: f64 = 260.;

/// Units of a switch offset for one unit of finger travel.
fn turn_gesture_scale(width: f64) -> f64 {
    width / TURN_GESTURE_MOVEMENT
}

impl<W: LayoutElement> Layout<W> {
    pub fn stacks(&self) -> Vec<niri_ipc::Stack> {
        if !self.options.layout.stacks.enabled {
            return Vec::new();
        }
        self.stacks
            .iter()
            .enumerate()
            .map(|(idx, stack)| {
                let monitor = self.monitors().find(|m| m.stack_id == Some(stack.id));
                niri_ipc::Stack {
                    id: stack.id,
                    idx: idx + 1,
                    name: stack.name.clone(),
                    output: monitor.map(|m| m.output_name().clone()),
                    is_active: monitor.is_some_and(|m| {
                        self.active_monitor_ref()
                            .is_some_and(|a| a.output() == m.output())
                    }),
                    workspace_ids: self
                        .stack_workspaces(stack.id)
                        .map(|ws| ws.id().get())
                        .collect(),
                }
            })
            .collect()
    }

    pub fn stack_for_output(&self, output: &Output) -> Option<u64> {
        self.monitors()
            .find(|m| m.output() == output)
            .and_then(|m| m.stack_id)
    }

    pub fn stack_workspaces(&self, id: u64) -> impl Iterator<Item = &Workspace<W>> {
        let shown = self
            .monitors()
            .filter(move |m| m.stack_id == Some(id))
            .flat_map(|m| m.workspaces.iter());
        let hidden = self
            .stacks
            .iter()
            .filter(move |c| c.id == id)
            .flat_map(|c| c.workspaces.iter());
        shown.chain(hidden)
    }

    pub fn stack_active_workspace(&self, id: u64) -> Option<WorkspaceId> {
        self.monitors()
            .find(|m| m.stack_id == Some(id))
            .map(|m| m.workspaces[m.active_workspace_idx].id())
            .or_else(|| {
                self.stacks
                    .iter()
                    .find(|c| c.id == id)
                    .and_then(|c| c.active_workspace)
            })
    }

    fn new_stack(&mut self, name: Option<String>, output: Option<String>, persistent: bool) -> u64 {
        let mut stack = Stack::new(name, output, persistent);
        let workspace = Workspace::new_no_outputs(self.clock.clone(), self.options.clone());
        stack.active_workspace = Some(workspace.id());
        stack.workspaces.push(workspace);
        let id = stack.id;
        self.stacks.push(stack);
        id
    }

    /// The name of a stack made without one, or whose typed name was cleared. Without a name it
    /// would disappear as soon as it is empty and hidden. It is shown as its place instead, so this
    /// one only tells stacks apart. Number 1 is left to the first stack.
    pub(super) fn default_stack_name(&self, renamed: Option<u64>) -> String {
        (2..)
            .map(|number| format!("Stack {number}"))
            .find(|name| !self.stack_name_is_taken(name, renamed))
            .unwrap()
    }

    fn stack_name_is_taken(&self, name: &str, renamed: Option<u64>) -> bool {
        let key = name_key(name);
        let others = self.stacks.iter().enumerate();
        let mut others = others.filter(|(_, stack)| Some(stack.id) != renamed);
        others.any(|(idx, stack)| {
            let automatic = stack.name.is_none().then(|| automatic_name(idx));
            let names = [&stack.name, &automatic, &stack.configured_name];
            let taken = names.iter().copied().flatten().any(|n| name_key(n) == key);
            taken
        })
    }

    /// No two stacks have the same name: a second "Work" becomes "Work 2".
    fn free_stack_name(&self, name: String, renamed: Option<u64>) -> String {
        if !self.stack_name_is_taken(&name, renamed) {
            return name;
        }
        if is_automatic_name(&name) {
            return self.default_stack_name(renamed);
        }
        (2..)
            .map(|number| format!("{name} {number}"))
            .find(|name| !self.stack_name_is_taken(name, renamed))
            .unwrap()
    }

    /// Give a hidden stack as many workspaces as the config declares for a screen, kept while
    /// empty.
    pub(super) fn fill_stack_workspaces(&mut self, id: u64) {
        let count = self.options.declared_workspaces;
        let Some(stack) = self.stacks.iter_mut().find(|c| c.id == id) else {
            return;
        };
        if count < 2 || stack.workspaces.is_empty() {
            return;
        }
        while stack.workspaces.len() < count {
            stack.workspaces.push(Workspace::new_no_outputs(
                self.clock.clone(),
                self.options.clone(),
            ));
        }
        for workspace in stack.workspaces.iter_mut().take(count) {
            workspace.set_stack_persistent(true);
        }
    }

    pub fn create_stack(&mut self, name: Option<String>) -> u64 {
        if !self.options.layout.stacks.enabled {
            return 0;
        }
        let name = name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        if let Some(existing) = name.as_ref().and_then(|name| {
            self.stacks
                .iter()
                .filter(|c| !is_automatic_name(name) || c.configured_name.is_some())
                .find(|c| c.name.as_ref() == Some(name) || c.configured_name.as_ref() == Some(name))
        }) {
            let id = existing.id;
            self.focus_stack(&WorkspaceReference::Id(id));
            return id;
        }
        // Every stack made on purpose has a name, so that it is saved and stays while it is empty.
        let name = match name {
            Some(name) => self.free_stack_name(name, None),
            None => self.default_stack_name(None),
        };
        let id = self.new_stack(Some(name), None, true);
        if let Some(stack) = self.stacks.iter_mut().find(|c| c.id == id) {
            stack.user_named = true;
        }
        self.fill_stack_workspaces(id);
        self.focus_stack(&WorkspaceReference::Id(id));
        id
    }

    pub fn set_stack_name(&mut self, reference: &WorkspaceReference, name: Option<String>) -> bool {
        if !self.options.layout.stacks.enabled {
            return false;
        }
        let name = name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty());
        let Some(index) = self
            .stacks
            .iter()
            .enumerate()
            .find(|(i, stack)| stack.matches_reference(reference, *i))
            .map(|(i, _)| i)
        else {
            return false;
        };
        let name = name.map(|name| self.free_stack_name(name, Some(self.stacks[index].id)));
        let stack = &mut self.stacks[index];
        stack.user_named = name.is_some();
        stack.persistent = stack.user_named
            || stack.configured_name.is_some()
            || stack
                .name
                .as_ref()
                .is_some_and(|old| self.options.layout.stacks.names.contains(old));
        stack.name = name;
        self.clear_retention_for_nonpersistent_stacks(false);
        self.clean_up_stacks();
        true
    }

    /// Reconcile configured names without dropping stacks on config reload.
    pub(super) fn configure_stacks(&mut self) {
        let names = self.options.layout.stacks.names.clone();
        for c in &mut self.stacks {
            if let Some(configured_name) = &c.configured_name {
                if names.contains(configured_name) {
                    c.persistent = true;
                } else {
                    c.configured_name = None;
                    c.persistent = c.user_named;
                }
            } else {
                c.persistent =
                    c.user_named || c.name.as_ref().is_some_and(|name| names.contains(name));
                if c.name.as_ref().is_some_and(|name| names.contains(name)) {
                    c.configured_name = c.name.clone();
                }
            }
        }
        if self.options.layout.stacks.enabled {
            for name in names {
                if !self.stacks.iter().any(|c| {
                    c.name.as_ref() == Some(&name) || c.configured_name.as_ref() == Some(&name)
                }) {
                    let id = self.new_stack(Some(name.clone()), None, true);
                    if let Some(stack) = self.stacks.iter_mut().find(|c| c.id == id) {
                        stack.configured_name = Some(name);
                    }
                }
            }
        }
        self.clear_retention_for_nonpersistent_stacks(true);
    }

    fn clear_retention_for_nonpersistent_stacks(&mut self, collapse_empty_switches: bool) {
        let nonpersistent_ids: Vec<_> = self
            .stacks
            .iter()
            .filter(|stack| !stack.persistent && !stack.for_screen)
            .map(|stack| stack.id)
            .collect();
        for stack in &mut self.stacks {
            if nonpersistent_ids.contains(&stack.id) {
                for workspace in &mut stack.workspaces {
                    workspace.set_stack_persistent(false);
                }
            }
        }
        if let MonitorSet::Normal { monitors, .. } = &mut self.monitor_set {
            for monitor in monitors {
                if monitor
                    .stack_id
                    .is_some_and(|id| nonpersistent_ids.contains(&id))
                {
                    if monitor.workspace_switch.is_some() {
                        // Keep the transient row-retention markers through the switch so an
                        // in-flight workspace pair still satisfies the monitor invariant.
                        continue;
                    }
                    for workspace in &mut monitor.workspaces {
                        workspace.set_stack_persistent(false);
                    }
                }
            }
        }
        for stack in &mut self.stacks {
            if !nonpersistent_ids.contains(&stack.id) {
                continue;
            }
            let active = stack.active_workspace;
            let last = stack.workspaces.last().map(Workspace::id);
            stack.workspaces.retain(|workspace| {
                workspace.has_workspace_contents()
                    || Some(workspace.id()) == active
                    || Some(workspace.id()) == last
            });
        }
        for monitor in self.monitors_mut() {
            if !monitor
                .stack_id
                .is_some_and(|id| nonpersistent_ids.contains(&id))
            {
                continue;
            }
            // Config reload can remove persisted retention from both empty boundary rows.
            // Cancel that empty switch before cleanup; explicit renames keep their transition
            // and defer removal of its retention markers until it finishes.
            if collapse_empty_switches
                && monitor.options.layout.empty_workspace_above_first
                && monitor.workspaces.len() == 2
                && monitor
                    .workspaces
                    .iter()
                    .all(|workspace| !workspace.has_workspace_contents())
            {
                monitor.workspace_switch = None;
                // The switch no longer needs the retention markers deferred above.
                for workspace in &mut monitor.workspaces {
                    workspace.set_stack_persistent(false);
                }
            }
            if monitor.workspace_switch.is_none() {
                monitor.clean_up_workspaces();
            }
        }
        let deferred_monitor_cleanup = self.monitors().any(|monitor| {
            monitor.workspace_switch.is_some()
                && monitor
                    .stack_id
                    .is_some_and(|id| nonpersistent_ids.contains(&id))
                && monitor
                    .workspaces
                    .iter()
                    .any(|workspace| workspace.stack_persistent())
        });
        self.deferred_stack_retention_cleanup = deferred_monitor_cleanup;
    }

    pub(super) fn flush_deferred_stack_retention(&mut self) {
        if !self.deferred_stack_retention_cleanup {
            return;
        }

        let nonpersistent_ids: Vec<_> = self
            .stacks
            .iter()
            .filter(|stack| !stack.persistent)
            .map(|stack| stack.id)
            .collect();
        let switch_ongoing = self.monitors().any(|monitor| {
            monitor.workspace_switch.is_some()
                && monitor
                    .stack_id
                    .is_some_and(|id| nonpersistent_ids.contains(&id))
        });
        if switch_ongoing {
            return;
        }

        self.deferred_stack_retention_cleanup = false;
        self.clear_retention_for_nonpersistent_stacks(false);
    }

    pub(super) fn transition_stacks(&mut self, enabled: bool) {
        let stacks_zoom = self.stacks_zoom();
        if enabled == self.options.layout.stacks.enabled {
            return;
        }
        self.stack_switch = None;
        self.stack_switch_pending = None;
        for stack in &mut self.stacks {
            for workspace in &mut stack.workspaces {
                workspace.set_stack_persistent(false);
            }
        }
        for monitor in self.monitors_mut() {
            monitor.stack_switch_active = false;
            monitor.stack_switch_offset_x = 0.;
            for workspace in &mut monitor.workspaces {
                workspace.set_stack_persistent(false);
            }
        }
        self.stack_pending_workspaces.clear();
        if enabled {
            let outputs: Vec<_> = self.monitors().map(|m| m.output.clone()).collect();
            for output in outputs {
                let id = self.new_stack(None, Some(output.name()), false);
                let stack = self.stacks.iter_mut().find(|c| c.id == id).unwrap();
                stack.home_output = Some(OutputId::new(&output));
                stack.workspaces.clear();
                self.monitors_mut()
                    .find(|m| m.output() == &output)
                    .unwrap()
                    .stack_id = Some(id);
            }
        } else {
            let mut stacks: Vec<_> = self.stacks.drain(..).flat_map(|c| c.workspaces).collect();
            let old = std::mem::take(&mut self.monitor_set);
            self.monitor_set = match old {
                MonitorSet::Normal {
                    monitors,
                    primary_idx,
                    active_monitor_idx,
                } => {
                    let outputs: Vec<_> = monitors
                        .iter()
                        .map(|m| {
                            (
                                m.output.clone(),
                                m.layout_config.clone(),
                                m.workspaces[m.active_workspace_idx].id(),
                            )
                        })
                        .collect();
                    for monitor in monitors {
                        stacks.extend(monitor.into_workspaces());
                    }
                    let mut assigned: Vec<Vec<Workspace<W>>> =
                        (0..outputs.len()).map(|_| Vec::new()).collect();
                    for ws in stacks.into_iter().filter(|ws| ws.has_windows_or_name()) {
                        let idx = outputs
                            .iter()
                            .position(|(output, _, _)| ws.original_output.matches(output))
                            .unwrap_or(primary_idx);
                        assigned[idx].push(ws);
                    }
                    let monitors = outputs
                        .into_iter()
                        .zip(assigned)
                        .map(|((output, layout, active), stack)| {
                            let mut mon = Monitor::new(
                                output,
                                stack,
                                Some(active),
                                self.clock.clone(),
                                self.options.clone(),
                                layout,
                            );
                            mon.overview_open = self.overview_open;
                            mon.set_overview_progress(self.overview_progress.as_ref(), stacks_zoom);
                            mon
                        })
                        .collect();
                    MonitorSet::Normal {
                        monitors,
                        primary_idx,
                        active_monitor_idx,
                    }
                }
                MonitorSet::NoOutputs { mut workspaces } => {
                    workspaces.extend(stacks.into_iter().filter(|ws| ws.has_windows_or_name()));
                    MonitorSet::NoOutputs { workspaces }
                }
            };
            self.stack_returns.clear();
        }
    }

    fn park_stack(
        &mut self,
        id: u64,
        mut workspaces: Vec<Workspace<W>>,
        active: Option<WorkspaceId>,
    ) {
        for ws in &mut workspaces {
            ws.set_output(None);
            ws.update_config(self.options.clone());
            ws.refresh(false, false);
            // A drag of the row ends here too: its pointer stays on the screen.
            ws.view_offset_gesture_end(None);
            // Peeking at the desktop belongs to the screen; no other one would end it.
            ws.tiles_mut().for_each(|tile| tile.sync_peek(false));
        }
        if let Some(c) = self.stacks.iter_mut().find(|c| c.id == id) {
            c.workspaces = workspaces;
            c.active_workspace = active;
        }
    }

    fn take_stack_monitor(
        &mut self,
        id: u64,
        output: Output,
        layout: Option<LayoutPart>,
    ) -> Monitor<W> {
        let stacks_zoom = self.stacks_zoom();
        let c = self.stacks.iter_mut().find(|c| c.id == id).unwrap();
        let stack = std::mem::take(&mut c.workspaces);
        let active = c.active_workspace;
        let mut mon = Monitor::new(
            output.clone(),
            Vec::new(),
            None,
            self.clock.clone(),
            self.options.clone(),
            layout,
        );
        if !stack.is_empty() {
            mon.workspaces = stack;
            mon.active_workspace_idx = active
                .and_then(|id| mon.workspaces.iter().position(|ws| ws.id() == id))
                .unwrap_or(0);
            for ws in &mut mon.workspaces {
                ws.set_output(Some(output.clone()));
                ws.update_config(mon.options.clone());
            }
            if mon
                .workspaces
                .last()
                .is_some_and(|ws| ws.has_workspace_contents())
            {
                mon.add_workspace_bottom();
            }
            if mon.options.layout.empty_workspace_above_first
                && mon
                    .workspaces
                    .first()
                    .is_some_and(|ws| ws.has_workspace_contents())
            {
                mon.add_workspace_top();
            }
            mon.restore_overlay_windows();
            mon.clean_up_workspaces();
        }
        mon.stack_id = Some(id);
        mon.overview_open = self.overview_open;
        mon.set_overview_progress(self.overview_progress.as_ref(), stacks_zoom);
        mon
    }

    pub(super) fn add_stack_output(&mut self, output: Output, layout: Option<LayoutPart>) {
        let had_outputs = self.monitors().next().is_some();
        self.remember_arrangement();
        let before = self.current_arrangement();
        let in_use = self.active_monitor_ref().and_then(|m| m.stack_id);
        self.configure_stacks();
        let name = output.name();
        let home_id = self
            .stacks
            .iter()
            .find(|c| {
                c.home_output
                    .as_ref()
                    .is_some_and(|home| home.matches(&output))
                    || c.original_output.as_deref() == Some(&name)
            })
            .map(|c| c.id);
        // The only screen shows what was used last, which outranks an unused configured startup
        // stack. A screen beside others gets a stack of its own instead: what is hidden was put
        // away, and may not be meant for whoever looks at a new screen.
        let recent_hidden_id = if home_id.is_none() && !had_outputs {
            self.stack_recent_use.iter().rev().copied().find(|id| {
                !self.monitors().any(|monitor| monitor.stack_id == Some(*id))
                    && self.stacks.iter().any(|stack| stack.id == *id)
            })
        } else {
            None
        };
        // A saved stack that the user named, does not belong to this output and was not shown since
        // login. It was beside this output's own stack, which is not saved while it has no name,
        // and must not take its place.
        let is_side_stack =
            |c: &Stack<W>| c.restored && c.user_named && c.configured_name.is_none();
        // Preserve configured ordering and first-home assignment when there is no MRU stack.
        let initial_config_id = if home_id.is_none()
            && recent_hidden_id.is_none()
            && self.monitors().next().is_none()
        {
            self.stacks
                .iter()
                .find(|c| c.original_output.is_none() && c.persistent && !is_side_stack(c))
                .map(|c| c.id)
        } else {
            None
        };
        let fallback_hidden_id =
            if home_id.is_none() && recent_hidden_id.is_none() && initial_config_id.is_none() {
                self.stacks
                    .iter()
                    .find(|stack| {
                        !is_side_stack(stack)
                            && (!had_outputs
                                || stack.configured_name.is_some()
                                    && !self.stack_recent_use.contains(&stack.id))
                            && !self
                                .monitors()
                                .any(|monitor| monitor.stack_id == Some(stack.id))
                    })
                    .map(|stack| stack.id)
            } else {
                None
            };
        let reused =
            home_id.is_none() && (recent_hidden_id.is_some() || fallback_hidden_id.is_some());
        let id = home_id
            .or(recent_hidden_id)
            .or(initial_config_id)
            .or(fallback_hidden_id)
            .unwrap_or_else(|| {
                let id = self.new_stack(None, Some(name.clone()), false);
                if had_outputs {
                    if let Some(stack) = self.stacks.iter_mut().find(|c| c.id == id) {
                        stack.for_screen = true;
                    }
                }
                if !had_outputs && self.stacks.iter().any(is_side_stack) {
                    // The output's own stack comes before the ones made beside it.
                    self.stacks.rotate_right(1);
                }
                id
            });
        // Only the initial configured workspaces retain upstream startup output routing.
        // Established stacks stay intact during subsequent hotplug.
        let pending = self.stack_pending_workspaces.clone();
        let mut arriving = Vec::new();
        for monitor in self.monitors_mut() {
            let mut from_monitor = Vec::new();
            for idx in (0..monitor.workspaces.len()).rev() {
                let ws = &monitor.workspaces[idx];
                if pending.contains(&ws.id()) && ws.original_output.matches(&output) {
                    from_monitor.push(monitor.remove_workspace_by_idx(idx));
                }
            }
            from_monitor.reverse();
            arriving.extend(from_monitor);
        }
        for stack in &mut self.stacks {
            if stack.id == id {
                continue;
            }
            let mut idx = 0;
            while idx < stack.workspaces.len() {
                let ws = &stack.workspaces[idx];
                if pending.contains(&ws.id()) && ws.original_output.matches(&output) {
                    arriving.push(stack.workspaces.remove(idx));
                } else {
                    idx += 1;
                }
            }
        }
        if !arriving.is_empty() {
            let stack = self.stacks.iter_mut().find(|c| c.id == id).unwrap();
            if !stack.workspaces.iter().any(|ws| ws.has_windows_or_name()) {
                stack.active_workspace = Some(arriving[0].id());
            }
            stack.workspaces.splice(0..0, arriving);
        }
        if self.stacks.iter().any(|c| c.id == id && c.for_screen) {
            self.fill_stack_workspaces(id);
        }
        let stack = self.stacks.iter_mut().find(|c| c.id == id).unwrap();
        if !reused {
            stack.original_output = Some(name.clone());
            stack.home_output = Some(OutputId::new(&output));
        }
        // A disconnected monitor's stack may currently be borrowed by another output.
        let borrower = self
            .monitors()
            .find(|m| m.stack_id == Some(id))
            .map(|m| m.output_name().clone());
        if let Some(borrower) = borrower {
            let fallback = self
                .stack_returns
                .remove(&borrower)
                .filter(|return_id| {
                    *return_id != id
                        && self.stacks.iter().any(|c| c.id == *return_id)
                        && !self.monitors().any(|m| m.stack_id == Some(*return_id))
                })
                .or_else(|| {
                    // A stack may have been swapped while both outputs were connected,
                    // before the unplug. Reuse the borrower's own hidden home in that case.
                    self.stacks
                        .iter()
                        .find(|c| {
                            c.id != id
                                && c.original_output.as_deref() == Some(&borrower)
                                && !self.monitors().any(|m| m.stack_id == Some(c.id))
                        })
                        .map(|c| c.id)
                })
                .or_else(|| {
                    self.stack_recent_use
                        .iter()
                        .rev()
                        .copied()
                        .find(|candidate| {
                            *candidate != id
                                && !self.monitors().any(|m| m.stack_id == Some(*candidate))
                                && self.stacks.iter().any(|c| c.id == *candidate)
                        })
                })
                .or_else(|| {
                    self.stacks
                        .iter()
                        .find(|stack| {
                            stack.id != id
                                && !self
                                    .monitors()
                                    .any(|monitor| monitor.stack_id == Some(stack.id))
                        })
                        .map(|stack| stack.id)
                })
                .unwrap_or_else(|| self.new_stack(None, Some(borrower.clone()), false));
            self.show_stack_on_output(&borrower, fallback);
        }
        let old = std::mem::take(&mut self.monitor_set);
        self.monitor_set = match old {
            MonitorSet::Normal {
                mut monitors,
                primary_idx,
                active_monitor_idx,
            } => {
                monitors.push(self.take_stack_monitor(id, output.clone(), layout));
                MonitorSet::Normal {
                    monitors,
                    primary_idx,
                    active_monitor_idx,
                }
            }
            MonitorSet::NoOutputs { workspaces } => {
                // Workspaces configured before the first output belong to its initial stack.
                if !workspaces.is_empty() {
                    let stack = self.stacks.iter_mut().find(|c| c.id == id).unwrap();
                    let focus_initial = !stack.workspaces.iter().any(|ws| ws.has_windows());
                    stack.workspaces.splice(0..0, workspaces);
                    if focus_initial {
                        stack.active_workspace = stack.workspaces.first().map(|ws| ws.id());
                    }
                }
                let mon = self.take_stack_monitor(id, output.clone(), layout);
                MonitorSet::Normal {
                    monitors: vec![mon],
                    primary_idx: 0,
                    active_monitor_idx: 0,
                }
            }
        };
        let assigned: Vec<_> = self
            .stack_workspaces(id)
            .filter(|ws| ws.original_output.matches(&output))
            .map(|ws| ws.id())
            .collect();
        self.stack_pending_workspaces
            .retain(|id| !assigned.contains(id));
        if !had_outputs {
            let detached: Vec<_> = self
                .stacks
                .iter()
                .flat_map(|stack| {
                    stack.workspaces.iter().flat_map(|workspace| {
                        workspace
                            .tiles()
                            .filter(|tile| tile.pinned || tile.scratchpad)
                            .map(|tile| tile.window().id().clone())
                    })
                })
                .collect();
            for id in detached {
                let Some(removed) = self.remove_window(&id, Transaction::new()) else {
                    continue;
                };
                let scratchpad = removed.tile.scratchpad;
                if let Some(monitor) = self.monitor_for_output_mut(&output) {
                    monitor.pinned_workspace.add_overlay_tile(
                        removed.tile,
                        WorkspaceAddWindowTarget::Auto,
                        ActivateWindow::No,
                        removed.width,
                        removed.is_full_width,
                    );
                }
                if scratchpad {
                    self.scratchpad_active = Some(id);
                }
            }
        }
        self.restore_arrangement(before, in_use);
        self.flush_deferred_stack_retention();
        self.update_hidden_stack_sizes();
    }

    /// Hidden stacks are drawn in the stacks view, at the size they would be shown at.
    pub(super) fn update_hidden_stack_sizes(&mut self) {
        let Some(fallback) = self.active_output().cloned() else {
            return;
        };
        let outputs: Vec<_> = self.outputs().cloned().collect();
        for stack in &mut self.stacks {
            for workspace in &mut stack.workspaces {
                workspace.update_hidden_size(&outputs, &fallback);
            }
        }
    }

    pub(super) fn remove_stack_output(&mut self, output: &Output) {
        self.remember_arrangement();
        self.arrangement_undo = None;
        let was_in_use = self.active_output() == Some(output);
        if self
            .stack_switch_pending
            .as_ref()
            .is_some_and(|(pending_output, _, _)| pending_output == output)
        {
            self.stack_switch_pending = None;
        }
        if self
            .stack_switch
            .as_ref()
            .is_some_and(|transition| transition.output == *output)
        {
            self.stack_switch = None;
        }
        let MonitorSet::Normal {
            mut monitors,
            mut primary_idx,
            mut active_monitor_idx,
        } = std::mem::take(&mut self.monitor_set)
        else {
            panic!("no outputs");
        };
        let idx = monitors
            .iter()
            .position(|m| m.output() == output)
            .expect("unknown output");
        let mut mon = monitors.remove(idx);
        let id = mon.stack_id.unwrap();
        let active = mon
            .workspaces
            .get(mon.active_workspace_idx)
            .map(|ws| ws.id());
        // Output overlays follow the surviving output, independently of which stack
        // happened to be shown on the disconnected monitor.
        if !monitors.is_empty() {
            let mut overlay = mon.take_pinned_workspace();
            let target_idx = primary_idx.saturating_sub(usize::from(primary_idx >= idx));
            let target = &mut monitors[target_idx];
            let ids: Vec<_> = overlay
                .windows()
                .map(|window| window.id().clone())
                .collect();
            for id in ids {
                let removed = overlay.remove_tile(&id, Transaction::new());
                target.pinned_workspace.add_overlay_tile(
                    removed.tile,
                    WorkspaceAddWindowTarget::Auto,
                    ActivateWindow::No,
                    removed.width,
                    removed.is_full_width,
                );
            }
        }
        self.park_stack(id, mon.into_stack_workspaces(), active);
        primary_idx = primary_idx.saturating_sub(usize::from(primary_idx >= idx));
        active_monitor_idx =
            active_monitor_idx.saturating_sub(usize::from(active_monitor_idx >= idx));
        self.monitor_set = if monitors.is_empty() {
            MonitorSet::NoOutputs { workspaces: vec![] }
        } else {
            MonitorSet::Normal {
                monitors,
                primary_idx,
                active_monitor_idx,
            }
        };
        self.stack_returns.remove(&output.name());
        self.show_used_stack_instead_of_empty(id, was_in_use);
        self.clean_up_stacks();
        self.flush_deferred_stack_retention();
    }

    pub(super) fn show_stack_on_output(&mut self, output_name: &str, id: u64) {
        let Some((old_id, output, layout)) = self
            .monitors()
            .find(|m| m.output_name() == output_name)
            .map(|m| (m.stack_id, m.output.clone(), m.layout_config.clone()))
        else {
            return;
        };
        if old_id == Some(id) {
            return;
        }
        let other = self
            .monitors()
            .find(|m| m.stack_id == Some(id))
            .map(|m| m.output_name().clone());
        if let Some(other) = other {
            // Keep one stack per output: switching to an already shown stack swaps stacks.
            let old_id = old_id.unwrap();
            let placeholder = self.new_stack(None, None, false);
            self.show_stack_on_output(&other, placeholder);
            self.show_stack_on_output(output_name, id);
            self.show_stack_on_output(&other, old_id);
            self.clean_up_stacks();
            return;
        }
        let mut stack = Vec::new();
        let mut active = None;
        let mut pinned = None;
        if let Some(mon) = self.monitors_mut().find(|m| m.output_name() == output_name) {
            active = mon
                .workspaces
                .get(mon.active_workspace_idx)
                .map(|ws| ws.id());
            stack = std::mem::take(&mut mon.workspaces);
            pinned = Some((mon.take_pinned_workspace(), mon.pinned_is_active));
        }
        if let Some(old) = old_id {
            self.park_stack(old, stack, active);
        }
        let mut new_monitor = self.take_stack_monitor(id, output, layout);
        if let Some((pinned, was_active)) = pinned {
            new_monitor.set_pinned_workspace(pinned);
            new_monitor.pinned_is_active = was_active;
        }
        if let Some(mon) = self.monitors_mut().find(|m| m.output_name() == output_name) {
            *mon = new_monitor;
        }
    }

    pub fn focus_stack(&mut self, reference: &WorkspaceReference) {
        self.stack_switch_pending = None;
        if let Some(transition) = self.stack_switch.take() {
            if let Some(monitor) = self.monitor_for_output_mut(&transition.output) {
                monitor.stack_switch_active = false;
                monitor.stack_switch_offset_x = 0.;
            }
        }
        let Some(output) = self.active_output().cloned() else {
            return;
        };
        self.focus_stack_on_output(&output, reference);
    }

    /// Switch stacks with the same horizontal transition used by the swipe gesture.
    pub fn focus_stack_animated(&mut self, reference: &WorkspaceReference, next: Option<bool>) {
        if self.options.animations.off || self.options.animations.workspace_switch.0.off {
            self.stack_switch_pending = None;
            self.focus_stack(reference);
            return;
        }
        let Some(output) = self.active_output().cloned() else {
            return;
        };
        let Some(target) = self
            .stacks
            .iter()
            .enumerate()
            .find(|(index, stack)| stack.matches_reference(reference, *index))
            .map(|(_, stack)| stack.id)
        else {
            return;
        };
        let Some(current) = self
            .monitor_for_output(&output)
            .and_then(|monitor| monitor.stack_id)
        else {
            return;
        };
        if target == current {
            self.stack_switch_pending = None;
            return;
        }
        let requested_next = next.unwrap_or_else(|| {
            let current_idx = self
                .stacks
                .iter()
                .position(|stack| stack.id == current)
                .unwrap_or(0);
            let target_idx = self
                .stacks
                .iter()
                .position(|stack| stack.id == target)
                .unwrap_or(0);
            target_idx > current_idx
        });
        if self.stacks_view_is_open() {
            self.turn_stacks_to(&output, target, current, requested_next, next);
            return;
        }
        if self.stack_switch.as_ref().is_some_and(|transition| {
            transition.output == output
                && (self.stack_switch_pending.is_some()
                    || (transition.current_id != target && transition.other_id != Some(target)))
                && matches!(&transition.offset, StackSwitchOffset::Animation(animation) if !animation.is_done())
        }) {
            self.stack_switch_pending = Some((output, target, requested_next));
            return;
        }
        let positions = self
            .stack_switch
            .as_ref()
            .filter(|transition| transition.output == output)
            .map(|transition| {
                let current_x = transition.offset();
                let other_x = current_x + transition.other_offset_delta;
                (
                    transition.current_id,
                    current_x,
                    transition.other_id.map(|id| (id, other_x)),
                )
            });
        let side = requested_next;
        let width = output_size(&output).w;
        let current_x = positions
            .and_then(|(id, x, other)| {
                if id == current {
                    Some(x)
                } else {
                    other
                        .filter(|(other_id, _)| *other_id == current)
                        .map(|(_, x)| x)
                }
            })
            .unwrap_or(0.);
        let target_x = positions
            .and_then(|(id, x, other)| {
                if id == target {
                    Some(x)
                } else {
                    other
                        .filter(|(other_id, _)| *other_id == target)
                        .map(|(_, x)| x)
                }
            })
            .unwrap_or(if side { width } else { -width });
        let old = self.stack_switch.take();
        self.stack_switch_pending = None;
        if let Some(old) = old {
            if old.output != output {
                if let Some(monitor) = self.monitor_for_output_mut(&old.output) {
                    monitor.stack_switch_active = false;
                    monitor.stack_switch_offset_x = 0.;
                }
            }
        }
        let duration = self.options.animations.workspace_switch.0;
        self.stack_switch = Some(StackSwitchTransition {
            output: output.clone(),
            current_id: target,
            other_id: Some(current),
            other_offset_delta: current_x - target_x,
            side: if side { 1. } else { -1. },
            offset: StackSwitchOffset::Animation(Animation::new(
                self.clock.clone(),
                target_x,
                0.,
                0.,
                duration,
            )),
            turn: false,
            held: false,
        });
        self.focus_stack_on_output(&output, &WorkspaceReference::Id(target));
    }

    /// Turn the carousel of the stacks view until `target` is in the middle. A turn that is still
    /// going continues from its place at its speed, so steps in quick succession make one movement.
    fn turn_stacks_to(
        &mut self,
        output: &Output,
        target: u64,
        current: u64,
        side: bool,
        next: Option<bool>,
    ) {
        let width = output_size(output).w;
        let step = if side { width } else { -width };
        let distance = self.stacks_turn_to(output, target, next).unwrap_or(step);
        self.keep_stack();
        let held = self.stacks_rotation_held();
        self.stack_switch_pending = None;
        let old = self.stack_switch.take();
        let (from, velocity) = match &old {
            Some(old) if old.output == *output => (
                old.offset(),
                match &old.offset {
                    StackSwitchOffset::Animation(animation) => animation.velocity(),
                    StackSwitchOffset::Gesture { .. } => 0.,
                    StackSwitchOffset::Turn { tracker, .. } => {
                        -tracker.velocity() * turn_gesture_scale(width)
                    }
                },
            ),
            _ => (0., 0.),
        };
        if let Some(old) = old.filter(|old| old.output != *output) {
            if let Some(monitor) = self.monitor_for_output_mut(&old.output) {
                monitor.stack_switch_active = false;
                monitor.stack_switch_offset_x = 0.;
            }
        }
        let config = if held {
            STACKS_HOLD_ANIMATION
        } else {
            self.options.animations.workspace_switch.0
        };
        self.stack_switch = Some(StackSwitchTransition {
            output: output.clone(),
            current_id: target,
            other_id: Some(current),
            other_offset_delta: -step,
            side: step.signum(),
            offset: StackSwitchOffset::Animation(Animation::new(
                self.clock.clone(),
                from + distance,
                0.,
                velocity,
                config,
            )),
            turn: true,
            held,
        });
        self.focus_stack_on_output(output, &WorkspaceReference::Id(target));
    }

    /// Start turning the stacks view with the fingers.
    pub fn stacks_turn_gesture_begin(&mut self, output: &Output) -> bool {
        let Some(shown) = self.stack_for_output(output) else {
            return false;
        };
        if !self.stacks_view_is_open() || self.next_stack(shown, true, output, true).is_none() {
            return false;
        }
        self.keep_stack();
        self.focus_output(output);
        self.stack_switch_pending = None;
        // Catch a turn that is still going.
        let offset = match self.stack_switch.take() {
            Some(old) if old.output == *output => old.offset(),
            Some(old) => {
                if let Some(monitor) = self.monitor_for_output_mut(&old.output) {
                    monitor.stack_switch_active = false;
                    monitor.stack_switch_offset_x = 0.;
                }
                0.
            }
            None => 0.,
        };
        self.stack_switch = Some(StackSwitchTransition {
            output: output.clone(),
            current_id: shown,
            other_id: None,
            other_offset_delta: 0.,
            side: 1.,
            offset: StackSwitchOffset::Turn {
                offset,
                tracker: SwipeTracker::new(),
            },
            turn: true,
            // Like a held key, the fingers can go either way at any time.
            held: true,
        });
        true
    }

    /// Turn the stacks by finger travel; a positive one brings the next stacks in.
    pub fn stacks_turn_gesture_update(
        &mut self,
        delta: f64,
        timestamp: Duration,
    ) -> Option<Output> {
        let transition = self.stack_switch.as_mut()?;
        let output = transition.output.clone();
        let StackSwitchOffset::Turn { offset, tracker } = &mut transition.offset else {
            return None;
        };
        tracker.push(delta, timestamp);
        *offset -= delta * turn_gesture_scale(output_size(&output).w);
        let offset = *offset;
        self.settle_turn(&output, offset);
        Some(output)
    }

    /// Make the stack nearest to the middle the shown one, without moving anything.
    fn settle_turn(&mut self, output: &Output, mut offset: f64) {
        if let Some(StackSwitchTransition {
            offset: StackSwitchOffset::Turn { offset: value, .. },
            ..
        }) = &mut self.stack_switch
        {
            *value = offset;
        }
        // A fast swipe can pass several stacks at once, but never more than go round.
        for _ in 0..self.stacks.len() {
            let Some(shown) = self.stack_for_output(output) else {
                return;
            };
            let next = offset < 0.;
            let Some(target) = self.next_stack(shown, next, output, true) else {
                return;
            };
            let Some(step) = self.stacks_turn_to(output, target, Some(next)) else {
                return;
            };
            if offset.abs() <= step.abs() / 2. {
                return;
            }
            offset += step;
            if let Some(transition) = &mut self.stack_switch {
                transition.current_id = target;
                transition.other_id = Some(shown);
                if let StackSwitchOffset::Turn { offset: value, .. } = &mut transition.offset {
                    *value = offset;
                }
            }
            self.focus_stack_on_output(output, &WorkspaceReference::Id(target));
        }
    }

    /// Let go of the stacks: they glide on with the speed of the fingers and stop at one.
    pub fn stacks_turn_gesture_end(&mut self) -> Option<Output> {
        let transition = self.stack_switch.as_mut()?;
        let output = transition.output.clone();
        let now = self.clock.now_unadjusted();
        let StackSwitchOffset::Turn { offset, tracker } = &mut transition.offset else {
            return None;
        };
        // Fingers that rested before letting go have no speed left.
        tracker.push(0., now);
        let scale = turn_gesture_scale(output_size(&output).w);
        let velocity = -tracker.velocity() * scale;
        let glide = -(tracker.projected_end_pos() - tracker.pos()) * scale;
        let from = *offset;
        self.settle_turn(&output, from + glide);
        // What is left to turn is where it was, seen from the stack it will stop at.
        let transition = self.stack_switch.as_mut()?;
        let end = transition.offset() - glide;
        transition.offset = StackSwitchOffset::Animation(Animation::new(
            self.clock.clone(),
            end,
            0.,
            velocity,
            self.options.animations.workspace_switch.0,
        ));
        Some(output)
    }

    pub fn focus_stack_on_output(&mut self, output: &Output, reference: &WorkspaceReference) {
        if !self.options.layout.stacks.enabled {
            return;
        }
        let Some(id) = self
            .stacks
            .iter()
            .enumerate()
            .find(|(i, c)| c.matches_reference(reference, *i))
            .map(|(_, c)| c.id)
        else {
            return;
        };
        self.stack_recent_use.retain(|recent| *recent != id);
        self.stack_recent_use.push(id);
        let Some((name, old)) = self
            .monitors()
            .find(|monitor| monitor.output() == output)
            .map(|m| (m.output_name().clone(), m.stack_id))
        else {
            return;
        };
        // Focusing the already shown stack is a no-op. In particular, do not record a borrowed
        // stack as its own return target.
        if old == Some(id) {
            return;
        }
        let borrowed = self.stacks.iter().find(|c| c.id == id).is_some_and(|c| {
            c.home_output
                .as_ref()
                .is_some_and(|home| !self.monitors().any(|m| home.matches(m.output())))
        });
        if borrowed {
            if let Some(old) = old {
                self.stack_returns.entry(name.clone()).or_insert(old);
            }
        } else {
            self.stack_returns.remove(&name);
        }
        self.show_stack_on_output(&name, id);
        self.clean_up_stacks();
    }

    /// The next stack in order after `from`. Switching skips the ones on other screens: stepping
    /// through stacks must not change what those show.
    fn next_stack(&self, from: u64, next: bool, output: &Output, skip_shown: bool) -> Option<u64> {
        let idx = self.stacks.iter().position(|c| c.id == from)?;
        let len = self.stacks.len();
        (1..len)
            .map(|step| if next { step } else { len - step })
            .map(|step| self.stacks[(idx + step) % len].id)
            .find(|id| {
                !skip_shown
                    || !self
                        .monitors()
                        .any(|m| m.output() != output && m.stack_id == Some(*id))
            })
    }

    fn adjacent_stack(&self, next: bool, skip_shown: bool) -> Option<u64> {
        let active_output = self.active_output()?;
        let current = self
            .stack_switch_pending
            .as_ref()
            .filter(|(output, _, _)| output == active_output)
            .map(|(_, id, _)| *id)
            .or_else(|| {
                self.active_monitor_ref()
                    .and_then(|monitor| monitor.stack_id)
            })?;
        self.next_stack(current, next, active_output, skip_shown)
    }

    pub fn stack_switch_gesture_begin(&mut self, output: &Output) -> bool {
        if !self.options.layout.stacks.enabled
            || self.overview_open
            || !self.stack_switch_gesture_available(output)
        {
            return false;
        }
        self.stack_switch_pending = None;
        let Some(current_id) = self
            .monitor_for_output(output)
            .and_then(|monitor| monitor.stack_id)
        else {
            return false;
        };
        let previous = self.stack_switch.take();
        let (base, other_id, side, other_offset_delta) = if let Some(previous) = previous {
            if previous.output == *output {
                (
                    previous.offset(),
                    previous.other_id,
                    previous.side,
                    previous.other_offset_delta,
                )
            } else {
                if let Some(monitor) = self.monitor_for_output_mut(&previous.output) {
                    monitor.stack_switch_offset_x = 0.;
                    monitor.stack_switch_active = false;
                }
                (0., None, 0., 0.)
            }
        } else {
            (0., None, 0., 0.)
        };
        self.stack_switch = Some(StackSwitchTransition {
            output: output.clone(),
            current_id,
            other_id,
            other_offset_delta,
            side,
            offset: StackSwitchOffset::Gesture {
                base,
                tracker: SwipeTracker::new(),
            },
            turn: false,
            held: false,
        });
        true
    }

    pub fn stack_switch_gesture_available(&self, output: &Output) -> bool {
        self.options.layout.stacks.enabled
            && !self.overview_open
            && self
                .monitor_for_output(output)
                .and_then(|monitor| monitor.stack_id)
                .and_then(|id| self.next_stack(id, true, output, true))
                .is_some()
    }

    pub fn stack_switch_gesture_update(
        &mut self,
        delta_x: f64,
        timestamp: Duration,
    ) -> Option<Output> {
        let transition = self.stack_switch.as_mut()?;
        let StackSwitchOffset::Gesture { base, tracker } = &mut transition.offset else {
            return None;
        };
        tracker.push(delta_x, timestamp);
        let movement = tracker.pos();
        let width = output_size(&transition.output).w;
        let offset = (*base + movement * width / WORKSPACE_GESTURE_MOVEMENT).clamp(-width, width);
        if offset.abs() >= 1. {
            let next = offset < 0.;
            let side = if next { 1. } else { -1. };
            let (current, output) = (transition.current_id, transition.output.clone());
            let other = self.next_stack(current, next, &output, true);
            let transition = self.stack_switch.as_mut()?;
            transition.other_id = other;
            transition.side = side;
            transition.other_offset_delta = side * width;
        }
        let output = self.stack_switch.as_ref()?.output.clone();
        if let Some(monitor) = self.monitor_for_output_mut(&output) {
            monitor.stack_switch_offset_x = offset;
            monitor.stack_switch_active = true;
        }
        Some(output)
    }

    pub fn stack_switch_gesture_end(&mut self, cancelled: bool) -> Option<Output> {
        let mut transition = self.stack_switch.take()?;
        let offset = transition.offset();
        let StackSwitchOffset::Gesture { base, mut tracker } = transition.offset else {
            self.stack_switch = Some(transition);
            return None;
        };
        tracker.push(0., self.clock.now_unadjusted());
        let output = transition.output.clone();
        let width = output_size(&output).w;
        let projected = (base + tracker.projected_end_pos() * width / WORKSPACE_GESTURE_MOVEMENT)
            .clamp(-width, width);
        let commit = !cancelled
            && transition.other_id.is_some()
            && ((transition.side > 0. && projected <= -width * 0.45)
                || (transition.side < 0. && projected >= width * 0.45));
        if commit {
            let target = transition.other_id.unwrap();
            let source = transition.current_id;
            self.focus_stack_on_output(&output, &WorkspaceReference::Id(target));
            transition.current_id = target;
            transition.other_id = Some(source);
            transition.other_offset_delta = -transition.side * width;
            transition.offset = StackSwitchOffset::Animation(Animation::new(
                self.clock.clone(),
                offset + transition.side * width,
                0.,
                tracker.velocity() * width / WORKSPACE_GESTURE_MOVEMENT,
                self.options.animations.workspace_switch.0,
            ));
        } else {
            transition.other_offset_delta = transition.side * width;
            transition.offset = StackSwitchOffset::Animation(Animation::new(
                self.clock.clone(),
                offset,
                0.,
                tracker.velocity() * width / WORKSPACE_GESTURE_MOVEMENT,
                self.options.animations.workspace_switch.0,
            ));
        }
        let done = matches!(&transition.offset, StackSwitchOffset::Animation(animation) if animation.is_done());
        if done {
            if let Some(monitor) = self.monitor_for_output_mut(&output) {
                monitor.stack_switch_offset_x = 0.;
                monitor.stack_switch_active = false;
            }
        } else {
            self.stack_switch = Some(transition);
        }
        Some(output)
    }

    pub fn cancel_stack_switch(&mut self) -> Option<Output> {
        self.stack_switch_pending = None;
        let transition = self.stack_switch.take()?;
        let output = transition.output;
        if let Some(monitor) = self.monitor_for_output_mut(&output) {
            monitor.stack_switch_offset_x = 0.;
            monitor.stack_switch_active = false;
        }
        Some(output)
    }

    pub fn stack_switch_render_workspace(&self, output: &Output) -> Option<(&Workspace<W>, f64)> {
        let transition = self.stack_switch.as_ref()?;
        if transition.output != *output {
            return None;
        }
        let id = transition.other_id?;
        let workspace_id = self.stack_active_workspace(id)?;
        let workspace = self
            .stack_workspaces(id)
            .find(|ws| ws.id() == workspace_id)?;
        Some((
            workspace,
            transition.offset() + transition.other_offset_delta,
        ))
    }

    /// Return the render scale and offset for a workspace participating in a stack swipe.
    /// The incoming workspace may be leased from another output with a different size.
    pub fn stack_switch_transform_for_workspace(
        &self,
        output: &Output,
        workspace_id: u64,
    ) -> Option<(f64, smithay::utils::Point<f64, smithay::utils::Logical>)> {
        let monitor = self.monitor_for_output(output)?;
        let Some(transition) = self
            .stack_switch
            .as_ref()
            .filter(|transition| transition.output == *output)
        else {
            return (monitor.active_workspace_ref().id().get() == workspace_id)
                .then_some((1., smithay::utils::Point::default()));
        };

        if monitor.active_workspace_ref().id().get() == workspace_id {
            return Some((1., smithay::utils::Point::from((transition.offset(), 0.))));
        }

        let (workspace, x_offset) = self.stack_switch_render_workspace(output)?;
        if workspace.id().get() != workspace_id {
            return None;
        }
        Some(super::stack_switch_fit(
            output_size(output),
            workspace.view_size(),
            x_offset,
        ))
    }

    pub fn stack_switch_workspace_x_offset(
        &self,
        output: &Output,
        workspace_id: u64,
    ) -> Option<f64> {
        let transition = self
            .stack_switch
            .as_ref()
            .filter(|transition| transition.output == *output)?;
        if self
            .monitor_for_output(output)
            .is_some_and(|monitor| monitor.active_workspace_ref().id().get() == workspace_id)
        {
            return Some(transition.offset());
        }
        self.stack_switch_render_workspace(output)
            .filter(|(workspace, _)| workspace.id().get() == workspace_id)
            .map(|(_, x_offset)| x_offset)
    }

    pub fn stack_switch_involves_workspace(&self, output: &Output, workspace_id: u64) -> bool {
        let Some(transition) = self
            .stack_switch
            .as_ref()
            .filter(|transition| transition.output == *output)
        else {
            return false;
        };
        self.monitor_for_output(output)
            .is_some_and(|monitor| monitor.active_workspace_ref().id().get() == workspace_id)
            || transition.other_id.is_some_and(|id| {
                self.stack_active_workspace(id)
                    .is_some_and(|active| active.get() == workspace_id)
            })
    }

    pub(super) fn update_stack_switch_render_state(&mut self) {
        let finished = self.stack_switch.as_ref().is_some_and(|transition| {
            matches!(&transition.offset, StackSwitchOffset::Animation(animation) if animation.is_done())
        });
        let pending = if finished {
            self.stack_switch_pending.take()
        } else {
            None
        };
        if finished {
            self.stack_switch = None;
        }
        let transition = self.stack_switch.as_ref().map(|transition| {
            let offset = transition.offset() * self.stacks_switch_scale(&transition.output);
            (transition.output.clone(), offset)
        });
        if let Some((_, offset)) = &transition {
            self.note_stacks_rotation(*offset);
        }
        let transition = transition.map(|(output, offset)| {
            let offset = self.wrap_stacks_offset(&output, offset);
            (output, offset)
        });
        if let MonitorSet::Normal { monitors, .. } = &mut self.monitor_set {
            for monitor in monitors {
                if let Some((output, offset)) = &transition {
                    if monitor.output() == output {
                        monitor.stack_switch_active = true;
                        monitor.stack_switch_offset_x = *offset;
                        continue;
                    }
                }
                monitor.stack_switch_active = false;
                monitor.stack_switch_offset_x = 0.;
            }
        }
        if finished {
            if let Some((output, id, next)) = pending {
                if self.active_output() == Some(&output) {
                    self.focus_stack_animated(&WorkspaceReference::Id(id), Some(next));
                } else {
                    self.clean_up_stacks();
                }
            } else {
                self.clean_up_stacks();
            }
        }
    }
    pub fn focus_stack_next(&mut self) {
        if let Some(id) = self.adjacent_stack(true, true) {
            self.focus_stack_animated(&WorkspaceReference::Id(id), Some(true));
        }
    }
    pub fn focus_stack_previous(&mut self) {
        if let Some(id) = self.adjacent_stack(false, true) {
            self.focus_stack_animated(&WorkspaceReference::Id(id), Some(false));
        }
    }
    /// Delete a stack; its workspaces with windows move to a neighbouring hidden stack, which is
    /// then shown in its place. The last stack stays, and so does one with no hidden stack to take
    /// its windows.
    pub(super) fn stack_to_change(&self, reference: Option<&WorkspaceReference>) -> Option<u64> {
        match reference {
            Some(reference) => {
                let mut stacks = self.stacks.iter().enumerate();
                let found = stacks.find(|(idx, stack)| stack.matches_reference(reference, *idx));
                found.map(|(_, stack)| stack.id)
            }
            None => self.active_monitor_ref().and_then(|m| m.stack_id),
        }
    }

    /// Whether a stack can be deleted: every screen needs one.
    pub(super) fn can_delete_stack(&self, id: u64) -> bool {
        self.options.layout.stacks.enabled
            && self.stacks.len() > self.monitors().count().max(1)
            && self.stacks.iter().any(|stack| stack.id == id)
    }

    pub(super) fn stack_window_count(&self, id: u64) -> usize {
        self.stack_workspaces(id)
            .map(|ws| ws.windows().count())
            .sum()
    }

    /// Delete a stack, by default the focused one, and close its windows. Returns its name and the
    /// windows, for the caller to ask them to close. The stack goes with the last of them. A
    /// program that stays, because it asks about unsaved work, keeps the stack.
    pub fn delete_stack(
        &mut self,
        reference: Option<&WorkspaceReference>,
    ) -> Option<(String, Vec<W::Id>)> {
        let id = self.stack_to_change(reference)?;
        if !self.can_delete_stack(id) || self.interactive_move.is_some() {
            return None;
        }
        let name = self.stack_label(id);
        let windows: Vec<_> = self
            .stack_workspaces(id)
            .flat_map(|ws| ws.windows())
            .map(|window| window.id().clone())
            .collect();
        if windows.is_empty() {
            self.remove_empty_stack(id);
        } else {
            let until = self.clock.now_unadjusted() + STACK_CLOSING_TIME;
            self.stacks_closing.retain(|(closing, _)| *closing != id);
            self.stacks_closing.push((id, until));
        }
        Some((name, windows))
    }

    /// Remove the stacks being deleted whose windows are gone by now.
    pub(super) fn finish_closing_stacks(&mut self) {
        if self.stacks_closing.is_empty() {
            return;
        }
        let now = self.clock.now_unadjusted();
        for (id, until) in std::mem::take(&mut self.stacks_closing) {
            if !self.stacks.iter().any(|stack| stack.id == id) {
                continue;
            }
            if now > until {
                debug!("a stack stays, as it still has windows");
            } else if !self.remove_empty_stack(id) {
                self.stacks_closing.push((id, until));
            }
        }
    }

    /// Remove a stack without windows. A screen showing it gets the nearest previous stack that is
    /// on no screen.
    fn remove_empty_stack(&mut self, id: u64) -> bool {
        if !self.can_delete_stack(id)
            || self.interactive_move.is_some()
            || self.stack_workspaces(id).any(|ws| ws.has_windows())
        {
            return false;
        }
        let index = self.stacks.iter().position(|c| c.id == id).unwrap();
        let len = self.stacks.len();
        // The previous stack first, so that deleting a new stack returns to where it was made.
        let others = || (1..len).map(|step| self.stacks[(index + len - step) % len].id);
        let hidden = others().find(|id| !self.monitors().any(|m| m.stack_id == Some(*id)));
        let Some(target) = hidden.or_else(|| others().next()) else {
            return false;
        };
        self.stack_switch_pending = None;
        if let Some(transition) = self.stack_switch.take() {
            if let Some(monitor) = self.monitor_for_output_mut(&transition.output) {
                monitor.stack_switch_active = false;
                monitor.stack_switch_offset_x = 0.;
            }
        }
        let shown_on = self
            .monitors()
            .find(|m| m.stack_id == Some(id))
            .map(|m| m.output_name().clone());
        if let Some(output) = &shown_on {
            // More stacks than screens, so there is a hidden one to show instead.
            self.show_stack_on_output(output, target);
        }
        let index = self.stacks.iter().position(|c| c.id == id).unwrap();
        let removed = self.stacks.remove(index);
        let into = self.stacks.iter_mut().find(|c| c.id == target).unwrap();
        if into.home_output.is_none() {
            into.home_output = removed.home_output;
            into.original_output = into.original_output.take().or(removed.original_output);
        }
        self.pass_on_declared_workspaces(removed.workspaces, target);
        for back in self.stack_returns.values_mut() {
            if *back == id {
                *back = target;
            }
        }
        self.stack_recent_use.retain(|recent| *recent != id);
        self.clean_up_stacks();
        info!("deleted a stack");
        true
    }

    /// The config would make its workspaces again when it is next read, in front of those of some
    /// stack. So their names go on to the workspaces of `target`, in order.
    fn pass_on_declared_workspaces(&mut self, removed: Vec<Workspace<W>>, target: u64) {
        let declared = &self.options.declared_workspace_names;
        let mut declared: Vec<_> = removed
            .into_iter()
            .filter(|ws| ws.name().is_some_and(|name| declared.contains(name)))
            .collect();
        if declared.is_empty() {
            return;
        }
        let monitors = match &mut self.monitor_set {
            MonitorSet::Normal { monitors, .. } => monitors.as_mut_slice(),
            MonitorSet::NoOutputs { .. } => &mut [],
        };
        let mut monitor = monitors.iter_mut().find(|m| m.stack_id == Some(target));
        let output = monitor.as_ref().map(|monitor| monitor.output().clone());
        let stack = self.stacks.iter_mut().find(|c| c.id == target);
        let workspaces = match (&mut monitor, stack) {
            (Some(monitor), _) => &mut monitor.workspaces,
            (None, Some(stack)) => &mut stack.workspaces,
            (None, None) => return,
        };
        for ws in workspaces.iter_mut().filter(|ws| ws.name().is_none()) {
            if declared.is_empty() {
                break;
            }
            ws.take_declaration(&declared.remove(0));
        }
        for mut ws in declared {
            ws.set_output(output.clone());
            workspaces.push(ws);
        }
        if let Some(monitor) = monitor {
            if monitor
                .workspaces
                .last()
                .is_some_and(|ws| ws.has_workspace_contents())
            {
                monitor.add_workspace_bottom();
            }
            if monitor.options.layout.empty_workspace_above_first
                && monitor
                    .workspaces
                    .first()
                    .is_some_and(|ws| ws.has_workspace_contents())
            {
                monitor.add_workspace_top();
            }
        }
    }

    pub fn move_window_to_stack_next(&mut self) {
        if let Some(id) = self.adjacent_stack(true, false) {
            self.move_window_to_stack(&WorkspaceReference::Id(id));
        }
    }
    pub fn move_window_to_stack_previous(&mut self) {
        if let Some(id) = self.adjacent_stack(false, false) {
            self.move_window_to_stack(&WorkspaceReference::Id(id));
        }
    }

    pub fn move_window_to_stack(&mut self, reference: &WorkspaceReference) {
        if !self.options.layout.stacks.enabled {
            return;
        }
        let Some(id) = self
            .stacks
            .iter()
            .enumerate()
            .find(|(i, c)| c.matches_reference(reference, *i))
            .map(|(_, c)| c.id)
        else {
            return;
        };
        if self
            .active_monitor_ref()
            .is_some_and(|m| m.stack_id == Some(id))
        {
            return;
        }
        let Some(window) = self
            .active_workspace()
            .and_then(|ws| ws.active_window())
            .map(|w| w.id().clone())
        else {
            return;
        };
        let Some(removed) = self.remove_window(&window, Transaction::new()) else {
            return;
        };
        let shown = self.monitors().any(|m| m.stack_id == Some(id));
        if shown {
            let mon = self
                .monitors_mut()
                .find(|m| m.stack_id == Some(id))
                .unwrap();
            mon.add_tile(
                removed.tile,
                MonitorAddWindowTarget::Auto,
                ActivateWindow::No,
                false,
                removed.width,
                removed.is_full_width,
                removed.is_floating,
            );
        } else {
            let c = self.stacks.iter_mut().find(|c| c.id == id).unwrap();
            if c.workspaces.is_empty() {
                c.workspaces.push(Workspace::new_with_config_no_outputs(
                    None,
                    self.clock.clone(),
                    self.options.clone(),
                ));
            }
            let idx = c
                .active_workspace
                .and_then(|id| c.workspaces.iter().position(|ws| ws.id() == id))
                .unwrap_or(0);
            let ws = &mut c.workspaces[idx];
            ws.add_tile(
                removed.tile,
                WorkspaceAddWindowTarget::Auto,
                ActivateWindow::No,
                removed.width,
                removed.is_full_width,
                removed.is_floating,
            );
            ws.refresh(false, false);
            if c.workspaces
                .last()
                .is_some_and(|ws| ws.has_windows_or_name())
            {
                c.workspaces.push(Workspace::new_no_outputs(
                    self.clock.clone(),
                    self.options.clone(),
                ));
            }
        }
        self.clean_up_stacks();
    }

    pub(super) fn clean_up_stacks(&mut self) {
        // A stack can temporarily have no windows while a tile is being dragged out of it.
        // Keep its identity and workspace stack intact until the drop has selected a destination.
        if self.defer_stack_cleanup
            || matches!(self.interactive_move, Some(InteractiveMoveState::Moving(_)))
        {
            return;
        }
        // Borrow the fields directly: this runs on every refresh, so no per-call stacks.
        let monitors: &[super::monitor::Monitor<W>] = match &self.monitor_set {
            super::MonitorSet::Normal { monitors, .. } => monitors,
            super::MonitorSet::NoOutputs { .. } => &[],
        };
        if self
            .stack_switch_pending
            .as_ref()
            .is_some_and(|(output, id, _)| {
                !monitors.iter().any(|m| m.output() == output)
                    || !self.stacks.iter().any(|stack| stack.id == *id)
            })
        {
            self.stack_switch_pending = None;
        }
        let switching = self
            .stack_switch
            .as_ref()
            .map(|transition| (transition.current_id, transition.other_id));
        let pending = self.stack_switch_pending.as_ref().map(|(_, id, _)| *id);
        let returns = &self.stack_returns;
        self.stacks.retain(|c| {
            c.persistent
                || monitors.iter().any(|m| m.stack_id == Some(c.id))
                || returns.values().any(|id| *id == c.id)
                || pending == Some(c.id)
                || switching.is_some_and(|(current, other)| current == c.id || other == Some(c.id))
                || (c.name.is_none()
                    && c.home_output
                        .as_ref()
                        .is_some_and(|home| monitors.iter().any(|m| home.matches(m.output()))))
                || c.workspaces.iter().any(|ws| ws.has_windows())
        });
        let stacks = &self.stacks;
        self.stack_recent_use
            .retain(|id| stacks.iter().any(|c| c.id == *id));
        let remove_transition = self.stack_switch.as_ref().is_some_and(|transition| {
            !self
                .monitors()
                .any(|monitor| monitor.output() == &transition.output)
                || !self
                    .stacks
                    .iter()
                    .any(|stack| stack.id == transition.current_id)
                || transition
                    .other_id
                    .is_some_and(|other| !self.stacks.iter().any(|stack| stack.id == other))
        });
        if remove_transition {
            self.stack_switch_pending = None;
            if let Some(transition) = self.stack_switch.take() {
                if let Some(monitor) = self.monitor_for_output_mut(&transition.output) {
                    monitor.stack_switch_active = false;
                    monitor.stack_switch_offset_x = 0.;
                }
            }
            self.clean_up_stacks();
        }
    }
}
