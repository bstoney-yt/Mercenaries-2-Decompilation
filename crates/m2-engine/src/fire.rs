//! Fire areas: an object whose template has an `Ignitor` component burns
//! the bodies about it, as the 360's `RuntimeIgnitor` does.
//!
//! From the 360 code ([`docs/fidelity/damage.md`], "Fire"):
//! - `RuntimeIgnitor_Create` (0x82404728) gives such an object, as it
//!   spawns, a trigger box of half-size `Radius` about its place and a
//!   record of its `MinDamage`, `MaxDamage` and `Radius`;
//!   `RuntimeIgnitor_Remove` (0x824048C0) frees them with the object.
//! - Each frame (`RuntimeIgnitor_Step`, 0x8220D160), with the frame time
//!   above 0: both damages times the frame time; at most
//!   [`MOST_BODIES`] bodies touching the box; each one other than the
//!   fire's own object that can burn ([`burns`], `Fire_CanBurn`
//!   0x8220CB18) is hurt (0x8220CC30) by [`burn_damage`] at the distance
//!   from the fire's centre to its nearest point, nothing past `Radius`,
//!   scaled by the damage table's cell for the key `Fire` against the
//!   body's own; only more than 0 is sent.
//! - The box follows its object.
//!
//! From samples: 68 templates carry an `Ignitor` (PC data, 2026-12-09):
//! the `Fire Damage (Small)` to `(Huge)` objects (radius 1 to 4 m, 10 to
//! 150 a second) and the fire effects (`global_particle_fire*`,
//! `fx_EmitFlame*`); 160 carry `Flammable`. A fire effect's object goes
//! when its effect does: an `AutoDelete` one after its `Duration` give or
//! take its `DurationVar` (`global_particle_firelarge` 25 s +-10), any
//! other (the `_infinite` ones) never ([`crate::particles::EffectRun`]).
//!
//! The fire chatter (event 0xBB427635, once per fire, the first time it
//! hurts something within 100 m in view) is the caller's. Not ported: the
//! record 0x8322E820 a burn sends (its reader is unknown). Parts' own checks
//! (each part whose sphere reaches the fire, scaled by its own key) are
//! the caller's.
//!
//! [`docs/fidelity/damage.md`]: ../../../docs/fidelity/damage.md

use std::collections::{HashMap, HashSet};

use m2_assets::{Layer, name_hash};
use m2_math::glam::Vec3;

use crate::tuning::Table;

/// The most bodies one fire gathers a frame (0x8220D160).
pub const MOST_BODIES: usize = 32;

/// The most fire areas kept at once; past it the oldest goes. Invented: a
/// bound for fires that never go out.
pub const MOST_AREAS: usize = 256;

/// The damage key a fire hurts with (0x8A552089).
pub const FIRE_KEY: u32 = 0x8a55_2089;

/// A template's `Ignitor` (schema 0x823F4E50).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ignitor {
    /// `Radius`, metres: the trigger box's half-size, and how far it burns.
    pub radius: f32,
    /// `MinDamage` a second, at the edge.
    pub least: f32,
    /// `MaxDamage` a second, at the centre.
    pub most: f32,
}

/// A fire template: its `Ignitor`, and how long its object lives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireTemplate {
    pub ignitor: Ignitor,
    /// `Duration` and `DurationVar` of an object that deletes itself;
    /// none for one that stays.
    pub life: Option<(f32, f32)>,
}

