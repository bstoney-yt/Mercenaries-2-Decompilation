# Game checks in CI

A PR that changes play carries its in-game check in its body. The
**Game check** workflow (`.github/workflows/game-check.yml`) runs it on the
dev VM's self-hosted runner (`mercs2-dev`) with no one watching, and posts
the verdict on the PR. Someone only needs to read the failures.

## What a check should be

A fix's check is a **small spawned scene**: spawn at a place (`--spawn`),
put the person, seat, vehicle or props there that the fix is about, and
log one `PASS`/`FAIL` line (a `--…-check` flag). It should have its
verdict within a minute or two of the game starting. **Whole contracts
are the nightly's** (`docs/nightly-autoplay.md`): a contract played by
autoplay takes tens of minutes, fails for reasons that have nothing to
do with the fix, and holds a GPU while other PRs wait. A block that
plays one (`--autoplay`, `--contracts`) still runs, but its report says
so, and it is never run in another PR's batch (below).

If nothing of the check needs a picture (physics, props, cargo, seats,
scripts), mark it `gpu: none`: it then needs no GPU at all and runs
beside other checks.

A `gpu: none` run plays faster than the clock (measured 3 to 5 s of play
a second, with no frame to draw), while loading still takes its real
time. A check that waits for what it needs to load is at home there; one
that gives loading a fixed number of seconds of play is not (the cargo
check under `--mission` found no truck 60 s of play in: it had not
loaded yet), and should stay on a GPU or wait on loading instead.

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
| `args:` | m2-alpha's arguments. Leave `--install` out: the runner adds the VM's install. `<out>` is the check's own folder on the VM (pictures go there); `<out>\a.ppm` and `<out>/a.ppm` both work, on Linux too. Double quotes group an argument with spaces. Repeatable; they join. |
| `pass:` | A piece of a log line (stdout or stderr) that must appear. At least one; repeat for more, and every one must appear. |
| `fail:` | A piece of a log line that fails the check if it appears. Optional, repeatable. A Rust panic (`panicked at`) always fails. |
| `minutes:` | Wall-clock limit (default 30, at most 120). Reaching it fails the check. |
| `exit:` | `zero` (default): a non-zero exit code fails. `any`: the exit code is not judged. |
| `stop:` | `pass` (default): stop the game as soon as every `pass:` line has been seen (and no `fail:` line); its exit code is then not judged. `exit`: wait for the game to quit, and judge its exit code. |
| `gpu:` | `yes` (default): the check draws, and runs pinned to a GPU under that GPU's lock. `none`: it runs on wgpu's no-GPU backend (`WGPU_BACKEND=noop`, m2-alpha's `noop` feature, `docs/profiling.md`): the game does all its CPU work, nothing reaches a GPU and any picture is empty. No GPU lock is taken, and up to 4 such checks run at once on the VM. |
| `name:` | The check's name in the report and its folder (letters, digits, `-`, `_`; default `check-N`). |

A check passes when every `pass:` line appeared, no `fail:` line (or panic)
appeared, it ended within `minutes:`, and (with `stop: exit`, unless
`exit: any`) it exited 0. A run is stopped as soon as its verdict is
known: at its first `fail:` line or panic, or at its last `pass:` line.
A PR with several blocks passes only if every block does. The ones that
draw run one after another under one hold of a GPU; the `gpu: none` ones
run beside them. Leave `--gpu` out of `args:`: the runner picks the GPU.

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

The job builds the runner tool (`m2-nightly`, from the commit the
workflow file is from, in `<build folder>-tool`) and runs `m2-nightly
pr-batch`, which:

1. gathers the other PRs waiting for a check (next section) and builds
   m2-alpha once (`cargo build --release -p m2-alpha`, with `--features
   noop` when a check is `gpu: none`; incremental in
   `C:\Claude\scratch\target-gamecheck`);
2. for the checks that draw, waits, up to 4 hours, for a free GPU slot
   (below): its lock file can be taken and no `m2-alpha*` or `xenia*`
   process runs on that GPU. In the nightly autoplay window (01:00-07:00
   VM time, the whole run counted) the nightly's GPU is left alone; the
   other may still be used. Each runs pinned with `--gpu <slot>`;
3. runs the `gpu: none` checks at the same time, each as `m2-headless.exe`
   (a copy of m2-alpha: the GPU slots count games by name, and these hold
   no GPU), each holding one of `C:\Claude\scratch\headless<n>.lock`
   (4 places on the VM, across both runners: each is a whole game in
   memory);
4. keeps each check's output in
   `C:\Claude\scratch\bugfix\chk\gc-<PR>-<head>\<name>\`, watching the
   log as it grows, and stops the game at its verdict;
5. writes each PR's report and posts it as one PR comment (edited in place
   on each later run), and exits 0 (pass), 1 (fail) or 3 (not run: GPU
   busy). The job's own check status follows.

## Several PRs from one build

Most of a check's wait is other PRs' builds. So the job that starts
first leads a batch: it merges into its own checkout the head of each
other PR that

- is open, of this repository, and carries the `game-check` label,
- has a valid block and no whole-contract check,
- has no verdict yet for its head (no game-check comment naming it) and
  is not being checked by another job,
- merges cleanly with what is gathered so far,

up to 4 others, and up to 60 minutes (by their `minutes:`) of others'
checks that draw. It builds that merged tree once and runs everyone's
checks from it. A leader whose own checks play a whole contract gathers
no one.

- A gathered PR whose checks **all pass** gets its comment (it says which
  PRs shared the build) and a `done` file. Its own job, when it starts,
  finds the file and ends green in seconds: no build, no game.
- A gathered PR with a **failed** check gets nothing from the batch: its
  own job checks its head alone, as before, so a failure is never blamed
  on a PR from a tree that held other PRs' changes.
- If a check of the **leading** PR fails in a shared build, the job
  rebuilds that PR's head alone and runs the failed checks again; the
  report says so.
- If the merged tree does not build, the leader is built and checked
  alone and the others are left to their own jobs.

A pass in a batch is a pass of the PR's head merged with the others
(and with `main` as far as any of them had it), not of the head alone.
The scenes of a batch that can share a world also share one launch of
the game (next section).

The files are in `C:\Claude\scratch\bugfix\chk\batch\`:
`claim-<pr>-<head>.lock` (held by the job checking that head; a job whose
PR is claimed by a leader waits for it) and `done-<pr>-<head>.md`. To see
what a job would gather without building anything:

```
m2-nightly pr-batch --repo <owner/name> --pr <n> --head <sha> --src <checkout at that sha> --target-dir <dir> --out-root <dir> --plan
```

`--max-others 0` checks a PR alone.

## Several scenes in one launch

Loading the island is most of a small scene's time. So the checks that
draw and are spawned scenes (no `--mission`, not `stop: exit`), of one PR
or of a whole batch, are given to one launch of the game as its scenes
(`m2-alpha --scenes <file>`, one line per scene: its name and its
arguments). The game loads the world once and plays them in turn: before
each after the first it puts her down at that scene's `--spawn` (as the
cheat menu's teleport does) and waits for the island about her. It says
`scene: begin <name>` and `scene: end <name>`, and the runner judges
each scene by the lines between.

- m2-alpha decides which scenes can share: an offscreen picture of the
  free-roam island, with the same size, hero and world settings as the
  first. Any other it names at the start (`scene: skipped <name>: why`),
  and the runner gives that one a launch of its own. So does a scene
  after one that left her in a vehicle or down.
- What an earlier scene did to the world stays done. So a scene that
  **fails after another scene** of its launch is run again in a launch of
  its own, and that run is its verdict. A pass in a shared world stands.
- A scene that fails, runs past its `minutes:`, or keeps the game more
  than 20 s after its pass line stops the launch; the scenes not yet
  begun get another.
- A game built from a head that has no `--scenes` runs no scene, and
  every check then gets its own launch, as before.

The launch's own log is `gc-<PR>-<head>\shared-<n>\shared.err` (of the
first scene's PR); each scene's lines are also in its own folder.
`gpu: none` checks are not grouped: they already run at the same time.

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

Each instance keeps two checkouts in its work folder, `tool` (the
workflow's commit, for m2-nightly) and `src` (the PR's head, with
history), and two build folders: `target-gamecheck[-<runner>]` for
m2-alpha and the same name with `-tool` for m2-nightly.

## Locally

```
m2-nightly pr-check --body body.md --exe target\release\m2-alpha.exe --out <dir> --head <sha> [--quiet none] [--wait-minutes 0]
```

For a body with a `gpu: none` block the exe must be built with
`--features noop`.

Without `--post` nothing is posted; the report is printed and written to
`<dir>\report.md`. `m2-nightly --help` lists every option.
