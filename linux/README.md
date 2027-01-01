# Skyplane in Rust

The program for Linux desktops with Wayland, for macOS and for Windows. This page is about Linux; for the others see [the main page](../README.md). Where the systems differ, a crate has a module for each. The folder is called `linux` because the port began there. The original app for macOS is by [zqkra](https://github.com/zqkra/cloudglide); its Swift sources, in the history up to commit `6feb752`, defined the behaviour.

| Crate | Contents |
|---|---|
| `cg-core` | The turn engine, the safety rules and everything else without a desktop. [Map](docs/core-map.md) |
| `cg-providers` | The model providers. [Map](docs/providers-map.md) |
| `cg-speech` | Microphone, and speech recognition by local models, speech services and Superwhisper. [Map](docs/speech-map.md) |
| `cg-desktop` | Screen, input, windows and applications. [Map](docs/desktop-map.md) |
| `cg-ui` | The bar, its settings and the drawings on the screen, in [Rune](https://github.com/anomalyco/rune). [Map](docs/ui-map.md) |
| `cg-app` | The `skyplane-desktop` command: it puts the parts together, and keeps the settings |
| `cg-bench` | How long each part of a request takes. [Results](docs/performance.md) |

## Install

Download a package for x86_64 from [the latest release](https://github.com/theoneand33/Skyplane/releases/latest):

| File | For |
|---|---|
| `.rpm` | Fedora, openSUSE: `sudo dnf install ./skyplane-desktop-*.rpm` |
| `.deb` | Debian 13, Ubuntu 24.04 and later: `sudo apt install ./skyplane-desktop_*.deb` |
| `.AppImage` | Anything else: `chmod +x` it and start it |
| `.tar.gz` | Unpack it anywhere and start `bin/skyplane-desktop` |

All need a [desktop with Wayland](#desktops) and PipeWire. A tag such as `linux-v0.2.1` also puts them in a GitHub release; its number must be the version in `Cargo.toml`.

Skyplane [updates itself](../README.md#updates), so the names of the files in a release must stay as they are: `cg-app/src/updates/installation` looks for them.

## Desktops

| Desktop | Also needs | Limits |
|---|---|---|
| KDE Plasma 6 | | |
| GNOME | XWayland, which GNOME brings | Skyplane adds an extension to GNOME Shell the first time you share the screen. Log out and in once after that. The text field and the settings open in a window of their own. Only there can confirmations be answered with the keyboard |
| COSMIC | | Stop Skyplane before you type the administrator's password: it may not notice that COSMIC asks for it |
| Sway | `xdg-desktop-portal-wlr` | |
| Hyprland | `xdg-desktop-portal-hyprland` | Share a whole screen. With an old portal, two screens of the same size cannot be told apart |
| niri | `xdg-desktop-portal-gnome` | The model does not learn where windows are |
| labwc, Wayfire and others based on wlroots | `xdg-desktop-portal-wlr` | The same. On Wayfire Skyplane also does not notice when you take the mouse, so use the Stop shortcut |

Any other desktop works if it has the layer-shell protocol or XWayland for the bar, a ScreenCast portal for the picture, and a RemoteDesktop portal or the wlroots protocols for the mouse and the keyboard.

### Shortcuts

| Key | What it does |
|---|---|
| Voice, `Ctrl+Space` | **Tap** it to start listening. Each pause sends off what you said, and another tap stops. **Hold** it to talk: everything until you let go is one instruction, pauses included, and the microphone closes |
| Type, `Ctrl+Shift+J` | Opens or closes the text field |
| Stop, `Ctrl+Alt+Space` | Stops Skyplane |
| Repeat, `Ctrl+Alt+R` | Carries out your last instruction again |

If the desktop does not notice that you let go, press the key once more: that sends off what you said.

Skyplane begins before you have finished. At "open Firefox and search for" it opens Firefox, and goes back to the window you were in if you then ask for something else.

**KDE and GNOME** (48 or later) ask whether Skyplane may have its shortcuts. Before Plasma 6.8.4, KDE takes any key that goes up for the end of the hold ([bug 484525](https://bugs.kde.org/show_bug.cgi?id=484525)), so type nothing while you talk.

**Hyprland** from 0.56 gives Skyplane its shortcuts by itself. Change the keys in **Settings → Access**. If your configuration already binds one of these keys, Skyplane says that it is taken: remove your line or choose other keys.

Older versions of Hyprland leave the keys to you. While Skyplane runs, `hyprctl globalshortcuts` shows the names to bind. In `hyprland.conf`:

```
bind = CTRL, SPACE, global, io.github.theoneand33.Skyplane:voice
bind = CTRL SHIFT, J, global, io.github.theoneand33.Skyplane:composer
bind = CTRL ALT, SPACE, global, io.github.theoneand33.Skyplane:stop
bind = CTRL ALT, R, global, io.github.theoneand33.Skyplane:repeat
```

In `hyprland.lua`, which works on newer versions too:

```lua
hl.bind("F9", hl.dsp.global("io.github.theoneand33.Skyplane:voice"))
hl.bind("CTRL + SHIFT + J", hl.dsp.global("io.github.theoneand33.Skyplane:composer"))
hl.bind("CTRL + ALT + SPACE", hl.dsp.global("io.github.theoneand33.Skyplane:stop"))
hl.bind("CTRL + ALT + R", hl.dsp.global("io.github.theoneand33.Skyplane:repeat"))
```

The voice key has no modifier there because Hyprland 0.56 does not report the end of a hold if you let go of Ctrl before Space. One line for each key is enough: it reports both the press and the release.

**Sway** binds keys to commands:

```
bindsym --no-repeat Ctrl+Space exec skyplane-desktop press voice --hold
bindsym --release Ctrl+Space exec skyplane-desktop release voice
bindsym --no-repeat Ctrl+Shift+j exec skyplane-desktop press composer
bindsym --no-repeat Ctrl+Mod1+Space exec skyplane-desktop press stop
bindsym --release Ctrl+Mod1+r exec skyplane-desktop press repeat
```

**Other desktops** without the GlobalShortcuts portal can run the same commands. If yours binds only presses, leave out `--hold`; the voice key then starts and stops listening:

```sh
skyplane-desktop press voice
```

## Build

Fedora packages: `clang`, `pipewire-devel` and `libxkbcommon-devel`.

Speech recognition uses [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp). Take the official build, which needs [Bun](https://bun.sh):

```sh
export TRANSCRIBE_DIR="$(bun scripts/fetch-transcribe.ts)"
cargo build
```

Without `TRANSCRIBE_DIR` Cargo compiles transcribe.cpp itself, which also needs `cmake`.

`CARGO_INCREMENTAL=0 cargo build --release && bun scripts/package.ts` makes the packages in `dist`. It needs `TRANSCRIBE_DIR` and `patchelf`.

## Use

```sh
skyplane-desktop
```

This shows the bar, and the setup the first time. A second start brings a hidden bar back. The tray icon has the same menu and **Quit**.

Skyplane writes:

- `~/.config/skyplane-desktop/settings.json`: the settings, readable by you only
- `~/.local/share/skyplane-desktop`: the memory, the voice models and downloaded updates
- `~/.local/share/applications/io.github.theoneand33.Skyplane.desktop`, and its icon in `~/.local/share/icons`: its menu entry, unless a package brought one. Desktops grant the global shortcuts only to a program that has one

API keys are in the system keyring, such as KWallet or GNOME Keyring. Without the bar:

```sh
skyplane-desktop ask "What is the capital of New Zealand?"
skyplane-desktop providers
skyplane-desktop dry-run
skyplane-desktop voice models
skyplane-desktop voice download <model>
skyplane-desktop voice transcribe speech.wav
skyplane-desktop voice listen
```

`SKYPLANE_DESKTOP_TRACE=1 skyplane-desktop` prints how long each stage of your requests took: names and times, nothing of what was said or shown. `SKYPLANE_DESKTOP_TREE_CHANGES=0` has command-line agents told every control of the window in each step, not only what changed. `SKYPLANE_DESKTOP_SETS_TEXT=0` has every text typed, also where a field could take it directly.

## Test

```sh
cargo test
```

On Linux, some tests start a private message bus, which needs `dbus-daemon`. Tests that need a voice model are skipped. To run them, download the model and name its folder:

```sh
SKYPLANE_DESKTOP_MODELS_DIR=~/.local/share/skyplane-desktop/models cargo test -- --include-ignored
```
