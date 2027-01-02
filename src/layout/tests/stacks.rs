use super::*;
use crate::layout::stack_persistence::PersistedStacks;
use crate::layout::stacks::STACKS_HOLD_STEP;
use crate::layout::StackNameEdit;

fn enabled_layout() -> Layout<TestWindow> {
    Layout::with_options(Clock::with_time(Duration::ZERO), Options::default())
}

fn shown(layout: &Layout<TestWindow>, output: &str) -> u64 {
    layout
        .stacks()
        .iter()
        .find(|c| c.output.as_deref() == Some(output))
        .unwrap()
        .id
}

/// Screens that return get what the fallback rules give them, not what they showed before.
fn without_screen_memory(layout: &mut Layout<TestWindow>) {
    let mut config = Config::default();
    config.layout.stacks.restore_screens = false;
    layout.update_config(&config);
}

fn add_window(layout: &mut Layout<TestWindow>, id: usize) {
    Op::AddWindow {
        params: TestWindowParams::new(id),
    }
    .apply(layout);
}

#[test]
fn stack_swipe_tracks_fraction_of_output_width_and_cancel_keeps_source() {
    for width in [1280, 1920] {
        let mut layout = enabled_layout();
        Op::AddOutput(1).apply(&mut layout);
        let output = layout.outputs().next().unwrap().clone();
        output.change_current_state(
            Some(Mode {
                size: Size::from((width, 720)),
                refresh: 60_000,
            }),
            None,
            None,
            None,
        );
        layout.update_output_size(&output);
        let source = shown(&layout, "output1");
        let target = layout.create_stack(Some("desk".into()));
        assert_ne!(source, target);

        assert!(layout.stack_switch_gesture_begin(&output));
        assert_eq!(
            layout.stack_switch_gesture_update(-150., Duration::from_millis(10)),
            Some(output.clone())
        );
        assert!(
            (layout
                .monitor_for_output(&output)
                .unwrap()
                .stack_switch_offset_x
                + f64::from(width) / 2.)
                .abs()
                < 0.01
        );
        let (_, incoming_x) = layout
            .stack_switch_render_workspace(&output)
            .expect("adjacent stack is rendered during the gesture");
        assert!((incoming_x - f64::from(width) / 2.).abs() < 0.01);

        layout.stack_switch_gesture_end(true);
        assert_eq!(shown(&layout, "output1"), target);
        assert!(layout.stack_switch_render_workspace(&output).is_some());
        layout.verify_invariants();
    }
}

#[test]
fn first_stack_swipe_frame_uses_only_the_axis_recognition_event() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    layout.create_stack(Some("desk".into()));
    let width = layout.monitor_for_output(&output).unwrap().view_size().w;

    assert!(layout.stack_switch_gesture_begin(&output));
    layout.stack_switch_gesture_update(-4., Duration::from_millis(1));
    let offset = layout
        .monitor_for_output(&output)
        .unwrap()
        .stack_switch_offset_x;
    assert!((offset + width * 4. / WORKSPACE_GESTURE_MOVEMENT).abs() < 0.01);
}

#[test]
fn stack_swipe_skips_a_stack_shown_elsewhere() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    let output1 = layout
        .outputs()
        .find(|output| output.name() == "output1")
        .unwrap()
        .clone();
    let elsewhere = shown(&layout, "output2");
    assert!(!layout.stack_switch_gesture_begin(&output1));

    Op::FocusOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let source = shown(&layout, "output1");
    let target = layout.create_stack(Some("desk".into()));
    layout.focus_stack(&WorkspaceReference::Id(source));
    for commit in [false, true] {
        assert!(layout.stack_switch_gesture_begin(&output1));
        layout.stack_switch_gesture_update(-180., Duration::from_millis(10));
        assert_eq!(shown(&layout, "output1"), source);
        layout.stack_switch_gesture_end(!commit);
        let expected = if commit { target } else { source };
        assert_eq!(shown(&layout, "output1"), expected);
        assert_eq!(shown(&layout, "output2"), elsewhere);
    }
    layout.verify_invariants();
}

#[test]
fn incoming_stack_fit_transform_matches_different_output_size_and_scale() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    let output1 = layout
        .outputs()
        .find(|output| output.name() == "output1")
        .unwrap()
        .clone();
    let output2 = layout
        .outputs()
        .find(|output| output.name() == "output2")
        .unwrap()
        .clone();
    output1.change_current_state(
        Some(Mode {
            size: Size::from((600, 450)),
            refresh: 60_000,
        }),
        None,
        Some(smithay::output::Scale::Fractional(1.5)),
        None,
    );
    output2.change_current_state(
        Some(Mode {
            size: Size::from((900, 600)),
            refresh: 60_000,
        }),
        None,
        None,
        None,
    );
    layout.update_output_size(&output1);
    layout.update_output_size(&output2);
    let outgoing_id = layout
        .monitor_for_output(&output1)
        .unwrap()
        .active_workspace_ref()
        .id()
        .get();
    // The stack of an unplugged screen keeps that screen's size until it is shown.
    Op::FocusOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    Op::FocusOutput(2).apply(&mut layout);
    add_window(&mut layout, 2);
    layout.remove_output(&output2);
    assert!(layout.stack_switch_gesture_begin(&output1));
    layout.stack_switch_gesture_update(-180., Duration::from_millis(10));
    let (incoming, incoming_x) = layout
        .stack_switch_render_workspace(&output1)
        .expect("stack of the unplugged output is available to preview");
    assert_eq!(incoming.view_size(), Size::from((900., 600.)));
    assert_eq!(incoming_x, 160.);
    let expected = (0.5, Point::from((135., 0.)));
    assert_eq!(
        layout.stack_switch_transform_for_workspace(&output1, incoming.id().get()),
        Some(expected)
    );
    let outgoing = layout
        .stack_switch_transform_for_workspace(&output1, outgoing_id)
        .expect("outgoing stack retains its swipe translation");
    assert_eq!(outgoing.0, 1.);
    assert_eq!(outgoing.1.x, -240.);
    assert!(layout.stack_switch_involves_workspace(&output1, outgoing_id));
    assert!(layout.stack_switch_involves_workspace(&output1, incoming.id().get()));
}

#[test]
fn stack_swipe_retarget_and_hotplug_clear_transient_state() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    layout.create_stack(Some("desk".into()));

    assert!(layout.stack_switch_gesture_begin(&output));
    layout.stack_switch_gesture_update(-180., Duration::ZERO);
    layout.stack_switch_gesture_end(false);
    assert!(layout.stack_switch_render_workspace(&output).is_some());

    // Starting a new gesture catches the in-flight settling animation and keeps the other stack
    // available for drawing while the new finger delta retargets the transition.
    assert!(layout.stack_switch_gesture_begin(&output));
    layout.stack_switch_gesture_update(30., Duration::from_millis(10));
    assert!(layout.stack_switch_render_workspace(&output).is_some());

    layout.remove_output(&output);
    assert!(layout.stack_switch_render_workspace(&output).is_none());
    assert!(layout
        .monitors()
        .all(|monitor| !monitor.stack_switch_active));
    layout.verify_invariants();
}

#[test]
fn one_stack_does_not_start_a_horizontal_transition() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    assert!(!layout.stack_switch_gesture_available(&output));
    assert!(!layout.stack_switch_gesture_begin(&output));
}

#[test]
fn unname_and_disable_clear_persisted_workspace_retention() {
    let mut config = Config::default();
    config.layout.stacks.enabled = true;
    let mut layout = Layout::new(Clock::with_time(Duration::ZERO), &config);
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let first = layout.create_stack(Some("desk".into()));
    let workspace_id = layout.stack_active_workspace(first).unwrap();
    layout
        .monitor_for_output_mut(&output)
        .unwrap()
        .workspaces
        .iter_mut()
        .find(|workspace| workspace.id() == workspace_id)
        .unwrap()
        .set_stack_persistent(true);

    assert!(layout.set_stack_name(&WorkspaceReference::Id(first), None));
    assert!(!layout
        .monitor_for_output(&output)
        .unwrap()
        .workspaces
        .iter()
        .find(|workspace| workspace.id() == workspace_id)
        .unwrap()
        .stack_persistent());

    let second = layout.create_stack(Some("stack-two".into()));
    let workspace_id = layout.stack_active_workspace(second).unwrap();
    layout
        .monitor_for_output_mut(&output)
        .unwrap()
        .workspaces
        .iter_mut()
        .find(|workspace| workspace.id() == workspace_id)
        .unwrap()
        .set_stack_persistent(true);
    config.layout.stacks.enabled = false;
    layout.update_config(&config);
    assert!(layout
        .monitors()
        .flat_map(|monitor| &monitor.workspaces)
        .all(|workspace| !workspace.stack_persistent()));
    layout.verify_invariants();
}

#[test]
fn unplug_keeps_stack_detached() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 9);
    let laptop = shown(&layout, "output1");
    Op::AddOutput(2).apply(&mut layout);
    Op::FocusOutput(2).apply(&mut layout);
    add_window(&mut layout, 1);
    let external = shown(&layout, "output2");
    let workspace_ids = layout
        .stacks()
        .into_iter()
        .find(|c| c.id == external)
        .unwrap()
        .workspace_ids;
    Op::RemoveOutput(2).apply(&mut layout);
    let stacks = layout.stacks();
    let detached = stacks.iter().find(|c| c.id == external).unwrap();
    assert!(detached.output.is_none());
    assert_eq!(detached.workspace_ids, workspace_ids);
    let laptop = stacks.iter().find(|c| c.id == laptop).unwrap();
    assert!(laptop
        .workspace_ids
        .iter()
        .all(|id| !workspace_ids.contains(id)));
    assert!(layout.has_window(&1));
    layout.verify_invariants();
}

#[test]
fn replug_restores_stack_and_laptop_previous() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let laptop = shown(&layout, "output1");
    Op::AddOutput(2).apply(&mut layout);
    Op::FocusOutput(2).apply(&mut layout);
    add_window(&mut layout, 2);
    let external = shown(&layout, "output2");
    Op::RemoveOutput(2).apply(&mut layout);
    layout.focus_stack(&WorkspaceReference::Id(external));
    assert_eq!(shown(&layout, "output1"), external);
    Op::AddOutput(2).apply(&mut layout);
    assert_eq!(shown(&layout, "output2"), external);
    assert_eq!(shown(&layout, "output1"), laptop);
    layout.verify_invariants();
}

