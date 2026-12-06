# Changelog

GogoJarvis release notes, newest first. The version sections in this file are also used as the
release notes on GitHub. The Indonesian original is in `CHANGELOG.md`.

## 0.14.1
### Improvements
- Aligned every Dynamic Island layout (Idle, Hub, Player, Timer, Calendar, Download, HUD Peek, Drop Shelf) to match the Apple-style design precisely.
- Refined the adaptive album cover color extraction with 12-bucket hue aggregation and better contrast.

### Bug fix
- Fixed the `×` button on the Drop Shelf so it can always be clicked to close the shelf.
- Fixed flicker and jitter when moving the cursor from idle mode to the Hub.

## 0.14.0
### New
- Refreshed the Dynamic Island look in an Apple style: pure black background, **Spring Physics** animation, **Split Live Activity**, **Drop Shelf**, and camera/microphone privacy indicators.
- Added quick controls for **Dynamic Island** and **Jarvis** at the very top of the **Settings** menu, and turned the clock and battery on by default.

## 0.13.0
### Improvements
- The Jarvis microphone is now muted by default when the app opens, and the microphone status icon shows in the tray menu.

## 0.12.0
### Improvements
- Simplified drag-and-drop detection and window focus so the Dynamic Island stays responsive across many apps.

## 0.11.1
### Improvements
- Enlarged the app icon in the taskbar, the tray menu, and the **Settings** header so it lines up with other apps.
- Tidied the **Changelog** tab with **New**, **Improvements**, and **Bug fix** categories and clearer text formatting.
- Reorganized the **Settings** menu into the `Jarvis`, `Dynamic Island`, and `Info & Log` categories, with instant search, group titles, conditional options, and themed dropdowns.

### Bug fix
- Hid the **Update** button in the tray menu when the app is already on the latest version.
- Fixed how the Dynamic Island line reacts to hover when a window is maximized.
- Limited the **Persona per wake word** list to the active prefixes (`Hey Jarvis`, `Hey Luna`, `Alexa`), added a reset-to-defaults button, and completed the `Luna`/`Alexa` replies.

## 0.11.0
### New
- Renamed the app to **GogoJarvis** and removes the old installation during automatic updates.
- New **Gogo-Sprout** mascot identity in Cobalt blue across the app icon, tray, Settings, and Dynamic Island.

### Bug fix
- The opening greeting no longer appears on top of full-screen apps.
- The `15 fps` / `30 fps` animation smoothness setting now also applies to the answer card.
- The mascot opens its eyes right at the start of a new idle period and moves to the center right away when the battery indicator disappears.

## 0.10.0
### New
- Two Dynamic Island shapes in Settings > General: `Notch` (attached to the top) or `Capsule` (floating).
- Drag and drop text, code, or image files onto the Dynamic Island to have AI summarize them.
- Quick dictation by holding `RightCtrl` so the text is pasted at the cursor without changing the clipboard.
- The mascot's gaze follows the cursor within a `360 px` zone while idle and parks when asleep; the full-screen line is click-through until touched.

### Improvements
- The tray panel shows the install-update button and trims memory when the window is closed.
- Reading the API key status uses a RAM cache so it is lighter.

### Bug fix
- The 2-second overlay hide duration in notifications works again, and VAD skips processing while the wake word has not been called.

## 0.8.4
### Improvements
- The width of the Dynamic Island mini player now follows the length of the song title or active lyric, with the clock closer to the right edge.
- Automatic updates wait for the app to be idle instead of skipping the 6-hour cycle.

### Bug fix
- Update and Windows notifications now stay visible when another window is maximized, and the update card display time only counts while it is visible on screen.

## 0.8.0
### New
- **Hey Jarvis v2 (BETA)** model in Settings > Voice prefix, downloaded once (~8 MB) and run offline through `tract`.

## 0.7.0
### New
- Update notifications in the Dynamic Island with a card holding **Install** / **Later** buttons and downloading, installing, and updated statuses.
- Battery ring in the compact music mode (off by default, can be turned on in Settings).
- Release version numbering follows the `[major]`, `[minor]`, and `[patch]` markers in PR titles.

### Improvements
- The compact music mode is lighter while idle, the wake word list is tidied (`Hey Jarvis`, `Hey Luna`, `Alexa`), and the tray menu got hover highlights and a red icon when muted.

## 0.6.39
### New
- Notification banners show the real icon of the Windows app (the first letter when it is not available).
- The listening view shows speech live; the music player got a hover effect and a hand cursor.

### Improvements
- The Dynamic Island uses a single uniform accent color, a consistent height, and a more compact answer card.
- The wake word moved fully to ready-made models (old settings move to `Hey Jarvis` automatically).

## 0.6.38
### New
- Optional synced lyrics (LRCLIB + local cache) and a brief volume HUD that stays silent in full screen.
- New voice commands: ask for the weather or the schedule separately, check the battery, read the latest notification aloud, and copy the last answer to the clipboard.
- Search, a copy button, and incremental loading in History, a `+` button on unrecognized phrases, and export/import of custom commands (JSON).

