![FreeDive banner](assets/theme/banner-lofi-arch.png)

# FreeDive

FreeDive is a voice-controlled Linux desktop assistant for Wayland and X11 across Arch/CachyOS, Ubuntu/Debian, Fedora, openSUSE, and NixOS (with native IPC for [Niri](https://github.com/YaLTeR/niri), Hyprland, Sway, and i3, plus GNOME, KDE Plasma, and X11 fallbacks). It pairs a native Rust dashboard (`eframe`/OpenGL) with offline CPU speech recognition and synthesis, and 34+ cloud and local vision-language providers.

See [`docs/USAGE.md`](docs/USAGE.md) for daily voice tips, the full command cheat sheet, custom icon packs, provider setup, Niri layer rules, and troubleshooting.

## Overview

- **Dual native Rust interfaces (Lunar UI default & Classic UI)** — Starts in the clean **Lunar** modular interface by default, with one-click switching to the compact **Classic** layout; both share the same live startup splash, backend controls, and settings.
- **Lunar UI redesign & 60+ dark themes** — A completely distinct, beginner-friendly workspace with a floating bottom pill dock, centered layout, orbital moon hero, numbered `01–04` Quick Start cards, **Copy Diagnostics** (one-click clipboard copy + `~/.cache/freedive/diagnostics-latest.txt` save with zero terminal clutter), and **60 curated dark palettes** plus an interactive **Custom Theme Creator** (pick Background, Card surface & Accent colours with live preview) under **Appearance → Texture and Resource Packs → Colour & theme**.
- **Texture and Resource Packs (128×128 Icons & 116 Cursors)** — Under **Appearance → Texture and Resource Packs**, switch live between **8 upscaled 128×128 built-in icon packs** (including borderless Lunar-synced 32-bit packs and **Lunar Pixel Pack** default) plus one-click custom user uploads (sprite sheets, folders, or `.zip`), and **116 custom virtual cursors** across **Dark Lunar (58)** (**Lunar Moon** default) and **Vibrant (58)** with live previews and search.
- **First-Run Guided Setup Wizard & Categorized Ollama Library** — Automatically scans your Linux PC (CPU, RAM, GPU/VRAM, PipeWire microphones) on first launch and walks you through choosing Lunar or Classic UI, Cloud vs Local AI (with a 38-model categorized Ollama picker showing PC speed estimates & honest trade-offs), offline Speech Engine, and Voice/Mic settings — also accessible anytime from **Home → Setup wizard**.
- **Hybrid local CPU speech & neural voice** — Silero VAD + `sherpa-onnx` (**NVIDIA Parakeet-TDT v2 `int8`** default, **TinyASR** 75-language ~30 MB INT4 Rust with native context biasing, `auto` hybrid routing, Moonshine v2, SenseVoice, Parakeet-TDT v3, and Whisper Small), fast `0.52s` end-of-speech endpointing, vectorized NumPy audio DSP, RNNoise suppression, optional **PipeWire WebRTC AEC3** echo cancellation, and offline **Kokoro-82M** neural TTS with instant barge-in (all bundled directly in the packages with `rapidocr-onnxruntime` and `kokoro-onnx`). Audio is transcribed locally and never uploaded for STT.
- **Set-of-Mark (SoM) visual grounding, <1 ms AX-tree & OCR pre-indexer, and instant local commands** — Quietly pre-indexes settled screens in the background (0% idle CPU, with 4×4 block-diff popup invalidation and multi-word box merging) so voice commands like `"Click Create Images"`, `"Circle the Google logo"`, or `"Underline Ask Google"` resolve pixel-exact coordinates in **<1 ms** with zero LLM calls, backed by **AT-SPI + RapidOCR** and crisp **Set-of-Mark** (`#1`, `#2`, …) for compact local VLMs (**Gemma 3 4B QAT**, **SmolVLM2 2.2B**). Common workspace, window, browser, Wikipedia/web search, local file/content search (`fd`/`ripgrep`), voice macros, Focus Pomodoro coach, Linux system health/lock commands, voice to-do list, scroll, media, brightness, math, clipboard, screenshot-save, and memory commands run locally with zero LLM calls.
- **Privacy Shield & Clean Web Reader** — Automatically pauses cloud screenshot uploads whenever a password manager (KeePassXC, Bitwarden, 1Password, keyring) or private/incognito window is focused, redacts secrets from logs/errors/clipboard, and extracts clean readable text from public URLs (with strict SSRF IP blocking) to save vision tokens.
- **Drive mode & cross-DE click-through overlays (Wayland + X11)** — Operates your desktop across **KDE Plasma (Wayland/X11), GNOME (Wayland/X11), Niri, Hyprland, Sway, XFCE, i3, Cinnamon, and MATE** using native compositor IPC, `xdg-desktop-portal` (with persistent restore tokens), Wayland layer-shell (`exclusive_zone = -1`), and automatic **32-bit ARGB X11/XWayland** click-through overlay & interactive HUD pill fallbacks.
- **Fast Cloud + Built-in Local Engine (`llama-server`)** — 60s persistent TLS pools, Anthropic prompt caching, OpenAI/Gemini thinking caps, `MEDIA_RESOLUTION_MEDIUM` vision prefill, and multi-step action batching for cloud models; plus an optional zero-idle-overhead offline GGUF + `mmproj` engine with Q8 KV-cache quantization, automatic Vulkan/CUDA GPU offload when available, and compatibility badges (`SmolVLM-500M`, `SmolVLM2 2.2B`, `Qwen2.5-VL 3B/7B`, `Gemma 3 4B/12B`, **Gemma 3 QAT 4B/12B/27B**, `UI-TARS-7B`, `Gemma 4 26B A4B`).
- **Hybrid In-App Updater (`Terminal Velocity`) & Built-In Reports** — Dedicated **Settings → Updates** tab supporting ~500 KB **Terminal Velocity** Python patches (SHA-256 verified with automatic crash-guard rollback) alongside 1-click full AppImage updates and Arch `pacman -U` upgrades, plus a dedicated **Reports** tab for zero-account private bug reports with optional screenshots and direct two-way maintainer replies.
- **Optional Skydive-style Live Stream Mode** — Off by default in Settings; streams voice and screen frames over official realtime WebSocket APIs with automatic fallback to standard turn-based execution on other providers.
- **Clickable top HUD bar & two-tier memory** — Persistent non-focusable overlay (`freedive-hud`) with a compact action menu (**Stop**, **PTT** / **Finish**, **Save shot**, **Quit**), ephemeral per-instance session cache, persistent **Saved** tab, **MarkItDown** local document conversion, **SQLite FTS5** hybrid search, and secret-redacted Wayland clipboard indexing.

## Quick Start

Download native packages directly from [**GitHub Releases (Latest)**](https://github.com/nng-tsp/FreeDive/releases/latest) — all 4 formats bundle the Rust GUI, Linux client, standalone Python 3.12 runtime, OCR, and TTS:

### Ubuntu / Debian / Linux Mint / Pop!_OS (`.deb`)

```sh
curl -LO https://github.com/nng-tsp/FreeDive/releases/download/v5.15.11/FreeDive-5.15.11-amd64.deb
sudo apt install ./FreeDive-5.15.11-amd64.deb
```

### Fedora / Nobara / openSUSE / RHEL (`.rpm`)

```sh
sudo dnf install https://github.com/nng-tsp/FreeDive/releases/download/v5.15.11/FreeDive-5.15.11-1.x86_64.rpm
```

### Arch Linux / CachyOS / EndeavourOS (`.pkg.tar.zst`)

```sh
sudo pacman -U https://github.com/nng-tsp/FreeDive/releases/download/v5.15.11/freedive-bin-5.15.11-1-x86_64.pkg.tar.zst
```

*(A ready-to-use `PKGBUILD` and `.SRCINFO` are also included in [`packaging/aur/`](packaging/aur/).)*

### Universal AppImage (Any Linux Distro)

Download the latest `FreeDive-x86_64.AppImage` from [**GitHub Releases (Latest)**](https://github.com/nng-tsp/FreeDive/releases/latest):

```sh
chmod +x FreeDive-x86_64.AppImage
./FreeDive-x86_64.AppImage
```

Install the host desktop services and utilities for your distro:

```sh
# Arch / CachyOS / EndeavourOS
sudo pacman -S pipewire pipewire-audio wireplumber xdg-desktop-portal libsecret mesa fuse2

# Ubuntu / Debian / Linux Mint / Pop!_OS
sudo apt install pipewire pipewire-audio wireplumber xdg-desktop-portal libsecret-tools libgl1 libfuse2

# Fedora / Nobara
sudo dnf install pipewire wireplumber xdg-desktop-portal libsecret mesa-libGL fuse-libs

# openSUSE Tumbleweed / Leap
sudo zypper install pipewire wireplumber xdg-desktop-portal libsecret-tools Mesa-libGL1 libfuse2
```

On first voice startup, FreeDive downloads its local speech weights (Silero VAD + `sherpa-onnx` models) into `~/.cache/freedive/models/`. Grant the ScreenCast portal permission for the monitor you want to control. For software OpenGL rendering set `LIBGL_ALWAYS_SOFTWARE=1`; if FUSE is unavailable pass `--appimage-extract-and-run`.

Add the Niri `layer-rule` for `^freedive-(hud|cursor)$` so overlays stay out of screen captures — see [`docs/USAGE.md`](docs/USAGE.md#niri-configuration).

### Build from source

Requires a current Rust toolchain, Python 3.12, `uv`, `clang`, `pkg-config`, `libpipewire`, `libxkbcommon`, and Wayland development libraries. Packaging also uses `curl`, `tar`, and `sha256sum`.

```sh
uv venv --python 3.12
uv pip install -e '.[dev]' sherpa-onnx==2.0.4
cargo build --release --locked --manifest-path clients/Cargo.toml -p freedive
cargo build --release --locked --manifest-path clients/Cargo.toml -p freedive-linux --features pipewire
clients/target/release/freedive
```

To build native Linux packages (`.scratch/appimage/FreeDive-x86_64.AppImage` and `.scratch/packages/`):

```sh
bash clients/linux/packaging/build-appimage.sh
bash clients/linux/packaging/build-deb.sh --appdir .scratch/appimage/FreeDive.AppDir
bash clients/linux/packaging/build-rpm.sh --appdir .scratch/appimage/FreeDive.AppDir
bash clients/linux/packaging/build-arch-pkg.sh --appdir .scratch/appimage/FreeDive.AppDir
```

For headless/CLI usage, run `./FreeDive-x86_64.AppImage client --help`.

## Providers

Configure planners in **Models & keys** across 34 organized providers (use a vision-capable model for screen tasks):

- **Free APIs** — **Gemini**, **OpenRouter** (`:free` vision discovery), **Groq**, **Mistral**, **NVIDIA NIM**, **Cerebras**, **SambaNova**, **GitHub Models**, **Cohere**, **Hugging Face**, **Cloudflare Workers AI**, and more.
- **Sign-in** — **ChatGPT / Codex CLI** (local `codex login`), **OpenRouter OAuth** (one-click sign-in), and **Google / Gemini**.
- **Paid / Credits** — **OpenAI**, **Anthropic**, **DeepSeek**, **xAI**, **Together**, **Fireworks**, **DeepInfra**, **Novita**, **Venice**, **Perplexity**, **Vercel AI Gateway**, and more.
- **Local / Offline** — **Built-in Local Engine (`llama-server`)**, **Ollama** (expanded vision & reasoning catalog + `/api/tags` discovery), **LM Studio**, **vLLM**, and custom **OpenAI-compatible** endpoints.

Full base URLs, env vars, and setup tips are in [`docs/USAGE.md`](docs/USAGE.md#provider-setup).

## Privacy & Credentials

- **Local-only STT & TTS** — Speech detection, transcription, Smart Turn endpointing, and Kokoro-82M voice synthesis all run locally on CPU. Only screenshots, transcripts, and task context go to a remote planner if you select one. Choose **Built-in Local Engine**, **Ollama**, **LM Studio**, or **vLLM** to keep planning 100% local too.
- **Credential storage** — **Save key** stores API keys in your desktop Secret Service keyring via `secret-tool`. If no keyring is available, it falls back to an owner-only `~/.config/freedive/secrets.toml` file (mode `0600`). Environment variables can also supply keys.
- **Saved passwords & clipboard redaction** — Entries saved as passwords in the **Saved** tab are masked in the UI and excluded from planner prompts and logs. Wayland clipboard indexing automatically strips secrets, tokens, and password-manager entries.
- **Local state** — Non-secret preferences live in `~/.config/freedive/desktop.toml`, UI appearance & icon pack selection in `~/.config/freedive/lunar-ui`, custom uploaded packs in `~/.config/freedive/icon_packs/`, shared VAD/alias config in `~/.config/freedive/config.toml`, the ScreenCast token in `~/.config/freedive/screencast_token`, and saved items in `~/.config/freedive/saved/` (directory `0700`, files `0600`). Keep local config and state out of source control.

## Verification

```sh
cargo fmt --manifest-path clients/Cargo.toml --all --check
cargo clippy --locked --manifest-path clients/Cargo.toml --workspace --all-targets -- -D warnings
cargo test --locked --manifest-path clients/Cargo.toml -p freedive -p freedive-client-core -p freedive-linux
```

## Community, Feature Requests & Support

Join the **FreeDive Discord** server to request features, report bugs, share custom icon packs, or get help:

- **Discord:** https://discord.gg/xPn8YdgB8F

## License & Credits

Copyright (c) 2026 **Thadakala Sathvik Patel (nng-tsp)**

FreeDive is dual-licensed:

- **Open-Source License ([GNU AGPL-3.0](LICENSE)):** Anyone may freely use, modify, and redistribute FreeDive, provided that any derivative work or network service built using FreeDive is also released as open-source under the GNU AGPL-3.0 license.
- **Commercial License:** Companies or organizations wishing to use FreeDive code in closed-source or proprietary products without complying with AGPL-3.0 copyleft requirements must obtain a separate commercial license from **Thadakala Sathvik Patel (NNG_2bgz_5)** (contact via the FreeDive Discord server or GitHub).

FreeDive is a fork of [walidboulanouar/freefall](https://github.com/walidboulanouar/freefall) (commit `67d3757`), whose original authors and contributors retain their copyrights under the MIT license (preserved verbatim in [LICENSE-UPSTREAM](LICENSE-UPSTREAM)).

- [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) — [Apache-2.0](https://github.com/k2-fsa/sherpa-onnx/blob/master/LICENSE) (local STT + `KeywordSpotter` wake-word engine)
- [Silero VAD](https://github.com/snakers4/silero-vad) — [MIT](https://github.com/snakers4/silero-vad/blob/master/LICENSE)
- [NVIDIA Parakeet-TDT 0.6B v2/v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) — [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) (downloaded as `sherpa-onnx` `int8` conversions)
- [Smart Turn v3](https://github.com/pipecat-ai/smart-turn) — BSD-2-Clause (lightweight ONNX semantic endpointing)
- [llama.cpp / libmtmd](https://github.com/ggml-org/llama.cpp) — MIT (optional Built-in Local Engine `llama-server`)
- [MarkItDown](https://github.com/microsoft/markitdown) — MIT (local PDF/DOCX/XLSX/PPTX/HTML-to-Markdown conversion)
- `tiny-skia` `0.12.0` — BSD-3-Clause (anti-aliased 2D vector overlay rasterization)
- `rustpotter` `3.0.2` — Apache-2.0 (offline pure-Rust wake-word spotter on PipeWire 24 kHz stream)
- `rapidocr-onnxruntime` `1.4.4` — Apache-2.0 (zero-LLM local CPU OCR)
- `kokoro-onnx` `0.6.1` — MIT wrapper / Apache-2.0 model weights (optional offline CPU neural TTS)
- `rapidfuzz` `4.0.1` — MIT (microsecond SIMD fuzzy voice-command typo recovery for safe non-destructive commands)
- `simpleeval` `1.0.8` — MIT (sandboxed zero-LLM offline math evaluator)
- `nnnoiseless` `0.5.2` — BSD-3-Clause (pure-Rust RNNoise real-time CPU noise suppression on the microphone stream)
- Embedded dashboard fonts — `epaint_default_fonts` license texts are bundled alongside `sherpa-onnx-LICENSE`, `LICENSE`, `README.md`, and `USAGE.md` under `usr/share/doc/freedive` inside the AppImage.


## My Note

Yes, I have used AI help. I am a student and JEE is in a month. I don't have much time, so I had to use AI to automate a few things, icons, and stuff. I made this because there is no GUI, user-friendly Skydive-like tool for my PC. Of course, there is Freefall and other Arch-compatible tools, but they either require an OpenAI paid plan or other big models that cost money. If you want to use local AI, you need to have an F1 PC. For people like me who have none of those, I wanted to make another option. I tried to make sure most of the processing is done on your PC so the AI model has to do less work, so that even free models can give you the Skydive feel. I used only open-source tools because they can be directly integrated into my code without the tension of copyrights and stuff. I tried to make it as perfect as possible, but due to my time constraints and inexperience in this kind of thing, I could not produce the best thing. I only tried it on CachyOS Niri, so I don't know about other distros and environments. I tried to make an intro for this (like a cool loading screen) using Gemini, but it made my head dive. I will try to make this even better with future updates and the inputs you give me. I can't work on this completely since I also need to manage JEE, so please understand. Thanks!