#[test]
fn replug_after_connected_swap_restores_both_home_stacks() {
    let mut layout = enabled_layout();
    without_screen_memory(&mut layout);
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let laptop = shown(&layout, "output1");
    Op::AddOutput(2).apply(&mut layout);
    Op::FocusOutput(2).apply(&mut layout);
    add_window(&mut layout, 2);
    let external = shown(&layout, "output2");
    Op::FocusOutput(1).apply(&mut layout);
    layout.focus_stack(&WorkspaceReference::Id(external));
    assert_eq!(shown(&layout, "output2"), laptop);
    Op::RemoveOutput(2).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    assert_eq!(shown(&layout, "output1"), laptop);
    assert_eq!(shown(&layout, "output2"), external);
    assert_eq!(layout.stacks().len(), 2);
    layout.verify_invariants();
}

#[test]
fn first_output_uses_first_configured_stack_without_mru_history() {
    let mut options = Options::default();
    options.layout.stacks.names = vec!["configured-first".into(), "configured-second".into()];
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    Op::AddOutput(1).apply(&mut layout);

    let configured: Vec<_> = layout
        .stacks
        .iter()
        .filter(|stack| stack.configured_name.is_some())
        .collect();
    assert_eq!(configured.len(), 2);
    assert_eq!(configured[0].name.as_deref(), Some("configured-first"));
    assert_eq!(shown(&layout, "output1"), configured[0].id);
    assert_eq!(configured[0].original_output.as_deref(), Some("output1"));
    assert_eq!(configured[1].original_output, None);
    layout.verify_invariants();
}

#[test]
fn reconnect_after_all_outputs_removed_prefers_recent_hidden_desk_over_unused_config() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let recent = layout.create_stack(Some("recently-used".into()));
    add_window(&mut layout, 91);

    let mut options = Options::clone(&layout.options);
    options.layout.stacks.names = vec!["unused-config".into()];
    layout.update_options(options);
    let unused_config = layout
        .stacks
        .iter()
        .find(|stack| stack.configured_name.as_deref() == Some("unused-config"))
        .unwrap()
        .id;
    assert!(layout
        .stacks
        .iter()
        .find(|stack| stack.id == unused_config)
        .unwrap()
        .workspaces
        .iter()
        .all(|workspace| !workspace.has_windows()));

    Op::RemoveOutput(1).apply(&mut layout);
    assert_eq!(layout.stack_recent_use.last(), Some(&recent));
    let stack_count = layout.stacks.len();
    Op::AddOutput(2).apply(&mut layout);

    assert_eq!(shown(&layout, "output2"), recent);
    assert_eq!(layout.stacks.len(), stack_count);
    assert!(layout
        .stacks
        .iter()
        .find(|stack| stack.id == unused_config)
        .unwrap()
        .original_output
        .is_none());
    assert!(layout.has_window(&91));
    layout.verify_invariants();
}

#[test]
fn replug_after_focusing_current_borrowed_stack_does_not_duplicate_it() {
    let mut layout = enabled_layout();
    without_screen_memory(&mut layout);
    Op::AddOutput(5).apply(&mut layout);
    let output5_home = shown(&layout, "output5");
    Op::AddOutput(1).apply(&mut layout);
    let output1_home = shown(&layout, "output1");
    check_ops_on_layout(
        &mut layout,
        [
            Op::SwapStackWithMonitor(false),
            Op::RemoveOutput(5),
            Op::FocusStack(1),
            Op::AddScaledOutput {
                id: 5,
                scale: 1.0,
                layout_config: None,
            },
        ],
    );
    assert_eq!(shown(&layout, "output5"), output5_home);
    assert_eq!(shown(&layout, "output1"), output1_home);
    layout.verify_invariants();
}

#[test]
fn replug_does_not_swap_away_for_a_return_stack_already_shown_elsewhere() {
    let mut layout = enabled_layout();
    without_screen_memory(&mut layout);
    Op::AddOutput(5).apply(&mut layout);
    Op::AddOutput(1).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);

    let returning = shown(&layout, "output5");
    let already_shown = shown(&layout, "output2");
    Op::FocusOutput(1).apply(&mut layout);
    layout.focus_stack(&WorkspaceReference::Id(returning));
    assert_eq!(shown(&layout, "output1"), returning);
    Op::RemoveOutput(5).apply(&mut layout);

    // A remembered return can become stale when its stack is shown on another output.
    layout
        .stack_returns
        .insert("output1".to_owned(), already_shown);

    Op::AddScaledOutput {
        id: 5,
        scale: 1.0,
        layout_config: None,
    }
    .apply(&mut layout);

    layout.verify_invariants();
    assert_eq!(shown(&layout, "output5"), returning);
    assert_eq!(shown(&layout, "output2"), already_shown);
    assert_ne!(shown(&layout, "output1"), returning);
}

#[test]
fn emptied_detached_stack_is_removed() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 9);
    Op::AddOutput(2).apply(&mut layout);
    Op::FocusOutput(2).apply(&mut layout);
    add_window(&mut layout, 1);
    let external = shown(&layout, "output2");
    Op::RemoveOutput(2).apply(&mut layout);
    Op::CloseWindow(1).apply(&mut layout);
    layout.refresh(true);
    assert!(!layout.has_window(&1));
    assert!(!layout.stacks().iter().any(|c| c.id == external));
    layout.verify_invariants();
}

#[test]
fn laptop_virtual_stack_rotates() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let first = shown(&layout, "output1");
    layout.create_stack(Some("desk".to_owned()));
    let second = shown(&layout, "output1");
    assert_ne!(first, second);
    add_window(&mut layout, 2);
    layout.focus_stack_previous();
    assert_eq!(shown(&layout, "output1"), first);
    layout.focus_stack_next();
    assert_eq!(shown(&layout, "output1"), second);
    layout.verify_invariants();
}

#[test]
fn a_new_stack_gets_a_name_and_stays_while_it_is_empty() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let home = shown(&layout, "output1");
    let stack = layout.create_stack(None);
    assert_ne!(home, stack);
    layout.focus_stack_previous();
    assert_eq!(shown(&layout, "output1"), home);
    assert!(layout.stacks().iter().any(|other| other.id == stack));
    layout.clock.set_complete_instantly(true);
    layout.update_render_elements(None);
    layout.clock.set_complete_instantly(false);
    let name = |layout: &Layout<TestWindow>, id| {
        let stacks = layout.stacks();
        stacks.into_iter().find(|other| other.id == id)?.name
    };
    assert_eq!(name(&layout, stack).as_deref(), Some("Stack 2"));
    layout.verify_invariants();

    // The next one takes a free name, also when the user typed a default one differently.
    let rename = |layout: &mut Layout<TestWindow>, id, name: Option<&str>| {
        layout.set_stack_name(&WorkspaceReference::Id(id), name.map(str::to_owned))
    };
    assert!(rename(&mut layout, stack, Some("stack3")));
    let second = layout.create_stack(None);
    assert_eq!(name(&layout, second).as_deref(), Some("Stack 2"));
    let third = layout.create_stack(None);
    assert_eq!(name(&layout, third).as_deref(), Some("Stack 4"));

    // Clearing the name in the view of all stacks gives back a default one.
    layout.toggle_stacks_view();
    layout.start_stack_rename(Some(stack));
    layout.edit_stack_name(StackNameEdit::Backspace);
    assert!(layout.edit_stack_name(StackNameEdit::Commit));
    layout.cancel_stacks_view();
    assert_eq!(name(&layout, stack).as_deref(), Some("Stack 3"));
    assert_eq!(layout.persisted_stack_snapshot().len(), 3);

    assert!(rename(&mut layout, second, Some("Work")));
    let labels = [home, stack, second].map(|id| layout.stack_label(id));
    assert_eq!(labels, ["Stack 1", "Stack 2", "Work"]);

    delete(&mut layout, stack);
    assert_eq!(name(&layout, stack), None);
    layout.verify_invariants();
}

#[test]
fn a_stack_cannot_take_the_automatic_name_of_another_place() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let labels = |layout: &Layout<TestWindow>| -> Vec<_> {
        let stacks = layout.stacks();
        stacks.iter().map(|s| layout.stack_label(s.id)).collect()
    };
    let first = shown(&layout, "output1");
    let second = layout.create_stack(None);
    layout.create_stack(None);
    assert_eq!(labels(&layout), ["Stack 1", "Stack 2", "Stack 3"]);

    // The place of a stack that does not exist yet stays free for it, in each way to rename.
    assert!(layout.set_stack_name(&WorkspaceReference::Id(second), Some("stack4".into())));
    assert_eq!(labels(&layout), ["Stack 1", "Stack 2", "Stack 3"]);
    layout.toggle_stacks_view();
    layout.start_stack_rename(Some(second));
    for c in "Stack 4".chars() {
        layout.edit_stack_name(StackNameEdit::Insert(c));
    }
    layout.edit_stack_name(StackNameEdit::Commit);
    layout.cancel_stacks_view();
    let fourth = layout.create_stack(None);
    assert_eq!(
        labels(&layout),
        ["Stack 1", "Stack 2", "Stack 3", "Stack 4"]
    );
    let fifth = layout.create_stack(Some("Stack 2".into()));
    assert_eq!(layout.stack_label(fifth), "Stack 5");
    layout.verify_invariants();

    // The name shown is the one that finds a stack, also after another one went away.
    delete(&mut layout, second);
    assert_eq!(
        labels(&layout),
        ["Stack 1", "Stack 2", "Stack 3", "Stack 4"]
    );
    layout.focus_stack(&WorkspaceReference::Id(first));
    layout.focus_stack(&WorkspaceReference::Name("Stack 3".into()));
    assert_eq!(shown(&layout, "output1"), fourth);

    // All of them are saved, each under a name of its own.
    let saved = layout.persisted_stack_snapshot();
    let names: std::collections::HashSet<_> = saved.iter().map(|stack| &stack.name).collect();
    assert_eq!(names.len(), saved.len());
    layout.verify_invariants();
}

