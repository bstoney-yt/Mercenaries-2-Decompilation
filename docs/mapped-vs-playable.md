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
  The play tests of December found faults in most of the systems the notes
  call ported or done (section 3).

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
  from 2026-12-01. Both totals include names given in Ghidra: 2,742 is "all
  sources together", and 2,203 without those names (line 25). Lines 155 and
  298-300 read as if names were first counted on 2026-12-05; they were not.
- What does differ is the log between the two. It adds up functions "newly
  cited" (line 30) and stood at 11,052 on 2026-12-03; the full count two days
  later gave 12,137. So the last step is partly a recount, and the log does
  not say how much.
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
- No full night is published after 2026-12-18, though 44 pull requests have
  merged since that build. Single bot runs of 2026-12-23/24, at `2eceef15`,
  are noted for AllCon001, ChiCon002, PmcCon013 and PmcCon018. None is
  recorded as completing ([note](autoplay-stuck-allcon001-chicon002.md) 3-6,
  [note](autoplay-chicon002-bounce.md) 22-26,
  [note](pmccon013-018-autoplay.md) 21-27).
- Eleven timed races and wagers are not played by the bot at all
  (nightly-autoplay.md 74).
- The 11 rated playable with gaps are those the bot completed on all three
  nights of 12-15 to 12-17. None can be rated playable from the bot's
  summary, because it doesn't say how often the bot hopped
  ([BETA_ROADMAP.md](BETA_ROADMAP.md) 57-61). So the 0 means "not shown", not
  "shown to fail".
- **People.** The play tests of 2026-12-16/17 and 2026-12-24 mostly recorded
  faults. One completion by a player is noted: OilCon021 on 2026-12-24
  (commit `000d5885`), after which the faction's gate stayed shut.
- A story playthrough with the skip off was "Never attempted" on 2026-10-26,
  the date of that assessment (BETA_READINESS.md 3, 131). No later record of
  one was found.

**No system has a recorded play test saying that it works as a whole.** What
play shows for a system is, at best, that contracts using it completed.

## 3. System by system

"Notes" is the rating in coverage.md, with FEATURES.md where it differs.
Mapping is not measured by system, so it has no column. Completed contracts
in section 2 use many of these systems, but no record credits a system with
passing.

The play columns come from a full pass, on 2026-12-25, over the public issues
that are not nightly breaks (17 fault reports open, 50 closed), the fidelity
records and gap notes, and the open drafts. "Open" means the report is open or
its fix has no recorded play check. "Closed" lists issues closed as fixed.
Among those issues only 1525 and 1558 hold an in-game check of the fix, by the
bot or on the developer's machine; none holds a player's retest.
Row numbers are those of section 4.

| System | Notes | Open play reports | Closed reports |
|---|---|---|---|
| Physics step | ported | None found | 1528 (cars launched by small props) |
| Vehicle drive | ported; FEATURES partial | 1543, 1642, 1643, 1644 (rows 31-34) | 1052, 1526, 1551 |
| Helicopters, deliveries, winch | partial, site ported; FEATURES done | Row 19 | 1524, 1525 |
| Hijack | partial; FEATURES done | Row 16 | 1544 |
| On-foot movement | ported | 1553 (row 28) | 1053, 1054, 1515, 1531, 1556, 1557 |
| Camera | ported; FEATURES partial | Rows 14, 15; 1550, 1554 (rows 35, 36) | 1051, 1519 |
| Melee | ported | None found | None found |
| Ragdoll and get-up | ported; FEATURES partial | Row 30, if a blast's knockdown is the cause | 1516, seen in a scripted recording |
| Weapons, homing | ported | Rows 24, 42 | 1512, 1514, 1527, 1534, 1540, 1541, 1549, 1558 |
| Explosions, destruction | ported | Row 30 | 1542, 1545, 1601 |
| Soldier AI | ported | Row 41 (few soldiers put out) | 1538 |
| Pursuits and standing | ported, site partial | Row 23 | None found |
| Traffic and civilians | ported; FEATURES done | Rows 13, 41; 1641 (row 2) | None found |
| Hibernation | ported | None found | 1530 (vehicles left standing) |
| World streaming | ported | Row 26; 1547, 1646 (rows 37, 39) | None found |
| Missions and natives | ported, site partial | Rows 14, 20, 23 | 1521 (softlock), 1555 |
| Economy, shops, support, strikes | partial; FEATURES done | Row 17 | 1533 |
| UI, HUD, PDA | ported | Rows 18, 21, 22; 1548, 1639, 1640 (rows 27, 38) | 1535, 1539 |
| Saves and profile | ported | None found; no save and reload through the story is recorded | None found |
| Music and sound | ported | Rows 24, 25; 1640 | 1522, 1523, 1536, 1537 |
| Renderer effects | ported | 1602, 1648 (rows 29, 40) | 1048-1050, 1513, 1517, 1518, 1532, 1546, 1552 |
| Co-op and online | missing (parked) | Not compared here | Not compared here |

