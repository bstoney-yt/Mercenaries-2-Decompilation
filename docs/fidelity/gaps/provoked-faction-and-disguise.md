# Provoked soldiers and the vehicle disguise

Seen in play on 2026-12-29: soldiers in a VZ base kept shooting at and
ramming the player, who was disguised as VZ. Changed 2026-12-30; **not yet
played**, and not compared with the original in play.

Class: Functional bug. Code: `crates/m2-alpha/src/npc.rs` (`passes_for`,
`refresh_sides`), `pursuers.rs`, `gunships.rs`.

## What main did before

A faction the player had provoked ignored the disguise for 120 s
(`fights_for`), the whole of it: those who saw nothing too. So did, with no
time limit, a soldier hurt by the player, one with a low attitude and a
mission's target, and every pursuit car, car a soldier took and pursuit
gunship.

## The original

Searched for a rule that keeps a whole faction hostile through a disguise:
every caller of the test "is this percept a disguised player" (0x822F1898),
every reader of the pursuit's "player disguised" flag (0x8313414F) and of
the switch for disguises (0x8313452B), and the callers of 0x822CED18 and
0x822D52E0. **None was found; what is there does the opposite.** Calls made
through tables can be missing from those lists.

| Behaviour | Original | Evidence | Port now |
|---|---|---|---|
| What a mind goes by | A disguised player: the relation to the player's **vehicle** (percept +0xA4, 0x822D57A8), full for a vehicle of its own faction (0x822F02C0). Its own feeling (+0xE4) is not read (0x822CED18) | Recovered code | nobody of the disguise's faction fights the player |
| One who has the player as target | Drops them when that relation does not let it attack (0x822E0D68) | Recovered code | the same |
| One who saw nothing | The same rule for every mind | Recovered code | the same |
| Infractions while disguised | Do not change the feeling (0x822D52E0); nor does a mate's call about a disguised player (0x822DE528) | Recovered code | not ported, see below |
| The pursuit, the one faction-wide mechanism | Gives no attack goal and no -100 feeling while the player is disguised (0x82236F80, 0x82236868, 0x82236B30), and gives its orders again when that ends (0x822371F8) | Recovered code | its soldiers, cars and gunships stand down, and go on after |
| A pursuing car | `CarPursue` ends at once (0x822ADE08); `CarAttack` (0x822ACB28) and `TankAttack` (0x822B6508) end without a target | Recovered code | they stop, see "Invented" |
| More cars | Still sent while disguised, only from elsewhere (0x822387C0) | Recovered code | still sent; from the same places as before |

### How long an angry one takes to forget

- **The record** of the player goes 30 s after it was last sensed
  (0x822D51E8 sets it, 0x822DE240 frees it). Recovered code. The port has
  the same time (`ai_sense::RECORD_LIFETIME`).
- **The feeling**, while the record lasts, moves 0.3 a second toward the
  mind's relation (constant 0x820BAF0C). From -100 to where it no longer
  attacks (-33) that is about 223 s. Recovered code; the sum is ours.
- **A disguise gained or lost** makes every mind look again (0x82445C38).
  The feeling is then only ever lowered by the relation (0x822D5948), so on
  losing it a faction hostile to the PMC is hostile again at once.

## Inferred

- A mission's target of the disguise's faction stands down like the rest.
  The rule is for every mind; whether an attack goal given by a script still
  acts on a disguised player is not traced.
- `BoatAttack` ends as the car's and the tank's do.
- A pursuit's gunship without a target runs `HeliIdle`, as when it has lost
  the player, and goes to where it last had them as target.
- One who went to sleep during the disguise and wakes after it fights as
  their faction does.

## Invented

- That a pursuit's car, or one a soldier took, **stops** with its wheel
  straight. What the original's driver does after its task ends is not
  traced. The port already stopped cars so when a pursuit is over; the
  straight wheel is new, for those too.

## Not ported

- **Disguised as another faction.** The original judges every faction by its
  relation to the vehicle: enemies of that faction may attack, and one the
  player provoked may not. The port stands down only the disguise's own
  faction; the rest go by the player.
- **The feeling held** while disguised, and its drift toward the relation to
  the vehicle. The port goes on calming toward the PMC's relation and still
  takes the scripts' infractions; it shows once the disguise is gone.
- **After the disguise** the port's faction-wide pursuit runs on for what is
  left of its 120 s (`PURSUIT_SECONDS`, inferred from the scripts' level
  times). Not changed here.
- **Scripted helicopters** flown at the player by an order are not fooled.

## To play

Shoot near a VZ soldier, break line of sight, take a VZ vehicle and wait for
the disguise. Drive past soldiers who did not see it and past those who did:
neither may shoot or chase. Within 30 m they drain the disguise in up to 40 s;
once it is gone they attack again.
