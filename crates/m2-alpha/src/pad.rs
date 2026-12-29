//! Xbox One and Series controllers (and the 360's): the game's own pad
//! layout, read through XInput ([`m2_sys::xinput`]).
//!
//! The layout is the pause screen's (`tControlMap` in the resident GUI
//! scripts, vz.wad): per kind of control, `Joystick.BUTTON_*` numbers to
//! what they do. The shell's `controllerText` puts those numbers by the
//! pad's parts (1 to 4 the d-pad, 5 to 8 Y A X B, 9 to 16 the sticks, 17
//! the left trigger, 18 the left bumper, 19 the left stick's press, 20 to
//! 22 the right's, 23 Start, 24 Back), so from the game's data:
//!
//! | on foot (`human`)      | car, boat (`car`, `boat`) | `tank`           | `helicopter`         |
//! |------------------------|---------------------------|------------------|----------------------|
//! | A jump                 | A forward                 | A forward        | A raise              |
//! | B melee                | B call allies             | B call allies    | B call allies        |
//! | X reload               | X reverse                 | X reverse        | X lower              |
//! | Y action (get in, use) | Y exit                    | Y exit           | Y exit               |
//! | LT crouch              | LT handbrake              |                  | LT lower             |
//! | LB throw an explosive  | LB jet boost (see below)  |                  | LB raise             |
//! | L3 sprint              |                           |                  |                      |
//! | RT fire                | RT fire                   | RT fire          | RT fire              |
//! | RB switch weapon       | RB switch weapon          | RB switch weapon | RB switch weapon     |
//! | R3 zoom                | R3 reset camera           | R3 reset camera  | R3 reset camera      |
//! | d-pad up/down support  | d-pad up/down cash & fuel | the same         | the same, left winch |
//! | d-pad left explosive   | d-pad right camera mode   |                  |                      |
//! | Start pause, Back PDA  | Start pause, Back PDA     | the same         | the same             |
//!
//! The left stick moves on foot, steers a car or a boat (its across only:
//! `TurnLR`), and drives a tank and flies a helicopter both ways (`Move`
//! with `TurnLR` or `LeftRight`); the right stick looks. The hijack
//! scripts' buttons are Y, A, X and B and the left stick's pushes
//! (`RPad_Up`... in [`m2_game::hijack::BUTTONS`]).
//!
//! The helicopter's are the 360 code's too: its pad handler (0x824307C0,
//! for an object of kind 4) sends its climb as the left bumper less the
//! left trigger plus A less X (0x8234C7D8 on the pad's bytes 18 and 17,
//! 6 and 7), clamped to -1..1, its ahead and across from the left stick
//! turned by the camera, and its turn from the right stick's across. Here
//! the climb is [`Action::MoveUp`] less [`Action::Reload`], as Space and
//! R are on the keys. `Call_Allies` is the horn: the HUD movies' text
//! formatter draws `[honk]` as B, and B is [`Action::Melee`], the horn's
//! key.
//!
//! R3 puts the binoculars up on foot (the layout's zoom: [`Action::Binoculars`]).
//! In a vehicle it is the layout's camera reset (the same action; the
//! game turns it into the reset, [`crate::player::ChaseDrive::reset`]).
//! None of the layouts rights an overturned vehicle, and nothing else of
//! the 360's does.
//! LB in a car or a boat is no row of the layout: the Piranha's own script
//! waits for that button (its jet boost, [`Input::script_button`]).
//! Invented where the alpha has a thing the layout doesn't: LT raises the
//! weapon as well on foot ([`Action::Aim`], as crouch does on the keys);
//! the d-pad's right sets off C4 on foot ([`Action::Detonate`]); L3 latches sprint
//! until the stick comes back to rest; the left stick under half way
//! walks ([`Action::Walk`]); the right stick turns at up to [`LOOK_RATE`]
//! mouse counts a second, squared for fine aim.
//!
//! In the front end and the menus, A is Enter, B Escape and the d-pad the
//! arrows ([`MenuKey`]). In the PDA the buttons and the sticks' pushes are
//! the keys the 360's GUI layer hands its movies ([`PDA_BUTTON_KEYS`]).
//!
//! On Linux the pad is read from evdev into the same [`PadState`]
//! ([`m2_sys::evdev`]) and rumbled through it. There the motors are asked
//! every frame they run, so they follow the shake's curve and stop by
//! themselves once nothing asks, and they rest while the world is held (the
//! pause menu, photo mode, a movie). XInput is asked only as they start and
//! stop.
//!
//! On Android there is no XInput: a controller (an Xbox pad over
//! Bluetooth, or any the phone takes as a gamepad) arrives as window
//! events, gathered by [`Events`] into the same [`PadState`]. Its buttons
//! are Android's `KEYCODE_BUTTON_*` keys and its sticks, triggers and hat
//! `AXIS_*` motions (Android's published numbers; the axes the Xbox pad
//! uses, from Android's controller documentation, not checked on the
//! phone yet).

use m2_sys::xinput::{LEFT_DEAD_ZONE, PadState, RIGHT_DEAD_ZONE, buttons as xb};

use crate::input::{Action, Input};
use crate::padtable::PadTable;

/// A button of the pad (the triggers count as buttons past half way).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    A,
    B,
    X,
    Y,
    LeftBumper,
    RightBumper,
    LeftTrigger,
    RightTrigger,
    LeftStick,
    RightStick,
    Start,
    Back,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
}

impl Button {
    /// Every button, in the order a press is looked for.
    pub const ALL: [Self; 16] = [
        Self::A,
        Self::B,
        Self::X,
        Self::Y,
        Self::LeftBumper,
        Self::RightBumper,
        Self::LeftTrigger,
        Self::RightTrigger,
        Self::LeftStick,
        Self::RightStick,
        Self::Start,
        Self::Back,
        Self::DpadUp,
        Self::DpadDown,
        Self::DpadLeft,
        Self::DpadRight,
    ];

    /// What the joystick table calls it (invented: [`crate::padtable`]).
    pub fn name(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::X => "X",
            Self::Y => "Y",
            Self::LeftBumper => "LB",
            Self::RightBumper => "RB",
            Self::LeftTrigger => "LT",
            Self::RightTrigger => "RT",
            Self::LeftStick => "L3",
            Self::RightStick => "R3",
            Self::Start => "START",
            Self::Back => "BACK",
            Self::DpadUp => "DPAD UP",
            Self::DpadDown => "DPAD DOWN",
            Self::DpadLeft => "DPAD LEFT",
            Self::DpadRight => "DPAD RIGHT",
        }
    }

    /// The button called `name`.
    pub fn by_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.name() == name)
    }

    /// Held in `s`.
    pub fn held(self, s: &PadState) -> bool {
        let bit = match self {
            Self::A => xb::A,
            Self::B => xb::B,
            Self::X => xb::X,
            Self::Y => xb::Y,
            Self::LeftBumper => xb::LEFT_SHOULDER,
            Self::RightBumper => xb::RIGHT_SHOULDER,
            Self::LeftTrigger => return s.left_trigger > 0.5,
            Self::RightTrigger => return s.right_trigger > 0.5,
            Self::LeftStick => xb::LEFT_THUMB,
            Self::RightStick => xb::RIGHT_THUMB,
            Self::Start => xb::START,
            Self::Back => xb::BACK,
            Self::DpadUp => xb::DPAD_UP,
            Self::DpadDown => xb::DPAD_DOWN,
            Self::DpadLeft => xb::DPAD_LEFT,
            Self::DpadRight => xb::DPAD_RIGHT,
        };
        s.held(bit)
    }

    /// The game's picture of it (vz.wad's console button textures).
    pub fn texture(self) -> &'static str {
        match self {
            Self::A => "button_a",
            Self::B => "button_b",
            Self::X => "button_x",
            Self::Y => "button_y",
            Self::LeftBumper => "button_bumper_l",
            Self::RightBumper => "button_bumper_r",
            Self::LeftTrigger => "button_trigger_l",
            Self::RightTrigger => "button_trigger_r",
            Self::LeftStick => "button_joystick_l_press",
            Self::RightStick => "button_joystick_r_press",
            Self::Start => "button_start",
            Self::Back => "button_select",
            Self::DpadUp => "button_dpad_up",
            Self::DpadDown => "button_dpad_down",
            Self::DpadLeft => "button_dpad_left",
            Self::DpadRight => "button_dpad_right",
        }
    }
}

/// What the buttons do on foot ([`Button`] to [`Action`]); several rows
/// may share a button.
pub const ON_FOOT: &[(Button, Action)] = &[
    (Button::A, Action::MoveUp),
    (Button::B, Action::Melee),
    (Button::X, Action::Reload),
    (Button::Y, Action::Use),
    (Button::LeftTrigger, Action::MoveDown),
    (Button::LeftBumper, Action::Throw),
    (Button::RightTrigger, Action::Fire),
    (Button::RightBumper, Action::SwitchWeapon),
    (Button::LeftTrigger, Action::Aim),
    (Button::RightStick, Action::Binoculars),
    (Button::DpadUp, Action::Support),
    (Button::DpadDown, Action::SupportDown),
    (Button::DpadLeft, Action::Explosive),
    (Button::DpadRight, Action::Detonate),
    (Button::Start, Action::Quit),
    (Button::Back, Action::Pda),
];

