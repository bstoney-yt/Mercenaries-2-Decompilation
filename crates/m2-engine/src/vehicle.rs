//! Drivable vehicles: what the island's vehicle models are, how they are
//! built, and how they drive. [`catalogue`] also finds the person models.
//!
//! [`catalogue`] finds the vehicle models in the archive by their texture
//! names, and [`VehicleSpec`] reads one model's wheels, seat and door with
//! the heuristics in `m2_assets::vehicle`. [`Physics`](crate::Physics)
//! drives a spec as a Rapier rigid body on ray-cast wheels: each wheel is a
//! suspension ray, the front axle steers, every wheel drives. Of the parts
//! turning with a wheel only the round ones spin; a fork or fender steers
//! with its wheel without spinning (`m2_assets::vehicle::rolls_with_wheel`).
//!
//! # Provenance
//!
//! Clean-room. The kinds, wheels and markers come from the game's data as
//! `m2_assets::vehicle` describes. The masses, engines, brakes, grip and
//! springs come from each template's `_CarPhysicsV2`
//! ([`VehicleTuning`]); how a wheeled vehicle's
//! springs hang and push, and its gravity factor, are from the Xbox 360
//! code ([`Springs`](crate::tuning::Springs)); how the rest of the data
//! drives it is still the alpha's reading (`physics.rs` says which).

use std::collections::HashMap;
use std::io::{Read, Seek};

use m2_assets::model::MODEL_TYPE;
use m2_assets::vehicle::{self, DRIVER_DOOR, DRIVER_SEAT};
use m2_assets::{BlockContents, Model, Ucfx};
use m2_math::glam::{Mat3, Mat4, Quat, Vec3};

use crate::assets::{AssetError, AssetSource, TEXTURE_TYPE};
use crate::tuning::VehicleTuning;

/// A vehicle model the archive holds: (model hash, kind, name), the kind
/// as the texture names give it (`car`, `truck`, `apc`, `tank`, ...).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogueEntry {
    pub model: u32,
    pub kind: String,
    pub label: String,
}

/// Ground vehicle kinds offered for driving, in the order to offer them.
pub const DRIVABLE: [&str; 7] = ["car", "truck", "apc", "tank", "bus", "van", "semi"];

/// A person model: one per role, by texture name
/// (`<faction>_hum_<role>_..`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonModel {
    pub model: u32,
    /// `vz_hum_soldier`, `civ_hum_female`, ...
    pub role: String,
    pub soldier: bool,
}

/// The vehicle, person and hand-weapon models the archive holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalogue {
    pub vehicles: Vec<CatalogueEntry>,
    /// One model per role, soldiers and civilians; not the player
    /// characters (`pmc_`).
    pub people: Vec<PersonModel>,
    /// Hand weapons by name (see [`WEAPONS`]): (name, model).
    pub weapons: Vec<(&'static str, u32)>,
}

/// Hand weapons found by texture name: the AK-47 everyone carries, the RPG
/// launcher, its rocket and a frag grenade.
pub const WEAPONS: [(&str, &str); 4] = [
    ("ak47", "global_weapon_ak47"),
    ("rpg", "global_weapon_rpg"),
    ("rocket", "global_weapon_rpgrocket"),
    ("grenade", "global_weapon_fraggrenade"),
];

/// Hand weapons found by their models' own names (the names their
/// templates' `ModelName` hash): the first contract's supply crate's
/// grenade launcher and its 40 mm round, her carbine (the template
/// "Carbine"), the satellite designator (the template "Satellite
/// Designator") and Jennifer's own rifle (the template "Bullpup Rifle";
/// Mattias's "Assault Rifle" is the AK-47).
pub const NAMED_WEAPONS: [(&str, &str); 5] = [
    ("mgl", "global_weapon_mgl"),
    ("40mm", "global_weapon_40mmgrenade"),
    ("m4", "global_weapon_m4"),
    ("detonator", "global_weapon_detonator"),
    ("bullpup", "global_weapon_bullpup"),
];

/// Root node of every human skeleton.
const HUMAN_ROOT: u32 = 0xcbc1_eb51;
/// Model flag of skinned models.
const SKINNED: u32 = 0x800;

/// Every vehicle and person model in the archive, found by texture name.
/// This reads every block, so run it off the main thread.
pub fn catalogue<R: Read + Seek>(source: &mut AssetSource<R>) -> Result<Catalogue, AssetError> {
    let blocks = source.archive().index().blocks().len();
    let mut texture_names: HashMap<u32, String> = HashMap::new();
    // (model, textures, human, small static model's node count)
    let mut model_textures: Vec<(u32, Vec<u32>, bool, Option<usize>)> = Vec::new();
    for b in 0..blocks {
        let decoded = source.block(b)?;
        for (e, data) in BlockContents::parse(&decoded)?.iter() {
            match e.type_hash {
                TEXTURE_TYPE => {
                    if let Some(n) = Ucfx::parse(data).ok().and_then(|u| u.name()) {
                        texture_names.insert(e.name_hash, n.to_ascii_lowercase());
                    }
                }
                MODEL_TYPE if e.unk_0x08 == 0 => {
                    if let Ok(m) = Model::parse(data) {
                        let human = m.info.flags & SKINNED != 0
                            && m.nodes.first().map(|n| n.name_hash) == Some(HUMAN_ROOT);
                        let b = &m.info.bounds;
                        let size = (0..3).map(|a| b.max[a] - b.min[a]).fold(0.0f32, f32::max);
                        let small = (m.info.flags & SKINNED == 0 && (0.05..1.6).contains(&size))
                            .then_some(m.nodes.len());
                        model_textures.push((
                            e.name_hash,
                            m.materials
                                .iter()
                                .flat_map(|mt| mt.textures.iter().copied())
                                .collect(),
                            human,
                            small,
                        ));
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Catalogue::default();
    // Weapons: the small model with the most nodes wearing the weapon's
    // texture; the launcher wears the rocket's too, so one model per name.
    for (name, texture) in WEAPONS {
        let prefix = format!("{texture}_");
        let found = model_textures
            .iter()
            .filter(|m| !out.weapons.iter().any(|w| w.1 == m.0))
            .filter_map(|m| Some((m, m.3?)))
            .filter(|(m, _)| {
                m.1.iter()
                    .filter_map(|t| texture_names.get(t))
                    .any(|n| n == texture || n.starts_with(&prefix))
            })
            .max_by_key(|&(_, nodes)| nodes);
        if let Some((m, _)) = found {
            out.weapons.push((name, m.0));
        }
    }
    for (name, asset) in NAMED_WEAPONS {
        let hash = m2_assets::name_hash(asset);
        if model_textures.iter().any(|m| m.0 == hash) {
            out.weapons.push((name, hash));
        }
    }
    for (model, textures, human, _) in model_textures {
        let mut names = textures
            .iter()
            .filter_map(|t| texture_names.get(t).map(String::as_str));
        if human {
            let Some(name) = names.find(|n| n.contains("_hum_")) else {
                continue;
            };
            let words: Vec<&str> = name.split('_').collect();
            if words.len() < 3 || words[0] == "pmc" || name.contains("chicken") {
                continue;
            }
            let role = words[..3].join("_");
            if !out.people.iter().any(|p| p.role == role) {
                out.people.push(PersonModel {
                    model,
                    soldier: words[0] != "civ",
                    role,
                });
            }
        } else if let Some((kind, label)) = vehicle::kind_from_textures(names) {
            out.vehicles.push(CatalogueEntry { model, kind, label });
        }
    }
    out.vehicles
        .sort_by(|a, b| (&a.kind, &a.label, a.model).cmp(&(&b.kind, &b.label, b.model)));
    out.people.sort_by(|a, b| a.role.cmp(&b.role));
    Ok(out)
}

/// One wheel, model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelSpec {
    pub centre: Vec3,
    pub radius: f32,
    pub width: f32,
    /// On the front axle, which steers.
    pub steers: bool,
    /// The way its spring runs, model space, a unit: straight up, or its
    /// node's own up where its template names the node
    /// ([`VehicleSpec::with_car_wheels`]): a chopper's front spring lies
    /// along its raked fork.
    pub up: Vec3,
}

/// A turret of a vehicle besides its main one, as its template's `Turret`
/// record gives it ([`crate::seats::TurretRecord`]): a jeep's pintle
/// gun, a tank's cupola machine gun, a gunboat's deck guns.
///
/// Provenance: from samples, each seat's template names the turret its
/// rider aims (`ControllerTurret` `TurretName`), and the turret its yaw
/// and pitch bones, limits and speeds (all with yaw about the model's y
/// and pitch about its x, forward z, on every record read). The field
/// names are the exe's reflection strings (`Turret` 0x823EC738,
/// `ControllerTurret` 0x823F1368). Inferred: the rider's aim turns it
/// as the alpha turns the main turret (at its speeds, within its limits);
/// the engine's own turret update is not decoded.
#[derive(Clone, Debug, PartialEq)]
pub struct Aimer {
    pub record: crate::seats::TurretRecord,
    /// The nodes that turn with it (its yaw bone and those under it), and
    /// those that tilt (its pitch bone and those under it).
    pub yaw_nodes: Vec<bool>,
    pub pitch_nodes: Vec<bool>,
    /// Where it turns and tilts about, model space (its bones' origins).
    pub yaw_pivot: Option<Vec3>,
    pub pitch_pivot: Option<Vec3>,
}

impl Aimer {
    /// Turret record `record` on a model of nodes `skeleton` (a prop's: an
    /// emplaced gun's tripod), as [`VehicleSpec`] builds a vehicle's from
    /// its node list: the yaw bone and every node under it turn, the pitch
    /// bone and those under it tilt, each about its bone's rest origin.
    /// `None` when the model has neither bone.
    pub fn of_skeleton(
        record: crate::seats::TurretRecord,
        skeleton: &crate::Skeleton,
    ) -> Option<Self> {
        let index = |hash: u32| skeleton.name_hashes.iter().position(|&n| n == hash);
        let yaw = record.bone_yaw.and_then(index);
        let pitch = record.bone_pitch.and_then(index);
        if yaw.is_none() && pitch.is_none() {
            return None;
        }
        let n = skeleton.parents.len();
        let under = |k: usize, top: Option<usize>| {
            let Some(top) = top else { return false };
            let mut at = Some(k);
            for _ in 0..=n {
                match at {
                    Some(c) if c == top => return true,
                    Some(c) => at = skeleton.parents.get(c).copied().flatten(),
                    None => break,
                }
            }
            false
        };
        let rest = skeleton.model_matrices(&skeleton.rest_pose());
        let origin = |i: Option<usize>| i.and_then(|i| rest.get(i)).map(|m| m.w_axis.truncate());
        Some(Self {
            record,
            yaw_nodes: (0..n).map(|k| under(k, yaw)).collect(),
            pitch_nodes: (0..n).map(|k| under(k, pitch)).collect(),
            yaw_pivot: origin(yaw),
            pitch_pivot: origin(pitch),
        })
    }

    /// Every node's matrix in the model (node to model) with it turned
    /// `yaw` and tilted `pitch`, from the nodes' `rest` matrices.
    pub fn pose(&self, rest: &[Mat4], yaw: f32, pitch: f32) -> Vec<Mat4> {
        rest.iter()
            .enumerate()
            .map(|(i, m)| self.transform(i, yaw, pitch) * *m)
            .collect()
    }

    /// How node `i` moves with it turned `yaw` and tilted `pitch` radians
    /// (up positive), model space.
    pub fn transform(&self, i: usize, yaw: f32, pitch: f32) -> Mat4 {
        let about = |at: Option<Vec3>, r: Mat4| {
            at.map_or(Mat4::IDENTITY, |at| {
                Mat4::from_translation(at) * r * Mat4::from_translation(-at)
            })
        };
        let mut m = Mat4::IDENTITY;
        if self.pitch_nodes.get(i).copied().unwrap_or(false) {
            // Models face +z: a turn about x by -pitch lifts the muzzle.
            m = about(self.pitch_pivot, Mat4::from_rotation_x(-pitch)) * m;
        }
        if self.yaw_nodes.get(i).copied().unwrap_or(false) {
            m = about(self.yaw_pivot, Mat4::from_rotation_y(yaw)) * m;
        }
        m
    }

    /// Turns and tilts `aim` (yaw, pitch) toward `want` over `dt` seconds,
    /// within its limits: the yaw at most its speed (a turret that turns
    /// all the way round takes the short way), the pitch by the 360's
    /// spring ([`pitch_spring`], its rate `pitch_rate` kept between
    /// steps; `MaxPitchSpeed` is not read, as the 360's isn't). A pitch
    /// held at a limit stops there (its rate zeroed).
    pub fn step(
        &self,
        aim: (f32, f32),
        pitch_rate: &mut f32,
        want: (f32, f32),
        dt: f32,
    ) -> (f32, f32) {
        let r = &self.record;
        let yaw = if r.full_circle() {
            let mut turn = (want.0 - aim.0).rem_euclid(std::f32::consts::TAU);
            if turn > std::f32::consts::PI {
                turn -= std::f32::consts::TAU;
            }
            aim.0 + turn.clamp(-r.yaw_speed * dt, r.yaw_speed * dt)
        } else {
            let goal = want.0.clamp(r.yaw.0, r.yaw.1);
            aim.0 + (goal - aim.0).clamp(-r.yaw_speed * dt, r.yaw_speed * dt)
        };
        let goal = want.1.clamp(r.pitch.0, r.pitch.1);
        let pitch = pitch_spring(aim.1, pitch_rate, goal, dt);
        let held = pitch.clamp(r.pitch.0, r.pitch.1);
        if held != pitch {
            *pitch_rate = 0.0;
        }
        (yaw, held)
    }

    /// One step of `dt` seconds of a released turret turning back to
    /// straight ahead by the same rules as [`Aimer::step`] (yaw and pitch
    /// 0, within its limits); whether it has come to rest. From the 360
    /// code (`Turret_Step` 0x82275608): leaving the turret sets its
    /// return-to-centre flag (0x20), which drives it toward 0 and clears
    /// once both its rates are 0. Invented: "0" here is a yaw step under
    /// 1e-6 rad and a pitch rate under 1e-4 rad/s.
    pub fn centre(&self, aim: &mut (f32, f32), pitch_rate: &mut f32, dt: f32) -> bool {
        let before = aim.0;
        *aim = self.step(*aim, pitch_rate, (0.0, 0.0), dt);
        (aim.0 - before).abs() < 1e-6 && pitch_rate.abs() < 1e-4
    }
}

/// How stiff a turret's pitch spring is, per second (`Turret_StepPitch`
/// 0x822749E8: 8).
pub const PITCH_STIFFNESS: f32 = 8.0;

/// A turret's pitch `pitch` one step of `dt` seconds on toward `want`, its
/// rate `rate` (radians a second) carried between steps. From the 360 code
/// (`Turret_StepPitch` 0x822749E8; the pitch at the turret's +0x10, its
/// rate at +0x18): the critically damped smoothing step of stiffness
/// [`PITCH_STIFFNESS`], x = 8 dt, e = 1 / (1 + x + 0.48 x^2 + 0.235 x^3),
/// c = pitch - want, t = (rate + 8 c) dt, rate = (rate - 8 t) e, pitch =
/// want + (c + t) e. It never overshoots, and has no speed cap.
pub fn pitch_spring(pitch: f32, rate: &mut f32, want: f32, dt: f32) -> f32 {
    let w = PITCH_STIFFNESS;
    let x = w * dt;
    let e = 1.0 / (1.0 + x + 0.48 * x * x + 0.235 * x * x * x);
    let c = pitch - want;
    let t = (*rate + w * c) * dt;
    *rate = (*rate - w * t) * e;
    want + (c + t) * e
}

/// How much of the way to the wanted pitch her turret is asked per metre
/// its aim point lies ahead of the muzzle (`Turret_StepPitch` 0x822749E8:
/// 0.2, so all the way from 5 m).
pub const CLOSE_AIM_PER_METRE: f32 = 0.2;

/// The pitch her turret is asked toward when its aim point lies `ahead`
/// metres in front of its muzzle: `want` blended with where it is,
/// `pitch`, by min(0.2 `ahead`, 1), `ahead` never below 0. From the 360
/// code (`Turret_StepPitch` 0x822749E8): only a player's turret (one with
/// a camera record) does this, so within 5 m of the muzzle the barrel
/// barely dips toward what she aims at.
pub fn close_aim(want: f32, pitch: f32, ahead: f32) -> f32 {
    let w = (CLOSE_AIM_PER_METRE * ahead.max(0.0)).min(1.0);
    pitch + (want - pitch) * w
}

/// How to build and draw one vehicle model.
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleSpec {
    /// Its templates were read and link it no weapon ([`crate::Templates::arm`]).
    pub unarmed: bool,
    pub model: u32,
    pub kind: String,
    pub label: String,
    pub wheels: Vec<WheelSpec>,
    /// Model-space bounds.
    pub bounds: (Vec3, Vec3),
    /// Driver's seat and door, model space: the template's seat data's
    /// ([`VehicleSpec::with_driver_points`]) once tuned, else fixed markers.
    pub seat: Option<Vec3>,
    pub door: Option<Vec3>,
    /// Its template's seats and entrances ([`crate::seats::VehicleSeats`]),
    /// when the data gives them ([`VehicleSpec::with_seating`]).
    pub seating: Option<std::sync::Arc<crate::seats::VehicleSeats>>,
    /// Those entrances whose hardpoint node the model has, with that
    /// node's place, model space.
    pub entrances: Vec<(crate::seats::Entrance, Vec3)>,
    /// Tracked vehicles (tanks, APCs without usable wheels) drive on four
    /// made-up wheels; their road wheels turn with the ground covered.
    pub tracked: bool,
    /// A tracked vehicle's road wheels as drawn: centre and radius, model
    /// space.
    pub road_wheels: Vec<(Vec3, f32)>,
    /// Each node's rest transform (node to model), and its name's hash.
    pub rest: Vec<Mat4>,
    pub node_names: Vec<u32>,
    /// The weapons its riders fire, as its template mounts them
    /// ([`VehicleSpec::armed_with`]).
    pub armed: Vec<crate::weapons::Mounted>,
    /// The wheel each node turns with, if any: an index into `wheels`, or
    /// into `road_wheels` when tracked.
    pub node_wheel: Vec<Option<usize>>,
    /// Whether each node turning with a wheel also spins with it (its
    /// round tyre, rim and hub) rather than only steering with it (a
    /// bike's fork and fender, a suspension arm): see
    /// `m2_assets::vehicle::rolls_with_wheel`. Empty, or a node past
    /// its end: every such node spins.
    pub node_rolls: Vec<bool>,
    /// Mass, kg: its template's `Mass` ([`VehicleSpec::tuned`]), else by
    /// kind, invented. A car's body takes its `PHY2` chassis record's
    /// before the invented one (`Physics::add_vehicle`); measured, the
    /// invented one is left only on the eight catalogue models with
    /// neither (five boats, two helicopters and a tank whose models no
    /// physics template names).
    pub mass: f32,
    /// The nodes that turn with the turret (its mount, every node under
    /// it), if it has one.
    pub turret: Vec<bool>,
    /// Where the turret turns about, model space, when its mount node sits
    /// off the turret (else the mount).
    pub pivot: Option<Vec3>,
    /// The turret gun's muzzle, model space, with the turret straight
    /// ahead: the turret's muzzle marker reaching furthest forward (a
    /// tank's cannon, not its cupola's machine gun), else the front of the
    /// turret part reaching furthest forward (the barrel).
    pub muzzle: Option<Vec3>,
    /// The nodes that tilt with the turret's gun as it aims up or down
    /// (its [`GUN`] node shown intact, every node under it).
    pub gun: Vec<bool>,
    /// Where the gun tilts about (its node's origin, the trunnions),
    /// model space, with the turret straight ahead.
    pub gun_pivot: Option<Vec3>,
    /// Whether the muzzle is on the gun (it tilts with it).
    pub muzzle_on_gun: bool,
    /// How far the gun tilts down and up, radians (its template's, else
    /// invented by kind).
    pub elevation: (f32, f32),
    /// The hull's box, model space: the intact parts off the turret, so
    /// not a tank's gun reaching past its bow or its aerials (the model's
    /// [`bounds`](Self::bounds) when it has no turret).
    pub hull: (Vec3, Vec3),
    /// The turret's box with the turret straight ahead, model space,
    /// without its gun and aerials.
    pub turret_box: Option<(Vec3, Vec3)>,
    /// What its template says of how it handles and fights
    /// ([`VehicleSpec::tuned`]).
    pub tuning: VehicleTuning,
    /// A helicopter's rotors (none for others).
    pub rotors: Vec<RotorSpec>,
    /// Parts that tilt with speed (none but the Osprey's nacelles).
    pub tilts: Vec<TiltSpec>,
    /// A bomb bay its driver drops bombs from (none but the Osprey's).
    pub bomb_bay: Option<BombBay>,
    /// Each node's parent, by index.
    pub node_parents: Vec<Option<u16>>,
    /// Its turrets other than the main one ([`turret`](Self::turret)),
    /// each turned by the seat that names it ([`VehicleSpec::with_seating`]).
    pub aimers: Vec<Aimer>,
    /// What its parts do as they are damaged, if its model says
    /// ([`crate::vehicle_damage`]).
    pub damage: Option<std::sync::Arc<crate::vehicle_damage::DamageModel>>,
    /// Its model's intact chassis body ([`VehicleSpec::with_chassis`]),
    /// which a tank, boat or helicopter takes its inertia and centre of
    /// mass from.
    pub chassis: Option<Chassis>,
    /// The shapes its intact chassis body collides with
    /// ([`VehicleSpec::with_chassis`]), model space: each one's points,
    /// convex radius included. The 360 code builds its body from them
    /// (0x8216A290). Empty without them.
    pub shapes: std::sync::Arc<[Vec<Vec3>]>,
    /// The wheels its springs are at, as the 360 code builds them from its
    /// template's `_CarWheel` records ([`VehicleSpec::with_car_wheels`]),
    /// when they differ from the model's [`wheels`](Self::wheels) (a
    /// trailer's: its landing legs and one of its two axles). `None`: the
    /// model's wheels.
    pub spring_wheels: Option<std::sync::Arc<[WheelSpec]>>,
    /// Which of [`shapes`](Self::shapes) a path search doesn't see (their
    /// index): by its flags, a shape takes a vehicle's layer (0x8216C308,
    /// [`crate::collision_layers::VEHICLE`]) and the sweeps see layer 8
    /// but not 9 or 11 ([`crate::collision_layers::PATH_MASK`]). 164 of
    /// the 534 vehicle templates with a hull set have a flags 0x28 shape
    /// in it (layer 11), a HMMWV's or a motorbike's.
    pub path_unseen: std::sync::Arc<[usize]>,
    /// Which of [`shapes`](Self::shapes) are its bumper's (their index):
    /// those on [`crate::collision_layers::BUMPER_LAYER`], which meet
    /// props, vehicles and people but no terrain and no building.
    pub bumpers: std::sync::Arc<[usize]>,
    /// For a boat: which of its [`shapes`](Self::shapes) a person stands
    /// on and walks into, and how ([`Walk`]). Empty for any other vehicle.
    pub walk: std::sync::Arc<Walk>,
    /// What the game makes of its intact chassis body's record
    /// ([`VehicleSpec::with_chassis`]): its friction and damping (the 360
    /// body builder's, [`crate::physics::BodyMaterial::of`]). `None`
    /// without one.
    pub material: Option<crate::physics::BodyMaterial>,
    /// The shapes its turret's own bodies collide with (the `PHY2` bodies
    /// on its [`turret`](Self::turret) nodes: the 360 builds them as bodies
    /// of their own, 0x8216B910), their vehicle hull sets, model space
    /// with the turret straight ahead. Empty without them.
    pub turret_shapes: std::sync::Arc<[Vec<Vec3>]>,
    /// Its turret's bodies' mass, together, model space (its parts'
    /// own `PHY2` bodies': the AMX-30's turret 3.0 t and gun 3.2 t), if
    /// any: the 360 code makes its turret a body of its own on a hinge
    /// (0x82273F90).
    pub turret_mass: Option<Chassis>,
    /// Its turret's gun on a body of its own (the `PHY2` bodies on its
    /// [`gun`](Self::gun) nodes, when it has a turret body and a
    /// [`gun_pivot`](Self::gun_pivot)): the 360 code hinges it to the
    /// turret's body and drives it to the pitch asked (0x82275974,
    /// 0x82273F90). Its bodies are then not in
    /// [`turret_mass`](Self::turret_mass) or
    /// [`turret_shapes`](Self::turret_shapes).
    pub gun_body: Option<GunBody>,
    /// Its wrecked chassis body ([`WRECKED_CHASSIS`]), which the 360 builds
    /// once the wreck's parts show instead of the intact ones.
    pub wreck: Option<WreckBody>,
}

/// How a person's proxy meets a boat's chassis shapes. From the 360 code:
/// a `_BoatPhysics` body is built with layer preset 4 (0x82188000,
/// [`crate::collision_layers::BOAT`]), which puts a shape by its flags
/// (0x8216C308) on layer 28 or 29 where a car's go on 8 or 9; a person's
/// proxy (layer 21) meets 29 but not 28 ([`crate::collision_layers::meet`]).
/// The Piranha's chassis has a convex shape on layer 28 (its outer hull,
/// rounded over its stern well) and a mesh on layer 29 (the deck inside
/// it, flat at 1.06 m over the boarding seats), so she stands in the well,
/// not on the rounded top. The hull still floats and collides by both.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Walk {
    /// Which of the shapes a person goes through as the vehicle has them
    /// (their index): those a person's proxy doesn't meet, and the meshes,
    /// which she meets as their triangles ([`decks`](Self::decks)) rather
    /// than as the hull round their points.
    pub through: Vec<usize>,
    /// The mesh shapes a person meets, model space: their points (convex
    /// radius included) and triangles.
    pub decks: Vec<(Vec<Vec3>, Vec<[u32; 3]>)>,
}

/// The body of a vehicle's wreck: the `PHY2` body on its wrecked chassis
/// part ([`WRECKED_CHASSIS`]).
///
/// From the 360 code: a body's parts are picked by which show
/// (0x8216B910 takes the last showing part of [`CHASSIS`],
/// [`WRECKED_CHASSIS`] or 0x765CD254 as its root); rebuilt with other parts
/// showing, it drops the bodies on parts now hidden, keeping their mass
/// and linear and angular velocity for what replaces them (0x82184370,
/// from 0x8216C570).
#[derive(Clone, Debug, PartialEq)]
pub struct WreckBody {
    /// Its shapes, as [`VehicleSpec::shapes`] takes the intact one's.
    pub shapes: std::sync::Arc<[Vec<Vec3>]>,
    pub material: crate::physics::BodyMaterial,
}

/// How a vehicle sits on uneven ground ([`VehicleSpec::rest_on`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rest {
    /// The model's origin and turn with its wheels on the ground.
    pub position: Vec3,
    pub rotation: Quat,
    /// How steep the ground under its wheels is, radians.
    pub slope: f32,
    /// How far the ground under its footprint rises above the plane its
    /// wheels rest on (a rock or a kerb under the hull, a ledge), metres.
    pub bumps: f32,
}

/// The node a vehicle's intact chassis body hangs on in its model's
/// `PHY2`. From the 360 code: the part walk (0x8216BC08) puts a body on
/// this node, on 0x75F1F74D or on 0x765CD254 first in its object's list
/// (0x82185DB0 -> 0x821824E8), and that first body is the one the
/// template's `Mass` goes to (0x82182848). From samples: each of the 57
/// tank, boat and helicopter models with a `PHY2` has one body here,
/// shown intact and hidden wrecked, and one on 0x75F1F74D, the other
/// way about.
pub const CHASSIS: u32 = 0x255e_ab53;

/// The node hash of a vehicle's wrecked chassis part, shown once it is
/// wrecked (the other of the two [`CHASSIS`] describes).
pub const WRECKED_CHASSIS: u32 = 0x75f1_f74d;

/// A turret's gun's own body ([`VehicleSpec::gun_body`]): its shapes,
/// model space with the turret straight ahead and the gun level, and
/// its mass.
#[derive(Clone, Debug, PartialEq)]
pub struct GunBody {
    pub shapes: std::sync::Arc<[Vec<Vec3>]>,
    pub mass: Chassis,
}

/// A vehicle's intact chassis body as its model's `PHY2` record gives
/// it, in model space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chassis {
    /// The record's mass, kg: the art's, often far from the template's
    /// (the Mi-35's 333,882 against its `Mass` 20,000).
    pub mass: f32,
    /// The record's inertia, kg m², model axes.
    pub inertia: Mat3,
    pub centre_of_mass: Vec3,
}

/// The shapes the intact chassis body of `model` (whose resident asset is
/// `base`) collides with, model space: each standing one's points, its
/// convex radius included. Empty without a `PHY2` chassis body.
#[allow(clippy::type_complexity)]
fn chassis_shapes(
    model: &Model<'_>,
    base: &[u8],
) -> (
    Vec<(Vec<Vec3>, u32)>,
    bool,
    Option<crate::physics::BodyMaterial>,
) {
    let Some(p) = Ucfx::parse(base)
        .ok()
        .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec))
        .and_then(|d| m2_assets::physics::Physics::parse(&d).ok())
    else {
        return (Vec::new(), false, None);
    };
    p.parts
        .iter()
        .find(|q| q.node_hash == CHASSIS && q.body.is_some())
        .and_then(|q| q.body)
        .map_or_else(
            || (Vec::new(), false, None),
            |body| {
                let (shapes, hull) = crate::physics::body_shapes_seen(model, &p, body, false);
                let material = p.bodies.get(body).map(crate::physics::BodyMaterial::of);
                (shapes, hull, material)
            },
        )
}

