# m2-render GPU test access violation

**Cause not found.** It did not happen again, so no code was changed.

## What happened

On 2026-12-22 one `cargo test --workspace` run (`RUSTFLAGS="-D warnings"`)
ended with `tests/gpu.rs` exiting `0xc0000005` (`STATUS_ACCESS_VIOLATION`).
Six GPU tests had passed and the ignored one was listed; none had failed.
The next full workspace run passed (33 GPU tests, 1 ignored). The branch
under test did not touch `m2-render`, whose files match the ones used below.

No dump or faulting module was kept, so the adapter, the thread and the
address of that crash are unknown.

`cargo test -p m2-render` without `--features wgpu` runs **0** GPU tests. The
"rerun alone" made right after the crash was such a run and showed nothing.

## Repeat runs (2026-12-23)

Windows 11 Pro 26300, rustc 1.97.1, wgpu 30.0.1, NVIDIA RTX A2000 (Vulkan,
driver 32.0.15.8299), 24 logical processors.

| How | Runs | Access violations |
|---|---|---|
| `cargo test -j 3 -p m2-render --features wgpu -- --nocapture` | 26 | 0 |
| The `gpu` test program under a Win32 debugger (`_NO_DEBUG_HEAP=1`), which logs every access violation, first chance included | 54 | 0 |

Every `cargo test` run passed 70 unit, 12 frame and 33 GPU tests, with 1
ignored (`post_cost_at_1440p`, a timing). Every debugger run exited 0. Some
debugger runs overlapped the `cargo test` runs, so the GPU had two test
processes on it then. In all the GPU suite ran 80 times, within 60 minutes.

## Ruled out

- **A test that always crashes:** all 33 pass on every run.
- **Two tests driving their backends at once:** every GPU test holds the
  `GPU` mutex for as long as its backend lives, and drops the backend first.
  The 33 that run get both from `backend()`
  (`crates/m2-render/tests/gpu.rs:20-55`); the ignored timing takes the mutex
  itself before making its backend (line 1509).
- **The submit thread outliving its backend:** `Submitter`'s `Drop` joins it
  (`src/gpu/submit.rs:181`), and it is the backend's first field
  (`src/gpu/mod.rs:875`).

## Not ruled out

- **A fault in the driver or loader while it is loaded and unloaded
  (inferred, not observed).** The debugger saw each run load and unload
  `vulkan-1.dll`, `d3d12.dll`, `d3d10warp.dll` and the NVIDIA D3D DLLs
  (`nvwgf2umx.dll`, `nvldumdx.dll`) 33 times: once per GPU test, because each
  makes its own instance (`src/gpu/mod.rs:1134`). The mutex does not cover a
  test thread's exit, so driver code run as a thread exits could overlap the
  next test's load. Nothing here shows that it does.
- Something particular to the workspace build. `cargo test --workspace` with
  `RUSTFLAGS="-D warnings"`, the command that crashed, was not repeated. It
  turns on more dependency features than `-p m2-render --features wgpu`
  does: among them `webgl` and `fragile-send-sync-non-atomic-wasm` in the
  `wgpu` crates, `arc_lock` in `parking_lot` and more of the `windows`
  crates (`cargo tree -e features`). Their effect was not tested.
- Load from other processes on the GPU at the time of the crash.
- The second adapter (Quadro P2000), which no run used.

## If it happens again

Keep the whole test output, and get the faulting module and stack before
rerunning: run the `gpu` test program under a debugger, or have Windows Error
Reporting keep full dumps (`LocalDumps`, which needs an administrator).
