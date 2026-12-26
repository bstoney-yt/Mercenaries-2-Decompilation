# Emplaced guns: a gunner nobody could hit, and a gun that was not there

Seen 2026-12-24 (play test). At an outpost a soldier stood behind a heavy
machine gun, lived through an explosion and kept looking about, while the
game offered "Use Heavy MG". In OilCon002 the anti-air marker on
`Emplaced ZU23 (Driver)` (0x111b68) hung over an empty ring of sandbags.
Changed 2026-12-25; not yet played.

Class: Known deviation. Priority: P1.

Mapped notes it was compared with: [riders.md](../riders.md) and
[soldier-fire-control.md](../soldier-fire-control.md).

## The gunner

He was a crewman of the gun's, drawn at its seat, 0.85 m behind it, and
nothing more. The log has one such line in the minutes before the picture:
rider 0x40000211 on prop 0x111a7e. That he is the one seen is Inferred (the
line gives no place).

| Port before | The 360 | Level | Now |
|---|---|---|---|
| Only vehicles' riders were there to be hit; a prop's rider was a picture | A rider's body stays in the world in a `bIsRiderVulnerable` seat (0x822A0958), where rounds and blasts find it (0x82291B88) | Recovered code | A gunner on an emplaced gun is hit by her rounds and by any blast; at 0 health he is dead to the scripts, his body falls and the seat is empty |
| Every upright gun was offered to her | A seat with a rider is taken (`Seat_IsTaken` 0x8229CD10), its entrance not usable (0x8229E040) | Recovered code | Not offered, by prompt, use key or autoplay, while a living gunner sits there |

Inferred: that an emplaced gun's seat is `bIsRiderVulnerable`. The log now
says what the data has (`rider: ... its gunner`). Also Inferred: his own
gun stops no ray of a blast, with or without the blast's `Detail` (the
satellite bomb's frag has none).

Ours: he falls limp at once where he sat.

He leaves no pickup: the game's `Soldier` script has one killed in a seat
leave nothing (recovered data, `crates/m2-alpha/src/drops.rs`). The script
also counts his death towards every third soldier's pickup; ours does not.

`Object.SetInvincible` on a gunner is only logged, as for anyone but her
([hijack-invincibility-and-occupants.md](hijack-invincibility-and-occupants.md)),
so he can be killed while the scripts hold him. While the scripts hold *her*
invincible, blasts and her rounds still reach gunners. The rule that foes
get out of a vehicle she takes is for vehicles; it does not empty a gun.

## The other kind of gunner

A gun can also seat a soldier by a seat spawner of its own
(`PopulationSimpleSpawner`, [spawners.md](../spawners.md)). He is a full
person, not a crewman drawn at the seat: he looks about and fights with his
own rifle. The log has one: `Emplaced MG DB` 0xd0686, "one is seated",
later "looks about". He too could be the soldier seen; the log doesn't say.
Nor does it say whether that gun stood there for her to man.

| Port before | The 360 | Level | Now |
|---|---|---|---|
| Rounds and blasts hurt him, but his own gun could stop a blast's rays | As for a crewman | Inferred | His gun stops none of them |
| His gun was offered to her | `SpawnerD_Update` 0x822418A8 puts him in the owner's seat (Recovered code), and a seat with a rider is taken (0x8229CD10) | Recovered code | Not offered until he is dead, knocked down or out of the seat |
| With her at the gun, its spawner sent the next one into her | What the spawner does while the seat is hers is not traced | Inferred | It waits until she is off the gun |

A rise-in spawner's one on a gun counts the same (on the 360 his seat is a
helper object's; none is known on a gun).

The log says `placed: emplaced gun 0x... has a soldier at it`, and when he
is off it.

## The missing gun

**Not proven for 0x111b68**: its records can't be read without the game.
What the code shows: a layer's entity with an `Ai`, `AiPatrol` or `Rider`
record of its own, or whose template has AI and no vehicle physics, was
taken for a person and got no model, without a word in the log
(`WorldIndex::add_state_objects`). A crewed gun can be such a one
(Inferred). The 360's layer loader makes each entity once, with its
template's physics, its other components on top (0x823E6AB8 ->
0x82408C30, Recovered code), so a crew takes no gun away.

Now anything with the `Emplacedweapon` label stands whatever crew or AI it
has, and is no person. If this gun is missing for another reason the log
says which:

- `emplaced gun 0x111b68 ...` as its layer comes in: put up in spite of
  its crew's records, left out and why, or a vehicle;
- the `mission: marker ...` line of a marker on an emplaced gun: whether it
  stands, and from where.

The vehicle limit is not the reason: that session's log goes on to load
vehicles after the marker, and has neither a load nor a failed load of
this gun.

## Open

- An AI gunner does not turn or fire his gun. The 360's gunners do
  ([soldier-fire-control.md](../soldier-fire-control.md)).
- His hands looked short of the grips in the picture. The seat, clip and
  hardpoint are the ones the data names; why is not known. The log says
  where the hands and the gun's nodes are
  ([people-placed-round-vehicles.md](people-placed-round-vehicles.md)).
- Soldiers' rounds, her blows and vehicles don't hit him. Blasts still
  don't reach the riders in vehicles' open seats.
- Killing a friendly faction's gunner is not witnessed as a deed.
- A gun with a gunner whose model is not in yet is offered.
- A gun turned over keeps its gunner.
- A gun with both a crewman of its own and a seat spawner would get two
  soldiers: the spawner waits only for her. No such gun is known.

## Play check

1. Attack an outpost with mounted guns: no "Use" at a gun with a soldier at
   it; shoot one gunner, blow up another; each falls, and then the gun is
   offered.
2. OilCon002, the parking roof with the sandbag ring: the ZU23 stands under
   its marker, with its gunner.
3. Send the log.

Tests: `a_blast_kills_the_gunner_of_an_emplaced_gun`,
`her_rounds_kill_the_gunner_of_an_emplaced_gun`,
`a_dead_gunners_body_lies_by_his_gun`,
`a_foe_gunner_killed_at_his_gun_leaves_only_his_body`,
`a_gun_with_a_gunner_is_not_offered`,
`a_crewed_emplaced_gun_stands_and_is_no_person`,
`a_gun_a_spawner_seats_a_soldier_at_is_his_until_he_dies`,
`a_blast_and_her_rounds_kill_a_soldier_seated_at_a_gun`. Not tested: that
`seat_prop_riders` makes the crewman's spot (it needs the game's clips).
