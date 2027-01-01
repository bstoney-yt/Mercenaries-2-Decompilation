# The player's kit: weapons carried, thrown items, pickups

This page maps how the 360 program keeps what a person carries, how a
grenade or C4 gets into the hand and how fast it is thrown, and the
pickup code the port does not have yet.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `kit-2026-12-02`).

## Already in the port

| What | 360 | Port |
|---|---|---|
| Walking over a pickup, taking ammunition and weapons | 0x8228F5E8, 0x8228F450, 0x8228FE58, 0x822905B8 | `pickup.rs`, `m2-alpha` `game.rs` |
| The use picker (weapons lying there, entrances) | 0x82432F68 | `action_prompt.rs` |
| Firing, reload timing, shots | 0x82284678, 0x822836A8, 0x82283A10 | `weapons.rs`, `combat.rs` |
| Scripts' inventory natives | `Human.Inventory_*` | `m2-game` `inventory.rs` |
| Repair and rearm a vehicle (scripts) | 0x8222C9B8, 0x82285AF8 | `vehicle_state.rs` |
| The hijack button sequence | run by the hijack scripts (`hijack_m1a2` and others) through the GUI natives | `m2-game` `hijack.rs`, `m2-alpha` `hijack.rs` |

The hijack mini-game is script code: the scripts ask for buttons and the
HUD shows them. There is no engine-side sequence to map.

## Who carries what

Three component tables. Traced:

- **`HumanInventory`** (table 0x83654850, schema 0x823F37C8): a template's
  starting kit: `PrimaryWeaponGuid`, `DockRightGuid`,
  `SecondaryWeaponGuid`.
- **`RuntimeInventory`** (table 0x83656BD4, made on spawn by
  `RuntimeInventory_Create` 0x823F9FE8). The words the code uses:

| Offset | Holds |
|---|---|
| +0x00 | primary weapon in use |
| +0x04 | secondary weapon in use |
| +0x08 | a mounted gun being used (`MountedGun_Take` 0x8242E380) |
| +0x0C, +0x10 | the other primary and secondary (stowed) |
| +0x1C | the thrown item now in the hand |
| +0x20 | the thrown weapon chosen (grenade, C4, mine) |
| +0x28 | which hand state the person is in (0, 1, 2) |
| +0x2C | flags: 0x10 weapons disabled, 0x20 and 0x40 an item in hand |

- **`RuntimeVehicleInventory`** (table 0x8365702C): the same for a
  vehicle's weapons.

The weapons themselves are a list per person (store 0x83656B58), each
entry with a "slot" (table 0x83652C68: 0 primary, 1 secondary) and a
stowed bit. `Inventory_FindBySlot` (0x8228D898) finds a carried weapon of
a slot, skipping one; `Inventory_PickPrimary` (0x8228E058) and
`Inventory_PickSecondary` (0x8228E7A8) use it to fill an empty slot.
`Inventory_GetVehicleWeapon` (0x8228EAE8) gives +0x08.

On spawn, a person's inventory record is cleared (keeping the top
flags) and every carried weapon is attached again; on a reset, the
weapons' models are shown again too (`RuntimeInventory_Create`).

The port draws a person with their own template's gun, or launcher, and
nothing for one handed neither
([gaps/civilians-armed.md](gaps/civilians-armed.md)).

`Human.EnableWeapons` / `DisableWeapons` (`Human_SetWeaponsEnabled`,
0x823252E0): disabling clears the thrown choice, sets flag 0x10 and puts
the guns away; enabling clears the flag and brings the secondary back if
there is no primary. In a networked game it also sends a message.
It stows by calling what the clips' stow event does (0x8228E250) itself,
so no stow or take-up clip plays. With the weapons away a person holds
the table's unarmed class (0xD20EC345, the class the query 0x828011C0
gives someone holding nothing), and its rows pose them: each hero has
idle, walk, jog, run and sprint rows of their own in it, and the jumps
and the run stop resolve too. Ported: `held::InHand::NOTHING`, taken
while the player is `holstered`; `examples/heroactions.rs` lists the
rows.

### Reloading (`Weapon_CanReload`, 0x82284FA0)

