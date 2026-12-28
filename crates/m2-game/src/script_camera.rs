//! The scripts' camera: the camera a scene of theirs (cinematic mode)
//! looks through, as the 360's script camera controller keeps it.
//!
//! From the 360 code (class vtable 0x820f02e8, size 0x690; message
//! handler 0x824c73b8, update 0x824c75f0, constructor 0x824c7260):
//!
//! - An eye: an object (+0x624), its bone (+0x628) and a point
//!   (+0x618). `Camera.SetPosition` sets all three.
//! - A look: an object (+0x60c), its bone (+0x610) and a point (+0x600).
//!   With "along" (+0x614) the point is a direction instead.
//!   `Camera.SetLookAt` sets them, and `Camera.Follow` puts both eye and
//!   look on one object with "along" on.
//! - Two holds (+0x62c eye, +0x62d look) that stop either following its
//!   object (`Camera.Hold`).
//! - A blend (+0x630 elapsed, +0x634 duration, +0x638 the transform it
//!   starts from: `Camera.Blend`).
//!
//! Each update ([`ScriptCamera::update`]):
//! - The eye follows its object and the look its object, unless held.
//! - Only when one of them moved is the view rebuilt: from the eye towards
//!   the look point (or along the direction), with the world's up.
//! - While a blend runs, the view is moved from its start towards that new
//!   view: position by straight interpolation, turn by spherical, at
//!   t = elapsed / duration with no easing. The elapsed time grows only on
//!   those frames, and the blend ends once it reaches the duration.
//! - The engine zeroes the elapsed time only when the camera is made, so a
//!   second `Blend` on the same camera starts at once past its end and
//!   shows no blend. That is kept here.
//!
//! The camera the cinematic state makes (0x824453c0) is bound to the
//! player's character, eye and look, with "along" on. That is
//! [`ScriptCamera::on`].
//!
//! A bone's or hardpoint's place comes from the game, which poses the
//! models ([`ScriptCamera::bones`]): the eye and a look point stand at it,
//! and "along" looks against its z axis (from the 360 code: 0x824c77e8
//! negates the third axis of the node `Hardpoint_Find` 0x8241e3d0 gave),
//! where an object without the bone is looked along the way it faces, its
//! +z (0x82855fb8). Where eye and look are the same node and "along" is
//! off, it looks against that axis too (invented: from a point to itself
//! there is no direction).
//!
//! From the scripts, read in a mission log, the HQ briefings put eye and
//! look on one node: OilCon021's intercom scene on the set's `hp_camera_a`
//! and `hp_camera_b` in turn; OilCon002's cinematic on the player's
//! `Bone_Attach_Root`, the bone the cinematic state's camera is made on
//! ([`CINEMATIC_BONE`]), and its menu on the set's `hp_menu_camera`. That
//! the clip held on her moves her bone to frame the shot is shown by the
//! clips' data (docs/fidelity/gaps/hq-briefing-camera-axis-and-root.md).
//!
//! Stand-ins (inferred) for a bone the game has not told: it stands at its
//! object's place, and "along" looks the way the object faces. A look at
//! an object with no bone is raised by its box height times 0.85 for
//! people and 0.5 for anything else (from the 360 code). The box's height
//! comes from the game (its models' bounds); an object the game has no
//! model for is taken as flat.

use std::collections::HashMap;

use m2_math::glam::{Mat3, Quat, Vec3};

/// The share of a person's height a look at them is raised by (0.85 in
/// the 360 code); others are raised by [`OTHER_LOOK_RAISE`] of theirs.
pub const PERSON_LOOK_RAISE: f32 = 0.85;
pub const OTHER_LOOK_RAISE: f32 = 0.5;

/// Where an object stands, as the camera needs it: its place, the way it
/// faces (radians clockwise from +z) and its box's height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub position: Vec3,
    pub yaw: f32,
    pub height: f32,
    pub person: bool,
}

/// The camera's view: where it is and how it is turned (its forward is
/// the turn applied to +z).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub eye: Vec3,
    pub turn: Quat,
}

