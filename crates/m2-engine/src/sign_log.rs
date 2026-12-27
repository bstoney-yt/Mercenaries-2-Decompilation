//! Names the sign models drawn near the player without one of their layers,
//! for play reports of blank road signs (#1647). It only looks: nothing here
//! changes what is read or drawn.
//!
//! What it says is what the port leaves out of a model's own records, not
//! what the original draws. How the 360 draws a sign's face is not known
//! (`docs/fidelity/gaps/blank-road-signs.md`).
//!
//! **Invented:** which models count as signs ([`is_sign`]). How near, how
//! often and how many times one is named are [`crate::coarse_log`]'s.

use crate::model::{
    CpuModel, GpuModel, MaterialCache, base_texture, flags, glow_colour, material_textures,
};
use crate::technique::Technique;

/// Something of a model's records the port draws it without.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// `n` primitive groups whose vertices can't be read.
    Groups(usize),
    /// `material`'s surfaces, by its flag [`flags::HIDDEN`].
    Surface { material: u32 },
    /// `material`'s base texture (0: it names none): drawn plain grey.
    Base { material: u32, texture: u32 },
    /// Another map `material`'s technique draws with, not read.
    Map { material: u32, texture: u32 },
    /// `material`'s emissive map: its colour is 0 ([`glow_colour`]).
    Glow { material: u32, texture: u32 },
    /// The texture in a slot the port doesn't draw with.
    Slot {
        material: u32,
        technique: u32,
        slot: usize,
        texture: u32,
    },
    /// The clear pixels of `material`, cut out going by its base texture's
    /// alpha alone: its flags don't say cut-out.
    Clear { material: u32, texture: u32 },
}

impl std::fmt::Display for LeftOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Groups(n) => write!(f, "{n} groups of unknown vertices not drawn"),
            Self::Surface { material } => {
                write!(f, "material {material:08x} not drawn (flag 0x0800)")
            }
            Self::Base {
                material,
                texture: 0,
            } => write!(f, "material {material:08x} names no base texture"),
            Self::Base { material, texture } => {
                write!(
                    f,
                    "material {material:08x} without base texture {texture:08x}"
                )
            }
            Self::Map { material, texture } => {
                write!(f, "material {material:08x} without map {texture:08x}")
            }
            Self::Glow { material, texture } => write!(
                f,
                "material {material:08x} skips glow map {texture:08x} (its colour is 0)"
            ),
            Self::Slot {
                material,
                technique,
                slot,
                texture,
            } => {
                let name = Technique::from_hash(technique).map_or("unknown", |t| t.name);
                write!(
                    f,
                    "material {material:08x} (technique {technique:08x}, {name}) \
                     skips texture {texture:08x} in slot {slot}"
                )
            }
            Self::Clear { material, texture } => write!(
                f,
                "material {material:08x} cut out by texture {texture:08x}'s alpha, not by its flags"
            ),
        }
    }
}

/// What `cpu`, uploaded with `materials` as they are now, is drawn without,
/// in any of its states: a material keeps what it was made with.
pub fn left_out(cpu: &CpuModel, materials: &MaterialCache) -> Vec<LeftOut> {
    let mut out = Vec::new();
    if cpu.skipped_groups > 0 {
        out.push(LeftOut::Groups(cpu.skipped_groups));
    }
    let ranges = cpu.pieces.iter().flat_map(|p| &p.ranges);
    let drawn: std::collections::HashSet<usize> = ranges.map(|r| r.2).collect();
    for (i, m) in cpu.materials.iter().enumerate() {
        let material = m.name_hash;
        if m.flags & flags::HIDDEN != 0 {
            out.push(LeftOut::Surface { material });
            continue;
        }
        if !drawn.contains(&i) {
            continue;
        }
        let base = base_texture(m);
        let uploaded = base.and_then(|t| materials.uploaded(t));
        if uploaded.is_none() {
            let texture = base.unwrap_or(0);
            out.push(LeftOut::Base { material, texture });
        }
        let told = flags::CUT_OUT | flags::BLENDED | flags::ADDITIVE;
        let technique = Technique::from_hash(m.technique);
        let refracts = technique.is_some_and(|t| t.refraction);
        let dark = technique.is_some_and(|t| t.emissive) && glow_colour(m).is_none();
        if let Some(texture) = base
            && uploaded.is_some_and(|u| u.alpha)
            && m.flags & told == 0
            && !refracts
        {
            out.push(LeftOut::Clear { material, texture });
        }
        let reads = material_textures(m);
        for (slot, &texture) in m.textures.iter().enumerate().skip(1) {
            if texture == 0 {
                continue;
            }
            // Even one that is the base texture again: the face lit by itself.
            if dark && slot == 1 {
                out.push(LeftOut::Glow { material, texture });
                continue;
            }
            if base == Some(texture) {
                continue;
            }
            if !reads.iter().any(|r| r.0 == texture) {
                out.push(LeftOut::Slot {
                    material,
                    technique: m.technique,
                    slot,
                    texture,
                });
            } else if materials.uploaded(texture).is_none() {
                out.push(LeftOut::Map { material, texture });
            }
        }
    }
    out
}

