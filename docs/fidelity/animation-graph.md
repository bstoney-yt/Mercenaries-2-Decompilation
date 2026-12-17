# Animation graph: how a person's stance and action become a blend of clips

This page maps how the 360 program animates people:

- the per-person animation driver: the table key it builds, when it
  rebuilds, and the "animation complete" message;
- the animation graph: its node kinds, how nodes connect, blends, tracks
  and per-bone partitions;
- the special graphs some table rows ask for (seat idles, drive-bys, and
  others);
- how a full-body row differs from an upper-body row (two layers split
  by bone partitions).

Already in the port, and not repeated here:

- the two animation tables and their columns (`m2-assets`
  `animation_table.rs`);
- the actions the program asks for (`m2-engine` `hero_action.rs`);
- crossfade times (`blend.rs`, 0x8241FCA8);
- the `Driven` column's root motion ([locomotion.md](locomotion.md));
- the aim graph's sweep nodes (`aim_sweep.rs`, `hand_ik.rs`).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01, tag `animgraph-2026-12-01`).

## Summary

- **One driver per person.** `AnimDriver_Update` (0x82420A00) runs each
  animation update. It builds an 8-hash key, finds the stance/action
  table row (`AnimTable_FindRow`, 0x82411638), and rebuilds that
  person's graph only when the row changes. Traced.
- **Graphs are built in code, not loaded.** There is no graph asset.
  Each row's `AnimationHandles` column either names a clip handle, or
  one of five special handles that build a prebuilt sub-graph. Traced.
- **Two layers when the row is not full-body.** `ActionMask` and
  `LocomotionMask` name bone partitions. A `FullBody` row plays one clip
  source. Any other row blends two tracks, each limited to its partition's
  bones. Traced.
- **"Complete" on finish.** When the graph reports it has finished, the
  driver posts the hash of `Complete` (0xB6741F78) for that person on the
  message bus at 0x8323F3C8. Traced.

## The driver (`AnimDriver_Update`, 0x82420A00)

### The key

The key holds the row's lookup columns in the table's order. The driver
fills in:

- **stance and action**, from the person's animation state (+0x3C: +4
  and +8);
- **AimState** = `True` (0x1E5208DD) when the person's flags at +0x3C
  have 0x8000 set and 0x4000 clear;
- **Tandem**, when flag 0x40 is set: 0x2877CDDE, or 0xF623D45B when 0x20
  is also set;
- **Seat and Target**, from the vehicle the person is in and its seat
  (0x8217DA80, 0x8229F2F0, 0x8229F048);
- **PrimaryEquipmentClass and PrimaryEquipmentName** (on-foot table), from
  the weapon's `Equipment` record, +4 and +8 (0x828011C0). Only reload rows
  name a weapon: the `bullpup rifle`, the `shotgun` and the `revolver`,
  upright and crouched;
- **ActionDirection and DamageDirection**, from the person's direction
  record (`*0x83656C38`), when set.

Traced. What the two Tandem hashes name is open.

### When it rebuilds

The graph is rebuilt when:

- there is no graph yet;
- the new row differs from the current one in its `ActionDirection` or
  `DamageDirection`, or in its stance and action;
- the direction record asks for a restart (its +0x23 flag, then
  cleared).

Traced. A row whose stance, action and directions all match keeps the
running graph, even if other columns differ.

### Rebuilding

1. The crossfade time comes from 0x8241FCA8 (`blend.rs`). The direction
   record can override it once (its +0xC, when 0 or more, then reset to
   -1). Traced.
2. The old graph is not faded out itself. Its bones as they stand are
   copied into a snapshot node (0x8280E548, made by 0x8280E408), whose
   track fades from 1 to 0 while the new graph's fades from 0 to 1; the
   old action's and the locomotion's own weights drop to 0 at once.
   Earlier snapshots' tracks fade on at their own rates, all showing the
   latest copy, at most three at once (0x827FC228). A new stance's
   locomotion node comes in the same way over 0.2 s (0x8241F878). Traced.
