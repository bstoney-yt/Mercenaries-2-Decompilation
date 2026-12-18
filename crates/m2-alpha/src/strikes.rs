//! Air strikes in flight: the aircraft the scripts' strike modules fly
//! over (`Airstrike.Flyby`) and the bombs and missiles they let go
//! (`Airstrike.SpawnOrdnance` and its kin), flown here and reported back
//! (the aircraft over its mark, the ordnance going off) so the scripts
//! carry their strike on as the game's own do.
//!
//! How a bomb flies and what its blast does is its template's
//! ([`m2_engine::ordnance`]): a "Cluster Bomb Projectile" at 80 m/s,
//! leaving "Explosion (Cluster Bomb)".

use m2_engine::physics::WORLD_GRAVITY;
use m2_engine::{Physics, Templates};
use m2_game::airstrike::Launch;
use m2_game::api::Command;
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::DrawQueue;
use std::f32::consts::{FRAC_PI_2, PI};

use crate::flights::Flights;

/// How a flyby's path climbs past its mark: by this share of each leg's
/// length, a leg being the way from where it came in to the mark.
///
/// From the 360 code (`Airstrike.Flyby` 0x823158D0 builds the path in
/// 0x82392AE8): five points, its start, halfway (0.5 at 0x820D9EDC), the
/// mark, then the mark plus the start-to-mark way once and twice, each of
/// the last two higher by 0.25 (0x820DABDC) of that way's length plus the
/// mark's height over the start.
const CLIMB: f32 = 0.25;
/// The map's half-size, metres: the map is ±this in x and z.
///
/// From the 360 code: the hibernation grid's setup (0x82278FB0) hands
/// 0x82279480 a half-size of 4096 (0x820D74FC) on every axis, which it
/// keeps as the map's bounds (0x836321FC to 0x83632210). A plane is gone
/// once it is outside them less its size (`AirstrikePlane_InsideMap`
/// 0x82395308).
pub const MAP_HALF: f32 = 4096.0;
/// The size of a plane whose model gives none, metres (0x820BB204).
const PLANE_SIZE: f32 = 20.0;
/// Its bank, as a share of its heading's change a second (0x820BAF0C).
const BANK_SHARE: f32 = 0.3;
/// The most it banks: 0.7 (0x82DE8C3C) of a right angle (0x82DE4964).
const BANK_MOST: f32 = 0.7 * FRAC_PI_2;
/// Flying straight, a bank under this (radians, 0x820BB468) is left.
const LEVEL_BELOW: f32 = 0.1;
/// A curve's length is measured in this many points (0x821B3728).
const ARC_POINTS: usize = 16;
/// The walk along a curve steps its parameter by this when it is given
/// no step of its own (0x820B8170).
const WALK_STEP: f32 = 0.05;
/// Ordnance the template gives no speed falls at this, m/s.
const FALL_SPEED: f32 = 80.0;
/// Ordnance still flying this long is gone (it fell off the world).
const LIFETIME: f32 = 30.0;

/// An aircraft on its run.
///
/// From the 360 code (`AirstrikePlane_Step` 0x823927D8): it flies the
/// Hermite curve through its path two segments at a time (state 2,
/// `AirstrikePlane_FlyCurve` 0x82393FC0), then straight along where it
/// faces (state 4, `AirstrikePlane_FlyStraight` 0x82394890) until it
/// leaves the map.
#[derive(Clone, Debug, PartialEq)]
struct Jet {
    guid: u32,
    model: Option<u32>,
    /// Its template's sound set (0: none), whose fly-past cue is heard
    /// from it ([`m2_engine::spawn_sound::FLYBY_EVENT`]).
    sound_set: u32,
    at: Vec3,
    /// How it faces: heading, climb and bank.
    turn: Quat,
    speed: f32,
    /// Its mark, reported once it has flown the first pair of segments.
    to: Vec3,
    reported: bool,
    /// Its path, the first point of the pair it flies, and the three
    /// tangents of that pair.
    path: Vec<Vec3>,
    pair: usize,
    tangents: [Vec3; 3],
    /// Where it is on the pair (0 to 2), and how fast that goes a second.
    t: f32,
    rate: f32,
    /// Its bank, radians.
    bank: f32,
    /// Past its path: flying straight.
    straight: bool,
    /// Its path not yet raised over what stands at its mark
    /// ([`raised_mark`]): done on its first step, when the world is to hand.
    unraised: bool,
}
/// A bomb or missile in flight.
#[derive(Clone, Debug, PartialEq)]
struct Shell {
    guid: u32,
    template: Option<u32>,
    model: Option<u32>,
    at: Vec3,
    velocity: Vec3,
    /// Gravity's pull on it, as a share of gravity.
    gravity: f32,
    /// The cone it sees its target in and how fast it turns (degrees).
    homing: Option<(f32, f32)>,
    target: Option<Vec3>,
    /// The object it makes for (a laser's target), followed as it moves
    /// ([`Strikes::target_moved`]).
    target_object: Option<u32>,
    /// Its fuse record ([`m2_engine::ordnance::Fuse`]).
    fuse: m2_engine::ordnance::Fuse,
    age: f32,
    /// Its `FlightNoise` wobble ([`m2_engine::ordnance::step_wobbling`]),
    /// with its own random numbers' state.
    wobble: Option<(m2_engine::ordnance::Wobble, u64)>,
    /// Its template's timer: it goes off this long after it is made.
    timer: Option<f32>,
}

