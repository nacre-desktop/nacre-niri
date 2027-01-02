use super::super::stack_persistence::{
    PersistedStack, PersistedStacks, PersistedWindowRoute, PersistedWorkspace,
    PersistedWorkspaceRef,
};
use super::*;

#[test]
fn restored_unnamed_slots_survive_output_cleanup_and_keep_window_routes() {
    let mut state = PersistedStacks::empty();
    state.stacks.push(PersistedStack {
        name: "work".into(),
        configured_origin: None,
        original_output: Some("output1".into()),
        workspaces: vec![
            PersistedWorkspace {
                name: None,
                retain_empty: true,
            },
            PersistedWorkspace {
                name: None,
                retain_empty: true,
            },
            PersistedWorkspace {
                name: None,
                retain_empty: true,
            },
        ],
        active_workspace: 2,
    });
    state.window_routes = vec![
        PersistedWindowRoute {
            app_id: Some("org.example.First".into()),
            title: Some("First".into()),
            stack: "work".into(),
            workspace: PersistedWorkspaceRef::Ordinal(0),
        },
        PersistedWindowRoute {
            app_id: Some("org.example.Last".into()),
            title: Some("Last".into()),
            stack: "work".into(),
            workspace: PersistedWorkspaceRef::Ordinal(2),
        },
    ];
    for empty_above_first in [false, true] {
        let mut options = Options::default();
        options.layout.stacks.enabled = true;
        options.layout.empty_workspace_above_first = empty_above_first;
        let mut state = state.clone();
        for _ in 0..3 {
            let mut layout =
                Layout::with_options(Clock::with_time(Duration::ZERO), options.clone());
            assert!(layout.restore_persisted_stacks(&mut state));

            add_output(&mut layout);
            layout.verify_invariants();

            let snapshot = layout.persisted_stack_snapshot();
            assert_eq!(snapshot.len(), 1);
            assert_eq!(snapshot[0].workspaces.len(), 3);
            assert_eq!(snapshot[0].active_workspace, 2);

            let first_route = state
                .route_for_window(Some("org.example.First"), Some("First"))
                .unwrap();
            let first_workspace = layout
                .persisted_workspace_id(&state, &first_route.stack, &first_route.workspace)
                .unwrap();
            let last_route = state
                .route_for_window(Some("org.example.Last"), Some("Last"))
                .unwrap();
            let last_workspace = layout
                .persisted_workspace_id(&state, &last_route.stack, &last_route.workspace)
                .unwrap();

            let _ = layout.add_window(
                TestWindow::new(TestWindowParams::new(1)),
                AddWindowTarget::Workspace(first_workspace),
                None,
                None,
                false,
                false,
                ActivateWindow::No,
            );
            let _ = layout.add_window(
                TestWindow::new(TestWindowParams::new(3)),
                AddWindowTarget::Workspace(last_workspace),
                None,
                None,
                false,
                false,
                ActivateWindow::No,
            );
            let mut assignments = std::collections::HashMap::new();
            layout.with_windows(|window, _, workspace_id, _| {
                assignments.insert(*window.id(), workspace_id);
            });
            assert_eq!(assignments.get(&1), Some(&Some(first_workspace)));
            assert_eq!(assignments.get(&3), Some(&Some(last_workspace)));

            state.stacks = snapshot;
            layout.refresh_persisted_workspace_ids(&mut state);
            assert_eq!(
                layout.persisted_workspace_id(&state, "work", &PersistedWorkspaceRef::Ordinal(2)),
                Some(last_workspace)
            );
            layout.verify_invariants();
        }
    }
}

