//! Goods kept on their own side of a load bed's floor and walls.
//!
//! Goods ride a vehicle as loose bodies on the bed's own collision
//! ([`Physics::add_bed`]), at whatever speed it goes, so how far one moves
//! in the world says nothing of whether it meets the bed: what counts is
//! how far it moves past the bed. A truck that hits a wall at 25 m/s stops
//! in one step, and its goods come on by up to 0.4 m in the next, further
//! than a side wall is thick. Rapier's own continuous collision sweeps the
//! two world motions and let goods out through the walls
//! ([`Physics::add_cargo`]), so a truck and its goods are never swept by it
//! against each other ([`Physics::goods_riding`]).
//!
//! Here each is swept in the bed's own space instead, from where it was
//! before the step to where the step left it, stopped at the first face it
//! meets and slid along it. Nothing is thrown: a good only loses the speed
//! it had into that face. What sends goods off the bed is their contacts
//! with it and with each other.
//!
//! Invented as a method. The 360 has a sweep of its own for fast bodies
//! (0x821A0E90, 0x821A0C00, [`Sweep`]), which casts along the body's world
//! motion and limits its next move by the plane it met; how that limit
//! treats a plane that moves with a truck is not decoded.

use super::*;
use rapier3d::geometry::BoundingVolume;
use rapier3d::parry::query::{ShapeCastOptions, cast_shapes};

/// How much smaller than its box, each side, a good is swept as, metres:
/// one resting on the bed or against a wall, sunk in as deep as Rapier lets
/// a contact be, is not in the way of itself. Invented.
const SKIN: f32 = 0.03;

/// How far a good must move past the bed in a step to be swept, metres:
/// under it the shrunk box can't get past a face its own contacts hold it
/// at. Invented.
const LEAST_MOVE: f32 = 0.03;

/// How far off a face a swept good is stopped, metres. Invented.
const CLEAR: f32 = 1.0e-3;

/// How many faces one good is stopped at in a step before it is left where
/// it was on the bed: a corner's three and one more. Invented.
const MOST_FACES: usize = 4;

/// A good near a load bed, as it was before a step.
pub(super) struct Riding {
    good: r::RigidBodyHandle,
    chassis: r::RigidBodyHandle,
    /// Where it was in the chassis's space.
    at: r::Pose,
}

impl Physics {
    /// The vehicles with a load bed, each by its chassis, and the bed's
    /// colliders.
    fn load_beds(&self) -> Vec<(r::RigidBodyHandle, Vec<r::ColliderHandle>)> {
        (self.vehicles.iter().flatten())
            .filter(|v| v.bed)
            .map(|v| (v.controller.chassis, self.bed_pieces(v.controller.chassis)))
            .collect()
    }

    fn bed_pieces(&self, chassis: r::RigidBodyHandle) -> Vec<r::ColliderHandle> {
        let bed = |c: &r::Collider| c.collision_groups().memberships == BED;
        (self.world.bodies.get(chassis).into_iter())
            .flat_map(|b| b.colliders().iter().copied())
            .filter(|&c| self.world.colliders.get(c).is_some_and(bed))
            .collect()
    }