/// The strikes under way.
#[derive(Debug, Default)]
pub struct Strikes {
    jets: Vec<Jet>,
    shells: Vec<Shell>,
    /// Aircraft over their mark since the last take (guid, where).
    pub arrived: Vec<(u32, Vec3)>,
    /// Aircraft flown on out of play since the last take.
    pub gone: Vec<u32>,
    /// Ordnance gone off since the last take (guid, template, where).
    pub burst: Vec<(u32, Option<u32>, Vec3)>,
    /// Ordnance gone off in all, and where the first went off.
    pub went_off: u32,
    pub first: Option<Vec3>,
    /// Models to load (taken into [`Flights`]).
    wanted: Vec<u32>,
    /// The template her thrown designator becomes (its weapon's
    /// `WeaponThrown` ammunition: the Smoke Designator's `Smoke Grenade
    /// Projectile`, the Beacon Designator's `ammo_designator_beacon`),
    /// while she holds one to throw.
    pub designator: Option<String>,
}

/// A point on the Hermite segment from `p0` to `p1` with tangents `m0`
/// and `m1`, at `t` (0 to 1).
///
/// From the 360 code: `Hermite_Point` 0x8216D818.
fn hermite(t: f32, p0: Vec3, p1: Vec3, m0: Vec3, m1: Vec3) -> Vec3 {
    let t2 = t * t;
    let h11 = t2 * t - t2;
    let h01 = t2 - h11 - h11;
    let h10 = h11 + t - t2;
    p0 * (1.0 - h01) + m0 * h10 + p1 * h01 + m1 * h11
}

/// The segment's tangent at `t`: its point's change with `t`.
///
/// From the 360 code: `Hermite_Tangent` 0x8216D8E8.
fn hermite_tangent(t: f32, p0: Vec3, p1: Vec3, m0: Vec3, m1: Vec3) -> Vec3 {
    let along = 6.0 * (t - t * t);
    p0 * -along + m0 * (3.0 * t * t - 4.0 * t + 1.0) + p1 * along + m1 * (3.0 * t * t - 2.0 * t)
}

/// The segment's length, measured between [`ARC_POINTS`] points on it.
///
/// From the 360 code: 0x821B3728.
fn arc_length(p0: Vec3, p1: Vec3, m0: Vec3, m1: Vec3) -> f32 {
    let pieces = (ARC_POINTS - 1) as f32;
    let mut last = hermite(0.0, p0, p1, m0, m1);
    let mut length = 0.0;
    for i in 1..ARC_POINTS {
        let next = hermite(i as f32 / pieces, p0, p1, m0, m1);
        length += last.distance(next);
        last = next;
    }
    length
}

/// Walks `dist` metres on from `from` along a segment, starting at `t`
/// and stepping the parameter by `step`: where it comes to and its
/// parameter there. Past the segment's end, its end and 1.
///
/// From the 360 code: `Hermite_AdvanceByDistance` 0x823954F0.
fn walk(dist: f32, mut t: f32, step: f32, from: Vec3, seg: [Vec3; 4]) -> (Vec3, f32) {
    let [p0, p1, m0, m1] = seg;
    if dist <= 0.0 {
        return (from, t);
    }
    let step = if step <= 0.0 { WALK_STEP } else { step };
    let mut prev = from;
    let mut cur = hermite(t, p0, p1, m0, m1);
    let mut chord = prev.distance(cur);
    let mut gone = chord;
    while gone < dist && t < 1.0 {
        t = (t + step).min(1.0);
        prev = cur;
        cur = hermite(t, p0, p1, m0, m1);
        chord = prev.distance(cur);
        gone += chord;
    }
    if gone < dist {
        return (p1, 1.0);
    }
    let left = dist - (gone - chord);
    let at = prev + (cur - prev).normalize_or_zero() * left;
    let t = if chord > 0.0 {
        left / chord * step + (t - step)
    } else {
        t
    };
    (at, t)
}

/// The heading of `v` about y (0: north, along +z).
fn heading(v: Vec3) -> f32 {
    v.x.atan2(v.z)
}

/// Whether `at` is inside the map less a plane's size.
///
/// From the 360 code: `AirstrikePlane_InsideMap` 0x82395308.
fn inside_map(at: Vec3) -> bool {
    at.x - PLANE_SIZE > -MAP_HALF
        && at.x + PLANE_SIZE < MAP_HALF
        && at.z - PLANE_SIZE > -MAP_HALF
        && at.z + PLANE_SIZE < MAP_HALF
}

/// What a jet's step came to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Flown {
    On,
    /// It has flown its first pair of segments: over its mark.
    Over,
    /// It has left the map.
    Gone,
}

impl Jet {
    /// A jet on `path` (at least three points) at `speed`.
    fn new(path: Vec<Vec3>, speed: f32) -> Self {
        let tangents = [path[1] - path[0], path[2] - path[0], path[2] - path[1]];
        let mut j = Jet {
            guid: 0,
            model: None,
            sound_set: 0,
            at: path[0],
            turn: Quat::from_rotation_y(heading(path[1] - path[0])),
            speed,
            to: path[2],
            reported: false,
            path,
            pair: 0,
            tangents,
            t: 0.0,
            rate: 0.0,
            bank: 0.0,
            straight: false,
            unraised: false,
        };
        j.rate = j.pair_rate();
        j
    }

    /// Segment `s` (0 or 1) of the pair it flies.
    fn segment(&self, s: usize) -> [Vec3; 4] {
        let p = self.pair + s;
        [
            self.path[p],
            self.path[p + 1],
            self.tangents[s],
            self.tangents[s + 1],
        ]
    }

