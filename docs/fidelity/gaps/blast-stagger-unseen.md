# A blast slid the player with no stumble to see

Functional bug, reported from play on 2026-12-29 (item 75, as Chris): a
grenade or a vehicle going off close by moved the player along in whatever
pose they had, with no stumble.

**Cause (ours, shown by a unit test).** `StaggerLong` was picked and its
clip started, but the step that started it went on into the gaits, which put
the standing or walking clip back over it. From the next step the clip's root
moved the player while the body played the gait. With that flow put back,
`a_blasts_stagger_plays_to_its_end_whatever_she_was_at` finds the standing
clip on the body in the stagger's first step.

## What the original does

| What | Evidence |
|---|---|
| A blast gives a living player `StaggerLong`, for the damage keys `Explosion` and `ExplosionLarge` only, and never a knockdown | Recovered code: picker 0x824220B0; the knockdown 0x82422480 stops at someone in the player table 0x83657FA8. See [damage.md](../damage.md#a-blast-on-a-person-stagger-never-a-knockdown) |
| None crouched (aimed in), invincible, or within 0.25 s of the last | Recovered code, 0x824220B0 |
| `StaggerLong` plays on the whole body with no locomotion under it, and its root moves the person | Recovered data: the stance and action table's four `Upright` `StaggerLong` rows are `FullBody`, no locomotion mask, `gravity` |
| One clip for each direction and class held (nothing and pistol share theirs, rifle, rocket). No row names a gender or a character, so Mattias, Jennifer and Chris play the same ones | Recovered data: the on-foot table's 16 rows |
| The clips last 0.93 s (front), 1.07 s (back), 1.03 s (left) and 1.17 s (right) at rate 1 | Recovered data: the clips' own lengths |
| It starts from standing or moving (`Idle`), `FireWeapon`, the reloads and `RunStop`. The message does nothing in a grab, a throw, a bash, a weapon change, a weapon pickup, the detonator, a landing, a fall's impact, or in `StaggerLong` itself | Recovered data: the human state table |
| No moving and no weapons while it lasts | Recovered data: all its flags are `FALSE`. Recovered code: +0x21 (0x82178630) for the move; +0x1E for the weapon buttons (`Player_OnFootUse` 0x824333E0) and for stopping the weapon in use (0x82280FF8) |
| A raised gun is lowered as it starts | Recovered data: its second word is `FALSE`. Recovered code: +0x1D, read by 0x824333E0 |
| A car's blast 3.2 m off: `StaggerLong` from 0.24 s to 1.16 s, 1.72 m slid, no change of height, no ragdoll. At 6.4 m: 1.70 m in 1.08 s | Measured in Xenia (runs reported with the task, as Mattias or Jennifer) |

## What was changed

- The starting step ends with the stagger's clip on the body; the reload,
  the slide to a stop or the shuffle round it cut short is over.
- A blast staggers only from the actions the state table leads from. Before,
  one in the middle of a throw or a bash moved the player too.
- No weapon, grenade, bash or reload while it lasts, and a raised gun is down
  afterwards. This is for the stagger alone.
- No stagger while a clip takes up or puts down a carried person: no
  `Carrying` action has a transition to one (recovered data).
- A blast right after a stagger starts the clip again; the 0.25 s are counted
  from the stagger's start, not from its end.

## Not settled

- **Holding a grenade ready.** The state table leads `StaggerLong` from
  `HoldGrenade` to `ThrowGrenadeIdle`: the grenade is thrown. Ours does
  nothing there.
- **Playing rate.** The rows give 1.0 to 1.5, picked by the person's handle
  (`animation_table::clip_rate`), which is not known. Ours plays at 1. The two
  measured times are near the front and back clips' lengths at 1, which fits
  but does not show it.
- **Over an edge.** The state table leads `Falling` from `StaggerLong` to
  `InAir` `Fall`. Ours falls with the clip playing on to its end.
- **Bashes.** The state table bars the other two staggers from most of the
  same actions. That is not applied to a bash that lands on the player.
- **Weapons while taking up or putting down a carried person.** Ours allows
  them, as before; not changed here. The third word of `Carrying` `Pickup` is
  `FALSE` too, so the original likely does not. `Drop` was not read.
- Not measured in the original: a hand grenade, Chris, and a stagger while
  walking, firing or reloading. Those rest on the tables.
- 0x82179958 gives a 3 s knockdown from a body's own physics step. Whether it
  can reach a player is not known; nothing here builds on it.

## Checks

`--stumble-check` sets off a grenade's and a wrecked car's blast 3.2 m from
the player, standing and walking, and reads what the body plays each step. It
has not been run with the game's data here.
