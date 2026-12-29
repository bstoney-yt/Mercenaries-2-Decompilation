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
use m2_game::airstrike::{Fuse, Launch};
use m2_game::api::Command;
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::DrawQueue;
use std::collections::HashMap;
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
/// The size a flyby plane's path is laid for when its physics gives none,
/// metres (0x820BAEEC). Inferred: right for every plane; the 360 takes its
/// physics record's +0x90, which the port does not read.
const FLYBY_SIZE: f32 = 10.0;
/// A flyby starts at least this many [`PLANE_SIZE`]s inside the map
/// (0x820BB6AC, `World_ClampInsideBounds` 0x823953D8).
const START_INSIDE: f32 = 1.5;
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
    /// Its path is still to be laid over what stands where it starts
    /// ([`over_start`]): on its first step, which has the world.
    unlaid: bool,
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
    /// Its fuse, the value what is left of it.
    fuse: Fuse,
    /// What an obstructed fuse's ray met last frame
    /// (`RuntimeAirstrikeProjectile` +0x20).
    ahead: Option<Vec3>,
    /// Its template's own speed, m/s, which that ray's length goes by;
    /// `None` with no `ControllerVelocity` record, when it casts none.
    own_speed: Option<f32>,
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
    /// Whose the ordnance in flight is, by its guid, where the script said
    /// ([`Strikes::hers`]).
    owners: HashMap<u32, u32>,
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
            unlaid: false,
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

/// Where a flyby from `from` over `to` (both at its altitude) starts and
/// what mark it flies over, for a plane of `size`: its start kept inside
/// the map, and both raised to clear the ground and the objects at its
/// **start** by half its size. What stands at the mark does not count here.
///
/// From the 360 code (`Airstrike_Flyby` 0x82392AE8): the ground's height
/// (0x82194E20) and the search for objects (0x82154020) are both asked at
/// the start; the height found is the mark's too. By itself the ground
/// raises only a start at or under it (0x82392CB8); one less than half the
/// size over it is raised when the search finds the terrain (0x82392D54).
/// Inferred: the search finds it whenever the ground is that near, so both
/// are one rule here and the mark goes up with the start. Not ported:
/// state 1 (0x82393010), which then goes round and over what is in the
/// path's way.
fn over_start(physics: &Physics, from: Vec3, to: Vec3, size: f32) -> (Vec3, Vec3) {
    let inside = Vec3::splat(MAP_HALF - START_INSIDE * PLANE_SIZE);
    let mut from = from.clamp(-inside, inside);
    let half = size * 0.5;
    if let Some(ground) = physics.terrain_height(from.x, from.z) {
        from.y = from.y.max(ground + half);
    }
    if let Some(top) = physics.clear_of_statics(from, half) {
        from.y = from.y.max(top + half);
    }
    (from, to.with_y(to.y.max(from.y)))
}

/// A flyby's path from `from` over `to` ([`CLIMB`]).
fn flyby_path(from: Vec3, to: Vec3) -> Vec<Vec3> {
    let way = to - from;
    let rise = way.length() * CLIMB + way.y;
    let on = Vec3::new(way.x, rise, way.z);
    vec![from, (from + to) * 0.5, to, to + on, to + on * 2.0]
}

