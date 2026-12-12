# The chatter manager, frame pacing, vehicle takeover and link placement

This page covers the uncited functions of 0x82250000-0x8225FFFF of the
Xbox 360 program:

- the rest of the **chatter manager** (`PgSysChatter`): which barks are
  heard, in what order, how long a line waits before it can play again,
  and the **target words** a chatter line can test (`Tank`, `Enemy`,
  `Civilians` and so on);
- the **frame pacing** settings (`Variable`, `Fixed 30`, `Loose Hybrid 30`
  and the rest);
- a person **taking over a vehicle** and being put down beside one
  (`PgSysHumanStateMachine`);
- the **removal** of objects that fall out of the world, the **pad
  button edges**, the placing of **linked objects** and the **road graph**
  build (named only).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `chatter2-2026-12-02`). The chatter table and line choice
are on [contracts.md](contracts.md); the damage barks of a ridden vehicle
are on [damage.md](damage.md). Word names were found by hashing candidate
words with the archive name hash (`m2-assets` `hash.rs`) and matching the
constants in the code; each one named below matched exactly.

## Summary

- Traced: barks are heard only near a player. Each player has a list of
  at most **500** pending barks (`ChatterList_Ctor` 0x82251B78); a bark
  joins it only when its speaker is within the bark's radius of that
  player (`ChatterList_AddInRange` 0x82253888). The radius defaults to
  **50 m**.
- Traced: **one bark at a time.** Each frame (`Chatter_Flush`
  0x82253FC0) the first player's list is played in priority order:
  forced barks first (priority 3), then **2, 1, 0**, and it stops as soon
  as someone is talking. The list is then emptied, so a bark that loses
  is dropped, not kept. A forced bark that arrives while someone is
  talking is handed to the speaker's AI agent instead (+0x17F4).
- Traced: a bark's priority comes from its event kind (one byte for each
  of 50 kinds, table 0x831335C0; `ChatterEntry_Resolve` 0x822541C8).
- Traced: a line cannot play again until its **wait** has run out
  (`Chatter_StartCooldown` 0x82253808, the "recent list" of
  [contracts.md](contracts.md)). The wait is the time the caller gives,
  or a value of the line record (+4); **0 or less means 5 s**. At most
  256 lines wait at once (`Cooldowns_Ctor` 0x82255698).
- Traced: when someone **dies** (death queue 0x831B21C0,
  `Chatter_OnDeaths` 0x82253040), the line they were saying stops, and
  when the caller asks, their `Destroy` set (0x8AE3D3BD) plays once at
  radius 50.
- Traced: a chatter line can test its **target** by a word
  (`Chatter_TargetMatches` 0x82254450): yes, no, or 0 for a word it does
  not know. The words are in the table below.
- Traced: the 360's **frame pacing** (`FramePace_ReadSettings`
  0x82258780) has seven presets: `Variable`, `Basic VSYNC`, `Fixed 20`,
  `Fixed 30`, `Strict Adaptive`, `Loose Adaptive` and `Loose Hybrid 30`.
  By default (`FramePace_Defaults` 0x82258420) the mode is hybrid and a
  frame may take **1 to 6** screen refreshes. `Fixed 30` holds every
  frame to 2 refreshes (30 fps), `Fixed 20` to 3.
- Traced: a person put down beside a vehicle (`HumanSM_PlaceClearAround`
  0x8225C530) tries **8 headings, 45° apart**, starting from their own
  heading plus a given angle, at a given distance, and takes the first
  clear spot. When none is clear they stay where they are.
- Traced: when a **subdue** ends (`Subdue_Finish` 0x8225C070, round 82
  corrects the earlier reading as a vehicle takeover), the subdued person
  stops talking and event 0x85648F87 is posted for them at priority 50.
  Inferred: their subdued line. See
  [contract-flow-and-hvt-capture.md](contract-flow-and-hvt-capture.md).
- Traced: an object whose height goes past **±2,048 m** is sent to the
  removal queue 0x8357F9B8, unless the player is driving it
  (`Removal_CheckHeight` 0x822569C0).