impl View {
    /// Looking from `eye` along `dir`, with the world's up.
    pub fn looking(eye: Vec3, dir: Vec3) -> Self {
        let f = dir.normalize_or(Vec3::Z);
        let right = Vec3::Y.cross(f).normalize_or(Vec3::X);
        let up = f.cross(right);
        Self {
            eye,
            turn: Quat::from_mat3(&Mat3::from_cols(right, up, f)),
        }
    }

    pub fn forward(&self) -> Vec3 {
        self.turn * Vec3::Z
    }
}

impl Default for View {
    fn default() -> Self {
        Self {
            eye: Vec3::ZERO,
            turn: Quat::IDENTITY,
        }
    }
}

/// One end of the camera: an object (0 for none), its bone (0 for none)
/// and a point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Anchor {
    pub object: u32,
    pub bone: u32,
    pub point: Vec3,
}

/// Where a bone stands in the world, and the way a camera on it looks:
/// against its z axis (0x824c77e8).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoneAt {
    pub position: Vec3,
    pub forward: Vec3,
}

/// The scripts' camera.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptCamera {
    pub view: View,
    pub eye: Anchor,
    pub look: Anchor,
    /// The look point is a direction.
    pub along: bool,
    pub hold_eye: bool,
    pub hold_look: bool,
    pub elapsed: f32,
    pub duration: f32,
    pub start: View,
    /// The bones the game has placed, by object and bone hash.
    pub bones: HashMap<(u32, u32), BoneAt>,
}

impl ScriptCamera {
    /// The camera the cinematic state makes: eye and look on `object` and
    /// `bone`, along it (0x824c7260).
    pub fn on(object: u32, bone: u32) -> Self {
        let at = Anchor {
            object,
            bone,
            point: Vec3::ZERO,
        };
        Self {
            eye: at,
            look: at,
            along: true,
            ..Self::default()
        }
    }

    /// `Camera.SetPosition`'s message (0x7953668e): the eye's object, bone
    /// and point.
    pub fn set_position(&mut self, eye: Anchor) {
        self.eye = eye;
    }

    /// `Camera.SetLookAt`'s message (0x54e7bfed): the look's object, bone
    /// and point; `along` when its number is above 0.
    pub fn set_look_at(&mut self, look: Anchor, along: bool) {
        self.look = look;
        self.along = along;
    }

    /// `Camera.Follow`'s message (0x4580eaae): eye and look on one object
    /// and bone, along it.
    pub fn follow(&mut self, object: u32, bone: u32) {
        self.eye.object = object;
        self.eye.bone = bone;
        self.look.object = object;
        self.look.bone = bone;
        self.along = true;
    }

    /// `Camera.Hold`'s message (0x2125d0d6).
    pub fn hold(&mut self, eye: bool, look: bool) {
        self.hold_eye = eye;
        self.hold_look = look;
    }

    /// `Camera.Blend`'s message (0x6b5a3cf6): blend for `seconds` from the
    /// view as it is now. The elapsed time is left as it is.
    pub fn blend(&mut self, seconds: f32) {
        self.duration = seconds;
        self.start = self.view;
    }

    /// `Camera.SetYaw`'s message (0xc5f069bc): the view turned level to
    /// this yaw, radians, whatever way it looked. Where it stands stays, and
    /// the next [`update`](Self::update) that rebuilds the view replaces it.
    pub fn set_yaw(&mut self, radians: f32) {
        self.view.turn = Quat::from_rotation_y(radians);
    }

    /// One update, `dt` seconds on, finding objects with `place`. Returns
    /// whether the view was rebuilt.
    pub fn update(&mut self, dt: f32, place: &dyn Fn(u32) -> Option<Placed>) -> bool {
        let looked = self.track_look(place);
        let placed = self.track_eye(place);
        if !(looked || placed) {
            return false;
        }
        let dir = if self.along {
            self.look.point
        } else {
            self.look.point - self.eye.point
        };
        let target = View::looking(self.eye.point, dir);
        self.view = target;
        if self.duration > 0.0 {
            let t = self.elapsed / self.duration;
            self.view = View {
                eye: self.start.eye.lerp(target.eye, t),
                turn: self.start.turn.slerp(target.turn, t),
            };
            self.elapsed += dt;
            if self.elapsed >= self.duration {
                self.duration = 0.0;
            }
        }
        true
    }

