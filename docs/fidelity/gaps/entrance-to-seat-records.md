# An entrance that gives no seat: records given twice

Functional bug · changed, **not yet play checked**. From a side-by-side run
of 2026-12-26: at the right of the parked Chopper in PmcCon001 (x 2764.8,
z -6.6) the port logged her entering by entrance 0x28cca449, then that it
gives her no seat, and she stayed on foot. In the original (Xenia, same
place) she got on from the right. From the left both worked.

No game data was at hand. The rules below are read from the 360 program;
that they explain the Chopper is **Inferred**, by elimination.

## What the original does

| Step | Rule | Level |
|---|---|---|
| Use key | The nearest entrance offered to her (0x82440F30, 0x82299E48, 0x8229CA90), then that one's seat (0x82299D68). No seat: no prompt (0x82432F68) and no entering (0x8229F440). **No other entrance is tried** | Recovered code |
| Entrance to seat | The vehicle's first seat she can take with a usable `EntranceToSeat` row naming the entrance (0x8229A1C8); failing that, one to hijack (0x8229A3C0) | Recovered code |
| A seat she can take | Nobody in it, and `SeatParameters` bit 19 `bCanPlayerUse` (0x8229CD70; `Vehicle.SetCanPlayerUse` 0x82346D10 changes the run-time copy) | Recovered code |
| Reading order | A template's records reach their loaders in file order (0x823E6AB8) | Recovered code |
| `SeatParameters`, `EntranceParameters` twice on one object | The later one stands (0x823D54E8, 0x823D5550, store 0x823DB988) | Recovered code |
| `SeatLink`, `EntranceLink` twice with one name | One is kept, in the first one's place. The hardpoint is the later one's, the linked template stays the first one's (0x823A3330, 0x823A3408, store 0x823D9E10; walked by 0x823DAC60) | Recovered code |
| `EntranceToSeat` twice for one entrance | The later one stands (0x823A34E0, 0x823D9E10) | Recovered code |

0x28cca449 is the hash of `entrance_passenger_b`: an exact match for a
guessed name, so the name is **Inferred**, as is that it is the pillion
seat's second entrance.

## Where the port differed

The port's way from an entrance to a seat was already the original's. How it
read the records was not:

- `SeatParameters` and `EntranceParameters`: it took the **first**.
- `SeatLink`: it kept every one, so a seat could be there twice. A script's
  `SetCanPlayerUse` is then copied back by seat name, one onto the other.
- `EntranceLink`: it took the last one's template as well as its hardpoint.
- `EntranceToSeat`: it kept every row.

[riders.md](../riders.md) maps these tables and 0x8229A1C8, but did not say
what a repeated record does; [coverage.md](../../coverage.md) lists riders
and seats without it. The port now follows the table above (`seats.rs`,
`hijack.rs`, `vehicle_class.rs`, `Table::kept` in `tuning.rs`).

**Why this should be the Chopper's fault (Inferred).** With the seat rule the
same, and the port keeping more seats and rows than the original, only a
`bCanPlayerUse` read from the wrong record can take a seat away. The other
possibility is that the original picked a different entrance at that spot;
then this change does not cure it, and the log line below will say so.

## Which vehicles

**Unknown without game data.** On an install, this lists every vehicle, the
seat each entrance gives (`NO SEAT` for one offered that gives none) and
every repeated record:

```text
cargo run --release -p m2-engine --example seatdump -- "<install dir>" ""
```

Compare it with a run on the commit before for the vehicles that changed.
The example there prints no `NO SEAT`, but does print seats and rows.

## Still different

- A seat with no `SeatParameters`: not usable by a player in the original,
  usable in the port.
- In co-op a barred seat opens while another player drives (0x8229CD70). Not
  ported.
- The hijack seat (0x8229A3C0) must be usable by a player too. The port's
  `hijack_seat` does not ask.
- `EntranceParameters`' `AlternateEntranceLink`: boats only (0x82432498). Not
  ported.
- `hijack.rs` still lists a repeated `EntranceLink` once for each record.

## Checks

- Tests on made-up records: a two-sided bike seats her from either side, and
  one test for each rule on repeated records (`seats.rs`, `ride.rs`).
- Play check: get on the Chopper of PmcCon001 and a sport bike, each from the
  left and from the right. Keep the `enter:` and `seat:` log lines. A refusal
  now says why: each seat with a row for that entrance and what bars it, or
  that no seat has one.
