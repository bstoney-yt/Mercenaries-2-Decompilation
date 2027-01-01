//! `--spawn-fade-check` (with `--mission`): the vehicles road traffic and
//! the island's vehicle spawners send come up over three quarters of a
//! second, their riders with the square of the vehicle's opacity past one
//! half (docs/fidelity/road-routes.md). She is put on a street of
//! Maracaibo's centre and each such vehicle's opacity is read as it is
//! drawn. Prints a line for each and `spawn-fade-check: PASS` or `FAIL`.
//! Its numbers measure; nothing in play uses them.
//!
//! The scripts are played on until the world no longer stands still in
//! their streaming wait and the street's layer is in: the world stays
//! stopped for good once nobody runs them, and she never lands. From then
//! on they are left alone, or they would put her where the new game starts.
//! What loads is waited for by the clock on the wall, as play runs faster
//! than that here.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use m2_math::glam::Vec3;
use m2_render::gpu::WgpuBackend;

use crate::game::Game;
use crate::player::Intent;

/// Over the street, a little above it.
const STREET: Vec3 = Vec3::new(2544.0, -28.0, 1326.0);
/// The longest the scripts, the street and the riders' clips are each
/// waited for, seconds on the wall.
const LOAD: f32 = 120.0;
/// The longest the vehicles are watched, seconds of play.
const SECONDS: f32 = 180.0;
/// How long a vehicle takes to come up, seconds.
const FADE: f32 = 0.75;
/// How long each is watched, seconds.
const WATCHED: f32 = 1.0;
/// Vehicles seen coming up that are enough, and the fewest that pass.
const ENOUGH: usize = 8;
const LEAST: usize = 3;
/// How far a drawn opacity may be from the curve.
const OFF: f32 = 0.03;
/// Steps from one drawn picture to the next.
const EVERY: u32 = 4;

/// The opacity each vehicle was last drawn with, by its slot, and one of
/// its riders'.
pub type Drawn = HashMap<usize, (f32, Option<f32>)>;

/// What a step does besides its tick of play.
#[derive(Clone, Copy, Debug)]
struct Step {
    /// The scripts run too.
    scripts: bool,
    /// A picture is drawn after it.
    draw: bool,
}

/// One vehicle in a picture.
#[derive(Clone, Copy, Debug)]
struct Shown {
    slot: usize,
    entity: u32,
    /// Sent by road traffic or a live spawner.
    sent: bool,
    opacity: f32,
    rider: Option<f32>,
}

/// One vehicle coming up: its entity, and for each picture since it was
/// first drawn the seconds since then, its opacity and its rider's.
struct Coming {
    entity: u32,
    seen: Vec<(f32, f32, Option<f32>)>,
}

/// One watched to its end.
struct Judged {
    slot: usize,
    entity: u32,
    from: f32,
    wrong: Option<String>,
    ridden: bool,
}

/// What is wrong with how a vehicle came up, if anything.
fn fault(seen: &[(f32, f32, Option<f32>)]) -> Option<String> {
    let &(_, first, _) = seen.first()?;
    if first > 0.2 {
        return Some(format!("first drawn at opacity {first:.2}"));
    }
    for &(t, vehicle, rider) in seen {
        let want = (first + t / FADE).min(1.0);
        if (vehicle - want).abs() > OFF {
            return Some(format!("{vehicle:.2} after {t:.2} s, not {want:.2}"));
        }
        let want = if vehicle > 0.5 {
            vehicle * vehicle
        } else {
            0.0
        };
        if let Some(rider) = rider.filter(|r| (r - want).abs() > OFF) {
            return Some(format!(
                "a rider at {rider:.2} in a vehicle at {vehicle:.2}, not {want:.2}"
            ));
        }
    }
    None
}

/// Every vehicle sent since the first picture, and how it came up.
#[derive(Default)]
struct Watch {
    /// Who stood in each slot in the last picture.
    before: Option<HashMap<usize, u32>>,
    coming: HashMap<usize, Coming>,
    good: usize,
    bad: usize,
    /// Of those, with a rider drawn while the vehicle was past one half
    /// and not yet whole.
    ridden: usize,
    /// Part faded ones nobody sent, counted in each picture.
    others: usize,
}

