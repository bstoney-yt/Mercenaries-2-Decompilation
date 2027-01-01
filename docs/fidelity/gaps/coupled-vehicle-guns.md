# Coupled vehicle guns fired as one gun

Behavioral discrepancy · P2 · changed in code, not yet played. Closes "Rate of
a chain" and "Kind 0 chains" of
[vehicle-launcher-ammo.md](vehicle-launcher-ammo.md). Read 2026-12-29,
moved onto the main of 2026-12-30. Evidence levels are those of
[the fidelity README](../README.md).

## Original

Level: **recovered code** where an address stands; **recovered data** for the
records, read in the 360's `vz.wad`.

- **The record.** `WeaponCoupling` (schema 0x823F1418) has `PrimaryWeaponName`,
  `SlaveWeaponName` and `Type`, an enum whose two names are `LinkedFire` and
  `AlternateFire`. That 0 is the first and 1 the second is what the code below
  does with the numbers. The type of a chain's first record holds for the whole
  chain (0x823FA280).
- **`LinkedFire` (0).** As a gun fires, it has the next one of its chain fire
  too (0x82283A10; the link to the next one is kept as the gun wakes,
  0x823F8D90). So all of them fire at each shot, each with its own round, clip,
  cone, flash and wait.
- **`AlternateFire` (1).** The chain has one wait and a turn that goes from
  weapon to weapon (0x82283A10). After a shot the wait is the weapon's time
  between shots divided by the number of weapons, counted at 0x823FA280. It
  runs down with the frame (0x8240ADF8).
- **A held trigger** goes on firing a mounted weapon: a pull is asked for in
  every frame the button is down (0x8242E7A0).
- **Everyone's.** The AI's gunners and pilots fire through the same guns
  (0x822C95D8, 0x822AE598 to 0x82283070).
- **The gun box** adds up the clips of all coupled weapons (0x8234D030).

Of the 130 vehicle templates with such records, 41 have a linked chain and 119
an alternating one (30 have both). No weapon of the 61 linked records is a homing one
(`HomingWeapon`); 289 of the 476 alternating records have one. Some, all in the driver's seat:

| Template | Weapons | `Type` | Each: shots a minute, clip | So together |
|---|---|---|---|---|
| `Ka29b (Driver)` | 4 guns | Linked | 450, 600 | 30 rounds a second |
| `Ka29b (Driver)`, `UH1 Attack` | 2 rocket pods | Alternate | 300, 19 | 10 rockets a second |
| `Alouette3 Elite (Driver)`, `Coanda Gunship (Driver)` | 2 miniguns | Linked | 900, 3000 | 30 rounds a second |
| the same two | 2 missiles | Alternate | 60, 1 | the second after 0.5 s |
| `Mi35 (Driver)` | 4 rocket pods | Alternate | 300, 20 | 20 rockets a second |
| `RIB36 (VZ Driver)`, `patrol boat (vz)` | 2 guns | Linked | 450, 300 | 15 rounds a second |
| `SX2150 (MLRS)` | 10 launchers | Alternate | 90, 4 | 15 rockets a second |

## Ours

| | Before | Now |
|---|---|---|
| `Type` | Not read: every chain took turns | Read (`m2_engine::weapons::Coupling`) |
| Linked guns | One round a shot, from each gun in turn | One from every gun at each shot (`mounted`, `Combat::fire_mount`) |
| Alternating pods | One rocket for each whole wait of one pod | The wait divided by the pods (`Mounted::gap`) |
| Cone of fire | One for the whole chain | One for each weapon (`mount_blooms`) |
| An AI rider's linked guns | A clip as large as all of them together, one round a shot | One gun's clip, which all of them use alike |

Two linked guns of one template whose hardpoints a model lacks look the same;
they are told apart by their order, so each still has its own clip
(`ParkedVehicle::coupled`). On a vehicle with a cannon, the count of the machine gun beside
it is that one gun's (`ParkedVehicle::is_machine_gun`), not every weapon's of its
template, as each weapon is made with a clip of its own (0x823F8D90).

Each linked gun plays its own shot, four at once on a Ka-29. In the 360 too
each gun that fired posts its own message (0x82283A10, 0x82287110), and the sound
system makes a sound event of each, from that weapon (0x8235EFA0, 0x82360FA8;
**recovered code**). How many of them are then heard was not traced, nor compared.

