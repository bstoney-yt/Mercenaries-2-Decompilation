# Contract tracker

The launcher's **Contracts** tab shows which of the story's 52 contracts
play through in this build. It is also a public roadmap, so it holds only
our own text: contract ids, a status, a short note, issue numbers and the
date of the evidence. No game text, pictures or 360 data.

The data is `docs/contracts-status.toml`, built into the launcher. The
`m2-tracker` crate reads, checks and updates it.

## Statuses

| status | means | needs |
|---|---|---|
| `playable` | a recorded run completed it with nothing flagged (and no test-shortcut hops) | evidence and a checked date |
| `playable-with-gaps` | it completes, but with hops, flagged faults or known gaps | evidence, a date and a note |
| `not-yet` | a recorded run did not get through it | evidence, a date and a note |
| `unknown` | no recorded result | nothing |

The `evidence` field says where a status came from: `autoplay` (a sweep or a
thread's run), `nightly` (the nightly autoplay runner), `playtest` (someone
played it) or `none`. **Nothing is marked playable without a recorded
result.** `m2-tracker check` refuses the file otherwise, and so does the
launcher's test.

## Updating it

From a nightly autoplay night (`night.json`, see docs/nightly-autoplay.md):

```powershell
cargo run -p m2-tracker -- update --night Z:\mercs2\scratch\nightly\<night>\night.json
cargo run -p m2-tracker -- check
```

`update` applies these rules to each run:

| run | status |
|---|---|
| pass with no hops | `playable` |
| pass with hops | `playable-with-gaps` |
| fail that still completed (for example a frame-time cliff) | `playable-with-gaps` |
| fail that didn't complete | `not-yet` |
| skipped or aborted | left alone |

Each updated entry gets the night's date, its head and a note generated
from the run. Issue numbers are kept. An entry marked `locked = true` (a
playtest's word) and an entry with newer evidence are left alone. Commit
the changed file in a PR like any other.

By hand: edit the entry, set `evidence` and `checked`, write the note in
your own words and list the issue or PR numbers, then run `check`.

## The seed (2026-11-26)

These statuses come from runs recorded before the nightly runner existed:

- the contract sweeps of 2026-11-07 to 2026-11-10;
- the known-bugs issue #698;
- docs/fidelity/GAPS.md.

The nightly will move them on.

- **Playable:** OilCon003. Completed with no hops in the 2026-11-07 sweep; not re-run since.
- **Playable with gaps:**
  - VzaCon001: completes; the test bot is slow at the supply crate.
  - PmcCon001: completes; its hops were not recorded.
  - OilCon020: completes only with a hop; #776 since.
- **Not yet:**
  - AllCon001: completed once, then failed twice.
  - AllCon003: the test bot stalls at the AA guns.
  - ChiCon001, ChiCon003, GurCon002, JetCon001: ended without completing in the 2026-11-09 and 2026-11-10 sweeps.
- **Unknown:** the other 42. PmcCon004, PirCon001 and AllCon002 carry notes from GAPS.md on what they depend on.

## The nightlies of 2026-12-15 to 2026-12-17

The statuses were updated by hand on 2026-12-18. The source was the
night-by-night data in the nightly summary issue #1454, not the nights'
own `night.json` files, which stay on the dev machine and were not
checked. The aim was to keep uncertain cases `unknown`:

| over the three nights | status |
|---|---|
| played all three nights and completed each time | `playable-with-gaps` (the summary has no hop counts, so never `playable`) |
| played all three nights and failed each time | `not-yet` |
| mixed results, or played on fewer than three nights | `unknown` |

The 11 timed races and wagers weren't played on 2026-12-17, but each was
played on 2026-12-15 or 2026-12-16. They fall under the third row: they
stay `unknown`, and their nightly evidence is recorded.

The result is 11 `playable-with-gaps`, 21 `not-yet` and 20 `unknown`.

- **Notes:** each note gives every night's result with its date and, where
  there was one, the contract's seed status. Every contract with a
  nightly result has `evidence = "nightly"`, including those left
  `unknown`. Its `checked` and `head` are from the last night it was
  played.
- **Issues:** each contract's `issues` list holds its open
  `nightly-autoplay` issues as of 2026-12-18 12:50 UTC, including those the
  nightly of 2026-12-18 opened or reopened. Later nightlies open and close
  issues without this file changing.
- **Bot results:** these are a bot's results, not playtests. A failure may
  be the bot's own limit.
- **After this update:** the nightly of 2026-12-18 (build `b88da57460`)
  completed PmcCon004 for the first time. It falls outside the three
  nights used here, so PmcCon004 stays `not-yet`.

### The seed's evidence, kept as recorded

These are the entries that had evidence before the nightly runner
existed. They are the record of 2026-11-26, as the seed above describes:

| contract | status then | evidence | checked |
|---|---|---|---|
| VzaCon001 | `playable-with-gaps` | autoplay | 2026-11-17 |
| PmcCon001 | `playable-with-gaps` | autoplay | 2026-11-18 |
| JetCon001 | `not-yet` | autoplay | 2026-11-10 |
| OilCon003 | `playable` | autoplay | 2026-11-07 |
| OilCon020 | `playable-with-gaps` | autoplay | 2026-11-18 |
| GurCon002 | `not-yet` | autoplay | 2026-11-10 |
| AllCon001 | `not-yet` | autoplay | 2026-11-10 |
| AllCon003 | `not-yet` | autoplay | 2026-11-18 |
| ChiCon001 | `not-yet` | autoplay | 2026-11-10 |
| ChiCon003 | `not-yet` | autoplay | 2026-11-10 |
