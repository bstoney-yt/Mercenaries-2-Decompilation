//! Hijacking a vehicle, as the game's own scripts play it.
//!
//! Each hijackable vehicle names a script (`hijack_m1a2`, see
//! `m2_engine::hijack`) whose global `StartHijack(hijacker, hijackee,
//! seat, vehicle)` plays the whole thing through the shared
//! `MrxActionHijack` module: sections of animation for the hijacker, the
//! crewman and the vehicle, button prompts between them (the `Minigame`
//! event), a tug of war on the hatch, and on success the crewman removed
//! and the hijacker in his seat. This module is the engine side those
//! scripts call:
//!
//! - `Human.SetState(char, "InVehicle", "ActionHijackHijackerA")` starts a
//!   character's action; the game reports its end with
//!   [`HijackWorld::action_finished`], which fires the
//!   `HumanActionComplete` event the script waits on.
//! - `Event.Minigame` reads the player's presses ([`HijackWorld::press`],
//!   [`HijackWorld::hold`]) and answers the script's callback with
//!   `"success"`, `"failed"`, `"timeout"` or, but for a press, `"update"`.
//! - Animation of the vehicle (`Object.PlayAnimation` on channel
//!   `"hijack"`), props (`Object.Attach`), the crewman's AI and seat, and
//!   the `Vehicle.Hijack*` hooks become [`HijackCommand`]s for the game.
//!
//! The call shapes are the scripts' own (rounds H2 and H3 on the test
//! PC). What the engine answered is not in the scripts; the choices made
//! here are marked "inferred".

use std::collections::HashMap;

use m2_assets::animation_table::{self, ANIMATION_TABLE_TYPE, AnimationTable};
use mlua::{Lua, MultiValue, Table, Value};

use crate::api::{Command, Shared};
use crate::events::{World, guid_value};
use crate::script::{ScriptHost, safe_function};

/// The pad buttons as the scripts' `Controller` table numbers them:
/// `RPad_Up`/`Down`/`Left`/`Right` are the face buttons Y, A, X and B,
/// `LStick_*` pushes of the left stick. Inferred from the joystick ids the
/// hijack HUD script draws (5-8 the face buttons, 9-12 the stick).
pub const BUTTONS: [(&str, u32); 8] = [
    ("RPad_Up", 5),
    ("RPad_Down", 6),
    ("RPad_Left", 7),
    ("RPad_Right", 8),
    ("LStick_Left", 9),
    ("LStick_Right", 10),
    ("LStick_Up", 11),
    ("LStick_Down", 12),
];

/// What a hijack asks of the game, beyond the commands every script uses.
#[derive(Clone, Debug, PartialEq)]
pub enum HijackCommand {
    /// Put `guid` in a state (`"InVehicle"`, `"Upright"`) doing `action`:
    /// an animation key the character's animation set resolves
    /// (`"ActionHijackHijackerA"`), or `"Idle"`. Report the end of a keyed
    /// action with [`HijackWorld::action_finished`].
    State {
        guid: u32,
        state: String,
        action: String,
    },
    /// Play clip `clip` (by name: `all_M1A2_driverhatch_actionhijack_
    /// getin_section01_fb`) on an object's animation channel `channel`,
    /// blending in over `blend` seconds.
    PlayAnimation {
        guid: u32,
        clip: String,
        channel: String,
        looped: bool,
        blend: f32,
    },
    /// Stop whatever plays on that channel.
    StopAnimation {
        guid: u32,
        channel: String,
    },
    /// Hang `prop` (a copy of a prop template: the pistol, the grenade)
    /// off `parent`'s node `bone`.
    Attach {
        parent: u32,
        bone: String,
        prop: u32,
    },
    Detach {
        parent: u32,
        prop: u32,
    },
    /// Knock `guid` down for `seconds`.
    Knockdown {
        guid: u32,
        seconds: f32,
    },
    /// Physics on or off for `guid` (off while the hijacker is carried by
    /// her animation).
    Physics {
        guid: u32,
        on: bool,
    },
    /// AI on or off for `guid` (off for the crewman while he fights).
    Ai {
        guid: u32,
        on: bool,
    },
    Visible {
        guid: u32,
        on: bool,
    },
    /// Turn an object's turret on or off (`main_turret`, or `"head"` for
    /// a person's head turning), or level its gun.
    Turret {
        guid: u32,
        turret: String,
        on: bool,
    },
    /// Shake the pad for `seconds`.
    Rumble {
        guid: u32,
        seconds: f32,
    },
    /// Shake the camera.
    CameraShake {
        amplitude: f32,
        seconds: f32,
    },
    /// A hijack began, ended with the hijacker in the driver's seat, or
    /// failed (she is thrown off; `AbortDone` when the crewman is back in
    /// his seat).
    Started {
        hero: u32,
        driver: u32,
        vehicle: u32,
    },
    Completed {
        hero: u32,
    },
    Aborted {
        hero: u32,
    },
    AbortDone {
        hero: u32,
    },
}

/// A minigame waiting on the player: what to do with which buttons, and
/// how long it has left.
#[derive(Clone, Debug, PartialEq)]
pub struct Minigame {
    /// `"press"`, `"hold"`, `"tap"` or `"alternate"`.
    pub mode: String,
    /// The button (two, alternating), as [`BUTTONS`] numbers.
    pub buttons: Vec<u32>,
    /// Seconds left, and how long a hold must last.
    pub left: f64,
    pub hold: Option<f64>,
}

impl Minigame {
    pub(crate) fn of(params: &Table, age: f64) -> Option<Self> {
        let num = |i: i64| -> Option<f64> {
            match params.raw_get::<Value>(i).ok()? {
                Value::Integer(n) => Some(n as f64),
                Value::Number(n) => Some(n),
                _ => None,
            }
        };
        let mode = match params.raw_get::<Value>(3).ok()? {
            Value::String(s) => s.to_string_lossy().to_ascii_lowercase(),
            _ => return None,
        };
        let buttons: Vec<u32> = match mode.as_str() {
            "alternate" => [num(4), num(5)]
                .into_iter()
                .flatten()
                .map(|b| b as u32)
                .collect(),
            _ => num(4).map(|b| b as u32).into_iter().collect(),
        };
        Some(Self {
            hold: (mode == "hold").then(|| num(5)).flatten(),
            mode,
            buttons,
            left: (num(2)? - age).max(0.0),
        })
    }
}

