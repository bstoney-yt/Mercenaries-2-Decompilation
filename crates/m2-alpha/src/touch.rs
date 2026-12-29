//! Touch controls for a phone without a controller: an on-screen pad whose
//! fingers come out as the controller's own reading ([`PadState`]), so
//! the pad's layout (on foot, driving, the hijacks, the menus' keys) works
//! unchanged ([`crate::pad`]). Invented, not the game's (it had none).
//!
//! The left part of the screen is a stick that centres where a finger
//! lands (the left stick: move, steer); the rest turns the view as the
//! finger drags (as the mouse does); buttons stand at the edges, named
//! as the pad's buttons are (the game's tutorials and prompts show the
//! 360 pad's, playtest), A B X Y in their pad colours: fire and aim
//! (RT, LT), jump, melee, reload, use (A B X Y), switch weapon and throw
//! (RB, LB), sprint (LS), the d-pad (support, explosives, detonate),
//! pause (START) and the PDA (BACK). A finger that lands on fire also
//! turns the view as it drags, to aim while firing. Driving, the car's
//! buttons show instead, the horn among them; with the PDA open or a
//! dialog box up, the menu's ([`MENU_KEYS`]): a large d-pad, the face
//! buttons and the triggers.

use std::collections::HashMap;

use m2_sys::xinput::{PadState, buttons as xb};

/// How far a finger that lands on the left part of the screen pushes the
/// stick fully, as a share of the screen's height.
const STICK_REACH: f32 = 0.12;
/// The left part of the screen, as a share of its width, that is the stick.
const STICK_SIDE: f32 = 0.4;
/// Mouse counts of turn per pixel dragged.
const LOOK_PER_PIXEL: f64 = 0.6;

/// What one of the on-screen buttons is: a pad button or a trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Button(u16),
    LeftTrigger,
    RightTrigger,
}

/// An on-screen button: what it presses, its label, and where it stands
/// (centre as shares of the screen's width and height, radius as a share
/// of its height).
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub press: Press,
    pub label: &'static str,
    pub at: [f32; 2],
    pub radius: f32,
}

const fn key(press: Press, label: &'static str, x: f32, y: f32, radius: f32) -> Key {
    Key {
        press,
        label,
        at: [x, y],
        radius,
    }
}

/// The buttons, as they stand (first found wins where they overlap).
pub const KEYS: [Key; 16] = [
    key(Press::RightTrigger, "RT", 0.90, 0.60, 0.095),
    key(Press::LeftTrigger, "LT", 0.75, 0.62, 0.07),
    key(Press::Button(xb::A), "A", 0.81, 0.86, 0.065),
    key(Press::Button(xb::B), "B", 0.94, 0.86, 0.055),
    key(Press::Button(xb::X), "X", 0.68, 0.86, 0.055),
    key(Press::Button(xb::Y), "Y", 0.86, 0.38, 0.06),
    key(Press::Button(xb::RIGHT_SHOULDER), "RB", 0.96, 0.24, 0.05),
    key(Press::Button(xb::LEFT_SHOULDER), "LB", 0.73, 0.38, 0.05),
    key(Press::Button(xb::LEFT_THUMB), "LS", 0.34, 0.66, 0.05),
    key(Press::Button(xb::RIGHT_THUMB), "RS", 0.62, 0.62, 0.045),
    key(Press::Button(xb::DPAD_UP), "▲", 0.08, 0.30, 0.04),
    key(Press::Button(xb::DPAD_DOWN), "▼", 0.08, 0.50, 0.04),
    key(Press::Button(xb::DPAD_LEFT), "◀", 0.04, 0.40, 0.04),
    key(Press::Button(xb::DPAD_RIGHT), "▶", 0.12, 0.40, 0.04),
    key(Press::Button(xb::BACK), "BACK", 0.44, 0.07, 0.04),
    key(Press::Button(xb::START), "START", 0.56, 0.07, 0.04),
];

