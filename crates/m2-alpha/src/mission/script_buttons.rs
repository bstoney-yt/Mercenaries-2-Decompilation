//! The player's button presses the scripts wait for in play
//! (`Event.Button`): the left bumper, a Piranha's jet boost.

use super::{MissionLink, State};
use crate::game::Game;
use crate::input::Input;

impl MissionLink {
    /// Tells the scripts of the button of theirs `input` has a press of
    /// ([`Input::script_button`]). Each tick, before play takes the press
    /// ([`Game::tick`]).
    ///
    /// Not where play leaves the press untaken, or it would be told again
    /// each tick: the free camera and a scene of the scripts'. Nor with
    /// the PDA open. All three are invented: whether the 360 tells its
    /// scripts of a press then has not been read.
    pub fn script_buttons(&mut self, game: &Game, input: &Input) {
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
    use crate::input::Bindings;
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
                link.script_buttons(&game, &input);
                game.tick(&mut input, &Default::default(), false, 0.1);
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
}
