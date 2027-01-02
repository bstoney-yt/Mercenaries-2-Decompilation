//! `--air-swim-check` (it turns on `--drive` for its loading; give it
//! `--spawn -657,125`): deep water must take her out of the air, as on the
//! 360 (0x82171270). First she is put out of a vehicle in mid water
//! ([`crate::player::Player::launch`]) going down at 20 m/s, then she runs
//! off the side of the pier she stands on and jumps where its deck ends.
//!
//! Each part begins with her stood on the pier's deck with nothing of the
//! part before left ([`stand`]), and is judged only once she is found dry
//! there by the game's own rule ([`swim::enters_water`]). Each time the
//! swim must begin while she is in the air
//! ([`crate::player::Player::airborne`]; off an edge without a jump she
//! swam before too), she must go no more than [`SINKS`] under, lose no
//! health and come up. A line each, then `air-swim-check: PASS` or `FAIL`
//! with what was measured. Its numbers measure; nothing in play uses them.

use m2_engine::on_foot::swim;
use m2_math::glam::{Vec2, Vec3};

use crate::game::Game;
use crate::player::Intent;

/// How deep the water must be for the first part, and how far under its
/// surface she is put, metres.
const DEPTH: f32 = 25.0;
const UNDER: f32 = 4.0;
/// How fast she goes down as she is put out, m/s.
const DOWN: f32 = 20.0;
/// The furthest she may go down after she is put out, or under the surface
/// after her jump, metres.
const SINKS: f32 = 4.0;
/// The most health a part may cost her.
const COSTS: f32 = 0.1;
/// How far from the surface she may float at the end, metres.
const AFLOAT: f32 = 1.0;
/// The longest to wait for her to stand on the deck, how long she then
/// stands still, and the longest to wait for the water, seconds.
const LAND: f32 = 30.0;
const SETTLE: f32 = 1.0;
const OUT: f32 = 1.0;
const JUMP: f32 = 8.0;
/// She jumps when the ground this far ahead is this much lower, metres.
const AHEAD: f32 = 2.0;
const DROP: f32 = 3.0;
/// How long she is then watched, seconds.
const WATCH: f32 = 5.0;
/// Where each part starts: the middle of a pier's deck; and the way to its
/// open side, 14 m off, with no rail. From the 360's data, 2027-01-01: the
/// deck at -18.6, the sea at -36.0, its bed at -71.
const START: Vec3 = Vec3::new(-657.0, -18.6, 125.0);
const WAY: Vec3 = Vec3::NEG_X;
/// How near [`START`]'s height she must stand, how far the deck's end is
/// looked for, and the water wanted past it: how far past, and how deep,
/// metres.
const NEAR: f32 = 1.0;
const REACH: f32 = 25.0;
const PAST: f32 = 4.0;
const DEEP: f32 = 10.0;

/// On foot on the deck with her whole health, and nothing left of what she
/// was doing. The first version only dropped her at its spot: the swim the
/// first part ends in was still on as she landed, since she does nothing
/// until she has, and the second part took it for water there.
fn clean(game: &mut Game) {
    if let Some(p) = game.scene.player.as_mut() {
        p.driving = None;
        p.chase_target = None;
        p.afresh_at(START);
    }
    game.ride = None;
    game.on_foot = true;
    game.combat.hp = game.combat.max_hp;
}

/// The height of what is under (`x`, `z`), from `top` down.
fn floor(game: &Game, x: f32, top: f32, z: f32) -> Option<f32> {
    let physics = &game.scene.world.as_ref()?.physics;
    physics
        .cast_ray(Vec3::new(x, top, z), Vec3::NEG_Y, 1200.0)
        .map(|(d, _)| top - d)
}

/// Where she is, whether she swims and the water over her.
fn state(game: &Game) -> Result<(Vec3, bool, Option<f32>), String> {
    let p = game.scene.player.as_ref().ok_or("no player")?;
    let at = p.character.position;
    let physics = &game.scene.world.as_ref().ok_or("no island")?.physics;
    Ok((at, p.swimming(), physics.water_at(at.x, at.z)))
}

