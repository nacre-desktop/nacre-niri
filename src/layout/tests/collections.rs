use super::*;
use crate::layout::collections::STACKS_HOLD_STEP;

fn enabled_layout() -> Layout<TestWindow> {
    Layout::with_options(Clock::with_time(Duration::ZERO), Options::default())
}

fn shown(layout: &Layout<TestWindow>, output: &str) -> u64 {
    layout
        .collections()
        .iter()
        .find(|c| c.output.as_deref() == Some(output))
        .unwrap()
        .id
}

/// Screens that return get what the fallback rules give them, not what they showed before.
fn without_screen_memory(layout: &mut Layout<TestWindow>) {
    let mut config = Config::default();
    config.layout.collections.restore_screens = false;
    layout.update_config(&config);
}

fn add_window(layout: &mut Layout<TestWindow>, id: usize) {
    Op::AddWindow {
        params: TestWindowParams::new(id),
    }
    .apply(layout);
}

#[test]
fn collection_swipe_tracks_fraction_of_output_width_and_cancel_keeps_source() {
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
        let target = layout.create_collection(Some("desk".into()));
        assert_ne!(source, target);

        assert!(layout.collection_switch_gesture_begin(&output));
        assert_eq!(
            layout.collection_switch_gesture_update(-150., Duration::from_millis(10)),
            Some(output.clone())
        );
        assert!(
            (layout
                .monitor_for_output(&output)
                .unwrap()
                .collection_switch_offset_x
                + f64::from(width) / 2.)
                .abs()
                < 0.01
        );
        let (_, incoming_x) = layout
            .collection_switch_render_workspace(&output)
            .expect("adjacent desk is rendered during the gesture");
        assert!((incoming_x - f64::from(width) / 2.).abs() < 0.01);

        layout.collection_switch_gesture_end(true);
        assert_eq!(shown(&layout, "output1"), target);
        assert!(layout.collection_switch_render_workspace(&output).is_some());
        layout.verify_invariants();
    }
}

#[test]
fn first_collection_swipe_frame_uses_only_the_axis_recognition_event() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    layout.create_collection(Some("desk".into()));
    let width = layout.monitor_for_output(&output).unwrap().view_size().w;

    assert!(layout.collection_switch_gesture_begin(&output));
    layout.collection_switch_gesture_update(-4., Duration::from_millis(1));
    let offset = layout
        .monitor_for_output(&output)
        .unwrap()
        .collection_switch_offset_x;
    assert!((offset + width * 4. / WORKSPACE_GESTURE_MOVEMENT).abs() < 0.01);
}

#[test]
fn collection_swipe_skips_a_collection_shown_elsewhere() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    let output1 = layout
        .outputs()
        .find(|output| output.name() == "output1")
        .unwrap()
        .clone();
    let elsewhere = shown(&layout, "output2");
    assert!(!layout.collection_switch_gesture_begin(&output1));

    Op::FocusOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let source = shown(&layout, "output1");
    let target = layout.create_collection(Some("desk".into()));
    layout.focus_collection(&WorkspaceReference::Id(source));
    for commit in [false, true] {
        assert!(layout.collection_switch_gesture_begin(&output1));
        layout.collection_switch_gesture_update(-180., Duration::from_millis(10));
        assert_eq!(shown(&layout, "output1"), source);
        layout.collection_switch_gesture_end(!commit);
        let expected = if commit { target } else { source };
        assert_eq!(shown(&layout, "output1"), expected);
        assert_eq!(shown(&layout, "output2"), elsewhere);
    }
    layout.verify_invariants();
}

#[test]
fn incoming_collection_fit_transform_matches_different_output_size_and_scale() {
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
    assert!(layout.collection_switch_gesture_begin(&output1));
    layout.collection_switch_gesture_update(-180., Duration::from_millis(10));
    let (incoming, incoming_x) = layout
        .collection_switch_render_workspace(&output1)
        .expect("stack of the unplugged output is available to preview");
    assert_eq!(incoming.view_size(), Size::from((900., 600.)));
    assert_eq!(incoming_x, 160.);
    let expected = (0.5, Point::from((135., 0.)));
    assert_eq!(
        layout.collection_switch_transform_for_workspace(&output1, incoming.id().get()),
        Some(expected)
    );
    let outgoing = layout
        .collection_switch_transform_for_workspace(&output1, outgoing_id)
        .expect("outgoing desk retains its swipe translation");
    assert_eq!(outgoing.0, 1.);
    assert_eq!(outgoing.1.x, -240.);
    assert!(layout.collection_switch_involves_workspace(&output1, outgoing_id));
    assert!(layout.collection_switch_involves_workspace(&output1, incoming.id().get()));
}

