# Runtime component managers: what each component does when an object is made, wakes, sleeps or goes

An object in the Beta is a set of component records (see
[components.md](components.md)). Many components also have a **runtime
manager**: a small object with a fixed set of methods that builds the
component's live part (a physics body, a light, an AI brain, a sound
emitter) when the object wakes, and takes it down again when the object
sleeps or is destroyed. [hibernation.md](hibernation.md) found where wake
and sleep call these managers; this page lists the managers themselves and
what each one does.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `rtmgr-2026-12-02`).

Why this system: after [spawners.md](spawners.md), the biggest uncited
block of gameplay code was 0x823F6000-0x8240C000 (223 uncited
functions). Most of it is these managers' methods.

## Summary

- Traced: one function, `RtManagers_RegisterAll` (0x82405920), makes
  **99 managers** and registers each with the hibernation code
  (`Hib_RegisterComponentManager` 0x8225AC30). Each is 12 bytes: its
  method table, the hash of its component's name, and the id of the
  component's record store.
- Traced: the method table has nine slots. Four do the work: **+0x0C**
  on create, **+0x10** is it ready, **+0x18** activate, **+0x1C**
  deactivate. Most managers fill in only some of them; the rest point at
  three shared empty methods.
- Traced: waking an object (`Hib_WakeObject` 0x8225A6F0) calls +0x18 of
  each manager whose component the object has; sleeping
  (`Hib_HibernateObject` 0x82259B78) and destroying (`Object_Destroy`
  0x82409E30) call +0x1C.
- Traced: +0x0C asks the resource manager for what the component's
  records name (models, animation sets, scripts) through
  `Object_RequestResource` (0x823F89B8); +0x10 answers whether those are
  loaded (`Object_ResourceReady` 0x823F8A40). An object waits in the
  waiting-for-resources set (0x83651124) until they are.
- The port has none of this as one system: an object is awake or not
  (`api.rs` `update_hibernation`), and each port system decides on its
  own what an asleep object keeps.

## The manager record and its methods

Traced (`RtManagers_RegisterAll`): each manager is made with a 12-byte
allocation and filled in as {method table, name hash, store id}. The name
hash is of the component's name string (`RtDebris`, `SpawnOnDeath`,
`Door`...), and the store id is the 16-bit id at +4 of the component's
record store. `Hib_RegisterComponentManager` keeps managers whose id is
under 0x200 in the list 0x82F0D470 (count 0x83134198), and stores what
slot +0x14 returns in 0x82F0D270 for each.

| Slot | Default | Role |
|---|---|---|
| +0x00 | own | deleting destructor |
| +0x04 | empty (returns its argument, 0x8225E998) | not used by any override |
| +0x08 | empty (0x822A2F80) | not used by any override |
| +0x0C | empty | on create: request resources, or register the object somewhere |
| +0x10 | empty | resources ready? |
| +0x14 | empty (0x828280B0 or 0x822A2F80) | a flag kept at registration (Open: its meaning) |
| +0x18 | empty | activate: build the live part |
| +0x1C | empty | deactivate: take the live part down |
| +0x20 | own | type info |

Method tables are 0x24 bytes apart in memory (0x820EAxxx-0x820EBxxx).
Three registrations (at 0x82405B3C and two others) store no table and no
name in the pattern read here; they are left Open.

Inferred: +0x0C runs when the object is made (`Template_Spawn` 0x82409B38
leads to it through 0x82408C30); the overrides only request resources or
add the object to a registry, which fits that.

## What each manager does

Traced from each override (the slot in brackets). Components without an
override for a slot do nothing there.

### Physics bodies

| Component | Activate (+0x18) | Deactivate (+0x1C) |
|---|---|---|
| `_PropPhysics` | builds a prop body | deletes the body when its kind is 0 (frees it, takes it out of the body store, deletes it) |
| `_DebrisPhysics` | builds a debris body (Inferred) | deletes a kind-14 body; otherwise takes the object off the pending debris list 0x83174FD0 |
| `_CarPhysicsV2`, `_TankPhysics`, `_HelicopterPhysics`, `_JetPhysics`, `_BoatPhysics`, `_HumanPhysics`, `_BuildingPhysics` | builds the class's actor (sizes 0x150 to 0x170, with the class's start values) and adds it to the body store 0x836571BC | deletes the body if its kind is the class's own (human 1, car 2, tank 3, helicopter 4, building 6, jet 8, boat 10); a building also clears its 0x836570F4 record |
| `ProjectilePhysics` | builds the projectile's body | ends it: removes its records and calls the script hook for it |
| `Winch` | builds the winch | removes it |

Kinds are those of [vehicle-physics.md](vehicle-physics.md). Traced: a
body that is not of the expected kind is left alone on deactivate (so a
car whose actor was swapped is not deleted by the wrong manager).

