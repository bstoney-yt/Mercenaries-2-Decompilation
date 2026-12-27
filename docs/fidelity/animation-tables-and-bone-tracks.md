# Animation tables and bone-controller tracks

This page covers all 52 uncited functions of 0x82410000-0x8241FFFF of
the Xbox 360 program. This block was expected to be FaceFX (facial
animation); it is not. The FaceFX functions of the block (0x8241D890
onward) were already cited in
[animation-components.md](animation-components.md) and
[game-flow.md](game-flow.md). What remained is:

- the loaders of three animation resources (`SequenceTable`,
  `AnimationTable` and `TransitionTable`);
- the per-frame "tracks" that the bone-controller components create on a
  model (rotor, wind, look-at, local rotation and translation, rotation
  copy, fake wheel, physics actor, and the car and boat physics tracks);
- the piece used by the building-collapse animation.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the
names now given to these functions in the project's Ghidra database
(2026-12-03, tag `anim-2026-12-03`). Most names describe a role seen
from callers, vtables and component stores and are **Inferred**; the
summary marks what is Traced.

## Summary

- Traced: **resource loaders.** The resource registry rows (see
  [game-flow.md](game-flow.md)) point to these loaders:
  - `SequenceTable` (kind function 0x82214848): `SequenceTableRes_Load`
    0x82410378 reads an `INFO` chunk (a 16-bit count, then 12-byte
    entries) and `SINF` chunks (a name hashed with the engine's name
    hash, then a 16-bit value). `SequenceTableRes_Unload` frees it.
  - `AnimationTable` (kind 0x82410A98): `AnimTableRes_Load` 0x82410B48;
    the rows are built by `AnimTableRes_BuildRows` and the clips it
    needs (resource kind 0x18166555, the animation asset) are requested
    and released by `AnimTableRes_RequestClips` /
    `AnimTableRes_ReleaseClips`. `AnimTable_ResolveRow` 0x824111D8
    is the slow path behind the already-cited `AnimTable_FindRow`: it
    walks the key mask bit by bit and merges the candidate row lists.
  - `TransitionTable` (kind 0x822148B8): `TransitionTableRes_Load`
    0x82412940. Each row (`TransitionRow_Read` 0x82412B58) holds two
    name hashes, a 16-bit value, an `AnimationHandles` mode (hash
    0x4FF9F863 `None` gives 0, 0x1CB59F1D gives 1, 0x9208017D gives 2),
    a 32-bit value and a final name hash.
- Traced: `HumanAnimationSystem` and `VehicleAnimationSet` share one
  create / deactivate / ready check (`AnimSetOwner_*`, 0x82412670-
  0x824127B0); each looks its set up in a hash map and falls back to a
  default slot when the key is missing.
- Traced: **bone-controller tracks.** The track factory 0x82418E40
  creates one track object per bone-controller component on the model.
  Every track has the same vtable shape: slot 0 destructor, slot 2
  update (gets the frame time), slot 5 apply-to-pose. The apply
  functions are VMX128 vector code that Ghidra cannot decompile past the
  first vector instruction; only their set-up is readable.

  | Component (store) | Track vtable | Functions here |
  |---|---|---|
  | `Rotor` (0x83651464) | 0x820EB9E8 | `RotorTrack_DeletingDtor` (update/apply live at 0x8239FC68 / 0x8239FE48) |
  | `BoneCtrlLocalRotation` (0x836516D0) | 0x820EBA30 | `BoneTrackLocalRot_Apply` |
  | `BoneCtrlLocalTranslation` (0x8365174C) | 0x820EBA78 | `BoneTrackLocalTrans_Apply` |
  | `BoneCtrlLookAt` (0x836514E0) | 0x820EBAC0 | `BoneTrackLookAt_Apply` |
  | `BoneCtrlRotationCopy` (0x8365155C) | 0x820EBB08 | `BoneTrackRotCopy_Apply` |
  | `BoneCtrlWind` (0x8365193C) | 0x820EB7F0 | `WindTrack_*` |
  | `_CarPhysicsV2` (0x83651CF8) | 0x820EB880 | `CarPhysTrack_*` (0x268-byte object) |
  | `_BoatPhysics` (0x83651C60) | 0x820EB8C8 | `BoatPhysTrack_*` |
  | `BoneCtrlPhysicsActor` (0x836519D0) | 0x820EB910 | `PhysActorTrack_*` |
  | `BoneCtrlFakeWheel` (0x836515D8) | 0x820EB958 | `FakeWheelTrack_*` |

  The three physics stores are looked up at descriptor + 0x18 (the
  component table in [components.md](components.md) lists the
  descriptors 0x83651CE0, 0x83651C48 and 0x836519B8); the factory checks
  the descriptor's flag bit 3 the same way as for every keyed store.