/// What they do in a car or a boat (`tControlMap.car`, `.boat`), and the
/// left bumper, which the layout gives nothing: the Piranha's script reads
/// it for its jet boost ([`Input::script_button`]).
pub const DRIVING: &[(Button, Action)] = &[
    (Button::A, Action::MoveForward),
    (Button::X, Action::MoveBack),
    (Button::B, Action::Melee),
    (Button::Y, Action::Use),
    (Button::LeftTrigger, Action::MoveUp),
    (Button::LeftBumper, Action::Throw),
    (Button::RightTrigger, Action::Fire),
    (Button::RightBumper, Action::SwitchWeapon),
    (Button::DpadRight, Action::ViewSwitch),
    (Button::DpadUp, Action::Seat),
    (Button::DpadDown, Action::Seat),
    (Button::RightStick, Action::Binoculars),
    (Button::Start, Action::Quit),
    (Button::Back, Action::Pda),
];

/// What they do in a tank (`tControlMap.tank`): a car's, without the
/// handbrake.
pub const TANK: &[(Button, Action)] = &[
    (Button::A, Action::MoveForward),
    (Button::X, Action::MoveBack),
    (Button::B, Action::Melee),
    (Button::Y, Action::Use),
    (Button::RightTrigger, Action::Fire),
    (Button::RightBumper, Action::SwitchWeapon),
    (Button::DpadUp, Action::Seat),
    (Button::DpadDown, Action::Seat),
    (Button::RightStick, Action::Binoculars),
    (Button::Start, Action::Quit),
    (Button::Back, Action::Pda),
];

/// What they do in a helicopter (`tControlMap.helicopter`, and the 360's
/// pad handler 0x824307C0): A and the left bumper raise it, X and the
/// left trigger lower it.
pub const HELICOPTER: &[(Button, Action)] = &[
    (Button::A, Action::MoveUp),
    (Button::LeftBumper, Action::MoveUp),
    (Button::X, Action::Reload),
    (Button::LeftTrigger, Action::Reload),
    (Button::B, Action::Melee),
    (Button::Y, Action::Use),
    (Button::RightTrigger, Action::Fire),
    (Button::RightBumper, Action::SwitchWeapon),
    (Button::DpadUp, Action::Seat),
    (Button::DpadDown, Action::Seat),
    (Button::DpadLeft, Action::Explosive),
    (Button::RightStick, Action::Binoculars),
    (Button::Start, Action::Quit),
    (Button::Back, Action::Pda),
];

/// Which of the layouts the pad plays by: on foot, or what she drives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    OnFoot,
    /// A car, a boat, or anything else neither tracked nor flying.
    Car,
    Tank,
    Helicopter,
}

impl Mode {
    /// The layout for a vehicle: a helicopter's, a tracked one's (a
    /// tank's), else a car's.
    pub fn of_vehicle(helicopter: bool, tracked: bool) -> Self {
        match (helicopter, tracked) {
            (true, _) => Self::Helicopter,
            (false, true) => Self::Tank,
            (false, false) => Self::Car,
        }
    }

    pub fn driving(self) -> bool {
        self != Self::OnFoot
    }

    /// Its buttons.
    pub fn layout(self) -> &'static [(Button, Action)] {
        match self {
            Self::OnFoot => ON_FOOT,
            Self::Car => DRIVING,
            Self::Tank => TANK,
            Self::Helicopter => HELICOPTER,
        }
    }

    /// Whether the left stick's up and down count: on foot, in a tank
    /// (`Move`) and in a helicopter; a car's and a boat's stick only
    /// steers (A and X are the pedals).
    pub fn stick_both_ways(self) -> bool {
        self != Self::Car
    }
}

/// The hijack scripts' face buttons, in either.
pub const HIJACK: &[(Button, Action)] = &[
    (Button::Y, Action::PadY),
    (Button::A, Action::PadA),
    (Button::X, Action::PadX),
    (Button::B, Action::PadB),
];

/// The right stick at full tilt turns this many mouse counts a second
/// (invented: about a half turn a second at the default sensitivity).
pub const LOOK_RATE: f64 = 1000.0;
/// A stick push counts as a press (a hijack's `LStick_Left`) past this.
const PUSH: f32 = 0.5;

/// The keys the PDA's movies hear for the pad's buttons, as Flash key
/// codes. From the 360 code: the GUI layer's button handler
/// (`Function_82384E48`, called per queued button event from
/// `Function_823847E0`) turns the game's `Joystick.BUTTON_*` numbers into
/// key-down events (key-up on release) for the movies' `Key` listeners:
/// the d-pad the arrows, Y Home (the map's current contract), A Enter
/// and B Shift (swapped when the confirm button is B; A is the one the
/// engine starts with), X Backspace, LT `Q` and RT `[` (`topbar`'s `L1`
/// and `R1`, which step its pages), L3 `E` and R3 `O`. LB, RB, Start and
/// Back send nothing (Back is the PDA's own button).
pub const PDA_BUTTON_KEYS: [(Button, i32); 12] = [
    (Button::DpadUp, 38),
    (Button::DpadDown, 40),
    (Button::DpadLeft, 37),
    (Button::DpadRight, 39),
    (Button::Y, 36),
    (Button::A, 13),
    (Button::X, 8),
    (Button::B, 16),
    (Button::LeftTrigger, 81),
    (Button::LeftStick, 69),
    (Button::RightTrigger, 219),
    (Button::RightStick, 79),
];

/// The keys the sticks' pushes send the PDA's movies, by the same
/// handler: per stick its left, right, up and down, the left stick's the
/// letters A D W S and the right stick's `L`, `'`, `P` and `;`. When a
/// push counts isn't from the 360 code (its stick events come from
/// further up): past [`PUSH`], as the hijacks' pushes.
pub const PDA_STICK_KEYS: [[i32; 4]; 2] = [[65, 68, 87, 83], [76, 222, 80, 186]];

/// A key held this long (seconds) starts repeating
/// (`GuiMovie_UpdateKeyRepeat` 0x82384A60, 0x820DABDC).
pub const REPEAT_AFTER: f32 = 0.25;

/// The keys that repeat while held, as two axes each: the arrows (the
/// d-pad's: left 37, right 39; up 38, down 40) and the left stick's
/// letters (`A` 65, `D` 68; `W` 87, `S` 83). The right stick's letters
/// and the buttons don't repeat.
const REPEATING: [[i32; 2]; 4] = [[37, 39], [38, 40], [65, 68], [87, 83]];

/// The GUI layer's key repeat, from the 360 code. Its button handler
/// (0x82384E48) keeps one direction per axis: a press sets it (-1 or 1)
/// and zeroes the axis' clock; a release clears it only if it is that
/// direction's. Each frame after the queued presses (0x823847E0) the
/// repeat (0x82384A60) adds the frame's time to each held axis' clock
/// until it passes [`REPEAT_AFTER`]; from then on, every frame, it sends
/// that key up and down again (the movie's `Key` listener hears another
/// press each frame).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyRepeat {
    /// Per [`REPEATING`] axis: the direction held (-1, 0 or 1) and how
    /// long, seconds.
    axes: [(i8, f32); 4],
}

impl KeyRepeat {
    /// Takes this frame's key presses and releases (`keys`, Flash key
    /// codes, down or up) and the frame's `dt`; answers the repeats to
    /// send after them.
    pub fn step(&mut self, keys: &[(i32, bool)], dt: f32) -> Vec<(i32, bool)> {
        for &(code, down) in keys {
            for (axis, codes) in REPEATING.iter().enumerate() {
                let Some(way) = codes.iter().position(|&c| c == code) else {
                    continue;
                };
                let dir = if way == 0 { -1 } else { 1 };
                let (held, clock) = &mut self.axes[axis];
                if down {
                    *held = dir;
                    *clock = 0.0;
                } else if *held == dir {
                    *held = 0;
                    *clock = 0.0;
                }
            }
        }
        let mut out = Vec::new();
        for (axis, (held, clock)) in self.axes.iter_mut().enumerate() {
            if *held == 0 {
                continue;
            }
            if *clock <= REPEAT_AFTER {
                *clock += dt;
            } else {
                let code = REPEATING[axis][usize::from(*held > 0)];
                out.push((code, false));
                out.push((code, true));
            }
        }
        out
    }
}

/// A key the front end and the menus take from the pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    Enter,
    Escape,
    Up,
    Down,
    Left,
    Right,
}