    /// The look follows its object (0x824c77e8).
    fn track_look(&mut self, place: &dyn Fn(u32) -> Option<Placed>) -> bool {
        if self.hold_look || self.look.object == 0 {
            return false;
        }
        let Some(p) = place(self.look.object) else {
            return false;
        };
        let facing = Vec3::new(p.yaw.sin(), 0.0, p.yaw.cos());
        let bone = self.bones.get(&(self.look.object, self.look.bone));
        self.look.point = if let Some(b) = bone {
            let same = (self.eye.object, self.eye.bone) == (self.look.object, self.look.bone);
            if self.along {
                b.forward
            } else if same {
                b.position + b.forward
            } else {
                b.position
            }
        } else if self.along {
            facing
        } else if self.look.bone != 0 {
            p.position
        } else {
            let share = if p.person {
                PERSON_LOOK_RAISE
            } else {
                OTHER_LOOK_RAISE
            };
            p.position + Vec3::Y * (p.height * share)
        };
        true
    }

    /// The eye follows its object (0x824c7a28).
    fn track_eye(&mut self, place: &dyn Fn(u32) -> Option<Placed>) -> bool {
        if self.hold_eye || self.eye.object == 0 {
            return false;
        }
        match place(self.eye.object) {
            Some(p) => {
                let bone = self.bones.get(&(self.eye.object, self.eye.bone));
                self.eye.point = bone.map_or(p.position, |b| b.position);
                true
            }
            None => false,
        }
    }
}

/// The bone the cinematic state's camera is put on (0x824453c0):
/// `Bone_Attach_Root`, whose name hashes to this.
pub const CINEMATIC_BONE: u32 = 0x31db_4f50;

/// The scripts' camera's place in the scripts' world.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cinematic {
    pub camera: ScriptCamera,
    /// Whether a script has addressed the camera (set it, followed,
    /// looked, held or blended). Until then the game keeps showing its
    /// own camera: without its bone's place the default camera's view would
    /// stand at her feet (inferred choice).
    pub directed: bool,
}

type Handler = fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>;

use mlua::{Lua, MultiValue, Table, Value};

use crate::api::ScriptWorld;

impl ScriptWorld {
    /// The cinematic state starts or ends: the scripts' camera is made on
    /// the player's character, or let go.
    pub fn cinematic_camera(&mut self, on: bool) {
        self.script_camera = match (on, self.player) {
            (true, Some(p)) => Some(Cinematic {
                camera: ScriptCamera::on(p, CINEMATIC_BONE),
                directed: false,
            }),
            _ => None,
        };
    }

    /// Moves the scripts' camera on by `dt` seconds, its objects where the
    /// scripts' world has them and as tall as `height` says (their models'
    /// bounds, from the game; none is flat).
    pub fn update_script_camera(&mut self, dt: f32, height: &dyn Fn(u32) -> Option<f32>) {
        let Some(mut c) = self.script_camera.take() else {
            return;
        };
        let place = |g: u32| {
            self.objects.get(&g).map(|o| {
                let person = o.player_controlled
                    || o.labels().iter().any(|l| {
                        ["human", "soldier", "civilian"]
                            .iter()
                            .any(|k| l.eq_ignore_ascii_case(k))
                    });
                Placed {
                    position: Vec3::from(o.position),
                    yaw: o.yaw,
                    height: height(g).unwrap_or(0.0),
                    person,
                }
            })
        };
        c.camera.update(dt, &place);
        self.script_camera = Some(c);
    }