/// What the goods on vehicle `model` (resident asset `base`) lie on and are
/// walled in by: its intact chassis body's vehicle hull set, solid pieces as
/// the 360 builds that body from them (0x8216A290, which keeps the shapes
/// outside the set aside, 0x8216BC08). `None` for one without a hull set.
///
/// Inferred: that goods meet the same pieces as everything else does. The
/// records hold no other collision for a bed.
pub fn load_bed(model: &Model<'_>, base: &[u8]) -> Option<crate::CollisionShape> {
    let (shapes, hull, material) = chassis_shapes(model, base);
    if !hull {
        return None;
    }
    let pieces: Vec<Vec<Vec3>> = shapes.into_iter().map(|(points, _)| points).collect();
    let mut bed = crate::CollisionShape::solids(&pieces)?;
    bed.material = material;
    Some(bed)
}

/// How a person meets `model`'s chassis body's shapes built as a boat's
/// ([`Walk`]), in [`chassis_shapes`]' order.
fn chassis_walk(model: &Model<'_>, base: &[u8]) -> Walk {
    let Some(p) = Ucfx::parse(base)
        .ok()
        .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec))
        .and_then(|d| m2_assets::physics::Physics::parse(&d).ok())
    else {
        return Walk::default();
    };
    p.parts
        .iter()
        .find(|q| q.node_hash == CHASSIS && q.body.is_some())
        .and_then(|q| q.body)
        .map(|body| crate::physics::boat_walk(model, &p, body))
        .unwrap_or_default()
}

/// `model`'s wrecked chassis body ([`WreckBody`]), if it has one with
/// shapes.
fn wreck_body(model: &Model<'_>, base: &[u8]) -> Option<WreckBody> {
    let p = Ucfx::parse(base)
        .ok()
        .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec))
        .and_then(|d| m2_assets::physics::Physics::parse(&d).ok())?;
    let body = p
        .parts
        .iter()
        .find(|q| q.node_hash == WRECKED_CHASSIS && q.body.is_some())?
        .body?;
    let (shapes, _) = crate::physics::body_shapes_showing(model, &p, body, true);
    (!shapes.is_empty()).then(|| WreckBody {
        shapes: shapes.into(),
        material: crate::physics::BodyMaterial::of(&p.bodies[body]),
    })
}

/// The shapes of `model`'s bodies on its turret's nodes (`turret`, by
/// node), as [`chassis_shapes`] takes a body's.
fn turret_shapes(model: &Model<'_>, base: &[u8], turret: &[bool]) -> Vec<Vec<Vec3>> {
    let Some(p) = Ucfx::parse(base)
        .ok()
        .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec))
        .and_then(|d| m2_assets::physics::Physics::parse(&d).ok())
    else {
        return Vec::new();
    };
    p.parts
        .iter()
        .filter(|q| turret.get(q.node as usize).copied().unwrap_or(false))
        .filter_map(|q| q.body)
        .flat_map(|body| crate::physics::body_shapes(model, &p, body).0)
        .collect()
}

/// The mass of the turret parts' `PHY2` bodies of the model whose resident
/// asset is `base`, together, model space (each placed on its part as the
/// chassis's is, [`Chassis::of`]; inertias moved to their common centre of
/// mass). `None` without a turret body with mass.
fn turret_mass(base: &[u8], turret: &[bool]) -> Option<Chassis> {
    let phy2 = Ucfx::parse(base).ok()?.top_level(*b"PHY2")?.to_vec();
    let p = m2_assets::physics::Physics::parse(&phy2).ok()?;
    let parts: Vec<Chassis> = p
        .parts
        .iter()
        .filter(|q| turret.get(q.node as usize).copied().unwrap_or(false))
        .filter_map(|q| {
            let b = p.bodies.get(q.body?)?;
            let usable = !b.is_fixed()
                && b.mass > 0.0
                && b.inertia[0] != f32::MAX
                && b.inertia.iter().all(|v| v.is_finite());
            usable.then(|| {
                let turn = Mat3::from_quat(Quat::from_array(q.rotation).normalize());
                Chassis {
                    mass: b.mass,
                    inertia: turn * Mat3::from_cols_array(&b.inertia) * turn.transpose(),
                    centre_of_mass: turn * Vec3::from(b.centre_of_mass) + Vec3::from(q.position),
                }
            })
        })
        .collect();
    let mass: f32 = parts.iter().map(|c| c.mass).sum();
    if parts.is_empty() || mass <= 0.0 {
        return None;
    }
    let centre = parts
        .iter()
        .map(|c| c.centre_of_mass * c.mass)
        .sum::<Vec3>()
        / mass;
    // Each part's inertia about the common centre: its own, plus its mass
    // x (|d|² 1 - d dᵀ).
    let inertia = parts.iter().fold(Mat3::ZERO, |sum, c| {
        let d = c.centre_of_mass - centre;
        let shift = Mat3::from_diagonal(Vec3::splat(d.length_squared()))
            - Mat3::from_cols(d * d.x, d * d.y, d * d.z);
        sum + c.inertia + shift * c.mass
    });
    Some(Chassis {
        mass,
        inertia,
        centre_of_mass: centre,
    })
}

impl Chassis {
    /// The chassis of the model whose resident asset is `base`, if its
    /// `PHY2` has one with an inertia of its own (not left to its
    /// shapes, `f32::MAX`) and some mass.
    pub fn of(base: &[u8]) -> Option<Self> {
        let phy2 = Ucfx::parse(base).ok()?.top_level(*b"PHY2")?.to_vec();
        let p = m2_assets::physics::Physics::parse(&phy2).ok()?;
        let part = p
            .parts
            .iter()
            .find(|q| q.node_hash == CHASSIS && q.body.is_some())?;
        let b = p.bodies.get(part.body?)?;
        if b.is_fixed() || b.inertia[0] == f32::MAX || !b.inertia.iter().all(|v| v.is_finite()) {
            return None;
        }
        // The body sits on its part, in model space.
        let turn = Mat3::from_quat(Quat::from_array(part.rotation).normalize());
        let inertia = Mat3::from_cols_array(&b.inertia);
        Some(Self {
            mass: b.mass,
            inertia: turn * inertia * turn.transpose(),
            centre_of_mass: turn * Vec3::from(b.centre_of_mass) + Vec3::from(part.position),
        })
    }
}

/// The [`CatalogueEntry::kind`] of boats (a template with `_BoatPhysics`).
pub const BOAT: &str = "boat";

/// The kind of a helicopter: it flies ([`Physics::fly`]) and has no
/// wheels.
///
/// [`Physics::fly`]: crate::Physics::fly
pub const HELICOPTER: &str = "helicopter";

/// How far a helicopter's drawn rotors turn in a second at full rotor
/// speed, radians (from the 360 code: the `Rotor` component's animation
/// track, `SpinComp_Update` 0x8239FC68, turns by the float 30.0 at
/// 0x820BB1F8).
pub const ROTOR_TURN: f32 = 30.0;

/// The `Rotor` component's `SpinDir` when its record gives none (the
/// registered default 1.0, 0x820BAEE8, `Comp_ReadSlow_Rotor` 0x823E9270).
/// The vehicles' own records are not read.
pub const ROTOR_SPIN_DIR: f32 = 1.0;

/// A helicopter's drawn rotor angle after `dt` seconds at rotor speed
/// `spin` (0 to 1, the physics' own: [`crate::physics::Physics::rotor_speed`]),
/// wrapped to a turn.
///
/// From the 360 code: the `Rotor` component's track (`SpinComp_Update`
/// 0x8239FC68, built for every object with a `Rotor` record by
/// 0x82418E40) adds `SpinDir x speed x dt x 30` to its angle each frame,
/// where the speed is the physics body's vfunc +0x64 (0x8218BAD0 for a
/// helicopter: its sim's rotor speed, +0x3C, which `HeliSim_SpinRotor`
/// 0x821A2150 winds up and down). So every helicopter's rotors turn as
/// fast as its rotor spins, flown, parked or wrecked: a landed one's run
/// down with its rotor.
pub fn rotor_angle(angle: f32, spin: f32, dt: f32) -> f32 {
    (angle + ROTOR_SPIN_DIR * spin * dt * ROTOR_TURN).rem_euclid(std::f32::consts::TAU)
}

