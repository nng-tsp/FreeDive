"""User-uploaded custom icon pack importer and manager."""

from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import tempfile
import zipfile
from pathlib import Path
from typing import Any

import numpy as np
from PIL import Image

ICON_NAMES: tuple[str, ...] = (
    "home",
    "models",
    "voice",
    "saved",
    "play",
    "stop",
    "ptt",
    "mic",
    "live",
    "key",
    "folder",
    "doc",
    "link",
    "settings",
)

# 20-tile (4 rows x 5 cols) mapping to the 14 FreeDive icon slots.
_TILE_MAP: tuple[tuple[int, int], ...] = (
    (0, 0),
    (1, 3),
    (1, 4),
    (2, 0),
    (0, 3),
    (3, 4),
    (0, 1),
    (1, 2),
    (1, 1),
    (2, 2),
    (2, 1),
    (3, 3),
    (2, 4),
    (3, 1),
)

_IMAGE_EXTS = {".png", ".jpg", ".jpeg", ".webp", ".bmp"}
_MAX_ZIP_FILES = 100
_MAX_ZIP_UNCOMPRESSED_BYTES = 50 * 1024 * 1024  # 50 MiB
_MAX_IMAGE_PIXELS = 25_000_000  # 25 MP cap against decompression bombs

_ALIASES: dict[str, tuple[str, ...]] = {
    "home": ("home", "dashboard", "house", "main", "emblem"),
    "models": ("models", "model", "brain", "cpu", "chip", "ai"),
    "voice": ("voice", "headset", "headphones", "audio", "stt"),
    "saved": ("saved", "bookmark", "star", "favorites", "vault"),
    "play": ("play", "start", "launch", "run", "drive"),
    "stop": ("stop", "quit", "end", "halt", "power"),
    "ptt": ("ptt", "push", "button", "hand", "click"),
    "mic": ("mic", "microphone", "record"),
    "live": ("live", "screen", "screencast", "monitor", "display", "stream"),
    "key": ("key", "keys", "api", "secret", "lock", "password"),
    "folder": ("folder", "dir", "directory", "cache", "archive"),
    "doc": ("doc", "document", "note", "notes", "text", "file", "log"),
    "link": ("link", "clip", "paperclip", "attach", "attachment", "chain"),
    "settings": ("settings", "setting", "gear", "gears", "cog", "config", "prefs"),
}


def packs_root() -> Path:
    xdg = os.environ.get("XDG_CONFIG_HOME", "").strip()
    base = Path(xdg) if xdg and Path(xdg).is_absolute() else Path.home() / ".config"
    return base / "freedive" / "icon_packs"


def _slugify(text: str) -> str:
    slug = re.sub(r"[^a-z0-9]+", "_", text.strip().lower()).strip("_")
    return slug[:40] or "custom_pack"