/// Stands her on the deck, and how dry she is there; or why she is not fit
/// to begin.
fn stand(game: &mut Game, tick: f32) -> Result<String, String> {
    clean(game);
    let (mut t, mut still) = (0.0, 0.0);
    while still < SETTLE {
        let (at, _, _) = state(game)?;
        let p = game.scene.player.as_ref().ok_or("no player")?;
        let up = p.landed && !p.down;
        let on_deck = (at.y - START.y).abs() < NEAR;
        if t > LAND {
            return Err(format!(
                "not begun: after {LAND:.0} s she is at {at:.1} (landed {}, down {}), not on the deck at {START:.1}",
                p.landed, p.down
            ));
        }
        // Landed under a deck still to come: again.
        if up && !on_deck {
            clean(game);
        }
        still = if up && on_deck { still + tick } else { 0.0 };
        game.step(Intent::default(), tick);
        t += tick;
    }
    game.combat.hp = game.combat.max_hp;
    let (at, swims, water) = state(game)?;
    let p = game.scene.player.as_ref().ok_or("no player")?;
    let physics = &game.scene.world.as_ref().ok_or("no island")?.physics;
    let wet = water.is_some_and(|w| swim::enters_water(at.y, p.character.height, w));
    let over = water.map_or("no water there".to_owned(), |w| {
        format!("the water {w:.1}, {:.1} m under her feet", at.y - w)
    });
    if wet || swims || p.leaping() {
        return Err(format!(
            "not begun: at {at:.1} she is not stood dry: water deep enough to swim {wet}, swims {swims}, in a jump {}; {over} ({})",
            p.leaping(),
            physics.water_reason(at.x, at.z)
        ));
    }
    Ok(format!("from dry ground at {at:.1}, {over}"))
}

/// What one part saw: whether she was in the air as the swim began, the
/// lowest she was, the health she lost, and how far under the surface she
/// swims at the end (`None`: she doesn't).
#[derive(Clone, Copy)]
struct Seen {
    from_air: bool,
    lowest: f32,
    lost: f32,
    under: Option<f32>,
}

/// What speaks against deep water having taken her from the air, each with
/// what was measured; `deepest`: the lowest she may be. Empty: it did.
fn faults(seen: Seen, deepest: f32) -> Vec<String> {
    let mut out = Vec::new();
    if !seen.from_air {
        out.push("the swim did not begin in the air".to_owned());
    }
    if seen.lowest < deepest {
        out.push(format!(
            "she went down to {:.1}, past {deepest:.1}",
            seen.lowest
        ));
    }
    if seen.lost > COSTS {
        out.push(format!("she lost {:.1} health", seen.lost));
    }
    match seen.under {
        None => out.push("she does not swim at the end".to_owned()),
        Some(u) if u.abs() >= AFLOAT => {
            out.push(format!("she ends {u:.1} m under the surface"));
        }
        Some(_) => {}
    }
    out
}

/// Whether the ground [`AHEAD`] of her, the way she looks, is more than
/// [`DROP`] lower, or there is none.
fn at_an_edge(game: &Game) -> bool {
    let (Some(p), Some(w)) = (&game.scene.player, &game.scene.world) else {
        return false;
    };
    let (x, z) = p.yaw.sin_cos();
    let from = p.character.position + Vec3::new(x, 0.0, z) * AHEAD + Vec3::Y;
    w.physics.cast_ray(from, Vec3::NEG_Y, DROP + 1.0).is_none()
}

/// Steps her, `go` from the start until she swims (at most `wait` seconds),
/// jumping at an edge if `jumps`, then [`WATCH`] more. How it went, or
/// what went wrong and how; `deepest`: the lowest she may be.
fn watch(
    game: &mut Game,
    (go, jumps, wait): (Intent, bool, f32),
    deepest: f32,
    tick: f32,
) -> Result<String, String> {
    let whole = game.combat.hp;
    let (mut lowest, mut least) = (f32::INFINITY, whole);
    let (mut swam, mut from_air, mut t) = (None, false, 0.0);
    let mut jumped = None;
    while t < swam.unwrap_or(wait) + WATCH {
        let airborne = game.scene.player.as_ref().is_some_and(|p| p.airborne());
        let mut intent = Intent::default();
        if swam.is_none() {
            intent = go;
            intent.jump = jumps && !airborne && at_an_edge(game);
            if intent.jump && jumped.is_none() {
                jumped = Some(state(game)?.0);
            }
        }
        game.step(intent, tick);
        t += tick;
        let (at, swims, _) = state(game)?;
        lowest = lowest.min(at.y);
        least = least.min(game.combat.hp);
        if swims && swam.is_none() {
            swam = Some(t);
            from_air = airborne;
        }
    }
    let (at, swims, water) = state(game)?;
    let jump = match jumped {
        Some(from) => format!("jumps at {from:.1}, "),
        None if jumps => "met no edge to jump from, ".to_owned(),
        None => String::new(),
    };
    let swim = match swam {
        Some(s) if from_air => format!("swims after {s:.2} s, out of the air"),
        Some(s) => format!("swims after {s:.2} s, not out of the air"),
        None => "never swims".to_owned(),
    };
    let told = format!(
        "{jump}{swim}, lowest {lowest:.1} (allowed {deepest:.1}), health {whole:.0} -> {least:.1}, at {at:.1} at the end"
    );
    let seen = Seen {
        from_air,
        lowest,
        lost: whole - least,
        under: water.filter(|_| swims).map(|w| w - at.y),
    };
    let faults = faults(seen, deepest);
    if faults.is_empty() {
        Ok(told)
    } else {
        Err(format!("{} ({told})", faults.join(", ")))
    }
}

