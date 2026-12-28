# Locomotion: how people move on foot

This page covers how the 360 program moves the player and the soldiers on
foot. It covers:

- the template fields that tune it;
- the Havok character the physics drives, with its slope limit and shapes;
- what one frame of a person's physics does, in order;
- how stances swap the capsule;
- which actions are moved by their clip instead of by code.

The camera rigs and the combat mover (`HumanCombat`) have their own pages
([camera.md](camera.md), [combat-mover.md](combat-mover.md)).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01).

The port's versions are `m2-engine` `on_foot.rs` (the turn, the paces,
the start and the run stop, already read from the 360 code),
`m2-engine` `physics.rs` (the character controller) and `m2-alpha`
`player.rs` and `npc.rs`.

## Summary

- The player and every soldier use the **same human physics object**
  (`HumanPhys_Ctor` 0x82176F38). Its tuning is the template's
  `_HumanPhysics` record: **33 fields** (table below).
- It drives a **Havok character proxy**. The slope limit is the template's
  `ImpassableSlopeAngle`, **60 degrees** by default. There is **no step
  height**: the capsule's bottom sits **0.1 m above the feet**.
- Crouching swaps in a **shorter capsule** (`ProxyCapsuleCrouchHeight`,
  1.35 m). Standing up fails while anything is within 0.01 m of the tall
  capsule.
- People **off screen** step their physics **every third frame**, with
  the three frames' time summed. People in view step every frame.
- Some actions are **moved by their clip**. The action table's `Driven`
  column says which: `true` (the clip's root moves the body) or `gravity`
  (the same, but the body can still fall). Hijacks, entering and leaving
  vehicles, ladders, pickups, vaults, dives, cover moves and long
  staggers are moved this way. All other actions are moved by code.

## The template's fields (recovered code)

`HumanPhysics_RegisterFields` 0x823EAE98 registers the `_HumanPhysics`
record. Its fields, in record order, with the program's defaults:

| Offset | Field | Default | Read by |
|---|---|---|---|
| +0x00 | `Mass` | 100 | the proxy's mass |
| +0x04 | `ProxyCapsuleRadius` | 0.4 | every capsule's radius |
| +0x08 | `ProxyCapsuleHeight` | 1.8 | the standing capsule's top |
| +0x0C | `ProxyCapsuleCrouchHeight` | 1.35 | the crouch capsule's top |
| +0x10 | `StaticFriction` | 0 | the proxy |
| +0x14 | `DynamicFriction` | 1 | the proxy |
| +0x18 | `CharacterStrength` | 2500 | the proxy (how hard it pushes bodies) |
| +0x1C | `JumpHeight` | 1.5 | the jumping state |
| +0x20 to +0x2C | `UprightWalkSpeed`, `Jog`, `Run`, `Sprint` | 1.2, 2.5, 5, -1 (none) | the paces; the larger of run and sprint is the on-ground state's full speed |
| +0x30 to +0x3C | `SwimWalkSpeed`, `Jog`, `Run`, `Sprint` | 1, 2, 3, 5 | the two swim states' full speed (larger of run and sprint) |
| +0x40, +0x44 | `CarryWalkSpeed`, `CarryJogSpeed` | 1.5, 2.9 | not traced here |
| +0x48 | `CrouchWalkSpeed` | 1.5 | the crouched pace |
| +0x4C | `MaxAirSpeed` | 4 | the in-air state |
| +0x50 | `MaxFallSpeed` | 7 | not traced |
| +0x54 | `MaxRotationSpeed` | 180 (degrees a second) | the turn |
| +0x58 | `Gravity` | 9.8 | the person's gravity (+0x254) |
| +0x5C | `ImpassableSlopeAngle` | 60 (degrees) | the proxy's slope limit |
| +0x60 to +0x70 | `FallDistanceLight`, `Heavy`, `Death`, `FallDamageLight`, `Heavy` | 2, 3, 4, 10, 50 | the fall impact (ported) |
| +0x74 | `StaggerCooldown` | 0 | not traced |
| +0x78 | `StaggerResetSeconds` | 1 | not traced |
| +0x7C | `JumpGraceSeconds` | 0.3 | not traced |
| +0x80 | `TossGetupSeconds` | 3 | not traced |

The port reads 16 of these (`on_foot::FIELDS`) and the swim speeds.

## The Havok character (recovered code)

`HumanPhys_Ctor` 0x82176F38 builds the person's Havok character. The
VMX128 parts of it were read from the disassembly.

**Shapes.** It makes six capsules (+0x2B8 to +0x2CC), all of radius
`ProxyCapsuleRadius` (r). Slot +0x2D0 is a seventh, made later.

- The bottom sphere's centre is at **r + 0.1** above the person's feet.
- The standing capsule's top sphere centre is at max(`ProxyCapsuleHeight`,
  2r) - r. So the capsule runs from 0.1 m to the full height.