/// What the hijack events read: actions playing and the player's presses.
#[derive(Debug, Default)]
pub struct HijackWorld {
    /// Each character's last keyed action and whether it has ended.
    actions: HashMap<u32, (String, bool)>,
    /// Every button pressed, in order, with when (game seconds); minigames
    /// keep their place in it.
    presses: Vec<(f64, u32)>,
    /// Hardpoints' places the game knows, by object and name hash.
    hardpoints: HashMap<(u32, u32), [f32; 3]>,
    /// The way those face (radians, as an object's yaw), where the game
    /// has said.
    hardpoint_yaws: HashMap<(u32, u32), f32>,
    /// Aircraft in the air (helicopters are hijacked only in flight).
    flying: std::collections::BTreeSet<u32>,
    /// Buttons held down, and since when (game seconds).
    held: HashMap<u32, f64>,
    /// Every held button let go, in order, with when (game seconds).
    releases: Vec<(f64, u32)>,
    /// The hijack under way: hero, driver, vehicle.
    pub current: Option<(u32, u32, u32)>,
}

impl HijackWorld {
    /// `guid` starts keyed action `action` (`Human.DoAction`: the
    /// verify's `VerifyCamera`), to end when the game says so.
    pub fn start_action(&mut self, guid: u32, action: &str) {
        self.actions.insert(guid, (action.to_owned(), false));
    }

    /// The game finished `guid`'s action (its clip ended); false if it
    /// had none, or that had ended already.
    pub fn action_finished(&mut self, guid: u32) -> bool {
        (self.actions.get_mut(&guid)).is_some_and(|a| !std::mem::replace(&mut a.1, true))
    }

    /// The action `guid` plays, if it hasn't ended.
    pub fn action(&self, guid: u32) -> Option<&str> {
        self.actions
            .get(&guid)
            .filter(|a| !a.1)
            .map(|a| a.0.as_str())
    }

    /// The player pressed `button` (a [`BUTTONS`] number) at `at` (game
    /// seconds).
    pub fn press(&mut self, button: u32, at: f64) {
        self.presses.push((at, button));
    }

    /// Whether aircraft `guid` is in the air.
    pub fn set_flying(&mut self, guid: u32, flying: bool) {
        if flying {
            self.flying.insert(guid);
        } else {
            self.flying.remove(&guid);
        }
    }

    /// Where `guid`'s hardpoint (`hp_seat_lt`, by name hash) is in the
    /// world.
    pub fn set_hardpoint(&mut self, guid: u32, name: u32, at: [f32; 3]) {
        self.hardpoints.insert((guid, name), at);
    }

    /// The way `guid`'s hardpoint `name` faces now (radians, as an
    /// object's yaw), or `None` when it faces straight up or down.
    pub fn set_hardpoint_yaw(&mut self, guid: u32, name: u32, yaw: Option<f32>) {
        match yaw {
            Some(yaw) => self.hardpoint_yaws.insert((guid, name), yaw),
            None => self.hardpoint_yaws.remove(&(guid, name)),
        };
    }

    /// The way `guid`'s hardpoint `name` was last said to face.
    pub fn hardpoint_yaw(&self, guid: u32, name: u32) -> Option<f32> {
        self.hardpoint_yaws.get(&(guid, name)).copied()
    }

    /// Where `guid`'s hardpoint `name` (by name hash) was last said to be
    /// in the world, if it has been.
    pub fn hardpoint(&self, guid: u32, name: u32) -> Option<[f32; 3]> {
        self.hardpoints.get(&(guid, name)).copied()
    }

    /// The player holds `button` down from `at` (game seconds) on, or let
    /// it go then.
    pub fn hold(&mut self, button: u32, down: bool, at: f64) {
        if down {
            self.held.entry(button).or_insert(at);
        } else if self.held.remove(&button).is_some() {
            self.releases.push((at, button));
        }
    }

    /// No button is held, as far as the tests know: a new hijack begins,
    /// and what the last one left down is not down for it. Not a release
    /// ([`Self::releases`]), which would fail a hold it asks for at once.
    pub(crate) fn forget_held(&mut self) {
        self.held.clear();
    }

    pub(crate) fn releases(&self) -> &[(f64, u32)] {
        &self.releases
    }

    pub(crate) fn presses(&self) -> &[(f64, u32)] {
        &self.presses
    }

    pub(crate) fn held_since(&self, button: u32) -> Option<f64> {
        self.held.get(&button).copied()
    }
}