### Animation

| Component | On create (+0x0C) | Ready (+0x10) | Activate | Deactivate |
|---|---|---|---|---|
| `HumanAnimationSystem` | requests three resources from its record (kinds 0xECE70371, 0x207359C7 and, if set, 0x1CF649BB) and the action set 0xE00B080C | all of them loaded | builds the animation driver | releases them, ends the driver, removes the object's rider-step record (0x83656D04) |
| `VehicleAnimationSet` | requests the two sets of the record from 0x182624E1 | both loaded | none | releases them, ends the driver |
| `AnimationResponse` | requests each record's resource (kind 0x18166555) | all loaded | starts the driver; records with hash 0xBA71C11C register with 0x8242A450 | releases them |
| Bone controllers (`BoneCtrlLookAt`, `...RotationCopy`, `...LocalRotation`, `...StrapOn`, `...Tentacle`, `...Jostle`, `...Wind`, `...PhysicsActor`) | | | shared methods outside a defined function (0x823FBF20, 0x823FBD08; Open) | |
| `BoneCtrlFakeWheel` | | | makes a fake-wheel record | frees it |

### AI, regions and use

| Component | What it does |
|---|---|
| `Ai` | activate builds the AI brain record (0x83657F28) for the object; deactivate tears down the population brain of kind 1 (drivers) |
| `Stimulus` | activate finds or makes the object's stimulus source; deactivate removes it |
| `Alarm`, `CoverHintOffset`, `SocialUse` | activate adds the object to the alarm, cover-hint and social-use registries; `SocialUse` deactivate removes it |
| `SphereRegion`, `CircleRegion` | activate and deactivate add and remove the region in the region registry (0x8239EB78, 0x8239EC30) |
| `FactionZone` | already named: `FactionZone_OnActivate`, `FactionZone_OnDeactivate` |
| `EntranceParameters` | on create requests the entrance's resource (kind 0x42498680); ready when it is loaded and 0x823063A0 agrees; activate makes the entrance; deactivate `Usable_Remove` |
| `SeatParameters` | activate registers the seat (0x82348D30) |
| `Squad` | on create adds the object to the squads' owner map (`Squad_MapAdd`); deactivate removes it |
| `PopulationDensity` | on create adds the area (0x82234440); deactivate removes it (0x822342F0) |
| `PopulationSimpleSpawner`, `DangerousBuilding`, `RoadIntersection`, `PopulationDynamicRoad` | methods outside defined functions (Open); spawners themselves start and stop from the spawner frame step ([spawners.md](spawners.md)) |
| `PopulationFlow` | `JunctionUser_Add` / `JunctionUser_Remove` ([roads.md](roads.md)) |
| `Road` | `Road_OnLoad` / `Road_OnUnload` ([roads.md](roads.md)) |
| `SkirmishZone` | on create `SkirmishPoint_OnCreate` ([factions.md](factions.md)) |

### Weapons

| Component | What it does |
|---|---|
| `WeaponProjectileBase` | on create requests the projectile's models; ready when they are; activate starts it; deactivate `Projectile_Release` |
| `WeaponThrown` | already named (`Thrown_StartSound`, `Thrown_InitWeapon`, `Thrown_Remove`) |
| `WeaponTrigger` | activate adds the object to the trigger store 0x8365617C with a cleared state; deactivate removes it |
| `ControllerWeapon` | activate numbers the object's weapon controllers that have no number yet, after the highest one |
| `EquipmentLink`, `WeaponCoupling` | `RuntimeInventory_Create`, `Vehicle_CoupleWeapons` |
| `HomingWeapon` | activate makes its homing record, its two angles in degrees turned to radians (×0x82DE4AA8) |
| `HomingTarget` | activate registers the target with its three values and flag |
| `HomingProjectile` | deactivate releases its hold on the target (count at +0x34) |
| `ControllerVelocity` | activate makes the velocity controller when the object has none yet |
| `Explosive` | `RuntimeExplosion_Add` |
| `Ignitor` | `RuntimeIgnitor_Create` / `RuntimeIgnitor_Remove` |
| `TriggerOnTimer` | activate starts the timer (0x82287460) |
| `ControllerLW` | activate makes the ride camera (`RideCamera2_Ctor`) if there is none; deactivate deletes it |

### Lights, effects, sound, script

