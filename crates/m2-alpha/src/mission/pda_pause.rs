//! Tests of the world standing while the PDA is open
//! ([`Game::pda_pauses`]), through the window's own tick.

use super::script_buttons::play_tick;
use super::{MissionLink, State};
use crate::game::Game;
use crate::input::{Action, Bindings, Input};
use m2_game::mission::{GameData, Mission};
use m2_math::glam::{Quat, Vec3};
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
    assert!(!play.input.pressed(Action::Throw));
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

/// What is still held as the PDA closes is hers at once, as the 360's held
/// words are: she walks, and an automatic gun fires. A trigger pulled in it
/// is no new pull after, for a gun that fires once a pull.
#[test]
fn what_is_held_as_the_pda_closes_is_hers() {
    for semi in [false, true] {
        let mut play = Play::new();
        let mut world = m2_engine::World::by_hand(Default::default()).unwrap();
        world.physics.add_static(
            m2_engine::physics::StaticKey::Cell(1),
            &m2_engine::CollisionShape::cuboid(Vec3::new(900.0, 5.0, 900.0)),
            Vec3::Y * -5.0,
            Quat::IDENTITY,
        );
        play.game.scene.world = Some(world);
        play.game.combat.rifle.semi = semi;
        play.run(1.0);
        play.press(KeyCode::F1);
        play.input.button(Action::MoveForward, true);
        play.input.button(Action::Fire, true);
        let at = |p: &Play| p.game.scene.player.as_ref().unwrap().character.position;
        let stood = at(&play);
        play.run(1.0);
        assert_eq!(at(&play), stood, "not in the PDA");
        assert_eq!(play.game.combat.fired.total(), 0);
        play.press(KeyCode::F1);
        assert!(!play.game.support.pda);
        play.run(1.0);
        assert!(at(&play).distance(stood) > 1.0, "{} {stood}", at(&play));
        let fired = play.game.combat.fired.total();
        assert_eq!(fired == 0, semi, "{fired} shots");
    }
}

/// The PDA's script may refuse to open it, and then asks for no pause:
/// `MrxState`'s lock keeps it shut, but shuts none that is open; its
/// suppression does both.
#[test]
fn a_pda_the_scripts_refuse_stops_nothing() {
    let mut play = Play::new();
    let lua = |play: &Play, code: &str| {
        let State::Running(m) = &play.link.state else {
            unreachable!()
        };
        m.lua().load(code).exec().unwrap();
    };
    let runs = |play: &mut Play| {
        let before = play.reporter();
        play.run(1.0);
        play.reporter() - before > 0.9
    };
    lua(
        &play,
        r#"
        locked = true
        MrxState = { IsLocked = function() return locked end }
        widget = { CustomData = { nSuppressedCount = 0 } }
        MrxGui = { GetWidgetByNameAndOwner = function(name)
            return name == "PDA" and widget or nil
        end }
        "#,
    );
    play.press(KeyCode::F1);
    assert!(play.game.support.pda);
    assert!(runs(&mut play), "locked");
    lua(&play, "locked = false");
    play.run(0.1);
    assert!(!runs(&mut play), "open");
    lua(&play, "locked = true");
    assert!(!runs(&mut play), "a lock shuts none that is open");
    lua(
        &play,
        "locked = false widget.CustomData.nSuppressedCount = 1",
    );
    play.run(0.1);
    assert!(runs(&mut play), "suppressed");
}

/// Where the HUD's scripts run, the world stands once they have the PDA
/// open (`SetPlayerPDAWidget`), not from its key.
#[test]
fn the_world_runs_until_the_huds_pda_is_open() {
    let mut play = Play::new();
    play.game.pda_open = Some(false);
    play.press(KeyCode::F1);
    let reported = play.reporter();
    play.run(1.0);
    assert!(play.reporter() > reported + 0.9);
    play.game.pda_open = Some(true);
    play.run(0.1);
    let reported = play.reporter();
    play.run(1.0);
    assert_eq!(play.reporter(), reported);
}

