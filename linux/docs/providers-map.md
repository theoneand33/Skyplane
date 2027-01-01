# Swift providers to Rust modules

`Sources/CloudglideProviders` is ported by `crates/cg-providers`. The `skyplane-desktop` command in `crates/cg-app` asks one question, lists the providers and stores keys.

| Swift | Rust module | Notes |
|---|---|---|
| `DecisionPrompt`: the prompt | `prompt`, `prompt/instructions.md` | `prompt/controls` has what differs between the systems |
| None | `prompt/changes` | What changed in the list of controls since the message before, and which controls are certain to be the same. See [performance.md](performance.md#only-the-changed-controls) |
| None | `prompt/known` | The controls that a conversation was told last, and the ids by which the model can name them. `decision` turns an id into the place on the newest list. `SKYPLANE_DESKTOP_TREE_CHANGES=0` turns both off |
| None | `prompt/writing.md` | The built-in Humanizer: how to word a text for the user |
| `DecisionPrompt`: decisions, `StreamingDecisionParser` | `decision`, `decision/stream` | |
| `DecisionPrompt`: `CancellableProcess` | `cli/process` | A process group on Linux and macOS, and a job on Windows. There it also finds the program behind the `.cmd` file of npm, which takes no line breaks |
| `ClaudeSubscriptionProvider` | `cli`, `cli/claude`, `cli/json_lines` | |
| `CodexAppServerProvider`, `CodexSubscriptionProvider` | `cli`, `cli/codex`, `cli/rpc` | |
| `ACPProvider` | `cli`, `cli/acp`, `cli/rpc` | |
| `DirectAPIProviders`, `OpenAICompatibleProvider`, `OpenCodeGoProvider` | `api`, `api/service`, `api/transport` | One provider with a `Service` for each company |
| `APIKeyKeychainStore` | `keys`, and the interface in `cg-core`: `keys` | The Keychain on macOS, Secret Service (KWallet, GNOME Keyring) on Linux, Credential Manager on Windows |
| Choosing a provider, in `AppViewModel` | `registry` | It also adds the user's own agent and stores keys, each only once it works |
| Signing in, in `AppViewModel` | `cli/subscription`, which has the id, name and command of every agent | OpenCode asks in a terminal, the others open the browser |
| None | `skydive` | OpenAI's Skydive over WebRTC. One session for each turn. Its commands become the engine's actions in `skydive/commands` |
| `STTProviders`, `VoiceModelDownloader` | `cg-speech` | |

## Differences from Swift

- Claude's process stays when a question is stopped. A long conversation gets its new process after an answer, not before the next question.
- The places of the controls are given in the picture's own pixels, and the model leaves out unused keys.
- Codex runs only as `codex app-server`. The `codex exec` fallback is dropped.
- Codex gets its settings with each thread instead of on the command line. A flag its version does not know makes it quit, and `mcp_servers={}` leaves the user's own servers running. Each server is now switched off by name. Codex still adds the user's global `AGENTS.md`; it has no setting against that.
- A Codex notice with `willRetry` does not end the turn, and a turn with the status `failed` is an error.
- Instead of Claude's one-shot fallback, a question is asked once more in a new process. This happens only if the old process was warm and had not answered anything yet.
- Every agent works in its own empty private folder. A request it makes that Skyplane does not know is refused.
- A key chord with an unknown modifier rejects the action.
- The API services share one set of error messages. An error never contains the text of an answer.
- A paid API service is never chosen by itself. Without a subscription the user must pick one.
