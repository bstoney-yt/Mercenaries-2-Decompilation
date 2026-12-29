//! The player's button presses the scripts wait for in play
//! (`Event.Button`): the left bumper, a Piranha's jet boost.

use super::{MissionLink, State};
use crate::config::CameraConfig;
use crate::game::Game;
use crate::input::Input;

/// One tick of play in the window ([`Game::tick`]): the scripts are told of
/// her button first, as play takes the press.
pub fn play_tick(
    mission: Option<&mut MissionLink>,
    game: &mut Game,
    input: &mut Input,
    config: &CameraConfig,
    mouse_look: bool,
    dt: f32,
) {
    if let Some(m) = mission {
        m.script_buttons(game, input);
    }
    game.tick(input, config, mouse_look, dt);
}

impl MissionLink {
    /// Tells the scripts of the button of theirs `input` has a press of
    /// ([`Input::script_button`]).
    ///
    /// Not in the free camera, in a scene of the scripts' or with the PDA
    /// open. All three are our choice (invented): whether the 360 tells its
    /// scripts of a press then has not been read.
    ///
    /// In a scene and with the PDA open play takes the press all the same,
    /// so without those two exceptions it would be told once. Only the free
    /// camera leaves it waiting, and it would be told each tick. A press
    /// made there is not told on the way back either: [`Game::tick`] reads
    /// the free camera's key after this, and takes the press in that tick.
    fn script_buttons(&mut self, game: &Game, input: &Input) {
        if game.on_foot
            && !game.cinematic
            && !game.support.pda
            && let Some(button) = input.script_button()
            && let State::Running(m) = &mut self.state
        {
            m.press_button(button);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{Action, Bindings};
    use m2_game::mission::{GameData, Mission};
    use m2_math::glam::Vec3;
    use winit::keyboard::KeyCode;

    /// Scripts that clear the GPS on each press of `lbutton`, which the
    /// game counts.
    fn counting_presses() -> MissionLink {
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
            function Wait()
                Event.Create(Event.Button,
                    { Player.GetLocalPlayer(), "lbutton", "press", true }, Pressed)
            end
            function Pressed()
                Player.ClearGPS(Player.GetLocalPlayer())
                Wait()
            end
            Wait()
            "#,
            "presses",
        )
        .unwrap();
        link.state = State::Running(Box::new(m));
        link
    }

    /// The left bumper reaches the scripts, once a press, and not in the
    /// free camera, a scene of the scripts' or the PDA.
    #[test]
    fn the_scripts_are_told_of_the_left_bumper_in_play_only() {
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        let mut link = counting_presses();
        let mut told = |on_foot, cinematic, pda| {
            (game.on_foot, game.cinematic, game.support.pda) = (on_foot, cinematic, pda);
            let mut input = Input::default();
            input.key(&Bindings::default(), KeyCode::KeyG, true, false);
            let before = game.gps_clears;
            for _ in 0..4 {
                let config = Default::default();
                play_tick(Some(&mut link), &mut game, &mut input, &config, false, 0.1);
                link.tick(&mut game, 0.1);
            }
            game.gps_clears - before
        };
        assert_eq!(told(true, false, false), 1, "in play");
        assert_eq!(told(false, false, false), 0, "in the free camera");
        assert_eq!(told(true, true, false), 0, "in a scene");
        assert_eq!(told(true, false, true), 0, "with the PDA open");
        assert_eq!(told(true, false, false), 1, "in play again");
    }

    /// A press made in the free camera waits there, and play has it on the
    /// tick the free camera's key brings her back: the scripts never do.
    #[test]
    fn a_press_in_the_free_camera_never_reaches_the_scripts() {
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        let mut player = crate::player::Player::new(0.0, 0.0, 0.0, None);
        player.landed = true;
        game.scene.player = Some(player);
        game.on_foot = false;
        let mut link = counting_presses();
        let mut input = Input::default();
        let mut tick = |game: &mut Game, input: &mut Input| {
            play_tick(
                Some(&mut link),
                game,
                input,
                &Default::default(),
                false,
                0.1,
            );
            link.tick(game, 0.1);
        };
        input.key(&Bindings::default(), KeyCode::KeyG, true, false);
        for _ in 0..3 {
            tick(&mut game, &mut input);
        }
        assert!(input.pressed(Action::Throw), "it waits");
        input.key(&Bindings::default(), KeyCode::F4, true, false);
        tick(&mut game, &mut input);
        assert!(game.on_foot, "back in play");
        assert!(!input.pressed(Action::Throw), "play has it");
        for _ in 0..3 {
            tick(&mut game, &mut input);
        }
        assert_eq!(game.gps_clears, 0);
    }
}