impl Watch {
    /// Takes the picture at `now`; those watched long enough with it.
    fn picture(&mut self, now: f32, shown: &[Shown]) -> Vec<Judged> {
        let mut up = HashMap::new();
        for s in shown {
            up.insert(s.slot, s.entity);
            if !s.sent {
                self.others += usize::from(s.opacity < 1.0);
                continue;
            }
            let was = (self.before.as_ref()).is_none_or(|b| b.get(&s.slot) == Some(&s.entity));
            if !was {
                let (entity, seen) = (s.entity, vec![(now, s.opacity, s.rider)]);
                self.coming.insert(s.slot, Coming { entity, seen });
            } else if let Some(c) = self.coming.get_mut(&s.slot) {
                c.seen.push((now, s.opacity, s.rider));
            }
        }
        // One gone again before it was whole says nothing.
        (self.coming).retain(|slot, c| up.get(slot) == Some(&c.entity));
        self.before = Some(up);
        let done: Vec<usize> = (self.coming.iter())
            .filter(|(_, c)| now - c.seen[0].0 >= WATCHED)
            .map(|(&s, _)| s)
            .collect();
        let done = done.into_iter().filter_map(|slot| {
            let mut c = self.coming.remove(&slot)?;
            let from = c.seen[0].0;
            c.seen.iter_mut().for_each(|s| s.0 -= from);
            let wrong = fault(&c.seen);
            let ridden = (c.seen.iter()).any(|s| s.2.is_some() && s.1 > 0.5 && s.1 < 1.0);
            self.ridden += usize::from(ridden);
            match wrong {
                None => self.good += 1,
                Some(_) => self.bad += 1,
            }
            Some(Judged {
                slot,
                entity: c.entity,
                from,
                wrong,
                ridden,
            })
        });
        done.collect()
    }

    /// Whether more would change nothing.
    fn enough(&self) -> bool {
        self.good + self.bad >= ENOUGH && (self.ridden > 0 || self.bad > 0)
    }

    fn verdict(&self) -> Result<String, String> {
        let said = format!(
            "{} of {} came up over {FADE} s, {LEAST} needed; {} ridden; {} others drawn part faded",
            self.good,
            self.good + self.bad,
            self.ridden,
            self.others
        );
        if self.bad == 0 && self.good >= LEAST && self.ridden > 0 && self.others == 0 {
            Ok(said)
        } else {
            Err(said)
        }
    }
}

/// Why she can't be put at `street` yet, if so.
fn not_ready(game: &Game, street: Vec3) -> Option<String> {
    if game.stopped {
        return Some("the scripts still hold the world in their streaming wait".into());
    }
    let people = &game.scene.people;
    let world = game.scene.world.as_ref()?;
    let zones = (world.index.zones.iter()).filter(|z| people.layer_in(Some(z.layer)));
    let sends = m2_engine::population::zone_at(zones, street.x, street.z)
        .is_some_and(|z| z.vehicles as usize >= LEAST);
    (!sends).then(|| "no zone of the layers in sends vehicles to the street".into())
}

/// Why she does not stand yet, if so.
fn not_landed(game: &Game) -> Option<String> {
    let landed = game.scene.player.as_ref().is_some_and(|p| p.landed);
    (!landed).then(|| {
        format!(
            "no street under her; the world stopped: {}, still loading: {:?}",
            game.stopped,
            game.loads_left()
        )
    })
}

