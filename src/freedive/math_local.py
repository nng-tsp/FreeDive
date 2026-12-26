"""Zero-LLM offline math evaluator powered by ``simpleeval`` (MIT).

Handles spoken and typed calculations (e.g. ``"what is 125 * 8"``,
``"calculate 15% of 240"``, ``"2^10 + 15"``, ``"square root of 144"``)
in < 1 ms without calling any LLM or using Python's unsafe ``eval()``.

Disable via ``FREEDIVE_MATH=0`` (wired for the upcoming Settings module toggles).
"""

from __future__ import annotations

import ast
import math
import operator
import os
import re
from typing import Any

_MAX_EXPR_CHARS = 120
_MAX_ABS_RESULT = 1e100
_MAX_POWER = 10_000

_TRIGGER_PREFIX_RE = re.compile(
    r"^(?:(?:please\s+|(?:hey\s+)?(?:freefall|free\s*dive)[,\s]+)*)"
    r"(?:calculate|compute|evaluate|solve|math|what\s+is|what['’]s|how\s+much\s+is)\s+(.+?)\s*\??$",
    re.IGNORECASE,
)

# Bare expression must contain at least one math operator or percent-of form.
_BARE_EXPR_RE = re.compile(
    r"^(?:[\d.,\s()+*/%^×÷-]+|\d+(?:\.\d+)?\s*(?:%|percent)\s+of\s+\d+(?:\.\d+)?)$",
    re.IGNORECASE,
)

_HAS_OPERATOR_RE = re.compile(r"[+*/%^×÷]|(?<=\d)\s*-\s*(?=\d)|percent\s+of|%\s+of", re.IGNORECASE)

_SAFE_CHARS_RE = re.compile(r"^[0-9a-zA-Z_+\-*/%().,\s]+$")

_SAFE_OPERATORS = {
    ast.Add: operator.add,
    ast.Sub: operator.sub,
    ast.Mult: operator.mul,
    ast.Div: operator.truediv,
    ast.FloorDiv: operator.floordiv,
    ast.Mod: operator.mod,
    ast.Pow: lambda a, b: _safe_power(a, b),
    ast.UAdd: operator.pos,
    ast.USub: operator.neg,
}

_SAFE_FUNCTIONS: dict[str, Any] = {
    "abs": abs,
    "round": round,
    "sqrt": math.sqrt,
    "sin": math.sin,
    "cos": math.cos,
    "tan": math.tan,
    "log": math.log,
    "log10": math.log10,
    "floor": math.floor,
    "ceil": math.ceil,
    "min": min,
    "max": max,
}

_SAFE_NAMES: dict[str, Any] = {
    "pi": math.pi,
    "e": math.e,
}


