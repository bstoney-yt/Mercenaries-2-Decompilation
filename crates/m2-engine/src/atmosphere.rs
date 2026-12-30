//! The island's light and air: the template database's `AtmosphereBase`
//! settings that the game's shaders take their ambient cube, sunlight
//! strength, rim light and haze from.
//!
//! Three templates carry an `AtmosphereBase`: `Atmosphere` (its `Name`
//! field `Default`, outdoors), `Atmosphere (interior)` (`PMC`) and
//! `Will_atmospheres`. `Will_atmospheres` holds a record named `Default`
//! too (with more bloom and the wind due along a diagonal), so the
//! island's default is the record of the `Atmosphere` template
//! ([`ATMOSPHERE_TEMPLATE`]) where there is one. Field names are the name
//! hashes of the names below (the game's executable lists them in plain
//! text); colours are words of red, green, blue and alpha bytes
//! ([`channels`]), whose alpha is mostly not used (the `...Multiplier`
//! fields scale them instead).
//!
//! Over that default, the layer `vz_atmosphere_regions` places about 50
//! line regions (`rgn_atmo_carmonaisland`, `rgn_atmo_caracas`, ...), each
//! with one or more `AtmosphereBase` records of its own, told apart by
//! `Name` (`Default`, and `night`, `warzone`, ...): the light where the
//! player is ([`AtmosphereRegion`]). Scripts pick a region's record by
//! name (`Graphics.Atmosphere.ChangeLineRegionSetting`): `VzaCon001` puts
//! `rgn_atmo_carmonaislandrain` on `night` for its boat ride.
//!
//! What the first two contracts light themselves with, from the scripts'
//! calls and the regions' outlines (the survey example's `atmospheres`
//! section lists every region, record and start point):
//!
//! - `VzaCon001`: the boat starts in `carmonaislandrain` `Default` (dusk,
//!   `LightTime` 0.1) and the script puts that region on `Night` at once,
//!   so the sea ride is night; ashore the island is `carmonaisland` and,
//!   from z 3029 up to Carmona's villa, `carmonaislandtop` (`LightTime`
//!   0.075), neither of which any script changes. The Xbox 360 footage
//!   agrees: night at sea, a low warm sun on the island and at the villa.
//! - `PmcCon001` ("Go to Solano's villa"): its start by the bar (2763,
//!   -16) lies in no region, so the island's default lights it (`LightTime`
//!   0.2, `LightIntensity` 1.15, white sunlight); the villa grounds are
//!   `PMC Outpost` `Default` (`LightTime` 0.85, sunlight 1.1, 0.95, 0.95),
//!   and the script puts the house's own small region, `PMCinterior`, on
//!   `warzone` (`LightTime` 0.65) as the contract starts. Footage: full
//!   day on the drive, a bright late-afternoon sun at the villa; no night.
//!
//! The records are chosen as the game chooses them. By day the alpha drew
//! them about half as bright as the game until its post pass took the
//! game's luminance average (round grade01: five spots on the drive, the
//! villa and the island from L 33-50 to L 75-99 against PC footage's
//! L 94-104); the sky between the clouds is still darker than footage.
//!
//! The time of day is each record's `LightTime` (`LightTimeSpeed` is 0 in
//! every record, so the sun stands still): 0.05 to 0.1 in the records of
//! the islands, whose reference footage is at sunset and dusk, 0.2 in the
//! default, 0.3 for the scripts' `afternoon`, 0.9 in Cumana's. The sun
//! crosses the sky on a half circle as `LightTime` goes from 0 to 1, at
//! the horizon at 0 and 1 and overhead at 0.5 ([`SUN_SETS`] says which
//! way): from the 360 code (0x821B5608), with its shadows cast from a
//! sun at `0.8 LightTime + 0.1`.
//!
//! # Provenance
//!
//! From the 360 code: the sunlight's colour ([`Atmosphere::sun_light`],
//! 0x821B5000: the air's toll on sunlight at the sun's height times
//! `LightMultiplier` and `LightIntensity`) and the air's Rayleigh and Mie
//! scattering with their multipliers (0x821B51F0). The record fields
//! behind the code's light state were matched through the game's blend
//! between two records (0x8224C398) and its record layout (0x823F6088).
//!
//! The field names come from matching name hashes; what each one does is
//! read from its name and from the game's pixel shaders (ambient cube
//! faces in the order +x, -x, +y, -y, +z, -z: the `Default` cube is
//! brightest in face 2 and darkest in face 3, sky above and ground
//! below). The light's colours (ambient, rim, sun) are kept as the game
//! uses them, display values: its shaders light surfaces in display
//! (gamma) space, never decoding their textures, so sunlight and ambient
//! light are summed there and the sum decoded (see
//! [`Lighting::gamma_light`]). A colour alone decoded to linear light
//! gives the same as the game; summed in linear light, shade came out
//! too bright against sunlight.

use std::collections::HashMap;

use m2_assets::layer::{Component, Layer};
use m2_assets::name_hash;
use m2_math::glam::{Vec2, Vec3, Vec4};
use m2_render::clouds::Drift;
use m2_render::{Haze, Lighting, ToneMap};

/// Settings read from an `AtmosphereBase` record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Atmosphere {
    /// `AmbientCube0`..`5` times their multipliers: light from +x, -x,
    /// +y, -y, +z and -z, display values.
    pub ambient_cube: [Vec3; 6],
    /// `LightIntensity`: the sunlight's strength.
    pub light_intensity: f32,
    /// `RimColor` times `RimColorMultiplier`, display values.
    pub rim: Vec3,
    /// `RimColor`'s alpha byte, taken as the rim light's threshold (the
    /// shaders' `rimLightColor.w`): inferred, the other colours' alpha
    /// bytes have no use.
    pub rim_threshold: f32,
    /// `AmbientCube0Multiplier`..`5` and `RimColorMultiplier`: the scales
    /// on those colours, kept so that a colour a script sets
    /// ([`Atmosphere::edited`]) is scaled as the record's own.
    pub multipliers: [f32; 7],
    /// `ScatterInscatteringMultiplier`, `ScatterExtinctionMultiplier`,
    /// `ScatterBetaMieMultiplier` and `ScatterHgG`: the haze.
    pub inscattering: f32,
    pub extinction: f32,
    pub mie: f32,
    /// `ScatterBetaRayMultiplier`: the scale on the air's Rayleigh
    /// scattering ([`RAYLEIGH`]; 0.04 to 0.3 in the records).
    pub ray: f32,
    /// `ScatterTurbinity` (the game's spelling): the haze in the
    /// sunlight's path ([`Atmosphere::sun_light`]); 0 in every record but one.
    pub turbidity: f32,
    pub hg_g: f32,
    /// `AtmosphereForce`, `AtmosphereLimit`, `HazeForce` and `HazeLimit`:
    /// the haze's two layers of air, each as thick as its limit (metres)
    /// and thinning to nothing there, its force a scale on its density.
    /// Inferred from the game's haze shaders, which take `(force,
    /// 1 / limit)` for each layer; `None` where a record lacks them.
    pub haze_layers: Option<[f32; 4]>,
    /// `Tone_R`, `Tone_G`, `Tone_B`: the clouds' tint, display values.
    pub tone: Vec3,
    /// `DarknessK`, and `Thickness` in metres: how dark thick cloud grows
    /// and how far it hangs ([`m2_render::clouds`]).
    pub cloud_darkness: f32,
    pub cloud_thickness: f32,
    /// `PhaseK` and `PhaseScale`: the g and the scale of the phase the
    /// clouds' light goes through.
    pub cloud_phase: [f32; 2],
    /// `LightBlend`: how far the clouds' tone goes to the sun's colour (0
    /// in most records; the sun lights them with the air either way).
    pub cloud_light_blend: f32,
    /// `BloomAmount`, `BloomMultiplier`, `BloomThreshold`,
    /// `BloomBlurRadius` (the radius is not used yet).
    pub bloom: [f32; 4],
    /// `LightTime` and `LightTimeSpeed`: the time of day, probably.
    pub light_time: [f32; 2],
    /// `Coverage` and `Shape`: how much of the clouds' noise is cloud, and
    /// how its edges thin.
    pub coverage: f32,
    pub cloud_shape: f32,
    /// `Layer1_Scale`..`Layer4_Scale`: how much each layer of the clouds'
    /// noise counts.
    pub cloud_layers: [f32; 4],
    /// `Scroll_U`, `Scroll_V`: how fast the clouds' first layer slides
    /// along the noise's u and their second along its v (repeats a second).
    pub cloud_scroll: [f32; 2],
    /// `OpacitySrcMin`, `OpacitySrcMax` and `OpacityDstMin`,
    /// `OpacityDstMax`: how opaque a cloud's mass is.
    pub cloud_opacity_src: [f32; 2],
    pub cloud_opacity_dst: [f32; 2],
    /// `LightMultiplier_X`..`_Z`: the sunlight's colour (1, 0.85, 0.8 in
    /// the islands' evening records).
    pub light_color: Vec3,
    /// `SunEmissiveColor_X`..`_Z`: the sun disc's colour, before the code
    /// scales it by the sunlight and 32 ([`Atmosphere::sun_disc`]).
    pub sun_emissive: Vec3,
    /// `InterpolateTime`: seconds the change to these settings takes.
    pub interpolate_time: f32,
    /// `Water0`..`2_Color1`/`Color2`: the water's colour and opacity by
    /// how much of it is looked through, as four stops (each band's
    /// colours, joined end to end; every record's bands tile the map in
    /// thirds and its colours' alpha bytes run 0 to 255 with them), in
    /// linear RGB and opacity.
    pub water_ramp: Option<[Vec4; 4]>,
    /// `BloomTargetLuminance`, `BloomAdaptiveLuminance*` and
    /// `BloomContast*` (the game's spelling): its adaptation and tone map.
    pub tone_map: Option<ToneMap>,
    /// `Gradient0_Color2`: the middle of the post pass's monochrome ramp
    /// (a display colour) and, in its alpha byte, how much of the frame
    /// the ramp takes (black at 0, this at 0x80, white at 0xff, by the
    /// ramp's stops); read for every record.
    pub monochrome: Option<Vec4>,
    /// 1 for the record named `night`, else 0, blended between records:
    /// how far the searchlights' beams show (see [`BEAMS_FULL_RAMP`]).
    pub night: f32,
    /// `AmbientEffect0`..`4`: the particle effects the record keeps about
    /// the camera ([`AmbientEffect`]); unused slots have no template.
    pub ambient: [AmbientEffect; 5],
    /// `ScreenEffect0...`: the record's screen overlay ([`ScreenEffect`]).
    pub screen: ScreenEffect,
    /// `AmbientColor` (+0x44) as its packed word and
    /// `AmbientColorMultiplier` (+0x48). From the 360 code they make the
    /// derived ambient colour (+0x300, 0x8224E500), whose reader is not
    /// traced: kept so a script's `uiAmbientColor` lands and reads back.
    pub ambient_color: u32,
    pub ambient_color_multiplier: f32,
    /// `Gradient1_Color1` (+0xF4) as its packed word: the second segment's
    /// first colour of the post pass's 256-texel ramp (0x8224BF40), which
    /// the port doesn't build; kept so a script's value lands.
    pub gradient1_color1: Option<u32>,
    /// `Priority` (`iPriority`, +0xB84). From the 360 code, `End`
    /// (0x82319288) lays a script's light over a change still running only
    /// when that change's target has no higher priority
    /// ([`AtmosphereMix::script`]).
    pub priority: i32,
    /// `Gradient0`..`4` (+0xDC, 16 bytes apart): each `Index1`, `Index2`,
    /// `Color1`, `Color2`; `None` when the record has none.
    pub gradients: Option<[[u32; 4]; 5]>,
    /// The post pass's 256-texel monochrome ramp (+0x380) built from
    /// [`gradients`](Self::gradients) ([`build_ramp`]), RGBA bytes.
    pub ramp: Option<Ramp>,
}

/// A 256-texel RGBA ramp.
pub type Ramp = [[u8; 4]; 256];

