# Every marker smoked red

Visual discrepancy, P2. Reported from play: smoke colours seem wrong. From
memory, and unsure: green for a fuel or cash pickup, blue for objectives, red
for air strikes.

**Cause found:** the port ignored the colour the scripts ask for and held up
its own red effect, `FlareSmoke`, over whatever she threw. **Corrected** for
the smoke grenade. The memory was right for red and green; blue marks
deliveries and transit, not objectives. **Not yet seen in play or compared
with a picture of the original.**

## What each marker shows

Every support that hands her a smoke picks a colour when it is made
(`SetSmokeColor` of `MrxSupportDesignatorSmoke`, script 0xECB5BBEA, lines
11-29 and 225-232), or none, which is red (lines 62-63). Recovered from the
360's scripts; a line number is the original script's own.

| Marker | Original | Source | Port before | Now |
|---|---|---|---|---|
| Strikes that ask for red: `MrxClusterBomb`, `MrxTankBuster`, `MrxGunship`, `MrxCombatAirPatrol`, `MrxFuelAirBomb` | Red | 0xEAF47B4A line 25, 0x0CA1218F 25, 0xD7751150 24, 0x13A79D5E 24, 0x2A524060 30 | Red | Red |
| Strikes that name no colour: `MrxBombingRun`, `MrxDaisyCutter`, `MrxMOAB` | Red | 0x4CB6FCB3 line 26, 0xD9135F63 28, 0x0F1B9DFD 26: no `SetSmokeColor` | Red | Red |
| Extraction (`MrxSupportPickup`) and the rescue of `MrxChiCon001Rescue` | Red | 0x1242ECE9 line 73, 0xD65C20D0 26: no `SetSmokeColor` | Red | Red |
| **Fuel and cash pickup** (`MrxMunitionsPickup`) | **Green** | 0x141B734A line 45 | **Red** | Green |
| **Deliveries**: supplies and vehicles (`MrxSupportDelivery`), crates (`MrxCrateDelivery`), a helicopter (`MrxSupportCopterDelivery`), soldiers (`MrxSoldierDelivery`) | **Light blue** | 0x0EAC5AE9 line 72, 0x3534CE91 41, 0x77D4E31A 35, 0x5C954122 53 | **Red** | Light blue |
| **Transit** (`MrxSupportTransit`) | **Light blue** | 0x7C99E43E line 52 | **Red** | Light blue |
| **A refused call** | A fainter smoke of the call's own colour, about 10 s | `OnDeny`, 0xECB5BBEA lines 206-215 | **The red one, whatever the call**; the `_fail` smoke spawned but not drawn | The call's, fainter |
| Beacon (`MrxArtillery`, `MrxCruiseMissile`, `MrxStrategicMissile`, `MrxHARMStrike`, `MrxSmartBomb`) | No smoke: a model with a blinking light | Template 0x800063E5 has no `RedEffectComponent`; its script 0x37A8BAB7 starts nothing | Red | **Still red**, see Limits |
| Flare for a boat (`MrxBoatDelivery`, transit over water) | Its own effect, mean colour dull tan, then a second stage of orange with a pale core | Templates 0x80007CCB (goes after 1.05 s) and 0x80007CCF | None: it goes before the red would start | Unchanged |
| Laser, satellite | None | No thrown object | None | Unchanged |
| Scripted barrage's ranging shell (`Artillery Smoke Shell`, `MrxArtilleryAttack` 0x1E61128E line 23) | Red where it lands | `SpawnOnDeath` of 0x8000A278 names the red smoke | None | Unchanged, see Limits |
| Fuel and cash lying about | No marker smoke found | No layer of the 360's `vz.wad` places one of these smokes, and no other script names one | None | Unchanged |
| Objectives | No marker smoke found (a ring and a blip: [objective-circle-opacity.md](objective-circle-opacity.md)) | The same search | None | Unchanged |

Yellow (`global_particle_flaresmoke_yellow`) exists in the script's table and
in the data. No script asks for it.

## The colours themselves

Recovered data, from the 360's `vz.wad`: the mean of each effect's colour
keys, weighted by alpha, as red, green, blue of 255. Each has two emitters, a
bright one and a dark one of the same hue. Read with
`cargo run -p m2-engine --example markersmoke -- <360 vz.wad>`.

