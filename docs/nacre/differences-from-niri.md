# Differences from upstream niri

Base: upstream `v26.04` (merge-base 8ed0da44, 2026-04-25). The `nacre` branch
carries the fork's commits on top and merges upstream selectively. Workspace
version `26.4.0`.

Everything not listed here behaves as upstream documents in the
[niri wiki](https://niri-wm.github.io/niri/). Each fork feature has a design
note under [docs/nacre/](README.md); this page is the map.

## Config

New or extended nodes in `config.kdl`:

| Node | Default | Note |
| --- | --- | --- |
| `layout { stacks { on; stack "name" {} } }` | on | [NN0001](NN0001-stacks.md). `stacks { on false; }` restores upstream, including appending unplugged workspaces onto the primary output. `restore-screens false` stops stacks from going back to their screens ([NN0058](NN0058-stacks-and-screens.md)). |
| `overview { stack-names { color "#…"; background "#…"; font "…" } }` | from the window border | [NN0056](NN0056-stacks-view.md): the names and buttons in the view of all stacks. |
| `gestures { stack-switch { fingers 4 } }` | on, 4 fingers | swipe between hidden stacks |
| `edge-triggers { left|right|top|bottom { action { … }; dwell-time-ms N; pressure N; velocity N; off } }` | none | [NN0010](NN0010-native-widths-edges.md), [NN0019](NN0019-edge-hover-cues.md). Per-output override inside `output "…" { edge-triggers { … } }`. |
| `edge-triggers { inner-edge-push { off; hold-time-ms 180; cross-velocity 1500; cross-distance 64; left|right|top|bottom true } }` | on | [NN0041](NN0041-inner-edge-push.md): an edge shared with another output holds the pointer while its trigger runs; a fling or a sustained push crosses. |
| `nacre { overview-hover; scratchpad; window-pinning; proportional-x11-widths; edge-triggers; window-restore; force-close; monitor-workspace-actions; }` | all on | `nacre { name false; }` disables one (`niri-config/src/misc.rs`). |
| `cursor { shake-to-enlarge; }` | off | fork-only |

The shipped `resources/default-config.kdl` also sets Nacre's portable desktop
defaults (6-pixel gaps, 1-pixel focus ring and border, `prefer-no-csd`,
touchpad `scroll-factor 0.75`, `focus-follows-mouse max-scroll-amount="0%"`,
an overview workspace shadow) and the layer rules for `nacre-background` and
`bead-wallpaper*` (placed within the backdrop) and `nacre-topbar` and friends.
These are ordinary upstream config and work on stock niri.

Without `debug { render-drm-device }`, and when no GPU has `boot_vga` set to 1, the fork
renders on the GPU that drives the connected built-in panel (eDP, LVDS or DSI). Upstream takes
the first card, which on some hybrid laptops is a discrete GPU with no screen attached.

## Bind actions

Added actions you can put in `binds { }`:

| Action | Group |
| --- | --- |
| `focus-stack-next`, `focus-stack-previous`, `focus-stack REF`, `create-stack`, `set-stack-name`, `move-window-to-stack-next`, `move-window-to-stack-previous`, `move-window-to-stack REF`, `remove-stack`, `toggle-stacks-view` | stacks ([NN0001](NN0001-stacks.md), [NN0056](NN0056-stacks-view.md)) |
| `rotate-stacks-next`, `rotate-stacks-previous`, `swap-stack-with-monitor-next`, `swap-stack-with-monitor-previous`, `undo-stack-restore` | stacks and screens ([NN0058](NN0058-stacks-and-screens.md)) |
| `toggle-scratchpad`, `move-window-to-scratchpad`, `scratchpad-show-window ID`, `toggle-window-pinned` | scratchpad and pinning ([NN0008](NN0008-scratchpad-pin.md)) |
| `restore-last-hidden-window`, `restore-current-workspace-hidden-windows`, `force-close-window` | window restore |
| `swap-workspace-with-monitor-next`, `swap-workspace-with-monitor-previous` | monitor workspace actions |

Default binds added or changed by the fork: `Mod+Tab` → `toggle-overview`,
`Mod+Shift+Tab` → `toggle-stacks-view`, `Mod+Ctrl+Alt+Left` / `Right` → trade stacks with
the screen beside,
`Mod+Ctrl+Tab` / `Mod+Ctrl+Shift+Tab` → next/previous stack, `Mod+Ctrl+N` →
`create-stack`, `Mod+Ctrl+Shift+Page_Down` / `Page_Up` → move window to
next/previous stack, `Mod+M` → `maximize-column` (upstream binds
`maximize-window-to-edges`), `Mod+Shift+WheelScrollDown/Up` → focus column
right/left with a 150 ms cooldown.

## IPC

`niri msg` gains `stacks` (the stack registry), `window-under-cursor`,
`event-stream --stacks` (adds `StacksChanged`, `StackActivated`,
`KeyboardLockStateChanged` and `OutputNeighboursChanged` events) and
`nacre-capabilities` (which fork features are active). The
`niri-ipc` crate also adds requests that have no `niri msg` spelling and are
meant for shells: `NacreOverviewHoverStream` and
`NacreOverviewHoverStreamWithStacks` (`NacreOverviewHoverChanged` events),
`NacreEdgeTriggerStream` (`EdgeApproach`, `EdgeHover`, `EdgeTriggered`,
`EdgeLeft`), `EventStreamWithStacks`, `NacrePeekDesktop { output }` (the open
connection holds every window on that output faded out, so a shell can preview
the wallpaper; layer surfaces stay, hits skip windows, focus is untouched, and
closing or crashing the client fades them back; unknown output is an error
reply), and `NacrePrepareLaunch`, which
returns a `NacreLaunchToken` so the launched app lands on the launching
workspace ([launch-workspace.md](launch-workspace.md)). New types: `Stack`,
`Edge`, `NacreCapabilities`, `OutputNeighbour`.

## Protocols

`resources/` adds `bead-layer-motion-v1.xml` and `bead-layer-promote-v1.xml`
(MIT, from Bead; [NN0006](NN0006-layer-motion.md), [NN0007](NN0007-native-detach.md))
and `hyprland-lock-notify-v1.xml` (BSD-3-Clause; [NN0031](NN0031-lock-notify.md)).

## Behaviour changes without config

- Session lock acquisition fails closed: a lock that cannot be confirmed never
  leaves the session unlocked ([NN0029](NN0029-lock-fail-closed.md),
  [NN0030](NN0030-smithay-session-lock.md)).
- Lock readiness is signalled to `hyprland-lock-notify-v1` clients so hypridle
  can delay suspend until every output is locked and drawn.
- Overview geometry, GPU reveal and input are tuned for a shell drawing over it
  ([NN0012](NN0012-overview-geometry.md), [NN0016](NN0016-gpu-reveal.md),
  [NN0022](NN0022-overview-input.md)).
- Keyboard column focus at an edge, or onto the already-active column, scrolls
  that column fully into view after zero-scroll hover focus
  ([NN0002](NN0002-nacre-integration.md), NN0035).
- Promoted (detached) panels keep pointer priority over layout windows,
  including during layer motion ([NN0027](NN0027-panel-drag.md)).
- Named stacks and their window placement persist in
  `~/.local/state/lamella/stacks.json`
  ([stack-persistence.md](stack-persistence.md)).
- The 1 Hz fallback frame-callback timer runs only after commits and stops once
  idle, so the compositor has no periodic wakeup with nothing changing
  ([NN0043](NN0043-idle-frame-timer.md)).

## Names

The program is `lamella`. Internally it keeps niri's crate names (`niri`, `niri-config`,
`niri-ipc`), the `NIRI_SOCKET` and `NIRI_CONFIG` variables and `XDG_CURRENT_DESKTOP=niri`, so
that niri tools, portals and upstream changes keep working. Without an explicit config it reads
`~/.config/lamella/config.kdl`, and niri's `~/.config/niri/config.kdl` if that does not exist.

## Packaging

`packaging/arch/PKGBUILD` builds `lamella` pinned to one commit, depends on
stock `niri>=26.04`, installs `/usr/bin/lamella`, the `lamella-session`
wrapper, `lamella.service` user units and the `lamella.desktop`
session entry. The wrapper prefers Nacre's prepared session
(`~/.local/share/nacre/niri-on-pc/session`), then `~/.config/nacre/niri/config.kdl`,
and a `lamella.kdl` overlay beside the chosen config for fork-only actions.
It refuses to start if a graphical session is already running.

## Tracking upstream

The `nacre` branch merges upstream; it does not rebase. The last merged
upstream tag is `v26.04`. The fork's CI mirrors upstream's (`cargo test --all
--exclude niri-visual-tests`, `validate` on the default config, feature-flag
checks) on Ubuntu.