- The crouch capsule's top is at max(`ProxyCapsuleCrouchHeight`, 2r) - r.
- One capsule has its centres at r and r + 0.1: almost a ball.
- Two use the point 1.12 m up (the constant at 0x820F97D0).

Which slot holds which capsule passes through VMX code that was not fully
decoded. Slot 0 is the standing one (the port already reads it so). Slot 1
being the crouch one is inferred from the stances (below).

**The shape phantom** (0x82636320, +0x2B4) holds the capsule in use.

**The proxy** (`HkCharProxy_Ctor` 0x8268EE90, +0x2B0) is set up with:

| Setting | Value |
|---|---|
| Dynamic and static friction | `DynamicFriction`, `StaticFriction` |
| Keep distance | 0.05 m |
| Contact tolerance | 0.1 m |
| Extra up and down friction | 0 |
| Contact angle sensitivity | 10 |
| User planes | 4 |
| Top speed for the solver | 10 m/s |
| Strength | `CharacterStrength` |
| Mass | `Mass` |
| **Slope limit** | `ImpassableSlopeAngle` x pi/180 (radians) |
| Penetration recovery speed | 1 m/s |
| Cast iterations | 5 |

The values are traced. Their names follow the order of the fields in
Havok's character proxy setup (inferred).

So there is **no step setting**. Small steps are climbed because the
capsule's bottom is round and starts 0.1 m up (inferred from Havok's
proxy, not traced further).

**Too-steep faces** (`HkCharProxy_AddSlopePlane` 0x8268E3B0, from the
360 code, read from the disassembly; called for each contact by the
support checks 0x82690CD0 and 0x82691450). A contact whose normal's up
part is above 0.01 (0x8200A72C) and below the proxy's slope cosine
(+0xA4) gets a second plane: the same contact with its normal laid flat
(the up part taken out, renormalised). The tilted plane is kept beside
it. So a face steeper than the slope limit is a wall to walk into, while
the solver can still slide along its tilt.

Measured against Xenia step3 (headless replays of its exact starts and
stick): at z 5.65 the port stops within 2-4 cm of the 360 and holds. At
z 3.87 the port sticks in a crease between a vertical face and the rock
0x92274's 72-degree lip (contact 0.27 m up), where the 360 rises about
8 cm more and slides on. The rule above matches what the port's
controller does with too-steep faces; the remaining difference lies in
the proxy's solver (keep distance 0.05 m, simplex over the planes), which
is VMX code not read further. Not ported.

In the proxy's own move (0x8217E9D8, its `HkCharProxy_AddSlopePlane` copy
0x8217E0B8) the laid-flat plane is added only once a timer of the proxy's
(+0xC4, or +0xC0 while already on) passes 0.3 (0x820BAF0C). What runs
the timers is not traced.

**What bears a person** (the support check 0x82691450, from the 360 code,
read from the disassembly; its vector steps are partly inferred). It tries
a plain step down against every touched face, the laid-flat planes too.

- The faces bear the person if less than 0.99 (0x82053240) of the step is
  left, and one of those touched has its up part over 0.08 (0x8205371C).
- A second flag says the person slides, if what is left along the faces is
  over 0.01 squared (0x8200A72C).
- The on-ground state (its change, 0x8268D2C0) takes a wanted jump first,
  and goes into the air only when nothing bears. The in-air state lands
  as soon as something does (0x8268DAE0).

So between two faces each over the slope limit the step down comes to
nothing: a person there is on the ground, walks along between them and
jumps. The port does this in `Physics::move_character` (`held_between`,
`walk_between`). Rapier's controller alone left a person in a 62 or 70
degree crevice: 0 m walked in 2 s at 7 m/s, jumps of 0 to 0.13 m. A crease
rising or falling counts as ground up to the slope limit (inferred).

**A lost step (port only).** On exactly level ground Rapier's controller
could take the rounding of gravity's push for slipping down a slope and drop
the rest of the step: 15 steps of 1,440 at 2, 5 and 7 m/s over a level mesh,
none on a 1% or 5% slope. The locomotion node then read her as standing and
put the idle clip in for a frame. `Physics::move_character` goes the rest of
such a step itself.

**States.** A state manager holds five states. The character context
(`HkCharContext_Ctor` 0x8268D6C8, +0x2D8) switches them
(`HkCharContext_SetState` 0x8268D7C0):

| Id | State | Set up with |
|---|---|---|
| 0 | on the ground (0x8268D398, +0x2DC) | full speed = max(run, sprint); gain 0.95 a step, change at most 200 m/s² (ported) |
| 1 | jumping (0x82691DE0, +0x2E4) | `JumpHeight` (ported) |
| 2 | in the air (0x8268DB40, +0x2E0) | `MaxAirSpeed`, gain 0.07 (ported) |
| 5 | swimming (+0x2E8) | full speed = max(swim run, swim sprint) |
| 6 | a second swim state (+0x2EC) | the same speed |

