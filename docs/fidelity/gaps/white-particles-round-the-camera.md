# White particles round the camera (playtest item 43)

Visual discrepancy, P2. **Corrected in part:** the white squares are gone, the
papers the original shows instead are **not drawn yet**. Not seen in play, and
no picture of the original was compared.

## What the original does

| What | Evidence |
|---|---|
| As an effect starts, each emitter's name is looked up among its template's `EffectModel` records; found, the emitter keeps the record's model and face-the-camera flag | Recovered code: 0x821D7B10 |
| The emitter's particle buffer takes both | Recovered code: 0x821DABF0 |
| A buffer **with** a model is drawn as that model, once for each particle | Recovered code: 0x821B6A98 calls 0x821DD0D8, which places each with 0x821DCCE0 |
| Only a buffer **without** a model adds its particles to the list of flat squares | Recovered code: 0x826F57A8 returns at once otherwise; it is the one filler of that list found, called for every buffer by 0x826F62B8 |
| `global_particle_flotsum_papers` has one such record, naming emitter `1f7e8733` and model `936532dc`, not facing the camera. Both emitters of its effect `8c49a9c1` have that name | Recovered data (360 `vz.wad`) |
| They live 25 s give or take 4, grow to 1 m, are pure white and come at 0.3 a second each | Recovered data |

So the original draws no squares for it.

## Where it shows

Recovered data, `AtmosphereBase` records naming it as an ambient effect: 12 in
the template database (all on one template, `80008645`), 19 of the 56 in
`layers_static` and one each in the `mar_city_act2`, `mar_city_act3` and
`merida_act2` states. The 22 placed ones are all type 1: on the ground about
the camera, 0.5 m up, within 9.5 to 25 m. The island's own default names none.
So it is common but not everywhere. No other ambient effect these records name
has an `EffectModel` record.

## The port

| | Before | Now |
|---|---|---|
| The papers | White 1 m squares cut from 32 atlas pictures, about 15 at a time, round the camera wherever it went | Given off and counted as before, not drawn |

`vehicle_parts::model_emitters`, `Particles::as_models`,
`ParticleDraw::set_ambient`. No draw or view distance changed.

`--papers-check` runs the effect from the install's records and fails if one of
its particles is a square to draw. Its first rides saw no papers at all;
repaired, not run since ([checks-that-saw-nothing.md](checks-that-saw-nothing.md)).

## What remains

- **The papers themselves.** Drawing the model needs it loaded (`scene.rs`) and
  each particle's turn: without the face flag 0x821DCCE0 builds it from the
  particle's vector at +0x0C and its spin. That vector is taken for its velocity
  (**Inferred**), and how the size reaches the scale is too. 0x821B6A98 draws at
  most about 300 such particles a frame.
- **Other effects with `EffectModel` records** (25 of the 27 templates: debris,
  money and the like) still draw squares where the original draws
  models. Taking theirs away without the models would leave blasts without
  debris, so they are unchanged. The vehicles' heat haze is drawn as its model.
- That these papers are what was seen in the playtest is **Inferred**: no
  region was named.
