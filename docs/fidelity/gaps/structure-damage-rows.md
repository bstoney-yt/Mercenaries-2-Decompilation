# Structures damaged by weapons their kind takes nothing of

Playtest, 29 December (item 73): a tower in the VZ base fell to AK fire
alone. Asked for with it: one check of which weapon may damage which kind of
structure.

Class: Fidelity gap. Priority: P1. A fault of this kind is **settled from
data and code**, and fixed. **That it felled the tower of the report is not
shown**: see "The report".

## Original

| Claim | Level | Source |
|---|---|---|
| A round's struck part is the node its physics shape carries, not a place | Recovered code | 0x82296940, 0x8216F090 |
| Its row in the damage table is its node's own `ModifierKey` record, else that of the nearest node above, else the object's record that names no node, else row 0 | Recovered code | 0x82398D48, 0x82398BF8, 0x82398B18 |
| A hit without a `DamageKey` uses the key 0xED057225 | Recovered code | 0x82398FC0 |
| A key the table lacks finds the first row or column | Recovered code | 0x823987D0 |
| That first row and column give a structure nothing of any weapon | Recovered data | asset 0x99C2B81F |
| The damage is multiplied by the cell; under 0.001 it is dropped | Recovered code | 0x8228BFA8, 0x82287CF8 |
| Any object with `NodeHealth` is worn by its parts | Recovered code | 0x8222D850, 0x82289020 |

The table sorts by kind of target, **not by material**. It has no row for
concrete, steel or wood. A concrete tower or wall and a steel wall gate are
all `Building`; a wooden shed is `Shack` (some are `Building`); a steel fuel
tank is `Car`; a chain link fence is `Fence`.

## What was wrong

1. **The wrong record as the whole's row.** `modifier_keys` took a template's
   first `ModifierKey` record. In 275 of 3,481 templates (360 data) the first
   is a part's: a lamp's (`PropFragile`), a fuel can's (`Car`). 106 of those
   took rifle damage through their whole though its own row gives none, 61 of
   them `Building` read as `PropFragile`. With health: 660 placements on the
   island, 324 in state layers. Some shanty sheds were read under a key the
   table lacks, and took nothing of explosions.
2. **The island's own buildings, and objects not labelled `Building`, were
   worn whole**, so a hit on a lamp counted by the whole's row.
3. **Damage with no kind, or on something with no row, was taken in full**
   where the original gives nothing.

## Port now

| Rule | Level | Where |
|---|---|---|
| The whole's row is the record naming no node | Recovered code | `durability::modifier_keys` |
| The cell is the original's lookup, first row and column included | Recovered code | `Destruction::cell` |
| What is worn by part: each hit goes to the struck part's health, and the whole takes the share it passes on | Recovered code (0x82289020) | `Destruction::by_part`, `deal` |
| Which objects are: `Building`s, and those with a part that has a row of its own, on the island as in state layers. The original asks only for `NodeHealth` records | Port's own (Invented) | the condition in `Destruction::by_part` |
| An island object stands as a prop from its first changed part on | Port's own | `Destruction::stand_as_props` |
| A burning object's own ticks are not looked up in the table | As before, not re-examined | `Destruction::burn` |

Inferred: the port's object is one physics body, so the struck part is the
shape nearest the place of the hit. A test shows this gives the struck shape
for a lamp one centimetre proud of a wall, 4 km out. Two shapes that share a
surface could still be confused.

## Guard towers

Recovered data, the template records of the 360's `vz.wad`:

| Towers | Whole | Parts with a row of their own |
|---|---|---|
| Allied short (0x80004DE2) and tall (0x80004DE3), Chinese short (0x80004E18) and tall (0x80004E19) | `Building`, 50 health | Two small ones (nodes 0x17A1EDE3, 0xF59F79C6): `PropFragile`, 50 health each, `DamagePassThrough` 0 |
| VZ (0x80008775) and its five faction versions (0x8000A395, 0x80008789, 0x8000AA4E, 0x80009C15, 0x80009C0B) | `Building`, 100 health | None |
| Oil company (0x800076D7) | `Building`, 200 health | None |

The body of an Allied or Chinese tower (node 0x501D5FD7) has 50 health, passes
all damage on, and has no row of its own, so it goes by the whole's. By the
code above a rifle round therefore does nothing to any of these towers, and on
the Allied and Chinese ones it can break the two small parts.

Before, the port read those four by their first record, a small part's, and
two rounds of 25 felled them. Now they follow the data like everything else.

## The report

The VZ guard tower (template 0x80008775, 100 health) and alarm tower
(0x80008773, 50 health), and the VZ walls, have a single record, `Building`.
They were read rightly before, and took nothing of an AK. So the fault above
does not explain a VZ tower falling, unless the tower was another kind. The
play log has no `destruct:` line for it. Cause: Unknown.

## Still different

- Objects with `NodeHealth` that are not labelled `Building` and have no part
  with a row of its own are still worn whole. Their row is the same; what
  differs is the share passed on and parts falling one at a time.
- What blows up on dying is worn whole.
- An `Explosive` (fuel tank, barrel) with no row, or hit by a kind the table
  lacks, still takes all of it (`Combat::on_explosive`).
- Without a damage table at all (none read) the old rule stands.
- Vehicles ramming do not damage parts.

## Not compared

No run of the original, no recording, no measurement: that these towers stand
rifle fire is read from its data and code, not seen. The port reads the PC
data, which was not at hand: that its records are in the same order as the
360's is assumed.

## Tests

By hand-made templates and parts, no game data.

- `m2-engine` `durability.rs`:
  `a_templates_row_is_the_whole_ones_not_its_lamps`
- `m2-alpha` `destruct.rs`:
  `each_kind_of_structure_loses_what_the_table_gives_each_weapon` (concrete
  tower and wall, steel gate, building, bunker, fuel tank, steel container,
  wooden shed, fence; nine weapon classes; rounds and blasts; on the island
  and in a state layer; on the body and on its lamp),
  `the_guard_towers_stand_rifle_rounds_that_break_their_small_parts` (the four
  Allied and Chinese ones, on the island and in a state layer),
  `what_the_table_does_not_know_does_a_structure_nothing`,
  `one_of_the_islands_buildings_comes_down_a_part_at_a_time`,
  `a_barrel_with_a_row_burns_down_all_the_same`,
  `a_round_wears_the_shape_it_struck_beside_another`
- In the game, over the player's own data: `--structure-check`. It also shoots
  the Allied and Chinese guard towers that stand on the island itself. No tall
  Allied one does (they are all in state layers), so that one has only the
  test above.

## Play check

With the AK, shoot an Allied or a Chinese guard tower: its two small parts may
break and the tower must stay standing. Then, at the oil company's base, its
guard towers and alarm towers, a wall, the wall gate, a chain link fence and a
wooden shed: none may fall, lamps on them may break. Keep the `destruct:`
lines of anything that falls.
