"""Hybrid in-app updater for FreeDive (Terminal Velocity patches + full releases).

Two update channels hosted on GitHub Releases (``nng-tsp/FreeDive``):
1. **Terminal Velocity** (``terminal_velocity-v<major>.<minor>``):
   Lightweight (~500 KB) Python-only patch archives installed into
   ``~/.local/share/freedive/terminal_velocity/`` with SHA-256 verification,
   syntax pre-compilation, atomic swap, and automatic crash rollback. Works for
   both AppImage and AUR installs without rebuilding the full 233 MB AppImage.
2. **Full Releases** (``vX.Y.Z``):
   Complete ``FreeDive-x86_64.AppImage`` releases for Rust UI, icon/theme,
   Wayland/cursor, or bundled dependency updates. AppImage installs get 1-click
   streaming download + SHA-256 verification + atomic swap + restart; AUR
   installs get a copyable ``paru -Syu freedive-bin`` command.

Zero-overhead invariant: importing this module never makes network requests.
"""

from __future__ import annotations

from collections.abc import Callable
import hashlib
import json
import os
from pathlib import Path
import py_compile
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
from typing import Any
from urllib.parse import urlsplit

import httpx

import freedive

REPO = "nng-tsp/FreeDive"
API_BASE = "https://api.github.com"
DOWNLOAD_BASE = "https://github.com"
USER_AGENT = f"FreeDive-Updater/{freedive.__version__}"
ALLOWED_HOSTS = frozenset(
    {
        "github.com",
        "api.github.com",
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
    }
)

MAX_TV_PATCH_BYTES = 25 * 1024 * 1024  # 25 MiB hard cap for Python patch tarballs
MAX_APPIMAGE_BYTES = 1024 * 1024 * 1024  # 1 GiB hard cap for full AppImage
ALLOWED_PATCH_EXTENSIONS = frozenset({".py", ".json", ".txt", ".md"})
SEMVER_RE = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")

ProgressCallback = Callable[[dict[str, Any]], None]


class UpdaterError(RuntimeError):
    """Human-readable error raised when an update check or install fails."""


def parse_semver(version: str) -> tuple[int, int, int] | None:
    m = SEMVER_RE.match((version or "").strip())
    if not m:
        return None
    return int(m.group(1)), int(m.group(2)), int(m.group(3))


def terminal_velocity_series(version: str | None = None) -> str:
    """Return the rolling Terminal Velocity release tag for ``version`` (e.g. ``terminal_velocity-v5.10``)."""
    ver = parse_semver(version or freedive.__version__)
    if ver is None:
        return "terminal_velocity-v5.10"
    return f"terminal_velocity-v{ver[0]}.{ver[1]}"


def _check_github_url(url: str) -> None:
    parts = urlsplit(url)
    host = (parts.hostname or "").lower()
    if parts.scheme != "https" or host not in ALLOWED_HOSTS or parts.username or parts.password:
        raise UpdaterError(f"Refused non-GitHub update URL: {parts.scheme}://{host or '?'}")


def _pkg_owned(cmd: list[str]) -> bool:
    if not shutil.which(cmd[0]):
        return False
    try:
        proc = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=3.0)
        return proc.returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


