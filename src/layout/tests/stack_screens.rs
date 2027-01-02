//! Stacks across several screens: rotating, trading, stepping, and plugging screens in and out.

use super::*;
use crate::layout::StackNameEdit;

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
        layout.set_stack_name(&WorkspaceReference::Id(stack), Some(format!("s{id}")));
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
        .stack_id
        .unwrap()
}

/// Names of the stacks on the screens, in the order of the screens.
fn shown(layout: &Layout<TestWindow>) -> Vec<String> {
    let mut stacks: Vec<_> = layout
        .stacks()
        .into_iter()
        .filter_map(|stack| Some((stack.output?, stack.name.unwrap_or_default())))
        .collect();
    stacks.sort();
    stacks.into_iter().map(|(_, name)| name).collect()
}

fn hidden_stack(layout: &mut Layout<TestWindow>, name: &str, window: usize) -> u64 {
    let back = layout.active_monitor_ref().unwrap().stack_id.unwrap();
    let id = layout.create_stack(Some(name.into()));
    add_window(layout, window);
    layout.focus_stack(&WorkspaceReference::Id(back));
    id
}

fn finish(layout: &mut Layout<TestWindow>) {
    Op::AdvanceAnimations { msec_delta: 5000 }.apply(layout);
    Op::Refresh { is_active: true }.apply(layout);
    layout.verify_invariants();
}

fn stack_of_window(layout: &Layout<TestWindow>, window: usize) -> Option<String> {
    layout
        .stacks()
        .into_iter()
        .find(|stack| {
            layout
                .stack_workspaces(stack.id)
                .any(|ws| ws.has_window(&window))
        })
        .and_then(|stack| stack.name)
}

#[test]
fn rotating_carries_names_and_windows_and_skips_hidden_stacks() {
    let mut layout = docked(3);
    hidden_stack(&mut layout, "s4", 4);
    for expected in [["s3", "s1", "s2"], ["s2", "s3", "s1"], ["s1", "s2", "s3"]] {
        layout.rotate_stacks(true);
        finish(&mut layout);
        assert_eq!(shown(&layout), expected);
        for id in 1..=4 {
            assert_eq!(stack_of_window(&layout, id), Some(format!("s{id}")));
        }
    }
    layout.rotate_stacks(false);
    assert_eq!(shown(&layout), ["s2", "s3", "s1"]);
}

#[test]
fn next_stack_steps_through_hidden_ones_and_leaves_other_screens_alone() {
    let mut layout = docked(3);
    hidden_stack(&mut layout, "s4", 4);
    hidden_stack(&mut layout, "s5", 5);
    for expected in ["s4", "s5", "s1"] {
        layout.focus_stack_next();
        finish(&mut layout);
        assert_eq!(shown(&layout), [expected, "s2", "s3"]);
    }
    layout.focus_stack_previous();
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s5", "s2", "s3"]);
}