/// The pad as last read, and what it holds down in [`Input`].
#[derive(Debug, Default)]
pub struct Pad {
    last: PadState,
    connected: bool,
    /// The actions its buttons hold, to let go when they're let go (or
    /// the layout changes under them).
    holding: Vec<(Button, Action)>,
    /// Sprint latched by L3.
    sprint: bool,
    /// The pause menu's pad options: its look speed, times
    /// [`LOOK_RATE`] (unset: 1), and the right stick's up and down
    /// swapped.
    pub look: Option<f64>,
    pub invert: bool,
    /// The camera sensitivity, 0..1 (the pause menu's 0 to 100 over 100;
    /// unset, 0.5, the 360's start value), and the on-foot camera's turn
    /// from the stick ([`m2_engine::pad_camera`]).
    pub sensitivity: Option<f32>,
    pub camera: m2_engine::pad_camera::LookCamera,
    /// A car's or a boat's chase camera's look ([`Mode::Car`]).
    pub car_camera: m2_engine::pad_camera::CarLook,
    /// A tank's: its seat's look tuning (set while she drives one with a
    /// `CameraTank`) and its state ([`Mode::Tank`]).
    pub tank_tuning: Option<m2_engine::pad_camera::TankLookTuning>,
    pub tank_camera: m2_engine::pad_camera::TankLook,
    /// The tank's drive axis now (A less X, not the left stick, 0x82430CD8;
    /// pushed, the camera lines up and its eased inputs go to 0,
    /// 0x824C8AD0), and its pitch at or past a limit last update (the eased pitch input to 0, 0x824C86E0).
    pub tank_drive: f32,
    pub tank_pitch_held: bool,
    /// An emplaced gun's: its turret camera's tuning while she mans one
    /// with a `CameraTurret`, and its state.
    pub turret_tuning: Option<m2_engine::pad_camera::TurretLookTuning>,
    pub turret_camera: m2_engine::pad_camera::TurretLook,
    /// The yaw and pitch (up positive) her turret camera's limits are
    /// about while she mans a gun or rides a seat with one
    /// ([`m2_engine::pad_camera::turret_base`]), and her view's yaw now.
    pub turret_base: Option<(f32, f32)>,
    pub yaw: f32,
    /// A helicopter's: its pilot camera's tuning while she flies one with
    /// a `CameraHelicopter`, and its state.
    pub heli_tuning: Option<m2_engine::pad_camera::HeliLookTuning>,
    pub heli_camera: m2_engine::pad_camera::HeliLook,
    /// She is aiming in: the camera's aimed presets.
    pub aiming: bool,
    /// The aim assist has someone in view to pull toward (0x824C42E0's
    /// candidates, [`crate::player::Player::look_targets`]): the base
    /// ramp's target ([`m2_engine::pad_camera::LookCamera::step`]).
    /// Inferred: that 0x824C5200's flag for the ramp is this.
    pub assist_target: bool,
    /// The held item's camera row ([`m2_engine::pad_camera::camera_row`]),
    /// and her pitch now, radians (the camera's 0..1 is found from it).
    pub camera_row: usize,
    pub pitch: f32,
    /// The controller the window's events report (Android's).
    pub events: Events,
    /// The on-screen pad (a phone without a controller), read with the
    /// controller's.
    pub touch: crate::touch::Touch,
    /// The pause menu's Vibration (`gameRumbleVar`): off, [`Pad::rumble`]
    /// shakes nothing.
    pub rumble_on: bool,
    /// The shakes going: seconds since each began and its length
    /// ([`Pad::rumble`]).
    shakes: Vec<(f64, f64)>,
    /// The left stick's pushes up and down step a menu as the d-pad
    /// does ([`Pad::stick_steps`]): set while a dialog box is up.
    pub stick_menu: bool,
    /// The scripts' transit map is up, for which a list stands in: Back,
    /// the PDA's own button, leaves it as B does (that it does on the 360
    /// is inferred).
    pub transit_map: bool,
    /// The PDA is open: the buttons and the sticks' pushes go to its
    /// movies as keys ([`Pad::pda_keys`], gathered in `pda_keys`) and
    /// not as menu keys.
    pub pda: bool,
    pub pda_keys: Vec<(i32, bool)>,
    /// The d-pad and bumper presses while it is open, for the console
    /// cheat codes ([`m2_game::console_cheats`]).
    pub pda_codes: Vec<m2_game::console_cheats::Button>,
    /// The held arrows' and left stick letters' repeat for the PDA's
    /// movies ([`KeyRepeat`]).
    pub repeat: KeyRepeat,
    /// The motors are running.
    motors: bool,
    /// The world is held: the pause menu, photo mode or a movie (Linux's
    /// motors rest under it).
    pub paused: bool,
    /// The joystick table, once it differs from the pad's own layout.
    pub table: Option<PadTable>,
    /// The joystick table waits for a button: none reaches the menus,
    /// and the next pressed is [`Pad::take_captured`]'s.
    pub capture: bool,
    captured: Option<Button>,
}

impl Pad {
    /// Shakes the player's pad for `seconds` (the rumble queue:
    /// `Pg.Rumble`, the hijack scripts' failed press; a fall's impact).
    pub fn rumble(&mut self, seconds: f64) {
        if self.rumble_on && seconds > 0.0 {
            self.shakes.push((0.0, seconds));
        }
    }

    /// The motors' speeds, left and right, for the next `dt` seconds.
    ///
    /// From the 360 code (the pad's rumble update 0x8226EB18, each shake
    /// made by 0x8226F070): every shake runs while its time is no more
    /// than its length, each motor by a curve of `t`, its time over its
    /// length, held to 0..1, the strongest of the shakes going taken:
    /// the left `t - t^2` (0 at either end, 0.25 halfway), the right
    /// `1 - t + t^2` (1 at either end, 0.75 halfway).
    fn shake(&mut self, dt: f64) -> [f32; 2] {
        if !self.rumble_on {
            self.shakes.clear();
        }
        let mut out = [0.0f32; 2];
        for (at, length) in &self.shakes {
            let t = (*at / *length) as f32;
            out[0] = out[0].max((t - t * t).clamp(0.0, 1.0));
            out[1] = out[1].max((1.0 - t + t * t).clamp(0.0, 1.0));
        }
        for s in &mut self.shakes {
            s.0 += dt;
        }
        self.shakes.retain(|s| s.0 <= s.1);
        out
    }
    /// Reads the pad and feeds `input` (a no-op without one). `mode`
    /// picks the layout; `dt` is the seconds since the last read. Answers
    /// the menu keys pressed since then ([`Pad::menu_keys`]).
    pub fn poll(&mut self, input: &mut Input, mode: Mode, dt: f64) -> Vec<MenuKey> {
        let driving = mode.driving();
        let state = m2_sys::xinput::poll().or_else(|| self.events.state());
        if state.is_some() != self.connected {
            self.connected = state.is_some();
            if self.connected {
                match m2_sys::xinput::name() {
                    Some(name) => eprintln!("pad: controller connected: {name}"),
                    None => eprintln!("pad: controller connected"),
                }
            } else {
                eprintln!("pad: controller disconnected");
            }
        }
        let mut s = state.unwrap_or_default();
        self.touch.set_layout(driving, self.pda || self.stick_menu);
        if self.touch.used {
            s = crate::touch::merge(s, self.touch.state());
            let (dx, dy) = self.touch.take_look();
            input.pad_look(dx, if self.invert { -dy } else { dy });
        }
        // evdev's motors lapse unless asked again (`m2_sys::evdev::rumble`).
        let every_frame = cfg!(target_os = "linux");
        let [left, right] = still_if(every_frame && self.paused, self.shake(dt));
        let on = left > 0.0 || right > 0.0;
        if self.connected && motors_due(on, self.motors, every_frame) {
            let took = m2_sys::xinput::vibrate(left, right);
            self.motors = on && took;
        }
        let keys = self.keys(&s, dt as f32);
        self.feed(input, s, mode, dt);
        // The touch controls' sprint is switched on, not held: she sprints
        // on foot whenever she moves while it is.
        if self.touch.sprint {
            let moving = s.left[0].hypot(s.left[1]) > 0.0;
            input.set_pad_hold(Action::Sprint, !driving && moving);
        }
        keys
    }

    /// The menu keys reading `s` presses, the stick's steps too while a
    /// dialog box is up; while the PDA is open, none: its keys are
    /// gathered in `pda_keys` instead.
    pub(crate) fn keys(&mut self, s: &PadState, dt: f32) -> Vec<MenuKey> {
        if self.capture {
            if self.captured.is_none() {
                self.captured = Self::pressed(&self.last, s);
            }
            return Vec::new();
        }
        if !self.pda {
            self.repeat = KeyRepeat::default();
        }
        if self.pda {
            let pda = Self::pda_keys(&self.last, s);
            let again = self.repeat.step(&pda, dt);
            self.pda_keys.extend(pda);
            self.pda_keys.extend(again);
            self.pda_codes.extend(Self::pda_codes(&self.last, s));
            return Vec::new();
        }
        let mut keys = Self::menu_keys(&self.last, s);
        if self.stick_menu {
            keys.extend(Self::stick_steps(&self.last, s));
        }
        if self.transit_map
            && Button::Back.held(s)
            && !Button::Back.held(&self.last)
            && !keys.contains(&MenuKey::Escape)
        {
            keys.push(MenuKey::Escape);
        }
        keys
    }

    /// The first button going down from `before` to `now`.
    pub fn pressed(before: &PadState, now: &PadState) -> Option<Button> {
        Button::ALL
            .into_iter()
            .find(|b| b.held(now) && !b.held(before))
    }