/// Every template with an `Ignitor`, by id.
pub fn read(db: &Layer<'_>) -> HashMap<u32, FireTemplate> {
    let t = Table::new(db, "Ignitor");
    let (radius, least, most) = (
        name_hash("Radius"),
        name_hash("MinDamage"),
        name_hash("MaxDamage"),
    );
    let runs = crate::particles::template_runs(db);
    t.templates()
        .filter_map(|id| {
            let r = t.of_template(id).first()?;
            let ignitor = Ignitor {
                radius: t.float(r, radius).unwrap_or(0.0),
                least: t.float(r, least).unwrap_or(0.0),
                most: t.float(r, most).unwrap_or(0.0),
            };
            // The longest of its self-deleting runs (inferred: the object
            // goes once those are up).
            let life = runs.get(&id).and_then(|rs| {
                rs.iter()
                    .filter(|r| r.auto_delete)
                    .map(|r| (r.duration, r.var))
                    .max_by(|a, b| a.0.total_cmp(&b.0))
            });
            (ignitor.radius > 0.0).then_some((id, FireTemplate { ignitor, life }))
        })
        .collect()
}

/// The templates with a `Flammable` component (schema 0x823F4DD8, no
/// fields): their buildings burn.
pub fn flammable(db: &Layer<'_>) -> HashSet<u32> {
    Table::new(db, "Flammable").templates().collect()
}

/// A body's kind, as `Fire_CanBurn` sorts them (the physics kinds'
/// numbering).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    Prop,
    Human,
    Car,
    Tank,
    Helicopter,
    Jet,
    Boat,
    Debris,
    /// A building: burns only with `Flammable`.
    Building {
        flammable: bool,
    },
    /// Terrain, usables, winches, roads, ragdolls and the rest.
    Other,
}

/// Whether a body of kind `b` burns (`Fire_CanBurn` 0x8220CB18).
pub fn burns(b: Body) -> bool {
    match b {
        Body::Prop
        | Body::Human
        | Body::Car
        | Body::Tank
        | Body::Helicopter
        | Body::Jet
        | Body::Boat
        | Body::Debris => true,
        Body::Building { flammable } => flammable,
        Body::Other => false,
    }
}

/// What fire `ig` does in `dt` seconds to a body whose nearest point is
/// `d` metres from its centre (0x8220CC30): `MaxDamage` at the centre to
/// `MinDamage` at the edge, nothing past it.
pub fn burn_damage(ig: Ignitor, d: f32, dt: f32) -> f32 {
    if d > ig.radius || ig.radius <= 0.0 || dt <= 0.0 {
        return 0.0;
    }
    (ig.most + (ig.least - ig.most) * d / ig.radius) * dt
}

/// A fire burning in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FireArea {
    pub template: u32,
    pub at: Vec3,
    pub ignitor: Ignitor,
    /// Seconds left; none: until taken away.
    pub left: Option<f32>,
    /// The key of the source that keeps it (a held effect), and how long
    /// since it last called.
    pub held: Option<(u64, f32)>,
    /// What it rides on and where on it (an effect started on a vehicle).
    pub owner: Option<(u64, Vec3)>,
    /// The object a script started its effect on and that effect's name
    /// hash, for [`FireAreas::stop`].
    pub from: Option<(u64, u32)>,
    /// The strike of another than her lit it (kept for the port's blame).
    pub others: bool,
    /// It has hurt something: a fire is remarked on once, as it first does
    /// ([`crate::chatter_lines::FIRE`]).
    pub hurt: bool,
}

/// The fires burning.
#[derive(Clone, Debug, Default)]
pub struct FireAreas {
    pub areas: Vec<FireArea>,
}

impl FireAreas {
    /// An object of fire template `t` (`template`) comes into being at
    /// `at` (`RuntimeIgnitor_Create`); held by source `hold`, only when
    /// that source isn't keeping one of this template already, which it
    /// then moves to `at`. `rand` is a draw from 0 to 1 for its life. The
    /// fire, so started or moved.
    pub fn start(
        &mut self,
        template: u32,
        t: &FireTemplate,
        at: Vec3,
        owner: Option<(u64, Vec3)>,
        hold: Option<u64>,
        rand: f32,
    ) -> &mut FireArea {
        if let Some(key) = hold
            && let Some(i) = self
                .areas
                .iter()
                .position(|a| a.template == template && a.held.is_some_and(|(k, _)| k == key))
        {
            let a = &mut self.areas[i];
            a.at = at;
            a.held = Some((key, 0.0));
            return a;
        }
        if self.areas.len() >= MOST_AREAS {
            self.areas.remove(0);
        }
        self.areas.push(FireArea {
            template,
            at,
            ignitor: t.ignitor,
            left: t
                .life
                .filter(|_| hold.is_none())
                .map(|(d, var)| (d + (0.5 - rand) * 2.0 * var).max(0.0)),
            held: hold.map(|k| (k, 0.0)),
            owner,
            from: None,
            others: false,
            hurt: false,
        });
        let last = self.areas.len() - 1;
        &mut self.areas[last]
    }