/// How a `Minigame` event answers this check: callbacks to make (status,
/// value), whether it is over, how far into the presses it has read, and
/// the last button it counted (alternating).
pub(crate) struct MinigameCheck {
    pub fires: Vec<(&'static str, Option<f64>)>,
    pub done: bool,
    pub read: usize,
    pub last: Option<u32>,
    /// When it last sent `"update"` (tapping), seconds of the scripts'
    /// clock.
    pub updated: Option<f64>,
}

/// The pad's button codes a minigame tests (from the 360 code:
/// `EvMinigame_Test` 0x82356730 fails a press, tap or alternate test on
/// any of 1 to 24 but its own).
const PAD_BUTTONS: std::ops::RangeInclusive<u32> = 1..=24;

/// Checks a `Minigame` event: `{player, seconds, mode, button[, ...]}`,
/// made at `made`, having read `read` presses so far (`None`: none yet;
/// it reads those made since it was).
///
/// - `"press"`: `"success"` on the button; another button is
///   `"failed"` (inferred: the scripts handle a failure they can't get
///   otherwise).
/// - `"hold"` (`button`, `seconds`), from the 360 code
///   (`EvMinigame_Test` 0x82356730): the seconds count from when the test
///   was made, not from the press. Down once they are up, `"success"`;
///   down before, `"update"` with the share of them gone by; let go before,
///   `"failed"`. Never pressed, nothing, until `"timeout"`; other buttons
///   don't matter. Without its seconds the 360 makes no such event
///   (0x823563F8): it goes, unanswered.
/// - `"tap"`: `"update"` for each press of the button, with the seconds
///   since its last update (`updated`; before the first, since it was
///   made). From the 360 code (`EvMinigame_Test` 0x82356730): the
///   hijack's tug of war (`HandleTapMinigame`) adds `1 - value` a tap, so
///   a tap 0.2 s after the last is worth 0.8, one 1.5 s after -0.5.
/// - `"alternate"` (`b1`, `b2`): `"update"` for each press of either
///   that isn't the one counted last.
///
/// A press, tap or alternate test fails (`"failed"`, and is over) on any
/// other pad button ([`PAD_BUTTONS`]), as the 360's does.
///
/// Each ends in `"timeout"` after its seconds; tapping and alternating
/// stay until then or until the script deletes them.
pub(crate) fn check_minigame(
    params: &Table,
    made: f64,
    now: f64,
    read: Option<usize>,
    last: Option<u32>,
    updated: Option<f64>,
    world: &dyn World,
) -> MinigameCheck {
    let num = |i: i64| -> Option<f64> {
        match params.raw_get::<Value>(i).ok()? {
            Value::Integer(n) => Some(n as f64),
            Value::Number(n) => Some(n),
            _ => None,
        }
    };
    let mode = match params.raw_get::<Value>(3) {
        Ok(Value::String(s)) => s.to_string_lossy().to_ascii_lowercase(),
        _ => String::new(),
    };
    let button = num(4).map(|b| b as u32);
    let presses = world.hijack_presses();
    let read = read.unwrap_or_else(|| presses.partition_point(|p| p.0 < made));
    let timed: Vec<(f64, u32)> = presses.get(read..).unwrap_or(&[]).to_vec();
    let new: Vec<u32> = timed.iter().map(|p| p.1).collect();
    let mut out = MinigameCheck {
        fires: Vec::new(),
        done: false,
        read: presses.len(),
        last,
        updated,
    };
    let wrong = |b: u32, ours: &[Option<u32>]| PAD_BUTTONS.contains(&b) && !ours.contains(&Some(b));
    let status = |s: &'static str, v: Option<f64>| (s, v);
    match mode.as_str() {
        "press" => {
            if let Some(&b) = new.first() {
                let ok = Some(b) == button;
                out.fires
                    .push(status(if ok { "success" } else { "failed" }, None));
                out.done = true;
                return out;
            }
        }
        "hold" => {
            out.done = true;
            let Some(need) = num(5) else {
                return out;
            };
            let late = |t: f64| num(2).is_some_and(|limit| t - made > limit);
            let let_go = world
                .hijack_releases()
                .iter()
                .find(|&&(t, b)| t >= made && Some(b) == button);
            // The first frame it was down with the seconds up, if it is down.
            let ready = button
                .and_then(|b| world.hijack_held_since(b))
                .map(|since| since.max(made + need));
            out.fires.push(match (let_go, ready) {
                (Some(&(t, _)), _) if t - made < need => status("failed", None),
                (Some(_), _) => status("success", None),
                (None, Some(t)) if now >= t && !late(t) => status("success", None),
                _ if late(now) => status("timeout", None),
                (None, Some(_)) => {
                    out.done = false;
                    status("update", Some((now - made) / need))
                }
                (None, None) => {
                    out.done = false;
                    return out;
                }
            });
            return out;
        }
        "tap" => {
            for &(t, b) in &timed {
                if wrong(b, &[button]) {
                    out.fires.push(status("failed", None));
                    out.done = true;
                    return out;
                }
                if Some(b) == button {
                    let since = t - out.updated.unwrap_or(made);
                    out.updated = Some(t);
                    out.fires.push(status("update", Some(since.max(0.0))));
                }
            }
        }
        "alternate" => {
            let pair = [num(4).map(|b| b as u32), num(5).map(|b| b as u32)];
            for &b in &new {
                if wrong(b, &pair) {
                    out.fires.push(status("failed", None));
                    out.done = true;
                    return out;
                }
                if pair.contains(&Some(b)) && out.last != Some(b) {
                    out.last = Some(b);
                    out.fires.push(status("update", Some(0.0)));
                }
            }
        }
        _ => {}
    }
    if num(2).is_some_and(|t| now - made >= t) {
        out.fires.push(status("timeout", None));
        out.done = true;
    }
    out
}

fn id(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::Integer(n) => u32::try_from(*n).ok(),
        Value::Number(n) if *n >= 0.0 => Some(*n as u32),
        Value::LightUserData(p) => Some(p.0 as usize as u32),
        _ => None,
    }
}

fn num(v: Option<&Value>) -> Option<f32> {
    match v? {
        Value::Integer(n) => Some(*n as f32),
        Value::Number(n) => Some(*n as f32),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.to_string_lossy()),
        _ => None,
    }
}

fn on(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Boolean(true)))
}

/// The Lua registry name the hijack's script object is kept by
/// (`Vehicle.HijackStart`'s fourth argument).
pub const HIJACK_SCRIPT: &str = "m2.hijack_script";

