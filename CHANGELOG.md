# Changelog

See the [release policy](docs/RELEASING.md) for the criteria for publishing a stable build.

## Unreleased

### Added

- `skyplane-desktop dry-run` shows how well your saved routines would work without the model. Each time a routine runs, the model works as before, and Skyplane notes what it would have done by itself from the recorded actions. Steps that only open an app or website are left out, because they run without the model already. The command prints the totals for each routine and every action where the two differ. Routines saved with 0.2.1 or earlier have to be taught again first.

### Changed

- Routines run faster: a step that only opens or switches to an app or website no longer waits for the model. The next step starts once the app or website is in front. If it doesn't show up in time, the model takes over.
- With Claude Code, Codex and other command-line agents, each further step of a task sends only what changed in the window instead of every control again. That takes fewer tokens of your plan. In lists where every row has the same button, Claude also starts to act about a fifth of a second sooner. To turn it off, start Skyplane with `SKYPLANE_DESKTOP_TREE_CHANGES=0`.
- On Linux, when Skyplane replaces all of the text in a field of a GTK 3 application, the new text is there at once instead of being typed, about half a second sooner. It cannot end up in another field, and “undo that” brings the old text back. In all other applications it is typed as before. To have it typed everywhere, start Skyplane with `SKYPLANE_DESKTOP_SETS_TEXT=0`.

## [0.2.1](https://github.com/theoneand33/Skyplane/releases/tag/v0.2.1) · 2026-12-30

### Fixed

- Notes, unfinished work and conversations no longer keep AWS, Slack, GitLab, Groq and other access tokens. Before, only the history left them out.
- A routine that stops because the model or the screen cannot be reached says which setting to check, as any other instruction does.
- The history no longer says that an app “may have” opened when it did not.
- “Stop watching” can no longer be taught as a mishearing of a word, after which it would have stopped working.
- “Hello Skyplane, share my screen” and “OK, stop” work like “Hey Skyplane” and “please” before a command.
- Half a sentence is given up when the screen is no longer shared, also after you choose another model. Before, it could be sent a moment later.
- Web addresses that were only heard are no longer learned as if you had typed them when a pinned or repeated instruction had to wait for the screen.
- While an answer is still being written, text is no longer typed on a screen where a paused app is open beside the front window.
- A custom agent that does not start no longer takes the place of the one that works until the next restart.
- A Groq key that is pasted into the field of another model service is refused and not sent there.
- The entry in the application menu on Linux no longer points at another program's AppImage when Skyplane was started from that program.
- Screen readers now say why the history could not be read.

### Changed

- Skydive ends a task as soon as it is done, instead of a second or more later. It is also told to do several steps at once, to wait longer for slow applications, and to announce when it moves something to the trash, so that Skyplane asks you first.
- Curved lines and freehand drawings start about a fifth of a second sooner.

## [0.2.0](https://github.com/theoneand33/Skyplane/releases/tag/v0.2.0) · 2026-12-27

### Added

