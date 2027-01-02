# Visual effects: particles, decals and camera shake

This page maps how the 360 engine starts, keeps and ends its particle
effects, how it places decals, and how it shakes the camera. It also
says which screen effects are not the engine's. Emitters, attachment and
an effect's life are in [particles.md](particles.md).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `vfx-2026-12-02`).

## Already in the port

| What | 360 | Port |
|---|---|---|
| Effect format, atlas, template link (`RedEffectComponent` `Name`) | samples | `m2-engine` `particles.rs` |
| Effect start, its run time `Duration ± DurationVar` | 0x821D7B10, 0x821DA9D8 | `particles.rs` |
| Emitter shapes, particle spread, forces, sprite size | 0x821DA518, 0x821DA650, 0x821DA768, 0x821D7880, 0x821E3F38 | `particles.rs` |
| One-shot effect at a point, template effects | 0x821DD438, 0x82409B38, 0x8222FA68 | `particles.rs`, `combat.rs` |
| Atmosphere screen overlays (`ScreenEffect0..6`) | schema 0x823F6088 | `atmosphere.rs` |
| Pad rumble | 0x8226EB18, 0x8226F070 | `pad.rs` |
| Melee hit shakes 0.15 and 0.12 | 0x820BB49C, 0x820F9944 | `melee.rs` |

## Particle effects

**The pool.** Live effects sit in one table of 0x810-byte slots from
0x8327C7A0. Free slots are a linked list (head 0x82B7CFDC). Live ones are
another (head 0x82B7CFD8), and new ones wait on a third (0x82B7CFE0).
Traced. Inferred: 768 slots. A second table of 0x20-byte records indexed
by the same slot starts at 0x833FF7A0, which is 768 × 0x810 bytes after
the first.

**Starting one** (0x821D7B10, already cited for its run time). When no
slot is free the effect is simply not started. A counter of misses
(0x8380EC40) goes up to 10. Traced. The new effect takes its owner's
position and the owner's draw order byte (the component's +0x34). Each
frame, `Effects_InsertPendingSorted` (0x821DD5B0) moves the waiting
effects into the live list in order of that byte. Traced.

**From a component** (`RedEffect_OnActivate` 0x82404258). When an object
with a `RedEffectComponent` becomes active and has no effect yet, the
effect is started and recorded on the object (`RtVFX`, table 0x83657530).
If the component has a timed run (its +0x18 set) whose `Duration` is 0 or
less, the object is handed to the removal queue (0x8357F9B8) at once.
Traced.

**Ending** (`Effect_Release` 0x821D8BF0). The slot goes back to the free
list and the live count (0x83133E74) drops. The owner's `RtVFX` record is
cleared. If the owner has an `RtRedEffect` record (table 0x836574E4), the
owner is handed to the removal queue with kind 2. Traced. Inferred: an
object that exists only to show an effect is deleted when the effect
ends.

**Each frame** (`Effects_FrameStep` 0x821DB500, from the game loop
0x8221E340):

- Effects flagged finished are released. Traced.
- Then one effect per frame, in turn, is checked. It must belong to an
  owner whose object is in hibernation state 8 (see
  [hibernation.md](hibernation.md)), and its box must be at least 1 m
  on each side. If so, a physics proxy (0x8218DE80) is built for its box
  and recorded on the owner (0x836571BC). Traced. Inferred: lingering
  effects such as fires get a body once their object sleeps.