#[test]
fn a_new_stack_has_as_many_workspaces_as_the_config_declares() {
    let declared = |output: Option<&str>, n: usize| -> Vec<_> {
        (0..n)
            .map(|i| niri_config::Workspace {
                name: niri_config::workspace::WorkspaceName(format!("{output:?} {i}")),
                open_on_output: output.map(str::to_owned),
                layout: None,
            })
            .collect()
    };
    let config = Config {
        workspaces: [declared(None, 6), declared(Some("output2"), 2)].concat(),
        ..Default::default()
    };
    let mut layout: Layout<TestWindow> = Layout::new(Clock::with_time(Duration::ZERO), &config);
    Op::AddOutput(1).apply(&mut layout);
    let home = shown(&layout, "output1");
    let stack = layout.create_stack(None);
    let count = |layout: &Layout<TestWindow>, id| layout.stack_workspaces(id).count();
    assert_eq!(count(&layout, stack), 6);
    layout.verify_invariants();

    // They stay when the last one is used, emptied and left, and while the stack is hidden.
    for op in [
        Op::FocusWorkspace(5),
        Op::AddWindow {
            params: TestWindowParams::new(1),
        },
    ] {
        op.apply(&mut layout);
    }
    assert_eq!(count(&layout, stack), 7);
    Op::CloseWindow(1).apply(&mut layout);
    Op::FocusWorkspace(0).apply(&mut layout);
    layout.focus_stack(&WorkspaceReference::Id(home));
    layout.clock.set_complete_instantly(true);
    layout.update_render_elements(None);
    layout.clock.set_complete_instantly(false);
    assert!(count(&layout, stack) >= 6);
    layout.verify_invariants();

    // A stack saved with fewer workspaces gets the rest at the next login.
    let mut saved = PersistedStacks::empty();
    saved.stacks = layout.persisted_stack_snapshot();
    saved
        .stacks
        .iter_mut()
        .for_each(|s| s.workspaces.truncate(1));
    let mut next: Layout<TestWindow> = Layout::new(Clock::with_time(Duration::ZERO), &config);
    assert!(next.restore_persisted_stacks(&mut saved));
    Op::AddOutput(1).apply(&mut next);
    let restored = next
        .stacks()
        .into_iter()
        .find(|s| s.name.as_deref() == Some("Stack 2"));
    assert_eq!(count(&next, restored.unwrap().id), 6);
    next.verify_invariants();
}

#[test]
fn hiding_last_window_keeps_persistent_slot_with_empty_workspace_above_first() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    layout.create_stack(Some("persistent-home".into()));
    add_window(&mut layout, 51);
    let output = layout.outputs().next().unwrap().clone();
    layout
        .monitor_for_output_mut(&output)
        .unwrap()
        .workspaces
        .last_mut()
        .unwrap()
        .set_stack_persistent(true);

    let mut options = Options::clone(&layout.options);
    options.layout.empty_workspace_above_first = true;
    layout.update_options(options);
    let retained = layout.monitor_for_output(&output).unwrap().workspaces[2].id();
    assert_eq!(
        layout.monitor_for_output(&output).unwrap().workspaces.len(),
        3
    );
    layout.clock.set_complete_instantly(true);
    Op::FocusWorkspaceDown.apply(&mut layout);
    layout.advance_animations();
    layout.update_render_elements(None);
    layout.clock.set_complete_instantly(false);
    assert_eq!(
        layout
            .monitor_for_output(&output)
            .unwrap()
            .active_workspace_idx(),
        2
    );

    layout.move_window_to_scratchpad(Some(&51));
    let monitor = layout.monitor_for_output(&output).unwrap();
    assert_eq!(monitor.workspaces.len(), 2);
    assert!(!monitor.workspaces[0].has_windows_or_name());
    assert_eq!(monitor.workspaces[1].id(), retained);
    assert!(monitor.workspaces[1].stack_persistent());
    assert!(!monitor.workspaces[1].has_windows());
    layout.verify_invariants();
}

#[test]
fn restored_persistent_slot_survives_workspace_move_and_scratchpad_hide() {
    let mut options = Options::default();
    options.layout.stacks.names = vec!["desk2".into(), "desk3".into()];
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    check_ops_on_layout(
        &mut layout,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
            Op::CreateStack(Some(9)),
            Op::CreateStack(Some(3)),
            Op::AddOutput(2),
            Op::RemoveOutput(1),
        ],
    );
    check_ops_on_layout(
        &mut layout,
        [
            Op::AddOutput(1),
            Op::UpdateConfig {
                layout_config: Box::new(niri_config::LayoutPart::default()),
            },
            Op::RestoreStackState,
            Op::CycleStack(false),
            Op::AddWindow {
                params: TestWindowParams::new(4),
            },
            Op::MoveWorkspaceToOutput(2),
            Op::UpdateConfig {
                layout_config: Box::new(niri_config::LayoutPart {
                    empty_workspace_above_first: Some(Flag(true)),
                    ..Default::default()
                }),
            },
            Op::FocusWorkspaceDown,
            Op::CompleteAnimations,
            Op::MoveWindowToScratchpad(Some(4)),
        ],
    );
    layout.verify_invariants();
}

fn layout_with_unnamed_desk_during_workspace_switch() -> (Layout<TestWindow>, u64) {
    let mut options = Options::default();
    options.layout.stacks.enabled = true;
    options.layout.stacks.names = vec!["desk2".into(), "desk3".into()];
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    check_ops_on_layout(
        &mut layout,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
            Op::CreateStack(Some(9)),
            Op::CreateStack(Some(3)),
            Op::AddOutput(2),
            Op::FocusOutput(2),
            Op::FocusStack(3),
            Op::AddWindow {
                params: TestWindowParams::new(20),
            },
            Op::FocusOutput(1),
            Op::RemoveOutput(1),
            Op::CloseWindow(20),
        ],
    );
    check_ops_on_layout(
        &mut layout,
        [
            Op::UpdateConfig {
                layout_config: Box::new(niri_config::LayoutPart {
                    empty_workspace_above_first: Some(Flag(true)),
                    ..Default::default()
                }),
            },
            Op::AddWindow {
                params: TestWindowParams::new(2),
            },
            Op::CreateStack(Some(2)),
            Op::FocusWindowPrevious,
            Op::FocusWorkspaceDown,
            Op::RestoreStackState,
            Op::FocusWorkspaceByReference(WorkspaceReferenceOp::Index(1)),
        ],
    );

    let reference = WorkspaceReference::Index(1);
    let renamed_stack = layout
        .stacks
        .iter()
        .enumerate()
        .find(|(index, stack)| stack.matches_reference(&reference, *index))
        .map(|(_, stack)| stack.id)
        .expect("the configured stack index exists before unname");
    Op::RenameStack {
        reference: 1,
        name: None,
    }
    .apply(&mut layout);
    layout.verify_invariants();
    (layout, renamed_stack)
}

#[test]
fn unname_during_workspace_switch_defers_then_clears_row_retention() {
    let (mut layout, renamed_stack) = layout_with_unnamed_desk_during_workspace_switch();
    assert!(layout.deferred_stack_retention_cleanup);
    let monitor = layout
        .monitors()
        .find(|monitor| monitor.stack_id == Some(renamed_stack))
        .unwrap();
    assert!(monitor
        .workspaces
        .iter()
        .any(|workspace| workspace.stack_persistent()));

    layout.clock.set_complete_instantly(true);
    layout.advance_animations();
    layout.clock.set_complete_instantly(false);
    assert!(!layout.deferred_stack_retention_cleanup);
    let monitor = layout
        .monitors()
        .find(|monitor| monitor.stack_id == Some(renamed_stack))
        .unwrap();
    assert!(monitor.workspaces.len() != 2);
    assert!(monitor
        .workspaces
        .iter()
        .all(|workspace| !workspace.stack_persistent()));
    layout.verify_invariants();
}

#[test]
fn canceled_workspace_switch_flushes_deferred_row_retention_on_refresh() {
    let (mut layout, renamed_stack) = layout_with_unnamed_desk_during_workspace_switch();
    assert!(layout.deferred_stack_retention_cleanup);

    layout.move_workspace_down();
    assert!(layout.active_monitor().unwrap().workspace_switch.is_none());
    layout.refresh(false);

    assert!(!layout.deferred_stack_retention_cleanup);
    let monitor = layout
        .monitors()
        .find(|monitor| monitor.stack_id == Some(renamed_stack))
        .unwrap();
    assert!(monitor
        .workspaces
        .iter()
        .all(|workspace| !workspace.stack_persistent()));
    layout.verify_invariants();
}

#[test]
fn move_window_between_stacks_preserves_window() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let first = shown(&layout, "output1");
    layout.create_stack(Some("desk".to_owned()));
    add_window(&mut layout, 2);
    layout.move_window_to_stack(&WorkspaceReference::Id(first));
    assert!(layout.has_window(&2));
    layout.focus_stack(&WorkspaceReference::Id(first));
    assert!(layout.active_workspace().unwrap().has_window(&2));
    layout.verify_invariants();
}

#[test]
fn overview_hit_testing_selects_detached_column() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let first = shown(&layout, "output1");
    layout.create_stack(Some("other".to_owned()));
    add_window(&mut layout, 2);
    let other = shown(&layout, "output1");
    let target = layout.stack_active_workspace(other).unwrap();
    layout.focus_stack(&WorkspaceReference::Id(first));
    layout.toggle_stacks_view();
    layout.clock.set_complete_instantly(true);
    layout.advance_animations();
    layout.clock.set_complete_instantly(false);
    let output = layout.active_output().unwrap().clone();
    // Hidden previews participate in presentation feedback and frame callbacks, while their
    // actual workspace output remains detached.
    assert_eq!(layout.windows_for_output(&output).count(), 2);
    assert_eq!(layout.windows_for_output_mut(&output).count(), 2);
    assert!(layout
        .find_workspace_by_id(target)
        .unwrap()
        .1
        .current_output()
        .is_none());
    let columns = super::super::stack_overview::columns(
        layout
            .stacks()
            .iter()
            .map(|c| (c.id, 1280. * layout.overview_zoom())),
        first,
        (1280., 720.).into(),
        1.,
        false,
    );
    let column = columns.iter().find(|c| c.id == other).unwrap();
    let point = (column.bounds.loc.x + column.bounds.size.w / 2., 360.).into();
    let focused = *layout.focus().unwrap().id();
    let camera = layout.active_monitor().unwrap().workspace_render_idx();
    // The workspace center may be empty: test windows keep a small client buffer until
    // their first configure acknowledgement. Aim inside the actual rendered tile.
    let (workspace, geometry, zoom) = layout.stack_window_preview(&output, &2).unwrap();
    let (tile, position, _) = workspace
        .tiles_with_render_positions()
        .find(|(tile, _, visible)| *visible && tile.window().id() == &2)
        .unwrap();
    let hover = geometry.loc + (position + tile.tile_size().to_point().downscale(2.)).upscale(zoom);
    assert_eq!(layout.window_under(&output, hover).unwrap().0.id(), &2);
    assert!(!layout.activate_window_without_scrolling(&2));
    assert_eq!(layout.focus().unwrap().id(), &focused);
    assert_eq!(
        layout.active_monitor().unwrap().workspace_render_idx(),
        camera
    );
    let workspace = layout.workspace_under(false, &output, point).unwrap().id();
    assert_eq!(workspace, target);
    layout.select_overview_workspace(&output, workspace);
    assert_eq!(shown(&layout, "output1"), other);
    assert!(!layout.is_overview_open());
    layout.verify_invariants();
}