### Improvements
- Compound command recognition is more accurate, and the latency of Gemini speech recognition and idle audio is lighter.

## 0.6.29
### New
- Interrupt the assistant's answer with your voice (barge-in) through the wake word while the assistant is speaking, with echo cancellation at ~0.1% CPU.
- **Timer & alarm** tab in Settings with a countdown shown in the island while idle.

### Improvements
- The two-stage wake word cuts CPU usage in a quiet room by about 97%.
- The theme went back to a clean neutral palette in both light and dark mode.

## 0.6.23
### Improvements
- The microphone mute status is remembered when the app is reopened.

## 0.6.22
### New
- The Dynamic Island mascot's eyes blink while idle and follow the cursor; the player panel shows the cover art and controls for Spotify/YouTube songs.

### Improvements
- A song position shift of less than 2 seconds while paused is now visible right away in the player panel.

## 0.6.21
### New
- **Automatic**, **Windows**, and **Piper** voice choices in Settings.
- Window commands (`minimize`, `maximize`, `minimize all windows` to show the desktop).

### Improvements
- Right-clicking the tray icon opens a quick menu panel; when the microphone is muted, the mic device is fully released so the Windows microphone indicator turns off.
- Understanding of Indonesian and English commands was extended, including follow-up commands.

## 0.6.20
### Improvements
- Spotify playback goes straight through the desktop app without a Client ID/Secret or an extra Worker.

## 0.6.19
### Improvements
- Consistent application of the theme palette to the logo, Dynamic Island, icons, and Settings.

## 0.6.18
### New
- Added the ready-made `Hey Luna` wake word choice.

## 0.6.17
### Improvements
- Automated the Windows installer version bump for every change that lands on the main branch.

## 0.6.16
### New
- Support for specific percentages in volume commands (e.g. `raise the volume by 20 percent`).

### Improvements
- The headset microphone is prioritized automatically; the app keeps running in the tray when Settings is closed; support for Spotify desktop protocol search; parallel installer builds.

## 0.6.15
### Bug fix
- Fixed a microphone that kept disconnecting and reconnecting (WASAPI `xrun`) on certain audio devices, and fixed session cancellation and update checks.

## 0.6.14
### Improvements
- The app and tray icons are transparent without a background box and follow the light/dark Windows taskbar theme automatically.

## 0.6.13
### New
- **Dynamic Island** overlay built on Direct2D (with an automatic mini player and a reply countdown).
- **Silero VAD** voice detection (~1 MB), sentence-by-sentence streaming speech, basic dictation commands, and reading the clipboard/active window on request.
- A short "ding" when the wake word is heard and the `Ctrl+Space` shortcut to interrupt the assistant's voice.

### Improvements
- Removed Ollama support, leaving **Gemini** and **Groq** in Settings > AI Model.

## 0.6.12
### New
- Local personal fact memory (max. 50 facts), a Wikipedia answer fallback, playing music from a local folder, the morning briefing, a persona per wake word, a log of unrecognized phrases, and speech recognition through Gemini.

### Improvements
- Removed OpenRouter from the AI provider list; the old `Cloud` option was replaced by **Automatic**.

### Bug fix
- Fixed a call to the crash logger function that used to break the build.

## 0.6.11
### Bug fix
- Automatic recovery when the microphone is unplugged or swapped, sentences longer than 7 seconds are still read, ordinary words no longer trigger system commands by mistake, closing windows is more accurate, and the voice speaker no longer gets stuck when switching devices.

## 0.6.10
### New
- Close apps or browser tabs by voice, two-step compound commands, and the **Changelog** menu in Settings.

### Improvements
- Better AI compliance with tool actions and more complete diagnostic logs.

## 0.6.9
### Improvements
- Cloud speech recognition through Groq as the default (local Whisper stays optional), clearer API key error messages, and RAM savings when Settings is closed to the tray.

## 0.6.8
### Improvements
- The installer is focused on the CPU build without a dependency on GPU acceleration.

## 0.6.7
### New
- The default `Hey Jarvis` wake word is ready to use without manual model training.

## 0.6.6
### Bug fix
- Whisper no longer mistakes example command sentences or silence for a command, and risky commands ask for a `"yes"` confirmation first.

## 0.6.5
### Improvements
- Updated the default models to the latest **Gemini** and **Groq** generations.

## 0.6.4
### Improvements
- More complete ear diagnostic logs, plus an automatic fallback to a backup model when the AI quota/queue is full.

## 0.6.3
### Improvements
- Model downloads resume automatically if the connection drops, with a steady progress bar.

## 0.6.2
### New
- An AI model dropdown from the provider's list and a **Last heard** status in Settings.

## 0.6.1
### Improvements
- Overlay with softly rounded corners.

## 0.6.0
### New
- Automatic updates straight through GitHub Releases.

## 0.5.1
### Bug fix
- Fixed a force close on CPUs without certain instruction support and added `crash.log` logging.

## 0.5.0
### New
- First release: system tray, screen-edge overlay, voice prefix, Windows app and system control, Piper voice, AI integration, and local history.