/// The buttons while she drives (the on-foot ones hide): the pad's driving
/// layout ([`crate::pad`]): gas and reverse (A, X), the handbrake (the left
/// trigger), fire (the right), get out (Y), switch gun (RB), right an
/// overturned vehicle (R3), the HUD's counters (the d-pad's up), the horn (B:
/// the car layout's `B call allies`, the texts' `[honk]`), the PDA and
/// pause, and the left bumper (LB), which a Piranha's jet boost waits for
/// ([`crate::input::Input::script_button`]) and which raises a helicopter.
/// It stands where it does on foot. The stick steers.
pub const CAR_KEYS: [Key; 12] = [
    key(Press::Button(xb::A), "A", 0.90, 0.74, 0.09),
    key(Press::Button(xb::X), "X", 0.76, 0.84, 0.065),
    key(Press::LeftTrigger, "LT", 0.75, 0.62, 0.06),
    key(Press::RightTrigger, "RT", 0.90, 0.46, 0.075),
    key(Press::Button(xb::Y), "Y", 0.95, 0.22, 0.05),
    key(Press::Button(xb::RIGHT_SHOULDER), "RB", 0.82, 0.27, 0.05),
    key(Press::Button(xb::LEFT_SHOULDER), "LB", 0.73, 0.38, 0.05),
    key(Press::Button(xb::RIGHT_THUMB), "RS", 0.62, 0.84, 0.045),
    key(Press::Button(xb::DPAD_UP), "▲", 0.08, 0.33, 0.045),
    key(Press::Button(xb::B), "B", 0.64, 0.56, 0.05),
    key(Press::Button(xb::BACK), "BACK", 0.44, 0.07, 0.04),
    key(Press::Button(xb::START), "START", 0.56, 0.07, 0.04),
];

/// The buttons with the PDA open or a dialog box up: the pad's keys their
/// movies hear ([`crate::pad::PDA_BUTTON_KEYS`]: the d-pad steps, A picks,
/// B goes back, Y the current contract, X, and the triggers turn the
/// PDA's pages), named by the pad's letters as the game's own prompts
/// show them, the d-pad large at the left; Back shuts the PDA. The
/// bumpers stand beside the triggers: the console cheats' unlock is typed
/// with them on the PDA ([`m2_game::console_cheats::UNLOCK`]).
pub const MENU_KEYS: [Key; 14] = [
    key(Press::Button(xb::DPAD_UP), "▲", 0.11, 0.48, 0.065),
    key(Press::Button(xb::DPAD_DOWN), "▼", 0.11, 0.80, 0.065),
    key(Press::Button(xb::DPAD_LEFT), "◀", 0.04, 0.64, 0.065),
    key(Press::Button(xb::DPAD_RIGHT), "▶", 0.18, 0.64, 0.065),
    key(Press::Button(xb::A), "A", 0.86, 0.80, 0.075),
    key(Press::Button(xb::B), "B", 0.95, 0.62, 0.06),
    key(Press::Button(xb::X), "X", 0.77, 0.62, 0.06),
    key(Press::Button(xb::Y), "Y", 0.86, 0.46, 0.06),
    key(Press::LeftTrigger, "LT", 0.06, 0.22, 0.05),
    key(Press::RightTrigger, "RT", 0.94, 0.22, 0.05),
    key(Press::Button(xb::LEFT_SHOULDER), "LB", 0.16, 0.22, 0.05),
    key(Press::Button(xb::RIGHT_SHOULDER), "RB", 0.84, 0.22, 0.05),
    key(Press::Button(xb::BACK), "BACK", 0.44, 0.07, 0.04),
    key(Press::Button(xb::START), "START", 0.56, 0.07, 0.04),
];

/// The layout showing: `menu` over `driving` over on foot.
fn layout(driving: bool, menu: bool) -> &'static [Key] {
    if menu {
        &MENU_KEYS
    } else if driving {
        &CAR_KEYS
    } else {
        &KEYS
    }
}

/// What a finger is doing, from where it landed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Role {
    /// Holds button `i` of the layout it landed in ([`Touch::keys`]).
    Key(usize),
    /// Pushes the stick, centred where it landed.
    Stick { centre: [f32; 2] },
    /// Turns the view as it drags.
    Look,
}