- Traced: a line's wait is its record's +4, which the table reader
  (0x821ACB00) makes the line's last value rounded up (100 s in tables
  before version 3, and in nearly every line of the shipped tables). A
  bark that plays holds a talker slot for **15 s** (0x820B7B44); while
  any slot is held, nothing else plays. When the hold runs out
  (`Chatter_TickTalking`), a line posted with a stimulus (mode 2 or 3)
  sends it to the speaker's mind. `Chatter_StopSpeaker` (0x82252F30, from
  the death handler and event bus 0x835A7A10) ends a hold early with no
  stimulus; what posts to that bus is not traced.
- Traced: `Chatter_FromStimulus` (0x822D2B20) remarks on a mind's new
  percepts: an object's (`Spot` or 0x939E5ED5), a contact's (0x23,
  `Damage`: the struck object the target, the striking vehicle's driver
  or the contact's +0x38 the second, the striker the third, 50 m), a
  death's (0x2B, `Destroy`: what 0x823F7B88 finds of the record's +0x48,
  50 m). `Hijack` is posted by the hijack itself (0x822F2EC8, from
  `Vehicle.HijackComplete`): the first one thrown out speaks, of himself,
  the hijacker the second object.
- The port: the chatter manager above (`m2_engine::chatter`) with the
  chatter lines (`m2_engine::chatter_lines`) choosing their line when they
  play. The PC build has its own vsync setting.

## Target words (`Chatter_TargetMatches`, recovered code)

The test looks at the target object, with the speaker for the relation
tests. "Class" is the vehicle class of [damage.md](damage.md)
(`Object_VehicleClass` 0x82255118); "relation" is the faction relation
(`Relation_Get`, table 0x83647598) from the speaker to the target. Traced.

| Word | Yes when |
|---|---|
| `Vehicle` | the target has any vehicle class |
| `Car` | class 2 |
| `Truck` | class 2 and its physics body's virtual +0x60 is above 3,000 (Inferred: mass in kg) |
| `APC` | class 3 |
| `Bike`, `Motorcycle` | class 4 |
| `Tank` | class 5 |
| `Boat` | class 6 |
| `Helicopter` | class 7 |
| `Plane` | class 8 |
| 0xC0C3F018 | class 7 or 8 (Inferred: anything that flies) |
| `Soldier` | the target has a soldier record (store 0x83654DCC) |
| `Friend` | it is `Human`, not the speaker, and the relation is 0 or more |
| `Enemy` | the relation is below 0 |
| `Neutral` | the relation is 0 or more and below 0.25 |
| `Self` | the target is the speaker |
| `Merc`, `Hero`, 0xF5DB72BE | it is `Human` and tagged `Hero` or 0x30E4A26F |
| 0xEF2385DE | it is tagged `Chris` or `Mattias` |
| `Civilians` | it is `Human` and tagged `Civ` |
| 0x26EC3650, 0x3E554AF8, 0x6C42D8C8, 0x5FFB1CB3, 0xB6FD8360, 0xC864E4A2 | it is `Human` and tagged `China`, `Pirate`, `Guerilla`, `VZ`, `OC` or `Allied` |
| `Bullet` | the target has a record in store 0x83652974 |
| `Grenade`, `Grenades` | it is a projectile with a record (stores 0x83652AD4, 0x836528DC); for kind 2, else the target carries the grenade tag (`Chatter_CarriesWeaponTag` 0x82251DA8) |
| `RPG` | the target carries weapon tag 0x6F9377A7 |
| 0x386E6475 | speaker and target share a group (0x82251E68) |
| `Friendly`, `Hostile` | kind 3 only: by the sign of 0x822F0A70 |

The tags are tested on the object's tag list (table 0x83653C4C,
`Object_HasTag` 0x82254358; `Object_IsHuman` 0x82254F00). Open: the
words of the unnamed hashes, and what kinds 2 and 3 of the test are.

## The chatter manager (recovered code)

The manager lives at 0x8346A140 (built by `Chatter_Create` 0x82252548,
see [contracts.md](contracts.md)).

