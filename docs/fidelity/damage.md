# Damage: fire areas, protection, damage stages, and what is not read

This page adds to what the port already has on damage. It covers:

- fire: `Ignitor` areas, what can burn, and how a fire area hurts a body;
- protection flags (invincible and unkillable);
- the health stages a ridden vehicle passes through, and the chatter they
  raise;
- the component tables of this block, including two that game code
  never reads.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `damage-2026-12-02`).

## Already in the port

| What | 360 | Port |
|---|---|---|
| Damage table (damage key × target key) | lookups 0x823987D0, 0x82398FC0, 0x82398B18 | `tuning.rs` `DamageTable`, `KeyTable` |
| Node health and a part's damage | 0x823F41F0, 0x822889F8, 0x82289020, 0x82289650 | `node_health.rs`, `node_damage.rs` |
| Death and its blasts | 0x82289F40 | `vehicle_damage.rs`, `destruct.rs` |
| Damage thresholds | 0x823F4300 | `durability.rs` |
| A part destroyed by fire | message 0x3D0D4C99 | `destroy_route.rs`, `part_runner.rs` |
| Explosion push, `ForceFudgeFactor` | 0x8215CA38, 0x8215CBC8 | `weapons.rs`, `combat.rs` |
| Unkillable reasons | 0x8228C980 | `m2-game` `ported_physics.rs` |
| Crash toss | 0x82428658 | vehicle crash code |

So the "armour" side of the brief, how a kind of damage is scaled for a
kind of target, is the damage table already in the port. This page does
not repeat it.

## Fire

### What makes a fire area (`RuntimeIgnitor_Create`, 0x82404728)

An object whose template has an `Ignitor` component (`Radius`,
`MinDamage`, `MaxDamage`, schema 0x823F4E50) gets one when it spawns
(from the template spawn, 0x82405920). Traced:

- A physics phantom (a trigger volume with no body) is made as a box of
  half-size `Radius` round the object's position (0x82154D60, flags
  0x16), and marked 0x2005.
- A `RuntimeIgnitor` record (28 bytes) keeps: `MinDamage`, `MaxDamage`,
  `Radius`, the object itself (filled on its first step), the object's
  owner (0x823F7B88), a "seen" flag, and the phantom.
- Removing the object frees the phantom and the record
  (`RuntimeIgnitor_Remove`, 0x824048C0).

### Each frame (`RuntimeIgnitor_Step`, 0x8220D160)

Run from the component update (0x8240ADF8) while the frame time is above
0. Traced:

1. `MinDamage` and `MaxDamage` are multiplied by the frame time: the
   values are per second.
2. The bodies touching the phantom are gathered, at most **32**.
3. For each one that is not the fire's own object and that can burn
   (below), the fire hurts it (next section).
4. The first time a fire hurts anything, if it is within **100 m**
   (distance² under 10,000) and a player can see a 1 m sphere at it
   (`Players_SphereVisible`, 0x8220CAB0, Inferred: a view test over the
   players), the chatter event 0xBB427635 is posted (priority 50).
   This happens once per fire.
5. The phantom is then moved to the object's box centre if that has
   moved. Inferred: this part is VMX code that does not decompile
   (bad instruction at 0x8220D4B8).

### What can burn (`Fire_CanBurn`, 0x8220CB18)

By the body's kind (the numbering of `ported_physics.rs`
`PHYSICS_TYPES`). Traced:

| Kind | Burns |
|---|---|
| prop 0, human 1, car 2, tank 3, helicopter 4, jet 8, boat 10, debris 14 | yes |
| building 6 | only with a `Flammable` component |
| terrain 5, usable 7, winch 9, road 11, ragdoll 12, terrain mesh 13, low-res terrain 15 | no |

`Flammable` carries nothing but its presence: its schema (0x823F4DD8)
reads no fields.

### How a fire hurts a body (0x8220CC30)

Traced:

- The distance `d` is from the fire's centre to the body's nearest
  point. Past `Radius` nothing happens.
- The damage this frame is linear from `MaxDamage` at the centre to
  `MinDamage` at the edge: `max + (min − max) × d / Radius` (both already
  times the frame time).
- It is scaled by the damage table's cell for the damage key `Fire`
  (0x8A552089, hash confirmed) against the body's own key (component
  0x83654964). Only a result above 0 is sent, as a damage event on the
  queue 0x8318C480.
- With that, a record goes to 0x8322E820: the object, 2, 0.5 and 1.0.
  Open: what reads it (Inferred: a burn effect or stimulus).
