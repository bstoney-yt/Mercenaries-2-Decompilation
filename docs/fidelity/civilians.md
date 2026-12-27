# Civilians: passers-by, panic and flight, and the player's on-foot extras

This page maps the 360 program's pedestrian brain (`AIPed`): how
passers-by are given one, how they walk, chat and idle, what makes them
panic (gunfire, impacts, damage, a fast car, a falling building), and how
the panic runs (cower, run, run aside, fake dead, watch). It also says
what the port already has for the player's melee and swimming, and that
no vault or ledge climb was found.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `civilians-2026-12-02`). Event and animation names were
found by hashing guesses; the others are given by value.

## Already in the port

| What | 360 | Port |
|---|---|---|
| A civilian's casualty meter (100, knocked down under 1) | 0x822D7D50, 0x822D9990 | `npc.rs` |
| Areas' traffic and passers-by (`PopulationDensity` regions, lists, priority) | read from the data only | `population.rs` |
| Spawners (`PopulationSimpleSpawner`), path spawners; the engine in [spawners.md](spawners.md) | 0x82242048, 0x822413A0 | `population.rs`, `npc.rs` |
| Melee bash (who is struck, `MeleeBash` cells) | 0x8222A828, 0x8222AFE8, 0x8222B2E8 and others | `m2-engine` `melee.rs`, `combat.rs` |
| Swimming (in at half standing height, gaits `SwimWalkSpeed`...) | 0x82171330, 0x821715F8, 0x82177830, schema 0x823EAE98 | `player.rs`, `npc.rs`, `hero_action.rs` |
| Ladders | see [usables.md](usables.md) | `ladder.rs` |

## No vault or ledge climb

The program's strings have no vault, mantle, ledge or hurdle names, and
the only climbing code found is the ladder (`ControllerLadder`). Inferred:
the shipped game has no vault or ledge climb; low walls are jumped.

## Who gets a pedestrian brain

People placed by the population system carry a slot word whose top four
bits say what brain they get (`Population_SetBrainKind` 0x822F8AA8,
`Population_ApplyBrain` 0x822F9F38). Traced:

