# The player slot: vehicle pads, mode layers, aim target and co-op tether

This page covers 0x82430000-0x82448000 of the Xbox 360 program: the
uncited half of the player's own code after
[animation-system.md](animation-system.md):

- the **pad handlers** for the boat, tank and usable objects (the car's
  and the helicopter's are on the animation-system page and in `pad.rs`);
- the **player slot** and its stack of **mode layers** (on foot, seated,
  binoculars, satellite map);
- the **aim target** the crosshair picks and the **aim point** distance;
- **binoculars** and **satellite** events, the controller-input event;
- the **co-op tether** and its boundary effect;
- the start of the networking block (0x82445A20 on), named only.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `pslot-2026-12-02`). Buttons are the game's own numbers
(5-8 Y A X B, 9-16 stick directions, 17 left trigger), as on
[animation-system.md](animation-system.md).

## Summary

- Traced: each kind of vehicle has its own pad handler, a subclass of the
  player controller that posts to its kind's control queue:

  | Handler | Queue | Throttle | Brake or reverse | Steering |
  |---|---|---|---|---|
  | car 0x8242FCC0 | 0x831B81D0 | A byte / 255 | X byte / 255 | left stick, stick-to-circle remap |
  | boat 0x824301A0 | 0x831BA408 | A byte / 255 | X held, 1 or 0 | left stick across, raw |
  | tank 0x82430CD8 | 0x831B81D0 | the larger of left stick along (remapped) and A less X | | left stick across, **squared** with its sign |
  | helicopter 0x824307C0 | 0x831B7420 | see `pad.rs` | | |

  Inferred: which queue is which kind (0x831B7420 is the helicopter's,
  from `SpinHeli`; 0x831BA408 the boat's by elimination).
- Traced: the crosshair's target (`PlayerSlot_PickAimTarget` 0x8243B890)
  is chosen from up to 50 objects a pass: each one's box is projected to
  the screen at a 4:3 aspect, and it is taken when the box comes within
  0.1 of a point at (0, -0.25) (Inferred: the reticle), nearest along the
  aim first, out to 4,096 m; a ray (mask 0x223F6FDA) then confirms it.
- Traced: the aim point (`PlayerSlot_AimPoint` 0x8243C090) is along the
  camera's forward, at the horizontal distance from the camera to her
  (or to her vehicle weapon's muzzle) over the pitch's cosine, held to
  **2-40 m** (2 m outside that).
- Traced: co-op defaults (`NetCoop_Defaults` 0x82446B68): the tether
  warns past **400 m** (160,000 squared) and pulls the far player back at
  **500 m** (250,000 squared); its boundary effect goes enter, warning,
  exit, out (`Coop_BoundaryEffectState` 0x8243E330).
- The port: its tank steers and takes its throttle as above; its boat
  steers through the circle scaling; it has no crosshair target pick of
  this kind; co-op is parked.

## Pad handlers (recovered code)

Each handler checks the vehicle is not under script control (+0x450 of
the controller found through store 0x83657FA8), posts its inputs, and
then runs the on-foot update 0x8242E7A0 for the rest. On entering, each
posts input 0x6C5F1491 = 1 to its queue (`BoatInputCtl_OnEnter`
0x82430128, `HeliInputCtl_OnEnter` 0x82430748, `TankInputCtl_OnEnter`
0x82430C60).

- `BoatInputCtl_PostPadInput` 0x824301A0: throttle 0x7D3B632C = A's byte
  / 255; brake 0x0490757F = 1 while X is held; steering 0x3483DBF1 =
  the left stick's raw across (axes 9, 10); handbrake 0x37086E0A = 1
  while the left trigger is held. A vehicle weapon of kind 8 gets its aim
  at strength 0.5.
- `TankInputCtl_PostPadInput` 0x82430CD8: throttle 0x7D3B632C = whichever
  of the left stick's along (remapped) and the A/X axis (buttons 7, 6) is
  larger in size; steering 0x3483DBF1 = the left stick's raw across,
  squared and keeping its sign; 0x35924710 = the A/X axis, to the camera
  queue 0x831BAAE0.
- `UseInputCtl_PostPadInput` 0x82430560: for a usable object, calls the
  object's script function `Use` with a number and the player; while
  held bit 0x100 is down it calls `QueryActiveUse` and then the function
  whose name that returns.
- `Player_ZeroLook` 0x82444A68 posts 0 to the look inputs 0x4BD465C7 and
  0x574220AC.

## The player slot and its layers (recovered code)

`PlayerSlot_Ctor` 0x82437DF8 builds a player's slot (aspect 1.78 by
default, else from the viewport). `PlayerSlot_Reset` 0x824382A8 clears
it and its waypoint.

A slot holds a list of mode layers sorted by priority (virtual +0x38):

- `PlayerSlot_AddLayer` 0x824384D8 adds one (at most 8, one bit each in
  +0x1D0); `PlayerSlot_PushLayerTree` 0x82438560 adds a layer and the
  layers it brings.
- `PlayerSlot_InsertLayerByPriority` 0x824385F8 inserts it and posts
  event 0x9DA97065 (Inferred: layer entered) to queue 0x83207588;
  `PlayerSlot_UpdateLayers` 0x8243A398 removes those no longer wanted and
  posts 0xDB41017D (Inferred: layer left); `PlayerSlot_RemoveLayer`
  0x8243CEA8 clears its named slots.
- `PlayerSlot_SetPhysicsActive` 0x82439450 turns her physics (and that
  of what she is attached to) off or on.
- `PlayerSlot_OnFlowState` 0x82439348 clears the GPS destination when
  the game flow enters `InGame` (0x57B5E35A) or three other states.
- `PlayerSlot_CanGrappleTarget` 0x8243AF98 requires the target's
  hardpoint 0x892CF579 (`hp_grapple`) and flag 0x4000000 on its record (see
  [grapple.md](grapple.md)).
- `PlayerSlot_CancelHijack` 0x8243DD38 spawns template 0x4D62A088, calls
  `MrxActionHijack.ActionHijackCancel` and posts to the death queue.
- `Player_SightProbe` 0x82436BF0 casts from 1 m above her 5 m towards a
  point (mask 0x222F6FDA) and flags it blocked when the hit is short of
  95 %.

### Who gets the pad, and the support menu

The slot's step 0x824386F0 goes down the layers by priority. Each claims
buttons by its mask (+0x3C) and a lower one gets only what is left:

| Layer (vtable) | Priority | Mask |
|---|---|---|
| Satellite and PDA map 0x820ECAF8 | 0x18 | not read in full |
| GUI overlay 0x820ECAA0 (`PlayerSlot_SetOverlayLayer` 0x8243AD38) | 0x15 | support menu 0x101FFE (0x82374E98), dialog box 0x7FFFFE (0x82374DC8) |
| Cinematic 0x820ECB50 (`Player.SetCinematicMode` 0x8233CCC0) | 0x12 | 0x7FFFFE |
| On foot 0x820ECC00 | 0x0E | 0x7FFFFE |

`Player.SetInputEnabled(false)` (0x8233CF68, slot +0x234) makes every
mask 0.

The on-foot handler 0x824333E0 posts `SupportMenu` `Enter` on a fresh
d-pad up or down. It does not when:

- a layer above has the button: cinematic mode (cutscenes, briefings,
  talking to Fiona), a dialog box;
- her action is `JumpTakeoffMoving`, `JumpTakeoffStationary`, `Jump`,
  `JumpLandMoving`, `JumpLandStationary` or `Fall`;
- she carries someone (human record +0x3C flag 0x10): it posts `Exit`
  instead, and nearly any button puts them down (0x8225C728);
- she is paired with whoever she subdues (flag 0x40).

Nothing found posts `Exit` when a scene begins: an open menu or view is
above the cinematic layer and keeps its buttons. A dialog box takes the
overlay from an open menu until it closes; an open view is above both. The
port does the same (`Support::keeps_keys`).

The menu's mask holds bits 1 to 12 and 20: the four face buttons (5 to 8;
6 is A and 7 X, [animation-system.md](animation-system.md)) never reach the
on-foot layer under it. So with the menu open the use key starts no hijack
and takes no context action (2026-12-17, `--menu-use-check`).