/// The ramp the five gradient segments make, as the 360 builds it
/// (0x8224E500 calling 0x8224BF40 for each, then 0x821F6D60): for each
/// segment in order, texels `Index1` to `Index2` take the colours eased
/// evenly from `Color1` to `Color2`, each byte cut down to a whole
/// number; a segment whose `Index2` is not above its `Index1` sets none,
/// and a later one writes over an earlier. Inferred: texels no segment
/// sets stay 0 (what the record held before isn't read), and the indices
/// are kept inside the ramp.
pub fn build_ramp(gradients: &[[u32; 4]; 5]) -> Ramp {
    let mut ramp = [[0u8; 4]; 256];
    for &[i1, i2, c1, c2] in gradients {
        let (i1, i2) = (i1.min(255) as usize, i2.min(255) as usize);
        if i2 <= i1 {
            continue;
        }
        let (a, b) = (channels(c1, Lit::Post), channels(c2, Lit::Post));
        let step = 1.0 / (i2 - i1) as f32;
        for (k, texel) in ramp[i1..=i2].iter_mut().enumerate() {
            let t = step * k as f32;
            *texel = std::array::from_fn(|c| ((a[c] + (b[c] - a[c]) * t) * 255.0) as u8);
        }
    }
    ramp
}

/// Two ramps `t` of the way from `a` to `b`, texel by texel and byte by
/// byte, kept in 0..1 and cut down to a whole byte (from the 360 code,
/// 0x821F6BA8).
pub fn blend_ramps(a: &Ramp, b: &Ramp, t: f32) -> Ramp {
    std::array::from_fn(|i| {
        std::array::from_fn(|c| {
            let (x, y) = (f32::from(a[i][c]) / 255.0, f32::from(b[i][c]) / 255.0);
            (((y - x) * t + x).clamp(0.0, 1.0) * 255.0) as u8
        })
    })
}

/// A record's screen overlay (`ScreenEffect0Speed`, `...Density`,
/// `...DirX`, `...DirY`, `...Texture`, `...Color`, `...Type`): rain and the
/// like, drawn over the whole screen while `density` is above 0.
///
/// From the 360 code (0x8224C398): of the record's seven slots only slot 0
/// is read; slots 1..6 have no reader. Between two records the speed,
/// density and direction blend, the colour blends byte by byte, and the
/// texture and type switch halfway. They go to the "rain" object
/// (0x821BF458), which scrolls by `speed` along `dir` and draws one
/// full-screen quad with `PgRainVP`/`PgRainFP` (0x821BF628). The port
/// reads the fields and doesn't draw the overlay yet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenEffect {
    pub speed: f32,
    pub density: f32,
    /// `DirX`, `DirY`.
    pub dir: [f32; 2],
    /// The texture's name hash; 0 for none.
    pub texture: u32,
    /// The colour word as stored.
    pub colour: u32,
    /// `ScreenEffect0Type`: picks the blend (1, 2 or other; meanings not
    /// read).
    pub kind: u32,
}

impl ScreenEffect {
    /// `t` of the way from `self` to `to`, as 0x8224C398 blends them.
    pub fn lerp(&self, to: &Self, t: f32) -> Self {
        let f = |a: f32, b: f32| a + (b - a) * t;
        // Each byte on its own, truncated as the game's integer convert.
        let byte = |shift: u32| {
            let a = (self.colour >> shift & 0xff) as f32;
            let b = (to.colour >> shift & 0xff) as f32;
            ((a + (b - a) * t) as u32 & 0xff) << shift
        };
        let late = if t > 0.5 { to } else { self };
        Self {
            speed: f(self.speed, to.speed),
            density: f(self.density, to.density),
            dir: [f(self.dir[0], to.dir[0]), f(self.dir[1], to.dir[1])],
            texture: late.texture,
            colour: byte(24) | byte(16) | byte(8) | byte(0),
            kind: late.kind,
        }
    }
}

impl ScreenEffect {
    /// The way the overlay scrolls: `dir` at unit length, or nothing
    /// without one. The 360's draw (0x821BF628) normalises it where its
    /// length is above 0 (the vector code is lost in the decompiler: that
    /// both parts are kept and nothing else is done is inferred).
    pub fn direction(&self) -> [f32; 2] {
        let [x, y] = self.dir;
        let len = (x * x + y * y).sqrt();
        if len > 0.0 {
            [x / len, y / len]
        } else {
            [0.0; 2]
        }
    }

    /// The shader's `rainColor`: the colour word's bytes from the lowest
    /// up, each over 255 (0x821BF628), so the top byte is the alpha.
    pub fn colour_rgba(&self) -> [f32; 4] {
        std::array::from_fn(|i| (self.colour >> (8 * i) & 0xff) as f32 / 255.0)
    }
}

/// How far the screen overlay has scrolled (the rain object's +0x254).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScreenScroll {
    pub phase: f32,
}

impl ScreenScroll {
    /// A frame of `dt` seconds (from the 360 code, 0x821B5348): the phase
    /// grows by `speed * dt` and, past a period, drops by one. The period
    /// is 1 over the smaller part of the direction (in size), so that both
    /// parts times it come to whole turns of the texture; 1 where that
    /// part is 0.
    pub fn step(&mut self, effect: &ScreenEffect, dt: f32) {
        self.phase += effect.speed * dt;
        let [x, y] = effect.direction();
        let least = x.abs().min(y.abs());
        let period = if least > 0.0 { 1.0 / least } else { 1.0 };
        if self.phase > period {
            self.phase -= period;
        }
    }

    /// The shader's `rainVelocity`: the direction, the phase, the density.
    pub fn velocity(&self, effect: &ScreenEffect) -> [f32; 4] {
        let [x, y] = effect.direction();
        [x, y, self.phase, effect.density]
    }
}

/// One of a record's ambient effects (`AmbientEffectN...`): on every
/// change of the light the game deletes the last record's and spawns the
/// new one's, each with a template (from the 360 code, 0x8224D650): type
/// 0 keeps the effect's particles on a disc about the camera (`kind` 2,
/// 0x821DA518), type 1 on the ground about it (`kind` 7, 0x821DA768).
/// The records set slots 0 (37 of the 59), 1 (22) and 2 (10), never 3 or
/// 4; 68 of those 69 are type 1 and one is type 0 (PC data, 2026-11-12).
/// The templates are the `global_particle_flotsum` family (papers, dust,
/// bugs, birds, smoke).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AmbientEffect {
    /// `AmbientEffectNType`.
    pub kind: u32,
    /// `AmbientEffectNName`: the effect template's name hash; 0 for none.
    pub template: u32,
    /// `AmbientEffectNRadius`, `...Height`, `...Variance`.
    pub radius: f32,
    pub height: f32,
    pub variance: f32,
}

/// A value a script sets on the light ([`Atmosphere::edited`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditValue {
    /// `SetValue(name, x)`.
    Float(f32),
    /// `SetColorValue(name, r, g, b, a)`, as the word the game packs.
    Colour(u32),
}

impl EditValue {
    /// The word `SetColorValue(name, r, g, b, a)` stores: red in the low
    /// byte, then green, blue and alpha (from the 360 code, 0x82318FA0).
    pub fn colour(r: u32, g: u32, b: u32, a: u32) -> Self {
        Self::Colour((a & 0xff) << 24 | (b & 0xff) << 16 | (g & 0xff) << 8 | (r & 0xff))
    }
}

/// What a script does to the light with one `Graphics.Atmosphere.Begin`
/// .. `End`: its values, then how it eases in and back out.
///
/// From the 360 code: `Begin` (0x82319248) copies the light now into a
/// scratch record and `SetValue`/`SetColorValue` (0x82318E40,
/// 0x82318FA0) write the scratch record's fields by the name's hash.
/// `End` (0x82319288) eases the light to the scratch record over its
/// argument (`fInterpolateTime`, none at all when there is none), and
/// when it has got there (0x8224D1B8), a `fTimeRestore` of zero or more
/// eases it back to the region's own record over that many seconds; the
/// default, -1 (0x82DE896C), stays.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptAtmosphere {
    pub edits: Vec<(String, EditValue)>,
    /// Seconds easing in (`End`'s argument).
    pub interpolate: f32,
    /// Seconds easing back (`fTimeRestore`), if it does.
    pub restore: Option<f32>,
}

/// Which way the sun stands at `LightTime` 0 to 0.5 (morning), at the
/// horizon: the code's light angle, -150 degrees, turned half a circle
/// (from the 360 code, 0x821B5608 and 0x821B4EE0: `(cos a, 0, sin a)`
/// for the angle `a`, plus 3.141 before noon). It lands 30 degrees from
/// `+x` towards `+z`, where footage of the boat ride had put it.
pub const SUN_SETS: Vec3 = Vec3::new(0.866_025_4, 0.0, 0.5);

/// The light angle the game's code starts with (degrees, 0x821B4C08,
/// constant at 0x820F8E24). No record holds one and no script calls
/// `Graphics.Atmosphere.SetLightAngle`, so it is the angle throughout.
const LIGHT_ANGLE: f32 = -150.0;

/// The game's own pi where it turns `LightTime` into the sun's place
/// (0x821B5608, constant at 0x820F8C7C).
#[allow(clippy::approx_constant)]
const HALF_TURN: f32 = 3.141;

/// The unit way towards the sun at `LightTime` `t`, as the game's code
/// reckons it (from the 360 code, 0x821B5608 calling 0x821B4EE0): its
/// angle from overhead is `|t - 0.5|` half turns, its compass angle
/// [`LIGHT_ANGLE`] in degrees (times 0.01745), plus a half turn before
/// noon; the way is `(sin z cos a, cos z, sin z sin a)`.
fn towards_sun(t: f32) -> Vec3 {
    let z = (t - 0.5).abs() * HALF_TURN;
    let mut a = LIGHT_ANGLE * 0.017_45;
    if t < 0.5 {
        a += HALF_TURN;
    }
    Vec3::new(z.sin() * a.cos(), z.cos(), z.sin() * a.sin())
}

/// How much of the night's monochrome ramp (its weight, 0.36 there) shows
/// the searchlights' beams in full; below it they fade out (inferred).
const BEAMS_FULL_RAMP: f32 = 0.3;

/// [`ToneMap::average_power`] for the game's own luminance average.
const GAME_AVERAGE: f32 = -1.0;

/// The template database id of the `Atmosphere` template, whose one
/// record is the outdoor `Default`.
pub const ATMOSPHERE_TEMPLATE: u32 = 0x9000_00cf;

