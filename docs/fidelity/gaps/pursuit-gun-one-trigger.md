# A pursuit's gun fired twice over, and with nobody at it

Changed 2027-01-01; not yet played.

Class: Functional bug. Mapped notes it was compared with:
[soldier-fire-control.md](../soldier-fire-control.md),
[unmanned-guns-fired.md](unmanned-guns-fired.md) and
[vehicle-gunner-wander.md](vehicle-gunner-wander.md).

## The difference

| | What | Level and source |
|---|---|---|
| Original | A mind has one fire control, at its +0x5C. Its task runs it once a think: `TurretAttack` 0x822B7C10, `CarAttack` 0x822ACB28, `TankAttack` 0x822B6508, `BoatAttack` 0x822A9750, all to `FireCtl_Think` 0x822C95D8 | Recovered code |
| Original | It fires the weapon in the mind's own slots, which are filled from the seat the mind's person sits in | Recovered code: 0x822EE6D8 |
| Original | A pursuit gives each of its units a goal, her, and fires nothing itself | Recovered code: 0x82236F80 |
| Ours, before | Two routines fired the gun of a pursuit's car, tank or boat, each with its own bursts, clip and wait: `Combat::crews_fire`, as for any army's vehicle, and `Combat::pilots_fire`, on the pursuit's order | Measured, below |
| Ours, before | `pilots_fire` did not ask whether anybody sat at the gun | Measured, below |
| Ours, now | `crews_fire` alone fires it, and only for somebody in its seat. The pursuit names the target (`pursuers::Ask`) | `crates/m2-alpha/src/combat.rs`, `pursuers.rs` |

Rounds in 10 s of the game's own step, a made-up gun of 450 a minute
with bursts of 3 s and pauses of 0.5 s, 30 m from her. The same whether she
was on foot or driving:

| | Before | Now |
|---|---|---|
| Car or boat, gunner at the gun | 118, in pairs in the same frame | 59 |
| Tank, gunner at the gun | 112, in pairs in the same frame | 56 |
| Car or boat, nobody at the gun | 59 | 0 |
| Tank, nobody at the gun | 56 | 0 |

## Why it is `crews_fire` that stays

Only it turns the gun to her, waits for a homing gun's lock, and has a
bullet strike her on foot: `pilots_fire`'s bullets never did her harm unless
a vehicle of hers took them. It also knows who sits where.

What the pursuit's routine did for a gunner's reach is kept: while the
pursuit's own tests of distance, bearing and sight lines are met, he fires
without `crews_fire`'s stricter look for a clear line. Rate, bursts, pauses,
clip, lead and wander are the same rules as before.

## What follows, and how sure it is

- **She comes before any other foe** of a pursuit's gunner while the pursuit
  has her in his sights. Inferred, from the pursuit's goal having priority 12
  (0x82236F80, 0x82DE895C); ours shot at both by turns.
- **The pursuit's rounds count as an army's**, as any crew's do. Before, half
  of them counted as hers when they hit people. Ours; no claim on the 360.
- **A car a soldier took to chase her** has him at the wheel and nobody at
  its gun, so that gun is silent. It follows from 0x822EE6D8; whether
  the 360 puts a second soldier at it is Unknown.
- **A seat its template gives no rider** is silent on a pursuit's vehicle too,
  as on any other ([unmanned-guns-fired.md](unmanned-guns-fired.md)).

Not changed: how wide a gunner misses, the flight of his rounds, how
pursuits send their cars and end, the pursuit's gunships (fired by
`pilots_fire` alone: `crews_fire` skips helicopters), other vehicles' crews.

## Open

- A pursuit's gunship does not ask whether its pilot is alive before it fires.
  Not looked into.
- How a pursuit's vehicle drives still counts armed seats, manned or not
  (`rider_list`, `pursuers.rs`).
- Once the pursuit's sight lines are blocked, `crews_fire` holds its aim for
  up to 5 s, as before. How the 360's clear line (0x822C9250) and its 5 s work
  together is not traced.

## Checks

- `a_pursuits_gun_is_fired_by_its_gunner_alone` and
  `a_pursuits_gun_falls_silent_with_its_gunner`
  (`crates/m2-alpha/src/game.rs`), through the game's own step; both failed
  before.
- `a_pursuits_gunner_fires_when_the_pursuit_has_her_in_his_sights`
  (`combat.rs`): his reach.
- `--pursuit-gun-check` with the game's data: the M151 gun jeep with its
  gunner and then without. Not yet run with it; its scene with a made-up jeep
  failed before and passes now.
- **Play check:** get into a pursuit by the Venezuelans on a road and let a
  gun jeep come near. It should fire bursts of single rounds. Shoot the
  gunner, leaving the driver: the jeep drives on and its gun is silent.
