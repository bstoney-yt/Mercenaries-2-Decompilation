# Mixed cues heard as one record, and the mix over full scale (functional bug, P2)

Seen in the 2026-12-24 evening play test: burning grass still sounds like
many copies stacked, and the shotgun is almost silent beside the RPD. Follows
[fire-sound-stacking.md](fire-sound-stacking.md) and
[shotgun-shot-quiet.md](shotgun-shot-quiet.md). Refs #1734, #1733.

1. **Original**
   - A cue's name is looked up in the loaded banks in order (0x82835EC8),
     through each bank's rows from cue to record (0x82835BF8), and a cue of
     several waves starts one for each (0x828451C0, 0x82844A20), each at its
     record's level (0x82842E40) times its track's and its category's
     (0x82838558) (recovered code). That those rows are the cue table's cue
     list is inferred.
   - The bound on what plays is the pool of 64 waves: past it a new sound
     takes the quietest one's wave or is not started, a loop waits
     (0x82837BE0) (recovered code). A fire of four tracks asks for four.
   - Three copies of a cue are counted only for one object's item sounds
     (0x82362470); each effect is an object of its own (recovered code).
   - Ducking: the scripts' category fades and the master fade (recovered
     code). No ducking of one sound by another, no limiter and no compressor
     was found. **Unknown**: what the 360 does with a mix over full scale,
     and whether a cue or record field limits its instances (none is mapped).
2. **Ours, before**: `KeySounds::resolve` (`crates/m2-engine/src/audio.rs`)
   took the first record whose own first word is the cue before looking for a
   mix. So in the session's log:

   | Cue | Its list entry | Heard |
   |---|---|---|
   | `9f32cb3c`, shotgun | 9 tracks, `08e43a91` 1 to 9 | #1 alone, level 0.10 |
   | `709ec787`, RPD | 6 tracks, `da560b24` 1 to 6 | #0, none of its tracks, 0.67 |
   | `33a071cc`, carbine | 9 tracks, `50333181` 1 to 9 | #0, none of its tracks, 0.80 |
   | `72a18b02`, box flame | 4 tracks, endless | #36 alone, 0.79 |
   | `fe9e7626`, effect | 2 tracks, endless | #10 alone, 0.60 |

   (From samples: the log's `cue list` and `records named so`.) A record
   named after a cue that does not have it as a track shows that the name
   does not say what the cue plays. The fires were up to 29 voices of that
   one record, and the mix peaked at up to 1.75 before being cut at 1.
3. **Difference**: the shotgun's shot was one quiet layer of nine; every
   fire was the same single layer; the mix clipped.
4. **Likely cause**: the lookup order (shown by the log and the code). That
   it is all of what was heard is inferred.
5. **Evidence available**: the session's log, the mapped 360 notes
   ([audio.md](../audio.md), [pal-sound-engine.md](../pal-sound-engine.md)).
   The other tracks' levels are in the game's files only.
6. **Correction**
   - The cue list first, plain or mixed, a table at a time; a record by its
     name only for a cue in no list (`KeySounds::of_cue`).
   - A mix's track plays at its record's level times its own; a level of 0
     is silent, in a plain cue too (it was played at full), and a track recorded at another rate
     is heard (it was left out).
   - An endless mix with looping records plays a voice a track, each with its
     own loop, ramps, wait and distances (`KeySounds::layers`,
     `GameAudio::burning`).
   - **Invented**: the fires hold at most 32 of the 64 waves, the loudest of
     them (`FIRE_WAVES`), so that a burning field does not silence the rest.
   - **Invented**: a limiter on the whole mix (at once, back over 0.2 s) in
     place of the cut at full scale (`Mixer::take_peaks`). A mix that fits is
     not touched.
   - The fires' 0.7 ceiling (**Invented**) is raised to the peak of the
     loudest single fire, its tracks summed, so a lone fire of several tracks
     is not turned down by it.
   - Kept, **Invented**: three copies within 1 m; the
     levelling of a gun's shot by up to 6 dB (`gun_sounds::shot_gain`); a
     mix's sum scaled down where it passes 16 bits (`mix_layers`).
7. **Verification**: made-up sounds only.
   `a_mixed_shot_is_all_its_tracks_not_the_record_of_its_name`,
   `a_record_of_a_listed_cues_name_is_not_what_it_plays`,
   `an_endless_mix_plays_on_track_by_track`,
   `a_lone_fire_of_several_tracks_keeps_its_level`,
   `a_record_of_level_0_is_silent`,
   `an_endless_mixs_wet_track_is_silent_on_dry_ground`,
   `fires_leave_half_the_waves_to_the_rest`,
   `a_mix_over_full_scale_is_turned_down_not_clipped`,
   `a_field_of_fires_keeps_to_its_waves_and_does_not_clip`.
   In the log: the first shot of each cue and each fire cue read give
   `levels table#record level x track level` for every track; the fire and
   blast lines give the peak after and before the limiter, and the fires'
   waves.
8. **Risk**
   - A plain cue whose record's level is 0 is now silent.
   - Every listed mix that shared a name with a record changes, not only
     these: other guns, blasts, some interface and contact sounds. Some will
     be louder.
   - A shot is still mixed into one voice, so it takes one wave where the 360
     takes one a track, its tracks' drawn levels and pitches are at their
     middles, and all carry as far as the farthest.
   - A loud blast now dips everything else for about 0.2 s.
   - A track that loops itself over a record that does not is played once.

## Not shown

Whether the shotgun is now as loud as on the 360, or as the RPD: its other
eight tracks' levels were not in the log. Whether many fires sound right: how
loud they are on the 360 is not known.

## Play check

Set one patch of grass alight, listen, then set much alight and compare. Then
fire the shotgun and the RPD from one spot, a few shots each. Send the log:
the `sound: fires:` and `sound: shot` lines.