#[test]
fn next_stack_without_hidden_ones_does_nothing() {
    let mut layout = docked(2);
    layout.focus_stack_next();
    layout.focus_stack_previous();
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s1", "s2"]);
    let output = layout.active_output().unwrap().clone();
    assert!(!layout.stack_switch_gesture_available(&output));
    assert!(!layout.stack_switch_gesture_begin(&output));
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
    layout.focus_stack_animated(&WorkspaceReference::Index(4), None);
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s4", "s2", "s3"]);
    // One on another screen trades places.
    layout.focus_stack_animated(&WorkspaceReference::Index(3), None);
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s3", "s2", "s4"]);
    layout.move_window_to_stack(&WorkspaceReference::Index(1));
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
    let number =
        |layout: &Layout<TestWindow>, id| layout.stacks().iter().find(|s| s.id == id).unwrap().idx;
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
    layout.rotate_stacks(true);
    layout.focus_stack(&WorkspaceReference::Name("s4".into()));
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s4", "s1", "s2"]);
    for id in [3, 2] {
        Op::RemoveOutput(id).apply(&mut layout);
        finish(&mut layout);
    }
    assert_eq!(shown(&layout), ["s4"]);
    // On the laptop alone, something else is used.
    layout.focus_stack(&WorkspaceReference::Name("s3".into()));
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
        layout.focus_stack(&WorkspaceReference::Name(here.into()));
        finish(layout);
    };
    arrange(&mut layout, "s2");
    assert_eq!(shown(&layout), ["s2", "s1"]);
    Op::RemoveOutput(2).apply(&mut layout);
    Op::AddOutput(3).apply(&mut layout);
    Op::FocusOutput(3).apply(&mut layout);
    assert_ne!(
        shown(&layout)[1],
        "s1",
        "the new screen has a stack of its own"
    );
    layout.focus_stack(&WorkspaceReference::Name("s2".into()));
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
    layout.focus_stack(&WorkspaceReference::Name("s2".into()));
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
    config.layout.stacks.restore_screens = false;
    let mut layout = docked(2);
    layout.update_config(&config);
    Op::RemoveOutput(2).apply(&mut layout);
    let third = layout.create_stack(Some("s3".into()));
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
    let (_, windows) = layout
        .delete_stack(Some(&WorkspaceReference::Name("s2".into())))
        .unwrap();
    assert_eq!(windows, [2]);
    layout.remove_window(&2, Transaction::new());
    layout.refresh(true);
    Op::AddOutput(2).apply(&mut layout);
    finish(&mut layout);
    assert_eq!(layout.stacks().len(), 2);
    assert!(stack_of_window(&layout, 3).is_some());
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
    use crate::layout::stack_persistence::PersistedStacks;
    let mut layout = docked(2);
    hidden_stack(&mut layout, "s3", 3);
    layout.focus_stack(&WorkspaceReference::Name("s3".into()));
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s3", "s2"]);

    let mut saved = PersistedStacks::empty();
    saved.stacks = layout.persisted_stack_snapshot();
    saved.arrangements = layout.persisted_arrangements();
    saved.fit_for_persistence();
    saved.validate().unwrap();
    let text = serde_json::to_string(&saved).unwrap();
    let mut saved: PersistedStacks = serde_json::from_str(&text).unwrap();

    let mut layout = self::layout();
    assert!(layout.restore_persisted_stacks(&mut saved));
    for id in [2, 1] {
        Op::AddOutput(id).apply(&mut layout);
    }
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s3", "s2"]);
}

/// One screen with `count` stacks with a window each, and the stacks view open.
fn stacks_view(count: usize) -> Layout<TestWindow> {
    let mut layout = docked(1);
    for id in 2..=count {
        hidden_stack(&mut layout, &format!("s{id}"), id);
    }
    layout.toggle_stacks_view();
    finish(&mut layout);
    layout
}

/// Where each stack is drawn.
fn centers(layout: &mut Layout<TestWindow>) -> Vec<(u64, f64)> {
    layout.update_render_elements(None);
    let output = layout.active_output().unwrap().clone();
    layout.stack_centers_for_test(&output)
}

fn swipe(layout: &mut Layout<TestWindow>, steps: &[f64], start_ms: u64) -> u64 {
    let output = layout.active_output().unwrap().clone();
    assert!(layout.stacks_turn_gesture_begin(&output));
    let mut time = start_ms;
    for step in steps {
        time += 8;
        layout.stacks_turn_gesture_update(*step, Duration::from_millis(time));
    }
    time
}

