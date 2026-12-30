//! `--mounted-gun-check`: the three mounted guns of the PMC's wager
//! (PmcCon031), by name and with the game's own data: each gun's model is
//! drawn on its mount, the game's own HUD shows its reticle where it aims
//! while she mans it, and her carbine's once she is off it. Each is then
//! fired till it is empty with the trigger held, its rounds and its rate
//! against its record's. No window: the draws are recorded, not looked at. Its numbers measure; nothing in play
//! uses them.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use m2_assets::model::MODEL_TYPE;
use m2_engine::weapons::WeaponSpec;
use m2_engine::{CpuModel, GpuModel, Install, Templates};
use m2_math::glam::{Mat4, Quat, Vec3};
use m2_render::{DrawQueue, RecordingBackend, RenderBackend, View};

use crate::combat::{Combat, Manned, Rifle};
use crate::game::Game;
use crate::gamehud::{GameHud, HudState};
use crate::hero::Hero;

/// The weapons of the three guns, and what she carries.
const GUNS: [&str; 3] = [
    "Mounted Heavy MG (VZ)",
    "Mounted Recoiless Rifle",
    "Mounted Grenade Launcher",
];
const CARRIED: &str = "Carbine";
const DT: f64 = 1.0 / 30.0;
/// The longest the HUD's scripts are waited for, frames; how long they
/// settle; and the longest a reticle is, once told.
const LOAD: u32 = 600;
const SETTLE: u32 = 30;
const SHOW: u32 = 60;
/// The longest a mount's model is waited for.
const MODEL_WAIT: Duration = Duration::from_secs(60);
/// The first mount's key among the props, clear of the layers' entities.
const KEY: u32 = 0xe000_0000;
/// A draw this near a mount's place, metres, is of the mount or its gun.
const NEAR: f32 = 5.0;
/// How far beside her view the gun faces, and how far it turns either way,
/// radians: it cannot point where she looks.
const ASIDE: f32 = 0.5;
const TURN: f32 = 0.1;
/// How far off the gun's line the reticle may be, radians.
const OFF: f32 = 0.02;
/// How far off its record a gun's rate may be: the last round's frame.
const RATE_OFF: f32 = 0.02;
/// The longest a gun is fired for, seconds of play.
const FIRE_FOR: f32 = 120.0;
const FOV: f32 = 60.0;
const SIZE: [f32; 2] = [1280.0, 720.0];

/// A mount standing in the scene with the gun it links.
pub(crate) struct Mounted {
    pub entity: u32,
    pub template: u32,
    pub at: Vec3,
    pub weapon: WeaponSpec,
    pub hardpoint: u32,
}

