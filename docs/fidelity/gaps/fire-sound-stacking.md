# Fire sounds stack (functional bug, P2)

Still heard after this change: see [mixed-cues-and-levels.md](mixed-cues-and-levels.md).

Reported 2026-12-24: fire on grass or the ground seemed to make sounds loud
enough to clip the speakers. That is what was heard, not a confirmed cause.

1. **Original**: an effect's `SoundEffect` cue starts as the effect comes
   into being (0x82403758), loops and is stopped as it goes (0x82403918)
   (recovered code, [audio.md](../audio.md)). What bounds the mix is the 64
   waves (0x82837BE0) and the levels; no limiter or compressor was found
   (recovered code). The three-copies limit (0x82362470) counts an object's
   item sounds only, per object, and each effect is its own object, so the
   360 would seem to play every fire (inferred). How loud many fires are on
   the 360 is **Unknown**.
2. **Ours, before**: one voice per effect object, up to 64
   (`GameAudio::burning`, `crates/m2-alpha/src/sound.rs`). In the session
   log (build 7e3e0886) one tree fire started 18 fire sounds back to back
   (effects 43 to 60), 8 of them cue 72a18b02 at level 0.79, one delay and
   one position (80009e4f, `..._vehicle_box_flame`); that cue at that level
   started 378 times in the session.
3. **Difference**: identical copies started together add in step. With a
   made-up full-scale buffer, one fire peaked at 0.63 of full scale and
   eight at 5.06.
4. **Likely cause**: that stacking (inferred). Not measured: whether the
   session's mix clipped, how many fires played at once, or whether this
   was the moment heard.
5. **Evidence available**: the session log, the 360 program, the port's
   mixer.
6. **Correction** (all **Invented**):
   - A fire is an effect template whose name holds `fire` or `flame`.
   - At most 3 voices of one cue within 1 m; a further one starts when one
     of those goes. The number is borrowed from the 360's item-sound limit.
   - All fires are summed apart and limited to 0.7 of full scale, or to the
     loudest single fire's peak, its tracks together, where that is higher, so a lone fire is
     untouched. Instant attack, 0.2 s release. Other sounds are not turned
     down (`FIRE_CEILING`, `crates/m2-engine/src/audio.rs`).
7. **Verification**: `identical_fires_at_one_place_do_not_stack` (before: 8
   voices, peak 5.06; after: 3 voices, peak 0.70) and
   `many_fires_are_held_together_and_nothing_else_is`. For a play test the
   log gives, every 5 s while fires are heard and as the last goes out:
   `sound: fires: most N playing at once (M copies held back), mix peak P`.
   The peak is the whole mix's, before clipping.
8. **Risk**: the fires plus loud guns and blasts can still pass full scale,
   since only the fires are limited, and the reverb's echo of them comes on
   top. A heavily limited fire may sound flattened. An effect named for
   fire that is not one (none seen looping) would be limited with them.
   Not heard in the game yet.