- `Chatter_Init` 0x822533B0 joins the death queue 0x831B21C0, the event
  bus 0x835A7A10 and queue 0x83225C18 as `PgSysChatter`, and sets up the
  talker slots (+0xBBAC, count +0xBC00). `Chatter_Shutdown` 0x822535D8
  leaves them; `Chatter_ClearLists` 0x82253790 empties both players'
  lists.
- `Chatter_RequestAssets` 0x82253648 asks for 22 chatter resources
  (kind 0xFA0B8DBC, list 0x82B7C608) unless a flag is set;
  `Chatter_ReleaseAssets` 0x822536F8 lets them go.
- `Chatter_PlayEntry` 0x82253F10 finds the speaker's chatter resource,
  builds its sets (up to 64) and hands them to `Chatter_TryPlay`
  (0x82253B70).
- `Chatter_TickTalking` 0x82253A58 counts each talker's hold down; when
  it runs out, a talker with a stimulus posts it to the AI registry
  (0x831342A8) and the slot is freed (`Chatter_FreeTalker` 0x82254110).
  `Chatter_StopSpeaker` 0x82252F30 stops one speaker's voice at once.
- Cooldowns: `Cooldowns_Set` 0x82255828, `Cooldowns_Tick` 0x82255710
  (takes off dt, removes those at 0), `Cooldowns_Remaining` 0x822557C0,
  `Cooldowns_Find` 0x82255B38, `Cooldowns_RemoveAt` 0x82255A48,
  `Cooldowns_HashRemove` 0x82255BA0.
- `Chatter_TemplateMatch` 0x822542D0 gives 1 for the same object, 2 for
  the same template, else -1.

## Frame pacing (recovered code)

The settings (0x835E7AC0) hold a mode (0 variable, 1 adaptive, 2
hybrid), a second mode for another context (flag 0x82DE698D, Open),
two pairs of refresh-count limits held to 1-6, three thresholds of at
most 10, 100 and 100, and three flags.

| Preset | Mode | Refreshes per frame |
|---|---|---|
| `Variable` | 0 | not held |
| `Basic VSYNC` | 1 | thresholds 0 |
| `Fixed 20` | 1 | 3 |
| `Fixed 30` | 1 | 2 |
| `Strict Adaptive` | 1 | strict flag set |
| `Loose Adaptive` | 1 | defaults |
| `Loose Hybrid 30` | 2 | 1 to 2 |

`FramePace_AddFrame` 0x822584B8 keeps the last 16 frame times and
smooths them with a 16-tap bell-shaped filter (`FramePace_BuildFilter`
0x82259888, `FramePace_FilteredTime` 0x822599E0). It picks the smallest
refresh count that covers the smoothed time, and changes only after the
new count has held for a number of frames. `FramePace_MaxInterval`
0x82258F40 gives the largest count allowed (1 in variable mode).
`FramePace_WaitPresent` 0x822595B0 waits out the rest of a frame in
adaptive mode. Open: which preset the shipped settings file picks.

## Vehicle takeover and placement (recovered code)

`HumanSM_Subscribe` 0x8225B958 joins the animation bus 0x8323F3C8 as
`PgSysHumanStateMachine`.

- `Subdue_Finish` 0x8225C070 and `Carry_Drop` 0x8225C890 (renamed in
  round 82 from `HumanSM_TakeOverVehicle` and `HumanSM_EnterVehicle`)
  work on the held person's character controller (store 0x836571D4, when
  its virtual +0xE0 gives 1). They free it, unlink and detach the pair
  (`HumanPair_Attach` 0x8225BCC8, `HumanPair_Link` 0x8225B9A8) and clear
  the human record's flags (store 0x83657304, +0x3C). The subdue's end
  also stops the subdued person's chatter and posts event 0x85648F87 for
  them through `Chatter_Post` 0x82253960.
- `Carry_PickedUp` 0x8225C458 (was `HumanSM_MarkSeatTaken`) sets the
  carrier's flags alone.
- `HumanSM_PlaceAtSeatExit` 0x8225BBE8: when the spot is not clear and
  the seat has its flag 4 (+0x324), the person goes to the seat's stored
  exit point (+0x328).
