# Where the time goes

How long Skyplane takes from the end of a request to its first action, and for each step after
that, before and after the work on the `linux-perf` branch. [Fewer steps](#fewer-steps) is newer: it is about
tasks of several steps. [Speech to finish](#speech-to-finish) is the newest, and holds the times of today. Both have a
baseline of their own.

Every number says how it was made:

- **real**: the real code or program, on the machine described below.
- **stand-in**: the real assistant, engine, provider code, capture and executor, with a scripted
  model and a made-up desktop. Their delays are fixed, so what changes is Skyplane's own time.
- **laptop only**: needs KDE Plasma, so it could not be measured here.

## Measure it

```sh
cd linux
CARGO_INCREMENTAL=0 cargo run --release -p cg-bench --bin skyplane-desktop-bench -- loop      # whole requests, stand-in
CARGO_INCREMENTAL=0 cargo run --release -p cg-bench --bin skyplane-desktop-bench -- stages    # pictures and speech, real
CARGO_INCREMENTAL=0 cargo run --release -p cg-bench --bin skyplane-desktop-bench -- outline --pid PID --title TITLE
CARGO_INCREMENTAL=0 cargo run --release -p cg-bench --bin skyplane-desktop-bench -- model     # asks your Claude Code
CARGO_INCREMENTAL=0 cargo run --release -p cg-bench --bin skyplane-desktop-bench -- cases     # 37 questions to it, right or wrong
CARGO_INCREMENTAL=0 cargo run --release -p cg-bench --bin skyplane-desktop-bench -- skydive   # 18 whole tasks for Skydive
SKYPLANE_DESKTOP_TRACE=1 skyplane-desktop                                 # the stages of your own requests
```

- `loop` runs each scenario 20 times, one run at a time. `--at-once 12` is for a quick look while
  developing. Its numbers do not belong in this file.
- `stages` and the `dictation` scenario need `SKYPLANE_DESKTOP_MODELS_DIR`, a folder with
  `moonshine-streaming-small`.
- `model` and `cases` count against your Claude subscription. `cases` asks once for each case, and
  `--only NAME` picks some of them.
- `skydive` (Linux only) counts against the Skydive allowance of the ChatGPT account that Codex is signed in to: about two
  minutes for all tasks. It stops when the limit is reached. `--only bold,send` picks tasks, `--context FILE` tries another
  prompt without a build, `--effort` another amount of thinking, and `--show` prints the prompt.
- Both `loop` and `cases` fail if anything but the expected input reaches the desktop.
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
new process, 7 ms for three characters. Later calls showed that most of the 1700 ms is the model
thinking about its first question. The application's answer to a click (60 ms until it starts, 150 ms
long) and the pointer's report (5 ms) are assumptions.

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
| 1 | A new Claude Code process | 1700 ms | after every stop, every 15th question, and when the user speaks while Skyplane looks at the screen in the background |
| 2 | Transcript of long speech | 1777 ms | after 8 s of speech. One pass takes about 1100, the rest is waiting for a preview that is of no use any more |
| 3 | Transcript of a short sentence | 541 ms | every spoken request: 200 ms until silence counts, then 340 ms for the text |
| 4 | Wait for the keyboard's return | 121 ms | every typed request |
| 5 | Compile the patterns for local commands | 20 ms | first request after the start |

## Before and after

Both versions one after the other for each scenario, 20 runs each, one run at a time, while nothing was
compiled. Load 2.9 to 7.2 (5.2 or less after the first scenario). Medians in milliseconds, all
**stand-in** except the transcript of `dictation`, which is **real**. None of the 280 runs did anything
else than asked.

| | Before | After | Saved |
|---|---:|---:|---:|
| typed: request to first action | 1864 | 1772 | 92 |
| spoken, while a background look is with the model: request to first action | 3986 | 2191 | 1795 |
| "scroll down": request to first action | 2087 | 359 | 1728 |
| "click Save": request to first action | 1865 | 367 | 1498 |
| after a stop: request to first action | 3544 | 1752 | 1792 |
| 15th question: request to first action | 3565 | 1773 | 1792 |
| each further step: action to next action | 2144 | 1889 | 255 |
| of that, Skyplane's own time | 453 | 218 | 235 |
| 8 s of speech: until the transcript | 1768 | 1552 | 216 |

The three savings around 1790 ms rest on the scripted 1700 ms for a new process. With live Claude Code
the first token came after 1517 and 1606 ms in a process that had been stopped and kept, and after 2634
to 2965 in a new one, so expect about 1000 to 1450 ms there. The new instructions shorten the start of
a new process as well, which makes keeping it matter less.

"Before" is `linux-rust` at 102a97f with the trace marks. `main` at b59e04a gives the same within
3 ms: 1863 for typed, 2088 for "scroll down" and 3547 after a stop (10 runs each).

Every part, after:

| Part | typed | spoken | scroll | label | after-stop | long-talk | dictation |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1. until the transcript |  | 541 (542) |  |  |  |  | 1552 (1584) |
| 1. until the turn starts | 122 (122) | 1 (1) | 122 (123) | 122 (122) | 121 (122) | 122 (123) | 1 (1) |
| 1. look at the screen | 8 (9) | 8 (9) | 8 (10) | 8 (10) | 8 (9) | 8 (10) | 8 (9) |
| 1. ask the model | 21 (24) | 21 (23) |  |  | 2 (2) | 22 (24) | 27 (30) |
| 1. first token | 1250 (1250) | 1250 (1251) |  |  | 1250 (1251) | 1250 (1250) | 1250 (1250) |
| 1. first action written | 155 (157) | 155 (157) |  |  | 155 (157) | 156 (157) |  |
| 1. check, aim and act | 213 (215) | 213 (216) | 229 (236) | 236 (240) | 215 (216) | 214 (217) |  |
| **1. request to first action** | **1772 (1776)** | **2191 (2197)** | **359 (367)** | **367 (372)** | **1752 (1756)** | **1773 (1782)** |  |
| 2. act, and the rest of the answer | 27 (32) | 27 (29) |  |  | 26 (31) | 26 (28) |  |
| 2. look at the result | 252 (254) | 251 (255) |  |  | 253 (256) | 253 (257) |  |
| 2. ask the model | 1 (1) | 0 (1) |  |  | 0 (1) | 1 (1) |  |
| 2. first token | 1250 (1250) | 1250 (1250) |  |  | 1250 (1250) | 1250 (1250) |  |
| 2. first action written | 155 (156) | 155 (157) |  |  | 155 (158) | 155 (157) |  |
| 2. check, aim and act | 203 (210) | 203 (210) |  |  | 205 (211) | 205 (211) |  |
| **2. action to next action** | **1889 (1895)** | **1889 (1897)** |  |  | **1894 (1898)** | **1892 (1900)** |  |
| **whole request** | **5433 (5439)** | **5853 (5864)** | **707 (715)** | **647 (653)** | **5415 (5428)** | **5440 (5452)** | **3080 (3113)** |
| Of the first action, ours | 347 | 426 | 341 | 349 | 328 | 348 |  |
| Of the next action, ours | 218 | 217 |  |  | 220 | 221 |  |

"Look at the screen" is missing in the second step, because the picture of the result is used again.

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
| The controls' places in the picture's own pixels, and answers without empty keys | live Claude Code, first token of the first question in a conversation (three calls before, four after) | 2634, 2849, 2965 | 1350, 1788, 1797, 2859 |
| | live Claude Code, length of an answer with one click | 102 tokens | 64 to 76 tokens |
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

What is left of one typed step, 1889 ms from one action to the next: the model's first token 1250, the
look at the result 252 (of which 220 are a fixed wait), checking, aiming and pressing 203 (of which
about 150 are the pointer's way), writing the first action 155, the rest of the action 27.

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
| Give the places of the controls in the picture's pixels | own | **build** | They came in screen points, while the model has to answer in pixels. It thought before it answered the first question of a conversation, for up to 173 tokens, and its first token came after 2634 to 2965 ms. With pixels and shorter answers it did so in one of four such calls (2859 ms). The others took 1350 to 1797 ms |
| Turn the model's thinking off | own | **drop** | `MAX_THINKING_TOKENS=0` did not prevent it in 2 of 4 calls, and once the model aimed 10 pixels off |
| Run each action while the model still writes | open-skydive, freefall | **build** nothing, **propose** for API keys | In the port already for every command-line provider: the 298 ms after the first action overlap with aiming. The API providers do not stream at all |
| Read the controls first, a picture only if needed | open-skydive-alternative, opendive | **drop**, later **built**, see [below](#speech-to-finish) | Reading them costs 6 ms and encoding the picture 6 ms, at the same time. A live question without a picture got its answer started at 1188 ms, three with one at 1255 to 1425. That is too little to have the model act on a screen it cannot see |
| Skip unchanged frames | open-skydive, cua | **drop** | Making, encoding and fingerprinting a picture takes 9 to 13 ms, next to the outline's 6 |
| Wait until the screen stops changing | open-skydive, cua | **drop** | Of the 246 ms, the application itself is busy for 201. The other 45 are at stake, and a button that shows its press before its dialog opens would look settled too early |
| Start on a partial transcript | open-skydive-alternative | **drop** for single steps | The transcript is started 200 ms into the silence, the action waits for the end of speech at 420 ms. What is left to gain is under 120 ms of 541. Built since then for two cases: opening an application once the second step of the sentence has begun, and asking the model at a pause. That was never turned on and is gone again: the model would get the question 540 ms after the last word, so it helps only if the talk key is held for longer than that |
| Speak the first sentence before the reply ends | freefall | **drop** | The port does not speak |
| Yes/no judgements by a small model | freefall | **drop** | The safety check is a set of rules and takes under 1 ms. A second model could only make it slower |
| KWin input and capture pitfalls | cua-driver-kwin-fixes | **propose** | An application that draws 24 times a second missed a click of 12 ms. The port holds it for 34 ms, which must not get shorter. Laptop only |
| Compile the patterns for local commands at the start | own | **drop** | 20 ms, once after each start |
| Notice when the keyboard is back | own | **propose** | 121 ms on every typed request, but only KWin can show how soon it is back. Too early would type into Skyplane's own bar |
| Move the pointer faster | own | **propose**, later **built** | 140 to 175 ms by distance. It is made to be seen, so this is a matter of taste. Now 60 to 90 |
| Voice and screen in one live connection (Gemini Live, OpenAI Realtime) | paper only | **propose** | It would replace the 541 ms for the transcript and part of the 1250 ms. It needs a paid key, sends the microphone and the screen out all the time, and the safety check would have to stay on our side |
| Point with a local model (Dexter-1) | paper only | **drop** | It needs a GPU. The model writes a click in 134 to 212 ms, and that is all it could save beside the first token |

## Fewer steps

Ideas for tasks of several steps, taken from what FlashCUA does (its code has no licence, so none of it
was used).

### Baseline

`main` at 0e9fae8 with the new scenarios and cases. 6 runs each, one at a time, load 3.0 before and
5.4 after. Medians in milliseconds, with the p90 in brackets. No run did anything else than asked.

| Scenario | Model asked | Request to first action | Request to last input | Whole request | How |
|---|---:|---:|---:|---:|---|
| **one-screen**: click a field, type, press Enter, then one more click | 5 times | 1798 (1812) | 7632 (7702) | 9426 (9545) | stand-in |
| **form**: click and fill in two fields | 5 times | 1786 (1834) | 7474 (7559) | 9394 (9494) | stand-in |
| **long-text**: write 120 words | 2 times | 3126 (3171) | 7520 (7621) | 9318 (9423) | stand-in |
| **slow-app**: two clicks, the window answers the first after 1 s | 4 times | 1811 (1840) | 5489 (5509) | 7302 (7343) | stand-in |
| typed | 3 times | 1769 (1796) | 3686 (3725) | 5502 (5521) | stand-in |
| spoken | 3 times | 2236 (2250) | 4147 (4183) | 5920 (5957) | stand-in |
| scroll | never | 386 (436) | 493 (544) | 754 (792) | stand-in |
| label | never | 408 (445) | 408 (445) | 713 (753) | stand-in |
| after-stop | 3 times | 1768 (1805) | 3683 (3738) | 5472 (5539) | stand-in |
| long-talk | 3 times | 1776 (1809) | 3676 (3710) | 5477 (5496) | stand-in |
| dictation, until the transcript 1454 (1536) | 2 times | | | 2992 (3065) | real speech recognition, the rest stand-in |
| Any of it with real applications under Plasma | | | | | laptop only |

One more step costs 1800 to 1920 ms, and 1250 of them are the wait for the model's first token. In
**long-text** the model writes for 1633 ms, and only then Skyplane starts to type, for about 4400 ms.
In **slow-app** the scripted model asks for the same click again, because the picture 300 ms after it
shows no change yet. The live model does the same (below). Skyplane refuses to click twice, which costs a step.

16 live cases, each one question to Claude Code 2.1.356 with `sonnet` at one step of a task, through the
whole engine on the made-up desktop. The simulated user denies every confirmation. Two passes:

| | Baseline | How |
|---|---:|---|
| Right | 28 of 32 | real model, stand-in desktop |
| Input done in all cases | 21 | real model, stand-in desktop |
| First token | 1325 (2703) | real |
| First action written after it | 184 (246) | real |
| Whole answer written after it | 425 (548) | real |
| Tokens of an answer | 127 (285) | real |

Wrong are only the two cases with a slow application, both times: the model repeats the click that it did
0.3 s before. (`location` was counted wrong once at first, because it pressed Ctrl+L, a good way that the
case did not know yet.) The answers hold one action each, as the instructions ask.

### Ideas, one at a time

6 runs each, one at a time, right after each change, in milliseconds. Live cases: right of all asked,
against 28 of 32 before.

| Idea | Measured | Before | After | Live cases | Verdict |
|---|---|---:|---:|---:|---|
| Several actions in one answer when they rest on the same screen | one-screen, whole request | 9426 | 6510 | 14 of 16 | **built** |
| | one-screen, until the last input | 7632 | 4687 | | |
| | form, whole request | 9394 | 5239 | | |
| | form, until the last input | 7474 | 3451 | | |
| The model hears how old the picture is, and what its earlier clicks were for | slow-app, whole request | 7302 | 7428, no change | 6 of 6 with a slow application, before 0 of 6 | **built**, for what it gets right |
| Typing while the model still writes | long-text, whole request | 9318 | 8238 | 16 of 16, together with the pointer | **built** |
| | long-text, until the last input | 7520 | 6388 | | |
| | form, whole request (before: joined actions) | 5239 | 4817 | | |
| | one-screen, whole request (before: joined actions) | 6510 | 6150 | | |
| The pointer starts as soon as the place is written, and the pause before a look counts from the action | typed, whole request (side by side with the version before) | 5751 | 5588 | 16 of 16 | **built** |
| | typed, until the last input | 3870 | 3693 | | |
| | one-screen, whole request | 6484 | 6283 | | |
| Actions as short lists | live, first action after the first token | 191 | 143 | 16 of 16, before 16 of 16 | **built** |
| | live, whole answer after the first token | 594 | 522 | | |
| | live, tokens of an answer | 135 | 100 | | |
| | typed, whole request (side by side with the version before) | 5385 | 5316 | | |

**Several actions in one answer.** Allowed are a click on a text field and then text, Ctrl+A (Cmd+A on
macOS) between the two, text and then Enter or Tab, and text and then a click on another control that the
model saw. Before each of them Skyplane takes the usual 220 ms and a new picture, and goes on only if the
same window is in front, no dialog or menu opened, and the expected text field has the keyboard, or, for a
click, the same control is still in its place. Enter and Tab also wait for a new look if a list appeared or
the picture changed by more than the text, since they could take a suggestion that the model has not seen,
and in windows that are too large to be read completely, such as many web pages. All of that comes from AT-SPI or the Accessibility API of
macOS. If it is not certain, the rest of the answer waits for a new look, as before. Checked with real
GTK 3 and GTK 4 windows under Xvfb: the field with the keyboard was named each time, and nothing was named
for a password field and for a button.

A click may also follow a click on another control. It needs everything that a click after a text needs, and
the first click must have opened, closed and moved nothing: as many dialogs, menus and lists as before, and
everything that can be clicked in its old place. After a click on a link, menu, tab, list item or drop-down
the model always looks again, since what they open may come later than the 220 ms. This is not part of the measurements above.

On a web page this needs two more things. The controls are read down to 60 levels, not 14, because the
checkboxes of W3C's [example](https://www.w3.org/WAI/ARIA/apg/patterns/checkbox/examples/checkbox/) are on
the 15th; 500 elements remain the limit. And a window of which only a part is read says how many more parts
it has: if that number and the part that was read stay the same, nothing opened. In Chromium under a headless
sway, with a scripted model, the three empty boxes of that page were ticked from one answer, where before
only the first was. So were four boxes on a page with 58 unread parts. A popup, and a button added among the
unread ones, each stopped the next click. One look at the page took 93 to 161 ms, before 76 to 140 ms, on a
busy machine. macOS has the same limits, but was not tried.

Chromium, and every application made with Electron, describes what is in its window only after an assistive
program has asked for the attributes of an object. Skyplane now asks for them. The first look at such an
application that was just started still finds nothing, so actions may wait for a new look right then. The
browser Ardia describes the page apart from its window, and nothing says where the page is in it. There what
was clicked is what got the keyboard or was ticked, if it can be where the click was, and the next target is
right if all of the page was read and is still the same. A click on a text field of the page that already
had the keyboard cannot be told from a click beside it, so a text after it waits for a new look.

**The age of the picture.** The message says "Taken 0.3 s after your last action", and that a missing effect
may still come. That alone was right in 2 of 4 live cases. What helped was to name the purpose of the
earlier actions as well ("Click Export: Clicked (847, 82)"): then the model waited in 6 of 6. It is not
faster when the window opens after 1 s, because refusing the second click took just as long. It counts
when the window needs longer than two answers of the model: with one that opens after 4 s, the version before
gave up in 20 of 20 runs, and now all 20 are right. A wait for an effect
starts with the picture, not with the end of the answer: otherwise slow-app took 8546 ms.

**Typing while the model writes.** The answer's text goes to the keyboard as it is written, from 12
characters on. Held back are the last 13 characters (one less than the longest destructive command), so that every destructive command is read in full
before any part of it is typed, and in mail and chat everything from the first line break on. Nothing is
typed early into a terminal, a password manager or the system settings, nor where nobody can tell which
field has the keyboard. If the answer breaks off, the model hears what was typed already and goes on from
there. In long-text the model needs 1.7 s for the text and the keyboard 4.4 s, about 6 ms a character, so
now typing itself is the longest part. These runs had a load of 24 to 32 from other work on this machine,
the runs before them 3 to 5.

**The pointer starts early.** Once the first click's kind and both numbers are written, the pointer sets
off. The press waits for the whole action, its reason, its safety check and the last look at the screen.
Nothing moves for a click that would need a yes or is forbidden. That took "check, aim and act" from 229 to
167 ms, but the whole request was no faster at first (5562 and 5586): the 220 ms before the look at a result
began only when the model had written its last word. Now they count from the end of the action, so the
application still gets all of them. 10 runs each of the old and the new version at the same time, load 21
to 24. Two equal versions, compared in the same way with 6 runs, differed by up to 104 ms.

**Shorter answers.** The model now writes `["click",511,413,"Click Save"]` instead of
`{"kind":"click","x":511,"y":413,"reason":"Click Save"}`. The reason stays, and it is stricter: a short action
with a value too many or too few, a value of the wrong type or an empty reason does nothing, and neither does
anything after it. Rare actions such as drawings are still objects, and any action may be. Live, one pass of
the 16 cases each: the whole answer was written faster in 14 of them.

**Proposed, not built.**

- *Faster keys.* 6 ms a character is most of long-text by now (4.4 of 6.4 s until the last input). How short
  the pause may get, only real applications can show. A paste is quicker still, but needs the clipboard.
- *Text after a shortcut that puts the keyboard into a field*, such as Ctrl+L in a browser. It could follow
  like a text after a click. It is left out because nothing shows where the focus was meant to go: only the
  model knows what the shortcut does in this application.

### Before and after

`main` at aa6a14e and this branch at a5a2f0c, each scenario 20 times before and right after that 20 times
after, one run at a time. Medians in milliseconds, with the p90 in brackets. The load was 0.6 to 2.8, except
for long-text (before 1.4 to 11, after 11 to 5), slow-app (5 to 10, 10 to 14) and very-slow-app (14 to 7,
7 to 3).

| Scenario | How | Model asked | Whole request before | after | | Until the last input before | after |
|---|---|---:|---:|---:|---:|---:|---:|
| one-screen: click a field, type, press Enter, then one more click | stand-in | 5, now 3 times | 9434 (9451) | 6008 (6052) | -36 % | 7653 | 4216 |
| form: click and fill in two fields | stand-in | 5, now 2 | 9436 (9470) | 4712 (4756) | -50 % | 7504 | 2914 |
| long-text: write 120 words | stand-in | 2 | 9334 (9652) | 7971 (8051) | -15 % | 7536 | 6174 |
| slow-app: the window answers after 1 s | stand-in | 4 | 7363 (7455) | 7135 (7177) | -3 % | 5540 | 5294 |
| very-slow-app: the window answers after 4 s | stand-in | 3, now 6 | gave up in 20 of 20 | 11617 (11666), right in 20 of 20 | | never | 9805 |
| typed: two clicks in two steps | stand-in | 3 | 5498 (5542) | 5318 (5352) | -3 % | 3711 | 3531 |
| spoken: the same by voice | stand-in | 3 | 5895 (5963) | 5737 (5797) | -3 % | 4110 | 3946 |
| after-stop | stand-in | 3 | 5460 (5487) | 5288 (5304) | -3 % | 3672 | 3499 |
| long-talk | stand-in | 3 | 5494 (5528) | 5313 (5343) | -3 % | 3702 | 3521 |
| scroll | stand-in | never | 759 (785) | 761 (797) | same | 494 | 500 |
| label | stand-in | never | 691 (727) | 693 (744) | same | 395 | 393 |
| dictation | real speech recognition, the rest stand-in | 2 | 2982 (3024) | 2983 (3029) | same | | |
| Any of it with real applications under Plasma | laptop only | | | | | | |

The first action of long-text comes after 1615 ms instead of 3146. Apart from very-slow-app before, no run did
anything else than asked.

Later `main` at fd0e2d5 was merged (interface only). one-screen, form, long-text and typed took the same time
with and without it, within 11 ms (6 runs each, side by side).

The live cases, two passes each. The desktop is a stand-in, the model is real:

| | Before | After | How |
|---|---:|---:|---|
| Right | 28 of 32 | 30 of 32 | real model |
| Input done in all cases of a pass | 21 | 16 and 21 | real model |
| First token | 1325 (2703) | 1302 (2282) and 1254 (2671) | real |
| First action written after it | 184 (246) | 136 (202) and 143 (205) | real |
| Whole answer written after it | 425 (548) | 614 (822) and 628 (826) | real |
| Tokens of an answer | 127 (285) | 92 (217) and 105 (301) | real |

An answer takes longer now because it holds up to four actions instead of one. The two that were counted wrong
reached the same result in a way that the cases did not know yet: Ctrl+A in the empty search field before
typing, and Tab instead of a click to get to the password field, where Skyplane stopped. The cases know both
now. The two slow applications, wrong in every pass before, were right in every pass. In one pass the model
chose for "search" and "password" ways that did not count, which is why it shows 16 inputs.

## No closing look

After the last action the model was asked once more, only to say that it was done: about 1800 ms at the end of
every task that it had a part in. Now it may say with the last action that nothing else is left, and the engine reads
on the picture of the result whether that is so (`engine/proof`). Two things count: a field has exactly the typed
text in it, or what was clicked is on now instead of off, or the other way round. The same window
has to be in front, without a new dialog or menu. After anything else the model looks again as before: another button,
Enter, a shortcut, a text of 50 characters or more, of which the outline shows only the beginning, a text with a line break, a text added to an older one, an application or web address that was opened, an action that the user had to allow, and a
window that cannot be read. A change alone does not count, since an error message is one too.

One run at a time, 20 for `typed` after and 6 for all others. Load 1 to 12. Medians of the whole request in milliseconds, all
**stand-in**. No run did anything else than asked. In the stand-in, "Bold" now tells whether it is on, as a real toggle
button does. Both versions of `typed`, `spoken` and `one-screen`, which end with it, were measured with that.

| Scenario | Model asked | Before | After | |
|---|---:|---:|---:|---:|
| spoken | 3, now 2 times | 5698 | 4247 | -25 % |
| typed | 3, now 2 | 5306 | 3861 | -27 % |
| one-screen | 3, now 2 | 5965 | 4514 | -24 % |
| form | 2, now 1 | 4670 | 3217 | -31 % |
| long-text: too long to be read off | 2 | 7775 | 7996, on a busier machine | no gain |

The time until the last input is the same. Live, **real** model and stand-in desktop: 16 of 16 cases right before, and
32 of 32 after in two passes. `cases` counts a turn as ended only if it did end, and also shows where the model called its
answer the last one and the engine looked again. Not measured with real applications.

## Speech to finish

The time from the last word, or from Enter, to the end of the task, for every kind of request. `main` at 48e892c against
this branch.

7 runs each, one at a time. Medians in milliseconds, all **stand-in**. The load was 12 to 0.4 for `main`, highest for `spoken`, and 1 to 4
for this branch, which was measured last, with all of `main` up to 6e439a4 in it.

| Scenario | Model asked | First action before | after | Last input before | after | Whole request before | after | |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| spoken: two clicks in two steps | 2 | 2176 | 1396 | 4007 | 3157 | 4318 | 3357 | -22 % |
| two-names: spoken: "click Save, then click Bold" | 2, now never | 2123 | 641 | 3945 | 981 | 4238 | 1095 | -74 % |
| menu: spoken: open a menu and choose from it | 3, now 1 | 2108 | 1389 | 3930 | 1583 | 5711 | 1720 | -70 % |
| menu-names: spoken: the same, with both names said | 3, now never | 2103 | 650 | 3907 | 857 | 5678 | 990 | -83 % |
| export: spoken: open a dialog, fill in a name, confirm (*) | 4, now 1 | 2177 | 1381 | 6347 | 1805 | 8148 | 2090 | -74 % |
| typed: two clicks in two steps | 2 | 1704 | 1092 | 3546 | 2860 | 3849 | 3090 | -20 % |
| label: typed: "click Save" | never | 406 | 387 | 406 | 387 | 703 | 542 | -23 % |
| scroll: typed: "scroll down" | never | 389 | 371 | 528 | 514 | 794 | 763 | -4 % |
| one-screen: typed: search, then one more click | 2 | 1714 | 1076 | 4236 | 3361 | 4538 | 3552 | -22 % |
| form: typed: click and fill in two fields (**) | 1 | 1720 | 1048 | 2957 | 1590 | 3266 | 1648 | -50 % |
| long-text: typed: write 120 words | 2, now 1 | 1608 | 1040 | 6007 | 2462 | 7812 | 2761 | -65 % |
| slow-app: typed: the window answers after 1 s | 5, now 1 | 1711 | 1094 | 5247 | 2288 | 8741 | 3351 | -62 % |
| very-slow-app: typed: the window answers after 4 s | 9, now 3 | 1709 | 1103 | 9809 | 5295 | 17881 | 11213 | -37 % |
| after-stop: typed, right after a stopped request | 2 | 1675 | 1045 | 3508 | 2832 | 3810 | 3028 | -21 % |
| long-talk: typed, 15th question | 2 | 1715 | 1086 | 3529 | 2873 | 3830 | 3091 | -19 % |

(*) `main` cuts the summary of the window after 1600 characters. In `export` the button of the dialog comes after that, and the stand-in, which
looks at no picture, did not find it. So for this row alone, 3 runs, `main` was given the longer limit of this branch.

(**) Measured again later, 7 runs at load 3 to 5: a click after a text now always waits the 220 ms, since suggestions can come up over
what is clicked. That costs this row about 150 ms.

No other run did anything else than asked. The benchmark is the same for both, with the delays of today, except for the transcript: 340 ms
before (the constant at that time) and 240 after.

### What was changed

| Change | Measured | Before | After |
|---|---|---:|---:|
| **No picture** if the outline describes the whole window, the picture shows nothing as large as an image outside of what is described (`Picture::shows_more`), and only after a step whose effect it shows. The model can ask for the picture (`needsPicture`), and does then get it | live, first token, median of 6 | 1245 ms | 661 |
| **Several clear steps** in one sentence need no model: "click Format, then click Two columns" (`desktop_request/steps`) | stand-in, two-names, whole request | 3265 | 1212 |
| **Plans for what is not on the screen yet**: `clickNamed` waits for a control by its name, so a menu or a dialog is one answer (`engine/follow`) | stand-in, see menu and export above | | |
| **The model foretells what comes up** (`shows`), so the engine sees by itself that a page or a dialog opened | stand-in, see slow-app above | | |
| **All of the text in the field** is read, on this computer only, so a long text needs no closing look | stand-in, long-text, whole request | 3660 | 2692 |
| **The processor instead of Vulkan on the graphics inside it**, and half of the threads | real, 2 s of speech, Cohere | 595 | 236 |
| | real, the same, Moonshine | 416 | 152 |
| **The transcript begins after 100 ms of silence** instead of 200, and an instruction that is clearly complete ends after 300 ms instead of 420 or 560 | by design | | |
| **The user's own `CLAUDE.md`** no longer reaches Skyplane's Claude Code process | fewer words for each question | | |
| **"Answer directly"** in the instructions, since Sonnet thinks before some answers | live cases, first token, 90 % of the cases within | 3592 | 2455 |
| **Keys of a text** 2 ms apart on Linux instead of 10 | stand-in, long-text, whole request | 6606 | 3660 |
| **The pointer** takes less time for its way, 60 to 90 ms | real, 4 ways across a 1080p screen | 140 to 149 | 71 to 86 |
| **A search on a website** is one address: "search YouTube for cats", "google …" | needs no model | | |

The typing speed was tried with Skyplane's own input in headless sway, 741 characters: Chromium (a text area, a field that
draws itself anew, an editable page, and a field that takes 12 ms for each key) lost nothing down to 0.4 ms for each character. A
terminal lost nothing at 1.2 ms and some at 0.4. macOS and Windows keep the 10 ms, since nothing was measured there.

The size of the picture hardly matters: one of half the width gave 1132 ms instead of 1245. A longer outline costs little: 32 ms
more for 100 lines and 90 for 250. So it now has up to 250 lines instead of 65. Haiku answered not sooner than Sonnet without a picture
(707 ms against 661).

The delays of the stand-in are those of now, so older numbers in this file cannot be compared: 660 ms to the
first token without a picture, 1250 with one, and 240 ms for the transcript (340 before).

The live cases, 17 of 17 right, before the 20 newer cases and the newer instructions of `main` were merged. The desktop is a stand-in, the model is **real**, one pass each, median (p90):

| | Before the last changes | After |
|---|---:|---:|
| First token | 1399 (3592) | 1236 (1936) |
| First action written after it | | 173 (323) |
| Whole answer written after it | | 648 (898) |
| Tokens of an answer | (421) | 105 (152) |

"Before" is an earlier state of this branch, without "answer directly" and with a picture in more of the questions. It got 16 of 17: the last
one was a right way that the cases did not know. Where the first token still takes over a second, the model thinks before it answers. Asked for the colour of the tool bar, and to click an icon by its
look, it answered `needsPicture` both times.

Not measured: real applications under Plasma, macOS and Windows. Both of those were only checked by the compiler.

## Skydive

`skydive` gives whole tasks to the real model on a made-up desktop with readable text, and judges how that is in the end.
Before, Skydive had no sign for its end, so Skyplane waited after its last words, or 8 s after an action. Now its last
words begin with `@done`, which ends the task at once. If they come before the effect of the last action was seen, they do
not count, and it is asked to look again. A `hangup` would do too, but came 1.6 to 1.8 s after the words.

The prompt now also asks for all steps on one screen in one plan, for 10 s of patience before an action counts as failed, and
for labels that begin with a word that the safety rules know, such as "delete" for the trash.

One pass over the 18 tasks for each version, seven processes at once, load about 20, **real** model and stand-in desktop.
"Before" still waited 2 s after the last words, not the 1 s of [below](#plans-of-a-model-that-takes-small-steps), so against
that version expect up to a second less of a gain. The two changes were not measured together. Medians in milliseconds:

| | Before | After |
|---|---:|---:|
| Right | 17 of 18 | 17 of 18 |
| First input | 1519 | 1465 |
| Last input | 3374 | 2522 |
| From the last input to the end | 2809 | 803 |
| Whole task | 6020 | 3078 |
| All tasks together | 112 s | 71 s |

Before, "delete" moved the file to the trash without a confirmation. After, OpenAI's own safety check stopped "send", because it
took the `@about` label for text that gets typed. The prompt has since been changed to say that it is not, and `@done` no longer ends a
task at once after a failed action or in one plan with a wait. None of that was measured, since the allowance was used up. One pass is too little to tell the versions apart by how often they are right.

## Reading the controls

How long `outline` takes, **real**: windows of 1400 by 950 (Chromium 159, Electron) and 1000 by 800 (GTK, Qt 6) under
Xvfb. Load 2 to 5. Medians in milliseconds, two rounds of 12 reads each, old and new in turns on the same window. The
bus of the accessibility service is `dbus-daemon` or `dbus-broker`, by distribution.

| Window | dbus-daemon before | After | dbus-broker before | After |
|---|---:|---:|---:|---:|
| Chromium, a page with 700 controls | 88 | 38 | 43 | 37 |
| Electron, the same page | 81 | 32 | 37 | 31 |
| Chromium, a small form | 30 | 14 | 15 | 14 |
| GTK 3, 60 rows | 47 | 20 | 22 | 19 |
| GTK 4, 60 rows | 95 | 75 | 58 | 49 |
| Qt 6, 60 rows | 21 | 22 | 11 | 11 |
| Chromium, a table of 3000 rows | nothing within 400 | 309 | nothing within 400 | 307 |

With 0.6 s between the reads the table takes 170 to 230, since Chromium is then done with the search of the read before.
What the model gets is the same in all windows but the table, of which it got nothing before.

- The bus was busy for 95 % of a read. Applications that offer a connection of their own (Chromium, Electron, GTK 3) are now
  asked past it. Name, description and number of children come in one answer, except from Qt.
- Of more than 32 children only the first are asked for. Chromium takes 200 ms to list 3000.
- What has the keyboard is taken from what was read, or from the last event. Only if neither tells is the application
  asked to search (`GetMatches` of the Collection interface). Chromium goes through the whole page for that, 245 ms with
  the table, and answers nothing else meanwhile.
- **dropped:** `GetMatches` for all controls. It takes as long as that search, returns no names, places or parents, and GTK 4
  does not have it.

## Media, volume and windows without the model

"Pause the music", "volume up" and "maximize this window", typed, are asked of the desktop itself
(`desktop_request/controls`). Before, the model clicked a button for it and then looked once more. 10 runs in each
round, one at a time, the two versions in turn and in the other order in round 2. Medians in milliseconds, with the p90
in brackets, all **stand-in**. No run did anything else than asked. Load at the start of a scenario: 0.7 to 4.5 in
round 1, 0.2 to 0.5 in round 2.

| Scenario | Round | Request to first action, before | after | Whole request, before | after |
|---|---|---:|---:|---:|---:|
| `media` | 1 | 1733 (1764) | 210 (231) | 3575 (3597) | 481 (506) |
| | 2 | 1732 (1751) | 180 (214) | 3572 (3592) | 455 (487) |
| `volume` | 1 | 1757 (1768) | 230 (234) | 3599 (3614) | 508 (529) |
| | 2 | 1743 (1754) | 201 (234) | 3583 (3601) | 495 (530) |
| `window` | 1 | 1740 (1767) | 222 (234) | 3563 (3612) | 543 (574) |
| | 2 | 1736 (1753) | 199 (206) | 3571 (3577) | 503 (544) |
| `scroll`, to compare | 1 | 401 (410) | 408 (437) | 799 (817) | 813 (840) |
| | 2 | 399 (437) | 406 (432) | 803 (822) | 810 (838) |

The model is asked 0 instead of 2 times. That saves about 1.5 s until something happens and 3.1 s in all.

- "Before" is the best case: a window with the right button in it, which the scripted model finds at once. The live model
  was not asked. It has no keys for media and volume.
- Closing a window asks the user first, as Alt+F4 does, so it has no scenario.
- If the window is maximized already, nothing changes. After 1.5 s the model takes over, so this is slower than before.

What the stand-ins for the desktop take was measured with the **real** programs in a container: KWin 6.8.4, Hyprland
0.57.2 nested in it, with a configuration in each of its languages, mpv, and WirePlumber 0.5.21 with an output that plays
nothing. One run each, so these are only rough:

| | Time |
|---|---:|
| Find the player, then tell it | 1 to 3 ms, 1 to 4 ms |
| Read the volume, then change it | 7 to 31 ms, 8 to 39 ms |
| A window changes, until KWin reports it | 24 to 37 ms |
| The same with Hyprland | 7 to 28 ms |

## Plans of a model that takes small steps

Skydive writes several commands at once, but the engine often carried out only the first ones and put off the rest, so
Skydive had to plan them again. Now more of them go on where the screen bears them out (`engine/join`): a text after a Tab that
went to an empty field or after a Return that emptied its own, a key after a key, and a key or text after a wait or a mere
move of the pointer. The rules hold for every model.

**Real** Skydive (`sd-fast`), engine, capture and input, with Chromium test pages in a private headless sway. Seconds for the whole
request, old and new side by side, 26 December 2026. All 20 runs ended in the right state.

| Task | Before | After | Median |
|---|---|---|---:|
| Draft a mail: three fields, with Tab in between | 8.2, 9.1, 9.2 | 6.1, 6.3, 6.5 | -31 % |
| Fill in and submit a form | 12.0, 12.7 | 10.6, 11.8 | -9 % |
| Change a text and save it | 10.7, 13.0 | 10.0, 11.4 | -10 % |
| Three items for a list, then tick one | 11.0, 11.0, 14.3 | 10.0, 11.1, 12.7 | none to be seen |

- The mail needed 2 answers instead of 4. In the list, Skydive plans one item at a time, so there is nothing to join.
- Part of each gain is the wait after Skydive's last words, 1 s instead of 2. In 25 earlier recordings of such words, Skydive went on
  twice, after 146 and 187 ms, and otherwise not at all.
- These runs are first tasks. From the second task on, a session no longer waits for the companion that is chosen in ChatGPT: 0.41 to
  0.71 s here, by design and not measured in a second task.

Plans that Skydive did not make in these tasks, one run each, **stand-in**: a made-up desktop, and a model that takes 1000 ms
for each answer and plans again what was put off.

| Plan | Model asked before | After | Whole request before, ms | After |
|---|---:|---:|---:|---:|
| Three items, each with Return | 4 | 2 | 5471 | 3433 |
| Backspace, five times | 6 | 2 | 7125 | 2330 |
| Select all, then Backspace | 3 | 2 | 3448 | 2445 |
| Down, four times | 5 | 2 | 5897 | 2890 |

Encoding a picture of 1024 by 576 for the video took mostly about 20 ms (**real**), so that was left as it is. **Dropped:** a scroll
after a scroll, since only the last one of an answer is measured and corrected.

## Scripts

How fast a script of the model (`runScript`) reacts, **real**: Skyplane's capture and executor in headless sway 1080p, with a small game in Chromium, without a graphics card. Load 7 to 14. The game measures from the frame in which it changes until it gets the click, so its own drawing is part of the time. Without the first click of each run, which waits for the script to start.

| Game | Clicks | Median | p90 | Longest |
|---|---:|---:|---:|---:|
| A panel turns green | 37 | 28 ms | 59 ms | 111 ms |
| A target of 60 px appears anywhere | 28 | 30 ms | 37 ms | 38 ms |

Hits on a target of 60 px that moves and bounces off the edges, 20 s each:

| Speed | `moving=true` | Hits |
|---|---|---:|
| 466 px/s | yes | 89 of 89 |
| 466 px/s | no | 36 of 114 |
| 933 px/s | yes | 78 of 108 |

## Typing over a selected text

An experiment, off by default: `EngineConfig::types_over_once_selected`, in the app `SKYPLANE_DESKTOP_TYPES_OVER_ONCE_SELECTED=1`,
in the benchmark `loop --types-over-once-selected`. If one answer selects all of a field and then types, the field is asked over
AT-SPI every 10 ms what is selected in it. The text follows without a look once all of it is selected, in the field and window that
had the keyboard before. After the usual 220 ms, or at once if the field does not tell, everything goes on as without the setting.
The same goes for an empty field, and for one that was all selected before Ctrl+A: there nothing shows when the application is done.
macOS and Windows do not tell yet, so nothing changes there.

**Real** windows, input, pictures and controls under Xvfb, with a scripted answer that is there at once: Chromium, Electron, GTK 3
and GTK 4 side by side, 8 runs each way for each field in turns, load 15 at the start and 4 to 7 at the end. Ranges are the
medians of the fields in each window, in milliseconds. The fields that act by themselves are made up.

| Field | Runs each way | Wrong, off | on | "Select all" to first letter, off | on | Turn, off | on |
|---|---:|---:|---:|---:|---:|---:|---:|
| Ordinary: one line, several, 50 000 letters, an editable part of a page | 128 | 0 | 0 | 281–296 | 1–3 | 912–992 | 622–693 |
| A page that is busy for 150 ms | 16 | 0 | 0 | 283–285 | 130–133 | 924–977 | 778–806 |
| Selects by itself 30 ms after Ctrl+A | 32 | 0 | 0 | 282–285 | 13–14 | 854–975 | 661–687 |
| The same after 100 ms | 32 | 0 | 0 | 282–283 | 82–84 | 907–970 | 716–772 |
| The same after 200 ms | 32 | 0 | 0 | 282–283 | 181–187 | 895–962 | 817–874 |
| All selected by the click, and again 100 ms after Ctrl+A | 32 | 0 | 0 | 283–286 | 281–286 | 872–987 | 911–950 |
| Ctrl+A gives the keyboard to another field, or opens a dialog with one | 64 | 0 | 0 | none typed | none typed | 639–754 | 675–762 |

The time counts from the release of Ctrl, about 20 ms after the application got Ctrl+A.

**Stand-in** desktop and model, two rounds of 5 runs each way in turns, one run at a time, load 2 to 9 from other work. Medians of
each round in milliseconds. The made-up field tells of its selection 2 ms after the end of Ctrl+A, as the real ordinary ones did, and
each question takes an assumed 1 ms. All 100 runs did what was asked.

| Scenario | "Select all" to first letter, off | on | Until the last input, off | on | Whole request, off | on |
|---|---:|---:|---:|---:|---:|---:|
| replace, one field | 253, 256 | 7, 7 | 1729, 1765 | 1423, 1430 | 1827, 1886 | 1482, 1489 |
| replace-two, a form | 255, 255 | 7, 7 | 2631, 2574 | 2039, 2059 | 2734, 2671 | 2110, 2127 |
| rewrite, 120 words | 256, 277 | 7, 7 | 2630, 2629 | 2520, 2541 | 2854, 2829 | 2818, 2836 |
| form, without the pair | | | 1597, 1650 | 1592, 1596 | 1655, 1707 | 1651, 1652 |
| one-screen, without the pair | | | 3278, 3239 | 3232, 3238 | 3482, 3417 | 3407, 3414 |

A long text gains little in the end, since the model is still writing it.

Before this, the text followed at once, without asking (commit `9526e7d`). That was as quick, but of the runs with fields that act by
themselves 92 of 96 lost text and 64 of 64 typed into the wrong field.

**Qt, and a field that moves the keyboard late.** Measured in the same way later: Qt Widgets and Qt Quick 6.11 side by side, load 5
at the start and 1 at the end, then the other four windows, load 1 to 4. 8 runs each way for each field.

| Field | Runs each way | Wrong, off | on | "Select all" to first letter, off | on | Turn, off | on |
|---|---:|---:|---:|---:|---:|---:|---:|
| Qt, ordinary: one line, and several in Qt Quick | 40 | 0 | 0 | 282–305 | 2–4 | 923–1127 | 650–880 |
| Qt Widgets, several lines (*) | 8 | 0 | 0 | none typed | none typed | 1709 | 1722 |
| Qt, selects by itself 30 ms after Ctrl+A | 16 | 0 | 0 | 300–307 | 13–16 | 971–983 | 696–713 |
| Qt, the same after 100 ms | 16 | 0 | 0 | 293–304 | 87–89 | 973–976 | 741–773 |
| Qt, the same after 200 ms | 16 | 0 | 0 | 292–304 | 185 | 970–985 | 866–879 |
| Qt, all selected by the click, and again 100 ms after Ctrl+A | 16 | 0 | 0 | 285–304 | 295–302 | 962–994 | 979–983 |
| Qt, Ctrl+A gives the keyboard to another field, or opens a dialog with one | 32 | 0 | 0 | none typed | none typed | 747–812 | 758–801 |
| **Selects at once, and gives the keyboard to another field 100 ms later:** Qt | 16 | 0 | **16** | none typed | 1–3 | 762–769 | 866–885 |
| The same in Chromium, Electron, GTK 3 and GTK 4 | 32 | 0 | **30** | none typed | 2 | 714–785 | 890–923 |

(*) `QPlainTextEdit` and its inner part both say over AT-SPI that they have the keyboard. Skyplane takes the inner one, which is no
text field, so the text waits for a new look with and without the setting.

In the last two rows typing starts while the first field is still selected, and its 24 letters are not all out when the keyboard moves:
the first 10 to 20 replace the text of the right field, and the rest goes into the other one. The usual pause sees the move and types
nothing. In 2 of 48 runs the text was out before the move. The other fields of the four older windows were right again in all 336 runs
each way. In a trial round before, on a busier machine (load 11), one run without the setting lost text in Electron, in the field that
selects 30 ms late.

**A guard on the keyboard.** The setting now also asks before each letter whether the same field and window still have the keyboard,
until the usual 220 ms after Ctrl+A are over (`engine/watched`). If not, or if the field does not tell, the text stops there, and
the model hears how much was typed. This is stricter than to listen for focus events or to ask between chunks. **It is not enough: 21 of
48 runs in the field that moves the keyboard late were still wrong**, after 46 of 48 without it. The setting stays off.

All six windows side by side, 8 runs each way for each field, load 6 at the start, up to 8, and 2 at the end. "Cut short" means that the
right field holds only the beginning of the new text, no other field changed, and the engine knows it. The old text is lost then, while
the pause leaves it as it was.

| Field | Runs each way | Wrong, off | on | Cut short, on | "Select all" to first letter, off | on | Turn, off | on |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Ordinary: one line, several, 50 000 letters, an editable part of a page | 168 | 0 | 0 | 0 | 283–321 | 2–10 | 945–1196 | 670–922 |
| Qt Widgets, several lines (as above) | 8 | 0 | 0 | 0 | none typed | none typed | 1713 | 1700 |
| A page that is busy for 150 ms | 16 | 0 | 0 | 0 | 294–298 | 133–137 | 959–976 | 788–881 |
| Selects by itself 30 ms after Ctrl+A | 48 | 0 | 0 | 0 | 288–302 | 14–21 | 931–1031 | 690–824 |
| The same after 100 ms | 48 | 0 | 0 | 0 | 284–301 | 85–91 | 959–1029 | 770–889 |
| The same after 200 ms | 48 | 0 | 0 | 0 | 282–305 | 180–195 | 950–1058 | 808–932 |
| All selected by the click, and again 100 ms after Ctrl+A | 48 | 0 | 0 | 0 | 283–298 | 285–305 | 928–1019 | 932–1053 |
| Ctrl+A gives the keyboard to another field, or opens a dialog with one | 96 | 0 | 0 | 0 | none typed | none typed | 697–821 | 716–815 |
| **Moves the keyboard after 100 ms:** GTK 3 and GTK 4 | 16 | 0 | **0** | 16 | none typed | 3–4 | 704–735 | 820–829 |
| The same in Qt Widgets and Qt Quick | 16 | 0 | **5** | 11 | none typed | 7–11 | 769–789 | 834–891 |
| The same in Chromium and Electron | 16 | 0 | **16** | 0 | none typed | 3–5 | 753–773 | 881–902 |

A round of 16 runs in each window with only the last field, before that and with the same code: wrong in 32 of 32 runs in Chromium and
Electron, 10 of 32 in Qt and 3 of 32 in GTK. So the 0 for GTK above is luck in part.

Two things remain. In GTK and Qt one letter goes astray if the keyboard moves between the answer and the key. In Chromium and Electron
two to four do, since they tell of the move only some letters later. No question before a key can close the first gap, and to wait until
each letter shows in the field could at best bring the second down to one letter. A text that is given to the field itself over AT-SPI,
and not to whatever has the keyboard, would have no such gap. See the next section.

**Stand-in**, two rounds of 5 runs each way, one run at a time, load 5 to 1. Medians of each round in milliseconds. All 40 runs did what
was asked. A question takes an assumed 1 ms here, too.

| Scenario | "Select all" to first letter, off | on | Until the last input, off | on | Whole request, off | on |
|---|---:|---:|---:|---:|---:|---:|
| replace, one field | 276, 256 | 12, 12 | 1725, 1736 | 1547, 1533 | 1821, 1793 | 1624, 1607 |
| replace-two, a form | 276, 279 | 11, 11 | 2682, 2638 | 2207, 2215 | 2785, 2759 | 2270, 2270 |

So the first letter still comes about 280 to 310 ms sooner in ordinary real fields, and 245 to 270 here. The questions make the typing itself
slower: the real turns there end 164 to 304 ms sooner, with a median of 272.

Not covered: Firefox, which was not installed, and a selection that only looks whole over AT-SPI. How common fields with a Ctrl+A of
their own are was not measured.

```sh
ELECTRON=/path/to/electron crates/cg-bench/windows/replace.sh target/release/skyplane-desktop-bench 8
# Only the field that moves the keyboard late:
FIELDS=MovesLate ELECTRON=/path/to/electron crates/cg-bench/windows/replace.sh target/release/skyplane-desktop-bench 16
```

## Giving a field its new text directly

An experiment, off by default: `EngineConfig::sets_text`, in the app `SKYPLANE_DESKTOP_SETS_TEXT=1`, in the benchmark
`loop --sets-text`. If one answer selects all of a field and then types, "select all" waits until the text is written whole. The field
then gets it over AT-SPI (`EditableText.SetTextContents`), is asked for its text until it is the new one, and neither Ctrl+A nor a letter
is pressed (`engine/replace`). Both are typed as without the setting if the field has no `EditableText`, does not take the text or does
not hold just that within 250 ms, if the text needs the user's yes, or if it has a tab, or a line break for a single line. The field is
the one that had the keyboard at the last look. It does not matter where the keyboard goes after that. macOS and Windows always type.

**Real** windows as above, all six side by side, 8 runs each way for each field in turns, load 2 at the start, up to 6, and 2 at the end.
Ranges are the medians of the fields in each window, in milliseconds. "Until done" counts from the first key of Ctrl+A to the last
letter, or from the question to the field until it told that it has the text.

| Field | Runs each way | Wrong, off | on | Given directly | Until done, off | on | Turn, off | on |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **GTK 3 and 4, Qt Widgets and Quick**, ordinary: one line, several | 88 | 0 | 0 | 88 | 429–489 | 1–8 | 925–1206 | 482–728 |
| Selects by itself 30, 100 or 200 ms after Ctrl+A | 96 | 0 | 0 | 96 | 441–496 | 2–6 | 945–1044 | 491–585 |
| All selected by the click, and again 100 ms after Ctrl+A | 32 | 0 | 0 | 32 | 448–474 | 2–5 | 932–995 | 479–539 |
| Ctrl+A gives the keyboard to another field, or opens a dialog with one | 64 | 0 | 0 | 64 | none typed | 2–8 | 719–845 | 508–607 |
| **Moves the keyboard 100 ms after Ctrl+A** | 32 | 0 | 0 | 32 | none typed | 2–6 | 674–776 | 474–583 |
| Qt Widgets, several lines (no text field for Skyplane, as above) | 8 | 0 | 0 | 0 | none typed | none typed | 1744 | 1705 |
| **Chromium and Electron**, every field that keeps the keyboard | 160 | 0 | 0 | 0 | 428–483 | 420–476 | 942–1046 | 949–1029 |
| The same, fields that move it, at once or late, or open a dialog | 48 | 0 | 0 | 0 | none typed | none typed | 766–810 | 771–813 |

**Chromium 159 and Electron 38 always fall back.** None of their fields has `EditableText`: not an input, a text area or an editable part
of a page. So nothing changes there, for better or worse. The turn that types nothing leaves the field as it was, and the model looks again.

The field that moves the keyboard late once more, 8 runs in each window with all three ways in turns: with the guard above 24 of 48 were
wrong and 24 cut short. Without the setting 48 of 48 were held back. With the text given directly none was wrong: 32 of 32 right in GTK
and Qt, and 16 of 16 held back in Chromium and Electron.

**What the application hears.** Checked in each run that a handler saw the new text:

| Window | Typed | Given directly |
|---|---|---|
| Chromium, Electron | `beforeinput`, `input` | never given; typed, so the same |
| GTK 3 and 4 | `changed` | `changed` |
| Qt Quick, one line | `textChanged`, `textEdited` | `textChanged`, `textEdited` |
| Qt Quick, several lines | `textChanged` | `textChanged` |
| Qt Widgets, `QLineEdit` | `textChanged`, `textEdited` | **only `textChanged`** |

`textEdited` is what an application listens to if it wants to hear of the user's changes only. One that does misses the new text.

**Ctrl+Z gets worse** for a user who presses it. A probe did that after `SetTextContents`:

| Field | After Ctrl+Z |
|---|---|
| Qt Quick, one line | the old text, as after typing |
| Qt, several lines | empty, and the old text after a second Ctrl+Z |
| `QLineEdit` | nothing happens, the old text is lost. After typing it comes back |
| GTK 4 | nothing happens. After typing, Ctrl+Z goes back in steps |
| GTK 3 | nothing happens, also after typing |

"Undo that" no longer presses Ctrl+Z after such a text, see the next section. "Undo" alone still does.
`DeleteText` and `InsertText` keep the undo of a GTK 4 text view, but not of the one-line fields.

**Stand-in**, two rounds of 5 runs each way in turns, one run at a time. Medians of each round in milliseconds. To give a text takes an
assumed 6 ms.

| Scenario | Until the last input, off | on | Whole request, off | on |
|---|---:|---:|---:|---:|
| replace, one field | 1721, 1766 | 1431, 1440 | 1836, 1884 | 1546, 1544 |
| replace-two, a form | 2694, 2710 | 2063, 2053 | 2816, 2830 | 2183, 2174 |
| rewrite, 120 words | 2702, 2641 | 2605, 2617 | 2890, 2864 | 2875, 2872 |

All 60 runs did what was asked. A long text gains nothing, and it shows only once all of it is written: the first change on the screen
comes about 1.3 s later than when it is typed along.

Not covered: Firefox and LibreOffice, which were not measured, and fields that change a text after they took it.

```sh
ELECTRON=/path/to/electron crates/cg-bench/windows/replace.sh target/release/skyplane-desktop-bench 8
FIELDS=MovesLate WAYS=pause,poll,set ELECTRON=/path/to/electron crates/cg-bench/windows/replace.sh target/release/skyplane-desktop-bench 8
```

### "Undo that" after a text given directly

Part of the same setting. All of the old text is read right before the field gets the new one, and is kept with the step. "Undo that" gives
it back with the same call, without the model, if the same field in the same window still has the keyboard, the user did nothing since and
the field still holds just the new text. If not, the model gets the request, with the old text if that is short and holds no secret. A field
whose old text could not be put back is typed into as before, such as one with a tab or a picture in it. After a typed text, "undo that"
still presses Ctrl+Z.

**Real** windows as above, 8 runs each way for each field, the four toolkits side by side, load 5 at the start and 2 at the end. The fields are
two of one line, one of several, the one that selects 100 ms late and the one that moves the keyboard late. "Undone" means that every field
of the window held its old text again. The last two columns leave out the field that moves the keyboard, which is never typed into. Times are the range of the medians of the fields, in milliseconds.

| Window | Undone after typing | after a text given directly | "Undo that" after typing | after a text given directly | of that, until the field has it | Turn that replaces, typed | given directly |
|---|---:|---:|---:|---:|---:|---:|---:|
| GTK 3 | 0 of 32 | **40 of 40** | 388–402 | 149–170 | 1–2 | 934–964 | 484–504 |
| GTK 4 | 0 of 32 | **40 of 40** | 367–405 | 146–168 | 1–2 | 876–952 | 456–502 |
| Qt Widgets, one line | 24 of 24 | **32 of 32** | 407–417 | 165–199 | 4–6 | 949–995 | 530–543 |
| Qt Quick | 24 of 32 | **40 of 40** | 391–401 (*) | 145–158 | 1–2 | 939–1150 | 493–719 |

(*) Without the text area, where the 8 failures are: there Skyplane pressed nothing and asked the model, since it reads one line end too many.
In GTK 4 one Ctrl+Z took back only the last word. The model, which would go on from there, does nothing in this benchmark, so the times
after typing leave out its look. After a text given directly it was never asked.

The turns that replace a text are 385 to 496 ms shorter, with a median of 443 over the 15 fields that both ways fill, so reading the old text
costs nothing that shows. In Qt Widgets the text area is still no text field for Skyplane, and neither way fills it. No text was wrong.

Chromium and Electron still type, and "undo that" presses Ctrl+Z there: 48 of 48 undone, 24 with the setting and 24 without.

Other old texts, 4 runs in a one-line field and a text area: an empty field was emptied again in 28 of 28 runs, and 27 500 letters came back in 20
of 20, 15 to 31 ms after the question. GTK 3 is missing from the second, because the window of the benchmark gets too wide for it.

**Stand-in**, two rounds of 4 runs each way in turns, one run at a time, load 1 to 2. All 32 runs did what was asked.

| Scenario | Until the last input, off | on | Whole request, off | on |
|---|---:|---:|---:|---:|
| replace, one field | 1725, 1740 | 1442, 1415 | 1829, 1859 | 1538, 1530 |
| replace-two, a form | 2619, 2594 | 1996, 2029 | 2714, 2705 | 2098, 2143 |

What is still worse than typing: Ctrl+Z pressed by the user, and `textEdited` in Qt Widgets. Formatted text loses its format, which was not
measured.

```sh
FIELDS=First,Second,Area,Late100,MovesLate crates/cg-bench/windows/replace.sh target/release/skyplane-desktop-bench 8 gtk3 gtk4 qt-widgets qt-quick
OLD= FIELDS=First,Area WAYS=set crates/cg-bench/windows/replace.sh target/release/skyplane-desktop-bench 4 gtk3 gtk4 qt-widgets qt-quick
```

## To confirm on a Plasma laptop

`SKYPLANE_DESKTOP_TRACE=1 skyplane-desktop` prints the stages of every request when it ends.

1. **Pictures.** "screen captured" should take under 50 ms on a still screen. While a 4K video plays,
   the `skyplane-desktop` process should need less than a fifth of one core more than before. If no picture
   comes within 50 ms the last one counts as current, so watch for clicks into a dialog that opened
   at that moment.
2. **Clicks and scrolls.** The stages from "first action parsed" to "input dispatched" were 306 ms for
   a click and 492 for a scroll. Clicks have to land in GTK, Qt and Electron applications: the pause
   before a press now includes the last look at the screen.
3. **Slow applications.** The next step starts from the picture that is taken 220 ms after an action,
   and no longer from one about 130 ms later. Watch for "Skipped stale action" after something that
   opens slowly.
4. **Local clicks.** "Click" and a label should skip "model request sent" in Kate, Firefox and Dolphin.
   Windows with a list of more than 32 entries, without accessibility data, or partly covered by
   another window still ask the model, and so do buttons that are switched off or out of view.
5. **Places in the picture's pixels.** On a scaled display, a click by the model should land in the
   middle of small buttons. Before, the places it was given did not match its picture there.
6. **Stopping.** Escape, then another request: "first token" should be like that of any other request.
7. **Joined actions.** "Search for ... and press Enter" and a form of two fields should need one answer of
   the model ("model request sent" once, and once more to look) in Dolphin, Kate and Firefox. Where it
   asks again after each action, the application does not name its focused field.
   Watch that Enter waits when suggestions open.
8. **Text while the model writes.** A dictated paragraph should start to appear in Kate about a second
   before the answer is complete, with nothing missing, doubled or in the wrong order. Escape in the middle has
   to stop it at once.
9. **The pointer starts early.** It should set off for the first button while the bar still thinks, and must
   not press before the bar names the click. Nothing should move for a click in a mail or chat window.
10. **Waiting.** After a click on something that opens slowly, such as LibreOffice from Dolphin, the model
    should wait and not click again.
