# Script events: how `Event.Create` callbacks are kept and fired

What the 360 program does with the `Event` library the mission scripts use
for everything they wait on: timers, deaths, proximity, seats, posted
script messages and the GUI's updates. Addresses are in the Xbox 360
program (base 0x82000000). Everything is described in our own words; no
decompiler output is reproduced. Evidence labels are from
[README.md](README.md). Names in `code font` are the names now given to
these functions in the project's Ghidra database (2026-12-01).

The port's version is `m2-game` `events.rs`. What each kind reads, tests
and passes is in [script-event-kinds.md](script-event-kinds.md).

## Summary

- One **event manager** (`PgScriptEventManager`, a 0xDC-byte object at
  `*0x82F1337C`) holds every pending event. It is created when the
  script system starts (`Script_InitEventMgr` 0x8230A058).
- There are **44 event kinds**, listed in a table at 0x82B76898. Each
  entry holds a name, a factory and a **channel** number from 0 to 17.
  `Event.<Kind>` is the kind's **index** (0 to 43), not its name.
- Each channel is one source of messages. Channel 7 is **polled**: its
  events are tested once a frame. Channel 16 is the `Event.Post` queue.
  The other channels are message buses the manager subscribes to.
- Once a frame (`EvMgr_Update` 0x8234A7D0), each channel is processed in
  a **fixed order**, and inside a channel the **newest event comes first**.
  The polled channel goes last.
- A one-shot event is deleted as it fires. Deleted event objects are kept
  and reused for the same kind. They are destroyed 11 frames after they
  were deleted.

## The library (recovered code)

The native table at 0x820B8270 binds four functions: `lua_Event_Create`
0x823583C8, `lua_Event_CreatePersistent` 0x823583D0, `lua_Event_Delete`
0x823583D8 and `lua_Event_Post` 0x82358470.

**Create.** `Event_CreateCommon` 0x823582A0 takes
`(kind, params, callback, data, flag)`:

- `kind` must be a number.
- The last argument is read as a boolean: **keep through a level load**
  (flag 0x40, below).
- The callback and its data are stored as Lua references.

It then calls `EvMgr_Create` 0x8234A610:

1. It takes a recycled object of that kind from the channel's free list,
   or makes a new one with the kind's factory.
2. It sets the flags at +0x1C: 0x80 for persistent, 0x40 for "keep
   through a level load".
3. It runs the kind's parse method, which reads `params`.
4. If parsing fails, the object goes straight back to the free list and
   `Event.Create` returns **nil**.
5. If parsing succeeds, the event goes at the **head** of its channel's
   list and gets an id: **channel << 16 | serial**. The serial is a
   16-bit counter at manager+0xD8 that skips 0 and any id still in use.

**Delete.** `lua_Event_Delete` finds the id in the list named by its top
16 bits. `EvMgr_Delete` 0x8234B748 then:

- releases its references and calls the kind's release method;
- marks it deleted (flag 0x20);
- stamps it with the manager's frame counter (byte at manager+0xDA).

It returns whether there was such a live event.

**Post.** `lua_Event_Post(name, data)` hashes `name`, keeps a reference
to `data` and queues both on the post queue at 0x83650940
(`EvPost_Queue` 0x823584F8). The queue holds **60 posts**; later posts
in the same frame are dropped. The queued posts are read on the next
`EvMgr_Update`, and their data references are released after that.

## The kind object (recovered code)

Every kind's factory (`EvKind_<Kind>_New`) allocates a small object.
Each object holds:

| Offset | What |
|---|---|
| +0x00 | vtable |
| +0x08 | 7 |
| +0x0C | next in list |
| +0x10 | the callback and data references |
| +0x18 | the serial |
| +0x1A | the kind |
| +0x1B | frame deleted |
| +0x1C | flags |
| +0x20 | the kind's own fields |

The vtable has five slots:

| Slot | Use |
|---|---|
| +0x00 | parse the parameter table (false: Create fails) |
| +0x04 | release (on delete) |
| +0x08 | test: does this message (or this frame, for channel 7) fire it |
| +0x0C | on fire: push the values passed after the data |
| +0x10 | destroy |

`EvMgr_Fire` 0x8234B6B0 fires an event in three steps:

1. It runs the event's +0x0C slot.
2. It calls the callback with the data table's values and then those
   pushed values.
3. It deletes the event unless it is persistent.

## The frame update (recovered code)

`Script_Tick` 0x8230A1E8 runs from the frame update 0x8221E340. In order,
it:

1. Makes the pending script calls for `ResetSingleton`, `SaveComplete`,
   `ClientRestorePreSaveCash` and `Autosave`.
