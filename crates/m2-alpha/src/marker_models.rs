//! The scripts' markers the game draws as models in the world: a race's
//! tripwire across a gate (`Marker.AddTripwire`), its rings and finish
//! (`Marker.Add3D`: `global_airring`, `global_tripwirefinish`), and the
//! mark held over someone being delivered (`Marker.Add`, [`Pin`]).
//!
//! # From the 360 code
//!
//! All three make one kind of marker record (8231B230 by 82381970;
//! 8231B5A8 and 8231B828 by 823815D8), and the marker update (82382578)
//! gives each a model once its model has loaded, coloured the record's
//! colour (the call's 0..255 values over 255), and places it:
//!
//! - A tripwire draws `global_tripwire` (the record's model,
//!   `0xC2DC97E1`), at its point, turned its yaw (degrees over the vertical
//!   axis) and unscaled. Its two end nodes (`0xAB814FE1` and `0x98EF01C8`,
//!   1 m either side of the middle) are moved out along the model's x to
//!   half the width either side, so the wire spans the width (held to
//!   1..50 m, [`m2_game::hud::TRIPWIRE_WIDTH`]).
//! - `Marker.Add3D` draws its model where its target stands when it is
//!   called, turned as the target faces (`Object.GetYaw`'s angle) and
//!   scaled by its scale.
//! - `Marker.AddDisc` (`_MarkerAddDisc`, 8231B410 into 823817E0) draws
//!   `global_locationmarker` (`0xF84AEB3C`, a unit disc: radius 1, 1 m
//!   high) at its target's place (or its point) lifted by its lift,
//!   scaled by its radius but always 1 m high: the update puts its top node
//!   (`0x08D14BA6`, which the top rim is skinned to) at 1 over the radius
//!   (82382794..823827F4); its arguments are `(target, radius, r, g, b,
//!   lift)` with radius 1, colour 255 each and lift 0 where left out, the
//!   colour over 255 (0x820CB628) as the others'.
//! - `Marker.Add` draws `global_objectivemarker` (`0x40FF196A`) at its
//!   target's place (followed as it moves) plus its offset, scaled by its
//!   scale, and lifted by the target's height (its bounds' top over their
//!   bottom). Without a target the offset is its place in the world. Its
//!   turn is a quarter turn over the vertical axis.
//!
//! The turn replaces the model's: a quarter turn for a marker without a
//! yaw, its yaw for one with (the record's flag 0x80; 82855CE8 sets the
//! rotation, it does not add to it).
//!
//! # How they blend
//!
//! The game's frame holds display values: its particle shaders 346 and 344
//! add to them, and its composite 526 clips them (from the shaders, the
//! module doc of `m2-render`'s `gpu/post.rs`). That a blended marker mixes
//! with that frame as it stands is inferred. Ours holds linear light, where
//! a bright surface of the same alpha hides more of what is behind it, so a
//! marker asks to blend on display values
//! ([`m2_render::SurfaceOverride::display_blend`], #1757,
//! `docs/fidelity/gaps/objective-circle-opacity.md`).
//!
//! A disc's one material (`0xD99125AE`, in the 360's `vz.wad`) is blended by
//! alpha and two-sided (flags 0x11, read at 8256DD60, set at 8256D998), with
//! one texture for its colour and its glow: a beam here
//! ([`MaterialDesc::beam`]), which blends on display values with or without
//! the above.
//!
//! # How a disc fades
//!
//! With its texture's alpha: nearly solid at the ground, nearly clear at the
//! top. And with distance: whole to 50 m, gone at 60 m ([`MarkerModel::fade`]).
//!
//! # Not established
//!
//! - How the colour is applied in the game's shaders: here it multiplies
//!   the surface's colour ([`m2_render::DrawCall::tint`]), inferred.
//! - Whether the models but the disc fade with distance: they are drawn at
//!   any distance here.
//! - A disc stays where its target stood when it was called (its record
//!   names nothing to follow, 823817E0); here it follows, as a pin does.
//! - A pin's lift by its target's height: the scripts' world here has no
//!   bounds for its objects, so the pin stands its offset over the
//!   target's place only.

