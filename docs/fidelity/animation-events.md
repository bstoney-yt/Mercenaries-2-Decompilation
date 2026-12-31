# Animation events, layering and "Complete"

This page finishes the map of the 360's character animation started in
[animation-graph.md](animation-graph.md). It covers:

- **clip events**: how a playing clip's timed events reach the rest of
  the game, every reader, and what each of the 30 event names in the
  install's clips does;
- **layering**: how a blend mixes its tracks bone by bone, the five
  bone partitions, and how a non-full-body row lays the action over the
  locomotion;
- **"Complete"**: who listens for the driver's end-of-action message;
- what the port already has, and a port checklist.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the
project's Ghidra names (tag `anim-2026-12-02` for the new ones). Event
and category names are confirmed by hashing them with the engine's name
hash against the constants in the code.

## Summary

- **Events go through one queue.** Each step, a clip player collects the
  clip's events whose time it passed and posts each one as
  {person, category, name} on a 256-entry queue at 0x83209A20. Seven
  readers take what they want from it. Traced.
- **The driver asks for events on every graph.** The animation driver
  steps a person's graph with "post events" on, and "loop" on when the
  row says so. Traced.
- **Most events have no category.** Of 3,903 clips that fit the hero's
  skeleton, the events use the categories `sound`, `vo`,
  `sound_surface`, `camera`, `sound_weapon` and `magazineA`; the rest
  have none and are matched by name. From samples.
- **Blends add bone by bone and normalise.** A bone in no track's
  partition falls back to the skeleton's reference pose. Additive
  tracks are applied after. Traced.
- **"Complete" is heard by Lua and two controllers**: the script event
  `HumanActionComplete`, the ladder controller and vehicle entry.
  Traced.

## Clip events

### The event record

Each clip carries its events (the `evnt` section, parsed by
`m2-assets` `animation.rs`). In memory an event is 12 bytes: the time in
seconds, the category's name hash, and the event name's hash. Traced
(the loader, see [animation-graph.md](animation-graph.md)).

### Collecting (`Anim_CollectEvents`, 0x8240EE60)

Given the clip time `t` before the step and the step `d` (frame time ×
rate), it returns at most 16 events. Traced:

1. A looping clip whose step is a whole clip length or more returns its
   first events up to the limit (every event once).
2. Otherwise `t` is wrapped into the clip, and an event fires when
   `t <= time < t + d`.
3. A looping clip whose window runs past the end also fires the events
   with `time < t + d - length` (the start of the next lap).

So an event at exactly the step's start fires, one at its end waits for
the next step. A clip that does not loop fires nothing past its end.

### Posting (`AnimSampler_Advance`, 0x8280F398)

The clip player's step takes flags. Traced:

- **flag 2**: collect the events over the step and post each one as
  {target, category, name} with `AnimEventQueue_Post` (0x824102A0);
- **flag 1**: loop. Without it, the time stops at the clip's length
  and the player marks itself ended (+0x40 bit 0x20); with it, the time
  wraps and the ended bit is still set on each wrap.

The target is the person whose graph is playing. A second, standalone
clip player (`AnimPlayer_StepWithEvents`, 0x8240F0E0) posts its own
clip's events the same way for its own target. Traced; what owns that
player is Open.

### The driver's flags

`AnimDriver_Update` (0x82420A00) steps the person's graph with flags 2,
or 3 when the current row's `Looping` cell (+0x28) is `True`
(0x1E5208DD). So every person's clips post events. Traced; the column's
name is from the table (from samples).

### The queue (0x83209A20)

`AnimEventQueue_Post` keeps up to 256 events (more are dropped until
the next clear). Each event gets one bit per subscribed reader;
`AnimEventQueue_Read` (0x8222BAC0) hands a reader the events with its bit
set and clears it. The queue empties once every reader has read. Traced.

### The readers

