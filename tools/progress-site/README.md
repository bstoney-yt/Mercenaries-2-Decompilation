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
| Functions mapped, areas, systems, weekly pace | `docs/coverage.md` |
| Mapping over time | `site/coverage-history.csv` (one row per full re-measure); until it has two rows, distinct addresses cited in the repo per week from git |
| Still invented, open gaps | `docs/fidelity/GAPS.md` ("Still invented" bullets, summary table) |
| Story contracts | `docs/contracts-status.toml` |
| Merged PRs, commits, lines of Rust, recent work by crate | `git log` / `git grep` on `main` |
| Milestones | `site/milestones.toml` |
| Stars, watchers, forks | GitHub API at build time (skipped if unreachable) |
| YouTube and trailer links | `site/links.toml` (empty hides them; project channel only) |
| Join page | written in `build.py` (`build_join`); its prompt points agents at `site/agents.md`, published as `/agents.md` |
| Map functions page | `docs/CONTRIBUTING-RE.md`, rendered as is |

**After a coverage re-measure**, update `docs/coverage.md` and add a row to
`site/coverage-history.csv` (date, functions, cited, gameplay cited).

**Rules.** The repo and the site are public. The site shows figures only:
no addresses outside the contributor page, no game text, assets or
screenshots, no decompiler output, no people's names. The workflow refuses
a build with program addresses on the other pages.
