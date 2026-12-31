# Provoked soldiers and the vehicle disguise

Seen in play on 2026-12-29: soldiers in a VZ base kept shooting at and
ramming the player, who was disguised as VZ. Changed 2026-12-30; **not yet
played**, and not compared with the original in play.

Class: Functional bug. Code: `crates/m2-alpha/src/npc.rs` (`passes_for`,
`refresh_sides`), `pursuers.rs`, `gunships.rs`, `combat.rs` (`crews_fire`).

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
| What a mind goes by | A disguised player: the relation to the player's **vehicle** (percept +0xA4, 0x822D57A8), full for a vehicle of its own faction (0x822F02C0). 0x822CED18, which answers what a mind feels, gives that and not its own feeling (+0xE4). Some code reads +0xE4 itself, see "Not ported" | Recovered code | nobody of the disguise's faction fights the player |
| One who has the player as target | Drops them when that relation does not let it attack (0x822E0D68), **but for a trespasser**, see below | Recovered code | drops them always |
| One who saw nothing | The same rule for every mind | Recovered code | the same |
| Infractions while disguised | Do not change the feeling (0x822D52E0); nor does a mate's call about a disguised player (0x822DE528) | Recovered code | not ported, see below |
| The pursuit, the one faction-wide mechanism | Gives no attack goal and no -100 feeling while the player is disguised (0x82236F80, 0x82236868, 0x82236B30), and gives its orders again when that ends (0x822371F8) | Recovered code | its soldiers, cars and gunships stand down, and go on after |
| A crew's gunner | A mind like any other: the same drop. Holding the last aim point for 5 s (0x822C95D8) is for a target out of sight | Recovered code: a gunner fires from their own mind (0x822C95D8, 0x822EE6D8) | lets go at once |
| A pursuing car | `CarPursue` ends at once (0x822ADE08); `CarAttack` (0x822ACB28) and `TankAttack` (0x822B6508) end without a target | Recovered code | they stop, see "Invented" |
| More cars | Still sent while disguised, only from elsewhere (0x822387C0) | Recovered code | still sent; from the same places as before |

### The trespasser's exception (not ported)

Recovered code, but for what is marked.

- A percept of a player has a trespass bit (+0xE8, 0x400000). While it is set
  and the player stands in a zone of the soldier's faction (0x822FB160),
  0x822E0D68 skips the whole "may I still attack" test, disguise included, and
  the target stays.
- 0x822D5AB8 sets the bit, each time the percepts are gone over, when the
  player is in such a zone and the faction compared is not the soldier's. For
  a disguised player that is the one kept at +0xA8 as the percept was made:
  the root faction of the **thing perceived** (0x822D5948).
  - The **vehicle's** percept: the vehicle's faction. For a VZ soldier and a
    VZ vehicle they are the same, so no bit, and the target is dropped.
  - The **person's** percept: the player's own faction, not the soldier's.
    So the bit is set in the base, disguise or not.
- A person's percept can outlast getting in: its age goes back to 0 for as
  long as the vehicle they sit in is known (0x822D5468).
- Such a soldier does go on attacking: 0x822D8890 posts the attack goal for
  whatever is in the target slot, without asking about the disguise.
- But only for a time. A disguised player is not offered to the slot again,
  as 0x822CED18 gives the vehicle's relation, trespassing or not. The slot's
  weight falls by 0.995 an update (0x822BE240) and is the goal's priority,
  doubled. **Our sum:** from the most it can be (9) to the idle goal's 0.1 is
  about 900 updates, 15 s at 60 a second. Less once any other goal outranks
  it, more if updates are skipped. It ends sooner if the player leaves the
  zone, and at once if the record goes.

So the exception holds no faction, and nobody new: only a soldier who already
had the player, **as a person**, for a target when the disguise came on, in a
zone of their own faction, for some seconds. Which of the two percepts a
soldier has as target is **not settled**: a vehicle takes its driver's feeling
(0x822DF988), so both compete, and a rider the seat hides scores nothing new.
That depends on the seat and on who saw the player get in. The port keeps one
record for both and cannot tell them apart, so the exception is left out
rather than given to everybody in the zone.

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
- One put out of a vehicle's seat **during** the disguise, of a faction that
  would fight the player without it, stands there and fights once it is gone.
- One who went to sleep **during** the disguise and wakes after it fights as
  their faction does. The rest is as before: any other sleeper wakes fighting
  if they did on going to sleep, or are a mission's target by then. A grudge of
  their own is not kept, so the next time the port goes over who fights whom
  (`refresh_sides`) it is worked out again from who they are: their faction,
  and whether they are a target.

## Invented

- That a pursuit's car, or one a soldier took, **stops** with its wheel
  straight. What the original's driver does after its task ends is not
  traced. The port already stopped cars so when a pursuit is over; the
  straight wheel is new, for those too.

## Not ported

- **The trespasser's exception**, as told above. In a base of the disguise's
  faction the port's soldiers stop at once where some of the original's may
  go on for a while.
- **Disguised as another faction.** The original judges every faction by its
  relation to the vehicle: enemies of that faction may attack, and one the
  player provoked may not. The port stands down only the disguise's own
  faction; the rest go by the player.
- **The own feeling read past the disguise.** Several places read +0xE4
  themselves, held at -38 or lower in a trespass, and do **not** ask about the
  disguise there: 0x822E0D68 on its way to the goal 0x23 (by our notes, going
  to look into something), 0x822DAFD0, 0x822DE380, 0x822DE528, 0x822DEFC0 and
  0x822DB8C0 (which asks after). So a disguised player may still be looked
  into. Recovered code; not seen in play. What follows in the others is not
  traced to the end, and there may be more such places. The port's soldiers let
  a disguised player be.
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
neither may shoot or chase. (In the original a few who had already picked the
player as target in a base may, for some seconds.) Within 30 m they drain the
disguise in up to 40 s; once it is gone they attack again. Do it once with a
manned VZ gun vehicle firing: it must stop as the disguise comes on.
