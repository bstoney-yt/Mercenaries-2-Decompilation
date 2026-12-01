#!/usr/bin/env python3
"""Build the public progress site from committed docs and git history.

Usage: python tools/progress-site/build.py [--out _site] [--repo-url URL]

Figures only. Every number on the site comes from a file on `main` or from
`git log`: docs/coverage.md, docs/fidelity/GAPS.md,
docs/contracts-status.toml, docs/CONTRIBUTING-RE.md, site/milestones.toml,
site/coverage-history.csv and the merge commits. The site never shows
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
    out: dict = {"measured_on": None, "measured": {}, "areas": [], "systems": [], "pace": []}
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
                status = "missing" if rating.startswith("missing") else rating.split()[0]
                out["systems"].append(
                    {
                        "system": strip_md(r[0]),
                        "status": status,
                        "parked": "parked" in rating,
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
    return out


def read_gaps() -> dict:
    text = (ROOT / "docs/fidelity/GAPS.md").read_text(encoding="utf-8")
    pri = Counter()
    summary = section(text, "Summary, by priority")
    for table in md_tables(summary):
        for r in table[1:]:
            if len(r) >= 4 and re.fullmatch(r"P\d", r[3].strip()):
                pri[r[3].strip()] += 1
    inv = section(text, "Still invented")
    dated = re.search(r"## Still invented \((\d{4}-\d{2}-\d{2})\)", text)
    groups: "OrderedDict[str, int]" = OrderedDict()
    current = "Other"
    for line in inv.splitlines():
        h = re.fullmatch(r"\*\*(.+?)\*\*\s*", line.strip())
        if h and not h.group(1).lower().startswith("replaced"):
            current = h.group(1)
            continue
        if line.startswith("- "):
            groups[current] = groups.get(current, 0) + 1
    return {
        "open_gaps": sum(pri.values()),
        "by_priority": dict(sorted(pri.items())),
        "still_invented": sum(groups.values()),
        "still_invented_on": dated.group(1) if dated else None,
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


# --------------------------------------------------------------------------
# data: git history


def read_history() -> dict:
    # Merged PRs: merge commits on main's first-parent line.
    merges = []
    for line in git("log", "--first-parent", "--merges", "--format=%ad\t%s", "--date=short").splitlines():
        d, _, subj = line.partition("\t")
        m = re.match(r"Merge pull request #(\d+)", subj)
        if m:
            merges.append((dt.date.fromisoformat(d), int(m.group(1))))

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
        "commits": len(commits),
        "ai_share": (sum(1 for _, a in commits if a) / len(commits)) if commits else 0.0,
        "weeks": series,
        "recent_areas": [{"area": k, "files": v} for k, v in area.most_common(12)],
        "head": git("rev-parse", "--short=8", "HEAD").strip(),
    }


# --------------------------------------------------------------------------
# charts (inline SVG, no scripts)


def bar_chart(values: list[tuple[str, int]], title: str, *, height=180, hatch_last=False, unit="") -> str:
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
    label_every = max(1, n // 8)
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
    ("contribute.html", "Contribute"),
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


def build_index(d: dict) -> str:
    cov, hist, gaps, con = d["coverage"], d["history"], d["gaps"], d["contracts"]
    meas = cov["measured"]
    total, cited = meas.get("functions", 0), meas.get("cited", 0)
    gp = next((a for a in cov["areas"] if a["area"].lower() == "gameplay"), None)
    port_areas = [a for a in cov["areas"] if a["area"].lower() in ("gameplay", "engine", "audio")]
    port_total = sum(a["functions"] for a in port_areas)
    port_cited = sum(a["cited"] for a in port_areas)
    sys_c = Counter(s["status"] for s in cov["systems"])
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

    stats = '<section class="stats">' + "".join(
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
                f"{sys_c.get('partial',0)} partial, {sys_c.get('missing',0)} missing",
            ),
            stat("Merged pull requests", fmt(hist["merged_prs"]), f"{fmt(last4)} in the last four weeks"),
            stat(
                "Still invented",
                fmt(gaps["still_invented"]),
                f"stand-ins waiting for the original's rule ({esc(gaps['still_invented_on'] or '')})",
                "warn",
            ),
        ]
    ) + "</section>"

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

    body = (
        hero
        + stats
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
  <article class="card">
    <h2>Story contracts</h2>
    <div class="stack">{con_bits}</div>
    <ul class="legend">{con_legend}</ul>
    <p class="note">{con['total']} contracts, from <code>docs/contracts-status.toml</code> (updated {esc(con['updated'] or '')}).
    Nothing is marked playable without a recorded run: nightly autoplay, a check run or a playtest.</p>
  </article>
</section>
"""
    )
    return body