Reading states 5 and 6 as swimming follows from their speed (inferred).

The on-ground state keeps a full speed for each stance: stance 0 and 1 get
max(run, sprint), stance 2 gets 0.

## The frame (recovered code)

`Humans_FrameUpdate` 0x8217B628 runs from the frame update 0x8221E340.
It does these steps in order:

1. **Who is in view.** `Humans_MarkVisible` 0x8217BA78 tests a 2 m sphere
   at each person against the view and sets the person's flag +0x419.
   (Reading the test as the camera's view is inferred.)
2. **The step pass.** Each person's step runs (below).
3. **Unfinished moves.** `Humans_CollectUnfinished` 0x8217B980 collects
   the people whose proxy move has not finished
   (`HumanPhys_IntegrationDone` 0x8217A8D0). Up to **5 more passes** run
   while any remain.
4. **The last pass.** `HumanPhys_AfterIntegrate` 0x8217A958 runs. It reads
   what the person stands on and sets the push vector (+0x18C, below).

## One person's step (recovered code)

`HumanPhys_Step` 0x8217A2D0 does this:

1. **Frozen.** If the person is frozen (+0x224), it drops to the on-ground
   state with no velocity and stops here.
2. **Off screen.** A person not in view steps only every third frame. The
   two frames between add their time to a store (+0x1D0). The third frame
   steps with all three frames' time.
3. **Facing.** A helper (0x82179958) turns the person toward a target
   when one is set.
4. **Driven or not.** The physics' mode (+0x1E0) decides:
   - **Mode 0 (code moves her).** It runs the turn (0x8217BDE0), the
     pace pick (0x82179350), the input smoothing (`HumanPhys_SmoothMove`
     0x8217D418), the start (0x82179588) and the run stop (0x8217CD20).
     All of these are ported. It then hands the velocity to the proxy
     (`HumanPhys_FeedProxy` 0x82179CB8) and runs the state step
     (0x8217C4A8, the fall tracking, ported).
   - **Mode 1 or 2 (the clip moves her).** The velocity is
     `HumanPhys_DrivenVelocity` 0x82179F40 (below).
5. **The push.** `HumanPhys_ScaleAgainstPush` 0x8217A098 scales the
   horizontal velocity by how it lines up with the push vector p (+0x18C):

   factor = ((1 + cos a) / 2 + 1 - m) / (2 - m)

   - a is the angle between the velocity and p.
   - m is the length of p, at most 1.

   With p at full length, moving straight against it gives 0 and moving
   with it gives 1. The vertical speed is kept.
6. **The proxy.** The velocity is set on the proxy (0x8268E038).

The push vector is the sum of two horizontal vectors. The post-step
(`HumanPhys_AfterIntegrate`) takes them from two parts of the object
(+0x604 and +0x7E4). What fills them is not traced.

## Control messages (recovered code)

The player control and the AI both steer a person by message
(`HumanPhys_OnMessage` 0x82178630):

| Type | What it does |
|---|---|
| 1 | The wanted move (+0x140), a vector of length at most 1 |
| 2 | The wanted facing (+0x14C), as a unit vector; (0, 0, 1) if zero |
| 3 | Two flag bits on the animation record |
| 7 | Puts the person in the in-air state at once |
| 8 | Clears the timer +0x24C |

After every message, the move is set back to zero **unless the current
action allows moving**. That is the action's flag +0x21 in the human state
table: its first word is `TRUE` or `MOVEONLY`. So an action whose first
word is `FALSE` holds the person still, whatever the stick says. This
answers one of the settings that [human_states.rs] lists as not traced.

[human_states.rs]: ../../crates/m2-assets/src/human_states.rs

## Stances and the capsule (recovered code)

`HumanPhys_ApplyStance` 0x82178110 runs after the step:

- While the person is on the ground, when the wanted stance (+0x158: 0,
  1 or 2) differs from the on-ground state's, it asks for capsule 0, 1
  or 2.
- `HumanPhys_SetShape` 0x8217C870 puts that capsule on the phantom.
  Then it tests the new shape against the world (filter 7). If something
  is closer than **0.01 m**, the old capsule goes back and the change
  fails.
- On success, the on-ground state's full speed becomes that stance's
  speed.

So a crouched person under a low roof stays crouched until there is room
to stand. Stance 1 being the crouch follows from its capsule and from the
crouched paces (inferred). What stance 2 is was not traced. Its full speed
is 0.

## Moved by the clip (recovered code and data)

The animation driver (`AnimDriver_Update` 0x82420A00) starts the driven
mode when the action's row says so (`AnimDriver_IsDriven` 0x824216D8).

**Recovered data.** The row comes from the stance and action table
(`6802c321`). The cell is in its `Driven` column (record +0x2C). The
table's rows hold:

| `Driven` | Rows | Actions |
|---|---|---|
| `true` | 654 | every `InVehicle` action (entering, leaving, hijacks and their fails, sniper seats, lifestyle scenes), `Carrying` `Pickup` and `Drop`, `OnLadder` `MountLadder` and `DismountLadder`, one `KnockedDown` action |
| `gravity` | 33 | `EnterCover*` and `ExitCover*`, `DiveLeft`, `DiveRight` and their `Prone` forms, `VaultForwardLow`, `VaultBackwardLow`, `StaggerLong`, a damage reaction and several unnamed ones |
| any | 332 | code moves the person |

**Recovered code.**

- **Start.** The driver also needs a record in store 0x83656008 to be
  missing (not traced). Then it:
  - sets the mode to **2** for `gravity`, else **1**;
  - takes the person's present placement as the start (+0x1E4);
  - resets the clip's motion so far (+0x204) to none.
- **Each step** (`HumanPhys_DrivenVelocity` 0x82179F40):
  - The target is the start moved by the clip's motion so far.
  - The velocity is (target - position) / (dt + 0.0001).
  - It is cut to **30 m/s** if it's faster.
  - In mode 2, the vertical speed is instead the present vertical speed
    less gravity x dt, and never upward.
  - The proxy then moves the body as usual, so walls still stop it.
- **End.** When the row stops being driven, the mode goes back to 0 and
  the velocity is set to zero (the call's meaning is inferred).

That the animation graph writes the root's motion into +0x204 is inferred.
The writes were not found as plain stores, so they likely go through
vector code or a pointer.

## The port today

| What | 360 | Rust |
|---|---|---|
| Character | Havok proxy, slope limit `ImpassableSlopeAngle` (60°), capsule from 0.1 m up to the full height, keep distance 0.05 m | Rapier kinematic capsule from the feet, 0.5 m autostep, 50° slope limit (`physics.rs` `STEP_HEIGHT`, `MAX_SLOPE`, invented) |
| Crouch | capsule top at `ProxyCapsuleCrouchHeight` (1.35 m); standing up waits for room | the same capsule; the pace changes only |
| People off screen | step every third frame with the summed time | every frame |
| Actions with `Driven` set | the clip's root moves the body through the proxy (30 m/s cap; `gravity` keeps falling) | root motion stripped always; code moves her (GAPS A7) |
| Actions whose first word isn't `TRUE` or `MOVEONLY` | the move is zeroed | the same, for the player |
| Run stop (0x8217CD20) | slides only with the gun down or crouched; with it up and upright she stops dead | the same, for the player; people always slide |
| Push vector (+0x18C) | slows moves against it | none |
| Turn, paces, start, run stop, fall, jump, air gain | as on the left | ported (`on_foot.rs`) |
| Unused template fields | `MaxFallSpeed`, `JumpGraceSeconds`, stagger and toss fields | not read |

## Port checklist

1. Read the rest of `_HumanPhysics` (table above) into `HumanMotion`.
2. Make the character capsule start 0.1 m above the feet, set the slope
   limit from `ImpassableSlopeAngle`, and drop the 0.5 m autostep. Measure
   before and after: the steepest ramp she walks up, and the highest ledge
   she walks onto.
3. Swap to the crouch capsule when crouched. Standing up fails while
   anything is within 0.01 m of the tall capsule.
4. Zero the move while the action's first word is `FALSE` (the human
   state table's +0x21 flag).
5. Driven actions: read the `Driven` column. While it is `true` or
   `gravity`, move the body toward start x root motion at
   (target - position) / dt, capped at 30 m/s, through the character
   controller. `gravity` keeps falling. Stop stripping root motion for
   these clips.
6. People out of view step every third frame with the summed time
   (this matters for soldiers; that the player always counts as in view is
   inferred).

## Still open

- What fills the push vector (+0x604 and +0x7E4 of the human physics).
- Which slot holds which capsule (VMX), what the 1.12 m capsules and the
  seventh slot (built from two skeleton points, `HumanPhys_UpdateExtraShape`
  0x821796D8) are for, and what stance 2 is.
- Who reads `MaxFallSpeed`, `JumpGraceSeconds`, the carry speeds and the
  stagger and toss fields.
- What the unfinished-move test and the extra passes check exactly
  (proxy record +0x40C and +0x3E0).
- The record in store 0x83656008 that blocks the driven mode: it is the one
  `Object.Attach` (0x82332750) makes. A driven clip moves an attached actor
  through it (0x824204B8), not through the physics
  ([the HQ briefings](gaps/hq-briefing-camera-axis-and-root.md)).