    /// The effect named `effect` that a script started on object `owner`
    /// is stopped, or with none every one on it, the object being taken
    /// away: its fires go at once, and those of what it links. In the 360
    /// code `StopEmitter` (0x8222FD78) queues the effect's object for
    /// removal, the removal takes what is linked to it along (0x82409E30),
    /// and each one's ignitor goes with it (`RuntimeIgnitor_Remove`
    /// 0x824048C0). How many went.
    pub fn stop(&mut self, owner: u64, effect: Option<u32>) -> usize {
        let before = self.areas.len();
        self.areas.retain(|a| {
            a.from
                .is_none_or(|(o, e)| o != owner || effect.is_some_and(|x| x != e))
        });
        before - self.areas.len()
    }

    /// Runs on by `dt`: those whose life is up go (`RuntimeIgnitor_Remove`),
    /// and those held whose source stopped calling
    /// [`HOLD`](crate::particles::HOLD) ago; those on an owner follow it
    /// (`place` gives the owner's place and turn, none once it is gone,
    /// taking its fires with it).
    pub fn step(&mut self, dt: f32, place: &dyn Fn(u64) -> Option<(Vec3, m2_math::glam::Quat)>) {
        self.areas.retain_mut(|a| {
            if let Some(left) = a.left.as_mut() {
                *left -= dt;
                if *left <= 0.0 {
                    return false;
                }
            }
            if let Some((_, since)) = a.held.as_mut() {
                *since += dt;
                if *since > crate::particles::HOLD {
                    return false;
                }
            }
            if let Some((owner, local)) = a.owner {
                match place(owner) {
                    Some((at, turn)) => a.at = at + turn * local,
                    None => return false,
                }
            }
            true
        });
    }
}