impl Atmosphere {
    /// The record whose `Name` field is `name` (`Default` outdoors), from
    /// the template database `db`: of those, the [`ATMOSPHERE_TEMPLATE`]'s,
    /// else the first.
    pub fn read(db: &Layer<'_>, name: &str) -> Option<Self> {
        let c = db.component("AtmosphereBase")?;
        let field = |rec: &[u8], field: &str| -> Option<u32> {
            let f = c.fields.iter().find(|f| f.name_hash == name_hash(field))?;
            let at = usize::from(f.offset);
            rec.get(at..at + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let records = c.records()?;
        let named: Vec<&(u32, &[u8])> = records
            .iter()
            .filter(|(_, r)| field(r, "Name") == Some(name_hash(name)))
            .collect();
        let (_, rec) = named
            .iter()
            .find(|(id, _)| *id == ATMOSPHERE_TEMPLATE)
            .or(named.first())?;
        Some(Self::from_record(c, rec))
    }

    /// The settings of one `AtmosphereBase` record `rec` of component `c`.
    pub fn from_record(c: &Component<'_>, rec: &[u8]) -> Self {
        let field = |field: &str| -> Option<u32> {
            let f = c.fields.iter().find(|f| f.name_hash == name_hash(field))?;
            let at = usize::from(f.offset);
            rec.get(at..at + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let float = |name: &str| field(name).map(f32::from_bits);
        // `M2_ATMO_DUMP=on` logs the record's monochrome ramp words by
        // name, then every field's raw word by name hash, to find the
        // ramp's other stops and whatever sets its blend.
        if env_is("M2_ATMO_DUMP", "on") {
            let mut found = Vec::new();
            for g in 0..3 {
                for s in [
                    "Color0",
                    "Color1",
                    "Color2",
                    "Color3",
                    "Color4",
                    "Blend",
                    "Amount",
                    "Intensity",
                    "Position",
                    "Enable",
                    "Enabled",
                    "Type",
                    "Mode",
                ] {
                    let n = format!("Gradient{g}_{s}");
                    if let Some(v) = field(&n) {
                        found.push(format!("{n}={v:08x}"));
                    }
                }
            }
            let raw: Vec<String> = c
                .fields
                .iter()
                .filter_map(|f| {
                    let at = usize::from(f.offset);
                    let b = rec.get(at..at + 4)?;
                    let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                    Some(format!("{:08x}:{v:08x}", f.name_hash))
                })
                .collect();
            eprintln!(
                "atmosphere dump: name {:08x} {} | {}",
                field("Name").unwrap_or(0),
                found.join(" "),
                raw.join(" ")
            );
        }
        let colour = |name: &str| {
            let v = field(name)?;
            let scale = float(&format!("{name}Multiplier")).unwrap_or(1.0);
            let [r, g, b, _] = channels(v, Lit::Light);
            Some(Vec3::new(r, g, b) * scale)
        };
        let mut ambient_cube = [Vec3::splat(0.2); 6];
        for (i, face) in ambient_cube.iter_mut().enumerate() {
            if let Some(c) = colour(&format!("AmbientCube{i}")) {
                *face = c;
            }
        }
        let mut a = Self {
            ambient_cube,
            light_intensity: float("LightIntensity").unwrap_or(1.0),
            rim: colour("RimColor").unwrap_or(Vec3::ZERO),
            rim_threshold: field("RimColor").map_or(0.0, |v| channels(v, Lit::Light)[3]),
            multipliers: std::array::from_fn(|i| {
                let name = if i < 6 {
                    format!("AmbientCube{i}Multiplier")
                } else {
                    "RimColorMultiplier".to_owned()
                };
                float(&name).unwrap_or(1.0)
            }),
            inscattering: float("ScatterInscatteringMultiplier").unwrap_or(0.0),
            extinction: float("ScatterExtinctionMultiplier").unwrap_or(0.0),
            mie: float("ScatterBetaMieMultiplier").unwrap_or(0.0),
            ray: float("ScatterBetaRayMultiplier").unwrap_or(0.0),
            turbidity: float("ScatterTurbinity").unwrap_or(0.0),
            hg_g: float("ScatterHgG").unwrap_or(0.0),
            haze_layers: (|| {
                Some([
                    float("AtmosphereForce")?,
                    float("AtmosphereLimit")?,
                    float("HazeForce")?,
                    float("HazeLimit")?,
                ])
            })(),
            cloud_darkness: float("DarknessK").unwrap_or(0.0),
            cloud_thickness: float("Thickness").unwrap_or(0.0),
            cloud_phase: ["PhaseK", "PhaseScale"].map(|n| float(n).unwrap_or(0.0)),
            cloud_light_blend: float("LightBlend").unwrap_or(0.0),
            tone: Vec3::new(
                float("Tone_R").unwrap_or(1.0),
                float("Tone_G").unwrap_or(1.0),
                float("Tone_B").unwrap_or(1.0),
            ),
            bloom: [
                "BloomAmount",
                "BloomMultiplier",
                "BloomThreshold",
                "BloomBlurRadius",
            ]
            .map(|n| float(n).unwrap_or(0.0)),
            light_time: ["LightTime", "LightTimeSpeed"].map(|n| float(n).unwrap_or(0.0)),
            coverage: float("Coverage").unwrap_or(0.0),
            cloud_shape: float("Shape").unwrap_or(1.0),
            cloud_layers: [
                "Layer1_Scale",
                "Layer2_Scale",
                "Layer3_Scale",
                "Layer4_Scale",
            ]
            .map(|n| float(n).unwrap_or(0.0)),
            cloud_scroll: ["Scroll_U", "Scroll_V"].map(|n| float(n).unwrap_or(0.0)),
            cloud_opacity_src: [
                float("OpacitySrcMin").unwrap_or(0.0),
                float("OpacitySrcMax").unwrap_or(1.0),
            ],
            cloud_opacity_dst: [
                float("OpacityDstMin").unwrap_or(0.0),
                float("OpacityDstMax").unwrap_or(1.0),
            ],
            light_color: Vec3::new(
                float("LightMultiplier_X").unwrap_or(1.0),
                float("LightMultiplier_Y").unwrap_or(1.0),
                float("LightMultiplier_Z").unwrap_or(1.0),
            ),
            sun_emissive: Vec3::new(
                float("SunEmissiveColor_X").unwrap_or(0.0),
                float("SunEmissiveColor_Y").unwrap_or(0.0),
                float("SunEmissiveColor_Z").unwrap_or(0.0),
            ),
            interpolate_time: float("InterpolateTime").unwrap_or(0.0),
            // Every record's ramp is taken, as the game's composite shader
            // always blends the frame towards its monochrome map. Earlier
            // rounds took the night's alone, since by day it reddened and
            // darkened the town; that was with the frame exposed half as
            // bright as the game's. With the game's luminance average and
            // contrast the day ramp brings saturation from S .35-.63 to
            // .25-.47 against PC footage's .28-.45 at five spots (round
            // grade01). That its alpha byte is the blend is inferred.
            // `M2_MONO=night` takes the night's ramp alone, `=off` none.
            monochrome: field("Gradient0_Color2")
                .filter(|_| match std::env::var("M2_MONO").as_deref() {
                    Ok("off") => false,
                    Ok("night") => field("Name") == Some(name_hash("night")),
                    _ => true,
                })
                .map(|v| Vec4::from_array(channels(v, Lit::Post))),
            ambient: std::array::from_fn(|i| AmbientEffect {
                kind: field(&format!("AmbientEffect{i}Type")).unwrap_or(0),
                template: field(&format!("AmbientEffect{i}Name")).unwrap_or(0),
                radius: float(&format!("AmbientEffect{i}Radius")).unwrap_or(0.0),
                height: float(&format!("AmbientEffect{i}Height")).unwrap_or(0.0),
                variance: float(&format!("AmbientEffect{i}Variance")).unwrap_or(0.0),
            }),
            screen: ScreenEffect {
                speed: float("ScreenEffect0Speed").unwrap_or(0.0),
                density: float("ScreenEffect0Density").unwrap_or(0.0),
                dir: [
                    float("ScreenEffect0DirX").unwrap_or(0.0),
                    float("ScreenEffect0DirY").unwrap_or(0.0),
                ],
                texture: field("ScreenEffect0Texture").unwrap_or(0),
                colour: field("ScreenEffect0Color").unwrap_or(0),
                kind: field("ScreenEffect0Type").unwrap_or(0),
            },
            ambient_color: field("AmbientColor").unwrap_or(0),
            ambient_color_multiplier: float("AmbientColorMultiplier").unwrap_or(1.0),
            gradient1_color1: field("Gradient1_Color1"),
            priority: field("Priority").map_or(0, |v| v as i32),
            gradients: (|| {
                let mut g = [[0u32; 4]; 5];
                for (i, seg) in g.iter_mut().enumerate() {
                    for (j, part) in ["Index1", "Index2", "Color1", "Color2"].iter().enumerate() {
                        seg[j] = field(&format!("Gradient{i}_{part}"))?;
                    }
                }
                Some(g)
            })(),
            ramp: None,
            night: if field("Name") == Some(name_hash("night")) {
                1.0
            } else {
                0.0
            },
            tone_map: (|| {
                let f = |names: &[&str]| names.iter().find_map(|n| float(n));
                Some(ToneMap {
                    target: f(&["BloomTargetLuminance"])?,
                    retention: f(&["BloomAdaptiveLuminancePercent"])?,
                    speed: f(&["BloomAdaptiveLuminanceScale"])?,
                    min: f(&["BloomAdaptiveLuminanceMin", "AdaptiveLuminanceMin"])?,
                    max: f(&["BloomAdaptiveLuminanceMax", "AdaptiveLuminanceMax"])?,
                    min_key: f(&[
                        "BloomAdaptiveLuminanceMinKeyScale",
                        "AdaptiveLuminanceMinKeyScale",
                        "BloomMinKeyScale",
                        "MinKeyScale",
                    ])?,
                    max_key: f(&[
                        "BloomAdaptiveLuminanceMaxKeyScale",
                        "AdaptiveLuminanceMaxKeyScale",
                        "BloomMaxKeyScale",
                        "MaxKeyScale",
                    ])?,
                    contrast_limit: f(&["BloomContastLimit", "BloomContrastLimit"])?,
                    contrast: f(&["BloomContastMultiplier", "BloomContrastMultiplier"])?,
                    // The game's own average (its luminance shaders, see
                    // [`ToneMap::average_power`]). `M2_LUMINANCE=log`: the
                    // plain geometric mean; a number raises the plain mean
                    // of luminance^0.4 to it (`=1` the earlier default);
                    // `=packed` adapts to the mean of the codec's packed
                    // values (PC round E).
                    log_average: env_is("M2_LUMINANCE", "log"),
                    average_power: match std::env::var("M2_LUMINANCE").as_deref() {
                        Ok("packed") => 0.0,
                        Ok(v) => v.parse().unwrap_or(GAME_AVERAGE),
                        Err(_) => GAME_AVERAGE,
                    },
                })
            })(),
            water_ramp: {
                let stop = |name: &str| {
                    let v = field(name)?;
                    let [r, g, b, a] = channels(v, Lit::Post);
                    Some(Vec4::new(
                        srgb_to_linear(r),
                        srgb_to_linear(g),
                        srgb_to_linear(b),
                        a,
                    ))
                };
                (|| {
                    Some([
                        stop("Water0_Color1")?,
                        stop("Water0_Color2")?,
                        stop("Water1_Color2")?,
                        stop("Water2_Color2")?,
                    ])
                })()
            },
        };
        a.ramp = a.gradients.as_ref().map(build_ramp);
        a
    }

    /// Settings `t` of the way from `self` to `to` (0 is `self`).
    pub fn lerp(&self, to: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let f = |a: f32, b: f32| a + (b - a) * t;
        let v = |a: Vec3, b: Vec3| a.lerp(b, t);
        Self {
            ambient_cube: std::array::from_fn(|i| v(self.ambient_cube[i], to.ambient_cube[i])),
            light_intensity: f(self.light_intensity, to.light_intensity),
            rim: v(self.rim, to.rim),
            rim_threshold: f(self.rim_threshold, to.rim_threshold),
            multipliers: std::array::from_fn(|i| f(self.multipliers[i], to.multipliers[i])),
            inscattering: f(self.inscattering, to.inscattering),
            extinction: f(self.extinction, to.extinction),
            mie: f(self.mie, to.mie),
            ray: f(self.ray, to.ray),
            turbidity: f(self.turbidity, to.turbidity),
            hg_g: f(self.hg_g, to.hg_g),
            haze_layers: match (self.haze_layers, to.haze_layers) {
                (Some(a), Some(b)) => Some(std::array::from_fn(|i| f(a[i], b[i]))),
                (_, b) => b,
            },
            tone: v(self.tone, to.tone),
            cloud_darkness: f(self.cloud_darkness, to.cloud_darkness),
            cloud_thickness: f(self.cloud_thickness, to.cloud_thickness),
            cloud_phase: std::array::from_fn(|i| f(self.cloud_phase[i], to.cloud_phase[i])),
            cloud_light_blend: f(self.cloud_light_blend, to.cloud_light_blend),
            bloom: std::array::from_fn(|i| f(self.bloom[i], to.bloom[i])),
            light_time: std::array::from_fn(|i| f(self.light_time[i], to.light_time[i])),
            coverage: f(self.coverage, to.coverage),
            cloud_shape: f(self.cloud_shape, to.cloud_shape),
            cloud_layers: std::array::from_fn(|i| f(self.cloud_layers[i], to.cloud_layers[i])),
            cloud_scroll: std::array::from_fn(|i| f(self.cloud_scroll[i], to.cloud_scroll[i])),
            cloud_opacity_src: std::array::from_fn(|i| {
                f(self.cloud_opacity_src[i], to.cloud_opacity_src[i])
            }),
            cloud_opacity_dst: std::array::from_fn(|i| {
                f(self.cloud_opacity_dst[i], to.cloud_opacity_dst[i])
            }),
            light_color: v(self.light_color, to.light_color),
            sun_emissive: v(self.sun_emissive, to.sun_emissive),
            interpolate_time: to.interpolate_time,
            tone_map: match (self.tone_map, to.tone_map) {
                (Some(a), Some(b)) => Some(ToneMap {
                    target: f(a.target, b.target),
                    min: f(a.min, b.min),
                    max: f(a.max, b.max),
                    min_key: f(a.min_key, b.min_key),
                    max_key: f(a.max_key, b.max_key),
                    retention: f(a.retention, b.retention),
                    speed: f(a.speed, b.speed),
                    contrast_limit: f(a.contrast_limit, b.contrast_limit),
                    contrast: f(a.contrast, b.contrast),
                    log_average: b.log_average,
                    average_power: b.average_power,
                }),
                (_, b) => b,
            },
            // A ramp fades in or out by its weight alone.
            monochrome: match (self.monochrome, to.monochrome) {
                (Some(a), Some(b)) => Some(a.lerp(b, t)),
                (Some(a), None) => Some(a.lerp(a.truncate().extend(0.0), t)),
                (None, Some(b)) => Some(b.truncate().extend(0.0).lerp(b, t)),
                (None, None) => None,
            },
            night: f(self.night, to.night),
            // The game swaps them whole on a change ([`AmbientEffect`]).
            ambient: to.ambient,
            screen: self.screen.lerp(&to.screen, t),
            // From the 360 code (0x8224EB80): colour words come from the
            // target, not blended; the multiplier blends as a float.
            ambient_color: to.ambient_color,
            ambient_color_multiplier: f(self.ambient_color_multiplier, to.ambient_color_multiplier),
            gradient1_color1: to.gradient1_color1,
            priority: to.priority,
            gradients: to.gradients,
            ramp: match (&self.ramp, &to.ramp) {
                (Some(a), Some(b)) => Some(blend_ramps(a, b, t)),
                (a, b) => b.or(*a),
            },
            water_ramp: match (self.water_ramp, to.water_ramp) {
                (Some(a), Some(b)) => Some(std::array::from_fn(|i| a[i].lerp(b[i], t))),
                (_, b) => b,
            },
        }
    }

    /// These settings with a script's values over them
    /// (`Graphics.Atmosphere.SetValue` and `SetColorValue` between `Begin`
    /// and `End`), by the names the scripts give (`fLightIntensity`,
    /// `uiAmbientCube0`: a record field's name behind a type prefix, `f`
    /// or `ui`). A colour is the word the game packs from its four numbers
    /// ([`EditValue::colour`]), read as the record's own colour and
    /// scaled by the record's multiplier. Also returns the names that set
    /// nothing here (fields the alpha doesn't draw, such as
    /// `uiAmbientColor`).
    /// A plain light where no record is read: grey ambient, every
    /// multiplier 1, nothing optional (no haze layers, tone map, ramps).
    /// For tools and tests of what the scripts do to the light.
    pub fn neutral() -> Self {
        Self {
            ambient_cube: [Vec3::splat(0.2); 6],
            light_intensity: 1.0,
            rim: Vec3::ZERO,
            rim_threshold: 0.0,
            multipliers: [1.0; 7],
            inscattering: 0.0,
            extinction: 0.0,
            mie: 0.0,
            ray: 0.0,
            turbidity: 0.0,
            hg_g: 0.0,
            haze_layers: None,
            tone: Vec3::ONE,
            cloud_darkness: 0.0,
            cloud_thickness: 0.0,
            cloud_phase: [0.0; 2],
            cloud_light_blend: 0.0,
            bloom: [0.0; 4],
            light_time: [0.0; 2],
            coverage: 0.0,
            cloud_shape: 1.0,
            cloud_layers: [1.0; 4],
            cloud_scroll: [0.0; 2],
            cloud_opacity_src: [0.0, 1.0],
            cloud_opacity_dst: [0.0, 1.0],
            light_color: Vec3::ONE,
            sun_emissive: Vec3::ZERO,
            interpolate_time: 0.0,
            water_ramp: None,
            tone_map: None,
            monochrome: None,
            night: 0.0,
            ambient: [AmbientEffect::default(); 5],
            screen: ScreenEffect::default(),
            ambient_color: 0,
            ambient_color_multiplier: 1.0,
            gradient1_color1: None,
            priority: 0,
            gradients: None,
            ramp: None,
        }
    }

    /// The float field `name` names, as `GetValue` reads it back (the
    /// names [`edited`](Self::edited) sets; `fBloomContastLimit`); `None`
    /// for a name it doesn't hold here.
    pub fn value(&self, name: &str) -> Option<f32> {
        let field = name
            .strip_prefix('f')
            .or_else(|| name.strip_prefix('i'))
            .unwrap_or(name);
        let pick = |names: [&str; 4], values: [f32; 4]| {
            names.iter().position(|n| *n == field).map(|i| values[i])
        };
        match field {
            "LightIntensity" => Some(self.light_intensity),
            "AmbientColorMultiplier" => Some(self.ambient_color_multiplier),
            "Priority" => Some(self.priority as f32),
            "InterpolateTime" => Some(self.interpolate_time),
            "AtmosphereForce" | "AtmosphereLimit" | "HazeForce" | "HazeLimit" => pick(
                [
                    "AtmosphereForce",
                    "AtmosphereLimit",
                    "HazeForce",
                    "HazeLimit",
                ],
                self.haze_layers?,
            ),
            "BloomAmount" | "BloomMultiplier" | "BloomThreshold" | "BloomBlurRadius" => pick(
                [
                    "BloomAmount",
                    "BloomMultiplier",
                    "BloomThreshold",
                    "BloomBlurRadius",
                ],
                self.bloom,
            ),
            _ => {
                let t = self.tone_map.as_ref()?;
                match field {
                    "BloomTargetLuminance" => Some(t.target),
                    "BloomAdaptiveLuminancePercent" => Some(t.retention),
                    "BloomAdaptiveLuminanceScale" => Some(t.speed),
                    "BloomContastLimit" => Some(t.contrast_limit),
                    "BloomContastMultiplier" => Some(t.contrast),
                    _ => None,
                }
            }
        }
    }

    pub fn edited(&self, edits: &[(String, EditValue)]) -> (Self, Vec<String>) {
        let mut a = *self;
        let mut unused = Vec::new();
        for (name, value) in edits {
            let field = name
                .strip_prefix("ui")
                .or_else(|| name.strip_prefix('f'))
                .or_else(|| name.strip_prefix('i'))
                .unwrap_or(name);
            let set = match (*value, field) {
                (EditValue::Colour(w), "AmbientColor") => {
                    a.ambient_color = w;
                    true
                }
                (EditValue::Colour(w), "Gradient1_Color1") => {
                    a.gradient1_color1 = Some(w);
                    if let Some(g) = &mut a.gradients {
                        g[1][2] = w;
                    }
                    true
                }
                // `SetIntValue` comes as a number too.
                (EditValue::Float(v), "Priority") => {
                    a.priority = v as i32;
                    true
                }
                (EditValue::Float(v), "AmbientColorMultiplier") => {
                    a.ambient_color_multiplier = v;
                    true
                }
                (EditValue::Colour(w), f) if f.starts_with("AmbientCube") => {
                    match f["AmbientCube".len()..].parse::<usize>() {
                        Ok(i) if i < 6 => {
                            let [r, g, b, _] = channels(w, Lit::Light);
                            a.ambient_cube[i] = Vec3::new(r, g, b) * a.multipliers[i];
                            true
                        }
                        _ => false,
                    }
                }
                (EditValue::Colour(w), "RimColor") => {
                    let [r, g, b, alpha] = channels(w, Lit::Light);
                    a.rim = Vec3::new(r, g, b) * a.multipliers[6];
                    a.rim_threshold = alpha;
                    true
                }
                (EditValue::Colour(w), "Gradient0_Color2") => {
                    if let Some(g) = &mut a.gradients {
                        g[0][3] = w;
                    }
                    a.monochrome = Some(Vec4::from_array(channels(w, Lit::Post)));
                    true
                }
                (EditValue::Float(v), f) => match f {
                    "LightIntensity" => {
                        a.light_intensity = v;
                        true
                    }
                    "InterpolateTime" => {
                        a.interpolate_time = v;
                        true
                    }
                    "AtmosphereForce" | "AtmosphereLimit" | "HazeForce" | "HazeLimit" => {
                        let i = [
                            "AtmosphereForce",
                            "AtmosphereLimit",
                            "HazeForce",
                            "HazeLimit",
                        ]
                        .iter()
                        .position(|n| *n == f)
                        .unwrap_or(0);
                        match &mut a.haze_layers {
                            Some(h) => {
                                h[i] = v;
                                true
                            }
                            None => false,
                        }
                    }
                    "BloomAmount" | "BloomMultiplier" | "BloomThreshold" | "BloomBlurRadius" => {
                        let i = [
                            "BloomAmount",
                            "BloomMultiplier",
                            "BloomThreshold",
                            "BloomBlurRadius",
                        ]
                        .iter()
                        .position(|n| *n == f)
                        .unwrap_or(0);
                        a.bloom[i] = v;
                        true
                    }
                    _ => match &mut a.tone_map {
                        Some(t) => {
                            let slot = match f {
                                "BloomTargetLuminance" => Some(&mut t.target),
                                "BloomAdaptiveLuminancePercent" => Some(&mut t.retention),
                                // The record's own field feeds the same
                                // value (adaptiveParams' scale, 0x821BD348).
                                "BloomAdaptiveLuminanceScale" => Some(&mut t.speed),
                                "BloomContastLimit" => Some(&mut t.contrast_limit),
                                "BloomContastMultiplier" => Some(&mut t.contrast),
                                _ => None,
                            };
                            slot.map(|s| *s = v).is_some()
                        }
                        None => false,
                    },
                },
                _ => false,
            };
            if !set {
                unused.push(name.clone());
            }
        }
        // The ramp is built again from the segments (0x8224E500).
        if a.gradients.is_some() {
            a.ramp = a.gradients.as_ref().map(build_ramp);
        }
        (a, unused)
    }

    /// The way the sunlight travels at this `LightTime` ([`towards_sun`]
    /// turned round): the sun reaches the horizon at 0 and 1.
    pub fn sun_direction(&self) -> Vec3 {
        -towards_sun(self.light_time[0])
    }

    /// The sun disc's colour (display values): `SunEmissiveColor` times
    /// the sunlight ([`Atmosphere::sun_light`]) times 32, which the code
    /// puts in the disc's material as its emissive colour each frame
    /// (from the 360 code, 0x821CDCA0, constant at 0x820F8BE8) and the
    /// disc's pixel shader draws flat (the install's shader 484).
    pub fn sun_disc(&self) -> Vec3 {
        (self.sun_emissive * self.sun_light() * 32.0).max(Vec3::ZERO)
    }

    /// The way the sun's shadows are cast: the game reckons a second sun
    /// at `0.8 LightTime + 0.1`, never lower than a tenth of a half turn
    /// (18 degrees), and hands its way to the shadow maps (from the 360
    /// code: 0x821B5608 into the light state's +0x20, which 0x821B67F8
    /// passes to 0x821C0150).
    pub fn shadow_direction(&self) -> Vec3 {
        -towards_sun(self.light_time[0] * 0.8 + 0.1)
    }

    /// Puts the ambient cube, sunlight strength, rim light, haze, bloom,
    /// grade and cloud settings into `lighting` (not the cloud noise
    /// texture, which the world loads, nor how far the clouds have slid,
    /// which [`AtmosphereMix::apply`] adds).
    pub fn apply(&self, lighting: &mut Lighting) {
        let decode = |c: Vec3| c.max(Vec3::ZERO).powf(GAMMA);
        lighting.ambient_cube = self.ambient_cube.map(decode);
        lighting.rim_color = decode(self.rim);
        lighting.rim_threshold = self.rim_threshold;
        lighting.sun_direction = self.sun_direction();
        lighting.shadow_direction = Some(self.shadow_direction());
        lighting.sun_disc = self.sun_disc();
        // `M2_LIGHTING=linear` sums the light in linear light, with the
        // sun's colour taken as linear, as before, for comparison.
        lighting.gamma_light = gamma_light();
        // The sun's colour as the game's code reckons it (from the 360
        // code, 0x821B5000): `LightMultiplier` times `LightIntensity`
        // times what the air leaves of sunlight at the sun's height. The
        // shaders take it as it is, a display value.
        let sun = self.sun_light();
        lighting.sun_color = if lighting.gamma_light {
            decode(sun)
        } else {
            sun
        };
        lighting.haze = self.haze();
        lighting.clouds.tone = self.tone;
        // The game's haze shaders take the sun's colour, which holds
        // `LightIntensity` (above); every record has haze layers. Without
        // them (no record), the older haze is dimmed by it as before.
        if lighting.haze.layers.is_none() {
            let li = self.light_intensity.max(0.0);
            // `M2_SKY_LI=linear` dims the haze by the intensity itself
            // rather than its decoded value (0.3 rather than 0.07 at
            // Guanare), to test the town's dark sky.
            let sky = if lighting.gamma_light && !env_is("M2_SKY_LI", "linear") {
                li.powf(GAMMA)
            } else {
                li
            };
            lighting.haze.inscattering *= sky;
            // The clouds take the sun's light as the game's do (from the
            // same constant as surfaces), but `M2_CLOUD_LI=on` dims them
            // with the haze: so dimmed, the town's sky overhead was near
            // black against the footage's pale cream (PC round V).
            if env_is("M2_CLOUD_LI", "on") {
                lighting.clouds.tone *= sky;
            }
        }
        // `BloomAmount` alone: the record blend hands the post pass the
        // amount (its `imageParams.x`), the radius and the tone settings,
        // and never `BloomMultiplier` or `BloomThreshold`, which the
        // scripts' setters for them only store (from the 360 code: 0x8224C398,
        // 0x821BD348, `Graphics.Bloom.SetMultiplier`/`SetThreshold`). The
        // fitted bright pass still uses the threshold.
        lighting.bloom = self.bloom[0];
        lighting.bloom_radius = self.bloom[3];
        lighting.bloom_threshold = self.bloom[2];
        // The clouds' own fields (from the 360 code: 0x8224C060 hands them
        // to the sky, one for one). `M2_CLOUDS=off` leaves the sky to the
        // haze alone.
        let clouds = &mut lighting.clouds;
        clouds.coverage = if env_is("M2_CLOUDS", "off") {
            0.0
        } else {
            self.coverage
        };
        clouds.shape = self.cloud_shape;
        clouds.weights = self.cloud_layers;
        clouds.thickness = self.cloud_thickness;
        clouds.darkness_k = self.cloud_darkness;
        clouds.phase = self.cloud_phase;
        clouds.light_blend = self.cloud_light_blend;
        clouds.opacity_src = self.cloud_opacity_src;
        clouds.opacity_dst = self.cloud_opacity_dst;
        lighting.water_ramp = self.water_ramp;
        lighting.tone_map = self.tone_map;
        // The post shader blends towards the monochrome ramp (see
        // `from_record`).
        lighting.monochrome = self.monochrome;
        lighting.monochrome_ramp = self.ramp;
        // The searchlights shine in the night record's air only: PC footage
        // shows their beams from dusk through the night and none by day, so
        // they follow how far the night's ramp has come in (inferred; the
        // game's own switch is probably the mission's lights).
        // `M2_ATMO_DUMP=on` also logs the tone map's and light's numbers
        // each time they change.
        if env_is("M2_ATMO_DUMP", "on") {
            static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
            let line = format!(
                "atmosphere light {:?} li {:.3} tone {:?} cube {:?} tone_map {:?}",
                self.light_color, self.light_intensity, self.tone, self.ambient_cube, self.tone_map
            );
            if let Ok(mut last) = LAST.lock()
                && *last != line
            {
                eprintln!("{line}");
                *last = line;
            }
        }
        lighting.beam_gain = self.monochrome.map_or(0.0, |m| {
            (m.w * self.night / BEAMS_FULL_RAMP).clamp(0.0, 1.0)
        });
    }

    /// The haze these settings describe: the game's Rayleigh and Mie
    /// scattering ([`RAYLEIGH`], [`MIE`]) times `ScatterBetaRayMultiplier`
    /// and `ScatterBetaMieMultiplier`, as its code hands them to the
    /// shaders (from the 360 code, 0x821B51F0 and 0x821B5728).
    /// [`HAZE_DENSITY`] applies only to the older haze without layers.
    pub fn haze(&self) -> Haze {
        if self.inscattering <= 0.0 {
            return Haze::default();
        }
        Haze {
            rayleigh: RAYLEIGH * self.ray,
            // `M2_MIE=<x>` scales the haze's Mie scattering alone, to test
            // the sunset's glow about the sun (PC round Q: ours has none).
            mie: MIE
                * self.mie
                * std::env::var("M2_MIE")
                    .ok()
                    .and_then(|v| v.parse::<f32>().ok())
                    .unwrap_or(1.0),
            g: self.hg_g,
            inscattering: self.inscattering,
            extinction: self.extinction,
            density: HAZE_DENSITY,
            // `M2_HAZE=old` keeps the earlier haze, thinning exponentially
            // over the scale heights, its density fitted.
            layers: self
                .haze_layers
                .filter(|_| !env_is("M2_HAZE", "old"))
                .map(|[f1, l1, f2, l2]| [f1, recip(l1), f2, recip(l2)]),
            ..Haze::default()
        }
    }
}

/// A line region with atmospheres of its own (`rgn_atmo_carmonaisland`):
/// where the player is inside its outline, its chosen record is the light.
#[derive(Clone, Debug, PartialEq)]
pub struct AtmosphereRegion {
    pub entity: u32,
    pub name: String,
    /// Corners on the ground, world `(x, z)`.
    pub outline: Vec<Vec2>,
    /// Square metres inside the outline: where regions overlap, the
    /// smallest is taken (inferred: it is the most particular).
    pub area: f32,
    /// Its records by `Name` hash; [`default_setting`](Self::default_setting)
    /// is the one shown until a script picks another.
    pub settings: Vec<(u32, Atmosphere)>,
}

impl AtmosphereRegion {
    /// A region of `settings` whose outline is `outline`.
    pub fn new(
        entity: u32,
        name: String,
        outline: Vec<Vec2>,
        settings: Vec<(u32, Atmosphere)>,
    ) -> Self {
        let n = outline.len();
        let area = (0..n)
            .map(|i| outline[i].perp_dot(outline[(i + 1) % n]))
            .sum::<f32>()
            .abs()
            * 0.5;
        Self {
            entity,
            name,
            outline,
            area,
            settings,
        }
    }

    /// Whether the column over `(x, z)` is inside.
    pub fn contains(&self, x: f32, z: f32) -> bool {
        let mut inside = false;
        let n = self.outline.len();
        for i in 0..n {
            let (a, b) = (self.outline[i], self.outline[(i + n - 1) % n]);
            if (a.y > z) != (b.y > z) && x < (b.x - a.x) * (z - a.y) / (b.y - a.y) + a.x {
                inside = !inside;
            }
        }
        inside
    }

    /// The record named `Default`, else the first.
    pub fn default_setting(&self) -> usize {
        let default = name_hash("Default");
        self.settings
            .iter()
            .position(|(n, _)| *n == default)
            .unwrap_or(0)
    }
}

/// Reads the regions of a layer with `AtmosphereBase` and `LineRegion`
/// components: each region entity, its records and the shape its
/// `LineRegion` names (outlines are read by `shape`, from the shape's
/// hash, in the entity's own space).
pub fn read_regions(
    layer: &Layer<'_>,
    mut shape: impl FnMut(u32) -> Option<Vec<[f32; 2]>>,
) -> Vec<AtmosphereRegion> {
    let Some(c) = layer.component("AtmosphereBase") else {
        return Vec::new();
    };
    let Some(records) = c.records() else {
        return Vec::new();
    };
    let name_field = c.fields.iter().find(|f| f.name_hash == name_hash("Name"));
    let mut settings: HashMap<u32, Vec<(u32, Atmosphere)>> = HashMap::new();
    // The 360 lists the regions in layer order (0x8224D320).
    let mut order: Vec<u32> = Vec::new();
    for (entity, rec) in records {
        if !settings.contains_key(&entity) {
            order.push(entity);
        }
        let name = name_field
            .and_then(|f| rec.get(usize::from(f.offset)..usize::from(f.offset) + 4))
            .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        settings
            .entry(entity)
            .or_default()
            .push((name, Atmosphere::from_record(c, rec)));
    }
    let lines = layer.hashes("LineRegion");
    let placements = layer.placements();
    let names = layer.names();
    let mut out: Vec<AtmosphereRegion> = settings
        .into_iter()
        .filter_map(|(entity, settings)| {
            let p = placements.get(&entity)?;
            let corners = shape(*lines.get(&entity)?)?;
            let at = Vec3::from(p.position);
            let [x, y, z, w] = p.rotation;
            let q = m2_math::glam::Quat::from_xyzw(x, y, z, w).normalize();
            let outline = corners
                .iter()
                .map(|&[cx, cz]| {
                    let v = at + q * Vec3::new(cx, 0.0, cz);
                    Vec2::new(v.x, v.z)
                })
                .collect();
            let name = names.get(&entity).copied().unwrap_or("").to_owned();
            Some(AtmosphereRegion::new(entity, name, outline, settings))
        })
        .collect();
    out.sort_by_key(|r| order.iter().position(|&e| e == r.entity));
    out
}

/// The light the player is in as it changes: the record of the region
/// they stand in (the island's default outside them all), eased into
/// over the new record's `InterpolateTime`.
#[derive(Clone, Debug, Default)]
pub struct AtmosphereMix {
    /// Changes happen at once rather than easing in (the scripts'
    /// `EnableImmediatelyChangeMode`, on while a mission loads).
    pub immediate: bool,
    /// Records scripts chose, by region entity.
    chosen: HashMap<u32, u32>,
    /// The light eased from.
    from: Option<Atmosphere>,
    /// The light eased towards, and the (region, record) indices it is
    /// (`None` outside every region).
    to: Option<(Option<(usize, usize)>, Atmosphere)>,
    /// Seconds into the change, and its length.
    t: f32,
    length: f32,
    /// A script's light over the region's ([`ScriptAtmosphere`]).
    script: Option<ScriptLight>,
    /// Whether the player was in each region last frame, in list order.
    inside: Vec<bool>,
    /// The region whose light was chosen last (`None`: the "no region"
    /// light).
    picked: Option<usize>,
    /// How far the clouds have slid ([`Drift`]).
    drift: Drift,
}

/// A script's light as it eases in and back out: eased from, the script's,
/// seconds since `End`, and the script's times.
#[derive(Clone, Debug)]
struct ScriptLight {
    from: Atmosphere,
    to: Atmosphere,
    t: f32,
    interpolate: f32,
    restore: Option<f32>,
}

impl AtmosphereMix {
    /// Puts region `entity` (by its entity id, else its name) on its record
    /// named `setting`; false when there is no such region or record.
    pub fn choose(&mut self, regions: &[AtmosphereRegion], region: u32, setting: &str) -> bool {
        let wanted = name_hash(setting);
        match regions.iter().find(|r| r.entity == region) {
            Some(r) if r.settings.iter().any(|(n, _)| *n == wanted) => {
                self.chosen.insert(r.entity, wanted);
                true
            }
            _ => false,
        }
    }

    /// The region and record whose light is chosen, if any.
    pub fn over(&self, regions: &[AtmosphereRegion]) -> Option<(usize, usize)> {
        let i = self.picked.filter(|&i| i < regions.len())?;
        let r = &regions[i];
        let setting = self
            .chosen
            .get(&r.entity)
            .and_then(|n| r.settings.iter().position(|(s, _)| s == n))
            .unwrap_or_else(|| r.default_setting());
        Some((i, setting))
    }

    /// Which region's light the player at `at` is in, as the 360 picks it
    /// each frame (0x8243D0C8): a bit per region against last frame's,
    /// in list order; entering one picks it, whatever its size; leaving
    /// one picks again every region still holding the player, in order,
    /// so the last listed wins, and none the "no region" light.
    fn pick(&mut self, regions: &[AtmosphereRegion], at: Vec3) {
        if self.inside.len() != regions.len() {
            self.inside = vec![false; regions.len()];
            self.picked = None;
        }
        for i in 0..regions.len() {
            let now = regions[i].contains(at.x, at.z);
            let was = std::mem::replace(&mut self.inside[i], now);
            if now && !was {
                self.picked = Some(i);
            } else if was && !now {
                self.picked = (0..regions.len())
                    .rev()
                    .find(|&j| j != i && regions[j].contains(at.x, at.z));
            }
        }
    }

    /// Moves on by `dt` seconds with the player at `at`: when the region or
    /// its record changes, eases towards the new one. Returns the new
    /// region and record when they changed (for the log).
    pub fn update(
        &mut self,
        default: &Atmosphere,
        regions: &[AtmosphereRegion],
        at: Vec3,
        dt: f32,
    ) -> Option<Option<(usize, usize)>> {
        self.pick(regions, at);
        let key = self.over(regions);
        let target = key.map_or(*default, |(r, s)| regions[r].settings[s].1);
        self.t += dt;
        if let Some(s) = &mut self.script {
            s.t += dt;
            if s.restore.is_some_and(|r| s.t >= s.interpolate + r) {
                self.script = None;
            }
        }
        // The clouds slide at whatever speed holds now (0x821CD800).
        self.drift.step(self.current(default).cloud_scroll, dt);
        match &self.to {
            Some((k, _)) if *k == key => None,
            Some(_) => {
                // Choosing a setting (0x8224CD48) freezes the change
                // running at its blend, a script's light included: a
                // crossing ends the script's light.
                self.from = Some(self.current(default));
                self.script = None;
                self.length = if self.immediate {
                    0.0
                } else {
                    target.interpolate_time.max(0.0)
                };
                self.t = 0.0;
                self.to = Some((key, target));
                Some(key)
            }
            None => {
                // The first look: no easing in.
                self.from = None;
                self.to = Some((key, target));
                Some(key)
            }
        }
    }

    /// Puts the light now into `lighting` ([`Atmosphere::apply`]), and how
    /// far the clouds' layers have slid. Returns that light.
    pub fn apply(&self, default: &Atmosphere, lighting: &mut Lighting) -> Atmosphere {
        let now = self.current(default);
        now.apply(lighting);
        lighting.clouds.offsets = self.drift.offsets();
        now
    }

    /// Seconds into the latest change of region or record.
    pub fn since_change(&self) -> f32 {
        self.t
    }

    /// Puts a script's light over the region's ([`ScriptAtmosphere`]), as
    /// `End` (0x82319288) does: over a change still running only when that
    /// change's target has no higher `iPriority` than the script's light
    /// (`None`: kept off). A change cut short keeps easing from the light
    /// it was leaving, not the light now. Returns the names that set
    /// nothing here.
    pub fn script(
        &mut self,
        default: &Atmosphere,
        script: &ScriptAtmosphere,
    ) -> Option<Vec<String>> {
        let running = self.interpolating();
        // `Begin` (0x8224CF08) copies the light: settled, the target
        // whole; during a change, the blend with `iPriority` 0. (Taken here
        // at `End`, which the scripts call in the same breath.)
        let mut base = self.current(default);
        if running {
            base.priority = 0;
        }
        let (to, unused) = base.edited(&script.edits);
        if running && self.target(default).priority > to.priority {
            return None;
        }
        let from = match (&self.script, running) {
            (Some(s), true) if s.t < s.interpolate => s.from,
            (Some(s), true) => s.to,
            (None, true) => self.from.unwrap_or_else(|| self.region_light(default)),
            (_, false) => self.current(default),
        };
        self.script = Some(ScriptLight {
            from,
            to,
            t: 0.0,
            interpolate: script.interpolate.max(0.0),
            restore: script.restore.filter(|r| *r >= 0.0),
        });
        Some(unused)
    }

    /// The target of the change now: a script's light while it eases in,
    /// else the region's record.
    pub fn target(&self, default: &Atmosphere) -> Atmosphere {
        match &self.script {
            Some(s) if s.t < s.interpolate => s.to,
            _ => self.to.map_or(*default, |(_, a)| a),
        }
    }

    /// Whether the light is easing (`Graphics.Atmosphere.IsInterpolating`):
    /// between regions or records, or into a script's light. Inferred
    /// from the manager's "a change is running" flag (+0x18), which the
    /// 360 clears when a change is done.
    pub fn interpolating(&self) -> bool {
        let region = self.from.is_some() && self.t < self.length;
        let script = self.script.as_ref().is_some_and(|s| {
            s.t < s.interpolate || s.restore.is_some_and(|r| s.t < s.interpolate + r)
        });
        region || script
    }

    /// Whether a script's light is showing.
    pub fn scripted(&self) -> bool {
        self.script.is_some()
    }

    /// The light now.
    pub fn current(&self, default: &Atmosphere) -> Atmosphere {
        let region = self.region_light(default);
        let Some(s) = &self.script else {
            return region;
        };
        if s.t < s.interpolate {
            return s.from.lerp(&s.to, s.t / s.interpolate);
        }
        match s.restore {
            None => s.to,
            Some(r) if r > 0.0 => s.to.lerp(&region, (s.t - s.interpolate) / r),
            Some(_) => region,
        }
    }

    /// The region's light now, without a script's.
    fn region_light(&self, default: &Atmosphere) -> Atmosphere {
        let Some((_, to)) = &self.to else {
            return *default;
        };
        match &self.from {
            Some(from) if self.t < self.length => from.lerp(to, self.t / self.length),
            _ => *to,
        }
    }
}

/// Air near the ground against the standard coefficients: fitted so land
/// 2 km away is about half haze, as in PC footage of the game (the game's
/// own density comes from code).
const HAZE_DENSITY: f32 = 4.0;
/// The air's Rayleigh scattering at 650, 570 and 475 nm before
/// `ScatterBetaRayMultiplier` scales it. From the 360 code (0x821B51F0,
/// constants at 0x820F9300..08).
const RAYLEIGH: Vec3 = Vec3::new(6.971_528e-4, 1.178_913_7e-3, 2.444_595_8e-3);
/// The air's Mie scattering at the same wavelengths before
/// `ScatterBetaMieMultiplier` scales it. From the 360 code (0x821B51F0,
/// constants at 0x820F92DC..E4).
const MIE: Vec3 = Vec3::new(5.740_597e-3, 7.399_686_6e-3, 1.051_431_2e-2);

/// The wavelengths (micrometres) of the sunlight's red, green and blue,
/// as the game reckons what the air leaves of it. From the 360 code
/// (0x821B5000, constants at 0x820F8DF0..F8).
const SUN_WAVELENGTHS: [f32; 3] = [0.65, 0.57, 0.475];

impl Atmosphere {
    /// The sunlight's colour, as the game's code reckons it each frame
    /// (from the 360 code, 0x821B5000, called from 0x821B5608): what the
    /// air leaves of sunlight at the sun's height, per wavelength `l`,
    /// `exp(-0.008735 m l^-4.08) * exp(-b m l^-1.3)`, with
    /// `b = 0.04608366 T - 0.04586026` for `ScatterTurbinity` `T` and the
    /// optical mass `m = 1 / (cos z + 0.15 (93.885 - z)^-1.253)` for
    /// the sun's angle `z` from overhead (degrees in the second term),
    /// times `LightMultiplier` and `LightIntensity`, each channel at
    /// least 0. The three exponents are doubles (`lfd`, 0x820F8DD8 -4.08,
    /// 0x820F8DE8 -1.3, 0x820F8E00 -1.253); first read as floats from
    /// their high words (-2.255, -1.9125, -1.9066), which made the sun
    /// half again too strong and blue. Checked against the 360's light
    /// state +0x40 in Xenia: (1.20931, 1.16706, 1.03621) at angle 0.9423,
    /// `LightIntensity` 1.15, and (1.5559, 1.51616, 1.39048) at 0.6282,
    /// 1.5 (the title).
    pub fn sun_light(&self) -> Vec3 {
        // The sun's angle from overhead, as in `sun_direction`'s source
        // (0x821B5608): |LightTime - 0.5| times 3.141.
        let z = (self.light_time[0] - 0.5).abs() * HALF_TURN;
        let b = 0.046_083_66 * self.turbidity - 0.045_860_26;
        let deg = z * 57.295_83;
        let m = 1.0 / (z.cos() + 0.15 * (93.885 - deg).max(1e-3).powf(-1.253));
        let left = SUN_WAVELENGTHS.map(|l| {
            let rayleigh = (-0.008_735 * m * l.powf(-4.08)).exp();
            let haze = (-b * m * l.powf(-1.3)).exp();
            rayleigh * haze
        });
        (Vec3::from_array(left) * self.light_color * self.light_intensity).max(Vec3::ZERO)
    }
}

/// What a record colour is for: light on surfaces (ambient, rim) or the
/// water and post pass (depth colour map, monochrome ramp).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lit {
    Light,
    Post,
}

/// Whether environment variable `name` is set to `value`.
fn env_is(name: &str, value: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == value)
}

/// The game's display gamma: its tone map encodes and decodes with it.
const GAMMA: f32 = 2.2;

/// Whether light is summed in display values, as the game's shaders do
/// (`M2_LIGHTING=linear` for linear light).
fn gamma_light() -> bool {
    static GAMMA_LIGHT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *GAMMA_LIGHT.get_or_init(|| std::env::var("M2_LIGHTING").map_or(true, |v| v != "linear"))
}

/// A record colour word's red, green, blue and alpha, 0 to 1: the bytes
/// red, green, blue, alpha, red the low byte, for every record colour,
/// the light's (ambient cube, rim) as the water's and post pass's.
///
/// From the 360's runtime state (Xenia, the island default record at the
/// PmcCon001 start, 2026-12-12): its light state's ambient cube faces
/// (+0x80..+0xD0) hold `+x` (0.3725, 0.3843, 0.4627), `+y` (0.6431,
/// 0.6745, 0.6902) with alpha 0.502, where reading the light's words as
/// `0xAARRGGBB` (the alpha's earlier inference, PC round F) gave the same
/// bytes with red and blue swapped and a warm cast. `M2_COLOURS=argb`
/// still reads them all the other way, for comparison.
fn channels(v: u32, lit: Lit) -> [f32; 4] {
    static MODE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let mode = MODE.get_or_init(|| std::env::var("M2_COLOURS").unwrap_or_default());
    let _ = lit;
    let argb = mode == "argb";
    let byte = |shift: u32| ((v >> shift) & 0xff) as f32 / 255.0;
    if argb {
        [byte(16), byte(8), byte(0), byte(24)]
    } else {
        [byte(0), byte(8), byte(16), byte(24)]
    }
}

/// `1 / x`, or 0 for none.
fn recip(x: f32) -> f32 {
    if x > 0.0 { 1.0 / x } else { 0.0 }
}

/// A gamma-encoded (sRGB) channel in 0..1 as linear light.
fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(light_time: f32, interpolate_time: f32) -> Atmosphere {
        Atmosphere {
            ambient_cube: [Vec3::splat(0.2); 6],
            light_intensity: 1.0,
            rim: Vec3::ZERO,
            rim_threshold: 0.0,
            multipliers: [1.0; 7],
            inscattering: 0.0,
            extinction: 0.0,
            mie: 0.0,
            ray: 0.0,
            turbidity: 0.0,
            hg_g: 0.0,
            haze_layers: None,
            tone: Vec3::ONE,
            cloud_darkness: 0.0,
            cloud_thickness: 0.0,
            cloud_phase: [0.0; 2],
            cloud_light_blend: 0.0,
            bloom: [0.0; 4],
            light_time: [light_time, 0.0],
            coverage: 0.0,
            cloud_shape: 1.0,
            cloud_layers: [1.0; 4],
            cloud_scroll: [0.0; 2],
            cloud_opacity_src: [0.0, 1.0],
            cloud_opacity_dst: [0.0, 1.0],
            light_color: Vec3::ONE,
            sun_emissive: Vec3::ZERO,
            interpolate_time,
            water_ramp: None,
            tone_map: None,
            monochrome: None,
            night: 0.0,
            ambient: [AmbientEffect::default(); 5],
            screen: ScreenEffect::default(),
            ambient_color: 0,
            ambient_color_multiplier: 1.0,
            gradient1_color1: None,
            priority: 0,
            gradients: None,
            ramp: None,
        }
    }

    fn square(
        entity: u32,
        x: f32,
        z: f32,
        half: f32,
        settings: Vec<(u32, Atmosphere)>,
    ) -> AtmosphereRegion {
        let outline = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(a, b)| Vec2::new(x + a * half, z + b * half))
            .to_vec();
        AtmosphereRegion::new(entity, format!("r{entity}"), outline, settings)
    }