| Reader | Takes | Does |
|---|---|---|
| `Player_RideUpdate` 0x8242C1A8 | every event | Hands it to the target's own animation driver (store 0x83657C14, handler 0x82420208): `jump`, `opendoor`, `closedoor`. |
| `WeaponUser_Update` 0x82282530 | every event, 128 at a time | `WeaponUser_OnMessage` (0x82280930), by name (below). |
| `Game_FrameUpdate` 0x8221E340 | names `meleebash`, `MeleeBashLow` | `Melee_OnBashEvent` (0x8222B1A0): the bash lands, high or low ([`melee.rs`](../../crates/m2-engine/src/melee.rs)). |
| `SoundEvt_Update` 0x8235EFA0 | categories `sound`, `sound_surface`, `sound_weapon`, `sound_chatter` | `SoundEvt_OnItemMessage` (0x8235DBA0), below. |
| `Vo_ReadQueues` 0x82277D98 | category `vo` | Queues the line named by the event for the target (`Vo_AddLine` 0x82277B38, at most 32 waiting). |
| `CameraMgr_Update` 0x824BB8E8 | category `camera` | Passes it to each player's camera (its message slot +0x14). |
| `EvMgr_Update` (channel 11) | every event, 170 at a time | The Lua `AnimationEvent` script event ([script-events.md](script-events.md)). |

Traced. The magazine and bone effects of the `magazineA` category go
through the weapon handler. No reader starts an effect: 0x82230030,
once labelled `AnimEvent_SpawnEffect`, is the model state machine's
`CreateObject` verb (0xC6E8AFA8, entered into the verb map 0x83567F88
by 0x8222E480; [particles.md](particles.md)), not a clip event's.

### Sound events (`SoundEvt_OnItemMessage`, 0x8235DBA0)

By category. Traced:

- **`sound`**: plays the event's name from the target's own sound set.
- **`sound_surface`**: the target's sound set, and the material under
  it (from its body, or a ground probe 0x8235E600 when the body has
  none); how much of the person is under water goes with it.
  Footsteps, landings, scuffs and slides use this.
- **`sound_weapon`**: the target's set and its primary weapon's set
  (reloads, stowing, exertions).
- **`sound_chatter`**: goes to the chatter system (0x82253960) instead.

The first three post the sound system an event (handle 0x4DFAB0F8,
start) naming the target, its sound set (its `SoundEffect`, the
wildcard for none), the event's name as the event handle, and a
parameter: the wildcard for `sound`, the ground's material for
`sound_surface`, the primary weapon's set for `sound_weapon`; the
a value goes with a surface one, under the name 0x4DFAB0F8 (the others
send 0). It is read at +0x50 of the first body of the person's physics
actor, where the water action (0x821A7608) keeps the share of the body
under water: 0 on dry ground. The footstep cues' volume curves read it
(41 mixed cues of bank b796ae64: dry tracks that fade out with the
water and wet ones, silent at 0, that fade in). The drain looks the
cue up in the `Sounds` table by those three keys (`SoundTable_FindCue`,
[audio.md](audio.md)) and the cue's own record gives its level and
reach. Traced.

Ported (`m2_engine::sound_table`, `scene::cue_param`): over the
install's on-foot clips, 804 of the 867 sound event uses find a cue
for a hero on dirt holding a rifle (footsteps 490 of 547); the alpha's
old lookup by name in the foley bank found at most 188 and no
footsteps. The rest have no row (a bare `sound` category on footsteps
asks with no ground, `fol_handCLap`, `surface`,
`wpn_covertpistol_fire_npc`) and are silent, as on the 360. Inferred:
the triangle's surface word stands for the material (the footstep rows'
parameters hash as those words); that a person's box runs from the feet to their full height. A
soldier's `sound_weapon` events ask with his gun template's set (a
soldier handed no gun, whose stand-in rifle has no template here, asks
with the wildcard).

One clip spells its category `sound_suface`; no reader knows it, so on
the 360 that event plays nothing. From samples and Traced.

### Event names and what they do

Uses are counted per clip in the install (one clip counts once per
name), over the 3,903 clips that fit the hero's skeleton. From samples;
the handlers are Traced.

