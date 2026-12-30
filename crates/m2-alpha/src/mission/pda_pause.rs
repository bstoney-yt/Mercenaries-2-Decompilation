//! Tests of the world standing while the PDA is open
//! ([`Game::pda_pauses`]), through the window's own tick.

use super::script_buttons::play_tick;
use super::{MissionLink, State};
use crate::game::Game;
use crate::input::{Bindings, Input};
use m2_game::mission::{GameData, Mission};
use m2_math::glam::Vec3;
use winit::keyboard::KeyCode;

const TICK: f32 = 1.0 / 60.0;
/// Someone reporting her, `Game::reporters`' first.
const WHO: u32 = 77;

struct Play {
    game: Game,
    link: MissionLink,
    input: Input,
}

impl Play {
    /// Scripts that count a contract's time, the real time and the PDA's
    /// opening and closing.
    fn new() -> Self {
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        let mut player = crate::player::Player::new(0.0, 0.0, 0.0, None);
        player.landed = true;
        game.scene.player = Some(player);
        game.on_foot = true;
        game.reporters.push((WHO, "VZ", 1.0));
        // No archive there: the link's own load is replaced below.
        let nowhere = std::path::PathBuf::from("no-install");
        let mut link = MissionLink::start(
            &m2_engine::assets::Install {
                data: nowhere.join("data"),
                root: nowhere,
            },
            Vec::new(),
        );
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.run(
            r#"
            contract, real, opened, closed = 0, 0, 0, 0
            function Contract()
                contract = contract + 1
                Event.Create(Event.TimerRelative, { 0.5 }, Contract)
            end
            function Real()
                real = real + 1
                Event.Create(Event.TimerRelative, { 0.5, true }, Real)
            end
            Event.Create(Event.TimerRelative, { 0.5 }, Contract)
            Event.Create(Event.TimerRelative, { 0.5, true }, Real)
            Event.CreatePersistent(Event.ScriptEvent, { "PDA Open" },
                function() opened = opened + 1 end)
            Event.CreatePersistent(Event.ScriptEvent, { "PDA Close" },
                function() closed = closed + 1 end)
            "#,
            "counts",
        )
        .unwrap();
        link.state = State::Running(Box::new(m));
        Self {
            game,
            link,
            input: Input::default(),
        }
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds / TICK).round() as u32 {
            let config = Default::default();
            let (game, input) = (&mut self.game, &mut self.input);
            play_tick(Some(&mut self.link), game, input, &config, false, TICK);
            self.link.tick(&mut self.game, TICK);
        }
    }

    fn press(&mut self, key: KeyCode) {
        self.input.key(&Bindings::default(), key, true, false);
        self.run(TICK);
        self.input.key(&Bindings::default(), key, false, false);
    }

    fn count(&self, name: &str) -> i32 {
        let State::Running(m) = &self.link.state else {
            unreachable!()
        };
        m.lua().globals().get(name).unwrap()
    }

    /// How long her reporter has been at it, a clock of the world's.
    fn reporter(&self) -> f32 {
        self.game.reporters[0].2
    }
}

/// 0x83133EEB, set as the PDA opens (0x82213070): the contract's timer and
/// the world stand; real time runs, the scripts hear the PDA once open and
/// once closed, and its key closes it.
#[test]
fn the_world_stands_while_the_pda_is_open() {
    let mut play = Play::new();
    play.run(2.0);
    let (contract, reported) = (play.count("contract"), play.reporter());
    assert!(contract >= 3, "{contract}");
    assert!(reported > 2.9, "{reported}");

    play.press(KeyCode::F1);
    assert!(play.game.support.pda, "its key opens it");
    let (contract, reported) = (play.count("contract"), play.reporter());
    let real = play.count("real");
    // The saving notice's own time is not the game's.
    play.game.save_icon = 2.0;
    play.run(5.0);
    assert_eq!(play.count("contract"), contract, "the contract's time");
    assert_eq!(play.reporter(), reported, "the world's");
    assert!(play.count("real") >= real + 9, "real time");
    assert_eq!(play.count("opened"), 1);
    assert_eq!(play.game.save_icon, 0.0);

    // What she pressed in it is not hers after.
    play.press(KeyCode::KeyG);
    play.press(KeyCode::F1);
    assert!(!play.game.support.pda, "its key closes it");
    assert!(!play.input.pressed(crate::input::Action::Throw));
    play.run(2.0);
    assert!(play.count("contract") >= contract + 3, "it runs on");
    assert!(play.reporter() > reported + 1.9);
    assert_eq!([play.count("opened"), play.count("closed")], [1, 1]);
}

/// 0x82DE698D (`Net.IsActive`): in an online session the clock runs on
/// under the PDA.
#[test]
fn in_co_op_the_pda_stops_nothing() {
    let mut play = Play::new();
    play.game.online = true;
    play.press(KeyCode::F1);
    assert!(play.game.support.pda);
    let (contract, reported) = (play.count("contract"), play.reporter());
    play.run(2.0);
    assert!(play.count("contract") >= contract + 3);
    assert!(play.reporter() > reported + 1.9);
}
