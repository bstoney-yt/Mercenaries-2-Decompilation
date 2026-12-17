//! `--camera-check <kind>`: the pad's vehicle and turret cameras driven by
//! scripted stick input, offscreen, against the 360 numbers in their PRs'
//! recipes. It reads the game's template database for the records the
//! cameras use, feeds [`crate::pad::Pad`] a stick for a few seconds at a
//! sixtieth a frame, and reads the turn it hands the game. No world is
//! loaded and nothing is drawn.
//!
//! Prints `camera-check: PASS ...` or `camera-check: FAIL ...` per case
//! and `camera-check: RESULT PASS` (or `FAIL`) at the end.
//!
//! Kinds: `tank` (the tank camera, [`m2_engine::pad_camera::TankLook`]),
//! `turret` (an emplaced gun's, [`m2_engine::pad_camera::TurretLook`]),
//! `heli` (a helicopter pilot's, [`m2_engine::pad_camera::HeliLook`]),
//! `heli-follow` (that camera following the helicopter's turn, nose and
//! bank, [`m2_engine::pad_camera::HeliFollow`], with the helicopter's
//! motion scripted), `turret-limits` (the turret camera's eased input
//! dropped at a limit, and the M113 AA driver's turret camera), `gunner`
//! (a gunner's seat's own turret camera: the M151's), `onfoot` (her
//! on-foot camera's eye and focus at set pitches, against the 360 rig's
//! own table numbers, [`crate::player::Player::foot_rig`]), `close` (her
//! on-foot camera as she stands in a bush, at a wall and in the open: it
//! must stay outside her).

use std::collections::HashMap;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;
use m2_engine::tuning::VehicleTuning;
use m2_sys::xinput::PadState;

use crate::input::Input;
use crate::pad::{Mode, Pad};

/// A sixtieth of a second, the engine's tick.
pub const DT: f64 = 1.0 / 60.0;

/// The template database's vehicle tunings and names.
pub struct Records {
    pub tunings: HashMap<u32, VehicleTuning>,
    pub names: HashMap<u32, String>,
    /// Each template's turret camera (an emplaced gun's).
    pub turrets: HashMap<u32, m2_engine::pad_camera::TurretLookTuning>,
    /// Each vehicle template's seats ([`m2_engine::seats`]).
    pub seats: HashMap<u32, m2_engine::seats::VehicleSeats>,
}

impl Records {
    pub fn read(install: &Install) -> anyhow::Result<Self> {
        let mut source = install.open_world()?;
        let hash = {
            let index = source.archive().index();
            index
                .assets()
                .iter()
                .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
                .map(|a| a.name_hash)
                .ok_or_else(|| anyhow::anyhow!("no template database"))?
        };
        let data = source.asset(hash, TEMPLATE_DB_TYPE)?;
        let db = Layer::parse(&data)?;
        Ok(Self {
            tunings: m2_engine::tuning::read(&db, None),
            turrets: m2_engine::tuning::turret_cameras(&db),
            seats: m2_engine::seats::read_vehicles(&db),
            names: db
                .names()
                .into_iter()
                .map(|(k, v)| (k, v.to_owned()))
                .collect(),
        })
    }

    /// The first template (by id) whose name holds `part` (any case) and
    /// whose tuning `pick` takes.
    pub fn find<T>(
        &self,
        part: &str,
        pick: impl Fn(&VehicleTuning) -> Option<T>,
    ) -> Option<(String, T)> {
        let part = part.to_ascii_lowercase();
        let mut ids: Vec<_> = self.tunings.keys().copied().collect();
        ids.sort_unstable();
        ids.into_iter().find_map(|id| {
            let name = self.names.get(&id)?;
            if !name.to_ascii_lowercase().contains(&part) {
                return None;
            }
            Some((name.clone(), pick(&self.tunings[&id])?))
        })
    }
}

