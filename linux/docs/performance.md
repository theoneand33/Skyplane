# Where the time goes

How long Cloudglide takes from the end of a request to its first action, and for each step after
that, before and after the work on the `linux-perf` branch.

Every number says how it was made:

- **real**: the real code or program, on the machine described below.
- **stand-in**: the real assistant, engine, provider code, capture and executor, with a scripted
  model and a made-up desktop. Their delays are fixed, so what changes is Cloudglide's own time.
- **laptop only**: needs KDE Plasma, so it could not be measured here.

## Measure it

```sh
cd linux
cargo run --release -p cg-bench --bin cloudglide-bench -- loop      # whole requests, stand-in
cargo run --release -p cg-bench --bin cloudglide-bench -- stages    # pictures and speech, real
cargo run --release -p cg-bench --bin cloudglide-bench -- outline --pid PID --title TITLE
cargo run --release -p cg-bench --bin cloudglide-bench -- model     # asks your Claude Code
CLOUDGLIDE_TRACE=1 cloudglide                                       # the stages of your own requests
```

- `loop` runs each scenario 20 times, one run at a time. `--at-once 12` is for a quick look while
  developing. Its numbers do not belong in this file.
- `stages` and the `dictation` scenario need `CLOUDGLIDE_MODELS_DIR`, a folder with
  `moonshine-streaming-small`.
- `model` counts against your Claude subscription.
- A trace holds the names of the stages and their times, and nothing else. It goes to the standard
  error output. Switched off it costs one read of a flag at each stage.

## The machine

A mini PC with 6 cores and 16 GB of memory, no Plasma, shared with other work. Its load is given with
each table. Claude Code 2.1.354 with the `sonnet` model on a Pro plan.

## Baseline

`linux-rust` at 102a97f plus the trace marks.

### Single stages, real

20 runs each, speech 10. Load 9.5.

| Stage | Median | p90 | How |
|---|---:|---:|---|
| Make the picture smaller, 1080p | 2.2 ms | 2.3 ms | real |
| Make the picture smaller, 1440p | 3.4 ms | 3.4 ms | real |
| Make the picture smaller, 4K | 5.6 ms | 5.7 ms | real |
| Encode it, any screen (always 1024 wide) | 6.1 ms | 6.2 ms | real |
| Fingerprint it | 0.7 ms | 0.7 ms | real |
| Read 40 controls of a GTK window | 5.8 ms | 8.2 ms | real |
| Ask whether a password field has the keyboard, when none was seen | 0.0 ms | 0.0 ms | real |
| Speech to text, 2 s | 339 ms | 347 ms | real |
| Speech to text, 11 s | 1498 ms | 1548 ms | real |
| Load the voice model | 1421 ms | once | real |
| First token, new Claude Code process | 2965 ms | one call | real |
| First token, kept process | 1172 and 1320 ms | two calls | real |
| First action after the first token | 134 to 212 ms | three calls | real |
| Rest of the answer after the first action | 298 to 313 ms | three calls | real |
| Picture from KWin after a change | | | laptop only |
| Keyboard back in the user's window after Enter | | | laptop only |
| Pointer reported on its target | | | laptop only |
| Bar repaint after the turn starts, headless sway, debug build | 4.1 ms | 8.0 ms | real bar, stand-in desktop |
| Safety check | 0.1 ms | 0.4 ms | real, debug build |
| First spoken audio | | | not in the port: it does not speak |

### Whole requests, stand-in

20 runs each, one at a time. Load 4.6 before and 3.9 after, for `dictation` 8.3 and 4.6. Median, with the p90 in brackets, in
milliseconds. No run did anything else than asked.