- A body with parts (table 0x83658140) then has each part checked on its
  own: a part whose sphere reaches the fire takes the same damage scaled
  by the table cell for its own key (0x82398B18).

## Protection flags (`RtDamageFlags`)

A 4-byte record per object: two 16-bit masks. Traced:

- The first is the unkillable reasons (already in the port, 0x8228C980).
- The second is the invincible reasons. `DamageFlags_SetInvincible`
  (0x8228C880, from `Object.SetInvincible` and two game callers) sets or
  clears bits; `DamageFlags_IsInvincible` (0x8228CA80, from
  `Object.GetInvincible` and 0x8243DAF0) asks whether any of the given
  bits is set.
- A record with both masks 0 is removed. A linked object's flags are then
  passed on to its links (0x8228CBF8).

## Damage stages of a ridden vehicle (chatter)

**Correction (2026-12-30, inferred).** The list 0x83657FC0 below holds the
players, not vehicles: `Object.IsPlayerControlled` reads it, and the
heroes' own chatter tables answer both events. So the stages are a
player's own health
([playtest-1229-missing-sounds.md](gaps/playtest-1229-missing-sounds.md)).
Read "vehicle" as "player" in the first two points.

The chatter manager (see [contracts.md](contracts.md)) hears how a
vehicle someone rides is doing. Traced:

- **Each frame** (`HealthChatter_Step`, 0x822528D8, from the chatter
  update `Chatter_Update` 0x82252DE8): for each entry of the list
  0x83657FC0 that has a vehicle (its +0x14), a stage record is found or
  made (`HealthChatter_Record`, 0x822526E8: at most **4** records,
  recycled), and the stage updated. Records whose vehicle is gone are
  freed (`HealthChatter_Prune`, 0x822527E8).
- **The stage** (`HealthChatter_Update`, 0x82252150) comes from the
  vehicle's health over its most (table at 0x83656540, the same health
  record `ragdoll_launch.rs` reads):

| Health share | Stage | Event when the stage drops to it |
|---|---|---|
| 0.99 or more (or no health) | 6 | none |
| 0.75 to 0.99 | 5 | none |
| 0.5 to 0.75 | 4 | 0x982A4F1E |
| 0.4 to 0.5 | 3 | 0x982A4F1E |
| 0.15 to 0.4 | 2 | 0x982A4F1E |
| above 0 to 0.15 | 1 | 0x29C10C91 |
| 0 | 0 | `Destroy` (0x8AE3D3BD, hash confirmed) |

  An event is posted only when the stage falls below the one before, so
  a vehicle being repaired says nothing. Each is posted at priority 50.
- **Burning.** After that, every frame, if the vehicle is in the link
  store 0x83656008 and has an `RtTickDamage` record (damage over time),
  event 0x50CF4B79 is posted.
- **Armour lines** (`VehicleChatter_Armour`, 0x82251FD8), for entries
  whose seat kind is 4 or 6 to 10 (Open: which seats those are): when
  the vehicle's class (below) is APC, event 0x7962CAF5, then not again
  for **50 s**; when it is a tank, the same event, then not again for
  **35 s**. The two waits run apart.

### Smoke, fire and burning out (round 71)

**The engine never maps health to smoke or fire directly.** It sends
messages to the model's state machine, and the model's states (game
data) start the particles. Traced:

- **A part's own damage.** When a `NodeHealth` node's health falls to its
  damaged-at value, it gets `DamageMsg` (0xC6507EE1). At 0 it gets
  `DestroyMsg`. This is already in `node_health.rs`.
- **Burning starts** (`Damage_ApplyToHealth` 0x822889F8). The trigger is
  a hit that carries the whole object's health from above its
  `TickDamage` `DamageThresh` to below it. Then:
  1. It makes the `RtTickDamage` record (store 0x8365757C) with `Damage`
     and `TickLength` and a clock at 0 (0x8228D138).
  2. It posts `DamageMsg` to the node `TickDamage.NodeName` (default
     0x765CD254) on the model state-machine queue 0x83232DB0.
  On a car this is the hood: its `DamagedState` starts
  `global_particle_fire_carhood`. This confirms what
  `vehicle_damage.rs` took from the data.
- **Burning out.** Each frame `RtComponents_FrameStep` 0x8240ADF8 adds the
  frame time. Each `TickLength` it deals `Damage`, until the object
  dies. Time to explode with health h left at the catch:
  ceil(h ÷ `Damage`) × `TickLength` (`durability.rs` `BurnDown`).
