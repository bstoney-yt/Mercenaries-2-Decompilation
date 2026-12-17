//! A winch's cable in the physics world: the 360's chain of links
//! (0x821962B8, 0x82196BB8), joined as its ball-socket chain (chain data
//! 0x82637760, chain instance 0x82637D50).
//!
//! From the 360 code (read through a local decode of the VMX128 stretches
//! Ghidra stops on):
//! - Each link is a body of its own with a sphere shape (0x825F7E60) of
//!   radius `+0x1F4` (0.3 unless the winch's hardpoint says otherwise),
//!   the hook one 320 kg and the rest 5 kg ([`HOOK_LINK`], [`CABLE_LINK`]),
//!   with inertias worked out by 0x8268C748 (0x8268C5C8 scales the shape's
//!   unit-density properties by the mass asked over their own). The shape
//!   of the rest is another (+0x1E8); its radius is not read, the hook's
//!   stands in.
//! - Next links are joined at pivots half a link along the cable either
//!   way, (0, ±0.08, 0) (0x826378D0's pivot pairs); the chain's tau is 0.6
//!   and its damping 1.0.
//! - The hook is the free end, link 0 (0x82196238 answers its place).
//! - Cargo is joined to the hook link at its attach point (pivot pair: A
//!   the cargo's point, B (0, -(0.08 + 0.005), 0) on the link), and by a
//!   second constraint (0x82638350, atoms 4, 0xF, 0x10, 0x10, through
//!   0x82631390): twist −π..π, its other limits 0.1.
//! - It takes cargo only with seven links out or more (0x82195E58).
//! - Stretched (0x82198308): next links 4 x their spacing squared apart or
//!   more, or on average 1.21 x.
//!
//! Stand-ins (the alpha runs Rapier, not Havok): Rapier's spherical joints
//! with those anchors stand in for Havok's chain solver, and its default
//! solver for tau 0.6 and damping 1.0. Havok's solves the whole chain at
//! once, so its links keep their spacing under any load; Rapier's joints
//! are solved one after another, and a load many times a link's weight
//! pulled them apart (48 t counted as stretched at once and was let go).
//! **Invented** for that: a rope from the winch to the cargo's attach
//! point, as long as the links out ([`rope_length`]), which carries the
//! load; the links then carry only themselves. And after each step the
//! links are put back within their spacing between its two ends
//! ([`space_links`]), or a hard pull from a slack cable still parted them. Neither has a strength to set: both are the chain's
//! own length. Readings not confirmed: the link
//! mass's unit (taken as kg); which two axes the 0.1 limits are on (taken
//! as the cargo's tilt off the hook link, ±0.1 rad about x and z); the
//! links' collision (the 360 puts them on layer 27; here they land on the
//! world and meet nothing else).

use super::*;

/// Half a link (+0x150).
pub const HALF_LINK: f32 = 0.08;
/// What a link's body is made of.
struct LinkBody {
    /// Its mass, kg.
    mass: f32,
    /// The mass its inertia is worked out for, kg: far more, which makes a
    /// link hard to turn, not heavy.
    inertia_mass: f32,
    /// Its damping, of its going and of its turning, per second.
    damping: f32,
}

/// The hook link, the first out (link 0).
///
/// From the 360 code: paying out (0x821962B8) makes the first link in a
/// branch of its own (0x82196908): its inertia from 102,400 (0x820F98C8)
/// by the inertia computer (0x8268C748), its mass 320 (0x82B7D818, the
/// body info's +0x90) and both dampings 0.99 (0x82B7D824, +0x94 and
/// +0x98, which the body keeps at +0x184 and +0x188, 0x8262A168).
const HOOK_LINK: LinkBody = LinkBody {
    mass: 320.0,
    inertia_mass: 102_400.0,
    damping: 0.99,
};

/// Every other link: the same body info filled at 0x8219699C with an
/// inertia from 2,500 (0x820F8C98), a mass of 5 (0x820BAF84) and dampings
/// of 0.3 (0x820BAF0C).
///
/// The port gave all of them the hook's: a delivery's 5 m of cable, 31
/// links, weighed 9.9 t and braked its 1.5 t helicopter to 1.6 m/s
/// (VzaCon001, #1524, #1525), where the 360's flies at 13 to 17.
const CABLE_LINK: LinkBody = LinkBody {
    mass: 5.0,
    inertia_mass: 2_500.0,
    damping: 0.3,
};
/// A link's radius unless the hardpoint says otherwise.
pub const LINK_RADIUS: f32 = 0.3;
/// Links out before cargo may be taken (0x82195E58).
pub const MIN_LINKS_TO_HOOK: usize = 7;
/// How far under the hook link's end the cargo's pivot is, metres
/// (0x82195E58's pivot pair).
const HOOK_GAP: f32 = 0.005;
/// The cargo's tilt off the hook link, rad (0x820BB468).
pub const CARGO_TILT: f32 = 0.1;

/// A winch's cable ([`Physics::add_cable`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CableId(usize);

