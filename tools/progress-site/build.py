#!/usr/bin/env python3
"""Build the public progress site from committed docs and git history.

Usage: python tools/progress-site/build.py [--out _site] [--repo-url URL]

Figures only. Every number on the site comes from a file on `main` or from
`git log`: docs/coverage.md, docs/fidelity/GAPS.md,
docs/contracts-status.toml, docs/CONTRIBUTING-RE.md, site/milestones.toml,
site/coverage-history.csv, the merge commits, and the nightly autoplay's
public results issue (label `nightly-summary`, kept by `m2-nightly
summary`; its edits rebuild the site). The site never shows
addresses (except where the contributor page, rendered from
docs/CONTRIBUTING-RE.md, already publishes them), names of people, game
text, decompiler output or pictures of the game.

Standard library only (Python 3.11+), so the Pages workflow needs no
installs.
"""

from __future__ import annotations

import argparse
import csv
import datetime as dt
import html
import json
import re
import shutil
import subprocess
import sys
import tomllib
from collections import Counter, OrderedDict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SITE_SRC = ROOT / "site"
DEFAULT_REPO_URL = "https://github.com/bstoney-yt/Mercenaries-2-Decompilation"
DEFAULT_SITE_URL = "https://bstoney-yt.github.io/Mercenaries-2-Decompilation"

ADDR_RE = r"0x8[23][0-9A-Fa-f]{6}"


# --------------------------------------------------------------------------
# helpers


def git(*args: str) -> str:
    return subprocess.run(
        ["git", *args], cwd=ROOT, check=True, capture_output=True, text=True
    ).stdout


def num(s: str) -> int:
    return int(re.sub(r"[^0-9]", "", s) or 0)


def pct(s: str) -> float:
    m = re.search(r"([0-9.]+)%", s)
    return float(m.group(1)) if m else 0.0


def esc(s: object) -> str:
    return html.escape(str(s), quote=True)


def fmt(n: int | float) -> str:
    if isinstance(n, float) and not n.is_integer():
        return f"{n:,.1f}"
    return f"{int(n):,}"


def monday(d: dt.date) -> dt.date:
    return d - dt.timedelta(days=d.weekday())


def md_tables(text: str) -> list[list[list[str]]]:
    """Every pipe table in a markdown text, as rows of cells (header kept,
    the --- separator dropped)."""
    tables: list[list[list[str]]] = []
    cur: list[list[str]] = []
    for line in text.splitlines():
        s = line.strip()
        if s.startswith("|") and s.endswith("|"):
            cells = [c.strip() for c in s[1:-1].split("|")]
            if all(re.fullmatch(r":?-{3,}:?", c) for c in cells):
                continue
            cur.append(cells)
        elif cur:
            tables.append(cur)
            cur = []
    if cur:
        tables.append(cur)
    return tables


def section(text: str, heading: str) -> str:
    """The body of a `## heading` section (up to the next `## `)."""
    m = re.search(rf"^## {re.escape(heading)}.*?$", text, re.M)
    if not m:
        return ""
    rest = text[m.end():]
    n = re.search(r"^## ", rest, re.M)
    return rest[: n.start()] if n else rest


def strip_md(s: str) -> str:
    s = re.sub(r"\*\*(.+?)\*\*", r"\1", s)
    s = re.sub(r"`([^`]*)`", r"\1", s)
    s = re.sub(r"\[([^\]]+)\]\([^)]*\)", r"\1", s)
    return s.strip()


# --------------------------------------------------------------------------
# data: docs


def read_coverage() -> dict:
    text = (ROOT / "docs/coverage.md").read_text(encoding="utf-8")
    out: dict = {"measured_on": None, "measured": {}, "areas": [], "systems": [], "pace": [], "log": []}
    m = re.search(r"measured on\s+(\d{4}-\d{2}-\d{2})", text)
    if m:
        out["measured_on"] = m.group(1)

    for table in md_tables(text):
        head = [strip_md(c).lower() for c in table[0]]
        rows = table[1:]
        if head[:2] == ["what", "count"]:
            for what, count in (r[:2] for r in rows):
                w = strip_md(what).lower()
                if w.startswith("functions in the program"):
                    out["measured"]["functions"] = num(count)
                elif w.startswith("functions covered, all sources"):
                    out["measured"]["cited"] = num(strip_md(count).split("(")[0])
                elif w.startswith("merged prs"):
                    out["measured"]["recent_prs"] = num(count)
                elif w.startswith("functions newly cited"):
                    out["measured"]["recent_new"] = num(count.split("(")[0])
        elif head[:4] == ["date", "change", "functions newly cited", "covered after"]:
            # The change log after the baseline: each mapping PR adds a row
            # with the covered count after it.
            for r in rows:
                d = re.match(r"\d{4}-\d{2}-\d{2}", strip_md(r[0]))
                n = re.match(r"([\d,]+)", strip_md(r[3]))
                if d and n:
                    out["log"].append({"date": d.group(0), "cited": num(n.group(1))})
        elif head[:4] == ["group", "functions", "covered", "share"]:
            for r in rows:
                name = strip_md(r[0])
                short = name.split("(")[0].strip()
                detail = name[len(short):].strip(" ()")
                out["areas"].append(
                    {"area": short, "detail": detail, "functions": num(r[1]), "cited": num(r[2])}
                )
        elif head[:2] == ["system", "rating"]:
            for r in rows:
                rating = strip_md(r[1]).lower()
                first = re.split(r"[\s,;:(]", rating)[0]
                # Every rating starts with its word; anything else is a
                # table edit to fix, never silently counted as missing.
                if first not in ("ported", "partial", "missing"):
                    raise SystemExit(
                        f"docs/coverage.md, Gameplay systems: rating of {strip_md(r[0])!r} must start with "
                        f"ported, partial or missing (got {strip_md(r[1])!r})"
                    )
                status = first
                out["systems"].append(
                    {
                        "system": strip_md(r[0]),
                        "status": status,
                        "parked": "parked" in rating,
                        "queue_cell": strip_md(r[3]) if len(r) > 3 and head[3:4] == ["port queue"] else "",
                    }
                )
        elif head and head[0].startswith("week starting"):
            for r in rows:
                week = re.match(r"\d{4}-\d{2}-\d{2}", r[0])
                if week:
                    out["pace"].append(
                        {
                            "week": week.group(0),
                            "partial": "(" in r[0],
                            "prs": num(r[1]),
                            "new_cited": num(r[2]),
                            "new_gameplay": num(r[3]),
                        }
                    )
    newest_figures(out, text)
    return out


def newest_figures(cov: dict, text: str) -> None:
    """Keep the headline figures current without a full re-measure: the
    covered count is the newest of the "Measured" table, the change log's
    last "Covered after", and the area table (re-measured with its own
    date). Mapping PRs update those as they merge."""
    meas = cov["measured"]
    cands = []
    if cov["measured_on"] and meas.get("cited"):
        cands.append((cov["measured_on"], meas["cited"], "measured table"))
    if cov["log"]:
        last = max(cov["log"], key=lambda r: r["date"])
        cands.append((last["date"], last["cited"], "change log"))
    m = re.search(r"re-measured\s+(\d{4}-\d{2}-\d{2})", section(text, "Split by area"))
    if m and cov["areas"]:
        cands.append((m.group(1), sum(a["cited"] for a in cov["areas"]), "area table"))
    if not cands:
        return
    date, cited, source = max(cands, key=lambda c: (c[0], c[1]))
    meas["cited"] = cited
    cov["measured_on"] = date
    cov["cited_source"] = source


def refs_in(cell: str) -> tuple[list[int], list[str]]:
    prs = [int(n) for n in re.findall(r"#(\d+)", cell)]
    branches = re.findall(r"\bclaude/[A-Za-z0-9._-]+[A-Za-z0-9]", cell)
    return prs, branches


def read_port_queue(merged: set[int], branches: set[str]) -> dict:
    """The ranked port queue (docs/fidelity/GAPS.md): which items are done.
    An item counts as done when its "Today" cell starts with Done or
    Ported, or when every pull request (`#123`) and branch (`claude/x`)
    named in its "Open PR" cell has merged on main, so the figure rises as
    porting PRs merge, before anyone edits the row. A rank listed on
    several rows is done when any of them is."""
    text = (ROOT / "docs/fidelity/GAPS.md").read_text(encoding="utf-8")
    body = section(text, "Ranked port queue")
    done: dict[int, bool] = {}
    by_prs: dict[int, bool] = {}
    for table in md_tables(body):
        head = [strip_md(c).lower() for c in table[0]]
        if head[:2] != ["rank", "what"] or "today" not in head:
            continue
        i_pr = head.index("open pr") if "open pr" in head else None
        i_today = head.index("today")
        for r in table[1:]:
            if len(r) <= i_today or not re.fullmatch(r"\d+", strip_md(r[0])):
                continue
            rank = int(strip_md(r[0]))
            today = strip_md(r[i_today]).lower()
            by_doc = bool(re.match(r"(done|ported)\b", today))
            # A cell that qualifies its PRs ("#997 (blasts only)") covers
            # only part of the item: only the row's own Done counts then.
            cell = r[i_pr] if i_pr is not None else ""
            prs, brs = refs_in(cell)
            whole = i_pr is not None and "(" not in cell
            via_prs = whole and bool(prs or brs) and all(n in merged for n in prs) and all(b in branches for b in brs)
            done[rank] = done.get(rank, False) or by_doc or via_prs
            by_prs[rank] = by_prs.get(rank, False) or (via_prs and not by_doc)
    m = re.search(r"\*\*Merged since [^*]+\*\*:(.*?)(?:\n\n|$)", body, re.S)
    merged_extra = len(re.findall(r"#\d+", m.group(1))) if m else 0
    return {
        "total": len(done),
        "done": sum(1 for v in done.values() if v),
        "done_by_prs": sum(1 for k, v in done.items() if v and by_prs[k]),
        "merged_extra": merged_extra,
        "ranks": {k: v for k, v in sorted(done.items())},
    }


