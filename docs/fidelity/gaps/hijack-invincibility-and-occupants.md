# Hijack: script invincibility and everyone else aboard

Functional bugs, seen in play on 2026-12-24. Changed, **not yet play
checked**: nothing here was run with the game's data. Evidence levels are
those of [the fidelity README](../README.md).

## Invincibility

1. **Original:** the hijack's scripts hold the hijacker, the crewman and the
   vehicle invincible, reason "Hijack", until it ends (from samples,
   [player-hijack-and-melee.md](../player-hijack-and-melee.md)). The reasons
   are bits of one mask an object (`DamageFlags_SetInvincible` 0x8228C880);
   any that is set holds (`DamageFlags_IsInvincible` 0x8228CA80), and the
   damage code (0x822889F8) then takes nothing (recovered code).
2. **Ours, before:** the hijack's scripts run in a script host of their own.
   `hijack.rs` `follow` carried out only `Command::Hijack` and dropped the
   rest, `Command::Invincible` too, so the combat code was never told. Only
   the contract scripts' host reached `Combat::invincible`. In the play log
   (a Scorpion90) the command is there, rounds go on hitting her, survival
   mode takes the health clamp off, and she dies.
3. **Ours, now:** `Combat::hijack_invincible` beside `Combat::invincible`;
   either holds (`Combat::untouchable`). Kept apart, so survival mode's own
   release after 3 s doesn't end the hijack's. The hijacked vehicle takes
   nothing either (`Combat::hijack_vehicle`). The hit of a vehicle sinking
   under her (`sank_out`) now asks too.
4. **Invented:** a hold still on when the hijack ends is let go with it,
   since those scripts stop being run then. In the logs they always let go
   first.
5. **Still different:** `Object.SetInvincible` on anyone or anything else
   is still only logged. The AI ignores a hijacker (`Ai_PerceptSkipsHijacker`
   0x822ED930, [riders.md](../riders.md)); ours go on shooting at her.

## Everyone else aboard

1. **Original:** the scripts deal with one crewman, the driver (from
   samples: only he is let go, taken out of his seat and killed). The rest
   leave by their own minds: at each think a passenger or a gunner with a
   hostile boarder (relation below -33) takes goal `exit` at 9.0, first of
   all but a forced one (`Mind_RefreshVehicleState` 0x822D8F10,
   `Mind_HostileBoarder` 0x822C2560; recovered code,
   [scripted-mind-setup-and-hearing.md](../scripted-mind-setup-and-hearing.md)).
2. **Ours, before:** taking a vehicle by the use key had this rule
   (`ride::board`); a scripted hijack removed the driver and nobody else.
   The bank truck's gunner would have been missed by either: his seat,
   `SeatLink` 47c8bcd3, has no known name, so the crew list has it in hex,
   and `ride.rs` hashed the hex text.
3. **Ours, now:** both use `ride::foes_aboard`. A completed hijack puts them
   out where the use key's path does (`Game::foes_get_out`), and hex seat
   names are read (`hijack::seat_hash`). A foe put out fights instead of
   running (**Inferred**: out, he is a hostile mind like any other). Friends
   and neutrals stay; after a failed hijack everyone does.
   - One the contract's scripts seated is no exception, as on the 360. The
     mission brings that very person out, at their seat's exit, and the
     scripts hear of it (`scripts_foes_get_out` in `mission.rs`). Taking
     the vehicle by the use key does the same; before, a second one stood
     outside while the scripts' own stayed aboard.
   - **Also changed:** a hostile soldier pulled from the wheel by the use key
     now fights too, where every driver ran. The code read is about
     passengers and gunners only, so for drivers this rests on the inference
     alone. Civilians, and factions at peace with her, run as before.
4. **Still different:**
   - They are out at once, with no exit clip, and the vehicle's own crew all
     by the driver's door; the 360's take their own exits.
   - Who is hostile is the faction's by template name, not the relation.
     While she passes for one of theirs they stay.
   - `AiLimits` `NoExitVehicle` is not looked at here.
   - The scripts are not told that a vehicle's own crew (not seated by them)
     got out, by either way of taking it.
   - A driver the scripts seated is still handled as before: by a scripted
     hijack's own scripts, or put out by the use key as any driver.

## The tank's cannon

She sat in the tank counted dead, and its cannon would not fire. That she
was counted dead is the likely reason (**Inferred**), and she no longer dies
that way. The cannon itself was not looked into or tested.

## Tests

Synthetic data. Each of these fails with its part of the change taken out:
`nothing_hurts_her_while_the_hijack_holds_her_invincible`,
`a_hold_the_hijack_leaves_on_ends_with_it`,
`a_hijack_puts_every_foe_out_of_the_vehicle` (`hijack.rs`),
`a_foe_in_a_seat_known_by_its_hash_gets_out_too` (`ride.rs`),
`the_scripts_own_riders_are_theirs_to_bring_out` (`ride.rs`),
`a_foe_put_out_stays_to_fight` (`npc.rs`),
`those_put_out_stand_beside_the_vehicle` (`game.rs`),
`a_foe_the_scripts_seated_gets_out_of_a_vehicle_she_takes` (`mission.rs`),
`sinking_does_not_hurt_her_held_invincible`,
`an_unkillable_vehicle_is_hurt_but_not_wrecked` (`combat.rs`).

## Play check

- Hijack a crewed tank under fire. Her health should not drop between the
  log's `hijack: the scripts hold her invincible: true` and `false`. Then
  fire the cannon.
- Hijack an armoured truck under fire (OilCon002). The log should say
  `foe(s) get out of the ...` with the VZ Heavy; he should stand outside,
  armed and fighting, and the back be empty. The hostage must stay aboard.
- Take a vehicle in which a contract seated a VZ passenger or gunner: the log
  says `the scripts' ... gets out of ...`, and one of him stands outside, not
  two.
- Fail a hijack on purpose: she can be hurt again afterwards.