    /// The `(object, bone)` pairs a script directing the camera has put its
    /// eye and look on, for the game to place
    /// ([`ScriptWorld::place_camera_bone`]).
    pub fn camera_bones_wanted(&self) -> Vec<(u32, u32)> {
        let Some(c) = self.script_camera.as_ref().filter(|c| c.directed) else {
            return Vec::new();
        };
        let mut wanted: Vec<(u32, u32)> = [c.camera.eye, c.camera.look]
            .iter()
            .filter(|a| a.object != 0 && a.bone != 0)
            .map(|a| (a.object, a.bone))
            .collect();
        wanted.dedup();
        wanted
    }

    /// Where `object`'s `bone` stands now, or that the game can't say.
    pub fn place_camera_bone(&mut self, object: u32, bone: u32, at: Option<BoneAt>) {
        if let Some(c) = self.script_camera.as_mut() {
            match at {
                Some(at) => c.camera.bones.insert((object, bone), at),
                None => c.camera.bones.remove(&(object, bone)),
            };
        }
    }

    /// The scripts' camera's view while a script directs it.
    pub fn script_view(&self) -> Option<View> {
        self.script_camera
            .as_ref()
            .filter(|c| c.directed)
            .map(|c| c.camera.view)
    }
}

pub(crate) fn install(
    lib: &dyn Fn(&str) -> mlua::Result<Table>,
    add: &dyn Fn(&Table, &str, Handler) -> mlua::Result<()>,
) -> mlua::Result<()> {
    let camera = lib("Camera")?;
    add(&camera, "SetPosition", set_position)?;
    add(&camera, "SetLookAt", set_look_at)?;
    add(&camera, "Follow", follow)?;
    add(&camera, "Hold", hold)?;
    add(&camera, "Blend", blend)?;
    add(&camera, "SetPitch", set_pitch)?;
    add(&camera, "SetYaw", set_yaw)?;
    add(&camera, "StopBlending", answered)?;
    Ok(())
}

fn guid(v: Option<&Value>) -> Option<u32> {
    crate::events::as_guid(v?)
}

fn number(v: Option<&Value>) -> Option<f32> {
    match v? {
        Value::Integer(i) => Some(*i as f32),
        Value::Number(n) => Some(*n as f32),
        _ => None,
    }
}

fn boolean(v: Option<&Value>) -> Option<bool> {
    match v? {
        Value::Boolean(b) => Some(*b),
        _ => None,
    }
}

fn hash(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::String(s) => Some(m2_assets::name_hash(&s.to_string_lossy())),
        Value::Integer(i) => Some(*i as u32),
        Value::Number(n) if n.is_finite() => Some(*n as i64 as u32),
        _ => None,
    }
}

fn one(v: Value) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_vec(vec![v]))
}

/// The camera a handle names: the game's one camera, named by the player
/// (`Player.GetCamera`). `None` is no handle (the natives answer nil).
fn handle(w: &ScriptWorld, a: &[Value]) -> Option<bool> {
    let g = guid(a.first())?;
    Some(Some(g) == w.player)
}

/// A point at `a[i]` (three numbers) and the index after it, or the origin
/// and `i` when there is none, as the 360's vector read leaves it.
fn point(a: &[Value], i: usize) -> (Vec3, usize) {
    match (number(a.get(i)), number(a.get(i + 1)), number(a.get(i + 2))) {
        (Some(x), Some(y), Some(z)) => (Vec3::new(x, y, z), i + 3),
        _ => (Vec3::ZERO, i),
    }
}

/// Runs `f` on the scripts' camera when the handle names the camera and a
/// scene has it: true; false when there is none (the 360 asks the
/// viewport's controller to be the script camera, kind 0xd); nil without
/// a handle.
fn direct(
    w: &mut ScriptWorld,
    a: &[Value],
    f: impl FnOnce(&mut ScriptCamera),
) -> mlua::Result<MultiValue> {
    let Some(named) = handle(w, a) else {
        return one(Value::Nil);
    };
    match w.script_camera.as_mut().filter(|_| named) {
        Some(c) => {
            f(&mut c.camera);
            c.directed = true;
            one(Value::Boolean(true))
        }
        None => one(Value::Boolean(false)),
    }
}

