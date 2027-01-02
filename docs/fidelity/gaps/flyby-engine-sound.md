# The engine of a plane flying past (playtest 20)

Audio discrepancy, P2. Brendan heard propeller planes start and stop sounding
abruptly. Which planes is not known. Traced in the 360's code and data and
corrected; **not heard in the original or in ours running with game data.**
Evidence levels are those of [the fidelity README](../README.md).

## The original

| What | Source | Level |
|---|---|---|
| The plane's own code starts the event `4d656bde` on its sound set, kept on the plane, as its run starts | 0x82395258, from 0x823945C8, 0x82393010 and 0x82393A70 | Recovered code |
| The message has no loop flag: the cue's data decides | 0x8235EAA8, 0x8235ED50, 0x82366AC0 | Recovered code |
| Eight sound sets have a row for the event. Seven of the cues are in a cue table, and all seven are listed as endless (-1 s). The eighth, `9351d4e5` of set `57674de1`, is in none | `Sounds` table and cue table `84701c9a` of the 360's `vz.wad` | Recovered data |
| Each is a mix of one to three tracks starting together, every record looping for ever, heard from 200 to 600 m | the same | Recovered data |
| Each record ramps in over 0.2 to 0.6 s and out over 0.6 to 1.0 s; one of them waits up to 0.1 s | the same; the ramps are applied by 0x82838558 | Recovered code and data |
| As the plane goes its sounds are asked to stop, and each fades over its ramp out | 0x82403918, 0x82366C28, 0x82831918, 0x828378E8. An emitter whose object is no longer there is stopped the same way (0x823667B8) | Recovered code |
| A loop too faint to start waits, where a one-shot is dropped | 0x82837D90 | Recovered code |

## Ours

Before, the tracks were played as one mixed sound, once, at full level from the
first sample. The engine ended when the sample did, or was never heard if the
plane set out beyond the cue's reach, and was cut off with the plane.

Now `GameAudio::flybys` asks `object_cue_loops`, plays a voice for each track,
looped and ramped as its record says, and lets them go with the plane. Each
track starts at its own time in the mix and draws its level and pitch from its
record's ranges, as 0x82838320 does for each sound; the mixed sound was played
at its middle level and own pitch. A cue whose data does not say it loops plays
once, as before.

## Still open

- **Levels by distance.** Each track has a volume curve over `Distance`
  (`cbe8ed58`), which the 360 sets to the listener's distance over the reach
  the sound set registers (0x8236C468). The tracks cross over with it: one is
  strongest close by, another carries far. Ours plays all of them at their
  record's level, faded only by the 200 to 600 m of the records, so a far plane
  is likely too loud and has the wrong mix. Left as it was: it changes the
  distance rules.
- **Two records for one track.** Two cues (`8b54901f`, `25b0115d`) list two
  records of weight 0.5 for a track. Ours always takes the first.
- **Later starts.** Three places start the event. Whether one flight passes
  more than one of them, and what a second start sounds like, was not settled.
  Ours starts it once a plane.

## Play check

Watch a supply plane or an air strike plane pass overhead: a steady engine that
swells and fades with distance and lasts until the plane is gone. The log has a
`sound: fly-past` line for each track, with `looped` and its ramps.

`--flyby-sound-check` flies a plane of each such set over her and prints
`flyby-sound-check: PASS` or `FAIL`. Every looping track must be heard, near
enough and with a wave, once its sound has run out twice, and be over within 2 s
of the plane leaving the map. By then the plane is out of earshot, so the ramp
out is not proven by it. It has not been run on game data here: it needs a game
install.