#[test]
fn overview_without_side_columns_keeps_stock_full_width_window_hits() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let mut params = TestWindowParams::new(1);
    params.is_floating = true;
    // The floating window protrudes past the scaled workspace background at overview zoom.
    params.bbox = Rectangle::new(Point::from((0, 0)), Size::from((2000, 400)));
    Op::AddWindow { params }.apply(&mut layout);

    layout.open_overview();
    layout.clock.set_complete_instantly(true);
    layout.advance_animations();
    layout.clock.set_complete_instantly(false);

    let monitor = layout.monitor_for_output(&output).unwrap();
    let (workspace, geometry) = monitor.workspaces_with_render_geo().next().unwrap();
    let point = Point::from((
        geometry.loc.x + geometry.size.w + 10.,
        geometry.loc.y + geometry.size.h / 2.,
    ));
    assert!(
        !geometry.contains(point),
        "point must be outside the workspace background"
    );
    assert!(
        point.x < monitor.view_size().w,
        "point must remain on the output"
    );
    let local = (point - geometry.loc).downscale(layout.overview_zoom());
    assert!(
        workspace.window_under(local).is_some(),
        "oversized floating window protrudes into point"
    );
    assert_eq!(layout.window_under(&output, point).unwrap().0.id(), &1);
}

#[test]
fn overview_hover_selects_visible_workspace_without_moving_camera() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    Op::FocusWorkspaceDown.apply(&mut layout);
    add_window(&mut layout, 2);
    Op::FocusWorkspaceUp.apply(&mut layout);
    layout.open_overview();
    Op::CompleteAnimations.apply(&mut layout);
    let camera = layout.monitors().next().unwrap().workspace_render_idx();

    assert!(layout.activate_window_without_scrolling(&2));
    layout.refresh(true);
    assert_eq!(layout.focus().unwrap().id(), &2);
    assert_eq!(
        layout.monitors().next().unwrap().workspace_render_idx(),
        camera
    );
    layout.verify_invariants();
    layout.close_overview();
    layout.verify_invariants();
}

#[test]
fn overview_hover_works_when_stacks_are_disabled() {
    let mut options = Options::default();
    options.layout.stacks.enabled = false;
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    Op::FocusWorkspaceDown.apply(&mut layout);
    add_window(&mut layout, 2);
    Op::FocusWorkspaceUp.apply(&mut layout);
    layout.open_overview();
    Op::CompleteAnimations.apply(&mut layout);
    let camera = layout.monitors().next().unwrap().workspace_render_idx();

    assert!(layout.activate_window_without_scrolling(&2));
    layout.refresh(true);
    assert_eq!(layout.focus().unwrap().id(), &2);
    assert_eq!(
        layout.monitors().next().unwrap().workspace_render_idx(),
        camera
    );
    layout.verify_invariants();
}

#[test]
fn disabling_overview_hover_clears_hover_camera_state() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    Op::FocusWorkspaceDown.apply(&mut layout);
    add_window(&mut layout, 2);
    Op::FocusWorkspaceUp.apply(&mut layout);
    layout.open_overview();
    Op::CompleteAnimations.apply(&mut layout);
    assert!(layout.activate_window_without_scrolling(&2));
    assert!(matches!(
        layout.monitors().next().unwrap().workspace_switch.as_ref(),
        Some(super::super::monitor::WorkspaceSwitch::Hover(_))
    ));

    layout.update_options(Options {
        nacre: niri_config::Nacre {
            overview_hover: false,
            ..Default::default()
        },
        ..Default::default()
    });

    assert!(!layout.activate_window_without_scrolling(&1));
    assert!(!matches!(
        layout.monitors().next().unwrap().workspace_switch.as_ref(),
        Some(super::super::monitor::WorkspaceSwitch::Hover(_))
    ));
    layout.verify_invariants();
}

#[test]
fn overview_drag_moves_window_into_hidden_stack() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let first = shown(&layout, "output1");
    layout.create_stack(Some("other".to_owned()));
    add_window(&mut layout, 2);
    let other = shown(&layout, "output1");
    let target = layout.stack_active_workspace(other).unwrap();
    layout.focus_stack(&WorkspaceReference::Id(first));
    layout.toggle_stacks_view();
    layout.clock.set_complete_instantly(true);
    layout.advance_animations();
    layout.clock.set_complete_instantly(false);
    let output = layout.active_output().unwrap().clone();
    let columns = super::super::stack_overview::columns(
        layout
            .stacks()
            .iter()
            .map(|c| (c.id, 1280. * layout.overview_zoom())),
        first,
        (1280., 720.).into(),
        1.,
        false,
    );
    let source = columns.iter().find(|c| c.id == first).unwrap();
    let destination = columns.iter().find(|c| c.id == other).unwrap();
    let from = (source.bounds.loc.x + 40., 360.).into();
    let to = (destination.bounds.loc.x + 40., 360.).into();
    assert!(layout.interactive_move_begin(1, &output, from));
    assert!(layout.interactive_move_update(&1, (300., 0.).into(), output, to));
    layout.interactive_move_end(&1);
    assert!(layout
        .find_workspace_by_id(target)
        .unwrap()
        .1
        .has_window(&1));
    assert_eq!(shown(&layout, "output1"), first);
    layout.verify_invariants();
}

#[test]
fn overview_drop_hits_hidden_desk_column_with_two_outputs_at_both_scales() {
    for source_scale in [1., 1.5] {
        let mut layout = enabled_layout();
        Op::AddScaledOutput {
            id: 1,
            scale: source_scale,
            layout_config: None,
        }
        .apply(&mut layout);
        Op::AddScaledOutput {
            id: 2,
            scale: if source_scale == 1. { 1.5 } else { 1. },
            layout_config: None,
        }
        .apply(&mut layout);
        let output = layout
            .outputs()
            .find(|output| output.name() == "output1")
            .unwrap()
            .clone();
        add_window(&mut layout, 31);
        let source = layout.stack_for_output(&output).unwrap();
        let target = layout.create_stack(Some("drop-target".into()));
        add_window(&mut layout, 32);
        add_window(&mut layout, 33);
        add_window(&mut layout, 34);
        layout.focus_stack(&WorkspaceReference::Id(source));
        let target_workspace = layout.stack_active_workspace(target).unwrap();
        layout.toggle_stacks_view();
        layout.clock.set_complete_instantly(true);
        layout.advance_animations();
        layout.clock.set_complete_instantly(false);
        let preview = layout
            .stack_previews(&output)
            .into_iter()
            .find(|preview| preview.id == target)
            .expect("hidden stack preview is present on source output");
        let columns = super::super::stack_overview::columns(
            layout
                .stacks()
                .iter()
                .map(|stack| (stack.id, 1280. * layout.overview_zoom())),
            source,
            (1280., 720.).into(),
            1.,
            false,
        );
        let source_column = columns.iter().find(|column| column.id == source).unwrap();
        let from = (source_column.bounds.loc.x + 40., 360.).into();
        let to = preview.geometry.loc + preview.geometry.size.to_point().downscale(2.);
        let target_ws = layout.find_workspace_by_id(target_workspace).unwrap().1;
        let expected = target_ws
            .scrolling_insert_position((to - preview.geometry.loc).downscale(preview.zoom));
        let expected_column = match expected {
            super::super::monitor::InsertPosition::InColumn(column, _)
            | super::super::monitor::InsertPosition::NewColumn(column) => column,
            super::super::monitor::InsertPosition::Floating => panic!("test windows are tiled"),
        };
        assert!(
            target_ws
                .tiles_with_ipc_layouts()
                .filter_map(|(_, layout)| layout.pos_in_scrolling_layout)
                .map(|(column, _)| column)
                .max()
                .unwrap_or(0)
                >= 2
        );
        assert!(layout.interactive_move_begin(31, &output, from));
        assert!(layout.interactive_move_update(&31, (300., 0.).into(), output, to));
        layout.interactive_move_end(&31);
        let dropped = layout.find_workspace_by_id(target_workspace).unwrap().1;
        assert!(dropped.has_window(&31));
        let dropped_layout = dropped
            .tiles_with_ipc_layouts()
            .find(|(tile, _)| tile.window().id() == &31)
            .unwrap()
            .1;
        assert_eq!(
            dropped_layout.pos_in_scrolling_layout.unwrap().0 - 1,
            expected_column
        );
        assert_eq!(shown(&layout, "output1"), source);
        layout.verify_invariants();
    }
}

