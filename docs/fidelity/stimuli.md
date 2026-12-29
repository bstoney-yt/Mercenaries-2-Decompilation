# AI perception: stimuli, what the world offers to be seen and heard

The 360's AI does not look at the world directly. Everything a mind can
notice is a **stimulus** (`PgStimulus`): a record with a place, a
velocity, a kind and two radii, one for being seen and one for being
heard. This page covers how stimuli are made, refreshed and dropped. The
minds' side, choosing what to attack, is in `m2-engine` `ai_target.rs`.
The gunshot alert is in `combat.rs`. The witness side is in
[reporters.md](reporters.md).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01, tag `stimulus-2026-12-01`).

## Summary

- **Two kinds of stimulus.**
  - Every perceivable object (a person, a vehicle, an object with a
    `Stimulus` component) has one permanent stimulus, kept up to date.
  - Events (gunshots, impacts, crashes, getting into a vehicle, object
    events) make short-lived stimuli at a point.
- **Radii come from the template.** A stimulus's radii come from the
  `Stimulus` component: `Visibility` (+0) and `Audibility` (+4), metres.
  For people they are scaled by `StimulusModifier` (already ported). A
  disguise that hides the person sets both to 0.
- **Slow things are refreshed less.** Each stimulus has an update tier
  set by its speed, and is fully refreshed every `(r + tier + 1) x 0.5`
  seconds (r random in 0..1). A still person is re-read every 2 to
  2.5 s. A vehicle at speed is re-read every 1 to 1.5 s.
- **Events have fixed radii.**
  - An impact can be heard from 30 m and seen from 20 m.
  - A gunshot can be heard from 30 m and seen from 40 m, unless the
    weapon's `Stimulus` says otherwise.
  - A crash can be heard from `min(50, 10 + 2 x size)`.
- **Noise classes.** Each object keeps eight short timers of what noise
  it made: a shot, a large shot, a rocket, a throw, a placed charge, two
  others and driving. They last 1, 2, 6, 6, 2, 15, 1 and 3 seconds.

## The stimulus record

| Offset | What | Evidence |
|---|---|---|
| +0x0 | Flags (64 bits): bit 0 a point event; bits 1..4 the kind (people 2, vehicles 4, ...); 0x20 tier 0; 0x2000000 tied to an object; 0x4000000 has a mind | Traced |
| +0x28..+0x30 | Velocity | Traced |
| +0x34..+0x3C | Facing or aim | Traced |
| +0x40 | Id (the object's id, or a made-up negative id for events) | Traced |
| +0x44 | The object it belongs to | Traced |
| +0x48 | A second object (the shooter, the vehicle) | Traced |
| +0x50 | Lifetime kind: 0 once, 1 timed, 2 permanent | Traced |
| +0x54 | Update tier, 0..3 | Traced |
| +0x58 | Visible from, metres | Traced |
| +0x5C | Heard from, metres | Traced |
| +0x60 | Age, seconds | Traced |
| +0x64 | Lifetime, seconds (0.3 to 86,400; 86,401 means permanent) | Traced |
| +0x78 | Time to the next full refresh | Traced |
| +0x7C | Tier-3 gate | Traced |
| +0x80 | Loud-for timer (set to 2 s by loud events) | Traced |

Stimuli are hashed by id into 1,300 slots (0x8364DE90, `Stimulus_Find`
0x822F5598), and linked into four lists, one per tier (0x8364C9F8).

## Each frame

`Stimulus_Frame` (0x822F38D8, run by the AI manager 0x822F8010):
**Traced.**

1. The noise-class timers count down (`NoiseClass_Decay`, 0x822F1930).
2. The event queues are pumped (`Stimulus_PumpEvents`, 0x822F2F90; see
   below).
3. Every stimulus, tier by tier, is aged (`Stimulus_Age`, 0x822F1720):
   - Its age gains `dt`. Its loud-for timer loses `dt`.
   - For an object's stimulus, the refresh timer loses `dt`. At 0, the
     stimulus gets a full refresh (`Stimulus_Refresh`, 0x822F4178), and
     the timer is set to `(r + tier + 1) x 0.5` s. Otherwise it gets a
     cheap move (`Stimulus_Move`, 0x822F37C8): position and velocity, if
     the object moved.
   - A tier-3 stimulus does neither until its gate runs out. The gate is
     then set to `0.3 + 0.2 r` s.
   - A stimulus whose age reaches its lifetime is freed, unless it is
     permanent.

**The tier** (`Stimulus_SetTier`, 0x822F1198): **Traced.**

| Speed | Tier |
|---|---|
| Up to 1.5 m/s | 3 |
| 1.5 to 9 m/s | 2 |
| Over 9 m/s | 1 |

- A stimulus whose state just changed (in the refresh), or one flagged
  0x18000000, is one tier more frequent, but not below 1.
- Flagged 0x20 (set by the test 0x822F4080 in the refresh) or
  0x1000000000: tier 0. What the test picks is open.
- Younger than 0.3 s: at most tier 1.
- A point event: tier 1, or 0 for kind 2.

## The full refresh

`Stimulus_Refresh` (0x822F4178): **Traced.**

1. The object's `Stimulus` gives `Visibility` and `Audibility`. Its
   `Type` (+8) sets the kind's bits:
   - 1 → 0x13;
   - 2 → 0x0B;
   - 3 → 0x1B;
   - 4 → 0x03.

   With no `Stimulus`, the object can be heard from 1 m.
2. The object's own kind adds bits:
   - a person → 2;
   - kinds 2, 3, 4 and 10 → vehicle bits (0x84, 0x104, 0x184, 0x284);
   - kind 6 → 6.
3. **People:**
   - `StimulusModifier` scales both radii by how they move and whether
     they sneak (already ported in `ai.rs`).
   - A change of faction is noticed. A faction record with flag 0x1000000
     sets both radii to 0. Disguises work this way.
4. **Vehicles:** the riders are counted (occupied, and of which side). A
   vehicle faster than 4 m/s sets its driver's driving noise class (7,
   3 s).