- **The wreck.** The death (0x82289F40) sends `DestroyMsg`. The wreck's
  state starts the smoke, as the model data says.
- **Repair** (0x8222C9B8) uses the `RtTickDamage` store. **Inferred:** it
  removes the record, which stops the burning.
- The crew's health lines (above) are voice only. They do not drive
  any effect.

So the smoke and fire thresholds are per template, in the data:
`NodeHealth` damaged-at values, `TickDamage.DamageThresh`, and the model
state machines. The port reads all of these.

### Vehicle class (`Object_VehicleClass`, 0x82255118)

From the object's tags (table 0x83653C4C). The first decisive tag wins.
Traced; tag names confirmed by hashing:

| Tag | Class |
|---|---|
| `APC` | 3 |
| `Bike` | 4 |
| `Boat` | 6 |
| `Helicopter` | 7 |
| `Aircraft` | 8 |
| `Tank` | 5 (and stays 5 past a later `Car`) |
| `Car` | 2 unless already 5 |
| `Vehicle` | 1 if nothing else yet |

`Chatter_Post` (0x82253960) sends an event to up to two players'
chatter, unless the event is muted (a flag in the event) or the
manager's own wait for that event has not run out.

## The damage stimulus (`Damage_NoiseStimulus`, 0x822F1FB0)

Called from the damage event (0x822889F8). Builds the sound shape that
the AI hears for a hit (see [stimuli.md](stimuli.md)). Traced:

- Kind 3 (melee): radius 4, falloff 0.01.
- Kind 1 (a blast, 0x822917E0): the radius comes from the weapon class (table
  0x83654BB8): 40 by default, 80 or 60 for some classes.
- Otherwise by damage key: 0x16930AFE 1,600 / 16; 0xDC0A895F 3,600 / 36;
  0x74FD1BA9 19,600 / 0.96; 0x22314309 6,400 / 64; 0x5434C7ED 25,600 /
  0.8; 0x7F010E06 19,600 / 0.92; `Car` (0xCE27C791) 100.

It also picks who did the hit from the recent `Suspect`s
([strike-owner-blame.md](gaps/strike-owner-blame.md)).

Open: which damage keys the five hashes are.

## A blast on a building

- **Who is reached.** The blast (0x82291B88) asks for everything that meets
  the box its radius makes about it, and wears each in turn (0x82291640).
- **How far.** The blast's place is turned into the object's frame
  (0x82856220) and measured to its model's box (0x82291578), 0 inside it.
  Where its middle is doesn't matter.
- **How much.** `max(least, damage x clamp(1 - d / radius, 0, 1))` times
  the table's cell (0x823987D0), off its `Health`. No rule for a support
  strike or a contract's target was found there: a building takes as many
  bombs as its health asks.
- **Its timer.** The satellite bomb's and the cruise missile's explosions
  set off `Explosion (Airstike Bomb Final Strike)` 2 s on (`TriggerOnTimer`
  and `TimerResponse`, 0x8227ED30).

From the data, on a `Building` row (1.5 of `ExplosionLarge`, 10 of
`BunkerBuster`, none of bullets or a plain `Explosion`):

| | on the spot |
|---|---|
| Satellite bomb, its explosion | 150, anywhere within 20 m |
| Its final strike | 750 |
| Bunker buster, stage 2 | 40950 |

So a wall gate (100) falls to one bomb, and a tower of 4000
(`_city_bld_skyscraper03`) to the fifth, or to one bunker buster.

The port does this in `Destruction::blast`, `Game::strike_impacts` and
`m2_engine::durability::blast_distance`. On the 360 any object
with `NodeHealth` records is worn part by part (the table built as it is
placed, 0x8222D850; the loop over its bodies in 0x82291640; the part's damage,
0x82289020). The port wears an object so only if it is a state layer's, its
template is labelled `Building` and leaves no blast on dying, and one of its
shapes stands on a part with health. Those four conditions are the port's own
limits, not the original's: everything else, the island's own placed
buildings among them, still takes it whole here
([gaps/hotel-tank-shells.md](gaps/hotel-tank-shells.md)).

## A blast on a person: stagger, never a knockdown

Traced (2026-12-02), from the 360 code:

- **The hit.** A blast's damage reaches a person as a hit record (built by
  0x82157898, queued by 0x82287C70 in a ring of 512). The hit's attacker
  (+0x18) is the object that carries the `RuntimeExplosion`, which is the
  spawned explosion template's object.