/// Whether a template named `name` is taken for a sign: its name holds
/// `sign` or `billboard`, whatever the case, `sign` not as part of
/// `signal` nor of a word starting `design` or `assign` (`GuideSign` and
/// `gassign` are signs). Words start after anything but a letter and at a
/// capital after a small letter. In doubt it is a sign: a line too many is
/// better than one missing. The words are guessed, not read from the game's
/// data.
pub fn is_sign(name: &str) -> bool {
    let text = name.as_bytes();
    let starts = |at: usize| {
        at == 0
            || !text[at - 1].is_ascii_alphabetic()
            || text[at - 1].is_ascii_lowercase() && text.get(at).is_some_and(u8::is_ascii_uppercase)
    };
    let name = name.to_ascii_lowercase();
    name.contains("billboard")
        || name.match_indices("sign").any(|(at, word)| {
            let end = at + word.len();
            let signal = name[end..].starts_with("al") && !starts(end);
            let other = !starts(at)
                && at >= 2
                && starts(at - 2)
                && matches!(name.as_bytes()[at - 2..at], [b'd', b'e'] | [b'a', b's']);
            !signal && !other
        })
}

/// The line for `model`, drawn by `owner` (who, where and at what level) of
/// the template named `template`: `None` when it is no sign's, or nothing of
/// it is left out.
pub fn line(owner: &str, template: &str, model: &GpuModel) -> Option<String> {
    if model.left_out.is_empty() || !is_sign(template) {
        return None;
    }
    let what: Vec<String> = model.left_out.iter().map(LeftOut::to_string).collect();
    Some(format!(
        "sign: {owner}, template {template:?}, model {:08x}: {}",
        model.hash,
        what.join("; ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::model::Material;
    use m2_render::NullBackend;

    fn material(name_hash: u32, flags: u16, technique: u32, textures: &[u32]) -> Material {
        Material {
            name_hash,
            constants: Default::default(),
            flags,
            textures: textures.to_vec(),
            technique,
            surface: 0,
        }
    }

    fn texture(alpha: bool) -> crate::assets::DecodedTexture {
        crate::assets::DecodedTexture {
            width: 4,
            height: 4,
            finest: (4, 4),
            mips: vec![vec![255; 64]],
            alpha,
            linear: false,
            lod_bias: 0.0,
            flags: 0,
            solid: false,
        }
    }

    /// A model of `materials`, all of them drawn but those of the flag
    /// that hides them.
    fn sign_of(materials: Vec<Material>) -> CpuModel {
        let mut cpu = crate::osprey::model();
        cpu.pieces.truncate(1);
        cpu.pieces[0].members.clear();
        cpu.pieces[0].ranges = (materials.iter().enumerate())
            .filter(|(_, m)| m.flags & flags::HIDDEN == 0)
            .map(|(i, _)| (0, 3, i))
            .collect();
        cpu.materials = materials;
        cpu.hash = 5;
        cpu
    }

    #[test]
    fn a_sign_drawn_without_a_layer_is_named_with_each_one() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        for (hash, t) in [
            (1, Some(texture(false))),
            (2, None),
            (3, Some(texture(true))),
            (4, Some(texture(false))),
        ] {
            cache.add_texture(&mut backend, hash, t.as_ref()).unwrap();
        }
        // PgDiffFP, PgDiffSpecNormFP, PgDiffEmisFP
        let (plain, bumpy, glowing) = (0x343a_f931, 0xcaef_e1fe, 0x7ed2_de27);
        let mut lit = material(0x14, 0, glowing, &[1, 4]);
        lit.constants[10] = 2.0;
        let mut cpu = sign_of(vec![
            material(0xa, 0, plain, &[1]),
            material(0xb, 0, plain, &[2]),
            material(0xc, 0, plain, &[]),
            material(0xd, 0, plain, &[1, 0, 0, 9]),
            material(0xe, 0, bumpy, &[1, 1, 2]),
            material(0xf, 0, plain, &[3]),
            material(0x10, flags::CUT_OUT, plain, &[3]),
            material(0x11, flags::HIDDEN, plain, &[1]),
            material(0x12, 0, glowing, &[1, 4]),
            material(0x13, 0, glowing, &[1, 1]),
            lit,
        ]);
        cpu.skipped_groups = 2;
        let model = GpuModel::upload(&mut backend, &mut cache, &cpu).unwrap();
        assert_eq!(
            line("prop 1", "_road_sign01", &model).unwrap(),
            "sign: prop 1, template \"_road_sign01\", model 00000005: \
             2 groups of unknown vertices not drawn; \
             material 0000000b without base texture 00000002; \
             material 0000000c names no base texture; \
             material 0000000d (technique 343af931, PgDiffFP) skips texture 00000009 in slot 3; \
             material 0000000e without map 00000002; \
             material 0000000f cut out by texture 00000003's alpha, not by its flags; \
             material 00000011 not drawn (flag 0x0800); \
             material 00000012 skips glow map 00000004 (its colour is 0); \
             material 00000013 skips glow map 00000001 (its colour is 0)"
        );
        // As the materials drawn have it: a glow only where it has a colour.
        let glows = |i: usize| (backend.material(model.material_ids()[i]).emissive).is_some();
        assert_eq!([8, 9, 10].map(glows), [false, false, true]);
        // Another object of the same faults is not a sign.
        assert_eq!(line("prop 1", "_fence01", &model), None);
        // A sign with all of its layers is not named.
        let whole = sign_of(vec![material(0xa, 0, plain, &[1])]);
        let whole = GpuModel::upload(&mut backend, &mut cache, &whole).unwrap();
        assert_eq!(line("prop 1", "_road_sign01", &whole), None);
    }

    /// A model read again at another level is named by what the new one is
    /// drawn without.
    #[test]
    fn a_model_read_again_says_what_it_lacks_now() {
        let mut backend = NullBackend::new();
        let mut cache = MaterialCache::new();
        let cpu = sign_of(vec![material(0xb, 0, 0, &[2])]);
        let mut model = GpuModel::upload(&mut backend, &mut cache, &cpu).unwrap();
        assert_eq!(model.left_out.len(), 1);
        (cache.add_texture(&mut backend, 2, Some(&texture(false)))).unwrap();
        assert!(model.swap(&mut backend, &mut cache, &cpu).unwrap());
        assert_eq!(model.left_out, []);
    }

    #[test]
    fn signs_go_by_a_word_of_their_templates_name() {
        for sign in [
            "StopSign",
            "_vz_roadsign02",
            "Sign",
            "BILLBOARD_a",
            "RoadsideSign",
            "GasSign",
            "GuideSign",
            "SideSign",
            "roadsidesign01",
            "gassign",
            "GUIDESIGN",
            "side_sign",
            "SignAlley",
            "signal_sign",
        ] {
            assert!(is_sign(sign), "{sign}");
        }
        for other in [
            "TrafficSignal",
            "designer_box",
            "BoxDesign",
            "assigned",
            "_DESIGN",
            "_fence",
            "é",
            "",
        ] {
            assert!(!is_sign(other), "{other}");
        }
    }
}
