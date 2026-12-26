"""Zero-LLM offline unit & temperature converter (stdlib only, < 0.2 ms).

Handles spoken and typed conversions across length, mass, volume, temperature,
speed, data storage, and time without calling any LLM or external dependency.

Examples:
    - ``"convert 5 miles to km"`` -> ``("5 mi to km", "8.0467 km")``
    - ``"100 fahrenheit in celsius"`` -> ``("100 °F to °C", "37.7778 °C")``
    - ``"how many mb in 2.5 gb"`` -> ``("2.5 GB to MB", "2560 MB")``

Disable via ``FREEDIVE_UNITS=0`` (wired to the Settings tab).
"""

from __future__ import annotations

import math
import os
import re

_MAX_INPUT_CHARS = 120
_MAX_ABS_VALUE = 1e15

# (category, canonical_label, factor_to_base_unit)
_LINEAR_UNITS: dict[str, tuple[str, str, float]] = {}

_UNIT_GROUPS: dict[str, list[tuple[str, float, tuple[str, ...]]]] = {
    "length": [
        ("mm", 0.001, ("mm", "millimeter", "millimeters", "millimetre", "millimetres")),
        ("cm", 0.01, ("cm", "centimeter", "centimeters", "centimetre", "centimetres")),
        ("m", 1.0, ("m", "meter", "meters", "metre", "metres")),
        ("km", 1000.0, ("km", "kilometer", "kilometers", "kilometre", "kilometres", "kms")),
        ("in", 0.0254, ("in", "inch", "inches")),
        ("ft", 0.3048, ("ft", "foot", "feet")),
        ("yd", 0.9144, ("yd", "yard", "yards")),
        ("mi", 1609.344, ("mi", "mile", "miles")),
    ],
    "mass": [
        ("mg", 1e-6, ("mg", "milligram", "milligrams")),
        ("g", 0.001, ("g", "gram", "grams")),
        ("kg", 1.0, ("kg", "kgs", "kilogram", "kilograms", "kilo", "kilos")),
        ("oz", 0.028349523125, ("oz", "ounce", "ounces")),
        ("lb", 0.45359237, ("lb", "lbs", "pound", "pounds")),
        ("t", 1000.0, ("tonne", "tonnes", "metric ton", "metric tons")),
    ],
    "volume": [
        ("ml", 0.001, ("ml", "milliliter", "milliliters", "millilitre", "millilitres")),
        ("L", 1.0, ("l", "liter", "liters", "litre", "litres")),
        ("fl oz", 0.0295735295625, ("fl oz", "fluid ounce", "fluid ounces")),
        ("cup", 0.2365882365, ("cup", "cups")),
        ("pt", 0.473176473, ("pt", "pint", "pints")),
        ("qt", 0.946352946, ("qt", "quart", "quarts")),
        ("gal", 3.785411784, ("gal", "gallon", "gallons")),
    ],
    "speed": [
        ("m/s", 1.0, ("m/s", "mps", "meters per second", "metres per second")),
        ("km/h", 1000.0 / 3600.0, ("km/h", "kph", "kmh", "kilometers per hour", "kilometres per hour")),
        ("mph", 1609.344 / 3600.0, ("mph", "miles per hour")),
        ("kn", 1852.0 / 3600.0, ("kn", "kt", "knot", "knots")),
    ],
    "data": [
        ("B", 1.0, ("byte", "bytes")),
        ("KB", 1024.0, ("kb", "kilobyte", "kilobytes")),
        ("MB", 1024.0**2, ("mb", "megabyte", "megabytes")),
        ("GB", 1024.0**3, ("gb", "gigabyte", "gigabytes")),
        ("TB", 1024.0**4, ("tb", "terabyte", "terabytes")),
    ],
    "time": [
        ("ms", 0.001, ("ms", "millisecond", "milliseconds")),
        ("s", 1.0, ("sec", "secs", "second", "seconds")),
        ("min", 60.0, ("min", "mins", "minute", "minutes")),
        ("hr", 3600.0, ("hr", "hrs", "hour", "hours")),
        ("day", 86400.0, ("day", "days")),
        ("week", 604800.0, ("wk", "week", "weeks")),
    ],
}

for _cat, _entries in _UNIT_GROUPS.items():
    for _canon, _factor, _aliases in _entries:
        for _alias in _aliases:
            _LINEAR_UNITS[_alias] = (_cat, _canon, _factor)

_TEMP_UNITS: dict[str, tuple[str, str]] = {
    "c": ("C", "°C"),
    "°c": ("C", "°C"),
    "deg c": ("C", "°C"),
    "degree c": ("C", "°C"),
    "degrees c": ("C", "°C"),
    "celsius": ("C", "°C"),
    "centigrade": ("C", "°C"),
    "degrees celsius": ("C", "°C"),
    "f": ("F", "°F"),
    "°f": ("F", "°F"),
    "deg f": ("F", "°F"),
    "degree f": ("F", "°F"),
    "degrees f": ("F", "°F"),
    "fahrenheit": ("F", "°F"),
    "degrees fahrenheit": ("F", "°F"),
    "k": ("K", "K"),
    "kelvin": ("K", "K"),
}

