# FreeDive Usage Guide

Practical tips, voice command reference, overlay controls, Niri rules, and provider setup for FreeDive on Arch Linux / CachyOS + Niri.

## Getting the Best Voice Accuracy

- **Quiet environment & mic gain** — Speak in a quiet room at a natural distance. Aim for steady PipeWire input gain so peaks sit comfortably below clipping on the dashboard's **Mic** meter.
- **Push-to-talk vs. hands-free** — Enable **Push to talk only** in **Voice & input** in noisy rooms or while sharing a desk. Click **Push to talk** (or **PTT** on the top HUD bar), speak, and click **Finish recording** / **Finish** (recordings cap at ~10 seconds). Disable **Push to talk only** for continuous hands-free listening.
- **Boost quiet speech** — Keep **Boost quiet speech automatically** enabled if your microphone records softly (`FREEDIVE_NORMALIZE=1`). Disable it if background hiss gets amplified.
- **Tune `vad_threshold`** — Shared between the **Speech threshold** slider in **Voice & input** and `~/.config/freedive/config.toml` (default `0.45`, range `0.1`–`0.95`).
  - Lower it (e.g. `0.35`) if soft commands are ignored.
  - Raise it (e.g. `0.55`–`0.65`) if keyboard clicks or ambient noise trigger false utterances.
- **Fix recurring misheard words with `stt_aliases`** — Add case-insensitive whole-word/phrase replacements to `~/.config/freedive/config.toml`:

```toml
vad_threshold = 0.45

[stt_aliases]
"sky dive" = "SkyDev"
"chrome" = "chromium"
```

- **Inspect what the mic captured** — Set `FREEDIVE_DEBUG_SAVE_AUDIO=1` (or pass `--debug-save-audio` to the CLI client) to write the most recent captured utterance to `/tmp/freedive_last_utt.wav` and `~/.cache/freedive/last_utt.wav`. Use **Test mic & STT** in **Voice & input** to test local transcription without sending actions to the desktop.

## Local Voice Command Cheat Sheet

These commands match locally with zero LLM calls before anything is sent to a planner. Leading filler words like `"please"`, `"okay"`, or `"can you"` are tolerated.

### Closing & stopping

| Command | Action |
| --- | --- |
| `"stop"` | Cancel the currently running task (keeps FreeDive open) |
| `"stop FreeDive"`, `"end FreeDive"`, `"exit FreeDive"`, `"quit FreeDive"`, `"close FreeDive"`, `"shut down FreeDive"` | Exit FreeDive cleanly |
| `"press stop"` (spoken) | Exit FreeDive cleanly |

### Saving & local memory

| Command | Action |
| --- | --- |
| `"save this"` | Save a screenshot of the current frame to the **Saved** tab |
| `"save this screenshot"` / `"take a screenshot and save it"` (optional `"as <name>"`) | Capture and save the current screen frame |
| `"save freedive screenshot"` | Save a FreeDive screenshot into the **Saved** tab |
| `"save this password <label> is <secret>"` / `"save password <label>: <secret>"` | Store a masked password in **Saved** (never sent to planner prompts or logs) |
| `"save this note <text>"` / `"remember permanently <text>"` | Save a persistent note in **Saved** |
| `"remember that <text>"` / `"keep in mind <text>"` / `"note that <text>"` | Save a temporary note in this session's ephemeral cache |
| `"open saved"` | Open the **Saved** view / folder |
| `"show saved"` / `"what do you remember"` | Summarize stored memory |
| `"forget <text>"` | Remove matching memory items |
| `"clear session cache"` / `"clear cache"` | Clear the current session's temporary cache |
| `"clear saved memory"` | Clear saved local memory |

Files downloaded into `~/Downloads` during a session can also be auto-captured into the current instance in **Saved**.

### Browser & tabs

Browser-only shortcuts apply when the focused application is a known web browser (Firefox, Chromium/Chrome, Brave, Vivaldi, Zen, LibreWolf, Floorp, Edge, Opera, etc.):

