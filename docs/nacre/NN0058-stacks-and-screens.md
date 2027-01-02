# NN0058 — stacks and screens

Every screen shows one stack. The other stacks are hidden and wait. This page is about which
stack is on which screen.

## Moving stacks between screens

| Action | Does |
| --- | --- |
| `rotate-stacks-next`, `rotate-stacks-previous` | Moves the stack of every screen one screen on. Only shown stacks take part; hidden ones stay hidden |
| `swap-stack-with-monitor-next`, `swap-stack-with-monitor-previous` | Trades stacks with the screen beside this one. Pressed again, it trades back |
| `focus-stack REF` | Brings a stack to this screen. If another screen shows it, the two screens trade |
| `focus-stack-next`, `focus-stack-previous` | Goes through the hidden stacks, and never changes another screen. So does the four-finger swipe |
| `move-window-to-stack REF` | Sends the focused window to a stack |

`REF` is a number or a name. Numbers are the order of the stacks. `rotate-workspace-sets-next`
and `-previous` are the old names of the rotation, and still work.

## Coming back to the same screens

Lamella remembers which stack was on which screen for every set of two or more screens, and puts
the stacks back when the same screens are connected again. Connecting a dock therefore needs no
tidying up. A screen is recognised by make, model and serial number, so a different cable or port
makes no difference. The last 32 sets are kept in the [state file](stack-persistence.md).

The stack in use keeps the focus: if it goes back to another screen, so does the focus.

Outside the first seconds of a session, a notification offers **Undo**, which also is the action
`undo-stack-restore`. To switch this off:

```kdl
layout {
    stacks {
        restore-screens false
    }
}
```

After unplugging a screen, a stack that has windows is shown rather than an empty one.

## Verification

`src/layout/tests/stack_screens.rs`, and the randomized layout operations.
