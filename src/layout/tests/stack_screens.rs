//! Stacks across several screens: rotating, trading, stepping, and plugging screens in and out.

use super::*;

fn layout() -> Layout<TestWindow> {
    Layout::with_options(Clock::with_time(Duration::ZERO), Options::default())
}

fn add_window(layout: &mut Layout<TestWindow>, id: usize) {
    Op::AddWindow {
        params: TestWindowParams::new(id),
    }
    .apply(layout);
}

/// `screens` screens that each show their own named stack with one window.
fn docked(screens: usize) -> Layout<TestWindow> {
    let mut layout = layout();
    for id in 1..=screens {
        Op::AddOutput(id).apply(&mut layout);
        Op::FocusOutput(id).apply(&mut layout);
        add_window(&mut layout, id);
        let stack = shown_id(&layout, id);
        layout.set_collection_name(&WorkspaceReference::Id(stack), Some(format!("s{id}")));
    }
    Op::FocusOutput(1).apply(&mut layout);
    Op::CompleteAnimations.apply(&mut layout);
    layout
}

fn shown_id(layout: &Layout<TestWindow>, screen: usize) -> u64 {
    layout
        .monitors()
        .find(|m| m.output_name() == &format!("output{screen}"))
        .unwrap()
        .collection_id
        .unwrap()
}

/// Names of the stacks on the screens, in the order of the screens.
fn shown(layout: &Layout<TestWindow>) -> Vec<String> {
    let mut stacks: Vec<_> = layout
        .collections()
        .into_iter()
        .filter_map(|stack| Some((stack.output?, stack.name.unwrap_or_default())))
        .collect();
    stacks.sort();
    stacks.into_iter().map(|(_, name)| name).collect()
}

fn hidden_stack(layout: &mut Layout<TestWindow>, name: &str, window: usize) -> u64 {
    let back = layout.active_monitor_ref().unwrap().collection_id.unwrap();
    let id = layout.create_collection(Some(name.into()));
    add_window(layout, window);
    layout.focus_collection(&WorkspaceReference::Id(back));
    id
}

fn finish(layout: &mut Layout<TestWindow>) {
    Op::AdvanceAnimations { msec_delta: 5000 }.apply(layout);
    Op::Refresh { is_active: true }.apply(layout);
    layout.verify_invariants();
}

fn stack_of_window(layout: &Layout<TestWindow>, window: usize) -> Option<String> {
    layout
        .collections()
        .into_iter()
        .find(|stack| {
            layout
                .collection_workspaces(stack.id)
                .any(|ws| ws.has_window(&window))
        })
        .and_then(|stack| stack.name)
}

#[test]
fn rotating_carries_names_and_windows_and_skips_hidden_stacks() {
    let mut layout = docked(3);
    hidden_stack(&mut layout, "s4", 4);
    for expected in [["s3", "s1", "s2"], ["s2", "s3", "s1"], ["s1", "s2", "s3"]] {
        layout.rotate_workspace_sets(true);
        finish(&mut layout);
        assert_eq!(shown(&layout), expected);
        for id in 1..=4 {
            assert_eq!(stack_of_window(&layout, id), Some(format!("s{id}")));
        }
    }
    layout.rotate_workspace_sets(false);
    assert_eq!(shown(&layout), ["s2", "s3", "s1"]);
}

#[test]
fn next_stack_steps_through_hidden_ones_and_leaves_other_screens_alone() {
    let mut layout = docked(3);
    hidden_stack(&mut layout, "s4", 4);
    hidden_stack(&mut layout, "s5", 5);
    for expected in ["s4", "s5", "s1"] {
        layout.focus_collection_next();
        finish(&mut layout);
        assert_eq!(shown(&layout), [expected, "s2", "s3"]);
    }
    layout.focus_collection_previous();
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s5", "s2", "s3"]);
}

#[test]
fn next_stack_without_hidden_ones_does_nothing() {
    let mut layout = docked(2);
    layout.focus_collection_next();
    layout.focus_collection_previous();
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s1", "s2"]);
    let output = layout.active_output().unwrap().clone();
    assert!(!layout.collection_switch_gesture_available(&output));
    assert!(!layout.collection_switch_gesture_begin(&output));
}

