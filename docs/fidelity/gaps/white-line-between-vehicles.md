# A white line between vehicles (issue 1648)

Visual discrepancy · P3 · **not reproduced, and what the player saw is not
established.** Seen in play on 2026-12-17, with no place, time or picture.
One line drawn from one vehicle to another that the original does not draw was
found and removed (a winch cable to a load already let go). It is dark, not
white, so it is **not shown to be the one reported**. The log now names what
joins two vehicles. Evidence levels are those of
[the fidelity README](../README.md).

## The earlier line, issue 1050

Its thin white line was put down to the bar our old tracer stretched from the
gun to what it hit. PR 1569 removed the bar on December 17 (05:01 UTC); PR 1573
closed the issue saying the line fits it; no recording was checked for it. The bar also
joined vehicles that shot at each other. **Whether the build played on
December 17 had PR 1569 in it is not known.** If it had not, the bar is the
likeliest cause and is gone already.

## What can be drawn from one vehicle to another

| Ours | Can it join two vehicles? | The original | Verdict |
|---|---|---|---|
| Winch cable of a delivery (`Effects::cable`, `scene.rs`): one straight rod, 3 cm in radius, colour 0.06 grey, opaque, lit | Yes, always: helicopter to load. **It also stayed on a load the winch had let go of, at any length** | Recovered code: the rope goes through the winch's own links and its bone (`Winch_UpdateRope` 0x82198770, `Winch_BuildRope` 0x82198988), never to the cargo. A cable stretched over 0.2 s lets its cargo go (0x82198308, 0x82195FF8) | **Corrected** |
| Rounds (`Combat::projectiles`, `round_seen`): each template's own model | Only over its own length: 2.1 m, 9.3 m for miniguns and chain cannons | The same models, flown (0x82298208, 0x82297230; [weapons.md](../weapons.md)) | Same source; not compared side by side |
| Rocket trails and other held effects (`Particles::hold`) | See below | An effect belongs to its own object and has no movement in its first frame (0x821D7E50, [particles.md](../particles.md)) | Differs. A projectile's own trail draws no line; **a vehicle's burst effect is open** |
| Particle quads (`particles::quad`) | No: square, as wide as the particle's size, never stretched along its way | Size from the keys (0x821E3F38) | Not a cause |
| Searchlight beams of the island's props (`beam_gain`, `atmosphere.rs`; their material in `model.rs`) | A beam belongs to a prop, not a vehicle, but is long and pale and can lie across two. Now a blended cone at the material's opacity, 0.10, shown as the night comes in (that timing is inferred) | The same models; the opacity is read by the 360's code (0x8256DD60). Compared with PC footage in PR 1571, not with the 360 running | **Possible look-alike in an older build**: until PR 1571 (December 17, 05:53 UTC) the beams were flat white wedges. Not shown to be the report; not logged |
| Muzzle flash (`Effect::Flash`) | At most 5 m (`CANNON_FLASH`), orange, soft | Invented on our side | Not white |
| Tripwire marker | Only where a script sets one across a race's gate, 1 to 50 m, in the script's colour | The same (0x82382578) | Same |
| Decals | No: cut from the surface hit | [vfx.md](../vfx.md) | Not a cause |
| GPS route, HUD lines | Drawn on the map, not in the world | 0x82388DC0 | Not a cause |
| Grapple's rope, laser designator's beam, TOW wire, ribbons, debug lines | Not drawn at all. No draw call asks for the renderer's line topologies | A rope and ribbons exist (0x821FAE10) | Not a cause |
| Motion blur | No: one yes or no for each thing that moved, its reach from the camera's own move | 0x821BA898 | Not a cause |
| A skinned body or vehicle part with a node far from where it belongs | It would, if a node were wrong. None was found | Not applicable | **Open; now logged** |

### Held effects that change hands

A hand launcher's rocket keeps its trail by its place in the list of rockets in
flight, and a vehicle's effect by its slot. When the first rocket is gone, the
next takes over its effect, which jumps there; since PR 1591 new particles are
spread along that jump. The original has nothing of the kind.

**A projectile's own trail does not make a line.** Recovered data, all 109
projectile templates of the 360's `vz.wad`: 42 have an effect of their own, by
ten references. Seven of these effects give off 1 particle a second (9201565F,
61AD354F, 6DC2C92E, D0E33400, DC4546E8, E10652AF, FA5EC52E), F75C155C about 32,
1C8CFA8E at most 100, and one reference is empty. A held effect of ours takes
only that rate, so in the 1/60 s step of a jump no trail leaves more than about
two particles. That the RPG's rocket is one of the 109 is inferred: the
templates read carry no names.

**For a vehicle's effect it is not established.** Of all 314 effects, the steady
ones give at most 350 a second, about 6 in the step of a jump. Those timed by
keys, the bursts, reach 18,800 a second, about 300 in a step: one of them held
by a vehicle's slot as that slot changes hands could string a row of particles
from one vehicle to the other. Whether a burst is ever held so, and whether
slots change hands in play while it is, was not found out.

**Not changed**, as no line was shown. Two things follow for other work:

- our rocket trails lack the 100 particles a metre
  (`ParticlesPerMeter`, `RedEffectComponent` +0x08);
- if that is ported, the trail's key must be the rocket's own first, or each
  handover *will* draw a solid line of smoke.

## The correction

1. **Ours, before**: a delivery went on drawing the cable from its helicopter to
   its load until its pilot let go, whatever the winch did. In the test, a
   vehicle 40 m away that the winch had dropped still had its cable.
2. **Now**: `Flights::mind_winches` asks each frame whether the winch still holds
   each hooked load; one it dropped has no cable drawn. If the magnet takes it
   again, the cable is back.
3. **Tests**: `a_vehicle_come_off_its_cable_has_no_line_to_its_helicopter` and,
   for a crate, `a_crate_come_off_its_cable_has_no_line_to_its_helicopter`; each
   fails with the old drawing.
4. **Still different**: the original goes on drawing the empty rope through its
   links until it is reeled in; ours then draws none. Ours is a straight rod to
   the top of the load, from under the hull's middle, not from the winch's bone.
   The player's own winch draws no cable at all. The look of the original's rope
   is **Unknown** (its resource was not read). What the original's pilot does
   once its load is lost is not read either; ours flies on as before.

## What the log says

- `winch: the delivery's ... came off helicopter ...'s cable before its pilot
  let go`: the case above.
- `line between vehicles: <what draws it> <which> <length> from <vehicle> to
  <vehicle>`: a cable, a round's model, a muzzle flash, a tripwire, a
  person or rider with a node over 4 m from their body, or a vehicle with a part
  over 4 m past its own reach (the furthest corner of its box or node at rest,
  from its origin; so a turned turret, rotor or door is not named). Its ends are
  within 8 m of two different vehicles, and it covers a third or more of the way
  between them. Each at most every 10 s. A `winch cable` line is normal while a
  delivery carries a vehicle.

These limits are ours. A vehicle part pulled less far than that goes unnamed,
and a gun pivoting far from its vehicle's origin could still be named wrongly.
If the line is seen and nothing is logged, it is
something not watched: particles, decals, searchlight beams, the island's own meshes (a wire or a
fence behind the vehicles), the sea, the blur, or the HUD.

## Play check

Stand by a road where two armed vehicles fight, then call in a vehicle by
helicopter and watch it from the call to the drop. Look for any line from one
vehicle to another. Note the time and keep the log lines that start with
`line between vehicles:`, `winch:` and `delivery:`. A picture of the line tells
most of all.