impl Shell {
    /// Whether its fuse sets it off this frame, `dt` long, now that it has
    /// moved `moved` metres to where it is.
    ///
    /// From the 360 code (`Ordnance_FuseStep` 0x82391678):
    /// - impact: never by itself;
    /// - distance, time: once the value, less what it flew or the frame's
    ///   time each frame, is 0 or less;
    /// - proximity: its target's place within the value;
    /// - obstructed: what last frame's ray met within the value of where it
    ///   is now; or, heading down, the point the value ahead of it at or
    ///   under the **water**'s surface (`Water_HeightAt` 0x821D15A0; the
    ///   ground is the ray's to find). Else it casts the next frame's ray,
    ///   the value and twice a frame's flight at its template's speed long,
    ///   if its template has a `ControllerVelocity` record; a speed of 0
    ///   there leaves the value alone.
    ///
    /// Inferred: it is tested where it has come to, after its move.
    /// Not ported: a proximity fuse also looks the value ahead for its
    /// target's collision shape (0x823959D0).
    fn fuse_goes_off(&mut self, physics: &Physics, moved: f32, dt: f32) -> bool {
        let within = |p: Vec3, v: f32| p.distance_squared(self.at) <= v * v;
        match &mut self.fuse {
            Fuse::Impact => false,
            Fuse::Distance(left) => {
                *left -= moved;
                *left <= 0.0
            }
            Fuse::Time(left) => {
                *left -= dt;
                *left <= 0.0
            }
            Fuse::Proximity(near) => self.target.is_some_and(|t| within(t, *near)),
            Fuse::Obstructed(near) => {
                let near = *near;
                if self.ahead.take().is_some_and(|p| within(p, near)) {
                    return true;
                }
                let facing = self.velocity.normalize_or(Vec3::NEG_Y);
                let look = self.at + facing * near;
                if facing.y < 0.0
                    && physics.water_at(look.x, look.z).is_some_and(|level| {
                        look.y <= m2_engine::sea::surface(level, look.x, look.z, physics.time())
                    })
                {
                    return true;
                }
                if let Some(speed) = self.own_speed {
                    self.ahead = physics
                        .cast_ray(self.at, facing, speed * dt * 2.0 + near)
                        .map(|(d, _)| self.at + facing * d);
                }
                false
            }
        }
    }
}

impl Strikes {
    /// Whether what ordnance `guid`, gone off, does is held against her:
    /// its script named no owner, or her, or the vehicle she is in
    /// (`vehicle`). Forgets the owner.
    ///
    /// From the 360 code: a strike's owner (the vehicle's guid for one in
    /// a seat) is put among the `Suspect`s (store 0x83658534) as class 5
    /// for 15 s as the ordnance is made (`Ordnance_Spawn` 0x82391B88,
    /// `NoiseClass_Set` 0x822F1A60). Who is held to have done a hit is the
    /// likeliest suspect (0x822F1FB0, `Interest_PickBest` 0x822F2898),
    /// where class 5 counts 0.6 for a blast and firing a bullet nothing. So
    /// AllCon002's shells, whose owner is China, are not hers. Inferred:
    /// the named owner is always the one picked. On the 360 she can be,
    /// having fired a rocket, thrown or laid a charge in the seconds
    /// before. Unchanged, not the 360's: with no owner named it is hers.
    pub fn hers(&mut self, guid: u32, vehicle: Option<u32>) -> bool {
        self.owners
            .remove(&guid)
            .is_none_or(|o| o == m2_game::mission::PLAYER || Some(o) == vehicle)
    }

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

    /// Where the targets of the shells with a proximity fuse are now
    /// (`place`, by guid); one whose target is gone goes off on impact
    /// from then on (from the 360 code, `Ordnance_FuseStep` 0x82391678).
    pub fn follow_targets(&mut self, place: impl Fn(u32) -> Option<Vec3>) {
        for s in &mut self.shells {
            if !matches!(s.fuse, Fuse::Proximity(_)) {
                continue;
            }
            match s.target_object.and_then(&place) {
                Some(at) => s.target = Some(at),
                None => s.fuse = Fuse::Impact,
            }
        }
    }