/// The rotor speed (of full) over which the blur disc shows (from the 360
/// code: the `Rotor` track, 0x8239FC68, against the float at 0x820BAF0C).
pub const ROTOR_BLUR_FROM: f32 = 0.3;
/// The rotor speed under which the bare blades show (the same track,
/// against the float at 0x820D3254).
pub const ROTOR_BLADES_UNTIL: f32 = 0.9;

/// Whether a rotor at `speed` (of full) shows its blur disc and its bare
/// blades: the blur over 0.3, the blades under 0.9, both between.
pub fn rotor_shows(speed: f32) -> (bool, bool) {
    (speed > ROTOR_BLUR_FROM, speed < ROTOR_BLADES_UNTIL)
}

/// A rotor as drawn: the nodes that spin with it (its blades and their
/// blur, [`vehicle::rotors`]), where it spins about and on what axis,
/// model space.
#[derive(Clone, Debug, PartialEq)]
pub struct RotorSpec {
    pub nodes: Vec<bool>,
    /// Those of `nodes` that are the blur disc ([`rotor_shows`]).
    pub blur: Vec<bool>,
    pub centre: Vec3,
    pub axis: Vec3,
}

/// A bomb bay: where its bombs leave it, model space, what they do where
/// they land, and how long between one and the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BombBay {
    pub at: Vec3,
    pub blast: Option<crate::weapons::Blast>,
    pub gap: f32,
}

/// Parts that tilt together about a pivot as the vehicle speeds up (the
/// Osprey's nacelles, [`crate::osprey`]): the nodes, the pivot and the
/// axis, model space at rest.
#[derive(Clone, Debug, PartialEq)]
pub struct TiltSpec {
    pub nodes: Vec<bool>,
    pub pivot: Vec3,
    pub axis: Vec3,
}

/// Node name hash of a gun's muzzle marker (the hand weapons have it).
pub const GUN_MUZZLE: u32 = 0xb148_6ef3;

/// The node a turret turns about, in every vehicle that has one: both the
/// intact and the wrecked turret hang from it.
pub const TURRET_MOUNT: u32 = 0xc851_b695;

/// The turret itself, under its mount, with its origin on the turret
/// ring's middle (the M1A1's, the Stryker's).
pub const TURRET: u32 = 0x7707_65e4;

/// The turret's gun, under the turret, with its origin where it tilts:
/// a tank's mantlet and barrel (the M1A1's, the AMX-30's), the Stryker's
/// gun. The wreck's turret has a barrel of its own.
pub const GUN: u32 = 0xcc0e_3f83;

/// A turret's gun its template fires slower than this (shots a minute) is
/// a cannon: the Stryker's 45 a minute, as the AMX-30's, where machine
/// guns fire hundreds.
const CANNON_RATE: f32 = 120.0;

/// The six points a tracked vehicle's tracks touch the ground at, model
/// space, as the 360 code drives it on them (`hp_wheel_fl`, `_fr`, `_rl`,
/// `_rr`, `_ml`, `_mr`, in that order, 0x82900338): `None` unless its
/// model has all six.
pub fn track_hardpoints(model: &Model<'_>) -> Option<[Vec3; 6]> {
    const NAMES: [&str; 6] = [
        "hp_wheel_fl",
        "hp_wheel_fr",
        "hp_wheel_rl",
        "hp_wheel_rr",
        "hp_wheel_ml",
        "hp_wheel_mr",
    ];
    let mut out = [Vec3::ZERO; 6];
    for (o, n) in out.iter_mut().zip(NAMES) {
        *o = Vec3::from(vehicle::marker(model, m2_assets::name_hash(n))?);
    }
    Some(out)
}

/// The four wheels a tracked vehicle drives on: under the corners of its
/// road wheels, where the tracks meet the ground, else under its hull's.
fn stand_ins(road: &[(Vec3, f32)], hull: (Vec3, Vec3)) -> Vec<WheelSpec> {
    let r = 0.45;
    let (lo, hi) = hull;
    let (mut x0, mut x1, mut z0, mut z1) = road.iter().fold(
        (
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ),
        |(a, b, c, d), (p, _)| (a.min(p.x), b.max(p.x), c.min(p.z), d.max(p.z)),
    );
    // Both tracks' wheels, front and back.
    if road.len() < 4 || x1 - x0 < 1.0 || z1 - z0 < 1.0 {
        let c = (lo + hi) * 0.5;
        let (x, z) = ((hi.x - lo.x) * 0.4, (hi.z - lo.z) * 0.35);
        (x0, x1, z0, z1) = (c.x - x, c.x + x, c.z - z, c.z + z);
    }
    [(x0, z1), (x1, z1), (x0, z0), (x1, z0)]
        .into_iter()
        .map(|(x, z)| WheelSpec {
            centre: Vec3::new(x, lo.y + r, z),
            radius: r,
            width: 0.5,
            steers: z == z1,
            up: Vec3::Y,
        })
        .collect()
}

impl VehicleSpec {
    /// The bytes it takes with what it points at, for the memory log
    /// ([`crate::memory`]).
    pub fn memory(&self, seen: &mut crate::memory::Seen) -> u64 {
        use crate::memory::vec;
        let mut bytes = size_of::<Self>() as u64
            + (self.kind.capacity() + self.label.capacity()) as u64
            + vec(&self.wheels)
            + vec(&self.entrances)
            + vec(&self.road_wheels)
            + vec(&self.rest)
            + vec(&self.node_names)
            + vec(&self.armed)
            + self.armed.iter().map(|m| vec(&m.nodes)).sum::<u64>()
            + vec(&self.node_wheel)
            + vec(&self.node_rolls)
            + vec(&self.turret)
            + vec(&self.gun)
            + vec(&self.rotors)
            + vec(&self.tilts)
            + vec(&self.node_parents)
            + vec(&self.aimers)
            + (self.aimers.iter())
                .map(|a| vec(&a.yaw_nodes) + vec(&a.pitch_nodes))
                .sum::<u64>();
        let shapes = [&self.shapes, &self.turret_shapes].into_iter();
        let shapes = shapes.chain(self.wreck.iter().map(|w| &w.shapes));
        for s in shapes.chain(self.gun_body.iter().map(|g| &g.shapes)) {
            if seen.first(s) {
                bytes += size_of_val(&**s) as u64 + s.iter().map(vec).sum::<u64>();
            }
        }
        if let Some(s) = self.seating.as_ref().filter(|s| seen.first(s)) {
            bytes += vec(&s.seats) + vec(&s.entrances) + vec(&s.turrets);
            bytes += vec(&s.couplings) + vec(&s.doors);
        }
        if let Some(d) = self.damage.as_ref().filter(|d| seen.first(d)) {
            bytes += d.states.heap_bytes() as u64 + vec(&d.nodes);
            bytes += vec(&d.rest) + vec(&d.boxes);
        }
        if seen.first(&self.walk) {
            let deck = |d: &(Vec<Vec3>, Vec<[u32; 3]>)| vec(&d.0) + vec(&d.1);
            bytes += vec(&self.walk.through) + vec(&self.walk.decks);
            bytes += self.walk.decks.iter().map(deck).sum::<u64>();
        }
        bytes
    }