- **The damage event** (0x822889F8) applies health, the survival floor and
  death. It drops any hit on a seated player whose seat lacks
  `bIsPlayerVulnerable`. It chooses no reaction.
- **The reaction** (the animation driver's handler 0x824203F0). It acts
  only while the person's health is over 0.01:
  - With damage of at least 2.0 it first tries the knockdown (0x82422480).
  - Otherwise, or if the knockdown fails, it runs the stagger picker
    (0x824220B0, ported as `m2_engine::stagger`). The two blast keys
    0x16930AFE and 0xDC0A895F pick `StaggerLong`.
- **Why a blast never knocks down.** The knockdown needs the attacker's
  `PhysicsActor` (0x82184598) to be of kind 2, 3, 4, 8 or 10. No
  explosion template has a physics component: over the data's 90
  `Explosive` templates, the components are `CameraShake`, `DamageKey`,
  `EffectModel`, `EffectTemplate`, `Explosive`, `GenericLOD`,
  `HibernationControl`, `Label`, `MaterialMapping`, `ObjectScript`,
  `PhysicalLink`, `RedEffectComponent`, `SoundEffect`, `Stimulus`,
  `TimerResponse` and `TriggerOnTimer`. So a blast's attacker has no actor,
  and a living person is staggered, never knocked down.
- **The throw.** A blast throws only a person whose ragdoll already runs
  (the explosion action's push, 0x8215C560; ported in #722): the dead,
  and anyone already down.
- **Knockdowns come from elsewhere:**
  - a vehicle or other physics body striking a person (0x82422480 with a
    vehicle attacker; 0x82179958 for objects, 3 s);
  - a building collapse (0x823977C8, 5 s, ported as the collapse
    knockdown);
  - `Human.Knockdown`;
  - the AI (0x822D9C10).

The port already does this. `Npc::hurt_by_blast` staggers the living,
`launch_person` throws the limp, and no blast calls a knockdown. Inferred:
that a blast's spawned object has no `PhysicsActor` of its own, from the
templates' components; the actor store's filling was not traced.

## Component tables

Each table is registered by a small function and filled by a schema
reader. Traced:

| Component | Table | Registered by | Schema | Fields | Read by |
|---|---|---|---|---|---|
| `Flammable` | 0x8365500C | 0x823BB410 | 0x823F4DD8 | none | `Fire_CanBurn` |
| `Ignitor` | 0x83655058 | 0x823BB5C8 | 0x823F4E50 | Radius, MinDamage, MaxDamage | `RuntimeIgnitor_Create` |
| `RuntimeIgnitor` | 0x83656B0C | 0x823C3950 | none | (above) | `RuntimeIgnitor_Step` |
| `BuildingDestruction` | 0x836547B8 | 0x823B8510 | 0x823F3600 | DestructionRadius, DestructionDelay, InteriorRadius, SiblingHitpoints, DamageRadius, CollapseTemplate | **nothing** |
| `ExplosionFudge` | 0x83652358 | 0x823AC168 | 0x823ECD18 | ForceFudgeFactor (default 1.0) | the blast push (in the port) |
| `RuntimeExplosion` | 0x836564F4 | 0x823C1C50 | none | an explosion record (0x82291440) | 0x82289F40, 0x82292E30; added by 0x823FF510 |
| `RtTickDamage` | 0x8365757C | 0x823C6CA8 | none | damage over time | the damage paths (in the port) and the burning chatter |
| `RtDamageFlags` | 0x83657EDC | 0x823C9920 | none | two masks | protection (above) |
| object type hint | 0x836550A4 | | 0x823F5128 | Type, Elevation, Armor (`ArmorHintEnum`) | AI target choice (0x822EC1B8, 0x822EF200) |
| aim modifiers | 0x836530FC | | 0x823F1090 | TimeForAimState (2.0), DamageJitterModifier (1.0), BrawnModifier | aiming and melee code (cited elsewhere) |
| crashable | 0x83651A50 | | 0x823EA438 | CrashResistivity (`CrashableEnum`), Name, MinMassForCrashing | 0x82183CC0 |

**`BuildingDestruction` is loaded but never read.** Its only references
are its registration, its schema reader and the level-wide table clear
(0x8221BA10). Inferred: the search matches the usual two-instruction
way the program builds an address and can miss other forms; the
table's own registration and reader were both found by it. Open:
whether something reaches it another way; nothing was found. So a building's collapse in the shipped game does not use
`DestructionRadius`, `DestructionDelay` or `CollapseTemplate`; the
collapse the port already has (`destruct.rs`) comes from the death
path. `ArmorHintEnum` on the type hint is an AI hint, not a damage
scale.

## Port today (2026-12-09)

- Fire areas (items 1 and 2): `m2-engine` `fire` and `m2-alpha`
  `Combat::start_fires` / `burn`. Every template an effect sets off, and
  what its links set off, that has an `Ignitor` becomes a fire area at
  its place: for its effect's run when that deletes itself, while its
  source keeps calling when held, for good otherwise; one on a vehicle
  follows it. Each step it burns her on foot, people and unwrecked
  vehicles inside its box and radius, at most 32, by the table's `Fire`
  cell. In the port today that is the wrecks' and the spent
  explosives' held fires (`global_particle_firemediumsmoke_vehicle_box_flame`,
  `global_particle_firesmall`) and any blast or state effect whose
  links reach a fire template.
- Inferred: a person's nearest point is on the line from feet to 1.8 m
  up; a vehicle's on its box; bodies are gathered her first, then
  people, then vehicles.
- Not yet: props and buildings burning (`Flammable` is read), parts
  checked one by one, the chatter (item 3).

## Port checklist

1. Fire areas: an `Ignitor` object makes a box trigger of half-size
   `Radius`; each frame, up to 32 bodies inside, other than itself and
   that can burn, take `max + (min − max) × d / Radius` per second, `d`
   to their nearest point, scaled by the damage table's `Fire` column;
   parts checked one by one.
2. What burns: the kind table above; buildings only with `Flammable`.
3. A fire's chatter once, when it first hurts something within 100 m in
   view.
4. Invincible as a second mask beside unkillable.
5. Vehicle stages 6 to 0 at 0.99 / 0.75 / 0.5 / 0.4 / 0.15 / 0, events
   on a drop only; the burning event; APC and tank lines with 50 s and
   35 s waits.
6. Do not build `BuildingDestruction` behaviour: the 360 never reads it.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x82404728 | `RuntimeIgnitor_Create` | Fire area and its trigger |
| 0x824048C0 | `RuntimeIgnitor_Remove` | Free it |
| 0x8220D160 | `RuntimeIgnitor_Step` | A fire's frame |
| 0x8220CB18 | `Fire_CanBurn` | Burnable kinds |
| 0x8220CAB0 | `Players_SphereVisible` | Can a player see it |
| 0x8228C880 | `DamageFlags_SetInvincible` | Set or clear invincible bits |
| 0x8228CA80 | `DamageFlags_IsInvincible` | Ask them |
| 0x82252DE8 | `Chatter_Update` | The chatter frame |
| 0x822528D8 | `HealthChatter_Step` | Ridden vehicles' stages |
| 0x822526E8 | `HealthChatter_Record` | Find or make a record |
| 0x822527E8 | `HealthChatter_Prune` | Free stale records |
| 0x82252150 | `HealthChatter_Update` | Stage and its events |
| 0x82251FD8 | `VehicleChatter_Armour` | APC and tank lines |
| 0x82255118 | `Object_VehicleClass` | Class from tags |
| 0x82253960 | `Chatter_Post` | Send an event to the players |
| 0x822F1FB0 | `Damage_NoiseStimulus` | What the AI hears of a hit |
| 0x823FF510 | `RuntimeExplosion_Add` | Explosion record |
| 0x823F4DD8 | `Schema_Flammable` | No fields |
| 0x823F3600 | `Schema_BuildingDestruction` | Six fields, unread |
| 0x823ECD18 | `Schema_ExplosionFudge` | ForceFudgeFactor |
| 0x823F5128 | `Schema_ObjectTypeHint` | Type, Elevation, Armor |
| 0x823F1090 | `Schema_AimModifiers` | Aim time, jitter, brawn |
| 0x823EA438 | `Schema_Crashable` | Crash resistance |
| 0x823BB410, 0x823BB5C8, 0x823C3950, 0x823B8510, 0x823AC168, 0x823C1C50, 0x823C6CA8, 0x823C9920 | `CompTable_*` | Table registration |

## Still open

- The names of the chatter events 0xBB427635, 0x982A4F1E, 0x29C10C91,
  0x50CF4B79 and 0x7962CAF5.
- What the list 0x83657FC0 holds, and which seat kinds are 4 and 6 to 10.
- The record sent to 0x8322E820 when a fire hurts.
- The five damage-key hashes in the noise stimulus.