- Traced: **local rotation apply** turns the bone's bind pose by a
  quaternion built from the component's axis and an angle (track +0x40),
  then marks the bone dirty (bit 2 of its flag word).
- Traced: **wind track.** `WindTrack_BindBones` takes the centre of the
  model's bounds ((min + max) x 0.5) and records the bones listed by the
  component. `WindTrack_Update` adds the frame time to two clocks
  (+0x94, +0x98), then sums a strength from a world list of point
  sources (position, strength, radius): each source within its radius
  adds (1 - distance / radius) x strength, and the total is clamped to
  0..1. When the strength rises above 0 the track switches a model part
  on, and when it falls back to 0 it switches it off. The point sources
  are the shared **foliage-push slots** (round 62, below).
- Traced: **physics-actor track** (`PhysActorTrack_Update`) copies each
  physics actor's body transform onto its bone every frame and rebuilds
  its bone list when the actor's body count changes.
- Traced: **fake wheel track** (`FakeWheelTrack_Update`) walks the
  object's fake wheels (store 0x83657B18, one per `BoneCtrlFakeWheel`
  record, made by `FakeWheel_Init` 0x82184D60). It probes every wheel
  near the camera and one a frame (round robin) at the next detail level
  (0x82181228). It stores per wheel the suspension and wheel bone
  indices, the point top - axis x extension and the turn; the apply
  moves the suspension bone there and turns the wheel bone about its x
  axis. The record's fields, the probe and the easing are in
  [`m2_engine::fake_wheel`](../../crates/m2-engine/src/fake_wheel.rs)
  (round 2026-12-05): 1104 records on 90 templates, mostly tanks, the
  M113s, the semi and the trailers.
- Traced: **building-collapse piece.** `CollapsePiece_Ctor` 0x82414E20
  (two per call from the collapse animation 0x8222EFC0) stores a rate
  (+0x50), a cap (+0x54), a third value (+0x40) and a flat direction,
  then measures the piece's bounds (`CollapsePiece_MeasureBounds`).
  `CollapsePiece_Update` adds the frame time to its clock t and sets:
  - s = min(rate x t, cap), and 0 when negative;
  - a vertical offset of -0.5 x s x t (the other two axes stay 0);
  - a drop of 0.5 x a x t^2 (a at +0x38);
  - when flag +0x59 is set, it posts event 0xB7DDE7E8 to the queue at
    0x83232DB0.

  Building collapse is dormant in shipped play (see
  [game-flow.md](game-flow.md)), so this has no visible effect.

## Foliage-push sources (round 62)

Traced. The wind track's point list is a pool of **10 slots** owned by the
world's wind record: the record is at 0x82EC5620 +0x134, and the pool is
its +0x178. The same record bends plants
([grapple.md](grapple.md), [particles.md](particles.md)). Each slot
(0x1C bytes, from pool +0x60) holds a position, a strength, a radius, an
id and a flag.

- `FoliagePush_AddSource` 0x822028D8 (renamed from `UiLights_Add`) takes
  the free slot with the lowest strength, stopping early at one with
  strength 0. A slot with its flag set is never taken. The new source
  gets a running id that wraps at 10,000; with no free slot it returns
  -1.
- `FoliagePush_NextSource` 0x822029C0 (renamed from `UiLights_Next`)
  walks the slots whose strength is above 0.
- A source is dropped by setting its strength to 0, its id to -1 and
  its flag to 0.

Three callers fill the pool:

| Source | Code | Position | Strength | Radius | Flag |
|---|---|---|---|---|---|
| A moving person | `HumanPhys_FoliagePush` 0x82177E00 | the person, refreshed while they move | 0.3 x min(speed, 2) + 0.7 x last; dropped below 1e-4 | **5 m** | 0 |
| A helicopter | `HeliPhys_VtC4` 0x8218C508 | its ground point, smoothed 0.95 old + 0.05 new each call | its vtable +100 value (Inferred: rotor wash); dropped at 1e-4 or less | **40 m** | 1 |
| A blast push | `PhysAttach_Update` 0x8215C758 | the push's centre (+0x21C) | 3 x (1 - age / life)^2, added once | the push's radius (+0x228) | 0 |

Inferred: the "PhysAttach" object is a blast or wind burst.
`PhysAttach_UpdateAll` 0x8215C840 pushes every point of the list
0x83174FD0 away from the centre with a strength of (1 - distance / radius,
at least the floor at +0x230) x (+0x22C), and caps the level speed at
10 m/s. What the list holds is Open.

So a wind-bone part (`BoneCtrlWind`) switches on near people moving
through it, under a helicopter, and during a blast.

## The port today