use std::collections::{HashMap, HashSet};

use m2_engine::model::{CpuModel, flags};
use m2_engine::technique::Technique;
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::{BlendMode, MaterialDesc, VertexFormat, VertexSemantic};

/// `global_tripwire`'s name hash: the model a tripwire draws.
pub const TRIPWIRE_MODEL: u32 = 0xC2DC_97E1;
/// `global_objectivemarker`'s name hash: the model a pin draws.
pub const PIN_MODEL: u32 = 0x40FF_196A;
/// `global_locationmarker`'s name hash: the model a disc draws.
pub const DISC_MODEL: u32 = 0xF84A_EB3C;
/// A tripwire model's end nodes: the one 1 m to the model's -x side and
/// the one 1 m to its +x side.
pub const TRIPWIRE_ENDS: [u32; 2] = [0xAB81_4FE1, 0x98EF_01C8];
/// A disc model's top node, 1 m up: its upper rim hangs from it.
pub const DISC_TOP: u32 = 0x08D1_4BA6;
/// How high a disc stands whatever its radius, metres (0x820BAEE8).
const DISC_HEIGHT: f32 = 1.0;
/// Where a disc starts to fade, metres from the view (0x820B7FB8), and how
/// much further on it is gone (0x820BAEEC): what every renderable starts
/// with (0x821BFE10), which the marker update leaves as they are.
const DISC_FADE: (f32, f32) = (50.0, 10.0);
/// The least fade a model is drawn at (0x820B7A44, in 0x821C4498).
const LEAST_FADE: f32 = 0.0001;
/// The turn a marker without a yaw takes (radians about the vertical).
const QUARTER_TURN: f32 = std::f32::consts::FRAC_PI_2;

/// One marker model to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerModel {
    /// The model's name hash.
    pub model: u32,
    pub at: Vec3,
    /// Radians about the vertical; `None` for the quarter turn.
    pub yaw: Option<f32>,
    pub scale: f32,
    /// A tripwire's span, metres.
    pub width: Option<f32>,
    /// The scripts' colour, 0..255.
    pub colour: [u8; 3],
}

impl MarkerModel {
    /// Model to world.
    pub fn world(&self) -> Mat4 {
        let turn = Quat::from_rotation_y(self.yaw.unwrap_or(QUARTER_TURN));
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale), turn, self.at)
    }

    /// The tint its colour gives ([`m2_render::DrawCall::tint`]).
    pub fn tint(&self) -> [f32; 4] {
        let [r, g, b] = self.colour.map(|c| f32::from(c) / 255.0);
        [r, g, b, 1.0]
    }

    /// How much of it shows from `view` (world to view), 0..1; `None`
    /// where it is not drawn. Only a disc fades: 1 to 50 m, 0 from 60 m,
    /// evenly between, by the view depth of the nearest corner of its
    /// model's box (0x821C0960 with the model's flag 0x80, which the disc's
    /// 0xA90 has; the depth 0x821C7878).
    pub fn fade(&self, view: &Mat4) -> Option<f32> {
        if self.model != DISC_MODEL {
            return Some(1.0);
        }
        // The box of the model as stored: its top node's move is not in it.
        let to_view = *view * self.world();
        let depth = (0..8)
            .map(|i| {
                let side = |bit: u32| if i & bit != 0 { 1.0 } else { -1.0 };
                let up = if i & 2 != 0 { 1.0 } else { 0.0 };
                // The camera looks down view-space -z.
                -to_view.transform_point3(Vec3::new(side(1), up, side(4))).z
            })
            .fold(f32::MAX, f32::min);
        let (start, range) = DISC_FADE;
        let fade = (1.0 - (depth - start) / range).clamp(0.0, 1.0);
        (fade >= LEAST_FADE).then_some(fade)
    }

    /// Whether some of its nodes are moved ([`node_moves`](Self::node_moves)).
    pub fn moves_nodes(&self) -> bool {
        self.width.is_some() || self.model == DISC_MODEL
    }

    /// The model-space move of each of the model's nodes (by their name
    /// hashes, in order): a tripwire's ends out to half its width either
    /// side, a disc's top to where its scale leaves it 1 m up; nothing for
    /// any other node or marker.
    pub fn node_moves(&self, nodes: &[u32]) -> Vec<Vec3> {
        let out = self.width.map_or(0.0, |w| w * 0.5 - 1.0);
        nodes
            .iter()
            .map(|&h| match h {
                DISC_TOP if self.model == DISC_MODEL && self.scale > 0.0 => {
                    Vec3::Y * (DISC_HEIGHT / self.scale - 1.0)
                }
                _ if self.width.is_none() => Vec3::ZERO,
                h if h == TRIPWIRE_ENDS[0] => Vec3::new(-out, 0.0, 0.0),
                h if h == TRIPWIRE_ENDS[1] => Vec3::new(out, 0.0, 0.0),
                _ => Vec3::ZERO,
            })
            .collect()
    }
}

