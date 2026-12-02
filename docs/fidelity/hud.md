# HUD: what the 360 program tells the interface scripts, and when

This page covers how game values reach the HUD in the 360 program. It
covers:

- who draws the HUD;
- the 16 `Gui*` script events the engine fires;
- what each event reads, what it passes, and how often it fires.

The PDA, the objective pop-ups and the radar blips are covered too, as far
as they go through the same paths.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-01). The event system itself is in
[script-events.md](script-events.md).

The port's versions are `m2-game` `gui.rs`, `gui_runtime.rs`, `hud.rs`,
`radar_anim.rs` and `pda_map.rs`, and `m2-alpha` `gamehud.rs`.

## Summary

- **The scripts draw the HUD, not the engine.** The HUD is the game's own
  widget trees (layouts in `guilayouts`), built and driven by the
  interface scripts (`MrxGuiBase` and the handler modules) through
  `_GuiInternal`. Flash movies are widgets of that tree too: the pop-ups,
  the PDA and the pause menu. All 186 `Gui`, `_GuiInternal` and
  `Net.SendEvent_*` natives are already cited in the port.
- **The engine only tells.** It tells the scripts what changed through 16
  `Gui*` event kinds. A handler that wants the ammo makes a persistent
  `Event.GuiAmmoUpdate { player }`, and the engine calls it back.
- **Most fire only on change.** Ten kinds are polled once a frame, after
  every other event channel. Each event keeps its own last values and
  fires when any of them changes. A new event fires in its first frame.
- **Three fire every frame:** `GuiUpdate` and `GuiAnimateUpdate` with the
  real frame time, and `GuiGameTimer` with the game time (0 while paused).
- The other six kinds come from message buses: damage, seats and game
  states.

## The `Gui*` kinds (recovered code)

Every kind takes `{ player }` (a player guid), except `GuiUpdate`,
`GuiAnimateUpdate`, `GuiGameTimer` and `GuiPauseStateChange`, which take
nothing. A parameter that isn't a player makes `Event.Create` fail with
"Not a player"; a player without a character fails with "Not a valid
character".

Each kind's object has a vtable of five slots (table at 0x820D974C, 0x14
bytes each): parse, release, test, on-fire, destroy.

### Every frame

| Kind | Test | Passes |
|---|---|---|
| `GuiUpdate` | `EvGuiUpdate_Test` 0x8234CCB0 | the real frame time (0x82B7C730) |
| `GuiAnimateUpdate` | the same test | the real frame time |
| `GuiGameTimer` | `EvGuiGameTimer_Test` 0x8234CDF8 | the game frame time (0x83133EF0) |

### Polled, fired on change

**`GuiAmmoUpdate`** (`EvGuiAmmo_Test` 0x8234D030, on-fire 0x8234D520)
passes one table:

| Key | What |
|---|---|
| `PrimaryCurrentAmmo` | the drawn weapon's clip |
| `PrimaryStoredAmmo` | its stored ammo |
| `PrimaryClipSize` | its clip size (from the weapon's record) |
| `ExplosivesCurrentAmmo` | the explosive's count; nil when none |
| `ExplosivesStoredAmmo` | its stored count; nil when none |
| `HolsteredPrimaryCurrentAmmo` | the holstered weapon's clip |
| `HolsteredPrimaryStoredAmmo` | its stored ammo |

- A value is -1 when there is no such weapon.
- The values are multiplied by a byte of the weapon's record (+0x26;
  1 when it has no record).
- In a seat, the primary values are the seat's weapon's, and its clip
  adds in the clips of the weapons linked to it.
- How a weapon's ammo kind (+0x26 of the object record, top two bits)
  changes them is not fully traced.

**`GuiHealthUpdate`** (0x8234D888, on-fire 0x8234DA18) passes
(current, most, in a vehicle):

- In a seat, it is the vehicle's health, unless the vehicle's flag
  0x40000 is set. Otherwise it is hers.
- The two numbers are the health record's own values, not percentages.

**`GuiVehicleHealthUpdate`** (0x8234DC78, on-fire 0x8234DDD0) passes the
same three values for the vehicle the player rides. It fires once more with the
flag false when the player gets out. The defaults are 100 and 100.

**`GuiReticleUpdate`** (`EvGuiReticle_Test` 0x8234E060, on-fire 0x8234E7D8)
passes seven values:

1. **Standing:** -90, 0 or 90, from the person under the aim (0x82457AE8
   answers 0 for -90 and 2 for 90). Reading it as the target's standing
   toward the player is inferred. It goes back to 0 when there is no target.