pub(super) struct Cable {
    heli: r::RigidBodyHandle,
    /// The winch's point on the helicopter, in its space.
    winch: Vec3,
    radius: f32,
    /// Hook end first.
    links: Vec<r::RigidBodyHandle>,
    /// The top link's joint to the helicopter.
    top: Option<r::ImpulseJointHandle>,
    cargo: Option<[r::ImpulseJointHandle; 2]>,
    /// The rope that carries the cargo's weight ([`rope_length`]).
    rope: Option<r::ImpulseJointHandle>,
}

/// How far `links` links let the cargo's attach point be from the winch,
/// metres: the links end to end and the hook link's own pivot, 0.005 m
/// under its end.
fn rope_length(links: usize) -> f32 {
    links as f32 * 2.0 * HALF_LINK + HOOK_GAP
}

/// Moves a cable's links (their middles, hook end first) so that next ones
/// are no further apart than their spacing, the top one within half a link
/// of the `winch` and the hook one within its pivot of the `cargo`'s attach
/// point: from each end in turn, each link drawn to the one before it,
/// until no gap is too long. With the ends further apart than the cable is
/// long, every gap may be as much longer as they are: a cable really
/// pulled apart still shows as stretched.
fn space_links(at: &mut [Vec3], winch: Vec3, cargo: Option<Vec3>) {
    /// Near enough, metres, and the most rounds: a bound on the work, met
    /// only by a cable almost straight.
    const NEAR: f32 = 1e-3;
    const ROUNDS: usize = 64;
    let over = cargo.map_or(1.0, |c| {
        (c.distance(winch) / rope_length(at.len())).max(1.0)
    });
    let (end, gap) = (HALF_LINK * over, 2.0 * HALF_LINK * over);
    let hook = (HALF_LINK + HOOK_GAP) * over;
    // Draws `p` within `reach` of `to`; how far out it was.
    let draw = |p: &mut Vec3, to: Vec3, reach: f32| {
        let out = p.distance(to) - reach;
        if out > 0.0 {
            *p = to + (*p - to).clamp_length_max(reach);
        }
        out
    };
    for _ in 0..ROUNDS {
        let mut worst = 0.0f32;
        let (mut to, mut reach) = (winch, end);
        for p in at.iter_mut().rev() {
            worst = worst.max(draw(p, to, reach));
            (to, reach) = (*p, gap);
        }
        // With no cargo its hook end is free: one pass does it.
        let Some(cargo) = cargo else {
            break;
        };
        (to, reach) = (cargo, hook);
        for p in at.iter_mut() {
            worst = worst.max(draw(p, to, reach));
            (to, reach) = (*p, gap);
        }
        if worst <= NEAR {
            break;
        }
    }
}

fn to_heli(winch: Vec3) -> r::SphericalJointBuilder {
    r::SphericalJointBuilder::new()
        .local_anchor1(vector(Vec3::Y * HALF_LINK))
        .local_anchor2(vector(winch))
        .contacts_enabled(false)
}

impl Physics {
    /// A cable for `heli`'s winch at `winch` (its space), with links of
    /// `radius`, none out.
    pub fn add_cable(&mut self, heli: VehicleId, winch: Vec3, radius: f32) -> Option<CableId> {
        let heli = self.vehicles.get(heli.0)?.as_ref()?.controller.chassis;
        self.cables.push(Some(Cable {
            heli,
            winch,
            radius,
            links: Vec::new(),
            top: None,
            cargo: None,
            rope: None,
        }));
        Some(CableId(self.cables.len() - 1))
    }

    fn cable(&self, id: CableId) -> Option<&Cable> {
        self.cables.get(id.0)?.as_ref()
    }

    /// What hangs from helicopter body `heli` on its cables: each link
    /// and the cargo on the hook. Its own pilot's queries pass through
    /// them, as through the helicopter itself.
    ///
    /// From the 360 code: hooking cargo (0x82195C30 -> 0x82195E58) puts
    /// the cable's link in the cargo's collision system group (layer
    /// 0x1b), so cable and cargo never meet. Inferred: the pilot's sweep
    /// and clearance checks don't meet them either. A delivery from the
    /// port that did (since crates became bodies on the cable) found its
    /// own crate ahead of and under it at every step and never set off for
    /// its point (VzaCon001).
    pub(super) fn hung_from(&self, heli: r::RigidBodyHandle) -> Vec<r::RigidBodyHandle> {
        let mut out = Vec::new();
        for c in self.cables.iter().flatten().filter(|c| c.heli == heli) {
            out.extend(c.links.iter().copied());
            if let Some(j) = c.cargo.and_then(|[a, _]| self.world.impulse_joints.get(a)) {
                let cargo = j.body1();
                out.push(cargo);
                // A vehicle hangs whole: its turret and gun bodies too (the
                // 360 puts all of the cargo in the cargo's group,
                // 0x82195E58).
                if let Some(v) = self
                    .vehicles
                    .iter()
                    .flatten()
                    .find(|v| v.controller.chassis == cargo)
                    && let Some(h) = &v.hinge
                {
                    out.push(h.body);
                    out.extend(h.gun.as_ref().map(|g| g.body));
                }
            }
        }
        out
    }