| What | 360 | Rust |
|---|---|---|
| Rotor, wind, fake wheel, physics-actor tracks | per-component tracks with update + apply | fake wheels ported (`m2_engine::fake_wheel`, every wheel every frame); local rotation ported for alarm towers, its step inferred (`m2_engine::bone_spin`); the others not ported |
| Transition / sequence tables | loaded as resources | not parsed |
| Building collapse | dormant | nothing to do |
| Foliage-push slots | 10 shared sources: people 5 m, helicopters 40 m, blasts | `m2_engine::foliage_push` (people, helicopters; wind parts swap still/swaying sets, no sway yet) |

## Port checklist

1. Fake wheels: when porting `BoneCtrlFakeWheel`, drive each wheel bone
   from its wheel actor's contact (position minus normal x radius), all
   wheels when the index is -1.
2. Wind parts: a model with `BoneCtrlWind` switches a part on while the
   summed point-source strength (1 - d/r) x strength (clamped 0..1) is
   above 0. Feed it from one 10-slot source pool filled as in the
   foliage-push table (the same pool should bend plants).
3. Local rotation: angle about the component axis applied to the bind
   pose.
4. `TransitionTable` rows: two name hashes, value, mode (None/1/2),
   value, name hash, as listed above. Nothing to parse on PC: no asset
   of kind 0x5CC0D3D4 is in vz, vz-patch, shell, English or Loading.wad
   (`wad types`, 2026-12-05), so the PC game is taken to run with no transition rows (inferred).

## Measurement

Coverage: 52 functions newly cited (all named, tag `anim-2026-12-03`):
10,984 to 11,036 of 38,832 functions (28.29% to 28.42%).

## Still open

- The meaning of the two 16-bit/32-bit values in transition rows.
- What the car and boat physics tracks write (their apply functions are
  vector code).

## Every function (address and name)

0x82410378 `SequenceTableRes_Load`, 0x824103D0 `SequenceTableRes_ReadChunks`, 0x824106F0 `SequenceTableRes_ReadSetInfo`, 0x82410938 `SequenceTableRes_Unload`, 0x824109E0 `Handle_DerefFirst`, 0x824109F0 `Handle_DataAfterHeader`, 0x82410A00 `HandleSlot_Clear`, 0x82410AA8 `AnimTableRes_DeletingDtor`, 0x82410B48 `AnimTableRes_Load`, 0x824111D8 `AnimTable_ResolveRow`, 0x824116D8 `AnimTableRes_BuildRows`, 0x82411C20 `AnimTableRes_Release`, 0x82411D68 `AnimTableRes_RequestClips`, 0x824123D8 `AnimTableRes_ReleaseClips`, 0x82412670 `AnimSetOwner_OnCreate`, 0x82412710 `AnimSetOwner_Deactivate`, 0x824127B0 `AnimSetOwner_IsReady`, 0x82412870 `HashMap_FindOrDefaultA`, 0x824128D8 `HashMap_FindOrDefaultB`, 0x82412940 `TransitionTableRes_Load`, 0x82412998 `TransitionTableRes_ReadChunks`, 0x82412B58 `TransitionRow_Read`, 0x82412C90 `TransitionTableRes_Unload`, 0x82412D88 `RotorTrack_DeletingDtor`, 0x82412E60 `BoneTrackLocalRot_Apply`, 0x82413328 `BoneTrackLocalTrans_Apply`, 0x82413718 `BoneTrackLookAt_Apply`, 0x82413C00 `BoneTrackRotCopy_Apply`, 0x824140D0 `WindTrack_Ctor`, 0x824141D0 `WindTrack_DeletingDtor`, 0x82414218 `WindTrack_BindBones`, 0x82414440 `WindTrack_Update`, 0x824146C0 `WindTrack_Apply`, 0x82414E20 `CollapsePiece_Ctor`, 0x82414F08 `CollapsePiece_DeletingDtor`, 0x82414F50 `CollapsePiece_MeasureBounds`, 0x82415188 `CollapsePiece_Update`, 0x82415278 `CollapsePiece_Apply`, 0x82415798 `CarPhysTrack_DeletingDtor`, 0x82415908 `CarPhysTrack_Apply`, 0x82416678 `BoatPhysTrack_DeletingDtor`, 0x824166C0 `BoatPhysTrack_Update`, 0x82416750 `BoatPhysTrack_Apply`, 0x82416B40 `PhysActorTrack_DeletingDtor`, 0x82416B90 `PhysActorTrack_Dtor`, 0x82416BF8 `PhysActorTrack_Update`, 0x82416DC0 `PhysActorTrack_Rebuild`, 0x82416ED0 `PhysActorTrack_Apply`, 0x82417238 `FakeWheelTrack_Ctor`, 0x82417390 `FakeWheelTrack_DeletingDtor`, 0x82417400 `FakeWheelTrack_Update`, 0x82417590 `FakeWheelTrack_Apply`.