What the menu's script does with each press (walking off shuts it, fire uses
the item): [support-menu-holds-her.md](gaps/support-menu-holds-her.md).

Inside the PMC, `Player.SetInPmc` (0x8233FE28, slot +0x453) takes A, X and
B from the on-foot mask (0x82443A20) but leaves the d-pad, so `Enter` is
still posted. From the scripts: `MrxHq.GlobalEnter` (every HQ) puts the
HUD to sleep, the menu with it, until `GlobalExit`. A sleeping widget's
update is not called (`GuiWidget_Update` 0x8238F7D0), so a menu told to
open there is not drawn, never ends its opening and confirms nothing. The
port does not open it (`support.rs` `Gate`).

## Binoculars and satellite (recovered code)

- `Binoculars_Update` 0x824432E0 sends `BinocularsUpdate` with the
  heading in degrees (`%3.1f`), the pitch and `nZoomLevel` = 0.95975 /
  the lens's field (`%1.1f`), already in the port (`binoculars.rs`).
  `Binoculars_Exit` 0x82442BC8 sends `BinocularsExit`.
  `Binoculars_AimPoint` 0x824435E0 is 200 m along the view.
- `SatelliteMode_Create` 0x82441410 makes the satellite map's mode
  (limits ±3,000 and 40, Open which); `SatelliteMode_SendState`
  0x82441BD8 and `SatelliteMode_Exit` 0x82442590 send
  `SatelliteStateChange { bActivate, uPlayerGuid }`;
  `SatelliteMode_PickTarget` 0x82442770 takes the marker within the
  mode's screen distance; `SatelliteMode_OnButton` 0x824415B0 posts
  0x9224C929 on a button's press.
