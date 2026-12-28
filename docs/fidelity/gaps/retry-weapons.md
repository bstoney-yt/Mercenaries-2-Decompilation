# A Retry took her weapons away

Functional bug, found from the bot night of 2026-12-28 on bf71552c, which
lost PmcCon002, AllCon050 and AllCon002 with three deaths each. The mapped
notes are [death.md](../death.md) and
[weapon-mounts-and-inventory.md](../weapon-mounts-and-inventory.md).

## What the log shows

After every Retry of the three contracts the log says that her loadout is
now empty. The second and third tries then began with one clip of 30 rounds
(240 at the first), no rockets, no grenades and no C4. Logs kept since
2026-12-25 show the same after nearly every Retry of other contracts.

## Compared with the original

- **Original (Recovered, from the script 8d35cf13):** the player module's
  save keeps, for each weapon she carries, its template and its reserve; its
  load hands the templates back and then sets each new weapon's reserve.
- **Original (Recovered, 0x82325EA0, 0x82326218, 0x824A0C38, 0x82349C08,
  0x82349B48):** the list of weapons is the engine's own list of what she
  carries (store 0x83656B58), whoever gave them: primaries first, the one in
  use ahead of the stowed one, then the thrown ones likewise. With its second
  argument true it leaves out a support call's designator. A loadout gives up
  to two primaries and two thrown weapons. In it, a template's id makes a
  fresh weapon and a weapon's own id gives that very weapon. Reserves are
  whole clips, and a reload uses one up (0x82285118).
- **Ours, before:** only a script's loadout ever filled the list. Her own
  rifle, launcher and explosives, and anything she picked up, were not in it,
  so the save kept nothing and the load gave her nothing. Of a loadout, only
  the first gun was given.
- **Ours, now:** the list follows what the game says she carries, each tick.
  A loadout may give a gun and a launcher. A weapon taken from her and handed
  back keeps its reserve (PmcCon031 to PmcCon034 do this). A template's guid
  goes by its name, so a save names the same weapon in the next session.

## Inferred and Invented

- **Inferred:** a weapon handed over fresh has a full clip in it.
- **Invented:** a part of a spare clip is not counted. The 360 has no such
  parts; here an unfinished clip's rounds go back to the spare ones. She gets
  at most what she had at the save, but for the clip in the gun, which is
  full.
- **Invented:** the numbers of the template guids.
- **Invented:** grenades are always in her list, with 0 if she has none, as
  the port always lets her take grenades up. After a loadout that names none
  (a launcher alone) scripts see one she was not given.
- **Not done:** she has one place for a gun and one for a launcher, where the
  360 has two primaries of any kind. After a loadout the grenades are the
  thrown weapon in hand, where the 360 takes the first one listed. An older
  save whose list is empty, or that keeps the old template numbers, still
  gives the carbine alone. `DropWeapon` alone does not take a gun from her.

## The deaths themselves

Health lost is the log's own tally. It counts a round only if it took
health, so more rounds struck her than it says: from the scripts' survival
mode on, most take none. "At least" marks a third try, whose last seconds the
tally misses. A place is where the bot last said she was, at most 6 s before
she fell, or 8 s where marked *.

| Contract, try | At | Where | What took her health | What struck her last |
|---|---|---|---|---|
| PmcCon002, 1 | 343 s | in the sea by the rig she had blown up, [2131, -36, -508]* | 175 by 44 rounds, 30 by a hand grenade | 45 rounds 0x800056ad in the last 11 s, from 74 health |
| PmcCon002, 2 | 600 s | in the sea under the rig, [2135, -36, -450] | 109 by 30 rounds | rounds 0x800056ad |
| PmcCon002, 3 | 759 s | in the sea under the rig, [2131, -36, -467] | at least 4 by 1 round; 96 left 11 s before | 37 rounds 0x800056ad in the last 11 s |
| AllCon050, 1 | 187 s | the outpost, [-578, -34, 361] | 133 by 41 rounds (95 of it by 77 s, on the way there), 73 by four hand grenades | rounds 0x800056ad |
| AllCon050, 2 | 383 s | the outpost's capture point, [-564, -31, 367] | 147 by 36 rounds, 71 by hand grenades | a hand grenade 2.2 m off: 164.0 x 0.2, of which 1.5 was all she had left |
| AllCon050, 3 | 694 s | by the outpost, [-543, -34, 363] | at least 141 by 30 rounds, 64 by hand grenades, and about 50 by a vehicle that ran into her | 23 rounds 0x800056ad after the last tally |
| AllCon002, 1 | 126 s | on the hill road, [-125, 58, -130] | 143 by shells, up to 20 each, from [168, -34, 164] on; 3 by 10 rounds | 9 rounds 0x8000569e |
| AllCon002, 2 | 281 s | on the hill, [-107, 66, -185] | 102 by shells, 33 by a hand grenade, 65 by 45 rounds | rounds 0x8000569e |
| AllCon002, 3 | 409 s | on the hill road, [-110, 60, -134] | 80 by shells, 16 by a hand grenade, 14 by a soldier's blow, at least 20 by rounds | rounds 0x8000569e |

Who and with what:

- 0x8000569e is the Light MG of `Allied Heavy (Light MG)` soldiers, as the
  log says when they come in; soldiers were 7 to 10 m from her each time.
- 0x800056ad is not named in these logs. **Inferred:** the machine guns of the
  M151 jeeps near her in AllCon050, and a patrol boat's at the rig.
- The shells are taken for the artillery the contract has her destroy
  (**Inferred**: the log does not say who fires them).
- The log gave no damage for a single round, nor who fired it. It now does,
  with both places.

### Does a change on main explain them?

**Tries 2 and 3** began without her weapons, as above. In PmcCon002 the bot
then swam to and fro under the rig after soldiers' grenades (`Grenade (AI)`,
0x80008a0b), most of them on the deck and one 58 m over her: 22 of the 25
pickups it went for from 479 s to the end were such grenades, and the other
three it kept to for under half a second. That it wanted them because the
Retry had left her none is **Inferred**. That these tries would have been won
with her weapons is not shown.

**Try 1** of each contract began with her full kit. **Why it was lost is
unknown.** Checked, 96d0e755 (the last main before December 26) against
bf71552c, function by function:

- Unchanged: how soldiers and crews aim and stray, what a round, a blow or a
  blast costs her, her survival mode and health clamp, and all of
  `weapons.rs`, `gunner_aim.rs`, `melee.rs` and `stimulus.rs`.
- Changed in the firing code: what a launch draws and logs, who is blamed for
  a civilian, blasts reaching gunners at emplaced guns, and rounds meeting
  the water only where there is some.
- Changed around it, and not excluded: emplaced guns that now stand with
  their crews (41e97ddf, 9f98e679, 169ef8a3; by its message no soldier fires
  one), people kept under a roof (1b7ced1b), the water under boats
  (764d03c8, 0ac98b96), which vehicles are armed (2e6dd9cd), seat records
  (80b6ad42), civilians' panic (3bbc2f74, 511665f7), and the bot's own way of
  fighting (49ce8146).

No log of an earlier night's finished run of PmcCon002 or AllCon050 was kept,
so the fights cannot be compared. AllCon002 finished on no kept night.

**The bot only:** while she swims, autoplay no longer goes for a pickup
more than 6 m above her (its own tuning).

**Not yet play-checked.**