- Paused apps: choose apps that Skyplane keeps out of in **Settings → Access → Paused apps**. It does not read them, click or type in them, open them or control what they play, and it takes no picture of a screen while one of them is open there, also behind another window. Minimize the app to use Skyplane on that screen.
- Skydive as an agent, unofficially: Skyplane can hand a task to OpenAI's own Skydive model, with the ChatGPT account that Codex is signed in to. It is never chosen by itself. OpenAI has no public interface for it, so it can stop working at any time, and there is a small chance that your account gets banned for using it. The settings say so too. While it decides, it sees the screen live, so a page or workspace that takes a moment to change is not mistaken for one that does not react.
- Automatic updates: Skyplane looks for a new release when it starts and every six hours. On Windows, and on Linux from the `.AppImage` or the `.tar.gz`, it is downloaded, checked against its checksum and installed at the next start, or at once with **Settings → General → Restart to update**. On macOS the permissions have to be given again, so there Skyplane tells you and waits for you. With a `.deb` or `.rpm` it tells you, and you install the new package yourself. **Settings → General → Automatic updates** turns it off. Version 0.1.0 cannot do this yet: install 0.2.0 yourself.
- A small built-in version of the Humanizer skill: messages, emails and other texts that Skyplane words for you leave out the usual signs of AI writing, and follow your own style if some of your writing is on the screen. Ask “make this sound human” to rewrite a text that fits on the screen. What you dictate is still typed as you say it.
- More steps for a long task: after 14 steps Skyplane asks whether it may take 14 more, and says what it did last. Say “yes” or press **Allow**, and it goes on where it is, as often as you allow it. Before, the task ended there. If you say no, “continue” still goes on with it later.
- Speech is cleaned up by itself: sounds such as “um” and “ah” are left out, and when you change your mind in the middle of a sentence, what you meant takes the place of what you said. “Open Firefox, no wait, Chrome” opens Chrome. Where it is not clear what you took back, the model decides. In English and Spanish.
- Personal vocabulary: Skyplane learns names, web addresses and titles, and puts them right when speech recognition mishears them. Say or type “learn the word Siobhan” or “when I say shove on I mean Siobhan”, or add them in the Memory settings. It also learns addresses that you type, and names whose spelling the model finds on the screen. Applications open when their name was misheard, as in “open fire fox”. It works with every voice, and your words are not sent to speech services.
- Say “undo that” to take back the last thing Skyplane did. A typed text is undone in its application, a scroll goes back, a switch is switched back, and after opening something the window from before comes to the front. Where the way back is not certain the model looks for it, or says that there is none, such as for a message that was sent. Say it again for the step before. Before, it only pressed the undo shortcut in the front window, which could take back something of yours; “undo” alone still does that.
- History, a new page in the settings: what Skyplane heard, clicked, typed, pressed and opened, with the time and the application, and why something was not done. It stays on your computer, keeps the latest 500 entries, and can be cleared. What is typed on a screen that looks private, such as a sign-in, is not kept.
- **Settings → Access → Edit before sending** puts what you say into the text field, so that you can fix a misheard word before Skyplane acts. It is off by default.
- Pinned instructions: press the star in the text field's page to keep an instruction there, and click it to carry it out.
- A soft sound when Skyplane needs you: it asks for a confirmation, has a question, or could not finish. The sound at the end of a finished task stays.
- Repeat the last instruction with `Ctrl+Alt+R`, or `Control+Option+R` on macOS. You can choose other keys like for the other shortcuts.
- Watch tasks: say “tell me when this download finishes” and go on with something else. Skyplane looks at the shared screen and at your downloads folder in the background, without using the mouse or the keyboard, and sends a notification once it has happened or has failed. The bar says **Watching** meanwhile. Say “stop watching” or press Stop to end it. Looks use the model you chose, also one with an API key that charges for them, but only when something has changed.
- Saved routines: say “teach a routine”, do a task one step at a time, and say “save the routine as” and a name. From then on, saying the name does all of it again. The model can also run a routine by itself when your instruction needs it. Every step is checked against the screen as it is then, and the first one that does not fit stops the rest. Risky actions still ask each time. The Memory settings list the routines, and there you can delete them.
- Scrolling follows what you say, without asking the model: "scroll down a tiny bit", "a bit", "a page", sideways, "to the bottom" and "to the top". After a scroll, "more", "a bit more" and "too far" go on from it, and "keep scrolling" goes on slowly until you say stop. In English and Spanish.
- To find something further down, Skyplane scrolls by itself until the text is in view, instead of asking the model after every step.
- Go on with a task that was cut off: say or type “continue”, or press **Continue** in the notice or the text field. It works after you took the mouse, pressed Stop, a noise, an error or a restart. Skyplane keeps each step on your computer and does only what is left. An action that you denied is not tried again.
- A sentence that breaks off, such as “write an email to…”, waits three seconds for its end instead of running half. Tap the talk key to send it at once. If speech recognition fails, the words understood so far are in the text field.
- The setup, **Settings → Access** and the tooltip of the microphone say how to talk with the keyboard: hold the Voice shortcut while you speak, or tap it to keep listening.
- Several clear steps in one sentence run without asking the model: “click Format, then click Two columns”, or “click Search, type quarterly report and press Enter”. If a step does not fit the screen, the model takes over from there.
- Searches on YouTube, Google, Google Maps, GitHub, Reddit and other known websites open the results directly, without asking the model: “search YouTube for funny cats”, “google …”. In English and Spanish.

### Changed

- In the text field, answers are larger, **Stop** has a label and the microphone lights up in a different colour from the shared screen. Settings use more of the screen and show a scrollbar when there is more to see. **Paused apps** is nearer the top of **Access**.
- Tasks with Skydive finish sooner, most of all where it goes from field to field with Tab: drafting a mail took about 6 seconds instead of 9. When Skydive plans several steps at once, Skyplane carries out more of them in one go, as long as the screen shows that they still fit. A task also ends a second sooner after Skydive's last words, and from the second task on, it starts without waiting for the companion that you chose in ChatGPT. If you choose another one, it counts from the task after the next.
- When something fails, the notice says why, such as “The model took too long to answer”, and has a **Retry** button. Steps that are done already are not done again.
- Tasks finish sooner. Menus, forms, long texts and slow applications take about half the time or less, and most others a fifth less:
  - The model gets no picture of the screen if the window describes all of its content by itself. It answers about half a second sooner. If it needs the picture, it asks for it.
  - Menus and dialogs are planned in one answer, such as opening the dialog, filling in the name and confirming.
  - Skyplane sees by itself when a text is in its field, something was switched on or off, a choice closed its menu, or what the model foretold came up. Then it does not ask the model once more.
  - Local speech recognition takes half the time or less on computers without a separate graphics card, and an instruction that is clearly complete needs less silence at its end.
  - Typing is faster on Linux, and the pointer takes a shorter time for its way.
