# Mapped, ported, shown working: how the notes compare with the port

A comparison of what the notes say with what the playable port does, on
`main` at `a64c5372`, 2026-12-25. It answers one question: is nearly all
the code done?

It changes no other page. The corrections it calls for in the README,
[FEATURES.md](FEATURES.md) and the progress site are listed in section 5 and
are later work. Evidence levels are those of
[fidelity/README.md](fidelity/README.md). Line numbers are for `a64c5372`.

## 1. The short answer

**True for mapping, not for the port, and far from true for play.**

- **Mapped:** nearly done. 11,229 of the 12,581 gameplay, engine and audio
  functions (89%) are covered; the notes put the other 1,352 down to co-op
  and online code. Covered means found and cited or named. It does not mean
  written in Rust.
- **Ported:** most systems have their main rules in Rust: 17 of 22 are rated
  ported. That is a judgement for each system, not a count of functions, and
  several of the 17 still have missing or invented parts (section 4).
- **Shown working in play:** little. No contract of the 52 is rated
  playable. On the last recorded night a test bot, started straight in each
  contract, completed 17 of 41. No playthrough of the story is recorded.
  The play test of 2026-12-24 found faults in systems the notes call done.

## 2. Three figures, kept apart

None of these can be worked out from another, and they must not be added,
averaged or shown as one percentage.

| Figure | What it counts | Value | Measured | Source |
|---|---|---|---|---|
| **Mapped (cited)** | 360 functions with an address inside them cited in the repository or a pull request, or named by a person in Ghidra | 12,137 of 38,832 (31.3%) in the whole program; 11,229 of 12,581 (89%) in the three groups the game itself needs | 2026-12-05 | [coverage.md](coverage.md) 6-11, 168-178, 298-300 |
| **Ported** | Systems whose rules are rated as running in the port | 17 ported, 4 partial, 1 missing, of 22 | 2026-12-25, the live site | coverage.md 235-256, `tools/progress-site/build.py` 262 |
| **Shown working in play** | Contracts with a recorded result | 0 playable, 11 playable with gaps, 21 not yet, 20 unknown, of 52 | 2026-12-17 | [contracts-status.toml](contracts-status.toml) |

### Mapped

| Group | Covered | Of | |
|---|---|---|---|
| Gameplay | 8,216 | 9,296 | 88% |
| Engine | 2,493 | 2,586 | 96% |
| Audio | 520 | 699 | 74% |
| System, Havok, other middleware | 908 | 26,251 | 3% |

- The headline at the top of coverage.md (line 24) is still 2,742 (7.1%),
  from 2026-12-01. The later figure also counts names given in Ghidra (lines
  298-300), so the rise between the two is not all new work of one kind.
- On 2026-12-01, 1,737 functions were cited in Rust code (line 21). That was
  not measured again. A citation in Rust is not a port either: it is often a
  comment saying what is *not* ported.

### Ported

- **No count of ported functions exists.** `symbols/` is meant to hold one
  (README.md 205), but it is empty: its one file, `symbols/math.toml`, lists none.
- The hand ratings in coverage.md are 18 ported, 3 partial and 1 missing.
  The site then moves some by which pull requests and queue ranks have
  merged: helicopters up to ported; pursuits, and missions and natives, down
  to partial. A merge raises a rating; no play result does.
- 33 of the 38 ranks of the port queue are done. Open: 8, 12, 19, 34, 37.

### Shown working in play

Two kinds of evidence exist, and neither is a story playthrough.

- **The bot.** On its last recorded night, 2026-12-18 (build `b88da57460`,
  issue 1454),
  it completed 17 of the 41 contracts it played: VzaCon001, PmcCon002,
  PmcCon004, OilCon021, OilCon050, OilCon051, OilCon052, GurCon050,
  GurCon052, GurCon053, PirCon051, AllCon050, AllCon052, ChiCon009,
  ChiCon050, ChiCon051, ChiCon053. Each run jumps into its contract with the
  scripts' developer skip ([BETA_READINESS.md](BETA_READINESS.md) 80), and
  where the bot is stuck it may hop ahead, a test shortcut
  ([nightly-autoplay.md](nightly-autoplay.md) 28).
