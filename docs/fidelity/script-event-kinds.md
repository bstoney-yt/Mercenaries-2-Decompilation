# Script event kinds: what each `Event.<Kind>` waits for

[script-events.md](script-events.md) maps the `Event` library itself: the
44 kinds, their channels, and the order events are tested and fired each
frame. This page goes through the kinds one by one, leaving out the 16
`Gui...` kinds (their slots are in [hud.md](hud.md)). For each kind it
gives what the parameter table holds, when the event fires, and what the
callback is given after its data.

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `evk-2026-12-02`; the `EvKind_*_New` factory names are
older).

Why this system: after [pedestrian-movement.md](pedestrian-movement.md),
the biggest uncited gameplay block was 0x82350F90-0x823582A0 (100
uncited functions): the event kinds' own code. Every mission script waits
on these kinds.

## Summary

- Traced: each kind has a five-slot vtable (parse, release, test, on
  fire, destroy) in the table at 0x820D988C, 0x14 bytes per kind. A slot
  that does nothing points at the empty routine 0x8225E998, so such a kind
  passes nothing after the callback's data.
- Traced: most parameters that name objects are **object filters**
  (`ScriptArg_ObjectFilter` 0x82308A20, tested with
  `ObjectFilter_Matches` 0x82359860): a guid, a list, or an
  `ObjectFilter`. Two special guids stand for **any player**
  (0xF0000000) and **all players** (0xF0000001).
- Traced: the bus kinds fire on a **message** (a change). Only the polled
  kinds (channel 7) test a state each frame.
- Traced: `ObjectProximity` with a comparison starting `>` fires when an
  object that was inside **leaves**. Otherwise it fires every frame for
  everything inside. Matching objects are passed in one table.
- Traced: `ObjectInSeat` tells seats apart (driver, passenger, gunner,
  cargo) and has a third move, **transfer** between seats. It passes five
  values.
- Traced: two fall-through quirks. `Button` passes "rtrigger" and then
  "lbutton" for the right trigger. `Movie` passes every state name from
  the one it waited on to "stopped", then nil.

## The kinds

The message words below are the words of the bus message the test is
given, counted from 0.

### Objects

**ObjectHealth** (channel 7; `EvHealth_Parse` 0x82351050, `_Test`
0x823512A8, `_Fire` 0x82351420). Traced:

- Parameters: `{ target, comparison, value }`, or with four entries
  `{ target, part, comparison, value }`. The part is a name hash; hash
  0x27DE7135 means any part.
- The comparison is read by `Compare_Parse` 0x8234C970: `=` anywhere in
  the first two characters, then `<` or `>` first.
- The target may be any player or all players. Each player in turn is
  then tested. Any player fires on the first that holds; all players
  needs every one.
- Passes the value that held and the comparison as text.

**ObjectHealthLessThan** (channel 0; parse 0x82350E28, test 0x82350EE8):
`{ object, figure }`; passes nothing. Already described in the port's
`events.rs`.

**ObjectDeath** (channel 2; `EvDeath_Parse` 0x823515B0, `_Test`
0x823516B8, `_Fire` 0x82351758). Traced:

- Parameters: `{ filter 1, [filter 2], [filter 3] }`.
- It fires when message word 0 passes filter 1, and word 1 and word 2
  pass filters 2 and 3 when those are given.
- Passes message words 0, 1 and 2 as guids.
- The words come from the kill queue (0x831AD128, filled by 0x8217D8A0 and
  read by 0x82289F40, which posts the message), in the order {who died,
  word 1, word 2}. The damage function 0x822889F8 fills them for a killing
  hit:
  - word 1 is the damage record's word 3, what it was hurt with: the
    object whose `DamageKey` (store 0x83654BB8) or, without one, `Label`s
    the damage code reads;
  - word 2 is who is held to have done it, chosen by 0x822F1FB0 from the
    hit. 0x82289F40 compares it with the local player's character.
- Both are 0 for a script's `Object.Kill` (0x8232FEC8) and for a death by a
  state machine (0x8222DF18).
