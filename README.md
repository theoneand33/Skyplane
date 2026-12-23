<p align="left">
  <img src="assets/icon.svg" width="64" height="64" alt="Skyplane">
</p>

# Skyplane

A desktop assistant for macOS on Apple Silicon and for Linux with Wayland. Control your computer by voice or text with the AI subscriptions you already pay for. It is one program in Rust. Speech is recognized on your computer, unless you choose a speech service. For Linux, see [`linux/README.md`](linux/README.md).

## Installation on macOS

1. Open the latest run of [the macOS workflow](https://github.com/theoneand33/Skyplane/actions/workflows/macos.yml) and take the disk image from **Artifacts**, which needs a GitHub account. Or [build it](#building-from-source).
2. Open the disk image and drag **Skyplane.app** into **Applications**. To replace an older copy, quit it first. Disk images from the workflow are not notarized: allow the first start in System Settings, Privacy & Security.
3. Launch Skyplane and complete the setup.
   - **Agent:** Use a detected subscription or choose **Configure manually** to connect an API key or local ACP agent.
   - **Permissions:** macOS asks for Screen Recording and Accessibility the first time you share the screen, and for the microphone the first time you talk. Open Skyplane again after you allow Screen Recording.
   - **Voice:** Download **Cohere Transcribe 2 Nano** (default), pick another local model, or use a [speech service](#speech-services) with your own API key.

Skyplane has no Dock icon. Its menu bar icon brings the bar back, and so does opening the app again.

Nothing is taken over from Cloudglide: settings, memory, voice models and API keys start over. There are no automatic updates.

## Connect an agent

Open **Settings → Agent** or choose **Configure manually** during setup.

### Subscriptions

Skyplane uses your signed-in CLI. Credentials stay with that tool.

- **Claude** via Claude Code
- **ChatGPT** via Codex
- **OpenCode**, **Antigravity**, **Cursor** and **Devin** via ACP
- **Custom ACP** for another signed-in local agent

### API keys

- **OpenRouter**
- **OpenCode Go** with a subscription key
- **OpenAI API**
- **Claude API** from Anthropic
- **Gemini API** from Google

#### OpenRouter, Anthropic and Gemini

Open **Settings → Agent**, find your provider, paste its API key and choose **Connect**. After the access check, Skyplane saves the key in the system's keychain. Choose a model from that row to switch agents. **Remove** deletes that provider's saved key. Each connection uses its own Keychain entry.

These APIs can charge for use separately from a chat subscription. A successful key check does not guarantee access to every model. For a visual task, the selected provider receives a screenshot and context. OpenRouter may route the request to another model host.

#### OpenCode Go

Open **Settings → Agent → OpenCode Go** or **Configure manually** in setup. Paste the API key from the workspace with your [Go subscription](https://opencode.ai/docs/console/go/) and choose **Connect**. Skyplane verifies access using the Go usage endpoint before saving the key in the system's keychain. The check sends no screenshot. Choose a vision model from the menu or leave Kimi K3 selected. **Remove** deletes the saved key. Access and quotas depend on the workspace. Check its **Use balance** setting if you want to avoid charges beyond the included allowance.

The integration uses the Go chat endpoint, identifies Skyplane and keeps a session identifier for each task. Screen-based requests send the selected display and context to the provider. Local commands can run without a model request.

Open the composer with `Command + Shift + J`, or right-click the bar to open **Settings**. The bar can be dragged anywhere on the screen and snaps to the middle. With **Settings → General → Minimal mode** it shows only its mark until you point at it.

## Controls & Shortcuts

| Action | Shortcut or Command |
|---|---|
| Talk | Hold `Control + Space` while you speak: letting go sends it and closes the microphone |
| Keep listening | Tap `Control + Space` or click the mic button. Tap again to stop |
| Type | `Command + Shift + J` or click the bar |
| Stop or interrupt | `Control + Option + Space`, any key, move the mouse, or speak again |
| Turn off voice mode | `"stop listening"`, `"turn off"`, `"apágate"`, `"deja de escuchar"` |
| Find on page | `"find X on this page"`, `"busca la palabra X en esta página"` |
| Smooth zoom | `"zoom in"`, `"zoom out"`, `"acerca"`, `"aleja"` |
| Tabs & navigation | `"new tab"`, `"close tab"`, `"reload"`, `"go back"`, `"save"`, `"undo"`, `"copy"` |

Skyplane begins while you are still talking: it opens Firefox at "open Firefox and search for", and asks the model when you pause. If you go on, that answer is thrown away. This can cost up to two more model requests for one spoken instruction.

Routine prompts sent to the active chat execute directly. Sensitive or destructive actions (such as deleting files, sending external mail, broadcasts, or payments) ask for confirmation first (`"yes"`, `"sí, dale"` to allow; `"no"`, `"cancel"` to stop). On the keyboard, `Command + Return` allows and `Escape` cancels; on Linux it is `Ctrl + Enter`.

## Speech Recognition

Choose who turns your speech into text in **Settings → Access → Voice**. The setting always says where your speech goes. It never goes to another service or model than the one you chose, also when that one fails.

### On this computer

The default. The local models run on Metal on a Mac, through [transcribe.cpp 0.6.0](https://github.com/handy-computer/transcribe.cpp/releases/tag/v0.6.0), and your speech does not leave the computer. Only they show your words while you are still speaking. Models are saved in `~/Library/Application Support/Skyplane/Models/` and verified by SHA-256 on download.

| Model | Notes | Size | Languages |
|---|---|---|---|
| **Cohere Transcribe 2 Nano (Q8_0)** | Default | ~503 MB | 14 (auto-detect) |
| **NVIDIA Parakeet TDT v3 (Q5_K_M)** | Fastest | ~524 MB | 25 |
| **Whisper Large v3 Turbo (Q5_K_M)** | Broadest coverage | ~591 MB | 99+ |
| **Moonshine Streaming Small (Q8_0)** | Lightest | ~189 MB | English |

### Speech services

Each finished sentence is sent to the service you chose, which may charge you for it. Paste your API key and choose **Connect**. The key is checked without sending any sound and kept in the system's keychain, apart from the keys of the agents. You can change the model.

| Service | Default model |
|---|---|
| **OpenAI** | `gpt-transcribe` |
| **Groq** | `whisper-large-v3-turbo` |
| **Mistral** | `voxtral-mini-transcribe-latest` |
| **OpenRouter** | `openai/gpt-transcribe`. OpenRouter passes your speech on to the host of the model |
| **Deepgram** | `nova-3` |
| **ElevenLabs** | `scribe_v3` |
| **Other** | `whisper-1`, at any address that copies OpenAI's `/audio/transcriptions` |

**Other** can be a server at home, such as `http://localhost:8000/v1`, and needs a key only if the server does. The key belongs to that address and is not sent to another one. With `http` instead of `https`, others on the network can listen in.

### Superwhisper

On Linux, Skyplane can also use the [Superwhisper](https://superwhisper.com) you have installed. It works in the mode that is set in Superwhisper: in its cloud mode your speech goes to its servers, and the setting says so. Superwhisper keeps every sentence in its history.

## Building From Source

Requires macOS 14+ on Apple Silicon, the Xcode command line tools, [Rust](https://rustup.rs) and [Bun](https://bun.sh). The build script fetches transcribe.cpp by itself.

```sh
./scripts/build-app.sh release
./scripts/check-app.sh dist/Skyplane.app
./scripts/build-dmg.sh
```

For official distribution, set `SKYPLANE_DESKTOP_NOTARY_PROFILE` to an existing notarytool profile when building the DMG. Then run `./scripts/verify-release.sh 0.7.0`. This checks the checksum, bundle, Apple Silicon binary, Developer ID, secure timestamps, stapled ticket and Gatekeeper assessment. A local development build may fail these distribution checks.

Run the tests with

```sh
cd linux
export TRANSCRIBE_DIR="$(bun scripts/fetch-transcribe.ts)"
cargo test
```

`SKYPLANE_DESKTOP_TEST_DESKTOP=<folder> cargo test -p cg-desktop --test macos` also uses the real desktop: it writes into TextEdit and keeps pictures in the folder.

## Documentation

- The crates, and where each part is: [`linux/README.md`](linux/README.md)
- [Changelog](CHANGELOG.md) lists published changes and work queued for the next release.
- [Release policy](docs/RELEASING.md) explains when to ship and how to [check a candidate](.github/ISSUE_TEMPLATE/release.md).

## Origin

Cloudglide is by [zqkra](https://github.com/zqkra/cloudglide), who wrote it in Swift for macOS. This fork, now called Skyplane, rewrote it in Rust, first for Linux. Skyplane is not related to the cloud transfer tool of the same name.

## License

MIT. See [LICENSE](LICENSE).
