# NN0053 — damage hidden behind opaque windows is dropped

Smithay's `OutputDamageTracker` added each element's damage to the output damage
without clipping it by the opaque regions of the elements above. Rendering skipped
the hidden part of the damaged element, but redrew every element above it that
intersected the damage. So every frame of a video wallpaper redrew all the opaque,
unchanged windows over it: on a 3440x1440 output with two tiled windows, the whole
output (4.95 M pixels) instead of the gaps (67 k pixels). wlroots' scene graph
clips buffer damage to each node's visible region in the same way.

nacre-niri builds against
[`nacre-desktop/smithay`](https://github.com/nacre-desktop/smithay/tree/nacre/ff5fa7df-session-lock-fix)
at `c5c94e52`, which subtracts the opaque regions of the elements above from each
element's damage. This change is Nacre-only, not upstream: carry it forward or
upstream it when nacre-niri leaves that branch. It is off for a frame that has a
framebuffer-effect element (blur behind a window), because the effect can sample
content behind an opaque region.

The saving needs clients that declare opaque regions or use buffers without alpha.
Windows that do neither are still redrawn under a changing wallpaper.

## Verification

The Smithay branch has three `damage::tests`. They use a software pixel model
under `DummyRenderer`, in which every frame at buffer ages 0-3 must match a full
composite:
- windows move, close, change content, and drop or grow their declared opaque region;
- a transient framebuffer effect keeps the hidden damage;
- the 3440x1440 count above drops from 4,953,600 to 66,984 pixels per wallpaper frame.

`tests::wallpaper_damage` renders niri's real elements with GLES. It uses the
laptop's outputs (2880x1800 at 1.5 and 3440x1440 at 1), a place-within-backdrop
wallpaper, and two tiled opaque windows with 10 px corners, then closes one
window. Every incremental frame must match a full repaint, and each wallpaper frame
must damage under 5% of the output. Before this change it damaged all of it:
5,184,000 of 5,184,000 pixels on the 1.5 output. With the change it damages
119,208 (output minus the windows' opaque area).

The `overview_raster` comparison now needs exact pixels outside the incremental
damage, where a difference is a stale pixel. Inside the damage it allows one level.
With this change, a frame base drew as one full-output rect can be drawn as
several rects of the same total area. A scaled texture sampled through the split
rects then rounded one byte one level away from the single-rect reference: once
in each of 7 of the 80 frames those tests compare. No pixel outside the damage
differed in any frame.