/// Installs the engine calls the hijack scripts make, over `world`. Run
/// after the other libraries are in (it adds to them).
pub fn install(host: &ScriptHost, world: &Shared) -> mlua::Result<()> {
    let lua = host.lua();
    let globals = lua.globals();
    let lib = |name: &str| -> mlua::Result<Table> {
        match globals.get::<Value>(name)? {
            Value::Table(t) => Ok(t),
            _ => {
                let t = lua.create_table()?;
                globals.raw_set(name, &t)?;
                Ok(t)
            }
        }
    };
    let add = |table: &Table,
               name: &str,
               f: fn(&mut crate::api::ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>|
     -> mlua::Result<()> {
        let w = std::rc::Rc::clone(world);
        table.raw_set(
            name,
            safe_function(lua, move |lua, args| {
                let args: Vec<Value> = args.into_iter().collect();
                f(&mut w.borrow_mut(), lua, &args)
            })?,
        )
    };

    let controller = lib("Controller")?;
    for (name, n) in BUTTONS {
        controller.raw_set(name, n)?;
    }

    let human = lib("Human")?;
    add(&human, "SetState", |w, _, a| {
        if let (Some(guid), Some(state), Some(action)) =
            (id(a.first()), text(a.get(1)), text(a.get(2)))
        {
            // A keyed action plays once and ends; an idle never does.
            if !action.eq_ignore_ascii_case("Idle") {
                w.hijack.actions.insert(guid, (action.clone(), false));
            } else {
                w.hijack.actions.remove(&guid);
            }
            w.commands.push(Command::Hijack(HijackCommand::State {
                guid,
                state,
                action,
            }));
        }
        Ok(MultiValue::new())
    })?;
    add(&human, "ForceExitSeatNoSnap", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            w.set_aboard(guid, None);
            w.commands.push(Command::ExitVehicle(guid));
        }
        Ok(MultiValue::new())
    })?;
    add(&human, "Knockdown", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            let seconds = num(a.get(1)).unwrap_or(0.0);
            w.commands
                .push(Command::Hijack(HijackCommand::Knockdown { guid, seconds }));
            // From the 360 code (0x82324d28): whether it is a person (with a
            // state machine to knock down).
            let person = w.objects.contains_key(&guid);
            return Ok(MultiValue::from_vec(vec![Value::Boolean(person)]));
        }
        Ok(MultiValue::from_vec(vec![Value::Nil]))
    })?;

    let object = lib("Object")?;
    add(&object, "PlayAnimation", |w, _, a| {
        if let (Some(guid), Some(clip)) = (id(a.first()), text(a.get(1))) {
            w.commands
                .push(Command::Hijack(HijackCommand::PlayAnimation {
                    guid,
                    clip,
                    looped: on(a.get(2)),
                    channel: text(a.get(3)).unwrap_or_default(),
                    blend: num(a.get(4)).unwrap_or(0.0),
                }));
            // From the 360 code (0x82332370): true once it plays.
            return Ok(MultiValue::from_vec(vec![Value::Boolean(true)]));
        }
        Ok(MultiValue::from_vec(vec![Value::Nil]))
    })?;
    add(&object, "StopAnimationChannel", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            let channel = text(a.get(1)).unwrap_or_default();
            w.commands
                .push(Command::Hijack(HijackCommand::StopAnimation {
                    guid,
                    channel,
                }));
        }
        Ok(MultiValue::new())
    })?;
    // (parent, bone, template): a copy of the template hung off the
    // parent's node. The scripts keep the second value as the prop
    // (inferred: the first says it worked).
    add(&object, "Attach", |w, _, a| {
        let (Some(parent), Some(bone), Some(child)) = (id(a.first()), text(a.get(1)), id(a.get(2)))
        else {
            return Ok(MultiValue::from_vec(vec![Value::Nil, Value::Nil]));
        };
        // From the 360 code (`Object.Attach(parent, bone, child)`,
        // 0x82332750): a template's id makes a new object from it (the
        // hijacks' "attaching pistol": they keep the guid it answers); an
        // object in play is attached itself. Either way it answers true and
        // the attached object.
        let template = (crate::api::FIRST_TEMPLATE..crate::api::FIRST_SPAWNED).contains(&child);
        let name = w.objects.get(&child).map(|o| o.name.clone());
        let at = w.objects.get(&parent).map(|o| *o.position);
        let prop = match (name, at) {
            (Some(name), Some(at)) if template => Some(w.spawn(name, at, 0.0)),
            (Some(_), Some(_)) => Some(child),
            _ => None,
        };
        if let Some(prop) = prop {
            // The link table's record (0x823d9e10 from 0x82332750):
            // the bone's hash and the child ([`crate::links`]).
            w.links.attach(parent, m2_assets::name_hash(&bone), prop);
            w.commands.push(Command::Hijack(HijackCommand::Attach {
                parent,
                bone,
                prop,
            }));
        }
        Ok(MultiValue::from_vec(vec![
            Value::Boolean(prop.is_some()),
            prop.map_or(Value::Nil, guid_value),
        ]))
    })?;
    // From the 360 code (0x823328b8): whether it let go of something; no
    // child is false (inferred here: anything named is let go of; the 360
    // raises an error for a child that isn't on that parent).
    add(&object, "Detach", |w, _, a| {
        let Some(parent) = id(a.first()) else {
            return Ok(MultiValue::from_vec(vec![Value::Nil]));
        };
        let Some(prop) = id(a.get(1)) else {
            return Ok(MultiValue::from_vec(vec![Value::Boolean(false)]));
        };
        w.links.detach(parent, prop);
        w.commands
            .push(Command::Hijack(HijackCommand::Detach { parent, prop }));
        Ok(MultiValue::from_vec(vec![Value::Boolean(true)]))
    })?;
    for (name, flag) in [("DisablePhysics", false), ("EnablePhysics", true)] {
        let w = std::rc::Rc::clone(world);
        object.raw_set(
            name,
            safe_function(lua, move |_, args| {
                if let Some(guid) = id(args.front()) {
                    w.borrow_mut()
                        .commands
                        .push(Command::Hijack(HijackCommand::Physics { guid, on: flag }));
                }
                Ok(MultiValue::new())
            })?,
        )?;
    }
    add(&object, "SetVisible", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            let on = on(a.get(1));
            // Hidden, it is off screen for `Event.ObjectIsVisible`.
            if let Some(o) = w.objects.get_mut(&guid) {
                o.hidden = !on;
            }
            w.commands
                .push(Command::Hijack(HijackCommand::Visible { guid, on }));
            // From the 360 code (0x823319b0): whether it has a model to
            // show or hide (here: whether it is known).
            let known = w.objects.contains_key(&guid);
            return Ok(MultiValue::from_vec(vec![Value::Boolean(known)]));
        }
        Ok(MultiValue::from_vec(vec![Value::Nil]))
    })?;

    // (object, name): a hardpoint's place, as the game last gave it; else
    // the object's own place (inferred stand-in: the explosions it places
    // then go off at the vehicle's origin, a metre or two from the hatch).
    add(&object, "GetHardpointPosition", |w, _, a| {
        let (Some(guid), Some(name)) = (id(a.first()), text(a.get(1))) else {
            return Ok(MultiValue::new());
        };
        let at = w
            .hijack
            .hardpoints
            .get(&(guid, m2_assets::name_hash(&name)))
            .copied()
            .or_else(|| w.objects.get(&guid).map(|o| *o.position));
        Ok(MultiValue::from_vec(match at {
            Some(p) => p.map(|c| Value::Number(f64::from(c))).to_vec(),
            None => Vec::new(),
        }))
    })?;

    // `Player.GetCamera` is the api's (one registration: this one, a
    // fixed handle installed after it, hid the api's from every camera
    // call that names the camera by the player).

    let ai = lib("Ai")?;
    add(&ai, "Enable", |w, _, a| {
        if let Some(guid) = id(a.first()) {
            let on = on(a.get(1));
            w.commands
                .push(Command::Hijack(HijackCommand::Ai { guid, on }));
        }
        // From the 360 code (0x82311898): whether there was an AI.
        let there = id(a.first()).is_some_and(|g| w.objects.contains_key(&g));
        Ok(MultiValue::from_vec(vec![Value::Boolean(there)]))
    })?;

    let vehicle = lib("Vehicle")?;
    // (object, turret, on, ...): `"head"` on a person, `main_turret` on a
    // vehicle.
    add(&vehicle, "EnableTurret", |w, _, a| {
        if let (Some(guid), Some(turret)) = (id(a.first()), text(a.get(1))) {
            let on = on(a.get(2));
            w.commands
                .push(Command::Hijack(HijackCommand::Turret { guid, turret, on }));
            // From the 360 code (0x82347ba0): true.
            return Ok(MultiValue::from_vec(vec![Value::Boolean(true)]));
        }
        Ok(MultiValue::from_vec(vec![Value::Nil]))
    })?;
    // 0x82348488: (hijacker, hijackee, vehicle, script): the script object
    // is kept by a registry reference (0x82306FF8) in the hijacker's
    // `RuntimeHijackState` (0x836583EC), which `Vehicle.CancelHijack`
    // hands to `MrxActionHijack.ActionHijackCancel`.
    add(&vehicle, "HijackStart", |w, lua, a| {
        if let (Some(hero), Some(driver), Some(vehicle)) =
            (id(a.first()), id(a.get(1)), id(a.get(2)))
        {
            lua.set_named_registry_value(HIJACK_SCRIPT, a.get(3).cloned().unwrap_or(Value::Nil))?;
            w.hijack.current = Some((hero, driver, vehicle));
            w.commands.push(Command::Hijack(HijackCommand::Started {
                hero,
                driver,
                vehicle,
            }));
        }
        Ok(MultiValue::new())
    })?;
    // The hijacker takes the driver's seat.
    // 0x823486D8: with a hijack under way by `character` (its
    // `RuntimeHijackState`, 0x83658404), calls
    // `MrxActionHijack.ActionHijackCancel(script)` with the script object
    // the hijack started with; nothing returned. Its one caller in the
    // scripts is co-op's player-left handler.
    {
        let w = std::rc::Rc::clone(world);
        vehicle.raw_set(
            "CancelHijack",
            safe_function(lua, move |lua, args| {
                let Some(character) = id(args.iter().next()) else {
                    return Err(mlua::Error::runtime("Vehicle.CancelHijack: bad argument"));
                };
                let hijacking = w
                    .borrow()
                    .hijack
                    .current
                    .is_some_and(|(hero, _, _)| hero == character);
                if hijacking {
                    let script: Value = lua.named_registry_value(HIJACK_SCRIPT)?;
                    if let Value::Table(m) = lua.globals().get::<Value>("MrxActionHijack")?
                        && let Value::Function(f) = m.get::<Value>("ActionHijackCancel")?
                    {
                        f.call::<()>(script)?;
                    }
                }
                Ok(MultiValue::new())
            })?,
        )?;
    }
    add(&vehicle, "HijackComplete", |w, _, a| {
        let Some(hero) = id(a.first()) else {
            return Ok(MultiValue::new());
        };
        if let Some((_, _, vehicle)) = w.hijack.current.take()
            && let Some(o) = w.objects.get_mut(&hero)
        {
            o.not_driving = false;
            w.set_aboard(hero, Some(vehicle));
            w.riders.push(hero);
        }
        w.commands
            .push(Command::Hijack(HijackCommand::Completed { hero }));
        Ok(MultiValue::new())
    })?;
    add(&vehicle, "HijackAbort", |w, _, a| {
        if let Some(hero) = id(a.first()) {
            w.commands
                .push(Command::Hijack(HijackCommand::Aborted { hero }));
        }
        Ok(MultiValue::new())
    })?;
    add(&vehicle, "HijackAbortDone", |w, _, a| {
        if let Some(hero) = id(a.first()) {
            w.hijack.current = None;
            w.commands
                .push(Command::Hijack(HijackCommand::AbortDone { hero }));
        }
        Ok(MultiValue::new())
    })?;
    // A helicopter is hijacked only in the air (its script checks first).
    add(&vehicle, "IsFlying", |w, _, a| {
        let flying = id(a.first()).is_some_and(|g| w.hijack.flying.contains(&g));
        Ok(MultiValue::from_vec(vec![Value::Boolean(flying)]))
    })?;
    // Played here, never on another machine.
    add(&vehicle, "IsHijackRemote", |_, _, _| {
        Ok(MultiValue::from_vec(vec![Value::Boolean(false)]))
    })?;
    // The success flag and section number the scripts tell the engine:
    // nothing reads them back.
    add(
        &vehicle,
        "SetHijackSuccess",
        |_, _, _| Ok(MultiValue::new()),
    )?;
    add(&vehicle, "SetHijackState", |_, _, _| Ok(MultiValue::new()))?;

    let pg = lib("Pg")?;
    add(&pg, "Rumble", |w, _, a| {
        // From the 360 code (`lua_Pg_Rumble`, 0x82338D70): the rumble
        // queue's record (0x82206860) takes the second argument as its
        // seconds (0.25 without one); the pad's reader (0x8226F070) takes
        // that as the shake's length, and the third argument (1.0 without
        // one) is not read.
        if let Some(guid) = id(a.first()) {
            let seconds = num(a.get(1)).unwrap_or(0.25);
            w.commands
                .push(Command::Hijack(HijackCommand::Rumble { guid, seconds }));
        }
        Ok(MultiValue::new())
    })?;
    // (camera, preset, character, amplitude, seconds).
    let camera = lib("Camera")?;
    add(&camera, "Shake", |w, _, a| {
        let amplitude = num(a.get(3)).unwrap_or(0.0);
        let seconds = num(a.get(4)).unwrap_or(0.0);
        w.commands.push(Command::Hijack(HijackCommand::CameraShake {
            amplitude,
            seconds,
        }));
        // From the 360 code (0x82316e20): true when the object at the third
        // place has a place to shake from.
        let placed = id(a.get(2)).is_some_and(|g| w.objects.contains_key(&g));
        Ok(MultiValue::from_vec(vec![Value::Boolean(placed)]))
    })?;

    // The hijack waits for the atmosphere to stop changing before it
    // brightens the bloom.
    if let Value::Table(graphics) = globals.get::<Value>("Graphics")? {
        let atmosphere = match graphics.raw_get::<Value>("Atmosphere")? {
            Value::Table(t) => t,
            _ => {
                let t = host
                    .stub("Graphics.Atmosphere")
                    .map_err(mlua::Error::external)?;
                graphics.raw_set("Atmosphere", &t)?;
                t
            }
        };
        // The mission host answers it from the game's light
        // ([`crate::atmosphere_natives`]); a host without it, false.
        if !matches!(
            atmosphere.raw_get::<Value>("IsInterpolating")?,
            Value::Function(_)
        ) {
            atmosphere.raw_set("IsInterpolating", lua.create_function(|_, ()| Ok(false))?)?;
        }
    }
    Ok(())
}