/// Runs the check at `street`, its vehicles watched for `seconds` at most,
/// `step` taking each step of play; `clock` is the seconds on the wall.
fn run(
    game: &mut Game,
    (street, seconds): (Vec3, f32),
    tick: f32,
    clock: impl Fn() -> f32,
    mut step: impl FnMut(&mut Game, Step) -> anyhow::Result<()>,
) -> anyhow::Result<Result<String, String>> {
    let mut steps = 0u32;
    let mut step = |game: &mut Game, scripts: bool| {
        // Whoever fights here, she lives through it.
        game.combat.hp = game.combat.max_hp;
        steps += 1;
        let draw = steps.is_multiple_of(EVERY);
        step(game, Step { scripts, draw })?;
        anyhow::Ok(draw)
    };
    let from = clock();
    while let Some(why) = not_ready(game, street) {
        if clock() - from > LOAD {
            return Ok(Err(format!("not judged after {LOAD:.0} s: {why}")));
        }
        step(game, true)?;
    }
    if let Some(p) = game.scene.player.as_mut() {
        // As the scripts move her (the new game may start her seated).
        p.drop_at(street);
        p.driving = None;
        p.chase_target = None;
    }
    game.teleported();
    let from = clock();
    while let Some(why) = not_landed(game) {
        if clock() - from > LOAD {
            return Ok(Err(format!("not judged after {LOAD:.0} s: {why}")));
        }
        step(game, false)?;
    }
    eprintln!("spawn-fade-check: she stands at {:.0}", game.focus());
    game.scene.drawn_opacity = Some(Drawn::new());
    let mut watch = Watch::default();
    for i in 1..=(seconds / tick).round() as u32 {
        if !step(game, false)? {
            continue;
        }
        let drawn = game.scene.drawn_opacity.replace(Drawn::new());
        let shown: Vec<Shown> = (drawn.unwrap_or_default().into_iter())
            .map(|(slot, (opacity, rider))| {
                let v = &game.scene.vehicles[slot];
                let entity = v.spot.map_or(0, |(e, _, _)| e);
                Shown {
                    slot,
                    entity,
                    sent: game.roads.owns(v) || game.traffic.sends(entity),
                    opacity,
                    rider,
                }
            })
            .collect();
        for j in watch.picture(i as f32 * tick, &shown) {
            eprintln!(
                "spawn-fade-check: {:#x} {} at {:.1} s: {}{}",
                j.entity,
                game.scene.vehicles[j.slot].spec.label,
                j.from,
                j.wrong.as_deref().unwrap_or("came up as it should"),
                if j.ridden { ", ridden" } else { "" },
            );
        }
        if watch.enough() {
            break;
        }
    }
    game.scene.drawn_opacity = None;
    Ok(watch.verdict())
}

