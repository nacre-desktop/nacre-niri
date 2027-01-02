# NN0056 — a view of all stacks

`toggle-stacks-view` opens the overview zoomed out until every hidden stack
fits next to the shown one. `toggle-overview` keeps its own
zoom and shows only the current stack: other stacks and the scratchpad are drawn in the stacks view
alone. Used while the overview is open, the action zooms out from there without a jump, and
the other stacks come in from the sides.

Each of the two actions shows its own view, and goes back to the workspace when used again there.
From this view, `toggle-overview` zooms in to the plain overview of the middle stack, while the other
stacks go out at the sides. That also happens while this view is closing.

The shown stack stays in the middle, the next ones are to its right and the previous ones
to its left. A switch slides by one preview instead of a whole output. Steps in quick
succession make one movement: each continues from where the previews are, at their speed.
Holding a key turns the stacks by one about every 170 ms (or at the keyboard's repeat rate
when that is slower) with a softer spring, so that the turn doesn't stop at each stack.

With an odd number of stacks, one that goes round the back leaves at one edge while it comes
in at the other. Of two stacks, the other one is shown on both sides, as it is both the next and
the previous one. With four or more of an even number, the one just left stays on the side it moved to, and
only a held key draws the opposite stack on both sides. Previews never get smaller than 18 % of
the output, so from six stacks on the outer ones come into view by rotating.

Windows in a visible preview draw at full speed, so a video in a hidden stack keeps playing.
The plain overview has the same line around each workspace as this view.

Keys in this view. Those at the bottom of it can be clicked too:

| Key | Does |
| --- | --- |
| Left / Right, Tab / Shift+Tab, mouse wheel | Turn the row of stacks |
| 1 to 9 | Bring that stack to the middle |
| Up / Down | Change workspace in the middle stack |
| Enter, or a click on a workspace | Open it |
| N | New stack |
| R, F2, or a click on a name | Rename. Left, Right, Home, End, Delete and a click move through the name. Enter keeps it, Escape the old one; an empty name gives the default one back |
| Delete | Delete the middle stack and close its windows, after a question: Enter deletes, Escape or a click anywhere else keeps it |
| S | Move every screen's stack one screen on, with two or more screens |
| Escape | Back to the stack the view was opened from |

A stack without a name of its own is called "Stack" and its place, the number `focus-stack 2` uses. So
"Stack 4" is always the fourth one, and cannot be given to another stack. No two stacks have the same
name: a second "Work" becomes "Work 2". The dashes under a name show its place, as in Nacre's bar.
Names and buttons take their colors from the active
window border (`layout { border { active-color } }`), or the focus ring when the border is off. To match a
bar, set them instead. What is left out keeps its default:

```kdl
overview {
    stack-names {
        color "#ff9e7b"
        background "#141215"
        font "IBM Plex Sans"
    }
}
```

The `stack_names` capability is true in versions that know this setting.

A thin line in the same color surrounds the workspaces of the shown stack, and a faint one the others.

Windows can be dragged between stacks here. A stack dragged by its name trades places with the
one it is dropped on, also on another screen. Dropped anywhere else on another screen, it trades
with the stack shown there.

## Touchpad

| Fingers | Left and right | Up and down |
| --- | --- | --- |
| Three | Turn the row of stacks, wherever the pointer is | Change workspace |
| Two, over the middle stack | Slide the windows of that workspace | Change workspace |
| Two, anywhere else | Turn the row of stacks | Change workspace |

What a swipe does is decided when it starts, so a stack sliding in under the pointer does not
change it. The row follows the fingers. When they let go it glides on with their speed and stops
at a stack.

## Deleting a stack

`remove-stack [reference]` deletes a stack, by default the focused one. It opens this view and
asks first, in place of the buttons: "Delete Work and close its 4 windows?". With
`skip-confirmation=true` it does not ask. For half a second after the question appears it takes no
click, so that a double click on the button is not an answer.

The windows of the stack are asked to close, as `close-window` does. The stack goes with the last
one, and with it its workspaces. Nothing moves to another stack. A program that stays, because it
asks about unsaved work, keeps the stack; if it is still open after a minute, closing it later no
longer deletes the stack. On screen, the nearest previous stack that no output shows takes its
place.

Every output needs a stack, so the action does nothing with as many stacks as outputs, or during a
window drag.

Workspaces that the config declares exist as long as the config says so. Their names go on to the
workspaces of the stack that takes the place, in order, because the next time the config is read it
would otherwise make them again in front of those of another stack.

## Verification

`stacks_view_*`, `rotating_two_stacks_*`, `holding_a_key_*`, `quick_taps_*`, `the_plain_overview_*`, `deleting_*` and `the_question_*`
in `src/layout/tests/stacks.rs` cover geometry, order, animation and removal, and the
randomized layout operations include the new actions. `egl_stacks_view_draws_every_stack`
renders real frames; set `NACRE_STACKS_VIEW_DIR` to keep them as pictures.
