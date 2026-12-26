# What Skyplane can do

Everything here is in the code on `main`. **(unreleased)** marks what the released version, 0.1.0, does not have yet. A feature works on Linux, macOS and Windows unless its line says otherwise. Links lead to the details.

## Give instructions

- Hold a key while you speak, and let go to send. [Shortcuts](README.md#controls--shortcuts)
- Tap the key, or click the microphone, to keep listening. Each pause then sends what you said.
- Type an instruction in a text field.
- Use English or Spanish for the built-in commands. For anything else, the languages depend on your voice model and your AI model.
- See your words while you are still speaking, with a [voice model on your computer](README.md#on-this-computer).
- Have the first app or website open before you finish the sentence.
- Pause in the middle of a sentence: Skyplane waits three seconds for the rest. [Details](README.md#when-something-is-cut-off) **(unreleased)**
- Say "um" or change your mind while you speak, and Skyplane follows what you meant. [Details](README.md#speech-recognition) **(unreleased)**
- Check and correct what was heard before Skyplane acts, if you turn on **Edit before sending**. [Details](README.md#speech-recognition) **(unreleased)**
- Repeat the last instruction with a shortcut. **(unreleased)**
- Pin up to six instructions and run each with a click. [Details, at the end of this section](README.md#opencode-go) **(unreleased)**
- Turn off the microphone, share or stop sharing the screen, or switch to typing by voice.

## Control apps and websites

- Open an installed app, or switch to it, by name.
- Open well-known websites by name, such as YouTube or Gmail.
- Open any other web address without waiting for the AI model. **(unreleased)**
- Search YouTube, Google, GitHub, Reddit and other known sites directly. **(unreleased)**
- Click, double-click, right-click and drag, and click a button by its name.
- Fill in forms, tick checkboxes and work through menus and dialogs.
- Scroll up or down.
- Say how far to scroll, scroll sideways or to the end, or keep scrolling until you say stop. [Phrases](README.md#controls--shortcuts) **(unreleased)**
- Scroll by itself until a certain text is in view. **(unreleased)**
- Find text on a page.
- Copy, select all, save, undo, redo, zoom, change tabs, reload and go back or forward by voice.
- Press any key or shortcut you name, such as "press ctrl shift T". **(unreleased)**
- Do several clear steps from one sentence without asking the AI model, such as "click Format, then click Two columns". **(unreleased)**
- Attach files through an app's file picker, or by dragging them from a file manager window.
- Draw with the mouse in drawing apps such as Excalidraw, Krita or Figma.
- Play simple reaction games with a short script that watches the window and clicks. Not on niri, labwc or Wayfire.
- Pause or resume music, skip tracks, change the volume and mute, without the AI model. Linux only. **(unreleased)**
- Maximize, restore or close the window in front, without the AI model. KDE Plasma and Hyprland only. **(unreleased)**
- Minimize the window in front in the same way. KDE Plasma only. **(unreleased)**

## Write

- Type what you dictate into the app in front.
- Write emails, messages and other texts without the usual signs of AI writing, in your own style if some of your writing is on the screen. [Natural writing](README.md#natural-writing) **(unreleased)**
- Rewrite a text on the screen when you say "make this sound human". **(unreleased)**

## Ask about your screen

- Ask a question about what is on the screen and get a short answer beside it.
- Have Skyplane draw over the screen to point something out: boxes, rings, arrows, underlines, callouts with a note, and freehand sketches. The drawings disappear by themselves and do not change your apps.

## Handle longer tasks

- Work through a task of several steps and look at the screen after each to see what happened.
- Wait up to five minutes for an export, upload or download before the next step.
- Allow more steps when a long task has used up its first 14. [Details](README.md#controls--shortcuts) **(unreleased)**
- Continue a task that was cut off, also after a restart. [Details](README.md#when-something-is-cut-off) **(unreleased)**
- See why something failed, and retry without repeating finished steps. **(unreleased)**
- Undo Skyplane's last step with "undo that", and say it again for the one before. A sent message cannot be taken back. **(unreleased)**
- Get a notification when something on the screen or a download has finished. [Watch tasks](README.md#watch-tasks) **(unreleased)**
- Teach a routine once, then run it by its name. [Saved routines](README.md#saved-routines) **(unreleased)**

## Teach it about you

- Keep preferences and notes that the AI model gets with your tasks. Add or delete them in **Settings → Memory**. Skyplane can also add some by itself.
- Teach it names, web addresses and titles that speech recognition gets wrong. It also learns some by itself. [Personal vocabulary](README.md#personal-vocabulary) **(unreleased)**

## Stay in control

- Stop it with a shortcut, a button, by moving the mouse, or by speaking while the microphone is on. Moving the mouse does not stop it on Wayfire.
- Stop it by pressing any other key, too. macOS and Windows only.
- Get asked before clicks that Skyplane recognizes as deleting, buying or paying, and before it closes a window or quits an app.
- Get asked before it clicks or presses Return in a mail or chat app. If you told it to send a chat message, it sends without asking.
- Answer by voice, with a click, or with Ctrl+Enter and Escape (Command+Return on macOS). On GNOME the keys work only while the text field or the settings are open.
- Skyplane does not click or type in terminals, system settings, password managers, or password and permission prompts. You do those steps yourself.
- Skyplane takes no picture while a password manager or a system prompt is in front, or while a password field has the keyboard.
- Keep Skyplane out of the apps you choose. It does not read or control them, and takes no picture of a screen where one is open. [Paused apps](README.md#paused-apps) **(unreleased)**
- Choose whether talking or sending an instruction shares the screen by itself. This is on at first. On Linux and macOS, the system also asks for permission the first time.
- See in the bar whether Skyplane is using the microphone or sharing the screen, and stop either there.
- While the microphone is on and the screen is shared, a subscription agent also gets a new picture now and then, so that it can answer faster. Agents with an API key and Skydive do not.
- Read what Skyplane heard, clicked and typed, and clear the list. It stays on your computer. [History](README.md#history) **(unreleased)**

## Choose the AI

- Use a subscription through its own signed-in tool: Claude, ChatGPT, OpenCode, Antigravity, Cursor or Devin. [Subscriptions](README.md#subscriptions)
- Connect another local agent that speaks ACP.
- Use an API key for OpenRouter, OpenAI, Anthropic, Google Gemini or OpenCode Go. The service may charge you. [API keys](README.md#api-keys)
- Use your own OpenAI-compatible model server, such as Ollama or LM Studio, by setting `SKYPLANE_DESKTOP_OPENAI_BASE_URL`.
- Choose the model for each agent.
- Hand tasks to OpenAI's Skydive with your ChatGPT account. **This is unofficial, and there is a small chance that OpenAI bans your account for using it.** It can stop working at any time, and it cannot watch in the background. [Read this first](README.md#skydive) **(unreleased)**

## Choose who hears your speech

- Turn speech into text on your own computer with one of four voice models. [Models](README.md#on-this-computer)
- Use OpenAI, Groq, Mistral, OpenRouter, Deepgram or ElevenLabs with your own API key, or a speech server of your own. [Speech services](README.md#speech-services)
- Use the Superwhisper you have installed. Linux only. [Details](README.md#superwhisper)

## Fit it to your desktop

- Put the bar in a preset place or drag it anywhere, and choose its screen if you have several.
- Shrink the resting bar to its mark with **Minimal mode**, or hide it to the tray.
- Change the shortcuts in Skyplane on macOS, Windows and Hyprland 0.56 or later. Other Linux desktops use their own settings. [Linux shortcuts](linux/README.md#shortcuts)
- Hear short sounds when it starts or stops listening, clicks, draws or finishes.
- Hear a sound when Skyplane needs you. **(unreleased)**
- Use the bar with the keyboard or a screen reader, with larger system text, or with reduced motion.

## Install and update

- Install on Linux with Wayland, on x86-64: KDE Plasma 6, GNOME, COSMIC, Sway, Hyprland, niri, labwc, Wayfire and similar desktops. Some have [limits](linux/README.md#desktops).
- Install on [macOS 14 or later](README.md#installation-on-macos), on Apple Silicon.
- Install on [Windows 11, or Windows 10 from version 2004](README.md#installation-on-windows), on x86-64. Skyplane cannot control programs that run as an administrator.
- Follow a guided setup that finds the agents you are already signed in to.
- Get new versions automatically on Windows, and on Linux from the `.AppImage` or `.tar.gz`. On macOS you start the installation yourself, and with a `.deb` or `.rpm` you only get a notification. [Updates](README.md#updates) **(unreleased)**

## Use the command line

- Ask a question and print the answer, without a screenshot: `skyplane-desktop ask`.
- List the agents and whether they are ready: `skyplane-desktop providers`.
- Store or remove an API key: `skyplane-desktop key`.
- List and download voice models, transcribe a recording, or print what you say into the microphone: `skyplane-desktop voice`. [Examples](linux/README.md#use)
- Bind keys to Skyplane in your desktop's own settings with `skyplane-desktop press` and `release`. Linux only. [Bindings](linux/README.md#shortcuts)
