# Particle effects: templates, emitters, attachment and life

This page follows [vfx.md](vfx.md), which covers the effect pool, starting
and releasing effects, range gating, decals and camera shake. Here:

- what an effect is made of;
- how many particles it gives off, where, and how fast;
- how it follows an object, a hardpoint, a bone or the camera;
- when it ends.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `fx-2026-12-02`).

## What the port already has

| What | 360 | Port (`m2-engine` `particles.rs`) |
|---|---|---|
| Effect format, atlas, template link | samples | yes |
| Keyed settings on a 60-a-second clock | 0x821DF920 | yes (`FRAME`) |
| Per-emitter 2,000 and world 15,000 particle caps | 0x821DBE70 | yes |
| Cone of directions (tilt even in angle, turn even in 2π) | 0x821D7880 | yes |
| Start point on the shape (u = rand, v = rand × (1 − u)) | 0x821D98B8 | yes (2026-12-12) |
| A particle's life, keyed at the effect's age, never below 0 | 0x821DAE60 | yes |
| Forces, sprite size | 0x827DD6A0, 0x821E3F38 | yes |
| Ground about the camera (kind 7), terrain (kind 6), about the camera (kinds 2, 3) | 0x821D98B8 | yes |
| Run time `Duration ± DurationVar` | 0x821D7B10 | partly: see the checklist |
| Rate from the object's speed, strength, inherited velocity | 0x821DBE70, 0x821DEBE0 | yes for speed and inherited velocity (`ParticlesPerMeter`, `INHERIT_VEL`); strength is always 1 |
| Following an object, hardpoint or bone | 0x821DBE70, 0x8222FA68, 0x82230030 | partly: `attach` and `follow` (whole transform). Vehicle part effects and exhaust ride on their vehicle; hardpoints by name, bones and state verbs are not wired yet |
| Particles over an object's mesh (kinds 1, 4, 5) | 0x821D95F8, 0x8222FA68 | yes (2026-12-18): props' scripted emitters and vehicles' part-state fires (`MeshSource`, `GameFx::part_mesh`); people start none (data); strength and `RedEffectTweak` scale applied |
| Keyed emitter transform, scale | 0x821E0A88 | yes (2026-12-12): `EmitterSpec::place_at`; 147 of 820 emitters (49 effects) are keyed, 60 have a scale other than 1 |

## What an effect is made of

**The template** is a resource of type 0x5608BD5A, found by the effect
name hash (`ResMgr_Find` in `Effect_Start` 0x821D7B10). Traced. Its
fields:

| Offset | What |
|---|---|
| +0x14 | kind, a short: 2 and 4 are particle effects (the only kinds the frame code runs) |
| +0x80, +0x84 | emitter count and emitter blocks (0x210 bytes each) |
| +0x88, +0x8C | force count and force blocks (0x140 bytes each) |
| +0x94 | flags: 0x80 follow the owner's position only; 0x40 copied to the slot |

Each emitter block holds keyed settings, each 16 bytes: rate (+0xC0),
speed (+0xD4), spread (+0xE8), inherited velocity (+0xFC) and particle
life (+0x110). +0x1F4 is the emitter's model name, +0x1FC its model and
+0x207 its face-the-camera flag, filled from the `EffectModel`
component at start (`PType`, `Model`, `FaceCamera`; table 0x8365529C).
Traced.

**A keyed setting** (`EffectKey_Eval` 0x821DF920). Traced:

- With no curve flag (0x20000000 in its third word), it is the constant
  in its first word.
- A curve: keys are (time, value) pairs, the time in frames, so the
  clock is seconds × 60. Between keys the value is linear; before the
  first and after the last it holds that key's value.
- A table (flag 0x40000000 too): 100 samples, indexed by
  trunc(t × 99). Inferred: t is a particle's life fraction.
- Then every value gets + (0.5 − rand) × 2 × var, the fourth word.

**The component** (`RedEffectComponent`, 0x38 bytes, table 0x8365513C).
Its reader names every field. Traced:

| Offset | Field | Used for |
|---|---|---|
| +0x00 | `Name` | the effect's name hash |
| +0x04 | `ParticlesPerSecond` | not read by the effect code found |
| +0x08 | `ParticlesPerMeter` | extra rate per metre a second of the effect's speed |
| +0x0C | `VelocityScale` | not read by the effect code found |
| +0x10, +0x14 | `Duration`, `DurationVar` | run time |
| +0x18 | `AutoDelete` | run time only with this set |
| +0x1C | `ParticlesPerSqMeter` | mesh-surface density |
| +0x20 | `UseInvisibleNodes` | mesh surface includes hidden parts |
| +0x24 | `EmissionShape` (`Mesh`, `BBox4Sides`, `BBox5Sides`) | kinds 1, 4, 5 |
| +0x28 | `EmissionDuration` (`EmissionControlEnum`, value 1 `Continuous`) | mesh once or always |
| +0x2C, +0x30 | `BoxLowerExtension`, `BoxUpperLimit` | box-side shapes |
| +0x34 | `Priority` | the draw order byte |

Related components. Traced (readers), consumers as stated:

- `RedEffectTweak` (`ParticlesPerSqMeterScale`, default 1; table
  0x836551D4) scales the mesh density per object (0x8222FA68).
- `EffectAiOccluder` (table 0x83655250): an effect with one gets slot
  flag 0x10. Inferred: its smoke blocks sight.
- `EffectVelocityControl` (`EffectName`, `HardPointName`, `MinVelocity` 1,
  `MaxVelocity` 10, `ShowOnlyInWater`; table 0x83655BE8). On activation
  (0x82404D80) each record is copied to table 0x83658698 with both
  speeds squared. The reader is 0x82257B70 (see [vfx.md](vfx.md)): wakes
  and spray, shown only in water and between the two speeds. Traced. The
  effect template's id is the word at +0 (`43ac6115`, name unknown), the
  record's `Name` at +8.
- `OSMParameter` (table 0x83655494) can swap the effect name an object
  asks for. Traced (0x8222FA68, 0x82230030).

## The slot

Each live effect has a 0x810-byte slot (pool in [vfx.md](vfx.md)) and a
0x20-byte record in the second table. Traced:

| Offset | What |
|---|---|
| +0x10 | owner object |
| +0x670 | per-emitter particles owed (floats) |
| +0x6F0 | per-emitter count allowed this frame |
| +0x770 | placement kind (table below) |
| +0x774, +0x77C, +0x780 | mesh: model instance, object, hardpoint name |
| +0x778 | mesh: `EmissionDuration`; kinds 6, 7: 1 |
| +0x784 to +0x794 | the kind's numbers (radius, height, density, box) |
| +0x7A5 | bit 0x80 `UseInvisibleNodes`; bit 0x40 mesh still to emit |
| +0x7A8 | top two bits: which viewport (kinds 2, 3, 7) |
| +0x7AC | transform: position, a change counter, a turn |
| +0x7B8 | the effect's velocity, change of position ÷ dt |
| +0x7E4 | template |
| +0x7F0 | strength, 1 at start (range gating sets 0 or 1) |
| +0x7F4 | `ParticlesPerMeter` |
| +0x7F8 | age, seconds |
| +0x7FC | run time |
| +0x808 | flags: 0x80 emitting, 0x08 finished, 0x10 AI occluder, 0x40 |
| second table +0x18 | cleared each update; Inferred: set while particles live |

## Placement kinds

| Kind | Set by | Where particles start |
|---|---|---|
| 0 | default | the emitter's own shape |
| 1 | `EmissionShape` `Mesh` | over the owner's mesh |
| 2 | `Graphics.Effect.AmbientTop` (0x821DA518) | about the camera, from above |
| 3 | `Graphics.Effect.AmbientSides` (0x821DA8A8) | about the camera, at the sides |
| 4, 5 | `BBox4Sides`, `BBox5Sides` | the mesh's box sides, with `BoxLowerExtension`, `BoxUpperLimit` |
| 6 | `Graphics.Effect.Terrain` (0x821DA650), helicopter wash | the ground under the effect |
| 7 | ambient ground (0x821DA768) | the ground about the camera |

Traced. `AmbientEffects_Restart` (0x8224D650) removes up to five
ambient effects and starts them again from a table at 0x82DBB1B0, each
as kind 2 or kind 7. Traced. Kinds 6 and 7 each take one of 64 ground
samples a frame (table 0x834058F4, 0x160 bytes each); beyond 64 an
effect gives nothing that frame. Traced.

