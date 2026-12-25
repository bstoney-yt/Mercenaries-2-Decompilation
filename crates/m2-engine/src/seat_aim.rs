//! The two seated sub-graphs of the 360's animation driver that aim:
//! the drive-by (`InVehicle` `DriveBy`, handle 0x1BEB81AA) and the seat
//! idle a gunner's seat plays (handles 0x847AD822 and 0xE22B6FE7).
//!
//! Both blend three clips by the aim's pitch and scrub all three by its
//! yaw: each clip is a sweep across the aim's yaw, held at the point
//! the yaw gives ([`sweep_fraction`]), and the pitch weights them
//! ([`pitch_weights`]). The seat idle also turns the gunner on the seat
//! after the gun, stepping round with a clip of its own once the gun
//! is more than [`SEAT_TURN_AT`] off ([`SeatTurn`]).
//!
//! # Provenance
//!
//! From the 360 code (traced 2026-12-10):
//!
//! - Drive-by: `AnimDriveBy_Create` 0x827FD0A8 (kind 0xF) plays the
//!   handles 0xFD5A4121, 0xA4D614A9 and 0xACC73255 into a three-track
//!   blend weighted 0, 1, 0 (tracks +0x5C, +0x60, +0x64). Its step
//!   (vtable 0x8206E3C0 slot 0x40, 0x827FD6F8) reads the rider's seat
//!   record (table 0x836572EC) +0x18 and +0x24, or, when the seat has a
//!   controller weapon (table 0x83656A90), that weapon's 0x82276228 and
//!   the negated 0x82276388. The first is weighted ([`pitch_weights`],
//!   the static 0x82E6ED08 = 35 degrees), the second scrubs
//!   ([`sweep_fraction`], 0x82E6ED34 = 45 and 0x82E6ED14 = -45
//!   degrees). The statics are set by the initializers at 0x82A29A38 to
//!   0x82A29A90 from the floats 35, 45 and -45 (0x820F8DC0, 0x8206E470,
//!   0x820F9630) times the degree (0x82E6ED38, pi over 180).
//! - Seat idle: `AnimSeatIdle_Create` 0x827FDBA0 (kind 0xE) plays the
//!   handles 0x299DC9C3, 0xDC2A4F61 and 0x77B6E2B1 into the same kind of
//!   blend; its step (vtable 0x8206E908 slot 0x40, 0x827FEC70) weights
//!   them by the weapon's 0x82276228 over 35 degrees (0x82E6ED3C) and
//!   scrubs them by the gunner's turn from the gun over -45 to 45
//!   degrees (0x82E6ED68, 0x82E6ED48), and turns the gunner after the
//!   gun ([`SeatTurn`]: 0x82E6ED74 = 40 degrees, 0x82E6ED6C = 82.5
//!   degrees a second; the step clips 0x01A54C41 and 0xE10DBEA4 played
//!   at rate 1 (0x8206E6A8), faded in over 0.1 s (0x8206E6AC) and out
//!   over 0.3 s (0x8206E6B0)).
//!
//! The weapon's angles are its turret record's (store 0x83656A90): 0x82276228
//! reads its pitch (+0x10), 0x82276388 its yaw (+0xC), as
//! `Turret_StepPitch` 0x822749E8 and `Turret_StepYaw` 0x82274530 keep them
//! (docs/fidelity/vehicle-weapons.md). From samples (2026-12-10): the
//! stance and action table gives the seat idle's handles to eleven seats'
//! `InVehicle` `Idle` (0xE22B6FE7 on six, the M151's gunner's `1b217b8a`
//! among them; 0x847AD822 on five, the emplaced guns' `3a7f35d1` among
//! them), whose three clips the vehicle table gives 30 times each; the
//! drive-by's 0x1BEB81AA goes to seat `12531eb9`, but no vehicle table row
//! gives its three clips.
//!
//! The sign is the port's: `Turret_Create` 0x82273428 packs a per-turret
//! axis remap (+0x5C) from the record's `YawRotationAxis`,
//! `YawForwardAxis`, `PitchRotationAxis` and `PitchForwardAxis`, and with
//! their authored Y, Z, X, Z it leaves the aim point as it is; `Vec3_DirTo`
//! 0x82855078 then gives the yaw as atan2(x, z) and the pitch as
//! asin(y / length), as `turret_angles` in the alpha does. The gunner's
//! heading (+0xAC) starts at 0 and turns him, and his place, about the
//! yaw bone ([`seat_place`]).
//!
//! **Open** (not established by the code read so far, left out): the
//! seat record's +0x18 and +0x24 (the drive-by's angles without a
//! weapon); whether a track's fade is linear (the port takes it so from
//! its rate, 1 over the fade time, 0x827FA620 and 0x827FA6F0); a step
//! that starts while the last one still fades out (the port replaces
//! it); the order in which a difference is laid on (the port's
//! `Local::layered`, as the alpha's other additive layers: the 360's
//! helpers 0x82193548 and 0x82193E78 are vector code not decoded). The
//! port has no drive-by action. It plays the seat idle (`hijack.rs`) for
//! her on an emplaced gun and in a vehicle's gunner seat, and for AI
//! riders in a seat idle seat: a vehicle's gunners by their seat's turret
//! angles, the emplaced guns' crews at rest (no one turns those guns in
//! the port, so their angles are 0). A vehicle's gunner on a turret that
//! rides the main turret is placed by the vehicle's body, as all the
//! port's riders are.