2. Runs 0x8230B2E0.
3. Runs `EvMgr_Update`.

`EvMgr_Update` 0x8234A7D0 goes through the channels in a fixed order:
0, 1, 2, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14, 15, 17, then 16 (posts), then
7 (polled). Channel 3 has no kind and no bus.

For each bus channel, while the bus has unread messages:

- It reads a batch of messages. The batch is up to 32, 56, 85, 102, 128,
  170 or 256 messages, depending on the bus.
- Each live event in the channel's list is tested against each message,
  newest event first.
- An event stops at the first message that fires it, unless it is
  persistent. A persistent event fires once for every matching message.
- On the post channel (16), every event stops at its first match,
  persistent or not. So a persistent `ScriptEvent` hears at most one
  matching post per batch.

A message that comes while its bus is full is dropped. Each bus has its own
post function, which compares the bus's count with the bus's size:

| Channel | Holds | Read at a time | Post function | Who posts (found so far) |
|---|---|---|---|---|
| 0 damage | 1,024 | 32 | 0x82155680 | every damage dealt |
| 1 deletes | 16,384 | 256 | 0x82256200 | 0x82255FF0, as an object is taken out (`Object.Remove` 0x8232FCA8 and four more) |
| 2 deaths | 1,024 | 170 | 0x82232558 | 0x82289F40 (killed by damage), 0x8222DF18, 0x824AF290, 0x824B2F10; once a life |
| 4 seats | 100 | 56 | 0x82174E58 | 33 callers: getting in (type 3), out (7), seat to seat (0xB) |
| 5 states | 20 | 170 | 0x8221F3E8 | state entered 0x822174A0, left 0x82217578; a player's controls taken 0x824385F8, given up 0x8243A398 |
| 6 context actions | 10 | 256 | 0x82436DD8 | the action taken |
| 8 air strikes | 100 | 102 | inside 0x82394890 | a strike ready |
| 9 winches | 10 | 170 | 0x82198D20 | hooked on 0x82195E58, let go 0x82195FF8 |
| 10 tows | | 170 | none found | |
| 11 clip events | 256 | 170 | 0x824102A0 | its callers 0x8240F0E0 and 0x8280F398 hand it bus 0x83209A20 |
| 13 human commands | 1,024 | 170 | 0x821752B8 | about 65 callers; `HumanActionComplete` hears word 1 = 0xB6741F78 |
| 14 human states | 1,024 | 85 | 0x824238D0 | a state changed |
| 15 physics events | 32 | 170 | 0x82161C80 | gates 0x82161460 (fully open, fully closed, stuck, unstuck, only as a moving gate gets there), a vehicle sinking 0x821A7608 (once) |
| 16 posts | 60 | 256 | 0x823584F8 | `Event.Post` |
| 17 weapons | 1,024 | 128 | 0x82287110 | taken out, put away, dropped |

A callback runs at once, inside the walk (0x8234B6B0), and a new event goes
to the head of its channel's list (0x8234A610). So what a callback makes
can be heard in the same frame:

- An event on a later channel, the polled one included, is tested this
  frame. A timer made by a bus or post callback counts this frame's time
  (0x82355480).
- A post made by a bus or post callback is heard this frame: the dispatch
  reads channel 16 until it is empty.
- An event on the channel being walked hears that channel's next batch, if
  there is one this frame.
- An event on an earlier channel, and anything a polled callback makes or
  posts, waits for the next frame.

The polled channel (7) is last. Each event in it is tested once, with the
frame time, and fires if its test passes.

