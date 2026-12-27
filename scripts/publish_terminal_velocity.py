#!/usr/bin/env python3
"""Build (and optionally publish) a Terminal Velocity Python patch bundle.

Usage:
    # Build locally into .scratch/terminal_velocity/
    .venv/bin/python scripts/publish_terminal_velocity.py --revision 1 --notes "Added Gemma 3 QAT models"

    # Build and publish to GitHub Release `terminal_velocity-v5.10`
    .venv/bin/python scripts/publish_terminal_velocity.py --revision 1 --notes "Added Gemma 3 QAT models" --publish
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile

ROOT = Path(__file__).resolve().parent.parent
SRC_PKG = ROOT / "src" / "freedive"
OUT_DIR = ROOT / ".scratch" / "terminal_velocity"


def _read_version() -> str:
    sys.path.insert(0, str(ROOT / "src"))
    import freedive  # noqa: PLC0415

    return freedive.__version__


def _series_tag(version: str) -> str:
    parts = version.split(".")
    return f"terminal_velocity-v{parts[0]}.{parts[1]}"


def build_bundle(revision: int, notes: str) -> tuple[Path, Path, dict]:
    version = _read_version()
    tag = _series_tag(version)
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    archive_name = f"{tag}.tar.gz"
    archive_path = OUT_DIR / archive_name

    files: list[Path] = []
    for path in sorted(SRC_PKG.rglob("*")):
        if not path.is_file():
            continue
        if "__pycache__" in path.parts:
            continue
        if path.suffix.lower() not in {".py", ".json"}:
            continue
        files.append(path)

    with tarfile.open(archive_path, "w:gz") as tf:
        for path in files:
            arcname = Path("freedive") / path.relative_to(SRC_PKG)
            tf.add(path, arcname=str(arcname))

    sha256 = hashlib.sha256(archive_path.read_bytes()).hexdigest()
    size = archive_path.stat().st_size
    patch_id = f"{tag}/{revision}"
    manifest = {
        "schema": 1,
        "channel": "terminal_velocity",
        "base_version": version,
        "revision": revision,
        "patch_id": patch_id,
        "asset": archive_name,
        "sha256": sha256,
        "size": size,
        "notes": notes.strip(),
        "published": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }
    manifest_path = OUT_DIR / "terminal_velocity.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    return archive_path, manifest_path, manifest


def publish_bundle(tag: str, archive_path: Path, manifest_path: Path, manifest: dict) -> None:
    gh = shutil.which("gh") or "/home/user/.gemini/config/plugins/github/skills/github/scripts/gh"
    view = subprocess.run([gh, "release", "view", tag], capture_output=True, text=True)
    title = f"Terminal Velocity ({tag})"
    notes = f"Rolling lightweight Python patch channel for FreeDive `{manifest['base_version']}`.\n\nLatest: `{manifest['patch_id']}` — {manifest['notes'] or 'Bug fixes and improvements.'}"
    if view.returncode != 0:
        subprocess.run(
            [gh, "release", "create", tag, str(archive_path), str(manifest_path), "--title", title, "--notes", notes, "--prerelease"],
            check=True,
        )
    else:
        subprocess.run(
            [gh, "release", "upload", tag, str(archive_path), str(manifest_path), "--clobber"],
            check=True,
        )
        subprocess.run(
            [gh, "release", "edit", tag, "--notes", notes],
            check=True,
        )


def main() -> int:
    parser = argparse.ArgumentParser(description="Build/publish a FreeDive Terminal Velocity patch bundle.")
    parser.add_argument("--revision", type=int, required=True, help="Monotonic patch revision number (1, 2, ...)")
    parser.add_argument("--notes", default="", help="Short changelog shown in the FreeDive updater UI")
    parser.add_argument("--publish", action="store_true", help="Upload to the rolling GitHub Release tag")
    args = parser.parse_args()

    archive_path, manifest_path, manifest = build_bundle(args.revision, args.notes)
    tag = _series_tag(manifest["base_version"])
    print(f"Built {manifest['patch_id']} ({manifest['size'] // 1024} KB, sha256={manifest['sha256'][:12]}…)")
    print(f"  Archive:  {archive_path}")
    print(f"  Manifest: {manifest_path}")
    if args.publish:
        publish_bundle(tag, archive_path, manifest_path, manifest)
        print(f"Published to GitHub Release tag `{tag}`.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