- No night is recorded after 2026-12-18, though 44 pull requests have merged
  since that build. Eleven timed races and wagers are not played by the bot
  at all (nightly-autoplay.md 74).
- **People.** The play tests of 2026-12-16/17 and 2026-12-24 mostly recorded
  faults. One completion by a player is noted: OilCon021 on 2026-12-24
  (commit `000d5885`), after which the faction's gate stayed shut.
- A story playthrough with the skip off is "Never attempted"
  (BETA_READINESS.md 131).

**No system has a recorded play test saying that it works as a whole.** What
play shows for a system is, at best, that contracts using it completed.

## 3. System by system

"Notes" is the rating in coverage.md, with FEATURES.md where it differs.
Mapping is not measured by system, so it has no column. Completed contracts
in section 2 use many of these systems, but no record credits a system with
passing. "Nothing recorded" means neither a fault nor a pass was found.

| System | Notes | What play shows |
|---|---|---|
| Physics step | ported | Nothing recorded |
| Vehicle drive | ported; FEATURES partial | Fault: a jeep thrown in a head-on crash (issue 1543) |
| Helicopters, deliveries, winch | partial, site ported; FEATURES done | Fault 12-24; fix not play checked |
| Hijack | partial; FEATURES done | View reported broken 12-24; no note or fix in the repository |
| On-foot movement | ported | Nothing recorded |
| Camera | ported; FEATURES partial | Faults 12-17 and 12-24; fixes not play checked |
| Melee | ported | Nothing recorded |
| Ragdoll and get-up | ported; FEATURES partial | Nothing recorded |
| Weapons, homing | ported | Fault 12-24: shotgun almost silent, not fixed |
| Explosions, destruction | ported | Nothing recorded |
| Soldier AI | ported | Nothing recorded for the system alone |
| Pursuits and standing | ported, site partial | Fault 12-24: gate stayed shut; fix not confirmed |
| Traffic and civilians | ported; FEATURES done | Faults 12-17 and 12-24; traffic fix not play checked |
| Hibernation | ported | Nothing recorded |
| World streaming | ported | Faults: wrong ground textures; fix not play checked |
| Missions and natives | ported, site partial | 17 of 41 completed by the bot; no story run |
| Economy, shops, support, strikes | partial; FEATURES done | Fault 12-24: support menu empty; fix not play checked |
| UI, HUD, PDA | ported | Faults 12-24: transit map, subtitles, Quit |
| Saves and profile | ported | No save and reload through the story recorded |
| Music and sound | ported | Fault 12-24: fire sounds stacking; fix not play checked |
| Renderer effects | ported | Nothing recorded |
| Co-op and online | missing (parked) | Not compared here |

## 4. The differences

Each row gives the system, what the notes say, what the code or play shows,
and the evidence. "Not play checked" is what the fixing commit or gap note
itself says. The commits and gap notes named here are the record of the play
faults; the reports themselves are not in the repository.

### 4a. Rated ported or done, with a part missing in the code