#[test]
fn trading_with_the_screen_beside_and_back() {
    let mut layout = docked(3);
    layout.swap_stack_with_monitor(true);
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s2", "s1", "s3"]);
    assert_eq!(layout.active_output().unwrap().name(), "output1");
    layout.swap_stack_with_monitor(true);
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s1", "s2", "s3"]);
}

#[test]
fn a_number_brings_that_stack_here() {
    let mut layout = docked(3);
    hidden_stack(&mut layout, "s4", 4);
    layout.focus_collection_animated(&WorkspaceReference::Index(4), None);
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s4", "s2", "s3"]);
    // One on another screen trades places.
    layout.focus_collection_animated(&WorkspaceReference::Index(3), None);
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s3", "s2", "s4"]);
    layout.move_window_to_collection(&WorkspaceReference::Index(1));
    finish(&mut layout);
    assert_eq!(stack_of_window(&layout, 3).as_deref(), Some("s1"));
}

#[test]
fn trading_any_two_stacks() {
    let mut layout = docked(3);
    let four = hidden_stack(&mut layout, "s4", 4);
    let five = hidden_stack(&mut layout, "s5", 5);
    let (two, three) = (shown_id(&layout, 2), shown_id(&layout, 3));
    assert!(layout.trade_stacks(two, three));
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s1", "s3", "s2"]);
    // Either way round, the hidden one takes the place of the shown one.
    assert!(layout.trade_stacks(two, four));
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s1", "s3", "s4"]);
    assert!(layout.trade_stacks(two, four));
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s1", "s3", "s2"]);
    // Two hidden ones trade numbers.
    let number = |layout: &Layout<TestWindow>, id| {
        layout
            .collections()
            .iter()
            .find(|s| s.id == id)
            .unwrap()
            .idx
    };
    assert_eq!((number(&layout, four), number(&layout, five)), (4, 5));
    assert!(layout.trade_stacks(four, five));
    finish(&mut layout);
    assert_eq!((number(&layout, four), number(&layout, five)), (5, 4));
    assert!(!layout.trade_stacks(four, four));
    assert!(!layout.trade_stacks(four, 99999));
}

#[test]
fn the_same_screens_bring_back_the_last_arrangement() {
    let mut layout = docked(3);
    hidden_stack(&mut layout, "s4", 4);
    layout.rotate_workspace_sets(true);
    layout.focus_collection(&WorkspaceReference::Name("s4".into()));
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s4", "s1", "s2"]);
    for id in [3, 2] {
        Op::RemoveOutput(id).apply(&mut layout);
        finish(&mut layout);
    }
    assert_eq!(shown(&layout), ["s4"]);
    // On the laptop alone, something else is used.
    layout.focus_collection(&WorkspaceReference::Name("s3".into()));
    finish(&mut layout);
    for id in [2, 3] {
        Op::AddOutput(id).apply(&mut layout);
        finish(&mut layout);
    }
    assert_eq!(shown(&layout), ["s4", "s1", "s2"]);
    for id in 1..=4 {
        assert!(layout.has_window(&id));
    }
}

#[test]
fn home_and_work_keep_their_own_arrangement() {
    let mut layout = docked(2);
    let arrange = |layout: &mut Layout<TestWindow>, here: &str| {
        Op::FocusOutput(1).apply(layout);
        layout.focus_collection(&WorkspaceReference::Name(here.into()));
        finish(layout);
    };
    arrange(&mut layout, "s2");
    assert_eq!(shown(&layout), ["s2", "s1"]);
    Op::RemoveOutput(2).apply(&mut layout);
    Op::AddOutput(3).apply(&mut layout);
    arrange(&mut layout, "s1");
    assert_eq!(shown(&layout), ["s1", "s2"]);
    Op::RemoveOutput(3).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s2", "s1"]);
    Op::RemoveOutput(2).apply(&mut layout);
    Op::AddOutput(3).apply(&mut layout);
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s1", "s2"]);
}