/// The pitch over which the three clips go from the middle one to an
/// end one, radians (35 degrees: 0x82E6ED08 and 0x82E6ED3C).
pub const PITCH_RANGE: f32 = 35.0 * std::f32::consts::PI / 180.0;
/// The yaw at the start of each clip, radians (-45 degrees: 0x82E6ED14
/// and 0x82E6ED48).
pub const SWEEP_FROM: f32 = -45.0 * std::f32::consts::PI / 180.0;
/// The yaw at the end of each clip, radians (45 degrees: 0x82E6ED34 and
/// 0x82E6ED68).
pub const SWEEP_TO: f32 = 45.0 * std::f32::consts::PI / 180.0;
/// How far the gun may get from the gunner before he steps round,
/// radians (40 degrees: 0x82E6ED74).
pub const SEAT_TURN_AT: f32 = 40.0 * std::f32::consts::PI / 180.0;
/// How fast the gunner turns while stepping round, rad/s (82.5 degrees
/// a second: 0x82E6ED6C).
pub const SEAT_TURN_RATE: f32 = 82.5 * std::f32::consts::PI / 180.0;
/// The step clips' fade in and out, seconds (0x8206E6AC, 0x8206E6B0).
pub const STEP_FADE: (f32, f32) = (0.1, 0.3);

use m2_math::glam::{Mat4, Quat, Vec3};

/// The drive-by's clips, in the blend's track order (+0x5C, +0x60,
/// +0x64): the one weighted for a positive pitch, the middle, the one
/// for a negative pitch.
pub const DRIVE_BY: [u32; 3] = [0xfd5a_4121, 0xa4d6_14a9, 0xacc7_3255];
/// The seat idle's three clips, in the same order.
pub const SEAT_IDLE: [u32; 3] = [0x299d_c9c3, 0xdc2a_4f61, 0x77b6_e2b1];
/// The seat idle's two additive layers ([`SeatIdle::layers`]): the
/// fidget, always on, and the firing clip, on while the gun fires.
pub const SEAT_LAYERS: [u32; 2] = [0x3242_6824, 0xdb74_bcbc];
/// How fast the firing layer fades in and out, seconds (0x8200A984).
pub const FIRE_FADE: f32 = 0.1;
/// The seat idle's step clips: the gun more than [`SEAT_TURN_AT`] one
/// way (the turn from the gun positive) and the other.
pub const SEAT_STEPS: [u32; 2] = [0x01a5_4c41, 0xe10d_bea4];

/// The three tracks' weights for `pitch` (radians), in [`DRIVE_BY`]
/// order: the middle one fades to the end one on the pitch's side by
/// [`PITCH_RANGE`] (0x827FD6F8, 0x827FEC70).
pub fn pitch_weights(pitch: f32) -> [f32; 3] {
    let t = (pitch.abs() / PITCH_RANGE).clamp(0.0, 1.0);
    if pitch <= 0.0 {
        [0.0, 1.0 - t, t]
    } else {
        [t, 1.0 - t, 0.0]
    }
}