impl Records {
    /// The first template (by id) whose name holds `part` (any case) with
    /// a turret camera.
    pub fn turret(&self, part: &str) -> Option<(String, m2_engine::pad_camera::TurretLookTuning)> {
        let part = part.to_ascii_lowercase();
        let mut ids: Vec<_> = self.turrets.keys().copied().collect();
        ids.sort_unstable();
        ids.into_iter().find_map(|id| {
            let name = self.names.get(&id)?;
            name.to_ascii_lowercase()
                .contains(&part)
                .then(|| (name.clone(), self.turrets[&id]))
        })
    }
}

/// The checks' tally.
#[derive(Default)]
pub struct Tally {
    pub failed: usize,
    pub passed: usize,
}

impl Tally {
    /// `got` within `tolerance` (a share) of `want`, or both 0.
    pub fn near(&mut self, what: &str, got: f64, want: f64, tolerance: f64) {
        let pass = if want == 0.0 {
            got.abs() < 1e-6
        } else {
            ((got - want) / want).abs() <= tolerance
        };
        self.line(
            pass,
            &format!("{what}: {got:.2} (360: {want} ±{:.0}%)", tolerance * 100.0),
        );
    }

    pub fn line(&mut self, pass: bool, what: &str) {
        if pass {
            self.passed += 1;
        } else {
            self.failed += 1;
        }
        eprintln!(
            "camera-check: {} {what}",
            if pass { "PASS" } else { "FAIL" }
        );
    }

    pub fn missing(&mut self, what: &str) {
        self.line(false, &format!("{what}: no such record in the data"));
    }

    /// Prints the result line; whether every case passed.
    pub fn finish(self) -> bool {
        let pass = self.failed == 0 && self.passed > 0;
        eprintln!(
            "camera-check: RESULT {} ({} passed, {} failed)",
            if pass { "PASS" } else { "FAIL" },
            self.passed,
            self.failed
        );
        pass
    }
}

/// The right stick held at `stick` (raw, -1..1) for `seconds` in `mode`:
/// the pad's last frame's turn, degrees a second (yaw, pitch).
pub fn hold(pad: &mut Pad, mode: Mode, stick: [f32; 2], seconds: f64) -> (f64, f64) {
    let mut input = Input::default();
    let s = PadState {
        right_raw: stick,
        ..PadState::default()
    };
    let frames = (seconds / DT).round() as usize;
    let mut last = (0.0, 0.0);
    for _ in 0..frames {
        pad.feed(&mut input, s, mode, DT);
        last = input.take_pad_turn();
        input.take_pad_look();
    }
    (last.0.to_degrees() / DT, last.1.to_degrees() / DT)
}

/// Runs the checks of `kind`; whether all passed.
pub fn run(install: &Install, kind: &str) -> anyhow::Result<bool> {
    let records = Records::read(install)?;
    let mut t = Tally::default();
    match kind {
        "tank" => tank(&records, &mut t),
        "turret" => turret(&records, &mut t),
        "heli" => heli(&records, &mut t),
        "heli-follow" => heli_follow(&records, &mut t),
        "turret-limits" => turret_limits(&records, &mut t),
        "gunner" => gunner(&records, &mut t),
        "onfoot" => {
            onfoot(&mut t);
            onfoot_ease(&mut t);
        }
        "close" => close(&mut t),
        other => anyhow::bail!(
            "--camera-check: no kind {other:?} (tank, turret, heli, heli-follow, turret-limits, gunner, onfoot, close)"
        ),
    }
    Ok(t.finish())
}

/// The 360's on-foot rig tables as the code holds them, (up, back): place
/// then focus, three each. Standing 0x82DE6D7C; aimed in 0x82DE6DC4,
/// every height less 0.3 (0x824C3158).
const RIG_STANDING: [[f64; 2]; 6] = [
    [3.5, 1.4],
    [2.1, 3.0],
    [0.5, 1.25],
    [2.0, 0.0],
    [1.5, 0.0],
    [2.0, 0.0],
];
const RIG_AIMING: [[f64; 2]; 6] = [
    [2.8, 1.25],
    [1.75, 3.0],
    [0.7, 0.9],
    [1.85, -0.2],
    [1.75, 0.0],
    [1.8, 0.0],
];