/// How long hijack actions last: what the animation tables give each
/// character for an action in a vehicle, and the clips' lengths.
#[derive(Clone, Debug, Default)]
pub struct ClipTimes {
    /// Clip lengths, seconds, by name hash: the vehicles' clips in the
    /// hijack blocks (`hijack_m1a2_...`) and the people's in the vehicle
    /// animation groups (`vehiclenameanimgroup_m1a2`, ...).
    pub lengths: HashMap<u32, f64>,
    /// The stance/action table and the vehicle handle table.
    pub tables: Option<(AnimationTable, AnimationTable)>,
    /// `VehicleAnimationSet` class and name by template name, lower case.
    pub sets: HashMap<String, (u32, u32)>,
    /// Seats (name hash, hardpoint name hash) by template name, lower
    /// case ([`m2_engine::hijack::seat_links`]).
    pub seats: HashMap<String, Vec<(u32, Option<u32>)>>,
    /// Each `SeatLink` record whole (field name hash, word) by template
    /// name, lower case ([`m2_engine::hijack::seat_link_fields`]), and
    /// the names of the templates their words name (the seats' own
    /// templates, `Vehicle Seat (Tank Default) (Driver)`): for the log.
    pub seat_fields: HashMap<String, Vec<Vec<(u32, u32)>>>,
    pub seat_templates: HashMap<u32, String>,
    /// Parts' starting states (part node name hash, state) by template
    /// name, lower case ([`m2_engine::hijack::part_states`]).
    pub parts: HashMap<String, Vec<(u32, u32)>>,
}

