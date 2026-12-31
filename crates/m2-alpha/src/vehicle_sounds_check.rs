//! `--vehicle-sounds-check`: every vehicle's idle, pull, foot brake and
//! handbrake, headless: whether its data has a sound for each and whether
//! ours plays it. Each model with an engine's sound set stands, pulls away,
//! brakes, pulls and handbrakes on level asphalt, a car or a tank by the
//! game's own physics, a boat or an aircraft at speeds made up here; what
//! that gives goes to the game's own engine sounds
//! ([`crate::sound::GameAudio::engine`]), mixed into nothing. One line a
//! vehicle, then `vehicle-sounds-check: PASS` or `FAIL`. A test driver:
//! nothing in play depends on it.
//!
//! What the data has is worked out apart from what ours plays, from the
//! set's rows and the cues' curves:
//! - idle: a track of its engine's loop heard at a stand;
//! - pull: a track of its cue for the throttle going on
//!   ([`THROTTLE_ON_EVENT`]), or where its set has none, of its engine's
//!   loop;
//! - braking: a track of its tyres' or its engine's loop that a curve of
//!   the brake moves, by foot and by hand alike: the 360's controller
//!   sends one brake value (0x823696E8).
//!
//! It fails on any of: a sound the data makes heard and ours does not; a
//! cue a set names that is not read (but the four of [`NOWHERE`]); a pull
//! or a brake that has a sound and was never at a speed that lets it be
//! heard; a car or tank with a squeal that could not be stood on the road;
//! an event no vehicle at all has a sound for.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use m2_assets::model::MODEL_TYPE;
use m2_engine::audio::{
    EngineCue, PARAM_BRAKE, PARAM_LOAD, PARAM_REVERSE, PARAM_REVS, PARAM_SLIDE, PARAM_SPEED,
    PARAM_SURFACE,
};
use m2_engine::spawn_sound::{ENGINE_LOOP_EVENT, THROTTLE_ON_EVENT, TYRE_LOOP_EVENT};
use m2_engine::world::VehicleKind;
use m2_engine::{
    CatalogueEntry, CollisionShape, Install, Physics, StaticKey, Templates, VehicleControls,
    VehicleId, VehicleSpec,
};
use m2_math::glam::{Quat, Vec3};

use crate::sound::{EngineInput, GameAudio};

/// The tick, seconds.
const DT: f32 = 1.0 / 60.0;
/// How long each part lasts, seconds.
const PARTS: [(Part, f32); 5] = [
    (Part::Idle, 1.5),
    (Part::Pull, 5.0),
    (Part::Brake, 1.5),
    (Part::Again, 4.0),
    (Part::Handbrake, 1.5),
];
/// The gain a track counts as heard at, and the gain its data must give it
/// before it is missed: a start draws a level under its record's.
const HEARD: f32 = 0.01;
const LOUD: f32 = 0.05;
/// How long after its start a track of the pull is waited for, seconds:
/// the load it may go by comes on over its set's time.
const LATE: f32 = 0.5;
/// Slower than this it is not braking from anything, m/s.
const ROLLS: f32 = 1.0;
/// How long a pull may go on, seconds, until half its top speed is reached.
const PULL_LIMIT: f32 = 15.0;
/// The cues vehicle sets name for the engine, the pull or the tyres that
/// the original has nowhere: of the 360's cue tables, all searched, none
/// holds them. `ba71c11c` is the database's empty value.
const NOWHERE: [u32; 4] = [0xba71_c11c, 0x8091_98a1, 0xe9db_721b, 0x1bca_9718];
/// How long a vehicle's sounds may take to be read, wall clock.
const READ_LIMIT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Idle,
    Pull,
    Brake,
    /// Up to speed again.
    Again,
    Handbrake,
}

/// The cues of a vehicle's set, as the data has them.
#[derive(Default)]
pub struct Cues {
    pub engine: Option<EngineCue>,
    pub pull: Option<EngineCue>,
    pub tyres: Option<EngineCue>,
}