/// Her on-foot camera at the pitch shares 0, 0.25, 0.5, 0.75 and 1,
/// standing and aimed in: the eye's and the focus's height and how far
/// back, against the 360 table's quadratic blend (0x824B95D0) at that
/// share, within 1%.
fn onfoot(t: &mut Tally) {
    use m2_engine::pad_camera::{AIMING, STANDING, pitch_at};
    use m2_math::glam::Vec3;
    let blend = |k: &[[f64; 2]], s: f64, i: usize| {
        let a = k[0][i] + (k[1][i] - k[0][i]) * s;
        let b = k[1][i] + (k[2][i] - k[1][i]) * s;
        a + (b - a) * s
    };
    for (stance, table, offsets, drop, aiming) in [
        ("standing", &RIG_STANDING, &STANDING, 0.0, false),
        ("aimed in", &RIG_AIMING, &AIMING, 0.3, true),
    ] {
        for share in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let mut p = crate::player::Player::new(0.0, 0.0, 0.0, None);
            p.yaw = 0.0;
            p.aiming = aiming;
            p.pitch = pitch_at(share as f32, offsets);
            let (focus, reach) = p.foot_rig();
            let eye = focus - p.camera_forward() * reach;
            let at = p.character.position;
            let back = |v: Vec3| f64::from(at.z - v.z);
            let up = |v: Vec3| f64::from(v.y - at.y);
            let place = (
                blend(&table[0..3], share, 0) - drop,
                blend(&table[0..3], share, 1),
            );
            let look = (
                blend(&table[3..6], share, 0) - drop,
                blend(&table[3..6], share, 1),
            );
            let what = |part: &str| format!("onfoot {stance} at {share}: {part}");
            near_abs(t, &what("eye up"), up(eye), place.0);
            near_abs(t, &what("eye back"), back(eye), place.1);
            near_abs(t, &what("focus up"), up(focus), look.0);
            near_abs(t, &what("focus back"), back(focus), look.1);
        }
    }
}

/// How far outside her capsule `at` is, metres (under 0: inside her).
fn outside(c: &m2_engine::physics::Character, at: m2_math::glam::Vec3) -> f32 {
    let r = c.radius;
    let up = (at.y - c.position.y).clamp(r, (c.height - r).max(r));
    (at - c.position - m2_math::glam::Vec3::Y * up).length() - r
}