| # | System | Notes say | Code shows | Evidence |
|---|---|---|---|---|
| 1 | Traffic at junctions | ported (coverage.md 247), done (FEATURES.md 125) | Cars pick turns but obey no stop lines, lights or yields, and destroyed roads don't close. The code says no layer holds the data; the notes since found that the game builds it from `PopulationFlow` | `crates/m2-alpha/src/roads.rs` 39, `crates/m2-engine/src/road_driver.rs` 29; [roads.md](fidelity/roads.md) 72-86, 253-263; draft 1655 |
| 2 | Civilian casualties | done in code (FEATURES.md 103), ported (coverage.md 247) | The port's casualty test returns when the hit leaves the person dead, so a killing hit is not counted there. The play test of 12-17 saw no reaction and no penalty | `crates/m2-alpha/src/npc.rs` 3187-3200; issue 1641; draft 1654 |
| 3 | Air strikes | done (FEATURES.md 67); coverage.md 251 says partial | `time` and `proximity` fuses are read as `Other` and go off on impact. A flyby with no speed given gets 0, raised to 1 m/s, where the 360's default is 200 | `crates/m2-game/src/airstrike.rs` 69, 218; `crates/m2-alpha/src/strikes.rs` 433, 583; GAPS.md 154; draft 1653 |
| 4 | Hijack hold test | done (FEATURES.md 80); coverage.md 238 says partial | The port reports only success; the 360 also sends progress, and failure on release | `crates/m2-game/src/hijack.rs` 359; [player-hijack-and-melee.md](fidelity/player-hijack-and-melee.md) 135, 191; draft 1663 |
| 5 | Tank hijack steering | done, as above | The script's command is queued, and the game program never reads it | `crates/m2-game/src/vehicle_state.rs` 77, 417; no reference in `crates/m2-alpha` |
| 6 | Trespass zones | coverage.md 251 leaves it out of what is open | The scripts' trespass callback is stored and never called: there is no detector | `crates/m2-game/src/ported_init.rs` 142-148; [economy.md](fidelity/economy.md) 396-406; draft 1657 |
| 7 | Invincible people and things | natives ported (coverage.md 250) | `Object.SetInvincible` (23 script sites) acts only on the player. For anyone else it is written to a log | `crates/m2-alpha/src/mission.rs` 5446-5452; GAPS.md 1165 |
| 8 | Camera | ported (coverage.md 240) | Not ported: turret aim assist, the car camera's own drift back, the helicopter camera's yaw lag. `Camera.SetYaw` has no effect | `crates/m2-engine/src/pad_camera.rs` 493, 1090, 1219; `crates/m2-game/src/api.rs` 3914 |
| 9 | Helicopter orders | AI ported (coverage.md 245) | A helicopter told to follow a path is refused, so JetCon001's attack helicopter fails that order at once | `crates/m2-alpha/src/mission.rs` 11341-11343; GAPS.md 1902 |
| 10 | Pursuits | ported (coverage.md 246) | Gunners' lead and line-of-fire checks are not ported. The rule that removes waiting pursuers out of sight is not wired in | `crates/m2-alpha/src/pursuers.rs` 45; GAPS.md 90 |
| 11 | Vehicle weapons | ported (coverage.md 243) | Vehicle launchers, missile pods and cannons, other than a tank's, never run out | GAPS.md 2003-2006 |
| 12 | Vehicle smoke and fire | renderer effects ported (coverage.md 255) | Emitters on the meshes of vehicles and people are not done, by the same row's own words | coverage.md 255; draft 1652 |

### 4b. Rated ported or done, and wrong in play

