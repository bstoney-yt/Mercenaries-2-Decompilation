# Fidelity gaps

This is the tracker described in [README.md](README.md). It reflects
`main` at `de7ea9d` (2026-10-26), and code references point to that commit.
Records A6 and P3 and the "Still invented" list were refreshed on
2026-12-01. The [port queue](#port-queue-from-the-360-deep-reads-rounds-56-to-77)
was added on 2026-12-03.

**Audit limits.** This first pass is based only on the code and the
project's notes. None of it has been checked against footage, the game's
data or the 360 program yet. So the **Original** fields mostly say
*Unknown*. Where they don't, they say which recovery step each claim has
reached (data recovered, consumer traced, verified; see the README).
Each record exists to show where the evidence is and how to get it. The
"PC check" column lists what must be done on the PC before a fix. That
covers footage frames, the game's data and the 360 program in Ghidra.

**Format.** Every record has the same eight fields: (1) Original, with its
evidence level, (2) Ours, (3) Difference, (4) Likely cause, (5) Evidence
available, (6) Correction, (7) Verification and (8) Risk.

## Summary, by priority

| Id | Gap | Class | Pri | PC check |
|---|---|---|---|---|
| [A1](#a1) | Done: action blends are the 360's blend-time table (`m2_engine::blend`, 0x8241FCA8) and gaits fade over its 0.3 s; compared with the 360 in Xenia; left: the launcher at rest, swimming not compared | Animation/movement | P3 | Xenia |
| [A2](#a2) | Done: clip rate is the 360's (`moved / clip speed`, no clamp; standing rows' time-scale limits); left: the foot-slide metric | Animation/movement | P3 | Metric |
| [M1](#m1) | On-foot movement: the 360's states ported; Havok's proxy solver stood in for by Rapier | Animation/movement | P2 | Footage, Xenia |
| [M2](#m2) | Done: paces read from the template's `_HumanPhysics` (`Upright*Speed`); left: a footage pace check | Behavioral | P3 | Footage |
| [P1](#p1) | Vehicle handling: ported from the 360 (engine, gearbox, steering, tyres, springs, level speed, `_CarWheel` wheels, tanks, PIT, mass changer); mass changer as a linear correction is invented | Behavioral | P3 | Ghidra, Xenia |
| [P2](#p2) | Explosion push ported (rigid bodies, people, wrecked vehicles); only a frag and a blast with no template push by an invented 300 | Behavioral | P3 | Footage |
| [U1](#u1) | Flash renderer: census done; the movies use only what is drawn, so footage checks remain | Visual | P3 | Footage |
| [U2](#u2) | Prompts already go to the game's widgets once its HUD runs; left in egui: the invented hijack key line and the pre-HUD stand-ins | Visual | P3 | Footage |
| [M3](#m3) | Done: on-foot camera rig, clearance and aim assist are the 360's | Visual | P3 | Footage |
| [A3](#a3) | Locomotion clips chosen by three different paths; gait handles inferred from speed | Animation/movement | P2 | Data, Ghidra |
| [A4](#a4) | Partitions ported (`partition.rs`); layered clips and soldiers' moving aim take `UpperBody` over `LowerBody`; no twist bone in the 360 (sweeps); the waist twist is only the no-sweep fallback | Animation/movement | P2 | Data, Ghidra |
| [A5](#a5) | Jump and landing: invented take-off speed | Animation/movement | P2 | Data, footage |
| [A6](#a6) | Ragdolls built from bone lengths with invented sizes | Animation/movement | P2 | Data, Ghidra |
| [A7](#a7) | `Driven` rows traced; soldiers' staggers and prone drop now move by their clip's root (2026-12-10); the hero's driven rows and dives still stripped | Unknown | P2 | Ghidra, footage |
| [P3](#p3) | Simulation rate and step order not established from the original | Unknown | P2 | Ghidra |
| [P4](#p4) | Helicopter, boat and motorbike motion: invented easing over template fields | Behavioral | P2 | Ghidra, footage |
| [U3](#u3) | Movie fit is the 360's "exact fit" for every movie, loading screen included (2026-12-10); left: a play check at other ratios | Visual | P3 | Footage |
| [U4](#u4) | Native HUD text animation and clock wipes drawn whole | Visual | P2 | Data, footage |
| [U5](#u5) | Routed in code (2026-12-12): live keys, the pad's buttons, sticks and held-direction repeat, and the mouse reach the PDA's movies; left: a play check | Functional bug | P3 | Play check |
| [A8](#a8) | Decoder residuals: wavelet seam steps on 14 clips, unknown header fields | Visual | P3 | Data, Ghidra |
| [P5](#p5) | Collision materials: friction and restitution per surface not read | Behavioral | P3 | Data, Ghidra |
| [P6](#p6) | Projectile guidance law and drag not established from code (expiry ported: the world box) | Behavioral | P3 | Ghidra |
| [P7](#p7) | Props as bodies: the fake-prop mass changer, prop-to-prop and prop-to-person contacts, crash rules on island objects' bodies | Behavioral | P2 | Ghidra, footage |
| [P8](#p8) | Fast-mover sweep: the 360's rule (size, ×3.75, one call in three) now switches Rapier CCD per body; the cast's plane limit is still Rapier's | Behavioral | P3 | Ghidra, footage |
| [P9](#p9) | A vehicle's first-step settle: the dock trailers ease back less than the 360's after their kick; an empty car's brakes not traced | Behavioral | P3 | Ghidra, Xenia |
| [P10](#p10) | Goods can stay on a truck's bed in a hard crash (issue 1644): on the test truck none leave in half its crashes at 15 m/s and over, and most that do pass through the bed's wall; no rule of the 360's known that throws them | Unknown | P3 | Xenia, Ghidra |
| [I1](#i1) | Layer `Anchor` component: `AnchorDist` ported; `AnchorResetDist` and the threat-release bits unread | Behavioral | P2 | Ghidra, data |
| [U6](#u6) | Census done (2026-12-10): no string colours runs, no field has two colours, kerning set off, 2 px letter spacing applied; `<b>`/`<i>` only ever wrap a whole field drawn in its matching face | Visual | P3 | Done (census) |
| [M4](#m4) | Swimming: entry, exit, velocity, float, turn, stroke pick, drawn height and where people swim to from the 360 | Animation/movement | P3 | Footage, Ghidra |
| [R1](#r1) | Road sign boards show no text or picture (issue 1647): cause not found, needs the game's data | Unknown pending investigation | P3 | Data |

Animation gaps A1 to A4 share one root cause. The game's animation tables
hold transition, time-scale and layering data that our runtime does not
read yet. Investigate them together (roadmap stage F1).

## Ranked port queue (2026-12-05, after mapping finished; PR columns refreshed 2026-12-08)

Mapping of the single-player code finished on 2026-12-05 (every
gameplay, engine and audio function outside co-op and online code has a
name; see [../coverage.md](../coverage.md)). This is the one list to port
from, most important first: what a player meets most often and notices
most comes first, then what a contract needs, then polish. "Row" points to
the detailed row in the queue below, which has the 360 evidence, port
file and test. "Open PR" names the pull requests (`#123`) and branches
(`claude/topic`) that cover the item (check them before starting). The
progress site counts an item done when its "Today" cell starts with Done
or Ported, or when everything its "Open PR" cell names has merged, so the
count rises with each merge; a parenthesis in that cell marks PRs that
cover only part of the item, and then only "Today" counts. "Today" is
what `main` does. Items merged since 2026-12-03 are listed at the end.

| Rank | What | Detail | Open PR | Today |
|---|---|---|---|---|
| 1 | Damage drop over range: `max(DamageMinimum, Damage − DamageDropoff × min(d − start, stop))`, then `HeroMultiplier` | Row 44 | on main (`Ammo::damage_at`) | Done |
| 2 | Headshots ×1000 for her rounds | Row 45 | #1065 | Done (`weapons::headshot`; #959 closed as its duplicate) |
| 3 | Aim assist as a sticky camera yaw pull | Row 46 | #1066 | Done (#1287 closed as its duplicate) |
| 4 | Soldiers' bursts and pauses by range; pause doubled out of view; no jitter | Row 32 | #1079 | Done |
| 5 | Soldiers' reach 1.1 × `FireRange`, give up after 2 s unseen (5 s vehicles) | Row 33 | #1080 | Done |
| 6 | Soldiers lead a moving target (four places every 0.25 s) | Row 31 | #1082 | Done |
| 7 | Soldier AI: call the ported planner (0x822EA9A8) and finish the combat mover | [ai-planner.md](ai-planner.md), [combat-mover.md](combat-mover.md) | #825, #840-#844, #1045 | Done: the chase plans from `world_state` with the board chain; the mover's rounds c-d and animations merged |
| 8 | Animation changes: per-transition crossfades, playback rate vs ground speed, one clip-selection path, upper/lower-body layering | A1-A4 below, [animation-graph-nodes.md](animation-graph-nodes.md) (locomotion weights ease at 0.3, strafe 0.2, clip term 0.7) | #1020, #1170, #1268 (A1, A2, A4) | Partial: A1, A2 and A4 on main; A3's one clip-selection path open |
| 9 | Standing vs walking: speed² ≤ 0.01 on the proxy's level velocity | Row 4 | on main (`blend::STILL`) | Done |
| 10 | Bash repeat: next bash when the last bash clip ends, no other cooldown | Row 42 | #1083 | Done: `takes_bash`, no `BASH_GAP` |
| 11 | No direct damage to her in a vehicle seat unless bit 0x40000 | Row 10 | #1119 | Done (seat's `bIsPlayerVulnerable`); blasts on seated riders in #997 |
| 12 | Pursuers' leash 200 m (400 m boats and helicopters), unseen waiting ones pruned past 100 m | Row 37 | #1041 (leash) | Leash ported (`pursuit_units::off_leash`; the invented 900 m is gone); unseen waiting ones not pruned: `pursuit_units::cleared_unseen` is tested but nothing calls it, and the port has no waiting list |
| 13 | Passers-by kept to the zone count from the far and near rings | Row 35 | #1085, #1108 (keep test, rings and placer) | Done: keep test, rings and placer, and 2 outside every zone (`road_population::DEFAULT_WANTED`) |
| 14 | No new passers-by and no doubled traffic during a pursuit | Row 36 | #1084 | Done (`walker_cap`, `road_population::wanted`) |
| 15 | On-foot pickup reach in 3D, max(`Radius`, 1 m), store order | Row 9 | #1086 | Done (`flights::in_reach`, `within_by`) |
| 16 | Tank and vehicle shells arc by `GravityScale` × 9.0 | Row 25 | #715 | Done: every round flies `ordnance::step` (weapons PR) |
| 17 | Turret pitch as a critically damped spring (ω = 8) | Row 26 | #1087 | Done: spring (`vehicle::pitch_spring`) and close aim (`vehicle::close_aim`, her main gun) |
| 18 | Missing turret speeds mean 20°/s; released turrets re-centre | Row 27 | #1088 | Done: defaults read (`seats.rs` `turret_angle`); her seat's turret re-centres when let go |
| 19 | Support strikes: `ConeSpawn` order, carpet line, laser lock 1.0 s, fuses and flyby, helicopter delivery drop | Rows 5, 6, 7, 15, 8 | #1068, #1070, #1069, #1067, #1018 (part) | `ConeSpawn` order, carpet line, laser lock 1.0 s and helicopter drop ported; `time` and `proximity` fuses, the flyby's default speed 200 and its path over objects open |
| 20 | Subdue and carry as the engine runs them; `StowHvt` prompt | Rows 38, 39 | #1089, #1090, claude/melee-ported | Done: subdue, `StowHvt`, and the carry pickup and drop driven by their clips (#984 folded into claude/melee-ported) |
| 21 | Hijack tug of war scored by tap timing; wrong buttons fail | Row 41 | #1091; claude/melee-ported | Done: a tap is worth the time since the last one and another button fails (`hijack.rs` `check_minigame`) |
| 22 | Retry load resets in the engine's order | Row 14 | #1092, #1107, #1111 | Done (save kept during the retry save in #849); the wrecks' debris chunks removed too (#1304) |
| 23 | Ragdoll get-up | [coverage.md](../coverage.md) systems table | claude/ragdoll-ported | Done: her get-up was the 360's already; the people's fall now takes the stand-in clip's 0.3 s (was 1.0 s, invented), their get-up lasts the `Getup` clip (was 1.5 s), a knockdown given no time takes `TossGetupSeconds` (was 10 s) |
| 24 | Vehicle drive: engine and gears, trailer ease-back static | Row 19, P9 | on main (`tuning::Gearbox`; easing static taken as 0, `Tyres`) | Done |
| 25 | PIT manoeuvre timer and axle gains | Row 11 | #1094 | Ported |
| 26 | Winch: deploy height test, ×120 first landing after a drop | Rows 12, 13 | #1095, #1096; #819 folded into #1311 (cable; crates on it as bodies) | Done |
| 27 | Helicopter rotor: dunked wind-down, lift 5.0 sets 0.95 | Rows 30, 34 | #1097; #1109 folded into #1311 (`MaintainRotorSpeed`) | Done |
| 28 | Sound: cue variation modes (random, in order, shuffle without repeat), category volumes refused outside 0..1, 15 categories | [pal-sound-engine.md](pal-sound-engine.md) | #1267 (modes); claude/music-sound-ported (her remarks) | Done: modes ported for world, HUD, voice-set and script voice-bank cues; category volumes are clamped to 0..1 in the 360 (not refused), as the alpha does; her remarks come from her template's `ChatterSet` table (`Destroy` of the dead by her, `Destroy` of herself, `Damage` by an enemy, `Hijack`; the events inferred from the table's keys), a wreck's from the alpha's list (no vehicle side kept) |
| 29 | Hibernation: cell grid, 7 m wake margin, budgeted wake queue | [hibernation.md](hibernation.md) | #1225, #1226, #1229, #1160; claude/hibernation-ported | **Ported**: radius, margin, wake queue and watchdog, attached objects, the no-record default and -1, placed records, ready checks as model reads; the 360's cell grid stood in for by a compact list (`HibList`) (co-op viewers parked) |
| 30 | World streaming: quality bands by distance, read order and caps | [streaming.md](streaming.md) | #1120, #1121, #1124, #1125, #1126, #1127 (bands); #935 (read order, caps); claude/streaming-ported (quality refs) | Done: bands, read priority and caps, script quality refs; invented: caps' values, the nearest-first tie; open: what asks for terrain's finer tiers (not traced) |
| 31 | Foliage push pool (10 sources) and wind | Row 16 | #1115, #1118 | Done: pool, people, helicopters, blasts, sway, posing and particles on main |
| 32 | Fake wheel bones follow the wheel contact | Row 17 | #1099 | Done |
| 33 | Model LOD switch without cross-fade; 256-light pool | Row 18 | #1101 | Done: pool capped; LOD already hard |
| 34 | Contract payouts and retry pinned by a script test | Row 40 | claude/reward-pins (payouts) | Payouts pinned (`m2-game` example `rewards`); retry by the headless retry drivers |
| 35 | Soft contacts (0.003, 10.0) | Row 20 | #1155; #1312 | Done: vehicles in leaves (#1155); layer 22 is a phantom box and layer 0 unused by templates (#1312); the proxy's impact list moved to row 38 |
| 36 | Backward gait hysteresis; `TransitionTable` rows parsed | Rows 21, 22 | row 21 on main (`on_foot::AimLegs`); row 22: no `TransitionTable` asset in any wad | Done / no data |
| 37 | Report penalty comment; HUD pop-ups read in Xenia | Rows 23, 24 | report comment on main (`report.rs`); pop-ups: Xenia read | Comment done; the session byte 0x82DE698C is a Xenia read, left to the Xenia thread |
| 38 | A person's proxy's contact list: 0x82176830 (inferred the character proxy's contact-added callback; its vtable 0x820C8040 also holds 0x82175CF8, which runs the proxy step 0x8217E9D8) records 0x30-byte entries through 0x826191F0 for leaves, type-1 objects and property-0x2005 boxes | [contact-dispatch-and-soft-contacts.md](contact-dispatch-and-soft-contacts.md) | #1324 | Done: the list is the proxy step's own point collector (0x8217E9D8 sorts it, 0x826192D8, and adds it to its manifold, 0x8268DFA8); the alpha's controller collects the same surfaces. The 33 pushed bodies a step cap is not ported |

**Merged since 2026-12-03**: healing (row 1, #1064); vehicle disguise
(row 2, #1063); sea waves and boat floats (rows 3, 28, 29, #1062); her
rounds fly instead of hitscan (row 43, #964); damage drop over range (row 44,
#955); quality bands and model and texture levels (rank 30, #1120, #1121,
#1126).

**Not for the single-player port**: the co-op replication layer
(0x82448000-0x824B7FFF), the network bitstream (0x8284A5C8-0x82853638)
and EA's online SDK stay unmapped until co-op is taken up.

## Port queue from the 360 deep reads (rounds 56 to 77)

One ranked list of every port checklist item from rounds 56 to 77 (rows 25 to 27 from round 78, 28 to 30 from round 79) that
still needs work, added 2026-12-03. The most visible to a player comes
first. Each row gives the 360 evidence, the port file to change and a
one-line test that pins the 360's behavior. **Inv.** marks a row whose
port code today is an invented stand-in (also in "Still invented"
below); **Bug** marks port code that misreads traced behavior. The
details are in the linked page.

| # | What | 360 | Port file | Test | Today |
|---|---|---|---|---|---|
| 1 | Player healing: 7.5 s after the last hit (4 s in survival), each tick heals 3% of the missing health (at least 1, twice in a seat), next tick max(2.5 / amount, 0.3) s later ([death.md](death.md)) | hero script 0x51728909; no engine regen | `m2-alpha` `combat.rs` (`REGEN_AFTER`, `REGEN_RATE`) | From 10 health of 100, nothing before 7.5 s; the first tick adds 2.7 and the next comes 0.93 s later | Ported (`combat.rs` `heal`: `REGEN_AFTER` 7.5 s, 4 s in survival) |
| 2 | Vehicle disguise: a horn press, a shot from the vehicle, a hit of 1.0+ it deals to a character (a run-over; corrected round 83: not a hit it takes) or an AI rider blows it to 0; refills over `GainTime` once nobody is close ([economy.md](economy.md)) | `VehDisguise_Drop` 0x824457F8 and its callers 0x8242F010, 0x82445938, 0x822FA410, 0x82446330 | swap `m2-alpha` `disguise.rs` for `m2-engine` `vehicle_disguise.rs` | Gauge reads 0 one frame after a horn press; 100 after 10 s with nobody within 30 m | Ported (`disguise.rs` runs `m2_engine::vehicle_disguise`; honk, hit, shot and AI rider drop it) |
| 3 | Sea: 20 waves, amplitude = wavelength/100, g = 9.18, all in one `Waves` constant; physics height = level + first wave ([renderer-water-trees-terrain-and-ui.md](renderer-water-trees-terrain-and-ui.md)) | 0x821D1B48, 0x821D7610, 0x821D1498 | `m2-render` `gpu/shader.rs` `WAVES`; `m2-engine` `physics.rs` sea height (PR #1062) | Wave 15's amplitude is 0.0204; buoyancy height equals level + wave 0 at three sample points | Ported (#1062): `m2-engine` `sea.rs` `WAVES` holds the 20 waves and `gpu/shader.rs` has the same 20; tests `waves_run_at_deep_water_speed`, `the_height_is_the_level_and_the_first_wave`. The height boats read is row 28's |
| 4 | Standing vs walking: stand when speed² ≤ 0.01 (0.1 m/s), fed the proxy's level velocity, not a position delta ([locomotion-node-gait-pick.md](locomotion-node-gait-pick.md)) | 0x82807F70 | `m2-engine` `blend.rs` (`STILL`), `m2-alpha` `player.rs` | `gait(paces, 0.09)` is `Still`; `gait(paces, 0.11)` is `Walk` | Ported (`blend.rs` `STILL` = 0.1 m/s on speed) |
| 5 | `ConeSpawn` reads speed, then count; bomblets go evenly round with jitter, tilt r × cone, speed × r, 2 m out ([support-strikes.md](support-strikes.md)) | `Ordnance_ConeSpawn` 0x823923B8 | `m2-game` `airstrike.rs` | Cone of 10 at 40 m/s, 30°: 10 bomblets at 34..46 m/s, tilt 25.5..34.5°, one per 36° ± 12° | Ported (#1068): speed then count, bomblets evenly round (`airstrike.rs` `cone_spawn`, test `a_cone_spawns_its_count_evenly_round`). Inferred: a projectile bomblet flies at its template's speed; only other objects are set going at 2 × speed × r |
| 6 | Carpet line centred on the point (i from -count/2) along the heading's side axis; defaults 16 bombs, 3 m, (0, -70, 0) | 0x823923B8 area, `SpawnCarpetBombLine` | `m2-game` `airstrike.rs` | Default line: 16 bombs, first at -24 m, last at +21 m sideways | Ported (#1069): `airstrike.rs` `carpet_line`, test `a_carpet_line_is_centred_across_its_heading` |
| 7 | Laser designator locks after 1.0 s of laser time, then hands the script a target object that follows the beam until release | 0x8227F958, 0x823911F0, 0x82391090 | `m2-alpha` `support.rs` (`LASE_TIME`) | Lock fires on the 60th tick at 60 Hz, not the 90th | Ported (35795a11): `LASE_TIME` 1.0 s, the beam's target object follows until release (`support.rs`, test `a_laser_held_on_its_spot_long_enough_marks_it`) |
| 8 | Helicopter delivery: hover drop within 2 m of the point, or the drop on the move; fly 1000 m ahead once empty | `TaskHeliDeliver_Think` 0x822AFA18, `Heli_FlyTo` 0x822D43A8, `Heli_HoverAt` 0x822D39F0, `Heli_FlyAway` 0x822AF900 | `m2-alpha` `flights.rs` | The crate is let go only within 2 m of the point; the helicopter ends 1000 m ahead | Ported (`m2-engine` `heli_pilot.rs` `deliver`): its flags traced (flying round to it facing its way, no floor ray; coming in measured from its load, 0x822AFE9C, 0x822AFF58); the drop on the move is `deliver_careless`. Tests `a_delivery_brings_its_load_over_the_point`, `a_careless_delivery_lets_go_on_the_move` |
| 9 | On-foot pickups: in reach under max(`Radius`, 1 m) in 3D (plus half the vehicle diagonal in a vehicle), at most 16, the first weapon in store order offered; a swap drops the gun in use and keeps the ground gun's rounds ([kit.md](kit.md)) | 0x82440CB8 | `m2-alpha` `flights.rs` `within_by` | A `Radius` 0.5 pickup 0.6 m out and 0.6 m up (0.85 m) is in reach; 0.8 m out and 0.8 m up (1.13 m) is not, though a flat test takes it | Ported (#1086): 3D, at least 1 m, the first 16 in store order (`flights.rs` `in_reach`, `within_by`, test `her_reach_is_3d_and_at_least_a_metre`); a swap leaves the gun in use lying with its rounds (`game.rs` `take_up`) |
| 10 | A player in a vehicle seat takes no direct damage unless bit 0x40000 of component 0x83653E8C is set ([death.md](death.md)) | damage clamp path, component 0x83653E8C | `m2-alpha` `combat.rs` | A rifle hit on her in a jeep seat leaves her health unchanged | Ported (#1119): riding, she is hurt only in a `bIsPlayerVulnerable` seat or by a crusher (`combat.rs`, test `riding_keeps_her_from_hits_but_in_a_vulnerable_seat`) |
| 11 | PIT manoeuvre: a car hit front or back above 20 km/h with `PitAttack`/`PitDefence` starts a 1.0 s timer that swaps the axle gains (`PitNear`/`PitFarWheelFrictionMulit`, default 0), blended back over (1 - t)³ ([vehicle-physics.md](vehicle-physics.md)) | 0x82189F38, 0x8219B2E8, 0x8219B5A0, 0x8219EBF0 | `m2-engine` `physics.rs` `strike_cars`, `tuning.rs` `PitTuning` | Rear hit at 30 km/h: timer 1.0 s, rear friction scale 0 at t = 0, back to 1 at t = 1 s | Ported: rammed at 36 km/h, timer 1.0 s, both axles 0, 0.125 at 0.5 s, 1 at 1 s; under 20 km/h no strike. Attack source inferred |
| 12 | Winch: ray from 0.1 m above the bone to 1.0 m below before paying out; hook needs 7+ links and the nearest hardpoint | `Winch_AddLinks` 0x821962B8, `Winch_AttachCargo` 0x82195E58, `Winch_TryAttach` 0x82195C30 | `m2-alpha` `winches.rs` | Ground 0.8 m under the bone: stays retracted; at 1.2 m it deploys | Ported (deploy ray, `m2-engine` `winch.rs` `ground_below`); 7+ links to hook was already in `cable_attach`; hook model bounds not read (defaults) |
| 13 | Winch release: a car dropped from a helicopter gets property 0x2006, so its next collision event is 120 × as big, once | `Winch_ReleaseCargo` 0x82195FF8, `Contact_PostCollisionEvent` 0x82162BB8 | `m2-alpha` `winches.rs`, crash damage | The first landing's crash damage is 120 × the same drop without the flag; the second is not | Ported (`Combat::mark_dropped`, `crash_scale`). The helicopter's +0x30 gate is read from the 360 code: only one with a player in it marks its cargo (`winches.rs` `lands_hard`, 8901102f) |
| 14 | Retry load: the engine's resets in order (AI, pursuit, heli waves, transients, camera modifiers, seats and survival, the 80-entry list, effects) ([death.md](death.md)) | see death.md | `m2-alpha` `mission.rs` | After a retry, no pursuer, effect or seated player survives from before | Partly ported (`Command::LoadReset` ahead of the retry load; `game.rs` `reset_for_load`): pursuit given up, camera modifiers zeroed, out of her seat and survival, rounds and effects dropped; AI goals and heli waves (PR claude/retry-reset-ai-waves); the scripts' spawns removed as transients (PR claude/retry-remove-transients, `ScriptWorld::remove_transients`). The road traffic and passers-by go too (PR claude/retry-engine-transients: `RoadTraffic::remove_for_load`, `People::remove_walkers`). The wrecks' chunks go too (PR claude/retry-removes-debris; `Debris_Activate` 0x82209B40 flags them, 0x8220A838 empties the pools). Not ported: the debris manager's hidden list (0x8220A6E8) |
| 15 | Ordnance fuses `time` and `proximity`, the obstructed fuse's ray, the lost-target fallback; flyby speed 200, path over objects, climbs away | `Ordnance_FuseStep` 0x82391678, `Airstrike_Flyby` 0x82392AE8 | `m2-game` `airstrike.rs` | A `time` 2 fuse bursts at 2.0 s in the air; a flyby passes at 200 m/s | Partly ported: the obstructed fuse casts a ray along its flight (`strikes.rs`) and the flyby's path climbs past its mark (`flyby_path`). Not ported: `time` and `proximity` fuses (read as `Fuse::Other`, `airstrike.rs`, so they go off only on a hit or the template's own timer) and with them the proximity fuse's lost-target fallback, the default speed 200 (a missing speed flies at 1 m/s), the path over objects |
| 16 | Wind parts and the foliage push pool: one 10-slot source pool filled by moving people (5 m), helicopters (40 m) and blasts; strength (1 - d/r) × s ([animation-tables-and-bone-tracks.md](animation-tables-and-bone-tracks.md)) | wind track, wind record pool | plant bending in `m2-alpha` `scene.rs` | A helicopter 20 m from a palm adds strength 0.5 × its own | Ported (`m2_engine::foliage_push`): 10-slot pool fed by people (5 m) and helicopters (40 m, rotor speed: Inferred); the 44 tree and bush models with wind parts show their still set at rest (the alpha drew both sets) and their swaying set while pushed. The sway math is ported (`m2_engine::wind_sway`, from the vector code of `WindTrack_Apply`): record bones and angles, seeds, two clocks, the two cosine turns off the 8192-entry table; 54 records name 270 bones (152 found in their models), angles up to 50°. Blasts are sources too (PR claude/foliage-blasts: the explosion action's slot of strength 3, held 2 s, `BlastSource`). Particles are pushed by the sources too (PR claude/particle-push: an effect with a wind force takes the 4 nearest to its box, 0x821D8D28, and the particle step pushes by them, 0x827DE510). The alpha poses the swaying bones (PR claude/wind-pose): a pushed prop binds its template's record to its model on the first push (0x82414440), its clocks gain each step, and the swaying set (1,008 of its 1,031 pieces skinned to the record's bones, from samples) is drawn skinned with each bone turned; the seeds come from a stream per entity (Invented: the 360's shared generator 0x8215E160). |
| 17 | Fake wheels: each wheel bone follows its wheel actor's contact (position minus normal × radius) | `BoneCtrlFakeWheel` track | `m2-alpha` `scene.rs` | A wheel on a 0.2 m step shows its bone 0.2 m up | Ported (`m2_engine::fake_wheel`): ray of length + radius from half the length above the start bone, extension clamped 0..length, eased 0.7/0.3 unless `MaxExpansionSpeed` is set (then it drops at once); every wheel every frame (the 360 thins by detail level) |
| 18 | Model LODs switch without a cross-fade unless the model asks; the light pool stops at 256 ([renderer-models-post-effects-and-fx.md](renderer-models-post-effects-and-fx.md)) | render list phases, 256-slot pool | `m2-render` | The 257th light is refused | Lights capped at 256 (`m2_engine::lights::pool_takes`); LOD switches are hard in the port, matching every model without the fade flag |
| 19 | Trailer ease-back: the process-wide easing static (0.9, 0.5 if braking, 0 forever after the first falling coefficient), see [P9](#p9) | 0x8219FB08, static 0x8387C0F8 | `m2-engine` `tuning.rs` (Tyres) | `--parked-settle-check` trailers within 0.02 m of Xenia sub1 | Ported (`physics.rs` `ease_axles`); settle check not yet run |
| 20 | Soft contacts (0.003, 10.0) on bodies that report contacts ([contact-dispatch-and-soft-contacts.md](contact-dispatch-and-soft-contacts.md)) | 0x8263B1D8, 0x82641738; property 0x17 read by 0x82647AA8, 0x826479A8 (hand-decoded) | `m2-engine` `physics.rs` | Map kind 0x13 / flag bit 10 to port bodies, then blend their velocities after the solve. Modifier family named (soft 0x17, mass changer 0x18, viscosity 0x19, disable 0x1B); the car listener's 0x18 is a mass changer (prop at half mass, Inferred, not ported). | Ported for vehicles in leaves (#1155): `physics.rs` `soften_in_leaves`, `SOFT_KEEP` 0.003, test `a_car_in_leaves_keeps_all_but_the_soft_share_of_its_speed`. Inferred: the solver rows are velocities; invented: the hard solve is taken as stopping the vehicle. #1312 found layer 22 a phantom box and layer 0 unused by templates |
| 21 | Forward/backward gait hysteresis table, when backward gaits are ported | 0x82807F70 | `m2-engine` `blend.rs` | Table values round-trip | Ported for aimed walking (4923b17c): `on_foot.rs` `AimLegs` (0x828071A8), test `aimed_legs_switch_with_hysteresis_and_handedness` |
| 22 | `TransitionTable` rows parsed (two hashes, value, mode, value, hash) | table loaders | `m2-assets` | Every row of the shipped tables parses | Closed: the PC data ships none (kind 0x5CC0D3D4 is in none of the 5 wads; `wad types`) |
| 23 | Report penalty: no cap on the loss (the -60 floor only limits a gain) | report script | `m2-game` `report.rs` comment | Comment only; play already right | Done: `m2-game` `report.rs` module comment says the loss has no cap |
| 24 | HUD pop-ups: read 0x82DE698C in single player in Xenia; close the Grapple fallback note | `SendEvent_ObjectiveMessage` | `m2-alpha` `gamehud.rs` | Xenia read | Open |
| 25 | Shell arc (round 78; by visibility it belongs beside row 3): rounds with `GravityScale` bend under the world's 9.0 × scale at constant speed in sub-steps of at most 0.08 s; default scale 0 ([vehicle-weapons.md](vehicle-weapons.md)) | `Projectile_Integrate` 0x82295DF0, `Schema_ProjectilePhysics` 0x823EFEF0 | `m2-alpha` `combat.rs` (`Projectile::Rocket`), `m2-engine` `tuning.rs` default | 72 m/s level, scale 1, 60 Hz: 36.0 m drop by 200 m in 2.85 s | Ported: every round, shells included, flies `m2_engine::ordnance::step` with its own `GravityScale` (`Ammo` default 0); test `a_level_shell_of_scale_one_drops_36_m_by_200_m` |
| 26 | Turret pitch is a critically damped spring (ω = 8), not a rate cap; player turrets blend the wanted pitch by min(0.2 × d, 1) near the muzzle | `Turret_StepPitch` 0x822749E8 | `m2-engine` `vehicle.rs` `Aimer`, `m2-alpha` `game.rs` | A 10° rise from rest is 59% done after 0.25 s, never overshoots | Spring ported (seat turrets, manned guns, main gun); close aim ported for her main gun (`vehicle::close_aim`; the barrel length is pivot to muzzle marker, inferred) |
| 27 | Missing `MaxYawSpeed`/`MaxPitchSpeed` mean 20°/s; a released turret returns to centre | `Comp_ReadSlow_Turret` 0x823EC738, `Turret_Step` 0x82275608 | `m2-engine` `seats.rs` | A record without the speeds turns 90° in 4.5 s | Ported: speeds 20°/s, limits ±90°; her seat's turret re-centres (`game.rs` `release_turrets`); the free hinge is not modelled |
| 28 | Sea height for physics: level + the first five waves (amplitude over 0.05 m, up to 0.444 m), not the first only (round 79; with row 3) ([flight.md](flight.md)) | `Water_HeightAt` 0x821D15A0 | `m2-engine` `sea.rs` `height` (PR #1062) | Height = level + Σ of waves 0..4's lift at any (x, z, t) | Ported (c39144f6): `sea.rs` `surface` adds the first five waves, test `the_surface_adds_the_first_five_waves` |
| 29 | Boat floats: each float takes the highest water over its `NumSamplesPerSpringX` × `NumSamplesPerSpringZ` grid (default 1 × 1), eased by `SpringWaterSmoothing` | `Boat_SampleWater` 0x82199548, 0x82199D40 | `m2-engine` `physics.rs` `float_hull` | A boat across a wave crest: bow and stern floats read different heights | Ported (c39144f6): `physics.rs` `float_water`, each float on the highest water of its own grid, test `each_boat_float_stands_in_the_highest_water_of_its_own_grid`. Sea only: reading inland water heights for the floats is not ported |
| 30 | A helicopter more than a quarter in the water: rotor winds down 0.925 a 1/60 s, no lift or pull | `HeliSim_UpdateState` 0x821A2010, `HeliSim_SpinRotor` 0x821A2150 | `m2-engine` `physics.rs` `Rotor::spin`, `fly_helicopters` | Dunked at full spin: under 0.01 after 1 s; no climb force | Ported (`Rotor::spin` `dunked`, share from the alpha's box test). Corrected: state 3 is never left (0x821A2010 skips states 2 and 3) |
| 31 | Soldiers lead a moving target: her place kept every 0.25 s (last four), velocity = newest − oldest × 1.3333, aim at place + velocity × the round's time there when seen within 0.1 s; aim up for drop when `GravityScale` is set (round 80) ([soldier-fire-control.md](soldier-fire-control.md)) | `FireCtl_Think` 0x822C95D8, `Aim_LeadTime` 0x822D5620 | `m2-alpha` `combat.rs` `npc_shoot` (reuse `gunner_aim::Watch`, `gunner_aim::aim`); soldiers' rounds now fly at their speed (`Projectile::Army`), so the round's time there is real | Her car crossing at 20 m/s, 50 m off: after 0.75 s the soldier's aim point is ahead of her by 20 × the round's time there | **Ported**: soldiers lead (`Npc::lead`, `npc_shoot`); crossing at 20 m/s, 50 m, 100 m/s rounds: 0/40 hit aimed at her, 18/40 led |
| 32 | Soldier and gunner bursts: burst and pause straight from the close values at `MinFireRange` to the far ones at `FireRange`; pause doubled while no player camera has the shooter in view; no jitter (round 80) | `FireCycle_BurstAndPause` 0x822F0098, `FireCtl_Think` 0x822C95D8 | `m2-alpha` `npc.rs` (burst), `combat.rs` `gunner_burst`; use `FireCycle` | Assault rifle at 35.5 m: bursts of 0.8 s, pauses of 5.25 s (10.5 s out of view), every time the same | Ported (`FireCycle` for soldiers, her gunners and crews; the 15 m close switch and ±25% jitter are gone) |
| 33 | A person's reach is 1.1 × `FireRange` (80 m with no `WeaponHint`); he gives up after 2 s unseen (vehicles 5 s) (round 80) | `FireCtl_Think` 0x822C95D8 | `m2-alpha` `npc.rs` fire test | Assault rifle (`FireRange` 70): fires at 76 m, not at 78 m | Ported (`npc::reaches`, `LOST_PERSON`; crews `CREW_LOST`) |
| 34 | Lift 5.0 sets the rotor to 0.95 at once; an idle AI helicopter sends -1 (rotor spins down) unless its goal says `MaintainRotorSpeed` or its hold entry's flag is set, then 5.0 (round 80) ([flight.md](flight.md)) | `HeliSim_SpinRotor` 0x821A2150, `TaskHeliIdle_Think` 0x822AF0E0 | `m2-engine` `physics.rs` `Rotor::spin`; the AI helicopter's idle | Idle with `MaintainRotorSpeed`: spin 0.95 in one step and no climb; without: spin falls | Ported: 5.0 case (`KEEP_ROTOR_LIFT`); the idle task (`HeliPilot::rest`) for a landed delivery, `MaintainRotorSpeed` from `Ai.Goal`/`Ai.Deploy` (`Command::KeepRotor`). Not ported: the hold-entry flag, the settle-height branch |
| 35 | Passers-by: keep the zone's people count (+0x28; 2 outside zones) out by the far ring (62 to 70 m, every 0.1 s) and the near ring (8 m, every 0.5 s), at most 10 a frame; kept within 50 m, taken past 100 m, between only when unseen (round 81) ([population-density.md](population-density.md)) | `Population_TopUp` 0x82266090, `SpawnTimer_Far` 0x8226A968, `SpawnTimer_Near` 0x8226AAD0, `Population_KeepTest` 0x82263318 | `m2-alpha` `roads.rs` `place_people`, `npc.rs` walkers, `m2-engine` `population.rs` `PeopleTimers` | A zone of 6 people: 6 out within 70 m in about a second; walk 120 m away and they are gone, new ones ahead | Ported: keep test (#1085), timers, rings, groups, spot rules; people's clear-box test (PR claude/people-clear-box: the vehicles' box, once per ring point at the group's first spot) |
| 36 | During a pursuit: no new passers-by and no doubling of traffic (round 81) | `Population_TopUp` 0x82266090 | `m2-engine` `road_population.rs` `wanted`, `npc.rs` | Start a pursuit in a dense zone in a car: vehicles wanted = zone count, not twice; no new walkers | Ported (#1084): `game.rs` `walker_cap` and `road_population::wanted`, test `no_passers_by_come_out_during_a_pursuit` |
| 37 | Pursuers: leash 200 m (400 m boats and helicopters), unseen waiting ones pruned past 100 m (round 81 re-check of the pursuit page) ([pursuit-units-and-sm-instances.md](pursuit-units-and-sm-instances.md)) | `Pursuer_CheckRange` 0x82236588, `PursuitWaiting_Prune` 0x82236D40 | `m2-alpha` `pursuers.rs`, `gunships.rs` | A pursuit car 210 m behind her is removed the next tick | Partly ported (#1041): the leash takes cars, boats and gunships out, pursuit or not (0x822371F8 runs it every tick); the invented 900 m `VANISH` is gone (deliveries keep their own, `flights.rs`). Not ported: pruning unseen waiting ones past 100 m (`pursuit_units::cleared_unseen` is tested but nothing calls it) |
| 38 | Subdue and carry as the engine does them: a taken scripted prompt is matched by its text hash (`[ContextAction.Subdue]`, `[ContextAction.Carry]`); subdue only from `KnockedDown` `Idle`, paired `Subdue` action, ends when the attacker's `SubdueAttacker` clip ends and sets the subdued flag; carry attaches the pair (key 0xCBC1EB51) and plays `PickUp` on both; no struggle minigame (round 82) ([contract-flow-and-hvt-capture.md](contract-flow-and-hvt-capture.md)) | `ContextAction_TakeScripted` 0x8222A5A8, `Subdue_Start` 0x8225BE88, `Subdue_Finish` 0x8225C070, `Carry_Start` 0x8225C248, `Carry_Drop` 0x8225C890 | `m2-alpha` `mission.rs` (context taken), `npc.rs` `Down`, `action_prompt.rs` | Bash an HVT, take Subdue: she turns to the target, both play their `Subdue` sides, the target is `Subdued` `Idle` when the attacker's clip ends; Carry: both play `PickUp` | Ported (#1089, #1309): subdue only from `KnockedDown` `Idle`, she faces them from 1 m, both sides' clips play, it lasts her `SubdueAttacker` clip; carrying, both play `PickUp` (`npc.rs` `carry`, `mission.rs` `carry_pickup`) and the one carried plays the `Carried` clips, which put them on her shoulder |
| 39 | Load the prisoner with the player's `StowHvt` prompt (kind 18): offered while she carries someone (flag 0x10) at an entrance with a free seat (slotless seat flagged 0x200000, or a free slot) (round 82) | `Player_PickUseAction` 0x82432F68, `Entrance_FreeSeat` 0x822A6A90, `Player_OnFootUse` 0x824333E0 | `m2-alpha` `mission.rs` (carry block), `action_prompt.rs` | Carrying the HVT beside the landed extraction helicopter: the `StowHvt` prompt shows at its free seat, and only a press seats her | Ported (`ride.rs` `stow_seat`, `game.rs`): `StowHvt` at an entrance with a seat no one holds, the press stows them, she stays on foot; `LOAD_REACH` gone. Not ported: the 0x200000 slotless-seat rule; a prisoner in any other vehicle is not drawn |
| 40 | Pin the contract payouts and retry with a scripted test: capture pays `nCash`, kill half (`EnableCashRewardHalving`), `nCashOverride` in full; a failed contract's Retry loads "retry" (round 82) | Scripts `MrxRewardData`, `MrxTaskJobVerifySet`, `MrxTaskContract` | `m2-game` `mission.rs` tests | A 10,000 bounty: 10,000 captured, 5,000 killed | Payouts pinned: `cargo run -p m2-game --example rewards -- <vz.wad>` runs the game's own `MrxRewardData` headless (capture 10,000, kill 5,000, `nCashOverride` 7,000 with halving on: RESULT PASS) |
| 41 | The `Minigame` event as the engine runs it: a tap's "update" passes the seconds since the last update (the hijack's tug of war adds 1 − that per tap, so slow taps lose); a wrong button fails a press, tap or alternate test; a hold sends running updates and fails on release (round 83) ([player-hijack-and-melee.md](player-hijack-and-melee.md)) | `EvMinigame_Test` 0x82356730; script `MrxActionHijack` `HandleTapMinigame` | `m2-game` `hijack.rs` `check_minigame` | M1A2 tug of war: tapping B every 0.5 s wins its rounds, every 1.5 s loses them; pressing X during it fails the hijack | Ported: a tap is worth 1 − seconds since the last, another pad button fails press/tap/alternate (`m2-game` `hijack.rs`). Not ported: a hold's running updates and failure on release |
| 42 | Bash repeat: a new press bashes as soon as she is out of the last bash action; presses during one are dropped; no other cooldown, no combo (round 83) | `Player_OnFootUse` 0x824333E0, `MeleeBash_Start` 0x8222A828 | `m2-alpha` `combat.rs` (`takes_bash`, `can_bash`) | Mash bash: one bash per bash clip, the next starting the frame the clip ends | **Ported**: refused only during a bash |
| 43 | The player's rifle and machine-gun rounds fly: each leaves at `Velocity` × `HumanBoost`, started as far along as the shot overshot, and is tested for hits along each step's segment; no hitscan (round 84) ([player-weapons-aim-assist.md](player-weapons-aim-assist.md), [weapons.md](weapons.md)) | `Projectile_HitTest` 0x82296940 | `m2-alpha` `combat.rs` (`player_shoot`, `cast_shot`) | A rifle round at a soldier 100 m away lands after 100 / speed seconds, not the frame it is fired | Ported (her rounds fly as `Projectile::Bullet`; #1258 drops the reach) |
| 44 | Damage drop over range: `max(DamageMinimum, Damage − DamageDropoff × min(d − DamageDropoffStart, DamageDropoffStop))`, then `HeroMultiplier` for the player (round 84) | [weapons.md](weapons.md) (round 12) | `m2-engine` `weapons.rs` `Ammo::damage_at` | A round 10 m past the start loses 10 × `DamageDropoff`, floored at `DamageMinimum` | Ported (`Ammo::damage_at`) |
| 45 | Headshots: a player's round whose line passes within about 0.16 m of a person's head node (hash 0x705C4508) does ×1000 (round 84) | `Hit_IsHeadshot` 0x8228BB90 | `m2-alpha` `combat.rs` (round hits) | One pistol round through a soldier's head kills him; one in the chest does not | Ported (#1065): `m2-engine` `weapons.rs` `headshot`, test `a_round_past_the_head_node_is_a_headshot` |
| 46 | Aim assist is a sticky camera yaw pull: the gun's `HumanCameraModifier` picks one of three sets (`AimAssist` 3: set 1 if horizontal close ≥ 1 and far < 0.1, set 2 if both < 0.1, else 0); strength lerp(close, far) from 5 m to 25 m × stick strength (still / moving / full stick 0.7 / 0.7 / 0.2 in set 0; 0.7 or 1.0 in the first 3 s of aiming) × fade-in over 0.25 s × fade-out over 0.5 s; yaw only; rounds are never bent (round 84) ([player-weapons-aim-assist.md](player-weapons-aim-assist.md)) | `CameraOnFoot_PickFeel` 0x824C3E98, `CameraOnFoot_Defaults` 0x824C6150, `CameraOnFoot_AimAssistStrength` 0x824C5098, `AimAssist_StickyYaw` 0x824BAB40 | `m2-engine` `weapons.rs` (`AimAssist`), `m2-alpha` `combat.rs` (`assisted_aim`), the on-foot camera | Rifle, stick still, soldier crossing at 10 m: after 0.25 s on target the camera follows 0.7 of his drift; no round leaves off the crosshair line | Ported (#1066): `m2_engine::aim_assist`, the sticky yaw pull on the on-foot camera |

**Nothing to port** (traced, the port already matches or the scripts do
it): faction mood never decays and bribes (economy.md); support fuel and
refunds; cash and fuel pickups through `AddCashQty`/`AddFuelQty`; outpost
alarms and reinforcements (`alarm.rs`, the scripts); vehicle burn-out
(`durability.rs`); HUD prompt timing; the contact dispatch loops; the
allocator. Damage is **not** scaled by difficulty: the 360 reads the
setting only in 0x8239B3C0 and 0x8239CD40, so the port must not add it. The helicopter rotor's state 2 is never set by any code (round 80), so it needs no port. A soldier's own movement does not change his aim (round 80). The contract flow (start, fee, bonuses, fail, retry) is all script, and every native it uses is ported (round 82). An HVT capture has no struggle minigame (round 82).

---

## Animation

### A1

**One fixed crossfade for every animation change** · Animation/movement · P1

1. **Original:** *Unknown.* We have located the data but not decoded it.
   The resident block holds an animation-transition table (`ab8fe34b`),
   and the human templates name a state graph (`HumanAnimationSystem`
   field `ece70371`) besides the action table (`6802c321`). These come
   from the hijack round H7 notes. Neither table is parsed. No consumer
   has been traced, so we don't know how the game picks a blend time or
   curve.
2. **Ours:** `m2_engine::Animator` fades linearly over 0.25 s for any
   looped change and over 0.1 s for one-shots, whatever the two clips are
   (`crates/m2-engine/src/anim.rs:651`, `:668`, `:677`, `:687`, `:782`).
   Invented.
3. **Difference:** Starts, stops, turns and stance changes all blend the
   same way. Where the original snaps or blends for longer, ours does not.
   This has not been measured against footage.
4. **Likely cause:** Shared. The transition data is not decoded, so every
   transition falls back to one constant.
5. **Evidence:** Data: `ab8fe34b` and the `ece70371` graph in `vz.wad`.
   360 code: the function that reads those tables and sets the blend.
   Footage: frame-stepped start, stop and stance changes (PC and Xbox
   frames). These measure the visible timing only and say nothing about
   the mechanism.
6. **Correction:** Decode `ab8fe34b` with the existing `animation_table`
   parser, which handles the same `UCFX` INFO/TYPE/VALU layout. That gives
   recovered data. Trace its consumer in the 360 program to establish what
   the columns mean (from/to keys, blend time, curve, sync). That traces
   the consumer. Then give `Animator::start` a blend time and curve looked
   up per transition, and keep today's values as the fallback when no row
   matches.
7. **Verification:** Unit tests that decoded rows match the values read on
   the PC. An emulator test of the traced selection function against our
   lookup, for the Verified level. A transition log in play
   (`from -> to, blend`) showing how many transitions use table values vs.
   the fallback, before (0%) and after. A frame-stepped footage comparison
   of three transitions (idle to run, run to stop, stand to aim) on two
   heroes, as a visible check only.
8. **Risk:** High, because every character uses the `Animator`. Guard it
   with the per-transition fallback and a roster-wide check of all three
   heroes and the soldier rigs before merging.

**Update 2026-12-12:** items 1 to 6 above are out of date. The blend time
is traced and ported (`crates/m2-engine/src/blend.rs`): the human
animation driver (0x82420A00) asks the blend-time function 0x8241FCA8
for each action change (0.2 s by default, a snap into jumps, landings,
exits, get-ups and the hijacks, 1/15 s into staggers and from a landing
to `Idle`), and the locomotion node fades between gaits over 0.3 s. The
`transitions` table (`ab8fe34b`) has no reader in the 360 program. Left:
the frame-stepped footage comparison (item 7); moved to P3.

**Update 2026-12-16:** compared joint by joint with the 360 game in Xenia
(walk, run, sprint, pivot, jump, aim, fire, reload, switch, bash), and
ported what differed: a weight for each gait, actions over a snapshot of
the pose on screen, the aim's own fades, a raised gun that does not crouch
her ([animation-graph.md](animation-graph.md)), the take-up at the stow's
event, and the reloads three guns have of their own. The invented 0.6 s of
aim after a shot is gone. Her joints are now 1.9 to 3.9 degrees off the
360's on average, by move (2.3 to 5.8 before). Left:
- the launcher at rest: ours rides in the rifle's pose, the 360 plays the
  `rocket` class's own idle (about 6 degrees off on average);
- aiming in from a sprint: her arms are about 14 degrees off for the 0.7 s
  she slides;
- a jump's first steps after landing (up to 12 degrees for 0.3 s);
- soldiers' run stop does not look at their gun's state;
- swimming was not captured, so it is not compared.

### A2

**Playback rate vs. ground speed** · Animation/movement · P1

1. **Original:** *Unknown* how the engine sets a clip's rate. Recovered
   data covers only the column names and types: both clip tables carry
   `MinTimeScale` and `MaxTimeScale` (f32) per row, in the vehicle table
   (`182624e1`) and the on-foot table (`e00b080c`)
   (`crates/m2-assets/src/animation_table.rs:573`, `:723`). We have not
   surveyed the values. The hijack rows sampled hold -1. That these
   columns limit a speed-matched rate is a guess from their names.
2. **Ours:** A moving gait plays at `moved / clip_speed`, clamped to the
   range 0.6 to 1.4 (`crates/m2-alpha/src/player.rs:1031`). Invented.
   Soldiers use similar rates (`crates/m2-alpha/src/npc.rs:1173`, `:1619`,
   `:2043`).
3. **Difference:** Feet slide when the movement speed falls outside the
   clamp, and clips may speed up or slow down where the original holds
   them. Not yet measured.
4. **Likely cause:** Shared. The tables' limits are unread, so the clamp
   stands in for them.
5. **Evidence:** Data: the two columns in every row. 360 code: where a
   clip's rate is computed from the character's speed, and what -1 means
   there.
6. **Correction:** Survey the column values across all rows (recovered
   data). Trace how the engine uses them (consumer traced). Then apply each
   row's limits to the clip that row selects.
7. **Verification:** First, a foot-slide metric: the world speed of each
   foot node while it touches the ground, averaged over 10 s of walking,
   running and sprinting, for each hero, along a fixed path as an
   automated test. Report it before and after. Second, unit tests of the
   limit lookup per row. Third, an emulator test of the traced rate
   function, for Verified.
8. **Risk:** Medium, because it touches every moving character. Guard it
   with the foot-slide metric across all rigs.

**Update 2026-12-09 (time-scale survey):** items 1 to 4 above are out
of date. The consumer is traced and ported (`m2_alpha::scene::gait_rate`,
`m2_assets::animation_table::clip_rate`): from the 360 code, a moving
gait plays at `moved / clip speed` with no clamp (82808468), and a
standing clip at its row's rate, a per-character point between
`MinTimeScale` and `MaxTimeScale` (82801650, 82800FB8); the invented
0.6 to 1.4 clamp is gone. The survey
(`crates/m2-engine/examples/timescales.rs`): of the on-foot table's 1484
rows, 88 set limits (60 at 1.0 to 1.5, 16 at 0.8 to 1.2, 5 at 0.5 to
1.5, 4 at 0.9 to 1.2, one each at 0.9 to 1.0, 1.5 and 2.0); the vehicle
table's 2847 rows set none, so vehicle clips play at 1. The alpha looks
limits up by a clip's first row (inferred), where the 360 reads the row
its pick chose (82801508). They differ for 3 clips only: `9c02a371`
(generic rows 36 and 37 at 0.5 to 1.5, a carried-box row without) and
the two fidgets `a1dcef52` and `ad1cebd5` (their characters' idle rows
without limits, their `Upright_Fidget` rows at 0.9 to 1.2). None is a
clip the alpha plays: the fidget rows are two non-hero characters' with
their own equipment classes. No change made; the per-row lookup would
matter once those characters fidget. The foot-slide metric (item 7)
is still to do.

### A3

**Locomotion clip selection takes three different paths** ·
Animation/movement · P2

1. **Original:** We have recovered the table data: the layouts, the rows,
   and the chain from action key to handle (table `6802c321`) and from
   handle to clip (`e00b080c` on foot, `182624e1` for vehicles)
   (`crates/m2-assets/src/animation_table.rs:1`). Two rules are inferred
   from how the rows overlap: that this is the order the runtime looks
   them up, and that the most specific matching row wins. Hijacks driven
   this way match the hijack footage. That is behavioral evidence, but it
   is not a traced consumer. *Unknown:* which action keys the runtime
   issues for locomotion.
2. **Ours:** Gait handles are inferred from clip speeds alone
   (`crates/m2-alpha/src/scene.rs:144`, where a comment says "the handles'
   names are not known"). Clips are then chosen four ways: by table, by
   name, by measured root speed (`m2_engine::Locomotion::choose`,
   `crates/m2-engine/src/anim.rs:536`), or by matching footage. Jennifer's
   picks are kept even where the table disagrees (`scene.rs:172`).
3. **Difference:** Heroes and soldiers can play different clips from the
   ones the game would pick. So far, each correction has been made per
   character.
4. **Likely cause:** Shared. The locomotion action keys and the state
   graph that issues them are not decoded.
5. **Evidence:** Data: the table `6802c321` rows with stance `Upright`
   (columns `Stance`, `Action`, `LocomotionMask`), and the `ece70371`
   graph. 360 code: the code that sets the character's action key from
   its movement state. The existing log line "hero clips: <hero>: <slot>
   <hash> from row ..." already records where the table and the pick
   disagree.
6. **Correction:** Report first and change later. Build the coverage
   report (roadmap deliverable D4), which lists the table's clip and the
   clip in use for each character and state. Once the locomotion keys are
   traced in code, resolve every character through the tables. Keep a
   footage-matched pick only where evidence shows the game doesn't use the
   table's clip there.
7. **Verification:** Count the coverage report's disagreements before and
   after. Every disagreement that remains gets a written reason. An
   emulator test of the traced key selection, for Verified.
8. **Risk:** High for appearance, since this can replace picks Brendan has
   approved. Don't switch a pick without a footage check.

**Update 2026-12-08 (gait coverage report):** the example
`crates/m2-engine/examples/gaitcoverage.rs` resolves every gait of the
three heroes and of the 20 `HumanAnimationSet`s (with the soldiers' blank
one), rifle and unarmed, three ways: by root speed, by the alpha's gait
key clip, and by the handle the 360's locomotion node names
(`Upright_Walk_Forward`, `Upright_Jog_Forward`, `Upright_Run_Forward`,
`Upright_Sprint_Forward`; from the 360 code, the node's list at
0x82B4DA98) through the 360's row ranking (82410A18, 82411638, 82801508).
Of 215 gaits, 212 agree: every key's first row names the 360's handle,
and the alpha plays a clip of the row the 360 would pick. The 3 that
disagree are all Jennifer's, where the alpha keeps her footage-matched
picks over her own rifle rows: idle `01ca8a69` (listed only in Mattias's
unarmed row 960; the table gives her row 1277), walk `067ab57f`
(another set's unarmed row 1439; hers is row 1284, `3f845392`) and run
`10912665` (Mattias's rifle row 976; hers is row 1285, `e34014c3`). Her
sprint and full sprint, Mattias's and Chris's gaits, and the people's
already come from the table. The fix (her gaits by the table) waits for
a footage check, as the risk line below asks.

### A4

**Update 2026-12-09.** The five partitions (0x82412CE0's lists) and the
blend's per-bone normalised sum are ported (`m2-engine` `partition.rs`):
a clip laid over the legs is `UpperBody` over `LowerBody`, bones in
neither take the reference pose. The table's layered rows
(`examples/layeredrows.rs`; from samples): 55 of 1,019 rows lay
`UpperBody` over a locomotion mask, and none of them is driven, so the
root rule never applies to a layered row. 48 use `LowerBody` (aiming idle,
reloads, grenade throws, melee bash, fire, emotes, grapple and eight
unnamed actions); the 7 on 0x7467CD6E are `GrabGrenade`, `HoldGrenade`,
setting off placed C4 (0x0798A42D, its clips with the `C4 Detonator` in
use; ported) and one unnamed looping action (0x35B0DBCF), Upright and
Crouched. The
port plays no grab or hold clip (its throw is one clip), so every
layered clip it plays takes `UpperBody` over `LowerBody`, as the rows say.

**Update 2026-12-10.** People aiming over moving legs (the generic rifle
sweeps, not a hero's own) now lay the sweep the same way, `UpperBody`
over `LowerBody` by bone weight (`scene.rs` `lay_aim`), instead of the
hard switch at the derived waist; the row (aiming while moving) is one of
the 48 `LowerBody` rows. There is no aim twist bone in the 360: the
locomotion node poses every aim by holding its sweep clips at the yaw's
point (`m2-engine` `aim_sweep.rs`, 0x8280AED8), for people and heroes
alike. The port's waist twist (`Rig::point`) runs only for a rig without
the sweep clips, as a fallback (invented), as does the hard split for a
skeleton without the partitions' bones.

**Upper/lower-body layering** · Animation/movement · P2

1. **Original:** *Unknown.* For recovered data we only have the column
   names: table `6802c321` has `PartitionMask`, `ActionMask` and
   `LocomotionMask` columns (hijack round H7). We have not surveyed their
   values. That they say which body parts an action drives is a guess
   from the names.
2. **Ours:** The upper body is every node above the waist, found by
   walking from the hands (`crates/m2-engine/src/anim.rs:110`). There is a
   hard switch between masked and unmasked nodes. This rule is ours and
   invented.
3. **Difference:** Not measured. Possible symptoms: aiming or reloading
   while moving twists the spine differently from the original, and the
   mask has a hard edge at the waist.
4. **Likely cause:** Shared. The mask data is unread.
5. **Evidence:** Data: the mask columns. 360 code: how a partition mask
   is expanded to bones, and whether it carries weights.
6. **Correction:** Decode the masks (recovered data), then trace how they
   expand to bones (consumer traced). Use them in place of the derived
   split where they exist.
7. **Verification:** A unit test comparing each action's decoded mask
   with the derived one, reporting the node differences per rig. A
   footage check of aim-walk and reload-run, as a visible check only.
8. **Risk:** Medium, since it affects all armed characters. Guard it with
   the per-rig mask diff and the foot-slide metric.

### A5

**Jump and landing** · Animation/movement · P3

1. **Original:** *Consumer traced* (refreshed 2026-12-09). The human
   physics constructor (0x82176F38, tail from 0x82177500) hands
   `_HumanPhysics` `JumpHeight` (+0x1c) to Havok's jumping state
   (0x82691DC8), `MaxAirSpeed` (+0x4c) to the in-air state and `Gravity`
   (+0x58) to the object's own gravity (+0x254); the registered defaults
   are at 0x823EAE98 (`crates/m2-engine/src/on_foot.rs` module docs).
2. **Ours:** The jump is ported from those fields (`on_foot.rs`):
   Jennifer's record gives `JumpHeight` 1.0, `Gravity` 16.5 and
   `MaxAirSpeed` 12 (`crates/m2-alpha/src/player.rs` `JENNIFER`, for a
   player whose template isn't read). The take-off starts at the
   take-off clip's `jump` event. The jump clips play
   as authored, feet on her origin: the 360's action driver keeps the
   root of an action whose row isn't `Driven` (weight 1, see
   [animation-events.md](animation-events.md)), and no jump row is
   (`drivenrows` example). The port's old pinned pelvis lifted her feet
   up to 0.26 m off the ground in the take-off (`jumppose` example; #1054).
   The rise's clip snaps in (blend 0 into `Jump`, 0x8241FCA8) a 360 step
   after the launch, as the physics posts `JumpInAir` once its step has
   lifted her (0x82178088; the step between is inferred from the landing's).
   A landing plays to its clip's end (`LAND_FADE` applies to bashes
   only). Still invented: `MIN_AIR` 0.15 s before touching the ground
   counts as landing, and the 1.0 / 1.5 m/s running take-off and landing
   speeds (`RUNNING_JUMP`, `RUNNING_LAND`).
3. **Difference:** Height and airtime follow the record: the jumping
   state's first step (0x82691CA8) gives `sqrt(2 |g| h)` up
   (`HumanMotion::jump_speed`), its second goes to the in-air state
   whether or not the ground still holds her, and that hands back to the
   ground as soon as it does (0x8268DAE0): ported (`player.rs`
   `in_the_air`). Only the thresholds above may differ.
   Not rechecked against footage.
4. **Likely cause:** The remaining invented thresholds above.
5. **Evidence:** 360 code: the state switches that pick a running
   take-off and landing. Footage: jump arcs against objects of known size.
6. **Correction:** Read the running / standing picks, and replace the three invented thresholds.
7. **Verification:** Measure apex height and airtime for a standing and a
   running jump, before and after. Compare with footage measurements
   (Approximated) or with an emulator of the traced controller (Verified).
8. **Risk:** Low to medium. Autoplay's hop helpers depend on jump height,
   so re-run the autoplay contracts that use them.

### A6

**Ragdolls** · Animation/movement · P2

1. **Original:** *Unknown.* The collision data (`PHY2`) has body records
   with mass and inertia (recovered data). We haven't established whether
   characters carry an authored ragdoll, with bodies and joint limits.
2. **Ours:** A ragdoll is built from the skeleton's bones, with sizes
   clamped to 0.07 to 0.7 m (`crates/m2-engine/src/physics.rs:1260`) and
   a joint slack of 2 cm (`:947`), both invented. The handover from
   animation at death and knock-down is our own design.
3. **Difference:** Playtest 4 reported "ragdolls stretch". By
   construction, limb limits and mass distribution differ from the
   original.
4. **Likely cause:** We don't read any ragdoll data.
5. **Evidence:** Data: search the character models' `PHY2` sections and
   other asset types for ragdoll bodies and constraints. 360 code: the
   ragdoll setup and the switch from animation to physics.
6. **Correction:** Start with a research round. If authored data exists,
   build ragdolls from it.
7. **Verification:** A ragdoll test scene with a 2 m drop and a blast at
   3 m. Report the maximum joint separation and the settle time per hero.
8. **Risk:** Medium, because deaths are frequent. Guard it with the test
   scene across every rig.

**Update 2026-12-01.** The blast launch is the 360's (#722, the random
push point #725). Limp bodies now run the 360's own Havok joint motors and
in-flight tumble (#737, #738), fall damage from the top of the arc (#730)
and the limp-body camera (#721). Still invented: `hold_ragdolls_together`
(0.02 m slack), a rapier workaround with no 360 counterpart; the motors
shape the pose but do not hold the joints together (worst stretch 0.12 m).
The mapping of Havok's position motor onto rapier is inferred.

**Update 2026-12-10.** The joint hold is gone. Its cause was one bone: the
spine link between hips and chest (node 0x66A26CFF) has no mass in the
asset, so rapier gave it infinite mass and the solver could not hold
the joints on either side of it. The 360's ragdoll builder (0x8218F980)
looks that bone up by name and gives its body 20 kg (0x820BB204)
before the ragdoll enters the world; the port now does the same
(`RagdollBone::built_mass`). With no hold, a blast's throw opens no
joint past 0.24 m (8.7 m before), and a body lying still settles at
0.001 m (0.75 m before; `examples/ragdollcheck.rs`). The whole body is
20 kg heavier, so a blast lifts the hips to 3.76 m instead of 4.84 m
(Xenia: 1.6-2.9 m).

**Update 2026-12-10 (2).** The same builder's per-body settings are
ported: linear damping 0.3, angular damping 0.4, speed limits 50 m/s
and 4 rad/s (they were 0, 0.8, 132 m/s and 3 pi rad/s, the generic body
builder's). The fields are confirmed against the rigid-body constructor
(0x8262A168), which stores the builder's own dampings and limits in the
same places. The builder applies them only while 0x831334EC is empty.
That global is a cache of the first ragdoll built, which every later
ragdoll is cloned from, so every ragdoll in play has them. A blast's
fixed throw: hips 3.76 to 3.54 m, first down 9.0 to 7.1 m out. Twenty
jittered throws: median 5.4 to 4.7 m (Xenia: 7.5-11 m out, 1.6-2.9 m
up, a wrecked car's rider, so a loose comparison). Not ported: Havok's
constraint-tree inertia pass (factor 1.5) and a motion type change (5),
which rapier has no direct counterpart for.

**Update 2026-12-11.** The people's knockdown timings follow the 360's,
as hers did: 0.3 s into lying (the stand-in clip, was 1.0 s), up as the
`KnockedDown` `Getup` clip ends (was 1.5 s), and 3 s down when a
knockdown names no time (`TossGetupSeconds`, was 10 s). The A6 row is
closed; what stays open is listed in the coverage row.

**Update 2026-12-16.** Bodies no longer fold up (#1516). Two causes. The
joints' cone and plane limits were on each other's axes, so a thigh went
60 degrees sideways. And the builder's last pass was missing: 0x8268B068
raises each body's inertia to what hangs from it (factor 1.5,
0x820BB6AC), without which the 2 cm spine link held neither the hips nor
the chest (`m2_engine::ragdoll_inertia`). `--knockdown-check` measures it.
Inferred: Havok's cone and plane as angles about the joint's axes.

### A7

**Root motion vs. code-driven movement** · Unknown pending investigation ·
P2

1. **Original:** *Recovered (2026-12-01,
   [locomotion.md](locomotion.md)).* The stance and action table's
   `Driven` column decides: `true` or `gravity` rows (hijacks, vehicle
   entry and exit, ladders, pickups, vaults, dives, cover moves, long
   staggers) move the body by the clip's root through the character,
   capped at 30 m/s; every other row is moved by code. Earlier note:
   from recovered data, locomotion clips carry
   their travel on the root track. We haven't established whether the
   game moves the character by the clip (root motion), by code, or each
   in different states such as hijacks, vaults, climb-outs and melee.
2. **Ours:** Root motion is always stripped horizontally, and code moves
   the character (`Pose::strip_root_motion`,
   `crates/m2-engine/src/anim.rs:236`). Hijacks place clips from the
   vehicle's origin with per-vehicle lifts fitted to footage
   (`crates/m2-alpha/src/hijack.rs` module docs, Approximated).
3. **Difference:** Unknown until the original is established. Possible
   symptoms: sliding during turns in place and stops, and the need for
   per-vehicle hijack offsets.
4. **Likely cause:** Shared, if the original uses root motion in some
   states.
5. **Evidence:** 360 code: where the character's position is advanced,
   and whether that code reads the root track.
6. **Correction:** Decide after the research. Make no change before it.
7. **Verification:** For each state traced to use root motion, compare
   root displacement with character displacement over the clip and report
   the error in cm.
8. **Risk:** High if changed broadly. Limit changes to the states the
   code shows, and re-run the hijack set.

**Update 2026-12-10.** A soldier's short and long staggers (rows
`gravity`) move the body by the clip's root through the capsule
(`npc.rs` `driven_walk`, on `on_foot::driven_velocity`). Before they
stood still for the clip; the soldier's moving stagger clips carry the
root 0.8 to 2.2 m (`examples/clips.rs`). Going down to lie
(`ProneTransition`, clip 479c4a51) is driven the same way; its root ends
where it began (0 m net), so it shows little. Getting up (`Prone`
`UprightTransition`) is not a driven row. Still stripped: the hero's driven rows, the dives (no
sender) and `DieAnimatedRagdoll`.

### A8

**Decoder residuals** · Visual discrepancy · P3

1. **Original:** Recovered data (format). All 4,232 Havok 5.5 clips
   decode, and they agree with an independent decoder within 7.6e-6
   (PR #8). That shows two decoders read the data the same way. It is
   not verification against the original runtime's decompressor.
2. **Ours:** 14 clips show large steps at wavelet block seams. 10 clips
   name nodes that no model has. Clip header bytes 0x14 to 0x23 and the
   `trnm` layout signature are unknown (project notes, animation format).
3. **Difference:** A visible pop on those 14 clips, if they are played.
4. **Likely cause:** Either a decoding detail at block boundaries, or the
   data really steps there.
5. **Evidence:** Data; 360 code: the wavelet decompressor.
6. **Correction:** Trace the 360 decompressor's seam handling (consumer
   traced) and compare.
7. **Verification:** A seam-step metric per clip, defined as the largest
   per-frame rotation change at a seam compared with inside a block,
   measured before and after. An emulator test of the traced decompressor
   on those 14 clips, for Verified.
8. **Risk:** Low. The decoder has a test corpus, so re-run it.

## Character movement

### M1

**On-foot movement** · Animation/movement · P2

1. **Original:** *Mostly recovered.* The start, turn, run stop and air
   control are ported (`on_foot.rs`); the character's slope limit (60°),
   its 0.1 m capsule lift and the absence of a step height are in
   [locomotion.md](locomotion.md) (2026-12-01). Earlier note: footage
   would show whether the heroes ease into and out of a run. Nothing has been measured, and footage would
   show only the visible result, not the controller's internals.
2. **Ours** (refreshed 2026-12-09): `crates/m2-engine/src/on_foot.rs`
   ports the 360's human physics: turning to face the way she goes
   (`Turn`, the record's `MaxRotation`), the build-up and drop of speed
   against the ground state's full speed, the in-air speed cap
   (`MaxAirSpeed`), the jump (see [A5](#a5)) and the run stop. The
   capsule is Rapier's kinematic one with the 360's 60-degree slope
   (`MAX_SLOPE`), no lift (`CAPSULE_LIFT` 0) and no step setting.
   Invented still: the 10 rad/s turn while swimming
   (`crates/m2-alpha/src/player.rs` `TURN_RATE`).
3. **Difference:** Not measured against footage or an emulator since
   the port. Rapier's shape cast stands in for Havok's character proxy,
   so contact with steps and edges can differ.
4. **Likely cause:** The proxy's own solver (Havok's) is not ported, only
   the states that drive it.
5. **Evidence:** 360 code: the player character's movement update, found
   through the readers of `_HumanPhysics` (`b5353104` / `5cc8c4d9` /
   `6167d5fc`). Footage: speed over time at the start and end of a run,
   by tracking a hero against the ground.
6. **Correction:** First a research round (consumer traced) to recover
   acceleration, deceleration, turn rate, air control, and the step and
   slope rules. Then reproduce them in the controller and keep Rapier only
   for the shape cast.
7. **Verification:** Deterministic controller tests on flat ground and a
   30-degree slope: time to top speed, stopping distance, time to turn
   180 degrees, and lateral change while airborne. Compare with an
   emulator of the traced code (Verified), or with footage-derived
   numbers where no code is traced (Approximated).
8. **Risk:** High. Autoplay, every mission's on-foot route, the climb
   driver (PmcCon004) and co-op all depend on this. Re-run the autoplay
   contract set after the change.

### M2

**Gait speeds** · Behavioral discrepancy · P1

1. **Original:** Recovered data: three `_HumanPhysics` field values per
   hero (`b5353104`, `5cc8c4d9`, `6167d5fc`). Inferred: that they are
   walk, run and sprint speeds (heroes notes). No consumer has been
   traced.
2. **Ours:** Jennifer walks at 1.4, runs at 5.0 and sprints at 7.2 m/s
   (`crates/m2-alpha/src/player.rs:20` to `:25`). These values were
   chosen inside the measured speed bands of the game's clips
   (Approximated). Other heroes are scaled by their template's values
   against hers.
3. **Difference:** The pace may differ from the original, which also adds
   to A2's sliding.
4. **Likely cause:** The field meanings are unconfirmed, and the absolute
   values aren't taken from the template.
5. **Evidence:** Data: the field values per hero. 360 code: what reads
   those fields. Footage: distance covered over time during a run and a
   sprint.
6. **Correction:** Trace the fields' readers (consumer traced) and use
   their values directly.
   **Refreshed 2026-12-09:** stale. Main reads the paces from the
   template: `_HumanPhysics` `UprightWalkSpeed`, `UprightJogSpeed`,
   `UprightRunSpeed` and `UprightSprintSpeed` (registered defaults
   0x823EAE98, `crates/m2-engine/src/on_foot.rs`; Jennifer's 2, 5, 7 and
   12 m/s in `player.rs` `JENNIFER`), and the on-ground state is handed
   them by the 360's human physics constructor. Still inferred: that the
   alpha's walk, run and sprint keys are those paces. Open: a footage pace
   check.
7. **Verification:** A unit test of the template read. An emulator test
   of the traced speed function, for Verified. A footage pace measurement
   (m/s over 5 s) before and after, as a visible check only.
8. **Risk:** Medium, because autoplay route timings depend on pace.
   Re-run the autoplay contract set.

### M3

**On-foot camera** · Visual discrepancy · P3

> **Status 2026-12-11: done.** The on-foot camera's place, look-at,
> stance offsets and their 0.85 easing are the 360's (0x824C5520,
> 0x824C3158; `Player::foot_rig`, #920, [camera.md](camera.md)); its
> clearance is the 360's nine-ray sweep in place of
> the invented 0.6 m (`camera_clear`, from #1056), kept off her body by
> the 360's own rays at it (2026-12-16, #1519), and the aim assist is
> on main (#1066). The text below is the original finding.

1. **Original:** *Unknown.* Vehicles read `CameraOffset` from their
   templates (recovered data; the field name was matched by hash). We
   don't know whether the on-foot camera has a template.
2. **Ours:** Eye height 1.6 m, distance 4.0 m, closest approach 0.6 m,
   plus shoulder offsets (`crates/m2-alpha/src/player.rs:65` to `:76`,
   `crates/m2-alpha/src/game.rs:268` to `:277`). None of these values
   has a recorded source, so treat them as invented.
3. **Difference:** This sets the framing of every on-foot frame. Not
   measured.
4. **Likely cause:** The values were chosen by eye.
5. **Evidence:** Footage: the hero's height and position on screen at
   rest and while aiming, at a known FOV. Data: a camera template for
   people, if there is one. 360 code: the on-foot camera update.
6. **Correction:** Use the data or code if either gives the rig.
   Otherwise fit the framing to footage and label it Approximated.
7. **Verification:** A screenshot at a fixed spot, pose and resolution,
   compared with a footage frame. Measure the screen positions of the
   hero's head and feet, with the error in percent of screen height.
8. **Risk:** Low, since only the camera changes. Check aiming and the
   camera's wall clearance afterwards.

### M4

**Partly closed 2026-11-27.** From the 360 code, for the player and the people alike (`on_foot::swim`): out of their depth with the water half the standing capsule over the feet (0x82171330); standing once the ground holds the swim shape more than the capsule radius over the water (0x821715F8), and only where the standing capsule fits (`HumanPhys_ApplyStance` 0x82178110 tries it through `HumanPhys_SetShape` 0x8217C870 and leaves them swimming when anything is within 0.01 m, `Physics::room_to_stand`); each step's velocity half way to the stick times the full swimming speed, and half way to the gap to the surface (0x82171634..0x821716FC); the full speed is the larger of `SwimRunSpeed` and `SwimSprintSpeed` (0x82177830); and the turn in the water is the ground's, `MaxRotationSpeed` (0x8217BB60). The stroke is picked by the `Swim` locomotion node's own thresholds, halfway between the swimming paces (0x827F9920, `npc::swim_stroke`), and plays as a gait does (2026-12-10); the model is drawn at the proxy's position with no sink (`HumanPhys_GetTransform` 0x82178338), so the invented `SWIM_FLOAT` (0.35 m) is gone. Where people swim (2026-12-10): no AI code looks for a shore; the path planner lifts points under the water to its surface (0x822E4120), so a swimmer goes on to their task's goal (`Npc::swim_goal`). Still inferred: the straight way there (the planner's probes round obstacles are not ported). Who swims (2026-12-15): only a person without an `Ai` record (the heroes among them). The rest, 253 of the 297 person templates, get `Object.Kill`'s event each step they are in a swimming state (0x8217C4A8, `on_foot::swim::drowns`); seen in Xenia at OilCon020's dock, where three of three men put in deep water died as they began to swim, and Mattias beside them did not. Different still: a dead body in the water bobs at the surface there, and has no buoyancy of its own here; and here a walker is stopped at the edge of water out of his depth (invented, see Still invented), where the 360's path code has no such rule. The record below is the 2026-10-26 audit.

**Swimming** · Animation/movement · P3

1. **Original:** *Unknown.* We haven't read or traced the game's swim
   depth, float height or swim speed. From recovered data: the stroke
   clip's own root speed is 0.81 m/s, its body lies flat with its highest
   node 0.11 m over the hips, and the `Swim` stance's `Idle` gives no
   clip of its own (`crates/m2-alpha/src/player.rs:51` to `:61`).
2. **Ours:** She starts swimming at 1.4 m of water and stands again
   below 1.15 m, with hysteresis between the two (`player.rs:38` to
   `:50`). She floats 0.35 m under the surface, swims at 1.6 m/s (the
   stroke played at twice its rate) and strokes at 0.35 times the rate
   while still (`player.rs:56` to `:62`). All of this is invented. The
   float height was set by eye.
3. **Difference:** Where she starts swimming, how high she floats, and
   how fast she swims relative to her stroke may differ from the
   original. Playing the stroke at twice its rate risks visible stroke
   speed-up and sliding. Not measured.
4. **Likely cause:** Local. No swim parameters are read from the data or
   traced in code.
5. **Evidence:** Footage: a swim from shore (depth at the change, height
   in the water, speed). Data: candidate fields in `_HumanPhysics` or a
   swim template (not searched). 360 code: the swim state's movement
   update.
6. **Correction:** Search the hero templates for swim fields, and trace
   the swim update in the 360 program. Without either, fit the depth,
   float and speed to footage and label them Approximated.
7. **Verification:** Measure the water depth where swimming starts and
   stops, the float height, and the swim speed (m/s over 5 s). Compare
   each before and after against footage, plus a foot/hand-slide check on
   the stroke.
8. **Risk:** Low. Guard the autoplay water exits (out of the sea, boat
   boarding) by re-running the contracts whose autoplay route crosses
   water, and VzaCon001's boat start.

## Physics

### P1

**Vehicle handling model** · Behavioral discrepancy · P3 (was P1)

Refreshed 2026-11-27. Most of this gap is closed on `main`.

1. **Original:** *Consumer traced* for the wheeled drive and tanks. From
   the 360 code: the car set-up (0x8219B5A0, 0x8219BCA8), the springs
   and wheel step (0x8219EF90, 0x8219F510), steering (0x821A020C), the
   engine and gearbox (0x821A0528), the push and its fade by `MaxSpeed`
   (0x8219C518, 0x8219C664), the tyres (0x8219C118), and the tank step
   (0x821A49E8). Every one of the 21 tracked kinds on the island has a
   `_TankPhysics` record and runs the tank step.
2. **Ours:** `crates/m2-engine/src/physics.rs` and `tuning.rs` run those
   steps. Rapier's ray-cast controller only casts the wheel rays and
   applies the spring push. Since 2026-11-27 that push has no cap, as on
   the 360, and the engine's push fades by `MaxSpeed` in reverse too. The
   360's car code never reads `ReverseMaxSpeed`.
3. **Difference (measured, `drivetest`):** 502 vehicles driven. All but
   one reach 0.99 to 1.00 of their data's top speed. 2026-12-11: the
   push's fade is over the last tenth of `MaxSpeed` (0.1 at 0x820BB468,
   0x8219C66C), not the last twentieth. `drivetest` now builds each
   vehicle as the game does, its springs at its template's `_CarWheel`
   nodes (0x8219B5A0 walks the wheel store 0x83651D2C, one wheel per
   record through 0x8219EF90); before, it used the model's wheel nodes,
   four on the Sidecar Motorcycle against its three records. With both,
   133 of 134 kinds reach 0.99: the Sidecar Motorcycle 1.00 (was 0.63,
   slowing as it went), the Fuel Trailer 1.00. The Tank Bike holds 113
   of 120 km/h (0.94), where the faded push meets its drag; its gearing
   doesn't hunt by its data (ratio steps 0.67 to 0.68 against
   Downshift/Upshift 0.57). That 0.94 is as the 360 code has it: the
   push in 0x8219C518 is scaled by k = (MaxSpeed - v) / (0.1 MaxSpeed),
   so it levels off inside the last tenth, where k's push meets drag.
   From the code only, not measured: neither bike is on the island in
   the 360 build, so no Xenia run can check it.
4. **Still open:**
   - (Closed: the spring push is the 360's own, along the contact's
     normal by its spring's length change over the step, with no 1/dot
     factor (0x8219F6CC..0x8219F754), #807 folded into
     claude/vehicle-drive-ported.)
   - (Closed 2026-12-11: +0x174 is the car's level speed, written once
     a step at 0x8219ED6C in 0x8219EBF0, in code Ghidra had left
     undisassembled: the body's velocity at its origin, then
     sqrt(x² + z²) x 3.6 (0x820C7744), km/h with no sign. So the fade
     works in reverse as in forward, and on a sideways slide too; +0x16C
     is its share of `MaxSpeed`, at most 1. Ported: `level_speed`.)
   - (Closed: a driverless vehicle's inputs are cleared as on the 360,
     #742.)
   - `ROLL_REST`, the speed under which a vehicle counts as settling,
     is invented.
   - The fallback constants for a tracked vehicle without `_TankPhysics`
     (`SUSPENSION`, `SPRING`, `TRACK_PULL`, `CLIMB_TRACKED` and the
     rest) are invented, but no template uses them.
5. **Evidence:** `drivetest`, `handlingtest` and `tanktest` (examples in
   `m2-engine`). Xenia, for the two bikes' top speeds.
6. **Correction:** Compare the spring push numerically with the 360
   step. Find the writer of +0x174. Measure the Sidecar Motorcycle and
   Tank Bike in Xenia before changing them.
7. **Verification:** The three examples before and after, and the unit
   tests in `physics.rs` (`a_cars_springs_have_no_cap_on_their_push`,
   `an_engine_drives_a_car_to_its_max_speed`).
8. **Risk:** Low for what is left. Races and chases already run on the
   ported steps.

### P2

**Explosion push** · Behavioral discrepancy · P3

> **Status 2026-12-11: closed.** `BLAST_PUSH` is gone; a blast pushes by
> its `MaxForce` × max(1 − d/r, 0.3) along the level way out with a unit
> lift, capped at 10 m/s level, for 1.0 s (`PhysAttach_UpdateAll`,
> 0x8215C110; #1285 adds loose props and new debris). A blast-wrecked
> vehicle gets no throw of its own: its death launch (0x8215D978,
> `durability::death_launch`) and the blast's push (0x8215C560 ->
> 0x8215CBC8, `blast_push_vehicle`). People are thrown by their blast's
> own `MaxForce`; only a frag (which pushes with its blast) or a blast
> whose template the data lacks uses the invented 300. The text below is
> the original finding.

1. **Original:** Recovered data: explosion templates give `Radius`,
   `Damage`, `MinDamage` and `MaxForce`, with names matched by hash
   (`crates/m2-engine/src/weapons.rs:977`). *Unknown:* how the runtime
   turns them into a push on rigid bodies, since no consumer is traced.
   The particle force kinds were traced in the 360 code, and the Rust
   particle step matches an emulator of it (PR #161, open). That covers
   particles only.
2. **Ours:** A blast that wrecks a vehicle throws it with a fixed
   velocity change of 4 m/s outward and 6 m/s up, times its mass
   (`crates/m2-alpha/src/combat.rs:4486`). People get a fixed push
   (`BLAST_PUSH`, `combat.rs:506`). Blast damage to vehicles uses its own
   falloff (`BLAST_ON_VEHICLE`, `combat.rs:538`). All three are invented.
   `MaxForce` is read but never used.
3. **Difference:** Every explosion throws things the same way, whatever
   the explosive, distance or mass. Vehicles that aren't wrecked aren't
   pushed at all.
4. **Likely cause:** Shared. The force model was never established.
5. **Evidence:** 360 code: the explosion's effect on rigid bodies. Follow
   the readers of `MaxForce`, and check whether they share the force-kind
   code traced for particles. Data: the values per explosive.
6. **Correction:** Trace the falloff and mass dependence (consumer
   traced). Apply the result to vehicles, props, ragdolls and debris
   through one function.
7. **Verification:** A deterministic test with bodies of 2,000 kg and
   40,000 kg at 2, 5 and 10 m from a grenade, an RPG and the satellite
   bomb, comparing final velocity with an emulator of the traced function
   (Verified). A footage check of the gate and car explosions already
   catalogued, as a visible check only.
8. **Risk:** Medium to high, because it affects destruction, where wrecks
   end up, and missions that need a vehicle intact. Re-run the
   destruction contracts.

### P3

**Simulation rate and step order** · Unknown pending investigation · P2

1. **Original:** *Unknown* for physics. Particles only: their step runs on
   a 60 Hz clock that was traced in the 360 code, and the Rust step
   matches an emulator of it 2,000/2,000 (Verified, PR #161, open). The
   physics step rate, its substeps, and the order of game logic, physics
   and animation within a frame are not established.
2. **Ours:** One fixed 60 Hz tick (`crates/m2-alpha/src/main.rs:129`),
   with Rapier stepped once per tick.
3. **Difference:** Nothing visible so far. The rate matters for the
   numerical comparisons in P1, P2 and M1.
4. **Likely cause:** Not established.
5. **Evidence:** 360 code: the main loop and the physics world's step
   call.
6. **Correction:** Record the original's rate and order (consumer traced),
   and change ours only if they differ.
7. **Verification:** A documented frame-order table, and emulator tests
   run at the original rate.
8. **Risk:** Low to establish, but high to change, since every system
   steps on this tick. Re-run the full autoplay set before changing it.

**Update 2026-12-01.** The physics frame is now established from the 360
code (Verified for the step count): 1 to 3 substeps of dt/n with
n = trunc(dt × 59.999996 + 0.99), actions before them and deferred impulses
flushed at each substep's end. See [physics-frame.md](physics-frame.md).
#773 pins Xenia's measured frames; the remaining frame-order gap is
reported there.

### P4

**Helicopters, boats and motorbikes** · Behavioral discrepancy · P2

1. **Original:** Recovered data: each kind's template block, with field
   names matched by hash. Helicopters use `_HelicopterPhysics`
   (`maxYawSpeed`, `PitchAccel`, `RollAccel`, ...), boats use
   `_BoatPhysics` (engine and the water drags `WaterDragFwd`, `Side` and
   `Up`), and motorbikes use the `_CarPhysicsV2` `Bike*` fields
   (`crates/m2-engine/src/tuning.rs:58` to `:64`, `:72`, `:101`, `:175`).
   Inferred: what each field means. *Unknown:* how the runtime applies
   them, since no consumer is traced. `BikeWheeliePitch` and
   `BikeWheelieSideDamp` are named but not read (`tuning.rs:196`).
2. **Ours:** Each kind reads its block, then shapes the response with
   invented easing (`crates/m2-engine/src/physics.rs:979` to `:1035`).
   For helicopters: `YAW_SHARE` (inferred, "check against footage"),
   `FLY_EASE`, `CLIMB_EASE` and `LEAN_EASE`. For boats: `FLOAT_DEPTH`,
   `BOAT_ROCK`, `BOAT_TURN`, `BOAT_TOP`, planing (`PLANE_SPEED`,
   `PLANE_RISE`, `PLANE_TRIM`, fitted by eye to the videos) and fallback
   `BOAT` tuning. For bikes: fallback `BIKE` tuning and a 45-degree
   maximum lean, `BIKE_LEAN`. Each is labeled Invented or Inferred in the
   code.
3. **Difference:** Not measured against footage. Playtests reported a
   bike lying on its side. Helicopter turn and climb rates, boat planing
   and bike lean may all differ from the original.
4. **Likely cause:** Shared with P1. These are conventional responses fed
   the original's parameters.
   **Refreshed 2026-12-09:** items 1-2 are stale. Main runs the 360's
   steps over these fields (`crates/m2-engine/src/physics.rs`): the
   rotor's spin-up and wind-down (0x821A2150), lift fading out above
   500 m and the still-yaw damping (0x821A25E0), the boat's engine, drag
   and float springs from `_BoatPhysics` with the record's defaults
   (0x823EA868, `BoatFloat`), a wrecked boat with no boat action sinking,
   and the bike's balance from its `Bike*` fields (`BikeTuning`). The
   easing constants named above are gone. Still invented: the fallbacks
   for a vehicle whose template has no block (`BOAT_TOP`, the Scooter's
   record as `BIKE`), a boat or helicopter never sleeping, and
   `PLANE_SPEED`, which now only times the boat screenshot of the
   autoplay picture run. Open: footage checks of turn, climb and planing.
5. **Evidence:** Data: the template blocks (we have these). 360 code: each
   kind's step, from the readers of its fields. Footage: the Avenger and
   Osprey reference (`falBXvRXBAU`), the boat rides in the first mission,
   and the bike playtest recordings, for visible checks.
6. **Correction:** Do this after P1 establishes the shared vehicle step,
   one kind at a time. Trace the kind's step (consumer traced), write an
   emulator, and reimplement it independently.
7. **Verification:** Deterministic tests per kind against its emulator:
   for helicopters, yaw rate at full stick, climb rate and lean angle at
   full stick; for boats, top speed, stopping distance and planing height
   at 15 m/s; for bikes, lean at full lock and recovery after a landing.
   The existing `biketest`, `boattest` and `boatsteer` examples become
   the harness.
8. **Risk:** High for the contracts that depend on them: PirCon001's
   jetski race, the boat stages of AllCon002 and VzaCon001's start, and
   the helicopter contracts (PmcCon004's climb driver). Re-run those
   contracts before each merge.

### P5

**Collision materials** · Behavioral discrepancy · P3

1. **Original:** *Unknown.* From recovered data: the `PHY2` triangles
   carry no surface word (it is 0 on all 1,040,652), and the shapes carry
   a collision class (`crates/m2-assets/src/physics.rs` module docs).
   Render materials name a surface word (`METAL`, `TERRAIN_DIRT`, ...),
   which is also recovered data (`crates/m2-engine/src/surface.rs:1`). We
   haven't found where the runtime's friction and restitution per
   surface or per class come from.
   From the 360 code: the `PHY2` body builder (`0x8216A290`) gives every
   moving or fixed model body the record's friction (+0x3C) and a
   restitution of 0 (Havok description +0xA0, default 0.4 in
   `0x82621820`; the field is named by order, inferred). Thrown grenades
   use this since the grenade-bounce PR (`combat.rs` `touch`).
   Terrain cells' `PHY2` meshes carry a flags word of 10 on all 3,983,915 of their triangles (the 400 cells): no surface either.
2. **Ours:** A model's shapes take the surface of most of its solid drawn
   area (`surface.rs:7` to `:11`, inferred). Dinghy 0xD5FBF rests 0.053 m level from the 360's rest (limit 0.05): hull/terrain contact friction and restitution not read. A terrain cell collides by its own `PHY2` mesh (the 360's ground, Xenia sub2), and each `PHY2` triangle takes the material of its nearest drawn ground triangle: **invented**. That surface only picks
   impact effects and sounds. A `PHY2` body's friction, restitution
   (none), damping and speed caps (132 m/s, 3π rad/s) are the body
   builder's (`BodyMaterial`, `crates/m2-engine/src/physics.rs`, from the
   360 code; f471f18d), mixed as Havok mixes them; a car's hull 0
   upright and 0.3 tipped, a boat's `HullFriction`. Invented still: a
   model's drawn chunks that have no `PHY2` body (`BodyMaterial::DEBRIS`,
   friction 0.8, damping 0.2) and the skeleton-built ragdoll's limbs
   (friction 0.9).
3. **Difference:** Wrecks, crates and debris slide and bounce the same on
   road, dirt, grass and metal. Not measured against footage.
4. **Likely cause:** No physical material data is read, and its location
   is unknown.
5. **Evidence:** Data: the `PHY2` collision class and the render
   materials' surface words, plus any material table in the template
   database (not yet searched). 360 code: the code that sets body or
   contact friction.
6. **Correction:** Find the material table or the code that assigns
   friction and restitution (consumer traced), and apply it by surface
   or class through one function.
7. **Verification:** A deterministic slide test: a wreck and a crate
   given 10 m/s on road, dirt and grass. Measure slide distance and bounce
   height against an emulator of the traced code (Verified), or against
   footage where available (Approximated).
8. **Risk:** Low to medium. Wrecks blocking roads, and crates pushed in
   contracts, could change. Re-run the destruction and delivery contracts.

### P6

**Projectiles** · Behavioral discrepancy · P3

1. **Original:** Recovered data, with names matched by hash: speed and
   `HumanBoost`, `GravityScale`, `Damage`, `DamageMinimum`, the range
   falloff, and for homing weapons `LockOnTime`, the lock range, the
   projectile's turn rate and its widest angle off the nose
   (`crates/m2-engine/src/weapons.rs:1` to `:30`, `:55` to `:66`,
   `:1028`, `:1121`). Inferred: what each field means (the lock range's
   400 is marked inferred). *Unknown:* the guidance law, air drag, how
   laser designation guides weapons, and the runtime's projectile
   lifetime or range, since no consumer is traced.
2. **Ours:** Rounds fly straight, or fall at 9.81 times `GravityScale`
   (`crates/m2-alpha/src/combat.rs:4240`, `:4332`). A homing rocket turns
   its velocity toward the target's origin, no faster than its turn rate,
   by interpolating its direction (`combat.rs:4292` to `:4305`). It
   ignores the max-angle field and has no drag. Rockets expire at 400 m
   (`ROCKET_RANGE`, `combat.rs:458`). The satellite bomb's falloff is
   invented (`combat.rs:510` to `:518`). The pursuit law, the missing
   drag and the range are our own design.
3. **Difference:** Not measured. Homing rockets may curve differently
   (pure pursuit of the target's origin, versus whatever the original
   steers toward), and long shots may fall or slow differently.
4. **Likely cause:** No projectile controller has been traced.
5. **Evidence:** 360 code: the projectile controller, found from the
   readers of the turn-rate, max-angle and gravity-scale hashes. Footage:
   the weapons reference (`pRsuaYT7cup`) for visible paths only.
6. **Correction:** Trace the controller (consumer traced), then implement
   its guidance, drag and expiry in one projectile step.
   **Expiry ported (2026-12-09):** the projectile list's update
   (0x82298E50 -> 0x822973D0 -> 0x82295DF0) moves each projectile in
   steps of at most 0.08 s (0x82DE8B68) and sets flag 0x40000000 once it
   is outside the world's box (0x82295BD0 -> 0x82187B78), and the list
   removes it (0x82298CD0) without a burst. The box is ±4096 m on every
   axis (0x82278FB0 -> 0x82279480, 0x820D74FC). There is no lifetime and
   no range. `combat::in_world` replaces the invented 400 m (rockets,
   rounds) and 250 m (lobbed rounds) limits. Still open: the guidance
   law and drag.
7. **Verification:** Deterministic flight tests against an emulator of the
   traced controller: a homing rocket on a target crossing at 20 m/s, a
   grenade-launcher round at 45 degrees, and a rifle round at 300 m.
   Report path error and time of flight.
8. **Risk:** Medium. Autoplay's anti-vehicle and helicopter fights depend
   on hit rates, so re-run the contracts that use launchers.

### P7

**Props as physics bodies** · Behavioral discrepancy · P2

1. **Original:** From the 360 code:
   - A prop's physics object is made with its bodies when it is created (0x821831B0, each body by 0x8216A290 from the rigid-body defaults 0x82621820). It sleeps by the world's rule: checked every 0.2 s against 0.02 m, asleep after 6 still checks (0x820AA278, 0x824CE9C8).
   - Its physics is rebuilt for the parts its state shows (0x82182CE8 -> 0x82152780).
   - What a blast throws goes to the disposer (`PgDebrisManager`, 0x822085A8). The blast pool holds 40 and takes 16 per update; entries are weighed half by youth and half by on-screen size, and the lightest is disposed of (0x82246A08, 0x822470E0, 0x82246C08, 0x82247230, 0x822480A8).
   - A vehicle's contact with a prop is a collision event: its closing speed and both masses give its size (0x82162BB8, 0x82163758), with a floor and a hundredth (0x8228B5F0) and each side's cell (0x82287CF8).
   - A fake prop's contact with a real body goes through Havok's mass changer (0x821620F0, `FakeToRealMassRatio`).
2. **Ours:**
   - Props that come loose whole are sleeping bodies from stream-in (#740) and meet vehicles' hulls (#744).
   - The disposer's blast pool is ported (#744), without the pools' other per-update rules and without the queue for objects still in view.
   - The crash rules read the real contact (`Physics::vehicle_prop_hits` -> `Destruction::crash_body`, #753).
   - A broken prop's pieces are each one body, drawn where it is (2026-12-17, #1601): the part its state's `CreateObject` (0x82230030) sends off is the piece it broke into, not a second body beside it. They stop people, limp bodies, vehicles and other pieces (2026-12-17, #1545; the 360's debris bodies take a loose prop's layers, 0x8218B728, and Mattias was stopped twice by the broken jungle gate's pieces in Xenia); light pieces of two break-ups pass through each other (0x8218B818). Each piece asks the disposer for a place in turn (2026-12-17, 0x8220A9A8, 0x822099B8): by its `PHY2` body's weight, light ones (under 4 t) to the first pool, which takes 16 an update, heavy ones to the second; one refused is gone at once. Seen in Xenia: of the jungle gate's 42 pieces, made in the order of their nodes, the first 16 light ones and all 15 heavy ones appeared, and the 11 light ones after them never did; a minute later 28 still lay there. Not ported: which three went within a second (the pool's cap and weights are, the rest of that moment's entries differ), and the parts sent off before a prop breaks apart, which ask for no place here. Where the gate's pieces come to rest differs too: they leave about as fast as in the recording, then land up to some 30 m from where the 360's do (cause not traced).
   - Knocked pieces and body props meet each other (2026-12-09), except one object's own pieces: the world filter (0x824CD1A0) refuses a pair sharing a non-zero system group, each physics object takes fresh groups as it is set up (0x8216C428) and its bodies the one their record's word 6 bits 5..8 pick (0 on all but 11 bodies), and every object's sub-system id is 0 (vtable +0x104). Loose props' layer 18 meets itself and the prop layers 12, 13, 15, 16 (`physics.rs` `same_system`).
   - The mass changer (2026-12-15): a real moving body feels a fake physics prop as `min(m_prop, 0.02 x m_real)` (`Physics::set_debris_fake`; every fake template keeps the 0.02 default), and that stands over the car's own factor of 2 (0x8219B1F8 adds its changer only where the contact has none). `Physics::lighten_fakes` gives the prop that mass for the steps it may meet one, which leaves both at the speeds the 360's scaled contact would. Invented: the prop weighs that in all its contacts of the step (the lightest real body near it counts), from 0.05 m away besides the step's motion, and not while both are slower than 0.25 m/s. Rapier's dominance, used from 2026-12-09, let moving bodies through the prop. Goods riding a load bed are not marked.
   - The crash rules take the island's placed objects' bodies too (`game.rs`: a met body of `World::as_bodies` is `StaticKey::Object`; refreshed 2026-12-09).
   - A wreck's own shapes stand in the way (2026-12-17, #1531): what breaks to a wreck takes the `PHY2` shapes on the parts its wreck shows (`CollisionShape::for_wreck`, 582 of the 2,498 placed models: a building's shell, floor and steps, a tree's stump, a fence's remains), as the 360's rebuild gives it. Until then a wreck had no collision at all. It comes at once, while the intact walls still sink; the 360's `CollapseState` shows, and so keeps solid, both until its collapse ends.
   - A body prop that breaks gives up its bodies for its wreck where it lies, and goods that came in as bodies give them up to ride a load bed.
   - Goods on a scripts' vehicle's bed that came in as bodies give them up as soon as the vehicle is there, before it steps, as goods with standing collision lose theirs (2026-12-24, #1642; the 360's have no bodies until later: Xenia p769a). Before, the vehicle's first steps met them in its hull and put them under it, to ride from there. Invented: only bodies still within 1 cm of where they were authored, on a vehicle slower than the knock speed. Not verified in play: reproduced headlessly with a box for goods and vehicle, not with the game's data, so whether this is all of #1642 is open. A body already moved keeps its bodies and is loaded where it lies.
   - People push moving bodies (2026-12-09): a person's proxy (built by 0x82176F38) takes its `_HumanPhysics` `Mass` and `CharacterStrength` (default 2500) as its character mass and strength; here each moving body a person walks into is pushed to close the walk's speed at its mass, up to the strength for the step (`Physics::move_character` -> `push_met`). Hand-decoded VMX128: the contact callback 0x82176830 only reports the meeting (0x82178AD8, an impact event over 1 of 0.5 m v^2 with the point's velocity ω×r + v) and switches a fake prop whose `FakeToHumanMassRatio` is exactly 0 to its own way; no template has 0 (248 fake ones 4, one 7), so that ratio plays no part. Inferred: the proxy's own push rule (Havok library code, not decoded); a person's proxy meeting a loose prop posts the collision event (`Physics::take_person_bumps`, 0x82178AD8 through `run_over::Touch`: 0.5 sqrt(m) c^2 over 1; on a new contact, 0x82176830, and each push over 1e-4, 0x82176520; both sides' factor vfunc +0xBC is the shared 0x822FB8F0, 1.0) on the vehicles' queue (0x821639B8): every one is heard by the sound table's cue for the two `SoundKey`s (0x8235E3A8, three a frame), and the crash step (0x8228B5F0) hurts only when the prop moves at 1 m/s or more and closes at 6 m/s or more: the prop by its row's cell for the people's `DamageKey` (not a fake prop, property 0x2009 via 0x82155620), the person by `run_over::person_damage` (`game::person_bumps`); a still prop walked into is never hurt; a person's weight (the proxy's character mass, `_HumanPhysics` `Mass`, 100 on every template) presses on a moving body she stands on (`Physics::stand_on`; inferred: what Havok's proxy solver does with that mass, its weight under gravity at her feet); each person takes their template's `CharacterStrength` (1000 on 254 templates, 500 on 42; the registered 2500 only where none is read).
   - Not ported:
     - #676's felt-mass and spin give-back still stand in `run_into` for island objects that are not bodies (those that break apart).
3. **Difference:** Not measured in game yet. Expected: what people push follows the 360's strength, but its exact give (Havok's proxy solver) may differ.
4. **Likely cause:** The proxy's solver is library code, not decoded; the strength and mass it is given are.
5. **Evidence:** 360 code as listed. Bench: `propbench town` (#739/#740), 0 awake at rest, about 0.07 ms a step while still. Checks: `--prop-bodies-check`, `--prop-limits-check`.
6. **Correction:** Compare a push against Xenia (a café chair, a crate); apply each template's `CharacterStrength`; drop #676's corrections where island objects are bodies.
7. **Verification:** `--prop-bodies-check` and `--prop-limits-check` in a town (`--spawn 2800,-1100`), `--cargo-check` at OilCon020 (goods that came in as bodies must ride), `--wreck-blast-check` (blasts push body props), and Xenia drives into café furniture against the port's speed loss.
8. **Risk:** Medium. Every prop that comes loose is now a body: watch frame time in dense towns, and goods on load beds.

### P8

**Fast-mover sweep (anti-tunnelling)** · Behavioral discrepancy · P3

1. **Original:** From the 360 code:
   - Each object rebuild (0x821831B0) ends by building a sweep object per body (0x82183FC8 -> 0x821A0A78; vtable 0x820C9460). It has a filter on layers 2..7 (0x824CD1A0) and a size at +0x6C.
   - Its update (0x821A0E90) runs on every third call (a counter 0, 1, 2).
     - When the body's speed x dt x a factor (0x820F9644) exceeds the size, and it has moved less than a bound (0x820D9F18) since the last cast, it casts from its last place to its place (0x82167400).
     - It keeps the hit plane and the collider, and the last place otherwise.
   - Its step (0x821A0C00) intersects the body's next move with that plane (0x82198DD8) and, if it would cross, limits it (vector code, not decoded).
2. **Ours:** Rapier's continuous collision (`ccd_enabled`) is on for every loose piece, gun, vehicle chassis, turret body and ragdoll body (`Physics::add_piece`, `add_gun`, `add_vehicle_turned`, `add_asset_ragdoll`, `add_ragdoll`). It applies Rapier's own sweep every step and its own speed rule; it has none of the 360's period, factor, size or plane limit.
3. **Difference:** Not measured. Expected: the port sweeps more often and on different terms; a fast body's stop at a thin wall may differ.
4. **Likely cause:** Rapier's CCD stands in; the 360's sweep was found only while tracing the trailers (#769).
5. **Evidence:** 360 code as listed. **Read (2026-12-09):** the factor 0x820F9644 is 3.75; the bound 0x820D9F18 is 100 (squared, so 10 m); the size is 0.5 (0x820D9EDC) of the smallest side of the body's box (0x82170500), and a kind-4 sweep (vtable 0x820C9488, for an object whose 0x83651AE4 record is 1) has a floor of 0.001. Bodies whose shape kind is 6 or 7 get none. The limit in 0x821A0C00 is still vector code.
   **Ported (2026-12-09):** the rule drives Rapier's continuous collision per body (`physics::Sweep`, `Physics::sweep_fast_movers`): on only while speed × step × 3.75 is over the sweep's size, decided one call in three. Rapier's own sweep still stands in for the cast and the plane limit, and the 10 m bound is not applied.
6. **Correction:** Read the constants and the limit. Then either drive Rapier's CCD per body by the 360's rule (the size, the factor, every third step), or port the sweep and its plane limit and turn Rapier's CCD off.
7. **Verification:** A thin-wall test: a body at the 360's threshold speed against a 0.1 m wall. Footage or Xenia of a flung wreck or debris against a fence (#728's wreck spot).
8. **Risk:** Medium. It changes every fast body's collisions: wrecks, debris, ragdolls and vehicles at speed.

### P9

**A vehicle's first steps after it is added** · Behavioral discrepancy · P3

1. **Original:** From the 360 code and Xenia:
   - The wheel set-up (0x8219EF90) starts each spring's last length at Cmp / L, with its contact (+0x34) at 0. The first wheel step finds no ground (0x8219F62C) and sets it to L, and the next one kicks by c × (L − cur) (0x8219F510). Xenia sub1 shows this order in the add frame for the dock's trailers; axle1's "no −0.15 step" was a poll miss.
   - The axle push (0x821A08D8, hand-decoded) opposes the point velocity v + ω × (P − CoM), with its coefficients from 0x8219FE80. An empty car's coefficients aren't read.
   - The trailers ease back along their length after the kick: the Fuel Trailer by 0.50 m and the Box Trailer by 0.25 m (Xenia sub1).
   - The spring push goes along the contact plane's normal at the spring's top (0x8219F510). The car step then takes its level part off by the footing, x and z × (1 − C+0x178) (0x8219C27C). 0x8219E020 works the footing out before the car step (0x8219ECE8). Inferred: from the last step's ground, since C+0x178's writer is not found; Xenia p769b's El Grande kick, about 3° off its up on a 9° pad, supports this.
2. **Ours:** the same first-step path and kick, with the level part stripped by the last step's footing (none on the kick). An unoccupied wheeled vehicle's axles now take the 360's no-input slowing; the port's invented parked hold (`HANDBRAKE` / `HOLD`) is removed for them. Engine-only, the Fuel Trailer comes to 0.37 m and the Box Trailer to 0.14 m.
3. **Difference:** the Fuel Trailer about 0.13 m short and the Box Trailer about 0.11 m short of the 360's ease-back.
4. **Likely cause:** not established. Candidates are the axle coefficients the 360 passes for an empty car, the push point (sway) during a kick, and the 360's 2 substeps per 1/30 s frame.
5. **Evidence:** 360 code as listed; Xenia sub1, wheels2 and axle1 logs. `springs:` log lines (per spring and per step) for the watched vehicles.
6. **Correction:** read 0x8219FE80 / 0x8219FB08 for a car with nobody at the wheel, or have Xenia log 0x821A08D8's arguments on a trailer's kick frames.
7. **Verification:** `--parked-settle-check` at the dock (`--spawn 1265,392`), against sub1's rest poses.
   **Parked (2026-12-09):** waits on a Xenia reading of 0x821A08D8's arguments on a trailer's kick frames. The 360 code read so far (0x8219FB08, 0x8219FE80: the axle's friction and brake coefficients, and the process-wide easing static 0x8387C0F8) can't settle the empty car's values alone, and Xenia work is paused.
8. **Risk:** Low. It changes how far parked vehicles ease after they are added.

### P10

**Goods can stay on a truck's bed in a hard crash** (issue 1644) · Unknown pending investigation · P3

1. **Original:** Unknown. No page here records anything that throws goods off a bed in a crash. The crash ejection traced (0x8218A138, when a seat's `TossSpeedChange` is beaten) is known here only for riders; whether it or anything else also reaches bed goods has not been read. Not known either: that a 360 truck does lose goods in a head-on crash, and over which side.
2. **Ours:** goods are free bodies (`m2-engine` `physics.rs` `add_cargo`) that only their vehicle's own collision holds (`add_bed`). No code moves them for a crash. Measured on a synthetic truck (the test car, a flat bed with thin mesh walls 0.5 m high and no cab, six 20 kg crates loaded asleep), driven into a wall with the throttle on until contact, 29 runs of `loaded_truck_crash_speed_sweep`:

   | Speed at contact | Runs | Runs where all six stay | Crates on the bed in the others |
   |---|---|---|---|
   | 3.5 to 12.5 m/s | 5 | 5 | - |
   | 15.1 to 19.5 m/s | 8 | 5 | 5, 4, 0 |
   | 20.0 to 24.8 m/s | 16 | 7 | 5, 4, 4, 3, 3, 2, 2, 2, 1 |

   The gentlest, 3.5 m/s, changes the truck's velocity by 2.5 m/s in one step. In the hard crashes how many leave doesn't rise steadily with speed: at full throttle, moving the wall 0.5 m takes it from four gone (21.5 m/s) to none (21.6 m/s), and none leave at 24.8 m/s, the fastest run. Of the 37 crates that left, 29 went through a wall of the bed (their middle under its top as they crossed) and 8 over one; all ended on the ground. So most of them are not thrown out but pass through the thin wall. Inferred cause: goods have continuous collision off (`add_cargo` says why); no run was made with it on.
3. **Difference:** reported from play: the cargo stays in the truck bed after a hard crash, where a hard crash should throw goods out. The test truck shows the same in 12 of its 24 crashes at 15 m/s and over.
4. **Likely cause:** not established. Ruled out on the test truck: goods loaded asleep not being woken (they travel over 30 m with it, in the gentle and the full-speed runs). Candidates: a rule of the 360's not yet traced; the real truck's bed walls or cab holding more than the 360's. The truck, speed, load and obstacle in the report are not known, and nothing here was run on a real truck's bed.
5. **Evidence:** `m2-engine` tests `a_gentle_bump_keeps_goods_loaded_asleep_on_their_bed` (3.5 m/s) and `a_crash_at_full_speed_takes_some_goods_off_the_bed` (21.5, 21.7 and 22.1 m/s; some leave in at least one of the three), and the ignored `loaded_truck_crash_speed_sweep`, which prints every figure above. They record the port's current behaviour, not the 360's.
6. **Correction:** first get the original: in Xenia, drive a loaded truck (PirCon002's T300) into a wall at a known speed and log its goods' positions and velocities for 2 s; in Ghidra, follow 0x8218A138 past its rider loop and look for writers of a goods body's velocity. Change nothing until one of the two says what throws them.
7. **Verification:** a new test on the same fixture with the truck, load, speed and count set from the recording. If goods stop passing through bed walls first, the full-speed test's count will need a new look.
8. **Risk:** an invented throw would undo what holds goods on their bed in ordinary driving (PirCon002, OilCon020).

### P11

**Carmona above the villa cage after a satellite bomb** · Unknown pending
investigation · P3

Seen in play 2026-12-24 (Windows build-20261224-f7e9276). Not fixed.

1. **Original:** Unknown. How the contract script sets up Carmona and the
   cage (their templates, `SetInvincible`, labels) is in the game's files.
   Recovered code: a blast never knocks a living person down and throws
   only a ragdoll already running ([damage.md](damage.md)); invincible
   reasons are kept per object (`DamageFlags_SetInvincible` 0x8228C880).
2. **Ours:** `Object.SetInvincible` reaches only the player
   (`m2-alpha` `mission.rs`): people and things take damage anyway. A
   person with no faction who is not a soldier and has no label read is
   treated as a civilian (`npc.rs` `civilian_casualty`): a blast can
   knock them down, and the same blast's launch then throws them. An air
   strike knocks loose every loose thing in reach, heavy ones too
   (`game.rs` `blast_loose`). Getting up, a person is set on the first
   surface under a point 1 m above their limp body's lowest node
   (`npc.rs` `limp_middle`), which can be the top of something over them.
3. **Difference:** Carmona was above the cage that should hold him.
4. **Likely cause:** Not known. Candidates: he is knocked down and thrown
   up; the cage is knocked loose and ends up below him; he gets up onto
   its top.
5. **Evidence available:** The `held-watch:` log lines of a play test
   (`m2-alpha` `held_watch.rs`): the person through 20 s after each
   blast, their body at the hips while limp, and each change to what stood
   or lay within 6 m (where it lies, the model drawn, its fixed collision,
   health). Not listed: the collision of a terrain cell or of a merged
   batch of buildings that is no placed object of its own.
6. **Proposed correction:** Decide from the log. If the scripts make him
   invincible, apply it to people and things as to the player.
7. **Verification:** Tests `a_bomb_by_a_story_character_is_written_down`,
   `a_thrown_story_character_is_written_down_where_their_hips_are`,
   `a_cage_is_followed_as_it_comes_loose_and_moves` and
   `a_loose_object_is_found_where_it_lies` pin the logging only. No test
   loads a world, so a placed object's lines are not covered.
8. **Risk:** None from the logging: it changes no behaviour.

## UI

### U1

**Flash renderer coverage** · Visual discrepancy · P3 (was P1)

**Census (2026-12-09, `wad flashfeatures`).** The census covers every
movie in `shell.wad` (16), `vz.wad` (64), `vz-patch.wad` (12),
`Loading.wad` (3) and `English.wad` (none):

- Blend modes: only multiply (mode 3), 115 placements. It is drawn.
- `PlaceObject3` filters: none.
- Morph shapes: 404, with 3,977 placements that set a ratio. They are
  drawn at their ratio (`player.rs` `morphed`).
- Gradient fills: drawn from the game's gradient textures
  (`flash/gradient.rs`).
- Gradient strokes (a `DefineShape4` line style with a gradient fill,
  drawn in its first colour): none in any movie, shapes and morph shapes
  alike (counted 2026-12-10 by instrumenting the line-style reader for
  `flashfeatures`; not committed).

So the features this entry listed as missing are either drawn or unused.
What remains is a footage comparison of the menus. The text below is the
entry as first written.

1. **Original:** Recovered data: the menu, pause, loading, PDA and HUD
   pop-up movies themselves, which we parse and run. We haven't yet
   counted which SWF features they use. How a feature should look comes
   from the public SWF specification and the published Scaleform tag
   list. That is a documented format, not a traced consumer, so treat the
   Scaleform player's exact rendering of a feature as Inferred until it
   is checked against footage.
2. **Ours:** Gradients are drawn in their first color. Morph shapes are
   not drawn. `PlaceObject3` filters (glow, drop shadow, blur) are
   ignored. Of the blend modes, only multiply is drawn
   (`crates/m2-assets/src/flash/mod.rs:26`, `:265`). That module comment
   predates text and ActionScript support and should be refreshed.
3. **Difference:** Wherever the movies use those features, colors,
   highlights and selection glows differ. The size of the effect is
   unknown until the census is done.
4. **Likely cause:** Shared, because one renderer serves every movie.
5. **Evidence:** Data: a census of the movies (the count of gradient
   fills, filters, blend modes and morph shapes per movie). Footage: menu
   and pause frames, for visible checks.
6. **Correction:** Run the census first. Then implement features in order
   of how many on-screen elements each affects. Gradients are expected to
   come first.
7. **Verification:** Census numbers per movie (features drawn vs. used),
   before and after. Fixed-resolution screenshots of the main menu, pause
   menu and PDA compared with footage frames, measuring color difference
   per region (a visible check).
8. **Risk:** Low to medium. A renderer-level change affects every movie,
   so check every movie's screenshot, not only the one being fixed.

### U2

**Prompts and loading lines in our own text** · Visual discrepancy · P3 (was P1)

**Recheck (2026-12-09, from the code).** Once the game's HUD runs, the
use prompt goes to its `Context Action Text` widget
(`action_prompt.rs`), and the tutorial box, objectives, fanfare and
markers are the HUD's own. egui text then remains only for these:

- The keyboard's key line under the hijack arrow (`ui.rs` `hijack_keys`).
  It was added after playtest 12 and is invented. The game's own HUD
  script (`MrxGuiHudActionHijack.ShowButton`) shows, without a pad, the
  PC set of pictures (`_ControllerSpriteTextureMapping`:
  `icon_hijack_button_A` and the others) and writes no key names (from
  samples). Whether those pictures name keys is not checked; it needs
  footage.
- Stand-ins drawn before the HUD's scripts start (loading, the free
  camera), and the developer overlays.

The text below is the entry as first written.

1. **Original:** Recovered data: the game's prompt strings (for example
   `Hijack %s`), its button-glyph page, and the loading screen's hints and
   their stored order. Footage shows the game drawing its prompts in its
   own font, as visual evidence. *Unknown:* which HUD widget and engine
   event the runtime uses to show the general action prompts.
2. **Ours:** The "what the player can do next" prompts and the loading
   lines are drawn in egui's bundled fonts
   (`crates/m2-alpha/src/ui.rs:5` to `:8`). The hijack's own button
   prompts already use the game's HUD.
3. **Difference:** A different font, size and position every time a
   prompt shows.
4. **Likely cause:** The game's prompt widget and its event are not wired
   up for most actions.
5. **Evidence:** Data: the HUD layout's prompt widgets and the text
   table's prompt strings. Footage: a prompt's position and size, for
   visible checks. 360 code: the engine side of the prompt event, if the
   layouts don't settle it.
6. **Correction:** Route prompts through the game's own widget, using the
   text table's strings, and keep egui only for developer overlays.
7. **Verification:** A list of the prompts drawn by egui vs. by the game's
   widget, before and after. A screenshot of each prompt compared with
   footage.
8. **Risk:** Low. Autoplay reads prompt state, not pixels (to be
   confirmed in `autoplay.rs` before the change).
9. **Control pictures (settled with Brendan, 2026-12-10):** prompts show
   the game's own pictures by default, as the PC game did (its button
   page's glyphs for `[pfire]`, `[jump]`...). The keyboard text we drew
   under the hijack's arrow is gone unless asked for.
   **Deliberate addition (invented):** a Key Names row (On/Off, off by
   default) on the pause menu's Game options page, under Subtitles. With
   it on, control words with a bound key show the key in brackets and the
   hijack's arrow gets its keys again. The row is the page's own
   Subtitles row copied, laid out and worked as the movie works its rows
   (`crates/m2-alpha/src/prompt_row.rs`).

### U3

**Aspect ratios and resolutions** · Visual discrepancy · P2

1. **Original:** Recovered from the game's scripts (data, read through
   how `MrxGuiBase` calls the widget natives): the native widget layout
   rule. Child boxes sit on a 640×480 virtual screen, and top-level
   widgets keep their anchor's screen fraction, with sizes scaled by
   H/480 (`crates/m2-game/src/gui.rs`, `Correction`). Inferred: that
   full-screen Flash movies use Scaleform's default "show all" mode. The
   game's video options offer a 16:9 or 4:3 Aspect Ratio. *Unknown:* how
   the runtime fits movies at ratios other than 16:9 and 4:3 (16:10,
   21:9).
2. **Ours:** Full-screen Flash movies are fitted in "show all" mode,
   centered and keeping their stage's shape. The pause menu's movie is
   the exception: it is stretched over its widget's box
   (`crates/m2-alpha/src/gamehud.rs:4739` to `:4743`). Native widgets use
   the anchor correction. The 4:3 option applies (9b836cb). The footage
   matches were each made at one resolution (HUD round 2: health ±1 px,
   weapon box ±3 px).
3. **Difference:** Not measured beyond those single-resolution matches.
   At other ratios, Flash and native elements could drift apart (the two
   paths scale differently), and the pause menu could stretch.
4. **Likely cause:** Two scaling paths that nobody has compared with each
   other across ratios.
5. **Evidence:** Footage at 16:9, plus any 4:3 footage, for visible
   checks. 360 code: the movie-widget fit, if footage can't settle it.
6. **Correction:** None yet. First measure with the screenshot harness
   (F0). Fix only if an element breaks its own rule at some ratio, and
   fix it in the shared scaling path, not per screen.
7. **Verification:** The same screens (main menu, pause menu, HUD on
   foot and in a vehicle, PDA) at 1280×720, 1920×1080, 2560×1440,
   1920×1200 and 1024×768. Report each element's position in virtual
   units. Every element must keep its anchor's fraction, and the result
   becomes an automated screenshot test.
8. **Risk:** Low. Guard it with all five resolutions on every change, so
   one ratio isn't fixed by breaking another.

**Update 2026-12-10.** The movie fit is now known from the 360 code.
`GuiMovie_Update` (0x823831F0) sets every movie the game loads to scale
mode 2 through the view's +0x58 slot. Scaleform's `Stage.scaleMode`
setter (0x827654B8) uses the same slot, and its getter (0x827651B8)
names mode 2 "exactFit". No movie of the game sets `Stage.scaleMode`
(a search of the decoded movies). So every movie is stretched over its
widget's box at any screen shape, and "show all" was wrong. The PC
pause-menu footage already showed that stretch. The port now does this
for every movie (`gamehud::exact_fit`, tested at the five resolutions
above). Stages by size: 40 movies 1280 x 720 (no change at 16:9), 10
menus 850 x 720 (at 16:9 these were pillarboxed 850 px wide with 215 px
bars and now fill the screen), one 640 x 480 and four 550 x 400. Native
widgets keep their anchor correction, so at ratios other than 16:9 the
Flash movies stretch while the native boxes keep their shape, as the
360 code has it. The loading screen follows the same rule. The
loading states' entry (0x82370208) builds it with the Flash widgets'
own constructor (0x82382D50) and loads `loadingscreen_standalone`
into it, so `GuiMovie_Update` stretches it too. Its black bars are
gone (`loading::stage_matrix`).

### U4

**Update 2026-12-09.** `AnimateText` reveals and the clock wipes run as the
360 does (`gui_anim.rs`, `gui_runtime/clock.rs`), and the radar blips'
size, alpha and sonar animations are ported (`radar_anim.rs`). A census
of the 50 interface scripts (`examples/natives.rs gui hud pda`) leaves
`Gui.FindGuiLocation` (now ported, `gui_location.rs`), `Gui.OnShellLoaded`
(Xbox sign-in) and eight online-lobby natives unwritten. The rest of this
entry is kept for its history.

**Native HUD text animation and clock wipes** · Visual discrepancy · P2

1. **Original:** Recovered from the game's scripts (data): the HUD
   scripts call `AnimateText`, `AnimateSprite` and the clock-wipe and pie
   natives on widgets. *Unknown:* what the runtime draws for each call
   (text reveal order and timing, wipe direction), since no consumer is
   traced.
2. **Ours:** `AnimateSprite` runs frame ranges over time
   (`crates/m2-game/src/gui_runtime.rs:2062`). `AnimateText` is recorded
   as a call only, and the text is drawn whole
   (`gui_runtime.rs:2054` to `:2060`). Clock wipes draw as their full
   image, as the same comment says. `SetImagePieSliceRender` stores its
   arguments (`gui_runtime.rs:1993`). Whether the drawing applies them in
   every case was not checked in this audit. Other unimplemented natives
   are listed at run time in `Screen::unknown`. The `gamehud.rs:16`
   module comment still lists the PDA as not drawn, which is stale.
3. **Difference:** Text that the original reveals or animates appears at
   once, and timers or cooldowns drawn as clock wipes show full. Which
   HUD elements this affects in play hasn't been counted.
4. **Likely cause:** Local to the widget runtime. These natives were
   stubbed.
5. **Evidence:** Data: the HUD scripts' calls and their arguments.
   Footage: a text reveal and a wipe (timing and direction). 360 code:
   the natives' implementations, if footage can't settle them.
6. **Correction:** Run a full mission and collect `Screen::unknown`, plus
   the stubbed natives that get called. Mark each one used or unused by
   the HUD scripts. Implement the used ones in the widget runtime, in
   order of how often they're called.
7. **Verification:** The count of stubbed natives called per mission,
   before and after. Frame-stepped screenshots of one text animation and
   one wipe compared with footage.
8. **Risk:** Low. Changes stay inside `gui_runtime`. Re-run the HUD
   scripts' error count (0 today on the first mission) as the guard.

### U5
**Update 2026-12-12 (from the code).** In play, with the PDA up, the
keyboard's keys go to its movies (`gamehud.rs`, the PDA, fanfare, pause
and store get `state.keys`), the pad's buttons and sticks as the 360's
key table (`pad.rs` `PDA_BUTTON_KEYS`, `PDA_STICK_KEYS`), held arrows and
left stick letters repeating as the 360's GUI layer repeats them
(`KeyRepeat`, 0x82384A60), and the mouse to `topbar` (`mouse`). What is
left is the play check this entry asks for. The rest of the entry is kept
for its history.

**PDA input** · Functional bug · P2

1. **Original:** Recovered from the game's scripts (data): the PDA's
   input handler, `MrxGuiPda._HandleInput` (script `97f9c4ee`). In map
   mode it passes `LeftAnalogX`/`Y` to the map movie. The movie handles
   the PDA's buttons. Footage shows the PDA navigated by pad.
   360 code: the GUI layer's button handler (`Function_82384E48`) turns
   pad buttons into the movies' key codes (LT `Q` and RT `[` step the
   pages, Y Home shows the contract, A Enter, B Shift, X Backspace, the
   sticks' pushes letters). **Pad part done (claude/pda-input):** the
   alpha sends that table (`pad::PDA_BUTTON_KEYS`); before, only A and
   the d-pad reached the PDA (5 of 20 inputs).
2. **Ours:** The map follows the pad's stick (`ControllerInput`,
   `crates/m2-alpha/src/gamehud.rs:1632`; 66bc531). An offscreen harness
   types keys and clicks into the PDA's movie for screenshots
   (`--pda-key`, `--pda-click`, `crates/m2-alpha/src/main.rs:288`). The
   2026-10-21 audit found that, in live play, button presses and mouse
   clicks never reach the PDA. That hasn't been re-measured on
   `de7ea9d`.
3. **Difference:** In play, the player can open the PDA and pan the map
   but can't use its buttons (as of the last audit).
4. **Likely cause:** Live key and mouse events aren't forwarded to the
   PDA's movie the way the harness forwards them. Not confirmed.
5. **Evidence:** Data: the PDA scripts and movie (`topbar`). A play check
   on the PC.
6. **Correction:** Re-check first. If it's still broken, forward live
   keys, pad buttons and mouse events to the PDA's movie by the same path
   the harness uses. This item is already in the project's to-do queue
   (PDA button and mouse input), so take it from there instead of
   duplicating it.
7. **Verification:** A scripted run that opens the PDA, selects a
   contract by key, by pad and by click, and asserts the movie's selected
   contract after each input. Run it before and after.
8. **Risk:** Low to medium. Input routing is shared with the pause menu
   and the support menu, so re-run their scripted navigation runs too.

### U6

**Flash text details** · Visual discrepancy · P3

**Census (2026-12-10, `examples/flashtextcensus.rs` over all five
archives).** Of 164,691 strings, 27 hold tags and none is HTML: they are
speech cues (`<sigh>`) and `<faction>` stand-ins, and no string has a
`<font color>`. Of 1,165 text fields, 110 are HTML. Their first text is
`<p>` in all 110; 23 have one `<font color face size>` and 87 none, so
no field colours more than one run. 7 use `<b>` and 6 use `<i>`. Three
fonts carry kerning tables (Franklin Gothic Medium 15,000 pairs, Gunplay
11,577, Times New Roman 2,616), now read into `Font::kerning`. In
Flash, a field's text is kerned only when its `TextFormat.kerning` is
set. The 23 fields that name it (searched in the decoded movies) all
say `kerning="0"`, and no script sets it, so the port draws unkerned
as the original does. The same `<font>` tags carry `letterSpacing`:
2 px in 11 fields and 0 in 12. Flash adds that many of the field's
pixels after every character, which the layout now does
(`text::letter_spacing`; a script's plain `text` keeps the field's
spacing). It
had looked as if bold and italic runs inside fields were left. A
second count says otherwise. The `<b>`/`<i>` fields are 6 distinct
fields, some of them in more than one movie. In every one, the tag wraps
the field's whole text (all of its characters). The field's own font is
already the matching face: for example Gunplay italic under `<i>`,
Franklin Gothic bold italic under `<b><i>`, and an imported
`_bold_Font`. `Player::font_for` already draws a field in its font's
own bold and italic face, so the text needs no per-run style.

1. **Original:** Recovered data: the text fields (`DefineEditText`) and
   the Scaleform texture fonts (`DefineFont3` plus `FontTextureInfo`),
   including any kerning tables and HTML in the fields. How fields should
   lay out comes from the public SWF specification, which is a documented
   format, not a traced consumer. *Unknown:* which fields use kerning,
   multiple colors or other HTML tags.
2. **Ours:** Layout handles alignment, margins, leading and word wrap,
   and leaves no leading under the last line (inferred from footage).
   HTML tags are stripped. The field takes the color of its first
   `<font color>` only, so one color per field. Kerning tables aren't
   applied (`crates/m2-assets/src/flash/text.rs:17`, `:446` to `:448`,
   `:562` to `:569`).
3. **Difference:** Fields with mixed colors, bold or sized runs, or kerned
   pairs render differently. How often this happens is unknown until the
   census.
4. **Likely cause:** Local to the text layout, which implements a subset
   of the SWF text model.
5. **Evidence:** Data: a census of text fields (HTML tags used, mixed
   colors, and kerning tables in the font movies). Footage: menu and HUD
   text, for visible checks.
6. **Correction:** Run the census, then implement only the features the
   movies use (likely per-run color first, then kerning), in the shared
   layout.
7. **Verification:** Census numbers before and after. A screenshot of
   each affected field compared with footage, and unit tests of the
   layout on hand-built fields.
8. **Risk:** Low to medium. Text metrics feed wrapping and line counts,
   so check every movie's screenshot at the five resolutions for changed
   line breaks.

## AI

### I1

**Layer anchors** · Behavioral discrepancy · P2

Layer `Anchor` component (table 0x83653630, read by 0x823ED9D8 and applied by 0x822D7310 from AI setup 0x822BB608/0x822D7778). **Ported (2026-12-09):** `AnchorDist` anchors a placed person about their place (`population::anchor_dists`, `WorldIndex::anchors`, the entity's own record else its template's; 1,099 layer records in 196 layers, 553 template records; most 0, which holds the spot). The scripts' `Ai.Anchor` and a type-3 spawner's anchor come first. **`AnchorResetDist` ported (2026-12-09):** the anchor update (0x822D7498) moves an anchor with no anchor object to where its AI stands once the AI is that far from it (squared, three axes). Layer and template anchors carry it (`population::anchor_resets`, `Anchor::reset`); 0 means the anchor follows the AI. The same update sets the off bit 0x40 when `bCanScriptDisable` (0x20) and a script request (0x80) are both set, and re-anchors while 0x822B1780 holds (not traced). **Still open:** the six flags (bCanScriptDisable, bPercieveThreat, bThreatIsAware, bEnemyShouts, bExplosion, bThreatWithinRange) and `ThreatRange` are stored by 0x822D7310 at the anchor's +0x18..+0x20, but every reader of the flag byte found (+0x7C4: 0x822B1BD0, 0x822D0188, 0x822D7D50, 0x822D9C10, 0x82313CF0) tests only bit 0x40 (anchor off); their readers are not traced, so an anchored person is never released by a threat here. Every record in the install has the flags clear and `ThreatRange` 0, so no authored anchor asks for it.

### I2

Placed people's own `Ai` records aren't read (2026-12-16). 1,064 placed
entities in `vz.wad` carry one; we give each its template's. They differ
mostly in combat and pursue speed (about 1,000 each), accuracy (942),
aggression (607) and offensiveness (335): many placed VZ, Allied and Chinese
soldiers have combat and pursue speeds of 1.0 where their template has 0.3
and 0.6. Two fields set to -1 on most of them (`4cdeb6a5`, `cf532e56`) are
not decoded. Their own `AiBehavior`, `Perception` and `Stimulus` are read
(`Own` in `crates/m2-engine/src/ai.rs`).

## Rendering

### R1

**Blank road signs** · Unknown pending investigation · P3

Reported from the 2026-12-17 playtest (issue 1647): the sign boards show
no text or picture. The issue gives no time, place or screenshot. Looked
at on 2026-12-24 without a game install, so which models the signs are,
and what their materials hold, is not known. No game code was changed.

1. **Original:** *Unknown.* The player expects the boards to show their
   text and pictures. Neither the sign models nor how the 360 draws them
   has been looked at.
2. **Ours:** No sign-specific code was found. Three code paths could
   leave a board's face out; none is shown to be the cause:
   - A base texture that is not loaded draws plain grey (0.6)
     (`crates/m2-engine/src/model.rs:723`).
   - Surfaces on one plane: opaque and cut-out draws are ordered by
     material id (`crates/m2-render/src/key.rs:73`), not by the order of
     the model's ranges, and freed ids are reused, last freed first
     (`crates/m2-engine/src/model.rs:853`, `:948`). Tried with a
     throwaway renderer test (RTX A2000, Vulkan): a cut-out face on the
     same plane as an opaque board shows when its id is the higher of the
     two and is painted over when it is the lower.
   - A base texture whose alpha is mostly clear or solid is taken as a
     cut-out (`crates/m2-engine/src/assets.rs:488`, `:504`), and its
     pixels at or under 77/255 are not drawn
     (`crates/m2-engine/src/model.rs:706`). The threshold is from the 360
     code; this way of picking cut-outs is the port's own.
3. **Difference:** Boards with nothing on them.
4. **Likely cause:** Not known.
5. **Evidence available:** The data: the sign models' materials, textures
   and geometry. The 360's draw sort (`Prim_AssignKeys` 0x8256B168) is
   named; its key is not described here.
6. **Correction:** None until the cause is shown. With an install:
   - `cargo run --release -p m2-engine --example survey -- "<install>" entities:sign`
     for the sign entities and their places.
   - The same with `spot:<x>,<z>` beside a blank one, then
     `materials:<model>`, for flags, technique and textures; and check
     whether two of the model's ranges lie on one plane.
   - In play beside it: `M2_TINT_UNTEXTURED=1` turns a face with no
     texture magenta, and `M2_MATERIAL_DUMP=<material hex>` prints what
     it draws with.
7. **Verification:** A test of the cause once known, then a look at road
   signs near a town.
8. **Risk:** A change to draw order or to the cut-out pick reaches every
   model; check foliage, fences, roads and vehicle glass.

### R2

**Plain white-grey streets and ground** · Unknown pending investigation · P1

Seen in play on 2026-12-24 (native Linux build 7e3e0886): a city street and
its pavements by the UP HQ, the ground under its gate and nearby hills drew
white-grey with no texture, from a straight edge, while buildings, trees and
grass looked normal. Two code paths that draw ground wrongly were found; one
is corrected here. Neither is **shown** to be what was seen.

1. **Original:** *Inferred.* A resource is let go only when no request holds
   it (`ResMgr_Release` 0x82846D48), so ground still to be shown keeps its
   textures.
2. **Ours:** The loader sends each texture once and only the world's own
   frees were passed back to it (`crates/m2-engine/src/stream.rs`, `Loader`,
   `give_back`, `free_unseen_models`). Props free through the same
   `MaterialCache` without telling it (`crates/m2-alpha/src/props.rs`,
   `free_far_models`). Models asked for a missing texture again; terrain
   and scatter did not, so a road or pavement piece was put up plain grey
   (0.6, `crates/m2-engine/src/model.rs`, `material_biased`). Both now
   do (`read_again_if_freed`).
   A second path is still open here: `terrain_materials` keeps a ground
   material's id after it is released, the next material takes the id, and
   the same ground loaded again draws with that material (issue 1645). Its
   correction is on draft PR 1686, unmerged.
3. **Difference:** First path: grey roads and pavements until their cells
   drop. Ground without its colour map draws olive (0.32, 0.42, 0.22), not
   white, so this path does not explain white hills unless what was seen
   there was road or pavement pieces. Second path: ground, hills included,
   draws with another material after its cell is dropped and loaded again,
   white if that material is white or untextured. It does not reach road or
   pavement pieces.
4. **Likely cause:** Not known for what was seen. The session log has props
   freeing 1646 textures when the player was moved away for a briefing; it
   does not say which.
5. **Evidence available:** The session log; synthetic tests of the path.
6. **Correction:** Done for the first path; the second is PR 1686's. If it
   is seen again, look in the log for `draws without textures` (a texture
   missing when the cell was put up) and `(ground) draws with material`
   (the second path; it misses an id taken by a material holding the same
   textures). With neither, run with `M2_LOG_TERRAIN=<cell>`;
   `M2_TINT_UNTEXTURED=1` turns untextured road pieces magenta, not ground.
7. **Verification:**
   `a_cell_waits_for_a_texture_freed_since_the_loader_sent_it` and two
   related tests. In play: the street by the UP HQ before and after a
   briefing, and after driving away and back.
8. **Risk:** A cell or scatter that lost a texture is read a second time, so
   its ground and collision arrive one read later.

## Still invented (2026-12-01, refreshed 2026-12-08)

One line per stand-in that is on `main` or in an open PR, with the PR that
holds it. Remove a line when a PR replaces it with the 360's behavior.

**Replaced since, found stale on 2026-12-10** (removed from this list):
her healing (7.5 s, 3% of the missing health a tick); the vehicle
disguise gauge (`m2_engine::vehicle_disguise`); the `STILL` standing
test (0.1 m/s); her rounds fly rather than hitscan; the damage drop over
range.

**Replaced on 2026-12-15**: the loading screen raised by any scripted
move over 300 m, its 1 s and 20 s limits, and the scripts'
`WaitForStreaming` ending 1 s after it was asked for. A scripted move is
only a move (`Object.SetPosition` 0x8232F2D8 -> 0x8232F1D8). The screen is
the scripts' `Net.SetLoadingScreen`, up until `MrxState._GlobalExit` takes
it down, and the streaming wait between them ends after more than 10
updates with nothing loading, or past 30 s (0x8220F0D0, 0x82B7CBA4).
`WaitForTether` (0x9B7AD367) also ended after 1 s; it ends past 30 s
(0x8220FA90), or on a network flag the port doesn't have. `WaitForGame` is
no game state: the scripts complete it themselves.
Inferred: "nothing loading" is the port's props near her and world
pieces, where the 360 counts its streamer's reads. Not verified: the 360's
`Net.SetLoadingScreen` (0x8232DB28) does nothing unless two network flags
(0x82DE698C, 0x82DE6990) are set, and who sets them in single player is
not traced; the footage shows the screen on the move to the PMC HQ.

**Replaced on 2026-12-14**: the HVT carry pose over her right shoulder.
As the 360 does (`Carry_Start` 0x8225C248 -> `HumanPair_Attach`
0x8225BCC8, key 0xCBC1EB51, no offset), the one carried is placed at her
root, facing as she does, and plays the `Carried` stance's clips:
`Pickup`, then `Idle`, `Walk` or `Jog` by her carry gait. Inferred: her
root is where she stands.

**Replaced on 2026-12-14**: #776's batch re-sleep count (4 steps). Goods
just loaded and the asleep vehicle under them now stay asleep as the
360's inactive island does (activation 0, 0x82165A18; Xenia settle8),
until something awake outside them touches them or the game wakes them,
with no count. One woken that way wakes those it touches.

**Replaced on 2026-12-14**: the helicopter's height for the bail-out
prompt (a 50 m ray). The prompt (0x8242FA70) reads the lesser of two
heights the helicopter keeps: its height over the ground or water under
it, whichever is higher (+0x158, 0x82194CC0), and a 20 m ray down
(+0x160, 0x8218C7A0; nothing met is no limit). Inferred: the ground is
the first fixed thing under it (the 360 asks the terrain).

**Replaced on 2026-12-14**: the soldiers' search cap (#754's 8 nodes a
tick shared by all searches). The 360's manager (0x822E7CE0) gives each
search, in turn, the milliseconds of its 1.5 ms left times 8, shared by
the searches still to go, rounded down, and 2 more steps; it stops once
1.5 ms is spent. Inferred: the order (the 360 sorts by a value not
traced).

**Replaced on 2026-12-14**: a rider's way out of a vehicle (0x8229AC90)
sweeps her capsule, 0.4 m round and 0.6 to 1.8 m up (0x82B7C0E8 to
0x82B7C0F0), from her seat through 0x82166A38. It passes through her own
vehicle and meets everything else. Before, one ray at 1.2 m was used.
The death exit's test at the seat now asks the vehicle's own collision
shapes, not its hull box (#673).

**Found replaced on 2026-12-14** (removed from this list): the mine
crash gate. A `Flattened` mine goes down under any vehicle heavy or fast
enough for 1,000 J (below).

**Replaced on 2026-12-17 (what a vehicle breaks, #1542)**: any touch broke
whatever the vehicle was heavy enough for, at any speed, and touching a
prop in parts where no part was met broke its nearest one, each step,
until none stood. On the 360 a contact breaks the body it is with, and
only if half the vehicle's mass times its closing speed squared reaches
the body's resistivity (0x821622E0: 20,000 J for a fence or gate, 30,000
for a lamppost, 1,000 for a plant, set by 0x82183CC0) and it is heavier
than `MinMassForCrashing`. Still inferred: the closing speed at what only
the vehicle's box meets is its whole speed. A gate's leaf now takes its
own collision with it as it breaks (its shapes were counted as the whole
gate's).

**Replaced on 2026-12-14 (camera, round 3)**: the turret camera's limits
are held about the turret node's rest pose, now from the code (the node
table 0x824296C0 reads is the shared skeleton definition's,
`*(skeleton + 4) + 0x14`; the instance pose goes to its second block,
0x82426EE0), not inferred. The camera clearance's rider rule is traced:
a vehicle with no car drive (+0x158, built only by the car class,
0x821897F8) or fewer than three wheels in it (+0x208, counted from the
`_CarWheel` nodes, 0x8219B5A0) follows the rider whose +0x30 flag
(0x8217DC30, set by 0x82185408 from a rider link to a player's character,
0x824675F0) is set: her. So a car's body is followed, and in a tank, boat
or helicopter she is; the alpha had it the other way round.

**Replaced on 2026-12-14 (camera, scope)**: the scope raised as she
aims. It now comes up and goes down on the binoculars' key with a scoped
gun in hand, as the 360's right stick press does (pad action 22; the
on-foot input 0x824333E0 calls 0x8243AC38 with the primary gun's scope
record; the layer's own input 0x82442D00 ends it on the same press), and
a reload starting lowers it (`Weapon_StartReload` 0x822857B0 posts
0xE8B72721, which `Binoculars_Update` 0x824432E0 takes as the end)
(`game::scope_next`). Still inferred: when she may raise it (the 360's
gate reads flags not mapped to the port's; the binoculars' rule is used).

**Replaced on 2026-12-14 (camera)**: the auto-look's and aim assist's
never-set flag. The camera's one-frame flag +0x98C is fire held: the
on-foot input (0x824333E0) sends message 0x7DC67A95 every frame pad
action 20 is held, and 0x8285A0E8 fills action 20 from XInput's right
trigger past half its travel. It now lets the auto-look's yaw pull go
and gives the aim assist its flagged stick strength (0.8)
(`m2_engine::aim_assist`, `Player::auto_look`). The camera's +0x984,
once taken for a target, is the left stick's across and goes unused
(0x824C50BC overwrites it).

**Replaced on 2026-12-17 (loose pieces, #1544)**: a loose prop or a
piece broken off collided as the box round each of its `PHY2` shapes,
balanced about the middle of them, so a curved leaf came to rest standing
in the air. It now has the shapes themselves (hull, box, ball, capsule)
and its bodies' own centre of mass (record +0x28, 0x8216A290). Still a
stand-in: a box for a mesh on a moving body and for a hull under 4 cm
thick, and the inertia, which is worked out from the shapes and not read
from the record.

**Replaced on 2026-12-14**: the run-over test's invented person padding
(0.35 m by 0.9 m); a person is now in a vehicle's way when the box of
their own proxy capsule (their template's `_HumanPhysics` radius and
height) meets its hull. Inferred: the 360 tests the proxy against the
hull's shapes; both are taken as boxes here.

**Replaced on 2026-12-13**: the scripted flights' fixed rotor rate,
with blur and blades both drawn (they now turn and show as the world's
helicopters do, 0x8239FC68).

**Found replaced on 2026-12-13** (removed from this list): spawned
people's ground snap (#735, they drop from where they are placed); the
collapse knockdown's box test (its lines now meet the building's
collision shape, 0x8216E330).

**Found replaced on 2026-12-12** (removed from this list): the sea
waves (`m2_engine::sea`, 20 waves); the laser lock (1.0 s, 0x823911F0);
soldiers' close bursts and pause jitter (the fire cycle, 0x822F0098); the
bash gap; the pad's invented aim pull (`aim.rs`, removed: the 360's
sticky yaw, `m2_engine::aim_assist`, already ran for every player);
grenade bounce (#1143); the pursuers' vanish distance (#1308); the
driverless helicopters' still rotor (the `Rotor` track's 30 x speed,
`m2_engine::vehicle::rotor_angle`); two superseded duplicate lines
(collapse, civilian casualty).

**Replaced today by the 360's behavior** (removed from this list):
the parked brake-and-hold rule for empty vehicles (#742, inputs cleared);
the Y seat switch and armed-seat cycle in vehicles (#716); the engine
load's 3/s ease (#630); the fixed 0.6 rumble on both motors (#729); the
binocular zoom, lens and look (#724); the ragdoll motor gains of #737 (#738);
healing (#1064), the vehicle disguise (#1063), the eight sea waves (#1062)
and the `STILL` standing test, all on `main`.

**Replaced on 2026-12-15** (round 12, removed from this list):
The 48 soldiers at most (`MAX_SOLDIERS`) and the 450 m / 500 m at which
people came and went. The 360 keeps no head count: `Template_Spawn`
(0x82409B38) makes nothing only where a template asks it and the place is
asleep (`HibGrid_InsertObject`'s answer, 0x83134220). People wake within
1.2 x their own `HibernationControl` `Distance` and sleep 7 m past it
(0x8285B030); from samples it is 120 m for 295 of the 297 human templates
(144 m) and 200 m for the two paratroopers, or what the scripts set. They
keep their place and health asleep (0x82259B78, 0x82405920), and wake as
whom they were made. Spawners start and stop by their owner's own
`Distance` (`Spawners_FrameStep` 0x82243BB0). Inferred: one subdued wakes
subdued; a seated one starts afresh.
`SUBDUE_SECONDS` 1 s: the subdue lasts her `SubdueAttacker` clip (2.34 s);
with no clip to play it is over at once (inferred).
Her floor of 1 health when a vehicle sinks under her with the scripts'
clamp off: no floor, as any hit (0x822889F8). The scripts keep it on.
The civilian casualty's attacker, nil for anyone but her: the game's own
script does the same nothing for a soldier's guid as for nil, and charges
only a player's character.

**Helicopter delivery on the ground (#1363, 2026-12-13)**:
- A pilot whose sweep box starts in the ground climbs at full lift (`heli_pilot.rs` `fly_round_to`), and its sweep casts the terrain cells it starts in again from just clear of them (`physics.rs` `pilot_sweep`, at most `PILOT_SWEEP_RISE` 40 m up). What the 360's cast does with a start inside the ground (0x822D3CB0 → 0x82166660 → 0x82166E90, no start collector) is VMX code Ghidra cannot follow.
- For AI-flown helicopters only (the player's keep ordinary contact), a winch cable's links meet the ground one way (pushed up, never down: contacts whose normal's upward share is 0.0 or less are dropped), and the ground never pushes the helicopter's body down (dropped at -0.1 or less) (`physics.rs` `HavokFriction`). The 360 puts links on layer 27 (0x821962B8), whose filter row (0x22376BDB, 0x82164A58) meets layer 13; which layer the terrain cells take, and the helicopter's own collision shape, are not traced.
- (The load stick scale, `carry_scale`, in the same PR is from the 360 code: 0x822BCDC8 +0xC4.)
- **Not ported, a careful drop's steadiness (2026-12-15):** the 360 brings its winch over the point, not the load, and lets go only while the load hangs steady: under 4 m/s against the helicopter and within 2 m of the winch across (0x822AFA18, 0x822BCDC8's flag 0x04; `heli_pilot.rs` `Slung`). The port brings the load over the point and lets go whatever its swing. Tried headless with the UH1 and a Listening Post (2.3 m tall, 5 m of cable) at OilCon002's post B: by the 360's rule the post touches the ground first, drags behind the winch and was never let go in 7 to 10 runs of 12; by the port's, 12 of 12 let go and rest 1.0 to 1.3 m off. Why the 360's doesn't stick (its load's contact with the ground or its chain's solver) is open.

**The player's winch (2026-12-15)**:
- A prop that breaks apart but whose intact body has mass (containers, barricades, PmcCon013's toolbox: 114 models, 5,188 placed in the state layers) stands fixed until it breaks, except near a helicopter's hook, where it becomes a sleeping body (`props.rs` `free_whole`). The 360 makes every such body a moving one from the start (0x8216A410), so cars and blasts still meet them as fixed here.
- Invented (`physics/winch_cable.rs`): a rope from the winch to the load's attach point, as long as the links out, carries the load, and after each step next links are put back within their spacing (`space_links`). Stand-ins for Havok's chain solver (0x82637760), which Rapier lacks; neither has a strength to tune. The stretch test (0x82198308) is the 360's, unchanged.

**The grenade in her hand (2026-12-18, #1558)**:
- Invented (`combat.rs` `Combat::throw_started`): a throw with nothing
  in her hand yet (no grab clip played, or its `createexplosiveprop`
  missed) puts the item on its attach point as the throw clip begins. In
  the 360 trace recorded in `kit.md` ("Thrown items"), the press posts
  `GrabGrenade` (`Weapon_StartFire` 0x82283070) and the throw follows the
  grab, whose `createexplosiveprop` spawns the item (`Thrown_SpawnInHand`
  0x8227F1C8). No path that throws without the grab was traced, so the
  port's grab-less throw has no 360 counterpart. The attach point and the hand it
  leaves from follow `bCook` as the 360 does (the game's `Grenade` has it
  set: the left hand, read from the installed data with
  `examples/throwrange.rs`). Not yet compared with footage.

**From the deep reads (rounds 56 to 77)**, ranked in the port queue above:
- Passers-by at fixed points, coming in at the far ring's outer edge
  (`npc.rs`, queue 35).
- **People on foot stop at water out of their depth** (`Npc::move_dry`,
  `npc.rs`; kept by #1479): nobody but the player takes a step whose ground is
  more than half their height under the water, and one already in it goes
  no deeper; the water is looked for `SEA_LOOK` (8 m) down. Those in the
  air fall in.
  Why it can't be traced: the 360 was read for a rule that does this and
  its path code has none. The search puts each of its points on the ground
  and lifts one under the water to the surface (0x822E4120, marked as
  water, kind 2); where corners are added the mark is only told apart from
  "stands on a body" (0x822E6BC0), and the first points (0x822E6600), the
  split of a long edge (0x822E6EA8) and the edge test (0x822E7688,
  0x822E6FD8) don't look at it. So water is a floor to walk on. The
  water-height lookup (0x821D28D8) has no other reader in the search or
  the follower (0x822E2770); `AiWaterZone` (0x83653C00) is loaded and has
  no reader found. Inferred: its people stay dry by where they are sent:
  of the 1,399 authored paths none found crosses deep water on foot.
  Why it is needed: people here are also moved by ways that aren't all the
  360's (the passers-by above, for one), and since a person the
  game runs dies as they start to swim, one wrong step would kill them.
  Not checked: whether some shores have shapes of their own that stop
  people in the 360, and how many would walk in here without this.

**Cameras**
- Mouse look on the ragdoll, binocular and scope cameras: a π rad/s turn
  counts as a full stick push (#721, #724); a wheel notch is 0.25 s of
  continuous zoom, or one zoom-in/out press on a stepped scope (#724).
  The PC has no stick; these stand in for it.
- Scope aim offsets: the writer of her `RTHuman` +0x28/+0x2C, which the
  scope camera adds to its view (0x82442D00), is not found; 0 is passed.
  The gun's update (0x8227F958) reads them as sine-table phases, turning
  her aim by them while her record's +0x3C bit 2 (scoped) is clear. None
  of the 70 functions that refer to the store (0x83657304) stores to them
  or forms a pointer to them. In Xenia (2026-12-14, VzaCon001, 9 minutes
  polled at 10 Hz while she aimed and fired in bursts, her flag 0x80
  going on and off with them) both stayed 0; the store held only her
  record. Not yet seen: the scoped case (no scoped gun in that run).
- Camera clearance: the 360 tells a car from a tank, boat or helicopter
  by its physics class (only the car builds the drive whose wheels are
  counted, 0x821897F8); the alpha tells them by its tracked flag and the
  boat and helicopter kinds, so a wheeled APC counts as a car. When she
  is not drawn in her seat there is no point over her, and the vehicle's
  body is followed.
- Three parked on-foot rig sets (camera.md, "Parked") are left out: what
  picks them (the body's shape 3, the record's +0x314) is not traced. No
  store with an immediate offset writes the shape request (+0x240,
  +0x244) other than the body's constructor and 0x82178110's clear, so
  the request is made through a pointer not yet found.

- Points ahead of the camera (`Pg.FindPointFromCamera`, 0x823374C0, and
  `Pg.SpawnFromCamera`, 0x82336E58; `ahead_of_camera` in m2-game
  `api.rs`). Still open: the radius (and `SpawnFromCamera`'s flags), by
  which the 360 lifts the point clear of what stands there (0x82336528),
  is not used. So on a roof, a bridge or a pier the point is taken over the
  ground or water under it. The height itself is ported from the recovered
  code (2026-12-23): the higher of the terrain (0x82194E20) and the water
  (0x821D15A0) there, from the snapshot the game feeds the scripts' world
  ([`ground_snapshot.rs`](../../crates/m2-engine/src/physics/ground_snapshot.rs),
  `ground_tests.rs` in m2-game; not checked against an emulator of the 360
  functions, nor in play). Invented: the water is the level and the first
  five waves, without `Water_HeightAt`'s refusal of a point more than 0.80 m
  above the level (what height these two callers ask it from is not
  read), and only loaded terrain cells are read. Invented: the height is
  over her feet, and the log says so, while no terrain is loaded; where a
  terrain cell's 400 m square holds the point but that cell is not loaded
  (the water alone could put it under the land still to come); or where
  there is neither terrain nor water. What the 360 does over a cell that is
  not in is Unknown. The 400 cells cover the whole 8 km square, so this
  also takes her feet over sea whose cell is not loaded; only past the
  grid, where there is no cell, is the water taken alone.

**Vehicles**
- `--gunner` puts her straight into the next armed seat (test shortcut, #716).
- Run-over, still unexplained: in Xenia a 35 km/h car killed a soldier poked to 5000 health in one contact, which the damage table doesn't account for. Open question: did the poke hit the health field that damage actually reads?
- #769 kick bands; #813 held for 5 s.
- #680 crate lift onto a truck bed.

**Weapons and combat**
- Melee shove: what the one wrapper in a standing person's body list
  (+0x4C) holds. The path to it, 0x82181858 and 0x8216DD38, is decoded;
  the wrapper is made by 0x82177D20 from the object at the person's
  +0x2B4, whose filling store is not found. Its mass, the proxy's `Mass`
  100, is traced. (A soldier's rocket now leaves his
  launcher's fire node, 0x8227F698. The TOW crew wire now runs along the
  mount's gun node, 0x82295400. A rocket's own damage now
  goes to the one thing its line struck, world object, person or vehicle,
  by its row's `Rocket` cell, as the 360's projectile hit 0x82296940 does,
  2026-12-09.)
- `Ai.Goal` orders (`orders.rs`, `goal_queue.rs`, 2026-12-15). Not ported:
  the clips of getting into and out of a seat for an order; the search for a
  way between a `PathMove`'s points, and for a boat's `MoveTo` (straight);
  `Attack` by a helicopter at anything but her, and a helicopter's
  `PathMove` (it fails at once, so JetCon001's attack helicopter goes for
  her without flying its path first); the talking clips of `Speak`; an AI's own goals weighed against the scripts'
  front one by priority (0x822B1780: the 360 keeps the scripted one waiting
  while a weightier one of its own runs); the anchors the data gives an AI,
  which refuse a goal to move as the scripts' own do. A goal nothing here
  carries out fails at once, so those behind it get their turn. A landed
  delivery's pilot told to `MoveTo` once out of the helicopter stays, and
  that goal never ends. A refused goal's callback runs on the next tick (at
  once in the 360). `Ai.Deploy` takes no time, so the `Idle` the 360 gives
  the driver meanwhile is never queued. A
  delivery's helicopter counts as taken off at once and goes up with the
  `MoveTo` that follows. Invented: an order for someone not in play or a
  vehicle not loaded waits for them; a crew fires at what it is ordered at,
  1 m over its place, without looking for a clear line; a helicopter whose
  `Attack` order is over holds where it is. Inferred: a goal's `Attack` is
  over when its target is dead; `Exit` fails on foot, `Stop` for a
  passenger, `Face` and `Speak` in a seat; an AI dead or gone has no goals,
  and no callback of theirs runs.
- Soldiers' fight loop (being replaced by the combat mover port, see
  [combat-mover.md](combat-mover.md)).
- #758.

**World, UI and tooling**
- #762 3-tick settle; #775 pipeline warm-up; #777/#779 intro
  fade and first-frame wait; #816 30% bound.
- Tone map: the local luminance `Lw` the compression divides by (the
  360 samples it from a texture's alpha not yet identified; we take the
  blurred image's luminance) and the bloom (the 360 adds it after the
  contrast by a term not fully traced; we blend toward the blurred image
  before). Metering, adaptation and the rest of the tone map are the
  360's (decoded from a capture of its shaders, 2026-12-12).
- Lamps (`m2_engine::lights::read_placed`, #1546): the 360 gives each
  model the first 8 lights whose boxes meet its own (0x821F9AB0); ours
  gives each pixel the first 8 that reach it, as a batch may span a block,
  and draws the 48 nearest in view (the 360 keeps 1024). 51 of the PC's
  192 shaders that take point lights clamp the sun and the lamps together to 1; ours
  never clamps the lamps. Whether placed props hang lamps of their own by
  their template's `PhysicalLink`s was not checked; ours lights none.
- Console cheat codes (`m2_game::console_cheats`): the 360's disc program
  and scripts and the PC's scripts have none (a later title update added
  them, which we don't have). The sequences and what each gives are a
  players' guide's. Ours: the typing's reset, the messages' words, that a
  second typing turns invincibility or infinite ammo off, stocking up to
  `nMaxStock` (as the developers' menu's "The Works!" does), keeping
  rounds full for infinite ammo, the costume cheat also opening the
  online code's outfit, and the mark in the save that stops achievements.
- Launcher stats file and faction names; achievement descriptions; the
  release and update scheme.
- Autoplay (test bot only): an outpost's delivery smoke goes to open
  ground on rings of 15 to 50 m, thrown from 8 m (#919); game-check
  defaults (#917).
- Getting into a vehicle (`can_get_into`, `game.rs`, 2026-12-15): a trailer's
  catalogue kind is refused when no vehicle template is loaded, because there
  is then no seat table to read its entrances from; the 360 reads them from the
  template (0x82440F30). Invented, and only for that case.

**Radios (#1537, 2026-12-17)**. From the 360 code (`MusicSources_Update`
0x82362E30, `MusicSource_Step` 0x82363230, `MusicSource_PickRandomCue`
0x82363300): the draw (one random number over the songs other than the
last), the 1.5 s that being in or out of reach must stand, the states a
radio may take over from, and the next song as one ends. Not as the 360's:

- **The switch.** The song plays on the score's two decks, so the score
  gives way to it and comes back by the decks' own change of cue (next
  exit marker, 0.5 s crossfade). The 360 moves the score to the radios'
  own state (`source`) and plays the song as a sound of the radio's,
  through the cue queue (0x83224D60).
- **Two radios in reach.** The nearest is taken; the 360 takes the last in
  its list of 8, whose order is not known here.
- **Coming back.** As the 360: the score's state is kept as the radio
  begins and asked for again on leaving its reach. Inferred: it is not
  asked for where the scripts' own ask ended the radio; the cue is the one of the faction in
  use on leaving, a state with several cues may give another of them, and
  no state asked for yet is kept as `none`. Needs a play check.

- **Effect sounds.** An effect (an explosion, a tree top's fire) picks its
  near or far `GenericLOD` stand-in once, as it starts, where the 360 swaps
  them as the camera moves. A stand-in that never ends by itself (the smoke
  plumes') is not shown: the port has nothing that takes it away with its
  owner. It still sets how long such an effect's sound lasts. The draw
  that spreads effects' lives (`Duration` give or take `DurationVar`) is
  the port's own even spread, not the 360's random draw.
- **Tree cells.** The 360 grows each tree cell's fade distance in from
  0.75 times the eye's distance to the cell, 1% a frame (0x821F0938). The
  port uses its 200 m streaming buckets as those cells (the 360's cell size
  is not read here). A cell starts once a tree model in it has loaded, and
  it grows 1% a frame at the port's frame rate. The 360 grows it at its
  own rate.
- **Mounted weapons' models** (`claude/tank-cupola-mg`, #1527). A
  vehicle's mounted weapon's own model (the AMX-30's cupola MG) stands at
  its hardpoint node on the vehicle's posed nodes, so it turns with its
  turret and ring (link records 0x823E9000; placement on the parent's
  posed bones 0x8225D6E8, 0x8241E7C8). Invented: the link record's own
  `Position` is not applied (not traced into the placement call); the
  gun draws through the hand weapons' model path, so its detail levels
  and draw distance are theirs, not traced for a linked object; a
  wrecked vehicle shows no mounted weapon, where the 360's handling of a
  wreck's links is not traced.
- **Mounted weapons' rounds** (`claude/tank-cupola-mg`, #1527). Her shots
  from a mounted bullet gun with a clip take one round each, and an empty
  clip fires nothing, as the 360's shot loop does (0x82283A10); the HUD
  counts her seat's weapon in any seat (0x8234D030, 0x8228EAE8). Invented:
  launchers, missile pods (one missile a pod, no reserve) and cannons
  other than a tank's still fire without end, because how the 360 refills
  their clips is not decoded; the HUD shows no counter for them. The
  counter shows the weapon her switch chose, else the seat's first, where
  the 360 also adds the clips of weapons linked under it.

## Closed

None yet.
