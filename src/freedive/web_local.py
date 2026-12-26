"""Clean URL / article reader with strict SSRF protection.

Fetches a public HTTP(S) URL, blocks loopback/private/link-local IP targets
(including DNS resolution and redirect hops), strips navigation/ads into clean
compact text (via ``trafilatura`` if installed, else stdlib HTML parser), and
caps payload size and latency.

Enabled by default (``FREEDIVE_WEB_READER=1``). Disable via
``FREEDIVE_WEB_READER=0``.
"""

from __future__ import annotations

import ipaddress
import os
import re
import socket
from html.parser import HTMLParser
from urllib.parse import urlparse

import httpx

MAX_DOWNLOAD_BYTES = 2 * 1024 * 1024  # 2 MiB
MAX_TEXT_CHARS = 8000
FETCH_TIMEOUT_S = 8.0


def is_enabled() -> bool:
    val = os.environ.get("FREEDIVE_WEB_READER", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def _is_forbidden_ip(ip_str: str) -> bool:
    try:
        addr = ipaddress.ip_address(ip_str)
    except ValueError:
        return True
    return (
        addr.is_private
        or addr.is_loopback
        or addr.is_link_local
        or addr.is_multicast
        or addr.is_reserved
        or addr.is_unspecified
    )


def validate_public_url(url: str) -> str:
    """Validate that `url` is a public HTTP(S) URL and does not resolve to private/loopback IPs."""
    raw = (url or "").strip()
    parsed = urlparse(raw)
    if parsed.scheme not in ("http", "https"):
        raise ValueError("Only http:// and https:// URLs are allowed.")
    host = (parsed.hostname or "").strip().lower()
    if not host or host in ("localhost", "localhost.localdomain") or host.endswith(".local"):
        raise ValueError("Local or private hostnames are blocked for safety.")

    # Direct IP literal check
    try:
        ipaddress.ip_address(host)
        if _is_forbidden_ip(host):
            raise ValueError("Private or loopback IP addresses are blocked.")
        return raw
    except ValueError as exc:
        if "blocked" in str(exc):
            raise

    # DNS resolution check (guards against domains pointing to 127.0.0.1 / 169.254.169.254)
    try:
        infos = socket.getaddrinfo(host, parsed.port or (443 if parsed.scheme == "https" else 80), type=socket.SOCK_STREAM)
    except socket.gaierror as exc:
        raise ValueError(f"Could not resolve host: {host}") from exc

    for _family, _type, _proto, _canon, sockaddr in infos:
        ip = sockaddr[0]
        if _is_forbidden_ip(ip):
            raise ValueError(f"Host {host} resolves to a non-public IP address.")
    return raw


class _CleanHtmlExtractor(HTMLParser):
    _SKIP_TAGS = frozenset({"script", "style", "noscript", "svg", "nav", "footer", "header", "aside"})

    def __init__(self) -> None:
        super().__init__()
        self._skip_depth = 0
        self._chunks: list[str] = []

    def handle_starttag(self, tag: str, attrs) -> None:
        if tag.lower() in self._SKIP_TAGS:
            self._skip_depth += 1
        elif self._skip_depth == 0 and tag.lower() in ("p", "br", "li", "h1", "h2", "h3", "h4", "div", "tr"):
            self._chunks.append("\n")

    def handle_endtag(self, tag: str) -> None:
        if tag.lower() in self._SKIP_TAGS and self._skip_depth > 0:
            self._skip_depth -= 1

    def handle_data(self, data: str) -> None:
        if self._skip_depth == 0:
            text = data.strip()
            if text:
                self._chunks.append(text + " ")

    def text(self) -> str:
        joined = "".join(self._chunks)
        joined = re.sub(r"[ \t]+", " ", joined)
        joined = re.sub(r"\n{3,}", "\n\n", joined)
        return joined.strip()


def extract_readable_text(html: str, *, max_chars: int = MAX_TEXT_CHARS) -> str:
    """Convert raw HTML into clean readable text (uses trafilatura if installed, else stdlib)."""
    try:
        import trafilatura  # type: ignore[import-not-found]

        extracted = trafilatura.extract(html, include_links=False, include_comments=False)
        if extracted and extracted.strip():
            return extracted.strip()[:max_chars]
    except Exception:
        pass

    parser = _CleanHtmlExtractor()
    parser.feed(html)
    return parser.text()[:max_chars]


def fetch_clean_url(url: str, *, max_chars: int = MAX_TEXT_CHARS) -> str:
    """Fetch a public URL safely and return clean readable text."""
    if not is_enabled():
        raise RuntimeError("Clean Web Reader is disabled in Settings.")
    safe_url = validate_public_url(url)

    def _on_redirect(response: httpx.Response) -> None:
        if response.is_redirect and "location" in response.headers:
            target = str(response.url.join(response.headers["location"]))
            validate_public_url(target)

    headers = {"User-Agent": "FreeDive/5.5 (+https://github.com)"}
    with httpx.Client(
        timeout=FETCH_TIMEOUT_S,
        follow_redirects=True,
        max_redirects=4,
        event_hooks={"response": [_on_redirect]},
        headers=headers,
    ) as client:
        with client.stream("GET", safe_url) as resp:
            resp.raise_for_status()
            buf = bytearray()
            for chunk in resp.iter_bytes():
                buf.extend(chunk)
                if len(buf) > MAX_DOWNLOAD_BYTES:
                    break
            raw_html = bytes(buf).decode(resp.encoding or "utf-8", errors="replace")

    return extract_readable_text(raw_html, max_chars=max_chars)