3. An `AnimationHandles` value of `None` (0x4FF9F863) builds no new
   graph; the person keeps fading what they had. Traced.
4. Otherwise the graph is built by the handle:

| Handle | Builds |
|---|---|
| 0x847AD822 | the seat idle sub-graph, variant 0 (below) |
| 0xE22B6FE7 | the seat idle sub-graph, variant 1 |
| 0x1BEB81AA | the drive-by sub-graph |
| 0x7EB27FFB | a single clip, or a clip source taken from a looked-up record |
| 0xD6FE195E | a four-clip sub-graph chosen by the character's class |
| any other | one clip player for that handle |

   Traced. The rows that use each special handle are in the table:
   0x847AD822 and 0xE22B6FE7 are `InVehicle` `Idle` rows for given seats,
   0x1BEB81AA is `InVehicle` `DriveBy`, and the other two are `Upright`
   rows. From samples (the install's table).
5. A post node (kind 10) goes over the result. For people in one of
   eight stances (by hash: `Upright`, `Crouched`, `Cower`, `Subdued`,
   `Carrying`, `Carried`, b9832ce2 and 42c96259; corrected 2026-12-09,
   the list is of stances, not actions), the post node's +0x34 is set
   to -0.06: the body is lowered 0.06 m, its feet taken down past the
   proxy's 0.05 m keep distance. Traced; ported as
   `blend::stance_drop`.
6. **Layers.** If the row's `ActionMask` is `FullBody` (0x8D3433B6), the
   new graph alone feeds the person. Otherwise a two-track blend is built:
   - the action track, limited to the `ActionMask` partition's bones;
   - the locomotion track, limited to the `LocomotionMask` partition's
     bones (partitions found by hash in a table at `*0x83134538`+0x50).

   The new graph feeds the action track, and the running locomotion
   graph feeds the other. Traced.
7. If the row's `Driven` column is 0x14BD1BBD, the person's body is set to
   be moved by the clip ([locomotion.md](locomotion.md)). Traced.

### Each update

The driver steps the graph with the frame time, asking it to post its
clips' events, and to loop when the row's `Looping` cell is `True`. When
the direction record asks for a time scale on a row whose action is
0xC915BF18, the clip's time is set to that share of its length instead.
When the graph reports it has finished, the driver posts `Complete`.
Traced. The events, the per-bone blend and the listeners for `Complete`
are in [animation-events.md](animation-events.md).

The row's cells, in the table's column order (from samples, with the
offsets the driver reads, Traced): `Stance` +0, `Action` +4, `AimState`
+8, `Tandem` +0xC, `Seat` +0x10, `Target` +0x14, `ActionDirection` +0x18,
`DamageDirection` +0x1C, `AnimationHandles` +0x20, `PartitionMask`
+0x24 (0x7AC501F8 sets a flag; when the graph is about to end, the
driver then calls 0x82427828 once), `Looping` +0x28, `Driven` +0x2C, `ActionMask` +0x30,
`LocomotionMask` +0x34.

## The graph

### Nodes

Every node starts from `AnimNode_Init` (0x827FC0A8), which records its
kind, its owner and its input ports. `AnimNode_Connect` (0x827FC1B8)
plugs a child's output into one of a parent's inputs. Traced.

| Kind | Made by | What it is |
|---|---|---|
| 1 | `AnimRoot_Create` 0x827FCEC0 | a root: one input, the graph's output |
| 2 | `AnimBlend_Create` 0x827FAA70 | a blend of `n` weighted tracks; can carry a name (the aim graph's `AimNodes` and others) |
| 4 | `AnimLooseMovement_Create` 0x8280C7D8 | compound: four clip players into the `LooseMovementNodes` blend, a post node, a kind-9 node, a root |
| 5 | `AnimSamplerBase_Init` 0x8280F0E8 | the clip player's base: time 0, rate 1, weight 1, a play mode (two bits) |
| 6 | `AnimPair_Create` 0x8280FD50 | a node with two inputs |
| 8 | `AnimSpecialUpper_Create` 0x82800A38 | compound for handle 0x7EB27FFB |
| 9 | `AnimNode09_Create` 0x828119B8 | a two-input node with its own state (used by the loose-movement and aim graphs) |
| 10 | `AnimPost_Create` 0x82802780 | the post node over each graph |
| 0xC | `AnimNode0C_Create` 0x82810C10 | a two-input node with two pose buffers (the aim graph and the seat idle graph) |
| 0xE | `AnimSeatIdle_Create` 0x827FDBA0 | compound: seat idles |
| 0xF | `AnimDriveBy_Create` 0x827FD0A8 | compound: drive-by |
| 0x10 | `AnimGroundWater_Create` 0x827FFA70 | compound for handle 0xD6FE195E |
| 0x12 | `AnimSnapshot_Create` 0x8280E408 | a pose copied and held, made by 0x82421C80 |

Traced for the kinds and the connections. What kinds 6, 9 and 0xC
compute is open. Compound nodes share a base (`AnimCompound_Init`,
0x827FDA10).

The clip player (`AnimSampler_Create`, 0x828018B0) takes an animation
handle and a play mode. Every graph built here uses mode 3. Traced. The
handle is turned into a clip through the character table, as
`animation_table.rs` does.

### Blends and tracks

A blend holds its tracks in 0x24-byte slots. `AnimBlend_AddTrack`
(0x827FAC60) adds a track at a weight and returns it, and the track's
output is then connected to the clip or sub-graph it carries. Traced.

A track can limit itself to some bones:

- `AnimTrack_SetPartition` (0x827FA2A8) takes per-bone weights from a
  partition;
- `AnimTrack_SetAllBoneWeights` (0x827FA410) sets one weight for every
  bone.

Each track keeps a per-bone weight array sized to the skeleton. Traced.

### The aim (recovered code, 2026-12-16)

The aim is a layer of sweep clips over the locomotion
([`aim_sweep.rs`](../../crates/m2-engine/src/aim_sweep.rs)). It fades like
everything else:

- on and off over **0.2 s** (0x8280B6E8, 0x8280AE60);
- between its standing and its moving sweeps over **0.3 s** (0x82808018,
  0x82809188, 0x82809B98).

**A raised gun is not a crouch.** The aiming record (0x82287330) holds the
gun's state in the top two bits of +0x3C: 0 down, 2 up. The player control
(0x824333E0) sends it to the mover as message 3. Only the aim button sends
`Crouch` and `Stand`; the trigger raises the gun in whichever stance she is
in. One function (0x828071A8) steps both locomotion nodes, so `Upright`
aims with the same forward and backward legs and the same shuffles as
`Crouched`, each from its own clips (`Upright_Aim_*`, `Crouch_Aim_*`).

| The gun | When |
|---|---|
| goes up | the trigger is held and the gun can fire (0x822836A8) and is not being loaded |
| goes up | the aim button goes down, or she moves while crouched |
| goes down | `TimeForAimState` (`ControllerPlayer`, 2.0 s by default, 0x820C77A4) after it was last sent up, aimed in or not |
| goes down | the sprint is pressed with neither trigger nor aim held |
| goes down | the action's second word in the state table (+0x1D) is not `TRUE` |

Measured in Xenia on Jennifer: 2.0 s after the last shot, and 2.0 s after
the last crouched step with the aim button still held.

Ported as `m2_engine::on_foot::GunUp` for the player. Not traced: the
player controller's +0x154, which keeps the gun up while set.

## The special sub-graphs

### Seat idles (kind 0xE)

Traced for the structure; the meanings are Inferred:

- Three clips (handles 0x299DC9C3, 0xDC2A4F61, 0x77B6E2B1), each
  started at a random time (a random fraction × 0.5 of the clip), feed a
  three-track blend weighted 0, 1, 0. They are not idle variations. The
  step (0x827FEC70, traced 2026-12-10) weights them by the seat
  weapon's pitch-like angle over 35 degrees. It holds all three at the
  point of their length that the gunner's turn from the gun gives,
  across -45 to 45 degrees. It also turns the gunner after the gun, with
  the step clips 0x01A54C41 and 0xE10DBEA4 once the gun is past 40
  degrees, turning at 82.5 degrees a second. See `m2_engine::seat_aim`.
- Two pairs of clips feed two kind-6 difference nodes (the clip from its
  own first frame): 0x32426824 twice, and 0xDB74BCBC twice. Traced
  2026-12-10: both go on additive tracks and loop. The first is a fidget
  that is always on. The second plays while the gun fires
  (`Weapon_StartFire` and `Weapon_StopFire` flag), fading over 0.1 s.
- An eight-track blend combines them: the aim blend whole, the aim
  blend on `UpperBody` (0x79691A2F) for steps, a step clip's
  `LowerBody` track, and the two additive tracks.
- A kind-0xC node finishes the graph.
- Variant 1 differs only in a flag the graph keeps.

### Drive-by (kind 0xF)

Three clips (handles 0xFD5A4121, 0xA4D614A9, 0xACC73255) feed a
three-track blend weighted 0, 1, 0, into a root. When built, it looks up
the person's vehicle and its weapon mount. Traced. The step (0x827FD6F8,
traced 2026-12-10) weights the three by a pitch-like angle over 35
degrees (one end, middle, other end, not left, centre and right) and
holds all three at the point the yaw-like angle gives, across -45 to 45
degrees. The angles are the seat record's +0x18/+0x24, or the seat's
controller weapon's. See `m2_engine::seat_aim`, which also lists what
is still open.

### Handle 0xD6FE195E (kind 0x10)

The character's class (0x82171AC0) picks one of two sets of four clips:

- class 0, 4 or 5: one set;
- any other class: the other set.

The four clips feed a four-track blend weighted 0, 0.75, 0, 1, the last
two through a kind-6 node, into a root. The strings `Ground` and `Water`
sit beside this code. Traced 2026-12-10: the stance and action table
gives the handle to the `Grapple` action, so this is the grapple's aim.
Its step (`AnimNodeA_Update` 0x82800308) runs while the person's grapple
record is on. It aims along the line between the record's +0x34 and
+0x54 transforms:

- two angles against the +0x34 transform's x and z axes give one number
  that holds all three clips at a point of their length and another
  that mixes them;
- both follow their targets at 12 per second;
- the fourth clip is an additive difference at weight 0.75.

The physics proxy's ground state picks the clip set and swaps the two
numbers; on the line she is in the air, so set B plays. The two
transforms are two of her own physics bodies, chosen in vector code; the
port measures from her chest to the hook (Inferred). See
`m2_engine::grapple_aim` and `m2-alpha` `grapple.rs`.

## Port today

| What | 360 | Port |
|---|---|---|
| Table lookup | 8-hash key, rebuild on row change | rows looked up (`animation_table.rs`) |
| Crossfade time | 0x8241FCA8 | ported (`blend.rs`) |
| Graph | nodes, blends, tracks, partitions | each gait's own weight, and actions over a snapshot of the pose on screen (`anim.rs`) |
| Upper/lower body layers | two tracks by `ActionMask` and `LocomotionMask`, summed per bone ([animation-events.md](animation-events.md)) | the per-bone sum (`m2_engine::partition`); `UpperBody` over `LowerBody` for the aim, switch, throw and reload; the bash by its row's masks (`action_masks`). Not yet read per row for the rest, nor the seven `UpperBody` over 0x7467CD6E rows (unnamed actions the port does not play) |
| Special handles | five sub-graphs | the seat idle played for gunners (`seat_aim.rs`, `hijack.rs`): aim blend, steps on the legs, fidget and firing layers; the drive-by's math only (no clips in the data); the rest missing |
| "Complete" message | posted when the graph finishes; heard by Lua, the ladder and vehicle entry | Lua `HumanActionComplete` in `m2-game` `events.rs` |
| Clip events | one queue, seven readers ([animation-events.md](animation-events.md)) | partial |

## Port checklist

1. Build the key as above, and rebuild only when the stance, action or
   directions change (or a restart is asked).
2. Fade a copy of the pose on screen out over the crossfade time (done);
   `None` keeps the old graph.
3. Layer non-full-body rows: action track (`ActionMask` bones) over
   locomotion track (`LocomotionMask` bones).
4. Partitions: per-bone weights from the partition table.
5. Special handles: the seat idle (three random-start idles, 0/1/0),
   drive-by (three clips, 0/1/0) and the 0xD6FE195E graph.
6. Post `Complete` for the person when the graph finishes.
7. The -0.06 post offset for the eight listed actions.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x82420A00 | `AnimDriver_Update` | Key, row, rebuild, step, Complete |
| 0x82411638 | `AnimTable_FindRow` | Row for an 8-hash key |
| 0x827FC0A8 | `AnimNode_Init` | Node base |
| 0x827FC1B8 | `AnimNode_Connect` | Child output to parent input |
| 0x827FDA10 | `AnimCompound_Init` | Compound node base |
| 0x827FCEC0 | `AnimRoot_Create` | Kind 1 |
| 0x827FAA70 | `AnimBlend_Create` | Kind 2 |
| 0x827FAC60 | `AnimBlend_AddTrack` | Track at a weight |
| 0x827FA2A8 | `AnimTrack_SetPartition` | Bones from a partition |
| 0x827FA410 | `AnimTrack_SetAllBoneWeights` | One weight for all bones |
| 0x8280F0E8 | `AnimSamplerBase_Init` | Kind 5 base |
| 0x828018B0 | `AnimSampler_Create` | Clip player |
| 0x8280FD50 | `AnimPair_Create` | Kind 6 |
| 0x82802780 | `AnimPost_Create` | Kind 10 |
| 0x8280E408 | `AnimSnapshot_Create` | Kind 0x12 |
| 0x8280E548 | `AnimSnapshot_Capture` | Copies the person's bones into it |
| 0x827FC228 | `AnimSnapshot_Full` | Whether three fades show it already |
| 0x82421C80 | `AnimDriver_Transition` | The snapshot and its fade |
| 0x827F9C28 | `AnimBlend_Evaluate` | Sums the tracks by weight, per bone |
| 0x827FA620 | `AnimTrack_FadeIn` | Weight up from where it is |
| 0x827FA6F0 | `AnimTrack_FadeOut` | Weight down from where it is |
| 0x82810C10 | `AnimNode0C_Create` | Kind 0xC |
| 0x828119B8 | `AnimNode09_Create` | Kind 9 |
| 0x827FDBA0 | `AnimSeatIdle_Create` | Kind 0xE |
| 0x827FD0A8 | `AnimDriveBy_Create` | Kind 0xF |
| 0x82800A38 | `AnimSpecialUpper_Create` | Kind 8 |
| 0x827FFA70 | `AnimGroundWater_Create` | Kind 0x10 |
| 0x8280C7D8 | `AnimLooseMovement_Create` | Kind 4 |

## Still open

- What node kinds 6, 9 and 0xC compute, and the play modes.
- The names behind the special handles, the Tandem hashes and the eight
  offset actions.
- How the locomotion track's own graph is built (0x8241F878, 0x82802B10;
  partly in `aim_sweep.rs`).
- (Answered in [animation-events.md](animation-events.md): the
  listeners for `Complete`, the blend math and the partitions.)