/// Where each clip is held for `yaw` (radians), as a fraction of its
/// length: [`SWEEP_FROM`] its start, [`SWEEP_TO`] its end.
pub fn sweep_fraction(yaw: f32) -> f32 {
    ((yaw - SWEEP_FROM) / (SWEEP_TO - SWEEP_FROM)).clamp(0.0, 1.0)
}

fn wrap(a: f32) -> f32 {
    let a = (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU);
    a - std::f32::consts::PI
}

/// The seat idle's turn of the gunner after the gun (0x827FEC70, its
/// +0xAC and state +0xB0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatTurn {
    /// The gunner's heading on the seat, radians.
    pub heading: f32,
    /// The step clip under way ([`SEAT_STEPS`] index), if any.
    pub step: Option<usize>,
}

impl SeatTurn {
    pub fn new(heading: f32) -> Self {
        Self {
            heading,
            step: None,
        }
    }

    /// The gunner's turn from the gun at heading `gun`, -pi..pi: what
    /// scrubs the clips ([`sweep_fraction`]).
    pub fn off(&self, gun: f32) -> f32 {
        wrap(self.heading - gun)
    }

    /// One step of `dt` seconds with the gun at `gun`; `step_done`: the
    /// step clip under way has played through. Returns the step clip
    /// that starts this step, if one does.
    ///
    /// Not stepping: past [`SEAT_TURN_AT`] the turn from the gun starts
    /// step 0 when positive, step 1 when negative. Stepping: the heading
    /// turns at [`SEAT_TURN_RATE`] (down for step 0, up for step 1),
    /// held at most [`SEAT_TURN_AT`] behind the gun; the step ends when
    /// its clip has played or the turn is past [`SEAT_TURN_AT`] the
    /// other way.
    pub fn step(&mut self, gun: f32, step_done: bool, dt: f32) -> Option<usize> {
        match self.step {
            None => {
                let off = self.off(gun);
                if off > SEAT_TURN_AT {
                    self.step = Some(0);
                } else if off < -SEAT_TURN_AT {
                    self.step = Some(1);
                }
                self.step
            }
            Some(s) => {
                let sign = if s == 0 { -1.0 } else { 1.0 };
                self.heading = wrap(self.heading + sign * SEAT_TURN_RATE * dt);
                let mut off = self.off(gun);
                if s == 0 && off > SEAT_TURN_AT {
                    self.heading = wrap(gun + SEAT_TURN_AT);
                    off = SEAT_TURN_AT;
                } else if s == 1 && off < -SEAT_TURN_AT {
                    self.heading = wrap(gun - SEAT_TURN_AT);
                    off = -SEAT_TURN_AT;
                }
                let past = if s == 0 {
                    off < -SEAT_TURN_AT
                } else {
                    off > SEAT_TURN_AT
                };
                if step_done || past {
                    self.step = None;
                }
                None
            }
        }
    }
}

/// The seat idle's pose for one step: the three clips' weights
/// ([`pitch_weights`]) and where each is held ([`sweep_fraction`] of the
/// gunner's turn from the gun), and the gunner's heading on the seat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatIdlePose {
    pub weights: [f32; 3],
    pub sweep: f32,
    pub heading: f32,
    /// The step clip laid over the legs ([`StepLayer`]), if one is on.
    pub step: Option<StepLayer>,
}

/// A step clip on the seat idle's legs (0x827FEC70): its track takes
/// the `LowerBody` partition (0xDB9C23DC), and while it fades in over
/// [`STEP_FADE`]'s 0.1 s the whole-body aim track fades out and an
/// `UpperBody` (0x79691A2F) aim track fades in, the same clips; when the
/// step ends the three fade back over 0.3 s. Each pair's weights sum to
/// 1 throughout, so the upper body keeps the aim and the legs go from
/// the aim to the step clip by [`StepLayer::weight`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepLayer {
    /// [`SEAT_STEPS`] index.
    pub clip: usize,
    /// How far into the clip, seconds (it plays at rate 1 while the
    /// step lasts and is not moved on once it ends).
    pub time: f32,
    /// Its share of the legs, 0 to 1.
    pub weight: f32,
    /// Fading in (else out).
    pub rising: bool,
}

