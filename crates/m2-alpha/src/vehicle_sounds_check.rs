//! `--vehicle-sounds-check`: a few vehicles' ([`SHORT`] and one whose
//! bank has no engine in it), with `--vehicle-sounds-all-check` every vehicle's, idle, pull, foot brake and
//! handbrake, headless: whether its data has a sound for each and whether
//! ours plays it. Each model with an engine's sound set stands, pulls away,
//! brakes, pulls and handbrakes on level asphalt, a car or a tank by the
//! game's own physics, a boat or an aircraft at speeds made up here; what
//! that gives goes to the game's own engine sounds
//! ([`crate::sound::GameAudio::engine`]), mixed into nothing. One line a
//! vehicle with the time it took, then `vehicle-sounds-check: PASS` or
//! `FAIL` (`vehicle-sounds-all-check:` for every vehicle). A `FAIL` is said
//! as soon as one is certain, and at [`LIMIT`] what was not reached is one.
//! A test driver: nothing in play depends on it.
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
/// How long the whole check goes on starting vehicles, wall clock: a run
/// that is played for a pull request is ended after 10 minutes, and one
/// vehicle can take almost a minute.
const LIMIT: Duration = Duration::from_secs(480);
/// How long a vehicle whose bank has no engine is looked for, wall clock.
const SEEK: Duration = Duration::from_secs(60);
/// The templates of the short check: those the sounds were corrected for
/// (a sport bike's pull, a VZ jeep's and a Capuchin's brakes).
const SHORT: [&str; 3] = ["Sportbike (Civ)", "M151 Softtop (VZ)", "M35 (Cargo) (VZ)"];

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

/// Takes the vehicles `names` one after another with `hear`, which gives
/// what is wrong with one, for as long as `limit` by the clock `now`. Says
/// `FAIL` with the first thing wrong, and gives all of them; those not
/// reached are one.
pub fn tour(
    check: &str,
    names: &[String],
    limit: Duration,
    now: &mut dyn FnMut() -> Duration,
    mut hear: impl FnMut(usize) -> Vec<String>,
    say: &mut dyn FnMut(String),
) -> Vec<String> {
    let mut wrong: Vec<String> = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let at = now();
        if at >= limit {
            let left = &names[i..];
            wrong.push(format!(
                "{} of {} vehicles not reached in {:.0} s: {}",
                left.len(),
                names.len(),
                at.as_secs_f32(),
                left.join(", ")
            ));
            break;
        }
        say(format!("{check}: {} of {}: {name}", i + 1, names.len()));
        let bad = hear(i);
        if wrong.is_empty() && !bad.is_empty() {
            say(format!("{check}: FAIL already: {}", bad.join(", ")));
        }
        wrong.extend(bad);
    }
    wrong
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

/// A vehicle's template, model and kind, by its name.
type Vehicles = BTreeMap<String, (u32, u32, VehicleKind)>;

/// Every vehicle model with an engine's sound set, by its name: its
/// template with the shortest name, for one without a tag.
fn vehicles(templates: &Templates) -> Vehicles {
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

fn kind_name(kind: VehicleKind) -> &'static str {
    match kind {
        VehicleKind::Car => "car",
        VehicleKind::Tank => "tank",
        VehicleKind::Boat => m2_engine::vehicle::BOAT,
        VehicleKind::Helicopter => m2_engine::vehicle::HELICOPTER,
        VehicleKind::Unknown => "unknown",
    }
}

/// The sound bank of a vehicle's engine.
fn bank_of(templates: &Templates, name: &str, model: u32, kind: VehicleKind) -> u32 {
    templates
        .engine_for_model(model)
        .unwrap_or_else(|| m2_assets::name_hash(crate::sound::engine_bank(kind_name(kind), name)))
}