    /// The button the joystick table waited for, once pressed.
    pub fn take_captured(&mut self) -> Option<Button> {
        let b = self.captured.take();
        if b.is_some() {
            self.capture = false;
        }
        b
    }

    /// Whether a pad is there.
    pub fn connected(&self) -> bool {
        self.connected
    }

    /// The buttons held now as the joystick screen shows them, empty for
    /// none (its `LTIJoystickBtnsDown`).
    pub fn held_text(&self) -> String {
        Button::ALL
            .into_iter()
            .filter(|b| b.held(&self.last))
            .map(Button::name)
            .collect::<Vec<_>>()
            .join(" + ")
    }

    /// The right stick as last read (x right, y up).
    pub fn right_stick(&self) -> [f32; 2] {
        self.last.right
    }

    /// The tank she drives, before a reading: its seat camera's look (none:
    /// no tank), and what reaches that look (0x824C8AD0): the drive axis its
    /// camera heard of last tick and the hold at `player`'s pitch limits.
    pub fn drives_tank(
        &mut self,
        look: Option<m2_engine::pad_camera::TankLookTuning>,
        drive: crate::drive_controls::CameraDrive,
        player: Option<&mut crate::player::Player>,
    ) {
        if look != self.tank_tuning {
            self.tank_camera = Default::default();
        }
        self.tank_tuning = look;
        self.tank_drive = look.map_or(0.0, |_| drive.axis());
        if let Some(p) = player {
            self.tank_pitch_held |= std::mem::take(&mut p.tank_pitch_held);
        }
    }

    /// Feeds one reading `s` to `input`.
    pub fn feed(&mut self, input: &mut Input, s: PadState, mode: Mode, dt: f64) {
        let driving = mode.driving();
        let base = mode.layout();
        let layout = self.table.map_or_else(|| base.to_vec(), |t| t.layout(base));
        let sprint = self
            .table
            .map_or(Some(Button::LeftStick), |t| t.sprint())
            .filter(|b| b.held(&s) && !b.held(&self.last));
        // A resting stick's raw axes are seldom quite 0: not a use of it.
        let used = PadState {
            left_raw: [0.0; 2],
            ..s
        };
        let active = used != PadState::default();
        if active && !input.pad() {
            input.set_pad(true);
        }
        // Let go of what's no longer held, or no longer in the layout.
        self.holding.retain(|&(b, a)| {
            let keep = b.held(&s) && (layout.contains(&(b, a)) || HIJACK.contains(&(b, a)));
            if !keep {
                input.button(a, false);
            }
            keep
        });
        for &(b, a) in layout.iter().chain(HIJACK) {
            if b.held(&s) && !b.held(&self.last) && !self.holding.contains(&(b, a)) {
                input.button(a, true);
                self.holding.push((b, a));
            }
        }
        let drives = |a| i8::from(self.holding.iter().any(|&(_, h)| h == a));
        input.pad_pedals = f32::from(drives(Action::MoveForward) - drives(Action::MoveBack));
        input.heli_turn = 0.0;
        input.set_tank_stick(None);
        input.car_steer =
            (mode == Mode::Car).then(|| crate::car_pad::steer(s.left_raw[0], s.left_raw[1]));
        // Sprint: L3 latches it on foot, until the stick rests.
        let [lx, ly] = s.left;
        let tilt = lx.hypot(ly);
        if driving || tilt == 0.0 {
            self.sprint = false;
        } else if sprint.is_some() {
            self.sprint = !self.sprint;
        }
        input.set_pad_hold(Action::Sprint, self.sprint);
        input.set_pad_hold(Action::Walk, !driving && tilt > 0.0 && tilt < 0.5);
        // The stick: steering only in a car (A and X are the pedals),
        // except with the PDA open, whose map it moves both ways
        // (playtest: in a car the map would not go up or down); a tank
        // and a helicopter go by it both ways (playtest 2026-11-14: the
        // cheat's tank and helicopters would not move on the stick).
        input.set_stick(if !mode.stick_both_ways() && !self.pda {
            [lx, 0.0]
        } else {
            [lx, ly]
        });
        for (action, push) in [
            (Action::MoveLeft, -lx),
            (Action::MoveRight, lx),
            (Action::MoveForward, ly),
            (Action::MoveBack, -ly),
        ] {
            input.set_stick_push(action, push > PUSH);
        }
        // The stick's length the aim assist reads on foot (0x824C5098).
        input.look_stick = if mode == Mode::OnFoot && self.turret_tuning.is_none() {
            let [x, y] = s.right_raw;
            let [x, y] = m2_engine::pad_camera::stick(x, y);
            x.hypot(y)
        } else {
            0.0
        };
        // Look. On foot as the 360's camera turns ([`look_on_foot`]);
        // elsewhere squared, so small pushes aim finely.
        if let Some(t) = self.turret_tuning {
            // Manning a gun, or driving from a seat that aims one (the
            // M113 AA's), as the 360's turret camera turns
            // ([`m2_engine::pad_camera::TurretLook`]); at a limit, pushing
            // on drops its eased value first.
            use m2_engine::pad_camera as cam;
            let [x, y] = s.right_raw;
            let y = if self.invert { -y } else { y };
            let stick = cam::stick(x, y);
            if let Some(base) = self.turret_base {
                let yaw_at = cam::turret_at(self.yaw, base.0, t.yaw);
                let pitch_at = cam::turret_at(self.pitch, base.1, t.pitch_up());
                self.turret_camera.hold(stick, yaw_at, pitch_at);
            }
            let (yaw, pitch) = self.turret_camera.step(stick, &t, dt as f32);
            input.pad_turn(f64::from(yaw), f64::from(pitch));
        } else if mode == Mode::OnFoot {
            let (yaw, pitch) = self.look_on_foot(&s, dt as f32);
            input.pad_turn(yaw, pitch);
        } else if let (Mode::Helicopter, Some(t)) = (mode, self.heli_tuning) {
            // As the 360's helicopter camera: pitch only, slowed into its
            // limits ([`m2_engine::pad_camera::HeliLook`]). The stick's
            // across turns the helicopter (0x824307C0), and the view by it.
            let [x, y] = s.right_raw;
            let y = if self.invert { -y } else { y };
            let stick = m2_engine::pad_camera::stick(x, y);
            input.heli_turn = stick[0];
            let pitch = self.heli_camera.step(stick, self.pitch, &t, dt as f32);
            self.pitch += pitch;
            input.pad_turn(0.0, f64::from(pitch));
        } else if let (Mode::Tank | Mode::Car, Some(t)) = (mode, self.tank_tuning) {
            // As the 360's tank camera turns: its seat's speeds and
            // inertia, linear ([`m2_engine::pad_camera::TankLook`]). By the
            // seat's camera, not by what it drives
            // ([`crate::drive_controls::tank_look`]).
            let [x, y] = s.right_raw;
            let y = if self.invert { -y } else { y };
            let stick = m2_engine::pad_camera::stick(x, y);
            // Driving on A or X, or R3's camera reset (posted as it is let
            // go, 0x8242E7A0; here as it is pressed), lines it up.
            let reset = Button::RightStick.held(&s) && !Button::RightStick.held(&self.last);
            if reset || self.tank_drive * self.tank_drive >= m2_engine::pad_camera::TANK_DRIVE_HELD
            {
                self.tank_camera.line_up();
            }
            if std::mem::take(&mut self.tank_pitch_held) {
                self.tank_camera.pitch.value = 0.0;
            }
            let (yaw, pitch) = self.tank_camera.step(stick, &t, dt as f32);
            input.pad_turn(f64::from(yaw), f64::from(pitch));
            input.set_tank_stick(Some([
                self.tank_camera.yaw.value,
                self.tank_camera.pitch.value,
                stick[1],
            ]));
        } else if mode == Mode::Car {
            // As the 360's car camera turns: the camera's own dead zone,
            // eased, linear ([`m2_engine::pad_camera::CarLook`]).
            let [x, y] = s.right_raw;
            let y = if self.invert { -y } else { y };
            let stick = m2_engine::pad_camera::stick(x, y);
            let (yaw, pitch) = self.car_camera.step(stick, dt as f32);
            input.pad_turn(f64::from(yaw), f64::from(pitch));
        } else {
            let [rx, ry] = s.right;
            let ry = if self.invert { -ry } else { ry };
            let curve = |v: f32| f64::from(v * v.abs());
            let rate = LOOK_RATE * self.look.unwrap_or(1.0);
            input.pad_look(curve(rx) * rate * dt, -curve(ry) * rate * dt);
        }
        self.last = s;
    }

