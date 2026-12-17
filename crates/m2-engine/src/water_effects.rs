//! A vehicle's spray and wakes: the effects its template's
//! `EffectVelocityControl` records show while it moves through water.
//!
//! # Provenance
//!
//! From the 360 code: as the vehicle wakes, each record is copied to a
//! table with both its speeds squared (0x82404D80, table 0x83658698). Once
//! a frame 0x82257B70 goes through that table. A record's effect shows
//! while more than a tenth of its owner ([`IN_WATER`], 0x820BB468) is in
//! the water (its main body's +0x50) and the square of the owner's
//! velocity (its physics' +0x4C) is over the least and under the most.
//! The first time, the effect template is spawned and linked to the
//! record's hardpoint (the link table, 0x83656008); after that its
//! strength is set to 1 while it shows and 0 while it doesn't. The step
//! doesn't read `ShowOnlyInWater`: none shows on land.
//!
//! A boat's share in the water is its floats' (0x82188560 copies the boat
//! action's +0x154 each step: [`crate::Physics::boat_in_water`]);
//! anything else's is the water action's (0x821A7608:
//! [`crate::durability::submerged_share`]).
//!
//! From samples: 766 templates have 2325 records. A boat has 9 to 22, at
//! its nodes, in bands of speed (a RIB's 0.5 to 9, 7.5 to 28 and 22 to
//! 100 m/s); a car such as the CRX has one, from 1 to 10 m/s, that names
//! no node. Inferred: that one sits at the car's own place, where its
//! template is spawned before it is linked.

use m2_assets::layer::Layer;
use m2_assets::name_hash;
use m2_math::glam::Mat4;
use std::collections::HashMap;

use crate::tuning::Table;

/// The share of a vehicle in the water over which its effects show.
pub const IN_WATER: f32 = 0.1;

/// The field naming its effect template, by name hash (name unknown; the
/// word at +0, which 0x82257B70 spawns).
const EFFECT: u32 = 0x43ac_6115;

/// An `EffectVelocityControl` record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterEffect {
    /// The effect template it shows, by id ([`EFFECT`]).
    pub effect: u32,
    /// The model's node it sits at, by name hash (`HardPointName`); 0:
    /// the vehicle's own place.
    pub node: u32,
    /// The speeds it shows between, m/s (`MinVelocity`, `MaxVelocity`).
    pub min: f32,
    pub max: f32,
}

impl WaterEffect {
    /// Whether it shows on a vehicle with `share` of it in the water,
    /// going at `speed`, m/s.
    pub fn shows(&self, share: f32, speed: f32) -> bool {
        share > IN_WATER && speed > self.min && speed < self.max
    }

    /// Where it sits on a model whose nodes are `names`, at `rest` on it
    /// (None: the model lacks its node).
    pub fn place(&self, names: &[u32], rest: &[Mat4]) -> Option<Mat4> {
        if self.node == 0 {
            return Some(Mat4::IDENTITY);
        }
        let i = names.iter().position(|&n| n == self.node)?;
        rest.get(i).copied()
    }
}

/// Each template's records, by template id.
pub fn read(db: &Layer<'_>) -> HashMap<u32, Vec<WaterEffect>> {
    let t = Table::new(db, "EffectVelocityControl");
    let (effect, node, min, max) = (
        EFFECT,
        name_hash("HardPointName"),
        name_hash("MinVelocity"),
        name_hash("MaxVelocity"),
    );
    t.templates()
        .map(|id| {
            let all: Vec<WaterEffect> = t
                .of_template(id)
                .iter()
                .filter_map(|r| {
                    Some(WaterEffect {
                        effect: t.word(r, effect).filter(|&e| e != 0)?,
                        node: t.word(r, node)?,
                        min: f32::from_bits(t.word(r, min)?),
                        max: f32::from_bits(t.word(r, max)?),
                    })
                })
                .collect();
            (id, all)
        })
        .filter(|(_, all)| !all.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A RIB's side spray, as its record has it.
    #[test]
    fn spray_shows_between_its_speeds_and_only_in_water() {
        let spray = WaterEffect {
            effect: 0x8000_9554,
            node: 1,
            min: 7.5,
            max: 28.0,
        };
        assert!(spray.shows(1.0, 15.0));
        assert!(!spray.shows(1.0, 0.0), "still");
        assert!(!spray.shows(1.0, 7.5), "over its least speed, not at it");
        assert!(!spray.shows(1.0, 28.0), "under its most, not at it");
        assert!(!spray.shows(0.1, 15.0), "over a tenth in, not at it");
        assert!(!spray.shows(0.0, 15.0), "on land");
    }

    #[test]
    fn one_that_names_no_node_sits_at_the_vehicles_place() {
        let mut e = WaterEffect {
            effect: 1,
            node: 0,
            min: 1.0,
            max: 10.0,
        };
        let bow = Mat4::from_translation(m2_math::glam::Vec3::Z);
        assert_eq!(e.place(&[7], &[bow]), Some(Mat4::IDENTITY));
        e.node = 7;
        assert_eq!(e.place(&[7], &[bow]), Some(bow));
        e.node = 8;
        assert_eq!(e.place(&[7], &[bow]), None);
    }
}
