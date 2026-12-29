# Whole-number cash and fuel, and the scripts' `tostring`

Two script behaviours from the closed drafts PR 1657 and PR 1008. Ported
2026-12-28. **Not yet played.**

Class: Functional bug. Code: `crates/m2-game/src/money.rs`,
`crates/m2-game/src/to_string.rs`.

## What main did before

- Cash was a 64-bit float, fuel and the capacity 32-bit ones, and only
  `AddCash` cut its amount to a whole number. `SetCash` and `SetFuel` did
  not read their second argument. So an amount with a fraction left a
  fraction, which the save then rounded. (No shipped price with one was
  looked for.)
- `tostring` was Lua's own. A table was written as its address, and
  `tostring(f())` stopped the script with an error when `f` answers nothing.

## The original, and the port now

Evidence is **Recovered code** (Traced), except where a row says otherwise.

| Behaviour | Original | Port |
|---|---|---|
| Cash, fuel, capacity | 32-bit whole numbers in the profile (0x83134474: +0x2C, +0x30, +0x2CC) | the same |
| An amount | Cut toward zero; a string that reads as a number counts; none: nil, no change (`ScriptArg_Int` 0x82308320) | the same |
| `SetCash`, `SetFuel` with a second argument | Only the boolean true keeps the old value (0x8233F5C0, 0x8233F760, `ScriptArg_Bool` 0x82308230). No shipped script passes one (from samples) | the same |
| `AddCash` below nothing | Taking more than she has leaves none; compared without signs (0x8233F668) | the same |
| `AddFuel` | No limit either way (0x8233F828) | the same |
| Cash past 16,777,216 | Kept whole, but a script reads the nearest 32-bit float (0x82206E50, 0x827DF7B8) | the same |
| `tostring` | Is `Sys.ToStringL` (0x82344170), Lua's own kept as `_tostring` (the line in the registration, [lua-natives.md](../lua-natives.md)) | the same |
| Of a table | One line `key - value` a pair, the last pair first; `(empty)` with none; a table inside is not opened | the same |
| Of nothing | An empty text | the same |
| Of a number | `%.14g` of a 32-bit float (0x827EB278): 0.1 gives `0.10000000149012` | the same |
| Of several values | The last but one is called with the last; if that fails, the value under them is the answer | the same, unless the last is a table |

Corrected against the drafts: they gave the last of several values, wrote a
number from 64 bits, took no numeric strings, answered nothing where the 360
answers nil, stopped a cash below nothing at none, and left the capacity a
float.

## Saves

The save file is unchanged: its record holds cash and fuel as 32-bit whole
numbers already, so older builds read the new saves. An old TOML save can
hold fractions; loading one from before the scripts' data was kept cuts them
off, and so does the retry load, through `SetCash` and `SetFuel`. That is the port's own choice: the 360
never had such a save.

## Found, not changed

Loading a save that has the scripts' data does not put the record's cash and
fuel back: `MissionLink::begin` (`crates/m2-alpha/src/mission.rs`) leaves them
out as the scripts' business, but `MrxPmc.LoadSingleton` sets them only when
`Pg.LoadIsRetry` answers true (from samples). On the 360 both are fields of the
profile record that is saved ([save_record.rs](../../../crates/m2-game/src/save_record.rs)).
Seen with a stand-in script, not with the game's own data. It was so before
this change and needs its own.

## Not ported

- The profile's "changed since the last save" bit (+0x10 bit 0). `AddCash`,
  `AddFuel` and `SetFuel` set it. The port's saves don't look at one.
- The order of a table's pairs is the port's Lua's. For keys other than 1, 2,
  3... the 360's may differ. **Unknown**, not compared.
- Several values ending in a table: the 360 walks the first value, whatever
  it is. The port lists the last.
- A number joined with `..` is still written from 64 bits, and the scripts'
  sums are done in 64 bits.
- A guid is written as the port's C library writes a pointer. The 360's is
  **Inferred** to be eight upper-case digits.
- What she starts with (100 fuel) is still **Invented**.

## Verification

- Tests: five in `money.rs`, six in `to_string.rs`, and one in `m2-alpha`
  `mission.rs` that loads an old save with fractions.
- Compared with the 360's code and scripts by reading. No recording of the
  original and no Xenia run was compared.
- **Play check needed:** load a save, buy something in a shop of a faction
  that is neutral (prices x 1.5) and call one support strike. Cash and fuel on
  the HUD must drop by the price shown, with no fraction. Save, load, and compare
  both (see "Found, not changed": a loss there is the older fault). The log
  must have no new `concatenate` error.
