# `cg-ui`: from Swift to Rust

Status: **done, not yet tried on a real desktop.** `skyplane-desktop` runs in headless sessions of Sway, labwc, Wayfire, niri, Hyprland, COSMIC, GNOME and KWin. What only a real session can show is at the end.

| Swift | Rust | State |
|---|---|---|
| `FloatingIslandView` (compact forms, menu) | `src/bar.rs`, `src/bar/compact.rs` | Tested |
| `FloatingIslandView` (composer) | `src/bar/composer.rs` | Tested |
| `FloatingIslandView` (settings, provider rows, memory) | `src/bar/{settings,agents,voice,memory}.rs`. Each keeps what the user types there. A key and a note are cleared once they are saved | Tested |
| `FloatingIslandView` (first run) | `src/bar/welcome.rs` | Tested |
| `FloatingIslandWindowController` (snapping, frames) | `src/placement.rs` | Tested |
| `ListeningForm`, `GlideMark` | `src/mark.rs` | Tested through the bar |
| `AppViewModel` (what the settings show and order) | `src/setup.rs`, and `cg-app`: `setup`, `setup/{connecting,hearing,notes,paused,shortcuts,updates}`, `settings`. `setup/{agents,voices}` are the interfaces to the providers and the speech | Tested with fake providers and downloads |
| Panels, menu bar item | `src/shell.rs` | Run in `sway` |
| `SoundFeedback` | `cg-desktop`: `src/sounds.rs` | Tested with a private PipeWire |
| `SpatialInk`, `AnnotationOverlayController` | `src/ink.rs`, `src/ink/{pen,place}.rs` | Tested |

Without a Swift file: `src/bar/parts.rs`, what every page uses, such as the question before something is deleted; `src/bar/paused.rs`, the applications that Skyplane keeps out of, with `setup/paused` in `cg-app`; `src/bar/history.rs`, the list of what was heard and done, and `src/bar/pinned.rs`, the pinned instructions above
the text field.

## Seams

- `Bar` gets `cg_core::assistant::View` and `SetupView`, and sends `Order` and `SetupOrder`. It performs nothing itself.
- `bar::Window` is what the bar needs from its window: take the keys, show, and hide.
- `shell::run` shows it all on the main thread until the sender of the `SetupView` is dropped. `cg-app` does that after the desktop, the microphone and the agents are let go.
- `SetupOrder` has no `Debug`, so that a key cannot end up in a log.

## Pictures

`examples/scenes.rs` shows every state with made-up data from `tests/ui/fixtures.rs`:

```sh
cargo run -p cg-ui --example scenes -- --scene composer --snap composer.png --scale 2
```

`--script FILE.json` taps first, for example `[{"t": 0, "key": "use-claude-subscription"}]`. Other event types: `secondary-click`, `move`, and `type` with `text`.

## Decisions for the windows

- **Bar window:** `OverlayPlacement::FullScreen` with `ExclusiveZone::None`, so the window is the area that the desktop's panels leave free, and `OverlayInput::Regions`, so clicks beside the bar go through. The bar moves inside the window. Dragging never moves or resizes the surface, which avoids the `set_placement` workaround in [rune-check.md](rune-check.md).
- **Keys:** `KeyPolicy::OnDemand`, requested when a page, a confirmation or the bar's menu opens and released when it closes. `Exclusive` would keep the user from typing in the browser while they sign in to an agent. KWin, niri, Hyprland and COSMIC give the keys to a surface that starts to ask for them. labwc gives them only to one that appears, so after 150 ms without them the bar hides and comes back. Sway takes them away again, so there the bar is `Exclusive` and gives them up while the pointer is elsewhere. `SetupOrder::ReturnFocus` then activates the topmost normal window that is not ours, unless the user has already gone to another one.
- **Answers by key:** `Bar::key` allows with Ctrl+Enter (Command+Return on macOS) and denies with Escape. Allowing waits until the modifiers are let go, because the action follows at once and would meet them. It ignores repeats and, like Escape, the first 500 ms, as the user may have been typing elsewhere when the confirmation took the keys. On GNOME the compact bar gets no keys, so it shows no shortcuts there. So while the microphone is off, as after a hold, `Actor::open_question` opens the page for the confirmation.
- **Ink windows:** one per display, `FullScreen`, `OverlayInput::None`, hidden while `Ink::is_empty()`. Cards avoid the bar: pass the size of the bar's window and `Bar::frame` to `Ink::keep_clear`. This takes panels to be at the bottom or right.
- **Pointer:** Wayland does not let us hide or replace the system pointer. It moves itself through libei, so the overlay only adds a ring, a click ripple and a label.
- **Screen of the bar:** the user's choice by the name of its connector, such as `DP-2`, while that screen is connected. Otherwise the primary one, or the first if the desktop names none.
- Show the bar again on `on_availability(Unavailable)`, and place it again when the displays change.
- **Without layer-shell (GNOME):** the bar and the ink are on XWayland, where nothing can take the keys, and a line shorter than the screen: GNOME takes a window that covers it for a full-screen one and hides its panel. The pages are in an ordinary window, because an overlay there could not change its size. Without XWayland either, say so at the start.
- **Quit** from the tray, and SIGTERM: `Assistant::close()`, the provider's process, `LocalDesktop::closer()`, then the windows. After five seconds it ends anyway.
- A problem shows in the bar as a notice, and on an open page in the page.
- **Text is never cut:** `look::Passage` is as high as its text, and scrolls from a limit on. The bar takes its size from it.
- **Sizes:** `Bar::size` is what the bar would like, and `placement::frame` gives it what the screen has. So a page must scroll or shrink. A large system text enlarges the whole bar (`Cx::zoom`), which leaves it a smaller screen.

- **macOS:** the bar's window is a panel over the part of the screen that the menu bar and the Dock leave free. The interface itself registers the global shortcuts (`Links::global_keys`), because macOS gives them to a running application.
- **Windows:** the same, with the taskbar in place of the Dock. A window that gives up the keys gives them to nobody, so the program activates the window below (`SetupOrder::ReturnFocus`). While the desktop is shared, the bar and the ink are left out of every picture of the screen.

## Left out

Dock icon, "Open folder" for voice models, and permission buttons: the desktop asks by itself. The pearl gradient and the shimmer are flat white, as the project allows no coloured gradients.

## Only on a real session

1. The text field has the keyboard as soon as it opens, and the user's window has it again afterwards.
2. The bar stays clear of the panels, on the chosen screen, also after a monitor is plugged in or out.
3. The drawings cover the whole screen at 125% and 150%, and clicks go through them.
4. The tray icon and its menu, and Skyplane's icon in the application menu.
5. A sign-in in the browser and, for OpenCode, in the terminal.
