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
- **Not done:** she has one place for a gun and one for a launcher, where the
  360 has two primaries of any kind. After a loadout the grenades are the
  thrown weapon in hand, where the 360 takes the first one listed. An older
  save whose list is empty, or that keeps the old template numbers, still
  gives the carbine alone. `DropWeapon` alone does not take a gun from her.

## The deaths themselves

Nothing found changes what enemies do to her: the damage scales in the logs
are the same on every night. The first try of each contract began with her
full kit, and its death is not explained by this bug.

| Contract | Try 1 | Tries 2 and 3 |
|---|---|---|
| PmcCon002 | 343 s: in the sea by the rig she had blown up, about 45 heavy machine gun rounds | 600 s and 759 s: the same rounds, as the bot swam under the rig after guns left on its deck |
| AllCon050 | 187 s: jeeps' machine guns, then hand grenades and rifles at the outpost | 383 s: a hand grenade 2.2 m off, out of rounds; 694 s: heavy machine gun rounds |
| AllCon002 | 126 s: shells on the road, then a light machine gun | 281 s and 409 s: shells, a grenade, then light machine gun rounds |

**Unproven:** who fired the rounds at the rig. A patrol boat's gun is
inferred. The log now names who fires each round that hits her, and from
where.

**The bot only:** while she swims, autoplay no longer goes for a pickup
more than 6 m above her (its own tuning).

**Not yet play-checked.**