#[test]
fn fingers_turn_the_stacks_without_jumps() {
    for count in 2..=6 {
        for direction in [1., -1.] {
            let mut layout = stacks_view(count);
            let output = layout.active_output().unwrap().clone();
            assert!(layout.stacks_turn_gesture_begin(&output));
            let mut before = centers(&mut layout);
            let mut shown = std::collections::HashSet::new();
            for step in 0..(count as u64 * 60) {
                let time = Duration::from_millis(step * 8);
                layout.stacks_turn_gesture_update(direction * 5., time);
                let after = centers(&mut layout);
                shown.insert(shown_id(&layout, 1));
                // Every stack near the middle moves by the same small distance, with the fingers.
                for (id, x) in &after {
                    if (x - 640.).abs() > 320. {
                        continue;
                    }
                    let moved = before
                        .iter()
                        .filter(|(other, _)| other == id)
                        .map(|(_, old)| x - old)
                        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
                        .unwrap();
                    assert!(
                        moved * direction <= 0. && moved.abs() < 20.,
                        "{count} stacks, step {step}: {moved}"
                    );
                }
                before = after;
                layout.verify_invariants();
            }
            assert_eq!(shown.len(), count, "a long swipe passes every stack");
        }
    }
}

#[test]
fn letting_go_settles_on_the_nearest_stack() {
    // A small slow movement comes back.
    let mut layout = stacks_view(5);
    let end = swipe(&mut layout, &[5.; 10], 0);
    Op::AdvanceAnimations {
        msec_delta: end as i32 + 500,
    }
    .apply(&mut layout);
    assert!(layout.stacks_turn_gesture_end().is_some());
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s1"]);

    // Most of the way goes on to the next one, and the other way to the one before.
    for (delta, expected) in [(18., "s2"), (-18., "s5")] {
        let mut layout = stacks_view(5);
        let end = swipe(&mut layout, &[delta; 10], 0);
        Op::AdvanceAnimations {
            msec_delta: end as i32 + 500,
        }
        .apply(&mut layout);
        layout.stacks_turn_gesture_end();
        finish(&mut layout);
        assert_eq!(shown(&layout), [expected]);
        let output = layout.active_output().unwrap().clone();
        let active = shown_id(&layout, 1);
        let center = centers(&mut layout)
            .into_iter()
            .find(|(id, _)| *id == active)
            .unwrap()
            .1;
        assert!((center - output_size(&output).w / 2.).abs() <= 1.);
    }
}

#[test]
fn a_flick_glides_on_from_where_the_fingers_were() {
    let mut layout = stacks_view(6);
    let now = layout.clock.now_unadjusted().as_millis() as u64;
    swipe(&mut layout, &[10.; 6], now - 48);
    let before = centers(&mut layout);
    let held = shown_id(&layout, 1);
    layout.stacks_turn_gesture_end();
    let after = centers(&mut layout);
    for (id, x) in &before {
        if (x - 640.).abs() < 320. {
            let nearest = after
                .iter()
                .filter(|(other, _)| other == id)
                .map(|(_, new)| (new - x).abs())
                .reduce(f64::min)
                .unwrap();
            assert!(nearest < 2., "jumped by {nearest}");
        }
    }
    finish(&mut layout);
    assert_ne!(shown_id(&layout, 1), held);
}

#[test]
fn fingers_do_not_turn_a_single_stack_or_the_plain_overview() {
    let mut layout = stacks_view(1);
    let output = layout.active_output().unwrap().clone();
    assert!(!layout.stacks_turn_gesture_begin(&output));
    let mut layout = stacks_view(3);
    layout.toggle_stacks_view();
    finish(&mut layout);
    layout.toggle_overview();
    finish(&mut layout);
    let output = layout.active_output().unwrap().clone();
    assert!(!layout.stacks_turn_gesture_begin(&output));
    assert!(layout
        .stacks_turn_gesture_update(10., Duration::ZERO)
        .is_none());
    assert!(layout.stacks_turn_gesture_end().is_none());
}

fn type_name(layout: &mut Layout<TestWindow>, text: &str) {
    for c in text.chars() {
        layout.edit_stack_name(StackNameEdit::Insert(c));
    }
}