/// Plays the check in the install's world, the scripts `link` if they run,
/// drawing with a lens of (field of view, aspect). The riders' seats are
/// the hijacks' to fill ([`crate::hijack::Hijacks::seat`]), as in play.
pub fn play(
    backend: &mut WgpuBackend,
    game: &mut Game,
    install: &m2_engine::Install,
    mut link: Option<&mut crate::mission::MissionLink>,
    tick: f32,
    (fov, aspect): (f32, f32),
) -> anyhow::Result<()> {
    let mut seats = crate::hijack::Hijacks::start(install, None);
    let mut keys = crate::input::Input::default();
    let mut step = |game: &mut Game, s: Step| {
        seats.tick(game, &mut keys, tick);
        game.step(Intent::default(), tick);
        seats.seat(game, tick);
        if let Some(link) = link.as_mut().filter(|_| s.scripts) {
            link.tick(game, tick);
        }
        if s.draw {
            crate::render(backend, game, fov, aspect, None)?;
        }
        anyhow::Ok(seats.loading())
    };
    let started = Instant::now();
    let (mut i, mut loading) = (0u32, true);
    while loading && started.elapsed() < Duration::from_secs_f32(LOAD) {
        let draw = i.is_multiple_of(EVERY);
        let scripts = true;
        loading = step(game, Step { scripts, draw })?;
        i += 1;
    }
    if loading {
        // One that failed is logged as it does.
        eprintln!("spawn-fade-check: the riders' scripts still load after {LOAD:.0} s: none sit");
    }
    let clock = || started.elapsed().as_secs_f32();
    match run(game, (STREET, SECONDS), tick, clock, |g, s| {
        step(g, s).map(|_| ())
    })? {
        Ok(said) => eprintln!("spawn-fade-check: PASS {said}"),
        Err(why) => eprintln!("spawn-fade-check: FAIL {why}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    use m2_engine::population::{DensityZone, RoadLanes};
    use m2_math::glam::{Mat4, Vec2};
    use m2_render::RenderBackend as _;

    /// A vehicle's pictures every 15th of a second, its opacity and its
    /// rider's by the time since it came up.
    fn seen(f: impl Fn(f32) -> (f32, f32)) -> Vec<(f32, f32, Option<f32>)> {
        (0..16)
            .map(|i| i as f32 / 15.0)
            .map(|t| (t, f(t).0, Some(f(t).1)))
            .collect()
    }

    fn curve(t: f32) -> f32 {
        (t / FADE).clamp(0.0, 1.0)
    }

    fn square(p: f32) -> f32 {
        if p > 0.5 { p * p } else { 0.0 }
    }

    #[test]
    fn only_a_vehicle_that_comes_up_over_its_time_passes() {
        let p = curve;
        assert_eq!(fault(&seen(|t| (p(t), square(p(t))))), None);
        assert!(fault(&seen(|_| (1.0, 1.0))).is_some(), "whole at once");
        assert!(fault(&seen(|t| (p(t), p(t)))).is_some(), "riders with it");
        let slow = |t: f32| p(t * 0.5);
        assert!(fault(&seen(|t| (slow(t), square(slow(t))))).is_some());
    }

    /// The verdict on `n` vehicles that come up one a second from the
    /// first, each drawn by `f` of the seconds since.
    fn verdict(n: usize, sent: bool, f: impl Fn(f32) -> (f32, Option<f32>)) -> bool {
        let mut w = Watch::default();
        for i in 0..(n as u32 + 2) * 15 {
            let now = i as f32 / 15.0;
            let shown: Vec<Shown> = (0..n)
                .filter(|&k| now >= (k + 1) as f32)
                .map(|k| {
                    let (opacity, rider) = f(now - (k + 1) as f32);
                    Shown {
                        slot: k,
                        entity: 0xf200_0000 + k as u32,
                        sent,
                        opacity,
                        rider,
                    }
                })
                .collect();
            w.picture(now, &shown);
        }
        w.verdict().is_ok()
    }

    #[test]
    fn nothing_seen_or_too_little_of_it_never_passes() {
        let right = |t: f32| (curve(t), Some(square(curve(t))));
        assert!(verdict(LEAST, true, right));
        assert!(!verdict(0, true, right), "none sent");
        assert!(!verdict(LEAST - 1, true, right), "too few");
        assert!(!verdict(LEAST, true, |_| (1.0, Some(1.0))), "whole at once");
        assert!(!verdict(LEAST, true, |t| (curve(t), None)), "no riders");
        let late = |t: f32| (curve(t), (t > FADE).then_some(1.0));
        assert!(!verdict(LEAST, true, late), "riders seated once whole");
        assert!(!verdict(LEAST, false, right), "nobody sent them");
    }

    /// How a made-up city is played.
    #[derive(Clone, Copy)]
    struct City {
        /// Steps the scripts hold the world for; never let go without.
        held: Option<u32>,
        /// The vehicles road traffic asks for come in.
        sends: bool,
        ridden: bool,
        /// The fix is in: what is sent comes up over its time.
        fades: bool,
    }

    const GOOD: City = City {
        held: Some(100),
        sends: true,
        ridden: true,
        fades: true,
    };

    /// The whole check on a street of its own, as `--mission` leaves the
    /// game: the world stopped in the scripts' streaming wait, the city's
    /// layer not in yet.
    fn checked(city: City) -> Result<String, String> {
        const LIST: u32 = 0x8000_0007;
        const TAXI: u32 = 0x8000_0006;
        const LAYER: u32 = 0xc0;
        let mut street = crate::roads::tests::road(10, &[(0.0, -300.0), (0.0, 300.0)]);
        street.width = 26.0;
        street.lanes = Some(RoadLanes {
            strips: [(3, 5.0), (0, 8.0), (1, 4.0), (3, 5.0)],
            direction: None,
        });
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        let zone = DensityZone {
            entity: 1,
            name: String::new(),
            layer: LAYER,
            static_layer: false,
            outline: corners.map(|(x, z)| Vec2::new(x, z) * 400.0).to_vec(),
            vehicles: 6,
            people: 0,
            vehicle_list: LIST,
            people_list: 0,
            priority: 32,
            faction: 0,
        };
        let mut index = m2_engine::world::WorldIndex {
            roads: vec![street],
            zones: vec![zone],
            ..Default::default()
        };
        let db = &mut index.template_db;
        db.population.lists.insert(LIST, vec![(TAXI, 1.0)]);
        db.names.insert(TAXI, "A Taxi".into());
        let info = m2_engine::world::TemplateInfo {
            model: Some(1),
            vehicle: Some(m2_engine::world::VehicleKind::Car),
            engine: None,
            person: false,
            human: false,
        };
        db.by_name.insert("a taxi".into(), info);
        let mut backend = m2_render::RecordingBackend::new();
        let mut scene = crate::Scene::new(&mut backend).unwrap();
        let mut world = m2_engine::World::by_hand(index).unwrap();
        world.physics = crate::npc::tests::ground();
        scene.world = Some(world);
        scene.catalogue = Some(Default::default());
        scene.player = Some(crate::player::Player::new(50.0, 0.0, 0.0, None));
        scene.people.kinds = vec![crate::npc::tests::kind("Driver", true)];
        scene.people.state_layers = Some(Default::default());
        let camera = crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        game.stopped = true;
        let (tick, wall) = (1.0 / 60.0, Cell::new(0.0));
        let clock = || {
            wall.set(wall.get() + 0.5);
            wall.get()
        };
        let (mut ran, mut put) = (0, Vec::new());
        run(&mut game, (Vec3::Y * 2.0, 15.0), tick, clock, |game, s| {
            game.step(Intent::default(), tick);
            if s.scripts {
                ran += 1;
                if city.held.is_some_and(|n| ran >= n) {
                    game.stopped = false;
                    game.scene.people.state_layers = Some([LAYER].into());
                }
            }
            // What the loading threads would bring in of those asked for.
            let out = game.roads.out();
            for e in out.into_iter().filter(|_| city.sends) {
                if put.contains(&e) {
                    continue;
                }
                let at = Vec3::new(30.0 + 12.0 * put.len() as f32, 0.0, 40.0);
                put.push(e);
                let mut v = crate::scene::tests::parked(Some(e), None);
                let world = game.scene.world.as_mut().unwrap();
                v.id = Some(world.physics.add_vehicle(&v.spec, at, 0.0));
                v.model = crate::scene::tests::one_piece(&mut backend);
                let vehicle = game.scene.vehicles.len();
                game.scene.spawn_fades.model_up(vehicle, Some(e));
                game.scene.vehicles.push(v);
                if city.ridden {
                    game.scene.riders.push(crate::hijack::Rider {
                        vehicle,
                        prop: None,
                        guid: None,
                        seat: 0,
                        kind: 0,
                        rig: crate::npc::tests::rig(),
                        outfit: Vec::new(),
                        frame: Mat4::from_translation(at),
                        body: m2_engine::weapons::SeatedBody::READ,
                        seat_idle: None,
                    });
                }
            }
            if !city.fades {
                game.scene.spawn_fades = Default::default();
            }
            if s.draw {
                let view = game.view(60.0, 1.5);
                let mut queue = m2_render::DrawQueue::new();
                backend.take_commands();
                backend.begin_frame(&view)?;
                let fight = &game.combat;
                game.scene.draw(&mut backend, &mut queue, &view, fight)?;
                queue.flush(&view, &mut backend)?;
                backend.end_frame()?;
            }
            Ok(())
        })
        .unwrap()
    }

    /// The rides of 2027-01-01 both ended with no street under her: nobody
    /// ran the scripts any more, whose streaming wait had the world stopped.
    #[test]
    fn the_check_plays_the_scripts_wait_out_and_reaches_the_fade() {
        let said = checked(GOOD);
        assert!(said.is_ok(), "{said:?}");
    }

    #[test]
    fn the_check_fails_what_stands_there_whole() {
        let said = checked(City {
            fades: false,
            ..GOOD
        });
        assert!(said.unwrap_err().starts_with("0 of 6 "));
    }

    #[test]
    fn the_check_fails_when_it_never_sees_a_fade() {
        let none = checked(City {
            sends: false,
            ..GOOD
        });
        assert!(none.unwrap_err().starts_with("0 of 0 "));
        let empty = checked(City {
            ridden: false,
            ..GOOD
        });
        assert!(empty.unwrap_err().contains("; 0 ridden"));
        let held = checked(City { held: None, ..GOOD });
        assert!(held.unwrap_err().contains("streaming wait"));
    }
}
