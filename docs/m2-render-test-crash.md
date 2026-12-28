# m2-render GPU test access violation

**Found again on 2026-12-28, and located:** it is in a thread of NVIDIA's
driver ([below](#located-2026-12-28)). What sets it off is not known. The
sections before that one are as written on 2026-12-23.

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

## Located (2026-12-28)

The main tests of `m2-alpha` ended a required check with 139 (Git Bash's
number for `0xc0000005`). Two of them make graphics devices
(`unload.rs` `the_graphics_and_sound_go_five_times_in_one_process`,
`particles.rs` `a_first_runs_first_smoke_and_glow_build_no_pipeline`). They
were run again and again, several programs at once, with an exception handler
that wrote down the place. (A debugger never saw it, in some 100 runs.)

**Observed**, driver 582.99, a Quadro P2000 and an RTX A2000 in the machine:

- Three times the thread was not one of ours: its stack was only Windows'
  thread start and `nvoglv64.dll` (NVIDIA's OpenGL and Vulkan driver), which
  had called a null pointer, always from `nvoglv64.dll+0xa0d3d8`.
- Once a thread had jumped to a wild address. What called it is not recorded.
- It comes to a program that is making and dropping graphics instances. Once
  two programs died within 2 s.
- `nvoglv64.dll` stays loaded when the last instance goes, so it is not code
  that was unloaded, as thought possible above.

**Inferred:** the driver's thread uses state that goes with the last instance
and comes with the next.

**Done:** `WgpuBackend::headless` holds one more instance until the process
ends (`hold_an_instance`, `crates/m2-render/src/gpu/mod.rs`). Each backend
still makes and drops its own. The two tests above, without it and with it at
the same time on the same machine:

| | Runs | Died |
|---|---|---|
| Without | 843 | 2 |
| With | 859 | 0 |

That does not prove that it helps: chance alone gives this about one time in
four. Two more died in 25 runs without it, with none beside them to compare.

**Limits:**

- The game's window does not go this way (`for_window`), so nothing changes
  for a player. Whether the game can die so as it goes back to the main menu,
  where it makes a new instance too, is not known.
- The offscreen tests no longer see the drivers' last instance go in mid run.
- Held to a single processor core, a program that only makes and drops
  instances can spin in the driver for ever, with the extra instance (4 of 4)
  and without (1 of 4, in the two modes without a device). On two cores: none
  of 117 runs, with it or without.

If it happens again: the exit code is 139 or `0xc0000005`, and Windows'
Application log names the program and module (source Application Error).
