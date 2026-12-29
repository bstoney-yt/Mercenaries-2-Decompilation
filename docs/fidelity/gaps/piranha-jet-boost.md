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
| The press: six pushes in the boat's space, 0.8 s apart (table below) | Recovered data | 0xF40F3ED3, from its listing |
| 0.8 s after the sixth push the boost stops, and only then an 8 s wait starts: ready again 8.8 s after the last push, 12.8 s after the press | Recovered data | 0xF40F3ED3, from its listing |
| On the first run GurCon003 shows "[sfire] Jet Boost" half a second after she takes the wheel, until `lbutton` is pressed or she leaves the wheel. Within 40 m of the sixth gate (`GurCon3_gate_20`) it shows it once more, and takes it down 9 s later | Recovered data | 0xE6DA6592, from its listing; the text `GurCon003.Terms.buttontray` |
| `[sfire]` stands for the left bumper on a pad | Recovered data, for the layout on foot | the pause screen's pad layout on foot (`tControlMap.human`, `Use_Explosive`), as `pad_picture` in `m2-game` `gui_runtime.rs` records. The boat's layout has no row for that button, and the HUD movies' text formatter does not have the word |
| The PC version's key for it | **Unknown** | the port uses the key it already has for `[sfire]`: right click or G. Inferred |

The six pushes (0xF40F3ED3, from its listing; `m` is the boat's mass):

| Push | After the press | Up | Forward |
|---|---|---|---|
| 1 | at once, at the point (0, -0.5, -1.5) | 0 | 50,000 |
| 2 | 0.8 s | 10,000 | 6 m |
| 3 | 1.6 s | 20,000 | 8 m |
| 4 | 2.4 s | -0.5 m | 10 m |
| 5 | 3.2 s | -0.5 m | 6 m |
| 6 | 4.0 s | -0.5 m | 4 m |

In the port `spyhunter` was not in `OBJECT_SCRIPTS`, so it never ran; the
left bumper did nothing in a boat; and no press, of a key or a button, reached
the contract's `Button` events. So on the first run pressing did nothing and
did not take the hint down. By the script it then goes when she leaves the
wheel, or 9 s after it is shown again at the sixth gate. No boost also made
the race harder than the original's. That it stopped anybody from finishing is not shown.

## The change

- `spyhunter` runs (`m2-game` `mission/boost.rs`, `OBJECT_SCRIPTS`). The
  pushes, their times and the wait are the script's own; none is ours.
- The left bumper is `Action::Throw` in a car or a boat too (`pad.rs`), as
  it is on foot. The pad layout has no row for it there. Of the script
  listings we have, only this boat's and GurCon003's name `lbutton`.
- A press of `Action::Throw` goes to the scripts as `lbutton`
  (`mission::play_tick`), not with the PDA open, in a scene of the
  scripts' or in the free camera. Invented: those three exceptions. In a
  scene and in the PDA play still takes the press (`Intent::from_input`), so
  they are choices and prevent no repeat. The free camera leaves the press
  waiting; the key that leaves it gives the press to play in the same tick, so
  the scripts are not told of it then either.
- The touch controls show LB while she drives (`CAR_KEYS`, `touch.rs`).
  Without it the hint named a button a phone with no controller did not show.
  Invented, as all the touch controls are: the original has none. They show the
  same buttons in every vehicle; in a helicopter LB raises it, as on the pad.

In some other cases play withholds the press from her (`Game::step`) and the
scripts are still told: with her controls locked by the scripts, while she gets
in or out, while the place she was put in streams in, and, for the keys and the
mouse only, with a dialog box or the store up (the pad steps the box then).
What the original does in these cases has not been read: **Unknown**.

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
| Speed needed | From the gates' places in a straight line and that clock: up to 18 m/s on average. A bot's Piranha was logged at 37 m/s without the boost (#1442) | Medium: the real way round the shore is longer |
| Losing | Boat destroyed, time out, or the contact or the driver killed: each cancels the contract | High by reading |
| Retry | Loads the save made at the start ([contract-flow-and-hvt-capture.md](../contract-flow-and-hvt-capture.md)) | Medium: not run |

An older bot pass did all 21 gates in 382 s without the boost
([BETA_TEST_PLAN.md](../../BETA_TEST_PLAN.md)). The bot hops when it is stuck, so its pass is weak proof for a
player.

## The nightly failures and issue 907

From the issues and pull requests on GitHub, read 2026-12-29. The runs' logs
were not at hand.

- #907 is no fault of the race. It records slow frames in one night
  (2026-12-01): over 50 ms a tick for 3 minutes and more, 74 ms at worst.
  It is still open as performance work, and was not measured again here.
  Slow frames could still bother a player.
- #906, the contract cancelled in four nights from 12-01 to 12-16, was
  closed into #907.
  - 12-01: the bot was held at place-name regions as if they were the
    contract's bounds (its triage; #916).
  - 12-15: after 8 of 21 gates the bot steered straight at the ninth, over
    the shore, and lost the race. #1442 made the bot go round.
  - 12-16: cancelled 242.7 s in. The cause is not recorded there: **Unknown**.
  - The fourth night is not named there.
- Since #1493 the nightly leaves the timed races to people, so no later
  night says anything about this one.

## Play check

Not yet played. Take GurCon003 for the first time and board the Piranha:

1. "Jet Boost" shows with LB on a pad. Note what is drawn for the keys.
2. LB (on a phone, the LB on the screen), or right click or G on the keys: the
   hint goes and the boat surges for about 4 s. It works again about 13 s after the press. The hint comes
   back for 9 s near the sixth gate; that is the script's own.
3. With the PDA open, the same button does not boost.
4. Finish the 21 gates. Then lose once on time, choose Retry, and boost
   again.