- No script in vz.wad gives a second or third filter.
- The port tests all three and passes what it knows: who did it when that
  is the player, and never word 1.

**ObjectDelete** (channel 1; `EvDelete_Parse` 0x82351870, test at
0x82355B70). Traced: `{ guid }`. It fires when message word 0 is that
guid; one object only, no filter. Passes nothing.

**ObjectIsGrounded** (channel 7; `EvGrounded_Parse` 0x82354A20, `_Test`
0x82354AA0, `_Fire` 0x82354C00). Traced:

- Parameters: `{ object, [want] }`; want defaults to true.
- `Object_IsGrounded` 0x82354AE8: a car asks its vehicle code (vtable
  +0x134). A helicopter is grounded when a value of its flight record is
  over 0.5 (Inferred: a ground-contact share). Anything else, or an
  object with no physics body, counts as grounded.
- Fires while grounded equals want; passes the object and want.

**ObjectIsVisible** (channel 7; `EvVisible_Parse` 0x823551E8, `_Test`
0x82355230). Traced: `{ guid }`. It needs the object awake (its
hibernation record's state 2) and a world position. It then sums a
visibility value over the views (0x82175F70) for a sphere at the
object's position, sized by 0x823F8540. It fires once that sum is at
least 0.0005. Passes nothing. Inferred: the value is each view's
on-screen size of the sphere (`VisQuery_SphereCoverage` 0x82355080, which
uses 1.42 × the depth as its scale).

**ObjectPhysicsEvent** (channel 15; `EvPhysEv_Parse` 0x82354D28, `_Test`
0x82354E50, `_Fire` 0x82354EA0). Traced:

- Parameters: `{ filter, name }`.
- The name must be one of five: vehicleSinking 0, gateFullyOpen 1,
  gateFullyClosed 2, gateStuck 3, gateUnStuck 4. Any other name fails
  with "Unknown event type".
- It fires when the message's type (word 1) matches and its object
  (word 0) passes the filter.
- Passes the object and the name.

### Where things are

**ObjectProximity** (channel 7; `EvProx_Parse` 0x823535C0, `_Test`
0x823538A0, `_Fire` 0x82353ED0). Traced:

- **Parameters:** `{ filter, [position], [centre guid], comparison,
  radius, [still], [flat] }`.
  - The centre is the guid's position, re-read each test, or else the
    fixed position.
  - With neither, Create fails ("target position and guid not
    specified").
  - The centre guid can't be any or all players; that fails too.
- **Flags:**
  - A comparison starting `>` sets **leave mode**. Leave mode keeps a
    list of up to 64 objects that are inside.
  - `still` only counts objects that are still (`Object_IsStill`
    0x8234CA40: speed squared under 1.90125, so under about 1.38 m/s). A
    human sitting in a vehicle is tested by the vehicle.
  - `flat` measures across the ground only (X and Z).
- **Filter of any or all players** (`EvProx_TestPlayers` 0x82353440):
  - Each player is tested against the radius. In normal mode those
    inside are kept; in leave mode those outside are.
  - Any player fires when at least one is kept. All players fires only
    when every player is kept.
- **Otherwise, the candidates:**
  - A filter holding only listed objects gives exactly those objects.
  - Any other filter gives what the world's area query 0x82153D28 finds
    in a box of the radius around the centre (at most 256). The box is
    unbounded in height when `flat` is set.
  - The query keeps:
    - props (kind 0), cars (2), tanks (3), helicopters (4), boats (10)
      and kind 12;
    - humans (1) only when not sitting in a vehicle.
- **Normal mode:**
  - For each candidate within the radius (and still, when asked),
    `EvProx_PushMatch` 0x82353338 pushes it when it passes the filter.
  - A vehicle pushes itself and each rider that passes the filter.
  - Each guid is pushed once.
- **Leave mode:**
  - Each listed object that is now at or beyond the radius (and still,
    when asked) is pushed and dropped from the list.
  - New objects within the radius that pass the filter, or have a rider
    that does (`Script_VehicleOrRidersMatch` 0x82353030), are added to
    the list.
  - So it fires only for objects it saw inside first.
- **Fires** when anything was pushed. The callback gets **one table**, a
  list of the pushed guids, also when there is only one: 0x82309A70 makes a
  table (0x827DFCC8), sets each value into it by its number (0x827DFFC8)
  and leaves it in their place. `Pg.GetAllGuidsByName` (0x82334448) builds
  its answer with the same helper. Corrected 2026-12-31: this note said
  "one value each".

**Boundary** (channel 7; `EvBoundary_Parse` 0x82354400, `_Test`
0x823546E0, `_Fire` 0x823548D0). Traced:

- **Parameters:** `{ target, region, mode, [still] }`.
  - The target is one guid, or any player, or all players.
  - The mode is read by letter: `a...` is any; otherwise the second
    letter, so "enter" is `n` and "exit" is `x`.
- **Region** (`EvBoundary_RegionKind` 0x82354288):
  - a sphere record (store 0x83654394): type 1, radius squared kept;
  - a circle record (store 0x83654654): type 2, radius squared kept;
  - a region volume (resource kind 0x6310807F), tested with
    `Volume_ContainsXZ`: type 3.
  - Anything else fails: "Invalid region - not a sphere, circle, or line
    region".
  - Types 1 and 2 are tested with the full 3D distance squared
    (`EvBoundary_InsideOne` 0x82353FD0).
- **Start state:** the target's inside state is taken when the event is
  made. With players and mode exit, it starts as inside.
- **Test:** each frame it re-tests inside. It fires only when inside
  changes:
  - enter: becomes inside;
  - exit: becomes outside;
  - any: either change.
  - With `still` set, the firing waits until the target (or the players)
    is still (`EvTarget_IsStill` 0x8234CB00, same 1.90125 limit).
- **Passes** the target, the region, and "enter" or "exit".

### Vehicles

**ObjectInSeat** (channel 4; `EvInSeat_Parse` 0x82351A80, `_Test`
0x82351C90, `_Fire` 0x82351EA0). Traced:

- **Parameters:** `{ rider filter, vehicle filter, seats, moves }`.
  - Seats are letters: d driver 1, p passenger 2, g gunner 4, c cargo 8,
    a all.
  - Moves are letters: e 1, x 2, i 4, o 8, a all.
  - Every letter of the word counts, in either case. So "pg" is a
    passenger's or a gunner's seat, "enter" is e, and "exit" is e, x and
    i: an "exit" event hears getting in too.
- **Messages** (bus 0x831C2498, posted through 0x82174E58: word 3 the
  type, 4 the rider, 6 the seat entered, 7 the seat left):
  - type 3 is getting in (bit e), posted by 0x822A0958, at once or not;
    word 7 is 0;
  - type 7 is getting out (bit x), posted by 0x822A2648 with the seat left
    in both words, but not when the vehicle is being deleted;
  - type 0xB is a move between seats (bits i and o), posted by 0x822A7198
    as the move ends. `Vehicle.TransferToSeat` (0x823474A0) starts one
    through 0x822A6FF0, which refuses a rider in no seat or a seat that is
    taken;
  - type 0x11 is a late "got in" (0x822A5990, as the climb-in ends), used
    below;
  - the rest are a climb or a move asked for, begun or refused. Only an
    event for all four moves hears those.
- Put in another seat by `Vehicle.Enter` or `EnterBySeatGuid`, a rider is
  put out of its own first (0x822A03F8 calls 0x822A1280): 7, then 3.
- **Which seat is tested:**
  - e and i test the seat moved into (word 6);
  - x and o test the seat left (word 7).
  - So i is "moved into this seat" and o is "moved out of it".
  - With letters of both sorts either seat may match, and the one entered
    is passed on.
- **Seat class** (`EvInSeat_SeatMatches` 0x82351978): from the seat
  record's flags:
  - top bit: driver;
  - neither 0x40000000 nor 0x20000000: passenger;
  - 0x40000000: gunner;
  - 0x20000000: cargo.
- **Test:** the vehicle is the seat's parent. It must pass the vehicle
  filter, and the rider (word 4) the rider filter.
- **Late entry:** for a getting-in rider whose link record has kind 7,
  the first match only sets a flag. The event then fires on the type
  0x11 message instead. Inferred: these riders count as in only once
  their climb-in ends.
- **Passes** five values:
  1. the rider;
  2. the vehicle;
  3. the seat class name ("driver", "passenger", "gunner" or "cargo");
  4. the seat;
  5. "enter", "exit" or "transfer".
- **Who uses it:** hero.lua's `EnterPassengerCallback` (`{ her, 0, "pg",
  "e" }`) reads the class name and the seat to slide her over to drive.
- **In the port:** all of this but the late entry and the messages of a
  climb under way, since a rider takes a seat at once. Vehicles get their
  template's seats as they are first boarded or asked for. Inferred: a
  rider whose vehicle has no known seats, or no free one, counts as of the
  class it was seated as.

**ObjectWinched** (channel 9; `EvWinched_Parse` 0x823520B8, `_Test`
0x82352190, `_Fire` 0x82352218). Traced; the port already follows it:
`{ carrier filter, cargo filter, mode }` (attach 1, detach 2, any 3);
passes the carrier, the cargo and "attach" or "detach".

**ObjectTowed** (channel 10; `EvTowed_Parse` 0x82352368, `_Test`
0x82352428, `_Fire` 0x823524B0). Traced:

- Parameters: `{ filter A, filter B, mode hash }`. Hash 0x3FAB092A is
  mode 1, hash 0x6A75ED48 is mode 2, anything else is 3. Inferred: these
  are "attach" and "detach", as for the winch.
- It fires when message word 1 passes A, word 0 passes B, and the mode
  shares a bit with word 2.
- Passes words 1 and 0 and "attach" or "detach".

**AirstrikeDeliveryReady** (channel 8; `EvAirstrike_Parse` 0x82355B28,
test 0x82355B70, `AirstrikePlane_ScriptInfo` 0x82355B88). Traced:

- Parameters: `{ guid }`; fires when message word 0 is that guid.
- Passes:
  - the guid;
  - a whole number from its airstrike record (+8);
  - its position;
  - its heading in degrees.

### Loading and sleep

**ObjectHibernation** (channel 7; `EvHib_Parse` 0x82352728, `_Test`
0x82352870). Traced:

- **Parameters:** `{ [layer], [object], mode, [level] }`.
  - Either a layer name or an object is needed.
  - A mode starting `a` wants awake (state 2). Anything else wants
    asleep (state 0); the level is then ignored.
- **Object** (`EvHib_TestOne` 0x82352600):
  - The object's hibernation record (store 0x8365808C) must be in the
    wanted state.
  - With a level, the object's model resource must be loaded. When the
    streaming switch at +0x4C35C of the resource manager is on, its
    loaded detail (bits 7-9 of +0x16) must also reach the level.
- **Layer:**
  - A layer resource (kind 0xE6B81A54) in status 3 passes at once.
  - In status 2 or 4, every object of that layer must pass.
- Passes nothing.

**ObjectIsReady** (channel 7; `EvReady_Parse` 0x82352C28, `_Test`
0x82352D50). Traced:

- **Parameters:** `{ [layer], [object], [level] }`.
- **When an object is ready** (`EvReady_TestOne` 0x82352AB0):
  - With an AI component (store 0x836535B0): when the AI manager has its
    agent.
  - Otherwise, with a physics body (`Object_PhysicsBody` 0x82184598):
    when a count at +0x50 of the body is at least 1.
  - With neither: when it has no model record at all.
- Then the same level check as hibernation.
- A layer needs every object of the layer ready.
- Passes nothing.

### Game and player state

**GameStateChange** (channel 5; `EvGameState_Parse` 0x823555A8, test at
0x82355628). Traced:

- Parameters: `{ state hash, [hash 2] }`.
- It fires on a channel-5 message with no player (word 0 is 0) whose
  word 1 is the state, and whose word 2 is hash 2 when one is given.
- Passes nothing.
- The port reads hash 2 as "enter" or "exit" and holds while in the
  state. The 360 fires on the message instead.

**Player** (channel 5; `EvPlayer_Parse` 0x82355730, test at 0x823557D8).
Traced:

- Parameters: `{ player or 0, hash, [hash 2] }`.
- It fires on a message whose word 0 is that player (0: any), whose
  word 1 is the hash, and whose word 2 is hash 2 when one is given.
- Passes nothing.

**ContextAction** (channel 6; `EvCtxAction_Parse` 0x823558F0, `_Test`
0x823559B8, `_Fire` 0x82355A18). Traced: `{ filter A, filter B }`. It
fires when word 0 passes A and word 1 passes B. Passes words 0 and 1.

### People and animation

**AnimationEvent** (channel 11; `EvAnimEv_Parse` 0x82355D68, test at
0x82355E00). Traced: `{ guid or 0, event hash }`. It fires when word 2 is
the event and the guid is 0, word 0 is 0, or word 0 is the guid. Passes
nothing.

**HumanStateTransition** (channel 14; `EvStateTrans_Parse` 0x82355FC8,
test at 0x823560C8, fire at 0x82356158). Traced:

- **Parameters:** `{ filter, first, second, [hash] }`. Each state is text
  "State.Sub" (`EvStateTrans_ParseState` 0x82355F00):
  - the part before the dot and the part after are hashed apart;
  - a part that is `*` or empty is 0, which matches anything;
  - text with no dot is one hash for the state, and its sub is 0.
- **Test:** each non-zero hash must equal a message word, then the
  object (word 0) must pass the filter:
  - the first state's two hashes against words 3 and 4;
  - the second's against words 1 and 2;
  - the optional hash against word 5.
  - Hash 0x27DE7135 for the last one is taken as 0.
- **Passes** the object.
- Inferred: words 3-4 are the old state and 1-2 the new one, which is
  how the port reads them (from, to).

**HumanAnimationNearlyCompleted** (channel 7; `EvAnimNearlyDone_Parse`
0x82356228, `_Test` 0x823562A0). Traced: `{ guid, seconds }`. It asks
the object's animation controller (store 0x83657C14, +0xA0, vtable +0x2C)
with the seconds, and fires when it answers true. Passes nothing.

**HumanActionComplete** (channel 13; `EvActionDone_Parse` 0x82357200,
test at 0x82357240). Traced: `{ filter }`. It fires on a message whose
word 1 is 0xB6741F78 and whose word 0 passes the filter. Passes nothing.

**WeaponEvent** (channel 17; `EvWeaponEv_Parse` 0x82358000, `_Test`
0x823580F8, `_Fire` 0x82358190). Traced:

- Parameters: `{ holder filter, event hash, [weapon filter] }`. Hash
  0x27DE7135 means any event.
- It fires when the event is any or equals word 1, word 3 passes the
  holder filter, and word 0 passes the weapon filter when one is given.
- Passes words 3 and 0 (holder, weapon).

### Input

**Button** (channel 7; `EvButton_Parse` 0x82357328, `_Test` 0x82357568,
`_Fire` 0x823576F8). Traced:

- **Parameters:** `{ player, button, mode, [own pad] }`.
  - The player can be 0. A given player must exist.
  - `own pad` defaults to true.
- **Buttons** (by name hash):

  | Button | Hash | Pad code |
  |---|---|---|
  | action | 0xFEB5B94F | 5 |
  | selection | 0x56D6752D | 6 |
  | cancel | 0x511FE123 | 8 |
  | (unnamed) | 0xE5176109 | 9 |
  | (unnamed) | 0x25C9B430 | 10 |
  | lbutton | 0x85DC41DB | 18 |
  | rtrigger | 0x26A1A6FB | 20 |
  | start | 0x37B8CDAF | 23 |
  | select | 0xFC069D05 | 24 |

  Any other name fails with "Invalid button".
- **Modes:**
  - held (0xB2B3503C), using `Pad_FindHeld` 0x82214FB0;
  - press (0xBF3CF3BA), using `Pad_FindPressed` 0x82214ED8;
  - release (0xDA146E3C), using `Pad_FindReleased` 0x82215088.
  - Any other mode tests all three. The last that holds names the mode,
    in the order press, release, held.
- **Test:** the four pads are searched. With a player, the pad found
  must be that player's.
- **Passes:**
  1. the pad's number;
  2. the button's name. Codes 9 and 10 pass no name. Code 20 passes
     "rtrigger" and then "lbutton", because its case runs on into the
     next;
  3. "held", "press" or "release".

**Minigame** (channel 7; `EvMinigame_Parse` 0x823563F8, `_Test`
0x82356730, `_Fire` 0x82356F40). Traced:

- **Parameters:** `{ player, seconds, type, ... }`. The type is read by
  its first letter:

  | Letter | Extra parameters | What it is |
  |---|---|---|
  | `a` | button 1, button 2 | alternate between two buttons |
  | `h` | button, seconds | hold a button that long |
  | `r` | stick (9-16), turns | turn a stick round |
  | `t` | button | tap a button |
  | `p` | button | press a button once |

  Any other letter fails with "Option not supported", and a bad stick
  with "not a stick".
- **Persistent:** `a`, `h`, `r` and `t` mark the event persistent. It
  keeps firing "update" until a final result, then stops being
  persistent.
- **Input hook:** parse registers the event with the player's pad
  (0x8225D288, code 0x334). Release unregisters it (0x8225D370).
- **Every frame (test):**
  - The time left drops by the frame time. Below 0, the result is
    "timeout".
  - `p`: the button pressed is "success"; any other button pressed
    (codes 1-24) is "failed".
  - `t`: the button pressed is "update"; any other button is "failed".
  - `a`: the expected button pressed (with the other one neither
    pressed nor held) is "update", and the expected button swaps. The
    first expected is button 1. Pressing any button outside the pair is
    "failed".
  - `h`:
    - the seconds count from when the event was made, held or not
      (+0x2C, set to 0 by the parse, not touched by a press);
    - down with the seconds up is "success";
    - down before is "update", every frame, with the share of the
      seconds gone by;
    - let go is "failed"; not yet pressed is nothing.
  - `r` (turn the stick):
    1. It starts once the stick's axis passes 0.8.
    2. It then tracks which quarter the stick points into and adds up
       the degrees turned. Negative turns mean the other way round.
    3. Letting the stick fall back (deflection squared under 0.64) is
       "failed".
    4. Each new quarter is "update". Reaching the turns × 360 degrees is
       "success".
- **Passes** "success", "failed", "timeout" or "update". With "update" it
  also passes:
  - `a` and `t`: the seconds since the last update, then the count is
    reset;
  - `h`: the share of the hold done;
  - `r`: the share of the turning done.

### Movies and scripts

**Movie** (channel 7; `EvMovie_Parse` 0x823579F0, test at 0x82357A68,
`EvMovie_Fire` 0x82357BA8). Traced:

- **Parameters:** `{ movie, state }`. The movie is a light userdata. It
  is looked up in a table of 4 player records, 0x5B0 bytes each, from
  0x8365E2A0 (the movie is the word at +0xD0).
- **States:**
  - "start" (0x37B8CDAF): fires once the movie's record exists.
  - "playing" (0x7AC7B8CD): fires while the record's state (+0x594) is 1.
  - "paused" (0xC74A1733): fires while that state is 2.
  - "stopped" (0xF345266C): fires once the record is gone, or idle (+0x584
    and +0x598 both 0). If the record was never seen, it waits for it to
    appear first.
  - Any other state fires at once.
- **Passes** state names, with the fall-through quirk:
  - "start" passes "start", "playing", "paused" and "stopped";
  - "playing" passes the last three;
  - "paused" passes "paused" and "stopped";
  - "stopped" passes only "stopped".
  - A nil always follows.
  - Checked in the disassembly as well as the decompiler.

**ScriptEvent** (channel 16; `EvScriptEv_Parse` 0x82357D78, `_Test`
0x82357E30, fire at 0x82357F28). Traced:

- Parameters: the post name and, optionally, a test function.
- When a post's name matches, the function is called with the posted
  data. The event fires if it returns true; with no function it fires on
  the name alone.
- Passes the posted data.

**TimerRelative**: see [script-events.md](script-events.md).

## The port today

Measured by reading `m2-game` `events.rs` (`check`) and `hijack.rs`
(`check_minigame`):

- **Missing kinds:** `ObjectTowed`, `AirstrikeDeliveryReady` and `Movie`
  have no check.
- **Proximity:**
  - The port treats `>` as "while beyond", not as "left after being
    inside".
  - It does not follow `still`.
- **Boundary:** it holds while a state is true. On the 360 it fires on a
  change.
- **Other kinds:**
  - `HumanStateTransition` doesn't take the fourth hash.
  - `ObjectIsReady` and `ObjectIsVisible` stand in with "awake" and the
    world's own visibility.
  - `ObjectHibernation` has no layer form and no level.
- **Minigame:**
  - `t` and `a` pass 0 rather than the seconds since the last update.
  - A wrong button doesn't fail `t` or `a`.
  - `h`: done, checked ten times a second.
  - `r` is missing.

## Port checklist

1. `ObjectProximity` leave mode: keep the objects seen inside (up to 64)
   and fire for each that reaches the radius. The normal mode fires every
   frame while anything is inside. Add `still` (speed squared < 1.90125,
   a seated human by its vehicle).
2. Candidates for a non-list filter: props, cars, tanks, helicopters,
   boats and kind 12 in the radius box (256 at most); humans only on foot;
   a vehicle counts for itself and for each matching rider.
3. `Boundary` fires on a change, not while a state holds; it passes target, region, "enter"/"exit", and
   with `still` waits until the target is still.
4. `ObjectInSeat`: done, but for the late "got in" for kind-7 riders.
5. `ObjectDeath` filters 2 and 3: done;
   `HumanStateTransition`'s optional fourth hash; `WeaponEvent` and
   `ObjectHealth`'s wildcard hash 0x27DE7135.
6. Add `ObjectTowed` (as `ObjectWinched`, hashes 0x3FAB092A /
   0x6A75ED48), `AirstrikeDeliveryReady` (guid, record number, position,
   heading in degrees) and `Movie` (states and the fall-through names).
7. Minigame: wrong-button failures for `p`, `t` and `a`; `r` stick turning (0.8 start, 0.64 drop,
   90 degree quarters); "update" values as above.
8. `ObjectIsReady`: AI agent present, or physics body count ≥ 1, or no
   model; plus the level check shared with `ObjectHibernation`.

## Measurement

Coverage: 120 functions named (tag `evk-2026-12-02`; 38 of them were
cited before without names). With the factories and other functions this
page cites, 104 are new: 6,047 to 6,151 of 38,832 functions (15.6% to
15.8%). Twelve slots (the tests and releases at 0x82354E40, 0x82355628,
0x823557D8, 0x82355B70, 0x82355E00, 0x823560C8, 0x82356158, 0x82356720,
0x82357240, 0x82357A68, 0x82357E10 and 0x82357F28) have no function in
the Ghidra database. They were read from the disassembly and are not
counted.

For the port, one measurement covers checklist items 1-4. Run a fixed
autoplay route through a mission that uses proximity, boundary and seat
events. Count each kind's firings and the values passed, before and after
the change.

## Still open

- What the bus messages' words are in general (word 1 and 2 of a death,
  words 3-5 of a state change).
- Which text hashes to 0x27DE7135. The port reads it as `*` for parts and
  as "Any" for weapon events.
- Button codes 9 and 10 (no name is passed).
- The visibility routine's per-view value (0x82355080) and the size it
  is given (0x823F8540).
- Kind 12 in the proximity candidates.
- The record kind 7 that delays "got in", and the number in the
  airstrike record at +8.
