# NN0056 — a view of all stacks

`toggle-collections-view` opens the overview zoomed out until every hidden collection
(a "stack" here, a "desk" in Nacre's menus) fits next to the shown one. `toggle-overview` keeps its own
zoom and shows only the current stack: other stacks and the scratchpad are drawn in the stacks view
alone. Used while the overview is open, the action zooms out from there without a jump, and
the other stacks come in from the sides.

The shown stack stays in the middle, the next ones are to its right and the previous ones
to its left. A switch slides by one preview instead of a whole output. Steps in quick
succession make one movement: each continues from where the previews are, at their speed.
Holding a key turns the stacks by one about every 170 ms (or at the keyboard's repeat rate
when that is slower) with a softer spring, so that the turn doesn't stop at each stack.

With an odd number of stacks, one that goes round the back leaves at one edge while it comes
in at the other. With an even number, the one just left stays on the side it moved to, and
only a held key draws the opposite stack on both sides. Previews never get smaller than 18 % of
the output, so from six stacks on the outer ones come into view by rotating.

Keys in this view, also shown at the bottom of it:

| Key | Does |
| --- | --- |
| Left / Right, Tab / Shift+Tab, mouse wheel | Rotate the stacks |
| Up / Down | Change workspace in the middle stack |
| Enter, or a click on a workspace | Open it |
| N | New stack |
| Delete | Remove the middle stack |
| Escape | Back to the stack the view was opened from |

Windows can be dragged between stacks here.

`remove-collection [reference]` deletes a stack, by default the focused one. It never
closes a window: workspaces with content move, in order, behind those of the nearest
previous stack that no output shows, and that stack takes its place on screen. The action
does nothing for the last stack, when every other stack is on an output, and during a
window drag.

## Verification

`stacks_view_*`, `rotating_two_stacks_*`, `holding_a_key_*`, `quick_taps_*`, `the_plain_overview_*` and `removing_a_stack_*`
in `src/layout/tests/collections.rs` cover geometry, order, animation and removal, and the
randomized layout operations include the new actions. `egl_stacks_view_draws_every_stack`
renders real frames; set `NACRE_STACKS_VIEW_DIR` to keep them as pictures.