#[test]
fn empty_hidden_source_is_kept_until_overview_drop_finishes() {
    let mut layout = enabled_layout();
    Op::AddScaledOutput {
        id: 1,
        scale: 1.5,
        layout_config: None,
    }
    .apply(&mut layout);
    Op::AddScaledOutput {
        id: 2,
        scale: 1.0,
        layout_config: None,
    }
    .apply(&mut layout);
    let output = layout
        .outputs()
        .find(|output| output.name() == "output1")
        .unwrap()
        .clone();
    let source = layout.create_stack(None);
    layout.set_stack_name(&WorkspaceReference::Id(source), None);
    add_window(&mut layout, 41);
    let target = layout.create_stack(Some("destination".into()));
    add_window(&mut layout, 42);
    add_window(&mut layout, 43);
    let current = layout.create_stack(None);
    layout.focus_stack(&WorkspaceReference::Id(current));
    let source_workspace = layout.stack_active_workspace(source).unwrap();
    let target_workspace = layout.stack_active_workspace(target).unwrap();
    layout.toggle_stacks_view();
    layout.clock.set_complete_instantly(true);
    layout.advance_animations();
    layout.clock.set_complete_instantly(false);
    let previews = layout.stack_previews(&output);
    let source_preview = previews
        .iter()
        .find(|preview| preview.id == source)
        .unwrap();
    let target_preview = previews
        .iter()
        .find(|preview| preview.id == target)
        .unwrap();
    let from = source_preview.geometry.loc + source_preview.geometry.size.to_point().downscale(2.);
    let to = target_preview.geometry.loc + target_preview.geometry.size.to_point().downscale(2.);
    let expected = layout
        .find_workspace_by_id(target_workspace)
        .unwrap()
        .1
        .scrolling_insert_position(
            (to - target_preview.geometry.loc).downscale(target_preview.zoom),
        );
    let expected_column = match expected {
        super::super::monitor::InsertPosition::InColumn(column, _)
        | super::super::monitor::InsertPosition::NewColumn(column) => column,
        super::super::monitor::InsertPosition::Floating => panic!("test windows are tiled"),
    };
    assert!(layout.interactive_move_begin(41, &output, from));
    assert!(layout.interactive_move_update(&41, (300., 0.).into(), output, to));
    assert!(layout.stacks().iter().any(|stack| stack.id == source));
    assert!(layout
        .stack_workspaces(source)
        .all(|workspace| !workspace.has_windows()));
    layout.interactive_move_end(&41);
    assert!(layout
        .find_workspace_by_id(target_workspace)
        .unwrap()
        .1
        .has_window(&41));
    assert!(!layout.stacks().iter().any(|stack| stack.id == source));
    let moved = layout
        .find_workspace_by_id(target_workspace)
        .unwrap()
        .1
        .tiles_with_ipc_layouts()
        .find(|(tile, _)| tile.window().id() == &41)
        .unwrap()
        .1;
    assert_eq!(
        moved.pos_in_scrolling_layout.unwrap().0 - 1,
        expected_column
    );
    assert!(layout.stack_workspaces(source).count() == 0);
    assert_ne!(source_workspace, target_workspace);
    layout.verify_invariants();
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: ProptestConfig::default().cases.max(128),
        .. ProptestConfig::default()
    })]
    #[test]
    fn actual_drop_target_correctness_property(
        output_index in 0usize..2,
        row_choice in 0usize..2,
        column_choice in 0u8..5,
        x_raw in 4_000u16..=61_535,
        y_raw in 4_000u16..=61_535,
    ) {
        let mut layout = enabled_layout();
        Op::AddScaledOutput { id: 1, scale: 1.0, layout_config: None }.apply(&mut layout);
        Op::AddScaledOutput { id: 2, scale: 1.5, layout_config: None }.apply(&mut layout);
        let outputs: Vec<_> = (1..=2).map(|id| {
            layout.outputs().find(|output| output.name() == format!("output{id}")).unwrap().clone()
        }).collect();
        let mut endpoints = Vec::new();
        for (index, output) in outputs.iter().enumerate() {
            layout.focus_output(output);
            let source = layout.stack_for_output(output).unwrap();
            let moved_window = 100 + index;
            add_window(&mut layout, moved_window);
            let target = layout.create_stack(Some(format!("property-target-{index}")));
            for seed in 0..4 {
                add_window(&mut layout, 200 + index * 10 + seed);
            }
            let target_workspace = layout.stack_active_workspace(target).unwrap();
            layout.monitor_for_output_mut(output).unwrap().add_workspace_bottom();
            layout.move_to_workspace(Some(&(202 + index * 10)), 1, ActivateWindow::No);
            layout.move_to_workspace(Some(&(203 + index * 10)), 1, ActivateWindow::No);
            let second_workspace_id = layout.monitor_for_output(output).unwrap().workspaces[1].id();
            layout.focus_stack(&WorkspaceReference::Id(source));
            let stored_rows: Vec<_> = layout
                .stack_workspaces(target)
                .map(|workspace| workspace.id())
                .collect();
            prop_assert!(stored_rows.contains(&target_workspace));
            prop_assert!(stored_rows.contains(&second_workspace_id));
            for row in [target_workspace, second_workspace_id] {
                let workspace = layout.find_workspace_by_id(row).unwrap().1;
                prop_assert!(workspace.has_windows());
                let columns: Vec<_> = workspace
                    .tiles_with_ipc_layouts()
                    .filter_map(|(_, info)| {
                        info.pos_in_scrolling_layout.map(|(column, _)| column)
                    })
                    .collect();
                prop_assert!(columns.len() >= 2);
                prop_assert!(columns.iter().min() < columns.iter().max());
            }
            endpoints.push((source, target, moved_window, [target_workspace, second_workspace_id]));
        }
        layout.toggle_stacks_view();
        layout.clock.set_complete_instantly(true);
        layout.advance_animations();

        let (source, target, moved_window, target_rows) = endpoints[output_index];
        let output = outputs[output_index].clone();
        let target_workspace = target_rows[row_choice];
        {
            let stack = layout
                .stacks
                .iter_mut()
                .find(|stack| stack.id == target)
                .unwrap();
            stack.active_workspace = Some(target_workspace);
            stack
                .workspaces
                .iter_mut()
                .find(|workspace| workspace.id() == target_workspace)
                .unwrap()
                .center_visible_columns();
        }
        let x_fraction = f64::from(x_raw) / 65_535.;
        let y_fraction = f64::from(y_raw) / 65_535.;
        let (start, hovered_screen, expected_column) = {
            let (_, source_geometry, _) = layout
                .stack_window_preview(&output, &moved_window)
                .unwrap();
            let previews = layout.stack_previews(&output);
            let target_preview = previews
                .iter()
                .find(|preview| {
                    preview.id == target && preview.workspace.id() == target_workspace
                })
                .unwrap();
            let target_geometry = target_preview.geometry;
            let target_zoom = target_preview.zoom;
            let target_ws = layout.find_workspace_by_id(target_workspace).unwrap().1;
            let output_view = Rectangle::from_size(super::super::output_size(&output));
            let preview_visible = target_geometry.intersection(output_view).unwrap();
            let preview_local_clip = Rectangle::new(
                (preview_visible.loc - target_geometry.loc).downscale(target_zoom),
                preview_visible.size.downscale(target_zoom),
            );
            let view = Rectangle::from_size(target_ws.view_size())
                .intersection(preview_local_clip)
                .unwrap();
            let x_fraction = (f64::from(column_choice) + x_fraction) / 5.;
            let local = Point::from((
                view.loc.x + view.size.w * x_fraction,
                view.loc.y + view.size.h * y_fraction,
            ));
            let hovered_screen = target_geometry.loc + local.upscale(target_zoom);
            let column_at = |point| match target_ws.scrolling_insert_position(point) {
                super::super::monitor::InsertPosition::InColumn(column, _)
                | super::super::monitor::InsertPosition::NewColumn(column) => column,
                super::super::monitor::InsertPosition::Floating => unreachable!(),
            };
            let expected_column = column_at(local);
            // Exactly halfway between two places, the rounding of the way to the screen and back
            // decides, and both places are right.
            for (x, y) in [(0.001, 0.), (-0.001, 0.), (0., 0.001), (0., -0.001)] {
                prop_assume!(column_at(local + Point::from((x, y))) == expected_column);
            }
            let start = source_geometry.loc + source_geometry.size.to_point().downscale(2.);
            (start, hovered_screen, expected_column)
        };
        prop_assert!(layout.interactive_move_begin(moved_window, &output, start));
        prop_assert!(layout.interactive_move_update(
            &moved_window,
            (300., 0.).into(),
            output.clone(),
            hovered_screen,
        ));
        prop_assert!(layout.stacks.iter().any(|stack| stack.id == source));
        layout.interactive_move_end(&moved_window);
        layout.clock.set_complete_instantly(false);
        let actual_target = layout.stacks.iter().find(|stack| {
            stack.id == target
                && stack
                    .workspaces
                    .iter()
                    .any(|workspace| workspace.id() == target_workspace)
        });
        prop_assert!(actual_target.is_some(), "hovered stack/workspace must receive the move");
        let actual_workspace = layout.find_workspace_by_id(target_workspace).unwrap().1;
        prop_assert!(actual_workspace.has_window(&moved_window), "hovered workspace must receive the move");
        let moved_layout = actual_workspace
            .tiles_with_ipc_layouts()
            .find(|(candidate, _)| candidate.window().id() == &moved_window)
            .map(|(_, info)| info)
            .unwrap();
        prop_assert_eq!(moved_layout.pos_in_scrolling_layout.unwrap().0 - 1, expected_column);
        layout.verify_invariants();

    }
}

#[test]
fn keyboard_stack_switch_reuses_swipe_transition_and_is_interruptible() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let first = shown(&layout, "output1");
    let second = layout.create_stack(Some("second".into()));
    let third = layout.create_stack(Some("third".into()));
    layout.focus_stack(&WorkspaceReference::Id(first));

    layout.focus_stack_next();
    assert_eq!(shown(&layout, "output1"), second);
    layout.clock.set_unadjusted(Duration::from_millis(100));
    let transition = layout.stack_switch.as_ref().unwrap();
    assert!(transition.offset() > 0.);
    let first_x = transition.offset() + transition.other_offset_delta;
    let second_x = transition.offset();
    assert!(first_x < 0.);

    // The outgoing stack is still visible at its current position when the direction reverses.
    layout.focus_stack_previous();
    assert_eq!(shown(&layout, "output1"), first);
    let transition = layout.stack_switch.as_ref().unwrap();
    assert!((transition.offset() - first_x).abs() < 0.01);
    assert!(transition.offset() < 0.);
    assert!((transition.offset() + transition.other_offset_delta - second_x).abs() < 0.01);

    // Further next presses are resolved from the pending target, so a third stack is not
    // repeatedly replaced by the same second stack while this transition is in flight.
    layout.focus_stack_next();
    layout.focus_stack_next();
    assert_eq!(shown(&layout, "output1"), second);
    assert_eq!(
        layout.stack_switch_pending.as_ref().map(|(_, id, _)| *id),
        Some(third)
    );
    layout.focus_stack_next();
    assert_eq!(
        layout.stack_switch_pending.as_ref().map(|(_, id, _)| *id),
        Some(first)
    );
    layout.clock.set_unadjusted(Duration::from_secs(5));
    layout.update_stack_switch_render_state();
    assert_eq!(shown(&layout, "output1"), first);
    assert_ne!(shown(&layout, "output1"), third);
}

#[test]
fn two_desk_next_and_previous_use_opposite_wrap_directions() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let first = shown(&layout, "output1");
    let second = layout.create_stack(Some("second".into()));
    layout.focus_stack(&WorkspaceReference::Id(first));
    let width = layout.monitor_for_output(&output).unwrap().view_size().w;

    layout.focus_stack_next();
    assert_eq!(shown(&layout, "output1"), second);
    assert!(layout.stack_switch.as_ref().unwrap().offset() > 0.);
    layout.clock.set_unadjusted(Duration::from_secs(5));
    layout.update_stack_switch_render_state();

    layout.focus_stack_previous();
    assert_eq!(shown(&layout, "output1"), first);
    assert!(layout.stack_switch.as_ref().unwrap().offset() < 0.);
    assert!((layout.stack_switch.as_ref().unwrap().offset().abs() - width).abs() < 0.01);
}

