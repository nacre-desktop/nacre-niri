//! Which stack belongs on which screen, for every set of screens that was used (NN0058).
//!
//! Stacks stay whole when a screen goes away. What is remembered here is only where each one was
//! shown, so that plugging the same screens in again puts them back. Nothing inside a stack is
//! ever restored or undone.

use niri_config::WorkspaceReference;
use smithay::output::Output;

use super::workspace::OutputId;
use super::{Layout, LayoutElement, MonitorSet};

/// Sets of screens remembered at most; the least recently used is forgotten first.
pub(super) const MAX_ARRANGEMENTS: usize = 32;

/// The stacks shown on one set of screens. A screen without a stack was showing one that could not
/// be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Arrangement {
    pub screens: Vec<(OutputId, Option<u64>)>,
}

impl Arrangement {
    pub(super) fn is_for(&self, outputs: &[&Output]) -> bool {
        self.screens.len() == outputs.len()
            && self
                .screens
                .iter()
                .all(|(id, _)| outputs.iter().filter(|output| id.matches(output)).count() == 1)
            && outputs
                .iter()
                .all(|output| self.screens.iter().any(|(id, _)| id.matches(output)))
    }
}

impl<W: LayoutElement> Layout<W> {
    /// The stacks as they are shown now, or nothing without screens.
    pub(super) fn current_arrangement(&self) -> Option<Arrangement> {
        let screens: Vec<_> = self
            .monitors()
            .map(|monitor| (OutputId::new(monitor.output()), monitor.collection_id))
            .collect();
        (!screens.is_empty()).then_some(Arrangement { screens })
    }

    /// Remember where the stacks are before the set of screens changes.
    pub(super) fn remember_arrangement(&mut self) {
        let Some(arrangement) = self.current_arrangement() else {
            return;
        };
        let outputs: Vec<_> = self.monitors().map(|m| m.output().clone()).collect();
        let outputs: Vec<_> = outputs.iter().collect();
        self.arrangements.retain(|old| !old.is_for(&outputs));
        self.arrangements.push(arrangement);
        let excess = self.arrangements.len().saturating_sub(MAX_ARRANGEMENTS);
        self.arrangements.drain(..excess);
    }

    /// Put the stacks back where they were the last time exactly these screens were connected.
    /// `before` is where they were until now, for undoing it, and `in_use` the focused stack.
    pub(super) fn restore_arrangement(&mut self, before: Option<Arrangement>, in_use: Option<u64>) {
        self.arrangement_undo = None;
        if !self.options.layout.collections.restore_screens || self.monitors().count() < 2 {
            return;
        }
        let outputs: Vec<_> = self.monitors().map(|m| m.output().clone()).collect();
        let outputs: Vec<_> = outputs.iter().collect();
        let Some(saved) = self
            .arrangements
            .iter()
            .rev()
            .find(|arrangement| arrangement.is_for(&outputs))
            .cloned()
        else {
            return;
        };
        self.apply_arrangement(&saved);
        // The stack being worked in keeps the keyboard, also when it went to another screen.
        self.focus_screen_of(in_use);
        // Only worth undoing when a screen that was already there now shows something else.
        self.arrangement_undo = before.filter(|before| {
            before.screens.iter().any(|(screen, stack)| {
                self.monitors()
                    .any(|m| screen.matches(m.output()) && m.collection_id != *stack)
            })
        });
    }

    /// Whether the last change of screens moved stacks back in a way that can still be undone.
    pub fn can_undo_screen_restore(&self) -> bool {
        self.arrangement_undo.is_some()
    }

    /// Show the stacks again that were on the screens before the others were plugged in.
    pub fn undo_screen_restore(&mut self) -> bool {
        let Some(before) = self.arrangement_undo.take() else {
            return false;
        };
        self.cancel_collection_switch();
        let in_use = self.active_monitor_ref().and_then(|m| m.collection_id);
        self.apply_arrangement(&before);
        self.focus_screen_of(in_use);
        true
    }