**Speed-gated effects** (`Effects_RangeGatedStep` 0x82257B70). Vehicles'
spray and wakes: the `EffectVelocityControl` records (table 0x83658698,
count 0x836586B0). Each is on only while its owner's squared velocity
(its physics' +0x4C) lies between the record's two squared speeds and
more than 0.1 of the owner is in the water (its main body's +0x50, kept
by the water action 0x821A7608, or for a boat copied from its action's
+0x154 by 0x82188560). Inside, the effect is started if missing and its
strength (+0xC) is set to 1. Outside, the strength is set to 0.
`ShowOnlyInWater` is not read here. Traced. Corrected (2026-12-17): these
notes had the camera's distance for the velocity. Ported:
`m2_engine::water_effects`.
The same function starts the water splash effect (kind 0x5DA4C94E,
`Water`) for objects posted to queue 0x83236258. Traced.

**Budgets.** Only a few effects check how many slots are free. Traced:

- Impact effects (`Effects_ImpactQueues` 0x82396228, from the impact
  queue 0x83175048) start only for an impact of strength 5 or more, or
  a water hit. On a ragdoll body the point is moved onto the body.
- Collision effects (queue 0x8320C6F0) start only for strength 20 or
  more, and only while at least 3 slots are free.
- `Effect_SpawnByKindIfFree` (0x82209E48) starts one of three kinds
  (0x9FF3CC1A, 0xB3F07C5A, 0xCCF36BD2) only while a slot is free.

Particles have their own caps: at most 2,000 a frame from one emitter
and 15,000 live in all (see [particles.md](particles.md)).

`Effect_SpawnAmbientSides` (0x821DA8A8) is the `Graphics.Effect.AmbientSides`
native's helper. It starts an effect at a world corner from a table
(stride 0xE80), sets its kind to 3 and stores two scales. Traced.

## Decals

Decals are cut from the struck object's own triangles. Who asks for a
round's mark, which table it is looked up in, and what the port does:
[gaps/bullet-marks.md](gaps/bullet-marks.md). Traced:

- `Decal_Project` (0x821E59A8) builds a box from the hit point and
  normal. It gives up if the hit object has a `DisableDecals` component
  (table 0x83655974). It then reads the per-part `DisableDecal`,
  `Disable3DDecal`, `DisableImpact` and `Strict` flags (schemas 0x823F70E8,
  0x823F71E0; tables 0x83655A0C, 0x83655A88).
- The decal's kind sets its depth and list:

  | Kind | Hash | Depth | List |
  |---|---|---|---|
  | unknown | 0x9620FEB7 | 0.9, then treated as `Rocket` | large |
  | `Rocket` | 0x5434C7ED | 3.0 | large |
  | `Explosion` | 0x16930AFE | 3.0 | large |
  | `RocketLarge` | 0xB7F083AA | 3.0 | large |
  | `ExplosionLarge` | 0xDC0A895F | 3.0 | large |
  | any other | | gathers within 0.2 m, half-box 0.16 m | small |

- Small decals (bullet marks) are limited to 2 a frame (counter
  0x82C2A5C0).
- From the struck model at most 500 triangles are gathered (0x821E7CB0).
  A `TerrainObject` goes through `Decal_ClipToPart` (0x821E4F40) instead,
  whose one triangle has its three corners in one place (0x821E8608), so
  nothing is seen on the terrain.
- `Decal_Build` (0x821E9668) stores the projection: the box's normal,
  and depth × 4.
- The decal store is at 0x82C2A56C. Its two lists are 0x82C2A598 (large)
  and 0x82C2A580 (small).
- `Decals_Init` (0x821E6958) loads the `PgDecal` shaders. It makes one
  vertex buffer of 0x25800 bytes, with 28-byte vertices.
- `Decals_FrameReset` (0x821E7A30) re-uploads both lists each frame and
  empties the buffer (`Decal_Upload` 0x821EA6B8).

Explosions (`Explosion_GroundMarks` 0x82292AE8, from 0x82292E30). The
blast probes straight down (0.05 m ray):

- If it is high above what it hit, the explosion's own decal kind (+0x2C)
  is cut into that object.
- If it is near the ground (height under its size), three ground marks
  are laid (0x821D2E60) when the option at 0x82B7C96E is on. With
  k = 1 − min(1, 0.25 × height ÷ size), they are: 0.4 for 10 s at
  8k m, 0.2 for 5 s at 6k m, and 0.1 for 2.5 s at 4k m. Inferred: these
  are scorch and dust rings.
- Its template's water effect is also placed.

Traced, except where marked Inferred.

**Tyre marks.** Only Havok's own `hkpTyremarksInfo` class names exist,
in the middleware's reflection tables. No game code was found reading
them. Open.

## Camera shake

**Sources.** Three things post a shake to the camera queue (0x831BAAE0):

- the `CameraShake` component (`CameraShake_OnActivate` 0x823FA8A0, stop
  in 0x823FA9F0);
- `Camera.Shake` (0x82316E20) and the native 0x82231DF0;
- weapon fire and hits (0x8222E218, 0x8228B5F0).

Traced. The component's schema (0x823F0E08) has `Type`
(`CameraShakeTypeEnum`), `Amplitude` (default 1), `Duration` (default 5)
and `Dormant`. A dormant component posts nothing. Types 1 to 5 map to
hashes, any other to 0x59D36EFD. Types 3 and other also carry the
object, so the shake follows it. Traced.

**The camera's reply** (`Camera_OnShakeEvent` 0x824BE280). Shakes are
ignored when the option at 0x82B7C922 is off. Traced:

| Hash | Name | What it does |
|---|---|---|
| 0x206D784D | `ShakeCameraMedium` (type 1) | a kick, then a 1 s shake |
| 0xCF067508 | `ShakeCameraMediumRandom` (type 4) | the same, flagged random |
| 0xB873D37F, 0x381FF87E | types 2 and 5 | a kick on both banks, then a 1 s shake |
| 0x59D36EFD, 0xDD4D4018 | default, type 3 | a timed shake of the record's `Duration`, following its object |
| 0xE140E01D | stop | removes the shakes that follow that object |
| 0xDB4B1D8C, 0xEC12EB61 | weapon | a kick of amplitude × the camera's scale × 0.2 |
| 0xD2E200D7 | recoil | camera mode 4 only: random yaw (rand − 0.5) × amp × 0.3, pitch −amp |

**Kicks** (`CameraShake_Impulse` 0x824B8CC8). The strength is amplitude ×
max(0, min(1, (50 − distance) × 0.02)), so it fades to nothing at 50 m.
Its signs come from where the source lies against the camera's axes. It
pushes the camera's springs. With a flag it also pushes the position
springs, 7.5 times as hard. Traced.

**Timed shakes** (`CameraShake_Add` 0x824B8A80). Traced:

- A camera holds at most 16 shakes of 0x38 bytes each. When full, one is
  dropped: the farthest if it is over about 300 m away (squared 90,060),
  else the one nearest its end.
- Each shake starts after a delay of distance ÷ 340 s (0.0029411765 per
  metre). Inferred: the speed of sound.
- Its rumble fade is min(0.9, 0.275 × duration).

**Each frame** (`CameraShake_Step` 0x824B8FA8, per shake
`CameraShake_EntryStep` 0x824B86D8). Traced:

- Arrival: e = 1 − (1 − a)², where a = min(1, age ÷ delay).
- Shake: amp ÷ (1 + 0.0625 × max(0, d − 16)) × (1 − t ÷ duration) × e.
- Rumble, within 100 m only: f = min(1, exp(−2 t ÷ fade)). Then
  0.8 × f × e ÷ (1 + 0.3 × max(0, d − 10)), and
  0.7 × f × e ÷ (1 + 0.5 × max(0, d − 10)).
- A shake ends when both its time and its fade are over.
- The largest of each value drives random kicks of (rand − 0.5) × value ×
  dt × 20 on the springs. Each spring decays by 7 × dt a step and
  wobbles by ±0.1 of itself (0x824B85E8).
- The camera's turn is the springs' sum × its scale (camera +0x394),
  held to ±0.1 rad on each axis. Its offset is held to ±0.25 m.

The `HumanCamera` schema (0x823F0EE0) has `CameraShakeScale` and
`AimDisruptScale` (both default 1) per held item. Traced. The `Shake`
schema (0x823F2318, default 0.5, table 0x83651F70) belongs to a table
read by the body code (0x821831B0). Open: what it shakes.

## Screen effects

- **Damage view.** No engine string or code for a red edge, blood or
  flash on damage was found. The engine sends `GuiPlayerReceiveDamage`
  to the HUD's Flash movie (see [hud.md](hud.md)). Inferred: the hurt
  view is the HUD movie's.
- **Explosion flash.** No screen flash code was found. Inferred: the
  flash is the fireball effect's own light (added sprites).
- **Shake.** See above.
- **Post effects.** The renderer has blur and motion blur passes
  (`PgBlurHFP`, `MotionBlurVelocityScale`), and the atmosphere overlays
  are already ported. Not traced here.

## Port checklist

1. **Particles:**
   - cap live effects at 768 and skip new ones when full;
   - sort them by the template's draw order byte;
   - release finished effects each frame, and remove an effect-only
     object when its effect ends;
   - start impact effects only at strength 5 or more, and collision
     effects only at 20 or more with 3 slots free;
   - range-gate the listed effects by squared camera distance.
2. **Decals**: rounds' marks are ported
   ([gaps/bullet-marks.md](gaps/bullet-marks.md)); a blast's are not.
3. **Camera shake:** replace the port's invented support shake with:
   - kicks that fade to nothing at 50 m;
   - up to 16 timed shakes, starting after distance ÷ 340 s, with the
     arrival ease, distance falloffs and time fades above;
   - springs that decay at 7 a second, turning at most ±0.1 rad, scaled
     by the held item's `CameraShakeScale`.
4. **Damage view and flashes:** leave to the HUD movie and the effects.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x821D8BF0 | `Effect_Release` | Free a slot, clear the owner, maybe remove it |
| 0x821DB500 | `Effects_FrameStep` | Release finished; one proxy check a frame |
| 0x821D8B40 | `Effects_Shutdown` | Release all and free buffers |
| 0x821D8698 | `Effects_ReleaseAll` | Release all |
| 0x821DD5B0 | `Effects_InsertPendingSorted` | New effects into the live list by order |
| 0x82404258 | `RedEffect_OnActivate` | Start the component's effect |
| 0x823A4790 | `CompRead_RedEffectComponent` | Read the record |
| 0x82257B70 | `Effects_RangeGatedStep` | Vehicles' spray by speed in water; water splashes |
| 0x82396228 | `Effects_ImpactQueues` | Impact and collision effects, with budgets |
| 0x82209E48 | `Effect_SpawnByKindIfFree` | One of three effects if a slot is free |
| 0x821DA8A8 | `Effect_SpawnAmbientSides` | Ambient side effects |
| 0x821E59A8 | `Decal_Project` | Decal box, kind, flags |
| 0x821E4F40 | `Decal_ClipToPart` | Triangles of one part |
| 0x821E9668 | `Decal_Build` | Decal projection |
| 0x821EA6B8 | `Decal_Upload` | Vertices to the buffer |
| 0x821E7A30 | `Decals_FrameReset` | Per-frame upload and reset |
| 0x821E6958 | `Decals_Init` | Shaders and buffer |
| 0x821EA570, 0x821EA5C8 | `DecalShader_BindNormal`, `DecalShader_BindParams` | Shader constants |
| 0x82292AE8 | `Explosion_GroundMarks` | Explosion decal or ground marks |
| 0x823BE660, 0x823BE818 | `CompTable_DisableDecals`, `CompTable_Disable3DDecals` | Tables |
| 0x823F70E8, 0x823F71E0 | `Schema_DisableDecal`, `Schema_DisableDecal3D` | Per-part flags |
| 0x822178F8 | `Assets_RegisterTypes` | Asset types incl. `decaltable` |
| 0x823F0E08 | `Schema_CameraShake` | `Type`, `Amplitude`, `Duration`, `Dormant` |
| 0x823A2390 | `CompRead_CameraShake` | Read the record |
| 0x823FA8A0, 0x823FA9F0 | `CameraShake_OnActivate`, `CameraShake_OnDeactivate` | Post and stop |
| 0x82231DF0 | `Native_ShakeCamera` | Script shake |
| 0x824BE280 | `Camera_OnShakeEvent` | The camera's reply |
| 0x824B8CC8 | `CameraShake_Impulse` | Kick within 50 m |
| 0x824B8F38, 0x824B8A80 | `CameraShake_AddAt`, `CameraShake_Add` | Timed shake, 16 at most |
| 0x824B8988 | `CameraShake_RemoveForObject` | Stop |
| 0x824B86D8 | `CameraShake_EntryStep` | One shake's values |
| 0x824B8FA8 | `CameraShake_Step` | Springs, limits |
| 0x824B85E8 | `CameraSpring_StepDecay` | Spring decay and wobble |
| 0x823F0EE0 | `Schema_HumanCamera` | `CameraShakeScale`, `AimDisruptScale` |
| 0x823F2318 | `Schema_Shake` | `Shake` (0.5) |

## Still open

- The slot count is inferred from the layout; the table's set-up was not
  found.
- Decal kind 0x9620FEB7, and shake types 2, 3 and 5's names.
- Whether the game draws tyre marks at all.
- What the `Shake` record (0.5) shakes.