A weapon can start a reload only when: it is not busy (no flags 0xC0 in
its +0x26), its reload timer (+0x2C) has run out, it has ammunition in
reserve for it (0x8227F600, cited), its magazine (+0x30) is under the
clip size of its `WeaponProjectileBase` (+0x1C), and its holder's
weapons are not disabled and not holding a thrown item. Traced.

### Animation events on a weapon (`Weapon_OnAnimEvent`, 0x8227E8E0)

Traced; event names confirmed by hashing:

- `WeaponShowMag`, `WeaponHideMag`, `WeaponEjectMag`: show, hide or
  throw out the magazine (a `magazineA` part), one per round still in it
  for some weapons. Eject is skipped while a flag says the magazine is
  already out.
- Two more events, `weaponcreatemag` (0x822629D6) and `weapondestroymag`
  (0x08E6C18E) (names confirmed by hashing the install's clip events,
  [animation-events.md](animation-events.md)), move the gun's magazine, an
  object of its own (+0x4C, its link `Magazine`), to the left hand's attach
  point (0xFA761573) and back to the gun, unseen. The weapon itself stays in
  the right hand. Ported: [reload-magazine.md](gaps/reload-magazine.md).

## Thrown items: into the hand

`Thrown_SpawnInHand` (0x8227F1C8). Traced:

1. Only when nothing is in the hand (+0x1C empty) and a thrown weapon is
   chosen (+0x20).
2. One is taken from the weapon's reserve (+0x24), unless the reserve is
   unlimited (`WeaponThrown` +4 is -1) or the person has a record in table
   0x83657F28 (Inferred: an infinite-ammo cheat or mission flag). With
   none left, nothing happens.
3. The item's projectile template (`WeaponThrown` +0) is spawned at the
   person (0x82409B38) and attached to the right hand, or to the left
   when the template's flag 0x40 is set (the `bCook` byte's bit; Open:
   which items).
4. It is recorded as in the hand (+0x1C), its model shown, and, if it is
   a `C4` (0xCAF30DA8, hash confirmed), it is entered in the C4 store
   0x83656260 so the detonator finds it.

`Thrown_InitWeapon` (0x823F9CC0) gives a thrown weapon its runtime
record; `Thrown_StartSound` (0x823F9C18) starts its sound with key
0x5B724250; `Thrown_Remove` (0x823F9D90) stops it and removes the
records.

## How fast a throw leaves (`Throw_Velocity`, 0x82432A78)

From the person's aim (the 3D look direction kept at +0x12C). Traced:

- **Direction.** The flat part of the aim, raised by the aim's pitch plus
  `ThrowAngle` (degrees), held to ±90°.
- **Speed.** With `p` the aim's pitch in degrees and the record's three
  pitches and three speeds (defaults -45, 0, 45 degrees and 9, 13,
  16 m/s):
  - at or below the middle pitch: `t = (p - lowest) / (middle - lowest)`,
    between the lowest and middle speeds;
  - above it: `t = (p - middle) / (highest - middle)`, between the
    middle and highest speeds;
  - `t` is held to 0..1 (1 when the two pitches are equal), then
    **eased**: speed = `a + (b - a) × t² × (3 - 2t)`.

**The port is linear here** (`weapons.rs` `Throwable::speed_at`); the 360
uses the eased curve. At the middle of each half the two agree; a
quarter of the way up, the 360 is slower (t 0.156 instead of 0.25).

The `WeaponThrown` record (schema 0x823EF598, table 0x83652794): +0
`AmmoTemplate`, +4 `MaxAmmoReserve`, +8 `MaxAmmoReserveModifier`, +0xC
`TriggerTemplate`, +0x10 to +0x18 the three pitches, +0x1C to +0x24 the
three speeds, +0x28 `ThrowAngle` (30), +0x2C `GravityScale` (2.0), +0x30
`bCook`.

## Pickups the port does not have

### Offering a weapon lying there (`Pickup_OfferWeapon`, 0x8228FC30)

Called by the use picker. Traced:

- The pickup's records are read (`Pickup` table 0x83652B08). It is a
  weapon offer only if one record is of type 2 (equipment).
