# Traffic log: our road cars, to measure beside the original's

Refs #1755 (traffic drives in the wrong lanes and stops at junctions). The
log changes no behaviour. Evidence levels are those of
[README.md](../README.md).

## Turning it on

`--traffic-log <file>` on any launch that plays the island, or on a scene's
line in a `--scenes` file. Without it there is no log. The file is made new
once a launch. When play starts again in the same launch (a save loaded, back
to the main menu) the log goes on in the same file and `t` runs on; car ids
start over, as other cars. Scenes that each want their own log need a file each.

It covers the cars of the road network (`crates/m2-alpha/src/roads.rs`).
Vehicles that spawners send along a patrol path (`traffic.rs`) have no road
or lane and are not in it.

## The format

One line per car every 0.1 s of game time: at the first tick at or after each
tenth, so `t` can be up to a tick late, and the tenths do not drift. Play runs
in ticks of 1/60 s however often it draws. (A tick longer than 0.1 s would
write one line, not several.) Fields are `key=value`, in this order, with a
space between:

```
t=12.300 car=0xf2000003 road=0x0012b8fc dir=fwd lane=1 at=1234.57,0.00,-987.65 heading=270.0 speed=12.35 want=20.00 held=car_ahead for=1.25
```

| Key | What it is |
|---|---|
| `t` | Game time in seconds since the log was turned on. It stands still while the game does (a menu, streaming). |
| `car` | The car's id, the port's own. One taken away can come again later under its id, as another car. |
| `road` | The entity id of its road in the game's layers. |
| `dir` | `fwd` from the road's first point to its last, `back` the other way. |
| `lane` | The lane it is told to keep, 0 the innermost of those on its side. It is not measured from where it is: compare `at` with the road for that. |
| `at` | Its place, x,y,z in metres (y up), in the world coordinates the port plays in, those of `--spawn`. |
| `heading` | The way it faces, degrees: 0 is +z, 90 is +x. |
| `speed` | Its speed ahead, m/s; below 0 going backwards. |
| `want` | The speed its driver wants, m/s. |
| `held` | What holds it up, below. |
| `for` | Seconds the same cause has held it, 0 for `none`. |

| `held` | Meaning | The 360's reason (0x822B9440) |
|---|---|---|
| `none` | Nothing. A car that stands with `none` is stuck for a reason its driver does not know. | 0 |
| `dead_end` | Near an end of its road with no way on (10 m, less on a road shorter than that) | 1 |
| `in_the_way` | The box just ahead of it meets something | 3 |
| `car_ahead` | A car, or the player, ahead in its lane slows or stops it | 4 |
| `reaction_1` to `reaction_7` | A reaction to a car close ahead drives it ([ai-driving.md](../ai-driving.md)) | none: it runs instead of 0x822B9440. Reaction 2 may drive on with no speed of its own; the port then uses the road driver's, and `held` names what holds that, if anything does |
| `wrecked` | It is a wreck; `want` is 0 | none |
| `taken` | The player has driven it: no longer traffic; `want` is 0 | none |

The reason numbers are recovered code: 0x822B9440 gives one back with the
speed. Of several causes the log names the one that function would: something
in the way; a car ahead that stops it or is off its line; a dead end; a car
ahead it only eases off for. One difference to allow for: the 360 gives 4 for
any car it finds ahead in the lane, however far; the log says `car_ahead` only
when that car lowers the speed asked. The 360's reason 2, its junction's flow
control, cannot appear: the port has none.

## Where the port differs from the mapped notes

Found while adding the log and left as it is. Which of these explains #1755 is
**Unknown** until the two are measured side by side.

| The original | The port |
|---|---|
| Junction controllers (stop sign, lights, yield, turn arms) slow and stop cars before a junction: 0x822B9210, 0x82234B38, [roads.md](../roads.md). Recovered code. | Not ported. `road_driver.rs` gives as the reason that no layer read holds an `RtFlowControl`. By roads.md that record is made at run time from an object's `PopulationFlow` (`JunctionUser_Add` 0x823FFF88), so its absence from the layers does not show there are no controllers. |
| The road cursor turns by a 0.2 chance and a set order of turns, and goes only onto a road that can be entered with a fitting lane, looking for the car's own lane number first (`RoadCursor_NextRoad` 0x822FF590). Recovered code; whether every traffic car goes by this cursor is not settled. | `turn_off` picks evenly among all other drivable roads at the junction and keeps the lane number. It does not check the new road's lanes that way. |
| A turn is laid out from the entry lane to the exit lane with corner points (`RtJunction_TurnPath` 0x822E4D48). Recovered code. | No turn path: a car steers from the old road's end straight for the second point of the new road (`turn_off`, `next`). |
| Lane choice runs only when the follower's count (+0x1BA) has run out, a global flag (0x831341C3) is set and 0x822BA250 counted a lane (0x822AAD80). Recovered code. | `choose_lane` runs every tick. |
| A car ahead that stops it or is off its line is answered before the dead end is looked at (0x822B9440), so one off its line near a dead end still asks half speed. Recovered code. | The dead end is applied first, so it stops. |
| Joining a road, being off it and returning to it are steps of the `CarDriveRoads` task (0x822ABD60). Recovered code. | Not ported (ai-driving.md, checklist 1). |

## Checks

On made-up roads, with no game data: the line and each name
(`traffic_log.rs`), a line per car per tenth at 30, 60 and 144 frames per
second, and the same traffic to the last bit with the log on and off
(`roads.rs`). Not yet run on the island.
