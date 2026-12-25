# Shotgun shot nearly silent

The next log showed the second open point below, a record taken where the
cue list layers several: see [mixed-cues-and-levels.md](mixed-cues-and-levels.md).

Seen 2026-12-24, native Linux build 7e3e0886, not tried on Windows: the
shotgun sounds almost silent when fired, as if suppressed. Not fixed. The
change with this note only adds to the log.

Class: Unknown pending investigation. Priority: P2.

## What the session log and the code show

| Claim | Level |
|---|---|
| The shotgun's sound set is `fa8fba6d` (hash of `shotgun`); its shot is cue `9f32cb3c` (hash of `wpn_shotgun_fire`), and the wave heard was `ce23b981` (hash of `wpn_shotgun_fire_02`), 1.62 s. | From samples (log line 13764; names found by hashing guesses) |
| It was its own cue, not the rifle's standing in (600 of 600 shots so far at log line 14278). | From samples |
| The assault rifle's shot is cue `498808cf` (`wpn_assaultrifle_fire`), heard as a wave of the same hash, 1.27 s: a mixed cue's rendering. | Inferred (only a mix is hashed by its cue, `KeySounds::mixed`) |
| The shotgun's was not a mix's rendering: it came as one wave, from a cue record, or from a bank or block of that name. | Inferred (same reason) |
| `a11fb9a1`, silent while the shotgun was held, is not the shot: the shot found its wave. It is one of the six firing and reload cues with no record. | From samples (log line 104); that it is the shotgun's reload is Inferred |
| The port plays no `weapon_fire_tail` after a gun's shot, only after a spinning gun's loop (`spins_end`). The `Sounds` table has a tail row on most sets; two tail cues shared by 27 sets find no sound. | From samples (`gun_sounds` module doc) and the port's code |
| The shot plays at its cue's level times a levelling of its wave, at most 6 dB either way, over its record's distances. | The levelling is Invented (`gun_sounds::shot_gain`) |

The gain, level and distances of either shot were not logged, so the two
cannot be compared from this session.

## Open: what the next play test should settle

- **A tail that is never played.** Whether set `fa8fba6d` has a tail row,
  and whether its cue has a sound, is not known. Whether and when the 360
  plays a tail after a single shot is not read, so the port does not start
  playing one. The shot's line names the tail cue (or `none`) and whether
  it has a sound.
- **A record taken where the cue list layers several.**
  `KeySounds::resolve` asks `CueTable::record_of` before it looks for a
  mix, and `record_of` falls back to any record whose own first word is
  the cue. If `wpn_shotgun_fire` is a mix in the cue list and one of its
  records has that name, the shot is that one layer. Not shown: it needs
  the game's tables. The log's `cue list: ...; records named so: ...`
  says it.
- **A low level in the record** (`level` in the shot's line).
- **A wave too quiet for the 6 dB the levelling may add** (`punch` under
  -15 dBFS).
- What the 360 does with the cue (its categories and mixer on a gun's
  shot) is not read.

## Ours

`crates/m2-alpha/src/sound.rs` (`play_shot`, `ShotHeard`),
`crates/m2-engine/src/audio.rs` (`KeySounds::resolve`, `cue_listing`).
Each of the hero's shots now logs set, cue, wave, gain, level, punch,
distances, falloff and the set's tail cue; the first shot of each cue also
logs how the cue, and a tail with a sound, were found, with the cue list's
entries where a record, bank or block answered. Other shooters' shots are logged once per cue.

## Play check

Fire the shotgun, then the assault rifle, from the same spot with no other
fighting, a few shots each. Say which sounds quiet, and send the log: the
`sound: shot` lines for sets `fa8fba6d` and `7473fe68`.

Tests (made-up sounds; they pin the log lines, not a fix):
`a_cues_listing_names_the_mix_a_record_of_its_name_stands_for`,
`a_banks_sounds_are_logged_with_the_cues_listing`,
`a_shots_line_names_its_cue_gain_and_wave`.
