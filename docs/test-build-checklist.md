# Test build checklist

One sitting with one build of the open draft branches. Nothing here was run
with game data: every "should" below comes from the code and the tests, not
from anyone having seen it. Tick a line, or write what you saw beside it.

This branch is for testing only. Do not merge it: that would merge every
branch in it at once.

## 1. Back up the save folder

The port keeps its saves in the folder of the `m2-alpha.toml` it reads (it
looks in the working directory, then beside `m2-alpha.exe`). With no
`m2-alpha.toml`, they are beside `m2-alpha.exe`
(`crates/m2-alpha/src/config.rs`, `default_path` and `file_beside`). For a
build the launcher installed, that is the folder the game is installed in.

- [ ] Copy that whole folder somewhere else. The files that matter are
  `m2-alpha.toml`, `m2-alpha-*.sav` and any older `m2-alpha-*.toml` saves.

## 2. Run the build

**Do not use the launcher.** A published launcher fetches published builds and
swaps them in over the `m2-alpha.exe` beside it
(`crates/m2-launcher/src/update.rs`), so you would not be testing this build.

- [ ] Make a new, empty folder. Copy the test `m2-alpha.exe` into it, with
  copies (not the originals) of `m2-alpha.toml` and the saves from step 1.
  Your real saves then stay untouched. For the movies, also copy `ffmpeg.exe`
  there if you keep one beside the game (or have it on PATH).
- [ ] In a **Command Prompt** (not PowerShell), in that folder:

```bat
m2-alpha.exe --install "C:\Program Files (x86)\EA Games\Mercenaries 2 World in Flames" 2> play.log
```

Use your own install folder, the one holding `data\vz.wad`. `--install` alone
starts the whole game. There are two logs, both in that folder; keep both:
`play.log` (the game's) and `m2-alpha-mission.log` (the mission scripts').
Each run overwrites them, so rename them between runs you want to keep.

Keys are the PC defaults: WASD, E get in/out, F1 PDA, 1 or Up support menu,
Escape pause menu. A pad is needed for lines marked **pad**.

## 3. Play

### A. New game, first contract (VzaCon001)

- [ ] **Loading wipe** (PR 1671). Choose New Game and watch the loading
  screen wipe away. It should uncover a finished scene: no missing ground or
  buildings popping in. The log has `loading screen: fading out after waiting
  N s for the scene`; an N near 30 means something never stopped loading.
  This fix **may not match what was seen in issue 1547**: that report's log
  said nothing was loading, and the HUD showing through the movie's mask is
  unchanged.
- [ ] **Jeep delivery** (PR replacing 1665). Play the contract up to the
  helicopter's jeep delivery. The helicopter should bring the jeep over the
  spot and let go while it hangs steady, or after about 4 s of holding it
  unsteady. It should be let go well before 180 s. Read the `delivery: …
  lets go` line for the load's and the winch's distances. VzaCon001 **may
  still report `delivery-missed` for a load 2.2 m out** (with the winch
  0.3 m out): that check judges the load within 2 m, the release judges the
  winch too.
- [ ] **Retry** (PR 1659). Once you have soldiers, pursuit vehicles or
  helicopters after you (and, if you have one, an air strike in the air), die
  or fail, and choose Retry. After the load nobody should still be hunting or
  shooting at you, no pursuit car or helicopter should remain, and no strike
  should land.
- [ ] **Loading wipe again** (PR 1671). Watch the wipe on that retry, and on
  a save loaded from the pause menu.

### B. PDA and waypoint

- [ ] **Short pan** (PR 1658, also contained in 1660). F1, then tap a
  direction very briefly, several times. The map's panning sound should stop
  each time and never loop on.
- [ ] **Set a waypoint** (PR 1660). Set a waypoint on the PDA map, far off.
  Close the PDA. The route should be drawn on the minimap (orange, chosen by
  the port) and follow you as you move.
- [ ] **Reopen** (PR 1660). Wait a minute or two and open the PDA again. The
  route should be on the map at once, not up to 15 s later. Then clear the
  waypoint: the line should go from both maps and stay gone.

### C. Driving

- [ ] **Head-on crash** (PR 1673). Drive a jeep into another head-on at road
  speed, letting go of the throttle at the hit: once square, once half a car
  off line. Both should slide, with at most a short hop.
- [ ] **Throttle held** (PR 1673). Do it again holding the throttle. The hit
  itself should not throw either car. A jeep may still climb 3 m or more and
  roll **1 to 2 s later**: that is known and not fixed.