/// Her camera for a second and a half at each of five pitches, with leaves
/// 0.15 m behind her middle (she stands in a bush), with a wall at her
/// back, and in the open. It must stay outside her, its near plane drawn
/// in to 0.2 m when it is held against her and a metre out in the open
/// (0x824BDE40).
fn close(t: &mut Tally) {
    use m2_engine::pad_camera::{STANDING, pitch_at};
    use m2_engine::physics::{CollisionShape, Physics, StaticKey};
    use m2_math::glam::{Quat, Vec3};
    let sheet = |z: f32| {
        let v = [
            Vec3::new(-2.0, 0.0, z),
            Vec3::new(2.0, 0.0, z),
            Vec3::new(2.0, 4.0, z),
            Vec3::new(-2.0, 4.0, z),
        ];
        CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]])
    };
    // The ground's top, and her feet once down.
    let floor = 10.0;
    for (what, held) in [("in leaves", true), ("at a wall", true), ("open", false)] {
        for share in [0.0, 0.25, 0.5, 0.75, 1.0] {
            let mut physics = Physics::new();
            let ground = CollisionShape::cuboid(Vec3::new(50.0, 1.0, 50.0));
            let put = |physics: &mut Physics, key, shape: &CollisionShape, at| {
                physics.add_static(StaticKey::Cell(key), shape, at, Quat::IDENTITY);
                physics.step(DT as f32);
            };
            put(&mut physics, 1, &ground, Vec3::Y * (floor - 1.0));
            let mut p = crate::player::Player::new(0.0, 0.0, 0.0, None);
            p.pitch = pitch_at(share, &STANDING);
            let mut least = f32::MAX;
            for tick in 0..150 {
                // Once she is down, what stands behind her.
                if tick == 30 {
                    match (what, sheet(-0.15)) {
                        ("in leaves", Some(leaves)) => {
                            // Their own standing shape is out of the way.
                            let bush = CollisionShape::cuboid(Vec3::splat(0.05));
                            let at = Vec3::Y * floor;
                            put(&mut physics, 2, &bush.with_leaves(&leaves), at);
                        }
                        ("at a wall", _) => {
                            let wall = CollisionShape::cuboid(Vec3::new(50.0, 5.0, 0.5));
                            let at = Vec3::new(0.0, floor + 5.0, -1.0);
                            put(&mut physics, 2, &wall, at);
                        }
                        _ => {}
                    }
                }
                p.update(&physics, crate::player::Intent::default(), DT as f32);
                // The first second and a half lands her and eases it in.
                if tick >= 90 {
                    least = least.min(outside(&p.character, p.eye()));
                }
            }
            let near = p.view(55.0, 16.0 / 9.0).near;
            t.line(
                p.landed && least >= 0.15,
                &format!("close, {what}, at {share}: the eye {least:.2} m outside her"),
            );
            // Low down in the open the rig itself sits close to her, and
            // the near plane is between the two.
            if held || share <= 0.5 {
                t.near(
                    &format!("close, {what}, at {share}: near plane"),
                    f64::from(near),
                    if held { 0.2 } else { 1.0 },
                    0.05,
                );
            }
        }
    }
}

/// Aiming in eases the rig: one sixtieth after, a point has gone 15% of
/// the way to the aiming table (0x824C3158 keeping 0.85 a sixtieth), and
/// after two seconds it is there.
fn onfoot_ease(t: &mut Tally) {
    let mut p = crate::player::Player::new(0.0, 0.0, 0.0, None);
    p.yaw = 0.0;
    p.pitch = 0.0;
    p.ease_camera(DT as f32);
    p.aiming = true;
    let (from, to) = (RIG_STANDING[1][0], RIG_AIMING[1][0] - 0.3);
    p.ease_camera(DT as f32);
    let after_one = p.camera_place_height(1);
    near_abs(
        t,
        "onfoot ease: a sixtieth after aiming, the middle place's height",
        after_one,
        from + (to - from) * 0.15,
    );
    for _ in 0..120 {
        p.ease_camera(DT as f32);
    }
    near_abs(
        t,
        "onfoot ease: two seconds after, the middle place's height",
        p.camera_place_height(1),
        to,
    );
}

/// `got` within a centimetre of `want`, metres.
fn near_abs(t: &mut Tally, what: &str, got: f64, want: f64) {
    t.line(
        (got - want).abs() <= 0.01,
        &format!("{what}: {got:.3} m (360: {want:.3} m)"),
    );
}

/// #700's recipe: a LAV III at full stick 172 deg/s once eased, at 0.75
/// 95, at 0.4 nothing; an AMX-30 at full 69.
fn tank(records: &Records, t: &mut Tally) {
    let look = |v: &VehicleTuning| v.camera.and_then(|c| c.look);
    for (part, cases) in [
        ("lav", &[(1.0, 172.0), (0.75, 95.0), (0.4, 0.0)][..]),
        ("amx", &[(1.0, 69.0)][..]),
    ] {
        let Some((name, tuning)) = records.find(part, look) else {
            t.missing(&format!("tank {part}"));
            continue;
        };
        for &(x, want) in cases {
            let mut pad = Pad::default();
            pad.tank_tuning = Some(tuning);
            let (yaw, _) = hold(&mut pad, Mode::Tank, [x, 0.0], 3.0);
            t.near(
                &format!("tank {name} stick x {x}: yaw rate deg/s"),
                yaw.abs(),
                want,
                0.05,
            );
        }
    }
}