- `"new tab"`, `"open new tab"` (`Ctrl+T`)
- `"close tab"`, `"close this tab"` (`Ctrl+W`)
- `"reopen tab"`, `"reopen closed tab"`, `"undo close tab"` (`Ctrl+Shift+T`)
- `"next tab"` (`Ctrl+Tab`), `"previous tab"` / `"prev tab"` (`Ctrl+Shift+Tab`)
- `"reload"`, `"refresh"`, `"reload page"` (`Ctrl+R`)
- `"go back"`, `"back"` (`Alt+Left`), `"go forward"` (`Alt+Right`)
- `"address bar"`, `"focus address bar"`, `"url bar"`, `"search bar"` (`Ctrl+L`)
- `"find"`, `"open the find bar"`, `"search on this page"` (`Ctrl+F`)
- `"zoom in"` (`Ctrl+=`), `"zoom out"` (`Ctrl+-`)

### Niri workspaces, overview & windows

- `"overview"`, `"toggle overview"`, `"open overview"`, `"show overview"` (`Super+O`)
- `"workspace 1"`–`"workspace 9"`, `"open workspace two"`, `"switch to workspace three"`, `"super 2"` (`Super+<N>`)
- `"next workspace"` / `"workspace down"` (`Super+PageDown`), `"previous workspace"` / `"workspace up"` (`Super+PageUp`)
- `"move window to workspace two"` (`Super+Shift+<N>`), `"move column to workspace two"` (`Super+Ctrl+<N>`)
- `"close window"` / `"close this window"` (`Super+Q`)
- `"fullscreen"` / `"full screen"` / `"toggle fullscreen"` (`Super+Shift+F`)
- `"maximize"` / `"maximize column"` / `"maximize window"` (`Super+F`)
- `"float window"` / `"toggle floating"` (`Super+T`)
- `"center column"` / `"center window"` (`Super+C`)
- `"focus left|right|up|down"` (`Super+Arrow`)
- `"move left|right|up|down"` / `"move window left|right|up|down"` (`Super+Ctrl+Arrow`)
- `"screenshot"` / `"take a screenshot"` (Niri native screenshot)

### Apps, folders & links

- `"open <app or folder>"` — e.g. `"open downloads"`, `"open documents"`, `"open firefox"`, `"open kitty"`
- `"open <domain>"` — e.g. `"open cachyos.org"` (opens `https://cachyos.org`)

### Editing, scrolling, pointer & keys

- `"copy"` (`Ctrl+C`), `"paste"` (`Ctrl+V`), `"undo"` (`Ctrl+Z`)
- `"type <text>"` — literal text typing (quote multi-word or task-like text)
- `"scroll up|down [N]"`, `"scroll down a little"`, `"scroll up a lot"`, `"scroll down a page"`, `"scroll up half a page"`, `"page up"`, `"page down"`
- `"again"`, `"a little more"`, `"another page"` (repeats the last scroll within 15 seconds)
- `"click"`, `"double click"`, `"right click"` (at the pointer position)
- `"press <key chord>"` — e.g. `"press control shift p"`, `"press escape"`

### Media & brightness

Requires `playerctl` / `brightnessctl` when supported by your hardware:

- `"volume up"`, `"turn up the volume"`, `"volume down"`, `"turn down the volume"`, `"mute"`, `"unmute"`
- `"play music"`, `"pause music"`, `"pause media"`, `"next track"`, `"previous track"`
- `"brightness up"`, `"brightness down"`

## Clickable Top HUD Bar

The top-center overlay (`freedive-hud`) stays out of Niri tiling and never steals keyboard focus. Outside the pill itself, clicks pass straight through to the application underneath.

Click the HUD pill to toggle its compact 4-button action strip:

- **Stop** — Cancel the active task immediately.
- **PTT** / **Finish** — Start push-to-talk recording, or finish and transcribe the current recording (switches to **Finish** while recording).
- **Save shot** — Capture and save a screenshot of the current frame to the **Saved** tab.
- **Quit** — Stop and close the voice session cleanly.

Status dot colors: emerald green (**Listening**), amber (**Thinking**), sky blue (**Working**), red (**Error**).

## Saved Tab

The **Saved** tab stores persistent items on disk in `~/.config/freedive/saved/` (mode `0700` dirs, `0600` files), separate from the ephemeral per-session cache in `~/.cache/freedive/sessions/` that is wiped on exit. Legacy `~/.config/freedive/memory.json` entries are migrated once into a folder without deleting the original file.