    /// How fast its parameter goes over the pair: its speed over the
    /// pair's length.
    fn pair_rate(&self) -> f32 {
        let [a, b] = [self.segment(0), self.segment(1)];
        let length = arc_length(a[0], a[1], a[2], a[3]) + arc_length(b[0], b[1], b[2], b[3]);
        if length > 0.0 {
            self.speed / length
        } else {
            0.0
        }
    }

    /// Its tangent at parameter `t` on the pair.
    fn tangent(&self, t: f32) -> Vec3 {
        let ([p0, p1, m0, m1], t) = if t <= 1.0 {
            (self.segment(0), t)
        } else {
            (self.segment(1), t - 1.0)
        };
        hermite_tangent(t, p0, p1, m0, m1)
    }

    /// Flies it on by `dt` seconds.
    fn fly(&mut self, dt: f32) -> Flown {
        if dt <= 0.0 {
            return Flown::On;
        }
        if self.straight {
            return self.fly_straight(dt);
        }
        self.fly_curve(dt, true)
    }

    /// State 2: along the curve.
    fn fly_curve(&mut self, dt: f32, again: bool) -> Flown {
        let before = heading(self.tangent(self.t));
        let old = self.t;
        let step = self.rate * dt;
        let new = old + step;
        if new < 2.0 {
            let dist = self.speed * dt;
            let (to, t) = if new <= 1.0 {
                walk(dist, old, step, self.at, self.segment(0))
            } else {
                // Onto the second segment: from its start if it was still
                // on the first.
                let (from, t) = if old <= 1.0 {
                    (self.path[self.pair + 1], 0.0)
                } else {
                    (self.at, old - 1.0)
                };
                let (to, t) = walk(dist, t, step, from, self.segment(1));
                (to, t + 1.0)
            };
            self.t = t;
            let after = heading(self.tangent(self.t));
            // Inferred: the change is taken the short way round.
            let change = (before - after + PI).rem_euclid(2.0 * PI) - PI;
            let mut bank = change / dt * BANK_SHARE;
            let most = PI * dt;
            if (bank - self.bank).abs() > most {
                bank = self.bank + most.copysign(bank - self.bank);
            }
            self.bank = bank.clamp(-BANK_MOST, BANK_MOST);
            let way = to - self.at;
            let climb = way
                .try_normalize()
                .map_or(0.0, |w| w.y.clamp(-1.0, 1.0).asin());
            let roll = if old != 0.0 { self.bank } else { 0.0 };
            self.turn = Quat::from_rotation_y(heading(way))
                * Quat::from_rotation_x(-climb)
                * Quat::from_rotation_z(roll);
            if !inside_map(to) {
                return Flown::Gone;
            }
            self.at = to;
            return Flown::On;
        }
        if self.pair + 2 >= self.path.len() - 1 {
            self.straight = true;
            return Flown::On;
        }
        // The next pair, from where it is.
        self.pair += 2;
        let p = self.pair;
        self.path[p] = self.at;
        self.tangents = [
            self.tangents[2],
            self.path[p + 2] - self.path[p],
            self.path[p + 2] - self.path[p + 1],
        ];
        self.rate = self.pair_rate();
        self.t = 0.0;
        let mut flown = Flown::On;
        if new - 2.0 > 0.0 && again {
            flown = self.fly_curve(dt, false);
        }
        if !self.reported && flown != Flown::Gone {
            self.reported = true;
            return Flown::Over;
        }
        flown
    }

    /// States 4, 5 and 8: straight along where it faces, its bank easing
    /// back to level at up to a right angle a second.
    fn fly_straight(&mut self, dt: f32) -> Flown {
        let to = self.at + self.turn * Vec3::Z * self.speed * dt;
        if self.bank.abs() > LEVEL_BELOW {
            let back = -self.bank.abs().min(FRAC_PI_2 * dt).copysign(self.bank);
            self.turn *= Quat::from_rotation_z(back);
            self.bank += back;
        }
        if !inside_map(to) {
            return Flown::Gone;
        }
        self.at = to;
        Flown::On
    }
}

/// A flyby plane's size when its physics record gives none, metres
/// (`Airstrike_Flyby` 0x82392AE8 reads the record's +0x90, else 10).
/// The port does not read a plane's physics record, so every flyby uses
/// it.
const FLYBY_SIZE: f32 = 10.0;
/// The spacing of the samples [`raised_mark`] takes, metres (the port's
/// own choice).
const MARK_GRID: f32 = 0.5;

/// `to` raised to clear what is there, for a plane of `size`: at least
/// the ground plus half its size, and over every object within half its
/// size of the mark, that object's top plus half its size (from the 360
/// code, `Airstrike_Flyby` 0x82392AE8). `top(x, z)` is the highest
/// surface at a point, ground or object.
///
/// Inferred: the 360 walks the objects within half the size; the port
/// samples the highest surface on a grid of [`MARK_GRID`] over the disc
/// of half the size round the mark (about 300 rays for a 10 m plane,
/// once a flyby). Anything narrower than the grid can still be missed.
fn raised_mark(to: Vec3, size: f32, top: impl Fn(f32, f32) -> Option<f32>) -> Vec3 {
    let half = size * 0.5;
    let n = (half / MARK_GRID).ceil() as i32;
    let y = (-n..=n)
        .flat_map(|i| (-n..=n).map(move |k| (i as f32 * MARK_GRID, k as f32 * MARK_GRID)))
        .filter(|(dx, dz)| dx * dx + dz * dz <= half * half)
        .filter_map(|(dx, dz)| top(to.x + dx, to.z + dz))
        .fold(to.y, |y, h| y.max(h + half));
    Vec3::new(to.x, y, to.z)
}

