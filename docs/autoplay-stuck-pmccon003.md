# PmcCon003: the bot spends its C4 on a bunker it cannot fell

Night run of 2026-12-29 (build `c02867c6c4`), stopped as `stuck` at 1262 s.
**The stall is the bot's fault.** This replaces draft PR 1471, which had the
same idea and no longer merged.

| Time | What happened |
|---|---|
| 677 to 684 s | On foot by `Solano_Bunker` with rifle and launcher empty and five C4. She aims the laser for the free bunker buster |
| 687.9 s | The scripts turn the call down. The bot notes the bunker as never to be struck again and goes on with "her own weapons" |
| 769 to 795 s | All five C4 go on the bunker. It stands |
| 795 s to the end | She aims an empty rifle at it |

Two crewed ZU-23s (`PMC003_BunkerZu23_North`, `PMC003_BunkerZu23_South`) stand
about 140 m from where she called, inside the range below. Neither was
attacked.

## What the scripts do (recovered data, the game's own scripts)

- `AntiAir` puts a hostile gun on `MrxSupport`'s list once she is within its
  range, 200 m for the "medium" level (100 m for "basic"), and takes it off
  beyond it (`AddAntiAir` line 647, `RemoveAntiAir` line 690).
- `TestAALevel` (line 711) refuses a call while a gun of the tested level is on
  the list. A test for "basic" also refuses for "medium".
- The laser designator tests for "medium" and gives "aa" as its reason. Other
  callers give the level itself. "fuel" or "nodrop" are no gun's.

So the refusal ends when the guns are gone. The port runs these scripts as they
are; nothing in them is changed.

## The change

- `anti_air_up` (`crates/m2-alpha/src/mission.rs`) reads which guns turned the
  last call down, by the reason given.
- `Autoplay::step` and `choose` (`crates/m2-alpha/src/autoplay.rs`): where other
  guns turned down a call on a mark, those are blown up first, the nearest one
  first, and the mark may be struck again. No strike is called on the guns.
  A call on such a gun itself (AllCon003's), or one refused for another reason,
  is handled as before.

The bot has no counterpart in the original. This order is invented.

Tests: `the_guns_that_stop_a_strike_are_blown_up_and_it_is_called_again`,
`only_other_guns_are_cleared_for_a_mark_and_one_at_a_time` and
`the_anti_air_that_turned_a_call_down_is_read_from_the_scripts`.

## Not shown

- That the bot now gets past the bunker, or finishes. The next bot run shows it.
- Whether her five C4 are enough for both guns, and whether she lives through
  going up to them.
- That the two ZU-23s were the guns on the list: the old log does not name them.
  The new log line does.