def apply_queue_to_systems(cov: dict, pq: dict, merged: set[int], branches: set[str]) -> None:
    """Recount the systems' ratings from what has merged. Each system's
    "Port queue" cell in docs/coverage.md lists the queue ranks and pull
    requests that stand between it and ported. When all of them are done
    or merged, a partial or missing system counts as ported; when some
    are, a missing one counts as partial. A system rated ported by hand
    whose cell still has open steps shows as partial (the site never says
    ported with steps open); a system with an empty cell keeps its hand
    rating."""
    for s in cov["systems"]:
        cell = s.pop("queue_cell", "")
        ranks = [int(n) for n in re.findall(r"(?<![#\d])(\d+)(?![\d])", re.sub(r"#\d+|claude/\S+", "", cell))]
        prs, brs = refs_in(cell)
        unknown = [k for k in ranks if k not in pq["ranks"]]
        if unknown:
            raise SystemExit(f"docs/coverage.md, Gameplay systems: {s['system']!r} names port-queue rank(s) {unknown} that GAPS.md does not have")
        steps = [pq["ranks"][k] for k in ranks] + [n in merged for n in prs] + [b in branches for b in brs]
        s["hand_status"] = s["status"]
        s["queue"] = {"done": sum(steps), "total": len(steps)}
        if not steps or s["parked"]:
            continue
        if all(steps) and s["status"] in ("partial", "missing"):
            s["status"] = "ported"
        elif not all(steps) and s["status"] == "ported":
            s["status"] = "partial"
        elif any(steps) and s["status"] == "missing":
            s["status"] = "partial"


def read_gaps() -> dict:
    text = (ROOT / "docs/fidelity/GAPS.md").read_text(encoding="utf-8")
    pri = Counter()
    summary = section(text, "Summary, by priority")
    for table in md_tables(summary):
        for r in table[1:]:
            if len(r) >= 4 and re.fullmatch(r"P\d", r[3].strip()):
                pri[r[3].strip()] += 1
    inv = section(text, "Still invented")
    head = re.search(r"^## Still invented\b(.*)$", text, re.M)
    dates = re.findall(r"\d{4}-\d{2}-\d{2}", head.group(1)) if head else []
    groups: "OrderedDict[str, int]" = OrderedDict()
    current = "Other"
    for line in inv.splitlines():
        # A group starts at a bold lead-in (`**Cameras**`, `**Helicopter
        # delivery (#1363, ...)**:`); "Replaced ..." paragraphs list what
        # left the list and start none.
        h = re.match(r"\*\*(.+?)\*\*", line.strip())
        if h:
            name = h.group(1).strip()
            # Each dated lead-in ("Replaced on 2026-12-14") is a refresh.
            dates += re.findall(r"\d{4}-\d{2}-\d{2}", name)
            if not re.match(r"(found )?replaced\b", name, re.I):
                current = re.sub(r"\s*\(.*?\)\s*", " ", name).strip(" :") or "Other"
            continue
        # A bullet in parentheses is a note, not a stand-in.
        if line.startswith("- ") and not line[2:].lstrip().startswith("("):
            groups[current] = groups.get(current, 0) + 1
    return {
        "open_gaps": sum(pri.values()),
        "by_priority": dict(sorted(pri.items())),
        "still_invented": sum(groups.values()),
        "still_invented_on": max(dates) if dates else None,
        "invented_groups": [{"group": g, "count": c} for g, c in groups.items()],
    }


def read_contracts() -> dict:
    data = tomllib.loads((ROOT / "docs/contracts-status.toml").read_text(encoding="utf-8"))
    order = ["playable", "playable-with-gaps", "not-yet", "unknown"]
    c = Counter(x.get("status", "unknown") for x in data.get("contract", []))
    return {
        "updated": data.get("updated"),
        "total": sum(c.values()),
        "by_status": {k: c.get(k, 0) for k in order},
    }


def read_autoplay() -> dict | None:
    """The autoplay sweep's results (docs/autoplay-results.toml): each pass
    with its counts, taken from its [[result]] rows where it has any, else
    from its own totals."""
    path = ROOT / "docs/autoplay-results.toml"
    if not path.exists():
        return None
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    rows = data.get("result", [])
    passes = []
    for p in data.get("pass", []):
        mine = [r for r in rows if r.get("pass") == p.get("name")]
        total = int(p.get("contracts", 0))
        if mine:
            passed = sum(1 for r in mine if r.get("result") == "pass")
            failed = sum(1 for r in mine if r.get("result") == "fail")
        else:
            passed, failed = int(p.get("passed", 0)), int(p.get("failed", 0))
        passes.append(
            {
                "name": p.get("name", ""),
                "build": p.get("build", ""),
                "state": p.get("state", ""),
                "total": total,
                "passed": passed,
                "failed": failed,
                "pending": max(0, total - passed - failed),
                "results": sorted(
                    (
                        {"id": r.get("id", ""), "result": r.get("result", ""), "reason": r.get("reason", "")}
                        for r in mine
                    ),
                    key=lambda r: (r["result"] != "fail", r["id"]),
                ),
            }
        )
    if not passes:
        return None
    return {"updated": data.get("updated"), "passes": passes}


NIGHTLY_LABEL = "nightly-summary"
NIGHTLY_OPEN = "<!-- nightly-summary-data"


def parse_nightly(body: str) -> dict | None:
    """The data block of the nightly results issue (written by
    `m2-nightly summary`, crates/m2-nightly/src/summary.rs)."""
    i = body.find(NIGHTLY_OPEN)
    if i < 0:
        return None
    rest = body[i + len(NIGHTLY_OPEN):]
    j = rest.find("-->")
    if j < 0:
        return None
    try:
        data = json.loads(rest[:j])
    except ValueError:
        return None
    nights = sorted(data.get("nights", []), key=lambda n: n.get("night", ""))
    if not nights:
        return None
    return {"nights": nights, "first_pass": data.get("first_pass", {})}


def read_nightly(repo_url: str, local: str | None = None) -> dict | None:
    """The nightly autoplay's results, from its public results issue (or a
    saved copy of its body with --nightly-body). Best effort: without it
    the overview falls back to docs/autoplay-results.toml."""
    import os
    import urllib.request

    if local:
        got = parse_nightly(Path(local).read_text(encoding="utf-8"))
        if got:
            got["issue_url"] = ""
        return got
    m = re.match(r"https://github\.com/([^/]+/[^/]+)", repo_url)
    if not m:
        return None
    req = urllib.request.Request(
        f"https://api.github.com/repos/{m.group(1)}/issues?labels={NIGHTLY_LABEL}&state=all&per_page=10",
        headers={"Accept": "application/vnd.github+json", "User-Agent": "progress-site-build"},
    )
    tok = os.environ.get("GITHUB_TOKEN")
    if tok:
        req.add_header("Authorization", f"Bearer {tok}")
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            issues = json.load(r)
    except Exception as e:  # noqa: BLE001 - optional figure
        print(f"nightly results skipped: {e}", file=sys.stderr)
        return None
    for issue in sorted(issues, key=lambda i: i.get("number", 0)):
        got = parse_nightly(issue.get("body") or "")
        if got:
            got["issue_url"] = issue.get("html_url", "")
            return got
    return None


def add_site_nights(nightly: dict | None) -> dict | None:
    """The nights kept in site/nights.json (tools/progress-site/add_night.py)
    on top of the older ones in the results issue. A date in both is taken
    from the file. First completions are carried on from the issue's."""
    path = SITE_SRC / "nights.json"
    if not path.exists():
        return nightly
    kept = json.loads(path.read_text(encoding="utf-8"))["nights"]
    if not kept:
        return nightly
    base = nightly or {"nights": [], "first_pass": {}, "issue_url": ""}
    dates = {n["date"] for n in kept}
    nights = sorted([n for n in base["nights"] if n.get("date") not in dates] + kept, key=lambda n: n["date"])
    first = dict(base["first_pass"])
    for n in kept:
        for c in n["pass"]:
            first[c] = min(first.get(c, n["date"]), n["date"])
    return {**base, "nights": nights, "first_pass": first}


