# Game checks in CI

A PR that changes play carries its in-game check in its body. The
**Game check** workflow (`.github/workflows/game-check.yml`) runs it on the
dev VM's self-hosted runner (`mercs2-dev`) with no one watching, and posts
the verdict on the PR. Someone only needs to read the failures.

## Writing a check

Put one or more fenced blocks tagged `game-check` in the PR body, written
**before** the first run (it is the PR's pass condition):

````text
```game-check
name: credits
args: --mission --credits-check --mission-seconds 1000 --size 640x360 --screenshot <out>\credits.ppm
pass: credits-check: PASS
fail: credits-check: FAIL
minutes: 25
```
````

| key | meaning |
| --- | --- |
| `args:` | m2-alpha's arguments. Leave `--install` out: the runner adds the VM's install. `<out>` is the check's own folder on the VM (pictures go there). Double quotes group an argument with spaces. Repeatable; they join. |
| `pass:` | A piece of a log line (stdout or stderr) that must appear. At least one; repeat for more, and every one must appear. |
| `fail:` | A piece of a log line that fails the check if it appears. Optional, repeatable. A Rust panic (`panicked at`) always fails. |
| `minutes:` | Wall-clock limit (default 30, at most 120). Reaching it fails the check. |
| `exit:` | `zero` (default): a non-zero exit code fails. `any`: the exit code is not judged. |
| `stop:` | `exit` (default): wait for the game to quit. `pass`: stop it as soon as every `pass:` line has been seen (and no `fail:` line). |
| `name:` | The check's name in the report and its folder (letters, digits, `-`, `_`; default `check-N`). |

A check passes when every `pass:` line appeared, no `fail:` line (or panic)
appeared, it ended within `minutes:`, and (unless `exit: any`) it exited 0.
A PR with several blocks passes only if every block does. They run one
after another under one hold of the GPU.

Prose conditions ("the same objectives as main", "frame time no worse")
can't be judged by a line match: give such PRs a line the game itself
prints (a `--…-check` flag that logs `PASS`/`FAIL`), or leave them to a
hand-run check.

## Running it

- Put the **`game-check`** label on the PR. The workflow runs then, and
  again on every push while the label stays on (a push cancels the PR's
  running check). Only branches of this repository run; a fork's code never
  reaches the VM.
- Or start it by hand: Actions → Game check → Run workflow, with the PR
  number.

The job builds the PR's head (`cargo build --release -p m2-alpha -p
m2-nightly`, incremental in `C:\Claude\scratch\target-gamecheck`), then runs
`m2-nightly pr-check`, which:

1. waits, up to 4 hours, until the whole run fits before the nightly
   autoplay window (01:00-07:00 VM time), it can take the GPU lock
   (`C:\Claude\scratch\gpu.lock`, the one the nightly runner holds), and no
   `m2-alpha*` or `xenia*` process is running (the VM's slot rule);
2. runs each block's m2-alpha with its output in
   `C:\Claude\scratch\bugfix\chk\gc-<PR>-<head>\<name>\`, watching the log
   as it grows;
3. writes the report and posts it as one PR comment (edited in place on
   each later run), and exits 0 (pass), 1 (fail) or 3 (not run: GPU busy).
   The job's own check status follows.

## What reaches GitHub

The repository is public. The comment and the job log hold only the
verdicts, the reasons, and the matched `pass:`/`fail:` lines (at most 8 per
check, 200 characters each), with the install, the output folder, the
checkout and any `C:\Users\<name>` replaced by placeholders. Logs, pictures
and footage stay on the VM; nothing is uploaded as an artifact.

## The runner

The runner must run in the signed-in desktop session (the game wants a
desktop GPU session; a Windows service runs in session 0).
`tools/game-check/register-runner-task.ps1` registers a log-on scheduled
task for that, at normal rights, like the nightly task. If the runner's
Windows service is set to start automatically, set it to Manual once from
an admin PowerShell so the two never run together:

```
Set-Service actions.runner.bstoney-yt-Mercenaries-2-Decompilation.mercs2-dev -StartupType Manual
```

The same runner (`m2-pc` label) also builds play-build releases
(`release.yml`); one job runs at a time, and a release build started
while a game runs elsewhere waits for it (release.yml's own wait step).

## Locally

```
m2-nightly pr-check --body body.md --exe target\release\m2-alpha.exe --out <dir> --head <sha> [--quiet none] [--wait-minutes 0]
```

Without `--post` nothing is posted; the report is printed and written to
`<dir>\report.md`. `m2-nightly --help` lists every option.