| Part | typed | spoken | scroll | label | after-stop | long-talk | dictation |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1. until the transcript |  | 541 (542) |  |  |  |  | 1777 (1805) |
| 1. until the turn starts | 122 (122) | 1 (1) | 121 (122) | 121 (122) | 121 (122) | 122 (122) | 1 (2) |
| 1. look at the screen | 8 (9) | 8 (9) | 8 (9) | 8 (10) | 8 (9) | 8 (9) | 8 (11) |
| 1. ask the model | 21 (22) | 24 (24) | 23 (25) | 23 (36) | 4 (4) | 24 (24) | 25 (34) |
| 1. first token | 1250 (1250) | 2950 (2950) | 1250 (1250) | 1250 (1250) | 2950 (2950) | 2950 (2950) | 2950 (2950) |
| 1. first action written | 155 (157) | 155 (156) | 191 (192) | 155 (157) | 155 (159) | 156 (156) |  |
| 1. check, aim and act | 306 (308) | 306 (307) | 492 (499) | 305 (307) | 305 (309) | 306 (310) |  |
| **1. request to first action** | **1863 (1868)** | **3985 (3987)** | **2087 (2094)** | **1865 (1877)** | **3545 (3553)** | **3566 (3570)** |  |
| 2. act, and the rest of the answer | 63 (65) | 63 (66) |  |  | 63 (67) | 62 (64) |  |
| 2. look at the result | 246 (249) | 247 (249) |  |  | 246 (252) | 247 (251) |  |
| 2. look at the screen | 129 (130) | 129 (130) |  |  | 129 (130) | 129 (130) |  |
| 2. ask the model | 2 (2) | 2 (2) |  |  | 1 (2) | 2 (2) |  |
| 2. first token | 1250 (1250) | 1250 (1250) |  |  | 1250 (1251) | 1250 (1250) |  |
| 2. first action written | 156 (158) | 156 (157) |  |  | 155 (158) | 156 (157) |  |
| 2. check, aim and act | 295 (302) | 295 (302) |  |  | 297 (303) | 295 (302) |  |
| **2. action to next action** | **2142 (2148)** | **2142 (2150)** |  |  | **2144 (2150)** | **2143 (2148)** |  |
| **whole request** | **6068 (6078)** | **8191 (8310)** | **4212 (4219)** | **3924 (3937)** | **7751 (7769)** | **7769 (7800)** | **5132 (5158)** |
| Of the first action, ours | 439 | 520 | 628 | 441 | 421 | 442 |  |
| Of the next action, ours | 453 | 453 |  |  | 456 | 454 |  |

All **stand-in**, except the transcript of `dictation`, which is **real**. The scenarios:

| Name | What happens |
|---|---|
| typed | "Click Save, then click Bold", typed: two clicks in two steps |
| spoken | the same, spoken just after the microphone was switched on, while the first background look at the screen is with the model |
| scroll | "scroll down", typed |
| label | "click Save", typed. One button has that label |
| after-stop | `typed`, right after another request was stopped |
| long-talk | `typed`, as the 15th question of a conversation |
| dictation | 8 s of speech without long pauses, with the real speech recognition. Nothing is done on the desktop |

The scripted model takes what Claude Code took above: 1250 ms to its first token, 1700 ms more in a
new process, 7 ms for three characters. The application's answer to a click (60 ms until it starts,
150 ms long) and the pointer's report (5 ms) are assumptions.

### Ranked by time spent

One step of a typed request, 2142 ms from one action to the next:

| | Part | Time | Whose |
|---:|---|---:|---|
| 1 | Wait for the first token | 1250 ms | model, stand-in for a real measurement |
| 2 | Check the screen, move the pointer, press | 295 ms | ours: about 150 the pointer's way, 120 a picture, 22 a pause before the press |
| 3 | Look at the result | 246 ms | a fixed 220 ms, then a picture |
| 4 | First action written | 156 ms | model |
| 5 | Look at the screen again | 129 ms | ours: the picture from 3 was thrown away |
| 6 | Rest of the answer | 63 ms | model |

What comes on top in some requests:

| | Part | Time | When |
|---:|---|---:|---|
| 1 | A new Claude Code process | 1700 ms | after every stop, every 15th question, and when the user speaks while Cloudglide looks at the screen in the background |
| 2 | Transcript of long speech | 1777 ms | after 8 s of speech. One pass takes about 1100, the rest is waiting for a preview that is of no use any more |
| 3 | Transcript of a short sentence | 541 ms | every spoken request: 200 ms until silence counts, then 340 ms for the text |
| 4 | Wait for the keyboard's return | 121 ms | every typed request |
| 5 | Compile the patterns for local commands | 20 ms | first request after the start |

## Changes, one at a time

Median of 20 runs right after each change, in milliseconds, against the baseline above. These are
quick checks with 6 runs at once, to see whether a change is worth keeping: that adds up to 20 ms.
The before and after tables are measured one run at a time.

| Change | Measured | Before | After |
|---|---|---:|---:|
| Claude's process stays when a request is stopped, and is renewed in the background after 14 questions | after-stop, request to first action | 3545 | 1844 |
| | long-talk, request to first action | 3566 | 1870 |
| | spoken, request to first action | 3985 | 2288 |
| "Scroll down" needs no model | scroll, request to first action | 2087 | 786 |
| "Click Save" needs no model if exactly one control has that name | label, request to first action | 1865 | 597 |
| The controls' places in the picture's own pixels, and answers without empty keys | live Claude Code, first token of the first question in a conversation (two calls before, one after) | 2634, 2965 | 1350 |
| | live Claude Code, length of an answer with one click | 102 tokens | 64 tokens |
| | typed, whole request | 6083 | 5957 |
| The next step starts from the picture that was taken to look at the result, and a picture younger than 250 ms is checked once before a click, not twice | typed, action to next action | 2145 | 2018 |
| The pointer gets ready for a scroll as for a click, and the 22 ms pause before a press counts from the pointer's arrival | scroll, request to first action (both changes) | 786 | 448 |
| | typed, action to next action | 2018 | 1993 |
| | label, request to first action (both changes) | 597 | 444 |
| Up to 30 pictures a second instead of 10, and 50 ms of waiting for one instead of 120 | typed, action to next action | 1993 | 1897 |
| | scroll, request to first action (after: one run at a time) | 448 | 360 |
| | label, request to first action (after: one run at a time) | 444 | 367 |
| The text of the whole speech no longer waits for a preview | dictation, until the transcript (both: 8 runs, one at a time) | 1768 | 1569 |

Up to 30 pictures a second cost processor time while something moves on the screen: making a picture
small takes up to 5.6 ms at 4K, so up to 17 % of one core during a video there, and up to 6 % before.
Nothing is made while nothing changes.

## Ideas

Sources were read, not run. All of them are MIT, open-skydive is also Apache-2.0. No code was copied.