- Your own `CLAUDE.md` files do not reach the Claude Code process that Skyplane runs.
- On Linux, what plays, the volume and, on Plasma and Hyprland, the window in front change at once without asking the model, in English or Spanish: “pause the music”, “next song”, “volume up”, “mute”, “maximize this window”. Closing a window still asks first. What could mean something else still goes to the model, such as “pause” alone, two players at once, or “mute” in a call.
- More simple instructions, in English or Spanish, run at once without asking the model: any web address (“go to example.com/news”) and keys by their names (“press Ctrl Shift T”, “press Enter”, “press the down arrow”). What is not clear still goes to the model, such as “press delete”, which can be a button, or “go to notes.md”, which can be a file.
- How far a scroll goes depends on the height of what scrolls, and not on a fixed number. It starts and ends gently.
- With several scrolling parts in a window, the one under the pointer scrolls, else the one that scrolled last, else the largest, as far as the application tells which parts scroll.
- Skyplane sees how far a view really moved. It says so when nothing moves, and goes on through a long page as long as it moves. Before, it gave up after three scrolls.

### Fixed

- Push to talk: a confirmation that comes, or is still open, after you let go of the Voice shortcut opens as a page, as it does for a typed instruction. So Ctrl+Enter and Escape answer it on GNOME too. Before, it stayed on the bar, which gets no keys there.
- Tasks with Skydive finish far more often. It may click the same button or press the same key again, its plans are carried out as a whole instead of only their beginning, and it no longer gives up because it sees an old picture. When it goes quiet, such as while a page loads, Skyplane shows it the screen and asks it to go on. `Ctrl` and `Shift` can be held for clicks, OpenAI's safety check no longer stops a deletion for want of an announcement, and Skyplane asks for more steps after 56 instead of 14, since Skydive's are small. If your account cannot use a Skydive model, the message says so.
- Linux: Skyplane reads the controls of windows with very long lists or tables, such as a web page with a table of 3000 rows. Before, it gave up on them. Other windows are read faster too, most of all where the accessibility bus is `dbus-daemon`.
- Hyprland, Sway and niri: a text with a character that your keyboard layout lacks, such as “—”, “→” or “’”, is typed as a whole. Before, typing stopped in the middle of a word and the task ended with “Could not complete the action”. Emoji cannot be typed there and are left out, instead of ending the task.
- Hyprland, Sway and niri: a scroll goes about as far as it was meant to. Before, browsers and Electron applications went twelve times as far. If a view goes too short a way, Skyplane scrolls it on, and a distance that it could not measure is no longer reported as if it had.
- A scroll to the side no longer scrolls down as well.
- Scrolls that the model asks for go as far as it sees them on its smaller picture of the screen.
- Hyprland: Skyplane no longer pauses with “you took over” when the browser comes to the front by itself after Skyplane opened a web address. Hyprland moves the pointer to it, which looked like you moving the mouse.
- A text or a click that follows a click waits up to 1.5 seconds for a slow application. Before, Skyplane gave up after a fifth of a second with “no text field is known to have the keyboard”, “another field has the keyboard” or “the controls of the window could not be read”, and asked the model again.
- Return is pressed once for each text, and not only once in a whole task. Before, Skyplane skipped it as “already completed” in a prompt if it had pressed it in the same application before.
- Linux: Return follows a text also on web pages in Ardia that are too large to be read as a whole.
- Hyprland with an input method such as Fcitx, as on Omarchy: letters that your keyboard layout lacks, such as “ü” or “é”, are no longer lost.
- macOS: Skyplane no longer gives up a click with “The pointer did not reach…” when macOS is late to report that the pointer has arrived.

## [0.1.0](https://github.com/theoneand33/Skyplane/releases/tag/v0.1.0) · 2026-12-23

The first release of Skyplane. Its version numbers start over; the versions below, up to 0.7.0, are those of Cloudglide. The changes are listed against Cloudglide 0.7.0.

### Added