2. **x, y:** only while the player uses a seat's weapon: where a 500 m ray along
   that weapon hits (0x82167400), put on the screen (0x821B9BC0).
   Otherwise nil, nil, so on foot the reticle stays where the layout puts
   it.
3. **Spread width and height:** both the larger of the weapon's cone (its
   record +0x10, degrees, made radians) and its present spread
   (0x82282F98), times 1.8. They are nil when the player has no weapon.
4. **Health and most:** of the person under the aim, or -1 and -1.

**`GuiMinimapUpdate`** (0x8234EA60, on-fire 0x8234EB88) passes the player's view
position (a vector) and its heading. Both come from the player's view
entry (0x8243C338).

**`GuiWeaponEquippedUpdate`** (`EvGuiWeaponEquipped_Test` 0x8234F338,
on-fire 0x8234F458, already ported) fires when the drawn, holstered or
explosive weapon changes. In a seat, the seat's weapon counts as the drawn
one.

**`GuiVehicleDisguiseUpdate`** (0x823509B0, on-fire 0x82350A98) passes
(level, holds):

- The level is the disguise value (+0x3AC) x 0.01, as a percentage. It
  is 100 when the disguise holds at 0.
- Holds is true only while disguises work (byte 0x8313452B) and the player's flag
  0x40 is set.
- With disguises off, the level is 0.
- It fires on change, and every frame while the player's flag 0x80 is set.

### From the buses