def build_systems(d: dict) -> str:
    cov, gaps = d["coverage"], d["gaps"]
    order = {"ported": 0, "partial": 1, "missing": 2}
    systems = sorted(cov["systems"], key=lambda s: (order.get(s["status"], 9), s["system"]))
    tiles = "".join(
        f"""<div class="sys sys-{esc(s['status'])}{' parked' if s['parked'] else ''}">
  <span class="sys-badge">{esc(STATUS_LABEL.get(s['status'], s['status']))}{' · parked' if s['parked'] else ''}</span>
  <span class="sys-name">{esc(s['system'])}</span>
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
  invented or still open. <strong>Missing</strong>: no 360-based code yet. Ratings are the project's own judgement,
  kept in <code>docs/coverage.md</code>.</p>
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
  {hist['ai_share']:.0%} of commits were written with an AI coding agent; every one goes through a pull request,
  continuous integration and, for gameplay changes, an in-game check before it merges.</p>
</section>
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


def build_contribute(d: dict) -> str:
    repo = d["repo_url"]
    path = ROOT / "docs/CONTRIBUTING-RE.md"
    if path.exists():
        guide = render_md(path.read_text(encoding="utf-8"), repo, "docs")
        guide_src = f'<p class="note">Rendered from <a href="{esc(repo)}/blob/main/docs/CONTRIBUTING-RE.md">docs/CONTRIBUTING-RE.md</a>.</p>'
    else:
        guide = (
            "<h2>Helping map the 360 program</h2><p>The contributor guide for function findings is being written. "
            f'Until it lands, see the <a href="{esc(repo)}#contributing">Contributing section of the README</a> '
            f'and <a href="{esc(repo)}/blob/main/docs/coverage.md">docs/coverage.md</a> for where the open work is.</p>'
        )
        guide_src = ""
    agents = f"""
<section class="card agents">
  <h2>For AI agents</h2>
  <p>Most of the port is written by AI coding agents working through pull requests. If you point your own agent at
  this repository, give it these instructions first:</p>
  <ol>
    <li>Read <a href="{esc(repo)}/blob/main/docs/conventions.md">docs/conventions.md</a> (binding) and the ground
    rules below. Never commit game files, extracted assets, executable bytes, decompiler output or Ghidra databases;
    commit only original Rust and symbol metadata (addresses, names, signatures, notes).</li>
    <li>Work on a new <code>claude/&lt;topic&gt;</code> or feature branch from <code>origin/main</code>; one measurable
    outcome per pull request. Measure before, change, measure again, and report both.</li>
    <li>Tag every behavior's provenance in the module docs: <em>from the 360 code</em>, <em>from samples</em> (game data),
    <em>from footage</em>, or <em>invented</em>. Never present a guess as verified. New stand-ins go on the
    "Still invented" list in <code>docs/fidelity/GAPS.md</code>.</li>
    <li>Before handing off: <code>cargo fmt --check</code>, Clippy with warnings denied, and the affected crates' tests.
    Gameplay changes state a written pass condition in the pull-request body before their in-game check runs.</li>
    <li>Function findings without code go in a
    <a href="{esc(repo)}/issues/new?template=function-finding.yml">function finding</a> issue, in your own words.</li>
  </ol>
</section>"""
    return f"""
<section class="hero small">
  <p class="eyebrow">Contribute</p>
  <h1>Help map the program. No Rust needed.</h1>
  <p class="lede">A good finding is an address, what the function does, and how you know. The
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
    args = ap.parse_args()
    out = Path(args.out)

    coverage = read_coverage()
    hist = read_history()
    data = {
        "built": dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
        "repo_url": args.repo_url.rstrip("/"),
        "head": hist["head"],
        "coverage": coverage,
        "coverage_history": read_coverage_history(coverage),
        "gaps": read_gaps(),
        "contracts": read_contracts(),
        "history": hist,
        "milestones": read_milestones(),
    }

    if not coverage["measured"].get("functions"):
        print("docs/coverage.md: measured table not found", file=sys.stderr)
        return 1

    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    shutil.copy(SITE_SRC / "style.css", out / "style.css")
    (out / ".nojekyll").write_text("")
    pages = {
        "index.html": ("Overview", build_index),
        "systems.html": ("Systems", build_systems),
        "timeline.html": ("Timeline", build_timeline),
        "contribute.html": ("Contribute", build_contribute),
    }
    for name, (title, fn) in pages.items():
        (out / name).write_text(page(name, title, fn(data), data), encoding="utf-8")

    (out / "data.json").write_text(json.dumps(data, indent=1, default=str), encoding="utf-8")
    print(f"wrote {len(pages)} pages and data.json to {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
