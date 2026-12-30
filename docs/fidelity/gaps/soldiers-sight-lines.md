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
  her PMC, and `MrxFactionManager` counts VZ among the fixed factions, whose
  standing the player cannot move ([economy.md](../economy.md), "Attitudes
  and standing"). So their mood to her is always hostile.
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

**Inferred** from these: a guard of the original who sees her there attacks
without being provoked. Whether he sees her depends on where she stands and
which way he faces: at the spot reported he may well not (below). This was
not watched in the running original.

## What the port did against that code, now changed

Both rules now follow the code at 0x822E8DF8 and 0x822E89B0. Nothing was
compared with the running game: no Xenia run, no footage, no comparison scene.

- **A soldier's sight stopped at every solid shape**, chain-link fences and
  loose props too. The oil base has such fence along its sides, in the
  island's permanent layer. Now it goes through those
  (`Physics::mind_sight_hit`, `Npc::sees_past`).
- **Nobody saw her within 2 m from behind.** Now they do.

Our own calculation from the 360's placed objects, not a measurement of the
running original: for each guard, the open spots of a 4 m grid within 60 m of
him, in his view and with a clear line, counted once by the layers of the
0xA008651A mask and once with every shape stopping it, as ours did. Without
the ground and moving vehicles.

| Guard | By the 360's mask | By our old rule |
|---|---|---|
| 0x10e299 | 154 | 64 |
| 0x137f01 | 146 | 143 |
| 0x137f02 | 158 | 157 |
| 0x10e29e, 0x122b59, 0x122b5b, 0x137efd | 113, 96, 116, 123 | the same |

By it, the guard by the fence was blind to over half of what the mask lets
him see.

## What this does not explain

At the spot reported, (3063, 1761), the fence plays no part. By the same
calculation the nearest guard, 0x122b5b, stands 9 m away **with his back to
it**, and placed objects are between it and the other six. Inferred: standing
still there, the player would go unnoticed by all seven in the original too,
until a guard turns, hears her or is told. So part of the report may be what the original
does. Where she stood and walked before she was provoked was not recorded.

The log now says, for each calm person of an army hostile to her within 30 m
of her on foot, why he has not noticed her: `unnoticed: ...`, after 3 s and
then every 15 s at most. One who cannot look at all (down, staggering,
swimming, seated using something) is named as such. The times and the 30 m are
invented, for checking only.

## The machine gun and the jeep

The report also names a manned machine gun and a crewed jeep. Whether their
crews notice her was **not examined in the original or in play**, and nothing
here changes it. The log line covers people on foot only, not crews. What
the port's code does:

- **A crewman drawn at a placed gun** never turns or fires it, so he ignores
  her whatever she does: a known deviation
  ([emplaced-gun-crews.md](emplaced-gun-crews.md), "Open"). This may be part
  of what was reported.
- **An armed vehicle's crew** (`Combat::crews_fire`) of an army hostile to
  her looks all round from the vehicle and fires along a clear line, on foot
  or not. That line still stops at a fence. A jeep with no gun does nothing.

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