impl ClipTimes {
    /// Reads them from an archive (`vz.wad`): the blocks holding clips
    /// of vehicles' people and hijacks, the tables and the templates.
    pub fn read<R: std::io::Read + std::io::Seek>(
        wad: &mut m2_assets::WadArchive<R>,
    ) -> Result<Self, m2_assets::WadError> {
        use m2_assets::animation::{ANIMATION_TYPE, Clip};
        use m2_assets::layer::TEMPLATE_DB_TYPE;
        use m2_assets::{BlockContents, Layer};
        let index = wad.index();
        let paths: Vec<String> = index
            .blocks()
            .iter()
            .map(|b| b.path.to_ascii_lowercase())
            .collect();
        // The blocks holding the tables and the template database.
        let wanted: std::collections::HashSet<usize> = index
            .assets()
            .iter()
            .filter(|a| {
                let t = index.type_hash(a);
                t == ANIMATION_TABLE_TYPE || t == TEMPLATE_DB_TYPE
            })
            .map(|a| usize::from(a.block))
            .collect();
        let mut out = Self::default();
        let (mut actions, mut vehicles) = (None, None);
        for (b, path) in paths.iter().enumerate() {
            let clips = ["hijack_", "vehiclenameanimgroup_", "vehicleclassanimgroup_"]
                .iter()
                .any(|p| path.contains(p));
            if !clips && !wanted.contains(&b) {
                continue;
            }
            let Ok(data) = wad.read_block(b) else {
                continue;
            };
            let Ok(contents) = BlockContents::parse(&data) else {
                continue;
            };
            for (e, asset) in contents.iter() {
                if clips
                    && e.type_hash == ANIMATION_TYPE
                    && let Ok(clip) = Clip::parse(asset)
                {
                    out.lengths
                        .insert(e.name_hash, f64::from(clip.header.duration));
                } else if e.type_hash == ANIMATION_TABLE_TYPE {
                    if e.name_hash == animation_table::ACTIONS {
                        actions = AnimationTable::parse(asset).ok();
                    } else if e.name_hash == animation_table::VEHICLE_ANIMATIONS {
                        vehicles = AnimationTable::parse(asset).ok();
                    }
                } else if e.type_hash == TEMPLATE_DB_TYPE
                    && let Ok(db) = Layer::parse(asset)
                {
                    let sets = m2_engine::hijack::animation_sets(&db);
                    let mut seats = m2_engine::hijack::seat_links(&db);
                    let mut parts = m2_engine::hijack::part_states(&db);
                    let mut fields = m2_engine::hijack::seat_link_fields(&db);
                    let names = db.names();
                    for row in fields.values().flatten() {
                        for (_, word) in row {
                            if let Some(n) = names.get(word) {
                                out.seat_templates.insert(*word, (*n).to_owned());
                            }
                        }
                    }
                    for (id, name) in names {
                        if let Some(&s) = sets.get(&id) {
                            out.sets.insert(name.to_ascii_lowercase(), s);
                        }
                        if let Some(s) = seats.remove(&id) {
                            out.seats.insert(name.to_ascii_lowercase(), s);
                        }
                        if let Some(f) = fields.remove(&id) {
                            out.seat_fields.insert(name.to_ascii_lowercase(), f);
                        }
                        if let Some(p) = parts.remove(&id) {
                            out.parts.insert(name.to_ascii_lowercase(), p);
                        }
                    }
                }
            }
        }
        out.tables = actions.zip(vehicles);
        Ok(out)
    }

    /// The clip the animation tables give a character in a vehicle of
    /// this animation set for a state and action, and its length when
    /// the clip was read.
    pub fn clip(
        &self,
        state: &str,
        action: &str,
        (class, name): (u32, u32),
    ) -> Option<(u32, Option<f64>)> {
        let (a, b) = self.tables.as_ref()?;
        let clip = animation_table::vehicle_clip(a, b, state, action, class, name)?;
        Some((clip, self.lengths.get(&clip).copied()))
    }

    /// [`clip`](Self::clip) for a character in `seat` (a name hash): the
    /// crewman a hijack throws out is in the driver's.
    pub fn seat_clip(
        &self,
        state: &str,
        action: &str,
        set: (u32, u32),
        seat: u32,
    ) -> Option<(u32, Option<f64>)> {
        let (a, b) = self.tables.as_ref()?;
        let clip = animation_table::seat_clip(a, b, state, action, set, Some(seat))?;
        Some((clip, self.lengths.get(&clip).copied()))
    }