def read_roadmap() -> dict | None:
    path = SITE_SRC / "roadmap.toml"
    return tomllib.loads(path.read_text(encoding="utf-8")) if path.exists() else None


def nightly_milestones(nightly: dict | None) -> list[dict]:
    """A milestone for each night a story contract was first completed by
    the autoplayer (the first recorded night is the baseline, not news)."""
    if not nightly:
        return []
    first_night = nightly["nights"][0].get("date", "")
    by_date: dict[str, list[str]] = {}
    for cid, d in nightly["first_pass"].items():
        if d and d > first_night:
            by_date.setdefault(d, []).append(cid)
    out = []
    for d, ids in by_date.items():
        ids.sort()
        names = ", ".join(ids[:-1]) + " and " + ids[-1] if len(ids) > 1 else ids[0]
        out.append(
            {
                "date": d,
                "title": f"The autoplayer completes {names} for the first time"
                if len(ids) < 4
                else f"The autoplayer completes {len(ids)} contracts for the first time",
                "detail": (names + ". " if len(ids) >= 4 else "")
                + "From the nightly autoplay run (a test bot, not a playtest).",
                "auto": True,
            }
        )
    return out


def read_milestones() -> list[dict]:
    path = SITE_SRC / "milestones.toml"
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    ms = data.get("milestone", [])
    return sorted(ms, key=lambda m: m["date"], reverse=True)


def read_coverage_history(current: dict) -> list[dict]:
    rows = []
    path = SITE_SRC / "coverage-history.csv"
    if path.exists():
        with path.open(encoding="utf-8") as f:
            for r in csv.DictReader(f):
                rows.append(
                    {
                        "date": r["date"],
                        "functions": int(r["functions"]),
                        "cited": int(r["cited"]),
                        "gameplay_cited": int(r["gameplay_cited"]),
                    }
                )
    # The latest docs/coverage.md always counts, even if nobody added its
    # row to the CSV yet.
    meas = current["measured"]
    if current["measured_on"] and not any(r["date"] == current["measured_on"] for r in rows):
        gp = next((a["cited"] for a in current["areas"] if a["area"].lower() == "gameplay"), 0)
        rows.append(
            {
                "date": current["measured_on"],
                "functions": meas.get("functions", 0),
                "cited": meas.get("cited", 0),
                "gameplay_cited": gp,
            }
        )
    return sorted(rows, key=lambda r: r["date"])


def read_links() -> dict:
    path = SITE_SRC / "links.toml"
    if not path.exists():
        return {}
    return {k: v for k, v in tomllib.loads(path.read_text(encoding="utf-8")).items() if isinstance(v, str) and v}


def read_github(repo_url: str) -> dict:
    """Stars, watchers and forks from the GitHub API. Best effort: the site
    builds without them (offline, or rate-limited)."""
    import os
    import urllib.request

    m = re.match(r"https://github\.com/([^/]+/[^/]+)", repo_url)
    if not m:
        return {}
    req = urllib.request.Request(f"https://api.github.com/repos/{m.group(1)}", headers={"Accept": "application/vnd.github+json", "User-Agent": "progress-site-build"})
    tok = os.environ.get("GITHUB_TOKEN")
    if tok:
        req.add_header("Authorization", f"Bearer {tok}")
    try:
        with urllib.request.urlopen(req, timeout=15) as r:
            j = json.load(r)
        return {"stars": j.get("stargazers_count", 0), "watchers": j.get("subscribers_count", 0), "forks": j.get("forks_count", 0)}
    except Exception as e:  # noqa: BLE001 - optional figure
        print(f"GitHub counts skipped: {e}", file=sys.stderr)
        return {}


# --------------------------------------------------------------------------
# data: git history


def read_history() -> dict:
    # Merged PRs: merge commits on main's first-parent line.
    merges = []
    merged_branches: set[str] = set()
    for line in git("log", "--first-parent", "--merges", "--format=%ad\t%s", "--date=short").splitlines():
        d, _, subj = line.partition("\t")
        m = re.match(r"Merge pull request #(\d+)(?: from [^/\s]+/(\S+))?", subj)
        if m:
            merges.append((dt.date.fromisoformat(d), int(m.group(1))))
            if m.group(2):
                merged_branches.add(m.group(2))

    # Commits: count, and the share made with an AI agent (author or a
    # Co-Authored-By trailer naming Claude). No names leave this function.
    commits = []
    raw = git("log", "--no-merges", "--format=%x1e%ad%x1f%an%x1f%b", "--date=short")
    for rec in raw.split("\x1e")[1:]:
        d, an, body = (rec.split("\x1f") + ["", ""])[:3]
        ai = an.strip() == "Claude" or bool(re.search(r"^Co-Authored-By:\s*Claude", body, re.M | re.I))
        commits.append((dt.date.fromisoformat(d.strip()), ai))

    first = min([c[0] for c in commits] + [m[0] for m in merges])
    today = dt.date.today()
    weeks = []
    w = monday(first)
    while w <= today:
        weeks.append(w)
        w += dt.timedelta(days=7)

    prs_week = Counter(monday(d) for d, _ in merges)
    com_week = Counter(monday(d) for d, _ in commits)
    ai_week = Counter(monday(d) for d, ai in commits if ai)

    # Weekly snapshots: the last commit on main before each week ended.
    snaps = []
    for w in weeks:
        end = w + dt.timedelta(days=7)
        sha = git("rev-list", "-1", "--first-parent", f"--before={end.isoformat()}T00:00:00Z", "HEAD").strip()
        if not sha:
            continue
        snaps.append((w, sha))

    series = []
    for w, sha in snaps:
        addrs = set()
        try:
            out = git("grep", "-ohIE", ADDR_RE, sha, "--", ".", ":!Cargo.lock")
            addrs = {a.lower() for a in out.split()}
        except subprocess.CalledProcessError:
            pass
        rust_lines = 0
        try:
            out = git("grep", "-c", "", sha, "--", "*.rs")
            rust_lines = sum(int(l.rsplit(":", 1)[1]) for l in out.splitlines() if ":" in l)
        except subprocess.CalledProcessError:
            pass
        crates = 0
        try:
            out = git("ls-tree", "--name-only", f"{sha}:crates")
            crates = len([l for l in out.splitlines() if l.strip()])
        except subprocess.CalledProcessError:
            pass
        series.append(
            {
                "week": w.isoformat(),
                "prs": prs_week.get(w, 0),
                "commits": com_week.get(w, 0),
                "ai_commits": ai_week.get(w, 0),
                "addresses_in_repo": len(addrs),
                "rust_lines": rust_lines,
                "crates": crates,
            }
        )

    # Where the work went in the last 28 days: changed files per crate.
    since = (today - dt.timedelta(days=28)).isoformat()
    area = Counter()
    out = git("log", "--no-merges", f"--since={since}", "--name-only", "--format=")
    for path in out.splitlines():
        p = path.strip()
        if not p:
            continue
        parts = p.split("/")
        if parts[0] == "crates" and len(parts) > 1:
            area[parts[1]] += 1
        elif parts[0] in ("docs", "symbols", "tools", ".github", "site", "android", "xtask"):
            area[parts[0] + "/"] += 1
        else:
            area["other"] += 1

    return {
        "first_commit": first.isoformat(),
        "merged_prs": len(merges),
        "merged_numbers": sorted({n for _, n in merges}),
        "merged_branches": sorted(merged_branches),
        "commits": len(commits),
        "ai_share": (sum(1 for _, a in commits if a) / len(commits)) if commits else 0.0,
        "weeks": series,
        "recent_areas": [{"area": k, "files": v} for k, v in area.most_common(12)],
        "head": git("rev-parse", "--short=8", "HEAD").strip(),
    }


# --------------------------------------------------------------------------
# charts (inline SVG, no scripts)


