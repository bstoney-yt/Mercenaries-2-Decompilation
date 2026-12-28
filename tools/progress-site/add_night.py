#!/usr/bin/env python3
"""Add one night of the playtest bot to site/nights.json.

    python tools/progress-site/add_night.py --date 2026-12-28 --build <commit> report.txt

The report is the nightly's plain result list, one contract a line:

    VzaCon001  FINISHED   7.0 min, 10.2 of play, 1 hops  mix-clipping
    PmcCon003  FAILED    13.0 min, 17.0 of play  not-completed, stuck

FINISHED and FLAWED (finished, with something wrong on the way) count as
completed. Lines of any other shape are ignored, so a whole report can be
given. A night already in the file is replaced. A night that was cut short
must not be added: its counts can't be compared with the others.
"""
from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import sys
from pathlib import Path

NIGHTS = Path(__file__).resolve().parents[2] / "site" / "nights.json"
LINE = re.compile(
    r"^([A-Z][a-z]{2}Con\d{3})\s+(FINISHED|FLAWED|FAILED)\s+[\d.]+ min, [\d.]+ of play(?:, \d+ hops)?(?:\s+(\S.*))?$"
)


def read_report(text: str) -> tuple[list[str], dict[str, list[str]]]:
    done: list[str] = []
    fail: dict[str, list[str]] = {}
    for line in text.splitlines():
        m = LINE.match(line.strip())
        if not m:
            continue
        cid, how, kinds = m.groups()
        if cid in done or cid in fail:
            raise ValueError(f"{cid} is listed twice")
        if how == "FAILED":
            fail[cid] = [k.strip() for k in (kinds or "").split(",") if k.strip()]
        else:
            done.append(cid)
    return sorted(done), dict(sorted(fail.items()))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("report", type=Path)
    ap.add_argument("--date", required=True, type=dt.date.fromisoformat)
    ap.add_argument("--build", required=True, help="the commit that was played")
    ap.add_argument("--contracts", type=int, default=41, help="how many the bot is given (default 41)")
    args = ap.parse_args()
    done, fail = read_report(args.report.read_text(encoding="utf-8"))
    played = len(done) + len(fail)
    if played != args.contracts:
        print(f"{played} contracts read, {args.contracts} expected: not a full night, not added", file=sys.stderr)
        return 1
    night = {
        "night": args.date.strftime("%Y%m%d"),
        "date": args.date.isoformat(),
        "head": args.build[:10],
        "listed": args.contracts,
        "played": played,
        "passed": len(done),
        "failed": len(fail),
        "aborted": 0,
        "pass": done,
        "fail": fail,
    }
    nights = json.loads(NIGHTS.read_text(encoding="utf-8"))["nights"] if NIGHTS.exists() else []
    nights = sorted([n for n in nights if n["date"] != night["date"]] + [night], key=lambda n: n["date"])
    rows = ",\n".join(json.dumps(n, separators=(",", ":")) for n in nights)
    NIGHTS.write_text('{"nights":[\n' + rows + "\n]}\n", encoding="utf-8")
    print(f"{night['date']}: {len(done)} of {played} completed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