/// An anchor at `a[1]` on: a point, then an object and a bone, and the
/// index after them.
fn anchor(a: &[Value]) -> (Anchor, usize) {
    let (p, mut i) = point(a, 1);
    let object = guid(a.get(i)).unwrap_or(0);
    if guid(a.get(i)).is_some() {
        i += 1;
    }
    let bone = hash(a.get(i)).unwrap_or(0);
    if hash(a.get(i)).is_some() {
        i += 1;
    }
    (
        Anchor {
            object,
            bone,
            point: p,
        },
        i,
    )
}

/// `Camera.SetPosition(camera, [x, y, z], [object], [bone])` (0x82317118).
fn set_position(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let (eye, _) = anchor(a);
    direct(w, a, |c| c.set_position(eye))
}

/// `Camera.SetLookAt(camera, [x, y, z], [object], [bone], [along])`
/// (0x823172e0).
fn set_look_at(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let (look, i) = anchor(a);
    let along = boolean(a.get(i)).unwrap_or(false);
    direct(w, a, |c| c.set_look_at(look, along))
}

/// `Camera.Follow(camera, object, [bone])` (0x823176b0): nil without an
/// object.
fn follow(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(object) = guid(a.get(1)) else {
        return one(Value::Nil);
    };
    let bone = hash(a.get(2)).unwrap_or(0);
    direct(w, a, |c| c.follow(object, bone))
}

/// `Camera.Hold(camera, [eye], [look])` (0x823174f0): eye true unless
/// given, look as eye unless given.
fn hold(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let eye = boolean(a.get(1)).unwrap_or(true);
    let look = boolean(a.get(2)).unwrap_or(eye);
    direct(w, a, |c| c.hold(eye, look))
}

/// `Camera.Blend(camera, seconds)` (0x82317828): nil without seconds.
fn blend(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(s) = number(a.get(1)) else {
        return one(Value::Nil);
    };
    direct(w, a, |c| c.blend(s))
}

/// `Camera.SetPitch(camera, degrees)` (0x82316d10 through 0x82316a00):
/// as [`answered`], and on her camera the pitch message
/// ([`crate::api::Command::CameraPitch`]); nil without degrees.
fn set_pitch(w: &mut ScriptWorld, lua: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(degrees) = number(a.get(1)) else {
        return one(Value::Nil);
    };
    if handle(w, a) == Some(true) {
        w.commands
            .push(crate::api::Command::CameraPitch(degrees.to_radians()));
    }
    answered(w, lua, a)
}

/// `Camera.SetYaw(camera, degrees)` (0x82316ba8 through 0x82316a00): as
/// [`answered`], and the yaw message to the camera the view has: in a scene
/// the scripts' own ([`ScriptCamera::set_yaw`]), else hers
/// ([`crate::api::Command::CameraYaw`]); nil without degrees.
fn set_yaw(w: &mut ScriptWorld, lua: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(degrees) = number(a.get(1)) else {
        return one(Value::Nil);
    };
    if handle(w, a) == Some(true) {
        let radians = degrees.to_radians();
        match w.script_camera.as_mut() {
            // Not `directed` by it: a yaw alone gives the view no place.
            Some(c) => c.camera.set_yaw(radians),
            None => w.commands.push(crate::api::Command::CameraYaw(radians)),
        }
    }
    answered(w, lua, a)
}

