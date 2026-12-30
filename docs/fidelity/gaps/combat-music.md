# Combat music: when it starts, changes and stops

Playtest item 61 (build 81ad223c): no combat music while VZ soldiers shot at
the player in the VZ base. The fields and evidence levels are those of
[the fidelity README](../README.md). **Which of the causes below was met
there is not established**: no log of that play was kept with the report.
**Nothing here was compared with the running original**, neither its sound nor
its timing: the original's side is read from its code and scripts.

## The original (Recovered, 360 code and `MrxMusic`'s calls)

- **Who counts.** Each update every mind that is no civilian's counts itself
  when it is hostile to the player (0x822D9C10, 0x822DD7C8, 0x822EB4E0). It is
  so only while its percept of her is strong (0x822CED18, 0x822D5370): full
  while it sees or hears her, then fading over 15 s (0x822DDF50), so up to
  14.85 s after it lost her. Four groups: helicopter pilots, tank and boat
  drivers, car drivers, everyone else.
- **The level** (0x823625E8, 0x823634E0). A group's value is never under its
  count and falls by 1 a second. Pilots and tank or boat drivers over the
  state's second threshold: 2. The rest over its first: 1. Else 0. `none` and
  `explore` have the thresholds 2 and 0, every other state 0 and 0. So from
  calm it takes **three on foot or in cars, or one tank, boat or helicopter**.
- **Start and stop.** The calm states are weighed every 5 s, the combat states
  every 15 s. Free play has `action` for level 1 and `high_action` for 2; a
  contract's faction has `action` for both. Combat music goes back to
  `explore` at the first weighing with level 0.
- **Calm by itself.** `explore` lasts 30 s, then `none` 15 s, in turn.
  `Sound.AddMusicTransition` takes the kind of way out fourth and the sync
  fifth (0x823422A0, 0x82362C78).
- **Radios** (0x82362E30). A radio puts the score in the state `source`, from
  where one hostile mind is enough for combat music, and ends when the score
  leaves that state.
- **The pause menu.** `pause` interrupts: leaving it, whatever is asked for,
  brings back the state it took over from and its piece (0x82363CE0).
- **Silent there too:** one or two soldiers on foot; special music of a
  contract; the first contract, which turns dynamic music off.

## What differed here, now as the original

1. The kind and the sync were swapped, so every way out was of the kind for
   the action. `explore` never gave way to `none`, and `hijack_success` never
   handed on by the action there was.
2. A radio in reach (25 m, some 50 or 125 m) kept playing over the score's own
   move, so combat music was never heard near one.
3. After the pause menu the score stayed silent until its next change of
   state: in a fight, for the rest of it.
4. A soldier counted for 30 s after losing her, on a scripted run or on his way
   to an alarm for as long as that lasted, and while on to another army. Now
   his time since he last saw or heard her runs on whatever he does, also
   while his side does not fight her (0x822DDF50 fades every percept, hostile
   or not), and he looks for her whatever he does: a mind senses before its
   goals are looked at (0x822D9C10 -> 0x822DB5A8). On to another he sees and
   hears her half as far again as at rest, by his heat (0x822E89B0; the sense
   block's +0x24 is the mind's +0x804, set by 0x822D9C10).

Of these, 2 and 3 can silence a fight with three or more soldiers, 1 and 4
cannot. The log line `music: hostile and aware of her, by group` now also says
the score's faction and state, whether dynamic music is off or the level
locked, and whether a radio plays over it.

## Still not as the original

- The radios' other differences are in [GAPS.md](../GAPS.md) (Radios); its
  remark that the score does not go to `source` no longer holds.
- After the pause menu a piece or song starts again; the 360 goes on from its
  place.
- A vehicle's driver counts when a gunner of it is on to her (Inferred), and
  its passengers do not count; the 360 asks each mind.
- A piece running out is not told to the state machine, so the ways out for an
  ended piece (`mission_success` and `mission_failure` to `silence`) are never
  taken. Such a piece does not come back after the pause menu.
- A soldier knocked down is calm at once here, so he does not look for her
  while he lies; he still hears her. Whether the 360's limp people sense was
  not read.
- One on to her senses her 1.5 times as far here. The 360 multiplies that by
  his heat's 1.5 (0x822E89B0): 2.25 times. Left out, for the same reach
  decides how far he fights and follows her, not only the music.
- His looks for her while busy come every 0.2 s (invented, as his other looks
  here); the 360 looks her over at the pace of her lane.
- Another soldier's word of her (the `smarter` option's, invented) counts as
  seeing her.
- When the music region changes, the new faction is asked for the same state
  anew; the 360 copies the running clocks over (0x82362750).
- A state the scripts ask for plays at once, not on the machine's next run.
  Not so a state that hands on by the action there is (`hijack_success`,
  `hijack_success_resume`): it waits for that run, as in the original.

## Verification

Tests: `a_score_declared_as_the_scripts_do_passes`,
`a_hijack_done_with_nobody_about_goes_straight_to_exploring`,
`combat_music_starts_over_a_radio`,
`after_the_pause_menu_what_it_interrupted_plays_again`,
`a_soldier_counts_for_the_music_until_his_percept_of_her_fades`,
`a_soldier_on_a_scripted_run_who_sees_her_counts`,
`a_soldier_on_to_another_army_who_sees_her_goes_on_counting`,
`a_soldier_s_percept_of_her_fades_while_his_side_stands_down`,
`the_score_hears_of_those_aware_of_her`. With the game's own scripts:
`--combat-music-check`, for differences 1 to 3; it is given how many are aware
of her, so it says nothing of difference 4, nor of what is heard. Needs a play check with sound: be
seen by three or more soldiers, hear the combat music within about 5 s, open
and close the pause menu in it, get away, and hear it stop within about 35 s
of being lost.
