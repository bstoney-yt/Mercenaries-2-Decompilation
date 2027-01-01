# The scripts step's parts in the slow frame log

Logging only, Refs #1759 (low frame rate in the city, stutters during
bombing). **What makes those frames slow is still Unknown**, and nothing here
makes one faster. The log is the port's own (invented): the original has no
counterpart that we compared it with, and nothing the game does changes.

## What was missing

The `scripts` span covers `MissionLink::tick`
(`crates/m2-alpha/src/mission.rs`). Its first part runs every tick (1/60 s),
its loop every 0.1 s of play. Much of it had no name in the log. Parts that had
one could be cut too: `hitch:` prints the 14 longest spans, the window's
`pace:` line 16 and the headless one 40.

## What the next play log says

Three lines now end their list of spans with the scripts step's parts:

```
hitch: ... untimed 3; scripts parts: interface 21.40, lua 9.02, commands 3.10, ..., smaller ones 0.01, no name 0.02 of 41.30; gpu ...
```

(The numbers are made up.) They are milliseconds in the frame on `hitch:`,
milliseconds a second on the window's `pace:` line, and milliseconds a tick on
`pace: autoplay`.

- Every part is listed, longest first, without its `scripts: ` prefix. Only
  those that would read 0.00 are put together as `smaller ones`.
- `no name` is the step's time in none of its parts.
- No part is within another, so they add up to the step, the last number. The
  `lua: ...` spans are within `lua` and stay in the list before.
- The lists before it are as they were. The new parts have their full names
  there (`scripts: interface`) when they are long enough, and can push a
  shorter span off its end.

| New part | What it covers |
|---|---|
| `before music` | Each tick, up to the music region: the memory count, marker models, quality holds, reading in and starting the scripts, camera, faces, speech |
| `minimap` | Each tick: the minimap's animation, the scripts' pause with the PDA |
| `props told` | Her place, props' hardpoints, alarm towers; what she picked up, loose props, part states (with the object scripts they run), spawners |
| `vehicles told` | Load beds, mass, winches; aircraft places, the scripts' vehicles matched to the world, foes getting out, riders |
| `people told` | Deaths (with the object scripts they run), health, places; speeds, the vehicles' too |
| `targets` | The damage checks, the contract's targets and what destroys them |
| `support` | Mines, her death and health, support calls and designators, refusals, cash and fuel, charges, wake distances, her weapons |
| `awareness` | Who is aware of her (the music), the streaming state, homing rounds |
| `censuses` | After the Lua tick: the streaming wait, collecting the Lua times, the counts logged once a minute |
| `interface` | The scripts' interface (`gui_runtime::tick`) |
| `commands` | The scripts' log, applied part states, raised alarms, a scripted hijack, then carrying out the scripts' commands |
| `tutorial` | The tutorial line |
| `jobs` | Following a job |
| `messages` | The HUD's messages; each tick, writing the mission log |

## Cost

Three marks more a tick and 16 more each 0.1 s, with six clock readings: some
340 marks a second of play. At the 1.3 to 1.6 microseconds a mark that an
earlier probe took (not repeated here) that is about half a millisecond a
second. The text is put together only when a line is logged.

## Not covered

A frame that is slow steadily logs no `hitch:` line, only the `pace:` line
every 30 s. `bench hitch:` is unchanged: that benchmark doesn't run the
scripts.