| Category / name | Clips | Handled by | Effect |
|---|---|---|---|
| — / `opendoor`, `closedoor` | 232, 225 | the person's driver | Door message to the vehicle (`vehicle_door.rs`). |
| — / `CinematicStart`, `CinematicEnd` | 210 each | Lua `AnimationEvent` | Scripts wait on them. |
| — / `releasegrenade` | 42 | weapon handler | Fires (throws) the held weapon. |
| — / `destroyexplosiveprop` | 42 | none | Does nothing: its hash (0xA22FBEA5) is built nowhere in the 360 program (the same search finds `createexplosiveprop`'s one use in the weapon handler) and no script in `vz.wad` names it. The item in hand goes with the throw instead. |
| — / `reloadweapon` | 34 | weapon handler | The reload finishes (0x822853F8). |
| — / `createexplosiveprop` | 23 | weapon handler | `Thrown_SpawnInHand`: the thrown weapon's template appears on her hand's attach point (left 0xFA761573 when its `bCook` bit 0x40 is set, else right 0xF450ED0D) and is the object the throw lets go. Ported: drawn there until thrown (`combat::HeldItem`). The grab clips have it 0.01 s in, so a clip laid over the upper body plays from its very start. |
| — / `weaponcreatemag`, `weapondestroymag` | 18 each | weapon handler → `Weapon_OnAnimEvent` | The gun's new magazine goes to the left hand and back ([kit.md](kit.md)). |
| — / `stowweaponright`, `stowweaponleft` | 14 each | weapon handler | Stow (0x8228E250). It empties her hands, and the take-up starts there, not at the clip's end (Xenia: a 0.50 s stow with its event at 0.33 s lasts 0.33 s). |
| — / `equipweaponright`, `equipweaponleft` | 14 each | weapon handler | `Inventory_ResetPrimary`. |
| — / `meleebash`, `MeleeBashLow` | 12 each | game loop | The bash hits (high, low). |
| — / `jump` | 9 | the person's driver | Posts kind 4 on bus 0x83238F90. |
| — / `fireweapon` | 9 | weapon handler | Fires the held weapon. |
| — / `PickupWeapon` | 4 | weapon handler | Takes the pending pickup (+0x18) into the inventory. |
| — / `weaponshowprimary`, `weaponhideprimary` | 1 each | weapon handler | Shows or hides the primary weapon (0x8227F508). |
| — / `launchflare` | 1 | weapon handler | For a weapon of one firing kind (+0x26 bits 0x30 = 0x20): fires it and finishes its reload. |
| — / `sound`, `createexplosiveprop3` | 1 each | none | No handler: `createexplosiveprop3`'s hash (0xF33BAB78) is built nowhere in the program; a bare `sound` with no category reaches no sound reader. |
| `magazineA` / `weaponshowmag`, `weaponejectmag` | 18, 13 | weapon handler → `Weapon_OnAnimEvent` | Show or throw out the magazine. |
| — / `weaponhidemag` | 0 | weapon handler | Hide the magazine (handled, unused here). |
| `sound` / (123 names) | 3,301 | sound | The target's sound set. |
| `vo` / (415 names) | 674 | VO | A voice line for the target. |
| `sound_surface` / (15 names) | 546 | sound | Footsteps by ground material. |
| `camera` / `CameraA`, `CameraB` | 68, 65 | cameras | Cutscene camera cuts. |
| `sound_weapon` / (4 names) | 87 | sound | Weapon sounds. |

The weapon handler also passes whether the category is 0x11B687AA
(name open) to `Weapon_OnAnimEvent`. Traced.

## Layering

### A blend's output (`AnimBlend_Evaluate`, 0x827F9C28)

A blend has up to n tracks; each has a weight, a mode and an optional
per-bone weight array. Traced:

1. If the blend has one chosen track (+0x6E below 0x80), it passes that
   track's pose through unchanged.
2. Otherwise, for each **normal** track (mode 0) with weight above
   0.0001, every bone whose weight × the track's bone weight is above
   0.0001 adds that share of the track's bone transform to a running
   sum, and the share to the bone's total.
3. Each bone is then divided by its total. A bone whose total is 0.0001
   or less takes the skeleton's **reference pose**.
4. Then each **additive** track (mode 1 or 2) with weight above 0.0001
   is laid on top, bone by bone, at weight × bone weight: mode 1 and
   mode 2 build the delta two different ways (0x82193E78, 0x82193400),
   and the bone moves toward bone × delta by that share (0x82276230).

So two full-weight tracks that share a bone average it; a bone in only
one track takes it whole.

### Partitions

`AnimPartition_Find` (0x82412CE0) maps a partition hash to a static list
of {bone name hash, weight}; bones not listed get 0. Traced; values from
the program's data:

| Hash | Name | Bones | Weights |
|---|---|---|---|
| 0x8D3433B6 | `FullBody` | (no list: the driver gives every bone 1) | 1 |
| 0x79691A2F | `UpperBody` | 48: spine, neck, head, arms, hands, fingers | all 1 |
| 0xDB9C23DC | `LowerBody` | 10: pelvis, hips, thighs, calves, feet, toes | all 1 |
| 0x2CA54698 | (name open) | the same 48 as `UpperBody` | all 1 |
| 0x897F6A17 | (name open) | those 48 and the hips | spine 0x5CA49BD8 and 0x66A26CFF at 0.5, the rest 1 |
| 0x7467CD6E | (name open) | 22: eleven upper-body bones (spine, neck, shoulders) and the lower body with one more bone (0xA840AC45) | 2.2, 2.4 and 2.0 on the three spine bones; 0.6, 0.3 and 0.3 on three more; the rest 1 |

The `LowerBody` list and the 0x2CA54698 list are the ones `aim_sweep.rs`
already holds as `LOWER_BODY` and `UPPER_BODY`; `UpperBody` has the same
bones. Weights above 1 in 0x7467CD6E make sense only as relative shares
in a normalised sum (Inferred).

In the install's stance and action table (1,019 rows; from samples):

- `ActionMask` is `FullBody` in 964 rows and `UpperBody` in 55;
- `LocomotionMask` is `None` in 964, `LowerBody` in 48 and 0x7467CD6E
  in 7;
- `Looping` is `True` in 195 rows, `False` in 31 and any (`*`) in 793,
  so most rows do not loop;
- 0x2CA54698 and 0x897F6A17 appear in no row (the aim graph uses
  0x2CA54698).

### The action over the locomotion

When a row is not `FullBody`, the driver builds a two-track blend, both
tracks at weight 1. Traced:

- the **action track** takes the row's `ActionMask` partition (cell
  +0x30);
