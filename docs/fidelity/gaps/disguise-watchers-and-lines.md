# Who wears a vehicle disguise down, and what they say

Playtest items 57 and 65: the disguise meter mostly did not fall while
soldiers could see the player, and no soldier asked who was driving. Changed
2027-01-01; **not yet played**, and not compared with the original in play.

Class: Functional bug. Code: `crates/m2-alpha/src/npc.rs` (`war`,
`look_about`, `watchers`, `remark_watched`), `disguise.rs`,
`game.rs` (`step_disguise`), `crates/m2-engine/src/vehicle_disguise.rs`,
`physics.rs` (`mind_sight_hit_past`).

## The faults

| Before | Original | Evidence |
|---|---|---|
| An armed soldier looked at the player only if he fought the player | Every mind looks over its subjects and keeps records (0x822DB5A8, 0x822DB8C0, 0x822E8DF8). Any that is no civilian's and has a fresh (under 0.5 s), seen record within the radius (30 m by default) counts (0x822DF988) | Recovered code |
| One on alert stopped looking | The same rule; it does not ask what the mind is doing | Recovered code |
| The player was looked at by speed: every 8 s when slow, though a record counts for 0.5 s | The vehicle a player is aboard, and the player, carry a flag (0x822F4178) that puts them in the lane looked over on every think (0x822F1198) | Recovered code |
| The hull of the player's own vehicle stopped the sight line | The request names its subject (+0x24, 0x822E8DF8); a line whose first hit is that subject counts as clear (0x822FAEC8) | Recovered code |
| A civilian was anyone of no army, whatever his labels | The label `Civ`, read as the mind is made (0x822D7D50), and nothing else | Recovered code |
| A soldier without a guid (past his leash, a pursuit's) did not count | No such distinction in 0x822DF988 | Recovered code |

Only a soldier who fights the player takes the player for a target, as
before. A fooled one, or one at peace, watches and does nothing else.

**"There they are" waits for the disguise to go.** A mind remarks once on each
new record (0x822DAEE8: `Spot`, or 0x939E5ED5 nearer than 10 m). It passes over
a disguised player without counting the remark as made (0x822F1898). So a
soldier who watched the player disguised says it once the disguise is gone,
worn off or dropped by the horn, a hit or a shot. Recovered code. Without this
rule the records a fooled soldier now keeps would have silenced him.

**Nobody forgets the player as the disguise drops.** 0x822F87C0, called then, is
described in our research notes as making every mind forget. Its code does less:
it touches only minds whose current target (+0x1454) is the player, and deletes
only their records of events (flags bit 0) put down to the player, not the one
of the player or the vehicle. Every mind's +0x17DD bit 0x40 makes it go over
its feelings again (0x822DDF50); the port does that in `refresh_sides`.
Recovered code. What the lost event records change in play is not traced, and
the port does not drop them.

One thing follows for those who do fight: with the player in sight, a soldier
on alert now goes on making his sighting calls on their timer, as 0x822D8890
has it. Before, he made them only until he was on to the player.

## The two lines

| | Watched while disguised | Watched as it has worn off |
|---|---|---|
| Event | 0x4E1A2D0D (through 0x822D2988) | 0x2E16ACCD (through 0x822D2920) |
| When | Disguises on, the player disguised | Not disguised, and the disguise ended under 5 s ago (player +0x3B0) |
| Target | The player (that it is the person: inferred) | The same |
| Third object | The vehicle whose record it is (+0x40) | None |
| Priority | 1 | 2 |
| Heard within | 50 m | 50 m |

Recovered code (0x822DF988, 0x82253960, priorities 0x821A9BF8), but for what
is marked. Every mind that counts posts at each think. The list of eight
watchers never turns one away (0x82445EC8 always answers yes).

- **When a disguise "ended".** +0x3B0 is 5 when the player is made and on
  getting in (0x82445648). It goes to 0 only when the disguise ends within the
  tick (0x82445C38): drained, or no longer in a disguise vehicle. A horn press,
  a hit or a shot drops the disguise from outside the tick (0x824457F8) and
  leaves +0x3B0 alone, so nobody says the second line then. The port had it
  start at 0 and go to 0 on those too. Recovered code.
- **Which lines.** Recovered data, the 22 chatter tables of the 360 disc: the
  sets for these events test only the target and the third object. The VZ
  soldiers' table has lines for both, some for any vehicle. Civilians and the
  heroes have none. The second event's sets that name a vehicle can never
  match, as it has no third object.

## On foot

Nobody wears anything down while the player is **on foot**: 0x822DF988 takes
only the record of a vehicle with a player as its driver, and there is no
disguise on foot (`Object.IsDisguised` 0x823309B0 reads the vehicle's flag).
The one who watches may be on foot or not.

## Inferred

- The port keeps one record for the player and the player's vehicle. So the
  distance is to the player, not to the vehicle's own point, and the sight
  line goes to the player through the vehicle.
- Where the port does not know a person's labels (one no spawn's object
  answers for), a civilian is one of no army who is no soldier.
- A watcher posts on each update while his record is fresh, also on one where
  the AI's time budget skipped him.

## Not ported

- **The remark of those at peace.** In the original every mind makes the first
  remark, and the VZ table has lines for it that ask for no hostility. The
  port has it only of soldiers who fight the player, as before.
- **The gesture** 0x245A306A a soldier makes with the first line (0x822D29F8).
- **A wait on the event itself.** 0x82253B70 may hold an event back by a table
  of its own (0x8357F594, 0x8357F798), whose values are not read. In the port
  only the talker's 15 s and each line's own wait space the lines out.
- **Drivers.** One at the wheel of a vehicle does not count in the original
  (+0xFF4 and +0xFF0). The port's crews have no senses at all, so those in
  other seats, who would count, do not either.
- **Disguises switched off by a script** while one is worn: the original goes
  on counting +0x3B0 and could still say the second line. The port resets.

## To play

Take a VZ vehicle out of sight, wait 10 s for the disguise, and drive slowly
past VZ soldiers within 30 m, or stop by them. The meter falls while they look
(40 s from full to none), one asks who it is, and nobody shoots. Once it has
run out, one says so and they attack. Behind them, or past 30 m, it does not
fall. Civilians never make it fall.

Offscreen: `--watched-disguise-check`, in a real VZ vehicle with the game's own
lines, through the game's own step.