#[test]
fn empty_named_stack_keeps_one_workspace_without_growing_placeholders() {
    let mut base_state = PersistedStacks::empty();
    base_state.stacks.push(PersistedStack {
        name: "work".into(),
        configured_origin: None,
        original_output: None,
        workspaces: vec![PersistedWorkspace {
            name: None,
            retain_empty: false,
        }],
        active_workspace: 0,
    });

    for empty_above_first in [false, true] {
        let mut options = Options::default();
        options.layout.stacks.enabled = true;
        options.layout.empty_workspace_above_first = empty_above_first;
        let mut state = base_state.clone();
        for _ in 0..3 {
            let mut layout =
                Layout::with_options(Clock::with_time(Duration::ZERO), options.clone());
            assert!(layout.restore_persisted_stacks(&mut state));
            add_output(&mut layout);
            let stack_id = layout.stacks[0].id;
            assert_eq!(layout.stack_workspaces(stack_id).count(), 1);
            let snapshot = layout.persisted_stack_snapshot();
            assert_eq!(snapshot[0].workspaces.len(), 1);
            assert_eq!(snapshot[0].active_workspace, 0);
            state.stacks = snapshot;
            layout.refresh_persisted_workspace_ids(&mut state);
        }
    }
}

#[test]
fn malformed_duplicate_workspace_state_is_rejected_without_mutating_layout() {
    let mut options = Options::default();
    options.layout.stacks.enabled = true;
    let mut layout = Layout::<TestWindow>::with_options(Clock::with_time(Duration::ZERO), options);
    layout.create_stack(Some("kept".into()));
    let before = layout.persisted_stack_snapshot();

    let mut malformed = PersistedStacks::empty();
    malformed.stacks = vec![
        PersistedStack {
            name: "one".into(),
            configured_origin: None,
            original_output: None,
            workspaces: vec![PersistedWorkspace {
                name: Some("same".into()),
                retain_empty: false,
            }],
            active_workspace: 0,
        },
        PersistedStack {
            name: "two".into(),
            configured_origin: None,
            original_output: None,
            workspaces: vec![PersistedWorkspace {
                name: Some("SAME".into()),
                retain_empty: false,
            }],
            active_workspace: 0,
        },
    ];
    assert!(!layout.restore_persisted_stacks(&mut malformed));
    assert_eq!(layout.persisted_stack_snapshot(), before);
}

#[test]
fn restored_config_workspace_is_removed_from_pending_output_placement() {
    let mut config = Config::default();
    config.layout.stacks.enabled = true;
    config.layout.stacks.names = vec!["primary".into(), "hidden".into()];
    config.workspaces.push(niri_config::Workspace {
        name: niri_config::workspace::WorkspaceName("CODE".into()),
        open_on_output: Some("output1".into()),
        layout: None,
    });
    let mut layout = Layout::new(Clock::with_time(Duration::ZERO), &config);

    let mut state = PersistedStacks::empty();
    state.stacks.push(PersistedStack {
        name: "hidden".into(),
        configured_origin: Some("hidden".into()),
        original_output: None,
        workspaces: vec![PersistedWorkspace {
            name: Some("code".into()),
            retain_empty: true,
        }],
        active_workspace: 0,
    });
    assert!(layout.restore_persisted_stacks(&mut state));
    let hidden_id = layout
        .stacks()
        .iter()
        .find(|stack| stack.name.as_deref() == Some("hidden"))
        .unwrap()
        .id;
    let code_id = layout
        .stack_workspaces(hidden_id)
        .find(|workspace| workspace.name().is_some_and(|name| name == "CODE"))
        .unwrap()
        .id();
    assert!(!layout.stack_pending_workspaces.contains(&code_id));

    add_output(&mut layout);
    assert!(layout
        .stack_workspaces(hidden_id)
        .any(|workspace| workspace.id() == code_id));
    layout.verify_invariants();
}