    /// The clip a character sits in `seat` (a name hash) of a vehicle of
    /// this animation set with: the scripts' `InVehicle`, `Idle`.
    pub fn seated(&self, set: (u32, u32), seat: Option<u32>) -> Option<u32> {
        let (a, b) = self.tables.as_ref()?;
        animation_table::seat_clip(a, b, "InVehicle", "Idle", set, seat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Pad(HijackWorld, crate::events::Queues);

    impl World for Pad {
        fn position(&self, _: u32) -> Option<[f32; 3]> {
            None
        }
        fn is_alive(&self, _: u32) -> bool {
            true
        }
        fn vehicle_of(&self, _: u32) -> Option<u32> {
            None
        }
        fn player(&self) -> Option<u32> {
            Some(1)
        }
        fn is_awake(&self, _: u32) -> bool {
            true
        }
        fn inside(&self, _: u32, _: u32) -> Option<bool> {
            None
        }
        fn labelled(&self, _: &str) -> Vec<u32> {
            Vec::new()
        }
        fn hijack_presses(&self) -> &[(f64, u32)] {
            self.0.presses()
        }
        fn hijack_held_since(&self, b: u32) -> Option<f64> {
            self.0.held_since(b)
        }
        fn hijack_releases(&self) -> &[(f64, u32)] {
            self.0.releases()
        }
        fn take_messages(&mut self, channel: u8, most: usize) -> Vec<crate::events::Message> {
            self.1.take(channel, most)
        }
    }

    fn game(lua: &Lua, code: &str) -> Table {
        lua.load(code).eval().unwrap()
    }

    fn statuses(c: &MinigameCheck) -> Vec<&'static str> {
        c.fires.iter().map(|f| f.0).collect()
    }

    #[test]
    fn a_press_succeeds_on_its_button_and_fails_on_another() {
        let lua = Lua::new();
        let p = game(&lua, "return {1, 0.75, 'press', 5}");
        let mut pad = Pad::default();
        let c = check_minigame(&p, 0.0, 0.1, Some(0), None, None, &pad);
        assert!(c.fires.is_empty() && !c.done);
        pad.0.press(5, 0.0);
        let c = check_minigame(&p, 0.0, 0.2, Some(0), None, None, &pad);
        assert_eq!(statuses(&c), ["success"]);
        assert!(c.done);
        pad.0.press(6, 0.0);
        let c = check_minigame(&p, 0.0, 0.3, Some(1), None, None, &pad);
        assert_eq!(statuses(&c), ["failed"]);
    }

    #[test]
    fn a_press_made_as_the_prompt_shows_counts_but_not_one_before() {
        let lua = Lua::new();
        let p = game(&lua, "return {1, 1, 'press', 9}");
        let mut pad = Pad::default();
        pad.0.press(9, 1.9);
        pad.0.press(9, 2.0);
        let c = check_minigame(&p, 2.0, 2.05, None, None, None, &pad);
        assert_eq!(statuses(&c), ["success"]);
        let c = check_minigame(&p, 2.01, 2.05, None, None, None, &pad);
        assert!(c.fires.is_empty());
    }

    #[test]
    fn a_press_times_out() {
        let lua = Lua::new();
        let p = game(&lua, "return {1, 0.75, 'press', 5}");
        let c = check_minigame(&p, 1.0, 1.8, None, None, None, &Pad::default());
        assert_eq!(statuses(&c), ["timeout"]);
    }

    // `EvMinigame_Test` (0x82356730): a tap's update passes the seconds
    // since the last one (the first, since the test was made), so the
    // tug of war's `1 - value` rewards quick taps; another button fails.
    #[test]
    fn tapping_passes_the_time_since_the_last_tap_until_the_time_is_up() {
        let lua = Lua::new();
        let p = game(&lua, "return {1, 35, 'tap', 8}");
        let mut pad = Pad::default();
        for t in [0.5, 1.0, 2.5] {
            pad.0.press(8, t);
        }
        let c = check_minigame(&p, 0.0, 3.0, None, None, None, &pad);
        assert_eq!(statuses(&c), ["update", "update", "update"]);
        let worth: Vec<f64> = c.fires.iter().map(|f| 1.0 - f.1.unwrap()).collect();
        assert_eq!(worth, [0.5, 0.5, -0.5]);
        assert!(!c.done);
        assert_eq!((c.read, c.updated), (3, Some(2.5)));
        // On from where it left off.
        pad.0.press(8, 2.7);
        let c = check_minigame(&p, 0.0, 3.0, Some(3), None, c.updated, &pad);
        assert!((c.fires[0].1.unwrap() - 0.2).abs() < 1e-9);
        let c = check_minigame(&p, 0.0, 35.0, Some(4), None, c.updated, &pad);
        assert_eq!(statuses(&c), ["timeout"]);
        // Another pad button fails it; a code outside the pad's doesn't.
        pad.0.press(99, 3.0);
        pad.0.press(7, 3.1);
        let c = check_minigame(&p, 0.0, 3.2, Some(4), None, Some(2.7), &pad);
        assert_eq!(statuses(&c), ["failed"]);
        assert!(c.done);
    }

    #[test]
    fn alternating_fails_on_a_button_outside_its_pair() {
        let lua = Lua::new();
        let p = game(&lua, "return {1, 10, 'alternate', 9, 10}");
        let mut pad = Pad::default();
        for b in [9, 10, 3] {
            pad.0.press(b, 0.0);
        }
        let c = check_minigame(&p, 0.0, 1.0, None, None, None, &pad);
        assert_eq!(statuses(&c), ["update", "update", "failed"]);
        assert!(c.done);
    }

    #[test]
    fn alternating_counts_only_changes_of_button() {
        let lua = Lua::new();
        let p = game(&lua, "return {1, 10, 'alternate', 9, 10}");
        let mut pad = Pad::default();
        for b in [9, 9, 10, 9] {
            pad.0.press(b, 0.0);
        }
        let c = check_minigame(&p, 0.0, 1.0, None, None, None, &pad);
        assert_eq!(c.fires.len(), 3);
        assert_eq!(c.last, Some(9));
    }

    /// What a hold of button 6 for 1.5 s, 5 s allowed, made at 10 s,
    /// answers at `now`.
    fn hold_at(now: f64, pad: &Pad) -> MinigameCheck {
        let lua = Lua::new();
        let p = game(&lua, "return {1, 5, 'hold', 6, 1.5}");
        check_minigame(&p, 10.0, now, None, None, None, pad)
    }

    // `EvMinigame_Test` (0x82356730), here to the end of the next three.
    #[test]
    fn a_hold_tells_the_share_of_its_time_until_it_is_up() {
        let mut pad = Pad::default();
        // Down before the test was made: that time doesn't count.
        pad.0.hold(6, true, 2.0);
        let c = hold_at(10.75, &pad);
        assert_eq!(c.fires, [("update", Some(0.5))]);
        assert!(!c.done);
        let c = hold_at(11.5, &pad);
        assert_eq!(c.fires, [("success", None)]);
        assert!(c.done);
    }

    #[test]
    fn a_hold_counts_from_when_it_was_asked_not_from_the_press() {
        let mut pad = Pad::default();
        let c = hold_at(11.0, &pad);
        assert!(c.fires.is_empty() && !c.done, "it waits for the press");
        pad.0.hold(6, true, 11.0);
        let c = hold_at(11.25, &pad);
        assert_eq!(statuses(&c), ["update"]);
        assert!((c.fires[0].1.unwrap() - 1.25 / 1.5).abs() < 1e-9);
        assert_eq!(statuses(&hold_at(11.5, &pad)), ["success"]);
    }

    #[test]
    fn a_hold_fails_once_let_go() {
        let mut pad = Pad::default();
        // Another try's, let go before this test was made.
        pad.0.hold(6, true, 8.0);
        pad.0.hold(6, false, 9.0);
        // Another button does nothing to it.
        pad.0.press(5, 10.2);
        pad.0.hold(5, true, 10.2);
        pad.0.hold(5, false, 10.3);
        assert!(hold_at(10.4, &pad).fires.is_empty());
        // Down and up again between two checks is let go all the same.
        pad.0.hold(6, true, 10.5);
        pad.0.hold(6, false, 10.5);
        let c = hold_at(10.6, &pad);
        assert_eq!(c.fires, [("failed", None)]);
        assert!(c.done);
    }

    #[test]
    fn a_hold_never_made_times_out() {
        let mut pad = Pad::default();
        let c = hold_at(15.0, &pad);
        assert!(c.fires.is_empty() && !c.done, "not until past its limit");
        assert_eq!(statuses(&hold_at(15.1, &pad)), ["timeout"]);
        pad.0.hold(6, true, 15.1);
        assert_eq!(statuses(&hold_at(15.1, &pad)), ["timeout"], "too late");
        // The limit is looked at first: held long enough only past it.
        let lua = Lua::new();
        let p = game(&lua, "return {1, 1, 'hold', 6, 1.5}");
        pad = Pad::default();
        pad.0.hold(6, true, 0.0);
        let c = check_minigame(&p, 0.0, 1.6, None, None, None, &pad);
        assert_eq!(statuses(&c), ["timeout"]);
    }

    // The 360 makes no event of a hold with no seconds (0x823563F8), as
    // `tankhijack` asks for one.
    #[test]
    fn a_hold_without_its_seconds_is_never_answered() {
        let lua = Lua::new();
        let p = game(&lua, "return {1, 2, 'hold', 5}");
        let mut pad = Pad::default();
        pad.0.hold(5, true, 0.0);
        let c = check_minigame(&p, 0.0, 1.0, None, None, None, &pad);
        assert!(c.fires.is_empty() && c.done);
    }

    // Through the event itself: it stays for the updates and is gone once
    // let go.
    #[test]
    fn a_hold_event_lasts_until_let_go() {
        let host = ScriptHost::new().unwrap();
        let lua = host.lua();
        let events = crate::events::Events::default();
        events.install(lua).unwrap();
        lua.load(
            "heard = {}
             Event.Create(Event.Minigame, {1, 35, 'hold', 8, 10},
                 function(self, status) table.insert(heard, status) end, {{}})",
        )
        .exec()
        .unwrap();
        let pad = std::cell::RefCell::new(Pad::default());
        pad.borrow_mut().0.hold(8, true, 0.0);
        events.update_shared(0.1, &pad);
        events.update_shared(0.1, &pad);
        pad.borrow_mut().0.hold(8, false, 0.2);
        events.update_shared(0.1, &pad);
        events.update_shared(0.1, &pad);
        let heard: Vec<String> = lua.load("return heard").eval().unwrap();
        assert_eq!(heard, ["update", "update", "failed"]);
        assert!(events.minigames().is_empty());
    }

    #[test]
    fn cancel_hijack_hands_the_script_its_object() {
        let host = ScriptHost::new().unwrap();
        let world: Shared = Default::default();
        crate::api::install(host.lua(), &world).unwrap();
        install(&host, &world).unwrap();
        let (cancelled, other): (bool, bool) = host
            .lua()
            .load(
                "local me = {name = 'hijack'}
                 local got = nil
                 MrxActionHijack = {ActionHijackCancel = function(o) got = o end}
                 Vehicle.CancelHijack(1)
                 local before = got
                 Vehicle.HijackStart(1, 2, 3, me)
                 Vehicle.CancelHijack(9)
                 local other = got == nil
                 Vehicle.CancelHijack(1)
                 return before == nil and got == me, other",
            )
            .eval()
            .unwrap();
        assert!(cancelled && other);
    }

    #[test]
    fn the_script_hears_each_answer_and_the_end_of_an_action() {
        let host = ScriptHost::new().unwrap();
        let lua = host.lua();
        let events = crate::events::Events::default();
        events.install(lua).unwrap();
        lua.load(
            "heard = {}\n\
             local function on(self, status, value) table.insert(heard, status .. ':' .. tostring(value)) end\n\
             Event.Create(Event.Minigame, {1, 35, 'tap', 8}, on, {{}})\n\
             Event.Create(Event.HumanActionComplete, {2}, function() table.insert(heard, 'done') end, {{}})",
        )
        .exec()
        .unwrap();
        let pad = std::cell::RefCell::new(Pad::default());
        events.update_shared(0.1, &pad);
        pad.borrow_mut().0.press(8, 0.0);
        pad.borrow_mut().0.press(8, 0.0);
        events.update_shared(0.1, &pad);
        {
            let mut pad = pad.borrow_mut();
            let action = ("ActionHijackHijackerA".into(), false);
            pad.0.actions.insert(2, action);
            assert!(pad.0.action_finished(2) && !pad.0.action_finished(2));
            pad.1.post(crate::events::Message::ActionDone(2));
        }
        events.update_shared(0.1, &pad);
        events.update_shared(0.1, &pad);
        let heard: Vec<String> = lua.load("return heard").eval().unwrap();
        assert_eq!(heard, ["update:0", "update:0", "done"]);
        // The tapping stays until the script deletes it or time runs out.
        assert_eq!(events.minigames().len(), 1);
    }
}