    #[test]
    fn the_sun_rises_with_light_time() {
        let low = plain(0.1, 0.0).sun_direction();
        let high = plain(0.5, 0.0).sun_direction();
        // Light travels down, from a sun over SUN_SETS when it is low.
        assert!(low.y < 0.0 && high.y < 0.0);
        assert!(low.normalize().dot(-SUN_SETS.normalize()) > 0.9);
        assert!(high.normalize().y < -0.99);
    }

    #[test]
    fn light_colours_read_red_from_the_low_byte_as_the_360_does() {
        // The island default's +x ambient face, as the 360 holds it at
        // run time: (0.3725, 0.3843, 0.4627), alpha 0.502 (bytes 95, 98,
        // 118, 128); the word's low byte is the red.
        let [r, g, b, a] = channels(0x8076_625f, Lit::Light);
        assert!((r - 0.3725).abs() < 1e-3, "{r}");
        assert!((g - 0.3843).abs() < 1e-3, "{g}");
        assert!((b - 0.4627).abs() < 1e-3, "{b}");
        assert!((a - 0.502).abs() < 1e-3, "{a}");
        // The same word for the post pass reads the same.
        assert_eq!(channels(0x8076_625f, Lit::Post), [r, g, b, a]);
    }

    #[test]
    fn sunlight_is_the_codes_colour_times_light_intensity() {
        // The island's default record: LightTime 0.2, LightIntensity 1.15,
        // white LightMultiplier, ScatterTurbinity 0: the 360's light state
        // +0x40 read in Xenia at the PmcCon001 start.
        let default = Atmosphere {
            light_intensity: 1.15,
            ..plain(0.2, 0.0)
        };
        let sun = default.sun_light();
        let want = Vec3::new(1.209_31, 1.167_06, 1.036_21);
        assert!((sun - want).abs().max_element() < 1e-4, "{sun}");
        // The title: angle 0.6282 (LightTime 0.3), LightIntensity 1.5.
        let title = Atmosphere {
            light_intensity: 1.5,
            ..plain(0.3, 0.0)
        }
        .sun_light();
        let want = Vec3::new(1.5559, 1.516_16, 1.390_48);
        assert!((title - want).abs().max_element() < 1e-4, "{title}");
        // With no turbidity the sun overhead is near white and warms as it
        // sinks: red holds, blue falls.
        let noon = Atmosphere {
            light_intensity: 1.15,
            ..plain(0.5, 0.0)
        }
        .sun_light()
            / 1.15;
        assert!(
            (noon - Vec3::new(1.030, 1.009, 0.940)).abs().max_element() < 0.01,
            "{noon}"
        );
        assert!(sun.z / 1.15 < noon.z && sun.x > sun.z);
        // It scales with LightIntensity and LightMultiplier.
        let dim = Atmosphere {
            light_intensity: 0.3,
            light_color: Vec3::new(1.05, 0.9, 0.7),
            ..plain(0.2, 0.0)
        };
        let ratio = dim.sun_light() / sun;
        assert!(
            (ratio - Vec3::new(1.05, 0.9, 0.7) * 0.3 / 1.15)
                .abs()
                .max_element()
                < 1e-4
        );
        // A haze in the sun's path (ScatterTurbinity) reddens a low sun.
        let hazy = Atmosphere {
            light_intensity: 1.0,
            turbidity: 4.0,
            ..plain(0.05, 0.0)
        };
        let s = hazy.sun_light();
        assert!(s.x > s.z && s.z < 0.5, "{s}");
    }

