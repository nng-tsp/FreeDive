#!/usr/bin/env python3
"""Pull unread FreeDive bug reports + screenshots directly into ~/FreeDive-Reports/.

Usage:
    FREEDIVE_REPORT_INBOX_URL="https://freedive-reports.<you>.workers.dev" \
    FREEDIVE_REPORT_ADMIN_TOKEN="<your-secret>" \
        .venv/bin/python scripts/pull_reports.py
"""

from __future__ import annotations

import base64
import json
import os
from pathlib import Path
import sys

import httpx

INBOX_DIR = Path.home() / "FreeDive-Reports"
ENV_FILE = Path.home() / ".config" / "freedive" / "report-inbox.env"


def _load_saved_env() -> dict[str, str]:
    out: dict[str, str] = {}
    if ENV_FILE.is_file():
        for line in ENV_FILE.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line or line.startswith("#") or "=" not in line:
                continue
            k, v = line.split("=", 1)
            out[k.strip()] = v.strip().strip('"').strip("'")
    return out


def main() -> int:
    saved = _load_saved_env()
    base = (os.environ.get("FREEDIVE_REPORT_INBOX_URL") or saved.get("FREEDIVE_REPORT_INBOX_URL") or "").strip().rstrip("/")
    token = (os.environ.get("FREEDIVE_REPORT_ADMIN_TOKEN") or saved.get("FREEDIVE_REPORT_ADMIN_TOKEN") or "").strip()
    if not base or not token:
        print(
            "Set FREEDIVE_REPORT_INBOX_URL and FREEDIVE_REPORT_ADMIN_TOKEN first.",
            file=sys.stderr,
        )
        return 2

    headers = {"Authorization": f"Bearer {token}"}
    INBOX_DIR.mkdir(parents=True, exist_ok=True)
    with httpx.Client(timeout=30.0, headers=headers) as http:
        resp = http.get(f"{base}/inbox")
        resp.raise_for_status()
        reports = resp.json().get("reports") or []
        if not reports:
            print("No new reports in inbox.")
            return 0
        for rep in reports:
            rid = str(rep.get("id") or "unknown")
            client_name = str(rep.get("client_name") or "Client")
            date = str(rep.get("created_at") or "")[:10] or "undated"
            safe_client = client_name.replace(" ", "_")
            folder = INBOX_DIR / f"{date}_{safe_client}_{rid}"
            folder.mkdir(parents=True, exist_ok=True)

            md = (
                f"# {rep.get('title') or 'Bug Report'}\n\n"
                f"- **Reporter:** `{client_name}`\n"
                f"- **ID:** `{rid}`\n"
                f"- **Date:** `{rep.get('created_at', '')}`\n"
                f"- **Version:** `v{rep.get('app_version', '?')}`"
                + (f" (`{rep['active_patch']}`)" if rep.get("active_patch") else "")
                + "\n"
                f"- **OS:** `{rep.get('os', '?')}`\n"
                f"- **Provider / Model:** `{rep.get('provider', '')}` / `{rep.get('model', '')}`\n\n"
                f"## Description\n\n{rep.get('description', '')}\n"
            )
            (folder / "report.md").write_text(md, encoding="utf-8")
            if rep.get("diagnostics"):
                (folder / "diagnostics.txt").write_text(str(rep["diagnostics"]), encoding="utf-8")
            if rep.get("screenshot_b64"):
                fname = Path(str(rep.get("screenshot_name") or "screenshot.jpg")).name
                (folder / fname).write_bytes(base64.b64decode(rep["screenshot_b64"]))

            meta = {k: v for k, v in rep.items() if k != "screenshot_b64"}
            (folder / "meta.json").write_text(json.dumps(meta, indent=2) + "\n", encoding="utf-8")

            # Mark as pulled (keeps record alive in KV so you can reply via scripts/reply_report.py)
            http.post(f"{base}/inbox/{rid}/ack").raise_for_status()
            print(f"Saved report -> {folder}  (reply with: .venv/bin/python scripts/reply_report.py {rid} \"Your reply\")")
    print(f"Pulled {len(reports)} report(s) into {INBOX_DIR}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
