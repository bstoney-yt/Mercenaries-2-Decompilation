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
  back keeps its reserve. The shooting ranges do this (Recovered, from the
  scripts 3330ba97, 49331bd0, 333537c5 and 2923dee6 for PmcCon031 to
  PmcCon034: each notes her weapons, drops them, and hands the same ones back
  when it completes or is cancelled). A save writes each
  weapon's template by its name, so it is the same weapon in the next session
  and in an older build (see "Saves" below).

## Inferred and Invented

- **Inferred:** a weapon handed over fresh has a full clip in it.
- **Invented:** a part of a spare clip is not counted. The 360 has no such
  parts; here an unfinished clip's rounds go back to the spare ones. She gets
  at most what she had at the save, but for the clip in the gun, which is
  full.
- **Invented:** the numbers of the template guids, and that a save writes a
  template by its name.
- **Invented:** a weapon with infinite ammunition has a reserve of 999, which
  stays while she fires. The 360 puts her on a list instead (0x823305F0).
- **Invented:** the copies and kept files of saves (see "Saves" below).
- **Invented:** grenades are always in her list, with 0 if she has none, as
  the port always lets her take grenades up. After a loadout that names none
  (a launcher alone) scripts see one she was not given.
- **Not done:** she has one place for a gun and one for a launcher, where the
  360 has two primaries of any kind. After a loadout the grenades are the
  thrown weapon in hand, where the 360 takes the first one listed.
  `DropWeapon` alone does not take a gun from her.

## Saves

"The older build" is bf71552c, the main before this change.

### Which saved data holds a template number

Only the weapons she carries. Read from the original's scripts, not from a
running game: the bootstrap b4420059 gathers the save from the modules below.

| Saved by | What it keeps | Template number |
|---|---|---|
| Player, 8d35cf13 | for each weapon its template and its reserve; health | **yes**, the template |
| PMC, 133dde94 | cash, fuel; stock, free items and equipment by name | no |
| PMC interior, 3787604b | stock counts and who has been met, by name; outfits as one number | no |
| Support da4c2151, equipment 6ec1b86b, shop 5fcc50ac, equipped support 97f9c4ee | unlocked, bought and equipped items by name, stock as counts | no |
| Statistics 7815792e with the target list 9608c660 | totals; favourite weapon and vehicle by displayed name; targets by name | no |
| Contract flow 01a266d2, contracts d302a66f, 2f0b1589, fff7ef44, 99128d95 | keys, states and flags by name, with numbers | no |
| Collectibles, bbea87ce | the collected objects' guids: objects placed in the world, whose numbers come from the game's data | no |
| Gates, 6d4f9301 | locked gates' guids as text: placed objects | no |
| Factions, landing zones, layers, starters, rewards, boundaries, hints, biographies, tutorials, munitions, achievements | names, numbers, yes or no | no |

- The villa's garage, f40404dc, has code that would keep each parked vehicle by
  its template. Nothing calls it: the bootstrap does not, nor any other script
  in the listings. So no parked vehicle is in a save. Deliveries under way are
  not in one either.
- Outside the scripts' text, the record holds cash, fuel, time, the contract,
  percent, the character and options, none of them a template. The port's old
  TOML saves keep stock by name.

### An old save in this build

Older builds counted templates up from 0x30000000 as each was first used, so a
number meant whatever was used at that point of that session.

- **The older build itself:** the number finds the right weapon only if the new
  session used its templates in the same order. Else it finds another template
  or none. Run on bf71552c with stand-in scripts, a saved weapon came back as
  the `AMX30`, a tank.
- **This build:** an old number finds none. The numbers it gives start at
  0x30100000, so none is ever another template. The save has nothing that says
  which weapon an old number was, so it is not converted. She has the carbine
  alone, with one clip, as with an empty list. The rest of the save loads and is
  written again unchanged. The old file, numbers and all, is kept before the
  slot is first saved over (below).

### A save of this build in the older build

- The save writes `Pg.GetGuidByName( "Carbine" )` where the 360, and the older
  build, write `Sys.StringToGuid( '0x...' )`. Reading the text runs it, and the
  older build has that call, so it finds the weapon by name under its own number.
- Run by hand on bf71552c with stand-in scripts (that run is not in the
  repository; the test there imitates its numbering): all three weapons were found with their
  reserves, and the rest was written again unchanged. In play that build still
  gives only the first gun and what she throws (its own fault, above).
- With numbers of the kind PR 1846 wrote in place of names, the same run found
  no weapon and wrote an empty list over them. That is why names are written.
- Once the older build saves over the slot, the weapons are again its own
  numbers, and this build gives the carbine alone from that file. Nothing else
  in it is affected. The save with her weapons is not lost: see next.
- The launcher's Stats page reads the new text with the parser it already had.

### No save is lost to the other build

**Invented**; the 360 has one build and no such files.

- Each save is written twice: `m2-alpha-save<n>.sav` and
  `m2-alpha-save<n>.copy.sav`. bf71552c writes and deletes only a slot's
  `.sav`, `.toml` and `.world.toml` (its `save.rs`, `main.rs` and the
  launcher's `saves.rs`), so the copy outlives what it does to the slot.
- Before saving over a slot whose record is not the same as its copy, or has
  none, this build keeps the record and the copy as
  `m2-alpha-save<n>.kept<k>.sav`, and an old TOML save as `.kept<k>.toml`. If
  that fails, it does not save. Kept files are never written again or deleted.
- So an old save stays as it was, and so does the last save with her weapons
  by name that the older build wrote over. The autosave is treated the same.
- **To get one back:** copy the `.kept<k>.sav` (or the `.copy.sav`) to the name
  of a free slot, such as `m2-alpha-save9.sav`. The menus do not list them.
- **What stays:** play on in the older build and the newest save has no
  weapons this build can read; the kept one has them, from before that play.
  Deleting a slot leaves its copy and kept files. The next save in an emptied
  slot replaces the copy, not the kept ones. Each change of build adds up to
  two files of 13 KB a slot.

### An empty list: no more than the carbine

- **Original (Recovered code, 0x82326218, 0x8228F078, 0x824A0C38):** the load
  hands the list to `SetAllWeapons`, which first takes away all she carries,
  then gives what is listed. An empty list leaves her nothing. The script,
  8d35cf13, adds no default. Whether an original save can hold an empty list is
  **Unknown**: its list is the engine's own, so only if she carried nothing.
- **Decision:** nothing supports giving her more, so it stays as it was. The
  carbine itself is **Invented**: the port always has a gun in the rifle's place.

### Not compared

The scripts were read, not run: the port cannot open the Xbox 360 archives. No
real save was opened. The tests' saves and scripts are stand-ins: they show
that the save's text comes through whole, not what the game's own modules do
with it.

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
