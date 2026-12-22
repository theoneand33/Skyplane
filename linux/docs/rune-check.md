# Rune fit check

Can [Rune](https://github.com/anomalyco/rune) carry Cloudglide's UI on KDE Plasma 6 (Wayland)?

**Verdict: yes.** None of the six needs is blocked. Dragging the bar needs a small workaround.

Checked against Rune `dev` at `414027f14cf719a1e639b9fee3ba08f2a3d594f3` (2026-12-22), by reading its source, examples, changelog, and open and closed issues.

## Proven on Plasma by Ripple

[Ripple](https://github.com/theoneand33/Ripple) is built on Rune and ships its Island as a layer-shell overlay on KDE Plasma Wayland. It pins Rune at `56ea30042d14bbae74c1b26ec46d9841d2e0e045` (2026-12-13). References below are to Ripple's source and history.

| Proven | Where |
|---|---|
| A layer-shell overlay above other windows, over Plasma's panels when asked | `src/main.rs`, `overlay_island`; commit `a8e228b7` |
| Transparent drawing, where an XWayland window showed a black box on NVIDIA | commit `a8e228b7` |
| Only chosen parts of the overlay take the pointer (`OverlayInput::Regions`) | `src/main.rs`, `overlay_island` |
| Keyboard focus on demand, given back to the previous window through a KWin script | `src/platform.rs`, "KWin script follows focus" |
| Tray icon beside a windowless overlay app | `src/main.rs`, `start_tray` |

Plasma behaviour Cloudglide has to handle the same way:

- **Lost surfaces.** KWin drops the layer surface when its monitor goes away, and Rune drops it when its GPU surface fails. Show it again on `on_availability(Unavailable)` and on display changes. A returning monitor gets a new id (`b8d0f52e`).
- **Menus.** An open Rune menu is modal, so the overlay takes input only over the menu and KWin reports the pointer as gone. Hover alone must not close the bar while a menu is open, or just after it closes (`2e1a7142`, `fa4fa479`).
- **No layer-shell (GNOME).** Rune's XWayland fallback refuses overlays that take keys. Cloudglide targets Plasma only, so it should say so at startup instead of falling back.

Use Ripple's pin for `cg-ui`, since that revision is the one known to work on Plasma. It has every overlay call named below.

## Not proven here

- **Nothing was run on KWin for Cloudglide.** This machine has no `kwin_wayland`. Ripple does not cover a full-screen overlay with an empty input region, dragging a bar with `set_placement`, or `KeyPolicy::Exclusive`; it uses `OnDemand`.
- **Tried live in headless `sway` only.** The finished bar and the drawings run there as layer-shell surfaces: the bar can be dragged, clicks outside it reach what is below, updates arrive from tokio, and the program ends cleanly. `sway` has no tray host and no GlobalShortcuts portal, and gives a surface the keys only after a click into it.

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

- Rune is pre-release and its API changes: `dev` is 3,179 commits past Ripple's pin of nine days earlier. Pin it by commit.
- It does not take outside pull requests, so a KWin bug would need a workaround here or a fork.

## To check on a real Plasma session

1. The bar stays above a full-screen window and moves without flicker.
2. Typing goes to the app underneath until the bar asks for the keyboard, and again after Escape.
3. Clicks pass through the overlay on every monitor.
4. Text is sharp at 125% and 150%.
5. The hotkey dialog appears once, and the shortcut still works after a new login.
