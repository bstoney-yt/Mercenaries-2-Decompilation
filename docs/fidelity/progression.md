# Progression: unlocks, the shop, the PDA, stats and achievements

This page says which parts of progression the 360 engine does and which
the scripts do, and maps the engine's own achievement grants.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `progress-2026-12-02`).

## Already in the port

| What | 360 | Port |
|---|---|---|
| Profile record (options, character, upgrade, costume bytes +0x61..+0x63) | 0x8239B2F8, 0x8239B3C0 and others | `m2-game` `profile.rs` |
| Joining: the scripts' joined callback with `{iIndex, iUpgrade, iCostume}` | 0x82467230 | `mission.rs` |
| Save slots and autosave | 0x8239ACB0, 0x8239D398 | `save_record.rs`, `savedata.rs` |
| Shop catalogue, prices and purchases | scripts (`MrxShop`) | `shop.rs` |
| PDA map mode (satellite view) | 0x8233C550, 0x82441DD8, 0x82442268 | `pda_map.rs` |
| `Pg.AchievementAddCount`, `Net.GrantAchievement` | 0x82338F58, 0x8232B158 | `ported_sys.rs`, `ported_sp.rs` |
| Achievement list and the save-side rules | scripts (`MrxAchievements`) | `m2-launcher` `achievements.rs` |

## What is engine and what is script

- **Upgrades, costumes, characters.** The engine only stores the three
  profile bytes and hands them to the scripts when a player joins
  (`Net_CallJoinedCallbacks` 0x8245BA30 does the same for co-op players
  from the join list at 0x834793B8). No engine code unlocks one. Inferred:
  unlocks are script code (the PMC upgrade and costume tables), which
  the port runs.
- **The shop.** No engine shop natives or shop strings were found. The
  only engine trace is the HUD text tag `[shop`. Inferred: the shop is
  the scripts' (`MrxShop`) and the Flash interface's.
  This confirms `shop.rs`'s reading. The callback's `(id, quantity)` is
  still from the scripts only.
- **The PDA.** The map mode is engine (already ported). The PDA's
  mission list and blips are natives the port has (`AddPdaMissionDetails`,
  `RemovePDAMission`, the `NetSafe...PdaBlip` calls).
- **Front-end commands.** `Shell_OnCommand` (0x8237A520) takes the shell
  menus' commands by name hash and turns them into requests. For example,
  the `achievements`, `leaderboards` and `unlockables` pages first check
  that the player is signed in to Live. That page is Live's own, not
  the game's. Traced.

## Achievements the engine grants

Grants and online requests go through one queue (`OnlineQueue_Post`
0x822136D0: at most 256 records of 0xD0 bytes, at 0x832550B8). A grant
record is kind 0x2A, the name and a count of 1
(`Achievements_MakeGrant` 0x824471B0), or kind 0x29 with the name.
`Achievements_DrainQueues` (0x82448008, each frame from the game loop)
sends them on and reads the kill queue (0x831B21C0). Traced.

Every grant below requires the player signed in (0x83658BA0 = 1 and
0x83658DC2 set). Traced.

