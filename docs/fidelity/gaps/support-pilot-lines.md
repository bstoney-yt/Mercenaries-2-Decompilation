# Support pilots' lines are not heard

Functional bug, P2, **open**: a lookup the port lacked is in, and a missing
line is now traced in the log, but whether that lookup is what Ewan's lines
needed is not shown without the game's files. The mapped notes are
[audio.md](../audio.md) (starting a cue) and
[audio-system.md](../audio-system.md) (banks); the fields and evidence
levels are those of [the fidelity README](../README.md).

Reported from play on 2026-12-24: Ewan said nothing on support deliveries
(`Ewan-None-Freeplay-Support-73`, `-89`, `-91`, `-99`, seven times in one
session), while his contract lines played.

1. **Original:**
   - The start-up script (`MrxSoundBootstrap`) loads `vo_stream` and 27
     voice banks, `vo_Ewan` and `vo_Misha` among them, and keeps them (read
     in a mission log). No other voice bank is asked for around a support
     call.
   - Recovered code: a cue's name is looked up in the loaded banks in order
     (`PalGlobalTable_FindCue` 0x82835EC8), through each bank's rows from
     cue to record (`PalBankTable_FindCue` 0x82835BF8), and a cue may start
     several waves in time (`PalCue_StepTimeline` 0x82844A20).
   - Inferred: those rows are the cue list our reader finds in a cue table.
     The world's, the interface's and the music's cues are found that way.
   - Unknown: how `vo_Ewan` names the support lines.
2. **Ours, before:** the 27 sets are read at start (`Voices::load`,
   `crates/m2-engine/src/audio.rs`; the log says 27 sets). A line was looked
   for only as a record's own first word. The cue list was never searched
   for a voice line, resident or in a script's bank.
3. **Difference:** the line is silent. The "0 banks" in the log counted only
   the banks scripts load for a while (briefings, a contract's), so it did
   not mean Ewan's was missing.
4. **Likely cause (Inferred):** the support lines are named only in the cue
   list, plain or mixed. The same gap made the PMC interior's song silent
   (`MU_SRC_UP_OP_04_for_HQ`, a mixed cue over a record of another name).
   Not ruled out: the line is named in a way our reader does not take, sits
   in a bank that is not read, or is not in the PC's data.
5. **Evidence available:** play logs, the 360 notes. No game files.
6. **Correction:** `start_cue` (`crates/m2-assets/src/voice.rs`) tries a
   record's name, then the cue lists' plain cues, then their mixed cues. All
   voices use it: any speaker's scripted lines, the scripts' banks, and
   chatter cues. A line found by the list says so in the log.
   - Invented: records first; one draw for all of a mix's tracks; a mix's
     curves, loops and tracks outside the voice stream (or the script's own
     bank) are left out.
7. **Verification:** synthetic only.
   `a_voice_cue_only_the_cue_list_names_is_found`,
   `a_mixed_voice_cue_starts_each_tracks_sound_in_its_time`,
   `a_script_banks_line_only_its_cue_list_names_is_taken` and
   `a_pilots_support_line_his_sets_cue_list_names_is_heard` (Ewan and Misha,
   through to the mixer) fail with the old lookup.
8. **Risk:** a line silent before may now be heard, chatter included. Lines
   found before are found as before.

## Reading the log of a missing line

`voice: line ... not heard` now also names the speaker's set (inferred from
the line's first word: `vo_ewan`), whether it is read, and how the read sets
name the cue. Once a cue, a thread then reads all of `English.wad` and
writes `voice: line ...: in English.wad, <block>, asset <hash>: ...` for each
place the cue's hash stands, with the six words after it, or `named nowhere
in English.wad`.

| What it says | What it means |
|---|---|
| A block other than `vo_resident` | A bank to load: find what the scripts ask for |
| `vo_resident`, "cue list: none; records named so: none" | Our cue list reader misses it: use the words |
| "its sounds are in banks ..." | Named, but its sound is not in the voice stream |
| `named nowhere` | Not in `English.wad` under that name |

## Other speakers

- Misha's set is loaded and read the same way, so his lines had the same
  lookup gap. No log has a line of his.
- Fiona, the heroes, the soldiers' radio calls (`VZSoldier01.Support.Air01`)
  and Ewan's contract lines are found by their records, as before.
- `Chris-Briefing-Contract-Oil02-28` was not found either, with
  `vo_oilcon002` read. It takes the same new lookup and logging.
- A jet pilot's set does not appear by name in the start-up list. Unknown
  which bank theirs would be; the log will name it.

## Play check

Call in two different supports, one of them a helicopter delivery, with
subtitles on, and listen for the pilot. If he is silent, keep the log's
`voice: line` entries for his lines.