def detect_install_mode(environ: dict[str, str] | None = None) -> dict[str, Any]:
    """Detect whether FreeDive is running as AppImage, .deb, .rpm, Arch/pacman, or source build."""
    env = os.environ if environ is None else environ
    appimage = (env.get("APPIMAGE") or "").strip()
    if appimage and Path(appimage).is_file():
        parent = Path(appimage).parent
        writable = os.access(parent, os.W_OK)
        return {
            "mode": "appimage",
            "label": "AppImage",
            "path": appimage,
            "can_self_update": writable,
            "aur_command": "",
        }

    client = (env.get("FREEDIVE_CLIENT") or "").strip()
    exe = str(sys.executable or "")
    in_system_opt = (
        Path("/opt/freedive").is_dir()
        and (client.startswith("/opt/freedive") or exe.startswith("/opt/freedive") or client.startswith("/usr/"))
    )
    if in_system_opt:
        has_pkexec = bool(shutil.which("pkexec"))
        if _pkg_owned(["dpkg", "-s", "freedive"]):
            return {
                "mode": "deb",
                "label": "Debian / Ubuntu (.deb)",
                "path": "/opt/freedive",
                "can_self_update": has_pkexec and bool(shutil.which("apt-get") or shutil.which("dpkg")),
                "aur_command": "sudo apt update && sudo apt upgrade freedive",
            }
        if _pkg_owned(["rpm", "-q", "freedive"]):
            return {
                "mode": "rpm",
                "label": "Fedora / openSUSE (.rpm)",
                "path": "/opt/freedive",
                "can_self_update": has_pkexec and bool(shutil.which("dnf") or shutil.which("zypper") or shutil.which("rpm")),
                "aur_command": "sudo dnf upgrade freedive",
            }
        helper = "paru" if shutil.which("paru") else ("yay" if shutil.which("yay") else "pacman")
        return {
            "mode": "aur",
            "label": "Arch / pacman",
            "path": "/opt/freedive",
            "can_self_update": has_pkexec and bool(shutil.which("pacman")),
            "aur_command": f"{helper} -Syu freedive-bin" if helper != "pacman" else "sudo pacman -U freedive-bin",
        }

    return {
        "mode": "source",
        "label": "Local build",
        "path": str(Path(__file__).resolve().parent),
        "can_self_update": False,
        "aur_command": "",
    }


def _installed_tv_info(current_version: str, tv_dir: Path | None = None) -> tuple[str, int, bool]:
    """Return ``(patch_id, revision, active_or_installed)`` from runtime + on-disk manifest."""
    patch_id = freedive.TERMINAL_VELOCITY_PATCH
    rev = int(freedive.TERMINAL_VELOCITY_REVISION or 0)
    active = bool(freedive.TERMINAL_VELOCITY_ACTIVE)
    root = tv_dir if tv_dir is not None else freedive.TERMINAL_VELOCITY_DIR
    manifest_path = root / "manifest.json"
    if manifest_path.is_file():
        try:
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            if str(manifest.get("base_version") or "").strip() == current_version:
                disk_rev = int(manifest.get("revision") or 0)
                if disk_rev >= rev:
                    rev = disk_rev
                    patch_id = str(manifest.get("patch_id") or patch_id).strip()
                    active = True
        except (OSError, ValueError, TypeError):
            pass
    return patch_id, rev, active


def local_status() -> dict[str, Any]:
    """Return instant, zero-network local updater status for UI initialization."""
    install = detect_install_mode()
    patch_id, rev, tv_active = _installed_tv_info(freedive.__version__)
    return {
        "status": "idle",
        "current_version": freedive.__version__,
        "tv_series": terminal_velocity_series(freedive.__version__),
        "active_patch": patch_id,
        "active_revision": rev,
        "tv_active": tv_active,
        "rolled_back": bool(freedive.TERMINAL_VELOCITY_ROLLED_BACK),
        "install_mode": install["mode"],
        "install_label": install["label"],
        "can_self_update_appimage": bool(install["can_self_update"]),
        "aur_command": install["aur_command"],
        "releases_url": f"{DOWNLOAD_BASE}/{REPO}/releases",
        "message": (
            f"Rolled back a broken Terminal Velocity patch — running stock v{freedive.__version__}."
            if freedive.TERMINAL_VELOCITY_ROLLED_BACK
            else (
                f"Running v{freedive.__version__} · {patch_id}"
                if tv_active and patch_id
                else f"Running FreeDive v{freedive.__version__}"
            )
        ),
    }


def _http_client(timeout: float = 15.0) -> httpx.Client:
    return httpx.Client(
        timeout=httpx.Timeout(timeout, read=60.0),
        headers={"User-Agent": USER_AGENT, "Accept": "application/vnd.github+json"},
        follow_redirects=True,
    )