/// #705's recipe: an emplaced Quad 50 at x = 1.0 / 0.75 / 0.5 for 2 s,
/// about 115 / 63 / 12 deg/s once eased; its pitch held to 28.6 deg up
/// and 22.9 down.
fn turret(records: &Records, t: &mut Tally) {
    let Some((name, tuning)) = records.turret("quad") else {
        t.missing("turret quad");
        return;
    };
    for (x, want, tol) in [(1.0, 115.0, 0.05), (0.75, 63.0, 0.05), (0.5, 12.0, 0.15)] {
        let mut pad = Pad::default();
        pad.turret_tuning = Some(tuning);
        let (yaw, _) = hold(&mut pad, Mode::OnFoot, [x, 0.0], 2.0);
        t.near(
            &format!("turret {name} stick x {x}: yaw rate deg/s"),
            yaw.abs(),
            want,
            tol,
        );
    }
    let (low, high) = tuning.pitch_up();
    t.near(
        &format!("turret {name}: pitch up limit deg"),
        f64::from(high.to_degrees()),
        28.6,
        0.01,
    );
    t.near(
        &format!("turret {name}: pitch down limit deg"),
        f64::from(-low.to_degrees()),
        22.9,
        0.01,
    );
}

/// The right stick held at `stick` for `seconds` in a helicopter with the
/// view's pitch kept at `pitch` (radians up) each frame (`Some`) or let
/// move (`None`, from the pad's own): the last frame's pitch rate
/// (degrees a second) and the pitch reached (degrees).
fn heli_hold(
    tuning: m2_engine::pad_camera::HeliLookTuning,
    stick: [f32; 2],
    seconds: f64,
    start: f32,
    held: bool,
) -> (f64, f64) {
    let mut pad = Pad::default();
    pad.heli_tuning = Some(tuning);
    pad.pitch = start;
    let mut input = Input::default();
    let s = PadState {
        right_raw: stick,
        ..PadState::default()
    };
    let mut rate = 0.0;
    for _ in 0..(seconds / DT).round() as usize {
        if held {
            pad.pitch = start;
        }
        pad.feed(&mut input, s, Mode::Helicopter, DT);
        let (yaw, pitch) = input.take_pad_turn();
        input.take_pad_look();
        rate = (pitch.abs() + yaw.abs()).to_degrees() / DT;
    }
    (rate, f64::from(pad.pitch.to_degrees()))
}

/// #706's recipe: an MD-500's pilot camera, the stick up from its default
/// view (0.25 rad down) about 71 deg/s at first, stopping at 28.6 deg up;
/// down from level about 94 deg/s at first, stopping at 57.3 down; the
/// stick's x turns nothing.
fn heli(records: &Records, t: &mut Tally) {
    let Some((name, tuning)) = records
        .find("md500", |v| v.heli_camera)
        .or_else(|| records.find("md-500", |v| v.heli_camera))
    else {
        t.missing("heli md500");
        return;
    };
    let (rate, _) = heli_hold(tuning, [0.0, 1.0], 1.0, -0.25, true);
    t.near(
        &format!("heli {name} stick up from 0.25 rad down: deg/s at first"),
        rate,
        71.0,
        0.05,
    );
    let (_, reached) = heli_hold(tuning, [0.0, 1.0], 6.0, -0.25, false);
    t.near(
        &format!("heli {name} stick up held: pitch reached deg"),
        reached,
        28.6,
        0.02,
    );
    let (rate, _) = heli_hold(tuning, [0.0, -1.0], 1.0, 0.0, true);
    t.near(
        &format!("heli {name} stick down from level: deg/s at first"),
        rate,
        94.0,
        0.05,
    );
    let (_, reached) = heli_hold(tuning, [0.0, -1.0], 6.0, 0.0, false);
    t.near(
        &format!("heli {name} stick down held: pitch reached deg (down)"),
        -reached,
        57.3,
        0.02,
    );
    let (rate, _) = heli_hold(tuning, [1.0, 0.0], 1.0, 0.0, true);
    t.near(
        &format!("heli {name} stick x: camera turn deg/s"),
        rate,
        0.0,
        0.0,
    );
}

