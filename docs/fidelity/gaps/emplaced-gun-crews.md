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
says what the data has (`rider: ... its gunner`). His own gun stops no ray
of a blast.

Ours: he falls limp at once where he sat.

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
  hardpoint are the ones the data names; why is not known. PR 1763 logs
  where the hands and the gun's nodes are.
- Soldiers' rounds, her blows and vehicles don't hit him. Blasts still
  don't reach the riders in vehicles' open seats.
- Killing a friendly faction's gunner is not witnessed as a deed.
- A gun with a gunner whose model is not in yet is offered.
- A gun turned over keeps its gunner.

## Play check

1. Attack an outpost with mounted guns: no "Use" at a gun with a soldier at
   it; shoot one gunner, blow up another; each falls, and then the gun is
   offered.
2. OilCon002, the parking roof with the sandbag ring: the ZU23 stands under
   its marker, with its gunner.
3. Send the log.

Tests: `a_blast_kills_the_gunner_of_an_emplaced_gun`,
`her_rounds_kill_the_gunner_of_an_emplaced_gun`,
`a_dead_gunners_body_lies_by_his_gun`, `a_gun_with_a_gunner_is_not_offered`,
`a_crewed_emplaced_gun_stands_and_is_no_person`.
