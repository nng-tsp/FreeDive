"""Private JSON pipe between the Rust dashboard and the Python runtime."""

import asyncio
import base64
import fcntl
import hashlib
import json
import os
import re
import secrets
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from urllib.parse import parse_qs, quote, urlsplit

import httpx

from .config import DEFAULT_BASE_URLS, _is_loopback, check_base_url, load_config
from .memory import SavedStore
from .providers import chatgpt, get_provider
from .providers.base import Message, ProviderError
from .providers.openrouter import list_models

ROOT = Path.home() / ".config/freedive"
LOCAL = {"embedded_local", "ollama", "lmstudio", "vllm", "openai-compatible"}
CUSTOM_URL_CLOUD = {"cloudflare"}
KEYLESS_OK = {"embedded_local"}
CLOUD_CATALOG_VENDORS = {
    "groq", "mistral", "nvidia", "zhipu", "siliconflow", "pollinations",
    "cohere", "dashscope", "modelscope", "xai", "together", "fireworks",
    "sambanova", "cerebras", "hyperbolic", "deepinfra", "novita",
    "huggingface", "venice", "requesty", "moonshot",
}
HUD_POSITIONS = ("top-left", "top-center", "top-right", "bottom-left", "bottom-center", "bottom-right")
DEFAULT_HUD_POSITION = "top-center"
STT_ENGINES = ("auto", "parakeet_v3", "parakeet_v2", "tinyasr", "sensevoice", "moonshine_v2", "whisper_small_en", "hex_local")
DEFAULT_STT_ENGINE = "parakeet_v2"
DEFAULT_TTS_VOICE = "af_heart"
DEFAULT_TTS_SPEED = 1.05
MODULE_DEFAULTS = {
    "mod_ocr": True,
    "mod_tts": True,
    "mod_wakeword": True,
    "mod_denoise": True,
    "mod_fuzzy": True,
    "mod_math": True,
    "mod_units": True,
    "mod_timers": True,
    "mod_docs": True,
    "mod_capture_tools": True,
    "mod_semantic_search": True,
    "mod_smart_turn": True,
    "mod_clipboard": True,
    "mod_privacy_shield": True,
    "mod_file_finder": True,
    "mod_web_reader": True,
    "mod_macros": True,
    "mod_pomodoro": True,
    "mod_sysinfo": True,
    "mod_quicknotes": True,
    "mod_aec": False,
    "mod_atspi": False,
    "mod_local_llm": False,
    "mod_ui_tars": False,
}
LIVE_PROVIDERS = (
    "openai-realtime:gpt-realtime-2.1",
    "gemini-live:gemini-live-1",
    "gemini-live:gemini-4-live",
)
DEFAULT_LIVE_PROVIDER = LIVE_PROVIDERS[0]
LIVE_DEFAULTS = {
    "live_mode": False,
    "live_provider": DEFAULT_LIVE_PROVIDER,
    "live_speak": False,
    "live_overlay": True,
    "live_instant": True,
}
_LIVE_KEY_VENDOR = {
    "openai-realtime": "openai",
    "gemini-live": "gemini",
}
_WAKEWORD_OFF_VALUES = ("0", "false", "no", "off")
PIPES = threading.Lock()


class UserError(ValueError):
    """Explicit, secret-free error safe to show directly in the dashboard."""


def normalize_url(url: str) -> str:
    raw = (url or "").strip().rstrip("/")
    if not raw:
        return ""
    try:
        parsed = httpx.URL(raw)
        if parsed.scheme and parsed.host:
            host = parsed.host.lower()
            if ":" in host and not host.startswith("["):
                host = f"[{host}]"
            netloc = f"{host}:{parsed.port}" if parsed.port is not None else host
            return f"{parsed.scheme.lower()}://{netloc}{parsed.path}".rstrip("/")
    except httpx.InvalidURL:
        pass
    return raw


def account_key(vendor: str, url: str) -> str:
    return vendor + ("@" + normalize_url(url) if vendor in LOCAL else "")


def sanitize_line(text: str, limit: int = 160) -> str:
    from . import redact

    cleaned = redact.redact(text or "")
    cleaned = re.sub(r"https?://\S+", "[url]", cleaned)
    cleaned = re.sub(r"[\x00-\x1f\x7f]+", " ", cleaned).strip()
    return cleaned[:limit]


def drain_stdin_lines(buf: bytearray, chunk: bytes) -> list[str]:
    """Append raw bytes to buf and return all complete newline-terminated lines."""
    buf.extend(chunk)
    lines = []
    while (idx := buf.find(b"\n")) >= 0:
        raw = bytes(buf[:idx])
        del buf[: idx + 1]
        lines.append(raw.decode("utf-8", errors="replace").strip())
    return lines


def terminate_group(proc: subprocess.Popen, wait_s: float = 4.0) -> None:
    if proc.poll() is not None:
        return
    try:
        os.killpg(proc.pid, signal.SIGTERM)
    except OSError:
        proc.terminate()
    try:
        proc.wait(wait_s)
        return
    except subprocess.TimeoutExpired:
        pass
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except OSError:
        proc.kill()
    try:
        proc.wait(2.0)
    except subprocess.TimeoutExpired:
        pass


def emit(**event):
    with PIPES:
        print(json.dumps(event), flush=True)