/// The seat idle sub-graph's state (0x827FEC70): the gunner's turn
/// after the gun, and how long the step clip under way has played (it
/// plays at rate 1, 0x8206E6A8, so its length is its time).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatIdle {
    pub turn: SeatTurn,
    stepped: f32,
    layer: Option<StepLayer>,
    /// The fidget's time, and the firing clip's time and weight.
    fidget: f32,
    fire: (f32, f32),
}

impl Default for SeatIdle {
    fn default() -> Self {
        Self::new()
    }
}

impl SeatIdle {
    /// The gunner facing along the seat (+0xAC starts at 0).
    pub fn new() -> Self {
        Self {
            turn: SeatTurn::new(0.0),
            stepped: 0.0,
            layer: None,
            fidget: 0.0,
            fire: (0.0, 0.0),
        }
    }

    /// One step of `dt` seconds with the turret's yaw `yaw` and pitch
    /// `pitch` (its record's +0xC and +0x10: radians, the yaw about the
    /// yaw bone's up axis toward +x from forward +z, the pitch up
    /// positive, `Turret_StepYaw` 0x82274530 and `Turret_StepPitch`
    /// 0x822749E8 through `Vec3_DirTo` 0x82855078); `steps`: the two step
    /// clips' lengths, seconds ([`SEAT_STEPS`] order). Returns the pose
    /// and the step clip that starts now, if one does.
    pub fn tick(
        &mut self,
        yaw: f32,
        pitch: f32,
        steps: [f32; 2],
        dt: f32,
    ) -> (SeatIdlePose, Option<usize>) {
        let done = self.turn.step.is_some_and(|s| {
            self.stepped += dt;
            self.stepped >= steps[s]
        });
        let stepped = self.stepped;
        let started = self.turn.step(yaw, done, dt);
        if started.is_some() || self.turn.step.is_none() {
            self.stepped = 0.0;
        }
        self.layer = match (started, self.turn.step, self.layer) {
            (Some(clip), ..) => Some(StepLayer {
                clip,
                time: 0.0,
                weight: 0.0,
                rising: true,
            }),
            (None, Some(_), Some(l)) => Some(StepLayer { time: stepped, ..l }),
            (None, None, Some(l)) if l.rising => Some(StepLayer {
                time: stepped.min(steps[l.clip]),
                rising: false,
                ..l
            }),
            (.., l) => l,
        };
        if let Some(l) = &mut self.layer {
            l.weight = if l.rising {
                (l.weight + dt / STEP_FADE.0).min(1.0)
            } else {
                (l.weight - dt / STEP_FADE.1).max(0.0)
            };
        }
        self.layer = self.layer.filter(|l| l.rising || l.weight > 0.0);
        (
            SeatIdlePose {
                weights: pitch_weights(pitch),
                sweep: sweep_fraction(self.turn.off(yaw)),
                heading: self.turn.heading,
                step: self.layer,
            },
            started,
        )
    }
}

impl SeatIdle {
    /// The seat idle's additive layers for one step of `dt` seconds
    /// ([`SEAT_LAYERS`] order), each its clip's time and weight, laid over
    /// the pose as the clip's motion from its own first frame (0x827FEC70,
    /// 0x827FDBA0):
    ///
    /// - each is a difference node (`AnimPair` 0x8280FD50, evaluated at
    ///   0x8280FC28) of two samplers of the clip, the first played on and
    ///   the second never moved from its start, on a track of mode 1
    ///   (0x827FA550), which the blend adds after its other tracks
    ///   (`AnimBlend_Evaluate` 0x827F9C28);
    /// - the fidget (`lengths[0]`) plays every step at rate 1, looping
    ///   (the advance's flag 1, `AnimSampler_Advance` 0x8280F398), weight
    ///   1;
    /// - the firing clip (`lengths[1]`) plays and fades in over
    ///   [`FIRE_FADE`] while `firing` (the gun's weapon flag 0x08 at its
    ///   trigger record's +0x26, set by `Weapon_StartFire` 0x82283260 and
    ///   cleared by `Weapon_StopFire` 0x82283560), fades out over the
    ///   same and holds its time otherwise; it starts off.
    ///
    /// A clip the seat has none of gives `None`.
    pub fn layers(
        &mut self,
        lengths: [Option<f32>; 2],
        firing: bool,
        dt: f32,
    ) -> [Option<(f32, f32)>; 2] {
        let wrap = |t: f32, l: f32| if l > 0.0 { t.rem_euclid(l) } else { 0.0 };
        let fidget = lengths[0].map(|l| {
            self.fidget = wrap(self.fidget + dt, l);
            (self.fidget, 1.0)
        });
        let fire = lengths[1].map(|l| {
            let (t, w) = self.fire;
            self.fire = if firing {
                (wrap(t + dt, l), (w + dt / FIRE_FADE).min(1.0))
            } else {
                (t, (w - dt / FIRE_FADE).max(0.0))
            };
            self.fire
        });
        [fidget, fire]
    }
}