    /// Pays out `n` links at the winch (0x821962B8).
    pub fn cable_pay_out(&mut self, id: CableId, n: usize) {
        for _ in 0..n {
            let Some(c) = self.cable(id) else {
                return;
            };
            let Some(b) = self.world.bodies.get(c.heli) else {
                return;
            };
            let turn = Quat::from_array(b.position().rotation.to_array());
            let at = vec3(b.position().translation) + turn * c.winch;
            let (radius, heli, winch) = (c.radius, c.heli, c.winch);
            let (below, old_top) = (c.links.last().copied(), c.top);
            let link = if below.is_none() {
                &HOOK_LINK
            } else {
                &CABLE_LINK
            };
            let turning = 0.4 * link.inertia_mass * radius * radius;
            let body = self.world.insert_body(
                r::RigidBodyBuilder::dynamic()
                    .translation(vector(at - Vec3::Y * HALF_LINK))
                    .linear_damping(link.damping)
                    .angular_damping(link.damping)
                    .additional_mass_properties(r::MassProperties::new(
                        vector(Vec3::ZERO),
                        link.mass,
                        vector(Vec3::splat(turning)),
                    )),
            );
            insert_collider(
                &mut self.world,
                r::ColliderBuilder::ball(radius)
                    .density(0.0)
                    .collision_groups(r::InteractionGroups::new(
                        RUBBLE,
                        r::Group::ALL
                            .difference(RUBBLE)
                            .difference(DEBRIS)
                            .difference(VEHICLE)
                            .difference(RAGDOLL),
                        r::InteractionTestMode::And,
                    )),
                Some(body),
            );
            if let Some(j) = old_top {
                self.world.remove_impulse_joint(j);
            }
            if let Some(below) = below {
                self.world.insert_impulse_joint(
                    below,
                    body,
                    r::SphericalJointBuilder::new()
                        .local_anchor1(vector(Vec3::Y * HALF_LINK))
                        .local_anchor2(vector(-Vec3::Y * HALF_LINK))
                        .contacts_enabled(false),
                );
            }
            let top = self.world.insert_impulse_joint(body, heli, to_heli(winch));
            if let Some(c) = self.cables[id.0].as_mut() {
                c.links.push(body);
                c.top = Some(top);
            }
        }
        self.set_rope(id);
    }

    /// Makes the cargo's rope as long as the links now out.
    fn set_rope(&mut self, id: CableId) {
        let Some((rope, links)) = self.cable(id).and_then(|c| Some((c.rope?, c.links.len())))
        else {
            return;
        };
        if let Some(j) = self.world.impulse_joints.get_mut(rope, true) {
            j.data
                .set_limits(r::JointAxis::LinX, [0.0, rope_length(links)]);
        }
    }

    /// Reels in `n` links at the winch (0x82197360); with the last, any
    /// cargo goes.
    pub fn cable_reel_in(&mut self, id: CableId, n: usize) {
        if n >= self.cable_links(id) {
            self.cable_detach(id);
        }
        for _ in 0..n {
            let Some(c) = self.cables.get_mut(id.0).and_then(Option::as_mut) else {
                return;
            };
            let Some(top) = c.links.pop() else {
                return;
            };
            c.top = None;
            let (next, heli, winch) = (c.links.last().copied(), c.heli, c.winch);
            self.world.remove_body(top);
            if let Some(below) = next {
                let j = self.world.insert_impulse_joint(below, heli, to_heli(winch));
                if let Some(c) = self.cables[id.0].as_mut() {
                    c.top = Some(j);
                }
            }
        }
        self.set_rope(id);
    }

    /// Links out.
    pub fn cable_links(&self, id: CableId) -> usize {
        self.cable(id).map_or(0, |c| c.links.len())
    }

    /// The colliders of the links of every cable hung from one of
    /// `helis` (bodies; [`HavokFriction`]'s one-way ground).
    pub(super) fn cable_link_colliders(
        &self,
        helis: &[r::RigidBodyHandle],
    ) -> Vec<r::ColliderHandle> {
        (self.cables.iter().flatten())
            .filter(|c| helis.contains(&c.heli))
            .flat_map(|c| &c.links)
            .filter_map(|&h| self.world.bodies.get(h))
            .flat_map(|b| b.colliders().iter().copied())
            .collect()
    }

    /// Where the hook is: link 0 (0x82196238).
    pub fn cable_hook(&self, id: CableId) -> Option<Vec3> {
        let b = self.world.bodies.get(*self.cable(id)?.links.first()?)?;
        Some(vec3(b.position().translation))
    }