#[derive(Clone, Copy, Debug)]
struct Finger {
    role: Role,
    at: [f32; 2],
}

/// The fingers on the screen and what they do, in the window's pixels.
#[derive(Debug, Default)]
pub struct Touch {
    size: [f32; 2],
    fingers: HashMap<u64, Finger>,
    /// Turn dragged since last taken, mouse counts.
    look: (f64, f64),
    /// A finger has touched the screen: the controls show from then on.
    pub used: bool,
    /// Sprint, switched on and off by tapping its button (not held): she
    /// sprints whenever she moves while it is on.
    pub sprint: bool,
    /// She drives: the driving buttons show ([`CAR_KEYS`]).
    driving: bool,
    /// The PDA is open or a dialog box up: the menu's buttons show
    /// ([`MENU_KEYS`]).
    menu: bool,
}

impl Touch {
    /// The window is `width` x `height` pixels.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.size = [width as f32, height as f32];
    }

    /// The buttons showing: on foot, driving or the menu's.
    pub fn keys(&self) -> &'static [Key] {
        layout(self.driving, self.menu)
    }

    /// She gets in (`driving`) or out: the buttons change, and fingers on
    /// the old ones let go.
    #[cfg(test)]
    pub fn set_driving(&mut self, driving: bool) {
        self.set_layout(driving, self.menu);
    }

    /// She drives or not, and the PDA or a dialog box is up (`menu`) or
    /// not: when the buttons showing change, fingers on the old ones let go.
    pub fn set_layout(&mut self, driving: bool, menu: bool) {
        if driving != self.driving || menu != self.menu {
            self.driving = driving;
            self.menu = menu;
            self.fingers.retain(|_, f| !matches!(f.role, Role::Key(_)));
        }
    }

    /// Finger `id` landed at `at` (pixels).
    pub fn down(&mut self, id: u64, at: [f32; 2]) {
        self.used = true;
        let [w, h] = self.size;
        let keys = self.keys();
        let role = keys
            .iter()
            .position(|k| {
                let c = [k.at[0] * w, k.at[1] * h];
                let r = k.radius * h * 1.25;
                (at[0] - c[0]).powi(2) + (at[1] - c[1]).powi(2) <= r * r
            })
            .map_or_else(
                || {
                    if at[0] < STICK_SIDE * w {
                        Role::Stick { centre: at }
                    } else {
                        Role::Look
                    }
                },
                Role::Key,
            );
        if let Role::Key(i) = role
            && !self.driving
            && !self.menu
            && keys[i].press == Press::Button(xb::LEFT_THUMB)
        {
            self.sprint = !self.sprint;
        }
        self.fingers.insert(id, Finger { role, at });
    }

    /// Finger `id` moved to `at`.
    pub fn moved(&mut self, id: u64, at: [f32; 2]) {
        let keys = self.keys();
        let Some(f) = self.fingers.get_mut(&id) else {
            return;
        };
        let looks = match f.role {
            Role::Look => true,
            Role::Key(i) => keys[i].press == Press::RightTrigger,
            Role::Stick { .. } => false,
        };
        if looks {
            self.look.0 += f64::from(at[0] - f.at[0]) * LOOK_PER_PIXEL;
            self.look.1 += f64::from(at[1] - f.at[1]) * LOOK_PER_PIXEL;
        }
        f.at = at;
    }

    /// Finger `id` lifted (or the system took it).
    pub fn up(&mut self, id: u64) {
        self.fingers.remove(&id);
    }

    /// Lets every finger go (the window lost focus, a menu opened).
    pub fn clear(&mut self) {
        self.fingers.clear();
        self.look = (0.0, 0.0);
    }

    /// The turn dragged since the last call, mouse counts (right, down).
    pub fn take_look(&mut self) -> (f64, f64) {
        std::mem::take(&mut self.look)
    }

    /// The pad the fingers make.
    pub fn state(&self) -> PadState {
        let mut s = PadState::default();
        let reach = STICK_REACH * self.size[1];
        let keys = self.keys();
        for f in self.fingers.values() {
            match f.role {
                Role::Key(i) => match keys[i].press {
                    // On foot, sprint is switched, not held ([`Touch::sprint`]).
                    Press::Button(xb::LEFT_THUMB) if !self.driving && !self.menu => {}
                    Press::Button(bit) => s.buttons |= bit,
                    Press::LeftTrigger => s.left_trigger = 1.0,
                    Press::RightTrigger => s.right_trigger = 1.0,
                },
                Role::Stick { centre } if reach > 0.0 => {
                    // Up the screen is up the stick.
                    let x = (f.at[0] - centre[0]) / reach;
                    let y = -(f.at[1] - centre[1]) / reach;
                    let len = x.hypot(y);
                    let scale = if len > 1.0 { 1.0 / len } else { 1.0 };
                    s.left = [x * scale, y * scale];
                    // A car steers by the raw stick ([`crate::car_pad`]).
                    s.left_raw = s.left;
                }
                Role::Stick { .. } | Role::Look => {}
            }
        }
        s
    }

    /// Where the stick is drawn: its centre and the finger's spot, when a
    /// finger holds it.
    pub fn stick(&self) -> Option<([f32; 2], [f32; 2])> {
        self.fingers.values().find_map(|f| match f.role {
            Role::Stick { centre } => Some((centre, f.at)),
            _ => None,
        })
    }

    /// Whether button `i` of the buttons showing is held.
    pub fn held(&self, i: usize) -> bool {
        self.fingers.values().any(|f| f.role == Role::Key(i))
    }
}

