//! `--roof-edge-check` (it turns on `--drive`): what two people do at the
//! edge of a roof. A platform 10 m square is put 8 m over everything near
//! the vehicle she drives (the check's own, not drawn). A soldier stood on
//! it is first sent across it, to see that he walks at all, then to the
//! ground beside it, where no way leads: 10 s later he must still be on it,
//! alive, still sent there and held before a ledge. Then her vehicle is
//! stood with its side at the platform's edge, facing each way in turn, and
//! the use key gets her out by her door's exit clip. Where that clip ended
//! past the edge, she must be up there on the step it ends, and come down by
//! falling. Prints `roof-edge-check: PASS` or `FAIL` with where he ended
//! and why. Its numbers measure; nothing in play uses them.
//!
//! A frame is drawn after each step, as in play: what the game asks to load
//! comes in with the drawing ([`crate::scene::Scene::update`]), the soldier's
//! own model too. Without it he never came in to stand there.

use std::time::{Duration, Instant};

use m2_engine::{CollisionShape, StaticKey};
use m2_math::glam::{Quat, Vec3};

use crate::game::Game;
use crate::hijack::Hijacks;
use crate::player::Intent;

/// The soldier, and the number he goes by.
const WHO: &str = "VZ Soldier";
const GUID: u32 = 0x7E57_0052;
/// The platform's key, half its side and half its thickness, metres, and
/// how far its top is over the highest thing under it.
const KEY: StaticKey = StaticKey::Entity(0x7E57_0053);
const HALF: f32 = 5.0;
const THICK: f32 = 0.25;
const HIGH: f32 = 8.0;
/// How far past its edge what stands there counts as under it, metres: a
/// roof or a wall that near its height would be a way off it.
const ROUND: f32 = 3.0;
/// How long the soldier's model has to come in, seconds of the clock.
const LOAD: Duration = Duration::from_secs(90);
/// How far from her vehicle the platform's middle is, metres.
const ASIDE: f32 = 20.0;
/// How far across the platform the soldier is sent first, metres, how near
/// that counts as there and how long he has.
const ACROSS: f32 = 3.0;
const THERE: f32 = 1.0;
const CROSS: f32 = 5.0;
/// How long the soldier has to walk off, seconds.
const WALK: f32 = 10.0;
/// How far inside the edge her vehicle's side is, metres.
const INSIDE: f32 = 0.1;
/// How long she has to get out, and then to land, seconds.
const OUT: f32 = 10.0;
const FALL: f32 = 5.0;
/// How near the place her clip ended she must be a step later, metres.
const BY_CLIP: f32 = 0.5;

/// Draws a frame after a step, taking in what has loaded.
pub(crate) type Draw<'a> = dyn FnMut(&mut Game) -> anyhow::Result<()> + 'a;

/// The height of the highest thing under the platform about `at` and
/// [`ROUND`] about it, looked for from 60 m over it.
fn highest(game: &Game, at: Vec3) -> Option<f32> {
    let physics = &game.scene.world.as_ref()?.physics;
    let from = at.y + 60.0;
    let reach = (HALF + ROUND) as i32;
    (-reach..=reach)
        .flat_map(|x| (-reach..=reach).map(move |z| (x, z)))
        .filter_map(|(x, z)| {
            let p = (at + Vec3::new(x as f32, 0.0, z as f32)).with_y(from);
            physics
                .cast_ray(p, Vec3::NEG_Y, 200.0)
                .map(|(d, _)| from - d)
        })
        .reduce(f32::max)
}

/// What was seen of the soldier, his places from the platform's middle.
#[derive(Clone, Debug)]
struct Seen {
    /// He walked across the platform when sent there.
    walked: bool,
    /// The first place he was off it, how many seconds after he was sent to
    /// the ground, and how he was moving.
    left: Option<(Vec3, f32, String)>,
    /// Where he was at the end (or, gone, last) and how he was moving.
    at: Vec3,
    how: String,
    /// At the end: in play and alive, still sent, held before a ledge.
    alive: bool,
    sent: bool,
    held: bool,
}

/// Whether he is off the platform at `off` from its middle.
fn off_it(off: Vec3) -> bool {
    off.x.abs() > HALF || off.z.abs() > HALF || off.y < -1.0
}