**Helicopter rotor wash** (`HeliPhys_VtC4` 0x8218C508). Below 15 m, and
with the value from its vtable +100 over 0.1, the helicopter starts a
terrain effect (0xC78204C1 or 0xC05BD005, picked by a byte at +0x15C;
Inferred: water or land). Its size is (height ÷ 15 × 0.6 + 0.4) × 30,
so 12 m on the ground and 30 m at 15 m, with 0.04 as its second number.
Traced.

## How many particles

Each frame, for each effect of kind 2 or 4, `Effects_EmitCounts`
(0x821DBE70; the job version is 0x821DE7A0). Traced:

1. The live particle count is summed over the emitter buffers (list
   0x83133E80).
2. Life rule (see "When an effect ends").
3. The effect's transform is refreshed from its owner (see "Following").
4. Per emitter: owed += (rate × strength + `ParticlesPerMeter` ×
   |effect velocity|) × dt, rate held at 0 or more. dt is the average of
   the last two frame times.
5. The count allowed is at most 2,000, and at most 15,000 less the live
   count, by kind (`Emit_CountForKind` 0x821D95F8):
   - 0: trunc(owed);
   - 2, 3, 7: trunc(owed), only with more than 1 owed (kind 7 also needs
     its ground sample);
   - 1, 4, 5: from the mesh (`MeshEmit_Count` 0x821E9B98) at density
     (+0x78C) × strength, only while bit 0x40 is set;
   - 6: from the ground (0x821E73A8) at density × strength.

Particles come from a buffer per emitter (`ParticleBuf_ForEmitter`
0x821DABF0, keyed by an FNV hash of the emitter's address). Traced.

## Where and how fast

`Effect_EmitParticles` (0x821D7E50; job version 0x821DEBE0). Traced:

- **Where** (`Emit_PlaceForKind` 0x821D98B8). Kind 0 picks a triangle of
  the emitter's shape by weight (0x821AD4D8), then a point at corner +
  a × edge1 + b × edge2, with a = rand and b = rand × (1 − a). This is
  not even over the triangle: points crowd the end of the second edge.
  It then moves the point back by rand × a vector the caller passes:
  the effect's movement this frame (0x821D8060 to 0x821D80B0, zero in
  its first frame), which spreads the particles along the path. Traced;
  ported (`Particles::step`). The point and the triangle's normal are
  turned into the emitter's frame. Kinds 1, 4, 5 use
  `MeshEmit_Place` (0x821E9CB8); kind 7's height is height ± variance.
- **The emitter's frame** (`Emitter_KeyedTransform` 0x821E0A88): its
  place, turn (degrees) and scale are keyed settings, read at the
  effect's age. Traced.
- **Direction**: a cone about the start point's normal, half-angle =
  spread (keyed, degrees). Traced. (The port inferred this; it is now
  confirmed.) A normal of almost no length is replaced by a fixed one;
  Inferred: straight up.
- **Velocity** = direction × speed (keyed) + effect velocity ×
  inherited (keyed) × 0.01. Traced. Inferred: inherited is a percentage.
- **Life** (`ParticleBuf_Alloc` 0x821DAE60): keyed at the effect's age,
  never below 0; age 0; two random bytes. Traced.
- **Owed**: what was given is taken off, never below 0.
- A `Mesh` effect with `EmissionDuration` 0 clears bit 0x40 after the
  first frame that gave anything, so it covers the mesh once. Traced.

The particle jobs (`Effects_ParticleJobsSetup` 0x821DD6F0) also take the
world's wind: the wind record (0x82EC5620 +0x134, +0x17C to +0x184) as a
level direction and strength × 100. Traced.

## Following an object, hardpoint or bone

An effect is an object made from a template (`Template_Spawn`
0x82409B38; name to template: `Template_FindByName` 0x82408B88). It
follows what it is attached to through the general link table
0x83656008, the same one riders and `Object.Attach` use
([riders.md](riders.md)). Traced.

- **Each frame** (0x821DBE70), an effect that is emitting reads its
  owner's world transform (`Object_GetWorldTransform` 0x823F8370: the
  model table 0x83658140 if the owner has one, else the packed physics
  transform 0x8365808C, turn in shorts ÷ 32,767). It takes the whole
  transform, or with template flag 0x80 only the position. Kinds 2, 3
  and 7 take the camera's instead (`Effect_ViewTransform` 0x821DA498).