/// One of the four in a vehicle: the loudest its data makes it with what
/// the vehicle did, and the loudest ours did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Event {
    /// Whether the data has a sound for it at all.
    pub has: bool,
    pub data: f32,
    pub ours: f32,
    /// The loudest its data makes it at any speed.
    pub can: f32,
}

impl Event {
    /// Heard in the data and not in ours.
    pub fn missing(&self) -> bool {
        self.has && self.data > LOUD && self.ours <= HEARD
    }

    /// Never at a speed its sound is heard at, so nothing was tried.
    pub fn untried(&self) -> bool {
        self.has && self.data <= LOUD && self.can > LOUD
    }

    fn told(&self) -> String {
        let ours = if self.ours > HEARD { "plays" } else { "silent" };
        match (self.has, self.data > LOUD) {
            (false, _) => "data none".to_owned(),
            (true, false) => format!("data yes, not at what it did here; ours {ours}"),
            (true, true) => format!("data yes, ours {ours}"),
        }
    }
}

/// What a vehicle was heard doing, in the order of [`NAMES`].
pub type Heard = [Event; 4];
const NAMES: [&str; 4] = ["idle", "pull", "brake", "handbrake"];

/// How a vehicle was moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moved {
    /// By the game's physics, on the road.
    Driven,
    /// At speeds made up: a boat or an aircraft, which have no road.
    MadeUp,
    /// At speeds made up, for a car or a tank that could not be stood.
    NotStood,
}

/// What is wrong with a vehicle `heard` so.
pub fn faults(heard: &Heard, moved: Moved) -> Vec<String> {
    let mut out = Vec::new();
    for (i, (e, name)) in heard.iter().zip(NAMES).enumerate() {
        let brake = i >= 2;
        if brake && moved != Moved::Driven {
            if moved == Moved::NotStood && e.has {
                out.push(format!("{name} not tried, it was not stood on the road"));
            }
        } else if e.missing() {
            out.push(format!("{name} silent"));
        } else if i > 0 && e.untried() {
            // An idle its data keeps quiet at a stand is as it should be.
            out.push(format!("{name} not tried, too slow for its sound"));
        }
    }
    out
}

/// What is wrong with cue `key` a set names, given whether it was read and
/// whether a cue table holds it.
pub fn cue_fault(key: u32, read: bool, held: bool) -> Option<String> {
    if read || (!held && NOWHERE.contains(&key)) {
        return None;
    }
    let why = if held { "its sounds" } else { "it in no table" };
    Some(format!("cue {key:08x} not read ({why})"))
}

/// Whether the check passes: nothing wrong, and each of the four has a
/// sound in some vehicle's data (`counts`: of the data's, and of ours).
pub fn passes(wrong: &[String], counts: &[[usize; 2]; 4]) -> bool {
    wrong.is_empty() && counts.iter().all(|c| c[0] > 0 && c[1] > 0)
}

impl Cues {
    /// The tracks that tell `part`: each cue, and whether only its tracks
    /// that the brake moves.
    fn telling(&self, part: Part) -> Vec<(&EngineCue, bool)> {
        let list: Vec<(&Option<EngineCue>, bool)> = match part {
            Part::Idle => vec![(&self.engine, false)],
            Part::Pull | Part::Again if self.pull.is_some() => vec![(&self.pull, false)],
            Part::Pull | Part::Again => vec![(&self.engine, false)],
            Part::Brake | Part::Handbrake => vec![(&self.tyres, true), (&self.engine, true)],
        };
        list.into_iter()
            .filter_map(|(c, braked)| Some((c.as_ref()?, braked)))
            .collect()
    }
}