    /// The awake goods whose box meets a load bed's, before a step.
    ///
    /// Each has continuous collision on just while its vehicle has: Rapier
    /// sweeps neither of two such bodies against the other, nor two that
    /// both have it off. A truck that has it on and goods that don't would
    /// be stopped each step by its own load, which touches it: with a solid
    /// bed it crept on at a metre a second, still at 25 m/s by its
    /// velocity, and its goods flew off. What stands fixed Rapier sweeps any
    /// fast body against, goods on or off a bed with them.
    pub(super) fn goods_riding(&mut self) -> Vec<Riding> {
        let mut out = Vec::new();
        if self.cargo_bodies.is_empty() {
            return out;
        }
        let beds = self.load_beds();
        let w = &mut self.world;
        for &good in &self.cargo_bodies {
            let Some(b) = w.bodies.get(good).filter(|b| !b.is_sleeping()) else {
                continue;
            };
            let mut swept = false;
            for (chassis, pieces) in &beds {
                let chassis = *chassis;
                let Some(truck) = w.bodies.get(chassis) else {
                    continue;
                };
                let room = (pieces.iter())
                    .filter_map(|&c| w.colliders.get(c))
                    .map(|c| c.compute_aabb())
                    .reduce(|a, b| a.merged(&b));
                let Some(room) = room else { continue };
                let near = (b.colliders().iter())
                    .filter_map(|&c| w.colliders.get(c))
                    .any(|c| c.compute_aabb().intersects(&room));
                if near {
                    swept |= truck.is_ccd_enabled();
                    let at = truck.position().inv_mul(b.position());
                    out.push(Riding { good, chassis, at });
                }
            }
            if b.is_ccd_enabled() != swept
                && let Some(b) = w.bodies.get_mut(good)
            {
                b.enable_ccd(swept);
            }
        }
        out
    }

    /// Stops each of `riding` that the last step took into a face of its bed
    /// or past it at that face, slid along it, and takes off the speed it
    /// had into it.
    pub(super) fn hold_goods_out_of_beds(&mut self, riding: &[Riding]) {
        for ride in riding {
            if let Some((place, velocity)) = self.held_at_bed(ride)
                && let Some(b) = self.world.bodies.get_mut(ride.good)
            {
                b.set_position(place, true);
                b.set_linvel(velocity, true);
            }
        }
    }