def _atomic_write_bytes(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    with open(tmp, "wb") as fh:
        fh.write(data)
        fh.flush()
        os.fsync(fh.fileno())
    os.replace(tmp, path)


def _find_runs(mask_1d: np.ndarray, min_len: int) -> list[tuple[int, int]]:
    runs: list[tuple[int, int]] = []
    in_run = False
    start = 0
    for i, val in enumerate(mask_1d):
        if val and not in_run:
            start = i
            in_run = True
        elif not val and in_run:
            if i - start >= min_len:
                runs.append((start, i))
            in_run = False
    if in_run and len(mask_1d) - start >= min_len:
        runs.append((start, len(mask_1d)))
    return runs


def _remove_uniform_bg(im: Image.Image) -> Image.Image:
    rgba = im.convert("RGBA")
    arr = np.asarray(rgba)
    # If image already has meaningful transparency, preserve it.
    if (arr[:, :, 3] < 240).mean() > 0.08:
        return rgba

    rgb = arr[:, :, :3]
    corners = np.concatenate(
        [
            rgb[:8, :8].reshape(-1, 3),
            rgb[:8, -8:].reshape(-1, 3),
            rgb[-8:, :8].reshape(-1, 3),
            rgb[-8:, -8:].reshape(-1, 3),
        ],
        axis=0,
    )
    bg = np.median(corners, axis=0)
    bg_luma = float(bg.mean())

    diff = np.linalg.norm(rgb.astype(np.float32) - bg.astype(np.float32), axis=2)
    if bg_luma > 200.0:
        # Light / white background
        low, high = 16.0, 52.0
    elif bg_luma < 60.0:
        # Dark background
        low, high = 14.0, 48.0
    else:
        # Colored uniform background
        low, high = 18.0, 54.0

    alpha = np.clip((diff - low) / (high - low), 0.0, 1.0)
    out_rgb = rgb.astype(np.float32).copy()
    mask = alpha > 0.02
    a_safe = np.maximum(alpha[mask, None], 0.15)
    out_rgb[mask] = np.clip((out_rgb[mask] - bg[None, :] * (1.0 - a_safe)) / a_safe, 0, 255)
    out = np.dstack([out_rgb.astype(np.uint8), (alpha * 255.0).round().astype(np.uint8)])
    return Image.fromarray(out, "RGBA")


def _tight_crop(im: Image.Image, alpha_thresh: int = 24) -> Image.Image:
    arr = np.asarray(im.convert("RGBA"))
    ys, xs = np.where(arr[:, :, 3] >= alpha_thresh)
    if len(xs) == 0:
        return im.convert("RGBA")
    return im.crop((int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1))


def _fit_64(rgba: Image.Image, nearest: bool = False) -> Image.Image:
    cropped = _tight_crop(rgba, alpha_thresh=20)
    w, h = cropped.size
    side = max(w, h, 1)
    canvas = Image.new("RGBA", (side, side), (0, 0, 0, 0))
    canvas.paste(cropped, ((side - w) // 2, (side - h) // 2), cropped)
    resample = Image.Resampling.NEAREST if nearest else Image.Resampling.LANCZOS
    scaled = canvas.resize((60, 60), resample)
    out = Image.new("RGBA", (64, 64), (0, 0, 0, 0))
    out.paste(scaled, (2, 2), scaled)
    return out


def _open_safe_image(path: Path) -> Image.Image:
    im = Image.open(path)
    if im.width * im.height > _MAX_IMAGE_PIXELS:
        im.close()
        raise ValueError(f"Image '{path.name}' exceeds the 25 MP safety limit.")
    return im


def _slice_sprite_sheet(path: Path, nearest: bool = False) -> list[Image.Image]:
    im = _open_safe_image(path)
    w, h = im.size
    aspect = w / max(h, 1)

    # Case 1: Wide 7x2 sheet (e.g. 14 icons in 2 rows of 7)
    if aspect >= 1.8:
        rgba = _remove_uniform_bg(im)
        arr = np.asarray(rgba)
        fg = arr[:, :, 3] >= 24
        row_runs = _find_runs(fg.sum(axis=1) > max(8, w // 40), min_len=max(16, h // 6))
        if len(row_runs) == 2:
            icons: list[Image.Image] = []
            for y0, y1 in row_runs:
                col_runs = _find_runs(fg[y0:y1, :].sum(axis=0) > 2, min_len=max(12, w // 24))
                if len(col_runs) == 7:
                    for x0, x1 in col_runs:
                        icons.append(_fit_64(rgba.crop((x0, y0, x1, y1)), nearest=nearest))
                else:
                    cw = w / 7.0
                    for c in range(7):
                        icons.append(
                            _fit_64(rgba.crop((int(c * cw), y0, int((c + 1) * cw), y1)), nearest=nearest)
                        )
            if len(icons) == 14:
                return icons
        # Fallback uniform 7x2 grid
        cw, ch = w / 7.0, h / 2.0
        return [
            _fit_64(
                rgba.crop((int(c * cw), int(r * ch), int((c + 1) * cw), int((r + 1) * ch))),
                nearest=nearest,
            )
            for r in range(2)
            for c in range(7)
        ]

    # Case 2: Square-ish sheet — detect 4x5 tiles (20 icons) or 4x4 (14 icons)
    rgb = np.asarray(im.convert("RGB"))
    bg = np.median(rgb[:10, :10].reshape(-1, 3), axis=0)
    diff = np.linalg.norm(rgb.astype(np.float32) - bg.astype(np.float32), axis=2)
    fg = diff > 28.0

    # Check for 4 rows x 5 cols tiled sheet below an optional header
    start_y = int(h * 0.18)
    tile_rows = _find_runs(fg[start_y:, :].sum(axis=1) > max(60, w // 10), min_len=max(60, h // 12))
    if len(tile_rows) == 4:
        tile_rows = [(s + start_y, e + start_y) for s, e in tile_rows]
        col_band = np.zeros(w, dtype=np.int32)
        for y0, y1 in tile_rows:
            col_band += fg[y0:y1, :].sum(axis=0)
        tile_cols = _find_runs(col_band > max(60, h // 12), min_len=max(60, w // 12))
        if len(tile_cols) == 5:
            out_tiles: list[Image.Image] = []
            for r, c in _TILE_MAP:
                y0, y1 = tile_rows[r]
                x0, x1 = tile_cols[c]
                crop = im.convert("RGBA").crop((x0, y0, x1, y1))
                # Flood-fill dark outer corners transparent
                c_arr = np.array(crop)
                ch, cw, _ = c_arr.shape
                dark = np.linalg.norm(c_arr[:, :, :3].astype(np.float32) - bg, axis=2) < 18.0
                visited = np.zeros((ch, cw), dtype=bool)
                stack = [
                    (sy, sx)
                    for sy, sx in ((0, 0), (0, cw - 1), (ch - 1, 0), (ch - 1, cw - 1))
                    if dark[sy, sx]
                ]
                for sy, sx in stack:
                    visited[sy, sx] = True
                while stack:
                    cy, cx = stack.pop()
                    for ny, nx in ((cy - 1, cx), (cy + 1, cx), (cy, cx - 1), (cy, cx + 1)):
                        if 0 <= ny < ch and 0 <= nx < cw and not visited[ny, nx] and dark[ny, nx]:
                            visited[ny, nx] = True
                            stack.append((ny, nx))
                c_arr[:, :, 3] = np.where(visited, 0, 255).astype(np.uint8)
                out_tiles.append(_fit_64(Image.fromarray(c_arr, "RGBA"), nearest=nearest))
            return out_tiles

    # Case 3: 4x4 grid (14 icons, with or without text labels below each icon)
    rgba = _remove_uniform_bg(im)
    row_runs = _find_runs(fg.sum(axis=1) > max(40, w // 14), min_len=max(60, h // 10))
    col_band = np.zeros(w, dtype=np.int32)
    for y0, y1 in row_runs:
        col_band += fg[y0:y1, :].sum(axis=0)
    col_runs = _find_runs(col_band > max(40, h // 14), min_len=max(60, w // 10))
    if len(row_runs) == 4 and len(col_runs) == 4:
        icons = []
        for idx in range(14):
            r, c = divmod(idx, 4)
            y0, y1 = max(0, row_runs[r][0] - 2), min(h, row_runs[r][1] + 2)
            x0, x1 = max(0, col_runs[c][0] - 2), min(w, col_runs[c][1] + 2)
            icons.append(_fit_64(rgba.crop((x0, y0, x1, y1)), nearest=nearest))
        return icons

    # Uniform 4x4 fallback
    cw, ch = w / 4.0, h / 4.0
    icons = []
    for idx in range(14):
        r, c = divmod(idx, 4)
        icons.append(
            _fit_64(
                rgba.crop((int(c * cw), int(r * ch), int((c + 1) * cw), int((r + 1) * ch))),
                nearest=nearest,
            )
        )
    return icons


def _match_folder_images(files: list[Path], nearest: bool = False) -> list[Image.Image]:
    if not files:
        raise ValueError("No PNG, JPG, or WebP images found in the selected source.")

    if len(files) == 1:
        return _slice_sprite_sheet(files[0], nearest=nearest)

    by_slot: dict[str, Path] = {}
    used: set[Path] = set()
    # First pass: exact/alias stem match
    for slot in ICON_NAMES:
        aliases = _ALIASES[slot]
        for f in files:
            if f in used:
                continue
            stem = re.sub(r"[^a-z0-9]+", "_", f.stem.lower()).strip("_")
            tokens = set(stem.split("_"))
            if stem == slot or any(a in tokens for a in aliases):
                by_slot[slot] = f
                used.add(f)
                break

    # Second pass: fill remaining slots with remaining sorted files
    remaining = [f for f in files if f not in used]
    rem_iter = iter(remaining)
    fallback_path = files[0]

    icons: list[Image.Image] = []
    for slot in ICON_NAMES:
        chosen = by_slot.get(slot)
        if chosen is None:
            chosen = next(rem_iter, fallback_path)
        rgba = _remove_uniform_bg(_open_safe_image(chosen))
        icons.append(_fit_64(rgba, nearest=nearest))
    return icons


def _collect_images_from_dir(directory: Path) -> list[Path]:
    found = [
        p
        for p in sorted(directory.rglob("*"))
        if p.is_file() and p.suffix.lower() in _IMAGE_EXTS and not p.name.startswith(".")
    ]
    return found


def pick_source_path(folder: bool = False) -> str:
    """Open a native Linux file or folder picker and return the selected path (or empty string if canceled)."""
    if shutil.which("zenity"):
        cmd = ["zenity", "--file-selection", "--title=Select FreeDive Icon Pack"]
        if folder:
            cmd.append("--directory")
        else:
            cmd.extend(["--file-filter=Icon packs (*.png *.jpg *.jpeg *.webp *.zip) | *.png *.jpg *.jpeg *.webp *.zip"])
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=180, check=False)
        return proc.stdout.strip() if proc.returncode == 0 else ""

    if shutil.which("kdialog"):
        cmd = (
            ["kdialog", "--getexistingdirectory", str(Path.home())]
            if folder
            else [
                "kdialog",
                "--getopenfilename",
                str(Path.home()),
                "*.png *.jpg *.jpeg *.webp *.zip | Icon packs",
            ]
        )
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=180, check=False)
        return proc.stdout.strip() if proc.returncode == 0 else ""

    raise RuntimeError("No native file picker (zenity or kdialog) found. Paste a file or folder path instead.")


def import_icon_pack(source_path: str, name: str = "", nearest: bool = False) -> dict[str, Any]:
    src = Path(source_path).expanduser().resolve()
    if not src.exists():
        raise ValueError(f"Path not found: {source_path}")

    display_name = name.strip() or src.stem.replace("_", " ").replace("-", " ").strip().title() or "Custom Pack"
    slug = _slugify(display_name)
    root = packs_root()
    root.mkdir(parents=True, exist_ok=True)
    # Deduplicate slug if another pack with the same slug exists
    candidate = slug
    idx = 2
    while (root / candidate).exists():
        candidate = f"{slug}_{idx}"
        idx += 1
    slug = candidate

    if src.is_dir():
        files = _collect_images_from_dir(src)
        icons = _match_folder_images(files, nearest=nearest)
        subtitle = f"Custom folder pack ({len(files)} source image{'s' if len(files) != 1 else ''})."
    elif src.suffix.lower() == ".zip":
        with tempfile.TemporaryDirectory(prefix="freedive_pack_") as td:
            td_path = Path(td)
            extracted_count = 0
            extracted_bytes = 0
            with zipfile.ZipFile(src, "r") as zf:
                for member in zf.infolist():
                    if member.is_dir():
                        continue
                    rel = Path(member.filename)
                    if rel.is_absolute() or ".." in rel.parts:
                        continue
                    if rel.suffix.lower() not in _IMAGE_EXTS:
                        continue
                    extracted_count += 1
                    if extracted_count > _MAX_ZIP_FILES:
                        raise ValueError("ZIP archive contains too many image files (max 100).")
                    if member.file_size > _MAX_ZIP_UNCOMPRESSED_BYTES:
                        raise ValueError("ZIP archive image exceeds 50 MB safety limit.")
                    target = td_path / rel.name
                    with zf.open(member) as src_f, open(target, "wb") as dst_f:
                        while True:
                            chunk = src_f.read(65536)
                            if not chunk:
                                break
                            extracted_bytes += len(chunk)
                            if extracted_bytes > _MAX_ZIP_UNCOMPRESSED_BYTES:
                                raise ValueError("ZIP archive exceeds 50 MB uncompressed safety limit.")
                            dst_f.write(chunk)
            files = _collect_images_from_dir(td_path)
            icons = _match_folder_images(files, nearest=nearest)
        subtitle = f"Custom ZIP pack ({len(files)} source image{'s' if len(files) != 1 else ''})."
    elif src.suffix.lower() in _IMAGE_EXTS:
        icons = _slice_sprite_sheet(src, nearest=nearest)
        subtitle = "Custom sprite-sheet icon pack."
    else:
        raise ValueError("Unsupported format. Upload a PNG/JPG/WebP sprite sheet, a .zip archive, or a folder of icons.")

    if len(icons) != len(ICON_NAMES):
        raise ValueError(f"Expected {len(ICON_NAMES)} icons, got {len(icons)}.")

    pack_dir = root / slug
    pack_dir.mkdir(parents=True, exist_ok=True)
    for icon_name, icon_im in zip(ICON_NAMES, icons):
        rgba64 = icon_im.convert("RGBA")
        _atomic_write_bytes(pack_dir / f"{icon_name}_64.rgba", rgba64.tobytes())

    pack_id = f"custom:{slug}"
    meta = {
        "id": pack_id,
        "name": display_name,
        "subtitle": subtitle,
        "nearest": bool(nearest),
    }
    _atomic_write_bytes(pack_dir / "pack.json", json.dumps(meta, indent=2).encode("utf-8"))
    return meta


def delete_icon_pack(pack_id: str) -> str:
    if not pack_id.startswith("custom:"):
        raise ValueError("Built-in icon packs cannot be deleted.")
    slug = pack_id.removeprefix("custom:").strip()
    if not slug or "/" in slug or "\\" in slug or ".." in slug:
        raise ValueError("Invalid custom icon pack ID.")
    target = (packs_root() / slug).resolve()
    root = packs_root().resolve()
    if target.parent != root or not target.exists():
        raise ValueError("Custom icon pack not found.")
    shutil.rmtree(target)
    return pack_id
