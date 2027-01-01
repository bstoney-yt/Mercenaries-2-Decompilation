//! What the headless checks wait with, and what they say of the game when
//! a wait ends with nothing.
//!
//! A check's steps take as long as the machine needs, more or less than the
//! play they stand for, and files take real time to be read. So a wait for
//! something to load goes by the wall clock, and each of its steps has to
//! draw a frame: the models people ask for are fetched as one is drawn
//! ([`crate::scene::Scene::update`]).
//!
//! Invented: test tooling, nothing in play depends on it.

use std::time::{Duration, Instant};

use crate::game::Game;

/// How often a wait says what it still waits for, wall clock.
const TELL: Duration = Duration::from_secs(10);

/// The wall clock, from now.
pub fn wall() -> impl FnMut() -> Duration {
    let from = Instant::now();
    move || from.elapsed()
}

/// Steps `game` with `step` until `done`, for no more than `limit` by the
/// clock `now`; `what` is the check and what it waits for. Whether it is
/// done, and how long that took.
pub fn until(
    game: &mut Game,
    what: &str,
    limit: Duration,
    now: &mut dyn FnMut() -> Duration,
    step: &mut dyn FnMut(&mut Game) -> anyhow::Result<()>,
    mut done: impl FnMut(&mut Game) -> bool,
) -> anyhow::Result<(bool, Duration)> {
    let from = now();
    let mut told = Duration::ZERO;
    loop {
        if done(game) {
            return Ok((true, now().saturating_sub(from)));
        }
        let waited = now().saturating_sub(from);
        if waited >= limit {
            return Ok((false, waited));
        }
        if waited >= told + TELL {
            told = waited;
            eprintln!(
                "{what}: {:.0} s so far; {}",
                waited.as_secs_f32(),
                state(game)
            );
        }
        step(game)?;
    }
}

/// What may keep a check from going on, in one line: whether the game
/// stands still, what is still loading, and how she is.
pub fn state(game: &Game) -> String {
    let her = game
        .scene
        .player
        .as_ref()
        .map_or("no player".to_owned(), |p| p.landing_state());
    let c = &game.combat;
    format!(
        "game stopped {}, still loading {}, {} models asked for, {} to ask for; \
         her health {:.0}, down {:.1}, invincible {}; {her}",
        game.stopped,
        game.loads_left(),
        game.scene.models_coming(),
        game.scene.people.wanted.len(),
        c.hp,
        c.down,
        c.untouchable(),
    )
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use m2_math::glam::{Quat, Vec3};

    /// A clock that goes on by `each` whenever it is looked at.
    pub fn clock(each: Duration) -> impl FnMut() -> Duration {
        let mut at = Duration::ZERO;
        move || {
            at += each;
            at
        }
    }

    /// A game on level ground of its own, she on foot at its middle.
    pub fn game() -> Game {
        let mut world = m2_engine::World::by_hand(Default::default()).unwrap();
        world.physics = crate::npc::tests::ground();
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        game.scene.player = Some(crate::player::Player::new(0.0, 0.0, 0.0, None));
        game.scene.world = Some(world);
        game.on_foot = true;
        game
    }

    /// A box of `half` its size at `at`, the `n`th put into `game`.
    pub fn wall(game: &mut Game, n: u32, half: Vec3, at: Vec3) {
        let shape = m2_engine::CollisionShape::cuboid(half);
        let key = m2_engine::StaticKey::Cell(n);
        let physics = &mut game.scene.world.as_mut().unwrap().physics;
        physics.add_static(key, &shape, at, Quat::IDENTITY);
        physics.step(1.0 / 60.0);
    }

    /// The limit is real time: many quick steps don't use it up, and a few
    /// slow ones do.
    #[test]
    fn a_wait_goes_by_the_clock_and_not_by_its_steps() {
        let wait = |each: u64, needed: u32| {
            let (mut game, steps) = (game(), std::cell::Cell::new(0));
            let (ok, _) = until(
                &mut game,
                "test",
                Duration::from_secs(20),
                &mut clock(Duration::from_millis(each)),
                &mut |_| {
                    steps.set(steps.get() + 1);
                    Ok(())
                },
                |_| steps.get() >= needed,
            )
            .unwrap();
            (ok, steps.get())
        };
        assert_eq!(wait(1, 5000), (true, 5000));
        let (ok, steps) = wait(4000, 5000);
        assert!(!ok && steps < 10, "{steps}");
    }
}
