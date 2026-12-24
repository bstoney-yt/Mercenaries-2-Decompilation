# AllCon001 and ChiCon002: why the bot gets stuck (open)

As of 2026-12-23, on main at `2eceef15`. **No shared cause is shown.** No
game code changed. That night's runs ended early after 19.6 minutes of play
(AllCon001) and 21.1 (ChiCon002). Their logs are on the dev VM and were not
read; no game data was used.

## What an early end means

If `result.json` says `stuck`, nothing counted as progress for at least
600 s of play (`longest_gap` in `crates/m2-nightly/src/detect.rs`):
progress is a change in the objective list (a `(n/m)` count included), a
change of contract, a contract accepted or completed, or a marker shown for
the first time. So the last progress was at or before about 576 s
(AllCon001) and 666 s (ChiCon002). Damage to a target, hops and the bot's
goal changes do not count.

The kind has not been checked for these two runs.

## Earlier nights

From the nightly summary issue #1454, which held nights up to 2026-12-18
when read:

A `-` means the summary lists no result for that contract that night.

| night | AllCon001 | ChiCon002 |
|---|---|---|
| 11-27 | panic | - |
| 11-28 | - | stuck |
| 12-02 | panic | - |
| 12-07 | - | fps-cliff, timeout |
| 12-12 | contract-cancelled, fps-cliff | fps-cliff, timeout |
| 12-15 | timeout | stuck |
| 12-16 | timeout | timeout |
| 12-17 | contract-cancelled | timeout |
| 12-18 | timeout | timeout |

## What was ruled out

- **The earlier issues as proof of a shared stall.** #1130 (ChiCon002) and
  #1410 (AllCon001) both say `timeout`: the run was stopped at a 902 s wall
  limit after 981 and 1025 s of play. That is a run cut off, not a lack of
  progress. #1326 (AllCon001) is a different kind: the scripts cancelled
  the contract at 487.3 s.
- **A shared failure history.** Apart from `timeout`, the two have failed
  in different ways (table above).
- **An open draft PR as a known fix.** #1422 (launcher with an empty
  rifle), #1427 (rounds stopped short), #1435 (emplaced gun doing no harm),
  #1437 (tank gunner) and #1471 (anti-air turning down a strike) each name
  other contracts, and none of their game checks plays these two. Their
  changes are general bot code that either contract could reach, so the
  related log lines are asked for below.

Not ruled out: that both stall the same way. The repository holds no
AllCon001 or ChiCon002 script, map or log from these runs, so a headless
test could only replay a guess.

## What is needed

From the night's folder, for each of the two contracts:
`<id>\<id>.err` (whole, about 1-2 MB), `<id>\result.json` and
`<id>\summary.txt`. They stay private; do not commit them.

If only an extract can be sent, run this in the night's folder:

```powershell
foreach ($id in 'AllCon001', 'ChiCon002') {
  Select-String -Path "$id\$id.err" -Pattern '^autoplay', '^mission: marker ', '^mission: she ', '^delivery: ', '^hijack: ', '^pace: ', 'panicked at', 'attempt to ' |
    ForEach-Object Line | Set-Content -Encoding utf8 "$id-extract.txt"
}
```

The extract carries game text (objective and marker names), so it stays
private too.

What answers the question, for each contract:

| line | what it tells |
|---|---|
| `autoplay <t> s: objectives [...]` | the last objective list and when it last changed |
| `mission: marker <kind> on "<name>" (<id>) ...` | what was still marked to destroy, reach or use |
| `autoplay <t> s: <goal>, from [x, y, z]` | the goals after the last progress: one that repeats, or two that alternate |
| `autoplay <t> s: at [...], ...; closest <n> m, ...; <n> hops...` (every 15 s) | where the bot stood, its goal, rounds left, whether it was getting nearer |
| `autoplay tally <t> s:` and `autoplay checks <t> s:` | whether rounds were fired and hit, and why not |
| `no headway`, `stalled`, `passing over`, `nowhere to fire at`, `no round of hers fired`, `struck short` | a way or a shot that is blocked |
| `support turned down for` | the #1471 case |
| `autoplay: contract cancelled (`, `autoplay: she takes Retry` | whether the stall follows a cancel and reload |
| `pace:` | whether slow frames ate the run |

The cause is shared only if both logs show the same one of these after their
last progress, and a headless test then reproduces it.
