# GurCon001's targets, and the fortress core that was not there

Checked 2026-12-29: can each building of the contract still be destroyed,
now that buildings are worn part by part? Yes, by air strikes and C4 before
and after this note. The fortress could not be brought down by shells and
rockets alone, because its core was missing. Fixed. Not played in either
game.

## The core

The island fortress (entity 0x0008a5b0, template 0x80006242, model
0x0b7cc1b7) has 4000 health, sixteen slices of 100, thirteen small parts of
75, and a core, node `cf37044a`, of 900 passing all on.

| Claim | Level | Source |
|---|---|---|
| Every other part's `InitState` puts it in `PristineState`. The core's shows the core and sets no state; its `DestroyMsg` is handled there | Recovered data | the model's state machines |
| An object's machines start in `InitState` (`InitDestroyedState` if it loads destroyed) | Recovered code | 0x8222D850 |
| Starting there runs that state's entry commands as entering any other does, so the core is shown | Recovered code | 0x82231078, 0x82231380 |
| Of the 1,311 models with part machines, this is the only part that shows something in an `InitState` it stays in and has no `PristineState` | Recovered data | a scan of the 360's `vz.wad` |
| The object dies with its last shown node that has health | Recovered code | 0x82289020 |

`PartStates::entered` knew only a start out of `InitState`, or
`PristineState`. So the core counted as hidden on the intact fortress: its
collision was left out for good, and it was not drawn until some part was
hit. Nothing could strike it, and its 900 health kept the fortress alive.
It now falls back to what `InitState` shows.

## What destroys each target

Measured without a window, with the port's own parser and damage code on the
360's records, state machines and collision shapes (drawn geometry replaced
by its boxes). Not from the original running. A count is hits or blasts of
that damage, the blasts at the middles of the target's shapes in turn.

| Target | Shells or rockets alone | C4, or a 100 damage strike | 200 damage strike |
|---|---|---|---|
| Fortress | before: no; now: 71 shells (23 on the core, 3 on each slice) | before: 27; now: 6 | before: 14; now: 3 |
| Tower 0x0008a5b1 | yes | 3 | 2 |
| Bridge 0x0008a5af | yes | 1 | 1 |
| Barracks (seven, optional) | 2 | 1 | 1 |
| Bunker barracks 0x000c9a1b (optional) | 8 shells, 12 rockets | 2 | 1 |

Bullets, and the blast of a shell without its direct hit, do nothing to
these buildings: their cells in the damage table are 0.

## The jammers

By reading only. Two are placed, 0x00126caa on the fortress and 0x00126ca9
by the tower (template 0x80008248, 60 health, weak to rockets). Each runs
the `AntiAir` script at level `jammer`, which the port runs as it is. With a
hostile driver aboard and the player within 200 m, a designator asking for
that level (the beacon's) is refused. The script takes the jamming off as
the driver leaves the seat; the port puts a dead vehicle's riders out
(`Mission`'s vehicle death), so killing the jammer ends it. The contract's
script also kills the tower's jammer when the tower falls and the jammer
stands in `LR_TowerBase`.

## Open

- A slice stays in its `CollapseState`: the message its collapse animation
  ends with (0xB7DDE7E8) is not sent in the port. So fallen slices still
  carry blasts to the whole. Whether the original's rubble does as much was
  not measured.
- To play: GurCon001, look at the intact fortress and walk its yard and
  roof, then destroy it, the tower and the bridge, once with strikes and
  once with a tank; kill both jammers and call a beacon strike.