@contextmanager
def locked():
    ROOT.mkdir(mode=0o700, parents=True, exist_ok=True)
    os.chmod(ROOT, 0o700)
    with (ROOT / ".lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def atomic(path, text, mode=None):
    tomllib.loads(text)
    with tempfile.NamedTemporaryFile("w", encoding="utf-8", dir=ROOT, delete=False) as out:
        try:
            out.write(text)
            out.flush()
            if mode is not None:
                os.chmod(out.name, mode)
            os.fsync(out.fileno())
            os.replace(out.name, path)
        finally:
            Path(out.name).unlink(missing_ok=True)


def _load_toml_guarded(path: Path, *, mode: int | None = None) -> tuple[dict, str]:
    """Load a TOML file safely; quarantine corrupt files instead of crashing."""
    if not path.exists():
        return {}, ""
    try:
        if mode is not None:
            os.chmod(path, mode)
        text = path.read_text(encoding="utf-8-sig")
        data = tomllib.loads(text)
        return (data if isinstance(data, dict) else {}), text
    except (OSError, tomllib.TOMLDecodeError) as exc:
        try:
            backup = path.with_name(f"{path.name}.corrupt-{int(time.time())}")
            os.replace(path, backup)
            if mode is not None:
                os.chmod(backup, mode)
            emit(log=f"[desktop] Quarantined corrupt {path.name} -> {backup.name} ({type(exc).__name__})")
        except OSError:
            emit(log=f"[desktop] Ignored corrupt {path.name} ({type(exc).__name__})")
        return {}, ""


def credential(action, account, key=""):
    """Record backend selection so a locked keyring never resurrects an old key."""
    path = ROOT / "secrets.toml"
    with locked():
        data, _ = _load_toml_guarded(path, mode=0o600)
        previous = data.get(account)
        args = ["application", "freedive", "provider", account]

        def tool(command, value=None):
            try:
                return subprocess.run(["secret-tool", *command, *args], input=value, text=True,
                                      stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=15, check=False)
            except (OSError, subprocess.TimeoutExpired):
                return None

        if action == "load":
            if previous is True:
                result = tool(["lookup"])
                if not result or result.returncode:
                    raise UserError("Unlock your desktop keyring and try again")
                return result.stdout.rstrip("\n"), "Desktop keyring"
            return previous or "", "Local file · 0600" if previous else "No saved key · environment defaults apply"
        if action == "remove":
            if previous is True:
                result = tool(["clear"])
                if not result or result.returncode:
                    raise UserError("Could not remove the key from the desktop keyring")
            data.pop(account, None)
            status = "Key removed"
        else:
            if not key.strip():
                raise UserError("Enter a key first")
            result = tool(["store", "--label=FreeDive " + account], key.strip())
            if result and result.returncode == 0:
                data[account] = True
                status = "Saved to desktop keyring"
            elif previous is True:
                raise UserError("Unlock your desktop keyring and try again")
            else:
                data[account] = key.strip()
                status = "Saved locally · 0600"
        atomic(path, "".join(f"{json.dumps(k)} = {json.dumps(v)}\n" for k, v in data.items()), mode=0o600)
        return "", status


def settings(req):
    try:
        threshold = float(req.get("threshold", 0.45))
    except (TypeError, ValueError):
        raise UserError("Invalid speech threshold") from None
    if not 0.1 <= threshold <= 0.95:
        raise UserError("Invalid speech threshold")
    with locked():
        path = ROOT / "config.toml"
        parsed_cfg, text = _load_toml_guarded(path)
        line = f"vad_threshold = {threshold:.2f}"
        if "vad_threshold" in parsed_cfg:
            text = re.sub(r"(?m)^[ \t]*vad_threshold[ \t]*=[^#\n]*", line + " ", text, count=1)
        else:
            text = line + "\n" + text
        atomic(path, text)
        desktop_path = ROOT / "desktop.toml"
        existing, _ = _load_toml_guarded(desktop_path)
        defaults = {
            "provider": existing.get("provider", "gemini"),
            "model": existing.get("model", ""),
            "url": existing.get("url", ""),
            "device": existing.get("device", ""),
            "normalize": bool(existing.get("normalize", True)),
            "cursor": bool(existing.get("cursor", True)),
            "include_overlay_in_screenshots": bool(existing.get("include_overlay_in_screenshots", True)),
            "ptt": bool(existing.get("ptt", False)),
            **{k: bool(existing.get(k, v)) for k, v in MODULE_DEFAULTS.items()},
            "live_mode": bool(existing.get("live_mode", False)),
            "live_speak": bool(existing.get("live_speak", False)),
            "live_overlay": bool(existing.get("live_overlay", True)),
            "live_instant": bool(existing.get("live_instant", True)),
            "tts_voice": str(existing.get("tts_voice", DEFAULT_TTS_VOICE) or DEFAULT_TTS_VOICE),
            "tts_speed": float(existing.get("tts_speed", DEFAULT_TTS_SPEED) or DEFAULT_TTS_SPEED),
            "stt_cleanup": bool(existing.get("stt_cleanup", True)),
            "stt_vocab": str(existing.get("stt_vocab", "") or ""),
        }
        prefs = {}
        for k, default_val in defaults.items():
            val = req[k] if k in req and req[k] is not None else default_val
            if isinstance(default_val, bool):
                val = bool(val)
            elif isinstance(default_val, float):
                try:
                    val = round(max(0.6, min(1.6, float(val))), 2)
                except (TypeError, ValueError):
                    val = default_val
            elif isinstance(default_val, str):
                val = str(val)
            prefs[k] = val
        live_provider = req.get("live_provider")
        if live_provider is None:
            live_provider = existing.get("live_provider", DEFAULT_LIVE_PROVIDER)
        if live_provider not in LIVE_PROVIDERS:
            raise UserError("Invalid live stream provider")
        prefs["live_provider"] = live_provider
        hud_pos = req.get("hud_position")
        if hud_pos is None:
            hud_pos = existing.get("hud_position", DEFAULT_HUD_POSITION)
        if hud_pos not in HUD_POSITIONS:
            raise UserError("Invalid HUD position")
        prefs["hud_position"] = hud_pos
        stt_engine = req.get("stt_engine")
        if stt_engine is None:
            stt_engine = existing.get("stt_engine", DEFAULT_STT_ENGINE)
        if stt_engine not in STT_ENGINES:
            raise UserError("Invalid speech engine")
        prefs["stt_engine"] = stt_engine
        if "onboarding_done" in req:
            prefs["onboarding_done"] = bool(req["onboarding_done"])
        elif "onboarding_done" in existing:
            prefs["onboarding_done"] = bool(existing["onboarding_done"])
        atomic(desktop_path, "".join(f"{k} = {json.dumps(v)}\n" for k, v in prefs.items()))


def devices():
    seen: list[str] = []
    if shutil.which("pw-dump"):
        try:
            result = subprocess.check_output(["pw-dump"], timeout=3.0, stderr=subprocess.DEVNULL)
            for node in json.loads(result):
                props = (node.get("info") or {}).get("props", {})
                name = props.get("node.name")
                if str(props.get("media.class", "")).startswith("Audio/Source") and name and name not in seen:
                    seen.append(name)
                    yield name
        except (OSError, subprocess.SubprocessError, ValueError):
            pass
    if seen:
        return
    if shutil.which("pactl"):
        try:
            result = subprocess.check_output(["pactl", "list", "short", "sources"], timeout=1.0, stderr=subprocess.DEVNULL, text=True)
            for line in result.splitlines():
                parts = line.split("\t")
                if len(parts) >= 2 and parts[1] and not parts[1].endswith(".monitor") and parts[1] not in seen:
                    seen.append(parts[1])
                    yield parts[1]
        except (OSError, subprocess.SubprocessError, ValueError):
            pass
    if seen:
        return
    if shutil.which("arecord"):
        try:
            result = subprocess.check_output(["arecord", "-L"], timeout=1.0, stderr=subprocess.DEVNULL, text=True)
            for line in result.splitlines():
                if line and not line[0].isspace() and line not in ("null", "default") and line not in seen:
                    seen.append(line)
                    yield line
                    if len(seen) >= 8:
                        return
        except (OSError, subprocess.SubprocessError, ValueError):
            return


async def catalog():
    models = ["openrouter/free"]
    async with asyncio.timeout(10):
        listed = await list_models()
    for item in listed:
        if not isinstance(item, dict):
            continue
        arch = item.get("architecture") or {}
        if not isinstance(arch, dict):
            continue
        model_id = item.get("id") or ""
        inputs = arch.get("input_modalities") or []
        outputs = arch.get("output_modalities") or []
        if model_id.endswith(":free") and "image" in inputs and "text" in outputs:
            models.append(model_id)
    return models


def _module_bool(req: dict, prefs: dict, key: str) -> bool:
    if key in req and req[key] is not None:
        return bool(req[key])
    if key in prefs and prefs[key] is not None:
        return bool(prefs[key])
    return MODULE_DEFAULTS[key]


def _apply_module_env(target_env: dict[str, str], req: dict, prefs: dict) -> None:
    target_env["FREEDIVE_OCR"] = "1" if _module_bool(req, prefs, "mod_ocr") else "0"
    target_env["FREEDIVE_TTS"] = "1" if _module_bool(req, prefs, "mod_tts") else "0"
    tts_voice = str(req.get("tts_voice") or prefs.get("tts_voice") or DEFAULT_TTS_VOICE).strip() or DEFAULT_TTS_VOICE
    try:
        tts_speed = max(0.6, min(1.6, float(req.get("tts_speed") or prefs.get("tts_speed") or DEFAULT_TTS_SPEED)))
    except (TypeError, ValueError):
        tts_speed = DEFAULT_TTS_SPEED
    target_env["FREEDIVE_TTS_VOICE"] = tts_voice
    target_env["FREEDIVE_TTS_SPEED"] = f"{tts_speed:.2f}"
    target_env["FREEDIVE_DENOISE"] = "1" if _module_bool(req, prefs, "mod_denoise") else "0"
    target_env["FREEDIVE_FUZZY"] = "1" if _module_bool(req, prefs, "mod_fuzzy") else "0"
    target_env["FREEDIVE_MATH"] = "1" if _module_bool(req, prefs, "mod_math") else "0"
    target_env["FREEDIVE_UNITS"] = "1" if _module_bool(req, prefs, "mod_units") else "0"
    target_env["FREEDIVE_TIMERS"] = "1" if _module_bool(req, prefs, "mod_timers") else "0"
    target_env["FREEDIVE_DOCS"] = "1" if _module_bool(req, prefs, "mod_docs") else "0"
    target_env["FREEDIVE_CAPTURE_TOOLS"] = "1" if _module_bool(req, prefs, "mod_capture_tools") else "0"
    target_env["FREEDIVE_SEMANTIC_SEARCH"] = "1" if _module_bool(req, prefs, "mod_semantic_search") else "0"
    target_env["FREEDIVE_SMART_TURN"] = "1" if _module_bool(req, prefs, "mod_smart_turn") else "0"
    target_env["FREEDIVE_CLIPBOARD_INTEL"] = "1" if _module_bool(req, prefs, "mod_clipboard") else "0"
    target_env["FREEDIVE_PRIVACY_SHIELD"] = "1" if _module_bool(req, prefs, "mod_privacy_shield") else "0"
    target_env["FREEDIVE_FILE_FINDER"] = "1" if _module_bool(req, prefs, "mod_file_finder") else "0"
    target_env["FREEDIVE_WEB_READER"] = "1" if _module_bool(req, prefs, "mod_web_reader") else "0"
    target_env["FREEDIVE_MACROS"] = "1" if _module_bool(req, prefs, "mod_macros") else "0"
    target_env["FREEDIVE_POMODORO"] = "1" if _module_bool(req, prefs, "mod_pomodoro") else "0"
    target_env["FREEDIVE_SYSINFO"] = "1" if _module_bool(req, prefs, "mod_sysinfo") else "0"
    target_env["FREEDIVE_QUICKNOTES"] = "1" if _module_bool(req, prefs, "mod_quicknotes") else "0"
    target_env["FREEDIVE_AEC"] = "1" if _module_bool(req, prefs, "mod_aec") else "0"
    target_env["FREEDIVE_ATSPI"] = "1" if _module_bool(req, prefs, "mod_atspi") else "0"
    target_env["FREEDIVE_LOCAL_LLM"] = "1" if _module_bool(req, prefs, "mod_local_llm") else "0"
    target_env["FREEDIVE_UI_TARS"] = "1" if _module_bool(req, prefs, "mod_ui_tars") else "0"
    stt_cleanup = req.get("stt_cleanup")
    if stt_cleanup is None:
        stt_cleanup = prefs.get("stt_cleanup", True)
    target_env["FREEDIVE_STT_CLEANUP"] = "1" if bool(stt_cleanup) else "0"
    stt_vocab = req.get("stt_vocab")
    if stt_vocab is None:
        stt_vocab = prefs.get("stt_vocab", "")
    target_env["FREEDIVE_STT_VOCAB"] = str(stt_vocab or "").strip()
    if _module_bool(req, prefs, "mod_wakeword"):
        existing_ww = target_env.get("FREEDIVE_WAKEWORD", "").strip().lower()
        if not existing_ww or existing_ww in _WAKEWORD_OFF_VALUES:
            target_env["FREEDIVE_WAKEWORD"] = "1"
    else:
        target_env["FREEDIVE_WAKEWORD"] = "0"


def _apply_live_env(target_env: dict[str, str], req: dict, prefs: dict, cfg) -> None:
    def _flag(name: str, default: bool) -> bool:
        if name in req and req[name] is not None:
            return bool(req[name])
        if name in prefs and prefs[name] is not None:
            return bool(prefs[name])
        return default

    live_mode = _flag("live_mode", False)
    live_provider = req.get("live_provider") or prefs.get("live_provider") or DEFAULT_LIVE_PROVIDER
    if live_provider not in LIVE_PROVIDERS:
        live_provider = DEFAULT_LIVE_PROVIDER
    target_env["FREEDIVE_LIVE_MODE"] = "1" if live_mode else "0"
    target_env["FREEDIVE_LIVE_PROVIDER"] = live_provider
    target_env["FREEDIVE_LIVE_SPEAK"] = "1" if _flag("live_speak", False) else "0"
    target_env["FREEDIVE_LIVE_OVERLAY"] = "1" if _flag("live_overlay", True) else "0"
    target_env["FREEDIVE_LIVE_INSTANT"] = "1" if _flag("live_instant", True) else "0"
    if not live_mode:
        return
    live_prefix = live_provider.partition(":")[0]
    key_vendor = _LIVE_KEY_VENDOR.get(live_prefix)
    if not key_vendor:
        return
    env_names = cfg.key_envs.get(key_vendor) or []
    if env_names and not any(target_env.get(n) for n in env_names):
        try:
            saved_key = credential("load", key_vendor)[0].strip()
        except (UserError, subprocess.TimeoutExpired):
            saved_key = ""
        if saved_key:
            target_env[env_names[0]] = saved_key


def environment(req, *, allow_missing_key: bool = False):
    vendor = str(req.get("provider") or "").strip()
    cfg = load_config()
    prefs = load_desktop_prefs()
    stt_engine = req.get("stt_engine") or prefs.get("stt_engine") or DEFAULT_STT_ENGINE
    if stt_engine not in STT_ENGINES:
        stt_engine = DEFAULT_STT_ENGINE
    env = os.environ.copy()
    overlay_shots = req.get("include_overlay_in_screenshots")
    if overlay_shots is None:
        overlay_shots = prefs.get("include_overlay_in_screenshots", True)
    env.update(FREEDIVE_PROVIDER=vendor + ":" + req["model"], FREEDIVE_STT="parakeet:v2",
               FREEDIVE_STT_ENGINE=stt_engine,
               FREEDIVE_OVERLAY_IN_SCREENSHOTS="1" if bool(overlay_shots) else "0",
               FREEDIVE_VAD_THRESHOLD=str(req["threshold"]), FREEDIVE_DEVICE=req["device"],
               FREEDIVE_NORMALIZE=str(int(req["normalize"])), FREEDIVE_PTT_ONLY=str(int(req["ptt"])),
               FREEDIVE_GUI="1", PYTHONUNBUFFERED="1")
    _apply_module_env(env, req, prefs)
    _apply_live_env(env, req, prefs, cfg)
    url = ""
    if vendor in LOCAL or vendor in CUSTOM_URL_CLOUD:
        raw_url = (req.get("url") or DEFAULT_BASE_URLS.get(vendor, "")).rstrip("/")
        if not raw_url or httpx.URL(raw_url).userinfo or "?" in raw_url or "#" in raw_url:
            raise UserError("Enter a server URL without credentials or query parameters")
        if vendor == "cloudflare" and "ACCOUNT_ID" in raw_url:
            raise UserError("Replace ACCOUNT_ID in the Cloudflare base URL with your real Account ID")
        if vendor in LOCAL:
            url = raw_url
        env["FREEDIVE_" + vendor.upper().replace("-", "_") + "_BASE_URL"] = raw_url
    key = (req.get("key") or "").strip()
    if not key and vendor != "chatgpt":
        try:
            key = credential("load", account_key(vendor, url))[0].strip()
        except (UserError, subprocess.TimeoutExpired) as exc:
            if allow_missing_key:
                emit(
                    log=(
                        "[desktop] warning: keyring unavailable during standby "
                        f"({sanitize_line(str(exc), 120)}); continuing without saved key"
                    )
                )
                key = ""
            elif vendor not in KEYLESS_OK:
                raise
            else:
                key = ""
    if vendor in ("lmstudio", "vllm"):
        env.pop("OPENAI_COMPATIBLE_API_KEY", None)
    if vendor in LOCAL and not key:
        is_default = normalize_url(url) == normalize_url(DEFAULT_BASE_URLS[vendor])
        if not is_default:
            # A custom endpoint must never inherit another server's token.
            for name in cfg.key_envs.get(vendor, ["OPENAI_COMPATIBLE_API_KEY"]):
                env.pop(name, None)
        elif vendor != "openai-compatible":
            env.pop("OPENAI_COMPATIBLE_API_KEY", None)
    if key:
        names = cfg.key_envs.get(vendor) or ["OPENAI_COMPATIBLE_API_KEY"]
        env[names[0]] = key
    return env


async def probe():
    config = load_config()
    provider = get_provider(config.provider, config)
    vendor = (config.provider or "").split(":", 1)[0].strip().lower()
    timeout_s = 90 if vendor in LOCAL else 30
    async with asyncio.timeout(timeout_s):
        async for token in provider.stream([Message("user", "Reply with OK.")], max_tokens=32):
            if token.strip():
                return
    raise UserError("Empty response")


def mic_test():
    from .audio.sherpa_local import SherpaMicPipeline
    cfg = load_config()
    done = threading.Event()

    def heard(text, vad, stt):
        emit(status="Heard " + text if text else "No speech detected", heard=text)
        done.set()

    mic = SherpaMicPipeline(vad_threshold=cfg.vad_threshold, aliases=cfg.stt_aliases,
                            on_transcript=heard, debug_save_audio=False)
    mic.start()
    try:
        emit(status="Speak a short command now")
        if not done.wait(15):
            emit(status="No speech detected in 15 seconds")
    finally:
        mic.stop()


def load_desktop_prefs():
    prefs = ROOT / "desktop.toml"
    if not prefs.exists():
        return {}
    try:
        return tomllib.loads(prefs.read_text(encoding="utf-8-sig"))
    except (OSError, tomllib.TOMLDecodeError):
        emit(log="[desktop] Ignored corrupt desktop.toml")
        return {}


def run_openrouter_oauth():
    """Run OpenRouter's documented OAuth PKCE flow on a local loopback port."""
    verifier = secrets.token_urlsafe(48)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode("ascii")).digest()).rstrip(b"=").decode("ascii")
    result: dict[str, str] = {}
    done = threading.Event()

    class CallbackHandler(BaseHTTPRequestHandler):
        def do_GET(self):  # noqa: N802
            parsed = urlsplit(self.path)
            if parsed.path != "/callback":
                self.send_response(404)
                self.end_headers()
                return
            params = parse_qs(parsed.query)
            if "code" in params and params["code"]:
                result["code"] = params["code"][0]
                body = b"<html><body style='font-family:sans-serif;background:#0d121a;color:#e6eef8;padding:40px'><h2>FreeDive signed in with OpenRouter</h2><p>You can close this tab and return to FreeDive.</p></body></html>"
                self.send_response(200)
            else:
                result["error"] = (params.get("error") or ["Authorization cancelled"])[0]
                body = b"<html><body style='font-family:sans-serif;background:#0d121a;color:#e88b8b;padding:40px'><h2>OpenRouter sign-in cancelled</h2><p>You can close this tab and return to FreeDive.</p></body></html>"
                self.send_response(400)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            done.set()

        def log_message(self, format, *args):  # noqa: A002
            return

    server = HTTPServer(("127.0.0.1", 0), CallbackHandler)
    port = server.server_address[1]
    callback_url = f"http://127.0.0.1:{port}/callback"
    auth_url = (
        f"https://openrouter.ai/auth?callback_url={quote(callback_url, safe='')}"
        f"&code_challenge={challenge}&code_challenge_method=S256"
    )
    thread = threading.Thread(target=lambda: (server.handle_request() if not done.is_set() else None), daemon=True)
    thread.start()
    try:
        try:
            subprocess.Popen(
                ["xdg-open", auth_url],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
        except OSError:
            raise UserError("Could not open browser for OpenRouter sign-in") from None
        emit(status="Complete OpenRouter sign-in in your browser…")
        if not done.wait(180):
            raise UserError("OpenRouter sign-in timed out")
        if "code" not in result:
            raise UserError(f"OpenRouter sign-in failed · {sanitize_line(result.get('error', 'cancelled'))}")
        resp = httpx.post(
            "https://openrouter.ai/api/v1/auth/keys",
            json={"code": result["code"], "code_verifier": verifier, "code_challenge_method": "S256"},
            timeout=20,
        )
        resp.raise_for_status()
        api_key = (resp.json().get("key") or "").strip()
        if not api_key:
            raise UserError("OpenRouter returned no API key")
        _, storage_status = credential("save", "openrouter", api_key)
        return storage_status, api_key
    except httpx.HTTPError as exc:
        raise UserError(f"OpenRouter key exchange failed · {type(exc).__name__}") from None
    finally:
        server.server_close()


def codex_auth_status() -> str:
    """Return 'chatgpt', 'api-key', 'signed-out', 'not-installed', or 'unknown'."""
    codex_bin = chatgpt.find_codex(load_config())
    if not codex_bin:
        return "not-installed"
    return chatgpt.login_status(codex_bin)


def _secrets_snapshot() -> dict:
    path = ROOT / "secrets.toml"
    if not path.exists():
        return {}
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8-sig"))
        return data if isinstance(data, dict) else {}
    except (OSError, tomllib.TOMLDecodeError):
        return {}


def provider_auth_entry(
    vendor: str,
    url: str = "",
    *,
    secrets_data: dict | None = None,
    cfg=None,
    codex_state: str | None = None,
) -> dict[str, str]:
    """Return secret-free auth/readiness status for any provider."""
    if vendor == "chatgpt":
        auth = codex_state if codex_state is not None else codex_auth_status()
        if auth == "chatgpt":
            return {"state": "signed-in", "source": "codex-chatgpt", "label": "Signed in · ChatGPT"}
        if auth == "api-key":
            return {"state": "signed-in", "source": "codex-api-key", "label": "Signed in · API key"}
        if auth == "not-installed":
            return {"state": "not-installed", "source": "none", "label": "Codex CLI not found"}
        if auth == "signed-out":
            return {"state": "missing", "source": "none", "label": "Not signed in"}
        return {"state": "unknown", "source": "none", "label": "Status unknown"}

    cfg = cfg or load_config()
    data = _secrets_snapshot() if secrets_data is None else secrets_data
    account = account_key(vendor, url)
    stored = data.get(account)
    if stored is True:
        return {"state": "key-saved", "source": "keyring", "label": "Key saved · keyring"}
    if isinstance(stored, str) and stored.strip():
        return {"state": "key-saved", "source": "local-file", "label": "Key saved · 0600 file"}

    env_names = cfg.key_envs.get(vendor) or []
    for name in env_names:
        if os.environ.get(name, "").strip():
            return {"state": "env", "source": "env", "label": f"Using {name}"}

    if vendor in KEYLESS_OK or vendor in LOCAL:
        return {"state": "keyless", "source": "keyless", "label": "Ready · key optional"}
    return {"state": "missing", "source": "none", "label": "No key saved"}


ALL_PROVIDERS = (
    "gemini", "openrouter", "groq", "mistral", "nvidia", "zhipu", "siliconflow",
    "cloudflare", "pollinations", "cohere", "dashscope", "modelscope",
    "chatgpt",
    "openai", "anthropic", "deepseek", "vercel", "xai", "together", "fireworks",
    "sambanova", "cerebras", "hyperbolic", "deepinfra", "novita", "huggingface",
    "venice", "requesty", "moonshot",
    "ollama", "lmstudio", "vllm", "openai-compatible", "embedded_local",
)


def all_provider_statuses(cfg=None) -> dict[str, dict[str, str]]:
    cfg = cfg or load_config()
    secrets_data = _secrets_snapshot()
    codex_state = codex_auth_status()
    out: dict[str, dict[str, str]] = {}
    for vendor in ALL_PROVIDERS:
        url = DEFAULT_BASE_URLS.get(vendor, "") if vendor in LOCAL else ""
        out[vendor] = provider_auth_entry(
            vendor,
            url,
            secrets_data=secrets_data,
            cfg=cfg,
            codex_state=codex_state if vendor == "chatgpt" else None,
        )
    return out


def run_codex_login():
    codex_bin = chatgpt.find_codex(load_config())
    if not codex_bin:
        raise UserError("Codex CLI not found · install Codex CLI and try again")
    proc = subprocess.Popen(
        [codex_bin, "login"],
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
        start_new_session=True,
    )
    try:
        output, _ = proc.communicate(timeout=180)
    except subprocess.TimeoutExpired:
        terminate_group(proc, wait_s=2.0)
        raise UserError("Codex sign-in timed out") from None
    if proc.returncode != 0:
        lines = [ln.strip() for ln in (output or "").splitlines() if ln.strip()]
        detail = sanitize_line(lines[-1]) if lines else ""
        if detail:
            raise UserError(f"Codex sign-in failed · {detail}")
        raise UserError(f"Codex sign-in failed (exit {proc.returncode})")


def _pipewire_ready() -> bool:
    """Check whether PipeWire or PulseAudio is reachable (socket -> CLI -> devices -> which)."""
    if os.environ.get("PIPEWIRE_REMOTE"):
        return True
    xdg_runtime = os.environ.get("XDG_RUNTIME_DIR", "").strip()
    if xdg_runtime:
        runtime_dir = Path(xdg_runtime)
        if (runtime_dir / "pipewire-0").exists() or (runtime_dir / "pulse" / "native").exists():
            return True
    for cmd in (["pw-cli", "info", "0"], ["pactl", "info"]):
        if shutil.which(cmd[0]):
            try:
                res = subprocess.run(
                    cmd,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    timeout=1.5,
                    check=False,
                )
                if res.returncode == 0:
                    return True
            except (OSError, subprocess.SubprocessError):
                pass
    if list(devices()):
        return True
    return bool(shutil.which("pw-record") or shutil.which("parecord"))


def session(req, standby=False):
    if standby:
        emit(prewarm={"stage": "pipewire", "pct": 0.20, "label": "Checking PipeWire audio & Wayland…",
                      "pipewire": False, "brain": False, "stt": False, "ocr": False, "tts": False})
        pw_ok = _pipewire_ready()
        emit(prewarm={"stage": "brain", "pct": 0.42,
                      "label": "Starting voice brain & WebSocket…",
                      "pipewire": pw_ok, "brain": False, "stt": False, "ocr": False, "tts": False})
    env = environment(req, allow_missing_key=standby)
    client_env = os.environ.copy()
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    address = f"ws://127.0.0.1:{port}/v1/session"
    auth = dict(FREEDIVE_OWNER_TOKEN=secrets.token_hex(32), FREEDIVE_OWNER_BRAIN=address)
    env.update(auth, FREEDIVE_EXIT_WITH_APP="1")
    prefs = load_desktop_prefs()
    hud_pos = req.get("hud_position") or prefs.get("hud_position") or DEFAULT_HUD_POSITION
    if hud_pos not in HUD_POSITIONS:
        hud_pos = DEFAULT_HUD_POSITION
    overlay_shots = req.get("include_overlay_in_screenshots")
    if overlay_shots is None:
        overlay_shots = prefs.get("include_overlay_in_screenshots", True)
    client_env.update(
        auth,
        FREEDIVE_CURSOR=str(int(req["cursor"])),
        FREEDIVE_OVERLAY_IN_SCREENSHOTS="1" if bool(overlay_shots) else "0",
        FREEDIVE_GUI="1",
        FREEDIVE_HUD_POS=hud_pos,
    )
    _apply_module_env(client_env, req, prefs)
    client_env.pop("FREEDIVE_DENY_CONFIRMATIONS", None)
    children = []
    threads = []
    stop = threading.Event()
    activated = threading.Event()
    stt_done = threading.Event()
    ocr_done = threading.Event()
    stt_ok_flag = False
    stt_downloading = False
    stt_dl_pct: int | None = None
    ocr_ok_flag = False
    tts_ok_flag = False
    prewarm_lock = threading.Lock()
    if not standby:
        activated.set()
    stdin_fd = sys.stdin.fileno()
    stdin_buf = bytearray()
    pw_ok_flag = True if not standby else pw_ok
    brain_ok = threading.Event()

    def poll_controls(delay):
        if stop.is_set():
            return True
        try:
            ready = select.select([stdin_fd], [], [], delay)[0]
        except (InterruptedError, OSError):
            return stop.is_set()
        if not ready:
            return stop.is_set()
        try:
            chunk = os.read(stdin_fd, 4096)
        except BlockingIOError:
            return stop.is_set()
        except OSError:
            return True
        if not chunk:
            return True
        for command in drain_stdin_lines(stdin_buf, chunk):
            if command == "activate":
                activated.set()
                continue
            if command != "ptt":
                return True
            if len(children) == 2 and children[1].poll() is None:
                children[1].send_signal(signal.SIGUSR1)
        return stop.is_set()

    cfg = load_config()
    hidden = {auth["FREEDIVE_OWNER_TOKEN"]}
    for names in cfg.key_envs.values():
        for name in names:
            val = (env.get(name) or "").strip()
            if len(val) >= 4:
                hidden.add(val)
            client_env.pop(name, None)
    req_key = (req.get("key") or "").strip()
    if len(req_key) >= 4:
        hidden.add(req_key)
    hidden_sorted = sorted(hidden, key=len, reverse=True)

    _stt_names = {
        "tinyasr": "TinyASR",
        "parakeet_v2": "Parakeet-TDT v2",
        "parakeet_v3": "Parakeet-TDT v3",
        "sensevoice": "SenseVoice",
        "moonshine_v2": "Moonshine v2",
        "whisper_small_en": "Whisper small.en",
        "hex_local": "Hex",
        "auto": "Auto Hybrid STT",
    }
    stt_label = _stt_names.get(env.get("FREEDIVE_STT_ENGINE", DEFAULT_STT_ENGINE), "Local STT")

    def _emit_prewarm_state():
        both_done = stt_done.is_set() and ocr_done.is_set()
        if both_done:
            if stt_ok_flag and ocr_ok_flag:
                label = f"Engine hot · {stt_label} + RapidOCR ready"
            elif stt_ok_flag:
                label = f"Engine hot · {stt_label} ready"
            else:
                label = "Brain hot · Models load on demand"
            emit(prewarm={"stage": "ready", "pct": 1.0, "label": label,
                          "pipewire": pw_ok_flag, "brain": brain_ok.is_set(),
                          "stt": stt_ok_flag, "ocr": ocr_ok_flag, "tts": tts_ok_flag})
        else:
            if stt_downloading and not stt_done.is_set():
                pct = 0.55 + (0.30 * (stt_dl_pct or 0) / 100.0)
                label = (
                    f"Downloading {stt_label} ({stt_dl_pct}%)…"
                    if stt_dl_pct is not None
                    else f"Downloading {stt_label} (first run)…"
                )
            elif stt_done.is_set():
                pct = 0.86
                label = "Warming RapidOCR…"
            elif ocr_done.is_set():
                pct = 0.86
                label = f"Warming {stt_label} speech engine…"
            else:
                pct = 0.70
                label = f"Warming {stt_label} & RapidOCR…"
            emit(prewarm={"stage": "stt", "pct": round(pct, 2), "label": label,
                          "pipewire": pw_ok_flag, "brain": brain_ok.is_set(),
                          "stt": stt_ok_flag, "ocr": ocr_ok_flag, "tts": tts_ok_flag})

    last_client_err = ""

    def forward(pipe):
        nonlocal stt_ok_flag, stt_downloading, stt_dl_pct, ocr_ok_flag, tts_ok_flag, last_client_err
        with pipe:
            for line in pipe:
                for value in hidden_sorted:
                    line = line.replace(value, "[hidden]")
                clean = line.rstrip()[:1200]
                low = clean.lower()
                if any(tok in low for tok in ("error", "failed", "refused", "cancelled", "canceled", "missing", "unavailable", "no pipewire", "portal")):
                    last_client_err = sanitize_line(clean, 180)
                if standby:
                    changed = False
                    with prewarm_lock:
                        if not stt_done.is_set() and "[stt] loaded " in clean:
                            stt_ok_flag = True
                            stt_downloading = False
                            stt_dl_pct = None
                            stt_done.set()
                            changed = True
                        elif not stt_done.is_set() and "[stt] downloading" in low:
                            stt_downloading = True
                            changed = True
                        elif not stt_done.is_set() and stt_downloading and clean.startswith("[stt] ") and "%" in clean:
                            m_pct = re.search(r":\s*(\d{1,3})%", clean)
                            if m_pct:
                                new_pct = min(100, int(m_pct.group(1)))
                                if new_pct != stt_dl_pct:
                                    stt_dl_pct = new_pct
                                    changed = True
                        elif not stt_done.is_set() and "[stt] warmup error" in clean:
                            stt_downloading = False
                            stt_done.set()
                            changed = True
                        elif not ocr_done.is_set() and "[ocr] loaded " in clean:
                            ocr_ok_flag = True
                            ocr_done.set()
                            changed = True
                        elif not ocr_done.is_set() and ("[ocr] warmup error" in clean or "[ocr] disabled" in clean):
                            ocr_done.set()
                            changed = True
                        elif "[tts] loaded " in clean and not tts_ok_flag:
                            tts_ok_flag = True
                            changed = True
                    if changed:
                        _emit_prewarm_state()
                emit(log=clean)

    def spawn(argv, child_env, keep_stdin=False):
        proc = subprocess.Popen(
            argv,
            env=child_env,
            stdin=subprocess.PIPE if keep_stdin else subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            errors="replace",
            start_new_session=True,
        )
        children.append(proc)
        thread = threading.Thread(target=forward, args=(proc.stdout,), daemon=True)
        thread.start()
        threads.append(thread)
        return proc

    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(sig, lambda *_: stop.set())
    try:
        # Keep brain's stdin pipe open so FREEDIVE_EXIT_WITH_APP=1 only fires when
        # this supervisor closes or crashes (DEVNULL triggers immediate EOF -> SIGTERM).
        brain = spawn([sys.executable, "-I", "-c", "from freedive.cli import main; raise SystemExit(main())",
                       "serve", "--host", "127.0.0.1", "--port", str(port)], env, keep_stdin=True)
        deadline = time.monotonic() + 25
        while True:
            if poll_controls(0.05):
                return
            if brain.poll() is not None:
                raise UserError(f"Brain failed to start (exit {brain.returncode})")
            if time.monotonic() > deadline:
                raise UserError("Brain failed to start (timed out)")
            try:
                with socket.create_connection(("127.0.0.1", port), timeout=0.1):
                    break
            except OSError:
                continue
        brain_ok.set()
        if standby:
            _emit_prewarm_state()
        while standby and not activated.is_set():
            if poll_controls(0.12):
                return
            if brain.poll() is not None:
                raise UserError(f"Standby brain exited ({brain.returncode})")
        if stop.is_set():
            return
        if standby:
            _ensure_embedded_local_running(req)
            settings(req)
        exe = Path(os.environ["FREEDIVE_CLIENT"])
        last_client_err = ""
        client = spawn([exe, "--brain", address, "--mode", "drive"], client_env)
        while not poll_controls(0.08):
            if client.poll() is not None or brain.poll() is not None:
                if client.returncode != 0:
                    detail = last_client_err or "Session disconnected · check diagnostics and restart"
                    emit(error=detail)
                break
    finally:
        for proc in reversed(children):
            if proc.stdin is not None:
                try:
                    proc.stdin.close()
                except (OSError, ValueError):
                    pass
            terminate_group(proc, wait_s=4.0)
        for thread in threads:
            thread.join(timeout=1.0)


def saved_store() -> SavedStore:
    return SavedStore(ROOT / "saved", legacy_path=ROOT / "memory.json")


def _open_detached(target: Path) -> None:
    try:
        subprocess.Popen(
            ["xdg-open", str(target)],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
    except OSError as exc:
        raise UserError(f"Could not open path ({type(exc).__name__})") from None


def _saved_payload(store) -> dict:
    data = store.load()
    files_dir = store.files_dir
    for item in data.get("items", []):
        rel = item.get("file") or ""
        if rel:
            item["path"] = str((files_dir / rel).resolve())
    return data


def handle_saved(action: str, req: dict) -> None:
    store = saved_store()
    try:
        if action == "saved_list":
            emit(saved=_saved_payload(store))
            return
        if action == "saved_add_instance":
            inst = store.create_instance(str(req.get("name") or ""))
            emit(saved=_saved_payload(store), status=f"Created folder {sanitize_line(inst['name'], 60)}")
            return
        if action == "saved_rename_instance":
            inst_id = str(req.get("instance_id") or req.get("id") or "")
            inst = store.rename_instance(inst_id, str(req.get("name") or ""))
            emit(saved=_saved_payload(store), status=f"Renamed folder to {sanitize_line(inst['name'], 60)}")
            return
        if action == "saved_delete_instance":
            inst_id = str(req.get("instance_id") or req.get("id") or "")
            count = store.delete_instance(inst_id)
            emit(saved=_saved_payload(store), status=f"Deleted folder ({count} item{'s' if count != 1 else ''})")
            return
        if action == "saved_add_item":
            instance_id = str(req.get("instance_id") or "").strip() or ("i_" + secrets.token_hex(6))
            kind = str(req.get("kind") or "note")
            title = str(req.get("title") or "")
            content = str(req.get("content") or "")
            src_path = req.get("src_path") or None
            ext = str(req.get("ext") or "")
            store.add_item(instance_id, kind, title, content=content, src_path=src_path, ext=ext)
            status = "Saved password (hidden)" if kind == "password" else f"Saved {kind}"
            emit(saved=_saved_payload(store), status=status)
            return
        if action == "saved_update_item":
            kwargs = {}
            for field in ("title", "content", "kind", "instance_id"):
                if field in req and req[field] is not None:
                    kwargs[field] = str(req[field])
            item_id = str(req.get("item_id") or req.get("id") or "")
            store.update_item(item_id, **kwargs)
            emit(saved=_saved_payload(store), status="Updated item")
            return
        if action == "saved_delete_item":
            item_id = str(req.get("item_id") or req.get("id") or "")
            removed = store.delete_item(item_id)
            emit(saved=_saved_payload(store), status="Deleted item" if removed else "Item not found")
            return
        if action == "saved_open_item":
            item_id = str(req.get("item_id") or req.get("id") or "")
            path = store.item_path(item_id)
            if path is None or not path.resolve().is_relative_to(store.files_dir.resolve()):
                raise UserError("Saved file not found")
            _open_detached(path)
            emit(saved=_saved_payload(store), status="Opened file")
            return
        if action == "saved_open_folder":
            store.saved_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
            os.chmod(store.saved_dir, 0o700)
            _open_detached(store.saved_dir)
            emit(saved=_saved_payload(store), status="Opened Saved folder")
            return
        raise UserError(f"Unknown saved action: {sanitize_line(action, 40)}")
    except (ValueError, KeyError, OSError) as exc:
        raise UserError(sanitize_line(str(exc), 120) or "Saved storage error") from None


def handle_local(action: str, req: dict) -> None:
    """In-app local AI model manager IPC (`local_runtime.py`). Zero cost until invoked."""
    from . import local_runtime

    try:
        if action in ("local_hardware_info", "local_models_list"):
            hw = local_runtime.detect_hardware()
            models = local_runtime.recommend_models(hw)
            srv = local_runtime.get_server_manager().status()
            emit(
                local_hardware=hw,
                local_models=models,
                local_server=srv,
                status="Local hardware & models refreshed",
            )
            return
        if action == "local_model_delete":
            model_id = str(req.get("model_id") or "").strip()
            if not model_id:
                raise UserError("Choose a local model to delete")
            local_runtime.delete_model(model_id)
            hw = local_runtime.detect_hardware()
            models = local_runtime.recommend_models(hw)
            emit(local_hardware=hw, local_models=models, status=f"Deleted local model {model_id}")
            return
        if action == "local_model_download":
            model_id = str(req.get("model_id") or "").strip()
            if not model_id:
                raise UserError("Choose a local model to download")
            cancel = threading.Event()
            for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
                signal.signal(sig, lambda *_: cancel.set())

            def watch_cancel() -> None:
                try:
                    for line in sys.stdin:
                        if line.strip().lower() in ("cancel", "stop"):
                            cancel.set()
                            return
                except OSError:
                    pass
                cancel.set()

            threading.Thread(target=watch_cancel, daemon=True).start()

            def on_progress(info: dict) -> None:
                emit(local_download={**info, "active": True})

            try:
                local_runtime.download_model(model_id, on_progress=on_progress, cancel_event=cancel)
            except local_runtime.DownloadCancelled:
                hw = local_runtime.detect_hardware()
                models = local_runtime.recommend_models(hw)
                emit(
                    local_download={"model_id": model_id, "pct": 0.0, "active": False, "cancelled": True},
                    local_models=models,
                    status=f"Cancelled download of {model_id}",
                )
                return
            hw = local_runtime.detect_hardware()
            models = local_runtime.recommend_models(hw)
            emit(
                local_download={"model_id": model_id, "pct": 100.0, "active": False},
                local_hardware=hw,
                local_models=models,
                status=f"Downloaded {model_id}",
            )
            return
        if action == "local_engine_install":
            cancel = threading.Event()
            for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
                signal.signal(sig, lambda *_: cancel.set())

            def watch_engine_cancel() -> None:
                try:
                    for line in sys.stdin:
                        if line.strip().lower() in ("cancel", "stop"):
                            cancel.set()
                            return
                except OSError:
                    pass
                cancel.set()

            threading.Thread(target=watch_engine_cancel, daemon=True).start()

            def on_progress(info: dict) -> None:
                emit(local_download={**info, "active": True})

            try:
                bin_path = local_runtime.install_llama_server(on_progress=on_progress, cancel_event=cancel)
            except local_runtime.DownloadCancelled:
                emit(
                    local_download={"model_id": "llama-server", "pct": 0.0, "active": False, "cancelled": True},
                    status="Cancelled llama-server install",
                )
                return
            hw = local_runtime.detect_hardware()
            models = local_runtime.recommend_models(hw)
            emit(
                local_download={"model_id": "llama-server", "pct": 100.0, "active": False},
                local_hardware=hw,
                local_models=models,
                status=f"Installed llama-server ({Path(bin_path).name})",
            )
            return
        if action == "local_server_start":
            model_id = str(req.get("model_id") or "").strip()
            if not model_id:
                raise UserError("Choose a local model to start")
            port = int(req.get("port") or 8088)
            mgr = local_runtime.get_server_manager()
            stop = threading.Event()
            for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
                signal.signal(sig, lambda *_: stop.set())
            if not local_runtime.find_llama_server():
                emit(status="Installing llama-server (~25 MB) into ~/.cache/freedive/llm/bin…")

                def on_engine_progress(info: dict) -> None:
                    emit(local_download={**info, "active": True})

                local_runtime.install_llama_server(on_progress=on_engine_progress, cancel_event=stop)
                hw = local_runtime.detect_hardware()
                emit(
                    local_download={"model_id": "llama-server", "pct": 100.0, "active": False},
                    local_hardware=hw,
                    status=f"Starting {model_id} on 127.0.0.1:{port}…",
                )
            try:
                info = mgr.start(model_id, port=port)
                emit(local_server=info, status=f"Local server running ({model_id} on 127.0.0.1:{port})")
                stdin_fd = sys.stdin.fileno()
                stdin_buf = bytearray()
                while not stop.is_set():
                    try:
                        ready = select.select([stdin_fd], [], [], 0.25)[0]
                    except (InterruptedError, OSError):
                        break
                    if ready:
                        chunk = os.read(stdin_fd, 1024)
                        if not chunk:
                            break
                        for line in drain_stdin_lines(stdin_buf, chunk):
                            if line.lower() in ("stop", "quit"):
                                stop.set()
                                break
                    st = mgr.status()
                    if not st.get("running"):
                        emit(local_server=st, error=f"Local server exited unexpectedly ({model_id})")
                        break
            finally:
                stopped = mgr.stop()
                emit(local_server=stopped, status="Local server stopped")
            return
        if action == "local_ollama_pull":
            model_id = str(req.get("model_id") or req.get("model") or "").strip()
            if not model_id:
                raise UserError("Choose an Ollama vision model to pull")
            base_url = str(req.get("url") or DEFAULT_BASE_URLS["ollama"]).strip()
            cancel = threading.Event()
            for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
                signal.signal(sig, lambda *_: cancel.set())

            def watch_pull_cancel() -> None:
                try:
                    for line in sys.stdin:
                        if line.strip().lower() in ("cancel", "stop"):
                            cancel.set()
                            return
                except OSError:
                    pass
                cancel.set()

            threading.Thread(target=watch_pull_cancel, daemon=True).start()

            def on_pull_progress(info: dict) -> None:
                emit(local_download={**info, "active": True})

            try:
                local_runtime.pull_ollama_model(
                    model_id,
                    base_url=base_url,
                    on_progress=on_pull_progress,
                    cancel_event=cancel,
                )
            except local_runtime.DownloadCancelled:
                emit(
                    local_download={"model_id": model_id, "pct": 0.0, "active": False, "cancelled": True},
                    status=f"Cancelled pulling {model_id}",
                )
                return
            emit(
                local_download={"model_id": model_id, "pct": 100.0, "active": False},
                status=f"Pulled Ollama model {model_id}",
            )
            return
        if action == "local_server_stop":
            stopped = local_runtime.get_server_manager().stop()
            emit(local_server=stopped, status="Local server stopped")
            return
        raise UserError(f"Unknown local runtime action: {sanitize_line(action, 40)}")
    except UserError:
        raise
    except (ValueError, KeyError, OSError, RuntimeError) as exc:
        raise UserError(sanitize_line(str(exc), 160) or "Local model runtime error") from None


def handle_tts(action: str, req: dict) -> None:
    """Kokoro offline neural TTS status, download, and voice preview IPC."""
    from .audio import tts_local

    try:
        if action == "tts_status":
            emit(tts_status=tts_local.status(), status="TTS status refreshed")
            return
        if action == "tts_install":
            cancel = threading.Event()
            for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
                signal.signal(sig, lambda *_: cancel.set())

            def on_progress(info: dict) -> None:
                emit(tts_download={**info, "active": True})

            try:
                tts_local.download_models(on_progress=on_progress, cancel_event=cancel)
            except tts_local.DownloadCancelled:
                emit(
                    tts_download={"file": "", "pct": 0.0, "active": False, "cancelled": True},
                    tts_status=tts_local.status(),
                    status="Cancelled Kokoro download",
                )
                return
            emit(
                tts_download={"file": "ready", "pct": 100.0, "active": False},
                tts_status=tts_local.status(),
                status="Kokoro neural voice installed & ready",
            )
            return
        if action == "tts_test":
            voice = str(req.get("tts_voice") or DEFAULT_TTS_VOICE).strip() or DEFAULT_TTS_VOICE
            try:
                speed = max(0.6, min(1.6, float(req.get("tts_speed", DEFAULT_TTS_SPEED))))
            except (TypeError, ValueError):
                speed = DEFAULT_TTS_SPEED
            if not tts_local.models_present():
                raise UserError("Kokoro voice files not installed yet — click Download Kokoro Voice first")
            os.environ["FREEDIVE_TTS"] = "1"
            os.environ["FREEDIVE_TTS_VOICE"] = voice
            os.environ["FREEDIVE_TTS_SPEED"] = f"{speed:.2f}"
            ok = tts_local.speak_async(
                "Hello! FreeDive neural voice is ready, with natural pauses and punctuation.",
                voice=voice,
                speed=speed,
            )
            if not ok:
                raise UserError("Could not play Kokoro voice — check PipeWire audio output")
            emit(tts_status=tts_local.status(), status=f"Playing Kokoro sample ({voice})")
            return
        raise UserError(f"Unknown TTS action: {sanitize_line(action, 40)}")
    except UserError:
        raise
    except (ValueError, KeyError, OSError, RuntimeError) as exc:
        raise UserError(sanitize_line(str(exc), 160) or "Kokoro TTS error") from None


def build_diagnostics() -> dict:
    """Collect a sanitized system & audio/STT health snapshot (all secrets redacted)."""
    import platform
    from . import clipboard_local, redact
    from .audio import aec_local, hex_local, sherpa_local, tts_local, turn_local

    prefs = load_desktop_prefs()
    cached_engines = {e: sherpa_local.engine_cached(e) for e in sherpa_local.ENGINE_SPECS}
    primary, secondary = sherpa_local.resolve_auto_engines()
    payload = {
        "app": "FreeDive v5.15.10 · noob da",
        "os": f"{platform.system()} {platform.release()} ({platform.machine()})",
        "python": platform.python_version(),
        "ram_gib": round(sherpa_local._system_ram_gib(), 2),
        "stt_engine": prefs.get("stt_engine", DEFAULT_STT_ENGINE),
        "stt_auto_pair": [primary, secondary],
        "stt_cached": cached_engines,
        "stt_cleanup": bool(prefs.get("stt_cleanup", True)),
        "stt_vocab_entries": len(sherpa_local.parse_custom_vocab(str(prefs.get("stt_vocab", "")))),
        "hex": hex_local.status(probe_api=True),
        "smart_turn": turn_local.status(),
        "aec3": aec_local.status(),
        "clipboard": clipboard_local.status(),
        "tts": tts_local.status(),
        "audio_devices": list(devices())[:8],
    }
    text = redact.redact(json.dumps(payload, indent=2))
    return {"summary": payload, "text": text}


def _ensure_embedded_local_running(req: dict) -> None:
    """Auto-start llama-server or local ollama serve when testing/launching local providers."""
    vendor = str(req.get("provider") or "").strip()
    if vendor == "ollama":
        from . import local_runtime

        raw_url = str(req.get("url") or DEFAULT_BASE_URLS["ollama"]).strip()
        local_runtime.ensure_ollama_running(raw_url)
        return
    if vendor != "embedded_local":
        return
    from . import local_runtime

    raw_url = str(req.get("url") or DEFAULT_BASE_URLS["embedded_local"]).strip()
    port = 8088
    try:
        parsed = httpx.URL(raw_url)
        if parsed.port:
            port = int(parsed.port)
    except Exception:
        pass
    try:
        resp = httpx.get(f"http://127.0.0.1:{port}/health", timeout=0.4, trust_env=False)
        if resp.status_code == 200:
            return
    except Exception:
        pass

    requested = str(req.get("model") or "").strip()
    hw = local_runtime.detect_hardware()
    models = local_runtime.recommend_models(hw)
    installed = [m for m in models if m.get("installed")]
    chosen = next((m["id"] for m in installed if m["id"] == requested), None)
    if chosen is None and installed:
        chosen = installed[0]["id"]
    if not chosen:
        raise UserError("No local model installed yet — open Models & keys → Local Models to download one.")

    if not local_runtime.find_llama_server():
        emit(status="Installing llama-server (~25 MB) into ~/.cache/freedive/llm/bin…")
        local_runtime.install_llama_server()

    emit(status=f"Starting local AI model ({chosen} on 127.0.0.1:{port})…")
    mgr = local_runtime.get_server_manager()
    info = mgr.start(chosen, port=port)
    req["model"] = chosen
    req["url"] = info.get("base_url") or f"http://127.0.0.1:{port}/v1"
    emit(local_server=info, status=f"Local server running ({chosen} on 127.0.0.1:{port})")


def main():
    from . import mark_terminal_velocity_healthy
    mark_terminal_velocity_healthy()
    req = json.loads(sys.stdin.readline())
    action = req["action"]
    if action.startswith("saved_"):
        handle_saved(action, req)
        return
    if action.startswith("local_"):
        handle_local(action, req)
        return
    if action.startswith("tts_"):
        handle_tts(action, req)
        return
    if action == "hex_status":
        from .audio import hex_local
        hs = hex_local.status(probe_api=True)
        label = "Hex running" if hs["running"] else ("Hex installed (stopped)" if hs["installed"] else "Hex not installed")
        emit(hex_status=hs, status=label)
        return
    if action == "smart_turn_status":
        from .audio import turn_local
        st = turn_local.status()
        emit(smart_turn_status=st, status="Smart Turn ready" if st["ready"] else "Smart Turn standby")
        return
    if action == "smart_turn_download":
        from .audio import turn_local
        turn_local.download_model(on_progress=lambda p: emit(smart_turn_progress=p))
        st = turn_local.status()
        emit(smart_turn_status=st, status="Smart Turn v3 model ready")
        return
    if action == "aec_status":
        from .audio import aec_local
        ae = aec_local.status()
        emit(aec_status=ae, status="AEC3 active" if ae["active"] else ("AEC3 available" if ae["module_installed"] else "AEC3 not found"))
        return
    if action == "diagnostics":
        emit(diagnostics=build_diagnostics(), status="Diagnostics ready")
        return
    if action == "report_pick_screenshot":
        from . import reporter
        try:
            picked = reporter.pick_screenshot_file()
            emit(report_screenshot=picked, status="Screenshot attached" if picked else "Selection canceled")
        except reporter.ReportError as exc:
            emit(error=str(exc))
        return
    if action == "report_submit":
        from . import reporter
        try:
            include_diag = bool(req.get("report_include_diag", True))
            diag_text = build_diagnostics()["text"] if include_diag else ""
            extra_log = str(req.get("report_logs") or "").strip()
            if include_diag and extra_log:
                diag_text = diag_text + "\n\n=== Recent Session Log ===\n" + extra_log
            res = reporter.submit_report(
                title=str(req.get("report_title") or ""),
                description=str(req.get("report_description") or ""),
                include_diagnostics=include_diag,
                diagnostics_text=diag_text,
                screenshot_path=str(req.get("report_screenshot") or ""),
                provider=str(req.get("provider") or ""),
                model=str(req.get("model") or ""),
            )
            emit(report_result=res, status=res.get("message") or "Report submitted")
        except reporter.ReportError as exc:
            emit(report_result={"sent": False, "message": str(exc)}, error=str(exc))
        return
    if action == "report_refresh_replies":
        from . import reporter
        try:
            res = reporter.refresh_replies()
            emit(report_replies=res, status=res.get("message") or "Replies refreshed")
        except reporter.ReportError as exc:
            emit(error=str(exc))
        return
    if action == "update_check":
        from . import updater
        try:
            info = updater.check_for_updates()
            emit(update_status=info, status=info.get("message") or "Update check complete")
        except updater.UpdaterError as exc:
            st = updater.local_status()
            st["status"] = "error"
            st["message"] = str(exc)
            emit(update_status=st, error=str(exc))
        return
    if action == "update_apply_tv":
        from . import updater
        try:
            info = updater.apply_terminal_velocity_patch(
                on_progress=lambda p: emit(update_progress=p)
            )
            emit(update_status=info, status=info.get("message") or "Terminal Velocity update installed")
        except updater.UpdaterError as exc:
            st = updater.local_status()
            st["status"] = "error"
            st["message"] = str(exc)
            emit(update_status=st, error=str(exc))
        return
    if action == "update_apply_appimage":
        from . import updater
        try:
            info = updater.apply_appimage_update(
                on_progress=lambda p: emit(update_progress=p)
            )
            emit(update_status=info, status=info.get("message") or "AppImage updated")
        except updater.UpdaterError as exc:
            st = updater.local_status()
            st["status"] = "error"
            st["message"] = str(exc)
            emit(update_status=st, error=str(exc))
        return
    if action == "update_rollback_tv":
        from . import updater
        info = updater.clear_terminal_velocity_patch()
        emit(update_status=info, status=info.get("message") or "Terminal Velocity patch removed")
        return
    vendor = str(req.get("provider") or "").strip()
    if vendor in LOCAL and action not in ("init", "remove", "mic"):
        try:
            check_base_url(vendor, req["url"])
        except ValueError as exc:
            raise UserError(str(exc)) from None
        if "?" in req["url"] or "#" in req["url"]:
            raise UserError("Unexpected query string")
    if action == "init":
        from . import local_runtime, mark_terminal_velocity_healthy, reporter, updater
        mark_terminal_velocity_healthy()
        cfg = load_config()
        saved = load_desktop_prefs()
        name, _, model = cfg.provider.partition(":")
        codex_state = codex_auth_status()
        hw_info = local_runtime.detect_hardware()
        from .audio import aec_local, hex_local, tts_local, turn_local
        emit(settings={"provider": name, "model": model, "url": DEFAULT_BASE_URLS.get(name, ""),
                       "hud_position": DEFAULT_HUD_POSITION, "stt_engine": DEFAULT_STT_ENGINE,
                       "include_overlay_in_screenshots": True,
                       "onboarding_done": bool(saved.get("onboarding_done", bool(saved))),
                       "stt_cleanup": True, "stt_vocab": "",
                       "tts_voice": DEFAULT_TTS_VOICE, "tts_speed": DEFAULT_TTS_SPEED,
                       **MODULE_DEFAULTS, **LIVE_DEFAULTS, **saved,
                       "threshold": cfg.vad_threshold},
             local_hardware=hw_info,
             tts_status=tts_local.status(),
             hex_status=hex_local.status(probe_api=bool(shutil.which("hex"))),
             smart_turn_status=turn_local.status(),
             aec_status=aec_local.status(),
             update_status=updater.local_status(),
             my_reports=reporter.list_my_reports(),
             codex_status=codex_state,
             provider_statuses=all_provider_statuses(cfg),
             devices=list(devices()))
    elif action == "provider_statuses":
        emit(provider_statuses=all_provider_statuses(load_config()), status="Statuses refreshed")
    elif action == "provider_status":
        entry = provider_auth_entry(vendor, req.get("url", ""))
        emit(auth_state=entry, status=entry["label"])
    elif action in ("save", "load", "remove"):
        account = account_key(vendor, req["url"])
        key, status = credential(action, account, req["key"])
        entry = provider_auth_entry(vendor, req["url"])
        if action == "load" and not key and entry["state"] in ("env", "keyless"):
            status = entry["label"]
        emit(status=status, key=key if action == "load" else None, auth_state=entry)
    elif action == "catalog":
        if vendor == "openrouter":
            models = asyncio.run(catalog())
        elif vendor == "embedded_local":
            from . import local_runtime

            hw = local_runtime.detect_hardware()
            rec = local_runtime.recommend_models(hw)
            installed_ids = [m["id"] for m in rec if m.get("installed")]
            models = installed_ids if installed_ids else [m["id"] for m in rec]
        elif vendor == "chatgpt":
            models = ["gpt-5.4", "gpt-5.4-mini", "gpt-5.3-codex", "gpt-4.1", "o4-mini"]
        elif vendor == "gemini":
            token = (req.get("key") or "").strip()
            if not token:
                try:
                    token = credential("load", account_key("gemini", ""))[0].strip()
                except UserError:
                    token = ""
            if not token:
                token = (os.environ.get("GEMINI_API_KEY") or os.environ.get("GOOGLE_API_KEY") or "").strip()
            if token:
                data = httpx.get(
                    "https://generativelanguage.googleapis.com/v1beta/models",
                    params={"key": token},
                    timeout=8,
                ).raise_for_status().json()
                items = data.get("models") if isinstance(data, dict) else []
                models = sorted(
                    m["name"].removeprefix("models/")
                    for m in items
                    if isinstance(m, dict)
                    and isinstance(m.get("name"), str)
                    and "generateContent" in (m.get("supportedGenerationMethods") or [])
                )
            else:
                models = ["gemini-3.5-flash-lite", "gemini-2.5-flash", "gemini-2.5-pro", "gemini-2.0-flash"]
        elif vendor == "anthropic":
            token = (req.get("key") or "").strip()
            if not token:
                try:
                    token = credential("load", account_key("anthropic", ""))[0].strip()
                except UserError:
                    token = ""
            if not token:
                token = (os.environ.get("ANTHROPIC_API_KEY") or "").strip()
            if token:
                data = httpx.get(
                    "https://api.anthropic.com/v1/models",
                    headers={"x-api-key": token, "anthropic-version": "2023-06-01"},
                    timeout=8,
                ).raise_for_status().json()
                items = data.get("data") if isinstance(data, dict) else []
                models = sorted(m["id"] for m in items if isinstance(m, dict) and isinstance(m.get("id"), str))
            else:
                models = ["claude-sonnet-4-5", "claude-3-7-sonnet-latest", "claude-3-5-haiku-latest"]
        elif vendor in CLOUD_CATALOG_VENDORS or vendor in ("openai", "deepseek", "vercel"):
            base = DEFAULT_BASE_URLS[vendor].rstrip("/")
            token = (req.get("key") or "").strip()
            if not token:
                try:
                    token = credential("load", account_key(vendor, ""))[0].strip()
                except UserError:
                    token = ""
            headers = {"Authorization": f"Bearer {token}"} if token else {}
            data = httpx.get(base + "/models", headers=headers, timeout=8).raise_for_status().json()
            items = data.get("data") if isinstance(data, dict) else (data if isinstance(data, list) else None)
            if not isinstance(items, list):
                raise UserError("Unexpected model catalog response")
            models = [m["id"] for m in items if isinstance(m, dict) and isinstance(m.get("id"), str) and m["id"]]
            models.sort()
        elif vendor in LOCAL:
            raw_url = (req.get("url") or DEFAULT_BASE_URLS.get(vendor, "")).strip()
            url = httpx.URL(raw_url)
            if not _is_loopback(url.host):
                raise UserError("Use a custom model ID for remote servers")
            if vendor == "ollama":
                from . import local_runtime

                local_runtime.ensure_ollama_running(raw_url)
            token = (req.get("key") or "").strip()
            if not token:
                token = credential("load", account_key(vendor, raw_url))[0]
            headers = {"Authorization": f"Bearer {token}"} if token else {}
            ollama = vendor == "ollama"
            endpoint = str(url).rstrip("/")
            endpoint = endpoint.removesuffix("/v1") + "/api/tags" if ollama else endpoint + "/models"
            data = httpx.get(endpoint, headers=headers, timeout=4, trust_env=False).raise_for_status().json()
            if not isinstance(data, dict):
                raise UserError("Unexpected model catalog response")
            items = data.get("models") if ollama else data.get("data")
            if not isinstance(items, list):
                raise UserError("Unexpected model catalog response")
            field = "name" if ollama else "id"
            models = [m[field] for m in items if isinstance(m, dict) and isinstance(m.get(field), str) and m[field]]
        else:
            raise UserError("Use a custom model ID for this provider")
        emit(models=models, status=f"{len(models)} models available")
    elif action == "openrouter_login":
        storage_status, api_key = run_openrouter_oauth()
        entry = provider_auth_entry("openrouter")
        emit(status=f"Signed in with OpenRouter · {storage_status}", key=api_key, auth_state=entry)
    elif action == "codex_status":
        auth = codex_auth_status()
        entry = provider_auth_entry("chatgpt", codex_state=auth)
        emit(codex_status=auth, auth_state=entry, status=entry["label"])
    elif action == "login":
        run_codex_login()
        auth = codex_auth_status()
        entry = provider_auth_entry("chatgpt", codex_state=auth)
        emit(codex_status=auth, auth_state=entry, status=entry["label"])
    elif action == "test":
        _ensure_embedded_local_running(req)
        env = environment(req)
        os.environ.clear()
        os.environ.update(env)
        asyncio.run(probe())
        emit(status="Model responded")
    elif action == "mic":
        prefs = load_desktop_prefs()
        stt_engine = req.get("stt_engine") or prefs.get("stt_engine") or DEFAULT_STT_ENGINE
        if stt_engine not in STT_ENGINES:
            stt_engine = DEFAULT_STT_ENGINE
        os.environ.update(
            FREEDIVE_STT="parakeet:v2",
            FREEDIVE_STT_ENGINE=stt_engine,
            FREEDIVE_VAD_THRESHOLD=str(req["threshold"]),
            FREEDIVE_DEVICE=req["device"],
            FREEDIVE_NORMALIZE=str(int(req["normalize"])),
            FREEDIVE_PTT_ONLY="0",
            FREEDIVE_GUI="1",
            PYTHONUNBUFFERED="1",
        )
        from .audio import sherpa_local
        sherpa_local._log = lambda line: emit(log=line)
        mic_test()
        emit(log="[level] 0")
    elif action == "settings":
        settings(req)
        emit(status="Settings saved")
    elif action == "import_icon_pack":
        from . import icon_packs

        raw_path = str(req.get("path") or "").strip()
        pick_folder = bool(req.get("folder", False))
        if not raw_path:
            try:
                raw_path = icon_packs.pick_source_path(folder=pick_folder)
            except Exception as exc:
                raise UserError(str(exc)) from exc
            if not raw_path:
                emit(status="Import canceled")
                return
        try:
            meta = icon_packs.import_icon_pack(
                raw_path,
                name=str(req.get("name") or ""),
                nearest=bool(req.get("nearest", False)),
            )
        except Exception as exc:
            raise UserError(str(exc)) from exc
        emit(icon_pack_imported=meta, status=f"Imported icon pack '{meta['name']}'")
    elif action == "delete_icon_pack":
        from . import icon_packs

        pack_id = str(req.get("pack_id") or "").strip()
        try:
            removed = icon_packs.delete_icon_pack(pack_id)
        except Exception as exc:
            raise UserError(str(exc)) from exc
        emit(icon_pack_deleted=removed, status="Removed custom icon pack")
    elif action == "standby":
        session(req, standby=True)
    elif action == "start":
        _ensure_embedded_local_running(req)
        settings(req)
        session(req)


def run_cli():
    try:
        main()
    except UserError as exc:
        emit(error=str(exc))
        sys.exit(1)
    except ProviderError as exc:
        detail = sanitize_line(str(exc), 220)
        emit(log=f"[desktop] ProviderError: {detail}")
        emit(error=detail or "Provider error · check settings and credentials")
        sys.exit(1)
    except Exception as exc:
        # Provider exceptions can include URLs, headers or response bodies.
        detail = sanitize_line(str(exc), 100)
        emit(log=f"[desktop] {type(exc).__name__}: {detail}")
        emit(error=f"{type(exc).__name__} · check settings, credentials and service availability")
        sys.exit(1)


if __name__ == "__main__":
    run_cli()
