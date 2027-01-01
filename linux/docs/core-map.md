# Where each Swift Core file went

The Swift files in `Sources/CloudglideCore`, which are in the history up to commit `6feb752`, were the spec. Modules below are in `linux/crates/cg-core/src`.

| Swift file | Rust | Notes |
|---|---|---|
| `Capabilities` | `capabilities` | |
| `CoordinateMapper` | `coordinates`, `held_input` | Also holds the frame hash |
| `DesktopRequest` | `desktop_request`, `desktop_request/{controls,keys,opening,scrolling,searching,steps,websites}`, `desktop_control` | Single shortcuts, by their purpose or their keys, find-in-page, one scroll by an amount, to an end or on from the last one, the last step to take back, one click on a label, one search on a website, one application or website to open, and what plays, the volume or the window in front (`DesktopExecutor::can` tells whether it is certain what that would change). `steps` finds several of them in one sentence. A label counts only if exactly one control has it (`controls`), and a name only if the desktop knows exactly one application by it (`DesktopExecutor::installed`). The other click and type commands are part of the unused local path below |
| `DragGesture` | `drag_gesture` | |
| `LiveObservation` | `live_observation` | |
| `MemoryStore` | `memory` | SQLite with FTS5 is compiled in. File mode 0600 in a 0700 folder |
| `Models` | `models` | |
| `OnboardingState` | `onboarding` | |
| `PointerGlide` | `pointer_glide` | |
| `PointerTrajectory` | `pointer_trajectory`, `pointer_trajectory/geometry`, `pointer_trajectory/route` | |
| `SafetyPolicy` | `safety` (functions, as there is nothing to configure), `safety/apps`, `safety/fields`, `confirmation`, `voice_sleep` | App lists are the Linux ones: keyrings, polkit, terminals, settings, password managers |
| `SpeechVAD` | `vad` | |
| `StrokeTrajectory` | `stroke`, `key_chord` | |
| `TurnEngine` | `engine` and `engine/{turn,turn/acting,turn/budget,context,direct,ahead,follow,replace,perform,progress,fence,proof,repeats,scrolling,undo,observer}`, `movement`, `ports`, `clock` | `direct` carries out a `desktop_request` without the model. `turn/acting` carries out the actions of one decision, and `turn/budget` counts steps, waits and rounds that lead nowhere. `ahead` opens what the first step of a sentence names while the user still speaks, `context` is what the model is told, and `progress` writes down how far an instruction got, so that "continue" can go on with it. `follow` waits for what the next action of an answer needs, such as a control that a click brings up. `replace` gives a field its new text without the keyboard, and its old one back for "undo that". `proof` tells whether the last actions show their effect, so that the turn can end without the model. `scrolling` picks what scrolls and goes on until a text or the end is there; `undo` keeps the last steps and finds the opposite of each; `movement` tells from two pictures how far a view moved |
| `AppViewModel` in `CloudglideUI`: listening, sharing, consent, turns | `assistant`, `assistant/{hearing,ahead,cut_off,hold,parts,sharing,turns}` | One task owns the state. The interface sends orders and reads a view. What it shows in the settings is in `cg-app`, `setup` |

Without a Swift file: `phrases` knows every phrase that means something to Skyplane itself, one module for each kind, and `phrases::means_something` is the one answer to whether a name is taken. `secrets` recognises keys and tokens, so that none is written down, and `keys` is where API keys are kept and whose they are. `routines` holds saved routines, `assistant/routines` teaches one, and `engine/turn/replay` does its steps again: `direct` does those that only open something, and the model all others. `vocabulary` holds the user's own words, and how a transcript is put right with them; `assistant/vocabulary` learns them. `speech_cleanup` leaves out fillers and what the user took back while speaking. `memory/action_log` holds the history that the user can read: `assistant` adds what was heard, and `engine/log` what was done. `engine/watch` looks in the background for what the user wants to be told about, and `assistant/watching` tells them.

## Dropped

| Swift file | Why |
|---|---|
| `FileDrop` | No system lets Skyplane drop files yet. The parser of the model's answers refuses `filePaths`, so that a drop never becomes an ordinary drag |
| `DirectedDesktopRequest`, `LocalIntent`, `MusicRequest`, `WindowRequest` | The older local-command path. The shipped Mac app sends these requests to the model instead. `desktop_request/controls` has some of them again |
| `SpeculativeIntent` | Prepares likely apps while the user still speaks. `engine/ahead` opens them instead, once the second step of the sentence has begun |
| `ReleaseUpdate`, `SemanticVersion` | The self-updater. It is in `cg-app`: `updates` and `setup/updates` |

## Differences from Swift

- Each turn has a cancellation token instead of an epoch number. Nothing from a cancelled turn reaches the UI.
- `cmd` in a model's key chord means Ctrl.
- There is no speech output interface. Replies are events, as the Mac app also only shows them as text.
- An expired frame ends the turn for a streamed action too.
- Another model needs consent of its own to see the screen, unless the user chose to share always. Listening goes on.
- Interrupting while nothing runs leaves the task as it is.
- While a routine is taught, `engine/record` keeps what exactly a turn did. `routines/recorded` is the form in which that is saved, and decides what of it may be.
- When a routine has run, `engine/dry_run` compares its recorded actions with what the model did. `dry_run/plan` holds the rules for what may be done without the model, and `dry_run/lasting` the words for sending, deleting, paying and signing out. `memory/dry_runs` keeps the results, which `skyplane-desktop dry-run` prints.
