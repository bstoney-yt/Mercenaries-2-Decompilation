# Radio songs never started

Changed 2026-12-31; not yet played. The fields and evidence levels are those
of [the fidelity README](../README.md). **Nothing here was compared with the
running original**: its side is read from its code and scripts.

- **Original**: `Sound._GetLibVersion` (0x82344050) pushes the constant 12
  (Recovered code). The music script (`f75d6cf1`), from version 11 on, clears
  and fills the list of states a radio may take over from: `none`, `silence`
  and `explore` (Recovered data; 0x82341F30, 0x82341E88). A radio in reach
  starts only over one of those or the radios' own state (0x82362E30,
  Recovered code).
- **Ours, before**: the port answered 10.
- **Difference**: the list stayed empty, so no radio could start.
- **Correction**: the port answers 12.

## What the number changes in the scripts

Every script asset of the 360's five archives was searched for the native's
name (643 in `vz`, 26 in `shell`, one each in `loading`, `english` and
`french`). Three scripts ask for the version, each once (Recovered data):

| Script | From | With 10 | With 12 |
|---|---|---|---|
| `MrxSoundBootstrap` (`56d4fe1d`) | 10 | picks its reverb preset by name | the same: no change |
| `MrxMusic` (`f75d6cf1`) | 11 | clears and sets source music *transitions*, natives that do nothing here and in the 360 (0x828280B0) | names the three entry states; the port has both natives |
| `MrxSoundBanks` (`9caa13be`), `RequestAmbienceBank` | 12 | does nothing | passes the bank's name on to `Sound.RequestAmbienceBank` (0x82342D88) |

The last has one caller, the hijack of Solano's Mi-35 (`cb69d7b7`), which asks
for the voices `vo_solanoAHJ`. The port notes the bank and reads nothing, so
nothing breaks and nothing more is heard than before.

`Sys.GetVersion` is another native, and is not changed.

## Still not as the original

- The bank asked for in that hijack is not loaded for the request. The 360
  drops the bank asked for this way before and puts the new one in its list of
  20 (0x82364CA0, 0x82364C10: Recovered code); how it is loaded from there was
  not traced. Whether its lines are heard in the port was not checked.
- **Combat music near a radio.** A radio that plays keeps playing over the
  score's own move to the combat music. The fault was there before, but could
  not be met while no radio played. The change "Combat music starts near
  radios" (pull request 1948) ends the radio there, as the 360 does.
- The radios' other differences are in [GAPS.md](../GAPS.md) (Radios).

## Verification

Tests: `the_scripts_name_the_states_a_radio_may_take_over_from` and
`crewed_vehicles_spawn_with_a_pilot_and_the_player_has_fuel` (the number);
both fail with 10. In the game: `--radio-song-check`, with the game's own
scripts. Play check: stand within 25 m of a working radio in free play, with
nobody hostile about, for a few seconds: a song starts.