/// The log's lines on what the markers are drawn with, to tell why one looks
/// as solid as it does (#1757): one for each model, colour and scale, the
/// first time such a marker is drawn. Every disc shares one model, so a
/// line a model would leave out all but the first of them.
#[derive(Debug, Default)]
pub struct DrawnLog {
    /// By model, what its materials are ([`made_of`]).
    models: HashMap<u32, String>,
    /// The markers told of: model, colour and scale (its bits).
    told: HashSet<(u32, [u8; 3], u32)>,
}

impl DrawnLog {
    /// Model `model` is up, its materials drawn as `descs` (in the order of
    /// `cpu.materials`).
    pub fn model_up(&mut self, model: u32, cpu: &CpuModel, descs: &[Option<MaterialDesc>]) {
        self.models.insert(model, made_of(cpu, descs));
    }

    /// `m` is being drawn: its line, the first time.
    pub fn drawn(&mut self, m: &MarkerModel) -> Option<String> {
        if !self.told.insert((m.model, m.colour, m.scale.to_bits())) {
            return None;
        }
        let [r, g, b, a] = m.tint();
        let fades = if m.model == DISC_MODEL {
            "1 m high, fades out from 50 to 60 m"
        } else {
            "no fade by distance"
        };
        Some(format!(
            "marker drawn: model {:08x} at {:.1}, colour {r:.2} {g:.2} {b:.2}, alpha {a:.2}, \
             scale {:.2}, depth tested, {fades}, {}",
            m.model,
            m.at,
            m.scale,
            self.models.get(&m.model).map_or("materials unknown", |s| s)
        ))
    }
}

/// A marker model's part of its log line: its vertices' alpha, then per
/// material the record's own values and what it is drawn as.
fn made_of(cpu: &CpuModel, descs: &[Option<MaterialDesc>]) -> String {
    let mut line = match vertex_alpha(cpu) {
        Some((low, high)) => format!("vertex colour alpha {low}..{high}"),
        None => "no vertex colour".to_owned(),
    };
    for (m, desc) in cpu.materials.iter().zip(descs) {
        let technique = Technique::from_hash(m.technique).map_or("unknown", |t| t.name);
        let base = m.textures.first().copied().unwrap_or(0);
        let texture = cpu.textures.iter().find(|t| t.0 == base);
        let alpha = match texture.and_then(|t| t.1.as_ref()) {
            Some(t) => row_alphas(t.width, t.height, t.mips.first().map_or(&[], |m| m)),
            None => "not read".to_owned(),
        };
        line += &format!(
            "; material {:08x}: {technique} ({:08x}), flags {:04x} (two-sided {}), \
             textures {:08x?}, base alpha {alpha}, opacity {}, emitted {:?}",
            m.name_hash,
            m.technique,
            m.flags,
            m.flags & flags::TWO_SIDED != 0,
            m.textures,
            m.constants[12],
            &m.constants[9..12],
        );
        line += &match desc {
            Some(d) => format!(
                ", drawn {:?}{}, two-sided {}, lit {}, beam {}, vertex colour used {}",
                d.blend,
                // Asking for it does nothing to any other.
                if d.beam || d.blend == BlendMode::Translucent {
                    " on display values"
                } else {
                    ""
                },
                d.double_sided,
                d.lit,
                d.beam,
                d.vertex_color
            ),
            None => ", not drawn".to_owned(),
        };
    }
    line
}

