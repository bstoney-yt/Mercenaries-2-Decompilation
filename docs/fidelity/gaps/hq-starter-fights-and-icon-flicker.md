# Fiona fights in the HQ talk, and her icon flickers

Seen in play on 2026-12-29 (build 81ad223c); corrected 2026-12-30, not yet
played. Replaces the work of PR 1935 and PR 1954. Class: port fault, both.
Evidence levels are those of [the fidelity README](../README.md).

In the talk after a lost wager (PmcCon031) Fiona fired a pistol at the player
without stopping, side-stepped, struck, and a Venezuelan soldier's voice was
heard. The blue round icon over her at her desk flickered.

## Causes

**The fight.** For a talk the scripts take the HQ's starter out of her seat
(`Vehicle.Exit`) and put her at her spot (`Object.SetTransformToObject`). Her
model was in already, as she had been drawn at her desk, so our handling of that
move brought her in through `People::bring_scripted`, written for a soldier
delivery's soldiers. That made everyone it brought in a soldier who fights the
player, with their template's gun: hers is the `Pistol`, whose sound set is the
d48c7d34 of the log. `People::refresh_sides` changes only those of an army, so
she stayed one, and `People::stand_scripted`, which stands such a starter
unarmed, found her in play and left her so.

**The voice.** A soldier on alert whose own tables have no line gets our stand-in
shout, and that is always from the Venezuelan soldiers' sets
(`sound::VZ_SOLDIERS`). That this was the line heard is inferred: that log did
not name who gave such a shout. It does now. Since that play a person's looks may
give them a chatter table of their own
([playtest-1229-missing-sounds.md](playtest-1229-missing-sounds.md)); whether
Fiona's do was not looked at.

**The icon.** After the talk the scripts seat her again (`Vehicle.Enter`). Our
handling took her for a passenger of a vehicle, and `ride_along` puts those at
their vehicle's origin, ten times a second. She is also a starter drawn in a
prop's seat, whose place goes back to the scripts each frame. So the object the
icon follows went between the building's origin and her desk.

The two are linked: both come from the same exit and entry of one talk. As a
passenger she left her seat the next time by another way, which did not bring
her in as a soldier. That fits the fight not coming back.

**That it was she, by this way.** The play's log gives the shooter as number
0xb04ac5ca at (3795.6, 450.1, -3854.1). That number is made from the exact place
someone came in at and the way they faced. The interior's layer
(`vz_state_pmcinterior`) has a spot of its own at (3795.594, 450.06, -3854.094),
turned 0.58 rad (recovered data); that it is her briefing spot is inferred from
the hero's spot facing it. One who comes in there facing 0 gets exactly that
number. `bring_scripted` has them face 0; `stand_scripted` would have had her face
as the spot does. So the shooter came in through `bring_scripted`, at the talk's
spot.

**How the wager gets there.** The interior's script starts the starter's talk by
itself as the interior comes in, if a wager was just settled: it takes her out of
the seat, and in the same step the briefing puts her at the spot, turns her
physics off, and plays the wager's scene (recovered data: `WifPmcInterior`,
`MrxBriefing`). Nothing in it makes her hostile.

By the code a lost wager is not needed for the fight: any first talk after the
interior came in, with her model loaded, would do. Why it was not reported from
one before is **not known**, nor is why her hits did no damage: the port drops a
hit on the player while down, held invincible by the scripts, or shielded by a
seat, and the log said nothing of it. It does now.

## The original and the port

