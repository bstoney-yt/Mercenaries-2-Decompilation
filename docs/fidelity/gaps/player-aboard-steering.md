# Steering, damping and boost with the player aboard (issue 1752)

A motorbike turned far too sharply under her. The cause: the original does
three things to a car or motorbike while a player's character rides it, and
the port did none of them. This follows
[motorbike-steering.md](motorbike-steering.md), which had left the cause open.

## Original

All read from the 360 code unless marked. "Aboard" is the byte the car's
vtable slot +0x30 returns (0x8217DC30), set as its riders change
([camera.md](../camera.md)).

1. **The pad.** The car's handler (0x8242FCC0) posts the left stick across
   after `Pad_StickToCircle` (0x8242DED8): x times (1 - r + √2), at most 1.
   Before it, the stick has the pad reader's dead zone (0x8285A770), as the
   camera's stick has. **Inferred** for the left stick: its bytes are filled
   by the same reader, and a quarter push asks nothing, as measured.
2. **The car's input** (0x82189AC8), player aboard only: a push under 0.6 is
   halved; from there it rises in a line from 0.3 to 1 at a full push.
3. **The car's step** (0x8219EBF0) with a player aboard also runs 0x8219D0B8,
   with at least half its wheels on the ground:
   - `LinearDampening` slows it along its own ahead axis;
   - `AngDampeningX`, `Y` and `Z` damp its spin about its sideways, up and
     ahead axes, by its level speed's share of `LowSpeedLimit` (at most 1);
   - `LowSpeedSteerBoost` turns it about the ground's normal by throttle x
     steering x (1 - that share squared): in a forward gear, off both brakes,
     all its wheels down, on ground it stands on in full. It eases in (0.975
     of the way kept each 1/60 s) and out faster (0.9);
   - with the brake over 0.9 in a forward gear, its spin gains steering x
     speed (at most 20 km/h) x 0.025 a second;
   - all per kilogram, so against `InertiaTensorX`, `Y` and `Z`.

   The defaults are 0, 0.5 for each axis, and 0 (0x823EB210).

## Cars are affected too

The test is for the player, not for a motorbike. Every `_CarPhysicsV2`
vehicle takes this step, so her cars and trucks are shaped and steadied by
their own records. An AI's car is not, nor is a tank, a boat (its handler
0x824301A0 posts the stick as it is) or a helicopter.

## Ours

`crates/m2-alpha/src/car_pad.rs` (1), `PlayerCar::steering` in
`crates/m2-engine/src/tuning.rs` (2), `steady_player_car` in
`crates/m2-engine/src/physics.rs` (3), switched by
`Physics::set_player_aboard` from her seat, a gunner's or passenger's too.
Every vehicle is told each tick, before any AI drives (`tell_aboard`,
`crates/m2-alpha/src/game.rs`), so one she leaves loses it at once, a
pursuit's car too.

A key asks for a full push, which neither (1) nor (2) lessens. What the PC
game did with keys is unknown; (3) steadies the bike on keys as well.
The autoplay steers by an angle and has no stick, so it asks for the push
that gives that angle (`PlayerCar::push_for`): the port's own, not the
original's.

## Measured

2026-12-26, the Chopper in PmcCon001, the same raw stick held right for one
second; the original in Xenia, "before" the published build. "Now" is
headless, not played: a bike with the Chopper's steering, balance and damping
as read from the original's memory. Its wheels' distances, back tyre's grip
and torque were not read, so they were chosen to make it ride as "before" was
measured (33, 79, 41 and 96 deg/s for the four pushes), not from the original's
turns.

| Push | Original | Before | Now | Off |
|---|---|---|---|---|
| quarter, 21 km/h | 0 deg/s | 1 | 0 | none |
| half, 21 km/h | 9 | 36 | 7.0 | -22% |
| full, 21 km/h | 59 | 88 | 53.8 | -9% |
| half, 50 km/h | 9 | 36 | 7.5 | -17% |
| full, 50 km/h | 57 | 96 | 54.6 | -4% |

One second after letting go (full, 21 km/h): the original 11 deg/s, before 28,
now 13.

| Push | Most wheel angle, deg: original / before / now | Most lean, deg: original / before / now |
|---|---|---|
| quarter, 21 km/h | 0.0 / 0.2 / 0.0 | 0 / 0 / 0 |
| half, 21 km/h | 3.1 / 5.6 / 2.3 | 3 / 16 / 2 |
| full, 21 km/h | 27.0 / 15.9 / 18.9 | 18 / 22 / 19 |
| half, 50 km/h | 2.5 / 4.2 / 1.7 | 3 / 17 / 2 |
| full, 50 km/h | 20.5 / 12.2 / 14.5 | 20 / 28 / 21 |

Without the damping the full pushes come to 97 and 96; without the boost the
one from 21 km/h comes to 42.

## Open

- The half push was still 17 to 22% low in the headless ride. **Found
  since:** the front spring lies along the raked fork
  ([motorbike-half-push.md](motorbike-half-push.md)). The rides measured
  there use the bike's whole record, so they replace the "Now" columns
  above.
- **The original's wheel angle** was reported as 27.0 and 20.5 degrees on the
  full pushes against 18.9 and 14.5 now (the half pushes the same way). The
  recorded curve fits the port's
  own easing, 1.4 times larger, about 1 / `SteerMaxAngle`: what was recorded
  looks to be the wheel's share of its lock, not radians. **Inferred.** If so
  the angles agree and the wheel never turned further. **Settled since:** they
  were degrees of the angle the wheel is drawn at, which goes past the wheel's
  own at speed ([motorbike-hands-scale.md](motorbike-hands-scale.md)). The
  wheel itself was then measured at 19.0 to 22.2 and 13.0 to 15.6.
- Not ported from 0x8219D0B8: what it does while the car slides on its
  handbrake (car +0x50 over 0.1: pushes, a turn, less damping about the up
  axis). Its extra gravity needs half the wheels down, where the port's needs
  more than half.
- Not ported in full: her car's own push along its axles (0x8219C7A8, in
  place of 0x8219C518, which every other car has since
  [car-push-with-no-player.md](car-push-with-no-player.md)), with its wheel spin (`DonutSidePower`, `DonutBoost`). In
  reverse it fades by `ReverseMaxSpeed`.
- Not measured: other bikes, cars, keys, the left side, 70 km/h and over.

## Verification

`a_push_asks_what_the_originals_wheel_showed`,
`the_chopper_rides_as_our_old_build_was_measured`,
`a_player_on_the_chopper_turns_it_as_the_original_at_any_frame_rate`,
`a_player_steers_both_sides_alike_and_a_full_push_whole`,
`a_players_car_loses_its_spin_by_its_record`. In play: ride the Chopper and a
sport bike with half and full pushes, then keys, and a car, and keep the
`bike data:` lines (which now give these fields) and `bike steer:` lines.
