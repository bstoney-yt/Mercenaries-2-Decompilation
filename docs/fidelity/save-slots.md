# Save slots, profile settings and the exit slide

This page covers 0x8239A5D8-0x823A0000 of the Xbox 360 program:

- the **save manager**: its 50 slots, its requests and the step machine
  that lists, loads, saves and deletes;
- the **autosave** checks and the slot an autosave takes;
- the **profile settings** kept on the console, and how often they are
  written;
- the **save list's time text** and the save display name;
- at the end of the block, the **exit slide** and the exit-point search
  that a rider leaving a vehicle uses (see [riders.md](riders.md)).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `save-2026-12-02`).

The record itself (its layout, version, options block and CRC) is
already in the port (`m2-game` `save_record.rs` and `profile.rs`). This
page records the machine around it and what the port does differently.

## Summary

- Traced: the manager (`SaveMgr_Ctor` 0x8239A660, static 0x8348F5A8)
  keeps **50 slots** of 0x90 bytes each. The port has an autosave slot
  and 20 more.
- Traced: an autosave takes the slot that already has its name, else the
  first free slot (`SaveMgr_PickAutosaveSlot` 0x8239ABE0).
- Traced: an autosave is refused with UI code 6 when the device has
  0x20000 bytes (128 KB) or less free and there is no slot to reuse, and
  with UI code 5 after a device error (`Profile_SaveToSlot` 0x8239ACB0).
- Traced: the step machine (`SaveMgr_Step` 0x8239D398) keeps each step
  on screen for a minimum time: **3 s** for listing and loading, **4 s**
  for deleting. Saving starts at once.
- Traced: the console's title settings (the 0x260-byte options block)
  are written **at most once every 315 s**
  (`Profile_WriteTitleSettings` 0x8239CE20).
- Traced: the save list shows each save's time as
  **`MM/DD/YY HH:MM:SS`** (two-digit year) by default
  (`Save_FormatTime` 0x8239E8D0). The port shows
  `HH:MM:SS | MM/DD/YYYY`.
- Traced: a rider leaving a vehicle can slide out along a line at
  **2.25 m/s** before being placed (`ExitSlide_Step` 0x8239F010). The
  port does not slide.

## The manager and its slots (recovered code)

- `SaveMgr_Ctor` 0x8239A660 builds the manager: a 0x3460-byte working
  record at +0x10 and 50 slots at +0x3750. `SaveSlot_Init` 0x8239A5D8
  clears one slot. `SaveMgr_Dtor` 0x8239A7D8 tears it down.
- `SaveMgr_AllocReadBuffers` 0x8239A8A8 gives each slot a 0x3460-byte
  buffer to read a file's header into; `SaveMgr_FreeReadBuffers`
  0x8239A838 frees them.
- `SaveMgr_CountUsed` 0x8239AF60 counts used slots; `SaveSlot_Clear`
  0x8239AFD0 clears one.
- `SaveMgr_Reset` 0x8239AEF0 resets the manager; its display name is
  then "INVALID-CAN'T SAVE".
- `SaveRecord_New` 0x8239B2F8 (with `SaveRecord_NewInto` 0x8239B298)
  makes a fresh version-4 record; `Options_Defaults` 0x8239B028 fills its
  options block.
- `Profile_PlayerName` 0x8239B190 gives the gamer name, else a localized
  default, else "Player". `Profile_SetupNew` 0x8239C6D8 sets up a new
  profile.

## Requests and steps (recovered code)

`SaveMgr_Request` 0x8239BBD8 sets one request and the step it starts at:

| Request | What | First step |
|---|---|---|
| 0 | idle | |
| 1 | list the saves | 1 |
| 2 | refresh | 8 |
| 3 | load | 9 |
| 4 | save | 0xD |
| 5 | delete | 0x11 |

When the save is an autosave it sends `ShowSaveIcon` (and `HideSaveIcon`
at the end) instead of opening the load/save dialog. `SaveMgr_ShowPrompt`
0x8239E1E8 picks the dialog's prompt by request (1-3 one prompt, 4 and
5 their own) and posts UI codes 0xC, 0xD or 0xE when it fails.
`SaveMgr_RequestList` 0x8239AA60 and `SaveMgr_SelectSlotLoad` 0x8239AAD0
are the front end's two ways in.