- **Tree view** — Items are grouped newest-first by session instance. Click any instance header (`▸` / `▾`) to expand or collapse its items.
- **Instance actions** — **Copy** (all text items in the instance), **Rename**, **Open** (opens the Saved folder), and **Delete** (with inline **Confirm** / **Cancel**).
- **Item actions** — **Show** / **Hide** on masked passwords, **Copy** (text content or file path), **Open** (opens screenshots, images, and files via `xdg-open`), **Edit** (title, content, or move to another instance), and **Delete**.
- **Create manually** — Click **+ New** to create an instance or add a `note`, `password` (with **Show** / **Hide**), `image`, or `file`.
- **Search & filters** — Filter by type (**All**, **Notes**, **Passwords**, **Screenshots**, **Images**, **Files**) or type in **Search saved…** (auto-expands matching instances). Use **Refresh** to reload and **Open folder** to browse the directory directly.

## Niri Configuration

Add this rule to `~/.config/niri/config.kdl` so both the HUD bar and the cyan virtual cursor stay hidden from screen captures:

```kdl
layer-rule {
    match namespace="^freedive-(hud|cursor)$"
    block-out-from "screen-capture"
}
```

### Runtime & rendering troubleshooting

- **Software OpenGL fallback** — If the dashboard fails to initialize a hardware GL context:

  ```sh
  LIBGL_ALWAYS_SOFTWARE=1 ./FreeDive-x86_64.AppImage
  ```

- **No FUSE available** — Run the AppImage without mounting it:

  ```sh
  ./FreeDive-x86_64.AppImage --appimage-extract-and-run
  ```

- **Missing host PipeWire or keyring** — Ensure `pipewire`, `pipewire-audio`, `wireplumber`, `xdg-desktop-portal`, `xdg-desktop-portal-gnome`, and `libsecret` are installed and running.
- **Diagnostics** — Run `./FreeDive-x86_64.AppImage client --help` for direct CLI flags (`--mode drive`, `--verbose`, `--debug-save-audio`, `SIGUSR1` push-to-talk).
- **Display or portal reset** — If a monitor disconnects or the ScreenCast stream drops, click **Stop session** (or **Quit** on the HUD) and start a fresh session.

## Provider Setup

Open **Models & keys** in the dashboard to pick a provider, edit its model ID, store a key, and click **Test connection** (sends a short text request and may use provider quota). Choose a vision-capable model for desktop tasks.

### Local servers (loopback)

Enter the API base URL including `/v1` when applicable. Model discovery works automatically on loopback addresses; remote endpoints use manual model IDs.

| Provider | Default base URL | Notes |
| --- | --- | --- |
| **Ollama** | `http://localhost:11434/v1` | Discovers models via `/api/tags`. No key required for stock local Ollama (`OLLAMA_API_KEY` optional for gateways). |
| **LM Studio** | `http://localhost:1234/v1` | Start the local server in LM Studio and load a vision-capable model. |
| **vLLM** | `http://localhost:8000/v1` | Serve an OpenAI-compatible vision model and select it from discovery or enter its ID. |
| **OpenAI-compatible** | `http://localhost:8000/v1` | Any custom OpenAI-compatible endpoint. Optional key via `OPENAI_COMPATIBLE_API_KEY`. |

### Cloud API keys

Click **Save key** to store a key in Secret Service (`secret-tool`), or `~/.config/freedive/secrets.toml` (`0600`) when no keyring is available. Environment variables are also honored if set.

