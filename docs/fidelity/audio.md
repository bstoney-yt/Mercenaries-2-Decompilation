# Audio: how the game picks, starts and limits its sounds

This page maps the gameplay side of the 360 program's sound, around what
the port already has. It covers:

- the sound system's frame and its event queue;
- how an event (a set, an event handle, a parameter) becomes a cue: the
  `Sounds` table lookup and its scoring;
- the events that vehicles and contacts post;
- radios (music sources) and when the music follows them;
- what the Pal sound engine does when a cue starts: distance level, the
  start delay, and stealing a wave when none is free.

The low-level mixing (XAudio voices, the mixer) is replaced in the port
and is only named here.

Banks, the music player's crossfades, the frame's hand-off to Pal and
the one-shot pools are in [audio-system.md](audio-system.md).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md). Names in `code font` are the names
now given to these functions in the project's Ghidra database
(2026-12-02, tag `audio-2026-12-02`).

## Already in the port

| What | 360 | Port |
|---|---|---|
| Fade with distance | 0x828424A0, 0x828375F8 | `m2-engine` `audio.rs` `Falloff` |
| Cue tracks and curves | 0x82841308, 0x82836800, 0x82844418 | `audio.rs` |
| A voice's level | 0x82838558 | `audio.rs` |
| Gearbox and engine loops | 0x82368080, 0x823696E8, 0x82368C68 | `sound_gears.rs` |
| A template's sound as it spawns | 0x82403758 | `spawn_sound.rs` |
| Guns' cues from the `Sounds` table | table rows | `gun_sounds.rs` (lookup inferred) |
| Scripts' `Sound.CueSound` | 0x82340F08, queue 0x83224D60, 0x8235ED50 | `m2-alpha` `sound.rs` |
| Spoken lines and chatter | 0x82277B38 and others; chatter in [contracts.md](contracts.md) | `vo.rs` |
| Dynamic music | 0x823633E8, 0x82362898 and others | `music_machine.rs`, `music.rs` |
| Radios | records only | `music_source.rs` |

## The frame (`Sound_Update`, 0x8235CD20)

Called once a frame by the game loop (0x8221E340). Traced:

1. While the sound system is not ready, the scripts' cue queue
   (0x83224D60) is drained without playing, and banks keep loading
   (0x82364828).
2. Otherwise, in order:
   - emitters and their parameters are gathered (0x8236CAE0, then
     `Sound_GatherEmitterParams` 0x8236C468);
   - banks load and unload (0x82364828);
   - the music runs (0x82362898, with the radios below);
   - the game's own handlers run (0x8235EFA0: seat changes, pickups,
     contacts);
   - the event queue is drained (`SoundEvents_Drain`, 0x8235EAA8);
   - finished sounds are reported back to the music and the scripts.

## Events and the `Sounds` table

Game code asks for a sound by posting an **event** to the queue at
0x83220B28 (0x82174F88). An event names the object, start or stop, a
**sound set**, an **event handle**, a **parameter**, and a value. Traced.

### Draining (`SoundEvents_Drain`, 0x8235EAA8)

For each event, the cue is found by (set, handle, parameter):

- first in a cache of the last **32** lookups (a ring, oldest
  overwritten);
- otherwise by `SoundTable_FindCue` (0x8236CD40), and the answer is
  cached, even when it is no cue.

The event and its cue then go to the player (0x8235ED50). The scripts'
own queue (0x83224D60) is drained after. Traced.

### The lookup (`SoundTable_FindCue`, 0x8236CD40)

There are two tables (Inferred: the `Sounds` tables of `vz.wad` and
`shell.wad`). Each is used only when its kind is 2 or 4. Traced:

1. The table's row search (0x82411638, the same one the animation table
   uses) finds the row for the three keys, wildcards allowed.
2. The row is scored, key by key: **+1** for an exact match, **0** where
   the row holds the table's wildcard, **-3** for anything else.
3. The best score over the two tables wins. A score must be above 0, so
   a row matched only by wildcards gives nothing.