/// The highest surface at `x`, `z`: the ground, or anything solid
/// standing on it.
fn surface_top(physics: &Physics, x: f32, z: f32) -> Option<f32> {
    let high = m2_engine::seats::WORLD_HEIGHT;
    let hit = physics
        .cast_ray(Vec3::new(x, high, z), Vec3::NEG_Y, high * 2.0)
        .map(|(d, _)| high - d);
    match (hit, physics.terrain_height(x, z)) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// A flyby's path from `from` over `to` ([`CLIMB`]).
fn flyby_path(from: Vec3, to: Vec3) -> Vec<Vec3> {
    let way = to - from;
    let rise = way.length() * CLIMB + way.y;
    let on = Vec3::new(way.x, rise, way.z);
    vec![from, (from + to) * 0.5, to, to + on, to + on * 2.0]
}
impl Strikes {
    /// Starts what command `c` flies, if it is a strike's.
    /// Object `guid` (a laser's target on its beam) is now at `at`: the
    /// shells making for it make for there (from the 360 code: the
    /// target object follows the beam, `Gun_UpdateTargetMarker`
    /// 0x82391090, and the homing reads where it stands).
    pub fn target_moved(&mut self, guid: u32, at: Vec3) {
        for s in &mut self.shells {
            if s.target_object == Some(guid) {
                s.target = Some(at);
            }
        }
    }

    /// Object `guid` is gone: the shells making for it have lost their
    /// target (a proximity fuse turns to impact, from the 360 code, and the
    /// homing has nothing to turn to).
    pub fn target_gone(&mut self, guid: u32) {
        for s in &mut self.shells {
            if s.target_object == Some(guid) {
                s.target = None;
                s.target_object = None;
            }
        }
    }

    pub fn start(&mut self, c: &Command, templates: &Templates) {
        match c {
            Command::Flyby {
                guid,
                what,
                from,
                to,
                speed,
            } => {
                let (from, to) = (Vec3::from(*from), Vec3::from(*to));
                let model = templates.get(what).and_then(|t| t.model);
                let sound_set = templates
                    .id(what)
                    .and_then(|id| templates.spawn_sounds.get(&id))
                    .map_or(0, |s| s.set);
                self.wanted.extend(model);
                eprintln!("strike: {what} flies from {from:.0} over {to:.0} at {speed} m/s");
                self.jets.push(Jet {
                    guid: *guid,
                    model,
                    sound_set,
                    unraised: true,
                    ..Jet::new(flyby_path(from, to), speed.max(1.0))
                });
            }
            Command::Ordnance {
                guid,
                what,
                at,
                launch,
                fuse,
                target,
                ..
            } => {
                let template = templates.id(what);
                let info = template.and_then(|t| templates.ordnance.projectiles.get(&t));
                let model = info
                    .and_then(|i| i.model)
                    .or_else(|| templates.get(what).and_then(|t| t.model));
                self.wanted.extend(model);
                let speed = info.map_or(0.0, |i| i.speed);
                let velocity = match launch {
                    // At its template's speed if it has one, along the
                    // script's velocity; else at that velocity's own speed
                    // (0x82391B88, from the 360 code).
                    Launch::Velocity(v) if speed > 0.0 => {
                        Vec3::from(*v).normalize_or(Vec3::NEG_Y) * speed
                    }
                    Launch::Velocity(v) => Vec3::from(*v),
                    Launch::Along(d) => {
                        Vec3::from(*d).normalize_or(Vec3::NEG_Y)
                            * if speed > 0.0 { speed } else { FALL_SPEED }
                    }
                    // A cone's bomblet: a projectile at its own speed,
                    // anything else as the cone set it going.
                    Launch::Cone { way, .. } if speed > 0.0 => Vec3::from(*way) * speed,
                    Launch::Cone { velocity, .. } => Vec3::from(*velocity),
                };
                let mut seed = u64::from(*guid) << 1 | 1;
                let wobble = info.and_then(|i| i.noise).map(|n| {
                    let w = m2_engine::ordnance::Wobble::launch(n, velocity, false, &mut || {
                        next_random(&mut seed)
                    });
                    (w, seed)
                });
                self.shells.push(Shell {
                    wobble,
                    guid: *guid,
                    template,
                    model,
                    at: Vec3::from(*at),
                    velocity,
                    gravity: info.map_or(1.0, |i| i.gravity),
                    homing: info.and_then(|i| i.homing),
                    target: target.map(|(_, p)| Vec3::from(p)),
                    target_object: target.and_then(|(g, _)| g),
                    fuse: fuse.record(),
                    age: 0.0,
                    timer: info.and_then(|i| i.timer).map(|t| t.0),
                });
            }
            _ => {}
        }
    }

    /// The aircraft in the air, to be heard: each one's guid, where it
    /// is and its sound set (0: none).
    pub fn sounding(&self) -> Vec<(u32, Vec3, u32)> {
        self.jets
            .iter()
            .map(|j| (j.guid, j.at, j.sound_set))
            .collect()
    }

    /// The aircraft in the air: each one's guid, place and heading (yaw),
    /// for the scripts' world (their radar blips follow them).
    pub fn jets(&self) -> impl Iterator<Item = (u32, Vec3, f32)> + '_ {
        self.jets
            .iter()
            .map(|j| (j.guid, j.at, heading(j.turn * Vec3::Z)))
    }

    /// The ordnance in flight: guid, where, and its heading (radians
    /// about y): the scripts' radar blips on it follow it (the satellite
    /// bomb's `BlipAircraft`).
    pub fn ordnance(&self) -> impl Iterator<Item = (u32, Vec3, f32)> + '_ {
        self.shells
            .iter()
            .map(|s| (s.guid, s.at, s.velocity.x.atan2(s.velocity.z)))
    }

    /// Flies everything on by `dt` seconds.
    pub fn step(&mut self, physics: &Physics, dt: f32) {
        for j in self.jets.iter_mut().filter(|j| j.unraised) {
            let to = raised_mark(j.to, FLYBY_SIZE, |x, z| surface_top(physics, x, z));
            if to != j.to {
                eprintln!(
                    "strike: {:#x}'s path raised to {:.0} over its mark",
                    j.guid, to.y
                );
            }
            *j = Jet {
                guid: j.guid,
                model: j.model,
                sound_set: j.sound_set,
                ..Jet::new(flyby_path(j.path[0], to), j.speed)
            };
        }
        let (arrived, gone) = (&mut self.arrived, &mut self.gone);
        self.jets.retain_mut(|j| match j.fly(dt) {
            Flown::On => true,
            Flown::Over => {
                arrived.push((j.guid, j.to));
                true
            }
            Flown::Gone => {
                gone.push(j.guid);
                false
            }
        });
        let mut burst = Vec::new();
        self.shells.retain_mut(|s| {
            s.age += dt;
            if let (Some((cone, turn)), Some(target)) = (s.homing, s.target) {
                home(&mut s.velocity, s.at, target, cone, turn, dt);
            }
            // Flown by the 360's ordnance step, as every round is: the
            // air strikes' spawners (`Airstrike.SpawnOrdnance`,
            // `SpawnCarpetBombLine` 0x82391B88, `ConeSpawn` 0x823923B8)
            // make their ordnance through 0x82297C00, which the ordnance
            // update (0x82298E50) flies with 0x822973D0 (from the 360 code).
            let (next, bent) = match &mut s.wobble {
                Some((w, seed)) => m2_engine::ordnance::step_wobbling(
                    s.at,
                    s.velocity,
                    s.gravity,
                    WORLD_GRAVITY,
                    dt,
                    w,
                    &mut || next_random(seed),
                ),
                None => m2_engine::ordnance::step(s.at, s.velocity, s.gravity, WORLD_GRAVITY, dt),
            };
            let step = next - s.at;
            let length = step.length();
            let dir = step.normalize_or(Vec3::NEG_Y);
            let hit = physics
                .cast_ray_keyed(s.at, dir, length)
                .map(|(d, _, key)| {
                    eprintln!(
                        "strike: shell {:#x} hits {key:?} at {:.1}, {:.0} m from its target",
                        s.guid,
                        s.at + dir * d,
                        s.target.map_or(f32::NAN, |t| t.distance(s.at + dir * d))
                    );
                    s.at + dir * d
                });
            // The fuse's own test (`Ordnance_FuseStep` 0x82391678) on where
            // it has come to; hitting anything sets it off whatever its fuse.
            let frame = m2_engine::ordnance::FuseFrame {
                at: next,
                velocity: bent,
                moved: length,
                dt,
                target: s.target,
            };
            let fused = s.fuse.step(
                &frame,
                |from, way, len| physics.cast_ray(from, way, len).map(|h| h.0),
                |x, z| physics.terrain_height(x, z),
            );
            let off = hit
                .or(fused.then_some(next))
                .or_else(|| s.timer.filter(|&t| s.age >= t).map(|_| s.at));
            s.at += step;
            s.velocity = bent;
            if let Some(at) = off {
                burst.push((s.guid, s.template, at));
                return false;
            }
            s.age < LIFETIME
        });
        self.went_off += burst.len() as u32;
        if self.first.is_none() {
            self.first = burst.first().map(|b| b.2);
        }
        self.burst.extend(burst);
    }

    /// Hands the models wanted to `flights`, which loads them.
    pub fn want_models(&mut self, flights: &mut Flights) {
        for m in self.wanted.drain(..) {
            flights.want(m);
        }
    }

    /// Draws the aircraft and ordnance whose models have loaded.
    pub fn draw(&self, queue: &mut DrawQueue, flights: &Flights) {
        for j in &self.jets {
            if let Some(m) = j.model {
                flights.draw_model(queue, m, Mat4::from_rotation_translation(j.turn, j.at));
            }
        }
        for s in &self.shells {
            if let Some(m) = s.model {
                let turn = Quat::from_rotation_arc(Vec3::Z, s.velocity.normalize_or(Vec3::NEG_Y));
                flights.draw_model(queue, m, Mat4::from_rotation_translation(turn, s.at));
            }
        }
    }
}