#[test]
fn stack_switch_is_instant_when_animations_are_off() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let first = shown(&layout, "output1");
    let second = layout.create_stack(Some("second".into()));
    layout.focus_stack(&WorkspaceReference::Id(first));
    Rc::make_mut(&mut layout.options).animations.off = true;
    layout.focus_stack_next();
    assert_eq!(shown(&layout, "output1"), second);
    assert!(layout.stack_switch.is_none());
}

#[test]
fn operation_generator_does_not_duplicate_detached_window_ids() {
    let mut layout = enabled_layout();
    check_ops_on_layout(
        &mut layout,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(5),
            },
            Op::RemoveOutput(1),
            Op::AddNamedWorkspace {
                ws_name: 1,
                output_name: None,
                layout_config: None,
            },
            Op::AddWindowToNamedWorkspace {
                params: TestWindowParams::new(5),
                ws_name: 1,
            },
        ],
    );
    assert_eq!(layout.windows().count(), 1);
}

#[test]
fn naming_workspace_by_id_updates_its_owning_monitor_boundaries() {
    let mut options = Options::default();
    options.layout.stacks.names = vec!["desk2".into(), "desk3".into()];
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    check_ops_on_layout(
        &mut layout,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
            Op::CreateStack(Some(9)),
            Op::CreateStack(Some(3)),
            Op::AddOutput(2),
            Op::RemoveOutput(1),
        ],
    );
    check_ops_on_layout(
        &mut layout,
        [
            Op::FocusWindowPrevious,
            Op::AddOutput(3),
            Op::MoveWindowToWorkspace {
                window_id: None,
                workspace_idx: 1,
            },
            Op::SetWorkspaceNameByReference {
                new_ws_name: 1,
                reference: WorkspaceReferenceOp::ExistingId(3),
            },
        ],
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: ProptestConfig::default().cases.max(128),
        ..ProptestConfig::default()
    })]
    #[test]
    fn stack_operations_preserve_invariants(ops in prop::collection::vec(any::<Op>(), 0..100)) {
        let mut options = Options::default();
        options.layout.stacks.names = vec!["desk2".into(), "desk3".into()];
        let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
        // Start with a visible output, a hidden populated stack, and a persistent empty
        // stack. Unplugging the first output detaches both stacks while the second
        // output remains active, so random operations start in the mixed state that exposed MRU.
        check_ops_on_layout(
            &mut layout,
            [
                Op::AddOutput(1),
                Op::AddWindow { params: TestWindowParams::new(1) },
                Op::CreateStack(Some(9)),
                Op::CreateStack(Some(3)),
                Op::AddOutput(2),
                Op::FocusOutput(2),
                Op::FocusStack(3),
                Op::AddWindow {
                    params: TestWindowParams::new(20),
                },
                Op::FocusOutput(1),
                Op::RemoveOutput(1),
                Op::CloseWindow(20),
            ],
        );
        assert!(layout.active_output().is_some());
        let detached: Vec<_> = layout
            .stacks()
            .into_iter()
            .filter(|stack| stack.output.is_none())
            .collect();
        assert!(detached.iter().any(|stack| {
            layout
                .stack_workspaces(stack.id)
                .any(|workspace| workspace.has_windows())
        }));
        assert!(detached.iter().any(|stack| {
            layout
                .stack_workspaces(stack.id)
                .any(|workspace| !workspace.has_windows())
        }));
        check_ops_on_layout(&mut layout, ops);
    }
}

#[test]
fn stack_rename_persists_empty_named_stack_and_keeps_names_apart() {
    let mut options = Options::default();
    options.layout.stacks.enabled = true;
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    Op::AddOutput(1).apply(&mut layout);
    let created = layout.create_stack(Some("  research  ".into()));
    assert_eq!(
        layout
            .stacks()
            .iter()
            .find(|c| c.id == created)
            .unwrap()
            .name
            .as_deref(),
        Some("research")
    );
    assert!(layout.set_stack_name(&WorkspaceReference::Id(created), Some("work".into())));
    assert!(layout.set_stack_name(&WorkspaceReference::Index(1), Some("Work".into())));
    assert_eq!(layout.stacks()[0].name.as_deref(), Some("Work 2"));
    layout.verify_invariants();
    assert!(layout.set_stack_name(&WorkspaceReference::Id(created), Some("  ".into())));
    assert!(layout.stacks().iter().any(|c| c.id == created));
    layout.verify_invariants();
}

#[test]
fn renamed_config_stack_keeps_origin_and_runtime_name_without_duplicates() {
    let mut config = Config::default();
    config.layout.stacks.names = vec!["work".into()];
    let mut layout = Layout::new(Clock::with_time(Duration::ZERO), &config);
    Op::AddOutput(1).apply(&mut layout);
    let configured = layout
        .stacks()
        .into_iter()
        .find(|stack| stack.name.as_deref() == Some("work"))
        .unwrap()
        .id;

    assert!(layout.set_stack_name(
        &WorkspaceReference::Name("work".into()),
        Some("research".into())
    ));
    layout.update_config(&config);
    assert_eq!(
        layout
            .stacks()
            .iter()
            .filter(|stack| stack.name.as_deref() == Some("research"))
            .count(),
        1
    );
    assert_eq!(layout.create_stack(Some("work".into())), configured);

    let another = layout.create_stack(Some("personal".into()));
    assert!(layout.set_stack_name(&WorkspaceReference::Id(another), Some("work".into())));
    assert_eq!(layout.stack_label(another), "work 2");

    config.layout.stacks.names.clear();
    layout.update_config(&config);
    let renamed = layout
        .stacks
        .iter()
        .find(|stack| stack.id == configured)
        .unwrap();
    assert_eq!(renamed.name.as_deref(), Some("research"));
    assert!(renamed.persistent);
    assert_eq!(renamed.configured_name, None);
    layout.verify_invariants();
}

fn settle(layout: &mut Layout<TestWindow>, seconds: u64) {
    layout.clock.set_unadjusted(Duration::from_secs(seconds));
    layout.advance_animations();
    layout.update_stack_switch_render_state();
    layout.verify_invariants();
}

/// The previews on `output`, the shown stack included, left to right by stack.
fn columns_on(layout: &Layout<TestWindow>, output: &Output) -> Vec<(u64, f64, f64)> {
    let shown = layout.stack_for_output(output).unwrap();
    let native = layout.monitor_for_output(output).unwrap();
    let geo = native.workspaces_render_geo().next().unwrap();
    let mut columns = vec![(shown, geo.loc.x, geo.size.w)];
    for preview in layout.stack_previews(output) {
        // One entry per drawing: its workspaces share a place, a copy has another one.
        let x = preview.geometry.loc.x;
        if !columns.iter().any(|c| c.0 == preview.id && c.1 == x) {
            columns.push((preview.id, x, preview.geometry.size.w));
        }
    }
    columns.sort_by(|a, b| a.1.total_cmp(&b.1));
    columns
}

#[test]
fn stacks_view_fits_every_stack_and_rotates_in_order() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let width = output_size(&output).w;
    let mut stacks = vec![shown(&layout, "output1")];
    for name in ["b", "c", "d", "e"] {
        stacks.push(layout.create_stack(Some(name.into())));
    }
    layout.focus_stack(&WorkspaceReference::Id(stacks[2]));

    layout.toggle_stacks_view();
    settle(&mut layout, 5);
    assert!(layout.stacks_view_is_open());
    let columns = columns_on(&layout, &output);
    assert_eq!(columns.iter().map(|c| c.0).collect::<Vec<_>>(), stacks);
    for pair in columns.windows(2) {
        assert!(pair[0].1 + pair[0].2 < pair[1].1, "previews must not touch");
    }
    assert!(columns[0].1 >= 0., "{columns:?}");
    assert!(columns[4].1 + columns[4].2 <= width, "{columns:?}");

    // One step to the right: everything slides one preview left, starting from where it was.
    layout.focus_stack_next();
    layout.advance_animations();
    layout.update_stack_switch_render_state();
    let start = columns_on(&layout, &output);
    let x = |columns: &[(u64, f64, f64)], id| columns.iter().find(|c| c.0 == id).unwrap().1;
    for id in &stacks[1..] {
        assert!((x(&start, *id) - x(&columns, *id)).abs() <= 2., "{start:?}");
    }
    settle(&mut layout, 10);
    let end = columns_on(&layout, &output);
    assert!((x(&end, stacks[3]) - x(&columns, stacks[2])).abs() <= 2.);
    assert_eq!(end[4].0, stacks[0], "the first stack follows the last");

    // Cancelling returns to the stack the view was opened from, choosing keeps the new one.
    layout.cancel_stacks_view();
    settle(&mut layout, 15);
    assert_eq!(shown(&layout, "output1"), stacks[2]);
    assert!(!layout.is_overview_open() && !layout.stacks_view_is_shown());
    layout.toggle_stacks_view();
    layout.focus_stack_next();
    layout.toggle_stacks_view();
    settle(&mut layout, 20);
    assert_eq!(shown(&layout, "output1"), stacks[3]);
    assert_eq!(layout.overview_zoom(), 1.);
}

#[test]
fn the_plain_overview_shows_one_stack_and_the_others_come_in_from_the_sides() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let width = output_size(&output).w;
    add_window(&mut layout, 1);
    for (name, window) in [("b", 2), ("c", 3)] {
        layout.create_stack(Some(name.into()));
        add_window(&mut layout, window);
    }
    layout.toggle_overview();
    settle(&mut layout, 5);
    assert!(layout.stack_previews(&output).is_empty());
    assert!(!layout.stack_overview_has_side_columns(&output));

    // Nothing is on screen yet in the first frame of zooming out.
    layout.toggle_stacks_view();
    layout.advance_animations();
    let columns = columns_on(&layout, &output);
    assert_eq!(columns.len(), 3);
    assert!(columns[0].1 + columns[0].2 <= 0., "{columns:?}");
    assert!(columns[2].1 >= width, "{columns:?}");
    settle(&mut layout, 10);
    let columns = columns_on(&layout, &output);
    assert!(columns[0].1 >= 0. && columns[2].1 + columns[2].2 <= width);
}