- **On a hardpoint** (`Effect_StartOnHardpoint` 0x8222FA68, from
  `ObjectState.StartEmitter` and range gating). Only with a slot free.
  The hardpoint's world transform (0x8241E720) places the new effect, and
  a link record (hardpoint name, effect) ties it to the object. With
  `ParticlesPerSqMeter` × `RedEffectTweak` above 0 it becomes a mesh
  effect: kind from `EmissionShape`, the box numbers, the object's model
  (+0x34 of its 0x83658140 record). Traced.
- **Stopping** (`Effect_StopOnObject` 0x8222FD78, from
  `ObjectState.StopEmitter`): every linked child made from that template
  is queued for removal (kind 2). Traced.
- **Hardpoints** (`Hardpoint_FindInModel` 0x8241E538, and 0x8241E7C8
  behind 0x8241E720): the model's own hardpoints first; else a skeleton
  bone of that name, its parents' transforms joined in, then the
  object's. Traced. The model lookup (0x82426B00) hashes the name into
  the model's node table (0x82429658: hashes at +0x20, count +0x14,
  index map +0x1C) and takes that node's transform, so a hardpoint is a
  node of the model. With neither, 0x8241E720 returns 0 and
  `Effect_StartOnHardpoint` starts nothing.
- **`ObjectState.StartEmitter(object, hardpoint, effect)`** (0x823341F0)
  calls 0x8222FA68 with the hardpoint's and the effect's name hashes;
  the template may first be swapped by a per-object table (0x83655494,
  not ported). `StopEmitter` (0x82334298 → 0x8222FD78) queues every
  linked child of that template for removal.
- **A model state's `CreateObject`** (0x82230030, once labelled
  `AnimEvent_SpawnEffect`) makes an object at a bone of the model and
  links it. When the bone is missing and its name hash is 0x15C02DA4,
  nothing starts. Traced. It is not reached by animation events: it is
  the handler of the state-machine verb 0xC6E8AFA8 (`CreateObject`,
  `m2_assets::model`), entered with the other verbs (`SetState`
  0x9B31491A, `StartEmitter` 0x3347914F, `StopEmitter` 0x687C78C5,
  `SendDamage` 0x82D1E93C, `SendMessage` 0xBA20F82C) into the verb map
  0x83567F88 by 0x8222E480 (traced 2026-12-10). Its five operands are
  the ones a state's command gives it. The PC clips carry no effect
  events (survey of every clip in `vz.wad`, 2026-12-02), so nothing
  in a clip starts an effect.
- **At a hit** (`Effect_SpawnAtPointNormal` 0x821DD438): a transform is
  built from the normal and the effect is made there, unattached.
  Traced.

## When an effect ends

At start (0x821D7B10) the run time is `Duration` + (0.5 − rand) × 2 ×
`DurationVar` when `AutoDelete` is set, else 0. Traced. Each frame
(0x821DBE70). Traced, except where marked:

- **Run time 0, or age under it:** it keeps emitting while its age is
  1 s or less, or while the keep byte is set. Otherwise it is finished.
- **Past its run time:** with the keep byte set it stops emitting and
  waits. Otherwise it is finished.
- Inferred: the keep byte means particles are still alive. So an effect
  without `AutoDelete` runs until its owner removes it.

The template's `RedEffectComponent` has a clock of its own
(`EffectComponent_Tick` 0x821DA9D8, 2026-12-12). Traced: the component's
age grows each tick; while it is no more than `Duration` (+0x10) it calls
its callback (+0x1C) with that age. Past it, with `AutoDelete` (+0x18)
the entity is queued for removal (kind 2, 0x822567D0), and once only an
event 0x27DE7135 is posted. So `Duration` ends the component's calls,
and the varied run time ends the slot. What the callback does to the
slot's emission is not traced. The port gives off for the shorter of the
two (`EffectRun`), which fits if the calls are what keep it emitting.

A finished effect is released by the frame step ([vfx.md](vfx.md)).

## Port checklist

1. **Run time:** `Duration` ± `DurationVar` only with `AutoDelete`, not
   clamped to `Duration`; without `AutoDelete`, no end by time.
2. **End:** finish after the run time once no particles live (or stop
   emitting and wait); and finish after 1 s once no particles live.