/// Of `bodies` (each an id, its kind and its nearest point to the fire,
/// in the order they are found), at most [`MOST_BODIES`] inside fire
/// `a`'s box are burnt: each that burns, other than the fire's own
/// object `own`, with what [`burn_damage`] gives in `dt`, times `scale`
/// of it (the damage table's `Fire` cell for it), when that is above 0.
pub fn burnt<K: Copy + PartialEq>(
    a: &FireArea,
    bodies: impl IntoIterator<Item = (K, Body, Vec3)>,
    own: Option<K>,
    scale: impl Fn(K) -> f32,
    dt: f32,
) -> Vec<(K, f32)> {
    let r = a.ignitor.radius;
    bodies
        .into_iter()
        .filter(|&(_, _, p)| {
            let o = (p - a.at).abs();
            o.x <= r && o.y <= r && o.z <= r
        })
        .take(MOST_BODIES)
        .filter(|&(k, b, _)| Some(k) != own && burns(b))
        .filter_map(|(k, _, p)| {
            let hurt = burn_damage(a.ignitor, p.distance(a.at), dt) * scale(k);
            (hurt > 0.0).then_some((k, hurt))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_math::glam::Quat;

    const LARGE: Ignitor = Ignitor {
        radius: 2.0,
        least: 10.0,
        most: 150.0,
    };

    // `Fire Damage (Large)`: 150 a second at the centre to 10 at its 2 m
    // edge, linear, nothing past it.
    #[test]
    fn a_fire_burns_most_at_its_centre_and_least_at_its_edge() {
        assert_eq!(burn_damage(LARGE, 0.0, 1.0), 150.0);
        assert_eq!(burn_damage(LARGE, 1.0, 1.0), 80.0);
        assert_eq!(burn_damage(LARGE, 2.0, 0.5), 5.0);
        assert_eq!(burn_damage(LARGE, 2.01, 1.0), 0.0);
        assert_eq!(burn_damage(LARGE, 0.0, 0.0), 0.0);
    }

    #[test]
    fn the_fire_key_is_the_name_fire() {
        assert_eq!(name_hash("Fire"), FIRE_KEY);
    }

    #[test]
    fn what_burns_is_the_360_s_kind_table() {
        for b in [Body::Prop, Body::Human, Body::Car, Body::Boat, Body::Debris] {
            assert!(burns(b));
        }
        assert!(!burns(Body::Other));
        assert!(!burns(Body::Building { flammable: false }));
        assert!(burns(Body::Building { flammable: true }));
    }

    // Inside the box only, at most 32 gathered, its own object and what
    // can't burn spared, scaled by each one's cell, nothing at 0.
    #[test]
    fn a_fire_burns_what_is_in_its_box() {
        let a = FireArea {
            template: 1,
            at: Vec3::ZERO,
            ignitor: LARGE,
            left: None,
            held: None,
            owner: None,
            from: None,
            others: false,
            hurt: false,
        };
        let bodies = [
            (1, Body::Human, Vec3::new(1.0, 0.0, 0.0)),
            (2, Body::Human, Vec3::new(0.0, 0.0, 3.0)),
            (3, Body::Other, Vec3::ZERO),
            (4, Body::Car, Vec3::ZERO),
            (5, Body::Tank, Vec3::new(0.5, 0.0, 0.0)),
        ];
        let hurt = burnt(&a, bodies, Some(4), |k| if k == 5 { 0.0 } else { 0.5 }, 1.0);
        assert_eq!(hurt, vec![(1, 40.0)]);
        // A corner of the box past the radius: gathered, not hurt.
        let corner = [(9, Body::Human, Vec3::new(1.9, 1.9, 0.0))];
        assert!(burnt(&a, corner, None, |_| 1.0, 1.0).is_empty());
        let many: Vec<_> = (0..40).map(|k| (k, Body::Human, Vec3::ZERO)).collect();
        assert_eq!(burnt(&a, many, None, |_| 1.0, 1.0).len(), MOST_BODIES);
    }

    // A self-deleting fire lives its duration give or take its var; one
    // held lives while its source calls; one on an owner follows it.
    #[test]
    fn fires_live_as_their_objects_do() {
        let t = FireTemplate {
            ignitor: LARGE,
            life: Some((25.0, 10.0)),
        };
        let mut f = FireAreas::default();
        f.start(1, &t, Vec3::ZERO, None, None, 0.0);
        assert_eq!(f.areas[0].left, Some(35.0));
        f.start(2, &t, Vec3::ZERO, None, Some(7), 0.5);
        f.start(2, &t, Vec3::X, None, Some(7), 0.5);
        assert_eq!(f.areas.len(), 2);
        assert_eq!(f.areas[1].at, Vec3::X);
        f.start(
            3,
            &FireTemplate { life: None, ..t },
            Vec3::ZERO,
            Some((9, Vec3::Y)),
            None,
            0.5,
        );
        let place = |k: u64| (k == 9).then_some((Vec3::new(5.0, 0.0, 0.0), Quat::IDENTITY));
        f.step(0.5, &place);
        assert_eq!(f.areas.len(), 3);
        assert_eq!(f.areas[2].at, Vec3::new(5.0, 1.0, 0.0));
        f.step(1.0, &place);
        assert_eq!(
            f.areas.iter().map(|a| a.template).collect::<Vec<_>>(),
            [1, 3]
        );
        f.step(40.0, &|_| None);
        assert!(f.areas.is_empty());
    }
}