| Kind | Brain |
|---|---|
| 1 | a driver's brain (6,184 bytes; counted at 0x831342B4) |
| 2 | another AI brain (2,000 bytes; Inferred: a soldier's) |
| 3 | a pedestrian (`AIPed`) |

For kind 3 the object is added to the pedestrian list (`AIPed_Add`
0x823045A0): at most **512** at once (list 0x82F13380, count 0x831342D4).
If the object was asked to flee before it got its brain, it panics as soon
as it gets one. `AIPed_Remove` (0x823046B8) takes it off again when the
population drops it. `Population_RebuildBrains` (0x822FAB50) re-applies
every slot.

Open: where the `PopulationDensity` counts are read. The only code found
reading its table (0x83654414) is the generic component code and the
spawn routine 0x82405920; the address search can miss other forms.
`population.rs`'s reading of the two counts (vehicles, people) stays
Inferred from samples.

Round 81: answered. `Population_ZoneCounts` 0x82233B88 reads the zone's
+0x24 (vehicles) and +0x28 (people) for each viewer, and
`Population_TopUp` 0x82266090 spawns passers-by to the people count. See
[population-density.md](population-density.md). Traced.

## The brain (`AIPed_Create` 0x823041C8)

A pedestrian brain is a small state machine. Traced: its parts are
`HighLevel`, a path follower, `HeadLook` and `UpdateLOD`. `HighLevel`
(0x82303A70) chooses between:

- `FakeDead`, `Flee` (with `Cower`, `RunInPanic` and `RunInDir`),
  `WatchPanic`;
- `LivingWorldObject` (`GoThere`, then `DoIt`): using an object in the
  world;
- `WalkTheSidewalks` (`JustWalk`, `StopAndChat`, `StopAndIdle`).

Each state has an enter, an exit and a step (slots 8, 9 and 10 of its
table); slot 2 says how much the state wants to run.

### Level of detail (`AIPed_LodFromView` 0x82303DF0)

Each brain's level (0 to 3) is worked out from every player's view
(`AIPed_LodForPos` 0x82303F90), the highest kept. Traced:

| Distance from the camera | Level |
|---|---|
| under 7 m | 3 |
| 7 to 20 m | 2 |
| 20 to 40 m | 1 |
| 40 m or more | 0 |

One more level (capped at 3) when the person is inside the camera's view
cone, which also sets the brain's in-view flag. The cone is built from
60° × 0.6 through a sine table. Inferred: a half-angle of 36°.

### Walking the sidewalks

How the route is built and followed: [pedestrian-movement.md](pedestrian-movement.md).

- `JustWalk` follows the sidewalk route (a record in table 0x8365739C,
  re-planned when the path runs out). Traced.
- `StopAndChat` (enter 0x82302D90): two walkers within **2 m**, walking
  towards each other (their velocities' dot product at most 0), both
  free. They stand 0.75 to 1.2 m apart (0.75 + random × 0.45), eased
  back to that by half the gap (held to ±0.5) for the first 5 s. Every
  2 to 3 s each picks a point to look at, 5 to 20 m away at 1.6 m
  height. One posts the `Idle` chatter after 1 s, the other after 6 s,
  each once. The chat ends after **10 s**. A walker can chat again once
  a random 0 to 20 s has passed, and not within 10 s of the last chat.
  Traced.
- `StopAndIdle` plays an idle animation (0xCD9B7E20); it can run again
  20 s after it ends. Traced.
- Remarks to the player (`AIPed_Remark` 0x822F9830, from `JustWalk`):
  depending on flags in 0x831342B0, a remark within 2 m (0x438C974D),
  within 10 m (`Greet`, or `Idle` for two kinds of speaker), or within 20 m
  (`Idle`, or 0x85648F87). Each posted through the chatter system
  (0x822D2920, reach 50 m). The 2, 10 and 20 m are Inferred from squared
  values 4, 100, 400. Open: what sets the flags.

### Using things (`LivingWorldObject`)

`GoThere` walks to a usable spot on the target object. `DoIt` runs for
the object's own time (its record's +0xC, or 5 s) × 0.9 to 1.1. The
state ends early when the object tips over by more than 45° (its up
vector's height under 0.7071). Traced.

## What makes them panic

`AIPed_UpdateAll` (0x823047E8) runs each frame. It advances the brains'
clock (0x831342C4), reads the messages (`AIPed_ReadMessages` 0x82305550),
scans for fast cars every 0.5 s, steps every brain, and posts the crowd
panic cue (`AIPed_CrowdCue`, see below). Traced.

**Flagging.** `AIPed_FlagPanic` (0x82304DE8) only marks a person's `Flee`
as wanted. While marked, `Flee` asks to run with a 60% chance each time
the brain chooses (`AIPed_Flee_Want` 0x82301360: random over 0.4).
Traced.

**Spreading.** `AIPed_AlertNear` (0x82304D28) marks everyone within a
radius on the ground plane. A forced alert also blocks unforced ones for
**10 s** (0x831342CC). Traced.

| Cause | Who panics | Source |
|---|---|---|
| A bullet or blast impact (queue 0x83175048) | everyone within **20 m** of the impact; each says `Impact` (reach 50 m); forced | `AIPed_OnImpact` 0x823052A0 |
| A shot fired (queue 0x83269628, `FireShot` or 0x603E7B14) | everyone within **20 m** of the shooter; each posts chatter 0x937AB3BB; forced | `AIPed_OnFireShot` 0x82305438 |
| Damage over 5 to anything (queue 0x8318C480) | everyone within damage × 0.1 m, held to 3 to 15 m, of the hit object | `AIPed_ReadMessages` |
| Event 0x1ED7AD78 or 0x3D0D4C99 on an object (queue 0x83232DB0) | everyone within the object's size (the larger of its height and its ground diagonal). Inferred: a building or object collapsing | `AIPed_ReadMessages` |
| A fleeing person | others within **10 m**, unforced | `AIPed_Flee_Step` 0x82301428 |
| A casualty | others within **10 m** | `AIPed_FakeDead_Enter` 0x82301990 |
| A panicking person seen | others within **30 m** watch them (`WatchPanic`, 4 to 6 s) | `AIPed_WatchPanicNear` 0x82304C30 |

**Fast cars** (`AIPed_VehicleScan` 0x82304E68, every 0.5 s). Traced:

- It looks at the objects listed for the players (table 0x83657FC0, each
  entry's +0x14; Inferred: the vehicles they are in) moving at
  **10 m/s or more**.
- A pedestrian within **2 m** of the line along the car's path
  (`Math_PointSegmentDist2` 0x822EBD08, squared distance under 4) panics
  away from it (`AIPed_PanicFrom` 0x82301710).
- Open: the exact end of that line. The decompiler loses it; Inferred:
  the car's position plus its velocity.

**A slow bump.** Traced. Damage under 2 from a vehicle (object kinds 2, 3,
4, 8 or 10) that is nearly still (speed under 1 m/s), to a person who is
not limp, has one of two results:

- the person settles (`AIPed_Settle` 0x823005C8) when no `RunInDir` is
  running, or one has been running for at least 0.5 s;
- otherwise they panic away from the vehicle.

## How the panic runs

**Starting** (`AIPed_Panic` 0x82301670, `AIPed_PanicFrom` 0x82301710).
Traced:

- `Cower` and `RunInPanic` are kept from starting before now + **8 s**.
- `AIPed_PanicFrom` also sets `RunInDir` to run **sideways to the
  threat's motion**: the flat direction (-vz, vx) of its velocity,
  flipped to point away from the threat.

**Flee** (enter 0x823013D0, step 0x82301428). Traced:

- It runs for **25 s plus a random whole number from a range of 10**
  (0x821AD4D8; Inferred: 25 to 34 s).
- Each step it keeps `Cower` from starting before now + 8 s. It spreads
  the panic within 10 m and calls `WatchPanic` within 30 m.
- Two timers (`AIPed_Flee_Timers` 0x82301500) count the time spent with
  the in-view flag clear and the time with it set.
- At levels 2 and 3, once the first timer passes **4 s**, the person is
  handed to queue 0x8357F9B8 (Inferred: removed while out of sight).
- Otherwise flight ends (`AIPed_Settle`) when the second timer passes the
  level's limit, or when the state has run past the level's cap:

  | Level | 0 | 1 | 2 | 3 |
  |---|---|---|---|---|
  | Second-timer limit (s) | 2 | 5 | 10 | 15 |
  | Run cap (s) | 10 | 10 | 30 | none (999) |

**Its parts.** Traced:

- `Cower` plays `Cower` and ends after **10 s**. On exit it plays
  `Stand` and keeps itself from starting again for 8 s.
- `RunInPanic` picks a destination on the person's route (table
  0x8365739C) and paths there: **50 m** on entry, then **30 m** each time
  it arrives.
- `RunInDir` runs **10 m** straight along its direction and ends after
  **2 s**.
- How the parts are chosen (2026-12-09, traced): `Flee` uses the weighted
  selector (0x822FCE78). `RunInPanic` wants 3 once its block has passed
  and never ends itself; `Cower` wants 1 once its block has passed;
  `RunInDir` wants 1 while set. A plain panic frees `RunInPanic`, so it
  runs at once. After a vehicle's near miss (`PanicFrom`) both are
  blocked, so they run aside for 2 s, stand, then at 8 s run (3 in 4) or
  cower (1 in 4). The `Flee` step keeps `Cower` blocked while the
  person's controller record (+0x1C, +0x24) is 0x4294EBA2 (not
  ported). Ported in `m2-alpha` `ped_panic.rs`.
- `AIPed_PickPanicSet` (0x82300768) picks one of two animation sets (the
  first unless the person's record, table 0x8365385C, is of kind
  0x6D8A40BB or 0x1AAF8C7D).

**Fake dead** (`FakeDead`). Traced:

- Its meter is reset to the larger of 40 and the person's health
  (0x822FDB00).
- Each hit takes its damage off the meter (`AIPed_FakeDead_OnDamage`
  0x82301C00), unless the person's state is 0x5E2CD838.
- Under 1 the attacker is kept. When the attacker, or its owner, is in
  table 0x83657FA8 (Inferred: the players), that attacker is kept;
  otherwise the damage record's source is.
- On entry it reports the casualty to the scripts (`ResolveCivCasualty`,
  with the attacker) and spreads panic within 10 m. It picks a random
  time up to 5 s to lie there (0x82423848), shown through the record at
  table 0x83657304 +0x38.
- It ends after 3 s if the person is not limp, or after the picked time.
- On exit, the person panics.

**Casualty meter** (0x822D9990, from the damage handler 0x82289650).
Traced:

- People labelled `Civ` get a 100 meter (+0x1754, 0x822D7D50).
- Each hit takes its amount off while the person is not limp (state
  record `full`), the meter is at least 1, and +0xFF4 is 0. +0xFF4 is
  the vehicle the person rides, with the seat at +0xFF8 (0x822D2E80,
  0x822EBF58), so riders are spared.
- Under 1 it raises the knockdown request (+0x17DD bit 3) and calls
  `ResolveCivCasualty(nil, nil, attacker)` (two nils, then the attacker
  from 0x822F1FB0). The script reads only the attacker, and only whether
  it is a player's character.
- The controller's next update (0x822D9C10) knocks them down for
  0x82423848(5, false): `5 * (1 + 0.4 * (r - 0.5))`, at least 1e-4. `r`
  is one draw of the engine's stream 1 (0x8215E260(1), seeded
  0x94153A94).