| Provider | Default base URL | Environment variable(s) | Notes |
| --- | --- | --- | --- |
| **OpenRouter** | `https://openrouter.ai/api/v1` | `OPENROUTER_API_KEY` | Discovery lists `openrouter/free` and free image-input (`:free`) vision models. Get a key at [openrouter.ai/keys](https://openrouter.ai/keys). |
| **Gemini** | `https://generativelanguage.googleapis.com/v1beta` | `GEMINI_API_KEY`, `GOOGLE_API_KEY` | Get a key at [aistudio.google.com/api-keys](https://aistudio.google.com/api-keys). |
| **OpenAI** | `https://api.openai.com/v1` | `OPENAI_API_KEY` | Use a vision-capable chat model ID. |
| **Anthropic** | `https://api.anthropic.com/v1` | `ANTHROPIC_API_KEY`, `CLAUDE_API_KEY` | Use a Claude vision-capable model ID. |
| **DeepSeek** | `https://api.deepseek.com` | `DEEPSEEK_API_KEY` | Text/reasoning endpoint; use a vision-capable planner for GUI clicking tasks. |

### ChatGPT / Codex CLI

Select **chatgpt** in **Models & keys** to use your installed Codex CLI. Click sign-in from the dashboard (runs `codex login`), then test the connection. No separate API key is stored in FreeDive.

### Built-in Local Engine (`llama-server`)

Open **Models & keys** and expand **Local model library** (Lunar UI) or scroll to **Built-in Local Engine** (Classic UI) to scan your CPU, RAM, and GPU, see compatibility badges for each vision model (`SmolVLM-500M`, `SmolVLM2 2.2B`, `Qwen2.5-VL 3B/7B`, `Gemma 3 4B/12B`, **Gemma 3 QAT 4B/12B/27B**, `UI-TARS-7B`, `Gemma 4 26B A4B`), download GGUF + `mmproj` weights, and start/stop a local loopback `llama-server` on demand with zero idle CPU or RAM usage when stopped.

## Updates (`Terminal Velocity`) & Built-In Reports

- **In-App Updates:** Open **Settings → 04 · Updates** (Lunar UI) or **Settings → Updates · Terminal Velocity** (Classic UI) and click **Check for updates**. Small Python fixes arrive as ~500 KB **Terminal Velocity** patches (SHA-256 verified with automatic crash-guard rollback); full releases offer 1-click AppImage self-updates or a copyable `sudo pacman -U` command for Arch / CachyOS.
- **Built-In Reports:** Open the top-level **Reports** tab to send a bug report (with optional topic chip, screenshot, and auto-redacted diagnostics) directly to the maintainer — no GitHub or Discord account required. Check **My reports → Check for replies** to read maintainer replies right inside FreeDive.
- **1–4 ms Background OCR Pre-Indexer:** Enabled automatically during active voice sessions (0% idle CPU on static screens); set `FREEDIVE_OCR_PREINDEX=0` to disable.

## Appearance & Custom Texture / Resource Packs

Open **Appearance** in either Classic UI or Lunar UI:

- **Interface** — **Lunar UI** is enabled by default on fresh installs; switch between **Lunar UI** and **Classic UI**, toggle **Reduce motion**, and customize 60+ dark themes or create your own custom colour palette.
- **Texture and Resource Packs** — Switch live between all 8 built-in icon packs (**Lunar Pixel Pack** is default) or import your own custom icon pack:
  - Click **Upload Image / ZIP** to choose a single sprite sheet (`.png`, `.jpg`, `.webp` in 7×2, 4×4, or 5×4 layout — light, dark, and transparent backgrounds are handled automatically) or a `.zip` archive of icons.
  - Click **Import Folder** to select a directory of PNG/JPG/WebP icons named `home`, `models`, `voice`, `saved`, `play`, `stop`, `ptt`, `mic`, `live`, `key`, `folder`, `doc`, `link`, `settings`.
  - Imported packs are stored in `~/.config/freedive/icon_packs/`, applied immediately without restarting, and can be deleted any time from the same tab.

## Neural Voice (Kokoro-82M) & Smart Turn v3

- **Kokoro-82M TTS** — Enable **Speak AI replies aloud** in **Voice & input** or **Settings**, download the offline ONNX voice weights once, pick from 8 voices, and adjust speech speed. Speaking interrupts TTS cleanly (barge-in), and FreeDive raises its echo-suppression gate while speaking so it does not transcribe itself.
- **Smart Turn v3** — Runs only on Silero VAD pauses to avoid cutting off mid-sentence pauses; falls back cleanly to Silero VAD timing if its 8 MB ONNX file is not downloaded yet.
- **PipeWire AEC** — Enable **Echo Cancellation (PipeWire AEC)** in **Voice & input** when using desktop speakers on systems with `libpipewire-module-echo-cancel`.