#[test]
fn first_session_closed_window_route_keeps_its_unnamed_slot_for_restart() {
    let mut options = Options::default();
    options.layout.stacks.enabled = true;
    let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options.clone());
    layout.create_stack(Some("work".into()));
    add_output(&mut layout);
    let _ = layout.add_window(
        TestWindow::new(TestWindowParams::new(7)),
        AddWindowTarget::Auto,
        None,
        None,
        false,
        false,
        ActivateWindow::No,
    );
    let first_workspace = layout.active_workspace().unwrap().id();
    let (stack, workspace) = layout
        .persisted_workspace_location(first_workspace)
        .expect("window is in persistent named stack");

    let mut state = PersistedStacks::empty();
    state.stacks = layout.persisted_stack_snapshot();
    state.window_routes.push(PersistedWindowRoute {
        app_id: Some("org.example.Closed".into()),
        title: Some("Closed".into()),
        stack,
        workspace,
    });
    layout.refresh_persisted_workspace_ids(&mut state);
    state.retain_routed_empty_workspaces();
    layout.retain_persisted_workspace_slots(&state);

    layout.remove_window(&7, Transaction::new());
    state.stacks = layout.persisted_stack_snapshot();
    layout.refresh_persisted_workspace_ids(&mut state);
    assert_eq!(state.window_routes.len(), 1);
    assert_eq!(state.stacks[0].workspaces.len(), 1);
    assert!(state.stacks[0].workspaces[0].retain_empty);

    let mut restored = Layout::with_options(Clock::with_time(Duration::ZERO), options);
    assert!(restored.restore_persisted_stacks(&mut state));
    add_output(&mut restored);
    let route = state
        .route_for_window(Some("org.example.Closed"), Some("Closed"))
        .unwrap();
    let target = restored
        .persisted_workspace_id(&state, &route.stack, &route.workspace)
        .expect("closed app target survives initial restart");
    assert!(restored
        .stack_workspaces(
            restored
                .stacks()
                .iter()
                .find(|stack| stack.name.as_deref() == Some("work"))
                .unwrap()
                .id,
        )
        .any(|workspace| workspace.id() == target));
    restored.verify_invariants();
}

#[test]
fn a_restored_side_stack_does_not_take_the_place_of_the_unnamed_main_stack() {
    let saved = |name: &str, original_output: Option<&str>| PersistedStack {
        name: name.into(),
        configured_origin: None,
        original_output: original_output.map(Into::into),
        workspaces: vec![PersistedWorkspace {
            name: None,
            retain_empty: true,
        }],
        active_workspace: 0,
    };
    let mut options = Options::default();
    options.layout.stacks.enabled = true;
    let login = |stacks: Vec<PersistedStack>| {
        let mut state = PersistedStacks::empty();
        state.stacks = stacks;
        let mut layout = Layout::with_options(Clock::with_time(Duration::ZERO), options.clone());
        assert!(layout.restore_persisted_stacks(&mut state));
        add_output(&mut layout);
        layout.verify_invariants();
        layout
    };

    // Only the named stacks were saved: the main one is new, and first.
    let layout = login(vec![saved("a", None), saved("b", None)]);
    let stacks = layout.stacks();
    let names: Vec<_> = stacks.iter().map(|c| c.name.as_deref()).collect();
    assert_eq!(names, [None, Some("a"), Some("b")]);
    assert_eq!(stacks[0].output.as_deref(), Some("output1"));

    // A named main stack is saved with its output and comes back there.
    let layout = login(vec![saved("a", None), saved("main", Some("output1"))]);
    let stacks = layout.stacks();
    assert_eq!(stacks.len(), 2);
    assert_eq!(stacks[1].output.as_deref(), Some("output1"));
}

fn add_output(layout: &mut Layout<TestWindow>) {
    let output = Output::new(
        "output1".into(),
        PhysicalProperties {
            size: Size::from((1280, 720)),
            subpixel: Subpixel::Unknown,
            make: String::new(),
            model: String::new(),
            serial_number: String::new(),
        },
    );
    output.change_current_state(
        Some(Mode {
            size: Size::from((1280, 720)),
            refresh: 60000,
        }),
        None,
        None,
        None,
    );
    output.user_data().insert_if_missing(|| OutputName {
        connector: "output1".into(),
        make: None,
        model: None,
        serial: None,
    });
    layout.add_output(output, None);
}