**Watch panic** (`WatchPanic` step 0x82302948). The person turns to face
the one panicking (at least 0.1 m away) for its 4 to 6 s. Traced.

**Crowd cue** (`AIPed_CrowdCue` 0x82300838, twice a frame for two
crowds). Traced:

- When a crowd's timer is due and it has something to report, it posts
  cue 0xE6B1CC29 to the scripts' cue queue (0x83224D60).
- The level depends on how many of four slots are filled: 2 or 3 give
  0.2, 4 gives 0.4, otherwise 0.
- Then it waits 2 s before it can post again.

## Port checklist

1. Pedestrian brains for population kind 3, at most 512, with the LOD
   bands 7 / 20 / 40 m and +1 in view.
2. Sidewalk walking, `StopAndChat` (2 m, facing, 10 s, 0.75 to 1.2 m
   apart, the 0 to 20 s and 10 s cooldowns), `StopAndIdle` (20 s), the
   remarks at 2, 10 and 20 m. (Port 2026-12-09: `StopAndChat` in
   `m2-engine` `ped_chat.rs`, run by `npc.rs` `People::chat` for strolling
   civilians; the `Idle` remarks are logged, not voiced.)
3. Panic causes: impacts and shots within 20 m (forced, with the 10 s
   block); damage over 5 within clamp(0.1 × damage, 3, 15) m; object
   events within the object's size; cars at 10 m/s or more within 2 m of
   their path, every 0.5 s.