    /// 0x82198308's stretch: next links 4 x their spacing squared apart or
    /// more, or on average 1.21 x.
    pub fn cable_stretched(&self, id: CableId) -> bool {
        let Some(c) = self.cable(id) else {
            return false;
        };
        let at: Vec<Vec3> = c
            .links
            .iter()
            .filter_map(|&h| self.world.bodies.get(h))
            .map(|b| vec3(b.position().translation))
            .collect();
        let spacing = 2.0 * HALF_LINK;
        let ratios: Vec<f32> = at
            .windows(2)
            .map(|w| w[0].distance_squared(w[1]) / (spacing * spacing))
            .collect();
        ratios.iter().any(|&r| r >= 4.0)
            || !ratios.is_empty() && ratios.iter().sum::<f32>() / ratios.len() as f32 >= 1.21
    }

    /// Hooks the vehicle `cargo` at `at` (its space) to the hook link
    /// (0x82195E58): only with seven links out or more. Lets go of any
    /// cargo it had first (0x82195C30).
    pub fn cable_attach(&mut self, id: CableId, cargo: VehicleId, at: Vec3) -> bool {
        let Some(body) = self
            .vehicles
            .get(cargo.0)
            .and_then(Option::as_ref)
            .map(|v| v.controller.chassis)
        else {
            return false;
        };
        self.cable_attach_body(id, body, at)
    }

    /// As [`cable_attach`](Self::cable_attach), a loose body (a delivery's
    /// crate, [`add_prop_body`](Self::add_prop_body)) hooked at `at` in its
    /// own space. 0x82195C30 takes anything with a physics body (its
    /// vtable +0xC0 and +0xF4), not only vehicles.
    pub fn cable_attach_debris(&mut self, id: CableId, cargo: DebrisId, at: Vec3) -> bool {
        let Some(body) = self.debris.get(cargo.0).copied().flatten() else {
            return false;
        };
        self.cable_attach_body(id, body, at)
    }

    /// The cargo wakes, for good.
    ///
    /// From the 360 code: the joint goes into the world (0x82196BB8 ->
    /// 0x821683F8 -> 0x826287C8 -> 0x8262E8F8), which merges its two
    /// bodies' islands (0x824CF9B0 -> 0x824CFA18); with one awake and the
    /// other not, the sleeping one is set to be woken (its +0x26 takes
    /// 0x10, as the body wake 0x8261EEB0 sets it through 0x824D0D20).
    fn cable_attach_body(&mut self, id: CableId, body: r::RigidBodyHandle, at: Vec3) -> bool {
        self.cable_detach(id);
        let Some((hook, heli, winch, links)) = self
            .cable(id)
            .filter(|c| c.links.len() >= MIN_LINKS_TO_HOOK)
            .and_then(|c| Some((*c.links.first()?, c.heli, c.winch, c.links.len())))
        else {
            return false;
        };
        let on_link = vector(Vec3::Y * -(HALF_LINK + HOOK_GAP));
        let ball = r::SphericalJointBuilder::new()
            .local_anchor1(vector(at))
            .local_anchor2(on_link)
            .contacts_enabled(false);
        let a = self.world.insert_impulse_joint(body, hook, ball);
        let tilt = r::SphericalJointBuilder::new()
            .local_anchor1(vector(at))
            .local_anchor2(on_link)
            .limits(r::JointAxis::AngX, [-CARGO_TILT, CARGO_TILT])
            .limits(r::JointAxis::AngZ, [-CARGO_TILT, CARGO_TILT])
            .contacts_enabled(false);
        let b = self.world.insert_impulse_joint(body, hook, tilt);
        let rope = r::RopeJointBuilder::new(rope_length(links))
            .local_anchor1(vector(at))
            .local_anchor2(vector(winch))
            .contacts_enabled(false);
        let rope = self.world.insert_impulse_joint(body, heli, rope);
        if let Some(c) = self.cables[id.0].as_mut() {
            c.cargo = Some([a, b]);
            c.rope = Some(rope);
        }
        self.let_go(body);
        if let Some(b) = self.world.bodies.get_mut(body) {
            b.wake_up(true);
        }
        true
    }

    /// Puts every cable's links back within their spacing after a step
    /// ([`space_links`]; invented, as the module says). Their places only:
    /// their velocities stay the joints', which pass the cable's weight on
    /// to the helicopter.
    pub(super) fn space_cables(&mut self) {
        for c in self.cables.iter().flatten().filter(|c| !c.links.is_empty()) {
            let w = &mut self.world;
            let point = |h: r::RigidBodyHandle, at: Vec3| {
                let b = w.bodies.get(h)?;
                Some(vec3(b.position().transform_point(vector(at))))
            };
            let Some(winch) = point(c.heli, c.winch) else {
                continue;
            };
            let cargo = (c.rope.and_then(|j| w.impulse_joints.get(j)))
                .and_then(|j| point(j.body1(), vec3(j.data.local_anchor1())));
            let was: Vec<Vec3> = (c.links.iter())
                .filter_map(|&h| w.bodies.get(h))
                .map(|b| vec3(b.position().translation))
                .collect();
            if was.len() != c.links.len() {
                continue;
            }
            let mut at = was.clone();
            space_links(&mut at, winch, cargo);
            for ((&h, was), at) in c.links.iter().zip(was).zip(at) {
                if at != was
                    && let Some(b) = w.bodies.get_mut(h)
                {
                    b.set_translation(vector(at), false);
                }
            }
        }
    }