| Achievement | Granted when | Where |
|---|---|---|
| `MILLIONAIRE` | on a save, the profile's cash (+0x2C) is at least 1,000,000 and its best so far (+0x3558) was under it | `Profile_CashAchievements` 0x8239E570 |
| `BILLIONAIRE` | the same at 1,000,000,000 | same |
| `HOLY_SMOKE` | a kill by a local player with a weapon of tag 0xA15E3F64 | `Achievements_OnKill` 0x82448490 |
| `LITTLE_SAVAGE` | a kill with a weapon of tag 0x6F9377A7 | same |
| `ARMAGGEDON` | a kill of something tagged `Building` | same |
| `QUICK_OR_DEAD` | a kill with a weapon of tag 0xF1B63AEB, of something not `Civ`, when the victim's faction matches the one read from its record (0x8229C800; Open: what that is) | same |
| `NOTHIN_BUT_GOODTIME` | co-op only: a kill from a vehicle whose record has flag 0x40000000 | same |
| `BURNOUT` | each frame: local player 0's controller (kind 2) has a value over 5 at its +0x158 part's +0x40. Inferred: on fire for over 5 s ("Eat the Heat") | `Achievements_CheckBurnout` 0x82448788 |
| `HAIL_AND_KILL` | damage of kind 3 with the flag set, from a weapon of tag 0x51728909, to a victim other than the last one counted | 0x822889F8 (the damage function, see [damage.md](damage.md)) |
| `SHOOTTHRILL` | a shot whose flag 0x80000 is set passes the hit test 0x8228BB90 near a target that is neither the local player nor `Civ` | 0x8228BFA8 |
| `PLAY_COOP` | at session start, in a co-op game | `Achievements_CoopCheck` 0x82448338 |
| `EVERYBODY_WANTSSOME` | co-op, through the achievement service | 0x82448338, 0x824488E0 |

Kills (the kill queue's victim, killer, weapon): the killer must be a
local player, and the victim's object must have a count of at least 1 at +0x50 (Inferred: still standing). A victim of kind 6
counts only for `ARMAGGEDON`. Traced. The tag names that are hex were not
found by hashing guesses (Open); public descriptions of the achievements
may name the weapons.

**Leaderboard and stats.** Also on a save, when the cash passes its
best, the engine sends `UpdateLeaderboard` with `Cash` and
`LeaderboardScore` (the best). It keeps the best in the profile (+0x3558)
and sets a flag at +0x3554 once a billion is reached. It also posts the
property `BC` (kind 0x3D). Traced. Inferred: these are Live stats only,
with nothing to port beyond keeping the best cash.

`Achievements_Register` (0x82447F80) registers the 40 achievements (a
table of 0x48-byte entries from 0x82B7547C) with the online SDK.
`Achievements_CallAddCount` (0x82448238) calls the scripts'
`AchievementAddCount` with a networked player's record. Traced.

## Port checklist

1. Nothing to port for unlocks, the shop or the PDA beyond what exists:
   they are script code over stored bytes.
2. If the port grants achievements locally, the engine's own are listed
   above, with their conditions.
   - On save: millionaire and billionaire, from the best cash.
   - On kill: the weapon and victim tags.
   - Each frame: Eat the Heat over 5 s.
   - In damage and shots: Hail and Kill, Shoot to Thrill.
   - The scripts grant the rest (`ported_sys.rs`, `ported_sp.rs`).
3. Keep the best cash in the profile (+0x3558) for the leaderboard.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x822136D0 | `OnlineQueue_Post` | Queue a grant or online request |
| 0x82448008 | `Achievements_DrainQueues` | Send grants; read kills |
| 0x824471B0 | `Achievements_MakeGrant` | Grant record |
| 0x82447F80 | `Achievements_Register` | The 40 achievements |
| 0x82448238 | `Achievements_CallAddCount` | Scripts' counter |
| 0x82448338 | `Achievements_CoopCheck` | Co-op grants |
| 0x824488E0 | `Achievements_GrantEverybodyWantsSome` | Co-op grant |
| 0x82448490 | `Achievements_OnKill` | Kill grants |
| 0x82448788 | `Achievements_CheckBurnout` | Eat the Heat |
| 0x8239E570 | `Profile_CashAchievements` | Cash grants, leaderboard |
| 0x8239ACB0 | `Profile_SaveToSlot` | Save, then the cash check |
| 0x8237A520 | `Shell_OnCommand` | Front-end commands |
| 0x8245BA30 | `Net_CallJoinedCallbacks` | Joined players' character, upgrade, costume |

## Still open

- The weapon tags 0xA15E3F64, 0x6F9377A7, 0xF1B63AEB and 0x51728909.
- What `QUICK_OR_DEAD`'s faction comparison reads.
- The value `BURNOUT` reads.
