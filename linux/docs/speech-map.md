# Swift speech to Rust modules

`crates/cg-speech` ports the hearing. The voice detector itself is in `cg-core` as `vad`.

| Swift | Rust module | Notes |
|---|---|---|
| `AudioServices` | `microphone`, `microphone/listener` | PipeWire on Linux, an audio queue on macOS |
| `STTProviders`: `LocalVoiceModelOption` | `models` | The same models, each pinned by size and SHA-256 |
| `STTProviders`: `CohereSTTProvider` | `transcriber` | The same engine, transcribe.cpp, and the same GGUF files |
| `STTProviders`: `ProviderRegistry` | `cg-providers`, `registry` | |
| `VoiceModelDownloader` | `download` | |
| Choosing a model, in `AppViewModel` | `voice` | What the assistant listens with. A new model counts from the next sentence |

## Differences from Swift

- PipeWire converts the sound to 16 kHz mono and moves the stream when the user picks another microphone. The converter and the retries after a device change are gone.
- The voice detector runs where the sound arrives, so there is no queue between them that could overflow.
- The language is always detected by the model. The hint is dropped.
- A WAV recording must be at 16 kHz.
- A download that goes on after an interruption is checked against the whole file, and only if the server sends exactly the part that was asked for.
- Stopping also stops a recognition that is under way.
- The model runs on the graphics card if there is one, through Metal on macOS and Vulkan on Linux, else on the processor.