_PREFIX_RE = re.compile(
    r"^(?:(?:please\s+|(?:hey\s+)?(?:freefall|free\s*dive)[,\s]+)*)"
    r"(?:(?:convert|change|turn|what\s+is|what['’]s)\s+)?",
    re.IGNORECASE,
)

# Pattern A: "<value> <from_unit> to|in|into <to_unit>"
_DIRECT_RE = re.compile(
    r"^(-?\d+(?:,\d{3})*(?:\.\d+)?)\s*([a-zA-Z°/][a-zA-Z°/\s]{0,22}?)\s+(?:to|in|into)\s+([a-zA-Z°/][a-zA-Z°/\s]{0,22}?)\s*\??$",
    re.IGNORECASE,
)

# Pattern B: "how many <to_unit> (are )?in <value> <from_unit>"
_HOW_MANY_RE = re.compile(
    r"^how\s+many\s+([a-zA-Z°/][a-zA-Z°/\s]{0,22}?)\s+(?:are\s+)?in\s+(-?\d+(?:,\d{3})*(?:\.\d+)?)\s*([a-zA-Z°/][a-zA-Z°/\s]{0,22}?)\s*\??$",
    re.IGNORECASE,
)


def is_enabled() -> bool:
    """Return False only if explicitly disabled via FREEDIVE_UNITS=0."""
    val = os.environ.get("FREEDIVE_UNITS", "1").strip().lower()
    return val not in ("0", "false", "no", "off")


def _norm_unit(raw: str) -> str:
    return re.sub(r"\s+", " ", raw.strip().lower()).rstrip(".")


def _format_num(val: float) -> str | None:
    if not math.isfinite(val) or abs(val) > _MAX_ABS_VALUE:
        return None
    if abs(val) < 1e-12:
        return "0"
    rounded = round(val, 4)
    if rounded.is_integer() and abs(rounded) < 1e15:
        return str(int(rounded))
    return f"{rounded:.4f}".rstrip("0").rstrip(".")


def _convert_temperature(value: float, src_code: str, dst_code: str) -> float | None:
    # Convert to Celsius first and guard against below absolute zero.
    if src_code == "C":
        c = value
    elif src_code == "F":
        c = (value - 32.0) * 5.0 / 9.0
    elif src_code == "K":
        c = value - 273.15
    else:
        return None
    if c < -273.15 - 1e-6:
        return None
    if dst_code == "C":
        return c
    if dst_code == "F":
        return c * 9.0 / 5.0 + 32.0
    if dst_code == "K":
        return c + 273.15
    return None


def convert_value(value: float, src_raw: str, dst_raw: str) -> tuple[str, str] | None:
    """Convert ``value`` from ``src_raw`` unit to ``dst_raw`` unit.

    Returns ``(display_query, formatted_result)`` or ``None`` if units are
    unknown or incompatible.
    """
    if not math.isfinite(value) or abs(value) > _MAX_ABS_VALUE:
        return None
    src_key = _norm_unit(src_raw)
    dst_key = _norm_unit(dst_raw)
    val_str = _format_num(value)
    if val_str is None:
        return None

    # Temperature conversion (affine)
    if src_key in _TEMP_UNITS and dst_key in _TEMP_UNITS:
        src_code, src_label = _TEMP_UNITS[src_key]
        dst_code, dst_label = _TEMP_UNITS[dst_key]
        converted = _convert_temperature(value, src_code, dst_code)
        if converted is None:
            return None
        out_str = _format_num(converted)
        if out_str is None:
            return None
        return (f"{val_str} {src_label}", f"{out_str} {dst_label}")

    # Linear physical/digital conversion
    src_info = _LINEAR_UNITS.get(src_key)
    dst_info = _LINEAR_UNITS.get(dst_key)
    if src_info is None or dst_info is None:
        return None
    src_cat, src_label, src_factor = src_info
    dst_cat, dst_label, dst_factor = dst_info
    if src_cat != dst_cat:
        return None
    if value < 0 and src_cat in ("length", "mass", "volume", "data", "time"):
        return None
    converted = (value * src_factor) / dst_factor
    out_str = _format_num(converted)
    if out_str is None:
        return None
    return (f"{val_str} {src_label}", f"{out_str} {dst_label}")


def evaluate_spoken(text: str) -> tuple[str, str] | None:
    """Parse and evaluate a spoken/typed unit conversion command.

    Returns ``(display_input, formatted_output)`` or ``None`` if ``text`` is
    not a supported unit conversion.
    """
    if not is_enabled() or not isinstance(text, str):
        return None
    raw = text.strip()
    if not raw or len(raw) > _MAX_INPUT_CHARS or "\n" in raw:
        return None

    cleaned = _PREFIX_RE.sub("", raw).strip().rstrip(".!")
    m = _HOW_MANY_RE.match(cleaned)
    if m:
        dst_raw, num_raw, src_raw = m.group(1), m.group(2), m.group(3)
    else:
        m = _DIRECT_RE.match(cleaned)
        if not m:
            return None
        num_raw, src_raw, dst_raw = m.group(1), m.group(2), m.group(3)

    try:
        value = float(num_raw.replace(",", ""))
    except ValueError:
        return None

    return convert_value(value, src_raw, dst_raw)