#[test]
fn collection_swipe_retarget_and_hotplug_clear_transient_state() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    layout.create_collection(Some("desk".into()));

    assert!(layout.collection_switch_gesture_begin(&output));
    layout.collection_switch_gesture_update(-180., Duration::ZERO);
    layout.collection_switch_gesture_end(false);
    assert!(layout.collection_switch_render_workspace(&output).is_some());

    // Starting a new gesture catches the in-flight settling animation and keeps the other desk
    // available for drawing while the new finger delta retargets the transition.
    assert!(layout.collection_switch_gesture_begin(&output));
    layout.collection_switch_gesture_update(30., Duration::from_millis(10));
    assert!(layout.collection_switch_render_workspace(&output).is_some());

    layout.remove_output(&output);
    assert!(layout.collection_switch_render_workspace(&output).is_none());
    assert!(layout
        .monitors()
        .all(|monitor| !monitor.collection_switch_active));
    layout.verify_invariants();
}

#[test]
fn one_collection_does_not_start_a_horizontal_transition() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    assert!(!layout.collection_switch_gesture_available(&output));
    assert!(!layout.collection_switch_gesture_begin(&output));
}

#[test]
fn unname_and_disable_clear_persisted_workspace_retention() {
    let mut config = Config::default();
    config.layout.collections.enabled = true;
    let mut layout = Layout::new(Clock::with_time(Duration::ZERO), &config);
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let first = layout.create_collection(Some("desk".into()));
    let workspace_id = layout.collection_active_workspace(first).unwrap();
    layout
        .monitor_for_output_mut(&output)
        .unwrap()
        .workspaces
        .iter_mut()
        .find(|workspace| workspace.id() == workspace_id)
        .unwrap()
        .set_collection_persistent(true);

    assert!(layout.set_collection_name(&WorkspaceReference::Id(first), None));
    assert!(!layout
        .monitor_for_output(&output)
        .unwrap()
        .workspaces
        .iter()
        .find(|workspace| workspace.id() == workspace_id)
        .unwrap()
        .collection_persistent());

    let second = layout.create_collection(Some("desk-two".into()));
    let workspace_id = layout.collection_active_workspace(second).unwrap();
    layout
        .monitor_for_output_mut(&output)
        .unwrap()
        .workspaces
        .iter_mut()
        .find(|workspace| workspace.id() == workspace_id)
        .unwrap()
        .set_collection_persistent(true);
    config.layout.collections.enabled = false;
    layout.update_config(&config);
    assert!(layout
        .monitors()
        .flat_map(|monitor| &monitor.workspaces)
        .all(|workspace| !workspace.collection_persistent()));
    layout.verify_invariants();
}

#[test]
fn unplug_keeps_collection_detached() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 9);
    let laptop = shown(&layout, "output1");
    Op::AddOutput(2).apply(&mut layout);
    Op::FocusOutput(2).apply(&mut layout);
    add_window(&mut layout, 1);
    let external = shown(&layout, "output2");
    let workspace_ids = layout
        .collections()
        .into_iter()
        .find(|c| c.id == external)
        .unwrap()
        .workspace_ids;
    Op::RemoveOutput(2).apply(&mut layout);
    let collections = layout.collections();
    let detached = collections.iter().find(|c| c.id == external).unwrap();
    assert!(detached.output.is_none());
    assert_eq!(detached.workspace_ids, workspace_ids);
    let laptop = collections.iter().find(|c| c.id == laptop).unwrap();
    assert!(laptop
        .workspace_ids
        .iter()
        .all(|id| !workspace_ids.contains(id)));
    assert!(layout.has_window(&1));
    layout.verify_invariants();
}