| # | System | Notes say | Play shows | Fix |
|---|---|---|---|---|
| 13 | Traffic | done (FEATURES.md 125) | 12-24: boarding one pickup made its spawner ask 1,341 times; 393 vehicles, 2 frames a second | `bcd92316`, not run with game data |
| 14 | Briefing camera | ported (coverage.md 240) | 12-24: view at floor level, contact missing, lines silent | `929bc795`, [note](fidelity/gaps/U7-hq-briefings.md); not play checked, camera axis inferred |
| 15 | Vehicle camera | ported (coverage.md 240) | 12-24: turning vehicles jitter | [Note](fidelity/gaps/turning-vehicle-jitter.md): cars changed, not play checked; tanks and helicopters not explained |
| 16 | Hijack camera | ported or partial | Reported broken 12-24. This rests on the report alone: the repository has no note of it | None found |
| 17 | Support menu | done (FEATURES.md 66) | 12-24: opened empty in OilCon002 | `cde74798`, [note](fidelity/gaps/support-menu-list.md): the list is invented, thrown smoke still not drawn; not play checked |
| 18 | Transit map | UI ported (coverage.md 252) | 12-24: the player could neither see nor answer it. Only the bot could, so its runs hid the fault | `d1db0297`, [note](fidelity/gaps/transit-map.md): an invented list, not the map; not play checked |
| 19 | Deliveries | done (FEATURES.md 68), ported (site) | 12-24: the delivery helicopter spun near its drop point | [Note](fidelity/gaps/helicopter-delivery.md): release distance and hold are invented; not play checked |
| 20 | Death | done (FEATURES.md 47) | 12-24: she died and no script noticed: no fail screen, no sickbay. The callback was off by default | `5b7aadd2`, [death.md](fidelity/death.md) 213; not play checked |
| 21 | Subtitles | done (FEATURES.md 137) | 12-24: none shown | [Note](fidelity/gaps/subtitles-not-showing.md): changed; not play checked |
| 22 | Pause menu, Quit | done (FEATURES.md 131, 134) | 12-24: the third Quit in one session hung for at least 90 s. Closing the menu also drops other settings not accepted | None merged; commit `b741fb04`, draft 1720 |
| 23 | Faction gates | partial (FEATURES.md 95) | 12-24: the gate stayed shut after OilCon021, blocking the next contract | `000d5885`, "not confirmed fixed" |
| 24 | Shotgun sound | ported (coverage.md 243, 254) | 12-24: almost silent | [Not fixed](fidelity/gaps/shotgun-shot-quiet.md) |
| 25 | Fire sounds | ported (coverage.md 254) | 12-24: many fires stack | [Note](fidelity/gaps/fire-sound-stacking.md): limit invented; not play checked |
| 26 | Ground and signs | streaming ported (coverage.md 249) | White-grey ground, wrong mountain textures, blank road signs (issues 1645, 1647) | [Note](fidelity/gaps/ground-textures.md): two cache faults fixed, not shown to be the cause of what was seen |
| 27 | PDA map and GPS | ported (coverage.md 252) | Faults in the 12-17 play test (issues 1639, 1640) | Draft 1707 |
| 28 | Speed | no rating | Median 25 frames a second at 2560x1440, uncontrolled; the Beta asks for 60 at 1920x1080 | BETA_READINESS.md 135; the controlled test was never run |

### 4c. Script natives: answered is not the same as working

coverage.md 250 says every native a single-player script calls in play "runs
the 360's rule". Three separate facts sit under that sentence.

**Most have a function.** Of the 1,020 natives, 756 have one, 59 are empty on
the 360 too, and 205 have none. This was counted by building the port's
script state without game data and asking what each name holds. The table in
[lua-natives.md](fidelity/lua-natives.md) (121-129: 721 written, 259 call
sites unanswered) is older than the code.

**Seventeen that scripts call have none** (25 call sites), leaving out names
the scripts define for themselves or that Lua answers:

- nine `Net` natives, 17 sites, left on purpose as online only. One of them,
  `Net.SendEvent_TeleportPlayerToHardPoint`, *is* called in single-player;
  the scripts' own move gets her there (lua-natives.md 201-207);
- `Gui.OnShellLoaded`, `Player.SetAvailableCostumes`, `Sys.GetShellCode`,
  `Sys.StartSingleplayer`, one site each;
- four radar objective animations, one site each, which the HUD does itself.

lua-natives.md 261 says 18; `Gui.FindGuiLocation` has been ported since
(`crates/m2-game/src/gui_location.rs` 123).

**Some that have a function do nothing the player can see.** They check and
keep what the script asked, and nothing acts on it. These are not counted as
gaps anywhere.

| Native | Script sites | What happens | Evidence |
|---|---|---|---|
| `Object.FadeOut` | 13 | The timer and the removal work; the fade is not drawn | `crates/m2-game/src/api.rs` 4967 |
| `Ai.SetHaste` | 6 | Queued, never read | api.rs 6666 |
| `Camera.SetYaw` | 5 | Queued, never read | api.rs 3914 |
| `Pg.EnableIntersection` | 2 | Queued, never read | api.rs 4716 |
| `Graphics.SetShadowBaseDistance` | 4 | Queued; only its own getter reads it back | `crates/m2-game/src/ported.rs` 95 |
| `Sys.SetTimeScale` | 1 | Stored; no clock uses it | `crates/m2-game/src/ported_misc.rs` 151, `script_time.rs` 32 |
| `Sound.StopAndFlushAllSounds`, `Human.StopGrappling`, `Player.SetInPmc` | 2 each | Stored, never read | `crates/m2-game/src/ported_sys.rs` |
| `Human.SetJostleEnabled`, `Object.StopAllAnimation`, `Graphics.SetGamma`, `Ai.AddSubject`, `Sound.SetHijackMusic` | 1 each | Stored, never read | ported_misc.rs |
| `Player.SetSatelliteScanMode` | 1 | Stored, never read | `crates/m2-game/src/ported_init.rs` 160 |

