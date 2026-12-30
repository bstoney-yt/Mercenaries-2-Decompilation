# Shells and rockets: damage over distance, and the player's multiple

Added 2026-12-29. Class: Behavioral discrepancy. Priority: P2. Nothing here
was played, in the original or in the port.

Our tank shells and rockets did their round's flat `Damage` to what they
struck, from any distance and whoever fired them. The original takes off a
drop over the metres flown and multiplies the player's. This is the round's
own hit; the explosion after it has its own rule and is not changed.

## Original

| Claim | Level | Source |
|---|---|---|
| The damage of a hit starts from `Damage`. With `DamageDropoff` not 0 and more than `DamageDropoffStart` metres flown, it loses `DamageDropoff` for each metre past the start, over at most `DamageDropoffStop` metres, and stays at `DamageMinimum` or more | Recovered code | `Projectile_HitTest` 0x82296940 |
| After that it is multiplied by `HeroMultiplier` if the round is a player's (flag 0x80000 at the round's +0x9C) | Recovered code | 0x82296940 |
| The flag is set when the gun's holder is in the player pool 0x83657FA8. An AI gunner's or a soldier's round has none | Recovered code | 0x82298208, 0x82283A10, 0x82286078, 0x82285FE0 |
| Neither rule asks what weapon it is or what was struck. The struck part's cell of the damage table is applied afterwards | Recovered code | 0x82296940, 0x8228D270, 0x8228BFA8 |
| Fields, and what they are when not given: `Damage` 10, `DamageDropoff` 0, start 0, stop 0, `DamageMinimum` 10, `HeroMultiplier` 1 | Recovered code | `Schema_ProjectilePhysics` 0x823EFEF0 |

So the round's own record decides which weapons the rules touch.

**The multiple is not always double.** It is 1.5 for the usual tank shell and
the RPG, 2 for some other shells and the anti-tank missiles, 3 for others.

Recovered data, the `ProjectilePhysics` records in the 360's `vz.wad` (names
where the name hash is solved, else the template):

| Round | `Damage` | Drop a metre | Start | Stop | Least | `HeroMultiplier` |
|---|---|---|---|---|---|---|
| `Tank Shell (Default)` 0x80005696 | 100 | 1 | 25 | 300 | 50 | 1.5 |
| 0x80009b30 | 85 | 1 | 25 | 300 | 50 | 2 |
| 0x80009b2e | 80 | 1 | 25 | 300 | 40 | 2 |
| 0x80009b2f | 400 | 1 | 25 | 300 | 100 | 2 |
| `Blast Cannon Shell` 0x8000a264 | 50 | 1 | 25 | 300 | 40 | 2 |
| `RPG Rocket` 0x80004373 | 100 | 0 | | | | 1.5 |
| `AT Missile` 0x80006b44, `Vehicle AT Missile` 0x80008463 | 150 | 0 | | | | 2 |
| `aa missile` 0x80004379, `Vehicle AA Missile` 0x80008461 | 100 | 0 | | | | 3 |
| Helicopter rockets 0x8000687e, 0x8000aac2 | 50 | 0 | | | | 3 |
| Autocannon shells 0x8000824e, 0x80009b08 to 0x80009b0a, 0x8000af86 | 3 | 0 | | | | 2 |
| Autocannon shell 0x8000af84 | 30 | 0 | | | | 2 |

All five tank shells drop. No rocket, missile or autocannon shell does.

What a hit by the player does, before the damage table's cell:

| Round | Before, any distance | Now, to 25 m | Now, at 45 m | Now, from the distance of its least |
|---|---|---|---|---|
| `Tank Shell (Default)` | 100 | 150 | 120 | 75 from 75 m |
| 0x80009b30 | 85 | 170 | 130 | 100 from 60 m |
| `RPG Rocket` | 100 | 150 | 150 | 150 |

At 90 m the usual shell is therefore weaker than ours was, and the shell of 85
stronger. The count this came from (3 hits at 90 m where ours takes 4) fits
the shell of 85 on a slice of about 120 health with a `Building` cell of 0.4:
40 a hit against our 34. With the usual shell the same slice takes 30 a hit at
90 m, so 4, and 60 from close, so 2.

## Ours

`OwnDamage` in `crates/m2-engine/src/weapons.rs`, from the round's own record,
the formula the bullets use too. `crates/m2-alpha/src/combat.rs` works it out
where a shell or rocket in flight strikes.

| Fired by | Drop | Multiple |
|---|---|---|
| Her tank's main gun, her seat's mounted launcher, an emplaced launcher she mans, her hand launcher | yes | yes |
| A vehicle's AI gunner or pilot, a soldier's launcher | yes | no |

It goes to people, vehicles and the world's objects alike, as on the 360.

The port's own, not the original's:

- **Where the distance is measured to.** Ours is the place struck. The 360
  adds each step's whole length as the step is taken (0x822973D0) and tests
  the hit after that, and then adds the ray's share of the step (0 to 1) as if
  it were metres. Its distance is up to one step more, so up to one step's
  metres of damage less between the start and the least. That depends on the
  frame's length. Bullets in the port already go by the place struck.

## Still different

- **Her bullets' multiple.** The 360 gives it on everything. Ours gives it on
  people and riders, not on vehicles, buildings or props, nor for a mounted
  gun's rounds there. The drop is applied. Left alone: it is no shell or
  rocket, and it would change every gunfight with a vehicle.
- **Lobbed rounds** (a grenade launcher's, `Damage` 25, multiple 1, no drop)
  do only their blast in the port. Their own hit is not dealt.
- **Air strikes.** The 360's ordnance goes through the same hit test and can
  carry the player's flag (0x82391B88). Nearly all have a multiple of 1 and
  none has a drop, so only the ordnance's own hit is in question. Not looked
  into further.

## Not compared

- No run of the original, no recording, no measurement.
- The table is the 360's data. The port runs on the PC's, which was not at
  hand; `rounddrop` (an example in `m2-engine`) prints its values. The code
  takes whatever the data gives.

## Play check

In ChiCon001 or at an outpost, in a tank, at a building that falls slice by
slice. Count the direct hits on one slice until it falls, from about 90 m and
again on a fresh slice from under 25 m. The hits from close must be fewer:
about half as many with the usual shell. The `destruct:` lines give each hit
in brackets (`(75 of kind ...)` at 90 m and `(150 of kind ...)` from close with
the usual shell; 100 and 170 with the shell of 85).

## Tests

In `m2-alpha` `combat.rs`, each firing through the game's own functions at a
wall:

- `a_shells_own_damage_falls_with_the_metres_it_flew`
- `her_shells_and_rockets_do_their_hero_multiple`
- `rounds_neither_rule_covers_do_the_damage_they_did`
