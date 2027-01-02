<p align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/nacre/images/lamella-dark.svg"><img src="docs/nacre/images/lamella-light.svg" width="180" alt="Lamella icon"></picture></p>

<h1 align="center">Lamella</h1>

<h3 align="center">A scrolling compositor with stacks.</h3>

<p align="center">The Wayland compositor of the <a href="https://github.com/nacre-desktop/nacre">Nacre</a> desktop. It also runs on its own.<br>
A fork of <a href="https://github.com/niri-wm/niri">niri</a>, with the same config format.</p>

<p align="center"><a href="#stacks">Stacks</a> · <a href="#what-it-adds-to-niri">What it adds</a> · <a href="#install">Install</a> · <a href="docs/nacre/differences-from-niri.md">Differences from niri</a> · <a href="docs/nacre/README.md">Feature contracts</a></p>

Lamella is a scrollable-tiling Wayland compositor with **stacks**: piles of workspaces that you
can flip through, show on any screen, and get back exactly as they were. It is the compositor of
the [Nacre](https://github.com/nacre-desktop/nacre) desktop and also runs without it.

Lamella is a fork of [niri](https://github.com/niri-wm/niri) by Ivan Molodetskikh and its
contributors, and most of what makes it good is their work. It is niri 26.04 plus what is listed
below, reads the same config format and installs beside niri. Most additions have a config switch
that brings back niri's behaviour. (It was called nacre-niri until January 2027.)

## Stacks

In niri, each screen has one endless column of workspaces. In Lamella that column is a **stack**, and you
can have as many as you like: one for work, one for home, one for games. A stack keeps its workspaces,
its windows and its name, and doesn't belong to any screen.

<p align="center"><img src="docs/nacre/images/stacks-and-rows.webp" width="960" alt="A recording with the keys written below it: from a desktop with code and a terminal, the view zooms out to three stacks named Work, Home and Play. The row turns to Play, which opens with a music visualizer. Keys jump straight to stack 2 and back to stack 1. Seen from above, the first workspace of Work is a row of ten terminals that runs off both sides of the screen, and slides past. Each stack brings its own wallpaper, and the bar, the borders and the terminals take its colors"></p>

**Zoom out once, or twice.** `Mod+Tab` shows the stack you are in from above. `Mod+Shift+Tab` zooms out
further, to all your stacks side by side. Either one goes back to your workspace when you press it again.

**Flip through them.** In that view the stack in front is always in the middle. Turn the row with the arrow
keys, the mouse wheel or the touchpad: two fingers beside the middle stack, or three fingers anywhere.
Two fingers over the middle stack slide its windows instead. Videos keep playing in every preview.

**Jump and send.** Bring stack 2 here with one key, or send a window to it with another. The dashes under
a name show its place in the row, the number those keys use.

### On a laptop, at a desk, and in between

A stack belongs to you, not to a screen. That is what makes the same desktop work in all three places:

| | |
| --- | --- |
| **On a laptop** | One small screen, as many desktops as you need. Keep work, home and games apart, each with its own workspaces, and swipe between them with four fingers or jump with one key. |
| **At a desk with several screens** | Every screen shows a stack of its own, so you can change workspace on one without touching the others. Bring any stack to the screen you look at, trade with the screen beside it, or move them all one screen on. In the view of all stacks, each screen has its own stack in the middle. |
| **In and out all day** | Pull the cable, and the stacks of those screens wait with every window in its place. Nothing is piled up on the laptop, and you can still open any of them there. Plug the same screens in again, by any cable or port, and each stack goes back to its screen. **Undo** is one click away, and one setting turns it off. |

| Keys | Do |
| --- | --- |
| `Mod+Shift+Tab` | All stacks. There: arrows turn the row, `Enter` opens, `N` adds, `R` renames, `Delete` deletes after asking |
| `Mod+Tab` | The workspaces of this stack |
| `Mod+Ctrl+Tab`, `Mod+Ctrl+Shift+Tab` | Next and previous stack |
| `Mod+Ctrl+1` to `9` * | Bring that stack to this screen |
| `Mod+Ctrl+Shift+1` to `9` * | Send the window to that stack |
| `Mod+Ctrl+R` * | Move every screen's stack one screen on |
| `Mod+Ctrl+Alt+Left`, `Right` | Trade stacks with the screen beside |
| `Mod+Ctrl+N` | New stack |

<sub>\* Set up by Nacre. On its own, Lamella leaves these keys free, because niri's default binds use `Mod+Ctrl+R`: add
`Mod+Ctrl+1 { focus-stack 1; }`, `Mod+Ctrl+Shift+1 { move-window-to-stack 1; }` and `rotate-stacks-next` to your binds.
The bar, the wallpapers and the colors in the pictures are Nacre's, and Nacre can give each stack a wallpaper of its own: the bar, borders and terminals take its colors.</sub>

<table>
<tr>
<td width="50%"><img src="docs/nacre/images/row-from-above.webp" alt="One stack from above: the first workspace is a row of terminals that runs off both sides of the screen, and the second workspace is below it"><br><b>One stack from above</b>: <code>Mod+Tab</code>. A row of windows has no end, so nothing gets squeezed.</td>
<td width="50%"><img src="docs/nacre/images/two-columns.webp" alt="Two terminals side by side in columns, in teal"><br><b>Everything niri does</b>: scrolling columns, tabs, floating windows, gestures and its config format.</td>
</tr>
</table>

More: [the view of all stacks](docs/nacre/NN0056-stacks-view.md), [stacks and screens](docs/nacre/NN0058-stacks-and-screens.md).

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

## The family

<table>
<tr>
<td align="center" width="20%"><a href="https://github.com/nacre-desktop/nacre"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/nacre-dark.svg"><img src="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/nacre-light.svg" width="56" alt="Nacre icon"></picture><br><b>Nacre</b></a><br><sub>the desktop: bar, launcher, panels, settings</sub></td>
<td align="center" width="20%"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/lamella-dark.svg"><img src="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/lamella-light.svg" width="56" alt="Lamella icon"></picture><br><b>Lamella</b><br><sub>the compositor: windows, workspaces, stacks</sub></td>
<td align="center" width="20%"><a href="https://github.com/nacre-desktop/bead"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/bead-dark.svg"><img src="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/bead-light.svg" width="56" alt="Bead icon"></picture><br><b>Bead</b></a><br><sub>the framework its interface is built with</sub></td>
<td align="center" width="20%"><a href="https://github.com/nacre-desktop/orient"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/orient-dark.svg"><img src="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/orient-light.svg" width="56" alt="Orient icon"></picture><br><b>Orient</b></a><br><sub>the engine that turns a wallpaper into a palette</sub></td>
<td align="center" width="20%"><a href="https://github.com/nacre-desktop/clasp"><picture><source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/clasp-dark.svg"><img src="https://raw.githubusercontent.com/nacre-desktop/nacre/main/assets/branding/clasp-light.svg" width="56" alt="Clasp icon"></picture><br><b>Clasp</b></a><br><sub>the lock and login screen</sub></td>
</tr>
</table>

## Picture credits

The wallpapers in the pictures belong to their artists and are not part of Lamella:

- Sunken Ruins: [晓風](https://www.pixiv.net/artworks/100223491)
- Autumn Gate Sun: [Shuu Illust](https://twitter.com/shuu_Illust/status/1876965799279366201)
- Night garden through the window (Genshin Impact): [Lifeline (matched by eye)](https://www.pixiv.net/en/artworks/106403528)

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
