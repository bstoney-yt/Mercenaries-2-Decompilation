//! The player's button presses the scripts wait for (`Event.Button`): in
//! play the left bumper, a Piranha's jet boost; in a talk or a briefing
//! too the selection button, which skips it.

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

/// The selection button (Enter, a pad's A) is told to the mission's
/// scripts, if it was `pressed` since the last frame.
///
/// From the scripts (`MrxBriefing`, `_CreateSkipEvent`): each talk or
/// scene of it that can be skipped waits 0.5 s, then for a press of
/// `selection` (`cancel` where the pad confirms with the circle), and then
/// runs the function that also ends the scene when it is heard out. A co-op
/// client makes no such event. The button is pad code 6 (0x82357328).
///
/// Not in the free camera or with the PDA open, and the caller leaves out
/// the pause menu: Enter and A are theirs there. That is our choice
/// (invented); whether the 360 tells its scripts of a press then has not
/// been read.
pub fn selection(mission: Option<&mut MissionLink>, game: &Game, pressed: bool) {
    if pressed
        && game.on_foot
        && !game.support.pda
        && let Some(link) = mission
        && let State::Running(m) = &mut link.state
    {
        if game.cinematic {
            eprintln!("mission: selection pressed in a scene, told to the scripts (a skip)");
        }
        m.press_button("selection");
    }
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

    /// A mission whose only script is `script`.
    fn running(script: &str) -> MissionLink {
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
        m.run(script, "test").unwrap();
        link.state = State::Running(Box::new(m));
        link
    }

    /// Scripts that clear the GPS on each press of `lbutton`, which the
    /// game counts.
    fn counting_presses() -> MissionLink {
        running(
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
        )
    }

    /// A made-up talk of 3 s that can be skipped as `MrxBriefing`'s are:
    /// half a second in, the selection button runs the talk's own end.
    const TALK: &str = r#"
        ended, menu = 0, false
        function Finish()
            ended = ended + 1
            for _, e in pairs({ heard, wait, button }) do Event.Delete(e) end
            heard, wait, button = nil, nil, nil
            menu = true
        end
        heard = Event.Create(Event.TimerRelative, { 3.0 }, Finish)
        wait = Event.Create(Event.TimerRelative, { 0.5 }, function()
            button = Event.CreatePersistent(Event.Button,
                { Player.GetLocalPlayer(), "selection", "press", true }, Finish)
        end)
        function State()
            return ended .. " " .. tostring(menu) .. " " .. tostring(heard)
                .. " " .. tostring(wait) .. " " .. tostring(button)
        end
    "#;

    fn talk_state(link: &MissionLink) -> String {
        let State::Running(m) = &link.state else {
            panic!("the mission runs");
        };
        m.lua().load("return State()").eval().unwrap()
    }

    /// The selection button skips a talk, from half a second in, and leaves
    /// it as one heard to the end; it never ends twice.
    #[test]
    fn a_talk_is_skipped_and_ends_as_one_heard_out() {
        const OVER: &str = "1 true nil nil nil";
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        // The state 1.5 s and 5 s in, the button pressed at `press` s.
        let mut talk = |press: Option<f32>, on_foot, pda| {
            (game.on_foot, game.cinematic, game.support.pda) = (on_foot, true, pda);
            let mut link = running(TALK);
            let mut early = String::new();
            for tick in 0..50 {
                let pressed = press.is_some_and(|s| (s * 10.0).round() as i32 == tick);
                selection(Some(&mut link), &game, pressed);
                link.tick(&mut game, 0.1);
                if tick == 14 {
                    early = talk_state(&link);
                }
            }
            (early, talk_state(&link))
        };
        let (early, heard_out) = talk(None, true, false);
        assert!(early.starts_with("0 false"), "it goes on: {early}");
        assert_eq!(heard_out, OVER);
        let (early, end) = talk(Some(1.0), true, false);
        assert_eq!(early, OVER, "skipped");
        assert_eq!(end, heard_out, "as if heard out");
        for (press, on_foot, pda, why) in [
            (0.2, true, false, "in its first half second"),
            (1.0, false, false, "in the free camera"),
            (1.0, true, true, "with the PDA open"),
        ] {
            let (early, end) = talk(Some(press), on_foot, pda);
            assert!(early.starts_with("0 false"), "no skip {why}: {early}");
            assert_eq!(end, heard_out, "{why}");
        }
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