/// Merges the touch pad `t` into a controller's reading `s`: either one's
/// buttons, the larger push of each stick and trigger.
pub fn merge(s: PadState, t: PadState) -> PadState {
    let bigger = |a: [f32; 2], b: [f32; 2]| {
        if b[0].hypot(b[1]) > a[0].hypot(a[1]) {
            b
        } else {
            a
        }
    };
    PadState {
        buttons: s.buttons | t.buttons,
        left: bigger(s.left, t.left),
        right: bigger(s.right, t.right),
        left_raw: bigger(s.left_raw, t.left_raw),
        right_raw: bigger(s.right_raw, t.right_raw),
        left_trigger: s.left_trigger.max(t.left_trigger),
        right_trigger: s.right_trigger.max(t.right_trigger),
    }
}

/// What the controls look like this frame, for the HUD to draw
/// ([`paint`]): which buttons are held, and the stick where it is held.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Picture {
    /// The driving buttons show, not the on-foot ones.
    pub driving: bool,
    /// The menu's buttons show ([`MENU_KEYS`]), over either.
    pub menu: bool,
    /// By button of those showing (the rest unused).
    pub held: [bool; KEYS.len()],
    pub stick: Option<([f32; 2], [f32; 2])>,
}

impl Picture {
    /// The buttons it shows.
    pub fn keys(&self) -> &'static [Key] {
        layout(self.driving, self.menu)
    }
}

impl Touch {
    /// This frame's [`Picture`].
    pub fn picture(&self) -> Picture {
        let keys = self.keys();
        Picture {
            driving: self.driving,
            menu: self.menu,
            held: std::array::from_fn(|i| match keys.get(i) {
                Some(k)
                    if !self.driving && !self.menu && k.press == Press::Button(xb::LEFT_THUMB) =>
                {
                    self.sprint
                }
                Some(_) => self.held(i),
                None => false,
            }),
            stick: self.stick(),
        }
    }
}

/// The triangle for a d-pad arrow label (`▲ ▼ ◀ ▶`) centred on `c`,
/// `size` from the centre to each point; none for any other label.
fn arrow(label: &str, c: egui::Pos2, size: f32) -> Option<Vec<egui::Pos2>> {
    let (x, y) = match label {
        "▲" => (0.0, -1.0),
        "▼" => (0.0, 1.0),
        "◀" => (-1.0, 0.0),
        "▶" => (1.0, 0.0),
        _ => return None,
    };
    let tip = egui::vec2(x, y) * size;
    let side = egui::vec2(-y, x) * size;
    Some(vec![c + tip, c - tip * 0.6 + side, c - tip * 0.6 - side])
}