#[test]
fn replug_restores_collection_and_laptop_previous() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let laptop = shown(&layout, "output1");
    Op::AddOutput(2).apply(&mut layout);
    Op::FocusOutput(2).apply(&mut layout);
    add_window(&mut layout, 2);
    let external = shown(&layout, "output2");
    Op::RemoveOutput(2).apply(&mut layout);
    layout.focus_collection(&WorkspaceReference::Id(external));
    assert_eq!(shown(&layout, "output1"), external);
    Op::AddOutput(2).apply(&mut layout);
    assert_eq!(shown(&layout, "output2"), external);
    assert_eq!(shown(&layout, "output1"), laptop);
    layout.verify_invariants();
}

#[test]
fn replug_after_connected_swap_restores_both_home_collections() {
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
    layout.focus_collection(&WorkspaceReference::Id(external));
    assert_eq!(shown(&layout, "output2"), laptop);
    Op::RemoveOutput(2).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    assert_eq!(shown(&layout, "output1"), laptop);
    assert_eq!(shown(&layout, "output2"), external);
    assert_eq!(layout.collections().len(), 2);
    layout.verify_invariants();
}

#[test]
fn first_output_uses_first_configured_collection_without_mru_history() {
    let mut options = Options::default();
    options.layout.collections.names = vec!["configured-first".into(), "configured-second".into()];
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    Op::AddOutput(1).apply(&mut layout);

    let configured: Vec<_> = layout
        .collections
        .iter()
        .filter(|collection| collection.configured_name.is_some())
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
    let recent = layout.create_collection(Some("recently-used".into()));
    add_window(&mut layout, 91);

    let mut options = Options::clone(&layout.options);
    options.layout.collections.names = vec!["unused-config".into()];
    layout.update_options(options);
    let unused_config = layout
        .collections
        .iter()
        .find(|collection| collection.configured_name.as_deref() == Some("unused-config"))
        .unwrap()
        .id;
    assert!(layout
        .collections
        .iter()
        .find(|collection| collection.id == unused_config)
        .unwrap()
        .workspaces
        .iter()
        .all(|workspace| !workspace.has_windows()));

    Op::RemoveOutput(1).apply(&mut layout);
    assert_eq!(layout.collection_recent_use.last(), Some(&recent));
    let collection_count = layout.collections.len();
    Op::AddOutput(2).apply(&mut layout);

    assert_eq!(shown(&layout, "output2"), recent);
    assert_eq!(layout.collections.len(), collection_count);
    assert!(layout
        .collections
        .iter()
        .find(|collection| collection.id == unused_config)
        .unwrap()
        .original_output
        .is_none());
    assert!(layout.has_window(&91));
    layout.verify_invariants();
}

#[test]
fn replug_after_focusing_current_borrowed_collection_does_not_duplicate_it() {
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
            Op::FocusCollection(1),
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
fn replug_does_not_swap_away_for_a_return_collection_already_shown_elsewhere() {
    let mut layout = enabled_layout();
    without_screen_memory(&mut layout);
    Op::AddOutput(5).apply(&mut layout);
    Op::AddOutput(1).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);

    let returning = shown(&layout, "output5");
    let already_shown = shown(&layout, "output2");
    Op::FocusOutput(1).apply(&mut layout);
    layout.focus_collection(&WorkspaceReference::Id(returning));
    assert_eq!(shown(&layout, "output1"), returning);
    Op::RemoveOutput(5).apply(&mut layout);

    // A remembered return can become stale when its collection is shown on another output.
    layout
        .collection_returns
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
fn emptied_detached_collection_is_removed() {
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
    assert!(!layout.collections().iter().any(|c| c.id == external));
    layout.verify_invariants();
}

#[test]
fn laptop_virtual_collection_rotates() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let first = shown(&layout, "output1");
    layout.create_collection(Some("desk".to_owned()));
    let second = shown(&layout, "output1");
    assert_ne!(first, second);
    add_window(&mut layout, 2);
    layout.focus_collection_previous();
    assert_eq!(shown(&layout, "output1"), first);
    layout.focus_collection_next();
    assert_eq!(shown(&layout, "output1"), second);
    layout.verify_invariants();
}

#[test]
fn empty_laptop_home_remains_available_and_empty_virtual_desk_expires() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let home = shown(&layout, "output1");
    let desk = layout.create_collection(None);
    assert_ne!(home, desk);
    layout.focus_collection_previous();
    assert_eq!(shown(&layout, "output1"), home);
    assert!(layout
        .collections()
        .iter()
        .any(|collection| collection.id == desk));
    layout.clock.set_complete_instantly(true);
    layout.update_render_elements(None);
    layout.clock.set_complete_instantly(false);
    assert!(!layout
        .collections()
        .iter()
        .any(|collection| collection.id == desk));
    layout.verify_invariants();
}

