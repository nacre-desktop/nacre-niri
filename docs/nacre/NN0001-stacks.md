# NN0001: stacks

A stack is a pile of workspaces with a stable identity of its own, independent of any output.
(Until 2027 it was called a collection. Configs with the old names still work.)
The fork enables them by default. `layout { stacks { on false; } }` selects
upstream behavior, including appending unplugged workspaces onto the primary output.

## Ownership and compatibility boundary

`Layout` owns the stack registry: stable IDs, names, original-output identity,
persistence, hidden workspaces, and the saved active workspace.
Each `Monitor` references its shown stack ID. A shown stack leases its
workspace vector to the existing monitor presentation engine; hiding it returns
that vector to the stack. This keeps upstream scrolling, workspace animation,
and output geometry operations intact without unsafe pointers or shared mutable
workspace ownership. Stack transitions are centralized in `layout/stacks.rs`.
The lease is an implementation accommodation for rebasing, not a second stack:
every workspace belongs to exactly one stack and exists in exactly one place.
Global workspace/window iterators include hidden stacks. Hidden windows stay
mapped, receive commits/config updates, and are deactivated and leave their output.

Consumers of those iterators must handle an absent monitor even while outputs are
connected. The recent-windows switcher lists windows in shown stacks only;
hidden windows become eligible after their stack is shown. Overview previews
may refer to hidden workspaces, whose stack-local index must never be used
as an index into a shown monitor's workspaces.

## Output lifetime

An output initially receives its original stack, or a new stack.
What happens when several screens come and go is described in
[NN0058](NN0058-stacks-and-screens.md); the rest of this section is about one output.
Unplug returns its entire stack to the registry, preserving workspace IDs, order,
active workspace, and original-output identity. No workspace is appended elsewhere.
With no outputs, stacks remain independently stored.
On replug, the original stack returns to its output. If another output was
temporarily showing it, that output returns to its saved stack. When selecting
a stack already displayed elsewhere, swap the displayed stacks so every
connected output continues to have a stack and no stack has two owners.
An output that is connected beside others and has no original stack gets a new one, with as many
workspaces as a stack made with `create-stack`. What is hidden stays hidden: it was put away, and
may not be meant for whoever looks at the new screen. Only a stack that the config declares and
that was not shown yet goes there instead. The new stack goes away with its output if it is still
empty and has no name.

An output that is connected when there is no other one shows the most recently focused stack. If no
focus-history entry is available, it gets the first unassigned configured stack, or another
hidden one in registry order, except for user-named ones restored at startup and not shown
since. Reuse does not change the selected stack's original-output identity.
Workspace-level original-output behavior remains available to upstream explicit
workspace-to-output actions; stack restoration uses stack identity.

## Overview

Since [NN0056](NN0056-stacks-view.md) hidden stacks and the scratchpad are drawn only in the
stacks view (`toggle-stacks-view`); the plain overview shows the current stack alone. The
rest of this section describes the drawing both share.

Each output's overview contains its own shown stack and hidden stacks,
including detached and virtual stacks. A stack currently shown on another
connected output appears only on that output. The current stack stays centered
and uses the native monitor overview path, including its workspace animation and
hover camera. Hidden columns alternate right and left in the remaining side space;
they do not shrink the current stack. Each column has a small name/index label.
Workspaces remain vertical within their stack.

Hidden workspace windows, backgrounds, and shadows share one preview transform for
rendering and hit testing. Their positions are relative to the stack's saved
active workspace. Pointer selection resolves a workspace ID together with its stack;
activation first shows that stack on the clicked output, then focuses the
workspace through the existing overview close path. Dragging resolves the same
column/workspace target and uses the existing tile insertion machinery.

## Configuration, actions, and IPC

```kdl
layout {
    stacks {
        on
        stack "work" {}
        stack "personal" {}
    }
}
binds {
    Mod+Ctrl+Right { focus-stack-next; }
    Mod+Ctrl+Left { focus-stack-previous; }
    Mod+Ctrl+1 { focus-stack "work"; }
    Mod+Ctrl+N { create-stack; }
    Mod+Ctrl+Shift+N { set-stack-name "work" "research"; }
    Mod+Ctrl+Shift+Right { move-window-to-stack-next; }
}
gestures {
    stack-switch { fingers 4; }
}
```

