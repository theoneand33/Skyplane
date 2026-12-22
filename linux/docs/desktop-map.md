# Swift desktop layer to Rust modules

`crates/cg-desktop` ports `Sources/CloudglideMacOS`. Each part reaches the desktop through a small trait, so its rules are tested without Plasma.

| Swift | Rust module | On Plasma |
|---|---|---|
| `InputController`: actions | `executor`, `executor/{pointer,gestures,keyboard}` | |
| `InputController`: events | `input`, `input/libei`, `input/keymap` | libei through the RemoteDesktop portal |
| `InstalledApplicationIndex`, `BrowserLauncher` | `apps`, `apps/{entry,system}` | `.desktop` files; web addresses go to the default browser |
| `ScreenCaptureService` | `capture`, `capture/{picture,pipewire}` | ScreenCast portal and PipeWire |
| `AccessibilityService` | `accessibility`, `accessibility/outline` | AT-SPI2 |
| `NSWorkspace` and the window list | `windows`, `windows/kwin`, `windows/*.js` | A script inside KWin that calls back over D-Bus |
| `PermissionsManager` | `portal` | One consent for screen, pointer and keyboard, remembered until revoked |
| `GlobalHotkeyManager` | `hotkeys` | GlobalShortcuts portal |
| Giving the focus back after the bar | `windows/return-focus.js` | A script that KWin runs once |
| Putting it together, in `AppViewModel` | `session`, `plasma` | `plasma` opens everything at once; `session` is what the engine gets, and refuses when nothing is shared |
| `PhysicalInputMonitor` | `executor`: `user_takes_over` | Pointer only, see below |
| `AudioServices` | `cg-speech` | [speech-map.md](speech-map.md) |

## Differences from Swift

- A click needs KWin's report that the pointer is on the target.
- Characters are typed with keys of the current layout, or as text where the compositor takes it. Text the layout cannot type is refused before the first key.
- The user takes over by moving the mouse. Wayland does not let Cloudglide see the user's keys, so typing is not noticed. The Stop shortcut always works.
- Dropping files is not possible yet: on Wayland a drag starts only from a press on the application's own window. The model is told to use the file picker.
- No picture is taken while a password field has the keyboard, or while a password manager or a system prompt is in front. After one closes, Cloudglide waits for a new picture.
- Pictures use shared memory and come at most ten times a second. A still screen sends none, so then the last one counts as current.
- `WindowControl`, `SpotifyController`, `SpeculativePrewarmer` and the menu help of `AccessibilityService` are not ported.

## Tested

`cargo test -p cg-desktop` covers the rules, the key tables of real layouts, and the libei client against a small compositor that speaks the protocol. `--include-ignored` adds the KWin link on a private message bus (needs `dbus-daemon`).

Tried by hand in a private session without Plasma: pictures through the ScreenCast portal of `sway`, the outline of a GTK window, and password focus. The KWin scripts ran against a mock `workspace`.

## Only on a real Plasma session

1. The consent dialog appears once, and not again after a restart.
2. The KWin scripts load and report windows, the front window and the pointer.
3. KWin gives libei a pointer and a keyboard. Clicks land where they should at 125% and 150%, and on a second monitor.
4. Typing in the user's layout, with accents, in Wayland and XWayland windows.
5. Cloudglide's own windows stay out of the pictures (`excludeFromCapture`, Plasma 6.6 and later).
6. The outline has the right places in Qt, GTK, Firefox and Chromium windows, and a password field in each blocks the picture.
7. The three shortcuts work and can be changed in System Settings.
8. After the text field closes, the keyboard goes back to the window the user was in.