/// A fanfare suppresses the PDA as it starts and lets it go as its widget
/// is taken down (`CommenceFanfare`, `_DeleteFanfareWidget`). The mission's
/// copy is never taken down, so the HUD's alone counts: once the fanfare
/// is over the PDA stops the world again. So too when the fanfare had to
/// wait in the queue, behind another or for `MrxState`'s fade, and starts
/// after `Hud.Fanfare:Commence` has returned. The scripts' own suppression
/// (`MrxState`'s) still keeps the PDA from stopping it.
#[test]
fn the_pda_stops_the_world_after_a_fanfare() {
    for (case, before, after) in [
        ("alone", "", ""),
        (
            "behind another",
            "queue:Append(function() end)",
            "queue:Advance()",
        ),
        (
            "in a fade",
            // Its `Create` ran and could not let the queue go on.
            "queue.paused = true queue:Append(function() queue:Advance() end)",
            "queue.paused = false queue:Advance()",
        ),
        ("taken down", "", "MrxGuiHudMessage._DeleteFanfareWidget()"),
    ] {
        let mut play = Play::new();
        let lua = |play: &Play, code: &str| {
            let State::Running(m) = &play.link.state else {
                unreachable!()
            };
            m.lua().load(code).exec().unwrap();
        };
        // The fanfares' module has an environment of its own, as the
        // scripts' modules do.
        lua(
            &play,
            r#"
            widget = { CustomData = { nSuppressedCount = 0 } }
            MrxGui = { GetWidgetByNameAndOwner = function(name)
                return name == "PDA" and widget or nil
            end }
            Pda = { SetSuppressed = function(self, t)
                local d = widget.CustomData
                d.nSuppressedCount = d.nSuppressedCount + (t.bSuppress and 1 or -1)
            end }
            started = 0
            MrxGuiHudMessage = setmetatable({}, { __index = _G })
            setfenv(function()
                function CommenceFanfare()
                    _G.started = _G.started + 1
                    Pda:SetSuppressed({ bSuppress = true })
                end
                function _DeleteFanfareWidget()
                    Pda:SetSuppressed({ bSuppress = false })
                end
            end, MrxGuiHudMessage)()
            queue = { idle = true }
            function queue:Append(item)
                if self.idle then
                    self.idle = false
                    item()
                else
                    table.insert(self, item)
                end
            end
            function queue:Advance()
                if not self.paused and self[1] then table.remove(self, 1)() end
            end
            Hud = { Fanfare = { Commence = function()
                queue:Append(function() MrxGuiHudMessage.CommenceFanfare() end)
            end } }
            "#,
        );
        lua(&play, super::HUD_CALLS);
        lua(&play, before);
        lua(
            &play,
            "Hud.Fanfare:Commence({ fCallback = function() end }) at_once = started",
        );
        lua(&play, after);
        assert_eq!(play.count("started"), 1, "{case}");
        let waited = case == "behind another" || case == "in a fade";
        assert_eq!(play.count("at_once"), i32::from(!waited), "{case}");
        play.press(KeyCode::F1);
        assert!(play.game.support.pda);
        let reported = play.reporter();
        play.run(1.0);
        assert_eq!(play.reporter(), reported, "{case}: the world stands");
        lua(&play, "Pda:SetSuppressed({ bSuppress = true })");
        play.run(0.1);
        let reported = play.reporter();
        play.run(1.0);
        assert!(play.reporter() > reported + 0.9, "{case}: suppressed");
    }
}

/// The link's own clocks stand with the world: how long she has been on
/// land, the speed her car had, an aimed marker's and a dropped vehicle's
/// time to settle.
#[test]
fn the_links_clocks_stand_while_the_pda_is_open() {
    let mut play = Play::new();
    play.run(1.0);
    play.press(KeyCode::F1);
    play.run(0.1);
    let (marker, dropped) = (0xF00, 0xF01);
    let clocks = |play: &Play| {
        let State::Running(m) = &play.link.state else {
            unreachable!()
        };
        let left = |until: Option<f64>| until.map_or(-1.0, |t| (t - m.now()) as f32);
        let aimed = play.link.aimed.iter().find(|a| a.0 == marker);
        [
            play.link.ashore_for,
            play.link.speed,
            left(aimed.map(|a| a.2)),
            left(play.link.vehicles.landing.get(&dropped).copied()),
        ]
    };
    let State::Running(m) = &play.link.state else {
        unreachable!()
    };
    let now = m.now();
    play.link.aimed.push((marker, Vec3::ZERO, now + 2.0));
    play.link.vehicles.landing.insert(dropped, now + 2.0);
    play.link.speed = 12.0;
    let before = clocks(&play);
    assert!(before[0] > 0.5, "she is on land: {before:?}");
    play.run(4.0);
    let after = clocks(&play);
    for (b, a) in before.iter().zip(after) {
        assert!((b - a).abs() < 0.15, "{before:?} {after:?}");
    }
    play.press(KeyCode::F1);
    play.run(3.0);
    assert!(play.link.aimed.is_empty(), "it settles after");
    assert!(play.link.ashore_for > before[0] + 2.0);
    assert_eq!(play.link.speed, 0.0);
}