impl Seen {
    /// Where he ended and why; `Err` unless the ledge kept him up there. He
    /// can walk, still wants to go and is kept from it by the ledge: one
    /// standing there for any other reason is no pass.
    fn told(&self) -> Result<String, String> {
        let Self { at, how, .. } = self;
        let ended = format!("he ended {at:.1} m from its middle, {how}");
        if let Some((off, t, how)) = &self.left {
            return Err(format!(
                "he left the platform at {off:.1} m from its middle {t:.1} s after he was sent to the ground, {how}; {ended}"
            ));
        }
        let on = "he stayed on the platform, but";
        match self {
            Self { alive: false, .. } => Err(format!("{on} died or went; {ended}")),
            Self { walked: false, .. } => Err(format!("{on} did not walk across it; {ended}")),
            Self { sent: false, .. } => Err(format!("{on} no longer wanted to go; {ended}")),
            Self { held: false, .. } => Err(format!("{on} not for the ledge; {ended}")),
            _ => Ok(format!("the ledge kept him on the platform: {ended}")),
        }
    }
}

/// The soldier's part: where he ended on or off the platform whose top's
/// middle is `top`, and why; `Ok` when the ledge kept him on it.
pub(crate) fn soldier_stays(
    game: &mut Game,
    draw: &mut Draw<'_>,
    tick: f32,
    top: Vec3,
) -> anyhow::Result<Result<String, String>> {
    let waited = Instant::now();
    loop {
        let model = (game.scene.world.as_ref()).and_then(|w| w.index.template_db.get(WHO)?.model);
        if (game.scene.people).bring_scripted(GUID, WHO, model, top + Vec3::Y * 0.1) {
            break;
        }
        if waited.elapsed() > LOAD {
            return Ok(Err(format!(
                "no {WHO} came in to stand there in {:.0} s (model {model:08x?}, {} models still being read)",
                LOAD.as_secs_f32(),
                game.scene.models_coming()
            )));
        }
        game.step(Intent::default(), tick);
        draw(game)?;
    }
    let mut last = (Vec3::ZERO, "never seen".to_owned());
    let mut look = |game: &Game| {
        if let Some((at, how)) = game.scene.people.moved_by(GUID) {
            last = (at - top, how);
        }
        last.clone()
    };
    for _ in 0..(1.0 / tick) as u32 {
        game.step(Intent::default(), tick);
        draw(game)?;
    }
    let across = top - Vec3::Z * ACROSS;
    game.scene.people.walk(GUID, vec![across]);
    let mut walked = false;
    for _ in 0..(CROSS / tick) as u32 {
        game.step(Intent::default(), tick);
        draw(game)?;
        let at = game.scene.people.place_of(GUID);
        walked = at.is_some_and(|a| a.distance(across) < THERE);
        if walked {
            break;
        }
    }
    let (at, how) = look(game);
    eprintln!(
        "roof-edge-check: sent across, he is {at:.1} m from its middle, {how}: {}",
        if walked { "there" } else { "not there" }
    );
    let goal = top + Vec3::new(0.0, -HIGH, HALF + 15.0);
    game.scene.people.walk(GUID, vec![goal]);
    let mut left = None;
    for k in 1..=(WALK / tick) as u32 {
        game.step(Intent::default(), tick);
        draw(game)?;
        let (at, how) = look(game);
        if left.is_none() && off_it(at) {
            left = Some((at, k as f32 * tick, how));
        }
    }
    let (at, how) = look(game);
    let people = &game.scene.people;
    let seen = Seen {
        walked,
        left,
        at,
        how,
        alive: people.place_of(GUID).is_some(),
        sent: people.is_sent(GUID),
        held: people.held_before_ledge(GUID),
    };
    Ok(seen.told())
}

/// Whether she was let go where her clip ended (`end`), a step later at
/// `out`, and came down by falling, `fell` seconds on: from up there that
/// takes over half a second.
fn fell_from(end: Vec3, out: Vec3, fell: Option<f32>) -> bool {
    out.distance(end) < BY_CLIP && fell.is_some_and(|s| s > 0.5)
}

/// What her part steps the game with.
struct Play<'a, 'b> {
    hijacks: Hijacks,
    input: crate::Input,
    draw: &'a mut Draw<'b>,
    tick: f32,
}

impl Play<'_, '_> {
    /// A step of play with the seats' and clips' own.
    fn step(&mut self, game: &mut Game, intent: Intent) -> anyhow::Result<()> {
        self.hijacks.tick(game, &mut self.input, self.tick);
        game.step(intent, self.tick);
        self.hijacks.seat(game, self.tick);
        (self.draw)(game)
    }
}

