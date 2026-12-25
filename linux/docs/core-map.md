# Where each Swift Core file went

The Swift files in `Sources/CloudglideCore`, which are in the history up to commit `6feb752`, were the spec. Modules below are in `linux/crates/cg-core/src`.

| Swift file | Rust | Notes |
|---|---|---|
| `Capabilities` | `capabilities` | |
| `CoordinateMapper` | `coordinates`, `held_input` | Also holds the frame hash. Latency summary: `models` |
| `DesktopRequest` | `desktop_request`, `desktop_request/{controls,keys,opening,scrolling,searching,steps,websites}`, `desktop_control` | Single shortcuts, by their purpose or their keys, find-in-page, one scroll by an amount, to an end or on from the last one, the last step to take back, one click on a label, one search on a website, one application or website to open, and what plays, the volume or the window in front (`DesktopExecutor::can` tells whether it is certain what that would change). `steps` finds several of them in one sentence. A label counts only if exactly one control has it (`controls`), and a name only if the desktop knows exactly one application by it (`DesktopExecutor::installed`). The other click and type commands are part of the unused local path below |
| `DragGesture` | `drag_gesture` | |
| `FileDrop` | `file_drop` | Sensitive paths are the Linux ones |
| `LiveObservation` | `live_observation` | |
| `MemoryStore` | `memory` | SQLite with FTS5 is compiled in. File mode 0600 in a 0700 folder |
| `Models` | `models` | |
| `OnboardingState` | `onboarding` | |
| `PointerGlide` | `pointer_glide` | |
| `PointerTrajectory` | `pointer_trajectory`, `pointer_trajectory/geometry`, `pointer_trajectory/route` | |
| `SafetyPolicy` | `safety`, `safety/apps`, `safety/fields`, `confirmation`, `voice_sleep` | App lists are the Linux ones: keyrings, polkit, terminals, settings, password managers |
| `SpeechVAD` | `vad` | |
| `StrokeTrajectory` | `stroke`, `key_chord` | |
| `TurnEngine` | `engine` and `engine/{turn,context,direct,ahead,follow,perform,progress,fence,proof,repeats,scrolling,undo,observer}`, `movement`, `ports`, `clock` | `direct` carries out a `desktop_request` without the model. `ahead` begins with an instruction while the user still speaks, `context` is what the model is told, and `progress` writes down how far an instruction got, so that "continue" can go on with it. `follow` waits for what the next action of an answer needs, such as a control that a click brings up. `proof` tells whether the last actions show their effect, so that the turn can end without the model. `scrolling` picks what scrolls and goes on until a text or the end is there; `undo` keeps the last steps and finds the opposite of each; `movement` tells from two pictures how far a view moved |
| `AppViewModel` in `CloudglideUI`: listening, sharing, consent, turns | `assistant`, `assistant/{hearing,ahead,cut_off,hold,parts,sharing,spoken,turns}` | One task owns the state. The interface sends orders and reads a view. What it shows in the settings is in `cg-app`, `setup` |

Without a Swift file: `routines` holds saved routines and the phrases for teaching them, `assistant/routines` teaches one, and `engine/turn/replay` does its steps again. `vocabulary` holds the user's own words, the phrases for teaching them, and how a transcript is put right with them; `assistant/vocabulary` learns them. `speech_cleanup` leaves out fillers and what the user took back while speaking. `memory/action_log` holds the history that the user can read: `assistant` adds what was heard, and `engine/log` what was done. `engine/watch` looks in the background for what the user wants to be told about, and `assistant/watching` tells them.

## Dropped

| Swift file | Why |
|---|---|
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
