# Named stack persistence

Lamella stores named stacks and best-effort window placement rules at
`$XDG_STATE_HOME/lamella/stacks.json`. When `XDG_STATE_HOME` is unset it uses
`$HOME/.local/state/lamella/stacks.json`. This is runtime state, separate from the
generated KDL configuration. It never launches applications. Without this file, the one from before the
rename (`nacre-niri/collections.json` beside it) is read once, and left as it is.

The versioned JSON records which stack was on which screen for the last 32 sets of screens
([NN0058](NN0058-stacks-and-screens.md)), stack order and names, each stack's original output,
workspace order and optional names, and the active workspace ordinal. Runtime stack and
workspace IDs are not reused after restart. Named workspaces are recreated by name; unnamed
workspaces are recreated by their position in the saved stack. Empty-slot retention is stored per
workspace so compositor-generated trailing placeholders do not accumulate across restarts, while
empty slots targeted by remembered window rules remain available. Config-declared stack names
are reconciled first in config order through a separate configured-origin alias. If a configured
`work` stack is renamed to `research`, the saved `research` name remains visible while a later
`work` declaration attaches to that same stack without creating a duplicate. Persisted user-named
stacks that are absent from config follow them in saved order. An unnamed stack is not
saved. At startup an output without a saved stack of its own therefore gets a new one, placed
first, rather than a user-named stack that was beside it. Explicit window rules such as
`open-on-workspace` and `open-on-output` take precedence over remembered window placement.

Window rules require an app-id, optionally include an exact title, and point to a named stack
plus either a workspace name or stack-local ordinal. Windows without an app-id cannot get a
remembered route. An exact app-id/title match wins. If the title changes,
an app-id fallback is used only when every saved route for that app-id names the same destination.
When two live windows share the same app-id/title but occupy different destinations, that key is
ambiguous and is omitted. There is no fuzzy title or regular-expression matching. Applications
with dynamic titles may therefore open on the active workspace when their title no longer matches;
this is best effort, not session restoration. Closed-window routes remain stored so their previous
placement can be used on a later launch.

Remembered placement is for an app that starts. Once an app has had a window open for 10 seconds,
another window of it opens on the active workspace, like any new window. Within those 10 seconds
the windows that the app brings along still go to their remembered places. Its new windows are
remembered only after that time, so the first one does not draw the next ones to its workspace.
Logging out saves all of them.

The reader accepts only the current schema and rejects files over 4 MiB, more than 128 named
stacks, more than 256 workspaces in one stack, or more than 4096 window routes.
Stack, configured-origin, output, and workspace names are limited to 256 UTF-8 bytes; app-ids
to 1024 bytes; and titles to 2048 bytes. Live rules with oversized app-ids or titles are omitted
without truncation. A stack with an oversized name or workspace list is omitted from the saved
snapshot, along with routes to it, while supported stacks remain saveable. If the aggregate snapshot
would exceed 4 MiB, supported stacks and routes are kept in stack order until the file limit
is reached. These bounds affect restart persistence only; the live layout remains unchanged.
An unreadable, malformed or newer-version file is left untouched and persistence is skipped rather
than replacing state this version cannot interpret.

Writes use a same-directory temporary file with mode `0600`, sync its contents, atomically rename
it over the state file, then sync the directory. The state directory is mode `0700`. The compositor
debounces logical layout changes and writes only when the serialized state changes; it does not
write once per rendered frame. If state is missing, the compositor starts from config and normal
empty stack behavior.

When stacks are disabled, persistence I/O is paused and the state file is left unchanged. If
stacks are enabled later in the same compositor process, persistence resumes after restart;
the compositor does not load an old stack over windows already placed in the live layout.