#[test]
fn typing_a_name_in_the_stacks_view() {
    let mut layout = stacks_view(2);
    let name = |layout: &Layout<TestWindow>| layout.stacks()[0].name.clone();
    layout.start_stack_rename(None);
    assert!(layout.is_renaming_stack());
    // The first key replaces the old name.
    type_name(&mut layout, "Blåbær ");
    layout.edit_stack_name(StackNameEdit::Backspace);
    layout.edit_stack_name(StackNameEdit::Backspace);
    assert!(layout.edit_stack_name(StackNameEdit::Commit));
    assert_eq!(name(&layout).as_deref(), Some("Blåbæ"));
    assert!(!layout.is_renaming_stack());

    // A name that another stack has gets a number.
    layout.start_stack_rename(None);
    type_name(&mut layout, "s2");
    assert!(layout.edit_stack_name(StackNameEdit::Commit));
    assert_eq!(layout.stacks()[1].name.as_deref(), Some("s2"));
    assert_eq!(name(&layout).as_deref(), Some("s2 2"));

    // Nothing typed removes the name; closing the view forgets what was being typed.
    layout.start_stack_rename(None);
    layout.edit_stack_name(StackNameEdit::Backspace);
    assert!(layout.edit_stack_name(StackNameEdit::Commit));
    assert_eq!(name(&layout), None);
    layout.start_stack_rename(None);
    layout.toggle_stacks_view();
    assert!(!layout.is_renaming_stack());
}

#[test]
fn moving_the_caret_while_typing_a_name() {
    use StackNameEdit::*;
    let mut layout = stacks_view(2);
    layout.start_stack_rename(None);
    type_name(&mut layout, "Wrøk");
    for edit in [Left, Backspace, Left, Insert('o'), Commit] {
        layout.edit_stack_name(edit);
    }
    assert_eq!(layout.stacks()[0].name.as_deref(), Some("Work"));

    // The arrows leave the selected name without replacing it, and stop at its ends.
    layout.start_stack_rename(None);
    for edit in [
        Left,
        Left,
        Insert('>'),
        End,
        Right,
        Delete,
        Insert('!'),
        Home,
        Delete,
    ] {
        layout.edit_stack_name(edit);
    }
    assert!(layout.edit_stack_name(Commit));
    assert_eq!(layout.stacks()[0].name.as_deref(), Some("Work!"));

    // Delete removes a selected name as Backspace does.
    layout.start_stack_rename(None);
    layout.edit_stack_name(Delete);
    type_name(&mut layout, "New");
    assert!(layout.edit_stack_name(Commit));
    assert_eq!(layout.stacks()[0].name.as_deref(), Some("New"));
}

#[test]
fn dropping_a_stack_trades_places() {
    let mut layout = docked(2);
    let three = hidden_stack(&mut layout, "s3", 3);
    layout.toggle_stacks_view();
    finish(&mut layout);
    let output = |layout: &Layout<TestWindow>, name: &str| {
        layout.outputs().find(|o| o.name() == name).unwrap().clone()
    };
    let (first, second) = (output(&layout, "output1"), output(&layout, "output2"));
    let middle = |o: &Output| Point::from((output_size(o).w / 2., output_size(o).h / 2.));
    let one = shown_id(&layout, 1);

    // Onto the stack of another screen.
    layout.stack_drag_to(one, second.clone(), middle(&second));
    assert!(layout.stack_drop());
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s2", "s1"]);
    // A hidden one into the middle of a screen.
    layout.stack_drag_to(three, first.clone(), middle(&first));
    assert!(layout.stack_drop());
    finish(&mut layout);
    assert_eq!(shown(&layout), ["s3", "s1"]);
    // Back where it came from, and nothing after giving up.
    layout.stack_drag_to(three, first.clone(), middle(&first));
    assert!(!layout.stack_drop());
    layout.stack_drag_to(three, second.clone(), middle(&second));
    layout.stack_drag_cancel();
    assert!(!layout.stack_drop());
    assert_eq!(shown(&layout), ["s3", "s1"]);
}