    /// Where the bed of `ride` stops its good and the velocity it leaves
    /// it, if it met a face of it in the last step.
    fn held_at_bed(&self, ride: &Riding) -> Option<(r::Pose, r::Vector)> {
        let w = &self.world;
        let (truck, good) = (w.bodies.get(ride.chassis)?, w.bodies.get(ride.good)?);
        let bed: Vec<(r::Pose, &dyn r::Shape)> = (self.bed_pieces(ride.chassis).into_iter())
            .filter_map(|c| w.colliders.get(c))
            .map(|c| {
                let place = c.position_wrt_parent().copied().unwrap_or_default();
                (place, c.shape())
            })
            .collect();
        let bounds = (good.colliders().iter())
            .filter_map(|&c| w.colliders.get(c))
            .map(|c| {
                let place = c.position_wrt_parent().copied().unwrap_or_default();
                c.shape().compute_aabb(&place)
            })
            .reduce(|a, b| a.merged(&b))?;
        let half = (bounds.half_extents() - r::Vector::splat(SKIN)).max(r::Vector::splat(0.01));
        let shape = r::Cuboid::new(half);

        // Its box's middle on the truck, before the step and after.
        let now = truck.position().inv_mul(good.position());
        let (start, end) = (ride.at * bounds.center(), now * bounds.center());
        if (end - start).length() < LEAST_MOVE {
            return None;
        }
        let from = r::Pose::from_parts(start, ride.at.rotation);
        let options = ShapeCastOptions {
            max_time_of_impact: 1.0,
            target_distance: 0.0,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        // The first face in the way to `to`: which way it faces, and how
        // far past it `to` is.
        let meets = |to: r::Vector| {
            let go = to - start;
            (bed.iter())
                .filter_map(|(place, piece)| {
                    let still = r::Vector::ZERO;
                    let hit = cast_shapes(place, still, *piece, &from, go, &shape, options);
                    let hit = hit.ok()??;
                    let out = place.rotation * hit.normal1;
                    let into = -go.dot(out);
                    (into > 0.0 && out.is_finite()).then_some((hit.time_of_impact, out, into))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(when, out, into)| (out, into * (1.0 - when) + CLEAR))
        };
        let mut stop = end;
        let mut faces: Vec<r::Vector> = Vec::new();
        while let Some((out, past)) = meets(stop) {
            faces.push(out);
            if faces.len() > MOST_FACES {
                stop = start;
                break;
            }
            stop += out * past;
        }
        if faces.is_empty() {
            return None;
        }

        let turn = truck.position().rotation;
        let bed_moves = truck.velocity_at_point(good.center_of_mass());
        let mut past_bed = good.linvel() - bed_moves;
        for out in faces {
            let out = turn * out;
            past_bed -= out * past_bed.dot(out).min(0.0);
        }
        let place = r::Pose::from_parts(now.translation + (stop - end), now.rotation);
        Some((*truck.position() * place, bed_moves + past_bed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    /// The test truck's bed, chassis space: its floor's top, its walls' top,
    /// the walls' inner faces to its sides, back and front, and how thick
    /// floor and walls are. Solid pieces under and round the load, as the
    /// game's trucks have them; the sizes are invented.
    const FLOOR: f32 = 0.9;
    const TOP: f32 = 1.5;
    const SIDE: f32 = 0.95;
    const BACK: f32 = -2.9;
    const FRONT: f32 = -0.2;
    const THICK: f32 = 0.2;

    /// The road's half length, metres, and the wall across it.
    const ROAD: f32 = 400.0;
    const WALL: StaticKey = StaticKey::Object(7);

    fn block(lo: Vec3, hi: Vec3) -> Vec<Vec3> {
        (0..8)
            .map(|k| {
                let pick = |bit: usize, a: f32, b: f32| if k & bit == 0 { a } else { b };
                Vec3::new(
                    pick(1, lo.x, hi.x),
                    pick(2, lo.y, hi.y),
                    pick(4, lo.z, hi.z),
                )
            })
            .collect()
    }

    /// The truck's own solid pieces: what it collides by and what its load
    /// lies on, as [`crate::vehicle::load_bed`] gives them.
    fn pieces() -> Vec<Vec<Vec3>> {
        let (out, low) = (SIDE + THICK, FLOOR - THICK);
        vec![
            block(Vec3::new(-out, low, BACK), Vec3::new(out, FLOOR, FRONT)),
            block(Vec3::new(-out, low, BACK), Vec3::new(-SIDE, TOP, FRONT)),
            block(Vec3::new(SIDE, low, BACK), Vec3::new(out, TOP, FRONT)),
            block(
                Vec3::new(-out, low, BACK - THICK),
                Vec3::new(out, TOP, BACK),
            ),
            // The cab, higher than the walls.
            block(Vec3::new(-out, low, FRONT), Vec3::new(out, 2.0, 1.2)),
            // The bonnet.
            block(Vec3::new(-out, low, 1.2), Vec3::new(out, 1.2, 2.2)),
        ]
    }

    fn solid_bed() -> CollisionShape {
        CollisionShape::solids(&pieces()).unwrap()
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Load {
        /// Twelve crates of 50 kg: eight two high behind the cab, four
        /// two high at the back.
        Heavy,
        /// Twenty jugs of 10 kg, fake props, over the middle and back of the
        /// floor.
        Light,
        None,
    }

    struct Truck {
        p: Physics,
        id: VehicleId,
        goods: Vec<DebrisId>,
    }

    impl Truck {
        /// The test car at 2,600 kg with [`solid_bed`] and `load` awake on
        /// it, once still on a flat road.
        fn new(load: Load) -> Self {
            let mut p = Physics::new();
            p.add_static(
                StaticKey::Cell(1),
                &CollisionShape::cuboid(Vec3::new(60.0, 1.0, ROAD)),
                Vec3::new(0.0, -1.0, 0.0),
                Quat::IDENTITY,
            );
            p.step(DT);
            let mut spec = super::super::tests::car();
            spec.mass = 2600.0;
            spec.shapes = pieces().into();
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, -ROAD + 20.0), 0.0);
            for _ in 0..120 {
                p.step(DT);
            }
            let mut truck = Self {
                p,
                id,
                goods: Vec::new(),
            };
            if load == Load::None {
                return truck;
            }
            assert!(truck.p.add_bed(id, &solid_bed()));
            // Each one's half size, mass and gravity, and its spot: from
            // the bed's middle, how many up, and from the cab.
            let (half, kg, pull) = match load {
                Load::Heavy => (Vec3::new(0.18, 0.11, 0.4), 50.0, 3.5),
                _ => (Vec3::new(0.15, 0.2, 0.14), 10.0, 1.75),
            };
            let spots: Vec<(f32, u8, f32)> = match load {
                Load::Heavy => (0..12u8)
                    .map(|k| {
                        let side = if k % 2 == 0 { -0.45 } else { 0.45 };
                        match k {
                            0..8 => (side, k / 4, 0.5 + 0.85 * f32::from(k / 2 % 2)),
                            _ => (side * 0.6, k / 2 - 4, 2.25),
                        }
                    })
                    .collect(),
                _ => (0..20u8)
                    .map(|k| {
                        let (i, j) = (f32::from(k % 4), f32::from(k / 4));
                        ((i - 1.5) * 0.4, 0, 0.9 + j * 0.4)
                    })
                    .collect(),
            };
            let place = truck.place();
            for (x, up, back) in spots {
                let high = half.y + f32::from(up) * (half.y * 2.0 + 0.02);
                let at = Vec3::new(x, FLOOR + 0.02 + high, FRONT - back);
                let piece = LoosePiece::block(None, Vec3::ZERO, half, kg);
                let p = &mut truck.p;
                let g = p.add_cargo(&piece, place * Mat4::from_translation(at));
                p.set_debris_gravity(g, pull);
                if load == Load::Light {
                    p.set_cargo_fake(g);
                }
                p.wake_debris(g);
                truck.goods.push(g);
            }
            for _ in 0..120 {
                truck.p.step(DT);
            }
            assert_eq!(truck.lost().len(), 0, "{load:?} never lay on the bed");
            truck
        }

        fn place(&self) -> Mat4 {
            self.p.vehicle_transform(self.id).unwrap()
        }

        /// Where good `g`'s middle is on the truck.
        fn at(&self, g: DebrisId) -> Vec3 {
            (self.place().inverse() * self.p.debris_place(g).unwrap())
                .w_axis
                .truncate()
        }

        /// The goods not over the bed's floor any more.
        fn lost(&self) -> Vec<DebrisId> {
            let out =
                |a: Vec3| a.x.abs() > SIDE || !(BACK..FRONT).contains(&a.z) || a.y < FLOOR - 0.05;
            (self.goods.iter().copied())
                .filter(|&g| out(self.at(g)))
                .collect()
        }

        /// All of it going at `velocity`.
        fn go(&mut self, velocity: Vec3) {
            self.p.set_vehicle_velocity(self.id, velocity);
            for &g in &self.goods {
                self.p.push_debris(g, velocity);
            }
        }

        fn z(&self) -> f32 {
            self.place().w_axis.z
        }

        fn drive(&mut self, throttle: f32, brake: bool, steer: f32) {
            self.p.drive(
                self.id,
                VehicleControls {
                    throttle,
                    brake,
                    steer,
                    ..VehicleControls::default()
                },
            );
            self.p.step(DT);
        }

        /// A bump `high` metres high across the road at `z`.
        fn bump(&mut self, k: usize, x: f32, z: f32, high: f32) {
            self.p.add_static(
                StaticKey::Object(100 + k),
                &CollisionShape::cuboid(Vec3::new(1.2, high, 0.4)),
                Vec3::new(x, 0.0, z),
                Quat::IDENTITY,
            );
        }
    }

    /// What a crash did to a load.
    #[derive(Clone, Copy, Debug, Default)]
    struct Crash {
        goods: usize,
        /// Off the bed 1.5 s after the hit, as the original's were counted.
        left: usize,
        /// Of those, how many had their middle under the top of the bed's
        /// walls as they crossed them: gone through.
        through: usize,
        /// How many ended behind the face of the wall hit.
        past_wall: usize,
        /// How much of the speed it met the wall with the truck lost, m/s.
        jolt: f32,
    }

    /// A truck with `load` over a bump and into a wall 0.2 m thick at
    /// `speed`, its load loose from the bump as the recorded ones were,
    /// the wall `gap` further on.
    fn crash(load: Load, speed: f32, gap: f32) -> Crash {
        let mut t = Truck::new(load);
        let start = t.z();
        t.bump(0, 0.0, start + 7.0, 0.16);
        let face = start + 11.0 + gap;
        t.p.add_static(
            WALL,
            &CollisionShape::cuboid(Vec3::new(40.0, 40.0, 0.1)),
            Vec3::new(0.0, 39.0, face + 0.1),
            Quat::IDENTITY,
        );
        t.go(Vec3::Z * speed);
        let mut out = Crash {
            goods: t.goods.len(),
            ..Crash::default()
        };
        let mut crossed = vec![None; t.goods.len()];
        let mut left = None;
        let mut met = 0.0;
        for _ in 0..600 {
            let before = t.p.vehicle_velocity(t.id);
            let on = left.is_none() && before.z < speed;
            t.drive(if on { 1.0 } else { 0.0 }, false, 0.0);
            let hit = t.p.vehicle_static_hits(t.id).iter().any(|h| h.0 == WALL);
            if hit && left.is_none() {
                left = Some(90);
                met = before.z;
            }
            if left.is_some() {
                out.jolt = out.jolt.max(met - t.p.vehicle_velocity(t.id).z);
            }
            for (&g, c) in t.goods.iter().zip(&mut crossed) {
                if c.is_none() && t.lost().contains(&g) {
                    *c = Some(t.at(g).y);
                }
            }
            if let Some(n) = &mut left {
                *n -= 1;
                if *n == 0 {
                    break;
                }
            }
        }
        assert_eq!(left, Some(0), "never met the wall at {speed} m/s");
        let lost = t.lost();
        out.left = lost.len();
        out.through = (t.goods.iter().zip(&crossed))
            .filter(|(g, y)| lost.contains(g) && y.is_some_and(|y| y < TOP))
            .count();
        out.past_wall = (t.goods.iter())
            .filter(|&&g| t.p.debris_place(g).unwrap().w_axis.z > face + 0.1)
            .count();
        out
    }

    /// [`crash`] `RUNS` times at each of `SPEEDS`, the truck meeting the
    /// wall anywhere in its step, summed by speed.
    fn crashes(load: Load) -> [Crash; 6] {
        const RUNS: usize = 12;
        SPEEDS.map(|speed| {
            let runs: Vec<Crash> = std::thread::scope(|s| {
                let all: Vec<_> = (0..RUNS)
                    .map(|k| {
                        let gap = speed * DT * k as f32 / RUNS as f32;
                        s.spawn(move || crash(load, speed, gap))
                    })
                    .collect();
                all.into_iter().map(|r| r.join().unwrap()).collect()
            });
            runs.iter().fold(
                Crash {
                    jolt: f32::MAX,
                    ..Crash::default()
                },
                |a, b| Crash {
                    goods: a.goods + b.goods,
                    left: a.left + b.left,
                    through: a.through + b.through,
                    past_wall: a.past_wall + b.past_wall,
                    jolt: a.jolt.min(b.jolt),
                },
            )
        })
    }

    const SPEEDS: [f32; 6] = [5.0, 10.0, 15.0, 20.0, 25.0, 30.0];

    // Issue 1644. Measured on the original (Xenia, two real trucks, see
    // docs/fidelity/gaps/truck-cargo-crash.md): none of either load leaves
    // at 5 m/s, more go the faster it hits, light goods before heavy, never
    // the whole of a settled load. The shares here are this invented
    // truck's, not the original's: `--nocapture` prints them.
    #[test]
    fn the_harder_the_crash_the_more_goods_leave_the_bed() {
        for load in [Load::Heavy, Load::Light] {
            let by_speed = crashes(load);
            for (speed, c) in SPEEDS.iter().zip(&by_speed) {
                println!("{load:?} at {speed} m/s: {c:?}");
                assert!(c.jolt > speed * 0.8, "{load:?} {speed}: no crash: {c:?}");
                assert_eq!(c.through, 0, "{load:?} {speed}: through the bed: {c:?}");
                assert_eq!(c.past_wall, 0, "{load:?} {speed}: through the wall");
                assert!(c.left * 10 < c.goods * 9, "{load:?} {speed}: all went");
            }
            let left = by_speed.map(|c| c.left);
            assert_eq!(left[0], 0, "{load:?} at 5 m/s");
            let (slow, fast) = (left[..3].iter().sum(), left[3..].iter().sum::<usize>());
            assert!(fast > slow, "{load:?}: {left:?}");
            assert!(left[4] + left[5] > left[2] + left[3], "{load:?}: {left:?}");
        }
    }

    // Flat out over bumps under one side and then the other, turning, and
    // braking hard to a stop.
    #[test]
    fn rough_ground_turns_and_hard_braking_keep_the_load() {
        for load in [Load::Heavy, Load::Light] {
            let mut t = Truck::new(load);
            let start = t.z();
            for k in 0..12 {
                let side = if k % 2 == 0 { -1.1 } else { 1.1 };
                t.bump(k, side, start + 6.0 + 3.0 * k as f32, 0.15);
            }
            let (mut fastest, mut roughest, mut turned) = (0.0f32, 0.0f32, 0.0f32);
            for _ in 0..900 {
                let before = t.p.vehicle_velocity(t.id);
                let on = t.z() - start;
                if on < 60.0 {
                    t.drive(1.0, false, if on > 42.0 { 0.3 } else { 0.0 });
                } else {
                    t.drive(0.0, true, 0.0);
                }
                let now = t.p.vehicle_velocity(t.id);
                fastest = fastest.max(now.length());
                roughest = roughest.max((now - before).length());
                turned = turned.max(t.place().z_axis.x.abs());
            }
            println!("{load:?}: {fastest:.1} m/s, {roughest:.2} m/s in a step, turned {turned:.2}");
            assert!(fastest > 10.0, "never got going: {fastest}");
            assert!(roughest > 0.5, "not rough: {roughest}");
            assert!(turned > 0.1, "never turned: {turned}");
            assert!(t.p.vehicle_velocity(t.id).length() < 1.0, "never stopped");
            assert_eq!(t.lost().len(), 0, "{load:?} lost");
        }
    }

    // A truck with its continuous collision on is not held back by the
    // goods on its solid bed ([`Physics::goods_riding`]): each step takes
    // it as far as its velocity says, and nothing leaves it.
    #[test]
    fn a_loaded_truck_goes_as_far_as_its_speed_takes_it() {
        for load in [Load::Heavy, Load::Light] {
            for speed in [20.0, 30.0] {
                let mut t = Truck::new(load);
                t.go(Vec3::Z * speed);
                let mut swept = false;
                for _ in 0..180 {
                    let from = t.z();
                    t.p.step(DT);
                    let truck = t.p.vehicles[t.id.0].as_ref().unwrap().controller.chassis;
                    swept |= t.p.ccd_on(truck);
                    let (went, due) = (t.z() - from, t.p.vehicle_velocity(t.id).z * DT);
                    assert!(
                        went > due * 0.95,
                        "{load:?} {speed}: {went} m of {due} in a step"
                    );
                }
                assert!(swept, "{speed} m/s: too slow to try it");
                assert_eq!(t.lost().len(), 0, "{load:?} at {speed} m/s");
            }
        }
    }

    // What let goods out through the tailgate ([`Physics::add_cargo`]):
    // pulled away with the load against the gate, then cruising over bumps
    // while steering. Once with the truck's continuous collision on by then
    // and once with it off all along, as on a truck too big to count as fast
    // at that speed. Goods swept against a truck that isn't fail the second.
    #[test]
    fn a_load_stays_behind_its_tailgate_pulling_away_and_cruising() {
        let both = [Load::Heavy, Load::Light].map(|l| [(l, true), (l, false)]);
        for (load, fast) in both.into_iter().flatten() {
            let mut t = Truck::new(load);
            let truck = t.p.vehicles[t.id.0].as_ref().unwrap().controller.chassis;
            if !fast {
                t.p.sweeps.get_mut(&truck).unwrap().size = 100.0;
            }
            let start = t.z();
            for k in 0..60 {
                let side = if k % 2 == 0 { -1.1 } else { 1.1 };
                t.bump(k, side, start + 30.0 + 5.0 * k as f32, 0.08);
            }
            let mut swept = 0;
            for k in 0..1800 {
                // 6 m/s² for 2 s, then on at about 11 m/s, weaving about
                // the middle of the road.
                if k < 120 {
                    let up = t.p.vehicle_velocity(t.id).y;
                    let speed = 6.0 * k as f32 * DT;
                    t.p.set_vehicle_velocity(t.id, Vec3::new(0.0, up, speed));
                    t.p.step(DT);
                } else {
                    let on = t.p.vehicle_velocity(t.id).z < 11.0;
                    let (x, ahead) = (t.place().w_axis.x, t.place().z_axis.x);
                    let steer = 0.05 * (k as f32 * 0.05).sin() - 0.03 * x - 0.6 * ahead;
                    t.drive(if on { 1.0 } else { 0.0 }, false, steer);
                }
                swept += (t.goods.iter())
                    .filter(|g| t.p.ccd_on(t.p.debris[g.0].unwrap()))
                    .count();
            }
            let (x, went) = (t.place().w_axis.x, t.z() - start);
            println!("{load:?}, truck swept {fast}: {swept} good steps swept, {went:.0} m on");
            assert!(x.abs() < 3.0, "left the road: {x}");
            assert!(went > 200.0, "never got going");
            assert_eq!(t.lost().len(), 0, "{load:?}, {fast} lost");
            assert_eq!(swept > 1000, fast, "good steps swept: {swept}");
        }
    }

    // Off a drop of about 4 m onto its wheels.
    #[test]
    fn a_hard_landing_keeps_the_load() {
        for load in [Load::Heavy, Load::Light] {
            let mut t = Truck::new(load);
            t.go(Vec3::Y * 9.0);
            let mut top = 0.0f32;
            for _ in 0..360 {
                t.p.step(DT);
                top = top.max(t.place().w_axis.y);
            }
            assert!(top > 3.0, "never left the ground: {top}");
            assert_eq!(t.lost().len(), 0, "{load:?}");
        }
    }

    // With no goods the bed changes nothing: driven by her over a bump, turned, and
    // into a wall, until 1.5 s after it, the truck is where one with no bed
    // is, to 0.1 mm (to the last bit until well after the hit).
    #[test]
    fn an_empty_truck_moves_as_it_does_without_a_bed() {
        let run = |bed: Option<CollisionShape>| {
            let mut t = Truck::new(Load::None);
            t.p.set_player_aboard(t.id, true);
            if let Some(bed) = bed {
                assert!(t.p.add_bed(t.id, &bed));
            }
            let start = t.z();
            t.bump(0, 0.5, start + 8.0, 0.08);
            t.p.add_static(
                WALL,
                &CollisionShape::cuboid(Vec3::new(40.0, 40.0, 0.1)),
                Vec3::new(0.0, 39.0, start + 45.0),
                Quat::IDENTITY,
            );
            let (mut path, mut after) = (Vec::new(), None);
            while after != Some(90) {
                let k = path.len();
                assert!(k < 600, "never met the wall");
                t.drive(1.0, false, if k < 90 { 0.2 } else { -0.1 });
                path.push(t.place());
                let hit = t.p.vehicle_static_hits(t.id).iter().any(|h| h.0 == WALL);
                after = after.map(|n: u32| n + 1).or(hit.then_some(0));
            }
            path
        };
        let (with, without) = (run(Some(solid_bed())), run(None));
        assert_eq!(with.len(), without.len());
        for (k, (a, b)) in with.iter().zip(&without).enumerate() {
            assert!(a.abs_diff_eq(*b, 1.0e-4), "step {k}: {a} {b}");
        }
    }
}
