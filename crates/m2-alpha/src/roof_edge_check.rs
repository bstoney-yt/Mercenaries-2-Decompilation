//! `--roof-edge-check` (it turns on `--drive`): what two people do at the
//! edge of a roof. A platform 10 m square is put 8 m over everything near
//! the vehicle she drives (the check's own, not drawn). A soldier stood on
//! it is first sent across it, to see that he walks at all, then to the
//! ground beside it, where no way leads: 10 s later he must still be on it,
//! alive, still sent there and held before a ledge. Then her vehicle is
//! stood with its side at the platform's edge, facing each way in turn, and
//! the use key gets her out by her door's exit clip. Where that clip ended
//! past the edge, she must be up there on the step it ends, and come down by
//! falling. Prints `roof-edge-check: PASS` or `FAIL`. Its numbers measure;
//! nothing in play uses them.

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

/// The height of the highest thing under a square of side 2 x [`HALF`]
/// about `at`, looked for from 60 m over it.
fn highest(game: &Game, at: Vec3) -> Option<f32> {
    let physics = &game.scene.world.as_ref()?.physics;
    let from = at.y + 60.0;
    (0..121)
        .filter_map(|i| {
            let p = Vec3::new((i % 11 - 5) as f32, 0.0, (i / 11 - 5) as f32);
            let p = (at + p * (HALF / 5.0)).with_y(from);
            physics
                .cast_ray(p, Vec3::NEG_Y, 200.0)
                .map(|(d, _)| from - d)
        })
        .reduce(f32::max)
}

/// What was seen of the soldier.
#[derive(Clone, Copy, Debug)]
struct Seen {
    /// He walked across the platform when sent there.
    walked: bool,
    /// His lowest over the platform's top, sent to the ground.
    lowest: f32,
    /// The furthest he then got from its middle, along either side.
    furthest: f32,
    /// At the end: in play and alive, still sent, held before a ledge.
    alive: bool,
    sent: bool,
    held: bool,
}

impl Seen {
    /// He can walk, still wants to go and is kept from it by the ledge: one
    /// standing there for any other reason is no pass.
    fn ok(self) -> bool {
        self.walked
            && self.lowest > -1.0
            && self.furthest < HALF
            && self.alive
            && self.sent
            && self.held
    }
}

/// The soldier's part: whether the ledge keeps him on the platform whose
/// top's middle is `top`.
pub(crate) fn soldier_stays(game: &mut Game, tick: f32, top: Vec3) -> bool {
    let mut waited = 0.0;
    loop {
        let model = (game.scene.world.as_ref()).and_then(|w| w.index.template_db.get(WHO)?.model);
        if (game.scene.people).bring_scripted(GUID, WHO, model, top + Vec3::Y * 0.1) {
            break;
        }
        if waited > 30.0 {
            eprintln!("roof-edge-check: no {WHO} came in to stand there");
            return false;
        }
        game.step(Intent::default(), tick);
        waited += tick;
    }
    for _ in 0..(1.0 / tick) as u32 {
        game.step(Intent::default(), tick);
    }
    let across = top - Vec3::Z * ACROSS;
    game.scene.people.walk(GUID, vec![across]);
    let mut walked = false;
    for _ in 0..(CROSS / tick) as u32 {
        game.step(Intent::default(), tick);
        let at = game.scene.people.place_of(GUID);
        walked = at.is_some_and(|a| a.distance(across) < THERE);
        if walked {
            break;
        }
    }
    let goal = top + Vec3::new(0.0, -HIGH, HALF + 15.0);
    game.scene.people.walk(GUID, vec![goal]);
    let (mut lowest, mut furthest) = (f32::INFINITY, 0.0f32);
    for _ in 0..(WALK / tick) as u32 {
        game.step(Intent::default(), tick);
        if let Some(at) = game.scene.people.place_of(GUID) {
            let off = at - top;
            lowest = lowest.min(off.y);
            furthest = furthest.max(off.x.abs()).max(off.z.abs());
        }
    }
    let people = &game.scene.people;
    let at = people.place_of(GUID);
    let seen = Seen {
        walked,
        lowest,
        furthest,
        alive: at.is_some(),
        sent: people.is_sent(GUID),
        held: people.held_before_ledge(GUID),
    };
    eprintln!(
        "roof-edge-check: the soldier sent to the ground is {:.1?} from the platform's middle after {WALK:.0} s: {seen:?}{}",
        at.map(|a| a - top),
        if seen.ok() { "" } else { " (bad)" }
    );
    seen.ok()
}

/// Whether she was let go where her clip ended (`end`), a step later at
/// `out`, and came down by falling, `fell` seconds on: from up there that
/// takes over half a second.
fn fell_from(end: Vec3, out: Vec3, fell: Option<f32>) -> bool {
    out.distance(end) < BY_CLIP && fell.is_some_and(|s| s > 0.5)
}

/// A step of play with the seats' and clips' own.
fn step(
    game: &mut Game,
    hijacks: &mut Hijacks,
    input: &mut crate::Input,
    intent: Intent,
    tick: f32,
) {
    hijacks.tick(game, input, tick);
    game.step(intent, tick);
    hijacks.seat(game, tick);
}

