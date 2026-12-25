<div align="center">

# Mercenaries 2: World in Flames, rebuilt in Rust

**A faithful, independently written native Rust recreation of Pandemic's 2008 open-world game.**
It reads your own installed copy of the PC game and brings none of the game's files.

[![CI](https://github.com/bstoney-yt/Mercenaries-2-Decompilation/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/bstoney-yt/Mercenaries-2-Decompilation/actions/workflows/ci.yml)
![Status: the Beta in progress](https://img.shields.io/badge/status-the%20Beta%20in%20progress-orange)
![Platforms: Windows, Linux, Android](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20Android-0078D6)
![Language: Rust](https://img.shields.io/badge/language-Rust-B7410E)
![Renderer: wgpu (D3D12 / Vulkan)](https://img.shields.io/badge/renderer-wgpu%20(D3D12%20%2F%20Vulkan)-5C2D91)
![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)
[![Progress site](https://img.shields.io/badge/progress-site-ec8a3a)](https://bstoney-yt.github.io/Mercenaries-2-Decompilation/)
[![YouTube: World in Rust](https://img.shields.io/badge/YouTube-%40WorldInRust-FF0000)](https://www.youtube.com/@WorldInRust)

[What it is](#what-it-is) ·
[Where it stands](#where-it-stands) ·
[How we know what the game does](#how-we-know-what-the-game-does) ·
[How it's tested](#how-its-tested) ·
[Play it](#play-it) ·
[Build it](#build-it) ·
[Workspace](#workspace) ·
[Contributing](#contributing) ·
[Legal](#legal-disclaimer--anti-piracy-notice)

</div>

---

## What it is

Mercenaries 2 is not being emulated or patched here. Every system is rewritten from
scratch in Rust and runs on its own engine:

- 🎮 **`m2-alpha`** is the game itself: the island of Venezuela, the story, the
  contracts, the factions, vehicles, weapons, support and the HUD.
- 🖼️ **`m2-render`** draws it through [wgpu](https://wgpu.rs) (Direct3D 12 or Vulkan).
- 📦 **`m2-assets`** parses `vz.wad`, `shell.wad`, `English.wad` and `Loading.wad`
  from your own install at runtime: models, textures, terrain, templates, Lua
  scripts, Flash menus, sounds and movies.
- 🧩 **`m2-modapi`** holds data-driven definitions and hooks for mods.
- 🚀 **`m2-launcher`** starts the game: save slots, stats, achievements and
  updates, drawn with the game's own fonts and pictures from your install.

The goal is the **actual game**, not a look-alike. Where the original behavior can
be established, we reproduce it; where it can't yet, the code says so.

## Where it stands

The current milestone is **the Beta**: single-player, and the whole
story playable from start to finish without skips. The platforms are not equally far along:

- **Windows:** the only platform with published downloads (see [Play it](#play-it)).
- **Linux:** no download; build it from source. CI lints and tests it, and it has been
  played on one laptop, with an Xbox controller and sound.
- **Android:** no download; build the app yourself, following
  [`android/README.md`](android/README.md). It is for arm64 phones and tablets with
  Vulkan. CI does not build it.

| Area | State |
|---|---|
| 🌎 World | The full island streamed from your install: terrain, buildings, props, foliage, roads and water. No day/night cycle, as in the original |
| 📜 Story and contracts | The game's own Lua mission scripts drive the story, contracts, jobs and faction moods. A test bot plays every contract each night; few complete end to end yet (see [How it's tested](#how-its-tested)) |
| 🖥️ Front end, HUD and menus | The game's own Flash movies: title screen, pause boxes, PDA and map, HUD, contract terms and the contacts' shops |
| 🚶 On foot | Movement, jumping, swimming, cover, aiming (in the crouched stance) and melee from the 360 code's human physics and locomotion |
| 🚙 Vehicles | Cars, tanks, bikes, boats and helicopters with collision from the game's own physics shapes; boat helm, drag and water springs, and helicopter controls, turbulence and AI pilots, all from the 360 code |
| 🪖 AI | The 360 goal planner and its task table; the 360's combat mover (approach, strafe, cover, give-up) being ported; line of fire, patrol boats, and turret gunners with the game's aim cones |
| 🩻 Physics and damage | The 360 physics step and gravity scales, ragdolls, run-overs, wrecks, sinking vehicles, fall damage and blast pushes, each from the 360 code |
| 💾 Saves | Save slots written as the 360's own profile record: play time, contract, percent, cash, fuel, hero and the scripts' story data. As on the 360, a load starts you at the scripted start with full health |
| 💥 Effects | Particles, explosions, forces and lights from the effect templates, run by the 360 particle step |
| 🔊 Sound and movies | The game's sound banks, music, voices and cut-scenes |
| 🚀 Launcher | Play and Saves tabs, per-save and total Stats, the game's 36 single-player Achievements, the contract tracker, Options, and updates from each `main` build ([docs/launcher.md](docs/launcher.md)) |
| 🛠️ Extras | The scripts' own developer cheat menu, quick save and load, Xbox controller support, photo mode (an addition, off by default), and an Android build ([`android/`](android)) |
| 👥 Co-op | Online co-op works for heroes moving together; the shared world is paused until after the Beta |

The prioritized plan is in [docs/BETA_ROADMAP.md](docs/BETA_ROADMAP.md), with
readiness in [docs/BETA_READINESS.md](docs/BETA_READINESS.md), the test plan in
[docs/BETA_TEST_PLAN.md](docs/BETA_TEST_PLAN.md), and a feature-by-feature
checklist in [docs/FEATURES.md](docs/FEATURES.md). Known differences from the
original are tracked in [docs/fidelity/GAPS.md](docs/fidelity/GAPS.md), and
known bugs in the pinned issue
[#698](https://github.com/bstoney-yt/Mercenaries-2-Decompilation/issues/698).

## How we know what the game does

Behavior is established from evidence, in this order:

1. **The Xbox 360 program**, studied in Ghidra, is the source of truth for engine
   behavior: how values are loaded, transformed and applied.
2. **The game's data** in your install holds what was authored: templates, tuning
   tables, scripts and models.
3. **Footage of the original** confirms what can be seen and heard.

Every module records where its behavior came from:

| Tag | Meaning |
|---|---|
| **From the 360 code** | Established by tracing the original program |
| **From samples** | Read or inferred from the game's data |
| **From footage** | Observed in recordings of the original |
| **Invented** | Chosen on purpose where evidence doesn't yet establish the behavior, and listed as such |

Invented behavior is removed as soon as the code can establish the real thing. The
evidence levels and how each step is proven are explained in
[docs/fidelity/README.md](docs/fidelity/README.md).

## How it's tested

- **Unit tests** pin each established behavior: over a thousand of them, run by CI on
  every push and pull request (fmt, Clippy with warnings denied, tests, and the
  32-bit Windows build).
- **In-game checks.** A change to play is checked by running the game offscreen on
  a dev machine with a written pass condition, stated in the pull request before
  the run. Runs print PASS or FAIL.
- **Nightly autoplay.** Every night a test bot ([`m2-nightly`](crates/m2-nightly),
  [docs](docs/nightly-autoplay.md)) plays each story contract on the latest `main`
  and opens one issue per break (`nightly-autoplay` label): stuck, cancelled,
  crashed, too slow. Many of those breaks are the bot's own driving, not the
  game. The [contract tracker](docs/contract-tracker.md) records which contracts
  have a recorded run that completed.
- **Side by side with the original.** Behavior is compared with the Xbox 360
  version run in an emulator, and with footage.

## Play it

You need your own installed copy of *Mercenaries 2: World in Flames* for PC.

- **Download:** every merge to `main` is published as a pre-release
  (`build-<date>-<sha7>`) on the
  [Releases](https://github.com/bstoney-yt/Mercenaries-2-Decompilation/releases)
  page: `m2-alpha.exe`, `m2-launcher.exe` and their checksums. The launcher can
  update itself from there.
- **Start** `m2-launcher.exe` (keep it beside `m2-alpha.exe`) to pick a save or a
  new game, or run `m2-alpha.exe` directly.
- **Run it** with no options for the whole game: boot movies, the title screen, the
  first contract and on into free roam. The EA app install is found on its own;
  otherwise pass `--install "<install dir>"`.
- **Movies** are decoded with `ffmpeg` (set `M2_FFMPEG`, put it beside the exe, or
  have it on the `PATH`). Without it they are skipped.

| Key | Does |
|---|---|
| Esc | Pause menu: settings, controls, save, load, quit |
| Enter / Space / Esc | Skip a movie |
| Xbox controller | The game's own pad layout and button pictures |

`m2-alpha --help` lists every option and control, and `--write-config` writes a
settings file (install path, window, keys).

## Build it

A Cargo workspace using the toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml).
The game and the launcher ship as 64-bit programs (`x86_64-pc-windows-msvc`): loading
needs more memory than a 32-bit program can address. The code also builds and is tested
for `i686-pc-windows-msvc`.

```sh
cargo run --release -p m2-alpha                                    # the whole game
cargo run --release -p m2-launcher                                 # the launcher
cargo run --release -p m2-alpha -- --install "<install dir>"       # point at your install
cargo run --release -p m2-alpha -- --no-boot --dev                 # skip the boot movies, developer keys on
cargo test --workspace
cargo clippy --workspace --target i686-pc-windows-msvc -- -D warnings
cargo fmt --check
cargo xtask symbols                                                # validate the symbol tables
```

<details>
<summary><b>Developer launches and asset tools</b></summary>

```sh
# Game launches for testing
cargo run --release -p m2-alpha -- --spawn 0,0                     # free roam from game x, z
cargo run --release -p m2-alpha -- --mission --skip-to PirCon001   # skip the story to a contract
cargo run --release -p m2-alpha -- --model 15d89832 --model <hash> # models side by side on a grid

# Asset tools (all read your own install; outputs stay on your machine)
cargo run -p m2-assets --example wad -- list "<install dir>\data\Loading.wad"
cargo run --release -p m2-assets --example wad -- world "<install dir>\data\vz.wad"   # check every terrain cell, layer, collision shape and sound bank
cargo run --release -p m2-assets --example gltf -- rigs "<install dir>\data\vz.wad"
cargo run --release -p m2-assets --example gltf -- export "<install dir>\data\vz.wad" 15d89832 dumps/jen.glb --filter jennifer
cargo run --release -p m2-assets --example gltf -- world "<install dir>\data\vz.wad" dumps/world.glb --detail 450,-1950 --radius 500
cargo run --release -p m2-assets --example gltf -- view dumps/jen.glb --world dumps/world.glb   # open http://127.0.0.1:8765
```

</details>

## Workspace

| Crate | Purpose |
|---|---|
| [`m2-alpha`](crates/m2-alpha) | The native game executable |
| [`m2-render`](crates/m2-render) | Rendering behind `RenderBackend`, with a wgpu backend (Direct3D 12 / Vulkan) |
| [`m2-assets`](crates/m2-assets) | Parsers for the files in your own install |
| [`m2-modapi`](crates/m2-modapi) | Data-driven mod definitions and hooks |
| [`m2-launcher`](crates/m2-launcher) | The launcher: saves, stats, achievements, contract tracker, updates ([docs](docs/launcher.md)) |
| [`m2-tracker`](crates/m2-tracker) | Reads, checks and updates the contract tracker ([docs](docs/contract-tracker.md)) |
| [`m2-engine`](crates/m2-engine) | Engine runtime: assets from the install, models on the GPU, and the systems built on them |
| [`m2-game`](crates/m2-game) | Gameplay logic and the Lua script host |
| [`m2-net`](crates/m2-net) | Online co-op: wire protocol, invites and the peer-to-peer session |
| [`m2-layout`](crates/m2-layout) | `Ptr32<T>`, addresses and `assert_layout!` for binary-compatible structures |
| [`m2-math`](crates/m2-math) | D3DX-layout vectors and matrices, converted to `glam` |
| [`m2-mem`](crates/m2-mem) | Ownership-based replacements for the original allocators and pools |
| [`m2-sys`](crates/m2-sys) | All raw FFI, each `unsafe` block with its `// SAFETY:` note |
| [`m2-hook`](crates/m2-hook) | Symbol tables and the per-function original/Rust switch |
| [`m2-oracle`](crates/m2-oracle) | Differential tests against original functions (opt-in) |
| [`m2-runsum`](crates/m2-runsum) | Summarizes an autoplay run from its log |
| [`m2-nightly`](crates/m2-nightly) | Nightly autoplay of every contract: flags breaks, files issues ([docs](docs/nightly-autoplay.md)) |
| [`m2-loader`](crates/m2-loader) | The original in-process DLL approach (parked) |

[`symbols/`](symbols) tracks every identified function: name, address, signature and
translation status (see [symbols/README.md](symbols/README.md)).

## Contributing

**Help replace the remaining guesses.** Mapping the 360 program is done: every
gameplay, engine and audio function the single-player game uses has a name (11,229 of
12,581, 89%; the rest is co-op and online code the port skips). The work now is porting,
and the most useful help is evidence for the values that are still invented, listed under
"Still invented" in [docs/fidelity/GAPS.md](docs/fidelity/GAPS.md), and measurements
from footage of the original (speeds, distances, timings) to check the port against.
[docs/CONTRIBUTING-RE.md](docs/CONTRIBUTING-RE.md) lists each system's status and what's
still open, and shows how to send in a finding with the *Function finding* issue
template. No Rust needed.

- [docs/conventions.md](docs/conventions.md) is binding: `#[repr(C)]` for binary
  layouts, unknown fields named by offset, raw FFI only in `m2-sys`.
- Each change targets one measurable result, measured before and after, with tests
  that pin the established behavior and a provenance tag on what it implements.
- Commit original Rust code and symbol metadata only. **Never** commit game files,
  extracted assets, executable bytes, decompiler databases or raw decompiler output.
- Never copy code, shaders or assets from other projects.

## Legal Disclaimer & Anti-Piracy Notice

* **Educational & Research Purpose:** This project is an open-source reverse-engineering effort created solely for educational, preservation, and interoperability purposes.
* **No Copyrighted Assets:** This repository does **not** host, distribute, or contain any copyrighted game assets, audio files, textures, proprietary game code, or DRM-circumvention tools belonging to EA, Pandemic Studios, or their rights holders.
* **Prerequisites & License Requirement:** To compile or use this project, you **must legally own a licensed copy** of *Mercenaries 2: World in Flames*. The game reads its data from your own legally purchased installation.
* **Anti-Piracy Policy:** The contributors to this project strictly oppose software piracy. We do not support, condone, or provide assistance with illegal downloads, ROM/ISO sharing, or illegitimate copies of the game.

*Mercenaries 2: World in Flames* is a trademark of Electronic Arts Inc. This project is not affiliated with or endorsed by Electronic Arts or Pandemic Studios.

<sub>Licensed under either of [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. The license covers only this repository's original code. Game data and assets are not included and remain the property of their owners.</sub>