3. **Rate:** owed += (rate × strength + `ParticlesPerMeter` × speed) ×
   dt; strength 1, or the range gate's 0 or 1; owed never below 0.
   *Done* except the range gate's strength (always 1).
4. **Inherited velocity:** add effect velocity × inherited × 0.01; keep
   the effect's velocity as its change of position ÷ dt. *Done.*
5. **Spawn point (kind 0):** a = rand, b = rand × (1 − a), not the even
   square-root pick. *Done* (`Particles::on_shape`, 2026-12-12; read
   again at 0x821D98B8: corner +0x10, edges +0x1C and +0x28 of the
   0x34-byte triangle). The pull-back by rand × a caller's vector is not
   ported: what the vector is remains inferred.
6. **Emitter transform:** evaluate `TRFM` place, turn and scale at the
   effect's age. *Done* (2026-12-12; read again at 0x821E0A88: nine keyed
   settings, turns times a degrees-to-radians constant, then scale,
   turn, place). The Euler order stays the port's (yaw, pitch, roll,
   `EulerRot::YXZ`): the builder 0x82854680 is not read.
7. **Attachment:** link effects to objects, hardpoints and bones; follow
   the whole transform each frame, or the position only with flag 0x80.
   Use `ObjectState.StartEmitter` and `StopEmitter` and animation events.
   *Partly done:* `Particles::attach` and `Particles::follow` in
   `m2-engine`; the Beta's vehicle part effects (wreck smoke and fire)
   and exhaust ride on their vehicle and log `particles: <name> rides on
   object ...`. Hardpoints by name: `m2_engine::model::hardpoints` (each
   node's name hash and transform); the scripts' `StartEmitter` starts
   the effect on a prop's hardpoint and links it (`emitter: ... starts`),
   `StopEmitter` stops it (`Particles::stop_owned`), and a part state's
   or a script's effect on a hardpoint the model lacks starts nothing
   (before, the Beta put it at the prop's origin). Flag 0x80 is not read
   from the PC effect data, so every attached effect takes the whole
   transform (open, below). Script effects on vehicles and people,
   skeleton bones and animation events are still to do.
8. **Mesh effects (kinds 1, 4, 5):** particles over a model at
   `ParticlesPerSqMeter` × `ParticlesPerSqMeterScale` × strength; once
   only for `Mesh` with `EmissionDuration` 0. Traced so far (2026-12-02):
   `Emit_CountForKind` calls `MeshEmit_Count` (0x821E9B98) only with
   bit 0x40 set, more than 0 owed and a model; it passes density
   (+0x1C) × strength, the box numbers (+0x20, +0x24) for kinds 4 and 5,
   and bit 0x80 (`UseInvisibleNodes`). 0x821E9B98 walks the model with
   0x821EA888 and callback 0x821E7CB0 and caps the count at the
   emitter's limit; `MeshEmit_Place` (0x821E9CB8) walks it with
   0x821EB2A8. 0x821EA888 skips hidden nodes unless `UseInvisibleNodes`,
   filters by the hardpoint's node, and for kinds 4 and 5 works on the
   nodes' boxes. Its per-triangle part is VMX128 code the decompiler
   truncates; read from the instruction words (2026-12-02, kind-1
   pass 0x821EAD54-0x821EAEB0): each strip triangle `i, i+1, i+2` with
   no 0xFFFF index is unpacked from half floats (`vupkd3d128` type 5),
   its cross product (c − b) × (a − b) taken with `vpermwi128` and
   `vnmsubfp`, its length as 2^(0.5 × log2 |x|²) (`vlogefp128`,
   `vexptefp128`, constant 0.5 at 0x820F93F0), times 0.5 (the same
   constant): the triangle's area. density × area is added to the sum
   when above 0 (f31 = 0.0 at 0x820BAF14); `MeshEmit_Count` truncates
   the sum (`fctiwz`) and caps it at the limit. The level of detail is
   the highest of the eligible segments' lowest LOD bits; the vertices
   are taken untransformed.
   **Placement** (`MeshEmit_Place` 0x821E9CB8 → 0x821EB2A8, per triangle
   0x821E9D68): the same walk; per triangle with more than 1e-5 of area,
   trunc(density × area + rand) points at corner + e1·u + e2·v, with
   (u, v) taken from 1 when they sum past 1; corner the strip's first
   index, e1 and e2 to the other two, swapped on every other triangle
   from the range start or the last 0xFFFF; normal normalise(e2 × e1);
   points and edges turned by the node and object. The points fill the
   n places from the first; past the last the filling starts again with
   a step two longer. rand is the game's second LCG stream (0x8215E260
   with 1: ×0x19660D + 0x3C6EF35F, a float in [0, 1)).
   **Box sides** (kinds 4, 5): the eligible segments' geometry boxes,
   each turned into object space by its node (0x821E99F8), joined; then
   four sides (−Z, +Z, −X, +X), each from the bottom up
   (max.y − min.y) × `BoxUpperLimit`, and for kind 5 the top at that
   height; the whole lowered by `BoxLowerExtension` along the world's
   up. The count adds density × area + rand per side (0x821E9C20); the
   placement gives trunc(density × area + rand) points per side over
   1e-5 (0x821EA008), even over the side.
   *Ported:* `particles::MeshSource` (count and place), `Surface`,
   `model::mesh_triangles` and `model::mesh_box`, `Particles::spawn_mesh`;
   the template's `ParticlesPerSqMeter`, `EmissionShape`,
   `UseInvisibleNodes`, `EmissionDuration`, `BoxLowerExtension` and
   `BoxUpperLimit` are read. In the Beta a script's `StartEmitter` on a
   prop starts its template's mesh effects over the prop's surface under
   the hardpoint (`particles: ... gives off over its object`).
   Inferred: the geometry box is its vertices' bounds. Not ported: the
   object's `ParticlesPerSqMeterScale` (taken as 1), mesh effects on
   vehicles and people, and the range gate (0x82257B70) that also
   starts them.
9. **Rotor wash:** *Done* (2026-12-12, `particles::rotor_wash`, the
   alpha's `blow_foliage`). Traced: the frame update 0x8221E340 calls
   0x82272598(dt), which calls every listener's vtable +0xC4 once a frame
   when dt > 0; the helicopter's is 0x8218C508 (vtable 0x820C88A0). It has
   no timer: below 15 m (+0x158, 0x820B7B44) with its vtable +100 value
   above 0.1 (0x820BB468) it calls 0x821DA650 every frame, which makes a
   new entity (0x82409B38, never reused) with placement kind 6, half-size
   (h ÷ 15 × 0.6 + 0.4) × 30 (+0x784) and density 0.04 (+0x78C, the
   kind-6 `ParticlesPerSqMeterScale`, not a lifetime). The template is
   0xC78204C1 `global_particle_rotorwash`, or 0xC05BD005 `..._water` when
   +0x15C is set: 0x8218C7A0 sets it when its ground query (0x82194CC0)
   finds no ground. Both run 10 s with `AutoDelete`.
   What keeps it bounded: only 64 terrain effects get a ground patch a
   frame (0x821DD6F0), and the rest give off nothing. Measured in
   `a_hovering_helicopters_wash_levels_off`: hovering at 5 m at 60 frames
   a second, 660 effects run at 13 s and at most 663 to 20 s, under the
   768-slot pool. (The 360 ran 30 frames a second, so about half that.)
   Inferred: +0x158 is the height over the ground below and vtable +100
   the rotor's speed (the port uses `rotor_speed`); over the sea the port
   measures from the surface. Invented: the ground point is straight
   below (0x8218C7A0's query is not decoded), as the foliage push has it.
10. Correct the module header: the 2,000 and 15,000 caps are the
    game's. *Done* (2026-12-12).

**Measure:** a test that runs one emitter for 1 s at 60 steps a second
and counts particles. With `ParticlesPerMeter` 0 it must give
trunc(rate); with `ParticlesPerMeter` 2 and the effect moving at 10 m/s, 20 more.
With inherited 50 and the effect moving at (10, 0, 0), every particle's
velocity must carry 5 m/s along x.

## Doppler (from [audio-system.md](audio-system.md))

Not settled. `PalListener_Set` (0x8282F6B8) only passes the listener's
position, turn and velocity on to the sound back end's object (vtable
+0x14, behind 0x82835B58). The pitch side is inside the middleware.
Open; it needs the back end's source update, which this round did not
reach.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x821D7B10 | `Effect_Start` | Take a slot, read the component, run time |
| 0x821DBE70 | `Effects_EmitCounts` | Life rule, follow, owed and counts |
| 0x821DE7A0 | `Effects_EmitCountsJob` | The same, as a job |
| 0x821D7E50 | `Effect_EmitParticles` | Place and launch new particles |
| 0x821DEBE0 | `Effect_EmitParticlesJob` | The same, as a job |
| 0x821DD6F0 | `Effects_ParticleJobsSetup` | Job lists, wind, camera |
| 0x821D95F8 | `Emit_CountForKind` | Count by placement kind |
| 0x821D98B8 | `Emit_PlaceForKind` | Start points by placement kind |
| 0x821D7880 | `Emit_ConeDirection` | Random direction in a cone |
| 0x821DF920 | `EffectKey_Eval` | Constant, curve or table, plus variance |
| 0x821DAE60 | `ParticleBuf_Alloc` | New particles: life, draws |
| 0x821DABF0 | `ParticleBuf_ForEmitter` | Find or make an emitter's buffer |
| 0x821E0A88 | `Emitter_KeyedTransform` | Emitter place, turn, scale at an age |
| 0x821D8F20 | `Effect_UpdateBounds` | Forces and the effect's box |
| 0x821E9B98, 0x821E9CB8 | `MeshEmit_Count`, `MeshEmit_Place` | Mesh-surface emission |
| 0x821DA498 | `Effect_ViewTransform` | The camera's transform for a viewport |
| 0x821DA518 | `Effect_SpawnAmbientTop` | Kind 2 |
| 0x821DA650 | `Effect_SpawnTerrain` | Kind 6 |
| 0x821DA768 | `Effect_SpawnAmbientGround` | Kind 7 |
| 0x8224D650 | `AmbientEffects_Restart` | Restart the five ambient effects |
| 0x821DD438 | `Effect_SpawnAtPointNormal` | Unattached effect at a hit |
| 0x82409B38 | `Template_Spawn` | Make an object from a template |
| 0x82408B88 | `Template_FindByName` | Template by name hash |
| 0x823F8370 | `Object_GetWorldTransform` | Model or physics transform |
| 0x82187950 | `PackedTransform_Unpack` | Shorts to a turn |
| 0x8241E3D0, 0x8241E720 | `Hardpoint_Find`, `Hardpoint_WorldTransform` | Hardpoint lookups |
| 0x8241E538 | `Hardpoint_FindInModel` | Model hardpoint, else bone chain |
| 0x8222FA68 | `Effect_StartOnHardpoint` | Linked effect, mesh set-up |
| 0x82408C30 | Template spawn, its `PhysicalLink`s | Each child linked with its record's place and turn (0x82855E08, table 0x83656008): the RPG flash's back blast is turned a quarter about x, out of the tube's back |
| 0x82283A10 | Gun shot's effects | `MuzzleFlashTemplate` and `ShellEjectTemplate` spawned at their nodes' whole world transform, turn included; the flash is linked to its node after (0x823D9E10). Ported 2026-12-17 (#1541): every gun, launcher and cannon shows its own template's flash, a vehicle's turned by its `MuzzleFlashHardpoint` node. The flash following the gun after the shot is not ported |
| 0x8222FD78 | `Effect_StopOnObject` | Remove an object's effects of a template |
| 0x8222FF58 | `Link_MovePendingChildren` | Move waiting link records to a new object |
| 0x82230030 | `StateOp_CreateObject` | A model state's `CreateObject` verb: an object at a bone (once labelled `AnimEvent_SpawnEffect`) |
| 0x8241E720 | `Hardpoint_WorldTransform` | Object's model, then 0x8241E7C8; 0 if none |
| 0x8241E7C8 | `Hardpoint_Find` | Model node by name, else skeleton bone, else 0 |
| 0x82429658 | `Model_NodeByName` | Name hash to node index (−1 when absent) |
| 0x823341F0 | `lua_ObjectState_StartEmitter` | (object, hardpoint, effect) → 0x8222FA68 |
| 0x821E9B98 | `MeshEmit_Count` | Particles over a mesh, capped |
| 0x821E9CB8 | `MeshEmit_Place` | Start points over a mesh |
| 0x821EA888 | `MeshEmit_Walk` | Nodes and triangles of the mesh; Σ density × area (VMX128) |
| 0x821EB2A8 | `MeshEmit_PlaceWalk` | The same walk, placing points (VMX128) |
| 0x821E9D68 | `MeshEmit_PlaceTriangle` | Points on one triangle |
| 0x821E9C20 | `MeshEmit_CountSide` | Box side: density × area + rand |
| 0x821EA008 | `MeshEmit_PlaceSide` | Points on one box side |
| 0x8215E260 | `Rand_Float` | LCG float in [0, 1), two streams |
| 0x82404D80 | `EffectVelocityControl_OnActivate` | Copy records, speeds squared |
| 0x82855E08, 0x828559F0, 0x82855CC0 | `Xform_Copy`, `Xform_SetTurn`, `Xform_SetPosition` | Transform helpers |

## Mesh effects on vehicles and people (2026-12-18)

- Only `Effect_StartOnHardpoint` (0x8222FA68) makes a mesh effect. The
  same template spawned by a projectile, debris, a state's `CreateObject`
  or the speed gate stays an ordinary effect. Traced.
- Cars (87 models), helicopters (11) and boats (22) start a fire over
  their mesh from their damage states: triangles (`Mesh`), continuous,
  density 0.2 (cars, helicopters) and 0.005 (boats). None of 117 readable
  people's models starts one, and no character-burning caller was found.
  From data (293 of 2,027 models unread, so counts are minimums).
- `RedEffectTweak` is looked up by owner and effect name (`Name` +0x00,
  the effect's name hash; scale +0x04), on the object, then its
  template; 1 without one. All 231 records are on structures. Traced,
  data. Ported: `effect_tweaks` by (template, effect).
- Template flag 0x80 is set when any emitter's `EmissionDir` is not 0.
  The car and helicopter fire have it, the boat fire not. Traced.
  Ported: `EffectSpec::position_only`; a mesh effect's faces still take
  the owner's whole turn (`MeshEmit_Place` turns by node and object).
- Strength multiplies the mesh density; only the speed gate writes it.
  Traced. Ported: `Particles::set_strength`; nothing in the alpha calls it
  yet (the speed-gated water effects still start and stop by holding).
- Skinned parts move rigidly with one node each. Traced; that no bone
  weights are read is inferred.
- Part-state fires end with their run (`Duration` ± `DurationVar` with
  `AutoDelete`, 15 ± 5 s), not with the state: `Particles::hold_mesh`
  caps holding at the run and does not start one again while its state
  keeps asking. Inferred from 0x8222FA68 starting it once.

Measured in game (MERCS2-DEV): at `e4465aa8` (count every 60 Hz step,
both GPUs) an HMMWV wreck (30.86 m² × 0.2) kept 231 to 279 mesh-fire
particles and a Mi-35 (16.66 m²) up to 133; at `8a17738f` (count once a
1/30 s frame) the HMMWV averages 125 (109 to 148). The Mi-35 was not
measured again. The Alouette III (4.66 m², 0.93 a frame), the patrol boat
(95.58 m² × 0.005, 0.48) and the dinghy (0.16) give none, as the count
truncates density × area each frame. One instance per part effect, no
growth over 60 s; upside-down wrecks keep their flames rising on the body;
particles gone within 1 s of removal.

## Still open

- Mesh counts under 1 a frame truncate to nothing (the Alouette, boats).
  The 360 trace truncates the same way, so the original may show no mesh
  fire there either, or a factor is missing. Not settled; no minimum is
  invented.
- A vehicle wrecked already upside down starts its position-only fire
  upside down and keeps that turn (the slot keeps its start transform).
  Matches the trace; not compared with footage.
- `WheelFlame` sits on nodes with no mesh under them; never seen in a log.
- The mesh count is given off once every 1/30 s (`MESH_FRAME`): the 360
  works it out once a frame, and ran 30 frames a second (inferred).
- An effect with a run time of 0 gives off for its first second only; the
  keep byte past that is inferred (live particles) and not ported. The
  collapse cover dust is such an effect.

- What sets the keep byte; inferred live particles.
- The movement vector the kind 0 start point is pulled back along.
- The helicopter's vtable +100 value and the byte that picks the wash.
- `ParticlesPerSecond` and `VelocityScale`: no reader found.
- Doppler pitch, inside the sound middleware.
- What removal kind 2 does to an effect's live particles; the Beta lets
  them run out (inferred).
- The per-object template swap table 0x83655494: who fills it.
- Where template flag 0x80 (follow the owner's position only) comes from
  in the PC data; until then attached effects take the whole transform.