When a level is loaded (0x82212468, which unloads the level's
`_preload` and `_base` layers and then calls the scripts' `LoadLevel`),
`EvMgr_DropUnkept` 0x8230A5A8 deletes every live event without flag 0x40.
Events made with the last argument true survive the load.

`EvMgr_Recycle` 0x8234B7D8 ends the update:

- It adds 1 to the frame counter.
- It moves deleted events to their kind's free list.
- It destroys free objects that were deleted 11 or more frames ago.

### Kinds and channels

The kind table (0x82B76898, 12 bytes per entry: name, factory, channel):

| Channel | Kinds |
|---|---|
| 0 (bus 0x8318C480) | ObjectHealthLessThan, GuiPlayerReceiveDamage |
| 1 (event bus 0x835A7A10) | ObjectDelete |
| 2 (bus 0x831B21C0) | ObjectDeath |
| 4 (bus 0x831C2498) | ObjectInSeat, GuiVehicleNameUpdate |
| 5 (bus 0x83207588) | GuiPauseStateChange, GuiSupportMenuEnter, GuiSeatMenuEnter, GuiGameStateChange, GameStateChange, Player |
| 6 (bus 0x832266D0) | ContextAction |
| 7 (polled) | ObjectHealth, ObjectProximity, Boundary, ObjectHibernation, ObjectIsReady, ObjectIsGrounded, ObjectIsVisible, GuiUpdate, GuiAmmoUpdate, GuiMinimapUpdate, GuiHealthUpdate, GuiVehicleHealthUpdate, GuiReticleUpdate, GuiAnimateUpdate, GuiWeaponEquippedUpdate, GuiVehicleDisguiseUpdate, GuiGameTimer, TimerRelative, Minigame, Button, Movie, HumanAnimationNearlyCompleted |
| 8 (bus 0x8322CF20) | AirstrikeDeliveryReady |
| 9 (bus 0x83232C58) | ObjectWinched |
| 10 (bus 0x83232D10) | ObjectTowed |
| 11 (bus 0x83209A20) | AnimationEvent |
| 13 (bus 0x8323F3C8) | HumanActionComplete |
| 14 (bus 0x83226AE8) | HumanStateTransition |
| 15 (bus 0x8322DA60) | ObjectPhysicsEvent |
| 16 (posts 0x83650940) | ScriptEvent |
| 17 (bus 0x83269628) | WeaponEvent |

Channel 12 (bus 0x832347E8) is read but no kind uses it.

There is no `TimerAbsolute` or `ObjectDamage` kind. Neither name appears
anywhere in the program, so on the 360, `Event.TimerAbsolute` and
`Event.ObjectDamage` are nil. No `Event.Create` or `Event.CreatePersistent`
call in vz.wad's scripts names either one directly (checked with
`wad calls`, 205 sites).

## TimerRelative (recovered code)

- **Parameters:** `{ seconds, realTime }` (`EvTimerRelative_Parse`
  0x82355408).
- **Test (0x82355480):** adds the frame's time to the time counted, and
  fires once that reaches `seconds`.
  - With `realTime` true, it counts **real frame time** (0x82B7C730).
  - Otherwise it counts **game time** (0x83133EF0).
- **On fire (0x823554D0):** takes `seconds` off the time counted, so a
  persistent timer keeps its rate.

Both clocks come from `Frame_UpdateClock` 0x82217EB0 and 0x82258F98. The
clock object at `*0x8313418C` holds them:

- +0x20 is the real frame time, never scaled.
- +0x1C is the game time. It is the real time times the time scale
  (`*0x83134130` +0x3C), and 0 while the game is paused.

## The port today

`m2-game` `events.rs` follows the 360 in these:

- `Event.<Kind>` is the kind's index from the table above; any other
  name is nil, so `TimerAbsolute` and `ObjectDamage` are gone.
- A kind that isn't a number is an error; parameters that aren't a table
  make nothing and `Create` answers nil.
- Ids are channel << 16 | serial.
- Callbacks run channel by channel in the order above, newest first in
  each channel, the posts then the polled kinds last.
- `Event.Post` holds 60 a frame.
- A callback runs as its event fires, inside the walk, so what it makes or
  posts can be heard the same frame, by the rules above.
- Every bus kind the port has is told message by message, from a queue of
  its channel's size, read in its channel's batches (the table above). A
  message is posted where the thing happens, so what is undone before the
  next update is heard both ways, and what already holds when an event is
  made does not fire it.
- `TimerRelative`'s second parameter true counts real time.
- Create's last argument true keeps the event through a level load
  (`Events::drop_unkept`).

Still different:

- Invented: an index past the table answers nil, and the GUI's four
  names the port fires itself (`TogglePDA`, `PlayerCashChanged`,
  `ShowSaveIcon`, `HideSaveIcon`) stay `Event` names. On the 360 they
  are the engine's own GUI event tables (`EventType`), which
  `Widget:SetEventHandler` files under `WidgetManager.WidgetEventIndex`.
- `AirstrikeDeliveryReady` and the gates' opening, sticking and coming
  loose are not posted (no script in vz.wad waits for the first; the
  port's gates open and shut at once), and nothing was found that posts
  to the tow bus on the 360 itself.
- A rider takes a seat at once, so the seat messages for a climb begun,
  refused or finished (types 1, 2, 5, 6, 9, 10 and 0x11) are not posted
  ([script-event-kinds.md](script-event-kinds.md)).
- A death names who did it only when that is the player, and never what it
  was hurt with: rounds and blasts are no objects of the scripts' here.
- The port has no level load and no pause yet: nothing calls
  `drop_unkept`, and the mission passes one clock for both timers.

## Still open

- What posts to the tow bus, and the buses' message words no test reads.
- The test and argument slots of the kinds the port does not yet cite.
- What 0x8230B2E0 runs before the events each frame (likely the script
  coroutines).
