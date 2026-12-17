//! `--soldier-round-check`: a soldier and she fire each of several guns on
//! a flat field, headless, and how fast their rounds fly is measured.

use m2_engine::{CollisionShape, Install, Physics, StaticKey, Templates};
use m2_math::glam::{Quat, Vec3};

use crate::combat::{Arsenal, Combat, Field, Rifle};
use crate::npc::People;
use crate::player::Player;

/// The tick, seconds.
const DT: f32 = 1.0 / 60.0;
/// How far off the soldier stands, metres, and how often he fires.
const AWAY: f32 = 60.0;
const SHOTS: u32 = 100;
/// How far out rounds are measured, metres: a missed one's last step is
/// cut short at the world's edge, 4096 m off.
const FIELD: f32 = 1000.0;
/// How far a measured speed may be off the data's, as a part of it (the
/// check's own).
const GIVE: f32 = 0.01;

/// What came of firing one gun.
struct Fired {
    /// The rounds' measured speeds, m/s, least and most.
    speeds: (f32, f32),
    /// How many shots hit her, and the longest a round took to, seconds.
    hits: u32,
    longest: f32,
}

/// Measures a tick of every round in flight, hers or his.
fn measure(combat: &mut Combat, f: &mut Field<'_>, speeds: &mut (f32, f32)) {
    let before: Vec<Vec3> = combat.rounds_in_flight().map(|r| r.1).collect();
    combat.fly(f, DT);
    let after: Vec<Vec3> = combat.rounds_in_flight().map(|r| r.1).collect();
    if before.len() == after.len() {
        for (a, b) in before.iter().zip(&after) {
            if a.length() > FIELD {
                continue;
            }
            let v = a.distance(*b) / DT;
            *speeds = (speeds.0.min(v), speeds.1.max(v));
        }
    }
}

/// Fires each gun from a soldier [`AWAY`] metres off at her, standing
/// still, and from her own hands: his rounds fly at the round's
/// `Velocity`, hers at that times `HumanBoost` (0x82298208), and his
/// still find her.
pub fn run(install: &Install) -> anyhow::Result<bool> {
    use anyhow::Context;
    let mut source = install.open_world()?;
    let (templates, _) = Templates::read(&mut source, &Default::default());
    let half = 2000.0;
    let ground = CollisionShape::mesh(
        &[
            Vec3::new(-half, 0.0, -half),
            Vec3::new(half, 0.0, -half),
            Vec3::new(half, 0.0, half),
            Vec3::new(-half, 0.0, half),
        ],
        &[[0, 1, 2], [0, 2, 3]],
    )
    .context("the ground")?;
    let mut physics = Physics::new();
    physics.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
    physics.step(DT);
    let mut player = Player::new(0.0, 0.0, 0.0, None);
    for _ in 0..30 {
        player.update(&physics, Default::default(), DT);
    }
    let arsenal = Arsenal::default();
    let mut vehicles = Vec::new();
    let mut ok = true;
    for name in [
        "Assault Rifle",
        "Carbine",
        "Light MG",
        "SMG",
        "Sniper Rifle",
    ] {
        let Some(spec) = templates.arms.named(name) else {
            println!("soldier-round-check: FAIL no gun named {name}");
            ok = false;
            continue;
        };
        let gun = templates
            .guns
            .get(&spec.template)
            .copied()
            .unwrap_or_else(|| m2_engine::tuning::HandGun::from_spec(spec));
        let mut his = Fired {
            speeds: (f32::MAX, 0.0),
            hits: 0,
            longest: 0.0,
        };
        let mut combat = Combat::default();
        for _ in 0..SHOTS {
            let mut people = People::default();
            combat.hp = 100.0;
            combat.soldier_shoots_her(
                &mut physics,
                &mut player,
                &mut people,
                (&arsenal, &mut vehicles),
                Some(gun),
                AWAY,
            );
            for step in 1..=180u8 {
                let mut f = Field {
                    physics: &mut physics,
                    player: &mut player,
                    people: &mut people,
                    vehicles: &mut vehicles,
                    arsenal: &arsenal,
                    explosives: &mut [],
                };
                measure(&mut combat, &mut f, &mut his.speeds);
                if combat.hp < 100.0 {
                    his.hits += 1;
                    his.longest = his.longest.max(f32::from(step) * DT);
                    break;
                }
                if combat.rounds_in_flight().next().is_none() {
                    break;
                }
            }
        }
        // Rounds that went past her are still on their way: hers is alone.
        let mut combat = Combat::default();
        let mut hers = (f32::MAX, 0.0);
        let mut people = People::default();
        let mut f = Field {
            physics: &mut physics,
            player: &mut player,
            people: &mut people,
            vehicles: &mut vehicles,
            arsenal: &arsenal,
            explosives: &mut [],
        };
        combat.her_shot(&mut f, Rifle::from_spec(spec));
        measure(&mut combat, &mut f, &mut hers);
        let (v, boost) = (spec.ammo.velocity, spec.ammo.human_boost);
        let is = |(lo, hi): (f32, f32), want: f32| {
            lo >= want * (1.0 - GIVE) && hi <= want * (1.0 + GIVE) && hi > 0.0
        };
        let good = is(his.speeds, v) && is(hers, v * boost) && boost > 1.0 && his.hits > 0;
        ok &= good;
        println!(
            "soldier-round-check: {} {name}: Velocity {v}, HumanBoost {boost}; a soldier's round {:.1} to {:.1} m/s, {} of {SHOTS} hit her {AWAY} m off, in {:.2} s at most; hers {:.1} m/s",
            if good { "PASS" } else { "FAIL" },
            his.speeds.0,
            his.speeds.1,
            his.hits,
            his.longest,
            hers.1,
        );
    }
    println!(
        "soldier-round-check: RESULT {}",
        if ok { "PASS" } else { "FAIL" }
    );
    Ok(ok)
}