    #[test]
    fn rayleigh_scattering_follows_its_multiplier() {
        let a = Atmosphere {
            inscattering: 15.0,
            ray: 0.0832,
            mie: 0.01,
            ..plain(0.2, 0.0)
        };
        let h = a.haze();
        assert!((h.rayleigh - RAYLEIGH * 0.0832).abs().max_element() < 1e-9);
        assert!((h.mie - MIE * 0.01).abs().max_element() < 1e-9);
        // About as much Rayleigh as Mie in red at the island's default,
        // two and a half times as much in blue.
        assert!((h.rayleigh.x / h.mie.x - 1.01).abs() < 0.02);
        assert!(h.rayleigh.z / h.mie.z > 1.9);
    }

    #[test]
    fn the_sun_disc_is_its_emissive_colour_times_sunlight_times_32() {
        let a = Atmosphere {
            light_intensity: 1.15,
            sun_emissive: Vec3::splat(0.06),
            ..plain(0.2, 0.0)
        };
        let want = Vec3::splat(0.06) * a.sun_light() * 32.0;
        assert!((a.sun_disc() - want).abs().max_element() < 1e-5);
        // The island's default: about 2.0 to 2.3 in each channel.
        assert!(a.sun_disc().min_element() > 1.9 && a.sun_disc().max_element() < 2.4);
        let mut lighting = Lighting::default();
        a.apply(&mut lighting);
        assert_eq!(lighting.sun_disc, a.sun_disc());
    }
    #[test]
    fn the_screen_overlay_scrolls_and_wraps_by_its_period() {
        // 0x821B5348. Sideways only: the period is 1.
        let across = ScreenEffect {
            speed: 0.075,
            density: 0.9,
            dir: [0.1, 0.0],
            colour: 0x806d_7b7e,
            ..Default::default()
        };
        assert_eq!(across.direction(), [1.0, 0.0]);
        let mut s = ScreenScroll::default();
        s.step(&across, 2.0);
        assert!((s.phase - 0.15).abs() < 1e-6);
        s.phase = 0.99;
        s.step(&across, 1.0);
        assert!((s.phase - 0.065).abs() < 1e-5);
        assert_eq!(s.velocity(&across), [1.0, 0.0, s.phase, 0.9]);
        // Slanted: 1 over the smaller part.
        let slant = ScreenEffect {
            speed: 2.0,
            dir: [0.1, -1.0],
            ..Default::default()
        };
        let [x, _] = slant.direction();
        let mut s = ScreenScroll { phase: 10.0 };
        s.step(&slant, 0.1);
        assert!((s.phase - (10.2 - 1.0 / x)).abs() < 1e-4);
        // No direction: nothing to scroll along, period 1.
        assert_eq!(ScreenEffect::default().direction(), [0.0; 2]);
        // The colour's bytes from the lowest: 7e, 7b, 6d, then alpha 80.
        let c = across.colour_rgba();
        assert_eq!(c[0], f32::from(0x7e_u8) / 255.0);
        assert_eq!(c[2], f32::from(0x6d_u8) / 255.0);
        assert_eq!(c[3], f32::from(0x80_u8) / 255.0);
    }