5. **Minds:** a stimulus whose object has a mind (0x822F8900), or is a
   player, is flagged as one.
6. **Aim:** the player's aim (from the view entry, 0x8243C338) or the held
   gun's aim is kept as the stimulus's facing.

## Event stimuli

`Stimulus_PumpEvents` (0x822F2F90), once a frame: **Traced.**

| Source (queue) | Kind | Heard from | Seen from | Other |
|---|---|---|---|---|
| A round's impact (0x83175048) | 11 | 30 m | 20 m | Keeps the hit's position and the shooter |
| An object event (0x831B21C0) | 43 | at least 40 m | the `Stimulus`; else, for objects with a victim value (0x83653DC4), 4 x their box's diagonal | Loud for 2 s |
| Getting into a vehicle (seat message 3, 0x831C2498) | 7 | | | 1 m above the vehicle; lasts 5 s |
| A gunshot or a throw (0x2C49ADC9, 0x603E7B14 on 0x83269628) | 19 | weapon's `Audibility`, else 30 m | weapon's `Visibility`, else 40 m | One per weapon, refreshed (age 0) by each shot |
| Two other buses (0x83220B28, 0x83224D60) | | raised to at least 15 m | | Loud for 2 s, on the object's stimulus |
| A physics contact (0x8318C480, `Stimulus_FromCollision` 0x822F2AE0) | 35 | `min(50, 10 + 2 x size)` | 4 x box diagonal, times `size x 0.1` under size 10, at least 1 m | Rounds don't count; over 20 queued, only objects with a stimulus |
| A rider event (`Stimulus_FromRiderEvent` 0x822F2EC8, from 0x822A3490, 0x822A39E8) | 59 | | | Posts 0xAC892801 with 50 |

"Size" is the contact's strength, the square root of its +0x28. That it
is the same size the crash damage uses is inferred.

## Noise classes

`NoiseClass_Set` (0x822F1A60) gives an object eight timers (store
0x83658534). Setting a class starts its timer:

| Class | What sets it | Seconds |
|---|---|---|
| 0 | Firing a `Bullet` weapon | 1 |
| 1 | Firing a `BulletLarge` weapon | 2 |
| 2 | Firing a `Rocket` or `RocketLarge` weapon | 6 |
| 3 | Throwing | 6 |
| 4 | Placing a charge | 2 |
| 5 | Owning ordnance a script launches (`Ordnance_Spawn` 0x82391B88) | 15 |
| 6 | A player's melee bash (0x8222A828) | 1 |
| 7 | Driving faster than 4 m/s | 3 |