4. The 60% chance per choice to start fleeing; `Flee` 25 + random(10) s,
   spreading 10 m, watchers 30 m, the end table by level.
5. `Cower` 10 s with the 8 s blocks; `RunInPanic` 50 m then 30 m;
   `RunInDir` sideways to the threat, 10 m, 2 s.
6. `FakeDead`: meter max(40, health), casualty to the scripts with the
   player as attacker, 0 to 5 s down, panic after. (Port 2026-12-09:
   the 10 m panic spread on entry and the panic on getting up are in
   `npc.rs`; the meter is still the AI controller's 100, 0x822D9990.
   2026-12-26: a killing hit counts, and the port's differences are in
   [gaps/civilians-struck.md](gaps/civilians-struck.md).)
7. Crowd panic cue at 0.2 / 0.4 with a 2 s gap.
8. No vault: keep jumping for low walls.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x822F8AA8 | `Population_SetBrainKind` | A slot's brain kind |
| 0x822F9F38 | `Population_ApplyBrain` | Give the brain |
| 0x822FA218 | `Population_ClearBrain` | Take it away |
| 0x822FAB50 | `Population_RebuildBrains` | Re-apply all |
| 0x822632A8 | `Population_ForgetObject` | Drop a removed object |
| 0x82262308 | `PgSysPopulation_Init` | Profiler names, removal hook |
| 0x823041C8 | `AIPed_Create` | The brain |
| 0x823045A0, 0x823046B8 | `AIPed_Add`, `AIPed_Remove` | The 512 list |
| 0x82304430, 0x82304540, 0x82304BD8 | `AIPed_TrackObject`, `AIPed_Has`, `AIPed_Find` | List helpers |
| 0x823047E8 | `AIPed_UpdateAll` | The frame |
| 0x823050F0, 0x82305550 | `AIPed_Listen`, `AIPed_ReadMessages` | Messages |
| 0x823052A0, 0x82305438 | `AIPed_OnImpact`, `AIPed_OnFireShot` | Impacts, shots |
| 0x82304E68 | `AIPed_VehicleScan` | Fast cars |
| 0x82304D28, 0x82304DE8, 0x82304C30 | `AIPed_AlertNear`, `AIPed_FlagPanic`, `AIPed_WatchPanicNear` | Spreading |
| 0x82303A70, 0x82303CA8 | `AIPed_HighLevel_*` | Top state |
| 0x82301190 to 0x82301710 | `AIPed_Flee_*`, `AIPed_Panic`, `AIPed_PanicFrom` | Flight |
| 0x823009F8 to 0x823010C0 | `AIPed_Cower_*`, `AIPed_RunInPanic_*`, `AIPed_RunInDir_*` | Flight parts |
| 0x823018E8 to 0x82301C00 | `AIPed_FakeDead_*` | Fake dead |
| 0x823028D8 to 0x82302948 | `AIPed_WatchPanic_*` | Watching |
| 0x82303660 to 0x823038F8 | `AIPed_Sidewalks_*` | Sidewalks |
| 0x82302A98 to 0x82303588 | `AIPed_JustWalk_*`, `AIPed_StopAndChat_*`, `AIPed_StopAndIdle_*` | Walking states |
| 0x82301F68 to 0x82302650 | `AIPed_LivingWorldObject_*`, `AIPed_GoThere_*`, `AIPed_DoIt_Enter` | Using objects |
| 0x823040F0, 0x82303F90, 0x82303DF0 | `AIPed_UpdateLOD_Step`, `AIPed_LodForPos`, `AIPed_LodFromView` | Level |
| 0x823005C8, 0x82300768, 0x82300838 | `AIPed_Settle`, `AIPed_PickPanicSet`, `AIPed_CrowdCue` | Helpers |
| 0x822F9830 | `AIPed_Remark` | Remarks to the player |
| 0x822EBD08 | `Math_PointSegmentDist2` | Point to segment |
| 0x823B7088, 0x823B7AD0, 0x823B7230 | `CompTable_PopulationDensity`, `CompTable_PopulationFlow`, `CompTable_DangerousBuilding` | Table registration |

## Still open

- Where the `PopulationDensity` counts are read.
- `AIPed_Settle`'s record (2, 0, 1, 0.5 into table 0x836576AC).
- The fast-car line's end.
- What sets the remark flags (0x831342B0); the names of the shot, damage
  and collapse events not yet hashed.
- Which way the in-view flag counts in `Flee`'s timers.