| Kind | Bus | Fires on | Passes |
|---|---|---|---|
| `GuiPlayerReceiveDamage` | damage (channel 0) | damage over 0 with an attacker, to the player or to the vehicle the player rides | the direction to the attacker in degrees (from the two positions; else π minus the hit's own direction), the damage |
| `GuiVehicleNameUpdate` | seats (channel 4) | the player's seat message 3 (in) for a vehicle with a name label (0x2B8D1FDF); 6 or 7 (out) | the name as a text id `[0x%08x]` (or `[yellow]Unknown Vehicle`), the vehicle's faction or nil, whether disguises work for the player; nil when out |
| `GuiPauseStateChange` | states (channel 5) | `pause` with `enter` or `exit` | true on enter |
| `GuiSupportMenuEnter` | states | `SupportMenu` + `Enter` for the player | nothing |
| `GuiSeatMenuEnter` | states | `SeatMenu` + `Enter` for the player | nothing |
| `GuiGameStateChange` | states | for the player (or for no one in particular), one of `SupportMenu`, `SeatMenu`, `Shell`, `Loading`, `Pause`, `Attract` with `Enter`, `Exit`, `Enter_up` or `Enter_down` | the state's name, the transition's name |

## Order in the frame (recovered code)

The HUD's handlers run inside `Script_Tick` (0x8230A1E8), from the frame
update 0x8221E340. Through `EvMgr_Update`, the bus kinds fire first
(damage, then seats, then states). The polled kinds fire after the posted
script events, newest event first. So in one frame:

1. a hit's arc comes before the health it took;
2. the health box hears of a vehicle before the vehicle's name.

The widgets themselves move after that, in the GUI's own update
(`MrxGuiBase.Run`, the `GuiUpdate` callbacks).

## The port today

| What | 360 | Rust (`gamehud.rs`, `events.rs`) |
|---|---|---|
| `GuiHealthUpdate` | (current, most, in vehicle), raw values, the vehicle's in a seat | (rounded health, 100, in vehicle) |
| `GuiVehicleHealthUpdate` | fired | never fired |
| `GuiReticleUpdate` | (standing, x, y, spread w, h, health, most); x, y only for a seat's weapon; spread from the weapon's cone x 1.8; -1 for no target | (kind, x, y, 0, 0, health, most); x, y always the aim point; no spread; nil for no target |
| `GuiVehicleNameUpdate` | (name id, faction, disguises work) | (name text, faction) |
| `GuiMinimapUpdate` | on change | every frame |
| `GuiGameStateChange` | six states, four transitions | the pause only |
| `GuiPauseStateChange`, `GuiSupportMenuEnter`, `GuiSeatMenuEnter` | fired | never fired |
| `GuiUpdate`, `GuiAnimateUpdate` | real time, every frame | `GuiUpdate`: the time since it last fired; `GuiAnimateUpdate` never fired |
| `GuiGameTimer` | game time (0 while paused) | the time since it last fired |
| Order in a frame | buses, then posts, then polled | the order `gamehud.rs` checks them |
| Ammo, weapon, disguise, damage | as above | close: the same values, from the play's state |

## Port checklist

1. Fire `GuiVehicleHealthUpdate` while the player rides. Fire it once more, with
   the flag false, when the player gets out.
2. Give `GuiReticleUpdate` the 360's seven values:
   - the spread is max(weapon cone, present spread) x 1.8, in radians;
   - with no target, health and most are -1 and -1, not nil;
   - the standing is -90, 0 or 90;
   - x, y are nil on foot (the on-foot crosshair moves by
     `GuiReticlePositionChange`, which the port already sends).
3. Give `GuiVehicleNameUpdate` its third value: whether disguises work for
   the player.
4. Fire `GuiGameStateChange` for the support menu, seat menu, shell,
   loading and attract states, with their four transitions. Fire
   `GuiPauseStateChange`, `GuiSupportMenuEnter` and `GuiSeatMenuEnter`.
5. `GuiUpdate` and `GuiAnimateUpdate` get the real frame time.
   `GuiGameTimer` gets the game time, which is 0 while paused.
6. Check the health handler against raw (current, most) before changing
   the 100 the port passes. The vehicle's health is in its own units.
7. Measure before and after: the events each handler hears over a fixed
   autoplay route (a count per kind, and the values on the first and last
   firing).

## Function index

The parse, test and on-fire slots of each kind (factories `EvKind_*_New`
are in [script-events.md](script-events.md)'s table):

| Kind | Parse | Test | On fire |
|---|---|---|---|
| `GuiUpdate`, `GuiAnimateUpdate` | none | 0x8234CCB0 | 0x8234CCC8, 0x8234EE80 |
| `GuiGameTimer` | none | 0x8234CDF8 | 0x8234CE10 |
| `GuiAmmoUpdate` | 0x8234CF28 | 0x8234D030 | 0x8234D520 |
| `GuiHealthUpdate` | 0x8234D790 | 0x8234D888 | 0x8234DA18 |
| `GuiVehicleHealthUpdate` | 0x8234DB80 | 0x8234DC78 | 0x8234DDD0 |
| `GuiReticleUpdate` | 0x8234DF38 | 0x8234E060 | 0x8234E7D8 |
| `GuiMinimapUpdate` | 0x8234E9A8 | 0x8234EA60 | 0x8234EB88 |
| `GuiPauseStateChange` | 0x8234ECB8 | 0x8234ECD0 | 0x8234ED68 |
| `GuiWeaponEquippedUpdate` | 0x8234F238 | 0x8234F338 | 0x8234F458 |
| `GuiSupportMenuEnter` | 0x8234F950 | 0x8234F998 | none |
| `GuiSeatMenuEnter` | 0x8234FAD0 | 0x8234FB18 | none |
| `GuiGameStateChange` | 0x8234FC50 | 0x8234FCA8 | 0x8234FD98 |
| `GuiPlayerReceiveDamage` | 0x823500C0 | 0x823501B0 | 0x82350360 |
| `GuiVehicleNameUpdate` | 0x823504B0 | 0x82350598 | 0x82350678 |
| `GuiVehicleDisguiseUpdate` | 0x823508C0 | 0x823509B0 | 0x82350A98 |

The factories: `GuiUpdate` 0x8234CD68, `GuiAmmoUpdate` 0x8234D718,
`GuiMinimapUpdate` 0x8234EC40, `GuiHealthUpdate` 0x8234DB08,
`GuiVehicleHealthUpdate` 0x8234DEC0, `GuiReticleUpdate` 0x8234E930,
`GuiPauseStateChange` 0x8234EE08, `GuiAnimateUpdate` 0x8234EF20,
`GuiWeaponEquippedUpdate` 0x8234F8D8, `GuiSupportMenuEnter` 0x8234FA58,
`GuiSeatMenuEnter` 0x8234FBD8, `GuiGameStateChange` 0x82350048,
`GuiPlayerReceiveDamage` 0x82350438, `GuiVehicleNameUpdate` 0x82350848,
`GuiVehicleDisguiseUpdate` 0x82350B80, `GuiGameTimer` 0x8234CEB0.

## See also

[hud-markers.md](hud-markers.md): world markers, blips, the waypoint,
the minimap's engine side and the port checklist for them.

## Still open

- What 0x82457AE8 answers (the reticle's -90, 0 or 90).
- The ammo factor (+0x26 of the weapon's record) and the ammo kinds (top
  bits of +0x26 of the object record).
- What the Flash movies do with what the scripts send them
  (`_GuiInternal.CallFlashScriptFunction` 0x823229D8): their ActionScript
  is in the game's data, not the program.