Stack switching is enabled by default and supports four or five fingers. Set
`stack-switch { off; }` to disable it; three-finger gestures remain reserved
for niri's existing overview/workspace gestures. Horizontal four-finger swipes
switch stacks on the pointer's output, while vertical swipes continue to open the
overview.

`create-stack` accepts an optional name and shows the new stack. Without a name it
is called "Stack" and its place: the fourth one is "Stack 4". A created stack stays while it is empty and
after the next login, until `remove-stack` [deletes](NN0056-stacks-view.md#deleting-a-stack) it. It starts with as many
workspaces as the config declares for a screen with top-level `workspace` entries, and
keeps them while they are empty. No two stacks have the same name: a second "Work"
becomes "Work 2". Without such entries, its workspaces come and go as in niri.
`focus-stack` and `move-window-to-stack` accept a one-based index or name;
IPC references additionally support stable IDs. Next/previous wrap in stack
order. Invalid references are harmless. Moving a window preserves its tile state.
The move actions target the stack's active workspace.
Keyboard and IPC stack-focus actions use the swipe's horizontal slide, including
the same next/previous direction at wraparound. Reversing a switch preserves its
current position; a new third target waits for the visible pair to settle.
Disabling animations switches stacks immediately.
Config-declared names are reconciled on reload and remain while empty.
Legacy workspace move/index operations require a shown stack; hidden named/ID
references are rejected rather than interpreted on an unrelated monitor. Workspace
focus by name/ID first shows the owning stack.

`niri msg stacks` / `Request::Stacks` lists stable ID, one-based index,
name, displayed output (null when hidden), active/focused status, and workspace IDs.
`StacksChanged` replaces the stack state, follows normal layout refresh,
and participates in stack-aware event-stream state replication. Workspace and window
events continue to expose hidden windows; stack membership is obtained from
workspace IDs. Clients that need stack updates request the Lamella extension
with `niri msg event-stream --stacks`; the default event stream omits stack
events so stock Niri 26.04 clients can still parse the stream.
`StackActivated { id }` identifies the newly shown stack. Clients that
also need overview hover metadata request `NacreOverviewHoverStreamWithStacks`;
the combined request is accepted only when both native features are enabled.
Showing a stack changes the standard workspace snapshot: newly shown
workspaces have their output and active/focused flags, while hidden workspaces
have no output and are inactive and unfocused. Stock clients do not need the
stack event extension to observe those changes.

## Empty removal

A shown stack is retained, even when empty. A hidden stack with no windows
on any workspace is removed, whether detached or user-created, unless it has a
name or is declared in config. A connected output's automatically created home
stack remains available for rotation while that output is connected. Runtime-created
or renamed stacks with a non-empty name remain persistent while empty.
Clearing the name makes an otherwise empty hidden stack eligible for cleanup.
Config-declared names remain persistent and reconcile by their original configured
name. Renaming a declared stack changes its runtime name without replacing
that configured identity, so reloads preserve the runtime name and do not create a duplicate.
Removing a declaration drops an unchanged config-only stack, while a renamed
stack remains user-named and persistent. Empty trailing
workspaces continue to follow upstream workspace rules within each shown stack.
The state file of named stacks and their workspaces, routing rules, and restore
limits are documented in [stack persistence](stack-persistence.md).
Removal runs after window close/move and during refresh; invalid saved return IDs
fall back to an available stack.

## Validation and scope

Inherited hotplug assertions run with stacks disabled. The enabled suite adds
unplug/replug identity, borrowed-stack restoration, empty removal, virtual
rotation, cross-stack moves, and shared-column hit tests. Operation-based
property tests interleave stack actions with output and window operations.
Builds/tests run only in the isolated dev-1 Arch container. Nested capture is only
allowed on the desktop test host, using private sockets/config and the capture
guard; installed niri and live configuration remain untouched.
