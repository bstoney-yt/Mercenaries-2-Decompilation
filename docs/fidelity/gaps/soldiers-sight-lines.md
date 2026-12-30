# Soldiers of a VZ base ignored her on foot

Evidence levels are those of [the README](../README.md).

## What happened

In a playtest the soldiers of the Venezuelans' oil base (near x 3063, z 1761)
paid no heed to the player, in plain sight on foot and in no disguise, until
she attacked. The base is the staging layer of OilJob002, which has seven
guards of one template.

## When the original attacks on sight

- **Faction mood (recovered data and code).** An attack needs an attitude
  below -33 (0x822E0988 rates a threat only then, 0x822E0D68 offers it for the
  attack slot). The templates' `Relationship` has the Venezuelans at -100 to
  her PMC, and the faction manager's script never moves it. So they always
  attack her when undisguised.
- **Zone.** Not needed for that: the attitude is below -33 anywhere. Trespass
  (0x822D5AB8) is a further mark of its own.
- **Sight (recovered code, 0x822E89B0).** Within `Vision` times her
  `Visibility` (half as far again for the one he goes for), and within his
  view, or **within 2 m whatever way he faces**. The view is taken from his
  head's node where he has one (0x822E8820).
- **What hides her (recovered code, 0x822E8DF8).** A ray goes all the way to
  her with the layer mask 0xA008651A. By the layers of 0x8216C308 and
  0x821697D0 that has walls, fixed props, leaves, vehicles' hulls and the
  ground. It has **no layer 6, a chain-link fence's, and no 18, a loose
  prop's**, nor those of low barriers (2, 5, 12, 15).
- **Hearing (recovered code, 0x822E89B0).** Within `Hearing` times her
  `Audibility`, by how she moves; no ray.
- **These guards (recovered data).** None has `NoAlarm`, `Pacifist` or any
  other behaviour flag, on himself or his template. `Vision` and `Hearing` are
  1 and the view is 180 degrees. Each has an `Anchor` of 0 to 5 m.

So the original's guards attack her on sight there. Nothing in the data has
them wait to be provoked.

## What differed, and does no longer

- **A soldier's sight stopped at every solid shape**, chain-link fences and
  loose props too. The oil base has such fence along its sides, in the
  island's permanent layer. Now it goes through those
  (`Physics::mind_sight_hit`, `Npc::sees_past`).
- **Nobody saw her within 2 m from behind.** Now they do.

Measured from the 360 data, outside the game: for each guard, the open spots
of a 4 m grid within 60 m of him, in his view and with a clear line by the
original's mask, against those by ours before the change. Placed objects only:
no ground, no moving vehicles.

| Guard | Original | Ours before |
|---|---|---|
| 0x10e299 | 154 | 64 |
| 0x137f01 | 146 | 143 |
| 0x137f02 | 158 | 157 |
| 0x10e29e, 0x122b59, 0x122b5b, 0x137efd | 113, 96, 116, 123 | the same |

The guard by the fence was blind to over half of what he should see.

## What this does not explain

At the spot reported, (3063, 1761), the fence plays no part. By the same
measurement the nearest guard, 0x122b5b, stands 9 m away **with his back to
it**, and placed objects are between it and the other six. Standing still there, the
player would go unnoticed by all seven in the original too, until a guard
turns, hears her or is told. So part of the report may be what the original
does. Where she stood and walked before she was provoked was not recorded.

The log now says, for each calm person of an army hostile to her within 30 m
of her on foot, why he has not noticed her: `unnoticed: ...`, after 3 s and
then every 15 s at most. The times and the 30 m are invented, for checking
only.

## Still different

- **Layer 2** (solid, in an AI's way, but not in its sight) still stops a
  soldier's sight. The port keeps a model split by the path search's mask,
  which has that layer. Four such shapes stand near this base.
- **A soldier's sight of a vehicle** (`cast_ray_vehicle`) still stops at a
  fence and goes through leaves. The original asks for the same ray whatever
  the subject. Left alone here.
- **His view turns with his body**, not his head.
- **Rounds and the fence:** he may now fire at her through a fence. Whether a
  fence stops the original's rounds was not looked into.
- How a calm guard of the original looks about at his post was not traced.

## To check in play

`--fence-sight-check` puts her by the fence and tries it. By hand: in free
play, walk undisguised into the base from the fence side (x 3085, z 1590) and
stand in the open. The guard near (3030, 1618) should turn on her. Then stand
at (3063, 1761), and look for `unnoticed:` in the log.