- Its ammunition records (type 1, a value above 0) are listed.
- If the person already carries a weapon that fires any of those, there
  is **no offer**: walking over it gives the ammunition instead.

### Reach, the use prompt and the swap (round 70)

Traced unless marked.

**What is in reach** (`PlayerSlot_GatherPickups` 0x82440CB8, called each
frame by the player update 0x824386F0; it used to be misnamed
`Camera_RideDistance`). The list is rebuilt from scratch each frame:

- It walks every pickup in the pickup marker store 0x836582A0. Each
  entry carries its `Radius` and its object.
- It skips a pickup that is in a weapon list (store 0x83656B58), that is,
  a weapon someone carries.
- **On foot:** a pickup is in reach when the 3D distance from her
  position to the pickup's is under **max(`Radius`, 1 m)**. The test is
  squared: under max(r², 1).
- **In a vehicle** (slot +0x18): the test uses the vehicle's position, and
  the bound is r² + ¼ × the squared diagonal of the vehicle's physics
  bounds. That is, `Radius` plus about half the vehicle's size.
- At most **16** go in the list (slot +0x45C, count +0x458), in the
  store's order.

**The use prompt** (`Player_PickUseAction` 0x82432F68):

- Walking over: if any listed pickup is one she would take by walking
  over it (0x8228F5E8), no weapon is offered this frame.
- Otherwise the weapon offered is the **first** listed pickup with a
  type-2 (equipment) record (`Pickup_FirstWeaponInReach` 0x8228F450).
  It is the first in the list, not the nearest.
- It is offered only when she has a usable inventory
  (`Inventory_GetUsable`). It is kind 2 ("Equip") when
  `Pickup_OfferWeapon` agrees, else kind 3 ("Take Ammo").
- Together with the script action (16), the vehicle entrance and the
  grapple target (1), the one she faces wins (0x82432CF0, as
  `action_prompt.rs` has it).

**Taking it** (`Pickup_TakeWeapon` 0x8228FE58):

1. The first call, not forced and for a primary-slot weapon, only
   records the weapon (inventory +0x18) and posts `PickupWeapon`
   (0x8768C3B1) to her, so the pick-up animation plays. The real take
   comes on the forced call.
2. **Ammo instead of the weapon:**
   - If a weapon she carries fires one of the pickup's ammunition records
     (type 1, value above 0), she gets that ammunition (0x82285C98).
   - The pickup's effect plays (`Pickup_SpawnEffect` 0x822905B8).
   - The pickup is removed and `Pickup` (0x8602E37D) is posted.
3. **The two-per-slot rule.** She counts the weapons she carries of the
   new one's slot (0 primary, 1 secondary). With **more than one**
   already, one must go:
   - the one in use of that slot (inventory +0x00 or +0x04);
   - if that slot is empty, the stowed one (+0x0C or +0x10);
   - with neither, the take fails.
4. **The new weapon** is a fresh spawn of the pickup's template at the
   pickup's place. It takes over the ground weapon's rounds: +0x24 always,
   and +0x30 unless its ammo-kind bits are set. The ground one is
   removed.
5. **The old weapon:**
   - the local player or an AI drops it to the ground (0x8228F170, the
     `Human.Inventory.DropWeapon` path);
   - a remote player's is discarded (`Inventory_DiscardWeapon`, which
     drops and then queues it for removal).
6. The new one is added to her holder and put in her hand
   (`Weapon_AddToHolder`, `Weapon_AttachInHand`).