def _extract_sha256_from_asset(asset: dict[str, Any]) -> str:
    digest = str(asset.get("digest") or "").strip().lower()
    if digest.startswith("sha256:"):
        digest = digest[len("sha256:") :]
    return digest if SHA256_RE.match(digest) else ""


def _parse_sha256sums_text(text: str, filename: str) -> str:
    for line in (text or "").splitlines():
        parts = line.strip().split()
        if len(parts) >= 2 and SHA256_RE.match(parts[0].lower()):
            candidate = parts[-1].lstrip("*")
            if candidate == filename or candidate.endswith("/" + filename):
                return parts[0].lower()
    return ""


def check_for_updates(
    current_version: str | None = None,
    *,
    client: httpx.Client | None = None,
) -> dict[str, Any]:
    """Check GitHub Releases for both a newer full release and a Terminal Velocity patch."""
    cur_str = (current_version or freedive.__version__).strip()
    cur_ver = parse_semver(cur_str)
    if cur_ver is None:
        raise UpdaterError(f"Invalid current version: {cur_str!r}")

    tv_tag = terminal_velocity_series(cur_str)
    base = local_status()
    base["current_version"] = cur_str
    base["tv_series"] = tv_tag
    installed_patch_id, installed_rev, installed_active = _installed_tv_info(cur_str)
    base["active_patch"] = installed_patch_id
    base["active_revision"] = installed_rev
    base["tv_active"] = installed_active

    owns_client = client is None
    http = client if client is not None else _http_client()
    try:
        url = f"{API_BASE}/repos/{REPO}/releases?per_page=25"
        _check_github_url(url)
        try:
            resp = http.get(url)
            if resp.status_code in (403, 429):
                raise UpdaterError("GitHub rate limit reached. Try again in a few minutes.")
            resp.raise_for_status()
            releases = resp.json()
        except UpdaterError:
            raise
        except httpx.HTTPError as exc:
            raise UpdaterError(f"Could not reach GitHub Releases: {exc}") from None

        if not isinstance(releases, list):
            raise UpdaterError("Unexpected response from GitHub Releases API.")

        # 1. Find newest full AppImage release (vX.Y.Z > cur_ver)
        best_ver: tuple[int, int, int] | None = None
        best_rel: dict[str, Any] | None = None
        tv_rel: dict[str, Any] | None = None

        for rel in releases:
            if not isinstance(rel, dict) or rel.get("draft"):
                continue
            tag = str(rel.get("tag_name") or "").strip()
            if tag == tv_tag:
                tv_rel = rel
                continue
            if rel.get("prerelease"):
                continue
            ver = parse_semver(tag)
            if ver is not None and ver > cur_ver:
                if best_ver is None or ver > best_ver:
                    best_ver = ver
                    best_rel = rel

        # 2. Parse Terminal Velocity rolling patch manifest if present for this series
        tv_info: dict[str, Any] = {}
        if tv_rel is not None:
            assets = {
                str(a.get("name") or ""): a
                for a in (tv_rel.get("assets") or [])
                if isinstance(a, dict)
            }
            manifest_asset = assets.get("terminal_velocity.json")
            if manifest_asset and manifest_asset.get("browser_download_url"):
                m_url = str(manifest_asset["browser_download_url"])
                _check_github_url(m_url)
                try:
                    m_resp = http.get(m_url)
                    m_resp.raise_for_status()
                    manifest = m_resp.json()
                except (httpx.HTTPError, ValueError):
                    manifest = {}
                if isinstance(manifest, dict) and str(manifest.get("base_version") or "").strip() == cur_str:
                    rev = int(manifest.get("revision") or 0)
                    asset_name = str(manifest.get("asset") or "").strip()
                    patch_asset = assets.get(asset_name)
                    sha = str(manifest.get("sha256") or "").strip().lower()
                    if (
                        rev > installed_rev
                        and patch_asset
                        and SHA256_RE.match(sha)
                    ):
                        tv_info = {
                            "tv_available": True,
                            "tv_patch_id": str(manifest.get("patch_id") or f"{tv_tag}/{rev}"),
                            "tv_revision": rev,
                            "tv_notes": str(manifest.get("notes") or "").strip(),
                            "tv_size": int(manifest.get("size") or patch_asset.get("size") or 0),
                            "tv_sha256": sha,
                            "tv_asset_url": str(patch_asset.get("browser_download_url") or ""),
                            "tv_release_url": str(tv_rel.get("html_url") or f"{DOWNLOAD_BASE}/{REPO}/releases/tag/{tv_tag}"),
                        }

        # 3. Parse newest full release details if available
        rel_info: dict[str, Any] = {}
        if best_rel is not None and best_ver is not None:
            assets = {
                str(a.get("name") or ""): a
                for a in (best_rel.get("assets") or [])
                if isinstance(a, dict)
            }
            sha_text = ""
            if "SHA256SUMS.txt" in assets:
                s_url = str(assets["SHA256SUMS.txt"].get("browser_download_url") or "")
                if s_url:
                    _check_github_url(s_url)
                    try:
                        s_resp = http.get(s_url)
                        if s_resp.status_code == 200:
                            sha_text = s_resp.text
                    except httpx.HTTPError:
                        pass

            def _asset_sha(name: str, asset_obj: dict[str, Any] | None) -> str:
                if not asset_obj:
                    return ""
                return _extract_sha256_from_asset(asset_obj) or _parse_sha256sums_text(sha_text, name)

            appimage_asset = assets.get("FreeDive-x86_64.AppImage")
            deb_name, deb_asset = next(
                ((n, a) for n, a in assets.items() if n.endswith(".deb")),
                ("", None),
            )
            rpm_name, rpm_asset = next(
                ((n, a) for n, a in assets.items() if n.endswith(".rpm")),
                ("", None),
            )
            arch_name, arch_pkg_asset = next(
                ((n, a) for n, a in assets.items() if n.startswith("freedive-bin-") and n.endswith(".pkg.tar.zst")),
                ("", None),
            )

            mode = str(base.get("install_mode") or "source")
            if mode == "deb" and deb_asset:
                chosen_name, chosen_asset = deb_name, deb_asset
            elif mode == "rpm" and rpm_asset:
                chosen_name, chosen_asset = rpm_name, rpm_asset
            elif mode == "aur" and arch_pkg_asset:
                chosen_name, chosen_asset = arch_name, arch_pkg_asset
            else:
                chosen_name, chosen_asset = "FreeDive-x86_64.AppImage", appimage_asset

            chosen_url = str(chosen_asset.get("browser_download_url") or "") if chosen_asset else ""
            chosen_size = int(chosen_asset.get("size") or 0) if chosen_asset else 0
            chosen_sha = _asset_sha(chosen_name, chosen_asset)

            latest_ver_str = f"{best_ver[0]}.{best_ver[1]}.{best_ver[2]}"
            notes_raw = str(best_rel.get("body") or "").strip()
            first_lines = "\n".join(notes_raw.splitlines()[:6]).strip()
            rel_info = {
                "release_available": True,
                "latest_version": latest_ver_str,
                "release_tag": str(best_rel.get("tag_name") or f"v{latest_ver_str}"),
                "release_url": str(best_rel.get("html_url") or f"{DOWNLOAD_BASE}/{REPO}/releases/tag/v{latest_ver_str}"),
                "release_notes": first_lines,
                "appimage_url": chosen_url,
                "appimage_size": chosen_size,
                "appimage_sha256": chosen_sha,
                "package_filename": chosen_name,
                "package_url": chosen_url,
                "package_size": chosen_size,
                "package_sha256": chosen_sha,
            }
            if mode == "aur" and arch_pkg_asset and arch_pkg_asset.get("browser_download_url"):
                rel_info["aur_command"] = f"sudo pacman -U {arch_pkg_asset['browser_download_url']}"
            elif mode == "deb" and deb_asset and deb_asset.get("browser_download_url"):
                rel_info["aur_command"] = f"curl -LO {deb_asset['browser_download_url']} && sudo apt install ./{deb_name}"
            elif mode == "rpm" and rpm_asset and rpm_asset.get("browser_download_url"):
                rel_info["aur_command"] = f"sudo dnf install {rpm_asset['browser_download_url']}"

        out = {**base, "tv_available": False, "release_available": False, **tv_info, **rel_info}
        if rel_info.get("release_available"):
            out["status"] = "release_available"
            out["message"] = f"FreeDive v{rel_info['latest_version']} is available (you have v{cur_str})."
        elif tv_info.get("tv_available"):
            out["status"] = "patch_available"
            out["message"] = f"Terminal Velocity update {tv_info['tv_patch_id']} is ready ({max(1, tv_info['tv_size'] // 1024)} KB)."
        else:
            out["status"] = "up_to_date"
            out["message"] = (
                f"You're up to date (v{cur_str} · {installed_patch_id})."
                if installed_active and installed_patch_id
                else f"You're up to date (FreeDive v{cur_str})."
            )
        return out
    finally:
        if owns_client:
            http.close()


