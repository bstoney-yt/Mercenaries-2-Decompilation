# Alarm towers: steady red lights and no siren (functional bug, P2)

Issue 1756, seen in play on 2026-12-24: raised alarm towers showed steady red
lights that did not move, and no alarm was heard, though the log said an alarm
sound was started. No game files or 360 program were at hand for this note: it
was made from the mapped notes, the port's code and the report. Changed
2026-12-26; not yet played. **What caused the silence in that session is not
shown.**

1. **Original**:
   - The engine sets the tower's flag and calls its script's `OnUse`
     (0x8221E340, 0x823976A8; recovered code, `m2-game` `alarm.rs`).
   - The tower's `Alarm` script sounds the siren, lights the lamp and mutes
     the siren after 60 s (recovered data, `alarm.rs`,
     [usables.md](../usables.md)). It lights the lamp by `Vehicle.SetParts`
     (as noted in the `alarms` example). Which part it names is not noted.
   - `Sound.CueSound` (0x82340F08) starts the cue on the object it is given,
     and the sound moves with it (0x8235ED50, 0x823667B8). The request has no
     loop flag, level or distance: all come from the cue's data (recovered
     code).
   - A record whose repeat count is 255 loops until it is stopped
     (0x82837D90). A cue of several waves starts one for each track
     (0x828451C0). The level falls from the record's near distance to its far
     one (0x828424A0) (recovered code).
   - `Vehicle.SetParts` (0x82348AF8) turns parts on and off by type through
     0x82276828. `VehiclePart` records name a node and an effect. Lamps are
     switched by type (0x82276610) (recovered code,
     [turrets-and-lights.md](../turrets-and-lights.md)).
   - **Unknown**: the siren's cue, its level and distances, whether it loops,
     and whether the tower's light turns, flashes or stays steady.
2. **Ours, before** (`crates/m2-alpha/src/sound.rs`):
   - A cue not read yet is read on a thread and started afterwards
     (`follow_objects`). That start looped it only if the cue list's entry for
     a single record said so. A cue of several tracks never carried that
     answer (`KeySounds::looped` was always `None`), and the fallback to the
     cue's name was missing there. So the first siren of a session, if it is
     either kind, played once.
   - The mixer refuses a one-shot that starts too faint to hear, for good. A
     loop waits and is heard as she comes near. So the same siren, raised far
     away, was never heard at all.
   - `object sound: ... starts` was logged as the script asked, before the cue
     was read. It does not show that anything played.
   - Lights: `Vehicle.SetParts` reaches `m2-alpha`, which carries out only the
     turret calls. Nothing drives a tower's lamp: its model is drawn as it
     stands.
   - Lamps the layers place burn steadily, whatever their `LightAnimation`
     says (`lights::read_placed`).
3. **Difference**: a siren that should go on may play once or never. The
   script's request for the lamp is dropped.
4. **Likely cause**: for the silence, the lost loop (inferred; it depends on
   the siren's cue data). For the lights, the dropped request (the drop is in
   the code; that the red lights seen are the parts it names is inferred).
5. **Evidence available**: the code and the notes above. The report's log line
   settles neither.
6. **Correction** (the siren only):
   - Both starts are now one (`start_on_object`). A cue loops as its cue list
     entry says, for several tracks too; with no entry, as its record says;
     else by its name (inferred).
   - A mix that plays on has a voice for each track, as the 360 starts a wave
     for each. **This changes such a cue's levels and distances**: each track
     now has its own level draw and its own record's distances (4 to 250 m, the
     port's own, where the record gives none). Before, a mix was one voice
     that carried as far as its farthest track, so some tracks now fade
     sooner. The levels and distances of every other cue are unchanged.
   - Unlike the effects' sounds, an object's cue still leaves out its record's
     wait and its ramps in and out, as before this change.
7. **Verification**: `a_siren_read_late_loops_and_is_heard_on_coming_near`,
   `a_siren_of_two_tracks_is_two_voices_stopped_as_one`,
   `an_object_cue_loops_as_its_cue_says_else_as_its_name_does` (`sound.rs`),
   `a_mixed_cues_seconds_say_whether_it_loops` (`audio.rs`), and for the log
   line `a_raised_alarms_line_says_why_its_siren_is_not_heard`,
   `a_sirens_log_text_gives_its_level_where_she_stands` (`sound.rs`) and the
   tests in `alarm_log.rs`. All on made-up data. The gathering of a raised
   tower's name, place and lamps (`alarm_raised`, `mission.rs`) has no test.
8. **Risk**: every cue on an object goes the same way, so others that played
   once the first time (a beep, a warning) now loop until their script stops
   them, if their data says so. A siren that loops stops only if the script's
   mute after 60 s is a `Sound.StopSound` of that cue on that object; how it
   mutes is not noted.

## Not settled: the lights

Not changed. Applying the request needs three things no note has: which part
the script names, which node or effect the tower's record has for it, and, if
it is `CtrlRotation`, the axis and speed of the turn. The part's name suggests
a turning light; nothing here shows it.

## The log line

One line for each alarm raised, once its cue is read:

`alarm tower: NAME GUID at PLACE raised, D m from her; siren CUE: loops (why),
volume V at her position (level, distance fade, range, world sounds' level,
master level);
lights: the script asked for PART on (node, shown or hidden, effect), not
applied; ...`

- The volume is all of those multiplied, as the mixer has it. For a siren of
  several tracks it is its loudest track's there.
- `none asked for on it as it was raised`: the script cued nothing on the
  tower in that step. Another cue named after it was only asked for in the
  same step and may have nothing to do with the alarm.
- `its first track starts in S s`: it has a wave and its data starts it later.
- `held with the world's sounds`: the world is paused under a menu.
- `refused: too faint or no free wave`: nothing played.
- `waiting: too faint yet or no free wave`: a loop not heard yet, which is
  heard as she comes near.
- `(default)` after the range: the record gives no distances and the port's
  own are used.
- Distances are from where sound is heard: her eyes, on foot.

## Play check

Trigger an outpost alarm, stand close to the tower, listen for a minute and a
half (the siren should stop after about 60 s) and watch the lights. Then raise one from far off and walk up to it. Send the
`alarm tower:` and `object sound:` lines, and say whether the light moves or
flashes in the original at the same tower, if that can be compared.