- `HumanSM_FaceToward` 0x8225BD58 turns one object to face another when
  they are more than about 0.32 m apart.

## Removal, pad edges, linked objects and the road graph (named only)

- `Removal_Update` 0x82256128 reads the removal queue 0x8357F9B8 and
  queue 0x835CFA68 (at most 30 a frame) and removes each object
  (0x82255FF0).
- `PadInput_Update` 0x8225D188 reads 25 buttons for each pad (an analog
  value above 0x80 counts as pressed) and works out which were pressed
  and released this frame; `PadInput_PickOwner` 0x8225D020 gives the
  input to the listener of highest priority. Inferred: pads.
- `LinkPlace_Children` 0x8225D6E8 moves the objects linked to an object
  (store 0x83656008) with it, recursively, queueing physics body moves
  in a list that grows by 32 (`LinkPlace_FlushBodies` 0x8225DD08). A
  cache of up to 1,024 transforms (`LinkXformCache_Store` 0x8225D4A8)
  holds the roots to place later. `Xform_PackRecord` 0x8225E840 packs a
  rotation as four 16-bit values (x 32,000).
- `RoadGraph_Build` 0x8225F4B8 makes the road graph's junctions from the
  junction objects (table 0x836542B0) and its roads between them, each
  road's cost being the distance between its two junctions
  (`Object_DistanceBetween` 0x8225F8C0). `RoadGraph_NearestJunctions`
  0x8225F248 and `RoadGraph_NearestRoad` 0x8225F400 are the lookups
  [road-routes.md](road-routes.md) uses.

## The port today

| What | 360 | Rust |
|---|---|---|
| Bark range | 50 m from a player (per bark) | the same (`m2-engine` `chatter.rs`, 2026-12-09) |
| Barks at once | one; priority 3, 2, 1, 0; losers dropped; a 15 s talker hold | the same; chatter lines by their kind's priority, the stand-in shouts 0 |
| Line waits | the line's own (+4), 5 s if 0, 256 at most | the same for chatter lines; 5 s for the stand-in shouts |
| Target words | the words of the table above | `Self`, `Merc`, `Hero`, 0xF5DB72BE, hero names, `Soldier`, `Civilians`, the factions' people, `Friend`, `Enemy`, `Vehicle` and the classes, `Truck`; keys 2 and 3 |
| Death line | the `Destroy` set | seen deaths and wrecks (`Destroy`), not the dying's own line |
| Frame pacing | presets, 1-6 refreshes a frame | PC vsync on or off |
| Exit spot | 8 headings 45° apart, first clear | not checked |
| Out of world | removed past ±2,048 m | vehicles removed past ±2,048 m unless she drives them (`seats::out_of_world`, 2026-12-09); props and people not checked |

## Port checklist

1. Add a chatter manager: queue barks per player only within 50 m (or
   the bark's radius), at most 500; each frame play one, forced first
   and then priority 2, 1, 0, and drop the rest.
2. Bar a line that has just played until its wait runs out (5 s when it
   has none).
3. Give chatter lines the target words of the table, with the classes
   and relation limits as listed (`Neutral` is a relation from 0 to
   0.25).
4. Remove any object that goes past ±2,048 m in height, unless the
   player drives it.
5. Put a person down beside a vehicle at the first clear one of eight
   headings, 45° apart.

## Measurement

Coverage: 117 functions newly cited (116 named, tag `chatter2-2026-12-02`,
and 0x822F0A70): 7,126 to 7,243 of 38,832 functions (18.35% to 18.65%).

For the port: stand 60 m from a group of soldiers who see you and count
their barks (360: none heard past 50 m; port today: heard).

## Still open

- The words of the unnamed target hashes, and kinds 2 and 3 of the test.
- Which field of the line record is its wait, and what flag
  0x82DE698D's second pacing mode is for.
- Which preset the shipped settings file picks.
- What `Chatter_Flush` compares (0x8347938C against 0x83479388) before
  it plays anything.
- The rest of the queue helpers in this range (0x83225C18, 0x835CFA68,
  0x83232C58, 0x83269628 `PgSysDisposer`, 0x83236258) are named only.
