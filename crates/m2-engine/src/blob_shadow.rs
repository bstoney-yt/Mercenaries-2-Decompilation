//! The soft dark patch the game lays under people and vehicles: the
//! `BlobShadow` component and the box it is projected in.
//!
//! From the 360 code:
//! - **The record** (reader 0x823F4680): `Texture`, `Translation`,
//!   `Scale`, `ScaleRelativeToBBox` and `Darkness`. An object made with
//!   one hands it to its model's renderable (0x823FCB98 ->
//!   `ModelRenderable_Setup` 0x821C74D0): no patch without a texture, and
//!   a `Scale` with next to no length (its square under 1e-4, 0x820B7A44)
//!   counts as 1, 1, 1.
//! - **The box** (0x821C4A08): a unit cube centred `Translation` from the
//!   middle of the foot of the model's bounds, `Scale` metres large;
//!   with `ScaleRelativeToBBox` its x and z are shares of the bounds'
//!   width and length instead, its height still metres. It goes where the
//!   object's transform puts it.
//! - A person who rides in or on a vehicle has none
//!   (`Rider_SyncInVehicleFlag` 0x8229B478).
//!
//! What the box does to the picture is the renderer's
//! (`m2_render::BlobBox`).
//!
//! From samples (the 360's template database): 105 records for 956
//! templates. Every person has the same one, a metre each way; cars,
//! trucks, tanks, bikes, helicopters and trailers have theirs relative to
//! their bounds.
//!
//! Ours: records are found by the object's model rather than its
//! template, because what is drawn here knows its model. In the 360's
//! data 263 of the 266 models with a record have a single one.

use std::collections::HashMap;

use m2_assets::layer::{Component, Layer};
use m2_assets::name_hash;
use m2_math::glam::{Mat4, Vec3};

use crate::tuning::Table;

/// A `Scale` whose squared length is under this is 1, 1, 1 (0x820B7A44).
const NO_SCALE: f32 = 1.0e-4;

/// One `BlobShadow` record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlobShadow {
    /// The patch's texture, by name hash.
    pub texture: u32,
    pub translation: Vec3,
    pub scale: Vec3,
    /// `scale`'s x and z are shares of the model's bounds.
    pub relative: bool,
    pub darkness: f32,
}

impl BlobShadow {
    /// The box it is projected in, from the unit cube (-0.5 to 0.5) to the
    /// space of a model with `bounds`.
    pub fn place(&self, bounds: (Vec3, Vec3)) -> Mat4 {
        let (lo, hi) = bounds;
        let size = if self.relative {
            let across = hi - lo;
            Vec3::new(
                self.scale.x * across.x,
                self.scale.y,
                self.scale.z * across.z,
            )
        } else {
            self.scale
        };
        let foot = Vec3::new((lo.x + hi.x) * 0.5, lo.y, (lo.z + hi.z) * 0.5);
        Mat4::from_translation(foot + self.translation) * Mat4::from_scale(size)
    }
}

/// Each template's record, by id, where it gives one with a texture.
pub fn templates(db: &Layer<'_>) -> HashMap<u32, BlobShadow> {
    db.component("BlobShadow").map(records).unwrap_or_default()
}

fn records(c: &Component<'_>) -> HashMap<u32, BlobShadow> {
    let t = Table::of(c);
    t.templates()
        .filter_map(|id| {
            let r = t.kept(id)?;
            let texture = t.word(r, name_hash("Texture"))?;
            let scale = Vec3::from(t.vector(r, name_hash("Scale"))?);
            Some((
                id,
                BlobShadow {
                    texture,
                    translation: Vec3::from(t.vector(r, name_hash("Translation"))?),
                    scale: if scale.length_squared() < NO_SCALE {
                        Vec3::ONE
                    } else {
                        scale
                    },
                    relative: t.word(r, name_hash("ScaleRelativeToBBox"))? != 0,
                    darkness: t.float(r, name_hash("Darkness"))?,
                },
            ))
        })
        .filter(|(_, b)| b.texture != 0)
        .collect()
}

/// `templates`' records by the model each template names (`model_of`, by
/// template id). Of several records for one model, that of the template
/// with the lowest id, so that it is always the same one.
pub fn by_model(
    templates: &HashMap<u32, BlobShadow>,
    model_of: &HashMap<u32, u32>,
) -> HashMap<u32, BlobShadow> {
    let mut ids: Vec<u32> = templates.keys().copied().collect();
    ids.sort_unstable();
    let mut out = HashMap::new();
    for id in ids {
        if let Some(&model) = model_of.get(&id).filter(|&&m| m != 0) {
            out.entry(model).or_insert(templates[&id]);
        }
    }
    out
}

