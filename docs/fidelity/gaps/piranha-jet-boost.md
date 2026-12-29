# The Piranha's jet boost, and the boat race (GurCon003)

Read 2026-12-28/29 against main `c02867c6`: the contract's scripts, its
placed objects and texts, and the port's code for each. Nothing was played
and nothing was measured on Xenia. "From its listing" below means a script
of the original, named by its module hash, read and told in our words.

## The fault

The race tells the player to use the boat's jet boost. The port had none.

| Part | Level | Source |
|---|---|---|
| Templates `Piranha` (0x800075D9), `Piranha (Driver)` (0x800075DA), `Piranha (Full)` (0x80009530) and two unnamed (0x80009A1A, 0x8000AC7B) have the object script 0xF40F3ED3 | Recovered data | `ObjectScript` records of the 360's `vz.wad` |
| Its name is `spyhunter` | Recovered data | it sends its net events under that name, which hashes to 0xF40F3ED3 |
| It waits for a player at the wheel (seat `d`), then for that player's press of `lbutton` | Recovered data | 0xF40F3ED3, from its listing |
| `lbutton` is pad code 18, the left bumper | Recovered code | 0x82357328 (the names), 0x82357568 (the test) |
| The press: a push of 50,000 forward at (0, -0.5, -1.5) in the boat's space, then five of 6, 8, 10, 6 and 4 times its mass, 0.8 s apart; ready again 8 s after | Recovered data | 0xF40F3ED3, from its listing |
| On the first run GurCon003 shows "[sfire] Jet Boost" half a second after she takes the wheel, until `lbutton` is pressed | Recovered data | 0xE6DA6592, from its listing; the text `GurCon003.Terms.buttontray` |
| `[sfire]` is drawn as the left bumper on a pad | Recovered data | the HUD movies' text formatter |
| The PC version's key for it | **Unknown** | the port uses the key it already has for `[sfire]`: right click or G. Inferred |

In the port `spyhunter` was not in `OBJECT_SCRIPTS`, so it never ran; the
left bumper did nothing in a boat; and no pad press reached the contract's
scripts. The hint stayed up for as long as she was aboard on the first run,
and pressing did nothing. No boost also made the race harder than the
original's. That it stopped anybody from finishing is not shown.

## The change

- `spyhunter` runs (`m2-game` `mission/boost.rs`, `OBJECT_SCRIPTS`). The
  pushes, their times and the wait are the script's own; none is ours.
- The left bumper is `Action::Throw` in a car or a boat too (`pad.rs`), as
  it is on foot. The pad layout has no row for it there. In a car nothing
  listens for it.
- A press of `Action::Throw` goes to the scripts as `lbutton`
  (`Input::script_button`), not with the PDA open or in the free camera.
  Invented: those two exceptions.

## Not done

- The boost's flames and smoke (emitters at `hp_fx_jetexhaust`) are not
  drawn: see [marker-smoke-colours.md](marker-smoke-colours.md).
- `Sound.SetVehicleEngineBoost` is not heard: `m2-alpha` drops the command.
- The Monster Truck's jump (template 0x80006C99, script 0x14213854, the
  right trigger; MecCon001) is missing in the same way.

## The rest of the race, step by step

Read, and no fault found that would stop a player. "Sure" here is how sure
the reading is; no step was played.

| Step | What was checked | How sure |
|---|---|---|
| Boarding | A climb from the water can end in a passenger's seat; she is then stood on the deck and walks to the wheel (0x822A0C30). The port does this | High: there is a test for the deck |
| Gates | The 21 gates and the finish that the script names are all placed in `vz_state_gurcon003` | High |
| Markers | The next marker and the finish's come from the scripts through natives the port has | Medium: not looked at on screen |
| Counter | "Race to the checkpoint (n/21)" counts gates done, so it starts at 0 | High: the script's own |
| Timer | First run 45 s, +15 s a gate, +12 s from `gate_40` on, where the gates narrow from 30 to 18 m. Later runs are shorter | High |
| Speed needed | From the gates' places in a straight line and that clock: up to 18 m/s on average. In bot rounds her race boat met one crawling at 1 to 3 m/s at 31 m/s, so it does some 28 m/s without the boost (`standing_ahead`, `autoplay.rs`) | Medium: the real way round the shore is longer |
| Losing | Boat destroyed, time out, or the contact or the driver killed: each cancels the contract | High by reading |
| Retry | Loads the save made at the start ([contract-flow-and-hvt-capture.md](../contract-flow-and-hvt-capture.md)) | Medium: not run |

An older bot pass did all 21 gates in 382 s without the boost
([BETA_TEST_PLAN.md](../../BETA_TEST_PLAN.md)); two later nightly runs
failed. The bot hops when it is stuck, so its pass is weak proof for a
player.

## Play check

Not yet played. Take GurCon003 for the first time and board the Piranha:

1. "Jet Boost" shows with LB on a pad. Note what is drawn for the keys.
2. LB, or right click or G on the keys: the hint goes and the boat surges
   for about 4 s. It works again 8 s after that.
3. With the PDA open, the same button does not boost.
4. Finish the 21 gates. Then lose once on time, choose Retry, and boost
   again.
