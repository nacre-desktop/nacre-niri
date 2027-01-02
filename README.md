<p align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/nacre/images/lamella-horizontal-dark.svg"><img src="docs/nacre/images/lamella-horizontal.svg" width="380" alt="Lamella logo"></picture></p>


Lamella is a scrollable-tiling Wayland compositor with **stacks**: piles of workspaces that you
can flip through, show on any screen, and get back exactly as they were. It is the compositor of
the [Nacre](https://github.com/nacre-desktop/nacre) desktop and also runs without it.

Lamella is a fork of [niri](https://github.com/niri-wm/niri) by Ivan Molodetskikh and its
contributors, and most of what makes it good is their work. It is niri 26.04 plus what is listed
below, reads the same config format and installs beside niri. Most additions have a config switch
that brings back niri's behaviour. (It was called nacre-niri until January 2027.)

<p align="center"><img src="docs/nacre/images/lamella-tabbed-column.png" alt="A tabbed column on Lamella: three windows stacked as tabs, with the tab indicator configured along the top"></p>

## What it adds to niri

| Feature | Config | Bindings and IPC |
| --- | --- | --- |
| **Stacks**: a stack is a pile of workspaces that belongs to no screen in particular. Each screen shows one, the others wait. | `layout { stacks { on; stack "work" {} } }` (on by default) | `focus-stack[-next/-previous]`, `create-stack`, `remove-stack`, `set-stack-name`, `move-window-to-stack[-next/-previous]`; `lamella msg stacks` |
| **A view of all stacks**: everything you have open, side by side. Flip through with keys, two or three fingers or the mouse; name, add, delete and drag stacks there. | — | `toggle-stacks-view` ([keys](docs/nacre/NN0056-stacks-view.md)) |
| **Stacks and screens**: rotate the stacks around your screens, or trade with the screen beside. Plug the same screens in again and every stack goes back to its place. | `layout { stacks { restore-screens; } }` | `rotate-stacks-next/previous`, `swap-stack-with-monitor-next/previous`, `undo-stack-restore` ([details](docs/nacre/NN0058-stacks-and-screens.md)) |
| **Scratchpad and pinning** | `nacre { scratchpad; window-pinning; }` | `toggle-scratchpad`, `move-window-to-scratchpad`, `scratchpad-show-window ID`, `toggle-window-pinned` |
| **Edge triggers**: dwell, pressure or velocity on a screen edge fires an action. Nacre uses them for its side panels. | `edge-triggers { left { action { … }; dwell-time-ms 350; } }` | IPC `NacreEdgeTriggerStream`: events `EdgeApproach`, `EdgeHover`, `EdgeTriggered`, `EdgeLeft` |
| **Overview hover**: the overview reports which workspace or window the pointer is on, so a shell can select without scrolling. | `nacre { overview-hover; }` | IPC `NacreOverviewHoverStream`; `lamella msg window-under-cursor` |
| **Layer motion and promotion**: layer surfaces (bars, panels) animate open and close in the compositor and can be promoted to a floating window. | protocols `bead-layer-motion-v1`, `bead-layer-promote-v1` | used by Bead shells |
| **Proportional X11 widths**: tiled X11 windows stop forcing their minimum width. | `nacre { proportional-x11-widths; }` | — |
| **Window restore and force close** | `nacre { window-restore; force-close; }` | `restore-last-hidden-window`, `restore-current-workspace-hidden-windows`, `force-close-window` |
| **Monitor workspace actions**: swap single workspaces between monitors. | `nacre { monitor-workspace-actions; }` | `swap-workspace-with-monitor-next/previous` |
| **Launch workspace affinity**: an app launched with a token opens where it was launched from. | — | IPC `NacrePrepareLaunch` → `NacreLaunchToken` |
| **Lock readiness and fail-closed lock** | — | `hyprland-lock-notify-v1` lets hypridle delay suspend until every output is locked and drawn; lock acquisition never leaves the session uncovered |
| **Shake to enlarge the cursor** | `cursor { shake-to-enlarge; }` | — |

`lamella msg nacre-capabilities` prints which of these are active. The full
`nacre { }` block: `overview-hover`, `scratchpad`, `window-pinning`,
`proportional-x11-widths`, `edge-triggers`, `window-restore`, `force-close`,
`monitor-workspace-actions`. Each is on by default; `nacre { edge-triggers false; }`
turns one off.

Default binds on top of upstream: `Mod+Tab` toggle overview,
`Mod+Shift+Tab` the view of all stacks, `Mod+Ctrl+Alt+Left` / `Right` trade stacks
with the screen beside, `Mod+Ctrl+Tab` / `Mod+Ctrl+Shift+Tab` next and previous stack, `Mod+Ctrl+N`
new stack, `Mod+Ctrl+Shift+Page_Down` / `Page_Up` move the window between
stacks, `Mod+M` maximize column.

The map of every change is [docs/nacre/differences-from-niri.md](docs/nacre/differences-from-niri.md);
each feature's contract is under [docs/nacre/](docs/nacre/README.md). Everything
else behaves as the [niri wiki](https://niri-wm.github.io/niri/) documents
(a copy is in `docs/wiki/`).

## Install

**Arch and CachyOS, with Nacre:** the Nacre installer adds the signed repository
that carries `lamella`; choose the Lamella session in `nacre setup`.

**Arch, standalone:**

```sh
cd packaging/arch
makepkg -si
```

The package depends on stock `niri>=26.04` and keeps it installed for rollback.
It adds the `lamella-session` wrapper, its own user units and the
`lamella.desktop` session entry; stock `niri.desktop` is untouched.

**From source:** build prerequisites are upstream's
([development setup](https://github.com/niri-wm/niri/blob/main/CONTRIBUTING.md#development-setup)).

```sh
cargo build --release
./target/release/niri --help
./target/release/niri validate --config resources/default-config.kdl
```

The built program is called `niri`, so that changes from upstream merge easily; the Arch package
installs it as `/usr/bin/lamella`.

## Run

Standalone, the session wrapper reads `~/.config/nacre/niri/config.kdl` (or
Nacre's prepared session when one exists) and, if present, a `lamella.kdl`
overlay beside it for fork-only actions. Start with a copy of
`resources/default-config.kdl`; it already contains the stack binds and the
layer rules Nacre's wallpaper and bar use.

## How the family fits together

```text
lamella      compositor (niri fork): windows, workspaces, stacks, lock
   ├── nacre        the desktop: bar, launcher, panels, settings, daemon, installer
   │     ├── bead   the shell framework the UI is written with (Rust + Luau, MIT)
   │     └── orient the colour engine that turns a wallpaper into a palette (MIT)
   └── clasp        the login and lock screen (greetd), also built on Bead
```

## Upstream and contributing

This project is a fork of [niri-wm/niri](https://github.com/niri-wm/niri),
created by Ivan Molodetskikh. The upstream project and its contributors retain
their attribution and credit; consult upstream niri for general project
information and documentation. The fork branches from upstream `v26.04`
(merge-base 8ed0da44) and merges upstream selectively; the `nacre` branch is the
default. General compositor bugs belong upstream. Fork-specific issues and
changes go here; run `cargo test --all --exclude niri-visual-tests` and
`cargo run -- validate --config resources/default-config.kdl` first (the
[CI workflow](.github/workflows/ci.yml) lists the Ubuntu packages).

## Repository layout

- `src/` — compositor implementation
- `niri-config/`, `niri-ipc/` — configuration and IPC crates
- `resources/` — protocol definitions and default configuration
- `packaging/` — distribution and session packaging
- `docs/wiki/` — upstream niri documentation retained with this fork
- `docs/nacre/` — fork-specific behavior and compatibility contracts

## License

GPL-3.0-or-later, in the same license family as upstream; see [`LICENSE`](LICENSE).
The vendored Bead protocol XML (MIT) and hyprland-protocols (BSD-3-Clause) keep
their notices in [`docs/nacre/licenses/`](docs/nacre/licenses/).
