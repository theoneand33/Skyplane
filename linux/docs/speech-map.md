# Swift speech to Rust modules

`crates/cg-speech` ports the hearing. The voice detector itself is in `cg-core` as `vad`.

| Swift | Rust module | Notes |
|---|---|---|
| `AudioServices` | `microphone`, `microphone/listener` | PipeWire on Linux, an audio queue on macOS, WASAPI on Windows |
| `STTProviders`: `LocalVoiceModelOption` | `models` | The same models, each pinned by size and SHA-256 |
| `STTProviders`: `CohereSTTProvider` | `transcriber` | The same engine, transcribe.cpp, and the same GGUF files |
| `STTProviders`: `ProviderRegistry` | `cg-providers`, `registry` | |
| `VoiceModelDownloader` | `download` | |
| Choosing a model, in `AppViewModel` | `voice` | What the assistant listens with. A new model counts from the next sentence |
| — | `recognizer` | What everyone who turns speech into text has in common, and the local models as one of them |
| — | `services`, `online` | The speech services: their addresses and formats, and the requests |
| — | `superwhisper` | The user's own Superwhisper on Linux, through its command |

## Differences from Swift

- `voice` puts the user's own words right in every transcript, with `vocabulary` of `cg-core`. Models that take hints (Parakeet, Whisper) also get the latest 50 words. Services do not: some charge more for it, and the words are private.
- Speech services and Superwhisper get finished sentences only. Previews would send each sentence about once a second, and services charge for every request or allow only a few.
- The connection to a speech service is opened with the microphone, by a request without the key.
- No request is repeated, redirected or sent to another service or model. A failure says why.
- PipeWire converts the sound to 16 kHz mono and moves the stream when the user picks another microphone. The converter and the retries after a device change are gone.
- The voice detector runs where the sound arrives, so there is no queue between them that could overflow.
- The language is always detected by the model. The hint is dropped.
- A WAV recording must be at 16 kHz.
- A download that goes on after an interruption is checked against the whole file, and only if the server sends exactly the part that was asked for.
- Stopping also stops a recognition that is under way.
- The model runs on the graphics card if there is one, through Metal on macOS and Vulkan on Linux and Windows, else on the processor. Graphics that are a part of the processor do not count on Linux and Windows: they took two to three times as long as the processor itself. On the processor it takes half of the cores, eight at most.