#[test]
fn each_overview_key_shows_its_own_view_and_then_goes_back() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let home = shown(&layout, "output1");
    let other = layout.create_stack(None);
    layout.focus_stack(&WorkspaceReference::Id(home));
    let later = |layout: &mut Layout<TestWindow>| {
        let now = layout.clock.now_unadjusted();
        settle(layout, now.as_secs() + 5);
    };
    later(&mut layout);
    let plain = layout.options.overview.zoom;
    let view = |layout: &mut Layout<TestWindow>| {
        later(layout);
        layout.verify_invariants();
        assert_eq!(layout.stacks_view_is_shown(), layout.stacks_view_is_open());
        match (layout.is_overview_open(), layout.stacks_view_is_open()) {
            (false, _) => "workspace",
            (true, false) => "overview",
            (true, true) => "stacks",
        }
    };

    layout.toggle_overview();
    assert_eq!(view(&mut layout), "overview");
    layout.toggle_stacks_view();
    assert_eq!(view(&mut layout), "stacks");

    // The plain overview is the one of the stack in the middle. Nothing jumps on the way.
    layout.focus_stack(&WorkspaceReference::Id(other));
    later(&mut layout);
    let before = (layout.overview_zoom(), columns_on(&layout, &output));
    layout.toggle_overview();
    assert_eq!(
        before,
        (layout.overview_zoom(), columns_on(&layout, &output))
    );
    assert_eq!(view(&mut layout), "overview");
    assert_eq!(shown(&layout, "output1"), other);
    assert!((layout.overview_zoom() - plain).abs() < 0.001);
    layout.toggle_overview();
    assert_eq!(view(&mut layout), "workspace");

    for back in [
        Layout::toggle_stacks_view,
        Layout::cancel_stacks_view,
        |layout: &mut Layout<TestWindow>| assert!(layout.close_overview()),
    ] {
        layout.toggle_stacks_view();
        assert_eq!(view(&mut layout), "stacks");
        back(&mut layout);
        assert_eq!(view(&mut layout), "workspace");
    }
}

#[test]
fn the_plain_overview_opens_while_the_stacks_view_closes() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    for _ in 0..2 {
        layout.create_stack(None);
    }
    let advance = |layout: &mut Layout<TestWindow>, ms| {
        let now = layout.clock.now_unadjusted() + Duration::from_millis(ms);
        layout.clock.set_unadjusted(now);
        layout.advance_animations();
    };
    let plain = layout.options.overview.zoom;
    for quickly in [false, true] {
        layout.toggle_stacks_view();
        advance(&mut layout, 5000);
        assert!(layout.stacks_view_is_open());
        let all = layout.overview_zoom();
        assert!(all < plain);
        layout.close_overview();
        advance(&mut layout, 40);
        assert!(layout.stacks_view_is_shown());

        // Nothing jumps when it opens again, and it ends as if the other view had never been there.
        let before = (layout.overview_zoom(), columns_on(&layout, &output));
        layout.toggle_overview();
        assert!(layout.is_overview_open() && !layout.stacks_view_is_open());
        let after = (layout.overview_zoom(), columns_on(&layout, &output));
        assert!((before.0 - after.0).abs() < 0.001);
        assert_eq!(before.1, after.1);
        layout.verify_invariants();
        if quickly {
            // The view of all stacks can come back on the way, too.
            advance(&mut layout, 40);
            layout.toggle_stacks_view();
            advance(&mut layout, 5000);
            assert!(layout.stacks_view_is_open());
            assert!((layout.overview_zoom() - all).abs() < 0.001);
            layout.close_overview();
            advance(&mut layout, 40);
            layout.overview_gesture_begin();
            assert!(!layout.stacks_view_is_open());
            layout.overview_gesture_end();
        } else {
            advance(&mut layout, 5000);
            assert!(!layout.stacks_view_is_shown());
            assert!((layout.overview_zoom() - plain).abs() < 0.001);
            assert_eq!(columns_on(&layout, &output).len(), 1);
            assert!(!layout.are_animations_ongoing(None));
            layout.toggle_overview();
        }
        advance(&mut layout, 5000);
        if layout.is_overview_open() {
            layout.toggle_overview();
            advance(&mut layout, 5000);
        }
        assert!(!layout.stacks_view_is_shown());
        layout.verify_invariants();
    }
}

#[test]
fn the_plain_overview_keeps_its_zoom_and_can_zoom_out_to_the_stacks() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    layout.create_stack(Some("b".into()));
    layout.create_stack(Some("c".into()));
    layout.toggle_overview();
    settle(&mut layout, 5);
    let normal = layout.options.overview.zoom;
    assert!((layout.overview_zoom() - normal).abs() < 0.001);

    layout.toggle_stacks_view();
    layout.advance_animations();
    assert!((layout.overview_zoom() - normal).abs() < 0.001, "no jump");
    assert!(layout.are_animations_ongoing(None));
    settle(&mut layout, 10);
    let three = layout.overview_zoom();
    assert!(three < normal);
    // A new stack makes room for itself.
    layout.create_stack(Some("d".into()));
    settle(&mut layout, 11);
    settle(&mut layout, 15);
    assert!(layout.overview_zoom() < three);

    // Back to the plain one, directly and after closing it.
    for seconds in [20, 30] {
        layout.toggle_overview();
        settle(&mut layout, seconds);
        assert!((layout.overview_zoom() - normal).abs() < 0.001);
        layout.close_overview();
        settle(&mut layout, seconds + 5);
    }
}

/// Delete a stack whose windows all close when asked.
fn delete(layout: &mut Layout<TestWindow>, stack: u64) -> Vec<usize> {
    let (_, windows) = layout
        .delete_stack(Some(&WorkspaceReference::Id(stack)))
        .unwrap();
    for window in &windows {
        layout.remove_window(window, Transaction::new());
    }
    layout.refresh(true);
    layout.verify_invariants();
    windows
}

#[test]
fn deleting_a_stack_closes_its_windows_and_leaves_the_others_alone() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let first = shown(&layout, "output1");
    add_window(&mut layout, 1);
    let second = layout.create_stack(Some("second".into()));
    add_window(&mut layout, 2);
    add_window(&mut layout, 3);
    let workspaces = |layout: &Layout<TestWindow>, id| -> Vec<_> {
        layout.stack_workspaces(id).map(|ws| ws.id()).collect()
    };
    let before = workspaces(&layout, first);

    let (name, mut windows) = layout.delete_stack(None).unwrap();
    windows.sort_unstable();
    assert_eq!((name.as_str(), windows), ("second", vec![2, 3]));
    layout.remove_window(&2, Transaction::new());
    layout.refresh(true);
    assert_eq!(shown(&layout, "output1"), second, "one window still asks");
    layout.remove_window(&3, Transaction::new());
    layout.refresh(true);
    layout.verify_invariants();
    assert_eq!(shown(&layout, "output1"), first);
    assert!(!layout.stacks().iter().any(|c| c.id == second));
    assert_eq!(workspaces(&layout, first), before, "nothing moves here");
    assert!(layout.delete_stack(None).is_none(), "the last stack stays");

    // A hidden one is deleted without changing what is shown, also the only hidden one.
    let third = layout.create_stack(Some("third".into()));
    add_window(&mut layout, 4);
    layout.focus_stack(&WorkspaceReference::Id(first));
    assert_eq!(delete(&mut layout, third), [4]);
    assert_eq!(shown(&layout, "output1"), first);
    assert_eq!(layout.stacks().len(), 1);
    assert_eq!(layout.windows().count(), 1);
}

#[test]
fn a_stack_whose_program_stays_open_is_kept() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let stack = layout.create_stack(Some("writing".into()));
    add_window(&mut layout, 1);
    assert!(layout.delete_stack(None).is_some());
    settle(&mut layout, 59);
    layout.refresh(true);
    assert_eq!(shown(&layout, "output1"), stack);
    // The program was told not to close. Closing it much later is no longer part of deleting.
    settle(&mut layout, 62);
    layout.refresh(true);
    layout.remove_window(&1, Transaction::new());
    layout.refresh(true);
    layout.verify_invariants();
    assert_eq!(shown(&layout, "output1"), stack);
}

#[test]
fn every_screen_keeps_a_stack() {
    let mut layout = enabled_layout();
    for screens in 1..=3 {
        Op::AddOutput(screens).apply(&mut layout);
        assert_eq!(layout.stacks().len(), screens);
        for stack in layout.stacks() {
            assert!(layout
                .delete_stack(Some(&WorkspaceReference::Id(stack.id)))
                .is_none());
            assert!(!layout.ask_to_delete_stack(Some(&WorkspaceReference::Id(stack.id))));
        }
        assert!(!layout.stacks_view_is_open());
    }
    // With one more, any of them can go, and the hidden one takes its place.
    let shown_before = shown(&layout, "output2");
    let extra = layout.create_stack(Some("extra".into()));
    Op::FocusOutput(1).apply(&mut layout);
    delete(&mut layout, shown_before);
    assert_eq!(layout.stacks().len(), 3);
    assert!(layout.stacks().iter().any(|c| c.id == extra));
    assert!(layout.stacks().iter().all(|c| c.output.is_some()));
    // At the laptop alone they can go again.
    Op::RemoveOutput(2).apply(&mut layout);
    Op::RemoveOutput(3).apply(&mut layout);
    layout.create_stack(Some("second".into()));
    let hidden = layout
        .stacks()
        .iter()
        .find(|c| c.output.is_none())
        .unwrap()
        .id;
    delete(&mut layout, hidden);
    while layout.stacks().len() > 1 {
        let id = layout.stacks()[0].id;
        delete(&mut layout, id);
    }
    assert!(layout.delete_stack(None).is_none());
}