fn put_out(game: &mut Game, tick: f32) -> Result<String, String> {
    let dry = stand(game, tick)?;
    let physics = &game.scene.world.as_ref().ok_or("no island")?.physics;
    let at = crate::game::deep_spot(
        START,
        |x, z| floor(game, x, 600.0, z),
        |x, z| physics.water_at(x, z),
        DEPTH,
    )
    .ok_or(format!("no water {DEPTH} m deep near {START:.0}"))?
        - Vec3::Y * UNDER;
    let p = game.scene.player.as_mut().ok_or("no player")?;
    p.launch(at, Vec3::new(0.0, -DOWN, 0.0));
    let went = (Intent::default(), false, OUT);
    let told = watch(game, went, at.y - SINKS, tick);
    let said = |t| format!("{dry}, put out at {at:.1}: {t}");
    told.map(said).map_err(said)
}

/// The sea where a jump off the deck's end lands her, after finding the
/// end and that the water past it is deep.
fn sea_past_the_end(game: &Game) -> Result<(f32, String), String> {
    let physics = &game.scene.world.as_ref().ok_or("no island")?.physics;
    let top = START.y + NEAR;
    let lower = |d: &f32| {
        let at = START + WAY * *d;
        floor(game, at.x, top, at.z).is_none_or(|y| y < START.y - DROP)
    };
    let end = (0..)
        .map(|k| k as f32 * 0.5)
        .take_while(|&d| d <= REACH)
        .find(lower)
        .ok_or(format!("the deck has no end within {REACH:.0} m"))?;
    let at = START + WAY * (end + PAST);
    let bed = floor(game, at.x, top, at.z);
    let water = physics.water_at(at.x, at.z);
    let sea = water.filter(|&w| bed.is_none_or(|b| w - b > DEEP));
    sea.map(|w| {
        let bed = bed.map_or("none".to_owned(), |b| format!("{b:.1}"));
        (
            w,
            format!("the deck ends {end:.1} m on, sea {w:.1}, bed {bed}"),
        )
    })
    .ok_or(format!(
        "not {DEEP:.0} m of water past the deck's end at {at:.1}: water {water:.1?}, bed {bed:.1?}"
    ))
}

fn jump_in(game: &mut Game, tick: f32) -> Result<String, String> {
    let dry = stand(game, tick)?;
    let (water, sea) = sea_past_the_end(game)?;
    let p = game.scene.player.as_mut().ok_or("no player")?;
    p.yaw = WAY.x.atan2(WAY.z);
    let run = Intent {
        movement: Vec2::Y,
        sprint: true,
        ..Intent::default()
    };
    let told = watch(game, (run, true, JUMP), water - SINKS, tick);
    let said = |t| format!("{dry}, {sea}: {t}");
    told.map(said).map_err(said)
}