/// Her part, out of vehicle `i`: `None` when her clip ended on the
/// platform, else how she came down, `Ok` when she fell from where it
/// ended.
fn she_falls(
    game: &mut Game,
    play: &mut Play<'_, '_>,
    i: usize,
    top: Vec3,
    yaw: f32,
) -> anyhow::Result<Option<Result<String, String>>> {
    let tick = play.tick;
    let v = &game.scene.vehicles[i];
    let (Some(id), (lo, hi)) = (v.id, v.spec.hull) else {
        return Ok(Some(Err("her vehicle has no body".to_owned())));
    };
    // Its side at the edge towards +x, whichever side that is.
    let side = if yaw == 0.0 { hi.x } else { -lo.x };
    let at = top + Vec3::new(HALF - INSIDE - side, 0.3 - lo.y.min(0.0), 0.0);
    if let Some(w) = game.scene.world.as_mut() {
        w.physics.place_vehicle(id, at, Quat::from_rotation_y(yaw));
    }
    for _ in 0..(1.5 / tick) as u32 {
        play.step(game, Intent::default())?;
    }
    play.hijacks.exit_clip_end = None;
    let press = Intent {
        use_pressed: true,
        ..Intent::default()
    };
    play.step(game, press)?;
    let riding = |game: &Game| {
        let p = game.scene.player.as_ref();
        game.boarding.is_some() || p.is_none_or(|p| p.driving.is_some())
    };
    let mut took = 0.0;
    while riding(game) && took < OUT {
        play.step(game, Intent::default())?;
        took += tick;
    }
    if riding(game) {
        return Ok(Some(Err(format!("she did not get out in {OUT:.0} s"))));
    }
    let her = |game: &Game| {
        let p = game.scene.player.as_ref();
        p.map(|p| (p.character.position, p.landed && p.character.grounded))
    };
    let Some((out, _)) = her(game) else {
        return Ok(Some(Err("she is gone".to_owned())));
    };
    let Some(end) = play.hijacks.exit_clip_end else {
        return Ok(Some(Err(format!(
            "she got out, but not where an exit clip ended, {:.2} m from the platform's middle",
            out - top
        ))));
    };
    let mut fell = None;
    for k in 0..(FALL / tick) as u32 {
        play.step(game, Intent::default())?;
        if her(game).is_some_and(|(at, stands)| stands && at.y < top.y - 3.0) {
            fell = Some(k as f32 * tick);
            break;
        }
    }
    let told = format!(
        "her clip ended {:.2} m from the platform's middle, she was {:.2}, {}",
        end - top,
        out - top,
        match fell {
            Some(s) => format!("down after {s:.2} s"),
            None => format!("not down after {FALL:.0} s"),
        }
    );
    eprintln!("roof-edge-check: {told}");
    Ok((end.x - top.x >= HALF).then(|| {
        if fell_from(end, out, fell) {
            Ok(format!("she fell: {told}"))
        } else {
            Err(format!("she did not fall from where it ended: {told}"))
        }
    }))
}

/// Puts the platform in, its top's middle at `top`.
pub(crate) fn add_platform(physics: &mut m2_engine::Physics, top: Vec3) {
    let shape = CollisionShape::cuboid(Vec3::new(HALF, THICK, HALF));
    physics.add_static(KEY, &shape, top - Vec3::Y * THICK, Quat::IDENTITY);
}

/// The last line: the soldier's part and, each time she came out past the
/// edge, hers.
fn verdict(soldier: &Result<String, String>, falls: &[Result<String, String>]) -> String {
    let said = |r: &Result<String, String>| match r {
        Ok(s) => s.clone(),
        Err(s) => format!("(bad) {s}"),
    };
    let ok = soldier.is_ok() && !falls.is_empty() && falls.iter().all(Result::is_ok);
    let hers = if falls.is_empty() {
        "(bad) her exit clip never ended past the edge".to_owned()
    } else {
        falls.iter().map(said).collect::<Vec<_>>().join("; ")
    };
    format!(
        "roof-edge-check: {} the soldier: {}. Her: {hers}",
        if ok { "PASS" } else { "FAIL" },
        said(soldier)
    )
}

