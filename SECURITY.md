# Security

FreeDive can see your screen and, in Drive mode, control your mouse, keyboard, and Niri compositor actions. Treat it with the same care as any automation tool with desktop access.

## Reporting a vulnerability

Please report security issues privately through GitHub Security Advisories on this repository once public, rather than opening a public issue.

## How FreeDive handles data and permissions

- **Local-only speech recognition.** Voice activity detection (Silero VAD) and speech-to-text (NVIDIA Parakeet-TDT 0.6B v2 `int8` via `sherpa-onnx`) run locally on your CPU. Microphone audio is not uploaded for transcription.
- **Pluggable planners.** Screenshots, transcripts, and task context are sent only to the planner you configure in **Models & keys**. Use a local loopback server (Ollama, LM Studio, or vLLM) if you do not want screen frames leaving your machine.
- **Stop controls.** You can stop a running task or exit FreeDive from the top HUD menu (**Stop** / **Quit**), the dashboard, or by speaking `"stop"` / `"stop FreeDive"`. On compositors that report seat idle events, real mouse or keyboard input yields the virtual cursor.
- **Credential storage.** API keys saved via **Save key** are stored in your desktop Secret Service keyring (`secret-tool`). If no keyring is available, FreeDive falls back to an owner-only `~/.config/freedive/secrets.toml` file (mode `0600`). Environment variables are also supported.
- **Saved passwords.** Entries marked as passwords in the **Saved** tab are masked in the UI and excluded from planner prompts and logs.
- **No remote telemetry.** FreeDive does not phone home or collect analytics.
- **Pinned dependencies.** Python dependencies in `pyproject.toml` and Rust crates in `clients/Cargo.lock` are pinned to exact versions.

## What you should know

- **No automatic password-field redaction on Linux/Wayland.** Unlike macOS Accessibility capture, Wayland ScreenCast captures the shared monitor as a frame buffer and does not automatically black out password fields on screen. Pause or stop FreeDive before opening password managers or entering sensitive credentials on screen.
- **ScreenCast portal access.** Wayland ScreenCast permission is granted through `xdg-desktop-portal` for the monitor you select; the session restore token is stored locally in `~/.config/freedive/screencast_token`.
- **Local state.** Preferences and saved items live under `~/.config/freedive/` (with `saved/` at mode `0700` and files at `0600`). Ephemeral per-session memory lives under `~/.cache/freedive/sessions/` (`0600`) and is deleted on exit. Keep these directories private and out of version control.
- **Debug audio.** Setting `FREEDIVE_DEBUG_SAVE_AUDIO=1` (or `--debug-save-audio`) writes the latest spoken utterance to `/tmp/freedive_last_utt.wav` and `~/.cache/freedive/last_utt.wav`; leave it off unless troubleshooting your microphone.