/// Where a gunner turned to `heading` sits, from where he sits facing
/// along the seat (`seat`) and the turret's yaw bone (`pivot`), both in
/// the vehicle's model space: turned about the yaw bone's upright line by
/// `heading` (0x827FEC70 puts him at the yaw bone, flattened, less its
/// distance along his heading; `AnimSeatIdle` 0x827FE6E8 finds the bone,
/// the turret record's `BoneYaw`, on the vehicle).
pub fn seat_place(seat: Vec3, pivot: Vec3, heading: f32) -> Vec3 {
    let from = (seat - pivot).with_y(0.0);
    let turned = Quat::from_rotation_y(heading) * from;
    Vec3::new(pivot.x + turned.x, seat.y, pivot.z + turned.z)
}

/// Where a model's hardpoint (its first node named `name`) is and how it is
/// turned, model space.
pub fn hardpoint_place(model: &m2_assets::model::Model<'_>, name: u32) -> Option<(Vec3, Quat)> {
    let i = model.nodes.iter().position(|n| n.name_hash == name)?;
    let (_, turn, at) = model
        .node_to_model(u16::try_from(i).ok()?)?
        .to_scale_rotation_translation();
    Some((at, turn))
}

/// Where a seated clip's frame goes on its vehicle or prop (model space):
/// on the seat at `at`, turned with it by `turn`, the clip's root `offset`
/// from its origin.
///
/// From the 360 code: a rider is linked to the seat's hardpoint (link table
/// 0x83656008) and each frame is given that node's whole transform on the
/// parent, its turn as well as its place (`LinkPlace_Children` 0x8225D6E8).
/// From samples: most seats' hardpoints aren't turned; the PMC HQ's Fiona's
/// is, by -78.9 degrees, and so are the side and rear gunners' of the UH-1,
/// the gun trucks and the patrol boats.
pub fn seat_frame(at: Vec3, turn: Quat, offset: Vec3) -> Mat4 {
    Mat4::from_rotation_translation(turn, at + turn * offset)
}