#[test]
fn hiding_last_window_keeps_persistent_slot_with_empty_workspace_above_first() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    layout.create_collection(Some("persistent-home".into()));
    add_window(&mut layout, 51);
    let output = layout.outputs().next().unwrap().clone();
    layout
        .monitor_for_output_mut(&output)
        .unwrap()
        .workspaces
        .last_mut()
        .unwrap()
        .set_collection_persistent(true);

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
    assert!(monitor.workspaces[1].collection_persistent());
    assert!(!monitor.workspaces[1].has_windows());
    layout.verify_invariants();
}

#[test]
fn restored_persistent_slot_survives_workspace_move_and_scratchpad_hide() {
    let mut options = Options::default();
    options.layout.collections.names = vec!["collection2".into(), "collection3".into()];
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    check_ops_on_layout(
        &mut layout,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
            Op::CreateCollection(Some(9)),
            Op::CreateCollection(Some(3)),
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
            Op::RestoreCollectionState,
            Op::CycleCollection(false),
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
    options.layout.collections.enabled = true;
    options.layout.collections.names = vec!["collection2".into(), "collection3".into()];
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    check_ops_on_layout(
        &mut layout,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
            Op::CreateCollection(Some(9)),
            Op::CreateCollection(Some(3)),
            Op::AddOutput(2),
            Op::FocusOutput(2),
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
            Op::CreateCollection(Some(2)),
            Op::FocusWindowPrevious,
            Op::FocusWorkspaceDown,
            Op::RestoreCollectionState,
            Op::FocusWorkspaceByReference(WorkspaceReferenceOp::Index(1)),
        ],
    );

    let reference = WorkspaceReference::Index(1);
    let renamed_collection = layout
        .collections
        .iter()
        .enumerate()
        .find(|(index, collection)| collection.matches_reference(&reference, *index))
        .map(|(_, collection)| collection.id)
        .expect("the configured collection index exists before unname");
    Op::RenameCollection {
        reference: 1,
        name: None,
    }
    .apply(&mut layout);
    layout.verify_invariants();
    (layout, renamed_collection)
}

#[test]
fn unname_during_workspace_switch_defers_then_clears_row_retention() {
    let (mut layout, renamed_collection) = layout_with_unnamed_desk_during_workspace_switch();
    assert!(layout.deferred_collection_retention_cleanup);
    let monitor = layout
        .monitors()
        .find(|monitor| monitor.collection_id == Some(renamed_collection))
        .unwrap();
    assert!(monitor
        .workspaces
        .iter()
        .any(|workspace| workspace.collection_persistent()));

    layout.clock.set_complete_instantly(true);
    layout.advance_animations();
    layout.clock.set_complete_instantly(false);
    assert!(!layout.deferred_collection_retention_cleanup);
    let monitor = layout
        .monitors()
        .find(|monitor| monitor.collection_id == Some(renamed_collection))
        .unwrap();
    assert!(monitor.workspaces.len() != 2);
    assert!(monitor
        .workspaces
        .iter()
        .all(|workspace| !workspace.collection_persistent()));
    layout.verify_invariants();
}

#[test]
fn canceled_workspace_switch_flushes_deferred_row_retention_on_refresh() {
    let (mut layout, renamed_collection) = layout_with_unnamed_desk_during_workspace_switch();
    assert!(layout.deferred_collection_retention_cleanup);

    layout.move_workspace_down();
    assert!(layout.active_monitor().unwrap().workspace_switch.is_none());
    layout.refresh(false);

    assert!(!layout.deferred_collection_retention_cleanup);
    let monitor = layout
        .monitors()
        .find(|monitor| monitor.collection_id == Some(renamed_collection))
        .unwrap();
    assert!(monitor
        .workspaces
        .iter()
        .all(|workspace| !workspace.collection_persistent()));
    layout.verify_invariants();
}

