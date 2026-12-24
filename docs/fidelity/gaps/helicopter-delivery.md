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
- **For the play check:** the delivery's periodic `delivery:` log line now
  prints the heading. In the earlier measurement, without the winch
  steering, only starts 20 to 70 m from the point spun; from 150 and 300 m
  none did, with or without the hold.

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
- **The port's earlier rule**, the load within 2 m, came from its first
  port (2026-11-04), which took the mind's +0xB0 for the load's place;
  +0xB0 is the winch's +0x1DC (0x82198638). That suggests the winch for the
  release's 2 m but does not prove it.
- **Invented** (`UNSTEADY_HOLD`): once it has held an unsteady load, in
  all, 4 s with the winch within 2 m of the point and the underside within
  the drop height, it lets go anyway; the count is kept while it drifts out
  of that and back. The 360 has no such bound (its task never ends of
  itself).
- **Why the bound is there:** tried headless with the UH1 and a Listening
  Post (2.3 m tall, 5 m of cable) at OilCon002's post B before the
  steadiness rule was ported (PR 1679's work, not re-run here). By that
  rule alone the post touches the ground first, drags behind the winch and
  was never let go in 7 to 10 runs of 12 (letting go whatever the swing:
  12 of 12, 1.0 to 1.3 m off), and OilCon002 is on a countdown. A stand-in
  Huey with a 5 t load of that height stalls the same way and is let go by
  the bound (`physics/delivery_tests.rs`). Why the 360's does not stick
  (its load's contact with the ground or its chain's solver) is not known.
  The real UH1 and post have not been tried since the bound.
- **Difference:** a load may rest further than 2 m from the point (one
  VzaCon001 trial: load 2.2 m, winch 0.3 m), and the nightly's
  `delivery-missed` check, which judges the load, flags it.

The 180 s late release (`flights.rs` `INBOUND_LONGEST`, Invented) stays. The
4 s bound counts only while the winch is within 2 m of the point and the
load is at drop height, so a delivery that never gets there still waits
180 s. None did in the headless runs below.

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

Before the two changes were put together, the same careful starts were
measured on PR 1705's branch, with the load steering and always steady:

| | before | heading hold alone |
|---|---|---|
| never let go in 180 s | 41 | 51 |
| turned over 90° within 7 m of the point | 73 | 53 |
| worst turn there, degrees | 9453 | 899 |

With the hold alone, 16 starts that had let go no longer did, and 6 others
now did: the spin had flung some loads into reach. Steering by the winch
cures that.

Not play-checked, and not tried with the real helicopters or loads.
