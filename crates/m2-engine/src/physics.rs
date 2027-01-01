//! Collision and movement on Rapier.
//!
//! The island's ground and placed models are static triangle-mesh
//! colliders. A model's collision comes from its `PHY2` shapes where it has
//! them, and from its visible triangles otherwise. Shapes are built on the
//! loader thread ([`CollisionShape`] is cheap to clone and share), so adding
//! them on the main thread is quick.
//!
//! People move with Rapier's kinematic character controller: a capsule that
//! slides along walls, walks up slopes up to its slope limit
//! ([`MAX_SLOPE`] unless its template gives one), has no step setting (a
//! low step is walked up by the capsule's round bottom, as the 360's proxy
//! does), and keeps to the ground going down. Gravity and jumping are integrated here, not by the
//! solver.
//!
//! # Provenance
//!
//! Clean-room. The step height and slope limit are the viewer's values,
//! chosen to feel right, not read from the game.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Weak};

use m2_assets::Model;
use m2_assets::model::GeometryKind;
use m2_assets::physics::{Body, Physics as Phy2};
use m2_assets::vertex::DeclUsage;
use m2_math::glam::{Mat3, Mat4, Quat, Vec3};
use rapier3d::control::{
    CharacterLength, DynamicRayCastVehicleController, KinematicCharacterController, WheelTuning,
};

use crate::collision_layers::{self, Preset, layer_of, seen_by};
use crate::durability::FAKE_TO_REAL;
use crate::memory::{Held, Seen};
use crate::people_solid::{SolidPerson, walk_among};
use crate::tuning::{
    BikeTuning, BoatFloat, BoatTuning, EngineTuning, FlightTuning, Gearbox, Handling, PitTuning,
    PlayerCar, Springs, TankTuning, Tyres,
};
use crate::vehicle::VehicleSpec;
use rapier3d::prelude as r;

mod cargo_bed;
mod ground_snapshot;
pub use ground_snapshot::GroundSnapshot;
mod winch_cable;
pub use winch_cable::{CARGO_TILT, CableId, HALF_LINK, LINK_RADIUS, MIN_LINKS_TO_HOOK};

/// Steepest slope a character walks up, radians, when its template gives
/// none: `ImpassableSlopeAngle`'s registered 60 degrees (0x823EAE98),
/// which `HumanPhys_Ctor` (0x82176F38) hands Havok's character proxy as
/// its slope limit, times pi / 180.
pub const MAX_SLOPE: f32 = 60.0 * std::f32::consts::PI / 180.0;
/// How far the character's capsule's bottom sits above its feet, metres:
/// none. The live 360 proxy capsule (Xenia, 2026-12-01: shape type 6,
/// radius 0.4, its sphere centres 0.4 and 1.4 m over the person's origin,
/// which is the model's root and the phantom's position to 0.0001 m)
/// starts at the feet. The `r + 0.1` read at `HumanPhys_Ctor` 0x82176F38
/// is not the shape the proxy uses (where the 0.1 goes is not traced).
/// The proxy has no step setting, so a step is walked up by the capsule's
/// round bottom alone.
pub const CAPSULE_LIFT: f32 = 0.0;
/// Downward acceleration, m/s², of what the Beta moves by its own sums
/// rather than the physics world and the 360's gravity for it is not
/// traced (characters without a template, falling crates and pickups,
/// dropped items): see [`WORLD_GRAVITY`] for the world's.
pub const GRAVITY: f32 = 9.81;
/// The physics world's gravity, m/s² downward: every rigid body's pull
/// (vehicles, debris, props, ragdolls). From the 360 code: the world's
/// set-up (0x82164A58, from the physics manager's init 0x821523B8) builds
/// its `hkpWorldCinfo` (0x82630380) and loads its gravity from 0x820F9710,
/// (0, -9, 0); its broadphase from the two vectors after it (+-4096 across,
/// +-1000 up). Ordnance in flight falls by it too, times its
/// `GravityScale`: the 360's ordnance step (0x82295DF0) adds the world's
/// gravity times the round's scale (+0x80) to its velocity each sub-step
/// of at most 0.08 s, and flies straight where the scale is 0.
pub const WORLD_GRAVITY: f32 = 9.0;
/// A thrown item's pull, m/s² downward, its `WeaponThrown` record's
/// `GravityScale` `scale`: the world's ([`WORLD_GRAVITY`]) and the force
/// `GravityScale_ApplyForces` (0x82299110) lays on every
/// `RuntimeProjectileThrown` each frame, mass × 9.8 × (1 − scale) upward.
/// At the default scale 2.0 ([`crate::weapons::DEFAULT_GRAVITY_SCALE`]),
/// 18.8.
pub fn thrown_gravity(scale: f32) -> f32 {
    WORLD_GRAVITY + 9.8 * (scale - 1.0)
}

/// How near two bodies come before their contact points are made, m: the
/// world's collision tolerance. A contact made this far out holds the
/// bodies off before they meet (Rapier's own is 0.02 m, in which a body
/// at 10 m/s, 0.17 m a step, is first found inside what it meets).
///
/// From the 360 code: the world's set-up (0x82164A58) fills its
/// `hkpWorldCinfo` from the defaults (0x82630380), which store 0.1
/// (0x8200A984) at +0x50 beside the other stock defaults (200 m/s
/// expected top speed at +0x5C, 1/30 s at +0x64, 0.02 m deactivation
/// distance at +0xA8), and changes only other fields before building the
/// world (0x82624898) from it. Its solver is the 4-iteration hard set
/// (0x82630228 with 6: tau 0.9, damping 1.1, one microstep), not matched
/// here: Rapier's soft contacts have no such pair.
///
/// Inferred: that +0x50 is the collision tolerance (it holds Havok's
/// stock 0.1 among the stock defaults, and nothing else of that value is
/// stored), and that Rapier's prediction distance does what it does.
pub const COLLISION_TOLERANCE: f32 = 0.1;

/// Whether a contact pair's shapes meet: a point of it the solver uses at
/// no gap. A point made within [`COLLISION_TOLERANCE`] but still apart
/// holds the bodies off without their touching (a helicopter hovering
/// 0.05 m over the crate on its cable is not on the ground).
fn shapes_meet(pair: &r::ContactPair) -> bool {
    pair.solver_manifolds()
        .iter()
        .any(|m| m.data.solver_contacts.iter().any(|c| c.dist <= 0.0))
}

/// The gravity the 360 car code pulls with where it works its own, m/s²
/// (the constant at 0x82DE8C30, -10, that the gravity factor's pull at
/// 0x8219EE4C and 14 other physics routines read).
pub const GRAVITY_360: f32 = 10.0;
/// Slowest a vehicle's wheels and tracks are seen to roll, m/s: under
/// it a vehicle is settling, not driving
/// ([`Physics::vehicle_rolling`]). Invented.
pub const ROLL_REST: f32 = 0.05;
/// How far past a wheel's contact its ground is looked for, metres
/// ([`Physics::vehicle_ground`]). Invented.
const WHEEL_GROUND_SLACK: f32 = 0.1;

/// Puts a collider into `world` (on `parent`'s body), its contacts' friction
/// mixed as Havok mixes it ([`HavokFriction`]).
fn insert_collider(
    world: &mut r::PhysicsWorld,
    collider: impl Into<r::Collider>,
    parent: Option<r::RigidBodyHandle>,
) -> r::ColliderHandle {
    let mut collider = collider.into();
    collider.set_active_hooks(collider.active_hooks() | r::ActiveHooks::MODIFY_SOLVER_CONTACTS);
    world.insert_collider(collider, parent)
}

/// Two touching colliders' friction as Havok gives it: the square root of
/// the product of theirs (its material default, as the 360's bodies keep it;
/// Rapier's own rules have no such mean; from the 360 code, 0x82621398 on
/// each new contact point: the root of the two bodies' +0x84 frictions, and
/// likewise their +0x88 restitutions). A terrain cell at its `PHY2` body's
/// 1.0 under a wreck's 0.3 grips at 0.55, not the 0.3 the least of the two
/// gave. Restitution needs no mixing here: every body has none.
///
/// It also drops a ragdoll limb's contacts with the triangles of a fixed
/// model's shapes on layers the ragdoll's layer does not meet
/// ([`collision_layers::meets_ragdolls`]; [`CollisionShape::off_ragdoll`]).
///
/// And, for a helicopter an AI flies (a delivery's), a winch cable's
/// link meets the ground one way only: pushed up out
/// of it, never down under it, so a link the hook dragged under a terrain
/// cell (its helicopter set down with the hook at the ground) rises back
/// through it when the cable is pulled up. Invented: the 360 puts links on
/// layer 27 (0x821962B8), whose Havok filter against the ground is not
/// traced; a helicopter in VzaCon001 (#1363, 2026-12-13) sat with its
/// links held under the ground and could not climb with its load.
///
/// Likewise the ground never pushes such a helicopter's body down: one whose
/// box (its rotor's span) has an edge under a bank rises out of it rather
/// than being held there (invented, the same VzaCon001 helicopter set
/// down against a slope, an edge 0.7 m under it, could not climb at full
/// lift).
///
/// And a vehicle's bumper shapes ([`VehicleSpec::bumpers`]) meet no
/// terrain and no building ([`collision_layers::BUMPER_LAYER`]), only the
/// fixed models that are props.
///
/// And two cars that met head on, level, push each other level
/// ([`Physics::watch_head_ons`]; fitted to measured hits).
struct HavokFriction<'a> {
    head_ons: &'a HeadOns,
    off_ragdoll: &'a HashMap<r::ColliderHandle, Arc<[(u32, u32)]>>,
    keys: &'a HashMap<r::ColliderHandle, StaticKey>,
    links: &'a [r::ColliderHandle],
    rotors: &'a [r::ColliderHandle],
    bumpers: &'a HashSet<r::ColliderHandle>,
    fixed_props: &'a HashSet<r::ColliderHandle>,
}

impl r::PhysicsHooks for HavokFriction<'_> {
    /// One object's own bodies never meet each other; any others meet
    /// by their groups ([`filtered_apart`]).
    fn filter_contact_pair(&self, context: &r::PairFilterContext) -> Option<r::SolverFlags> {
        let (Some(a), Some(b)) = (
            context.colliders.get(context.collider1),
            context.colliders.get(context.collider2),
        ) else {
            return Some(r::SolverFlags::COMPUTE_RIGID_IMPULSES);
        };
        let (h1, h2) = (context.collider1, context.collider2);
        let over = |bumper, other| {
            self.bumpers.contains(&bumper)
                && self.keys.contains_key(&other)
                && !self.fixed_props.contains(&other)
        };
        if over(h1, h2) || over(h2, h1) {
            return None;
        }
        (!filtered_apart(a.user_data, b.user_data))
            .then_some(r::SolverFlags::COMPUTE_RIGID_IMPULSES)
    }

    fn modify_solver_contacts(&self, context: &mut r::ContactModificationContext) {
        let (Some(a), Some(b)) = (
            context.colliders.get(context.collider1),
            context.colliders.get(context.collider2),
        ) else {
            return;
        };
        let limb = |c: &r::Collider| c.collision_groups().memberships.contains(RAGDOLL);
        let passed = |handle, subshape: u32| {
            self.off_ragdoll
                .get(&handle)
                .is_some_and(|runs| runs.iter().any(|&(s, e)| (s..e).contains(&subshape)))
        };
        let (limb_a, limb_b) = (limb(a), limb(b));
        let (h1, h2) = (context.collider1, context.collider2);
        let mixed = (a.friction() * b.friction()).max(0.0).sqrt();
        let cell = |h| matches!(self.keys.get(&h), Some(StaticKey::Cell(_)));
        // How the ground may push the body (+1 the second, -1 the first,
        // along the normal) and the least upward share it keeps: a link
        // only up, a helicopter anything but down.
        let one_way = |h| {
            if self.links.contains(&h) {
                Some(0.0)
            } else if self.rotors.contains(&h) {
                Some(-0.1)
            } else {
                None
            }
        };
        let link_side = if cell(h1) {
            one_way(h2).map(|least| (1.0, least))
        } else if cell(h2) {
            one_way(h1).map(|least| (-1.0, least))
        } else {
            None
        };
        // Two cars that met head on: the way from the first's to the
        // second's, and up from the ground they stand on.
        let head_on = (context.rigid_body1.zip(context.rigid_body2))
            .filter(|&(x, y)| self.head_ons.meet(x, y, HeadOn::Level))
            .and_then(|(x, y)| {
                let (x, y) = (context.bodies.get(x)?, context.bodies.get(y)?);
                let way = vec3(y.center_of_mass() - x.center_of_mass());
                Some((way, up_from_ground(top_of(x), top_of(y))))
            });
        if let Some(m) = context.rigid_mut() {
            if let Some((side, least)) = link_side
                && m.normal.y * side <= least
            {
                m.solver_contacts.clear();
                return;
            }
            let through = (limb_a && passed(h2, m.manifold.subshape2))
                || (limb_b && passed(h1, m.manifold.subshape1));
            if through {
                m.solver_contacts.clear();
                return;
            }
            *m.friction = mixed;
            if let Some(way) = head_on.and_then(|(way, up)| level_push(vec3(*m.normal), way, up)) {
                *m.normal = vector(way);
            }
        }
    }
}

/// The speeds a normal impulse `j`, solved between a car (inverse mass
/// `a`) and a loose body (`b`), would have given each of them under the
/// 360's mass changer ([`CAR_MASS_CHANGE`] on the body's side): the same
/// closing speed `j (a + b)` removed with the body's inverse mass doubled.
fn mass_changed(j: f32, a: f32, b: f32, k: f32) -> (f32, f32) {
    let changed = j * (a + b) / (a + k * b);
    (changed * a, changed * k * b)
}

/// The share of the mass of goods of `good` kg that a truck of `truck` kg
/// carrying them feels, by the mass changer the 360 puts on their contacts.
///
/// From the 360 code:
/// - Goods that are a fake physics prop: the truck's side of the contact is
///   scaled by `min(1, ratio x truck / good)`, theirs by 1 (0x82163308,
///   0x821620F0), so the truck feels their own mass, up to `ratio`
///   ([`FAKE_TO_REAL`]) of its own. It is put on whatever that comes to, over
///   the car's own changer.
/// - Real ones: the car's own, 1 on its side and [`CAR_MASS_CHANGE`] on
///   theirs (0x8219B1F8), so it feels half their mass.
///   Only from a `car`: the changer is its contact listener's (0x8219B038).
///   Another vehicle feels all of it (not traced: left as Rapier has it).
///
/// That a factor scales its body's inverse mass is inferred
/// ([`crate::durability::FakeMass`]).
fn goods_felt(truck: f32, good: f32, fake: bool, car: bool) -> f32 {
    if fake {
        (FAKE_TO_REAL * truck / good.max(1e-3)).min(1.0)
    } else if car {
        1.0 / CAR_MASS_CHANGE
    } else {
        1.0
    }
}

/// A car body's level speed (m/s): how fast its origin moves across the
/// ground, x and z only, with no sign (the 360's +0x174, there in km/h).
fn level_speed(b: &r::RigidBody) -> f32 {
    let v = b.velocity_at_point(b.translation());
    v.x.hypot(v.z)
}

/// The share of a car's engine push left at `speed` (m/s) under its
/// `MaxSpeed` `top`: all of it up to 0.9 `top`, none from `top` on. From
/// the 360 code: `(top - v) / (0.1 top)` clamped to 0..1 (0x8219C66C).
fn max_speed_fade(top: f32, speed: f32) -> f32 {
    ((top - speed.abs()) / (0.1 * top).max(1e-3)).clamp(0.0, 1.0)
}

/// A car's push with no player's character aboard, m/s² for each newton-metre
/// its engine gives. From the 360 code (0x82DE8C38, read at 0x8219C6E8).
const UNRIDDEN_PUSH: f32 = 0.025;

/// How hard a car's brake (0 to 1) is held from which that push is left out.
/// From the 360 code (0x820D3254, 0x8219C648..0x8219C650).
const UNRIDDEN_BRAKE: f32 = 0.9;

/// Whether two colliders are of one object's system group, so never meet:
/// a broken model's pieces, a tank's hull, turret and gun.
///
/// From the 360 code: the world's group filter (0x824CD1A0) refuses a
/// pair whose filter words (system group in the top 16 bits) share a
/// group other than 0, before the layer table. Each physics object takes
/// fresh groups as it is set up (0x8216C428: a world-wide counter, 1 to
/// 0xFFFE) and keeps them through rebuilds, its bodies taking the one
/// their record's bits 5..8 of word 6 pick (0x8216BC08 -> 0x8216C090;
/// 0 on 16,077 of the install's 16,088 bodies, from samples). The
/// sub-system test after it (bits 5..9) refuses a pair whose ids differ
/// and are both other than 0: only light rubble has one
/// ([`rubble_sub_system`]; every other object's is 0, vtable +0x104,
/// 0x828280B0). Here a collider's `user_data` holds its group (the low 16
/// bits, 0 for none) and over it its sub-system id.
fn filtered_apart(a: u128, b: u128) -> bool {
    let (group_a, group_b) = (a & 0xFFFF, b & 0xFFFF);
    let (sub_a, sub_b) = (a >> SUB_SYSTEM_SHIFT, b >> SUB_SYSTEM_SHIFT);
    (group_a != 0 && group_a == group_b) || (sub_a != 0 && sub_b != 0 && sub_a != sub_b)
}

/// Where a collider's `user_data` holds its sub-system id.
const SUB_SYSTEM_SHIFT: u32 = 16;

/// The sub-system id of a piece weighing `tonnes` that `parent` broke
/// into: 1 to 30 by its parent for a light one, 0 for a heavy one.
///
/// From the 360 code: a debris body's (vtable +0x104, 0x8218B818) is its
/// parent's id modulo 30, plus 1, when the piece is light
/// ([`LIGHT_BELOW_TONNES`](crate::disposer::LIGHT_BELOW_TONNES): its spawn
/// record's bit 0x10, set by 0x8220A9A8) and its template's
/// `_DebrisPhysics` has `UseLimitedCollision` (the default, and on every
/// debris template read). So light pieces of two break-ups pass through
/// each other, and meet everything else.
fn rubble_sub_system(parent: u32, tonnes: f32) -> u128 {
    if tonnes < crate::disposer::LIGHT_BELOW_TONNES {
        u128::from(parent % 30 + 1)
    } else {
        0
    }
}

fn vector(v: Vec3) -> r::Vector {
    r::Vector::from_array(v.to_array())
}

fn vec3(v: r::Vector) -> Vec3 {
    Vec3::from_array(v.to_array())
}

fn pose(position: Vec3, rotation: Quat) -> r::Pose {
    r::Pose::from_parts(
        vector(position),
        r::Rotation::from_array(rotation.to_array()),
    )
}

/// Inertia this small against another axis's is raised to it (0x82167500,
/// its caller's argument from 0x820BAFBC).
const INERTIA_FLOOR: f32 = 1.0 / 15.0;
/// Every inertia the game sets is this much over what it worked out
/// (0x82167500, 0x820F9274).
const INERTIA_SCALE: f32 = 16.0 / 15.0;

/// An inertia as the 360 code sets it on a body (0x82167500): each axis
/// (its row's length) under [`INERTIA_FLOOR`] of another's raised to that,
/// weighed against the first other axis in turn (x against y, else z; y
/// against x, else z; z against x, else y) by their lengths before any is
/// raised, and the whole then made [`INERTIA_SCALE`] larger.
fn clip_inertia(i: Mat3) -> Mat3 {
    let rows = [i.row(0), i.row(1), i.row(2)];
    let len = rows.map(|r| r.length());
    let mut out = rows;
    for (k, (a, b)) in [(0, (1, 2)), (1, (0, 2)), (2, (0, 1))] {
        for other in [a, b] {
            let ratio = len[k] / len[other];
            if ratio < INERTIA_FLOOR {
                out[k] *= INERTIA_FLOOR / ratio;
                break;
            }
        }
    }
    Mat3::from_cols(out[0], out[1], out[2]).transpose() * INERTIA_SCALE
}

/// The mass and inertia (kg m², model axes) a tank, boat or helicopter's
/// chassis body ends up with. From the 360 code: each such object's set-up
/// hands its template's `Mass` (record word 0) to its physics (vtable
/// +0x128, 0x82182848), which gives it to its first body ([`CHASSIS`])
/// and, from the body's `PHY2` record, sets its inertia to the record's
/// times that mass over the record's, clipped (0x82167700,
/// [`clip_inertia`]); setting the mass alone leaves the inertia be
/// (0x8262C088). With no `Mass` it keeps the record's mass, and the body
/// builder clips the record's inertia (0x8216A290).
///
/// [`CHASSIS`]: crate::vehicle::CHASSIS
fn chassis_mass(c: &crate::vehicle::Chassis, mass: Option<f32>) -> (f32, Mat3) {
    match mass.filter(|m| *m > 0.0 && c.mass > 0.0) {
        Some(m) => (m, clip_inertia(c.inertia * (m / c.mass))),
        None => (c.mass, clip_inertia(c.inertia)),
    }
}

/// A hinged part's body (a tank's turret or its gun) as the 360's turret
/// update sizes it against its vehicle's chassis body (0x82273E48, from
/// 0x82273F90): with the chassis at least [`HINGE_LEAST`] kg, the part's
/// mass is first set to [`HINGE_INERTIA_SHARE`] of the chassis's and its
/// inertia scaled to that from its `PHY2` record's (0x82629D80, then
/// 0x82167700, clipped as [`clip_inertia`]), then its mass alone set to
/// [`HINGE_MASS_SHARE`] of the chassis's (0x82629D80 again, which leaves
/// the inertia be). Xenia tank3b: the M1A2's turret and gun 320 kg each
/// (inverse mass 1/320) on its 32,000 kg chassis. A lighter chassis
/// leaves the record as it is.
pub(crate) fn hinge_body(record: crate::vehicle::Chassis, chassis: f32) -> crate::vehicle::Chassis {
    if chassis.is_nan() || chassis < HINGE_LEAST || record.mass <= 0.0 {
        return record;
    }
    crate::vehicle::Chassis {
        mass: chassis * HINGE_MASS_SHARE,
        inertia: clip_inertia(record.inertia * (chassis * HINGE_INERTIA_SHARE / record.mass)),
        centre_of_mass: record.centre_of_mass,
    }
}

/// [`hinge_body`]'s constants, from the 360 code (0x82273E48): the least
/// chassis mass (0x820B7A44), the share its inertia is scaled to
/// (0x820BB468) and the share it keeps as its mass (0x820B7AE0).
const HINGE_LEAST: f32 = 1.0e-4;
const HINGE_INERTIA_SHARE: f32 = 0.1;
const HINGE_MASS_SHARE: f32 = 0.01;

/// A static collision shape, shared between every place it is used.
#[derive(Clone)]
pub struct CollisionShape {
    shape: r::SharedShape,
    pub triangles: usize,
    /// Cut from the model's visible triangles, standing in for collision
    /// the model doesn't carry (`PHY2`).
    pub stand_in: bool,
    /// How the model comes loose when knocked, if its `PHY2` has bodies
    /// that move.
    pub loose: Option<Arc<Loose>>,
    /// How it comes loose as one, its box a single piece, if its `PHY2`
    /// has no body that moves (or none at all) and it is small enough
    /// ([`LOOSE_SIZE`]): for a template whose objects are physics props
    /// (`_PropPhysics`: a café chair, a planter), whose mass it is given
    /// ([`Loose::weighing`]).
    pub whole: Option<Arc<Loose>>,
    /// How it slides and bounces: [`BodyMaterial::of`] its `PHY2`'s first
    /// body that moves, else its first; `None` without a body.
    pub material: Option<BodyMaterial>,
    /// What its triangles are made of ([`crate::surface`]): runs of
    /// (first triangle, surface name hash) in triangle order; empty when
    /// nothing says (surface 0).
    pub surfaces: Arc<[(u32, u32)]>,
    /// What of it stands in an AI's way ([`PathSolid`]).
    pub path: PathSolid,
    /// Its shapes no vehicle meets ([`Ghost`]), if it has both kinds.
    pub ghost: Option<Ghost>,
    /// Runs of its triangles (first, past the last) on layers a vehicle
    /// meets but a ragdoll does not ([`collision_layers::meets_ragdolls`]:
    /// foliage): a limp body passes through them.
    pub off_ragdoll: Arc<[(u32, u32)]>,
    /// The box round all its `PHY2` shapes on parts it shows intact,
    /// leaves and shapes nothing meets included (model space), as a path
    /// search sizes it up. From the 360 code: an obstacle's box is its
    /// entity's (0x821861B0), the union of each of its live bodies' shape
    /// boxes (0x82182E90: every body with a world body, +0x38; bodies on
    /// hidden parts are dropped when it is rebuilt, 0x82152780). `None`
    /// without `PHY2` shapes.
    pub entity_box: Option<(Vec3, Vec3)>,
    /// Its standing shapes as laid out, to split them by another preset
    /// ([`CollisionShape::as_preset`]); `None` without `PHY2` shapes.
    pub source: Option<Arc<ShapeSource>>,
    /// Its leaves, as the world's queries meet them, if it shows any. From
    /// the 360 code: a `PHY2` leaf shape (its class [`FOLIAGE`](m2_assets::physics::FOLIAGE);
    /// flags bit 3 on a shape that isn't a mesh) takes its preset's seventh
    /// layer (0x8216C308): 19 for a building or a prop, which the path
    /// search's sweeps ([`PATH_MASK`](collision_layers::PATH_MASK),
    /// 0x822E6FD8) and the gunners' sight lines
    /// ([`SIGHT_MASK`](collision_layers::SIGHT_MASK), 0x822C95D8) both see.
    /// So an AI's path goes round a bush and its gunner doesn't see through
    /// one.
    ///
    /// In the alpha they stand as a sensor that those two kinds of query,
    /// the camera's clearance and people's steps meet (its `LEAVES` group):
    /// no body bumps into them and shots pass, but people walk round them
    /// ([`walkers`]: the 360's filter has layer 19 meet a person's proxy,
    /// layer 21, both ways). (It has layer 19 meet a vehicle's layers 8, 9
    /// and 11 too, and every contact point on layer 19 is soft, so the
    /// alpha drives through it, slowed only as its soft contact slows it,
    /// [`Physics::soften_in_leaves`].) A loose prop's leaves would take layer 18
    /// (its preset has no seventh layer); they are left out.
    pub leaves: Option<r::SharedShape>,
}

/// Shapes of a model that no vehicle meets and the world's queries still
/// see. From the 360 code: a `_BuildingPhysics` shape takes its layer from
/// its flags (0x8216C308), and the world's filter (0x82164A58) has a
/// vehicle's hull layers (8 and 9, 0x82189448) meet only some layers
/// ([`collision_layers::meets_vehicles`]). A jungle rock cluster's AI box
/// (flags 0x25, layer 4), a canopy's flags 5 shapes and the
/// `..._aicollision` bridges' shapes (layer 30) are on layers they don't
/// meet, while the path search (0x822E6FD8) and the AI's sight lines see
/// layer 4 and 30. So a tank drives through such a box that its path goes
/// round.
///
/// In the alpha they stand apart from the model's other shapes as a
/// sensor: no body bumps into them, and every query sees them but a
/// wheel's look for the ground. People still walk into them (inferred:
/// the filter's layers 27 and 28, which meet them, aren't named, and
/// which layer people are on isn't traced).
#[derive(Clone)]
pub struct Ghost {
    shape: r::SharedShape,
    /// What of them stands in an AI's way.
    pub path: PathSolid,
}

impl fmt::Debug for Ghost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ghost").field("path", &self.path).finish()
    }
}

/// What of a model a path search meets. From the 360 code: its sweeps and
/// nose checks see only the layers of [`PATH_MASK`](crate::collision_layers::PATH_MASK),
/// and a building's shapes take their layers shape by shape
/// ([`layer_of`](crate::collision_layers::layer_of)).
#[derive(Clone, Default)]
pub enum PathSolid {
    /// All of it.
    #[default]
    All,
    /// None: a chain-link fence, which an AI drives through.
    Nothing,
    /// Only these of its shapes.
    Part(r::SharedShape),
}

impl PathSolid {
    /// A model with some shapes left out: `triangles` of `vertices` are
    /// those a path search meets.
    pub fn of(vertices: &[Vec3], triangles: &[[u32; 3]]) -> Self {
        CollisionShape::mesh(vertices, triangles).map_or(Self::Nothing, |m| Self::Part(m.shape))
    }
}

/// One standing `PHY2` shape of a model ([`ShapeSource`]): its flags and
/// kind, which give its layer, and its run of the triangles.
#[derive(Clone, Debug, PartialEq)]
struct ShapeRun {
    flags: u32,
    kind: u32,
    triangles: std::ops::Range<u32>,
}

/// A model's standing `PHY2` shapes as [`CollisionShape::for_model`] laid
/// them out, kept to split them again by another preset
/// ([`CollisionShape::as_preset`]): their points (model space), triangles
/// and runs.
#[derive(Clone, Debug)]
pub struct ShapeSource {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    runs: Vec<ShapeRun>,
}

impl ShapeSource {
    /// Bytes it keeps (its points, triangles and runs).
    pub fn bytes(&self) -> usize {
        self.vertices.len() * std::mem::size_of::<Vec3>()
            + self.triangles.len() * 12
            + self.runs.len() * std::mem::size_of::<ShapeRun>()
    }
}

/// Models' collision split by a preset other than the building's, made
/// once for each model and preset ([`Physics::add_static_as`]).
///
/// Each is kept while its model's own collision is held somewhere (the
/// loaded model's, or a static standing on it), and let go after: a model
/// read again, at another level or after being freed, is a new
/// [`ShapeSource`], and its old split would never be asked for again. (Kept
/// for good, they grew by a triangle mesh and a source at every re-read
/// for as long as the game ran.)
///
/// The entry holds its source weakly, which also keeps the source's address
/// from being given to another model while the entry is there.
#[derive(Default)]
struct PresetShapes(HashMap<(usize, Preset), PresetShape>);

/// One of [`PresetShapes`].
struct PresetShape {
    of: Weak<ShapeSource>,
    /// The split, its own `source` left out (it would hold `of` for good);
    /// `None` when the preset splits it no other way.
    made: Option<CollisionShape>,
}

impl PresetShapes {
    /// [`CollisionShape::as_preset`] of `shape`, from those made before if
    /// it is there.
    fn of(&mut self, shape: &CollisionShape, preset: Preset) -> Option<CollisionShape> {
        let source = shape.source.as_ref()?;
        let id = (Arc::as_ptr(source) as usize, preset);
        if !self.0.contains_key(&id) {
            self.0.retain(|_, e| e.of.strong_count() > 0);
            let made = shape.as_preset(preset).map(|mut made| {
                made.source = None;
                made
            });
            let of = Arc::downgrade(source);
            self.0.insert(id, PresetShape { of, made });
        }
        let mut made = self.0.get(&id)?.made.clone()?;
        made.source = Some(source.clone());
        Some(made)
    }
}

/// A model's shapes split by what meets them under a preset.
#[derive(Default)]
struct Split {
    /// What vehicles meet, and of it what a path search meets (and
    /// whether some is left out).
    solid: Vec<[u32; 3]>,
    path: Vec<[u32; 3]>,
    path_part: bool,
    /// What no vehicle meets ([`Ghost`]), and of it what a path search
    /// meets.
    ghost: Vec<[u32; 3]>,
    ghost_path: Vec<[u32; 3]>,
    ghost_part: bool,
    /// Runs of `solid` a ragdoll passes through.
    off_ragdoll: Vec<(u32, u32)>,
}

/// Splits `runs` of `triangles` by `preset`'s layers: a shape on a layer
/// a vehicle meets is solid, the rest ghosts; each is in a path search's
/// way when [`PATH_MASK`](collision_layers::PATH_MASK) has its layer. A
/// model of no shape a vehicle meets keeps them all solid (none such is
/// known among the buildings; kept as before).
fn split_shapes(runs: &[ShapeRun], triangles: &[[u32; 3]], preset: Preset) -> Split {
    let mut out = Split::default();
    for r in runs {
        let layer = layer_of(preset.layers(), r.flags, r.kind);
        let tris = &triangles[r.triangles.start as usize..r.triangles.end as usize];
        let seen = seen_by(collision_layers::PATH_MASK, layer);
        if collision_layers::meets_vehicles(layer) {
            if seen {
                out.path.extend_from_slice(tris);
            } else {
                out.path_part = true;
            }
            if !collision_layers::meets_ragdolls(layer) {
                let from = out.solid.len() as u32;
                out.off_ragdoll.push((from, from + tris.len() as u32));
            }
            out.solid.extend_from_slice(tris);
        } else {
            if seen {
                out.ghost_path.extend_from_slice(tris);
            } else {
                out.ghost_part = true;
            }
            out.ghost.extend_from_slice(tris);
        }
    }
    if out.solid.is_empty() {
        out.solid = std::mem::take(&mut out.ghost);
        out.path_part |= out.ghost_part;
        out.path = std::mem::take(&mut out.ghost_path);
        out.ghost_part = false;
    }
    out
}

/// `runs` of `triangles` (first, past the last) as they fall in the mesh
/// [`CollisionShape::mesh_of`] keeps of them, which drops the degenerate
/// ones and so renumbers the rest.
fn kept_runs(vertices: &[Vec3], triangles: &[[u32; 3]], runs: &[(u32, u32)]) -> Arc<[(u32, u32)]> {
    if runs.is_empty() {
        return Arc::new([]);
    }
    let n = vertices.len() as u32;
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut kept = 0u32;
    for (k, t) in triangles.iter().enumerate() {
        if !(t.iter().all(|&i| i < n) && t[0] != t[1] && t[1] != t[2] && t[0] != t[2]) {
            continue;
        }
        let k = k as u32;
        if runs.iter().any(|&(a, b)| (a..b).contains(&k)) {
            match out.last_mut() {
                Some(last) if last.1 == kept => last.1 = kept + 1,
                _ => out.push((kept, kept + 1)),
            }
        }
        kept += 1;
    }
    out.into()
}

/// Whether a path search meets `PHY2` shape `s` of a building's model.
fn in_ais_way(s: &m2_assets::physics::Shape) -> bool {
    seen_by(
        collision_layers::PATH_MASK,
        layer_of(&collision_layers::BUILDING, s.flags(), s.kind()),
    )
}

impl fmt::Debug for PathSolid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::All => "All",
            Self::Nothing => "Nothing",
            Self::Part(_) => "Part",
        })
    }
}

impl fmt::Debug for CollisionShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CollisionShape")
            .field("triangles", &self.triangles)
            .field("stand_in", &self.stand_in)
            .field("loose", &self.loose)
            .field("whole", &self.whole)
            .finish()
    }
}

/// A `PHY2` shape as [`CollisionShape::shape_meshes`] gives it, last whether
/// it stands in an AI's way ([`PathSolid`]): its own node and its body's
/// ([`shape_nodes`](m2_assets::physics::Physics::shape_nodes)),
/// its vertices (model space) and triangles.
pub type ShapeMesh = ([u16; 2], Vec<Vec3>, Vec<[u32; 3]>, bool);

/// How a prop comes loose when a vehicle or a blast knocks it (its `PHY2`
/// has bodies that move: traffic lights, plants, barricades, poles): its
/// standing collision goes and its pieces fly.
///
/// Most such models are broken up beforehand: a fixed body holds the
/// parts shown intact, and the pieces it breaks into sit on moving
/// bodies whose nodes the model shows in neither state (10,356 of the
/// 10,647 moving bodies of the island's placed models). Those break: the
/// model is drawn wrecked (the stump or base left standing) and the
/// pieces fly, drawn where they land. A model whose moving bodies it
/// shows intact (a barricade) goes as one, drawn whole.
///
/// The `PHY2` constraints that would hold pieces together (a door on its
/// hinge) are not read: each piece goes its own way. Nothing of a broken
/// prop stands in the way afterwards (its base included).
///
/// Some of those that break have mass in the body they show intact too
/// (containers, barricades, PmcCon013's toolbox: 114 of the state
/// layers' models), so whole they move as one ([`intact`](Self::intact)).
#[derive(Clone)]
pub struct Loose {
    pub pieces: Vec<LoosePiece>,
    /// Breaks into its pieces, the rest of it drawn wrecked.
    pub breaks: bool,
    /// One that [`breaks`](Self::breaks), moving whole before it does:
    /// `None` where the bodies it shows intact are fixed. From the 360
    /// code: the body builder (0x8216A410) makes any body with mass a
    /// moving one.
    pub intact: Option<Arc<Loose>>,
    /// The moving bodies' mass, kg: what a vehicle has to shift.
    pub mass: f32,
    /// Each node's place in the model at rest.
    rest: Vec<Mat4>,
    /// For each node, the piece it goes with: the nearest at or above it
    /// (`None`: it stays put).
    owner: Vec<Option<usize>>,
    /// For each node, whether it is drawn with its piece whatever the
    /// model's state shows (a broken prop's pieces).
    flying: Vec<bool>,
}

impl Loose {
    /// The bytes of its pieces not met before, for the memory log.
    pub fn memory(&self, seen: &mut Seen) -> u64 {
        let pieces: u64 = self.pieces.iter().map(|p| seen.shape(&p.shape)).sum();
        let own = self.pieces.capacity() * size_of::<LoosePiece>()
            + self.rest.capacity() * size_of::<Mat4>()
            + self.owner.capacity() * size_of::<Option<usize>>();
        pieces + own as u64 + self.intact.as_ref().map_or(0, |l| l.memory(seen))
    }
}

impl fmt::Debug for Loose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Loose")
            .field("pieces", &self.pieces.len())
            .field("breaks", &self.breaks)
            .field("mass", &self.mass)
            .finish()
    }
}

/// How a `PHY2` body slides, bounces and slows: what the game gives the
/// Havok body it makes of one.
///
/// From the 360 code: the body builder (0x8216A290) starts from Havok's
/// rigid-body defaults (0x82621820: no linear damping, 0.05 angular, 0.5
/// friction, 0.4 restitution, 200 m/s and 200 rad/s at most), then sets
/// the record's friction, no restitution, the record's angular damping
/// but [`MIN_ANGULAR_DAMPING`] at least, and caps the speeds at
/// [`MAX_LINEAR_SPEED`] and [`MAX_ANGULAR_SPEED`]; linear damping stays
/// none. Havok mixes two bodies' friction as the square root of their
/// product; Rapier's average gives the same for the equal values the
/// samples have.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyMaterial {
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
}

/// The least angular damping the game gives a `PHY2` body (0x8216A390,
/// its constant 0x820B8034). From the 360 code.
pub const MIN_ANGULAR_DAMPING: f32 = 0.8;
/// The fastest a `PHY2` body moves and turns, m/s and radians a second
/// (0x8216A400, its constants 0x820F9628 and 0x820F8CC4: 132 and 3π).
/// From the 360 code.
pub const MAX_LINEAR_SPEED: f32 = 132.0;
pub const MAX_ANGULAR_SPEED: f32 = 3.0 * std::f32::consts::PI;

impl BodyMaterial {
    /// What the game makes of body record `body`.
    pub fn of(body: &Body) -> Self {
        let damping = body.angular_damping();
        Self {
            friction: body.friction(),
            restitution: 0.0,
            linear_damping: 0.0,
            // As the game's compare: one not over the floor (NaN too) gets
            // the floor.
            angular_damping: if damping > MIN_ANGULAR_DAMPING {
                damping
            } else {
                MIN_ANGULAR_DAMPING
            },
        }
    }

    /// What the game makes of the commonest record (0.3 throughout, on
    /// 16,070 of `vz.wad`'s 16,088 bodies; from samples), for a piece
    /// whose own body isn't known.
    pub const COMMON: Self = Self {
        friction: 0.3,
        restitution: 0.0,
        linear_damping: 0.0,
        angular_damping: MIN_ANGULAR_DAMPING,
    };

    /// How a loose piece not made from a `PHY2` body (one of the few
    /// broken-off pieces whose model has none for it) slows in the air and
    /// slides. Invented.
    const DEBRIS: Self = Self {
        friction: 0.8,
        restitution: 0.0,
        linear_damping: 0.2,
        angular_damping: 0.2,
    };
}

/// One piece of a [`Loose`] prop: boxes round its `PHY2` shapes, in the
/// space of the node it moves.
#[derive(Clone)]
pub struct LoosePiece {
    /// The node it moves, with those under it; `None` for the whole
    /// model, in model space.
    pub node: Option<u16>,
    shape: r::SharedShape,
    /// Kilograms.
    pub mass: f32,
    /// Its centre of mass, in its node's space: its `PHY2` body's own (the
    /// 360 builds the body with it, record +0x28, 0x8216A290); `None`
    /// where its shape's own stands in.
    pub heart: Option<Vec3>,
    /// How it slides and slows.
    pub material: BodyMaterial,
    /// Model space to the node's space, at rest.
    pub from_model: Mat4,
}

/// The centre of mass of `PHY2` bodies taken as one, each a record and
/// where its node is.
fn heart_of<'a>(
    bodies: impl IntoIterator<Item = (&'a m2_assets::physics::Body, Mat4)>,
) -> Option<Vec3> {
    let (kg, sum) = bodies
        .into_iter()
        .map(|(b, at)| (b.mass, at.transform_point3(Vec3::from(b.centre_of_mass))))
        .filter(|(kg, at)| *kg > 0.0 && kg.is_finite() && at.is_finite())
        .fold((0.0, Vec3::ZERO), |(m, s), (kg, at)| (m + kg, s + at * kg));
    (kg > 0.0).then(|| sum / kg)
}

impl LoosePiece {
    /// A box of half extents `half` about `centre` (model space), moving
    /// node `node`, which sits at the model's origin at rest; of the
    /// commonest body ([`BodyMaterial::COMMON`]).
    pub fn block(node: Option<u16>, centre: Vec3, half: Vec3, mass: f32) -> Self {
        Self {
            heart: None,
            node,
            shape: r::SharedShape::compound(vec![(
                pose(centre, Quat::IDENTITY),
                r::SharedShape::cuboid(half.x, half.y, half.z),
            )]),
            mass,
            material: BodyMaterial::COMMON,
            from_model: Mat4::IDENTITY,
        }
    }

    /// Its mass about its own centre of mass, its inertia its shape's.
    fn mass_properties(&self) -> r::MassProperties {
        let mut out = self.shape.mass_properties(1.0);
        out.set_mass(self.mass, true);
        if let Some(heart) = self.heart {
            out.local_com = vector(heart);
        }
        out
    }

    /// The middle of its box, in its node's space.
    pub fn centre(&self) -> Vec3 {
        let b = self.shape.compute_local_aabb();
        (vec3(b.mins) + vec3(b.maxs)) * 0.5
    }

    /// How big it is: its box's diagonal, metres.
    pub fn size(&self) -> f32 {
        self.extent().length()
    }

    /// Too small for a body of its own when it breaks off: its box's
    /// longest side under [`SMALL_PIECE`].
    pub fn is_small(&self) -> bool {
        self.extent().max_element() < SMALL_PIECE
    }

    /// Its box's sides along its node's axes, metres.
    pub fn extent(&self) -> Vec3 {
        let b = self.shape.compute_local_aabb();
        vec3(b.maxs) - vec3(b.mins)
    }
}

impl fmt::Debug for LoosePiece {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoosePiece")
            .field("node", &self.node)
            .field("mass", &self.mass)
            .finish()
    }
}

/// The lightest and heaviest a loose piece is, kg (a `PHY2` body may say
/// 0).
const LOOSE_MASS: f32 = 2.0;
const LOOSE_MOST: f32 = 100_000.0;

/// A `PHY2` body's mass as a loose piece's.
fn loose_mass(mass: f32) -> f32 {
    if mass.is_finite() {
        mass.clamp(LOOSE_MASS, LOOSE_MOST)
    } else {
        LOOSE_MASS
    }
}
/// The thinnest a loose piece's box is, half metres.
const LOOSE_HALF: f32 = 0.02;
/// Models larger than this (their box's diagonal, metres) never come
/// loose: a building with a door that swings, or one that falls to pieces
/// when blown up, stands when a vehicle runs into it.
const LOOSE_SIZE: f32 = 14.0;

/// The bodies that a model which breaks apart moves by while it is whole:
/// those with mass on the nodes it shows intact (`off`: a node it doesn't);
/// none where one of them is fixed, which holds it.
fn whole_bodies(p: &Phy2, off: impl Fn(usize) -> bool) -> Vec<usize> {
    let shown: Vec<usize> = (p.parts.iter())
        .filter(|q| !off(q.node as usize))
        .filter_map(|q| q.body)
        .filter(|&b| b < p.bodies.len())
        .collect();
    match shown.iter().any(|&b| p.bodies[b].is_fixed()) {
        true => Vec::new(),
        false => shown,
    }
}

impl Loose {
    /// One that comes loose as `piece` alone, which moves no nodes.
    pub fn single(piece: LoosePiece) -> Self {
        Self {
            mass: piece.mass,
            pieces: vec![piece],
            breaks: false,
            intact: None,
            rest: Vec::new(),
            owner: Vec::new(),
            flying: Vec::new(),
        }
    }

    /// How `model` comes loose by its `PHY2` `p`; `None` unless a body of
    /// it moves.
    fn of(model: &Model<'_>, p: &Phy2) -> Option<Self> {
        let moving: Vec<usize> = (0..p.bodies.len())
            .filter(|&b| !p.bodies[b].is_fixed())
            .collect();
        let b = &model.info.bounds;
        let size = (Vec3::from(b.max) - Vec3::from(b.min)).length();
        if moving.is_empty() || size.is_nan() || size > LOOSE_SIZE {
            return None;
        }
        let hidden = model
            .states
            .as_ref()
            .map(|s| [s.hidden(&model.nodes, false), s.hidden(&model.nodes, true)])
            .unwrap_or_default();
        let off = |wrecked: usize, n: usize| hidden[wrecked].get(n).copied().unwrap_or(false);
        let shapes_of = |b: usize| (0..p.shapes.len()).filter(move |&k| p.body_of(k) == Some(b));
        let body_node = |b: usize| {
            p.parts
                .iter()
                .find(|q| q.body == Some(b))
                .and_then(|q| u16::try_from(q.node).ok())
                .filter(|&n| usize::from(n) < model.nodes.len())
        };
        let rest: Vec<Mat4> = (0..model.nodes.len())
            .map(|n| model.node_to_model(n as u16).unwrap_or(Mat4::IDENTITY))
            .collect();
        // The pieces it breaks into: moving bodies on nodes it doesn't
        // show intact.
        let broken: Vec<(usize, u16)> = moving
            .iter()
            .filter_map(|&b| Some((b, body_node(b)?)))
            .filter(|&(_, n)| off(0, usize::from(n)))
            .collect();
        let breaks = !broken.is_empty();
        // What it weighs whole: the moving bodies it shows intact.
        let whole = match breaks {
            true => whole_bodies(p, |n| off(0, n)),
            false => moving.clone(),
        };
        // As one: what stands in the way intact, in model space.
        let as_one = || {
            let boxes: Vec<_> = (0..p.shapes.len())
                .filter(|&k| standing(p, k, &hidden[0]))
                .filter_map(|k| {
                    let node = p
                        .shape_node(k)
                        .and_then(|n| u16::try_from(n).ok())
                        .and_then(|n| model.node_to_model(n))
                        .unwrap_or(Mat4::IDENTITY);
                    loose_shape(p, k, node)
                })
                .collect();
            (!boxes.is_empty() && !whole.is_empty()).then(|| LoosePiece {
                heart: heart_of(whole.iter().map(|&b| {
                    let n = body_node(b).map_or(Mat4::IDENTITY, |n| rest[usize::from(n)]);
                    (&p.bodies[b], n)
                })),
                node: None,
                shape: r::SharedShape::compound(boxes),
                mass: loose_mass(whole.iter().map(|&b| loose_mass(p.bodies[b].mass)).sum()),
                material: BodyMaterial::of(&p.bodies[whole[0]]),
                from_model: Mat4::IDENTITY,
            })
        };
        let intact = match breaks {
            true => as_one().and_then(|q| Self::with_pieces(model, vec![q], false, rest.clone())),
            false => None,
        };
        let mut pieces = Vec::new();
        if breaks {
            for (b, node) in broken {
                let from_model = rest[usize::from(node)].inverse();
                let boxes: Vec<_> = shapes_of(b)
                    .filter_map(|k| loose_shape(p, k, Mat4::IDENTITY))
                    .collect();
                if boxes.is_empty() || !from_model.is_finite() {
                    continue;
                }
                pieces.push(LoosePiece {
                    heart: heart_of([(&p.bodies[b], Mat4::IDENTITY)]),
                    node: Some(node),
                    shape: r::SharedShape::compound(boxes),
                    mass: loose_mass(p.bodies[b].mass),
                    material: BodyMaterial::of(&p.bodies[b]),
                    from_model,
                });
            }
        } else {
            pieces.extend(as_one());
        }
        let mut out = Self::with_pieces(model, pieces, breaks, rest)?;
        out.intact = intact.map(Arc::new);
        Some(out)
    }

    /// `model` coming loose as one, its collision's box `bounds` (model
    /// space) a single piece of the lightest mass ([`Loose::weighing`]
    /// gives it its own); `None` for one too big ([`LOOSE_SIZE`]).
    fn whole(model: &Model<'_>, (lo, hi): (Vec3, Vec3)) -> Option<Self> {
        let size = (hi - lo).length();
        if !size.is_finite() || size > LOOSE_SIZE {
            return None;
        }
        let half = ((hi - lo) * 0.5).max(Vec3::splat(LOOSE_HALF));
        let piece = LoosePiece::block(None, (lo + hi) * 0.5, half, LOOSE_MASS);
        let rest = (0..model.nodes.len())
            .map(|n| model.node_to_model(n as u16).unwrap_or(Mat4::IDENTITY))
            .collect();
        Self::with_pieces(model, vec![piece], false, rest)
    }

    /// The same, weighing `kg` in all (each piece its share).
    pub fn weighing(&self, kg: f32) -> Self {
        let k = loose_mass(kg) / self.mass.max(f32::EPSILON);
        let mut out = self.clone();
        for p in &mut out.pieces {
            p.mass *= k;
        }
        out.mass = out.pieces.iter().map(|p| p.mass).sum();
        out
    }

    /// A model coming loose as `pieces` (breaking into them with
    /// `breaks`), its nodes at rest where `rest` has them; `None` without
    /// any.
    fn with_pieces(
        model: &Model<'_>,
        pieces: Vec<LoosePiece>,
        breaks: bool,
        rest: Vec<Mat4>,
    ) -> Option<Self> {
        let parents: Vec<_> = model.nodes.iter().map(|n| n.parent).collect();
        Self::on_nodes(&parents, pieces, breaks, rest)
    }

    /// [`with_pieces`](Self::with_pieces) for a model whose nodes hang on
    /// `parents`.
    pub fn on_nodes(
        parents: &[Option<u16>],
        pieces: Vec<LoosePiece>,
        breaks: bool,
        rest: Vec<Mat4>,
    ) -> Option<Self> {
        if pieces.is_empty() {
            return None;
        }
        // Each node goes with the nearest piece at or above it.
        let owner: Vec<Option<usize>> = (0..parents.len())
            .map(|n| {
                let mut at = Some(n as u16);
                for _ in 0..=parents.len() {
                    let here = at?;
                    if let Some(i) = pieces.iter().position(|q| match q.node {
                        Some(m) => m == here,
                        None => true,
                    }) {
                        return Some(i);
                    }
                    at = *parents.get(usize::from(here))?;
                }
                None
            })
            .collect();
        let flying = owner.iter().map(|o| breaks && o.is_some()).collect();
        Some(Self {
            mass: pieces.iter().map(|q| q.mass).sum(),
            pieces,
            breaks,
            intact: None,
            rest,
            owner,
            flying,
        })
    }

    /// For each node, whether it is drawn with its piece whatever the
    /// model's state shows (as
    /// [`GpuModel::draw_moved`](crate::GpuModel::draw_moved) takes).
    pub fn flying(&self) -> &[bool] {
        &self.flying
    }

    /// Where each piece starts, world space, with the model placed at
    /// `placed`.
    pub fn starts(&self, placed: Mat4) -> Vec<Mat4> {
        self.pieces
            .iter()
            .map(|q| placed * q.from_model.inverse())
            .collect()
    }

    /// Each node's place in the model (as
    /// [`GpuModel::draw_moved`](crate::GpuModel::draw_moved) takes), with
    /// the model placed at `placed` and each piece where `places` (world
    /// space, piece order) has it.
    pub fn posed(&self, placed: Mat4, places: &[Mat4]) -> Vec<Mat4> {
        let back = placed.inverse();
        self.rest
            .iter()
            .zip(&self.owner)
            .map(|(&rest, owner)| {
                match owner.and_then(|i| Some((self.pieces.get(i)?, places.get(i)?))) {
                    Some((piece, &now)) => back * now * piece.from_model * rest,
                    None => rest,
                }
            })
            .collect()
    }
}

/// How a model breaks apart when it is destroyed outright (a mission's
/// gate a support strike brings down), from its part states: into the
/// pieces they show only as it breaks
/// ([`PartStates::chunks`](m2_assets::model::PartStates::chunks)), each
/// flying as a box round its geometry, the rest drawn wrecked; and the
/// points its breaking names besides, empty ones (where the videos show
/// fires burning and smoke rising).
///
/// From the 360 code: each piece goes off as an object of the model's
/// `DebrisTemplate` (`CreateObject`, 0x82230030), handed the model's
/// physics resource and the piece's node. A piece 0.25 m or more across
/// (0x823FD540, 0x820DABDC) gets a debris body (class 0x820C86A8): the
/// common builder (0x82182848, 0x8216C570 down to the `PHY2` body
/// builder 0x8216A290) makes it from the model's own `PHY2`, so it slides
/// as its body record says ([`BodyMaterial::of`]), its mass the record's
/// unless the template's `_DebrisPhysics` `Mass` is set (-1 by default,
/// keeping it; 0x8218B728). From samples: 12,643 of the 12,867 pieces of
/// the 1,114 models that break up have such a body, every one 0.3.
/// Not ported: pieces under 0.25 m (the 360 flies them without a body).
#[derive(Clone, Debug)]
pub struct Breakup {
    pub pieces: Loose,
    /// Model space.
    pub points: Vec<Vec3>,
}

/// The body of piece `chunk` in its model's `PHY2` `p`: the first part
/// with a body on the piece's node or one under it, as (its index, the
/// node it is on).
fn chunk_body(p: &Phy2, parent: impl Fn(u16) -> Option<u16>, chunk: u16) -> Option<(usize, u16)> {
    // Bounded: a malformed tree could loop.
    let under = |n: u16| {
        let mut at = Some(n);
        for _ in 0..=p.parts.len().max(64) {
            let here = at?;
            if here == chunk {
                return Some(());
            }
            at = parent(here);
        }
        None
    };
    p.parts.iter().find_map(|q| {
        let b = q.body?;
        let node = u16::try_from(q.node).ok()?;
        under(node)?;
        p.bodies.get(b)?;
        Some((b, node))
    })
}

/// The least a broken-off piece's box measures along its longest side
/// for the piece to get a body, metres: from the 360 code, the debris
/// set-up (0x823FD540) against 0.25 (0x820DABDC).
pub const SMALL_PIECE: f32 = 0.25;
/// How fast a piece without a body gains speed downward, m/s² (0x8218B8D0:
/// -9 at 0x820F98CC, nothing across): the world's own pull
/// ([WORLD_GRAVITY]). From the 360 code.
pub const SMALL_PIECE_FALL: f32 = 9.0;

/// How heavy a broken-off piece is for the room its box takes, kg/m³
/// (stone; its boxes are loose fits, so less than stone's 2,500).
const CHUNK_DENSITY: f32 = 1200.0;

impl Breakup {
    /// How `model` breaks apart, its pieces' boxes round their geometry at
    /// `lod` (or the next level present), each with its body in `phy2`
    /// (the model's) where it has one; `None` unless it has pieces.
    pub fn of(model: &Model<'_>, phy2: Option<&[u8]>, lod: u32) -> Option<Self> {
        let states = model.states.as_ref()?;
        let phy2 = phy2.and_then(|d| Phy2::parse(d).ok());
        let chunks = states.chunks(&model.nodes);
        if chunks.is_empty() {
            return None;
        }
        let (pieces, rest, _) = chunk_pieces(model, &chunks, phy2.as_ref(), lod);
        // Points with nothing drawn on or under them: locators.
        let empty = |n: u16| {
            !model.segments.iter().any(|s| s.node == n)
                && !model.nodes.iter().any(|x| x.parent == Some(n))
        };
        let points = states
            .breaking_points(&chunks)
            .into_iter()
            .filter(|&n| empty(n))
            .filter_map(|n| rest.get(usize::from(n)))
            .map(|m| m.w_axis.truncate())
            .collect();
        Some(Self {
            pieces: Loose::with_pieces(model, pieces, true, rest)?,
            points,
        })
    }
}

/// A flying piece for each of `chunks` (nodes), a box round the geometry
/// under it (but under another of them) at `lod` or the next level
/// present, and each node's place in the model at rest.
fn chunk_pieces(
    model: &Model<'_>,
    chunks: &[u16],
    phy2: Option<&Phy2>,
    lod: u32,
) -> (Vec<LoosePiece>, Vec<Mat4>, Vec<f32>) {
    let lod = (lod..model.info.lod_count.max(lod + 1))
        .find(|&l| model.has_lod(l))
        .unwrap_or(lod);
    let rest: Vec<Mat4> = (0..model.nodes.len())
        .map(|n| model.node_to_model(n as u16).unwrap_or(Mat4::IDENTITY))
        .collect();
    // The chunk a node goes with: itself, or the nearest above it.
    let chunk_of = |n: u16| {
        let mut at = Some(n);
        for _ in 0..=model.nodes.len() {
            let here = at?;
            if chunks.contains(&here) {
                return Some(here);
            }
            at = model.nodes.get(usize::from(here))?.parent;
        }
        None
    };
    // Each chunk's geometry, in its own node's space.
    let mut bounds: HashMap<u16, (Vec3, Vec3)> = HashMap::new();
    for (segment, geometry) in model.lod(lod) {
        if geometry.kind == GeometryKind::Skin {
            continue;
        }
        let Some(chunk) = chunk_of(segment.node) else {
            continue;
        };
        let to_chunk = rest[usize::from(chunk)].inverse() * rest[usize::from(segment.node)];
        for group in &geometry.groups {
            let Some(pos) = group
                .decl
                .find(DeclUsage::Position, 0)
                .and_then(|e| group.vertices.read(e))
            else {
                continue;
            };
            let b = bounds
                .entry(chunk)
                .or_insert((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)));
            for p in pos {
                let v = to_chunk.transform_point3(Vec3::new(p[0], p[1], p[2]));
                *b = (b.0.min(v), b.1.max(v));
            }
        }
    }
    let mut pieces = Vec::new();
    let mut extents = Vec::new();
    for &n in chunks {
        let Some(&(lo, hi)) = bounds.get(&n) else {
            continue;
        };
        let from_model = rest[usize::from(n)].inverse();
        if !from_model.is_finite() || !lo.cmple(hi).all() || !(hi - lo).is_finite() {
            continue;
        }
        let half = ((hi - lo) * 0.5).max(Vec3::splat(LOOSE_HALF));
        extents.push((hi - lo).max_element());
        let found = phy2.and_then(|p| {
            let (b, node) = chunk_body(p, |k| model.nodes.get(usize::from(k))?.parent, n)?;
            Some((p, b, node))
        });
        let body = found.map(|(p, b, _)| &p.bodies[b]);
        // Its body's own shapes, as a loose prop's are
        // ([`Loose::of`]), from the body's node into the piece's;
        // without them, a box round its geometry.
        let shapes: Vec<_> = found
            .map(|(p, b, node)| {
                let to = from_model * rest[usize::from(node)];
                (0..p.shapes.len())
                    .filter(|&k| p.body_of(k) == Some(b))
                    .filter_map(|k| loose_shape(p, k, to))
                    .collect()
            })
            .unwrap_or_default();
        let shape = if shapes.is_empty() {
            vec![(
                pose((lo + hi) * 0.5, Quat::IDENTITY),
                r::SharedShape::cuboid(half.x, half.y, half.z),
            )]
        } else {
            shapes
        };
        pieces.push(LoosePiece {
            heart: found.and_then(|(p, b, node)| {
                heart_of([(&p.bodies[b], from_model * rest[usize::from(node)])])
            }),
            node: Some(n),
            shape: r::SharedShape::compound(shape),
            mass: body.map_or(
                loose_mass(8.0 * half.x * half.y * half.z * CHUNK_DENSITY),
                |b| loose_mass(b.mass),
            ),
            material: body.map_or(BodyMaterial::DEBRIS, BodyMaterial::of),
            from_model,
        });
    }
    (pieces, rest, extents)
}

/// The parts a model's state machines send off as objects of their own
/// (`CreateObject`, [`StateActs::creates`](m2_assets::model::StateActs::creates)):
/// each made a body or a falling point as the 360's `_DebrisPhysics`
/// makes it.
///
/// From the 360 code (`StateOp_CreateObject` 0x82230030): the template
/// the key resolves is made at the bone (the other bone when the command
/// names one, else the part's) with the parent object and the part's node
/// in its spawn record, so the new object is the part going off. From
/// samples: the `DebrisTemplate`s it makes (`debris_stone_lrg`, ...)
/// have no `ModelName` of their own. Inferred: it is drawn as the
/// parent's part.
///
/// From the 360 code (`DebrisPhysics_Activate` 0x823FD540): an object
/// with `_DebrisPhysics` whose model's largest extent is at least
/// [`DEBRIS_BODY_MIN`] becomes a body (kind 14) of its model's `PHY2`
/// bodies (0x821831B0), weighing its `_DebrisPhysics` `Mass` (the
/// record's first field, -1 when not given: the bodies' own, 0x8218B728);
/// a smaller one becomes a point on the list 0x83174FD0, which
/// `Ballistic_Step` (0x8218B8D0) drops at [`DEBRIS_POINT_GRAVITY`] with
/// no collision. Either starts at the speed of its `InitialVelocity`, if
/// any (none here: the spawn gives none). Here the `PHY2` bodies under
/// the part's node make its shape and mass; a part with none flies as a
/// box round its geometry (invented: stone's mass, as [`Breakup`]'s).
pub struct SentOff {
    pieces: Loose,
    /// Per piece: smaller than [`DEBRIS_BODY_MIN`] across (a point).
    small: Vec<bool>,
    /// Per piece: its shape and mass are its `PHY2` bodies'.
    bodied: Vec<bool>,
}

/// Where an object made at node `k` of a model starts, the model placed at
/// `placed` with its nodes at `nodes` (model space): against its root
/// node, as `StateOp_CreateObject` 0x82230030 places it ([`SentOff::piece`]).
fn spawn_place(placed: Mat4, nodes: &[Mat4], k: usize) -> Option<Mat4> {
    let root = nodes.first()?.inverse();
    let at = placed * root * *nodes.get(k)?;
    at.is_finite().then_some(at)
}

/// The least largest extent (m) of a debris object's model that makes it
/// a body; smaller, it is a falling point. From the 360 code:
/// `DebrisPhysics_Activate` 0x823FD540 against 0x820DABDC.
pub const DEBRIS_BODY_MIN: f32 = 0.25;

/// How fast a debris point falls (m/s²): `Ballistic_Step` 0x8218B8D0
/// takes 9.0 off its vertical speed each second.
pub const DEBRIS_POINT_GRAVITY: f32 = 9.0;

impl fmt::Debug for SentOff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SentOff")
            .field("pieces", &self.pieces)
            .finish()
    }
}

impl SentOff {
    /// The bytes of its pieces not met before, for the memory log.
    pub fn memory(&self, seen: &mut Seen) -> u64 {
        self.pieces.memory(seen)
    }

    /// `model`'s parts sent off, `None` unless it has any.
    pub fn of(model: &Model<'_>, phy2: Option<&Phy2>, lod: u32) -> Option<Self> {
        let states = model.states.as_ref()?;
        let mut nodes: Vec<u16> = states
            .machines
            .iter()
            .flat_map(|m| &m.acts)
            .flat_map(|a| &a.creates)
            .map(|c| c.1)
            .collect();
        nodes.sort_unstable();
        nodes.dedup();
        if nodes.is_empty() {
            return None;
        }
        let (mut pieces, rest, extents) = chunk_pieces(model, &nodes, None, lod);
        let small = extents.iter().map(|&e| e < DEBRIS_BODY_MIN).collect();
        let mut bodied = vec![false; pieces.len()];
        if let Some(p) = phy2 {
            // The sent part a node goes with: itself, or the nearest above.
            let part_of = |n: u16| {
                let mut at = Some(n);
                for _ in 0..=model.nodes.len() {
                    let here = at?;
                    if nodes.contains(&here) {
                        return Some(here);
                    }
                    at = model.nodes.get(usize::from(here))?.parent;
                }
                None
            };
            for (i, piece) in pieces.iter_mut().enumerate() {
                let Some(n) = piece.node else { continue };
                let mut boxes = Vec::new();
                let (mut kg, mut material) = (0.0, None);
                let mut hearts = Vec::new();
                for (b, body) in p.bodies.iter().enumerate() {
                    let Some(on) = p
                        .parts
                        .iter()
                        .find(|q| q.body == Some(b))
                        .and_then(|q| u16::try_from(q.node).ok())
                        .filter(|&x| usize::from(x) < rest.len())
                    else {
                        continue;
                    };
                    if part_of(on) != Some(n) {
                        continue;
                    }
                    let to = rest[usize::from(n)].inverse() * rest[usize::from(on)];
                    boxes.extend(
                        (0..p.shapes.len())
                            .filter(|&k| p.body_of(k) == Some(b))
                            .filter_map(|k| loose_shape(p, k, to)),
                    );
                    kg += body.mass;
                    hearts.push((body, to));
                    material.get_or_insert(BodyMaterial::of(body));
                }
                if !boxes.is_empty() {
                    piece.shape = r::SharedShape::compound(boxes);
                    piece.mass = loose_mass(kg);
                    piece.heart = heart_of(hearts);
                    piece.material = material.unwrap_or(BodyMaterial::DEBRIS);
                    bodied[i] = true;
                }
            }
        }
        Some(Self {
            pieces: Loose::with_pieces(model, pieces, true, rest)?,
            small,
            bodied,
        })
    }

    /// The parts sent off as `pieces`, each a body by its own shape.
    pub fn of_pieces(pieces: Loose) -> Self {
        Self {
            small: vec![false; pieces.pieces.len()],
            bodied: vec![true; pieces.pieces.len()],
            pieces,
        }
    }

    /// Whether piece `i` is a falling point (smaller than
    /// [`DEBRIS_BODY_MIN`] across), not a body.
    pub fn is_point(&self, i: usize) -> bool {
        self.small.get(i).copied().unwrap_or(false)
    }

    /// Whether any of what part `i` is drawn with goes with a piece of
    /// `broken` too: the two are the same part of the model. From samples:
    /// 11,136 of the 11,182 parts sent off by the 1,075 models that also
    /// break into pieces are (11,086 of them the piece's own node).
    pub fn in_pieces_of(&self, i: usize, broken: &Loose) -> bool {
        self.pieces
            .owner
            .iter()
            .zip(&broken.owner)
            .any(|(sent, piece)| *sent == Some(i) && piece.is_some())
    }

    /// Piece `i`'s box sides along its node's axes, metres.
    pub fn extent(&self, i: usize) -> Vec3 {
        self.pieces
            .pieces
            .get(i)
            .map_or(Vec3::ZERO, LoosePiece::extent)
    }

    /// Whether piece `i`'s shape and mass are its `PHY2` bodies'.
    pub fn is_bodied(&self, i: usize) -> bool {
        self.bodied.get(i).copied().unwrap_or(false)
    }

    /// The piece part `node` flies as, and where it starts with the model
    /// placed at `placed`: at node `at` (the command's other bone) if
    /// given, else its own, taken against the root node.
    /// `posed` is the model's nodes where it is drawn now (model space),
    /// if it is posed; else they are at rest.
    ///
    /// From the 360 code (`StateOp_CreateObject` 0x82230030): the new
    /// object's transform is the object's, times the inverse of the model
    /// instance's current transform for its root bone slot (+0x2A4), times
    /// the bone's (0x82426F40). 0x828563B8 inverts a transform (position
    /// and quaternion) and 0x828564D0 composes two (labelled
    /// `Quat_FromDir` and `Quat_FromDirUp` before). Verb 0xC20AB66F
    /// (0x82230378) moves the root slot. From samples: 12,776 state
    /// scripts in 1,114 models call it, each naming a bone (2,182
    /// names), seen in the state a sent-off object starts in
    /// (`DebrisState`). Inferred: it names the part, so the new object is
    /// drawn with the part at its origin, as [`posed`](Self::posed) draws
    /// it; and a whole object's root slot is its first node.
    pub fn piece(
        &self,
        node: u16,
        at: Option<u16>,
        placed: Mat4,
        posed: Option<&[Mat4]>,
    ) -> Option<(usize, &LoosePiece, Mat4)> {
        let i = self
            .pieces
            .pieces
            .iter()
            .position(|q| q.node == Some(node))?;
        let k = usize::from(at.unwrap_or(node));
        let start = spawn_place(placed, posed.unwrap_or(&self.pieces.rest), k)?;
        Some((i, &self.pieces.pieces[i], start))
    }

    /// Each node's place in the model (as
    /// [`GpuModel::draw_flying`](crate::GpuModel::draw_flying) takes),
    /// piece `i` where `now` (world space) has it, the model placed at
    /// `placed`; and which nodes go with it.
    pub fn posed(&self, i: usize, placed: Mat4, now: Mat4) -> (Vec<Mat4>, Vec<bool>) {
        let back = placed.inverse();
        let piece = &self.pieces.pieces[i];
        self.pieces
            .rest
            .iter()
            .zip(&self.pieces.owner)
            .map(|(&rest, &owner)| match owner == Some(i) {
                true => (back * now * piece.from_model * rest, true),
                false => (rest, false),
            })
            .unzip()
    }
}

/// Whether `PHY2` shape `k` stands in the way of the model as it stands
/// intact (`hidden` as [`PartStates::hidden`](m2_assets::model::PartStates::hidden)
/// has it): not leaves ([`FOLIAGE`](m2_assets::physics::FOLIAGE)), which
/// vehicles and people go through, nor a shape on a part the model
/// doesn't show intact (its wreck's, the pieces it breaks into).
fn standing(p: &Phy2, k: usize, hidden: &[bool]) -> bool {
    p.shapes.get(k).is_some_and(|s| !s.is_foliage()) && shown(p, k, hidden)
}

/// [`standing`] for a vehicle's body, whose shape with the leaves' flag is
/// its bumper ([`collision_layers::BUMPER_LAYER`]): only its part counts.
fn shown(p: &Phy2, k: usize, hidden: &[bool]) -> bool {
    let Some(s) = p.shapes.get(k) else {
        return false;
    };
    let node = p.parts.get(s.part).map_or(0, |q| q.node as usize);
    !hidden.get(node).copied().unwrap_or(false)
}

/// The shapes body `body` of `PHY2` `p` collides with as a vehicle's
/// body, model space: each standing one's points (its convex radius
/// included), as [`CollisionShape::shape_meshes`] places them. Those of
/// its vehicle hull set if it has any, else the others
/// ([`m2_assets::physics::Shape::is_vehicle_hull`], 0x8216BC08), and
/// whether they are its hull set.
pub(crate) fn body_shapes(model: &Model<'_>, p: &Phy2, body: usize) -> (Vec<Vec<Vec3>>, bool) {
    body_shapes_showing(model, p, body, false)
}

/// [`body_shapes`] with the model's parts showing as it stands intact, or
/// `wrecked`.
pub(crate) fn body_shapes_showing(
    model: &Model<'_>,
    p: &Phy2,
    body: usize,
    wrecked: bool,
) -> (Vec<Vec<Vec3>>, bool) {
    let (shapes, hull) = body_shapes_seen(model, p, body, wrecked);
    (shapes.into_iter().map(|(v, _)| v).collect(), hull)
}

/// [`body_shapes_showing`], each shape with its layer as a vehicle's
/// ([`collision_layers::VEHICLE`], by its flags, 0x8216C308): a car's
/// flags 0x28 hull shape's is [`collision_layers::BUMPER_LAYER`].
pub(crate) fn body_shapes_seen(
    model: &Model<'_>,
    p: &Phy2,
    body: usize,
    wrecked: bool,
) -> (Vec<(Vec<Vec3>, u32)>, bool) {
    let hidden = model
        .states
        .as_ref()
        .map(|s| s.hidden(&model.nodes, wrecked))
        .unwrap_or_default();
    let mine: Vec<usize> = (0..p.shapes.len())
        .filter(|&k| p.body_of(k) == Some(body) && shown(p, k, &hidden))
        .collect();
    let hull = mine.iter().any(|&k| p.shapes[k].is_vehicle_hull());
    let shapes = mine
        .into_iter()
        .filter(|&k| p.shapes[k].is_vehicle_hull() == hull)
        .map(|k| {
            let s = &p.shapes[k];
            let to_model = p
                .shape_node(k)
                .and_then(|n| u16::try_from(n).ok())
                .and_then(|n| model.node_to_model(n))
                .unwrap_or(Mat4::IDENTITY)
                * p.shape_place(k).map_or(Mat4::IDENTITY, place);
            let (v, _) = s.geometry.triangles(s.radius);
            let layer = layer_of(&collision_layers::VEHICLE, s.flags(), s.kind());
            let points: Vec<Vec3> = v
                .iter()
                .map(|&x| to_model.transform_point3(Vec3::from(x)))
                .collect();
            (points, layer)
        })
        .filter(|(v, _)| v.len() >= 4)
        .collect();
    (shapes, hull)
}

/// How a person meets body `body`'s shapes as a boat's
/// ([`crate::vehicle::Walk`]), for the shapes [`body_shapes_seen`] gives,
/// in its order: on a boat's layers ([`collision_layers::BOAT`], 0x82188000)
/// those a person's proxy doesn't meet she goes through, and a mesh she
/// meets as its triangles.
pub(crate) fn boat_walk(model: &Model<'_>, p: &Phy2, body: usize) -> crate::vehicle::Walk {
    let hidden = model
        .states
        .as_ref()
        .map(|s| s.hidden(&model.nodes, false))
        .unwrap_or_default();
    let mine: Vec<usize> = (0..p.shapes.len())
        .filter(|&k| p.body_of(k) == Some(body) && shown(p, k, &hidden))
        .collect();
    let hull = mine.iter().any(|&k| p.shapes[k].is_vehicle_hull());
    let mut walk = crate::vehicle::Walk::default();
    let mut i = 0;
    for k in mine
        .into_iter()
        .filter(|&k| p.shapes[k].is_vehicle_hull() == hull)
    {
        let s = &p.shapes[k];
        let (v, t) = s.geometry.triangles(s.radius);
        // As `body_shapes_seen` drops them.
        if v.len() < 4 {
            continue;
        }
        let meets = collision_layers::meet(
            collision_layers::PERSON_LAYER,
            layer_of(&collision_layers::BOAT, s.flags(), s.kind()),
        );
        let mesh = matches!(s.geometry, m2_assets::physics::Geometry::Mesh { .. });
        if !meets || mesh {
            walk.through.push(i);
        }
        if meets && mesh {
            let to_model = p
                .shape_node(k)
                .and_then(|n| u16::try_from(n).ok())
                .and_then(|n| model.node_to_model(n))
                .unwrap_or(Mat4::IDENTITY)
                * p.shape_place(k).map_or(Mat4::IDENTITY, place);
            let points = v
                .iter()
                .map(|&x| to_model.transform_point3(Vec3::from(x)))
                .collect();
            walk.decks.push((points, t));
        }
        i += 1;
    }
    walk
}

/// `PHY2` shape `k` as a loose piece collides with it, placed by `to`
/// from its body node's space ([`own_shape`]).
fn loose_shape(p: &Phy2, k: usize, to: Mat4) -> Option<(r::Pose, r::SharedShape)> {
    let s = p.shapes.get(k)?;
    let at = to * p.shape_place(k).map_or(Mat4::IDENTITY, place);
    own_shape(&s.geometry, s.radius, at)
}

/// `geometry` as a moving body's shape, placed by `at`: the ball, capsule,
/// box or hull it is, its convex radius included. A body's own shapes are
/// what the 360 builds it of (0x8216A290). A box stands in for a mesh (a
/// moving body needs a closed shape) and for a hull too thin to be one
/// ([`LOOSE_HALF`]).
fn own_shape(
    geometry: &m2_assets::physics::Geometry,
    radius: f32,
    at: Mat4,
) -> Option<(r::Pose, r::SharedShape)> {
    use m2_assets::physics::Geometry;
    let (v, _) = geometry.triangles(radius);
    let (lo, hi) = v.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(lo, hi), &x| (lo.min(Vec3::from(x)), hi.max(Vec3::from(x))),
    );
    if lo.x > hi.x {
        return None;
    }
    let (middle, half) = ((lo + hi) * 0.5, (hi - lo) * 0.5);
    let (scale, rotation, translation) =
        (at * Mat4::from_translation(middle)).to_scale_rotation_translation();
    let half = half * scale.abs();
    if !(half.is_finite() && translation.is_finite() && rotation.is_finite()) {
        return None;
    }
    let placed = |x: Vec3| {
        let x = at.transform_point3(x);
        r::Vector::new(x.x, x.y, x.z)
    };
    let thick = half.min_element() >= LOOSE_HALF;
    let own = match geometry {
        Geometry::Sphere if thick => Some((
            pose(translation, Quat::IDENTITY),
            r::SharedShape::ball(half.max_element()),
        )),
        Geometry::Capsule { a, b } if thick => Some((
            r::Pose::IDENTITY,
            r::SharedShape::capsule(
                placed(Vec3::from(*a)),
                placed(Vec3::from(*b)),
                radius * scale.abs().max_element(),
            ),
        )),
        Geometry::Convex { .. } if thick => {
            let points: Vec<_> = v.iter().map(|&x| placed(Vec3::from(x))).collect();
            r::SharedShape::convex_hull(&points).map(|h| (r::Pose::IDENTITY, h))
        }
        _ => None,
    };
    own.or_else(|| {
        let half = half.max(Vec3::splat(LOOSE_HALF));
        Some((
            pose(translation, rotation.normalize()),
            r::SharedShape::cuboid(half.x, half.y, half.z),
        ))
    })
}

impl CollisionShape {
    /// This shape with `leaves`' mesh as its leaves
    /// ([`CollisionShape::leaves`]).
    pub fn with_leaves(mut self, leaves: &CollisionShape) -> Self {
        self.leaves = Some(leaves.shape.clone());
        self
    }

    /// A box reaching `half` each way from its centre.
    pub fn cuboid(half: Vec3) -> Self {
        let half = half.max(Vec3::splat(0.01));
        Self {
            shape: r::SharedShape::cuboid(half.x, half.y, half.z),
            triangles: 12,
            stand_in: false,
            loose: None,
            whole: None,
            material: None,
            surfaces: Arc::new([]),
            path: PathSolid::All,
            ghost: None,
            off_ragdoll: Arc::new([]),
            entity_box: None,
            source: None,
            leaves: None,
        }
    }

    /// Solid convex pieces, each the hull of its points (as a vehicle's
    /// `PHY2` hull set is); `None` if none has a hull.
    pub fn solids(pieces: &[Vec<Vec3>]) -> Option<Self> {
        let hulls: Vec<_> = (pieces.iter())
            .filter_map(|p| {
                let points: Vec<_> = p.iter().map(|&v| vector(v)).collect();
                r::SharedShape::convex_hull(&points)
            })
            .map(|hull| (r::Pose::IDENTITY, hull))
            .collect();
        if hulls.is_empty() {
            return None;
        }
        let triangles = (hulls.iter())
            .filter_map(|(_, h)| h.as_convex_polyhedron())
            .map(|h| h.to_trimesh().1.len())
            .sum();
        Some(Self {
            shape: r::SharedShape::compound(hulls),
            triangles,
            ..Self::cuboid(Vec3::ONE)
        })
    }

    /// A triangle mesh; `None` if it has no valid triangle.
    pub fn mesh(vertices: &[Vec3], triangles: &[[u32; 3]]) -> Option<Self> {
        Self::mesh_of(vertices, triangles, &[])
    }

    /// A triangle mesh whose triangles are made of `surfaces`, one per
    /// triangle (surface 0 past its end); `None` if it has no valid
    /// triangle.
    pub fn mesh_of(vertices: &[Vec3], triangles: &[[u32; 3]], surfaces: &[u32]) -> Option<Self> {
        let n = vertices.len() as u32;
        let mut runs: Vec<(u32, u32)> = Vec::new();
        let mut kept: Vec<[u32; 3]> = Vec::with_capacity(triangles.len());
        for (k, t) in triangles.iter().enumerate() {
            if !(t.iter().all(|&i| i < n) && t[0] != t[1] && t[1] != t[2] && t[0] != t[2]) {
                continue;
            }
            let s = surfaces.get(k).copied().unwrap_or(0);
            if runs.last().is_none_or(|r| r.1 != s) {
                runs.push((kept.len() as u32, s));
            }
            kept.push(*t);
        }
        if kept.is_empty() || vertices.iter().any(|v| !v.is_finite()) {
            return None;
        }
        if runs.iter().all(|r| r.1 == 0) {
            runs.clear();
        }
        let count = kept.len();
        // Without the edge fix, what slides over a flat face meets the seam
        // between its triangles as a wall: a car at 32 m/s up the PMC's
        // bridge lost half its speed in a step and flipped on the ramp's
        // diagonal (playtest 2026-12-17). Both sides stay solid, as they
        // were.
        let shape = r::SharedShape::trimesh_with_flags(
            vertices.iter().map(|&v| vector(v)).collect(),
            kept,
            r::TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED,
        )
        .ok()?;
        Some(Self {
            shape,
            triangles: count,
            stand_in: false,
            loose: None,
            whole: None,
            material: None,
            surfaces: runs.into(),
            path: PathSolid::All,
            ghost: None,
            off_ragdoll: Arc::new([]),
            entity_box: None,
            source: None,
            leaves: None,
        })
    }

    /// What triangle `face` is made of (a surface name hash; 0 for none
    /// known). Faces past the triangle count wrap round.
    pub fn surface_of(&self, face: u32) -> u32 {
        let face = face % (self.triangles.max(1) as u32);
        let k = self.surfaces.partition_point(|r| r.0 <= face);
        k.checked_sub(1).map_or(0, |k| self.surfaces[k].1)
    }

    /// The height of the highest of its surfaces at or under `(x, from, z)`
    /// (its own space), if any is: a load bed's floor under a crate.
    pub fn floor_under(&self, x: f32, from: f32, z: f32) -> Option<f32> {
        let ray = r::Ray::new(vector(Vec3::new(x, from, z)), vector(-Vec3::Y));
        let toi = self.shape.cast_local_ray(&ray, 100.0, true)?;
        Some(from - toi)
    }

    /// Whether the segment from `from` along `d` (its whole length, its
    /// own space) meets the shape.
    pub fn segment_meets(&self, from: Vec3, d: Vec3) -> bool {
        let ray = r::Ray::new(vector(from), vector(d));
        self.shape.intersects_local_ray(&ray, 1.0)
    }

    /// The bytes of its shapes and source not met before, for the memory
    /// log ([`crate::memory`]).
    pub fn memory(&self, seen: &mut Seen) -> u64 {
        let path = |p: &PathSolid, seen: &mut Seen| match p {
            PathSolid::Part(s) => seen.shape(s),
            PathSolid::All | PathSolid::Nothing => 0,
        };
        let mut bytes = seen.shape(&self.shape) + path(&self.path, seen);
        if let Some(g) = &self.ghost {
            bytes += seen.shape(&g.shape) + path(&g.path, seen);
        }
        bytes += self.leaves.as_ref().map_or(0, |s| seen.shape(s));
        for l in self.loose.iter().chain(&self.whole) {
            bytes += l.memory(seen);
        }
        if let Some(s) = self.source.as_ref().filter(|s| seen.first(s)) {
            bytes += s.bytes() as u64;
        }
        bytes
    }

    /// The box the shape fills, in its own space.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let b = self.shape.compute_local_aabb();
        (vec3(b.mins), vec3(b.maxs))
    }

    /// This model's collision as a body of `preset` takes it: its standing
    /// shapes split again by that preset's layers (what vehicles meet,
    /// what a path search meets; [`split_shapes`]), all else as it is.
    /// `None` when it is the same: the building preset (which
    /// [`for_model`](Self::for_model) splits by), or no `PHY2` shapes.
    pub fn as_preset(&self, preset: Preset) -> Option<Self> {
        let src = self
            .source
            .as_ref()
            .filter(|_| preset != Preset::Building)?;
        let split = split_shapes(&src.runs, &src.triangles, preset);
        let surface = self.surfaces.first().map_or(0, |r| r.1);
        let surfaces = vec![surface; split.solid.len()];
        let mut shape = Self::mesh_of(&src.vertices, &split.solid, &surfaces)?;
        shape.off_ragdoll = kept_runs(&src.vertices, &split.solid, &split.off_ragdoll);
        if split.path_part {
            shape.path = PathSolid::of(&src.vertices, &split.path);
        }
        if let Some(g) = Self::mesh(&src.vertices, &split.ghost) {
            shape.ghost = Some(Ghost {
                shape: g.shape,
                path: if split.ghost_part {
                    PathSolid::of(&src.vertices, &split.ghost_path)
                } else {
                    PathSolid::All
                },
            });
        }
        Some(Self {
            stand_in: self.stand_in,
            loose: self.loose.clone(),
            whole: self.whole.clone(),
            material: self.material,
            entity_box: self.entity_box,
            source: self.source.clone(),
            leaves: self.leaves.clone().filter(|_| preset != Preset::LooseProp),
            ..shape
        })
    }

    /// A model's collision in model space: its `PHY2` shapes if `phy2` is
    /// given and parses, else its rigid visible geometry at `lod` (a stand
    /// in).
    pub fn for_model(model: &Model<'_>, phy2: Option<&[u8]>, lod: u32) -> Option<Self> {
        Self::for_model_part(model, phy2, lod, None, None, false)
    }

    /// [`for_model`](Self::for_model) with its nodes where `nodes` (model
    /// space, one a node) puts them, not at rest: a gate's shapes with
    /// its leaves swung open ([`crate::gate::Gate::nodes`]), as the 360's
    /// leaves are bodies of their own on their hinges.
    pub fn for_model_posed(
        model: &Model<'_>,
        phy2: Option<&[u8]>,
        lod: u32,
        nodes: &[Mat4],
    ) -> Option<Self> {
        Self::for_model_part(model, phy2, lod, None, Some(nodes), false)
    }

    /// What still stands in the way once `model` is wrecked: its `PHY2`
    /// shapes on the parts its wreck shows (a blown-up villa front's floor
    /// and steps). `None` for a model with no wreck to show, or whose
    /// wreck shows no such shape.
    ///
    /// From the 360 code: an object whose state changes has its physics
    /// rebuilt for the parts it shows now (0x82182CE8 -> 0x82152780 ->
    /// 0x821831B0). Those on a body with mass are left out: the 360's
    /// would move, and the port throws its own pieces ([`Breakup`]).
    pub fn for_wreck(model: &Model<'_>, phy2: Option<&[u8]>) -> Option<Self> {
        let states = model.states.as_ref()?;
        if states.hidden(&model.nodes, true) == states.hidden(&model.nodes, false) {
            return None;
        }
        Self::for_model_part(model, phy2, 0, None, None, true)
    }

    /// The `PHY2` shapes [`for_model`](Self::for_model) stands in the
    /// way, one by one: each one's own node and its body's, and its
    /// vertices (model space) and triangles. None for a model without `PHY2` shapes.
    pub fn shape_meshes(model: &Model<'_>, phy2: Option<&[u8]>) -> Vec<ShapeMesh> {
        let Some(p) = phy2.and_then(|d| Phy2::parse(d).ok()) else {
            return Vec::new();
        };
        let hidden = model
            .states
            .as_ref()
            .map(|s| s.hidden(&model.nodes, false))
            .unwrap_or_default();
        let mut out = Vec::new();
        for (k, s) in p.shapes.iter().enumerate() {
            if !standing(&p, k, &hidden) {
                continue;
            }
            let Some([Ok(own), Ok(body)]) = p.shape_nodes(k).map(|n| n.map(u16::try_from)) else {
                continue;
            };
            let to_model = model.node_to_model(body).unwrap_or(Mat4::IDENTITY)
                * p.shape_place(k).map_or(Mat4::IDENTITY, place);
            let (v, t) = s.geometry.triangles(s.radius);
            out.push((
                [own, body],
                v.iter()
                    .map(|&x| to_model.transform_point3(Vec3::from(x)))
                    .collect(),
                t,
                in_ais_way(s),
            ));
        }
        out
    }

    /// One sub-object of a merged batch (a `TINY` model), by the index its
    /// vertices carry in their position's `w`: its visible geometry at
    /// `lod`, in model space.
    pub fn for_sub_object(model: &Model<'_>, index: u32, lod: u32) -> Option<Self> {
        Self::for_model_part(model, None, lod, Some(index), None, false)
    }

    fn for_model_part(
        model: &Model<'_>,
        phy2: Option<&[u8]>,
        lod: u32,
        sub_object: Option<u32>,
        posed: Option<&[Mat4]>,
        wrecked: bool,
    ) -> Option<Self> {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut surfaces = Vec::new();
        // The triangles of its shapes a path search meets, and whether
        // some are left out.
        let mut path_triangles = Vec::new();
        let mut path_part = false;
        // Those of its shapes no vehicle meets ([`Ghost`]), and of them
        // those a path search meets.
        let mut ghost_triangles = Vec::new();
        let mut ghost_path = Vec::new();
        let mut ghost_part = false;
        let mut off_ragdoll: Vec<(u32, u32)> = Vec::new();
        let mut entity_box: Option<(Vec3, Vec3)> = None;
        // Each standing shape's flags, kind and triangles, kept for the
        // other presets ([CollisionShape::as_preset]).
        let mut runs: Vec<ShapeRun> = Vec::new();
        let mut shape_triangles: Vec<[u32; 3]> = Vec::new();
        // Its leaves' triangles ([`CollisionShape::leaves`]).
        let mut leaf_triangles: Vec<[u32; 3]> = Vec::new();
        let mut loose = None;
        let mut material = None;
        // Shapes of its own, whether or not any stands in the way: no
        // stand-in then.
        let mut shaped = false;
        if let Some(p) = phy2.and_then(|d| Phy2::parse(d).ok()) {
            if sub_object.is_none() {
                loose = Loose::of(model, &p).map(Arc::new);
            }
            if let Some(b) = p.bodies.iter().find(|b| !b.is_fixed()).or(p.bodies.first()) {
                material = Some(BodyMaterial::of(b));
            }
            shaped = !p.shapes.is_empty();
            let hidden = model
                .states
                .as_ref()
                .map(|s| s.hidden(&model.nodes, wrecked))
                .unwrap_or_default();
            for (k, s) in p.shapes.iter().enumerate() {
                let shown = p.parts.get(s.part).is_some_and(|q| {
                    !hidden.get(q.node as usize).copied().unwrap_or(false)
                        && !(wrecked
                            && p.body_of(k)
                                .and_then(|b| p.bodies.get(b))
                                .is_some_and(|b| !b.is_fixed()))
                });
                if !shown {
                    continue;
                }
                // A shape sits at its part's place in its body node's
                // space.
                let node = p
                    .shape_node(k)
                    .and_then(|n| u16::try_from(n).ok())
                    .and_then(|n| match posed {
                        Some(nodes) => nodes.get(usize::from(n)).copied(),
                        None => model.node_to_model(n),
                    })
                    .unwrap_or(Mat4::IDENTITY);
                let to_model = node * p.shape_place(k).map_or(Mat4::IDENTITY, place);
                let (v, t) = s.geometry.triangles(s.radius);
                for &x in &v {
                    let x = to_model.transform_point3(Vec3::from(x));
                    let (lo, hi) = entity_box.get_or_insert((x, x));
                    *lo = lo.min(x);
                    *hi = hi.max(x);
                }
                if !standing(&p, k, &hidden) {
                    // Shown but not standing: leaves ([`CollisionShape::leaves`]).
                    if s.is_foliage() {
                        let first = vertices.len() as u32;
                        vertices
                            .extend(v.iter().map(|&x| to_model.transform_point3(Vec3::from(x))));
                        leaf_triangles.extend(t.iter().map(|t| t.map(|i| first + i)));
                    }
                    continue;
                }
                let first = vertices.len() as u32;
                vertices.extend(v.iter().map(|&x| to_model.transform_point3(Vec3::from(x))));
                let from = shape_triangles.len() as u32;
                shape_triangles.extend(t.iter().map(|t| t.map(|i| first + i)));
                runs.push(ShapeRun {
                    flags: s.flags(),
                    kind: s.kind(),
                    triangles: from..shape_triangles.len() as u32,
                });
            }
            let split = split_shapes(&runs, &shape_triangles, Preset::Building);
            triangles = split.solid;
            path_triangles = split.path;
            path_part = split.path_part;
            ghost_triangles = split.ghost;
            ghost_path = split.ghost_path;
            ghost_part = split.ghost_part;
            off_ragdoll = split.off_ragdoll;
        }
        let stand_in = !wrecked && !shaped && triangles.is_empty();
        if stand_in {
            let lod = (lod..model.info.lod_count.max(lod + 1))
                .find(|&l| model.has_lod(l))
                .unwrap_or(lod);
            // Only what stands drawn and solid: not the wrecked parts an
            // intact model hides, nor its leaves, light glows or unseen
            // surfaces.
            let hidden = model
                .states
                .as_ref()
                .map(|s| s.hidden(&model.nodes, false))
                .unwrap_or_default();
            let solid = |material: u32| {
                model
                    .materials
                    .get(material as usize)
                    .is_none_or(|m| m.flags & NOT_SOLID == 0)
            };
            for (segment, geometry) in model.lod(lod) {
                if geometry.kind == GeometryKind::Skin
                    || hidden
                        .get(usize::from(segment.node))
                        .copied()
                        .unwrap_or(false)
                {
                    continue;
                }
                let local = model.node_to_model(segment.node).unwrap_or(Mat4::IDENTITY);
                for group in &geometry.groups {
                    let Some(pos) = group
                        .decl
                        .find(DeclUsage::Position, 0)
                        .and_then(|e| group.vertices.read(e))
                    else {
                        continue;
                    };
                    let first = vertices.len() as u32;
                    vertices.extend(
                        pos.iter()
                            .map(|p| local.transform_point3(Vec3::new(p[0], p[1], p[2]))),
                    );
                    // A batch sub-object is the triangles whose vertices
                    // carry its index.
                    let mine = |i: u16| {
                        sub_object.is_none_or(|index| {
                            pos.get(usize::from(i))
                                .is_some_and(|p| (p[3] - index as f32).abs() < 0.5)
                        })
                    };
                    for range in group.material_ranges.iter().filter(|r| solid(r.material)) {
                        let surface = model
                            .materials
                            .get(range.material as usize)
                            .map_or(0, |m| m.surface);
                        let before = triangles.len();
                        triangles.extend(
                            group
                                .triangles(range)
                                .into_iter()
                                .filter(|t| t.iter().all(|&i| mine(i)))
                                .map(|t| t.map(|i| first + u32::from(i))),
                        );
                        surfaces.resize(surfaces.len() + triangles.len() - before, surface);
                    }
                }
            }
        } else {
            // Its shapes say nothing of what they are made of: they take
            // the surface most of its solid drawn area has (inferred).
            surfaces = vec![drawn_surface(model, lod); triangles.len()];
        }
        let mut shape = Self::mesh_of(&vertices, &triangles, &surfaces)?;
        shape.off_ragdoll = kept_runs(&vertices, &triangles, &off_ragdoll);
        if path_part {
            shape.path = PathSolid::of(&vertices, &path_triangles);
        }
        shape.entity_box = entity_box.filter(|(lo, hi)| lo.is_finite() && hi.is_finite());
        if let Some(g) = Self::mesh(&vertices, &ghost_triangles) {
            shape.ghost = Some(Ghost {
                shape: g.shape,
                path: if ghost_part {
                    PathSolid::of(&vertices, &ghost_path)
                } else {
                    PathSolid::All
                },
            });
        }
        shape.leaves = Self::mesh(&vertices, &leaf_triangles).map(|m| m.shape);
        if !runs.is_empty() {
            shape.source = Some(Arc::new(ShapeSource {
                vertices,
                triangles: shape_triangles,
                runs,
            }));
        }
        let whole = match (&loose, sub_object) {
            (None, None) => Loose::whole(model, shape.bounds()).map(Arc::new),
            _ => None,
        };
        Some(Self {
            stand_in,
            loose,
            whole,
            material,
            ..shape
        })
    }
}

/// The surface ([`m2_assets::model::Material::surface`]) of most of a
/// model's solid drawn area at `lod` (or its next level drawn); 0 for a
/// model drawing nothing solid.
pub fn drawn_surface(model: &Model<'_>, lod: u32) -> u32 {
    let lod = (lod..model.info.lod_count.max(lod + 1))
        .find(|&l| model.has_lod(l))
        .unwrap_or(lod);
    let mut area: Vec<(u32, f32)> = Vec::new();
    for (_, geometry) in model.lod(lod) {
        for group in &geometry.groups {
            let Some(pos) = group
                .decl
                .find(DeclUsage::Position, 0)
                .and_then(|e| group.vertices.read(e))
            else {
                continue;
            };
            let at = |i: u16| {
                pos.get(usize::from(i))
                    .map_or(Vec3::ZERO, |p| Vec3::new(p[0], p[1], p[2]))
            };
            for range in &group.material_ranges {
                let Some(m) = model.materials.get(range.material as usize) else {
                    continue;
                };
                if m.flags & NOT_SOLID != 0 {
                    continue;
                }
                let a: f32 = group
                    .triangles(range)
                    .into_iter()
                    .map(|[a, b, c]| (at(b) - at(a)).cross(at(c) - at(a)).length() * 0.5)
                    .sum();
                match area.iter_mut().find(|e| e.0 == m.surface) {
                    Some(e) => e.1 += a,
                    None => area.push((m.surface, a)),
                }
            }
        }
    }
    area.into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |e| e.0)
}

/// Material flags of surfaces nothing stands on or bumps into: additive
/// glows (lights, trails), tree leaves (swaying in the wind), and surfaces
/// never drawn (as the renderer reads them; not confirmed in the game).
const NOT_SOLID: u16 = 0x0002 | 0x0400 | 0x0800;

/// A `PHY2` part's place (position, rotation x y z w) as a matrix; a
/// rotation that isn't one counts as none.
fn place((position, rotation): ([f32; 3], [f32; 4])) -> Mat4 {
    let q = Quat::from_array(rotation);
    let q = if q.is_finite() && q.length() > 0.5 {
        q.normalize()
    } else {
        Quat::IDENTITY
    };
    Mat4::from_rotation_translation(q, Vec3::from(position))
}

/// What a static collider belongs to, so it can be removed with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StaticKey {
    /// A terrain cell, by asset hash.
    Cell(u32),
    /// A placed object, by index in the world index.
    Object(usize),
    /// A building of a placed batch: the object's index, then the
    /// building's in the batch.
    Member(usize, usize),
    /// A model a state layer places while it is in, by entity.
    Entity(u32),
}

/// A tracked vehicle's road wheels: how far each may rise above where its
/// model has it, metres. Invented (the 360 code drives tanks with their
/// own `_TankPhysics`, not traced yet; a wheeled vehicle's springs are its
/// template's [`Springs`]). Its spring is this much longer than that plus
/// what the vehicle's weight squeezes it ([`preloads`]), so standing it
/// sits as its model has it and its drawn wheels follow their springs
/// ([`Physics::vehicle_wheel_lift`]).
const SUSPENSION: f32 = 0.3;
/// How far each wheel's spring is squeezed by the vehicle's weight
/// standing on level ground, metres, in spec order: the front (steering)
/// and back axles carry it as its centre of mass (at `mass_z`, model
/// space) lies between them, each axle's wheels alike, and a spring of
/// strength `k` (per kilogram, as its template's) squeezed `c` pushes
/// `k c` per kilogram. Both axles carry half each when they are not apart
/// (a single axle, or every wheel steering).
fn preloads(spec: &VehicleSpec, strength: impl Fn(bool) -> f32, mass_z: f32) -> Vec<f32> {
    let axle = |front: bool| {
        let z: Vec<f32> = spec
            .ground_wheels()
            .iter()
            .filter(|w| w.steers == front)
            .map(|w| w.centre.z)
            .collect();
        (z.len(), z.iter().sum::<f32>() / z.len().max(1) as f32)
    };
    let ((nf, zf), (nr, zr)) = (axle(true), axle(false));
    let front_share = if nf == 0 {
        0.0
    } else if nr == 0 {
        1.0
    } else if zf - zr > 0.1 {
        ((mass_z - zr) / (zf - zr)).clamp(0.1, 0.9)
    } else {
        0.5
    };
    spec.ground_wheels()
        .iter()
        .map(|w| {
            let (share, n) = if w.steers {
                (front_share, nf)
            } else {
                (1.0 - front_share, nr)
            };
            let k = strength(w.steers).max(1.0);
            (WORLD_GRAVITY * share / (n.max(1) as f32 * k)).min(1.0)
        })
        .collect()
}

/// The parts of a car's `_CarPhysicsV2` record that the 360's
/// `CarSim_ApplyHandling` (0x8219BCA8) puts on it: its top speeds, its
/// steering and its tyres, then (its tail call, 0x821A0390, on the car's
/// drive at +0x94) its engine and gearbox. The rest of the record stays as
/// it was.
#[derive(Clone, Copy, Debug, PartialEq)]
struct CarHandling {
    top: f32,
    reverse_top: f32,
    handling: Option<crate::tuning::Handling>,
    tyres: Option<Tyres>,
    engine: Option<EngineTuning>,
}

/// What an AI-driven car drives on: its own record copied
/// (`CarPhysRecord_Copy` 0x8218A880) with these fields set by
/// `CarPhysRecord_SetAiDefaults` (0x82188B08). From the 360 code; the
/// values are the program's constants:
///
/// - `MaxSpeed` 200 km/h and `ReverseMaxSpeed` 50 km/h;
/// - `SteerSpeed` 1, `SteeringInertia` -1, `HighSpeedSteerLoss` 0,
///   `SteerMaxAngle` 1;
/// - both axles' `Brake` 5, `EmergencyBrake` 1, `WheelFrictionFwd` 0.05
///   and `WheelFrictionSide` 2, and `HiSpeedGrip` 1.5.
///
/// and, for the engine 0x821A0390 sets up from the copy: `EngineTorque`
/// 300, `GearRatioPrimary` 5, `GearRatioReverse` 1, `GearRatio1`..`5`
/// 2, 1.4, 1, 0.6, 0.4, `GearMinRPM` 1,000, `GearOptRPM` 5,000,
/// `GearMaxRPM` 8,000, `GearUpshiftRPM` 7,000, `GearDownshiftRPM` 3,000,
/// `GearSlipRPM` 2,000, both `TorqueFactor`s 1 and `ClutchDelayTime` 0.5.
///
/// The copy's other fields that those two read keep the car's own values
/// (the wheels' radii and `RearToFrontTorqueDistrib`, so its drive shares
/// come out as before). Mass, suspension and the visual steer angle are
/// replaced in the copy too, but nothing on this path reads them.
///
/// Each wheel's grip cap (+0x104, the largest of its four coefficients
/// times its `Rev180FrictionMulti` and `HiSpeedGrip`, each at least 1) is
/// set again too. It has no counterpart here: the wheel step (0x8219FB08)
/// keeps its coefficients over the cap and multiplies them back by it, so
/// the cap cancels out of the coefficients the port works out directly
/// ([`Tyres`]).
const AI_TOP: f32 = 200.0 / 3.6;
const AI_REVERSE_TOP: f32 = 50.0 / 3.6;

impl CarHandling {
    /// The AI copy of `self` ([`AI_TOP`]).
    fn ai(self) -> CarHandling {
        let handling = self.handling.unwrap_or(crate::tuning::Handling::DEFAULT);
        let tyres = self.tyres.unwrap_or(Tyres::DEFAULT);
        CarHandling {
            top: AI_TOP,
            reverse_top: AI_REVERSE_TOP,
            handling: Some(crate::tuning::Handling {
                steer_speed: 1.0,
                inertia: -1.0,
                high_speed_loss: 0.0,
                steer_lock: 1.0,
                ..handling
            }),
            tyres: Some(Tyres {
                brake: (5.0, 5.0),
                emergency: (1.0, 1.0),
                rolling: (0.05, 0.05),
                side: (2.0, 2.0),
                high_speed_grip: 1.5,
                ..tyres
            }),
            engine: self.engine.map(|e| EngineTuning {
                torque: 300.0,
                rpm: (1000.0, 5000.0, 8000.0),
                upshift: 7000.0,
                downshift: 3000.0,
                clutch_delay: 0.5,
                primary: 5.0,
                gears: [2.0, 1.4, 1.0, 0.6, 0.4],
                reverse: 1.0,
                torque_at: (1.0, 1.0),
                reverse_speed: AI_REVERSE_TOP,
                slip: 2000.0,
                ..e
            }),
        }
    }
}

/// Who has a car's wheel, for [`Physics::set_driver`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    Player,
    Ai,
}

/// How a vehicle's hull slides on what it meets when driven: whether it
/// is a car or motorbike (the game's `_CarPhysicsV2`, whose friction
/// [`car_hull_friction`] sets each step), and its friction to start.
///
/// From the 360 code: a car's step (0x8219ECA4) sets it each step; a
/// boat's sim (0x82198FF8) sets its template's `HullFriction` once
/// ([`BoatTuning::hull_friction`]); a tank's and a helicopter's keep
/// their `PHY2` body's, which is 0.3 on every record (from samples,
/// [`BodyMaterial::COMMON`]).
fn hull_feel(spec: &VehicleSpec) -> (bool, f32) {
    let tank = spec.tracked && spec.tuning.tank.is_some();
    if spec.is_boat() {
        (false, spec.tuning.boat.unwrap_or(BOAT).hull_friction)
    } else if tank || spec.is_helicopter() {
        (false, BodyMaterial::COMMON.friction)
    } else {
        (true, car_hull_friction(1.0))
    }
}

/// A car's or motorbike's hull friction while its up axis points
/// (the 360's bike runs the car's step, 0x8219EE74, on its own shapes)
/// up_y up: none upright, [`CAR_TIPPED_FRICTION`] once on its side or
/// roof (its up axis level or below). From the 360 code (0x8219ECA4: the
/// chassis matrix's up y over 0 gives 0, else 0.3, set when it differs).
fn car_hull_friction(up_y: f32) -> f32 {
    if up_y > 0.0 { 0.0 } else { CAR_TIPPED_FRICTION }
}

/// See [`car_hull_friction`] (its constant 0x820BAF0C).
const CAR_TIPPED_FRICTION: f32 = 0.3;

/// A tracked vehicle's road wheels' springs and dampers (squeezed,
/// stretched), per kilogram. Invented.
const SPRING: f32 = 40.0;
const DAMPING: (f32, f32) = (2.0, 3.0);
/// A tank's braking with the throttle against the motion, its handbrake
/// (on the wheels that don't steer), rolling with no throttle, and
/// holding still, m/s² (as if all wheels braked so). Invented: a wheeled
/// vehicle's tyres slow it as its template's [`Tyres`] say.
const SERVICE_BRAKE: f32 = 8.0;
/// The tyres' friction coefficient, for a vehicle whose template gives
/// no `FrontWheelFrictionSide` and `RearWheelFrictionSide`. Invented.
const GRIP: f32 = 2.0;
const HANDBRAKE: f32 = 9.0;
const ROLLING: f32 = 0.6;
const HOLD: f32 = 3.0;
/// Left to itself, a tank rolling faster than this (m/s) slows at
/// [`HOLD`], then holds with every wheel as hard as the handbrake.
const PARKED_FAST: f32 = 3.0;

/// The ragdoll's joint motor (from the 360 code: the human ragdoll's
/// builder 0x8218F980 makes one Havok position motor, 0x8262D0D8, that
/// every joint shares, 0x826876C0): `tau` 0.8 (0x820B8034), damping 1.0
/// (0x820BAEE8), proportional recovery velocity 1.0 rad/s per radian
/// (0x820BAEE8), constant recovery velocity 0.5 rad/s (0x820D9EDC). Its
/// force while on is [`crate::ragdoll_launch::motor_force`] (0x821914A0).
const RAGDOLL_MOTOR_TAU: f32 = 0.8;
const RAGDOLL_MOTOR_DAMPING: f32 = 1.0;
const RAGDOLL_MOTOR_PROPORTIONAL: f32 = 1.0;
const RAGDOLL_MOTOR_CONSTANT: f32 = 0.5;

/// The speed, rad/s, a joint `angle` radians off its rest is driven back
/// at over a step of `dt` (inferred from the Havok position motor's
/// fields: recovering at the proportional rate times the angle plus the
/// constant rate, never more than `tau` of the angle in the step).
fn recovery_speed(angle: f32, dt: f32) -> f32 {
    let off = angle.abs();
    if off < 1e-5 {
        return 0.0;
    }
    let speed = (RAGDOLL_MOTOR_PROPORTIONAL * off + RAGDOLL_MOTOR_CONSTANT)
        .min(RAGDOLL_MOTOR_TAU * off / dt.max(1e-4));
    -angle.signum() * speed
}
/// What the human ragdoll's bodies are given once built (from the 360
/// code: the ragdoll builder 0x8218F980, on the first ragdoll it makes,
/// whose bodies every later one is cloned from; the global it tests,
/// 0x831334EC, is that cached ragdoll, cleared only when the shared
/// physics is released, 0x82190400). For each body it overrides what the
/// body builder (0x8216A290) set, an angular damping of at least 0.8 and
/// limits of 132 m/s and 3 pi rad/s: linear damping 0.3 (0x820BAF0C)
/// into the body's +0x184 and angular damping 0.4 (0x820C7734) into
/// +0x188, where the rigid-body constructor (0x8262A168) puts the
/// builder's two dampings, and a speed limit of 50 m/s (0x820B7FB8) and
/// a spin limit of 4 rad/s (0x820B7B6C) into the motion's +0xBC and
/// +0xBD, where the constructor puts the builder's 132 m/s and 3 pi.
const RAGDOLL_LINEAR_DAMPING: f32 = 0.3;
const RAGDOLL_ANGULAR_DAMPING: f32 = 0.4;
const RAGDOLL_MAX_SPEED: f32 = 50.0;
const RAGDOLL_MAX_SPIN: f32 = 4.0;
/// How far down a wreck's wheels' rims reach (of the radius from the
/// centre), for the box hull of one whose model gives no wrecked chassis
/// body ([`Physics::wreck_vehicle`]): invented.
const WRECK_RIM: f32 = 0.7;
/// How fast tracks turn a hull standing still, radians per second.
const TRACK_TURN: f32 = 0.9;
/// Top speeds, m/s, forwards (for a vehicle whose template gives none)
/// and backwards.
const TOP_SPEED: f32 = 30.0;
const REVERSE_SPEED: f32 = 8.0;
/// A tracked vehicle's pull, m/s², falling to nothing at its top speed,
/// when its template gives no `_TankPhysics` ([`drive_tracks`] drives one
/// that does). Invented.
const TRACK_PULL: f32 = 4.0;
/// The wheel Rapier casts each of a 360-driven tank's track points with,
/// metres: the 360 code casts a bare ray (0x821A5898).
const TRACK_RAY_RADIUS: f32 = 0.02;
/// Boats ([`Physics::set_water`]): how deep a wreck's origin floats,
/// metres (the layers put the start's boat 0.35 m under the -36 m sea,
/// patrol boats at it; an intact boat floats as deep as its springs hold
/// it, [`float_depth`]); how a wreck's rocking dies down, per second (an
/// intact boat turns by its helm, [`BoatFloat`]); its top
/// speed when its template gives none, m/s; and the most of its weight a
/// wreck's buoyancy holds up (it sinks). All invented.
pub const FLOAT_DEPTH: f32 = 0.35;

/// How deep a boat's origin rests under still water, level and stopped,
/// metres: where its float springs hold it ([`BoatFloat::rest_depth`];
/// its template's, else the 360 record's defaults).
pub fn float_depth(spec: &VehicleSpec) -> f32 {
    spec.tuning
        .boat
        .unwrap_or(BOAT)
        .float
        .rest_depth(WORLD_GRAVITY)
}
const BOAT_TOP: f32 = 18.0;
/// A boat's engine and drag when its template gives none (its own
/// `_BoatPhysics` otherwise): the 360 record's defaults (0x823EA868).
const BOAT: BoatTuning = BoatTuning {
    reverse_speed: 10.0 / 3.6,
    torque: (100.0, 10.0),
    drag: [0.5, 2.0, 1.0],
    brake: 0.0,
    curve: [0.4, 1.0, 0.9, 0.15],
    hull_friction: 0.3,
    float: BoatFloat::DEFAULT,
};
/// The speed a boat is taken to plane from, m/s, for its spray and sound
/// (its float lifts its bow as its springs do, [`BoatFloat`]). Invented,
/// from the videos.
pub const PLANE_SPEED: f32 = 12.0;
/// Tracks grip: on the ground, a tracked vehicle's weight doesn't pull it
/// down hills up to this steep, radians, so it climbs, turns and stands on
/// them as on the flat (a play-tester: the game's tank "should be able to climb
/// almost any hill"; the steepness is invented).
const CLIMB_TRACKED: f32 = 0.87;

/// What a pilot's sweep ([`Physics::cast_box_pilot`]) found: how far it
/// went before it met something and what.
struct PilotSweep {
    hit: Option<(f32, r::ColliderHandle)>,
}

/// How much higher, at most, a pilot's sweep box is lifted to clear the
/// ground it starts in (invented: past it, its sweep is left as it is).
const PILOT_SWEEP_RISE: f32 = 40.0;

/// How quickly a helicopter's rotor spins up with the climb held, of its
/// full speed a second (from the 360 code, 0x821A2150).
const ROTOR_SPIN_UP: f32 = 0.25;
/// What a helicopter's rotor keeps of its speed each 1/60 s as it winds
/// down on the ground with no climb asked (0.99, from 0.1 of full speed
/// 0.95), with the descent held (0.975), and wrecked (0.925); from the
/// 360 code (0x821A2150).
const ROTOR_IDLE: (f32, f32) = (0.99, 0.95);
const ROTOR_DOWN: f32 = 0.975;
const ROTOR_WRECKED: f32 = 0.925;
/// The lift input that holds a helicopter's rotor at [`ROTOR_HOLD`] of
/// full speed at once, turning without climbing (from the 360 code,
/// 0x821A2150: a lift of exactly 5.0, 0x820BAF84). Only the AI's idle
/// helicopter sends it (0x822AF0E0, its goal's `MaintainRotorSpeed`).
pub const KEEP_ROTOR_LIFT: f32 = 5.0;
const ROTOR_HOLD: f32 = 0.95;
/// A helicopter more than this share in the water is in the 360's
/// state 3 (0x821A2010: its body's water value, property 0x2001's +0x50,
/// over 0.25, 0x820DABDC): its rotor winds down as a wreck's and it
/// neither lifts, pulls nor turns (0x821A25E0).
pub const ROTOR_DUNK: f32 = 0.25;
/// From this height up a helicopter's lift fades out over
/// [`CEILING_FADE`] metres (from the 360 code, 0x821A25E0: 500 m and 0.01
/// a metre).
const CEILING: f32 = 500.0;
const CEILING_FADE: f32 = 100.0;
/// A helicopter asked to turn slower than this, radians a second, stops
/// turning with its template's `YawDamp` instead of `YawAcc` (from the
/// 360 code, 0x821A25E0).
const YAW_STILL: f32 = 0.2;
/// A motorbike's balance when its template gives none (invented: the
/// Scooter's record, one of the island's commonest bikes).
const BIKE: BikeTuning = BikeTuning {
    roll_rate: 1.5,
    roll_angle: (1.0, 0.3),
    roll_input: 0.0,
    roll: 20.0,
    wheelie: 0.65,
    pitch_strength: (30.0, 30.0),
    pitch_high_speed: 1.0,
    wheelie_steer: 1.0,
    side_damp: 10.0,
    damp: [11.0, 10.0, 1.0],
    air: (5.0, 1.5),
    low_speed: 70.0 / 3.6,
    inertia: [1.5, 0.3, 1.5],
    centre_of_mass: [0.0; 3],
};

/// A helicopter's body is at most this wide, metres either side: its hull
/// box leaves the rotor disc out.
const FUSELAGE_HALF: f32 = 1.6;

/// A vehicle in the physics world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VehicleId(usize);

/// What the driver does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleControls {
    pub throttle: f32,
    pub steer: f32,
    /// The handbrake.
    pub brake: bool,
    /// How hard its brake is held, 0 to 1, where its driver sends that
    /// beside the throttle (the 360's message 0x55B8E0A1); a driver who
    /// brakes with the throttle back leaves it 0. Only the push of a car no
    /// player is aboard goes by it ([`UNRIDDEN_BRAKE`]).
    pub foot_brake: f32,
    /// Nobody at the wheel: it brakes to a stop (gently while it still
    /// rolls fast) and then holds, even on a hill. A tank instead rolls on
    /// its tracks' grip with no throttle until its body sleeps ([`Rest`]).
    pub parked: bool,
}

struct VehicleBody {
    controller: DynamicRayCastVehicleController,
    /// The body its wreck collides with ([`VehicleSpec::wreck`]).
    wreck: Option<crate::vehicle::WreckBody>,
    /// Its own collision is on it for what rides it ([`Physics::add_bed`]).
    bed: bool,
    mass: f32,
    /// Which wheels steer (the front axle), in wheel order.
    steers: Vec<bool>,
    /// How far each wheel's spring's top sits above where the model has
    /// the wheel's centre, metres, in wheel order.
    tops: Vec<f32>,
    /// How its tyres hold it ([`Tyres`]; a tank's are Rapier's, invented).
    tyres: Option<Tyres>,
    /// What its driver asks of its front and back axles' tyres now
    /// ([`Physics::drive`]), which they push it with each step
    /// ([`push_axles`]).
    axles: [Axle; 2],
    /// The coefficients its axles last drove with ([`ease_axles`]), none
    /// before its first drive.
    driven: [Axle; 2],
    /// How well it stands on the ground under it now ([`Tyres::footing`];
    /// 1 on the flat).
    footing: f32,
    /// The footing the springs' level parts are taken off by this step:
    /// the last step's (none before its wheels have had ground).
    last_footing: f32,
    /// Its weight on the ground, of its plain weight ([`Springs`]'s
    /// `gravity_factor`; 1 for a tank).
    gravity_factor: f32,
    /// On tracks: turns on the spot instead of steering wheels.
    tracked: bool,
    /// On two wheels in line: held up, leaning into its turns.
    bike: Option<Bike>,
    /// Top speed forwards and backing up, m/s.
    top: f32,
    reverse_top: f32,
    /// A wheeled vehicle's engine and gearbox (its template's, else the
    /// 360 code's defaults).
    engine: Option<EngineTuning>,
    /// A tracked vehicle's drive and tracks as the 360 code runs them,
    /// with its template's `_TankPhysics` ([`drive_tracks`]).
    tank: Option<Tracks>,
    /// Its gearbox as it runs.
    gearbox: Gearbox,
    /// The torque its engine drives its wheels with now, newton-metres,
    /// through its gear and eased by its top speed ([`drive_axles`]).
    drive: f32,
    /// The same engine's push with no player's character aboard, m/s² along
    /// its hull before its footing ([`push_unridden`]); then `drive` is 0.
    unridden: f32,
    /// Its driver has the throttle open (its engine driving it, or about
    /// to once its clutch delay is out).
    pulling: bool,
    /// Its driver brakes: pulls against the way it rolls, or holds the
    /// handbrake (not a parked vehicle's hold).
    braking: bool,
    /// Its driver holds the brake/reverse input (the throttle back).
    backing: bool,
    /// Its template's steering lock and brakes, on wheels.
    handling: Option<crate::tuning::Handling>,
    /// Where its front wheels point now, radians (left positive): they
    /// swing towards where the driver steers as its `handling` says.
    steering: f32,
    /// Where they are drawn pointing, which follows that
    /// ([`Handling::steer_drawn`](crate::tuning::Handling::steer_drawn)).
    /// Only drawn: nothing drives by it.
    steering_drawn: f32,
    /// Wrecked: nothing drives it any more.
    wrecked: bool,
    /// A car or motorbike (the game's `_CarPhysicsV2`): its hull's
    /// friction follows how it lies ([`car_hull_friction`]).
    car_hull: bool,
    /// A car's PIT manoeuvre as it runs ([`Physics::strike_cars`]); `None`
    /// for anything but a car or motorbike.
    pit: Option<Pit>,
    /// Its turret's colliders, and where they turn about (model space):
    /// turned with its turret ([`Physics::turn_turret`]).
    turret: (Vec<r::ColliderHandle>, Option<Vec3>),
    /// Its turret's own body and hinge, when it has one.
    hinge: Option<TurretHinge>,
    /// Held where it is ([`Physics::hold_vehicle`]): its body fixed.
    held: bool,
    /// Somebody has driven it since the last step ([`Physics::drive`]).
    driven_now: bool,
    /// A car's own `_CarPhysicsV2` handling, kept while an AI driver has
    /// it on [`AI_HANDLING`] ([`Physics::set_driver`]); `None` for
    /// anything else.
    own_handling: Option<CarHandling>,
    /// On the AI handling (the 360's flag at the car's +0x15C).
    ai_handling: bool,
    /// What a player's character aboard adds ([`steady_player_car`]);
    /// `None` for anything but a car or motorbike.
    player_car: Option<PlayerCar>,
    /// A player's character rides it, in any seat
    /// ([`Physics::set_player_aboard`]).
    player_aboard: bool,
    /// What its driver asks of it now, for [`steady_player_car`].
    asked: PlayerAsked,
    /// Its steering boost as it eases ([`PlayerCar::boost`]; the 360's
    /// +0x4C), left positive.
    boost: f32,
    /// Each wheel's damper as the 360's wheel step runs it ([`Damper`]),
    /// in wheel order; empty for a tank.
    dampers: Vec<Damper>,
    /// How its body goes to sleep when it keeps still ([`Rest`]): a car's
    /// or a tank's (`None` for a boat or a helicopter, which never sleep
    /// here).
    ///
    /// From the 360 code: no car or tank set-up turns Havok's spatial
    /// deactivation off. The only callers of the setter that does
    /// (0x82629CF0 with 1) are 0x8218CAA8, the +0x120 set-up of one class
    /// alone (vtable 0x820C8940, built by 0x823FE0C8; the jet's), and the
    /// constraint pairing 0x82160FF8. The car's set-up (vtable 0x820C8560,
    /// +0x120 0x82189448) builds its chassis and never calls it, and a
    /// rebuild (0x821831B0) runs that same set-up again. Xenia settle7: a
    /// fresh parked Phoenix asleep from its first sample, the El Grande and
    /// its crates one island that sleeps again 0.7-2.8 s after each wake.
    /// Invented: a boat or a helicopter never sleeps here (the 360 leaves
    /// them the same deactivation; their float and rotor steps aren't
    /// made to stop for it yet), and neither does a wreck.
    rest: Option<Rest>,
    /// Its velocity before the last step, m/s: what it hit things with.
    before: Vec3,
    /// Its spin before the last step, radians a second about each axis.
    spin_before: Vec3,
    /// Its velocities as the last two steps began, newest first
    /// (`None` before its first step), and how much its velocity changed
    /// over that one 360 update ([`Physics::vehicle_jolt`]).
    history: Option<[Vec3; 2]>,
    jolt: f32,
    /// A boat's: it floats instead of rolling on wheels.
    hull: Option<Hull>,
    /// A helicopter's: it flies.
    rotor: Option<Rotorcraft>,
}

impl VehicleBody {
    /// Its hull's body, and its turret's and gun's where they have their
    /// own ([`TurretHinge`]).
    fn bodies(&self) -> impl Iterator<Item = r::RigidBodyHandle> + '_ {
        let hinge = self.hinge.as_ref();
        std::iter::once(self.controller.chassis)
            .chain(hinge.map(|h| h.body))
            .chain(hinge.and_then(|h| h.gun.as_ref()).map(|g| g.body))
    }

    /// Whether it hears its contacts as the 360's car does (0x8219B038): a
    /// car, not wrecked. Inferred: a wreck's body is rebuilt without the
    /// car's set-up (0x821831B0), so without its listener.
    fn listens(&self) -> bool {
        self.car_hull && !self.wrecked
    }
}

/// How hard a helicopter's turbulence pushes it, m/s² a radian of its
/// shake ([`turbulence`]): the 360 code's 0.5 (its object's 0xD0, set at
/// 0x821A3278) x 30 (0x821A2F00).
const TURBULENCE_PUSH: f32 = 0.5 * 30.0;

/// The 360 code's smooth noise over one axis (0x828566B0): the gradient
/// at each whole step from a table of 256 ([`noise_table`]), eased
/// between them (3f² - 2f³), 0 to 1 about 0.5.
fn noise(x: f32) -> f32 {
    let g = noise_table();
    let i = x.floor();
    let f = x - i;
    let i = i as i64;
    let (a, b) = (g[(i & 255) as usize], g[((i + 1) & 255) as usize]);
    let s = f * f * (3.0 - 2.0 * f);
    (a * f + s * (b * (f - 1.0) - a * f) + 1.0) * 0.5
}

/// The gradients [`noise`] reads, each -1 to 1. The 360 code fills its
/// table once from the game's random numbers (0x82856768, through
/// 0x8215E260), so its values depend on that generator's state: these
/// are the alpha's own, from a fixed seed. Invented values, the 360's
/// form.
fn noise_table() -> &'static [f32; 256] {
    static TABLE: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut u: u32 = 0x2545_F491;
        std::array::from_fn(|_| {
            u = u.wrapping_mul(0x0019_660D).wrapping_add(0x3C6E_F35F);
            (u >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
        })
    })
}

/// How a helicopter's stick wobbles with nobody at it, at `time` (the game's clock, s), as the
/// 360 code's 0x821A1DC0 works it each step from [`noise`]: added to the
/// speed asked ahead, (n(t + 205.642) + 1) / 4; sideways,
/// (n(t / 4 + 128.245) - 1/2) x 4; and to the climb asked,
/// -(n(2t + 5.111) + 1) / 4; each held to -1..1. None once it has been on
/// the ground over half a second (its `ground`, s), and none with a pilot,
/// player or AI: its object's 0x68, which every update sets to whether
/// the helicopter has a driver (0x8218C370 and its set-up 0x821A3278, by
/// 0x8229C958, `Vehicle.GetDriver`'s own). So an empty one in the air
/// drifts off ahead and sinks. The port wobbled an AI's stick instead,
/// which pulled each down by a quarter to a half of its stick.
fn empty_wobble(time: f32, ground: f32) -> [f32; 3] {
    if ground > 0.5 {
        return [0.0; 3];
    }
    [
        ((noise(time + 205.642) + 1.0) * 0.25).clamp(-1.0, 1.0),
        ((noise(time * 0.25 + 128.245) - 0.5) * 4.0).clamp(-1.0, 1.0),
        (-(noise(time * 2.0 + 5.111) + 1.0) * 0.25).clamp(-1.0, 1.0),
    ]
}

/// Where in its turbulence a helicopter is, 0 to 1, from its id as the
/// 360 code takes it from its entity's (0x821A2F00: two steps of the
/// generator 0x19660D, 0x3C6EF35F from id ^ 0xC71C2830, made a float in
/// 1..2 less 1). The alpha's ids are its own, so its helicopters' phases
/// are not the 360's.
fn turbulence_phase(id: u32) -> f32 {
    let step = |u: u32| u.wrapping_mul(0x0019_660D).wrapping_add(0x3C6E_F35F);
    let u = step(id ^ 0xC71C_2830);
    let u2 = step(u);
    f32::from_bits(0x3F80_0000 | (((u2 & 0xFFFF_01FF) | (u >> 16)) >> 9)) - 1.0
}

/// A helicopter's shake by the air, as the 360 code works it each step
/// (0x821A2F00): along (`a`) and across (`b`, three times as much) its
/// flat heading, radians, at `time` seconds into the game, `phase` its
/// [`turbulence_phase`]: each the sum of two of [`noise`] less 1, at
/// times 0.4 as fast as the clock and set apart, x 8 degrees x its
/// rotor's `spin` x how far it is off the ground (`air` seconds off it,
/// at most 1; on it, 1 less `ground` seconds on it, at most 1). It is
/// pushed by (flat across x `b` + flat ahead x `a`) x its mass x
/// [`TURBULENCE_PUSH`].
fn turbulence(phase: f32, time: f32, spin: f32, air: f32, ground: f32) -> (f32, f32) {
    let off = if air > 0.0 {
        air.clamp(0.0, 1.0)
    } else {
        1.0 - ground.clamp(0.0, 1.0)
    };
    let t = 60.0 * phase + 0.4 * time;
    let t9 = t + 53.245;
    let shake = 8f32.to_radians() * spin * off;
    let a = (noise(t + 123.356) + noise(205.642 - t9) - 1.0) * shake;
    let b = (noise(63.427 - t) + noise(t9 + 183.235) - 1.0) * 3.0 * shake;
    (a, b)
}

/// A helicopter's handling and what its pilot asks of it.
struct Rotorcraft {
    flight: FlightTuning,
    /// Its handling with an AI at the stick (`_HelicopterPhysicsAi`), if
    /// its template gives one.
    flight_ai: Option<FlightTuning>,
    /// An AI flies it ([`Physics::set_ai_pilot`]): it flies by
    /// [`flight_ai`](Self::flight_ai).
    ai: bool,
    /// It has a driver, player or AI (the 360's +0x68,
    /// [`Physics::set_driver`]): with none its stick wobbles
    /// ([`empty_wobble`]).
    driven: bool,
    controls: VehicleControls,
    /// Up (1) or down (-1), or [`KEEP_ROTOR_LIFT`].
    lift: f32,
    /// The share of it in the water ([`Physics::set_rotor_water`]).
    water: f32,
    /// Slide right (1) or left (-1), its own way ([`Physics::strafe`]).
    strafe: f32,
    /// How it flies now, as the 360 code keeps it ([`Rotor`]).
    state: Rotor,
    /// Where in its turbulence it is ([`turbulence_phase`]), 0 to 1.
    phase: f32,
}

/// What a helicopter's `_HelicopterPhysics` keeps from step to step
/// (from the 360 code: its object's 0x3C, 0x38, 0x50 and 0x4C).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Rotor {
    /// Its rotor's speed, of full (0 to 1): it lifts only at full.
    spin: f32,
    /// The climb it works to, of its fastest (-1 to 1): eases to the
    /// climb asked by its difference a second.
    climb: f32,
    /// How long it has been off everything, and on something, seconds
    /// (each at most 1, the other 0).
    air: f32,
    ground: f32,
    /// In the water (the 360's state 3, +0x44): once set, never cleared
    /// by the state step (0x821A2010 leaves states 2 and 3 alone).
    dunked: bool,
}

/// What a helicopter's pilot asks, each -1 to 1 (from the 360 code: the
/// messages 0x8218C018 stores at its object's 0x28 to 0x34).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Stick {
    /// Climb (+) or descend.
    lift: f32,
    /// Turn right (+) or left.
    yaw: f32,
    /// Ahead (+) or back.
    ahead: f32,
    /// Slide right (+) or left.
    right: f32,
}

/// What a helicopter's step does to its body ([`Rotor::fly`]): the
/// impulse on its middle, N s, the angular velocity it is given across
/// (x and z; its y is kept), rad/s, and the torque turning it about y,
/// N m, for the step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Flown {
    impulse: Vec3,
    spin_across: Option<(f32, f32)>,
    torque_y: f32,
}

/// What the 360 code's `x` keeps of itself after `dt` seconds at `keep`
/// each 1/60 s, the last part of a 60th blended (0x821A3B38).
fn keep_per_frame(mut x: f32, keep: f32, mut dt: f32) -> f32 {
    const FRAME: f32 = 1.0 / 60.0;
    while dt > FRAME {
        if x * x < (keep * 1e-5) * (keep * 1e-5) {
            return 0.0;
        }
        dt -= FRAME;
        x *= keep;
    }
    let part = dt * 60.0;
    x * keep * part + x * (1.0 - part)
}

impl Rotor {
    /// Its rotor's spin (0x821A2150) and how long it has been in the air
    /// or on something (0x821A2010), for `dt` seconds of `stick`; wrecked,
    /// its rotor winds down. `touching`: its body touches anything.
    ///
    /// `water`: the share of it in the water. Wrecked or dunked
    /// ([`ROTOR_DUNK`]), its rotor winds down at [`ROTOR_WRECKED`]; a lift
    /// of [`KEEP_ROTOR_LIFT`] sets it to [`ROTOR_HOLD`]. The state step
    /// after it (0x821A2010) puts it in the water when its rotor turns at
    /// all, it isn't wrecked, and more than [`ROTOR_DUNK`] of it is in
    /// the water; nothing takes it out again.
    fn spin(&mut self, stick: Stick, wrecked: bool, touching: bool, water: f32, dt: f32) {
        self.spin = if wrecked || self.dunked {
            keep_per_frame(self.spin, ROTOR_WRECKED, dt)
        } else if stick.lift > 0.0 {
            if stick.lift == KEEP_ROTOR_LIFT {
                ROTOR_HOLD
            } else {
                self.spin + dt * ROTOR_SPIN_UP
            }
        } else if self.ground <= 0.5 {
            self.spin
        } else if stick.lift == 0.0 {
            let keep = if self.spin <= 0.1 {
                ROTOR_IDLE.1
            } else {
                ROTOR_IDLE.0
            };
            keep_per_frame(self.spin, keep, dt)
        } else {
            keep_per_frame(self.spin, ROTOR_DOWN, dt)
        }
        .clamp(0.0, 1.0);
        if !self.dunked {
            self.dunked = self.spin != 0.0 && !wrecked && water > ROTOR_DUNK;
        }
        if touching {
            self.ground = (self.ground + dt).min(1.0);
            self.air = 0.0;
        } else {
            self.air = (self.air + dt).min(1.0);
            self.ground = 0.0;
        }
    }

    /// One step of the 360 code's helicopter (0x821A38F0, after its
    /// rotor and timers, [`spin`](Self::spin)): it rolls and pitches to
    /// what the stick asks (0x821A2C28), pulls towards the speeds asked
    /// ahead and sideways, turns at the rate asked and climbs at the rate
    /// asked (0x821A25E0). `turn` is its rotation, `velocity` and `angular`
    /// its body's, `height` its middle's, `mass` its, `gravity` the
    /// world's pull, m/s².
    #[allow(clippy::too_many_arguments)]
    fn fly(
        &mut self,
        f: &FlightTuning,
        stick: Stick,
        shake: [f32; 3],
        turn: Quat,
        velocity: Vec3,
        angular: Vec3,
        height: f32,
        mass: f32,
        gravity: f32,
        dt: f32,
    ) -> Flown {
        let mut out = Flown::default();
        let spin = self.spin;
        let spin2 = spin * spin;
        let air = (self.air * 4.0).clamp(0.0, 1.0);
        let x = turn * Vec3::X;
        let z = turn * Vec3::Z;
        let hspeed = velocity.with_y(0.0).length();
        // How far it banks into a slide at speed (0x821A3210).
        let bank = {
            let span = f.forward - f.bank_speed;
            if span > 0.0 && stick.right * stick.yaw > -1e-4 {
                ((hspeed - f.bank_speed) / span).clamp(0.0, 1.0) * f.roll_bank
            } else {
                0.0
            }
        };
        if spin > 0.0 {
            let share = (velocity.dot(z) / f.forward).clamp(-1.0, 1.0);
            let roll = (x.y / x.length()).clamp(-1.0, 1.0).asin();
            let pitch = z.y.atan2(z.with_y(0.0).length());
            let want_roll = (0.25 + 0.75 * share) * f.roll_forward * stick.yaw
                + air * stick.right * (f.roll_side + bank);
            let want_pitch =
                -share * f.pitch * 0.66 - air * stick.ahead.clamp(-1.0, 1.0) * f.pitch * 0.33;
            let roll_rate = f.roll_accel * (want_roll - roll);
            let pitch_rate = f.pitch_accel * (want_pitch - pitch);
            let across = |zc: f32, xc: f32, w: f32| {
                spin2 * (roll_rate * zc - pitch_rate * xc) + (1.0 - spin2) * w
            };
            out.spin_across = Some((across(z.x, x.x, angular.x), across(z.z, x.z, angular.z)));
        }
        // In the water the lift, pull and turn step does nothing
        // (0x821A25E0 in state 3).
        if self.dunked {
            return out;
        }
        let ahead = z.with_y(0.0).normalize_or_zero();
        let right = (-x).with_y(0.0).normalize_or_zero();
        // Ahead and sideways.
        // An empty one's wobble ([`empty_wobble`]) on the speed asked, not on how
        // hard it pulls (0x821A28F8, 0x821A2990).
        let stick_ahead = (stick.ahead + shake[0]).clamp(-1.0, 1.0);
        let pull = f.forward_accel * (1.0 - (1.0 - stick.ahead * stick.ahead) * f.no_input_inertia);
        out.impulse += ahead
            * (pull * (stick_ahead * f.forward - ahead.dot(velocity)) * mass * dt * spin * air);
        out.impulse += right
            * (f.sideways_accel
                * ((stick.right + shake[1]).clamp(-1.0, 1.0) * f.sideways - right.dot(velocity))
                * air
                * mass
                * dt
                * spin);
        // Its turn: faster slow, less so at speed.
        let rate = if hspeed < f.low_speed {
            let t = hspeed / f.low_speed;
            (1.0 - t) * f.low_speed_yaw + t * f.yaw
        } else if f.forward - f.low_speed > 0.0 {
            let t = ((hspeed - f.low_speed) / (f.forward - f.low_speed)).min(1.0);
            (1.0 - t * f.high_speed_yaw_loss) * f.yaw
        } else {
            (1.0 - f.high_speed_yaw_loss) * f.yaw
        };
        // As the 360 code's, positive turns right: anticlockwise from
        // above is +y.
        let want = -(stick.yaw * rate + bank * f.bank_yaw * stick.right);
        let gain = if want.abs() < YAW_STILL {
            f.yaw_damp
        } else {
            f.yaw_accel
        };
        out.torque_y = gain * (want - angular.y) * air * spin * mass;
        // Its climb, at full rotor only: the weight held, the climb
        // asked, fading out above the ceiling.
        if spin == 1.0 {
            self.climb = (self.climb
                + ((stick.lift + shake[2]).clamp(-1.0, 1.0) - self.climb) * dt)
                .clamp(-1.0, 1.0);
            let high = ((height - CEILING) / CEILING_FADE).clamp(0.0, 1.0);
            out.impulse.y += (f.climb * self.climb - velocity.y + 1.0)
                * gravity
                * spin
                * (1.0 - high)
                * spin2
                * mass
                * dt;
        } else {
            self.climb = 0.0;
        }
        out
    }
}

/// A car's PIT manoeuvre as it runs ([`PitTuning`]): the time left of
/// its last strike's grip loss, seconds (the 360's drive +0x27C), and
/// whether it was struck in its front half (+0x280).
#[derive(Clone, Copy, Debug)]
struct Pit {
    tuning: PitTuning,
    left: f32,
    front: bool,
}

impl Pit {
    /// Its axles' grip now, front then back, of their own.
    fn grip(&self) -> [f32; 2] {
        self.tuning.grip(self.left, self.front)
    }
}

/// How much of its last coefficients an axle keeps each step, the first
/// time the game's wheels are worked (from the 360 code: 0x8219FB08's
/// static 0x8387C0F8, set from 0x820D3254 and 0x820D9EDC), unless that
/// first wheel brakes.
pub const WHEEL_EASE: f32 = 0.9;
pub const WHEEL_EASE_BRAKING: f32 = 0.5;

/// A wheeled vehicle's axles' coefficients this step, `target` as its
/// driver works them, eased from the ones it last drove with (`last`;
/// 0 before its first). From the 360 code (0x8219FB08): one easing `s`
/// for the whole game (`ease`, a static at 0x8387C0F8), set by the first
/// wheel ever worked ([`WHEEL_EASE`], or [`WHEEL_EASE_BRAKING`] if it
/// brakes), and 0 for good once any wheel's target along falls below its
/// last; each coefficient is `(1 - s) x target + s x last`. Inferred: the
/// port's axle stands for its wheels (the code works each wheel, then
/// averages them by axle).
fn ease_axles(
    ease: &mut Option<f32>,
    braking: bool,
    last: [Axle; 2],
    target: [Axle; 2],
) -> [Axle; 2] {
    let s = ease.get_or_insert(if braking {
        WHEEL_EASE_BRAKING
    } else {
        WHEEL_EASE
    });
    let mut out = target;
    for (o, (l, t)) in out.iter_mut().zip(last.iter().zip(&target)) {
        if t.along < l.along {
            *s = 0.0;
        }
        o.along = (1.0 - *s) * t.along + *s * l.along;
        o.across = (1.0 - *s) * t.across + *s * l.across;
    }
    out
}

/// One axle's tyres as its driver works them ([`Tyres`]): its coefficient
/// along, m/s², and across, per second, as the 360 code works them out.
#[derive(Clone, Copy, Debug, Default)]
struct Axle {
    along: f32,
    across: f32,
    /// Parked: it holds still, up to its coefficients (along, and across
    /// as though sliding at 1 m/s), as a tank does (invented).
    hold: bool,
}

impl Axle {
    /// Front and back, standing with nobody at the wheel.
    fn standing(tyres: &Option<Tyres>) -> [Axle; 2] {
        let axle = |front| {
            tyres.map_or(Axle::default(), |t| Axle {
                along: t.slowing(front, 0.0, 0.0, 0.0, 0.0, 0.0),
                across: t.grip(front, 0.0, 0.0, 0.0, 0.0),
                hold: false,
            })
        };
        [axle(true), axle(false)]
    }
}

/// A motorbike's balance: its template's (else [`BIKE`]), and where its
/// steering stands as its balance eases it (0x270 of the 360's car; 360
/// sign, positive to the right).
#[derive(Clone, Copy)]
struct Bike {
    tuning: BikeTuning,
    steer: f32,
}

/// What a motorbike's balance reads of it each step besides its body:
/// its wheels and how many touch the ground, the mean of their contacts'
/// normals (up if none), its speed of its top speed and its rider's
/// inputs as the 360 code has them (steering positive to the right, the
/// stick's forward and back, throttle and brake).
#[derive(Clone, Copy, Debug)]
struct BikeFooting {
    wheels: usize,
    touching: usize,
    normal: Vec3,
    top: f32,
    steer: f32,
    stick: f32,
    throttle: f32,
    brake: f32,
}

/// How many physics steps a frame of `dt` seconds takes, and how long
/// each is (from the 360 code, 0x82152E20): none for a frame under 1 ms
/// (0x820F8BE4), else `dt x 59.999996 + 0.99` (0x820F8BAC, 0x82B7D824)
/// truncated and held to 1..=3, sharing the frame equally. So up to
/// 1/60 s a frame takes one step; 1/30 s, two of 1/60; longer, three.
pub fn frame_steps(dt: f32) -> (usize, f32) {
    if dt.is_nan() || dt < 0.001 {
        return (0, 0.0);
    }
    let n = ((dt * 59.999_996 + 0.99) as i32).clamp(1, 3) as usize;
    (n, dt / n as f32)
}

/// A turret's own body and the hinge it turns on, as the 360 code builds
/// them (0x82273F90, from the turret update 0x82275608): a hinge between
/// the turret part's body and its parent's about the turret's up, its
/// turn limited to its record's arc unless that goes all the way round,
/// with no motor (the yaw hinge is built unmotorised, 0x82275898). An
/// action on the turret's body (0x82273C88, stepped by 0x821A65D0) turns
/// it instead, once first asked: from its spin about its own up `w`, its
/// heading's error `e` from the hull's heading + the angle asked, the step
/// `dt`, its spin becomes `w + dt (1000 e - c w)` held to its
/// `MaxYawSpeed` either way, changed by at most its `MaxYawAccel` x `dt`,
/// where `c` is 200, or (the turn asked faster than it spins) the
/// global at 0x8380EC18, which no code writes (zero; [`TURRET_LEAD_DAMP`]).
struct TurretHinge {
    body: r::RigidBodyHandle,
    /// Its fastest turn, radians a second (`MaxYawSpeed`), and how fast
    /// its turn may change, radians a second squared (`MaxYawAccel`).
    speed: f32,
    accel: f32,
    /// The angle asked, radians (from the hull's ahead).
    target: f32,
    /// The angle asked when it was last driven; `None` before it is
    /// first asked to turn (the 360's action does nothing until then).
    last: Option<f32>,
    /// Its gun on a body of its own, hinged to the turret's
    /// ([`VehicleSpec::gun_body`]).
    gun: Option<GunHinge>,
}

/// The 360 turret action's pull on its heading's error and its damping
/// of its spin (0x821A65D0: the constants at 0x82DE8C2C and 0x820B7FB4).
const TURRET_PULL: f32 = 1000.0;
const TURRET_DAMP: f32 = 200.0;
/// Its damping while the turn asked is faster than it spins: the global
/// it reads there (0x8380EC18) is in zeroed memory and no code found
/// writes it (searched as a store, an immediate and a pointer), so 0.
const TURRET_LEAD_DAMP: f32 = 0.0;
/// How far, radians, the angle asked must be from where a sleeping
/// turret points to wake it: the 360's turret update sets its action's
/// angle every frame (0x821A64B8) and wakes its body only when the
/// square of that error is over 0.001 (the constant at 0x820F8BE4), about
/// 1.8 degrees. Closer, it and its tank sleep on.
const TURRET_WAKE: f32 = 0.031_622_78;

/// How fast, radians a second, the pitch asked of a sleeping gun on its
/// own body must move to wake it: the 360's turret update hands the gun's
/// action its pitch every frame and wakes the gun's body only when the
/// square of its pitch speed (the turret's +0x18, which its pitch aim
/// 0x822749E8 moves its pitch +0x10 by) is over 0.005 (0x820F8C6C), about
/// 0.07. Its speed here is the asked pitch's change over the step.
const GUN_WAKE: f32 = 0.070_710_68;

/// A turret's gun on a body of its own, on a hinge across the turret
/// at its trunnions, as the 360 code builds it (0x82275974 calls
/// 0x82273F90 with the pitch part, its `MinPitch`/`MaxPitch` and
/// motorised): its motor pushes it at 20 x the pitch still to go (its
/// proportional recovery, no constant one), with at most its mass x (20 +
/// 6 x its pitch acceleration); the turret update sets the motor's
/// target to the pitch asked (0x822758F4).
struct GunHinge {
    body: r::RigidBodyHandle,
    joint: r::ImpulseJointHandle,
    force: f32,
    /// The pitch asked, radians (up is positive).
    target: f32,
    /// The pitch asked when it was last driven.
    last: f32,
}

/// A boat's hull in the water: what floats it, and what its driver asks
/// of it.
struct Hull {
    /// Its four float springs ([`BoatFloat`]): each one's corner of its
    /// hull's box, model space, at its origin's height (bow port, bow
    /// starboard, stern port, stern starboard, as 0x82199328 sets them),
    /// and how much higher it feels the water stand for a full lean and
    /// a full bow lift, metres.
    springs: [(Vec3, f32, f32); 4],
    /// The water each spring last stood in, eased (`None` until it has
    /// stood in water).
    wet: [Option<f32>; 4],
    /// Its eased helm, lean and bow lift ([`BoatFloat`]).
    helm: f32,
    lean: f32,
    lift: f32,
    /// Its engine's eased throttle (0x82198F08), its water share and
    /// whether any spring stood in the water last step ([`float_hull`]).
    engine: f32,
    water_share: f32,
    /// How long since its hull last touched anything solid, and how long
    /// it has been touching (0x821999E0's timers), seconds; and how much
    /// of its roll it loses this step.
    clear: f32,
    touching: f32,
    stabilise: f32,
    /// Its eased handbrake (0 to 1).
    handbrake: f32,
    controls: VehicleControls,
    /// Its engine and how the water slows it: its template's, else
    /// [`BOAT`].
    water: BoatTuning,
}

/// The 360's game step, s: its frame at 30 Hz (Xenia's per-frame read of
/// a ditch moves her once each 1/30 s), the length of a held step
/// ([`Character::hold`]).
pub const HOLD_STEP: f32 = 1.0 / 30.0;

/// A character's capsule and motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Character {
    /// Feet: the bottom of the capsule.
    pub position: Vec3,
    pub velocity: Vec3,
    pub grounded: bool,
    pub radius: f32,
    /// Total height, feet to top of head.
    pub height: f32,
    /// Downward acceleration it falls at, m/s² ([`GRAVITY`] unless its
    /// template gives its own `_HumanPhysics` `Gravity`).
    pub gravity: f32,
    /// The upright surface it last pushed against (its flat normal), kept
    /// while it goes on pushing, as a proxy keeps its contacts from step
    /// to step ([`Physics::move_character`]).
    pub wall: Option<Vec3>,
    /// Its velocity was set outright (the 360 human's vfunc +0x90,
    /// 0x82179ED0, which sets the proxy's velocity and its byte +0x250):
    /// the next [`Physics::move_character`] moves it at that velocity as it
    /// is, no walk and no gravity, as 0x8217A2D0 skips the state machine
    /// for that one step, then clears it. Seconds of it left: the 360's
    /// step is its frame, 1/30 s ([`HOLD_STEP`]).
    pub hold: f32,
    /// The steepest slope it walks up, radians: its template's
    /// `ImpassableSlopeAngle` ([`MAX_SLOPE`] by default).
    pub slope_limit: f32,
    /// The most force, newtons, it pushes a moving body with: its
    /// template's `_HumanPhysics` `CharacterStrength` ([`CHARACTER_STRENGTH`]
    /// by default), the proxy's ([`Physics::move_character`]).
    pub strength: f32,
    /// Its `_HumanPhysics` `Mass`, kg: the proxy's character mass (100
    /// on every person template, from samples).
    pub mass: f32,
    /// Standing still on the ground after its last move: how far below
    /// its middle the ground was then ([`Physics::move_character`] keeps
    /// it where it is while that holds).
    pub rest: Option<f32>,
    /// Its last walk was stopped short, or it is held between faces too
    /// steep to stand on one by one: its next move looks for such faces
    /// ([`Physics::move_character`]).
    pub hemmed: bool,
    /// Whose body it is among the solid people
    /// ([`Physics::set_people`]), which it does not meet itself.
    pub person: Option<u32>,
}

/// How far over and under her feet [`Physics::stand_on`] looks for what
/// she stands on, metres (invented: the controller holds her a hair off
/// the ground).
const STAND_PROBE: f32 = 0.1;

/// What a person's walk did to a body it met this step
/// ([`Physics::push_met`]).
#[derive(Clone, Copy, Debug)]
struct Met {
    impulse: Vec3,
    at: Vec3,
    /// The largest event of the step's contacts with the body.
    event: Option<crate::run_over::Event>,
    point: Vec3,
    walk: Vec3,
    mass: f32,
    person: Vec3,
    body_speed: f32,
}

/// A person's proxy meeting a loose prop: the collision event its
/// contact callbacks post (0x82178AD8, [`crate::run_over::Touch::event`]),
/// on a new contact (0x82176830) and on each step it pushes the body
/// (0x82176520, an impulse over [`BUMP_PUSH`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PersonBump {
    /// The body met, one of the loose props' pieces.
    pub debris: DebrisId,
    /// The event (its size and closing speed).
    pub event: crate::run_over::Event,
    /// Where they met.
    pub at: Vec3,
    /// The person's place (feet) when they met: who it was.
    pub person: Vec3,
    /// The person's walk and mass.
    pub velocity: Vec3,
    pub mass: f32,
    /// The body's own speed (m/s): the crash step's "other side moves"
    /// ([`crate::run_over::OTHER_SPEED`]).
    pub body_speed: f32,
}

/// The push impulse over which the proxy's object-interaction callback
/// (0x82176520) posts the event: 1e-4 (0x820B7A44).
pub const BUMP_PUSH: f32 = 1e-4;

/// `CharacterStrength` where the template gives none (0x820F8C98, read by
/// 0x823EAE98).
pub const CHARACTER_STRENGTH: f32 = 2500.0;

impl Character {
    /// The share (0..1) of the line `from` to `to` at which it first meets
    /// this person's capsule: her camera's body distance
    /// ([`crate::camera_clear::body_distance`]). That the 360's rays meet
    /// her walking capsule is inferred.
    pub fn struck_by(&self, from: Vec3, to: Vec3) -> Option<f32> {
        use rapier3d::parry::query::RayCast;
        let half = (self.height * 0.5 - self.radius).max(0.0);
        let middle = self.position + Vec3::Y * (self.height * 0.5);
        let ray = r::Ray::new(vector(from - middle), vector(to - from));
        r::Capsule::new_y(half, self.radius).cast_local_ray(&ray, 1.0, true)
    }

    /// A person-sized capsule standing at `position`.
    pub fn new(position: Vec3) -> Self {
        Self {
            position,
            velocity: Vec3::ZERO,
            grounded: false,
            radius: 0.35,
            height: 1.8,
            gravity: GRAVITY,
            wall: None,
            hold: 0.0,
            slope_limit: MAX_SLOPE,
            strength: CHARACTER_STRENGTH,
            mass: 100.0,
            rest: None,
            hemmed: false,
            person: None,
        }
    }

    /// The capsule's half length between its spheres' centres: it runs
    /// from [`CAPSULE_LIFT`] over the feet to the full height.
    fn half_height(&self) -> f32 {
        ((self.height - CAPSULE_LIFT) * 0.5 - self.radius).max(0.0)
    }

    fn centre(&self) -> Vec3 {
        self.position + Vec3::Y * (CAPSULE_LIFT + (self.height - CAPSULE_LIFT) * 0.5)
    }
}

/// The collision group of ragdolls' limbs: they land on the world and
/// vehicles but not on each other, and people, wheels and rays pass
/// through them.
const RAGDOLL: r::Group = r::Group::GROUP_2;

/// The collision group of loose pieces and prop bodies: they land on the
/// world, people, vehicles' hulls and each other (the 360's loose props'
/// layer, 18, meets itself and the prop layers 12, 13, 15 and 16 in its
/// filter, [`collision_layers::FILTER`]), except that the pieces of one
/// object never meet each other ([`filtered_apart`]: they start touching,
/// boxes round them overlap). Round 90's tank once sat lifted on three
/// pieces of what it had knocked down; that was with the pieces kept
/// tumbling, not asleep.
const DEBRIS: r::Group = r::Group::GROUP_3;

/// The friction of every body of a fake physics prop
/// ([`Physics::set_debris_fake`]). From the 360 code: an object flagged
/// fake (+0x132, set by 0x821831B0) with a `_PropPhysics` record has
/// 0x8218EFC8 call 0x82186498, which sets, on each body in its list,
/// the record's two mass ratios as properties 0x2008 and 0x2009 and its
/// friction to 1.0 (0x820BAEE8, through the setter 0x82629DB0), over the
/// `PHY2` record's own (0.3 on PirCon002's jugs: Xenia cargo3 read 1.0 on
/// every one).
pub const FAKE_PROP_FRICTION: f32 = 1.0;

/// The collision group of vehicles' hulls and turrets.
const VEHICLE: r::Group = r::Group::GROUP_4;

/// The collision group of broken-off pieces too small for a body
/// ([`Physics::add_small_piece`]): nothing meets them.
const RUBBLE: r::Group = r::Group::GROUP_5;

/// The collision group of goods riding loose on a vehicle's load bed
/// ([`Physics::add_cargo`]): they land on the world, on each other and on
/// the beds' own shapes ([`BED`]), not on the hulls' boxes (which fill a
/// pickup's bed to its cab roof).
const CARGO: r::Group = r::Group::GROUP_6;

/// The collision group of a vehicle's own collision shapes, its `PHY2`
/// ([`Physics::add_bed`]): only goods riding it ([`CARGO`]) meet them.
const BED: r::Group = r::Group::GROUP_7;

/// The collision group of a model's shapes no vehicle meets ([`Ghost`]):
/// sensors, which every query sees but a wheel's look for the ground.
const GHOST: r::Group = r::Group::GROUP_8;

/// Of the change a contact's solve makes to the velocities of a pair on
/// leaves, the share kept (the soft contact's first value, 0x820D9EE4,
/// stored by 0x8262F030 and read by 0x826479A8). From the 360 code.
pub const SOFT_KEEP: f32 = 0.003;

/// How close (m), besides what they move in the step, a real body's box is
/// to a fake prop's when the prop takes its mass for their contact
/// ([`Physics::set_debris_fake`]). Invented: about what Rapier looks ahead
/// for a contact.
const FAKE_NEAR: f32 = 0.05;

/// A fake prop and a real body both slower than this (m/s) meet at their own
/// masses ([`Physics::lighten_fakes`]): one standing on the other is held up
/// the same whatever the prop weighs, and Rapier wakes a body whose mass
/// changes, so the two would never sleep. Invented.
const FAKE_STILL: f32 = 0.25;

/// The factor a car's contact puts on the inverse mass of a loose body it
/// touches (0x820C77A4, stored by 0x8219B1F8; 1.0 on the car's side). From
/// the 360 code; that it scales inverse mass is inferred.
pub const CAR_MASS_CHANGE: f32 = 2.0;

/// Two cars that meet closing faster than this (m/s, across the ground)
/// are left to the solver, which can throw one ([`Physics::watch_head_ons`]).
/// In the original (Xenia, 2026-12-26) no level car was thrown up to 37 m/s
/// and one was in every hit from 45. Between them is unknown; the middle is
/// invented.
const HEAD_ON_THROWS: f32 = 41.0;
/// Both must move faster than this too (m/s, across the ground), so that a
/// car running into a standing or slow one is left as it was. Invented.
const HEAD_ON_MOVING: f32 = 5.0;
/// The cosine between their ways must be under this too: within 45 degrees of
/// straight at each other. One that runs into another from behind or in the
/// side is left as it was. Invented.
const HEAD_ON_OPPOSED: f32 = -std::f32::consts::FRAC_1_SQRT_2;
/// And that between their up axes over this: within 5 degrees. In the
/// original, jeeps that met with one nose 8 and 16 degrees up were thrown at
/// 36 m/s (Xenia, 2026-12-26); between level and 8 the limit is invented.
const HEAD_ON_LEVEL: f32 = 0.996_194_7;
/// How far apart (m, centre to centre) two cars have parted, and how near
/// they are looked at: past any two cars' lengths. Invented.
const HEAD_ON_REACH: f32 = 12.0;
/// The least upward share of a car's own up for the ground to be taken from
/// it ([`up_from_ground`]): 45 degrees. Invented.
const GROUND_LEAN: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// The most (m) two cars' centres of mass may differ in height for their push
/// to be levelled: past it one is on top of the other. Invented.
const HEAD_ON_LEVEL_WITHIN: f32 = 1.0;

/// How two cars meet head on ([`Physics::watch_head_ons`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HeadOn {
    /// Level and under [`HEAD_ON_THROWS`]: they push each other level.
    Level,
    /// At [`HEAD_ON_THROWS`] or over: left to the solver.
    Fast,
}

/// The pairs of cars meeting head on ([`Physics::watch_head_ons`]).
#[derive(Default)]
struct HeadOns {
    /// By chassis body, both ways round: how, and whether they have met.
    pairs: HashMap<(r::RigidBodyHandle, r::RigidBodyHandle), (HeadOn, bool)>,
    /// Without the rule and [`hulls_around_wheels`], for a test to compare
    /// with.
    #[cfg(test)]
    off: bool,
}

impl HeadOns {
    fn meet(&self, a: r::RigidBodyHandle, b: r::RigidBodyHandle, how: HeadOn) -> bool {
        self.pairs.get(&(a, b)).is_some_and(|&(h, _)| h == how)
    }
}

/// A body's own up axis, in the world.
fn top_of(b: &r::RigidBody) -> Vec3 {
    Quat::from_array(b.position().rotation.to_array()) * Vec3::Y
}

/// Up from the ground two cars stand on: midway between their own ups `a`
/// and `b`, so a hit on a hill is levelled along the hill; the world's up if
/// either leans past [`GROUND_LEAN`]. Invented.
fn up_from_ground(a: Vec3, b: Vec3) -> Vec3 {
    if a.y.min(b.y) < GROUND_LEAN {
        return Vec3::Y;
    }
    (a + b).normalize()
}

/// The way two cars that met head on push each other: `normal` (from the
/// first to the second) with its part along `up` taken out, or the level
/// way from the first to the second (`apart`, their centres of mass) where
/// `normal` is mostly along `up`. `None` leaves it as it is: one car is on
/// top of the other. Invented ([`Physics::watch_head_ons`]).
fn level_push(normal: Vec3, apart: Vec3, up: Vec3) -> Option<Vec3> {
    let over = apart.dot(up).abs();
    let across = apart.reject_from_normalized(up);
    if over >= HEAD_ON_LEVEL_WITHIN || across.length() <= over {
        return None;
    }
    let level = normal.reject_from_normalized(up);
    let way = if level.length() < 0.5 { across } else { level };
    Some(way.normalize())
}

/// The collision group of a model's leaves ([`CollisionShape::leaves`]):
/// sensors that only a path search's queries and AI sight lines see.
const LEAVES: r::Group = r::Group::GROUP_9;

/// The collision group of a boat's hull shapes a person goes through
/// ([`crate::vehicle::Walk::through`]): as [`VEHICLE`]'s for all else,
/// but not met by a person's steps ([`walkers`]).
const BOAT_HULL: r::Group = r::Group::GROUP_10;

/// The collision group of a boat's decks as a person meets them
/// ([`crate::vehicle::Walk::decks`]): her steps meet them and nothing
/// else does (they ride the hull, which collides for them).
const DECK: r::Group = r::Group::GROUP_11;

/// A tracked vehicle's push at `s` of its top speed, of its most: its
/// curve's points (of its top speed, of its most) in a line between, as
/// the 360 code finds the stretch `s` is on (0x821A55F0: the first whose
/// end it hasn't reached, the last from the second point on).
fn track_push(curve: [(f32, f32); 4], s: f32) -> f32 {
    let mut i = 1;
    while i < 3 && s >= curve[i].0 {
        i += 1;
    }
    let ((a, ra), (b, rb)) = (curve[i - 1], curve[i]);
    let k = if b > a { (s - a) / (b - a) } else { 1.0 };
    (1.0 - k) * ra + k * rb
}

/// The 360 code's frame-rate-free ease (0x824BB050): `from` moves
/// towards `to` keeping `keep` of the gap each sixtieth of a second (all
/// of it at once for `keep` 0), part steps in proportion; the last bit
/// snaps.
fn ease_towards(mut from: f32, to: f32, keep: f32, mut dt: f32) -> f32 {
    const TICK: f32 = 1.0 / 60.0;
    if dt > 1000.0 * TICK {
        return if keep <= 0.9999 { to } else { from };
    }
    let take = 1.0 - keep;
    while dt > TICK {
        let gap = to - from;
        if gap * gap < (keep * 1e-5) * (keep * 1e-5) {
            return to;
        }
        dt -= TICK;
        from += gap * take;
    }
    let next = from + (to - from) * take;
    next * (dt * 60.0) + (1.0 - dt * 60.0) * from
}

/// A tracked vehicle as the 360 code drives it: its template's tuning,
/// its throttle and steering as they ease (0x330, 0x35C of the 360's
/// tank) and each track point's grip along and across now (0x84, 0x88
/// of its wheel), and how long each point's spring was last step,
/// metres (its ray's fraction, 0x30, times its length).
#[derive(Clone, Debug)]
struct Tracks {
    tuning: TankTuning,
    throttle: f32,
    steer: f32,
    /// Its driver's throttle and steering as the 360 code has them
    /// ([`TrackFooting`]), set by [`Physics::drive`] for the next step.
    asked: (f32, f32),
    grip: Vec<(f32, f32)>,
    lengths: Vec<f32>,
}

impl Tracks {
    fn new(tuning: TankTuning, points: usize) -> Self {
        Self {
            tuning,
            throttle: 0.0,
            steer: 0.0,
            asked: (0.0, 0.0),
            grip: vec![tuning.friction; points],
            lengths: vec![tuning.spring_length(); points],
        }
    }
}

/// How a tank's body goes to sleep when it keeps still, which is all that
/// holds an empty one on a hill.
///
/// From the 360 code: its chassis body is built (0x8216A290) from the
/// rigid-body defaults (0x82621820), which leave Havok's spatial
/// deactivation on (+0xB1 = 2) at solver class 2 (+0xB2); nothing in the
/// tank's set-up (0x82194520) turns it off, as the set-up at 0x8218CAA8
/// does for its vehicle (0x82629CF0 with 1). Its tracks are an action on
/// that body, which a sleeping island doesn't step, and any non-zero
/// input to it (0x82194298) wakes the body (0x8261EEB0). An island sleeps
/// once each of its bodies has kept still for 6 checks (0x824CE9C8: a
/// body under 6 keeps it awake).
///
/// From the 360 data: the world's defaults (hkpWorldCinfo's, 0x820AA278)
/// check every 0.2 s (`highFrequencyDeactivationPeriod`) against a
/// reference distance of 0.02 m (`deactivationReferenceDistance`); the
/// second check every 10 s (`lowFrequencyDeactivationPeriod`) is left
/// out.
///
/// Inferred, not traced: that each check compares how far its centre of
/// mass has moved since the last one with that distance (the VMX check
/// itself isn't found, nor its rotation test or class scaling), and that
/// the game keeps those world defaults.
#[derive(Clone, Copy, Debug, Default)]
struct Rest {
    /// Where its centre of mass was at the last check (world).
    from: Option<Vec3>,
    /// The world's check its last check was ([`REST_PERIOD`]s of the
    /// physics' time): every body is checked on the same step.
    check: Option<i64>,
    /// Checks in a row it has kept within the distance.
    still: u8,
    /// Its body was put to sleep (or found asleep).
    asleep: bool,
}

/// See [`Rest`].
const REST_PERIOD: f32 = 0.2;
const REST_DISTANCE: f32 = 0.02;
const REST_CHECKS: u8 = 6;

impl Rest {
    /// One step, the physics' time `now`, at `centre`: whether it may
    /// sleep at this step.
    ///
    /// From the 360 code: the island check 0x824CE9C8 reads each body's
    /// two 7-bit still counts (its motion's +0xDC and +0xDA, each tagged in
    /// its top bits with the world's check index, +0x2C6 and +0x2C5) and
    /// keeps the island awake while any body's larger count is under 6.
    /// The check index is the world's: every body is checked on the same
    /// step, and an island may sleep only then. Here the check index is
    /// the physics' time in [`REST_PERIOD`]s, the same for every body.
    /// Inferred, not traced: that a body's count goes up by one a check
    /// it kept within [`REST_DISTANCE`] and back to 0 otherwise (the
    /// integrator's update of +0xDC/+0xDA is not read).
    ///
    /// Before, each body had its own clock from when it was made: two
    /// touching, their checks on different steps, were never both allowed
    /// on one step and their island never slept (q753e: two pairs of
    /// placed objects standing in each other, awake after 10 s).
    fn step(&mut self, centre: Vec3, now: f32) -> bool {
        let k = (now / REST_PERIOD).floor() as i64;
        let Some(last) = self.check else {
            self.check = Some(k);
            self.from = Some(centre);
            return false;
        };
        if k == last {
            return false;
        }
        self.check = Some(k);
        let from = self.from.unwrap_or(centre);
        self.still = if (centre - from).length() < REST_DISTANCE {
            self.still.saturating_add(1)
        } else {
            0
        };
        self.from = Some(centre);
        self.still >= REST_CHECKS
    }

    /// Woken: it starts counting again.
    fn wake(&mut self) {
        *self = Self::default();
    }
}

/// Lets a tank's body sleep, when [`Rest`] finds it still, the way Havok
/// sleeps a body: with its whole island (0x8264ABF8 deactivates an island
/// only once none of its bodies is moving, 0x824D0C88), so a body joined
/// to one still moving, or touched by one, stays awake. Rapier's own
/// island sleep does that; `still` lets it sleep this body at the end of
/// the step (no speed or time of rapier's own stands in for [`Rest`]'s
/// check), otherwise it never does. A body put to sleep alone
/// (`RigidBody::sleep`) is still moved by rapier but no longer by its
/// tracks, and sinks.
fn rest_hand_off(body: &mut r::RigidBody, still: bool) {
    let (threshold, after) = if still {
        (f32::MAX, 0.0)
    } else {
        (-1.0, r::RigidBodyActivation::default_time_until_sleep())
    };
    // Only touched when it changes: each touch tells rapier its sleep
    // changed.
    if body.activation().normalized_linear_threshold != threshold {
        let a = body.activation_mut();
        a.normalized_linear_threshold = threshold;
        a.angular_threshold = threshold;
        a.time_until_sleep = after;
    }
}

/// Where one track point meets the ground (world): the hit, the ground's
/// normal there, and where its ray starts (its hardpoint, its spring's
/// squeeze up its hull).
#[derive(Clone, Copy, Debug)]
struct TrackContact {
    at: Vec3,
    normal: Vec3,
    start: Vec3,
}

/// What [`drive_tracks`] reads of a tracked vehicle each step besides its
/// spin and velocity: its attitude, its centre of mass and mass, each
/// track point's contact with the ground (point and normal, world) if it
/// touches, and its driver's throttle and steering as the 360 code has
/// them (throttle negative ahead, steering positive to the right). With
/// nobody in it both are 0, as its controls' reset (0x6C5F1491 at
/// 0x82194298) leaves them: an empty tank has no brake of its own, only
/// its sleep ([`Rest`]).
struct TrackFooting<'a> {
    turn: Quat,
    centre: Vec3,
    mass: f32,
    points: &'a [Option<TrackContact>],
    throttle: f32,
    steer: f32,
}

/// Runs a 360-driven tank's tracks for a step ([`drive_tracks`]) on the
/// rays just cast from where its body is now, as the 360 code's step
/// casts them before it springs and grips on them (0x821A49E8,
/// 0x821A5898): springing on the last step's rays a step late feeds its
/// bounce instead of damping it.
fn run_tracks(
    tank: &mut Tracks,
    controller: &DynamicRayCastVehicleController,
    bodies: &mut r::RigidBodySet,
    dt: f32,
) {
    let Some(body) = bodies.get_mut(controller.chassis) else {
        return;
    };
    let points: Vec<Option<TrackContact>> = controller
        .wheels()
        .iter()
        .map(|w| {
            let r = w.raycast_info();
            r.is_in_contact.then(|| TrackContact {
                at: vec3(r.contact_point_ws),
                normal: vec3(r.contact_normal_ws),
                start: vec3(r.hard_point_ws),
            })
        })
        .collect();
    let footing = TrackFooting {
        turn: Quat::from_array(body.position().rotation.to_array()),
        centre: vec3(body.center_of_mass()),
        mass: body.mass(),
        points: &points,
        throttle: tank.asked.0,
        steer: tank.asked.1,
    };
    let body = std::cell::RefCell::new(body);
    drive_tracks(
        tank,
        &footing,
        || {
            let b = body.borrow();
            (vec3(b.angvel()), vec3(b.linvel()))
        },
        |impulse, at| {
            let mut b = body.borrow_mut();
            match at {
                Some(p) => b.apply_impulse_at_point(vector(impulse), vector(p), true),
                None => b.apply_torque_impulse(vector(impulse), true),
            }
        },
        dt,
    );
}

/// One step of `dt` s of a tracked vehicle as the 360 code drives it (its
/// step, 0x821A49E8), in its order. `motion` reads
/// its spin and velocity afresh (world); `push` gives it an impulse,
/// linear at a point (world) or angular when the point is `None`.
///
/// - How far it leans (0x821A5BC0): level (1) until its steeper of its
///   pitch and roll passes 25 to 40 degrees (with the throttle), none
///   past 45 to 60; a level vehicle's tracks push it only across the
///   ground (their up share is dropped).
/// - Its tracks (0x821A5D30): each touching point's spring pushes it up
///   (see the loop), and its grip eases (keeping
///   95% along, 80% across, each sixtieth of a second) towards its
///   rolling grip less the throttle's share, or its brake with the
///   throttle against its motion, and across towards its side grip,
///   scaled by its high-speed grip towards its top speed; off the ground
///   none. Each pushes back mass x grip x its point's speed along (up
///   to 1 m/s) and across the hull, level (0x821A62A8).
/// - Its drive (0x821A53E0): its throttle eases (its engine inertia);
///   with a point down, the throttle not against its motion and under
///   its top speed, it pushes |eased| x throttle x its curve x torque x
///   200 N along the ground under it, at its centre of mass up the
///   ground's normal by its engine height.
/// - Its steering (0x821A5158): eased (its steering inertia, or letting
///   go to nothing with its no-input inertia whenever the stick asks less
///   or the other way), less a share at speed, it turns it by a pair of
///   pushes either side, mass x steer speed (less that share again).
/// - Its spin is damped about its own axes; points off the ground pull
///   it down by its gravity factor less 1, 1.5 m/s² each (0x821A4F10).
fn drive_tracks(
    t: &mut Tracks,
    f: &TrackFooting<'_>,
    mut motion: impl FnMut() -> (Vec3, Vec3),
    mut push: impl FnMut(Vec3, Option<Vec3>),
    dt: f32,
) {
    let tun = t.tuning;
    let (side, up, ahead) = (f.turn * Vec3::X, f.turn * Vec3::Y, f.turn * Vec3::Z);
    let pitch_of = |v: Vec3| (v.y / v.length().max(1e-6)).clamp(-1.0, 1.0).asin();
    let (thr, mass) = (f.throttle, f.mass);
    // How far it leans.
    let narrow = 20f32.to_radians();
    let wide = 45f32.to_radians() + t.throttle.abs() * 15f32.to_radians();
    let (a, b) = (pitch_of(side), pitch_of(ahead));
    let tilt = if a * a < b * b { b } else { a };
    let level = 1.0 - ((tilt - (wide - narrow)) / narrow).clamp(0.0, 1.0);
    // Its tracks.
    let (w, v) = motion();
    let top = tun.max_speed.max(1e-3);
    let s = (v.length() / top).clamp(0.0, 1.0);
    let braking = ahead.dot(v) * thr > 0.1;
    let scale = tun.high_speed_grip * s + (1.0 - s);
    let across = side.with_y(0.0);
    let mut pushes = Vec::with_capacity(f.points.len() * 2);
    let (k, c, full) = (tun.springs.0, tun.springs.1, tun.spring_length());
    for ((grip, last), point) in t.grip.iter_mut().zip(&mut t.lengths).zip(f.points) {
        let Some(TrackContact { at, start, .. }) = *point else {
            *grip = (0.0, 0.0);
            *last = full;
            continue;
        };
        // Its spring: squeezed x, it pushes mass x (strength x x, less
        // damp x how fast it stretches) x x up its hull (straight up
        // while it is level), at its ray's start.
        let length = (start - at).length().min(full);
        let x = full - length;
        let stretching = ((length - *last) / dt).max(0.0) * c;
        let force = (mass * (k * x - stretching)).max(0.0);
        let mut spring = up * (force * x * dt);
        spring.x *= 1.0 - level;
        spring.z *= 1.0 - level;
        pushes.push((spring, start));
        *last = length;
        let along = if braking {
            tun.brake
        } else {
            (1.0 - thr.abs()) * tun.friction.0
        };
        grip.0 = ease_towards(grip.0 * scale, along, 0.95, dt).max(0.0);
        grip.1 = ease_towards(grip.1 * scale, tun.friction.1, 0.8, dt).max(0.0);
        let there = v + w.cross(at - f.centre);
        let force = -ahead * (mass * grip.0 * there.dot(ahead).clamp(-1.0, 1.0))
            - across * (mass * grip.1 * there.dot(across));
        let mut impulse = force * dt;
        impulse.y *= 1.0 - level;
        pushes.push((impulse, at));
    }
    for (impulse, at) in pushes {
        push(impulse, Some(at));
    }
    // Its drive.
    let (_, v) = motion();
    let s = (v.length() / top).min(1.0);
    t.throttle = ease_towards(t.throttle, thr, tun.engine_inertia, dt).clamp(-1.0, 1.0);
    let normals: Vec<Vec3> = f.points.iter().flatten().map(|p| p.normal).collect();
    if !normals.is_empty() {
        let n = normals.iter().sum::<Vec3>() / normals.len() as f32;
        let dir = side.cross(n);
        let dir = if dir.length_squared() > 0.0 {
            dir.normalize()
        } else {
            ahead
        };
        if thr * ahead.dot(v) <= 0.1 && s < 1.0 {
            let pull = t.throttle.abs() * track_push(tun.curve, s) * tun.torque * 200.0 * thr * dt;
            push(-dir * pull, Some(f.centre + n * tun.engine_height));
        }
    }
    // Its steering.
    let (_, v) = motion();
    let loss = (1.0 - (v.length() / top).min(1.0) * tun.steer_loss).clamp(0.0, 1.0);
    let mut want = f.steer * loss;
    let mut keep = tun.steer_inertia.0;
    if want == 0.0 || t.steer * want < -0.01 || t.steer.abs() > want.abs() {
        keep = tun.steer_inertia.1;
        want = 0.0;
    }
    t.steer = ease_towards(t.steer, want, keep, dt);
    let turn = t.steer * mass * tun.steer_speed * loss * dt;
    if turn != 0.0 {
        push(-ahead * turn, Some(f.centre - side));
        push(ahead * turn, Some(f.centre + side));
    }
    // Its spin damped, and the pull on its points off the ground.
    let (w, _) = motion();
    let [dx, dy, dz] = tun.ang_damp;
    let damp = side * (w.dot(side) * dx) + up * (w.dot(up) * dy) + ahead * (w.dot(ahead) * dz);
    push(-damp * mass * dt, None);
    let pull = track_air_pull(tun.gravity_factor, f.points, mass);
    if pull != 0.0 {
        push(Vec3::Y * pull * dt, Some(f.centre));
    }
}

/// How many points a tracked vehicle's tracks have, as the 360 code
/// counts them (0x821A5D30's loop, 0x821A4F10's count: stride 0x80 from
/// +0x80 to +0x300): its six track hardpoints ([`crate::vehicle::track_hardpoints`]).
pub const TRACK_POINTS: usize = 6;

/// The pull, newtons up (so negative: down), on a tracked vehicle of
/// `mass` kg for its track points off the ground, as 0x821A4F10 gives it
/// every step with no other gate: `(GravityFactor - 1) x off x mass x
/// -1.5` (0x820D2F6C), `off` being [`TRACK_POINTS`] less those of
/// `points` in contact (a point is in contact when its ray, cast down its
/// suspension from its hardpoint, meets the ground within its length:
/// 0x821A5D30 sets +0x80). Applied over the step (`x dt`) at its centre
/// of mass. Unverified: that the motion's vfunc +0x58 the 360 hands it to
/// takes it as a force over the step's dt.
fn track_air_pull(gravity_factor: f32, points: &[Option<TrackContact>], mass: f32) -> f32 {
    let touching = points
        .iter()
        .filter(|p| p.is_some())
        .count()
        .min(TRACK_POINTS);
    let off = (TRACK_POINTS - touching) as f32;
    (gravity_factor - 1.0) * off * mass * -1.5
}

/// A motorbike's balance for a step of `dt` s, as the 360 code holds it
/// up (0x8219D800): it splits the step into sixtieths of a second (one
/// to six of them) and in each, reading its spin and velocity afresh
/// (`motion`: angular, then linear, world), `push`es it with an angular
/// and a linear impulse per kilogram (the caller times its mass). `turn`
/// is its attitude, held over the step.
///
/// - On the ground it rolls towards a lean: from its turning rate, minus
///   its blended most lean ([`BikeTuning::roll_angle`]) times its turning
///   rate over [`BikeTuning::roll_rate`] (at most 1 either way), and from
///   its steering ([`BikeTuning::roll_input`], faded in up to
///   [`BikeTuning::low_speed`]), their sum held to the larger of them;
///   upright unless both wheels touch. Strength times the lean it is off
///   (asin of its sideways axis's height) less roll damp times its roll
///   rate, about its heading, level.
/// - Rolling forwards, its nose turns towards the ground's slope (plus
///   a wheelie's pitch with the stick held and the throttle or brake
///   open), by the pitch strengths eased off towards its top speed, less
///   pitch damp; in the air its stick pitches it instead. About its
///   sideways axis, level.
/// - Its yaw is damped, about the vertical; its eased steering turns it
///   in the air (and in a wheelie on the ground).
/// - In a wheelie on the ground its side damp holds it from sliding.
fn hold_bike(
    bike: &mut Bike,
    f: BikeFooting,
    turn: Quat,
    mut motion: impl FnMut() -> (Vec3, Vec3),
    mut push: impl FnMut(Vec3, Vec3),
    dt: f32,
) {
    let t = bike.tuning;
    if !t.balances() {
        return;
    }
    let (side, up, ahead) = (turn * Vec3::X, turn * Vec3::Y, turn * Vec3::Z);
    let pitch_of = |v: Vec3| (v.y / v.length().max(1e-6)).clamp(-1.0, 1.0).asin();
    let airborne = f.touching == 0;
    // Along the ground under it, ahead.
    let along = side.cross(f.normal).normalize_or_zero();
    let gear = if f.stick > 0.0 { f.throttle } else { f.brake };
    let gear = gear * gear;
    let steps = ((dt * 60.0).ceil() as i32).clamp(1, 6);
    let dt = dt / steps as f32;
    for _ in 0..steps {
        let (w, v) = motion();
        let speed = v.with_y(0.0).length();
        let fast = if f.top > 0.0 {
            (speed / f.top).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let slow = if t.low_speed > 0.0 {
            1.0 - (speed / t.low_speed).min(1.0)
        } else {
            0.0
        };
        let (roll_rate, pitch_rate, yaw_rate) = (w.dot(ahead), w.dot(side), w.dot(up));
        if !airborne {
            let from_turn = if t.roll_rate != 0.0 {
                let most = (1.0 - fast) * t.roll_angle.1 + fast * t.roll_angle.0;
                -most * (yaw_rate / t.roll_rate).clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let from_steer = (1.0 - slow) * t.roll_input * f.steer;
            let most = from_turn.abs().max(from_steer.abs());
            let want = if f.touching >= f.wheels {
                (from_turn + from_steer).clamp(-most, most)
            } else {
                0.0
            };
            let roll = (want - pitch_of(side)) * t.roll - t.damp[0] * roll_rate;
            if roll != 0.0 {
                push(ahead.with_y(0.0) * roll * dt, Vec3::ZERO);
            }
        }
        if v.dot(ahead) > 0.0 {
            let sign = if f.stick < 0.0 { -1.0 } else { 1.0 };
            let lift = ((f.stick.abs() - 0.5) * 2.0).clamp(0.0, 1.0);
            let eased = t.pitch_high_speed * fast + (1.0 - fast);
            let off = pitch_of(along) - pitch_of(ahead);
            let want = -(lift * sign * t.wheelie * gear);
            let strength = if want.abs() > off.abs() {
                t.pitch_strength.0
            } else {
                t.pitch_strength.1
            };
            let damp = t.damp[1] * pitch_rate;
            let pitch = if airborne {
                -(f.stick * t.air.0) - damp
            } else {
                strength * (want - off) * eased - damp
            };
            if pitch != 0.0 {
                push(side.with_y(0.0) * pitch * dt, Vec3::ZERO);
            }
        }
        let sign = if f.steer < 0.0 { -1.0 } else { 1.0 };
        let target = ((f.steer.abs() - 0.25) * (4.0 / 3.0)).clamp(0.0, 1.0) * sign;
        let keep = if target * target > bike.steer * bike.steer {
            0.9
        } else {
            0.0
        };
        bike.steer = ease_towards(bike.steer, target, keep, dt);
        let damp = -(w.y * t.damp[2]);
        let yaw = if airborne {
            damp - t.air.1 * bike.steer
        } else {
            // Forwards; backing up the 360 code turns it the other way
            // (0x98 clear), never in the alpha (no stick).
            damp - f.stick.abs() * t.wheelie_steer * bike.steer * gear
        };
        if yaw != 0.0 {
            push(Vec3::Y * yaw * dt, Vec3::ZERO);
        }
        if !airborne && t.side_damp != 0.0 {
            let slide = -(f.stick.abs() * t.side_damp * v.dot(side));
            push(Vec3::ZERO, side * slide * dt);
        }
    }
}

/// How fast a wheeled vehicle's driven wheels turn, rpm, as its engine
/// feels them (from the 360 code, 0x8219E678): each wheel's ground speed
/// along it (the chassis' velocity at its contact, the front's turned as
/// they steer) over its template radius
/// ([`EngineTuning::wheel_radius`], the wheel's +0x108, not the model's
/// wheel), weighted by its share of the drive: the back's `split` x 2
/// over their number, the front the rest (0x821A0390; the shares add up
/// to 2, so a four-wheeler's engine feels twice its wheels' rpm).
fn driven_rpm(
    body: &r::RigidBody,
    wheels: &[rapier3d::control::Wheel],
    steers: &[bool],
    steering: f32,
    e: &EngineTuning,
) -> f32 {
    let split = e.split;
    let turn = Quat::from_array(body.position().rotation.to_array());
    let (ahead, up) = (turn * Vec3::Z, turn * Vec3::Y);
    let count = |front: bool| steers.iter().filter(|&&s| s == front).count();
    let share = |front: bool| drive_share(front, split, count(true), count(false));
    wheels
        .iter()
        .zip(steers)
        .map(|(w, &front)| {
            let along = if front {
                Quat::from_axis_angle(up, steering) * ahead
            } else {
                ahead
            };
            let at = w.raycast_info().contact_point_ws;
            let speed = vec3(body.velocity_at_point(at)).dot(along);
            share(front) * speed / e.wheel_radius(front) * 60.0 / std::f32::consts::TAU
        })
        .sum()
}

/// A wheel's share of the drive (0x821A0390): the back's `split` x 2 over
/// how many back wheels there are, the front's the rest x 2 over theirs.
/// A lone back wheel (a bike's) counts double, so the engine feels twice
/// its rpm.
fn drive_share(front: bool, split: f32, fronts: usize, backs: usize) -> f32 {
    if front {
        (1.0 - split) * 2.0 / fronts.max(1) as f32
    } else {
        split * 2.0 / backs.max(1) as f32
    }
}

/// One wheel's spring as the 360's wheel step (0x8219F510) runs it, with
/// what its set-up (0x8219EF90) gives it: its strength `k` and damp `c`
/// (per kilogram, [`Springs`]), its unloaded length `length` (L = Extra +
/// Exp + Cmp, the wheel's +0xF0) and its length at the last step `prev`
/// (the wheel's +0x08 times L).
///
/// From the 360 code: the set-up starts `prev` at the spring's squeeze
/// length Cmp (+0x08 = Cmp / L; L if L <= 0), not at the length the wheel
/// really has. Each step the ray gives the length now, `cur` = t x (L + r)
/// less r, with r the template's wheel radius ([`Springs::wheel_radius`]),
/// not clamped below 0; the stretching speed is (cur - prev) / dt; the
/// push is mass x (k x (L - cur) - c x speed) (0x8219F6D4), applied only
/// when above 0 (0x8219F6DC) as the impulse push x dt (0x8219F714); then
/// `prev` = cur (0x8219F798). So the first step a wheel is run, if its
/// ground stands closer than Cmp, the damping reads a fast squeeze and
/// kicks it up by c x (Cmp - cur) per wheel: the Fuel and Box Trailers'
/// hop in Xenia trailers3/4 (v_y +2.20 and +2.23), none for the Phoenix.
///
/// A wheel finds ground only once its contact count (the wheel's +0x34)
/// is above 0 (0x8219F62C); else the step pushes nothing and sets `prev`
/// to L (0x8219F798 with L). The set-up zeroes the count (0x8219F224), and
/// it is raised and lowered by an overlap listener (+1 at 0x82198EE8, -1 at
/// 0x82198EF8: its +0x18), which the world's step feeds. So a vehicle's
/// first wheel step, before any world step since it was added, finds no
/// ground, and the next one kicks by c x (L - cur) per wheel: Xenia
/// parkedcar1's Phoenix (-0.15, then +0.475; this gives +0.46), trailers3's
/// Box Trailer (+5.29) and 0xF030B (+5.11). Inferred, not read: that
/// the count is the wheel phantom's overlaps from the world's broad phase,
/// so that one world step must run first; when the 360 builds a vehicle
/// before a world step in its frame, its first wheel step has its ground
/// (prev = Cmp: trailers4's +2.20 and +2.23), which the port, adding
/// vehicles between steps, never does ([`Damper::ready`]).
///
/// Inferred: the push is along the contact's normal (the 360's is VMX),
/// and 0x8262C120 gives the body's mass. Rapier pushes the spring part
/// (`k x (L - cur)`, at least 0) itself; [`damp_wheels`] adds the rest
/// (or takes Rapier's back on a step with no ground of the 360's).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Damper {
    k: f32,
    c: f32,
    length: f32,
    prev: f32,
    /// Its contact count is up: a world step has run since its vehicle
    /// was added.
    ready: bool,
    /// It had ground of the 360's this step: what the car step counts as a
    /// wheel down (0x8219C338 counts the wheels whose contact timer the
    /// step just set to 0.4).
    grounded: bool,
    /// The impulse [`damp_wheels`] gave this step along the contact's
    /// normal (beyond Rapier's spring), N s: [`stand`] takes its level part
    /// off with Rapier's.
    extra: f32,
}

impl Damper {
    /// As the 360's set-up leaves it: `prev` at the squeeze length.
    fn new(k: f32, c: f32, length: f32, squeeze: f32) -> Self {
        Self {
            k,
            c,
            length,
            prev: if length > 0.0 { squeeze } else { length },
            ready: false,
            grounded: false,
            extra: 0.0,
        }
    }

    /// One step with the spring `cur` long (`None` off the ground): the
    /// push per kilogram the 360 gives it (at least 0; m/s² once times
    /// the mass), and the spring part of it alone (at least 0), Rapier's.
    fn step(&mut self, cur: Option<f32>, dt: f32) -> (f32, f32) {
        // No ground of the 360's on its first step ([`Damper::ready`]).
        let ready = std::mem::replace(&mut self.ready, true);
        let Some(cur) = cur.filter(|_| ready) else {
            self.prev = self.length;
            self.grounded = false;
            return (0.0, 0.0);
        };
        self.grounded = true;
        let speed = (cur - self.prev) / dt.max(1e-6);
        self.prev = cur;
        let spring = self.k * (self.length - cur);
        ((spring - self.c * speed).max(0.0), spring.max(0.0))
    }
}

/// Runs each wheel's [`Damper`] after Rapier has cast and sprung it: the
/// difference between the 360's whole push and Rapier's spring part, as
/// an impulse along the contact's normal at the contact.
fn damp_wheels(v: &mut VehicleBody, bodies: &mut r::RigidBodySet, dt: f32) {
    if v.dampers.is_empty() {
        return;
    }
    let Some(body) = bodies.get_mut(v.controller.chassis) else {
        return;
    };
    let mass = body.mass();
    for (w, d) in v.controller.wheels().iter().zip(&mut v.dampers) {
        let ray = w.raycast_info();
        let cur = ray.is_in_contact.then_some(ray.suspension_length);
        let (push, spring) = d.step(cur, dt);
        // Rapier pushed its spring part already (none off the ground).
        // What Rapier really pushed, per kilogram: its spring scaled by one
        // over the contact normal's dot with the spring (clipped at 10 on
        // a steep contact, a kerb's face), which the 360's push hasn't, so
        // the step's whole push is the 360's.
        let rapier = if cur.is_some() {
            w.wheel_suspension_force.min(w.max_suspension_force) / mass.max(1e-6)
        } else {
            0.0
        };
        let _ = spring;
        let extra = (push - rapier) * mass * dt;
        d.extra = extra;
        if extra != 0.0 {
            body.apply_impulse_at_point(
                vector(vec3(ray.contact_normal_ws) * extra),
                ray.contact_point_ws,
                true,
            );
        }
    }
}

/// Works out how well a wheeled vehicle stands on the ground under it
/// ([`Tyres::footing`], from the lean of its wheels' contacts' mean
/// normal) and takes that share of the level part off each spring's push
/// (from the 360 code, 0x8219E020 and 0x8219C27C): on gentle ground its
/// springs push it straight up, so it stands and drives as on the flat,
/// and only nearing its steepest does the ground's lean push it down
/// the hill. Rapier has pushed along the contact normal; this takes the
/// share back at the same point, then moves what is left to the spring's
/// top, where the 360 code pushes (0x8219F510 to 0x8219C27C): a leaning
/// wheel's push turns its vehicle by how far its spring's top is off the
/// centre of mass, not its contact.
fn stand(v: &mut VehicleBody, bodies: &mut r::RigidBodySet, dt: f32) {
    let Some(tyres) = v.tyres else {
        return;
    };
    let wheels = v.controller.wheels();
    // Of the wheels the 360's step gave ground ([`Damper::grounded`]).
    let normals: Vec<Vec3> = wheels
        .iter()
        .enumerate()
        .filter(|(i, _)| v.dampers.get(*i).is_none_or(|d| d.grounded))
        .map(|(_, w)| w.raycast_info())
        .filter(|r| r.is_in_contact)
        .map(|r| vec3(r.contact_normal_ws))
        .collect();
    let strip = v.last_footing;
    if normals.is_empty() {
        v.footing = 0.0;
        v.last_footing = 0.0;
        return;
    }
    let mean = normals.iter().sum::<Vec3>() / normals.len() as f32;
    let tilt = (mean.with_y(0.0).length() / mean.length().max(1e-6))
        .min(1.0)
        .asin();
    v.footing = tyres.footing(tilt);
    v.last_footing = v.footing;
    let Some(body) = bodies.get_mut(v.controller.chassis) else {
        return;
    };
    for (i, w) in wheels.iter().enumerate() {
        let ray = w.raycast_info();
        if !ray.is_in_contact {
            continue;
        }
        // Rapier's spring and the 360's damping ([`damp_wheels`]): the
        // whole push, whose level part comes off by the footing (a damper's
        // first-step kick on a 2-degree slope otherwise threw the dock's
        // trailers 0.15 m/s sideways, q769j).
        let damped = v.dampers.get(i).map_or(0.0, |d| d.extra);
        let push = w.wheel_suspension_force.min(w.max_suspension_force) * dt + damped;
        let normal = vec3(ray.contact_normal_ws);
        let level = normal.with_y(0.0) * push * strip;
        body.apply_impulse_at_point(vector(-level), ray.contact_point_ws, true);
        // The 360 code pushes at the spring's top, not its contact
        // (0x8219F510 hands 0x8219C27C the push and the wheel's +0x48,
        // its hardpoint in the world): what moving it there turns.
        let arm = vec3(ray.hard_point_ws) - vec3(ray.contact_point_ws);
        body.apply_torque_impulse(vector(arm.cross(normal * push - level)), true);
    }
}

/// The water's still level over (`x`, `z`) ([`Physics::water_at`]), from the
/// sea's level and the water heights.
fn water_over(
    sea: Option<f32>,
    heights: Option<&m2_assets::water::WaterHeights>,
    x: f32,
    z: f32,
) -> Option<f32> {
    let sea = sea.filter(|_| !heights.is_some_and(|w| w.dry(x, z)));
    match (sea, heights.and_then(|w| w.surface(x, z))) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Floats an intact boat on its four springs as the 360 code does
/// ([`BoatFloat`]; 0x82199548, 0x8219A390 and 0x82199EA8) on water of
/// still level `water` at each world (x, z), the sea's or a river's or
/// pool's, after `time` seconds (`None`: still water, for tests). Each spring eases toward the highest
/// water it samples at its own points ([`float_water`]). Returns the
/// share of its springs whose bottoms are under the water.
fn float_hull(
    hull: &mut Hull,
    b: &mut r::RigidBody,
    water: impl Fn(f32, f32) -> f32,
    time: Option<f32>,
    touched: bool,
    dt: f32,
) -> f32 {
    use crate::tuning::ease;
    // How long since its hull touched anything solid, or how long it
    // has (0x821999E0).
    if touched {
        hull.touching += dt;
        hull.clear = 0.0;
    } else {
        hull.clear += dt;
        hull.touching = 0.0;
    }
    let f = hull.water.float;
    let c = hull.controls;
    let turn = Quat::from_array(b.position().rotation.to_array());
    let at = vec3(b.position().translation);
    let (up, bow) = (turn * Vec3::Y, turn * Vec3::Z);
    let velocity = vec3(b.linvel());
    let speed = velocity.length();
    let ahead = velocity.dot(bow);
    let share = |v: f32, of: f32| if of > 1e-4 { (v / of).min(1.0) } else { 1.0 };
    // Its helm, the way it is asked (positive to port, as the alpha's
    // and the 360 code's own messages have it) or backwards backing up.
    let backing = ahead < -(f.reverse * 0.25).min(10.0 / 3.6);
    let asked = c.steer.clamp(-1.0, 1.0) * if backing { -1.0 } else { 1.0 };
    let keep = if asked * asked >= 1e-4 {
        f.steer_inertia
    } else {
        f.steer_release
    };
    hull.helm = ease(hull.helm, asked, keep, dt);
    let lean = (1.0 - f.steer_loss * share(speed, f.top)) * hull.helm * share(speed, f.low_speed);
    hull.lean = ease(hull.lean, lean, f.roll_inertia, dt);
    let throttle = if c.parked {
        0.0
    } else {
        c.throttle.clamp(-1.0, 1.0)
    };
    let mass = b.mass();
    // Its brake and engine (0x82199B08). Its two pedals, the throttle
    // ahead and the brake (the alpha's throttle back), and its handbrake
    // (the alpha's brake): held, at once; let go, eased off keeping
    // `HandBrakeInertia`.
    let w = hull.water;
    let (pedal, brake) = (throttle.max(0.0), (-throttle).max(0.0));
    let held = if c.brake && !c.parked { 1.0 } else { 0.0 };
    hull.handbrake = if held > hull.handbrake {
        held
    } else {
        ease(hull.handbrake, held, f.handbrake_inertia, dt)
    };
    let handbrake = hull.handbrake;
    // Its bow lift toward its throttle ahead, held down by its handbrake.
    let lifting = pedal * (1.0 - handbrake);
    hull.lift = if lifting < hull.lift {
        ease(hull.lift, lifting, f.pitch_down_inertia, dt)
    } else {
        (hull.lift + f.pitch_up * dt).min(lifting)
    };
    // Going faster than 2 km/h, its brake slows it steadily, by its
    // `BrakeDrag` m/s² as much as it sits in the water: going ahead its
    // brake pedal, backing up its throttle.
    if (ahead * 3.6).powi(2) > 4.0 {
        let k = w.brake * hull.water_share * mass * dt;
        let push = if backing { pedal * k } else { -brake * k };
        b.apply_impulse(vector(bow * push), true);
    }
    // Upright, its engine's throttle eases toward the pedals' difference
    // (keeping `EngineInertia`); it pulls |that| x its curve at its speed
    // (of its top ahead, of its reverse top backing up) x its torque
    // (reverse torque when not ahead) x 200, N, x the pedals' difference
    // again, along its flat heading, as much as it sits in the water, so
    // long as it is under its top speed or pulling against its motion
    // (0x82198F08).
    let pedals = pedal - brake;
    let going_at = (ahead / if backing { -f.reverse } else { f.top }).min(1.0);
    if up.y >= 0.0 {
        hull.engine = ease(hull.engine, pedals, f.engine_inertia, dt).clamp(-1.0, 1.0);
        let e = hull.engine;
        let curve = [
            (0.0, w.curve[0]),
            (f.curve_at.0, w.curve[1]),
            (f.curve_at.1, w.curve[2]),
            (1.0, w.curve[3]),
        ];
        let torque = if e <= 0.0 { w.torque.1 } else { w.torque.0 };
        let pull = e.abs() * track_push(curve, going_at) * torque * 200.0;
        if going_at < 1.0 || pedals * ahead < 0.0 {
            // The first 1/8 s after a hit, by its `EngineTorqueMultiAtCollision`.
            let hit = if hull.clear < 0.125 {
                f.hit_torque
            } else {
                1.0
            };
            let push = pull * hit * (1.0 - handbrake) * hull.water_share * pedals * dt;
            b.apply_impulse(vector(bow.with_y(0.0) * push), true);
        }
    }
    let going = if f.top > 1e-4 {
        (ahead / f.top).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let spring = f.spring(going);
    let length = f.length(going);
    // Its helm turns it (0x8219A390), as much as it sits in the water
    // (its water share as the last step left it) or, out of it, by its
    // air control: about the world's up, by mass x step x 10 x its helm x
    // (its steering, less its high-speed loss, as fast as it goes up to
    // its low-speed limit; its handbrake's boost x its engine's throttle
    // squared x its handbrake; its no-speed steering x its engine's
    // throttle ahead x the throttle asked, held off by its handbrake and
    // gone by its low-speed limit; its low-speed
    // steering under a quarter of its reverse top speed, 10 km/h at
    // most), less its high-speed loss again.
    let slow = share(speed, f.low_speed);
    let loss = 1.0 - f.steer_loss * share(speed, f.top);
    let crawling = speed < (f.reverse * 0.25).min(10.0 / 3.6);
    let e = hull.engine;
    let reach = f.steering * loss * slow
        + f.handbrake_boost * e * e * slow * handbrake
        + f.no_speed_steering * e.max(0.0) * pedal * (1.0 - handbrake) * (1.0 - slow)
        + if crawling { f.low_speed_steering } else { 0.0 };
    let air = if touched { 0.0 } else { f.air_steering * 0.1 };
    let wetness = hull.water_share + (1.0 - hull.water_share) * air;
    let yaw = reach * hull.helm * loss * mass * wetness * 10.0 * dt;
    b.apply_torque_impulse(vector(Vec3::Y * yaw), true);
    // Its springs (0x82199EA8), each push then scaled by its water share:
    // eased (keeping 0.95 a 1/60 s) toward 1 while any spring is in the
    // water, else 0 (0x8219A248); none of them turns it about the up.
    let mut pushes = [(Vec3::ZERO, 0.0f32); 4];
    let mut wet = 0.0;
    let mut deeps = 0.0;
    for (i, &(corner, lean, lift)) in hull.springs.iter().enumerate() {
        let bottom = (at + turn * corner.with_y(spring.start)).y - up.y * length;
        let under = float_water(&hull.springs, i, f.samples, at, turn, &water, time);
        let stood = hull.wet[i].map_or(under, |w| ease(w, under, f.smoothing, dt));
        hull.wet[i] = Some(stood);
        let over = stood + lean * hull.lean + lift * hull.lift - bottom;
        let deep = if length > 1e-4 {
            (over / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        deeps += deep;
        let point = at + turn * corner;
        let rising = vec3(b.velocity_at_point(vector(point))).y;
        let push = ((over * spring.strength).max(0.0) - rising * deep * spring.damping) * mass * dt;
        if over > 0.0 {
            wet += 0.25;
        }
        pushes[i] = (point, push.max(0.0));
    }
    let target = if deeps * 0.25 > 0.0 { 1.0 } else { 0.0 };
    hull.water_share = ease(hull.water_share, target, 0.95, dt);
    let spin = vec3(b.angvel()).y;
    for (point, push) in pushes {
        if push > 0.0 {
            b.apply_impulse_at_point(
                vector(Vec3::Y * push * hull.water_share),
                vector(point),
                true,
            );
        }
    }
    let w = vec3(b.angvel());
    b.set_angvel(vector(w.with_y(spin)), true);
    // Its spin about its own roll, pitch and yaw axes dies down by its
    // damping of each, x its mass x step, as much as it sits in the water
    // (0x8219ABE8).
    let w = vec3(b.angvel());
    let x = turn * Vec3::X;
    let [roll, pitch, yaw] = f.ang_damp;
    let damp = bow * (roll * w.dot(bow)) + x * (pitch * w.dot(x)) + up * (yaw * w.dot(up));
    b.apply_torque_impulse(vector(-damp * mass * dt * hull.water_share), true);
    // Just after a hit, or out of the water and not on anything long,
    // it loses its roll: all of it at `CollisionStabilization` 1, less
    // as the hit grows old (from 1.5 s on), and less below its low-speed
    // limit; afloat and clear of things, or touching them past 0.2 s, that
    // eases away (keeping 0.9 a 1/60 s; 0x8219A7xx).
    let calm = (hull.water_share > 0.5 && hull.clear > 0.2) || hull.touching > 0.2;
    hull.stabilise = if calm {
        ease(hull.stabilise, 0.0, 0.9, dt)
    } else {
        let old = ((hull.clear - 1.5) * 2.003_48).clamp(0.0, 1.0);
        (f.stabilization * (1.0 - old) * slow).min(1.0)
    };
    let w = vec3(b.angvel());
    b.set_angvel(vector(w - bow * (w.dot(bow) * hull.stabilise)), true);
    wet
}

/// The water float `i` of `springs` ([`Hull`]) stands in, its boat at
/// `at` turned `turn`, on water of still level `level` at each world
/// (x, z), after `time` seconds (`None`: still water), as
/// `Boat_HighestWaterOnGrid` (0x82199D40, from 0x82199548) finds it:
/// the highest [`crate::sea::surface`] over a grid of `samples`
/// points across and along, from the float inward, each step of the
/// boat's own across and along a half of its beam or length over one
/// fewer than the points (one point: the float's own place). The level is
/// asked for at each point, as each probe there asks `Water_HeightAt`
/// (0x821D15A0) for its own. Every probe is 100 m under the float, so
/// none is refused as above the water.
fn float_water(
    springs: &[(Vec3, f32, f32); 4],
    i: usize,
    samples: (u32, u32),
    at: Vec3,
    turn: Quat,
    level: impl Fn(f32, f32) -> f32,
    time: Option<f32>,
) -> f32 {
    let corner = springs[i].0;
    let beam = springs[1].0.x - springs[0].0.x;
    let length = springs[0].0.z - springs[2].0.z;
    // Inward: port floats (low x) step to starboard, bow floats (high z)
    // step aft.
    let across = if i.is_multiple_of(2) { 1.0 } else { -1.0 };
    let along = if i < 2 { -1.0 } else { 1.0 };
    let step = |n: u32, half: f32, sign: f32, axis: Vec3| {
        if n < 2 {
            Vec3::ZERO
        } else {
            turn * axis * (half * 0.5 * sign / (n - 1) as f32)
        }
    };
    let (n, m) = (samples.0.max(1), samples.1.max(1));
    let (dx, dz) = (
        step(n, beam, across, Vec3::X),
        step(m, length, along, Vec3::Z),
    );
    let origin = at + turn * corner;
    let mut highest = f32::MIN;
    for a in 0..n {
        for c in 0..m {
            let p = origin + dx * a as f32 + dz * c as f32;
            let still = level(p.x, p.z);
            highest = highest.max(time.map_or(still, |t| crate::sea::surface(still, p.x, p.z, t)));
        }
    }
    highest
}

/// An intact boat's velocity after the water's drag for a step `dt`, as
/// the 360 code drags it (0x8219A5E0, from 0x8219A9D4): along each of
/// its own axes (its hull turned `turn`), its velocity along it x its
/// template's drag that way (`WaterDragFwd`, `WaterDragSide`,
/// `WaterDragUp`), against the motion, x the step x its share of the
/// water (an impulse of that x its mass, so a change in velocity of it).
/// On its handbrake the level part of the drag across it is lifted by its
/// `HandBrakeAntiSideDrag` x its handbrake x its share of its top speed
/// (0x8219A9F0), and its `HandBrakeMomentumKeep` x its handbrake x the
/// size of the drag across it left x the step x its share of the water
/// pushes it along its level ahead, never down (0x8219AB4C). Neither is
/// held to a range there.
fn boat_drag(hull: &Hull, turn: Quat, velocity: Vec3, dt: f32) -> Vec3 {
    let (w, f) = (hull.water, hull.water.float);
    let (x, y, z) = (turn * Vec3::X, turn * Vec3::Y, turn * Vec3::Z);
    let gone = if f.top > 1e-4 {
        (velocity.length() / f.top).min(1.0)
    } else {
        1.0
    };
    let lift = f.anti_side_drag * hull.handbrake * gone;
    let mut across = x * (w.drag[1] * velocity.dot(x));
    across -= across.with_y(0.0) * lift;
    let drag = z * (w.drag[0] * velocity.dot(z)) + across + y * (w.drag[2] * velocity.dot(y));
    let share = hull.water_share;
    let keep = f.momentum_keep * hull.handbrake * across.length() * dt * share;
    let push = (z.with_y(0.0) * keep).with_y(0.0);
    velocity - drag * dt * share + push
}

/// Pushes a wheeled vehicle along and across with each of its axles as
/// the 360 code does ([`Tyres`]; from the 360 code, at 0x8219C118 and
/// 0x821A08D8): at the mean, over its wheels on the ground, of a point
/// [`Tyres::sway`] of the way from each spring's top to its contact, by
/// mass x step x (its coefficient along x the velocity there along its
/// wheels clamped to +-1 m/s, along them, plus its coefficient across x
/// the level velocity across them, across them, level), both against the
/// motion and scaled by the share of the vehicle's wheels on the ground
/// and of the axle's. Its engine's pull (the alpha's, along its wheels,
/// for each wheel on the ground) is pushed there too. The front axle's
/// wheels point as they steer.
fn push_axles(v: &VehicleBody, bodies: &mut r::RigidBodySet, dt: f32) {
    let Some(tyres) = v.tyres else {
        return;
    };
    let Some(body) = bodies.get_mut(v.controller.chassis) else {
        return;
    };
    let wheels = v.controller.wheels();
    let down = wheels
        .iter()
        .filter(|w| w.raycast_info().is_in_contact)
        .count();
    if down == 0 {
        return;
    }
    let share = down as f32 / wheels.len() as f32;
    let turn = Quat::from_array(body.position().rotation.to_array());
    let (side, ahead, up) = (turn * Vec3::X, turn * Vec3::Z, turn * Vec3::Y);
    let fast = (vec3(body.linvel()).with_y(0.0).length() / v.top.max(0.1)).min(1.0);
    let sway = tyres.sway(fast, side.y);
    // Just after another car strikes it, its axles hold it less
    // ([`PitTuning::grip`]).
    let grip = v.pit.map_or([1.0; 2], |p| p.grip());
    for ((axle, front), grip) in v.axles.iter().zip([true, false]).zip(grip) {
        let on: Vec<_> = wheels
            .iter()
            .zip(&v.steers)
            .filter(|(_, s)| **s == front)
            .map(|(w, _)| w)
            .collect();
        let grounded: Vec<_> = on
            .iter()
            .filter(|w| w.raycast_info().is_in_contact)
            .collect();
        if grounded.is_empty() {
            continue;
        }
        let at = grounded
            .iter()
            .map(|w| {
                let ray = w.raycast_info();
                let top = vec3(ray.hard_point_ws);
                top + (vec3(ray.contact_point_ws) - top) * sway
            })
            .sum::<Vec3>()
            / grounded.len() as f32;
        let steered = if front {
            Quat::from_axis_angle(up, v.steering)
        } else {
            Quat::IDENTITY
        };
        let (along, across) = (steered * ahead, steered * side);
        let level = across.with_y(0.0);
        let k = share * grounded.len() as f32 / on.len() as f32;
        let velocity = vec3(body.velocity_at_point(vector(at)));
        let (slow, slide) = if axle.hold {
            // What stops it there (its axles sharing its mass), up to
            // its coefficients.
            let stop = |v: f32, most: f32| (v / (2.0 * dt)).clamp(-most, most);
            (
                stop(velocity.dot(along), axle.along * k),
                stop(velocity.dot(level), axle.across * k),
            )
        } else {
            (
                axle.along * k * velocity.dot(along).clamp(-1.0, 1.0),
                axle.across * k * velocity.dot(level),
            )
        };
        let push = -(along * slow + level * slide) * v.mass * dt * grip;
        body.apply_impulse_at_point(vector(push), vector(at), true);
    }
}

/// Drives a wheeled vehicle a player's character is aboard as its engine
/// turns its wheels (one with none: [`push_unridden`]; [`Physics::drive`]
/// sets the torque; from the 360 code, 0x8219CAE8 to 0x8219CDEC): each
/// wheel on the ground pushes with its share of the torque over its
/// template radius ([`EngineTuning::wheel_radius`]; 0x8219CAE8 divides
/// by the wheel's +0x108), along the way it points; each axle sums its wheels' pushes and
/// pushes along their mean way at their contacts' mean, by how well it
/// stands ([`Tyres::footing`]).
fn drive_axles(v: &VehicleBody, bodies: &mut r::RigidBodySet, dt: f32) {
    let Some(e) = v.engine.filter(|_| v.tyres.is_some() && v.drive != 0.0) else {
        return;
    };
    // Its engine's push is held at 0 while a strike's timer runs, as the
    // 360's is with no player aboard ([`push_unridden`]). Inferred here:
    // no read of the timer was found in 0x8219C7A8, the 360's push of a
    // player's car.
    if v.pit.is_some_and(|p| !PitTuning::pushes(p.left)) {
        return;
    }
    let Some(body) = bodies.get_mut(v.controller.chassis) else {
        return;
    };
    let turn = Quat::from_array(body.position().rotation.to_array());
    let (ahead, up) = (turn * Vec3::Z, turn * Vec3::Y);
    let count = |front: bool| v.steers.iter().filter(|&&s| s == front).count().max(1) as f32;
    for front in [true, false] {
        let share = if front {
            (1.0 - e.split) * 2.0 / count(true)
        } else {
            e.split * 2.0 / count(false)
        };
        let way = if front {
            Quat::from_axis_angle(up, v.steering) * ahead
        } else {
            ahead
        };
        let grounded: Vec<_> = v
            .controller
            .wheels()
            .iter()
            .zip(&v.steers)
            .filter(|(w, s)| **s == front && w.raycast_info().is_in_contact)
            .map(|(w, _)| w)
            .collect();
        if grounded.is_empty() || share == 0.0 {
            continue;
        }
        let pull: f32 = grounded
            .iter()
            .map(|_| share * v.drive / e.wheel_radius(front))
            .sum();
        let at = grounded
            .iter()
            .map(|w| vec3(w.raycast_info().contact_point_ws))
            .sum::<Vec3>()
            / grounded.len() as f32;
        let push = way * pull * v.footing * dt;
        body.apply_impulse_at_point(vector(push), vector(at), true);
    }
}

/// Pushes a wheeled vehicle no player's character is aboard with its engine
/// ([`Physics::drive`] sets the push). From the 360 code (0x8219C518, which
/// the car's step 0x8219EBF0 runs in place of 0x8219C7A8 when its vtable
/// +0x30 says no player is aboard, 0x8219EDA0..0x8219EDF4): its body's mass
/// x the push x how well it stands ([`Tyres::footing`]) x the step, along
/// its hull's ahead axis, on a line through its centre of mass, so it turns
/// nothing. Nothing while a strike's timer runs ([`PitTuning::pushes`];
/// 0x8219C6D4..0x8219C70C).
fn push_unridden(v: &VehicleBody, bodies: &mut r::RigidBodySet, dt: f32) {
    if v.unridden == 0.0 || v.pit.is_some_and(|p| !PitTuning::pushes(p.left)) {
        return;
    }
    let Some(body) = bodies.get_mut(v.controller.chassis) else {
        return;
    };
    let ahead = Quat::from_array(body.position().rotation.to_array()) * Vec3::Z;
    let push = ahead * (body.mass() * v.unridden * v.footing * dt);
    body.apply_impulse(vector(push), true);
}

/// What [`steady_player_car`] reads of a car's inputs, as its axles have
/// them: its steering (left positive), throttle, brake (0 to 1 each) and
/// handbrake.
#[derive(Clone, Copy, Debug, Default)]
struct PlayerAsked {
    steer: f32,
    open: f32,
    pressed: f32,
    held: bool,
}

/// Steadies and turns a car or motorbike a player's character is aboard, a
/// step `dt`, after its axles have pushed it (from the 360 code,
/// 0x8219D0B8; [`PlayerCar`]). With at least half its wheels on the ground:
///
/// - braking hard (over 0.9) in a forward gear, its spin about the vertical
///   gains its steering x its speed (at most 20 km/h) x 0.025 a second;
/// - it is slowed along its ahead axis and its spin is damped about each of
///   its own axes;
/// - its boost turns it about the ground's normal the way it is steered.
///
/// Not here: what the 360 code does in it while it slides on the handbrake
/// (its +0x50 over 0.1: pushes, a turn, and less damping about its up
/// axis), as the port has no such slide; and its `GravityFactor`, which the
/// step adds for every car.
fn steady_player_car(v: &mut VehicleBody, bodies: &mut r::RigidBodySet, dt: f32) {
    let Some(t) = v.player_car.filter(|_| v.player_aboard) else {
        return;
    };
    let Some(body) = bodies.get_mut(v.controller.chassis) else {
        return;
    };
    let wheels = v.controller.wheels();
    let normals: Vec<Vec3> = wheels
        .iter()
        .filter(|w| w.raycast_info().is_in_contact)
        .map(|w| vec3(w.raycast_info().contact_normal_ws))
        .collect();
    if normals.is_empty() || normals.len() < wheels.len() / 2 {
        return;
    }
    let speed = level_speed(body);
    let quick = t.quick(speed);
    let forward = v.gearbox.gear != 0;
    if v.asked.pressed > 0.9 && forward {
        let gain = v.asked.steer * (speed * 3.6).min(20.0) * 0.025 * dt;
        body.set_angvel(body.angvel() + r::Vector::Y * gain, true);
    }
    let turn = Quat::from_array(body.position().rotation.to_array());
    let (side, up, ahead) = (turn * Vec3::X, turn * Vec3::Y, turn * Vec3::Z);
    let slow = ahead * -(t.ahead_damp * vec3(body.linvel()).dot(ahead));
    body.apply_impulse(vector(slow * v.mass * dt), true);
    let spin = vec3(body.angvel());
    let [x, y, z] = t.spin_damp;
    let damp =
        side * (x * spin.dot(side)) + up * (y * spin.dot(up)) + ahead * (z * spin.dot(ahead));
    let on = forward
        && !v.asked.held
        && v.asked.pressed == 0.0
        && normals.len() == wheels.len()
        && v.footing >= 1.0;
    v.boost = t.boost(v.boost, on, v.asked.open * v.asked.steer, speed, dt);
    let normal = normals.iter().sum::<Vec3>() / normals.len() as f32;
    let push = normal * (t.steer_boost * v.boost) - damp * quick;
    body.apply_torque_impulse(vector(push * v.mass * dt), true);
}

/// Queries that see everything but ragdolls, rubble and vehicles' own
/// shapes (their hulls stand for them).
fn solid<'a>() -> r::QueryFilter<'a> {
    r::QueryFilter::default().groups(r::InteractionGroups::new(
        r::Group::ALL,
        r::Group::ALL
            .difference(RAGDOLL)
            .difference(RUBBLE)
            .difference(BED)
            .difference(LEAVES)
            .difference(DECK),
        r::InteractionTestMode::And,
    ))
}

/// What a person is stood on when put down ([`Physics::cast_ray_footing`]):
/// what [`solid`] sees, with a boat's decks for its hull ([`DECK`],
/// [`BOAT_HULL`]), as her steps meet them ([`walkers`]).
fn footing<'a>() -> r::QueryFilter<'a> {
    r::QueryFilter::default().groups(r::InteractionGroups::new(
        r::Group::ALL,
        r::Group::ALL
            .difference(RAGDOLL)
            .difference(RUBBLE)
            .difference(BED)
            .difference(LEAVES)
            .difference(BOAT_HULL),
        r::InteractionTestMode::And,
    ))
}

/// What a path search's queries and AI sight lines see: what [`solid`]
/// does, and leaves ([`CollisionShape::leaves`]: layer 19 is in
/// [`PATH_MASK`](collision_layers::PATH_MASK) and
/// [`SIGHT_MASK`](collision_layers::SIGHT_MASK)).
fn paths<'a>() -> r::QueryFilter<'a> {
    r::QueryFilter::default().groups(r::InteractionGroups::new(
        r::Group::ALL,
        r::Group::ALL
            .difference(RAGDOLL)
            .difference(RUBBLE)
            .difference(BED)
            .difference(DECK),
        r::InteractionTestMode::And,
    ))
}

/// Queries that see only leaves ([`CollisionShape::leaves`]).
fn leaves_only<'a>() -> r::QueryFilter<'a> {
    r::QueryFilter::default().groups(r::InteractionGroups::new(
        r::Group::ALL,
        LEAVES,
        r::InteractionTestMode::And,
    ))
}

/// What a person's steps meet ([`Physics::move_character`]): what
/// [`solid`] does, and leaves. From the 360 code: the world's filter
/// (0x82164A58, [`collision_layers::FILTER`]) has a person's proxy, layer
/// 21, meet leaves, layer 19, and layer 19 meet 21, so a hedge or a bush
/// stands in her way as a wall does.
fn walkers<'a>() -> r::QueryFilter<'a> {
    // The same groups as a path search's: leaves on top of what is solid;
    // a boat's decks for its hull ([`BOAT_HULL`], [`DECK`]).
    r::QueryFilter::default().groups(r::InteractionGroups::new(
        r::Group::ALL,
        r::Group::ALL
            .difference(RAGDOLL)
            .difference(RUBBLE)
            .difference(BED)
            .difference(BOAT_HULL),
        r::InteractionTestMode::And,
    ))
}

/// Queries that see what a wheel stands on: everything but ragdolls,
/// loose pieces, rubble, goods and beds.
fn ground<'a>() -> r::QueryFilter<'a> {
    r::QueryFilter::default().groups(r::InteractionGroups::new(
        r::Group::ALL,
        r::Group::ALL
            .difference(RAGDOLL)
            .difference(DEBRIS)
            .difference(RUBBLE)
            .difference(CARGO)
            .difference(BED)
            .difference(GHOST)
            .difference(LEAVES)
            .difference(DECK),
        r::InteractionTestMode::And,
    ))
}

/// The hulls of other vehicles (bodies that are `vehicle`) that the start of
/// one of `car`'s wheel rays is inside. Its wheels don't stand on them.
///
/// From the 360 code: a wheel's ray (0x8219F2D0) is cast against other cars
/// too (its layer 26 meets their 8, 9 and 11, table 0x82164A58), but the cast
/// against a convex hull (0x8260B550) only takes a side the ray comes in by,
/// so one that starts inside doesn't hit. Rapier's gives a hit at 0 m, which
/// pressed the spring right up: cars that had driven into each other's sides
/// were pushed 2 to 3 m off the ground.
///
/// Approximated: a hull around one wheel's start is left out for all of the
/// car's wheels, as Rapier casts them with one filter. Invented: two cars that
/// met head on too fast for the level push ([`HeadOn::Fast`]) still stand on
/// each other so. The original threw a car in every such hit and the port's
/// solver only in some, fewer without this push.
fn hulls_around_wheels(
    w: &r::PhysicsWorld,
    car: &DynamicRayCastVehicleController,
    vehicle: impl Fn(r::RigidBodyHandle) -> bool,
) -> Vec<r::ColliderHandle> {
    let Some(pose) = w.bodies.get(car.chassis).map(|b| *b.position()) else {
        return Vec::new();
    };
    let theirs = |_: r::ColliderHandle, c: &r::Collider| c.parent().is_some_and(&vehicle);
    let queries = w.broad_phase.as_query_pipeline(
        w.narrow_phase.query_dispatcher(),
        &w.bodies,
        &w.colliders,
        ground().exclude_rigid_body(car.chassis).predicate(&theirs),
    );
    let starts = (car.wheels().iter()).map(|x| pose * x.chassis_connection_point_cs);
    let mut around: Vec<_> = starts
        .flat_map(|at| queries.intersect_point(at))
        .map(|(h, _)| h)
        .collect();
    around.dedup();
    around
}

/// Shortest bone a ragdoll gives a limb, metres (fingers and face bones
/// are shorter and ride along).
const RAGDOLL_BONE: (f32, f32) = (0.07, 0.7);

/// A ragdoll in the physics world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RagdollId(usize);

/// A loose piece ([`Physics::add_debris`]) coming onto a ragdoll's bone:
/// what the 360's collision event records for it (0x82162BB8), for the
/// crush step ([`crate::crush`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DebrisHit {
    pub debris: DebrisId,
    /// The crash's size ([`crate::durability::crash_size`]) by the two
    /// bodies' masses and how fast they closed.
    pub size: f32,
    /// The contact normal, pointing from the bone to the piece.
    pub normal: Vec3,
    /// How fast they closed along the normal, m/s.
    pub closing: f32,
    /// The piece's and the bone's velocities, m/s.
    pub velocity: [Vec3; 2],
}

/// A body gone limp: a rigid body per limb, joined where the skeleton's
/// bones meet; nodes without one keep their place under their parent as
/// it was when it went limp.
struct Ragdoll {
    parents: Vec<Option<usize>>,
    /// Each node's transform from its parent (world for the roots) when
    /// it went limp.
    locals: Vec<Mat4>,
    bodies: Vec<Option<r::RigidBodyHandle>>,
    /// The roots follow the first limb: (root, limb, root from limb).
    roots: Vec<(usize, usize, Mat4)>,
    /// The joints' handles, where they carry limits (a ragdoll built from
    /// the game's, [`Physics::add_asset_ragdoll`]).
    joint_handles: Vec<r::ImpulseJointHandle>,
    /// Seconds since it went limp, for its first heavier fall
    /// ([`crate::ragdoll_launch::heavy_gravity`], the game's ragdoll only).
    age: f32,
    /// The loose pieces ([`DebrisId`]) its bones touched at the last
    /// [`Physics::ragdoll_debris_hits`], so a touch is told once.
    debris_touching: Vec<usize>,
    /// Seconds since its joint motors went on, while on
    /// ([`Physics::power_ragdoll`]).
    powered: Option<f32>,
    /// Updates in a row it has touched something.
    touches: u32,
    /// Its pelvis node (0xFAEFB386), the tumble's pivot.
    pelvis: Option<usize>,
    /// Each limb's stillness, as [`bodies`](Self::bodies)
    /// ([`Physics::rest_ragdolls`]).
    rests: Vec<Rest>,
    /// Each limb's body frame in its node's ([`Physics::add_asset_ragdoll`]:
    /// the bone's bind against the node's); empty, every one the node's.
    offsets: Vec<Mat4>,
}

/// How often a fast-mover sweep looks: on one call in three (from the
/// 360 code, 0x821A0E90's counter 0, 1, 2).
pub const SWEEP_PERIOD: u32 = 3;
/// How far ahead a sweep looks, as a share of a step's move (0x820F9644).
pub const SWEEP_AHEAD: f32 = 3.75;
/// A sweep's size: this share of its body's thinnest extent (0x820D9EDC).
pub const SWEEP_SIZE: f32 = 0.5;

/// A body's fast-mover sweep (anti-tunnelling).
///
/// From the 360 code. Each object rebuild (0x821831B0) gives each of its
/// bodies a sweep (0x82183FC8 -> 0x821A0A78), sized at half the smallest
/// side of the body's box ([`SWEEP_SIZE`]). Its update (0x821A0E90)
/// looks on one call in three ([`SWEEP_PERIOD`]): when the body's speed x
/// the step x [`SWEEP_AHEAD`] is over its size (and over 0), and it has
/// moved less than 10 m (squared 100, 0x820D9F18) since it last looked,
/// it casts from there to where it is and keeps the plane it hits, which
/// its step (0x821A0C00) then keeps the body's next move from crossing.
/// Otherwise it keeps nothing, and the body moves freely.
///
/// Inferred: Rapier's continuous collision stands in for the cast and the
/// plane limit (vector code not decoded), switched on for a body only
/// while its sweep's rule says it is moving fast enough to look, and
/// decided on the same one call in three.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    /// Metres.
    pub size: f32,
    /// Calls since it last looked.
    pub count: u32,
}

impl Sweep {
    /// A sweep for a body whose box is `extents` (metres, each side).
    pub fn of(extents: Vec3) -> Self {
        Self {
            size: SWEEP_SIZE * extents.min_element().max(0.0),
            count: 0,
        }
    }

    /// Whether a body moving at `speed` (m/s) over steps of `dt` seconds
    /// is fast enough for it to look.
    pub fn looks(&self, speed: f32, dt: f32) -> bool {
        let ahead = speed * dt * SWEEP_AHEAD;
        ahead > self.size && ahead > 0.0
    }

    /// One call: `Some(fast)` on the call it decides (the first, and one
    /// in [`SWEEP_PERIOD`] after), `None` between.
    pub fn call(&mut self, speed: f32, dt: f32) -> Option<bool> {
        let decide = self.count == 0;
        self.count = (self.count + 1) % SWEEP_PERIOD;
        decide.then(|| self.looks(speed, dt))
    }
}

/// The landing clearance shape's height and skin, metres (from the 360
/// code: 0x820BB468 and 0x82B43174, [`Physics::disc_meets_below`]).
pub const LANDING_DISC_HEIGHT: f32 = 0.1;
pub const LANDING_DISC_SKIN: f32 = 0.05;

/// The physics world.
pub struct Physics {
    /// The mass changer's factor on a loose body a car touches
    /// ([`CAR_MASS_CHANGE`]; 1.0 turns it off, for tests).
    car_mass_change: f32,
    /// The bodies of fake physics props ([`Physics::set_debris_fake`]).
    fakes: HashSet<r::RigidBodyHandle>,
    /// Those of fake physics props riding as goods
    /// ([`Physics::set_cargo_fake`]).
    fake_goods: HashSet<r::RigidBodyHandle>,
    /// The cars meeting head on.
    head_ons: HeadOns,
    /// The wheels' easing, one for the whole game ([`ease_axles`]): unset
    /// until the first wheeled vehicle drives.
    wheel_ease: Option<f32>,
    world: r::PhysicsWorld,
    statics: HashMap<StaticKey, r::ColliderHandle>,
    /// The terrain cells' shapes, shared with the snapshots
    /// ([`Physics::ground_snapshot`]).
    cells: ground_snapshot::Cells,
    /// Every terrain cell there is ([`Physics::set_terrain_cells`]).
    known_cells: ground_snapshot::Known,
    /// What each static collider belongs to.
    keys: HashMap<r::ColliderHandle, StaticKey>,
    /// What each static's triangles are made of ([`CollisionShape::surfaces`]).
    surfaces: HashMap<r::ColliderHandle, CollisionShape>,
    /// What of a static a path search does not see in full ([`PathSolid`]).
    path_solid: HashMap<r::ColliderHandle, PathSolid>,
    /// Fixed models' triangles a ragdoll passes through
    /// ([`CollisionShape::off_ragdoll`]), by collider.
    off_ragdoll: HashMap<r::ColliderHandle, Arc<[(u32, u32)]>>,
    /// The vehicles' bumper shapes ([`VehicleSpec::bumpers`]).
    bumpers: HashSet<r::ColliderHandle>,
    /// The fixed models built as props ([`Physics::add_static_as`]): what
    /// of the fixed world a bumper meets.
    fixed_props: HashSet<r::ColliderHandle>,
    /// Each static's shapes no vehicle meets ([Ghost]).
    ghosts: HashMap<StaticKey, r::ColliderHandle>,
    /// Each static's box as a path search sizes it up ([CollisionShape::entity_box]).
    boxes: HashMap<StaticKey, (Vec3, Vec3)>,
    /// The pieces of one broken model ([`Physics::group_debris`]): each
    /// piece's body to the model's place and all its pieces' bodies.
    debris_groups: HashMap<r::RigidBodyHandle, (r::Pose, Arc<[r::RigidBodyHandle]>)>,
    /// Each static's leaves ([`CollisionShape::leaves`]).
    leaf_colliders: HashMap<StaticKey, r::ColliderHandle>,
    /// Models' collision split by a preset other than the building's
    /// ([`Physics::add_static_as`]), by their source and preset.
    preset_shapes: PresetShapes,
    controller: KinematicCharacterController,
    vehicles: Vec<Option<VehicleBody>>,
    ragdolls: Vec<Option<Ragdoll>>,
    /// The fast-mover sweep of each body made with one
    /// ([`Physics::sweep_fast_movers`]), by body.
    sweeps: HashMap<r::RigidBodyHandle, Sweep>,
    /// The game's human ragdoll ([`Physics::set_human_ragdoll`]): every
    /// person's bodies and joints, where loaded.
    human_ragdoll: Option<std::sync::Arc<m2_assets::ragdoll::HumanRagdoll>>,
    /// Loose props' pieces, oldest first.
    debris: Vec<Option<r::RigidBodyHandle>>,
    /// Loose pieces taken away out of the world, not yet asked for.
    out_of_world: Vec<DebrisId>,
    /// The loose pieces' and ragdoll bones' velocities as the last step
    /// began, for how fast a contact closed ([`Physics::ragdoll_debris_hits`]).
    velocity_before: HashMap<r::RigidBodyHandle, Vec3>,
    /// The last system group given out ([`Physics::new_system`]).
    next_system: u16,
    /// People's pushes on moving bodies, met in
    /// [`move_character`](Self::move_character) and given at the next
    /// [`step`](Self::step): each body's impulse and where.
    pushes: std::sync::Mutex<HashMap<r::RigidBodyHandle, Met>>,
    /// People's weight on the moving bodies they stand on, given at the
    /// next [`step`](Self::step): each body, the impulse and where.
    weights: std::sync::Mutex<Vec<(r::RigidBodyHandle, Vec3, Vec3)>>,
    /// The bodies people were pushing at the last step: a meeting with
    /// one of them is no new contact.
    pushed: std::collections::HashSet<r::RigidBodyHandle>,
    /// People's first meetings with loose props since they were last
    /// taken ([`take_person_bumps`](Self::take_person_bumps)).
    bumps: Vec<PersonBump>,
    /// Props that are bodies of their own from the start
    /// ([`add_prop_body`](Self::add_prop_body)): each sleeps by the 360's
    /// rule ([`Rest`]), as a tank's body does.
    prop_rest: HashMap<r::RigidBodyHandle, Rest>,
    /// Each prop body's velocity before the last step (still for one
    /// asleep): what it met a vehicle with ([`vehicle_prop_hits`]).
    ///
    /// [`vehicle_prop_hits`]: Physics::vehicle_prop_hits
    prop_before: HashMap<r::RigidBodyHandle, Vec3>,
    /// Props placed asleep, put to sleep once their first step has made
    /// their contacts (a new contact wakes a body in rapier).
    prop_sleep: Vec<r::RigidBodyHandle>,
    /// Goods just loaded, put to sleep again after the step they were
    /// added in unless something awake outside them touches them
    /// ([`Physics::add_cargo`]).
    /// Goods just loaded, and the asleep vehicles under them, held asleep
    /// as the 360 adds them: inactive, into one island that stays asleep
    /// until something awake outside it touches it or the game wakes it
    /// (activation 0, 0x82165A18; Xenia settle8). Rapier wakes a body the
    /// step after it is added and again when each new contact begins;
    /// each is put back to sleep until then.
    cargo_sleep: Vec<r::RigidBodyHandle>,
    /// Every loaded piece of goods: one asleep is woken once an awake
    /// dynamic body's collision pairs with it (Havok wakes an inactive
    /// island an active body reaches; inferred from Havok's islands).
    cargo_bodies: Vec<r::RigidBodyHandle>,
    /// How long the last [`step`](Self::step) took, milliseconds.
    pub last_step_ms: f32,
    /// What each part of the steps since the last
    /// [`take_step_parts`](Self::take_step_parts) took, for the pace log.
    step_parts: Vec<(&'static str, std::time::Duration)>,
    /// The water's surface boats float on, if there is any.
    water: Option<f32>,
    /// The game's water heights: rivers, pools and lakes above the sea
    /// ([`Physics::water_at`]).
    inland: Option<std::sync::Arc<m2_assets::water::WaterHeights>>,
    /// How long it has run, seconds: the game's clock its helicopters'
    /// turbulence reads ([`turbulence`]).
    time: f32,
    /// Whether boats' floats feel the sea's waves ([`crate::sea::surface`]);
    /// off only in tests that measure a hull on still water.
    waves: bool,
    /// Winches' cables ([`winch_cable`]).
    cables: Vec<Option<winch_cable::Cable>>,
    /// The people others can't walk through ([`Physics::set_people`]).
    people: Vec<SolidPerson>,
}

/// A loose prop's piece in the physics world ([`Physics::add_debris`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DebrisId(usize);

impl fmt::Debug for Physics {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Physics")
            .field("statics", &self.statics.len())
            .finish()
    }
}

impl Default for Physics {
    fn default() -> Self {
        Self::new()
    }
}

impl Physics {
    pub fn new() -> Self {
        let controller = KinematicCharacterController {
            // The 360's proxy has no step height (`HkCharProxy_Ctor`
            // 0x8268EE90's settings hold none).
            autostep: None,
            max_slope_climb_angle: MAX_SLOPE,
            min_slope_slide_angle: MAX_SLOPE,
            snap_to_ground: Some(CharacterLength::Absolute(0.3)),
            offset: CharacterLength::Absolute(CONTROLLER_OFFSET),
            ..KinematicCharacterController::default()
        };
        let mut world = r::PhysicsWorld {
            gravity: r::Vector::new(0.0, -WORLD_GRAVITY, 0.0),
            ..r::PhysicsWorld::default()
        };
        world.integration_parameters.normalized_prediction_distance = COLLISION_TOLERANCE;
        Self {
            world,
            statics: HashMap::new(),
            head_ons: HeadOns::default(),
            cells: Default::default(),
            known_cells: Default::default(),
            wheel_ease: None,
            keys: HashMap::new(),
            surfaces: HashMap::new(),
            path_solid: HashMap::new(),
            people: Vec::new(),
            off_ragdoll: HashMap::new(),
            bumpers: HashSet::new(),
            fixed_props: HashSet::new(),
            car_mass_change: CAR_MASS_CHANGE,
            fakes: HashSet::new(),
            fake_goods: HashSet::new(),
            ghosts: HashMap::new(),
            boxes: HashMap::new(),
            debris_groups: HashMap::new(),
            preset_shapes: PresetShapes::default(),
            leaf_colliders: HashMap::new(),
            controller,
            vehicles: Vec::new(),
            ragdolls: Vec::new(),
            sweeps: HashMap::new(),
            human_ragdoll: None,
            debris: Vec::new(),
            out_of_world: Vec::new(),
            velocity_before: HashMap::new(),
            next_system: 0,
            pushes: std::sync::Mutex::new(HashMap::new()),
            pushed: std::collections::HashSet::new(),
            weights: std::sync::Mutex::new(Vec::new()),
            bumps: Vec::new(),
            prop_rest: HashMap::new(),
            prop_before: HashMap::new(),
            prop_sleep: Vec::new(),
            cargo_sleep: Vec::new(),
            cargo_bodies: Vec::new(),
            last_step_ms: 0.0,
            step_parts: Vec::new(),
            water: None,
            inland: None,
            time: 0.0,
            waves: true,
            cables: Vec::new(),
        }
    }

    /// Sets the height of the water boats float on (the sea).
    pub fn set_water(&mut self, level: f32) {
        self.water = Some(level);
    }

    /// The height of the water boats float on, if there is any.
    pub fn water(&self) -> Option<f32> {
        self.water
    }

    /// How long it has run, seconds: the game's clock.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// Sets the game's water heights (rivers, pools, lakes above the sea).
    pub fn set_inland(&mut self, heights: std::sync::Arc<m2_assets::water::WaterHeights>) {
        self.inland = Some(heights);
    }

    /// The sea's still level over (`x`, `z`), if it reaches there: nowhere
    /// the game's water heights say there is no water at all, however low
    /// the ground (an underpass in Maracaibo, #1751).
    ///
    /// From the 360 code: `Water_HeightAt` (0x821D15A0) takes its level off
    /// the water heights at the point (0x821D28D8, between the four grid
    /// points round it), so it knows no sea apart from them. From samples:
    /// a point with no water reads -50 where the sea reads -36
    /// ([`m2_assets::water`]). Inferred: the sea is absent only where all
    /// four points are dry; a cell with any wet point keeps it.
    pub fn sea_at(&self, x: f32, z: f32) -> Option<f32> {
        self.water
            .filter(|_| !self.inland.as_ref().is_some_and(|w| w.dry(x, z)))
    }

    /// The water's surface over (`x`, `z`): the higher of the sea
    /// ([`Self::sea_at`]) and the water heights' surface there (a pool, a
    /// river), if either.
    pub fn water_at(&self, x: f32, z: f32) -> Option<f32> {
        water_over(self.water, self.inland.as_deref(), x, z)
    }

    /// What decides the water over (`x`, `z`) ([`Self::water_at`]), for the
    /// log: the sea's level and the water heights' four points round it.
    pub fn water_reason(&self, x: f32, z: f32) -> String {
        let Some(sea) = self.water else {
            return "no sea set".to_owned();
        };
        let Some(w) = &self.inland else {
            return format!("the sea's level {sea:.1} everywhere: no water heights read");
        };
        let Some((c, r)) = w.cell_at(x, z) else {
            return format!("the sea's level {sea:.1}: outside the water heights");
        };
        let points = w.corners(c, r).unwrap_or_default();
        let by = if w.cell_dry(c, r) {
            "no water: all four points are dry".to_owned()
        } else {
            match w.surface(x, z).filter(|&h| h > sea) {
                Some(h) => format!("the water heights' surface {h:.1}"),
                None => format!("the sea's level {sea:.1}: a point round it has water"),
            }
        };
        format!("{by} (water heights cell {c}, {r}: {points:.1?})")
    }

    /// Adds `shape` at `position` and `rotation` under `key`, replacing
    /// whatever `key` had.
    pub fn add_static(
        &mut self,
        key: StaticKey,
        shape: &CollisionShape,
        position: Vec3,
        rotation: Quat,
    ) {
        self.remove_static(key);
        let mut collider =
            r::ColliderBuilder::new(shape.shape.clone()).position(pose(position, rotation));
        // A model's own fixed body is made as a moving one is (the 360
        // body builder gives a body of no mass motion type 7, fixed, with
        // the same friction and no bounce); one without keeps Rapier's.
        if let Some(m) = shape.material {
            collider = collider.friction(m.friction).restitution(m.restitution);
        }
        let collider = collider.build();
        let handle = insert_collider(&mut self.world, collider, None);
        self.statics.insert(key, handle);
        self.keys.insert(handle, key);
        if let StaticKey::Cell(h) = key {
            let cell = (shape.shape.clone(), pose(position, rotation));
            Arc::make_mut(&mut self.cells).insert(h, cell);
        }
        if !shape.surfaces.is_empty() {
            self.surfaces.insert(handle, shape.clone());
        }
        if !matches!(shape.path, PathSolid::All) {
            self.path_solid.insert(handle, shape.path.clone());
        }
        if !shape.off_ragdoll.is_empty() {
            self.off_ragdoll.insert(handle, shape.off_ragdoll.clone());
        }
        if let Some(b) = shape.entity_box {
            self.boxes.insert(key, b);
        }
        if let Some(g) = &shape.ghost {
            let collider = r::ColliderBuilder::new(g.shape.clone())
                .position(pose(position, rotation))
                .sensor(true)
                .collision_groups(r::InteractionGroups::new(
                    GHOST,
                    r::Group::ALL,
                    r::InteractionTestMode::And,
                ))
                .build();
            let h = insert_collider(&mut self.world, collider, None);
            self.ghosts.insert(key, h);
            self.keys.insert(h, key);
            if !matches!(g.path, PathSolid::All) {
                self.path_solid.insert(h, g.path.clone());
            }
        }
        if let Some(leaves) = &shape.leaves {
            let collider = r::ColliderBuilder::new(leaves.clone())
                .position(pose(position, rotation))
                .sensor(true)
                .collision_groups(r::InteractionGroups::new(
                    LEAVES,
                    r::Group::ALL,
                    r::InteractionTestMode::And,
                ))
                .build();
            let h = insert_collider(&mut self.world, collider, None);
            self.leaf_colliders.insert(key, h);
            self.keys.insert(h, key);
        }
    }

    /// [`add_static`](Self::add_static) for a body of `preset` (its
    /// template's, [`Preset`]): `shape` split by that preset's layers
    /// ([`CollisionShape::as_preset`]), made once for each model and
    /// preset and kept while the model is ([`PresetShapes`]).
    pub fn add_static_as(
        &mut self,
        key: StaticKey,
        shape: &CollisionShape,
        position: Vec3,
        rotation: Quat,
        preset: Preset,
    ) {
        if preset == Preset::Building {
            return self.add_static(key, shape, position, rotation);
        }
        let made = self.preset_shapes.of(shape, preset);
        self.add_static(key, made.as_ref().unwrap_or(shape), position, rotation);
        self.fixed_props.extend(self.statics.get(&key));
    }

    pub fn remove_static(&mut self, key: StaticKey) {
        let ghost = self.ghosts.remove(&key);
        let leaves = self.leaf_colliders.remove(&key);
        self.boxes.remove(&key);
        if let StaticKey::Cell(h) = key
            && self.cells.contains_key(&h)
        {
            Arc::make_mut(&mut self.cells).remove(&h);
        }
        if let Some(h) = self.statics.remove(&key) {
            for h in std::iter::once(h).chain(ghost).chain(leaves) {
                self.keys.remove(&h);
                self.surfaces.remove(&h);
                self.path_solid.remove(&h);
                self.off_ragdoll.remove(&h);
                self.fixed_props.remove(&h);
                self.world.remove_collider(h);
            }
        }
    }

    pub fn has_static(&self, key: StaticKey) -> bool {
        self.statics.contains_key(&key)
    }

    /// How high the box round static `key`'s shape is, in the shape's own
    /// space, metres.
    pub fn static_height(&self, key: StaticKey) -> Option<f32> {
        let c = self.world.colliders.get(*self.statics.get(&key)?)?;
        let b = c.shape().compute_local_aabb();
        Some(b.maxs.y - b.mins.y)
    }

    pub fn static_count(&self) -> usize {
        self.statics.len()
    }

    /// Advances the simulation by a frame of `dt` seconds as the 360 does
    /// (0x82152E20): in [`frame_steps`] steps of equal length, none for a
    /// frame under a millisecond.
    pub fn step_frame(&mut self, dt: f32) {
        let (n, each) = frame_steps(dt);
        for _ in 0..n {
            self.step(each);
        }
    }

    /// Adds the time since `since` to part `name` of the steps.
    fn part(&mut self, name: &'static str, since: std::time::Instant) {
        let took = since.elapsed();
        match self.step_parts.iter_mut().find(|p| p.0 == name) {
            Some(p) => p.1 += took,
            None => self.step_parts.push((name, took)),
        }
    }

    /// What the simulation holds, for the memory log ([`crate::memory`]).
    pub fn memory(&self, seen: &mut Seen) -> Vec<Held> {
        use crate::memory::{map, set, vec};
        let (bodies, colliders) = (&self.world.bodies, &self.world.colliders);
        let each = size_of::<r::RigidBody>() as u64;
        // A body with its colliders' shapes, first counted for who owns it.
        let mut body = |h: &r::RigidBodyHandle| {
            let shapes = bodies.get(*h).map_or(&[][..], |b| b.colliders());
            let shapes = shapes.iter().filter_map(|c| colliders.get(*c));
            each + shapes.map(|c| seen.shape(c.shared_shape())).sum::<u64>()
        };
        let debris = self.debris.iter().flatten();
        let debris = Held::new(
            "loose pieces",
            debris.clone().count(),
            debris.map(&mut body).sum::<u64>() + vec(&self.debris),
        );
        let dolls: Vec<&Ragdoll> = self.ragdolls.iter().flatten().collect();
        let doll = |d: &&Ragdoll| {
            let own = vec(&d.parents) + vec(&d.locals) + vec(&d.bodies) + vec(&d.rests);
            own + d.bodies.iter().flatten().map(&mut body).sum::<u64>()
                + vec(&d.joint_handles)
                + vec(&d.offsets)
        };
        let ragdolls = dolls.iter().map(doll).sum::<u64>() + vec(&self.ragdolls);
        let ragdolls = Held::new("ragdolls", dolls.len(), ragdolls);
        let vehicles: Vec<&VehicleBody> = self.vehicles.iter().flatten().collect();
        let vehicle = |v: &&VehicleBody| body(&v.controller.chassis);
        let of_vehicles = vehicles.iter().map(vehicle).sum::<u64>() + vec(&self.vehicles);
        let of_vehicles = Held::new("vehicles' bodies", vehicles.len(), of_vehicles);
        let named = debris.count
            + vehicles.len()
            + dolls.iter().flat_map(|d| d.bodies.iter().flatten()).count();
        let others = bodies.len().saturating_sub(named);
        let pairs = self.world.narrow_phase.contact_pairs();
        let pairs = pairs.fold(Held::new("contact pairs", 0, 0), |mut held, p| {
            held.count += 1;
            held.bytes += (size_of_val(p) + size_of_val(p.manifolds())) as u64;
            held
        });
        let tables = map(&self.statics)
            + map(&self.keys)
            + map(&self.surfaces)
            + map(&self.path_solid)
            + map(&self.off_ragdoll)
            + set(&self.fixed_props)
            + map(&self.ghosts)
            + map(&self.boxes)
            + map(&self.debris_groups)
            + map(&self.leaf_colliders)
            + map(&self.sweeps)
            + map(&self.velocity_before)
            + map(&self.prop_rest)
            + map(&self.prop_before)
            + set(&self.fakes)
            + set(&self.fake_goods)
            + vec(&self.cargo_bodies);
        let standing = colliders.iter().map(|(_, c)| seen.shape(c.shared_shape()));
        let standing = standing.sum::<u64>() + (colliders.len() * size_of::<r::Collider>()) as u64;
        let surfaces = self.surfaces.values().map(|s| s.memory(seen)).sum();
        let presets = &self.preset_shapes.0;
        let splits = presets.values().filter_map(|e| e.made.as_ref());
        let splits = splits.map(|s| s.memory(seen)).sum();
        vec![
            debris,
            ragdolls,
            of_vehicles,
            Held::new("other bodies", others, others as u64 * each),
            pairs,
            Held::new(
                "colliders and their other shapes",
                colliders.len(),
                standing,
            ),
            Held::new("tables of statics", self.statics.len(), tables),
            Held::new("statics' other shapes", self.surfaces.len(), surfaces),
            Held::new("preset splits", presets.len(), splits),
        ]
    }

    /// What each part of the steps since the last call took, by part:
    /// for the pace log, to see which part grows.
    pub fn take_step_parts(&mut self) -> Vec<(&'static str, std::time::Duration)> {
        std::mem::take(&mut self.step_parts)
    }

    /// A count of what the simulation holds, for the pace log: ragdolls
    /// (all, and with a limb awake), their limbs awake, debris awake,
    /// vehicles, dynamic bodies awake of all, and contact pairs touching.
    pub fn census(&self) -> String {
        let bodies = &self.world.bodies;
        let awake = |h: &r::RigidBodyHandle| bodies.get(*h).is_some_and(|b| !b.is_sleeping());
        let dolls: Vec<&Ragdoll> = self.ragdolls.iter().flatten().collect();
        let limbs_awake: usize = dolls
            .iter()
            .map(|d| d.bodies.iter().flatten().filter(|h| awake(h)).count())
            .sum();
        let dolls_awake = dolls
            .iter()
            .filter(|d| d.bodies.iter().flatten().any(awake))
            .count();
        // Awake: dynamic and not asleep. A piece that fell below the
        // floor is made fixed ([`Physics::settle_debris`]): a fixed body
        // never sleeps, so it is counted apart.
        let (debris_awake, debris_fixed) =
            self.debris
                .iter()
                .flatten()
                .fold((0, 0), |(a, f), h| match bodies.get(*h) {
                    Some(b) if !b.is_dynamic() => (a, f + 1),
                    Some(b) if !b.is_sleeping() => (a + 1, f),
                    _ => (a, f),
                });
        let dynamic = bodies.iter().filter(|(_, b)| b.is_dynamic());
        let (all, dynamic_awake) = dynamic.fold((0, 0), |(n, a), (_, b)| {
            (n + 1, a + usize::from(!b.is_sleeping()))
        });
        let touching = self
            .world
            .narrow_phase
            .contact_pairs()
            .filter(|p| p.has_any_active_contact())
            .count();
        format!(
            "{} ragdolls ({} awake, {} limbs awake), {} debris awake ({} fixed), {} vehicles, \
             {}/{} dynamic bodies awake, {} touching pairs",
            dolls.len(),
            dolls_awake,
            limbs_awake,
            debris_awake,
            debris_fixed,
            self.vehicles.iter().flatten().count(),
            dynamic_awake,
            all,
            touching,
        )
    }

    /// Advances the simulation by `dt` seconds (and brings colliders added
    /// since the last step into scene queries).
    pub fn step(&mut self, dt: f32) {
        let started = std::time::Instant::now();
        for v in self.vehicles.iter_mut().flatten() {
            v.driven_now = false;
        }
        self.velocity_before.clear();
        for h in self.debris.iter().flatten().chain(
            self.ragdolls
                .iter()
                .flatten()
                .flat_map(|d| d.bodies.iter().flatten()),
        ) {
            if let Some(b) = self.world.bodies.get(*h) {
                self.velocity_before.insert(*h, vec3(b.linvel()));
            }
        }
        self.give_pushes();
        self.rest_props(dt);
        self.rest_ragdolls(dt);
        self.part("physics: before (pushes, props, ragdolls rest)", started);
        self.step_inner(dt);
        let after = std::time::Instant::now();
        for h in std::mem::take(&mut self.prop_sleep) {
            if let Some(b) = self.world.bodies.get_mut(h) {
                b.sleep();
            }
            if let Some(rest) = self.prop_rest.get_mut(&h) {
                rest.asleep = true;
            }
        }
        // Goods just loaded go back to sleep together, as the 360 adds
        // them (activation 0, 0x82165A18; Xenia settle8: the truck and its
        // crates one island, asleep throughout at velocity 0, none pushed
        // apart where their records overlap). Only an awake body outside
        // the batch keeps one awake: the truck once it is awake, or a
        // passer-by. Rapier woke every one of them at this step (each was
        // just added), so a pair within the batch says nothing.
        // One touched by something awake outside the batch makes its
        // island live: it stays awake and leaves the batch, and so in turn
        // does any it touches.
        let mut held = std::mem::take(&mut self.cargo_sleep);
        held.retain(|&h| self.world.bodies.get(h).is_some());
        loop {
            let live: Vec<r::RigidBodyHandle> = held
                .iter()
                .copied()
                .filter(|&h| {
                    self.world.bodies.get(h).is_some_and(|b| !b.is_sleeping())
                        && self.paired_with_awake_except(h, false, &held)
                })
                .collect();
            if live.is_empty() {
                break;
            }
            held.retain(|h| !live.contains(h));
        }
        self.cargo_sleep = held.clone();
        for h in held {
            if let Some(b) = self.world.bodies.get_mut(h)
                && !b.is_sleeping()
            {
                // Not put back where it was loaded: moving a body wakes its
                // island in Rapier. The one step Rapier ran it awake moves
                // it by at most a step of gravity (g dt², under 3 mm).
                b.set_linvel(r::Vector::ZERO, false);
                b.set_angvel(r::Vector::ZERO, false);
                b.sleep();
            }
        }
        // Goods asleep in contact with something awake are woken by
        // Rapier's islands, as Havok's are. Only goods over a bed by less
        // than their contact margin (2 cm: paired, no contact point yet)
        // are woken here, once the bed under them is awake.
        self.cargo_bodies
            .retain(|h| self.world.bodies.get(*h).is_some());
        self.fake_goods
            .retain(|h| self.world.bodies.get(*h).is_some());
        let wake: Vec<r::RigidBodyHandle> = self
            .cargo_bodies
            .iter()
            .copied()
            .filter(|&h| self.world.bodies.get(h).is_some_and(|b| b.is_sleeping()))
            .filter(|&h| self.paired_with_awake(h, true))
            .collect();
        for h in wake {
            if let Some(b) = self.world.bodies.get_mut(h) {
                b.wake_up(true);
            }
        }
        self.part("physics: after (sleep, cargo)", after);
        self.last_step_ms = started.elapsed().as_secs_f32() * 1000.0;
    }

    /// The props that are bodies of their own sleep as the 360's do
    /// ([`Rest`], as [`step`](Self::step) has a tank's body sleep): a body
    /// asleep with its island stays so until woken; woken, it counts
    /// again; still for long enough, its island may sleep this step.
    fn rest_props(&mut self, dt: f32) {
        // This step's time ([`step_inner`](Self::step_inner) adds `dt`).
        let now = self.time + dt;
        let w = &mut self.world;
        self.prop_before.clear();
        for h in self.prop_rest.keys() {
            if let Some(b) = w.bodies.get(*h) {
                let v = if b.is_sleeping() {
                    Vec3::ZERO
                } else {
                    vec3(b.linvel())
                };
                self.prop_before.insert(*h, v);
            }
        }
        self.prop_rest.retain(|h, rest| {
            let Some(b) = w.bodies.get_mut(*h) else {
                return false;
            };
            if !b.is_dynamic() {
                return false;
            }
            if b.is_sleeping() {
                rest.asleep = true;
                rest_hand_off(b, false);
                return true;
            }
            if rest.asleep {
                rest.wake();
            }
            let still = rest.step(vec3(b.center_of_mass()), now);
            rest_hand_off(b, still);
            true
        });
    }

    /// Ragdolls sleep as the 360's bodies do ([`Rest`]): each limb counts
    /// the checks its centre of mass has kept within [`REST_DISTANCE`];
    /// once every limb of an island may, rapier sleeps it, and it stays so
    /// until something awake touches it. Rapier's own sleep, by speed, is
    /// off for them ([`rest_hand_off`]).
    ///
    /// From the 360 code: a ragdoll's bodies are built by the same body
    /// builder as a tank's chassis (0x8216A290; the ragdoll builder then
    /// sets their dampings and speed caps, [`RAGDOLL_MAX_SPEED`]), from the rigid-body
    /// defaults (0x82621820) that leave Havok's spatial deactivation on.
    /// The setter that turns it off (0x82629CF0 with 1) has two callers:
    /// the vehicle set-up (0x8218CAA8, for its own body) and 0x82160FF8
    /// (from 0x82191010 by 0x82184290), which turns it off only for the
    /// two bodies of each linked pair a test (0x82160EA8) picks once an
    /// object's parts are all made. Not traced: whether such a pair is
    /// ever a dead body's limbs; they are taken here to keep it on.
    ///
    /// Before, rapier's speed test kept them awake for good: a limb lying
    /// a few centimetres off its joint was moved back each step (by a
    /// joint hold since removed) and spun on the spot (GurCon005 after 540 s: 108 of 113 dead bodies
    /// awake, 1,296 limbs, the physics step most of the game's tick).
    fn rest_ragdolls(&mut self, dt: f32) {
        let now = self.time + dt;
        let w = &mut self.world;
        for doll in self.ragdolls.iter_mut().flatten() {
            doll.rests.resize(doll.bodies.len(), Rest::default());
            for (h, rest) in doll.bodies.iter().zip(doll.rests.iter_mut()) {
                let Some(b) = h.and_then(|h| w.bodies.get_mut(h)) else {
                    continue;
                };
                if b.is_sleeping() {
                    rest.asleep = true;
                    rest_hand_off(b, false);
                    continue;
                }
                if rest.asleep {
                    rest.wake();
                }
                let still = rest.step(vec3(b.center_of_mass()), now);
                rest_hand_off(b, still);
            }
        }
    }

    fn step_inner(&mut self, dt: f32) {
        let mark = std::time::Instant::now();
        self.world.integration_parameters.dt = dt;
        self.time += dt;
        let now = self.time;
        let w = &mut self.world;
        let chassis: Vec<r::RigidBodyHandle> = (self.vehicles.iter().flatten())
            .map(|v| v.controller.chassis)
            .collect();
        #[cfg(test)]
        let chassis = if self.head_ons.off {
            Vec::new()
        } else {
            chassis
        };
        for v in self.vehicles.iter_mut().flatten() {
            v.before = w
                .bodies
                .get(v.controller.chassis)
                .map_or(Vec3::ZERO, |b| vec3(b.linvel()));
            v.spin_before = w
                .bodies
                .get(v.controller.chassis)
                .map_or(Vec3::ZERO, |b| vec3(b.angvel()));
            // Its velocity's change over one 360 update (1/30 s: two of
            // these steps).
            let h = v.history.get_or_insert([v.before; 2]);
            v.jolt = (v.before - h[1]).length();
            *h = [v.before, h[0]];
            if v.held {
                continue;
            }
            // A car's or a tank's body sleeps once it keeps still, and then
            // nothing of it runs (its wheels, springs, tyres or tracks) until
            // it is woken: by its input ([`Physics::drive`]), a push, a move,
            // or something awake touching its island. Woken, it counts again
            // (0x8261EEB0 clears its counts).
            if let Some(rest) = &mut v.rest
                && let Some(b) = w.bodies.get_mut(v.controller.chassis)
            {
                if b.is_sleeping() {
                    // Asleep with its island: it stays so until something
                    // wakes the island (no sleep of rapier's own after).
                    rest.asleep = true;
                    rest_hand_off(b, false);
                    continue;
                }
                if rest.asleep {
                    rest.wake();
                }
                // Still long enough: its island may sleep at the end of
                // this step, if every body in it may (its turret and
                // gun on their joints, anything resting on it). Its body
                // is never put to sleep alone: rapier would go on moving
                // it (gravity) while its tracks no longer hold it up
                // (PmcCon001: the villa tank fell through the HQ's floor).
                // A wreck sleeps by the same rule: from the 360 code, its
                // body is set up again reduced (0x821831B0, one body on
                // its chassis part) from the rigid-body defaults, and no
                // set-up of a car or its wreck calls the deactivation-off
                // setter (0x82629CF0). Before, a wreck never slept: 80
                // wrecks on a plane cost 0.63 ms a step, all awake.
                let still = rest.step(vec3(b.center_of_mass()), now);
                rest_hand_off(b, still);
            }
            let me = v.controller.chassis;
            let around = hulls_around_wheels(w, &v.controller, |b| {
                chassis.contains(&b) && !self.head_ons.meet(me, b, HeadOn::Fast)
            });
            let outside = |h: r::ColliderHandle, _: &r::Collider| !around.contains(&h);
            let filter = ground()
                .exclude_rigid_body(v.controller.chassis)
                .predicate(&outside);
            let queries = w.broad_phase.as_query_pipeline_mut(
                w.narrow_phase.query_dispatcher(),
                &mut w.bodies,
                &mut w.colliders,
                filter,
            );
            v.controller.update_vehicle(dt, queries);
            // A strike's timer runs down before the drive and the push
            // read it (0x8219EBF0).
            if let Some(p) = &mut v.pit {
                p.left = (p.left - dt).max(0.0);
            }
            if !v.wrecked {
                damp_wheels(v, &mut w.bodies, dt);
                stand(v, &mut w.bodies, dt);
                if let Some(tank) = &mut v.tank {
                    run_tracks(tank, &v.controller, &mut w.bodies, dt);
                }
                push_axles(v, &mut w.bodies, dt);
                drive_axles(v, &mut w.bodies, dt);
                push_unridden(v, &mut w.bodies, dt);
                steady_player_car(v, &mut w.bodies, dt);
            }
            if v.car_hull
                && !v.wrecked
                && let Some(b) = w.bodies.get(v.controller.chassis)
            {
                let up = Quat::from_array(b.position().rotation.to_array()) * Vec3::Y;
                let friction = car_hull_friction(up.y);
                for &h in b.colliders() {
                    if let Some(c) = w.colliders.get_mut(h)
                        && c.friction() != friction
                    {
                        c.set_friction(friction);
                    }
                }
            }
            // More than half its wheels down, it is pulled down by its
            // template's `GravityFactor` less one of its weight more
            // (from the 360 code, at 0x8219EE14, by its gravity of 10 m/s²,
            // [`GRAVITY_360`]).
            // A wheel is down when the 360's step gave it ground
            // ([`Damper::grounded`]: none on its first step).
            let wheels = v.controller.wheels();
            let down = if v.dampers.is_empty() {
                wheels
                    .iter()
                    .filter(|w| w.raycast_info().is_in_contact)
                    .count()
            } else {
                v.dampers.iter().filter(|d| d.grounded).count()
            };
            if !v.wrecked && v.gravity_factor != 1.0 && down * 2 > wheels.len() {
                let pull = (v.gravity_factor - 1.0) * v.mass * GRAVITY_360 * dt;
                if let Some(b) = w.bodies.get_mut(v.controller.chassis) {
                    b.apply_impulse(r::Vector::new(0.0, -pull, 0.0), true);
                }
            }
        }
        self.part("physics: vehicles (wheels, springs)", mark);
        let mark = std::time::Instant::now();
        self.drive_turrets(dt);
        self.float_boats(dt);
        self.fly_helicopters(dt);
        self.cap_debris_speeds();
        self.weigh_down_ragdolls(dt);
        self.drive_ragdolls(dt);
        self.part("physics: turrets, boats, helis, ragdolls", mark);
        let mark = std::time::Instant::now();
        self.sweep_fast_movers(dt);
        let riding = self.goods_riding();
        self.part("physics: fast movers swept", mark);
        let mark = std::time::Instant::now();
        // Only AI pilots' helicopters and their cables (the player's flies
        // and lands as before; the rule is invented).
        let ai_helis: Vec<r::RigidBodyHandle> = (self.vehicles.iter().flatten())
            .filter(|v| v.rotor.as_ref().is_some_and(|r| r.ai))
            .map(|v| v.controller.chassis)
            .collect();
        let links = self.cable_link_colliders(&ai_helis);
        let rotors: Vec<r::ColliderHandle> = (ai_helis.iter())
            .filter_map(|&h| self.world.bodies.get(h))
            .flat_map(|b| b.colliders().iter().copied())
            .collect();
        self.lighten_goods();
        self.watch_head_ons();
        let lightened = self.lighten_fakes(dt);
        self.world.step_with_events(
            &HavokFriction {
                head_ons: &self.head_ons,
                off_ragdoll: &self.off_ragdoll,
                keys: &self.keys,
                links: &links,
                rotors: &rotors,
                bumpers: &self.bumpers,
                fixed_props: &self.fixed_props,
            },
            &(),
        );
        self.hold_goods_out_of_beds(&riding);
        self.weigh_fakes_again(lightened);
        self.space_cables();
        self.part("physics: rapier step", mark);
        let mark = std::time::Instant::now();
        self.soften_in_leaves();
        self.change_masses_at_cars();
        self.cap_ragdoll_speeds();
        self.settle_debris();
        self.part("physics: leaves, masses, debris settle", mark);
        let mark = std::time::Instant::now();
        self.strike_cars();
        self.part("physics: cars struck", mark);
    }

    /// Cars that strike others this step start the struck cars' PIT
    /// manoeuvre ([`PitTuning`]): its timer full and which half was struck.
    ///
    /// The 360 code tests each new contact point as Havok adds it
    /// (0x8219B038) and the struck car takes the event at the next
    /// event dispatch; here every car body to car body contact is tested
    /// after the step, so a car held against another while closing on it
    /// keeps restarting its timer (invented). A wrecked or held car
    /// neither strikes nor is struck (invented: the 360's test skips a
    /// car its vtable +0x30 says so of, not traced).
    fn strike_cars(&mut self) {
        let live = |v: &VehicleBody| !v.wrecked && !v.held;
        let mut struck = Vec::new();
        for (i, v) in self.vehicles.iter().enumerate() {
            let Some(pit) = v.as_ref().filter(|v| live(v)).and_then(|v| v.pit) else {
                continue;
            };
            // The velocities from before this step's solve, as Havok's
            // contact callback sees them (Rapier's first step in contact
            // has already evened them out).
            let Some(va) = v.as_ref().map(|v| v.before) else {
                continue;
            };
            if va.length_squared() <= PitTuning::SPEED2 {
                continue;
            }
            for (other, at, _) in self.vehicle_bumps(VehicleId(i)) {
                let Some(them) = self.vehicles.get(other.0).and_then(Option::as_ref) else {
                    continue;
                };
                let Some(b) = self.world.bodies.get(them.controller.chassis) else {
                    continue;
                };
                let defence = them.pit.filter(|_| live(them)).map(|p| p.tuning.defence);
                if pit
                    .tuning
                    .strikes(va.to_array(), defence, them.before.to_array())
                {
                    let turn = Quat::from_array(b.position().rotation.to_array());
                    let from = at - vec3(b.translation());
                    struck.push((other, from.dot(turn * Vec3::Z) > 0.0));
                }
            }
        }
        for (id, front) in struck {
            if let Some(p) = self
                .vehicles
                .get_mut(id.0)
                .and_then(Option::as_mut)
                .and_then(|v| v.pit.as_mut())
            {
                p.left = PitTuning::TIME;
                p.front = front;
            }
        }
    }

    /// A car pushes a loose body it touches as if the body weighed half
    /// its mass ([`CAR_MASS_CHANGE`]).
    ///
    /// From the 360 code: the car's contact listener (0x8219B038) tests
    /// each new contact point with another physics object. Unless the
    /// other's body has type 6 or 7 at +0xD8 (inferred: Havok's thin-box
    /// and character motions), and when its owner (property 0x2001) is
    /// not another car (vtable +0xE0 not 2, which takes the PIT path
    /// 0x8219B2E8 instead), it puts a mass changer (contact property
    /// 0x18, 0x8219B1F8) on the contact: 1.0 (0x820BAEE8) on the car's
    /// side, 2.0 (0x820C77A4) on the other's. Inferred, as for `FakeMass`:
    /// each factor scales that side's inverse mass in the contact's solve.
    ///
    /// Rapier has no per-contact mass scale, so this corrects the step's
    /// solve after it (invented): each manifold's normal impulse `j`, solved
    /// with inverse masses `a` (car) and `b`, is taken as having removed a
    /// closing speed `j (a + b)`; the 360's solve would have removed it
    /// with `j' = j (a + b) / (a + 2 b)`, moving the car by `j' a` and the
    /// other by `2 j' b`. Linear terms only; friction and spin are left
    /// as Rapier solved them.
    fn change_masses_at_cars(&mut self) {
        let cars: Vec<r::RigidBodyHandle> = self
            .vehicles
            .iter()
            .flatten()
            .map(|v| v.controller.chassis)
            .collect();
        if self.car_mass_change == 1.0 {
            return;
        }
        let mut kicks: Vec<(r::RigidBodyHandle, r::Vector)> = Vec::new();
        for &car in &cars {
            let w = &self.world;
            let Some(body) = w.bodies.get(car).filter(|b| b.is_dynamic()) else {
                continue;
            };
            let a = 1.0 / body.mass().max(1e-3);
            for &c in body.colliders() {
                for pair in w.narrow_phase.contact_pairs_with(c) {
                    if !pair.has_any_active_contact() {
                        continue;
                    }
                    let first = pair.collider1 == c;
                    let other = if first {
                        pair.collider2
                    } else {
                        pair.collider1
                    };
                    let Some(them) = w.colliders.get(other).and_then(|o| o.parent()) else {
                        continue;
                    };
                    // A fake prop's own changer stands instead: the car's
                    // goes only on a contact with none (0x8219B1F8), the
                    // fake's on every one (0x821620F0).
                    if them == car || cars.contains(&them) || self.fakes.contains(&them) {
                        continue;
                    }
                    let Some(tb) = w.bodies.get(them).filter(|b| b.is_dynamic()) else {
                        continue;
                    };
                    // Goods on its bed have their own
                    // ([`lighten_goods`](Self::lighten_goods)).
                    if self.goods_on_bed(c, them) {
                        continue;
                    }
                    let b = 1.0 / tb.mass().max(1e-3);
                    for m in pair.manifolds() {
                        let j: f32 = m.points.iter().map(|p| p.data.impulse).sum();
                        if j <= 0.0 {
                            continue;
                        }
                        let (to_car, to_them) = mass_changed(j, a, b, self.car_mass_change);
                        // The normal runs from collider 1 to collider 2:
                        // the impulse pushes collider 2 along it.
                        let n = if first { m.data.normal } else { -m.data.normal };
                        kicks.push((car, -n * (to_car - j * a)));
                        kicks.push((them, n * (to_them - j * b)));
                    }
                }
            }
        }
        for (h, dv) in kicks {
            if let Some(b) = self.world.bodies.get_mut(h) {
                let v = b.linvel() + dv;
                b.set_linvel(v, true);
            }
        }
    }

    /// Whether `bed`, a collider of a vehicle's, is its load bed's and `body`
    /// goods lying on it.
    fn goods_on_bed(&self, bed: r::ColliderHandle, body: r::RigidBodyHandle) -> bool {
        (self.world.colliders.get(bed)).is_some_and(|c| c.collision_groups().memberships == BED)
            && self.cargo_bodies.contains(&body)
    }

    /// A truck feels the goods on its bed as the mass changer on their
    /// contacts has it ([`goods_felt`]): real ones at half their mass, a fake
    /// physics prop at its own up to a fiftieth of the truck's. That is what
    /// presses its springs down and tips it back, and what it has to pull
    /// away, stop and turn.
    ///
    /// Rapier solves these at the goods' full mass and has no per-contact
    /// mass scale, so before each step the truck is given back the share it
    /// shouldn't have felt of each contact's push in the step before, at the
    /// contact (invented). At rest or at a steady pull that push stays the
    /// same, so the truck stands and moves as if the goods had the mass it
    /// feels; a knock's comes off a step late. Given back after the solve
    /// instead, as [`change_masses_at_cars`](Self::change_masses_at_cars)
    /// does, it left a parked truck and its goods moving, never asleep. The
    /// goods are pushed as Rapier solved it. Friction is left alone: a bed
    /// has none while its car is upright ([`car_hull_friction`]).
    ///
    /// The pushes are those of `solver_manifolds`, which holds them for either
    /// kind of bed. Against solid pieces it is the plain `manifolds`; against
    /// a sheet of triangles (a model without a hull set) Rapier merges the
    /// contacts before it solves them, and `manifolds` holds none.
    fn lighten_goods(&mut self) {
        if self.cargo_bodies.is_empty() || self.car_mass_change == 1.0 {
            return;
        }
        // Each truck's push back, and its turn about its centre of mass.
        let mut back: Vec<(r::RigidBodyHandle, Vec3, Vec3)> = Vec::new();
        let w = &self.world;
        for v in self.vehicles.iter().flatten().filter(|v| v.bed) {
            let truck = v.controller.chassis;
            let Some(body) = (w.bodies.get(truck)).filter(|b| b.is_dynamic() && !b.is_sleeping())
            else {
                continue;
            };
            let (mut push, mut turn) = (Vec3::ZERO, Vec3::ZERO);
            for &c in body.colliders() {
                for pair in w.narrow_phase.contact_pairs_with(c) {
                    let first = pair.collider1 == c;
                    let other = if first {
                        pair.collider2
                    } else {
                        pair.collider1
                    };
                    let Some(them) = w.colliders.get(other).and_then(|o| o.parent()) else {
                        continue;
                    };
                    if !pair.has_any_active_contact() || !self.goods_on_bed(c, them) {
                        continue;
                    }
                    let Some(good) = w.bodies.get(them) else {
                        continue;
                    };
                    let fake = self.fake_goods.contains(&them);
                    let felt = goods_felt(body.mass(), good.mass(), fake, v.listens());
                    if felt >= 1.0 {
                        continue;
                    }
                    for m in pair.solver_manifolds() {
                        // The normal runs from collider 1 to collider 2: the
                        // contact pushes the truck against it as the first,
                        // and this pushes it the other way.
                        let n = vec3(m.data.normal) * if first { 1.0 } else { -1.0 };
                        for p in &m.points {
                            let arm = if first {
                                p.data.solver_dp1
                            } else {
                                p.data.solver_dp2
                            };
                            let j = n * (p.data.impulse.max(0.0) * (1.0 - felt));
                            push += j;
                            turn += vec3(arm).cross(j);
                        }
                    }
                }
            }
            if push != Vec3::ZERO || turn != Vec3::ZERO {
                back.push((truck, push, turn));
            }
        }
        for (h, push, turn) in back {
            if let Some(b) = self.world.bodies.get_mut(h) {
                b.apply_impulse(vector(push), false);
                b.apply_torque_impulse(vector(turn), false);
            }
        }
    }

    /// Finds the cars about to meet head on. Until they part
    /// ([`HEAD_ON_REACH`]) those that met level push each other level
    /// ([`level_push`]).
    ///
    /// Approximated, from hits measured in the original (Xenia, 2026-12-26,
    /// docs/fidelity/gaps/head-on-crashes.md): two cars level on four wheels
    /// at contact rose at most 0.8 m up to 37 m/s closing but once (2.4 m at
    /// 25), throttle held or not. Here the shortest way out of a sloped hull
    /// is up once the hulls are some 0.4 m into each other, which threw one 19 m
    /// at 35 m/s. (What lifted cars that drove on into each other afterwards
    /// was their wheels: [`hulls_around_wheels`].)
    ///
    /// Left to the solver as they were: faster hits ([`HEAD_ON_THROWS`], marked
    /// so that their wheels are left alone too) and cars nose-up, which are
    /// thrown in the original too; and cars with a wheel off the ground, and
    /// rams of standing or slow cars, from behind and in the side, which weren't
    /// measured. How the original's Havok comes to this is not read, so the
    /// rule itself is invented.
    fn watch_head_ons(&mut self) {
        #[cfg(test)]
        if self.head_ons.off {
            return;
        }
        let was = std::mem::take(&mut self.head_ons.pairs);
        let across = |b: &r::RigidBody| vec3(b.linvel()).with_y(0.0);
        let cars: Vec<(&r::RigidBody, &VehicleBody)> = (self.vehicles.iter().flatten())
            .filter(|v| v.car_hull && !v.tracked && !v.held)
            .filter_map(|v| Some((self.world.bodies.get(v.controller.chassis)?, v)))
            .collect();
        let stands = |v: &VehicleBody| {
            (v.controller.wheels().iter()).all(|w| w.raycast_info().is_in_contact)
        };
        for (i, &(a, va)) in cars.iter().enumerate() {
            for &(b, vb) in &cars[i + 1..] {
                let apart = vec3(b.center_of_mass() - a.center_of_mass());
                if apart.length() > HEAD_ON_REACH {
                    continue;
                }
                let (ha, hb) = (va.controller.chassis, vb.controller.chassis);
                let known = was.get(&(ha, hb)).copied();
                let how = if self.bodies_touch(a, hb) {
                    known.map(|(how, _)| (how, true))
                } else if let Some((how, true)) = known {
                    Some((how, true))
                } else {
                    let (x, y) = (across(a), across(b));
                    let opposed = x.length().min(y.length()) > HEAD_ON_MOVING
                        && x.dot(y) < HEAD_ON_OPPOSED * x.length() * y.length();
                    let level = top_of(a).dot(top_of(b)) > HEAD_ON_LEVEL;
                    if !opposed {
                        None
                    } else if (x - y).length() >= HEAD_ON_THROWS {
                        Some((HeadOn::Fast, false))
                    } else {
                        (level && stands(va) && stands(vb)).then_some((HeadOn::Level, false))
                    }
                };
                if let Some(how) = how {
                    self.head_ons.pairs.insert((ha, hb), how);
                    self.head_ons.pairs.insert((hb, ha), how);
                }
            }
        }
    }

    /// Whether any of `a`'s colliders touched one of `b`'s in the last step.
    fn bodies_touch(&self, a: &r::RigidBody, b: r::RigidBodyHandle) -> bool {
        a.colliders().iter().any(|&c| {
            (self.world.narrow_phase.contact_pairs_with(c)).any(|pair| {
                let other = if pair.collider1 == c {
                    pair.collider2
                } else {
                    pair.collider1
                };
                pair.has_any_active_contact()
                    && self.world.colliders.get(other).and_then(|o| o.parent()) == Some(b)
            })
        })
    }

    /// The fake props that may meet a real body this step weigh, for the
    /// step, at most [`FAKE_TO_REAL`] of it
    /// ([`set_debris_fake`](Self::set_debris_fake)): each collider changed
    /// with its own mass, for [`weigh_fakes_again`](Self::weigh_fakes_again)
    /// to put back.
    ///
    /// From the 360 code (0x82163308 -> 0x821620F0): the contact's mass
    /// changer scales the real body's inverse mass by `s = min(1, 0.02 x
    /// m_real / m_prop)` and leaves the prop's. Scaling the prop's mass by
    /// `s` instead keeps the ratio of the two inverse masses, so the solve
    /// gives both the same speeds. Invented, as Rapier has no per-contact
    /// mass scale: the prop weighs that in all its contacts of the step (the
    /// lightest real body near it counts), and it does so once their boxes
    /// come within the step's motion, as the contact itself is only found
    /// in Rapier's step.
    fn lighten_fakes(&mut self, dt: f32) -> Vec<(r::ColliderHandle, r::MassProperties)> {
        let bodies = &self.world.bodies;
        self.fakes.retain(|&h| bodies.get(h).is_some());
        if self.fakes.is_empty() {
            return Vec::new();
        }
        let w = &self.world;
        let moving = |h: r::RigidBodyHandle| {
            (w.bodies.get(h)).filter(|b| b.is_dynamic() && b.is_enabled() && !b.is_sleeping())
        };
        let awake: Vec<(r::RigidBodyHandle, &r::RigidBody)> = (w.bodies.iter())
            .filter_map(|(h, _)| Some((h, moving(h)?)))
            .collect();
        let top = |fake: bool| {
            (awake.iter())
                .filter(|(h, _)| self.fakes.contains(h) == fake)
                .map(|(_, b)| b.linvel().length())
                .fold(0.0f32, f32::max)
        };
        let (fastest_real, fastest_fake) = (top(false), top(true));
        let mut lightest: HashMap<r::RigidBodyHandle, f32> = HashMap::new();
        for &(h, body) in &awake {
            let fake = self.fakes.contains(&h);
            let other_side = if fake { fastest_real } else { fastest_fake };
            let reach = FAKE_NEAR + (body.linvel().length() + other_side) * dt;
            for &c in body.colliders() {
                let Some(shape) = w.colliders.get(c).filter(|c| !c.is_sensor()) else {
                    continue;
                };
                use rapier3d::parry::bounding_volume::BoundingVolume;
                let near = shape.compute_aabb().loosened(reach);
                let query = w.query_pipeline_with_filter(r::QueryFilter::only_dynamic());
                for (_, other) in query.intersect_aabb_conservative(near) {
                    let Some(them) = other.parent() else {
                        continue;
                    };
                    if other.is_sensor() || self.fakes.contains(&them) == fake {
                        continue;
                    }
                    let Some(met) = w.bodies.get(them) else {
                        continue;
                    };
                    let still = |b: &r::RigidBody| b.linvel().length() < FAKE_STILL;
                    if still(body) && still(met) {
                        continue;
                    }
                    let (prop, m) = if fake {
                        (h, met.mass())
                    } else {
                        (them, body.mass())
                    };
                    let least = lightest.entry(prop).or_insert(m);
                    *least = least.min(m);
                }
            }
        }
        let mut changed = Vec::new();
        for (prop, m_real) in lightest {
            let Some(body) = self.world.bodies.get(prop) else {
                continue;
            };
            let scale = FAKE_TO_REAL * m_real / body.mass().max(1e-3);
            if scale >= 1.0 || m_real <= 0.0 {
                continue;
            }
            for &c in body.colliders() {
                let Some(shape) = self.world.colliders.get_mut(c) else {
                    continue;
                };
                let own = shape.mass_properties();
                let mut light = own;
                light.set_mass(own.mass() * scale, true);
                shape.set_mass_properties(light);
                changed.push((c, own));
            }
        }
        changed
    }

    /// The fake props [`lighten_fakes`](Self::lighten_fakes) changed weigh
    /// their own again.
    fn weigh_fakes_again(&mut self, changed: Vec<(r::ColliderHandle, r::MassProperties)>) {
        for (c, own) in changed {
            let Some(shape) = self.world.colliders.get_mut(c) else {
                continue;
            };
            shape.set_mass_properties(own);
            let Some(body) = shape.parent() else {
                continue;
            };
            if let Some(b) = self.world.bodies.get_mut(body) {
                b.recompute_mass_properties_from_colliders(&self.world.colliders);
            }
        }
    }

    /// A vehicle in a bush or a tree's leaves ([`CollisionShape::leaves`])
    /// is slowed as the 360's soft contact slows it.
    ///
    /// From the 360 code: the world's filter has layer 19 (leaves) meet a
    /// vehicle's layers 8, 9 and 11, and a body on layer 19 reports its
    /// contacts (0x8216D108, 0x8216D1F8), so each contact point it makes
    /// is soft (0x8216CD48 to 0x8262F030: property 0x17, [`SOFT_KEEP`]).
    /// Around each solve the solver saves the pair's rows (0x82647AA8)
    /// and then sets each to `saved + k (solved - saved)` (0x826479A8,
    /// VMX128 hand-decoded). Inferred: the rows are the bodies'
    /// velocities. Invented: what the hard solve would have done. The
    /// alpha's leaves are sensors with no contact to solve, so the solve
    /// is taken as stopping the vehicle outright, and the vehicle keeps
    /// `1 - k` of its velocity and spin each step it is in leaves.
    fn soften_in_leaves(&mut self) {
        let keep = 1.0 - SOFT_KEEP;
        for v in self.vehicles.iter().flatten() {
            if v.held {
                continue;
            }
            let w = &self.world;
            let Some(b) = w.bodies.get(v.controller.chassis) else {
                continue;
            };
            if b.is_sleeping() {
                continue;
            }
            let in_leaves = b.colliders().iter().any(|&h| {
                w.colliders.get(h).is_some_and(|c| {
                    w.intersect_shape(*c.position(), c.shape(), leaves_only())
                        .next()
                        .is_some()
                })
            });
            if !in_leaves {
                continue;
            }
            let (linvel, angvel) = (b.linvel(), b.angvel());
            if let Some(b) = self.world.bodies.get_mut(v.controller.chassis) {
                b.set_linvel(linvel * keep, true);
                b.set_angvel(angvel * keep, true);
            }
        }
    }

    /// Steps every body's fast-mover sweep ([`Sweep`]): a body made with
    /// continuous collision gets a sweep the first time it is seen, sized
    /// from its colliders' box in its own frame, and from then on its
    /// continuous collision is on only while its sweep last found it fast.
    fn sweep_fast_movers(&mut self, dt: f32) {
        let w = &mut self.world;
        self.sweeps.retain(|&h, _| w.bodies.get(h).is_some());
        for (h, b) in w.bodies.iter_mut() {
            if !b.is_dynamic() || self.cargo_bodies.contains(&h) {
                continue;
            }
            let sweep = match self.sweeps.get_mut(&h) {
                Some(s) => s,
                None if b.is_ccd_enabled() => {
                    let mut out: Option<r::Aabb> = None;
                    for &c in b.colliders() {
                        let Some(c) = w.colliders.get(c) else {
                            continue;
                        };
                        let place = c.position_wrt_parent().copied().unwrap_or_default();
                        let a = c.shape().compute_aabb(&place);
                        out = Some(match out {
                            Some(o) => rapier3d::geometry::BoundingVolume::merged(&o, &a),
                            None => a,
                        });
                    }
                    let Some(a) = out else { continue };
                    self.sweeps
                        .entry(h)
                        .or_insert(Sweep::of(vec3(a.maxs - a.mins)))
                }
                None => continue,
            };
            let speed = vec3(b.linvel()).length();
            if let Some(fast) = sweep.call(speed, dt) {
                b.enable_ccd(fast);
            }
        }
    }

    /// Whether body `h`'s continuous collision is on now.
    #[cfg(test)]
    fn ccd_on(&self, h: r::RigidBodyHandle) -> bool {
        self.world.bodies.get(h).is_some_and(|b| b.is_ccd_enabled())
    }

    /// Floats boats on the water ([`set_water`](Self::set_water)) and
    /// drives them as asked. An intact boat floats on its four springs as
    /// the 360 code floats it ([`BoatFloat`]), and in the water is pushed
    /// and steered, slowed along, across and up and down as its template's
    /// drag says ([`BoatTuning`]).
    ///
    /// A wreck has none of it. From the 360 code: the boat's set-up
    /// (0x82188158) adds its boat action (0x82198FF8, the only thing that
    /// reads the water for it) only while the object is not set up reduced
    /// (+0x15, a health under 0.01, 0x821831B0), so a wreck keeps only its
    /// bodies' gravity action (0x82180870) and sinks under its gravity
    /// scale, slowed by nothing but its body's own damping.
    fn float_boats(&mut self, dt: f32) {
        let Some(sea) = self.water else {
            return;
        };
        // The water over each point, a river's or pool's as well as the
        // sea's, as `Water_HeightAt` (0x821D15A0) reads it off the water
        // heights there. Where they have none their own level for it, far
        // under the sea's: each float asks at its own points
        // ([`float_water`]), so a hull over the edge of a dry cell floats at
        // one end only.
        let inland = self.inland.clone();
        let water = |x: f32, z: f32| {
            water_over(Some(sea), inland.as_deref(), x, z).unwrap_or(m2_assets::water::NO_WATER)
        };
        let time = self.waves.then_some(self.time);
        for v in self.vehicles.iter_mut().flatten() {
            let held = v.held;
            let Some(hull) = v.hull.as_mut().filter(|_| !held) else {
                continue;
            };
            let touched = self
                .world
                .bodies
                .get(v.controller.chassis)
                .is_some_and(|b| {
                    b.colliders().iter().any(|&c| {
                        self.world
                            .narrow_phase
                            .contact_pairs_with(c)
                            .any(|p| p.has_any_active_contact())
                    })
                });
            let Some(b) = self.world.bodies.get_mut(v.controller.chassis) else {
                continue;
            };
            let place = *b.position();
            let turn = Quat::from_array(place.rotation.to_array());
            if v.wrecked {
                continue;
            }
            let wet = float_hull(hull, b, water, time, touched, dt);
            if wet == 0.0 {
                continue;
            }
            let velocity = vec3(b.linvel());
            b.set_linvel(vector(boat_drag(hull, turn, velocity, dt)), true);
        }
    }

    /// Flies helicopters as the 360 code's `_HelicopterPhysics` does
    /// ([`Rotor`]): the climb held spins its rotor up, and only at full
    /// speed does it hold its weight and climb; it rolls and pitches to
    /// the stick, pulls towards the speed asked and turns at the rate
    /// asked. The stick: the throttle ahead, the steering (positive left,
    /// as the wheels) its turn, [`fly`](Self::fly) its climb; it has no
    /// sideways slide. Nobody flying it, its stick is let go (as the
    /// game's message 0x6C5F1491 zeroes it) and wobbles
    /// ([`empty_wobble`]): in the air it sinks and drifts, on the ground
    /// its rotor winds down. Wrecked, its rotor winds down
    /// and it falls.
    fn fly_helicopters(&mut self, dt: f32) {
        for v in self.vehicles.iter_mut().flatten() {
            let Some(r) = v.rotor.as_mut().filter(|_| !v.held) else {
                continue;
            };
            let Some(b) = self.world.bodies.get(v.controller.chassis) else {
                continue;
            };
            let touching = b.colliders().iter().any(|&c| {
                self.world
                    .narrow_phase
                    .contact_pairs_with(c)
                    .any(shapes_meet)
            });
            let c = r.controls;
            let stick = if v.wrecked || c.parked {
                Stick::default()
            } else {
                Stick {
                    lift: if r.lift == KEEP_ROTOR_LIFT {
                        r.lift
                    } else {
                        r.lift.clamp(-1.0, 1.0)
                    },
                    yaw: -c.steer.clamp(-1.0, 1.0),
                    ahead: c.throttle.clamp(-1.0, 1.0),
                    right: r.strafe.clamp(-1.0, 1.0),
                }
            };
            r.state.spin(stick, v.wrecked, touching, r.water, dt);
            let Some(b) = self.world.bodies.get_mut(v.controller.chassis) else {
                continue;
            };
            let p = b.position();
            // An AI at the stick flies by its AI handling; with nobody
            // at it, the stick wobbles.
            let flight = if r.ai {
                r.flight_ai.unwrap_or(r.flight)
            } else {
                r.flight
            };
            let shake = if !r.driven && !v.wrecked {
                empty_wobble(self.time, r.state.ground)
            } else {
                [0.0; 3]
            };
            let flown = r.state.fly(
                &flight,
                stick,
                shake,
                Quat::from_array(p.rotation.to_array()),
                vec3(b.linvel()),
                vec3(b.angvel()),
                p.translation.y,
                b.mass(),
                WORLD_GRAVITY,
                dt,
            );
            if let Some((x, z)) = flown.spin_across {
                let w = vec3(b.angvel());
                b.set_angvel(vector(Vec3::new(x, w.y, z)), true);
            }
            b.apply_impulse(vector(flown.impulse), true);
            b.apply_torque_impulse(vector(Vec3::Y * flown.torque_y * dt), true);
            // Shaken by the air as its rotor turns, as much as it is
            // off the ground: a force at its centre of mass (0x821A31FC
            // hands Havok's applyForce its velocity change, F dt / mass).
            let (a, bb) = turbulence(
                r.phase,
                self.time,
                r.state.spin,
                r.state.air,
                r.state.ground,
            );
            let turn = Quat::from_array(b.position().rotation.to_array());
            let flat = |v: Vec3| v.with_y(0.0).normalize_or_zero();
            let push =
                (flat(turn * Vec3::X) * bb + flat(turn * Vec3::Z) * a) * b.mass() * TURBULENCE_PUSH;
            b.apply_impulse(vector(push * dt), true);
        }
    }

    /// Takes away loose pieces gone out of the world: past ±2,048 m
    /// high or low ([`crate::seats::out_of_world`]), as the 360 removes
    /// any object there (from the 360 code: `Removal_CheckHeight`
    /// 0x822569C0, run for each object through its method table
    /// 0x82105E50, hands it to the removal queue 0x822567D0). One that
    /// fell through the island (its ground streamed out) falls on until
    /// then. They are listed for [`take_out_of_world`](Self::take_out_of_world).
    fn settle_debris(&mut self) {
        let gone: Vec<usize> = (self.debris.iter().enumerate())
            .filter_map(|(i, h)| Some((i, self.world.bodies.get((*h)?)?)))
            .filter(|(_, b)| b.is_dynamic() && crate::seats::out_of_world(b.translation().y))
            .map(|(i, _)| i)
            .collect();
        for i in gone {
            self.remove_debris(DebrisId(i));
            self.out_of_world.push(DebrisId(i));
        }
    }

    /// The loose pieces taken away out of the world since last asked
    /// ([`settle_debris`](Self::settle_debris)).
    pub fn take_out_of_world(&mut self) -> Vec<DebrisId> {
        std::mem::take(&mut self.out_of_world)
    }

    /// Holds loose pieces to Havok's caps on a body's speeds, as the game
    /// sets them ([`MAX_LINEAR_SPEED`], [`MAX_ANGULAR_SPEED`]), before
    /// they move by them.
    fn cap_debris_speeds(&mut self) {
        for h in self.debris.iter().flatten() {
            let Some(b) = self.world.bodies.get_mut(*h) else {
                continue;
            };
            if !b.is_dynamic() {
                continue;
            }
            let (v, w) = (vec3(b.linvel()), vec3(b.angvel()));
            if v.length() > MAX_LINEAR_SPEED {
                b.set_linvel(vector(v.clamp_length_max(MAX_LINEAR_SPEED)), true);
            }
            if w.length() > MAX_ANGULAR_SPEED {
                b.set_angvel(vector(w.clamp_length_max(MAX_ANGULAR_SPEED)), true);
            }
        }
    }

    /// The loose pieces that have come onto ragdoll `id`'s bones since the
    /// last call: one hit per piece as it first touches (the 360 records
    /// a contact as it is made, 0x82162BB8), the bone it met the one that
    /// closed fastest.
    pub fn ragdoll_debris_hits(&mut self, id: RagdollId) -> Vec<DebrisHit> {
        let Some(doll) = self.ragdolls.get(id.0).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let debris: HashMap<r::RigidBodyHandle, usize> = self
            .debris
            .iter()
            .enumerate()
            .filter_map(|(k, h)| Some(((*h)?, k)))
            .collect();
        let mut best: HashMap<usize, DebrisHit> = HashMap::new();
        for bone in doll.bodies.iter().flatten() {
            let Some(b) = self.world.bodies.get(*bone) else {
                continue;
            };
            for &c in b.colliders() {
                for pair in self.world.narrow_phase.contact_pairs_with(c) {
                    if !pair.has_any_active_contact() {
                        continue;
                    }
                    let (mine_first, other) = if pair.collider1 == c {
                        (true, pair.collider2)
                    } else {
                        (false, pair.collider1)
                    };
                    let Some(oh) = self.world.colliders.get(other).and_then(|o| o.parent()) else {
                        continue;
                    };
                    let Some(&k) = debris.get(&oh) else {
                        continue;
                    };
                    let Some(m) = pair.manifolds().iter().find(|m| !m.points.is_empty()) else {
                        continue;
                    };
                    // Rapier's normal points from the first collider to
                    // the second: from the bone to the piece when the bone
                    // is first.
                    let n = vec3(m.data.normal);
                    let normal = if mine_first { n } else { -n };
                    let Some(piece) = self.world.bodies.get(oh) else {
                        continue;
                    };
                    // As the step that met began (the 360's event has the
                    // speeds they met at).
                    let before = |h: r::RigidBodyHandle, now: Vec3| {
                        self.velocity_before.get(&h).copied().unwrap_or(now)
                    };
                    let (vp, vb) = (
                        before(oh, vec3(piece.linvel())),
                        before(*bone, vec3(b.linvel())),
                    );
                    let closing = (vb - vp).dot(normal).max(0.0);
                    let size = crate::durability::crash_size(b.mass(), piece.mass(), closing);
                    let hit = DebrisHit {
                        debris: DebrisId(k),
                        size,
                        normal,
                        closing,
                        velocity: [vp, vb],
                    };
                    if best.get(&k).is_none_or(|h| h.closing < closing) {
                        best.insert(k, hit);
                    }
                }
            }
        }
        let doll = self.ragdolls[id.0].as_mut().expect("present");
        let was = std::mem::take(&mut doll.debris_touching);
        doll.debris_touching = best.keys().copied().collect();
        let mut hits: Vec<DebrisHit> = best
            .into_iter()
            .filter(|(k, _)| !was.contains(k))
            .map(|(_, h)| h)
            .collect();
        hits.sort_by_key(|h| h.debris.0);
        hits
    }

    /// Adds a loose piece where `at` (world space; scale ignored) puts it,
    /// flying at `velocity` (m/s) and turning at `spin` (radians a second
    /// about each axis).
    pub fn add_debris(
        &mut self,
        piece: &LoosePiece,
        at: Mat4,
        velocity: Vec3,
        spin: Vec3,
    ) -> DebrisId {
        self.add_falling_debris(piece, at, (velocity, spin), 1.0)
    }

    /// As [`add_debris`](Self::add_debris), pulled by `gravity` times the
    /// world's gravity (a weapon lying to be taken: its template's
    /// `PhysicsPropertyGravityScaler`).
    pub fn add_falling_debris(
        &mut self,
        piece: &LoosePiece,
        at: Mat4,
        (velocity, spin): (Vec3, Vec3),
        gravity: f32,
    ) -> DebrisId {
        let id = self.add_piece(
            piece,
            at,
            velocity,
            spin,
            r::InteractionGroups::new(DEBRIS, r::Group::ALL, r::InteractionTestMode::And),
        );
        if gravity != 1.0
            && let Some(b) = self.debris[id.0].and_then(|h| self.world.bodies.get_mut(h))
        {
            b.set_gravity_scale(gravity, true);
        }
        id
    }

    /// Gives a prop's body (a loose piece, a prop body, cargo) its
    /// template's `PhysicsPropertyGravityScaler` `scale`: pulled by
    /// [`prop_gravity_scale`]`(scale)` times the world's gravity.
    ///
    /// From the 360 code: building a prop's bodies (0x821831B0), each body
    /// that is neither fixed nor keyframed (motion byte +0xD8 not 6 or 7)
    /// is given a gravity action (vtable 0x820C8284) holding the scale,
    /// clamped to [-10, 10] (0x82DE8C30, 0x820BAEEC), whose step
    /// (0x82180778) gives it `(scale - 1) x mass x dt` of the world's
    /// gravity: in all, `scale` times the world's pull, which is what a
    /// rapier body's gravity scale is.
    pub fn set_debris_gravity(&mut self, id: DebrisId, scale: f32) {
        let scale = prop_gravity_scale(scale);
        if scale == 1.0 {
            return;
        }
        if let Some(b) = self
            .debris
            .get(id.0)
            .copied()
            .flatten()
            .and_then(|h| self.world.bodies.get_mut(h))
            && !b.is_fixed()
            && !b.is_kinematic()
        {
            b.set_gravity_scale(scale, true);
        }
    }

    /// Marks a loose piece or prop body as a "fake physics" prop's
    /// ([`crate::durability::FakeMass`]): a real body that moves into it
    /// knocks it away and is hardly slowed itself.
    ///
    /// From the 360 code: where a fake prop's body meets a real one that
    /// moves, the contact gets Havok's mass changer (0x82163308 ->
    /// 0x821620F0), which has the real body feel the prop as
    /// `min(m_prop, FakeToRealMassRatio x m_real)`. Every fake template in
    /// the install has the ratio at its default, 0.02 (from samples, 249
    /// records). Two fake props meet at full mass.
    ///
    /// Not Rapier's dominance: it solves the body on top as a fixed one,
    /// with no velocity, so a moving one went through the prop and left it
    /// where it was.
    pub fn set_debris_fake(&mut self, id: DebrisId) {
        if let Some(h) = self.debris.get(id.0).copied().flatten() {
            self.fakes.insert(h);
            self.slide_as_fake(h);
        }
    }

    /// Marks a fake physics prop riding a vehicle's bed as goods
    /// ([`add_cargo`](Self::add_cargo)): it slides at
    /// [`FAKE_PROP_FRICTION`], whatever its `PHY2` record gave, and its
    /// truck feels it as `min(m_prop, 0.02 x m_truck)`
    /// ([`goods_felt`]): its own mass for light goods (PirCon002's
    /// crates: 6 kg on 2600 kg).
    ///
    /// Not one of the fakes a standing one is
    /// ([`set_debris_fake`](Self::set_debris_fake)), whose mass is changed
    /// for the step: goods keep theirs, against each other too.
    pub fn set_cargo_fake(&mut self, id: DebrisId) {
        let Some(h) = self.debris.get(id.0).copied().flatten() else {
            return;
        };
        if self.cargo_bodies.contains(&h) {
            self.fake_goods.insert(h);
        }
        self.slide_as_fake(h);
    }

    /// Fake physics prop's body `h` slides at [`FAKE_PROP_FRICTION`].
    fn slide_as_fake(&mut self, h: r::RigidBodyHandle) {
        let colliders = match self.world.bodies.get(h) {
            Some(b) => b.colliders().to_vec(),
            None => return,
        };
        for c in colliders {
            if let Some(c) = self.world.colliders.get_mut(c) {
                c.set_friction(FAKE_PROP_FRICTION);
            }
        }
    }

    /// What goods `id` weigh and what vehicle `on` carrying them feels of
    /// that, kg ([`goods_felt`]), and whether they are a fake physics
    /// prop. For the log.
    pub fn goods_weight(&self, id: DebrisId, on: VehicleId) -> Option<(f32, f32, bool)> {
        let h = (*self.debris.get(id.0)?)?;
        let good = self.world.bodies.get(h)?.mass();
        let v = self.vehicles.get(on.0)?.as_ref()?;
        let truck = self.world.bodies.get(v.controller.chassis)?.mass();
        let fake = self.fake_goods.contains(&h);
        Some((
            good,
            good * goods_felt(truck, good, fake, v.listens()),
            fake,
        ))
    }

    /// Whether `id` is a fake physics prop's body
    /// ([`set_debris_fake`](Self::set_debris_fake)).
    pub fn debris_fake(&self, id: DebrisId) -> bool {
        let body = self.debris.get(id.0).copied().flatten();
        body.is_some_and(|h| self.fakes.contains(&h))
    }

    /// As [`add_debris`](Self::add_debris), a piece `parent` (an entity)
    /// broke into: solid to people, limp bodies, vehicles and other
    /// pieces, as any loose piece is.
    ///
    /// From the 360 code: a debris body takes a prop's layers (0x8218B728),
    /// a light one a loose prop's ([`collision_layers::LOOSE_PROP`], as
    /// 0x82155328 reads its spawn record's bit 0x10). The world's filter
    /// has those meet people (21), ragdolls (20) and vehicles (8, 9). Each
    /// piece is a physics object of its own, with a system group of its
    /// own, so the pieces of one break-up meet each other too; light ones
    /// of two break-ups don't ([`rubble_sub_system`]).
    ///
    /// `tonnes` is what its `PHY2` body weighs (0x8220A760 asks the physics
    /// resource), which decides whether it is light, whatever its template
    /// says it weighs (`piece`'s mass).
    ///
    /// A piece under [`SMALL_PIECE`] across has no body at all
    /// ([`add_small_piece`](Self::add_small_piece)).
    pub fn add_rubble(
        &mut self,
        piece: &LoosePiece,
        at: Mat4,
        velocity: Vec3,
        spin: Vec3,
        parent: u32,
        tonnes: f32,
    ) -> DebrisId {
        if piece.is_small() {
            // It starts at its parent's velocity: a building's or a
            // fixed prop's, none. No blast reaches it (Havok's explosion
            // pushes bodies only), so whatever throw it was given here
            // goes unused: it drops where it broke off.
            return self.add_small_piece(piece, at, Vec3::ZERO);
        }
        let id = self.add_debris(piece, at, velocity, spin);
        let sub = rubble_sub_system(parent, tonnes);
        let colliders = self.debris[id.0]
            .and_then(|h| self.world.bodies.get(h))
            .map(|b| b.colliders().to_vec())
            .unwrap_or_default();
        for h in colliders {
            if let Some(c) = self.world.colliders.get_mut(h) {
                c.user_data |= sub << SUB_SYSTEM_SHIFT;
            }
        }
        id
    }

    /// A broken-off piece too small for a body ([`LoosePiece::is_small`]).
    ///
    /// From the 360 code: such a piece goes on a list of its own
    /// (0x823FD540) that the physics step moves each tick (0x82153238 to
    /// 0x8218B8D0): its velocity (its `InitialVelocity`'s
    /// `LinearVelocity`, set when the spawn completes to its parent's
    /// linear velocity, 0x8220A9A8, its spin none) gains
    /// [`SMALL_PIECE_FALL`] down a second, then it
    /// moves by it. It meets nothing, doesn't turn, and is only kept
    /// inside the world's box (0x8227A028) until its object goes.
    /// Here a body that meets nothing, can't turn, and falls as fast.
    pub fn add_small_piece(&mut self, piece: &LoosePiece, at: Mat4, velocity: Vec3) -> DebrisId {
        let (_, rotation, translation) = at.to_scale_rotation_translation();
        let body = self.world.insert_body(
            r::RigidBodyBuilder::dynamic()
                .pose(pose(translation, rotation.normalize()))
                .linvel(vector(velocity))
                .lock_rotations(),
        );
        let collider = r::ColliderBuilder::new(piece.shape.clone())
            .mass_properties(piece.mass_properties())
            .collision_groups(r::InteractionGroups::new(
                RUBBLE,
                r::Group::NONE,
                r::InteractionTestMode::And,
            ));
        insert_collider(&mut self.world, collider, Some(body));
        self.debris.push(Some(body));
        DebrisId(self.debris.len() - 1)
    }

    /// A whole prop as a loose body of its own from the start, at rest,
    /// meeting vehicles' hulls and other props as the 360's props do (gap
    /// P7; the port's props are fixed until knocked loose). For the
    /// props benchmark (`propbench`); nothing in play makes these yet.
    pub fn add_prop_body(&mut self, piece: &LoosePiece, at: Mat4, asleep: bool) -> DebrisId {
        let id = self.add_piece(
            piece,
            at,
            Vec3::ZERO,
            Vec3::ZERO,
            r::InteractionGroups::new(
                DEBRIS,
                r::Group::ALL.difference(RUBBLE),
                r::InteractionTestMode::And,
            ),
        );
        // Put to sleep where it is placed (`asleep`): it stays until
        // something touches it, as a prop at rest in its layer.
        if let Some(h) = self.debris[id.0] {
            let mut rest = Rest::default();
            if let Some(b) = self.world.bodies.get_mut(h) {
                // Rapier's own sleep off first (touching its activation
                // wakes it), then asleep if so placed.
                rest_hand_off(b, false);
                if asleep {
                    b.sleep();
                    rest.asleep = true;
                    self.prop_sleep.push(h);
                }
            }
            self.prop_rest.insert(h, rest);
        }
        id
    }

    /// As [`add_debris`](Self::add_debris), a piece of goods riding loose
    /// on a vehicle's load bed ([`CARGO`]): it lies on the bed's own shapes
    /// ([`add_bed`](Self::add_bed)) and slides, tips and falls off as the
    /// vehicle turns, brakes and hits, held there by friction alone (its
    /// [`LoosePiece::material`] and the bed's).
    pub fn add_cargo(&mut self, piece: &LoosePiece, at: Mat4) -> DebrisId {
        let id = self.add_piece(
            piece,
            at,
            Vec3::ZERO,
            Vec3::ZERO,
            r::InteractionGroups::new(
                CARGO,
                r::Group::ALL
                    .difference(VEHICLE)
                    .difference(BOAT_HULL)
                    .difference(RUBBLE),
                r::InteractionTestMode::And,
            ),
        );
        // Added asleep, at rest, as the 360 adds every body it builds: the
        // physics manager's flush of its pending additions (0x82165958)
        // hands each to the world's add (0x82622068, or 0x82627C68 for
        // seven or more) with its activation argument 0 (`li r6,0x0` at
        // 0x82165A18). Inferred from Havok's add-entity API: 0 is "do not
        // activate". It wakes when something awake touches it (Rapier's
        // islands, as Havok's), not before.
        if let Some(h) = self.debris[id.0]
            && let Some(b) = self.world.bodies.get_mut(h)
        {
            b.set_linvel(vector(Vec3::ZERO), false);
            b.set_angvel(vector(Vec3::ZERO), false);
            // Made without continuous collision, and from the next step given
            // its truck's setting while it is on one ([`Physics::goods_riding`]).
            // It must not have it on by itself: Rapier sweeps two bodies'
            // world motions against each other when just one of them has it
            // on, and that (inferred) let a crate the bed's walls press on
            // through them (nightly PirCon002 and its game check: the T300's rum
            // crates went out through the tailgate, 24 of 25 in 2.5 s pulling
            // away, and up to 20 of 25 in 30 s cruising at 11 m/s over bumps
            // while steering). With both on or both off they are never swept
            // against each other, and `hold_goods_out_of_beds` keeps goods
            // off the walls. Checked on an invented truck only, where goods
            // swept against an unswept truck do get out
            // (`a_load_stays_behind_its_tailgate_pulling_away_and_cruising`);
            // that nightly run was not repeated with the T300's own bed.
            // Invented: the 360's bodies are Havok's, whose quality types
            // the port doesn't model.
            b.enable_ccd(false);
            b.sleep();
            // Rapier wakes a body whose colliders were just added at the
            // next step: asleep again after it, unless something awake
            // touches it by then (a moving truck's bed wakes it, as Havok's
            // islands would).
            self.cargo_sleep.push(h);
            // The asleep vehicles it may be loaded on stay so with it: their
            // bed meets it at these steps too, and a new contact wakes both
            // in Rapier.
            let beds: Vec<r::RigidBodyHandle> = self
                .vehicles
                .iter()
                .flatten()
                .filter(|v| v.bed && v.rest.is_some_and(|r| r.asleep))
                .map(|v| v.controller.chassis)
                .filter(|c| self.world.bodies.get(*c).is_some_and(|b| b.is_sleeping()))
                .collect();
            // And the goods already asleep: the 360 builds a batch over
            // several updates within its rebuild's budget (0x82152780;
            // Xenia settle8: 7 crates, then 3 a tenth of a second later), each
            // added inactive into the one island that stays asleep; the
            // new one's first contacts with them would wake both in Rapier.
            let asleep_goods: Vec<r::RigidBodyHandle> = self
                .cargo_bodies
                .iter()
                .copied()
                .filter(|c| self.world.bodies.get(*c).is_some_and(|b| b.is_sleeping()))
                .collect();
            for c in beds.into_iter().chain(asleep_goods) {
                if !self.cargo_sleep.contains(&c) {
                    self.cargo_sleep.push(c);
                }
            }
            self.cargo_bodies.push(h);
        }
        id
    }

    /// Whether body `h`'s collision is paired with an awake, moving body's
    /// (their boxes meet: Rapier's narrow phase has the pair); with
    /// `gap_only`, only a pair with no contact point yet (one in contact
    /// Rapier's islands wake by themselves).
    fn paired_with_awake(&self, h: r::RigidBodyHandle, gap_only: bool) -> bool {
        self.paired_with_awake_except(h, gap_only, &[])
    }

    /// [`paired_with_awake`](Self::paired_with_awake), not counting the
    /// bodies in `except`.
    fn paired_with_awake_except(
        &self,
        h: r::RigidBodyHandle,
        gap_only: bool,
        except: &[r::RigidBodyHandle],
    ) -> bool {
        let Some(b) = self.world.bodies.get(h) else {
            return false;
        };
        b.colliders().iter().any(|&c| {
            self.world.narrow_phase.contact_pairs_with(c).any(|pair| {
                if gap_only && pair.has_any_active_contact() {
                    return false;
                }
                let other = if pair.collider1 == c {
                    pair.collider2
                } else {
                    pair.collider1
                };
                self.world
                    .colliders
                    .get(other)
                    .and_then(|o| o.parent())
                    .filter(|&ob| ob != h && !except.contains(&ob))
                    .and_then(|ob| self.world.bodies.get(ob))
                    .is_some_and(|ob| ob.is_dynamic() && !ob.is_sleeping())
            })
        })
    }

    /// Wakes loose piece `id`.
    pub fn wake_debris(&mut self, id: DebrisId) {
        let Some(h) = self.debris.get(id.0).copied().flatten() else {
            return;
        };
        self.let_go(h);
        if let Some(b) = self.world.bodies.get_mut(h) {
            b.wake_up(true);
        }
    }

    /// Body `h` is woken by the game (a push, a velocity set, a move or its
    /// driver), not by Rapier finding its contacts: it is no longer put
    /// back to sleep with the goods just loaded (`cargo_sleep`), nor, if it
    /// was only just made, after its first step (`prop_sleep`).
    fn let_go(&mut self, h: r::RigidBodyHandle) {
        self.cargo_sleep.retain(|&e| e != h);
        self.prop_sleep.retain(|&e| e != h);
    }

    /// [`let_go`](Self::let_go) for vehicle `id`'s chassis.
    fn let_go_vehicle(&mut self, id: VehicleId) {
        if let Some(c) = self
            .vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .map(|v| v.controller.chassis)
        {
            self.let_go(c);
        }
    }

    /// Whether loose piece `id` is asleep (not simulated until something
    /// awake touches it).
    pub fn debris_asleep(&self, id: DebrisId) -> Option<bool> {
        let h = (*self.debris.get(id.0)?)?;
        Some(self.world.bodies.get(h)?.is_sleeping())
    }

    /// Puts vehicle `id`'s own collision, `shape` (its `PHY2`, model
    /// space), on it for the goods riding it to lie on ([`BED`]): a
    /// pickup's bed floor and sides, solid where its model has solid ones
    /// ([`crate::vehicle::load_bed`]). No good crosses them
    /// ([`hold_goods_out_of_beds`](Self::hold_goods_out_of_beds)).
    /// Nothing but goods meets it, and it adds nothing to the mass. Once a
    /// vehicle; false if it isn't placed.
    ///
    /// It holds them by the bounce of the vehicle's own body
    /// ([`CollisionShape::material`]; the commonest body's without one)
    /// and by its chassis's friction: a car's is its hull's
    /// ([`car_hull_friction`]: none while upright), as the 360 truck's bed
    /// is its chassis body's own collision (Xenia cargo4: the T300's one
    /// body read friction 0.0 at every sample, parked and driven, and its
    /// jugs crept rearward on it while it stood parked, pitched 0.7 deg).
    /// Anything else's is its body's.
    pub fn add_bed(&mut self, id: VehicleId, shape: &CollisionShape) -> bool {
        let Some(v) = self.vehicles.get_mut(id.0).and_then(Option::as_mut) else {
            return false;
        };
        if !v.bed {
            v.bed = true;
            let bed = shape.material.unwrap_or(BodyMaterial::COMMON);
            let up = self
                .world
                .bodies
                .get(v.controller.chassis)
                .map_or(Vec3::Y, |b| {
                    Quat::from_array(b.position().rotation.to_array()) * Vec3::Y
                });
            // The hull's friction from the start; the car's step keeps
            // every collider on its chassis at it from then on.
            let friction = if v.car_hull {
                car_hull_friction(up.y)
            } else {
                bed.friction
            };
            // Solid pieces each as a collider of their own, as the chassis's
            // are: Rapier sizes a body by its colliders' bounding spheres, so
            // one round them all would change how an empty truck is swept.
            let pieces = match shape.shape.as_compound() {
                Some(all) => all.shapes().to_vec(),
                None => vec![(r::Pose::IDENTITY, shape.shape.clone())],
            };
            let chassis = v.controller.chassis;
            for (at, piece) in pieces {
                let collider = r::ColliderBuilder::new(piece)
                    .position(at)
                    .density(0.0)
                    .friction(friction)
                    .friction_combine_rule(r::CoefficientCombineRule::Min)
                    .restitution(bed.restitution)
                    .collision_groups(r::InteractionGroups::new(
                        BED,
                        CARGO,
                        r::InteractionTestMode::And,
                    ));
                insert_collider(&mut self.world, collider, Some(chassis));
            }
            // The bed is the 360 truck's own collision from the start, so
            // adding it here wakes nothing: Rapier wakes a body at the step
            // after a collider is added to it, and an asleep truck goes back
            // to sleep after those steps with what is loaded on it
            // (`cargo_sleep`), unless the game wakes it first.
            if (v.rest.is_some_and(|r| r.asleep)
                || self
                    .world
                    .bodies
                    .get(chassis)
                    .is_some_and(|b| b.is_sleeping()))
                && !self.cargo_sleep.contains(&chassis)
            {
                self.cargo_sleep.push(chassis);
            }
        }
        true
    }

    fn add_piece(
        &mut self,
        piece: &LoosePiece,
        at: Mat4,
        velocity: Vec3,
        spin: Vec3,
        groups: r::InteractionGroups,
    ) -> DebrisId {
        let (_, rotation, translation) = at.to_scale_rotation_translation();
        let body = self.world.insert_body(
            r::RigidBodyBuilder::dynamic()
                .pose(pose(translation, rotation.normalize()))
                .linvel(vector(velocity))
                .angvel(vector(spin))
                .linear_damping(piece.material.linear_damping)
                .angular_damping(piece.material.angular_damping)
                .ccd_enabled(true),
        );
        // A system group of its own until it is grouped with the rest of its
        // object ([`group_debris`](Self::group_debris)).
        let system = self.new_system();
        let collider = r::ColliderBuilder::new(piece.shape.clone())
            .mass_properties(piece.mass_properties())
            .friction(piece.material.friction)
            .restitution(piece.material.restitution)
            .collision_groups(groups)
            .user_data(system)
            .active_hooks(r::ActiveHooks::FILTER_CONTACT_PAIRS);
        insert_collider(&mut self.world, collider, Some(body));
        self.debris.push(Some(body));
        DebrisId(self.debris.len() - 1)
    }

    /// A fresh system group ([`filtered_apart`]): the next of the world's
    /// counter, 1 to 0xFFFE, as 0x8216C428 counts them.
    fn new_system(&mut self) -> u128 {
        self.next_system = if self.next_system >= 0xFFFE {
            1
        } else {
            self.next_system + 1
        };
        u128::from(self.next_system)
    }

    /// Where a loose piece is now (its node's place, world space).
    pub fn debris_place(&self, id: DebrisId) -> Option<Mat4> {
        let h = (*self.debris.get(id.0)?)?;
        let p = self.world.bodies.get(h)?.position();
        Some(Mat4::from_rotation_translation(
            Quat::from_array(p.rotation.to_array()),
            vec3(p.translation),
        ))
    }

    /// How a loose piece is moving now: its velocity (m/s) and its spin
    /// (radians a second about each world axis).
    pub fn debris_velocity(&self, id: DebrisId) -> Option<(Vec3, Vec3)> {
        let h = (*self.debris.get(id.0)?)?;
        let b = self.world.bodies.get(h)?;
        Some((vec3(b.linvel()), vec3(b.angvel())))
    }

    /// Puts a loose piece at `at` (world space), at rest.
    pub fn move_debris(&mut self, id: DebrisId, at: Mat4) {
        let Some(b) = self
            .debris
            .get(id.0)
            .copied()
            .flatten()
            .and_then(|h| self.world.bodies.get_mut(h))
        else {
            return;
        };
        let (_, rotation, translation) = at.to_scale_rotation_translation();
        b.set_position(pose(translation, rotation.normalize()), true);
        b.set_linvel(vector(Vec3::ZERO), true);
        b.set_angvel(vector(Vec3::ZERO), true);
    }

    /// Marks `pieces` as one broken model placed at `at` (world space;
    /// scale ignored). From the 360 code: a model whose state changes has
    /// its physics rebuilt for the parts it now shows (0x8222D2F0 sets the
    /// state, 0x821C7648, and queues 0x82182CE8; 0x82152780 tears it down
    /// and sets it up again, 0x821831B0), so its pieces stay bodies of its
    /// entity, and a path search sizes any of them up by the box round all
    /// of them in the entity's frame (0x821861B0, 0x82182E90).
    pub fn group_debris(&mut self, pieces: &[DebrisId], at: Mat4) {
        let (_, rotation, translation) = at.to_scale_rotation_translation();
        let place = pose(translation, rotation.normalize());
        let bodies: Arc<[r::RigidBodyHandle]> = pieces
            .iter()
            .filter_map(|d| self.debris.get(d.0).copied().flatten())
            .collect();
        // One object: one system group, so its pieces never meet each
        // other ([`filtered_apart`]).
        let system = self.new_system();
        for &b in bodies.iter() {
            self.debris_groups.insert(b, (place, bodies.clone()));
            let colliders: Vec<_> = self
                .world
                .bodies
                .get(b)
                .map(|rb| rb.colliders().to_vec())
                .unwrap_or_default();
            for h in colliders {
                if let Some(c) = self.world.colliders.get_mut(h) {
                    c.user_data = system;
                }
            }
        }
    }

    /// The box round the pieces of the broken model `body` is one of
    /// ([`group_debris`](Self::group_debris)), in its frame, and its place.
    fn debris_box(&self, body: r::RigidBodyHandle) -> Option<(r::Pose, r::Aabb)> {
        let (place, bodies) = self.debris_groups.get(&body)?;
        let mut out: Option<r::Aabb> = None;
        for &b in bodies.iter() {
            let Some(rb) = self.world.bodies.get(b) else {
                continue;
            };
            for &h in rb.colliders() {
                let Some(c) = self.world.colliders.get(h) else {
                    continue;
                };
                let a = c.shape().compute_aabb(&place.inv_mul(c.position()));
                out = Some(match out {
                    Some(o) => rapier3d::geometry::BoundingVolume::merged(&o, &a),
                    None => a,
                });
            }
        }
        Some((*place, out?))
    }

    /// Adds `velocity` (m/s) to loose piece `id`'s, waking it (a blast's
    /// push on a body that was at rest).
    pub fn push_debris(&mut self, id: DebrisId, velocity: Vec3) {
        let Some(h) = self.debris.get(id.0).copied().flatten() else {
            return;
        };
        self.let_go(h);
        if let Some(b) = self.world.bodies.get_mut(h) {
            let v = vec3(b.linvel()) + velocity;
            b.set_linvel(vector(v), true);
        }
    }

    /// How many loose pieces are awake (moving, not put to sleep).
    pub fn debris_awake(&self) -> usize {
        self.debris
            .iter()
            .flatten()
            .filter(|h| {
                self.world
                    .bodies
                    .get(**h)
                    .is_some_and(|b| b.is_dynamic() && !b.is_sleeping())
            })
            .count()
    }

    /// The loose pieces awake ([`debris_awake`](Self::debris_awake)): each
    /// one's id, where it is and how fast it moves.
    pub fn debris_awake_list(&self) -> Vec<(DebrisId, Vec3, f32)> {
        self.debris
            .iter()
            .enumerate()
            .filter_map(|(i, h)| {
                let b = self.world.bodies.get((*h)?)?;
                (b.is_dynamic() && !b.is_sleeping()).then(|| {
                    (
                        DebrisId(i),
                        vec3(b.translation()),
                        vec3(b.linvel()).length(),
                    )
                })
            })
            .collect()
    }

    pub fn remove_debris(&mut self, id: DebrisId) {
        if let Some(h) = self.debris.get(id.0).copied().flatten() {
            self.debris_groups.remove(&h);
        }
        if let Some(h) = self.debris.get_mut(id.0).and_then(Option::take) {
            self.world.remove_body_with_colliders(h, true);
        }
    }

    /// The game's ragdolls' bodies are held to Havok's speed limits the
    /// 360's ragdoll builder gives them ([`RAGDOLL_MAX_SPEED`],
    /// [`RAGDOLL_MAX_SPIN`]); rapier has none of its own.
    fn cap_ragdoll_speeds(&mut self) {
        for doll in self.ragdolls.iter().flatten() {
            if doll.joint_handles.is_empty() {
                continue;
            }
            for h in doll.bodies.iter().flatten() {
                if let Some(b) = self.world.bodies.get_mut(*h) {
                    let v = vec3(b.linvel());
                    if v.length() > RAGDOLL_MAX_SPEED {
                        b.set_linvel(vector(v * (RAGDOLL_MAX_SPEED / v.length())), true);
                    }
                    let w = vec3(b.angvel());
                    if w.length() > RAGDOLL_MAX_SPIN {
                        b.set_angvel(vector(w * (RAGDOLL_MAX_SPIN / w.length())), true);
                    }
                }
            }
        }
    }

    /// The game's ragdolls fall harder for their first moments: each of
    /// their bodies is pulled by gravity times
    /// [`heavy_gravity`](crate::ragdoll_launch::heavy_gravity) of its age
    /// more, while the step is under 0.1 s (from the 360 code: the ragdoll
    /// controller's update, 0x82428768).
    fn weigh_down_ragdolls(&mut self, dt: f32) {
        let gravity = vec3(self.world.gravity);
        for doll in self.ragdolls.iter_mut().flatten() {
            let age = doll.age;
            doll.age += dt;
            if doll.joint_handles.is_empty() || dt >= 0.1 {
                continue;
            }
            let k = crate::ragdoll_launch::heavy_gravity(age);
            if k <= 0.0 {
                continue;
            }
            for h in doll.bodies.iter().flatten() {
                if let Some(b) = self.world.bodies.get_mut(*h) {
                    let pull = gravity * (k * b.mass() * dt);
                    b.apply_impulse(vector(pull), true);
                }
            }
        }
    }

    /// Throws ragdoll `id` as a blast's launch does (from the 360 code,
    /// 0x82428910): the bone whose body's centre is nearest `point` is
    /// struck and the point moves onto it; each bone takes `velocity`
    /// times its [`bone_factor`](crate::ragdoll_launch::bone_factor) times
    /// its mass times [`BONE_SHARE`](crate::ragdoll_launch::BONE_SHARE), at
    /// most [`MASS_CAP`](crate::ragdoll_launch::MASS_CAP) times its mass,
    /// at the midpoint of the point and its centre.
    pub fn launch_ragdoll(&mut self, id: RagdollId, velocity: Vec3, point: Vec3) {
        use crate::ragdoll_launch::{BONE_SHARE, MASS_CAP, bone_factor};
        let Some(doll) = self.ragdolls.get(id.0).and_then(Option::as_ref) else {
            return;
        };
        let handles: Vec<r::RigidBodyHandle> = doll.bodies.iter().flatten().copied().collect();
        let centre = |w: &r::PhysicsWorld, h: r::RigidBodyHandle| {
            w.bodies.get(h).map(|b| vec3(b.center_of_mass()))
        };
        let Some((struck, at)) = handles
            .iter()
            .filter_map(|&h| Some((h, centre(&self.world, h)?)))
            .min_by(|a, b| {
                a.1.distance_squared(point)
                    .total_cmp(&b.1.distance_squared(point))
            })
        else {
            return;
        };
        for h in handles {
            let Some(b) = self.world.bodies.get_mut(h) else {
                continue;
            };
            let c = vec3(b.center_of_mass());
            let f = bone_factor(h == struck, c.distance(at));
            let mut impulse = velocity * (f * b.mass() * BONE_SHARE);
            let cap = b.mass() * MASS_CAP;
            if impulse.length() > cap {
                impulse = impulse * (cap / impulse.length());
            }
            b.apply_impulse_at_point(vector(impulse), vector((at + c) * 0.5), true);
        }
    }

    /// Turns ragdoll `id`'s joint motors on or off (from the 360 code,
    /// 0x82191118; [`crate::ragdoll_launch`]): on, each joint is driven to
    /// its rest by [`motor_force`](crate::ragdoll_launch::motor_force) of
    /// the seconds since. Only the game's ragdoll has motors.
    pub fn power_ragdoll(&mut self, id: RagdollId, on: bool) {
        let Some(doll) = self.ragdolls.get_mut(id.0).and_then(Option::as_mut) else {
            return;
        };
        if doll.joint_handles.is_empty() || on == doll.powered.is_some() {
            return;
        }
        doll.powered = on.then_some(0.0);
        if !on {
            let handles = doll.joint_handles.clone();
            self.set_ragdoll_motors(&handles, None, 0.0);
        }
    }

    /// Whether ragdoll `id`'s joint motors are on.
    pub fn ragdoll_powered(&self, id: RagdollId) -> Option<bool> {
        Some(self.ragdolls.get(id.0)?.as_ref()?.powered.is_some())
    }

    /// Aims every free angle of the joints `handles` at its rest with at
    /// most `force` (none: motors off).
    fn set_ragdoll_motors(
        &mut self,
        handles: &[r::ImpulseJointHandle],
        force: Option<f32>,
        dt: f32,
    ) {
        for &h in handles {
            // How far the joint is off its rest, about each of its axes
            // (the second body's frame against the first's).
            let angles = self.world.impulse_joints.get(h).and_then(|j| {
                let b1 = self.world.bodies.get(j.body1())?;
                let b2 = self.world.bodies.get(j.body2())?;
                let q = |p: &r::Pose| Quat::from_array(p.rotation.to_array());
                let f1 = q(b1.position()) * q(&j.data.local_frame1);
                let f2 = q(b2.position()) * q(&j.data.local_frame2);
                Some((f1.inverse() * f2).to_scaled_axis())
            });
            let Some(j) = self.world.impulse_joints.get_mut(h, true) else {
                continue;
            };
            for (k, axis) in [r::JointAxis::AngX, r::JointAxis::AngY, r::JointAxis::AngZ]
                .into_iter()
                .enumerate()
            {
                if j.data.locked_axes.contains(axis.into()) {
                    continue;
                }
                match force {
                    Some(f) => {
                        let speed = recovery_speed(angles.map_or(0.0, |a| a[k]), dt);
                        j.data
                            .set_motor_model(axis, r::MotorModel::ForceBased)
                            .set_motor_velocity(axis, speed, RAGDOLL_MOTOR_DAMPING / dt.max(1e-4))
                            .set_motor_max_force(axis, f);
                    }
                    None => {
                        j.data
                            .set_motor_position(axis, 0.0, 0.0, 0.0)
                            .set_motor_max_force(axis, 0.0);
                    }
                }
            }
        }
    }

    /// Each update of the game's ragdolls, before the step (from the 360
    /// code, the limp body's update 0x82190470; [`crate::ragdoll_launch`]):
    /// touching something two updates in a row turns the motors off; while
    /// on, their force builds; touching nothing, the body tumbles.
    fn drive_ragdolls(&mut self, dt: f32) {
        use crate::ragdoll_launch::{MOTOR_OFF_TOUCHES, motor_force, spin_axis, spin_push};
        for i in 0..self.ragdolls.len() {
            let id = RagdollId(i);
            let Some(doll) = self.ragdolls[i].as_ref() else {
                continue;
            };
            if doll.joint_handles.is_empty() {
                continue;
            }
            let touching = self.ragdoll_touching(id).unwrap_or(false);
            let doll = self.ragdolls[i].as_mut().expect("present");
            doll.touches = if touching { doll.touches + 1 } else { 0 };
            if doll.touches >= MOTOR_OFF_TOUCHES && doll.powered.is_some() {
                self.power_ragdoll(id, false);
            }
            let doll = self.ragdolls[i].as_mut().expect("present");
            if let Some(t) = &mut doll.powered {
                *t += dt;
                let force = motor_force(*t);
                let handles = doll.joint_handles.clone();
                self.set_ragdoll_motors(&handles, Some(force), dt);
            }
            if touching {
                continue;
            }
            let doll = self.ragdolls[i].as_ref().expect("present");
            let Some(pelvis) = doll.pelvis else {
                continue;
            };
            let Some(root) = doll.bodies.iter().flatten().next().copied() else {
                continue;
            };
            let Some(b) = self.world.bodies.get(root) else {
                continue;
            };
            let (v, w) = (vec3(b.linvel()), vec3(b.angvel()));
            let Some(nodes) = self.ragdoll_nodes(id) else {
                continue;
            };
            let p = nodes[pelvis];
            let fallback = p.x_axis.truncate() + p.z_axis.truncate();
            let Some(axis) = spin_axis(v, w, fallback) else {
                continue;
            };
            let pivot = p.w_axis.truncate();
            let handles: Vec<r::RigidBodyHandle> = self.ragdolls[i]
                .as_ref()
                .expect("present")
                .bodies
                .iter()
                .flatten()
                .copied()
                .collect();
            for h in handles {
                if let Some(b) = self.world.bodies.get_mut(h) {
                    let push = spin_push(axis, pivot, vec3(b.center_of_mass()), b.mass(), dt);
                    b.apply_impulse(vector(push), true);
                }
            }
        }
    }

    /// Adds a vehicle built from `spec`, its wheels resting on the ground
    /// at `position` (the model's origin) facing `yaw` (radians clockwise
    /// from `+z`).
    /// Builds a turret's gun as a body of its own ([`GunHinge`]) on the
    /// turret's body, hinged across at its trunnions (`trunnion`, model
    /// space): within its template's pitch limits, its motor as strong as
    /// its mass x (20 + 6 x its pitch acceleration). The vehicle stands at
    /// `position`, turned `rotation`.
    #[allow(clippy::too_many_arguments)]
    fn add_gun(
        &mut self,
        gun: &crate::vehicle::GunBody,
        chassis_mass: f32,
        trunnion: Vec3,
        turret: r::RigidBodyHandle,
        position: Vec3,
        rotation: Quat,
        tuning: Option<crate::tuning::TurretTuning>,
        groups: r::InteractionGroups,
        friction: f32,
    ) -> GunHinge {
        // Sized against the chassis as the turret is ([`hinge_body`]; Xenia
        // tank3b: the M1A2's gun 320 kg, as its turret).
        let m = hinge_body(gun.mass, chassis_mass);
        let body = self.world.insert_body(
            r::RigidBodyBuilder::dynamic()
                .pose(pose(position, rotation))
                .linear_damping(BodyMaterial::COMMON.linear_damping)
                .angular_damping(BodyMaterial::COMMON.angular_damping)
                .ccd_enabled(true),
        );
        let props = r::MassProperties::with_inertia_matrix(
            vector(m.centre_of_mass),
            m.mass,
            rapier3d::math::Matrix::from_cols_array(
                &((m.inertia + m.inertia.transpose()) * 0.5).to_cols_array(),
            ),
        );
        let shapes = gun.shapes.iter().filter_map(|v| {
            let points: Vec<_> = v.iter().map(|&p| vector(p)).collect();
            r::SharedShape::convex_hull(&points)
        });
        for (i, shape) in shapes.enumerate() {
            let c = r::ColliderBuilder::new(shape)
                .friction(friction)
                .friction_combine_rule(r::CoefficientCombineRule::Min)
                .collision_groups(groups);
            let c = if i == 0 {
                c.mass_properties(props)
            } else {
                c.density(0.0)
            };
            insert_collider(&mut self.world, c, Some(body));
        }
        let force = m.mass * (20.0 + 6.0 * tuning.map_or(0.0, |t| t.pitch_accel));
        // About +x (the pitch axis's default, `X_AXIS`), so a pitch up is
        // a turn by minus it: its limits `MinPitch`..`MaxPitch` the other
        // way round.
        let mut joint = r::RevoluteJointBuilder::new(r::Vector::X)
            .local_anchor1(vector(trunnion))
            .local_anchor2(vector(trunnion))
            .contacts_enabled(false)
            .motor_model(r::MotorModel::ForceBased)
            .motor_max_force(force);
        if let Some((lo, hi)) = tuning.map(|t| t.pitch)
            && hi - lo < std::f32::consts::TAU - 0.01
        {
            joint = joint.limits([-hi, -lo]);
        }
        let joint = self.world.insert_impulse_joint(turret, body, joint);
        GunHinge {
            body,
            joint,
            force,
            target: 0.0,
            last: 0.0,
        }
    }

    pub fn add_vehicle(&mut self, spec: &VehicleSpec, position: Vec3, yaw: f32) -> VehicleId {
        self.add_vehicle_turned(spec, position, Quat::from_rotation_y(yaw))
    }

    /// [`add_vehicle`](Self::add_vehicle) turned by `rotation`: tilted to
    /// the ground it rests on ([`VehicleSpec::rest_on`]).
    pub fn add_vehicle_turned(
        &mut self,
        spec: &VehicleSpec,
        position: Vec3,
        rotation: Quat,
    ) -> VehicleId {
        let (lo, hi) = spec.hull;
        // The hull clears the ground by the wheels' lower half.
        let floor = spec
            .wheels
            .iter()
            .map(|w| w.centre.y)
            .fold(lo.y, f32::max)
            .min(hi.y - 0.2);
        let mut half = Vec3::new(
            (hi.x - lo.x) * 0.5,
            (hi.y - floor) * 0.5,
            (hi.z - lo.z) * 0.5,
        )
        .max(Vec3::splat(0.1));
        if spec.is_helicopter() {
            half.x = half.x.min(FUSELAGE_HALF);
        }
        let centre = Vec3::new((lo.x + hi.x) * 0.5, floor + half.y, (lo.z + hi.z) * 0.5);
        // Swept, as loose pieces are: at speed a step carries it further
        // than a fence or a post is thick, and the hull would end up
        // inside one (a static's triangles have no inside to push it out
        // of the way it came).
        let body = self.world.insert_body(
            r::RigidBodyBuilder::dynamic()
                .pose(pose(position, rotation))
                // Its chassis body's damping as the 360 body builder gives
                // it ([`BodyMaterial::of`]): none against its motion (the
                // rigid-body defaults', 0x82621820: +0x94 0), and its
                // record's against its spin, at least 0.8. A boat's water
                // drag slows it besides ([`Physics::float_boats`]). No set-up
                // of a car, tank, boat or helicopter calls a body setter
                // but its mass (0x82629D80) and inertia; one inlined in
                // them isn't ruled out. Without a `PHY2` chassis, the
                // commonest record's.
                .linear_damping(spec.material.unwrap_or(BodyMaterial::COMMON).linear_damping)
                .angular_damping(
                    spec.material
                        .unwrap_or(BodyMaterial::COMMON)
                        .angular_damping,
                )
                // Its template's `PhysicsPropertyGravityScaler`
                // ([`vehicle_gravity_scale`]): a tank falls at twice the
                // world's gravity, in the air and on the ground.
                .gravity_scale(vehicle_gravity_scale(spec.tuning.gravity_scale))
                // Rapier's own sleep off: a car's or a tank's body sleeps by
                // the 360's check instead ([`Rest`], which hands it to
                // Rapier's island sleep when it may), a boat's or a
                // helicopter's not at all.
                .can_sleep(false)
                .ccd_enabled(true),
        );
        // A tank's, boat's or helicopter's: its chassis body's, as the 360
        // code sets it (see [`chassis_mass`]). A car's is its template's
        // `Mass`, else its `PHY2` chassis record's: the body builder keeps
        // the record's mass when handed none above 0 (0x82182848). Only a
        // model with neither (no template, no `PHY2` chassis) keeps the
        // invented mass by kind. Its inertia, without a chassis body: a
        // little above a solid box's, invented.
        let chassis = spec
            .chassis
            .as_ref()
            .filter(|_| spec.tracked || spec.wheels.is_empty())
            .map(|c| chassis_mass(c, spec.tuning.mass));
        let m = chassis
            .map(|c| c.0)
            .or(spec.tuning.mass)
            .or(spec.chassis.map(|c| c.mass).filter(|m| *m > 0.0))
            .unwrap_or(spec.mass);
        let size = half * 2.0;
        let inertia = Vec3::new(
            size.y * size.y + size.z * size.z,
            size.x * size.x + size.z * size.z,
            size.x * size.x + size.y * size.y,
        ) * (m / 12.0 * 1.5);
        // A car's or motorbike's (its `_CarPhysicsV2`'s) is its template's
        // per kilogram times its mass, as the 360 code sets every car's
        // body (0x8219BA08), and its centre of mass the middle of its
        // wheels plus its template's offset (0x8219BABC). The point it
        // takes of each wheel (its 0xE0) is its hardpoint raised by its
        // axle's `SuspCmpLength` (0x8219EF90), along its node's own up:
        // the top of its spring here, its squeeze from the model's wheel.
        let bike = spec.is_bike().then(|| spec.tuning.bike.unwrap_or(BIKE));
        let car_body = bike
            .map(|b| crate::tuning::CarBody {
                inertia: b.inertia,
                centre_of_mass: b.centre_of_mass,
            })
            .or(spec.tuning.body)
            .filter(|_| !spec.tracked && !spec.wheels.is_empty());
        let inertia = car_body.map_or(inertia, |b| Vec3::from(b.inertia) * m);
        let com = match car_body {
            Some(b) => {
                let springs = spec.tuning.springs.unwrap_or(Springs::DEFAULT);
                let mid = spec
                    .ground_wheels()
                    .iter()
                    .map(|w| w.centre + w.up * springs.axle(w.steers).3)
                    .sum::<Vec3>()
                    / spec.ground_wheels().len() as f32;
                mid + Vec3::from(b.centre_of_mass) - centre
            }
            None => match spec.chassis.as_ref().filter(|_| chassis.is_some()) {
                // A tank's moves by its template's `CenterOfMassOffset`
                // (0x821A4D40 -> 0x8262A680); a boat's or helicopter's stays.
                Some(c) => {
                    let offset = spec
                        .tuning
                        .tank
                        .filter(|_| spec.tracked)
                        .map_or(Vec3::ZERO, |t| Vec3::from(t.centre_of_mass));
                    c.centre_of_mass + offset - centre
                }
                None => Vec3::new(0.0, -half.y * 0.8, 0.0),
            },
        };
        let mass = match chassis {
            // Rapier takes it symmetric; a clipped axis leaves it a touch
            // off (none of the 57 chassis bodies: their axes are within 14x).
            Some((_, i)) => r::MassProperties::with_inertia_matrix(
                vector(com),
                m,
                rapier3d::math::Matrix::from_cols_array(
                    &((i + i.transpose()) * 0.5).to_cols_array(),
                ),
            ),
            None => r::MassProperties::new(vector(com), m, vector(inertia)),
        };
        let hull = r::InteractionGroups::new(VEHICLE, r::Group::ALL, r::InteractionTestMode::And);
        let (car_hull, hull_friction) = hull_feel(spec);
        // Havok mixes two bodies' friction as the root of their product;
        // the least of the two gives the same for the values met here (one
        // of them 0, or both alike).
        let combine = r::CoefficientCombineRule::Min;
        // It collides by its chassis body's own `PHY2` shapes, as the 360
        // code builds its body from them (0x8216A290): its vehicle hull
        // set ([`VehicleSpec::shapes`]). A tank's sit low enough under its
        // hull that, springs bottomed out, its track rays still start
        // above the ground: our box stood 0.45 m up (the wheels' middle),
        // over a squeeze of 0.36 to 0.4 m on five tanks, whose rays then
        // started under the ground and missed, leaving them sliding on the
        // box. A car's leaves out the shape on each wheel. Each shape is
        // its points' convex hull (Havok's are convex but for a mesh one,
        // whose hull covers a little more). A model without them keeps the
        // invented box.
        // Each with whether a path search sees it
        // ([`VehicleSpec::path_unseen`]).
        // And for a boat, whether a person goes through it
        // ([`VehicleSpec::walk`]).
        // And whether it is its bumper ([`VehicleSpec::bumpers`]).
        let shapes: Vec<(r::SharedShape, bool, bool, bool)> = spec
            .shapes
            .iter()
            .enumerate()
            .filter_map(|(k, v)| {
                let points: Vec<_> = v.iter().map(|&p| vector(p)).collect();
                r::SharedShape::convex_hull(&points).map(|s| {
                    (
                        s,
                        !spec.path_unseen.contains(&k),
                        spec.walk.through.contains(&k),
                        spec.bumpers.contains(&k),
                    )
                })
            })
            .collect();
        if shapes.is_empty() {
            let collider = r::ColliderBuilder::cuboid(half.x, half.y, half.z)
                .translation(vector(centre))
                .mass_properties(mass)
                .friction(hull_friction)
                .friction_combine_rule(combine)
                .collision_groups(hull);
            insert_collider(&mut self.world, collider, Some(body));
        }
        for (i, (shape, seen, through, bumper)) in shapes.into_iter().enumerate() {
            // A boat's shape a person goes through (its outer hull, and
            // its decks' meshes, met below as triangles): as the hull's
            // for all else.
            let groups = if through {
                r::InteractionGroups::new(BOAT_HULL, r::Group::ALL, r::InteractionTestMode::And)
            } else {
                hull
            };
            let collider = r::ColliderBuilder::new(shape)
                .friction(hull_friction)
                .friction_combine_rule(combine)
                .collision_groups(groups);
            // The body's mass and inertia are its chassis record's, on
            // the first (in model space: the box's sat at `centre`); the
            // rest add nothing.
            let collider = if i == 0 {
                collider
                    .mass_properties(mass.transform_by(&r::Pose::from_translation(vector(centre))))
            } else {
                collider.density(0.0)
            };
            let collider = if bumper {
                collider.active_hooks(r::ActiveHooks::FILTER_CONTACT_PAIRS)
            } else {
                collider
            };
            let h = insert_collider(&mut self.world, collider, Some(body));
            if bumper {
                self.bumpers.insert(h);
            }
            if !seen {
                self.path_solid.insert(h, PathSolid::Nothing);
            }
        }
        // A boat's decks as a person meets them: triangles riding the
        // hull, with no mass, that nothing but her steps meets.
        for (points, triangles) in &spec.walk.decks {
            let vertices: Vec<_> = points.iter().map(|&p| vector(p)).collect();
            let Ok(shape) = r::SharedShape::trimesh(vertices, triangles.clone()) else {
                continue;
            };
            let collider = r::ColliderBuilder::new(shape)
                .density(0.0)
                .collision_groups(r::InteractionGroups::new(
                    DECK,
                    DECK,
                    r::InteractionTestMode::And,
                ))
                .solver_groups(r::InteractionGroups::none());
            insert_collider(&mut self.world, collider, Some(body));
        }
        // The turret: a body of its own on a hinge about the up through
        // its mount when its parts have a mass ([`VehicleSpec::turret_mass`];
        // the 360 code's turret update builds it, 0x82273F90, and drives it
        // with a motor, [`TurretHinge`]); else its shapes
        // ([`VehicleSpec::turret_shapes`]), or an invented box, ride the
        // hull, turned with it ([`Physics::turn_turret`]).
        let mut turret_colliders = Vec::new();
        let shapes: Vec<r::SharedShape> = spec
            .turret_shapes
            .iter()
            .filter_map(|v| {
                let points: Vec<_> = v.iter().map(|&p| vector(p)).collect();
                r::SharedShape::convex_hull(&points)
            })
            .collect();
        let hinge = match (spec.turret_mass, spec.turret_mount()) {
            (Some(record), Some(mount)) if !shapes.is_empty() => {
                // Sized against the chassis as the 360's turret update
                // sizes it ([`hinge_body`]).
                let chassis_mass = m;
                let m = hinge_body(record, chassis_mass);
                let turret_body = self.world.insert_body(
                    r::RigidBodyBuilder::dynamic()
                        .pose(pose(position, rotation))
                        .linear_damping(BodyMaterial::COMMON.linear_damping)
                        .angular_damping(BodyMaterial::COMMON.angular_damping)
                        .ccd_enabled(true),
                );
                let props = r::MassProperties::with_inertia_matrix(
                    vector(m.centre_of_mass),
                    m.mass,
                    rapier3d::math::Matrix::from_cols_array(
                        &((m.inertia + m.inertia.transpose()) * 0.5).to_cols_array(),
                    ),
                );
                for (i, shape) in shapes.iter().enumerate() {
                    let c = r::ColliderBuilder::new(shape.clone())
                        .friction(hull_friction)
                        .friction_combine_rule(combine)
                        .collision_groups(hull);
                    let c = if i == 0 {
                        c.mass_properties(props)
                    } else {
                        c.density(0.0)
                    };
                    insert_collider(&mut self.world, c, Some(turret_body));
                }
                let t = spec.tuning.turret;
                let mut joint = r::RevoluteJointBuilder::new(r::Vector::Y)
                    .local_anchor1(vector(mount))
                    .local_anchor2(vector(mount))
                    .contacts_enabled(false);
                if let Some((lo, hi)) = t.and_then(|t| t.yaw)
                    && hi - lo < std::f32::consts::TAU - 0.01
                {
                    joint = joint.limits([lo, hi]);
                }
                self.world.insert_impulse_joint(body, turret_body, joint);
                let gun = spec
                    .gun_body
                    .as_ref()
                    .zip(spec.gun_pivot)
                    .map(|(g, trunnion)| {
                        self.add_gun(
                            g,
                            chassis_mass,
                            trunnion,
                            turret_body,
                            position,
                            rotation,
                            t,
                            hull,
                            hull_friction,
                        )
                    });
                Some(TurretHinge {
                    body: turret_body,
                    speed: t.map_or(0.0, |t| t.yaw_speed),
                    accel: t.map_or(0.0, |t| t.yaw_accel),
                    target: 0.0,
                    last: None,
                    gun,
                })
            }
            _ => None,
        };
        if hinge.is_none() {
            for shape in shapes {
                let turret = r::ColliderBuilder::new(shape)
                    .density(0.0)
                    .friction(hull_friction)
                    .friction_combine_rule(combine)
                    .collision_groups(hull);
                turret_colliders.push(insert_collider(&mut self.world, turret, Some(body)));
            }
        }
        if let Some((lo, hi)) = spec.turret_box.filter(|_| spec.turret_shapes.is_empty()) {
            let half = ((hi - lo) * 0.5).max(Vec3::splat(0.1));
            let turret = r::ColliderBuilder::cuboid(half.x, half.y, half.z)
                .translation(vector((lo + hi) * 0.5))
                .density(0.0)
                .friction(hull_friction)
                .friction_combine_rule(combine)
                .collision_groups(hull);
            turret_colliders.push(insert_collider(&mut self.world, turret, Some(body)));
        }

        let mut controller = DynamicRayCastVehicleController::new(body);
        controller.index_up_axis = 1;
        controller.index_forward_axis = 2;
        let tank = spec
            .tuning
            .tank
            .filter(|_| spec.tracked)
            .map(|t| Tracks::new(t, spec.wheels.len()));
        // A tank with its template's tracks grips by them (`drive_tracks`),
        // without one as Rapier's tyres by an invented friction; a wheeled
        // vehicle's tyres give none there either.
        let grip = if spec.tracked && tank.is_none() {
            GRIP
        } else {
            0.0
        };
        // A wheeled vehicle's springs as the 360 code builds them from its
        // template ([`Springs`], its defaults without one): each hangs
        // from its squeeze above the model's wheel, as long as all its
        // lengths, one damp both ways. Unlike rapier's, the 360's cast
        // sets how short it gets (down to minus the wheel's radius, the
        // hit at the cast's start), so its travel never clamps it.
        let springs = (!spec.tracked).then(|| spec.tuning.springs.unwrap_or(Springs::DEFAULT));
        // Its weight on the ground, a motorbike's too (the 360 code pulls
        // every car down so, 0x8219EE14, and balances a bike after).
        let gravity_factor = springs.map_or(1.0, |s| s.gravity_factor);
        let preload = preloads(spec, |_| SPRING, centre.z);
        let mut tops = Vec::with_capacity(spec.ground_wheels().len());
        let mut dampers = Vec::new();
        // Its springs at its template's wheels ([`VehicleSpec::ground_wheels`]).
        for (w, &preload) in spec.ground_wheels().iter().zip(&preload) {
            // A tank driven as the 360 code drives it springs itself
            // ([`drive_tracks`]): Rapier only casts each point's ray, from
            // its squeeze up from the bottom of its track (its hardpoint)
            // down its whole length, with a wheel too thin to matter.
            if let Some(t) = &tank {
                let (_, _, _, squeeze) = t.tuning.springs;
                let floor = w.centre - Vec3::Y * w.radius;
                tops.push(squeeze - w.radius);
                let none = WheelTuning {
                    suspension_stiffness: 0.0,
                    suspension_compression: 0.0,
                    suspension_damping: 0.0,
                    max_suspension_travel: t.tuning.spring_length(),
                    side_friction_stiffness: 0.0,
                    friction_slip: 0.0,
                    max_suspension_force: 0.0,
                };
                controller.add_wheel(
                    vector(floor + Vec3::Y * squeeze),
                    -r::Vector::Y,
                    -r::Vector::X,
                    t.tuning.spring_length() - TRACK_RAY_RADIUS,
                    TRACK_RAY_RADIUS,
                    &none,
                );
                continue;
            }
            let radius = springs.map_or(w.radius, |s| s.wheel_radius(w.steers, w.radius));
            let (stiffness, (squeezed, stretched), rest, top, travel) = match springs {
                Some(s) => {
                    let (k, c, length, top) = s.axle(w.steers);
                    // Its damping is the 360's own ([`Damper`]), not
                    // Rapier's: none here.
                    dampers.push(Damper::new(k, c, length, top));
                    (k, (0.0, 0.0), length, top, length + radius)
                }
                // A tank's are invented: longer than SUSPENSION by what
                // its share of the weight squeezes them, so standing it
                // sits as its model has it.
                None => {
                    let rest = SUSPENSION + preload;
                    (SPRING, DAMPING, rest, SUSPENSION, rest)
                }
            };
            tops.push(top);
            let tuning = WheelTuning {
                suspension_stiffness: stiffness,
                suspension_compression: squeezed,
                suspension_damping: stretched,
                max_suspension_travel: travel,
                side_friction_stiffness: 1.0,
                friction_slip: grip,
                // The 360's wheel step pushes as hard as its spring and
                // damp say, with no cap (0x8219F6CC..0x8219F754: mass x
                // (strength x squeeze - damp x speed), applied when over
                // 0); a tracked vehicle without `_TankPhysics` (none on
                // the island) keeps the old cap.
                max_suspension_force: if springs.is_some() {
                    f32::MAX
                } else {
                    spec.mass * 40.0
                },
            };
            controller.add_wheel(
                vector(w.centre + w.up * top),
                vector(-w.up),
                // Forward = up x axle = +z.
                -r::Vector::X,
                rest,
                radius,
                &tuning,
            );
        }
        // A boat floats on its float springs ([`BoatFloat`]).
        let boat = spec.is_boat();
        let hull = boat.then(|| {
            let (lo, hi) = spec.hull;
            let water = spec.tuning.boat.unwrap_or(BOAT);
            // Its springs at its body's shape's box's corners (0x82199328
            // takes the box from the body's shape), else its hull's.
            let (lo, hi) = spec
                .shapes
                .iter()
                .flatten()
                .fold(None, |b: Option<(Vec3, Vec3)>, &p| {
                    Some(b.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))
                })
                .unwrap_or((lo, hi));
            let lean = water.float.roll.sin() * (hi.x - lo.x) * 0.5;
            let lift = water.float.pitch.sin() * (hi.z - lo.z);
            let springs = [
                (Vec3::new(lo.x, 0.0, hi.z), lean, lift),
                (Vec3::new(hi.x, 0.0, hi.z), -lean, lift),
                (Vec3::new(lo.x, 0.0, lo.z), lean, 0.0),
                (Vec3::new(hi.x, 0.0, lo.z), -lean, 0.0),
            ];
            Hull {
                springs,
                wet: [None; 4],
                helm: 0.0,
                lean: 0.0,
                lift: 0.0,
                engine: 0.0,
                water_share: 1.0,
                clear: 1000.0,
                touching: 0.0,
                stabilise: 0.0,
                handbrake: 0.0,
                controls: VehicleControls::default(),
                water,
            }
        });
        let rotor = spec
            .tuning
            .flight
            .filter(|_| spec.is_helicopter())
            .map(|flight| Rotorcraft {
                flight,
                flight_ai: spec.tuning.flight_ai,
                ai: false,
                // Until it is told nobody is in it.
                driven: true,
                controls: VehicleControls {
                    parked: true,
                    ..VehicleControls::default()
                },
                lift: 0.0,
                water: 0.0,
                strafe: 0.0,
                state: Rotor::default(),
                phase: turbulence_phase(self.vehicles.len() as u32),
            });
        let top = if boat { BOAT_TOP } else { TOP_SPEED };
        let tyres = (!spec.tracked).then(|| spec.tuning.tyres.unwrap_or(Tyres::DEFAULT));
        // Its turret's and gun's bodies are its object's bodies too: the
        // 360's set-up (0x821831B0) gives every moving body of the object
        // the gravity action, and the turret update only hinges two of
        // them (0x82273F90 takes both from the object, 0x82182708 and
        // 0x82170620, and joins them, 0x8216B350): each is pulled by the
        // same scale.
        if let Some(h) = &hinge {
            let scale = vehicle_gravity_scale(spec.tuning.gravity_scale);
            let handles = std::iter::once(h.body).chain(h.gun.as_ref().map(|g| g.body));
            for handle in handles {
                if let Some(b) = self.world.bodies.get_mut(handle) {
                    b.set_gravity_scale(scale, true);
                }
            }
        }
        // One object, one system group ([`filtered_apart`]): its turret and
        // gun never meet its hull. From the 360 code, as there; inferred
        // for these: that their records pick the group nearly all do (0).
        // Before, a gun inside its hull met it, and each step
        // [`change_masses_at_cars`](Self::change_masses_at_cars) took the
        // gun for a loose body and pushed both the same way.
        if let Some(h) = &hinge {
            let system = self.new_system();
            let parts = [Some(body), Some(h.body), h.gun.as_ref().map(|g| g.body)];
            for b in parts.into_iter().flatten() {
                let colliders = (self.world.bodies.get(b)).map(|b| b.colliders().to_vec());
                for c in colliders.unwrap_or_default() {
                    if let Some(c) = self.world.colliders.get_mut(c) {
                        c.user_data = system;
                        c.set_active_hooks(c.active_hooks() | r::ActiveHooks::FILTER_CONTACT_PAIRS);
                    }
                }
            }
        }
        let own = CarHandling {
            top: spec.tuning.max_speed.unwrap_or(top),
            reverse_top: match spec.tuning.engine {
                Some(e) if !spec.tracked => e.reverse_speed,
                _ => (spec.tuning.max_speed.unwrap_or(top) * 0.5).min(REVERSE_SPEED),
            },
            handling: spec.tuning.handling.filter(|_| !spec.tracked),
            tyres,
            engine: (!spec.tracked).then(|| spec.tuning.engine.unwrap_or(EngineTuning::DEFAULT)),
        };
        let id = VehicleId(self.vehicles.len());
        self.vehicles.push(Some(VehicleBody {
            controller,
            bed: false,
            mass: m,
            steers: spec.ground_wheels().iter().map(|w| w.steers).collect(),
            tops,
            tyres,
            axles: Axle::standing(&tyres),
            driven: [Axle::default(); 2],
            footing: 1.0,
            last_footing: 0.0,
            gravity_factor,
            tracked: spec.tracked,
            bike: bike.map(|tuning| Bike { tuning, steer: 0.0 }),
            top: own.top,
            reverse_top: own.reverse_top,
            engine: own.engine,
            tank,
            gearbox: Gearbox::default(),
            drive: 0.0,
            unridden: 0.0,
            pulling: false,
            braking: false,
            backing: false,
            handling: own.handling,
            steering: 0.0,
            steering_drawn: 0.0,
            wreck: spec.wreck.clone(),
            wrecked: false,
            car_hull,
            pit: car_hull.then(|| Pit {
                tuning: spec.tuning.pit.unwrap_or(PitTuning::DEFAULT),
                left: 0.0,
                front: false,
            }),
            turret: (turret_colliders, spec.turret_mount()),
            hinge,
            held: false,
            driven_now: false,
            own_handling: car_hull.then_some(own),
            ai_handling: false,
            player_car: car_hull.then(|| spec.tuning.player_car.unwrap_or(PlayerCar::DEFAULT)),
            player_aboard: false,
            asked: PlayerAsked::default(),
            boost: 0.0,
            dampers,
            rest: (hull.is_none() && rotor.is_none()).then(Rest::default),
            before: Vec3::ZERO,
            spin_before: Vec3::ZERO,
            history: None,
            jolt: 0.0,
            hull,
            rotor,
        }));
        id
    }

    pub fn remove_vehicle(&mut self, id: VehicleId) {
        if let Some(v) = self.vehicles.get_mut(id.0).and_then(Option::take) {
            if let Some(h) = &v.hinge {
                self.world.remove_body_with_colliders(h.body, true);
                if let Some(g) = &h.gun {
                    self.world.remove_body_with_colliders(g.body, true);
                }
            }
            if let Some(b) = self.world.bodies.get(v.controller.chassis) {
                for h in b.colliders() {
                    self.path_solid.remove(h);
                    self.bumpers.remove(h);
                }
            }
            self.world
                .remove_body_with_colliders(v.controller.chassis, true);
        }
    }

    /// Sets a vehicle's throttle (-1 reverse to 1 full ahead), steering
    /// (-1 left to 1 right) and handbrake. Throttle against the way the
    /// vehicle rolls brakes it; with no throttle it rolls to a stop.
    ///
    /// A car's or motorbike's steering is shaped first while a player's
    /// character is aboard ([`PlayerCar::steering`]).
    pub fn drive(&mut self, id: VehicleId, mut controls: VehicleControls) {
        if !controls.parked && (controls.throttle != 0.0 || controls.steer != 0.0 || controls.brake)
        {
            self.let_go_vehicle(id);
        }
        let dt = self.world.integration_parameters.dt.max(1e-3);
        let Some(v) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .filter(|v| !v.wrecked)
        else {
            return;
        };
        v.driven_now = true;
        // A boat is driven as it floats (`float_boats`), a helicopter as
        // it flies (`fly_helicopters`).
        if let Some(hull) = &mut v.hull {
            hull.controls = controls;
            return;
        }
        if let Some(rotor) = &mut v.rotor {
            rotor.controls = controls;
            return;
        }
        if v.player_car.is_some() && v.player_aboard {
            controls.steer = PlayerCar::steering(controls.steer);
        }
        // A sleeping tank's tracks don't run; any input wakes it (see
        // [`Rest`]).
        if v.tank.is_some()
            && let Some(body) = self.world.bodies.get_mut(v.controller.chassis)
            && body.is_sleeping()
        {
            let input = !controls.parked && (controls.throttle != 0.0 || controls.steer != 0.0);
            if !input {
                return;
            }
            body.wake_up(true);
            if let Some(rest) = &mut v.rest {
                rest.wake();
            }
        }
        // A sleeping car wakes to any input: its input handler
        // wakes its body on each message of a value other than 0
        // (0x82189AC8 -> 0x8261EEB0).
        if v.tank.is_none()
            && let Some(body) = self.world.bodies.get_mut(v.controller.chassis)
            && body.is_sleeping()
        {
            let input = !controls.parked
                && (controls.throttle != 0.0 || controls.steer != 0.0 || controls.brake);
            // Asleep and asked nothing: its wheels stay as they are (they
            // don't run while it sleeps).
            if !input {
                return;
            }
            body.wake_up(true);
            if let Some(rest) = &mut v.rest {
                rest.wake();
            }
        }
        let speed = v.controller.current_vehicle_speed;
        // Its level speed, as the 360's car keeps it at +0x174 (km/h there)
        // for the push's fade and its `fast` share: the speed across the
        // ground (x and z) of its body's origin, a size with no sign
        // (0x8219ED2C..0x8219ED6C: the body's velocity at that point, then
        // sqrt(x² + z²) x 3.6; the only writer besides set-up's zero).
        let level = self
            .world
            .bodies
            .get(v.controller.chassis)
            .map_or(speed.abs(), level_speed);
        let wheels = v.controller.wheels().len().max(1) as f32;
        // A wheel's brake is the most impulse it may take off per step:
        // this many m/s² over the whole vehicle.
        let slowing = |decel: f32| v.mass * decel * dt / wheels;
        let throttle = controls.throttle.clamp(-1.0, 1.0);
        // A tank's throttle against the motion brakes it.
        let against = speed.abs() > 0.5 && throttle * speed < 0.0;
        // A wheeled vehicle's pedals as the 360 code's two inputs, its
        // throttle (0x2C) and brake (0x30): ahead the stick forward is the
        // throttle and back the brake; in reverse they swap (inferred
        // from 0x8219C540, which stays in reverse while the brake isn't
        // held and leaves it when it is: which pad input feeds which isn't
        // traced).
        let (open, pressed) = match v.engine {
            Some(_) => {
                let t = if v.gearbox.gear == 0 {
                    -throttle
                } else {
                    throttle
                };
                (t.max(0.0), (-t).max(0.0))
            }
            None if against => (0.0, throttle.abs()),
            None => (throttle.abs(), 0.0),
        };
        v.braking = !controls.parked && (controls.brake || pressed > 0.0);
        v.backing = !controls.parked && throttle < 0.0;
        v.pulling = !controls.parked && !controls.brake && open > 0.0;
        v.asked = if controls.parked {
            PlayerAsked::default()
        } else {
            PlayerAsked {
                steer: controls.steer.clamp(-1.0, 1.0),
                open,
                pressed,
                held: controls.brake,
            }
        };
        // Its engine drives its wheels as the 360 code's does
        // ([`EngineTuning::step`]; the drive path at 0x8219C9EC): with at
        // least half its wheels down, its torque through the gear it is in
        // (nothing while its clutch delay runs) and off the handbrake,
        // shared out to its wheels ([`push_axles`]), fading over the last
        // tenth of its `MaxSpeed` (`(MaxSpeed - v) / (0.1 MaxSpeed)`
        // clamped to 0..1: 0.1 at 0x820BB468, read at 0x8219C57C and
        // 0x8219C66C), in reverse as well. Its
        // gearbox goes into reverse once it is all but still (under 2
        // km/h) with the brake held over 0.9 and the throttle under 0.1
        // for a tenth of a second, and back out once that has stopped for
        // as long (as the other drive path has it, 0x8219C490).
        //
        // That is with a player's character aboard. With none, the 360 runs
        // 0x8219C518 instead: the same engine step behind the same half of
        // its wheels (0x8219C614..0x8219C644), then its torque pushes the
        // body itself ([`push_unridden`]), whatever its gear, its clutch
        // and its handbrake, unless its brake is held at 0.9 or over.
        v.drive = 0.0;
        v.unridden = 0.0;
        if let Some(e) = v.engine {
            let slow = speed.abs() * 3.6 < 2.0;
            let asks = slow && pressed > 0.9 && open < 0.1;
            let reversing = v.gearbox.gear == 0;
            let gb = &mut v.gearbox;
            gb.reversing = if asks != reversing {
                (gb.reversing + dt).min(0.1)
            } else {
                (gb.reversing - dt).max(-0.1)
            };
            let reverse = if gb.reversing >= 0.1 {
                true
            } else {
                gb.reversing > -0.1 && reversing
            };
            let all = v.controller.wheels();
            let down = all
                .iter()
                .filter(|w| w.raycast_info().is_in_contact)
                .count();
            if down >= all.len() / 2 {
                let wheels = self
                    .world
                    .bodies
                    .get(v.controller.chassis)
                    .map_or(0.0, |b| driven_rpm(b, all, &v.steers, v.steering, &e));
                let torque = e.step(gb, dt, open, wheels, reverse);
                // The fade is by `MaxSpeed` in every gear, reverse too: the
                // push reads only the car's +0x180 (`MaxSpeed`) for it
                // (0x8219C664); the record's `ReverseMaxSpeed`, copied to
                // +0x184 at set-up (0x8219B5A0, 0x8219BCA8), is read by
                // nothing in the car code.
                let ease = max_speed_fade(v.top, level);
                if !v.player_aboard {
                    if pressed.max(controls.foot_brake) < UNRIDDEN_BRAKE {
                        v.unridden = UNRIDDEN_PUSH * torque * ease;
                    }
                } else if gb.clutch < 0.0 && !controls.brake {
                    v.drive = e.ratio(gb.gear).abs() * torque * ease;
                }
            }
        }
        // A tank without its template's tracks pulls 4 m/s² falling to
        // nothing at its top speed (invented); one with them is driven as
        // the 360 code drives it, below.
        let top = if throttle >= 0.0 {
            v.top
        } else {
            v.reverse_top
        };
        let headroom = (1.0 - speed.abs() / top).clamp(0.0, 1.0);
        let push = if v.tank.is_some() {
            0.0
        } else {
            TRACK_PULL * headroom
        };
        // A tank's braking against the motion (invented).
        let service = |_front: bool| slowing(SERVICE_BRAKE * throttle.abs());
        // A wheeled vehicle's axles' coefficients along and across as the
        // 360 code works them out ([`Tyres`]), which [`push_axles`] pushes
        // it with. Throttle against the motion is the brake pressed that
        // hard. A parked one (nobody at the wheel) still holds as a tank
        // does: what the 360 does with an empty car isn't traced, and on
        // its handbrake (3 m/s² by the defaults) it would slide down a
        // hill.
        // +0x16C: the level speed's share of `MaxSpeed`, at most 1
        // (0x8219ED70..0x8219ED88).
        let fast = (level / v.top.max(0.1)).min(1.0);
        let tyres = v.tyres.map(|t| {
            let held = if controls.brake { 1.0 } else { 0.0 };
            let steer = controls.steer;
            let share = |front: bool| {
                let on = v.steers.iter().filter(|&&s| s == front).count();
                on as f32 / v.steers.len().max(1) as f32
            };
            // Nobody at the wheel: its axles as the 360's for no input (no
            // throttle, brake or steer), not a hold. The port's invented
            // parked hold (`HANDBRAKE` / `HOLD` against the motion) is gone
            // for a wheeled vehicle: no brake or hold of an empty car is
            // found in the 360 code, and against Xenia sub1 it threw the
            // dock's trailers back on their kick (-0.15 m/s at step 2,
            // against the 360's -0.036; the Fuel Trailer at rest 0.75 m off,
            // the 360's 0.50; the Box Trailer 0.005 off, the 360's 0.25),
            // where without it they come to 0.33 and 0.22 m.
            let _ = share;
            let axle = |front: bool| {
                let (open, pressed, held, steer) = if controls.parked {
                    (0.0, 0.0, 0.0, 0.0)
                } else {
                    (open, pressed, held, steer)
                };
                Axle {
                    along: t.slowing(front, speed, open, pressed, held, steer),
                    across: t.grip(front, fast, pressed, held, steer),
                    hold: false,
                }
            };
            [axle(true), axle(false)]
        });
        let (force, brake) = if controls.parked {
            let hard = if speed.abs() > PARKED_FAST {
                HOLD
            } else {
                HANDBRAKE
            };
            (0.0, slowing(hard))
        } else if controls.brake {
            (0.0, slowing(ROLLING))
        } else if against {
            (0.0, -1.0)
        } else if throttle != 0.0 {
            (throttle * v.mass * push / wheels, 0.0)
        } else if speed.abs() < 1.0 {
            (0.0, slowing(HOLD))
        } else {
            (0.0, slowing(ROLLING))
        };
        // Its front wheels turn as the 360 code turns them ([`Handling`];
        // its defaults without a template); a tank's wheels don't.
        v.steering = if v.tracked {
            0.0
        } else {
            v.handling.unwrap_or(Handling::DEFAULT).steer(
                v.steering,
                controls.steer.clamp(-1.0, 1.0),
                speed,
                fast,
                open,
                pressed,
                dt,
            )
        };
        if !v.tracked {
            v.steering_drawn = v.handling.unwrap_or(Handling::DEFAULT).steer_drawn(
                v.steering_drawn,
                v.steering,
                fast,
                open,
                pressed,
                dt,
            );
        }
        let steer = v.steering;
        let tracked = v
            .tracked
            .then(|| (v.controller.chassis, controls.steer.clamp(-1.0, 1.0)));
        // Only the front axle steers: steering every wheel the same way
        // slides the vehicle sideways instead of turning it. The handbrake
        // locks the rest, so the back can slide out.
        // A wheeled vehicle's axles hold it, not Rapier's tyres (which give
        // it no grip), and its engine pushes it ([`push_axles`]).
        if let Some(axles) = tyres {
            // The first wheel's brake (its +0x30) picks the easing.
            let braking = !controls.parked && pressed > 0.0;
            v.axles = ease_axles(&mut self.wheel_ease, braking, v.driven, axles);
            v.driven = v.axles;
        }
        let own = tyres.is_some() || v.tank.is_some();
        for (i, w) in v.controller.wheels_mut().iter_mut().enumerate() {
            let front = v.steers.get(i).copied().unwrap_or(false);
            w.engine_force = if own { 0.0 } else { force };
            w.steering = if front { steer } else { 0.0 };
            w.brake = if own {
                0.0
            } else if controls.brake && !front {
                slowing(HANDBRAKE)
            } else if brake < 0.0 {
                service(front)
            } else {
                brake
            };
        }
        let gripping = v
            .controller
            .wheels()
            .iter()
            .filter(|w| w.raycast_info().is_in_contact)
            .count()
            >= 2;
        let mass = v.mass;
        // A motorbike holds itself up as the 360 code does ([`hold_bike`]);
        // gravity and its tyres do the rest (it can fall over).
        let top = v.top;
        if let Some(bike) = &mut v.bike
            && let Some(body) = self.world.bodies.get_mut(v.controller.chassis)
        {
            let wheels = v.controller.wheels();
            let touching: Vec<Vec3> = wheels
                .iter()
                .filter(|w| w.raycast_info().is_in_contact)
                .map(|w| vec3(w.raycast_info().contact_normal_ws))
                .collect();
            let normal = if touching.is_empty() {
                Vec3::Y
            } else {
                touching.iter().sum::<Vec3>() / touching.len() as f32
            };
            let footing = BikeFooting {
                wheels: wheels.len(),
                touching: touching.len(),
                normal,
                top,
                // The alpha steers positive to the left, the 360 code
                // to the right (its steering's lean and turn agree only
                // so); the pad's stick forward and back has no key.
                steer: -controls.steer.clamp(-1.0, 1.0),
                stick: 0.0,
                throttle: open,
                brake: pressed,
            };
            let turn = Quat::from_array(body.position().rotation.to_array());
            let body = std::cell::RefCell::new(body);
            hold_bike(
                bike,
                footing,
                turn,
                || {
                    let b = body.borrow();
                    (vec3(b.angvel()), vec3(b.linvel()))
                },
                |spin, slide| {
                    let mut b = body.borrow_mut();
                    b.apply_torque_impulse(vector(spin * mass), true);
                    b.apply_impulse(vector(slide * mass), true);
                },
                dt,
            );
        }
        // Tracks turn the hull on the spot (one track forward, the other
        // back), so the yaw is set directly; a little slower on the move.
        if let Some((chassis, turn)) = tracked
            && let Some(body) = self.world.bodies.get_mut(chassis)
        {
            // Their grip holds its weight on the hill (along the ground,
            // the way its hull lies; invented). One driven as the 360 code
            // drives it stands on its springs instead, which push straight
            // up while it is near level.
            if gripping && v.tank.is_none() {
                let up = body.position().rotation * r::Vector::Y;
                let down = r::Vector::new(0.0, -WORLD_GRAVITY, 0.0);
                let along = down - up * down.dot(up);
                let steep = along.length() / WORLD_GRAVITY;
                let held = (CLIMB_TRACKED.sin() / steep.max(1e-3)).min(1.0);
                body.apply_impulse(-along * held * mass * dt, true);
            }
            if let Some(tank) = &mut v.tank {
                // The alpha's throttle is positive ahead and its steering
                // positive to the left; the 360 code's the other way round
                // for both (its drive pushes against the throttle, its
                // steering turns the hull clockwise from above). Its
                // tracks run in the step, on the rays cast there
                // ([`run_tracks`]).
                tank.asked = if controls.parked {
                    (0.0, 0.0)
                } else {
                    (-throttle, -turn)
                };
            } else {
                let w = body.angvel();
                let rate = turn * TRACK_TURN / (1.0 + speed.abs() * 0.05);
                let up = body.position().rotation * r::Vector::Y;
                let keep = w - up * w.dot(up);
                body.set_angvel(keep + up * rate, true);
            }
        }
    }

    /// Whether [`drive`](Self::drive) has been called for vehicle `id` since
    /// the last step. Each call turns a car's front wheels and works its
    /// gearbox by a step, so one with no input after or before a driver's
    /// undoes his: only a vehicle nobody drove is to be given none.
    pub fn driven_now(&self, id: VehicleId) -> bool {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .is_some_and(|v| v.driven_now)
    }

    /// Asks a helicopter to slide right (1) or left (-1), as fast as it can
    /// (the 360 code's message 0x11C78A3C, its stick's across).
    pub fn strafe(&mut self, id: VehicleId, right: f32) {
        if let Some(r) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .and_then(|v| v.rotor.as_mut())
        {
            r.strafe = right;
        }
    }

    /// Asks a vehicle's turret to turn to `yaw` radians (anticlockwise from
    /// above, as [`VehicleSpec::turret_transform`] turns its nodes): one on
    /// its own body is driven there by its hinge's motor ([`TurretHinge`];
    /// the caller moves `yaw` at most its turn rate a second, as the 360
    /// code's 0x82273C88 does), one riding the hull has its colliders
    /// turned there at once. See [`turret_yaw`](Self::turret_yaw) for where
    /// it is.
    pub fn turn_turret(&mut self, id: VehicleId, yaw: f32) {
        let Some(v) = self.vehicles.get_mut(id.0).and_then(Option::as_mut) else {
            return;
        };
        if let Some(h) = &mut v.hinge {
            h.last = h.last.or(Some(yaw));
            h.target = yaw;
            return;
        }
        let (handles, mount) = (&v.turret.0, v.turret.1.unwrap_or(Vec3::ZERO));
        let turn = Quat::from_rotation_y(yaw);
        let place = pose(mount - turn * mount, turn);
        for &h in handles {
            if let Some(c) = self.world.colliders.get_mut(h) {
                c.set_position_wrt_parent(place);
            }
        }
    }

    /// Turns each turret on its own body toward the angle asked as the
    /// 360's turret action does ([`TurretHinge`]), and drives its gun's
    /// motor toward the pitch asked ([`GunHinge`]); `dt` the step.
    fn drive_turrets(&mut self, dt: f32) {
        let wrap = |a: f32| {
            let a = a.rem_euclid(std::f32::consts::TAU);
            if a > std::f32::consts::PI {
                a - std::f32::consts::TAU
            } else {
                a
            }
        };
        let heading = |q: Quat| {
            let f = q * Vec3::Z;
            f.x.atan2(f.z)
        };
        for i in 0..self.vehicles.len() {
            let Some(v) = self.vehicles[i].as_mut() else {
                continue;
            };
            let chassis = v.controller.chassis;
            if let Some(h) = v.hinge.as_mut()
                && let Some(last) = h.last
                && dt > 0.0
            {
                // The turn asked this step (0x8227582C: its change / dt).
                let asked = wrap(h.target - last) / dt;
                h.last = Some(h.target);
                let hull = self
                    .world
                    .bodies
                    .get(chassis)
                    .map(|b| Quat::from_array(b.position().rotation.to_array()));
                if let (Some(hull), Some(b)) = (hull, self.world.bodies.get_mut(h.body)) {
                    let turn = Quat::from_array(b.position().rotation.to_array());
                    let up = turn * Vec3::Y;
                    let spin = vec3(b.angvel());
                    let w = spin.dot(up);
                    let e = wrap(heading(hull) + h.target - heading(turn));
                    let damp = if asked * asked > w * w {
                        TURRET_LEAD_DAMP
                    } else {
                        TURRET_DAMP
                    };
                    // Asleep, it is woken only when the angle asked is
                    // more than [`TURRET_WAKE`] off where it points
                    // (0x821A64B8); else it, and its island, sleep on.
                    if !b.is_sleeping() || e * e > TURRET_WAKE * TURRET_WAKE {
                        let want = (w + dt * (TURRET_PULL * e - damp * w)).clamp(-h.speed, h.speed);
                        let change = (want - w).clamp(-h.accel * dt, h.accel * dt);
                        b.set_angvel(vector(spin + up * change), true);
                    }
                }
            }
            // Its gun to the pitch asked.
            let Some((joint, force, target, body, last)) = self.vehicles[i]
                .as_mut()
                .and_then(|v| v.hinge.as_mut())
                .and_then(|h| h.gun.as_mut())
                .map(|g| {
                    let last = g.last;
                    g.last = g.target;
                    (g.joint, g.force, g.target, g.body, last)
                })
            else {
                continue;
            };
            let Some(now) = self.gun_pitch(VehicleId(i)) else {
                continue;
            };
            // Asleep, it is woken only when the pitch asked moves faster
            // than [`GUN_WAKE`] (0x82275608); else it sleeps on.
            let speed = if dt > 0.0 { (target - last) / dt } else { 0.0 };
            let asleep = self.world.bodies.get(body).is_some_and(|b| b.is_sleeping());
            let wake = !asleep || speed * speed > GUN_WAKE * GUN_WAKE;
            // The joint turns about +x, the gun's pitch about -x.
            let off = -(target - now);
            if let Some(j) = self
                .world
                .impulse_joints
                .get_mut(joint, wake && off.abs() > 1e-4)
            {
                j.data
                    .set_motor_velocity(r::JointAxis::AngX, 20.0 * off, force);
            }
        }
    }

    /// Asks a vehicle's gun on its own body ([`GunHinge`]) to tilt to
    /// `pitch` radians (up positive); its motor drives it there.
    pub fn aim_gun(&mut self, id: VehicleId, pitch: f32) {
        if let Some(g) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .and_then(|v| v.hinge.as_mut())
            .and_then(|h| h.gun.as_mut())
        {
            g.target = pitch;
        }
    }

    /// The pitch a vehicle's gun on its own body was last asked to tilt
    /// to, radians; `None` for one without.
    pub fn gun_target(&self, id: VehicleId) -> Option<f32> {
        let v = self.vehicles.get(id.0).and_then(Option::as_ref)?;
        v.hinge.as_ref()?.gun.as_ref().map(|g| g.target)
    }

    /// Where a vehicle's gun on its own body has tilted to, radians (up
    /// positive): its body's turn about the turret's across. `None` for
    /// one without.
    pub fn gun_pitch(&self, id: VehicleId) -> Option<f32> {
        let v = self.vehicles.get(id.0).and_then(Option::as_ref)?;
        let h = v.hinge.as_ref()?;
        let g = h.gun.as_ref()?;
        let turret = self.world.bodies.get(h.body)?;
        let gun = self.world.bodies.get(g.body)?;
        let q = Quat::from_array(turret.position().rotation.to_array()).inverse()
            * Quat::from_array(gun.position().rotation.to_array());
        // Models face +z: a turn about x by -pitch lifts the muzzle.
        Some(-2.0 * q.x.atan2(q.w))
    }

    /// The angle a vehicle's turret on its own body was last asked to
    /// turn to ([`turn_turret`](Self::turn_turret)), radians; `None` for
    /// one riding the hull.
    pub fn turret_target(&self, id: VehicleId) -> Option<f32> {
        let v = self.vehicles.get(id.0).and_then(Option::as_ref)?;
        v.hinge.as_ref().map(|h| h.target)
    }

    /// Where a vehicle's turret on its own body has turned to, radians
    /// (anticlockwise from above): its body's turn about the hull's up.
    /// `None` for one riding the hull.
    pub fn turret_yaw(&self, id: VehicleId) -> Option<f32> {
        let v = self.vehicles.get(id.0).and_then(Option::as_ref)?;
        let h = v.hinge.as_ref()?;
        let hull = self.world.bodies.get(v.controller.chassis)?;
        let turret = self.world.bodies.get(h.body)?;
        let q = Quat::from_array(hull.position().rotation.to_array()).inverse()
            * Quat::from_array(turret.position().rotation.to_array());
        Some(2.0 * q.y.atan2(q.w))
    }

    /// How far a vehicle's turret and gun on bodies of their own are off
    /// their hinges, the further of the two, metres; `None` for one without
    /// (for the checks).
    pub fn hinges_off(&self, id: VehicleId) -> Option<f32> {
        let v = self.vehicles.get(id.0).and_then(Option::as_ref)?;
        let h = v.hinge.as_ref()?;
        let w = &self.world;
        let gun = h.gun.as_ref().map(|g| (h.body, g.body));
        let pairs = std::iter::once((v.controller.chassis, h.body)).chain(gun);
        pairs
            .flat_map(|(a, b)| w.impulse_joints.joints_between(a, b))
            .filter_map(|(_, j)| {
                let on = |h, at| Some(vec3(w.bodies.get(h)?.position().transform_point(at)));
                let first = on(j.body1(), j.data.local_anchor1())?;
                Some(first.distance(on(j.body2(), j.data.local_anchor2())?))
            })
            .reduce(f32::max)
    }

    /// An AI pilot's stick messages for a helicopter
    /// ([`crate::heli_pilot::PilotStick`], the 360's lift, yaw, ahead and
    /// sideways), as its pad's would be.
    pub fn pilot_helicopter(&mut self, id: VehicleId, stick: crate::heli_pilot::PilotStick) {
        let Some(r) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .and_then(|v| v.rotor.as_mut())
        else {
            return;
        };
        r.driven = true;
        r.lift = stick.lift;
        r.strafe = stick.right;
        r.controls = VehicleControls {
            throttle: stick.ahead,
            steer: -stick.yaw,
            ..VehicleControls::default()
        };
    }

    /// The ground straight under a vehicle as an AI pilot looks for it:
    /// the first thing solid but itself down from 1000 m to -1000 m
    /// (0x822ED8C0), its height.
    pub fn ground_under(&self, id: VehicleId, at: Vec3) -> Option<f32> {
        self.cast_ray_past(Vec3::new(at.x, 1000.0, at.z), Vec3::NEG_Y, 2000.0, id)
            .map(|(d, _)| 1000.0 - d)
    }

    /// Whether a helicopter has been off everything for half a second or
    /// more, as its pilot's mind reads its physics' ground time
    /// (0x822BCDC8: not over 0.5 s); `None` for one that isn't.
    pub fn helicopter_airborne(&self, id: VehicleId) -> Option<bool> {
        let v = self.vehicles.get(id.0).and_then(Option::as_ref)?;
        v.rotor.as_ref().map(|r| r.state.ground <= 0.5)
    }

    /// A helicopter's rotor speed, of full (0 to 1); `None` for anything
    /// else. What it pushes plants with ([`crate::foliage_push::HeliPush`];
    /// inferred: the 360's sim +0x3C, 0x8218BAD0).
    pub fn rotor_speed(&self, id: VehicleId) -> Option<f32> {
        let v = self.vehicles.get(id.0).and_then(Option::as_ref)?;
        v.rotor.as_ref().map(|r| r.state.spin)
    }

    /// Whether a vehicle stands on the ground as the 360's
    /// `ObjectIsGrounded` test has it (0x82354AE8, by its physics kind):
    /// a helicopter once on something over half a second (its rotor's
    /// ground time, the 360's +0x140 object's +0x4C, over 0.5); a car
    /// (`_CarPhysicsV2`, kind 2: its vtable +0x134, 0x82189A68) when a
    /// wheel touches this step (0x8219C338 counts the wheels whose contact
    /// timer, +0x0, 0x8219F510 just set back to 0.4 for a wheel with
    /// contacts, +0x34; here a wheel's ray in contact); anything else
    /// (tanks, boats, jets) always. `None` for no vehicle.
    pub fn vehicle_grounded(&self, id: VehicleId, car: bool) -> Option<bool> {
        let v = self.vehicles.get(id.0).and_then(Option::as_ref)?;
        if let Some(r) = v.rotor.as_ref() {
            return Some(r.state.ground > 0.5);
        }
        if !car {
            return Some(true);
        }
        Some(
            v.controller
                .wheels()
                .iter()
                .any(|w| w.raycast_info().is_in_contact),
        )
    }

    /// `Vehicle.IsFlipped` (0x82348358, the physics object's vtable
    /// +0x9C): only a car flips (0x82189A00: its up axis's world height
    /// under 0.5, 0x820D9EDC, and no wheel touching, as
    /// [`vehicle_grounded`](Self::vehicle_grounded)); boats, helicopters
    /// and tanks never (0x828280B0). `None` for no vehicle.
    pub fn vehicle_flipped(&self, id: VehicleId, car: bool) -> Option<bool> {
        let up = self
            .vehicle_transform(id)?
            .transform_vector3(Vec3::Y)
            .normalize_or_zero();
        Some(car && up.y < 0.5 && !self.vehicle_grounded(id, true)?)
    }

    /// Sets a car's handling by who drives it, as the 360's
    /// `CarPhys_PostStep` (0x8218A6F0) does after every physics step
    /// (from the 360 code): an AI driver puts a car not yet on it on the
    /// AI handling ([`AI_TOP`]); a player puts one that is on it back on
    /// its own `_CarPhysicsV2` record. `None` (an empty driver's seat)
    /// changes nothing, so a car an AI left stays on the AI handling until
    /// a player drives it. Cars and motorbikes (one physics class, vtable
    /// 0x820C8560, whose +0xD0 slot this is); boats, tanks and helicopters
    /// have no `_CarPhysicsV2`. A helicopter keeps whether it has a driver
    /// at all (0x8218C370, its own every update): with none its stick
    /// wobbles. Returns whether it changed.
    pub fn set_driver(&mut self, id: VehicleId, driver: Option<Driver>) -> bool {
        let Some(v) = self.vehicles.get_mut(id.0).and_then(Option::as_mut) else {
            return false;
        };
        if let Some(r) = v.rotor.as_mut() {
            r.driven = driver.is_some();
        }
        let Some(own) = v.own_handling else {
            return false;
        };
        let on = match driver {
            Some(Driver::Ai) if !v.ai_handling => own.ai(),
            Some(Driver::Player) if v.ai_handling => own,
            _ => return false,
        };
        v.ai_handling = driver == Some(Driver::Ai);
        v.top = on.top;
        v.reverse_top = on.reverse_top;
        v.handling = on.handling;
        v.tyres = on.tyres;
        v.engine = on.engine;
        // 0x821A0390 also starts its gearbox over: first gear, free to
        // change, the engine at its idle rpm (the drive's +0x4, +0x0 and
        // +0xC, as the engine step 0x821A0528 reads them).
        if let Some(e) = on.engine {
            v.gearbox.gear = 1;
            v.gearbox.clutch = 0.0;
            v.gearbox.rpm = e.rpm.0;
        }
        true
    }

    /// Says whether a player's character rides a vehicle, in any seat (the
    /// 360's byte at the vehicle's +0x40, set by 0x8217DC38 as its riders
    /// change). A car or motorbike with one aboard has its steering shaped
    /// and is steadied and turned as [`PlayerCar`] tells, and its engine
    /// drives its wheels ([`drive_axles`]); one with none is not, and its
    /// engine pushes its body ([`push_unridden`]).
    pub fn set_player_aboard(&mut self, id: VehicleId, aboard: bool) {
        if let Some(v) = self.vehicles.get_mut(id.0).and_then(Option::as_mut) {
            v.player_aboard = aboard;
        }
    }

    /// Whether a player's character rides a vehicle, as last told
    /// ([`Physics::set_player_aboard`]).
    pub fn player_aboard(&self, id: VehicleId) -> bool {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .is_some_and(|v| v.player_aboard)
    }

    /// Whether a car is on the AI handling ([`Physics::set_driver`]).
    pub fn ai_handling(&self, id: VehicleId) -> bool {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .is_some_and(|v| v.ai_handling)
    }

    /// Hands a helicopter's stick to an AI (`true`) or back to the
    /// player: with an AI it flies by its `_HelicopterPhysicsAi` record,
    /// as the 360 code picks it for one the player does not fly
    /// (0x8218C1F0).
    pub fn set_ai_pilot(&mut self, id: VehicleId, ai: bool) {
        if let Some(r) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .and_then(|v| v.rotor.as_mut())
        {
            r.ai = ai;
            r.driven |= ai;
        }
    }

    /// Puts a helicopter in the air as one made flying: its rotor at full
    /// and off the ground a second. The 360's physics starts every rotor
    /// stopped (0x821A3278); one the scripts make in the air is taken to
    /// be flying already (inferred).
    pub fn start_rotor(&mut self, id: VehicleId) {
        if let Some(r) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .and_then(|v| v.rotor.as_mut())
        {
            r.state.spin = 1.0;
            r.state.air = 1.0;
            r.state.ground = 0.0;
        }
    }

    /// How much of a helicopter is in the water, 0 to 1 (the 360's water
    /// action's share, 0x821A7608), which its rotor's state reads
    /// ([`ROTOR_DUNK`]).
    pub fn set_rotor_water(&mut self, id: VehicleId, share: f32) {
        if let Some(r) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .and_then(|v| v.rotor.as_mut())
        {
            r.water = share;
        }
    }

    /// Asks a helicopter to climb (1) or come down (-1), as fast as it
    /// can; 0 holds its height; [`KEEP_ROTOR_LIFT`] keeps its rotor
    /// turning at 0.95 without climbing.
    pub fn fly(&mut self, id: VehicleId, lift: f32) {
        if let Some(r) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .and_then(|v| v.rotor.as_mut())
        {
            r.lift = lift;
        }
    }

    /// Whether a vehicle flies (a helicopter with its template's handling).
    pub fn flies(&self, id: VehicleId) -> bool {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .is_some_and(|v| v.rotor.is_some())
    }

    /// Model-to-world transform of a vehicle.
    pub fn vehicle_transform(&self, id: VehicleId) -> Option<Mat4> {
        let v = self.vehicles.get(id.0)?.as_ref()?;
        let body = self.world.bodies.get(v.controller.chassis)?;
        let p = body.position();
        Some(Mat4::from_rotation_translation(
            Quat::from_array(p.rotation.to_array()),
            vec3(p.translation),
        ))
    }

    /// Each wheel's steering angle and spin, radians, in spec order.
    pub fn vehicle_wheels(&self, id: VehicleId) -> Vec<(f32, f32)> {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .map(|v| {
                v.controller
                    .wheels()
                    .iter()
                    .map(|w| (w.steering, w.rotation))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// [`vehicle_wheels`](Self::vehicle_wheels), but with its front wheels
    /// at the angle the 360 draws them at
    /// ([`Handling::steer_drawn`](crate::tuning::Handling::steer_drawn)).
    pub fn vehicle_wheels_drawn(&self, id: VehicleId) -> Vec<(f32, f32)> {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return Vec::new();
        };
        (v.controller.wheels().iter().zip(&v.steers))
            .map(|(w, &front)| (if front { v.steering_drawn } else { 0.0 }, w.rotation))
            .collect()
    }

    /// How far each of a vehicle's springs is compressed from its rest
    /// length, metres (0 for a wheel off the ground).
    pub fn vehicle_suspension(&self, id: VehicleId) -> Vec<f32> {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .map(|v| {
                v.controller
                    .wheels()
                    .iter()
                    .map(|w| {
                        let ray = w.raycast_info();
                        if ray.is_in_contact {
                            w.suspension_rest_length - ray.suspension_length
                        } else {
                            0.0
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Each of a vehicle's wheels' drive force and brake as last set, in
    /// spec order (what the controls put on it; for logs).
    pub fn vehicle_wheel_forces(&self, id: VehicleId) -> Vec<(f32, f32)> {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .map(|v| {
                v.controller
                    .wheels()
                    .iter()
                    .map(|w| (w.engine_force, w.brake))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// How far each of a vehicle's wheels sits above where its model has
    /// it, chassis space, metres, in spec order: up as its spring squeezes
    /// over a bump, down as it hangs off a ledge or in the air. That
    /// puts its centre a radius short of what its ray hit, along its spring,
    /// as the original's (`CarWheel_Place`, 0x8219F7C0). A leaning wheel's
    /// centre so stands less than its template's radius over the ground:
    /// the Chopper's front one 0.307 m, where its model has it at 0.319.
    ///
    /// Not done: the original draws a wheel no further down than its spring
    /// without `ExtraInvisibleSpringLength`, and no further up than a tenth
    /// of its radius over the spring's top.
    pub fn vehicle_wheel_lift(&self, id: VehicleId) -> Vec<f32> {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .map(|v| {
                v.controller
                    .wheels()
                    .iter()
                    .zip(&v.tops)
                    .map(|(w, top)| {
                        let ray = w.raycast_info();
                        let length = if ray.is_in_contact {
                            ray.suspension_length
                        } else {
                            w.suspension_rest_length
                        };
                        // The model's wheel centre is `top` under its
                        // spring's top (see `add_vehicle_turned`).
                        top - length
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether a vehicle's body is asleep (a car or a tank keeping still,
    /// [`Rest`], or put to sleep, [`sleep_vehicle`](Self::sleep_vehicle)).
    pub fn vehicle_asleep(&self, id: VehicleId) -> bool {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .and_then(|v| self.world.bodies.get(v.controller.chassis))
            .is_some_and(|b| b.is_sleeping())
    }

    /// How many of a vehicle's wheels touch the ground, of how many.
    pub fn vehicle_contacts(&self, id: VehicleId) -> (usize, usize) {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .map_or((0, 0), |v| {
                let wheels = v.controller.wheels();
                let down = wheels
                    .iter()
                    .filter(|w| w.raycast_info().is_in_contact)
                    .count();
                (down, wheels.len())
            })
    }

    /// What a vehicle's body is in contact with (its wheels' contacts
    /// aside): each static's key (`None` for anything else solid, such as
    /// another vehicle) with the deepest point of contact on the body and
    /// the box the thing touched fills, world space. To find what holds a
    /// stuck vehicle.
    #[allow(clippy::type_complexity)]
    /// What vehicle `id`'s body touches that is not a static: each other
    /// body's owner (another vehicle's chassis by its id, a loose piece by
    /// its debris id, else a body) and whether it is awake. Log only.
    pub fn vehicle_touching_bodies(&self, id: VehicleId) -> Vec<String> {
        let Some(body) = self
            .vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .and_then(|v| self.world.bodies.get(v.controller.chassis))
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for &c in body.colliders() {
            for pair in self.world.narrow_phase.contact_pairs_with(c) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let other = if pair.collider1 == c {
                    pair.collider2
                } else {
                    pair.collider1
                };
                if self.keys.contains_key(&other) {
                    continue;
                }
                let Some(h) = self.world.colliders.get(other).and_then(|o| o.parent()) else {
                    continue;
                };
                let awake = self.world.bodies.get(h).is_some_and(|b| !b.is_sleeping());
                let owner = if let Some(v) = self
                    .vehicles
                    .iter()
                    .position(|v| v.as_ref().is_some_and(|v| v.controller.chassis == h))
                {
                    format!("vehicle {v}")
                } else if let Some(d) = self.debris.iter().position(|d| *d == Some(h)) {
                    format!("debris {d}")
                } else {
                    "a body".to_owned()
                };
                let line = format!("{owner} ({})", if awake { "awake" } else { "asleep" });
                if !out.contains(&line) {
                    out.push(line);
                }
            }
        }
        out
    }

    pub fn vehicle_touching(&self, id: VehicleId) -> Vec<(Option<StaticKey>, Vec3, (Vec3, Vec3))> {
        let Some(body) = self
            .vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .and_then(|v| self.world.bodies.get(v.controller.chassis))
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for &c in body.colliders() {
            let Some(own) = self.world.colliders.get(c) else {
                continue;
            };
            for pair in self.world.narrow_phase.contact_pairs_with(c) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let first = pair.collider1 == c;
                let other = if first {
                    pair.collider2
                } else {
                    pair.collider1
                };
                let Some(deepest) = pair
                    .manifolds()
                    .iter()
                    .flat_map(|m| &m.points)
                    .min_by(|a, b| a.dist.total_cmp(&b.dist))
                else {
                    continue;
                };
                let local = if first {
                    deepest.local_p1
                } else {
                    deepest.local_p2
                };
                let key = self.keys.get(&other).copied();
                let span = self
                    .world
                    .colliders
                    .get(other)
                    .map_or((Vec3::ZERO, Vec3::ZERO), |o| {
                        let b = o.compute_aabb();
                        (vec3(b.mins), vec3(b.maxs))
                    });
                out.push((key, vec3(own.position().transform_point(local)), span));
            }
        }
        out
    }

    /// The props that are bodies of their own ([`add_prop_body`]) a
    /// vehicle's body is in contact with after the last step, each once:
    /// the prop's piece, the point of deepest contact (world), the speed
    /// they closed at along the contact normal before the step (m/s; the
    /// vehicle's velocity at that point less the prop's), and the prop
    /// body's mass. From the 360 code: a collision event's size takes the
    /// contacts' closing speed (0x82162BB8) and the two masses (0x82163758,
    /// [`crate::durability::crash_size`]).
    ///
    /// [`add_prop_body`]: Physics::add_prop_body
    pub fn vehicle_prop_hits(&self, id: VehicleId) -> Vec<(DebrisId, Vec3, f32, f32)> {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let Some(body) = self.world.bodies.get(v.controller.chassis) else {
            return Vec::new();
        };
        let centre = vec3(body.center_of_mass());
        let mut out: Vec<(DebrisId, Vec3, f32, f32)> = Vec::new();
        for &c in body.colliders() {
            let Some(mine) = self.world.colliders.get(c) else {
                continue;
            };
            for pair in self.world.narrow_phase.contact_pairs_with(c) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let first = pair.collider1 == c;
                let other = if first {
                    pair.collider2
                } else {
                    pair.collider1
                };
                let Some(h) = self.world.colliders.get(other).and_then(|o| o.parent()) else {
                    continue;
                };
                if !self.prop_rest.contains_key(&h) {
                    continue;
                }
                let Some(d) = self.debris.iter().position(|x| *x == Some(h)).map(DebrisId) else {
                    continue;
                };
                if out.iter().any(|o| o.0 == d) {
                    continue;
                }
                let Some((manifold, deepest)) = pair
                    .manifolds()
                    .iter()
                    .flat_map(|m| m.points.iter().map(move |p| (m, p)))
                    .min_by(|a, b| a.1.dist.total_cmp(&b.1.dist))
                else {
                    continue;
                };
                let (local, normal) = if first {
                    (deepest.local_p1, vec3(manifold.data.normal))
                } else {
                    (deepest.local_p2, -vec3(manifold.data.normal))
                };
                let at = vec3(mine.position().transform_point(local));
                let n = normal.normalize_or_zero();
                let vehicle = v.before + v.spin_before.cross(at - centre);
                let prop = self.prop_before.get(&h).copied().unwrap_or(Vec3::ZERO);
                let closing = (vehicle - prop).dot(n).max(0.0);
                let mass = self.world.bodies.get(h).map_or(0.0, |b| b.mass());
                out.push((d, at, closing, mass));
            }
        }
        out
    }

    /// The statics a vehicle's body is in contact with (its wheels'
    /// contacts aside): the terrain's cells, placed objects, buildings and
    /// a state layer's models, each once, with the deepest point of
    /// contact, the contact normal from the vehicle toward it (world
    /// space) and its mass (0 for a fixed one, as the 360's collision
    /// event's size takes it: [`crate::durability::crash_size`]).
    pub fn vehicle_static_hits(&self, id: VehicleId) -> Vec<(StaticKey, Vec3, Vec3, f32)> {
        let Some(body) = self
            .vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .and_then(|v| self.world.bodies.get(v.controller.chassis))
        else {
            return Vec::new();
        };
        let mut out: Vec<(StaticKey, Vec3, Vec3, f32)> = Vec::new();
        for &c in body.colliders() {
            let Some(mine) = self.world.colliders.get(c) else {
                continue;
            };
            for pair in self.world.narrow_phase.contact_pairs_with(c) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let first = pair.collider1 == c;
                let other = if first {
                    pair.collider2
                } else {
                    pair.collider1
                };
                let Some(&key) = self.keys.get(&other) else {
                    continue;
                };
                if out.iter().any(|(k, ..)| *k == key) {
                    continue;
                }
                let Some((manifold, deepest)) = pair
                    .manifolds()
                    .iter()
                    .flat_map(|m| m.points.iter().map(move |p| (m, p)))
                    .min_by(|a, b| a.1.dist.total_cmp(&b.1.dist))
                else {
                    continue;
                };
                let (local, normal) = if first {
                    (deepest.local_p1, vec3(manifold.data.normal))
                } else {
                    (deepest.local_p2, -vec3(manifold.data.normal))
                };
                let mass = self
                    .world
                    .colliders
                    .get(other)
                    .and_then(|o| o.parent())
                    .and_then(|b| self.world.bodies.get(b))
                    .filter(|b| b.is_dynamic())
                    .map_or(0.0, |b| b.mass());
                out.push((
                    key,
                    vec3(mine.position().transform_point(local)),
                    normal.normalize_or_zero(),
                    mass,
                ));
            }
        }
        out
    }

    /// The other vehicles a vehicle's body is in contact with, body to
    /// body, each once, with the deepest point of contact and the contact
    /// normal from this one toward the other (world space).
    pub fn vehicle_bumps(&self, id: VehicleId) -> Vec<(VehicleId, Vec3, Vec3)> {
        let chassis = |v: &VehicleId| {
            self.vehicles
                .get(v.0)
                .and_then(Option::as_ref)
                .map(|v| v.controller.chassis)
        };
        let Some(own) = chassis(&id) else {
            return Vec::new();
        };
        let Some(body) = self.world.bodies.get(own) else {
            return Vec::new();
        };
        let mut out: Vec<(VehicleId, Vec3, Vec3)> = Vec::new();
        for &c in body.colliders() {
            let Some(mine) = self.world.colliders.get(c) else {
                continue;
            };
            for pair in self.world.narrow_phase.contact_pairs_with(c) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let first = pair.collider1 == c;
                let other = if first {
                    pair.collider2
                } else {
                    pair.collider1
                };
                let Some(parent) = self.world.colliders.get(other).and_then(|o| o.parent()) else {
                    continue;
                };
                let Some(them) = (0..self.vehicles.len())
                    .map(VehicleId)
                    .find(|v| *v != id && chassis(v) == Some(parent))
                else {
                    continue;
                };
                if out.iter().any(|(v, ..)| *v == them) {
                    continue;
                }
                let Some((manifold, deepest)) = pair
                    .manifolds()
                    .iter()
                    .flat_map(|m| m.points.iter().map(move |p| (m, p)))
                    .min_by(|a, b| a.1.dist.total_cmp(&b.1.dist))
                else {
                    continue;
                };
                // The manifold's normal points from its first collider
                // toward its second.
                let (local, normal) = if first {
                    (deepest.local_p1, vec3(manifold.data.normal))
                } else {
                    (deepest.local_p2, -vec3(manifold.data.normal))
                };
                out.push((
                    them,
                    vec3(mine.position().transform_point(local)),
                    normal.normalize_or_zero(),
                ));
            }
        }
        out
    }

    /// The statics a vehicle's body is in contact with (its wheels'
    /// contacts aside), each once: what it ran into.
    pub fn vehicle_statics(&self, id: VehicleId) -> Vec<StaticKey> {
        let Some(body) = self
            .vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .and_then(|v| self.world.bodies.get(v.controller.chassis))
        else {
            return Vec::new();
        };
        self.statics_touching(body.colliders())
    }

    /// Where a vehicle's body is in contact with statics (its wheels'
    /// contacts aside): whose, where (world space), and how fast the body
    /// was closing on it there along the contact before the step (m/s,
    /// with its spin: the 360's contact event's speed, +0x1C). One for each
    /// face met, the deepest.
    pub fn vehicle_static_touches(&self, id: VehicleId) -> Vec<(StaticKey, Vec3, f32)> {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let Some(body) = self.world.bodies.get(v.controller.chassis) else {
            return Vec::new();
        };
        let heart = vec3(body.center_of_mass());
        let mut out = Vec::new();
        for &c in body.colliders() {
            let Some(mine) = self.world.colliders.get(c) else {
                continue;
            };
            for pair in self.world.narrow_phase.contact_pairs_with(c) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let first = pair.collider1 == c;
                let other = if first {
                    pair.collider2
                } else {
                    pair.collider1
                };
                let Some(&key) = self.keys.get(&other) else {
                    continue;
                };
                for m in pair.manifolds() {
                    let Some(p) = m.points.iter().min_by(|a, b| a.dist.total_cmp(&b.dist)) else {
                        continue;
                    };
                    // From the vehicle toward what it met.
                    let (local, toward) = if first {
                        (p.local_p1, vec3(m.data.normal))
                    } else {
                        (p.local_p2, -vec3(m.data.normal))
                    };
                    let at = vec3(mine.position().transform_point(local));
                    let speed = v.before + v.spin_before.cross(at - heart);
                    out.push((key, at, speed.dot(toward.normalize_or_zero())));
                }
            }
        }
        out
    }

    /// The statics a loose piece is in contact with, each once: what holds
    /// one that hardly moved (the gate test asks).
    pub fn debris_statics(&self, id: DebrisId) -> Vec<StaticKey> {
        let Some(body) = self
            .debris
            .get(id.0)
            .copied()
            .flatten()
            .and_then(|h| self.world.bodies.get(h))
        else {
            return Vec::new();
        };
        self.statics_touching(body.colliders())
    }

    /// The statics meeting a box (`lo` to `hi` in its own space, placed at
    /// `place`), each once: what stands where a building does.
    pub fn statics_in_box(&self, place: Mat4, (lo, hi): (Vec3, Vec3)) -> Vec<StaticKey> {
        let (_, rotation, translation) = place.to_scale_rotation_translation();
        let rotation = rotation.normalize();
        let middle = translation + rotation * ((lo + hi) * 0.5);
        let shape = r::Cuboid::new(vector((hi - lo).max(Vec3::splat(0.02)) * 0.5));
        let mut out = Vec::new();
        for (handle, _) in
            self.world
                .intersect_shape(pose(middle, rotation), &shape, r::QueryFilter::default())
        {
            if let Some(&key) = self.keys.get(&handle)
                && !out.contains(&key)
            {
                out.push(key);
            }
        }
        out
    }

    /// The height that clears every placed object whose box meets the one
    /// `half` metres to each side of `at`: the highest of their origins
    /// raised by the whole diagonal of their own boxes. `None` where
    /// nothing stands.
    ///
    /// From the 360 code: how `Airstrike_Flyby` 0x82392AE8 sizes up what
    /// `PhysWorld_ProbeA` 0x82154020 finds. The terrain, which it takes by
    /// its height instead, is left out here ([`Self::terrain_height`]), and
    /// so are vehicles and loose things, which it does count.
    pub fn clear_of_statics(&self, at: Vec3, half: f32) -> Option<f32> {
        use rapier3d::parry::bounding_volume::BoundingVolume;
        let half = Vec3::splat(half);
        let around = r::Aabb::new(vector(at - half), vector(at + half));
        self.world
            .query_pipeline_with_filter(solid())
            .intersect_aabb_conservative(around)
            .filter(|(h, c)| {
                !matches!(self.keys.get(h), None | Some(StaticKey::Cell(_)))
                    && c.compute_aabb().intersects(&around)
            })
            .map(|(_, c)| c.translation().y + c.shape().compute_local_aabb().extents().length())
            .reduce(f32::max)
    }

    /// The statics any of `colliders` is in contact with, each once.
    fn statics_touching(&self, colliders: &[r::ColliderHandle]) -> Vec<StaticKey> {
        let mut out = Vec::new();
        for &c in colliders {
            for pair in self.world.narrow_phase.contact_pairs_with(c) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let other = if pair.collider1 == c {
                    pair.collider2
                } else {
                    pair.collider1
                };
                if let Some(&key) = self.keys.get(&other)
                    && !out.contains(&key)
                {
                    out.push(key);
                }
            }
        }
        out
    }

    /// Whether a vehicle's engine is pulling (or backing) it.
    pub fn vehicle_pulling(&self, id: VehicleId) -> bool {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .is_some_and(|v| {
                (v.tyres.is_some() && v.pulling)
                    || v.controller.wheels().iter().any(|w| w.engine_force != 0.0)
            })
    }

    /// A vehicle's velocity, m/s.
    /// Each of a vehicle's springs this step: its length (L less its
    /// squeeze, metres; below 0 when its ground stands above the wheel's
    /// centre), whether the 360's step gave it ground, and its push
    /// (Rapier's spring and the 360's damping, N s). Log only.
    pub fn vehicle_spring_steps(&self, id: VehicleId) -> Vec<(f32, bool, f32)> {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return Vec::new();
        };
        v.controller
            .wheels()
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let ray = w.raycast_info();
                let d = v.dampers.get(i);
                let push = w.wheel_suspension_force.min(w.max_suspension_force) / 60.0
                    + d.map_or(0.0, |d| d.extra);
                (
                    ray.suspension_length,
                    d.map_or(ray.is_in_contact, |d| d.grounded),
                    push,
                )
            })
            .collect()
    }

    pub fn vehicle_velocity(&self, id: VehicleId) -> Vec3 {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .and_then(|v| self.world.bodies.get(v.controller.chassis))
            .map_or(Vec3::ZERO, |b| vec3(b.linvel()))
    }

    /// How much of a boat is in the water, 0 to 1: eased toward 1 while
    /// any of its floats is in it ([`float_hull`]; the 360's boat action
    /// +0x154). None for anything that doesn't float on them.
    pub fn boat_in_water(&self, id: VehicleId) -> Option<f32> {
        let v = self.vehicles.get(id.0)?.as_ref()?;
        Some(v.hull.as_ref()?.water_share)
    }

    /// A vehicle's angular velocity, rad/s.
    pub fn vehicle_spin(&self, id: VehicleId) -> Vec3 {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .and_then(|v| self.world.bodies.get(v.controller.chassis))
            .map_or(Vec3::ZERO, |b| vec3(b.angvel()))
    }

    /// Signed forward speed, m/s. None while held
    /// ([`hold_vehicle`](Self::hold_vehicle)): the controller isn't run
    /// then, so its own reading is the one from before it was held.
    pub fn vehicle_speed(&self, id: VehicleId) -> f32 {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .filter(|v| !v.held)
            .map_or(0.0, |v| v.controller.current_vehicle_speed)
    }

    /// What the ground under a vehicle is made of: the surface word of
    /// what its first wheel down touches, 0 with none down; for one
    /// without wheels, of what a ray straight down from it meets within
    /// `max` metres. 0 for nothing that says.
    ///
    /// From the 360 code: the surface its sounds go by is a wheel's
    /// (0x8218ABE0 picks the best of them, one in contact over one not,
    /// the first of equals). From samples: nearly every wheeled model's
    /// origin is at its wheels' feet (the VZ jeep's 8 mm over them, the
    /// `M35` truck's 14 mm under), so a ray from there, as this was,
    /// starts at the road or under it and misses it.
    pub fn vehicle_ground(&self, id: VehicleId, max: f32) -> u32 {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return 0;
        };
        let Some(body) = self.world.bodies.get(v.controller.chassis) else {
            return 0;
        };
        let wheels = v.controller.wheels();
        let (from, way, max) = if wheels.is_empty() {
            (body.translation(), Vec3::NEG_Y, max)
        } else {
            let Some(w) = wheels.iter().find(|w| w.raycast_info().is_in_contact) else {
                return 0;
            };
            // Its own ray again, to learn the triangle.
            let from = w.raycast_info().hard_point_ws;
            let reach = vec3(w.raycast_info().contact_point_ws) - vec3(from);
            (
                from,
                reach.try_normalize().unwrap_or(Vec3::NEG_Y),
                reach.length() + WHEEL_GROUND_SLACK,
            )
        };
        let ray = r::Ray::new(from, vector(way));
        let filter = solid().exclude_rigid_body(v.controller.chassis);
        self.world
            .query_pipeline_with_filter(filter)
            .cast_ray_and_get_normal(&ray, max, true)
            .and_then(|(handle, hit)| Some(self.surfaces.get(&handle)?.surface_of(hit.subshape)))
            .unwrap_or(0)
    }

    /// How fast a vehicle's wheels and tracks roll, m/s: its chassis's
    /// velocity along its own forward axis, signed (the controller's
    /// [`vehicle_speed`](Self::vehicle_speed) is the whole velocity's
    /// length, so a parked tank bobbing on its springs reads as moving).
    /// None while held, nor under [`ROLL_REST`].
    pub fn vehicle_rolling(&self, id: VehicleId) -> f32 {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return 0.0;
        };
        if v.held {
            return 0.0;
        }
        let Some(at) = self.vehicle_transform(id) else {
            return 0.0;
        };
        let along = self
            .vehicle_velocity(id)
            .dot(at.z_axis.truncate().normalize_or_zero());
        if along.abs() < ROLL_REST { 0.0 } else { along }
    }

    /// A wheeled vehicle's engine's drive at its wheels this step, N
    /// (the gear's torque over a wheel's radius, twice: the shares of its
    /// wheels sum to 2), or on its body with no player aboard
    /// ([`push_unridden`]), its footing, and how many wheels are down: for
    /// the coast log.
    pub fn vehicle_drive_force(&self, id: VehicleId) -> (f32, f32, usize) {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return (0.0, 0.0, 0);
        };
        let wheels = v.controller.wheels();
        let r = v.engine.map_or(1.0, |e| e.wheel_radius(false));
        let down = wheels
            .iter()
            .filter(|w| w.raycast_info().is_in_contact)
            .count();
        let body = self.world.bodies.get(v.controller.chassis);
        let unridden = v.unridden * body.map_or(0.0, |b| b.mass());
        (2.0 * v.drive / r + unridden, v.footing, down)
    }

    /// The gear a wheeled vehicle's engine drives in (0 reverse, 1 first)
    /// and how fast that engine turns, rpm; `None` for a tank.
    pub fn vehicle_gear(&self, id: VehicleId) -> Option<(usize, f32)> {
        let v = self.vehicles.get(id.0).and_then(Option::as_ref)?;
        v.engine?;
        Some((v.gearbox.gear, v.gearbox.rpm))
    }

    /// Whether a vehicle's driver is braking ([`drive`](Self::drive) last
    /// had it pulling against the way it rolls, or on its handbrake): its
    /// brake lamps glow. A wreck's never do.
    pub fn vehicle_braking(&self, id: VehicleId) -> bool {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .is_some_and(|v| v.braking && !v.wrecked)
    }

    /// A vehicle's lamps from its driver's inputs
    /// ([`crate::vehicle_lamps`]). A wreck's are dark.
    pub fn vehicle_lamps(&self, id: VehicleId) -> crate::model::Lamps {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .filter(|v| !v.wrecked)
            .map(|v| {
                let gear = v.engine.map(|_| v.gearbox.gear);
                crate::vehicle_lamps::from_inputs(gear, v.backing, v.braking)
            })
            .unwrap_or_default()
    }

    /// Makes a vehicle a wreck: its wheels no longer carry it (the 360
    /// sets a dead vehicle up without its wheel action), so it drops onto
    /// its wrecked chassis and slides to a stop instead of rolling on.
    pub fn wreck_vehicle(&mut self, id: VehicleId) {
        let Some(v) = self.vehicles.get_mut(id.0).and_then(Option::as_mut) else {
            return;
        };
        v.wrecked = true;
        // How low the rims reach, chassis space.
        let mut rims = f32::INFINITY;
        for (w, top) in v.controller.wheels_mut().iter_mut().zip(&v.tops) {
            let centre = (w.chassis_connection_point_cs + w.direction_cs * *top).y;
            rims = rims.min(centre - w.radius * WRECK_RIM);
            w.max_suspension_force = 0.0;
            w.friction_slip = 0.0;
            w.engine_force = 0.0;
            w.brake = 0.0;
        }
        let Some(body) = self.world.bodies.get_mut(v.controller.chassis) else {
            return;
        };
        // Its wrecked chassis body, as the 360 rebuilds it once the wreck's
        // parts show ([`crate::vehicle::WreckBody`]): its shapes, friction
        // and damping in place of the intact one's, its mass and motion
        // kept. From the 360 code: a kill queues the object (0x82182CE8)
        // for its physics to be rebuilt (0x82152780: bodies on hidden parts
        // dropped, 0x82184370, then set up again, 0x821831B0); an object
        // whose health (its record's +4) is under 0.01 is set up reduced
        // (+0x15): one body, its showing chassis part's (0x8216C570), and
        // no wheel action (0x821897F8 drops it, 0x82185240). Its set-up
        // still asks for the hull set and gives it the template's mass
        // (0x82182848). So its turret's bodies go and its wheels stop
        // carrying it.
        if let Some(wreck) = v.wreck.clone() {
            let mass = body.mass_properties().local_mprops;
            let m = wreck.material;
            body.set_linear_damping(m.linear_damping);
            body.set_angular_damping(m.angular_damping);
            let old: Vec<_> = body.colliders().to_vec();
            // Its system group too ([`filtered_apart`]): an object keeps its
            // groups through rebuilds (0x8216C428), and here its turret and
            // gun stay on the wreck.
            let kept = old
                .first()
                .and_then(|&h| self.world.colliders.get(h))
                .map(|c| (c.collision_groups(), c.user_data, c.active_hooks()));
            let chassis = v.controller.chassis;
            for h in old {
                self.bumpers.remove(&h);
                self.world.remove_collider(h);
            }
            for (i, shape) in wreck
                .shapes
                .iter()
                .filter_map(|v| {
                    let points: Vec<_> = v.iter().map(|&p| vector(p)).collect();
                    r::SharedShape::convex_hull(&points)
                })
                .enumerate()
            {
                let mut c = r::ColliderBuilder::new(shape)
                    .friction(m.friction)
                    .friction_combine_rule(r::CoefficientCombineRule::Min);
                if let Some((groups, system, hooks)) = kept {
                    c = c
                        .collision_groups(groups)
                        .user_data(system)
                        .active_hooks(hooks);
                }
                let c = if i == 0 {
                    c.mass_properties(mass)
                } else {
                    c.density(0.0)
                };
                insert_collider(&mut self.world, c, Some(chassis));
            }
            // Its mass and motion kept, as told: the colliders' masses
            // summed afresh. Rapier adds a collider's mass to its body's as
            // it is attached but takes nothing off as one is removed until
            // its next step, so the intact body's mass was counted twice
            // (q728k: the Phoenix's 2000 kg read 4000 in the step it was
            // wrecked, when its death frame's blasts push it).
            if let Some(body) = self.world.bodies.get_mut(chassis) {
                body.recompute_mass_properties_from_colliders(&self.world.colliders);
            }
            return;
        }
        // No wrecked chassis body in its model: the 360 still rebuilds it
        // through the body builder (0x8216A290), so it slides and slows as
        // a `PHY2` body of the commonest record does ([`BodyMaterial::COMMON`]:
        // friction 0.3, no linear damping, 0.8 angular), not by the
        // invented 1.5 damping and 0.9 friction it had.
        let m = BodyMaterial::COMMON;
        body.set_linear_damping(m.linear_damping);
        body.set_angular_damping(m.angular_damping);
        // An invented box hull (the first collider; a turret's comes
        // after), which stopped at the wheels' centres, reaches down to the
        // rims and drags on the ground; a hull of its chassis's own shapes
        // ([`VehicleSpec::shapes`]) just drags.
        for (i, &h) in body.colliders().iter().enumerate() {
            let Some(c) = self.world.colliders.get_mut(h) else {
                continue;
            };
            if c.shape().as_cuboid().is_none() {
                c.set_friction(m.friction);
                continue;
            }
            if i > 0 {
                continue;
            }
            let (Some(cube), Some(at)) = (
                c.shape().as_cuboid().map(|b| vec3(b.half_extents)),
                c.position_wrt_parent().map(|p| vec3(p.translation)),
            ) else {
                continue;
            };
            let (top, bottom) = (at.y + cube.y, (at.y - cube.y).min(rims));
            if !bottom.is_finite() {
                continue;
            }
            let half = (top - bottom) * 0.5;
            c.set_shape(r::SharedShape::cuboid(cube.x, half, cube.z));
            c.set_translation_wrt_parent(vector(Vec3::new(at.x, bottom + half, at.z)));
            c.set_friction(m.friction);
        }
    }

    /// Holds a vehicle where it is, its body fixed (the ground under it
    /// has streamed out, far from the player, and it would fall through
    /// the island), or lets it go again, at rest.
    pub fn hold_vehicle(&mut self, id: VehicleId, held: bool) {
        let Some(v) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .filter(|v| v.held != held)
        else {
            return;
        };
        v.held = held;
        if let Some(body) = self.world.bodies.get_mut(v.controller.chassis) {
            let kind = if held {
                r::RigidBodyType::Fixed
            } else {
                r::RigidBodyType::Dynamic
            };
            body.set_body_type(kind, true);
            body.set_linvel(r::Vector::ZERO, true);
            body.set_angvel(r::Vector::ZERO, true);
        }
    }

    /// Puts vehicle `id` to sleep where it is, at rest, with its turret
    /// and gun: as a layer's vehicle is made, its bodies added to the world
    /// without waking them (the physics manager's flush, 0x82165958, adds
    /// with activation 0; Xenia settle7's fresh parked Phoenix asleep from
    /// its first sample). It stays so until its input, a push, a move or
    /// something awake touching it wakes it. Not for a boat or a
    /// helicopter, which don't sleep here.
    pub fn sleep_vehicle(&mut self, id: VehicleId) {
        let Some(v) = self
            .vehicles
            .get_mut(id.0)
            .and_then(Option::as_mut)
            .filter(|v| !v.held && !v.wrecked)
        else {
            return;
        };
        let Some(rest) = &mut v.rest else {
            return;
        };
        rest.asleep = true;
        let hinged = v
            .hinge
            .iter()
            .flat_map(|h| std::iter::once(h.body).chain(h.gun.as_ref().map(|g| g.body)));
        for h in std::iter::once(v.controller.chassis).chain(hinged) {
            if let Some(b) = self.world.bodies.get_mut(h) {
                b.set_linvel(r::Vector::ZERO, false);
                b.set_angvel(r::Vector::ZERO, false);
                b.sleep();
                // Rapier wakes a body just added at its next step: asleep
                // again after it.
                self.prop_sleep.push(h);
            }
        }
    }

    /// Whether a vehicle is held where it is.
    pub fn vehicle_held(&self, id: VehicleId) -> bool {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .is_some_and(|v| v.held)
    }

    /// A vehicle's velocity before the last step, m/s: what it hit things
    /// with (a crash stops it within the step).
    /// How much vehicle `id`'s velocity changed over the last 360 update
    /// (1/30 s, two of these steps), m/s: what its seats'
    /// `TossSpeedChange` is measured against. From the 360 code: the car
    /// physics' update (0x8218A138) keeps `|v - v_last|²` at +0x14C (v
    /// from vfunc +0x4C, v_last at +0x140), which its vfunc +0x68
    /// (0x82188A78) answers and the exit kind (0x822A2B60) tests.
    pub fn vehicle_jolt(&self, id: VehicleId) -> f32 {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .map_or(0.0, |v| v.jolt)
    }

    /// Vehicle `id`'s velocity one 360 update ago (the older of its
    /// history's two, before any jolt [`vehicle_jolt`](Self::vehicle_jolt)
    /// measures): the +0x140 the car physics keeps (0x8218A138), which its
    /// crash ejection hands its riders.
    pub fn vehicle_velocity_pre_jolt(&self, id: VehicleId) -> Vec3 {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .and_then(|v| v.history.map(|h| h[1]))
            .unwrap_or(Vec3::ZERO)
    }

    pub fn vehicle_velocity_before(&self, id: VehicleId) -> Vec3 {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .map_or(Vec3::ZERO, |v| v.before)
    }

    /// A vehicle's spin before the last step, radians a second about each
    /// axis.
    pub fn vehicle_spin_before(&self, id: VehicleId) -> Vec3 {
        self.vehicles
            .get(id.0)
            .and_then(Option::as_ref)
            .map_or(Vec3::ZERO, |v| v.spin_before)
    }

    /// Sets a vehicle's spin, radians a second about each axis.
    pub fn set_vehicle_spin(&mut self, id: VehicleId, spin: Vec3) {
        self.let_go_vehicle(id);
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return;
        };
        if let Some(body) = self.world.bodies.get_mut(v.controller.chassis) {
            body.set_angvel(vector(spin), true);
        }
    }

    /// Sets a vehicle's velocity, m/s (as it was before something it hit
    /// gave way).
    pub fn set_vehicle_velocity(&mut self, id: VehicleId, velocity: Vec3) {
        self.let_go_vehicle(id);
        let Some(v) = self.vehicles.get_mut(id.0).and_then(Option::as_mut) else {
            return;
        };
        if let Some(body) = self.world.bodies.get_mut(v.controller.chassis) {
            body.set_linvel(vector(velocity), true);
        }
        // Set, not driven into: no jolt ([`Physics::vehicle_jolt`]).
        v.history = None;
        v.jolt = 0.0;
    }

    /// Holds a vehicle at `velocity`, m/s, keeping its velocity history:
    /// a run-up for the offscreen checks, so a crash after it still counts
    /// as a jolt ([`vehicle_jolt`](Self::vehicle_jolt)).
    pub fn hold_vehicle_velocity(&mut self, id: VehicleId, velocity: Vec3) {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return;
        };
        if let Some(body) = self.world.bodies.get_mut(v.controller.chassis) {
            body.set_linvel(vector(velocity), true);
        }
    }

    /// Puts a vehicle at `position` facing `rotation`, at rest: its hull,
    /// and its turret and gun as they stand on it.
    ///
    /// From the 360 code: an object's transform set (0x82181D78, its physics
    /// actor's +0x84) goes to its main body, and each of its other bodies is
    /// moved by what that one was. Before, only the hull was put here.
    /// VzaCon001's AMX30, brought 1.8 m up to a delivery's hook, was doing
    /// 41 m/s a second later (2026-12-29); a stand-in tank brought up as far
    /// had its gun left inside the hull and was thrown at 58 m/s. At rest is
    /// the port's own.
    pub fn place_vehicle(&mut self, id: VehicleId, position: Vec3, rotation: Quat) {
        self.let_go_vehicle(id);
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return;
        };
        let hinge = v.hinge.as_ref();
        let bodies = std::iter::once(v.controller.chassis)
            .chain(hinge.map(|h| h.body))
            .chain(hinge.and_then(|h| h.gun.as_ref()).map(|g| g.body));
        let to = pose(position, rotation.normalize());
        let Some(was) = (self.world.bodies.get(v.controller.chassis)).map(|b| *b.position()) else {
            return;
        };
        for h in bodies {
            if let Some(body) = self.world.bodies.get_mut(h) {
                let on_hull = was.inv_mul(body.position());
                body.set_position(to * on_hull, true);
                body.set_linvel(vector(Vec3::ZERO), true);
                body.set_angvel(vector(Vec3::ZERO), true);
            }
        }
    }

    /// Turns an overturned vehicle upright where it is: its hull, and its
    /// turret and gun as they stand on it. Invented: how the original rights
    /// one was not found.
    ///
    /// Inferred: that its turret and gun come along. From the 360 code, a
    /// tank's transform set (0x82181D78, its physics actor's +0x84) takes
    /// each of its other bodies by what its main one was moved, but nothing
    /// was found that rights a vehicle by it. Before, they stayed 1.5 m under
    /// its hull as they lay, and their joints threw it about.
    pub fn right_vehicle(&mut self, id: VehicleId) {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return;
        };
        let chassis = v.controller.chassis;
        let hinge = v.hinge.as_ref();
        let parts = std::iter::once(chassis)
            .chain(hinge.map(|h| h.body))
            .chain(hinge.and_then(|h| h.gun.as_ref()).map(|g| g.body));
        let Some(was) = self.world.bodies.get(chassis).map(|b| *b.position()) else {
            return;
        };
        let forward = was.rotation * r::Vector::Z;
        let yaw = forward.x.atan2(forward.z);
        let to = r::Pose::from_parts(
            was.translation + r::Vector::Y * 1.5,
            r::Rotation::from_rotation_y(yaw),
        );
        for h in parts {
            if let Some(body) = self.world.bodies.get_mut(h) {
                let on_hull = was.inv_mul(body.position());
                body.set_position(to * on_hull, true);
                body.set_linvel(r::Vector::ZERO, true);
                body.set_angvel(r::Vector::ZERO, true);
            }
        }
    }

    /// A blast's push on a vehicle, as the 360's rigid push gives it
    /// (0x8215CBC8): the impulses `pushes` (kg m/s, each at its world
    /// point) are applied, then the change they made to its linear and
    /// angular velocity is **topped up** per axis against what it had
    /// before ([`top_up`], 0x8215BF38), and its velocities are set to the
    /// old ones plus that (0x8262AA20, 0x8262AAC0). A push never adds to
    /// speed already going its way, only brings it up to the push's.
    pub fn push_vehicle_topped(&mut self, id: VehicleId, pushes: &[(Vec3, Vec3)]) {
        self.let_go_vehicle(id);
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return;
        };
        let Some(body) = self.world.bodies.get_mut(v.controller.chassis) else {
            return;
        };
        let (linear, angular) = (vec3(body.linvel()), vec3(body.angvel()));
        for &(impulse, at) in pushes {
            body.apply_impulse_at_point(vector(impulse), vector(at), true);
        }
        let dv = vec3(body.linvel()) - linear;
        let dw = vec3(body.angvel()) - angular;
        body.set_linvel(vector(linear + top_up(dv, linear)), true);
        body.set_angvel(vector(angular + top_up(dw, angular)), true);
    }

    /// A vehicle's chassis body's mass and its turret's and gun's bodies'
    /// together, kg (0 for a vehicle with none).
    pub fn vehicle_body_masses(&self, id: VehicleId) -> Option<(f32, f32)> {
        let v = self.vehicles.get(id.0)?.as_ref()?;
        let mass = |h: r::RigidBodyHandle| self.world.bodies.get(h).map_or(0.0, |b| b.mass());
        let others = v.hinge.as_ref().map_or(0.0, |h| {
            mass(h.body) + h.gun.as_ref().map_or(0.0, |g| mass(g.body))
        });
        Some((mass(v.controller.chassis), others))
    }

    /// Shoves a vehicle: `impulse` (kg m/s) applied at world point `at`.
    pub fn push_vehicle(&mut self, id: VehicleId, impulse: Vec3, at: Vec3) {
        self.let_go_vehicle(id);
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return;
        };
        if let Some(body) = self.world.bodies.get_mut(v.controller.chassis) {
            body.apply_impulse_at_point(vector(impulse), vector(at), true);
        }
    }

    /// Shoves a vehicle through its centre of mass: `impulse` (kg m/s),
    /// world space, on its chassis body.
    ///
    /// From the 360 code: a vehicle's physics (car, tank, helicopter and
    /// boat alike, vtable +0x10 0x82181818) hands the push to its first
    /// body (0x8216DCC8), which takes it as a linear impulse with no turn
    /// (0x8262AB60); [`push_vehicle`](Self::push_vehicle) is the same at a
    /// point (+0x14 0x82181858, 0x8216DD38). Its first body is its
    /// chassis ([`crate::vehicle::CHASSIS`]).
    pub fn impulse_vehicle(&mut self, id: VehicleId, impulse: Vec3) {
        self.let_go_vehicle(id);
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return;
        };
        if let Some(body) = self.world.bodies.get_mut(v.controller.chassis) {
            body.apply_impulse(vector(impulse), true);
        }
    }

    /// A vehicle's mass as its physics reports it (`Object.GetMass`), kg:
    /// its bodies' masses together (chassis, turret and gun), or 0 while
    /// any of them does not move (held, [`hold_vehicle`](Self::hold_vehicle)).
    ///
    /// From the 360 code: a vehicle's physics (car, tank, helicopter and
    /// boat alike, vtable +0x60 0x82182418) sums its bodies' masses, each
    /// one over its inverse mass (0x8262C120), and answers 0 at the first
    /// body whose inverse mass is 0.
    /// The world box round vehicle `id`'s chassis body's collision (what
    /// a blast's rigid push sizes it by: the 360 takes the box of the
    /// Havok body it pushes, 0x82170500 in 0x8215CBC8).
    pub fn vehicle_body_box(&self, id: VehicleId) -> Option<(Vec3, Vec3)> {
        let v = self.vehicles.get(id.0)?.as_ref()?;
        let body = self.world.bodies.get(v.controller.chassis)?;
        let mut out: Option<r::Aabb> = None;
        for &h in body.colliders() {
            let Some(c) = self.world.colliders.get(h) else {
                continue;
            };
            let a = c.compute_aabb();
            out = Some(match out {
                Some(o) => rapier3d::geometry::BoundingVolume::merged(&o, &a),
                None => a,
            });
        }
        let a = out?;
        Some((vec3(a.mins), vec3(a.maxs)))
    }

    /// A vehicle's chassis body's own mass, kg: what the 360 sizes a push
    /// on that body by (0x8262C120 of its motion, in 0x8215CBC8).
    pub fn vehicle_chassis_mass(&self, id: VehicleId) -> Option<f32> {
        let v = self.vehicles.get(id.0)?.as_ref()?;
        Some(self.world.bodies.get(v.controller.chassis)?.mass())
    }

    pub fn vehicle_mass(&self, id: VehicleId) -> Option<f32> {
        let v = self.vehicles.get(id.0)?.as_ref()?;
        let hinge = v.hinge.as_ref();
        let bodies = std::iter::once(v.controller.chassis)
            .chain(hinge.map(|h| h.body))
            .chain(hinge.and_then(|h| h.gun.as_ref()).map(|g| g.body));
        let mut sum = 0.0;
        for handle in bodies {
            let body = self.world.bodies.get(handle)?;
            if !body.is_dynamic() || body.mass() <= 0.0 {
                return Some(0.0);
            }
            sum += body.mass();
        }
        Some(sum)
    }

    /// Gives every person's ragdoll the game's bodies and joints
    /// ([`m2_assets::ragdoll`]): [`add_ragdoll_named`](Self::add_ragdoll_named)
    /// builds from them.
    pub fn set_human_ragdoll(&mut self, doll: std::sync::Arc<m2_assets::ragdoll::HumanRagdoll>) {
        self.human_ragdoll = Some(doll);
    }

    /// Lets a person go limp: as [`add_ragdoll`](Self::add_ragdoll), but
    /// with the game's own ragdoll ([`add_asset_ragdoll`](Self::add_asset_ragdoll))
    /// where it is loaded and the skeleton has every one of its bones by
    /// name (`hashes`, the nodes' name hashes); else built from the
    /// skeleton.
    ///
    /// `inverse_bind`, the skeleton's (bind space to each node's), places
    /// the game's ragdoll's bodies on their bones' binds
    /// ([`add_asset_ragdoll`](Self::add_asset_ragdoll)); without it each
    /// body takes its node's frame.
    pub fn add_ragdoll_named(
        &mut self,
        hashes: &[u32],
        parents: &[Option<usize>],
        nodes: &[Mat4],
        inverse_bind: Option<&[Mat4]>,
        velocity: Vec3,
    ) -> RagdollId {
        if let Some(doll) = self.human_ragdoll.clone()
            && let Some(id) =
                self.add_asset_ragdoll(&doll, hashes, parents, nodes, inverse_bind, velocity)
        {
            return id;
        }
        self.add_ragdoll(parents, nodes, velocity)
    }

    /// Lets a person go limp on the game's ragdoll `doll`: a body on each
    /// of its bones' nodes (found by name hash in `hashes`), posed as
    /// `nodes` (world space) has them, with the bone's mass, capsule,
    /// friction and angular damping; joined as its joints say, a limited
    /// hinge or a ragdoll joint with its limits; every body moving at
    /// `velocity`. `None` if the skeleton lacks one of its bones.
    ///
    /// From the 360 code and samples ([`m2_assets::ragdoll`]): the bodies
    /// and joints are the asset's. The joints' pivots and axes are in the
    /// space of the bone that holds them (the pivots sit at its node's
    /// origin; the thighs' and the spine's first axes run along their
    /// bones), and the other bone's side is placed by the two bones' bind
    /// (inferred: Havok sets a joint in both bodies' spaces when it is
    /// built). The limits are put on the joint's axes as twist about the
    /// first axis, cone about the second and plane about the third
    /// ([`m2_assets::ragdoll::JointLimits::Ragdoll`]; inferred: Havok's
    /// ragdoll joint limits a cone and a plane rather than angles about
    /// axes). Inferred too: no linear damping (the record's +0x38 is not
    /// read by the 360's body builder).
    ///
    /// Each body is set on its bone's bind as its node stands: the node's
    /// pose times `inverse_bind` (the skeleton's, bind space to the node's)
    /// times the bone's bind. The bone's shape, centre of mass and joint
    /// pivots and axes are all in that bind frame. For the legs and arms it
    /// is the node's own frame; the spine's bones (pelvis, spine, chest,
    /// head) are bound turned from their nodes, and set on their nodes'
    /// frames their joints were built up to 0.57 m and past 100 degrees
    /// out of place, the body fought itself for good and never lay still
    /// (GurCon005: 108 of 113 dead bodies awake after 540 s). Inferred, not
    /// traced: that the 360 sets the bodies this way (Havok's ragdoll is
    /// mapped to the skeleton through the two binds); from samples, the
    /// binds' frames.
    pub fn add_asset_ragdoll(
        &mut self,
        doll: &m2_assets::ragdoll::HumanRagdoll,
        hashes: &[u32],
        parents: &[Option<usize>],
        nodes: &[Mat4],
        inverse_bind: Option<&[Mat4]>,
        velocity: Vec3,
    ) -> Option<RagdollId> {
        use m2_assets::ragdoll::{BoneShape, JointLimits};
        let n = nodes.len().min(parents.len()).min(hashes.len());
        let node_of: Vec<usize> = doll
            .bones
            .iter()
            .map(|b| hashes[..n].iter().position(|&h| h == b.node_hash))
            .collect::<Option<_>>()?;
        let at: Vec<(Vec3, Quat)> = nodes[..n]
            .iter()
            .map(|m| {
                let (_, q, t) = m.to_scale_rotation_translation();
                (t, q.normalize())
            })
            .collect();
        let groups = r::InteractionGroups::new(
            RAGDOLL,
            r::Group::ALL.difference(RAGDOLL),
            r::InteractionTestMode::And,
        );
        let mut bodies: Vec<Option<r::RigidBodyHandle>> = vec![None; n];
        let mut offsets = vec![Mat4::IDENTITY; n];
        let mut handles = Vec::with_capacity(doll.bones.len());
        for (bone, &node) in doll.bones.iter().zip(&node_of) {
            if let Some(ib) = inverse_bind.and_then(|ib| ib.get(node)) {
                let (_, q, t) =
                    (*ib * Mat4::from_cols_array(&bone.bind)).to_scale_rotation_translation();
                offsets[node] = Mat4::from_rotation_translation(q.normalize(), t);
            }
            let (t, q) = at[node];
            let (_, q, p) = (Mat4::from_rotation_translation(q, t) * offsets[node])
                .to_scale_rotation_translation();
            let q = q.normalize();
            let body = self.world.insert_body(
                r::RigidBodyBuilder::dynamic()
                    .pose(pose(p, q))
                    .linvel(vector(velocity))
                    .angular_damping(RAGDOLL_ANGULAR_DAMPING)
                    .linear_damping(RAGDOLL_LINEAR_DAMPING)
                    .ccd_enabled(true),
            );
            let (place, turn) = bone.shape_place;
            let place = Vec3::from(place);
            let turn = Quat::from_array(turn).normalize();
            let shape = match bone.shape {
                Some(BoneShape::Capsule { radius, a, b }) => {
                    r::ColliderBuilder::capsule_from_endpoints(
                        vector(place + turn * Vec3::from(a)),
                        vector(place + turn * Vec3::from(b)),
                        radius,
                    )
                }
                Some(BoneShape::Box { half_extents: h }) => {
                    r::ColliderBuilder::cuboid(h[0], h[1], h[2]).position(pose(place, turn))
                }
                None => r::ColliderBuilder::ball(0.05).translation(vector(place)),
            };
            insert_collider(
                &mut self.world,
                shape
                    .mass(bone.built_mass())
                    .friction(bone.friction)
                    .collision_groups(groups),
                Some(body),
            );
            bodies[node] = Some(body);
            handles.push(body);
        }
        self.balance_ragdoll(doll, &handles);
        let bind = |b: usize| Mat4::from_cols_array(&doll.bones[b].bind);
        let mut joint_handles = Vec::new();
        for j in &doll.joints {
            // The holding bone (the joint's owner) and the one it holds to.
            let (owner, other) = (j.bone, j.other);
            let pivot = Vec3::from(j.pivot);
            let (first, second) = match j.limits {
                JointLimits::Hinge { axis, .. } => (Vec3::from(axis), Vec3::ZERO),
                JointLimits::Ragdoll { axes, .. } => (Vec3::from(axes[0]), Vec3::from(axes[1])),
            };
            let x = first.normalize_or(Vec3::X);
            let y = (second - x * second.dot(x)).normalize_or(x.any_orthonormal_vector());
            let frame = Quat::from_mat3(&m2_math::glam::Mat3::from_cols(x, y, x.cross(y)));
            // The owner's frame in the other bone's space, as bound.
            let rel = bind(other).inverse() * bind(owner);
            let (_, rel_q, _) = rel.to_scale_rotation_translation();
            let anchor = rel.transform_point3(pivot);
            let rad = |v: f32| v.to_radians();
            let joint = match j.limits {
                JointLimits::Hinge {
                    min, max, limited, ..
                } => {
                    let b = r::GenericJointBuilder::new(r::JointAxesMask::LOCKED_REVOLUTE_AXES);
                    if limited {
                        b.limits(r::JointAxis::AngX, [rad(min), rad(max)])
                    } else {
                        b
                    }
                }
                JointLimits::Ragdoll {
                    twist, cone, plane, ..
                } => r::GenericJointBuilder::new(r::JointAxesMask::LOCKED_SPHERICAL_AXES)
                    .limits(r::JointAxis::AngX, [rad(twist.0), rad(twist.1)])
                    // The cone swings the limb about the joint's second
                    // axis, the plane pair tilts it towards that axis
                    // ([`m2_assets::ragdoll::JointLimits::Ragdoll`]).
                    .limits(r::JointAxis::AngY, [rad(cone.0), rad(cone.1)])
                    .limits(r::JointAxis::AngZ, [rad(plane.0), rad(plane.1)]),
            }
            .local_frame1(pose(anchor, (rel_q * frame).normalize()))
            .local_frame2(pose(pivot, frame))
            .contacts_enabled(false);
            joint_handles.push(self.world.insert_impulse_joint(
                handles[other],
                handles[owner],
                joint,
            ));
        }
        let locals = (0..n)
            .map(|i| match parents[i].filter(|&p| p < n) {
                Some(p) => nodes[p].inverse() * nodes[i],
                None => nodes[i],
            })
            .collect();
        // Nodes with no body above any body (the root) go with the
        // hips' body, as they stood.
        let hips = node_of[doll
            .bones
            .iter()
            .position(|b| b.parent.is_none())
            .unwrap_or(0)];
        let limb = Mat4::from_rotation_translation(at[hips].1, at[hips].0);
        let roots = (0..n)
            .filter(|&i| parents[i].is_none_or(|p| p >= n) && bodies[i].is_none())
            .map(|i| (i, hips, limb.inverse() * nodes[i]))
            .collect();
        self.ragdolls.push(Some(Ragdoll {
            parents: parents[..n].to_vec(),
            locals,
            bodies,
            roots,
            joint_handles,
            age: 0.0,
            debris_touching: Vec::new(),
            powered: None,
            touches: 0,
            // The character's pelvis node; a skeleton without one (the
            // ragdoll asset's own) pivots on the ragdoll's root bone
            // (inferred: the same bone).
            pelvis: hashes[..n]
                .iter()
                .position(|&h| h == crate::death::PELVIS_NODE)
                .or(Some(hips)),
            rests: Vec::new(),
            offsets,
        }));
        Some(RagdollId(self.ragdolls.len() - 1))
    }

    /// Makes the bodies `handles` of ragdoll `doll` as hard to turn as what
    /// hangs from them ([`crate::ragdoll_inertia`]; from the 360 code,
    /// 0x8268B068): each raised about its own axes, their centres and
    /// masses as they were.
    fn balance_ragdoll(
        &mut self,
        doll: &m2_assets::ragdoll::HumanRagdoll,
        handles: &[r::RigidBodyHandle],
    ) {
        let own: Vec<_> = handles
            .iter()
            .map(|h| {
                let b = &mut self.world.bodies[*h];
                b.recompute_mass_properties_from_colliders(&self.world.colliders);
                let m = b.mass_properties().local_mprops;
                (m.local_com, m.mass(), m.reconstruct_inertia_matrix())
            })
            .collect();
        let largest: Vec<f32> = own
            .iter()
            .map(|(_, _, i)| i.x_axis.x.max(i.y_axis.y).max(i.z_axis.z))
            .collect();
        let joints: Vec<(usize, usize)> = doll.joints.iter().map(|j| (j.other, j.bone)).collect();
        let root = doll.bones.iter().position(|b| b.parent.is_none());
        let floors = crate::ragdoll_inertia::balance(&joints, root.unwrap_or(0), &largest);
        for ((&h, (centre, mass, mut i)), floor) in handles.iter().zip(own).zip(floors) {
            let Some(floor) = floor else { continue };
            i.x_axis.x = i.x_axis.x.max(floor);
            i.y_axis.y = i.y_axis.y.max(floor);
            i.z_axis.z = i.z_axis.z.max(floor);
            let shapes: Vec<_> = self.world.bodies[h].colliders().to_vec();
            for c in shapes {
                if let Some(c) = self.world.colliders.get_mut(c) {
                    c.set_mass(0.0);
                }
            }
            let b = &mut self.world.bodies[h];
            b.set_additional_mass_properties(
                r::MassProperties::with_inertia_matrix(centre, mass, i),
                true,
            );
            b.recompute_mass_properties_from_colliders(&self.world.colliders);
        }
    }

    /// How far apart the two ends of ragdoll `id`'s most separated joint
    /// are, metres: each joint's pivot as its first body carries it
    /// against as its second does (0 where every joint holds).
    pub fn ragdoll_joint_gap(&self, id: RagdollId) -> Option<f32> {
        let doll = self.ragdolls.get(id.0)?.as_ref()?;
        let mut worst = 0.0f32;
        for &h in &doll.joint_handles {
            let j = self.world.impulse_joints.get(h)?;
            let at = |b: r::RigidBodyHandle, f: &r::Pose| -> Option<Vec3> {
                let p = self.world.bodies.get(b)?.position();
                Some(
                    vec3(p.translation)
                        + Quat::from_array(p.rotation.to_array()) * vec3(f.translation),
                )
            };
            let a = at(j.body1(), &j.data.local_frame1)?;
            let b = at(j.body2(), &j.data.local_frame2)?;
            worst = worst.max(a.distance(b));
        }
        Some(worst)
    }

    /// The limits of ragdoll `id`'s joints, radians, about each joint's
    /// first, second and third axis (`None` where free), in the order of
    /// the game's joints; empty for a ragdoll built from the skeleton.
    pub fn ragdoll_joint_limits(&self, id: RagdollId) -> Option<Vec<[Option<[f32; 2]>; 3]>> {
        let doll = self.ragdolls.get(id.0)?.as_ref()?;
        Some(
            doll.joint_handles
                .iter()
                .filter_map(|&h| {
                    let j = &self.world.impulse_joints.get(h)?.data;
                    let l = |a| j.limits(a).map(|l| [l.min, l.max]);
                    Some([
                        l(r::JointAxis::AngX),
                        l(r::JointAxis::AngY),
                        l(r::JointAxis::AngZ),
                    ])
                })
                .collect(),
        )
    }

    /// The masses of ragdoll `id`'s bodies, kg, by the nodes they sit on;
    /// `None` once removed.
    pub fn ragdoll_masses(&self, id: RagdollId) -> Option<Vec<(usize, f32)>> {
        let doll = self.ragdolls.get(id.0)?.as_ref()?;
        Some(
            doll.bodies
                .iter()
                .enumerate()
                .filter_map(|(i, h)| Some((i, self.world.bodies.get((*h)?)?.mass())))
                .collect(),
        )
    }

    /// Lets a skeleton go limp: `parents` and `nodes` (world space, as
    /// posed when it went) give its bones, and every limb starts moving at
    /// `velocity`. Limbs are capsules along bones from
    /// [`RAGDOLL_BONE`]`.0` to `.1` long, joined by ball joints at the
    /// bones' ends; a bone splitting in several (hips, chest) is a ball.
    pub fn add_ragdoll(
        &mut self,
        parents: &[Option<usize>],
        nodes: &[Mat4],
        velocity: Vec3,
    ) -> RagdollId {
        let n = nodes.len().min(parents.len());
        let (lo, hi) = RAGDOLL_BONE;
        let at: Vec<(Vec3, Quat)> = nodes[..n]
            .iter()
            .map(|m| {
                let (_, q, t) = m.to_scale_rotation_translation();
                (t, q.normalize())
            })
            .collect();
        let bone = |a: usize, b: usize| {
            let d = at[a].0.distance(at[b].0);
            (lo..=hi).contains(&d)
        };
        let mut kids: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (c, parent) in parents[..n].iter().enumerate() {
            if let Some(p) = parent.filter(|&p| p < n && bone(p, c)) {
                kids[p].push(c);
            }
        }
        let groups = r::InteractionGroups::new(
            RAGDOLL,
            r::Group::ALL.difference(RAGDOLL),
            r::InteractionTestMode::And,
        );
        let mut bodies: Vec<Option<r::RigidBodyHandle>> = vec![None; n];
        // Parents come before their children.
        for i in 0..n {
            let Some(parent) = parents[i].filter(|&p| p < n) else {
                continue;
            };
            let limb = !kids[i].is_empty() || (bodies[parent].is_some() && bone(parent, i));
            if !limb {
                continue;
            }
            let (p, q) = at[i];
            let local = |c: usize| q.inverse() * (at[c].0 - p);
            let shape = match kids[i].as_slice() {
                [c] => {
                    let end = local(*c);
                    let radius = (0.03 + end.length() * 0.12).min(0.09);
                    r::ColliderBuilder::capsule_from_endpoints(
                        vector(end * (radius / end.length())),
                        vector(end * (1.0 - radius / end.length()).max(0.0)),
                        radius,
                    )
                }
                [] => r::ColliderBuilder::ball(0.06),
                many => {
                    let mid = many.iter().map(|&c| local(c)).sum::<Vec3>() / many.len() as f32;
                    r::ColliderBuilder::ball(0.11).translation(vector(mid))
                }
            };
            let body = self.world.insert_body(
                r::RigidBodyBuilder::dynamic()
                    .pose(pose(p, q))
                    .linvel(vector(velocity))
                    .linear_damping(0.2)
                    .angular_damping(2.0)
                    .ccd_enabled(true),
            );
            insert_collider(
                &mut self.world,
                shape.density(1000.0).friction(0.9).collision_groups(groups),
                Some(body),
            );
            bodies[i] = Some(body);
            // Joined to the nearest ancestor with a limb; or, when none
            // has one, to the nearest limb made so far. (The spine and
            // the hips both hang from a root bone without a limb: joined
            // only to ancestors, the upper body flew off on its own.)
            let mut up = Some(parent);
            let mut on = None;
            while let Some(a) = up {
                if bodies[a].is_some() {
                    on = Some(a);
                    break;
                }
                up = parents[a].filter(|&p| p < n);
            }
            let on = on.or_else(|| {
                (0..i)
                    .filter(|&k| bodies[k].is_some())
                    .min_by(|&a, &b| at[a].0.distance(p).total_cmp(&at[b].0.distance(p)))
            });
            if let Some((a, other)) = on.and_then(|a| Some((a, bodies[a]?))) {
                let anchor = at[a].1.inverse() * (p - at[a].0);
                self.world.insert_impulse_joint(
                    other,
                    body,
                    r::SphericalJointBuilder::new()
                        .local_anchor1(vector(anchor))
                        .local_anchor2(vector(Vec3::ZERO))
                        .contacts_enabled(false),
                );
            }
        }
        let locals = (0..n)
            .map(|i| match parents[i].filter(|&p| p < n) {
                Some(p) => nodes[p].inverse() * nodes[i],
                None => nodes[i],
            })
            .collect();
        // Roots have no limb of their own (nor whatever hangs from them
        // without one): they go with the first limb, as they stood.
        let first = (0..n).find(|&i| bodies[i].is_some());
        let roots = first
            .map(|k| {
                let limb = Mat4::from_rotation_translation(at[k].1, at[k].0);
                (0..n)
                    .filter(|&i| parents[i].is_none_or(|p| p >= n) && bodies[i].is_none())
                    .map(|i| (i, k, limb.inverse() * nodes[i]))
                    .collect()
            })
            .unwrap_or_default();
        self.ragdolls.push(Some(Ragdoll {
            parents: parents[..n].to_vec(),
            locals,
            bodies,
            roots,
            joint_handles: Vec::new(),
            age: 0.0,
            debris_touching: Vec::new(),
            powered: None,
            touches: 0,
            pelvis: None,
            rests: Vec::new(),
            offsets: Vec::new(),
        }));
        RagdollId(self.ragdolls.len() - 1)
    }

    /// A ragdoll's node matrices, world space; `None` once removed.
    pub fn ragdoll_nodes(&self, id: RagdollId) -> Option<Vec<Mat4>> {
        let doll = self.ragdolls.get(id.0)?.as_ref()?;
        let limb = |i: usize| {
            let b = doll.bodies[i].and_then(|h| self.world.bodies.get(h))?;
            let p = b.position();
            let body = Mat4::from_rotation_translation(
                Quat::from_array(p.rotation.to_array()),
                vec3(p.translation),
            );
            Some(match doll.offsets.get(i) {
                Some(o) => body * o.inverse(),
                None => body,
            })
        };
        let mut out: Vec<Mat4> = Vec::with_capacity(doll.locals.len());
        for i in 0..doll.locals.len() {
            let m = match (limb(i), doll.parents[i]) {
                (Some(m), _) => m,
                (None, Some(p)) if p < i => out[p] * doll.locals[i],
                _ => match doll.roots.iter().find(|r| r.0 == i) {
                    Some(&(_, k, rel)) => limb(k).map_or(doll.locals[i], |m| m * rel),
                    None => doll.locals[i],
                },
            };
            out.push(m);
        }
        Some(out)
    }

    /// Whether any limb of ragdoll `id` touches something not of itself
    /// this step (the 360's limp body counts its contacts each update,
    /// 0x82190470); `None` once removed.
    pub fn ragdoll_touching(&self, id: RagdollId) -> Option<bool> {
        let doll = self.ragdolls.get(id.0)?.as_ref()?;
        let own: Vec<r::ColliderHandle> = doll
            .bodies
            .iter()
            .flatten()
            .filter_map(|h| self.world.bodies.get(*h))
            .flat_map(|b| b.colliders().iter().copied())
            .collect();
        Some(own.iter().any(|&c| {
            self.world.narrow_phase.contact_pairs_with(c).any(|p| {
                let other = if p.collider1 == c {
                    p.collider2
                } else {
                    p.collider1
                };
                p.has_any_active_contact() && !own.contains(&other)
            })
        }))
    }

    /// Where ragdoll `id`'s first limb (its root's) is and how fast it
    /// goes, m and m/s; `None` once removed.
    pub fn ragdoll_root(&self, id: RagdollId) -> Option<(Vec3, Vec3)> {
        let doll = self.ragdolls.get(id.0)?.as_ref()?;
        let b = doll
            .bodies
            .iter()
            .flatten()
            .find_map(|h| self.world.bodies.get(*h))?;
        Some((vec3(b.translation()), vec3(b.linvel())))
    }

    /// The speed of a ragdoll's fastest limb, m/s; `None` once removed.
    pub fn ragdoll_speed(&self, id: RagdollId) -> Option<f32> {
        let doll = self.ragdolls.get(id.0)?.as_ref()?;
        Some(
            doll.bodies
                .iter()
                .flatten()
                .filter_map(|h| self.world.bodies.get(*h))
                .map(|b| vec3(b.linvel()).length())
                .fold(0.0, f32::max),
        )
    }

    /// Each limb's speed, m/s, and whether it touches anything (for
    /// tracing what keeps a limp body from lying still).
    /// What each touches: `v` a vehicle, `s` another limb of the same
    /// body, `g` anything else (the ground, a wall), empty nothing.
    pub fn ragdoll_limb_speeds(&self, id: RagdollId) -> Vec<(usize, f32, String)> {
        let Some(doll) = self.ragdolls.get(id.0).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let chassis: Vec<_> = self
            .vehicles
            .iter()
            .flatten()
            .map(|v| v.controller.chassis)
            .collect();
        let own: Vec<_> = doll.bodies.iter().flatten().copied().collect();
        doll.bodies
            .iter()
            .enumerate()
            .filter_map(|(k, h)| {
                let b = self.world.bodies.get((*h)?)?;
                let mut what = String::new();
                for &c in b.colliders() {
                    for p in self.world.narrow_phase.contact_pairs_with(c) {
                        if !p.has_any_active_contact() {
                            continue;
                        }
                        let other = if p.collider1 == c {
                            p.collider2
                        } else {
                            p.collider1
                        };
                        let parent = self.world.colliders.get(other).and_then(|o| o.parent());
                        let tag = match parent {
                            Some(q) if chassis.contains(&q) => 'v',
                            Some(q) if own.contains(&q) => 's',
                            _ => 'g',
                        };
                        if !what.contains(tag) {
                            what.push(tag);
                        }
                    }
                }
                Some((k, vec3(b.linvel()).length(), what))
            })
            .collect()
    }

    /// What each limb of ragdoll `id` touches, by kind, for tracing what
    /// keeps a limp body moving: `v` a vehicle's body, `o` another limb of
    /// its own, `g` the ground (a terrain cell), `w` other fixed collision
    /// (a building, a fixed prop), `d` a loose body (debris, a prop body,
    /// goods, a pickup lying loose), `r` another ragdoll, `?` anything
    /// else. Each limb's index, speed (m/s) and tags.
    pub fn ragdoll_limb_contacts(&self, id: RagdollId) -> Vec<(usize, f32, String)> {
        let Some(doll) = self.ragdolls.get(id.0).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let chassis: Vec<_> = self
            .vehicles
            .iter()
            .flatten()
            .map(|v| v.controller.chassis)
            .collect();
        let own: Vec<_> = doll.bodies.iter().flatten().copied().collect();
        let loose: Vec<_> = self.debris.iter().flatten().copied().collect();
        let dolls: Vec<_> = self
            .ragdolls
            .iter()
            .flatten()
            .flat_map(|d| d.bodies.iter().flatten().copied())
            .collect();
        doll.bodies
            .iter()
            .enumerate()
            .filter_map(|(k, h)| {
                let b = self.world.bodies.get((*h)?)?;
                let mut what = String::new();
                for &c in b.colliders() {
                    for p in self.world.narrow_phase.contact_pairs_with(c) {
                        if !p.has_any_active_contact() {
                            continue;
                        }
                        let other = if p.collider1 == c {
                            p.collider2
                        } else {
                            p.collider1
                        };
                        let parent = self.world.colliders.get(other).and_then(|o| o.parent());
                        let tag = match (parent, self.keys.get(&other)) {
                            (Some(q), _) if chassis.contains(&q) => 'v',
                            (Some(q), _) if own.contains(&q) => 'o',
                            (Some(q), _) if loose.contains(&q) => 'd',
                            (Some(q), _) if dolls.contains(&q) => 'r',
                            (_, Some(StaticKey::Cell(_))) => 'g',
                            (_, Some(_)) => 'w',
                            _ => '?',
                        };
                        if !what.contains(tag) {
                            what.push(tag);
                        }
                    }
                }
                Some((k, vec3(b.linvel()).length(), what))
            })
            .collect()
    }

    /// Shoves every limb of a ragdoll by `velocity` (m/s).
    pub fn push_ragdoll(&mut self, id: RagdollId, velocity: Vec3) {
        let Some(doll) = self.ragdolls.get(id.0).and_then(Option::as_ref) else {
            return;
        };
        for h in doll.bodies.iter().flatten() {
            if let Some(b) = self.world.bodies.get_mut(*h) {
                b.set_linvel(b.linvel() + vector(velocity), true);
            }
        }
    }

    pub fn remove_ragdoll(&mut self, id: RagdollId) {
        let Some(doll) = self.ragdolls.get_mut(id.0).and_then(Option::take) else {
            return;
        };
        for h in doll.bodies.into_iter().flatten() {
            self.world.remove_body(h);
        }
    }

    /// The world's fixed triangles within the box `lo`..`hi`, world space,
    /// with their part's key: at most `per_part` from each part (a decal's
    /// gathering, the 360's `Decal_ClipToPart` 0x821E4F40, 500 a part).
    /// Triangle meshes only, and those inside compounds; other shapes
    /// give none.
    pub fn static_triangles(
        &self,
        lo: Vec3,
        hi: Vec3,
        per_part: usize,
    ) -> Vec<(StaticKey, [Vec3; 3])> {
        use rapier3d::parry::bounding_volume::{Aabb, BoundingVolume};
        let world_box = Aabb::new(vector(lo), vector(hi));
        let mut out = Vec::new();
        for (&key, &h) in &self.statics {
            let Some(c) = self.world.colliders.get(h) else {
                continue;
            };
            if !c.compute_aabb().intersects(&world_box) {
                continue;
            }
            let pos = *c.position();
            let mut parts: Vec<(r::Pose, &rapier3d::parry::shape::TriMesh)> = Vec::new();
            if let Some(tm) = c.shape().as_trimesh() {
                parts.push((pos, tm));
            } else if let Some(compound) = c.shape().as_compound() {
                for (local, shape) in compound.shapes() {
                    if let Some(tm) = shape.as_trimesh() {
                        parts.push((pos * *local, tm));
                    }
                }
            }
            for (at, tm) in parts {
                let local = world_box.transform_by(&at.inverse());
                for i in tm.bvh().intersect_aabb(&local).take(per_part) {
                    let t = tm.triangle(i);
                    let p = |v: r::Vector| vec3(at.transform_point(v));
                    out.push((key, [p(t.a), p(t.b), p(t.c)]));
                }
            }
        }
        out
    }

    /// The first static surface along a ray: (distance, normal).
    pub fn cast_ray(&self, origin: Vec3, direction: Vec3, max: f32) -> Option<(f32, Vec3)> {
        self.cast_ray_keyed(origin, direction, max)
            .map(|(d, n, _)| (d, n))
    }

    /// Where a ray from `from` to `to` first meets something, as the
    /// chase camera's clearance sees ([`crate::camera_clear`]): what a
    /// path search's queries see, leaves included (the 360's camera query
    /// sets no layer mask, 0x82168828; inferred to see everything).
    pub fn strike_camera(&self, from: Vec3, to: Vec3) -> Option<Vec3> {
        let span = to - from;
        let length = span.length();
        if length < 1e-4 {
            return None;
        }
        let ray = r::Ray::new(vector(from), vector(span / length));
        self.world
            .query_pipeline_with_filter(paths())
            .cast_ray(&ray, length, true)
            .map(|(_, t)| from + span * (t / length))
    }

    /// [`strike_camera`](Self::strike_camera) that passes through vehicle
    /// `skip`: a vehicle camera's clearance, which skips the one it
    /// follows (0x824BC938).
    pub fn strike_camera_past(&self, from: Vec3, to: Vec3, skip: VehicleId) -> Option<Vec3> {
        let span = to - from;
        let length = span.length();
        if length < 1e-4 {
            return None;
        }
        let own = self.vehicle_bodies(skip);
        let not_own =
            |_: r::ColliderHandle, c: &r::Collider| c.parent().is_none_or(|b| !own.contains(&b));
        let ray = r::Ray::new(vector(from), vector(span / length));
        self.world
            .query_pipeline_with_filter(paths().predicate(&not_own))
            .cast_ray(&ray, length, true)
            .map(|(_, t)| from + span * (t / length))
    }

    /// The share (0..1) of the line `from` to `to` at which it first meets
    /// vehicle `id`'s own bodies: its camera's body distance
    /// ([`crate::camera_clear::body_distance`]).
    pub fn strike_vehicle(&self, from: Vec3, to: Vec3, id: VehicleId) -> Option<f32> {
        let own = self.vehicle_bodies(id);
        let is_own =
            |_: r::ColliderHandle, c: &r::Collider| c.parent().is_some_and(|b| own.contains(&b));
        let ray = r::Ray::new(vector(from), vector(to - from));
        self.world
            .query_pipeline_with_filter(r::QueryFilter::default().predicate(&is_own))
            .cast_ray(&ray, 1.0, true)
            .map(|(_, t)| t)
    }

    /// Vehicle `id`'s chassis body's centre of mass, world.
    pub fn vehicle_centre(&self, id: VehicleId) -> Option<Vec3> {
        let v = self.vehicles.get(id.0)?.as_ref()?;
        Some(vec3(
            self.world
                .bodies
                .get(v.controller.chassis)?
                .center_of_mass(),
        ))
    }

    /// [`cast_ray`](Self::cast_ray) that passes through vehicle `skip`:
    /// shots from its own gun. All of it: its hull, and a tank's turret
    /// and gun where they are bodies of their own ([`TurretHinge`]), which
    /// a shell leaving the muzzle would otherwise meet at once and burst
    /// in its own barrel.
    pub fn cast_ray_past(
        &self,
        origin: Vec3,
        direction: Vec3,
        max: f32,
        skip: VehicleId,
    ) -> Option<(f32, Vec3)> {
        let ray = r::Ray::new(vector(origin), vector(direction.normalize_or_zero()));
        let own = self.vehicle_bodies(skip);
        let not_own =
            |_: r::ColliderHandle, c: &r::Collider| c.parent().is_none_or(|b| !own.contains(&b));
        self.world
            .query_pipeline_with_filter(solid().predicate(&not_own))
            .cast_ray_and_get_normal(&ray, max, true)
            .map(|(_, hit)| (hit.time_of_impact, vec3(hit.normal)))
    }

    /// Whether a person's capsule swept from feet at `from` to feet at
    /// `to` meets anything solid but vehicle `skip`'s own bodies (if
    /// any; `from` = `to` asks what it meets where it stands). The
    /// capsule is `radius` round and spans `lo` to `hi` over the feet
    /// (0x8229AC90 sweeps 0.4 m round, 0.6 to 1.8 m up, through
    /// 0x82166A38). Touching where it starts counts.
    pub fn capsule_blocked_past(
        &self,
        from: Vec3,
        to: Vec3,
        radius: f32,
        span: (f32, f32),
        skip: Option<VehicleId>,
    ) -> bool {
        self.capsule_sweep(from, to, radius, span, skip).is_some()
    }

    /// [`capsule_blocked_past`](Self::capsule_blocked_past) with what it
    /// meets first: how far along the way, 0 to 1, and which vehicle it
    /// is, if one.
    pub fn capsule_sweep(
        &self,
        from: Vec3,
        to: Vec3,
        radius: f32,
        (lo, hi): (f32, f32),
        skip: Option<VehicleId>,
    ) -> Option<(f32, Option<VehicleId>)> {
        let half = ((hi - lo) * 0.5 - radius).max(0.0);
        let up = Vec3::Y * ((lo + hi) * 0.5);
        let d = to - from;
        let len = d.length();
        let shape = r::Capsule::new_y(half, radius);
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: len.max(1e-3),
            stop_at_penetration: true,
            ..Default::default()
        };
        let own = skip.map(|v| self.vehicle_bodies(v)).unwrap_or_default();
        let not_own =
            |_: r::ColliderHandle, c: &r::Collider| c.parent().is_none_or(|b| !own.contains(&b));
        let way = if len > 1e-4 { d / len } else { Vec3::Y };
        let (handle, hit) = self.world.cast_shape(
            &pose(from + up, Quat::IDENTITY),
            vector(way),
            &shape,
            options,
            solid().predicate(&not_own),
        )?;
        let body = self.world.colliders.get(handle).and_then(|c| c.parent());
        let vehicle = body.and_then(|b| {
            (0..self.vehicles.len())
                .map(VehicleId)
                .find(|&v| self.vehicle_bodies(v).contains(&b))
        });
        Some((hit.time_of_impact / options.max_time_of_impact, vehicle))
    }

    /// [`cast_ray`](Self::cast_ray) that meets only what stands fixed:
    /// the terrain, buildings and placed objects, not a vehicle, a person,
    /// debris or a crate. To read the ground under something that stands
    /// on it (q680: from above, a truck's ground ray met its own bed and
    /// crates, 2 m up, and it was moved 2 m into the ground).
    pub fn cast_ray_fixed(&self, origin: Vec3, direction: Vec3, max: f32) -> Option<(f32, Vec3)> {
        let ray = r::Ray::new(vector(origin), vector(direction.normalize_or_zero()));
        let fixed = |_: r::ColliderHandle, c: &r::Collider| {
            c.parent()
                .is_none_or(|b| self.world.bodies.get(b).is_some_and(|b| b.is_fixed()))
        };
        self.world
            .query_pipeline_with_filter(solid().predicate(&fixed))
            .cast_ray_and_get_normal(&ray, max, true)
            .map(|(_, hit)| (hit.time_of_impact, vec3(hit.normal)))
    }

    /// The terrain's height at `x`, `z`, whatever stands on it or lies
    /// under it (the 360's ground query by x and z alone, 0x82194E20):
    /// the highest of its cells there. `None` where none is loaded.
    pub fn terrain_height(&self, x: f32, z: f32) -> Option<f32> {
        let top = crate::seats::WORLD_HEIGHT;
        let ray = r::Ray::new(vector(Vec3::new(x, top, z)), vector(Vec3::NEG_Y));
        let cell = |h: r::ColliderHandle, _: &r::Collider| {
            matches!(self.keys.get(&h), Some(StaticKey::Cell(_)))
        };
        self.world
            .query_pipeline_with_filter(solid().predicate(&cell))
            .cast_ray(&ray, top * 2.0, true)
            .map(|(_, t)| top - t)
    }

    /// The bodies vehicle `id` is made of: its chassis, and its turret's
    /// and gun's where they hinge on it as bodies of their own.
    fn vehicle_bodies(&self, id: VehicleId) -> Vec<r::RigidBodyHandle> {
        let Some(v) = self.vehicles.get(id.0).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let mut out = vec![v.controller.chassis];
        if let Some(h) = &v.hinge {
            out.push(h.body);
            out.extend(h.gun.as_ref().map(|g| g.body));
        }
        // What hangs from it on a cable ([`Self::hung_from`]): a
        // helicopter's ground under it is the ground, not its crate.
        out.extend(self.hung_from(v.controller.chassis));
        out
    }

    /// Whether the 360's landing clearance shape at `origin`, swept
    /// `down` metres straight down, meets anything solid, passing through
    /// vehicle `skip`.
    ///
    /// From the 360 code (Round 4 of the landing-filter trace): 0x822CE820
    /// builds the shape with 0x825FB498, a cylinder whose axis runs from
    /// the start to 0.1 m (0x820BB468) above it, of `radius`, with a skin
    /// of 0.05 (0x82B43174). It places the shape at the start with no turn
    /// and casts it straight down (0x82166760 -> 0x821681F8). The cast's
    /// filter is the drop-zone layer mask 0x502DBF6E, the same one as the
    /// search's rays: solid shapes count, and non-solid ones (layers 4, 7,
    /// 14, 17) don't. That matches the port's solid bodies.
    ///
    /// Inferred: that the terrain is on a layer the mask sees (layer 0 or
    /// another of its layers; the terrain's layer is not traced). So the
    /// terrain counts here, as it does for the rays.
    pub fn disc_meets_below(
        &self,
        origin: Vec3,
        down: f32,
        radius: f32,
        skip: Option<VehicleId>,
    ) -> bool {
        self.disc_meets_below_except(origin, down, radius, skip, &|_| false)
            .is_some()
    }

    /// [`disc_meets_below`](Self::disc_meets_below), passing through the
    /// static objects `leave_out` names too (the trees a landing spot's
    /// upper clearance check leaves out): what it meets, by its static key
    /// (`None` for a body that has none: a vehicle, a prop, debris).
    pub fn disc_meets_below_except(
        &self,
        origin: Vec3,
        down: f32,
        radius: f32,
        skip: Option<VehicleId>,
        leave_out: &dyn Fn(StaticKey) -> bool,
    ) -> Option<Option<StaticKey>> {
        if down <= 0.0 {
            return None;
        }
        // 0.1 m tall from the start up, with its 0.05 skin.
        let disc = r::RoundCylinder {
            inner_shape: r::Cylinder::new(LANDING_DISC_HEIGHT * 0.5, radius.max(1e-3)),
            border_radius: LANDING_DISC_SKIN,
        };
        let skip_body = skip
            .and_then(|v| self.vehicles.get(v.0))
            .and_then(Option::as_ref)
            .map(|v| v.controller.chassis);
        // Nor what hangs from it on a cable ([`Self::hung_from`]).
        let hung = skip_body.map_or_else(Vec::new, |b| self.hung_from(b));
        let keep = |h: r::ColliderHandle, c: &r::Collider| {
            c.parent().is_none_or(|p| !hung.contains(&p))
                && match self.keys.get(&h) {
                    Some(&k) => !leave_out(k),
                    None => true,
                }
        };
        let mut filter = solid().predicate(&keep);
        if let Some(b) = skip_body {
            filter = filter.exclude_rigid_body(b);
        }
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: down,
            stop_at_penetration: true,
            ..Default::default()
        };
        let centre = origin + Vec3::Y * (LANDING_DISC_HEIGHT * 0.5);
        self.world
            .cast_shape(
                &pose(centre, Quat::IDENTITY),
                vector(Vec3::NEG_Y),
                &disc,
                options,
                filter,
            )
            .map(|(h, _)| self.keys.get(&h).copied())
    }

    /// How far a ball of `radius` metres goes from `origin` along
    /// `direction` before it touches something solid, within `max`
    /// metres, passing through vehicle `skip`: how near a camera may come
    /// to a wall, a pillar or a door before its near plane cuts into it,
    /// which a thin ray misses at a slant. What the ball starts touching
    /// and moves away from doesn't stop it.
    pub fn cast_sphere(
        &self,
        origin: Vec3,
        direction: Vec3,
        max: f32,
        radius: f32,
        skip: Option<VehicleId>,
    ) -> Option<f32> {
        // All of the vehicle: its turret's and gun's bodies too (a light
        // tank's camera turns about a point inside its turret: the
        // M551's is 0.4 m over the ring, playtest 2026-11-14's camera
        // inside the cheat's tank).
        let own = self.bodies_of(skip);
        let keep =
            |_: r::ColliderHandle, c: &r::Collider| c.parent().is_none_or(|p| !own.contains(&p));
        let filter = solid().predicate(&keep);
        let ball = r::Ball::new(radius.max(1e-3));
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: max,
            stop_at_penetration: false,
            ..Default::default()
        };
        self.world
            .cast_shape(
                &pose(origin, Quat::IDENTITY),
                vector(direction.normalize_or_zero()),
                &ball,
                options,
                filter,
            )
            .map(|(_, hit)| hit.time_of_impact)
    }

    /// How far, of `max` metres along `direction`, a box of half
    /// extents `half` turned `turn` goes from `origin` before it meets
    /// something solid but the terrain, passing through vehicle `skip`:
    /// an AI pilot's sweeps. The 360's are Havok shape casts while it
    /// finds the ground with rays and keeps its pilots over it by them
    /// (`MinAltitude`); that its casts meet no terrain is inferred (a run's
    /// box swept at the target on the ground would always meet it).
    pub fn cast_box(
        &self,
        origin: Vec3,
        turn: Quat,
        half: Vec3,
        direction: Vec3,
        max: f32,
        skip: Option<VehicleId>,
    ) -> Option<f32> {
        self.box_cast(origin, turn, half, direction, max, skip)
            .map(|(t, _)| t)
    }

    /// [`cast_box`](Self::cast_box) with what it met, for a log line.
    pub fn cast_box_met(
        &self,
        origin: Vec3,
        turn: Quat,
        half: Vec3,
        direction: Vec3,
        max: f32,
        skip: Option<VehicleId>,
    ) -> Option<String> {
        self.box_cast(origin, turn, half, direction, max, skip)
            .map(|(_, h)| self.met(h))
    }

    fn box_cast(
        &self,
        origin: Vec3,
        turn: Quat,
        half: Vec3,
        direction: Vec3,
        max: f32,
        skip: Option<VehicleId>,
    ) -> Option<(f32, r::ColliderHandle)> {
        let cube = r::Cuboid::new(vector(half.max(Vec3::splat(1e-3))));
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: max,
            stop_at_penetration: false,
            ..Default::default()
        };
        self.skipping(skip, false, |filter| {
            self.world.cast_shape(
                &pose(origin, turn),
                vector(direction.normalize_or_zero()),
                &cube,
                options,
                filter,
            )
        })
        .map(|(h, hit)| (hit.time_of_impact, h))
    }

    /// [`cast_box`](Self::cast_box) as an AI pilot sweeps its way: on the
    /// path layers, the terrain included, passing through vehicle `skip`
    /// and what hangs from it on a cable.
    ///
    /// From the 360 code: the pilot's sweep (0x822D3CB0, from
    /// 0x822D43A8) casts its box with the layer mask 0x6008651E, the path
    /// search's own ([`collision_layers::PATH_MASK`], whose ground rays
    /// meet the terrain, 0x822E4358), leaving out the helicopter and the
    /// object it carries (the mind's +0xBC: 0x82166958 with both on its
    /// ignore list). Before, the port's pilots swept past the terrain
    /// (inferred then, for attack runs); a careless delivery, which aims
    /// at its point's height, then flew its load into the ground on the
    /// way (VzaCon001).
    pub fn cast_box_pilot(
        &self,
        origin: Vec3,
        turn: Quat,
        half: Vec3,
        direction: Vec3,
        max: f32,
        skip: Option<VehicleId>,
    ) -> Option<f32> {
        self.pilot_sweep(origin, turn, half, direction, max, skip)
            .hit
            .map(|(t, _)| t)
    }

    /// Whether a pilot's sweep box ([`cast_box_pilot`](Self::cast_box_pilot))
    /// starts in the ground: a terrain cell, passing vehicle `skip`'s bodies.
    pub fn pilot_box_in_ground(
        &self,
        origin: Vec3,
        turn: Quat,
        half: Vec3,
        skip: Option<VehicleId>,
    ) -> bool {
        let cube = r::Cuboid::new(vector(half.max(Vec3::splat(1e-3))));
        self.skipping_past(skip, true, &[], |filter| {
            self.world
                .intersect_shape(pose(origin, turn), &cube, filter)
                .any(|(h, _)| matches!(self.keys.get(&h), Some(StaticKey::Cell(_))))
        })
    }

    /// [`cast_box_pilot`](Self::cast_box_pilot) with what it met, for
    /// reading a pilot that will not go on (a log line): a static's key,
    /// a vehicle's id, or the kind of body.
    pub fn cast_box_pilot_met(
        &self,
        origin: Vec3,
        turn: Quat,
        half: Vec3,
        direction: Vec3,
        max: f32,
        skip: Option<VehicleId>,
    ) -> Option<(f32, String)> {
        let (t, h) = self
            .pilot_sweep(origin, turn, half, direction, max, skip)
            .hit?;
        Some((t, self.met(h)))
    }

    /// What a cast met, for a log line: a static's key, a vehicle's id, or
    /// the kind of body.
    fn met(&self, h: r::ColliderHandle) -> String {
        if let Some(k) = self.keys.get(&h) {
            return format!("{k:?}");
        }
        let body = self.world.colliders.get(h).and_then(|c| c.parent());
        match body {
            Some(b) => match self
                .vehicles
                .iter()
                .position(|v| v.as_ref().is_some_and(|v| v.controller.chassis == b))
            {
                Some(i) => format!("vehicle {i}"),
                None if self.debris.iter().flatten().any(|&d| d == b) => "debris".into(),
                None => "a body".into(),
            },
            None => "a collider".into(),
        }
    }

    fn pilot_sweep(
        &self,
        origin: Vec3,
        turn: Quat,
        half: Vec3,
        direction: Vec3,
        max: f32,
        skip: Option<VehicleId>,
    ) -> PilotSweep {
        let cube = r::Cuboid::new(vector(half.max(Vec3::splat(1e-3))));
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: max,
            stop_at_penetration: false,
            ..Default::default()
        };
        // What the box starts inside stops it at 0 m when its way leads
        // further in, and not at all when it leads out or along: from the
        // 360 code, the convex shapes' linear cast (0x8261CEA8, registered
        // by 0x8260A0B8 and 0x8261BC18, under 0x822D3CB0's 0x82166E90 and
        // 0x82166BE8), which hands such a start to the cast's own collector
        // at fraction 0. `stop_at_penetration: false` is that rule, part by
        // part. Before, anything the box started inside was left out whole
        // (inferred then, and wrong): a pilot against a building flew at
        // it for good (#1753). That had been done (54fb11c4, 2026-12-13) for
        // VzaCon001's vehicle drop, which stalled among a building's parts
        // with every sweep blocked at 0 m; it has not been flown there again
        // (docs/fidelity/gaps/helicopter-against-a-building.md).
        //
        // A terrain cell is one body for a whole stretch of ground, and a
        // pilot climbs out of ground its box starts in
        // (`HeliPilot::fly_round_to`): the cells it starts in are left out
        // here and swept again from as little higher as clears them
        // (invented, 2026-12-13).
        let cells: Vec<r::ColliderHandle> = self.skipping_past(skip, true, &[], |filter| {
            self.world
                .intersect_shape(pose(origin, turn), &cube, filter)
                .map(|(h, _)| h)
                .filter(|h| matches!(self.keys.get(h), Some(StaticKey::Cell(_))))
                .collect()
        });
        let cast = |from: Vec3, past: &[r::ColliderHandle]| {
            self.skipping_past(skip, true, past, |filter| {
                self.world.cast_shape(
                    &pose(from, turn),
                    vector(direction.normalize_or_zero()),
                    &cube,
                    options,
                    filter,
                )
            })
            .map(|(h, hit)| (hit.time_of_impact, h))
        };
        let hit = cast(origin, &cells);
        if cells.is_empty() {
            return PilotSweep { hit };
        }
        let inside = |up: f32| {
            self.skipping_past(skip, true, &[], |filter| {
                self.world
                    .intersect_shape(pose(origin + Vec3::Y * up, turn), &cube, filter)
                    .any(|(h, _)| cells.contains(&h))
            })
        };
        let (mut lo, mut hi) = (0.0f32, PILOT_SWEEP_RISE);
        if inside(hi) {
            return PilotSweep { hit };
        }
        for _ in 0..12 {
            let mid = (lo + hi) * 0.5;
            if inside(mid) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let raised = cast(origin + Vec3::Y * (hi + 0.01), &[]).filter(|(_, h)| cells.contains(h));
        let hit = match (hit, raised) {
            (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
            (a, b) => a.or(b),
        };
        PilotSweep { hit }
    }

    /// What a path search's sweep met ([`crate::path_search`]): a box of
    /// half extents `half` from `from` to `to`, turned to face along it,
    /// passing through vehicle `skip`'s bodies, meeting no terrain (inferred,
    /// as [`cast_box`](Self::cast_box)'s: a box 0.375 m up would meet every rise).
    pub fn sweep_obstacle(
        &self,
        from: Vec3,
        to: Vec3,
        half: Vec3,
        skip: Option<VehicleId>,
    ) -> Option<crate::path_search::Obstacle> {
        let d = to - from;
        let len = d.length();
        if len < 1e-4 {
            return None;
        }
        let turn = Quat::from_rotation_y(d.x.atan2(d.z));
        let cube = r::Cuboid::new(vector(half.max(Vec3::splat(1e-3))));
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: len,
            stop_at_penetration: false,
            ..Default::default()
        };
        let (start, way) = (pose(from, turn), vector(d / len));
        // Past what the sweep doesn't see of a model (its [`PathSolid`]):
        // the first of what it does, cast again with the rest left out.
        let mut past = Vec::new();
        let mut best: Option<(r::ColliderHandle, f32, Vec3)> = None;
        while let Some((handle, hit)) = self.skipping_past(skip, false, &past, |filter| {
            self.world.cast_shape(&start, way, &cube, options, filter)
        }) {
            if best.is_some_and(|b| b.1 <= hit.time_of_impact) {
                break;
            }
            let Some(PathSolid::Part(part)) = self.path_solid.get(&handle) else {
                best = Some((handle, hit.time_of_impact, vec3(hit.witness1)));
                break;
            };
            past.push(handle);
            let at = self.world.colliders.get(handle)?.position();
            if let Ok(Some(h)) = rapier3d::parry::query::cast_shapes(
                at,
                r::Vector::ZERO,
                &**part,
                &start,
                way,
                &cube,
                options,
            ) && best.is_none_or(|b| h.time_of_impact < b.1)
            {
                best = Some((handle, h.time_of_impact, vec3(*at * h.witness1)));
            }
        }
        let (handle, toi, point) = best?;
        let mut o = self.body_obstacle(handle)?;
        // Where it met it: the point on what it met (the 360 records the
        // contact). Touching only at the very end of the sweep (within 5 cm,
        // the alpha's own margin) is no meeting: a node put where the last
        // sweep met the ground would otherwise always be met again there.
        if toi > len - 0.05 {
            return None;
        }
        o.point = point;
        Some(o)
    }

    /// What a boat's sweep to a point met (0x822A8220): as
    /// [`sweep_obstacle`](Self::sweep_obstacle), meeting the ground too;
    /// the point on it.
    pub fn sweep_afloat(&self, from: Vec3, to: Vec3, half: Vec3, skip: VehicleId) -> Option<Vec3> {
        let d = to - from;
        let len = d.length();
        if len < 1e-4 {
            return None;
        }
        let turn = Quat::from_rotation_y(d.x.atan2(d.z));
        let cube = r::Cuboid::new(vector(half.max(Vec3::splat(1e-3))));
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: len,
            stop_at_penetration: false,
            ..Default::default()
        };
        let (_, hit) = self.skipping(Some(skip), true, |filter| {
            self.world
                .cast_shape(&pose(from, turn), vector(d / len), &cube, options, filter)
        })?;
        Some(from + d / len * hit.time_of_impact)
    }

    /// Runs `f` with what a path search sees: what is solid but vehicle
    /// `skip`'s bodies, the terrain unless `terrain`, a model with nothing
    /// of it in the way ([`PathSolid::Nothing`]), and `past`.
    fn skipping_past<R>(
        &self,
        skip: Option<VehicleId>,
        terrain: bool,
        past: &[r::ColliderHandle],
        f: impl FnOnce(r::QueryFilter<'_>) -> R,
    ) -> R {
        let own = self.bodies_of(skip);
        let keep = |h: r::ColliderHandle, c: &r::Collider| {
            c.parent().is_none_or(|p| !own.contains(&p))
                && (terrain || !matches!(self.keys.get(&h), Some(StaticKey::Cell(_))))
                && !matches!(self.path_solid.get(&h), Some(PathSolid::Nothing))
                && !past.contains(&h)
        };
        f(paths().predicate(&keep))
    }

    /// Whether nothing that keeps a road vehicle from coming out is in the
    /// box from `lo` to `hi` ([`crate::road_population::spawn_box`]): no
    /// moving body but debris (sensors aside), and no static `blocks` says
    /// is a prop. From the 360 code: 0x82153B30 asks its world's
    /// broadphase and goes by each owner's kind (its vtable's +0xE0): a
    /// `_PropPhysics` (0, 0x828280B0, fixed or loose alike), a human (1,
    /// 0x822A2F80), a car (2, 0x82225D30), a tank (3, 0x82799AA0), a
    /// helicopter (4, 0x823B4D18), a jet (8, 0x82225AA8) or a boat (10,
    /// 0x824258B8) keeps it; a `_BuildingPhysics` (6, 0x822F64D8), an
    /// `EffectAiOccluder`'s stand-in box (7), a `Winch` (9) or kind 5 (not
    /// identified) lets it by, and so does what falls outside its switch:
    /// a `_DebrisPhysics` piece (14, 0x8218B648) and the ground (13).
    pub fn box_clear(&self, lo: Vec3, hi: Vec3, blocks: impl Fn(StaticKey) -> bool) -> bool {
        let middle = (lo + hi) * 0.5;
        let cube = r::Cuboid::new(vector(((hi - lo) * 0.5).max(Vec3::splat(1e-3))));
        let debris: Vec<r::RigidBodyHandle> = self.debris.iter().flatten().copied().collect();
        let moves = |h: r::ColliderHandle, c: &r::Collider| match self.keys.get(&h) {
            Some(&k) => blocks(k),
            None => c.parent().is_none_or(|b| !debris.contains(&b)),
        };
        self.world
            .intersect_shape(
                pose(middle, Quat::IDENTITY),
                &cube,
                solid().exclude_sensors().predicate(&moves),
            )
            .next()
            .is_none()
    }

    /// What stands fixed in the box from `lo` to `hi` (0x822ED248's
    /// area): each placed object's or building's bounds as a centre and
    /// radius. Not the terrain.
    pub fn fixed_near(&self, lo: Vec3, hi: Vec3) -> Vec<(Vec3, f32)> {
        let middle = (lo + hi) * 0.5;
        let cube = r::Cuboid::new(vector((hi - lo) * 0.5));
        let mut out = Vec::new();
        for (handle, _) in self.world.intersect_shape(
            pose(middle, Quat::IDENTITY),
            &cube,
            // Not a model's shapes no vehicle meets ([`Ghost`]).
            r::QueryFilter::default().exclude_sensors(),
        ) {
            let fixed = matches!(
                self.keys.get(&handle),
                Some(StaticKey::Object(_) | StaticKey::Member(..) | StaticKey::Entity(_))
            );
            if fixed && let Some(c) = self.world.colliders.get(handle) {
                let b = c.compute_aabb();
                out.push((vec3(b.center()), vec3(b.half_extents()).length()));
            }
        }
        out
    }

    /// The bodies of vehicle `skip`: its chassis, its turret's and its
    /// gun's.
    fn bodies_of(&self, skip: Option<VehicleId>) -> Vec<r::RigidBodyHandle> {
        let Some(v) = skip
            .and_then(|v| self.vehicles.get(v.0))
            .and_then(Option::as_ref)
        else {
            return Vec::new();
        };
        let mut b: Vec<_> = v.bodies().collect();
        // What hangs from it on a cable ([`Self::hung_from`]).
        b.extend(self.hung_from(v.controller.chassis));
        b
    }

    /// Runs `f` with what is solid but vehicle `skip`'s bodies.
    fn skipping<R>(
        &self,
        skip: Option<VehicleId>,
        terrain: bool,
        f: impl FnOnce(r::QueryFilter<'_>) -> R,
    ) -> R {
        let own = self.bodies_of(skip);
        let keep = |h: r::ColliderHandle, c: &r::Collider| {
            c.parent().is_none_or(|p| !own.contains(&p))
                && (terrain || !matches!(self.keys.get(&h), Some(StaticKey::Cell(_))))
        };
        f(solid().predicate(&keep))
    }

    /// Collider `handle` as a path search's obstacle: its id, whether it is
    /// the ground, its box.
    fn body_obstacle(&self, handle: r::ColliderHandle) -> Option<crate::path_search::Obstacle> {
        let c = self.world.colliders.get(handle)?;
        let b = match self.path_solid.get(&handle) {
            Some(PathSolid::Part(part)) => part.compute_local_aabb(),
            _ => c.shape().compute_local_aabb(),
        };
        // A static's whole entity's box ([`CollisionShape::entity_box`]).
        let b = match self.keys.get(&handle).and_then(|k| self.boxes.get(k)) {
            Some(&(lo, hi)) => r::Aabb::new(vector(lo), vector(hi)),
            None => b,
        };
        // A vehicle's: round all its bodies (hull, turret, gun), in its
        // hull's frame, as the 360's entity box is (0x82182E90).
        if let Some((p, b)) = c
            .parent()
            .and_then(|body| self.vehicle_box(body).or_else(|| self.debris_box(body)))
        {
            let (i, g) = handle.into_raw_parts();
            return Some(crate::path_search::Obstacle {
                point: vec3(p.translation),
                id: (u64::from(g) << 32) | u64::from(i),
                ground: false,
                ledge: false,
                pose: (vec3(p.translation), Quat::from_array(p.rotation.to_array())),
                min: vec3(b.mins),
                max: vec3(b.maxs),
            });
        }
        let p = c.position();
        let (i, g) = handle.into_raw_parts();
        Some(crate::path_search::Obstacle {
            point: vec3(p.translation),
            id: (u64::from(g) << 32) | u64::from(i),
            ground: matches!(self.keys.get(&handle), Some(StaticKey::Cell(_))),
            ledge: false,
            pose: (vec3(p.translation), Quat::from_array(p.rotation.to_array())),
            min: vec3(b.mins),
            max: vec3(b.maxs),
        })
    }

    /// The vehicle whose body `body` is: its hull's pose, and the box round
    /// all its bodies' colliders in the hull's frame.
    fn vehicle_box(&self, body: r::RigidBodyHandle) -> Option<(r::Pose, r::Aabb)> {
        let v = (0..self.vehicles.len())
            .map(VehicleId)
            .find(|&v| self.bodies_of(Some(v)).contains(&body))?;
        let chassis = self.vehicles.get(v.0)?.as_ref()?.controller.chassis;
        let pose = *self.world.bodies.get(chassis)?.position();
        let mut out: Option<r::Aabb> = None;
        for b in self.bodies_of(Some(v)) {
            for &h in self.world.bodies.get(b)?.colliders() {
                let c = self.world.colliders.get(h)?;
                let local = pose.inv_mul(c.position());
                let a = c.shape().compute_aabb(&local);
                out = Some(match out {
                    Some(o) => rapier3d::geometry::BoundingVolume::merged(&o, &a),
                    None => a,
                });
            }
        }
        Some((pose, out?))
    }

    /// Whether the line from `from` to `to` is clear of what a path search
    /// sees ([`PATH_MASK`](collision_layers::PATH_MASK)): `CarAttack`'s
    /// check on its line to her (0x822ACB28 sweeps 0x82166958 with that
    /// mask). As [`sweep_obstacle`](Self::sweep_obstacle) sees (leaves and
    /// AI-only shapes, not a chain fence or a loose prop's solid shapes),
    /// and the terrain. A line, where the 360 sweeps a thin box (its
    /// size not ported).
    pub fn path_line_clear(&self, from: Vec3, to: Vec3, skip: Option<VehicleId>) -> bool {
        let d = to - from;
        let len = d.length();
        if len < 1e-4 {
            return true;
        }
        if self
            .sweep_obstacle(from, to, Vec3::splat(0.01), skip)
            .is_some()
        {
            return false;
        }
        let ray = r::Ray::new(vector(from), vector(d / len));
        let cell = |h: r::ColliderHandle, _: &r::Collider| {
            matches!(self.keys.get(&h), Some(StaticKey::Cell(_)))
        };
        self.world
            .query_pipeline_with_filter(solid().predicate(&cell))
            .cast_ray(&ray, len, true)
            .is_none()
    }

    /// Whether an AI gunner's sight line from `from` to `to` is clear
    /// (0x822C95D8's rays, [`SIGHT_MASK`](collision_layers::SIGHT_MASK)):
    /// as [`line_clear`](Self::line_clear), and leaves block it too
    /// ([`CollisionShape::leaves`]).
    pub fn sight_clear(&self, from: Vec3, to: Vec3, skip: Option<VehicleId>) -> bool {
        let d = to - from;
        let len = d.length();
        if len < 1e-4 {
            return true;
        }
        let ray = r::Ray::new(vector(from), vector(d / len));
        let own = self.bodies_of(skip);
        let keep =
            |_: r::ColliderHandle, c: &r::Collider| c.parent().is_none_or(|p| !own.contains(&p));
        self.world
            .query_pipeline_with_filter(paths().predicate(&keep))
            .cast_ray(&ray, len, true)
            .is_none()
    }

    /// What a mind's sight line from `from` to `to` meets first, if
    /// anything: how far along, and what static it is when one. From the 360
    /// code: 0x822E8DF8 asks for a ray by
    /// [`MIND_SIGHT_MASK`](collision_layers::MIND_SIGHT_MASK), which goes
    /// through a chain-link fence and a loose prop's shapes and stops at
    /// walls, leaves and the ground.
    ///
    /// Statics are kept split by what a path search sees ([`PathSolid`]),
    /// which differs from that mask in two layers shapes take: the solid
    /// ones that stand in an AI's way and not in its sight (layer 2) and
    /// the bridges' AI shapes (30) stop this line, and would not the 360's
    /// (`docs/fidelity/gaps/soldiers-sight-lines.md`).
    pub fn mind_sight_hit(&self, from: Vec3, to: Vec3) -> Option<(f32, Option<StaticKey>)> {
        let d = to - from;
        let len = d.length();
        if len < 1e-4 {
            return None;
        }
        let ray = r::Ray::new(vector(from), vector(d / len));
        // As [`sweep_obstacle`](Self::sweep_obstacle): a model seen in part
        // is met by that part, and the rest of the world cast again
        // without it.
        let mut past = Vec::new();
        let mut best: Option<(r::ColliderHandle, f32)> = None;
        while let Some((handle, toi)) = self.skipping_past(None, true, &past, |filter| {
            self.world
                .query_pipeline_with_filter(filter)
                .cast_ray(&ray, len, true)
        }) {
            if best.is_some_and(|b| b.1 <= toi) {
                break;
            }
            let Some(PathSolid::Part(part)) = self.path_solid.get(&handle) else {
                best = Some((handle, toi));
                break;
            };
            past.push(handle);
            if let Some(at) = self.world.colliders.get(handle).map(|c| c.position())
                && let Some(t) = part.cast_ray(at, &ray, len, true)
                && best.is_none_or(|b| t < b.1)
            {
                best = Some((handle, t));
            }
        }
        best.map(|(handle, t)| (t, self.keys.get(&handle).copied()))
    }

    /// Whether the line from `from` to `to` meets nothing solid, passing
    /// through vehicle `skip`'s bodies (its chassis, turret and gun).
    pub fn line_clear(&self, from: Vec3, to: Vec3, skip: Option<VehicleId>) -> bool {
        let d = to - from;
        let len = d.length();
        if len < 1e-4 {
            return true;
        }
        let ray = r::Ray::new(vector(from), vector(d / len));
        self.skipping(skip, true, |filter| {
            self.world
                .query_pipeline_with_filter(filter)
                .cast_ray(&ray, len, true)
                .is_none()
        })
    }

    /// What a path search's obstacle `id` is, when a static (a placed
    /// object, a state layer's prop, a terrain cell).
    pub fn obstacle_key(&self, id: u64) -> Option<StaticKey> {
        self.keys
            .get(&r::ColliderHandle::from_raw_parts(
                id as u32,
                (id >> 32) as u32,
            ))
            .copied()
    }

    /// A path search's obstacle by its id
    /// ([`sweep_obstacle`](Self::sweep_obstacle)).
    pub fn obstacle(&self, id: u64) -> Option<crate::path_search::Obstacle> {
        self.body_obstacle(r::ColliderHandle::from_raw_parts(
            id as u32,
            (id >> 32) as u32,
        ))
    }

    /// The ground under `at` for a path search (0x822E4120: a ray from 2 m
    /// above to 1000 m below): where, and the body whose top it is when not
    /// the terrain.
    pub fn path_ground(&self, at: Vec3, skip: Option<VehicleId>) -> Option<(Vec3, Option<u64>)> {
        let cast = |top: Vec3| {
            let ray = r::Ray::new(vector(top), vector(Vec3::NEG_Y));
            self.skipping_past(skip, true, &[], |filter| {
                self.world
                    .query_pipeline_with_filter(filter)
                    .cast_ray(&ray, 1002.0, true)
            })
            .map(|(handle, toi)| (handle, top - Vec3::Y * toi))
        };
        // 0x822E4120: from 2 m above, then, for a point under the ground,
        // from 502 m above.
        let (handle, hit) = cast(at + Vec3::Y * 2.0).or_else(|| cast(at + Vec3::Y * 502.0))?;
        let body = self
            .body_obstacle(handle)
            .filter(|o| !o.ground)
            .map(|o| o.id);
        Some((hit, body))
    }

    /// The body (not the terrain) a person's search stands in (0x822E46B0:
    /// a ray from 1 m over `at` to 20 m under it, the path layers), by its
    /// entity's box.
    pub fn path_under(
        &self,
        at: Vec3,
        skip: Option<VehicleId>,
    ) -> Option<crate::path_search::Obstacle> {
        let top = at + Vec3::Y;
        let ray = r::Ray::new(vector(top), vector(Vec3::NEG_Y));
        let (handle, _) = self.skipping_past(skip, true, &[], |filter| {
            self.world
                .query_pipeline_with_filter(filter)
                .cast_ray(&ray, 21.0, true)
        })?;
        self.body_obstacle(handle).filter(|o| !o.ground)
    }

    /// The height of what a ray straight down `len` metres from `top`
    /// meets first on the path layers, terrain included (0x822E4358).
    pub fn path_floor(&self, top: Vec3, len: f32, skip: Option<VehicleId>) -> Option<f32> {
        let ray = r::Ray::new(vector(top), vector(Vec3::NEG_Y));
        self.skipping_past(skip, true, &[], |filter| {
            self.world
                .query_pipeline_with_filter(filter)
                .cast_ray(&ray, len, true)
        })
        .map(|(_, toi)| top.y - toi)
    }

    /// The first solid thing along a ray, passing through vehicle `skip`:
    /// its distance, and the vehicle it is if one (what a round hits), by
    /// any of its bodies: hull, turret or gun.
    ///
    /// From the 360 code: a projectile's hit test (0x82296940) takes the
    /// object the struck body is a part of (that body's +0x40) and the
    /// part's number in it (+0x54), and posts its damage to that object. A
    /// turret's body is a part of its vehicle's: 0x82273F90 finds both
    /// bodies it hinges by node in the one object (0x82182708).
    ///
    /// `skip` is passed whole too, as [`cast_ray_past`](Self::cast_ray_past)
    /// does. From the 360 code: a ray's filter (0x821642E8) leaves out every
    /// body of an object it is told to skip, and a round's ray is told one
    /// (0x822973D0). Inferred: for a vehicle's gun that is the vehicle.
    ///
    /// What each caller's original does with a turret:
    /// docs/fidelity/gaps/story-targets-destroyable.md.
    pub fn cast_ray_vehicle(
        &self,
        origin: Vec3,
        direction: Vec3,
        max: f32,
        skip: Option<VehicleId>,
    ) -> Option<(f32, Option<VehicleId>)> {
        let ray = r::Ray::new(vector(origin), vector(direction.normalize_or_zero()));
        let own: Vec<_> = skip
            .and_then(|v| self.vehicles.get(v.0))
            .and_then(Option::as_ref)
            .map_or_else(Vec::new, |v| v.bodies().collect());
        let keep = |_: r::ColliderHandle, c: &r::Collider| {
            c.parent().is_none_or(|body| !own.contains(&body))
        };
        let (handle, hit) = self
            .world
            .query_pipeline_with_filter(solid().predicate(&keep))
            .cast_ray(&ray, max, true)?;
        let body = self.world.colliders.get(handle).and_then(|c| c.parent());
        let vehicle = body.and_then(|body| {
            self.vehicles
                .iter()
                .position(|v| v.as_ref().is_some_and(|v| v.bodies().any(|b| b == body)))
                .map(VehicleId)
        });
        Some((hit, vehicle))
    }

    /// [`cast_ray`](Self::cast_ray), with the key of the static hit (`None`
    /// for anything else solid, such as a vehicle), to find what an
    /// unseen obstacle is.
    pub fn cast_ray_keyed(
        &self,
        origin: Vec3,
        direction: Vec3,
        max: f32,
    ) -> Option<(f32, Vec3, Option<StaticKey>)> {
        let ray = r::Ray::new(vector(origin), vector(direction.normalize_or_zero()));
        let (handle, hit) = self
            .world
            .query_pipeline_with_filter(solid())
            .cast_ray_and_get_normal(&ray, max, true)?;
        let key = self.keys.get(&handle).copied();
        Some((hit.time_of_impact, vec3(hit.normal), key))
    }

    /// [`cast_ray`](Self::cast_ray) for what a person put down stands on
    /// ([`footing`]): a boat's deck, not the outer hull over it.
    pub fn cast_ray_footing(&self, origin: Vec3, direction: Vec3, max: f32) -> Option<f32> {
        let ray = r::Ray::new(vector(origin), vector(direction.normalize_or_zero()));
        self.world
            .query_pipeline_with_filter(footing())
            .cast_ray(&ray, max, true)
            .map(|(_, t)| t)
    }

    /// [`cast_ray_keyed`](Self::cast_ray_keyed) as an AI's line of fire
    /// sees ([`SIGHT_MASK`](collision_layers::SIGHT_MASK): 0x822C95D8's
    /// rays carry 0x223F6FDA): leaves block it too
    /// ([`CollisionShape::leaves`]).
    pub fn cast_ray_sight_keyed(
        &self,
        origin: Vec3,
        direction: Vec3,
        max: f32,
    ) -> Option<(f32, Vec3, Option<StaticKey>)> {
        let ray = r::Ray::new(vector(origin), vector(direction.normalize_or_zero()));
        let (handle, hit) = self
            .world
            .query_pipeline_with_filter(paths())
            .cast_ray_and_get_normal(&ray, max, true)?;
        let key = self.keys.get(&handle).copied();
        Some((hit.time_of_impact, vec3(hit.normal), key))
    }

    /// [`cast_ray_keyed`](Self::cast_ray_keyed), with what the triangle it
    /// strikes is made of (a surface name hash, [`crate::surface`]; 0 for
    /// none known or not a static).
    pub fn cast_ray_surface(
        &self,
        origin: Vec3,
        direction: Vec3,
        max: f32,
    ) -> Option<(f32, Vec3, Option<StaticKey>, u32)> {
        let ray = r::Ray::new(vector(origin), vector(direction.normalize_or_zero()));
        let (handle, hit) = self
            .world
            .query_pipeline_with_filter(solid())
            .cast_ray_and_get_normal(&ray, max, true)?;
        let key = self.keys.get(&handle).copied();
        // A triangle mesh names the triangle struck as the hit's sub-shape.
        let surface = self
            .surfaces
            .get(&handle)
            .map_or(0, |shape| shape.surface_of(hit.subshape));
        Some((hit.time_of_impact, vec3(hit.normal), key, surface))
    }

    /// [`cast_ray`](Self::cast_ray) that passes through the statics whose
    /// keys `skip` picks: the ground under a building that is coming down.
    pub fn cast_ray_skipping(
        &self,
        origin: Vec3,
        direction: Vec3,
        max: f32,
        skip: impl Fn(StaticKey) -> bool,
    ) -> Option<(f32, Vec3)> {
        let ray = r::Ray::new(vector(origin), vector(direction.normalize_or_zero()));
        let keep = |handle: r::ColliderHandle, _: &r::Collider| {
            self.keys.get(&handle).is_none_or(|&key| !skip(key))
        };
        self.world
            .query_pipeline_with_filter(solid().predicate(&keep))
            .cast_ray_and_get_normal(&ray, max, true)
            .map(|(_, hit)| (hit.time_of_impact, vec3(hit.normal)))
    }

    /// The height of the island's own ground straight down from `from`
    /// within `max` metres: its terrain and placed models (roads, rocks,
    /// buildings), passing through the state layers' models and anything
    /// not static.
    pub fn island_below(&self, from: Vec3, max: f32) -> Option<f32> {
        let ray = r::Ray::new(vector(from), vector(Vec3::NEG_Y));
        let keep = |handle: r::ColliderHandle, _: &r::Collider| {
            matches!(
                self.keys.get(&handle),
                Some(StaticKey::Cell(_) | StaticKey::Object(_) | StaticKey::Member(..))
            )
        };
        self.world
            .query_pipeline_with_filter(solid().predicate(&keep))
            .cast_ray_and_get_normal(&ray, max, true)
            .map(|(_, hit)| from.y - hit.time_of_impact)
    }

    /// A person walking at `walk` meets moving bodies at `hits` (each
    /// collider, the point, and the normal back toward the person): each
    /// such body is pushed along the walk's way into it, up to `strength`
    /// newtons for the `dt` (kept for the next [`step`](Self::step)).
    ///
    /// From the 360 code: a person's proxy (0x82176F38 builds it with
    /// 0x8268EE90) takes its `_HumanPhysics` record's `Mass` as its
    /// character mass and `CharacterStrength` as its strength (cinfo +0x60
    /// and +0x5C, 0x82177594 to 0x821775A4; default 2500, 0x820F8C98). Its
    /// contact callback (0x82176830) only reports the meeting (0x82178AD8:
    /// an impact over 1 of `0.5 m v^2`, the heavier side's mass by energy,
    /// a body of no mass read as 15000 kg) and switches a fake prop whose
    /// `FakeToHumanMassRatio` is exactly 0 to its own way (0x82178FB0: no
    /// template has 0; 248 have 4, one 7), so that ratio plays no part in
    /// the push. Inferred: the proxy's own push (Havok's library code, not
    /// decoded) as the most force the strength gives, closing the walk's
    /// speed into the body at the body's mass.
    fn push_met(
        &self,
        (strength, mass): (f32, f32),
        (from, walk): (Vec3, Vec3),
        hits: &[(r::ColliderHandle, Vec3, Vec3)],
        dt: f32,
    ) {
        let flat = Vec3::new(walk.x, 0.0, walk.z);
        if flat.length_squared() < 1e-6 || strength <= 0.0 {
            return;
        }
        let mut pushes = self
            .pushes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for &(handle, at, n) in hits {
            let Some(h) = self.world.colliders.get(handle).and_then(|c| c.parent()) else {
                continue;
            };
            let Some(b) = self.world.bodies.get(h).filter(|b| b.is_dynamic()) else {
                continue;
            };
            let way = -Vec3::new(n.x, 0.0, n.z).normalize_or_zero();
            let point = vec3(b.velocity_at_point(vector(at)));
            let closing = flat.dot(way) - point.dot(way);
            if closing <= 0.0 {
                continue;
            }
            let impulse = (b.mass() * closing).min(strength * dt);
            let event = crate::run_over::Touch {
                person_mass: mass,
                person_velocity: flat,
                body_mass: b.mass(),
                body_velocity: point,
                normal: n,
            }
            .event();
            let entry = pushes.entry(h).or_insert(Met {
                impulse: Vec3::ZERO,
                at,
                event: None,
                point: at,
                walk: flat,
                mass,
                person: from,
                body_speed: vec3(b.linvel()).length(),
            });
            if impulse > entry.impulse.length() {
                entry.impulse = way * impulse;
                entry.at = at;
            }
            if let Some(e) = event
                && entry.event.is_none_or(|was| e.size > was.size)
            {
                entry.event = Some(e);
                entry.point = at;
            }
        }
    }

    /// Gives the pushes people made since the last step ([`push_met`](Self::push_met)).
    fn give_pushes(&mut self) {
        let pushes = std::mem::take(
            self.pushes
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for (&h, m) in &pushes {
            // Pushed awake, for good: held with the goods just loaded, a
            // loaded truck ran one step a push and was stopped again, and
            // sank as its goods were thrown about (PirCon002).
            self.let_go(h);
            if let Some(b) = self.world.bodies.get_mut(h) {
                b.apply_impulse_at_point(vector(m.impulse), vector(m.at), true);
            }
            // A new contact (0x82176830) or a push (0x82176520) posts the
            // event (0x82178AD8) where it is over 1.
            let new = !self.pushed.contains(&h);
            if (new || m.impulse.length() > BUMP_PUSH)
                && let Some(event) = m.event
                && let Some(d) = self.debris.iter().position(|x| *x == Some(h)).map(DebrisId)
            {
                self.bumps.push(PersonBump {
                    debris: d,
                    event,
                    at: m.point,
                    person: m.person,
                    velocity: m.walk,
                    mass: m.mass,
                    body_speed: m.body_speed,
                });
            }
        }
        self.pushed = pushes.into_keys().collect();
        let weights = std::mem::take(
            self.weights
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for (h, impulse, at) in weights {
            self.let_go(h);
            if let Some(b) = self.world.bodies.get_mut(h) {
                b.apply_impulse_at_point(vector(impulse), vector(at), true);
            }
        }
    }

    /// A person of `mass` kg, falling at `gravity`, standing at `feet` on
    /// what is under them: a moving body there takes their weight for the
    /// `dt` at the point they stand on (kept for the next
    /// [`step`](Self::step)).
    ///
    /// From the 360 code: the proxy is given the `_HumanPhysics` `Mass` as
    /// its character mass (0x82176F38, cinfo +0x60, the member the
    /// binary's reflection names `characterMass`, 0x8200E3EC). Inferred:
    /// what the proxy's solver (Havok library code, not decoded) does with
    /// it, taken as that mass's weight pressed down on the body it
    /// stands on.
    fn stand_on(&self, feet: Vec3, mass: f32, gravity: f32, dt: f32) {
        if mass <= 0.0 {
            return;
        }
        let ray = r::Ray::new(vector(feet + Vec3::Y * STAND_PROBE), vector(Vec3::NEG_Y));
        let Some((handle, hit)) = self
            .world
            .query_pipeline_with_filter(walkers())
            .cast_ray_and_get_normal(&ray, 2.0 * STAND_PROBE, true)
        else {
            return;
        };
        let Some(h) = self.world.colliders.get(handle).and_then(|c| c.parent()) else {
            return;
        };
        if !self.world.bodies.get(h).is_some_and(|b| b.is_dynamic()) {
            return;
        }
        let at = feet + Vec3::Y * (STAND_PROBE - hit.time_of_impact);
        self.weights
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((h, Vec3::NEG_Y * mass * gravity * dt, at));
    }

    /// The people on foot as they stand now, solid to each other's walks
    /// ([`crate::people_solid`]) until the next call.
    pub fn set_people(&mut self, people: Vec<SolidPerson>) {
        self.people = people;
    }

    /// People's first meetings with loose props since the last call
    /// ([`PersonBump`]).
    pub fn take_person_bumps(&mut self) -> Vec<PersonBump> {
        std::mem::take(&mut self.bumps)
    }

    /// Moves `character` for `dt` seconds: horizontally at `walk` (m/s; its
    /// y is ignored), jumping at `jump` m/s if given while grounded, falling
    /// under gravity otherwise.
    ///
    /// Its velocity afterwards is the walk the walls it met leave it
    /// ([`solved_walk`]), as a character proxy's is, and not the distance
    /// the controller moved it: pushed against a wall the controller
    /// nudges it in and out by up to 0.1 m/s a tick, which the 360's
    /// locomotion node, standing at 0.01 m/s of its proxy's velocity
    /// ([`crate::blend::STILL`]), would read as setting off. Over a step
    /// it climbed, or meeting nothing upright, it is the distance moved.
    pub fn move_character(
        &self,
        character: &mut Character,
        walk: Vec3,
        jump: Option<f32>,
        dt: f32,
    ) {
        let mut vertical = character.velocity.y;
        // A velocity just set holds for this step as it is (0x8217A2D0
        // with +0x250 set).
        let held = character.hold > 0.0;
        character.hold = (character.hold - dt).max(0.0);
        let walk = if held { character.velocity } else { walk };
        // What the people about leave of it, and the push that puts one
        // standing inside another out of them.
        let (walk, push) = walk_among(
            character.person,
            (character.position, character.radius, character.height),
            walk,
            &self.people,
            dt,
        );
        // Held up between steep faces, it stands there as on the ground
        // ([`held_between`]). Looked for only where its last walk was
        // stopped, and to jump.
        let (steep, lift) = if !held && vertical <= 0.0 && (character.hemmed || jump.is_some()) {
            self.steep_faces(character)
        } else {
            (Vec::new(), 0.0)
        };
        let cradled = held_between(&steep, character.slope_limit);
        character.hemmed = cradled;
        character.grounded |= cradled;
        if held {
            character.grounded = false;
        } else {
            if character.grounded {
                vertical = jump.unwrap_or(0.0);
            }
            vertical -= character.gravity * dt;
        }
        // At rest: standing still on the same ground as after its last
        // move, a move would leave it where it is (no walk, and the
        // ground's snap holds it), so it is kept there without one. Port
        // engineering, not the 360's: the move's casts were half of a
        // crowd's people update (perf round 5).
        let still = !held && jump.is_none() && walk.x == 0.0 && walk.z == 0.0 && push == Vec3::ZERO;
        if still
            && character.grounded
            && character.velocity.length_squared() < REST_SPEED * REST_SPEED
            && let Some(was) = character.rest
            && self
                .ground_below(character)
                .is_some_and(|d| (d - was).abs() <= REST_SAME)
        {
            character.velocity = Vec3::ZERO;
            character.wall = None;
            CHARACTER_MOVES.with(|c| c.set((c.get().0 + 1, c.get().1)));
            return;
        }
        CHARACTER_MOVES.with(|c| c.set((c.get().0, c.get().1 + 1)));
        let between =
            (cradled && jump.is_none()).then(|| walk_between(walk, &steep, character.slope_limit));
        let desired = between.map_or(
            (Vec3::new(walk.x, 0.0, walk.z) + push) * dt + Vec3::Y * (vertical * dt),
            |v| v * dt,
        );
        let shape = r::Capsule::new_y(character.half_height(), character.radius);
        let mut hits: Vec<(r::ColliderHandle, Vec3, Vec3)> = Vec::new();
        let controller = KinematicCharacterController {
            max_slope_climb_angle: character.slope_limit,
            min_slope_slide_angle: character.slope_limit,
            ..self.controller
        };
        // Held between faces it is first raised to where each is the
        // controller's offset off: nearer, the controller's sweep meets
        // both at once, whichever way it goes.
        if cradled && lift > 0.0 {
            let up = controller.move_shape(
                dt,
                &self.world.query_pipeline_with_filter(walkers()),
                &shape,
                &pose(character.centre(), Quat::IDENTITY),
                vector(Vec3::Y * lift),
                |_| {},
            );
            character.position += vec3(up.translation);
        }
        // The last floor met: how far it had gone there and had yet to go.
        let mut floor: Option<(Vec3, Vec3)> = None;
        let mut movement = controller.move_shape(
            dt,
            &self.world.query_pipeline_with_filter(walkers()),
            &shape,
            &pose(character.centre(), Quat::IDENTITY),
            vector(desired),
            |hit| {
                let n = vec3(hit.hit.normal1);
                if n.y.abs() < WALL_NORMAL_Y {
                    hits.push((hit.handle, vec3(hit.hit.witness1), n));
                }
                floor = (n.y >= character.slope_limit.cos()).then(|| {
                    (
                        vec3(hit.translation_applied),
                        vec3(hit.translation_remaining).with_y(0.0),
                    )
                });
            },
        );
        // On level ground the controller can take the rounding of gravity's
        // push for slipping down a slope, and drops all of the move but its
        // part across the slope, of which level ground has none: the rest
        // of the step is lost ([`STEP_LOST`]). It is gone here instead.
        if let Some((gone, rest)) = floor
            && (vec3(movement.translation) - gone).with_y(0.0).length() < rest.length() * STEP_LOST
        {
            let so_far = vec3(movement.translation);
            let more = controller.move_shape(
                dt,
                &self.world.query_pipeline_with_filter(walkers()),
                &shape,
                &pose(character.centre() + so_far, Quat::IDENTITY),
                vector(rest),
                |hit| {
                    let n = vec3(hit.hit.normal1);
                    if n.y.abs() < WALL_NORMAL_Y {
                        hits.push((hit.handle, vec3(hit.hit.witness1), n));
                    }
                },
            );
            movement.translation += more.translation;
            movement.grounded = more.grounded;
        }
        // Going up freely it has not landed, however near a steep face
        // beside it. The 360's in-air state lands once its support check
        // finds something to bear it (its change 0x8268DAE0); that the
        // check finds nothing while it rises is inferred.
        if vertical > 0.0 && movement.translation.y >= desired.y * 0.5 {
            movement.grounded = false;
        }
        // Each upright face met, by its own normal (the contact's tilts
        // where the capsule meets a triangle's edge, and a step's edge is no
        // wall), turned to face the walk and laid flat.
        let mut walls: Vec<Vec3> = hits
            .iter()
            .filter_map(|&(handle, at, n)| {
                let only = |h: r::ColliderHandle, _: &r::Collider| h == handle;
                let ray = r::Ray::new(vector(at + n * 0.05), vector(-n));
                let (_, hit) = self
                    .world
                    .query_pipeline_with_filter(walkers().predicate(&only))
                    .cast_ray_and_get_normal(&ray, 0.1, true)?;
                let face = vec3(hit.normal);
                if face.y.abs() >= WALL_NORMAL_Y {
                    return None;
                }
                let flat = Vec3::new(face.x, 0.0, face.z).normalize_or_zero();
                Some(if flat.dot(walk) > 0.0 { -flat } else { flat })
            })
            .collect();
        self.push_met(
            (character.strength, character.mass),
            (character.position + vec3(movement.translation), walk),
            &hits,
            dt,
        );
        if movement.grounded {
            self.stand_on(
                character.position + vec3(movement.translation),
                character.mass,
                character.gravity,
                dt,
            );
        }
        let moved = vec3(movement.translation);
        character.position += moved;
        character.grounded = movement.grounded || between.is_some();
        if let Some(v) = between {
            character.velocity = Vec3::new(v.x, 0.0, v.z);
            character.wall = None;
            character.rest = None;
            return;
        }
        let flat = Vec3::new(walk.x, 0.0, walk.z);
        // A move that met no wall yet fell short of the walk is still at
        // the last one (the controller holds off it by its offset).
        let short = Vec3::new(moved.x, 0.0, moved.z).length() < flat.length() * dt * SHORT;
        character.hemmed = short;
        match (walls.last(), character.wall) {
            (Some(&n), _) => character.wall = Some(n),
            (None, Some(n)) if short && flat.dot(n) < 0.0 => walls.push(n),
            _ => character.wall = None,
        }
        // Pressed into a wall that stands on the ground, the capsule's
        // round bottom rides up its foot by a hair each tick: that is no
        // step climbed (invented threshold, [`CLIMBED_PAST_WALL`]).
        let climbed = movement.grounded
            && moved.y > CLIMBED
            && (walls.is_empty() || moved.y > CLIMBED_PAST_WALL);
        let along = if climbed || walls.is_empty() {
            // Put out of someone, they do not walk.
            Vec3::new(moved.x / dt, 0.0, moved.z / dt) - push
        } else {
            solved_walk(flat, &walls)
        };
        character.velocity = Vec3::new(
            along.x,
            if movement.grounded { 0.0 } else { vertical },
            along.z,
        );
        // Landing on something while rising (a ceiling) stops the climb.
        if !movement.grounded && vertical > 0.0 && moved.y < desired.y * 0.5 {
            character.velocity.y = 0.0;
        }
        character.rest = (still
            && movement.grounded
            && character.velocity.length_squared() < REST_SPEED * REST_SPEED)
            .then(|| self.ground_below(character))
            .flatten();
    }

    /// Takes `character` along with each vehicle moving into it, for a
    /// step of `dt`: the hull never goes through a person. What it was
    /// moved at, m/s, or `None` with no vehicle on it.
    /// [`move_character`](Self::move_character) alone stops a walk at a
    /// hull, but does nothing when it is the hull that comes.
    ///
    /// From the 360 code: a person's proxy is on layer 21, which meets a
    /// vehicle's layers 8, 9 and 11 ([`collision_layers::FILTER`]), and its
    /// contact callback (0x82176830) keeps the hull among the surfaces its
    /// move is solved against, at any speed; only the *hurt* has a least
    /// speed ([`crate::run_over::PERSON_CLOSING`]). One inside is put out at
    /// the proxy's recovery speed (0x82176F38,
    /// [`crate::people_solid::RECOVERY`]). Inferred: that such a surface
    /// takes them along at its own speed (the library's solver, not read),
    /// and that a hull they stand on is left out. The port's choice: no
    /// boat pushes anyone, whose crew and passengers stand among its own
    /// shapes as it moves; the original's boats have layers a person meets
    /// too ([`collision_layers::BOAT`]).
    pub fn shove_by_vehicles(&self, character: &mut Character, dt: f32) -> Option<Vec3> {
        if dt <= 0.0 {
            return None;
        }
        let shape = r::Capsule::new_y(character.half_height(), character.radius);
        let at = pose(character.centre(), Quat::IDENTITY);
        let around = r::Shape::compute_aabb(&shape, &at);
        let hulls = r::QueryFilter::default().groups(r::InteractionGroups::new(
            r::Group::ALL,
            VEHICLE,
            r::InteractionTestMode::And,
        ));
        let mut push = Vec3::ZERO;
        let mut met: Vec<r::RigidBodyHandle> = Vec::new();
        for (_, c) in self
            .world
            .query_pipeline_with_filter(hulls)
            .intersect_aabb_conservative(around)
        {
            let Some((h, body)) = c
                .parent()
                .and_then(|h| Some((h, self.world.bodies.get(h)?)))
            else {
                continue;
            };
            if self.of_a_boat(h) {
                continue;
            }
            let Ok(Some(contact)) =
                rapier3d::parry::query::contact(c.position(), c.shape(), &at, &shape, 0.0)
            else {
                continue;
            };
            let n = vec3(contact.normal1);
            let level = n.with_y(0.0);
            // On top of it, or right under it: no way out on the level
            // (the 0.3 is invented).
            if n.y >= character.slope_limit.cos() || level.length() < 0.3 {
                continue;
            }
            let velocity = vec3(body.velocity_at_point(contact.point1));
            let out = velocity.dot(n).max(0.0)
                + (-contact.dist / dt).clamp(0.0, crate::people_solid::RECOVERY);
            let speed = out / level.length();
            let way = level.normalize();
            let short = speed - push.dot(way);
            if short > 0.0 {
                push += way * short;
            }
            met.push(h);
        }
        if met.is_empty() {
            return None;
        }
        // Against all else it is a walk: a wall behind them holds them.
        let others =
            |_: r::ColliderHandle, c: &r::Collider| c.parent().is_none_or(|h| !met.contains(&h));
        let moved = self.controller.move_shape(
            dt,
            &self
                .world
                .query_pipeline_with_filter(walkers().predicate(&others)),
            &shape,
            &at,
            vector(push * dt),
            |_| {},
        );
        character.position += vec3(moved.translation);
        character.rest = None;
        Some(vec3(moved.translation) / dt)
    }

    /// Whether body `h` is a boat's: its hull, or its turret's or gun's.
    fn of_a_boat(&self, h: r::RigidBodyHandle) -> bool {
        self.vehicles
            .iter()
            .flatten()
            .filter(|v| v.hull.is_some())
            .any(|v| {
                let turret = v.hinge.as_ref();
                v.controller.chassis == h
                    || turret.is_some_and(|t| t.body == h)
                    || turret
                        .and_then(|t| t.gun.as_ref())
                        .is_some_and(|g| g.body == h)
            })
    }

    /// The normals, towards `character`, of the faces steeper than its
    /// slope limit within [`KEEP_DISTANCE`] of its capsule; none if it
    /// also touches something it can stand on. With them, how far up it
    /// must go to be clear of each by the controller's offset.
    fn steep_faces(&self, character: &Character) -> (Vec<Vec3>, f32) {
        use rapier3d::parry::bounding_volume::BoundingVolume;
        use rapier3d::parry::query::{DefaultQueryDispatcher, PersistentQueryDispatcher};
        let shape = r::Capsule::new_y(character.half_height(), character.radius);
        let at = pose(character.centre(), Quat::IDENTITY);
        let around = r::Shape::compute_aabb(&shape, &at).loosened(KEEP_DISTANCE);
        let ground = character.slope_limit.cos();
        let mut steep: Vec<Vec3> = Vec::new();
        let mut lift = 0.0f32;
        let mut manifolds: Vec<r::ContactManifold> = Vec::new();
        for (_, c) in self
            .world
            .query_pipeline_with_filter(walkers())
            .intersect_aabb_conservative(around)
        {
            if c.is_sensor() {
                continue;
            }
            manifolds.clear();
            // A pair of shapes it cannot tell apart has no faces to give.
            let _ = DefaultQueryDispatcher.contact_manifolds(
                &at.inv_mul(c.position()),
                &shape,
                c.shape(),
                KEEP_DISTANCE,
                &mut manifolds,
                &mut None,
            );
            for m in &manifolds {
                let gap = m.points.iter().map(|p| p.dist).fold(f32::MAX, f32::min);
                if gap > KEEP_DISTANCE {
                    continue;
                }
                // From the face to the capsule, which is not turned. Of a
                // mesh, its triangle's own: the contact's tilts where the
                // nearest point is on an edge.
                let met = -vec3(m.local_n1);
                let n = c
                    .shape()
                    .as_trimesh()
                    .and_then(|t| t.triangle(m.subshape2).normal())
                    .map_or(met, |n| {
                        let n = vec3(c.position().rotation * n);
                        if n.dot(met) < 0.0 { -n } else { n }
                    });
                if n.y >= ground {
                    return (Vec::new(), 0.0);
                }
                if n.y > SUPPORT_NORMAL_Y {
                    lift = lift.max((CONTROLLER_OFFSET + CLEAR - gap) / n.y);
                }
                if n.y > -SUPPORT_NORMAL_Y && !steep.iter().any(|o| o.dot(n) > SAME_FACE) {
                    steep.push(n);
                }
            }
        }
        (steep, lift.min(KEEP_DISTANCE))
    }

    /// Whether `character` has room over it to stand `height` tall where
    /// it is.
    ///
    /// From the 360 code: `HumanPhys_SetShape` (0x8217C870) puts the
    /// wanted capsule on the person, and puts the old one back when
    /// anything is nearer it than 0.01 m ([`SHAPE_CLEAR`]). Here only what
    /// the taller capsule adds is tried, its round top raised from the
    /// height of its round bottom: Rapier's controller holds a person
    /// nearer the ground than the 360's proxy does, and the ground itself
    /// would refuse them.
    pub fn room_to_stand(&self, character: &Character, height: f32) -> bool {
        let r = character.radius;
        let options = rapier3d::parry::query::ShapeCastOptions {
            max_time_of_impact: (height - 2.0 * r).max(0.0) + SHAPE_CLEAR,
            stop_at_penetration: false,
            ..Default::default()
        };
        self.world
            .cast_shape(
                &pose(character.position + Vec3::Y * r, Quat::IDENTITY),
                vector(Vec3::Y),
                &r::Ball::new(r),
                options,
                walkers(),
            )
            .is_none()
    }

    /// How far below a character's middle the ground under it is, if
    /// there is ground (not a wall) within its height and a half.
    fn ground_below(&self, character: &Character) -> Option<f32> {
        let from = character.centre();
        let ray = r::Ray::new(vector(from), vector(-Vec3::Y));
        let (_, hit) = self
            .world
            .query_pipeline_with_filter(walkers())
            .cast_ray_and_get_normal(&ray, character.height * 1.5, true)?;
        (hit.normal.y >= WALL_NORMAL_Y).then_some(hit.time_of_impact)
    }
}

thread_local! {
    /// Characters' moves since last taken: kept at rest without a move,
    /// and moved ([`Physics::move_character`]). Measuring only.
    static CHARACTER_MOVES: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// [`Physics::move_character`]'s calls since last asked: those kept at
/// rest without a move, and those moved. Measuring only.
pub fn take_character_moves() -> (u64, u64) {
    CHARACTER_MOVES.with(|c| c.replace((0, 0)))
}

/// How near a person's new capsule anything may be, metres, for them to
/// take it ([`Physics::room_to_stand`]): 0x820B7AE0.
const SHAPE_CLEAR: f32 = 0.01;
/// A character's step that, after a floor it can stand on, went on less than
/// this part of what was left of it was lost by the controller
/// ([`Physics::move_character`]): the steepest such floor leaves it far
/// more. Port engineering, for a fault of the controller's.
const STEP_LOST: f32 = 0.01;
/// Slower than this, m/s, a character standing still is at rest
/// ([`Character::rest`]). Invented.
const REST_SPEED: f32 = 0.01;
/// The ground under a character at rest is the same while it lies within
/// this of where it was, metres ([`Character::rest`]). Invented.
const REST_SAME: f32 = 0.001;

/// A vehicle's `PhysicsPropertyGravityScaler` `scale` as the 360 applies
/// it: as a prop's ([`prop_gravity_scale`]), none read as 1.
///
/// From the 360 code: a vehicle's bodies are built by the same set-up as
/// a prop's (0x823FDB60 for a car, then 0x821831B0), which gives each
/// moving body a gravity action (vtable 0x820C8284, scale at +0x28). Its
/// step (0x82180778), every physics step whatever the body touches, gives
/// the body `(scale - 1) x mass x dt` times the gravity of the world the
/// body is in (the vector loaded from its world, body +8, at +0x10:
/// [`WORLD_GRAVITY`]), through 0x821755C8. So a scaled body is pulled by
/// `scale x` [`WORLD_GRAVITY`] in all: 18 m/s² for a tank's 2. The car
/// code's own `GravityFactor` pull ([`GRAVITY_360`], with its wheels
/// down) is a separate push on top, from the car's own step.
pub fn vehicle_gravity_scale(scale: Option<f32>) -> f32 {
    scale.map_or(1.0, prop_gravity_scale)
}

/// A template's `PhysicsPropertyGravityScaler` as the 360 applies it to a
/// prop's bodies: clamped to [-10, 10] (0x821831B0 with 0x82DE8C30 and
/// 0x820BAEEC); not a number reads 1.
pub fn prop_gravity_scale(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(-10.0, 10.0)
    } else {
        1.0
    }
}

/// A push's change `change` to a velocity `before`, per axis as the
/// 360's rigid push takes it (0x8215BF38): along an axis where the push
/// goes the way the body already moves, only what it exceeds that speed
/// by (never less than nothing); against it, or from rest, all of it.
pub fn top_up(change: Vec3, before: Vec3) -> Vec3 {
    let axis = |d: f32, b: f32| {
        if d * b > 0.0 {
            d.signum() * (d.abs() - b.abs()).max(0.0)
        } else {
            d
        }
    };
    Vec3::new(
        axis(change.x, before.x),
        axis(change.y, before.y),
        axis(change.z, before.z),
    )
}

/// How close a face must be to bear on a character, metres: the 360
/// proxy's keep distance (`HumanPhys_Ctor` 0x82176F38).
const KEEP_DISTANCE: f32 = 0.05;
/// How far off what it meets Rapier's controller holds a character,
/// metres, and a hair more to be clear of it. Port engineering.
const CONTROLLER_OFFSET: f32 = 0.02;
const CLEAR: f32 = 1e-3;
/// A face holds a character up only if its normal's up part is over this:
/// the 360's support check (0x82691450) sums the normals it touched whose
/// part along the down it tried is under -0.08 (0x8205371C).
const SUPPORT_NORMAL_Y: f32 = 0.08;
/// Two normals this alike (their dot product) are one face's. Port
/// engineering: it only spares work.
const SAME_FACE: f32 = 0.9999;

/// The way along the crease two faces make, rising or level, if they make
/// one no steeper than `slope_limit`.
fn crease(a: Vec3, b: Vec3, slope_limit: f32) -> Option<Vec3> {
    let d = a.cross(b).try_normalize()?;
    let d = if d.y < 0.0 { -d } else { d };
    (d.y <= slope_limit.sin()).then_some(d)
}

/// Whether the faces with normals `steep`, each too steep to stand on,
/// hold a character up together: pulled down, it would come to rest
/// between them, or run down a crease it could stand on.
///
/// From the 360 code: the proxy's support check (0x82691450) tries a
/// plain step down against every face touched. A face over the slope limit
/// counts as it is and once more laid flat (0x8268E3B0), a wall beside it;
/// what is left of the step says whether the faces bear it. The on-ground
/// state (its change 0x8268D2C0) takes a jump, and lets go into the air
/// only when nothing bears. So between two steep faces, where the step
/// comes to nothing, a person stands, walks and jumps. One steep face
/// alone bears there too, sliding (the check's second flag); the port lets
/// go of it as before.
fn held_between(steep: &[Vec3], slope_limit: f32) -> bool {
    // No face lets it down by itself, so down is along a crease, if any
    // way is left.
    let free = |d: Vec3| steep.iter().all(|n| d.dot(*n) >= -1e-3);
    if !steep.iter().any(|n| n.y > SUPPORT_NORMAL_Y) || steep.iter().any(|n| free(slide_down(*n))) {
        return false;
    }
    let mut pairs = steep
        .iter()
        .enumerate()
        .flat_map(|(i, a)| steep[i + 1..].iter().map(move |b| a.cross(*b)));
    !pairs.any(|d| {
        d.try_normalize().is_some_and(|d| {
            let down = if d.y > 0.0 { -d } else { d };
            down.y < -slope_limit.sin() && free(down)
        })
    })
}

/// Straight down the face with normal `n`.
fn slide_down(n: Vec3) -> Vec3 {
    Vec3::NEG_Y + n * n.y
}

/// What the walk `walk` comes to between the steep faces `steep`: along a
/// crease they make, up or down it at its slope, or where they leave it
/// free on the level, each face a wall ([`held_between`]).
fn walk_between(walk: Vec3, steep: &[Vec3], slope_limit: f32) -> Vec3 {
    let walk = Vec3::new(walk.x, 0.0, walk.z);
    let walls: Vec<Vec3> = steep
        .iter()
        .filter_map(|n| Vec3::new(n.x, 0.0, n.z).try_normalize())
        .collect();
    let mut best = solved_walk(walk, &walls);
    if walls.iter().any(|n| best.dot(*n) < -1e-3) {
        best = Vec3::ZERO;
    }
    let mut most = best.length();
    for (i, a) in steep.iter().enumerate() {
        for b in &steep[i + 1..] {
            let Some(d) = crease(*a, *b, slope_limit) else {
                continue;
            };
            let Some(level) = Vec3::new(d.x, 0.0, d.z).try_normalize() else {
                continue;
            };
            let along = walk.dot(level);
            let v = d * along;
            if along.abs() >= most - 1e-3 && steep.iter().all(|n| v.dot(*n) >= -1e-3) {
                most = along.abs();
                best = v;
            }
        }
    }
    best
}

/// Normals flatter than this (their up part, of 1) are walls a walk
/// pushes against rather than ground under it.
const WALL_NORMAL_Y: f32 = 0.7;
/// Risen at least this far in a grounded move, metres: a step climbed.
const CLIMBED: f32 = 1e-3;
/// With a wall met in the same move, risen at least this far, metres: a
/// step climbed, not the capsule riding the wall's foot (invented).
const CLIMBED_PAST_WALL: f32 = 0.01;
/// A move this share of the walk or less fell short of it.
const SHORT: f32 = 0.9;

/// What is left of the flat walk `walk` once each wall it pushes into
/// (`walls`, their flat normals) takes away the part into it: a character
/// proxy's solved velocity (Havok's proxy, whose velocity the 360's
/// locomotion reads through 0x8268E030; that it holds the solved walk is
/// inferred, the library's own behaviour, not read in the program).
pub fn solved_walk(walk: Vec3, walls: &[Vec3]) -> Vec3 {
    let mut v = walk;
    for _ in 0..2 {
        for &n in walls {
            let into = v.dot(n);
            if into < 0.0 {
                v -= n * into;
            }
        }
    }
    v
}

#[cfg(test)]
mod delivery_tests;
#[cfg(test)]
mod head_on_tests;
#[cfg(test)]
mod heli_path_tests;
#[cfg(test)]
mod righting_tests;

#[cfg(test)]
mod tests {
    // 0x8219FB08's static 0x8387C0F8: the first wheels worked ease up
    // from nothing by 0.9 a step (0.5 braking), until a target falls,
    // which ends the easing for the rest of the game.
    #[test]
    fn the_wheels_ease_until_a_coefficient_first_falls() {
        let a = |along: f32, across: f32| Axle {
            along,
            across,
            hold: false,
        };
        let close = |x: f32, y: f32| assert!((x - y).abs() < 1e-6, "{x} {y}");
        let mut ease = None;
        let target = [a(1.5, 2.0), a(1.2, 2.0)];
        let one = super::ease_axles(&mut ease, false, [Axle::default(); 2], target);
        assert_eq!(ease, Some(super::WHEEL_EASE));
        close(one[0].along, 0.15);
        close(one[1].across, 0.2);
        let two = super::ease_axles(&mut ease, false, one, target);
        close(two[0].along, 0.15 * 0.9 + 0.15);
        // A target below the last: no easing from then on, for anyone.
        let fell = [a(0.1, 2.0), a(1.2, 2.0)];
        let three = super::ease_axles(&mut ease, false, two, fell);
        assert_eq!(ease, Some(0.0));
        close(three[0].along, 0.1);
        close(three[1].along, 1.2);
        let other = super::ease_axles(&mut ease, false, [Axle::default(); 2], target);
        close(other[0].along, 1.5);
        // Set by a braking first wheel, it keeps half.
        let mut ease = None;
        super::ease_axles(&mut ease, true, [Axle::default(); 2], target);
        assert_eq!(ease, Some(super::WHEEL_EASE_BRAKING));
    }

    #[test]
    fn each_boat_float_stands_in_the_highest_water_of_its_own_grid() {
        // A 2 m by 6 m hull: bow port, bow starboard, stern port, stern
        // starboard.
        let springs = [
            (Vec3::new(-1.0, 0.0, 3.0), 0.0, 0.0),
            (Vec3::new(1.0, 0.0, 3.0), 0.0, 0.0),
            (Vec3::new(-1.0, 0.0, -3.0), 0.0, 0.0),
            (Vec3::new(1.0, 0.0, -3.0), 0.0, 0.0),
        ];
        let (at, turn, t) = (Vec3::new(10.0, 0.0, -4.0), Quat::from_rotation_y(0.4), 2.5);
        // One point (every shipped boat): the sea at the float's place.
        let mut heights = [0.0; 4];
        for (i, h) in heights.iter_mut().enumerate() {
            let p = at + turn * springs[i].0;
            *h = float_water(&springs, i, (1, 1), at, turn, |_, _| 0.0, Some(t));
            assert_eq!(*h, crate::sea::surface(0.0, p.x, p.z, t));
        }
        // The floats stand in different water, not one height for all.
        assert!(
            heights.iter().any(|&h| (h - heights[0]).abs() > 0.01),
            "{heights:?}"
        );
        // A grid keeps the highest of its points, the float's among them,
        // and reaches half the beam and half the length inward.
        let p = at + turn * springs[0].0;
        let own = crate::sea::surface(0.0, p.x, p.z, t);
        let grid = float_water(&springs, 0, (3, 3), at, turn, |_, _| 0.0, Some(t));
        assert!(grid >= own);
        let far = at + turn * Vec3::new(0.0, 0.0, 0.0);
        let mut most = f32::MIN;
        for a in 0..3 {
            for c in 0..3 {
                let q = p + turn * Vec3::new(0.5 * a as f32, 0.0, -1.5 * c as f32);
                most = most.max(crate::sea::surface(0.0, q.x, q.z, t));
            }
        }
        assert_eq!(grid, most);
        assert!(most >= crate::sea::surface(0.0, far.x, far.z, t));
    }

    // #1751: each point of a float's grid has its own level, the highest
    // of them taken: a bow float over a dry place still stands in the sea
    // its grid reaches aft.
    #[test]
    fn a_floats_grid_reads_the_sea_at_each_of_its_points() {
        let springs = [
            (Vec3::new(-1.0, 0.0, 3.0), 0.0, 0.0),
            (Vec3::new(1.0, 0.0, 3.0), 0.0, 0.0),
            (Vec3::new(-1.0, 0.0, -3.0), 0.0, 0.0),
            (Vec3::new(1.0, 0.0, -3.0), 0.0, 0.0),
        ];
        // Dry from z 1 on: the floats' own places at z 3 and -3, the three
        // points of a bow float's grid at 3, 1.5 and 0.
        let level = |_: f32, z: f32| if z >= 1.0 { -50.0 } else { -36.0 };
        let stands = |i: usize, along: u32| {
            let grid = (1, along);
            float_water(&springs, i, grid, Vec3::ZERO, Quat::IDENTITY, level, None)
        };
        assert_eq!(
            [0, 1, 2, 3].map(|i| stands(i, 1)),
            [-50.0, -50.0, -36.0, -36.0]
        );
        assert_eq!([0, 1, 2, 3].map(|i| stands(i, 2)), [-36.0; 4]);
        assert_eq!([0, 1, 2, 3].map(|i| stands(i, 3)), [-36.0; 4]);
        // With the waves, the sea's point still, its own wave on it.
        let t = 2.5;
        let waved = float_water(
            &springs,
            0,
            (1, 3),
            Vec3::ZERO,
            Quat::IDENTITY,
            level,
            Some(t),
        );
        assert_eq!(waved, crate::sea::surface(-36.0, -1.0, 0.0, t));
    }

    // #1751: the sea is not where the water heights have none; past the
    // grid, and with no heights, it is everywhere.
    #[test]
    fn the_sea_is_only_where_the_water_heights_have_water() {
        const DRY: f32 = m2_assets::water::NO_WATER;
        let mut p = Physics::new();
        assert_eq!(p.sea_at(0.0, 0.0), None);
        p.set_water(-36.0);
        assert_eq!(p.water_at(0.0, 0.0), Some(-36.0));
        assert!(p.water_reason(0.0, 0.0).contains("no water heights read"));
        // Points at x -48, -16, 16, 48: sea, dry, dry, a pool at -20.
        p.set_inland(std::sync::Arc::new(m2_assets::water::WaterHeights {
            columns: 4,
            rows: 2,
            cell: 32.0,
            origin: [-48.0, -16.0],
            heights: vec![-36.0, DRY, DRY, -20.0, -36.0, DRY, DRY, -20.0],
            wet: Vec::new(),
        }));
        assert_eq!((p.sea_at(0.0, 0.0), p.water_at(0.0, 0.0)), (None, None));
        assert!(p.water_reason(0.0, 0.0).contains("no water"));
        // The cell the sea's points bound, and past the grid.
        assert_eq!(p.water_at(-20.0, 0.0), Some(-36.0));
        assert!(p.water_reason(-20.0, 0.0).contains("the sea's level -36.0"));
        assert_eq!(p.water_at(-60.0, 0.0), Some(-36.0));
        assert!(p.water_reason(-60.0, 0.0).contains("outside"));
        // By the pool, its surface, and the sea under its lower end.
        assert!(p.water_at(47.0, 0.0).is_some_and(|h| h > -22.0));
        assert!(p.water_reason(47.0, 0.0).contains("surface"));
        assert_eq!(p.water_at(17.0, 0.0), Some(-36.0));
    }

    // GravityScale_ApplyForces (0x82299110): the world's 9.0 and
    // 9.8 x (scale - 1); at the default 2.0, 18.8.
    #[test]
    fn thrown_items_fall_by_their_gravity_scale() {
        assert!((thrown_gravity(2.0) - 18.8).abs() < 1e-4);
        assert!((thrown_gravity(1.0) - WORLD_GRAVITY).abs() < 1e-6);
        assert!((thrown_gravity(0.5) - 4.1).abs() < 1e-4);
    }

    // A decal's gathering: the fixed triangles within a box, at most so
    // many a part.
    #[test]
    fn static_triangles_are_gathered_in_a_box_up_to_a_part_limit() {
        let mut physics = Physics::new();
        let mut verts = Vec::new();
        let mut tris = Vec::new();
        for i in 0..10 {
            let x = i as f32 * 2.0;
            let b = verts.len() as u32;
            verts.extend([
                Vec3::new(x, 0.0, 0.0),
                Vec3::new(x + 1.0, 0.0, 1.0),
                Vec3::new(x + 1.0, 0.0, 0.0),
            ]);
            tris.push([b, b + 1, b + 2]);
        }
        let shape = CollisionShape::mesh(&verts, &tris).unwrap();
        physics.add_static(StaticKey::Cell(7), &shape, Vec3::ZERO, Quat::IDENTITY);
        let near =
            physics.static_triangles(Vec3::new(-0.5, -1.0, -0.5), Vec3::new(3.5, 1.0, 1.5), 500);
        assert_eq!(near.len(), 2);
        assert!(near.iter().all(|t| t.0 == StaticKey::Cell(7)));
        let all = physics.static_triangles(Vec3::splat(-1.0), Vec3::new(30.0, 1.0, 2.0), 4);
        assert_eq!(all.len(), 4, "the part's limit");
        assert!(
            physics
                .static_triangles(Vec3::new(50.0, -1.0, 0.0), Vec3::splat(60.0), 500)
                .is_empty()
        );
    }

    /// A ramp of `deg` degrees from x 0 (flat ground before it) and a
    /// ledge of `h` m at x 3, and how far up each a person walking +x for
    /// 4 s gets: the measure for the slope limit and stepping.
    fn climb(physics_for: impl Fn() -> Physics, deg: f32, h: f32, radius: f32) -> (bool, bool) {
        let ground = CollisionShape::cuboid(Vec3::new(50.0, 0.5, 50.0));
        // Up the ramp: rises 3 m.
        let a = deg.to_radians();
        let len = 3.0 / a.sin();
        let ramp = CollisionShape::cuboid(Vec3::new(len * 0.5, 0.5, 5.0));
        let mut p = physics_for();
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
        );
        // Its top face from (0, 0) up to (cos, sin) x len.
        let mid = Vec3::new(a.cos() * len * 0.5, a.sin() * len * 0.5, 0.0)
            + Quat::from_rotation_z(a) * Vec3::new(0.0, -0.5, 0.0);
        p.add_static(StaticKey::Cell(2), &ramp, mid, Quat::from_rotation_z(a));
        p.step(1.0 / 60.0);
        let mut c = Character {
            radius,
            ..Character::new(Vec3::new(-1.0, 0.0, 0.0))
        };
        let mut top: f32 = 0.0;
        for _ in 0..240 {
            p.move_character(&mut c, Vec3::X * 2.5, None, 1.0 / 60.0);
            top = top.max(c.position.y);
        }
        let up_ramp = top > 2.5;
        let mut q = physics_for();
        q.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
        );
        let ledge = CollisionShape::cuboid(Vec3::new(5.0, h * 0.5, 5.0));
        q.add_static(
            StaticKey::Cell(3),
            &ledge,
            Vec3::new(8.0, h * 0.5, 0.0),
            Quat::IDENTITY,
        );
        q.step(1.0 / 60.0);
        let mut c = Character {
            radius,
            ..Character::new(Vec3::new(0.0, 0.0, 0.0))
        };
        for _ in 0..240 {
            q.move_character(&mut c, Vec3::X * 2.5, None, 1.0 / 60.0);
        }
        // On it once past its edge (x 3) by more than a body's width.
        let up_ledge = c.position.x > 3.5;
        (up_ramp, up_ledge)
    }

    /// The steepest ramp (whole degrees) and the highest ledge (cm) a
    /// person of capsule `radius` walks up.
    fn limits(radius: f32) -> (u32, u32) {
        let ramp = (5..=85)
            .filter(|&d| climb(Physics::new, d as f32, 0.01, radius).0)
            .max()
            .unwrap_or(0);
        let ledge = (1..=100)
            .filter(|&cm| climb(Physics::new, 10.0, cm as f32 / 100.0, radius).1)
            .max()
            .unwrap_or(0);
        (ramp, ledge)
    }

    /// The steepest ramp walked up is the slope limit's (60 degrees:
    /// up 59, not 61), and with no step setting the highest ledge is what
    /// the capsule's round bottom gets over (it was 47 cm with the
    /// alpha's 0.5 m step). A character given its
    /// template's 45 degrees stops short of a 50 degree ramp.
    #[test]
    fn the_steepest_ramp_and_highest_ledge_walked_up() {
        let (ramp, ledge) = limits(0.35);
        eprintln!("steepest ramp {ramp} deg, highest ledge {ledge} cm");
        assert_eq!(ramp, 59);
        assert!((5..=25).contains(&ledge), "{ledge}");
        // At a hero's own capsule (`ProxyCapsuleRadius` 0.4, which the
        // player and people take from their templates), the edge rule: a
        // ledge whose edge meets the round bottom within the slope limit,
        // r (1 - cos 60) = 20 cm, and no higher.
        let (_, hers) = limits(0.4);
        eprintln!("radius 0.4: highest ledge {hers} cm");
        assert!((18..=21).contains(&hers), "{hers}");
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(50.0, 0.5, 50.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
        );
        let a = 50f32.to_radians();
        let len = 3.0 / a.sin();
        let ramp = CollisionShape::cuboid(Vec3::new(len * 0.5, 0.5, 5.0));
        let mid = Vec3::new(a.cos() * len * 0.5, a.sin() * len * 0.5, 0.0)
            + Quat::from_rotation_z(a) * Vec3::new(0.0, -0.5, 0.0);
        p.add_static(StaticKey::Cell(2), &ramp, mid, Quat::from_rotation_z(a));
        p.step(1.0 / 60.0);
        let mut c = Character {
            slope_limit: 45f32.to_radians(),
            ..Character::new(Vec3::new(-1.0, 0.0, 0.0))
        };
        let mut top: f32 = 0.0;
        for _ in 0..240 {
            p.move_character(&mut c, Vec3::X * 2.5, None, 1.0 / 60.0);
            top = top.max(c.position.y);
        }
        assert!(top < 1.0, "45 degrees held off 50: up {top}");
    }
    use super::*;

    /// A loose piece fallen through the island falls on (it is not held
    /// at some floor) until it is out of the world, past 2,048 m down,
    /// where it is taken away and listed, as the 360 removes any object
    /// there (0x822569C0).
    #[test]
    fn a_piece_falling_out_of_the_world_is_taken_away() {
        let mut p = Physics::new();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 50.0);
        let d = p.add_debris(
            &piece,
            Mat4::from_translation(Vec3::new(0.0, -1900.0, 0.0)),
            Vec3::ZERO,
            Vec3::ZERO,
        );
        let mut steps = 0;
        while p.debris_place(d).is_some() {
            p.step(1.0 / 60.0);
            steps += 1;
            assert!(steps < 60 * 30, "still falling");
            if p.debris_place(d).is_some_and(|m| m.w_axis.y < -600.0) {
                assert!(p.debris_asleep(d) == Some(false), "not held");
            }
        }
        assert_eq!(p.take_out_of_world(), vec![d]);
        assert!(p.take_out_of_world().is_empty());
    }

    /// A part made at a bone starts at the object's place times the
    /// root's inverse times the bone's (0x82230030): a root swung a
    /// quarter turn and moved is taken back out.
    #[test]
    fn a_sent_part_starts_at_its_bone_against_the_root() {
        let placed = Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0));
        let root = Mat4::from_rotation_translation(
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::Y,
        );
        let bone = root * Mat4::from_translation(Vec3::Z * 2.0);
        let at = spawn_place(placed, &[root, bone], 1).unwrap();
        assert!(at.abs_diff_eq(placed * Mat4::from_translation(Vec3::Z * 2.0), 1e-5));
        // At rest, the root at the origin: just the bone.
        let at = spawn_place(placed, &[Mat4::IDENTITY, bone], 1).unwrap();
        assert!(at.abs_diff_eq(placed * bone, 1e-5));
        assert!(spawn_place(placed, &[Mat4::IDENTITY], 3).is_none());
    }

    // A prop that is a body of its own from the start: put down asleep it
    // stays asleep; put down awake on the ground it falls still and sleeps
    // by the 360's rule ([`Rest`]: 6 checks of 0.2 s within 0.02 m), not
    // rapier's own, within a couple of seconds.
    #[test]
    fn a_prop_body_sleeps_by_the_360s_rule() {
        let mut p = Physics::new();
        let v = [
            Vec3::new(-50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, 50.0),
            Vec3::new(-50.0, 0.0, 50.0),
        ];
        let ground = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        p.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
        p.step(1.0 / 60.0);
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 50.0);
        let asleep = p.add_prop_body(
            &piece,
            Mat4::from_translation(Vec3::new(0.0, 0.5, 0.0)),
            true,
        );
        let awake = p.add_prop_body(
            &piece,
            Mat4::from_translation(Vec3::new(5.0, 0.6, 0.0)),
            false,
        );
        let body =
            |p: &Physics, id: DebrisId| p.world.bodies[p.debris[id.0].unwrap()].is_sleeping();
        for _ in 0..30 {
            p.step(1.0 / 60.0);
        }
        assert!(body(&p, asleep), "put down asleep, it stays so");
        assert!(!body(&p, awake), "not yet: under 1.2 s");
        for _ in 0..(3.0 * 60.0) as usize {
            p.step(1.0 / 60.0);
        }
        assert!(body(&p, awake), "still for 6 checks: asleep");
        assert_eq!(p.debris_awake(), 0);
    }

    #[test]
    fn a_joint_off_its_rest_is_driven_back_as_havoks_position_motor() {
        // 0.5 rad off: 1.0 x 0.5 + 0.5 = 1 rad/s back (under tau's 24).
        assert!((recovery_speed(0.5, 1.0 / 60.0) + 1.0).abs() < 1e-6);
        // A hair off: tau's 0.8 of it in the step, not the constant 0.5.
        let v = recovery_speed(-0.001, 1.0 / 60.0);
        assert!((v - 0.8 * 0.001 * 60.0).abs() < 1e-5, "{v}");
        assert_eq!(recovery_speed(0.0, 1.0 / 60.0), 0.0);
    }

    // On its handbrake a boat slides across with less of the water's drag
    // (`HandBrakeAntiSideDrag`, by its share of its top speed) and the
    // drag left pushes it on ahead (`HandBrakeMomentumKeep`; 0x8219A9F0,
    // 0x8219AB4C); with both 0, as the 360 record's defaults, neither.
    // The water drags a boat along its own axes, by its template's drag
    // that way x the step x its share of the water (0x8219A5E0): set
    // sliding across at 6 m/s afloat, one step takes `WaterDragSide` x 6
    // x the step off it.
    #[test]
    fn the_water_drags_a_boat_along_its_own_axes() {
        let mut p = Physics::new();
        p.set_water(0.0);
        let spec = boat();
        let id = p.add_vehicle(&spec, Vec3::new(0.0, -0.5, 0.0), 0.0);
        for _ in 0..240 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        let m = p.vehicle_transform(id).unwrap();
        let side = m.transform_vector3(Vec3::X);
        let v = p.vehicle_velocity(id);
        p.set_vehicle_velocity(id, v - side * v.dot(side) + side * 6.0);
        p.drive(id, VehicleControls::default());
        p.step(DT);
        let left = p.vehicle_velocity(id).dot(side);
        let want = 6.0 - BOAT.drag[1] * 6.0 * DT;
        assert!((left - want).abs() < 0.02, "{left} of {want}");
    }

    #[test]
    fn a_boat_on_its_handbrake_slides_and_keeps_its_way() {
        let slid = |anti: f32, keep: f32| {
            let mut p = Physics::new();
            p.set_water(0.0);
            let mut spec = boat();
            spec.tuning.boat = Some(BoatTuning {
                float: BoatFloat {
                    anti_side_drag: anti,
                    momentum_keep: keep,
                    ..BoatFloat::DEFAULT
                },
                ..BOAT
            });
            let id = p.add_vehicle(&spec, Vec3::new(0.0, -0.5, 0.0), 0.0);
            for _ in 0..120 {
                p.drive(id, VehicleControls::default());
                p.step(DT);
            }
            let v = p.vehicle_velocity(id);
            p.set_vehicle_velocity(id, v.with_x(8.0).with_z(0.0));
            let held = VehicleControls {
                brake: true,
                ..VehicleControls::default()
            };
            for _ in 0..30 {
                p.drive(id, held);
                p.step(DT);
            }
            let m = p.vehicle_transform(id).unwrap();
            let v = p.vehicle_velocity(id);
            let ahead = m.transform_vector3(Vec3::Z).with_y(0.0).normalize();
            let side = m.transform_vector3(Vec3::X).with_y(0.0).normalize();
            (v.dot(side).abs(), v.dot(ahead))
        };
        let (plain, lifted, kept) = (slid(0.0, 0.0), slid(0.9, 0.0), slid(0.0, 1.0));
        assert!(plain.1.abs() < 0.05, "{plain:?}");
        assert!(lifted.0 > plain.0 + 0.3, "slides {lifted:?}, {plain:?}");
        assert!(kept.1 > 1.0, "keeps {kept:?}");
    }

    // A helicopter strafes as the 360 code's stick across asks
    // (0x11C78A3C; 0x821A25E0): hovering, held right it slides to its
    // right (-x, facing +z) toward its `MaxRightSpeed` (banked into the
    // slide its `BankYawAmplification` turns it a little too).
    // An empty helicopter's stick wobbles as the 360's 0x821A1DC0 has it: a push ahead
    // of a quarter to a half, a slide of up to 2 either way held to 1, a
    // pull down of a quarter to a half; none on the ground past 1/2 s.
    #[test]
    fn an_empty_helicopters_stick_wobbles_in_the_air_only() {
        for i in 0..400 {
            let [a, s, l] = empty_wobble(i as f32 * 0.37, 0.0);
            assert!((0.25..=0.5).contains(&a), "{a}");
            assert!((-1.0..=1.0).contains(&s), "{s}");
            assert!((-0.5..=-0.25).contains(&l), "{l}");
        }
        assert_eq!(empty_wobble(3.0, 0.6), [0.0; 3]);
    }

    #[test]
    fn a_spawn_box_is_kept_by_props_not_by_buildings() {
        let mut p = Physics::new();
        let block = CollisionShape::cuboid(Vec3::new(3.0, 4.0, 3.0));
        p.add_static(StaticKey::Cell(1), &block, Vec3::ZERO, Quat::IDENTITY);
        for (k, x) in [(2, 20.0), (3, 60.0)] {
            let at = Vec3::new(x, 0.0, 0.0);
            p.add_static(StaticKey::Object(k), &block, at, Quat::IDENTITY);
        }
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 30.0);
        let at = Mat4::from_translation(Vec3::new(40.0, 1.0, 0.0));
        p.add_debris(&piece, at, Vec3::ZERO, Vec3::ZERO);
        p.step(DT);
        // Object 3 is a fixed prop, object 2 a building.
        let clear = |x: f32| {
            let (lo, hi) = (Vec3::new(x - 2.0, 0.2, -1.0), Vec3::new(x + 2.0, 3.0, 1.0));
            p.box_clear(lo, hi, |k| k == StaticKey::Object(3))
        };
        assert!(clear(0.0));
        assert!(clear(20.0));
        assert!(clear(40.0));
        assert!(!clear(60.0));
    }

    // What stands fixed in a boat's area, without the terrain.
    #[test]
    fn fixed_near_gives_placed_things_not_the_ground() {
        let mut p = Physics::new();
        let block = CollisionShape::cuboid(Vec3::new(3.0, 4.0, 0.0));
        let at = Vec3::new(10.0, 0.0, 20.0);
        p.add_static(StaticKey::Cell(1), &block, Vec3::ZERO, Quat::IDENTITY);
        p.add_static(StaticKey::Object(2), &block, at, Quat::IDENTITY);
        p.step(DT);
        let found = p.fixed_near(Vec3::splat(-50.0), Vec3::splat(50.0));
        assert_eq!(found.len(), 1);
        assert!(found[0].0.distance(at) < 0.1, "{:?}", found[0]);
        assert!((found[0].1 - 5.0).abs() < 0.1, "{:?}", found[0]);
        assert!(
            p.fixed_near(Vec3::splat(60.0), Vec3::splat(90.0))
                .is_empty()
        );
    }

    // An AI pilot takes a helicopter up off the ground and holds it 30 m
    // over it ([`crate::heli_pilot`]): its stick doesn't wobble, so it
    // hangs where it was asked to. With nobody at the stick it drifts
    // ahead and sinks ([`empty_wobble`]).
    #[test]
    fn an_ai_pilot_hovers_a_helicopter_30_m_up() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(2000.0, 1.0, 2000.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let spec = helicopter();
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        p.set_ai_pilot(id, true);
        let mut pilot = crate::heli_pilot::HeliPilot::new(
            crate::tuning::PilotTuning::DEFAULT,
            &spec.tuning.flight.unwrap(),
        );
        for _ in 0..(25.0 / DT) as usize {
            let m = p.vehicle_transform(id).unwrap();
            let (_, turn, at) = m.to_scale_rotation_translation();
            let g = p.ground_under(id, at);
            pilot.sense(at, turn, p.vehicle_velocity(id), g, DT);
            let stick = pilot.hover(30.0, true);
            p.pilot_helicopter(id, stick);
            p.step(DT);
        }
        let y = p.vehicle_transform(id).unwrap().w_axis.y;
        assert!((y - 30.0).abs() < 0.1, "at {y}");
        assert!(p.vehicle_velocity(id).length() < 1.0);
        p.fly(id, 0.0);
        p.set_driver(id, None);
        for _ in 0..(2.0 / DT) as usize {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        let v = p.vehicle_velocity(id);
        assert!(v.y < -1.0 && v.with_y(0.0).length() > 1.0, "{v}");
    }

    #[test]
    fn a_helicopter_strafes_to_its_right() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(2000.0, 1.0, 2000.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let spec = helicopter();
        let top = spec.tuning.flight.unwrap().sideways;
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        let flown = VehicleControls::default();
        p.fly(id, 1.0);
        for _ in 0..600 {
            p.drive(id, flown);
            p.step(DT);
        }
        p.fly(id, 0.0);
        p.strafe(id, 1.0);
        for _ in 0..600 {
            p.drive(id, flown);
            p.step(DT);
        }
        let v = p.vehicle_velocity(id);
        let right = p
            .vehicle_transform(id)
            .unwrap()
            .transform_vector3(Vec3::NEG_X)
            .with_y(0.0)
            .normalize();
        let across = v.dot(right);
        assert!(
            across > 0.6 * top && across < 1.1 * top,
            "slides at {v} of {top}"
        );
    }

    // A boat that hits something loses its roll (`CollisionStabilization`
    // 1, the 360 record's default; 0x8219A7xx); afloat and clear of
    // things it rolls on as its springs let it.
    #[test]
    fn a_boat_that_hits_something_stops_rolling() {
        let rolled = |wall: bool, stabilization: f32| {
            let mut p = Physics::new();
            p.set_water(0.0);
            // On still water: the waves' own roll is not what is measured.
            p.waves = false;
            if wall {
                let block = CollisionShape::cuboid(Vec3::new(20.0, 5.0, 1.0));
                p.add_static(
                    StaticKey::Cell(1),
                    &block,
                    Vec3::new(0.0, 0.0, 4.5),
                    Quat::IDENTITY,
                );
            }
            let mut spec = boat();
            spec.tuning.boat = Some(BoatTuning {
                float: BoatFloat {
                    stabilization,
                    ..BoatFloat::DEFAULT
                },
                ..BOAT
            });
            let id = p.add_vehicle(&spec, Vec3::new(0.0, -0.5, 0.0), 0.0);
            for _ in 0..120 {
                p.drive(id, VehicleControls::default());
                p.step(DT);
            }
            // Rolling hard and driven at 8 m/s into the wall's face half a
            // metre ahead; a sixth of a second on.
            let v = p.vehicle_velocity(id);
            p.set_vehicle_velocity(id, v.with_z(8.0));
            let h = p.vehicles[id.0].as_ref().unwrap().controller.chassis;
            p.world
                .bodies
                .get_mut(h)
                .unwrap()
                .set_angvel(vector(Vec3::Z * 2.0), true);
            for _ in 0..10 {
                p.drive(id, VehicleControls::default());
                p.step(DT);
            }
            let m = p.vehicle_transform(id).unwrap();
            vec3(p.world.bodies.get(h).unwrap().angvel())
                .dot(m.transform_vector3(Vec3::Z))
                .abs()
        };
        let (open, hit, unheld) = (rolled(false, 1.0), rolled(true, 1.0), rolled(true, 0.0));
        assert!(hit < 0.35 * open, "rolls {hit} after the hit, {open} clear");
        assert!(hit < 0.5 * unheld, "rolls {hit}, {unheld} without it");
    }

    // The 360 code's noise is smooth and stays within 0 to 1, a
    // helicopter's phase within 0 to 1, and its turbulence is nothing with
    // its rotor stopped or a second on the ground, at most 8 degrees x 3
    // across (0x828566B0, 0x821A2F00).
    #[test]
    fn helicopter_turbulence_shakes_only_in_the_air_with_its_rotor_turning() {
        let mut last = noise(0.0);
        for i in 1..20_000 {
            let n = noise(i as f32 * 0.01 - 50.0);
            assert!((0.0..=1.0).contains(&n), "{n}");
            assert!((n - last).abs() < 0.05, "smooth: {last} to {n}");
            last = n;
        }
        // At whole steps the gradient adds nothing: 0.5.
        assert_eq!(noise(7.0), 0.5);
        for id in 0..500 {
            assert!((0.0..1.0).contains(&turbulence_phase(id)));
        }
        assert_ne!(turbulence_phase(1), turbulence_phase(2));
        assert_eq!(turbulence(0.3, 12.0, 0.0, 1.0, 0.0), (0.0, 0.0));
        assert_eq!(turbulence(0.3, 12.0, 1.0, 0.0, 1.0), (0.0, 0.0));
        let most = 8f32.to_radians();
        let (mut big_a, mut big_b) = (0.0f32, 0.0f32);
        for i in 0..6000 {
            let (a, b) = turbulence(0.3, i as f32 / 60.0, 1.0, 1.0, 0.0);
            assert!(a.abs() <= most && b.abs() <= 3.0 * most);
            big_a = big_a.max(a.abs());
            big_b = big_b.max(b.abs());
        }
        assert!(big_a > 0.1 * most && big_b > big_a, "{big_a} {big_b}");
        // Half a second on the ground, half as much.
        let (a, b) = turbulence(0.3, 5.0, 1.0, 0.0, 0.5);
        let (a1, b1) = turbulence(0.3, 5.0, 1.0, 1.0, 0.0);
        assert!((a - a1 * 0.5).abs() < 1e-6 && (b - b1 * 0.5).abs() < 1e-6);
    }

    /// A car with a turret and a gun on bodies of their own: chassis
    /// 30 t, turret 3 t, gun 80 kg.
    pub(super) fn gun_tank() -> VehicleSpec {
        let cube = |lo: Vec3, hi: Vec3| {
            let mut v = Vec::new();
            for x in [lo.x, hi.x] {
                for y in [lo.y, hi.y] {
                    for z in [lo.z, hi.z] {
                        v.push(Vec3::new(x, y, z));
                    }
                }
            }
            v
        };
        VehicleSpec {
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: vec![cube(Vec3::new(-1.0, 1.6, -1.0), Vec3::new(1.0, 2.4, 1.0))].into(),
            turret_mass: Some(crate::vehicle::Chassis {
                mass: 3000.0,
                inertia: Mat3::from_diagonal(Vec3::new(2000.0, 2500.0, 1000.0)),
                centre_of_mass: Vec3::new(0.0, 2.0, 0.0),
            }),
            gun_body: Some(crate::vehicle::GunBody {
                shapes: vec![cube(Vec3::new(-0.1, 1.9, 1.1), Vec3::new(0.1, 2.1, 4.0))].into(),
                mass: crate::vehicle::Chassis {
                    mass: 80.0,
                    inertia: Mat3::from_diagonal(Vec3::new(60.0, 60.0, 0.5)),
                    centre_of_mass: Vec3::new(0.0, 2.0, 2.0),
                },
            }),
            gun_pivot: Some(Vec3::new(0.0, 2.0, 1.0)),
            pivot: Some(Vec3::new(0.0, 2.0, 0.0)),
            mass: 30000.0,
            tuning: crate::tuning::VehicleTuning {
                turret: Some(crate::tuning::TurretTuning {
                    main: true,
                    yaw_speed: 1.0,
                    yaw_accel: 20.0,
                    pitch: (-0.1, 0.3),
                    pitch_speed: 1.0,
                    pitch_accel: 20.0,
                    yaw: None,
                }),
                ..car().tuning
            },
            ..car()
        }
    }

    // A hinged part is sized against its chassis (0x82273E48): its mass a
    // hundredth of the chassis's, its inertia its record's scaled to a
    // tenth of the chassis's mass (then clipped). The M1A2's turret record
    // (6100.8 kg) on its 32,000 kg chassis: 320 kg, as Xenia tank3b read
    // (inverse mass 1/320). A chassis under 1e-4 kg leaves the record.
    #[test]
    fn a_hinged_part_is_a_hundredth_of_its_chassis() {
        let record = crate::vehicle::Chassis {
            mass: 6100.8,
            inertia: Mat3::from_diagonal(Vec3::new(9000.0, 12000.0, 8000.0)),
            centre_of_mass: Vec3::new(0.0, 2.0, 0.5),
        };
        let h = hinge_body(record, 32_000.0);
        assert!((h.mass - 320.0).abs() < 1e-3, "{}", h.mass);
        assert_eq!(h.centre_of_mass, record.centre_of_mass);
        let want = clip_inertia(record.inertia * (3200.0 / 6100.8));
        assert!((h.inertia.col(0) - want.col(0)).length() < 1e-2);
        assert_eq!(hinge_body(record, 0.0).mass, 6100.8);
    }

    // A turret on its own body follows the angle asked on its hinge's
    // motor (20 x the angle to go, a second; 0x82273F90): asked to move at
    // 1 rad/s it keeps up a twentieth of a second behind, and turns the
    // hull it sits on hardly at all.
    #[test]
    fn a_vehicle_s_mass_is_its_bodies_together_and_none_while_held() {
        // 0x82182418: every body's mass summed; 0 once one does not move.
        let mut p = Physics::new();
        let id = p.add_vehicle(&gun_tank(), Vec3::new(0.0, 0.5, 0.0), 0.0);
        // The test fixture `gun_tank` (not the M1A2): its turret and gun
        // each a hundredth of its own 30,000 kg chassis ([`hinge_body`],
        // 0x82273E48), not their records' mass. The real M1A2's chassis is
        // its template's `Mass`, 32,000 kg (0x82182848), so 320 + 320.
        let m = p.vehicle_mass(id).unwrap();
        assert!((m - 30_600.0).abs() < 1.0, "{m}");
        p.hold_vehicle(id, true);
        assert_eq!(p.vehicle_mass(id), Some(0.0));
        p.hold_vehicle(id, false);
        assert!((p.vehicle_mass(id).unwrap() - 30_600.0).abs() < 1.0);
        // A car alone: its chassis.
        let alone = p.add_vehicle(&car(), Vec3::new(10.0, 0.5, 0.0), 0.0);
        assert!((p.vehicle_mass(alone).unwrap() - car().mass).abs() < 1.0);
        assert_eq!(p.vehicle_mass(VehicleId(99)), None);
    }

    /// Her camera's ball passes through all of the tank she drives: its
    /// hull and its turret on a body of its own (playtest 2026-11-14: the
    /// camera of the M551, which turns about a point inside its turret,
    /// sat inside the tank). Another vehicle still stops it.
    #[test]
    fn the_camera_passes_through_her_own_tank_s_turret() {
        let mut p = Physics::new();
        let id = p.add_vehicle(&gun_tank(), Vec3::new(0.0, 0.5, 0.0), 0.0);
        p.step(1.0 / 60.0);
        let at = p.vehicle_transform(id).unwrap();
        // From behind it at the turret's height, toward it.
        let from = at.transform_point3(Vec3::new(0.0, 2.0, -6.0));
        let ahead = at.transform_vector3(Vec3::Z);
        assert_eq!(p.cast_sphere(from, ahead, 12.0, 0.2, Some(id)), None);
        let d = p.cast_sphere(from, ahead, 12.0, 0.2, None).unwrap();
        assert!(d > 4.0 && d < 5.2, "{d}");
    }

    /// A rider's way out (0x8229AC90) passes through her own vehicle and
    /// is blocked by another parked beside it, even where a ray along
    /// the capsule's middle would pass over that one's roof.
    #[test]
    fn a_way_out_is_her_capsule_past_her_own_vehicle() {
        let mut p = Physics::new();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.5, 0.0), 0.0);
        p.step(1.0 / 60.0);
        let at = p.vehicle_transform(id).unwrap();
        let seat = at.transform_point3(Vec3::ZERO);
        let side = at.transform_vector3(Vec3::X);
        let out = seat + side * 3.0;
        let span = (0.6, 1.8);
        assert!(!p.capsule_blocked_past(seat, out, 0.4, span, Some(id)));
        // Where she sits, her own car counted, she meets it.
        assert!(p.capsule_blocked_past(seat, seat, 0.4, span, None));
        // Another car 3 m off to that side: the way is blocked.
        let other = p.add_vehicle(&car(), seat + side * 3.0 + Vec3::Y * 0.5, 0.0);
        p.step(1.0 / 60.0);
        assert!(p.vehicle_transform(other).is_some());
        assert!(p.capsule_blocked_past(seat, out, 0.4, span, Some(id)));
        // The other way is clear.
        assert!(!p.capsule_blocked_past(seat, seat - side * 3.0, 0.4, span, Some(id)));
    }

    /// A shot from a tank's own gun passes through all of it: its hull,
    /// and its turret and gun on bodies of their own (playtest 11-12: a
    /// hijacked tank's shell burst in its own barrel). Anything else
    /// still stops it.
    #[test]
    fn a_shot_from_its_own_gun_passes_through_its_turret_and_gun() {
        let mut p = Physics::new();
        let id = p.add_vehicle(&gun_tank(), Vec3::new(0.0, 0.5, 0.0), 0.0);
        p.step(1.0 / 60.0);
        let at = p.vehicle_transform(id).unwrap();
        // From inside the barrel, along it, and from the turret's middle.
        let barrel = at.transform_point3(Vec3::new(0.0, 2.0, 1.5));
        let ahead = at.transform_vector3(Vec3::Z);
        let middle = at.transform_point3(Vec3::new(0.0, 2.0, 0.0));
        assert!(
            p.cast_ray(barrel, ahead, 10.0).is_some(),
            "its gun is there"
        );
        assert_eq!(p.cast_ray_past(barrel, ahead, 10.0, id), None);
        assert_eq!(p.cast_ray_past(middle, ahead, 10.0, id), None);
        // Another vehicle ahead is met, from inside its own hull.
        let other = p.add_vehicle(&car(), at.transform_point3(Vec3::new(0.0, 0.0, 8.0)), 0.0);
        p.step(1.0 / 60.0);
        // Half a metre under the other's roof.
        let over = p.vehicle_transform(other).unwrap().w_axis.truncate() + Vec3::Y * 5.0;
        let roof = over.y - p.cast_ray(over, Vec3::NEG_Y, 20.0).unwrap().0;
        let hull = at.transform_point3(Vec3::ZERO).with_y(roof - 0.5);
        let hit = p.cast_ray_past(hull, ahead, 20.0, id);
        assert!(
            hit.is_some_and(|(t, _)| t > 4.0 && t < 10.0),
            "{hit:?} {other:?}"
        );
    }

    #[test]
    fn a_vehicle_shoved_through_its_centre_moves_without_turning() {
        // 0x8216DCC8 -> 0x8262AB60: a linear impulse on the chassis body.
        let mut p = Physics::new();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 5.0, 0.0), 0.0);
        let mass = p.vehicle_mass(id).unwrap();
        let before = p.vehicle_velocity(id);
        p.impulse_vehicle(id, Vec3::new(mass * 2.0, 0.0, 0.0));
        let gained = p.vehicle_velocity(id) - before;
        assert!((gained.x - 2.0).abs() < 1e-3, "{gained:?}");
        assert!(p.vehicle_spin(id).length() < 1e-4);
        // At a point off its centre it also turns.
        let m = p.vehicle_transform(id).unwrap();
        p.push_vehicle(
            id,
            Vec3::new(mass, 0.0, 0.0),
            m.transform_point3(Vec3::new(0.0, 0.0, 2.0)),
        );
        assert!(p.vehicle_spin(id).length() > 1e-3);
    }

    #[test]
    fn a_sleeping_gun_wakes_only_when_its_pitch_asked_moves_fast_enough() {
        // 0x82275608: a sleeping gun's body is woken only when its pitch
        // speed squared is over 0.005 (about 0.07 radians a second).
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let spec = gun_tank();
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.5, 0.0), 0.0);
        for _ in 0..60 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        let v = p.vehicles[id.0].as_ref().unwrap();
        let h = v.hinge.as_ref().unwrap();
        let bodies = [v.controller.chassis, h.body, h.gun.as_ref().unwrap().body];
        let gun = bodies[2];
        for b in bodies {
            p.world.bodies[b].sleep();
        }
        let start = p.gun_pitch(id).unwrap();
        // Raised at 0.03 radians a second: it sleeps on, where it was (for
        // 12 steps: this car's hull wakes itself every step, and rapier
        // wakes the rest of its island from it some 18 steps on).
        let mut pitch = 0.0;
        for _ in 0..12 {
            pitch += 0.03 * DT;
            p.aim_gun(id, pitch);
            p.step(DT);
        }
        assert!(p.world.bodies[gun].is_sleeping(), "woken at 0.03 rad/s");
        assert!((p.gun_pitch(id).unwrap() - start).abs() < 1e-4);
        // Raised at 0.3 radians a second: woken, it follows.
        for _ in 0..30 {
            pitch += 0.3 * DT;
            p.aim_gun(id, pitch);
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        assert!(
            !p.world.bodies[gun].is_sleeping(),
            "still asleep at 0.3 rad/s"
        );
        let up = p.gun_pitch(id).unwrap() - start;
        assert!(up > 0.1, "rose {up}");
    }

    #[test]
    fn a_turret_s_gun_on_its_own_body_tilts_to_the_pitch_asked() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let cube = |lo: Vec3, hi: Vec3| {
            let mut v = Vec::new();
            for x in [lo.x, hi.x] {
                for y in [lo.y, hi.y] {
                    for z in [lo.z, hi.z] {
                        v.push(Vec3::new(x, y, z));
                    }
                }
            }
            v
        };
        let spec = VehicleSpec {
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: vec![cube(Vec3::new(-1.0, 1.6, -1.0), Vec3::new(1.0, 2.4, 1.0))].into(),
            turret_mass: Some(crate::vehicle::Chassis {
                mass: 3000.0,
                inertia: Mat3::from_diagonal(Vec3::new(2000.0, 2500.0, 1000.0)),
                centre_of_mass: Vec3::new(0.0, 2.0, 0.0),
            }),
            gun_body: Some(crate::vehicle::GunBody {
                shapes: vec![cube(Vec3::new(-0.1, 1.9, 1.1), Vec3::new(0.1, 2.1, 4.0))].into(),
                mass: crate::vehicle::Chassis {
                    mass: 80.0,
                    inertia: Mat3::from_diagonal(Vec3::new(60.0, 60.0, 0.5)),
                    centre_of_mass: Vec3::new(0.0, 2.0, 2.0),
                },
            }),
            gun_pivot: Some(Vec3::new(0.0, 2.0, 1.0)),
            pivot: Some(Vec3::new(0.0, 2.0, 0.0)),
            mass: 30000.0,
            tuning: crate::tuning::VehicleTuning {
                turret: Some(crate::tuning::TurretTuning {
                    main: true,
                    yaw_speed: 1.0,
                    yaw_accel: 20.0,
                    pitch: (-0.1, 0.3),
                    pitch_speed: 1.0,
                    pitch_accel: 20.0,
                    yaw: None,
                }),
                ..car().tuning
            },
            ..car()
        };
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.5, 0.0), 0.0);
        for _ in 0..60 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        assert!(
            p.gun_pitch(id).unwrap().abs() < 0.02,
            "{:?}",
            p.gun_pitch(id)
        );
        // Asked up 0.2: it gets there, the muzzle up.
        p.aim_gun(id, 0.2);
        for _ in 0..60 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        let up = p.gun_pitch(id).unwrap();
        assert!((up - 0.2).abs() < 0.02, "{up}");
        // Asked past its `MaxPitch`, it stops there.
        p.aim_gun(id, 0.8);
        for _ in 0..90 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        let top = p.gun_pitch(id).unwrap();
        assert!((top - 0.3).abs() < 0.03, "{top}");
        assert_eq!(p.gun_target(id), Some(0.8));
        // It turns with its turret.
        p.turn_turret(id, 1.0);
        for _ in 0..120 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        assert!((p.gun_pitch(id).unwrap() - 0.3).abs() < 0.03);
    }

    // A turret on its own body is turned by the 360's turret action
    // (0x821A65D0): left alone until first asked; asked a whole radian at
    // once, it speeds up no faster than its `MaxYawAccel`, turns no faster
    // than its `MaxYawSpeed`, and settles on the angle asked, the hull
    // left as it was.
    #[test]
    fn a_sleeping_turret_wakes_only_when_asked_more_than_its_threshold_off() {
        // 0x821A64B8: a sleeping turret's body is woken only when the angle
        // asked is more than sqrt(0.001) radians (1.8 degrees) off.
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let mut block = Vec::new();
        for x in [-1.0, 1.0] {
            for y in [1.6, 2.4] {
                for z in [-1.0, 2.0] {
                    block.push(Vec3::new(x, y, z));
                }
            }
        }
        let spec = VehicleSpec {
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: vec![block].into(),
            turret_mass: Some(crate::vehicle::Chassis {
                mass: 3000.0,
                inertia: Mat3::from_diagonal(Vec3::new(2000.0, 2500.0, 1000.0)),
                centre_of_mass: Vec3::new(0.0, 2.0, 0.3),
            }),
            pivot: Some(Vec3::new(0.0, 2.0, 0.0)),
            mass: 30000.0,
            tuning: crate::tuning::VehicleTuning {
                turret: Some(crate::tuning::TurretTuning {
                    main: true,
                    yaw_speed: 0.5,
                    yaw_accel: 2.0,
                    pitch: (-0.1, 0.3),
                    pitch_speed: 1.0,
                    pitch_accel: 20.0,
                    yaw: None,
                }),
                ..car().tuning
            },
            ..car()
        };
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.5, 0.0), 0.0);
        for _ in 0..60 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        let start = p.turret_yaw(id).unwrap();
        let v = p.vehicles[id.0].as_ref().unwrap();
        let (chassis, turret) = (v.controller.chassis, v.hinge.as_ref().unwrap().body);
        p.turn_turret(id, start);
        p.world.bodies[chassis].sleep();
        p.world.bodies[turret].sleep();
        let asleep = |p: &Physics| p.world.bodies[turret].is_sleeping();
        // 1.5 degrees off: it sleeps on.
        for _ in 0..30 {
            p.turn_turret(id, start + 1.5f32.to_radians());
            p.step(DT);
        }
        assert!(asleep(&p), "woken 1.5 degrees off");
        assert!((p.turret_yaw(id).unwrap() - start).abs() < 1e-4);
        // 2.5 degrees off: woken, it turns there.
        for _ in 0..120 {
            p.turn_turret(id, start + 2.5f32.to_radians());
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        let turned = (p.turret_yaw(id).unwrap() - start).to_degrees();
        assert!(turned > 1.5, "turned {turned} degrees");
    }

    #[test]
    fn a_frame_is_stepped_as_the_360_steps_it() {
        // 0x82152E20: n = trunc(dt x 59.999996 + 0.99) held to 1..=3.
        assert_eq!(frame_steps(0.0005), (0, 0.0));
        assert_eq!(frame_steps(1.0 / 60.0).0, 1);
        assert_eq!(frame_steps(1.0 / 120.0), (1, 1.0 / 120.0));
        let (n, each) = frame_steps(1.0 / 30.0);
        assert_eq!(n, 2);
        assert!((each - 1.0 / 60.0).abs() < 1e-7);
        assert_eq!(frame_steps(0.02).0, 2);
        assert_eq!(frame_steps(0.04).0, 3);
        assert_eq!(frame_steps(0.2).0, 3);
        // Xenia's phys7b-d frames: 0.0472 s and 0.0342 s, three substeps
        // of a third each; 0.100 s, held to three.
        let (n, each) = frame_steps(0.047);
        assert_eq!(n, 3);
        assert!((each - 0.047 / 3.0).abs() < 1e-7);
        assert_eq!(frame_steps(0.0342).0, 3);
        let (n, each) = frame_steps(0.1);
        assert_eq!(n, 3);
        assert!((each - 0.1 / 3.0).abs() < 1e-7);
        // A frame of 1/30 s moves a falling body as two steps of 1/60 do.
        let fall = |frame: bool| {
            let mut p = Physics::new();
            let id = p.add_vehicle(&car(), Vec3::new(0.0, 100.0, 0.0), 0.0);
            for _ in 0..30 {
                if frame {
                    p.step_frame(1.0 / 30.0);
                } else {
                    p.step(1.0 / 60.0);
                    p.step(1.0 / 60.0);
                }
            }
            p.vehicle_transform(id).unwrap().w_axis.y
        };
        assert_eq!(fall(true), fall(false));
    }

    /// A shell's ray that meets a tank's turret or its gun, bodies of their
    /// own, names the tank as one that meets its hull does (0x82296940
    /// posts to the object the struck body is a part of). A ray told to
    /// skip the tank passes all of them (0x821642E8; that a tank's own
    /// round is told to skip the tank is inferred).
    #[test]
    fn a_ray_on_a_turret_or_gun_of_its_own_body_names_its_vehicle() {
        let mut p = Physics::new();
        let id = p.add_vehicle(&gun_tank(), Vec3::ZERO, 0.0);
        p.step(DT);
        assert_eq!(p.vehicles[id.0].as_ref().unwrap().bodies().count(), 3);
        // From its side: the hull, the turret, and the gun out ahead.
        for at in [
            Vec3::new(0.0, 0.8, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(0.0, 2.0, 3.0),
        ] {
            let from = at + Vec3::X * 20.0;
            let hit = p.cast_ray_vehicle(from, Vec3::NEG_X, 40.0, None);
            assert_eq!(hit.map(|h| h.1), Some(Some(id)), "{at}: {hit:?}");
            assert_eq!(p.cast_ray_vehicle(from, Vec3::NEG_X, 40.0, Some(id)), None);
        }
    }

    #[test]
    fn a_turret_on_its_own_body_turns_as_the_360_action_turns_it() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let mut block = Vec::new();
        for x in [-1.0, 1.0] {
            for y in [1.6, 2.4] {
                for z in [-1.0, 2.0] {
                    block.push(Vec3::new(x, y, z));
                }
            }
        }
        let spec = VehicleSpec {
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: vec![block].into(),
            turret_mass: Some(crate::vehicle::Chassis {
                mass: 3000.0,
                inertia: Mat3::from_diagonal(Vec3::new(2000.0, 2500.0, 1000.0)),
                centre_of_mass: Vec3::new(0.0, 2.0, 0.3),
            }),
            pivot: Some(Vec3::new(0.0, 2.0, 0.0)),
            mass: 30000.0,
            tuning: crate::tuning::VehicleTuning {
                turret: Some(crate::tuning::TurretTuning {
                    main: true,
                    yaw_speed: 0.5,
                    yaw_accel: 2.0,
                    pitch: (-0.1, 0.3),
                    pitch_speed: 1.0,
                    pitch_accel: 20.0,
                    yaw: None,
                }),
                ..car().tuning
            },
            ..car()
        };
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.5, 0.0), 0.0);
        for _ in 0..60 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        assert!(p.turret_yaw(id).unwrap().abs() < 0.01);
        let heading = |p: &Physics| {
            let f = p.vehicle_transform(id).unwrap().transform_vector3(Vec3::Z);
            f.x.atan2(f.z)
        };
        let before = heading(&p);
        let (mut last, mut fastest, mut early) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..360 {
            p.turn_turret(id, 1.0);
            p.drive(id, VehicleControls::default());
            p.step(DT);
            let yaw = p.turret_yaw(id).unwrap();
            let rate = (yaw - last) / DT;
            fastest = fastest.max(rate);
            if i < 6 {
                early = early.max(rate);
            }
            last = yaw;
        }
        assert!(early < 2.0 * 0.1 + 0.05, "sped up to {early} in 0.1 s");
        assert!(fastest < 0.5 + 0.03, "turned at {fastest}");
        assert!(fastest > 0.45, "turned at {fastest}");
        assert!((last - 1.0).abs() < 0.02, "at {last}");
        assert!((heading(&p) - before).abs() < 0.05, "hull turned");
    }

    // The seam between a flat ramp face's two triangles is no wall: a low
    // car over it at speed lost half of it in one step and flipped (the
    // PMC's bridge, playtest 2026-12-17). A fixed wall still stops it from
    // either side.
    #[test]
    fn a_ramps_seams_do_not_stop_a_car() {
        // A road, then a ramp up in three flat faces, each two triangles.
        let mut v = Vec::new();
        let mut t = Vec::new();
        for (z, y) in [
            (-60.0, 0.0),
            (0.0, 0.0),
            (2.3, 0.4),
            (5.4, 1.4),
            (8.9, 2.2),
            (12.0, 2.5),
            (80.0, 2.5),
        ] {
            let n = v.len() as u32;
            v.extend([Vec3::new(-7.5, y, z), Vec3::new(7.5, y, z)]);
            if n > 0 {
                t.extend([[n - 2, n, n + 1], [n - 2, n + 1, n - 1]]);
            }
        }
        let ramp = CollisionShape::mesh(&v, &t).unwrap();
        let body: Vec<Vec3> = (0..8)
            .map(|i| {
                Vec3::new(
                    [-1.05, 1.05][i & 1],
                    [0.3, 0.87][i >> 1 & 1],
                    [-2.34, 2.39][i >> 2 & 1],
                )
            })
            .collect();
        let spec = VehicleSpec {
            shapes: vec![body].into(),
            ..car()
        };
        let mut worst = (0.0f32, 0.0, 0.0);
        for speed in [26.0, 29.0, 32.0, 35.0] {
            for lane in -5..=5 {
                let mut p = Physics::new();
                p.add_static(StaticKey::Object(1), &ramp, Vec3::ZERO, Quat::IDENTITY);
                let x = lane as f32;
                let id = p.add_vehicle(&spec, Vec3::new(x, 0.1, -20.0), 0.0);
                for _ in 0..60 {
                    p.drive(id, VehicleControls::default());
                    p.step(DT);
                }
                p.set_vehicle_velocity(id, Vec3::Z * speed);
                let mut last = speed;
                for _ in 0..60 {
                    p.drive(id, VehicleControls::default());
                    p.step(DT);
                    let now = p.vehicle_velocity(id).length();
                    if last - now > worst.0 {
                        worst = (last - now, speed, x);
                    }
                    last = now;
                }
            }
        }
        assert!(worst.0 < 4.0, "lost, at speed, in lane: {worst:?}");
    }

    // A car's bumper (flags 0x28, layer 11) shoves a box lower than its
    // body, stops at a fixed prop, and goes through a building's kerb
    // (0x82164A58's row for 11).
    #[test]
    fn a_bumper_meets_props_and_neither_ground_nor_buildings() {
        let block = |y: [f32; 2], z: [f32; 2]| -> Vec<Vec3> {
            (0..8)
                .map(|i| Vec3::new([-0.9, 0.9][i & 1], y[i >> 1 & 1], z[i >> 2 & 1]))
                .collect()
        };
        // Its body from 0.9 m up, its bumper from 0.2, sunk into the ground
        // or not.
        let spec = |low: f32| VehicleSpec {
            shapes: vec![
                block([0.9, 1.4], [-2.0, 2.0]),
                block([low, 0.7], [-2.2, 2.2]),
            ]
            .into(),
            bumpers: vec![1].into(),
            ..car()
        };
        // How far it rolls at 6 m/s for a second at a wall 0.4 m high
        // 5 m on, as a body of `preset`.
        let slab = CollisionShape::mesh(
            &[
                Vec3::new(-3.0, 0.0, 5.0),
                Vec3::new(3.0, 0.0, 5.0),
                Vec3::new(3.0, 0.4, 5.0),
                Vec3::new(-3.0, 0.4, 5.0),
            ],
            &[[0, 1, 2], [0, 2, 3], [0, 2, 1], [0, 3, 2]],
        )
        .unwrap();
        let goes = |preset| {
            let mut p = Physics::new();
            let id = p.add_vehicle(&spec(0.2), Vec3::Y * 0.02, 0.0);
            p.add_static_as(
                StaticKey::Object(7),
                &slab,
                Vec3::ZERO,
                Quat::IDENTITY,
                preset,
            );
            let h = p.vehicles[id.0].as_ref().unwrap().controller.chassis;
            let b = p.world.bodies.get_mut(h).unwrap();
            b.set_gravity_scale(0.0, true);
            b.set_linvel(vector(Vec3::Z * 6.0), true);
            for _ in 0..60 {
                p.step(DT);
            }
            p.vehicle_transform(id).unwrap().w_axis.z
        };
        assert!(goes(Preset::Building) > 4.0, "a kerb goes under it");
        assert!(goes(Preset::Prop) < 3.2, "a prop stops it");
        assert!(goes(Preset::LooseProp) < 3.2, "a loose one's does too");
    }

    // A vehicle's flags 0x28 hull shape (layer 11) is no path obstacle
    // (0x822E6FD8's mask), its others are; the car still bumps into both.
    #[test]
    fn a_path_sweep_misses_a_vehicles_shape_on_a_layer_it_doesnt_see() {
        let block = |x: f32| {
            let mut v = Vec::new();
            for dx in [-0.5, 0.5] {
                for y in [0.5, 1.5] {
                    for z in [-1.0, 1.0] {
                        v.push(Vec3::new(x + dx, y, z));
                    }
                }
            }
            v
        };
        let spec = VehicleSpec {
            shapes: vec![block(0.0), block(6.0)].into(),
            path_unseen: vec![1].into(),
            bumpers: Default::default(),
            walk: Default::default(),
            ..car()
        };
        let mut p = Physics::new();
        let id = p.add_vehicle(&spec, Vec3::ZERO, 0.0);
        p.hold_vehicle(id, true);
        p.step(DT);
        let at = p.vehicle_transform(id).unwrap();
        let across = |x: f32| {
            let x = at.transform_point3(Vec3::new(x, 1.0, 0.0));
            p.sweep_obstacle(
                x - Vec3::Z * 5.0,
                x + Vec3::Z * 5.0,
                Vec3::new(0.1, 0.1, 0.05),
                None,
            )
        };
        assert!(across(0.0).is_some(), "the seen shape is met");
        assert!(across(6.0).is_none(), "the unseen one isn't");
        let ray = |x: f32| {
            let x = at.transform_point3(Vec3::new(x, 1.0, 0.0));
            p.cast_ray(x - Vec3::Z * 5.0, Vec3::Z, 10.0)
        };
        assert!(ray(6.0).is_some(), "but it is still solid");
    }

    // A path search sizes a vehicle up by all its bodies (0x82182E90): a
    // sweep low past the hull meets it, and the box takes in the turret's
    // block up to 4 m, turned a quarter left out to its left.
    #[test]
    fn a_vehicles_path_box_takes_in_its_turret() {
        let mut p = Physics::new();
        let mut block = Vec::new();
        for x in [-0.5, 0.5] {
            for y in [3.0, 4.0] {
                for z in [1.0, 3.0] {
                    block.push(Vec3::new(x, y, z));
                }
            }
        }
        let spec = VehicleSpec {
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: vec![block].into(),
            pivot: Some(Vec3::new(0.0, 3.0, 0.0)),
            ..car()
        };
        let id = p.add_vehicle(&spec, Vec3::ZERO, 0.0);
        p.hold_vehicle(id, true);
        p.turn_turret(id, std::f32::consts::FRAC_PI_2);
        p.step(DT);
        let hull = p.vehicle_transform(id).unwrap();
        let low = hull.transform_point3(Vec3::Y * 0.5).y;
        let o = p
            .sweep_obstacle(
                Vec3::new(-10.0, low, 0.0),
                Vec3::new(10.0, low, 0.0),
                Vec3::new(0.2, 0.2, 0.05),
                None,
            )
            .expect("meets the hull");
        assert!(o.max.y > 3.9, "box top {}", o.max.y);
        assert!(
            o.max.x > 2.9 || o.min.x < -2.9,
            "box {} .. {}",
            o.min,
            o.max
        );
    }

    // A turret's colliders turn with it ([`Physics::turn_turret`]): a
    // block on its front, turned a quarter left, is hit from above on its
    // left and no longer ahead.
    #[test]
    fn a_turrets_colliders_turn_with_it() {
        let mut p = Physics::new();
        let mut block = Vec::new();
        for x in [-0.5, 0.5] {
            for y in [3.0, 4.0] {
                for z in [1.0, 3.0] {
                    block.push(Vec3::new(x, y, z));
                }
            }
        }
        let spec = VehicleSpec {
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: vec![block].into(),
            pivot: Some(Vec3::new(0.0, 3.0, 0.0)),
            ..car()
        };
        let id = p.add_vehicle(&spec, Vec3::ZERO, 0.0);
        p.hold_vehicle(id, true);
        p.step(DT);
        let down =
            |p: &Physics, x: f32, z: f32| p.cast_ray(Vec3::new(x, 10.0, z), Vec3::NEG_Y, 20.0);
        assert!(down(&p, 0.0, 2.0).is_some_and(|(d, _)| (d - 6.0).abs() < 0.1));
        assert!(down(&p, 2.0, 0.0).is_none_or(|(d, _)| d > 6.5));
        p.turn_turret(id, std::f32::consts::FRAC_PI_2);
        p.step(DT);
        assert!(down(&p, 2.0, 0.0).is_some_and(|(d, _)| (d - 6.0).abs() < 0.1));
        assert!(down(&p, 0.0, 2.0).is_none_or(|(d, _)| d > 6.5));
    }

    const DT: f32 = 1.0 / 60.0;

    // A prop's body falls at its template's gravity scale times the
    // world's 9.0 (OilCon020's gun box, 3.5: 31.5 m/s^2; its carbine,
    // 1.5: 13.5), clamped to +-10 as the 360 clamps it; one with none
    // falls at the world's.
    #[test]
    fn a_prop_body_falls_by_its_templates_gravity_scale() {
        assert_eq!(prop_gravity_scale(3.5), 3.5);
        assert_eq!(prop_gravity_scale(25.0), 10.0);
        assert_eq!(prop_gravity_scale(-25.0), -10.0);
        assert_eq!(prop_gravity_scale(f32::NAN), 1.0);
        let mut p = Physics::new();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.25), 28.0);
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 500.0, 0.0));
        let plain = p.add_debris(&piece, at(0.0), Vec3::ZERO, Vec3::ZERO);
        let carbine = p.add_debris(&piece, at(10.0), Vec3::ZERO, Vec3::ZERO);
        let gunbox = p.add_cargo(&piece, at(20.0));
        p.set_debris_gravity(carbine, 1.5);
        p.set_debris_gravity(gunbox, 3.5);
        // Goods are added asleep ([`Physics::add_cargo`]): this one woken,
        // and measured from rest.
        p.step(DT);
        p.wake_debris(gunbox);
        let start = p.debris_velocity(gunbox).unwrap().0.y;
        assert_eq!(start, 0.0);
        for _ in 0..29 {
            p.step(DT);
        }
        let fall = |id| -p.debris_velocity(id).unwrap().0.y / (30.0 * DT);
        assert!((fall(plain) - WORLD_GRAVITY).abs() < 0.2, "{}", fall(plain));
        assert!((fall(carbine) - 13.5).abs() < 0.3, "{}", fall(carbine));
        let gunbox_fall = -p.debris_velocity(gunbox).unwrap().0.y / (29.0 * DT);
        assert!((gunbox_fall - 31.5).abs() < 0.6, "{gunbox_fall}");
    }

    // Two blasts' pushes on a Phoenix rising from its launch, each topped
    // up per axis against the speed after the one before (0x8215BF38),
    // each sized per kg (the body's own mass, 0x8262C120): from (1.983,
    // 9.705, 1.930), (-2.927, 4.5, 3.418) leaves (-2.927, 0, +1.488); then
    // (-4.879, 7.5, 5.696), against x already going its way at -0.944,
    // leaves (-3.935, 0, +2.278); in all (-6.862, 0, +3.766).
    #[test]
    fn two_blast_pushes_top_up_one_after_the_other() {
        let start = Vec3::new(1.983, 9.705, 1.930);
        let one = top_up(Vec3::new(-2.927, 4.5, 3.418), start);
        assert!(
            (one - Vec3::new(-2.927, 0.0, 1.488)).length() < 1e-3,
            "{one}"
        );
        let mid = start + one;
        let two = top_up(Vec3::new(-4.879, 7.5, 5.696), mid);
        assert!(
            (two - Vec3::new(-3.935, 0.0, 2.278)).length() < 1e-3,
            "{two}"
        );
        let all = one + two;
        assert!(
            (all - Vec3::new(-6.862, 0.0, 3.766)).length() < 1e-3,
            "{all}"
        );
    }

    // A tank's `PhysicsPropertyGravityScaler` of 2 pulls it at twice the
    // world's gravity in the air, 18 m/s²; one with none at the world's
    // 9; the scale is clamped as a prop's.
    // A scaled tank's turret is a body of its own on a hinge, and is
    // pulled by the same scale as its chassis (0x821831B0 gives each of
    // the object's moving bodies the action): with no tracks, the whole
    // falls at 2 x 9.0 = 18.
    #[test]
    fn a_scaled_tanks_turret_falls_with_its_chassis() {
        let mut scaled = tank();
        let block = |lo: Vec3, hi: Vec3| {
            (0..8)
                .map(|i| {
                    Vec3::new(
                        if i & 1 == 0 { lo.x } else { hi.x },
                        if i & 2 == 0 { lo.y } else { hi.y },
                        if i & 4 == 0 { lo.z } else { hi.z },
                    )
                })
                .collect::<Vec<_>>()
        };
        scaled.turret_shapes =
            vec![block(Vec3::new(-1.0, 1.6, -1.0), Vec3::new(1.0, 2.4, 1.0))].into();
        scaled.turret_mass = Some(crate::vehicle::Chassis {
            mass: 3000.0,
            inertia: Mat3::from_diagonal(Vec3::new(2000.0, 2500.0, 1000.0)),
            centre_of_mass: Vec3::new(0.0, 2.0, 0.0),
        });
        scaled.pivot = Some(Vec3::new(0.0, 2.0, 0.0));
        scaled.tuning.turret = Some(crate::tuning::TurretTuning {
            main: true,
            yaw_speed: 1.0,
            yaw_accel: 20.0,
            pitch: (-0.1, 0.3),
            pitch_speed: 1.0,
            pitch_accel: 20.0,
            yaw: None,
        });
        scaled.tuning.gravity_scale = Some(2.0);
        let mut p = Physics::new();
        let id = p.add_vehicle_turned(&scaled, Vec3::new(0.0, 500.0, 0.0), Quat::IDENTITY);
        for _ in 0..30 {
            p.step(DT);
        }
        let fall = -p.vehicle_velocity(id).y / (30.0 * DT);
        assert!((fall - 18.0).abs() < 0.5, "{fall}");
    }

    // The tracks' pull off the ground (0x821A4F10): none with all six
    // points down (a tank on flat ground), in proportion to those off
    // (half off: half of it), and all of it in the air: (GravityFactor - 1)
    // x 6 x 1.5 m/s², 9 for the tanks' factor of 2.
    #[test]
    fn a_tracks_pull_grows_with_its_points_off_the_ground() {
        let down = Some(TrackContact {
            at: Vec3::ZERO,
            normal: Vec3::Y,
            start: Vec3::Y,
        });
        let mass = 1000.0;
        assert_eq!(track_air_pull(2.0, &[down; 6], mass), 0.0);
        let half = [down, down, down, None, None, None];
        assert!((track_air_pull(2.0, &half, mass) + 3.0 * 1.5 * mass).abs() < 1e-3);
        let air = [None; 6];
        assert!((track_air_pull(2.0, &air, mass) / mass + 9.0).abs() < 1e-4);
        // A factor of 1 pulls nothing, however many are off.
        assert_eq!(track_air_pull(1.0, &air, mass), 0.0);
    }

    #[test]
    fn a_scaled_tank_falls_at_twice_the_worlds_gravity() {
        assert_eq!(vehicle_gravity_scale(None), 1.0);
        assert_eq!(vehicle_gravity_scale(Some(2.0)), 2.0);
        assert_eq!(vehicle_gravity_scale(Some(40.0)), 10.0);
        let mut p = Physics::new();
        let mut scaled = tank();
        scaled.tuning.gravity_scale = Some(2.0);
        let plain = p.add_vehicle_turned(&tank(), Vec3::new(0.0, 500.0, 0.0), Quat::IDENTITY);
        let heavy = p.add_vehicle_turned(&scaled, Vec3::new(30.0, 500.0, 0.0), Quat::IDENTITY);
        for _ in 0..30 {
            p.step(DT);
        }
        let fall = |id| -p.vehicle_velocity(id).y / (30.0 * DT);
        assert!((fall(plain) - WORLD_GRAVITY).abs() < 0.3, "{}", fall(plain));
        assert!((fall(heavy) - 18.0).abs() < 0.5, "{}", fall(heavy));
    }

    // The 360's rigid push tops speed up rather than adding to it (Xenia
    // phys5, a Phoenix's death): rising at 9.094 m/s, the frag's push
    // (7.5 m/s each way, away (-0.676, -0.737)) and then the fx's (4.5)
    // give it (-6.43, 0, -5.53) between them, none upward: the measured
    // (-6.43, gravity only, -5.55).
    #[test]
    fn a_blast_push_tops_speed_up_and_never_adds_to_it() {
        let away = Vec3::new(-0.676, 0.0, -0.737);
        let push = |p: f32| Vec3::new(away.x * p, p, away.z * p);
        let start = Vec3::new(3.394, 9.094, 1.171);
        let a = start + top_up(push(7.5), start);
        let b = a + top_up(push(4.5), a);
        let change = b - start;
        assert!((change.x + 6.43).abs() < 0.01, "{change}");
        assert!((change.z + 5.53).abs() < 0.01, "{change}");
        assert_eq!(change.y, 0.0);
        // From rest it is all of it; against the way it moves, all of it.
        assert_eq!(top_up(push(4.5), Vec3::ZERO), push(4.5));
        assert_eq!(top_up(Vec3::X * -2.0, Vec3::X * 3.0), Vec3::X * -2.0);
        // The same way and slower than it already goes: nothing.
        assert_eq!(top_up(Vec3::Y * 2.0, Vec3::Y * 3.0), Vec3::ZERO);
    }

    /// A square of `half` metres at height `y`, centred on (x, z).
    fn floor(physics: &mut Physics, key: u32, x: f32, z: f32, y: f32, half: f32) {
        let v = [
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ];
        let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        physics.add_static(
            StaticKey::Cell(key),
            &shape,
            Vec3::new(x, y, z),
            Quat::IDENTITY,
        );
    }

    #[test]
    fn meshes_keep_their_triangles_surfaces_past_dropped_ones() {
        let v = [Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::new(1.0, 0.0, 1.0)];
        // The second triangle is degenerate and dropped; the runs follow
        // the triangles kept.
        let shape =
            CollisionShape::mesh_of(&v, &[[0, 1, 2], [0, 0, 1], [1, 3, 2]], &[7, 8, 9]).unwrap();
        assert_eq!(shape.triangles, 2);
        assert_eq!(&shape.surfaces[..], &[(0, 7), (1, 9)]);
        assert_eq!((shape.surface_of(0), shape.surface_of(1)), (7, 9));
        // Past the count, faces wrap round.
        assert_eq!(shape.surface_of(3), 9);
        // Nothing said, nothing kept.
        assert!(
            CollisionShape::mesh(&v, &[[0, 1, 2]])
                .unwrap()
                .surfaces
                .is_empty()
        );
    }

    #[test]
    fn rays_find_the_surface_of_the_triangle_they_strike() {
        let mut p = Physics::new();
        // Two halves of a 4 m floor: dirt on the -x side, rock on the +x.
        let v = [
            Vec3::new(-2.0, 0.0, -2.0),
            Vec3::new(0.0, 0.0, -2.0),
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::new(-2.0, 0.0, 2.0),
            Vec3::new(2.0, 0.0, -2.0),
            Vec3::new(2.0, 0.0, 2.0),
        ];
        let tris = [[0, 2, 1], [0, 3, 2], [1, 2, 5], [1, 5, 4]];
        let shape = CollisionShape::mesh_of(&v, &tris, &[11, 11, 22, 22]).unwrap();
        p.add_static(StaticKey::Cell(5), &shape, Vec3::ZERO, Quat::IDENTITY);
        p.step(DT);
        let down =
            |p: &Physics, x: f32| p.cast_ray_surface(Vec3::new(x, 3.0, 0.5), Vec3::NEG_Y, 10.0);
        let (t, _, key, surface) = down(&p, -1.0).unwrap();
        assert!((t - 3.0).abs() < 1e-3);
        assert_eq!((key, surface), (Some(StaticKey::Cell(5)), 11));
        assert_eq!(down(&p, 1.0).unwrap().3, 22);
        p.remove_static(StaticKey::Cell(5));
        p.step(DT);
        assert!(down(&p, 1.0).is_none());
    }

    /// What a car stands on is what its wheels stand on, though its own
    /// origin rests at the ground or a little into it; nothing in the air.
    #[test]
    fn a_car_stands_on_what_its_wheels_touch() {
        let mut p = Physics::new();
        let v = [
            Vec3::new(-50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, 50.0),
            Vec3::new(-50.0, 0.0, 50.0),
        ];
        let road = m2_assets::name_hash("TERRAIN_ASPHALT");
        let shape = CollisionShape::mesh_of(&v, &[[0, 1, 2], [0, 2, 3]], &[road; 2]).unwrap();
        p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, Quat::IDENTITY);
        // Its body's origin at its wheels' feet, as the lorries' and jeeps'
        // stand: on its springs, at or under the road.
        let mut low = car();
        for w in &mut low.wheels {
            w.centre.y += 0.25;
        }
        for (spec, under) in [(car(), false), (low, true)] {
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
            for _ in 0..120 {
                p.step(DT);
            }
            let y = p.vehicle_transform(id).unwrap().w_axis.y;
            assert_eq!(y < 0.0, under, "its origin at {y:.3}");
            assert_eq!(p.vehicle_ground(id, 5.0), road, "its origin at {y:.3}");
            p.remove_vehicle(id);
        }
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 3.0, 0.0), 0.0);
        p.step(DT);
        assert_eq!(p.vehicle_ground(id, 5.0), 0, "in the air");
    }

    /// A character standing still on ground that stays is kept where it
    /// is without a move; one walking, or whose ground went, moves.
    #[test]
    fn a_character_at_rest_stays_until_it_walks_or_its_ground_goes() {
        let mut p = Physics::new();
        let v = [
            Vec3::new(-4.0, 0.0, -4.0),
            Vec3::new(4.0, 0.0, -4.0),
            Vec3::new(4.0, 0.0, 4.0),
            Vec3::new(-4.0, 0.0, 4.0),
        ];
        let shape = CollisionShape::mesh_of(&v, &[[0, 2, 1], [0, 3, 2]], &[0, 0]).unwrap();
        p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, Quat::IDENTITY);
        p.step(DT);
        let mut c = Character::new(Vec3::new(0.0, 0.5, 0.0));
        walk(&p, &mut c, Vec3::ZERO, 1.0);
        assert!(c.grounded && c.rest.is_some(), "{c:?}");
        let rested = c;
        walk(&p, &mut c, Vec3::ZERO, 1.0);
        assert_eq!(c.position, rested.position);
        assert!(c.grounded && c.velocity == Vec3::ZERO);
        // Walking off rest moves it, and it is no longer at rest.
        walk(&p, &mut c, Vec3::X, 0.5);
        assert!(c.position.x > 0.4 && c.rest.is_none(), "{c:?}");
        walk(&p, &mut c, Vec3::ZERO, 0.5);
        assert!(c.rest.is_some());
        // The ground goes: it falls.
        p.remove_static(StaticKey::Cell(1));
        p.step(DT);
        walk(&p, &mut c, Vec3::ZERO, 0.5);
        assert!(!c.grounded && c.position.y < -0.5, "{c:?}");
    }

    fn walk(physics: &Physics, c: &mut Character, velocity: Vec3, seconds: f32) {
        for _ in 0..(seconds / DT) as usize {
            physics.move_character(c, velocity, None, DT);
        }
    }

    /// A hip, a thigh on a ragdoll joint and a shin on a knee, as the
    /// game's ragdoll asset gives them, bound standing along -y.
    fn leg_doll() -> m2_assets::ragdoll::HumanRagdoll {
        use m2_assets::ragdoll::{BoneShape, HumanRagdoll, JointLimits, RagdollBone, RagdollJoint};
        let bone = |hash: u32, parent: Option<usize>, mass: f32, y: f32| RagdollBone {
            node: hash - 0x100,
            node_hash: hash,
            parent,
            mass,
            centre_of_mass: [0.0, -0.2, 0.0],
            friction: 0.3,
            angular_damping: 0.3,
            shape: Some(BoneShape::Capsule {
                radius: 0.1,
                a: [0.0, -0.05, 0.0],
                b: [0.0, -0.35, 0.0],
            }),
            shape_place: ([0.0; 3], [0.0, 0.0, 0.0, 1.0]),
            bind: Mat4::from_translation(Vec3::new(0.0, y, 0.0)).to_cols_array(),
        };
        HumanRagdoll {
            bones: vec![
                bone(0x101, None, 19.2, 1.0),
                bone(0x102, Some(0), 8.9, 0.9),
                bone(0x103, Some(1), 17.4, 0.5),
            ],
            joints: vec![
                RagdollJoint {
                    bone: 1,
                    other: 0,
                    pivot: [0.0; 3],
                    friction: 0.0,
                    limits: JointLimits::Ragdoll {
                        axes: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0]],
                        twist: (-15.0, 15.0),
                        cone: (-60.0, 60.0),
                        plane: (-30.0, 15.0),
                    },
                },
                RagdollJoint {
                    bone: 2,
                    other: 1,
                    pivot: [0.0; 3],
                    friction: 0.0,
                    limits: JointLimits::Hinge {
                        axis: [1.0, 0.0, 0.0],
                        min: -110.0,
                        max: 0.0,
                        limited: true,
                    },
                },
            ],
        }
    }

    /// The game's ragdoll is built with the asset's masses and limits on
    /// the skeleton's nodes of the same names, and falls in one piece; a
    /// skeleton without its bones, or a world without the asset, goes
    /// limp on its own bones instead.
    #[test]
    fn the_games_ragdoll_keeps_its_masses_and_limits() {
        let doll = leg_doll();
        let mut p = ready();
        // A root, then the leg's three nodes, 2 m up.
        let hashes = [0x100, 0x101, 0x102, 0x103];
        let parents = [None, Some(0), Some(1), Some(2)];
        let nodes: Vec<Mat4> = [2.2, 2.0, 1.9, 1.5]
            .iter()
            .map(|&y| Mat4::from_translation(Vec3::new(0.0, y, 0.0)))
            .collect();
        // Without the asset: the skeleton's own build, no limits.
        let own = p.add_ragdoll_named(&hashes, &parents, &nodes, None, Vec3::ZERO);
        assert_eq!(p.ragdoll_joint_limits(own), Some(Vec::new()));
        p.remove_ragdoll(own);
        p.set_human_ragdoll(std::sync::Arc::new(doll.clone()));
        // Pushed over: balanced on end, a stiff leg would stand.
        let id = p.add_ragdoll_named(&hashes, &parents, &nodes, None, Vec3::new(1.5, 0.0, 0.0));
        let masses = p.ragdoll_masses(id).unwrap();
        assert_eq!(masses.iter().map(|m| m.0).collect::<Vec<_>>(), [1, 2, 3]);
        let total: f32 = masses.iter().map(|m| m.1).sum();
        assert!((total - doll.built_mass()).abs() < 1e-3, "{total}");
        assert!((masses[2].1 - 17.4).abs() < 1e-3);
        // The thigh, between the hips and a heavier shin, turns as hard as
        // the shin ([`crate::ragdoll_inertia`]).
        let turns = |i: usize| {
            let h = p.ragdolls[id.0].as_ref().unwrap().bodies[i].unwrap();
            let m = p.world.bodies[h].mass_properties().local_mprops;
            m.reconstruct_inertia_matrix()
        };
        let (thigh, shin) = (turns(2), turns(3));
        assert!(
            (thigh.y_axis.y - shin.x_axis.x).abs() < 1e-4,
            "{thigh} {shin}"
        );
        // Every body damped as the 360's ragdoll builder sets it.
        for h in p.ragdolls[id.0].as_ref().unwrap().bodies.iter().flatten() {
            let b = &p.world.bodies[*h];
            assert_eq!(b.linear_damping(), RAGDOLL_LINEAR_DAMPING);
            assert_eq!(b.angular_damping(), RAGDOLL_ANGULAR_DAMPING);
        }
        let r = |v: f32| v.to_radians();
        let limits = p.ragdoll_joint_limits(id).unwrap();
        let near = |a: Option<[f32; 2]>, b: [f32; 2]| {
            a.is_some_and(|a| (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5)
        };
        assert!(near(limits[0][0], [r(-15.0), r(15.0)]), "{limits:?}");
        assert!(near(limits[0][1], [r(-60.0), r(60.0)]), "{limits:?}");
        assert!(near(limits[0][2], [r(-30.0), r(15.0)]), "{limits:?}");
        assert!(near(limits[1][0], [r(-110.0), 0.0]), "{limits:?}");
        assert_eq!((limits[1][1], limits[1][2]), (None, None));
        for _ in 0..240 {
            p.step(DT);
        }
        let now = p.ragdoll_nodes(id).unwrap();
        for m in &now[1..] {
            assert!(m.w_axis.y > -0.1 && m.w_axis.y < 0.6, "{}", m.w_axis);
        }
        assert!(now[1].w_axis.distance(now[2].w_axis) < 0.3);
        assert!(now[2].w_axis.distance(now[3].w_axis) < 0.6);
        // A skeleton without the shin's node: its own build.
        let short = p.add_ragdoll_named(&hashes[..3], &parents[..3], &nodes[..3], None, Vec3::ZERO);
        assert_eq!(p.ragdoll_joint_limits(short), Some(Vec::new()));
    }

    /// Bones bound turned from their nodes (as the spine's are: their axes
    /// cycled, 240 degrees about (1, 1, 1)) get bodies on their binds:
    /// the nodes read back are the nodes given, and the joints hold the
    /// limbs where they stood. On their nodes' frames, the same leg's
    /// joints start 0.4 m out of place.
    #[test]
    fn bodies_sit_on_their_bones_binds() {
        let turn = Quat::from_axis_angle(Vec3::ONE.normalize(), 240f32.to_radians());
        let mut doll = leg_doll();
        for b in &mut doll.bones {
            let bind = Mat4::from_cols_array(&b.bind);
            b.bind = (bind * Mat4::from_quat(turn)).to_cols_array();
        }
        let hashes = [0x100, 0x101, 0x102, 0x103];
        let parents = [None, Some(0), Some(1), Some(2)];
        // The skeleton's own binds: the nodes' frames, unturned.
        let inverse_bind: Vec<Mat4> = [1.2, 1.0, 0.9, 0.5]
            .iter()
            .map(|&y| Mat4::from_translation(Vec3::new(0.0, y, 0.0)).inverse())
            .collect();
        let nodes: Vec<Mat4> = [2.2, 2.0, 1.9, 1.5]
            .iter()
            .map(|&y| Mat4::from_translation(Vec3::new(0.0, y, 0.0)))
            .collect();
        // Each joint's error as built: its two ends apart.
        let error = |p: &Physics, id: RagdollId| p.ragdoll_joint_gap(id).unwrap();
        let mut p = ready();
        p.set_human_ragdoll(std::sync::Arc::new(doll));
        let id = p.add_ragdoll_named(&hashes, &parents, &nodes, Some(&inverse_bind), Vec3::ZERO);
        assert!(error(&p, id) < 1e-4, "{}", error(&p, id));
        let back = p.ragdoll_nodes(id).unwrap();
        for (a, b) in back[1..].iter().zip(&nodes[1..]) {
            assert!(a.abs_diff_eq(*b, 1e-4), "{a} against {b}");
        }
        let unturned = p.add_ragdoll_named(&hashes, &parents, &nodes, None, Vec3::ZERO);
        assert!(error(&p, unturned) > 0.3, "{}", error(&p, unturned));
    }

    /// A dead body of the game's ragdoll sleeps once each limb has kept
    /// within 2 cm over six 0.2 s checks (Havok's spatial deactivation,
    /// [`Rest`]), stays asleep with nothing touching it, and wakes when
    /// pushed.
    #[test]
    fn a_dead_body_sleeps_once_still_and_wakes_when_pushed() {
        let mut p = ready();
        p.set_human_ragdoll(std::sync::Arc::new(leg_doll()));
        let hashes = [0x100, 0x101, 0x102, 0x103];
        let parents = [None, Some(0), Some(1), Some(2)];
        let nodes: Vec<Mat4> = [1.2, 1.0, 0.9, 0.5]
            .iter()
            .map(|&y| Mat4::from_translation(Vec3::new(0.0, y, 0.0)))
            .collect();
        let id = p.add_ragdoll_named(&hashes, &parents, &nodes, None, Vec3::new(1.0, 0.0, 0.0));
        assert!(
            !p.ragdoll_joint_limits(id).unwrap().is_empty(),
            "the asset's build"
        );
        let asleep = |p: &Physics| {
            let doll = p.ragdolls[id.0].as_ref().unwrap();
            doll.bodies
                .iter()
                .flatten()
                .all(|h| p.world.bodies[*h].is_sleeping())
        };
        // Falling and tumbling, it is awake.
        for _ in 0..30 {
            p.step(DT);
        }
        assert!(!asleep(&p));
        let mut slept = None;
        for i in 0..(10.0 / DT) as usize {
            p.step(DT);
            if asleep(&p) {
                slept = Some(i);
                break;
            }
        }
        assert!(slept.is_some(), "still awake after 10 s");
        let lying = p.ragdoll_nodes(id).unwrap();
        for _ in 0..(5.0 / DT) as usize {
            p.step(DT);
        }
        assert!(asleep(&p), "woke with nothing touching it");
        assert_eq!(p.ragdoll_nodes(id).unwrap(), lying, "moved while asleep");
        p.push_ragdoll(id, Vec3::new(0.0, 2.0, 0.0));
        p.step(DT);
        assert!(!asleep(&p), "a push wakes it");
    }

    /// From the 360 code (0x82428910): the bone nearest the point takes
    /// three tenths of the launch, the rest a tenth by how near they are.
    #[test]
    fn a_launch_throws_the_struck_bone_hardest() {
        let mut p = ready();
        p.set_human_ragdoll(std::sync::Arc::new(leg_doll()));
        let hashes = [0x100, 0x101, 0x102, 0x103];
        let parents = [None, Some(0), Some(1), Some(2)];
        let nodes: Vec<Mat4> = [2.2, 2.0, 1.9, 1.5]
            .iter()
            .map(|&y| Mat4::from_translation(Vec3::new(0.0, y, 0.0)))
            .collect();
        let id = p.add_ragdoll_named(&hashes, &parents, &nodes, None, Vec3::ZERO);
        let v = Vec3::new(10.0, 10.0, 0.0);
        // At the shin's middle: the shin is struck.
        p.launch_ragdoll(id, v, Vec3::new(0.0, 1.3, 0.0));
        let fastest = p.ragdoll_speed(id).unwrap();
        assert!((fastest - 0.3 * v.length()).abs() < 1e-3, "{fastest}");
    }

    /// From the 360 code (0x8216A290): the game's ragdoll's bodies never
    /// go faster than 132 m/s.
    #[test]
    fn the_games_ragdoll_keeps_to_havoks_speed_limit() {
        let mut p = ready();
        p.set_human_ragdoll(std::sync::Arc::new(leg_doll()));
        let nodes: Vec<Mat4> = [2.2, 2.0, 1.9, 1.5]
            .iter()
            .map(|&y| Mat4::from_translation(Vec3::new(0.0, y, 0.0)))
            .collect();
        let id = p.add_ragdoll_named(
            &[0x100, 0x101, 0x102, 0x103],
            &[None, Some(0), Some(1), Some(2)],
            &nodes,
            None,
            Vec3::new(400.0, 0.0, 0.0),
        );
        p.step(DT);
        let fastest = p.ragdoll_speed(id).unwrap();
        assert!(fastest <= RAGDOLL_MAX_SPEED + 1e-3, "{fastest}");
    }

    #[test]
    fn a_ragdoll_falls_through_foliage_and_lands_on_a_solid_shape() {
        // A slab 1.0 to 1.4 m up under a ragdoll dropped from 2 m: solid
        // (layer 3), it holds the body up; foliage (layer 19, which a
        // ragdoll's layer 20 does not meet), the body falls to the ground.
        let rest = |off: bool| {
            let mut p = ready();
            let mut slab = CollisionShape::cuboid(Vec3::new(3.0, 0.2, 3.0));
            if off {
                slab.off_ragdoll = Arc::new([(0, 1)]);
            }
            p.add_static(
                StaticKey::Cell(7),
                &slab,
                Vec3::new(0.0, 1.2, 0.0),
                Quat::IDENTITY,
            );
            let parents = [None, Some(0), Some(1), Some(2), Some(2)];
            let ys = [2.0, 3.0, 3.45, 3.75, 3.4];
            let nodes: Vec<Mat4> = ys
                .iter()
                .enumerate()
                .map(|(i, &y)| Mat4::from_translation(Vec3::new(i as f32 * 0.01, y, 0.0)))
                .collect();
            let id = p.add_ragdoll(&parents, &nodes, Vec3::ZERO);
            for _ in 0..240 {
                p.step(DT);
            }
            p.ragdoll_nodes(id).unwrap()[1..]
                .iter()
                .map(|m| m.w_axis.y)
                .fold(f32::MAX, f32::min)
        };
        let on_slab = rest(false);
        let through = rest(true);
        assert!(on_slab > 1.3, "held by a solid slab: {on_slab}");
        assert!(through < 0.8, "through foliage to the ground: {through}");
    }

    #[test]
    fn ragdolls_fall_to_the_ground_and_rays_pass_them() {
        let mut p = ready();
        // Feet, hips, chest, head, and a hand on the chest.
        let parents = [None, Some(0), Some(1), Some(2), Some(2)];
        let ys = [2.0, 3.0, 3.45, 3.75, 3.4];
        let nodes: Vec<Mat4> = ys
            .iter()
            .enumerate()
            .map(|(i, &y)| Mat4::from_translation(Vec3::new(i as f32 * 0.01, y, 0.0)))
            .collect();
        let id = p.add_ragdoll(&parents, &nodes, Vec3::new(3.0, 0.0, 0.0));
        for _ in 0..240 {
            p.step(DT);
        }
        let now = p.ragdoll_nodes(id).unwrap();
        for m in &now[1..] {
            let at = m.w_axis.truncate();
            assert!(at.y > -0.1 && at.y < 0.8, "{at}");
            assert!(at.x > 0.5, "carried along: {at}");
        }
        // Limbs stay joined, and the root (no limb of its own) goes with
        // them.
        assert!(now[1].w_axis.distance(now[2].w_axis) < 0.6);
        assert!(
            now[0].w_axis.distance(now[1].w_axis) < 1.2,
            "{}",
            now[0].w_axis
        );
        p.push_ragdoll(id, Vec3::new(0.0, 15.0, 25.0));
        for _ in 0..30 {
            p.step(DT);
            let now = p.ragdoll_nodes(id).unwrap();
            for (a, b) in [(1, 2), (2, 3), (2, 4)] {
                let gap = now[a].w_axis.distance(now[b].w_axis);
                assert!(gap < 0.7, "{a}-{b} {gap}");
            }
        }
        let (d, _) = p
            .cast_ray(Vec3::new(now[2].w_axis.x, 5.0, 0.0), -Vec3::Y, 10.0)
            .unwrap();
        assert!((d - 5.0).abs() < 1e-3, "the ray hits the ground: {d}");
        p.remove_ragdoll(id);
        assert!(p.ragdoll_nodes(id).is_none());
    }

    #[test]
    fn a_bikes_lone_back_wheel_turns_its_engine_twice_as_fast() {
        // Xenia (the Phoenix, 2026-12-11): one back wheel of radius 0.32 m
        // driving it all, gear 1 of ratio 2.0 and primary 3.5, read 5533
        // rpm at 14.05 m/s (the speed sample lags: 5870 at that speed).
        let share = super::drive_share(false, 1.0, 1, 1);
        assert_eq!(share, 2.0);
        assert_eq!(super::drive_share(true, 1.0, 1, 1), 0.0);
        let wheel = 14.05 / 0.32 * 60.0 / std::f32::consts::TAU;
        let engine = share * wheel * 2.0 * 3.5;
        assert!((engine - 5870.0).abs() < 10.0, "{engine}");
        assert!((engine - 5533.0).abs() / 5533.0 < 0.07, "{engine}");
        // A car's four driven wheels add up to the same twice.
        let car: f32 = (0..2)
            .map(|_| super::drive_share(false, 0.5, 2, 2))
            .sum::<f32>()
            + (0..2)
                .map(|_| super::drive_share(true, 0.5, 2, 2))
                .sum::<f32>();
        assert_eq!(car, 2.0);
    }

    #[test]
    fn a_ragdoll_stays_in_one_piece_when_spine_and_hips_share_a_root() {
        let mut p = ready();
        // As the game's skeletons are: the hips and the spine both hang
        // from a root bone at the hips (which gets no limb), under a root
        // at the feet.
        let (parents, at): (Vec<Option<usize>>, Vec<Vec3>) = [
            (None, [0.0, 0.0, 0.0]),
            (Some(0), [0.0, 1.0, 0.0]),
            (Some(1), [0.0, 1.0, 0.0]),
            (Some(2), [0.1, 0.95, 0.0]),
            (Some(3), [0.15, 0.5, 0.0]),
            (Some(4), [0.18, 0.1, 0.0]),
            (Some(2), [-0.1, 0.95, 0.0]),
            (Some(6), [-0.15, 0.5, 0.0]),
            (Some(7), [-0.18, 0.1, 0.0]),
            (Some(1), [0.0, 1.0, 0.0]),
            (Some(9), [0.0, 1.2, 0.0]),
            (Some(10), [0.0, 1.4, 0.0]),
            (Some(11), [0.0, 1.55, 0.0]),
            (Some(12), [0.0, 1.7, 0.0]),
        ]
        .into_iter()
        .map(|(parent, a)| (parent, Vec3::from(a) + Vec3::Y * 2.0))
        .unzip();
        let nodes: Vec<Mat4> = at.iter().map(|&a| Mat4::from_translation(a)).collect();
        let id = p.add_ragdoll(&parents, &nodes, Vec3::new(0.0, 0.0, 6.0));
        {
            let doll = p.ragdolls[id.0].as_ref().unwrap();
            let limbs = doll.bodies.iter().flatten().count();
            assert_eq!(
                p.world.impulse_joints.len(),
                limbs - 1,
                "every limb but one joined"
            );
        }
        for k in 0..240 {
            if k == 60 {
                p.push_ragdoll(id, Vec3::new(4.0, 10.0, -8.0));
            }
            p.step(DT);
        }
        let now = p.ragdoll_nodes(id).unwrap();
        let (hips, spine, head) = (now[2].w_axis, now[9].w_axis, now[13].w_axis);
        assert!(hips.distance(spine) < 0.2, "{hips} {spine}");
        assert!(hips.distance(head) < 0.9, "{hips} {head}");
    }

    fn ready() -> Physics {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 50.0);
        p
    }

    #[test]
    fn falls_and_lands() {
        let mut p = ready();
        p.step(DT);
        let mut c = Character::new(Vec3::new(0.0, 5.0, 0.0));
        walk(&p, &mut c, Vec3::ZERO, 2.0);
        assert!(c.grounded);
        assert!(c.position.y.abs() < 0.1, "{}", c.position.y);
    }

    /// From the 360 code (0x82179ED0 sets the proxy's velocity and +0x250;
    /// 0x8217A2D0 then keeps it one step without the state machine): a
    /// velocity set outright moves the character as it is for one step,
    /// no gravity and no walk, then gravity takes over.
    #[test]
    fn a_velocity_set_outright_holds_one_step() {
        let mut p = ready();
        p.step(DT);
        let mut c = Character::new(Vec3::new(0.0, 2.0, 0.0));
        c.gravity = 16.5;
        c.velocity = Vec3::new(1.5, 2.0, 0.0);
        c.hold = HOLD_STEP;
        // One 360 step (1/30 s): two of these.
        p.move_character(&mut c, Vec3::ZERO, None, DT);
        p.move_character(&mut c, Vec3::ZERO, None, DT);
        assert!(c.hold < 1e-6, "{}", c.hold);
        assert!((c.velocity.y - 2.0).abs() < 1e-5, "{}", c.velocity.y);
        assert!(
            (c.position.y - (2.0 + 4.0 * DT)).abs() < 1e-3,
            "{}",
            c.position.y
        );
        assert!((c.position.x - 3.0 * DT).abs() < 1e-3, "{}", c.position.x);
        p.move_character(&mut c, Vec3::ZERO, None, DT);
        assert!(
            (c.velocity.y - (2.0 - 16.5 * DT)).abs() < 1e-4,
            "{}",
            c.velocity.y
        );
    }

    /// Pushed against a wall a character's velocity is the walk the wall
    /// leaves it, every tick: none pushed square on (the 360's locomotion
    /// stands it, at 0.01 m/s), the part along the wall pushed at a slant;
    /// standing still, none. The controller alone moved it in and out by
    /// up to 0.1 m/s a tick, flipping it between standing and walking 120
    /// times in 6 s.
    #[test]
    fn a_character_pushing_into_a_wall_has_the_walk_it_leaves() {
        let mut p = ready();
        let wall = CollisionShape::mesh(
            &[
                Vec3::new(0.0, 0.0, -5.0),
                Vec3::new(0.0, 0.0, 5.0),
                Vec3::new(0.0, 1.5, 5.0),
                Vec3::new(0.0, 1.5, -5.0),
            ],
            &[[0, 1, 2], [0, 2, 3]],
        )
        .unwrap();
        p.add_static(
            StaticKey::Object(0),
            &wall,
            Vec3::new(5.0, 0.0, -10.0),
            Quat::IDENTITY,
        );
        p.step(DT);
        for (start, walking, along) in [
            (Vec3::ZERO, Vec3::ZERO, 0.0),
            (Vec3::new(0.0, 0.0, -10.0), Vec3::new(4.0, 0.0, 0.0), 0.0),
            (Vec3::new(0.0, 0.0, -10.0), Vec3::new(4.0, 0.0, 0.3), 0.3),
        ] {
            let mut c = Character::new(start);
            walk(&p, &mut c, walking, 3.0);
            for _ in 0..360 {
                p.move_character(&mut c, walking, None, DT);
                let speed = m2_math::glam::Vec2::new(c.velocity.x, c.velocity.z).length();
                assert!((speed - along).abs() < 1e-3, "{walking}: {speed} m/s");
            }
        }
    }

    #[test]
    fn a_wall_takes_the_part_of_a_walk_into_it() {
        let wall = Vec3::NEG_X;
        assert_eq!(solved_walk(Vec3::new(4.0, 0.0, 0.0), &[wall]), Vec3::ZERO);
        assert_eq!(
            solved_walk(Vec3::new(4.0, 0.0, 1.0), &[wall]),
            Vec3::new(0.0, 0.0, 1.0)
        );
        // Walking away from it, nothing.
        assert_eq!(
            solved_walk(Vec3::new(-4.0, 0.0, 1.0), &[wall]),
            Vec3::new(-4.0, 0.0, 1.0)
        );
        // Into a corner, nowhere.
        let corner = solved_walk(Vec3::new(4.0, 0.0, 4.0), &[wall, Vec3::NEG_Z]);
        assert!(corner.length() < 1e-6, "{corner}");
    }

    /// Recorded in the game: walking over level road she stood still for a
    /// step every second or two.
    #[test]
    fn a_walk_over_level_ground_loses_no_step() {
        let side = 41u32;
        let points: Vec<Vec3> = (0..side * side)
            .map(|i| Vec3::new((i / side) as f32 - 20.0, 0.0, (i % side) as f32 - 2.0) * 2.0)
            .collect();
        let faces: Vec<[u32; 3]> = (0..side - 1)
            .flat_map(|x| (0..side - 1).map(move |z| x * side + z))
            .flat_map(|a| [[a, a + 1, a + side], [a + side, a + 1, a + side + 1]])
            .collect();
        let mut physics = Physics::new();
        physics.add_static(
            StaticKey::Entity(1),
            &CollisionShape::mesh(&points, &faces).unwrap(),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        let dir = Vec3::new(0.2, 0.0, 1.0).normalize();
        for speed in [2.0, 5.0, 7.0] {
            let mut who = Character::new(Vec3::new(0.3, 0.1, 0.0));
            for _ in 0..30 {
                physics.move_character(&mut who, Vec3::ZERO, None, 1.0 / 60.0);
            }
            for step in 0..480 {
                physics.move_character(&mut who, dir * speed, None, 1.0 / 60.0);
                let went = who.velocity.length();
                assert!(went > 0.95 * speed, "step {step} at {speed}: {went} m/s");
                assert!(who.grounded);
            }
        }
    }

    #[test]
    fn climbs_a_step_but_not_a_wall() {
        let mut p = ready();
        // A 0.15 m step from z = 5 (the 360's proxy has no step setting:
        // its capsule's round bottom, 0.1 m up, walks a low one), and a
        // 1.5 m wall from x = 5.
        floor(&mut p, 2, 0.0, 15.0, 0.15, 10.0);
        let wall = CollisionShape::mesh(
            &[
                Vec3::new(0.0, 0.0, -5.0),
                Vec3::new(0.0, 0.0, 5.0),
                Vec3::new(0.0, 1.5, 5.0),
                Vec3::new(0.0, 1.5, -5.0),
            ],
            &[[0, 1, 2], [0, 2, 3]],
        )
        .unwrap();
        p.add_static(
            StaticKey::Object(0),
            &wall,
            Vec3::new(5.0, 0.0, -10.0),
            Quat::IDENTITY,
        );
        p.step(DT);

        let mut c = Character::new(Vec3::new(0.0, 0.0, 0.0));
        // Over the step it is moving all but the ten ticks the controller
        // holds it at the step's lip before stepping up (it moves it no
        // distance then: measured, the same as by the distance moved).
        let mut stopped = 0;
        for _ in 0..(3.0 / DT) as usize {
            p.move_character(&mut c, Vec3::new(0.0, 0.0, 4.0), None, DT);
            stopped += usize::from(c.velocity.z < 1.0);
        }
        assert!(stopped <= 10, "stood {stopped} ticks");
        assert!(c.position.z > 8.0, "stopped at {}", c.position);
        assert!(
            (c.position.y - 0.15).abs() < 0.12,
            "on the step: {}",
            c.position
        );

        let mut c = Character::new(Vec3::new(0.0, 0.0, -10.0));
        walk(&p, &mut c, Vec3::new(4.0, 0.0, 0.0), 3.0);
        assert!(c.position.x < 5.0, "through the wall: {}", c.position);
    }

    // A hedge: leaves 4 m across, 0.5 m to 2.5 m up, from z = 4, its
    // trunk 1.5 m to one side of her way. From the 360 code: the world's
    // filter has a person's proxy (layer 21) and leaves (layer 19) meet,
    // so she stops at the leaves as at a wall.
    #[test]
    fn a_person_walks_into_leaves_not_through_them() {
        assert!(collision_layers::meet(21, 19) && collision_layers::meet(19, 21));
        let mut p = ready();
        let mut hedge = CollisionShape::cuboid(Vec3::new(0.2, 1.5, 0.2));
        hedge.leaves = Some(r::SharedShape::cuboid(2.0, 1.0, 2.0));
        p.add_static(
            StaticKey::Object(4),
            &hedge,
            Vec3::new(1.5, 1.5, 6.0),
            Quat::IDENTITY,
        );
        p.step(DT);
        let mut c = Character::new(Vec3::ZERO);
        walk(&p, &mut c, Vec3::new(0.0, 0.0, 4.0), 3.0);
        assert!(c.position.z < 4.0, "through the leaves: {}", c.position);
        assert!(c.position.z > 3.0, "short of them: {}", c.position);
    }

    /// A car with a flat load bed 1 m up over its back half, a 40 kg
    /// crate on it riding at the car's speed, going 12 m/s along +z: the
    /// crate's place on the bed (z, car space) after `secs` rolling on,
    /// then `stop` (the car's speed taken away at once, as a wall does).
    fn crate_on_bed(friction: f32, stop: bool) -> f32 {
        crate_on_bed_as(
            BodyMaterial {
                friction,
                ..BodyMaterial::COMMON
            },
            stop,
        )
    }

    /// A parked truck added asleep with a bed, and overlapping goods (as
    /// the El Grande's 39b/39d) loaded on it in the same tick; `wake` wakes
    /// the truck after 1 s (its island). The most any good moved in the
    /// truck's frame over 20 s, metres.
    fn overlapping_load(wake: bool) -> f32 {
        let mut p = ready();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..120 {
            p.step(DT);
        }
        p.sleep_vehicle(id);
        let tray = [
            Vec3::new(-1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
        ];
        let bed = CollisionShape::mesh(&tray, &[[0, 2, 1], [0, 3, 2]]).unwrap();
        assert!(p.add_bed(id, &bed));
        let place = p.vehicle_transform(id).unwrap();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::new(0.5, 0.15, 0.2), 30.0);
        let spots = [
            Vec3::new(0.0, 1.17, -1.0),
            Vec3::new(0.32, 1.27, -0.9),
            Vec3::new(-0.3, 1.17, -1.2),
        ];
        let goods: Vec<(DebrisId, Mat4)> = spots
            .iter()
            .map(|&s| {
                let at = place * Mat4::from_translation(s);
                (p.add_cargo(&piece, at), Mat4::from_translation(s))
            })
            .collect();
        let mut most = 0.0f32;
        for k in 0..1200 {
            if wake && k == 60 {
                let at = p.vehicle_transform(id).unwrap().w_axis.truncate();
                p.push_vehicle(id, Vec3::new(0.0, 1.0, 0.0), at);
            }
            p.step(DT);
            let place = p.vehicle_transform(id).unwrap();
            for (g, from) in &goods {
                let on = place.inverse() * p.debris_place(*g).unwrap();
                most = most.max((on.w_axis - from.w_axis).length());
            }
        }
        most
    }

    // The El Grande's overlapping 39b/39d: goods loaded in one tick on a
    // parked truck added asleep, their records overlapping, stay asleep
    // with it and don't move (Xenia settle8: one island asleep
    // throughout, velocity 0). Before, the contacts Rapier found the steps
    // after they were added woke the truck and them, and they pushed apart
    // (2.4 m here; 0.57 and 0.76 m in the merge queue's run).
    #[test]
    fn overlapping_goods_on_a_parked_truck_stay_asleep_and_put() {
        let most = overlapping_load(false);
        assert!(most < 5e-3, "moved {most} m");
    }

    // Goods loaded on a parked truck stay asleep with it for as long as
    // nothing wakes them, as the 360's inactive island does (no count of
    // steps); the truck woken by the game, they wake with it.
    #[test]
    fn loaded_goods_sleep_until_something_wakes_their_truck() {
        let mut p = ready();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..120 {
            p.step(DT);
        }
        p.sleep_vehicle(id);
        let tray = [
            Vec3::new(-1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
        ];
        let bed = CollisionShape::mesh(&tray, &[[0, 2, 1], [0, 3, 2]]).unwrap();
        assert!(p.add_bed(id, &bed));
        let place = p.vehicle_transform(id).unwrap();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::new(0.5, 0.15, 0.2), 30.0);
        let good = p.add_cargo(
            &piece,
            place * Mat4::from_translation(Vec3::new(0.0, 1.17, -1.0)),
        );
        for _ in 0..600 {
            p.step(DT);
        }
        assert_eq!(p.debris_asleep(good), Some(true));
        let at = p.vehicle_transform(id).unwrap().w_axis.truncate();
        p.push_vehicle(id, Vec3::new(0.0, 2000.0, 0.0), at);
        p.step(DT);
        p.step(DT);
        assert_eq!(p.debris_asleep(good), Some(false));
    }

    // She walks into a parked, loaded truck: her push wakes it and its
    // goods for good, so they settle and stay (PirCon002's T300 sank
    // 0.9 m and threw its jugs 4 m up, frozen again after every step).
    #[test]
    fn a_person_walking_into_a_loaded_truck_wakes_it_for_good() {
        let mut p = ready();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let parked = VehicleControls {
            parked: true,
            ..VehicleControls::default()
        };
        for _ in 0..120 {
            p.drive(id, parked);
            p.step(DT);
        }
        p.sleep_vehicle(id);
        let tray = [
            Vec3::new(-1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
        ];
        let bed = CollisionShape::mesh(&tray, &[[0, 2, 1], [0, 3, 2]]).unwrap();
        assert!(p.add_bed(id, &bed));
        let place = p.vehicle_transform(id).unwrap();
        // Authored 5 cm into the bed, as PirCon002's jugs are.
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::new(0.15, 0.2, 0.15), 6.0);
        let good = p.add_cargo(
            &piece,
            place * Mat4::from_translation(Vec3::new(0.0, 1.15, -1.0)),
        );
        for _ in 0..30 {
            p.drive(id, parked);
            p.step(DT);
        }
        let start = p.vehicle_transform(id).unwrap().w_axis.y;
        let mut c = Character::new(Vec3::new(3.0, 0.0, -0.5));
        for _ in 0..120 {
            p.move_character(&mut c, Vec3::NEG_X * 6.0, None, DT);
            p.drive(id, parked);
            p.step(DT);
        }
        assert!(!p.vehicle_asleep(id));
        let place = p.vehicle_transform(id).unwrap();
        assert!((place.w_axis.y - start).abs() < 0.05, "{}", place.w_axis.y);
        let up = (place.inverse() * p.debris_place(good).unwrap()).w_axis.y;
        assert!((up - 1.2).abs() < 0.05, "{up}");
    }

    // Woken (a push on the truck), the same goods are pushed apart by
    // Rapier's contact recovery from their 0.1-0.3 m overlaps. The 360
    // recovers penetration through Havok's solver (tau 0.9, damping 1.1,
    // four iterations, 0x82630228), which is not yet matched here (its
    // 0.1 tolerance is: [`COLLISION_TOLERANCE`]; 1.9 m with it); Xenia
    // settle3 had woken crates move 0.24-0.50 m and none come off.
    #[test]
    #[ignore = "open: Havok's penetration recovery for woken overlapping goods is not yet matched"]
    fn overlapping_goods_on_a_woken_truck_stay_on_their_bed() {
        let most = overlapping_load(true);
        assert!(most < 0.5, "moved {most} m");
    }

    fn crate_on_bed_as(m: BodyMaterial, stop: bool) -> f32 {
        let mut p = ready();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..120 {
            p.step(DT);
        }
        let tray = [
            Vec3::new(-1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
        ];
        let mut bed = CollisionShape::mesh(&tray, &[[0, 2, 1], [0, 3, 2]]).unwrap();
        bed.material = Some(m);
        assert!(p.add_bed(id, &bed));
        let place = p.vehicle_transform(id).unwrap();
        let mut piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.25), 40.0);
        piece.material = m;
        let at = place * Mat4::from_translation(Vec3::new(0.0, 1.27, -1.1));
        let speed = Vec3::new(0.0, 0.0, 12.0);
        let up = p.vehicle_velocity(id).y;
        p.set_vehicle_velocity(id, speed.with_y(up));
        // Added asleep and at rest (as the 360 adds it), then going with
        // the truck: a crate already riding it.
        let c = p.add_cargo(&piece, at);
        p.push_debris(c, speed);
        for _ in 0..30 {
            p.step(DT);
        }
        if stop {
            p.set_vehicle_velocity(id, Vec3::ZERO);
        }
        for _ in 0..30 {
            p.step(DT);
        }
        let place = p.vehicle_transform(id).unwrap();
        let on = place.inverse() * p.debris_place(c).unwrap();
        on.w_axis.z
    }

    // Xenia cargo4: PirCon002's T300 stood parked, pitched 0.7 deg nose
    // up, its one body at friction 0.0; its jugs (fake props, friction
    // 1.0) crept rearward on the bed, 0.6 m in about 15-18 s, and none
    // left it. Here the bed is the chassis's at its hull's friction, the
    // jug fake, so they meet at none and it slides to the tailgate.
    #[test]
    fn a_fake_prop_creeps_down_a_parked_trucks_frictionless_bed() {
        let mut p = ready();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let parked = VehicleControls {
            parked: true,
            ..VehicleControls::default()
        };
        for _ in 0..120 {
            p.drive(id, parked);
            p.step(DT);
        }
        // A floor 0.7 deg down to the rear (-z) and a tailgate across it.
        let fall = 0.7f32.to_radians().tan();
        let y = |z: f32| 1.0 + z * fall;
        let v = [
            Vec3::new(-1.0, y(-2.2), -2.2),
            Vec3::new(1.0, y(-2.2), -2.2),
            Vec3::new(1.0, y(0.0), 0.0),
            Vec3::new(-1.0, y(0.0), 0.0),
            Vec3::new(-1.0, 1.6, -2.2),
            Vec3::new(1.0, 1.6, -2.2),
        ];
        let mut bed =
            CollisionShape::mesh(&v, &[[0, 2, 1], [0, 3, 2], [0, 1, 5], [0, 5, 4]]).unwrap();
        // Its body's record says 0.3: the chassis's 0 wins.
        bed.material = Some(BodyMaterial::COMMON);
        assert!(p.add_bed(id, &bed));
        let chassis = p.vehicles[id.0].as_ref().unwrap().controller.chassis;
        for &c in p.world.bodies[chassis].colliders() {
            assert_eq!(p.world.colliders[c].friction(), 0.0);
        }
        let place = p.vehicle_transform(id).unwrap();
        let mut piece = LoosePiece::block(None, Vec3::ZERO, Vec3::new(0.15, 0.2, 0.15), 20.0);
        piece.material.friction = 0.3;
        let at = |z: f32| place * Mat4::from_translation(Vec3::new(0.0, y(z) + 0.2, z));
        let jug = p.add_cargo(&piece, at(-1.0));
        p.set_cargo_fake(jug);
        p.wake_debris(jug);
        for _ in 0..(15.0 / DT) as usize {
            p.drive(id, parked);
            p.step(DT);
        }
        let place = p.vehicle_transform(id).unwrap();
        let on = (place.inverse() * p.debris_place(jug).unwrap()).w_axis;
        // Rearward at least half a metre, held by the tailgate.
        assert!(on.z < -1.5, "{on}");
        assert!(on.z > -2.2 && on.y > y(on.z), "{on}");
    }

    // PirCon002's rum crates (gc-1409-e47f9be0): the truck reversed hard,
    // then pulled away, and all 25 went out through the bed's ends. Fake
    // props on its frictionless bed are pushed along by its walls.
    #[test]
    fn fake_goods_stay_in_a_bed_that_reverses_and_pulls_away() {
        let mut p = ready();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let parked = VehicleControls {
            parked: true,
            ..VehicleControls::default()
        };
        for _ in 0..120 {
            p.drive(id, parked);
            p.step(DT);
        }
        // A floor 2 m square with walls 0.8 m high all round.
        let corners = [[-1.0, -2.2], [1.0, -2.2], [1.0, -0.2], [-1.0, -0.2]];
        let v: Vec<Vec3> = [1.0, 1.8]
            .iter()
            .flat_map(|&y| corners.map(|[x, z]| Vec3::new(x, y, z)))
            .collect();
        let mut faces = vec![[0, 2, 1], [0, 3, 2]];
        for i in 0..4u32 {
            let j = (i + 1) % 4;
            faces.extend([[i, j, j + 4], [i, j + 4, i + 4]]);
        }
        let bed = CollisionShape::mesh(&v, &faces).unwrap();
        assert!(p.add_bed(id, &bed));
        let place = p.vehicle_transform(id).unwrap();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::new(0.14, 0.2, 0.14), 6.0);
        let goods: Vec<DebrisId> = (0..9u8)
            .map(|k| {
                let (x, z) = (f32::from(k % 3) - 1.0, f32::from(k / 3) - 1.0);
                let at = Vec3::new(x * 0.6, 1.22, z * 0.6 - 1.2);
                let d = p.add_cargo(&piece, place * Mat4::from_translation(at));
                p.set_cargo_fake(d);
                p.wake_debris(d);
                d
            })
            .collect();
        let (mut back, mut on) = (0.0f32, 0.0f32);
        for k in 0..(6.0 / DT) as usize {
            let throttle = if (k as f32) * DT < 0.8 { -1.0 } else { 1.0 };
            p.drive(
                id,
                VehicleControls {
                    throttle,
                    ..VehicleControls::default()
                },
            );
            p.step(DT);
            let m = p.vehicle_transform(id).unwrap();
            let v = p.vehicle_velocity(id).dot(m.transform_vector3(Vec3::Z));
            (back, on) = (back.min(v), on.max(v));
            for &d in &goods {
                let at = (m.inverse() * p.debris_place(d).unwrap()).w_axis;
                assert!(
                    at.x.abs() < 1.0 && at.z > -2.2 && at.z < -0.2 && at.y > 1.0,
                    "{at} after {:.2} s at {v:.1} m/s",
                    k as f32 * DT
                );
            }
        }
        assert!(back < -3.0 && on > 5.0, "driven {back} to {on}");
    }

    /// How a truck stands and drives ([`drive_loaded`]).
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct TruckRun {
        /// At rest: what its front and back springs hold up, as a mass (kg at
        /// the world's gravity), how high its origin stands, metres, and how
        /// far its nose points up, radians.
        front: f32,
        back: f32,
        height: f32,
        pitch: f32,
        /// Its speed after 2 s at full throttle, m/s.
        speed: f32,
        /// How far it has turned after 1 s more of full lock, radians.
        turned: f32,
        /// How far it goes braking from 10 m/s to 1 m/s, metres.
        stop: f32,
        /// The hardest its springs push over a kerb 0.1 m high at 5 m/s, as
        /// `front`.
        kerb: f32,
        /// How many goods end on the bed.
        aboard: usize,
    }

    /// The test car with a walled bed over its back axle and `goods` pieces
    /// of `kg` awake on its floor (fake physics props or real ones), once
    /// still; `change` as [`Physics::car_mass_change`].
    fn loaded_truck(
        kg: f32,
        goods: usize,
        fake: bool,
        change: f32,
    ) -> (Physics, VehicleId, Vec<DebrisId>) {
        let mut p = ready();
        p.car_mass_change = change;
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..120 {
            p.step(DT);
        }
        // A floor 2 m square with walls 0.8 m high all round.
        let corners = [[-1.0, -2.2], [1.0, -2.2], [1.0, -0.2], [-1.0, -0.2]];
        let v: Vec<Vec3> = [1.0, 1.8]
            .iter()
            .flat_map(|&y| corners.map(|[x, z]| Vec3::new(x, y, z)))
            .collect();
        let mut faces = vec![[0, 2, 1], [0, 3, 2]];
        for i in 0..4u32 {
            let j = (i + 1) % 4;
            faces.extend([[i, j, j + 4], [i, j + 4, i + 4]]);
        }
        assert!(p.add_bed(id, &CollisionShape::mesh(&v, &faces).unwrap()));
        let place = p.vehicle_transform(id).unwrap();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.2), kg);
        let goods = (0..goods)
            .map(|k| {
                let (x, z) = ((k % 3) as f32 - 1.0, (k / 3) as f32 - 1.0);
                let at = Vec3::new(x * 0.6, 1.21, z * 0.6 - 1.2);
                let d = p.add_cargo(&piece, place * Mat4::from_translation(at));
                if fake {
                    p.set_cargo_fake(d);
                }
                p.wake_debris(d);
                d
            })
            .collect();
        for _ in 0..300 {
            step_with(&mut p, id, 0.0, false, 0.0);
        }
        (p, id, goods)
    }

    fn step_with(p: &mut Physics, id: VehicleId, throttle: f32, brake: bool, steer: f32) {
        p.drive(
            id,
            VehicleControls {
                throttle,
                brake,
                foot_brake: 0.0,
                steer,
                parked: throttle == 0.0 && !brake,
            },
        );
        p.step(DT);
    }

    /// [`loaded_truck`] stood still, pulled away and turned, and, each from
    /// the same rest, braked and driven over a kerb.
    fn drive_loaded(kg: f32, goods: usize, fake: bool, change: f32) -> TruckRun {
        let held = |p: &Physics, id| {
            let s = p.vehicle_spring_steps(id);
            let kg = |i: usize| s[i].2 / (DT * p.world.gravity.y.abs());
            (kg(0) + kg(1), kg(2) + kg(3))
        };
        let forward = |p: &Physics, id: VehicleId| {
            let m = p.vehicle_transform(id).unwrap();
            m.transform_vector3(Vec3::Z)
        };
        let get_going = |p: &mut Physics, id, goods: &[DebrisId], speed: f32| {
            let v = Vec3::Z * speed;
            p.set_vehicle_velocity(id, v);
            for &g in goods {
                p.push_debris(g, v);
            }
        };

        let (mut p, id, goods_ids) = loaded_truck(kg, goods, fake, change);
        let (front, back) = held(&p, id);
        let height = p.vehicle_transform(id).unwrap().w_axis.y;
        let pitch = forward(&p, id).y.asin();
        for _ in 0..120 {
            step_with(&mut p, id, 1.0, false, 0.0);
        }
        let speed = p.vehicle_velocity(id).dot(forward(&p, id));
        for _ in 0..60 {
            step_with(&mut p, id, 1.0, false, 1.0);
        }
        let f = forward(&p, id);
        let turned = f.x.atan2(f.z).abs();
        let place = p.vehicle_transform(id).unwrap();
        let aboard = (goods_ids.iter())
            .filter(|&&g| {
                let on = (place.inverse() * p.debris_place(g).unwrap()).w_axis;
                on.x.abs() < 1.0 && on.z > -2.2 && on.z < -0.2 && on.y > 1.0
            })
            .count();

        let (mut p, id, goods_ids) = loaded_truck(kg, goods, fake, change);
        get_going(&mut p, id, &goods_ids, 10.0);
        let from = p.vehicle_transform(id).unwrap().w_axis.z;
        let mut steps = 0;
        while p.vehicle_velocity(id).z > 1.0 {
            step_with(&mut p, id, 0.0, true, 0.0);
            steps += 1;
            assert!(steps < 1200, "it never stopped");
        }
        let stop = p.vehicle_transform(id).unwrap().w_axis.z - from;

        let (mut p, id, goods_ids) = loaded_truck(kg, goods, fake, change);
        p.add_static(
            StaticKey::Object(7),
            &CollisionShape::cuboid(Vec3::new(10.0, 0.1, 10.0)),
            Vec3::new(0.0, 0.0, 14.0),
            Quat::IDENTITY,
        );
        get_going(&mut p, id, &goods_ids, 5.0);
        let mut kerb = 0.0f32;
        for _ in 0..120 {
            step_with(&mut p, id, 0.3, false, 0.0);
            let (f, b) = held(&p, id);
            kerb = kerb.max(f + b);
        }
        TruckRun {
            front,
            back,
            height,
            pitch,
            speed,
            turned,
            stop,
            kerb,
            aboard,
        }
    }

    /// [`drive_loaded`] for each load, at once.
    fn drive_each<const N: usize>(loads: [(f32, usize, bool, f32); N]) -> [TruckRun; N] {
        std::thread::scope(|s| {
            loads
                .map(|(kg, n, fake, k)| s.spawn(move || drive_loaded(kg, n, fake, k)))
                .map(|run| run.join().unwrap())
        })
    }

    // 0x8219B1F8 and 0x82163308 -> 0x821620F0: real goods are felt at half
    // their mass, a fake physics prop at its own up to a fiftieth of the
    // truck's.
    #[test]
    fn a_truck_feels_its_goods_as_the_mass_changer_has_them() {
        assert_eq!(goods_felt(2600.0, 100.0, false, true), 0.5);
        assert_eq!(goods_felt(2600.0, 100.0, false, false), 1.0);
        assert_eq!(goods_felt(2600.0, 6.0, true, true), 1.0);
        assert_eq!(goods_felt(2600.0, 52.0, true, true), 1.0);
        let felt = goods_felt(2600.0, 520.0, true, true) * 520.0;
        assert!((felt - 52.0).abs() < 1e-3, "{felt}");
    }

    // Issue 1643. A truck carrying real goods stands, pulls away, brakes,
    // turns and takes a kerb as one carrying half their mass would with no
    // mass changer; before, it felt all of it.
    #[test]
    fn a_loaded_truck_handles_by_half_its_real_goods_mass() {
        let [empty, loaded, half, full] = drive_each([
            (100.0, 0, false, CAR_MASS_CHANGE),
            (100.0, 6, false, CAR_MASS_CHANGE),
            (50.0, 6, false, 1.0),
            (100.0, 6, false, 1.0),
        ]);
        println!("empty {empty:?}\nloaded {loaded:?}\nhalf {half:?}\nfull {full:?}");
        let kg = |h: &TruckRun| h.front + h.back - empty.front - empty.back;
        assert!((kg(&loaded) - 300.0).abs() < 20.0, "{}", kg(&loaded));
        assert!((kg(&full) - 600.0).abs() < 20.0, "{}", kg(&full));
        // Each against the empty truck: changed by the load, and as far as
        // half the mass changes it, not as all of it does.
        for (what, of) in [
            ("back springs", (|h| h.back) as fn(&TruckRun) -> f32),
            ("height", |h| h.height),
            ("pitch", |h| h.pitch),
            ("speed", |h| h.speed),
            ("turned", |h| h.turned),
            ("stop", |h| h.stop),
            ("kerb", |h| h.kerb),
        ] {
            let [e, l, h, f] = [&empty, &loaded, &half, &full].map(of);
            assert!((l - e).abs() > 0.0, "{what}: the load does nothing");
            assert!(
                (l - h).abs() < 0.35 * (f - h).abs(),
                "{what}: {l} loaded, {h} by half, {f} by all, {e} empty"
            );
        }
        assert_eq!(loaded.aboard, 6);
    }

    // An empty truck is as it is without the mass changer; so is one carrying
    // light fake props (PirCon002's crates), felt at their own mass; and a
    // heavy fake prop is felt as a fiftieth of the truck: 28 kg of 300.
    #[test]
    fn an_empty_truck_and_light_fake_goods_are_felt_as_they_are() {
        let [empty, plain, light, light_plain] = drive_each([
            (6.0, 0, true, CAR_MASS_CHANGE),
            (6.0, 0, true, 1.0),
            (6.0, 9, true, CAR_MASS_CHANGE),
            (6.0, 9, true, 1.0),
        ]);
        assert_eq!(empty, plain);
        assert_eq!(light, light_plain);
        let kg = |h: &TruckRun| h.front + h.back - empty.front - empty.back;
        assert!((kg(&light) - 54.0).abs() < 4.0, "{}", kg(&light));
        assert!(light.height < empty.height);
        let [heavy, real] = drive_each([
            (300.0, 1, true, CAR_MASS_CHANGE),
            (300.0, 1, false, CAR_MASS_CHANGE),
        ]);
        assert!((kg(&heavy) - 28.0).abs() < 3.0, "{}", kg(&heavy));
        assert!((kg(&real) - 150.0).abs() < 8.0, "{}", kg(&real));
        assert_eq!((heavy.aboard, real.aboard), (1, 1));
    }
    #[test]
    fn a_body_slides_by_its_record_s_friction_and_damps_by_the_game_s_floor() {
        let body = |unk: [f32; 4]| Body {
            inertia: [1.0; 9],
            centre_of_mass: [0.0; 3],
            mass: 10.0,
            unk,
            unk_words: [0; 8],
        };
        // The commonest record: friction 0.3, damping raised to 0.8, no
        // bounce and no linear damping, whatever +0x38 and +0x40 say.
        let m = BodyMaterial::of(&body([9.0, 0.3, 9.0, 0.3]));
        assert_eq!(m, BodyMaterial::COMMON);
        // One damped harder keeps its own; a garbage one gets the floor.
        assert_eq!(
            BodyMaterial::of(&body([0.3, 0.7, 0.3, 1.0])).angular_damping,
            1.0
        );
        assert_eq!(BodyMaterial::of(&body([0.3, 0.7, 0.3, 1.0])).friction, 0.7);
        let nan = BodyMaterial::of(&body([0.3, 0.3, f32::NAN, f32::NAN]));
        assert_eq!(nan.angular_damping, MIN_ANGULAR_DAMPING);
    }

    // The 360's sweep rule (0x821A0E90): half the thinnest side, speed x
    // step x 3.75 over it, decided on one call in three.
    #[test]
    fn a_sweep_looks_when_a_step_s_move_ahead_passes_its_size() {
        let mut s = Sweep::of(Vec3::new(0.5, 2.0, 1.0));
        assert_eq!(s.size, 0.25);
        // 0.25 / (3.75 / 60) = 4 m/s.
        assert!(!s.looks(3.9, DT) && s.looks(4.1, DT));
        assert!(!s.looks(0.0, DT));
        assert_eq!(s.call(10.0, DT), Some(true));
        assert_eq!(s.call(0.0, DT), None);
        assert_eq!(s.call(0.0, DT), None);
        assert_eq!(s.call(0.0, DT), Some(false));
    }

    // A loose piece lying still sweeps nothing; one flung fast does, and
    // only from the call that decides.
    #[test]
    fn only_a_fast_piece_keeps_its_continuous_collision() {
        let mut p = ready();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.25), 10.0);
        let still = p.add_debris(
            &piece,
            Mat4::from_translation(Vec3::new(0.0, 50.0, 0.0)),
            Vec3::ZERO,
            Vec3::ZERO,
        );
        let flung = p.add_debris(
            &piece,
            Mat4::from_translation(Vec3::new(20.0, 50.0, 0.0)),
            Vec3::new(30.0, 0.0, 0.0),
            Vec3::ZERO,
        );
        let h = |id: DebrisId| p.debris[id.0].unwrap();
        let (hs, hf) = (h(still), h(flung));
        assert!(p.ccd_on(hs) && p.ccd_on(hf), "made with it");
        p.step(DT);
        assert!(!p.ccd_on(hs), "still: off");
        assert!(p.ccd_on(hf), "fast: on");
        assert_eq!(p.sweeps[&hf].size, 0.25);
    }

    #[test]
    fn a_flung_piece_is_held_to_havok_s_speeds() {
        let mut p = ready();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.25), 10.0);
        let at = Mat4::from_translation(Vec3::new(0.0, 50.0, 0.0));
        let id = p.add_debris(&piece, at, Vec3::new(500.0, 0.0, 0.0), Vec3::splat(40.0));
        let before = p.debris_place(id).unwrap().w_axis.x;
        p.step(DT);
        p.step(DT);
        let moved = p.debris_place(id).unwrap().w_axis.x - before;
        assert!(moved < MAX_LINEAR_SPEED * 2.0 * DT * 1.05, "{moved}");
    }

    #[test]
    fn goods_added_asleep_in_a_sleeping_beds_collision_stay_asleep_and_still() {
        // As the 360 adds OilCon020's crates (Xenia p769a): at their
        // authored places, at rest, once the truck under them sleeps, and
        // where that puts them in its bed's collision (the truck settled
        // under them). Nothing awake touches them, so none moves.
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 400.0);
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let parked = VehicleControls {
            parked: true,
            ..VehicleControls::default()
        };
        let mut k = 0;
        while !p.vehicle_asleep(id) && k < 600 {
            p.drive(id, parked);
            p.step(DT);
            k += 1;
        }
        assert!(p.vehicle_asleep(id), "the car never slept");
        // Its bed's plate 1.0 to 1.04 m up and the rails 0.3 m up.
        let sheet = |y: f32| {
            [
                Vec3::new(-1.0, y, -2.2),
                Vec3::new(1.0, y, -2.2),
                Vec3::new(1.0, y, 0.0),
                Vec3::new(-1.0, y, 0.0),
            ]
        };
        let mut v = sheet(1.04).to_vec();
        v.extend(sheet(1.0));
        v.extend(sheet(0.3));
        let t = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 6, 5],
            [4, 7, 6],
            [8, 10, 9],
            [8, 11, 10],
        ];
        let bed = CollisionShape::mesh(&v, &t).unwrap();
        assert!(p.add_bed(id, &bed));
        let place = p.vehicle_transform(id).unwrap();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::new(0.45, 0.13, 0.19), 13.0);
        // Two in each of two rows: one through the plate, one on it, one
        // under it, one overlapping its neighbour.
        let spots = [
            Vec3::new(-0.5, 0.98, -0.5),
            Vec3::new(0.5, 1.2, -0.5),
            Vec3::new(-0.5, 0.75, -1.2),
            Vec3::new(0.3, 1.1, -1.2),
        ];
        let crates: Vec<(DebrisId, Mat4)> = spots
            .into_iter()
            .map(|c| {
                let at = place * Mat4::from_translation(c);
                (p.add_cargo(&piece, at), at)
            })
            .collect();
        for _ in 0..1200 {
            p.drive(id, parked);
            p.step(DT);
        }
        assert!(p.vehicle_asleep(id), "the car woke");
        for (c, at) in crates {
            assert_eq!(p.debris_asleep(c), Some(true), "a crate woke");
            // At most the one step Rapier runs a body just added awake
            // (9 m/s² for 1/60 s: 2.5 mm).
            let moved = p.debris_place(c).unwrap().w_axis.distance(at.w_axis);
            assert!(moved < 0.003, "a crate moved {moved}");
        }
    }

    #[test]
    fn goods_pressed_into_a_beds_tailgate_stay_in_the_bed() {
        // A floor and a tailgate 3.7 cm thick (as the T300's: its inside
        // faces the load, its outside away), seven rows of crates against
        // the gate, and a truck that pulls away hard (12 m/s²): the gate
        // holds them all (nightly PirCon002: with continuous collision on
        // the goods, the T300's rum crates went out through it).
        let mut p = ready();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..120 {
            p.step(DT);
        }
        let v = [
            Vec3::new(-1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, -2.2),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.6, -2.2),
            Vec3::new(1.0, 1.6, -2.2),
            Vec3::new(-1.0, 1.0, -2.237),
            Vec3::new(1.0, 1.0, -2.237),
            Vec3::new(-1.0, 1.6, -2.237),
            Vec3::new(1.0, 1.6, -2.237),
        ];
        // Floor up; the gate's inside towards +z, its outside (3.7 cm on,
        // the truck's own outer skin) towards -z.
        let bed = CollisionShape::mesh(
            &v,
            &[
                [0, 2, 1],
                [0, 3, 2],
                [0, 1, 5],
                [0, 5, 4],
                [6, 9, 7],
                [6, 8, 9],
            ],
        )
        .unwrap();
        assert!(p.add_bed(id, &bed));
        let place = p.vehicle_transform(id).unwrap();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::new(0.14, 0.2, 0.14), 20.0);
        let goods: Vec<DebrisId> = (0..4)
            .flat_map(|i| (0..7).map(move |j| (i, j)))
            .map(|(i, j)| {
                let at = Vec3::new(-0.6 + 0.4 * i as f32, 1.19, -2.12 + 0.27 * j as f32);
                p.add_cargo(&piece, place * Mat4::from_translation(at))
            })
            .collect();
        for k in 0..120 {
            let up = p.vehicle_velocity(id).y;
            p.set_vehicle_velocity(id, Vec3::new(0.0, up, 12.0 * k as f32 * DT));
            p.step(DT);
        }
        let place = p.vehicle_transform(id).unwrap();
        for g in goods {
            let on = place.inverse() * p.debris_place(g).unwrap();
            assert!(on.w_axis.z > -2.2 && on.w_axis.y > 1.0, "{}", on.w_axis);
        }
    }

    #[test]
    fn goods_ride_loose_on_a_bed_and_slide_when_it_stops_short() {
        // A car's bed holds nothing by friction while it is upright (its
        // hull's, [`car_hull_friction`]): rolling on as the car slows,
        // the crate slides forward of where it was put (z -1.1).
        let rolling = crate_on_bed(0.3, false);
        assert!(rolling > -0.9, "{rolling}");
        // Stopped short, it slides on to the front, however hard it holds.
        let stopped = crate_on_bed(0.3, true);
        assert!(stopped > rolling, "{stopped}");
        let held = crate_on_bed(1.5, true);
        assert!((held - stopped).abs() < 0.05, "{held} {stopped}");
    }

    /// What [`loaded_truck_into_a_wall`] saw.
    #[derive(Debug)]
    struct LoadedCrash {
        /// The truck's forward speed before the step it first touched the
        /// wall in, m/s; none if it never did.
        met_at: Option<f32>,
        /// The most its velocity changed in one step from that step on, m/s
        /// (nothing before the wall counts); 0 without a touch.
        jolt: f32,
        /// How many of the six crates end on the bed.
        aboard: usize,
        /// The furthest back any crate ends, world z (all start under 0).
        back: f32,
        /// How many crates went off the bed over its walls, and how many
        /// through them: by whether a crate's middle was above the walls'
        /// tops in the first step that ended with it off the bed.
        over: usize,
        through: usize,
        /// How many crates end on the ground.
        down: usize,
    }

    /// A parked truck added asleep with six crates loaded asleep on its bed
    /// (walls 0.5 m), then driven by the pad at a wall whose face is at
    /// `wall`, world z. The throttle is on whenever it is under `cap` m/s,
    /// until its body touches the wall, and off for the 6 s after that. It
    /// has 30 s to get there.
    fn loaded_truck_into_a_wall(cap: f32, wall: f32) -> LoadedCrash {
        let mut p = ready();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..120 {
            p.step(DT);
        }
        let corners = [[-1.0, -2.2], [1.0, -2.2], [1.0, -0.2], [-1.0, -0.2]];
        let v: Vec<Vec3> = [1.0, 1.5]
            .iter()
            .flat_map(|&y| corners.map(|[x, z]| Vec3::new(x, y, z)))
            .collect();
        let mut faces = vec![[0, 2, 1], [0, 3, 2]];
        for i in 0..4u32 {
            let j = (i + 1) % 4;
            faces.extend([[i, j, j + 4], [i, j + 4, i + 4]]);
        }
        let bed = CollisionShape::mesh(&v, &faces).unwrap();
        p.sleep_vehicle(id);
        assert!(p.add_bed(id, &bed));
        let place = p.vehicle_transform(id).unwrap();
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::new(0.14, 0.2, 0.14), 20.0);
        let goods: Vec<DebrisId> = (0..6u8)
            .map(|k| {
                let (x, z) = (f32::from(k % 3) - 1.0, f32::from(k / 3));
                let at = Vec3::new(x * 0.6, 1.21, z * 0.6 - 1.4);
                p.add_cargo(&piece, place * Mat4::from_translation(at))
            })
            .collect();
        let key = StaticKey::Object(7);
        p.add_static(
            key,
            &CollisionShape::cuboid(Vec3::new(10.0, 4.0, 1.0)),
            Vec3::new(0.0, 4.0, wall + 1.0),
            Quat::IDENTITY,
        );
        for _ in 0..30 {
            p.step(DT);
        }
        for &g in &goods {
            assert_eq!(p.debris_asleep(g), Some(true));
        }
        let on_bed = |p: &Physics, g: DebrisId| {
            let place = p.vehicle_transform(id).unwrap();
            let at = (place.inverse() * p.debris_place(g).unwrap())
                .w_axis
                .truncate();
            let on = at.x.abs() < 1.0 && at.z > -2.2 && at.z < -0.2 && at.y > 1.0;
            (on, at)
        };
        let (mut met_at, mut jolt) = (None, 0.0f32);
        let mut left_at = vec![None; goods.len()];
        let mut left = (30.0 / DT) as usize;
        while left > 0 {
            left -= 1;
            let before = p.vehicle_velocity(id);
            let go = met_at.is_none() && before.z < cap;
            p.drive(
                id,
                VehicleControls {
                    throttle: if go { 1.0 } else { 0.0 },
                    ..VehicleControls::default()
                },
            );
            p.step(DT);
            if met_at.is_none() && p.vehicle_static_hits(id).iter().any(|h| h.0 == key) {
                met_at = Some(before.z);
                left = (6.0 / DT) as usize;
            }
            if met_at.is_some() {
                jolt = jolt.max((p.vehicle_velocity(id) - before).length());
            }
            for (&g, out) in goods.iter().zip(&mut left_at) {
                let (on, at) = on_bed(&p, g);
                if !on && out.is_none() {
                    *out = Some(at);
                }
            }
        }
        let aboard = goods.iter().filter(|&&g| on_bed(&p, g).0).count();
        let back = goods
            .iter()
            .map(|&g| p.debris_place(g).unwrap().w_axis.z)
            .fold(f32::MAX, f32::min);
        LoadedCrash {
            met_at,
            jolt,
            aboard,
            back,
            over: left_at.iter().flatten().filter(|at| at.y > 1.5).count(),
            through: left_at.iter().flatten().filter(|at| at.y <= 1.5).count(),
            down: goods
                .iter()
                .filter(|&&g| p.debris_place(g).unwrap().w_axis.y < 0.5)
                .count(),
        }
    }

    // Issue 1644: goods loaded asleep wake with their truck and ride it. A
    // gentle bump into a wall leaves them all on the bed.
    #[test]
    fn a_gentle_bump_keeps_goods_loaded_asleep_on_their_bed() {
        let hit = loaded_truck_into_a_wall(3.0, 39.0);
        let at = hit.met_at.expect("it never touched the wall");
        assert!((2.0..5.0).contains(&at), "not a gentle bump: {hit:?}");
        assert!(hit.jolt > 1.5, "no real impact: {hit:?}");
        assert_eq!(hit.aboard, 6, "{hit:?}");
        assert!(hit.back > 30.0, "left behind: {hit:?}");
    }

    /// [`loaded_truck_into_a_wall`] for each `(cap, wall)`, eight at once.
    fn loaded_truck_crashes(runs: &[(f32, f32)]) -> Vec<LoadedCrash> {
        runs.chunks(8)
            .flat_map(|some| {
                std::thread::scope(|s| {
                    let all: Vec<_> = some
                        .iter()
                        .map(|&(cap, wall)| s.spawn(move || loaded_truck_into_a_wall(cap, wall)))
                        .collect();
                    all.into_iter()
                        .map(|run| run.join().unwrap())
                        .collect::<Vec<_>>()
                })
            })
            .collect()
    }

    // The same at full speed, from three run-ups, as how many go is not
    // steady: none is left asleep where it was loaded, some leave, and all of
    // those over the bed's thin walls, not through them (GAPS P10 had most
    // through: [`cargo_bed`]). No throw; a solid bed's figures are there.
    #[test]
    fn a_crash_at_full_speed_takes_some_goods_off_the_bed() {
        let hits = loaded_truck_crashes(&[(100.0, 39.0), (100.0, 42.0), (100.0, 48.0)]);
        for hit in &hits {
            let at = hit.met_at.expect("it never touched the wall");
            assert!(at > 20.0, "not at full speed: {hit:?}");
            assert!(hit.jolt > 15.0, "not a hard crash: {hit:?}");
            assert!(hit.back > 30.0, "left behind: {hit:?}");
            assert_eq!(hit.through, 0, "through the bed: {hit:?}");
        }
        assert!(hits.iter().any(|h| h.aboard < 6), "all stayed: {hits:?}");
    }

    // Prints the figures in GAPS P10 (run with `--ignored --nocapture`).
    #[test]
    #[ignore = "prints the crash speed sweep; checks only that each run hits"]
    fn loaded_truck_crash_speed_sweep() {
        let caps = [
            3.0, 5.0, 7.5, 10.0, 12.5, 15.0, 17.5, 18.0, 18.5, 19.0, 19.5, 20.0, 20.25, 20.5,
            20.75, 21.0, 21.25, 21.5,
        ];
        let walls = [
            25.0, 30.0, 35.0, 38.0, 38.5, 39.0, 39.5, 40.0, 42.0, 45.0, 48.0,
        ];
        let runs: Vec<(f32, f32)> = caps
            .map(|cap| (cap, 39.0))
            .into_iter()
            .chain(walls.map(|wall| (100.0, wall)))
            .collect();
        println!("cap, wall: met at, jolt | aboard, over, through, down");
        for ((cap, wall), h) in runs.iter().zip(loaded_truck_crashes(&runs)) {
            let at = h.met_at.expect("it never touched the wall");
            println!(
                "{cap}, {wall}: {at:.1}, {:.1} | {}, {}, {}, {}",
                h.jolt, h.aboard, h.over, h.through, h.down
            );
        }
    }

    #[test]
    fn steps_over_a_loose_piece_lying_in_the_way() {
        let mut p = ready();
        // A board 0.1 m thick knocked down across her way at z = 3, as
        // a static of its height is stepped over (the capsule's round
        // bottom, 0.1 m up).
        let plank = LoosePiece::block(None, Vec3::ZERO, Vec3::new(2.0, 0.05, 0.15), 30.0);
        let at = Mat4::from_translation(Vec3::new(0.0, 0.06, 3.0));
        let id = p.add_debris(&plank, at, Vec3::ZERO, Vec3::ZERO);
        for _ in 0..60 {
            p.step(DT);
        }
        let lying = p.debris_place(id).unwrap().w_axis;
        assert!((lying.z - 3.0).abs() < 0.1 && lying.y < 0.2, "{lying}");
        let mut c = Character::new(Vec3::ZERO);
        walk(&p, &mut c, Vec3::new(0.0, 0.0, 4.0), 3.0);
        assert!(c.position.z > 5.0, "held by the plank: {}", c.position);
    }

    /// Two faces 3 m up either side, `deg` steep, off a line along z that
    /// rises at `rise` degrees, and someone come to rest between them.
    fn in_a_crevice(deg: f32, rise: f32) -> (Physics, Character) {
        let mut p = ready();
        let (s, c) = deg.to_radians().sin_cos();
        let (w, h) = (3.0 * c, 3.0 * s);
        let up = rise.to_radians().tan() * 20.0;
        let v = [
            Vec3::new(0.0, 25.0 - up, -20.0),
            Vec3::new(0.0, 25.0 + up, 20.0),
            Vec3::new(w, 25.0 + h + up, 20.0),
            Vec3::new(w, 25.0 + h - up, -20.0),
            Vec3::new(-w, 25.0 + h - up, -20.0),
            Vec3::new(-w, 25.0 + h + up, 20.0),
        ];
        let tris = [[0, 1, 2], [0, 2, 3], [0, 4, 5], [0, 5, 1]];
        let shape = CollisionShape::mesh(&v, &tris).unwrap();
        p.add_static(StaticKey::Object(1), &shape, Vec3::ZERO, Quat::IDENTITY);
        p.step(DT);
        let mut c = Character::new(Vec3::new(0.0, 26.5, 0.0));
        walk(&p, &mut c, Vec3::ZERO, 2.0);
        (p, c)
    }

    // The 360's support check (0x82691450) finds a person held between two
    // faces each over the slope limit borne by them, so she walks along
    // the crevice and jumps in it (0x8268D2C0). Rapier's controller left
    // her where she was: 0 m walked, and 0 to 0.13 m jumped.
    #[test]
    fn a_crevice_steeper_than_the_slope_limit_does_not_hold_her() {
        for (deg, rise) in [(62.0, 0.0), (70.0, 0.0), (62.0, 20.0), (70.0, 20.0)] {
            let (p, c) = in_a_crevice(deg, rise);
            assert!(c.grounded, "{deg}/{rise}: not standing");
            for way in [Vec3::Z, Vec3::NEG_Z, Vec3::new(0.7, 0.0, 0.7)] {
                let mut d = c;
                walk(&p, &mut d, way * 7.0, 2.0);
                let gone = (d.position - c.position).with_y(0.0).length();
                let least = 2.0 * 7.0 * way.z.abs() * 0.85;
                assert!(gone > least, "{deg}/{rise} {way}: walked {gone:.2} m");
                assert!(d.grounded, "{deg}/{rise} {way}: let go");
            }
            // Into a side she gets no higher.
            let mut d = c;
            walk(&p, &mut d, Vec3::X * 7.0, 2.0);
            assert!(
                d.position.y - c.position.y < 0.5,
                "{deg}/{rise}: climbed the side to {}",
                d.position
            );
        }
    }

    #[test]
    fn a_jump_in_a_crevice_rises_as_one_on_the_flat() {
        let height = |p: &Physics, c: &Character| {
            let mut j = *c;
            p.move_character(&mut j, Vec3::ZERO, Some(6.0), DT);
            let mut top = 0.0f32;
            for _ in 0..120 {
                p.move_character(&mut j, Vec3::ZERO, None, DT);
                top = top.max(j.position.y - c.position.y);
            }
            assert!(j.grounded, "never landed: {}", j.position);
            top
        };
        let mut p = ready();
        p.step(DT);
        let mut flat = Character::new(Vec3::ZERO);
        walk(&p, &mut flat, Vec3::ZERO, 1.0);
        let flat = height(&p, &flat);
        for deg in [62.0, 70.0] {
            let (p, c) = in_a_crevice(deg, 0.0);
            let up = height(&p, &c);
            assert!(
                (up - flat).abs() < 0.1,
                "{deg}: {up:.2} m, flat {flat:.2} m"
            );
        }
    }

    #[test]
    fn walks_up_gentle_slopes_only() {
        let ramp = |deg: f32| {
            let mut p = ready();
            let (s, c) = deg.to_radians().sin_cos();
            // A 20 m ramp rising along +z from z = 2.
            let v = [
                Vec3::new(-5.0, 0.0, 0.0),
                Vec3::new(5.0, 0.0, 0.0),
                Vec3::new(5.0, 20.0 * s, 20.0 * c),
                Vec3::new(-5.0, 20.0 * s, 20.0 * c),
            ];
            let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
            p.add_static(
                StaticKey::Object(1),
                &shape,
                Vec3::new(0.0, 0.0, 2.0),
                Quat::IDENTITY,
            );
            p.step(DT);
            let mut ch = Character::new(Vec3::ZERO);
            walk(&p, &mut ch, Vec3::new(0.0, 0.0, 4.0), 4.0);
            ch.position.y
        };
        assert!(ramp(30.0) > 3.0, "30 degrees should be climbable");
        assert!(ramp(65.0) < 1.5, "65 degrees should not be");
    }

    #[test]
    fn a_car_on_its_wheels_is_grounded_and_on_its_roof_flipped() {
        // 0x82189A68 / 0x82189A00: grounded with a wheel touching; flipped
        // with its up axis under 0.5 high and none touching.
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let upright = p.add_vehicle(&car(), Vec3::new(0.0, 0.5, 0.0), 0.0);
        let roof = p.add_vehicle_turned(
            &car(),
            Vec3::new(20.0, 2.0, 0.0),
            Quat::from_rotation_z(std::f32::consts::PI),
        );
        let high = p.add_vehicle(&car(), Vec3::new(-20.0, 50.0, 0.0), 0.0);
        for _ in 0..30 {
            p.step(1.0 / 60.0);
        }
        assert_eq!(p.vehicle_grounded(upright, true), Some(true));
        assert_eq!(p.vehicle_flipped(upright, true), Some(false));
        assert_eq!(p.vehicle_grounded(roof, true), Some(false));
        assert_eq!(p.vehicle_flipped(roof, true), Some(true));
        assert_eq!(p.vehicle_grounded(high, true), Some(false));
        // Anything not a car stands on the ground and never flips.
        assert_eq!(p.vehicle_grounded(high, false), Some(true));
        assert_eq!(p.vehicle_flipped(roof, false), Some(false));
    }

    pub(super) fn car() -> VehicleSpec {
        use crate::vehicle::WheelSpec;
        let wheel = |x: f32, z: f32| WheelSpec {
            centre: Vec3::new(x, 0.35, z),
            radius: 0.35,
            width: 0.25,
            steers: z > 0.0,
            up: Vec3::Y,
        };
        VehicleSpec {
            model: 1,
            kind: "car".into(),
            label: "test".into(),
            node_names: Vec::new(),
            armed: Vec::new(),
            wheels: vec![
                wheel(-0.9, 1.4),
                wheel(0.9, 1.4),
                wheel(-0.9, -1.3),
                wheel(0.9, -1.3),
            ],
            bounds: (Vec3::new(-1.0, 0.0, -2.2), Vec3::new(1.0, 1.5, 2.2)),
            seat: None,
            door: None,
            seating: None,
            entrances: Vec::new(),
            tracked: false,
            road_wheels: Vec::new(),
            rest: Vec::new(),
            node_wheel: Vec::new(),
            node_rolls: Vec::new(),
            mass: 1400.0,
            turret: Vec::new(),
            pivot: None,
            muzzle: None,
            gun: Vec::new(),
            gun_pivot: None,
            muzzle_on_gun: false,
            elevation: (0.0, 0.0),
            hull: (Vec3::new(-1.0, 0.0, -2.2), Vec3::new(1.0, 1.5, 2.2)),
            turret_box: None,
            rotors: Vec::new(),
            tilts: Vec::new(),
            bomb_bay: None,
            node_parents: Vec::new(),
            aimers: Vec::new(),
            unarmed: false,
            damage: None,
            chassis: None,
            shapes: Default::default(),
            spring_wheels: None,
            material: None,
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: Default::default(),
            turret_mass: None,
            gun_body: None,
            wreck: None,
            tuning: crate::VehicleTuning::default(),
        }
    }

    #[test]
    fn a_car_without_a_template_mass_keeps_its_chassis_record_s() {
        // 0x82182848: a body builder handed no mass above 0 keeps its
        // `PHY2` record's; a template's `Mass` replaces it.
        let mass = |p: &Physics, id: VehicleId| p.vehicles[id.0].as_ref().unwrap().mass;
        let record = crate::vehicle::Chassis {
            mass: 5000.0,
            inertia: Mat3::from_diagonal(Vec3::new(4000.0, 5000.0, 2000.0)),
            centre_of_mass: Vec3::new(0.0, 0.5, 0.0),
        };
        let mut p = Physics::new();
        let bare = VehicleSpec {
            chassis: Some(record),
            ..car()
        };
        let id = p.add_vehicle(&bare, Vec3::ZERO, 0.0);
        assert_eq!(mass(&p, id), 5000.0);
        let mut tuned = bare.clone();
        tuned.tuning.mass = Some(1500.0);
        tuned.mass = 1500.0;
        let id = p.add_vehicle(&tuned, Vec3::new(10.0, 0.0, 0.0), 0.0);
        assert_eq!(mass(&p, id), 1500.0);
        // Neither: the mass by kind it was made with.
        let id = p.add_vehicle(&car(), Vec3::new(20.0, 0.0, 0.0), 0.0);
        assert_eq!(mass(&p, id), car().mass);
    }

    fn boat() -> VehicleSpec {
        let hull = (Vec3::new(-1.2, -0.7, -3.0), Vec3::new(1.2, 1.0, 3.0));
        VehicleSpec {
            kind: crate::vehicle::BOAT.into(),
            wheels: Vec::new(),
            bounds: hull,
            hull,
            mass: 2000.0,
            ..car()
        }
    }

    pub(super) fn helicopter() -> VehicleSpec {
        let hull = (Vec3::new(-6.0, 0.0, -7.0), Vec3::new(6.0, 3.5, 7.0));
        VehicleSpec {
            kind: crate::vehicle::HELICOPTER.into(),
            wheels: Vec::new(),
            bounds: hull,
            hull,
            mass: 8300.0,
            tuning: crate::VehicleTuning {
                // The AH-1Z's.
                flight: Some(crate::tuning::FlightTuning {
                    climb: 25.0,
                    forward: 30.0,
                    sideways: 30.0,
                    forward_accel: 0.8,
                    sideways_accel: 1.0,
                    yaw: 3.5,
                    yaw_accel: 3.0,
                    yaw_damp: 1.0,
                    pitch: 0.4,
                    pitch_accel: 0.9,
                    roll_forward: 0.5,
                    roll_side: 0.3,
                    roll_accel: 1.0,
                    low_speed_yaw: 6.5,
                    low_speed: 25.0,
                    high_speed_yaw_loss: 0.2,
                    bank_speed: 25.0,
                    roll_bank: 0.3,
                    bank_yaw: 5.0,
                    no_input_inertia: 0.6,
                }),
                ..Default::default()
            },
            ..car()
        }
    }

    /// The Piranha's chassis in short (from samples, model 79905d82): an
    /// outer hull on a boat's layer 28, whose top over the boarding seats
    /// is 1.55 m up, and a deck mesh on layer 29, flat at 1.06 m over the
    /// stern well; the seats' hardpoint is 0.90 m up.
    fn piranha_like(walk: bool) -> VehicleSpec {
        let (lo, hi) = (Vec3::new(-1.2, -0.6, -5.0), Vec3::new(1.2, 1.55, 5.0));
        let outer: Vec<Vec3> = (0..8)
            .map(|i| {
                Vec3::new(
                    if i & 1 == 0 { lo.x } else { hi.x },
                    if i & 2 == 0 { lo.y } else { hi.y },
                    if i & 4 == 0 { lo.z } else { hi.z },
                )
            })
            .collect();
        let deck = vec![
            Vec3::new(-1.1, 1.06, -5.0),
            Vec3::new(1.1, 1.06, -5.0),
            Vec3::new(1.1, 1.06, -1.0),
            Vec3::new(-1.1, 1.06, -1.0),
        ];
        VehicleSpec {
            shapes: vec![outer, deck.clone()].into(),
            walk: std::sync::Arc::new(if walk {
                crate::vehicle::Walk {
                    through: vec![0, 1],
                    decks: vec![(deck, vec![[0, 2, 1], [0, 3, 2]])],
                }
            } else {
                crate::vehicle::Walk::default()
            }),
            ..boat()
        }
    }

    #[test]
    fn stood_up_at_a_boats_seat_she_stands_on_its_deck_not_on_its_outer_hull() {
        let seat = Vec3::new(-0.92, 0.90, -3.45);
        // Put down there as the game lands a person: on what is under a
        // spot 2 m over it, then 5 s standing.
        let stand = |boat_walk: bool| {
            let mut p = Physics::new();
            p.add_vehicle(&piranha_like(boat_walk), Vec3::ZERO, 0.0);
            p.step(DT);
            let from = seat + Vec3::Y * 2.0;
            let floor = from.y - p.cast_ray_footing(from, Vec3::NEG_Y, 60.0).unwrap();
            let mut c = Character::new(seat.with_y(floor + 0.05));
            walk(&p, &mut c, Vec3::ZERO, 5.0);
            c
        };
        // As the 360 builds a boat (layer preset 4): she stands on the
        // deck in the well, and stays there.
        let c = stand(true);
        assert!(c.grounded, "{c:?}");
        assert!((c.position.y - 1.06).abs() < 0.08, "{c:?}");
        assert!(
            (c.position.with_y(0.0) - seat.with_y(0.0)).length() < 0.05,
            "{c:?}"
        );
        // As a car's are (every shape met as its points' hull): the outer
        // hull's top shuts the well, and she is stood on it, 0.65 m over
        // the seat.
        let c = stand(false);
        assert!((c.position.y - 1.55).abs() < 0.08, "{c:?}");
    }

    #[test]
    fn a_motorbike_stays_up_and_leans_into_a_turn() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(2000.0, 1.0, 2000.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let wheel = |z: f32| crate::vehicle::WheelSpec {
            centre: Vec3::new(0.0, 0.3, z),
            radius: 0.3,
            width: 0.15,
            steers: z > 0.0,
            up: Vec3::Y,
        };
        let hull = (Vec3::new(-0.45, 0.0, -1.1), Vec3::new(0.45, 1.3, 1.1));
        let bike = VehicleSpec {
            wheels: vec![wheel(0.7), wheel(-0.75)],
            bounds: hull,
            hull,
            mass: 250.0,
            ..car()
        };
        assert!(bike.is_bike());
        let id = p.add_vehicle(&bike, Vec3::new(0.0, 0.2, 0.0), 0.0);
        let place = |p: &Physics| p.vehicle_transform(id).unwrap();
        for _ in 0..120 {
            p.drive(
                id,
                VehicleControls {
                    parked: true,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        assert!(
            place(&p).transform_vector3(Vec3::Y).y > 0.98,
            "stands parked"
        );
        for _ in 0..240 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        assert!(
            place(&p).transform_vector3(Vec3::Y).y > 0.98,
            "upright riding"
        );
        assert!(
            p.vehicle_speed(id) > 5.0,
            "rides at {}",
            p.vehicle_speed(id)
        );
        let before = place(&p).transform_vector3(Vec3::Z);
        for _ in 0..60 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    steer: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let m = place(&p);
        assert!(
            before.cross(m.transform_vector3(Vec3::Z)).y > 0.0,
            "turned left"
        );
        assert!(m.transform_vector3(Vec3::X).y < -0.1, "leans left");
        // Under 44.7 degrees over a second into the turn (43.9 with its box
        // sliding free as a car's hull, 41.5 held by the invented 0.6 it
        // had; 45.5 when its springs pushed at their contacts): its springs push at their
        // tops, as the 360's do ([`stand`]), so the turn pulls it less far
        // past the lean its balance asks (the island's bikes within 11
        // degrees of it at full lock, biketest; up to 28 past before).
        let up = m.transform_vector3(Vec3::Y).y;
        assert!(up > 0.71, "still up: {up}");
    }

    /// The Offroad Motorcycle (AL)'s `Bike*` fields, the weakest.
    const OFFROAD: BikeTuning = BikeTuning {
        roll_rate: 1.3,
        roll_angle: (0.7, 0.5),
        roll_input: 0.1,
        roll: 10.0,
        wheelie: 0.85,
        pitch_strength: (40.0, 50.0),
        pitch_high_speed: 1.0,
        wheelie_steer: 2.0,
        side_damp: 10.0,
        damp: [6.0, 10.0, 0.0],
        air: (2.0, 1.5),
        low_speed: 65.0 / 3.6,
        inertia: [0.5, 0.3, 0.5],
        centre_of_mass: [0.0; 3],
    };
    /// Its springs, its record's.
    const OFFROAD_SPRINGS: Springs = Springs {
        strength: (70.0, 70.0),
        damping: (10.0, 10.0),
        stretch: (0.1, 0.1),
        squeeze: (0.1, 0.1),
        extra: 0.05,
        gravity_factor: 1.7,
        radius: (0.0, 0.0),
    };
    /// Its engine and gearbox, its record's.
    const OFFROAD_ENGINE: EngineTuning = EngineTuning {
        torque: 65.0,
        rpm: (1000.0, 5000.0, 8000.0),
        upshift: 7000.0,
        downshift: 4000.0,
        clutch_delay: 0.0,
        primary: 5.0,
        gears: [2.0, 1.35, 0.9, 0.6, 0.4],
        reverse: 1.0,
        radius: 0.32,
        front_radius: 0.32,
        torque_at: (1.0, 1.0),
        reverse_speed: 50.0 / 3.6,
        slip: 0.0,
        split: 0.5,
    };

    #[test]
    fn the_weakest_bike_template_stands_back_up_after_a_shove() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(2000.0, 1.0, 2000.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let wheel = |z: f32| crate::vehicle::WheelSpec {
            centre: Vec3::new(0.0, 0.3, z),
            radius: 0.3,
            width: 0.15,
            steers: z > 0.0,
            up: Vec3::Y,
        };
        let hull = (Vec3::new(-0.45, 0.0, -1.1), Vec3::new(0.45, 1.3, 1.1));
        let mut bike = VehicleSpec {
            wheels: vec![wheel(0.7), wheel(-0.75)],
            bounds: hull,
            hull,
            mass: 300.0,
            ..car()
        };
        bike.tuning.bike = Some(OFFROAD);
        bike.tuning.springs = Some(OFFROAD_SPRINGS);
        bike.tuning.engine = Some(OFFROAD_ENGINE);
        // At its record's top speed, 110 km/h, with its record's 1.7 x
        // weight (the 360 balance, 0x8219D800, holds it up there).
        bike.tuning.max_speed = Some(110.0 / 3.6);
        let id = p.add_vehicle(&bike, Vec3::new(0.0, 0.2, 0.0), 0.0);
        let up = |p: &Physics| p.vehicle_transform(id).unwrap().transform_vector3(Vec3::Y);
        let ahead = VehicleControls {
            throttle: 1.0,
            ..Default::default()
        };
        for _ in 0..240 {
            p.drive(id, ahead);
            p.step(DT);
        }
        assert!(up(&p).y > 0.99, "upright riding");
        let m = p.vehicle_transform(id).unwrap();
        let at = m.transform_point3(Vec3::Y);
        p.push_vehicle(id, m.transform_vector3(Vec3::X) * 300.0 * 1.5, at);
        let mut most = 1.0f32;
        // The 360 balance stands it back up (0x8219D800).
        for _ in 0..600 {
            p.drive(id, ahead);
            p.step(DT);
            most = most.min(up(&p).y);
        }
        assert!(most < 0.995, "the shove rolls it ({most})");
        assert!(most > 0.5, "without tipping it over ({most})");
        let end = up(&p).y;
        assert!(end > 0.9986, "back up within 3 degrees in 10 s ({end})");
    }

    /// A two-wheeled bike on the Offroad's record, steering by `handling`,
    /// brought up to `kmh` and then steered `stick` left with the throttle
    /// open for `seconds`, driven by its wheels as hers is but without what
    /// she adds ([`PlayerCar`]): its front wheel's angle, radians, and how
    /// fast it turns, degrees a second, both left positive.
    fn bike_turn(
        handling: crate::tuning::Handling,
        kmh: f32,
        stick: f32,
        seconds: f32,
    ) -> (f32, f32) {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 2000.0);
        let wheel = |z: f32| crate::vehicle::WheelSpec {
            centre: Vec3::new(0.0, 0.3, z),
            radius: 0.3,
            width: 0.15,
            steers: z > 0.0,
            up: Vec3::Y,
        };
        let hull = (Vec3::new(-0.45, 0.0, -1.1), Vec3::new(0.45, 1.3, 1.1));
        let mut bike = VehicleSpec {
            wheels: vec![wheel(0.7), wheel(-0.75)],
            bounds: hull,
            hull,
            mass: 300.0,
            ..car()
        };
        bike.tuning.bike = Some(OFFROAD);
        bike.tuning.springs = Some(OFFROAD_SPRINGS);
        bike.tuning.engine = Some(OFFROAD_ENGINE);
        bike.tuning.max_speed = Some(110.0 / 3.6);
        bike.tuning.handling = Some(handling);
        assert!(bike.is_bike());
        let id = p.add_vehicle(&bike, Vec3::new(0.0, 0.2, -1500.0), 0.0);
        p.set_player_aboard(id, true);
        p.vehicles[id.0].as_mut().unwrap().player_car = None;
        let ride = |p: &mut Physics, steer: f32| {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    steer,
                    ..Default::default()
                },
            );
            p.step(DT);
        };
        for _ in 0..3600 {
            if p.vehicle_speed(id) >= kmh / 3.6 {
                break;
            }
            ride(&mut p, 0.0);
        }
        assert!(p.vehicle_speed(id) >= kmh / 3.6, "reached {kmh} km/h");
        assert!(p.vehicle_spin(id).y.abs() < 0.01, "straight up to it");
        for _ in 0..(seconds / DT).round() as usize {
            ride(&mut p, stick);
        }
        (p.vehicle_wheels(id)[0].0, p.vehicle_spin(id).y.to_degrees())
    }

    /// Issue 1752. A bike's front wheel goes by the 360's rule for every
    /// `_CarPhysicsV2` (0x821A020C, [`crate::tuning::Handling`]), slow and
    /// fast: the stick's share of the lock, less by `HighSpeedSteerLoss`
    /// towards its top speed, reached at the record's swing speed.
    ///
    /// The M151's steering record stands in for a bike's (none of theirs
    /// is written down). The turn rates are what the port does with it,
    /// not measurements of the original.
    #[test]
    fn a_bikes_turn_follows_the_stick_and_its_record_slow_and_fast() {
        let m151 = crate::tuning::Handling {
            steer_lock: 0.7,
            steer_speed: 0.6,
            low_speed: 35.0 / 3.6,
            low_steer_speed: 0.9,
            ..crate::tuning::Handling::DEFAULT
        };
        for (kmh, turns) in [(15.0, 32.0), (70.0, 48.0)] {
            let (wheel, turn) = bike_turn(m151, kmh, 0.1, 0.5);
            // A tenth of the lock, less a tenth at most of that by speed.
            assert!((0.063..=0.07).contains(&wheel), "{kmh}: {wheel}");
            assert!((turn - turns).abs() < 6.0, "{kmh}: {turn} deg/s");
            // More stick, more turn; the other way, the other way.
            let (_, more) = bike_turn(m151, kmh, 0.25, 0.5);
            assert!(more > turn * 1.7, "{kmh}: {turn} then {more}");
            let (_, right) = bike_turn(m151, kmh, -0.1, 0.5);
            assert!((right + turn).abs() < 1.0, "{kmh}: {turn}, {right}");
            // Full stick can't outrun the swing speed: 0.9 rad/s at most
            // slow, 0.6 fast.
            let (wheel, _) = bike_turn(m151, kmh, 1.0, 0.25);
            let most = if kmh > 35.0 { 0.6 } else { 0.9 } * 0.25;
            assert!(wheel > most * 0.6 && wheel <= most, "{kmh}: {wheel}");
        }
        // A record that loses more of its lock with speed turns less for
        // the same stick at speed, and hardly less slow.
        let eased = crate::tuning::Handling {
            high_speed_loss: 0.7,
            ..m151
        };
        let share = |kmh| bike_turn(eased, kmh, 0.1, 0.5).1 / bike_turn(m151, kmh, 0.1, 0.5).1;
        let (slow, fast) = (share(15.0), share(100.0));
        assert!(fast < 0.5 && slow > fast + 0.2, "{slow} slow, {fast} fast");
        // The defaults, which a record with a 0 or missing field used to
        // fall back to, are far sharper.
        let (_, own) = bike_turn(m151, 70.0, 0.25, 0.25);
        let (_, default) = bike_turn(crate::tuning::Handling::DEFAULT, 70.0, 0.25, 0.25);
        assert!(default > own * 2.0, "{own} and {default}");
    }

    /// The Chopper's `_CarPhysicsV2` as its running car held it in the
    /// original (read from its memory while it was ridden, 2026-12-26, issue
    /// 1752).
    const CHOPPER_CAR: PlayerCar = PlayerCar {
        ahead_damp: 0.01,
        spin_damp: [2.0, 3.0, 2.0],
        steer_boost: 5.0,
        low_speed: 40.0 / 3.6,
    };
    const CHOPPER_STEERING: Handling = Handling {
        steer_lock: 0.7,
        steer_speed: 0.75,
        low_speed: 40.0 / 3.6,
        low_steer_speed: 2.0,
        high_speed_loss: 0.73,
        loss_braking: 0.5,
        loss_coasting: 0.72,
        inertia: 0.985,
        no_input_inertia: 0.95,
        diff_sign_inertia: 0.86,
    };
    const CHOPPER_BALANCE: BikeTuning = BikeTuning {
        roll_rate: 0.7,
        roll_angle: (0.6, 0.3),
        roll_input: 0.1,
        roll: 20.0,
        wheelie: 0.5,
        pitch_strength: (6.0, 100.0),
        pitch_high_speed: 1.0,
        wheelie_steer: 2.0,
        side_damp: 10.0,
        damp: [10.0, 10.0, 0.5],
        air: (5.0, 1.5),
        low_speed: 40.0 / 3.6,
        inertia: [1.5, 0.5, 1.5],
        centre_of_mass: [0.0; 3],
    };

    /// The rest of its record and its two wheel nodes, as its template and
    /// its model have them (the user's own copy of the 360 disc; the fields
    /// that were seen in the original's memory agree). `raked`: with its
    /// front spring along its fork, 31.5 degrees back, as the node's up is
    /// and as the original's running wheel held it; else straight up, as our
    /// builds had it before.
    fn chopper(raked: bool) -> VehicleSpec {
        let fork = if raked {
            Vec3::new(0.0, 0.8528, -0.5222)
        } else {
            Vec3::Y
        };
        let wheel = |y: f32, z: f32, radius: f32, up: Vec3| crate::vehicle::WheelSpec {
            centre: Vec3::new(0.0, y, z),
            radius,
            width: 0.15,
            steers: z > 0.0,
            up,
        };
        // A box clear of the ground, in place of its body's shapes.
        let hull = (Vec3::new(-0.45, 0.25, -1.1), Vec3::new(0.45, 1.3, 1.3));
        let mut bike = VehicleSpec {
            wheels: vec![
                wheel(0.319, 1.034, 0.36, fork),
                wheel(0.323, -0.746, 0.32, Vec3::Y),
            ],
            bounds: hull,
            hull,
            mass: 300.0,
            ..car()
        };
        let t = &mut bike.tuning;
        t.max_speed = Some(110.0 / 3.6);
        t.handling = Some(CHOPPER_STEERING);
        t.player_car = Some(CHOPPER_CAR);
        t.bike = Some(CHOPPER_BALANCE);
        t.springs = Some(Springs {
            strength: (25.0, 25.0),
            damping: (3.0, 3.0),
            stretch: (0.1, 0.1),
            squeeze: (0.3, 0.3),
            extra: 0.2,
            gravity_factor: 1.5,
            radius: (0.36, 0.32),
        });
        t.tyres = Some(Tyres {
            rolling: (0.1, 0.1),
            brake: (5.0, 5.0),
            emergency: (0.1, 0.1),
            side: (1.4, 1.4),
            low_speed: 40.0 / 3.6,
            high_speed_grip: 1.5,
            sway: 0.9,
            max_slope: std::f32::consts::FRAC_PI_4,
        });
        t.engine = Some(EngineTuning {
            torque: 50.0,
            rpm: (1000.0, 5000.0, 8000.0),
            upshift: 7000.0,
            downshift: 4000.0,
            clutch_delay: 0.2,
            primary: 3.5,
            gears: [2.0, 1.35, 0.9, 0.6, 0.4],
            reverse: 1.0,
            radius: 0.32,
            front_radius: 0.36,
            torque_at: (1.0, 1.0),
            reverse_speed: 10.0 / 3.6,
            slip: 2000.0,
            split: 0.5,
        });
        bike
    }

    /// The measured rides, side by side with the same raw stick (issue
    /// 1752): how fast it went, km/h, how far the stick was pushed, and its
    /// most turn, degrees a second, in our build of 2026-12-26 and in the
    /// original.
    const RIDES: [(f32, f32, f32, f32); 4] = [
        (21.0, 0.5, 36.0, 9.0),
        (21.0, 1.0, 88.0, 59.0),
        (50.0, 0.5, 36.0, 9.0),
        (50.0, 1.0, 96.0, 57.0),
    ];

    /// What the pad's half push asks (`m2_alpha`'s `car_pad`); a quarter
    /// push asks 0 and a full one 1.
    const HALF_PUSH: f32 = 0.2444;

    /// One push of the stick on the Chopper.
    #[derive(Clone, Debug, Default)]
    struct Push {
        /// Its most turn, degrees a second to the right, the mean of each
        /// third of a second as the original's were measured.
        turn: f32,
        /// The same a second after letting go.
        after: f32,
        /// Its most lean, degrees.
        lean: f32,
        /// How far it has turned and how far it leans, degrees, after each
        /// 1/60 s from the push on (the first as it is pushed).
        track: Vec<(f32, f32)>,
    }

    impl Push {
        /// Its turn and lean `t` seconds after the push.
        fn at(&self, t: f32) -> (f32, f32) {
            self.track[(t * 60.0).round() as usize]
        }
    }

    /// Rides `bike` from a standstill, throttle open, with the steering
    /// `asked` (right positive) for a second from `kmh` on, then let go:
    /// with a player's character aboard, `steadied` as one is ([`PlayerCar`])
    /// or not, as in our builds before that. The game
    /// draws `fps` frames a second and reads the stick once in each; what
    /// time they bring is stepped in whole ticks of 1/60 s, as `m2_alpha`'s
    /// main loop does.
    fn chopper_push(bike: &VehicleSpec, kmh: f32, asked: f32, steadied: bool, fps: f64) -> Push {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 2000.0);
        let id = p.add_vehicle(bike, Vec3::new(0.0, 0.1, -900.0), 0.0);
        p.set_player_aboard(id, true);
        if !steadied {
            p.vehicles[id.0].as_mut().unwrap().player_car = None;
        }
        let (mut lag, mut ticks) = (0.0f64, 0);
        let mut out = Push::default();
        let mut turns = Vec::new();
        let (mut turned, mut pushed) = (0.0, None);
        while turns.len() < 120 {
            // Read with the frame: speed, and how long it has been pushed.
            if pushed.is_none() && p.vehicle_speed(id) * 3.6 >= kmh {
                pushed = Some(ticks);
            }
            let right = match pushed {
                Some(from) if ticks - from < 60 => asked,
                _ => 0.0,
            };
            lag += 1.0 / fps;
            while lag >= 1.0 / 60.0 - 1e-9 {
                lag -= 1.0 / 60.0;
                ticks += 1;
                assert!(ticks < 1200, "it never reached {kmh} km/h");
                let side = p.vehicle_transform(id).unwrap().transform_vector3(Vec3::X);
                let lean = side.y.asin().to_degrees();
                p.drive(
                    id,
                    VehicleControls {
                        throttle: 1.0,
                        steer: -right,
                        ..Default::default()
                    },
                );
                p.step(DT);
                if pushed.is_some() {
                    out.track.push((turned, lean));
                    out.lean = out.lean.max(lean);
                    let turn = -p.vehicle_spin(id).y.to_degrees();
                    turned += turn * DT;
                    turns.push(turn);
                }
            }
        }
        let mean = |w: &[f32]| w.iter().sum::<f32>() / w.len() as f32;
        out.turn = turns.windows(20).map(mean).fold(0.0, f32::max);
        out.after = mean(&turns[110..120]);
        out
    }

    /// The Chopper by its record rides as our build of 2026-12-26 did, when
    /// it is ridden as that build did it: nothing for a player's character
    /// aboard, half a push asked as 0.34 (XInput's dead zone alone) and its
    /// front spring straight up. So the headless ride stands for the game's.
    #[test]
    fn the_chopper_rides_as_our_old_build_was_measured() {
        for (kmh, push, ours, _) in RIDES {
            let asked = if push < 1.0 { 0.34 } else { 1.0 };
            let r = chopper_push(&chopper(false), kmh, asked, false, 60.0);
            assert!(
                (r.turn / ours - 1.0).abs() < 0.15,
                "{kmh}, {push}: {}",
                r.turn
            );
        }
    }

    /// Issue 1752: half and full pushes on the Chopper against the original
    /// (recorded in Xenia, 2026-12-26), drawn at 30, 60 and 144 frames a
    /// second. Its most turn comes within a tenth of the original's, half a
    /// push as well as a full one: with the front spring straight up half a
    /// push came 20 to 25% short.
    #[test]
    fn a_player_on_the_chopper_turns_it_as_the_original_at_any_frame_rate() {
        for fps in [30.0, 60.0, 144.0] {
            for (kmh, push, _, original) in RIDES {
                let asked = if push < 1.0 { HALF_PUSH } else { 1.0 };
                let r = chopper_push(&chopper(true), kmh, asked, true, fps);
                let off = r.turn / original - 1.0;
                assert!(off.abs() < 0.1, "{fps} fps, {kmh}, {push}: {}", r.turn);
                // Its lean on a full push was 18 and 20 degrees, on half 3.
                let lean = if push < 1.0 { 2.3..3.5 } else { 16.5..21.5 };
                assert!(lean.contains(&r.lean), "{fps}, {kmh}, {push}: {}", r.lean);
                // Let go, it is near straight in about a second: 11 deg/s
                // after the full push from 21 km/h.
                assert!(r.after < 16.0, "{fps}, {kmh}, {push}: {}", r.after);
            }
            let r = chopper_push(&chopper(true), 21.0, 0.0, true, fps);
            assert!(r.turn < 0.5, "a quarter push: {}", r.turn);
        }
    }

    /// The same rides as they go: how far it had turned and how far it
    /// leaned at times after the push, in the original and here. Left out
    /// of the recordings: the half push from 21 km/h between 0.9 and 1.2 s
    /// (the recording stalled) and the rides from 50 past 1.3 s (it struck
    /// a step).
    #[test]
    fn the_choppers_turn_and_lean_grow_as_the_originals() {
        // Speed and push, then each time, turned and lean.
        type Ride = (f32, f32, [(f32, f32, f32); 3]);
        let rides: [Ride; 4] = [
            (
                21.0,
                HALF_PUSH,
                [(0.6, 1.9, 0.9), (0.8, 3.5, 1.6), (1.4, 7.3, 2.8)],
            ),
            (
                21.0,
                1.0,
                [(0.6, 16.1, 7.5), (0.8, 27.4, 11.4), (1.0, 39.0, 14.5)],
            ),
            (
                50.0,
                HALF_PUSH,
                [(0.6, 1.5, 0.7), (0.8, 2.9, 1.4), (1.0, 4.6, 2.2)],
            ),
            (
                50.0,
                1.0,
                [(0.6, 12.7, 6.6), (0.8, 22.5, 11.2), (1.0, 33.6, 15.5)],
            ),
        ];
        for fps in [30.0, 60.0, 144.0] {
            for (kmh, asked, marks) in rides {
                let r = chopper_push(&chopper(true), kmh, asked, true, fps);
                for (t, turned, lean) in marks {
                    let ours = r.at(t);
                    // The larger of an eighth and half a degree of turn; a
                    // degree and a half of lean, half a degree on half.
                    let most = (turned * 0.125).max(0.5);
                    let off = (ours.0 - turned).abs();
                    assert!(off <= most, "{fps}, {kmh}, {asked} at {t}: {ours:?}");
                    let most = if asked < 1.0 { 0.5 } else { 1.5 };
                    let off = (ours.1 - lean).abs();
                    assert!(off <= most, "{fps}, {kmh}, {asked} at {t}: {ours:?}");
                }
            }
        }
    }

    /// The top of its front spring and its centre of mass, against the
    /// original's: the running front wheel held its spring's top at y
    /// 0.5747, z 0.877 (its +0xE4 and +0xE8), and the body's centre is the
    /// middle of the two wheels' tops (0x8219BABC).
    #[test]
    fn a_choppers_front_spring_lies_along_its_fork() {
        let mut p = Physics::new();
        let id = p.add_vehicle(&chopper(true), Vec3::ZERO, 0.0);
        let v = p.vehicles[id.0].as_ref().unwrap();
        let body = &p.world.bodies[v.controller.chassis];
        let origin = vec3(body.position().translation);
        let top = vec3(v.controller.wheels()[0].chassis_connection_point_cs);
        let ours = p.vehicle_transform(id).unwrap().transform_point3(top);
        assert!((ours.y - 0.5747).abs() < 0.001, "{ours}");
        assert!((ours.z - 0.877).abs() < 0.001, "{ours}");
        let centre = vec3(body.center_of_mass()) - origin;
        let middle = Vec3::new(0.0, (0.5747 + 0.623) * 0.5, (0.877 - 0.746) * 0.5);
        assert!((centre - middle).length() < 0.002, "{centre}");
    }

    /// Where its front wheel is drawn as it stands: a template's radius
    /// (0.36 m) short of the ground along the fork (0x8219F7C0), so 0.307 m
    /// over it. Its model has that wheel's centre at 0.319 m, the tyre's own
    /// radius: it is drawn about a centimetre into the ground, not the 5 cm
    /// that the template's radius would make it.
    #[test]
    fn a_choppers_front_tyre_is_drawn_at_the_ground() {
        let spec = chopper(true);
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 500.0);
        p.step(DT);
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.05, -400.0), 0.0);
        for _ in 0..240 {
            p.step(DT);
        }
        let at = p.vehicle_transform(id).unwrap();
        let lift = p.vehicle_wheel_lift(id);
        let height = |i: usize| {
            let w = &spec.wheels[i];
            at.transform_point3(w.centre + w.up * lift[i]).y
        };
        let front = &spec.wheels[0];
        assert!(front.steers && front.up.y < 0.9);
        let want = 0.36 * at.transform_vector3(front.up).y;
        assert!((height(0) - want).abs() < 0.003, "{} {want}", height(0));
        assert!((height(0) - 0.319).abs() < 0.015, "{}", height(0));
        assert!((height(1) - 0.323).abs() < 0.01, "{}", height(1));
    }

    /// Both sides alike, and a stick held all the way asks the wheel for all
    /// it can turn, as a key does.
    #[test]
    fn a_player_steers_both_sides_alike_and_a_full_push_whole() {
        let mut car = car();
        car.tuning.player_car = Some(CHOPPER_CAR);
        let turn = |steer: f32, aboard: bool| {
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 2000.0);
            let id = p.add_vehicle(&car, Vec3::new(0.0, 0.5, -900.0), 0.0);
            p.set_player_aboard(id, aboard);
            for k in 0..240 {
                p.drive(
                    id,
                    VehicleControls {
                        throttle: 1.0,
                        steer: if k < 180 { 0.0 } else { steer },
                        ..Default::default()
                    },
                );
                p.step(DT);
            }
            (p.vehicle_wheels(id)[0].0, p.vehicle_spin(id).y)
        };
        let (left, right) = (turn(1.0, true), turn(-1.0, true));
        assert!((left.0 + right.0).abs() < 0.01, "{left:?} {right:?}");
        assert!((left.1 + right.1).abs() < 0.05, "{left:?} {right:?}");
        // A car with four wheels goes by it too, only with a player aboard.
        let (alone, whole) = (turn(0.5, false), turn(1.0, false));
        let half = turn(0.5, true);
        assert!(half.0 < alone.0 * 0.6, "{half:?} {alone:?}");
        assert!((left.0 / whole.0 - 1.0).abs() < 0.1, "{left:?} {whole:?}");
    }

    /// What it damps, by hand: at its low speed and over, a car's spin
    /// loses its `AngDampening` over its inertia a second, and with nobody
    /// of the player's aboard none of it.
    #[test]
    fn a_players_car_loses_its_spin_by_its_record() {
        let spun = |aboard: bool, spin_damp: f32| {
            let mut spec = car();
            spec.tuning.player_car = Some(PlayerCar {
                spin_damp: [0.0, spin_damp, 0.0],
                low_speed: 1.0,
                ..PlayerCar::DEFAULT
            });
            spec.tuning.body = Some(crate::tuning::CarBody {
                inertia: [2.0, 1.0, 1.5],
                centre_of_mass: [0.0; 3],
            });
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 2000.0);
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.5, -900.0), 0.0);
            p.set_player_aboard(id, aboard);
            let ahead = VehicleControls {
                throttle: 1.0,
                ..Default::default()
            };
            for _ in 0..180 {
                p.drive(id, ahead);
                p.step(DT);
            }
            let body = p.vehicles[id.0].as_ref().unwrap().controller.chassis;
            p.world.bodies[body].set_angvel(r::Vector::Y * 0.5, true);
            p.drive(id, ahead);
            p.step(DT);
            p.vehicle_spin(id).y
        };
        let none = spun(true, 0.0);
        let lost = none - spun(true, 6.0);
        // 6 a second of about 0.5 rad/s for a sixtieth.
        assert!((lost - 0.05).abs() < 0.005, "{lost}");
        assert_eq!(spun(false, 6.0), spun(false, 0.0));
    }

    /// A body for [`hold_bike`] alone: its spin and velocity, turned by
    /// angular impulses per kilogram over its inertia per kilogram
    /// (upright and heading +z, so its own axes are the world's).
    struct Spun {
        w: Vec3,
        v: Vec3,
        inertia: Vec3,
    }

    fn hold(bike: &mut Bike, body: &mut Spun, f: BikeFooting, turn: Quat, dt: f32) {
        let cell = std::cell::RefCell::new(body);
        hold_bike(
            bike,
            f,
            turn,
            || {
                let b = cell.borrow();
                (b.w, b.v)
            },
            |spin, slide| {
                let mut b = cell.borrow_mut();
                let i = b.inertia;
                b.w += spin / i;
                b.v += slide;
            },
            dt,
        );
    }

    fn footing(steer: f32) -> BikeFooting {
        BikeFooting {
            wheels: 2,
            touching: 2,
            normal: Vec3::Y,
            top: 110.0 / 3.6,
            steer,
            stick: 0.0,
            throttle: 1.0,
            brake: 0.0,
        }
    }

    #[test]
    fn a_bike_leans_as_far_as_its_turn_asks_and_no_further() {
        let mut bike = Bike {
            tuning: OFFROAD,
            steer: 0.0,
        };
        let inertia = Vec3::from(OFFROAD.inertia);
        // At 10 m/s ahead turning +y at its most-lean rate: it asks its
        // most lean, (1 - s) hi + s lo, negative (its sideways axis
        // dips). Upright, it rolls that way, about -z.
        let fast = 10.0 / (110.0 / 3.6);
        let most = (1.0 - fast) * 0.5 + fast * 0.7;
        let mut body = Spun {
            w: Vec3::Y * 1.3,
            v: Vec3::Z * 10.0,
            inertia,
        };
        hold(&mut bike, &mut body, footing(0.0), Quat::IDENTITY, DT);
        let k = OFFROAD.roll / inertia.z * DT;
        assert!((body.w.z - (-most * k)).abs() < 1e-4, "{}", body.w);
        // Leaned exactly that far, turning at that rate about its own up
        // axis, it holds there (its steering asks less).
        let leaned = Quat::from_rotation_z(-most);
        let mut body = Spun {
            w: leaned * Vec3::Y * 1.3,
            v: Vec3::Z * 10.0,
            inertia,
        };
        hold(&mut bike, &mut body, footing(-0.1), leaned, DT);
        assert!(body.w.z.abs() < 1e-4, "{}", body.w);
        // With a wheel off the ground it stands up instead.
        let mut body = Spun {
            w: Vec3::Y * 1.3,
            v: Vec3::Z * 10.0,
            inertia,
        };
        let one = BikeFooting {
            touching: 1,
            ..footing(0.0)
        };
        hold(&mut bike, &mut body, one, leaned, DT);
        assert!(body.w.z > 0.0, "{}", body.w);
    }

    #[test]
    fn its_steering_leans_it_once_it_is_moving() {
        let inertia = Vec3::from(OFFROAD.inertia);
        let roll = |speed: f32| {
            let mut bike = Bike {
                tuning: OFFROAD,
                steer: 0.0,
            };
            let mut body = Spun {
                w: Vec3::ZERO,
                v: Vec3::Z * speed,
                inertia,
            };
            // Full lock to the 360's right: lean `roll_input` positive.
            hold(&mut bike, &mut body, footing(1.0), Quat::IDENTITY, DT);
            body.w.z
        };
        assert_eq!(roll(0.0), 0.0);
        let k = OFFROAD.roll / inertia.z * DT;
        let half = OFFROAD.low_speed * 0.5;
        assert!((roll(half) - 0.5 * OFFROAD.roll_input * k).abs() < 1e-5);
        assert!((roll(30.0) - OFFROAD.roll_input * k).abs() < 1e-5);
    }

    #[test]
    fn on_the_ground_its_nose_follows_the_slope_and_in_the_air_its_steering_turns_it() {
        let mut bike = Bike {
            tuning: OFFROAD,
            steer: 0.0,
        };
        let inertia = Vec3::from(OFFROAD.inertia);
        // Nose up 0.1 rad on the flat, riding forwards: pushed nose down
        // (+x) by its down strength.
        let mut body = Spun {
            w: Vec3::ZERO,
            v: Vec3::Z * 5.0,
            inertia,
        };
        let up = Quat::from_rotation_x(-0.1);
        hold(&mut bike, &mut body, footing(0.0), up, DT);
        let want = OFFROAD.pitch_strength.1 * 0.1 / inertia.x * DT;
        assert!((body.w.x - want).abs() < 1e-4, "{}", body.w);
        // In the air full lock to the 360's right eases in (all at once
        // growing) and turns it -y by its air yaw.
        let mut body = Spun {
            w: Vec3::ZERO,
            v: Vec3::ZERO,
            inertia,
        };
        let air = BikeFooting {
            touching: 0,
            ..footing(1.0)
        };
        hold(&mut bike, &mut body, air, Quat::IDENTITY, DT);
        assert!((bike.steer - 0.1).abs() < 1e-5, "eased {}", bike.steer);
        let want = -OFFROAD.air.1 * bike.steer / inertia.y * DT;
        assert!((body.w.y - want).abs() < 1e-5, "{}", body.w);
    }

    #[test]
    fn the_360_ease_keeps_its_share_each_sixtieth() {
        assert_eq!(ease_towards(0.0, 1.0, 0.0, DT), 1.0);
        assert!((ease_towards(0.0, 1.0, 0.9, DT) - 0.1).abs() < 1e-6);
        // Two sixtieths: 1 - 0.9².
        assert!((ease_towards(0.0, 1.0, 0.9, 2.0 * DT) - 0.19).abs() < 1e-5);
        // Half a sixtieth: halfway to one step.
        assert!((ease_towards(0.0, 1.0, 0.9, 0.5 * DT) - 0.05).abs() < 1e-6);
    }

    #[test]
    fn the_stiffest_bike_settles_without_ringing() {
        // The old street `Motorcycle`'s 250 and 50 over its 1.5 m² roll
        // inertia, explicitly stepped as the 360 code steps it.
        let tuning = BikeTuning {
            roll: 250.0,
            damp: [50.0, 10.0, 1.0],
            inertia: [1.5, 0.7, 1.5],
            ..OFFROAD
        };
        let mut bike = Bike { tuning, steer: 0.0 };
        let mut lean = 0.3f32;
        let mut body = Spun {
            w: Vec3::ZERO,
            v: Vec3::ZERO,
            inertia: Vec3::from(tuning.inertia),
        };
        for _ in 0..240 {
            body.w = Vec3::Z * body.w.z;
            hold(
                &mut bike,
                &mut body,
                footing(0.0),
                Quat::from_rotation_z(lean),
                DT,
            );
            lean += body.w.z * DT;
        }
        assert!(lean.abs() < 0.01, "settled at {lean}");
    }

    /// The AH-1Z flown as the 360 code flies it (0x821A38F0): the climb
    /// held spins its rotor up for 4 s before it lifts, then it climbs at
    /// its `MaxElevationSpeed`; flat out it reaches its `MaxFwdSpeed`
    /// with its nose down; it turns and banks the way it is steered; let
    /// go in the air it hovers, and wrecked it falls.
    #[test]
    fn a_helicopter_spins_up_climbs_flies_turns_and_falls_wrecked() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(2000.0, 1.0, 2000.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let id = p.add_vehicle(&helicopter(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        assert!(p.flies(id));
        let place = |p: &Physics| p.vehicle_transform(id).unwrap();
        let parked = VehicleControls {
            parked: true,
            ..Default::default()
        };
        // Parked, it sits on the ground.
        for _ in 0..120 {
            p.drive(id, parked);
            p.step(DT);
        }
        let floor = place(&p).w_axis.y;
        assert!(floor.abs() < 0.3, "sits at {floor}");
        let flown = |throttle: f32, steer: f32| VehicleControls {
            throttle,
            steer,
            ..Default::default()
        };
        // The climb held: for most of 4 s its rotor spins up and it stays
        // put, then it lifts.
        p.fly(id, 1.0);
        for _ in 0..210 {
            p.drive(id, flown(0.0, 0.0));
            p.step(DT);
        }
        let y = place(&p).w_axis.y;
        assert!((y - floor).abs() < 0.3, "spinning up at {y}");
        for _ in 0..360 {
            p.drive(id, flown(0.0, 0.0));
            p.step(DT);
        }
        let climb = p.vehicle_velocity(id).y;
        assert!((climb - 25.0).abs() < 1.0, "climbs at {climb}");
        assert!(place(&p).transform_vector3(Vec3::Y).y > 0.99, "level");
        // Let go of the climb: it eases to a hover.
        p.fly(id, 0.0);
        for _ in 0..600 {
            p.drive(id, flown(0.0, 0.0));
            p.step(DT);
        }
        let up = place(&p).w_axis.y;
        // (Swaying in its turbulence, under a metre a second.)
        let v = p.vehicle_velocity(id);
        assert!(
            v.y.abs() < 0.5 && v.with_y(0.0).length() < 1.0,
            "hovers at {v}"
        );
        // Holding its height, flat out ahead: its top speed, nose down
        // by its `MaxPitch` (0.66 for its speed, 0.33 for the stick).
        for _ in 0..1500 {
            p.drive(id, flown(1.0, 0.0));
            p.step(DT);
        }
        let m = place(&p);
        let v = p.vehicle_velocity(id);
        assert!((v.with_y(0.0).length() - 30.0).abs() < 0.5, "flies at {v}");
        assert!(
            (m.w_axis.y - up).abs() < 3.0,
            "held its height: {}",
            m.w_axis.y
        );
        let nose = -m.transform_vector3(Vec3::Z).y.asin();
        assert!((nose - 0.99 * 0.4).abs() < 0.03, "nose down {nose}");
        // Steering left (positive, as the wheels) turns it left
        // (anticlockwise from above) and banks it left side down.
        let before = m.transform_vector3(Vec3::Z);
        for _ in 0..60 {
            p.drive(id, flown(1.0, 1.0));
            p.step(DT);
        }
        let m = place(&p);
        let after = m.transform_vector3(Vec3::Z);
        assert!(before.cross(after).y > 0.0, "turned left");
        assert!(m.transform_vector3(Vec3::X).y < -0.05, "banked");
        // Nobody flying it in the air: its stick let go and wobbling
        // ([`empty_wobble`]), it sinks and drifts.
        p.set_driver(id, None);
        for _ in 0..180 {
            p.drive(id, parked);
            p.step(DT);
        }
        let v = p.vehicle_velocity(id);
        assert!(v.y < -1.0 && v.with_y(0.0).length() > 1.0, "unflown {v}");
        // Flown again, it stops sinking.
        p.set_driver(id, Some(Driver::Player));
        for _ in 0..300 {
            p.drive(id, flown(0.0, 0.0));
            p.step(DT);
        }
        assert!(p.vehicle_velocity(id).y.abs() < 0.5, "hovers again");
        // Wrecked, its rotor winds down and it falls.
        p.wreck_vehicle(id);
        for _ in 0..90 {
            p.step(DT);
        }
        assert!(p.vehicle_velocity(id).y < -5.0, "falls");
    }

    /// A car's body as the 360 code sets it (0x8219BA08, 0x8219BABC): its
    /// template's inertia per kilogram times its mass, its centre of mass
    /// the middle of its wheels' spring tops plus its template's offset.
    #[test]
    fn a_cars_inertia_and_centre_of_mass_are_its_templates() {
        let mut spec = car();
        spec.tuning.body = Some(crate::tuning::CarBody {
            inertia: [2.0, 1.0, 1.5],
            centre_of_mass: [0.0, -0.2, 0.1],
        });
        let mut p = Physics::new();
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 1.0, 0.0), 0.0);
        let v = p.vehicles[id.0].as_ref().unwrap();
        let b = &p.world.bodies[v.controller.chassis];
        let props = b.mass_properties().local_mprops;
        let i = vec3(props.principal_inertia());
        let want = Vec3::new(2.0, 1.0, 1.5) * 1400.0;
        assert!((i - want).length() < 1.0, "inertia {i}");
        // The wheels' middle (0, 0.35, 0.05) raised by the default
        // squeeze, plus the offset.
        let top = Springs::DEFAULT.axle(true).3;
        let com = vec3(props.local_com);
        let want = Vec3::new(0.0, 0.35 + top - 0.2, 0.05 + 0.1);
        assert!((com - want).length() < 1e-3, "centre {com} want {want}");
    }

    /// 0x82167500: an axis under a fifteenth of the first other it is
    /// weighed against is raised to that, and every inertia comes out
    /// 16/15 of what was worked out.
    #[test]
    fn an_inertia_is_clipped_to_a_fifteenth_and_raised_by_a_fifteenth() {
        let i = clip_inertia(Mat3::from_diagonal(Vec3::new(2.0, 1.0, 1.5)));
        let want = Vec3::new(2.0, 1.0, 1.5) * 16.0 / 15.0;
        assert!(
            (Vec3::new(i.x_axis.x, i.y_axis.y, i.z_axis.z) - want).length() < 1e-5,
            "{i}"
        );
        // A needle: its long axis's inertia is raised to a fifteenth of
        // the x axis's.
        let i = clip_inertia(Mat3::from_diagonal(Vec3::new(10.0, 10.0, 0.1)));
        let want = Vec3::new(10.0, 10.0, 10.0 / 15.0) * 16.0 / 15.0;
        assert!(
            (Vec3::new(i.x_axis.x, i.y_axis.y, i.z_axis.z) - want).length() < 1e-4,
            "{i}"
        );
        // x is weighed against y alone when y already makes it too small,
        // even though z is larger.
        let i = clip_inertia(Mat3::from_diagonal(Vec3::new(0.01, 1.0, 30.0)));
        assert!((i.x_axis.x - 1.0 / 15.0 * 16.0 / 15.0).abs() < 1e-5, "{i}");
    }

    /// A helicopter's (or a tank's, or a boat's) chassis keeps its
    /// record's inertia per kilogram at its template's mass (0x82167700),
    /// and its record's centre of mass.
    #[test]
    fn a_helicopters_inertia_and_centre_of_mass_are_its_chassis_bodys() {
        let mut spec = helicopter();
        spec.tuning.mass = Some(8300.0);
        spec.chassis = Some(crate::vehicle::Chassis {
            mass: 83_000.0,
            inertia: Mat3::from_diagonal(Vec3::new(400_000.0, 500_000.0, 200_000.0)),
            centre_of_mass: Vec3::new(0.1, 1.2, 0.5),
        });
        let mut p = Physics::new();
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 1.0, 0.0), 0.0);
        let v = p.vehicles[id.0].as_ref().unwrap();
        let b = &p.world.bodies[v.controller.chassis];
        let props = b.mass_properties().local_mprops;
        assert!((props.mass() - 8300.0).abs() < 1e-2);
        let mut i = vec3(props.principal_inertia()).to_array();
        i.sort_by(f32::total_cmp);
        let want = [20_000.0, 40_000.0, 50_000.0].map(|x| x * 16.0 / 15.0);
        for (got, want) in i.iter().zip(want) {
            assert!((got - want).abs() < 1.0, "inertia {i:?}");
        }
        // Model space, as the body's frame is.
        let com = vec3(props.local_com);
        assert!((com - Vec3::new(0.1, 1.2, 0.5)).length() < 1e-3, "{com}");
    }

    /// The 360 code's per-60th decay (0x821A3B38): a whole number of
    /// 60ths keep `keep` each, a part of one blends.
    #[test]
    fn a_rotor_winds_down_per_sixtieth() {
        let keep = keep_per_frame(1.0, 0.99, 1.0);
        assert!((keep - 0.99f32.powi(60)).abs() < 1e-3, "{keep}");
        let half = keep_per_frame(1.0, 0.9, 0.5 / 60.0);
        assert!((half - 0.95).abs() < 1e-5, "{half}");
    }

    /// The rotor (0x821A2150): the climb spins it up a quarter a second;
    /// in the air it keeps its speed; on the ground half a second, let go,
    /// it winds down.
    #[test]
    fn a_rotor_spins_up_and_winds_down_on_the_ground() {
        let up = Stick {
            lift: 1.0,
            ..Stick::default()
        };
        let mut r = Rotor::default();
        r.spin(up, false, true, 0.0, 2.0);
        assert_eq!(r.spin, 0.5);
        r.spin(up, false, false, 0.0, 3.0);
        assert_eq!(r.spin, 1.0);
        r.spin(Stick::default(), false, false, 0.0, 1.0);
        assert_eq!(r.spin, 1.0, "kept in the air");
        r.spin(Stick::default(), false, true, 0.0, 1.0);
        assert_eq!(r.spin, 1.0, "kept its first half second down");
        r.spin(Stick::default(), false, true, 0.0, 1.0);
        assert!((r.spin - 0.99f32.powi(60)).abs() < 1e-3, "{}", r.spin);
    }

    /// 0x821A2010 / 0x821A2150: more than a quarter in the water, its
    /// rotor winds down as a wreck's (0.925 a 1/60 s) whatever the stick
    /// asks, it neither climbs nor pulls, and it stays so out of the water.
    #[test]
    fn a_dunked_helicopter_s_rotor_winds_down_and_it_cannot_climb() {
        let up = Stick {
            lift: 1.0,
            ahead: 1.0,
            ..Stick::default()
        };
        let mut r = Rotor {
            spin: 1.0,
            air: 1.0,
            ..Rotor::default()
        };
        // A quarter in is not enough.
        r.spin(up, false, false, ROTOR_DUNK, 1.0 / 60.0);
        assert_eq!((r.spin, r.dunked), (1.0, false));
        // Over a quarter: in the water after this step; from the next its
        // rotor winds down, under 0.01 within a second.
        r.spin(up, false, false, 0.3, 1.0 / 60.0);
        assert!(r.dunked);
        for _ in 0..60 {
            r.spin(up, false, false, 0.3, 1.0 / 60.0);
        }
        assert!(r.spin < 0.01, "{}", r.spin);
        // No climb force nor pull, at any spin.
        r.spin = 1.0;
        let flown = r.fly(
            &FlightTuning::DEFAULT,
            up,
            [0.0; 3],
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::ZERO,
            10.0,
            1000.0,
            WORLD_GRAVITY,
            1.0 / 60.0,
        );
        assert_eq!((flown.impulse, flown.torque_y), (Vec3::ZERO, 0.0));
        // Out of the water it stays dunked.
        r.spin(up, false, false, 0.0, 1.0 / 60.0);
        assert!(r.dunked && r.spin < 1.0);
    }

    /// 0x821A2150: a lift of exactly 5.0 sets the rotor to 0.95 at once,
    /// which turns without climbing.
    #[test]
    fn a_lift_of_five_holds_the_rotor_at_0_95_without_climbing() {
        let hold = Stick {
            lift: KEEP_ROTOR_LIFT,
            ..Stick::default()
        };
        let mut r = Rotor {
            ground: 1.0,
            ..Rotor::default()
        };
        r.spin(hold, false, true, 0.0, 1.0 / 60.0);
        assert_eq!(r.spin, ROTOR_HOLD);
        let flown = r.fly(
            &FlightTuning::DEFAULT,
            hold,
            [0.0; 3],
            Quat::IDENTITY,
            Vec3::ZERO,
            Vec3::ZERO,
            10.0,
            1000.0,
            WORLD_GRAVITY,
            1.0 / 60.0,
        );
        assert_eq!(flown.impulse.y, 0.0, "no lift under full spin");
        // From full spin too.
        r.spin = 1.0;
        r.spin(hold, false, false, 0.0, 1.0 / 60.0);
        assert_eq!(r.spin, ROTOR_HOLD);
    }

    /// The Speed Boat's `_BoatPhysics` (gap round 17): flat out it
    /// settles at its `MaxSpeed`, backing up at its `MaxSpeedReverse`,
    /// and coasting and braking the water slows it at its drag's rate.
    #[test]
    fn a_boat_goes_and_slows_as_its_template_says() {
        let spec = VehicleSpec {
            tuning: crate::VehicleTuning {
                max_speed: Some(120.0 / 3.6),
                boat: Some(BoatTuning {
                    reverse_speed: 40.0 / 3.6,
                    torque: (1000.0, 500.0),
                    drag: [0.2, 2.0, 2.0],
                    brake: 3.0,
                    curve: [1.0, 0.7, 0.6, 0.5],
                    hull_friction: 0.3,
                    float: BoatFloat {
                        top: 120.0 / 3.6,
                        reverse: 40.0 / 3.6,
                        ..BoatFloat::DEFAULT
                    },
                }),
                ..crate::VehicleTuning::default()
            },
            mass: 8000.0,
            ..boat()
        };
        let run = |throttle: f32, brake: bool, secs: f32, from: Option<f32>| {
            let mut p = Physics::new();
            p.set_water(0.0);
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.5, 0.0), 0.0);
            for _ in 0..300 {
                p.drive(id, VehicleControls::default());
                p.step(DT);
            }
            if let Some(v) = from {
                let up = p.vehicle_velocity(id).y;
                p.set_vehicle_velocity(id, Vec3::new(0.0, up, v));
            }
            for _ in 0..(secs / DT) as usize {
                let c = VehicleControls {
                    throttle,
                    brake,
                    ..VehicleControls::default()
                };
                p.drive(id, c);
                p.step(DT);
            }
            p.vehicle_velocity(id).z
        };
        let ahead = run(1.0, false, 40.0, None);
        assert!((ahead - 33.33).abs() < 0.7, "ahead {ahead}");
        let astern = run(-1.0, false, 30.0, None);
        assert!((astern + 11.11).abs() < 0.3, "astern {astern}");
        // From 8 m/s for a second: coasting, e^-0.2 of it; its handbrake
        // held, the same (it only cuts its engine); the throttle back, its
        // brake's steady 3 m/s² on top of the drag, (8 + 15) e^-0.2 - 15,
        // and its engine starting to pull it back (0x82199B08).
        let coast = run(0.0, false, 1.0, Some(8.0));
        assert!((coast - 8.0 * (-0.2f32).exp()).abs() < 0.2, "coast {coast}");
        let held = run(0.0, true, 1.0, Some(8.0));
        assert!((held - coast).abs() < 0.05, "handbrake {held}");
        let braked = run(-1.0, false, 1.0, Some(8.0));
        let steady = 23.0 * (-0.2f32).exp() - 15.0;
        assert!(braked < steady + 0.1 && braked > -6.0, "braked {braked}");
    }

    #[test]
    fn a_wrecked_boat_has_no_boat_action_and_sinks() {
        // 0x82188158 adds the boat action only to an object not set up
        // reduced: a wreck floats on nothing and sinks to the seabed.
        let run = |wreck: bool| {
            let mut p = Physics::new();
            p.set_water(0.0);
            floor(&mut p, 1, 0.0, 0.0, -20.0, 200.0);
            p.step(DT);
            let id = p.add_vehicle(&boat(), Vec3::new(0.0, -0.3, 0.0), 0.0);
            if wreck {
                p.wreck_vehicle(id);
            }
            for _ in 0..240 {
                p.step(DT);
            }
            p.vehicle_transform(id).unwrap().w_axis.y
        };
        let afloat = run(false);
        let wreck = run(true);
        assert!(afloat > -2.0, "the intact boat floats: {afloat}");
        assert!(wreck < -15.0, "the wreck sinks: {wreck}");
    }

    // #1751: with the water heights read, a boat where they have the sea
    // floats just as without them; where they have none it lies on the bed.
    #[test]
    fn a_boat_floats_where_the_water_heights_have_the_sea() {
        let run = |points: Option<f32>| {
            let mut p = Physics::new();
            p.set_water(-36.0);
            if let Some(h) = points {
                p.set_inland(std::sync::Arc::new(m2_assets::water::WaterHeights {
                    columns: 2,
                    rows: 2,
                    cell: 200.0,
                    origin: [-100.0, -100.0],
                    heights: vec![h; 4],
                    wet: Vec::new(),
                }));
            }
            floor(&mut p, 1, 0.0, 0.0, -42.0, 90.0);
            p.step(DT);
            let id = p.add_vehicle(&boat(), Vec3::new(0.0, -36.3, 0.0), 0.0);
            for _ in 0..240 {
                p.step(DT);
            }
            let y = p.vehicle_transform(id).unwrap().w_axis.y;
            (y, p.boat_in_water(id).unwrap())
        };
        let plain = run(None);
        assert!(plain.0 > -37.5 && plain.1 > 0.9, "{plain:?}");
        assert_eq!(run(Some(-36.0)), plain);
        // Most of the game's own sea points read a hair under it.
        assert_eq!(run(Some(-36.000_24)), plain);
        let dry = run(Some(m2_assets::water::NO_WATER));
        assert!((-42.5..-39.0).contains(&dry.0), "{dry:?}");
        assert!(dry.1 < 0.01, "{dry:?}");
    }

    /// Water heights over 400 m each way: `low` up to x -50, `high` from
    /// x 50 on, running between them from one to the other.
    fn heights_from(low: f32, high: f32) -> std::sync::Arc<m2_assets::water::WaterHeights> {
        let row = [low, low, high, high];
        std::sync::Arc::new(m2_assets::water::WaterHeights {
            columns: 4,
            rows: 5,
            cell: 100.0,
            origin: [-150.0, -200.0],
            heights: row.repeat(5),
            wet: Vec::new(),
        })
    }

    // A float reads the water under it off the water heights (0x82199D40,
    // 0x821D15A0), so a river 50 m over the sea carries a boat as the sea
    // does, and a wreck sinks in it as in the sea.
    #[test]
    fn a_boat_floats_on_a_river_above_the_sea_as_on_the_sea() {
        let run = |level: f32, wreck: bool| {
            let mut p = Physics::new();
            p.waves = false;
            p.set_water(-36.0);
            p.set_inland(heights_from(level, level));
            floor(&mut p, 1, 0.0, 0.0, level - 20.0, 90.0);
            p.step(DT);
            let id = p.add_vehicle(&boat(), Vec3::new(0.0, level - 0.3, 0.0), 0.0);
            if wreck {
                p.wreck_vehicle(id);
            }
            for _ in 0..600 {
                p.step(DT);
            }
            let y = p.vehicle_transform(id).unwrap().w_axis.y - level;
            (y, p.boat_in_water(id).unwrap())
        };
        let (sea, river) = (run(-36.0, false), run(14.0, false));
        let want = -float_depth(&boat());
        assert!((sea.0 - want).abs() < 0.05, "{sea:?}, want {want}");
        assert!((river.0 - want).abs() < 0.05, "{river:?}, want {want}");
        assert!((river.0 - sea.0).abs() < 1e-3, "{river:?} and {sea:?}");
        assert!(river.1 > 0.9, "{river:?}");
        let wreck = run(14.0, true).0;
        assert!(wreck < -15.0, "the wreck sinks: {wreck}");
    }

    // Each float stands in the water over its own place, between the four
    // heights round it (0x821D28D8), not in one level for the whole hull.
    #[test]
    fn each_boat_float_reads_a_rivers_slope_at_its_own_place() {
        let mut p = Physics::new();
        p.waves = false;
        p.set_water(-36.0);
        // 10 m up over 100 m.
        p.set_inland(heights_from(10.0, 20.0));
        let id = p.add_vehicle(
            &boat(),
            Vec3::new(0.0, 14.7, 0.0),
            std::f32::consts::FRAC_PI_2,
        );
        let m = p.vehicle_transform(id).unwrap();
        p.step(DT);
        let hull = p.vehicles[id.0].as_ref().unwrap().hull.as_ref().unwrap();
        let mut stood = Vec::new();
        for (&(corner, ..), wet) in hull.springs.iter().zip(hull.wet) {
            let want = 15.0 + m.transform_point3(corner).x * 0.1;
            let wet = wet.unwrap();
            assert!((wet - want).abs() < 0.01, "{wet}, want {want}");
            stood.push(wet);
        }
        // Bow and stern, 6 m apart.
        assert!((stood[0] - stood[2]).abs() > 0.5, "{stood:?}");
    }

    // The sea's own points leave a boat just as it was, waves and all,
    // driven and turned, with a river's points past them.
    #[test]
    fn a_river_past_it_changes_nothing_for_a_boat_on_the_sea() {
        let run = |heights: Option<std::sync::Arc<m2_assets::water::WaterHeights>>| {
            let mut p = Physics::new();
            p.set_water(-36.0);
            if let Some(h) = heights {
                p.set_inland(h);
            }
            let id = p.add_vehicle(&boat(), Vec3::new(-110.0, -36.3, -100.0), 0.0);
            let mut way = Vec::new();
            for k in 0..360 {
                p.drive(
                    id,
                    VehicleControls {
                        throttle: 1.0,
                        steer: if k < 180 { 0.0 } else { 0.3 },
                        ..VehicleControls::default()
                    },
                );
                p.step(DT);
                way.push(p.vehicle_transform(id).unwrap().to_cols_array());
            }
            way
        };
        let plain = run(None);
        let end = plain.last().unwrap();
        assert!(end[14] > -95.0 && end[12] < -60.0, "{end:?}");
        assert!(run(Some(heights_from(-36.000_24, 14.0))) == plain);
    }

    // #1751: a hull over the edge of a dry cell floats at the end over the
    // sea and not at the other, whichever side its middle is on.
    #[test]
    fn a_boat_over_the_edge_of_a_dry_cell_floats_at_its_sea_end_only() {
        const DRY: f32 = m2_assets::water::NO_WATER;
        // The sea south of z 16, none north of it.
        const EDGE: f32 = 16.0;
        let run = |middle: f32, yaw: f32| {
            let mut p = Physics::new();
            p.waves = false;
            p.set_water(-36.0);
            p.set_inland(std::sync::Arc::new(m2_assets::water::WaterHeights {
                columns: 2,
                rows: 4,
                cell: 32.0,
                origin: [-16.0, -48.0],
                heights: vec![-36.0, -36.0, -36.0, -36.0, DRY, DRY, DRY, DRY],
                wet: Vec::new(),
            }));
            floor(&mut p, 1, 0.0, 0.0, -42.0, 90.0);
            p.step(DT);
            let id = p.add_vehicle(&boat(), Vec3::new(0.0, -36.3, EDGE + middle), yaw);
            p.step(DT);
            let m = p.vehicle_transform(id).unwrap();
            let hull = p.vehicles[id.0].as_ref().unwrap().hull.as_ref().unwrap();
            let mut wet = 0;
            for (&(corner, ..), stood) in hull.springs.iter().zip(hull.wet) {
                let z = m.transform_point3(corner).z;
                let own = if z >= EDGE { DRY } else { -36.0 };
                assert_eq!(
                    stood,
                    Some(own),
                    "float at z {z}, middle {middle}, yaw {yaw}"
                );
                wet += usize::from(own != DRY);
            }
            assert_eq!(wet, 2, "middle {middle}, yaw {yaw}");
            // Half a second on, its dry side hangs lower; the sea holds the
            // other, so it is still in the water.
            for _ in 0..30 {
                p.step(DT);
            }
            let m = p.vehicle_transform(id).unwrap();
            let (mut sea, mut dry) = (0.0, 0.0);
            let hull = p.vehicles[id.0].as_ref().unwrap().hull.as_ref().unwrap();
            for &(corner, ..) in &hull.springs {
                let at = m.transform_point3(corner);
                if at.z >= EDGE {
                    dry += at.y * 0.5;
                } else {
                    sea += at.y * 0.5;
                }
            }
            assert!(
                sea > dry + 0.2,
                "{sea} and {dry}, middle {middle}, yaw {yaw}"
            );
            assert!(p.boat_in_water(id).unwrap() > 0.5);
        };
        // Bow on, stern on and side on, its middle just either side.
        for yaw in [0.0, std::f32::consts::PI, std::f32::consts::FRAC_PI_2] {
            for middle in [-0.3, 0.3] {
                run(middle, yaw);
            }
        }
    }

    #[test]
    fn a_boat_floats_level_drives_turns_and_beaches() {
        let mut p = Physics::new();
        let water = -36.0;
        p.set_water(water);
        // The seabed, and a beach rising out of the sea 120 m ahead.
        let bed = CollisionShape::mesh(
            &[
                Vec3::new(-300.0, -60.0, -300.0),
                Vec3::new(300.0, -60.0, -300.0),
                Vec3::new(300.0, -60.0, 100.0),
                Vec3::new(-300.0, -60.0, 100.0),
                Vec3::new(300.0, -26.0, 300.0),
                Vec3::new(-300.0, -26.0, 300.0),
            ],
            &[[0, 2, 1], [0, 3, 2], [3, 4, 2], [3, 5, 4]],
        )
        .unwrap();
        p.add_static(StaticKey::Cell(1), &bed, Vec3::ZERO, Quat::IDENTITY);
        p.step(DT);
        // A boat that leans 0.2 rad into its turns and lifts its bow 0.06
        // under throttle (the Gar's, its springs the 360 record's defaults).
        let mut spec = boat();
        spec.tuning.boat = Some(BoatTuning {
            float: BoatFloat {
                roll: 0.2,
                pitch: 0.06,
                ..BoatFloat::DEFAULT
            },
            ..BOAT
        });
        let id = p.add_vehicle(&spec, Vec3::new(0.0, water + 1.5, -200.0), 0.0);
        let place = |p: &Physics| p.vehicle_transform(id).unwrap();
        for _ in 0..600 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        // Afloat, level, its origin as deep as its springs hold it: their
        // bottoms at its origin, 9.0 / (4 x 5) m under the water.
        let m = place(&p);
        let y = m.w_axis.y;
        assert!((float_depth(&spec) - 0.45).abs() < 0.01);
        assert!(
            (y - (water - float_depth(&spec))).abs() < 0.05,
            "floats at {y}"
        );
        assert!(m.transform_vector3(Vec3::Y).y > 0.99, "level");
        // Flat out ahead.
        for _ in 0..360 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        // (On the 360 record's defaults: 100 x 200 N on 2 t, fading to
        // 0.15 of it at its 40 km/h.)
        let speed = p.vehicle_speed(id);
        assert!((5.0..=40.0 / 3.6 + 0.3).contains(&speed), "{speed} m/s");
        let m = place(&p);
        assert!(
            m.w_axis.z > -170.0 && m.w_axis.x.abs() < 1.0,
            "at {}",
            m.w_axis
        );
        // Under throttle its bow springs feel the water up to 6% of its
        // length higher: bow up.
        let bow = m.transform_vector3(Vec3::Z).y;
        assert!((0.005..0.1).contains(&bow), "bow up {bow}");
        // Steering turns it as steering a tank does: positive steer, a
        // positive turn about up.
        // (Its helm as the 360 code's turns it, 0x8219A390: 10 x its
        // steering 2 x helm against its yaw damping 0.5, the record's
        // defaults.)
        let mut turned = 0.0;
        let mut last = m.transform_vector3(Vec3::Z);
        for _ in 0..120 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    steer: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
            let now = place(&p).transform_vector3(Vec3::Z);
            turned += last.with_y(0.0).cross(now.with_y(0.0)).y.asin();
            last = now;
        }
        assert!(turned > 0.8, "turned {turned}");
        // Leaning into the turn: its port side (+x) down.
        let port = place(&p).transform_vector3(Vec3::X).y;
        assert!(port < -0.02, "leans {port}");
        // Straight on at the beach: it runs aground and stops there,
        // still upright.
        for _ in 0..120 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    steer: -1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        for _ in 0..60 * 60 {
            let m = place(&p);
            let f = m.transform_vector3(Vec3::Z);
            // Heading for +z.
            let steer = (-f.x.atan2(f.z) * 2.0).clamp(-1.0, 1.0);
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    steer,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        // The beach comes out of the water at z 241; it runs up it at its
        // top speed (11 m/s on the 360 record's defaults) and slides on
        // (further since its hull's 360 friction, 0.3, took the invented
        // 0.6's place).
        let m = place(&p);
        assert!(
            p.vehicle_speed(id).abs() < 2.0,
            "{} at {}",
            p.vehicle_speed(id),
            m.w_axis
        );
        assert!(
            (215.0..275.0).contains(&m.w_axis.z),
            "aground at {}",
            m.w_axis
        );
        assert!(m.transform_vector3(Vec3::Y).y > 0.8, "upright");
        // A wreck sinks.
        p.wreck_vehicle(id);
        let id2 = p.add_vehicle(&boat(), Vec3::new(50.0, water, -200.0), 0.0);
        p.wreck_vehicle(id2);
        for _ in 0..60 * 20 {
            p.step(DT);
        }
        let y = p.vehicle_transform(id2).unwrap().w_axis.y;
        assert!(y < water - 5.0, "wreck at {y}");
    }

    #[test]
    fn cars_cross_a_steep_side_slope_upright() {
        let mut p = Physics::new();
        // A 30° slope falling away to +x; the car drives across it (+z).
        let half = 100.0;
        let v = [
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ];
        let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        let tilt = Quat::from_rotation_z(-30f32.to_radians());
        p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, tilt);
        p.step(DT);
        // Put on the slope as a parked car is, turned to it (not level with
        // its uphill wheels sunk in it: their springs' first step would
        // throw it, as the 360's first wheel step does, [`Damper`]).
        let id = p.add_vehicle_turned(&car(), tilt * Vec3::new(0.0, 0.3, 0.0), tilt);
        for _ in 0..240 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    steer: -0.3,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let up = p.vehicle_transform(id).unwrap().transform_vector3(Vec3::Y);
        assert!(up.y > 0.7, "rolled: {up}");
    }

    // Up a 20° hill from a standstill, a car gets going about as it does
    // on the flat (a hill road in the playthrough is taken at speed).
    #[test]
    fn cars_climb_a_steep_hill_at_speed() {
        let mut p = Physics::new();
        let half = 200.0;
        let v = [
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ];
        let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        // Rising to +z.
        let slope = 20f32.to_radians();
        p.add_static(
            StaticKey::Cell(1),
            &shape,
            Vec3::ZERO,
            Quat::from_rotation_x(-slope),
        );
        p.step(DT);
        // An M151's brakes: by the defaults (2 an axle) one rolled back at
        // the start can't stop on a 20 degree hill at its gravity factor.
        let mut spec = car();
        spec.tuning.tyres = Some(Tyres {
            brake: (7.0, 6.0),
            ..Tyres::DEFAULT
        });
        let ground = |at: Vec3| {
            p.cast_ray(Vec3::new(at.x, 80.0, at.z), Vec3::NEG_Y, 200.0)
                .map(|(d, _)| 80.0 - d)
        };
        let rest = spec.rest_on(Vec3::ZERO, 0.0, ground).unwrap();
        let id = p.add_vehicle_turned(&spec, rest.position + Vec3::Y * 0.2, rest.rotation);
        for _ in 0..360 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        // Under its steepest less 20 degrees its springs push it straight
        // up, so the hill holds it back no more than the flat.
        let speed = p.vehicle_speed(id);
        assert!(speed > 12.0, "{speed} m/s");
    }

    fn tank() -> VehicleSpec {
        use crate::vehicle::WheelSpec;
        let wheel = |x: f32, z: f32| WheelSpec {
            centre: Vec3::new(x, 0.45, z),
            radius: 0.45,
            width: 0.5,
            steers: z > 0.0,
            up: Vec3::Y,
        };
        let hull = (Vec3::new(-1.6, 0.0, -3.3), Vec3::new(1.6, 1.6, 3.3));
        VehicleSpec {
            kind: "tank".into(),
            wheels: vec![
                wheel(-1.2, 2.3),
                wheel(1.2, 2.3),
                wheel(-1.2, -2.3),
                wheel(1.2, -2.3),
            ],
            bounds: (hull.0, Vec3::new(1.6, 2.4, 3.3)),
            hull,
            tracked: true,
            mass: 36_000.0,
            tuning: crate::VehicleTuning {
                max_speed: Some(12.5),
                ..Default::default()
            },
            ..car()
        }
    }

    /// Up a hill of `degrees` from a standstill, `throttle` for `seconds`:
    /// how far it got up the hill, metres.
    fn tank_up(degrees: f32, throttle: f32, seconds: f32) -> f32 {
        let mut p = Physics::new();
        let half = 300.0;
        let v = [
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ];
        let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        p.add_static(
            StaticKey::Cell(1),
            &shape,
            Vec3::ZERO,
            Quat::from_rotation_x(-degrees.to_radians()),
        );
        p.step(DT);
        let spec = tank();
        let ground = |at: Vec3| {
            p.cast_ray(Vec3::new(at.x, 150.0, at.z), Vec3::NEG_Y, 400.0)
                .map(|(d, _)| 150.0 - d)
        };
        let rest = spec.rest_on(Vec3::ZERO, 0.0, ground).unwrap();
        let id = p.add_vehicle_turned(&spec, rest.position + Vec3::Y * 0.2, rest.rotation);
        for _ in 0..180 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        let start = p.vehicle_transform(id).unwrap().w_axis.y;
        for _ in 0..(seconds / DT) as usize {
            p.drive(
                id,
                VehicleControls {
                    throttle,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        p.vehicle_transform(id).unwrap().w_axis.y - start
    }

    #[test]
    fn tanks_drive_over_a_hilltop() {
        let mut p = Physics::new();
        let (h, rise) = (50.0, 100.0 * 35f32.to_radians().tan());
        // Up 35 degrees to z 0, then level.
        let v = [
            Vec3::new(-h, -rise, -100.0),
            Vec3::new(h, -rise, -100.0),
            Vec3::new(h, 0.0, 0.0),
            Vec3::new(-h, 0.0, 0.0),
            Vec3::new(-h, 0.0, 100.0),
            Vec3::new(h, 0.0, 100.0),
        ];
        let tris = [[0, 2, 1], [0, 3, 2], [3, 5, 2], [3, 4, 5]];
        let shape = CollisionShape::mesh(&v, &tris).unwrap();
        p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, Quat::IDENTITY);
        p.step(DT);
        let spec = tank();
        let ground = |at: Vec3| {
            p.cast_ray(Vec3::new(at.x, 50.0, at.z), Vec3::NEG_Y, 400.0)
                .map(|(d, _)| 50.0 - d)
        };
        let rest = spec
            .rest_on(Vec3::new(0.0, 0.0, -20.0), 0.0, ground)
            .unwrap();
        let id = p.add_vehicle_turned(&spec, rest.position + Vec3::Y * 0.2, rest.rotation);
        for _ in 0..(12.0 / DT) as usize {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let at = p.vehicle_transform(id).unwrap().w_axis;
        assert!(at.z > 20.0, "stopped at {at}");
    }

    #[test]
    fn tanks_climb_steep_hills_and_stand_on_them() {
        // Up 45 degrees at about 5 m/s, after the first seconds.
        let up = tank_up(45.0, 1.0, 6.0);
        assert!(up > 15.0, "{up} m up");
        let up = tank_up(30.0, 1.0, 6.0);
        assert!(up > 12.0, "{up} m up");
        let stays = tank_up(40.0, 0.0, 3.0);
        assert!(stays.abs() < 0.3, "moved {stays} m");
    }

    #[test]
    fn parked_on_a_slope_it_rests_on_its_wheels_and_stays() {
        let mut p = Physics::new();
        // A 15° slope rising to +x; the car parked facing up it.
        let half = 100.0;
        let v = [
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ];
        let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        let slope = 15f32.to_radians();
        p.add_static(
            StaticKey::Cell(1),
            &shape,
            Vec3::ZERO,
            Quat::from_rotation_z(slope),
        );
        p.step(DT);
        let spec = car();
        let yaw = std::f32::consts::FRAC_PI_2;
        let ground = |at: Vec3| {
            p.cast_ray(Vec3::new(at.x, 50.0, at.z), Vec3::NEG_Y, 100.0)
                .map(|(d, _)| 50.0 - d)
        };
        let rest = spec.rest_on(Vec3::new(5.0, 0.0, 0.0), yaw, ground).unwrap();
        assert!((rest.slope - slope).abs() < 0.01, "{rest:?}");
        let id = p.add_vehicle_turned(&spec, rest.position + Vec3::Y * 0.3, rest.rotation);
        let parked = VehicleControls {
            parked: true,
            ..Default::default()
        };
        for _ in 0..240 {
            p.drive(id, parked);
            p.step(DT);
        }
        let at = p.vehicle_transform(id).unwrap();
        let moved = (at.transform_point3(Vec3::ZERO) - rest.position).length();
        assert!(moved < 0.6, "slid {moved} m");
        let up = at.transform_vector3(Vec3::Y);
        assert!(
            (up.angle_between(Vec3::Y) - slope).abs() < 0.05,
            "tilted {} degrees",
            up.angle_between(Vec3::Y).to_degrees()
        );
    }

    // Let roll on a hill, a car stays put on one gentler than its steepest
    // less 20 degrees (its springs push it straight up there, as the 360
    // code's do) and rolls down one steeper than its steepest (45 by
    // default), on which its engine can't drive it up either.
    #[test]
    fn it_stands_on_gentle_hills_and_rolls_down_steep_ones() {
        let run = |degrees: f32, throttle: f32| {
            let mut p = Physics::new();
            let half = 100.0;
            let v = [
                Vec3::new(-half, 0.0, -half),
                Vec3::new(half, 0.0, -half),
                Vec3::new(half, 0.0, half),
                Vec3::new(-half, 0.0, half),
            ];
            let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
            let slope = degrees.to_radians();
            p.add_static(
                StaticKey::Cell(1),
                &shape,
                Vec3::ZERO,
                Quat::from_rotation_z(slope),
            );
            p.step(DT);
            let spec = car();
            let yaw = std::f32::consts::FRAC_PI_2;
            let ground = |at: Vec3| {
                p.cast_ray(Vec3::new(at.x, 80.0, at.z), Vec3::NEG_Y, 200.0)
                    .map(|(d, _)| 80.0 - d)
            };
            let rest = spec.rest_on(Vec3::new(5.0, 0.0, 0.0), yaw, ground).unwrap();
            let id = p.add_vehicle_turned(&spec, rest.position + Vec3::Y * 0.3, rest.rotation);
            let go = VehicleControls {
                throttle,
                ..Default::default()
            };
            for _ in 0..180 {
                p.drive(id, go);
                p.step(DT);
            }
            let at = p
                .vehicle_transform(id)
                .unwrap()
                .transform_point3(Vec3::ZERO);
            at.x - rest.position.x
        };
        let gentle = run(20.0, 0.0);
        assert!(gentle.abs() < 0.3, "rolled {gentle} m on 20 degrees");
        let steep = run(50.0, 0.0);
        assert!(steep < -3.0, "rolled {steep} m on 50 degrees");
        let up = run(50.0, 1.0);
        assert!(up < -3.0, "drove {up} m up 50 degrees");
    }

    /// Playtest (Android, a controller): the gearbox goes into reverse
    /// only with the brake pedal all but floored (over 0.9), so a pedal
    /// that shares its push with the steering (0.71 at full lock, as the
    /// alpha's pad once gave it) never backs up. The whole pedal does,
    /// steering or not.
    #[test]
    fn a_floored_pedal_backs_up_at_full_lock() {
        let backed = |throttle: f32, steer: f32| {
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 600.0);
            p.step(DT);
            let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
            for _ in 0..(3.0 / DT) as usize {
                p.drive(
                    id,
                    VehicleControls {
                        throttle,
                        steer,
                        ..Default::default()
                    },
                );
                p.step(DT);
            }
            (
                p.vehicle_gear(id).expect("an engine").0,
                p.vehicle_speed(id),
            )
        };
        let shared = backed(-std::f32::consts::FRAC_1_SQRT_2, 1.0);
        assert_eq!(shared.0, 1, "{shared:?}");
        assert!(shared.1.abs() < 0.5, "{shared:?}");
        let floored = backed(-1.0, 1.0);
        assert_eq!(floored.0, 0, "{floored:?}");
        assert!(floored.1 < -2.0, "{floored:?}");
    }

    // Round 18: with the M151's engine and gearbox it reaches its
    // template's 85 km/h in seconds and holds there (it used to level
    // off at 60% of it), and backs up no faster than its 55 km/h.
    #[test]
    fn an_engine_drives_a_car_to_its_max_speed() {
        let engine = crate::tuning::EngineTuning {
            torque: 130.0,
            rpm: (900.0, 3000.0, 12000.0),
            upshift: 4000.0,
            downshift: 2500.0,
            clutch_delay: 0.0,
            primary: 3.5,
            gears: [4.0, 3.1, 2.4, 2.0, 1.5],
            reverse: 3.7,
            radius: 0.39,
            front_radius: 0.39,
            torque_at: (0.8, 1.0),
            reverse_speed: 55.0 / 3.6,
            slip: 1000.0,
            split: 1.0,
        };
        let spec = VehicleSpec {
            mass: 1000.0,
            tuning: crate::VehicleTuning {
                max_speed: Some(85.0 / 3.6),
                engine: Some(engine),
                ..Default::default()
            },
            ..car()
        };
        let run = |throttle: f32, seconds: f32| {
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 600.0);
            p.step(DT);
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, -500.0 * throttle), 0.0);
            let mut speeds = Vec::new();
            for _ in 0..(seconds / DT) as usize {
                p.drive(
                    id,
                    VehicleControls {
                        throttle,
                        ..Default::default()
                    },
                );
                p.step(DT);
                speeds.push(p.vehicle_speed(id).abs());
            }
            speeds
        };
        let ahead = run(1.0, 15.0);
        let top = 85.0 / 3.6;
        let reached = ahead.iter().position(|&s| s > 0.9 * top);
        assert!(
            reached.is_some_and(|i| (i as f32) * DT < 10.0),
            "{reached:?}"
        );
        let fastest = ahead.iter().copied().fold(0.0, f32::max);
        assert!(fastest < top * 1.03, "{fastest}");
        // Backing up, its push fades by `MaxSpeed` too, not by
        // `ReverseMaxSpeed`, which the 360's car code never reads
        // (0x8219C664): its reverse gear takes it past 55 km/h.
        let back = run(-1.0, 12.0);
        let fastest = back.iter().copied().fold(0.0, f32::max);
        assert!(fastest > engine.reverse_speed * 1.03, "{fastest}");
        assert!(fastest < top * 1.03, "{fastest}");
    }

    // A car's springs push as hard as their strength and damp say: the
    // 360's wheel step has no cap on the push (0x8219F6CC..0x8219F754).
    #[test]
    fn a_cars_springs_have_no_cap_on_their_push() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 50.0);
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let v = p.vehicles[id.0].as_ref().expect("a vehicle");
        assert!(!v.controller.wheels().is_empty());
        for w in v.controller.wheels() {
            assert_eq!(w.max_suspension_force, f32::MAX);
        }
    }

    // Its engine turns at its wheels' rpm over the template's radius,
    // not the model's wheels' (0x8219E678 divides by the wheel's +0x108,
    // set from `FrontWheelRadius` / `RearWheelRadius` at 0x8219EF90),
    // twice over (the drive's shares sum to 2): the test car's wheels are
    // 0.35 m, its template's 0.39.
    #[test]
    fn its_engine_turns_by_the_template_wheel_radius() {
        let engine = crate::tuning::EngineTuning {
            radius: 0.39,
            front_radius: 0.39,
            ..crate::tuning::EngineTuning::DEFAULT
        };
        let spec = VehicleSpec {
            mass: 1000.0,
            tuning: crate::VehicleTuning {
                max_speed: Some(85.0 / 3.6),
                engine: Some(engine),
                ..Default::default()
            },
            ..car()
        };
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 600.0);
        p.step(DT);
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, -500.0), 0.0);
        for _ in 0..(4.0 / DT) as usize {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        p.drive(id, VehicleControls::default());
        p.step(DT);
        let speed = p.vehicle_speed(id);
        let (gear, rpm) = p.vehicle_gear(id).expect("an engine");
        let want = 2.0 * speed / 0.39 * 60.0 / std::f32::consts::TAU * engine.ratio(gear).abs();
        assert!(speed > 5.0, "{speed}");
        assert!(
            (rpm / want - 1.0).abs() < 0.04,
            "{rpm} rpm, want {want} at {speed} m/s in {gear}"
        );
    }

    /// The test car, a tonne, on the 360's default engine, and its engine's
    /// torque at a standstill flat out, newton-metres: all of its 500, as
    /// its wheels, still, give it no drag (0x821A0528).
    fn engine_car() -> (VehicleSpec, f32) {
        let spec = VehicleSpec {
            mass: 1000.0,
            tuning: crate::VehicleTuning {
                max_speed: Some(100.0 / 3.6),
                engine: Some(EngineTuning::DEFAULT),
                ..Default::default()
            },
            ..car()
        };
        (spec, EngineTuning::DEFAULT.torque)
    }

    /// What the engine of `spec`, stood on flat ground, gives its body over
    /// one step as `controls` ask, with a player's character `aboard` or
    /// not, `ready` having set it up: the change of its velocity and of its
    /// spin against the same step without its engine's push.
    fn engine_push(
        spec: &VehicleSpec,
        aboard: bool,
        controls: VehicleControls,
        ready: impl Fn(&mut Physics, VehicleId),
    ) -> (Vec3, Vec3) {
        let run = |pushed: bool| {
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
            p.step(DT);
            let id = p.add_vehicle(spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
            p.set_player_aboard(id, aboard);
            for _ in 0..120 {
                p.drive(id, VehicleControls::default());
                p.step(DT);
            }
            ready(&mut p, id);
            p.drive(id, controls);
            let v = p.vehicles[id.0].as_mut().expect("a vehicle");
            if !pushed {
                (v.drive, v.unridden) = (0.0, 0.0);
            }
            let chassis = v.controller.chassis;
            p.step(DT);
            let b = &p.world.bodies[chassis];
            (vec3(b.linvel()), vec3(b.angvel()))
        };
        let (with, without) = (run(true), run(false));
        (with.0 - without.0, with.1 - without.1)
    }

    const FLAT_OUT: VehicleControls = VehicleControls {
        throttle: 1.0,
        steer: 0.0,
        brake: false,
        foot_brake: 0.0,
        parked: false,
    };

    // With no player aboard its engine pushes its body 0.025 m/s² a
    // newton-metre (0x8219C518), whatever it weighs, its gearing and its
    // wheels' size, and turns it no way; with her aboard its wheels push it
    // by its gear over their radius as before (0x8219C7A8).
    #[test]
    fn a_car_no_player_is_aboard_is_pushed_by_its_engine_not_its_wheels() {
        let (spec, torque) = engine_car();
        let mut other = spec.clone();
        other.mass = 7000.0;
        other.tuning.engine = Some(EngineTuning {
            primary: 2.0,
            radius: 0.6,
            front_radius: 0.6,
            ..EngineTuning::DEFAULT
        });
        for s in [&spec, &other] {
            let (push, turn) = engine_push(s, false, FLAT_OUT, |_, _| {});
            assert!(
                (push.z / DT - 0.025 * torque).abs() < 0.1,
                "{} m/s²",
                push.z / DT
            );
            assert!(turn.length() < 1e-3, "{turn}");
        }
        let (push, _) = engine_push(&spec, true, FLAT_OUT, |_, _| {});
        let e = EngineTuning::DEFAULT;
        let wheels = 2.0 * torque * e.ratio(1) / e.radius / spec.mass;
        assert!(
            (push.z / DT / wheels - 1.0).abs() < 0.02,
            "{} m/s², {wheels} by its wheels",
            push.z / DT
        );
    }

    // Neither its clutch delay nor its handbrake stops that push:
    // 0x8219C518 reads neither, where her car's wheels get nothing.
    #[test]
    fn a_clutch_or_handbrake_stops_a_players_push_only() {
        let (spec, torque) = engine_car();
        let clutch = |p: &mut Physics, id: VehicleId| {
            p.vehicles[id.0].as_mut().expect("a vehicle").gearbox.clutch = 0.4;
        };
        let held = VehicleControls {
            brake: true,
            ..FLAT_OUT
        };
        for aboard in [false, true] {
            let want = if aboard { 0.0 } else { 0.025 * torque };
            let (push, _) = engine_push(&spec, aboard, FLAT_OUT, clutch);
            assert!((push.z / DT - want).abs() < 0.1, "clutch {aboard}: {push}");
            let (push, _) = engine_push(&spec, aboard, held, |_, _| {});
            assert!((push.z / DT - want).abs() < 0.1, "held {aboard}: {push}");
        }
    }

    // Its brake held at 0.9 or more leaves the push out (0x8219C648); under
    // it, its engine drags it with the throttle shut.
    #[test]
    fn a_brake_held_at_nine_tenths_leaves_out_the_push_with_no_player() {
        let (spec, _) = engine_car();
        let rolling = |p: &mut Physics, id: VehicleId| {
            p.set_vehicle_velocity(id, Vec3::Z * 10.0);
        };
        let braked = |brake: f32| {
            let asked = VehicleControls {
                throttle: -brake,
                ..FLAT_OUT
            };
            engine_push(&spec, false, asked, rolling).0.z / DT
        };
        assert!(braked(0.89) < -0.5, "{}", braked(0.89));
        assert_eq!(braked(0.9), 0.0);
        assert_eq!(braked(1.0), 0.0);
        // Sent beside an open throttle, as road traffic's drivers do.
        let sent = |foot_brake: f32| {
            let asked = VehicleControls {
                foot_brake,
                brake: true,
                ..FLAT_OUT
            };
            engine_push(&spec, false, asked, |_, _| {}).0.z / DT
        };
        assert!(sent(0.89) > 5.0, "{}", sent(0.89));
        assert_eq!(sent(0.9), 0.0);
    }

    // With half its wheels on the ground it is pushed, with fewer not
    // (0x8219C624).
    #[test]
    fn a_car_with_under_half_its_wheels_down_has_no_push_with_no_player() {
        let (spec, torque) = engine_car();
        let pushed = |down: usize| {
            let mut p = Physics::new();
            let tile = CollisionShape::cuboid(Vec3::new(0.3, 0.5, 0.3));
            for (i, w) in spec.wheels.iter().take(down).enumerate() {
                let at = Vec3::new(w.centre.x, -0.5, w.centre.z);
                p.add_static(StaticKey::Cell(i as u32), &tile, at, Quat::IDENTITY);
            }
            p.step(DT);
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.05, 0.0), 0.0);
            p.step(DT);
            p.drive(id, FLAT_OUT);
            let v = p.vehicles[id.0].as_ref().expect("a vehicle");
            let on = v.controller.wheels().iter();
            let on = on.filter(|w| w.raycast_info().is_in_contact).count();
            assert_eq!((on, v.controller.wheels().len()), (down, 4));
            v.unridden
        };
        assert!((pushed(2) - 0.025 * torque).abs() < 0.1, "{}", pushed(2));
        assert_eq!(pushed(1), 0.0);
        assert_eq!(pushed(0), 0.0);
    }

    // While another car's strike holds it (the PIT manoeuvre's timer) it has
    // no push, and has it again once that is out (0x8219C6D4..0x8219C70C).
    #[test]
    fn a_struck_car_has_no_push_with_no_player_till_its_timer_is_out() {
        let (spec, torque) = engine_car();
        let struck = |left: f32| {
            engine_push(&spec, false, FLAT_OUT, |p, id| {
                let pit = &mut p.vehicles[id.0].as_mut().expect("a vehicle").pit;
                pit.as_mut().expect("a car's").left = left;
            })
            .0
            .z / DT
        };
        assert_eq!(struck(0.5), 0.0);
        assert!((struck(0.5 * DT) - 0.025 * torque).abs() < 0.1);
    }

    // That push fades over the last tenth of its `MaxSpeed` (0x8219C66C..
    // 0x8219C6E0) and by how well it stands on a slope (0x8219C6CC).
    #[test]
    fn a_push_with_no_player_fades_by_max_speed_and_slope() {
        let (spec, _) = engine_car();
        let at = |share: f32| {
            let v = Vec3::Z * share * 100.0 / 3.6;
            let push = engine_push(&spec, false, FLAT_OUT, |p, id| {
                p.set_vehicle_velocity(id, v);
                // Its engine within its speeds: in fifth.
                let gears = &mut p.vehicles[id.0].as_mut().expect("a vehicle").gearbox;
                (gears.gear, gears.clutch) = (5, 1.0);
            });
            push.0.z / DT
        };
        let (whole, half) = (at(0.9), at(0.95));
        assert!(whole > 5.0, "{whole}");
        assert!((half / whole - 0.5).abs() < 0.05, "{half} of {whole}");
        assert_eq!(at(1.01), 0.0);

        let mut p = Physics::new();
        let id = p.add_vehicle(&spec, Vec3::ZERO, 0.0);
        let v = p.vehicles[id.0].as_mut().expect("a vehicle");
        (v.unridden, v.footing) = (8.0, 0.25);
        push_unridden(v, &mut p.world.bodies, DT);
        let speed = vec3(p.world.bodies[v.controller.chassis].linvel());
        assert!((speed - Vec3::Z * 2.0 * DT).length() < 1e-4, "{speed}");
    }

    // With its template's clutch delay, its gearbox changes up one gear at
    // a time as it speeds up, no sooner than that long after the last
    // change, its engine driving nothing meanwhile (0x821A0528), with her
    // aboard (0x8219C518 pushes any other car through the delay).
    #[test]
    fn a_change_of_gear_takes_its_clutch_delay() {
        let engine = crate::tuning::EngineTuning {
            torque: 130.0,
            rpm: (900.0, 3000.0, 12000.0),
            upshift: 4000.0,
            downshift: 2500.0,
            clutch_delay: 0.5,
            primary: 3.5,
            gears: [4.0, 3.1, 2.4, 2.0, 1.5],
            reverse: 3.7,
            radius: 0.39,
            front_radius: 0.39,
            torque_at: (0.8, 1.0),
            reverse_speed: 55.0 / 3.6,
            slip: 1000.0,
            split: 1.0,
        };
        let spec = VehicleSpec {
            mass: 1000.0,
            tuning: crate::VehicleTuning {
                max_speed: Some(85.0 / 3.6),
                engine: Some(engine),
                ..Default::default()
            },
            ..car()
        };
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 600.0);
        p.step(DT);
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, -500.0), 0.0);
        p.set_player_aboard(id, true);
        let mut steps = Vec::new();
        for _ in 0..(12.0 / DT) as usize {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
            steps.push((
                p.vehicle_gear(id).expect("an engine").0,
                p.vehicle_speed(id),
            ));
        }
        let first_change = steps.iter().position(|s| s.0 == 2).expect("changes up");
        assert_eq!(steps[first_change - 1].0, 1);
        // Over the delay that follows it stays in second, its engine
        // driving nothing, so it gains next to nothing.
        let after = steps[first_change + (0.45 / DT) as usize];
        assert_eq!(after.0, 2);
        assert!(after.1 - steps[first_change].1 < 0.1, "{after:?}");
        let changes: Vec<usize> = (1..steps.len())
            .filter(|&i| steps[i].0 != steps[i - 1].0)
            .collect();
        assert!(
            changes
                .windows(2)
                .all(|w| (w[1] - w[0]) as f32 * DT >= 0.49),
            "{changes:?}"
        );
        // One gear at a time, never back down while it speeds up.
        assert!(
            steps
                .windows(2)
                .all(|w| w[1].0 == w[0].0 || w[1].0 == w[0].0 + 1)
        );
        assert!(steps.last().expect("steps").0 >= 3);
    }

    #[test]
    fn a_tank_point_springs_by_its_squeeze_squared_and_damps_only_stretching() {
        let full = AMX30.spring_length();
        let push = |t: &mut Tracks, length: f32| {
            let at = Vec3::new(1.2, -1.0, 2.0);
            let points = [Some(TrackContact {
                at,
                normal: Vec3::Y,
                start: at + Vec3::Y * length,
            })];
            let f = TrackFooting {
                turn: Quat::IDENTITY,
                centre: Vec3::ZERO,
                mass: 32000.0,
                points: &points,
                throttle: 0.0,
                steer: 0.0,
            };
            let mut spring = Vec3::ZERO;
            drive_tracks(
                t,
                &f,
                || (Vec3::ZERO, Vec3::ZERO),
                |i, p| {
                    if p == Some(at + Vec3::Y * length) {
                        spring += i;
                    }
                },
                DT,
            );
            spring
        };
        // Squeezed 0.3 m (from all its length): mass x 20 x 0.3 x 0.3,
        // straight up while level; squeezing it is not damped.
        let mut t = Tracks::new(AMX30, 1);
        let up = push(&mut t, full - 0.3);
        let want = 32000.0 * 20.0 * 0.3 * 0.3 * DT;
        assert!((up.y - want).abs() < want * 1e-4, "{up}");
        assert!(up.x.abs() < 1e-6 && up.z.abs() < 1e-6);
        // Stretching back 0.01 m in a step: less damp 2.5 x 0.6 m/s.
        let up = push(&mut t, full - 0.29);
        let want = 32000.0 * (20.0 * 0.29 - 2.5 * 0.01 / DT) * 0.29 * DT;
        assert!((up.y - want).abs() < want * 1e-3, "{up}");
    }

    #[test]
    fn a_tank_sleeps_after_six_still_checks_and_not_while_it_creeps() {
        let dt = 1.0 / 60.0;
        let mut still = Rest::default();
        let steps = |r: &mut Rest, speed: f32| {
            (1..=120).find(|&i| r.step(Vec3::Z * speed * i as f32 * dt, i as f32 * dt))
        };
        // Still: the first check sets where it stands, then six in a row
        // within 0.02 m (each 0.2 s): asleep at 1.2 s.
        assert_eq!(steps(&mut still, 0.0), Some(72));
        // Creeping at 0.15 m/s (0.03 m a check): never.
        let mut creeping = Rest::default();
        assert_eq!(steps(&mut creeping, 0.15), None);
        // At 0.05 m/s (0.01 m a check) it still sleeps.
        let mut slow = Rest::default();
        assert_eq!(steps(&mut slow, 0.05), Some(72));
        // Two bodies made at different times are checked on the same
        // steps (the world's check index), so both may sleep on one step;
        // never between checks.
        let mut a = Rest::default();
        let mut b = Rest::default();
        let mut both = None;
        for i in 1..=200 {
            let now = i as f32 * dt;
            let x = a.step(Vec3::ZERO, now);
            let y = if i > 7 {
                b.step(Vec3::ZERO, now)
            } else {
                false
            };
            assert_eq!(
                x || y,
                (x || y) && i % 12 == 0,
                "allowed off a check, step {i}"
            );
            if x && y {
                both.get_or_insert(i);
            }
        }
        assert!(both.is_some(), "never both on one step");
    }

    #[test]
    fn an_empty_tank_coasts_on_its_rolling_grip_not_its_brake() {
        // Throttle 0 at 5 m/s ahead: its grip eases to its rolling grip
        // (0.1 for the AMX30), not its brake (4), as nobody brakes it.
        let mut t = Tracks::new(AMX30, 6);
        for _ in 0..240 {
            tank_step(&mut t, Vec3::Z * 5.0, 0.0, 0.0);
        }
        for g in &t.grip {
            assert!((g.0 - AMX30.friction.0).abs() < 1e-3, "grip {g:?}");
        }
    }

    #[test]
    fn tracks_push_along_their_curve() {
        // The AMX-30's: 1, 0.45, 0.3, 0.1 at 0, 0.4, 0.6, 1.
        let curve = [(0.0, 1.0), (0.4, 0.45), (0.6, 0.3), (1.0, 0.1)];
        assert_eq!(track_push(curve, 0.0), 1.0);
        assert!((track_push(curve, 0.2) - 0.725).abs() < 1e-5);
        assert!((track_push(curve, 0.4) - 0.45).abs() < 1e-5);
        assert!((track_push(curve, 0.5) - 0.375).abs() < 1e-5);
        assert!((track_push(curve, 0.8) - 0.2).abs() < 1e-5);
        assert!((track_push(curve, 1.0) - 0.1).abs() < 1e-5);
    }

    /// Dropped 1 m onto a 20 degree slope and parked 12 s, a 360-driven
    /// tank with a short squeeze (0.4 m, the PLZ45's springs) and its
    /// chassis's shape 0.38 m up: how far it slid over the last 10 s, and
    /// how many of its six track points touch at the end.
    fn parked_tank_on_a_slope(shape_floor: Option<f32>) -> (f32, usize) {
        let (slid, touching, _) = parked_tank(shape_floor, 20.0, None);
        (slid, touching)
    }

    /// [`parked_tank_on_a_slope`] on a slope of `degrees`, with how far it
    /// dropped below where it stood at 2 s, at its lowest over the last
    /// 10 s, and whether it ends asleep. `turret`: a
    /// turret on its own body on a hinge, turned at that many radians a
    /// second (0: kept still).
    fn parked_tank(
        shape_floor: Option<f32>,
        degrees: f32,
        turret: Option<f32>,
    ) -> (f32, usize, (f32, bool)) {
        use crate::vehicle::WheelSpec;
        let mut spec = tank();
        spec.wheels = [-2.3f32, 0.0, 2.3]
            .iter()
            .flat_map(|&z| {
                [-1.2f32, 1.2].map(|x| WheelSpec {
                    centre: Vec3::new(x, 0.45, z),
                    radius: 0.45,
                    width: 0.5,
                    steers: false,
                    up: Vec3::Y,
                })
            })
            .collect();
        spec.tuning.mass = Some(30_000.0);
        spec.tuning.tank = Some(TankTuning {
            friction: (0.5, 0.9),
            springs: (30.0, 3.0, 0.3, 0.4),
            ..AMX30
        });
        let box_points = |lo: Vec3, hi: Vec3| {
            (0..8)
                .map(|i| {
                    Vec3::new(
                        if i & 1 == 0 { lo.x } else { hi.x },
                        if i & 2 == 0 { lo.y } else { hi.y },
                        if i & 4 == 0 { lo.z } else { hi.z },
                    )
                })
                .collect::<Vec<_>>()
        };
        spec.chassis = Some(crate::vehicle::Chassis {
            mass: 30_000.0,
            inertia: Mat3::from_diagonal(Vec3::new(100_000.0, 110_000.0, 40_000.0)),
            centre_of_mass: Vec3::new(0.0, 0.9, 0.0),
        });
        spec.shapes = shape_floor
            .map(|y| {
                vec![box_points(
                    Vec3::new(-1.6, y, -3.3),
                    Vec3::new(1.6, 1.6, 3.3),
                )]
            })
            .unwrap_or_default()
            .into();
        if turret.is_some() {
            spec.turret_shapes = vec![box_points(
                Vec3::new(-1.0, 1.6, -1.0),
                Vec3::new(1.0, 2.4, 1.0),
            )]
            .into();
            spec.turret_mass = Some(crate::vehicle::Chassis {
                mass: 3000.0,
                inertia: Mat3::from_diagonal(Vec3::new(2000.0, 2500.0, 1000.0)),
                centre_of_mass: Vec3::new(0.0, 2.0, 0.0),
            });
            spec.pivot = Some(Vec3::new(0.0, 2.0, 0.0));
            spec.tuning.turret = Some(crate::tuning::TurretTuning {
                main: true,
                yaw_speed: 1.0,
                yaw_accel: 20.0,
                pitch: (-0.1, 0.3),
                pitch_speed: 1.0,
                pitch_accel: 20.0,
                yaw: None,
            });
        }
        let mut p = Physics::new();
        let tilt = Quat::from_rotation_x(-degrees.to_radians());
        let half = 200.0;
        let v = [
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ];
        let shape = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).unwrap();
        p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, tilt);
        p.step(DT);
        let id = p.add_vehicle_turned(&spec, tilt * Vec3::Y, tilt);
        let parked = VehicleControls {
            parked: true,
            ..Default::default()
        };
        let mut from = Vec3::ZERO;
        let mut low = f32::MAX;
        for i in 0..(12.0 / DT) as usize {
            if i == (2.0 / DT) as usize {
                from = p.vehicle_transform(id).unwrap().w_axis.truncate();
            }
            p.drive(id, parked);
            if let Some(rate) = turret {
                p.turn_turret(id, rate * i as f32 * DT);
            }
            p.step(DT);
            if i >= (2.0 / DT) as usize {
                let y = p.vehicle_transform(id).unwrap().w_axis.y;
                low = low.min(y);
            }
        }
        let at = p.vehicle_transform(id).unwrap().w_axis.truncate();
        (
            (at - from).length(),
            p.vehicle_contacts(id).0,
            (from.y - low, p.vehicle_asleep(id)),
        )
    }

    #[test]
    fn a_parked_tank_sleeps_and_stays_up() {
        // On its springs alone over flat ground (its shape 0.38 m up), it
        // keeps still and sleeps with its island (Havok's 0x8264ABF8).
        let (slid, touching, (dropped, asleep)) = parked_tank(Some(0.38), 0.0, None);
        assert!(asleep, "awake");
        assert!(dropped < 0.05, "dropped {dropped} m");
        assert!(slid < 0.1, "slid {slid} m");
        assert_eq!(touching, 6);
    }

    /// A car on flat ground, nobody in it, stepped `seconds`: its world
    /// and id.
    fn parked_car(asleep_at_once: bool, seconds: f32) -> (Physics, VehicleId) {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        if asleep_at_once {
            p.sleep_vehicle(id);
        }
        let parked = VehicleControls {
            parked: true,
            ..Default::default()
        };
        for _ in 0..(seconds / DT).round() as u32 {
            p.drive(id, parked);
            p.step(DT);
        }
        (p, id)
    }

    // A car keeps Havok's spatial deactivation as a tank does (no car
    // set-up calls 0x82629CF0): parked and still, it sleeps with its
    // island, and while it sleeps its wheels don't run and it stays put.
    #[test]
    fn a_parked_car_sleeps_and_stays_put() {
        let (mut p, id) = parked_car(false, 4.0);
        assert!(p.vehicle_asleep(id), "awake after 4 s");
        let from = p.vehicle_transform(id).unwrap().w_axis;
        let parked = VehicleControls {
            parked: true,
            ..Default::default()
        };
        for _ in 0..600 {
            p.drive(id, parked);
            p.step(DT);
        }
        assert!(p.vehicle_asleep(id), "woke with nothing asked of it");
        let to = p.vehicle_transform(id).unwrap().w_axis;
        assert!(
            (to - from).length() < 1e-4,
            "moved {}",
            (to - from).length()
        );
    }

    // A wreck keeps Havok's spatial deactivation too (its reduced set-up,
    // 0x821831B0, calls no 0x82629CF0): wrecked, it settles onto its
    // chassis and sleeps once still, and stays asleep.
    #[test]
    fn a_wreck_sleeps_once_it_has_settled() {
        let (mut p, id) = parked_car(false, 0.5);
        p.wreck_vehicle(id);
        let mut slept_at = None;
        for i in 0..(6.0 / DT) as u32 {
            p.step(DT);
            if slept_at.is_none() && p.vehicle_asleep(id) {
                slept_at = Some(i);
            }
        }
        assert!(slept_at.is_some(), "a wreck never slept");
        assert!(p.vehicle_asleep(id), "woke again with nothing touching it");
    }

    // A car added asleep (as a layer's is, activation 0) is asleep from
    // its first step, where it was put; any input wakes it (0x82189AC8 ->
    // 0x8261EEB0), and it drives off.
    #[test]
    fn a_car_added_asleep_sleeps_until_driven() {
        let (mut p, id) = parked_car(true, 1.0 / 60.0);
        assert!(p.vehicle_asleep(id), "awake after its first step");
        let from = p.vehicle_transform(id).unwrap().w_axis;
        for _ in 0..60 {
            p.drive(id, VehicleControls::default());
            p.step(DT);
        }
        assert!(p.vehicle_asleep(id), "no input woke it");
        assert_eq!(p.vehicle_transform(id).unwrap().w_axis, from);
        for _ in 0..90 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        assert!(!p.vehicle_asleep(id), "asleep with its throttle open");
        let moved = (p.vehicle_transform(id).unwrap().w_axis - from).length();
        assert!(moved > 0.5, "moved {moved} m");
    }

    // A push wakes a sleeping car (the 360's body setters wake, 0x8262AA20
    // and its kin), and so does an awake car driven into it, through its
    // island.
    #[test]
    fn a_sleeping_car_wakes_to_a_push_or_a_car_hitting_it() {
        let (mut p, id) = parked_car(true, 0.5);
        assert!(p.vehicle_asleep(id));
        let at = p.vehicle_transform(id).unwrap().w_axis.truncate();
        p.push_vehicle(id, Vec3::new(0.0, 0.0, 3000.0), at);
        p.step(DT);
        assert!(!p.vehicle_asleep(id), "a push left it asleep");

        let (mut p, id) = parked_car(true, 0.5);
        let other = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, -12.0), 0.0);
        let mut woke = false;
        for _ in 0..300 {
            p.drive(
                other,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
            if !p.vehicle_asleep(id) {
                woke = true;
                break;
            }
        }
        assert!(woke, "hit by a moving car, it slept on");
    }

    #[test]
    fn a_parked_tank_whose_turret_keeps_its_island_awake_stays_up() {
        // Its turret on its own body, held by its hinge's motor, keeps its
        // island awake, so it may not sleep (Havok's 0x8264ABF8 sleeps an
        // island only once none of its bodies moves) and its tracks go on
        // holding it up. Put to sleep on its own (rapier's
        // `RigidBody::sleep`) rapier still moved it with its awake turret
        // while its tracks no longer held it: it dropped 0.39 m here,
        // caught by its shape, and through the HQ's floor at PmcCon001's
        // villa.
        let (slid, touching, (dropped, _)) = parked_tank(Some(0.38), 0.0, Some(0.0));
        assert!(dropped < 0.05, "dropped {dropped} m");
        // Under 0.1 m with 9.81 m/s^2; 0.106 m with the world's 9.0.
        assert!(slid < 0.12, "slid {slid} m");
        assert_eq!(touching, 6);
    }

    #[test]
    fn a_tank_lands_on_its_chassis_shapes_and_stays_on_its_tracks() {
        // On its chassis's own shape (the 360 body's, 0x8216A290) its
        // bottomed-out rays start above the ground: it springs back onto
        // its tracks and holds.
        let (slid, touching) = parked_tank_on_a_slope(Some(0.38));
        assert!(slid < 2.0, "slid {slid} m");
        assert_eq!(touching, 6);
    }

    /// The AMX-30's `_TankPhysics`.
    const AMX30: TankTuning = TankTuning {
        max_speed: 45.0 / 3.6,
        brake: 4.0,
        steer_speed: 12.0,
        steer_inertia: (0.95, 0.65),
        friction: (0.1, 0.9),
        engine_height: -0.3,
        gravity_factor: 2.0,
        steer_loss: 0.1,
        high_speed_grip: 1.0,
        ang_damp: [9.0, 0.0, 9.0],
        centre_of_mass: [0.0; 3],
        torque: 2000.0,
        engine_inertia: 0.85,
        curve: [(0.0, 1.0), (0.4, 0.45), (0.6, 0.3), (1.0, 0.1)],
        springs: (20.0, 2.5, 0.35, 0.7),
    };

    /// One `drive_tracks` step of a still AMX-30 on six points at rest:
    /// the sum of its linear impulses and of their turn about its centre.
    fn tank_step(t: &mut Tracks, v: Vec3, throttle: f32, steer: f32) -> (Vec3, Vec3) {
        // Each point's spring just touching (squeezed 0: it pushes
        // nothing).
        let full = AMX30.spring_length();
        let points: Vec<Option<TrackContact>> = [-1.2f32, 1.2]
            .iter()
            .flat_map(|&x| {
                [-2.0f32, 0.0, 2.0].map(|z| {
                    let at = Vec3::new(x, -1.0, z);
                    Some(TrackContact {
                        at,
                        normal: Vec3::Y,
                        start: at + Vec3::Y * full,
                    })
                })
            })
            .collect();
        let f = TrackFooting {
            turn: Quat::IDENTITY,
            centre: Vec3::ZERO,
            mass: 32000.0,
            points: &points,
            throttle,
            steer,
        };
        let (mut sum, mut spin) = (Vec3::ZERO, Vec3::ZERO);
        drive_tracks(
            t,
            &f,
            || (Vec3::ZERO, v),
            |i, at| match at {
                Some(p) => {
                    sum += i;
                    spin += p.cross(i);
                }
                None => spin += i,
            },
            DT,
        );
        (sum, spin)
    }

    #[test]
    fn a_tank_drives_against_its_throttle_and_turns_as_the_360_code_turns_it() {
        // Full throttle ahead (-1 for the 360 code) from a standstill:
        // its throttle eases 15% in, its curve gives 1, so 0.15 x 2000 x
        // 200 N for a step, along +z.
        let mut t = Tracks::new(AMX30, 6);
        let (sum, _) = tank_step(&mut t, Vec3::ZERO, -1.0, 0.0);
        let want = 0.15 * 2000.0 * 200.0 * DT;
        assert!((sum.z - want).abs() < want * 1e-3, "{sum}");
        assert!(sum.x.abs() < 1e-3);
        // Full right (+1): its steering eases 5% in and the pair of pushes
        // turns it clockwise from above (-y), 2 x mass x 12 x 0.05.
        let mut t = Tracks::new(AMX30, 6);
        let (sum, spin) = tank_step(&mut t, Vec3::ZERO, 0.0, 1.0);
        assert!(sum.length() < 1e-3, "{sum}");
        let want = 2.0 * 32000.0 * 12.0 * 0.05 * DT;
        assert!((spin.y + want).abs() < want * 1e-3, "{spin}");
        // Rolling at 5 m/s with the throttle against it: each point's
        // grip eases from rolling (0.1) towards its brake (4) and slows it
        // up to 1 m/s's worth, and the drive gives nothing.
        let mut t = Tracks::new(AMX30, 6);
        let (sum, _) = tank_step(&mut t, Vec3::Z * 5.0, 1.0, 0.0);
        let grip = 0.1 + (4.0 - 0.1) * 0.05;
        let want = -6.0 * 32000.0 * grip * DT;
        assert!((sum.z - want).abs() < -want * 1e-3, "{sum}");
    }
    #[test]
    fn a_car_driven_into_another_bumps_it_body_to_body() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        p.step(DT);
        let a = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let b = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 10.0), 0.0);
        for _ in 0..60 {
            p.step(DT);
        }
        assert!(p.vehicle_bumps(a).is_empty(), "apart, they don't touch");
        let up = p.vehicle_velocity(a).y;
        p.set_vehicle_velocity(a, Vec3::new(0.0, up, 10.0));
        let mut met = None;
        for i in 0..120 {
            p.step(DT);
            if let Some(&(other, at, normal)) = p.vehicle_bumps(a).first() {
                met = Some((i, other, at, normal));
                break;
            }
        }
        let (_, other, at, normal) = met.expect("they never met");
        assert_eq!(other, b);
        // Where its front bumper meets the other's rear one, 7.8 m on.
        assert!((at.z - 7.8).abs() < 0.5, "met at {at:?}");
        // The normal points from it toward the other: on along +z.
        assert!(normal.z > 0.9, "normal {normal:?}");
        let back = p.vehicle_bumps(b);
        assert_eq!(back.first().map(|m| m.0), Some(a));
        assert!(back[0].2.z < -0.9, "and back the other way");
    }

    /// Drives car `a` into the back of car `b`, standing `ahead` metres on,
    /// at `speed`, and gives `b`'s PIT timer and struck half when they meet.
    fn ram_from_behind(
        ahead: f32,
        speed: f32,
    ) -> (Physics, VehicleId, VehicleId, Option<(f32, bool)>) {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        p.step(DT);
        let a = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let b = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, ahead), 0.0);
        for _ in 0..60 {
            p.step(DT);
        }
        let up = p.vehicle_velocity(a).y;
        p.set_vehicle_velocity(a, Vec3::new(0.0, up, speed));
        let pit = |p: &Physics, id: VehicleId| p.vehicles[id.0].as_ref().and_then(|v| v.pit);
        for _ in 0..180 {
            p.step(DT);
            if !p.vehicle_bumps(a).is_empty() {
                let struck = pit(&p, b).map(|s| (s.left, s.front));
                return (p, a, b, struck);
            }
        }
        panic!("they never met");
    }

    #[test]
    fn a_car_struck_over_20_kmh_loses_its_grip_for_a_second() {
        // At 10 m/s (36 km/h) it strikes: the struck car's timer starts
        // full and it was struck in its back half.
        let (mut p, a, b, struck) = ram_from_behind(10.0, 10.0);
        let (left, front) = struck.unwrap();
        assert!((left - PitTuning::TIME).abs() < 1e-6, "left {left}");
        assert!(!front, "struck from behind");
        // The striker's own timer doesn't start.
        assert_eq!(p.vehicles[a.0].as_ref().unwrap().pit.unwrap().left, 0.0);
        // Its axles have no grip at the default gains, and its engine
        // doesn't push; once the timer is out both are back.
        let grip = |p: &Physics| p.vehicles[b.0].as_ref().unwrap().pit.unwrap().grip();
        assert_eq!(grip(&p), [0.0, 0.0]);
        p.set_vehicle_velocity(a, Vec3::ZERO);
        p.set_vehicle_velocity(b, Vec3::ZERO);
        let s = p.vehicles[b.0].as_ref().unwrap().pit.unwrap();
        assert!(!PitTuning::pushes(s.left));
        for _ in 0..(PitTuning::TIME / DT).ceil() as usize + 1 {
            p.set_vehicle_velocity(a, Vec3::ZERO);
            p.step(DT);
        }
        let s = p.vehicles[b.0].as_ref().unwrap().pit.unwrap();
        assert_eq!(s.left, 0.0);
        assert!(PitTuning::pushes(s.left));
        assert_eq!(grip(&p), [1.0, 1.0]);
    }

    #[test]
    fn a_car_under_20_kmh_strikes_nothing() {
        // At 5 m/s (18 km/h), 0.6 m behind, the struck car keeps its grip.
        let (_, _, _, struck) = ram_from_behind(5.0, 5.0);
        assert_eq!(struck, Some((0.0, false)));
    }

    // A blown-up planter's curved leaves stood on the corners of the boxes
    // round them, in the air (#1544).
    #[test]
    fn a_loose_piece_lies_on_its_own_hull_not_on_a_box_round_it() {
        use m2_assets::physics::Geometry;
        // Half a box, cut corner to corner: a metre along x and y, 0.4 m
        // thick, its slope facing +x +y.
        let slope = std::f32::consts::FRAC_1_SQRT_2;
        let wedge = Geometry::Convex {
            vertices: [0.0, 0.4]
                .into_iter()
                .flat_map(|z| [[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z]])
                .collect(),
            planes: vec![
                [-1.0, 0.0, 0.0, 0.0],
                [0.0, -1.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 0.0, 1.0, -0.4],
                [slope, slope, 0.0, -slope],
            ],
        };
        // Put down on its slope, just off a floor.
        let down = Quat::from_rotation_z(-135.0_f32.to_radians());
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 50.0);
        p.step(DT);
        let shape = r::SharedShape::compound(vec![own_shape(&wedge, 0.0, Mat4::IDENTITY).unwrap()]);
        let piece = LoosePiece {
            heart: None,
            node: None,
            shape,
            mass: 20.0,
            material: BodyMaterial::DEBRIS,
            from_model: Mat4::IDENTITY,
        };
        let start = Mat4::from_rotation_translation(down, Vec3::Y * 0.8);
        let id = p.add_debris(&piece, start, Vec3::ZERO, Vec3::ZERO);
        for _ in 0..240 {
            p.step(DT);
        }
        // The slope's own corners touch the floor; a box's would hold them
        // 0.7 m up.
        let at = p.debris_place(id).unwrap();
        for corner in [Vec3::X, Vec3::Y] {
            let y = at.transform_point3(corner).y;
            assert!(y.abs() < 0.05, "{corner} is {y} m up");
        }
        // Balls and capsules roll as themselves; a mesh stays a box.
        let kind = |g: &Geometry| own_shape(g, 0.3, Mat4::IDENTITY).unwrap().1.shape_type();
        assert_eq!(kind(&Geometry::Sphere), r::ShapeType::Ball);
        let (a, b) = ([0.0; 3], [0.0, 1.0, 0.0]);
        assert_eq!(kind(&Geometry::Capsule { a, b }), r::ShapeType::Capsule);
        let mesh = Geometry::Mesh {
            vertices: vec![a, b, [1.0, 0.0, 1.0]],
            triangles: vec![[0, 1, 2]],
            flags: vec![0],
        };
        assert_eq!(kind(&mesh), r::ShapeType::Cuboid);
    }

    #[test]
    fn a_car_driven_into_a_wall_hits_it_and_the_ground_is_known() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        let wall = StaticKey::Object(7);
        p.add_static(
            wall,
            &CollisionShape::cuboid(Vec3::new(5.0, 2.0, 0.5)),
            Vec3::new(0.0, 2.0, 10.0),
            Quat::IDENTITY,
        );
        p.step(DT);
        let a = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..60 {
            p.step(DT);
        }
        assert!(
            p.vehicle_static_hits(a).iter().all(|h| h.0 != wall),
            "apart, it doesn't touch the wall"
        );
        assert!(p.vehicle_static_touches(a).iter().all(|h| h.0 != wall));
        let up = p.vehicle_velocity(a).y;
        p.set_vehicle_velocity(a, Vec3::new(0.0, up, 10.0));
        let mut met = None;
        for _ in 0..120 {
            p.step(DT);
            if let Some(&h) = p.vehicle_static_hits(a).iter().find(|h| h.0 == wall) {
                met = Some(h);
                break;
            }
        }
        let (_, at, normal, mass) = met.expect("it never met the wall");
        // It closed on it at about its speed, wherever it touches.
        let touches = p.vehicle_static_touches(a);
        let hardest = touches
            .iter()
            .filter(|t| t.0 == wall)
            .map(|t| t.2)
            .fold(0.0, f32::max);
        assert!((7.0..10.5).contains(&hardest), "closing at {hardest}");
        // Its front bumper on the wall's face, 9.5 m on; toward it; fixed.
        assert!((at.z - 9.5).abs() < 0.5, "met at {at:?}");
        assert!(normal.z > 0.9, "normal {normal:?}");
        assert_eq!(mass, 0.0);
    }

    #[test]
    fn cars_settle_drive_and_steer() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..120 {
            p.step(DT);
        }
        let at = |p: &Physics| {
            p.vehicle_transform(id)
                .unwrap()
                .transform_point3(Vec3::ZERO)
        };
        let rest = at(&p);
        assert!(rest.y > -0.2 && rest.y < 0.4, "settled at {rest}");
        assert!(rest.x.hypot(rest.z) < 0.2, "rolled to {rest}");

        // Full throttle for three seconds: forward along +z.
        for _ in 0..180 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let ahead = at(&p);
        assert!(ahead.z > 8.0, "drove to {ahead}");
        assert!(p.vehicle_speed(id) > 5.0);
        let up = p.vehicle_transform(id).unwrap().transform_vector3(Vec3::Y);
        assert!(up.y > 0.9, "tipped: {up}");

        // Steering right curves towards +x.
        for _ in 0..120 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 0.5,
                    steer: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let turned = at(&p);
        assert!(turned.x > ahead.x + 2.0, "{ahead} -> {turned}");
        // It turns, not slides: the nose points right of where it was.
        let nose = p.vehicle_transform(id).unwrap().transform_vector3(Vec3::Z);
        assert!(nose.x > 0.3, "still facing {nose}");
        let wheels = p.vehicle_wheels(id);
        assert!(wheels[0].0 > 0.1 && wheels[2].0 == 0.0, "{wheels:?}");

        // Braking stops it.
        for _ in 0..240 {
            p.drive(
                id,
                VehicleControls {
                    brake: true,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        assert!(p.vehicle_speed(id).abs() < 0.5, "{}", p.vehicle_speed(id));
        p.remove_vehicle(id);
        assert!(p.vehicle_transform(id).is_none());
    }

    // The 360's AI copy (0x82188B08) sets these fields and keeps the
    // record's others.
    #[test]
    fn the_ai_copy_sets_the_360s_constants() {
        let own = CarHandling {
            top: 120.0 / 3.6,
            reverse_top: 30.0 / 3.6,
            handling: Some(crate::tuning::Handling {
                steer_lock: 0.6,
                steer_speed: 3.0,
                high_speed_loss: 0.3,
                inertia: 0.5,
                low_speed: 7.0,
                ..crate::tuning::Handling::DEFAULT
            }),
            tyres: Some(Tyres {
                brake: (7.0, 6.0),
                emergency: (2.0, 2.0),
                rolling: (0.4, 0.4),
                side: (1.2, 1.3),
                high_speed_grip: 0.8,
                sway: 0.7,
                ..Tyres::DEFAULT
            }),
            engine: Some(EngineTuning {
                radius: 0.39,
                split: 0.6,
                ..EngineTuning::DEFAULT
            }),
        };
        let ai = own.ai();
        let e = ai.engine.expect("set");
        assert_eq!(e.torque, 300.0);
        assert_eq!(e.rpm, (1000.0, 5000.0, 8000.0));
        assert_eq!((e.upshift, e.downshift, e.slip), (7000.0, 3000.0, 2000.0));
        assert_eq!((e.clutch_delay, e.primary, e.reverse), (0.5, 5.0, 1.0));
        assert_eq!(e.gears, [2.0, 1.4, 1.0, 0.6, 0.4]);
        assert_eq!(e.torque_at, (1.0, 1.0));
        // Not set by the AI copy: the wheels' radii and the drive split.
        assert_eq!((e.radius, e.split), (0.39, 0.6));
        assert_eq!(ai.top, 200.0 / 3.6);
        assert_eq!(ai.reverse_top, 50.0 / 3.6);
        let h = ai.handling.expect("set");
        assert_eq!(
            (h.steer_speed, h.inertia, h.high_speed_loss, h.steer_lock),
            (1.0, -1.0, 0.0, 1.0)
        );
        assert_eq!(h.low_speed, 7.0);
        let t = ai.tyres.expect("set");
        assert_eq!(t.brake, (5.0, 5.0));
        assert_eq!(t.emergency, (1.0, 1.0));
        assert_eq!(t.rolling, (0.05, 0.05));
        assert_eq!(t.side, (2.0, 2.0));
        assert_eq!(t.high_speed_grip, 1.5);
        assert_eq!(t.sway, 0.7);
    }

    // As 0x8218A6F0: an AI driver puts a car on the AI handling once; an
    // empty seat leaves it there; a player puts its own record back.
    #[test]
    fn a_player_taking_the_wheel_gets_the_cars_own_handling_back() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 50.0);
        let spec = car();
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        let own = |p: &Physics| {
            let v = p.vehicles[id.0].as_ref().expect("car");
            (v.top, v.reverse_top, v.handling, v.tyres)
        };
        let before = own(&p);
        assert!(!p.set_driver(id, Some(Driver::Player)));
        assert!(!p.set_driver(id, None));
        assert!(p.set_driver(id, Some(Driver::Ai)));
        assert!(p.ai_handling(id));
        assert_eq!(own(&p).0, 200.0 / 3.6);
        assert_eq!(own(&p).3.expect("tyres").side, (2.0, 2.0));
        assert!(!p.set_driver(id, Some(Driver::Ai)));
        assert!(!p.set_driver(id, None));
        assert!(p.ai_handling(id));
        assert!(p.set_driver(id, Some(Driver::Player)));
        assert!(!p.ai_handling(id));
        assert_eq!(own(&p), before);
    }

    // 0x821A0390: each swap sets the engine from the record applied and
    // starts the gearbox over (first gear, the clutch free, idle rpm).
    #[test]
    fn a_swap_sets_the_engine_and_starts_the_gearbox_over() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 50.0);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let own_engine = p.vehicles[id.0].as_ref().expect("car").engine;
        {
            let v = p.vehicles[id.0].as_mut().expect("car");
            v.gearbox.gear = 3;
            v.gearbox.clutch = 0.4;
            v.gearbox.rpm = 6000.0;
        }
        assert!(p.set_driver(id, Some(Driver::Ai)));
        let v = p.vehicles[id.0].as_ref().expect("car");
        assert_eq!(v.engine.expect("engine").torque, 300.0);
        assert_eq!(
            (v.gearbox.gear, v.gearbox.clutch, v.gearbox.rpm),
            (1, 0.0, 1000.0)
        );
        let v = p.vehicles[id.0].as_mut().expect("car");
        v.gearbox.gear = 4;
        assert!(p.set_driver(id, Some(Driver::Player)));
        let v = p.vehicles[id.0].as_ref().expect("car");
        assert_eq!(v.engine, own_engine);
        let idle = own_engine.expect("engine").rpm.0;
        assert_eq!((v.gearbox.gear, v.gearbox.rpm), (1, idle));
    }

    // A car whose template gives its brakes and lock slows as the 360
    // code has its brakes slow it (each axle's m/s², added up) and turns
    // its front wheels as far as its lock, not the invented 0.6 rad.
    #[test]
    fn brakes_and_lock_come_from_the_template() {
        let slowing = |brake: (f32, f32), lock: f32| {
            let mut spec = car();
            spec.tuning.tyres = Some(Tyres {
                brake,
                ..Tyres::DEFAULT
            });
            spec.tuning.handling = Some(crate::tuning::Handling {
                steer_lock: lock,
                steer_speed: 100.0,
                low_speed: 0.0,
                low_steer_speed: 0.0,
                ..crate::tuning::Handling::DEFAULT
            });
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 500.0);
            p.step(DT);
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, -400.0), 0.0);
            for _ in 0..60 {
                p.step(DT);
            }
            // Full lock at a standstill.
            p.drive(
                id,
                VehicleControls {
                    steer: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
            let steered = p.vehicle_wheels(id)[0].0;
            while p.vehicle_speed(id) < 12.0 {
                p.drive(
                    id,
                    VehicleControls {
                        throttle: 1.0,
                        ..Default::default()
                    },
                );
                p.step(DT);
            }
            let (v0, mut t) = (p.vehicle_speed(id), 0.0);
            while p.vehicle_speed(id) > 0.3 && t < 10.0 {
                p.drive(
                    id,
                    VehicleControls {
                        throttle: -1.0,
                        ..Default::default()
                    },
                );
                p.step(DT);
                t += DT;
            }
            (steered, v0 / t)
        };
        // Its engine drags it as well (the default engine's, off the
        // throttle): the brakes add their sum on top of that.
        let (lock, soft) = slowing((3.0, 1.0), 1.0);
        assert!((lock - 1.0).abs() < 0.05, "{lock}");
        assert!(soft > 3.8, "{soft}");
        let (lock, hard) = slowing((9.0, 7.0), 0.5);
        assert!((lock - 0.5).abs() < 0.05, "{lock}");
        assert!(((hard - soft) - 12.0).abs() < 1.5, "{soft} {hard}");
    }

    // Its front wheels swing towards full lock as quickly as its template
    // says (radians a second): `LowSpeedSteerSpeed` at a standstill,
    // easing to `SteerSpeed` at its `LowSpeedLimit`; let go, back straight
    // at once (`SteerNoInputInertia` 0); at its top speed its lock and
    // swing a tenth less (`HighSpeedSteerLoss`), times 0.5 braking and
    // 0.8 coasting.
    #[test]
    fn wheels_swing_at_the_templates_steer_speed() {
        let mut spec = car();
        spec.tuning.handling = Some(crate::tuning::Handling {
            steer_lock: 0.7,
            steer_speed: 0.6,
            low_speed: 35.0 / 3.6,
            low_steer_speed: 0.9,
            ..crate::tuning::Handling::DEFAULT
        });
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 500.0);
        p.step(DT);
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, -400.0), 0.0);
        for _ in 0..60 {
            p.step(DT);
        }
        let steer = |p: &mut Physics, steer: f32, secs: f32| {
            for _ in 0..(secs / DT).round() as usize {
                p.drive(
                    id,
                    VehicleControls {
                        steer,
                        ..Default::default()
                    },
                );
                p.step(DT);
            }
            p.vehicle_wheels(id)[0].0
        };
        // At a standstill: 0.9 rad/s, so 0.45 rad after half a second,
        // full lock (0.7) by 0.8 s, and straight again a step after.
        let half = steer(&mut p, 1.0, 0.5);
        assert!((half - 0.45).abs() < 0.03, "{half}");
        let full = steer(&mut p, 1.0, 0.5);
        assert!((full - 0.7).abs() < 0.01, "{full}");
        let back = steer(&mut p, 0.0, DT);
        assert!(back.abs() < 1e-6, "{back}");
        // Halfway to 35 km/h: 0.75 rad/s; above it 0.6.
        let h = spec.tuning.handling.expect("set");
        assert!((h.swing(17.5 / 3.6) - 0.75).abs() < 1e-5);
        assert_eq!(h.swing(-12.0), 0.6);
        assert!((h.range(1.0, 1.0, 0.0) - 0.9).abs() < 1e-6);
        assert!((h.range(1.0, 0.0, 1.0) - 0.95).abs() < 1e-6);
        assert!((h.range(1.0, 0.0, 0.0) - 0.92).abs() < 1e-6);
    }

    /// The 360's first-step vertical velocity change for a vehicle whose
    /// wheels' springs are `cur` long at its first step (each with its
    /// axle's k, c, L and Cmp), with a gravity factor `f`: each wheel's
    /// [`Damper`] push (started at Cmp) over one step, less its weight.
    fn first_kick(wheels: &[(f32, f32, f32, f32, f32)], f: f32) -> f32 {
        let dt = 1.0 / 60.0;
        let weight = WORLD_GRAVITY + (f - 1.0) * GRAVITY_360;
        let mut dampers: Vec<Damper> = wheels
            .iter()
            .map(|&(k, c, length, squeeze, _)| Damper::new(k, c, length, squeeze))
            .collect();
        // Its first step: no ground (pushes nothing, and no wheel down, so
        // no extra weight either: Xenia parkedcar1's Phoenix -0.150).
        let mut v = 0.0;
        for (d, w) in dampers.iter_mut().zip(wheels) {
            assert_eq!(d.step(Some(w.4), dt).0, 0.0);
            assert!(!d.grounded);
        }
        v -= WORLD_GRAVITY * dt;
        // Its second: each spring from its whole length to where it is.
        let push: f32 = dampers
            .iter_mut()
            .zip(wheels)
            .map(|(d, w)| d.step(Some(w.4), dt).0)
            .sum();
        v + (push - weight) * dt
    }

    // A vehicle's first wheel step finds no ground (its contact count is
    // 0 until a world step has run, 0x8219F62C), so its springs start the
    // next one from their whole length and their damping kicks it up by c x
    // (L - cur) per wheel. The installed templates at their authored poses
    // (springs as cast with the template's wheel radius): the Phoenix's
    // (25, 1.0, 0.35, 0.20 at 0.177, 0.139, 0.249, 0.227; gravity factor
    // 1.7) +0.46 m/s, Xenia parkedcar1 +0.475; the Fuel Trailer's (front
    // 4.5, 2.0, 0.70, 0.30 at -0.016; rear 15, 3.0, 0.55, 0.30 at 0.156)
    // about 5.1, Xenia trailers3/4 0xF030B +5.11; the Box Trailer's (front
    // 4.5, 1.7, 0.70, 0.30 at -0.125; rear 15, 3.0, 0.60, 0.30 at 0.172)
    // about 5.2, Xenia trailers3 +5.29; the Austin (OC) cab's (15, 2.0,
    // 0.315, 0.115 at 0.105 on all six, its authored pose on the dock's
    // PHY2 cells; gravity factor 2.0) about 2.4, Xenia trailers3 0xF0305
    // -0.15 then +2.409, its peak 0.17 m up about 0.15 s after it was added
    // and back at its authored height by 0.45 s (engine-only: +2.396,
    // 0.177 m, 0.150 s, 0.45 s). Xenia trailers2's cabs, first seen falling
    // (-0.40 and -0.34), were read after their kick.
    #[test]
    fn a_vehicles_springs_kick_on_its_first_step_with_ground() {
        let pair = |w: (f32, f32, f32, f32, f32)| [w, w];
        let phoenix: Vec<_> = [0.177, 0.139, 0.249, 0.227]
            .iter()
            .map(|&cur| (25.0, 1.0, 0.35, 0.20, cur))
            .collect();
        let v = first_kick(&phoenix, 1.7);
        assert!((v - 0.46).abs() < 0.03, "phoenix {v}");
        let fuel: Vec<_> = pair((4.5, 2.0, 0.70, 0.30, -0.016))
            .into_iter()
            .chain(pair((15.0, 3.0, 0.55, 0.30, 0.156)))
            .collect();
        let v = first_kick(&fuel, 2.0);
        assert!((v - 5.11).abs() < 0.2, "fuel trailer {v}");
        let boxed: Vec<_> = pair((4.5, 1.7, 0.70, 0.30, -0.125))
            .into_iter()
            .chain(pair((15.0, 3.0, 0.60, 0.30, 0.172)))
            .collect();
        let v = first_kick(&boxed, 2.0);
        assert!((v - 5.29).abs() < 0.2, "box trailer {v}");
        let cab = vec![(15.0, 2.0, 0.315, 0.115, 0.105); 6];
        let v = first_kick(&cab, 2.0);
        assert!((v - 2.409).abs() < 0.1, "austin cab {v}");
    }

    // A vehicle is stepped from add (Xenia parkedcar1): its first steps
    // it is awake, kicked by its springs' first contact; once still it
    // sleeps, and only then does the game take up goods onto its bed
    // (m2-alpha, settle7/8's order: the El Grande asleep before its crates
    // are bodies).
    #[test]
    fn a_vehicle_added_is_awake_until_it_has_settled() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let id = p.add_vehicle(&car(), Vec3::new(0.0, car().ride_height(), 0.0), 0.0);
        p.step(DT);
        assert!(!p.vehicle_asleep(id), "asleep on its first step");
        let parked = VehicleControls {
            parked: true,
            ..Default::default()
        };
        let mut asleep_at = None;
        for k in 0..600 {
            p.drive(id, parked);
            p.step(DT);
            if p.vehicle_asleep(id) {
                asleep_at = Some(k);
                break;
            }
        }
        let k = asleep_at.expect("never slept");
        assert!(k > 30, "slept after only {k} steps");
    }

    // A trailer's springs go where its template's `_CarWheel`s say (the
    // 360 builds its wheels from them, 0x8219B5A0): the Fuel Trailer's are
    // its two landing legs (nodes at 0.14 m, front) and one of its two
    // axles (back), not the model's four wheels; a car whose records name
    // its own wheels keeps them.
    // The Sidecar Motorcycle: its model has four wheel nodes (the side
    // wheel twice, 13 cm apart), its template three `_CarWheel` records
    // (front; back; the sidecar's, back). Built on the records it stands
    // on three wheels, and the drive's back share is split two ways, not
    // three (drivetest: 110 of 110 km/h, no hunting; 69 on the four).
    #[test]
    fn a_sidecar_stands_on_its_three_car_wheel_records() {
        let mut spec = car();
        let wheel = |x: f32, z: f32, steers: bool| crate::vehicle::WheelSpec {
            centre: Vec3::new(x, 0.38, z),
            radius: 0.35,
            width: 0.2,
            steers,
            up: Vec3::Y,
        };
        spec.wheels = vec![
            wheel(0.0, 0.83, true),
            wheel(-1.24, -0.52, false),
            wheel(-1.37, -0.52, false),
            wheel(0.0, -0.75, false),
        ];
        spec.node_names = vec![0x20, 0x21, 0x22, 0x23];
        spec.rest = spec
            .wheels
            .iter()
            .map(|w| Mat4::from_translation(w.centre))
            .collect();
        let record = |node, back| crate::tuning::CarWheel { node, yaw: 0, back };
        let s = spec.clone().with_car_wheels(&[
            record(0x20, false),
            record(0x23, true),
            record(0x22, true),
        ]);
        let w = s.ground_wheels();
        assert_eq!(w.len(), 3);
        assert_eq!(w.iter().filter(|w| !w.steers).count(), 2);
        assert!(w.iter().all(|w| w.centre.x != -1.24));
        // Each back wheel's share with the drive all at the back.
        assert_eq!(super::drive_share(false, 1.0, 1, 2), 1.0);
    }

    #[test]
    fn springs_go_where_the_templates_car_wheels_say() {
        let mut spec = car();
        spec.node_names = vec![0x10, 0x11, 0x12, 0x13];
        spec.rest = vec![
            Mat4::from_translation(Vec3::new(-0.54, 0.14, -3.0)),
            Mat4::from_translation(Vec3::new(-0.76, 0.59, -10.3)),
            Mat4::from_translation(Vec3::new(0.76, 0.59, -10.3)),
            Mat4::from_translation(Vec3::new(0.38, 0.14, -3.0)),
        ];
        let records = [
            crate::tuning::CarWheel {
                node: 0x10,
                yaw: 0,
                back: false,
            },
            crate::tuning::CarWheel {
                node: 0x11,
                yaw: 0,
                back: true,
            },
            crate::tuning::CarWheel {
                node: 0x12,
                yaw: 0,
                back: true,
            },
            crate::tuning::CarWheel {
                node: 0x13,
                yaw: 0,
                back: false,
            },
        ];
        let s = spec.clone().with_car_wheels(&records);
        let w = s.ground_wheels();
        assert_eq!(w.len(), 4);
        assert!(w[0].steers && !w[1].steers && !w[2].steers && w[3].steers);
        assert!((w[0].centre.y - 0.14).abs() < 1e-6);
        assert!((w[1].centre - Vec3::new(-0.76, 0.59, -10.3)).length() < 1e-6);
        // Its drawn wheels stay the model's.
        assert_eq!(s.wheels, spec.wheels);
        // Records naming its own wheels: no change.
        let mut own = spec.clone();
        own.node_names = (0..own.wheels.len() as u32).collect();
        own.rest = own
            .wheels
            .iter()
            .map(|w| Mat4::from_translation(w.centre))
            .collect();
        let same: Vec<crate::tuning::CarWheel> = own
            .wheels
            .iter()
            .enumerate()
            .map(|(i, w)| crate::tuning::CarWheel {
                node: i as u32,
                yaw: 0,
                back: !w.steers,
            })
            .collect();
        assert!(own.clone().with_car_wheels(&same).spring_wheels.is_none());
        // A raked fork's node: its wheel stays the model's own and in its
        // place, its spring along the node's up (0x8219EF90), and it is
        // drawn moving along it.
        let rake = 31.5f32.to_radians();
        let front = own.wheels.iter().position(|w| w.steers).unwrap();
        let back = own.wheels.iter().position(|w| !w.steers).unwrap();
        own.rest[front] *= Mat4::from_rotation_x(-rake);
        let raked = own.with_car_wheels(&same);
        assert!(raked.spring_wheels.is_none());
        let up = Vec3::new(0.0, rake.cos(), -rake.sin());
        assert!(raked.wheels[front].up.distance(up) < 1e-5);
        assert_eq!(raked.wheels[back].up, Vec3::Y);
        assert_eq!(raked.wheels[front].centre, spec.wheels[front].centre);
        let mut lifted = raked.clone();
        lifted.node_wheel = vec![Some(front), Some(back)];
        let mut nodes = [Mat4::IDENTITY; 2];
        lifted.lift_wheels(&mut nodes, &vec![0.1; lifted.wheels.len()]);
        assert!(nodes[0].w_axis.truncate().distance(up * 0.1) < 1e-5);
        assert!(nodes[1].w_axis.truncate().distance(Vec3::Y * 0.1) < 1e-5);
        // None: no change.
        assert!(spec.with_car_wheels(&[]).spring_wheels.is_none());
    }

    // What a vehicle's body touches that is no static is told by its
    // owner: another vehicle's chassis by its id (the first-step log).
    #[test]
    fn a_vehicles_touches_name_their_owners() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let h = car().ride_height();
        let a = p.add_vehicle(&car(), Vec3::new(0.0, h, 0.0), 0.0);
        let b = p.add_vehicle(&car(), Vec3::new(0.5, h, 0.0), 0.0);
        p.step(DT);
        let told = p.vehicle_touching_bodies(a);
        assert!(
            told.iter()
                .any(|t| t.starts_with(&format!("vehicle {}", b.0))),
            "{told:?}"
        );
    }

    // A vehicle's first-step kick follows its ground's normal, as the 360's
    // does: the wheel step pushes along the contact plane's normal at the
    // spring's top (0x8219F510), and the car step takes each push's level
    // part off by the footing (x and z times 1 - C+0x178, 0x8219C27C), which
    // 0x8219E020 works out before the wheel steps, so from the wheels'
    // ground before this step: none on the kick (the first step has none).
    // Xenia p769b: the El Grande's kick on its 9-degree pad, (-0.41, 1.98,
    // -0.12), within about 3 degrees of its up. Inferred: that 0x8219E020
    // reads the last step's ground (C+0x178's writer is not found).
    #[test]
    fn a_first_step_kick_on_a_slope_follows_its_ground() {
        let mut spec = car();
        spec.tuning.springs = Some(Springs {
            strength: (4.5, 15.0),
            damping: (2.0, 3.0),
            stretch: (0.4, 0.25),
            squeeze: (0.3, 0.3),
            extra: 0.0,
            gravity_factor: 2.0,
            radius: (0.71, 0.57),
        });
        let rear = spec
            .wheels
            .iter()
            .map(|w| w.centre.z)
            .fold(f32::MAX, f32::min);
        let front = spec
            .wheels
            .iter()
            .map(|w| w.centre.z)
            .fold(f32::MIN, f32::max);
        let r = spec.wheels[0].radius;
        let at = |x: f32, y: f32, z: f32, steers: bool| crate::vehicle::WheelSpec {
            centre: Vec3::new(x, y, z),
            radius: r,
            width: 0.3,
            steers,
            up: Vec3::Y,
        };
        spec.spring_wheels = Some(
            vec![
                at(-0.54, 0.14, front, true),
                at(-0.76, 0.59, rear, false),
                at(0.76, 0.59, rear, false),
                at(0.38, 0.14, front, true),
            ]
            .into(),
        );
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        let tilt = Quat::from_rotation_z(9f32.to_radians());
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            tilt * Vec3::new(0.0, -1.0, 0.0),
            tilt,
        );
        let id = p.add_vehicle_turned(&spec, Vec3::ZERO, tilt);
        p.step(DT);
        p.step(DT);
        let v = p.vehicle_velocity(id);
        assert!(v.length() > 4.0, "no kick: {v}");
        let normal = tilt * Vec3::Y;
        let off = v.normalize().angle_between(normal).to_degrees();
        assert!(
            off < 3.0,
            "kick {v} is {off:.1} deg off its ground's normal"
        );
    }

    // A parked trailer (nobody at the wheel) on its legs and one axle, as
    // the game builds the Fuel Trailer (its `_CarWheel` springs, its
    // template's springs and tyres): its first-step kick pitches it, and
    // with no hold of an empty car (none is found in the 360 code) its
    // axles' tyres take only the 360's no-input slowing. Xenia sub1: v_x
    // -0.036 along its length just after the kick; the port's invented
    // parked hold made it -0.15.
    #[test]
    fn a_parked_trailers_kick_is_not_turned_into_a_slide() {
        let mut spec = car();
        spec.tuning.springs = Some(Springs {
            strength: (4.5, 15.0),
            damping: (2.0, 3.0),
            stretch: (0.4, 0.25),
            squeeze: (0.3, 0.3),
            extra: 0.0,
            gravity_factor: 2.0,
            radius: (0.71, 0.57),
        });
        spec.tuning.tyres = Some(crate::tuning::Tyres {
            rolling: (0.5, 0.5),
            brake: (3.0, 2.0),
            emergency: (0.1, 0.1),
            side: (1.0, 1.0),
            ..crate::tuning::Tyres::DEFAULT
        });
        let rear = spec
            .wheels
            .iter()
            .map(|w| w.centre.z)
            .fold(f32::MAX, f32::min);
        let front = spec
            .wheels
            .iter()
            .map(|w| w.centre.z)
            .fold(f32::MIN, f32::max);
        let r = spec.wheels[0].radius;
        let at = |x: f32, y: f32, z: f32, steers: bool| crate::vehicle::WheelSpec {
            centre: Vec3::new(x, y, z),
            radius: r,
            width: 0.3,
            steers,
            up: Vec3::Y,
        };
        spec.spring_wheels = Some(
            vec![
                at(-0.54, 0.14, front, true),
                at(-0.76, 0.59, rear, false),
                at(0.76, 0.59, rear, false),
                at(0.38, 0.14, front, true),
            ]
            .into(),
        );
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(200.0, 1.0, 200.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -1.0, 0.0),
            Quat::IDENTITY,
        );
        let id = p.add_vehicle(&spec, Vec3::ZERO, 0.0);
        let parked = VehicleControls {
            parked: true,
            ..Default::default()
        };
        for _ in 0..2 {
            p.drive(id, parked);
            p.step(DT);
        }
        let v = p.vehicle_velocity(id);
        assert!(v.y > 4.0, "no kick: {v}");
        assert!(v.z.abs() < 0.08, "thrown along its length: {v}");
    }

    // The push is never a pull: a spring stretching fast enough that its
    // damping outweighs it gives nothing (0x8219F6DC); off the ground it
    // gives nothing and next touches as from its whole length.
    #[test]
    fn a_wheel_push_is_never_a_pull() {
        let mut d = Damper::new(25.0, 3.0, 0.35, 0.20);
        assert_eq!(d.prev, 0.20);
        d.ready = true;
        let (push, spring) = d.step(Some(0.34), 1.0 / 60.0);
        assert_eq!(push, 0.0);
        assert!(spring > 0.0);
        assert_eq!(d.prev, 0.34);
        assert_eq!(d.step(None, 1.0 / 60.0), (0.0, 0.0));
        assert_eq!(d.prev, 0.35);
        assert_eq!(Damper::new(25.0, 3.0, 0.0, 0.2).prev, 0.0);
    }

    // Its springs hang as the 360 code hangs them: from their squeeze
    // above the model's wheels, as long as their lengths together. In the
    // air its wheels drop their stretch and the extra length below the
    // model's; standing on four of strength k with a gravity factor f,
    // they are squeezed (g + (f - 1) 10) / 4k on average (the back pair more, carrying
    // more of the weight), so its wheels sit that much higher, and the
    // chassis that much less above its model's height.
    #[test]
    fn its_springs_hang_as_the_360_codes() {
        for (k, f) in [(8.0, 1.0), (25.0, 2.0), (60.0, 2.0)] {
            let mut spec = car();
            let springs = Springs {
                strength: (k, k),
                damping: (1.7, 1.7),
                stretch: (0.25, 0.25),
                squeeze: (0.15, 0.15),
                extra: 0.05,
                gravity_factor: f,
                radius: (0.0, 0.0),
            };
            spec.tuning.springs = Some(springs);
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 500.0);
            p.step(DT);
            let id = p.add_vehicle(&spec, Vec3::new(0.0, spec.ride_height() + 3.0, -400.0), 0.0);
            p.step(DT);
            let hang = p.vehicle_wheel_lift(id);
            assert!(hang.iter().all(|l| (l + 0.3).abs() < 1e-4), "{k}: {hang:?}");
            for _ in 0..300 {
                p.step(DT);
            }
            // The world's gravity, and the 360's extra weight (f - 1) x its
            // gravity of 10 (0x8219EE14, [`GRAVITY_360`]) on the springs.
            let want = (WORLD_GRAVITY + (f - 1.0) * GRAVITY_360) / (4.0 * k);
            let sag = p.vehicle_suspension(id);
            let mean = sag.iter().sum::<f32>() / 4.0;
            // Within 1%: with the 360's own damper ([`Damper`]) the springs
            // settle where they carry that weight (Rapier's damper had them
            // 2 to 4% short).
            assert!((mean - want).abs() < 0.01 * want, "{k}: {sag:?} {want}");
            assert!(sag[2] > sag[0], "{k}: {sag:?}");
            let lift = p.vehicle_wheel_lift(id);
            let mean_lift = lift.iter().sum::<f32>() / 4.0;
            assert!((mean_lift - (mean - 0.3)).abs() < 1e-4, "{k}: {lift:?}");
            let y = p.vehicle_transform(id).expect("car").w_axis.y;
            assert!(
                (y - (spec.ride_height() + 0.3 - mean)).abs() < 0.02,
                "{k}: {y}"
            );
        }
    }

    // Sliding sideways, its tyres damp the slide as the 360 code's do: each
    // axle by its sideways grip a second, so with 1.5 on both it slows as
    // exp(-3 t), with no limit on how hard; on the handbrake (its
    // `EmergencyBrake` 0.2) the axles keep 0.33 + 0.67 x 0.2 of it.
    #[test]
    fn its_tyres_damp_a_sideways_slide_as_the_360s_do() {
        let slide = |handbrake: bool| {
            let mut spec = car();
            spec.tuning.tyres = Some(Tyres {
                emergency: (0.2, 0.2),
                ..Tyres::DEFAULT
            });
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 500.0);
            p.step(DT);
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, -400.0), 0.0);
            let still = VehicleControls {
                brake: handbrake,
                ..Default::default()
            };
            for _ in 0..90 {
                p.drive(id, still);
                p.step(DT);
            }
            p.set_vehicle_velocity(id, Vec3::X * 4.0);
            for _ in 0..15 {
                p.drive(id, still);
                p.step(DT);
            }
            p.vehicle_velocity(id).x
        };
        let gripped = slide(false);
        let want = 4.0 * (-3.0f32 * 0.25).exp();
        assert!((gripped - want).abs() < 0.15 * want, "{gripped} {want}");
        let held = slide(true);
        let want = 4.0 * (-3.0f32 * 0.25 * (0.33 + 0.67 * 0.2)).exp();
        assert!((held - want).abs() < 0.15 * want, "{held} {want}");
    }

    // Its brake lamps glow while it is driven against the way it rolls or
    // on its handbrake, and not as it drives on, coasts or stands parked.
    #[test]
    fn it_brakes_with_its_lamps_lit() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 500.0);
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.5, -400.0), 0.0);
        let run = |p: &mut Physics, c: VehicleControls, steps: usize| {
            for _ in 0..steps {
                p.drive(id, c);
                p.step(DT);
            }
            p.vehicle_braking(id)
        };
        let go = VehicleControls {
            throttle: 1.0,
            ..VehicleControls::default()
        };
        assert!(!run(&mut p, go, 120));
        let back = VehicleControls {
            throttle: -1.0,
            ..VehicleControls::default()
        };
        assert!(run(&mut p, back, 5));
        assert!(!run(&mut p, VehicleControls::default(), 5));
        let handbrake = VehicleControls {
            brake: true,
            ..VehicleControls::default()
        };
        assert!(run(&mut p, handbrake, 5));
        let parked = VehicleControls {
            parked: true,
            ..VehicleControls::default()
        };
        assert!(!run(&mut p, parked, 5));
    }

    // Back from a stop: brake lamps until the gearbox is in reverse, then
    // the reversing lamps alone; forward again there, the brake lamps.
    #[test]
    fn its_reversing_lamps_need_reverse_gear_not_rolling_back() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 600.0);
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let run = |p: &mut Physics, throttle: f32, steps: usize| {
            for _ in 0..steps {
                p.drive(
                    id,
                    VehicleControls {
                        throttle,
                        ..Default::default()
                    },
                );
                p.step(DT);
            }
            let l = p.vehicle_lamps(id);
            (l.brake, l.reverse)
        };
        run(&mut p, 0.0, 60);
        assert_eq!(run(&mut p, -1.0, 1), (true, false));
        assert_eq!(run(&mut p, -1.0, (3.0 / DT) as usize), (false, true));
        assert!(p.vehicle_rolling(id) < -0.3);
        // Still rolling back, X let go.
        assert_eq!(run(&mut p, 0.0, 1), (false, false));
        assert!(p.vehicle_rolling(id) < -0.3);
        assert_eq!(run(&mut p, 1.0, 1), (true, false));
    }

    #[test]
    fn springs_and_dampers_come_from_the_template() {
        let ride = |k: f32, c: f32| {
            let mut spec = car();
            spec.tuning.springs = Some(Springs {
                strength: (k, k),
                damping: (c, c),
                gravity_factor: 1.0,
                ..Springs::DEFAULT
            });
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 500.0);
            p.step(DT);
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, -400.0), 0.0);
            for _ in 0..180 {
                p.step(DT);
            }
            let sag = p.vehicle_suspension(id).iter().sum::<f32>() / 4.0;
            let height = |p: &Physics| p.vehicle_transform(id).expect("car").w_axis.y;
            let rest = height(&p);
            let v = p.vehicle_velocity(id);
            p.set_vehicle_velocity(id, v - Vec3::Y * 0.3);
            let mut t = 0.0;
            loop {
                p.step(DT);
                t += DT;
                if height(&p) >= rest || t > 2.0 {
                    break;
                }
            }
            (sag, t)
        };
        let half = |k: f32, c: f32| {
            let w = (4.0 * k).sqrt();
            let zeta = 4.0 * c / (2.0 * w);
            std::f32::consts::PI / (w * (1.0 - zeta * zeta).sqrt())
        };
        // An M151's 25 and 1.7: 9.8 cm down, back up after 0.34 s.
        let (sag, t) = ride(25.0, 1.7);
        assert!((sag - WORLD_GRAVITY / 100.0).abs() < 0.01, "{sag}");
        assert!((t - half(25.0, 1.7)).abs() < 0.04, "{t}");
        // A sports car's 60 and 3: 4.1 cm, 0.22 s.
        let (sag, t) = ride(60.0, 3.0);
        assert!((sag - 9.81 / 240.0).abs() < 0.01, "{sag}");
        assert!((t - half(60.0, 3.0)).abs() < 0.04, "{t}");
    }

    #[test]
    fn a_car_s_hull_slides_free_upright_and_drags_once_tipped() {
        assert_eq!(car_hull_friction(1.0), 0.0);
        assert_eq!(car_hull_friction(0.01), 0.0);
        assert_eq!(car_hull_friction(0.0), CAR_TIPPED_FRICTION);
        assert_eq!(car_hull_friction(-1.0), 0.3);
        assert_eq!(hull_feel(&car()), (true, 0.0));
        assert_eq!(hull_feel(&helicopter()), (false, 0.3));
        let mut b = boat();
        b.tuning.boat = Some(BoatTuning {
            hull_friction: 0.6,
            ..BOAT
        });
        assert_eq!(hull_feel(&b), (false, 0.6));
        // Put down on its roof, a step on its hull holds on.
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        p.step(DT);
        let id = p.add_vehicle_turned(
            &car(),
            Vec3::new(0.0, 2.0, 0.0),
            Quat::from_rotation_z(std::f32::consts::PI),
        );
        let hull = |p: &Physics| {
            let v = p.vehicles[id.0].as_ref().unwrap();
            let b = p.world.bodies.get(v.controller.chassis).unwrap();
            p.world.colliders.get(b.colliders()[0]).unwrap().friction()
        };
        assert_eq!(hull(&p), 0.0);
        p.step(DT);
        assert_eq!(hull(&p), CAR_TIPPED_FRICTION);
    }

    // A wreck's rebuilt body keeps its mass from the moment it is wrecked,
    // not only after a step: the death frame's blasts push it by that mass
    // (0x8215CBC8 sizes each by 0x8262C120). q728k: 2000 kg read 4000.
    #[test]
    fn a_wrecks_rebuilt_body_keeps_its_mass_at_once() {
        let mut p = Physics::new();
        let mut spec = car();
        spec.tuning.mass = Some(2000.0);
        let (lo, hi) = (Vec3::new(-0.9, 0.4, -2.0), Vec3::new(0.9, 1.4, 2.0));
        let corners: Vec<Vec3> = (0..8)
            .map(|k| {
                Vec3::new(
                    if k & 1 == 0 { lo.x } else { hi.x },
                    if k & 2 == 0 { lo.y } else { hi.y },
                    if k & 4 == 0 { lo.z } else { hi.z },
                )
            })
            .collect();
        spec.wreck = Some(crate::vehicle::WreckBody {
            shapes: vec![corners.clone(), corners].into(),
            material: BodyMaterial::COMMON,
        });
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 5.0, 0.0), 0.0);
        p.step(DT);
        assert!((p.vehicle_chassis_mass(id).unwrap() - 2000.0).abs() < 1.0);
        p.wreck_vehicle(id);
        let now = p.vehicle_chassis_mass(id).unwrap();
        assert!((now - 2000.0).abs() < 1.0, "{now}");
        p.step(DT);
        let later = p.vehicle_chassis_mass(id).unwrap();
        assert!((later - 2000.0).abs() < 1.0, "{later}");
    }

    // The ground under a car read from above: the plain ray meets its
    // roof, the fixed one the ground it stands on.
    #[test]
    fn a_fixed_ray_reads_the_ground_under_a_car_not_its_roof() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 50.0);
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..60 {
            p.step(DT);
        }
        let top = p.vehicle_transform(id).unwrap().w_axis.y;
        let from = Vec3::new(0.0, 20.0, 0.0);
        let plain = 20.0 - p.cast_ray(from, Vec3::NEG_Y, 60.0).unwrap().0;
        let fixed = 20.0 - p.cast_ray_fixed(from, Vec3::NEG_Y, 60.0).unwrap().0;
        assert!(
            plain > 0.3,
            "the plain ray meets the car: {plain} (car at {top})"
        );
        assert!(fixed.abs() < 0.05, "the fixed ray meets the floor: {fixed}");
    }

    #[test]
    fn wrecks_drop_onto_their_rims_and_scrape_to_a_stop() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..180 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let fast = p.vehicle_speed(id);
        assert!(fast > 5.0, "{fast}");
        p.wreck_vehicle(id);
        // Nobody can drive it now, nor does the throttle it had push it.
        // It scrapes to a stop as a `PHY2` body of the commonest record
        // does: friction 0.3, no linear damping; it slides on for seconds.
        for _ in 0..900 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let v = p.vehicle_velocity(id);
        assert!(v.length() < 0.3, "still sliding at {v}");
        // On its rims: the wheels' centres (0.35 m up the model) are
        // their rims' reach above the ground, the tyres' bottoms below it.
        let rims = 0.35 - 0.35 * WRECK_RIM;
        let y = p.vehicle_transform(id).unwrap().w_axis.y;
        assert!((y + rims).abs() < 0.05, "origin at {y}, not {}", -rims);
        let up = p.vehicle_transform(id).unwrap().transform_vector3(Vec3::Y);
        assert!(up.y > 0.9, "tipped: {up}");
    }

    #[test]
    fn tanks_turn_on_the_spot() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        p.step(DT);
        let tank = VehicleSpec {
            tracked: true,
            mass: 30_000.0,
            ..car()
        };
        let id = p.add_vehicle(&tank, Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..120 {
            p.step(DT);
        }
        for _ in 0..60 {
            p.drive(
                id,
                VehicleControls {
                    steer: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let t = p.vehicle_transform(id).unwrap();
        let nose = t.transform_vector3(Vec3::Z);
        let at = t.transform_point3(Vec3::ZERO);
        assert!(nose.x > 0.4, "facing {nose}");
        assert!(at.x.hypot(at.z) < 0.5, "moved to {at}");
        let wheels = p.vehicle_wheels(id);
        assert!(wheels.iter().all(|w| w.0 == 0.0), "{wheels:?}");
    }

    #[test]
    fn leaves_and_hidden_parts_dont_stand_in_the_way() {
        use m2_assets::physics::{Body, Geometry, Part, Shape};
        let part = |node: u32, body: Option<usize>, shape: Option<usize>| Part {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            node_hash: 0,
            node,
            body,
            shape,
            unk_link: 0,
            parent: None,
            first_child: None,
            next_sibling: None,
        };
        let shape = |part: usize, class: u32| {
            let mut record = [0; 26];
            record[4] = class;
            Shape {
                radius: 0.0,
                geometry: Geometry::Box {
                    half_extents: [1.0; 3],
                },
                part,
                record,
            }
        };
        let p = Phy2 {
            version: 0x39,
            model: 0,
            unk_0x14: [0; 3],
            constraints: Vec::new(),
            // A trunk and its leaves on node 1, a piece it breaks into on
            // node 2 (hidden intact).
            parts: vec![
                part(1, Some(0), None),
                part(1, None, Some(0)),
                part(1, None, Some(1)),
                part(2, None, Some(2)),
            ],
            bodies: vec![Body {
                inertia: [f32::MAX; 9],
                centre_of_mass: [0.0; 3],
                mass: 0.0,
                unk: [0.3; 4],
                unk_words: [0; 8],
            }],
            shapes: vec![shape(1, 0x27), shape(2, 0x28), shape(3, 0x27)],
        };
        let hidden = [false, false, true];
        let stands: Vec<bool> = (0..3).map(|k| standing(&p, k, &hidden)).collect();
        assert_eq!(stands, [true, false, false]);
        // A model that shows everything: only the leaves go through.
        assert!(standing(&p, 2, &[]));
        assert!(!standing(&p, 1, &[]));
        // On a vehicle that flag is its bumper's: it stays, unless its
        // part is hidden.
        let shows: Vec<bool> = (0..3).map(|k| shown(&p, k, &hidden)).collect();
        assert_eq!(shows, [true, true, false]);
        assert_eq!(
            layer_of(&collision_layers::VEHICLE, 0x28, 3),
            collision_layers::BUMPER_LAYER
        );
        let meets = |l| collision_layers::meet(collision_layers::BUMPER_LAYER, l);
        assert!([8, 9, 11, 12, 13, 18, 20, 21].into_iter().all(meets));
        assert!(!(1..=7).any(meets));
    }

    #[test]
    fn a_broken_off_piece_takes_its_models_body_on_or_under_its_node() {
        use m2_assets::physics::{Body, Part};
        let part = |node: u32, body: Option<usize>| Part {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            node_hash: 0,
            node,
            body,
            shape: None,
            unk_link: 0,
            parent: None,
            first_child: None,
            next_sibling: None,
        };
        let body = |mass: f32| Body {
            inertia: [1.0; 9],
            centre_of_mass: [0.0; 3],
            mass,
            unk: [0.3; 4],
            unk_words: [0; 8],
        };
        // Nodes: 0 the root, 1 a piece, 2 under it with the piece's body,
        // 3 a piece with none.
        let p = Phy2 {
            version: 0x39,
            model: 0,
            unk_0x14: [0; 3],
            constraints: Vec::new(),
            parts: vec![part(0, Some(0)), part(2, Some(1))],
            bodies: vec![body(900.0), body(40.0)],
            shapes: Vec::new(),
        };
        let parent = |n: u16| [None, Some(0), Some(1), Some(0)][usize::from(n)];
        let (i, node) = chunk_body(&p, parent, 1).expect("the body under it");
        assert_eq!((i, node), (1, 2));
        let b = &p.bodies[i];
        assert_eq!(b.mass, 40.0);
        assert_eq!(BodyMaterial::of(b), BodyMaterial::COMMON);
        assert!(chunk_body(&p, parent, 3).is_none());
    }

    /// PmcCon013's toolbox (90C0E777) shows two bodies with mass intact
    /// and breaks into two more: whole, it moves by the first two. A
    /// traffic light's intact body is fixed and holds it until it breaks.
    #[test]
    fn a_prop_that_breaks_moves_whole_unless_a_fixed_body_holds_it() {
        use m2_assets::physics::{Body, Part};
        let part = |node: u32, body: usize| Part {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            node_hash: 0,
            node,
            body: Some(body),
            shape: None,
            unk_link: 0,
            parent: None,
            first_child: None,
            next_sibling: None,
        };
        let body = |mass: f32| Body {
            inertia: [1.0; 9],
            centre_of_mass: [0.0; 3],
            mass,
            unk: [0.3; 4],
            unk_words: [0; 8],
        };
        let mut p = Phy2 {
            version: 0x39,
            model: 0,
            unk_0x14: [0; 3],
            constraints: Vec::new(),
            parts: vec![part(0, 3), part(5, 0), part(3, 2), part(4, 1)],
            bodies: vec![body(350.0), body(44.0), body(206.0), body(100.0)],
            shapes: Vec::new(),
        };
        let off = |n: usize| n == 3 || n == 4;
        assert_eq!(whole_bodies(&p, off), [3, 0]);
        p.bodies[3].mass = 0.0;
        assert!(whole_bodies(&p, off).is_empty());
    }

    #[test]
    fn a_loose_piece_carries_the_nodes_under_it() {
        // A base, an arm 2 m up on it, and a lamp 1 m along the arm.
        let rest = vec![
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::Y * 2.0),
            Mat4::from_translation(Vec3::new(1.0, 2.0, 0.0)),
        ];
        let loose = Loose {
            pieces: vec![LoosePiece {
                heart: None,
                node: Some(1),
                shape: r::SharedShape::cuboid(0.5, 0.1, 0.1),
                mass: 10.0,
                material: BodyMaterial::DEBRIS,
                from_model: rest[1].inverse(),
            }],
            breaks: true,
            intact: None,
            mass: 10.0,
            rest: rest.clone(),
            owner: vec![None, Some(0), Some(0)],
            flying: vec![false, true, true],
        };
        let placed = Mat4::from_translation(Vec3::new(100.0, 0.0, 0.0));
        let starts = loose.starts(placed);
        assert!(
            starts[0]
                .w_axis
                .truncate()
                .distance(Vec3::new(100.0, 2.0, 0.0))
                < 1e-4
        );
        for (a, b) in loose.posed(placed, &starts).iter().zip(&rest) {
            assert!(a.abs_diff_eq(*b, 1e-4), "{a} {b}");
        }
        // The arm down by the base, turned a quarter about z: the lamp
        // goes with it, the base stays.
        let fallen = Mat4::from_translation(Vec3::new(101.0, 0.1, 0.0))
            * Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let posed = loose.posed(placed, &[fallen]);
        assert!(posed[0].abs_diff_eq(rest[0], 1e-4));
        let lamp = (placed * posed[2]).w_axis.truncate();
        assert!(lamp.distance(Vec3::new(101.0, 1.1, 0.0)) < 1e-4, "{lamp}");
    }

    // A car driven into a prop that is a body of its own (asleep where it
    // stands) reports the meeting with the speed they closed at and the
    // prop's mass: what the crash rules take (0x82162BB8, 0x82163758).
    #[test]
    fn a_car_meeting_a_prop_body_reports_its_closing_speed_and_mass() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        let crate_ = LoosePiece {
            heart: None,
            node: None,
            shape: r::SharedShape::cuboid(0.5, 0.5, 0.5),
            mass: 80.0,
            material: BodyMaterial::DEBRIS,
            from_model: Mat4::IDENTITY,
        };
        let d = p.add_prop_body(
            &crate_,
            Mat4::from_translation(Vec3::new(0.0, 0.5, 12.0)),
            true,
        );
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..30 {
            p.step(DT);
        }
        let mut met = None;
        for _ in 0..240 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
            if let Some(h) = p.vehicle_prop_hits(id).into_iter().find(|h| h.0 == d) {
                met = Some(h);
                break;
            }
        }
        let (_, _, closing, mass) = met.expect("the car met the crate");
        assert!(closing > 1.0, "closing at {closing} m/s");
        assert!((mass - 80.0).abs() < 1.0, "{mass} kg");
    }

    // Was `vehicles_drive_through_loose_pieces` (invented, round 90).
    #[test]
    fn a_vehicles_hull_meets_loose_pieces() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        // A heavy beam lying across the way 10 m ahead, settled.
        let beam = LoosePiece {
            heart: None,
            node: None,
            shape: r::SharedShape::cuboid(2.0, 0.3, 0.3),
            mass: 400.0,
            material: BodyMaterial::DEBRIS,
            from_model: Mat4::IDENTITY,
        };
        let d = p.add_debris(
            &beam,
            Mat4::from_translation(Vec3::new(0.0, 0.3, 10.0)),
            Vec3::ZERO,
            Vec3::ZERO,
        );
        for _ in 0..60 {
            p.step(DT);
        }
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..60 {
            p.step(DT);
        }
        let rest = p.vehicle_transform(id).unwrap().w_axis.y;
        let mut highest = rest;
        for _ in 0..240 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
            highest = highest.max(p.vehicle_transform(id).unwrap().w_axis.y);
        }
        // The hull meets it, as the 360's loose objects meet everything:
        // the beam is shoved on or ridden over, not passed through.
        let beam_at = p.debris_place(d).unwrap().w_axis.truncate();
        let shoved = beam_at.distance(Vec3::new(0.0, 0.3, 10.0));
        assert!(
            shoved > 0.3 || highest > rest + 0.1,
            "the beam moved {shoved} m, the car rose {} m",
            highest - rest
        );
    }

    /// A 4 m wide, 2 m tall box 12 m ahead, `ghost` (only its AI box, as a
    /// jungle rock cluster's flags 0x25 shape) or solid: how far a car
    /// driving at it for 6 s gets in line with it, and whether a path
    /// sweep through it meets it.
    fn drive_at_box(ghost: bool) -> (f32, bool) {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        let block = r::SharedShape::cuboid(2.0, 1.0, 1.0);
        // A post far off as the model's solid part.
        let post = r::SharedShape::compound(vec![(
            pose(Vec3::new(30.0, 1.0, 0.0), Quat::IDENTITY),
            r::SharedShape::cuboid(0.1, 1.0, 0.1),
        )]);
        let mut shape = CollisionShape::cuboid(Vec3::ONE);
        if ghost {
            shape.shape = post;
            shape.ghost = Some(Ghost {
                shape: block,
                path: PathSolid::All,
            });
        } else {
            shape.shape = block;
        }
        p.add_static(
            StaticKey::Object(3),
            &shape,
            Vec3::new(0.0, 1.0, 12.0),
            Quat::IDENTITY,
        );
        p.step(DT);
        let met = p
            .sweep_obstacle(
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 1.0, 24.0),
                Vec3::new(1.0, 0.5, 0.05),
                None,
            )
            .is_some();
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        // The furthest it got while in line with the box: once stopped by
        // it, the car may glance off and go round it.
        let mut furthest = 0.0f32;
        for _ in 0..360 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
            let at = p.vehicle_transform(id).unwrap().w_axis;
            if at.x.abs() < 2.0 {
                furthest = furthest.max(at.z);
            }
        }
        (furthest, met)
    }

    #[test]
    fn a_car_drives_through_what_only_paths_see() {
        let (solid_z, solid_met) = drive_at_box(false);
        let (ghost_z, ghost_met) = drive_at_box(true);
        assert!(solid_met && ghost_met, "a path sweep meets both");
        assert!(solid_z < 12.0, "stopped by the solid box at {solid_z}");
        assert!(ghost_z > 20.0, "drove through the AI box to {ghost_z}");
    }

    // A tree: a trunk 1 m across stands in the way, its leaves 12 m across
    // don't; a path search sizes it up by all of it (0x821861B0).
    #[test]
    fn a_path_obstacles_box_is_its_whole_entitys() {
        let mut p = Physics::new();
        let mut tree = CollisionShape::cuboid(Vec3::new(0.5, 7.0, 0.5));
        tree.entity_box = Some((Vec3::new(-6.0, -7.0, -6.0), Vec3::new(6.0, 13.0, 6.0)));
        p.add_static(
            StaticKey::Object(9),
            &tree,
            Vec3::new(0.0, 7.0, 10.0),
            Quat::IDENTITY,
        );
        p.step(DT);
        let o = p
            .sweep_obstacle(
                Vec3::new(0.0, 2.0, 0.0),
                Vec3::new(0.0, 2.0, 20.0),
                Vec3::new(1.0, 1.0, 0.05),
                None,
            )
            .expect("meets the trunk");
        assert_eq!(o.min, Vec3::new(-6.0, -7.0, -6.0));
        assert_eq!(o.max, Vec3::new(6.0, 13.0, 6.0));
        // Gone with it.
        p.remove_static(StaticKey::Object(9));
        assert!(p.boxes.is_empty());
    }

    // A landing spot's clearance disc meets a trunk standing in it, and
    // passes it when told to leave that object out. A crate lower than
    // where the sweep stops doesn't count: the disc is 0.1 m tall, not a
    // ball reaching its radius below. The terrain under it counts once
    // the sweep reaches it.
    #[test]
    fn a_clearance_disc_meets_what_its_sweep_reaches() {
        let mut p = Physics::new();
        let ground = CollisionShape::cuboid(Vec3::new(50.0, 0.5, 50.0));
        p.add_static(
            StaticKey::Cell(1),
            &ground,
            Vec3::new(0.0, -0.5, 0.0),
            Quat::IDENTITY,
        );
        let trunk = CollisionShape::cuboid(Vec3::new(0.5, 7.0, 0.5));
        p.add_static(
            StaticKey::Object(9),
            &trunk,
            Vec3::new(8.0, 7.0, 0.0),
            Quat::IDENTITY,
        );
        let crate_ = CollisionShape::cuboid(Vec3::new(0.5, 0.5, 0.5));
        p.add_static(
            StaticKey::Object(4),
            &crate_,
            Vec3::new(-6.0, 0.5, 0.0),
            Quat::IDENTITY,
        );
        p.step(DT);
        // From 16 m down to 2.5 m, 13 m wide: the trunk, not the 1 m crate.
        let top = Vec3::new(0.0, 16.0, 0.0);
        assert_eq!(
            p.disc_meets_below_except(top, 13.5, 13.0, None, &|_| false),
            Some(Some(StaticKey::Object(9)))
        );
        assert_eq!(
            p.disc_meets_below_except(top, 13.5, 13.0, None, &|k| k == StaticKey::Object(9)),
            None
        );
        // Out of the disc's reach the trunk isn't met at all.
        assert!(!p.disc_meets_below(top, 13.5, 6.0, None));
        // Swept on down to 0.5 m, the crate is met.
        assert_eq!(
            p.disc_meets_below_except(top, 15.5, 7.0, None, &|k| k == StaticKey::Object(9)),
            Some(Some(StaticKey::Object(4)))
        );
        // And swept into the ground, the terrain.
        assert_eq!(
            p.disc_meets_below_except(Vec3::new(20.0, 2.0, 20.0), 3.0, 3.0, None, &|_| false),
            Some(Some(StaticKey::Cell(1)))
        );
    }

    #[test]
    fn only_some_layers_are_met_by_vehicles() {
        use crate::collision_layers::{BUILDING, meets_vehicles};
        // A rock cluster's two shapes (0x822E6FD8's sweep sees the first,
        // a tank meets the second), a chain fence, a wall, an AI bridge.
        let layer = |flags| layer_of(&BUILDING, flags, 3);
        assert!(!meets_vehicles(layer(0x25)));
        assert!(meets_vehicles(layer(0x03)));
        assert!(meets_vehicles(layer(0x07)));
        assert!(meets_vehicles(layer(0x27)));
        assert!(!meets_vehicles(layer(0x60)));
        assert!(!meets_vehicles(layer(0x05)));
    }

    /// A model of two 2 m boxes 10 m apart along x: one of flags 0x27 (a
    /// solid shape), one of 0x25 (an AI-only box), as its source.
    fn two_box_model() -> CollisionShape {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut runs = Vec::new();
        for (x, flags) in [(0.0f32, 0x27u32), (10.0, 0x25)] {
            let lo = Vec3::new(x - 1.0, 0.0, -1.0);
            let hi = Vec3::new(x + 1.0, 2.0, 1.0);
            let first = vertices.len() as u32;
            let (v, t) = m2_assets::physics::Geometry::Box {
                half_extents: [1.0, 1.0, 1.0],
            }
            .triangles(0.0);
            vertices.extend(v.iter().map(|&p| (lo + hi) * 0.5 + Vec3::from(p)));
            let from = triangles.len() as u32;
            triangles.extend(t.iter().map(|t| t.map(|i| first + i)));
            runs.push(ShapeRun {
                flags,
                kind: 3,
                triangles: from..triangles.len() as u32,
            });
        }
        let mut shape = CollisionShape::cuboid(Vec3::ONE);
        shape.source = Some(Arc::new(ShapeSource {
            vertices,
            triangles,
            runs,
        }));
        shape
    }

    // Quality levels read a prop's model again and again as she comes and
    // goes, each time as a new model. The splits made for the old ones go
    // with them.
    #[test]
    fn a_model_read_again_leaves_no_split_behind() {
        let mut p = Physics::new();
        let mut old = Vec::new();
        let mut bytes = Vec::new();
        for _ in 0..200 {
            let model = two_box_model();
            old.push(Arc::downgrade(model.source.as_ref().unwrap()));
            for (key, preset) in [(1, Preset::Prop), (2, Preset::LooseProp)] {
                p.remove_static(StaticKey::Entity(key));
                p.add_static_as(
                    StaticKey::Entity(key),
                    &model,
                    Vec3::ZERO,
                    Quat::IDENTITY,
                    preset,
                );
            }
            // This model's two, and at most the last one's.
            assert!(p.preset_shapes.0.len() <= 4, "{}", p.preset_shapes.0.len());
            let held = p.memory(&mut Seen::default());
            bytes.push(held.iter().map(|h| h.bytes).sum::<u64>());
        }
        let held = old.iter().filter(|w| w.strong_count() > 0).count();
        assert!(held <= 1, "{held} old models' collision still held");
        // What it all takes is level from the second reading on.
        assert!(bytes[0] > 0);
        assert!(bytes[1..].iter().all(|&b| b == bytes[1]), "{bytes:?}");
        assert_eq!(p.static_count(), 2);
    }

    #[test]
    fn the_memory_log_has_loose_pieces_bytes_while_they_lie() {
        let mut p = Physics::new();
        let held = |p: &Physics, name: &str| {
            let all = p.memory(&mut Seen::default());
            let h = all.into_iter().find(|h| h.name == name).unwrap();
            (h.count, h.bytes)
        };
        assert_eq!(held(&p, "loose pieces"), (0, 0));
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 30.0);
        let mut ids = Vec::new();
        for i in 0..10 {
            let at = Mat4::from_translation(Vec3::new(i as f32 * 5.0, 1.0, 0.0));
            ids.push(p.add_debris(&piece, at, Vec3::ZERO, Vec3::ZERO));
        }
        let (n, ten) = held(&p, "loose pieces");
        assert_eq!(n, 10);
        assert!(ten >= 10 * size_of::<r::RigidBody>() as u64);
        // Each is counted for its owner, not again among the others.
        assert_eq!(held(&p, "other bodies").0, p.world.bodies.len() - 10);
        for id in ids {
            p.remove_debris(id);
        }
        let (n, none) = held(&p, "loose pieces");
        assert!(n == 0 && none < 1000, "{none}");
    }

    // While its model is held the split is made once and shared, and is the
    // one the preset makes.
    #[test]
    fn a_models_split_is_made_once_while_it_is_held() {
        let model = two_box_model();
        let mut made = PresetShapes::default();
        let first = made.of(&model, Preset::Prop).unwrap();
        for _ in 0..3 {
            // Others come and go meanwhile.
            made.of(&two_box_model(), Preset::Prop).unwrap();
        }
        let again = made.of(&model, Preset::Prop).unwrap();
        assert!(Arc::ptr_eq(&first.shape.0, &again.shape.0));
        let source = model.source.as_ref().unwrap();
        assert!(Arc::ptr_eq(again.source.as_ref().unwrap(), source));
        let fresh = model.as_preset(Preset::Prop).unwrap();
        assert_eq!(again.triangles, fresh.triangles);
        assert_eq!(again.bounds(), fresh.bounds());
        assert_eq!(again.ghost.is_some(), fresh.ghost.is_some());
        assert_eq!(again.surfaces, fresh.surfaces);
        assert_eq!(again.off_ragdoll, fresh.off_ragdoll);
        // No source, no split: the shape stands as it is.
        assert!(
            made.of(&CollisionShape::cuboid(Vec3::ONE), Preset::Prop)
                .is_none()
        );
    }

    // A loose prop's solid shapes are on layer 18 (0x82155328, 0x8218EBF8),
    // which no path search sees; a fixed prop's are on 13, which it does.
    // Its AI-only box (layer 14) is seen either way and no vehicle meets it.
    #[test]
    fn a_loose_props_solid_shapes_are_in_no_paths_way() {
        let model = two_box_model();
        for (preset, solid_seen) in [(Preset::Prop, true), (Preset::LooseProp, false)] {
            let mut p = Physics::new();
            p.add_static_as(
                StaticKey::Entity(1),
                &model,
                Vec3::ZERO,
                Quat::IDENTITY,
                preset,
            );
            p.step(DT);
            let sweep = |x: f32| {
                p.sweep_obstacle(
                    Vec3::new(x, 1.0, -5.0),
                    Vec3::new(x, 1.0, 5.0),
                    Vec3::new(0.2, 0.2, 0.05),
                    None,
                )
                .is_some()
            };
            assert_eq!(sweep(0.0), solid_seen, "{preset:?} solid box");
            assert!(sweep(10.0), "{preset:?} AI box");
            // The solid box is solid; the AI box is a sensor.
            let ray = |x: f32| {
                let ray = r::Ray::new(vector(Vec3::new(x, 5.0, 0.0)), vector(Vec3::NEG_Y));
                p.world
                    .query_pipeline_with_filter(ground())
                    .cast_ray(&ray, 10.0, true)
                    .is_some()
            };
            assert!(ray(0.0), "{preset:?} stands on the solid box");
            assert!(!ray(10.0), "{preset:?} not on the AI box");
        }
    }

    // A bush: a trunk 0.4 m across and leaves 4 m across round it, 12 m
    // ahead. A path sweep, an AI's sight line and the camera's clearance
    // meet the leaves (layer 19 in both masks; the camera's sees all); a shot's line, a wheel's look for the ground and the
    // car itself go through them.
    #[test]
    fn leaves_stand_in_paths_sight_lines_and_the_camera() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        let mut bush = CollisionShape::cuboid(Vec3::new(0.2, 1.5, 0.2));
        bush.leaves = Some(r::SharedShape::cuboid(2.0, 1.0, 2.0));
        p.add_static(
            StaticKey::Object(4),
            &bush,
            Vec3::new(3.0, 1.5, 12.0),
            Quat::IDENTITY,
        );
        p.step(DT);
        // Past the trunk, through the leaves.
        let (a, b) = (Vec3::new(4.5, 1.5, 0.0), Vec3::new(4.5, 1.5, 24.0));
        assert!(
            p.sweep_obstacle(a, b, Vec3::new(0.1, 0.1, 0.05), None)
                .is_some(),
            "a path sweep meets the leaves"
        );
        assert!(!p.sight_clear(a, b, None), "an AI doesn't see through them");
        assert!(p.line_clear(a, b, None), "a shot's line goes through them");
        // The chase camera's clearance meets them, at their near side.
        let at = p.strike_camera(a, b).expect("the camera meets the leaves");
        assert!((at.z - 10.0).abs() < 0.01, "{at}");
        let ray = r::Ray::new(vector(Vec3::new(4.5, 5.0, 12.0)), vector(Vec3::NEG_Y));
        let (_, toi) = p
            .world
            .query_pipeline_with_filter(ground())
            .cast_ray(&ray, 10.0, true)
            .expect("the floor");
        assert!(
            (toi - 5.0).abs() < 0.01,
            "a wheel stands on the floor, not the leaves: {toi}"
        );
        // A car drives through them.
        let id = p.add_vehicle(&car(), Vec3::new(4.5, 0.1, 0.0), 0.0);
        for _ in 0..360 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let z = p.vehicle_transform(id).unwrap().w_axis.z;
        assert!(z > 20.0, "drove through the leaves to {z}");
        // Gone with it.
        p.remove_static(StaticKey::Object(4));
        assert!(p.sight_clear(a, b, None));
    }

    // A car in a hedge keeps 1 - 0.003 of the velocity a step would leave
    // it with outside one (the 360's soft contact); out of the leaves,
    // all of it.
    #[test]
    fn a_cars_level_speed_is_its_origin_s_speed_across_the_ground() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        p.step(DT);
        let h = p.vehicles[id.0].as_ref().unwrap().controller.chassis;
        let b = p.world.bodies.get_mut(h).unwrap();
        // Backing up at 3 m/s and sliding sideways at 4 while rising at 9:
        // 5 m/s, no sign, nothing of the rise.
        b.set_linvel(r::Vector::new(4.0, 9.0, -3.0), true);
        b.set_angvel(r::Vector::ZERO, true);
        assert!((level_speed(b) - 5.0).abs() < 1e-4, "{}", level_speed(b));
    }

    #[test]
    fn the_engine_push_fades_over_the_last_tenth_of_max_speed() {
        let top = 100.0 / 3.6;
        assert_eq!(max_speed_fade(top, 0.85 * top), 1.0);
        assert_eq!(max_speed_fade(top, 0.9 * top), 1.0);
        assert!((max_speed_fade(top, 0.95 * top) - 0.5).abs() < 1e-4);
        assert_eq!(max_speed_fade(top, top), 0.0);
        assert_eq!(max_speed_fade(top, 1.2 * top), 0.0);
        assert!((max_speed_fade(top, -0.95 * top) - 0.5).abs() < 1e-4);
    }

    #[test]
    fn a_car_pushes_a_loose_body_as_if_it_weighed_half_its_mass() {
        // A 1,500 kg car closing at 6 m/s on an 80 kg crate: the solve that
        // stops the closing takes the crate as 40 kg.
        let (a, b, u) = (1.0 / 1500.0, 1.0 / 80.0, 6.0);
        let j = u / (a + b);
        let (to_car, other) = mass_changed(j, a, b, CAR_MASS_CHANGE);
        assert!((to_car + other - u).abs() < 1e-4, "{to_car} + {other}");
        let half = 1.0 / 40.0;
        assert!((other - u * half / (a + half)).abs() < 1e-4, "{other}");
        // Without the change the crate would take u b / (a + b).
        assert!(other > u * b / (a + b));

        // And in a step: a car rolled into a crate knocks it faster than
        // the same knock without the mass changer.
        let run = |k: f32| {
            let mut p = Physics::new();
            p.car_mass_change = k;
            floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
            let piece = LoosePiece {
                heart: None,
                node: None,
                shape: r::SharedShape::cuboid(0.5, 0.5, 0.5),
                mass: 80.0,
                material: BodyMaterial::DEBRIS,
                from_model: Mat4::IDENTITY,
            };
            let d = p.add_prop_body(
                &piece,
                Mat4::from_translation(Vec3::new(0.0, 0.5, 4.0)),
                false,
            );
            let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
            for _ in 0..30 {
                p.step(DT);
            }
            p.set_vehicle_velocity(id, Vec3::new(0.0, 0.0, 6.0));
            let mut top = 0.0f32;
            for _ in 0..60 {
                p.step(DT);
                top = top.max(p.debris_velocity(d).map_or(0.0, |v| v.0.z));
            }
            top
        };
        let (plain, changed) = (run(1.0), run(CAR_MASS_CHANGE));
        eprintln!("crate top speed: {plain} without, {changed} with");
        assert!(plain > 3.0, "the crate was knocked: {plain}");
        assert!(changed > plain + 0.05, "{changed} vs {plain}");
    }

    #[test]
    fn a_car_in_leaves_keeps_all_but_the_soft_share_of_its_speed() {
        let run = |leaves: bool| {
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
            if leaves {
                // Its trunk (2 cm) well over the car, its leaves down to
                // the ground round it.
                let mut hedge = CollisionShape::cuboid(Vec3::splat(0.01));
                hedge.leaves = Some(r::SharedShape::cuboid(20.0, 6.0, 20.0));
                p.add_static(
                    StaticKey::Object(4),
                    &hedge,
                    Vec3::new(0.0, 5.0, 0.0),
                    Quat::IDENTITY,
                );
            }
            let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
            for _ in 0..60 {
                p.step(DT);
            }
            p.set_vehicle_velocity(id, Vec3::new(0.0, 0.0, 10.0));
            p.step(DT);
            p.vehicle_velocity(id)
        };
        let (free, soft) = (run(false), run(true));
        let want = free * (1.0 - SOFT_KEEP);
        assert!(
            (soft - want).length() < 1e-3,
            "{soft} vs {want} (free {free})"
        );
        assert!(soft.z < free.z, "{soft} vs {free}");
    }
    // CarAttack's line to her (0x82166958, the path mask) passes a loose
    // prop's solid shape (layer 18) and stops at leaves (19); a soldier's
    // line of fire (0x822C95D8, the sight mask) stops at both.
    #[test]
    fn ai_lines_see_loose_props_and_leaves_by_their_masks() {
        let mut p = Physics::new();
        let model = two_box_model();
        p.add_static_as(
            StaticKey::Entity(1),
            &model,
            Vec3::ZERO,
            Quat::IDENTITY,
            Preset::LooseProp,
        );
        let mut bush = CollisionShape::cuboid(Vec3::new(0.05, 0.05, 0.05));
        bush.leaves = Some(r::SharedShape::cuboid(1.0, 1.0, 1.0));
        p.add_static(
            StaticKey::Object(2),
            &bush,
            Vec3::new(20.0, 5.0, 0.0),
            Quat::IDENTITY,
        );
        p.step(DT);
        let across = |x: f32, y: f32| (Vec3::new(x, y, -5.0), Vec3::new(x, y, 5.0));
        let (a, b) = across(0.0, 1.0);
        assert!(
            p.path_line_clear(a, b, None),
            "a loose prop is in no CarAttack line's way"
        );
        assert!(
            p.cast_ray_sight_keyed(a, b - a, 10.0).is_some(),
            "a soldier's line meets it"
        );
        let (a, b) = across(20.5, 5.0);
        assert!(
            !p.path_line_clear(a, b, None),
            "leaves stop CarAttack's line"
        );
        assert!(
            p.cast_ray_sight_keyed(a, b - a, 10.0).is_some(),
            "and a soldier's"
        );
        assert!(p.cast_ray_keyed(a, b - a, 10.0).is_none(), "but not a shot");
    }

    // A mind's sight ray (0x822E8DF8, mask 0xA008651A) goes through a chain
    // fence and a loose prop's solid shape (layers 6 and 18) and stops at a
    // wall, at leaves (19), and at the part of a model that is in its mask,
    // whichever stands first. A gunner's line is as it was: it meets the
    // fence.
    #[test]
    fn a_minds_sight_passes_a_chain_fence_and_not_what_is_behind_it() {
        let (a, b) = (Vec3::new(0.0, 1.0, -5.0), Vec3::new(0.0, 1.0, 5.0));
        let wall = CollisionShape::cuboid(Vec3::new(5.0, 2.0, 0.25));
        let mut fence = wall.clone();
        fence.path = PathSolid::Nothing;
        let mut p = Physics::new();
        p.add_static(StaticKey::Object(1), &fence, Vec3::ZERO, Quat::IDENTITY);
        p.step(0.01);
        assert!(p.mind_sight_hit(a, b).is_none(), "through the fence");
        assert!(!p.sight_clear(a, b, None), "a gunner's line meets it");

        // A wall behind the fence.
        let behind = StaticKey::Object(2);
        p.add_static(behind, &wall, Vec3::Z * 3.0, Quat::IDENTITY);
        p.step(0.01);
        let (t, key) = p.mind_sight_hit(a, b).expect("the wall behind it");
        assert_eq!(key, Some(behind));
        assert!((t - 7.75).abs() < 0.01, "{t}");
        p.remove_static(behind);

        // A fence with a solid post at its far end: seen past beside the
        // post, not through it.
        let mut part = wall.clone();
        part.path = PathSolid::Part(r::SharedShape::cuboid(1.0, 2.0, 0.25));
        p.add_static(StaticKey::Object(1), &part, Vec3::ZERO, Quat::IDENTITY);
        p.step(0.01);
        assert!(p.mind_sight_hit(a, b).is_some(), "the post");
        let aside = Vec3::X * 3.0;
        assert!(p.mind_sight_hit(a + aside, b + aside).is_none());

        // A loose prop, then leaves.
        let mut p = Physics::new();
        let model = two_box_model();
        let key = StaticKey::Entity(1);
        p.add_static_as(key, &model, Vec3::ZERO, Quat::IDENTITY, Preset::LooseProp);
        p.step(DT);
        assert!(p.mind_sight_hit(a, b).is_none(), "a loose prop");
        p.add_static_as(key, &model, Vec3::ZERO, Quat::IDENTITY, Preset::Prop);
        p.step(DT);
        assert!(p.mind_sight_hit(a, b).is_some(), "a fixed one");
        let mut p = Physics::new();
        let mut bush = CollisionShape::cuboid(Vec3::splat(0.05));
        bush.leaves = Some(r::SharedShape::cuboid(1.0, 1.0, 1.0));
        p.add_static(key, &bush, Vec3::new(0.5, 1.0, 0.0), Quat::IDENTITY);
        p.step(DT);
        assert!(p.mind_sight_hit(a, b).is_some(), "leaves");
    }

    // A broken fence's planks stay its entity's bodies on the 360: a path
    // sweep meeting one plank sizes it up by the box round both, in the
    // fence's frame; a lone piece by its own.
    #[test]
    fn a_broken_models_pieces_share_its_path_box() {
        let mut p = Physics::new();
        let plank = LoosePiece {
            heart: None,
            node: None,
            shape: r::SharedShape::cuboid(2.0, 0.5, 0.2),
            mass: 20.0,
            material: BodyMaterial::DEBRIS,
            from_model: Mat4::IDENTITY,
        };
        let fence = Mat4::from_translation(Vec3::new(0.0, 0.0, 10.0));
        let a = p.add_debris(
            &plank,
            fence * Mat4::from_translation(Vec3::new(-3.0, 0.5, 0.0)),
            Vec3::ZERO,
            Vec3::ZERO,
        );
        let b = p.add_debris(
            &plank,
            fence * Mat4::from_translation(Vec3::new(4.0, 0.5, 0.0)),
            Vec3::ZERO,
            Vec3::ZERO,
        );
        p.add_debris(
            &plank,
            Mat4::from_translation(Vec3::new(30.0, 0.5, 10.0)),
            Vec3::ZERO,
            Vec3::ZERO,
        );
        p.group_debris(&[a, b], fence);
        p.step(DT);
        let sweep = |p: &Physics, x: f32| {
            p.sweep_obstacle(
                Vec3::new(x, 0.5, 0.0),
                Vec3::new(x, 0.5, 20.0),
                Vec3::new(0.1, 0.1, 0.05),
                None,
            )
        };
        let o = sweep(&p, -3.0).expect("meets the first plank");
        assert!(
            (o.min.x + 5.0).abs() < 0.1 && (o.max.x - 6.0).abs() < 0.1,
            "{} .. {}",
            o.min,
            o.max
        );
        assert!((o.pose.0 - Vec3::new(0.0, 0.0, 10.0)).length() < 1e-3);
        let o = sweep(&p, 30.0).expect("meets the lone piece");
        assert!(
            (o.max.x - o.min.x - 4.0).abs() < 0.1,
            "{} .. {}",
            o.min,
            o.max
        );
        // Gone with its pieces.
        p.remove_debris(a);
        p.remove_debris(b);
        assert!(p.debris_groups.is_empty());
    }

    // 0x824CD1A0 / 0x8216C428: one object's pieces share a system group
    // and never meet; a piece of another object lands on them (the loose
    // props' layer 18 meets itself).
    #[test]
    fn loose_pieces_meet_other_objects_pieces_not_their_own() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        let crate_ = LoosePiece {
            heart: None,
            node: None,
            shape: r::SharedShape::cuboid(0.5, 0.5, 0.5),
            mass: 20.0,
            material: BodyMaterial::DEBRIS,
            from_model: Mat4::IDENTITY,
        };
        let at = |x: f32, y: f32| Mat4::from_translation(Vec3::new(x, y, 0.0));
        // Two halves of one broken crate, overlapping by half.
        let a = p.add_debris(&crate_, at(0.0, 0.5), Vec3::ZERO, Vec3::ZERO);
        let b = p.add_debris(&crate_, at(0.5, 0.5), Vec3::ZERO, Vec3::ZERO);
        p.group_debris(&[a, b], at(0.0, 0.0));
        // Another crate's piece dropped onto a third, lone, piece.
        let under = p.add_debris(&crate_, at(10.0, 0.5), Vec3::ZERO, Vec3::ZERO);
        let over = p.add_debris(&crate_, at(10.0, 2.0), Vec3::ZERO, Vec3::ZERO);
        for _ in 0..120 {
            p.step(DT);
        }
        let x = |d| p.debris_place(d).unwrap().w_axis;
        assert!(x(a).x.abs() < 0.05, "not pushed apart: {}", x(a));
        assert!((x(b).x - 0.5).abs() < 0.05, "not pushed apart: {}", x(b));
        assert!((x(under).y - 0.5).abs() < 0.05, "{}", x(under));
        assert!(x(over).y > 1.4, "rests on the other piece: {}", x(over));
    }

    // 0x82163308 -> 0x821620F0: a real body meets a fake prop as at most a
    // fiftieth of its own mass, so it falls on through one a third of its
    // weight as fast as one that met nothing; through a real prop that
    // heavy it loses a quarter of its speed.
    // 0x82186498: every body of a fake prop slides at 1.0, whatever its
    // `PHY2` record said (0.3 on PirCon002's jugs, read 1.0 in Xenia); a
    // real one keeps its record's.
    #[test]
    fn a_fake_props_bodies_slide_at_its_friction() {
        let mut p = Physics::new();
        let mut piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.15), 2.0);
        piece.material.friction = 0.3;
        let friction = |p: &Physics, d: DebrisId| {
            let h = p.debris[d.0].unwrap();
            p.world.bodies[h]
                .colliders()
                .iter()
                .map(|&c| p.world.colliders[c].friction())
                .collect::<Vec<_>>()
        };
        let jug = p.add_cargo(&piece, Mat4::IDENTITY);
        let real = p.add_cargo(&piece, Mat4::from_translation(Vec3::X * 2.0));
        assert_eq!(friction(&p, jug), vec![0.3]);
        p.set_cargo_fake(jug);
        assert_eq!(friction(&p, jug), vec![FAKE_PROP_FRICTION]);
        assert_eq!(friction(&p, real), vec![0.3]);
    }

    #[test]
    fn a_fake_prop_gives_way_to_a_real_body() {
        let run = |fake: bool| {
            let mut p = Physics::new();
            let block = |kg| LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), kg);
            let at = |x: f32, y: f32| Mat4::from_translation(Vec3::new(x, y, 0.0));
            let real = p.add_prop_body(&block(1500.0), at(0.0, 52.0), false);
            // Floating where it is (no pull) until the real one lands on it.
            let prop = p.add_prop_body(&block(500.0), at(0.0, 50.0), false);
            p.set_debris_gravity(prop, 0.0);
            if fake {
                p.set_debris_fake(prop);
            }
            let free = p.add_prop_body(&block(1500.0), at(20.0, 52.0), false);
            for _ in 0..60 {
                p.step(DT);
            }
            let vy = |d| p.debris_velocity(d).unwrap().0.y;
            vy(real) / vy(free)
        };
        let kept = run(false);
        assert!(kept < 0.9, "a real prop takes its share: {kept}");
        let kept = run(true);
        assert!(kept > 0.98, "a fake one is felt as nothing much: {kept}");
    }

    /// A 1500 kg body sent at `speed` into a floating prop of `kg`: the
    /// speeds of the prop and of the body half a second on, and how far
    /// the prop is past the body's leading face (under 0: gone through).
    fn knock(kg: f32, speed: f32, fake: bool) -> (f32, f32, f32) {
        let mut p = Physics::new();
        let block = |kg, half| LoosePiece::block(None, Vec3::ZERO, Vec3::splat(half), kg);
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 50.0, 0.0));
        let real = p.add_debris(&block(1500.0, 1.0), at(-2.0), Vec3::X * speed, Vec3::ZERO);
        let prop = p.add_prop_body(&block(kg, 0.3), at(0.0), false);
        p.set_debris_gravity(real, 0.0);
        p.set_debris_gravity(prop, 0.0);
        if fake {
            p.set_debris_fake(prop);
        }
        for _ in 0..((0.5 + 0.7 / speed) / DT) as usize {
            p.step(DT);
        }
        let x = |d| p.debris_place(d).unwrap().w_axis.x;
        let v = |d| p.debris_velocity(d).unwrap().0.x;
        (v(prop), v(real), x(prop) - x(real) - 1.0)
    }

    // 0x821620F0: a 20 kg fake prop is under a fiftieth of 1500 kg, so it
    // is knocked away as a real one is. Under Rapier's dominance the body
    // went through it and left it standing.
    #[test]
    fn a_moving_body_knocks_a_light_fake_prop_away() {
        for speed in [5.0, 10.0, 20.0] {
            let (prop, body, ahead) = knock(20.0, speed, true);
            assert!(prop > 0.95 * speed, "{speed}: prop at {prop}");
            assert!(body > 0.97 * speed, "{speed}: body at {body}");
            assert!(ahead > 0.0, "{speed}: prop {ahead} m ahead");
        }
    }

    // A heavy one takes nearly all of the push: the body feels 500 kg as
    // 30, a fiftieth of its own mass, and keeps 50/51 of its speed, where
    // a real prop costs it a quarter.
    #[test]
    fn a_moving_body_feels_a_heavy_fake_prop_as_a_fiftieth_of_itself() {
        for speed in [5.0, 10.0, 20.0] {
            let (prop, body, ahead) = knock(500.0, speed, true);
            assert!((body / speed - 50.0 / 51.0).abs() < 0.01, "{speed}: {body}");
            assert!(
                prop > 0.95 * speed && ahead > 0.0,
                "{speed}: {prop}, {ahead}"
            );
            let (_, body, _) = knock(500.0, speed, false);
            assert!((body / speed - 0.75).abs() < 0.02, "{speed}: real, {body}");
        }
    }

    // A real body standing on a heavy fake prop on the floor: the prop
    // holds it up, still, as a real one does.
    #[test]
    fn a_fake_prop_holds_up_what_stands_on_it() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 100.0);
        let block = |kg| LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), kg);
        let at = |y: f32| Mat4::from_translation(Vec3::new(0.0, y, 0.0));
        let prop = p.add_prop_body(&block(200.0), at(0.5), false);
        p.set_debris_fake(prop);
        let real = p.add_prop_body(&block(1500.0), at(1.6), false);
        for k in 0..300 {
            p.step(DT);
            let v = p.debris_velocity(real).unwrap().0.length();
            assert!(k < 60 || v < 0.05, "{v} m/s after {k} steps");
        }
        let y = |d| p.debris_place(d).unwrap().w_axis.y;
        assert!((y(prop) - 0.5).abs() < 0.03, "{}", y(prop));
        assert!((y(real) - 1.5).abs() < 0.05, "{}", y(real));
    }

    // The same push in a car's way: a 520 kg table (the `_global_tablea`'s
    // size) goes ahead of it, and never gives it speed. Correcting the
    // speeds after Rapier's solve did: wedged on the table, the car was at
    // 137 m/s in half a second.
    #[test]
    fn a_car_driven_into_a_heavy_fake_prop_gains_no_speed() {
        for (extent, kg) in [((2.53, 0.89, 1.41), 520.0), ((2.89, 1.2, 1.41), 252.0)] {
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
            let half = Vec3::new(extent.0, extent.1, extent.2) * 0.5;
            let prop = p.add_prop_body(
                &LoosePiece::block(None, Vec3::ZERO, half, kg),
                Mat4::from_translation(Vec3::Y * (half.y + 0.01)),
                true,
            );
            p.set_debris_fake(prop);
            let own = p
                .world
                .bodies
                .get(p.debris[prop.0].unwrap())
                .unwrap()
                .mass();
            let car = p.add_vehicle(&car(), Vec3::new(0.0, 0.5, -15.0), 0.0);
            for _ in 0..360 {
                let throttle = f32::from(p.vehicle_speed(car) < 12.0);
                p.drive(
                    car,
                    VehicleControls {
                        throttle,
                        ..Default::default()
                    },
                );
                p.step(DT);
                let v = p.vehicle_speed(car);
                assert!(v < 13.0, "{kg} kg: the car at {v}");
                // Its own mass outside the step.
                let m = p
                    .world
                    .bodies
                    .get(p.debris[prop.0].unwrap())
                    .unwrap()
                    .mass();
                assert!((m - own).abs() < 0.01, "{m} of {own}");
            }
            let z = p.debris_place(prop).unwrap().w_axis.z;
            assert!(z > 1.0, "{kg} kg: knocked on, {z}");
        }
    }

    // 0x82176F38: a person's proxy pushes moving bodies up to its
    // `CharacterStrength` (2500 N by default): a light box goes along
    // with her, a heavy crate doesn't budge, and with no strength
    // nothing moves.
    #[test]
    fn a_person_pushes_a_light_prop_and_not_a_heavy_one() {
        let run = |kg: f32, strength: f32| {
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 100.0);
            let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.4), kg);
            let prop = p.add_prop_body(
                &piece,
                Mat4::from_translation(Vec3::new(1.5, 0.4, 0.0)),
                false,
            );
            for _ in 0..30 {
                p.step(DT);
            }
            let start = p.debris_place(prop).unwrap().w_axis;
            let mut c = Character {
                strength,
                ..Character::new(Vec3::new(0.0, 0.0, 0.0))
            };
            for _ in 0..120 {
                p.move_character(&mut c, Vec3::X * 2.0, None, DT);
                p.step(DT);
            }
            p.debris_place(prop).unwrap().w_axis.x - start.x
        };
        let light = run(20.0, CHARACTER_STRENGTH);
        assert!(light > 1.5, "a 20 kg box goes with her: {light}");
        let heavy = run(5000.0, CHARACTER_STRENGTH);
        assert!(heavy < 0.05, "5 t doesn't budge under 2500 N: {heavy}");
        let none = run(20.0, 0.0);
        assert!(none < 0.05, "no strength, no push: {none}");
    }

    // 0x82178AD8 (through `run_over::Touch`): walking at 2 m/s into a
    // still 20 kg box, her side has the more energy, so the event is
    // 0.5 x sqrt(100) x 2^2 = 20 at the first contact. Pushing on posts
    // again only while the closing speed keeps it over 1, not every step.
    #[test]
    fn a_person_bumping_a_prop_posts_the_proxy_s_event() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 100.0);
        let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.4), 20.0);
        let prop = p.add_prop_body(
            &piece,
            Mat4::from_translation(Vec3::new(1.5, 0.4, 0.0)),
            false,
        );
        for _ in 0..30 {
            p.step(DT);
        }
        let mut c = Character::new(Vec3::ZERO);
        let mut bumps = Vec::new();
        for _ in 0..120 {
            p.move_character(&mut c, Vec3::X * 2.0, None, DT);
            p.step(DT);
            bumps.extend(p.take_person_bumps());
        }
        assert!(!bumps.is_empty() && bumps.len() < 40, "{bumps:?}");
        assert!(bumps.iter().all(|b| b.debris == prop));
        assert!((bumps[0].event.size - 20.0).abs() < 3.0, "{bumps:?}");
        assert!((bumps[0].event.closing - 2.0).abs() < 0.3, "{bumps:?}");
        assert!(bumps[0].body_speed < 0.5, "{bumps:?}");
        assert!(bumps.iter().all(|b| b.event.size > crate::run_over::POSTED));
    }
    #[test]
    fn a_person_s_weight_presses_on_the_body_under_her() {
        let run = |mass: f32| {
            let mut p = Physics::new();
            let piece = LoosePiece::block(None, Vec3::ZERO, Vec3::new(1.0, 0.1, 1.0), 200.0);
            let deck = p.add_prop_body(&piece, Mat4::from_translation(Vec3::Y * 5.0), false);
            p.set_debris_gravity(deck, 0.0);
            p.step(DT);
            let mut c = Character {
                mass,
                ..Character::new(Vec3::new(0.0, 5.12, 0.0))
            };
            for _ in 0..20 {
                p.move_character(&mut c, Vec3::ZERO, None, DT);
                p.step(DT);
            }
            p.debris_velocity(deck).unwrap().0.y
        };
        let none = run(0.0);
        assert!(none.abs() < 0.05, "no weight, no sinking: {none}");
        let weighed = run(100.0);
        assert!(weighed < -0.5, "100 kg on 200 kg sinks it: {weighed}");
    }

    /// Where someone standing 0.3 m off the middle of a car's way ends,
    /// the car having come at them at `speed` for `seconds`: ahead of its
    /// nose (positive) or not. `shoved`: with
    /// [`Physics::shove_by_vehicles`].
    fn driven_at(speed: f32, seconds: f32, shoved: bool) -> (f32, Character) {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        p.step(DT);
        let mut who = Character::new(Vec3::new(0.3, 0.02, 3.5));
        for _ in 0..(seconds / DT) as usize {
            p.set_vehicle_velocity(id, Vec3::Z * speed);
            p.step(DT);
            p.move_character(&mut who, Vec3::ZERO, None, DT);
            if shoved {
                p.shove_by_vehicles(&mut who, DT);
            }
        }
        let nose = p.vehicle_transform(id).unwrap().w_axis.z + 2.2;
        (who.position.z - nose, who)
    }

    // A person's proxy meets a vehicle's hull at any speed (layer 21
    // against 8 and 9): it takes them along, it doesn't go through them.
    #[test]
    fn a_car_takes_someone_along_and_never_goes_through_them() {
        for speed in [1.0, 2.0, 5.0] {
            let seconds = 6.0 / speed;
            let (ahead, who) = driven_at(speed, seconds, true);
            assert!(ahead > 0.0, "{speed} m/s: {ahead} ahead of its nose");
            assert!(
                who.position.y < 0.3,
                "{speed} m/s: lifted to {}",
                who.position.y
            );
            let (through, _) = driven_at(speed, seconds, false);
            assert!(
                through < -1.0,
                "{speed} m/s: this test shows nothing: {through}"
            );
        }
    }

    // One already inside a car standing still is put out of it at the
    // proxy's recovery speed, and one beside it or on its roof is left be.
    #[test]
    fn someone_inside_a_parked_car_is_put_out_of_it() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        p.hold_vehicle(id, true);
        for _ in 0..30 {
            p.step(DT);
        }
        let mut who = Character::new(Vec3::new(0.7, 0.02, 0.0));
        let first = p.shove_by_vehicles(&mut who, DT).expect("inside it");
        assert!((first.length() - 1.0).abs() < 0.05, "{first}");
        for _ in 0..120 {
            p.shove_by_vehicles(&mut who, DT);
        }
        assert!(who.position.x > 1.0 + who.radius - 0.02, "{}", who.position);
        for at in [Vec3::new(2.0, 0.02, 0.0), Vec3::new(0.0, 3.0, 0.0)] {
            let mut who = Character::new(at);
            assert_eq!(p.shove_by_vehicles(&mut who, DT), None);
        }
    }

    // Those aboard a boat stand among its shapes as it moves: it pushes
    // nobody, where a car of the same shape does.
    #[test]
    fn a_boat_pushes_nobody() {
        for boat in [false, true] {
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
            let mut spec = car();
            if boat {
                spec.kind = "boat".into();
            }
            assert_eq!(spec.is_boat(), boat);
            let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
            p.step(DT);
            p.set_vehicle_velocity(id, Vec3::X * 3.0);
            let mut who = Character::new(Vec3::new(0.7, 0.02, 0.0));
            assert_eq!(p.shove_by_vehicles(&mut who, DT).is_none(), boat);
        }
    }

    // One killed in a seat goes limp inside the hull's shapes, and a limp
    // body meets a vehicle's (layer 20 against 8, 9 and 11): it is pressed
    // out of the hull and comes to rest on something, neither flung off nor
    // left inside, the vehicle standing or driving on.
    #[test]
    fn a_body_gone_limp_in_a_seat_comes_out_of_the_hull() {
        for speed in [0.0, 8.0] {
            let mut p = Physics::new();
            floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
            let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
            p.step(DT);
            // Sat up through its roof, hips 0.5 m under it.
            let sat: Vec<Mat4> = (0..6)
                .map(|i| Mat4::from_translation(Vec3::new(0.3, 1.0 + 0.2 * i as f32, 0.0)))
                .collect();
            let parents: Vec<Option<usize>> = (0..6usize).map(|i| i.checked_sub(1)).collect();
            let doll = p.add_ragdoll(&parents, &sat, Vec3::Z * speed);
            let (mut fastest, mut highest) = (0.0f32, 0.0f32);
            for _ in 0..600 {
                p.set_vehicle_velocity(id, Vec3::Z * speed);
                p.step(DT);
                fastest = fastest.max(p.ragdoll_speed(doll).unwrap());
                highest = highest.max(p.ragdoll_root(doll).unwrap().0.y);
            }
            let place = p.vehicle_transform(id).unwrap().inverse();
            let (lo, hi) = car().hull;
            for m in p.ragdoll_nodes(doll).unwrap() {
                let l = place.transform_point3(m.w_axis.truncate());
                let deep = (l - lo).min(hi - l).min_element();
                assert!(deep < 0.05, "{speed} m/s: {l} is {deep} inside");
            }
            assert!(fastest < speed + 8.0, "{speed} m/s: flung at {fastest}");
            assert!(highest < 3.5, "{speed} m/s: thrown to {highest}");
        }
    }

    #[test]
    fn a_car_knocks_a_loose_pole_over_and_ploughs_on() {
        let mut p = Physics::new();
        floor(&mut p, 1, 0.0, 0.0, 0.0, 200.0);
        // A 6 m pole, 150 kg, standing 12 m ahead of the car.
        let piece = LoosePiece {
            heart: None,
            node: None,
            shape: r::SharedShape::compound(vec![(
                pose(Vec3::Y * 3.0, Quat::IDENTITY),
                r::SharedShape::cuboid(0.1, 3.0, 0.1),
            )]),
            mass: 150.0,
            material: BodyMaterial::DEBRIS,
            from_model: Mat4::IDENTITY,
        };
        let pole = CollisionShape {
            shape: r::SharedShape::compound(vec![(
                pose(Vec3::Y * 3.0, Quat::IDENTITY),
                r::SharedShape::cuboid(0.1, 3.0, 0.1),
            )]),
            triangles: 12,
            stand_in: false,
            loose: None,
            whole: None,
            material: None,
            surfaces: Arc::new([]),
            path: PathSolid::All,
            ghost: None,
            off_ragdoll: Arc::new([]),
            entity_box: None,
            source: None,
            leaves: None,
        };
        let base = Vec3::new(0.0, 0.0, 12.0);
        p.add_static(StaticKey::Object(7), &pole, base, Quat::IDENTITY);
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let mut hit = None;
        for _ in 0..360 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
            if p.vehicle_statics(id).contains(&StaticKey::Object(7)) {
                hit = Some(p.vehicle_velocity_before(id));
                break;
            }
        }
        let before = hit.expect("ran into the pole");
        assert!(before.z > 4.0, "hit it at {before}");
        assert!(p.vehicle_pulling(id));
        // Knocked loose: it goes, its piece flies, the car goes on.
        p.remove_static(StaticKey::Object(7));
        let share = 1400.0 / (1400.0 + piece.mass);
        let d = p.add_debris(
            &piece,
            Mat4::from_translation(base),
            before * share * 1.1 + Vec3::Y,
            Vec3::X * before.z * 0.3,
        );
        p.set_vehicle_velocity(id, before * share);
        for _ in 0..180 {
            p.drive(
                id,
                VehicleControls {
                    throttle: 1.0,
                    ..Default::default()
                },
            );
            p.step(DT);
        }
        let car_at = p.vehicle_transform(id).unwrap().w_axis.truncate();
        assert!(car_at.z > base.z + 5.0, "the car ploughed on to {car_at}");
        let fallen = p.debris_place(d).unwrap();
        let up = fallen.transform_vector3(Vec3::Y);
        assert!(up.y < 0.5, "the pole fell over: up {up}");
        let middle = fallen.transform_point3(Vec3::Y * 3.0);
        assert!(
            middle.y < 1.0 && middle.y > -0.2,
            "lies on the ground: {middle}"
        );
        p.remove_debris(d);
        assert!(p.debris_place(d).is_none());
    }

    #[test]
    fn a_piece_too_small_for_a_body_falls_through_without_turning() {
        let mut p = ready();
        p.step(DT);
        let chip = |half: f32| LoosePiece {
            heart: None,
            node: Some(3),
            shape: r::SharedShape::cuboid(half, 0.05, 0.05),
            mass: 2.0,
            material: BodyMaterial::DEBRIS,
            from_model: Mat4::IDENTITY,
        };
        // 0.24 m long: no body; 0.26 m: one.
        assert!(chip(0.12).is_small());
        assert!(!chip(0.13).is_small());
        // Thrown by a blast: no matter, it drops where it broke off.
        let thrown = p.add_rubble(
            &chip(0.12),
            Mat4::from_translation(Vec3::new(5.0, 2.0, 0.0)),
            Vec3::X * 7.0,
            Vec3::Y * 5.0,
            1,
            0.1,
        );
        // Started moving (a parent that moved): it keeps that across.
        let d = p.add_small_piece(&chip(0.12), Mat4::from_translation(Vec3::Y * 2.0), Vec3::X);
        let steps = 60;
        for _ in 0..steps {
            p.step(DT);
        }
        let t = steps as f32 * DT;
        let (velocity, spin) = p.debris_velocity(d).unwrap();
        // 9 m/s² down, nothing across, no turn, through the ground.
        assert!(
            (velocity.y + SMALL_PIECE_FALL * t).abs() < 0.05,
            "{velocity}"
        );
        assert!((velocity.x - 1.0).abs() < 1e-3, "{velocity}");
        assert_eq!(spin, Vec3::ZERO);
        let (dropped, _) = p.debris_velocity(thrown).unwrap();
        assert_eq!((dropped.x, dropped.z), (0.0, 0.0), "{dropped}");
        let at = p.debris_place(d).unwrap();
        assert!(at.w_axis.y < 0.0, "fell through the ground: {}", at.w_axis);
        assert_eq!(Quat::from_mat4(&at), Quat::IDENTITY);
    }

    #[test]
    fn rubble_lands_and_stops_her() {
        let mut p = ready();
        p.step(DT);
        // A slab 4 m long, 2 m high and 1 m thick, thrown up across her
        // way.
        let slab = LoosePiece {
            heart: None,
            node: Some(3),
            shape: r::SharedShape::compound(vec![(
                pose(Vec3::Y, Quat::IDENTITY),
                r::SharedShape::cuboid(2.0, 1.0, 0.5),
            )]),
            mass: 9600.0,
            material: BodyMaterial::DEBRIS,
            from_model: Mat4::IDENTITY,
        };
        assert_eq!(slab.centre(), Vec3::Y);
        assert!((slab.size() - 21.0f32.sqrt()).abs() < 1e-4);
        let d = p.add_rubble(
            &slab,
            Mat4::from_translation(Vec3::new(0.0, 2.0, 5.0)),
            Vec3::Y * 3.0,
            Vec3::X * 0.5,
            1,
            9.6,
        );
        for _ in 0..240 {
            p.step(DT);
        }
        let lies = p.debris_place(d).unwrap().transform_point3(Vec3::Y);
        assert!(lies.y > 0.3 && lies.y < 1.6, "on the ground: {lies}");
        // What holds it, and what stands where it lies.
        assert_eq!(p.debris_statics(d), [StaticKey::Cell(1)]);
        let around = (Vec3::splat(-3.0), Vec3::splat(3.0));
        let place = Mat4::from_translation(lies);
        assert_eq!(p.statics_in_box(place, around), [StaticKey::Cell(1)]);
        let above = Mat4::from_translation(lies + Vec3::Y * 10.0);
        assert!(p.statics_in_box(above, around).is_empty());
        // Rays meet it, as any loose piece: half a metre thick, so short
        // of its middle.
        let down = p.cast_ray(lies + Vec3::Y * 5.0, Vec3::NEG_Y, 20.0).unwrap();
        assert!((down.0 - 4.5).abs() < 0.05, "{down:?}");
        // She is stopped by it, as Mattias is by the pieces of the jungle
        // gate in the 360 game (issue #1545: running in from the beach he
        // stood against one, jumped it, and stood against the next).
        let mut c = Character::new(Vec3::ZERO);
        walk(&p, &mut c, Vec3::new(0.0, 0.0, 4.0), 3.0);
        assert!(
            c.position.z < lies.z,
            "went to {} past the slab at {lies}",
            c.position
        );
    }

    /// Light pieces of two break-ups pass through each other; a heavy one,
    /// or two of the same break-up, meet.
    #[test]
    fn light_rubble_of_two_parents_passes_through() {
        let apart = |a: u128, b: u128| filtered_apart(a, b);
        let light = crate::disposer::LIGHT_BELOW_TONNES * 0.5;
        let heavy = crate::disposer::LIGHT_BELOW_TONNES * 2.0;
        let body = |group: u128, parent: u32, tonnes: f32| {
            group | rubble_sub_system(parent, tonnes) << SUB_SYSTEM_SHIFT
        };
        assert!(apart(body(1, 7, light), body(2, 8, light)));
        assert!(!apart(body(1, 7, light), body(2, 7, light)));
        assert!(!apart(body(1, 7, light), body(2, 8, heavy)));
        assert!(!apart(body(1, 7, heavy), body(2, 8, heavy)));
        // One object's own bodies never meet, whatever it weighs.
        assert!(apart(body(3, 7, heavy), body(3, 7, heavy)));
        // Ids wrap at 30 and are never 0 for a light piece.
        assert_eq!(rubble_sub_system(30, light), 1);
        assert_eq!(rubble_sub_system(29, light), 30);
    }

    #[test]
    fn held_vehicles_stay_put_without_ground() {
        let mut p = ready();
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        for _ in 0..60 {
            p.step(DT);
        }
        let rest = p.vehicle_transform(id).unwrap().w_axis.truncate();
        p.hold_vehicle(id, true);
        assert!(p.vehicle_held(id));
        // The ground streams out from under it.
        p.remove_static(StaticKey::Cell(1));
        for _ in 0..120 {
            p.step(DT);
        }
        let held = p.vehicle_transform(id).unwrap().w_axis.truncate();
        assert!(held.distance(rest) < 1e-3, "{rest} -> {held}");
        // Back, and let go: it rests on it again.
        floor(&mut p, 1, 0.0, 0.0, 0.0, 50.0);
        p.step(DT);
        p.hold_vehicle(id, false);
        for _ in 0..60 {
            p.step(DT);
        }
        let now = p.vehicle_transform(id).unwrap().w_axis.truncate();
        assert!(now.distance(rest) < 0.1, "{rest} -> {now}");
    }

    #[test]
    fn wheels_stop_rolling_when_a_vehicle_stops_or_is_held() {
        let mut p = ready();
        p.step(DT);
        let id = p.add_vehicle(&car(), Vec3::new(0.0, 0.1, 0.0), 0.0);
        let go = |p: &mut Physics, controls: VehicleControls, steps: usize| {
            for _ in 0..steps {
                p.drive(id, controls);
                p.step(DT);
            }
        };
        go(
            &mut p,
            VehicleControls {
                throttle: 1.0,
                ..Default::default()
            },
            120,
        );
        assert!(p.vehicle_rolling(id) > 2.0, "{}", p.vehicle_rolling(id));
        // Held while moving: the controller's reading stays as it was,
        // the wheels don't turn.
        p.hold_vehicle(id, true);
        p.step(DT);
        assert_eq!(p.vehicle_speed(id), 0.0);
        assert_eq!(p.vehicle_rolling(id), 0.0);
        p.hold_vehicle(id, false);
        // Parked and settled: still.
        go(
            &mut p,
            VehicleControls {
                parked: true,
                ..Default::default()
            },
            300,
        );
        assert_eq!(p.vehicle_rolling(id), 0.0);
    }

    #[test]
    fn a_statics_height_is_its_own_boxs() {
        // However it stands: the box is in the shape's own space.
        let mut p = ready();
        let tower = CollisionShape::cuboid(Vec3::new(5.0, 30.0, 5.0));
        let (at, turned) = (Vec3::new(9.0, -34.0, 2.0), Quat::from_rotation_z(0.5));
        p.add_static(StaticKey::Entity(7), &tower, at, turned);
        let h = p.static_height(StaticKey::Entity(7)).unwrap();
        assert!((h - 60.0).abs() < 1e-3, "{h}");
        assert_eq!(p.static_height(StaticKey::Entity(8)), None);
    }

    #[test]
    fn statics_are_replaced_and_removed() {
        let mut p = ready();
        floor(&mut p, 1, 0.0, 0.0, 3.0, 5.0);
        assert_eq!(p.static_count(), 1);
        p.step(DT);
        let (d, n) = p
            .cast_ray(Vec3::new(0.0, 10.0, 0.0), -Vec3::Y, 100.0)
            .unwrap();
        assert!((d - 7.0).abs() < 1e-3);
        assert!(n.y > 0.99);
        p.remove_static(StaticKey::Cell(1));
        p.step(DT);
        assert!(
            p.cast_ray(Vec3::new(0.0, 10.0, 0.0), -Vec3::Y, 100.0)
                .is_none()
        );
    }

    // A chain-link fence (no shape in the path mask) is no obstacle to a
    // path search, though solid to a query; a model with some shapes in the
    // mask is met only at those.
    #[test]
    fn a_path_search_sees_only_what_stands_in_an_ais_way() {
        let sweep = |p: &Physics| {
            p.sweep_obstacle(
                Vec3::new(0.0, 1.0, -5.0),
                Vec3::new(0.0, 1.0, 5.0),
                Vec3::splat(0.5),
                None,
            )
        };
        let wall = CollisionShape::cuboid(Vec3::new(5.0, 2.0, 0.25));
        let mut p = Physics::new();
        p.add_static(StaticKey::Object(1), &wall, Vec3::ZERO, Quat::IDENTITY);
        p.step(0.01);
        assert!(sweep(&p).is_some());

        let mut fence = wall.clone();
        fence.path = PathSolid::Nothing;
        p.add_static(StaticKey::Object(1), &fence, Vec3::ZERO, Quat::IDENTITY);
        p.step(0.01);
        assert!(sweep(&p).is_none());
        assert!(!p.line_clear(Vec3::new(0.0, 1.0, -5.0), Vec3::new(0.0, 1.0, 5.0), None));
        assert!(p.path_ground(Vec3::new(0.0, 3.0, 0.0), None).is_none());

        // Only its far end stands in the way: a sweep past the near end
        // meets nothing, one along the far end meets it.
        let mut part = wall.clone();
        part.path = PathSolid::Part(r::SharedShape::cuboid(1.0, 2.0, 0.25));
        p.add_static(StaticKey::Object(1), &part, Vec3::X * 4.0, Quat::IDENTITY);
        p.step(0.01);
        assert!(sweep(&p).is_none());
        let far = p
            .sweep_obstacle(
                Vec3::new(4.0, 1.0, -5.0),
                Vec3::new(4.0, 1.0, 5.0),
                Vec3::splat(0.5),
                None,
            )
            .unwrap();
        assert!((far.point.z + 0.25).abs() < 0.1, "{:?}", far.point);
    }
}