/// Both parts, each with how it went or what went wrong.
fn parts(game: &mut Game, tick: f32) -> [(&'static str, Result<String, String>); 2] {
    [
        ("put out in mid water", put_out(game, tick)),
        ("a jump off the pier", jump_in(game, tick)),
    ]
}

/// The last line: `PASS` or `FAIL`, with what was measured.
fn verdict(parts: &[(&str, Result<String, String>)]) -> String {
    let said = |bad: bool| {
        let of = parts.iter().filter(|(_, r)| r.is_err() == bad);
        let all: Vec<String> = of
            .map(|(what, Ok(told) | Err(told))| format!("{what}: {told}"))
            .collect();
        all.join("; ")
    };
    match parts.iter().filter(|(_, r)| r.is_err()).count() {
        0 => format!("PASS {}", said(false)),
        n => format!("FAIL {n} of {} parts: {}", parts.len(), said(true)),
    }
}

pub fn run(game: &mut Game, tick: f32) {
    let parts = parts(game, tick);
    for (what, how) in &parts {
        let (word, told) = match how {
            Ok(told) => ("good", told),
            Err(told) => ("bad", told),
        };
        eprintln!("air-swim-check: {what}: {word}: {told}");
    }
    eprintln!("air-swim-check: {}", verdict(&parts));
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_engine::{CollisionShape, StaticKey};
    use m2_math::glam::Quat;

    const TICK: f32 = 1.0 / 60.0;
    const SEA: f32 = -36.0;
    /// The first version's spot, a ledge on the pier's side under its deck.
    const LEDGE: Vec3 = Vec3::new(-671.0, -20.6, 153.0);

    /// A made up pier over the sea, as wide, high and deep as the one in
    /// the game, with the ledge the first version stood her on.
    fn pier() -> Game {
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        let mut world = m2_engine::World::by_hand(Default::default()).unwrap();
        let mut slab = |key, low: Vec3, high: Vec3| {
            let shape = CollisionShape::cuboid((high - low) * 0.5);
            let middle = (low + high) * 0.5;
            (world.physics).add_static(StaticKey::Cell(key), &shape, middle, Quat::IDENTITY);
        };
        slab(
            1,
            Vec3::new(-1000.0, -73.0, -200.0),
            Vec3::new(-300.0, -72.0, 500.0),
        );
        slab(
            2,
            Vec3::new(-670.8, -28.0, 81.0),
            Vec3::new(-644.4, -18.6, 177.0),
        );
        slab(
            3,
            Vec3::new(-671.6, -23.5, 150.0),
            Vec3::new(-670.8, -22.55, 156.0),
        );
        world.physics.set_water(SEA);
        world.physics.step(TICK);
        game.scene.world = Some(world);
        let body = (crate::npc::tests::empty_model(), crate::npc::empty_rig());
        let p = crate::player::Player::new(START.x, START.z, 0.0, Some(body));
        game.scene.player = Some(p);
        game.on_foot = true;
        game
    }

    /// What went wrong in the game on 2026-12-31, with the fix and without:
    /// dropped on dry ground out of the first part's swim, she still swims
    /// as she lands, 13 m over the sea. [`stand`] leaves nothing of it.
    #[test]
    fn a_swim_left_over_from_the_first_part_is_not_water_at_the_second() {
        let mut game = pier();
        let p = game.scene.player.as_mut().unwrap();
        p.landed = true;
        p.swim_at(LEDGE.with_y(SEA));
        p.drop_at(LEDGE);
        for _ in 0..60 * 20 {
            if game.scene.player.as_ref().unwrap().landed {
                break;
            }
            game.step(Intent::default(), TICK);
        }
        let (at, swims, water) = state(&game).unwrap();
        assert!((at.y - -22.5).abs() < 0.1, "{at}");
        assert_eq!((swims, water), (true, Some(SEA)));

        let p = game.scene.player.as_mut().unwrap();
        p.swim_at(LEDGE.with_y(SEA));
        clean(&mut game);
        assert!(!game.scene.player.as_ref().unwrap().swimming());
        let p = game.scene.player.as_mut().unwrap();
        p.swim_at(LEDGE.with_y(SEA));
        let told = stand(&mut game, TICK).unwrap();
        let p = game.scene.player.as_ref().unwrap();
        assert!(!p.swimming() && !p.leaping() && p.character.grounded);
        assert!(p.character.height > 1.0, "{}", p.character.height);
        assert!(told.contains("17.4 m under her feet"), "{told}");
    }

    /// Where the sea covers the deck the check does not begin, and says so.
    #[test]
    fn a_start_in_the_water_is_told_with_its_level() {
        let mut game = pier();
        (game.scene.world.as_mut().unwrap().physics).set_water(START.y + 3.0);
        let told = stand(&mut game, TICK).unwrap_err();
        assert!(told.contains("not begun"), "{told}");
        let told = verdict(&parts(&mut game, TICK));
        assert!(told.starts_with("FAIL 2 of 2 parts: "), "{told}");
    }

    /// Each fault alone is told with what was measured, a swim that does
    /// not begin in the air (run off the edge with no jump she swims
    /// without the fix too) among them.
    #[test]
    fn each_fault_is_told_with_what_was_measured() {
        let well = Seen {
            from_air: true,
            lowest: -37.0,
            lost: 0.0,
            under: Some(0.0),
        };
        assert!(faults(well, -40.0).is_empty());
        let (from_air, lowest, lost) = (false, -41.0, 50.0);
        for (bad, word) in [
            (Seen { from_air, ..well }, "not begin in the air"),
            (Seen { lowest, ..well }, "down to -41.0, past -40.0"),
            (Seen { lost, ..well }, "lost 50.0 health"),
            (
                Seen {
                    under: None,
                    ..well
                },
                "does not swim",
            ),
            (
                Seen {
                    under: Some(2.0),
                    ..well
                },
                "ends 2.0 m under",
            ),
        ] {
            let told = faults(bad, -40.0);
            assert!(told.len() == 1 && told[0].contains(word), "{told:?}");
        }
    }

    /// The whole check. Without the fix it fails in both parts: she sinks
    /// to the bed, 36 m down, and loses her health there.
    #[test]
    fn the_whole_check_passes_on_a_made_up_pier() {
        let mut game = pier();
        let told = verdict(&parts(&mut game, TICK));
        assert!(told.starts_with("PASS "), "{told}");
        assert_eq!(told.matches("from dry ground").count(), 2, "{told}");
        assert_eq!(told.matches("out of the air").count(), 2, "{told}");
    }
}