/// Those of `all` the short check takes: [`SHORT`]'s, and the first other
/// one `silent` says has no engine in its bank (`None` once there is no time
/// left to look); and what is wrong. Without that one the check has not tried
/// what it is for, so that is wrong too.
fn short(
    templates: &Templates,
    all: &Vehicles,
    mut silent: impl FnMut(&str, u32, VehicleKind) -> Option<bool>,
) -> (Vehicles, Vec<String>) {
    let (mut list, mut wrong) = (Vehicles::new(), Vec::new());
    for name in SHORT {
        let model = templates.get(name).and_then(|t| t.model);
        match all.iter().find(|(_, v)| Some(v.1) == model) {
            Some((name, &v)) => drop(list.insert(name.clone(), v)),
            None => wrong.push(format!("no vehicle {name} with an engine's sound set")),
        }
    }
    let mut why = "none of them has one";
    let mut found = None;
    for (name, &v) in all.iter().filter(|(name, _)| !list.contains_key(*name)) {
        match silent(name, v.1, v.2) {
            Some(true) => found = Some((name.clone(), v)),
            Some(false) => continue,
            None => why = "the time to look for one ran out",
        }
        break;
    }
    match found {
        Some((name, v)) => drop(list.insert(name, v)),
        None => wrong.push(format!(
            "could not judge a vehicle whose bank has no engine: {why}"
        )),
    }
    (list, wrong)
}

