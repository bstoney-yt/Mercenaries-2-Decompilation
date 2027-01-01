# Doors, lamps and handlebars of vehicles (playtest items 12, 17 and 30, P2)

Three things a player reported of vehicles: a door animation where there is no
door, brake and reversing lights where an explosion had left no lamps, and
motorbike handlebars that stay still. Read in the 360 program and the 360's
data. **Nothing here has been seen in play.**

## A door that is gone is still opened (item 12)

| What | Source | Level |
|---|---|---|
| Getting in or out she opens a door only if the entrance names one of the vehicle's `Door` records and that door is there | 0x8229DD28, asked by 0x8229F440 (in), 0x822A0958 (shutting it after), 0x822A2298 (out) | Recovered code |
| It is there while any node under its bone is shown; with none under it, while the bone itself is | the same, 0x825CDC38 | Recovered code |
| A door bone the model lacks counts as a door (17 entrances) | the same | Recovered code and data |
| Of 227 pairs of model and door bone with nodes under the bone, no part's state ever switches the bone; 206 have a state that hides all under it | the 360's models | Recovered data |
| Vehicles built without doors (the open jeep, motorbikes, the buggies) name none in their entrances | 1,900 entrances | Recovered data |

- **Ours, before:** the door was gone only if its bone was hidden, which never
  happens. So she opened and shut doors that had been blown off.
- **Now:** `vehicle_door::gone`, the original's rule.
- **Not established:** a door animation on a vehicle *built* without doors. Neither
  the original nor ours has a door step to play there; what is left is the plain
  getting in or out clip. If that is what was seen, the log line says so.
- **Log:** `boarding: into the ...` (or `out of`) ends `door none` for such a
  vehicle and `door torn off, none of its parts shown` for one that lost it.
- A door's bone that the model lacks is still a door in ours too: unchanged.

## Broken lamps light up (item 17)

| What | Source | Level |
|---|---|---|
| Each brake, reversing and head lamp belongs to the part named by its node's parent's parent | 0x82404F10 | Recovered code |
| Once that part's state changes to any but the intact one, the lamp goes out and is dropped for good | 0x822774A8 | Recovered code |
| The driver's inputs then switch only the lamps left | 0x82277020, 0x82276610 | Recovered code |
| 136 models have lamps; nearly every one's part starts intact. On the Valiant each rear quarter carries its own | the 360's models | Recovered data |

- **Ours, before:** braking or reversing showed every lamp of that kind, whatever
  had become of the part it is on.
- **Now:** `vehicle_lamps::broken`, lamp by lamp: one side can be dark, the other
  lit. A dent is enough, as in the original.
- **Inferred:** a part that starts in another state leaves its lamp whole until it
  changes. A lamp whose grandparent is no part (the HMMWV's) never breaks so.
- **Log:** `lamps: X of vehicle N broken, dark from now on: [nodes]`.
- **Left:** the port knows a vehicle's lamps by six node names. Other models have
  lamps under other names, and on the Vanquish the brake and reversing ones look
  swapped. Not changed here.

## Motorbike handlebars stay still (item 30)

| What | Source | Level |
|---|---|---|
| For each wheel the original places one node (`VisPosBone`), turns one by the steering if the wheel steers (`VisYawBone`) and spins one (`VisRotBone`) | `CarPhysTrack`, 0x824157E0 and 0x82415908; the names are `_CarWheel` fields | Recovered code |
| On all seven ordinary motorbikes the node turned is the handlebars', off the axle and two above the tyre. The fork hangs on it. So is the Sidecar Motorcycle's | the 360's models and records | Recovered data |
| It turns about its own y axis, in its place | 0x82415908 calls the y turn 0x825AF4D8 of the three at 0x825AF298, 0x825AF4D8, 0x825AF718 (picked by axis in 0x824249D8), with the node's own rest | Inferred: which turn is called is read, the last product's order is not readable |
| On all eight that axis leans back 24 to 48 degrees from upright, as a steering column does; the other two axes point across and ahead | the 360's models | Recovered data |

- **Ours, before:** a wheel is found by its shape, from the tyre up to the highest
  node still on its axle. That is the lower fork. The bars above it never turned,
  on any motorbike. The earlier correction
  ([motorbike-handlebars.md](motorbike-handlebars.md)) was not for one type only,
  but it reached no bike's bars: its `bars drawn` in the log told the fork.
- **Now:** the front record's `VisYawBone` and all on it turn with the front
  wheel, about the leaning steering axis (`VehicleSpec::steering_column`). The fork
  and tyre go with them, where they turned about the vertical before. On its spring
  the fork moves and the bars do not.
- **Log:** `bike steering parts:` lists the bars' node with the front wheel, and
  `bike hands: ... bars drawn` tells their angle.
- **Left:** the Tank Bike. Its bars are not above the wheel it is drawn with, so
  they stay still.
- **Not checked:** the rider's hands against the bars now that the bars lean.

## Verification

`a_door_torn_off_is_no_door_to_open`,
`a_lamp_is_dark_once_its_part_is_hurt_and_the_others_are_not`,
`a_broken_lamp_stays_dark_while_braking`,
`a_motorbikes_bars_turn_as_its_front_record_names_them`, on made-up models; and where
the game uses them: `she_opens_no_door_that_was_torn_off`,
`a_dented_cars_lamp_is_broken_as_it_is_drawn`,
`a_car_wheel_is_read_with_the_node_its_steering_turns`.
`--bike-bars-check` with the player's own data: six motorbikes' bars.

**Play check:**

1. Get into and out of an open jeep (M151) and a Valiant. Then blow a door off a
   Valiant without wrecking it, and get in and out by that side: no door is opened.
2. Hurt a car's rear with an explosion, then brake and reverse: a quarter that is
   dented or gone has no light. An unhurt side still has.
3. On a scooter, a sport bike and the Chopper, steer both ways: the bars turn with
   the wheel and her hands stay on them.
