<p align="left">
  <img src="assets/icon.svg" width="64" height="64" alt="Skyplane">
</p>

# Skyplane

**Skyplane is an open source alternative to OpenAI's Skydive, for Linux, macOS and Windows.** Say or type what you want done. Skyplane looks at your screen, then uses the mouse and keyboard to do it in the apps you already have.

It runs on the AI subscription you already pay for, such as Claude or ChatGPT, or on an API key. Your speech is turned into text on your own computer, unless you choose a speech service.

![Skyplane adding an event in GNOME Calendar. Its pointer is on 8 January with the label "Select Friday 8 January", a window for the new event is open, and the bar at the bottom says "Working".](assets/screenshots/calendar-task.png)

[Download](https://github.com/theoneand33/Skyplane/releases/latest) · Install on [Linux](linux/README.md#install), [macOS](#installation-on-macos) or [Windows](#installation-on-windows) · [All features](FEATURES.md) · [What you can say](#controls--shortcuts)

## What it does

- Opens apps and websites, clicks, scrolls, types and fills in forms. At "open Firefox and search for cats", Firefox opens before you finish the sentence.
- Asks you before it deletes files, makes a payment or sends mail from a mail app. In a chat or in webmail, it sends without asking if you told it to send.
- Stops when you move the mouse or start talking. On macOS and Windows, pressing any key stops it too.
- Understands commands in English and Spanish.
- Runs on Wayland: KDE Plasma, GNOME, Hyprland, Sway, COSMIC and niri.

| ![Skyplane's text field below a calendar, with the instruction "Add dinner with Maya on Friday 8 January, 7 to 9 pm".](assets/screenshots/text-field.png) | ![Skyplane asking "Allow action in Calendar?" for "Delete Event", with the buttons Cancel and Allow.](assets/screenshots/confirmation.png) |
|---|---|
| Type an instruction, or say it. | Skyplane asks before it deletes an event. |
| ![Skyplane's agent settings with the subscriptions ChatGPT, Claude, OpenCode and Antigravity. Claude is active.](assets/screenshots/subscriptions.png) | ![The API keys in the same settings, with fields for OpenRouter, Anthropic Claude, Google Gemini and OpenAI.](assets/screenshots/api-keys.png) |
| Use a subscription you already have. | Or paste an API key. |

## Compared with OpenAI's Skydive

| | Skyplane | OpenAI Skydive |
|---|---|---|
| Linux | Yes, on Wayland | No |
| macOS | 14 or later, Apple Silicon | 26 or later |
| Windows | 11, and 10 from version 2004 | 11, and 10 from version 2004 |
| AI | Claude, ChatGPT, Gemini, OpenRouter, Cursor and others | ChatGPT |
| What you need | A subscription or API key for one of those | ChatGPT plus (until January), ChatGPT Pro, or a Premium seat in ChatGPT Business |
| Where | Anywhere your AI provider works | Pro leaves out the EEA, the UK and Switzerland |
| Source code | Open, MIT license | Closed |

ChatGPT Plus and Business Standard seats can try Skydive for up to an hour a week until 2 January 2027. OpenAI is rolling this trial out gradually, and for Plus it leaves out the EEA, the UK and Switzerland. The Skydive details come from OpenAI's [help page](https://help.openai.com/en/articles/20001745-using-skydive-on-your-mac), [documentation](https://learn.chatgpt.com/docs/features/skydive) and [announcement](https://openai.com/index/meet-skydive/) in December 2026. Skyplane is an independent project and is not affiliated with OpenAI.

## Installation on macOS

1. Download the disk image (`.dmg`) from [the latest release](https://github.com/theoneand33/Skyplane/releases/latest). Or [build it](#building-from-source).
2. Open the disk image and drag **Skyplane.app** into **Applications**. To replace an older copy, quit it first. The disk image is not notarized: allow the first start in System Settings, Privacy & Security.
3. Launch Skyplane and complete the setup.
   - **Agent:** Use a detected subscription or choose **Configure manually** to connect an API key or local ACP agent.
   - **Permissions:** macOS asks for Screen Recording and Accessibility the first time you share the screen, and for the microphone the first time you talk. Open Skyplane again after you allow Screen Recording.
   - **Voice:** Download **Cohere Transcribe 2 Nano** (default), pick another local model, or use a [speech service](#speech-services) with your own API key.

Skyplane has no Dock icon. Its icon in the menu bar, or on Windows in the notification area, brings the bar back, and so does opening the app again.

## Installation on Windows

For Windows 11, and Windows 10 from version 2004, on x86-64.

1. Download the setup program (`-setup.exe`) from [the latest release](https://github.com/theoneand33/Skyplane/releases/latest). Or [build it](#on-windows).
2. Run it. It installs for you alone, so Windows asks for no administrator. The setup program is not signed: SmartScreen warns about it, and **More info → Run anyway** goes on.
3. Start Skyplane from the Start menu and complete the setup.
   - **Agent:** as on macOS. Skyplane finds Claude Code, Codex and the others whether they came from an installer or from npm.
   - **Sharing:** Windows has no question of its own about the screen, the mouse and the keyboard. With **Live screen context** on, talking or sending an instruction shares them. Turn it off in **Settings → Access** to be asked each time.
   - **Microphone:** if Windows blocks it, allow desktop apps in Settings, Privacy & security, Microphone.

Skyplane [updates itself](#updates). You can also run a new setup program: it ends the running Skyplane first. Remove it in Windows Settings, Installed apps. Your settings, memory and voice models stay in `%LOCALAPPDATA%\Skyplane`, and API keys in Credential Manager.

What Windows keeps from Skyplane:

- Programs that run as an administrator take no input from it. It also stops at the questions of User Account Control and at the lock screen.
- While the desktop is shared, Skyplane's bar and drawings are missing in screenshots and recordings, your own too. That is how the model does not see them.
- Windows 10 draws a yellow border around a shared screen.

## When something is cut off

Say or type **"continue"**, or press **Continue** in the notice or the text field. Skyplane goes on with the last instruction that did not end: you took the mouse, pressed Stop, a noise got in the way, the model could not be reached, or Skyplane itself was closed. It writes down each step as it goes, looks at the screen again, and does only what is left. You can ask for something else in between. An action that you denied is not tried again.

If something fails, the notice says why and has a **Retry** button. It also leaves out what is done already.

If you pause in the middle of a sentence, as in "write an email to…", Skyplane waits three seconds for the rest and takes both parts as one instruction. Tap the talk key to send it off at once. If the microphone or the speech service fails while you talk, what it understood so far is in the text field.

## Coming from Cloudglide

Nothing is taken over from Cloudglide: settings, memory, voice models and API keys start over.

## Updates

Skyplane asks GitHub for a new release when it starts and every six hours after that. Where it can install the release itself, it downloads the file for your system. It keeps the file only if it has the checksum that GitHub names for it.

| Installed from | What happens |
|---|---|
| Windows setup program, `.AppImage`, `.tar.gz` | The new version is installed the next time Skyplane starts, or at once with **Settings → General → Restart to update** |
| `.deb`, `.rpm` | A notification tells you. Download the new package from [the latest release](https://github.com/theoneand33/Skyplane/releases/latest) and install it like the first one |
| macOS disk image | A notification tells you. After **Restart to update**, macOS asks for the permissions again, because the releases are not signed with a Developer ID. If Skyplane is still in the lists for Screen Recording and Accessibility but cannot use them, remove it there and allow it again |
| Anything else, or a folder that you cannot write to | A notification tells you. Update it the way you installed it |

If your Linux or macOS computer cannot run a new version, for example because its system is too old, the old one stays. Turn this off with **Settings → General → Automatic updates**. **Check for updates** still works then.

## Connect an agent

Open **Settings → Agent** or choose **Configure manually** during setup.

### Subscriptions

Skyplane uses your signed-in CLI. Credentials stay with that tool.

- **Claude** via Claude Code
- **ChatGPT** via Codex
- **OpenCode**, **Antigravity**, **Cursor** and **Devin** via ACP
- **Custom ACP** for another signed-in local agent
- **Skydive**, unofficially. See below

#### Skydive

Skyplane can hand a task to OpenAI's own Skydive model. Sign in to ChatGPT with Codex, then choose a Skydive model in **Settings → Agent**. Skyplane never chooses it by itself.

> [!WARNING]
> **This is unofficial, and there is a small chance that OpenAI bans your account for using it.** Check that OpenAI's terms allow it. OpenAI has no public interface for Skydive, so it can also change or stop working at any time.

- Unlike the other subscriptions, Skyplane reads the ChatGPT sign-in that Codex keeps on your computer, and sends it to `chatgpt.com` only. It does not change or copy it.
- Each task is one session, which uses the Skydive allowance of your account. The session ends with the task, or after 30 seconds without a step.
- During a session, OpenAI receives a live video of the shared screen that the pointer is on while Skydive decides, and the last picture in between. Password managers, system prompts and focused password fields are left out, as in every picture. It gets no sound.
- Skyplane gives its own name and system. Skydive knows only the key names of macOS and Windows, so on Linux Skyplane asks for those of macOS and says that it is Linux.
- Skyplane's safety rules and confirmations apply to each action. Skydive does not say what a click is for, so Skyplane goes by the name of what is clicked, and asks Skydive to announce clicks that delete, buy or send something. Where neither says so, there is no confirmation. Watching in the background needs another agent.

### API keys

- **OpenRouter**
- **OpenCode Go** with a subscription key
- **OpenAI API**
- **Claude API** from Anthropic
- **Gemini API** from Google

#### OpenRouter, Anthropic and Gemini

Open **Settings → Agent**, find your provider, paste its API key and choose **Connect**. After the access check, Skyplane saves the key in the system's keychain, which on Windows is Credential Manager. Choose a model from that row to switch agents. **Remove** deletes that provider's saved key. Each connection uses its own entry.

These APIs can charge for use separately from a chat subscription. A successful key check does not guarantee access to every model. For a visual task, the selected provider receives a screenshot and context. OpenRouter may route the request to another model host.

#### OpenCode Go

Open **Settings → Agent → OpenCode Go** or **Configure manually** in setup. Paste the API key from the workspace with your [Go subscription](https://opencode.ai/docs/console/go/) and choose **Connect**. Skyplane verifies access using the Go usage endpoint before saving the key in the system's keychain. The check sends no screenshot. Choose a vision model from the menu or leave Kimi K3 selected. **Remove** deletes the saved key. Access and quotas depend on the workspace. Check its **Use balance** setting if you want to avoid charges beyond the included allowance.

The integration uses the Go chat endpoint, identifies Skyplane and keeps a session identifier for each task. Screen-based requests send the selected display and context to the provider. Local commands can run without a model request.

Open the composer with `Command + Shift + J`, or `Ctrl + Shift + J` on Windows, or right-click the bar to open **Settings**. The bar can be dragged anywhere on the screen and snaps to the middle. With **Settings → General → Minimal mode** it shows only its mark until you point at it.

Pin an instruction you use often: press the star in the composer to keep the one you typed, or the last one. A click on a pinned instruction carries it out, and its own star removes it. There is room for six. They are kept in the settings file on your computer.

## Controls & Shortcuts

| Action | Shortcut or command. On Windows Command is Ctrl, and Option is Alt |
|---|---|
| Talk | Hold `Control + Space` while you speak: letting go sends it and closes the microphone |
| Keep listening | Tap `Control + Space` or click the mic button. Tap again to stop |
| Type | `Command + Shift + J` or click the bar |
| Stop or interrupt | `Control + Option + Space`, move the mouse, or speak again. On macOS and Windows, any other key too |
| Repeat the last instruction | `Control + Option + R` |
| Turn off voice mode | `"stop listening"`, `"turn off"`, `"apágate"`, `"deja de escuchar"` |
| Open | `"open Firefox"`, `"switch to Spotify"`, `"go to example.com"`, `"abre YouTube"` |
| Press keys | `"press ctrl shift T"`, `"press Enter"`, `"press the down arrow"`, `"pulsa control C"` |
| Find on page | `"find X on this page"`, `"busca la palabra X en esta página"` |
| Scroll | `"scroll down a tiny bit"`, `"scroll to the bottom"`, `"keep scrolling"`, then `"a bit more"`, `"too far"`, `"stop"`, `"baja una página"` |
| Media & volume, on Linux | `"pause the music"`, `"next song"`, `"volume up"`, `"mute"`, `"sube el volumen"` |
| The window in front, on Plasma and Hyprland | `"maximize this window"`, `"minimize this window"` (Plasma), `"close this window"`, which asks first |
| Undo Skyplane's last step | `"undo that"`, `"take that back"`, `"deshaz eso"`. `"undo"` alone presses the undo shortcut of the application |
| Be told later | `"tell me when this download finishes"`, `"stop watching"`, `"avísame cuando termine"` |
| Smooth zoom | `"zoom in"`, `"zoom out"`, `"acerca"`, `"aleja"` |
| Tabs & navigation | `"new tab"`, `"close tab"`, `"reload"`, `"go back"`, `"save"`, `"undo"`, `"copy"` |

Change the keys in **Settings → Access**: click a shortcut and press the new ones. On Linux this works on Hyprland; other desktops have them in [their own settings](linux/README.md#shortcuts).

Skyplane begins while you are still talking: it opens Firefox at "open Firefox and search for", and goes back to the window you were in if you then ask for something else.

Routine prompts sent to the active chat execute directly. Sensitive or destructive actions (such as deleting files, sending external mail, broadcasts, or payments) ask for confirmation first (`"yes"`, `"sí, dale"` to allow; `"no"`, `"cancel"` to stop). On the keyboard, `Command + Return` allows and `Escape` cancels; on Linux and Windows it is `Ctrl + Enter`.

A task may take 14 steps, each of them a look at the screen and what follows from it. If it needs more, Skyplane asks for another 14 in the same way and goes on where it is once you allow them. After a "no" you can still say "continue" later.

### Watch tasks

Say or type “tell me when this download finishes”, “let me know when the build is done” or “avísame cuando termine la exportación”. Skyplane watches in the background and sends you a notification once it has happened, or once it has failed. You can use the computer and give other instructions meanwhile.

- It looks at the shared screen, so the window has to be visible now and then. Downloads are the exception: Skyplane also looks at your downloads folder, so they can finish behind another window or a locked screen.
- While it watches, the bar says **Watching**. Point at it to see what for. Turning off the microphone does not end it. “Stop watching”, “stop watching the download”, Stop and the end of screen sharing do.
- The model is asked only when something on the screen or in the folder has changed, at most every few seconds and mostly far less often. It gets a screenshot and the names, sizes and times of new files in the downloads folder. With an API key each look costs money. Windows that seem private, such as a bank or a password manager, are left out.
- Up to five things can be watched at once, each for up to 12 hours. They end when Skyplane quits.
- It only tells you. For “when it is done, close the window”, Skyplane waits instead, for up to five minutes.

### Natural writing

Skyplane has a small version of the Humanizer skill built in. When you ask it to write an email, a message or a post, it leaves out the usual signs of AI writing and follows your own style if some of your writing is on the screen. Say “make this sound human” to rewrite a text that is there. All of it has to be in view, so take a long one in parts. What you dictate is typed as you say it.

### Saved routines

Teach a task of several steps once, then have it done by its name. All of this works by voice and in the text field, in English and Spanish:

1. Say “teach a routine”.
2. Give the steps one at a time, as ordinary instructions. Skyplane carries out each one, and keeps those that work.
3. Say “save the routine as morning setup”, or “cancel the routine”. A name that exists already is replaced.

“Morning setup” or “run my morning setup” then does all the steps. You can also ask for it as a part of something else, such as “do my morning setup and then open the budget”: the model knows your routines and runs the one you mean.

- Skyplane keeps what you asked for and what it did, in words, and no places on the screen. A step that only opens or switches to an app or website runs without the model, and the next step waits until it is in front. If it doesn't show up in time, the model takes over. For every other step the model looks at the screen as it is then. If a step does not fit or does not work, the routine stops there and says why.
- Risky actions ask for confirmation each time. If the model chose the routine as a part of something else, sending a message asks too.
- Stop, Escape, the mouse or a new instruction end a routine at once.
- **Settings → Memory** lists the routines, and there you can delete them. For each step a routine also holds which app was in front, which button or switch was clicked, by its label, which keys were pressed and what was opened. It holds no titles of windows and nothing that is written in a field. A text that was typed, and the name of a link or list item, is kept only if you said it in that step.
- `skyplane-desktop dry-run` compares what Skyplane would have done from these recorded actions with what the model did, for each time a routine ran. It is only a comparison and changes nothing in how the routine runs. Steps that only open something run without the model already, so they are left out.

### Paused apps

**Settings → Access → Paused apps** is a list of the apps that Skyplane keeps out of. Type a part of an app's name and choose it. A change counts from the next action on, also in the middle of a task.

- Skyplane does not click or type in a paused app, open it, bring it to the front or change what it plays. If it is your default browser, Skyplane opens no web addresses.
- It takes no picture of a screen while a paused app is open there, also behind another window. Minimize the app to use Skyplane on that screen. Another screen without the app still works.
- On niri, labwc, Wayfire and similar desktops, Skyplane is not told where windows are, so an open paused app keeps it from every screen.
- Only the app's own windows count. A notification from it, its page in a browser, or its preview in a window overview can still be in a picture.

### History

**Settings → History** lists what Skyplane heard and what you wrote to it, and every click, text, key press and opened application, the latest first. An action that you did not allow, that failed or that was stopped says so.

- It keeps the latest 500 entries, in the same file on your computer as the memory. The model is not shown them.
- What Skyplane types on a screen that looks private, such as a sign-in or a payment, is listed without the text, and what it clicks there without the name. So is anything that looks like an API key. What you say is listed as it was heard, so do not dictate passwords.
- The same file holds the comparisons that `skyplane-desktop dry-run` shows, for the latest 1000 runs of routines. They name buttons and other controls, and hold no window titles and no text from a field or that was typed. They go when you clear the history, and those of one routine when you delete it.
- **Clear** deletes the list. The conversation that the model goes on with is kept apart from it, and stays.

### Personal vocabulary

Skyplane puts names, web addresses and titles right that speech recognition gets wrong, whichever voice you use.

- **Teach it:** say or type “learn the word Kubernetes”, “add skyplane.dev to my vocabulary”, or “when I say shove on I mean Siobhan”. Type it if the spelling matters. **Settings → Memory → Word** does the same.
- **It learns by itself:** web addresses in instructions that you type, and names that you mention and the model sees spelled on the screen.
- **Applications need no teaching:** “open fire fox” opens Firefox.

“Sky plane” becomes Skyplane, “cooper netties” Kubernetes and “sky plane dot dev” skyplane.dev. Single words that only sound alike are not replaced, such as “mark” for Marc or Christine for Christian: the model decides from what you say and see. What you teach with “when I say” is always replaced.

The words stay in Skyplane's memory on your computer. Speech services do not get them; the model of your agent does, with your other notes. Parakeet and Whisper also listen for them. **Settings → Memory** lists the words, and there you can delete them.

## Speech Recognition

Turn on **Settings → Access → Edit before sending** to look over what was heard before Skyplane acts. What you say then goes into the text field and the microphone closes: fix a word, or talk again to add more, and press Return. Answers such as "yes" and commands such as "stop" still work at once.

You can say “um” and change your mind: “Um, send it to Sam, I mean Alex” becomes “Send it to Alex”. Skyplane replaces only what is certain and leaves the rest to the model. The text field shows the cleaned-up sentence, and **Settings → History** what was heard. What you type stays as it is.

Choose who turns your speech into text in **Settings → Access → Voice**. The setting always says where your speech goes. It never goes to another service or model than the one you chose, also when that one fails.

### On this computer

The default. The local models run on Metal on a Mac, and on Windows and Linux on Vulkan if there is a separate graphics card, else on the processor, through [transcribe.cpp 0.6.0](https://github.com/handy-computer/transcribe.cpp/releases/tag/v0.6.0), and your speech does not leave the computer. Only they show your words while you are still speaking. Models are saved in `~/Library/Application Support/Skyplane/Models/`, or `%LOCALAPPDATA%\Skyplane\Models` on Windows, and verified by SHA-256 on download.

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

### On macOS

Requires macOS 14+ on Apple Silicon, the Xcode command line tools, [Rust](https://rustup.rs) and [Bun](https://bun.sh). The build script fetches transcribe.cpp by itself.

```sh
./scripts/build-app.sh release
./scripts/check-app.sh dist/Skyplane.app
./scripts/build-dmg.sh
```

For official distribution, set `SKYPLANE_DESKTOP_NOTARY_PROFILE` to an existing notarytool profile when building the DMG. Then run `./scripts/verify-release.sh 0.2.1`. This checks the checksum, bundle, Apple Silicon binary, Developer ID, secure timestamps, stapled ticket and Gatekeeper assessment. A local development build may fail these distribution checks.

### On Windows

Requires [Rust](https://rustup.rs) with the C++ build tools of Visual Studio, [Bun](https://bun.sh), [NASM](https://nasm.us) and [Inno Setup 6](https://jrsoftware.org/isinfo.php).

```sh
bun scripts/windows/build-setup.ts
bun scripts/windows/check-setup.ts dist/skyplane-desktop-0.2.1-windows-x86_64-setup.exe
```

The second command types on your desktop, and removes the Skyplane you have installed.

### Tests

Run the tests with

```sh
cd linux
export TRANSCRIBE_DIR="$(bun scripts/fetch-transcribe.ts)"
cargo test
```

`SKYPLANE_DESKTOP_TEST_DESKTOP=<folder> cargo test -p cg-desktop --test macos` also uses the real desktop: it writes into TextEdit and keeps pictures in the folder. `--test windows` does the same with Notepad.

## Documentation

- The crates, and where each part is: [`linux/README.md`](linux/README.md)
- [Changelog](CHANGELOG.md) lists published changes and work queued for the next release.
- [Release checklist](.github/ISSUE_TEMPLATE/release.md) lists what to check before a release.

## Origin

Cloudglide is by [zqkra](https://github.com/zqkra/cloudglide), who wrote it in Swift for macOS. This fork, now called Skyplane, rewrote it in Rust, first for Linux. Skyplane is not related to the cloud transfer tool of the same name.

## License

MIT. See [LICENSE](LICENSE).