    #[test]
    fn the_screen_effect_blends_as_the_game_does() {
        // 0x8224C398: numbers and colour bytes blend, texture and type
        // switch past halfway.
        let rain = ScreenEffect {
            speed: 2.0,
            density: 1.0,
            dir: [0.5, -1.0],
            texture: 0x1234,
            colour: 0x80ff_4000,
            kind: 1,
        };
        let none = ScreenEffect::default();
        let early = none.lerp(&rain, 0.25);
        assert_eq!(early.speed, 0.5);
        assert_eq!(early.density, 0.25);
        assert_eq!(early.dir, [0.125, -0.25]);
        assert_eq!((early.texture, early.kind), (0, 0));
        assert_eq!(early.colour, 0x203f_1000);
        let half = none.lerp(&rain, 0.5);
        assert_eq!((half.texture, half.kind), (0, 0));
        let late = none.lerp(&rain, 0.75);
        assert_eq!((late.texture, late.kind), (0x1234, 1));
        assert_eq!(none.lerp(&rain, 1.0), rain);
    }

    #[test]
    fn a_change_takes_the_new_records_ambient_effects_whole() {
        // 0x8224D650 deletes the last record's and spawns the new one's.
        let papers = AmbientEffect {
            kind: 0,
            template: name_hash("global_particle_flotsum_papers"),
            radius: 25.0,
            height: 3.0,
            variance: 0.0,
        };
        let mut to = plain(0.2, 0.0);
        to.ambient[0] = papers;
        let from = plain(0.2, 0.0);
        assert_eq!(from.lerp(&to, 0.1).ambient[0], papers);
        assert_eq!(to.lerp(&from, 0.9).ambient[0], AmbientEffect::default());
    }