`SaveMgr_Step` 0x8239D398 runs each frame and counts the time spent in
the current step:

1. Steps 1 and 3 ask for the storage device.
2. Step 5, after at least 3 s, reads the headers (0x3458 bytes) of up to
   50 files.
3. Step 7, when there are none, waits 3 s, validates, sends
   `clearSaveGames` and goes idle.
4. Step 8 waits 0.05 s, refreshes the list, and sends `autoSave` when
   the record is dirty, autosave is on and there is no device error.
5. Steps 9 and 0xB load after at least 3 s.
6. Steps 0xD and 0xF save at once: they stamp the time (+0x38), set
   +0x223 to 1 and the autosave flag (+0x64), and write 0x3458 bytes
   (0x8226F7A0).
7. Steps 0x11 and 0x13 delete after at least 4 s.

`SaveMgr_OnStepDone` 0x8239BE98 ends each one:

- **load**: copies the record, then either runs its script data in the
  shell (0x8230C880), or starts `joingameStartTransition` when the mode
  is 0xCC28CEFB (Inferred: joining a co-op game), or calls
  `SaveMgr_OnLoaded` 0x8239A970, which calls script callback 0x3C3EA483
  with the profile name. `SaveMgr_AfterLoad` 0x8239BA58 then asks the
  game flow for `InGame` (0x57B5E35A).
- **save**: marks the slot used and copies 0x48 header bytes into it.
- **delete**: clears the slot, or lists again when it was the slot that
  was loaded.

`SaveMgr_ValidateList` 0x8239DFD0 keeps only records of version 4, size
0x3458 and the current owner; otherwise it makes a new record and posts
UI code 3. When asked, it loads the options of the newest record (by
+0x28), then sorts the slots. `SaveMgr_SetUiOwner` 0x8239DE08 sends
`profileName`; `SaveMgr_MenusOff` 0x8239DED8 sends `menusOff`.

## Autosave (recovered code)

`Profile_SaveToSlot` 0x8239ACB0 runs an autosave only when:

- the autosave option is on and no menu is open;
- there is no device error (else UI code 5);
- the device has more than 0x20000 bytes free, or a slot already exists
  (else UI code 6).

It then sets +0x5380, posts the online cash event and requests a save
(4). The slot is `SaveMgr_PickAutosaveSlot` 0x8239ABE0's: the one whose
name matches, else the first free of the 50. A new autosave is named by
`SaveMgr_DefaultName` 0x8239C7A8: "auto" and `_%08X` of the time.

## Names and times (recovered code)

- `SaveMgr_BuildDisplayName` 0x8239D080: an empty slot's name is the
  profile name and `_%08X`. In the first 32 characters, each of
  `* | / : < > " ?`, each non-printable and each above 0x7E becomes `_`.