/// Turns `velocity` towards `target` by at most `turn` degrees a second,
/// if it lies within `cone` degrees of where it is heading.
fn home(velocity: &mut Vec3, at: Vec3, target: Vec3, cone: f32, turn: f32, dt: f32) {
    let speed = velocity.length();
    let (Some(now), Some(want)) = (velocity.try_normalize(), (target - at).try_normalize()) else {
        return;
    };
    let angle = now.angle_between(want);
    if angle.to_degrees() > cone {
        return;
    }
    let most = (turn * dt).to_radians();
    let t = if angle <= most { 1.0 } else { most / angle };
    *velocity = now.slerp(want, t).normalize_or(now) * speed;
}

/// The next random number from `seed`, in [0, 1) (xorshift).
fn next_random(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 40) as f32 / (1u64 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homing_turns_no_faster_than_its_rate() {
        let mut v = Vec3::Z * 10.0;
        home(&mut v, Vec3::ZERO, Vec3::X * 100.0, 120.0, 90.0, 0.5);
        let turned = Vec3::Z.angle_between(v.normalize()).to_degrees();
        assert!((turned - 45.0).abs() < 0.5, "{turned}");
        assert!((v.length() - 10.0).abs() < 1e-3);
        // Outside its cone it flies on.
        let mut v = Vec3::Z * 10.0;
        home(&mut v, Vec3::ZERO, -Vec3::Z * 100.0, 30.0, 90.0, 0.5);
        assert_eq!(v, Vec3::Z * 10.0);
    }

    /// A shell making for a laser's target makes for where the beam has
    /// moved it.
    #[test]
    fn a_shell_follows_its_laser_target() {
        let mut s = Strikes::default();
        s.start(
            &Command::Ordnance {
                guid: 9,
                what: "Laser Guided Bomb".into(),
                at: [0.0, 80.0, -100.0],
                launch: m2_game::airstrike::Launch::Velocity([0.0, -60.0, 90.0]),
                fuse: m2_game::airstrike::Fuse::Impact,
                target: Some((Some(4), [0.0, 0.0, 0.0])),
                owner: Some(1),
            },
            &Templates::default(),
        );
        s.target_moved(4, Vec3::new(20.0, 0.0, 5.0));
        assert_eq!(s.shells[0].target, Some(Vec3::new(20.0, 0.0, 5.0)));
        s.target_moved(5, Vec3::ZERO);
        assert_eq!(s.shells[0].target, Some(Vec3::new(20.0, 0.0, 5.0)));
    }

    /// A bomb let go is where it has fallen to, for its radar blip, and
    /// heads the way it flies.
    #[test]
    fn a_bomb_in_flight_reports_where_it_is() {
        let mut s = Strikes::default();
        s.start(
            &Command::Ordnance {
                guid: 9,
                what: "Smart Bomb Projectile".into(),
                at: [0.0, 80.0, -100.0],
                launch: m2_game::airstrike::Launch::Velocity([0.0, -60.0, 90.0]),
                fuse: m2_game::airstrike::Fuse::Impact,
                target: None,
                owner: Some(1),
            },
            &Templates::default(),
        );
        let physics = Physics::default();
        let (_, before, _) = s.ordnance().next().unwrap();
        s.step(&physics, 0.1);
        let (guid, at, yaw) = s.ordnance().next().unwrap();
        assert_eq!(guid, 9);
        assert!(at.z > before.z && at.y < before.y, "{before} -> {at}");
        assert!(yaw.abs() < 1e-4, "heading north: {yaw}");
    }

    fn flyby(from: [f32; 3], to: [f32; 3], speed: f32) -> Strikes {
        let mut s = Strikes::default();
        s.start(
            &Command::Flyby {
                guid: 7,
                what: "Support Vehicle (Mig27)".into(),
                from,
                to,
                speed,
            },
            &Templates::default(),
        );
        s
    }

    #[test]
    fn the_curve_runs_through_its_points_along_its_tangents() {
        let (p0, p1) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 5.0, 20.0));
        let (m0, m1) = (Vec3::new(30.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 30.0));
        assert!(hermite(0.0, p0, p1, m0, m1).distance(p0) < 1e-5);
        assert!(hermite(1.0, p0, p1, m0, m1).distance(p1) < 1e-4);
        for t in [0.0, 0.3, 0.7, 1.0] {
            let h = 1e-3;
            let d = (hermite(t + h, p0, p1, m0, m1) - hermite(t - h, p0, p1, m0, m1)) / (2.0 * h);
            assert!(d.distance(hermite_tangent(t, p0, p1, m0, m1)) < 0.05, "{t}");
        }
        // A straight segment with tangents its own length is as long as it.
        let w = p1 - p0;
        assert!((arc_length(p0, p1, w, w) - w.length()).abs() < 1e-3);
    }

    // AllCon003's gunship (300 m north of her to her, 40 m/s): it runs at
    // its speed along the curve, climbs smoothly past her and reports her
    // once, when it has flown the first pair of segments.
    #[test]
    fn a_jet_flies_its_curve_at_its_speed_and_reports_its_mark_once() {
        let mut s = flyby([50.0, 100.0, 400.0], [100.0, 100.0, 100.0], 40.0);
        let physics = Physics::default();
        let mut last = s.jets[0].at;
        let mut over = None;
        // Stepping onto a pair's second segment it starts from that
        // segment's start (the 360's own way), so that step may run a
        // little long; every other step is its speed.
        let mut long = 0;
        for i in 0..400 {
            s.step(&physics, 0.05);
            let j = &s.jets[0];
            let moved = j.at.distance(last);
            if moved > 40.0 * 0.05 + 0.01 {
                long += 1;
                assert!(long <= 2 && moved < 40.0 * 0.05 * 1.5, "step {i}: {moved}");
            }
            if s.arrived.len() == 1 && over.is_none() {
                over = Some(j.at);
            }
            last = j.at;
        }
        assert_eq!(s.arrived, vec![(7, Vec3::new(100.0, 100.0, 100.0))]);
        let over = over.unwrap();
        assert!(
            over.distance(Vec3::new(100.0, 100.0, 100.0)) < 2.5,
            "{over}"
        );
        // It has climbed past the mark and faces south, nose up.
        let j = &s.jets[0];
        assert!(j.at.z < 100.0 && j.at.y > 100.0, "{}", j.at);
        let nose = j.turn * Vec3::Z;
        assert!(nose.z < 0.0 && nose.y > 0.0, "{nose}");
        let (_, _, yaw) = s.jets().next().unwrap();
        assert!((yaw.abs() - 3.0).abs() < 0.2, "{yaw}");
        assert_eq!(s.sounding(), vec![(7, j.at, 0)]);
    }

    // Past its path it flies straight on and is gone only at the map's
    // edge less its size.
    #[test]
    fn a_jet_flies_on_straight_to_the_map_edge() {
        let mut s = flyby([0.0, 100.0, 3000.0], [0.0, 100.0, 3400.0], 200.0);
        let physics = Physics::default();
        let mut last = Vec3::ZERO;
        let mut t = 0.0;
        while s.gone.is_empty() && t < 60.0 {
            if let Some(j) = s.jets.first() {
                last = j.at;
                assert!(inside_map(j.at), "{}", j.at);
            }
            s.step(&physics, 0.05);
            t += 0.05;
        }
        assert_eq!(s.gone, vec![7]);
        assert!(s.jets().next().is_none() && s.sounding().is_empty());
        assert!(
            last.z + PLANE_SIZE > MAP_HALF - 200.0 * 0.05 - 1.0,
            "{last}"
        );
        // Its path's end (2.0 runs on past the mark, 1200 m) is inside the
        // map: it went on past it.
        assert!(last.z > 3400.0 + 800.0 - PLANE_SIZE - 400.0, "{last}");
    }

    // A path that turns: it banks into the turn by 0.3 of its turn rate,
    // the bank changing at most pi a second and held to 63 degrees, and
    // levels again flying straight.
    #[test]
    fn a_jet_banks_into_a_turn_and_levels_after() {
        let path = vec![
            Vec3::new(0.0, 100.0, 0.0),
            Vec3::new(0.0, 100.0, 100.0),
            Vec3::new(100.0, 100.0, 100.0),
        ];
        let mut j = Jet::new(path, 60.0);
        let mut most: f32 = 0.0;
        let mut last = 0.0;
        let dt = 0.05;
        while !j.straight {
            j.fly(dt);
            assert!((j.bank - last).abs() <= PI * dt + 1e-4);
            last = j.bank;
            most = most.max(j.bank.abs());
        }
        assert!(most > 0.1 && most <= BANK_MOST + 1e-5, "{most}");
        for _ in 0..40 {
            j.fly(dt);
        }
        assert!(j.bank.abs() <= LEVEL_BELOW + 1e-5, "{}", j.bank);
    }

    // Scenarios: strikes dropped into a small world (a 400 m slab of
    // ground at height 0, and a 60 m tower 20 m across at (0, 0, 200)),
    // stepped at 30 Hz as the game steps them, with their targets moving
    // or going as the mission tells them.
    mod scenario {
        use super::*;
        use m2_engine::physics::{CollisionShape, StaticKey};
        use m2_game::airstrike::Fuse;

        const DT: f32 = 1.0 / 30.0;
        const TOWER: Vec3 = Vec3::new(0.0, 30.0, 200.0);

        fn world() -> Physics {
            let mut p = Physics::default();
            p.add_static(
                StaticKey::Cell(1),
                &CollisionShape::cuboid(Vec3::new(400.0, 0.5, 400.0)),
                Vec3::new(0.0, -0.5, 0.0),
                Quat::IDENTITY,
            );
            p.add_static(
                StaticKey::Object(1),
                &CollisionShape::cuboid(Vec3::new(10.0, 30.0, 10.0)),
                TOWER,
                Quat::IDENTITY,
            );
            // One step brings the new colliders into the ray queries.
            p.step(DT);
            p
        }

        fn drop(s: &mut Strikes, guid: u32, at: Vec3, v: Vec3, fuse: Fuse, target: Option<u32>) {
            s.start(
                &Command::Ordnance {
                    guid,
                    what: "Test Bomb".into(),
                    at: at.to_array(),
                    launch: Launch::Velocity(v.to_array()),
                    fuse,
                    target: target.map(|g| (Some(g), [0.0; 3])),
                    owner: Some(1),
                },
                &Templates::default(),
            );
        }

        /// Steps until something goes off (or `most` seconds): when and
        /// where. `each` runs before every step (the mission's moves).
        fn run(
            s: &mut Strikes,
            physics: &Physics,
            most: f32,
            mut each: impl FnMut(&mut Strikes, f32),
        ) -> Option<(f32, Vec3)> {
            let mut t = 0.0;
            while t < most {
                each(s, t);
                s.step(physics, DT);
                t += DT;
                if let Some(&(_, _, at)) = s.burst.first() {
                    return Some((t, at));
                }
            }
            None
        }

        /// A `time` 2 bomb let go 400 m up, falling at 60 m/s: it goes off
        /// 2.0 s on, in the air about 280 m up, not on the ground.
        #[test]
        fn a_timed_bomb_goes_off_in_the_air_on_time() {
            let physics = world();
            let mut s = Strikes::default();
            let from = Vec3::new(-100.0, 400.0, 0.0);
            drop(&mut s, 9, from, Vec3::NEG_Y * 60.0, Fuse::Time(2.0), None);
            let (t, at) = run(&mut s, &physics, 10.0, |_, _| {}).unwrap();
            assert!((t - 2.0).abs() <= DT, "{t}");
            assert!(at.y > 250.0 && at.y < 300.0, "{at}");
        }

        /// A `time` 20 bomb let go 100 m up hits the ground first: the
        /// impact sets it off whatever its fuse.
        #[test]
        fn a_timed_bomb_that_lands_first_goes_off_on_the_ground() {
            let physics = world();
            let mut s = Strikes::default();
            let from = Vec3::new(-100.0, 100.0, 0.0);
            drop(&mut s, 9, from, Vec3::NEG_Y * 60.0, Fuse::Time(20.0), None);
            let (t, at) = run(&mut s, &physics, 10.0, |_, _| {}).unwrap();
            assert!(t < 2.5, "{t}");
            assert!(at.y.abs() < 0.5, "{at}");
        }

        /// A guided bomb with a `proximity` 8 fuse making for a truck that
        /// drives off at 15 m/s: it turns after it and goes off within 8 m
        /// of where the truck has got to, above the ground.
        #[test]
        fn a_proximity_bomb_goes_off_near_a_moving_target() {
            let physics = world();
            let mut s = Strikes::default();
            drop(
                &mut s,
                9,
                Vec3::new(-150.0, 150.0, 0.0),
                Vec3::new(60.0, -60.0, 0.0),
                Fuse::Proximity(8.0),
                Some(4),
            );
            s.shells[0].homing = Some((120.0, 120.0));
            let truck = |t: f32| Vec3::new(0.0, 1.5, 15.0 * t);
            let mut last = truck(0.0);
            let (t, at) = run(&mut s, &physics, 10.0, |s, t| {
                last = truck(t);
                s.target_moved(4, last);
            })
            .unwrap();
            assert!(at.distance(last) <= 8.0 + 1e-3, "{t}: {at} vs {last}");
            assert!(at.y > 1.0, "in the air: {at}");
        }

        /// The same bomb whose truck is destroyed (removed) on the way: its
        /// proximity fuse turns to impact and it goes off on the ground.
        #[test]
        fn a_proximity_bomb_whose_target_is_lost_goes_off_on_impact() {
            let physics = world();
            let mut s = Strikes::default();
            drop(
                &mut s,
                9,
                Vec3::new(-150.0, 150.0, 0.0),
                Vec3::new(60.0, -60.0, 0.0),
                Fuse::Proximity(8.0),
                Some(4),
            );
            s.target_moved(4, Vec3::new(0.0, 1.5, 0.0));
            let (_, at) = run(&mut s, &physics, 10.0, |s, t| {
                if t > 0.5 && t < 0.5 + DT {
                    s.target_gone(4);
                }
            })
            .unwrap();
            assert!(at.y.abs() < 0.5, "on the ground: {at}");
            assert!(s.shells.is_empty(), "gone off, not left flying");
        }

        /// A `proximity` 8 bomb aimed at a target behind the tower flies
        /// into the tower: impact, on its face, nowhere near the target.
        #[test]
        fn a_proximity_bomb_blocked_by_a_building_goes_off_on_it() {
            let physics = world();
            let mut s = Strikes::default();
            drop(
                &mut s,
                9,
                Vec3::new(0.0, 20.0, 100.0),
                Vec3::new(0.0, 0.0, 80.0),
                Fuse::Proximity(8.0),
                Some(4),
            );
            let behind = Vec3::new(0.0, 20.0, 260.0);
            s.target_moved(4, behind);
            let (_, at) = run(&mut s, &physics, 10.0, |_, _| {}).unwrap();
            assert!((at.z - 190.0).abs() < 0.5, "on the tower's face: {at}");
            assert!(at.distance(behind) > 60.0);
        }

        /// The cluster bomb's `obstructed` 30, falling on the tower: it opens
        /// about 30 m over the roof (60 m), not 30 m over the ground.
        #[test]
        fn an_obstructed_bomb_opens_over_the_roof() {
            let physics = world();
            let mut s = Strikes::default();
            drop(
                &mut s,
                9,
                Vec3::new(0.0, 300.0, 200.0),
                Vec3::NEG_Y * 80.0,
                Fuse::Obstructed(30.0),
                None,
            );
            let (_, at) = run(&mut s, &physics, 10.0, |_, _| {}).unwrap();
            assert!(at.y > 60.0 + 30.0 - 80.0 * DT * 2.0 && at.y <= 92.0, "{at}");
        }

        /// A flyby over the tower at 40 m is raised to clear it: its mark is
        /// at the roof (60 m) plus half its size, and it reports that.
        #[test]
        fn a_flyby_over_a_tower_is_raised_to_clear_it() {
            let physics = world();
            let mut s = flyby([0.0, 40.0, -300.0], [0.0, 40.0, 200.0], 120.0);
            for _ in 0..400 {
                s.step(&physics, DT);
                for j in &s.jets {
                    // Never inside the tower.
                    let d = (j.at - TOWER).abs();
                    assert!(!(d.x < 10.0 && d.y < 30.0 && d.z < 10.0), "{}", j.at);
                }
            }
            let (_, mark) = s.arrived[0];
            assert!((mark.y - (60.0 + FLYBY_SIZE * 0.5)).abs() < 1e-3, "{mark}");
            // A 1.5 m pole 3.5 m off the mark, between where a ring of
            // samples would look, still raises it.
            let mut p = world();
            p.add_static(
                StaticKey::Object(2),
                &CollisionShape::cuboid(Vec3::new(0.75, 40.0, 0.75)),
                Vec3::new(-200.0 + 3.5 * 0.38, 40.0, -100.0 + 3.5 * 0.92),
                Quat::IDENTITY,
            );
            p.step(DT);
            let mut s = flyby([0.0, 40.0, -300.0], [-200.0, 40.0, -100.0], 120.0);
            s.step(&p, DT);
            assert!((s.jets[0].to.y - 85.0).abs() < 1e-3, "{}", s.jets[0].to);
            // Over open ground at 40 m it stays at 40 m.
            let mut s = flyby([0.0, 40.0, -300.0], [-200.0, 40.0, -100.0], 120.0);
            s.step(&physics, DT);
            assert_eq!(s.jets[0].to.y, 40.0);
        }
    }
}