    /// Lets the cargo go (0x82195FF8).
    pub fn cable_detach(&mut self, id: CableId) {
        let Some(c) = self.cables.get_mut(id.0).and_then(Option::as_mut) else {
            return;
        };
        let rope = c.rope.take();
        for j in c.cargo.take().into_iter().flatten().chain(rope) {
            self.world.remove_impulse_joint(j);
        }
    }

    /// Where vehicle `cargo` hangs from with no `ConnectPoint` of its own
    /// found (0x82197C28), in its hull's space: over the middle of its
    /// box (its bodies' shapes, 0x82182E90), two rays through the box's
    /// height and as much again (from below up, from above down) against
    /// its hull's shapes; the hit nearest `hook` (world space), else the
    /// middle of the box's top.
    pub fn cargo_hang_point(&self, cargo: VehicleId, hook: Vec3) -> Option<Vec3> {
        let chassis = self.vehicles.get(cargo.0)?.as_ref()?.controller.chassis;
        let (pose, b) = self.vehicle_box(chassis)?;
        self.hang_point_in(chassis, pose, b, hook)
    }

    /// As [`cargo_hang_point`](Self::cargo_hang_point), a loose body's, in
    /// its own space.
    pub fn debris_hang_point(&self, cargo: DebrisId, hook: Vec3) -> Option<Vec3> {
        let body = self.debris.get(cargo.0).copied().flatten()?;
        let b = self.world.bodies.get(body)?;
        let pose = *b.position();
        let bounds = (b.colliders().iter())
            .filter_map(|&c| self.world.colliders.get(c))
            .map(|c| c.shape().compute_aabb(&pose.inv_mul(c.position())))
            .reduce(|a, b| rapier3d::geometry::BoundingVolume::merged(&a, &b))?;
        self.hang_point_in(body, pose, bounds, hook)
    }