- `Save_FormatTime` 0x8239E8D0 writes a time as date then time, by the
  region setting at 0x83134468 (Inferred: the console's locale):
  - default: `MM/DD/YY HH:MM:SS`;
  - 3: `DD/MM/YY HH:MM:SS`; 1: the same without a leading 0 on day or
    month;
  - 2 and 8: `DD.MM.YY HH:MM:SS`; 4: the same without leading 0s.
- The save list (`addSaveGame`, 0x8237E2F0) passes this text as the
  `Timestamp`, or an empty one for a slot flagged at +0x39. Each entry's
  number is its slot index plus 1 (1 to 50).

## Console settings (recovered code)

- `Profile_ReadConsoleSettings` 0x8239C850 reads the title setting
  0x63E83FFF (0x260 bytes, checked by its CRC), and the gamer settings
  for invert (0x10040002) and sensitivity (0x10040018, mapped to 25, 75
  or 50).
- `Profile_SyncTitleSettings` 0x8239CCF8 copies the options into that
  block and marks it dirty when the CRC changes.
- `Profile_WriteTitleSettings` 0x8239CE20 writes a dirty block, but no
  sooner than 315 s (0x820F9594) after the last write.
- `Options_SetByHash` 0x8239B3C0 and `Options_Apply` 0x8239E338 are
  already ported (`profile.rs`).

## Region list (recovered code)

`RegionList_Add` 0x8239EB78 and `RegionList_Remove` 0x8239EC30 keep a
list (0x82DE4A90, count 0x82DE4A9C) of active (a, b) pairs. The sphere
and circle regions add themselves when they turn on and remove
themselves when they turn off.

## The exit slide (recovered code)

- `ExitSlide_Make` 0x8239ECB0 (called from 0x822A1A28) records a start,
  an end, a unit direction (straight ahead, 0 0 1, when the given one is
  shorter than 0.01), the distance and the seat.
- `ExitSlide_Step` 0x8239F010 (called from 0x8229BEC8) moves the rider
  along the direction by **2.25 m/s x dt** each frame and sets its
  transform. On its first frame it plays clip 0xFC8D859D on the rider's
  animation component (0x83657B94).
- At the end, `ExitSlide_Finish` 0x8239EDA8 checks the spot is clear
  (`Rider_IsSpotClear`, radius 0.6). If it is not, the rider goes to an
  exit point (0x822A13D0). If it is, the rider stays there, its
  controller is moved and turned on, and event kind 2 is posted.
- `Vehicle_FindExitPoint` 0x8239F440 is the exit-point search already
  in the port (`seats.rs` `clear_points`): 8 directions at 45 degree
  steps, 1.5 m past the box. Traced in addition: it remembers when each
  direction last failed, and skips a direction for 1.5 s after it failed
  (Inferred from the times kept at 3,000 ticks a second).
  `ExitSearch_InitTimes` 0x8239F258 sets all eight to 2.5 s ago. The
  rest of the search is bad instruction data from 0x8239FC00 and stays
  Open.

`SpinComp_Update` 0x8239FC68 is a virtual of an unnamed component
(table 0x820EB9C8): it turns an angle by its rate x the body's speed x
dt x 30 and switches two parts on or off by that speed (above 0.3,
below 0.9). `SpinComp_VFunc11` 0x8239FE48 is the next entry and does not
decompile. What the component is stays Open.

## The port today

| What | 360 | Rust |
|---|---|---|
| Slots | 50, numbered 1-50 | autosave and 20 (`m2-alpha` `main.rs` `PAUSE_SLOTS`) |
| Autosave slot | the one with its name, else the first free | a fixed file |
| Low space | refused at 128 KB or less (UI code 6) | not checked |
| Step minimum times | 3 s list and load, 4 s delete | none |
| Save list time | `MM/DD/YY HH:MM:SS` by region | `HH:MM:SS \| MM/DD/YYYY` (`pause.rs` `timestamp`) |
| Display name | sanitized, 32 characters | not built |
| Title settings write | at most every 315 s | whenever saved |
| Exit slide | 2.25 m/s, then placed | none |
| Exit search memory | a failed direction is skipped for 1.5 s | tried every time |

## Port checklist

1. Show the save list's time as `MM/DD/YY HH:MM:SS` (`pause.rs`
   `timestamp`), with the region forms where the region is not US.
2. Allow 50 slots, numbered from 1.
3. Pick the autosave slot as the 360 does: its own name, else the first
   free.
4. Keep the save screens up for 3 s (list, load) and 4 s (delete).
5. Write the title settings no more often than every 315 s.
6. Add the exit slide at 2.25 m/s for the exits that make one (from
   0x822A1A28).

## Measurement

Coverage: 42 functions named (tag `save-2026-12-02`); 24 are new:
6,308 to 6,332 of 38,832 functions (16.24% to 16.31%).

For the port: in the pause menu's save list, read the time shown for a
save made at a known time and compare with the 360 form; count the
slots offered; time how long the list and load screens stay up.

## Still open

- Who calls 0x822A1A28 (which exits slide).
- What the component with `SpinComp_Update` is.
- The exit search past 0x8239FC00 (bad instruction data).
- Which region values map to which consoles.