def _stream_download(
    http: httpx.Client,
    url: str,
    dest: Path,
    *,
    max_bytes: int,
    expected_sha256: str = "",
    label: str = "Downloading update",
    on_progress: ProgressCallback | None = None,
) -> tuple[int, str]:
    _check_github_url(url)
    digest = hashlib.sha256()
    downloaded = 0
    last_pct = -1
    try:
        with http.stream("GET", url) as resp:
            if resp.status_code != 200:
                raise UpdaterError(f"GitHub returned HTTP {resp.status_code} while downloading update.")
            _check_github_url(str(resp.url))
            total = int(resp.headers.get("content-length") or 0)
            if total > max_bytes:
                raise UpdaterError("Update file exceeds the safety size limit and was refused.")
            with dest.open("wb") as fh:
                for chunk in resp.iter_bytes(chunk_size=131072):
                    if not chunk:
                        continue
                    downloaded += len(chunk)
                    if downloaded > max_bytes:
                        raise UpdaterError("Update download exceeded the safety size limit and was cancelled.")
                    digest.update(chunk)
                    fh.write(chunk)
                    pct = int(downloaded * 100 // total) if total > 0 else 0
                    if on_progress and pct != last_pct:
                        last_pct = pct
                        on_progress(
                            {
                                "label": label,
                                "percent": min(100, pct),
                                "downloaded_bytes": downloaded,
                                "total_bytes": total,
                            }
                        )
                fh.flush()
                os.fsync(fh.fileno())
    except UpdaterError:
        dest.unlink(missing_ok=True)
        raise
    except httpx.HTTPError as exc:
        dest.unlink(missing_ok=True)
        raise UpdaterError(f"Download failed: {exc}") from None

    actual_sha = digest.hexdigest()
    if expected_sha256 and actual_sha != expected_sha256.lower():
        dest.unlink(missing_ok=True)
        raise UpdaterError("SHA-256 verification failed — update file was discarded.")
    return downloaded, actual_sha


def _safe_extract_tv_tarball(archive_path: Path, stage_dir: Path) -> int:
    """Extract a Terminal Velocity tarball safely (no path traversal, symlinks, or binaries)."""
    extracted_py = 0
    with tarfile.open(archive_path, "r:gz") as tf:
        members = tf.getmembers()
        if not members:
            raise UpdaterError("Terminal Velocity archive is empty.")
        for member in members:
            if member.issym() or member.islnk() or member.isdev():
                raise UpdaterError(f"Refused unsafe link/device entry in patch: {member.name}")
            rel = Path(member.name)
            if rel.is_absolute() or ".." in rel.parts:
                raise UpdaterError(f"Refused unsafe path in patch: {member.name}")
            if not rel.parts or rel.parts[0] != "freedive":
                raise UpdaterError(f"Unexpected root folder in patch: {member.name}")
            target = (stage_dir / rel).resolve()
            if not str(target).startswith(str(stage_dir.resolve()) + os.sep):
                raise UpdaterError(f"Refused path outside staging directory: {member.name}")
            if member.isdir():
                target.mkdir(parents=True, exist_ok=True)
                continue
            if not member.isfile():
                continue
            if target.suffix.lower() not in ALLOWED_PATCH_EXTENSIONS:
                raise UpdaterError(f"Refused unsupported file type in patch: {member.name}")
            target.parent.mkdir(parents=True, exist_ok=True)
            src_fh = tf.extractfile(member)
            if src_fh is None:
                continue
            with src_fh, target.open("wb") as out_fh:
                shutil.copyfileobj(src_fh, out_fh)
            if target.suffix.lower() == ".py":
                py_compile.compile(str(target), doraise=True)
                extracted_py += 1
    if extracted_py == 0:
        raise UpdaterError("Terminal Velocity archive contained no Python modules.")
    return extracted_py


def apply_terminal_velocity_patch(
    *,
    current_version: str | None = None,
    tv_dir: Path | None = None,
    client: httpx.Client | None = None,
    on_progress: ProgressCallback | None = None,
) -> dict[str, Any]:
    """Download, verify, syntax-check, and atomically install a Terminal Velocity patch."""
    owns_client = client is None
    http = client if client is not None else _http_client()
    try:
        info = check_for_updates(current_version, client=http)
        if not info.get("tv_available") or not info.get("tv_asset_url"):
            raise UpdaterError("No newer Terminal Velocity patch is available for this version.")

        target_dir = tv_dir if tv_dir is not None else freedive.TERMINAL_VELOCITY_DIR
        target_dir.parent.mkdir(parents=True, exist_ok=True)
        stage_dir = Path(tempfile.mkdtemp(prefix=".tv-stage-", dir=target_dir.parent))
        archive_path = stage_dir / "patch.tar.gz"
        try:
            _stream_download(
                http,
                str(info["tv_asset_url"]),
                archive_path,
                max_bytes=MAX_TV_PATCH_BYTES,
                expected_sha256=str(info["tv_sha256"]),
                label=f"Downloading {info['tv_patch_id']}",
                on_progress=on_progress,
            )
            extract_root = stage_dir / "payload"
            extract_root.mkdir(parents=True, exist_ok=True)
            file_count = _safe_extract_tv_tarball(archive_path, extract_root)

            manifest = {
                "schema": 1,
                "channel": "terminal_velocity",
                "base_version": info["current_version"],
                "revision": int(info["tv_revision"]),
                "patch_id": str(info["tv_patch_id"]),
                "sha256": str(info["tv_sha256"]),
                "notes": str(info.get("tv_notes") or ""),
                "file_count": file_count,
            }
            manifest_tmp = extract_root / ".manifest.json.tmp"
            with manifest_tmp.open("w", encoding="utf-8") as fh:
                json.dump(manifest, fh, indent=2)
                fh.flush()
                os.fsync(fh.fileno())
            os.replace(manifest_tmp, extract_root / "manifest.json")

            backup_dir = target_dir.parent / f".tv-backup-{os.getpid()}"
            if backup_dir.exists():
                shutil.rmtree(backup_dir, ignore_errors=True)
            had_old = target_dir.exists()
            if had_old:
                os.replace(target_dir, backup_dir)
            try:
                os.replace(extract_root, target_dir)
            except OSError:
                if had_old and backup_dir.exists() and not target_dir.exists():
                    os.replace(backup_dir, target_dir)
                raise
            if backup_dir.exists():
                shutil.rmtree(backup_dir, ignore_errors=True)
        finally:
            shutil.rmtree(stage_dir, ignore_errors=True)

        return {
            **info,
            "status": "installed_patch",
            "tv_available": False,
            "tv_notes": "",
            "active_patch": str(info["tv_patch_id"]),
            "active_revision": int(info["tv_revision"]),
            "tv_active": True,
            "restart_required": True,
            "message": f"Installed {info['tv_patch_id']} ({file_count} files). Restart FreeDive to apply.",
        }
    finally:
        if owns_client:
            http.close()


def clear_terminal_velocity_patch(tv_dir: Path | None = None) -> dict[str, Any]:
    """Remove any installed Terminal Velocity patch and return to bundled code."""
    target_dir = tv_dir if tv_dir is not None else freedive.TERMINAL_VELOCITY_DIR
    if target_dir.exists():
        shutil.rmtree(target_dir, ignore_errors=True)
    status = local_status()
    status.update(
        {
            "status": "cleared_patch",
            "active_patch": "",
            "active_revision": 0,
            "tv_active": False,
            "restart_required": True,
            "message": f"Removed Terminal Velocity patch. Restart FreeDive to return to stock v{freedive.__version__}.",
        }
    )
    return status


def _pkexec_install_command(mode: str, pkg_path: Path) -> list[str]:
    """Return the native privileged install command via PolicyKit ``pkexec``."""
    pkexec = shutil.which("pkexec")
    if not pkexec:
        raise UpdaterError("PolicyKit (pkexec) is not installed — update via your package manager.")
    p = str(pkg_path)
    if mode == "deb":
        if shutil.which("apt-get"):
            return [pkexec, "apt-get", "install", "-y", p]
        if shutil.which("dpkg"):
            return [pkexec, "dpkg", "-i", p]
        raise UpdaterError("Neither apt-get nor dpkg was found.")
    if mode == "rpm":
        if shutil.which("dnf"):
            return [pkexec, "dnf", "install", "-y", p]
        if shutil.which("zypper"):
            return [pkexec, "zypper", "--non-interactive", "install", "--allow-unsigned-rpm", p]
        if shutil.which("rpm"):
            return [pkexec, "rpm", "-Uvh", p]
        raise UpdaterError("Neither dnf, zypper, nor rpm was found.")
    if mode == "aur":
        if shutil.which("pacman"):
            return [pkexec, "pacman", "-U", "--noconfirm", p]
        raise UpdaterError("pacman was not found.")
    raise UpdaterError(f"Unsupported package mode for pkexec install: {mode}")


def _apply_system_package_update(
    mode: str,
    *,
    current_version: str | None = None,
    client: httpx.Client | None = None,
    on_progress: ProgressCallback | None = None,
) -> dict[str, Any]:
    """Download, SHA-256 verify, and install a native .deb, .rpm, or Arch .pkg.tar.zst via pkexec."""
    owns_client = client is None
    http = client if client is not None else _http_client()
    try:
        info = check_for_updates(current_version, client=http)
        pkg_url = str(info.get("package_url") or info.get("appimage_url") or "").strip()
        pkg_name = Path(str(info.get("package_filename") or f"freedive-update.{mode}")).name
        pkg_sha = str(info.get("package_sha256") or info.get("appimage_sha256") or "").strip()
        if not info.get("release_available") or not pkg_url:
            raise UpdaterError(f"No newer {mode} package release is available.")

        stage_dir = Path(tempfile.mkdtemp(prefix="freedive-pkg-update-"))
        pkg_path = stage_dir / pkg_name
        try:
            _stream_download(
                http,
                pkg_url,
                pkg_path,
                max_bytes=MAX_APPIMAGE_BYTES,
                expected_sha256=pkg_sha,
                label=f"Downloading FreeDive v{info['latest_version']}",
                on_progress=on_progress,
            )
            if on_progress:
                on_progress(
                    {
                        "label": f"Installing v{info['latest_version']} (enter password)…",
                        "percent": 100,
                        "downloaded_bytes": int(info.get("package_size") or 0),
                        "total_bytes": int(info.get("package_size") or 0),
                    }
                )
            cmd = _pkexec_install_command(mode, pkg_path)
            proc = subprocess.run(cmd, capture_output=True, text=True, timeout=600)
            if proc.returncode in (126, 127):
                raise UpdaterError("Update cancelled (administrator password prompt was dismissed).")
            if proc.returncode != 0:
                detail = (proc.stderr or proc.stdout or "").strip().splitlines()
                tail = detail[-1] if detail else f"exit code {proc.returncode}"
                raise UpdaterError(f"Package install failed: {tail}")
        finally:
            shutil.rmtree(stage_dir, ignore_errors=True)

        if freedive.TERMINAL_VELOCITY_DIR.exists():
            shutil.rmtree(freedive.TERMINAL_VELOCITY_DIR, ignore_errors=True)

        return {
            **info,
            "status": "installed_package",
            "release_available": False,
            "release_notes": "",
            "tv_available": False,
            "restart_required": True,
            "message": f"Updated FreeDive to v{info['latest_version']}. Click Restart FreeDive to launch it.",
        }
    finally:
        if owns_client:
            http.close()


def apply_appimage_update(
    *,
    current_version: str | None = None,
    appimage_path: Path | None = None,
    client: httpx.Client | None = None,
    on_progress: ProgressCallback | None = None,
) -> dict[str, Any]:
    """Download and install the latest full release (AppImage atomic swap OR .deb/.rpm/Arch pkexec)."""
    if appimage_path is None:
        install = detect_install_mode()
        if install["mode"] in ("deb", "rpm", "aur"):
            return _apply_system_package_update(
                install["mode"],
                current_version=current_version,
                client=client,
                on_progress=on_progress,
            )

    target = appimage_path
    if target is None:
        env_path = (os.environ.get("APPIMAGE") or "").strip()
        if not env_path:
            raise UpdaterError("Not running from an AppImage or system package — update from GitHub Releases.")
        target = Path(env_path)
    if not target.is_file():
        raise UpdaterError(f"AppImage path not found: {target}")
    if not os.access(target.parent, os.W_OK):
        raise UpdaterError(f"Cannot write to {target.parent}. Move the AppImage to a writable folder.")

    owns_client = client is None
    http = client if client is not None else _http_client()
    try:
        info = check_for_updates(current_version, client=http)
        if not info.get("release_available") or not info.get("appimage_url"):
            raise UpdaterError("No newer AppImage release is available.")

        fd, tmp_name = tempfile.mkstemp(
            prefix=".FreeDive-update-",
            suffix=".AppImage.part",
            dir=target.parent,
        )
        os.close(fd)
        tmp_path = Path(tmp_name)
        try:
            _stream_download(
                http,
                str(info["appimage_url"]),
                tmp_path,
                max_bytes=MAX_APPIMAGE_BYTES,
                expected_sha256=str(info.get("appimage_sha256") or ""),
                label=f"Downloading FreeDive v{info['latest_version']}",
                on_progress=on_progress,
            )
            mode = target.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH
            os.chmod(tmp_path, mode)
            os.replace(tmp_path, target)
        except Exception:
            tmp_path.unlink(missing_ok=True)
            raise

        # Clear any old Terminal Velocity patch so the new base version boots cleanly.
        if freedive.TERMINAL_VELOCITY_DIR.exists():
            shutil.rmtree(freedive.TERMINAL_VELOCITY_DIR, ignore_errors=True)

        return {
            **info,
            "status": "installed_appimage",
            "release_available": False,
            "release_notes": "",
            "tv_available": False,
            "restart_required": True,
            "appimage_path": str(target),
            "message": f"Updated AppImage to v{info['latest_version']}. Click Restart FreeDive to launch it.",
        }
    finally:
        if owns_client:
            http.close()