    fn hang_point_in(
        &self,
        hull: r::RigidBodyHandle,
        pose: r::Pose,
        b: r::Aabb,
        hook: Vec3,
    ) -> Option<Vec3> {
        let (lo, hi) = (vec3(b.mins), vec3(b.maxs));
        let mid = (lo + hi) * 0.5;
        let h = hi.y - lo.y;
        let mut best: Option<(f32, Vec3)> = None;
        for (from, to) in [(mid.y - h, mid.y + h), (mid.y + h, mid.y - h)] {
            let start = Vec3::new(mid.x, from, mid.z);
            let end = Vec3::new(mid.x, to, mid.z);
            let ray = r::Ray::new(vector(start), vector(end - start));
            let body = self.world.bodies.get(hull)?;
            let hit = body
                .colliders()
                .iter()
                .filter_map(|&c| self.world.colliders.get(c))
                .filter_map(|c| {
                    let local = pose.inv_mul(c.position());
                    c.shape().cast_ray(&local, &ray, 1.0, true)
                })
                .min_by(f32::total_cmp);
            let Some(t) = hit.filter(|t| *t < 1.0) else {
                continue;
            };
            let at = start + (end - start) * t;
            let d = vec3(pose.transform_point(vector(at))).distance_squared(hook);
            if best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, at));
            }
        }
        Some(best.map_or(Vec3::new(mid.x, hi.y, mid.z), |(_, at)| at))
    }

    /// Whether a shape of `body` comes within `reach` of `at` (the
    /// magnet's search, a sphere put in the world: 0x82153748).
    fn body_within(&self, body: r::RigidBodyHandle, at: Vec3, reach: f32) -> bool {
        (self.world.bodies.get(body).into_iter())
            .flat_map(|b| b.colliders())
            .filter_map(|&c| self.world.colliders.get(c))
            .any(|c| {
                c.shape()
                    .distance_to_point(c.position(), vector(at), true)
                    .abs()
                    <= reach
            })
    }

    /// Whether vehicle `id` comes within `reach` of `at`.
    pub fn vehicle_within(&self, id: VehicleId, at: Vec3, reach: f32) -> bool {
        (self.bodies_of(Some(id)).into_iter()).any(|b| self.body_within(b, at, reach))
    }

    /// Whether loose body `id` comes within `reach` of `at`.
    pub fn debris_within(&self, id: DebrisId, at: Vec3, reach: f32) -> bool {
        (self.debris.get(id.0).copied().flatten()).is_some_and(|b| self.body_within(b, at, reach))
    }

    /// Pushes the hook link with `force` (N) for `dt` (s): the magnet's
    /// draw (0x821687C8, on link 0).
    pub fn cable_pull_hook(&mut self, id: CableId, force: Vec3, dt: f32) {
        if let Some(&hook) = self.cable(id).and_then(|c| c.links.first())
            && let Some(b) = self.world.bodies.get_mut(hook)
        {
            b.apply_impulse(vector(force * dt), true);
        }
    }

    /// Whether cargo is on it.
    pub fn cable_has_cargo(&self, id: CableId) -> bool {
        self.cable(id).is_some_and(|c| c.cargo.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heli_over_ground() -> (Physics, VehicleId) {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let heli = p.add_vehicle(
            &crate::physics::tests::car(),
            Vec3::new(0.0, 30.0, 0.0),
            0.0,
        );
        (p, heli)
    }

    /// A block of `mass` is hooked on the ground by a helicopter (the
    /// AH-1Z's mass and lift), which pulls up at full lift until the load
    /// is 5 m up and then hovers, 15 s in all. The longest run of
    /// stretched steps, the links' spacing at the end (of their own, on
    /// average), and how high the load then is.
    fn lifted(mass: f32) -> (u32, f32, f32) {
        let (mut p, _) = heli_over_ground();
        let block = LoosePiece::block(
            None,
            Vec3::new(0.0, 1.5, 0.0),
            Vec3::new(1.2, 1.5, 3.0),
            mass,
        );
        let load = p.add_prop_body(&block, Mat4::from_translation(Vec3::X * 60.0), false);
        let over = Vec3::new(60.0, 8.2, 0.0);
        let heli = p.add_vehicle(&crate::physics::tests::helicopter(), over, 0.0);
        let c = p.add_cable(heli, Vec3::ZERO, LINK_RADIUS).unwrap();
        p.cable_pay_out(c, 32);
        // Kept there while its rotor spins up and its cable unrolls.
        p.fly(heli, 1.0);
        for _ in 0..300 {
            p.drive(heli, VehicleControls::default());
            p.place_vehicle(heli, over, Quat::IDENTITY);
            p.step(1.0 / 60.0);
        }
        assert!(p.cable_attach_debris(c, load, Vec3::Y * 3.0));
        let up = |p: &Physics| p.debris_place(load).unwrap().w_axis.y;
        let (mut run, mut longest, mut lifting) = (0, 0, true);
        for _ in 0..900 {
            lifting &= up(&p) < 5.0;
            // What keeps its climb at the weight it carries.
            p.fly(heli, if lifting { 1.0 } else { mass / 8300.0 / 25.0 });
            p.drive(heli, VehicleControls::default());
            p.step(1.0 / 60.0);
            run = if p.cable_stretched(c) { run + 1 } else { 0 };
            longest = longest.max(run);
        }
        let links = &p.cable(c).unwrap().links;
        let at = |h| vec3(p.world.bodies.get(h).unwrap().position().translation);
        let sum: f32 = links.windows(2).map(|w| at(w[0]).distance(at(w[1]))).sum();
        (longest, sum / (31.0 * 2.0 * HALF_LINK), up(&p))
    }

    // PmcCon013's container (47,960 kg) and VzaCon001's AMX30 (32 t) were
    // let go within a second: Rapier's link joints gave under them, which
    // the stretch test (0x82198308, 0.2 s) took for a pulled cable.
    #[test]
    fn a_heavy_load_does_not_stretch_its_cable() {
        for mass in [451.0, 7_000.0, 12_000.0, 24_000.0, 32_000.0, 47_960.0] {
            let (longest, spacing, up) = lifted(mass);
            eprintln!("{mass} kg: {longest} steps stretched, links {spacing:.3}, {up:.2} m up");
            // 0.2 s is 12 steps.
            assert!(longest < 12, "{mass} kg: {longest} steps stretched");
            assert!(
                spacing < 1.05,
                "{mass} kg: links {spacing} of their spacing"
            );
            assert!(up > 3.0, "{mass} kg: {up} m up");
        }
    }

    #[test]
    fn links_pay_out_and_reel_in_at_the_winch() {
        let (mut p, heli) = heli_over_ground();
        let c = p
            .add_cable(heli, Vec3::new(0.0, -1.0, 0.0), LINK_RADIUS)
            .unwrap();
        assert_eq!(p.cable_hook(c), None);
        p.cable_pay_out(c, 10);
        assert_eq!(p.cable_links(c), 10);
        let hook = p.cable_hook(c).unwrap();
        assert!(hook.y < 30.0, "{hook}");
        p.cable_reel_in(c, 4);
        assert_eq!(p.cable_links(c), 6);
        p.cable_reel_in(c, 10);
        assert_eq!((p.cable_links(c), p.cable_hook(c)), (0, None));
    }

    #[test]
    fn cargo_with_no_connect_point_hangs_from_its_box_s_face_nearest_the_hook() {
        // 0x82197C28: rays up and down the middle of its box; the hit
        // nearest the hook.
        let p = {
            let mut p = Physics::new();
            p.add_vehicle(&crate::physics::tests::car(), Vec3::ZERO, 0.0);
            p
        };
        let cargo = VehicleId(0);
        let chassis = p.vehicles[0].as_ref().unwrap().controller.chassis;
        let (_, b) = p.vehicle_box(chassis).unwrap();
        let (lo, hi) = (vec3(b.mins), vec3(b.maxs));
        let mid = (lo + hi) * 0.5;
        let top = p
            .cargo_hang_point(cargo, Vec3::new(0.0, 20.0, 0.0))
            .unwrap();
        assert!(
            (top - Vec3::new(mid.x, hi.y, mid.z)).length() < 1e-3,
            "{top} {hi}"
        );
        let under = p
            .cargo_hang_point(cargo, Vec3::new(0.0, -20.0, 0.0))
            .unwrap();
        assert!(
            (under - Vec3::new(mid.x, lo.y, mid.z)).length() < 1e-3,
            "{under} {lo}"
        );
        assert_eq!(p.cargo_hang_point(VehicleId(5), Vec3::ZERO), None);
    }

    // The hook link is the heavy one: 320 kg, the rest 5 (0x821962B8).
    #[test]
    fn a_cable_weighs_its_hook_s_320_kg_and_5_a_link() {
        let (mut p, heli) = heli_over_ground();
        let c = p
            .add_cable(heli, Vec3::new(0.0, -1.0, 0.0), LINK_RADIUS)
            .unwrap();
        p.cable_pay_out(c, MIN_LINKS_TO_HOOK);
        p.step(1.0 / 60.0);
        let links = &p.cable(c).unwrap().links;
        assert_eq!(links.len(), MIN_LINKS_TO_HOOK);
        let kg: f32 = links
            .iter()
            .map(|&b| p.world.bodies.get(b).unwrap().mass())
            .sum();
        assert!((kg - (320.0 + 6.0 * 5.0)).abs() < 1.0, "{kg}");
    }

    // The pilot's sweep meets the ground (the path mask, 0x822D3CB0);
    // the old sweep, kept for others, passes it.
    #[test]
    fn a_pilots_sweep_meets_the_ground() {
        let (mut p, heli) = heli_over_ground();
        p.step(1.0 / 60.0);
        let down = Vec3::new(0.0, -1.0, 1.0).normalize();
        let from = Vec3::new(0.0, 10.0, 50.0);
        let half = Vec3::splat(1.0);
        assert!(
            p.cast_box_pilot(from, Quat::IDENTITY, half, down, 40.0, Some(heli))
                .is_some()
        );
        assert_eq!(
            p.cast_box(from, Quat::IDENTITY, half, down, 40.0, Some(heli)),
            None
        );
    }

    #[test]
    fn cargo_is_taken_with_seven_links_out() {
        let (mut p, heli) = heli_over_ground();
        let crate_ = p.add_vehicle(&crate::physics::tests::car(), Vec3::new(0.0, 1.0, 0.0), 0.0);
        let c = p
            .add_cable(heli, Vec3::new(0.0, -1.0, 0.0), LINK_RADIUS)
            .unwrap();
        p.cable_pay_out(c, 6);
        assert!(!p.cable_attach(c, crate_, Vec3::ZERO));
        p.cable_pay_out(c, 1);
        assert!(p.cable_attach(c, crate_, Vec3::ZERO));
        assert!(p.cable_has_cargo(c));
        p.cable_detach(c);
        assert!(!p.cable_has_cargo(c));
        assert!(p.cable_attach(c, crate_, Vec3::ZERO));
        for _ in 0..60 {
            p.step(1.0 / 60.0);
        }
        assert!(p.cable_hook(c).is_some_and(|h| h.is_finite()));
        // Reeled in all the way, the cargo goes with the hook link.
        p.cable_reel_in(c, 7);
        assert!(!p.cable_has_cargo(c));
    }

    // The helicopter's own queries pass what hangs from it: a sweep ahead
    // from its box and a disc down from under it meet neither the crate on
    // its cable nor the cable, as they would meet a crate standing there.
    #[test]
    fn its_own_queries_pass_the_crate_hanging_from_it() {
        let (mut p, heli) = heli_over_ground();
        let piece = LoosePiece::block(None, Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5), 150.0);
        let place = Mat4::from_translation(Vec3::new(0.0, 18.0, 0.0));
        let crate_ = p.add_prop_body(&piece, place, false);
        let c = p
            .add_cable(heli, Vec3::new(0.0, -1.0, 0.0), LINK_RADIUS)
            .unwrap();
        p.cable_pay_out(c, 10);
        assert!(p.cable_attach_debris(c, crate_, Vec3::new(0.0, 1.0, 0.0)));
        // One step to settle the query pipeline; the helicopter (a car
        // here, with no rotor) is not left to fall.
        p.step(1.0 / 60.0);
        let top = p.vehicle_transform(heli).unwrap().w_axis.truncate();
        let at = p.debris_place(crate_).unwrap().w_axis.truncate();
        assert!(top.y - at.y > 5.0, "hangs under it: {top} {at}");
        // A tall box as the pilot sweeps it, from its middle, toward a
        // point ahead and down past its load.
        let way = (Vec3::new(30.0, at.y - top.y, 0.0)).normalize();
        let half = Vec3::new(2.0, (top.y - at.y) * 0.5 + 1.0, 2.0);
        let middle = (top + at) * 0.5;
        let swept = p.cast_box(middle, Quat::IDENTITY, half, way, 20.0, Some(heli));
        assert_eq!(swept, None, "the sweep met what hangs from it");
        // Its clearance down: past the crate to the ground.
        assert!(
            !p.disc_meets_below(top - Vec3::Y * 1.5, top.y - at.y + 1.0, 0.5, Some(heli)),
            "the disc met its crate"
        );
        // The ground under it is the ground, not its crate.
        let ground = p.ground_under(heli, top).unwrap();
        assert!(ground.abs() < 0.1, "{ground}");
        // Anyone else's queries still meet the crate.
        assert!(p.disc_meets_below(top - Vec3::Y * 1.5, top.y - at.y + 1.0, 0.5, None));
    }

    // A crate is a loose body on the cable (0x82195C30 hooks any body):
    // it hangs under the hook, and let go it falls to the ground.
    #[test]
    fn a_loose_body_hangs_on_the_cable_and_falls_when_let_go() {
        let (mut p, heli) = heli_over_ground();
        let piece = LoosePiece::block(None, Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5), 100.0);
        let place = Mat4::from_translation(Vec3::new(0.0, 18.0, 0.0));
        let crate_ = p.add_prop_body(&piece, place, false);
        let c = p
            .add_cable(heli, Vec3::new(0.0, -1.0, 0.0), LINK_RADIUS)
            .unwrap();
        p.cable_pay_out(c, 10);
        assert!(p.cable_attach_debris(c, crate_, Vec3::new(0.0, 1.0, 0.0)));
        assert!(!p.cable_attach_debris(c, DebrisId(99), Vec3::ZERO));
        for _ in 0..120 {
            p.step(1.0 / 60.0);
        }
        let hook = p.cable_hook(c).unwrap();
        let at = p.debris_place(crate_).unwrap().w_axis.truncate();
        assert!(
            at.distance(hook) < 2.0 && at.y > 5.0,
            "hung by the hook: {at} {hook}"
        );
        p.cable_detach(c);
        for _ in 0..600 {
            p.step(1.0 / 60.0);
        }
        let at = p.debris_place(crate_).unwrap().w_axis.truncate();
        assert!(at.y < 1.0, "on the ground: {at}");
    }

    // PmcCon013's container (game check of 515023b9) was made a sleeping
    // body in the step the magnet took it: put back to sleep after that
    // step, it fell through the ground with neither the rope nor the
    // ground holding it, until the cable was stretched for 0.2 s.
    #[test]
    fn cargo_hooked_the_step_it_is_made_wakes_and_hangs() {
        let (mut p, heli) = heli_over_ground();
        let piece = LoosePiece::block(None, Vec3::new(0.0, 0.5, 0.0), Vec3::splat(0.5), 100.0);
        let c = p
            .add_cable(heli, Vec3::new(0.0, -1.0, 0.0), LINK_RADIUS)
            .unwrap();
        p.cable_pay_out(c, 10);
        // The cable unrolls first.
        for _ in 0..120 {
            p.place_vehicle(heli, Vec3::Y * 30.0, Quat::IDENTITY);
            p.step(1.0 / 60.0);
        }
        let place = Mat4::from_translation(Vec3::new(0.0, 26.5, 0.0));
        let load = p.add_prop_body(&piece, place, true);
        assert!(p.cable_attach_debris(c, load, Vec3::Y));
        for _ in 0..60 {
            p.place_vehicle(heli, Vec3::Y * 30.0, Quat::IDENTITY);
            p.step(1.0 / 60.0);
            assert_eq!(p.debris_asleep(load), Some(false));
            assert!(!p.cable_stretched(c));
        }
        let at = p.debris_place(load).unwrap().w_axis.y;
        assert!((25.0..28.0).contains(&at), "{at}");
    }

    #[test]
    fn a_cable_pulled_apart_is_stretched() {
        let (mut p, heli) = heli_over_ground();
        let c = p
            .add_cable(heli, Vec3::new(0.0, -1.0, 0.0), LINK_RADIUS)
            .unwrap();
        p.cable_pay_out(c, 3);
        assert!(!p.cable_stretched(c));
        // Pull the hook link 0.5 m away: 0.5^2 / 0.16^2 = 9.8 >= 4.
        let hook = p.cables[c.0].as_ref().unwrap().links[0];
        let b = p.world.bodies.get_mut(hook).unwrap();
        let t = vec3(b.position().translation) - Vec3::Y * 0.5;
        b.set_translation(vector(t), true);
        assert!(p.cable_stretched(c));
    }
}
