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
  limit after 981 and 1025 s of play. A `timeout` is filed only when the
  run was not also `stuck` (`issue_kinds`), so neither shows a stall of
  600 s or more. Neither rules out a shorter one. #1326 (AllCon001) is a
  different kind: the scripts cancelled the contract at 487.3 s.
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
`<id>\summary.txt`. Also the mission script log, `m2-alpha-mission.log`,
described below. They all stay private; do not commit them.

### The mission script log

What the script host keeps in its own log, script callback errors included
(`DangerousBuilding...`, subtitle cue callbacks, the retry load), goes only
to `m2-alpha-mission.log`, not to `<id>.err` (`MissionLink::write` in
`crates/m2-alpha/src/mission.rs`). Without it, a script fault the two share
may not show at all.

The file is written beside the settings file, or beside the executable if
there is none; `<id>.err` names it in its `mission log:` line. Each run
overwrites it, and `m2-nightly` does not copy it into the night's folder, so
the logs of the 2026-12-23 runs are probably gone. Run each contract again
and copy the file straight away, with no other `m2-alpha` from the same
folder running. In an empty folder:

```powershell
$exe = '<path to m2-alpha.exe>'
$install = '<install dir>'
foreach ($id in 'AllCon001', 'ChiCon002') {
  Start-Process -Wait -NoNewWindow $exe -ArgumentList "--install `"$install`" --mission --autoplay --contracts 1 --mission-seconds 1500 --size 640x360 --screenshot $id.ppm --skip-to $id" -RedirectStandardError "$id.err" -RedirectStandardOutput "$id.log"
  Copy-Item '<folder named in mission log:>\m2-alpha-mission.log' "$id-mission.log"
}
```

A rerun is a new run: check that it stalls too before reading it as the
night's. Send its `.err` along with its mission log.

### An extract

If only an extract of `<id>.err` can be sent, run this in the night's folder:

```powershell
foreach ($id in 'AllCon001', 'ChiCon002') {
  Select-String -Path "$id\$id.err" -Pattern '^autoplay', '^accept: ', '^mission', '^scripts: ', '^delivery: ', '^hijack: ', '^pace: ', 'panicked at', 'attempt to ' |
    ForEach-Object Line | Set-Content -Encoding utf8 "$id-extract.txt"
}
```

The extract carries game text (objective and marker names), so it stays
private too. Send the mission script log whole.

What answers the question, for each contract:

| line | what it tells |
|---|---|
| `autoplay <t> s: objectives [...]` | the last objective list and when it last changed |
| `mission: marker <kind> on "<name>" (<id>) ...` | what was still marked to destroy, reach or use |
| `autoplay <t> s: <goal>, from [x, y, z]` | the goals after the last progress: one that repeats, or two that alternate |
| `autoplay <t> s: at [...], ...; closest <n> m, ...; <n> hops...` (every 15 s) | where the bot stood, its goal, rounds left, whether it was getting nearer |
| `autoplay tally <t> s:` and `autoplay checks <t> s:` | whether rounds were fired and hit, and why not |
| `no headway`, `stalled`, `passing over`, `nowhere to fire at`, `no round of hers fired`, `struck short` | a way or a shot that is blocked |
| `accept: <id> is active` | when the contract started, which counts as progress |
| `<id>-mission.log`: `DangerousBuilding.`, `callback:`, `retry load:`, `attempt to` | a script callback or reload that failed |
| `support turned down for` | the #1471 case |
| `autoplay: contract cancelled (`, `autoplay: she takes Retry` | whether the stall follows a cancel and reload |
| `pace:` | whether slow frames ate the run |

The cause is shared only if both logs show the same one of these after their
last progress, and a headless test then reproduces it.