| Behaviour | The original | Level | The port now |
|---|---|---|---|
| Who fights the player | Sides with no relation record are at 0, or 100 if both come from the same one (`Relation_Get` 0x822F0440); hostile is below -33 (0x82163CE0, [ai-minds.md](../ai-minds.md)) | Recovered code | One the scripts bring in fights if their army does, or as a mission's target, but not while the player passes for one of that army ([provoked-faction-and-disguise.md](provoked-faction-and-disguise.md)). Of no army: only as a mission's target |
| Fiona's own side | Her template's army was not read | **Unknown** | Taken as none, from her template's name (inferred) |
| The starter in a talk | The briefing script turns physics off for both, plays idle and talk clips and the speaker's own lines, and restores them after. The wager's scene starts the same way. It gives no order to fight | Recovered data (`MrxBriefing`) | She stands at her spot; the scripts' clips and lines as before |
| Her gun in a talk | The script disarms the starter unless they are the HQ's boss, which Fiona is. Whether her pistol shows was not seen | Recovered data; the look **unknown** | None in her hands (inferred, as it already was where she came in by `stand_scripted`) |
| Where she sits | Seating one (0x822A03F8, which `Vehicle.Enter` 0x82347558 reaches) links them to the seat's owner with the node its seat record names (0x8229B580, store 0x83656008). The pass over linked objects (`Hib_UpdateFrame` 0x8225AE18, through 0x8225DC50) then puts them at that node as the owner's model is posed, or at the owner's own place if it has no such node (0x8225D6E8). Read in the code for this note; [chatter-manager.md](../chatter-manager.md) has only that linked objects move with their parent | Recovered code; that the node is the seat's hardpoint is inferred | At her seat only, no longer also at the building's origin |
| The icon | It follows its object (`Marker_Update` 0x82382578, [hud-markers.md](../hud-markers.md)), so it is as steady as she is | Recovered code | The same; the icon's own code is unchanged |

The original was not run for this, and nothing was measured on it.

## Who else it touches

- The three recruits, who sit in props the same way: both corrections.
- Anyone else of no army the scripts bring into play on foot (a hostage or a
  follower let out of a vehicle, a passenger set down): they no longer fight the
  player. The rest stays as the port had it while they were soldiers: they do not
  run from danger, are no civilian unless their labels say so, sense what is
  about them, and falls hurt them (`Npc::steady`). What the original has these
  people do in danger was not read, so that they stand firm is **inferred**.
- An army's soldier the scripts set down fights at once only if the army is
  hostile. Before, `refresh_sides` put that right later.
- An emplaced gun's gunner, of an army, is handled as before.

## Checks

- `the_hqs_starter_stands_unarmed_for_a_talk_and_then_stays_at_her_seat` takes
  stand-ins of the interior and the spot through the wager talk's orders and 5 s
  of the fight. Without the fix she fires 15 times, side-steps, strikes, and has
  the play's number.
- `the_shooter_of_the_play_came_in_at_the_talks_spot_facing_no_way_of_its_own` and
  `a_person_the_scripts_bring_in_fights_her_only_as_their_side_does`.
- `a_person_of_no_army_the_scripts_bring_in_stands_firm_but_falls_hurt`,
  `a_stand_in_shout_names_who_gives_it`, `hits_that_do_her_nothing_say_why`.
- `--starter-talk-check` does the first with the game's own templates, interior,
  spot and labels. Her model, pistol and place in the seat are stand-ins, and so is
  the floor. Played on the game's data on 2026-12-31 for PR 1954, before its work
  was brought onto a newer main: without the fix she fights, fires 15 times, has
  the play's number and ends 47 m off her seat; with it none of that. PR 1935's
  version, with places and labels of its own, had shown the icon's fault there but
  no fight. **Why the two differ is not known.**

The log says `people: the scripts' <who> (<guid>) comes into play at <place>,
side <army>, fights her` (or `doesn't fight her`), and `people: <guid> sits down
again on prop <guid>`. If someone friendly fights again, the first names how
they came in; if the icon flickers and `people: <guid> rides <building>` is
there, she is a passenger again.

For what is still open: `chatter: <who> (<guid>), side <army> gives a stand-in
shout of voice set <set>` names who a wrong voice came from, and `combat: a hit of
<damage> from <place> does her nothing: <why>` says why hits do no damage (the
first, then each time their number doubles).

## Play check

Lose a wager, so that its talk starts as the HQ comes in (or talk to Fiona), and
watch her until it ends, then her icon at the desk for a minute. Talk to her once
more, and to a recruit. Skip one talk too: skipping runs the scene's own end
([talks-skipped.md](talks-skipped.md)), which was not tried with this.
