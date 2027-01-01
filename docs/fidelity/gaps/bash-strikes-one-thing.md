# What a bash strikes: one thing here, everything in its box in the original

Behavioral discrepancy · P3 · follow-up to #1938. **No game code was changed.**
Nothing here was heard or seen in either game. Evidence levels are those of
[the fidelity README](../README.md).

## The reported fault is not there

A review of #1938 said that a bash on a wall with a vehicle behind it is heard
as a bash on the vehicle. It is not. `Combat::bash` casts two rays, for the
strike (`cast_ray_keyed`) and for the vehicle (`cast_ray_vehicle`). Both stop at
the nearest solid thing, by the same filter, from the same point and over the
same length. The second gives a vehicle only when that nearest thing is one.

The test `a_bash_is_heard_as_the_nearer_of_a_wall_and_a_vehicle` puts both
within reach, in either order. It passed on the unchanged code. It fails if any
vehicle is taken for the one struck, and if none is.

## The original and ours

| | Original | Ours | Level of the original |
|---|---|---|---|
| What is struck | Every object the box query (0x8222AFE8) returns: 0x8222B1A0 walks the list and strikes each one | People by the box; of the rest, the nearest thing on a ray along the box's middle | Recovered code |
| Sound | 0x8222B2E8 posts `3e57e880` for each object struck, with that object's `SoundKey`, if the weapon in hand has a sound set | One for each person, and one for the nearest other thing if it is a vehicle or a static with a key. Terrain and other things without a key, such as a crate that is still a loose body, are silent | Recovered code |
| Damage | 0x8222B2E8 posts each object struck the `MeleeBash` cell of its own row | People in the box. Of the rest, a static struck, by its key. A strike without a key (on a vehicle, a loose crate) wears down each supply crate with a loose body whose place is within that crate's reach of the point struck (`Flights::strike`) | Recovered code |

Two limits on "every object": the query leaves out the attacker and, in some
cases, others (0x8222AFE8), and 0x8222B2E8 returns early for some people linked
to a parent object.

So in ours a bash does a vehicle no damage, but a loose supply crate lying by
the vehicle takes the blow although it was not the thing struck. That comes from
reading the code; no test covers it. It was left as it is: no source in the
original was found for another rule.

"The nearer one only" is therefore the port's own rule (**invented**), not the
original's. With a wall and a vehicle both in the box, the code says both are
struck, if the query returns both.

## Still open

- Which objects the query returns (0x82153F58) was not traced: whether walls,
  the ground or a vehicle's parts are among them is **unknown**.
- What the `MeleeBash` cell is for the vehicles' rows was not looked up, so
  whether a bash hurts a vehicle in the original is **unknown**.
- Striking everything in the box would change the damage as well as the sound.
  It needs the query traced first.