| Idea | From | Verdict | Why |
|---|---|---|---|
| Keep the provider's process warm | Noah's test | **build** | It is kept already, but not through a stop and not past 14 questions. That is the 1700 ms above, the largest saving there is |
| Match simple commands locally | freefall | **build** | Shortcuts are matched already. "Scroll down" still takes 2087 ms, of which 1441 are the model |
| Aim before a scroll as before a click | own | **build** | Aiming a scroll takes 492 ms, a click 306. The engine waits 215 ms for a preview and then the pointer moves all the same |
| Click a unique label locally | OpenSkydive | **build** | "Click Save" takes 1865 ms, of which 1405 are the model |
| Cut speech into phrases at pauses | open-skydive-alternative, freefall | tried and **dropped** | It took the transcript of 8 s of speech from 1777 to 629 ms. But in 2 of 4 cuts the recogniser made up words at the seam: "for you, ask not. what you can do". In an instruction that can cause a wrong action |
| Stop a preview that nobody needs any more | own | **build** | Of the 1777 ms after 8 s of speech, one pass over it takes about 1100 |
| Keep the latest frame ready | open-skydive, cua | **build** | The stream is open already. But each step waits three times for a picture (up to 120 ms each) and throws one away: 129 ms for that one, and up to 75 ms of each other wait |
| Shorter answers | own | **build** | The 298 ms after the first action are mostly empty keys. Live, an answer without them has 64 tokens instead of 102 |
| Give the places of the controls in the picture's pixels | own | **build** | They came in screen points, while the model has to answer in pixels. It thought for up to 173 tokens before it answered the first question of a conversation, and its first token came after 2634 and 2965 ms. With pixels it did not think in any of four calls, and that first token came after 1350 ms |
| Turn the model's thinking off | own | **drop** | `MAX_THINKING_TOKENS=0` did not prevent it in 2 of 4 calls, and once the model aimed 10 pixels off |
| Run each action while the model still writes | open-skydive, freefall | **build** nothing, **propose** for API keys | In the port already for every command-line provider: the 298 ms after the first action overlap with aiming. The API providers do not stream at all |
| Read the controls first, a picture only if needed | open-skydive-alternative, opendive | **drop** | Reading them costs 6 ms and encoding the picture 6 ms, at the same time. A live question without a picture got its answer started at 1188 ms, three with one at 1255 to 1425. That is too little to have the model act on a screen it cannot see |
| Skip unchanged frames | open-skydive, cua | **drop** | Making, encoding and fingerprinting a picture takes 9 to 13 ms, next to the outline's 6 |
| Wait until the screen stops changing | open-skydive, cua | **drop** | Of the 246 ms, the application itself is busy for 201. The other 45 are at stake, and a button that shows its press before its dialog opens would look settled too early |
| Start on a partial transcript | open-skydive-alternative | **drop** | The transcript is started 200 ms into the silence, the action waits for the end of speech at 420 ms. What is left to gain is under 120 ms of 541 |
| Speak the first sentence before the reply ends | freefall | **drop** | The port does not speak |
| Yes/no judgements by a small model | freefall | **drop** | The safety check is a set of rules and takes under 1 ms. A second model could only make it slower |
| KWin input and capture pitfalls | cua-driver-kwin-fixes | **propose** | An application that draws 24 times a second missed a click of 12 ms. The port holds it for 34 ms, which must not get shorter. Laptop only |
| Compile the patterns for local commands at the start | own | **drop** | 20 ms, once after each start |
| Notice when the keyboard is back | own | **propose** | 121 ms on every typed request, but only KWin can show how soon it is back. Too early would type into Cloudglide's own bar |
| Move the pointer faster | own | **propose** | 140 to 480 ms by distance. It is made to be seen, so this is a matter of taste |
| Voice and screen in one live connection (Gemini Live, OpenAI Realtime) | paper only | **propose** | It would replace the 541 ms for the transcript and part of the 1250 ms. It needs a paid key, sends the microphone and the screen out all the time, and the safety check would have to stay on our side |
| Point with a local model (Dexter-1) | paper only | **drop** | It needs a GPU. The model writes a click in 134 to 212 ms, and that is all it could save beside the first token |

## To confirm on a Plasma laptop

`CLOUDGLIDE_TRACE=1 cloudglide` prints the stages of every request when it ends.

1. **Pictures.** "screen captured" should take under 50 ms on a still screen. While a 4K video plays,
   the `cloudglide` process should need less than a fifth of one core more than before.
2. **Clicks and scrolls.** The stages from "first action parsed" to "input dispatched" were 306 ms for
   a click and 492 for a scroll. Clicks have to land in GTK, Qt and Electron applications: the pause
   before a press now includes the last look at the screen.
3. **Slow applications.** The next step starts from the picture that is taken 220 ms after an action,
   and no longer from one about 130 ms later. Watch for "Skipped stale action" after something that
   opens slowly.
4. **Local clicks.** "Click" and a label should skip "model request sent" in Kate, Firefox and Dolphin.
   Windows with a list of more than 32 entries, or without accessibility data, still ask the model.
5. **Places in the picture's pixels.** On a scaled display, a click by the model should land in the
   middle of small buttons. Before, the places it was given did not match its picture there.
6. **Stopping.** Escape, then another request: "first token" should be like that of any other request.
