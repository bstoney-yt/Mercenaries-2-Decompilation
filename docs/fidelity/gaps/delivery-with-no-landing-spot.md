# A delivery helicopter that finds no landing spot

Functional bug, found in the bot's logs of 2026-12-28 (AllCon050, played on
bf71552c; the code was the same on c02867c6). Changed; not yet played. It is
the whole-load drop that
[delivered-soldiers-out-in-mid-air.md](delivered-soldiers-out-in-mid-air.md)
left open.

## What the logs show

| Run | Landing | Soldiers |
|---|---|---|
| AllCon050 | failed about 120 m short of its point | all six out 36 m up |
| PmcCon002, a pursuit's helicopter | failed on its first look | all three out about 174 m up |

A second pursuit helicopter in PmcCon002 failed the same way. Its three
soldiers' exits, 208 m up, are logged just before the failure, not after it,
so whether this explains them is open.

## What the original does

- **The search (recovered code).** The landing task (`TaskHeliLand_Think`
  0x822AF3D8) asks for a level, clear spot within 20 m of its point. The
  search (0x822CDB60) fails once it has looked at every cell. The task then
  ends as failed (4) at once: it does not ask again or try another point.
- **Its request (recovered code).** The task sets the request's "no height
  restriction" byte (+0x2D, at 0x822AF5D8). The search's first check, that the
  ground lies within 2 m of the point's height, then does not apply.
- **The callback (recovered code).** A failed goal calls the script back with
  0, a done one with 1 (0x822D05C8, 0x822CF1A0).
- **The scripts (recovered data).** On 0:

| Script | What it does | Costs given back |
|---|---|---|
| Soldier delivery (`MrxSoldierDelivery.AllOut`) | denial message `abortnodrop`, then `MrxSupport.GoHome`; nobody is told to get out | no |
| Pursuit helicopter (`pursuitcopter`, `AllOut`) | `MrxSupport.GoHome` | not a call |
| Helicopter delivery (`MrxSupportCopterDelivery`) | the same message, then `GoHome` | yes (`RefundCosts`: fuel, stockpile, freebie) |

So the original keeps the soldiers aboard and flies off, and a soldier
delivery's call is not given back.

## Ours

- **Before:** the game told the scripts every landing was done, so they had
  the soldiers get out wherever the helicopter was. The helicopter's own
  search also applied the 2 m check.
- **Now:** a landing with no spot is reported as a failed goal
  (`Release::tell`, `crates/m2-alpha/src/flights.rs`), and the scripts do the
  rest. The helicopter's search has no height restriction
  (`LandingSearch::new`, `crates/m2-engine/src/heli_land.rs`).

Tests: `a_landing_with_no_spot_fails_and_its_soldiers_stay_aboard`,
`it_keeps_clear_of_what_stands_there_and_lands_under_a_point_in_the_air`.

## Not compared, and open

- No run of the original was watched failing to land. The scripts were read,
  not run: the port cannot load the Xbox 360 archive.
- Why AllCon050's search failed 27 m from where a later one landed was not
  looked into.
- A landing not over after 180 s is still told as done. That limit is
  invented; the original's task has none. Seven landings ended so that night,
  several of them on or near the ground, one far under the world.
- What becomes of the soldiers aboard when the helicopter is removed on its
  way home was not traced. Ours takes away the helicopter and its pilot; the
  soldiers may stay on in the scripts' world, out of sight.

## Play check

Call soldiers in with the smoke in a tight yard or on a steep slope. If the
smoke itself is refused, no helicopter comes: try a spot a little more open.
When the helicopter finds no spot, it should fly off with everyone aboard and
the red "denied" message should show. The log should read `lands (Failed)`,
then `sent home`, with no `gets out of` between them. A call on open ground
should land and let all of them out as before.