/// The colour of face button `label`'s letter, as on the 360 pad (A
/// green, B red, X blue, Y yellow); none for the other buttons.
fn face_colour(label: &str) -> Option<egui::Color32> {
    let [r, g, b] = match label {
        "A" => [96, 200, 64],
        "B" => [232, 64, 48],
        "X" => [48, 128, 232],
        "Y" => [240, 200, 32],
        _ => return None,
    };
    Some(egui::Color32::from_rgba_unmultiplied(r, g, b, 235))
}

/// Draws the controls over the play screen (`rect`, in points) on
/// `painter`: the buttons, held ones lit, and the stick where it is held.
pub fn paint(touch: &Picture, painter: &egui::Painter, rect: egui::Rect, pixels_per_point: f32) {
    use egui::{Align2, Color32, FontId, Stroke, pos2};
    let (w, h) = (rect.width(), rect.height());
    let line = Color32::from_rgba_unmultiplied(232, 208, 148, 150);
    for (i, k) in touch.keys().iter().enumerate() {
        let c = pos2(rect.left() + k.at[0] * w, rect.top() + k.at[1] * h);
        let r = k.radius * h;
        let fill = if touch.held[i] {
            Color32::from_rgba_unmultiplied(232, 208, 148, 110)
        } else {
            Color32::from_rgba_unmultiplied(20, 22, 10, 70)
        };
        painter.circle(c, r, fill, Stroke::new(2.0, line));
        let ink = face_colour(k.label)
            .unwrap_or_else(|| Color32::from_rgba_unmultiplied(240, 225, 190, 220));
        // The d-pad's arrows are drawn, not lettered: the phone's font has
        // ◀ and ▶ but not ▲ and ▼ (playtest: those showed as empty boxes).
        if let Some(points) = arrow(k.label, c, r * 0.32) {
            painter.add(egui::Shape::convex_polygon(points, ink, Stroke::NONE));
            continue;
        }
        painter.text(
            c,
            Align2::CENTER_CENTER,
            k.label,
            FontId::proportional((r * 0.55).clamp(9.0, 22.0)),
            ink,
        );
    }
    if let Some((centre, at)) = touch.stick {
        let p = |v: [f32; 2]| pos2(v[0] / pixels_per_point, v[1] / pixels_per_point);
        let reach = STICK_REACH * h;
        painter.circle(
            p(centre),
            reach,
            Color32::from_rgba_unmultiplied(20, 22, 10, 60),
            Stroke::new(2.0, line),
        );
        let knob = p(at);
        let off = knob - p(centre);
        let knob = if off.length() > reach {
            p(centre) + off.normalized() * reach
        } else {
            knob
        };
        painter.circle_filled(knob, reach * 0.4, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch() -> Touch {
        let mut t = Touch::default();
        t.resize(2000, 1000);
        t
    }

    #[test]
    fn a_finger_on_fire_pulls_the_right_trigger_and_aims_as_it_drags() {
        let mut t = touch();
        t.down(1, [0.90 * 2000.0, 0.60 * 1000.0]);
        assert_eq!(t.state().right_trigger, 1.0);
        t.moved(1, [0.90 * 2000.0 + 10.0, 600.0]);
        assert!((t.take_look().0 - 10.0 * LOOK_PER_PIXEL).abs() < 1e-9);
        t.up(1);
        assert_eq!(t.state(), PadState::default());
    }

    #[test]
    fn the_left_side_is_a_stick_centred_where_the_finger_lands() {
        let mut t = touch();
        t.down(7, [300.0, 700.0]);
        assert_eq!(t.state().left, [0.0, 0.0]);
        // Half the reach to the right and the full reach up: up is up,
        // and the push is held to the rim.
        t.moved(7, [360.0, 580.0]);
        let [x, y] = t.state().left;
        assert!(y > 0.8 && x > 0.4 && x.hypot(y) <= 1.0 + 1e-6, "{x} {y}");
        // The raw stick too, which steers a car.
        t.moved(7, [600.0, 700.0]);
        let s = merge(PadState::default(), t.state());
        assert!(crate::car_pad::steer(s.left_raw[0], s.left_raw[1]) > 0.999);
    }

    #[test]
    fn the_rest_of_the_screen_turns_the_view_and_presses_nothing() {
        let mut t = touch();
        t.down(2, [1100.0, 500.0]);
        t.moved(2, [1080.0, 520.0]);
        let (dx, dy) = t.take_look();
        assert!(dx < 0.0 && dy > 0.0);
        assert_eq!(t.state(), PadState::default());
    }

    #[test]
    fn buttons_hold_their_pad_bits_with_two_fingers_at_once() {
        let mut t = touch();
        let at = |k: &Key| [k.at[0] * 2000.0, k.at[1] * 1000.0];
        let jump = KEYS
            .iter()
            .find(|k| k.press == Press::Button(xb::A))
            .unwrap();
        let use_ = KEYS.iter().find(|k| k.label == "Y").unwrap();
        t.down(1, at(jump));
        t.down(2, at(use_));
        let s = t.state();
        assert!(s.held(xb::A) && s.held(xb::Y));
        t.up(1);
        assert!(!t.state().held(xb::A));
    }

    #[test]
    fn a_tap_on_sprint_switches_it_on_and_another_off() {
        let mut t = touch();
        let sprint = KEYS.iter().find(|k| k.label == "LS").unwrap();
        let at = [sprint.at[0] * 2000.0, sprint.at[1] * 1000.0];
        t.down(1, at);
        t.up(1);
        assert!(t.sprint);
        // Not a held stick press: the pad's own L3 latch stays out of it.
        assert!(!t.state().held(xb::LEFT_THUMB));
        let lit = KEYS.iter().position(|k| k.label == "LS").unwrap();
        assert!(t.picture().held[lit]);
        t.down(2, at);
        t.up(2);
        assert!(!t.sprint);
    }

    #[test]
    fn driving_has_a_horn_on_the_pads_b() {
        let mut t = touch();
        t.set_driving(true);
        let horn = CAR_KEYS.iter().find(|k| k.label == "B").unwrap();
        t.down(1, [horn.at[0] * 2000.0, horn.at[1] * 1000.0]);
        assert!(t.state().held(xb::B));
    }

    /// GurCon003's hint names the left bumper for the Piranha's jet boost:
    /// a finger on it at the wheel is the scripts' `lbutton`.
    #[test]
    fn driving_has_the_left_bumper_for_the_jet_boost() {
        let mut t = touch();
        t.set_driving(true);
        t.down(1, [0.73 * 2000.0, 0.38 * 1000.0]);
        assert!(t.state().held(xb::LEFT_SHOULDER));
        let mut input = crate::input::Input::default();
        let mut pad = crate::pad::Pad::default();
        pad.feed(&mut input, t.state(), crate::pad::Mode::Car, 0.016);
        assert_eq!(input.script_button(), Some("lbutton"));
    }

    #[test]
    fn the_pda_or_a_dialog_shows_the_menu_buttons_over_the_others() {
        let mut t = touch();
        t.set_layout(true, true);
        assert!(t.picture().menu);
        assert_eq!(t.picture().keys().len(), MENU_KEYS.len());
        let down = MENU_KEYS.iter().find(|k| k.label == "▼").unwrap();
        t.down(1, [down.at[0] * 2000.0, down.at[1] * 1000.0]);
        assert!(t.state().held(xb::DPAD_DOWN));
        // Shut again: the car's buttons, the finger let go.
        t.set_layout(true, false);
        assert!(!t.picture().menu && t.picture().driving);
        assert!(!t.state().held(xb::DPAD_DOWN));
    }

    /// The console cheats' unlock is typed with the bumpers on the PDA:
    /// its layout has both, and each presses the pad's own.
    #[test]
    fn the_pda_has_the_bumpers_for_the_cheat_unlock() {
        for (label, button) in [("LB", xb::LEFT_SHOULDER), ("RB", xb::RIGHT_SHOULDER)] {
            let mut t = touch();
            t.set_layout(false, true);
            let k = MENU_KEYS.iter().find(|k| k.label == label).unwrap();
            t.down(1, [k.at[0] * 2000.0, k.at[1] * 1000.0]);
            assert!(t.state().held(button), "{label}");
        }
    }

    #[test]
    fn no_layout_has_overlapping_buttons() {
        // On a 2:1 screen, in pixels, with the touch slack (1.25).
        for keys in [&KEYS[..], &CAR_KEYS[..], &MENU_KEYS[..]] {
            for (i, a) in keys.iter().enumerate() {
                for b in &keys[i + 1..] {
                    let d = ((a.at[0] - b.at[0]) * 2.0).hypot(a.at[1] - b.at[1]);
                    assert!(
                        d > (a.radius + b.radius) * 1.25,
                        "{} and {}",
                        a.label,
                        b.label
                    );
                }
            }
        }
    }

    #[test]
    fn driving_shows_the_car_buttons_and_lets_go_of_the_others() {
        let mut t = touch();
        let fire = KEYS.iter().find(|k| k.label == "RT").unwrap();
        t.down(1, [fire.at[0] * 2000.0, fire.at[1] * 1000.0]);
        assert_eq!(t.state().right_trigger, 1.0);
        t.set_driving(true);
        // The on-foot finger is let go; the picture is the car's.
        assert_eq!(t.state().right_trigger, 0.0);
        assert!(t.picture().driving);
        assert_eq!(t.picture().keys().len(), CAR_KEYS.len());
        let gas = CAR_KEYS
            .iter()
            .find(|k| k.press == Press::Button(xb::A))
            .unwrap();
        t.down(2, [gas.at[0] * 2000.0, gas.at[1] * 1000.0]);
        assert!(t.state().held(xb::A));
        // Jump's spot is nothing while driving.
        let jump = KEYS
            .iter()
            .find(|k| k.press == Press::Button(xb::A))
            .unwrap();
        t.down(3, [jump.at[0] * 2000.0, jump.at[1] * 1000.0]);
        assert_eq!(t.state().buttons, xb::A);
    }

    #[test]
    fn a_controller_and_the_touch_pad_together() {
        let pad = PadState {
            buttons: xb::B,
            left: [0.2, 0.0],
            ..PadState::default()
        };
        let touch = PadState {
            buttons: xb::A,
            left: [0.0, 0.9],
            right_trigger: 1.0,
            ..PadState::default()
        };
        let m = merge(pad, touch);
        assert_eq!(m.buttons, xb::A | xb::B);
        assert_eq!(m.left, [0.0, 0.9]);
        assert_eq!(m.right_trigger, 1.0);
    }

    #[test]
    fn every_button_is_named_as_the_pads_own() {
        let names = [
            "A", "B", "X", "Y", "LB", "RB", "LT", "RT", "LS", "RS", "BACK", "START", "▲", "▼", "◀",
            "▶",
        ];
        for k in KEYS.iter().chain(CAR_KEYS.iter()).chain(MENU_KEYS.iter()) {
            assert!(names.contains(&k.label), "{}", k.label);
        }
        assert!(face_colour("A").is_some() && face_colour("RB").is_none());
    }

    #[test]
    fn the_d_pad_arrows_are_drawn_as_triangles() {
        let c = egui::pos2(100.0, 100.0);
        let up = arrow("▲", c, 10.0).unwrap();
        assert_eq!(up[0], egui::pos2(100.0, 90.0));
        assert!(up[1].y > 100.0 && up[2].y > 100.0);
        let right = arrow("▶", c, 10.0).unwrap();
        assert_eq!(right[0], egui::pos2(110.0, 100.0));
        for k in MENU_KEYS.iter().chain(KEYS.iter()) {
            if k.label.chars().all(|ch| "▲▼◀▶".contains(ch)) {
                assert!(arrow(k.label, c, 1.0).is_some(), "{}", k.label);
            }
        }
        assert!(arrow("BACK", c, 10.0).is_none());
    }
}
