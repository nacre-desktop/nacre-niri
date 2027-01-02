use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::*;

/// Dispatches the fixture until `done` holds; false if the deadline passed first.
///
/// calloop timers fire from the loop's own timeout, not from an fd, so the server loop is
/// dispatched explicitly each round: the fixture only wakes it for readable fds.
fn wait_until(
    f: &mut Fixture,
    timeout: Duration,
    mut done: impl FnMut(&mut Fixture) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    while !done(f) {
        if Instant::now() >= deadline {
            return false;
        }
        f.event_loop
            .dispatch(Duration::from_millis(20), &mut f.state)
            .unwrap();
        f.state.server.dispatch();
    }
    true
}

/// Maps a window, serves its first frame callback, and requests another one that no redraw sends:
/// without rendering, the test window has no primary output, like a hidden window.
fn window_waiting_for_callback(f: &mut Fixture) -> std::sync::Arc<super::client::SyncData> {
    f.add_output(1, (1920, 1080));
    assert!(
        f.niri().fallback_frame_timer.is_none(),
        "fallback timer armed before any commit"
    );

    let id = f.add_client();
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    assert!(
        f.niri().fallback_frame_timer.is_some(),
        "commit did not arm the fallback timer"
    );

    let window = f.client(id).window(&surface);
    let first = window.frame();
    window.commit();
    f.double_roundtrip(id);
    assert!(
        first.done.load(Ordering::Relaxed),
        "redraw skipped the first callback"
    );

    let window = f.client(id).window(&surface);
    let second = window.frame();
    window.commit();
    f.double_roundtrip(id);
    assert!(
        !second.done.load(Ordering::Relaxed),
        "hidden callback was sent by the redraw"
    );
    second
}

fn offscreen_fps_config() -> niri_config::Config {
    niri_config::Config::parse_mem("window-rule { offscreen-fps 5; }").unwrap()
}

#[test]
fn hidden_window_gets_no_callbacks_and_fallback_timer_stops() {
    let mut f = Fixture::new();
    let callback = window_waiting_for_callback(&mut f);

    assert!(
        wait_until(&mut f, Duration::from_secs(3), |f| f
            .niri()
            .fallback_frame_timer
            .is_none()),
        "fallback timer kept running with no commits"
    );
    f.event_loop
        .dispatch(Duration::from_millis(1100), &mut f.state)
        .unwrap();
    f.state.server.dispatch();
    assert!(
        f.niri().fallback_frame_timer.is_none(),
        "fallback timer re-armed without a commit"
    );
    assert!(!callback.done.load(Ordering::Relaxed));

    // A new rule must reach the window even though it does not commit while it waits.
    f.niri_state().niri.config.borrow_mut().window_rules = offscreen_fps_config().window_rules;
    f.niri().recompute_window_rules();
    assert!(
        wait_until(&mut f, Duration::from_secs(3), |_| callback
            .done
            .load(Ordering::Relaxed)),
        "fallback timer never delivered the callback after the rule appeared"
    );
}

#[test]
fn fallback_timer_serves_offscreen_fps_while_the_rule_exists() {
    let mut f = Fixture::with_config(offscreen_fps_config());
    let callback = window_waiting_for_callback(&mut f);
    assert!(
        wait_until(&mut f, Duration::from_secs(3), |_| callback
            .done
            .load(Ordering::Relaxed)),
        "fallback timer never delivered the callback"
    );
    wait_until(&mut f, Duration::from_millis(1500), |_| false);
    assert!(
        f.niri().fallback_frame_timer.is_some(),
        "fallback timer stopped although a window has an offscreen-fps rule"
    );

    f.niri().config.borrow_mut().window_rules.clear();
    f.niri().recompute_window_rules();
    assert!(
        wait_until(&mut f, Duration::from_secs(4), |f| f
            .niri()
            .fallback_frame_timer
            .is_none()),
        "fallback timer kept running without the rule"
    );
}