    #[test]
    fn the_sun_takes_the_codes_path() {
        // At LightTime 0 the sun is on the horizon over SUN_SETS; at 1 on
        // the horizon opposite (0x821B5608, light angle -150 degrees).
        let dawn = -plain(0.0, 0.0).sun_direction();
        assert!(
            dawn.y.abs() < 1e-3 && (dawn - SUN_SETS).length() < 1e-3,
            "{dawn}"
        );
        let dusk = -plain(1.0, 0.0).sun_direction();
        assert!(
            dusk.y.abs() < 1e-3 && (dusk + SUN_SETS).length() < 1e-3,
            "{dusk}"
        );
        // LightTime 0.25: 45 degrees up, on the morning side.
        let morning = -plain(0.25, 0.0).sun_direction();
        assert!((morning.y - 0.707).abs() < 1e-3 && morning.x > 0.0);
        // The shadows' sun never sinks below 18 degrees.
        for t in [0.0, 0.05, 0.95, 1.0] {
            let s = -plain(t, 0.0).shadow_direction();
            assert!(s.y >= 0.309 - 1e-3, "{t}: {s}");
        }
        let mut lighting = Lighting::default();
        plain(0.05, 0.0).apply(&mut lighting);
        assert_eq!(
            lighting.shadow_direction,
            Some(plain(0.05, 0.0).shadow_direction())
        );
    }

    // Regions as the 360 picks them (0x8243D0C8): the one last entered,
    // whatever its size; leaving one picks again those still holding the
    // player, in list order, the last listed winning; none, the "no
    // region" light. A crossing ends a script's light (0x8224CD48).
    #[test]
    fn the_region_last_entered_lights_the_player() {
        let default = plain(0.2, 0.0);
        let night = name_hash("night");
        let big = || {
            square(
                1,
                0.0,
                0.0,
                100.0,
                vec![(name_hash("Default"), plain(0.9, 0.0))],
            )
        };
        let small = || {
            square(
                2,
                10.0,
                10.0,
                20.0,
                vec![
                    (name_hash("Default"), plain(0.1, 0.0)),
                    (night, plain(0.1, 4.0)),
                ],
            )
        };
        let regions = vec![big(), small()];
        let light = |m: &AtmosphereMix| m.current(&default).light_time[0];
        let (out, in_big, in_both) = (
            Vec3::new(500.0, 0.0, 0.0),
            Vec3::new(-50.0, 0.0, 0.0),
            Vec3::new(15.0, 0.0, 15.0),
        );
        let mut mix = AtmosphereMix {
            immediate: true,
            ..AtmosphereMix::default()
        };
        mix.update(&default, &regions, out, 0.1);
        assert_eq!(light(&mix), 0.2);
        mix.update(&default, &regions, in_big, 0.1);
        assert_eq!(light(&mix), 0.9);
        mix.update(&default, &regions, in_both, 0.1);
        assert_eq!(light(&mix), 0.1, "entered last");
        mix.update(&default, &regions, in_big, 0.1);
        assert_eq!(light(&mix), 0.9, "left the small one: the big one again");
        // Into both at once from outside: the last listed. Listed the
        // other way round, the big one, though it is the larger.
        mix.update(&default, &regions, out, 0.1);
        mix.update(&default, &regions, in_both, 0.1);
        assert_eq!(mix.over(&regions), Some((1, 0)));
        let turned = vec![small(), big()];
        let mut other = AtmosphereMix::default();
        other.update(&default, &turned, out, 0.1);
        other.update(&default, &turned, in_both, 0.1);
        assert_eq!(other.over(&turned), Some((1, 0)));
        assert_eq!(other.current(&default).light_time[0], 0.9);
        // A script's pick is eased into over its record's time.
        mix.immediate = false;
        assert!(mix.choose(&regions, 2, "night"));
        assert!(!mix.choose(&regions, 2, "warzone"));
        mix.update(&default, &regions, in_both, 0.1);
        mix.update(&default, &regions, in_both, 2.0);
        assert_eq!(mix.over(&regions), Some((1, 1)));
        assert_eq!(mix.current(&default).interpolate_time, 4.0);
        // A script's light ends at a crossing: the region's light comes in
        // from the light the script left, over its record's time.
        mix.update(&default, &regions, in_both, 10.0);
        let script = ScriptAtmosphere {
            edits: vec![("fLightTime".into(), EditValue::Float(0.5))],
            interpolate: 0.0,
            restore: None,
        };
        mix.script(&default, &script).expect("nothing running");
        assert!(mix.scripted());
        mix.update(&default, &regions, in_big, 0.0);
        assert!(!mix.scripted(), "the crossing ended it");
        // The big one's record eases in over 0 s: its light at once.
        assert_eq!(light(&mix), 0.9);
    }

    #[test]
    fn clouds_take_the_records_own_light_fields() {
        // 0x821CEDD0 hands the cloud shader Thickness x DarknessK x 0.001,
        // PhaseK, PhaseScale and the tone blended by LightBlend.
        let clear = Atmosphere {
            cloud_darkness: 10.0,
            cloud_thickness: 50.0,
            hg_g: 0.3,
            cloud_phase: [0.8, 0.4],
            ..plain(0.2, 0.0)
        };
        let war = Atmosphere {
            cloud_darkness: 300.0,
            cloud_thickness: 100.0,
            cloud_phase: [0.6, 0.2],
            cloud_light_blend: 1.0,
            ..plain(0.2, 0.0)
        };
        let clouds = |a: &Atmosphere| {
            let mut lighting = Lighting::default();
            a.apply(&mut lighting);
            lighting.clouds
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a}, not {b}");
        near(clouds(&clear).darkness(), 0.5);
        assert_eq!(clouds(&clear).phase, [0.8, 0.4], "not the haze's g");
        near(clouds(&war).darkness(), 30.0);
        near(clouds(&war).light_blend, 1.0);
        // The fields blend, and what they make follows.
        let half = clouds(&clear.lerp(&war, 0.5));
        near(half.darkness(), 75.0 * 155.0 * 0.001);
        near(half.phase[0], 0.7);
        near(half.light_blend, 0.5);
    }