/// The least and most alpha of a model's vertex colours, 0..255; `None`
/// where it has none (or none stored as bytes).
fn vertex_alpha(cpu: &CpuModel) -> Option<(u8, u8)> {
    let alphas = cpu.pieces.iter().flat_map(|p| {
        let layout = &p.vertex_desc.layout;
        // Alpha is the last byte in either order.
        let at = layout.elements().iter().find(|e| {
            e.semantic == VertexSemantic::Color
                && matches!(e.format, VertexFormat::Bgra8 | VertexFormat::UNorm4x8)
        });
        let vertices = p.vertices.chunks_exact(layout.stride() as usize);
        at.into_iter()
            .flat_map(move |e| vertices.clone().map(move |v| v[e.offset as usize + 3]))
    });
    alphas.fold(None, |range, a| {
        let (low, high) = range.unwrap_or((a, a));
        Some((low.min(a), high.max(a)))
    })
}

/// An RGBA8 image's alpha, 0..255: the mean of its first, middle and last
/// rows (a fade up a marker's side) and its most.
fn row_alphas(width: u32, height: u32, rgba: &[u8]) -> String {
    let row = |y: u32| {
        let (from, len) = ((y * width * 4) as usize, (width * 4) as usize);
        let texels = rgba.get(from..from + len).unwrap_or(&[]);
        let sum: u32 = texels
            .iter()
            .skip(3)
            .step_by(4)
            .map(|&a| u32::from(a))
            .sum();
        sum / width.max(1)
    };
    let most = rgba.iter().skip(3).step_by(4).max().copied().unwrap_or(0);
    format!(
        "{} top row, {} middle, {} bottom, {most} most",
        row(0),
        row(height / 2),
        row(height.saturating_sub(1))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model of one blended material, its texture two texels wide, clear
    /// at the top and nearly solid at the bottom.
    fn blended_model() -> CpuModel {
        let mut cpu = m2_engine::osprey::model();
        let mut constants = [0.0; m2_assets::model::MATERIAL_CONSTANTS];
        constants[12] = 0.4;
        cpu.materials = vec![m2_assets::model::Material {
            name_hash: 0x1234,
            constants,
            flags: flags::BLENDED,
            textures: vec![7],
            technique: m2_assets::name_hash("PgDiffFP"),
            surface: 0,
        }];
        let rgba = [[9, 9, 9, 0], [9, 9, 9, 0], [9, 9, 9, 200], [9, 9, 9, 100]].concat();
        cpu.textures = vec![(
            7,
            Some(m2_engine::DecodedTexture {
                width: 2,
                height: 2,
                finest: (2, 2),
                mips: vec![rgba],
                alpha: true,
                linear: false,
                lod_bias: 0.0,
                flags: 0,
                solid: false,
            }),
        )];
        cpu
    }

    fn disc(colour: [u8; 3], scale: f32) -> MarkerModel {
        MarkerModel {
            model: DISC_MODEL,
            at: Vec3::new(1.0, 2.0, 3.0),
            yaw: None,
            scale,
            width: None,
            colour,
        }
    }

    /// The log line a play test sends back names what the marker is drawn
    /// with: the scripts' colour, the record and what it became.
    #[test]
    fn the_log_line_names_what_a_marker_is_drawn_with() {
        let desc = MaterialDesc {
            blend: BlendMode::Translucent,
            double_sided: true,
            ..MaterialDesc::default()
        };
        let mut log = DrawnLog::default();
        log.model_up(DISC_MODEL, &blended_model(), &[Some(desc)]);
        let line = log.drawn(&disc([255, 255, 0], 4.0)).unwrap();
        for part in [
            "model f84aeb3c at [1.0, 2.0, 3.0], colour 1.00 1.00 0.00, alpha 1.00, scale 4.00",
            "1 m high, fades out from 50 to 60 m",
            "material 00001234: PgDiffFP",
            "flags 0001 (two-sided false)",
            "base alpha 0 top row, 150 middle, 150 bottom, 200 most, opacity 0.4",
            "drawn Translucent on display values, two-sided true, lit true, beam false",
        ] {
            assert!(line.contains(part), "no {part:?} in {line}");
        }
        assert!(!line.contains('\n'));
    }

    /// Only what blends on display values says so: a beam does, a cut-out,
    /// opaque or additive material is drawn as it was before #1757.
    #[test]
    fn the_log_line_says_display_values_only_where_it_blends_on_them() {
        let says = |blend, beam| {
            let desc = MaterialDesc {
                blend,
                beam,
                ..MaterialDesc::default()
            };
            made_of(&blended_model(), &[Some(desc)]).contains("on display values")
        };
        assert!(says(BlendMode::Translucent, false));
        assert!(says(BlendMode::Translucent, true));
        assert!(!says(BlendMode::Masked { cutoff: 0.3 }, false));
        assert!(!says(BlendMode::Opaque, false));
        assert!(!says(BlendMode::Additive, false));
    }

    /// Discs share one model: each colour and size of them has its line, a
    /// yellow one drawn after a green one too, and only once.
    #[test]
    fn each_colour_and_size_of_marker_is_told_of_once() {
        let mut log = DrawnLog::default();
        log.model_up(DISC_MODEL, &blended_model(), &[None]);
        let green = log.drawn(&disc([0, 255, 0], 1.0)).unwrap();
        assert!(green.contains("colour 0.00 1.00 0.00"), "{green}");
        let yellow = log.drawn(&disc([255, 255, 0], 4.0)).unwrap();
        assert!(yellow.contains("colour 1.00 1.00 0.00"), "{yellow}");
        assert!(yellow.contains("material 00001234"), "{yellow}");
        let wide = log.drawn(&disc([255, 255, 0], 9.0)).unwrap();
        assert!(wide.contains("scale 9.00"), "{wide}");
        assert_eq!(log.drawn(&disc([0, 255, 0], 1.0)), None);
        assert_eq!(log.drawn(&disc([255, 255, 0], 4.0)), None);
    }

    #[test]
    fn model_hashes_are_the_names() {
        assert_eq!(m2_assets::name_hash("global_tripwire"), TRIPWIRE_MODEL);
        assert_eq!(m2_assets::name_hash("global_objectivemarker"), PIN_MODEL);
        assert_eq!(m2_assets::name_hash("global_locationmarker"), DISC_MODEL);
    }

    /// A disc's unit model is scaled to its radius where it is lifted to,
    /// in its colour.
    #[test]
    fn a_disc_is_its_radius_across_at_its_lift() {
        let disc = MarkerModel {
            model: DISC_MODEL,
            at: Vec3::new(3.0, 1.0 + 0.05, -2.0),
            yaw: None,
            scale: 4.0,
            width: None,
            colour: [0, 255, 0],
        };
        let world = disc.world();
        let centre = world.transform_point3(Vec3::ZERO);
        assert!(centre.distance(Vec3::new(3.0, 1.05, -2.0)) < 1e-5);
        // The rim (radius 1 in the model) lies 4 m out, flat.
        let rim = world.transform_point3(Vec3::X);
        assert!((rim.with_y(0.0).distance(centre.with_y(0.0)) - 4.0).abs() < 1e-4);
        assert!((rim.y - centre.y).abs() < 1e-5);
        assert_eq!(disc.tint(), [0.0, 1.0, 0.0, 1.0]);
        assert!(disc.moves_nodes());
    }

    /// Whatever its radius a disc stands 1 m high, as the 360's: an
    /// OilCon002 delivery ring is 10 m in radius, a person's half a metre.
    /// Its foot and its width stay.
    #[test]
    fn a_disc_stands_a_metre_high_whatever_its_radius() {
        for radius in [0.5, 1.0, 10.0, 15.0] {
            let disc = disc([255, 200, 0], radius);
            // The root, the top and the bottom node.
            let moves = disc.node_moves(&[DISC_MODEL, DISC_TOP, 0xAF88_ED71]);
            assert_eq!((moves[0], moves[2]), (Vec3::ZERO, Vec3::ZERO));
            let rim = |p: Vec3, moved: Vec3| disc.world().transform_point3(p + moved) - disc.at;
            let top = rim(Vec3::new(1.0, 1.0, 0.0), moves[1]);
            let foot = rim(Vec3::X, moves[2]);
            assert!((top.y - 1.0).abs() < 1e-5, "{radius}: {top}");
            assert!(foot.y.abs() < 1e-5, "{radius}: {foot}");
            for p in [top, foot] {
                let out = p.with_y(0.0).length();
                assert!((out - radius).abs() < 1e-4, "{radius}: {p}");
            }
        }
        // No other marker's node of that name moves.
        let pin = MarkerModel {
            model: PIN_MODEL,
            ..disc([255; 3], 4.0)
        };
        assert!(!pin.moves_nodes());
        assert_eq!(pin.node_moves(&[DISC_TOP]), vec![Vec3::ZERO]);
    }

    /// A disc is whole to 50 m, half there at 55 and gone at 60, measured to
    /// its near side; no other marker fades.
    #[test]
    fn a_disc_fades_out_from_fifty_to_sixty_metres() {
        // Looking along -z from the origin, the disc's near side `d` off.
        let at = |d: f32, radius: f32| MarkerModel {
            at: Vec3::new(0.0, 0.0, -d - radius),
            ..disc([255, 200, 0], radius)
        };
        let seen = |m: MarkerModel| m.fade(&Mat4::IDENTITY);
        for radius in [0.5, 10.0] {
            for (d, want) in [
                (5.0, 1.0),
                (49.9, 1.0),
                (52.5, 0.75),
                (55.0, 0.5),
                (59.0, 0.1),
            ] {
                let got = seen(at(d, radius)).unwrap();
                assert!((got - want).abs() < 1e-3, "{radius} at {d}: {got}");
            }
            assert_eq!(seen(at(60.1, radius)), None);
            assert_eq!(seen(at(500.0, radius)), None);
        }
        // Stood in, and behind the camera, it is not faded.
        assert_eq!(seen(at(-10.0, 10.0)), Some(1.0));
        for model in [PIN_MODEL, TRIPWIRE_MODEL] {
            let other = MarkerModel {
                model,
                ..at(500.0, 1.0)
            };
            assert_eq!(seen(other), Some(1.0));
        }
    }

    #[test]
    fn a_tripwire_spans_its_width() {
        let wire = MarkerModel {
            model: TRIPWIRE_MODEL,
            at: Vec3::new(10.0, 0.0, 5.0),
            yaw: Some(0.0),
            scale: 1.0,
            width: Some(20.0),
            colour: [255, 0, 0],
        };
        let moves = wire.node_moves(&[TRIPWIRE_MODEL, TRIPWIRE_ENDS[1], TRIPWIRE_ENDS[0]]);
        // The ends sit at x = +-1 in the model: moved to +-10.
        assert_eq!(moves[0], Vec3::ZERO);
        assert_eq!(Vec3::X + moves[1], Vec3::new(10.0, 0.0, 0.0));
        assert_eq!(-Vec3::X + moves[2], Vec3::new(-10.0, 0.0, 0.0));
        assert_eq!(wire.tint(), [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn markers_without_a_yaw_take_a_quarter_turn() {
        let pin = MarkerModel {
            model: PIN_MODEL,
            at: Vec3::ZERO,
            yaw: None,
            scale: 0.25,
            width: None,
            colour: [255; 3],
        };
        let x = pin.world().transform_vector3(Vec3::X);
        assert!((x - Vec3::new(0.0, 0.0, -0.25)).length() < 1e-5, "{x}");
        assert_eq!(pin.node_moves(&[TRIPWIRE_ENDS[0]]), vec![Vec3::ZERO]);
    }
}
