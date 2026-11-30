# Privacy

GogoJarvis is a voice assistant that runs on your Windows PC. It has no account, no analytics, no telemetry and no server of its own. This page lists everything it stores on your computer and every case where it sends data over the network.

> Ringkasan (Bahasa Indonesia): GogoJarvis tidak punya akun, analitik, atau server sendiri. Suara hanya dikirim ke Groq/Gemini kalau kamu mengisi API key-nya; semua data lain tersimpan lokal di PC kamu dan bisa dihapus saat uninstall.

## Microphone

- GogoJarvis keeps the microphone open while it runs so it can hear the wake word ("Hey Jarvis" or the other prefix you choose). Wake word detection runs **locally on your CPU**. That audio is never recorded to disk and never leaves your computer.
- Only after the wake word is heard, or after you press the hotkey (`Ctrl+Space` by default), GogoJarvis records the command you speak until you stop talking.
- That command recording is turned into text either locally (Whisper, offline) or by a cloud service you chose (see below). Recordings are kept in memory only and are not saved to disk.
- You can quit GogoJarvis from the tray icon at any time; the microphone is released when it exits.

## What is sent to third parties, and when

GogoJarvis only talks to a third-party service when you configure it or ask for something that needs it.

| Service | When | What is sent |
| --- | --- | --- |
| **Groq** (`api.groq.com`) | You entered a Groq API key | Speech to text: the audio of your spoken command. AI: the text of your command, recent conversation turns, saved memory facts, and a list of the actions GogoJarvis can perform. |
| **Google Gemini** (`generativelanguage.googleapis.com`) | You entered a Gemini API key | Same as Groq. |
| **Wikipedia** | No AI is configured or the AI fails, and you ask a question | The topic of your question. |
| **Spotify Web API** | You entered your own Spotify Client ID/Secret and ask to play a song | The song or artist name you asked for. |
| **YouTube** | You ask to play something on YouTube | The search words, sent as a normal YouTube search. |
| **Open-Meteo** | Morning briefing or weather command with a city set | The city name. |
| **LRCLIB** (`lrclib.net`) | Optional live lyrics turned on in Settings (*Tampilkan lirik lagu*, off by default) while a song is playing | The cleaned track title, artist name, and duration. Results are cached locally on disk. |
| **Your calendar URL** | Morning briefing with an iCal address set | A request to the address you entered. |
| **Google News RSS** | Morning briefing with news turned on | A request for the top headlines (no personal data). |
| **GitHub, Hugging Face** | First run, model downloads, update checks | Plain download requests for models, voices and new releases. |

Notes:

- **Clipboard and active window:** GogoJarvis reads your clipboard (up to 4,000 characters) or the title of the active window only when you explicitly ask about it, for example "summarize what I copied". That text is then sent to the AI provider you configured.
- **Dropped files and dictation:** When you drop a file onto the Dynamic Island, GogoJarvis reads it on your PC first (PDF, DOCX, XLSX, PPTX, or text/code files, one file up to 20 MB). Only after you choose what to do with it (summarize, key points, translate, or your own spoken request) is the extracted text, up to about 60,000 characters, sent to the AI provider you configured, together with your instruction. Image files (PNG/JPEG/WebP up to 4 MB) are sent as they are and only work with Gemini. Nothing is sent if no API key is set, and the file stays in memory for about 3 minutes so you can ask follow-up questions, then it is forgotten. Hold-to-dictate follows the same speech recognition setting (*Lokal* stays offline; optional punctuation cleanup uses your configured cloud AI when turned on).
- **Memory facts:** when memory is on (Settings), GogoJarvis may ask your AI provider to pick out short facts about you (such as your name or favorite song) from what you said. You can view, delete or turn off memory in Settings.
- Data sent to Groq or Google is handled under their own privacy policies. GogoJarvis uses your own API key, so the requests are tied to your account with them, not to the GogoJarvis project.
- If you want nothing to leave your computer, leave the API key fields empty and set speech recognition to *Lokal* (local Whisper).

## What is stored on your computer

| Data | Location |
| --- | --- |
| Settings | `%APPDATA%\id.gogojarvis.app\config.toml` |
| API keys and Spotify Client ID/Secret | Windows Credential Manager (never in files) |
| Conversation history (last 300) | `%LOCALAPPDATA%\id.gogojarvis.app\history.jsonl` |
| Memory facts (max 50) | `%LOCALAPPDATA%\id.gogojarvis.app\facts.json` |
| Logs, crash log, unrecognized commands | `%LOCALAPPDATA%\id.gogojarvis.app\logs\` |
| Cached synced lyrics (max 200 files, opt-in) | `%LOCALAPPDATA%\id.gogojarvis.app\lyrics\` |
| Downloaded models and voices | `%LOCALAPPDATA%\id.gogojarvis.app\` |

GogoJarvis records unrecognized commands only while Save history is on. You can clear those entries in Settings under Commands & apps. Diagnostic logs stay on your computer and are never uploaded. Logs from older versions can contain the text of spoken commands and replies.

## Start with Windows

By default GogoJarvis starts when you sign in to Windows and goes straight to the tray (*Jalankan saat Windows menyala* in Settings). It is a per-user `Run` entry in the registry; turning the setting off removes it.

## Updates

GogoJarvis checks GitHub Releases for a new version at startup and every 6 hours. If *auto update* is on, it downloads and installs the new version while idle. Updates are verified with the project's update signing key before they are installed. You can turn automatic updates off in Settings.

## Uninstall and removing your data

1. Open *Settings > Apps > Installed apps* in Windows, find **GogoJarvis**, and choose *Uninstall*.
2. In the uninstaller, tick **Delete the application data** to remove the settings, history, memory, logs and models listed above. The uninstaller also removes the startup entry.
3. To remove saved API keys, clear them in GogoJarvis before uninstalling, or open *Credential Manager > Windows Credentials* and delete the entries that contain `id.gogojarvis.app`.

## Contact

Questions or concerns: open an issue at <https://github.com/ajimikoo/GogoJarvis/issues>.