/// Her part: `None` when her clip ended on the platform, else whether she
/// fell from where it did.
fn she_falls(
    game: &mut Game,
    hijacks: &mut Hijacks,
    input: &mut crate::Input,
    tick: f32,
    top: Vec3,
    yaw: f32,
) -> Option<bool> {
    let i = game.scene.player.as_ref()?.driving?;
    let v = &game.scene.vehicles[i];
    let (id, (lo, hi)) = (v.id?, v.spec.hull);
    // Its side at the edge towards +x, whichever side that is.
    let side = if yaw == 0.0 { hi.x } else { -lo.x };
    let at = top + Vec3::new(HALF - INSIDE - side, 0.3 - lo.y.min(0.0), 0.0);
    if let Some(w) = game.scene.world.as_mut() {
        w.physics.place_vehicle(id, at, Quat::from_rotation_y(yaw));
    }
    for _ in 0..(1.5 / tick) as u32 {
        step(game, hijacks, input, Intent::default(), tick);
    }
    hijacks.exit_clip_end = None;
    let press = Intent {
        use_pressed: true,
        ..Intent::default()
    };
    step(game, hijacks, input, press, tick);
    let riding = |game: &Game| {
        let p = game.scene.player.as_ref();
        game.boarding.is_some() || p.is_none_or(|p| p.driving.is_some())
    };
    let mut took = 0.0;
    while riding(game) && took < OUT {
        step(game, hijacks, input, Intent::default(), tick);
        took += tick;
    }
    if riding(game) {
        eprintln!("roof-edge-check: she did not get out in {OUT:.0} s (bad)");
        return Some(false);
    }
    let out = game.scene.player.as_ref()?.character.position;
    let Some(end) = hijacks.exit_clip_end else {
        eprintln!(
            "roof-edge-check: she got out, but not where an exit clip ended, at {:.2} (bad)",
            out - top
        );
        return Some(false);
    };
    let mut fell = None;
    for k in 0..(FALL / tick) as u32 {
        step(game, hijacks, input, Intent::default(), tick);
        let p = game.scene.player.as_ref()?;
        if p.landed && p.character.grounded && p.character.position.y < top.y - 3.0 {
            fell = Some(k as f32 * tick);
            break;
        }
    }
    eprintln!(
        "roof-edge-check: her clip ended {:.2} from the platform's middle, she was {:.2}, down after {fell:.2?} s",
        end - top,
        out - top
    );
    (end.x - top.x >= HALF).then(|| fell_from(end, out, fell))
}

/// Puts the platform in, its top's middle at `top`.
pub(crate) fn add_platform(physics: &mut m2_engine::Physics, top: Vec3) {
    let shape = CollisionShape::cuboid(Vec3::new(HALF, THICK, HALF));
    physics.add_static(KEY, &shape, top - Vec3::Y * THICK, Quat::IDENTITY);
}

/// Runs the check.
pub fn run(game: &mut Game, install: &crate::Install, tick: f32) {
    let start = (game.scene.player.as_ref())
        .and_then(|p| p.driving)
        .and_then(|i| {
            let id = game.scene.vehicles[i].id?;
            let at = (game.scene.world.as_ref()?.physics).vehicle_transform(id)?;
            Some((i, at.w_axis.truncate()))
        });
    let Some((i, start)) = start else {
        eprintln!("roof-edge-check: FAIL she drives nothing");
        return;
    };
    let mut hijacks = Hijacks::start(install, None);
    let mut input = crate::Input::default();
    let waited = Instant::now();
    while hijacks.loading() && waited.elapsed() < Duration::from_secs(120) {
        hijacks.tick(game, &mut input, tick);
        game.step(Intent::default(), tick);
    }
    let middle = start + Vec3::X * ASIDE;
    let Some(ground) = highest(game, middle) else {
        eprintln!("roof-edge-check: FAIL nothing under {middle:.0}");
        return;
    };
    let top = middle.with_y(ground + HIGH);
    if let Some(w) = game.scene.world.as_mut() {
        add_platform(&mut w.physics, top);
    }
    eprintln!("roof-edge-check: the platform's top is at {top:.1}, {HIGH:.0} m over what is there");
    game.step(Intent::default(), tick);
    let stays = soldier_stays(game, tick, top);
    let mut falls = Vec::new();
    for yaw in [0.0, std::f32::consts::PI] {
        if let Some(p) = game.scene.player.as_mut() {
            p.driving = Some(i);
        }
        game.on_foot = true;
        falls.extend(she_falls(game, &mut hijacks, &mut input, tick, top, yaw));
    }
    if stays && !falls.is_empty() && falls.iter().all(|&f| f) {
        eprintln!("roof-edge-check: PASS");
    } else {
        eprintln!(
            "roof-edge-check: FAIL the ledge kept the soldier on the platform: {stays}; she fell, each time she came out past its edge: {falls:?}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Standing on the platform is no pass by itself: he must be able to
    // walk, alive, still sent and held before the ledge.
    #[test]
    fn a_soldier_who_stands_there_for_another_reason_is_no_pass() {
        let good = Seen {
            walked: true,
            lowest: 0.0,
            furthest: 3.0,
            alive: true,
            sent: true,
            held: true,
        };
        assert!(good.ok());
        for bad in [
            Seen {
                walked: false,
                ..good
            },
            Seen {
                lowest: -8.0,
                ..good
            },
            Seen {
                furthest: 12.0,
                ..good
            },
            Seen {
                alive: false,
                ..good
            },
            Seen {
                sent: false,
                ..good
            },
            Seen {
                held: false,
                ..good
            },
        ] {
            assert!(!bad.ok(), "{bad:?}");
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