    // The record's cloud fields by name, as 0x8224C060 packs them, reach the
    // renderer (0x821CD6A8, 0x821CEA28); two records blend field by field.
    #[test]
    fn clouds_take_their_shape_and_cover_from_the_record() {
        let names = [
            "Coverage",
            "Shape",
            "Layer1_Scale",
            "Layer2_Scale",
            "Layer3_Scale",
            "Layer4_Scale",
            "Scroll_U",
            "Scroll_V",
            "OpacitySrcMin",
            "OpacitySrcMax",
            "OpacityDstMin",
            "OpacityDstMax",
        ];
        let component = Component {
            name: "AtmosphereBase",
            hash: 0,
            version: 0,
            count: 1,
            flags: 0,
            record_size: 4 * names.len() as u32,
            fields: names
                .iter()
                .enumerate()
                .map(|(i, n)| m2_assets::layer::Field {
                    ty: 0,
                    name_hash: name_hash(n),
                    unk_0x08: 0,
                    offset: 4 * i as u16,
                    bit_shift: 0,
                    bit_width: 0,
                })
                .collect(),
            data: &[],
            grouped: false,
        };
        // Each field its own number: 0.01, 0.02, ...
        let bytes: Vec<u8> = (1..=names.len())
            .flat_map(|i| (i as f32 / 100.0).to_le_bytes())
            .collect();
        let read = Atmosphere::from_record(&component, &bytes);
        let clouds = |a: &Atmosphere| {
            let mut lighting = Lighting::default();
            a.apply(&mut lighting);
            lighting.clouds
        };
        let c = clouds(&read);
        assert_eq!([c.coverage, c.shape], [0.01, 0.02]);
        assert_eq!(c.weights, [0.03, 0.04, 0.05, 0.06]);
        assert_eq!(read.cloud_scroll, [0.07, 0.08]);
        assert_eq!(c.opacity_src, [0.09, 0.1]);
        assert_eq!(c.opacity_dst, [0.11, 0.12]);
        let none = Atmosphere {
            coverage: 0.0,
            cloud_shape: 0.0,
            cloud_layers: [0.0; 4],
            cloud_scroll: [0.0; 2],
            cloud_opacity_src: [0.0; 2],
            cloud_opacity_dst: [0.0; 2],
            ..read
        };
        let half = none.lerp(&read, 0.5);
        let c = clouds(&half);
        assert_eq!([c.coverage, c.shape], [0.005, 0.01]);
        assert_eq!(c.weights, [0.015, 0.02, 0.025, 0.03]);
        assert_eq!(half.cloud_scroll, [0.035, 0.04]);
        assert_eq!(c.opacity_src, [0.045, 0.05]);
        assert_eq!(c.opacity_dst, [0.055, 0.06]);
    }

    // The clouds slide by the scroll of the light that holds (0x821CD800):
    // crossing into a region changes how fast, not where they are. Read
    // from the lighting the game hands to the renderer.
    #[test]
    fn clouds_slide_on_from_where_they_are_as_the_region_changes() {
        let scrolling = |u: f32, v: f32| Atmosphere {
            cloud_scroll: [u, v],
            ..plain(0.2, 0.0)
        };
        let default = scrolling(0.01, 0.0);
        let regions = [square(
            1,
            0.0,
            0.0,
            100.0,
            vec![(name_hash("Default"), scrolling(0.0, 0.02))],
        )];
        let (outside, inside) = (Vec3::new(500.0, 0.0, 0.0), Vec3::ZERO);
        let mut mix = AtmosphereMix {
            immediate: true,
            ..AtmosphereMix::default()
        };
        let near = |mix: &AtmosphereMix, u: f32, v: f32| {
            let mut lighting = Lighting::default();
            let now = mix.apply(&default, &mut lighting);
            assert_eq!(now, mix.current(&default));
            assert_eq!(lighting.clouds.tone, now.tone, "the light with it");
            let o = lighting.clouds.offsets;
            assert!(
                (o[0][0] - u).abs() < 1e-5 && (o[1][1] - v).abs() < 1e-5,
                "{o:?}, not {u} and {v}"
            );
        };
        for _ in 0..10 {
            mix.update(&default, &regions, outside, 1.0);
        }
        near(&mix, 0.1, 0.0);
        mix.update(&default, &regions, inside, 0.0);
        near(&mix, 0.1, 0.0);
        for _ in 0..10 {
            mix.update(&default, &regions, inside, 1.0);
        }
        near(&mix, 0.1, 0.2);
    }

    // From the 360 code (`End`, 0x82319288): a script's light goes over a
    // change still running only when its `iPriority` is at least that
    // change's target's; settled, any goes over. The two keys the port
    // dropped (`uiAmbientColor`, `uiGradient1_Color1`) now land and read
    // back.
    #[test]
    fn a_scripts_light_waits_on_a_running_change_of_higher_priority() {
        let day = plain(0.2, 0.0);
        let mut mix = AtmosphereMix::default();
        mix.update(&day, &[], Vec3::ZERO, 0.0);
        let first = ScriptAtmosphere {
            edits: vec![
                ("iPriority".into(), EditValue::Float(5.0)),
                ("fLightIntensity".into(), EditValue::Float(3.0)),
            ],
            interpolate: 1.0,
            restore: None,
        };
        assert_eq!(mix.script(&day, &first), Some(vec![]));
        assert!(mix.interpolating());
        let second = ScriptAtmosphere {
            edits: vec![("fLightIntensity".into(), EditValue::Float(0.5))],
            interpolate: 1.0,
            restore: None,
        };
        // Its priority (the light's, 0) is under the running change's 5.
        assert_eq!(mix.script(&day, &second), None);
        mix.update(&day, &[], Vec3::ZERO, 1.5);
        assert!(!mix.interpolating());
        assert_eq!(mix.current(&day).light_intensity, 3.0);
        assert_eq!(mix.current(&day).value("iPriority"), Some(5.0));
        // Settled: it goes over. (The light now carries priority 5, so
        // the script's light has it too.)
        assert!(mix.script(&day, &second).is_some());
        // The dropped keys land.
        let (b, unused) = day.edited(&[
            ("uiAmbientColor".into(), EditValue::colour(1, 2, 3, 4)),
            ("uiGradient1_Color1".into(), EditValue::colour(5, 6, 7, 8)),
            ("fAmbientColorMultiplier".into(), EditValue::Float(2.0)),
        ]);
        assert!(unused.is_empty(), "{unused:?}");
        assert_eq!(b.ambient_color, 0x0403_0201);
        assert_eq!(b.gradient1_color1, Some(0x0807_0605));
        assert_eq!(b.value("fAmbientColorMultiplier"), Some(2.0));
    }

    // From the 360 code (0x821F6D60): texels Index1..=Index2 ease evenly
    // from Color1 to Color2, bytes cut down; a segment with Index2 not
    // above Index1 sets nothing; later segments write over earlier ones.
    #[test]
    fn the_monochrome_ramp_is_filled_segment_by_segment() {
        let white = 0xffff_ffff;
        let mut g = [[0u32; 4]; 5];
        g[0] = [0, 100, 0, white];
        g[1] = [100, 255, white, 0xff00_0000];
        g[2] = [50, 50, 0x0000_00ff, 0x0000_00ff];
        g[3] = [60, 40, 0x0000_00ff, 0x0000_00ff];
        let r = build_ramp(&g);
        assert_eq!(r[0], [0, 0, 0, 0]);
        // 50 of 100: 127.5 cut down to 127 (segment 2 sets nothing).
        assert_eq!(r[50], [127, 127, 127, 127]);
        // Texel 100 is segment 1's first: white.
        assert_eq!(r[100], [255; 4]);
        assert_eq!(r[255], [0, 0, 0, 255]);
        let half = blend_ramps(&r, &[[255; 4]; 256], 0.5);
        assert_eq!(half[0], [127, 127, 127, 127]);
        // A script's middle colour rebuilds the ramp.
        let a = Atmosphere {
            gradients: Some(g),
            ramp: Some(r),
            ..plain(0.2, 0.0)
        };
        let (b, _) = a.edited(&[("uiGradient0_Color2".into(), EditValue::colour(0, 0, 255, 0))]);
        // Black to blue over 0..=100: 99 of 100 of the way.
        assert_eq!(b.ramp.unwrap()[99], [0, 0, 252, 0]);
    }

    #[test]
    fn searchlight_beams_shine_only_as_the_night_ramp_comes_in() {
        let mut lighting = Lighting::default();
        let day = plain(0.2, 0.0);
        day.apply(&mut lighting);
        assert_eq!(lighting.beam_gain, 0.0);
        let night = Atmosphere {
            monochrome: Some(Vec4::new(0.2, 0.2, 0.3, 0.36)),
            night: 1.0,
            ..plain(0.0, 0.0)
        };
        night.apply(&mut lighting);
        assert_eq!(lighting.beam_gain, 1.0);
        day.lerp(&night, 0.5).apply(&mut lighting);
        assert!(lighting.beam_gain > 0.0 && lighting.beam_gain < 1.0);
        // A day record's own ramp (every record has one) lights no beams.
        let ramped_day = Atmosphere {
            monochrome: Some(Vec4::new(0.5, 0.45, 0.55, 0.5)),
            ..plain(0.2, 0.0)
        };
        ramped_day.apply(&mut lighting);
        assert_eq!(lighting.beam_gain, 0.0);
    }

    /// The satellite bomb's blast script (228f1fde): grey ambient light,
    /// sunlight 3.75, then back to the region's light over 1.7 s.
    #[test]
    fn a_script_sets_the_eyes_adaptation_speed() {
        // Every blast-light script sets `fBloomAdaptiveLuminanceScale`
        // (15 to 30); it is the record field the tone map's speed is read
        // from.
        let day = Atmosphere {
            tone_map: Some(m2_render::ToneMap {
                target: 0.4,
                min: 0.01,
                max: 0.8,
                min_key: 2.5,
                max_key: 0.85,
                retention: 0.98,
                speed: 30.37,
                contrast_limit: 0.145,
                contrast: 1.95,
                log_average: false,
                average_power: -1.0,
            }),
            ..plain(0.2, 0.0)
        };
        let script = ScriptAtmosphere {
            edits: vec![(
                "fBloomAdaptiveLuminanceScale".into(),
                EditValue::Float(25.0),
            )],
            interpolate: 0.0,
            restore: None,
        };
        let mut mix = AtmosphereMix::default();
        mix.update(&day, &[], Vec3::ZERO, 0.0);
        assert_eq!(mix.script(&day, &script), Some(vec![]));
        assert_eq!(mix.current(&day).tone_map.unwrap().speed, 25.0);
    }

    #[test]
    fn a_script_s_light_comes_in_at_once_and_eases_back_over_its_restore() {
        let day = Atmosphere {
            multipliers: [2.0; 7],
            haze_layers: Some([1.0, 600.0, 1.0, 100.0]),
            monochrome: Some(Vec4::new(0.5, 0.45, 0.55, 0.5)),
            ..plain(0.2, 0.0)
        };
        let script = ScriptAtmosphere {
            edits: vec![
                (
                    "uiAmbientCube2".into(),
                    EditValue::colour(128, 128, 128, 255),
                ),
                ("fLightIntensity".into(), EditValue::Float(3.75)),
                ("fAtmosphereLimit".into(), EditValue::Float(250.0)),
                ("uiGradient0_Color2".into(), EditValue::colour(0, 0, 255, 0)),
                (
                    "uiAmbientColor".into(),
                    EditValue::colour(128, 128, 128, 255),
                ),
            ],
            interpolate: 0.0,
            restore: Some(1.7),
        };
        let mut mix = AtmosphereMix::default();
        mix.update(&day, &[], Vec3::ZERO, 0.0);
        assert_eq!(mix.script(&day, &script), Some(vec![]));
        let now = mix.current(&day);
        assert_eq!(now.light_intensity, 3.75);
        assert!((now.ambient_cube[2] - Vec3::splat(2.0 * 128.0 / 255.0)).length() < 1e-6);
        assert_eq!(now.ambient_cube[3], day.ambient_cube[3]);
        assert_eq!(now.haze_layers.unwrap()[1], 250.0);
        assert_eq!(now.monochrome.unwrap().w, 0.0);
        mix.update(&day, &[], Vec3::ZERO, 0.85);
        assert!((mix.current(&day).light_intensity - (3.75 + 1.0) / 2.0).abs() < 1e-5);
        mix.update(&day, &[], Vec3::ZERO, 0.9);
        assert!(!mix.scripted());
        assert_eq!(mix.current(&day), day);
        // Without a restore (-1, the default) the script's light stays.
        mix.script(
            &day,
            &ScriptAtmosphere {
                restore: None,
                ..script
            },
        );
        mix.update(&day, &[], Vec3::ZERO, 60.0);
        assert_eq!(mix.current(&day).light_intensity, 3.75);
    }
}