    /// The on-foot camera's turn for a step of `dt` seconds with the pad
    /// at `s`: yaw radians (towards the stick's right) and pitch radians
    /// (up), as the 360's camera turns ([`m2_engine::pad_camera`]): its
    /// own dead zone from the raw stick, its curves, inertia and rates,
    /// at the camera sensitivity times the held item's row (row 0:
    /// most items; the rows by item are not ported).
    fn look_on_foot(&mut self, s: &PadState, dt: f32) -> (f64, f64) {
        use m2_engine::pad_camera as cam;
        let [x, y] = s.right_raw;
        let y = if self.invert { -y } else { y };
        let sens = self.sensitivity.unwrap_or(0.5);
        let (yaw, step) = self.camera.step(
            cam::stick(x, y),
            sens,
            self.camera_row,
            self.aiming,
            self.assist_target,
            dt,
        );
        // The camera's 0..1 moved, through its offsets' angles.
        if step == 0.0 {
            return (f64::from(yaw), 0.0);
        }
        let offsets = if self.aiming {
            &cam::AIMING
        } else {
            &cam::STANDING
        };
        let t = (cam::t_at(self.pitch, offsets) + step).clamp(0.0, 1.0);
        let pitch = cam::pitch_at(t, offsets) - self.pitch;
        self.pitch += pitch;
        (f64::from(yaw), f64::from(pitch))
    }

    /// Up and down as the left stick is pushed past half way that way
    /// going from `before` to `now`, once a push (a dialog box's
    /// `_HandleInputEvent` steps on the stick as on the d-pad; the half
    /// way is the hijacks' push, [`PUSH`]).
    pub fn stick_steps(before: &PadState, now: &PadState) -> Vec<MenuKey> {
        let (was, is) = (before.left[1], now.left[1]);
        let mut out = Vec::new();
        if is > PUSH && was <= PUSH {
            out.push(MenuKey::Up);
        }
        if is < -PUSH && was >= -PUSH {
            out.push(MenuKey::Down);
        }
        out
    }

    /// The keys the PDA's movies hear going from reading `before` to
    /// `now` (Flash key codes, down or up): [`PDA_BUTTON_KEYS`] as their
    /// buttons go down and come up, then [`PDA_STICK_KEYS`] as the
    /// sticks are pushed past [`PUSH`] and let back.
    pub fn pda_keys(before: &PadState, now: &PadState) -> Vec<(i32, bool)> {
        let mut out = Vec::new();
        for (b, code) in PDA_BUTTON_KEYS {
            if b.held(now) != b.held(before) {
                out.push((code, b.held(now)));
            }
        }
        let pushes = |s: &PadState| {
            [s.left, s.right].map(|[x, y]| [-x > PUSH, x > PUSH, y > PUSH, -y > PUSH])
        };
        let (was, is) = (pushes(before), pushes(now));
        for (stick, codes) in PDA_STICK_KEYS.iter().enumerate() {
            for (way, &code) in codes.iter().enumerate() {
                if is[stick][way] != was[stick][way] {
                    out.push((code, is[stick][way]));
                }
            }
        }
        out
    }

    /// The cheat codes' buttons pressed going from reading `before` to
    /// `now`.
    fn pda_codes(
        before: &PadState,
        now: &PadState,
    ) -> impl Iterator<Item = m2_game::console_cheats::Button> {
        use m2_game::console_cheats::Button as B;
        [
            (Button::DpadUp, B::Up),
            (Button::DpadDown, B::Down),
            (Button::DpadLeft, B::Left),
            (Button::DpadRight, B::Right),
            (Button::LeftBumper, B::LeftBumper),
            (Button::RightBumper, B::RightBumper),
        ]
        .into_iter()
        .filter(|(b, _)| b.held(now) && !b.held(before))
        .map(|(_, code)| code)
    }

    /// The menu keys pressed going from reading `before` to `now`: what
    /// the front end and the menus take.
    pub fn menu_keys(before: &PadState, now: &PadState) -> Vec<MenuKey> {
        [
            (Button::A, MenuKey::Enter),
            (Button::B, MenuKey::Escape),
            (Button::DpadUp, MenuKey::Up),
            (Button::DpadDown, MenuKey::Down),
            (Button::DpadLeft, MenuKey::Left),
            (Button::DpadRight, MenuKey::Right),
        ]
        .into_iter()
        .filter(|(b, _)| b.held(now) && !b.held(before))
        .map(|(_, k)| k)
        .collect()
    }
}

/// Android's `MotionEvent.AXIS_*` numbers the pad reads.
mod axis {
    pub const X: u32 = 0;
    pub const Y: u32 = 1;
    pub const Z: u32 = 11;
    pub const RZ: u32 = 14;
    pub const HAT_X: u32 = 15;
    pub const HAT_Y: u32 = 16;
    pub const LTRIGGER: u32 = 17;
    pub const RTRIGGER: u32 = 18;
    pub const GAS: u32 = 22;
    pub const BRAKE: u32 = 23;
    /// One past the highest.
    pub const COUNT: usize = 24;
}

/// Android's `KeyEvent.KEYCODE_BUTTON_*` numbers, with the XInput bit each
/// stands for (`None`: the digital triggers, L2 and R2).
const KEYS: [(u32, Option<u16>); 12] = [
    (96, Some(xb::A)),
    (97, Some(xb::B)),
    (99, Some(xb::X)),
    (100, Some(xb::Y)),
    (102, Some(xb::LEFT_SHOULDER)),
    (103, Some(xb::RIGHT_SHOULDER)),
    (104, None),
    (105, None),
    (106, Some(xb::LEFT_THUMB)),
    (107, Some(xb::RIGHT_THUMB)),
    (108, Some(xb::START)),
    (109, Some(xb::BACK)),
];
const KEY_L2: u32 = 104;
/// Android's guide button (the Xbox button): taken, so the phone doesn't
/// act on it, and otherwise unused, as on the PC.
const KEY_MODE: u32 = 110;

/// The motors' speeds, or none when they are to rest.
fn still_if(rest: bool, speeds: [f32; 2]) -> [f32; 2] {
    if rest { [0.0; 2] } else { speeds }
}

/// Whether the motors are to be told their speeds: as they start and stop,
/// and every frame they run where `every_frame`.
fn motors_due(on: bool, running: bool, every_frame: bool) -> bool {
    on != running || (every_frame && on)
}

/// A controller reported as window events (Android's): its buttons as
/// they go down and up, and its axes as they move.
#[derive(Debug, Default)]
pub struct Events {
    /// Any of its events seen: a controller is there.
    seen: bool,
    buttons: u16,
    /// L2 and R2 as buttons, for pads whose triggers have no axis.
    digital_triggers: [bool; 2],
    axes: [f32; axis::COUNT],
}

impl Events {
    /// A key event with Android key code `code`: true when it is the
    /// pad's (and so taken).
    pub fn key(&mut self, code: u32, pressed: bool) -> bool {
        if code == KEY_MODE {
            self.seen = true;
            return true;
        }
        let Some(&(_, bit)) = KEYS.iter().find(|(c, _)| *c == code) else {
            return false;
        };
        self.seen = true;
        match bit {
            Some(bit) if pressed => self.buttons |= bit,
            Some(bit) => self.buttons &= !bit,
            None => self.digital_triggers[usize::from(code != KEY_L2)] = pressed,
        }
        true
    }

    /// Axis `id` (Android's number) moved to `value`.
    pub fn axis(&mut self, id: u32, value: f32) {
        if let Some(slot) = self.axes.get_mut(id as usize) {
            *slot = value;
            self.seen = true;
        }
    }

    /// The pad as the events left it, in XInput's terms (the same dead
    /// zones and trigger threshold); `None` before any event.
    pub fn state(&self) -> Option<PadState> {
        if !self.seen {
            return None;
        }
        let a = |id: u32| self.axes[id as usize];
        // Android's sticks are -1..=1 with down positive; XInput's raw
        // axes are -32768..=32767 with up positive.
        let raw = |v: f32| (v.clamp(-1.0, 1.0) * 32767.0) as i16;
        let stick = |x: u32, y: u32, dead| m2_sys::xinput::stick(raw(a(x)), raw(-a(y)), dead);
        let trigger = |analog: f32, digital: bool| {
            if digital {
                1.0
            } else {
                m2_sys::xinput::trigger((analog.clamp(0.0, 1.0) * 255.0) as u8)
            }
        };
        let mut buttons = self.buttons;
        for (held, bit) in [
            (a(axis::HAT_Y) < -0.5, xb::DPAD_UP),
            (a(axis::HAT_Y) > 0.5, xb::DPAD_DOWN),
            (a(axis::HAT_X) < -0.5, xb::DPAD_LEFT),
            (a(axis::HAT_X) > 0.5, xb::DPAD_RIGHT),
        ] {
            if held {
                buttons |= bit;
            }
        }
        Some(PadState {
            buttons,
            left: stick(axis::X, axis::Y, LEFT_DEAD_ZONE),
            right: stick(axis::Z, axis::RZ, RIGHT_DEAD_ZONE),
            left_raw: [
                f32::from(raw(a(axis::X))) / 32767.0,
                f32::from(raw(-a(axis::Y))) / 32767.0,
            ],
            right_raw: [
                f32::from(raw(a(axis::Z))) / 32767.0,
                f32::from(raw(-a(axis::RZ))) / 32767.0,
            ],
            left_trigger: trigger(
                a(axis::LTRIGGER).max(a(axis::BRAKE)),
                self.digital_triggers[0],
            ),
            right_trigger: trigger(
                a(axis::RTRIGGER).max(a(axis::GAS)),
                self.digital_triggers[1],
            ),
        })
    }
}

