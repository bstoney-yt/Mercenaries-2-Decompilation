# Two checks that never saw what they check

Added 2027-01-01. A fault of our own tools, not of play: `--spawn-fade-check`
([vehicle-fade-in.md](vehicle-fade-in.md)) and `--papers-check`
([white-particles-round-the-camera.md](white-particles-round-the-camera.md))
printed FAIL with and without the fixes they were written for. Nothing in play
is changed here, so nothing of the original is claimed beyond those two notes.

## `--papers-check`: no camera

An ambient effect is kept about the camera, and the check never set one.
`Particles::update_terrain` then builds no ground patch and the effect gives
nothing off: `1 effects started, 0 papers in the air`, whatever the drawing
does. In play the camera is set every frame, so the fix was not at fault.

Now the camera is set. The effect is also run a second time with the models'
names left out, where the same papers must come out as squares. Without that,
records that gave no square for another reason would pass.

## `--spawn-fade-check`: two causes, one behind the other

1. **The world stood still.** The check starts when the 10 s of `--mission` are
   over, and from then on nobody runs the scripts. If these are in their
   streaming wait at that moment, `Game::stopped` stays set for good: no step
   passes game time and she never lands. That this is what happened in the two
   rides is **inferred**: it gives their line in a test, but their logs could
   not be read here. Now the scripts are played on until the world is let go
   and a zone of a loaded layer sends vehicles to the street, and only then is
   she put there.
2. **Nobody sat in the vehicles.** Riders are seated by `Hijacks::seat`, which
   the check did not run, while it asks for at least one ridden vehicle. It
   could only have failed. Now it runs it.

Also changed: loading is waited for by the clock on the wall, as play runs
faster than that without a window; a rider counts only if drawn while the
vehicle is past one half and not yet whole; each way of not being judged says
why.

`--passers-by-check` begins the same way and has the first fault too. Not
changed here.

## Tests

- `the_papers_check_sees_papers_and_fails_them_as_squares`,
  `the_papers_check_cannot_pass_without_papers` (`particles.rs`).
- `the_check_plays_the_scripts_wait_out_and_reaches_the_fade`,
  `the_check_fails_what_stands_there_whole`,
  `the_check_fails_when_it_never_sees_a_fade`,
  `nothing_seen_or_too_little_of_it_never_passes` (`spawn_fade_check.rs`).

These run the checks on made-up data. Neither has been run with the game's
files since the repair: there is no install on the machine this was written on.
