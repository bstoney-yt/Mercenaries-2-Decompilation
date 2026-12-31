# The objective circle looks too solid

Visual discrepancy, P2. Reported in #1757: on a rooftop in OilCon002 the
yellow objective cylinder was almost opaque at the bottom and hid the roof's
edge. That the original was more see-through is from memory.

**Cause found:** the port drew the cylinder as high as its radius. That one
was 10 m high; the original's is always 1 m. Corrected, with the distance
fade the port lacked. **Not yet compared with a picture of the original.**

## What draws it

- **Traced (scripts).** OilCon002 gives its deliveries `fDist` 10 and
  `bUseDestRing` (lines 338-339, 1825-1826 and 1906-1907 of its script). The
  deliver objective then calls `Marker.AddDisc` with that distance as the
  radius, a lift of 0.02 and `GetPrimaryObjectiveRgb`'s colour, 255, 200, 0
  (line 486 of its script; an optional one is 51, 204, 153). The other discs
  are 0.5 m in radius, under a person or a portal, and `PmcCon013`'s.
- **Traced.** `Marker_AddDisc` 0x823817E0 draws model 0xF84AEB3C,
  `global_locationmarker`.

## The original and the port

The model, material and texture were read from the 360's `vz.wad`; the flag
bits' meaning from the material reader (0x8256DD60) and the draw state
(0x8256D998).

| | Original | Port |
|---|---|---|
| Shape | A 20-sided wall, no floor or lid. Radius 1, height 1, the top rim skinned to node 0x08D14BA6, the bottom to 0xAF88ED71 | The same |
| Width | The renderable's one scale is the radius (0x823826F8) | The same |
| Height | **Always 1 m:** `Marker_Update` 0x82382578 puts the top node at 1 ÷ radius (0x82382794 to 0x823827F4) | **Differed:** the radius. Corrected |
| Material | One, 0xD99125AE: `PgDiffEmisFP`, flags 0x11, opacity 1, diffuse and emitted colour 1, `global_locationmarker` as both its maps | Read from the record; drawn as a "beam" (`MaterialCache::material`) |
| Blend | Source alpha, one minus source alpha (flags' low three bits 1; factors 6 and 7). The operation comes from a table not read here, taken as add | The same |
| Sides | Both (flag 0x10 turns culling off): the far wall shows through the near one | The same |
| Fade with height | The texture's alpha, as sampled: about 254 of 255 at the ground, 128 half way, 3 at the top. No vertex colour | The same |
| Fade with distance | Whole to 50 m, gone at 60 m, evenly between, by the view depth of the nearest corner of the model's box: the defaults of 0x821BFE10, which the marker update does not change, read by `Renderable_LodFade` 0x821C0960. The model's flags, 0xA90, have the bit (0x80) that makes it gradual | **Differed:** none. Corrected |
| Fade with time | None: the pulse is for blips | None |
| Colour | The call's over 255, alpha left at the renderable's 1 | The same. That it multiplies the surface is **Inferred** |
| Colour space | The frame holds display values (module doc of `crates/m2-render/src/gpu/post.rs`). That a model blends on it directly is **Inferred** | Display values, as for every beam |

So near the ground the original's is almost solid too. It hides much less
because it is 1 m high: at 10 m high the port's was over half solid up to
5 m, above a person's head.

The earlier correction here (display-value blending for markers,
`SurfaceOverride::display_blend`) did nothing for this cylinder: its material
is a beam, which already blended so. Nor does it for the tripwire
(0x533B1906, flags 0x12) or the pin (0xE3A27E8D, flags 0x82), both additive.
It is left as it was.

## Limits

- The records are the 360's. The PC install's copy was not at hand. If its
  model lacks the top node the log says `no top node, as high as it is wide`.
- That nothing else changes the fade's 50 and 10 for a marker is from a
  search of every function's stores to those two fields; a store through
  another base would be missed.
- The box is taken scaled by the radius all round, as the matrix has it:
  **Inferred**. It moves the fade by a few metres at most, looking down.
- The original draws a fading model in two passes, its depth and then its
  colour blended (0x821C4498, [lod.md](../lod.md)). The port scales its
  alpha.
- The same defaults may fade the tripwire and the pin (flags 0xA90 and
  0x290). Not changed here: out of scope.
- The original's disc stays where its target stood when called: its record
  names nothing to follow (0x823817E0). Ours follows. Not changed.
- Beyond its `HibernationControl` distance (100, set by the maker) what
  happens to a marker is not traced; it has faded out by then.

## Verification

- `m2-alpha` `marker_models.rs`:
  `a_disc_stands_a_metre_high_whatever_its_radius`,
  `a_disc_fades_out_from_fifty_to_sixty_metres`.
- `m2-render` `tests/gpu.rs`:
  `a_fading_beam_marker_shows_more_of_what_is_behind_it`.
- **Play check:** by day, on the OilCon002 rooftop, the ring is a low wall
  about 1 m high and 20 m across; the roof's edge shows over it. Walk away:
  it is gone 60 m from its near side. The picture that would confirm it is
  the original's same rooftop ring, with a person beside it for height.