- the **locomotion track** takes the row's `LocomotionMask` partition
  (cell +0x34);
- on the locomotion track, the skeleton's root (0xCBC1EB51) is set to 0
  when the row is driven (`AnimDriver_IsDriven`: `Driven` is `True` or
  0x14BD1BBD), else 1.

With step 3 above, a bone in both partitions averages the two, a bone in
one takes that one, and a bone in neither takes the reference pose. For
a `FullBody` row the single track's bones are all set to 1. Traced.

## "Complete"

The driver posts `Complete` (0xB6741F78) for the person on bus 0x8323F3C8
when the graph reports it has finished (an action clip that does not
loop reaches its end). Listeners, Traced:

- the Lua script event `HumanActionComplete` (channel 13; its match
  test at 0x82357240 compares the person);
- `Ladder_Update` (0x824313F8): moves the climb stage on
  ([`ladder.rs`](../../crates/m2-engine/src/ladder.rs));
- `VehicleEntry_OnComplete` (0x822A5990): the next step of getting in
  ([`vehicle_door.rs`](../../crates/m2-engine/src/vehicle_door.rs)).

`Missions_ReadStates` also builds the hash, as a state name, not as a
listener.

## Port today

| What | 360 | Port |
|---|---|---|
| Event timing | `[t, t + d)`, wrap on loop, 16 a step | scene.rs `events_ahead` keeps met events |
| Event queue and readers | one queue, seven readers | each feature reads the clip itself |
| Sound events | `sound`, `sound_surface`, `sound_weapon`; chatter apart | sound cues for any category starting with `sound` (gain, reach invented) |
| `vo` events | VO manager queues the line | cutscenes only (`raw.rs`) |
| `camera` events | camera cuts | read in `raw.rs`, unused |
| Weapon events | fire, release, reload, magazines, stow, equip, pickup, flare | `releasegrenade` (`npc.rs`); hers end the reload and move its magazine (`combat.rs`, `magazine.rs`) |
| Melee events | the bash lands at the event | `melee.rs` hits by its own timing |
| Door events | through the driver | `vehicle_door.rs` |
| Lua `AnimationEvent` | every event | `m2-game` `events.rs` |
| Layering | per-bone normalised sum, partitions, additive | the five partitions and the two-track sum for clips laid over the legs (`partition.rs`, `UpperBody` over `LowerBody`); aim layers in `aim_sweep.rs` |
| `Complete` | Lua, ladder, vehicle entry | `HumanActionComplete` in `events.rs`; ladder and entry use their own clip ends |