    /// Starts what command `c` flies, if it is a strike's.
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
                    unlaid: true,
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
                owner,
            } => {
                self.owners.extend(owner.map(|o| (*guid, o)));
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
                    fuse: *fuse,
                    ahead: None,
                    own_speed: info.filter(|i| i.controlled).map(|i| i.speed),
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
        for j in self.jets.iter_mut().filter(|j| j.unlaid) {
            let (from, to) = over_start(physics, j.at, j.to, FLYBY_SIZE);
            *j = Jet {
                guid: j.guid,
                model: j.model,
                sound_set: j.sound_set,
                ..Jet::new(flyby_path(from, to), j.speed)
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
        let owners = &mut self.owners;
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
            let from = s.at;
            s.at += step;
            s.velocity = bent;
            let off = hit
                .or_else(|| s.fuse_goes_off(physics, length, dt).then_some(s.at))
                .or_else(|| s.timer.filter(|&t| s.age >= t).map(|_| from));
            if let Some(at) = off {
                burst.push((s.guid, s.template, at));
                return false;
            }
            if s.age >= LIFETIME {
                owners.remove(&s.guid);
                return false;
            }
            true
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

    /// A strike is hers by its owner: her, her vehicle, or none named.
    #[test]
    fn a_strikes_owner_says_whether_it_is_hers() {
        let hers = |owner| {
            let mut s = Strikes::default();
            let shell = Command::Ordnance {
                guid: 9,
                what: "Test Bomb".into(),
                at: [0.0; 3],
                launch: m2_game::airstrike::Launch::Velocity([0.0; 3]),
                fuse: m2_game::airstrike::Fuse::Impact,
                target: None,
                owner,
            };
            s.start(&shell, &Templates::default());
            let hers = s.hers(9, Some(0x90));
            assert!(s.owners.is_empty(), "forgotten once it has gone off");
            hers
        };
        assert!(hers(Some(m2_game::mission::PLAYER)));
        assert!(hers(Some(0x90)), "the vehicle she is in");
        assert!(hers(None));
        assert!(!hers(Some(0x40)), "another's");
        assert!(!hers(Some(0x91)), "another vehicle");
    }

    /// Ordnance that never lands is given up, and its owner forgotten.
    #[test]
    fn a_lost_shells_owner_is_forgotten() {
        let mut s = Strikes::default();
        let shell = Command::Ordnance {
            guid: 9,
            what: "Test Bomb".into(),
            at: [0.0; 3],
            launch: m2_game::airstrike::Launch::Velocity([0.0; 3]),
            fuse: m2_game::airstrike::Fuse::Impact,
            target: None,
            owner: Some(0x40),
        };
        s.start(&shell, &Templates::default());
        let physics = Physics::new();
        s.step(&physics, 0.1);
        assert_eq!(s.owners.len(), 1);
        s.step(&physics, LIFETIME);
        assert!(s.owners.is_empty() && s.burst.is_empty());
    }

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

    /// Fuses and flybys in a small world: 800 m of ground at height 0, a
    /// tower 60 m high and 20 m across at (0, 200), and the sea, whose
    /// level each test sets, stepped at 30 Hz.
    mod in_a_world {
        use super::*;
        use m2_engine::physics::{CollisionShape, StaticKey};

        const DT: f32 = 1.0 / 30.0;

        fn world() -> Physics {
            let mut p = Physics::default();
            let mut add = |key, half, at| {
                p.add_static(key, &CollisionShape::cuboid(half), at, Quat::IDENTITY);
            };
            add(
                StaticKey::Cell(1),
                Vec3::new(400.0, 0.5, 400.0),
                Vec3::NEG_Y * 0.5,
            );
            add(
                StaticKey::Object(1),
                Vec3::new(10.0, 30.0, 10.0),
                Vec3::new(0.0, 30.0, 200.0),
            );
            // One step brings them into the ray queries.
            p.step(DT);
            p
        }

        /// A bomb whose template has a speed, that of `v`.
        fn bomb(at: Vec3, v: Vec3, fuse: Fuse, target: Option<u32>) -> Strikes {
            let mut s = Strikes::default();
            s.start(
                &Command::Ordnance {
                    guid: 9,
                    what: "Test Bomb".into(),
                    at: at.to_array(),
                    launch: Launch::Velocity(v.to_array()),
                    fuse,
                    target: target.map(|g| (Some(g), [0.0; 3])),
                    owner: Some(1),
                },
                &Templates::default(),
            );
            s.shells[0].own_speed = Some(v.length());
            s.shells[0].gravity = 0.0;
            s
        }

        /// Steps until it goes off: after how many steps, and where.
        /// `each` runs before every step, with how many went before.
        fn run(
            s: &mut Strikes,
            physics: &Physics,
            mut each: impl FnMut(&mut Strikes, u32),
        ) -> (u32, Vec3) {
            for i in 0..600 {
                each(s, i);
                s.step(physics, DT);
                if let Some(&(_, _, at)) = s.burst.first() {
                    assert!(s.shells.is_empty());
                    return (i + 1, at);
                }
            }
            panic!("it never went off");
        }

        #[test]
        fn a_time_fuse_goes_off_in_the_air_when_its_time_is_up() {
            let (p, from) = (world(), Vec3::new(-100.0, 400.0, 0.0));
            let mut s = bomb(from, Vec3::NEG_Y * 60.0, Fuse::Time(2.0), None);
            let (n, at) = run(&mut s, &p, |_, _| {});
            assert!((60..=61).contains(&n), "2 s at 30 Hz: {n}");
            assert!((at.y - 280.0).abs() < 2.1, "{at}");
            // The ground comes first: it goes off there all the same.
            let from = from.with_y(100.0);
            let mut s = bomb(from, Vec3::NEG_Y * 60.0, Fuse::Time(20.0), None);
            assert!(run(&mut s, &p, |_, _| {}).1.y.abs() < 0.1);
        }

        #[test]
        fn a_distance_fuse_goes_off_where_the_frame_that_uses_it_up_ends() {
            let (p, from) = (world(), Vec3::new(-100.0, 400.0, 0.0));
            // 2 m a frame: 5 m are used up in the third.
            let mut s = bomb(from, Vec3::NEG_Y * 60.0, Fuse::Distance(5.0), None);
            let (n, at) = run(&mut s, &p, |_, _| {});
            assert_eq!(n, 3);
            assert!((at.y - 394.0).abs() < 1e-2, "{at}");
        }

        /// It follows its target as it drives off, and goes off on the first
        /// frame that ends within its 8 m.
        #[test]
        fn a_proximity_fuse_goes_off_near_its_moving_target() {
            let (p, from) = (world(), Vec3::new(-100.0, 100.0, 0.0));
            let mut s = bomb(from, Vec3::NEG_Y * 60.0, Fuse::Proximity(8.0), Some(4));
            let truck = |i: u32| Vec3::new(-100.0, 40.0 - i as f32 * 0.5, 0.0);
            let mut last = Vec3::ZERO;
            let (n, at) = run(&mut s, &p, |s, i| {
                last = truck(i);
                s.follow_targets(|g| (g == 4).then_some(last));
            });
            assert!(at.distance(last) <= 8.0, "{at}, {last}");
            // A frame before, it was still outside.
            let before = at + Vec3::Y * 2.0;
            assert!(before.distance(truck(n - 2)) > 8.0, "{before}");
        }

        #[test]
        fn a_proximity_fuse_whose_target_is_gone_goes_off_on_impact() {
            let (p, from) = (world(), Vec3::new(-100.0, 100.0, 0.0));
            let mut s = bomb(from, Vec3::NEG_Y * 60.0, Fuse::Proximity(8.0), Some(4));
            let mark = Vec3::new(-100.0, 20.0, 0.0);
            let (_, at) = run(&mut s, &p, |s, i| {
                s.follow_targets(|_| (i < 10).then_some(mark));
            });
            assert!(at.y.abs() < 0.1, "on the ground: {at}");
        }

        /// Falling 2.7 m a frame at a roof 60 m up with an `obstructed` 30:
        /// it goes off on the first frame that ends within 30 m of what the
        /// ray of the frame before met.
        #[test]
        fn an_obstructed_fuse_measures_from_where_it_is_to_last_frames_hit() {
            let (p, from) = (world(), Vec3::new(0.0, 100.0, 200.0));
            let v = Vec3::NEG_Y * 81.0;
            let mut s = bomb(from, v, Fuse::Obstructed(30.0), None);
            let (n, at) = run(&mut s, &p, |_, _| {});
            // 100 - 4 x 2.7 = 89.2.
            assert_eq!(n, 4);
            assert!((at.y - 89.2).abs() < 1e-2, "{at}");
            // Already that near, it goes off a frame after its first look.
            let mut s = bomb(from.with_y(80.0), v, Fuse::Obstructed(30.0), None);
            assert_eq!(run(&mut s, &p, |_, _| {}).0, 2);
        }

        /// 0x82391AB0 asks for the `ControllerVelocity` record, not for a
        /// speed in it: with one of speed 0 it still looks its value ahead,
        /// with none it hits the roof.
        #[test]
        fn an_obstructed_fuse_needs_a_velocity_record_but_no_speed() {
            let p = world();
            for controlled in [true, false] {
                let mut t = Templates::default();
                t.names.insert(0x8000_0001, "Slow Bomb".into());
                t.ordnance.projectiles.insert(
                    0x8000_0001,
                    m2_engine::ordnance::ProjectileInfo {
                        controlled,
                        ..Default::default()
                    },
                );
                let mut s = Strikes::default();
                s.start(
                    &Command::Ordnance {
                        guid: 9,
                        what: "Slow Bomb".into(),
                        at: [0.0, 100.0, 200.0],
                        launch: Launch::Velocity([0.0, -60.0, 0.0]),
                        fuse: Fuse::Obstructed(30.0),
                        target: None,
                        owner: None,
                    },
                    &t,
                );
                let y = run(&mut s, &p, |_, _| {}).1.y;
                if controlled {
                    // A frame after it first ends within 30 m of the roof.
                    assert!((86.0..=88.1).contains(&y), "{y}");
                } else {
                    assert!((y - 60.0).abs() < 0.1, "{y}");
                }
            }
        }

        /// The water sets it off heading down, which no ray meets.
        #[test]
        fn an_obstructed_fuse_goes_off_over_water() {
            let mut p = world();
            p.set_water(50.0);
            let from = Vec3::new(-100.0, 200.0, 0.0);
            let v = Vec3::NEG_Y * 60.0;
            let mut s = bomb(from, v, Fuse::Obstructed(30.0), None);
            let (_, at) = run(&mut s, &p, |_, _| {});
            // 30 m over the sea, give or take its waves and a frame.
            assert!((at.y - 80.0).abs() < 2.0 + m2_engine::sea::RISE, "{at}");
            // Flying level just over it, it does not.
            let mut s = bomb(
                from.with_y(51.0),
                Vec3::X * 60.0,
                Fuse::Obstructed(30.0),
                None,
            );
            for _ in 0..30 {
                s.step(&p, DT);
            }
            assert!(s.burst.is_empty());
        }

        /// The jet's path after its first step: its start and its mark.
        fn laid(p: &Physics, from: [f32; 3], to: [f32; 3]) -> (Vec3, Vec3) {
            let mut s = flyby(from, to, 100.0);
            s.step(p, DT);
            (s.jets[0].path[0], s.jets[0].to)
        }

        /// The ground and the tower at its start raise the whole flyby, and
        /// the tower at its mark does not (0x82392AE8 asks at the start).
        #[test]
        fn a_flyby_is_raised_over_what_stands_where_it_starts() {
            let p = world();
            let (open, tower) = ([0.0, -200.0], [0.0, 200.0]);
            let at = |[x, z]: [f32; 2], y: f32| [x, y, z];
            // Over open ground at 40 m, and with the tower at its mark.
            let (from, to) = laid(&p, at(open, 40.0), at(tower, 40.0));
            assert_eq!((from.y, to.y), (40.0, 40.0));
            // Under the ground plus half its size (5 m).
            let (from, to) = laid(&p, at(open, -20.0), at(tower, -20.0));
            assert!(
                (from.y - 5.0).abs() < 1e-2 && to.y == from.y,
                "{from}, {to}"
            );
            // Over the tower: its origin (30 m) and its box's diagonal
            // (20 x 60 x 20), and half its size.
            let (from, to) = laid(&p, at(tower, 40.0), at(open, 40.0));
            let clear = 30.0 + Vec3::new(20.0, 60.0, 20.0).length() + 5.0;
            assert!(
                (from.y - clear).abs() < 1e-2 && to.y == from.y,
                "{from}, {to}"
            );
        }

        /// One from outside the map comes in from just inside its edge.
        #[test]
        fn a_flyby_from_outside_the_map_starts_inside_it() {
            let mut s = flyby([5000.0, 100.0, 0.0], [3000.0, 100.0, 0.0], 100.0);
            s.step(&world(), DT);
            assert!(s.gone.is_empty());
            assert_eq!(s.jets[0].path[0], Vec3::new(4066.0, 100.0, 0.0));
        }
    }
}