**The port.** `flights.rs` `in_reach` is this test (3D, under
max(`Radius`, 1 m) on foot; `Radius`^2 + 1/4 diagonal^2 from a vehicle),
and `within_by` keeps at most 16 in the order the pickups were placed
(taken to be the store's order: inferred): what she walks over first, then
a gun, as above, then (the port's own) what she would leave
([pickups-walked-over.md](gaps/pickups-walked-over.md)). It was a flat
distance with a 2 m height band, the nearest first.

### A vehicle driving over a pickup (`Pickup_VehicleTake`, 0x82290430)

From the vehicle's frame (0x824441E8). Traced:

- A type 3 record with a value repairs the vehicle fully (0x8222C9B8),
  but only if it is hurt (health under its most).
- A type 4 record rearms it (0x82285AF8). (`pickup.rs` notes no shipped
  template uses type 4.)
- If either was taken, the pickup is removed (0x8228F540) and event
  0x8602E37D is posted for the vehicle.

`Pickup_Has` (0x823FF280) asks whether an object has a `Pickup`;
`Pickup_OnSpawn` (0x823FF2E8) enters its first record in the pickup
marker store (0x836582A0) the HUD draws from.

The `Pickup` schema (0x823F0388): `Type` (`PickupTypeEnum`), `Radius`
(1.0), `AmmoGuid`, `AmmoValue`, `MarkerModel`, `TextureModel`,
`PickupEffect`. This names the fields `pickup.rs` reads by hash: its
`AMMO` is `AmmoGuid`, `ROUNDS` is `AmmoValue`.

## Other

- `Inventory_IsEquipped` (0x8228ED18): whether a weapon is the one in use
  (mounted gun first, then primary or secondary), or of the slot asked.
- `Inventory_OnRideEvent` (0x822819D0): on getting into a seat (kinds 2
  and 3) the weapons are put away and the hand emptied; on 6, 7 and 10
  linked people's held items are dropped too.
- `MountedGun_Release` (0x8242E268): letting go of a mounted gun clears
  +0x08.
- `Player_WeaponButtons` (0x824367E0, Inferred): a button picks the
  thrown weapon as the choice (+0x20) when none is chosen, posting
  0x0798A42D; another posts 0xC5D6BCB4 for a weapon with rounds.
- `Schema_AiLimits` (0x823ED840): `Pacifist`, `NoCrouch`, `NoProne`,
  `NoAlarm`, `NoHorns`, `NoCapture`, `NoReport`, `NoTurret`,
  `NoVehicle`, `NoGrenades`, `NoFollow`, `NoExitVehicle` (all false by
  default; table 0x836535E4).

## Port checklist

1. Throw speed: use the eased curve `a + (b - a) × t² × (3 - 2t)` in
   `Throwable::speed_at`; direction pitch is aim pitch + `ThrowAngle`,
   held to ±90°.
2. A thrown item in the hand costs one from the reserve when it is drawn
   (not when thrown), unless the reserve is -1; C4 goes into the
   detonator's list then.
3. A weapon on the ground is offered only if no carried weapon fires its
   ammunition.
4. Vehicles: repair pickups (type 3) only when hurt; rearm (type 4).
5. Reload allowed only under the clip size, with reserve, timer done,
   weapons enabled.
6. `DisableWeapons`: clear the thrown choice and put guns away.
7. **Reach (round 70).** A pickup is in reach when its 3D distance from
   her is under max(`Radius`, 1 m). In a vehicle, add half the
   vehicle's bounds diagonal. Keep at most 16, in pickup order. Offer
   the first weapon among them, not the nearest.
8. **Swap (round 70).**
   - With two of the slot already, drop the one in use (else the stowed
     one) to the ground.
   - The new weapon keeps the ground weapon's rounds.
   - A pickup whose ammunition fits a carried gun gives the ammunition
     instead.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x823F9FE8 | `RuntimeInventory_Create` | Inventory on spawn |
| 0x8228D898 | `Inventory_FindBySlot` | Carried weapon of a slot |
| 0x8228E058 | `Inventory_PickPrimary` | Fill the primary |
| 0x8228E7A8 | `Inventory_PickSecondary` | Fill the secondary |
| 0x8228EAE8 | `Inventory_GetVehicleWeapon` | Mounted gun in use |
| 0x8228ED18 | `Inventory_IsEquipped` | Weapon in use? |
| 0x8228D3D8 | `Inventory_GetUsable` | Inventory if usable |
| 0x82290DE0 | `Inventory_ResetPrimary` | Reattach the primary |
| 0x822912C0 | `Inventory_ClearHeld` | Clear the hand |
| 0x82280EF0 | `Inventory_SyncHeldState` | Hand state changed |
| 0x822819D0 | `Inventory_OnRideEvent` | Seats and weapons |
| 0x823252E0 | `Human_SetWeaponsEnabled` | Enable/DisableWeapons |
| 0x82284FA0 | `Weapon_CanReload` | Reload allowed |
| 0x8227E8E0 | `Weapon_OnAnimEvent` | Magazine out, in hand, in |
| 0x8227F1C8 | `Thrown_SpawnInHand` | Grenade or C4 into the hand |
| 0x823F9CC0 | `Thrown_InitWeapon` | Its runtime record |
| 0x823F9C18 | `Thrown_StartSound` | Its sound |
| 0x823F9D90 | `Thrown_Remove` | Remove it |
| 0x82432A78 | `Throw_Velocity` | Direction and eased speed |
| 0x8242E380 | `MountedGun_Take` | Use a mounted gun |
| 0x8242E268 | `MountedGun_Release` | Let go |
| 0x824367E0 | `Player_WeaponButtons` | Thrown choice |
| 0x8228FC30 | `Pickup_OfferWeapon` | Offer only if ammo unusable |
| 0x82290430 | `Pickup_VehicleTake` | Repair and rearm pickups |
| 0x823FF280 | `Pickup_Has` | Has a `Pickup` |
| 0x823FF2E8 | `Pickup_OnSpawn` | Marker entry |
| 0x823F37C8 | `Schema_HumanInventory` | Starting kit |
| 0x823F0388 | `Schema_Pickup` | Pickup fields |
| 0x823EF598 | `Schema_WeaponThrown` | Thrown fields |
| 0x823ED840 | `Schema_AiLimits` | AI restriction flags |
| 0x823B8880, 0x823C3D40, 0x823C53B8, 0x823AD610 | `CompTable_*` | Table registration |

## Holding a grenade and setting off C4 (traced 2026-12-10)

- **Grenade button (pad mask 0x40000), new press** (`Player_OnFootUse`
  0x824333E0): with a thrown weapon that can be used, it takes the aim
  (`Throw_Velocity`, `WeaponState_SetAimDir`) and starts the fire, which
  for a weapon of kind 1 posts `GrabGrenade` 0x10FB87AF to her
  (`Weapon_StartFire` 0x82283070).
- **Held:** the human state table runs `GrabGrenade` on `Complete` into
  `HoldGrenade` 0x326423C4 (looped). Entering it sets the weapon's +0x2C
  bit 0x40 (`WeaponUser_OnState` 0x82280FF8).
- **Release** (`Pad_Released` 0x12): the aim and speed are taken again
  and the fire stops (`Weapon_StopFire` 0x822832F8), keeping the speed
  at +0x28. With bit 0x40 set (holding) the throw starts at once
  (`Function_8227E560`: `ThrowGrenadeIdle`/`Run`, by way). Let go during
  the grab, the throw starts as the grab ends (`WeaponUser_OnState`).
- No cooking timer or aim arc is on this path. `bCook` (`WeaponThrown`
  +0x30) is read in one place: `Thrown_SpawnInHand` puts the item on the
  left-hand attach point (0xFA761573) when its bit 0x40 is set, else the
  right (0xF450ED0D). It does not change the fuse or the throw.
- **C4:** the detonator's button (mask 0x40000, kind 2) posts the
  detonate action 0x0798A42D (`Player_WeaponButtons` 0x824367E0). The
  charges go off when its clip's `fireweapon` (or `releasegrenade`)
  event fires the weapon in use (0x82280930 → `Weapon_Fire` 0x82284678,
  which posts on queue 0x83235520; `Function_822806F0` sets off every
  charge of hers in the C4 store 0x83656260).

- **Detonator in hand:** entering `TriggerDetonator` (0x0798A42D),
  `WeaponUser_OnState` shows her detonator item and attaches it to the
  left hand's attach point (0xFA761573). Ported: the C4's
  `TriggerTemplate` model (`Throwable::detonator_model`) is drawn there
  while the detonate clip plays. When the 360 hides it again is not
  traced; the port stops drawing it as the clip ends.

## Still open

- Table 0x83657F28 (unlimited thrown items).
- Event 0xC5D6BCB4 (`launchflare`, a clip event).
- Cash pickups: taken in 0x8228F5E8 (already cited) through `AddCashQty`;
  not re-traced here.
