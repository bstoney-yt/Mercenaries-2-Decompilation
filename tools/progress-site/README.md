# Progress site

`build.py` turns committed docs and git history into the public progress
site, published to GitHub Pages by `.github/workflows/pages.yml` on every
push to `main` that touches `docs/`, `site/` or this folder, and once a day.

```
python tools/progress-site/build.py --out _site
```

Python 3.11+, standard library only. Open `_site/index.html` in a browser.

| Figure | Source |
|---|---|
| Functions mapped | `docs/coverage.md`: the newest of the "Measured" table, the change log's last "Covered after", and the area table's re-measure (each dated) |
| Areas, systems ported, weekly pace | `docs/coverage.md` (systems: the "Gameplay systems" ratings, recounted from merges: a system whose "Port queue" ranks are all done and PRs all merged shows as ported; a rating is never lowered) |
| Port queue done | `docs/fidelity/GAPS.md` "Ranked port queue": rows whose "Today" starts with Done or Ported, or whose listed PRs (`#123`) and branches (`claude/x`) have all merged on `main` (a qualified cell such as "#997 (blasts only)" doesn't count); a rank on several rows counts once |
| Mapping over time | `site/coverage-history.csv` (one row per full re-measure); until it has two rows, distinct addresses cited in the repo per week from git |
| Still invented, open gaps | `docs/fidelity/GAPS.md` ("Still invented" bullets, summary table) |
| Story contracts (nightly, from 2026-12-23) | `site/nights.json`, one full night a line, added with `python tools/progress-site/add_night.py --date <date> --build <commit> <report>` |
| What's left until 1.0 | `site/roadmap.toml` |
| Story contracts (nightly, to 2026-12-18) | The public "Nightly autoplay results" issue (label `nightly-summary`), rewritten by `m2-nightly summary` after each night; editing it rebuilds the site. Offline: `--nightly-body <saved body>` |
| Story contracts (fallback) | `docs/autoplay-results.toml` (one-off sweeps), else `docs/contracts-status.toml` |
| Timeline, first completions | Added on their own from the nights' first-completion dates (unless a hand milestone in `site/milestones.toml` already names that contract that day) |
| Merged PRs, commits, lines of Rust, recent work by crate | `git log` / `git grep` on `main` |
| Milestones | `site/milestones.toml` |
| Stars, watchers, forks | GitHub API at build time (skipped if unreachable) |
| YouTube and trailer links | `site/links.toml` (empty hides them; project channel only) |
| Join page | written in `build.py` (`build_join`); its prompt points agents at `site/agents.md`, published as `/agents.md` |
| Help out page | `docs/CONTRIBUTING-RE.md`, rendered as is |

The site rebuilds on every push to `main` and daily, so these follow the
repo with no hand step. **After a coverage re-measure**, update
`docs/coverage.md`; the newest measure is added to the history chart
automatically (a row in `site/coverage-history.csv` keeps it once newer
ones come).

**Rules.** The repo and the site are public. The site shows figures only:
no addresses outside the contributor page, no game text, assets or
screenshots, no decompiler output, no people's names. The workflow refuses
a build with program addresses on the other pages.
