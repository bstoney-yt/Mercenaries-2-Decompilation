//! The speed a template sends its objects off at: its `InitialVelocity`
//! component.
//!
//! From the 360 code: a record (table 0x83651A04, loader 0x823A0A80) is
//! four vectors, in the order its slow reader (0x823EA300) names them:
//! `LinearVelocity`, `LinearVelocityLocalSpace`, `AngularVelocity` and
//! `AngularVelocityLocalSpace`. When an object's physics actor gets its
//! bodies for the first time (0x821831B0, which every kind's activation
//! calls: a car's is 0x823FDB60), 0x82186C58 looks the record up under the
//! object, else under its template (0x823DAF68), and adds each vector that
//! is not zero to the body's velocity or spin, those in local space turned
//! by the object's own transform first.
//!
//! From samples (the 360's template database): six templates have one.
//! Four are the weapons wager's cars (`L300 (Fling Forward)`, `R90 (Fling
//! Right)`, `R90 (Fling Left)`, `L300 (Fling Backward)`), which its script
//! only spawns: this record is all that sends them flying. The other two
//! are props, one with a slight spin, one all zero.

use std::collections::HashMap;

use m2_assets::layer::Layer;
use m2_assets::name_hash;
use m2_math::glam::{Quat, Vec3};

use crate::physics::MAX_ANGULAR_SPEED;
use crate::tuning::Table;

/// A template's `InitialVelocity`: m/s and radians a second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InitialVelocity {
    pub linear: Vec3,
    pub linear_local: Vec3,
    pub angular: Vec3,
    pub angular_local: Vec3,
}

impl InitialVelocity {
    /// The velocity and spin, in the world, it gives an object made at
    /// rest and turned by `rotation`; `None` where it gives neither.
    ///
    /// The spin is held to [`MAX_ANGULAR_SPEED`], the cap the 360's body
    /// builder puts on the bodies it makes (0x8216A400): the wager's cars
    /// ask for 15 radians a second.
    pub fn launch(&self, rotation: Quat) -> Option<(Vec3, Vec3)> {
        let velocity = self.linear + rotation * self.linear_local;
        let spin = self.angular + rotation * self.angular_local;
        if !velocity.is_finite() || !spin.is_finite() {
            return None;
        }
        (velocity != Vec3::ZERO || spin != Vec3::ZERO)
            .then(|| (velocity, spin.clamp_length_max(MAX_ANGULAR_SPEED)))
    }
}

/// Each template's `InitialVelocity`, by id.
pub fn read(db: &Layer<'_>) -> HashMap<u32, InitialVelocity> {
    let t = Table::new(db, "InitialVelocity");
    let vector = |record: &[u8], field: &str| {
        t.vector(record, name_hash(field))
            .map_or(Vec3::ZERO, Vec3::from)
    };
    t.templates()
        .filter_map(|id| {
            let r = t.kept(id)?;
            Some((
                id,
                InitialVelocity {
                    linear: vector(r, "LinearVelocity"),
                    linear_local: vector(r, "LinearVelocityLocalSpace"),
                    angular: vector(r, "AngularVelocity"),
                    angular_local: vector(r, "AngularVelocityLocalSpace"),
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::layer::{Component, Field};

    /// Each named field is read into its own vector, wherever the schema
    /// puts it (made-up values).
    #[test]
    fn a_templates_four_vectors_are_read_by_their_names() {
        let names = [
            "AngularVelocityLocalSpace",
            "LinearVelocity",
            "AngularVelocity",
            "LinearVelocityLocalSpace",
        ];
        let field = |(i, name): (usize, &&str)| Field {
            ty: 10,
            name_hash: name_hash(name),
            unk_0x08: 0,
            offset: 12 * i as u16,
            bit_shift: 0,
            bit_width: 0,
        };
        // One group of one template, its record 1.0 to 12.0.
        let mut data = Vec::new();
        data.extend(1u32.to_le_bytes());
        data.extend(7u32.to_le_bytes());
        for i in 1..=12u8 {
            data.extend(f32::from(i).to_le_bytes());
        }
        let db = Layer {
            header: [0; 2],
            enums: &[],
            components: vec![Component {
                name: "InitialVelocity",
                hash: 0,
                version: 0,
                count: 1,
                flags: 0,
                record_size: 0x30,
                fields: names.iter().enumerate().map(field).collect(),
                data: &data,
                grouped: true,
            }],
            flgt: 0,
            flags: &[],
            uniq: &[],
        };
        let read = read(&db);
        assert_eq!(
            read[&7],
            InitialVelocity {
                angular_local: Vec3::new(1.0, 2.0, 3.0),
                linear: Vec3::new(4.0, 5.0, 6.0),
                angular: Vec3::new(7.0, 8.0, 9.0),
                linear_local: Vec3::new(10.0, 11.0, 12.0),
            }
        );
        assert_eq!(read.len(), 1);
    }

    #[test]
    fn local_vectors_turn_with_the_object_the_worlds_do_not() {
        let quarter = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let v = InitialVelocity {
            linear: Vec3::X,
            linear_local: Vec3::new(0.0, 2.0, 3.0),
            angular: Vec3::Y,
            angular_local: Vec3::Z,
        };
        let (velocity, spin) = v.launch(quarter).unwrap();
        assert!(
            velocity.distance(Vec3::new(4.0, 2.0, 0.0)) < 1e-5,
            "{velocity}"
        );
        assert!(spin.distance(Vec3::new(1.0, 1.0, 0.0)) < 1e-5, "{spin}");
        // All zero, as one prop's record is: nothing to give.
        assert_eq!(InitialVelocity::default().launch(quarter), None);
        // More spin than the 360's bodies may have.
        let fast = InitialVelocity {
            angular: Vec3::Y * 15.0,
            ..Default::default()
        };
        let (_, spin) = fast.launch(quarter).unwrap();
        assert!((spin.y - MAX_ANGULAR_SPEED).abs() < 1e-4, "{spin}");
    }
}