#[test]
fn keys_keep_going_to_the_stack_in_use_when_it_moves_back_to_its_screen() {
    let mut layout = docked(2);
    Op::RemoveOutput(2).apply(&mut layout);
    layout.focus_collection(&WorkspaceReference::Name("s2".into()));
    finish(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s1", "s2"]);
    assert_eq!(layout.active_output().unwrap().name(), "output2");

    assert!(layout.can_undo_screen_restore());
    assert!(layout.undo_screen_restore());
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s2", "s1"]);
    assert_eq!(layout.active_output().unwrap().name(), "output1");
    assert!(!layout.undo_screen_restore());
}

#[test]
fn nothing_to_undo_when_nothing_moved() {
    let mut layout = docked(2);
    Op::RemoveOutput(2).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    assert!(!layout.can_undo_screen_restore());
}

#[test]
fn stacks_do_not_move_back_when_turned_off() {
    let mut config = Config::default();
    config.layout.collections.restore_screens = false;
    let mut layout = docked(2);
    layout.update_config(&config);
    Op::RemoveOutput(2).apply(&mut layout);
    let third = layout.create_collection(Some("s3".into()));
    add_window(&mut layout, 3);
    Op::AddOutput(2).apply(&mut layout);
    finish(&mut layout);
    assert_eq!(shown_id(&layout, 1), third);
    assert!(!layout.can_undo_screen_restore());
}

#[test]
fn unplugging_never_leaves_an_empty_stack_in_front_of_hidden_windows() {
    // The laptop's own stack is empty, the work is on the monitor.
    let mut layout = layout();
    Op::AddOutput(1).apply(&mut layout);
    Op::AddOutput(2).apply(&mut layout);
    Op::FocusOutput(2).apply(&mut layout);
    add_window(&mut layout, 1);
    let work = shown_id(&layout, 2);
    let empty = shown_id(&layout, 1);
    Op::RemoveOutput(2).apply(&mut layout);
    finish(&mut layout);
    assert_eq!(shown_id(&layout, 1), work);
    Op::AddOutput(2).apply(&mut layout);
    finish(&mut layout);
    assert_eq!(shown_id(&layout, 2), work);
    assert_eq!(shown_id(&layout, 1), empty);
}

#[test]
fn a_deleted_stack_is_left_out_when_the_screens_return() {
    let mut layout = docked(2);
    hidden_stack(&mut layout, "s3", 3);
    Op::RemoveOutput(2).apply(&mut layout);
    assert!(layout.remove_collection(Some(&WorkspaceReference::Name("s2".into()))));
    Op::AddOutput(2).apply(&mut layout);
    finish(&mut layout);
    assert!(layout.has_window(&2));
    assert_eq!(layout.collections().len(), 2);
}

#[test]
fn only_the_latest_sets_of_screens_are_remembered() {
    let mut layout = docked(1);
    for id in 2..60 {
        Op::AddOutput(id).apply(&mut layout);
        Op::RemoveOutput(id).apply(&mut layout);
    }
    assert!(layout.arrangements.len() <= super::super::stack_screens::MAX_ARRANGEMENTS);
}

#[test]
fn arrangements_survive_a_restart() {
    use crate::layout::collection_persistence::PersistedCollections;
    let mut layout = docked(2);
    hidden_stack(&mut layout, "s3", 3);
    layout.focus_collection(&WorkspaceReference::Name("s3".into()));
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s3", "s2"]);

    let mut saved = PersistedCollections::empty();
    saved.collections = layout.persisted_collection_snapshot();
    saved.arrangements = layout.persisted_arrangements();
    saved.fit_for_persistence();
    saved.validate().unwrap();
    let text = serde_json::to_string(&saved).unwrap();
    let mut saved: PersistedCollections = serde_json::from_str(&text).unwrap();

    let mut layout = self::layout();
    assert!(layout.restore_persisted_collections(&mut saved));
    for id in [2, 1] {
        Op::AddOutput(id).apply(&mut layout);
    }
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s3", "s2"]);
}