    fn apply_arrangement(&mut self, arrangement: &Arrangement) {
        for (screen, stack) in &arrangement.screens {
            let Some(stack) = stack.filter(|id| self.collections.iter().any(|c| c.id == *id))
            else {
                continue;
            };
            let Some(name) = self
                .monitors()
                .find(|m| screen.matches(m.output()))
                .map(|m| m.output_name().clone())
            else {
                continue;
            };
            self.show_collection_on_output(&name, stack);
            self.collection_returns.remove(&name);
        }
        self.clean_up_collections();
    }

    fn focus_screen_of(&mut self, stack: Option<u64>) {
        if let MonitorSet::Normal {
            monitors,
            active_monitor_idx,
            ..
        } = &mut self.monitor_set
        {
            if let Some(idx) = monitors
                .iter()
                .position(|m| stack.is_some() && m.collection_id == stack)
            {
                *active_monitor_idx = idx;
            }
        }
    }

    /// After a screen went away, do not leave the user in front of an empty stack while their
    /// windows are hidden: show the one that was used last.
    pub(super) fn show_used_stack_instead_of_empty(&mut self, unplugged: u64, was_in_use: bool) {
        let Some((output, current)) = self
            .active_monitor_ref()
            .and_then(|m| Some((m.output().clone(), m.collection_id?)))
        else {
            return;
        };
        let has_windows = |layout: &Self, id| {
            layout
                .collection_workspaces(id)
                .any(|workspace| workspace.has_windows())
        };
        if has_windows(self, current) {
            return;
        }
        let in_use = was_in_use.then_some(unplugged);
        let target = in_use
            .into_iter()
            .chain(self.collection_recent_use.iter().rev().copied())
            .chain([unplugged])
            .chain(self.collections.iter().map(|c| c.id))
            .find(|id| {
                !self.monitors().any(|m| m.collection_id == Some(*id)) && has_windows(self, *id)
            });
        if let Some(target) = target {
            self.focus_collection_on_output(&output, &WorkspaceReference::Id(target));
        }
    }

    /// Trade stacks with the screen beside this one. The focus stays on this screen, so the same
    /// key pressed again trades back.
    pub fn swap_stack_with_monitor(&mut self, next: bool) {
        let ring = self.physical_monitor_ring();
        if !self.options.layout.collections.enabled || ring.len() < 2 {
            return;
        }
        let MonitorSet::Normal {
            monitors,
            active_monitor_idx,
            ..
        } = &self.monitor_set
        else {
            return;
        };
        let position = ring.iter().position(|i| i == active_monitor_idx).unwrap();
        let step = if next { 1 } else { ring.len() - 1 };
        let target = monitors[ring[(position + step) % ring.len()]].collection_id;
        let output = monitors[*active_monitor_idx].output().clone();
        self.cancel_collection_switch();
        if let Some(target) = target {
            self.focus_collection_on_output(&output, &WorkspaceReference::Id(target));
        }
    }

    /// Exchange the places of two stacks. Stacks on screens trade screens, a hidden one takes the
    /// place of a shown one, and two hidden ones trade their numbers.
    pub fn trade_stacks(&mut self, first: u64, second: u64) -> bool {
        let position = |id| self.collections.iter().position(|c| c.id == id);
        let (Some(a), Some(b)) = (position(first), position(second)) else {
            return false;
        };
        if a == b || self.interactive_move.is_some() {
            return false;
        }
        self.cancel_collection_switch();
        let screen_of = |id| {
            self.monitors()
                .find(|m| m.collection_id == Some(id))
                .map(|m| m.output().clone())
        };
        let (screen, stack) = match (screen_of(first), screen_of(second)) {
            (_, Some(screen)) => (screen, first),
            (Some(screen), None) => (screen, second),
            (None, None) => {
                self.collections.swap(a, b);
                return true;
            }
        };
        self.focus_collection_on_output(&screen, &WorkspaceReference::Id(stack));
        true
    }
}
