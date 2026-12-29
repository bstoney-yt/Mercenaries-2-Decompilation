# Soldiers ordered out of a delivery helicopter in mid-air

Functional bug, found 2026-12-28 in the bot's OilCon052 log. Changed; not yet
played.

## What the log shows

Soldiers called in by an outpost got out before their helicopter was down, the
first of a load high enough to die of the fall. The line after each exit is
the outpost's order to run for its point (`runs to`).

| Run | Out in mid-air | Died of it |
|---|---|---|
| OilCon052, 2026-12-28 | 7.47 m | 1 |
| OilCon052, 2026-12-25 (`bot-logs-20261225b`) | 17.77, 5.33, 9.74, 6.62, 9.48, 8.58 m | 5 |
| AllCon050, 2026-12-28 | 29.51 m | 1 |

## The cause

- **Original (recovered data):** as the outpost script sends for rushers
  (`Outpost.CallForRushers`), it asks who rides in what. Whoever is in a
  vehicle whose `Object.GetPhysicsType` is "helicopter" is left out. Others
  aboard a vehicle that isn't a player's, and not its gunners, it may order
  out with `Vehicle.Exit`.
- **Original (recovered code):** `GetPhysicsType` (0x82331E30) answers by the
  kind of the object's body (4 is "helicopter"), or with no body by its
  component tables, the helicopter's among them.
- **Ours, before:** the port told the scripts the kind of the scene's vehicles
  only. A delivery's helicopter is not among them (it flies in `flights.rs`),
  so the answer was false and the script ordered its riders out.
- **Ours, now:** `physics_kinds` (`crates/m2-alpha/src/mission.rs`) tells every
  delivery helicopter as one, from the start of its flight. The riders get out
  as it lands, by the delivery's own orders, as the others already did; on the
  ground the outpost sends for them as before.

Test: `a_delivery_helicopter_is_a_helicopter_to_the_scripts`.

## Not compared, and open

- No run of the original was watched: at what height its soldiers get out was
  not measured.
- Whole loads that got out 36 m up (AllCon050) and 173 to 208 m up (PmcCon002)
  on 2026-12-28 have no order to run after them, so this does not explain
  them. Looked into since:
  [delivery-with-no-landing-spot.md](delivery-with-no-landing-spot.md). Fall
  damage was left alone.

## Play check

Call UP soldiers in by OilCon052's outpost, on foot. All three should stay
aboard until the helicopter is down, then run for the flag. In the log, no
`gets out of .. : falls` followed by `runs to`.
