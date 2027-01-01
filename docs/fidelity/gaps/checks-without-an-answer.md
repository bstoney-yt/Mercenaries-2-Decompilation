# In-game checks that could not give an answer

Test tooling, not a fidelity gap · five checks whose runs of late December 2026
ended with no usable answer. **Nothing the game does was changed.**
Everything here is read from our own code and pinned by tests; none of the
repaired checks has been run with the game's files yet. How checks wait and
measure is **Invented**: the original has no such thing.

| Check | Why it gave no answer | Now | Still open |
|---|---|---|---|
| `--slow-push-check` | It waited for the soldier without drawing a frame. His model is fetched as a frame is drawn (`Scene::update`), so it never came | Each step of the wait draws; 90 s by the wall clock. The line says how far his model came | Whether the lane ahead of the jeep is free |
| `--low-health-check` | The mission's start seats her in a speed boat, and that seat lets no hit through (**Recovered code** 0x822889F8). Likely the cause, not seen in a run | She is put ashore, and hurt once she has landed and no script holds her invincible. The line says whether she was ever hurt, and her seat, invincibility and landing | Whether the scripts let her be hurt within the 70 s |
| `--passers-by-check` | Either 120 s of play went by before the city was read, or the scripts had left the game stopped (`WaitForStreaming`), which nothing ends once they no longer run | Both: 240 s by the wall clock with a frame each step, and a stop left on is ended | Which of the two it was: the log has a line if a stop was left on, and the state of loading and landing every 10 s |
| `--walk-over-check` | It looked for 4 m of free ground from her start only | She is put at the nearest place with room, in rings out to 60 m | What is in the way at the start: now told for each of the 16 ways |
| `--vehicle-sounds-check` | Every vehicle one after another, with an answer after the last | A short list: the sport bike, a VZ jeep, a Capuchin and one vehicle whose bank has no engine; without that last one, or if 60 s are not enough to find it, it ends with `FAIL` and "could not judge". `--vehicle-sounds-all-check` takes all. Both end with `FAIL` at 8 minutes, naming what was not reached, and say `FAIL` as soon as one is certain | Where the time goes: now told for each vehicle. Whether the PC game has a vehicle whose bank has no engine |

Two checks wait for files through `check_wait::until`, by the wall clock: the slow
push for the soldier and the passers-by for the street. A step of play takes as
long as the machine needs, so seconds of play say nothing about how long a disk
had. The vehicle sounds have wall-clock limits of their own. The low health check
still waits in seconds of play for her to land where it puts her, 70 s from the
start at most.

The sixth check of the study, for radio songs, failed through a fault of the game
and is not covered here.

## Before and after

The fixes these checks are for are on `main` already. A finished check alone
therefore proves that a fix works, not that it was needed. For that, the check's
commit has to have the fix switched off.

## Tests

- `a_wait_goes_by_the_clock_and_not_by_its_steps` (`check_wait.rs`)
- `the_slow_push_check_wants_him_moved` (`main.rs`)
- `she_is_hurt_ashore_and_not_in_her_seat` (`low_health_check.rs`)
- `she_lands_though_the_scripts_left_the_game_stopped`,
  `the_street_is_waited_for_by_the_wall_clock`,
  `it_passes_with_people_about_and_fails_without` (`passers_by_check.rs`)
- `with_no_room_by_her_the_nearest_place_with_room_is_taken`
  (`walk_over_check.rs`)
- `the_tour_ends_at_its_limit_and_names_what_it_did_not_reach`,
  `a_fault_is_said_as_soon_as_it_is_certain`,
  `the_short_check_takes_its_few_vehicles` (`vehicle_sounds_check.rs`)

The clocks in them are made up; none depends on how fast the machine is.