#[test]
fn stacks_given_the_same_name_are_told_apart_and_restored() {
    let mut layout: Layout<TestWindow> =
        Layout::with_options(Clock::with_time(Duration::ZERO), Options::default());
    Op::AddOutput(1).apply(&mut layout);
    let mut windows = Vec::new();
    for window in 1..=3 {
        let id = layout.create_stack(None);
        for _ in 0..window {
            windows.push(());
            Op::AddWindow {
                params: TestWindowParams::new(windows.len()),
            }
            .apply(&mut layout);
            layout.switch_workspace_down();
        }
        assert!(layout.set_stack_name(&WorkspaceReference::Id(id), Some("Work".into())));
    }
    let saved = layout.persisted_stack_snapshot();
    let counts = |stacks: &[PersistedStack]| -> Vec<_> {
        stacks.iter().map(|stack| stack.workspaces.len()).collect()
    };
    let names: std::collections::HashSet<_> = saved.iter().map(|stack| &stack.name).collect();
    assert_eq!(names.len(), 3);

    let mut state = PersistedStacks::empty();
    state.stacks = saved.clone();
    let mut next: Layout<TestWindow> =
        Layout::with_options(Clock::with_time(Duration::ZERO), Options::default());
    assert!(next.restore_persisted_stacks(&mut state));
    let shown: Vec<_> = next.stacks().into_iter().filter_map(|s| s.name).collect();
    assert_eq!(shown, ["Work", "Work 2", "Work 3"]);
    assert_eq!(counts(&next.persisted_stack_snapshot()), counts(&saved));
    // A window route keeps to its own stack.
    for stack in &saved {
        let first = PersistedWorkspaceRef::Ordinal(0);
        let workspace = next.persisted_workspace_id(&state, &stack.name, &first);
        let location = next
            .persisted_workspace_location(workspace.unwrap())
            .unwrap();
        assert_eq!(location.0, stack.name);
    }
    next.verify_invariants();
}

#[test]
fn stacks_restored_before_any_output_have_the_size_of_the_screen() {
    let saved = |name: &str| PersistedStack {
        name: name.into(),
        configured_origin: None,
        original_output: None,
        active_workspace: 0,
        workspaces: vec![PersistedWorkspace {
            name: None,
            retain_empty: true,
        }],
    };
    let mut state = PersistedStacks::empty();
    state.stacks = vec![saved("Work"), saved("Music")];
    let mut layout: Layout<TestWindow> =
        Layout::with_options(Clock::with_time(Duration::ZERO), Options::default());
    assert!(layout.restore_persisted_stacks(&mut state));
    Op::AddOutput(1).apply(&mut layout);
    let output = layout.outputs().next().unwrap().clone();

    let check = |layout: &mut Layout<TestWindow>, width: u16, height: u16| {
        output.change_current_state(
            Some(Mode {
                size: Size::from((i32::from(width), i32::from(height))),
                refresh: 60_000,
            }),
            None,
            None,
            None,
        );
        layout.update_output_size(&output);
        let size = Size::from((f64::from(width), f64::from(height)));
        for stack in layout.stacks() {
            for workspace in layout.stack_workspaces(stack.id) {
                assert_eq!(workspace.view_size(), size, "{:?}", stack.name);
            }
        }
    };
    check(&mut layout, 1920, 1200);
    layout.toggle_stacks_view();
    layout
        .clock
        .set_unadjusted(layout.clock.now_unadjusted() + Duration::from_secs(10));
    layout.advance_animations();
    let previews = layout.stack_previews(&output);
    assert!(previews.len() >= 2);
    let first = previews[0].geometry.size;
    assert!(previews.iter().all(|p| p.geometry.size == first));
    let shown = layout
        .monitor_for_output(&output)
        .unwrap()
        .workspaces_render_geo()
        .next()
        .unwrap()
        .size;
    assert!((shown.w - first.w).abs() < 1. && (shown.h - first.h).abs() < 1.);
    // A new resolution reaches the hidden stacks, too.
    check(&mut layout, 2560, 1440);
    layout.verify_invariants();
}