/// The sounds of `part`'s tracks and the loudest they are with `params`,
/// `time` seconds into it: a track of the pull may start late.
fn expected(cues: &Cues, part: Part, time: f32, params: &[(u32, f32)]) -> (HashSet<u32>, f32) {
    let (mut sounds, mut most) = (HashSet::new(), 0.0f32);
    for (cue, braked) in cues.telling(part) {
        for (t, (gain, _)) in cue.tracks.iter().zip(cue.mix(params)) {
            if braked && !t.curves.iter().any(|c| c.param == PARAM_BRAKE) {
                continue;
            }
            sounds.insert(t.sound.hash);
            sounds.extend(t.takes.iter().map(|t| t.0.hash));
            if matches!(part, Part::Idle | Part::Brake | Part::Handbrake) || time > t.start + LATE {
                most = most.max(gain);
            }
        }
    }
    (sounds, most)
}

/// The curves' values for `input`, the speed's first, worked out here and not by the code the
/// check is of: on asphalt, `load` as asked.
fn values(input: &EngineInput, braking: bool, asphalt: f32) -> Vec<(u32, f32)> {
    let top = input.top.max(1.0);
    let load = if braking {
        0.0
    } else {
        input.throttle.max(0.0)
    };
    vec![
        (PARAM_SPEED, (input.speed.abs() / top).min(1.0)),
        (PARAM_LOAD, load),
        (PARAM_REVS, input.revs.unwrap_or(0.0)),
        (PARAM_REVERSE, f32::from(input.speed < 0.0)),
        (PARAM_SLIDE, (input.slide.abs() * 2.5 / top).min(1.0)),
        (PARAM_SURFACE, asphalt),
        (PARAM_BRAKE, f32::from(braking)),
        (m2_engine::audio::PARAM_GEAR, 0.0),
        (m2_engine::audio::PARAM_AIR, 0.0),
        (m2_engine::audio::PARAM_LAUNCH, 0.0),
    ]
}

/// Puts a vehicle through its parts: `drive` moves it a tick with a
/// throttle, a foot brake and a handbrake, and says how its engine is
/// heard.
pub fn listen(
    audio: &mut GameAudio,
    cues: &Cues,
    asphalt: f32,
    mut drive: impl FnMut(f32, bool, bool) -> EngineInput,
) -> Heard {
    let mut heard = Heard::default();
    let mut slow = true;
    for (part, seconds) in PARTS {
        let i = match part {
            Part::Idle => 0,
            Part::Pull | Part::Again => 1,
            Part::Brake => 2,
            Part::Handbrake => 3,
        };
        for k in 0..(PULL_LIMIT / DT) as usize {
            let time = k as f32 * DT;
            let pulls = matches!(part, Part::Pull | Part::Again);
            if time >= seconds && !(pulls && slow) {
                break;
            }
            let throttle = match part {
                Part::Pull | Part::Again => 1.0,
                _ => 0.0,
            };
            let input = drive(throttle, part == Part::Brake, part == Part::Handbrake);
            audio.engine(Some(input), DT);
            audio.run_silent(DT);
            let braking = matches!(part, Part::Brake | Part::Handbrake);
            slow = input.speed.abs() < input.top * 0.5;
            let mut values = values(&input, braking, asphalt);
            let (sounds, gain) = expected(cues, part, time, &values);
            let e = &mut heard[i];
            // At each tenth of its top speed.
            for tenth in 0..=10 {
                values[0] = (PARAM_SPEED, tenth as f32 / 10.0);
                e.can = e.can.max(expected(cues, part, f32::INFINITY, &values).1);
            }
            e.has |= !sounds.is_empty();
            if braking && input.speed.abs() < ROLLS {
                continue;
            }
            e.data = e.data.max(gain);
            let ours = audio.playing().into_iter();
            e.ours = ours
                .filter(|(hash, ..)| sounds.contains(hash))
                .map(|(_, gain, _)| gain)
                .fold(e.ours, f32::max);
        }
    }
    heard
}

/// A level square of asphalt.
fn asphalt() -> anyhow::Result<CollisionShape> {
    let half = 3000.0;
    CollisionShape::mesh_of(
        &[
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ],
        &[[0, 1, 2], [0, 2, 3]],
        &[m2_assets::name_hash("TERRAIN_ASPHALT"); 2],
    )
    .ok_or_else(|| anyhow::anyhow!("no ground"))
}