4. The answer is that row's `SoundID`.

0x27DE7135, which game code passes as "any set" or "any parameter",
hashes as `*`. Inferred: the wildcard.

## What posts events

### Contacts (`Sound_OnContactEvent`, 0x82360BA0)

Handled from the game's handlers each frame. A contact names two
objects and a kind. Each object's sound set comes from its
`SoundEffect` record (0x83654C50); a missing one is the wildcard. Traced:

| Kind | Event handle | Start or stop |
|---|---|---|
| 1 | 0x59884CB2 | start |
| 2 | 0x1251C0AD | start |
| 3 | 0x13611EE2 | start |
| 4 | 0x13611EE2 | stop |

The set is the second object's, and the **parameter is the first
object's set**. So a row can give one sound for "this thing hit by that
thing". Inferred: kinds 1 and 2 are one-off hits, and kinds 3 and 4 start
and stop a loop (a scrape). The three handles' names are open.

### Vehicles

Each vehicle with an engine has a controller run each frame
(`VehicleSound_Begin` 0x82368E50 sets it up; 0x823696E8, already in
`sound_gears.rs`, runs it). Traced:

- **Wheeled** (`VehicleSound_UpdateWheeled`, 0x8236A040; vehicle kind 3):
  it works out throttle, slip and speed for the gearbox. It posts the
  start and stop of event 0x542013FC when a value on the vehicle's first
  part turns above 0 and back to 0. Then it runs the suspension check.
- **Suspension** (`VehicleSound_Suspension`, 0x82368880): for each wheel,
  the change in compression since the last frame. A wheel whose
  compression stops falling and starts rising posts `Suspension_Hit`
  (0x7817A46C), with the strength as the value, when it is under the
  vehicle's limit. A ramp from 0 to 1 at twice the frame time tracks
  whether any wheel is fully compressed (over 0.998). When it falls from
  1, `Suspension_Landing` (0x988B0BBE) is posted.
- **Helicopters** (`VehicleSound_UpdateHeli`, 0x82369C80; kind 4): pitch
  and roll are set as 0 to 1 values (0.5 level) and the rotor speed is
  read. `Rotor_Loop` (0xA38935F0) is started and stopped as the rotor
  part comes and goes. Event 0x4DFAB0F8 starts and stops like the wheeled
  one.
- **A contact loop** (`VehicleSound_ContactLoop`, 0x82366DF8): a 0 to 1
  ramp at the frame time follows whether the vehicle is touching and
  moving slower than 2 m/s sideways. The ramp leaving 0 starts event
  0x376DE087; reaching 1 stops it and starts 0xD0A412B0. Both use the
  parameter 0xB2BAFFF9. Their names are open. **Correction
  (2026-12-30):** it is a pull away from a stand, throttle on under a
  small speed, with the surface's class as the parameter
  (`sound_gears::DriveSounds`).
- **The throttle** (0x823685B8): 0xA99C0571 starts as it comes over 0 and
  0x3C4E6551 as it goes; each stops the other. Only the player's vehicle.

The names in `code font` for events (`Suspension_Hit`,
`Suspension_Landing`, `Rotor_Loop`) were found by hashing guesses.
0xCBE8ED58, an emitter parameter, hashes as `Distance`.

## Radios (`MusicSources_Update`, 0x82362E30)

Up to **8** radios are checked each frame against the listener. Each has
an object, a playlist and a reach. Traced:

- A radio counts when the listener is within its reach. This confirms
  that `music_source.rs`'s second field is the reach.
- The choice settles only after **1.5 s** without change.
- Entering a radio's reach switches the music to its playlist, but only
  when the current music group is the radio's or one of its allowed
  ones. The group played before is kept.
- Leaving the reach of the radio that is playing restores the kept
  group.
- `MusicSource_Step` (0x82363230) then starts the playlist's next cue on
  the radio (through the cue queue) and times it to its length.

## Starting a cue: level, delay, stealing

These are Pal sound engine steps that change what is heard, so the port
should match them.

