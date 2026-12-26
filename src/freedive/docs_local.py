"""Local document-to-Markdown conversion powered by MarkItDown (MIT) + stdlib fallback.

Converts local files into clean Markdown text for LLM grounding or search indexing:
- Uses ``markitdown.MarkItDown().convert(path)`` when ``markitdown`` is installed.
- Falls back cleanly using Python stdlib for plain text, Markdown, code, JSON,
  CSV/TSV (rendered as Markdown tables), and HTML (tags/scripts/styles stripped).
- Returns a clear install hint for binary Office/PDF documents when ``markitdown``
  is not installed.

Disable via ``FREEDIVE_DOCS=0`` (enabled by default).
"""

from __future__ import annotations

import csv
from html.parser import HTMLParser
import io
import json
import os
from pathlib import Path
import re
from typing import Any

_BINARY_DOC_EXTS = frozenset(
    {".pdf", ".docx", ".doc", ".xlsx", ".xls", ".pptx", ".ppt", ".odt", ".ods", ".odp", ".epub", ".rtf"}
)
_HTML_EXTS = frozenset({".html", ".htm", ".xhtml"})
_TEXT_EXTS = frozenset(
    {
        ".txt",
        ".md",
        ".markdown",
        ".py",
        ".js",
        ".ts",
        ".tsx",
        ".jsx",
        ".rs",
        ".go",
        ".c",
        ".h",
        ".cpp",
        ".hpp",
        ".java",
        ".sh",
        ".bash",
        ".zsh",
        ".toml",
        ".yaml",
        ".yml",
        ".ini",
        ".cfg",
        ".conf",
        ".log",
        ".rst",
        ".xml",
        ".sql",
        ".css",
    }
)
_BLOCK_TAGS = frozenset(
    {"p", "div", "br", "li", "tr", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article", "header", "footer"}
)
_SKIP_TAGS = frozenset({"script", "style", "noscript"})


def is_enabled() -> bool:
    """Return False only if explicitly disabled via FREEDIVE_DOCS=0."""
    val = os.environ.get("FREEDIVE_DOCS", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


class _HTMLTextExtractor(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self._parts: list[str] = []
        self._skip_depth = 0

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        low = tag.lower()
        if low in _SKIP_TAGS:
            self._skip_depth += 1
        elif self._skip_depth == 0 and low in _BLOCK_TAGS:
            self._parts.append("\n")

    def handle_endtag(self, tag: str) -> None:
        low = tag.lower()
        if low in _SKIP_TAGS and self._skip_depth > 0:
            self._skip_depth -= 1
        elif self._skip_depth == 0 and low in _BLOCK_TAGS:
            self._parts.append("\n")

    def handle_data(self, data: str) -> None:
        if self._skip_depth == 0:
            self._parts.append(data)

    def get_text(self) -> str:
        raw = "".join(self._parts)
        lines = [re.sub(r"[ \t]+", " ", line).strip() for line in raw.splitlines()]
        cleaned = "\n".join(line for line in lines if line)
        return cleaned.strip()


def _html_to_markdown(raw: str) -> str:
    parser = _HTMLTextExtractor()
    parser.feed(raw)
    parser.close()
    return parser.get_text()


def _delimited_to_markdown(raw: str, *, delimiter: str) -> str:
    rows = [row for row in csv.reader(io.StringIO(raw), delimiter=delimiter) if any(cell.strip() for cell in row)]
    if not rows:
        return ""
    width = max(len(r) for r in rows)
    norm_rows = [r + [""] * (width - len(r)) for r in rows]

    def _fmt(row: list[str]) -> str:
        escaped = [cell.replace("|", "\\|").replace("\n", " ").strip() for cell in row]
        return "| " + " | ".join(escaped) + " |"

    header = _fmt(norm_rows[0])
    sep = "| " + " | ".join(["---"] * width) + " |"
    body = [_fmt(r) for r in norm_rows[1:]]
    return "\n".join([header, sep, *body])


def _truncate(text: str, max_chars: int) -> tuple[str, bool]:
    if max_chars > 0 and len(text) > max_chars:
        return (text[:max_chars], True)
    return (text, False)


def convert_to_markdown(path: str | Path, *, max_chars: int = 24000) -> dict[str, Any]:
    """Convert a local file to Markdown using MarkItDown or a stdlib fallback."""
    p = Path(path).expanduser()
    if not is_enabled():
        return {
            "ok": False,
            "path": str(p),
            "error": "Local document conversion is disabled (FREEDIVE_DOCS=0).",
        }
    if not p.is_file():
        return {
            "ok": False,
            "path": str(p),
            "error": f"File not found: {p}",
        }

    # 1) Try MarkItDown if installed
    try:
        from markitdown import MarkItDown  # type: ignore[import-not-found]

        result = MarkItDown().convert(str(p))
        raw_md = getattr(result, "text_content", None)
        if raw_md is None:
            raw_md = getattr(result, "markdown", None)
        if raw_md is None:
            raw_md = str(result)
        md, truncated = _truncate(raw_md, max_chars)
        return {
            "ok": True,
            "path": str(p),
            "engine": "markitdown",
            "markdown": md,
            "truncated": truncated,
        }
    except ImportError:
        pass
    except Exception as exc:  # noqa: BLE001
        return {
            "ok": False,
            "path": str(p),
            "engine": "markitdown",
            "error": f"markitdown conversion failed: {exc}",
        }

    # 2) Stdlib fallback
    ext = p.suffix.lower()
    if ext in _BINARY_DOC_EXTS:
        return {
            "ok": False,
            "path": str(p),
            "engine": "stdlib",
            "error": (
                f"Cannot convert '{ext}' file without markitdown installed. "
                "Install it with: pip install markitdown"
            ),
        }

    try:
        sample = p.read_bytes()[:4096]
    except OSError as exc:
        return {"ok": False, "path": str(p), "engine": "stdlib", "error": f"Failed to read file: {exc}"}

    if ext not in _TEXT_EXTS and ext not in _HTML_EXTS and ext not in {".csv", ".tsv", ".json"}:
        if b"\x00" in sample:
            return {
                "ok": False,
                "path": str(p),
                "engine": "stdlib",
                "error": (
                    f"Binary file '{p.name}' requires markitdown for conversion. "
                    "Install it with: pip install markitdown"
                ),
            }

    try:
        raw_text = p.read_text(encoding="utf-8", errors="replace")
    except OSError as exc:
        return {"ok": False, "path": str(p), "engine": "stdlib", "error": f"Failed to read file: {exc}"}

    if ext in _HTML_EXTS:
        converted = _html_to_markdown(raw_text)
    elif ext == ".csv":
        converted = _delimited_to_markdown(raw_text, delimiter=",")
    elif ext == ".tsv":
        converted = _delimited_to_markdown(raw_text, delimiter="\t")
    elif ext == ".json":
        try:
            parsed = json.loads(raw_text)
            converted = "```json\n" + json.dumps(parsed, indent=2, ensure_ascii=False) + "\n```"
        except json.JSONDecodeError:
            converted = raw_text
    else:
        converted = raw_text

    md, truncated = _truncate(converted, max_chars)
    return {
        "ok": True,
        "path": str(p),
        "engine": "stdlib",
        "markdown": md,
        "truncated": truncated,
    }