The timers count down each frame, and the record goes when all are 0.
**Traced** (setters and values). The store is the `Suspect` component
(0x823CAC80), read by `Interest_PickBest` (0x822F2898), by which
0x822F1FB0 picks who did a hit
([strike-owner-blame.md](gaps/strike-owner-blame.md)). They are added
into the store 0x8365851C by 0x822F5BC8.

## Port today

- **Ported:** `StimulusModifier` (`ai.rs`), the minds' attitude and target
  choice (`ai_target.rs`), the gunshot alert (0x822FA410), the hero's own
  `Visibility` and `Audibility` (`npc.rs`).
- **Not ported:**
  - stimuli for other people, vehicles and objects (soldiers sense only
    the player);
  - impact, crash, object-event and vehicle-entry stimuli;
  - the refresh tiers (the port senses every frame);
  - disguise as zero radii;
  - the noise-class timers.

## Port checklist

1. A stimulus store: one permanent entry per person, vehicle and
   `Stimulus` object, with visible and heard radii from the template
   (scaled by `StimulusModifier` for people), plus timed point events.
2. Refresh by tier: speed bands 1.5 and 9 m/s, full refresh every
   `(r + tier + 1) x 0.5` s, a tier-3 gate of 0.3 to 0.5 s, and a cheap
   position update between refreshes.
3. Event stimuli with the radii above:
   - impacts 30/20 m;
   - gunshots 30/40 m or the weapon's `Stimulus`;
   - crashes `min(50, 10 + 2 x size)`;
   - object events at least 40 m heard;
   - vehicle entry for 5 s.
4. A disguise whose faction record hides it sets both radii to 0.
5. The noise-class timers (1, 2, 6, 6, 2, 15, 1, 3 s), set from `Weapon_Fire`
   and driving over 4 m/s.
6. Let the soldiers' senses query the store instead of the player alone:
   sight within `Vision x visible`, hearing within `Hearing x heard`.
7. Measure before and after: in a fixed scene, record which soldiers
   notice:
   - a crash 25 m away;
   - a bullet impact 25 m away;
   - the player standing still versus running at 15 m.

## Function index

| Address | Name |
|---|---|
| 0x822F3CE8 | `Stimulus_InitQueues` |
| 0x822F38D8 | `Stimulus_Frame` |
| 0x822F2F90 | `Stimulus_PumpEvents` |
| 0x822F1720 | `Stimulus_Age` |
| 0x822F4178 | `Stimulus_Refresh` |
| 0x822F37C8 | `Stimulus_Move` |
| 0x822F1198 | `Stimulus_SetTier` |
| 0x822F1038 | `Stimulus_CreateAt` |
| 0x822F10B0 | `Stimulus_CreateForObject` |
| 0x822F0F20 | `Stimulus_Create` |
| 0x822F0F90 | `Stimulus_FindOrCreateForObject` |
| 0x822F0EB8 | `Stimulus_SetLifetime` |
| 0x822F1470 | `Stimulus_Init` |
| 0x822F15A0 | `Stimulus_Register` |
| 0x822F5598 | `Stimulus_Find` |
| 0x822F2D78 | `Stimulus_PumpCollisions` |
| 0x822F2AE0 | `Stimulus_FromCollision` |
| 0x822F2EC8 | `Stimulus_FromRiderEvent` |
| 0x822F1A60 | `NoiseClass_Set` |
| 0x822F1930 | `NoiseClass_Decay` |
| 0x822F8D90 | `Ai_RegisterThreatPerception` (the `Ai.ThreatPerception` native's hook, up to 8 handlers) |
| 0x822F9B48 | `PgSysAi_InitQueues` |

## Still open

- Which stimuli each mind's sense query picks up (0x822E89B0). What a mind
  does with what it picks up is in [ai-minds.md](ai-minds.md).
- What the object queue 0x831B21C0 carries (which object events make
  kind-43 stimuli).
- The two buses 0x83220B28 and 0x83224D60.
- The meaning of each kind number (the bits in +0x0).
