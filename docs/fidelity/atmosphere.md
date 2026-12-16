# Scripted atmosphere (`Graphics.Atmosphere`)

This page says what the scripts can do to the light through
`Graphics.Atmosphere`: what each key controls, how a change blends in and
back out, and which keys the shipped scripts use. It is the biggest gap in
the Lua native audit ([lua-natives.md](lua-natives.md): 222 of the 259
stubbed call sites).

Addresses are in the Xbox 360 program (base 0x82000000). Everything is
described in our own words; no decompiler output is reproduced. Evidence
labels are from [README.md](README.md).

## Already in the port

`m2-engine` `atmosphere.rs` already holds most of this:

- the record and its fields, read from the template database and the
  `vz_atmosphere_regions` layer (schema 0x823F6088);
- the blend between two records (0x8224C398);
- `ScriptAtmosphere` (a script's edits, its ease in and its ease back) and
  `Atmosphere::edited`, which maps a key to a field;
- `AtmosphereMix`, which eases between regions and lays a script's light
  over them.

`m2-game` `atmosphere_script.rs` runs an object script's `OnActivate`
between `Begin` and `End` with stand-in libraries. That is how the
airstrike blasts light the world today. The Lua natives the mission
scripts call are not written.

## The state

Traced:

- The manager lives at `*0x82F0D25C`. Its fields:
  - +0x10: the length of the change in seconds;
  - +0x14: seconds since the change started;
  - +0x18: a change is running;
  - +0x19: set by `End`;
  - +0x1A: immediate mode (`EnableImmediatelyChangeMode`);
  - +0x1C and +0x20: the region and setting last chosen.
- Three records of 0xB88 bytes each:
  - the light being left, at 0x82DBA390;
  - the light being eased to (the "target"), at 0x82DBAF20;
  - the scripts' scratch record, at 0x82DE32D0.
- A flag at 0x831342BD says a `Begin` is open.

A record holds the template fields (offsets below), then derived values:

- +0x300..+0x37C: the ambient colour, the six cube faces and the rim
  colour as floats (bytes over 255, times their multiplier);
- +0x380: a 256-texel RGBA ramp built from `Gradient0`..`4` (the post
  pass's monochrome map);
- +0x780: a 256-texel ramp built from `Water0`..`2`;
- +0xB80: `fTimeRestore`;
- +0xB84: `iPriority`.

## The natives

| Native | Address | What it does |
|---|---|---|
| `Begin` | 0x82319248 | Snapshots the light into the scratch record (0x8224CF08) and opens the block |
| `SetValue(key, x)` | 0x82318E40 | Writes a float field of the scratch record by the key's hash (0x8224FF18, 66 keys) |
| `SetColorValue(key, r, g, b, a)` | 0x82318FA0 | Packs the four bytes into a word, red lowest and alpha highest, and writes it (0x82251298, 42 keys) |
| `SetIntValue(key, n)` | 0x82319150 | Same switch as colours |
| `GetValue(key)` | 0x82318DA0 | Reads a float from the scratch record (0x8224F5D0) |
| `GetColorValue`, `GetIntValue` | 0x82318ED0, 0x823190B0 | Read from the scratch record (0x82250CE8) |
| `End([t])` | 0x82319288 | Eases the light to the scratch record over `t` seconds (none given: 0) |
| `IsInterpolating()` | 0x823191E8 | Manager +0x18 |
| `SetTime`, `SetTimeSpeed` | 0x82319368, 0x823193F8 | Write the light state's time and its speed, only outside a block |
| `SetLightIntensity`, `SetInscatteringMultiplier`, ... | 0x82319488, 0x82319888 | Write the light state directly, only outside a block |
| `SetAmbientColor`, `SetAmbientCube` | 0x82319648, 0x823196E0 | Store colours in globals at 0x83650430..; nothing in this block reads them |

Every setter and getter does nothing unless a block is open, so
`GetValue` outside `Begin`..`End` returns nothing. Keys are hashed with
0x82855718: FNV-1a over each byte made lower case, then `(h ^ 0x2A) *
0x1000193`. The key names are the template field names with a type
prefix: `f` (float), `ui` (colour), `i` (integer). Traced.

## What each key the scripts use controls

All 23 keys the shipped scripts pass resolve, plus `fInterpolateTime`,
which `End` writes. Offsets are into the record. What a field does in the renderer is from the port's own tracing
(`atmosphere.rs` cites the code for each); the ones marked Open are not
traced to a consumer yet.

| Key | Offset | Controls | Port |
|---|---|---|---|
| `fInterpolateTime` | +0x14 | Length of the change; `End` writes its argument here | yes |
| `fLightIntensity` | +0x28 | Sunlight strength: the sun's colour is the air's toll times `LightMultiplier` times this (0x821B5000) | yes |
| `uiAmbientColor` | +0x44 | A flat ambient colour, times `fAmbientColorMultiplier` (+0x48), into +0x300 (0x8224E500). Open: what draws with it | dropped |
| `uiAmbientCube0`..`5` | +0x4C..+0x74 | Ambient cube faces +x, -x, +y, -y, +z, -z, each times the multiplier after it | yes |
| `uiRimColor` | +0x7C | Rim light colour, times `fRimColorMultiplier` (+0x80) | yes |
| `fAtmosphereLimit`, `fAtmosphereForce` | +0x9C, +0xA0 | The haze (fog) layer's limit and force | yes |
| `uiGradient0_Color2`, `uiGradient1_Color1` | +0xE8, +0xF4 | The end of the monochrome ramp's first segment and the start of its second (see below) | first only |
| `fBloomBlurRadius` | +0x12C | Bloom blur radius | yes |
| `fBloomThreshold`, `fBloomMultiplier` | +0x130, +0x134 | Stored and blended; the post pass does not take them | yes |
| `fBloomAmount` | +0x138 | Bloom amount | yes |
| `fBloomTargetLuminance` | +0x13C | Exposure: the luminance the adaptation aims for | yes |
| `fBloomAdaptiveLuminancePercent`, `...Scale` | +0x140, +0x144 | Exposure adaptation: how much is kept, and how fast | yes |
| `fBloomContastLimit`, `fBloomContastMultiplier` | +0x158, +0x15C | Tone map contrast (the game's spelling) | yes |
| `fTimeRestore` | +0xB80 | Seconds to ease back to the region's light once the change ends; -1 stays | yes |

Keys the records hold but no shipped script sets include `LightTime`,
`LightMultiplier_*`, `SunEmissiveColor_*`, the `Scatter*` haze terms,
`Haze*`, the cloud fields (`Coverage`, `DarknessK`, `Tone_*`,
`Layer1`..`4_Scale`, +0x23C..+0x28C), `WindDirection_*`, the water ramp and
`iPriority`.

### The ramps

Each of `Gradient0`..`4` is four words: `Index1`, `Index2`, `Color1`,
`Color2` (+0xDC.. for gradient 0, 16 bytes apart). Building the ramp
(0x8224BF40 calling 0x821F6D60) fills texels `Index1` to `Index2` of a
256-texel RGBA ramp with colours eased from `Color1` to `Color2`. `Water0`
to `2` build the water ramp the same way (+0xAC..). Between two records the
ramps blend texel by texel (0x821F6BA8). Traced.

The port builds the ramp (2026-12-12, `build_ramp`, `blend_ramps`) as the
360 does and rebuilds it when a script sets a segment colour. Survey: all
60 records have two segments, texels 0 to 128 and 128 to 255 (segments 2
to 4 empty). The post pass takes its colour at the pixel's luminance from
the ramp (a 256 by 1 texture; Inferred: the lookup by luminance). The
weight is still `Gradient0_Color2`'s alpha byte (Inferred); what the
texels' own alpha does is open. Earlier the port drew black, that colour
and white; without a record ramp (the satellite view) it still does. The scripts set
both `Gradient0_Color2` and `Gradient1_Color1`, which meet in the middle of
the ramp, to blue 255, alpha 0.

## How a change blends

Traced:

1. **`Begin`** (0x8224CF08):
   - When no change is running, it copies the target record whole,
     `fTimeRestore` and `iPriority` included.
   - When a change is running, it takes the blend at the current fraction
     (0x8224EB80). That copy has `fTimeRestore` -1 and `iPriority` 0. Its
     colour words and ramp ends are copied from the target, not blended.
2. **The setters** write the scratch record.
3. **`End(t)`**:
   - It writes `t` to `fInterpolateTime`.
   - It applies only when no change is running, or when the target's
     `iPriority` is no more than the scratch record's.
   - Applying: the scratch record becomes the target, its derived colours
     and ramps are rebuilt (0x8224E500), the length becomes `t`, the time
     0, and the change starts.
   - The record's ambient effects are deleted and spawned again
     (0x8224D650).
   - `End` does not move the light being left. A change cut short keeps
     easing from where the last one started.
4. **Each frame** (0x8224D1B8):
   - While the time is under the length, the light is the blend (0x8224C398)
     of the two records at time over length. In immediate mode it is 1.
   - At the end, the target is copied into the light being left.
   - If the target's `fTimeRestore` is 0 or more, the region's own setting
     is chosen again (0x8224D150 calling 0x8224CD48). The length becomes
     `fTimeRestore`, and the new target's `fTimeRestore` is set to -1.
   - The time then moves on by the frame, and the light goes to the
     renderer (0x8224C060 packs the cloud and sky fields).
5. **Choosing a region's setting** (0x8224CD48, also behind `Change` and
   `ChangeLineRegionSetting`):
   - A change already running is frozen at its current blend; that becomes
     the light being left.
   - The setting's record (0x8224DD98) becomes the target.
   - The length is the record's `InterpolateTime`, or 0 in immediate mode.
   - It remembers the region and setting.

### Regions

Traced:

- **The list.** When the shell closes and play starts (0x8220E950), the
  game collects the atmosphere line regions (0x8224D320):
  - up to 64 of them, in layer order;
  - only those whose shape is of kind 2 or 4;
  - each one on its `Default` setting (0xBA71C11C).
  It then chooses the "no region" light (0x900000CF, `Default`).
- **Each frame, per player** (0x8243D0C8, from the player step 0x824386F0):
  - The player's position is that of their object, or a fixed point
    (0x82E806A0) without one.
  - Each region is tested against it (0x8243CFF0, the shape test
    0x821AEE90), and the result is kept in a bit per region beside last
    frame's.
  - **Entering** a region chooses that region's current setting
    (0x8224D5F0, the per-region setting at 0x82F0D058), whatever its size.
  - **Leaving** one chooses again every region the player is still in, in
    list order, so the last one listed wins. In none, it chooses the "no
    region" light.
  - Every choice goes through 0x8224CD48. A change already running,
    including a script's light, is frozen at its blend and eased to the
    region's record.

So a script's light ends when the player crosses into or out of a region,
and the region's light comes in over its own `InterpolateTime`.

The port now picks as the 360 does (`AtmosphereMix::pick`, 2026-12-12):
a bit per region against last frame's, entering picks, leaving picks
again in list order, and the regions keep the layer's order. A crossing
freezes the light now, a script's included, and ends the script's
light. (Before, it picked the smallest region holding the player, an
inferred rule, and a script's light outlived a crossing.)

## The scripts that use it

From the scripts (all call sites):

| Script | Kind | What it does |
|---|---|---|
| `airstrike_atomsphere_*` (7: tactnuke, daisycutter, moab, clusterbomb, fuelairbomb, carpetbomb, bombrun) | object script (the daisycutter's runs 0.1 s after `OnActivate`) | One block, the same 23 keys: grey ambient and rim (128), haze off, bloom and exposure up, the ramp's middle to alpha 0; `End` with no time (at once); `fTimeRestore` 0.5 to 5.5 s |
| `verify_flash` | object script | The same block, `fTimeRestore` 0.55 s |
| `mrxactionhijack` (`ChangeAtmosphere`) | mission library | Start of a hijack by the local player: only when `IsInterpolating()` is false; saves three values with `GetValue`, sets contrast limit 0.125 and multiplier 1.5, `End(0.45)`. At the end, puts the three back with `End(1.5)`. If a change is running it retries every 1 s |
| `mrxbootstrap` (`SetDefaultAtmosphere`) | mission library | Only when the level is not `vz`, so never in the shipped game. Its `SetTime`, `SetLightIntensity` and scatter setters sit inside a block and do nothing there; `End(8)` then eases to an unchanged copy |

An object's script runs as the object spawns, however it was made, so the
port sets the light for a blast (by its template's id), for what its links
bring into being, and for what a model's state starts (`Game::run_particles`).
Until 2026-12-15 only the last did: the nuke's light (intensity 6, 0.15 s
after the blast, restored over 5.5 s) and the strikes' never came.

Eighteen `Graphics.Atmosphere` natives are called nowhere; see [lua-natives.md](lua-natives.md).

## Port checklist

1. Write the natives in `m2-game` over `AtmosphereMix`:
   - `Begin`, `SetValue`, `SetColorValue`, `SetIntValue`, `GetValue`,
     `GetColorValue`, `GetIntValue`, `End`, `IsInterpolating`.
   - Setters and getters do nothing outside a block; `End()` with no
     argument is 0 s.
   - `GetValue` reads the snapshot `Begin` took. The hijack needs its
     values back exactly.
   *Done* on main (`m2-game` `atmosphere_natives.rs`, 0326a2c1);
   `GetColorValue` and `GetIntValue` are not registered (no shipped
   script calls them).
2. Map the two dropped keys:
   - `uiAmbientColor` and `fAmbientColorMultiplier`. Its consumer is Open,
     so store it and report it.
   - `uiGradient1_Color1` as the start of the second ramp segment.
   - Better: build the 256-texel ramp from all five segments.
   *Done*, the ramp too (2026-12-12, folded from #981): `Atmosphere`
   keeps `ambient_color`, `ambient_color_multiplier`, `gradient1_color1`
   and `priority`; a script's values land and read back. The ramp is
   built from all five segments (see "The ramps").
3. Snapshot rules: a settled `Begin` keeps the target's `fTimeRestore` and
   `iPriority`; a `Begin` during a change takes the blend, with -1 and 0,
   and the target's colours. *Partly done* (2026-12-12): during a
   change the script's light starts from the blend with `iPriority` 0;
   the snapshot is taken at `End`, which the shipped scripts call right
   after `Begin`.
4. The priority gate in `End`. No shipped script sets `iPriority`; check
   the records' values before relying on it. *Done* (2026-12-12,
   `AtmosphereMix::script` returns `None` and the alpha logs "kept off").
   Survey (2026-12-12, `survey atmospheres` and `template_parts`): the
   PC's `AtmosphereBase` records (186 fields) have no `Priority` or
   `TimeRestore` field, so `iPriority` (+0xB84) and `fTimeRestore` are
   runtime-only; all 60 records (the default and every region's) start
   at priority 0. No shipped script sets `iPriority`, so in shipped play
   the gate never keeps a script's light off.
5. `End` cut short: keep the light being left as it was, rather than
   starting from the light now. *Done* (2026-12-12).
6. Restore: choose the region's setting again over `fTimeRestore`, then
   clear it to -1. The port already does this.
7. Respawn the target's ambient effects on a script's `End` too, as on a
   setting change. *Done* (2026-12-12): the alpha restarts them when a
   mission script's or a blast's `End` applies (`Game::restart_ambient`).
8. `SetTime`, `SetTimeSpeed`, `SetLightIntensity`, the scatter setters,
   `SetAmbientColor` and `SetAmbientCube` can stay empty: only the non-VZ
   default calls them, and inside a block they do nothing on the 360 too.
9. Regions as the 360 picks them: the region last entered; on leaving,
   the last listed of those still holding the player; none, the "no
   region" light. Up to 64 regions, in layer order, shapes of kind 2 or 4.
   *Done* (2026-12-12) except the 64 cap and the shape-kind filter,
   which the port does not read; the shipped layer's regions all load.
10. A crossing replaces a script's light: freeze the blend and ease to the
    region's record over its `InterpolateTime`. *Done* (2026-12-12).

## Function index

| Address | Name | What it does |
|---|---|---|
| 0x8224CF08 | `Atmo_SnapshotForScript` | `Begin`'s copy of the light |
| 0x8224FF18 | `Atmo_SetFloat` | Float key to field |
| 0x82251298 | `Atmo_SetWord` | Colour or integer key to field |
| 0x8224F5D0 | `Atmo_GetFloat` | Float field by key |
| 0x82250CE8 | `Atmo_GetWord` | Colour or integer field by key |
| 0x8224E440 | `Atmo_CopyRecord` | Copies a record, restore and priority included |
| 0x8224E500 | `Atmo_RebuildDerived` | Colours times multipliers, ramps |
| 0x8224BF40 | `Atmo_RampSegment` | One gradient segment into a ramp |
| 0x821F6D60 | `Ramp_Fill` | Eases texels between two colours |
| 0x821F6BA8 | `Ramp_Blend` | Blends two 256-texel ramps |
| 0x8224EB80 | `Atmo_BlendRecords` | A record at a fraction between two |
| 0x8224D650 | `Atmo_RespawnAmbientEffects` | Deletes and spawns the record's effects |
| 0x8224D1B8 | `Atmo_Step` | The per-frame ease and restore |
| 0x8224D150 | `Atmo_Restore` | Region setting again over `fTimeRestore` |
| 0x8224CD48 | `Atmo_ChooseSetting` | Starts a change to a region's record |
| 0x8224DD98 | `Atmo_LoadSetting` | A region setting's record |
| 0x8224C060 | `Atmo_RenderParams` | Cloud and sky fields for the renderer |
| 0x821CD200 | `Sky_BlendParams` | Blends those fields |
| 0x8220E950 | `Shell_OnClose` | Starts play: collects the regions, "no region" light |
| 0x8224D320 | `Atmo_CollectRegions` | Up to 64 atmosphere line regions |
| 0x8224D5F0 | `Atmo_RegionSetting` | A region's chosen setting |
| 0x8243D0C8 | `Player_StepAtmoRegions` | Enter and leave regions, choose the light |
| 0x8243CFF0 | `Player_InAtmoRegion` | Point in a region's shape |
