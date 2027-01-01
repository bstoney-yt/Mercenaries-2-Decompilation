# Missing and wrong sounds, playtest of 2026-12-29

Audio discrepancy · P2 · items 24, 37, 47, 52, 53, 59 and 78 of the playtest.
Traced in the 360's code and data and corrected here. **Nothing on this page has
been heard in the original or in ours running with game data**: the causes come
from code, records and tests. Evidence levels are those of
[the fidelity README](../README.md).

## What was wrong

| Heard | Cause on our side | The original | Level |
|---|---|---|---|
| 37: a sport bike idles and does not pull | The set's row for the throttle going on was never started. The sport bike's engine loop falls quiet as it pulls, its pull is a cue of its own (`a25c431c`) | 0x823685B8 starts event `a99c0571` as the throttle comes over 0 and `3c4e6551` as it goes, for the player's vehicle | Recovered code and data |
| 47: a VZ jeep's brakes sound wrong | A squeal's drawn pitch (2 semitones down to 1 up) was ignored; mixed cues naming several records for one track lost their entry; AI cars squealed as well | 0x82838320 draws the pitch. 0x82368E50 and 0x823696E8 give a wheeled vehicle someone else drives a brake of 0; tanks (0x82369518) brake for anybody | Recovered code and data. Which of the three was heard is not known |
| 53: the handbrake is silent | The road under a car was looked for down from its model's origin. That origin sits at the wheels' feet, so the ray often began at or under the road and found none, and the squeals play on a known surface only | 0x8218ABE0 takes a wheel's own contact | Recovered code; that this was the case in the playtest is inferred |
| 52: a bash lands without a sound | Nothing was posted | 0x8222B2E8 posts `3e57e880` with the sound set of the weapon in hand and the struck thing's `SoundKey` | Recovered code and data |
| 24: no voice from any army but the VZ's | Only the VZ soldiers' template names a chatter table. The rest go by their looks, which was not read | 0x8222D618 finds the table by model, profile and worn part in table `ce6c6125` | Recovered code and data |
| 59: a lamp run over is silent | Knocked loose, it left the list of what stands before contacts were looked for | 0x82163758 and 0x82162BB8 post the same contact for a loose body as for a fixed one | Recovered code and data |
| 78: no cry in a fire | A cry of `Damage` was asked for, and Chris has one such line that can play, which then waits 100 s | Below | Recovered code; the table's rows are read from the data |

## Crying out in a fire

The fire itself is the one who hurts (0x822882C0), so no `Damage` line is due.
What a player says comes from two other events:

- `BB427635` once a fire, as it first hurts something within 100 m and in view
  of the nearest player (0x8220D160). Mattias and Jennifer have lines for it;
  Chris has none that can play, so he is silent there in the original too.
- `982A4F1E` as health falls past 75, 50 and 40 percent and `29C10C91` past 15
  (0x82252150). [damage.md](../damage.md) called these a ridden vehicle's. The
  list it walks, 0x83657FC0, is the players' (`Object.IsPlayerControlled` reads
  it too), and the heroes' tables have sets for both events: a player's own
  health. **Inferred** from those two readings.

## Every vehicle

`--vehicle-sounds-all-check` stands every vehicle on asphalt, pulls away, brakes by
foot and by hand, and prints for each what its data has and what ours plays;
`--vehicle-sounds-check` does so with four of them. It
needs the PC game and has not been run on it here. Of the 58 vehicle sound sets
in the 360's data, by the same rules:

- idle: 47 are heard at a stand; the rest have an engine loop that is quiet
  there, or none that can be found;
- pull: 32 have a cue of their own, 23 only their engine's loop, 3 neither;
- brake: 27 have a squeal, the Capuchin's `c4727a58` among them, and 31 (tracked
  vehicles, boats, aircraft and some others) have none, so silence is right.

The controller sends one brake value, so the foot brake and the handbrake share
the squeal.

It fails on a sound missed, a cue that is not read, and a pull or brake that was
never tried. Four cues the sets name are in none of the 360's cue tables, all of
them searched, and are let pass: `ba71c11c` (the database's empty value),
`809198a1`, `e9db721b` and `1bca9718`.

## Bikes in traffic

Should other bikes in traffic sound like dirt bikes? **By the 360's data, yes.**
A vehicle someone else drives plays its set's row for `fbf9a4b4` (0x82367800):

| Set | Templates | Driven by the player (`82577648`) | Driven by others |
|---|---|---|---|
| `9840173e` | `Sportbike (Civ)`, `Sidecar Motorcycle` | `7be15f8c` | `53d495e6` |
| `b31d855d` (`dirtbike`) | `Chopper`, `Motorcycle`, `Mattias Chopper` | `2c589023` | `dba9ad29` |
| `6e8ca20d` | `Offroad Motorcycle` | `ea88b1fb` | `dba9ad29` |
| `ab7ccb3a` (`tankbike`) | `Tank Bike` | `709d32d8` | `dba9ad29` |

`53d495e6` and `dba9ad29` have the same two recordings (47 and 48 of bank
`88738f5e`) at the same levels and curves, so every bike in traffic sounds alike
and only the ridden one has an engine of its own. Ours plays the same row
(`GameAudio::others_engines`) and was left as it is. Recovered data; which bikes
the traffic sends was not looked at.

## Street lamps and electricity

About 10 of 41 lamp models start effect `d1ad89da`, a short burst of white flash
and sparks with a sound of its own, in their broken state. It is placed at the
**head** of the lamp, 3 to 12 m up; nothing electric is at the foot. Another
state of many lamps lights a small fire of about 10 s at the foot. Data only,
not seen in the original; nothing was changed.

## Still open

- `Suspension_Hit` (`7817a46c`, 35 sets), the gear change, the AI's horn and the
  water event `542013fc` are not played.
- A cue's track that names several records plays the heaviest; the original
  draws one. **Approximated**.
- The contact cues' own level curve (`8ba31cad`) is not read: ours scales the
  gain by the level. **Approximated**.
- A vehicle's time in the air is judged by any wheel; the original goes by the
  last it looked at.
- `Damage`'s event for riding a burning vehicle (`50cf4b79`) is not said.
- The table by looks also gives a person a sound set; that is not read.
- Whether a bash on bare ground is heard in the original is unknown.