/// Runs the check, `draw` drawing a frame after each step.
pub fn run(
    game: &mut Game,
    install: &crate::Install,
    tick: f32,
    draw: &mut Draw<'_>,
) -> anyhow::Result<()> {
    let start = (game.scene.player.as_ref())
        .and_then(|p| p.driving)
        .and_then(|i| {
            let id = game.scene.vehicles[i].id?;
            let at = (game.scene.world.as_ref()?.physics).vehicle_transform(id)?;
            Some((i, at.w_axis.truncate()))
        });
    let Some((i, start)) = start else {
        eprintln!("roof-edge-check: FAIL she drives nothing");
        return Ok(());
    };
    let mut play = Play {
        hijacks: Hijacks::start(install, None),
        input: crate::Input::default(),
        draw,
        tick,
    };
    let waited = Instant::now();
    while play.hijacks.loading() && waited.elapsed() < Duration::from_secs(120) {
        play.hijacks.tick(game, &mut play.input, tick);
        game.step(Intent::default(), tick);
        (play.draw)(game)?;
    }
    let middle = start + Vec3::X * ASIDE;
    let Some(ground) = highest(game, middle) else {
        eprintln!("roof-edge-check: FAIL nothing under {middle:.0}");
        return Ok(());
    };
    let top = middle.with_y(ground + HIGH);
    if let Some(w) = game.scene.world.as_mut() {
        add_platform(&mut w.physics, top);
    }
    eprintln!("roof-edge-check: the platform's top is at {top:.1}, {HIGH:.0} m over what is there");
    game.step(Intent::default(), tick);
    let soldier = soldier_stays(game, play.draw, tick, top)?;
    eprintln!("roof-edge-check: the soldier: {soldier:?}");
    // Out of her vehicle's way.
    if let Some(w) = game.scene.world.as_mut() {
        (game.scene.people).unstand_scripted(&mut w.physics, GUID);
    }
    let mut falls = Vec::new();
    for yaw in [0.0, std::f32::consts::PI] {
        if let Some(p) = game.scene.player.as_mut() {
            p.driving = Some(i);
        }
        game.on_foot = true;
        falls.extend(she_falls(game, &mut play, i, top, yaw)?);
    }
    eprintln!("{}", verdict(&soldier, &falls));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Standing on the platform is no pass by itself: he must be able to
    // walk, alive, still sent and held before the ledge. What he was seen
    // doing is told.
    #[test]
    fn a_soldier_who_stands_there_for_another_reason_is_no_pass() {
        let good = Seen {
            walked: true,
            left: None,
            at: Vec3::NEG_Z * 3.0,
            how: "no way found".to_owned(),
            alive: true,
            sent: true,
            held: true,
        };
        let told = good.told().unwrap();
        assert!(told.contains("[0.0, 0.0, -3.0]") && told.contains("no way found"));
        let g = || good.clone();
        let left = Some((Vec3::new(0.0, 0.0, 5.1), 1.5, "gliding".to_owned()));
        for (bad, why) in [
            (
                Seen {
                    walked: false,
                    ..g()
                },
                "did not walk across",
            ),
            (
                Seen { left, ..g() },
                "left the platform at [0.0, 0.0, 5.1] m",
            ),
            (
                Seen {
                    alive: false,
                    ..g()
                },
                "died",
            ),
            (Seen { sent: false, ..g() }, "no longer wanted"),
            (Seen { held: false, ..g() }, "not for the ledge"),
        ] {
            let told = bad.told().unwrap_err();
            assert!(told.contains(why) && told.contains("he ended"), "{told}");
        }
        assert!(off_it(Vec3::X * 5.1) && off_it(Vec3::Y * -1.1) && !off_it(Vec3::X * 4.9));
    }

    // The last line passes only with both parts good, and says why not.
    #[test]
    fn the_last_line_says_where_he_ended_and_why() {
        let (ok, bad) = (Ok("kept".to_owned()), Err("no one came in".to_owned()));
        let line = verdict(&ok, &[Ok("she fell".to_owned())]);
        assert!(line.starts_with("roof-edge-check: PASS") && line.contains("kept"));
        let line = verdict(&bad, &[Ok("she fell".to_owned())]);
        assert!(line.starts_with("roof-edge-check: FAIL") && line.contains("(bad) no one came in"));
        for falls in [vec![], vec![Ok(String::new()), Err(String::new())]] {
            assert!(verdict(&ok, &falls).starts_with("roof-edge-check: FAIL"));
        }
    }

    // Put on the ground below her clip's end, let go elsewhere, or never
    // down: no pass.
    #[test]
    fn she_must_fall_from_where_her_clip_ended() {
        let end = Vec3::new(6.0, 8.0, 0.0);
        assert!(fell_from(end, end, Some(1.2)));
        assert!(!fell_from(end, end.with_y(0.0), Some(0.0)));
        assert!(!fell_from(end, end + Vec3::X, Some(1.2)));
        assert!(!fell_from(end, end, None));
    }
}