/// The last step's blasts are still in `combat` with the PDA open where
/// nothing takes its sounds: the scripts hear of them once.
#[test]
fn a_blast_is_not_told_again_while_the_pda_is_open() {
    let mut play = Play::new();
    play.press(KeyCode::F1);
    play.run(0.1);
    play.game.combat.blast_for_test(Vec3::X);
    assert_eq!(play.game.combat.explosions().count(), 1);
    for _ in 0..12 {
        play.run(TICK);
        assert!(play.link.blasts.is_empty());
    }
}

/// The PDA's key closes none from under a dialog box, which has the keys.
#[test]
fn a_dialog_box_over_the_pda_keeps_its_key() {
    let mut play = Play::new();
    play.press(KeyCode::F1);
    play.game.pda_paused = true;
    let mut key = crate::player::Intent::default();
    key.trigger.pda = true;
    play.game.dialog_up = true;
    play.game.step(key, TICK);
    assert!(play.game.support.pda);
    play.game.dialog_up = false;
    play.game.step(key, TICK);
    assert!(!play.game.support.pda);
}

/// A load has nothing of the PDA's pause left.
#[test]
fn a_load_ends_the_pdas_pause() {
    let mut play = Play::new();
    (play.game.pda_paused, play.game.pda_refused) = (true, true);
    play.game.reset_for_load();
    assert!(!play.game.pda_paused && !play.game.pda_refused);
}

/// The grapple's key does nothing with the PDA open: she stays on her line.
#[test]
fn the_grapple_waits_for_the_pda() {
    let mut play = Play::new();
    let line = crate::grapple::Line::Flying {
        vehicle: 0,
        hook: Vec3::ZERO,
        flown: 0.0,
        time: 0.0,
    };
    play.game.grapple.line = line;
    for open in [true, false] {
        play.game.support.pda = open;
        play.input.button(Action::Use, true);
        crate::grapple_keys(&mut play.game, &mut play.input, true);
        play.input.button(Action::Use, false);
        assert_eq!(play.game.grapple.grappling(), open);
    }
}

/// The world's sounds wait for the PDA as the game has it, for the pause
/// menu over it, and go on after both (0x8235CD20).
#[test]
fn the_sounds_wait_as_the_pda_opens() {
    use crate::SoundHold;
    use m2_engine::{Category, Play as Sound, SoundBuffer};
    let mut play = Play::new();
    let out = crate::sound::AudioOut::silent();
    let sound = |seconds: usize| {
        Sound::flat(SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 100,
            samples: vec![1000; 100 * seconds].into(),
        })
        .category(Category::World)
    };
    let world = out.with(|m| m.play(sound(1)));
    let mut held = SoundHold::None;
    let mut heard = |play: &Play, menu: bool| {
        crate::hold_sounds(&mut held, menu, &play.game, &out);
        // Two seconds of it.
        out.with(|m| {
            let rate = m.rate() as usize;
            m.mix(&mut vec![0.0; rate * 2 * 2]);
            (held, m.is_playing(world))
        })
    };
    play.game.support.pda = true;
    assert_eq!(heard(&play, false), (SoundHold::Pda, true));
    assert_eq!(heard(&play, true), (SoundHold::Menu, true));
    assert_eq!(heard(&play, false), (SoundHold::Pda, true));
    play.game.support.pda = false;
    assert_eq!(heard(&play, false), (SoundHold::None, false));
}

/// The sounds the world makes by its time (its ambience here) get none
/// while the PDA has it stand.
#[test]
fn the_ambience_waits_for_the_pda() {
    for (paused, due) in [(true, false), (false, true)] {
        let mut play = Play::new();
        let mut audio = crate::sound::GameAudio::silent(None);
        play.game.pda_paused = paused;
        // Its first is due after 3 seconds.
        crate::world_sounds(&mut audio, &mut play.game, &mut false, 2.0);
        assert_eq!(audio.ambient_due(2.0), due, "paused: {paused}");
    }
}

/// The HUD is told of the pause the game's last step had.
#[test]
fn the_hud_hears_that_the_world_waits() {
    let mut play = Play::new();
    let hears = |play: &mut Play| crate::gamehud::HudState::of(&mut play.game).world_waits;
    assert!(!hears(&mut play));
    play.press(KeyCode::F1);
    play.run(0.1);
    assert!(hears(&mut play));
}