- Skyplane runs on Windows 11, and on Windows 10 from version 2004. A setup program installs it without asking for an administrator. Voice, the text field, the shortcuts, the pointer, reading the screen and the subscriptions work as on macOS.
- Skyplane can play simple reaction games. The model writes a short script once, and Skyplane then watches the window and clicks by itself, without asking the model each time. A script can wait for a colour or a change in a spot, and find and click a coloured target, also one that moves. It has no access to your files or the network, always has a time limit, and ends at once with the usual Stop shortcut, or when another window comes to the front. Not on niri, labwc and Wayfire, which do not tell where a window is.
- Minimal mode, in the General settings: at rest the bar is only its mark, and opens when you point at it.
- Confirmations can be answered with the keyboard: Ctrl+Enter (Command+Return on macOS) allows the action and Escape cancels it. The confirmation takes the keyboard while it is open. On GNOME this works only while the text field or the settings are open.
- Choose who turns your speech into text, in the Access settings: a local voice model as before, OpenAI, Groq, Mistral, OpenRouter, Deepgram, ElevenLabs or a server of your own, each with your own API key, or on Linux your installed Superwhisper. The setting says where your speech goes.
- Push to talk: hold the Voice shortcut (Ctrl+Space), speak, and let go. Everything you said, pauses included, is one instruction, and the microphone closes. A tap still starts and stops listening. On Sway you bind the keys yourself: see [the bindings](linux/README.md#shortcuts).
- Change the keys of the shortcuts in the Access settings, on macOS, Windows and Hyprland 0.56 or later. Other desktops have them in their own settings.
- Skyplane begins while you are still talking. At “open Firefox and search for” Firefox already opens. If you end up asking for something else, or stop, the window you were in comes back to the front; what was started stays open.

### Changed

- Cloudglide is now called Skyplane, and its command `skyplane-desktop`. Nothing moves over: set it up again, download the voice model again and enter your API keys again. Remove the `cloudglide` package yourself, and on GNOME the extension it added. Then, once:
  - Allow screen sharing and the shortcuts again. macOS also asks again for its other permissions.
  - On GNOME, log out and in after the first time you share the screen.
  - Change your own key bindings to `skyplane-desktop press ...` and your own `CLOUDGLIDE_*` variables to `SKYPLANE_DESKTOP_*`.
- macOS and Linux now share one program, written in Rust. It replaces the Swift app.
- Tasks of several steps are faster: one answer of the model can fill in a field and press Enter, fill in a form, or tick several checkboxes, on web pages too, and text is typed while the model is still writing it. Every action is still checked on its own right before its input.
- “Open Firefox”, “switch to Dolphin”, “open YouTube” or “go to github.com”, in English or Spanish, run at once without asking the model. With “open Firefox and search for cats” the model goes on once Firefox is open. Names that are not clear still go to the model.
- Removing an API key asks first, and deleted notes can be brought back with Undo until you leave the Memory page.
- The text field keeps the last answer, and a long answer stays on the screen for up to a minute.
- The bar follows the system's text size, up to twice as large.
- The bar's body and its menu work with the keyboard and with screen readers, which now also hear confirmations, notices and problems as they appear.
- Voice model downloads show a progress bar in setup and settings.

### Fixed

- Hyprland 0.56 or later: the global shortcuts work without a change to your configuration. If you have bound them there already, remove those lines to change the keys in Skyplane.
- Linux: opening a web address brings a browser that is already running to the front.
- Linux: several clicks, or a click and a text, planned in one answer now also run together in browsers based on Chromium, in Ardia and in Electron applications such as T3 Code. Before, only the first one ran.
- Linux: on Wayland, Skyplane no longer keeps a processor core busy the whole time, which could also hold up a task until the mouse moved.
- When speech cannot be turned into text, Skyplane says why, also while it waits for a spoken yes or no.
- When an application is slow to react, Skyplane waits for it instead of trying the same click again.
- With reduced motion, the pointer goes straight to its target and drawings appear with their labels.
- Closing the text field with Escape or its shortcut is immediate. The working mark no longer spins backwards after a long task.
- Confirmations show all of their text. Before, a long one was cut off after two or three lines, above the button that allows it.
- “Live screen context” now says that it shares the screen whenever you talk or send an instruction, without asking in Skyplane.
- Pages fit small screens, where buttons used to lie outside the bar.
- An API key or a note that could not be saved stays in its field, so it can be corrected.
- Messages about the screen, the keyring and notes say what to do next.
- With reduced motion the level meter and the working mark no longer change their shape.
- KDE and Hyprland: pressing a global shortcut again works. Before, presses after the first could be ignored, as these desktops do not give usable times for them.
- macOS: Skyplane still sees the window you write in while the bubble with a correction is over it.
- An action you allow after thinking about it for a while is carried out. Before, Linux took Skyplane's own bar for a change on the screen, and you were asked again.
- Sway: clicks in the text field and the settings are no longer lost, and the text field always has the keyboard when it opens.
- Escape closes an open list, and one press closes the text field while you write.
- When the microphone stops in the middle of a word, “Listening” goes away. A request that waits for the screen no longer waits for ever.
- The text field empties once its request runs after all.
- If the screen cannot be shared during setup, Skyplane says why.
- Settings that cannot be read are kept in `settings.json.broken` instead of being replaced.
- Choosing the same voice model again does not stop its download.
- Undo stays in reach after you delete a note with a long name, and the bar's menu stays on the screen.
- Hyprland: clicks no longer fail with "Could not complete the action" at targets that lie between two whole screen points.
- Hyprland: clicks no longer fail with "Could not complete the action" after the pointer has moved to its target on a screen where nothing else changes.
- Hyprland: Skyplane no longer pauses after a click when it brings another open application to the front and Hyprland moves the pointer there.

### Removed on macOS

- Automatic updates, installing from the disk image by itself, the Dock icon, dropping files by their path, window and Spotify commands without a model, preparing apps while you speak, and the `run`, `demo`, `benchmark` and `doctor` commands.

## [0.7.0](https://github.com/zqkra/cloudglide/releases/tag/v0.7.0) · 2026-12-16

### Added

- Prepare the likely app or website while you are still speaking and start the final transcription after 200 ms of silence. Every action is still decided on the final transcript, so nothing is clicked, typed or opened on a guess. [#7](https://github.com/zqkra/cloudglide/pull/7)

### Fixed

- Download voice models in the background without slowing the app, and resume an interrupted download when the server supports it. [#5](https://github.com/zqkra/cloudglide/pull/5)
- Keep waiting on exports, renders, uploads and other long operations for up to five minutes per turn instead of ending with "Could not verify the task in this turn." If the operation is still running, say "continue" to keep checking. [#6](https://github.com/zqkra/cloudglide/pull/6)
- Glide the pointer all the way to its target and press only after it arrives. If the pointer cannot reach the target, the action fails instead of reporting success. [#9](https://github.com/zqkra/cloudglide/pull/9)
- Improve dragging files into web upload areas. Cloudglide holds the drag long enough for the page to accept it, can drop a file by its path without a Finder window and asks for confirmation when it recognizes a sensitive path or filename. [#8](https://github.com/zqkra/cloudglide/pull/8)
- Show "You’re up to date" instead of an error when checking for updates on a test build, and skip update feed entries Cloudglide does not recognize. [#10](https://github.com/zqkra/cloudglide/pull/10)
- Wait for the previous copy to finish shutting down before the next one takes over shortcuts and storage after a restart or update. [#2](https://github.com/zqkra/cloudglide/pull/2) [#3](https://github.com/zqkra/cloudglide/pull/3)
- Keep setup on the Permissions step when opening macOS settings. [#3](https://github.com/zqkra/cloudglide/pull/3)
- Stop the active OpenAI task when its saved API key is removed and distinguish API key, access and billing problems from rate limits. [#3](https://github.com/zqkra/cloudglide/pull/3)
- Cancel pending Codex and ACP connections on interruption and handle an agent disconnecting during startup. [#3](https://github.com/zqkra/cloudglide/pull/3)
- Switch a saved OpenCode Go selection of the retired `kimi-k2.6` or `kimi-k2.7-code` models to the default `kimi-k3`. [#3](https://github.com/zqkra/cloudglide/pull/3)

## [0.6.0](https://github.com/zqkra/cloudglide/releases/tag/v0.6.0) · 2026-12-15

### Added

- Install Cloudglide from the disk image and bring the island back from the Dock. The Dock icon can be hidden in General.
- Check GitHub for updates manually or enable automatic installation while the Mac is idle.
- Connect OpenRouter, OpenCode Go, Anthropic and Gemini with API keys. Agent settings group subscriptions above API connections.

### Known issue

- The old process can remain open after a restart or update. If two copies appear, quit Cloudglide, close any unresponsive Cloudglide process in Activity Monitor and reopen the copy in Applications.

## [0.4.0](https://github.com/zqkra/cloudglide/releases/tag/v0.4.0) · 2026-12-15

- Added guided setup, a choice of local speech models and native commands for search, zoom and tab navigation.

## [0.3.0](https://github.com/zqkra/cloudglide/releases/tag/v0.3.0) · 2026-12-15

- Added incremental desktop actions and annotations, subscription CLI detection and English and Spanish voice controls.