def is_enabled() -> bool:
    """Return False only if explicitly disabled via FREEDIVE_MATH=0."""
    val = os.environ.get("FREEDIVE_MATH", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def _safe_power(base: float | int, exp: float | int) -> float | int:
    if isinstance(exp, bool) or isinstance(base, bool):
        raise ValueError("booleans not allowed")
    if abs(exp) > _MAX_POWER:
        raise ValueError("exponent too large")
    if abs(base) > 1 and abs(exp) * math.log10(abs(base)) > 100.0:
        raise ValueError("power overflow")
    res = base**exp
    if isinstance(res, complex):
        raise ValueError("complex result")
    return res


def _normalize_expression(raw: str) -> str | None:
    expr = raw.strip().rstrip("?.!").strip()
    expr = re.sub(r"^(?:the\s+)+", "", expr, flags=re.IGNORECASE)
    if not expr or len(expr) > _MAX_EXPR_CHARS:
        return None
    # Reject anything with quotes, brackets, braces, semicolons, or dunders.
    if any(ch in expr for ch in "\"'[]{};:\\=@#$`~<>|&"):
        return None
    if "__" in expr:
        return None

    # Remove thousands commas inside numbers like "1,000" -> "1000"
    expr = re.sub(r"(?<=\d),(?=\d{3}\b)", "", expr)

    # Spoken percent-of: "15% of 240" or "15 percent of 240"
    expr = re.sub(
        r"(\d+(?:\.\d+)?)\s*(?:%|percent)\s+of\s+(\d+(?:\.\d+)?)",
        r"((\1) / 100.0 * (\2))",
        expr,
        flags=re.IGNORECASE,
    )
    # Spoken roots & powers
    expr = re.sub(r"\b(?:square\s+root|sqrt)\s+(?:of\s+)?(\d+(?:\.\d+)?)", r"sqrt(\1)", expr, flags=re.IGNORECASE)
    expr = re.sub(r"\bsquared\b", "** 2", expr, flags=re.IGNORECASE)
    expr = re.sub(r"\bcubed\b", "** 3", expr, flags=re.IGNORECASE)
    expr = re.sub(r"\b(?:to\s+the\s+power\s+of|power\s+of|power)\b", "**", expr, flags=re.IGNORECASE)

    # Spoken operators
    expr = expr.replace("×", "*").replace("÷", "/").replace("^", "**")
    expr = re.sub(r"\b(?:multiplied\s+by|times)\b", "*", expr, flags=re.IGNORECASE)
    expr = re.sub(r"(?<=\d)\s*x\s*(?=\d)", " * ", expr, flags=re.IGNORECASE)
    expr = re.sub(r"\b(?:divided\s+by|over)\b", "/", expr, flags=re.IGNORECASE)
    expr = re.sub(r"\bplus\b", "+", expr, flags=re.IGNORECASE)
    expr = re.sub(r"\bminus\b", "-", expr, flags=re.IGNORECASE)
    expr = re.sub(r"\b(?:modulo|mod)\b", "%", expr, flags=re.IGNORECASE)

    expr = re.sub(r"\s+", " ", expr).strip()
    if not expr or len(expr) > _MAX_EXPR_CHARS or not _SAFE_CHARS_RE.match(expr):
        return None
    # Must contain at least one digit or known math constant.
    if not re.search(r"\d|\b(?:pi|e)\b", expr):
        return None
    return expr


def _format_number(val: int | float) -> str | None:
    if isinstance(val, bool) or not isinstance(val, (int, float)):
        return None
    if not math.isfinite(val) or abs(val) > _MAX_ABS_RESULT:
        return None
    if isinstance(val, int):
        return str(val)
    if val.is_integer() and abs(val) < 1e15:
        return str(int(val))
    rounded = round(val, 6)
    if rounded.is_integer() and abs(rounded) < 1e15:
        return str(int(rounded))
    return f"{rounded:.6f}".rstrip("0").rstrip(".")


def evaluate_expression(expr: str) -> str | None:
    """Safely evaluate a normalized math expression using ``simpleeval``."""
    try:
        from simpleeval import SimpleEval
    except ImportError:
        return None

    evaluator = SimpleEval(
        operators=_SAFE_OPERATORS,
        functions=_SAFE_FUNCTIONS,
        names=_SAFE_NAMES,
    )
    try:
        result = evaluator.eval(expr)
    except Exception:  # noqa: BLE001
        return None
    return _format_number(result)


def evaluate_spoken(text: str) -> tuple[str, str] | None:
    """Parse and evaluate a spoken/typed math query.

    Returns ``(display_expr, formatted_result)`` or ``None`` if ``text`` is not
    a local math calculation.
    """
    if not is_enabled() or not isinstance(text, str):
        return None
    raw = text.strip()
    if not raw or len(raw) > _MAX_EXPR_CHARS + 32 or "\n" in raw:
        return None

    candidate: str | None = None
    m = _TRIGGER_PREFIX_RE.match(raw)
    if m:
        candidate = m.group(1).strip()
    elif _BARE_EXPR_RE.match(raw) and _HAS_OPERATOR_RE.search(raw):
        candidate = raw

    if not candidate:
        return None
    normalized = _normalize_expression(candidate)
    if not normalized:
        return None
    formatted = evaluate_expression(normalized)
    if formatted is None:
        return None
    display = re.sub(r"\s+", " ", candidate.rstrip("?.!")).strip()
    return (display, formatted)