#[test]
fn move_window_between_collections_preserves_window() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let first = shown(&layout, "output1");
    layout.create_collection(Some("desk".to_owned()));
    add_window(&mut layout, 2);
    layout.move_window_to_collection(&WorkspaceReference::Id(first));
    assert!(layout.has_window(&2));
    layout.focus_collection(&WorkspaceReference::Id(first));
    assert!(layout.active_workspace().unwrap().has_window(&2));
    layout.verify_invariants();
}

#[test]
fn overview_hit_testing_selects_detached_column() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let first = shown(&layout, "output1");
    layout.create_collection(Some("other".to_owned()));
    add_window(&mut layout, 2);
    let other = shown(&layout, "output1");
    let target = layout.collection_active_workspace(other).unwrap();
    layout.focus_collection(&WorkspaceReference::Id(first));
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
    let columns = super::super::collection_overview::columns(
        layout
            .collections()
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
    let (workspace, geometry, zoom) = layout.collection_window_preview(&output, &2).unwrap();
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
fn overview_hover_works_when_collections_are_disabled() {
    let mut options = Options::default();
    options.layout.collections.enabled = false;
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
fn overview_drag_moves_window_into_hidden_collection() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    add_window(&mut layout, 1);
    let first = shown(&layout, "output1");
    layout.create_collection(Some("other".to_owned()));
    add_window(&mut layout, 2);
    let other = shown(&layout, "output1");
    let target = layout.collection_active_workspace(other).unwrap();
    layout.focus_collection(&WorkspaceReference::Id(first));
    layout.toggle_stacks_view();
    layout.clock.set_complete_instantly(true);
    layout.advance_animations();
    layout.clock.set_complete_instantly(false);
    let output = layout.active_output().unwrap().clone();
    let columns = super::super::collection_overview::columns(
        layout
            .collections()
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
        let source = layout.collection_for_output(&output).unwrap();
        let target = layout.create_collection(Some("drop-target".into()));
        add_window(&mut layout, 32);
        add_window(&mut layout, 33);
        add_window(&mut layout, 34);
        layout.focus_collection(&WorkspaceReference::Id(source));
        let target_workspace = layout.collection_active_workspace(target).unwrap();
        layout.toggle_stacks_view();
        layout.clock.set_complete_instantly(true);
        layout.advance_animations();
        layout.clock.set_complete_instantly(false);
        let preview = layout
            .collection_previews(&output)
            .into_iter()
            .find(|preview| preview.id == target)
            .expect("hidden desk preview is present on source output");
        let columns = super::super::collection_overview::columns(
            layout
                .collections()
                .iter()
                .map(|collection| (collection.id, 1280. * layout.overview_zoom())),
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
    let source = layout.create_collection(None);
    add_window(&mut layout, 41);
    let target = layout.create_collection(Some("destination".into()));
    add_window(&mut layout, 42);
    add_window(&mut layout, 43);
    let current = layout.create_collection(None);
    layout.focus_collection(&WorkspaceReference::Id(current));
    let source_workspace = layout.collection_active_workspace(source).unwrap();
    let target_workspace = layout.collection_active_workspace(target).unwrap();
    layout.toggle_stacks_view();
    layout.clock.set_complete_instantly(true);
    layout.advance_animations();
    layout.clock.set_complete_instantly(false);
    let previews = layout.collection_previews(&output);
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
    assert!(layout
        .collections()
        .iter()
        .any(|collection| collection.id == source));
    assert!(layout
        .collection_workspaces(source)
        .all(|workspace| !workspace.has_windows()));
    layout.interactive_move_end(&41);
    assert!(layout
        .find_workspace_by_id(target_workspace)
        .unwrap()
        .1
        .has_window(&41));
    assert!(!layout
        .collections()
        .iter()
        .any(|collection| collection.id == source));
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
    assert!(layout.collection_workspaces(source).count() == 0);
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
            let source = layout.collection_for_output(output).unwrap();
            let moved_window = 100 + index;
            add_window(&mut layout, moved_window);
            let target = layout.create_collection(Some(format!("property-target-{index}")));
            for seed in 0..4 {
                add_window(&mut layout, 200 + index * 10 + seed);
            }
            let target_workspace = layout.collection_active_workspace(target).unwrap();
            layout.monitor_for_output_mut(output).unwrap().add_workspace_bottom();
            layout.move_to_workspace(Some(&(202 + index * 10)), 1, ActivateWindow::No);
            layout.move_to_workspace(Some(&(203 + index * 10)), 1, ActivateWindow::No);
            let second_workspace_id = layout.monitor_for_output(output).unwrap().workspaces[1].id();
            layout.focus_collection(&WorkspaceReference::Id(source));
            let stored_rows: Vec<_> = layout
                .collection_workspaces(target)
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
            let collection = layout
                .collections
                .iter_mut()
                .find(|collection| collection.id == target)
                .unwrap();
            collection.active_workspace = Some(target_workspace);
            collection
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
                .collection_window_preview(&output, &moved_window)
                .unwrap();
            let previews = layout.collection_previews(&output);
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
            let insert = target_ws.scrolling_insert_position(local);
            let expected_column = match insert {
                super::super::monitor::InsertPosition::InColumn(column, _)
                | super::super::monitor::InsertPosition::NewColumn(column) => column,
                super::super::monitor::InsertPosition::Floating => unreachable!(),
            };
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
        prop_assert!(layout.collections.iter().any(|collection| collection.id == source));
        layout.interactive_move_end(&moved_window);
        layout.clock.set_complete_instantly(false);
        let actual_target = layout.collections.iter().find(|collection| {
            collection.id == target
                && collection
                    .workspaces
                    .iter()
                    .any(|workspace| workspace.id() == target_workspace)
        });
        prop_assert!(actual_target.is_some(), "hovered desk/workspace must receive the move");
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
fn keyboard_collection_switch_reuses_swipe_transition_and_is_interruptible() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let first = shown(&layout, "output1");
    let second = layout.create_collection(Some("second".into()));
    let third = layout.create_collection(Some("third".into()));
    layout.focus_collection(&WorkspaceReference::Id(first));

    layout.focus_collection_next();
    assert_eq!(shown(&layout, "output1"), second);
    layout.clock.set_unadjusted(Duration::from_millis(100));
    let transition = layout.collection_switch.as_ref().unwrap();
    assert!(transition.offset() > 0.);
    let first_x = transition.offset() + transition.other_offset_delta;
    let second_x = transition.offset();
    assert!(first_x < 0.);

    // The outgoing desk is still visible at its current position when the direction reverses.
    layout.focus_collection_previous();
    assert_eq!(shown(&layout, "output1"), first);
    let transition = layout.collection_switch.as_ref().unwrap();
    assert!((transition.offset() - first_x).abs() < 0.01);
    assert!(transition.offset() < 0.);
    assert!((transition.offset() + transition.other_offset_delta - second_x).abs() < 0.01);

    // Further next presses are resolved from the pending target, so a third desk is not
    // repeatedly replaced by the same second desk while this transition is in flight.
    layout.focus_collection_next();
    layout.focus_collection_next();
    assert_eq!(shown(&layout, "output1"), second);
    assert_eq!(
        layout
            .collection_switch_pending
            .as_ref()
            .map(|(_, id, _)| *id),
        Some(third)
    );
    layout.focus_collection_next();
    assert_eq!(
        layout
            .collection_switch_pending
            .as_ref()
            .map(|(_, id, _)| *id),
        Some(first)
    );
    layout.clock.set_unadjusted(Duration::from_secs(5));
    layout.update_collection_switch_render_state();
    assert_eq!(shown(&layout, "output1"), first);
    assert_ne!(shown(&layout, "output1"), third);
}

#[test]
fn two_desk_next_and_previous_use_opposite_wrap_directions() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let first = shown(&layout, "output1");
    let second = layout.create_collection(Some("second".into()));
    layout.focus_collection(&WorkspaceReference::Id(first));
    let width = layout.monitor_for_output(&output).unwrap().view_size().w;

    layout.focus_collection_next();
    assert_eq!(shown(&layout, "output1"), second);
    assert!(layout.collection_switch.as_ref().unwrap().offset() > 0.);
    layout.clock.set_unadjusted(Duration::from_secs(5));
    layout.update_collection_switch_render_state();

    layout.focus_collection_previous();
    assert_eq!(shown(&layout, "output1"), first);
    assert!(layout.collection_switch.as_ref().unwrap().offset() < 0.);
    assert!((layout.collection_switch.as_ref().unwrap().offset().abs() - width).abs() < 0.01);
}

#[test]
fn collection_switch_is_instant_when_animations_are_off() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let first = shown(&layout, "output1");
    let second = layout.create_collection(Some("second".into()));
    layout.focus_collection(&WorkspaceReference::Id(first));
    Rc::make_mut(&mut layout.options).animations.off = true;
    layout.focus_collection_next();
    assert_eq!(shown(&layout, "output1"), second);
    assert!(layout.collection_switch.is_none());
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
    options.layout.collections.names = vec!["collection2".into(), "collection3".into()];
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    check_ops_on_layout(
        &mut layout,
        [
            Op::AddOutput(1),
            Op::AddWindow {
                params: TestWindowParams::new(1),
            },
            Op::CreateCollection(Some(9)),
            Op::CreateCollection(Some(3)),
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
    fn collection_operations_preserve_invariants(ops in prop::collection::vec(any::<Op>(), 0..100)) {
        let mut options = Options::default();
        options.layout.collections.names = vec!["collection2".into(), "collection3".into()];
        let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
        // Start with a visible output, a hidden populated collection, and a persistent empty
        // collection. Unplugging the first output detaches both collections while the second
        // output remains active, so random operations start in the mixed state that exposed MRU.
        check_ops_on_layout(
            &mut layout,
            [
                Op::AddOutput(1),
                Op::AddWindow { params: TestWindowParams::new(1) },
                Op::CreateCollection(Some(9)),
                Op::CreateCollection(Some(3)),
                Op::AddOutput(2),
                Op::FocusOutput(2),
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
            .collections()
            .into_iter()
            .filter(|collection| collection.output.is_none())
            .collect();
        assert!(detached.iter().any(|collection| {
            layout
                .collection_workspaces(collection.id)
                .any(|workspace| workspace.has_windows())
        }));
        assert!(detached.iter().any(|collection| {
            layout
                .collection_workspaces(collection.id)
                .any(|workspace| !workspace.has_windows())
        }));
        check_ops_on_layout(&mut layout, ops);
    }
}

#[test]
fn collection_rename_persists_empty_named_collection_and_rejects_duplicates() {
    let mut options = Options::default();
    options.layout.collections.enabled = true;
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    Op::AddOutput(1).apply(&mut layout);
    let created = layout.create_collection(Some("  research  ".into()));
    assert_eq!(
        layout
            .collections()
            .iter()
            .find(|c| c.id == created)
            .unwrap()
            .name
            .as_deref(),
        Some("research")
    );
    assert!(layout.set_collection_name(&WorkspaceReference::Id(created), Some("work".into())));
    assert!(!layout.set_collection_name(&WorkspaceReference::Index(1), Some("work".into())));
    assert!(layout.set_collection_name(&WorkspaceReference::Id(created), Some("  ".into())));
    assert!(layout.collections().iter().any(|c| c.id == created));
    layout.verify_invariants();
}

#[test]
fn renamed_config_collection_keeps_origin_and_runtime_name_without_duplicates() {
    let mut config = Config::default();
    config.layout.collections.names = vec!["work".into()];
    let mut layout = Layout::new(Clock::with_time(Duration::ZERO), &config);
    Op::AddOutput(1).apply(&mut layout);
    let configured = layout
        .collections()
        .into_iter()
        .find(|collection| collection.name.as_deref() == Some("work"))
        .unwrap()
        .id;

    assert!(layout.set_collection_name(
        &WorkspaceReference::Name("work".into()),
        Some("research".into())
    ));
    layout.update_config(&config);
    assert_eq!(
        layout
            .collections()
            .iter()
            .filter(|collection| collection.name.as_deref() == Some("research"))
            .count(),
        1
    );
    assert_eq!(layout.create_collection(Some("work".into())), configured);

    let another = layout.create_collection(Some("personal".into()));
    assert!(!layout.set_collection_name(&WorkspaceReference::Id(another), Some("work".into())));

    config.layout.collections.names.clear();
    layout.update_config(&config);
    let renamed = layout
        .collections
        .iter()
        .find(|collection| collection.id == configured)
        .unwrap();
    assert_eq!(renamed.name.as_deref(), Some("research"));
    assert!(renamed.persistent);
    assert_eq!(renamed.configured_name, None);
    layout.verify_invariants();
}

fn settle(layout: &mut Layout<TestWindow>, seconds: u64) {
    layout.clock.set_unadjusted(Duration::from_secs(seconds));
    layout.advance_animations();
    layout.update_collection_switch_render_state();
    layout.verify_invariants();
}

/// The previews on `output`, the shown stack included, left to right by stack.
fn columns_on(layout: &Layout<TestWindow>, output: &Output) -> Vec<(u64, f64, f64)> {
    let shown = layout.collection_for_output(output).unwrap();
    let native = layout.monitor_for_output(output).unwrap();
    let geo = native.workspaces_render_geo().next().unwrap();
    let mut columns = vec![(shown, geo.loc.x, geo.size.w)];
    for preview in layout.collection_previews(output) {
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
        stacks.push(layout.create_collection(Some(name.into())));
    }
    layout.focus_collection(&WorkspaceReference::Id(stacks[2]));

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
    layout.focus_collection_next();
    layout.advance_animations();
    layout.update_collection_switch_render_state();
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
    layout.focus_collection_next();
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
        layout.create_collection(Some(name.into()));
        add_window(&mut layout, window);
    }
    layout.toggle_overview();
    settle(&mut layout, 5);
    assert!(layout.collection_previews(&output).is_empty());
    assert!(!layout.collection_overview_has_side_columns(&output));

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
fn the_plain_overview_keeps_its_zoom_and_can_zoom_out_to_the_stacks() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    layout.create_collection(Some("b".into()));
    layout.create_collection(Some("c".into()));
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
    layout.create_collection(Some("d".into()));
    settle(&mut layout, 11);
    settle(&mut layout, 15);
    assert!(layout.overview_zoom() < three);

    layout.toggle_overview();
    settle(&mut layout, 20);
    layout.toggle_overview();
    settle(&mut layout, 25);
    assert!((layout.overview_zoom() - normal).abs() < 0.001);
}

#[test]
fn removing_a_stack_moves_its_windows_to_the_previous_one() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let first = shown(&layout, "output1");
    add_window(&mut layout, 1);
    let second = layout.create_collection(Some("second".into()));
    add_window(&mut layout, 2);
    add_window(&mut layout, 3);

    assert!(layout.remove_collection(None));
    layout.verify_invariants();
    assert_eq!(shown(&layout, "output1"), first);
    assert!(!layout.collections().iter().any(|c| c.id == second));
    let mut windows: Vec<_> = layout.windows().map(|(_, w)| *w.id()).collect();
    windows.sort_unstable();
    assert_eq!(windows, [1, 2, 3], "no window is lost");
    let holding = layout
        .collection_workspaces(first)
        .filter(|ws| ws.has_windows())
        .count();
    assert_eq!(holding, 2, "workspaces are kept apart");
    assert!(!layout.remove_collection(None), "the last stack stays");

    // A hidden one is deleted without changing what is shown.
    let third = layout.create_collection(Some("third".into()));
    add_window(&mut layout, 4);
    layout.focus_collection(&WorkspaceReference::Id(first));
    layout.create_collection(Some("fourth".into()));
    let current = shown(&layout, "output1");
    assert!(layout.remove_collection(Some(&WorkspaceReference::Id(third))));
    layout.verify_invariants();
    assert_eq!(shown(&layout, "output1"), current);
    assert_eq!(layout.windows().count(), 4);
}

#[test]
fn rotating_two_stacks_never_makes_the_one_left_jump() {
    let mut layout = enabled_layout();
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();
    let first = shown(&layout, "output1");
    layout.create_collection(Some("b".into()));
    layout.focus_collection(&WorkspaceReference::Id(first));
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
    layout.focus_collection_next();
    for millis in (5_000..7_000).step_by(16) {
        layout.clock.set_unadjusted(Duration::from_millis(millis));
        layout.advance_animations();
        layout.update_collection_switch_render_state();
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
        layout.create_collection(Some(format!("stack {idx}")));
    }
    layout.toggle_stacks_view();
    settle(&mut layout, 5);
    let order: Vec<_> = layout.collections.iter().map(|c| c.id).collect();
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
                layout.focus_collection_next();
            } else {
                layout.focus_collection_previous();
            }
            layout.set_stacks_rotation_held(false);
        }
        layout.advance_animations();
        layout.update_collection_switch_render_state();
        let now = drawn(&layout);
        // The stack opposite the shown one may appear when an even carousel starts to turn.
        if ms > 0 || count % 2 == 1 {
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
