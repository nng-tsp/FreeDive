#!/usr/bin/env python3
"""Reply directly to a FreeDive user's bug report (appears inside their app's Reports tab).

Usage:
    .venv/bin/python scripts/reply_report.py <report_id> "Fixed in Terminal Velocity v5.15/3 — click Updates!"
    .venv/bin/python scripts/reply_report.py <report_id> "Fixed!" --status resolved
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import sys

import httpx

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
    parser = argparse.ArgumentParser(description="Send a reply back to a FreeDive user's report.")
    parser.add_argument("report_id", help="Report ID (e.g. my602urp-67hg)")
    parser.add_argument("message", help="Reply text shown directly in the user's FreeDive Reports tab")
    parser.add_argument("--status", default="replied", choices=("replied", "resolved", "in_progress", "open"))
    args = parser.parse_args()

    saved = _load_saved_env()
    base = (os.environ.get("FREEDIVE_REPORT_INBOX_URL") or saved.get("FREEDIVE_REPORT_INBOX_URL") or "").strip().rstrip("/")
    token = (os.environ.get("FREEDIVE_REPORT_ADMIN_TOKEN") or saved.get("FREEDIVE_REPORT_ADMIN_TOKEN") or "").strip()
    if not base or not token:
        print("Missing FREEDIVE_REPORT_INBOX_URL / FREEDIVE_REPORT_ADMIN_TOKEN.", file=sys.stderr)
        return 2

    with httpx.Client(timeout=20.0, headers={"Authorization": f"Bearer {token}"}) as http:
        resp = http.post(
            f"{base}/inbox/{args.report_id}/reply",
            json={"message": args.message.strip(), "status": args.status},
        )
        if resp.status_code == 404:
            print(f"Report {args.report_id!r} not found (may have expired or been deleted).", file=sys.stderr)
            return 1
        resp.raise_for_status()
        data = resp.json()
        print(f"Reply sent to {args.report_id} (status={data.get('status')}).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