- `Player_SendControllerInput` 0x82444B50 sends `ControllerInput` with
  `ButtonPress%d`, `ButtonReleased%d` and the four analog axes to the
  front end.

## Co-op tether (recovered code)

`Coop_CheckTether` 0x8243C620 runs in `InGame` and two other states when
co-op is on. It compares the players' squared distance with the limits
`NetCoop_Defaults` 0x82446B68 sets (160,000 and 250,000), calls the
`CoopTether` tutorial and `SetBoundaryEffect`, and past the outer limit
brings the far player back (to a vehicle seat when there is one). The
same defaults set 10, 600, 400 and 500 for other network values (Open).

## The port today

| What | 360 | Rust |
|---|---|---|
| Tank steering | left stick across, squared with sign | the same (`tank_pad.rs`), from the stick past XInput's round dead zone, scaled into a circle (inferred to stand for the 360's raw across) |
| Tank throttle | larger of stick along (remapped) and A less X | the larger of the stick's along and A less X (`tank_pad.rs`); no remap; A and X are 0 or 1 (XInput has no pressure) |
| Boat steering | raw stick across | the circle-scaled stick (the port keeps no raw left stick) |
| Boat brake | X held | X is reverse, the left trigger brakes, as a car |
| Crosshair target | box within 0.1 of (0, -0.25), nearest, 4,096 m, ray check | none of this kind found |
| Aim point | camera distance / cos pitch, 2-40 m | not checked |
| Co-op tether | 400 m warning, 500 m pull back | co-op parked |

## Port checklist

1. Steer a tank with the left stick's across squared (keeping its sign),
   and take its throttle from the larger of the stick's along and A less
   X. Done, but for the stick-to-circle remap of the along; to check in
   play.
2. Steer a boat with the raw stick across; brake is X held (1 or 0).
3. Pick the crosshair's target as the 360 does (box near (0, -0.25),
   nearest along the aim, ray check with mask 0x223F6FDA).
4. Place the aim point at the camera distance over the pitch's cosine,
   held to 2-40 m.

## Measurement

Coverage: 98 functions named (tag `pslot-2026-12-02`), all new: 6,629 to
6,727 of 38,832 functions (17.07% to 17.32%).

For the port: in a tank, hold the stick half across and log the
steering input (360: 0.25, and the port now).

## Still open

- Whether anything stops a d-pad press inside an HQ from giving the
  sleeping support menu the stick on the 360 (not checked in Xenia).
- Which mode classes 0x820EC8D8, 0x820EC928 and 0x820EC978 are beyond
  binoculars (0x820EC8D8 is the binocular camera's class in the port).
- The satellite mode's limits (±3,000, 40).
- The network values 10, 600 and the message dispatchers at 0x824472B8
  and 0x82447820 (networking is parked).
