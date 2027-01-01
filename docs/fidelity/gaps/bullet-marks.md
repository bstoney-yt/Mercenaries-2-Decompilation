# Marks of rounds on walls and other fixed objects

Ported, not yet played. Reported in play (item 27): bullets leave no marks.
Ours made none on purpose, by a note in `decals.rs` that said the original
makes none. That was wrong.

**Measured** in the running 360 game (OilCon020, 2026-12-31): 8 rifle shots
added 8 entries to the list of small marks, twice. Six places were read, all
within 1 cm of a wall the data calls concrete. All 8 were there some 14 s
later. Other surfaces, other weapons, look and size were not measured.

## Original and port

| What | Original | Source | Port |
|---|---|---|---|
| Who asks for a mark | Each round that hits anything but water (`Projectile_HitTest` 0x82296940, at 0x82296F7C) | Recovered code | Each round or rocket that hits a fixed object or prop; a blow does not |
| A round that has met the water | Asks for none (flag 0x20000000 of its +0x9C) | Recovered code (0x82296940) | None where it struck under the water's surface. A round ends in the sea, but one step could reach past the surface |
| Object with `DisableDecals` | None | Recovered code (0x821E59A8, store 0x83655974) | Same |
| Object whose `DisableDamageEffect` names the round's `DamageKey` with `DisableDecal`, not `Strict` | None of that round's | Recovered code (store 0x83655A88); data: about 800 templates for `Rocket`, 12 for `RocketLarge`, 1 for `Bullet` | Same |
| Small marks a frame | 2, counted before the surface is looked up, so a hit that leaves none counts | Recovered code (counter 0x82C2A5C0) | Same, for hits on fixed objects |
| Which table | Kind 5 where the damage table's cell for the struck part is over 0, kind 6 otherwise | Recovered code (0x82398A20, 0x82398D48, 0x823987D0) | Same |
| Which mark | By surface and `DamageKey`; an empty cell leaves none | Recovered code and the tables' data | Same |
| Size | A bullet's is 0.32 m across (half-box 0.16, 0x820F9504), from triangles within 0.2 m (0x820B8054); a rocket's 6 m and 3 m | Recovered code | Same |
| How it lies | Flat in the plane of each triangle met, one mark for each surface met | Recovered code (0x821E9300, 0x821E4A88) | Same |
| On the terrain | Nothing to see: the one triangle has its corners in one place | Recovered code (0x821E8608) | None |
| How many, how long | 50 a list, 15,000 m², 256,000 bytes, oldest first; no lifetime, no fade | Recovered code (0x821E7960) | Same (was there) |
| When it goes early | As its model's buffers are freed | Recovered code (0x821C3FB0) | As its object's body goes |

By the tables a bullet marks the generic surface, asphalt, brick, brick
plaster, ceramic, concrete, wood, metal, rock and rubber; vegetation, dirt,
sand and grass only where it does harm. It leaves cloth unmarked. A bullet
does a `Building` no harm, so its walls take kind 6, where brick, plaster,
concrete, ceramic, asphalt and rock share one texture.

## Inferred or invented in the port

- Marks are cut from the collision, not the drawn model, which is not kept
  to cut from. Where the two lie apart, so does the mark. (Inferred)
- A model's shapes all carry its most common surface, so a brick part of a
  mostly concrete building takes the concrete mark. (Known difference)
- The struck face is turned to face the round, as collision shapes don't
  keep to one winding. (Inferred)
- As a part of an object breaks off, marks on what is left stay. (Inferred)
- A mark lies 1 cm off its surface. (Invented)
- If the tables don't load, rounds leave no mark. (Invented; not the
  original's case)
- The 360 mirrors the texture on every other triangle of a strip. Not copied.

## Not done

- **Vehicles.** A round's hit on one carries no key and no surface to its
  body's triangles, and a mark would have to move with it. Such a hit does
  not count towards the two a frame either, as it does on the 360.
- **Supply crates** flown in: their collision is a plain box with no
  triangles or surface to cut a mark from.
- **Props knocked loose.** Their marks go as they come loose.
- **A blast's own decal** (`Explosion_GroundMarks` 0x82292AE8). It is cut
  into the object a ray strikes, from kind 6, but how the ray is set up
  (0x82292E30) was not traced.
- **The cells' other words**: the flying pieces and the decal's own effect.
- The start-up ini's `DisableDecals` switch (0x8313409A, 0x822193D8).

To see it: fire a rifle at a concrete wall and at a brick wall. Each round
leaves a mark about 0.3 m across where it struck. `--bullet-mark-check` does
the same by itself.
