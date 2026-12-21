# Linux port plan: Cloudglide on KDE Plasma 6 (Wayland)

Research only. No port code has been written, and nothing was compiled on Linux.
Based on upstream `e841be7` (version 0.7.0). Web facts were checked on 2026-12-22.

"Unverified" means nobody has confirmed the point yet, either by running it or from a source. Line counts come from `wc -l`. Sizes for new code are estimates.

How the code was read: the turn engine's interfaces, screen capture, input, audio, speech, hotkey, permission and safety code were read directly. `AccessibleDesktop`, `WindowControl`, `SpotifyController`, `BrowserLauncher`, `InstalledApplicationIndex`, the UI and app files, some providers and the tests were read by outline and search, not line by line.

## License

**MIT**, copyright 2026 Santiago Gaviria (zqkra). It allows use, copying, modification and redistribution. The one condition: the copyright and permission notice must stay in all copies, so keep `LICENSE` in the fork and in every package.

- The speech engine, transcribe.cpp, is also MIT.
- The default speech model, Cohere Transcribe 2 Nano, is listed as Apache-2.0 on its [transcribe.cpp page](https://github.com/handy-computer/transcribe.cpp/blob/main/docs/models/cohere-transcribe-2.0-nano.md). Licenses for the other three models: unverified.

## Summary

- **About half of the app can be kept.** The shipped product is 34,218 lines of Swift. The assistant's logic and its model providers are 16,007 lines (47%) and mostly platform-neutral. The other 18,211 lines (53%) are macOS code and need Linux replacements.
- **The split already exists in the code.** The turn engine reaches the model, screen, desktop and speech output only through interfaces in `TurnEngine.swift`.
- **Speech recognition is not a blocker.** The same engine and model files have an official Linux build for CPU and Vulkan.
- **The hardest piece is reading and controlling other apps**: the accessibility tree, on-screen positions, and proof that a click landed.
- **Recommendation:** keep the Swift core as a background process and write a new KDE desktop program in C++/Qt (approach C).

### Line counts

| Part | Files | Lines | Status |
|---|---:|---:|---|
| `CloudglideCore` | 22 | 10,561 | Mostly neutral |
| `CloudglideProviders` | 10 | 5,446 | Mostly neutral, small Apple-specific spots |
| `CloudglideMacOS` | 15 | 10,705 | macOS only |
| `CloudglideUI` | 8 | 6,141 | macOS only; `AppViewModel` has reusable logic |
| `CloudglideApp` | 3 | 1,365 | macOS only |
| **Shipped product** | **58** | **34,218** | **47% mostly neutral, 53% bound** |
| Tests | – | 11,025 | 5,010 lines are in files that do not import the macOS module |
| `CloudglideSpeculationBench` | 1 | 411 | macOS only, skip |
| Swift scripts | 6 | 2,223 | macOS probes, except `RevylDecision.swift` |

About 3,600 of the bound lines can be left out of a first version. `WindowControl`, `SpotifyController` and most of `BrowserLauncher` belong to an older local-command path. A search found no live call into them, apart from browser tracking at launch.

## Inventory table

Difficulty: **easy** (known library, little code), **medium** (known method, real work), **hard** (several parts must agree, or behavior varies by app), **blocked** (no route for an ordinary app).

### macOS-bound pieces

| # | Piece and files | What it does | Linux equivalent on KDE Wayland | Difficulty | What Wayland makes hard |
|---:|---|---|---|---|---|
| 1 | Floating bar: `FloatingIslandView`, `ComposerField`, panel code in `OverlayWindows`, `LiquidGlassHelpers` | Always-on-top bar on all desktops; draggable, snaps, takes the keyboard only for typing | Qt/QML with [layer-shell-qt](https://wayland.app/protocols/wlr-layer-shell-unstable-v1) | Medium | An app cannot place normal windows itself. A layer-shell surface can be anchored with margins, so dragging means changing margins |
| 2 | Drawing overlay and fake cursor: `OverlayWindows`, `SpatialInk` | Full-screen, click-through drawings, answer cards, animated pointer | Layer-shell overlay with an empty input region, one per monitor, drawn in QML | Medium | The system cursor cannot be hidden over other apps. Draw a ring around the real cursor instead |
| 3 | Metal shader: `ListeningForm` | Small animated listening mark; already has a non-Metal fallback | Port the fallback to QML; optional Qt shader later | Easy | Nothing |
| 4 | UI state: `AppViewModel` | Connects engine, audio, providers, settings, onboarding | Move the logic into the background process; rebuild screens in QML | Medium | Nothing, but it is 2,276 lines tied to Apple frameworks |
| 5 | Menu bar, Dock toggle, app start: `CloudglideCLI` | Status menu, windows, command line | `KStatusNotifierItem`; keep the command line in Swift | Easy | Nothing |
| 6 | Speech recognition: `STTProviders` | Runs GGUF models through the `CTranscribe` C API | [transcribe.cpp 0.6.0 Linux build](https://github.com/handy-computer/transcribe.cpp), same API and models | Easy | Nothing. AVFoundation is used only to read audio files |
| 7 | Microphone: `AudioServices` | 16 kHz mono audio into a bounded queue, with device-change retries | PipeWire capture stream | Medium | Nothing |
| 8 | Sound cues: `SoundFeedback` | Generates short tones | Reuse the recipes, play through PipeWire or Qt Multimedia | Easy | Nothing |
| 9 | Spoken replies (TTS) | **Not in the product.** Only an empty output exists; replies are shown as text | Optional: Speech Dispatcher or Piper behind `SpeechOutputSink` | Easy | Nothing |
| 10 | Screen capture: `ScreenCaptureService` | About 10 frames/s, keeps the latest, JPEG up to 1,440 px wide, hides own windows, checks focus before and after | [ScreenCast portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html) plus PipeWire | Medium | Needs consent. Hiding our own windows depends on the Plasma version (see limits) |
| 11 | Mouse and keyboard: `InputController` | Clicks, drags, scrolls, types; confirms the pointer arrived; aborts if focus changes | [RemoteDesktop portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html) with libei; cursor position from stream metadata or a KWin script | Hard | No direct cursor read, layout-dependent keycodes, consent |
| 12 | User takes over: `PhysicalInputMonitor` | Any real mouse or key press stops the task | Stop shortcut, plus comparing real and expected cursor position | **Blocked** as written; the substitute is medium | Apps cannot watch global input or tell real events from synthetic ones |
| 13 | Accessibility summary: `AccessibilityService` | Lists up to 65 elements of the front app; detects password fields | AT-SPI2, plus KWin window geometry | Hard | Positions are relative to the window. Coverage varies by app |
| 14 | Accessibility actions: `AccessibleDesktop` | Finds, presses and verifies controls; find-in-page; shortcuts | AT-SPI2 actions and text interfaces | Hard | No system-wide "what is at this point". Find the window through KWin first, then ask that app |
| 15 | Window control: `WindowControl` | Close/minimize with checks (unused path) | KWin scripting | Easy | Nothing; skip at first |
| 16 | Dragging files: `FileDragSource` | Starts a real file drag from under the pointer | Our own small surface starts a Wayland drag after a synthetic press | Hard | A drag must start from a press on our own surface. Synthetic press being accepted: unverified. Use file pickers first |
| 17 | App launching: `InstalledApplicationIndex`, `BrowserLauncher`, `ApplicationTermination` | Finds, opens and quits apps; picks a browser | `.desktop` files, `KIO::ApplicationLauncherJob`, `xdg-settings` | Easy | Focusing needs an activation token or KWin script |
| 18 | Spotify: `SpotifyController` | Controls Spotify (unused path) | MPRIS over D-Bus | Easy | Nothing; skip at first |
| 19 | Prewarming: `SpeculativePrewarmer` | Prepares likely apps while the user speaks | Same idea over the new app index | Easy | Nothing; skip at first |
| 20 | Hotkeys: `GlobalHotkeyManager` | Ctrl+Space for voice, Cmd+Shift+J for text | KGlobalAccel, or the [GlobalShortcuts portal](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.GlobalShortcuts.html) | Easy | The user's existing binding wins. The KDE portal [opens System Settings](https://lxr.kde.org/source/plasma/xdg-desktop-portal-kde/src/globalshortcuts.cpp) when binding |
| 21 | Key storage: Keychain code in `OpenAICompatibleProvider` | Saves, loads and deletes API keys | Secret Service through libsecret, backed by KWallet | Easy | Nothing |
| 22 | Permissions: `PermissionsManager` | Checks screen, accessibility and microphone access | Portal dialogs, plus an accessibility-enabled check | Medium | Consent is per session unless a restore token is saved |
| 23 | Updates: `ReleaseUpdater`, `DiskImageInstall`, asset name in `ReleaseUpdate` | Downloads, verifies and swaps the app from a DMG | Package updates | Easy | Nothing. Remove the updater on Linux |
| 24 | Packaging: `build-app.sh`, `build-dmg.sh`, `verify-release.sh`, `icon.sh`, entitlements, `macos.yml` | App bundle, signing, notarizing, DMG, CI | CMake plus SwiftPM, RPM first, `.desktop` file, Linux CI | Medium | A Flatpak sandbox restricts KWin scripting and starting provider CLIs, so not first |
| 25 | Notifications, sign-in window | `osascript` notifications; opens Terminal for one provider's sign-in | `KNotification`; open the default terminal | Easy | Nothing |
| 26 | Test probes: `ControlFixture`, `ControlProbe`, `MeasureFixture`, `RelaunchProbe`, `DragDropProbe`, `build-control-probes.sh`, `run-control-probe.py`, drag-drop scripts, speculation bench | Checks real control on a Mac | New probes against `kwin_wayland --virtual` | Medium | Can run headless; [kwin-mcp](https://github.com/isac322/kwin-mcp) already does this |

**Not present in Cloudglide:** login items, launch agents, Sparkle, CoreML and Neural Engine use. Nothing to port. Autostart on Linux would be a new, optional `.desktop` file.

### Platform-neutral files

**Core, no change expected beyond compile fixes:** `Capabilities`, `CoordinateMapper`, `DirectedDesktopRequest`, `DragGesture`, `LocalIntent`, `Models`, `MusicRequest`, `PointerGlide`, `PointerTrajectory`, `SemanticVersion`, `SpeechVAD`, `StrokeTrajectory`, `TurnEngine`, `WindowRequest`.

**Core, small edits:**

| File | Edit |
|---|---|
| `MemoryStore` | SQLite needs a system-library module on Linux |
| `ReleaseUpdate` | Replace Apple logging; DMG name |
| `SafetyPolicy`, `DesktopRequest`, `LiveObservation`, `FileDrop` | Add Linux app IDs and sensitive paths |
| `SpeculativeIntent`, `OnboardingState` | Mac app names and wording |

**Providers, small edits in most files:** `ACPProvider`, `ClaudeSubscriptionProvider`, `CodexAppServerProvider`, `CodexSubscriptionProvider`, `DecisionPrompt`, `DirectAPIProviders`, `OpenAICompatibleProvider`, `OpenCodeGoProvider`, `STTProviders`, `VoiceModelDownloader`.

`RevylDecision.swift` and `verify-revyl.py` form a separate decision check. The Swift file uses only Core and Providers. They are not needed for the port.

> **Safety gap to close before any input control:** the blocklists are mostly Mac bundle IDs. On Linux they would silently miss KWallet, the polkit password prompt, Konsole and System Settings. These need Linux IDs and tests first.

### Swift on Linux, by dependency

Swift 6.4 is [released](https://www.swift.org/blog/swift-6.4-released/), with official Linux toolchains for [Fedora 41+, Ubuntu 22.04+ and Debian 12+](https://docs.swift.org/latest/documentation/swiftlinux/). The repo has no `Package.resolved`; `CTranscribe` is its only external package.

| Dependency | On Linux | Replacement |
|---|---|---|
| `CTranscribe` xcframework | No, Apple binary | Official Linux library with a module map |
| Foundation | Yes | Networking needs `import FoundationNetworking`. Matching regex and text-folding behavior: unverified |
| SQLite3 | Library yes, Swift module no | Small system-library target |
| `os` logging and locks | No | swift-log, and a small lock wrapper |
| CryptoKit | No | swift-crypto |
| Security (Keychain) | No | libsecret |
| Darwin | No | Glibc. `F_SETNOSIGPIPE` does not exist, so broken pipes need separate handling |
| AVFoundation | No | A WAV reader, or drop file input |
| SwiftUI, AppKit, Metal, ScreenCaptureKit, Carbon, CoreAudio | No | New desktop code |

Whether Core and Providers compile after these edits is **unverified**. That is the first thing to test.

### Speech speed without a discrete GPU

Published times for the default model (Q8_0) on an AMD Ryzen 7 PRO 4750U, a laptop chip with integrated graphics:

| Clip | Vulkan | CPU |
|---|---:|---:|
| 11 seconds | 338 ms | 528 ms |
| 35 seconds | 1.17 s | 2.08 s |

Usable, but slower than the roughly 40 ms upstream reports on an M4. The app also re-transcribes about every 950 ms while you speak, which will cost battery, so previews should run less often on Linux. Noah's laptop: unverified.

## Wayland limits

**Blocked for an ordinary app**

1. **Watching all mouse and keyboard input.** The Mac app stops the moment you touch anything. On Wayland, use a stop shortcut and detect mouse takeover by comparing the cursor with where we put it. **Typing during a task will not stop it.** Reading `/dev/input` or claiming the screen reader's KWin interface would work around this, but both expose every keystroke. Do not use them.
2. **Marking synthetic events** so they can be told apart from real ones.
3. **Hiding the system cursor** over other apps.

**Possible, with conditions**

4. **Consent.** One combined screen-and-input session shows a dialog. A saved single-use token can restore it later, so it is not asked per frame. KDE fixed restoring after a reboot in Plasma 6.1.1 ([bug 480235](https://bugs.kde.org/show_bug.cgi?id=480235)).
5. **Our own windows in screenshots.** Plasma 6.6 added support for hiding the requesting app's windows, and 6.7 extended it. Whether it covers layer-shell windows from a normal installed app is unverified. Fallback: hide the overlay briefly while taking a frame.
6. **Cursor position and front window.** Available from [KWin scripting](https://develop.kde.org/docs/plasma/kwin/api/), which ties the port to KDE.
7. **Element positions.** AT-SPI gives window-relative positions. Adding the window's origin from KWin fixes this; kwin-mcp uses this method.
8. **Apps missing from the accessibility tree.** Accessibility must be on before an app starts. Already-open Qt, Firefox and Chromium apps [need a restart](https://github.com/microsoft/Hybrid-Computer-Use/blob/main/docs/MCP.md). Chromium and Electron also need a [specific first request](https://github.com/trycua/cua/issues/4768) before they show content. Turn accessibility on at login.
9. **Typing any character.** Newer libei and KWin support direct text; the first Plasma release with it is probably 6.7, unverified. Older versions need layout keycodes or clipboard paste.
10. **Other desktops.** GNOME and Sway would each need their own window and cursor code. Out of scope.

## Approaches

### A. One Swift app with a Linux UI

Keep Core and Providers. Write the desktop layer in Swift against C libraries, with a Swift UI toolkit or Qt through C++ interop.

- **Carries over:** about 16,000 lines, plus the neutral tests.
- **Rewritten:** all desktop code and UI.
- **Risks:** Swift UI options on Linux are weak. SwiftCrossUI's GTK backend is unfinished and Qt Bridge for Swift is paused. No layer-shell support was found in either. PipeWire and libei callbacks must also be fitted to Swift 6 concurrency rules.
- **Size:** about 8,000–11,000 new lines.
- **Order:** compile core → text → speech → capture → input → UI.

### B. Full rewrite in Rust with a Qt/QML UI

- **Carries over:** the design, prompt, model format, test cases and transcribe.cpp, which has Rust bindings. No Swift code.
- **Rewritten:** everything, including the 2,396-line turn engine, 724-line safety policy and 1,244-line pointer path code.
- **Risks:** subtle safety and cancellation behavior gets lost. Upstream is moving fast, and every upstream fix would have to be ported by hand.
- **Size:** about 18,000–25,000 new lines, plus tests.
- **Order:** model call → turn engine → speech → capture → input → UI.

### C. Swift core process plus a KDE desktop program (recommended)

Two programs that talk over a private pipe, with no network port:

- **`cloudglide-core` (Swift):** turn engine, safety, memory, providers and speech recognition. Runs headless and in CI.
- **`cloudglide-desktop` (C++/Qt 6):** bar, overlay, tray, hotkeys, microphone, screen, input and accessibility. It starts the core as a child process.

The core calls the desktop through Swift adapters for the existing interfaces. The core plans a full pointer path, and the desktop program plays it back, so pipe delay does not affect smoothness.

- **Carries over:** about 16,000 lines, the neutral tests, and logic from `AppViewModel`. Upstream fixes to the core can still be merged.
- **Rewritten:** desktop code and UI, in the language KDE's own libraries use.
- **Risks:** the core may need more Linux fixes than expected. Two languages and a message format must be maintained. Stop and cancel must work across both processes, including if one crashes.
- **Size:** about 7,000–10,000 new C++/QML lines and 1,000–2,000 changed or new Swift lines.
- **Order:** below.

## Order of work

For approach C. Each step ends in something that can be checked.

| Step | Build | Done when |
|---:|---|---|
| 0 | **Compile gate:** Core and Providers on Linux | Neutral tests pass in a Linux container. If this needs deep rewrites, stop and reconsider B |
| 1 | **Text in, model answer out**, from the command line | One question is answered through Noah's chosen provider |
| 2 | **Desktop shell:** tray, bar, text box, hotkey, stop shortcut, key storage | A question typed in the bar shows an answer |
| 3 | **Speech:** microphone, voice detection, transcription | Ctrl+Space, speak, get an answer; speed measured on the laptop |
| 4 | **Screen capture and drawings**, with Linux app blocklists | "What is this on my screen?" works, and no frame is sent while a blocked app is in front. **First useful version** |
| 5 | **Input control:** click, scroll, type, mouse-takeover stop, password-field check, Linux prompt | Test tasks pass, and stop releases every held key and button |
| 6 | **Full accessibility:** element list, positions, actions, verification | Works in a Qt, a GTK, a Firefox and an Electron app |
| 7 | **Finish:** RPM, onboarding, multi-monitor and scaling checks, file drag | Clean install works on Noah's laptop |

The Linux blocklists in step 4 and the password-field check in step 5 must not be postponed. Steps 0 and 1 need no desktop. Later steps can use a virtual KWin session for automated tests, but consent dialogs, speed and feel need Noah's laptop.

## Recommendation

**Approach C: keep the Swift core as a separate process and write a new KDE desktop program in C++/Qt.**

The one reason: the code is already divided at that line, so the tested turn and safety logic can stay while only the part that must be rewritten anyway is rewritten.

## Open questions for Noah

1. **Which Plasma version and distro?** Run `plasmashell --version`. Plasma 6.6 or later is preferred, for keeping our own windows out of screenshots.
2. **Which laptop CPU, and how much RAM?** This decides the default speech model.
3. **Is it acceptable that typing does not stop a running task?** A stop shortcut and mouse movement would. This is the main behavior lost from the Mac version.
4. **Which stop shortcut?** Plain Escape would be taken away from other apps while a task runs.
5. **Which model provider first?** A Codex or Claude subscription, an API key, or another one.
6. **Is a KDE-only version fine?** The plan assumes yes.
7. **Should replies be spoken aloud?** The Mac app does not do this, so it would be a new feature.
8. **Is step 4 enough for a first release?** It can listen, see and point, but not click.
9. **May step 0 run on the server?** It needs a Swift toolchain or container image, which this run was told not to install.