It holds for her, her gunners, crews and AI pilots. Enemy helicopters and boats
with such weapons therefore hit harder than before too. A crew's weapon still
fires only with one of its crew at that seat (`manned` in `combat.rs`,
0x822C95D8), linked or not.

## Not ported

- A gun faster than a frame allows: the 360 carries what a shot was late over
  to the next and may fire several in a frame (`Gun_Update` 0x8227F958). Ours
  waits whole frames for mounted weapons, as before. The alternating wait
  itself is not carried over in the 360 either: it is set anew after each shot
  (0x82283A10). A change that carries the late time for her seat's weapons
  should therefore leave alternating chains out.
- The turn is one count for all of a fight's mounted weapons, as before, not
  one for each chain. If two chains fire at the same time, a pod may fire
  twice running. The number of rockets is not changed by it.
- Whether a waiting pod's cone settles as with the trigger held: the port still
  takes it as held up to two waits after its shot (**inferred**, as before).
- An AI crew's lock guides one missile a pull, so of a linked pair of homing
  launchers the second would fly unguided. No vehicle of the game's has such a
  pair (above).
- The machine gun a driver's switch fires beside a cannon (`Combat::vehicle_fire`)
  is one gun with one clip, even if a record links another to it. No vehicle of
  the 360's records is affected (**recovered data**, read 2026-12-31): every
  linked chain of the 41 templates is the driver's own. 30 are helicopters,
  whose drivers fire their mounts, linked ones together. 11 are boats. The
  port's own cannon rule looks at the slowest of all the weapons a vehicle
  mounts, linked or not, and its limit is 120 shots a minute
  (`VehicleSpec::cannon`). On 7 of the boats (`RIB36 (VZ Driver)`, `omen` and
  others) that is the `Mounted Grenade Launcher` at 200, which is not linked; on
  the other 4 (`patrol boat (vz)` and others) every weapon fires 450, as the
  linked guns of all 11 do. So the port gives them no cannon and they fire their
  mounts too. The PC's records were not read.
- **Invented:** the port's own tilt-rotor has its missiles alternate and its
  guns linked, as the game's helicopters do.

## Compared with the original

By reading the program and its records only. No recording or Xenia measurement
of a vehicle's coupled guns was made or found.

## Verification

- `m2-engine` `weapons.rs` `coupled_mounts_fire_in_turn`: a chain of each type
  from its records, its wait and clips.
- `m2-engine` `weapons.rs`
  `a_coupling_record_says_whether_its_weapons_take_turns`: the record's `Type`.
- `m2-alpha` `combat.rs`
  `a_pair_of_guns_coupled_together_both_fire_at_a_pull`: hers and a crew's, and
  a cone each.
- `m2-alpha` `combat.rs`
  `linked_guns_without_hardpoints_each_keep_their_own_clip`: a clip each, dry
  and reloaded.
- `m2-alpha` `combat.rs`
  `a_tank_gunners_linked_guns_each_keep_their_own_clip`: the same beside a cannon.
- `m2-alpha` `combat.rs`
  `ai_crews_and_her_gunners_fire_pods_in_turn_at_the_chains_rate`: an army's
  crew and her own gunner.
- `m2-engine` `standin.rs`
  `the_osprey_fires_missiles_and_guns_and_takes_damage_as_the_ka29`: the
  tilt-rotor's own two chains.
- `m2-alpha` `gamehud.rs`
  `the_gun_box_shows_the_vehicles_weapon_aboard_and_hers_after`: a pair's clips
  added up.
- `m2-alpha` `combat.rs`
  `endless_ammunition_reloads_a_vehicles_launcher_at_the_next_pull`: two pods of
  one a second fire 40 rockets in 20 s, not 20.
- `--coupled-guns-check` (needs the game's files): the Ka-29, the Alouette and
  the UH-1 with the trigger held. Not run here, as the PC files are not on this
  machine.

**Play check.** Get into an armed UH-1 and hold fire: rockets should leave left
and right by turns, ten a second, and all 38 be gone in about four seconds. In
an Alouette with miniguns, both should flash at once and the gun box fall by two
at a time.
