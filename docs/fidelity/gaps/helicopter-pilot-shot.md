# A pursuit's helicopter flew and fired on with its pilot shot

Behavioral discrepancy, found by reading (a study of 2027-01-01), changed in
code. It needs a play check. Only the helicopters a pursuit sends to attack
(`crates/m2-alpha/src/gunships.rs`) are changed.

## The difference, and the fix

| | What | Level and source |
|---|---|---|
| Original | Three tasks steer a helicopter: attack, idle and idle's move. Each ends unless the mind sits in the pilot's kind of seat (3). The attack task also asks for the pilot's fire | Recovered code: 0x822B1250, 0x822AF0E0, 0x822AEDB8; fire 0x822B0578 |
| Original | Whoever leaves the seat has the vehicle's inputs reset: climb, turn, ahead and sideways are 0 | Recovered code: 0x8229EA68, 0x8218C018 |
| Original | Each update notes whether there is a driver. With none, and not on the ground for over 0.5 s, the stick is pushed ahead by a quarter to a half, up to fully to either side, and down by a quarter to a half | Recovered code: 0x8218C370, 0x821A1DC0 |
| Original | The AI's handling record is used unless a player is aboard, so an empty helicopter keeps it | Recovered code: 0x8218BF90, 0x8218BE78, 0x8218C1F0 |
| Original | A helicopter in range stays on the pursuit's list while anyone is aboard. With nobody aboard it goes to the waiting list, as cars and tanks do; boats are not asked for a crew | Recovered code: 0x82236588 (types 1 car, 2 tank, 3 boat, 4 helicopter), 0x82236F80 |
| Ours, before | `Gunships::fly` never looked at the crew: a dead pilot aimed, steered and fired | read, and the tests below |
| Ours, now | With nobody in `seat_driver` no shot is asked for, the inputs are let go and the helicopter counts as driverless. It keeps the AI's handling, its leash and its place in the pursuit's count | the tests below |
| Ours, now | If she is in it and nobody else flies it, her inputs are left alone and it has its own handling. Before, the absent pilot steered over hers | the handling: Recovered code, as above. Who steers: as above |

The flight without a driver was ported before (`empty_wobble`,
`crates/m2-engine/src/physics.rs`); its random numbers are our own.

## Still different, or not known

- **When it starts.** Ours empties the seat at the shot. In the original the
  pilot holds the seat until the death's clip is over, so the last inputs
  stay until then, and that the guns stop at the shot is **Inferred**.
- **An empty helicopter's place in the pursuit.** In the original one with
  nobody left aboard frees its place at once, since only those on the list
  count when more are sent (0x82236F80, 0x822371F8, Recovered code), so the
  pursuit can send another. It then waits to be cleared as other waiting
  pursuers are (0x82236D40). Ours keeps it in the count, and on the 400 m
  leash, until it is wrecked or past that leash, so no replacement comes
  while it is there. Not ported: it needs the waiting list for helicopters
  too. With a gunner still aboard the two agree.
- **Another rider taking the stick.** No such call was found for helicopters:
  **Unknown**.
- **A hard landing.** The original seems to destroy a large helicopter that
  hits hard with no driver (near 0x821A1928); parts of that code could not be
  read (**Inferred**). Not ported.
- **Gunners** of helicopters never fire in ours. Not changed.
- **Helicopters flown for the scripts** go by `Gunships::check_pilots`, and
  transports have no riders to shoot. Not changed.

## Checks

- `a_gunship_whose_pilot_is_shot_falls_silent_and_sinks`: the same flight,
  step by step, as one with its inputs at 0 and no driver; no shot; it sinks
  and drifts (`gunships.rs`).
- `a_gunship_she_flies_is_left_to_her` (`gunships.rs`).
- `a_pursuit_helicopters_pilot_shot_in_the_seat_fires_no_more`: through the
  round that kills a rider and the game's own step (`hijack.rs`).
- `a_gunship_flies_and_fires_on_without_its_gunner`: nothing changes with the
  pilot alive. It passes without the fix too; the three above fail.
- `--gunship-pilot-check` with the player's own data: a real Alouette. Not
  run here, for want of that data.
- **Play check, still needed:** stay wanted until an Alouette or a Coanda
  comes, and shoot its pilot. The log says `rider: ... is killed`. The
  firing should stop, and it should drift ahead and sink to the ground.