def bar_chart(values: list[tuple[str, int]], title: str, *, height=180, hatch_last=False, unit="", max_labels=8) -> str:
    if not values:
        return ""
    W, H, padl, padb, padt = 640, height, 44, 26, 12
    n = len(values)
    vmax = max(v for _, v in values) or 1
    step = (W - padl - 8) / n
    bw = max(2.0, step * 0.72)
    ticks = nice_ticks(vmax)
    top = ticks[-1]
    parts = [f'<svg viewBox="0 0 {W} {H}" role="img" aria-label="{esc(title)}" class="chart">']
    for t in ticks:
        y = padt + (H - padt - padb) * (1 - t / top)
        parts.append(f'<line x1="{padl}" x2="{W-4}" y1="{y:.1f}" y2="{y:.1f}" class="grid"/>')
        parts.append(f'<text x="{padl-6}" y="{y+4:.1f}" class="axis" text-anchor="end">{fmt(t)}</text>')
    label_every = max(1, -(-n // max_labels))
    for i, (lab, v) in enumerate(values):
        x = padl + i * step + (step - bw) / 2
        h = (H - padt - padb) * (v / top)
        y = H - padb - h
        cls = "bar hatch" if hatch_last and i == n - 1 else "bar"
        parts.append(
            f'<rect x="{x:.1f}" y="{y:.1f}" width="{bw:.1f}" height="{h:.1f}" class="{cls}">'
            f"<title>{esc(lab)}: {fmt(v)}{unit}</title></rect>"
        )
        if i % label_every == 0 or i == n - 1:
            parts.append(
                f'<text x="{x+bw/2:.1f}" y="{H-8}" class="axis" text-anchor="middle">{esc(short_date(lab))}</text>'
            )
    parts.append("</svg>")
    return "".join(parts)


def line_chart(values: list[tuple[str, int]], title: str, *, height=200) -> str:
    if len(values) < 2:
        return ""
    W, H, padl, padb, padt = 640, height, 52, 26, 14
    n = len(values)
    vmax = max(v for _, v in values) or 1
    ticks = nice_ticks(vmax)
    top = ticks[-1]
    xs = [padl + (W - padl - 12) * i / (n - 1) for i in range(n)]
    ys = [padt + (H - padt - padb) * (1 - v / top) for _, v in values]
    parts = [f'<svg viewBox="0 0 {W} {H}" role="img" aria-label="{esc(title)}" class="chart">']
    for t in ticks:
        y = padt + (H - padt - padb) * (1 - t / top)
        parts.append(f'<line x1="{padl}" x2="{W-4}" y1="{y:.1f}" y2="{y:.1f}" class="grid"/>')
        parts.append(f'<text x="{padl-6}" y="{y+4:.1f}" class="axis" text-anchor="end">{fmt(t)}</text>')
    area = f"M{xs[0]:.1f},{H-padb} " + " ".join(f"L{x:.1f},{y:.1f}" for x, y in zip(xs, ys)) + f" L{xs[-1]:.1f},{H-padb} Z"
    parts.append(f'<path d="{area}" class="area"/>')
    parts.append('<polyline points="' + " ".join(f"{x:.1f},{y:.1f}" for x, y in zip(xs, ys)) + '" class="line"/>')
    label_every = max(1, n // 8)
    for i, ((lab, v), x, y) in enumerate(zip(values, xs, ys)):
        parts.append(f'<circle cx="{x:.1f}" cy="{y:.1f}" r="6" class="hit"><title>{esc(lab)}: {fmt(v)}</title></circle>')
        if i % label_every == 0 or i == n - 1:
            anchor = "end" if i == n - 1 else ("start" if i == 0 else "middle")
            parts.append(f'<text x="{x:.1f}" y="{H-8}" class="axis" text-anchor="{anchor}">{esc(short_date(lab))}</text>')
    parts.append(f'<circle cx="{xs[-1]:.1f}" cy="{ys[-1]:.1f}" r="3.5" class="dot"/>')
    parts.append("</svg>")
    return "".join(parts)


def nice_ticks(vmax: float) -> list[int]:
    import math

    if vmax <= 0:
        return [0, 1]
    raw = vmax / 4
    mag = 10 ** int(math.floor(math.log10(raw)))
    for m in (1, 2, 2.5, 5, 10):
        step = m * mag
        if step >= raw:
            break
    step = max(1, int(step))
    top = int(math.ceil(vmax / step) * step)
    return list(range(0, top + 1, step))


def short_date(s: str) -> str:
    try:
        d = dt.date.fromisoformat(s)
        return d.strftime("%b %-d")
    except ValueError:
        return s


# --------------------------------------------------------------------------
# tiny markdown renderer (for docs/CONTRIBUTING-RE.md)


def render_md(text: str, repo_url: str, doc_dir: str) -> str:
    def link(target: str) -> str:
        if re.match(r"https?://", target) or target.startswith("#"):
            return target
        base = f"{repo_url}/blob/main/"
        path, _, frag = target.partition("#")
        parts = []
        for p in (doc_dir + "/" + path).split("/"):
            if p == "..":
                if parts:
                    parts.pop()
            elif p and p != ".":
                parts.append(p)
        return base + "/".join(parts) + (f"#{frag}" if frag else "")

    def inline(s: str) -> str:
        codes: list[str] = []

        def keep(m):
            codes.append(f"<code>{esc(m.group(1))}</code>")
            return f"\x00{len(codes)-1}\x00"

        s = re.sub(r"`([^`]+)`", keep, s)
        s = esc(s)
        s = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", s)
        s = re.sub(r"(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?!\w)", r"<em>\1</em>", s)
        s = re.sub(
            r"\[([^\]]+)\]\(([^)\s]+)\)",
            lambda m: f'<a href="{esc(link(html.unescape(m.group(2))))}">{m.group(1)}</a>',
            s,
        )
        s = re.sub(r"\x00(\d+)\x00", lambda m: codes[int(m.group(1))], s)
        return s

    out: list[str] = []
    lines = text.splitlines()
    i = 0
    para: list[str] = []

    def flush():
        if para:
            out.append("<p>" + inline(" ".join(para)) + "</p>")
            para.clear()

    while i < len(lines):
        line = lines[i]
        s = line.strip()
        if s.startswith("```"):
            flush()
            j = i + 1
            buf = []
            while j < len(lines) and not lines[j].strip().startswith("```"):
                buf.append(lines[j])
                j += 1
            out.append("<pre><code>" + esc("\n".join(buf)) + "</code></pre>")
            i = j + 1
            continue
        h = re.match(r"(#{1,4})\s+(.*)", s)
        if h:
            flush()
            lvl = min(4, len(h.group(1)) + 1)
            text_h = h.group(2)
            slug = re.sub(r"[^a-z0-9]+", "-", strip_md(text_h).lower()).strip("-")
            out.append(f'<h{lvl} id="{slug}">{inline(text_h)}</h{lvl}>')
            i += 1
            continue
        if s.startswith("|") and s.endswith("|"):
            flush()
            rows = []
            while i < len(lines) and lines[i].strip().startswith("|"):
                rows.append(lines[i].strip())
                i += 1
            cells = [[c.strip() for c in r[1:-1].split("|")] for r in rows]
            cells = [r for r in cells if not all(re.fullmatch(r":?-{3,}:?", c) for c in r)]
            t = ['<div class="table-wrap"><table>']
            t.append("<thead><tr>" + "".join(f"<th>{inline(c)}</th>" for c in cells[0]) + "</tr></thead><tbody>")
            for r in cells[1:]:
                t.append("<tr>" + "".join(f"<td>{inline(c)}</td>" for c in r) + "</tr>")
            t.append("</tbody></table></div>")
            out.append("".join(t))
            continue
        if re.match(r"[-*]\s+", s):
            flush()
            items: list[str] = []
            while i < len(lines) and (re.match(r"\s*[-*]\s+", lines[i]) or (lines[i].startswith("  ") and lines[i].strip())):
                if re.match(r"\s*[-*]\s+", lines[i]):
                    items.append(re.sub(r"\s*[-*]\s+", "", lines[i], count=1))
                else:
                    items[-1] += " " + lines[i].strip()
                i += 1
            out.append("<ul>" + "".join(f"<li>{inline(x)}</li>" for x in items) + "</ul>")
            continue
        if not s:
            flush()
            i += 1
            continue
        para.append(s)
        i += 1
    flush()
    return "\n".join(out)


# --------------------------------------------------------------------------
# pages

NAV = [
    ("index.html", "Overview"),
    ("systems.html", "Systems"),
    ("timeline.html", "Timeline"),
    ("join.html", "Join"),
    ("contribute.html", "Help out"),
]


def page(name: str, title: str, body: str, ctx: dict) -> str:
    nav = "".join(
        f'<a href="{href}"{" aria-current=\"page\"" if href == name else ""}>{label}</a>' for href, label in NAV
    )
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{esc(title)} · Mercs 2 Rust port progress</title>
<meta name="description" content="Progress of an independent Rust recreation of Mercenaries 2: World in Flames. Figures only.">
<link rel="stylesheet" href="style.css">
<link rel="icon" href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'%3E%3Crect width='16' height='16' fill='%23e0782a'/%3E%3Cpath d='M3 12V4l5 5 5-5v8' stroke='%23181a14' stroke-width='2' fill='none'/%3E%3C/svg%3E">
</head>
<body>
<header class="top">
  <div class="wrap top-in">
    <a class="brand" href="index.html"><span class="mark">M2</span><span>Rust port<small>field report</small></span></a>
    <nav>{nav}</nav>
  </div>
</header>
<main class="wrap">
{body}
</main>
<footer class="wrap foot">
  <p>Built {esc(ctx['built'])} from <a href="{esc(ctx['repo_url'])}/commit/{esc(ctx['head'])}"><code>{esc(ctx['head'])}</code></a>.
  Every figure comes from docs and git history on <code>main</code>; the generator is
  <a href="{esc(ctx['repo_url'])}/blob/main/tools/progress-site/build.py">tools/progress-site/build.py</a>.
  This site hosts no game code, game files or downloads. You need your own copy of the game to play the Beta.
  Mercenaries 2: World in Flames is a trademark of its owners; this is an unaffiliated fan project.</p>
</footer>
</body>
</html>
"""


def stat(label: str, value: str, sub: str = "", tone: str = "") -> str:
    return (
        f'<div class="stat {tone}"><div class="stat-label">{esc(label)}</div>'
        f'<div class="stat-value">{value}</div>'
        + (f'<div class="stat-sub">{sub}</div>' if sub else "")
        + "</div>"
    )


def meter(cited: int, total: int) -> str:
    share = cited / total if total else 0
    return (
        f'<div class="meter" role="img" aria-label="{share:.0%}"><span style="width:{share*100:.2f}%"></span></div>'
    )


STATUS_LABEL = {
    "ported": "Ported",
    "partial": "Partial",
    "missing": "Missing",
    "playable": "Playable",
    "playable-with-gaps": "Plays, with gaps",
    "not-yet": "Not yet",
    "unknown": "No result yet",
}


AUTOPLAY_DISCLAIMER = """<p class="disclaimer"><b>Automated testing, not playtests.</b> These results come from the
    autoplayer, the project's test bot. It is started straight in each contract, and may skip ahead where it gets
    stuck. It isn't given the timed races and wagers, which people have to play. A contract it didn't complete may be the autoplayer's own limit (it can't do everything a player can), not a bug
    in the game.</p>"""


def nightly_stat(d: dict) -> str:
    ny = d.get("nightly")
    if not ny:
        return ""
    e = ny["nights"][-1]
    ever = len(ny["first_pass"])
    when = dt.date.fromisoformat(e["date"]).strftime("%b %-d")
    return stat(
        "Contracts completed",
        f"{fmt(e['passed'])}<span class='of'> / {fmt(e['played'])}</span>",
        f"by the autoplayer (a test bot) on the night of {esc(when)}; {fmt(ever)} of the game's "
        f"{fmt(d['contracts']['total'])} completed at least once",
        "ok",
    )


def nightly_card(d: dict) -> str:
    ny = d.get("nightly")
    if not ny:
        return ""
    e = ny["nights"][-1]
    stopped = e.get("aborted", 0)
    counts = [
        ("playable", "Completed", e["passed"]),
        ("not-yet", "Not completed", e["failed"]),
        ("playable-with-gaps", "Stopped when the window closed", stopped),
        ("unknown", "Not reached that night", max(0, e["listed"] - e["played"])),
    ]
    bar = "".join(
        f'<span class="seg seg-{k}" style="flex:{v}" title="{esc(label)}: {v}"></span>' for k, label, v in counts if v
    )
    legend = "".join(f'<li><i class="sw seg-{k}"></i>{esc(label)} <b>{v}</b></li>' for k, label, v in counts if v)
    firsts = {c for c, day in ny["first_pass"].items() if day == e["date"]}
    rows = "".join(
        f'<li><i class="sw seg-playable"></i><code>{esc(c)}</code> Completed'
        + (" <b>(first time)</b>" if c in firsts else "")
        + "</li>"
        for c in e.get("pass", [])
    ) + "".join(
        f'<li><i class="sw seg-not-yet"></i><code>{esc(c)}</code> Not completed'
        + (f": {esc(', '.join(k))}" if k else "")
        + "</li>"
        for c, k in sorted(e.get("fail", {}).items())
    )
    detail = (
        f'<details class="runs"><summary>Each contract ({len(e.get("pass", [])) + len(e.get("fail", {}))})</summary>'
        f"<ul>{rows}</ul></details>"
        if rows
        else ""
    )
    first_line = ""
    if firsts:
        first_line = (
            '<p class="news"><b>New last night:</b> the autoplayer completed '
            + ", ".join(f"<code>{esc(c)}</code>" for c in sorted(firsts))
            + " for the first time.</p>"
        )
    when = dt.date.fromisoformat(e["date"]).strftime("%B %-d, %Y")
    link = f' <a href="{esc(ny["issue_url"])}">Older nights</a>.' if ny.get("issue_url") else ""
    return f"""
<section class="card">
  <h2>Story contracts: nightly autoplay</h2>
  {AUTOPLAY_DISCLAIMER}
  {first_line}
  <h3 class="pass">Night of {esc(when)} <span>{fmt(e['passed'])} of {fmt(e['played'])} played contracts completed
  &middot; {fmt(d['contracts']['total'])} in the game &middot; build <code>{esc(e['head'][:8])}</code></span></h3>
  <div class="stack">{bar}</div><ul class="legend">{legend}</ul>{detail}
  <p class="note">{fmt(len(ny['first_pass']))} of the game's {fmt(d['contracts']['total'])} contracts completed at
  least once. Results come from <code>site/nights.json</code>; nights up to December 18, 2026 come from the old
  nightly's results issue.{link}</p>
</section>"""


def build_index(d: dict) -> str:
    cov, hist, gaps, con = d["coverage"], d["history"], d["gaps"], d["contracts"]
    meas = cov["measured"]
    total, cited = meas.get("functions", 0), meas.get("cited", 0)
    gp = next((a for a in cov["areas"] if a["area"].lower() == "gameplay"), None)
    port_areas = [a for a in cov["areas"] if a["area"].lower() in ("gameplay", "engine", "audio")]
    port_total = sum(a["functions"] for a in port_areas)
    port_cited = sum(a["cited"] for a in port_areas)
    sys_c = Counter(s["status"] for s in cov["systems"])
    pq = d["port_queue"]
    weeks = hist["weeks"]
    last4 = sum(w["prs"] for w in weeks[-4:])

    hero = f"""
<section class="hero">
  <p class="eyebrow">Mercenaries 2: World in Flames · independent Rust recreation</p>
  <h1>Rebuilding the Beta from what the original program actually does.</h1>
  <p class="lede">The Beta is a native Rust game that reads your own installed copy of the game's data.
  Its behavior is traced from the Xbox 360 program and reimplemented, not byte-matched: progress here
  is how much of that program has been <em>mapped</em> (cited by the port's code, docs and pull requests)
  and how many of the game's systems run on the original's rules.</p>
</section>"""

    news = ""
    if d["milestones"]:
        m = d["milestones"][0]
        when = dt.date.fromisoformat(m["date"]).strftime("%b %-d")
        news = (
            f'<p class="news"><b>Latest, {esc(when)}:</b> {esc(m["title"])}.'
            + (f' {esc(m["detail"])}' if m.get("detail") else "")
            + ' <a href="timeline.html">Timeline</a></p>'
        )
    stats = news + '<section class="stats">' + "".join(
        [
            stat(
                "Functions mapped",
                fmt(cited),
                f"of {fmt(total)} functions in the program ({cited/total:.1%})" if total else "",
                "accent",
            ),
            stat(
                "Game code mapped",
                f"{port_cited/port_total:.0%}" if port_total else "–",
                f"{fmt(port_cited)} of {fmt(port_total)} gameplay, engine and audio functions",
            ),
            stat(
                "Gameplay range",
                f"{gp['cited']/gp['functions']:.0%}" if gp else "–",
                f"{fmt(gp['cited'])} of {fmt(gp['functions'])} functions" if gp else "",
            ),
            stat(
                "Systems ported",
                f"{sys_c.get('ported',0)}<span class='of'> / {len(cov['systems'])}</span>",
                f"{sys_c.get('partial',0)} partial, {sys_c.get('missing',0)} missing. "
                f"Port queue: {pq['done']} of {pq['total']} items done"
                + (f" ({pq['done_by_prs']} by merged PRs)" if pq["done_by_prs"] else ""),
            ),
            stat("Merged pull requests", fmt(hist["merged_prs"]), f"{fmt(last4)} in the last four weeks"),
            stat(
                "Still invented",
                fmt(gaps["still_invented"]),
                f"stand-ins waiting for the original's rule ({esc(gaps['still_invented_on'] or '')})",
                "warn",
            ),
        ]
    ) + nightly_stat(d) + "</section>"

    # coverage trend
    ch = d["coverage_history"]
    if len(ch) >= 2:
        trend = line_chart([(r["date"], r["cited"]) for r in ch], "Functions mapped over time")
        trend_note = "Each point is a full re-measure against the Ghidra function list (docs/coverage.md)."
    else:
        trend = line_chart([(w["week"], w["addresses_in_repo"]) for w in weeks], "Addresses cited in the repo")
        trend_note = (
            "Distinct 0x82/0x83 program addresses cited in the repository's files at the end of each week, "
            "counted from git history. Full function re-measures (which also count pull-request bodies) "
            f"start on {esc(cov['measured_on'] or '')} and will replace this line as they accumulate."
        )

    pace = cov["pace"]
    pace_chart = bar_chart(
        [(p["week"], p["new_cited"]) for p in pace], "Functions newly cited per week", hatch_last=bool(pace and pace[-1]["partial"])
    )
    prs_chart = bar_chart([(w["week"], w["prs"]) for w in weeks], "Merged pull requests per week", hatch_last=True)

    areas_rows = []
    for a in cov["areas"]:
        replaced = a["area"].lower() in ("havok", "other middleware", "system")
        areas_rows.append(
            f"""<div class="area-row{' dim' if replaced else ''}">
  <div class="area-name">{esc(a['area'])}<small>{esc(a['detail'])}</small></div>
  {meter(a['cited'], a['functions'])}
  <div class="area-num">{fmt(a['cited'])} / {fmt(a['functions'])}<small>{(a['cited']/a['functions'] if a['functions'] else 0):.0%}</small></div>
</div>"""
        )

    con_bits = "".join(
        f'<span class="seg seg-{k}" style="flex:{v}" title="{esc(STATUS_LABEL[k])}: {v}"></span>'
        for k, v in con["by_status"].items()
        if v
    )
    con_legend = "".join(
        f'<li><i class="sw seg-{k}"></i>{esc(STATUS_LABEL[k])} <b>{v}</b></li>' for k, v in con["by_status"].items()
    )

    auto = d.get("autoplay")
    ny = d.get("nightly")
    if ny:
        # The nightly card (full width, under the figures) replaces the
        # hand-kept sweep file; this slot shows the nights' trend.
        auto = None
    if ny:
        con_card = f"""
    <h2>Contracts completed per night</h2>
    {bar_chart([(n["date"], n["passed"]) for n in ny["nights"]], "Contracts completed per night", max_labels=6)}
    <p class="note">Story contracts the autoplayer (a test bot) completed in each nightly run, of the
    {fmt(ny["nights"][-1]["listed"])} it is given. Early nights played only part of the list. Since December 26, 2026
    dying fails a contract, and since December 28 the bot gets up to three tries, so counts across those dates can't
    be compared.</p>"""
    elif auto:
        AUTO_LABEL = {"pass": "Completed", "fail": "Not completed", "pending": "Not run yet"}
        AUTO_SEG = {"pass": "playable", "fail": "not-yet", "pending": "unknown"}
        lines = []
        for i, p in enumerate(auto["passes"]):
            counts = {"pass": p["passed"], "fail": p["failed"], "pending": p["pending"]}
            bar = "".join(
                f'<span class="seg seg-{AUTO_SEG[k]}" style="flex:{v}" title="{esc(AUTO_LABEL[k])}: {v}"></span>'
                for k, v in counts.items()
                if v
            )
            legend = "".join(
                f'<li><i class="sw seg-{AUTO_SEG[k]}"></i>{esc(AUTO_LABEL[k])} <b>{v}</b></li>'
                for k, v in counts.items()
                if v or k != "pending"
            )
            meta = [f"{p['total']} contracts"]
            if p["build"]:
                meta.append(f"build <code>{esc(p['build'])}</code>")
            if p["state"] == "running":
                meta.append("in progress")
            rows = "".join(
                f'<li><i class="sw seg-{AUTO_SEG.get(r["result"], "unknown")}"></i><code>{esc(r["id"])}</code> '
                f"{esc(AUTO_LABEL.get(r['result'], r['result']))}"
                + (f": {esc(r['reason'])}" if r["reason"] else "")
                + "</li>"
                for r in p["results"]
            )
            detail = (
                f'<details class="runs"><summary>Each contract ({len(p["results"])})</summary><ul>{rows}</ul></details>'
                if rows
                else ""
            )
            lines.append(
                f'<h3 class="pass">{esc(p["name"])} <span>{" &middot; ".join(meta)}</span></h3>'
                f'<div class="stack{" slim" if i else ""}">{bar}</div><ul class="legend">{legend}</ul>{detail}'
            )
        con_card = f"""
    <h2>Story contracts: autoplay sweep</h2>
    <p class="disclaimer"><b>Automated testing, not playtests.</b> These results come from the autoplayer, the
    project's test player, playing every contract by itself on the dev machine. A contract it didn't complete may
    be the autoplayer's own fault (it can't do everything a player can), not a bug in the game.</p>
    {''.join(lines)}
    <p class="note">From <code>docs/autoplay-results.toml</code> (updated {esc(auto['updated'] or '')}); this card
    refreshes on its own as results land. Hand-checked statuses: <code>docs/contracts-status.toml</code>.</p>"""
    else:
        con_card = f"""
    <h2>Story contracts</h2>
    <div class="stack">{con_bits}</div>
    <ul class="legend">{con_legend}</ul>
    <p class="note">{con['total']} contracts, from <code>docs/contracts-status.toml</code> (updated {esc(con['updated'] or '')}).
    Nothing is marked playable without a recorded run: nightly autoplay, a check run or a playtest.</p>"""

    body = (
        hero
        + stats
        + nightly_card(d)
        + f"""
<section class="grid2">
  <article class="card">
    <h2>Mapping over time</h2>
    {trend}
    <p class="note">{trend_note}</p>
  </article>
  <article class="card">
    <h2>Pull requests merged per week</h2>
    {prs_chart}
    <p class="note">Merge commits on <code>main</code>. The striped bar is the week in progress.</p>
  </article>
</section>

<section class="card">
  <h2>What's left, by area</h2>
  <p class="note">Functions in the 360 program split by the library each address range belongs to.
  Greyed rows are libraries the port <strong>replaces</strong> rather than translates (Rapier for Havok,
  wgpu for D3D, its own Flash renderer for Scaleform, mlua for the Lua VM), so they are not expected to fill up.</p>
  <div class="areas">{''.join(areas_rows)}</div>
</section>

<section class="grid2">
  <article class="card">
    <h2>Newly mapped functions per week</h2>
    {pace_chart}
    <p class="note">Functions first cited by that week's merged pull requests (docs/coverage.md, "Pace").</p>
  </article>
  <article class="card">{con_card}
  </article>
</section>
"""
        + follow_card(d)
    )
    return body


def follow_card(d: dict) -> str:
    gh, links, repo = d["github"], d["links"], d["repo_url"]
    counts = ""
    if gh:
        counts = (
            '<div class="follow-counts">'
            + "".join(
                f'<div><b>{fmt(v)}</b><span>{esc(k)}</span></div>'
                for k, v in (("stars", gh["stars"]), ("watching", gh["watchers"]), ("forks", gh["forks"]))
            )
            + "</div>"
        )
    btns = [
        (f"{repo}/subscription", "Watch on GitHub"),
        (repo, "Star the repository"),
        (f"{repo}/releases", "Play builds (needs your own copy)"),
        ("join.html", "Help build it"),
    ]
    if links.get("trailer"):
        btns.insert(0, (links["trailer"], "Watch the trailer"))
    if links.get("youtube"):
        btns.insert(1 if links.get("trailer") else 0, (links["youtube"], "YouTube channel"))
    b = "".join(f'<a class="btn" href="{esc(u)}">{esc(t)}</a>' for u, t in btns)
    return f"""
<section class="card follow">
  <h2>Follow along</h2>
  {counts}
  <div class="btns">{b}</div>
</section>
"""


def queue_note(s: dict) -> str:
    q = s.get("queue") or {}
    if not q.get("total"):
        return ""
    moved = " · recounted from merges" if s["status"] != s.get("hand_status", s["status"]) else ""
    return f'<span class="sys-q">{q["done"]} of {q["total"]} port-queue steps done{moved}</span>'


def build_systems(d: dict) -> str:
    cov, gaps = d["coverage"], d["gaps"]
    order = {"ported": 0, "partial": 1, "missing": 2}
    systems = sorted(cov["systems"], key=lambda s: (order.get(s["status"], 9), s["system"]))
    tiles = "".join(
        f"""<div class="sys sys-{esc(s['status'])}{' parked' if s['parked'] else ''}">
  <span class="sys-badge">{esc(STATUS_LABEL.get(s['status'], s['status']))}{' · parked' if s['parked'] else ''}</span>
  <span class="sys-name">{esc(s['system'])}</span>{queue_note(s)}
</div>"""
        for s in systems
    )
    pri = gaps["by_priority"]
    pri_rows = "".join(f"<li><b>{esc(k)}</b> {v}</li>" for k, v in pri.items())
    inv = "".join(
        f'<div class="area-row"><div class="area-name">{esc(g["group"])}</div>'
        f'<div class="meter warn"><span style="width:{g["count"]/max(1,max(x["count"] for x in gaps["invented_groups"]))*100:.1f}%"></span></div>'
        f'<div class="area-num">{g["count"]}</div></div>'
        for g in gaps["invented_groups"]
    )
    return f"""
<section class="hero small">
  <p class="eyebrow">Systems</p>
  <h1>Which parts of the game run on the original's rules.</h1>
  <p class="lede"><strong>Ported</strong>: the 360's algorithm is in Rust. <strong>Partial</strong>: it runs, with parts
  invented or still open. <strong>Missing</strong>: no 360-based code yet. None of the three says that a system
  has been seen working in play: playtests still find faults in ported systems. Ratings are the project's own judgement,
  kept in <code>docs/coverage.md</code>, and recounted on every merge: a system moves up on its own once the
  port-queue items and pull requests listed for it have all merged.</p>
</section>
<section class="systems">{tiles}</section>

<section class="grid2">
  <article class="card">
    <h2>Still invented: {gaps['still_invented']}</h2>
    <p class="note">Values and rules that stand in where the original's behavior isn't established yet, one per
    line in <code>docs/fidelity/GAPS.md</code> ({esc(gaps['still_invented_on'] or '')}). Each one shrinks when a
    pull request replaces it with the 360's behavior.</p>
    <div class="areas">{inv}</div>
  </article>
  <article class="card">
    <h2>Open fidelity gaps: {gaps['open_gaps']}</h2>
    <p class="note">Tracked differences from the original (animation, movement, physics, UI, AI), by priority.
    P1 is what players notice first.</p>
    <ul class="legend pri">{pri_rows}</ul>
  </article>
</section>
"""


STEP_LABEL = {"doing": "Under way", "next": "Next", "open": "Not started", "done": "Done"}


def roadmap_card(d: dict) -> str:
    rm = d.get("roadmap")
    if not rm:
        return ""
    rows = "".join(
        f"""<li class="step-{esc(s['state'])}"><span class="sys-badge">{esc(STEP_LABEL[s['state']])}</span>
  <div><strong>{esc(s['title'])}</strong><p>{esc(s['detail'])}</p></div></li>"""
        for s in rm["step"]
    )
    later = "; ".join(esc(x["title"]) for x in rm.get("later", []))
    when = dt.date.fromisoformat(rm["updated"]).strftime("%B %-d, %Y")
    return f"""<section class="card">
  <h2>What's left until 1.0</h2>
  <p class="note">{esc(rm['goal'])}</p>
  <ol class="todo">{rows}</ol>
  <p class="note">{f'Later: {later}. ' if later else ''}As of {esc(when)}.</p>
</section>"""


def build_timeline(d: dict) -> str:
    hist = d["history"]
    weeks = hist["weeks"]
    items = "".join(
        f"""<li>
  <time datetime="{esc(m['date'])}">{esc(dt.date.fromisoformat(m['date']).strftime('%b %-d, %Y'))}</time>
  <div><strong>{esc(m['title'])}</strong>{f'<p>{esc(m["detail"])}</p>' if m.get('detail') else ''}
  {f'<a class="pr" href="{esc(d["repo_url"])}/pull/{int(m["pr"])}">#{int(m["pr"])}</a>' if m.get('pr') else ''}</div>
</li>"""
        for m in d["milestones"]
    )
    rust = line_chart([(w["week"], w["rust_lines"]) for w in weeks], "Lines of Rust")
    commits = bar_chart([(w["week"], w["commits"]) for w in weeks], "Commits per week", hatch_last=True)
    areas = hist["recent_areas"]
    amax = max((a["files"] for a in areas), default=1)
    area_rows = "".join(
        f'<div class="area-row"><div class="area-name"><code>{esc(a["area"])}</code></div>'
        f'<div class="meter"><span style="width:{a["files"]/amax*100:.1f}%"></span></div>'
        f'<div class="area-num">{fmt(a["files"])}</div></div>'
        for a in areas
    )
    return f"""
<section class="hero small">
  <p class="eyebrow">Timeline</p>
  <h1>Milestones since {esc(dt.date.fromisoformat(hist['first_commit']).strftime('%B %Y'))}.</h1>
  <p class="lede">{fmt(hist['merged_prs'])} pull requests and {fmt(hist['commits'])} commits so far.
  {hist['ai_share']:.0%} of commits were written with an AI coding agent; every one goes through a pull request
  and automated tests before it merges.</p>
</section>
{roadmap_card(d)}
<section class="grid2">
  <article class="card">
    <h2>Lines of Rust</h2>
    {rust}
    <p class="note">All <code>.rs</code> files on <code>main</code> at the end of each week.</p>
  </article>
  <article class="card">
    <h2>Commits per week</h2>
    {commits}
    <p class="note">Non-merge commits on <code>main</code>.</p>
  </article>
</section>
<section class="card">
  <h2>Where the work went (last 28 days)</h2>
  <p class="note">Files changed per crate or folder.</p>
  <div class="areas">{area_rows}</div>
</section>
<section class="card">
  <h2>Milestones</h2>
  <ol class="timeline">{items}</ol>
</section>
"""


def build_join(d: dict) -> str:
    repo = d["repo_url"]
    site = d["site_url"]
    prompt = (
        f"Read {site}/agents.md and set yourself up to contribute to the "
        "Mercenaries 2 Rust port."
    )

    def code(text: str, label: str) -> str:
        return (
            f'<div class="code"><div class="code-head"><span>{esc(label)}</span>'
            f'<button type="button" class="copy" data-copy>Copy</button></div>'
            f"<pre><code>{esc(text)}</code></pre></div>"
        )

    steps = [
        ("You", "Paste the prompt", "Give your agent the line above, in the folder where you keep code."),
        ("Agent", "Reads the rules", "It reads agents.md, asks what you have (the PC game, Ghidra, a GitHub account) and picks the path that fits."),
        ("Agent", "Builds the Beta", "It clones the repository, runs the tests and starts the game against your own install."),
        ("Agent", "Picks one gap", "A partial system, a still-invented value or an open issue, and says on the issue that it's taking it."),
        ("Both", "Measure, change, measure", "One outcome per pull request, both numbers reported, and a provenance tag on everything. A maintainer reviews it and runs the in-game check."),
    ]
    step_html = "".join(
        f'<li><span class="who who-{esc(w.lower())}">{esc(w)}</span><strong>{esc(t)}</strong><p>{esc(b)}</p></li>'
        for w, t, b in steps
    )
    tools = [
        ("cargo test -p &lt;crate&gt;", "Runs the tests that pin each established behavior. Over a thousand across the workspace."),
        ("cargo clippy … -D warnings · cargo fmt --check", "The same lint and format gates CI runs on every pull request."),
        ("cargo xtask symbols", "Validates the symbol tables in <code>symbols/</code> after a finding is added."),
        ("m2-alpha --…-check flags", "Offscreen runs of the game that print PASS or FAIL, used as a pull request's pass condition."),
        ("```game-check block", "The pass condition written in the pull-request body; a maintainer runs it on real hardware."),
        ("Function finding issue", "An address, a proposed name, the behavior in your own words and the evidence. No Rust needed."),
    ]
    tool_html = "".join(f"<tr><td><code>{t}</code></td><td>{b}</td></tr>" for t, b in tools)
    accept = [
        ("Function finding (issue)", "Address, behavior in your own words, evidence, confidence", "A maintainer, then it lands in symbols and module docs with credit"),
        ("Docs and tooling", "Accurate, sourced, no game content", "Review and CI"),
        ("Rust that doesn't change play", "Tests, fmt, Clippy, provenance tags", "Review and CI"),
        ("Rust that changes play", "All of the above, plus a written pass condition before the check runs", "Review, CI and an in-game check on a maintainer's machine"),
    ]
    accept_html = "".join(f"<tr><td><strong>{esc(a)}</strong></td><td>{esc(b)}</td><td>{esc(c)}</td></tr>" for a, b, c in accept)
    do = [
        "Trace what the original code does, then write it in your own Rust",
        "Measure before and after, and report both",
        "Tag every behavior: from the 360 code, from samples, from footage, or invented",
        "Keep one outcome per pull request, on its own branch from main",
        "Say on the issue when you take it, and when you drop it",
        "Write install paths as &lt;install dir&gt;",
    ]
    dont = [
        "Post or commit game files, extracted assets or executable bytes",
        "Paste decompiler or disassembler output, or screenshots of it",
        "Copy code, shaders or assets from other projects",
        "Present a guess as verified",
        "Stack pull requests on top of each other",
        "Put your name, user name or machine name in logs",
    ]
    faq = [
        ("Do I need the game?", "To build and play the Beta, yes: your own PC copy, installed. It reads every file from your install at run time and the repository holds none. Mapping findings need your own copy of the Xbox 360 version and Ghidra instead."),
        ("Is anyone paid?", "No. It's a fan project."),
        ("How am I credited?", "In the pull request and the git history. Findings name who sent them in the pull request that uses them."),
        ("What licence is the code under?", "MIT or Apache-2.0, your choice. It covers the repository's original code only; the game's data stays its owners'."),
        ("Can I post addresses and names?", "Yes. Addresses, names, signatures, offsets and constants are metadata, and that's what the project records. What you can't post is the code itself, decompiled or not."),
        ("Why doesn't my fork's pull request run the in-game check?", "Checks run the game on the maintainers' own machine, and code from forks never runs there unreviewed. A maintainer runs it after reading the change."),
        ("How do I stop?", "Just stop. If you said you were taking an issue, say you're dropping it so someone else can pick it up."),
    ]
    faq_html = "".join(f"<details><summary>{esc(q)}</summary><p>{esc(a)}</p></details>" for q, a in faq)
    clone = (
        f"git clone {repo}.git\n"
        "cd Mercenaries-2-Decompilation\n"
        "claude    # then paste the prompt above"
    )
    other = (
        f"git clone {repo}.git\n"
        "cd Mercenaries-2-Decompilation\n"
        "# start your agent here and give it the prompt above,\n"
        f"# or point it at {site}/agents.md"
    )
    by_hand = (
        f"git clone {repo}.git\n"
        "cd Mercenaries-2-Decompilation\n"
        "cargo test -p m2-math\n"
        'cargo run --release -p m2-alpha -- --install "<install dir>"'
    )
    return f"""
<section class="hero">
  <p class="eyebrow">Join</p>
  <h1>Point your agent at the port.</h1>
  <p class="lede">Most of the Beta is written by AI coding agents through pull requests. Paste one line into yours
  and it reads the rules, builds the game and picks a gap. You stay in the loop for the review.</p>
  {code(prompt, "Paste this into your agent")}
  <p class="jump"><a href="#need">What you need</a> · <a href="#steps">Five steps</a> · <a href="#connect">Start your agent</a>
  · <a href="#tools">What your agent uses</a> · <a href="#accept">How work is accepted</a> · <a href="#rules">Rules</a> · <a href="#faq">Questions</a></p>
</section>

<section class="card" id="need">
  <h2>What you need</h2>
  <ol class="need">
    <li><strong>Your own copy of the game, for PC, installed.</strong> The Beta reads its data from your install at run time.
    Nothing from the game is in the repository or on this site.</li>
    <li><strong>Rust, on Windows or Linux.</strong> The toolchain is pinned in the repository and installs itself through rustup.
    Only Windows has published downloads. Linux builds from source, is linted and tested in CI, and has been played on one laptop.
    Android (arm64 with Vulkan) is an app you build yourself, following
    <a href="{repo}/blob/main/android/README.md">its guide</a>; CI does not build it.</li>
    <li><strong>For mapping work: Ghidra and your own copy of the Xbox 360 version.</strong> Optional. That's where the
    original behavior is traced from. Findings need no Rust.</li>
    <li><strong>An AI coding agent and a GitHub account.</strong> Any agent that can run a shell and git works.</li>
  </ol>
</section>

<section class="card" id="steps">
  <h2>Five steps</h2>
  <ol class="steps">{step_html}</ol>
</section>

<section class="card" id="connect">
  <h2>Start your agent</h2>
  <div class="codes">
    {code(clone, "Claude Code")}
    {code(other, "Any other coding agent")}
    {code(by_hand, "No agent: build it yourself")}
  </div>
  <p class="note">The agent works under your GitHub account, so its pull requests are yours. Read them before you mark them ready.</p>
</section>

<section class="card" id="tools">
  <h2>What your agent uses</h2>
  <div class="table-wrap"><table><thead><tr><th>Tool</th><th>What it's for</th></tr></thead><tbody>{tool_html}</tbody></table></div>
</section>

<section class="card" id="accept">
  <h2>How work is accepted</h2>
  <div class="table-wrap"><table><thead><tr><th>Kind</th><th>Needs</th><th>Checked by</th></tr></thead><tbody>{accept_html}</tbody></table></div>
  <p class="note">Pull requests stay draft until reviewed. One measurable outcome each; no stacking. A test
  bot plays 41 of the 52 contracts on the newest <code>main</code> each night, so regressions surface the next morning.</p>
</section>

<section class="card" id="rules">
  <h2>The rules</h2>
  <div class="grid2 rules">
    <div><h3 class="do">Do</h3><ul class="check">{"".join(f"<li>{x}</li>" for x in do)}</ul></div>
    <div><h3 class="dont">Don't</h3><ul class="cross">{"".join(f"<li>{x}</li>" for x in dont)}</ul></div>
  </div>
</section>

<section class="card faq" id="faq">
  <h2>Questions</h2>
  {faq_html}
  <p class="note">Not affiliated with or endorsed by Electronic Arts or Pandemic Studios. <a href="index.html">Back to the progress report</a>.</p>
</section>

<script>
document.querySelectorAll("[data-copy]").forEach(function (b) {{
  b.addEventListener("click", function () {{
    var t = b.closest(".code").querySelector("code").innerText;
    function done(ok) {{ b.textContent = ok ? "Copied" : "Select and copy"; setTimeout(function () {{ b.textContent = "Copy"; }}, 1600); }}
    if (navigator.clipboard) navigator.clipboard.writeText(t).then(function () {{ done(true); }}, function () {{ done(false); }});
    else done(false);
  }});
}});
</script>
"""


def build_contribute(d: dict) -> str:
    repo = d["repo_url"]
    path = ROOT / "docs/CONTRIBUTING-RE.md"
    if path.exists():
        guide = render_md(path.read_text(encoding="utf-8"), repo, "docs")
        guide_src = f'<p class="note">Rendered from <a href="{esc(repo)}/blob/main/docs/CONTRIBUTING-RE.md">docs/CONTRIBUTING-RE.md</a>.</p>'
    else:
        guide = (
            "<h2>Helping finish the port</h2><p>The contributor guide for function findings is being written. "
            f'Until it lands, see the <a href="{esc(repo)}#contributing">Contributing section of the README</a> '
            f'and <a href="{esc(repo)}/blob/main/docs/coverage.md">docs/coverage.md</a> for where the open work is.</p>'
        )
        guide_src = ""
    agents = f"""
<section class="card agents">
  <h2>Using an AI agent?</h2>
  <p>The <a href="join.html">Join page</a> has the one-line prompt that sets your agent up, and
  <a href="agents.md">agents.md</a> is what it reads.</p>
</section>"""
    return f"""
<section class="hero small">
  <p class="eyebrow">Contribute</p>
  <h1>Help replace the guesses. No Rust needed.</h1>
  <p class="lede">Mapping is done; the port still invents some values. A good finding is the
  original's rule for one of them, or a footage measurement, and how you know. The
  <a href="systems.html">systems page</a> shows where the gaps are.</p>
</section>
{agents}
<section class="card prose">
{guide}
{guide_src}
</section>
"""


# --------------------------------------------------------------------------


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "_site"))
    ap.add_argument("--repo-url", default=DEFAULT_REPO_URL)
    ap.add_argument("--site-url", default=DEFAULT_SITE_URL)
    ap.add_argument("--nightly-body", help="a saved body of the nightly results issue (offline builds)")
    args = ap.parse_args()
    out = Path(args.out)

    coverage = read_coverage()
    hist = read_history()
    data = {
        "built": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
        "repo_url": args.repo_url.rstrip("/"),
        "site_url": args.site_url.rstrip("/"),
        "head": hist["head"],
        "coverage": coverage,
        "coverage_history": read_coverage_history(coverage),
        "gaps": read_gaps(),
        "contracts": read_contracts(),
        "autoplay": read_autoplay(),
        "port_queue": read_port_queue(set(hist["merged_numbers"]), set(hist["merged_branches"])),
        "history": hist,
        "nightly": add_site_nights(read_nightly(args.repo_url, args.nightly_body)),
        "roadmap": read_roadmap(),
        "links": read_links(),
        "github": read_github(args.repo_url),
    }
    hand = read_milestones()
    # A night's news already written up by hand isn't repeated.
    said = " ".join(f"{m['date']} {m['title']} {m.get('detail', '')}" for m in hand)
    auto = [
        m
        for m in nightly_milestones(data["nightly"])
        if not all(re.search(rf"{m['date']}.*\b{c}\b", said) for c in re.findall(r"\b[A-Z][a-z]+(?:Con|Job)\d+\b", m["title"] + m["detail"]))
    ]
    data["milestones"] = sorted(hand + auto, key=lambda m: m["date"], reverse=True)
    apply_queue_to_systems(coverage, data["port_queue"], set(hist["merged_numbers"]), set(hist["merged_branches"]))

    if not coverage["measured"].get("functions"):
        print("docs/coverage.md: measured table not found", file=sys.stderr)
        return 1

    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    shutil.copy(SITE_SRC / "style.css", out / "style.css")
    shutil.copy(SITE_SRC / "agents.md", out / "agents.md")
    (out / ".nojekyll").write_text("")
    pages = {
        "index.html": ("Overview", build_index),
        "systems.html": ("Systems", build_systems),
        "timeline.html": ("Timeline", build_timeline),
        "join.html": ("Join", build_join),
        "contribute.html": ("Help out", build_contribute),
    }
    for name, (title, fn) in pages.items():
        (out / name).write_text(page(name, title, fn(data), data), encoding="utf-8")

    (out / "data.json").write_text(json.dumps(data, indent=1, default=str), encoding="utf-8")
    print(f"wrote {len(pages)} pages and data.json to {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