/// Where the clips of getting in or out play from, model space: getting
/// in, her seat, turned as it is; getting out, the entrance she leaves by,
/// at the entrance's own height.
///
/// From the 360 code: 0x822A2298 puts her at the entrance for the exit
/// clip. From a play log of 2026-12-24: the entrances are on the ground
/// (y 0.00 on the Alouette III, the AMX30 and the Scorpion 90) while the
/// driver's seats are not (0.86, 2.00 and 1.48 m up), so the seat's
/// height, which this used, raised the whole clip by that much. The cars'
/// seats are at 0, which hid it. That the exit isn't turned with the
/// entrance is measured (the Valiant).
pub fn boarding_origin(exiting: bool, seat: (Vec3, Quat), entrance: Option<Vec3>) -> (Vec3, Quat) {
    entrance
        .filter(|_| exiting)
        .map_or(seat, |e| (e, Quat::IDENTITY))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Play test of 2026-12-24: out of the helicopter she started about
    /// 3 feet over it, out of the APC she floated over its roof.
    #[test]
    fn an_exit_clip_starts_at_its_entrances_height_not_the_seats() {
        let turn = Quat::from_rotation_y(0.4);
        // A helicopter's, an APC's and a car's seat and entrance.
        for (seat, entrance) in [
            (Vec3::new(-0.4, 0.86, 2.0), Vec3::new(-1.75, 0.0, 1.6)),
            (Vec3::new(0.7, 1.54, 1.1), Vec3::new(1.9, 0.0, 1.1)),
            (Vec3::new(0.4, 0.0, -0.1), Vec3::new(1.5, 0.07, -0.5)),
        ] {
            let out = boarding_origin(true, (seat, turn), Some(entrance));
            assert_eq!(out, (entrance, Quat::IDENTITY));
            // Getting in, and with no entrance known, the seat.
            assert_eq!(
                boarding_origin(false, (seat, turn), Some(entrance)),
                (seat, turn)
            );
            assert_eq!(boarding_origin(true, (seat, turn), None), (seat, turn));
        }
    }

    /// Playtest of build-20261217: Fiona sat in the PMC HQ facing along the
    /// room, 79 degrees off her desk: only her seat's place was used.
    #[test]
    fn who_sits_is_turned_with_the_seat() {
        let (at, turn) = (
            Vec3::new(40.03, 0.0, -7.88),
            Quat::from_rotation_y(f32::to_radians(-78.9)),
        );
        let frame = seat_frame(at, turn, Vec3::new(0.0, 0.0, 0.2));
        let ahead = frame.transform_vector3(Vec3::Z);
        assert!((ahead.x.atan2(ahead.z).to_degrees() + 78.9).abs() < 1e-3);
        // The clip's root is off the seat the way the seat faces.
        let root = frame.transform_point3(Vec3::ZERO);
        assert!((root - (at + ahead * 0.2)).length() < 1e-5);
        // A seat that isn't turned leaves its rider as the model stands.
        let plain = seat_frame(at, Quat::IDENTITY, Vec3::X);
        assert_eq!(plain, Mat4::from_translation(at + Vec3::X));
    }

    #[test]
    fn the_seat_idle_scrubs_by_the_turn_from_the_gun_and_steps_for_the_clip_length() {
        let r = f32::to_radians;
        let mut idle = SeatIdle::new();
        let (pose, started) = idle.tick(r(-20.0), r(-35.0), [0.5, 0.5], 0.1);
        assert_eq!(started, None);
        // Heading 0, the gun at -20: 20 degrees off, 65 / 90 through.
        assert!((pose.sweep - 65.0 / 90.0).abs() < 1e-5);
        assert!(pose.weights[0] == 0.0 && pose.weights[1] < 1e-5 && pose.weights[2] > 0.99999);
        // The gun at 60: step 1 starts and lasts its clip's 0.5 s.
        assert_eq!(idle.tick(r(60.0), 0.0, [0.5, 0.5], 0.1).1, Some(1));
        for _ in 0..4 {
            idle.tick(r(60.0), 0.0, [0.5, 0.5], 0.1);
            assert_eq!(idle.turn.step, Some(1));
        }
        idle.tick(r(60.0), 0.0, [0.5, 0.5], 0.1);
        assert_eq!(idle.turn.step, None);
    }

    #[test]
    fn a_step_fades_onto_the_legs_in_a_tenth_of_a_second_and_off_in_three() {
        let r = f32::to_radians;
        let mut idle = SeatIdle::new();
        let (pose, started) = idle.tick(r(60.0), 0.0, [0.5, 0.5], 0.05);
        assert_eq!(started, Some(1));
        let l = pose.step.unwrap();
        assert_eq!((l.clip, l.time), (1, 0.0));
        assert!((l.weight - 0.5).abs() < 1e-5);
        let l = idle.tick(r(60.0), 0.0, [0.5, 0.5], 0.05).0.step.unwrap();
        assert!((l.weight - 1.0).abs() < 1e-5 && (l.time - 0.05).abs() < 1e-6);
        // Played through (0.5 s): it fades out over 0.3 s, held at its end.
        let mut last = None;
        for _ in 0..9 {
            last = idle.tick(r(60.0), 0.0, [0.5, 0.5], 0.05).0.step;
        }
        let l = last.unwrap();
        assert!(!l.rising && (l.time - 0.5).abs() < 1e-5, "{l:?}");
        assert!((l.weight - (1.0 - 0.05 / 0.3)).abs() < 1e-4, "{l:?}");
        for _ in 0..6 {
            last = idle.tick(r(60.0), 0.0, [0.5, 0.5], 0.05).0.step;
        }
        assert_eq!(last, None);
    }

    #[test]
    fn the_fidget_loops_and_the_firing_clip_fades_with_the_trigger() {
        let mut idle = SeatIdle::new();
        let [f, w] = idle.layers([Some(1.0), Some(0.5)], false, 0.05);
        assert_eq!(f, Some((0.05, 1.0)));
        assert_eq!(w, Some((0.0, 0.0)));
        for _ in 0..20 {
            idle.layers([Some(1.0), Some(0.5)], false, 0.05);
        }
        // 21 steps of 0.05 s on a 1 s clip: 0.05 in again.
        let [f, _] = idle.layers([Some(1.0), None], false, 0.0);
        assert!((f.unwrap().0 - 0.05).abs() < 1e-4, "{f:?}");
        let [_, w] = idle.layers([None, Some(0.5)], true, 0.05);
        assert!((w.unwrap().1 - 0.5).abs() < 1e-5);
        let [_, w] = idle.layers([None, Some(0.5)], true, 0.05);
        assert_eq!(w.map(|w| w.1), Some(1.0));
        let [_, w] = idle.layers([None, Some(0.5)], false, 0.05);
        let (t, wt) = w.unwrap();
        assert!((t - 0.1).abs() < 1e-5 && (wt - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_gunner_goes_round_the_yaw_bone_with_his_heading() {
        let seat = Vec3::new(0.0, 1.0, -1.0);
        let pivot = Vec3::new(0.0, 2.0, 0.0);
        assert_eq!(seat_place(seat, pivot, 0.0), seat);
        let a = seat_place(seat, pivot, std::f32::consts::FRAC_PI_2);
        assert!((a - Vec3::new(-1.0, 1.0, 0.0)).length() < 1e-5, "{a}");
    }

    #[test]
    fn the_pitch_fades_the_middle_clip_to_the_end_on_its_side_over_35_degrees() {
        let r = f32::to_radians;
        assert_eq!(pitch_weights(0.0), [0.0, 1.0, 0.0]);
        let w = pitch_weights(r(17.5));
        assert!((w[0] - 0.5).abs() < 1e-5 && (w[1] - 0.5).abs() < 1e-5 && w[2] == 0.0);
        assert_eq!(pitch_weights(r(-60.0)), [0.0, 0.0, 1.0]);
    }

    #[test]
    fn the_yaw_holds_each_clip_between_minus_and_plus_45_degrees() {
        let r = f32::to_radians;
        assert_eq!(sweep_fraction(r(-45.0)), 0.0);
        assert!((sweep_fraction(0.0) - 0.5).abs() < 1e-6);
        assert_eq!(sweep_fraction(r(90.0)), 1.0);
    }

    #[test]
    fn the_gunner_steps_round_after_a_gun_past_40_degrees() {
        let r = f32::to_radians;
        let mut t = SeatTurn::new(0.0);
        // The gun 30 degrees off: he stays.
        assert_eq!(t.step(r(30.0), false, 1.0 / 60.0), None);
        // 50 degrees: the turn from the gun is -50, step 1 starts.
        assert_eq!(t.step(r(50.0), false, 1.0 / 60.0), Some(1));
        // The first step holds him 40 degrees behind the gun (at 10),
        // then he turns at 82.5 degrees a second until the clip ends.
        t.step(r(50.0), false, 1.0 / 60.0);
        assert!((t.heading.to_degrees() - 10.0).abs() < 1e-3);
        for _ in 0..29 {
            t.step(r(50.0), false, 1.0 / 60.0);
        }
        assert!(
            (t.heading.to_degrees() - 49.875).abs() < 0.01,
            "{}",
            t.heading.to_degrees()
        );
        assert_eq!(t.step, Some(1));
        t.step(r(50.0), true, 1.0 / 60.0);
        assert_eq!(t.step, None);
    }
}
