# Skyplane in Rust

The program for Linux desktops with Wayland and for macOS. This page is about Linux; for macOS see [the main page](../README.md). Where the systems differ, a crate has a module for each. The folder is called `linux` because the port began there. The original app for macOS is by [zqkra](https://github.com/zqkra/cloudglide); its Swift sources, in the history up to commit `6feb752`, defined the behaviour.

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

[The Linux workflow](https://github.com/theoneand33/Skyplane/actions/workflows/linux.yml) builds packages for x86_64. Open its latest run and take one from **Artifacts**, which needs a GitHub account:

| File | For |
|---|---|
| `.rpm` | Fedora, openSUSE: `sudo dnf install ./skyplane-desktop-*.rpm` |
| `.deb` | Debian 13, Ubuntu 24.04 and later: `sudo apt install ./skyplane-desktop_*.deb` |
| `.AppImage` | Anything else: `chmod +x` it and start it |
| `.tar.gz` | Unpack it anywhere and start `bin/skyplane-desktop` |

All need a [desktop with Wayland](#desktops) and PipeWire. A tag such as `linux-v0.7.0` also puts them in a GitHub release; its number must be the version in `Cargo.toml`.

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

KDE and GNOME ask whether Skyplane may have its shortcuts. On other desktops, bind keys to these commands in the desktop's settings:

```sh
skyplane-desktop press composer  # open or close the text field
skyplane-desktop press voice     # start or stop listening
skyplane-desktop press stop      # stop Skyplane
```

For example in Sway:

```
bindsym --no-repeat Ctrl+Shift+j exec skyplane-desktop press composer
```

## Build

Fedora packages: `clang`, `pipewire-devel` and `libxkbcommon-devel`.

Speech recognition uses [transcribe.cpp](https://github.com/handy-computer/transcribe.cpp). Take the official build, which needs [Bun](https://bun.sh):

```sh
export TRANSCRIBE_DIR="$(bun scripts/fetch-transcribe.ts)"
cargo build
```

Without `TRANSCRIBE_DIR` Cargo compiles transcribe.cpp itself, which also needs `cmake`.

`cargo build --release && bun scripts/package.ts` makes the packages in `dist`. It needs `TRANSCRIBE_DIR` and `patchelf`.

## Use

```sh
skyplane-desktop
```

This shows the bar, and the setup the first time. A second start brings a hidden bar back. The tray icon has the same menu and **Quit**.

Skyplane writes:

- `~/.config/skyplane-desktop/settings.json`: the settings, readable by you only
- `~/.local/share/skyplane-desktop`: the memory and the voice models
- `~/.local/share/applications/io.github.theoneand33.Skyplane.desktop`, and its icon in `~/.local/share/icons`: its menu entry, unless a package brought one. Desktops grant the global shortcuts only to a program that has one

API keys are in the system keyring, such as KWallet or GNOME Keyring. Without the bar:

```sh
skyplane-desktop ask "What is the capital of New Zealand?"
skyplane-desktop providers
skyplane-desktop voice models
skyplane-desktop voice download <model>
skyplane-desktop voice transcribe speech.wav
skyplane-desktop voice listen
```

`SKYPLANE_DESKTOP_TRACE=1 skyplane-desktop` prints how long each stage of your requests took: names and times, nothing of what was said or shown.

## Test

```sh
cargo test
```

Tests that need a voice model are skipped. To run them, download the model and name its folder:

```sh
SKYPLANE_DESKTOP_MODELS_DIR=~/.local/share/skyplane-desktop/models cargo test -- --include-ignored
```