/// Runs the check; whether it passed.
pub fn run(install: &Install) -> anyhow::Result<bool> {
    let ok = check(install)?;
    println!("mounted-gun-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(ok)
}

fn check(install: &Install) -> anyhow::Result<bool> {
    let mut source = install.open_world()?;
    let models: HashSet<u32> = {
        let index = source.archive().index();
        let all = index.assets().iter();
        all.filter(|a| index.type_hash(a) == MODEL_TYPE)
            .map(|a| a.name_hash)
            .collect()
    };
    let (templates, _) = Templates::read(&mut source, &models);
    let mut found = Vec::new();
    for name in GUNS {
        // The lowest template of an emplaced gun that links it.
        let gun = (templates.arms.armaments.iter())
            .filter(|(t, _)| templates.emplaced(**t))
            .filter_map(|(&t, a)| {
                let model = templates.infos.get(&t)?.model?;
                a.mounts.iter().find_map(|m| {
                    let w = templates.arms.weapons.get(&m.weapon)?;
                    (w.name == name).then(|| (t, model, w.clone(), m.hardpoint))
                })
            })
            .min_by_key(|g| g.0);
        let Some(gun) = gun else {
            println!("mounted-gun-check: no emplaced gun links {name}");
            return Ok(false);
        };
        found.push(gun);
    }
    let Some(carried) = templates.arms.named(CARRIED).cloned() else {
        println!("mounted-gun-check: no gun named {CARRIED}");
        return Ok(false);
    };
    let names = templates.names.clone();
    let index = m2_engine::world::WorldIndex {
        template_db: templates,
        ..Default::default()
    };
    let mut backend = RecordingBackend::new();
    let mut scene = crate::scene::Scene::new(&mut backend)?;
    scene.world = Some(m2_engine::World::by_hand(index)?);
    let mut game = game(scene, &carried);

    let mut guns = Vec::new();
    for (k, (template, model, weapon, hardpoint)) in found.into_iter().enumerate() {
        let at = Vec3::new(100.0 * k as f32, 50.0, 0.0);
        let entity = KEY + k as u32;
        let place = m2_engine::world::ObjectPlacement {
            entity,
            model,
            position: at,
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
            template,
        };
        let scene = &mut game.scene;
        scene.props.adopt(install, entity, &place);
        let until = Instant::now() + MODEL_WAIT;
        while !scene.props.get(entity).is_some_and(|p| p.1) {
            if Instant::now() > until {
                println!("mounted-gun-check: {}: its mount never came", weapon.name);
                return Ok(false);
            }
            if let Some(w) = &mut scene.world {
                scene.props.update(
                    &mut backend,
                    &mut scene.materials,
                    &mut source,
                    &mut w.physics,
                    at,
                    1000.0,
                )?;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        // The gun's own model, as the arsenal holds it in play.
        if let Some(hash) = weapon.model {
            let data = source.model(hash)?;
            let cpu = CpuModel::build(hash, &data.parse()?, 0);
            let gpu = GpuModel::upload(&mut backend, &mut scene.materials, &cpu)?;
            scene.arsenal.add_model(hash, gpu, (Vec3::ZERO, None), None);
        }
        println!(
            "mounted-gun-check: {} on {}",
            weapon.name,
            names.get(&template).map_or("?", String::as_str)
        );
        guns.push(Mounted {
            entity,
            template,
            at,
            weapon,
            hardpoint,
        });
    }

    let mut hud = GameHud::start(install, Hero::Chris, 100.0);
    let ctx = egui::Context::default();
    let mut step = |state: HudState| {
        hud.update_and_wait(&ctx, state, Duration::from_secs(5));
        (hud.ready(), hud.pictures_drawn())
    };
    let state = hud_state(&mut game);
    if !(0..LOAD).any(|_| step(state.clone()).0) {
        println!("mounted-gun-check: the HUD's scripts never came");
        return Ok(false);
    }
    for _ in 0..SETTLE {
        step(state.clone());
    }
    let shown = judge(&mut game, &mut backend, &guns, &mut |state, want| {
        (0..SHOW).any(|_| step(state.clone()).1.contains(&want))
    })?;
    let mut fired = true;
    for g in &guns {
        fired &= empties(&mut game, &g.weapon);
    }
    Ok(shown && fired)
}

/// She holds the trigger of a mounted `weapon` till it fires no more, at 30
/// frames a second: whether it fires its record's clip at its record's rate.
fn empties(game: &mut Game, weapon: &WeaponSpec) -> bool {
    let mut m = manned(1, weapon.clone(), 0);
    m.pivot = Vec3::Y * 3.0;
    let full = m.rounds;
    game.combat.manned = Some(m);
    let scene = &mut game.scene;
    let (Some(world), Some(player)) = (&mut scene.world, &mut scene.player) else {
        return false;
    };
    let held = crate::combat::Trigger {
        fire: true,
        ..Default::default()
    };
    let dt = DT as f32;
    let (mut time, mut shots, mut span) = (0.0, 0, None::<(f32, f32)>);
    while time < FIRE_FOR && shots < full {
        let mut field = crate::combat::Field {
            physics: &mut world.physics,
            player,
            people: &mut scene.people,
            vehicles: &mut scene.vehicles,
            arsenal: &scene.arsenal,
            explosives: &mut [],
        };
        game.combat.step(&mut field, held, dt);
        let gone = full - game.combat.manned.as_ref().map_or(0, |m| m.rounds);
        if gone > shots {
            shots = gone;
            span = Some((span.map_or(time, |s| s.0), time));
        }
        time += dt;
    }
    game.combat.manned = None;
    let took = span.map_or(0.0, |(from, to)| to - from);
    let rate = 60.0 * shots.saturating_sub(1) as f32 / took.max(dt);
    let good = shots == weapon.clip && (rate / weapon.rate_of_fire - 1.0).abs() < RATE_OFF;
    println!(
        "mounted-gun-check: {}: {shots} rounds of a clip of {} in {took:.1} s, {rate:.0} a minute, its record {:.0}: {}",
        weapon.name,
        weapon.clip,
        weapon.rate_of_fire,
        if good { "good" } else { "bad" },
    );
    good
}

/// She stands with `carried` in her hands, as in PmcCon031.
pub(crate) fn game(mut scene: crate::scene::Scene, carried: &WeaponSpec) -> Game {
    let mut player = crate::player::Player::new(0.0, 0.0, 0.0, None);
    player.landed = true;
    scene.player = Some(player);
    let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
    let mut game = Game::new(scene, camera);
    game.on_foot = true;
    game.combat.take_own_rifle(Rifle::from_spec(carried));
    game
}

/// Whether each of `guns` is drawn on its mount, and `shows` its own
/// reticle while she mans it and hers after: `shows` hands the HUD a state
/// and says whether the reticle with that picture came up. The scripts turn
/// her aim mode off first, as PmcCon031's do for the whole contract.
pub(crate) fn judge(
    game: &mut Game,
    backend: &mut RecordingBackend,
    guns: &[Mounted],
    shows: &mut dyn FnMut(&HudState, u32) -> bool,
) -> anyhow::Result<bool> {
    crate::mission::run_script(game, "Player.SetAimMode(Player.GetLocalPlayer(), false)")?;
    let Some(hers) = game.combat.rifle.ui.map(|u| u.reticle) else {
        println!("mounted-gun-check: her {CARRIED} has no reticle of its own");
        return Ok(false);
    };
    let mut ok = !guns.is_empty();
    for g in guns {
        let drawn = gun_drawn(game, backend, g)?;
        let own = g.weapon.ui.map(|u| u.reticle);

        let looks = (game.scene.player.as_ref()).map_or(Vec3::Z, |p| Combat::aim_ray(p).1);
        let mut m = manned(g.template, g.weapon.clone(), g.hardpoint);
        m.entity = g.entity;
        // Away from the mount's own collision.
        m.pivot = Vec3::Y * 3.0;
        m.facing = looks.x.atan2(looks.z) + ASIDE;
        m.yaw = (-TURN, TURN);
        let (pivot, line) = (m.pivot, m.clamp(looks));
        game.combat.manned = Some(m);
        let aimed = (crate::hud_info(game, None, FOV, SIZE[0] / SIZE[1]).crosshair)
            .is_some_and(|at| (at - pivot).angle_between(line) < OFF);
        let state = hud_state(game);
        // Told where it is on the screen, as for any seat's weapon.
        let told = crate::gamehud::reticle_values(&state);
        let placed =
            state.reticle.is_some() && state.reticle == told[1].zip(told[2]).map(Into::into);
        let shown = own.is_some_and(|r| shows(&state, r));

        game.combat.manned = None;
        let state = hud_state(game);
        let back = state.reticle.is_some() && shows(&state, hers);

        let good = drawn && aimed && placed && shown && back;
        ok &= good;
        println!(
            "mounted-gun-check: {}: gun drawn on its mount {drawn}; manned: reticle {:08x} shown {shown}, on the gun's line {aimed}, told its place {placed}; left: {CARRIED}'s {hers:08x} shown {back}: {}",
            g.weapon.name,
            own.unwrap_or(0),
            if good { "good" } else { "bad" },
        );
    }
    Ok(ok)
}

/// What the HUD is told now, its reticle placed as [`crate::ui`] places it.
fn hud_state(game: &mut Game) -> HudState {
    let info = crate::hud_info(game, None, FOV, SIZE[0] / SIZE[1]);
    let mut state = HudState::of(game);
    state.size = SIZE;
    state.dt = DT;
    state.reticle = crate::ui::reticle(&info);
    state
}

/// Whether the scene draws `g`'s gun at its mount with nobody at it: more
/// is drawn there with the gun's model than without.
fn gun_drawn(game: &mut Game, backend: &mut RecordingBackend, g: &Mounted) -> anyhow::Result<bool> {
    let eye = g.at + Vec3::new(0.0, 1.0, 10.0);
    let view = View {
        view: Mat4::look_at_rh(eye, g.at + Vec3::Y, Vec3::Y),
        projection: Mat4::perspective_rh(1.0, 1.0, 0.1, 1000.0),
        near: 0.1,
        far: 1000.0,
        ..View::default()
    };
    let mut draws = |scene: &mut crate::scene::Scene| -> anyhow::Result<usize> {
        let mut queue = DrawQueue::new();
        backend.take_commands();
        backend.begin_frame(&view)?;
        scene.draw(backend, &mut queue, &view, &Combat::default())?;
        queue.flush(&view, backend)?;
        backend.end_frame()?;
        let near = |d: &Mat4| d.w_axis.truncate().distance(g.at) < NEAR;
        Ok(backend.draws().filter(|d| near(&d.world)).count())
    };
    let Some(hash) = g.weapon.model else {
        return Ok(false);
    };
    let with = draws(&mut game.scene)?;
    let Some(model) = game.scene.arsenal.by_model.remove(&hash) else {
        return Ok(false);
    };
    let without = draws(&mut game.scene)?;
    game.scene.arsenal.by_model.insert(hash, model);
    Ok(with > without)
}

/// She mans one of `template` firing `weapon`, at the world's origin.
pub(crate) fn manned(template: u32, weapon: WeaponSpec, hardpoint: u32) -> Manned {
    Manned {
        entity: 1,
        template,
        pivot: Vec3::ZERO,
        facing: 0.0,
        yaw: (-1.0, 1.0),
        pitch: (-0.3, 0.5),
        rounds: weapon.clip.max(1),
        weapon,
        model: 0,
        hardpoint,
        barrel: None,
        seat: None,
        seat_link: None,
        turret: None,
    }
}

#[cfg(test)]
mod tests {
    /// The check's own firing, on made-up guns of the original's rates: it
    /// passes one, and not a gun whose clip isn't its record's.
    #[test]
    fn the_check_fires_each_gun_empty_at_its_rate() {
        let mut backend = m2_render::NullBackend::new();
        let mut scene = crate::scene::Scene::new(&mut backend).unwrap();
        let index = m2_engine::world::WorldIndex::default();
        scene.world = Some(m2_engine::World::by_hand(index).unwrap());
        let mut gun = crate::combat::tests::gun(1, 50, false);
        let mut game = super::game(scene, &gun);
        for (rate, clip, good) in [(200.0, 50, true), (450.0, 300, true), (200.0, 0, false)] {
            (gun.rate_of_fire, gun.clip) = (rate, clip);
            assert_eq!(super::empties(&mut game, &gun), good, "{rate} {clip}");
        }
    }
}