    /// Reads `model`'s wheels and markers. `None` for a ground vehicle
    /// whose wheels can't be found.
    pub fn from_model(entry: &CatalogueEntry, model: &Model<'_>) -> Option<Self> {
        let b = &model.info.bounds;
        let bounds = (Vec3::from(b.min), Vec3::from(b.max));
        if !bounds.0.is_finite() || !bounds.1.is_finite() || bounds.0.cmpge(bounds.1).any() {
            return None;
        }
        let found = vehicle::find_wheels(model);
        // Two wheels in line: a motorbike (every one of the island's has
        // its pair found, round 04 of the vehicles thread).
        let bike = found.len() == 2 && found.iter().all(|w| w.centre[0].abs() < 0.15);
        let usable = ((4..=10).contains(&found.len()) || bike)
            && found.iter().all(|w| (0.15..=1.3).contains(&w.radius));
        let boat = entry.kind == BOAT;
        let flies = entry.kind == HELICOPTER;
        // A wheeled APC (the Stryker) drives on its wheels.
        let tracked = entry.kind == "tank" || (entry.kind == "apc" && !usable);
        let n = model.nodes.len();
        let mut node_wheel = vec![None; n];
        // Each found wheel's subtree: every node with one of its roots as
        // an ancestor (or itself).
        let mut mark = |i: usize, roots: &[u16]| {
            for &root in roots {
                for (k, slot) in node_wheel.iter_mut().enumerate() {
                    let mut at = Some(k as u16);
                    for _ in 0..=n {
                        match at {
                            Some(c) if c == root => {
                                *slot = Some(i);
                                break;
                            }
                            Some(c) => at = model.nodes.get(usize::from(c)).and_then(|x| x.parent),
                            None => break,
                        }
                    }
                }
            }
        };
        let mut road_wheels = Vec::new();
        let mut wheels: Vec<WheelSpec> = if boat || flies {
            Vec::new()
        } else if usable && !tracked {
            let (back, front) = found
                .iter()
                .map(|w| w.centre[2])
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), z| {
                    (lo.min(z), hi.max(z))
                });
            // The front axle steers; with more than two axles (the
            // Stryker's four), those ahead of the middle.
            let steering = if found.len() > 4 {
                0.5 * (front + back)
            } else {
                front - 0.3
            };
            for (i, w) in found.iter().enumerate() {
                mark(i, &w.nodes);
            }
            found
                .iter()
                .map(|w| WheelSpec {
                    centre: Vec3::from(w.centre),
                    radius: w.radius,
                    width: w.width,
                    steers: w.centre[2] >= steering,
                    up: Vec3::Y,
                })
                .collect()
        } else if tracked {
            for w in found.iter().filter(|w| (0.1..=1.3).contains(&w.radius)) {
                mark(road_wheels.len(), &w.nodes);
                road_wheels.push((Vec3::from(w.centre), w.radius));
            }
            // Stand-ins, once the hull is known.
            Vec::new()
        } else {
            return None;
        };
        // Of the nodes turning with a wheel, only its round parts (tyre,
        // rim, hub) spin; the rest (a bike's fork and fender, a truck's
        // suspension arms) only steer with it (playtest 5: the chopper's
        // front fender and fork are its front tyre's parent and sibling).
        let axles: Vec<(Vec3, f32)> = if tracked {
            road_wheels.clone()
        } else {
            wheels.iter().map(|w| (w.centre, w.radius)).collect()
        };
        let reaches: Vec<Vec<vehicle::AxleReach>> = axles
            .iter()
            .map(|&(c, _)| vehicle::node_reach(model, c.to_array()))
            .collect();
        let node_rolls: Vec<bool> = node_wheel
            .iter()
            .enumerate()
            .map(|(k, w)| {
                let Some(w) = *w else { return true };
                reaches
                    .get(w)
                    .and_then(|r| r.iter().find(|a| usize::from(a.node) == k))
                    .is_none_or(|a| vehicle::rolls_with_wheel(a, axles[w].1))
            })
            .collect();
        let rest = (0..n)
            .map(|i| model.node_to_model(i as u16).unwrap_or(Mat4::IDENTITY))
            .collect();
        let mount = model.nodes.iter().position(|x| x.name_hash == TURRET_MOUNT);
        let turret: Vec<bool> = (0..n)
            .map(|k| {
                let mut at = Some(k as u16);
                for _ in 0..=n {
                    match at {
                        Some(c) if Some(usize::from(c)) == mount => return true,
                        Some(c) => at = model.nodes.get(usize::from(c)).and_then(|x| x.parent),
                        None => break,
                    }
                }
                false
            })
            .collect();
        let on_turret = |node: u16| turret.get(usize::from(node)).copied().unwrap_or(false);
        let boxes = if mount.is_some() {
            vehicle::node_boxes(model)
        } else {
            Vec::new()
        };
        // The turret part's own node sits where it turns (the M1A1's and
        // the Stryker's); some mounts sit away from it (the Stryker's is
        // at the hull's origin, off the ring). Without that node, a mount
        // off the turret turns it about the middle of its biggest part.
        let ring = model
            .nodes
            .iter()
            .enumerate()
            .find(|(i, n)| n.name_hash == TURRET && on_turret(*i as u16))
            .and_then(|(i, _)| model.node_to_model(i as u16))
            .map(|m| m.w_axis.truncate());
        let pivot = ring.or_else(|| {
            mount.and_then(|m| {
                let at = model.node_to_model(m as u16)?.w_axis.truncate();
                let b = boxes.iter().filter(|b| on_turret(b.node)).max_by(|a, b| {
                    let area = |b: &vehicle::NodeBox| (b.max[0] - b.min[0]) * (b.max[2] - b.min[2]);
                    area(a).total_cmp(&area(b))
                })?;
                let inside =
                    (b.min[0]..=b.max[0]).contains(&at.x) && (b.min[2]..=b.max[2]).contains(&at.z);
                (!inside).then(|| {
                    Vec3::new(
                        (b.min[0] + b.max[0]) * 0.5,
                        at.y,
                        (b.min[2] + b.max[2]) * 0.5,
                    )
                })
            })
        });
        // Of the turret's muzzles shown intact (not the wreck's), the one
        // reaching furthest forward: a tank's cannon, not the machine gun
        // on its commander's cupola.
        let hidden = model
            .states
            .as_ref()
            .map(|s| s.hidden(&model.nodes, false))
            .unwrap_or_default();
        let muzzle = model
            .nodes
            .iter()
            .enumerate()
            .filter(|(i, n)| {
                n.name_hash == GUN_MUZZLE
                    && on_turret(*i as u16)
                    && !hidden.get(*i).copied().unwrap_or(false)
            })
            .filter_map(|(i, _)| Some((i, model.node_to_model(i as u16)?.w_axis.truncate())))
            .max_by(|a, b| a.1.z.total_cmp(&b.1.z));
        // The gun: the intact one, on the turret.
        let gun_node = model.nodes.iter().enumerate().position(|(i, n)| {
            n.name_hash == GUN && on_turret(i as u16) && !hidden.get(i).copied().unwrap_or(false)
        });
        let under = |k: usize, top: usize| {
            let mut at = Some(k as u16);
            for _ in 0..=n {
                match at {
                    Some(c) if usize::from(c) == top => return true,
                    Some(c) => at = model.nodes.get(usize::from(c)).and_then(|x| x.parent),
                    None => break,
                }
            }
            false
        };
        let gun: Vec<bool> = (0..n)
            .map(|k| gun_node.is_some_and(|g| under(k, g)))
            .collect();
        let gun_pivot = gun_node
            .and_then(|g| model.node_to_model(g as u16))
            .map(|m| m.w_axis.truncate());
        let muzzle_on_gun = muzzle.is_some_and(|(i, _)| gun.get(i).copied().unwrap_or(false));
        // The hull: the intact parts off the turret. The turret's box:
        // its intact parts but the gun and anything as thin as an aerial.
        let intact = |node: u16| !hidden.get(usize::from(node)).copied().unwrap_or(false);
        let thin = |b: &vehicle::NodeBox| (b.max[0] - b.min[0]).max(b.max[2] - b.min[2]) < 0.2;
        let union = |boxes: &mut dyn Iterator<Item = &vehicle::NodeBox>| {
            boxes.fold(None, |acc: Option<(Vec3, Vec3)>, b| {
                let (lo, hi) = (Vec3::from(b.min), Vec3::from(b.max));
                Some(acc.map_or((lo, hi), |(a, z)| (a.min(lo), z.max(hi))))
            })
        };
        let hull = union(
            &mut boxes
                .iter()
                .filter(|b| !on_turret(b.node) && intact(b.node)),
        )
        .filter(|(lo, hi)| lo.is_finite() && hi.is_finite() && (*hi - *lo).min_element() > 0.3)
        .unwrap_or(bounds);
        let turret_box = union(&mut boxes.iter().filter(|b| {
            on_turret(b.node)
                && intact(b.node)
                && !gun.get(usize::from(b.node)).copied().unwrap_or(false)
                && !thin(b)
        }))
        .filter(|(lo, hi)| (*hi - *lo).min_element() > 0.2);
        if tracked {
            // On its six track hardpoints, as the 360 code drives it
            // (0x821A4A60), where its model has them (every tracked
            // template's does; tanktest), else on stand-ins.
            wheels = match track_hardpoints(model) {
                Some(h) => h
                    .iter()
                    .enumerate()
                    .map(|(i, &p)| WheelSpec {
                        centre: p + Vec3::Y * 0.45,
                        radius: 0.45,
                        width: 0.5,
                        steers: i < 2,
                        up: Vec3::Y,
                    })
                    .collect(),
                None => stand_ins(&road_wheels, hull),
            };
        }
        let muzzle = muzzle.map(|(_, at)| at).or_else(|| {
            let b = boxes
                .iter()
                .filter(|b| on_turret(b.node))
                .max_by(|a, b| a.max[2].total_cmp(&b.max[2]))?;
            Some(Vec3::new(
                (b.min[0] + b.max[0]) * 0.5,
                (b.min[1] + b.max[1]) * 0.5,
                b.max[2],
            ))
        });
        let elevation = if entry.kind == "tank" {
            (-8f32.to_radians(), 20f32.to_radians())
        } else {
            (-10f32.to_radians(), 45f32.to_radians())
        };
        let marker = |h| vehicle::marker(model, h).map(Vec3::from);
        let mass = match entry.kind.as_str() {
            "car" => 1400.0,
            "truck" | "van" => 3500.0,
            "bus" | "semi" => 9000.0,
            "apc" => 12_000.0,
            "tank" => 40_000.0,
            _ => 2000.0,
        };
        Some(Self {
            model: entry.model,
            kind: entry.kind.clone(),
            label: entry.label.clone(),
            node_names: model.nodes.iter().map(|x| x.name_hash).collect(),
            armed: Vec::new(),
            wheels,
            bounds,
            seat: marker(DRIVER_SEAT),
            door: marker(DRIVER_DOOR),
            seating: None,
            entrances: Vec::new(),
            tracked,
            road_wheels,
            rest,
            node_wheel,
            node_rolls,
            mass,
            turret,
            pivot,
            muzzle,
            gun,
            gun_pivot,
            muzzle_on_gun,
            elevation,
            hull,
            turret_box,
            tuning: VehicleTuning::default(),
            damage: crate::vehicle_damage::DamageModel::from_model(model).map(std::sync::Arc::new),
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
            rotors: if flies {
                vehicle::rotors(model)
                    .into_iter()
                    .map(|r| RotorSpec {
                        nodes: (0..n as u16).map(|i| r.nodes.contains(&i)).collect(),
                        blur: (0..n as u16).map(|i| r.blur.contains(&i)).collect(),
                        centre: Vec3::from(r.centre),
                        axis: Vec3::from(r.axis),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            tilts: Vec::new(),
            bomb_bay: None,
            node_parents: model.nodes.iter().map(|x| x.parent).collect(),
            aimers: Vec::new(),
            unarmed: false,
        })
    }

    /// With the weapons its template's armament `arm` mounts, each at
    /// its hardpoints' nodes.
    pub fn armed_with(
        mut self,
        arm: Option<&crate::weapons::Armament>,
        arms: &crate::weapons::Arms,
    ) -> Self {
        self.armed = arm.map_or_else(Vec::new, |a| {
            crate::weapons::mounted(a, arms, &self.node_names)
        });
        self
    }

    /// With its driver's seat and door where its template's seat data
    /// puts them ([`crate::seats`]), at those hardpoints' nodes. A point
    /// the data doesn't give, or whose node the model lacks, keeps the
    /// fixed model marker (Invented stand-in: those markers are the front
    /// right seat and door, see [`crate::seats`]).
    pub fn with_driver_points(mut self, points: Option<crate::seats::DriverPoints>) -> Self {
        let Some(p) = points else {
            return self;
        };
        let node = |hash: u32| {
            let i = self.node_names.iter().position(|&n| n == hash)?;
            self.rest.get(i).map(|m| m.w_axis.truncate())
        };
        let (seat, door) = (node(p.seat), p.door.and_then(node));
        self.seat = seat.or(self.seat);
        self.door = door.or(self.door);
        self
    }

    /// With its template's seats and entrances, each entrance placed at its
    /// hardpoint's node (one whose node the model lacks is left out).
    pub fn with_seating(
        mut self,
        seating: Option<std::sync::Arc<crate::seats::VehicleSeats>>,
    ) -> Self {
        let node = |hash: u32| {
            let i = self.node_names.iter().position(|&n| n == hash)?;
            self.rest.get(i).map(|m| m.w_axis.truncate())
        };
        self.entrances = seating.as_ref().map_or_else(Vec::new, |s| {
            s.entrances
                .iter()
                .filter_map(|e| Some((*e, node(e.hardpoint?)?)))
                .collect()
        });
        self.aimers = seating
            .as_ref()
            .map_or_else(Vec::new, |s| self.aimers_of(&s.turrets));
        self.seating = seating;
        self
    }

    /// Its `Turret` records other than the main turret's (whose yaw bone
    /// is the [`TURRET`] node the alpha already turns), as [`Aimer`]s on
    /// its model's nodes; a record none of whose bones the model has is
    /// left out.
    fn aimers_of(&self, records: &[crate::seats::TurretRecord]) -> Vec<Aimer> {
        let index = |hash: u32| self.node_names.iter().position(|&n| n == hash);
        let n = self.node_names.len();
        let under = |k: usize, top: Option<usize>| {
            let Some(top) = top else { return false };
            let mut at = Some(k as u16);
            for _ in 0..=n {
                match at {
                    Some(c) if usize::from(c) == top => return true,
                    Some(c) => at = self.node_parents.get(usize::from(c)).copied().flatten(),
                    None => break,
                }
            }
            false
        };
        let depth = |i: Option<usize>| {
            let mut d = 0;
            let mut at = i.map(|i| i as u16);
            while let Some(c) = at {
                d += 1;
                at = self.node_parents.get(usize::from(c)).copied().flatten();
                if d > n {
                    break;
                }
            }
            d
        };
        // The deepest first, so one mounted on another (a gun on a ring)
        // is moved on its mount's rest place before its mount moves it.
        let mut records: Vec<&crate::seats::TurretRecord> = records.iter().collect();
        records
            .sort_by_key(|r| std::cmp::Reverse(depth(r.bone_yaw.or(r.bone_pitch).and_then(index))));
        records
            .into_iter()
            .filter(|r| r.bone_yaw != Some(TURRET))
            .filter_map(|r| {
                let yaw = r.bone_yaw.and_then(index);
                let pitch = r.bone_pitch.and_then(index);
                if yaw.is_none() && pitch.is_none() {
                    return None;
                }
                let origin = |i: Option<usize>| {
                    i.and_then(|i| self.rest.get(i))
                        .map(|m| m.w_axis.truncate())
                };
                Some(Aimer {
                    record: *r,
                    yaw_nodes: (0..n).map(|k| under(k, yaw)).collect(),
                    pitch_nodes: (0..n).map(|k| under(k, pitch)).collect(),
                    yaw_pivot: origin(yaw),
                    pitch_pivot: origin(pitch),
                })
            })
            .collect()
    }

    /// The aimer seat `seat` (its `SeatLink` name) turns, by index into
    /// [`aimers`](Self::aimers).
    pub fn aimer_of_seat(&self, seat: u32) -> Option<usize> {
        let s = self.seating.as_ref()?;
        let name = s.seats.get(s.seat(seat)?)?.turret?;
        self.aimers.iter().position(|a| a.record.name == name)
    }

    /// Whether the main turret is turned from seat `seat` (`None`: from
    /// the driver's seat, as without seat data): the seat whose
    /// `ControllerTurret` names the record whose yaw bone is [`TURRET`];
    /// with no such record (or no seat data), the driver's.
    pub fn turns_main_turret(&self, seat: Option<u32>) -> bool {
        let Some(s) = self.seating.as_deref() else {
            return true;
        };
        let main = s
            .turrets
            .iter()
            .find(|r| r.bone_yaw == Some(TURRET))
            .map(|r| r.name);
        let index = match seat {
            Some(n) => s.seat(n),
            None => s.driver(),
        };
        let Some(i) = index else {
            return seat.is_none();
        };
        match main {
            Some(m) => s.seats[i].turret == Some(m),
            None => s.seats[i].driver,
        }
    }

    /// How the turrets under seat `seat` move whoever rides it, model
    /// space, with the main turret turned `turret` and each aimer at
    /// `aims`: a tank's cupola ring carries its gunner round.
    ///
    /// From the 360 code: a rider is linked to the seat's hardpoint and
    /// takes that node's whole transform each frame (`LinkPlace_Children`
    /// 0x8225D6E8). The turret the seat itself aims is left out: the seat
    /// idle turns the rider after it ([`crate::seat_aim`]).
    pub fn seat_carry(&self, seat: u32, turret: f32, aims: &[(f32, f32)]) -> Mat4 {
        let node = self.seating.as_deref().and_then(|s| {
            let hardpoint = s.seats.get(s.seat(seat)?)?.hardpoint?;
            self.node_names.iter().position(|&n| n == hardpoint)
        });
        let Some(n) = node else {
            return Mat4::IDENTITY;
        };
        let own = self.aimer_of_seat(seat);
        let mut m = Mat4::IDENTITY;
        for (j, (a, &(yaw, pitch))) in self.aimers.iter().zip(aims).enumerate() {
            if Some(j) != own {
                m = a.transform(n, yaw, pitch) * m;
            }
        }
        if self.turret.get(n).copied().unwrap_or(false) && !self.turns_main_turret(Some(seat)) {
            m = self.turret_transform(turret) * m;
        }
        m
    }
    /// Where node `i` is, model space, with the main turret turned
    /// `turret` and each aimer at `aims` (yaw, pitch).
    pub fn node_place(&self, i: usize, turret: f32, aims: &[(f32, f32)]) -> Option<Mat4> {
        let mut m = *self.rest.get(i)?;
        for (a, &(yaw, pitch)) in self.aimers.iter().zip(aims) {
            m = a.transform(i, yaw, pitch) * m;
        }
        if self.turret.get(i).copied().unwrap_or(false) {
            m = self.turret_transform(turret) * m;
        }
        Some(m)
    }

    /// How the node a weapon's muzzle flash is spawned at lies, model
    /// space, aimed as [`node_place`](Self::node_place) takes it:
    /// `hardpoint`'s (a name hash), else node `fallback`.
    pub fn flash_turn(
        &self,
        hardpoint: Option<u32>,
        fallback: Option<usize>,
        turret: f32,
        aims: &[(f32, f32)],
    ) -> Option<Quat> {
        let i = hardpoint
            .and_then(|h| self.node_names.iter().position(|&n| n == h))
            .or(fallback)?;
        Some(
            self.node_place(i, turret, aims)?
                .to_scale_rotation_translation()
                .1,
        )
    }

    /// Whether aimer `k` sits on the main turret (a tank's cupola gun),
    /// so turns with it too.
    fn aimer_on_turret(&self, k: usize) -> bool {
        let a = &self.aimers[k];
        (0..self.turret.len()).any(|i| {
            self.turret[i]
                && (a.yaw_nodes.get(i).copied().unwrap_or(false)
                    || a.pitch_nodes.get(i).copied().unwrap_or(false))
        })
    }

    /// The yaw and pitch, radians, that lay aimer `k` on `goal` (world
    /// space) with the vehicle at `body` and its main turret turned
    /// `turret`: about its yaw bone from straight ahead (model +z), then
    /// up from level about its pitch bone, as [`Aimer::transform`] moves
    /// them.
    pub fn aim_toward(&self, k: usize, body: Mat4, turret: f32, goal: Vec3) -> (f32, f32) {
        self.aim_in(k, self.aimer_frame(k, body, turret), goal)
    }

    /// What aimer `k` stands on: the vehicle at `body`, or its main turret.
    fn aimer_frame(&self, k: usize, body: Mat4, turret: f32) -> Mat4 {
        if self.aimer_on_turret(k) {
            body * self.turret_transform(turret)
        } else {
            body
        }
    }

    /// [`aim_toward`](Self::aim_toward) in `frame`.
    fn aim_in(&self, k: usize, frame: Mat4, goal: Vec3) -> (f32, f32) {
        let a = &self.aimers[k];
        let local = frame.inverse().transform_point3(goal);
        let yaw = a.yaw_pivot.map_or(0.0, |p| {
            let d = local - p;
            d.x.atan2(d.z)
        });
        // As seen with the mount turned back straight ahead.
        let unturned = a
            .yaw_pivot
            .map_or(local, |p| p + Quat::from_rotation_y(-yaw) * (local - p));
        let pitch = a.pitch_pivot.or(a.yaw_pivot).map_or(0.0, |p| {
            let d = unturned - p;
            d.y.atan2(d.with_y(0.0).length())
        });
        (yaw, pitch)
    }

    /// Steps aimer `k` `dt` seconds toward `goal` (world space;
    /// [`aim_toward`](Self::aim_toward), [`Aimer::step`]), and after it
    /// the turrets coupled to it ([`follow_turret`](Self::follow_turret)):
    /// the angles wanted of `k`. `aims` and `rates` are every aimer's.
    #[allow(clippy::too_many_arguments)]
    pub fn lay_aimer(
        &self,
        k: usize,
        aims: &mut [(f32, f32)],
        rates: &mut [f32],
        body: Mat4,
        turret: f32,
        goal: Vec3,
        dt: f32,
    ) -> (f32, f32) {
        let want = self.lay_one(k, aims, rates, body, turret, goal, dt);
        let name = self.aimers[k].record.name;
        self.follow_turret(name, aims, rates, body, turret, goal, dt);
        want
    }

    /// How the rings aimer `k` stands on are turned at `aims`, in what
    /// they stand on.
    ///
    /// From the 360 code: a turret's yaw is measured in the frame of its
    /// yaw bone's parent as posed (0x82274530), so a gun on a ring that
    /// has turned to the aim point comes back to straight ahead on it.
    fn ring_under(&self, k: usize, aims: &[(f32, f32)]) -> Mat4 {
        let a = &self.aimers[k];
        let Some(n) = a
            .record
            .bone_yaw
            .filter(|_| a.yaw_pivot.is_some())
            .and_then(|h| self.node_names.iter().position(|&x| x == h))
            .or_else(|| a.pitch_nodes.iter().position(|&p| p))
        else {
            return Mat4::IDENTITY;
        };
        // The deepest first, as they are kept; one that turns the same
        // bone is no ring under it.
        let mut m = Mat4::IDENTITY;
        for (j, (ring, &(yaw, _))) in self.aimers.iter().zip(aims).enumerate() {
            let same = a.yaw_pivot.is_some() && ring.record.bone_yaw == a.record.bone_yaw;
            if j != k && !same && ring.yaw_nodes[n] {
                m = ring.transform(n, yaw, 0.0) * m;
            }
        }
        m
    }

    #[allow(clippy::too_many_arguments)]
    fn lay_one(
        &self,
        k: usize,
        aims: &mut [(f32, f32)],
        rates: &mut [f32],
        body: Mat4,
        turret: f32,
        goal: Vec3,
        dt: f32,
    ) -> (f32, f32) {
        let a = &self.aimers[k];
        let frame = self.aimer_frame(k, body, turret) * self.ring_under(k, aims);
        let want = self.aim_in(k, frame, goal);
        aims[k] = a.step(aims[k], &mut rates[k], want, dt);
        want
    }

    /// Steps the turrets coupled to turret `name` (the main one's, or an
    /// aimer's), just stepped toward `goal`, each followed by those coupled
    /// to it.
    ///
    /// From the 360 code (`Turret_Step` 0x82275608): after its own step a
    /// turret with a slave gives it its aim point and steps it, by the
    /// slave's own limits and speed; or, with the coupling's `Type` not 0,
    /// copies its yaw and pitch down the chain (0x82275AA0).
    #[allow(clippy::too_many_arguments)]
    pub fn follow_turret(
        &self,
        name: u32,
        aims: &mut [(f32, f32)],
        rates: &mut [f32],
        body: Mat4,
        turret: f32,
        goal: Vec3,
        dt: f32,
    ) {
        let Some(s) = self.seating.as_deref() else {
            return;
        };
        let aimer = |name: u32| self.aimers.iter().position(|a| a.record.name == name);
        let mut at = name;
        // No longer than its couplings, should two name each other (the
        // Coanda's do not, on one template).
        for _ in 0..s.couplings.len() {
            let Some(c) = s.couplings.iter().find(|c| c.primary == at) else {
                return;
            };
            let Some(k) = aimer(c.slave) else { return };
            if c.copies {
                if let Some(from) = aimer(at) {
                    aims[k] = aims[from];
                }
            } else {
                self.lay_one(k, aims, rates, body, turret, goal, dt);
            }
            at = c.slave;
        }
    }

    /// The main turret's turn this update, its yaws on the hull: the yaw it
    /// wants, moved from `wanted` toward `goal` (world space) by at most
    /// `most`, and the yaw to ask its body for, which points along `now`
    /// with the gun at pitch `gun` ([`crate::turret_way`], whose `clear`
    /// takes points in the hull's space).
    ///
    /// From the 360 code (0x82274530 in `Turret_Step` 0x82275608): the aim
    /// point seen from the turret in the hull's frame, the nearer way round.
    #[allow(clippy::too_many_arguments)]
    pub fn turn_main_turret(
        &self,
        body: Mat4,
        goal: Vec3,
        now: f32,
        wanted: f32,
        gun: f32,
        most: f32,
        clear: &dyn Fn(Vec3, Vec3) -> bool,
    ) -> (f32, f32) {
        use crate::turret_way as tw;
        let Some(mount) = self.turret_mount() else {
            return (wanted, wanted);
        };
        let d = body.inverse().transform_point3(goal) - mount;
        let mut turn = (d.x.atan2(d.z) - wanted).rem_euclid(std::f32::consts::TAU);
        if turn > std::f32::consts::PI {
            turn -= std::f32::consts::TAU;
        }
        let wanted = wanted + turn.clamp(-most, most);
        let Some(muzzle) = self.muzzle else {
            return (wanted, wanted);
        };
        let sweep = tw::Sweep {
            pivot: mount,
            barrel: (muzzle - mount).length() - tw::BARREL_SLACK,
            back: self
                .turret_box
                .map_or(0.0, |(lo, hi)| (hi - lo).length() * tw::BACK_SHARE),
            pitch: (gun, gun),
        };
        (wanted, tw::pick(now, wanted, &sweep, clear).1)
    }

    /// The main turret's `Turret` record's name.
    pub fn main_turret_name(&self) -> Option<u32> {
        (self.seating.as_deref()?.turrets.iter())
            .find(|r| r.bone_yaw == Some(TURRET))
            .map(|r| r.name)
    }

    /// Which way the gun at node `node` points, model space, when one of
    /// its aimers moves it: straight ahead turned and tilted as those
    /// aimers' `aims` (a gun's, and its ring's), turned with the main
    /// turret too when on it. `None`: no aimer moves that node.
    pub fn barrel_of(&self, node: usize, turret: f32, aims: &[(f32, f32)]) -> Option<Vec3> {
        let on = |nodes: &[bool]| nodes.get(node).copied().unwrap_or(false);
        let mut d = Vec3::Z;
        let mut moved = None;
        // The deepest first ([`aimers`](Self::aimers)).
        for (k, a) in self.aimers.iter().enumerate() {
            let (yaw, pitch) = aims.get(k).copied().unwrap_or((0.0, 0.0));
            if on(&a.pitch_nodes) {
                d = Quat::from_rotation_x(-pitch) * d;
            }
            if on(&a.yaw_nodes) {
                d = Quat::from_rotation_y(yaw) * d;
            }
            if on(&a.pitch_nodes) || on(&a.yaw_nodes) {
                moved = Some(k);
            }
        }
        Some(if self.aimer_on_turret(moved?) {
            self.turret_transform(turret).transform_vector3(d)
        } else {
            d
        })
    }

    /// The place, model space, of its entrance named `name`.
    pub fn entrance_at(&self, name: u32) -> Option<Vec3> {
        self.entrances
            .iter()
            .find(|(e, _)| e.name == name)
            .map(|&(_, at)| at)
    }

    /// With its template's tuning: its mass and how far its gun tilts.
    /// The wheels its springs are at ([`spring_wheels`](Self::spring_wheels),
    /// else the model's).
    pub fn ground_wheels(&self) -> &[WheelSpec] {
        self.spring_wheels.as_deref().unwrap_or(&self.wheels)
    }

    /// With its springs at its template's `_CarWheel` nodes (0x8219B5A0,
    /// 0x8219EF90): each at its node's place, on the front axle unless its
    /// record says the back. Its spring runs along the node's own up (the code
    /// raises the node by the squeeze length along its matrix's second row,
    /// and casts and springs along that row, 0x8219F510): a chopper's front
    /// one is raked like its fork. A record whose node the model hasn't is left
    /// out; with none (or no records, or a tracked or wheelless vehicle)
    /// the model's wheels stay. Each takes the nearest model wheel's radius
    /// and width (the cast uses the template's radius, [`Springs`]).
    pub fn with_car_wheels(mut self, records: &[crate::tuning::CarWheel]) -> Self {
        if records.is_empty() || self.tracked || self.wheels.is_empty() {
            return self;
        }
        self.hang_on_steering_column(records);
        let wheels: Vec<WheelSpec> = records
            .iter()
            .filter_map(|r| {
                let i = self.node_names.iter().position(|&h| h == r.node)?;
                let rest = self.rest.get(i)?;
                let centre = rest.w_axis.truncate();
                let near = self.wheels.iter().min_by(|a, b| {
                    a.centre
                        .distance_squared(centre)
                        .total_cmp(&b.centre.distance_squared(centre))
                })?;
                Some(WheelSpec {
                    centre,
                    radius: near.radius,
                    width: near.width,
                    steers: !r.back,
                    up: rest.y_axis.truncate().normalize_or(Vec3::Y),
                })
            })
            .collect();
        let same = wheels.len() == self.wheels.len()
            && wheels.iter().all(|w| {
                self.wheels
                    .iter()
                    .any(|m| m.steers == w.steers && m.centre.distance(w.centre) < 0.05)
            });
        if same {
            for m in &mut self.wheels {
                let own = wheels.iter().filter(|w| w.steers == m.steers);
                if let Some(w) = own.min_by(|a, b| {
                    (a.centre.distance_squared(m.centre))
                        .total_cmp(&b.centre.distance_squared(m.centre))
                }) {
                    m.up = w.up;
                }
            }
        } else if !wheels.is_empty() {
            self.spring_wheels = Some(wheels.into());
        }
        self
    }

    /// Has a motorbike's handlebars, and all that hangs on them, turn with
    /// its front wheel. Its front record's `VisYawBone` is the node the
    /// original turns by the steering (0x824157E0, 0x82415908): on all seven
    /// ordinary motorbikes of the 360 data, and the sidecar's, the bars', two
    /// nodes above the tyre and off its axle, so finding the wheel by its
    /// shape stops short of it, at the fork.
    ///
    /// Only for a vehicle with one such record, whose node holds one wheel: a
    /// car's front wheels each have their own, on their axle.
    fn hang_on_steering_column(&mut self, records: &[crate::tuning::CarWheel]) {
        let mut yaws = (records.iter())
            .filter(|r| !r.back && r.yaw != 0)
            .filter_map(|r| self.node_names.iter().position(|&h| h == r.yaw));
        let (Some(yaw), None) = (yaws.next(), yaws.next()) else {
            return;
        };
        let under: Vec<usize> = (0..self.node_wheel.len())
            .filter(|&i| self.is_under(i, yaw))
            .collect();
        let mut wheels = under.iter().filter_map(|&i| self.node_wheel[i]);
        let Some(wheel) = wheels.next() else {
            return;
        };
        if wheels.any(|w| w != wheel) || !self.wheels.get(wheel).is_some_and(|w| w.steers) {
            return;
        }
        // A node past the end spins ([`node_rolls`](Self::node_rolls)).
        self.node_rolls.resize(self.node_wheel.len(), true);
        for i in under {
            if self.node_wheel[i].is_none() {
                self.node_wheel[i] = Some(wheel);
                self.node_rolls[i] = false;
            }
        }
    }

    /// Whether node `node` is `top` or hangs under it.
    fn is_under(&self, node: usize, top: usize) -> bool {
        let up = |i: &usize| Some(usize::from((*self.node_parents.get(*i)?)?));
        std::iter::successors(Some(node), up)
            .take(self.node_parents.len() + 1)
            .any(|i| i == top)
    }

    /// The node a motorbike's front wheel is steered by, when it is not on
    /// the wheel's axle: its handlebars, which hold the fork and wheel
    /// ([`with_car_wheels`](Self::with_car_wheels) hangs them on the wheel).
    pub fn steering_column(&self) -> Option<usize> {
        self.steered_nodes().into_iter().find(|&i| {
            let parent = self.node_parents.get(i).copied().flatten();
            let (Some(parent), Some(w)) = (parent, self.node_wheel[i]) else {
                return false;
            };
            let off = (self.rest[i].w_axis.truncate() - self.wheels[w].centre).with_x(0.0);
            // On the axle as the wheels are found (`wheels_from_boxes`).
            let slack = 0.1 * self.wheels[w].radius + 0.02;
            !self.spins(i)
                && self.node_wheel.get(usize::from(parent)) != Some(&Some(w))
                && off.length() > slack
                && (0..self.node_wheel.len())
                    .any(|k| k != i && self.spins(k) && self.is_under(k, i))
        })
    }

    pub fn tuned(mut self, tuning: Option<VehicleTuning>) -> Self {
        let Some(t) = tuning else {
            return self;
        };
        self.tuning = t;
        // Its landing search's outer height tolerance, from its rotors'
        // hardpoints where its template gives none
        // ([`crate::tuning::PilotTuning::landing_outer`]).
        if let Some(p) = self.tuning.pilot.as_mut() {
            let (names, rest) = (&self.node_names, &self.rest);
            p.outer_height = p.landing_outer(|h| {
                let i = names.iter().position(|&n| n == h)?;
                rest.get(i).map(|m| m.w_axis.y)
            });
        }
        if let Some(m) = t.mass {
            self.mass = m;
        }
        if let Some(turret) = t.turret {
            self.elevation = turret.pitch;
        }
        self
    }

    /// With its model's intact chassis body ([`Chassis::of`] its resident
    /// asset `base`) and that body's shapes (`model`'s).
    pub fn with_chassis(mut self, model: &Model<'_>, base: &[u8]) -> Self {
        use crate::collision_layers as layers;
        self.chassis = Chassis::of(base);
        let (shapes, hull, material) = chassis_shapes(model, base);
        self.material = material;
        // The gun on a body of its own when its parts have one, hinged to
        // the turret's (0x82275974); the turret's body then without it.
        let gun_shapes = turret_shapes(model, base, &self.gun);
        self.gun_body = match turret_mass(base, &self.gun) {
            Some(mass) if !gun_shapes.is_empty() && self.gun_pivot.is_some() => Some(GunBody {
                shapes: gun_shapes.into(),
                mass,
            }),
            _ => None,
        };
        let turret: Vec<bool> = if self.gun_body.is_some() {
            let on_gun = |i: usize| self.gun.get(i).copied().unwrap_or(false);
            self.turret
                .iter()
                .enumerate()
                .map(|(i, &t)| t && !on_gun(i))
                .collect()
        } else {
            self.turret.clone()
        };
        self.turret_shapes = turret_shapes(model, base, &turret).into();
        self.turret_mass = turret_mass(base, &turret);
        if self.turret_mass.is_none() {
            self.gun_body = None;
        }
        self.wreck = wreck_body(model, base);
        // Every vehicle collides by its chassis's shapes alone, as the 360
        // code builds it (0x8216BC08): its hull set when it has one, else
        // all of them (a trailer's wheels' shapes too). No record field
        // changes that.
        let _ = hull;
        let on = |pick: &dyn Fn(u32) -> bool| {
            (shapes.iter().enumerate())
                .filter(|(_, (_, layer))| pick(*layer))
                .map(|(i, _)| i)
                .collect()
        };
        self.path_unseen = on(&|l| !layers::seen_by(layers::PATH_MASK, l));
        self.bumpers = on(&|l| l == layers::BUMPER_LAYER);
        self.shapes = shapes.into_iter().map(|(v, _)| v).collect();
        self.walk = std::sync::Arc::new(if self.is_boat() {
            chassis_walk(model, base)
        } else {
            Walk::default()
        });
        self
    }

    /// Whether node `node` spins with its wheel (not just steers with it,
    /// or stays put).
    pub fn spins(&self, node: usize) -> bool {
        self.node_wheel.get(node).copied().flatten().is_some()
            && self.node_rolls.get(node).copied().unwrap_or(true)
    }

    /// The nodes that steer with its front wheels: the wheels, and a bike's
    /// fork and handlebars. None on tracks.
    pub fn steered_nodes(&self) -> Vec<usize> {
        let steers = |w: usize| !self.tracked && self.wheels.get(w).is_some_and(|w| w.steers);
        (self.node_wheel.iter().enumerate())
            .filter(|(_, w)| w.is_some_and(steers))
            .map(|(i, _)| i)
            .collect()
    }

    /// Each wheel's steering and spin (`Physics::vehicle_wheels`, in
    /// [`ground_wheels`](Self::ground_wheels)' order) in the order of the
    /// [`wheels`](Self::wheels) it is drawn with. A bike (or a sidecar
    /// motorcycle, by its [`steering_column`](Self::steering_column)) whose springs are at
    /// its template's own nodes has them in its records' order, so its front
    /// wheel and fork could be given the back wheel's: each takes the
    /// nearest on its own axle. Any other vehicle's are as they come.
    fn drawn_wheels(&self, wheels: &[(f32, f32)]) -> Vec<(f32, f32)> {
        let ordered = || self.is_bike() || self.steering_column().is_some();
        let Some(springs) = self.spring_wheels.as_deref().filter(|_| ordered()) else {
            return wheels.to_vec();
        };
        (self.wheels.iter())
            .map(|w| {
                (springs.iter().zip(wheels))
                    .min_by(|(a, _), (b, _)| {
                        let far = |s: &WheelSpec| s.centre.distance_squared(w.centre);
                        (a.steers != w.steers)
                            .cmp(&(b.steers != w.steers))
                            .then(far(a).total_cmp(&far(b)))
                    })
                    .map_or((0.0, 0.0), |(_, &turn)| turn)
            })
            .collect()
    }

    /// Whether it rides on two wheels in line (a motorbike): it is held
    /// upright and leans into its turns.
    pub fn is_bike(&self) -> bool {
        self.wheels.len() == 2
    }

    /// Whether it is a helicopter: it flies and has no wheels.
    pub fn is_helicopter(&self) -> bool {
        self.kind == HELICOPTER
    }

    /// Tilts its tilting parts by `angle` radians about their pivots (do
    /// it after [`spin_rotors`](Self::spin_rotors), so a rotor spins
    /// about its own tilted axis).
    pub fn tilt_parts(&self, nodes: &mut [Mat4], angle: f32) {
        for t in &self.tilts {
            let turn = Mat4::from_translation(t.pivot)
                * Mat4::from_axis_angle(t.axis, angle)
                * Mat4::from_translation(-t.pivot);
            for (m, &on) in nodes.iter_mut().zip(&t.nodes) {
                if on {
                    *m = turn * *m;
                }
            }
        }
    }

    /// Spins its rotors' nodes in `nodes` (as [`posed_nodes`] gives them)
    /// `angle` radians about their hubs.
    ///
    /// [`posed_nodes`]: Self::posed_nodes
    pub fn spin_rotors(&self, nodes: &mut [Mat4], angle: f32) {
        for r in &self.rotors {
            let turn = Mat4::from_translation(r.centre)
                * Mat4::from_axis_angle(r.axis, angle)
                * Mat4::from_translation(-r.centre);
            for (m, &on) in nodes.iter_mut().zip(&r.nodes) {
                if on {
                    *m = turn * *m;
                }
            }
        }
    }

    /// Hides in `nodes` the rotor parts not shown at rotor speed `speed`
    /// ([`rotor_shows`]): a hidden node's transform is collapsed to a point.
    pub fn show_rotors(&self, nodes: &mut [Mat4], speed: f32) {
        let (blur, blades) = rotor_shows(speed);
        for r in &self.rotors {
            for ((m, &on), &is_blur) in nodes.iter_mut().zip(&r.nodes).zip(&r.blur) {
                if on && !(if is_blur { blur } else { blades }) {
                    *m = Mat4::ZERO;
                }
            }
        }
    }

    /// Swings doors in `nodes` (as [`posed_nodes`] gives them): each
    /// `(node name hash, axis, angle)` turns its node `angle` radians about
    /// `axis` in the node's own frame ([`crate::vehicle_door::swung`]), and
    /// every node under it with it.
    ///
    /// [`posed_nodes`]: Self::posed_nodes
    pub fn swing_doors(&self, nodes: &mut [Mat4], doors: &[(u32, Vec3, f32)]) {
        for &(bone, axis, angle) in doors {
            let Some(i) = self.node_names.iter().position(|&n| n == bone) else {
                continue;
            };
            let Some(&at) = nodes.get(i) else { continue };
            let turn = at * Mat4::from_axis_angle(axis, angle) * at.inverse();
            for (j, m) in nodes.iter_mut().enumerate() {
                let mut up = Some(j as u16);
                while let Some(n) = up {
                    if usize::from(n) == i {
                        *m = turn * *m;
                        break;
                    }
                    up = self.node_parents.get(usize::from(n)).copied().flatten();
                }
            }
        }
    }

    /// Whether it is a boat: it floats ([`Physics::set_water`]) and has
    /// no wheels.
    ///
    /// [`Physics::set_water`]: crate::Physics::set_water
    pub fn is_boat(&self) -> bool {
        self.kind == BOAT
    }

    /// Whether it is a `_CarPhysicsV2`, the 360's physics kind 2 (bikes
    /// too): on wheels, and no tank, boat, helicopter or jet.
    pub fn is_car(&self) -> bool {
        !self.tracked && !self.is_boat() && !self.is_helicopter() && !self.wheels.is_empty()
    }

    /// What kind of target it is to a soldier: the kind of its physics
    /// (0x822F4178), so by its template's record where it has one. In the
    /// 360's data a ZBD2000 and an M113 have a tank's (`_TankPhysics`);
    /// the port may drive such a one on its model's wheels, as a car
    /// ([`is_car`](Self::is_car)). Without a record, by how it drives.
    pub fn target_kind(&self) -> crate::ai_mover::TargetKind {
        use crate::ai_mover::TargetKind;
        if self.is_helicopter() {
            TargetKind::Helicopter
        } else if self.is_boat() {
            TargetKind::Boat
        } else if self.tuning.tank.is_some() {
            TargetKind::Tank
        } else if self.tuning.handling.is_some() || self.is_car() {
            TargetKind::Car
        } else if self.tracked {
            TargetKind::Tank
        } else {
            TargetKind::Other
        }
    }

    /// Whether its turret's gun fires shells: a tank's, or one its
    /// template fires slower than [`CANNON_RATE`] (the Stryker's), not a
    /// machine gun. Not a helicopter whose driver's seat has mounts of its
    /// own: its slowest gun is its rocket pods, which leave their own
    /// hardpoints as every mount does (inferred: the 360's HUD and trigger
    /// take the weapon her seat names, 0x8228EAE8, 0x8242E7A0; that a
    /// turret and a slow weapon make a cannon is the port's own rule).
    pub fn cannon(&self) -> bool {
        let driver = m2_assets::name_hash("seat_driver");
        if self.is_helicopter() && self.armed.iter().any(|m| m.seat == driver) {
            return false;
        }
        self.muzzle.is_some()
            && (self.kind == "tank"
                || self
                    .tuning
                    .gun
                    .is_some_and(|g| g.rate_of_fire < CANNON_RATE))
    }

    /// The frame a seat's turret camera holds its limits about, in the
    /// vehicle's space: the rest transform of turret record `turret`'s
    /// `BoneYaw` node (its `BonePitch` node when it has no yaw bone),
    /// relative to its parent. `None` when the vehicle has no such record
    /// or node.
    ///
    /// From the 360 code: the turret camera's update (0x824C9198) finds
    /// the node (+0x688) by name in the vehicle's skeleton (0x82429658)
    /// and reads its transform from the skeleton's node table
    /// (0x824296C0: `{position, rotation, scale}`, 0x30 bytes a node),
    /// made a matrix (0x82424E60) and put on the vehicle's world matrix.
    /// The limits (0x824C95F0) are about that frame's yaw and pitch.
    /// The table is the skeleton's rest pose: 0x824296C0 reads it at
    /// `*(skeleton + 4) + 0x14` (0x30 bytes a node), through the shared
    /// skeleton definition that holds the node names, while the instance's
    /// pose is written elsewhere (`Pose_SetBoneByName` 0x82426EE0, into the
    /// instance's second block at 0x20 bytes a node). So the turret's own
    /// turn is not in it.
    pub fn camera_base(&self, turret: u32) -> Option<Mat4> {
        let record = self
            .seating
            .as_deref()?
            .turrets
            .iter()
            .find(|r| r.name == turret)?;
        let node = record.bone_yaw.or(record.bone_pitch)?;
        let i = self.node_names.iter().position(|&n| n == node)?;
        let at = *self.rest.get(i)?;
        let parent = self
            .node_parents
            .get(i)
            .copied()
            .flatten()
            .and_then(|p| self.rest.get(usize::from(p)).copied());
        Some(parent.map_or(at, |p| p.inverse() * at))
    }

    /// Where the turret turns about, model space: its pivot, or its
    /// mount (its first node's origin).
    pub fn turret_mount(&self) -> Option<Vec3> {
        self.pivot.or_else(|| {
            self.turret
                .iter()
                .zip(&self.rest)
                .find(|(on, _)| **on)
                .map(|(_, m)| m.w_axis.truncate())
        })
    }

    /// How the turret's nodes move with the turret turned `turret`
    /// radians (anticlockwise from above): about the pivot, or its mount.
    pub fn turret_transform(&self, turret: f32) -> Mat4 {
        self.turret_mount().map_or(Mat4::IDENTITY, |at| {
            Mat4::from_translation(at) * Mat4::from_rotation_y(turret) * Mat4::from_translation(-at)
        })
    }

    /// How the gun's nodes tilt with it raised `gun` radians (down is
    /// negative), with the turret straight ahead: about its pivot.
    pub fn gun_tilt(&self, gun: f32) -> Mat4 {
        self.gun_pivot.map_or(Mat4::IDENTITY, |at| {
            // Models face +z: a turn about x by -gun lifts the muzzle.
            Mat4::from_translation(at) * Mat4::from_rotation_x(-gun) * Mat4::from_translation(-at)
        })
    }

    /// Whether it has no gun to fire at all: no weapon linked and no main
    /// gun of its own, whatever muzzle its model has.
    pub fn gunless(&self) -> bool {
        self.unarmed && self.tuning.gun.is_none()
    }

    /// Whether it shows a gun's crosshair: a seat of it fires a weapon, or
    /// it has a muzzle and a gun for it ([`Self::gunless`]).
    pub fn has_gun(&self) -> bool {
        !self.armed.is_empty() || (self.muzzle.is_some() && !self.gunless())
    }

    /// Where the muzzle is, and which way the gun points, model space,
    /// with the turret turned `turret` and the gun raised `gun` radians.
    pub fn muzzle_pose(&self, turret: f32, gun: f32) -> Option<(Vec3, Vec3)> {
        let muzzle = self.muzzle?;
        let tilt = if self.muzzle_on_gun {
            self.gun_tilt(gun)
        } else {
            Mat4::IDENTITY
        };
        let m = self.turret_transform(turret) * tilt;
        Some((
            m.transform_point3(muzzle),
            m.transform_vector3(Vec3::Z).normalize_or(Vec3::Z),
        ))
    }

    /// Height of the model's origin above the ground when its wheels rest
    /// on it.
    pub fn ride_height(&self) -> f32 {
        self.wheels
            .iter()
            .map(|w| w.radius - w.centre.y)
            .fold(f32::MIN, f32::max)
            .max(-self.bounds.0.y)
    }

    /// Where the vehicle rests facing `yaw` (radians, as
    /// [`Quat::from_rotation_y`] turns it) with its origin over `at`: on
    /// the plane that best fits the ground under its wheels (its hull's
    /// corners, without three wheels to stand on), tilted to it, with the
    /// lowest wheel touching. `ground` gives the ground's height under a
    /// point; `None` (nothing there, or not loaded yet) under a wheel
    /// gives `None`.
    pub fn rest_on(
        &self,
        at: Vec3,
        yaw: f32,
        ground: impl Fn(Vec3) -> Option<f32>,
    ) -> Option<Rest> {
        let turn = Quat::from_rotation_y(yaw);
        let (lo, hi) = self.bounds;
        let on_ground = |p: Vec3| ground(at + turn * Vec3::new(p.x, 0.0, p.z));
        // Where it touches: the wheels' bottoms, else the hull's corners.
        let wheels: Vec<Vec3> = self
            .wheels
            .iter()
            .map(|w| w.centre - Vec3::Y * w.radius)
            .collect();
        let corners = [(lo.x, lo.z), (hi.x, lo.z), (lo.x, hi.z), (hi.x, hi.z)]
            .map(|(x, z)| Vec3::new(x, lo.y, z));
        let feet = |points: &[Vec3]| -> Option<Vec<(Vec3, f32)>> {
            points.iter().map(|&p| Some((p, on_ground(p)?))).collect()
        };
        let under_wheels = feet(&wheels)?;
        let (touch, (a, b, c)) = match fit_plane(&under_wheels) {
            Some(plane) => (under_wheels, plane),
            None => {
                let touch = feet(&corners)?;
                let plane = fit_plane(&touch)?;
                (touch, plane)
            }
        };
        // The plane is h = a + b x + c z across the footprint.
        let normal = Vec3::new(-b, 1.0, -c).normalize();
        let rotation = turn * Quat::from_rotation_arc(Vec3::Y, normal);
        let y = touch
            .iter()
            .map(|&(p, h)| h - (rotation * p).y)
            .fold(f32::MIN, f32::max);
        // The ground under the footprint, on a grid, against the plane.
        let mut bumps = 0.0f32;
        for i in 0..=2 {
            for j in 0..=4 {
                let x = lo.x + (hi.x - lo.x) * i as f32 / 2.0;
                let z = lo.z + (hi.z - lo.z) * j as f32 / 4.0;
                if let Some(h) = on_ground(Vec3::new(x, 0.0, z)) {
                    bumps = bumps.max(h - (a + b * x + c * z));
                }
            }
        }
        Some(Rest {
            position: Vec3::new(at.x, y, at.z),
            rotation,
            slope: normal.angle_between(Vec3::Y),
            bumps,
        })
    }

    /// Node matrices (model space) with each wheel steered by `steer` and
    /// spun by `spin` radians about its centre (`wheels`, as
    /// `Physics::vehicle_wheels` gives them; a tracked vehicle's road
    /// wheels rolled `rolled` metres instead), the turret turned `turret`
    /// radians (anticlockwise from above) about its mount, and its gun
    /// raised `gun` radians.
    pub fn posed_nodes(
        &self,
        wheels: &[(f32, f32)],
        rolled: f32,
        turret: f32,
        gun: f32,
    ) -> Vec<Mat4> {
        self.posed_nodes_aimed(wheels, rolled, turret, gun, &[])
    }

    /// [`posed_nodes`](Self::posed_nodes) with each of its
    /// [`aimers`](Self::aimers) turned and tilted as `aims` (yaw, pitch;
    /// one missing stays straight ahead).
    pub fn posed_nodes_aimed(
        &self,
        wheels: &[(f32, f32)],
        rolled: f32,
        turret: f32,
        gun: f32,
        aims: &[(f32, f32)],
    ) -> Vec<Mat4> {
        let about = |centre: Vec3, steer: f32, spin: f32| {
            Mat4::from_translation(centre)
                * Mat4::from_rotation_y(steer)
                * Mat4::from_rotation_x(spin)
                * Mat4::from_translation(-centre)
        };
        // Each wheel spun and steered (its round parts), and only steered
        // (the parts beside it: see `node_rolls`).
        let column = self.steering_column();
        let turns: Vec<(Mat4, Mat4)> = if self.tracked {
            self.road_wheels
                .iter()
                .map(|&(centre, radius)| (about(centre, 0.0, rolled / radius), Mat4::IDENTITY))
                .collect()
        } else {
            self.wheels
                .iter()
                .zip(self.drawn_wheels(wheels))
                .enumerate()
                .map(|(k, (w, (steer, spin)))| {
                    let steer = if w.steers { steer } else { 0.0 };
                    // Steered by its handlebars: they turn about their own
                    // y axis where they stand, the fork and wheel with them.
                    if let Some(c) = column.filter(|&c| self.node_wheel[c] == Some(k)) {
                        let (at, axis) = (self.rest[c].w_axis, self.rest[c].y_axis);
                        let at = at.truncate();
                        let axis = axis.truncate().normalize_or(Vec3::Y);
                        let turn = Mat4::from_translation(at)
                            * Mat4::from_axis_angle(axis, steer)
                            * Mat4::from_translation(-at);
                        return (turn * about(w.centre, 0.0, spin), turn);
                    }
                    (about(w.centre, steer, spin), about(w.centre, steer, 0.0))
                })
                .collect()
        };
        let aim = self.turret_transform(turret);
        let tilt = self.gun_tilt(gun);
        self.rest
            .iter()
            .zip(&self.node_wheel)
            .enumerate()
            .map(|(i, (&m, w))| {
                let m = match w.and_then(|i| turns.get(i)) {
                    Some(&(spun, steered)) => {
                        if self.node_rolls.get(i).copied().unwrap_or(true) {
                            spun * m
                        } else {
                            steered * m
                        }
                    }
                    None => m,
                };
                let m = self
                    .aimers
                    .iter()
                    .zip(aims)
                    .fold(m, |m, (a, &(yaw, pitch))| a.transform(i, yaw, pitch) * m);
                let m = if self.gun.get(i).copied().unwrap_or(false) {
                    tilt * m
                } else {
                    m
                };
                if self.turret.get(i).copied().unwrap_or(false) {
                    aim * m
                } else {
                    m
                }
            })
            .collect()
    }

    /// Whether node `node`, under the handlebars `column`, is on the branch
    /// that holds the wheel: the fork, and all under it.
    fn on_fork(&self, node: usize, column: usize) -> bool {
        (0..self.node_wheel.len())
            .filter(|&k| self.node_parents.get(k) == Some(&Some(column as u16)))
            .filter(|&fork| self.is_under(node, fork))
            .any(|fork| (0..self.node_wheel.len()).any(|k| self.spins(k) && self.is_under(k, fork)))
    }

    /// Moves each wheel's nodes (from [`posed_nodes`](Self::posed_nodes))
    /// up its spring ([`WheelSpec::up`]) by `lift` metres, in wheel order
    /// (`Physics::vehicle_wheel_lift`), so it follows the ground as the
    /// body rides up and down on its springs. The original's drawn wheel
    /// moves along the same line (`CarWheel_Place`, 0x8219F7C0), a leaning
    /// one too. A motorbike's handlebars stay: the original moves the fork
    /// under them (`VisPosBone`, 0x82415908). A tracked vehicle's
    /// road wheels stay put: its made-up wheels aren't drawn.
    pub fn lift_wheels(&self, nodes: &mut [Mat4], lift: &[f32]) {
        if self.tracked {
            return;
        }
        let column = self.steering_column();
        for (i, (n, w)) in nodes.iter_mut().zip(&self.node_wheel).enumerate() {
            if column.is_some_and(|c| self.is_under(i, c) && !self.on_fork(i, c)) {
                continue;
            }
            if let Some((&by, w)) = w.and_then(|i| lift.get(i).zip(self.wheels.get(i))) {
                *n = Mat4::from_translation(w.up * by) * *n;
            }
        }
    }
}

/// The plane `h = a + b x + c z` closest (least squares) to `points`'
/// heights over their x and z; `None` unless there are three or more of
/// them spanning an area (none at all: a boat, which has no wheels).
fn fit_plane(points: &[(Vec3, f32)]) -> Option<(f32, f32, f32)> {
    if points.len() < 3 {
        return None;
    }
    let mut m = Mat3::ZERO;
    let mut r = Vec3::ZERO;
    for &(p, h) in points {
        let v = Vec3::new(1.0, p.x, p.z);
        m += Mat3::from_cols(v * v.x, v * v.y, v * v.z);
        r += v * h;
    }
    // About the product of the spreads in x and z (variances, m^2).
    let n = points.len() as f32;
    let spread = m.determinant();
    if spread.is_nan() || spread < 1e-3 * n * n * n {
        return None;
    }
    let s = m.inverse() * r;
    s.is_finite().then_some((s.x, s.y, s.z))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rotors_show_blades_slow_and_blur_fast() {
        assert_eq!(rotor_shows(0.0), (false, true));
        assert_eq!(rotor_shows(0.3), (false, true));
        assert_eq!(rotor_shows(0.5), (true, true));
        assert_eq!(rotor_shows(0.9), (true, false));
        assert_eq!(rotor_shows(1.0), (true, false));
    }

    #[test]
    fn rotors_turn_with_the_rotor_speed() {
        // Full speed: 30 rad/s, so a sixtieth turns half a radian.
        assert!((rotor_angle(0.0, 1.0, 1.0 / 60.0) - 0.5).abs() < 1e-6);
        // Half speed, half as far; a still rotor stands.
        assert!((rotor_angle(1.0, 0.5, 0.1) - 2.5).abs() < 1e-6);
        assert_eq!(rotor_angle(2.0, 0.0, 0.1), 2.0);
        // Wrapped to a turn.
        let a = rotor_angle(6.0, 1.0, 0.1);
        assert!((a - (9.0 - std::f32::consts::TAU)).abs() < 1e-5, "{a}");
    }

    // 0x822749E8: her turret's wanted pitch is blended by min(0.2 d, 1),
    // d the aim point's distance ahead of the muzzle.
    #[test]
    fn her_turret_barely_dips_at_what_is_close_to_its_muzzle() {
        assert!((close_aim(0.4, 0.0, 2.5) - 0.2).abs() < 1e-6, "half way");
        assert_eq!(close_aim(0.4, 0.1, 5.0), 0.4);
        assert_eq!(close_aim(0.4, 0.1, 80.0), 0.4);
        assert_eq!(close_aim(-0.3, 0.1, -1.0), 0.1, "behind: stays");
    }

    // A SAM box's muzzle nodes lie on their backs (the LAV III AD's
    // `hp_barreltip`s: +Y to the rear), so its back blast, along the
    // effect's +Y, leaves behind it, not upwards.
    #[test]
    fn a_flash_lies_as_the_node_its_weapon_names() {
        let mut s = m151();
        s.node_names = vec![1, 0x6a0f_405b];
        s.aimers.clear();
        s.rest = vec![Mat4::IDENTITY; 2];
        s.rest[1] = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let turn = s.flash_turn(Some(0x6a0f_405b), Some(0), 0.0, &[]).unwrap();
        assert!((turn * Vec3::Y).distance(Vec3::NEG_Z) < 1e-5);
        // A node the model lacks: the one the round left from; else none.
        let rest = s.flash_turn(Some(7), Some(0), 0.0, &[]).unwrap();
        assert!((rest * Vec3::Y).distance(Vec3::Y) < 1e-5);
        assert!(s.flash_turn(Some(7), None, 0.0, &[]).is_none());
    }

    // A released turret goes back to straight ahead at its yaw speed and
    // pitch spring, then rests (Turret_Step 0x82275608, flag 0x20).
    #[test]
    fn a_released_turret_turns_back_to_centre_and_rests() {
        let s = m151();
        let a = &s.aimers[0];
        let r = |d: f32| d.to_radians();
        let (mut aim, mut rate) = ((r(50.0), r(20.0)), 0.0);
        let dt = 1.0 / 60.0;
        let mut steps = 0;
        while !a.centre(&mut aim, &mut rate, dt) {
            steps += 1;
            assert!(steps < 600, "{aim:?}");
        }
        // 50 degrees at 100 a second is half a second (30 steps); the
        // pitch spring settles under 1e-4 rad/s by about 1.6 s (96).
        assert!((90..=110).contains(&steps), "{steps}");
        assert!(aim.0.abs() < 1e-6 && aim.1.abs() < 1e-3, "{aim:?}");
    }

    // The 360's pitch spring (0x822749E8): a 10 degree rise from rest is
    // 59% done after 0.25 s at 60 Hz, and never overshoots.
    #[test]
    fn a_turret_pitch_rises_by_the_360s_spring_without_overshoot() {
        let want = 10f32.to_radians();
        let (mut pitch, mut rate) = (0.0, 0.0);
        let dt = 1.0 / 60.0;
        let mut most = 0.0f32;
        for step in 1..=600 {
            pitch = super::pitch_spring(pitch, &mut rate, want, dt);
            most = most.max(pitch);
            if step == 15 {
                let done = pitch / want;
                assert!((done - 0.59).abs() < 0.01, "{done}");
            }
        }
        assert!(most <= want + 1e-6, "{most}");
        assert!((pitch - want).abs() < 1e-5);
    }

    use super::*;
    use m2_assets::name_hash;

    // An emplaced gun's tripod (the VZ MG's model df3b2fd1): body, the
    // yaw bone 0.5 m up, the pitch bone 0.75 m over that, the weapon's
    // hardpoint 0.3 m ahead of it, and the seat link behind the body.
    // Turned, the hardpoint swings about the yaw bone and the seat stays;
    // tilted up, the hardpoint rises about the pitch bone.
    #[test]
    fn an_emplaced_guns_turret_turns_its_mount_not_its_seat() {
        use crate::anim::{Local, Skeleton};
        let at = |x: f32, y: f32, z: f32| Local {
            translation: Vec3::new(x, y, z),
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
        };
        let skeleton = Skeleton {
            name_hashes: vec![1, 0xc9f1_61f3, 0x5e99_f424, 0x59db_5579, 0x1b81_94a7],
            parents: vec![None, Some(0), Some(1), Some(2), Some(0)],
            rest: vec![
                at(0.0, 0.0, 0.0),
                at(0.0, 0.5, 0.0),
                at(0.0, 0.75, 0.0),
                at(0.0, 0.0, 0.3),
                at(0.0, 0.0, -0.85),
            ],
            inverse_bind: vec![Mat4::IDENTITY; 5],
        };
        let record = crate::seats::TurretRecord {
            name: 0x2afe_1fa8,
            bone_yaw: Some(0xc9f1_61f3),
            bone_pitch: Some(0x5e99_f424),
            yaw: (-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2),
            yaw_speed: 2.0943952,
            pitch: (-0.34906584, std::f32::consts::FRAC_PI_6),
            pitch_speed: 2.0943952,
        };
        let aimer = Aimer::of_skeleton(record, &skeleton).unwrap();
        assert_eq!(aimer.yaw_nodes, [false, true, true, true, false]);
        assert_eq!(aimer.pitch_nodes, [false, false, true, true, false]);
        let rest = skeleton.model_matrices(&skeleton.rest_pose());
        let place = |nodes: &[Mat4], i: usize| nodes[i].w_axis.truncate();
        // A quarter turn: the hardpoint from ahead (+z) to the side (+x).
        let turned = aimer.pose(&rest, std::f32::consts::FRAC_PI_2, 0.0);
        assert!((place(&turned, 3) - Vec3::new(0.3, 1.25, 0.0)).length() < 1e-5);
        assert_eq!(place(&turned, 4), Vec3::new(0.0, 0.0, -0.85));
        // Tilted up 30 degrees: the hardpoint rises in front of its bone.
        let up = aimer.pose(&rest, 0.0, std::f32::consts::FRAC_PI_6);
        let p = place(&up, 3);
        assert!(
            (p - Vec3::new(0.0, 1.25 + 0.15, 0.3 * 0.866_025_4)).length() < 1e-4,
            "{p}"
        );
        // Stepped toward a want past its limits: the yaw at its speed, the
        // pitch by the spring toward its upper limit, never past it.
        let mut rate = 0.0;
        let (yaw, pitch) = aimer.step((0.0, 0.0), &mut rate, (3.0, 1.0), 0.5);
        assert!((yaw - 2.0943952 * 0.5).abs() < 1e-5);
        assert!(
            pitch > 0.0 && pitch < std::f32::consts::FRAC_PI_6,
            "{pitch}"
        );
        let mut aim = (yaw, pitch);
        for _ in 0..600 {
            aim = aimer.step(aim, &mut rate, (3.0, 1.0), 1.0 / 60.0);
        }
        assert!((aim.1 - std::f32::consts::FRAC_PI_6).abs() < 1e-5);
        // A model without either bone has none.
        let bare = crate::seats::TurretRecord {
            bone_yaw: Some(7),
            bone_pitch: None,
            ..record
        };
        assert!(Aimer::of_skeleton(bare, &skeleton).is_none());
    }

    #[test]
    fn a_tank_stands_on_its_tracks_not_under_its_gun() {
        // The AMX-30's road wheels: five a side; its gun reaches 3 m past
        // the bow, which the model's bounds include and its hull doesn't.
        let road: Vec<(Vec3, f32)> = [2.233, 1.198, 0.164, -0.870, -1.905]
            .iter()
            .flat_map(|&z| {
                [
                    (Vec3::new(-1.371, 0.423, z), 0.352),
                    (Vec3::new(1.371, 0.423, z), 0.352),
                ]
            })
            .collect();
        let hull = (Vec3::new(-1.8, 0.0, -3.3), Vec3::new(1.8, 1.5, 3.3));
        let w = stand_ins(&road, hull);
        assert_eq!(w.len(), 4);
        for (k, (x, z, steers)) in [
            (-1.371, 2.233, true),
            (1.371, 2.233, true),
            (-1.371, -1.905, false),
            (1.371, -1.905, false),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(
                (w[k].centre.x - x).abs() < 1e-4 && (w[k].centre.z - z).abs() < 1e-4,
                "{:?}",
                w[k]
            );
            assert!((w[k].centre.y - (w[k].radius)).abs() < 1e-4, "{:?}", w[k]);
            assert_eq!(w[k].steers, steers);
        }
        // Without road wheels: under the hull's corners.
        let w = stand_ins(&[], hull);
        assert!(
            w.iter()
                .all(|w| w.centre.z.abs() < 3.3 && w.centre.x.abs() < 1.8)
        );
    }

    #[test]
    fn a_template_sets_the_mass_and_how_far_the_gun_tilts() {
        use crate::tuning::TurretTuning;
        let t = VehicleTuning {
            mass: Some(32_000.0),
            turret: Some(TurretTuning {
                main: true,
                yaw_speed: 1.0,
                yaw_accel: 20.0,
                pitch: (-0.14, 0.44),
                pitch_speed: 1.0,
                pitch_accel: 20.0,
                yaw: None,
            }),
            ..VehicleTuning::default()
        };
        let s = spec().tuned(Some(t));
        assert_eq!(s.mass, 32_000.0);
        assert_eq!(s.elevation, (-0.14, 0.44));
        assert_eq!(spec().tuned(None), spec());
    }

    #[test]
    fn the_driver_sits_and_gets_out_where_the_seat_data_says() {
        use crate::seats::DriverPoints;
        // The Valiant's nodes (round PR3): its fixed markers, the front
        // right seat and door, at -x; the data's driver seat and door at +x.
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.4));
        let mut s = spec();
        s.node_names = vec![0xd6eb_e292, 0x688c_4858, 0xd721_fc8c, 0x8869_e876];
        s.rest = vec![at(-0.42), at(-1.7), at(0.42), at(1.7)];
        s.seat = Some(Vec3::new(-0.42, 0.0, 0.4));
        s.door = Some(Vec3::new(-1.7, 0.0, 0.4));
        let data = DriverPoints {
            seat: 0xd721_fc8c,
            door: Some(0x8869_e876),
        };
        let d = s.clone().with_driver_points(Some(data));
        assert_eq!(d.seat, Some(Vec3::new(0.42, 0.0, 0.4)));
        assert_eq!(d.door, Some(Vec3::new(1.7, 0.0, 0.4)));
        // No seat data, or a node the model lacks: the fixed markers stay.
        assert_eq!(s.clone().with_driver_points(None), s);
        let missing = DriverPoints {
            seat: 7,
            door: Some(8),
        };
        assert_eq!(s.clone().with_driver_points(Some(missing)), s);
    }

    fn spec() -> VehicleSpec {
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
            rest: vec![
                Mat4::IDENTITY,
                Mat4::from_translation(Vec3::new(-0.9, 0.35, 1.4)),
            ],
            node_wheel: vec![None, Some(0)],
            node_rolls: Vec::new(),
            mass: 1400.0,
            turret: vec![false, false],
            pivot: None,
            muzzle: None,
            gun: vec![false, false],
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
            tuning: VehicleTuning::default(),
        }
    }

    /// A trailer's fake wheel (`BoneCtrlFakeWheel`, `crate::fake_wheel`):
    /// node 2 its start and suspension bone, 3 its wheel bone under it, 4
    /// a bolt on the wheel 0.3 m forward of its hub. Over a 0.15 m step it
    /// rises 0.15 m, the wheel and bolt with it; it turns the wheel (and
    /// bolt) about the wheel's x axis, but not a wheel the model already
    /// rolls.
    #[test]
    fn a_fake_wheel_moves_its_suspension_bone_to_the_ground_and_turns_its_wheel() {
        use crate::fake_wheel::{FakeWheel, FakeWheelRecord, pose};
        let mut s = spec();
        s.node_names = vec![0, 1, 2, 3, 4];
        let hub = Vec3::new(0.9, 0.4, -2.0);
        s.rest.extend([
            Mat4::from_translation(hub),
            Mat4::from_translation(hub),
            Mat4::from_translation(hub + Vec3::Z * 0.3),
        ]);
        s.node_wheel.extend([None, None, None]);
        s.node_parents = vec![None, Some(0), Some(0), Some(2), Some(3)];
        let record = FakeWheelRecord {
            start: 2,
            suspension: 2,
            wheel: 3,
            radius: 0.4,
            length: 0.4,
            max_expansion_speed: 0.0,
        };
        let mut w = FakeWheel::bind(&record, &s).expect("its start bone");
        assert_eq!(w.top, hub + Vec3::Y * 0.2);
        // Settled on ground 0.15 m above where it was authored to stand.
        for _ in 0..90 {
            w.settle(Some(0.2 + 0.4 - 0.15), 0.0, 1.0 / 30.0);
        }
        let mut nodes = s.posed_nodes(&[(0.0, 0.0); 4], 0.0, 0.0, 0.0);
        pose(&s, &[w], &mut nodes);
        let at = |n: &Mat4| n.w_axis.truncate();
        assert!(at(&nodes[2]).distance(hub + Vec3::Y * 0.15) < 1e-3);
        assert!(at(&nodes[3]).distance(hub + Vec3::Y * 0.15) < 1e-3);
        assert!(at(&nodes[4]).distance(hub + Vec3::new(0.0, 0.15, 0.3)) < 1e-3);
        // A quarter turn about x takes the bolt from forward to down.
        w.spin = std::f32::consts::FRAC_PI_2;
        let mut nodes = s.posed_nodes(&[(0.0, 0.0); 4], 0.0, 0.0, 0.0);
        pose(&s, &[w], &mut nodes);
        let bolt = at(&nodes[4]) - at(&nodes[3]);
        assert!(bolt.distance(Vec3::new(0.0, -0.3, 0.0)) < 1e-3, "{bolt}");
        // The model's own wheel (node 1) already rolls: not turned again.
        let own = FakeWheel {
            suspension: None,
            wheel: Some(1),
            ..w
        };
        let mut nodes = s.posed_nodes(&[(0.0, 0.0); 4], 0.0, 0.0, 0.0);
        let before = nodes[1];
        pose(&s, &[own], &mut nodes);
        assert_eq!(nodes[1], before);
    }

    /// An M151 (MG) as its data has it (round seat-turrets): the gunner's
    /// `ControllerTurret` names turret edac857b (yaw -70..70, pitch
    /// -30..30, 100 degrees a second), whose yaw bone c9f161f3 holds the
    /// pitch bone 5e99f424, which holds the gun's hardpoint. The driver
    /// aims nothing. Nodes: 0 root, 1 the wheel, 2 the pintle (yaw), 3 the
    /// gun (pitch), 4 its hardpoint, 0.8 m ahead of the gun's trunnion.
    fn m151() -> VehicleSpec {
        use crate::seats::{Seat, TurretRecord, VehicleSeats};
        let mut s = spec();
        s.node_names = vec![0, 1, 0xc9f1_61f3, 0x5e99_f424, 7];
        s.rest.extend([
            Mat4::from_translation(Vec3::new(0.0, 1.5, -1.0)),
            Mat4::from_translation(Vec3::new(0.0, 1.8, -1.0)),
            Mat4::from_translation(Vec3::new(0.0, 1.8, -0.2)),
        ]);
        s.node_wheel.extend([None, None, None]);
        s.turret = vec![false; 5];
        s.gun = vec![false; 5];
        s.node_parents = vec![None, Some(0), Some(0), Some(2), Some(3)];
        let seat = |name: &str, driver: bool, turret: Option<u32>| Seat {
            name: name_hash(name),
            hardpoint: None,
            driver,
            gunner: !driver,
            hijackable: true,
            player_use: true,
            toss_speed: -1.0,
            min_ditch_speed: 5.0,
            die_action: Default::default(),
            rows: Vec::new(),
            links: Vec::new(),
            turret,
            flags: Default::default(),
            camera: None,
        };
        let r = |d: f32| d.to_radians();
        let seating = VehicleSeats {
            seats: vec![
                seat("seat_driver", true, None),
                seat("seat_gunner", false, Some(0xedac_857b)),
            ],
            entrances: Vec::new(),
            turrets: vec![TurretRecord {
                name: 0xedac_857b,
                bone_yaw: Some(0xc9f1_61f3),
                bone_pitch: Some(0x5e99_f424),
                yaw: (r(-70.0), r(70.0)),
                yaw_speed: r(100.0),
                pitch: (r(-30.0), r(30.0)),
                pitch_speed: r(100.0),
            }],
            couplings: Vec::new(),
            doors: Vec::new(),
        };
        s.with_seating(Some(std::sync::Arc::new(seating)))
    }

    // #1526: the tank's turret stayed by the hull's heading on a slope. Only
    // a turret held back looks for a way round, and never stops for it.
    #[test]
    fn the_main_turret_turns_to_the_aim_point_whatever_stands_round_it() {
        let mut s = m151();
        s.pivot = Some(Vec3::new(0.0, 1.5, 0.0));
        s.muzzle = Some(Vec3::new(0.0, 1.5, 4.0));
        // Nose up 20 degrees, the aim point to the hull's left.
        let body = Mat4::from_rotation_x(-20f32.to_radians());
        let goal = body.transform_point3(Vec3::new(30.0, 1.5, 0.0));
        let blocked = |_: Vec3, _: Vec3| false;
        let (mut yaw, step) = (0.0, 1.0f32.to_radians());
        for _ in 0..100 {
            let (wanted, asked) = s.turn_main_turret(body, goal, yaw, yaw, 0.0, step, &blocked);
            assert_eq!(wanted, asked);
            assert!((wanted - yaw).abs() <= step + 1e-5);
            yaw = asked;
        }
        assert!((yaw.to_degrees() - 90.0).abs() < 0.1, "{yaw}");
        // Held 60 degrees short of it by something in between.
        let left = |a: Vec3, b: Vec3| ((a + b) * 0.5).x < 2.0 || ((a + b) * 0.5).z < 0.5;
        let now = 30f32.to_radians();
        let (wanted, asked) = s.turn_main_turret(body, goal, now, yaw, 0.0, step, &left);
        assert!((wanted - yaw).abs() < 1e-3);
        assert!((asked - (now - crate::turret_way::LONG_STEP)).abs() < 1e-4);
    }

    /// The M151 with its gun's yaw given to a second `Turret` record, as a
    /// tank's cupola has it: the gunner's only tilts, and the ring is
    /// coupled to it.
    fn ringed(copies: bool) -> VehicleSpec {
        use crate::seats::TurretCoupling;
        let s = m151();
        let mut seating = s.seating.as_deref().unwrap().clone();
        let mut ring = seating.turrets[0];
        seating.turrets[0].bone_yaw = None;
        ring.name = 0xf6e3_8b9c;
        ring.bone_pitch = None;
        ring.yaw = (-std::f32::consts::PI, std::f32::consts::PI);
        seating.turrets.push(ring);
        seating.couplings = vec![TurretCoupling {
            primary: 0xedac_857b,
            slave: ring.name,
            copies,
        }];
        s.with_seating(Some(std::sync::Arc::new(seating)))
    }

    // The AMX30's gunner faced ahead while the ring under her seat turned.
    #[test]
    fn a_ring_carries_the_seat_on_it_round() {
        let seat = name_hash("seat_gunner");
        let on = |spec: VehicleSpec, node: usize| {
            let mut seating = spec.seating.as_deref().unwrap().clone();
            let i = seating.seat(seat).unwrap();
            seating.seats[i].hardpoint = Some(spec.node_names[node]);
            spec.with_seating(Some(std::sync::Arc::new(seating)))
        };
        let s = ringed(false);
        let k = s.aimer_of_seat(seat).unwrap();
        let ring = 1 - k;
        let n = s.aimers[ring].yaw_nodes.iter().position(|&y| y).unwrap();
        let pivot = s.aimers[ring].yaw_pivot.unwrap();
        let s = on(s, n);
        let mut aims = vec![(0.0, 0.0); 2];
        aims[k] = (0.0, 0.2);
        aims[ring] = (1.5, 0.0);
        let m = s.seat_carry(seat, 0.0, &aims);
        let ahead = m.transform_vector3(Vec3::Z);
        assert!((ahead.x.atan2(ahead.z) - 1.5).abs() < 1e-4, "{ahead}");
        assert!((m.transform_point3(pivot) - pivot).length() < 1e-4);
        // The gun her seat aims itself moves only her pose, not her seat.
        let j = m151();
        let k = j.aimer_of_seat(seat).unwrap();
        let n = j.aimers[k].yaw_nodes.iter().position(|&y| y).unwrap();
        let j = on(j, n);
        let mut aims = vec![(0.0, 0.0); j.aimers.len()];
        aims[k] = (0.7, 0.1);
        assert_eq!(j.seat_carry(seat, 0.0, &aims), Mat4::IDENTITY);
    }

    // The gun trucks' guns turn on a ring that turns too: each went the
    // whole way to the aim point, so the barrel ended up far past it.
    #[test]
    fn a_gun_with_its_own_yaw_on_a_ring_points_at_the_goal() {
        let mut s = ringed(false);
        let k = s.aimer_of_seat(name_hash("seat_gunner")).unwrap();
        let ring = 1 - k;
        // The gun's own yaw bone, under the ring's: the node it tilts.
        let bone = s.aimers[k].pitch_nodes.iter().position(|&p| p).unwrap();
        let a = &mut s.aimers[k];
        a.record.bone_yaw = Some(s.node_names[bone]);
        a.record.yaw = (-std::f32::consts::FRAC_PI_4, std::f32::consts::FRAC_PI_4);
        a.yaw_nodes = a.pitch_nodes.clone();
        a.yaw_pivot = a.pitch_pivot;
        assert!(s.aimers[ring].record.bone_yaw != s.aimers[k].record.bone_yaw);
        let goal = Vec3::new(20.0, 4.8, -1.0);
        let (mut aims, mut rates) = (vec![(0.0, 0.0); 2], vec![0.0; 2]);
        for _ in 0..1200 {
            s.lay_aimer(
                k,
                &mut aims,
                &mut rates,
                Mat4::IDENTITY,
                0.0,
                goal,
                1.0 / 60.0,
            );
        }
        let barrel = s.barrel_of(4, 0.0, &aims).unwrap();
        let to = (goal - s.aimers[k].pitch_pivot.unwrap()).normalize();
        assert!(barrel.dot(to) > 0.999, "{barrel} {to} {aims:?}");
        assert!(aims[k].0.abs() < 0.05, "{aims:?}");
    }
    // #1527: the AMX30's gunner's gun stayed straight ahead. Its ring turns
    // after the same point, at its own 100 degrees a second.
    #[test]
    fn a_gun_s_ring_coupled_to_it_turns_after_what_it_aims_at() {
        let s = ringed(false);
        assert_eq!(s.aimers.len(), 2);
        let k = s.aimer_of_seat(name_hash("seat_gunner")).unwrap();
        assert!(s.aimers[k].yaw_pivot.is_none());
        let (mut aims, mut rates) = (vec![(0.0, 0.0); 2], vec![0.0; 2]);
        // 20 m to her right and behind, 3 m up.
        let goal = Vec3::new(20.0, 4.8, -1.0);
        let mut lay = |n: u32| {
            for _ in 0..n {
                s.lay_aimer(
                    k,
                    &mut aims,
                    &mut rates,
                    Mat4::IDENTITY,
                    0.0,
                    goal,
                    1.0 / 60.0,
                );
            }
            (aims.clone(), s.barrel_of(4, 0.0, &aims).unwrap())
        };
        let ring = 1 - k;
        let (a, _) = lay(30);
        assert!((a[ring].0.to_degrees() - 50.0).abs() < 0.5, "{a:?}");
        let (a, barrel) = lay(300);
        assert!((a[ring].0.to_degrees() - 90.0).abs() < 0.5, "{a:?}");
        let to = (goal - Vec3::new(0.0, 1.8, -1.0)).normalize();
        assert!(barrel.dot(to) > 0.999, "{barrel} {to}");
        // Coupled by copying, the slave has the angles themselves.
        let s = ringed(true);
        let (mut aims, mut rates) = (vec![(0.0, 0.0); 2], vec![0.0; 2]);
        s.lay_aimer(
            k,
            &mut aims,
            &mut rates,
            Mat4::IDENTITY,
            0.0,
            goal,
            1.0 / 60.0,
        );
        assert_eq!(aims[0], aims[1]);
    }

    #[test]
    fn a_gunner_seat_turns_its_own_turret_and_the_driver_none() {
        let s = m151();
        assert_eq!(s.aimers.len(), 1);
        let a = &s.aimers[0];
        // The pintle turns itself, the gun and its hardpoint; the gun tilts
        // with its hardpoint; the body and wheel stay.
        assert_eq!(a.yaw_nodes, [false, false, true, true, true]);
        assert_eq!(a.pitch_nodes, [false, false, false, true, true]);
        assert_eq!(s.aimer_of_seat(name_hash("seat_gunner")), Some(0));
        assert_eq!(s.aimer_of_seat(name_hash("seat_driver")), None);
        // No record turns the main turret's node: the driver's seat turns
        // it (the old rule), the gunner's does not.
        assert!(s.turns_main_turret(Some(name_hash("seat_driver"))));
        assert!(!s.turns_main_turret(Some(name_hash("seat_gunner"))));
        // Turned a quarter left, the hardpoint 0.8 m ahead of the pivot
        // swings to its left (+x), and the pose agrees with node_place.
        let quarter = std::f32::consts::FRAC_PI_2;
        let posed = s.posed_nodes_aimed(&[(0.0, 0.0); 4], 0.0, 0.0, 0.0, &[(quarter, 0.0)]);
        let tip = posed[4].w_axis.truncate();
        assert!(tip.abs_diff_eq(Vec3::new(0.8, 1.8, -1.0), 1e-4), "{tip}");
        let placed = s.node_place(4, 0.0, &[(quarter, 0.0)]).unwrap();
        assert!(placed.abs_diff_eq(posed[4], 1e-5));
        // Tilted up, the tip rises.
        let up = s.posed_nodes_aimed(&[(0.0, 0.0); 4], 0.0, 0.0, 0.0, &[(0.0, 0.5)]);
        assert!(up[4].w_axis.y > 1.8 + 0.3);
        assert!(
            up[2].abs_diff_eq(s.rest[2], 1e-6),
            "the pintle doesn't tilt"
        );
    }

    #[test]
    fn a_turret_camera_is_held_about_its_turret_node_at_rest() {
        let mut s = m151();
        let turret = 0xedac_857b;
        // The pintle (the record's BoneYaw), relative to its parent.
        let base = s.camera_base(turret).unwrap();
        assert!(base.abs_diff_eq(s.rest[0].inverse() * s.rest[2], 1e-6));
        // On a hull pitched 0.2 rad nose up and turned 0.5 rad, the base
        // is the hull's yaw and pitch: the limits ride with its slope.
        let hull = Mat4::from_rotation_y(0.5) * Mat4::from_rotation_x(-0.2);
        let (yaw, pitch) = crate::pad_camera::turret_base(hull * base);
        assert!(
            (yaw - 0.5).abs() < 1e-5 && (pitch - 0.2).abs() < 1e-5,
            "{yaw} {pitch}"
        );
        assert_eq!(s.camera_base(0x1234_5678), None, "no such record");
        // With no yaw bone, the pitch bone's.
        let mut seating = (**s.seating.as_ref().unwrap()).clone();
        seating.turrets[0].bone_yaw = None;
        s.seating = Some(std::sync::Arc::new(seating));
        let pitch_node = s.camera_base(turret).unwrap();
        assert!(pitch_node.abs_diff_eq(s.rest[2].inverse() * s.rest[3], 1e-6));
    }

    #[test]
    fn aimed_at_a_point_the_gun_points_at_it() {
        let s = m151();
        let body = Mat4::from_translation(Vec3::new(10.0, 0.0, 20.0));
        // Up and to the left, within the pintle's arc.
        let goal = Vec3::new(10.0 + 6.0, 1.8 + 3.0, 20.0 - 1.0 + 8.0);
        let aim = s.aim_toward(0, body, 0.0, goal);
        let barrel = s.barrel_of(4, 0.0, &[aim]).unwrap();
        let tip = body.transform_point3(s.node_place(4, 0.0, &[aim]).unwrap().w_axis.truncate());
        let pivot = body.transform_point3(Vec3::new(0.0, 1.8, -1.0));
        assert!(barrel.angle_between(goal - pivot) < 1e-4);
        assert!((tip - pivot).angle_between(goal - pivot) < 1e-4);
        assert_eq!(s.barrel_of(1, 0.0, &[aim]), None, "the wheel is no gun");
    }

    #[test]
    fn an_aimer_keeps_to_its_arc_and_speed_and_a_ring_takes_the_short_way() {
        let s = m151();
        let a = &s.aimers[0];
        let r = |d: f32| d.to_radians();
        // A second at 100 degrees a second gets no further than 70 left.
        // Its pitch springs most of the way to its 30 degree lower limit.
        let mut rate = 0.0;
        let (yaw, pitch) = a.step((0.0, 0.0), &mut rate, (r(120.0), r(-80.0)), 1.0);
        assert!((yaw - r(70.0)).abs() < 1e-5);
        assert!(
            pitch < r(-28.0) && pitch >= r(-30.0),
            "{}",
            pitch.to_degrees()
        );
        // A tenth of a second turns 10 degrees.
        let (yaw, _) = a.step((0.0, 0.0), &mut 0.0, (r(60.0), 0.0), 0.1);
        assert!((yaw - r(10.0)).abs() < 1e-5);
        // All the way round: from 170 to -170 is 20 degrees through 180.
        let mut ring = a.clone();
        ring.record.yaw = (r(-180.0), r(180.0));
        let (yaw, _) = ring.step((r(170.0), 0.0), &mut 0.0, (r(-170.0), 0.0), 1.0);
        assert!((yaw - r(190.0)).abs() < 1e-4, "{}", yaw.to_degrees());
    }

    #[test]
    fn the_main_turrets_record_is_left_to_the_main_turret() {
        use crate::seats::VehicleSeats;
        let mut s = m151();
        let mut main = s.seating.as_ref().unwrap().turrets[0];
        main.name = name_hash("main_turret");
        main.bone_yaw = Some(TURRET);
        let mut seating = VehicleSeats::clone(s.seating.as_ref().unwrap());
        seating.turrets.push(main);
        seating.seats[1].turret = Some(main.name);
        s = s.with_seating(Some(std::sync::Arc::new(seating)));
        assert_eq!(s.aimers.len(), 1, "only the pintle's");
        assert!(s.turns_main_turret(Some(name_hash("seat_gunner"))));
        assert!(!s.turns_main_turret(Some(name_hash("seat_driver"))));
    }

    #[test]
    fn a_fender_steers_with_its_wheel_but_does_not_spin() {
        // Node 1 is the front-left tyre; node 2 a fender over it, turning
        // with the same wheel but not round about its axle.
        let mut s = spec();
        let centre = Vec3::new(-0.9, 0.35, 1.4);
        let fender = centre + Vec3::new(0.0, 0.4, 0.1);
        s.rest.push(Mat4::from_translation(fender));
        s.node_wheel.push(Some(0));
        s.node_rolls = vec![true, true, false];
        s.turret.push(false);
        s.gun.push(false);
        assert!(s.spins(1) && !s.spins(2) && !s.spins(0));
        let (steer, spin) = (0.3, 1.0);
        let mut wheels = [(0.0, spin); 4];
        wheels[0].0 = steer;
        let posed = s.posed_nodes(&wheels, 0.0, 0.0, 0.0);
        let turned = |m: Mat4| m.to_scale_rotation_translation().1;
        let both = Quat::from_rotation_y(steer) * Quat::from_rotation_x(spin);
        assert!(turned(posed[1]).angle_between(both) < 1e-4);
        assert!(
            turned(posed[2]).angle_between(Quat::from_rotation_y(steer)) < 1e-4,
            "the fender only steers"
        );
        // Steered about the wheel's centre: it stays above the tyre.
        let at = posed[2].w_axis.truncate();
        let want = centre + Quat::from_rotation_y(steer) * (fender - centre);
        assert!(at.abs_diff_eq(want, 1e-5), "{at}");
        // A rear wheel's fender stays put.
        s.node_wheel[2] = Some(2);
        let posed = s.posed_nodes(&wheels, 0.0, 0.0, 0.0);
        assert!(posed[2].abs_diff_eq(s.rest[2], 1e-5));
    }

    /// A motorbike as the Scooter is built: raked bars (1) off the axle, a
    /// lamp (4) and the fork (2) on them, the tyre (3) on the fork, and the
    /// back tyre (5). Its wheels are found by their shape, which reaches the
    /// fork; only its front record names the bars. They turn about their own
    /// leaning axis where they stand, all on them too, and the spring moves
    /// the fork and tyre but not them.
    #[test]
    fn a_motorbikes_bars_turn_as_its_front_record_names_them() {
        let wheel = |z: f32| WheelSpec {
            centre: Vec3::new(0.0, 0.29, z),
            radius: 0.25,
            width: 0.12,
            steers: z > 0.0,
            up: Vec3::Y,
        };
        let mut s = spec();
        s.wheels = vec![wheel(0.8), wheel(-0.6)];
        s.node_names = vec![0x10, 0x11, 0x12, 0x13, 0x14, 0x15];
        s.node_parents = vec![None, Some(0), Some(1), Some(2), Some(1), Some(0)];
        let rake = Mat4::from_rotation_x(-0.55);
        s.rest = [
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::new(0.0, 0.61, 0.6)) * rake,
            Mat4::from_translation(Vec3::new(0.0, 0.29, 0.8)) * rake,
            Mat4::from_translation(Vec3::new(0.0, 0.29, 0.8)),
            Mat4::from_translation(Vec3::new(0.0, 0.9, 0.5)),
            Mat4::from_translation(Vec3::new(0.0, 0.29, -0.6)),
        ]
        .to_vec();
        s.node_wheel = vec![None, None, Some(0), Some(0), None, Some(1)];
        s.node_rolls = vec![true, true, false, true, true, true];
        s.turret = vec![false; 6];
        s.gun = vec![false; 6];
        let record = |node, yaw, back| crate::tuning::CarWheel { node, yaw, back };
        let front = record(0x12, 0x11, false);
        let back = record(0x15, 0x14, true);
        let s = s.with_car_wheels(&[front, back]);
        assert_eq!(s.steering_column(), Some(1), "the bars");
        assert_eq!(s.steered_nodes(), [1, 2, 3, 4]);
        assert!(s.spins(3) && s.spins(5));
        assert!(!s.spins(1) && !s.spins(2) && !s.spins(4));
        let axis = s.rest[1].y_axis.truncate();
        for steer in [0.6f32, -0.6] {
            let mut posed = s.posed_nodes(&[(steer, 1.0), (0.0, 1.0)], 0.0, 0.0, 0.0);
            let turned = |i: usize| posed[i] * s.rest[i].inverse();
            let want = Mat4::from_axis_angle(axis, steer);
            for i in [1, 2, 4] {
                let (_, got, _) = turned(i).to_scale_rotation_translation();
                assert!(got.angle_between(Quat::from_mat4(&want)) < 1e-3, "{i}");
            }
            let at = |m: Mat4| m.w_axis.truncate();
            assert!(at(posed[1]).distance(at(s.rest[1])) < 1e-5, "in place");
            // Left positive: the tyre's front goes to the left, +x.
            assert!(turned(2).transform_vector3(Vec3::Z).x * steer > 0.0);
            // The tyre stays as far from the bars as it was.
            let far = |a: Mat4, b: Mat4| at(a).distance(at(b));
            assert!((far(posed[3], posed[1]) - far(s.rest[3], s.rest[1])).abs() < 1e-5);
            assert!(posed[5].transform_vector3(Vec3::X).distance(Vec3::X) < 1e-5);
            // On its springs.
            let still = posed.clone();
            s.lift_wheels(&mut posed, &[0.1, 0.0]);
            for (i, up) in [(1, 0.0), (2, 0.1), (3, 0.1), (4, 0.0)] {
                assert!((far(posed[i], still[i]) - up).abs() < 1e-5, "{i}");
            }
        }
        // A car's front records name one each, on their own axles.
        let mut car = s.clone();
        car.node_wheel = vec![None, None, Some(0), Some(0), None, Some(1)];
        let two = car.clone().with_car_wheels(&[front, front, back]);
        assert_eq!(two.node_wheel, car.node_wheel);
    }

    /// A bike whose template's records put its springs off its drawn wheels,
    /// the back one first: its front wheel still gets the front's steering.
    /// Posed, the fork and handlebars turn with it, both ways, and the back
    /// wheel does not. In the drawn wheels' own order, or on a car, nothing
    /// changes.
    #[test]
    fn a_bikes_front_wheel_is_drawn_with_the_front_springs_steering() {
        let mut s = spec();
        let wheel = |z: f32, steers: bool| WheelSpec {
            centre: Vec3::new(0.0, 0.3, z),
            radius: 0.3,
            width: 0.15,
            steers,
            up: Vec3::Y,
        };
        let (front, back) = ((0.4, 1.0), (0.0, 2.0));
        s.wheels = vec![wheel(0.7, true), wheel(-0.75, false)];
        assert_eq!(s.drawn_wheels(&[front, back]), [front, back]);
        s.spring_wheels = Some(vec![wheel(-0.65, false), wheel(0.6, true)].into());
        assert_eq!(s.drawn_wheels(&[back, front]), [front, back]);
        s.spring_wheels = Some(vec![wheel(0.6, true), wheel(-0.65, false)].into());
        assert_eq!(s.drawn_wheels(&[front, back]), [front, back]);
        assert_eq!(s.steered_nodes(), [1]);
        // Node 1 the front tyre, 2 the fork, 3 the bars, 4 the back tyre.
        s.rest = [
            [0.0; 3],
            [0.0, 0.3, 0.7],
            [0.0, 0.6, 0.6],
            [0.0, 1.0, 0.4],
            [0.0, 0.3, -0.75],
        ]
        .map(|at| Mat4::from_translation(Vec3::from(at)))
        .to_vec();
        s.node_wheel = vec![None, Some(0), Some(0), Some(0), Some(1)];
        s.node_rolls = vec![true, true, false, false, true];
        s.turret = vec![false; 5];
        s.gun = vec![false; 5];
        s.spring_wheels = Some(vec![wheel(-0.65, false), wheel(0.6, true)].into());
        for steer in [0.4f32, -0.4] {
            let posed = s.posed_nodes(&[(0.0, 2.0), (steer, 1.0)], 0.0, 0.0, 0.0);
            // By each node's axle, which rolling leaves alone.
            let turned = |i: usize| {
                let x = posed[i].transform_vector3(Vec3::X);
                (-x.z).atan2(x.x)
            };
            for (node, want) in [(1, steer), (2, steer), (3, steer), (4, 0.0)] {
                assert!(
                    (turned(node) - want).abs() < 1e-5,
                    "{node}: {}",
                    turned(node)
                );
            }
        }
        let mut car = spec();
        car.spring_wheels = Some(vec![wheel(-0.65, false), wheel(0.6, true)].into());
        assert_eq!(car.drawn_wheels(&[back, front]), [back, front]);
    }

    #[test]
    fn turrets_turn_about_their_mount() {
        let mut s = spec();
        let mount = Vec3::new(0.0, 1.5, -0.5);
        s.rest.push(Mat4::from_translation(mount));
        s.rest.push(Mat4::from_translation(mount + Vec3::Z * 2.0));
        s.node_wheel.extend([None, None]);
        s.turret = vec![false, false, true, true];
        let still = [(0.0, 0.0); 4];
        let posed = s.posed_nodes(&still, 0.0, std::f32::consts::FRAC_PI_2, 0.0);
        assert!(posed[2].w_axis.truncate().abs_diff_eq(mount, 1e-5));
        let barrel = posed[3].w_axis.truncate();
        assert!(barrel.abs_diff_eq(mount + Vec3::X * 2.0, 1e-5), "{barrel}");
        assert_eq!(posed[0], s.rest[0], "the hull stays");
    }

    #[test]
    fn the_gun_muzzle_turns_with_the_turret() {
        let mut s = spec();
        let mount = Vec3::new(0.0, 1.5, -0.5);
        s.rest.push(Mat4::from_translation(mount));
        s.node_wheel.push(None);
        s.turret = vec![false, false, true];
        s.muzzle = Some(mount + Vec3::new(0.0, 0.3, 3.0));
        let quarter = s.turret_transform(std::f32::consts::FRAC_PI_2);
        let at = quarter.transform_point3(s.muzzle.unwrap());
        assert!(
            at.abs_diff_eq(mount + Vec3::new(3.0, 0.3, 0.0), 1e-5),
            "{at}"
        );
        // Turned about the pivot instead when there is one.
        s.pivot = Some(Vec3::new(0.0, 1.5, 0.5));
        let at = s
            .turret_transform(std::f32::consts::PI)
            .transform_point3(Vec3::new(0.0, 1.8, 2.5));
        assert!(at.abs_diff_eq(Vec3::new(0.0, 1.8, -1.5), 1e-5), "{at}");
    }

    #[test]
    fn the_gun_tilts_about_its_trunnions_and_turns_with_the_turret() {
        let mut s = spec();
        let mount = Vec3::new(0.0, 1.5, -0.5);
        let trunnion = Vec3::new(0.0, 2.0, 0.5);
        s.rest.push(Mat4::from_translation(mount));
        s.rest.push(Mat4::from_translation(trunnion));
        s.node_wheel.extend([None, None]);
        s.turret = vec![false, false, true, true];
        s.gun = vec![false, false, false, true];
        s.gun_pivot = Some(trunnion);
        s.muzzle = Some(trunnion + Vec3::Z * 4.0);
        s.muzzle_on_gun = true;
        let up = 20f32.to_radians();
        // Straight ahead, raised: the muzzle rises, the turret stays.
        let (at, dir) = s.muzzle_pose(0.0, up).unwrap();
        let want = trunnion + Vec3::new(0.0, up.sin(), up.cos()) * 4.0;
        assert!(at.abs_diff_eq(want, 1e-4), "{at} vs {want}");
        assert!(dir.abs_diff_eq(Vec3::new(0.0, up.sin(), up.cos()), 1e-4));
        let posed = s.posed_nodes(&[(0.0, 0.0); 4], 0.0, 0.0, up);
        assert!(
            posed[2].abs_diff_eq(s.rest[2], 1e-6),
            "the turret stays level"
        );
        assert!(posed[3].w_axis.truncate().abs_diff_eq(trunnion, 1e-5));
        // Turned a quarter (to +x) and raised: up and out to the side.
        let (at, _) = s.muzzle_pose(std::f32::consts::FRAC_PI_2, up).unwrap();
        assert!(at.y > trunnion.y + 1.0 && at.x > 3.0, "{at}");
    }

    #[test]
    fn wheels_ride_up_and_down_their_springs() {
        let s = spec();
        let mut nodes = s.posed_nodes(&[(0.0, 0.0); 4], 0.0, 0.0, 0.0);
        let before = nodes.clone();
        s.lift_wheels(&mut nodes, &[0.05, -0.1, 0.0, 0.0]);
        for (i, (a, b)) in before.iter().zip(&nodes).enumerate() {
            let up = match s.node_wheel[i] {
                Some(0) => 0.05,
                Some(1) => -0.1,
                _ => 0.0,
            };
            let moved = b.w_axis.truncate() - a.w_axis.truncate();
            assert!(moved.abs_diff_eq(Vec3::Y * up, 1e-6), "{i}: {moved}");
        }
    }

    #[test]
    fn wheels_turn_their_nodes_about_their_centres() {
        let s = spec();
        let posed = s.posed_nodes(
            &[(0.5, 1.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)],
            0.0,
            0.0,
            0.0,
        );
        assert_eq!(posed[0], Mat4::IDENTITY);
        // The wheel node sits at the wheel's centre, so turning keeps it
        // there.
        let centre = posed[1].transform_point3(Vec3::ZERO);
        assert!((centre - Vec3::new(-0.9, 0.35, 1.4)).length() < 1e-5);
        assert!(!posed[1].abs_diff_eq(s.rest[1], 1e-3));
    }

    #[test]
    fn rides_on_its_wheels() {
        assert!(spec().ride_height().abs() < 1e-6);
    }

    #[test]
    fn rests_tilted_on_a_slope_with_its_wheels_down() {
        let s = spec();
        // Ground rising 20 degrees towards +x, 5 m up at the origin.
        let tan = 20f32.to_radians().tan();
        let ground = |p: Vec3| Some(5.0 + p.x * tan);
        // Facing +x (a quarter turn): nose up the slope.
        let yaw = std::f32::consts::FRAC_PI_2;
        let at = Vec3::new(10.0, 0.0, 3.0);
        let rest = s.rest_on(at, yaw, ground).unwrap();
        assert!((rest.slope - 20f32.to_radians()).abs() < 1e-3, "{rest:?}");
        assert!(rest.bumps < 0.05, "{rest:?}");
        let ahead = rest.rotation * Vec3::Z;
        assert!(ahead.x > 0.9 && ahead.y > 0.3, "nose up the slope: {ahead}");
        // Every wheel's bottom on the ground (within a few cm).
        for w in &s.wheels {
            let bottom = rest.position + rest.rotation * (w.centre - Vec3::Y * w.radius);
            let h = ground(bottom).unwrap();
            assert!((bottom.y - h).abs() < 0.08, "{bottom} vs {h}");
        }
        // Nothing loaded under it: nowhere to rest yet.
        assert!(s.rest_on(at, yaw, |_| None).is_none());
    }

    // Round 88 hopped the start boat onto rocks: with no wheels its rest
    // came out NaN (a plane fitted to no points), and so did she when she
    // got out of it.
    #[test]
    fn a_boat_without_wheels_rests_on_its_hull() {
        let mut s = spec();
        s.kind = BOAT.into();
        s.wheels.clear();
        s.node_wheel = vec![None, None];
        let tan = 10f32.to_radians().tan();
        let ground = |p: Vec3| Some(-1.0 + p.z * tan);
        let rest = s.rest_on(Vec3::new(4.0, 0.0, 2.0), 0.3, ground).unwrap();
        assert!(
            rest.position.is_finite() && rest.rotation.is_finite(),
            "{rest:?}"
        );
        assert!((rest.slope - 10f32.to_radians()).abs() < 0.02, "{rest:?}");
        assert!(s.ride_height().is_finite());
        assert_eq!(fit_plane(&[]), None);
        assert_eq!(fit_plane(&[(Vec3::X, 1.0), (Vec3::Z, 1.0)]), None);
    }

    #[test]
    fn a_ledge_under_the_hull_shows_as_bumps() {
        let s = spec();
        // Flat, but a step up 1 m under the front half's middle.
        let ground = |p: Vec3| {
            Some(if p.z > 0.5 && p.x.abs() < 0.5 {
                1.0
            } else {
                0.0
            })
        };
        let rest = s.rest_on(Vec3::ZERO, 0.0, ground).unwrap();
        assert!(rest.slope < 1e-3, "{rest:?}");
        assert!((rest.bumps - 1.0).abs() < 1e-3, "{rest:?}");
        assert!(rest.position.abs_diff_eq(Vec3::ZERO, 1e-4), "{rest:?}");
    }
}
