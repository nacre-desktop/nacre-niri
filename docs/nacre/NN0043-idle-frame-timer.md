# NN0043 — no idle wakeup from the fallback frame-callback timer

Upstream niri runs a timer at least once a second, forever. Hidden windows with
an `offscreen-fps` rule get their frame callbacks from it; other hidden windows
get none since niri 26.12. The timer also cleans up the texture cache and
expires screencopy casts while nothing renders. So the compositor wakes up once
a second even with nothing on screen changing.

Lamella arms that timer only after a `wl_surface.commit`, when window rules
change, and when the monitors power back on. It keeps ticking while commits keep
coming, while a window has an `offscreen-fps` rule, and while there are
screencopy casts. It drops after the first tick without any of these, so an idle
compositor has no periodic wakeup left. A changed rule has to arm it because a
hidden window can wait for its callback without committing anything.

Test: `src/tests/frame_callbacks.rs` (a hidden window gets no callback and the
timer stops; a rule that appears later still reaches it; the timer keeps running
while the rule exists and stops when it is gone).

Measured on niri 26.04, where the timer served every hidden surface, on dev-1 (headless labwc parent, nested niri, software rendering,
3 runs each, identical across runs; base f12a6c56 vs this change):

| Case | Base | This change |
| --- | --- | --- |
| Idle, no client, 60 s | main thread 1.12 vol. ctx switches/s, all threads 186 | 0.12/s, 126 |
| Static client (weston-flower) idle, 60 s | 1.10/s, 186 | 0.10/s, 126 |
| weston-simple-shm animating, 15 s | ~145/s; client 49.0 callbacks/s | ~147/s; client 48.9 callbacks/s |
