# `cg-ui`: from Swift to Rust

Status: **in progress.** The bar and its pages are built and tested. The ink overlay is written but has never been compiled. The windows, the tray and the wiring in `cg-app` do not exist yet.

| Swift | Rust | State |
|---|---|---|
| `FloatingIslandView` (compact forms, menu) | `src/bar.rs`, `src/bar/compact.rs` | Tested |
| `FloatingIslandView` (composer) | `src/bar/composer.rs` | Tested |
| `FloatingIslandView` (settings, provider rows, memory) | `src/bar/{settings,agents,voice}.rs` | Tested |
| `FloatingIslandView` (first run) | `src/bar/welcome.rs` | Tested |
| `FloatingIslandWindowController` (snapping, frames) | `src/placement.rs` | Tested |
| `ListeningForm`, `GlideMark` | `src/mark.rs` | Tested through the bar |
| `AppViewModel` (what the settings show and order) | `src/setup.rs` | Types only; the service is missing |
| `SpatialInk`, `AnnotationOverlayController` | `src/ink.rs`, `src/ink/{pen,place}.rs` | **Not compiled, not in `lib.rs`** |

## Seams

- `Bar` gets `cg_core::assistant::View` and `SetupView`, and sends `Order` and `SetupOrder`. It performs nothing itself.
- `bar::Window` is what the bar needs from its window: take the keys, and hide.
- `SetupOrder` has no `Debug`, so that a key cannot end up in a log.

## Pictures

`examples/scenes.rs` shows every state with made-up data from `tests/ui/fixtures.rs`:

```sh
cargo run -p cg-ui --example scenes -- --scene composer --snap composer.png --scale 2
```

`--script FILE.json` taps first, for example `[{"t": 0, "key": "use-claude-subscription"}]`. Other event types: `secondary-click`, `move`, and `type` with `text`.

## Decisions for the windows

- **Bar window:** `OverlayPlacement::FullScreen` with `ExclusiveZone::None`, so the window is the area that Plasma's panels leave free, and `OverlayInput::Regions`, so clicks beside the bar go through. The bar moves inside the window. Dragging never moves or resizes the surface, which avoids the `set_placement` workaround in [rune-check.md](rune-check.md).
- **Keys:** `KeyPolicy::Exclusive`, requested when a page opens and released when it closes. `SetupOrder::ReturnFocus` then activates the topmost normal window that is not ours, by a one-shot KWin script. That function is still missing in `cg-desktop/src/windows`.
- **Ink windows:** one per display, `FullScreen`, `OverlayInput::None`, hidden while `Ink::is_empty()`. Cards avoid the bar: pass the size of the bar's window and `Bar::frame` to `Ink::keep_clear`. This takes panels to be at the bottom or right.
- **Pointer:** Wayland does not let us hide or replace the system pointer. It moves itself through libei, so the overlay only adds a ring, a click ripple and a label.
- Show the bar again on `on_availability(Unavailable)`, and place it again when the displays change. Without layer-shell, say so at the start.
- **Quit** from the tray: `Order::Stop`, wait until idle and not sharing, then quit. `Assistant::close()` and `Plasma::closer()` must still run, so check that `run_windows_with` returns.

## Left out

Dock icon, updates, "Open folder" for voice models, and permission buttons: Plasma asks by itself. The pearl gradient and the shimmer are flat white, as the project allows no coloured gradients.

## Remaining work

1. Compile `ink`: add `pub mod ink;` to `src/lib.rs`, test it (placement, pen, times, appending) and add scenes.
2. The windows (`src/shell.rs`): bar, ink per display, tray, layer-shell probe.
3. `cg-desktop`: give the focus back.
4. `cg-app`: settings file (mode 0600), the service behind `SetupOrder`, hotkeys to orders, signals to ink, and `cloudglide` without a subcommand starts the interface. Rune needs the main thread, so `#[tokio::main]` has to go.
5. Start it in a private headless `sway`, take pictures, and update the README and the other maps.