"Never read" means that no other code in `m2-game`, `m2-engine` or
`m2-alpha` refers to the stored value or handles the command. How much each
one matters in play is **Unknown**: some may change little.

## 5. Claims to correct

For the later task. Nothing here was changed.

### Claims that are too good

| Where | Says | Is |
|---|---|---|
| README.md 57, 109 | The bot plays every story contract each night | 41 of 52 since 2026-12-17, and no night is recorded since 2026-12-18 |
| README.md 205 | `symbols/` tracks every identified function and its translation status | It holds none: `cargo xtask symbols` prints 0 functions |
| Site, `build.py` 912, 1476 | The bot plays every story contract each night | As above |
| Site, `build.py` 928, 985 | 23 of 41 completed at least once | Two of the 23 (PmcCon032, PmcCon033) are not among the 41. It is 21 of 41, or 23 of 52 |
| Site, `build.py` 983, 1108 | 41 contracts in the game | 52; the bot is given 41 |
| Site, `build.py` 1316 | Gameplay changes get an in-game check before they merge | Not so: `bcd92316`, `5b7aadd2`, `d1db0297` and `cde74798` merged saying that they were not run with the game's files |
| Site, open gaps | 30 open, none P1 | Read from the summary tables of GAPS.md, so it counts rows marked done and misses I2, P11 and R2, which is a P1. The nine notes in `fidelity/gaps/` are not read (`build.py` 292) |
| Site, "Still invented" | 35 | Bullets in one list of GAPS.md; one bullet can hold many. The support list and the transit list are not in it |
| FEATURES.md 47, 66, 67, 68, 80, 103, 125, 131, 134, 137 | done | See rows 1-5, 13 and 17-22 |
| coverage.md 250 | Every native called in play runs the 360's rule | Section 4c |

### Claims that are out of date the other way

| Where | Says | Is |
|---|---|---|
| FEATURES.md 45 | Camera distances invented | The distances have been read; what is left is row 8 |
| FEATURES.md 75, 146-158 | Vehicle drive, movement on foot and the Flash renderer are the largest gaps | Their main parts are ported since (GAPS.md 102, coverage.md 236, 239, 252) |
| README.md 61 | The combat mover is being ported | Rated ported (coverage.md 245) |
| README.md 51 | Windows only | Linux builds have been play tested; the draft on this is 1719 |
| coverage.md 3, 24, 280 | 2,742 covered; 13 systems partial | 12,137 covered; 3 partial by its own table |
| GAPS.md 1602 | The ground correction is an unmerged draft (1686) | It merged through 1711 |
| `script_time.rs` 32 | `Sys.SetTimeScale` isn't ported | It is stored, and still has no effect |

FEATURES.md was written on 2026-11-26 and says that nothing in it was checked
by playing (lines 4, 25-28). Its "done" means that the code exists.

### What the site lacks

The systems page shows a rating and no play result, so "ported" reads as
"works". A separate column for play, saying "nothing recorded" where that is
so, would keep the figures apart.

## 6. What would settle the third figure

1. One run of the story from a new game with the developer skip off.
2. A play check of the fixes in 4b. Rows 20 (death) and 23 (gates) come
   first, as they can stop the story.
3. A new bot night on the current build, with hops shown beside each pass.

## 7. How this was checked, and its limits

- Read: the notes named above, the Rust sources, the messages of the commits
  named, the public nightly issue, and the site as built from `a64c5372`.
- The native count came from a throwaway test program, not committed. It
  asks whether a function exists, not whether it is right. The seven object
  filter natives called as methods were not settled.
- **The game was not run, and the 360 program was not read again.** What the
  360 does is quoted from the notes.
- The function groups were not re-counted after 2026-12-05.
- The search was for gaps the scripts can reach. Systems with no row in 4a
  were not shown to be complete, so the list is a lower bound.
- Draft pull requests are named as open work, not as evidence of a result.