"None found" is not a pass. Issues 1044 to 1055 were seen in recordings of the
bot, not by a player; two closed issues, 1055 and 1529, were not faults, and
1044 (a person riding on top of an APC) belongs to seats, which has no row.
Issue 698 also lists 32 merged fixes as "waiting for a playtest".

## 4. The differences

Each row gives the system, what the notes say, what the code or play shows,
and the evidence. "Not play checked" is what the fixing commit or gap note
itself says. The issues, commits and gap notes named here are the record of
the play faults; recordings and logs are not in the repository. Bare numbers
after "issue" or "draft" are the project's public issues and pull requests.

### 4a. Rated ported or done, with a part missing in the code

| # | System | Notes say | Code shows | Evidence |
|---|---|---|---|---|
| 1 | Traffic at junctions | ported (coverage.md 247), done (FEATURES.md 125) | Cars pick turns but obey no stop lines, lights or yields, and destroyed roads don't close. The code says no layer holds the data; the notes since found that the game builds it from `PopulationFlow` | `crates/m2-alpha/src/roads.rs` 39, `crates/m2-engine/src/road_driver.rs` 29; [roads.md](fidelity/roads.md) 72-86, 253-263; draft 1655 |
| 2 | Civilian casualties | done in code (FEATURES.md 103), ported (coverage.md 247) | The port's casualty test returns when the hit leaves the person dead, so a killing hit is not counted there. The play test of 12-17 saw no reaction and no penalty. Changed 2026-12-26, not yet played: [civilians-struck.md](fidelity/gaps/civilians-struck.md) | `crates/m2-alpha/src/npc.rs` 3187-3200; issue 1641; draft 1654 |
| 3 | Air strikes | done (FEATURES.md 67); coverage.md 251 says partial | `time` and `proximity` fuses are read as `Other` and go off on impact. A flyby with no speed given gets 0, raised to 1 m/s, where the 360's default is 200. Changed 2026-12-28, not yet played: [strike-fuses-and-flyby.md](fidelity/gaps/strike-fuses-and-flyby.md) | `crates/m2-game/src/airstrike.rs` 69, 218; `crates/m2-alpha/src/strikes.rs` 433, 583; GAPS.md 154; draft 1653 |
| 4 | Hijack hold test | done (FEATURES.md 80); coverage.md 238 says partial | The port reports only success; the 360 also sends progress, and failure on release. Ported 2026-12-28, no shipped hijack uses it: [note](fidelity/gaps/hijack-hold-and-tank-steering.md) | `crates/m2-game/src/hijack.rs` 359; [player-hijack-and-melee.md](fidelity/player-hijack-and-melee.md) 135, 191; draft 1663 |
| 5 | Tank hijack steering | done, as above | The script's command is queued, and the game program never reads it. Ported 2026-12-28, not yet played (same note) | `crates/m2-game/src/vehicle_state.rs` 77, 417; no reference in `crates/m2-alpha` |
| 6 | Trespass zones | coverage.md 251 leaves it out of what is open | The scripts' trespass callback is stored and never called: there is no detector. Changed 2026-12-28, not yet played: [trespass-detector.md](fidelity/gaps/trespass-detector.md) | `crates/m2-game/src/ported_init.rs` 142-148; [economy.md](fidelity/economy.md) 396-406; draft 1657 |
| 7 | Invincible people and things | natives ported (coverage.md 250) | `Object.SetInvincible` (23 script sites) acts only on the player. For anyone else it is written to a log | `crates/m2-alpha/src/mission.rs` 5446-5452; GAPS.md 1165 |
| 8 | Camera | ported (coverage.md 240) | Not ported: turret aim assist, the car camera's own drift back, the helicopter camera's yaw lag. `Camera.SetYaw` has no effect | `crates/m2-engine/src/pad_camera.rs` 493, 1090, 1219; `crates/m2-game/src/api.rs` 3914 |
| 9 | Helicopter orders | AI ported (coverage.md 245) | A helicopter told to follow a path is refused, so JetCon001's attack helicopter fails that order at once. Corrected 2026-12-28: by the code JetCon001's was not refused but never loaded, and its order never ended. Changed, not yet played: [helicopter-path-order.md](fidelity/gaps/helicopter-path-order.md). One flying to a point stuck to a building it touched (#1753): corrected 2026-12-28, not yet played: [helicopter-against-a-building.md](fidelity/gaps/helicopter-against-a-building.md) | `crates/m2-alpha/src/mission.rs` 11341-11343; GAPS.md 1902 |
| 10 | Pursuits | ported (coverage.md 246) | Gunners' lead and line-of-fire checks are not ported. The rule that removes waiting pursuers out of sight acts only on those she puts out of a pursuit's car or tank ([gap note](fidelity/gaps/unseen-waiting-pursuers.md)) | `crates/m2-alpha/src/pursuers.rs` 45; GAPS.md 90 |
| 11 | Vehicle weapons | ported (coverage.md 243) | Vehicle launchers, missile pods and cannons, other than a tank's, never run out. Changed 2026-12-28, not yet played: they hold their clips and stay empty until the vehicle takes ammunition; left: [vehicle-launcher-ammo.md](fidelity/gaps/vehicle-launcher-ammo.md) | GAPS.md 2003-2006 |
| 12 | Vehicle smoke and fire | renderer effects ported (coverage.md 255) | Emitters on the meshes of vehicles and people are not done, by the same row's own words | coverage.md 255; draft 1652 |

### 4b. Rated ported or done, and wrong in play

Dates are those of the play test: 12-16, 12-17 or 12-24. Where the cause was
not traced there is no line of code to give; the row then says so, and gives
the line of the note that makes the claim and the public report. A cited fix
is on `main` unless it is called a draft.

| # | System | Notes say | Play shows | Evidence and state of the fix |
|---|---|---|---|---|
| 13 | Traffic | done (FEATURES.md 125) | 12-24: boarding one pickup made its spawner ask 1,341 times; 393 vehicles, 2 frames a second | `crates/m2-alpha/src/traffic.rs` 84-94, 345 (the vehicle is now noted by body); commit `bcd92316`, not run with game data |
| 14 | Briefing camera | ported (coverage.md 240) | 12-24: view at floor level, contact missing, lines silent | [Note](fidelity/gaps/U7-hq-briefings.md) 3-13; `crates/m2-alpha/src/mission.rs` 12668, 12709; the camera's axis and the clips' roots corrected from the 360 code ([note](fidelity/gaps/hq-briefing-camera-axis-and-root.md)); not play checked |
| 15 | Vehicle camera | ported (coverage.md 240) | 12-24: turning vehicles jitter | [Note](fidelity/gaps/turning-vehicle-jitter.md) 3-7, 52-55; `crates/m2-engine/src/pad_camera.rs` 756; cars changed, not play checked; tanks and helicopters not explained |
| 16 | Hijack camera | changed, not play checked | 12-16 and 12-24: far off, on the wrong side, she can't be seen (issues 1544, 1742) | [Note](fidelity/gaps/hijack-camera.md); `crates/m2-alpha/src/hijack_camera.rs`. The seat's camera, brought near and turned where she is seen (invented); the 360's own is **Unknown** |
| 17 | Support menu | done (FEATURES.md 66) | 12-24: opened empty in OilCon002 | [Note](fidelity/gaps/support-menu-list.md) 3-30, 90, 99; `crates/m2-alpha/src/gamehud.rs` 4850, `crates/m2-alpha/src/ui.rs` 1075; the list is invented, thrown smoke still not drawn; not play checked |
| 18 | Transit map | UI ported (coverage.md 252) | 12-24: the player could neither see nor answer it. Only the bot could, so its runs hid the fault | [Note](fidelity/gaps/transit-map.md) 3, 17-45; `crates/m2-alpha/src/mission.rs` 866, 896; an invented list, not the map; not play checked |
| 19 | Deliveries | done (FEATURES.md 68), ported (site) | 12-24: the delivery helicopter flew erratically | [Note](fidelity/gaps/helicopter-delivery.md) 10-28, 41-50, 103; `crates/m2-engine/src/heli_pilot.rs` 192, 722; release distance and hold are invented; not play checked |
| 20 | Death | done (FEATURES.md 47) | 12-24: she died and no script noticed: no fail screen, no sickbay | [death.md](fidelity/death.md) 213-216; `crates/m2-alpha/src/main.rs` 258, 2565 (the scripts' callback was off by default); commit `5b7aadd2`, not play checked |
| 21 | Subtitles | done (FEATURES.md 137) | 12-24: turned on, none shown | [Note](fidelity/gaps/subtitles-not-showing.md) 13-23, 48-52; `crates/m2-alpha/src/prompt_row.rs` 310, `crates/m2-alpha/src/flow.rs` 160; not play checked |
| 22 | Pause menu, Quit | done (FEATURES.md 131, 134) | 12-24: the third Quit in one session hung for at least 90 s | `crates/m2-alpha/src/main.rs` 16020-16031 (clearing the old world, inferred); commit `b741fb04`; no fix, draft 1720 only logs it. Leaving the menu also drops settings not accepted (subtitles note, 48-49) |
| 23 | Faction gates | partial (FEATURES.md 95) | 12-24: the gate stayed shut after OilCon021, blocking the next contract | `unheard_at_gate` in `crates/m2-game/src/api.rs` (the horn is now asked only in a vehicle, inferred); commit `000d5885`, "not confirmed fixed"; disguised as its faction, no horn asked ([note](fidelity/gaps/gates-disguise-and-horn.md)), not play checked |
| 24 | Shotgun sound | ported (coverage.md 243, 254) | 12-24: almost silent | [Note](fidelity/gaps/shotgun-shot-quiet.md) 3-5; `crates/m2-alpha/src/sound.rs` 3766; cause unknown, not fixed |
| 25 | Fire sounds | ported (coverage.md 254) | 12-24: fires loud enough to clip | [Note](fidelity/gaps/fire-sound-stacking.md) 3-34; `crates/m2-engine/src/audio.rs` 679; limit invented; not play checked |
| 26 | Ground and signs | streaming ported (coverage.md 249) | 12-24: white-grey ground. 12-17: wrong mountain textures (issue 1645), blank road signs (issue 1647) | [Note](fidelity/gaps/ground-textures.md) 3-5, 50-55; GAPS.md 1531-1541, 1578-1586; `crates/m2-engine/src/stream.rs` 1671, 2129; two cache faults fixed, not shown to be what was seen; signs not fixed |
| 27 | PDA map and GPS | ported (coverage.md 252) | 12-17: a waypoint doesn't stay set and its route is wrong (issue 1639); the panning sound goes on after the map stops (issue 1640) | Route: `crates/m2-alpha/src/gamehud.rs` 493, 907; sound: cause seen not established. Drafts 1658, 1660, 1707, not play checked |
| 28 | On-foot movement | ported (coverage.md 239) | 12-16, high severity: the hero glides with frozen legs, stuck in the jump's air loop (issue 1553) | `crates/m2-alpha/src/player.rs` 2428-2430; the fix, `7d9d1e17`, is on `main` and was not in the build played; needs a retest |
| 29 | Grass and bushes | renderer ported (coverage.md 255) | 12-16: they flicker close to the player (issue 1602) | `crates/m2-engine/src/stream.rs` 2627, `crates/m2-engine/src/scatter.rs` 40; partly fixed: the issue gives 9.7% of grass pixels flickering before and 7.2% after; draft 1637 |
| 30 | Satellite bomb and people | explosions ported (coverage.md 244) | 12-24: Carmona ends up above the cage that should hold him | GAPS.md 1153-1192 (P11); `crates/m2-alpha/src/game.rs` 7617; cause unknown, not fixed. Being knocked down and thrown is one candidate, the cage knocked loose another |
| 31 | Truck cargo, place | vehicle drive ported (coverage.md 236) | 12-17: cargo sits wrong, weapons appear under the vehicle (issue 1642) | GAPS.md 1084; `crates/m2-engine/src/physics.rs` 6599; commit `7fc845d2`, not reproduced with game data |
| 32 | Loaded truck, handling | as above | 12-17: suspension and handling feel wrong (issue 1643) | coverage.md 236 against the issue; not traced or measured, so no line of code; no fix |
| 33 | Truck cargo, crash | as above | 12-17: cargo stays in the bed after a hard crash (issue 1644) | [Note](fidelity/gaps/truck-cargo-crash.md): the bed is now the truck's own solid pieces and a crash shakes some goods out over it, more the faster it is (`crates/m2-engine/src/physics/cargo_bed.rs`); still too few against the 360 measured in Xenia from 25 m/s (jugs from 10 m/s); not play checked |
| 34 | Head-on crash | as above | 12-16: an oncoming jeep is thrown above the palms (issue 1543) | coverage.md 236 against the issue; not reproduced on later code, so no line of code; draft 1673 |
| 35 | Camera under the floor | ported (coverage.md 240) | 12-16: a black view from below the villa floor, for about 0.3 s (issue 1550) | `crates/m2-engine/src/camera_clear.rs` 179: the 360's own easing, kept by the owner's decision of 12-18. A known issue rather than a shown difference. The tank camera's rig and turning speed did differ from the 360 running and are changed, not play checked; at the villa's edge the port before the change differed from the 360 too (view fully up: pulled in to 4.64 m against 10.53), the changed one has not been run there ([note](fidelity/gaps/tank-camera-rig.md)) |
| 36 | Leaves over the camera | ported (coverage.md 240) | 12-16: huge leaves cover the view (issue 1554) | `crates/m2-engine/src/camera_clear.rs` 71: leaves within a metre are not drawn; trees draw one set of leaves, not two, and swap their flat stand-ins each in its own time; the 360 has no fade near the camera; needs a replay ([note](fidelity/gaps/leaves-at-the-camera.md)) |
| 37 | Loading wipe | streaming ported (coverage.md 249) | 12-16: the wipe uncovers a half-loaded world (issue 1547) | `crates/m2-alpha/src/loading.rs` 223. **Disputed:** the later frame-by-frame check in the issue found the world complete each time; draft 1671 |
| 38 | HUD texts | ported (coverage.md 252) | 12-16: "Saving" over the objective, subtitles over the car, pickup icons through walls (issue 1548) | "Saving" fixed (`f2f3965e`); the icons look faithful by the 360's rule (0x82378890, from the issue); subtitles start where the 360's code and data put them, 31.5% of a 16:9 width, below the prompt ([note](fidelity/gaps/subtitle-place.md)) |
| 39 | Distant roads | streaming ported (coverage.md 249) | 12-17: they draw white (issue 1646) | `crates/m2-engine/src/stream.rs` 2129 is a related fix, not shown to be the cause; draft 1680 says not reproduced |
| 40 | White line between vehicles | renderer ported (coverage.md 255) | 12-17: visible (issue 1648) | coverage.md 255 against the issue; not traced, so no line of code; no fix |
| 41 | Spawners | traffic ported (coverage.md 247), done (FEATURES.md 125) | 12-24: no vehicles and hardly a soldier at the UP HQ, few enemies at outposts | `crates/m2-alpha/src/traffic.rs` 49: an invented limit of 8 standing vehicles in the whole world, which roadblocks used up; draft 1721 |
| 42 | Armed jeeps | weapons ported (coverage.md 243) | 12-24: every jeep carries a machine gun | `crates/m2-engine/src/world.rs` 1259: a template with no weapon takes another's on the same model. A candidate cause only; draft 1701 |

### 4c. Script natives: answered is not the same as working

coverage.md 250 says every native a single-player script calls in play "runs
the 360's rule". Three separate facts sit under that sentence.

**Most have a function.** Of the 1,020 natives, 756 have one, 59 are empty on
the 360 too, and 205 have none. This was counted by building the port's
script state without game data and asking what each name holds; section 8
gives the program and how to run it. The table in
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
| `Sound.StopAndFlushAllSounds`, `Human.StopGrappling`, `Player.SetInPmc` | 2 each | Stored, never read | `crates/m2-game/src/ported_sys.rs` 79, 222, 159 |
| `Human.SetJostleEnabled`, `Object.StopAllAnimation`, `Graphics.SetGamma`, `Ai.AddSubject`, `Sound.SetHijackMusic` | 1 each | Stored, never read | ported_misc.rs 193, 205, 260, 310, 272 |
| `Player.SetSatelliteScanMode` | 1 | Stored, never read | `crates/m2-game/src/ported_init.rs` 160 |

"Never read" means that no other code in `m2-game`, `m2-engine` or
`m2-alpha` refers to the stored value or handles the command. How much each
one matters in play is **Unknown**: some may change little.

### 4d. Older record: speed

Not a finding of the December play tests, and no page rates it. The assessment
of 2026-10-26 (BETA_READINESS.md 3, 135) marks speed as failing: a median of 25
frames a second at 2560x1440 in the play test of 2026-10-22, not a controlled
run (lines 138, 205). The Beta asks for 60 at 1920x1080. No later controlled
measurement was found, so today's speed is **Unknown**.

## 5. Claims to correct

For the later task. Nothing here was changed.

### Claims that are too good

| Where | Says | Is |
|---|---|---|
| README.md 57, 109 | The bot plays every story contract each night | 41 of 52 since 2026-12-17, and no full night is published since 2026-12-18 |
| README.md 205 | `symbols/` tracks every identified function and its translation status | It holds none: `cargo xtask symbols` prints 0 functions |
| Site, `build.py` 912, 1476 | The bot plays every story contract each night | As above |
| Site, `build.py` 928, 985 | 23 of 41 completed at least once | Two of the 23 (PmcCon032, PmcCon033) are not among the 41. It is 21 of 41, or 23 of 52 |
| Site, `build.py` 983, 1108 | 41 contracts in the game | 52; the bot is given 41 |
| Site, `build.py` 1316 | Gameplay changes get an in-game check before they merge | Not so: `bcd92316`, `5b7aadd2`, `d1db0297` and `cde74798` merged saying that they were not run with the game's files |
| Site, open gaps | 30 open, none P1 | Read from the summary tables of GAPS.md, so it counts rows marked done and misses I2, P11 and R2, which is a P1. The nine notes in `fidelity/gaps/` are not read (`build.py` 292) |
| Site, "Still invented" | 35 | Bullets in one list of GAPS.md; one bullet can hold many. The support list and the transit list are not in it |
| FEATURES.md 47, 66, 67, 68, 80, 103, 125, 131, 134, 137 | done | See rows 1-5, 13, 17-22 and 41 |
| coverage.md 250 | Every native called in play runs the 360's rule | Section 4c |

### Claims that are out of date the other way

| Where | Says | Is |
|---|---|---|
| FEATURES.md 45 | Camera distances invented | The distances have been read; what is left is row 8 |
| FEATURES.md 75, 146-158 | Vehicle drive, movement on foot and the Flash renderer are the largest gaps | Their main parts are ported since (GAPS.md 102, coverage.md 236, 239, 252) |
| README.md 61 | The combat mover is being ported | Rated ported (coverage.md 245) |
| README.md 51 | Windows only | Linux builds have been play tested; the draft on this is 1719 |
| coverage.md 3, 24, 280 | 2,742 covered; 13 systems partial | 12,137 covered; 3 partial by its own table |
| coverage.md 155, 298-300 | The count includes Ghidra names from 2026-12-05 | The 2,742 of 2026-12-01 already did (lines 24-25) |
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
2. A play check of the fixes in 4b, and a player's retest of the reports
   already closed. Rows 20 (death) and 23 (gates) come first, as they can stop
   the story; then 28 (frozen legs), the one open report of high severity.
3. A new bot night on the current build, with hops shown beside each pass.

## 7. How this was checked, and its limits

- Read: the notes named above, the Rust sources, the messages of the commits
  named, the site as built from `a64c5372`, and, on 2026-12-25, the public
  issues with their comments and the open drafts.
- The native count comes from the program in section 8, which
  asks whether a function exists, not whether it is right. The seven object
  filter natives called as methods were not settled.
- **The game was not run, and the 360 program was not read again.** What the
  360 does is quoted from the notes.
- The function groups were not re-counted after 2026-12-05.
- The search was for gaps the scripts can reach. Systems with no row in 4a
  were not shown to be complete, so the list is a lower bound.
- Draft pull requests are named as open work, not as evidence of a result.

## 8. Counting the natives again

Save this as `crates/m2-game/examples/native_probe.rs`. It needs no game data
and is not kept in the repository. It takes each native's name from
[lua-native-calls.tsv](fidelity/lua-native-calls.tsv) and prints what the port's
script state holds under it, leaving out the stub that stands in for a member
not written.

```rust
use m2_game::mission::{GameData, Mission};

const PROBE: &str = "return function(path)
    local t = _G
    for part in string.gmatch(path, '[^.]+') do
        if type(t) ~= 'table' or rawget(t, '__m2_stub') then return 'none' end
        t = rawget(t, part)
    end
    return type(t) == 'function' and 'function' or 'none'
end";

fn main() {
    let mission = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
    let probe: mlua::Function = mission.lua().load(PROBE).eval().unwrap();
    let list = std::fs::read_to_string("docs/fidelity/lua-native-calls.tsv").unwrap();
    for line in list.lines().skip(1) {
        let c: Vec<&str> = line.split('\t').collect();
        let holds: String = probe.call(c[0]).unwrap();
        // The function the 360 leaves empty, whatever the port has there.
        let kind = if c[1] == "0x828280B0" {
            "empty"
        } else {
            &holds
        };
        println!("{kind}\t{}\t{}", c[0], c[4]);
    }
}
```

```text
cargo run -p m2-game --example native_probe > natives.txt
cut -f1 natives.txt | sort | uniq -c
awk -F'\t' '$1 == "none" && $3 > 0' natives.txt
```

The second line gives 59 `empty`, 756 `function` and 205 `none`. The third
lists 27 names that scripts call. Taken from it: `Sys.ToStringL` (Lua's own
`tostring` answered then; written since 2026-12-28,
`crates/m2-game/src/to_string.rs`), the eight `Gui._Marker*` (the scripts use the port's
`Marker`) and `FactionZone.Init`. That one is written
(`crates/m2-game/src/ported_init.rs` 45), but a mission puts the game's own zone
script under the same name (`crates/m2-game/src/mission.rs` 469-471), and without
game data that script is empty. That leaves the 17 of section 4c.