#[test]
fn a_screen_beside_others_gets_a_stack_of_its_own() {
    let config = Config::parse_mem(
        "workspace \"a\"\nworkspace \"b\"\nworkspace \"c\"\nlayout { stacks { on; }; }",
    )
    .unwrap();
    let mut layout = Layout::new(Clock::with_time(Duration::ZERO), &config);
    Op::AddOutput(1).apply(&mut layout);
    let laptop = shown(&layout, "output1");
    add_window(&mut layout, 1);
    let private = layout.create_stack(Some("Private".into()));
    add_window(&mut layout, 2);
    layout.focus_stack(&WorkspaceReference::Id(laptop));
    settle(&mut layout, 5);

    Op::AddOutput(2).apply(&mut layout);
    layout.update_config(&config);
    layout.refresh(true);
    layout.verify_invariants();
    let projector = shown(&layout, "output2");
    assert!(projector != private && projector != laptop);
    assert_eq!(layout.stacks().len(), 3);
    assert_eq!(layout.stack_workspaces(projector).count(), 3);
    assert_eq!(layout.stack_window_count(projector), 0);

    // Unused, it goes with its screen.
    Op::RemoveOutput(2).apply(&mut layout);
    layout.verify_invariants();
    let ids: Vec<_> = layout.stacks().iter().map(|c| c.id).collect();
    assert_eq!(ids, [laptop, private]);

    // When a screen replaces the only one, it shows what was in use.
    Op::RemoveOutput(1).apply(&mut layout);
    Op::AddOutput(3).apply(&mut layout);
    assert_eq!(shown(&layout, "output3"), laptop);
    layout.verify_invariants();
}

#[test]
fn deleting_the_first_stack_never_adds_workspaces_to_another() {
    let config = Config::parse_mem(
        "workspace \"a\"\nworkspace \"b\"\nworkspace \"c\"\nlayout { stacks { on; }; }",
    )
    .unwrap();
    let names = |layout: &Layout<TestWindow>, id| -> Vec<Option<String>> {
        let workspaces = layout.stack_workspaces(id);
        workspaces.map(|ws| ws.name().cloned()).collect()
    };
    for other_is_shown in [false, true] {
        let mut layout = Layout::new(Clock::with_time(Duration::ZERO), &config);
        Op::AddOutput(1).apply(&mut layout);
        let work = shown(&layout, "output1");
        add_window(&mut layout, 1);
        let gaming = layout.create_stack(Some("Gaming".into()));
        add_window(&mut layout, 2);
        let of_window = layout.active_workspace().unwrap().id();
        assert_eq!(names(&layout, gaming), [None, None, None]);
        if !other_is_shown {
            layout.focus_stack(&WorkspaceReference::Id(work));
            settle(&mut layout, 5);
        }

        assert_eq!(delete(&mut layout, work), [1]);
        // Nacre reloads the config with every new wallpaper.
        for ws in &config.workspaces {
            layout.ensure_named_workspace(ws);
        }
        layout.update_config(&config);
        layout.refresh(true);
        layout.verify_invariants();
        assert_eq!(shown(&layout, "output1"), gaming);
        let declared = ["a", "b", "c"].map(|name| Some(name.to_owned()));
        assert_eq!(names(&layout, gaming)[..3], declared);
        assert!(
            names(&layout, gaming).len() <= 4,
            "at most the one below the last"
        );
        assert_eq!(
            layout.stack_workspaces(gaming).next().unwrap().id(),
            of_window
        );
    }
}

#[test]
fn the_question_before_deleting_a_stack() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    assert!(!layout.ask_to_delete_stack(None), "the only stack stays");
    let work = layout.create_stack(Some("Work".into()));
    layout.create_stack(Some("Play".into()));
    layout.focus_stack(&WorkspaceReference::Id(work));
    settle(&mut layout, 5);
    let question = |layout: &Layout<TestWindow>| layout.delete_question();

    assert!(layout.ask_to_delete_stack(None));
    assert!(layout.stacks_view_is_open(), "it is asked in the view");
    assert_eq!(layout.stack_to_delete(), Some(work));
    assert_eq!(question(&layout).as_deref(), Some("Delete Work?"));
    add_window(&mut layout, 1);
    let one = "Delete Work and close its window?";
    assert_eq!(question(&layout).as_deref(), Some(one));
    add_window(&mut layout, 2);
    let two = "Delete Work and close its 2 windows?";
    assert_eq!(question(&layout).as_deref(), Some(two));
    assert_eq!(layout.windows().count(), 2, "asking closes nothing");

    layout.keep_stack();
    assert_eq!(layout.stack_to_delete(), None);
    // Turning to another stack, or leaving the view, is an answer too.
    layout.ask_to_delete_stack(None);
    layout.focus_stack_next();
    assert_eq!(layout.stack_to_delete(), None);
    layout.ask_to_delete_stack(None);
    layout.close_overview();
    assert_eq!(layout.stack_to_delete(), None);
    assert_eq!(layout.stacks().len(), 3);
    layout.verify_invariants();
}

#[test]
fn rotating_two_stacks_never_makes_the_one_left_jump() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let first = shown(&layout, "output1");
    layout.create_stack(Some("b".into()));
    layout.focus_stack(&WorkspaceReference::Id(first));
    layout.toggle_stacks_view();
    settle(&mut layout, 5);
    let x = |layout: &Layout<TestWindow>| {
        columns_on(layout, &output)
            .iter()
            .find(|column| column.0 == first)
            .unwrap()
            .1
    };
    let mut last = x(&layout);
    layout.focus_stack_next();
    for millis in (5_000..7_000).step_by(16) {
        layout.clock.set_unadjusted(Duration::from_millis(millis));
        layout.advance_animations();
        layout.update_stack_switch_render_state();
        let now = x(&layout);
        assert!(now <= last + 1. && last - now < 200., "{last} to {now}");
        last = now;
    }
    assert!(last < 200., "it rests on the left, at {last}");
}

/// Press every `every` ms, `steps` times (a multiple of 5 ms), and check each 5 ms frame: whatever
/// is on screen moved there from its place in the frame before, or came in at the edge. Returns the
/// speeds.
fn turn_without_jumps(count: usize, next: bool, held: bool, every: u64, steps: u64) -> Vec<f64> {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let width = output_size(&output).w;
    for idx in 1..count {
        layout.create_stack(Some(format!("stack {idx}")));
    }
    layout.toggle_stacks_view();
    settle(&mut layout, 5);
    let order: Vec<_> = layout.stacks.iter().map(|c| c.id).collect();
    let start = order
        .iter()
        .position(|id| *id == shown(&layout, "output1"))
        .unwrap();

    let drawn = |layout: &Layout<TestWindow>| {
        columns_on(layout, &output)
            .into_iter()
            .filter(|(_, x, w)| x + w > 1. && *x < width - 1.)
            .collect::<Vec<_>>()
    };
    let mut speeds = Vec::new();
    let mut before = drawn(&layout);
    for ms in (0..every * steps).step_by(5) {
        layout
            .clock
            .set_unadjusted(Duration::from_millis(5000 + ms));
        if ms % every == 0 {
            layout.set_stacks_rotation_held(held);
            if next {
                layout.focus_stack_next();
            } else {
                layout.focus_stack_previous();
            }
            layout.set_stacks_rotation_held(false);
        }
        layout.advance_animations();
        layout.update_stack_switch_render_state();
        let now = drawn(&layout);
        // The stack opposite the shown one may appear when an even carousel starts to turn.
        if ms > 0 || count % 2 == 1 || count == 2 {
            let limit = jump(width);
            for (id, x, w) in &now {
                let from = before
                    .iter()
                    .filter(|b| b.0 == *id)
                    .map(|b| x - b.1)
                    .min_by(|a, b| a.abs().total_cmp(&b.abs()));
                let at_edge = (x + w).min(width - x) < limit;
                assert!(
                    from.is_some_and(|d| d.abs() < limit) || at_edge,
                    "{count} stacks, {ms} ms: {id} appeared at {x}: {before:?} -> {now:?}"
                );
            }
            for (id, x, w) in &before {
                let stays = now.iter().any(|n| n.0 == *id && (n.1 - x).abs() < limit);
                let at_edge = (x + w).min(width - x) < limit;
                assert!(
                    stays || at_edge,
                    "{count} stacks, {ms} ms: {id} vanished at {x}: {before:?} -> {now:?}"
                );
            }
        }
        if let Some(speed) = now.iter().find_map(|(id, x, _)| {
            let b = before.iter().find(|b| b.0 == *id)?;
            ((x - b.1).abs() < jump(width)).then_some(x - b.1)
        }) {
            speeds.push(speed);
        }
        before = now;
    }
    settle(&mut layout, 60);
    let steps = steps as usize % count;
    let end = if next {
        start + steps
    } else {
        start + count - steps
    } % count;
    assert_eq!(shown(&layout, "output1"), order[end], "every step counts");
    speeds
}

/// More than this in one frame is a jump.
fn jump(width: f64) -> f64 {
    width * 0.15
}

#[test]
fn the_only_other_stack_stays_on_both_sides() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let width = output_size(&output).w;
    let second = layout.create_stack(None);
    layout.toggle_stacks_view();
    settle(&mut layout, 5);
    let sides = |layout: &Layout<TestWindow>| {
        let columns = columns_on(layout, &output);
        let [left, middle, right] = columns[..] else {
            panic!("{columns:?}");
        };
        assert_eq!((left.0, middle.0), (right.0, shown(layout, "output1")));
        assert_ne!(left.0, middle.0);
        assert!(left.1 >= 0. && right.1 + right.2 <= width, "{columns:?}");
        assert!(
            (left.1 + right.1 + right.2 - width).abs() < 2.,
            "{columns:?}"
        );
    };
    sides(&layout);
    for second in 1..=3 {
        layout.focus_stack_next();
        settle(&mut layout, 5 + 5 * second);
        sides(&layout);
    }
    // A third one takes the place of the second drawing.
    layout.create_stack(None);
    settle(&mut layout, 40);
    let mut ids: Vec<_> = columns_on(&layout, &output).iter().map(|c| c.0).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3);
    assert!(ids.contains(&second));
}

#[test]
fn holding_a_key_turns_the_stacks_evenly() {
    let every = STACKS_HOLD_STEP.as_millis() as u64;
    for count in [2, 3, 4, 5] {
        for next in [true, false] {
            let speeds = turn_without_jumps(count, next, true, every, 12);
            // Once moving, it neither stops between two stacks nor turns back.
            let moving = &speeds[speeds.len() / 4..];
            let sign = if next { -1. } else { 1. };
            let mean = moving.iter().sum::<f64>() / moving.len() as f64;
            assert!(mean * sign > 0.);
            for pair in moving.windows(4) {
                let speed = pair.iter().sum::<f64>() / 4.;
                assert!(
                    speed * sign > mean * sign * 0.45 && speed * sign < mean * sign * 1.5,
                    "{count} stacks: {speed} against {mean}"
                );
            }
        }
    }
}

#[test]
fn quick_taps_turn_the_stacks_without_jumps() {
    for next in [true, false] {
        for every in [60, 120, 200] {
            turn_without_jumps(3, next, false, every, 7);
            turn_without_jumps(5, next, false, every, 7);
        }
    }
}