| Component | What it does |
|---|---|
| `LightObject`, `FlareObject` | activate makes the light or flare (the flare from its `radial_flare` asset); deactivate removes it |
| `LightAnimation`, `ScaleAnimation`, `ColorAnimation` | activate starts the animation on the light or model |
| `Ribbon` | activate makes the ribbon at the object's place; deactivate removes it |
| `RedEffectComponent`, `EffectVelocityControl` | `RedEffect_OnActivate`, `EffectVelocityControl_OnActivate` ([particles.md](particles.md)) |
| `EffectAiOccluder` | deactivate removes its body from the body store |
| `CameraShake` | `CameraShake_OnActivate` / `_OnDeactivate` |
| `SoundRuinKey`, `SoundEffect`, `SoundAmbience`, `MusicSource`, `MusicRegion` | activate and deactivate update the emitter, ambience, music source or region records in their stores (Inferred: add and remove; `MusicSource` deactivate is `MusicSources_Remove`) ([audio.md](audio.md)) |
| `ObjectScript` | on create requests the script (kind 0x42498680); ready when loaded; activate fires the script's `OnActivate`, deactivate `OnDeactivate` |
| `VehiclePart` | activate builds the part records; deactivate removes them (0x82277960) |
| `SpeedLimit` | activate registers the limit at the object's place; deactivate removes it |
| `ScrubObject`, `RuntimeScrub` | on create requests the scrub asset (kind 0x600B904E); activate makes the scrub at its place; deactivate removes it |

### World

| Component | What it does |
|---|---|
| `TerrainObject`, `LowResTerrainObject` | on create requests the patch (kinds 0x7C569307, 0x1602815C); ready when loaded; activate and deactivate as in [lod.md](lod.md) |
| `GenericLOD`, `RtGenericLODProxy` | as in [lod.md](lod.md); the proxy's deactivate queues its object for deletion |
| `RtDebris`, `SpawnOnDeath`, `DebrisEffect` | request and release the models they carry ([components.md](components.md)) |
| `HibernationControl` (two managers) | on create, activate and deactivate set and clear bits of the object's 0x8365808C record; the second's deactivate queues attached objects for deletion |
| `Turret` | `Turret_SpawnAll`; deactivate removes the turrets |
| `Pickup` | `Pickup_Has` / `Pickup_OnSpawn` ([kit.md](kit.md)) |

## The port today

- `api.rs` `update_hibernation` sets each object's `awake` flag by
  distance; each port system reads that flag in its own way.
- Resources are loaded by each system as it first needs them; there is no
  "wait until loaded before waking".

## Port checklist

1. Add a runtime-manager trait in `m2-engine` with `on_create`,
   `is_ready`, `activate` and `deactivate`, and a registry keyed by
   component name, filled in the 360's order.
2. Call `activate` for each of an object's components when it wakes and
   `deactivate` when it sleeps or is removed; keep an object asleep while
   any `is_ready` says no.
3. Move the per-system wake and sleep code behind managers, starting with
   physics bodies (build on wake, delete on sleep only if the kind
   matches), `Ai` brains, lights, sounds and music, and `ObjectScript`
   (fire `OnActivate`/`OnDeactivate`, which the scripts use).
4. Keep health out of all of them (it is not a manager:
   [lod.md](lod.md)).
5. Test: an object with `_CarPhysicsV2`, `LightObject` and
   `ObjectScript` that sleeps and wakes builds and drops each part once,
   and fires `OnDeactivate` then `OnActivate`.

## Measurement

Coverage: 117 functions named, 100 of them cited for the first time;
with the other functions this page cites, 108 new (5,910 to 6,018 of
38,832 functions, 15.2% to 15.5%).

## Function index

The 113 manager methods follow the pattern `<Component>_<Slot>` (`OnCreate`,
`IsReady`, `Activate`, `Deactivate`) in Ghidra. The others:

| Address | Name |
|---|---|
| 0x82405920 | `RtManagers_RegisterAll` |
| 0x8225AC30 | `Hib_RegisterComponentManager` (already named) |
| 0x82409E30 | `Object_Destroy` |
| 0x823F89B8 | `Object_RequestResource` |
| 0x823F8A40 | `Object_ResourceReady` |

Examples: `CarPhysicsV2_Activate` 0x823FDB60, `CarPhysicsV2_Deactivate`
0x823FDC48, `HumanAnimationSystem_OnCreate` 0x823FB668, `Ai_Activate`
0x82400128, `ObjectScript_Activate` 0x82401528, `LightObject_Activate`
0x82402EE0, `MusicSource_Activate` 0x82403BC8, `Squad_OnCreate`
0x823FFAD0. The full list is in the Ghidra database under the tag.

## Still open

- Slot +0x14's meaning (the flag kept at registration).
- The three registrations the pattern did not read.
- The 24 methods that sit outside defined functions (bone controllers,
  spawners, `DangerousBuilding`, roads); they need functions made in
  Ghidra before they can be read.
- Who calls +0x0C and +0x10 (Inferred: object creation through 0x82408C30).
- The meanings of the resource kinds 0xECE70371, 0x207359C7, 0x1CF649BB,
  0xE00B080C, 0x182624E1, 0x18166555 and 0x42498680.