/// `spec` stood on `ground` and settled.
fn stand(spec: &VehicleSpec, ground: &CollisionShape) -> Option<(Physics, VehicleId)> {
    let mut p = Physics::new();
    p.add_static(StaticKey::Cell(1), ground, Vec3::ZERO, Quat::IDENTITY);
    p.step(DT);
    let rest = spec.rest_on(Vec3::new(0.0, 0.0, -2500.0), 0.0, |_| Some(0.0))?;
    let id = p.add_vehicle_turned(spec, rest.position + Vec3::Y * 0.2, rest.rotation);
    for _ in 0..(2.0 / DT) as usize {
        p.drive(id, VehicleControls::default());
        p.step(DT);
    }
    Some((p, id))
}

/// Waits until `audio` has the sounds `still` is heard with. Whether it
/// has within [`READ_LIMIT`].
fn read(audio: &mut GameAudio, still: EngineInput) -> bool {
    let from = Instant::now();
    loop {
        audio.engine(Some(still), DT);
        audio.run_silent(DT);
        if audio.engine_read(still.bank, still.set) {
            return true;
        }
        if from.elapsed() > READ_LIMIT {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Every vehicle model with an engine's sound set, by its name: its
/// template with the shortest name, for one without a tag.
fn vehicles(templates: &Templates) -> BTreeMap<String, (u32, u32, VehicleKind)> {
    let mut of: HashMap<u32, (String, u32, VehicleKind)> = HashMap::new();
    for (&id, t) in &templates.infos {
        let (Some(model), Some(kind)) = (t.model, t.vehicle) else {
            continue;
        };
        let Some(name) = templates.names.get(&id) else {
            continue;
        };
        if templates.engine_set_for_model(model).is_none() {
            continue;
        }
        let this = (name.clone(), id, kind);
        let order = |v: &(String, u32, VehicleKind)| (v.0.len(), v.0.clone(), v.1);
        let held = of.entry(model).or_insert_with(|| this.clone());
        if order(&this) < order(held) {
            *held = this;
        }
    }
    of.into_iter()
        .map(|(model, (name, id, kind))| (format!("{name} {model:08x}"), (id, model, kind)))
        .collect()
}

pub fn run(install: &Install) -> anyhow::Result<bool> {
    let mut source = install.open_world()?;
    let models: HashSet<u32> = {
        let index = source.archive().index();
        let all = index.assets().iter();
        all.filter(|a| index.type_hash(a) == MODEL_TYPE)
            .map(|a| a.name_hash)
            .collect()
    };
    let (templates, _) = Templates::read(&mut source, &models);
    let tables = m2_engine::audio::world_cue_tables(&mut source);
    let ground = asphalt()?;
    let road = m2_engine::surface::tyre_class(m2_assets::name_hash("TERRAIN_ASPHALT"));
    let mut audio = GameAudio::silent(Some(install));
    let mut held: HashMap<u32, Option<EngineCue>> = HashMap::new();
    let list = vehicles(&templates);
    let mut wrong: Vec<String> = Vec::new();
    let mut counts = [[0; 2]; 4];
    for (name, &(id, model, kind)) in &list {
        let Some(set) = templates.engine_set_for_model(model) else {
            continue;
        };
        let gears = templates.sound_gearbox_for_model(model);
        let tuning = templates.tuning.get(&id).copied();
        let kind_name = match kind {
            VehicleKind::Car => "car",
            VehicleKind::Tank => "tank",
            VehicleKind::Boat => m2_engine::vehicle::BOAT,
            VehicleKind::Helicopter => m2_engine::vehicle::HELICOPTER,
            VehicleKind::Unknown => "unknown",
        };
        let bank = templates
            .engine_for_model(model)
            .unwrap_or_else(|| m2_assets::name_hash(crate::sound::engine_bank(kind_name, name)));
        let mut cue = |event: u32| {
            let key = audio.cue_of(set, event)?;
            let read = held
                .entry(key)
                .or_insert_with(|| EngineCue::read_any(&mut source, &tables, key))
                .clone();
            let in_table = tables
                .iter()
                .any(|t| t.mix(key).is_some() || t.cue_record(key).is_some());
            let fault = cue_fault(key, read.is_some(), in_table);
            wrong.extend(fault.map(|f| format!("{name} {f}")));
            read
        };
        let cues = Cues {
            engine: cue(ENGINE_LOOP_EVENT),
            pull: cue(THROTTLE_ON_EVENT),
            tyres: cue(TYRE_LOOP_EVENT),
        };
        let top = gears
            .and_then(|g| g.top_speed())
            .filter(|&t| t > 0.0)
            .or(tuning.and_then(|t| t.max_speed))
            .unwrap_or(30.0);
        let still = EngineInput {
            load_time: gears.map(|g| g.load_transition_time),
            ..EngineInput::standing(bank, set, top)
        };
        if !read(&mut audio, still) {
            println!("vehicle-sounds-check: {name}: its engine's sounds were not read");
            wrong.push(format!("{name} engine's sounds not read"));
            continue;
        }
        let grounded = matches!(kind, VehicleKind::Car | VehicleKind::Tank);
        let body = grounded.then(|| {
            let data = source.model(model).ok()?;
            let parsed = data.parse().ok()?;
            let entry = CatalogueEntry {
                model,
                kind: kind_name.to_owned(),
                label: name.clone(),
            };
            let spec = VehicleSpec::from_model(&entry, &parsed)?
                .with_chassis(&parsed, &data.base)
                .tuned(tuning);
            stand(&spec, &ground)
        });
        let mut body = body.flatten();
        let moved = match (&body, grounded) {
            (Some(_), _) => Moved::Driven,
            (None, true) => Moved::NotStood,
            (None, false) => Moved::MadeUp,
        };
        // Speeds made up, for one whose own physics is not run here.
        let mut speed = 0.0f32;
        let heard = listen(&mut audio, &cues, road, |throttle, foot, hand| {
            let mut input = EngineInput { throttle, ..still };
            if let Some((p, id)) = body.as_mut() {
                let controls = VehicleControls {
                    // The foot brake is the throttle against the way it goes.
                    throttle: if foot { -1.0 } else { throttle },
                    brake: hand,
                    ..Default::default()
                };
                p.drive(*id, controls);
                p.step(DT);
                input.throttle = controls.throttle;
                input.moved(p, *id, gears);
            } else {
                let braking = foot || hand;
                let rate = if braking { -0.5 } else { throttle / 4.0 };
                speed = (speed + rate * top * DT).clamp(0.0, top);
                input.speed = speed;
                input.braking = braking;
            }
            input
        });
        audio.engine(None, DT);
        let told: Vec<String> = NAMES
            .iter()
            .zip(&heard)
            .map(|(n, e)| format!("{n}: {}", e.told()))
            .collect();
        let how = match moved {
            Moved::Driven => "",
            Moved::MadeUp => " (speeds made up)",
            Moved::NotStood => " (not stood on the road, speeds made up)",
        };
        println!(
            "vehicle-sounds-check: {name}, set {set:08x}{how}: {}",
            told.join("; ")
        );
        for (i, e) in heard.iter().enumerate() {
            counts[i][0] += usize::from(e.has);
            counts[i][1] += usize::from(e.has && e.ours > HEARD);
        }
        let bad = faults(&heard, moved).into_iter();
        wrong.extend(bad.map(|f| format!("{name} {f}")));
    }
    let counted: Vec<String> = NAMES
        .iter()
        .zip(counts)
        .map(|(n, [data, ours])| format!("{n} {ours} of {data}"))
        .collect();
    let good = passes(&wrong, &counts);
    println!(
        "vehicle-sounds-check: {} {} vehicles, ours of the data's: {}{}",
        if good { "PASS" } else { "FAIL" },
        list.len(),
        counted.join(", "),
        if wrong.is_empty() {
            String::new()
        } else {
            format!("; wrong: {}", wrong.join(", "))
        }
    );
    Ok(good)
}
