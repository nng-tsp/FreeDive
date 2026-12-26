"""Sensitive-window privacy auto-shield for cloud vision providers.

Before FreeDive uploads a screenshot to a remote cloud provider, this guard
checks the active window's app ID and title for password managers, credential
prompts, and private/incognito browsing windows. Local offline models
(localhost / 127.0.0.1 / embedded_local / ollama / lmstudio / vllm) are never
blocked because frames stay on the user's machine.

Enabled by default (``FREEDIVE_PRIVACY_SHIELD=1``). Disable via
``FREEDIVE_PRIVACY_SHIELD=0``.
"""

from __future__ import annotations

import os
import re

_LOCAL_PROVIDERS = frozenset(
    {
        "ollama",
        "lmstudio",
        "vllm",
        "embedded_local",
        "local",
        "fake",
    }
)

_SENSITIVE_APP_TOKENS: tuple[str, ...] = (
    "keepass",
    "keepassxc",
    "bitwarden",
    "1password",
    "lastpass",
    "dashlane",
    "enpass",
    "passky",
    "protonpass",
    "proton-pass",
    "seahorse",
    "gnome-keyring",
    "kwallet",
    "pinentry",
    "gcr-prompter",
    "polkit-gnome-authentication",
    "lxqt-policykit",
    "kde-polkit",
    "authy",
    "ente-auth",
    "authenticator",
)

_SENSITIVE_TITLE_RE = re.compile(
    r"\b("
    r"incognito|inprivate|private\s+browsing|private\s+window|"
    r"keepass(?:xc)?|bitwarden|1password|lastpass|proton\s*pass|"
    r"password\s+manager|passwords\s+and\s+keys|keyring|kwallet|"
    r"gpg\s+passphrase|ssh\s+passphrase|unlock\s+vault|"
    r"two-factor|2fa\s+recovery|recovery\s+codes|seed\s+phrase"
    r")\b",
    re.I,
)


def is_enabled() -> bool:
    val = os.environ.get("FREEDIVE_PRIVACY_SHIELD", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def is_local_provider(provider_spec: str) -> bool:
    vendor = (provider_spec or "").split(":", 1)[0].strip().lower()
    return vendor in _LOCAL_PROVIDERS


def check_window(app_id: str | None, title: str | None, provider_spec: str = "") -> str | None:
    """Return a human-readable shield reason if a cloud screenshot must be blocked, else None."""
    if not is_enabled():
        return None
    if provider_spec and is_local_provider(provider_spec):
        return None

    app_norm = (app_id or "").strip().lower()
    title_norm = (title or "").strip()

    for token in _SENSITIVE_APP_TOKENS:
        if token in app_norm:
            return f"Privacy Shield paused cloud capture for sensitive app ({app_id or token})."

    if title_norm and _SENSITIVE_TITLE_RE.search(title_norm):
        return "Privacy Shield paused cloud capture for a private or password window."

    return None
