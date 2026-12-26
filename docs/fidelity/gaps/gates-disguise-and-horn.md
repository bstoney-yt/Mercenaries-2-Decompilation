# Faction gates: a disguised driver and the horn

Seen in the play test of 2026-12-24 (issue 1749). Gate 0x111894
(`_vzoutpost_wallgate`, near x 2130.7, z 1728.7) stayed shut as the player
drove up disguised as VZ. No game files or 360 program were at hand for this
note: it was made from the mapped notes, the port's code and the log lines
quoted in the issue. Changed 2026-12-25; not yet played.

Class: Functional bug. Priority: P1.

## What is known

| Part | Level | Where |
|---|---|---|
| The proximity test a gate's script waits on has no horn condition | Recovered code | 0x823538A0, [script-event-kinds.md](../script-event-kinds.md) |
| That test pushes a vehicle and each rider that passes the filter | Recovered code | the same, "Normal mode" |
| One press of the horn drops the disguise at once: gauge 0, 2 s hold, then 10 s to fill | Recovered code | 0x8242E7A0 (call at 0x8242F010) -> 0x824457F8, [economy.md](../economy.md) |
| The drop has no exception for a gate | Recovered code | the callers of 0x824457F8 in economy.md, none about gates |
| `friendlygate` opens within 20 m, taking the player for the faction of the vehicle they are disguised in, else for the PMC's, and shuts at 40 m | Recovered data (the script), as noted in `m2-game` `mission.rs` `OBJECT_SCRIPTS`; not read again | `_TestAttitude`, `_EvaluateCandidates` |
| "The faction won't know who you are or open their gate unless you honk your horn" | Recovered data (a text) | quoted in `m2-game` `events.rs` |
| What in the 360 makes that text true | **Unknown** | see below |

## Where the port differed

The port hides a driver from a friendly gate until a honk, for 3 s. That
filter is Inferred from the text, its 3 s Invented; the 360's test has
nothing like it. A honk also drops the disguise, as on the 360, and it takes
12 s to come back. So the script could never judge the player while
disguised: before the honk the gate did not see them, after it they were the
PMC's, whom this gate's faction is Hostile to.

## What changed

- **A driver disguised as the gate's own faction is seen without a honk.**
  Inferred, from the recovered parts above. The script still decides whether
  to open.
- **Disguised as another faction, the driver must still honk**, as before.
  Without the horn filter the 360's test would show the script that driver
  too. But the script would judge them as that faction, and might not judge
  them again when a honk makes them the PMC's, so a gate friendly to the PMC
  could stay shut. The port's choice, Inferred, until the script is read.
- **Unchanged:** the horn drops the disguise (Recovered code). An
  undisguised driver must still honk (Inferred, from the text). On foot no
  horn is asked (Inferred, #1703).
- The gate's log line now also gives the vehicle, its faction, the disguise
  gauge and whether it holds, the layer the gate comes from and the named
  regions it stands in. It comes again when the disguise is gained or lost.

## What is missing

- **Whether the disguise held at that moment.** The issue's log line did not
  say. If the gauge was still filling (10 s unwatched) or had been drained by
  guards within 30 m (40 s from full), the gate rightly sees no VZ driver and
  this change does not open it. The new line tells.
- **What the horn does at a gate in the original.** The mapped notes do not
  show it. To settle it, read `friendlygate`'s source for a horn or
  sound event, and the readers of the horn's world object (0x822E89B0).
  If nothing is found, the horn filter should go altogether.
- **The vehicle itself.** The script also counts its own faction's vehicles.
  The port hides the player's vehicle along with the player, so an
  undisguised driver in a VZ vehicle is not counted either. Whether the
  script leaves out a vehicle the player drives is not noted.
- **A refusal, then a disguise.** If the gate has already judged and refused
  the player (on foot, or after a honk), whether the script judges again
  before they go past 40 m is not noted.

## The Universal Petroleum label

**Not settled.** Two things are recorded, and they are about different
objects:

- The gate is VZ's: the log gives its faction label as VZ, and its template
  is `_vzoutpost_wallgate`. Universal Petroleum's is `_ocoutpost_wallgate`
  (0xF9A64, the HQ gate). The emblem agrees with this.
- The game has a Universal Petroleum depot: `OC` is that faction's label
  (`GATE_FACTIONS`, `m2-game` `mission.rs`), a layer is called
  `vz_state_oc_depot` (`m2-engine` `world.rs`, OilCon050's towers), and
  ChiCon002 has "the UP Depot" as an objective.

Inferred: the label names the place, not who holds the gate. That this gate
stands in that depot, and why VZ holds it, is not in the repository. The new
log line's layer and regions should say.