- [ ] **Parked car** (PR 1673). Ram a parked car. It should still take crash
  damage, and a PIT hit should still spin a car.
- [ ] **Lamps** (PR 1666). In a car, hold the brake while moving forward: the
  brake lamps light. Reverse with S (**pad:** X): the reversing lamps light
  and the brake lamps do not. Let the car roll backwards down a slope without
  reverse: no reversing lamps.
- [ ] **Tank steering** (PR 1667, **pad**). In a tank, push the stick a
  little across: it should turn gently; full across turns as hard as before.
  A drives forward and X back, as well as the stick. Keys drive as before.
- [ ] **Tank camera** (PR 1676, records a known issue, no game code changed).
  In a tank at the villa, look up and down quickly. Expect at most a brief
  dip below the floor, about a third of a second. A black view lasting
  clearly longer is a different fault; note it.
- [ ] **Radio** (PR 1668). While mission music is playing, go within reach of
  a radio until it takes over, then leave. The music from before should come
  back.

### D. Later contracts and the world

- [ ] **Hijack hold** (PR 1663). In a hijack that asks you to hold a button,
  the prompt should show progress while held, and letting go early should
  fail it.
- [ ] **Faction zone** (PR 1657). Walk or drive into a faction's restricted
  area and out again. `m2-alpha-mission.log` (not `play.log`) should have
  `trespass: entered faction zone …` and `left faction zone …`, ending
  `callback called`. Note what the HUD shows.
- [ ] **Cash and fuel** (PR 1657). Collect cash and fuel. Both should always
  read as whole numbers.
- [ ] **White roads** (issue 1646, nothing fixed). From high ground, note any
  road drawn white. Does it stay white when you reach it? Is it more than
  1,000 m off? Is the ground beside it pale too? Note the place, time of day
  and weather, take a screenshot and keep the log.

## Included, with nothing to play

| Branch | PR | Head | Why |
|---|---|---|---|
| `cez/ad8db147` | 1664 | `3f45874a` | a test's AI time budget |
| `cez/f04dae65` | 1672 | `5a652ba2` | a note on a GPU test crash |
| `cez/d93ff5f1` | 1675 | `36677cf6` | `cargo xtask check-files` |
| `cez/8b412baf` | replaces 1674 | `0f16c273` | docs |

## All included branches, in merge order

| Branch | PR | Head |
|---|---|---|
| `cez/c99b2a21` | 1673 | `f4305c85` |
| `cez/a270abd6` | 1671 | `07cd00f2` |
| `cez/c173f5d5-radio` | 1668 | `a9f36f49` |
| `cez/c173f5d5-tank-steering` | 1667 | `a9205fc8` |
| `cez/c173f5d5-lamps` | 1666 | `5d552c95` |
| `cez/f367fba6` | replaces 1665 | `4b79b530` |
| `cez/4e77d526` | 1660 | `4ce0e4e1` |
| `cez/1bbc415e` | 1659 | `c14b0241` |
| `cez/6e3545ab` | 1658 | `c2cb949c` (already inside `cez/4e77d526`) |
| `cez/lua-natives-refresh` | 1657 | `f593be2b` |
| `cez/b65126e5` | 1663 | `2be69f56` |
| `cez/ad8db147` | 1664 | `3f45874a` |
| `cez/f04dae65` | 1672 | `5a652ba2` |
| `cez/22da60d8` | 1676 | `82d34c08` |
| `cez/d93ff5f1` | 1675 | `36677cf6` |
| `cez/8b412baf` | replaces 1674 | `0f16c273` |
| `cez/3afdb7ce` | issue 1646 | `bbb195a9` |

Started from `origin/main` at `2eceef15`. Two merges conflicted in
`docs/fidelity/GAPS.md` only and were resolved keeping both sides
(`cez/8b412baf`, `cez/3afdb7ce`); its removal of duplicated table rows is
kept.

## Left out

| Branch | PR | Head | Why |
|---|---|---|---|
| `cez/4fde1fa8` | 1677 (replaces 1670) | `38a7d16f` | Code conflict in `crates/m2-engine/src/physics.rs` with `cez/c99b2a21` (both add fields at the same place in `Physics::new`). Not resolved here. |

So **do not test** PR 1677 with this build: a support plane or drop called to a
point over a far hill still takes its height from your feet, as on main.
