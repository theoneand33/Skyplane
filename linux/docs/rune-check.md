# Rune fit check

Can [Rune](https://github.com/anomalyco/rune) carry Cloudglide's UI on KDE Plasma 6 (Wayland)?

**Verdict: yes.** None of the six needs is blocked. Dragging the bar needs a small workaround.

Checked against Rune `dev` at `414027f14cf719a1e639b9fee3ba08f2a3d594f3` (2026-12-22), by reading its source, examples, changelog, and open and closed issues.

## Not proven here

- **Nothing was run on KWin.** This machine has no `kwin_wayland`. KWin implements the same `zwlr_layer_shell_v1` protocol Rune uses, but no Rune document or CI job shows a KWin run.
- **The live probe has not run yet.** A test program (draggable bar, click-through overlay, tokio updates) type-checks against Rune up to one fixed typo. Its final build is waiting for free memory on this shared machine. The answers below come from source and issues.

## The six needs

| # | Need | Answer | Evidence |
|---:|---|---|---|
| 1 | Floating always-on-top bar, draggable, keyboard only while typing | **Yes, dragging by workaround** | See below |
| 2 | Full-screen click-through overlay | **Yes** | See below |
| 3 | Tray icon | **Yes** | `App::tray`, StatusNotifierItem and dbusmenu in `crates/rune-shell` (`sni.rs`). Open: #11303, a menu click drops the window activation token |
| 4 | Global hotkeys | **Yes** | `App::global_shortcut*` through the GlobalShortcuts portal (`crates/rune-shell/src/shortcuts/wayland.rs`, `wayland_session.rs`), with hold and double press. Closed: #6933, #2899 |
| 5 | Several monitors, fractional scaling | **Yes** | One overlay per display with `DisplayTarget::Id`; `wp_fractional_scale_v1` in `layer_shell.rs:548`. #697 was verified live on niri at 1.25 and 1.5 only |
| 6 | Event loop beside tokio, PipeWire and portals | **Yes** | Rune owns the main thread. `AppHandle::update` and `OverlayHandle::update` take `Send` closures from any thread. Rune has its own D-Bus crate and no tokio dependency |

### 1. Bar

- `WaylandLayer::Overlay` puts the surface above other windows, including full-screen ones (`crates/rune-host/src/platform/layer_shell.rs`).
- `KeyPolicy::Exclusive` takes the keyboard only between `request_keys()` and `release_keys()` (`overlay/options.rs`, `overlay/handle/controls.rs`).
- `.window_drag()` works only for ordinary windows. For a layer-shell bar, use `on_drag` and move it with `set_placement(Rect)`, which changes the margins.
- Open: #11006 can show one broken frame when a surface moves and resizes at once. Workaround: never resize during a drag.

### 2. Overlay

- `OverlayPlacement::FullScreen` with `OverlayInput::None` sets an empty input region, so clicks pass through (`layer_shell/surface.rs:69`, `:247`, `:260`).
- `exclude_from_capture` does nothing on Linux. Cloudglide must hide its own windows while taking a frame, or rely on Plasma 6.6 and later.
- `FollowPointer` has no global pointer on Wayland. The pointer ring needs the cursor position from a KWin script or the screen stream.

### 5. Monitors

Overlays do not follow monitors that are plugged in later. The app has to add and remove them itself; `AppHandle::overlay` can do this at runtime.

## Risks

- Rune is pre-release and its API changes. Pin it by commit.
- It does not take outside pull requests, so a KWin bug would need a workaround here or a fork.

## To check on a real Plasma session

1. The bar stays above a full-screen window and moves without flicker.
2. Typing goes to the app underneath until the bar asks for the keyboard, and again after Escape.
3. Clicks pass through the overlay on every monitor.
4. Text is sharp at 125% and 150%.
5. The hotkey dialog appears once, and the shortcut still works after a new login.
