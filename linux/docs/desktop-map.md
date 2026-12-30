# Swift desktop layer to Rust modules

`crates/cg-desktop` ports `Sources/CloudglideMacOS`, which is in the history up to commit `6feb752`. Each part reaches the desktop through a small trait, so its rules are tested without a desktop.

| Swift | Rust module | On Linux |
|---|---|---|
| `InputController`: actions | `executor`, `executor/{pointer,gestures,keyboard}` | |
| `InputController`: events | `input`, `input/{libei,virtual_input,keymap}` | libei through the RemoteDesktop portal, or the virtual devices of wlroots |
| `InstalledApplicationIndex`, `BrowserLauncher` | `apps`, `apps/{desktop_entry,system}` | `.desktop` files; web addresses go to the default browser, which is then brought to the front |
| `ScreenCaptureService` | `capture`, `capture/{picture,pipewire}` | ScreenCast portal and PipeWire |
| `AccessibilityService` | `accessibility`, `accessibility/outline` | AT-SPI2. Also tells what is selected in the field with the keyboard, for an experiment of `engine/follow`, and gives that field a new text, for one of `engine/replace` |
| `NSWorkspace` and the window list | `windows`, and one module there for each kind of compositor | See the table in `windows.rs` |
| `PermissionsManager` | `portal` | One consent for screen, pointer and keyboard, remembered until revoked where the portal can |
| `GlobalHotkeyManager` | `hotkeys` | `hotkeys/claims` asks Hyprland for the keys through `vicinae_hotkey_manager_v1`, because its portal never gives any. Elsewhere the GlobalShortcuts portal, or `skyplane-desktop press` and `release` over D-Bus. `hotkeys/keys` makes clean presses and releases of what each desktop reports |
| Giving the focus back after the bar | `windows` | A script that KWin runs once; elsewhere the window that was in front is activated again |
| Putting it together, in `AppViewModel` | `session`, `local` | `local` finds out what the desktop offers and opens everything at once; `session` is what the engine gets, and refuses when nothing is shared |
| `PhysicalInputMonitor` | `executor`: `user_takes_over` | Pointer only, see below |
| `AudioServices` | `cg-speech` | [speech-map.md](speech-map.md) |