/// Runs the check, over `every` vehicle or the short list.
pub fn run(install: &Install, every: bool) -> anyhow::Result<bool> {
    let check = if every {
        "vehicle-sounds-all-check"
    } else {
        "vehicle-sounds-check"
    };
    let mut now = crate::check_wait::wall();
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
    let all = vehicles(&templates);
    println!(
        "{check}: the world opened and its tables read in {:.1} s, {} vehicles with an engine's sound set",
        now().as_secs_f32(),
        all.len()
    );
    let (list, missing) = if every {
        (all, Vec::new())
    } else {
        let until = now() + SEEK;
        let mut banks: HashMap<u32, bool> = HashMap::new();
        let list = short(&templates, &all, |name, model, kind| {
            let set = templates.engine_set_for_model(model);
            let cue = set.and_then(|set| audio.cue_of(set, ENGINE_LOOP_EVENT));
            let bank = bank_of(&templates, name, model, kind);
            if cue.is_none() {
                return Some(false);
            }
            if !banks.contains_key(&bank) && now() >= until {
                return None;
            }
            let none = || crate::sound::load_engine(install, bank).is_none();
            Some(*banks.entry(bank).or_insert_with(none))
        });
        println!(
            "{check}: its vehicles chosen at {:.1} s",
            now().as_secs_f32()
        );
        list
    };
    if !missing.is_empty() {
        println!("{check}: FAIL already: {}", missing.join(", "));
    }
    let mut counts = [[0; 2]; 4];
    let names: Vec<String> = list.keys().cloned().collect();
    let hear = |i: usize| {
        let name = &names[i];
        let (id, model, kind) = list[name];
        let mut wrong: Vec<String> = Vec::new();
        let Some(set) = templates.engine_set_for_model(model) else {
            return wrong;
        };
        let began = Instant::now();
        let gears = templates.sound_gearbox_for_model(model);
        let tuning = templates.tuning.get(&id).copied();
        let bank = bank_of(&templates, name, model, kind);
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
            let why = audio.engine_waits_for(bank, set);
            wrong.push(format!(
                "{name} engine's sounds not read in {:.0} s ({why})",
                READ_LIMIT.as_secs_f32()
            ));
            return wrong;
        }
        let read = began.elapsed();
        let grounded = matches!(kind, VehicleKind::Car | VehicleKind::Tank);
        let body = grounded.then(|| {
            let data = source.model(model).ok()?;
            let parsed = data.parse().ok()?;
            let entry = CatalogueEntry {
                model,
                kind: kind_name(kind).to_owned(),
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
        let built = began.elapsed();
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
            "{check}: {name}, set {set:08x}{how}: {}; {} ms reading its sounds, {} building it, {} listening",
            told.join("; "),
            read.as_millis(),
            (built - read).as_millis(),
            (began.elapsed() - built).as_millis()
        );
        for (i, e) in heard.iter().enumerate() {
            counts[i][0] += usize::from(e.has);
            counts[i][1] += usize::from(e.has && e.ours > HEARD);
        }
        let bad = faults(&heard, moved).into_iter();
        wrong.extend(bad.map(|f| format!("{name} {f}")));
        wrong
    };
    let mut say = |line: String| println!("{line}");
    let mut wrong = tour(check, &names, LIMIT, &mut now, hear, &mut say);
    wrong.extend(missing);
    let counted: Vec<String> = NAMES
        .iter()
        .zip(counts)
        .map(|(n, [data, ours])| format!("{n} {ours} of {data}"))
        .collect();
    let good = passes(&wrong, &counts);
    println!(
        "{check}: {} {} vehicles, ours of the data's: {}{}",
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// 30 vehicles, `each` taking so many seconds, `bad` with a fault: what
    /// is wrong, and what was said.
    fn toured(each: u64, bad: Option<usize>) -> (Vec<String>, Vec<String>) {
        let names: Vec<String> = (0..30).map(|i| format!("car {i}")).collect();
        let (at, mut said) = (Cell::new(Duration::ZERO), Vec::new());
        let wrong = tour(
            "test",
            &names,
            LIMIT,
            &mut || at.get(),
            |i| {
                at.set(at.get() + Duration::from_secs(each));
                let fault = (bad == Some(i)).then(|| format!("car {i} pull silent"));
                fault.into_iter().collect()
            },
            &mut |line| said.push(line),
        );
        (wrong, said)
    }

    /// Slow vehicles end it at its limit, with those not reached as what is
    /// wrong; quick ones are all heard and nothing is.
    #[test]
    fn the_tour_ends_at_its_limit_and_names_what_it_did_not_reach() {
        let (wrong, said) = toured(20, None);
        assert_eq!(said.len(), 24);
        assert_eq!(wrong.len(), 1);
        assert!(wrong[0].starts_with("6 of 30 vehicles not reached in 480 s: car 24,"));
        assert!(!passes(&wrong, &[[2, 2]; 4]));
        let (wrong, said) = toured(10, None);
        assert_eq!((wrong.len(), said.len()), (0, 30));
        assert!(passes(&wrong, &[[2, 2]; 4]));
    }

    /// A fault is said at once, before the next vehicle is begun.
    #[test]
    fn a_fault_is_said_as_soon_as_it_is_certain() {
        let (wrong, said) = toured(10, Some(3));
        assert_eq!(wrong, ["car 3 pull silent"]);
        assert_eq!(said[4], "test: FAIL already: car 3 pull silent");
        assert!(said[5].contains("car 4"));
    }

    /// The short check takes the three the sounds were corrected for and one
    /// with no engine in its bank. One of them that is not there is wrong, also
    /// that last one, whether none has such a bank or the time ran out.
    #[test]
    fn the_short_check_takes_its_few_vehicles() {
        let mut templates = Templates::default();
        let mut all = Vehicles::new();
        for (model, name) in (1..).zip(["Ambulance", "Bus"].into_iter().chain(SHORT)) {
            let info = m2_engine::world::TemplateInfo {
                model: Some(model),
                vehicle: Some(VehicleKind::Car),
                engine: None,
                person: false,
                human: false,
            };
            templates.by_name.insert(name.to_ascii_lowercase(), info);
            // Named for the model's template with the shortest name.
            all.insert(format!("v{model}"), (model, model, VehicleKind::Car));
        }
        let (list, wrong) = short(&templates, &all, |_, model, _| Some(model == 2));
        assert_eq!(list.keys().collect::<Vec<_>>(), ["v2", "v3", "v4", "v5"]);
        assert!(wrong.is_empty());
        for (silent, why) in [(Some(false), "none of them"), (None, "ran out")] {
            let (list, wrong) = short(&templates, &all, |_, _, _| silent);
            assert_eq!((list.len(), wrong.len()), (3, 1), "{wrong:?}");
            assert!(wrong[0].starts_with("could not judge") && wrong[0].contains(why));
            assert!(!passes(&wrong, &[[3, 3]; 4]));
        }
        all.remove("v4");
        let (list, wrong) = short(&templates, &all, |_, model, _| Some(model == 2));
        assert_eq!((list.len(), wrong.len()), (3, 1));
        assert!(wrong[0].contains(SHORT[1]), "{wrong:?}");
    }
}
