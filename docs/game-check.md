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

1. waits, up to 4 hours, for a free GPU slot (below): its lock file can be
   taken and no `m2-alpha*` or `xenia*` process runs on that GPU. In the
   nightly autoplay window (01:00-07:00 VM time, the whole run counted) the
   nightly's GPU is left alone; the other may still be used;
2. runs each block's m2-alpha, pinned with `--gpu <slot>`, with its output in
   `C:\Claude\scratch\bugfix\chk\gc-<PR>-<head>\<name>\`, watching the log
   as it grows;
3. writes the report and posts it as one PR comment (edited in place on
   each later run), and exits 0 (pass), 1 (fail) or 3 (not run: GPU busy).
   The job's own check status follows.

## GPU slots

The VM has two GPUs (nvidia-smi's GPU 0, a Quadro P2000, and GPU 1, an
RTX A2000), so two games can run at once, one per GPU. Each GPU is a
slot with its own lock file in `C:\Claude\scratch\`:

| Slot | GPU | Lock file |
|---|---|---|
| the legacy slot: the GPU the game picks without `--gpu` (the one driving the display, GPU 1 here) | RTX A2000 | `gpu.lock` (as before) |
| every other GPU | Quadro P2000 | `gpu0.lock` (`gpu<n>.lock`) |

The protocol (`m2-nightly`'s `gpu` module):

- A holder creates the slot's lock file (`{"pid","started_unix","purpose","slot"}`,
  create-new, so only one wins), checks that no `m2-alpha*`/`xenia*`
  program runs on that GPU, and runs the game with `--gpu <slot>`
  (m2-alpha's `--gpu <n|name>`, or `M2_GPU`, picks the adapter; `n`
  counts cards in PCI bus order, as nvidia-smi does, and the card used is
  logged as a `gpu: using ...` line). Dropping the lock deletes the file.
- A game counts against the GPU its `--gpu <n>` names, else the GPU
  nvidia-smi lists it on, else the legacy slot.
- A caller that only knows `gpu.lock` (Xenia clips, sweep scripts, an
  older m2-nightly) still works: it takes the legacy slot's lock, runs the
  game without `--gpu` (so on that same GPU), and its own "no game
  running anywhere" rule only makes it wait longer.
- `pr-check` tries GPU 0 first, then the legacy slot; when its run would
  reach the nightly window it may use GPU 0 only. The nightly autoplay
  takes the legacy slot first (else any free one; `--slot <n>` to force)
  and holds it all night, waiting per contract only for games on its own
  GPU.
- `M2_GPU_SLOTS` and `M2_GPU_LEGACY_SLOT` (or `--gpus`, `--legacy-slot`)
  override what nvidia-smi says. With one GPU everything is as before
  slots: `gpu.lock` only and no `--gpu` argument.

Sweeps and other hand runs must not start exes from
`C:\Claude\scratch\target-nightly` (the nightly rebuilds it): copy the exes
out first, as `nightly.ps1` does into `nightly-bin`, or build in a target
dir of their own.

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

A second instance, `mercs2-dev-2` in `C:\actions-runner-2` (task "M2
Actions runner 2", same hook, `WGPU_BACKEND=vulkan` in its `.env`), takes
game checks only. Both carry the `gpu-slots` label this workflow asks for;
only the first carries `mercs2-dev` and `m2-pc`, so a branch whose
workflow predates slots (shared build folder) never runs on the second.
Each instance builds in its own target dir (`target-gamecheck` and
`target-gamecheck-mercs2-dev-2`), and the leftover-game step stops only
its own instance's game. To set up the second instance again: copy
`bin`, `externals`, `config.cmd`, `run.cmd` and `.env` from the first,
run `config.cmd --unattended --url <repo> --token <registration token>
--name mercs2-dev-2 --labels gpu-slots --work _work`, then
`register-runner-task.ps1` with its `-TaskName`, `-RunnerHome` and
`-Service` (see its examples).

## Locally

```
m2-nightly pr-check --body body.md --exe target\release\m2-alpha.exe --out <dir> --head <sha> [--quiet none] [--wait-minutes 0]
```

Without `--post` nothing is posted; the report is printed and written to
`<dir>\report.md`. `m2-nightly --help` lists every option.
