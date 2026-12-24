# Helicopter delivery: release and heading

Added 2026-12-24. For this subject it replaces what
[GAPS.md](../GAPS.md) says in delivery row 8 ("coming in measured from its
load") and in the careful-drop steadiness note ("Not ported"). The traced
task is in [support-strikes.md](../support-strikes.md).

## Spinning as it comes in (Functional bug)

Brendan saw VzaCon001's jeep delivery (build-20261224-f7e9276) fly
erratically and still drop the jeep. What was seen is **not confirmed** to
be this: the flight's start and drop type are not known.

- **Original:** Unknown. Whether `HeliDeliver` (`TaskHeliDeliver_Think`
  0x822AFA18, fly call at 0x822AFF58) sends a heading hold, or lets its
  sticks go first, is not traced.
- **Ours, before:** the last fly call of a careful drop (and of a careless
  one within 10 m) sends no turn, and a stick message holds until the next,
  so the last turn of flying round stayed set and the helicopter spun.
- **Correction (Invented):** it holds its heading there
  (`m2-engine` `heli_pilot.rs` `deliver`, `deliver_careless`), as the 360's
  pickup does in the same place (0x822AFF88) and its hover (0x822D35A0).
- **Verification:** `coming_in_it_does_not_keep_an_old_turn` and
  `a_careful_drop_does_not_spin_over_the_point` fail without the hold.

## Where a careful drop lets go (Behavioral discrepancy)

- **Original:** Inferred: coming in, the winch is brought over the point
  (0x822AFF58 → 0x822D39F0, offset from the mind's +0xB0, the winch's
  +0x1DC, 0x82198638), and the load is let go while it hangs steady
  (0x822BCDC8 flag 0x04: under 2 m off the winch across, under 4 m/s against
  the helicopter). **Unknown:** which position 0x822AFA18 measures the
  release's 2 m from. To settle it, find which vector the compare before
  `Heli_PressWinch` 0x822D3238 sets against the drop point. Also to settle:
  [support-strikes.md](../support-strikes.md) reads flag 4 of that test as
  the cable being out.
- **Ours:** the winch within 2 m of the point (**Invented**), the underside
  within the drop height and the load steady
  (`heli_pilot.rs` `hangs_steady`; speed on all three axes and the load's
  body origin are Inferred). A load on no cable counts as steady.
- **Invented** (`UNSTEADY_HOLD`): after holding an unsteady load in place
  for 4 s in all, it lets go anyway. A tall load can ground behind the winch
  and never hang steady again. The 360 has no such bound.
- **Difference:** a load may rest further than 2 m from the point, and the
  nightly's `delivery-missed` check, which judges the load, can flag it.

The 180 s late release (`flights.rs` `INBOUND_LONGEST`, Invented) stays.

## Measurement

`sweep_of_delivery_starts` (ignored test, `m2-engine`
`physics/delivery_tests.rs`): a stand-in Alouette and jeep, 24 starting
headings, 20 to 300 m from the point, 2 heights, 240 starts for each kind of
drop. The pilot is told the winch and the load's steadiness as `m2-alpha`
tells it. Careful drops:

| | without the heading hold | with it |
|---|---|---|
| never let go in 180 s | 0 | 0 |
| turned over 90° within 7 m of the point | 38 | 0 |
| worst turn there, degrees | 444 | 49 |

All 240 careless starts let go, none turning over 90° there. The slowest
release of either kind took 30 s.

Not play-checked, and not tried with the real helicopters or loads.