/// #711's recipe: an MD-500's view trails its turn, closing 10% of the
/// gap a sixtieth (`YawLag` 0.9); a nose 10 deg up lifts the view 7.5 deg
/// (`PitchAmp` 0.75); a 20 deg bank rolls it about 13 deg (`RollAmp`).
fn heli_follow(records: &Records, t: &mut Tally) {
    use m2_engine::pad_camera::HeliFollow;
    let Some((name, tuning)) = records.find("md-500", |v| v.heli_camera) else {
        t.missing("heli md-500");
        return;
    };
    let dt = DT as f32;
    let mut f = HeliFollow::default();
    f.step(&tuning, 0.0, 0.0, 0.0, dt);
    let (yaw, _, _) = f.step(&tuning, 1.0, 0.0, 0.0, dt);
    t.near(
        &format!("heli-follow {name}: share of a 1 rad turn closed in a sixtieth"),
        f64::from(yaw),
        0.10,
        0.02,
    );
    let mut f = HeliFollow::default();
    f.step(&tuning, 0.0, 0.0, 0.0, dt);
    let mut lift = 0.0;
    let mut roll = 0.0;
    for _ in 0..240 {
        let (_, l, r) = f.step(&tuning, 0.0, 10f32.to_radians(), 20f32.to_radians(), dt);
        lift = l;
        roll = r;
    }
    t.near(
        &format!("heli-follow {name}: view lift for a 10 deg nose up, deg"),
        f64::from(lift.to_degrees()),
        7.5,
        0.03,
    );
    t.near(
        &format!("heli-follow {name}: view roll for a 20 deg bank, deg"),
        f64::from(roll.to_degrees()),
        13.0,
        0.05,
    );
}

/// #713's recipe: at a limit, pushing on drops the axis's eased input to
/// 0 before the frame's step (0x824C9538, 0x824C9058), so it reads one
/// step from rest after it; reversed, it is non-zero on the first frame. And the M113 AA's driver's seat has its turret camera.
fn turret_limits(records: &Records, t: &mut Tally) {
    let Some((name, tuning)) = records.turret("quad") else {
        t.missing("turret quad");
        return;
    };
    let push = |pad: &mut Pad, stick: [f32; 2], frames: usize| {
        let mut input = Input::default();
        let s = PadState {
            right_raw: stick,
            ..PadState::default()
        };
        for _ in 0..frames {
            pad.feed(&mut input, s, Mode::OnFoot, DT);
            input.take_pad_turn();
            input.take_pad_look();
        }
    };
    let (_, high) = tuning.pitch_up();
    let mut pad = Pad::default();
    pad.turret_tuning = Some(tuning);
    pad.turret_base = Some((0.0, 0.0));
    pad.yaw = 0.0;
    // Eased up to speed below the limit, then held at the limit pushing on.
    pad.pitch = 0.0;
    push(&mut pad, [0.0, 1.0], 60);
    let before = pad.turret_camera.pitch.value;
    pad.pitch = high;
    push(&mut pad, [0.0, 1.0], 1);
    let at = pad.turret_camera.pitch.value;
    // Dropped to 0 before the frame's step, then one step from rest:
    // (1 - keep) of the input.
    let one_step = 1.0 - tuning.pitch_keep[0];
    t.line(
        before > 0.5 && (at - one_step).abs() < 1e-4,
        &format!(
            "turret-limits {name}: at the pitch limit pushing on, eased input {before:.3} -> {at:.3} (360: dropped to 0, then one step {one_step:.3})"
        ),
    );
    push(&mut pad, [0.0, -1.0], 1);
    let back = pad.turret_camera.pitch.value;
    t.line(
        back != 0.0,
        &format!(
            "turret-limits {name}: reversed, first frame eased input {back:.3} (360: non-zero)"
        ),
    );
    // The M113 AA's driver's seat has its own turret camera (#718: seat
    // records, in place of #713's `driver_turret`).
    let mut ids: Vec<_> = records.seats.keys().copied().collect();
    ids.sort_unstable();
    let m113 = ids.into_iter().find_map(|id| {
        let name = records.names.get(&id)?;
        let s = &records.seats[&id];
        (name.contains("M113 AA") && s.seats[s.driver()?].camera.is_some()).then(|| name.clone())
    });
    match m113 {
        Some(m113) => t.line(
            true,
            &format!("turret-limits {m113}: driver's seat has its CameraTurret"),
        ),
        None => t.missing("turret-limits m113 driver's CameraTurret"),
    }
}