/// The actions the pad reaches in a layout.
#[cfg(test)]
fn reached(layout: &[(Button, Action)]) -> Vec<Action> {
    let mut out: Vec<Action> = layout.iter().chain(HIJACK).map(|&(_, a)| a).collect();
    // The left stick moves (steers), the right looks; L3 sprints.
    out.extend([
        Action::MoveLeft,
        Action::MoveRight,
        Action::MoveForward,
        Action::MoveBack,
        Action::Sprint,
        Action::Walk,
    ]);
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scripts_shake_runs_its_seconds_and_only_with_vibration_on() {
        let mut p = Pad::default();
        p.rumble(1.0);
        assert_eq!(p.shake(0.1), [0.0; 2]);
        p.rumble_on = true;
        // A deadly fall's second: the left motor rises to a quarter
        // halfway and falls off, the right runs full at the ends and
        // three quarters halfway; then it is over.
        p.rumble(1.0);
        assert_eq!(p.shake(0.5), [0.0, 1.0]);
        assert_eq!(p.shake(0.5), [0.25, 0.75]);
        assert_eq!(p.shake(0.5), [0.0, 1.0]);
        assert_eq!(p.shake(0.5), [0.0; 2]);
        // Two at once: the strongest of each.
        p.rumble(1.0);
        p.rumble(0.15);
        assert_eq!(p.shake(0.5), [0.0, 1.0]);
        assert_eq!(p.shake(0.1), [0.25, 0.75]);
        p.rumble(1.0);
        p.rumble_on = false;
        assert_eq!(p.shake(0.1), [0.0; 2]);
    }

    #[test]
    fn motors_are_told_each_change_and_every_frame_where_they_lapse() {
        for every_frame in [false, true] {
            assert!(motors_due(true, false, every_frame));
            assert!(motors_due(false, true, every_frame));
            assert!(!motors_due(false, false, every_frame));
            assert_eq!(motors_due(true, true, every_frame), every_frame);
        }
        assert_eq!(still_if(false, [0.25, 0.75]), [0.25, 0.75]);
        assert_eq!(still_if(true, [0.25, 0.75]), [0.0; 2]);
    }

    fn press(buttons: u16) -> PadState {
        PadState {
            buttons,
            ..PadState::default()
        }
    }

    #[test]
    fn in_a_vehicle_y_only_gets_out_and_the_d_pad_shows_the_counters() {
        // The 360's vehicle input (0x8242E7A0): Y (the action button)
        // sends an exit only; the d-pad's up and down send
        // `ShowAllCounters`. No button moves her to another seat.
        for layout in [DRIVING, TANK, HELICOPTER] {
            let on = |b: Button| -> Vec<Action> {
                layout
                    .iter()
                    .filter(|&&(x, _)| x == b)
                    .map(|&(_, a)| a)
                    .collect()
            };
            assert_eq!(on(Button::Y), [Action::Use]);
            assert_eq!(on(Button::DpadUp), [Action::Seat]);
            assert_eq!(on(Button::DpadDown), [Action::Seat]);
        }
    }

    #[test]
    fn the_layouts_reach_every_action_play_reads() {
        // What play reads ([`crate::player::Intent`], the pause and the
        // hijacks); the free camera's and the developer's keys aside.
        let play = [
            Action::MoveForward,
            Action::MoveBack,
            Action::MoveLeft,
            Action::MoveRight,
            Action::MoveUp,
            Action::MoveDown,
            Action::Sprint,
            Action::Walk,
            Action::Use,
            Action::Reload,
            Action::Fire,
            Action::Aim,
            Action::Binoculars,
            Action::Throw,
            Action::Explosive,
            Action::Detonate,
            Action::Seat,
            Action::Melee,
            Action::SwitchWeapon,
            Action::Support,
            Action::SupportDown,
            Action::Pda,
            Action::Quit,
            Action::PadY,
            Action::PadA,
            Action::PadX,
            Action::PadB,
        ];
        let mut all = reached(ON_FOOT);
        all.extend(reached(DRIVING));
        all.extend(reached(TANK));
        all.extend(reached(HELICOPTER));
        // Nothing rights a vehicle.
        assert!(!all.contains(&Action::Reset));
        let missing: Vec<_> = play.iter().filter(|a| !all.contains(a)).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    /// At a Piranha's wheel the left bumper is the scripts' `lbutton`,
    /// once a press (its jet boost, GurCon003).
    #[test]
    fn the_left_bumper_reaches_the_scripts_at_a_boats_wheel() {
        let mut pad = Pad::default();
        let mut input = Input::default();
        assert_eq!(input.script_button(), None);
        pad.feed(&mut input, press(xb::LEFT_SHOULDER), Mode::Car, 0.016);
        assert_eq!(input.script_button(), Some("lbutton"));
        // Play takes the press; held on, it is no new one.
        assert!(input.take_pressed(Action::Throw));
        pad.feed(&mut input, press(xb::LEFT_SHOULDER), Mode::Car, 0.016);
        assert_eq!(input.script_button(), None);
    }

    #[test]
    fn buttons_press_and_let_go_their_actions() {
        let mut pad = Pad::default();
        let mut input = Input::default();
        pad.feed(&mut input, press(xb::A | xb::X), Mode::OnFoot, 0.016);
        assert!(input.pad());
        assert!(input.take_pressed(Action::MoveUp));
        assert!(input.take_pressed(Action::Reload));
        // A is the hijack's too.
        assert!(input.take_pressed(Action::PadA));
        assert!(input.held(Action::MoveUp));
        pad.feed(&mut input, press(xb::X), Mode::OnFoot, 0.016);
        assert!(!input.held(Action::MoveUp));
        assert!(!input.take_pressed(Action::Reload), "one press");
        // Into a car with X held: X's on-foot reload is let go; the
        // reverse waits for the next press.
        pad.feed(&mut input, press(xb::X), Mode::Car, 0.016);
        assert!(!input.held(Action::Reload));
        assert!(!input.held(Action::MoveBack));
        pad.feed(&mut input, PadState::default(), Mode::Car, 0.016);
        pad.feed(&mut input, press(xb::X), Mode::Car, 0.016);
        assert!(input.held(Action::MoveBack));
    }

    #[test]
    fn a_resting_sticks_drift_is_not_a_use_of_the_pad() {
        let mut pad = Pad::default();
        let mut input = Input::default();
        let drift = PadState {
            left_raw: [0.03, -0.02],
            ..PadState::default()
        };
        pad.feed(&mut input, drift, Mode::Car, 0.016);
        assert!(!input.pad());
        assert_eq!(input.steering(), Some(0.0));
    }

    #[test]
    fn in_a_car_the_stick_steers_but_moves_the_open_pda_both_ways() {
        let mut pad = Pad::default();
        let mut input = Input::default();
        let up_left = PadState {
            left: [-0.5, 0.9],
            ..PadState::default()
        };
        pad.feed(&mut input, up_left, Mode::Car, 0.016);
        assert_eq!(input.stick(), [-0.5, 0.0]);
        pad.pda = true;
        pad.feed(&mut input, up_left, Mode::Car, 0.016);
        assert_eq!(input.stick(), [-0.5, 0.9]);
    }

    #[test]
    fn a_tank_and_a_helicopter_go_by_the_stick_both_ways() {
        // Playtest 2026-11-14: in the cheat's tank and helicopters the
        // stick's push ahead did nothing (`tControlMap.tank`'s `Move`).
        let up_left = PadState {
            left: [-0.5, 0.9],
            ..PadState::default()
        };
        for mode in [Mode::Tank, Mode::Helicopter, Mode::OnFoot] {
            let mut pad = Pad::default();
            let mut input = Input::default();
            pad.feed(&mut input, up_left, mode, 0.016);
            assert_eq!(input.stick(), [-0.5, 0.9], "{mode:?}");
        }
        assert_eq!(Mode::of_vehicle(true, false), Mode::Helicopter);
        assert_eq!(Mode::of_vehicle(false, true), Mode::Tank);
        assert_eq!(Mode::of_vehicle(false, false), Mode::Car);
    }

    #[test]
    fn a_helicopter_climbs_on_a_and_lb_and_comes_down_on_x_and_lt() {
        // 0x824307C0: climb = (LB - LT) + (A - X).
        let mut pad = Pad::default();
        let mut input = Input::default();
        pad.feed(&mut input, press(xb::A), Mode::Helicopter, 0.016);
        assert!(input.held(Action::MoveUp));
        assert!(!input.held(Action::MoveForward), "A is no throttle here");
        pad.feed(
            &mut input,
            press(xb::LEFT_SHOULDER),
            Mode::Helicopter,
            0.016,
        );
        assert!(input.held(Action::MoveUp));
        pad.feed(&mut input, press(xb::X), Mode::Helicopter, 0.016);
        assert!(input.held(Action::Reload) && !input.held(Action::MoveUp));
        assert!(!input.held(Action::MoveBack));
        let lt = PadState {
            left_trigger: 1.0,
            ..PadState::default()
        };
        pad.feed(&mut input, lt, Mode::Helicopter, 0.016);
        assert!(input.held(Action::Reload));
    }

    #[test]
    fn b_honks_in_every_vehicle_and_r3_rights_none() {
        // `Call_Allies` on B (`[honk]`); R3 is the layouts' camera reset.
        for mode in [Mode::Car, Mode::Tank, Mode::Helicopter] {
            let mut pad = Pad::default();
            let mut input = Input::default();
            pad.feed(&mut input, press(xb::B), mode, 0.016);
            assert!(input.held(Action::Melee), "{mode:?}");
            pad.feed(&mut input, press(xb::RIGHT_THUMB), mode, 0.016);
            assert!(!input.take_pressed(Action::Reset), "{mode:?}");
        }
        // A tank has no handbrake on LT.
        let mut pad = Pad::default();
        let mut input = Input::default();
        let lt = PadState {
            left_trigger: 1.0,
            ..PadState::default()
        };
        pad.feed(&mut input, lt, Mode::Tank, 0.016);
        assert!(!input.held(Action::MoveUp));
    }

    #[test]
    fn triggers_fire_and_crouch_past_half_way() {
        let mut pad = Pad::default();
        let mut input = Input::default();
        let s = PadState {
            right_trigger: 0.8,
            left_trigger: 0.3,
            ..PadState::default()
        };
        pad.feed(&mut input, s, Mode::OnFoot, 0.016);
        assert!(input.held(Action::Fire));
        assert!(!input.held(Action::MoveDown));
        // Driving, the left trigger is the handbrake.
        let s = PadState {
            left_trigger: 1.0,
            ..PadState::default()
        };
        pad.feed(&mut input, s, Mode::Car, 0.016);
        assert!(input.held(Action::MoveUp));
        assert!(!input.held(Action::Fire));
    }

    #[test]
    fn sticks_move_look_and_push() {
        let mut pad = Pad::default();
        let mut input = Input::default();
        let s = PadState {
            left: [0.0, 1.0],
            right: [0.5, 0.0],
            ..PadState::default()
        };
        pad.feed(&mut input, s, Mode::OnFoot, 0.5);
        assert_eq!(input.axis(Action::MoveBack, Action::MoveForward), 1.0);
        assert!(input.held(Action::MoveForward), "a push");
        assert!(
            input.take_pressed(Action::MoveForward),
            "the hijack's press"
        );
        // On foot the right stick is the 360's camera's: the raw stick,
        // inside its dead zone nothing, past it a turn right.
        assert_eq!(input.take_pad_look(), (0.0, 0.0));
        assert_eq!(input.take_pad_turn(), (0.0, 0.0));
        let right = PadState {
            right_raw: [1.0, 0.0],
            ..PadState::default()
        };
        pad.feed(&mut input, right, Mode::OnFoot, 1.0 / 60.0);
        let (yaw, pitch) = input.take_pad_turn();
        assert!(yaw > 0.0 && pitch == 0.0, "{yaw} {pitch}");
        // Inverted, the stick's up turns the view down.
        pad.invert = true;
        let up = PadState {
            right_raw: [0.0, 1.0],
            ..PadState::default()
        };
        pad.camera = Default::default();
        pad.feed(&mut input, up, Mode::OnFoot, 1.0 / 60.0);
        let (_, pitch) = input.take_pad_turn();
        assert!(pitch < 0.0, "{pitch}");
        pad.invert = false;
        // At a car's wheel the stick is the 360's car camera's: eased,
        // linear, past its dead zone, a turn right.
        let right = PadState {
            right_raw: [1.0, 0.0],
            ..PadState::default()
        };
        pad.feed(&mut input, right, Mode::Car, 1.0 / 60.0);
        let (yaw, pitch) = input.take_pad_turn();
        assert!(yaw > 0.0 && pitch == 0.0, "{yaw} {pitch}");
        assert_eq!(input.take_pad_look(), (0.0, 0.0));
        // In a tank (and a helicopter) the stick turns as before:
        // squared, times the pause menu's look speed.
        let s = PadState {
            right: [0.5, 0.0],
            ..PadState::default()
        };
        pad.feed(&mut input, s, Mode::Tank, 0.5);
        let (dx, dy) = input.take_pad_look();
        assert!((dx - 0.25 * LOOK_RATE * 0.5).abs() < 1e-9 && dy == 0.0);
        pad.look = Some(2.0);
        pad.feed(&mut input, s, Mode::Tank, 0.5);
        let (dx, _) = input.take_pad_look();
        assert!((dx - 0.25 * LOOK_RATE).abs() < 1e-9, "{dx}");
        pad.look = None;
        // Half way or less walks.
        let s = PadState {
            left: [0.3, 0.0],
            ..PadState::default()
        };
        pad.feed(&mut input, s, Mode::OnFoot, 0.016);
        assert!(input.held(Action::Walk));
        assert!((input.axis(Action::MoveLeft, Action::MoveRight) - 0.3).abs() < 1e-6);
        // In a car the stick only steers.
        let s = PadState {
            left: [0.0, 1.0],
            ..PadState::default()
        };
        pad.feed(&mut input, s, Mode::Car, 0.016);
        assert_eq!(input.axis(Action::MoveBack, Action::MoveForward), 0.0);
    }

    /// Playtest: at full lock the pedals stay whole (they used to share
    /// one push with the steering, 0.71 each, too little for reverse);
    /// on foot a diagonal is still no faster than straight.
    #[test]
    fn the_pedals_dont_share_a_push_with_the_steering() {
        let config = crate::config::CameraConfig::default();
        let mut pad = Pad::default();
        let mut input = Input::default();
        let lock = |buttons| PadState {
            buttons,
            left: [-1.0, -0.3],
            ..PadState::default()
        };
        pad.feed(&mut input, lock(xb::X), Mode::Car, 0.016);
        let i = crate::player::Intent::from_input(&mut input, &config, false);
        assert_eq!(i.movement, m2_math::glam::Vec2::new(-1.0, -1.0));
        pad.feed(&mut input, lock(xb::A), Mode::Car, 0.016);
        let i = crate::player::Intent::from_input(&mut input, &config, false);
        assert_eq!(i.movement, m2_math::glam::Vec2::new(-1.0, 1.0));
        let s = PadState {
            left: [1.0, 1.0],
            ..PadState::default()
        };
        pad.feed(&mut input, s, Mode::OnFoot, 0.016);
        let i = crate::player::Intent::from_input(&mut input, &config, false);
        assert!((i.walking().length() - 1.0).abs() < 1e-6);
    }

    /// Playtest: in Fiona's contract menu the stick steps the box, once a
    /// push, up and down.
    #[test]
    fn the_stick_steps_a_dialog_box_once_a_push() {
        let at = |y| PadState {
            left: [0.0, y],
            ..PadState::default()
        };
        assert_eq!(Pad::stick_steps(&at(0.0), &at(0.9)), [MenuKey::Up]);
        assert!(Pad::stick_steps(&at(0.9), &at(1.0)).is_empty(), "held");
        assert!(Pad::stick_steps(&at(0.0), &at(0.3)).is_empty(), "a nudge");
        assert_eq!(Pad::stick_steps(&at(0.9), &at(-0.8)), [MenuKey::Down]);
        // Polled with it set, the push comes with the menu keys.
        let mut pad = Pad {
            stick_menu: true,
            ..Pad::default()
        };
        let mut input = Input::default();
        pad.feed(&mut input, at(0.0), Mode::OnFoot, 0.016);
        assert_eq!(Pad::stick_steps(&pad.last, &at(-0.9)), [MenuKey::Down]);
    }

    #[test]
    fn l3_latches_sprint_until_the_stick_rests() {
        let mut pad = Pad::default();
        let mut input = Input::default();
        let push = |buttons| PadState {
            buttons,
            left: [0.0, 1.0],
            ..PadState::default()
        };
        pad.feed(&mut input, push(xb::LEFT_THUMB), Mode::OnFoot, 0.016);
        pad.feed(&mut input, push(0), Mode::OnFoot, 0.016);
        assert!(input.held(Action::Sprint));
        pad.feed(&mut input, PadState::default(), Mode::OnFoot, 0.016);
        assert!(!input.held(Action::Sprint));
    }

    // Back leaves the transit map, once a press, and is no menu key
    // otherwise (the HQ's boxes, the menus).
    #[test]
    fn back_leaves_the_transit_map_and_no_other_box() {
        let mut pad = Pad {
            stick_menu: true,
            ..Pad::default()
        };
        assert!(pad.keys(&press(xb::BACK), 0.016).is_empty());
        pad.transit_map = true;
        assert_eq!(pad.keys(&press(xb::BACK), 0.016), [MenuKey::Escape]);
        assert_eq!(
            pad.keys(&press(xb::BACK | xb::B), 0.016),
            [MenuKey::Escape],
            "both at once leave it once"
        );
        let mut input = Input::default();
        pad.feed(&mut input, press(xb::BACK), Mode::OnFoot, 0.016);
        assert!(pad.keys(&press(xb::BACK), 0.016).is_empty(), "held");
    }

    #[test]
    fn menus_take_a_b_and_the_d_pad() {
        let none = PadState::default();
        assert_eq!(
            Pad::menu_keys(&none, &press(xb::A | xb::DPAD_DOWN)),
            [MenuKey::Enter, MenuKey::Down]
        );
        assert!(Pad::menu_keys(&press(xb::B), &press(xb::B)).is_empty());
    }

    /// The 360's button handler: LT and RT step the PDA's pages (`Q` and
    /// `[`), Y shows the current contract (Home), A and B are Enter and
    /// Shift, X Backspace; each comes up again as its button does.
    #[test]
    fn the_pda_hears_the_360s_keys_for_the_buttons() {
        let none = PadState::default();
        let rt = PadState {
            right_trigger: 1.0,
            ..PadState::default()
        };
        assert_eq!(Pad::pda_keys(&none, &rt), [(219, true)]);
        assert!(Pad::pda_keys(&rt, &rt).is_empty(), "held");
        assert_eq!(Pad::pda_keys(&rt, &none), [(219, false)]);
        let lt = PadState {
            left_trigger: 1.0,
            ..PadState::default()
        };
        assert_eq!(Pad::pda_keys(&none, &lt), [(81, true)]);
        assert_eq!(
            Pad::pda_keys(&none, &press(xb::Y | xb::A | xb::X | xb::B)),
            [(36, true), (13, true), (8, true), (16, true)]
        );
        assert_eq!(
            Pad::pda_keys(&none, &press(xb::DPAD_UP | xb::DPAD_RIGHT)),
            [(38, true), (39, true)]
        );
        // The bumpers, Start and Back send nothing.
        let quiet = xb::LEFT_SHOULDER | xb::RIGHT_SHOULDER | xb::START | xb::BACK;
        assert!(Pad::pda_keys(&none, &press(quiet)).is_empty());
    }

    /// The sticks' pushes: the left stick's are A D W S, the right's
    /// `L` `'` `P` `;`, once a push past half way.
    #[test]
    fn the_pda_hears_the_sticks_pushes_as_keys() {
        let none = PadState::default();
        let s = |left, right| PadState {
            left,
            right,
            ..PadState::default()
        };
        assert_eq!(
            Pad::pda_keys(&none, &s([-0.9, 0.0], [0.0, 0.9])),
            [(65, true), (80, true)]
        );
        assert!(Pad::pda_keys(&none, &s([0.3, 0.0], [0.0, 0.0])).is_empty());
        assert_eq!(
            Pad::pda_keys(&s([0.0, 0.9], [0.0, 0.0]), &s([0.0, -0.9], [0.9, 0.0])),
            [(87, false), (83, true), (222, true)]
        );
    }

    /// A held arrow repeats every frame once held past 0.25 s, as an up
    /// and a down; a release, or the other way pressed, starts again
    /// (0x82384E48, 0x82384A60).
    #[test]
    fn a_held_arrow_repeats_every_frame_after_a_quarter_second() {
        let mut r = KeyRepeat::default();
        let dt = 0.1;
        assert!(r.step(&[(39, true)], dt).is_empty());
        assert!(r.step(&[], dt).is_empty());
        assert!(r.step(&[], dt).is_empty(), "0.3 s on its clock now");
        assert_eq!(r.step(&[], dt), [(39, false), (39, true)]);
        assert_eq!(r.step(&[], dt), [(39, false), (39, true)], "every frame");
        // The other way: its own clock from 0.
        assert!(r.step(&[(37, true)], dt).is_empty());
        // Letting go of the first way leaves the second held.
        assert!(r.step(&[(39, false)], dt).is_empty());
        r.step(&[], dt);
        assert_eq!(r.step(&[], dt), [(37, false), (37, true)]);
        assert!(r.step(&[(37, false)], dt).is_empty());
        assert!(r.step(&[], 1.0).is_empty(), "let go");
    }

    /// The left stick's letters repeat on their own axes beside the
    /// arrows; the right stick's letters and the buttons don't.
    #[test]
    fn the_left_sticks_letters_repeat_and_the_buttons_dont() {
        let mut r = KeyRepeat::default();
        r.step(&[(83, true), (38, true), (13, true), (80, true)], 0.3);
        assert_eq!(
            r.step(&[], 0.1),
            [(38, false), (38, true), (83, false), (83, true)]
        );
    }

    /// With the PDA open, the pad's held d-pad repeats into its keys.
    #[test]
    fn with_the_pda_open_a_held_dpad_repeats() {
        let mut pad = Pad {
            pda: true,
            ..Pad::default()
        };
        let down = press(xb::DPAD_DOWN);
        for _ in 0..3 {
            pad.keys(&down, 0.1);
            pad.last = down;
        }
        assert_eq!(pad.pda_keys, [(40, true)]);
        pad.keys(&down, 0.1);
        assert_eq!(pad.pda_keys, [(40, true), (40, false), (40, true)]);
    }

    /// With the PDA open, each d-pad and bumper press goes to the console
    /// cheat codes once, held or not; with it shut, none does.
    #[test]
    fn with_the_pda_open_the_dpad_and_bumpers_type_codes() {
        use m2_game::console_cheats::Button as B;
        let mut pad = Pad::default();
        pad.keys(&press(xb::DPAD_UP), 0.0);
        assert!(pad.pda_codes.is_empty());
        pad.pda = true;
        for buttons in [xb::LEFT_SHOULDER, xb::RIGHT_SHOULDER, 0, xb::DPAD_LEFT] {
            for _ in 0..4 {
                pad.keys(&press(buttons), 0.1);
                pad.last = press(buttons);
            }
        }
        assert_eq!(pad.pda_codes, [B::LeftBumper, B::RightBumper, B::Left]);
    }

    /// With the PDA open, the pad's A and d-pad go to it as keys only,
    /// not as menu keys too (one Enter, not two).
    #[test]
    fn with_the_pda_open_the_buttons_are_its_keys() {
        let mut pad = Pad::default();
        assert_eq!(pad.keys(&press(xb::A), 0.0), [MenuKey::Enter]);
        pad.pda = true;
        assert!(pad.keys(&press(xb::A), 0.0).is_empty());
        assert_eq!(pad.pda_keys, [(13, true)]);
    }

    #[test]
    fn android_events_make_the_same_pad_state() {
        let mut ev = Events::default();
        assert_eq!(ev.state(), None, "no controller before its events");
        // Android's KEYCODE_BUTTON_A down, then up; a keyboard's key isn't
        // the pad's.
        assert!(ev.key(96, true));
        assert!(!ev.key(29, true), "KEYCODE_A, a letter");
        assert!(ev.state().unwrap().held(xb::A));
        assert!(ev.key(96, false));
        assert!(!ev.state().unwrap().held(xb::A));
        assert!(ev.key(110, true), "the guide button is taken");
        // The left stick pushed up (Android's Y negative) and right; the
        // right stick (Z, RZ) inside its dead zone.
        ev.axis(axis::X, 1.0);
        ev.axis(axis::Y, -1.0);
        ev.axis(axis::Z, 0.1);
        let s = ev.state().unwrap();
        assert!((s.left[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);
        assert!((s.left[1] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-3);
        assert_eq!(s.right, [0.0, 0.0]);
        // The hat is the d-pad; the brake axis the left trigger.
        ev.axis(axis::HAT_Y, 1.0);
        ev.axis(axis::HAT_X, -1.0);
        ev.axis(axis::BRAKE, 1.0);
        let s = ev.state().unwrap();
        assert!(s.held(xb::DPAD_DOWN) && s.held(xb::DPAD_LEFT) && !s.held(xb::DPAD_UP));
        assert_eq!(s.left_trigger, 1.0);
        assert_eq!(s.right_trigger, 0.0);
        // R2 as a button pulls the right trigger all the way.
        assert!(ev.key(105, true));
        assert_eq!(ev.state().unwrap().right_trigger, 1.0);
        // An axis Android has but the pad doesn't know is ignored.
        ev.axis(200, 1.0);
    }

    #[test]
    fn android_events_feed_the_layout() {
        let mut ev = Events::default();
        ev.key(103, true);
        ev.axis(axis::RTRIGGER, 0.9);
        let mut pad = Pad::default();
        let mut input = Input::default();
        pad.feed(&mut input, ev.state().unwrap(), Mode::OnFoot, 0.016);
        assert!(input.held(Action::Fire));
        assert!(input.take_pressed(Action::SwitchWeapon));
    }

    #[test]
    fn every_button_has_the_games_picture() {
        for b in [
            Button::A,
            Button::B,
            Button::X,
            Button::Y,
            Button::LeftBumper,
            Button::RightBumper,
            Button::LeftTrigger,
            Button::RightTrigger,
            Button::LeftStick,
            Button::RightStick,
            Button::Start,
            Button::Back,
            Button::DpadUp,
            Button::DpadDown,
            Button::DpadLeft,
            Button::DpadRight,
        ] {
            assert!(b.texture().starts_with("button_"), "{b:?}");
        }
    }
}