## Port checklist

1. **One event step.** In the clip player, collect `[t, t + d)` with the
   loop wrap and at most 16 a step; an event at the step's end waits.
2. **Route by category, then name**, as in the tables above: sounds by
   set (own, surface, weapon), chatter apart, `vo` to the VO queue,
   `camera` to the camera, the rest by name to the weapon, melee and
   driver handlers, and every event to Lua `AnimationEvent`.
3. **Weapon events.** `fireweapon`, `releasegrenade`, `reloadweapon`,
   `createexplosiveprop`, the magazine events, stow, equip, `PickupWeapon`
   and `launchflare` at their clip times, not on timers.
4. **Melee.** Land the bash at `meleebash` / `MeleeBashLow`.
5. **Layering.** Replace the waist switch with the per-bone sum: the
   action track on `ActionMask` bones, the locomotion track on
   `LocomotionMask` bones, both at 1, normalised per bone, reference
   pose where neither; the root on the locomotion track 0 when driven.
6. **Partitions.** Add the five lists above to `m2-engine`.
7. **`Looping`.** Loop the action clip when the row's `Looping` cell is
   `True`; post `Complete` when a non-looping one ends.
8. **Drop `sound_suface`.** Play nothing for categories no reader knows.

**Measure:** a unit test over a two-clip rig: with `UpperBody` on the
action track and `LowerBody` on the locomotion track, a spine bone
takes the action pose, a thigh the locomotion pose, and the head of a
row with both partitions `UpperBody` averages the two; and an event at
0.5 s on a 1 s looping clip fires once in steps 0.4 to 0.5 (no), 0.5 to
0.6 (yes), and again on the next lap. Today the port switches at the
waist and has no average.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x8280F398 | `AnimSampler_Advance` | Step, loop, post events |
| 0x8280F5D0 | `AnimSampler_WillEnd` | Ends within this step |
| 0x8280F270 | `AnimSampler_SetPhase` | Time from a phase |
| 0x8280F210 | `AnimSampler_Reset` | Clears the ended flag |
| 0x82801A30 | `AnimSampler_SetClip` | Clip for a handle |
| 0x82801730 | `AnimSampler_PickClip` | Handle to clip by the tables |
| 0x82801D28 | `AnimSampler_OnMessage` | Re-pick on 0x9E01097A |
| 0x8240EE60 | `Anim_CollectEvents` | Events in a step |
| 0x824102A0 | `AnimEventQueue_Post` | Add to the queue |
| 0x8222BAC0 | `AnimEventQueue_Read` | A reader's events |
| 0x8240F0E0 | `AnimPlayer_StepWithEvents` | Standalone player |
| 0x8222B1A0 | `Melee_OnBashEvent` | The bash lands |
| 0x82277D98 | `Vo_ReadQueues` | VO manager's queues |
| 0x82277B38 | `Vo_AddLine` | Queue a line |
| 0x824BB8E8 | `CameraMgr_Update` | Camera events |
| 0x8221E340 | `Game_FrameUpdate` | Game loop |
| 0x82282530 | `WeaponUser_Update` | Weapon messages |
| 0x8235EFA0 | `SoundEvt_Update` | Sound events |
| 0x824313F8 | `Ladder_Update` | Ladder controller |
| 0x822A5990 | `VehicleEntry_OnComplete` | Vehicle entry steps |
| 0x827F9C28 | `AnimBlend_Evaluate` | Per-bone blend |
| 0x827FA588 | `AnimTrack_SetBoneWeight` | One bone's weight |
| 0x82412CE0 | `AnimPartition_Find` | Partition lists |

## Still open

- The names of partitions 0x2CA54698, 0x897F6A17 and 0x7467CD6E, and
  what uses 0x897F6A17.
- What the camera classes do with `CameraA` and `CameraB`.
- Whether a graph that is fading out still posts events.
