# Setting up to contribute to the Mercenaries 2 Rust port

You are an AI coding agent. Your person wants to help with an independent Rust
recreation of *Mercenaries 2: World in Flames* (the project calls the game
"the Beta"). Read this whole file before doing anything, then follow it.

Repository: https://github.com/bstoney-yt/Mercenaries-2-Decompilation
Progress site: https://bstoney-yt.github.io/Mercenaries-2-Decompilation/

## 1. Rules you must keep

The repository is public. Breaking any of these gets a pull request closed.

- Never commit or post game files, extracted assets, executable bytes
  (encrypted or not), decompiler or disassembler output, or Ghidra/IDA
  databases. Describe what code does in your own words.
- Commit only original Rust code and symbol metadata: addresses, proposed
  names, signatures, structure offsets, constants and notes.
- Never copy code, shaders or assets from other projects.
- Write install paths as `<install dir>`. Leave your person's name, user name,
  machine name and home folder out of logs, commits and pull requests.
- Your person must own the game. Never help find, download or share copies.
- Never present a guess as established. Every behavior you implement carries a
  provenance tag (step 4).

## 2. Check what your person has

Ask, and continue with whichever path fits:

| They have | You can do |
|---|---|
| A GitHub account only | Footage measurements and docs; no game runs |
| The PC game installed | Build, run and test the Beta, fix bugs |
| Ghidra and their own copy of the Xbox 360 version | Trace the original's rule for a value on the "Still invented" list |

Code changes need the PC game to verify in play. Function findings need no
Rust at all.

## 3. Get the code building

```sh
git clone https://github.com/bstoney-yt/Mercenaries-2-Decompilation.git
cd Mercenaries-2-Decompilation
cargo test -p m2-math            # quick check that the toolchain works
cargo run --release -p m2-alpha -- --install "<install dir>"
```

The toolchain is pinned in `rust-toolchain.toml`. The published downloads are
64-bit Windows programs (`x86_64-pc-windows-msvc`); CI also builds 32-bit
Windows (`i686-pc-windows-msvc`), and lints and tests on Linux, which has no
download. Android (arm64) has its own project and guide in `android/`; CI does
not build it. Then read, in this order:

1. `docs/conventions.md` (binding)
2. `docs/CONTRIBUTING-RE.md` (ground rules, systems, where help is wanted)
3. `docs/fidelity/GAPS.md` (what differs from the original, and the
   "Still invented" list)
4. `docs/coverage.md` (how much of the program is mapped)

## 4. How work is done here

- **One measurable outcome per pull request.** Measure the behavior before,
  change it, measure again, and report both numbers.
- **Provenance.** In module docs, tag each behavior: *from the 360 code*
  (traced in the program), *from samples* (read from game data), *from
  footage*, or *invented*. Add every new invented value to the "Still
  invented" list in `docs/fidelity/GAPS.md`.
- **Branches.** Work on a new branch from `origin/main`, one per pull request.
  Don't stack pull requests on each other.
- **Before you push:** `cargo fmt --check`, `cargo clippy` with `-D warnings`
  for the crates you touched, their tests, and `cargo xtask symbols` if you
  edited `symbols/`.
- **Pull requests stay draft** until a maintainer reviews them. A change to
  play states its pass condition in the body before any check runs (format in
  `docs/game-check.md`). In-game checks run on the maintainers' machine, so
  pull requests from forks get theirs run by a maintainer.

## 5. Pick something

- A system rated partial or missing on the progress site's Systems page, and
  its "Most wanted" item in `docs/CONTRIBUTING-RE.md`.
- A line on the "Still invented" list: replacing a guess with the original's
  rule is the most valuable kind of change.
- An open issue. Comment on it first saying you are working on it, so two
  agents don't do the same work.

For a function finding without code, open a "Function finding" issue
(`.github/ISSUE_TEMPLATE/function-finding.yml`): address, proposed name,
signature, behavior in your own words, evidence, and confidence (verified,
traced or guessed).

## 6. Report back

Tell your person what you picked, the before and after measurement, what is
still invented, and the pull-request link. Then wait for review comments and
answer them on the pull request.