New, with no Swift file before it: `media`, which tells players over MPRIS to pause or skip and sets the volume with `wpctl`; `executor/control`, which asks for that or for a change of the window in front; `paused`, the applications that `capture`, `executor`, `media` and `scripts` keep out of; and `scripts`, `scripts/{sandbox,hands,sight}`. See [Scripts](#scripts). `privacy` decides whether the model may see a screen now: whoever looks asks its `Guard`, and `paused` has the one rule for keeping out of a screen. `identity` is what each system calls Skyplane, and `grant` the user's consent.

## Scripts

The action `runScript` holds a short Luau program of the model, for what has to be quicker than the model. `session` runs it, since it needs both `capture` and `executor`.

- `sandbox` runs the code on a thread of its own, with the crate `mlua`. It keeps a short list of Luau's own functions and removes the rest, such as `require`, which reads files. A script gets 32 MB of memory. Machine code (`luau-jit`) is off, because the signed macOS app may not make any.
- `hands` answers what the script asks for. Before each look and each input it checks that the window which the model saw is still in front and that nothing asks for a secret, and it checks both again at least every 100 ms. A click has to be inside that window. Where the desktop does not tell a window's place (niri, labwc, Wayfire), no script runs. The windows are checked once more after the pointer has arrived, right before the button goes down. Where the desktop hides which window lies on top (COSMIC), a script does not click where any other window could be. Notifications and overlays are only known where the desktop reports them as windows, as KWin does. Elsewhere a click can meet one that appears over the window: GNOME draws them in the shell, Sway and Hyprland keep them apart from their windows, and on macOS only windows, menus and password prompts are read. A key that would need the user's yes is refused.
- `sight` finds colours, on the same small pictures that the model gets.

A script ends with its code, at its time limit (30 s unless the model sets one, 120 s at most), after 1000 clicks and key presses, or when the turn is stopped. Then it has no hands any more, and whatever is held down is released.

What the engine checks before each normal click, that the screen still looks as the model saw it, does not hold for a script: a game changes all the time.

## On macOS

The rules and traits are the same. These modules reach the system:

| Module | Through |
|---|---|
| `input/{layout,events,user}` | CGEvent. `user` notices the user's own keys, clicks and pointer, and stops the turn |
| `capture/screen_capture_kit` | ScreenCaptureKit, without Skyplane's own windows |
| `accessibility/ax` | The Accessibility API |
| `windows/{window_server,pointer}` | The window list and NSWorkspace |
| `apps/{bundle,system/macos}` | Application bundles and `open` |
| `local/mac` | Asks for both permissions and opens everything |
| `sounds/audio_queue` | Audio queues |

`tests/macos.rs` tries them on a real desktop.

## On Windows

| Module | Through |
|---|---|
| `input/send_input` | `SendInput`. Text goes as characters, shortcuts as the keys of the front window's layout |
| `input/hooks` | Low-level hooks: they follow the pointer, and notice the user's own keys and clicks, which stops the turn |
| `capture/graphics_capture` | Windows Graphics Capture. Skyplane's own windows ask to be left out, see `cg-ui`'s `shell/panels` |
| `accessibility/uia` | UI Automation |
| `windows/win32` | The window list, asked every 50 ms as on macOS (`windows/polling`) |
| `apps/system/windows` | What the Start menu has, from the Store or not |
| `local/win32` | Opens everything. Windows has no permission to ask for |
| `sounds/wasapi` | WASAPI |

Places are in pixels of the desktop here, not in points. When Windows shows its own desktop, for User Account Control or the lock screen, it counts as a system prompt: no picture and no input.

`tests/windows.rs` tries them on a real desktop.

Without a Swift file: `downloads` reads the user's folder for downloads, which a watch goes by while the window is covered.

## Differences from Swift

What follows about compositors is for Linux.


- A click needs the compositor's report that the pointer is on the target. Wayfire reports nothing, so there the pointer counts as being where it was sent.
- Characters are sent as text where the compositor takes it, and otherwise with keys of the current layout. On COSMIC, which loses letters that are sent as text, only what the layout lacks is. Text that neither can type is refused before the first key.
- The user takes over by moving the mouse. Wayland does not let Skyplane see the user's keys, so typing is not noticed. The Stop shortcut always works. On Hyprland, Skyplane reads the pointer before and after its focus command in one batch. The movement caused by that command is discounted. So is a leap to the middle of a window that has just taken the focus by itself, which is where Hyprland puts the pointer unless `cursor:persistent_warps` is on. What the user moved in the moment before such a leap (one reading, about 16 ms) is lost with it, and their next move counts again.
- Dropping files is not possible yet: on Wayland a drag starts only from a press on the application's own window. The model is told to use the file picker.
- No picture is taken while a password field has the keyboard, or while a password manager or a system prompt is in front. After one closes, Skyplane waits for a new picture. COSMIC shows its own dialog for the administrator's password as no window and does not tell of it, so there only the password field can be noticed.
- Nothing is captured once the compositor's reports of its windows have ended. Sharing again makes a new link.
- Pictures use shared memory and come at most 30 times a second. A still screen sends none, so then the last one counts as current.
- `WindowControl`, `SpotifyController`, `SpeculativePrewarmer` and the menu help of `AccessibilityService` are not ported.

## Tested

`cargo test -p cg-desktop` covers the rules, the key tables of real layouts, and the libei client and the claimed shortcuts against small compositors that speak the protocols. The KWin link, the media players and the shortcuts run on a private message bus (needs `dbus-daemon`).

Tried in headless sessions in containers, with the real compositors:

- Windows, focus, pointer and typing on KWin, GNOME, COSMIC, Sway, Hyprland, niri, labwc and Wayfire.
- Sharing from the consent to a typed command, with the desktop's own portal, on GNOME and KWin. On KWin the consent was given beforehand.
- Not tried: pictures on niri, whose portal needs a graphics card.

The outline and the password focus were tried with a GTK window.

## Only on a real session

Most of these were written for Plasma. GNOME and COSMIC need the same look.

1. The consent dialog appears once, and not again after a restart.
2. The KWin scripts load and report windows, the front window and the pointer.
3. KWin gives libei a pointer and a keyboard. Clicks land where they should at 125% and 150%, and on a second monitor.
4. Typing in the user's layout, with accents, in Wayland and XWayland windows.
5. Skyplane's own windows stay out of the pictures (`excludeFromCapture`, Plasma 6.6 and later).
6. The outline has the right places in Qt, GTK, Firefox and Chromium windows, and a password field in each blocks the picture.
7. The four shortcuts work and can be changed in the desktop's settings, or on Hyprland in Skyplane's.
8. After the text field closes, the keyboard goes back to the window the user was in.