/// `Camera.StopBlending(camera)` (0x82316da8 through 0x82316a00): true when
/// the handle names a camera, whatever drives it; nil without one. Its
/// effect on the view (the base camera's transition blend) is not
/// ported.
fn answered(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    match handle(w, a) {
        Some(named) => one(Value::Boolean(named)),
        None => one(Value::Nil),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(position: Vec3, yaw: f32) -> Placed {
        Placed {
            position,
            yaw,
            height: 1.8,
            person: true,
        }
    }

    #[test]
    fn a_camera_on_a_bone_looks_from_it_down_its_axis() {
        // As the briefings ask: eye and look on her `Bone_Attach_Root`.
        assert_eq!(m2_assets::name_hash("Bone_Attach_Root"), CINEMATIC_BONE);
        let at_bone = Anchor {
            object: 1,
            bone: CINEMATIC_BONE,
            point: Vec3::ZERO,
        };
        let feet = Vec3::new(3742.0, 449.85, -3843.0);
        let bone = BoneAt {
            position: feet + Vec3::new(1.0, 1.6, -2.0),
            forward: Vec3::new(-0.6, -0.1, 0.8).normalize(),
        };
        let place = |g: u32| (g == 1).then(|| at(feet, 0.0));
        for along in [true, false] {
            let mut c = ScriptCamera::default();
            c.set_position(at_bone);
            c.set_look_at(at_bone, along);
            c.bones.insert((1, CINEMATIC_BONE), bone);
            assert!(c.update(0.1, &place));
            assert!(c.view.eye.distance(bone.position) < 1e-3, "{along}");
            assert!(c.view.forward().distance(bone.forward) < 1e-3, "{along}");
        }
    }

    #[test]
    fn it_looks_from_its_eye_to_its_target_raised_by_its_height() {
        let mut c = ScriptCamera::default();
        c.set_position(Anchor {
            object: 1,
            ..Anchor::default()
        });
        c.set_look_at(
            Anchor {
                object: 2,
                ..Anchor::default()
            },
            false,
        );
        let place = |g: u32| match g {
            1 => Some(at(Vec3::new(0.0, 0.0, 0.0), 0.0)),
            2 => Some(at(Vec3::new(0.0, 0.0, 10.0), 0.0)),
            _ => None,
        };
        assert!(c.update(0.1, &place));
        assert_eq!(c.view.eye, Vec3::ZERO);
        let want = Vec3::new(0.0, 1.8 * PERSON_LOOK_RAISE, 10.0).normalize();
        assert!((c.view.forward() - want).length() < 1e-5);
    }

    #[test]
    fn following_looks_the_way_the_object_faces_and_holds_stop_it() {
        let mut c = ScriptCamera::on(1, 0x31db_4f50);
        let yaw = std::f32::consts::FRAC_PI_2;
        let place = |g: u32| (g == 1).then(|| at(Vec3::new(3.0, 1.0, 2.0), yaw));
        assert!(c.update(0.1, &place));
        assert_eq!(c.view.eye, Vec3::new(3.0, 1.0, 2.0));
        assert!((c.view.forward() - Vec3::X).length() < 1e-5);
        // Held both ways: nothing is rebuilt.
        c.hold(true, true);
        let moved = |g: u32| (g == 1).then(|| at(Vec3::new(9.0, 1.0, 2.0), 0.0));
        assert!(!c.update(0.1, &moved));
        assert_eq!(c.view.eye, Vec3::new(3.0, 1.0, 2.0));
    }

    /// The natives as a scene's script calls them.
    #[test]
    fn the_natives_direct_the_camera_only_in_a_scene() {
        use crate::api::{Object, Shared, install};
        use crate::script::ScriptHost;
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        {
            let mut w = world.borrow_mut();
            let mut hero = Object::new("Mattias", [0.0, 0.0, 0.0]);
            hero.player_controlled = true;
            w.insert(1, hero);
            w.player = Some(1);
            w.insert(2, Object::new("Fiona", [0.0, 0.0, 10.0]));
        }
        install(host.lua(), &world).unwrap();
        let lua = host.lua();
        let got = |code: &str| -> Value { lua.load(format!("return {code}")).eval().unwrap() };
        let cam = "Player.GetCamera(Player.GetLocalPlayer())";
        // No scene: false, as the gameplay camera isn't the script one.
        assert_eq!(
            got(&format!("Camera.Blend({cam}, 1)")),
            Value::Boolean(false)
        );
        assert_eq!(got("Camera.Blend(nil, 1)"), Value::Nil);
        assert_eq!(got(&format!("Camera.Blend({cam})")), Value::Nil);
        lua.load("Player.SetCinematicMode(true)").exec().unwrap();
        assert!(world.borrow().script_view().is_none());
        // From a point 5 m up, at Fiona.
        assert_eq!(
            got(&format!("Camera.SetPosition({cam}, 0, 5, 0)")),
            Value::Boolean(true)
        );
        assert_eq!(
            got(&format!(
                "Camera.SetLookAt({cam}, 0, 0, 0, Pg.GetGuidByName('Fiona'))"
            )),
            Value::Boolean(true)
        );
        // A point with no object: the eye stays where it was put (the
        // message clears the object), and the look follows Fiona.
        assert_eq!(
            world
                .borrow()
                .script_camera
                .as_ref()
                .unwrap()
                .camera
                .eye
                .object,
            0
        );
        world.borrow_mut().update_script_camera(0.1, &|_| None);
        let v = world.borrow().script_view().unwrap();
        assert_eq!(v.eye, Vec3::new(0.0, 5.0, 0.0));
        assert!((v.forward() - Vec3::new(0.0, -5.0, 10.0).normalize()).length() < 1e-5);
        // Hold's defaults, then the end of the scene lets it go.
        assert_eq!(got(&format!("Camera.Hold({cam})")), Value::Boolean(true));
        {
            let w = world.borrow();
            let c = &w.script_camera.as_ref().unwrap().camera;
            assert!(c.hold_eye && c.hold_look);
        }
        assert_eq!(
            got(&format!("Camera.SetPitch({cam}, 10)")),
            Value::Boolean(true)
        );
        assert_eq!(
            got(&format!("Camera.StopBlending({cam})")),
            Value::Boolean(true)
        );
        lua.load("Player.SetCinematicMode(false)").exec().unwrap();
        assert!(world.borrow().script_camera.is_none());
    }

    /// `Camera.SetYaw` (0x82316ba8) goes to the camera the view has: hers in
    /// play, the scripts' in a scene, which turns level to it (0x824c73b8).
    #[test]
    fn a_scripts_yaw_turns_the_camera_the_view_has() {
        use crate::api::{Command, Object, Shared, install};
        use crate::script::ScriptHost;
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        {
            let mut w = world.borrow_mut();
            w.insert(1, Object::new("Mattias", [0.0, 0.0, 0.0]));
            w.insert(2, Object::new("Fiona", [0.0, 0.0, 10.0]));
            w.player = Some(1);
        }
        install(host.lua(), &world).unwrap();
        let got = |code: &str| -> Value {
            let code =
                format!("local cam = Player.GetCamera(Player.GetLocalPlayer()) return {code}");
            host.lua().load(code).eval().unwrap()
        };
        let yaws = || -> Vec<f32> {
            let commands = world.borrow_mut().take_commands();
            let yaw = |c: Command| match c {
                Command::CameraYaw(y) => Some(y),
                _ => None,
            };
            commands.into_iter().filter_map(yaw).collect()
        };
        assert_eq!(got("Camera.SetYaw(cam, 90)"), Value::Boolean(true));
        assert_eq!(yaws(), [std::f32::consts::FRAC_PI_2]);
        // No camera of that handle; no handle; no angle.
        let fiona = "Camera.SetYaw(Pg.GetGuidByName('Fiona'), 90)";
        assert_eq!(got(fiona), Value::Boolean(false));
        assert_eq!(got("Camera.SetYaw(nil, 90)"), Value::Nil);
        assert_eq!(got("Camera.SetYaw(cam)"), Value::Nil);
        assert!(yaws().is_empty());
        // In a scene, held from 5 m up looking down at Fiona.
        got("Player.SetCinematicMode(true)");
        got("Camera.SetPosition(cam, 0, 5, 0)");
        got("Camera.SetLookAt(cam, 0, 0, 0, Pg.GetGuidByName('Fiona'))");
        world.borrow_mut().update_script_camera(0.1, &|_| None);
        got("Camera.Hold(cam)");
        assert_eq!(got("Camera.SetYaw(cam, 90)"), Value::Boolean(true));
        world.borrow_mut().update_script_camera(0.1, &|_| None);
        let v = world.borrow().script_view().unwrap();
        assert!(v.forward().distance(Vec3::X) < 1e-5, "{}", v.forward());
        assert_eq!(v.eye, Vec3::new(0.0, 5.0, 0.0));
        assert!(yaws().is_empty(), "her own camera is left alone");
    }

    /// The faction HQ briefings' camera (the log: "Position - 0x1::
    /// Bone_Attach_Root, LookAt - 0x1::Bone_Attach_Root"): before, the view
    /// stood at her feet looking level.
    #[test]
    fn a_briefings_camera_stands_where_the_game_says_her_bone_is() {
        use crate::api::{Object, Shared, install};
        use crate::script::ScriptHost;
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        {
            let mut w = world.borrow_mut();
            w.insert(1, Object::new("Chris", [3742.0, 449.85, -3843.0]));
            w.player = Some(1);
        }
        install(host.lua(), &world).unwrap();
        host.lua()
            .load(
                "Player.SetCinematicMode(true)
                 local cam, her = Player.GetCamera(), Player.GetLocalCharacter()
                 Camera.SetPosition(cam, her, 'Bone_Attach_Root')
                 Camera.SetLookAt(cam, her, 'Bone_Attach_Root', true)",
            )
            .exec()
            .unwrap();
        let mut w = world.borrow_mut();
        assert_eq!(w.camera_bones_wanted(), [(1, CINEMATIC_BONE)]);
        let bone = BoneAt {
            position: Vec3::new(3743.0, 451.4, -3845.0),
            forward: Vec3::new(-0.6, 0.0, 0.8),
        };
        w.place_camera_bone(1, CINEMATIC_BONE, Some(bone));
        w.update_script_camera(0.1, &|_| None);
        let v = w.script_view().unwrap();
        assert!(v.eye.distance(bone.position) < 1e-3, "{}", v.eye);
        assert!(v.forward().distance(bone.forward) < 1e-3);
        // The bone moves: the camera follows it.
        let moved = BoneAt {
            position: bone.position + Vec3::X,
            ..bone
        };
        w.place_camera_bone(1, CINEMATIC_BONE, Some(moved));
        w.update_script_camera(0.1, &|_| None);
        assert!(w.script_view().unwrap().eye.distance(moved.position) < 1e-3);
    }

    #[test]
    fn a_blend_runs_linearly_and_a_second_one_shows_nothing() {
        let mut c = ScriptCamera::on(1, 0);
        let p = std::cell::Cell::new(Vec3::ZERO);
        let place = |g: u32| (g == 1).then(|| at(p.get(), 0.0));
        c.update(0.0, &place);
        // Blend 1 s to a point 10 m on.
        c.blend(1.0);
        p.set(Vec3::new(10.0, 0.0, 0.0));
        for (frame, want) in [(0, 0.0), (1, 2.5), (2, 5.0), (3, 7.5)] {
            c.update(0.25, &place);
            assert!(
                (c.view.eye.x - want).abs() < 1e-4,
                "frame {frame}: {}",
                c.view.eye.x
            );
        }
        c.update(0.25, &place);
        assert_eq!(c.duration, 0.0);
        c.update(0.25, &place);
        assert_eq!(c.view.eye.x, 10.0);
        // A second blend: elapsed is still 1 s from the first, so its first
        // frame is already at its end (t = 1) and it ends at once.
        assert_eq!(c.elapsed, 1.0);
        c.blend(1.0);
        p.set(Vec3::new(20.0, 0.0, 0.0));
        c.update(0.25, &place);
        assert!((c.view.eye.x - 20.0).abs() < 1e-4, "{}", c.view.eye.x);
        assert_eq!(c.duration, 0.0);
    }
}