/// The record under people: that of the `humans` template (those with
/// `_HumanPhysics`) with the lowest id that has one. From samples: they all
/// have the same.
pub fn person<'a>(
    templates: &HashMap<u32, BlobShadow>,
    humans: impl Iterator<Item = &'a u32>,
) -> Option<BlobShadow> {
    humans
        .filter(|id| templates.contains_key(id))
        .min()
        .map(|id| templates[id])
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::layer::Field;

    fn field(name: &str, offset: u16) -> Field {
        Field {
            name_hash: name_hash(name),
            ty: 0,
            unk_0x08: 0,
            offset,
            bit_shift: 0,
            bit_width: 0,
        }
    }

    /// A record in the game's order: texture, translation, scale,
    /// relative, darkness.
    fn record(texture: u32, scale: [f32; 3], relative: u32) -> Vec<u8> {
        let mut r = texture.to_le_bytes().to_vec();
        for f in [0.25f32, 0.0, 0.5].iter().chain(&scale) {
            r.extend(f.to_le_bytes());
        }
        r.extend(relative.to_le_bytes());
        r.extend(0.85f32.to_le_bytes());
        r
    }

    #[test]
    fn records_are_read_shared_by_their_templates() {
        // Two groups: templates 7 and 9 share the first record; the second
        // names no texture. A third has no scale.
        let mut data = Vec::new();
        for (ids, r) in [
            (&[7u32, 9][..], record(0xabc, [1.2, 1.0, 1.5], 1)),
            (&[8][..], record(0, [1.0; 3], 0)),
            (&[5][..], record(0xdef, [0.0; 3], 0)),
        ] {
            data.extend((ids.len() as u32).to_le_bytes());
            for id in ids {
                data.extend(id.to_le_bytes());
            }
            data.extend(r);
        }
        let c = Component {
            name: "BlobShadow",
            hash: name_hash("BlobShadow"),
            version: 6,
            count: 3,
            flags: 0,
            record_size: 0x24,
            fields: vec![
                field("Texture", 0),
                field("Translation", 4),
                field("Scale", 0x10),
                field("ScaleRelativeToBBox", 0x1c),
                field("Darkness", 0x20),
            ],
            data: &data,
            grouped: true,
        };
        let t = records(&c);
        assert_eq!(t.len(), 3, "{t:?}");
        assert_eq!(t[&7], t[&9]);
        assert_eq!(
            t[&7],
            BlobShadow {
                texture: 0xabc,
                translation: Vec3::new(0.25, 0.0, 0.5),
                scale: Vec3::new(1.2, 1.0, 1.5),
                relative: true,
                darkness: 0.85,
            }
        );
        assert_eq!(t[&5].scale, Vec3::ONE);
        // By model: 5 and 7 name the same one, 9 its own, 8 has none.
        let models = HashMap::from([(5, 50), (7, 50), (8, 80), (9, 90)]);
        let m = by_model(&t, &models);
        assert_eq!(m.len(), 2);
        assert_eq!((m[&50].texture, m[&90].texture), (0xdef, 0xabc));
        // Under people: the lowest template of theirs that has one.
        assert_eq!(person(&t, [9, 8, 7].iter()), Some(t[&7]));
        assert_eq!(person(&t, [8].iter()), None);
    }

    #[test]
    fn the_box_stands_about_the_foot_of_the_model() {
        let bounds = (Vec3::new(-2.0, 0.5, -3.0), Vec3::new(1.0, 4.0, 5.0));
        let mut b = BlobShadow {
            texture: 1,
            translation: Vec3::new(0.0, 0.1, 0.5),
            scale: Vec3::new(1.2, 1.0, 1.5),
            relative: true,
            darkness: 1.0,
        };
        let corners = |b: &BlobShadow| {
            let m = b.place(bounds);
            (
                m.transform_point3(Vec3::splat(-0.5)),
                m.transform_point3(Vec3::splat(0.5)),
            )
        };
        // 3 m wide and 8 m long: 3.6 and 12 m, a metre high however tall
        // the model is, about (-0.5, 0.6, 1.5).
        let (lo, hi) = corners(&b);
        assert!(lo.abs_diff_eq(Vec3::new(-2.3, 0.1, -4.5), 1e-4), "{lo}");
        assert!(hi.abs_diff_eq(Vec3::new(1.3, 1.1, 7.5), 1e-4), "{hi}");
        // In metres.
        b.relative = false;
        let (lo, hi) = corners(&b);
        assert!((hi - lo).abs_diff_eq(b.scale, 1e-4), "{lo} {hi}");
    }
}
