# The hotel by the red tower ignored tank shells

Seen in play 2026-12-24: the hotel with the big VZ flags in Maracaibo, near
2257, 1359, took many tank shells and showed no damage. The log had the
shells' blasts and two broken flags, no line for the building.

Class: Fidelity gap. Priority: P1. **Settled from data and code: the original
damages and destroys it.** Not played in either game for this note.

## The building

Recovered data, read from the 360's `vz.wad`:

| | |
|---|---|
| Entity | 0x000f2770 `OilJob008b_Pristine_Objective 1`, layer `vz_state_oiljob008_b_pristine`, at (2243.6, -33.9, 1355.1) |
| Role | A target of the contract `OilJob008`, a `MrxTaskJobDestroySet`; the layer `vz_state_oiljob008_b_destroyed` holds its ruin at the same spot |
| Template | 0x80006d8b (name unsolved), labelled `Building`, with `BuildingCollapseAnim` |
| Health | 2000 for the whole, `ModifierKey` `Building` |
| Parts | Four slices, the quarters of the tower: `Slice2A`, `Slice2B`, 0x443de524, 0x5e3bcf7b, 600 health each, `DamagePassThrough` 1. Two small parts of 50 health passing nothing on: 0x9b47bf8d (`PropFragile`), 0xbd7008f2 (`Shack`) |
| Flags | Objects of their own (template 0x800097a7, 100 health) standing round it |

A tank shell there has a direct hit of 100 (`RocketLarge`) and an explosion
of 200 over 5 m (`Explosion`). The damage table gives a `Building` 0.4 of the
first and nothing of the second.

## Original

| Claim | Level | Source |
|---|---|---|
| A round's hit damages the node it struck, by that part's own `ModifierKey` | Recovered code | 0x82296940, 0x8228D270, 0x82287CF8, 0x82398B18 |
| The node is the struck shape's, or the nearest above it with a state machine | Recovered code | 0x824276B0; 0x8222D850 marks those nodes |
| A shape under no such node goes by the model's root | Recovered code | 0x824276B0, its walk up ends there |
| A node without `NodeHealth` takes nothing, and nor does the object. So a hit on a shape on no part does nothing, unless the root has health; only a node without a name leaves the hit to the whole | Recovered code | 0x82289020, 0x82187C10, 0x82288868 |
| A destroyed node's part gets a message its state machine acts on; the object takes the pass-through share, or dies with its last shown node | Recovered code | 0x82289020 |
| A blast damages each part with a shape in its radius, each by its own cell, and the whole once if one of them passes damage on | Recovered code | 0x82291640 |
| A state's `SendDamage` deals a share (0 to 1) of the other part's most health, as the script native does; for node 0, of the object's own | Recovered code | 0x8222F748, 0x8222F7C0, 0x823F7F50 |
| Each slice, struck down, collapses, and 0.75 to 1.5 s later sends both slices beside it all the damage they can take | Recovered data | the state machines of model 0xe01ce9f2 |

So the shells' explosions break only the small parts, the direct hits wear
the slice they strike, and one fallen slice brings the whole building down
within a few seconds. The slice takes 15 direct hits of 100. On the 360 it is
about 10 to 12, since a player's shell does 1.5 times that, less 1 for each
metre past 25 ([weapons.md](../weapons.md), 0x82296940).

## Where the port differed

[damage.md](../damage.md) already said buildings worn part by part were taken
whole here.

| Port before | Now | Level |
|---|---|---|
| Every hit went to the whole's 2000 health: 50 direct hits, nothing shown before the last | A hit goes to the part struck, which falls at none | Recovered code |
| A shell's blast did nothing to the small parts | It breaks those in its radius | Recovered code |
| `SendDamage` between a prop's parts was dropped | Dealt to the building's parts, once a weapon has hit it (see below) | Recovered code |
| Nothing logged until the whole broke | A line for each hit that wears a part | Port's own |

The code is `crates/m2-alpha/src/part_wear.rs` (the rules) and
`Destruction::by_part` and `deal` in `destruct.rs`.

Inferred:

- The part struck is told by the place, the port's building being one body.
- A part's blast distance is to its shapes' box along the model's axes.
- A building none of whose shapes stands on a part with health is worn whole,
  as before.

## Still different

- **Direct hits of her tank's shells** are dealt without the range dropoff
  and `HeroMultiplier` above, to buildings, vehicles and people alike. Not
  changed here: it would change every tank fight.
- The island's own placed buildings (no state layer) are still worn whole.
  So are state layer objects not labelled `Building`.
- The shell's linked explosion (`Bullet`, 300 to 40 over 15 m) is not dealt
  to the world. A `Building` takes nothing of it; a `PropFragile` part would.
- Vehicles ramming a building do not damage its parts.
- The scripts keep the nodes' health apart (`m2_game::node_damage`): damage
  from weapons does not show in `Object.GetNodeHealth`.
- `SendDamage` from a slice is dealt only in a building a weapon has hit. If a
  script brings a slice of an untouched one down, its neighbours stay up: the
  two accounts of the nodes' health would count the fallen slice twice.
- The rumble of a collapse is not played for a single slice.
- The verb 0x03e481c0, which passes `DestroyMsg` on to linked objects
  (0x82230840), is not done.

## Not compared

No run of the original, no recording and no measurement. The PC data the port
runs on was not at hand; the numbers are the 360's. Not checked, then:

- that the PC data has the same health records, table cells and part shapes;
- that the hotel shot at is entity 0x000f2770 in the running port. The
  place noted is about 14 m from its middle and it reaches 18 m each side, but
  the log gave the building no line. If it is an object of the island
  instead, this change does not reach it.

## Play check

Fire tank shells at the hotel, all at one corner, then at the neighbour
building at (2243, 1396) (`_maracaibo_bld_corner32x32B`, 1000 health, slices
of 400) or another known to collapse. Expected at the hotel: after about 15
direct hits on one corner that quarter falls, the quarters beside it follow
within two seconds, then the whole. Keep the `destruct:` lines:

```text
destruct: Entity(<id>) part <node> takes 40 (100 of kind <key>): 560 of its 600 health left, the whole had 2000
destruct: Entity(<id>) part <node> takes 40 (100 of kind <key>): 0 of its 40 health left, it falls, the whole had 1429
```

If a shell on the hotel gives no `destruct:` line, the part struck has no
health in the PC data.

## Tests

By hand-made parts and state machines, no game data.

- `m2-alpha` `destruct.rs`, through the calls the game makes:
  `shells_on_one_slab_of_the_hotel_bring_it_all_down`,
  `the_hotels_death_takes_its_standing_parts`,
  `a_shells_blast_at_the_hotel_breaks_its_sign_alone`
- `m2-alpha` `part_wear.rs`: `a_shell_wears_the_slice_it_strikes_until_it_falls`,
  `a_shells_blast_breaks_only_the_small_part_near_it`,
  `a_fallen_slice_brings_its_neighbour_and_the_whole_down`,
  `a_shape_on_no_part_is_the_roots`, `damage_sent_to_node_0_is_the_wholes_own`,
  `a_part_gone_from_view_keeps_nothing_alive`,
  `health_on_a_node_the_model_lacks_keeps_nothing_alive`,
  `a_model_with_no_health_on_its_shapes_is_worn_whole`
- `m2-engine` `part_runner.rs`:
  `a_falling_slice_sends_its_neighbour_damage_once_it_is_due`
