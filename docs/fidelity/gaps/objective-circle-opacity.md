# The objective circle looks too solid

Visual discrepancy, P2. Reported in #1757: on a rooftop in OilCon002 the
yellow objective cylinder was almost opaque at the bottom and hid the roof's
edge. That the original was more see-through is from memory, **unconfirmed**.
One known difference from the original's blending is corrected for markers;
whether it is the cause of the report is **not shown**. Needs a play check.

## What the mapped notes say, and the port

| | Original | Port |
|---|---|---|
| Model | A disc marker draws 0xF84AEB3C (**Traced**, `Marker_AddDisc` 0x823817E0, [hud-markers.md](../hud-markers.md)); the hash is of `global_locationmarker` | The same (`m2-alpha` `marker_models.rs`) |
| Colour | `Marker.AddDisc(target, radius, r, g, b, lift)`, over 255 (0x8231B410, 0x820CB628). The call has no alpha | The same, alpha 1. It multiplies the surface (**Inferred**: how the shader applies it is not traced) |
| Frame it blends on | Holds display values: particle shaders 346 and 344 add to them and composite 526 clips them (**Recovered code**, the shaders: module doc of `crates/m2-render/src/gpu/post.rs`). That a blended model material mixes with that frame directly is **Inferred**: its blend state was not traced | Linear light: **differed**, corrected for markers |
| Texture, its alpha, opacity, blend, sides | **Unknown here:** in the model's material record, in the game's data | Read from that record (`MaterialCache::material`) |
| Fade with height | **Unknown:** only the texture's or the vertices' alpha could give one | The texture's alpha. Vertex alpha only where the technique has `AmbOcc` |
| Fade with distance | The record has near and far distances (+0x14, +0x18). **Traced** only for blips (0x82375DB0), **Unknown** for the disc's model | None |
| Fade with time | The record's pulse is **Traced** for blips only | None |
| Depth | **Unknown** for this model | Tested, not written, when blended |

**Inferred:** that the yellow cylinder is a disc marker. Its model is a round
1 m high, scaled by the radius; the scripts were not at hand to read the call.

## Corrected: blending on display values

- **Original:** own × a + behind × (1 − a), on display values (**Inferred**,
  from the frame holding them). The port did this already for searchlight
  beams (#1048) and shiny films (#1532).
- **Ours, before:** the same sum on linear light, as every other blended
  surface. In the test, half-clear yellow over greys of 60 and 160 came out 23
  apart in red and green, where the original's sum has them 48 apart: an edge
  behind the marker lost half its contrast there. In blue, which yellow lacks,
  it went the other way (71 against 49).
- **Ours, now:** a marker's blended surfaces are summed on display values
  (`SurfaceOverride::display_blend`). Only markers: smoke and unshiny glass
  still blend in linear light.
- **Limits:** it matters only if the disc's material has the plain blend flag
  (0x0001) and is not a beam. If it is additive, a beam or cut out, the port's
  picture of it is unchanged and the report has another cause.
- **Side effect, from reading the code (not run):** a marker's own colour now
  goes into the glow layer, merged after the world is drawn. The copy of the
  frame that refracting surfaces (heat haze, shockwaves) and the water's
  reflections of the scene sample is taken before that (`gpu/mod.rs`, where
  the world's draws are split), and holds only the marker's dimming. So a
  marker behind heat haze, or mirrored in water, is likely to look dark there.
  Water looked straight through is blended and does not read the copy. Beams
  already behaved so; markers did not before this change.
- **Verification:** `a_marker_shows_what_is_behind_it_as_the_games_frame_does`
  (`m2-render` `tests/gpu.rs`), synthetic.

## Suspects left alone, for want of evidence

- **Its far wall.** A material whose texture has alpha is drawn from both
  sides even where its record lacks the two-sided flag (0x0010), so a
  see-through cylinder would show two walls. The flag's meaning is itself
  from a survey of the materials, not from code.
- **Vertex alpha** is not used unless the technique has `AmbOcc`.
- **Distance fade** of the disc's model.

## To settle it

The log has a line for each model, colour and scale of marker, the first time
one is drawn: `marker drawn: model f84aeb3c at ...`. It names the place, the
colour, alpha and scale, vertex alpha, then per material the technique, flags,
textures, the base texture's alpha by row, the opacity, and what it is drawn
as. `on display values` is there only if this correction, or a beam's own
blending, applies. Send the yellow one's line with a screenshot by day beside
the circle and one of the original. `two-sided false` in the record beside
`two-sided true` as drawn, or a vertex alpha range that is not used, names the
next cause.