| Smoke | Effect | Bright | Dark | Mean alpha | Refused: bright | Mean alpha |
|---|---|---|---|---|---|---|
| Red, `global_particle_flaresmoke` | 0x91BC7DD8 | 196, 23, 23 | 67, 3, 3 | 124 | 195, 23, 23 | 55 |
| Green | 0x2C4E0D3C | 39, 196, 23 | 9, 67, 2 | 124 | 20, 158, 6 | 55 |
| Light blue | 0x0E6A7F61 | 23, 163, 196 | 3, 58, 67 | 124 | 44, 214, 243 | 55 |
| Yellow | 0xEB31B8EB | 250, 248, 107 | 135, 133, 6 | 124 | 248, 245, 80 | 55 |
| The port's `FlareSmoke` | 0x91BC7DD8 | the red one's | | | | |

## How the smoke starts and ends

- **Recovered data.** The smoke grenade's template (0x80007D95) has no effect
  of its own. Its timer is 4 s.
- **Recovered (scripts).** When the timer runs out the support manager
  (0xC99A2DDE) tests the anti-air level and the place. Taken: the colour is
  started on the grenade with `ObjectState.StartEmitter` on hardpoint
  0x16516BB1, which the grenade's model has, and the grenade is removed 10 s
  later. Refused: the grenade is removed at once and the `_fail` smoke is
  spawned where it lay.
- **Recovered code.** `ObjectState.StartEmitter` 0x823341F0 reads the
  hardpoint and the effect as light userdata (0x823089B8) and hands them to
  `Effect_StartOnHardpoint` 0x8222FA68.

The port differed at each step, all corrected:

1. `StartEmitter` and `StopEmitter` took only text or numbers, so every call
   the game's scripts make, with a hash as userdata, was dropped.
2. A started effect was looked up among the props only, never on what she had
   thrown.
3. The `_fail` spawn was drawn by nothing.
4. The red smoke ran from 1 s to 30 s after the throw, taken or refused. The
   smoke now starts and ends with the scripts: about 4 s to 14 s.

[support-strikes.md](../support-strikes.md) maps the designators and says
nothing of the colour. The port did not follow its line that the smoke's own
script takes over when it lands.

## Limits

- **Side effect of 1.** Emitters other scripts start this way now reach the
  game too: the oil rig's flame and explosions, the turbo and jet exhausts.
  They start only on a shown prop that has the hardpoint; vehicles still get
  none.
- The smokes carry a `SoundEffect` record. Started as the scripts ask, they
  are now heard as well as seen, where the PC records say the same.
- **The beacon keeps the red smoke.** It stands in for a beacon the port does
  not draw (invented). The original has no colour to correct it to; without
  the smoke she would see nothing. It should go once the beacon and its light
  are drawn.
- **The ranging shell** is left alone: it is a missing effect, not a wrong
  colour.
- The smoke rises upright from where the grenade lies. The original places it
  by the hardpoint, turned with the grenade. **Inferred** as close enough.
- That smoke already in the air drifts off when the grenade is removed, and
  does not vanish, is **Inferred** (`Particles::stop_owned`).
- The colours are the 360's keys. The PC install the port runs from was not at
  hand; that its effects of the same names have the same keys is **Inferred**.
- How the original's lighting changes the keys on screen was not compared.
  The port scales blended particles by an invented 0.85.
- "No other script names one" covers the 511 script listings and names written
  whole. Eight further templates show the same effects (0x8000910E to
  0x80009111, 0x8000AED8, 0x8000AEEB, 0x8000AEEC, 0x8000AEEE); their names are
  unread, and nothing found uses them.

## Verification

- `m2-game`: `an_emitter_is_named_by_its_hashes_as_userdata`.
- `m2-alpha`: `a_thrown_smoke_smokes_in_the_scripts_colour_only`,
  `a_refused_calls_smoke_is_shown_in_its_colour`,
  `the_scripts_smoke_starts_on_her_marker_and_goes_with_it`.
- **Play check.** The smoke starts about 4 s after the throw, not at once,
  and is fed for about 10 s.
  1. Fuel or cash pickup by helicopter (munitions pickup): green.
  2. Supply drop, vehicle delivery, soldiers: light blue.
  3. Transit called with a smoke: light blue.
  4. Cluster bomb, tank buster, gunship, bombing run: red.
  5. The extraction helicopter: red.
  6. A supply drop thrown under a roof, so that it is refused: a thin light
     blue smoke. A cluster bomb refused for enemy anti-air: a thin red one.
     The fuel and cash pickup is tested for neither, so it is not refused.
  7. Artillery or a cruise missile (beacon): still red.

  The log says `emitter: her marker ... starts` and the smoke's hash:
  02f6773f red, 41675d0b green, 6efe9d26 light blue.