/// #718's recipe: the M151's gunner's seat (`1b217b8a`) turns its camera
/// at its own record's 2.0 rad/s (114.6 deg/s) and 1.8 (103.1), and its
/// yaw stops 1.25 rad either side of the vehicle's heading.
fn gunner(records: &Records, t: &mut Tally) {
    use m2_engine::pad_camera::{TurretLookTuning, turret_at, turret_clamp};
    let mut ids: Vec<_> = records.seats.keys().copied().collect();
    ids.sort_unstable();
    let found = ids.into_iter().find_map(|id| {
        let name = records.names.get(&id)?;
        if !name.contains("M151") {
            return None;
        }
        let seat = records.seats[&id]
            .seats
            .iter()
            .find(|s| s.name == 0x1b21_7b8a)?;
        Some((name.clone(), seat.camera?))
    });
    let Some((name, camera)) = found else {
        t.missing("gunner M151 seat 1b217b8a camera");
        return;
    };
    let tuning = TurretLookTuning::from(&camera);
    for (stick, want, axis) in [([1.0, 0.0], 114.6, "yaw"), ([0.0, 1.0], 103.1, "pitch")] {
        let mut pad = Pad::default();
        pad.turret_tuning = Some(tuning);
        let (yaw, pitch) = hold(&mut pad, Mode::OnFoot, stick, 3.0);
        let got = if axis == "yaw" { yaw } else { pitch };
        t.near(
            &format!("gunner {name} seat 1b217b8a: full stick {axis} rate deg/s"),
            got.abs(),
            want,
            0.02,
        );
    }
    let (held, _) = turret_clamp(1.6, 0.0, tuning.yaw);
    t.near(
        &format!("gunner {name}: yaw held at rad from the heading"),
        f64::from(held),
        1.25,
        0.001,
    );
    t.line(
        turret_at(1.25, 0.0, tuning.yaw) == Some(1.0),
        &format!("gunner {name}: at 1.25 rad the limit is flagged (0x824C9538)"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    // `--camera-check onfoot` passes on the port itself: her camera is the
    // 360 table's at every share, standing and aimed in.
    #[test]
    fn the_onfoot_check_passes() {
        let mut t = Tally::default();
        onfoot(&mut t);
        onfoot_ease(&mut t);
        assert_eq!(t.failed, 0);
        assert_eq!(t.passed, 42);
    }

    // `--camera-check close`: her camera never goes inside her.
    #[test]
    fn the_close_check_passes() {
        let mut t = Tally::default();
        close(&mut t);
        assert_eq!((t.passed, t.failed), (28, 0));
    }
}
