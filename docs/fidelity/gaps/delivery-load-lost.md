# Deliveries the bot night flagged, and a load lost off its cable

Added 2026-12-29. The night of 2026-12-29 (main c02867c6) flagged
`delivery-missed` in VzaCon001 (2 drops) and GurCon002 (1). Logs read, not
kept here. See also [helicopter-delivery.md](helicopter-delivery.md).

| Drop | Load, winch off the point | What happened |
|---|---|---|
| VzaCon001, the jeep, 249 s | 2.2 m, 0.2 m | within the 360's rule: the check was wrong |
| GurCon002, the gun jeep, 291 s | 2.7 m, 1.0 m | within the 360's rule: the check was wrong |
| VzaCon001, the AMX30, 348 s | 518 m, 0.1 m | the tank had come off its cable 15 s earlier |

Both jeeps went too soon for the port's 4 s bound on unsteady loads: the
underside had been within the drop height for under 2 s. So they were let go
as steady.

## The careful release (Functional bug of the night check)

- **Original (recovered code, 0x822AFA18):** one distance across serves the
  way in and the release's 2 m (0x820C77A4): from the drop point to the
  mind's +0xB0. 0x822BCDC8 fills that from the winch's +0x1DC, which is its
  bone's place in the world (0x82198638), not the hook or the load. The
  load must be steady (flag 0x04, 0x822BCDC8): under 2 m across from that
  same place (4, squared, 0x820B7B6C) and under 4 m/s against the
  helicopter (16, 0x820BB2F0). So a load may be let go up to 4 m off.
- **The check, before:** the load within 2 m.
- **Now:** the winch within 2 m and the load steady, which the port's
  `lets go` line now says; the load within 4 m for logs without that.
- **What a player sees:** a jeep set down 2 to 3 m beside its marker, as the
  original's rule allows. No game behavior changed for this.

## A load that comes off its cable (Functional bug)

- **Original:**
  - `HeliDeliver` looks first whether its winch holds anything (flag 0x40,
    from the winch's cargo +0x170) and with nothing flies on ahead
    (0x822AF900), wherever its point is. Recovered code.
  - Every release (0x82195FF8), the stretched cable's (0x82198308) too,
    posts the winch's detach message. Recovered code.
  - A pickup (`TaskHeliPickup_Think` 0x822AFF88) that has held its load
    and holds nothing any more ends with 3, which the port reports as done.
    Recovered code; that 3 is done to the scripts is inferred
    ([support-strikes.md](../support-strikes.md)).
  - On that event `MrxCopterDrop` and `MrxSupportDelivery` send the
    helicopter home. Recovered data (scripts).
  - The delivery itself is neither done nor failed: with nothing on its cable
    the task answers 2, still running (0x822AF900), never 3 or 4. `Ai.Deliver`
    posts its goal without a callback (0x82311C50), so the scripts hear only
    the detach message. Recovered code. `MrxSupport.GoHome` then gives a goal
    with `Force`, which clears the old one unheard. Recovered data (scripts).
- **Ours, before:** the pilot went on counting the lost load as slung. He
  came down over the empty point, held the "unsteady" load for the port's
  4 s and "let go" of it, and only then were the scripts told, as if it had
  been set down at the point.
- **Now:** `Flights::slip` ends the delivery when the winch has let go, and
  `Flights::tell_slipped` tells the scripts. The helicopter flies on ahead
  until they send it home. A pickup's load lost as it rises ends the pickup
  as done, once. This line in the log starts `pickup:` and is not
  `delivery-missed`.
- **What `Release::done` says:** false for a lost delivery, so no end of its
  goal is told and it does not count as arrived; true for the lost pickup.
  It is not told as failed either, unlike a landing with no spot
  ([delivery-with-no-landing-spot.md](delivery-with-no-landing-spot.md)),
  whose task does end with 4.
- **Verification:**
  `a_pilot_whose_load_came_off_its_cable_flies_on_and_the_scripts_hear`
  and `a_pickup_whose_crate_comes_off_as_it_rises_is_over` (`m2-alpha`
  `flights.rs`).
- **What a player sees:** the helicopter leaves at once instead of hovering
  about 8 s with nothing on its cable. The tank is lost all the same.

## Open: what threw the tank

Not settled, nothing changed. The Mi26 started at the scripts' marker. The
AMX30 was hooked under a second later, 3.4 m under the helicopter on 5 m of
cable. Within about a second it hit a palm at 41 m/s, more than its fall
gives, then a rock while going 75 m/s with the helicopter at 58 m/s. The
cable counted as stretched and let go. The tank then went at 239 m/s, passed
the drop point (the objective ended then) and sank. A player would see that:
no tank to take.

The numbers mean energy put in by the port's physics, but the log does not
say by what. Two candidates, both guesses: the turret, a body of its own
which the cable's joints do not keep from touching the helicopter; or the
rope, the port's stand-in for the 360's chain, going taut as the
helicopter, falling as it starts, is caught.

To settle it: a line each step for the first 2 s after a load is hooked, with
the velocity of the helicopter, hull and turret, the rope's length against
its limit, and each contact between the load's bodies and the helicopter's
with its impulse.