### Start (`PalInstance_Start` 0x82838320, `PalInstance_StartWave` 0x82837D90)

- The cue is found in the loaded banks (`PalGlobalTable_FindCue`,
  0x82835EC8: the banks are searched in order).
- **Start delay.** For a cue whose record asks for it, the start is
  pushed back by distance × 0.0029386699 (1/340.3, the speed of sound)
  × 0.001. Traced; why the extra 0.001 is there is open. As written,
  the delay is under a millisecond at 300 m.
- **Level.** A 3D cue's level is its record's volume × the distance fade
  (`Falloff`). A 2D cue's level is its volume. A one-shot whose level is
  under 0.01 is not started. Traced.

### When no wave is free (`PalInstance_StealWave`, 0x82837BE0)

- If the pool of waves (0x82E7D770 +0x4C) is empty, the **quietest**
  playing instance is found (`PalEngine_QuietestInstance` 0x82831278,
  by `PalInstance_Level` 0x828379C0).
- If the new cue is no louder than that one, it is not started: a
  one-shot is dropped, and a loop waits.
- Otherwise the quietest instance gives up its wave to the new cue. A
  looping one keeps its place and can start again later.

- A playing 3D sound whose distance fade reaches 0 gives up its wave the
  same way (`PalInstance_Update` 0x82838558): a one-shot ends, a loop
  waits and tries again every frame.
- The pool holds **64** waves. `PalEngine_Init` (0x82830B28) reads the
  pool sizes from the settings 0x8236B3A0 gives it; `PalEngine_CreatePools`
  (0x82833678) makes the pool at +0x4C with the one at +0x06, 0x40.

Traced. Ported: `Mixer` in `m2-engine` `audio.rs` (`WAVES`).

Differs: the port's fires hold at most 32 of the 64 (`FIRE_WAVES`,
invented), and a mixed cue takes one wave where the 360 takes one a track,
except an endless mix on an effect, which plays a voice a track
([gaps/mixed-cues-and-levels.md](gaps/mixed-cues-and-levels.md)).

The master voice 0x8283D5C8 makes carries one effect with 48 bytes of
settings (the reverb's size; which effect is inferred). No limiter or
compressor was found: the 64 waves and the levels are what bound the mix.
The port turns its whole mix down where it would pass full scale (invented).

### Things breaking (port)

A break has no cue of its own on the 360: its template's `SoundKey` is
read only for two things meeting, a contact or a hit (0x8235E3A8,
0x8235E190), so it is heard as a contact (that the pieces meet the ground,
and at the moment of breaking, is inferred: `destruct.rs`). Contacts are
kept three a frame (0x82361CE8) and play through a pool of 10
(0x82361DB8, [audio-system.md](audio-system.md)).

The port played every break as a voice of its own at once (read from its
code). Inferred, not measured with the game's data: that a blast among
trees breaks many things heard by one audible cue, so their copies add up
and clip, and that this is what players reported. Test
`breaks_in_one_frame_do_not_stack_past_the_contact_limit`, with a made-up
buffer: 30 breaks were 30 voices at a peak of 1.0, and are 3 at 0.48, one
being 0.16. They now go the contacts' way (`GameAudio::play_breaks`).
Invented: the three nearest with a sound (the 360 takes the most mass), a
key not yet read taking only a place left over, and breaks' own three and
own pool of 10, apart from the vehicles' contacts.

Effect objects' sounds (state effects, burning) start one voice each, up to
the 64 waves, except fires', which are limited
([gaps/fire-sound-stacking.md](gaps/fire-sound-stacking.md)). For a play test the log gives, when breaks are left
out, how many broke and were played by key; and for the second after a
blast or a break, the mix's peak after and before its limiter, the most voices at once
and the effect sounds started by cue.

### Mix level (`PalSoundWave_UpdateMixVolumes`, 0x828439E8)

A wave's mix level is the product of its levels (cue, category, fade),
doubled when a flag is set, held to 0 to 2. Traced.

## Port checklist

1. Event lookup: the two `Sounds` tables, the +1 / 0 / -3 score, best
   over both tables, the score above 0, a 32-entry cache.
2. Contacts: kinds 1 to 4 with the hit object's set as the parameter.
3. Vehicles: `Suspension_Hit` on a wheel's compression turning, with its
   strength; `Suspension_Landing`; `Rotor_Loop` start and stop; the
   contact loop ramp.
4. Radios: 8 sources, reach, the 1.5 s settle, allowed groups, restore on
   leaving.
5. Pal: skip one-shots under 0.01; steal from the quietest only when
   louder; the mix level held to 0 to 2.

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x8235CD20 | `Sound_Update` | The sound frame |
| 0x8235EAA8 | `SoundEvents_Drain` | Events to cues, with the cache |
| 0x8236CD40 | `SoundTable_FindCue` | Scored lookup over two tables |
| 0x82360BA0 | `Sound_OnContactEvent` | Contact kinds 1 to 4 |
| 0x8236C468 | `Sound_GatherEmitterParams` | Emitter parameters |
| 0x82368E50 | `VehicleSound_Begin` | Controller setup |
| 0x8236A040 | `VehicleSound_UpdateWheeled` | Wheeled vehicles |
| 0x82369C80 | `VehicleSound_UpdateHeli` | Helicopters |
| 0x82368880 | `VehicleSound_Suspension` | Hits and landings |
| 0x82366DF8 | `VehicleSound_ContactLoop` | Contact ramp |
| 0x82362E30 | `MusicSources_Update` | Radios |
| 0x82363230 | `MusicSource_Step` | Radio's next cue |
| 0x82838320 | `PalInstance_Start` | Start a cue |
| 0x82837D90 | `PalInstance_StartWave` | Level, wave, steal |
| 0x82837BE0 | `PalInstance_StealWave` | Give up a wave |
| 0x82837858 | `PalInstance_ReleaseWave` | Free a wave |
| 0x82838558 | `PalInstance_Update` | An instance's frame: start, level, give up |
| 0x82837B20 | `PalInstance_Stop` | Stop a cue |
| 0x828379C0 | `PalInstance_Level` | Volume × fade |
| 0x82831278 | `PalEngine_QuietestInstance` | Steal candidate |
| 0x82835EC8 | `PalGlobalTable_FindCue` | Cue in the banks |
| 0x828357D0 | `PalEngineXenon_Update` | Listeners, sources, mix |
| 0x8283CAB0 | `PalSoundSource_Update` | A source's frame |
| 0x828439E8 | `PalSoundWave_UpdateMixVolumes` | Mix level |
| 0x8283EBC8, 0x8283FF00 | `PalVoiceManager_Acquire*` | XAudio voices (replaced) |

## Still open

- The names of the contact handles, the wheeled and helicopter event, and
  the contact loop's events.
- The extra 0.001 in the start delay.
- What the second `Sounds` table is, and its kinds 2 and 4.

## Effect sounds: loops, waits and ramps

Traced in the 360 code (2026-12-17):

- An effect is an object. Its `SoundEffect` cue starts as it comes into
  being (0x82403758), moves with it and is stopped as it goes (0x82403918).
  An effect with `AutoDelete` goes after `Duration` give or take
  `DurationVar`; one without stays.
- A long record's block at 0x2C: its first byte is the wave's repeat count,
  255 for ever (0x82837D90). Every fire cue loops.
- Its envelope (flag +3, floats +4 and +8): the level rises in a line over
  the first as it starts and falls over the second once stopped
  (0x82838558, 0x828378E8).
- Its wait (floats +0x10 middle and +0x14 either side, not under 0) is drawn
  as a sound starts (0x82842ED8); the wave is only let play once that long
  has passed. The box flame waits 0, the canopy fires 0 to 0.25 s.
- A tree top's fire templates show nothing themselves: a `GenericLOD`
  spawns a near (under 50 m) or a far stand-in, each living 7.5 +- 2.5 s.
  When a stand-in goes on its own its owner is deleted (0x82405538), so the
  fire and its sound end with it.

