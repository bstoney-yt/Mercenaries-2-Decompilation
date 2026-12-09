//! `Gui.FindGuiLocation(owner, guid)`: where an object shows on the
//! owner's screen, in the interface's 640 by 480 units. The tutorial's
//! arrows (`MrxGuiTutorial`) and the satellite view's markers
//! (`MrxGuiSatellite`) place themselves by it.
//!
//! From the 360 code (the native 0x8231ABA8, its projection 0x821B9CF8
//! and 0x821B9BC0):
//!
//! - Two guids are read; without both it answers nil. The owner picks the
//!   player's view (the second player's when the owner is the second, in
//!   split screen).
//! - The point is the object's place. A person (an object with the
//!   `Human` component, hash 0xAD431BF0) is looked at 1 m higher. Anything
//!   else with a physics body is looked at the middle of its box: both
//!   corners of the body's own box are put through its world transform,
//!   sorted per axis, and halved.
//! - The point goes through the view's view-projection matrix and is
//!   divided by its `w`; there is no test that it is in front of the
//!   camera (one behind comes out mirrored, and may land on the screen).
//!   Then x = (x + 1) w/2 and y = (1 - y) h/2 in the viewport's pixels.
//! - Outside the viewport's rectangle (edges included as inside) it
//!   answers nothing at all. Inside, it answers two numbers:
//!   x × 640 / (left + width) and y × 480 / (top + height).
//!
//! In the port: one player, whose viewport is the whole screen, so the
//! answer doesn't depend on the window's size. The view is rebuilt from
//! what the game tells the scripts of her camera each tick
//! ([`crate::api::Camera`]: eye, look, vertical field of view, aspect).
//!
//! Inferred:
//! - A person is an object labelled `Human`, `Soldier` or `Civilian` (the
//!   labels `Pg.FastCollectHumans` finds), or the player's own character;
//!   the port has no component table to look the `Human` component up in.
//! - Only objects the game reports a world box for (the loose goods it
//!   moves, [`crate::mission::Mission::set_bounds`]) are looked at their
//!   box's middle; the port knows no other body boxes here, so the rest
//!   (vehicles, props) are looked at their place.

use m2_math::glam::{Mat4, Vec3, Vec4};

use mlua::{Lua, MultiValue, Table, Value};

use crate::api::{Camera, ScriptWorld, Shared};
use crate::events::as_guid;
use crate::script::safe_function;

/// The interface's virtual screen (the 360's 640.0 and 480.0, 0x820F8CEC
/// and 0x820F8C10).
pub const GUI_SIZE: (f32, f32) = (640.0, 480.0);

/// How much higher a person is looked at, metres (0x820BAEE8).
pub const HUMAN_LIFT: f32 = 1.0;

/// The labels that make an object a person (see the module).
const PERSON_LABELS: [&str; 3] = ["Human", "Soldier", "Civilian"];

/// The point the native projects: a person's place 1 m up, else the
/// middle of its world box when it has one, else its place.
pub fn aim_point(place: Vec3, person: bool, world_box: Option<(Vec3, Vec3)>) -> Vec3 {
    if person {
        return place + Vec3::Y * HUMAN_LIFT;
    }
    match world_box {
        Some((a, b)) => (a.min(b) + a.max(b)) * 0.5,
        None => place,
    }
}

/// The view-projection of `camera` (right-handed, +y up).
pub fn view_proj(camera: &Camera) -> Option<Mat4> {
    let forward = Vec3::from(camera.forward).normalize_or_zero();
    if forward == Vec3::ZERO || camera.fov_y <= 0.0 || camera.aspect <= 0.0 {
        return None;
    }
    let view = Mat4::look_to_rh(Vec3::from(camera.eye), forward, Vec3::Y);
    let proj = Mat4::perspective_rh(camera.fov_y, camera.aspect, 0.1, camera.range.max(1.0));
    Some(proj * view)
}

/// Where `point` shows in GUI units through `view_proj` on a viewport at
/// (`left`, `top`) of `width` x `height` pixels, or `None` off it.
pub fn locate(
    view_proj: Mat4,
    point: Vec3,
    (left, top, width, height): (i32, i32, i32, i32),
) -> Option<(f32, f32)> {
    let clip = view_proj * Vec4::new(point.x, point.y, point.z, 1.0);
    let inv = 1.0 / clip.w;
    let (nx, ny) = (clip.x * inv, clip.y * inv);
    let px = (nx + 1.0) * width as f32 * 0.5;
    let py = (1.0 - ny) * height as f32 * 0.5;
    let (right, bottom) = ((left + width) as f32, (top + height) as f32);
    let inside = left as f32 <= px && px <= right && top as f32 <= py && py <= bottom;
    inside.then(|| (GUI_SIZE.0 / right * px, GUI_SIZE.1 / bottom * py))
}

/// The native's answer for `guid` in `world`, through her camera.
pub fn find(world: &ScriptWorld, guid: u32) -> Option<(f32, f32)> {
    let camera = world.camera.as_ref()?;
    let object = world.objects.get(&guid)?;
    let person = Some(guid) == world.player
        || PERSON_LABELS.iter().any(|l| {
            let (lower, as_is) = (
                m2_assets::name_hash(&l.to_ascii_lowercase()),
                m2_assets::name_hash(l),
            );
            object
                .label_hashes
                .iter()
                .any(|h| *h == lower || *h == as_is)
                || object.labels.iter().any(|n| n.eq_ignore_ascii_case(l))
        });
    let world_box = world
        .bounds
        .get(&guid)
        .map(|(lo, hi)| (Vec3::from(*lo), Vec3::from(*hi)));
    let point = aim_point(Vec3::from(object.position), person, world_box);
    // A whole-screen viewport: the answer is the same at any size.
    let (w, h) = (GUI_SIZE.0 as i32, GUI_SIZE.1 as i32);
    locate(view_proj(camera)?, point, (0, 0, w, h))
}

/// Puts `FindGuiLocation` in the `Gui` library table `gui`.
pub fn install(lua: &Lua, gui: &Table, world: &Shared) -> mlua::Result<()> {
    let w = std::rc::Rc::clone(world);
    gui.raw_set(
        "FindGuiLocation",
        safe_function(lua, move |_, args: MultiValue| {
            let a: Vec<Value> = args.into_iter().collect();
            // Both guids or a nil.
            let (Some(_owner), Some(guid)) =
                (a.first().and_then(as_guid), a.get(1).and_then(as_guid))
            else {
                return Ok(MultiValue::from_vec(vec![Value::Nil]));
            };
            Ok(match find(&w.borrow(), guid) {
                Some((x, y)) => MultiValue::from_vec(vec![
                    Value::Number(f64::from(x)),
                    Value::Number(f64::from(y)),
                ]),
                None => MultiValue::new(),
            })
        })?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> Camera {
        Camera {
            eye: [0.0, 0.0, 0.0],
            forward: [0.0, 0.0, -1.0],
            fov_y: 90f32.to_radians(),
            aspect: 4.0 / 3.0,
            range: 500.0,
        }
    }

    const SCREEN: (i32, i32, i32, i32) = (0, 0, 1280, 720);

    #[test]
    fn a_point_straight_ahead_is_the_screens_middle() {
        let vp = view_proj(&camera()).unwrap();
        let (x, y) = locate(vp, Vec3::new(0.0, 0.0, -10.0), SCREEN).unwrap();
        assert!(
            (x - 320.0).abs() < 1e-3 && (y - 240.0).abs() < 1e-3,
            "{x} {y}"
        );
    }

    /// At 90° from bottom to top, a point as high as it is far is on the
    /// top edge: still answered (edges count as inside); higher is not.
    #[test]
    fn the_edges_are_inside_and_beyond_them_is_nothing() {
        let vp = view_proj(&camera()).unwrap();
        let (_, y) = locate(vp, Vec3::new(0.0, 9.9999, -10.0), SCREEN).unwrap();
        assert!(y.abs() < 1e-2, "{y}");
        assert_eq!(locate(vp, Vec3::new(0.0, 10.5, -10.0), SCREEN), None);
        assert_eq!(locate(vp, Vec3::new(14.0, 0.0, -10.0), SCREEN), None);
    }

    /// The 360 doesn't test the side of the camera: a point behind it
    /// comes out mirrored through the middle.
    #[test]
    fn a_point_behind_the_camera_is_mirrored_not_refused() {
        let vp = view_proj(&camera()).unwrap();
        let (x, y) = locate(vp, Vec3::new(2.0, 3.0, 10.0), SCREEN).unwrap();
        let (fx, fy) = locate(vp, Vec3::new(-2.0, -3.0, -10.0), SCREEN).unwrap();
        assert!((x - fx).abs() < 1e-3 && (y - fy).abs() < 1e-3);
    }

    /// The answer is in 640 by 480 units whatever the viewport's pixels.
    #[test]
    fn the_answer_is_in_640_by_480_units() {
        let vp = view_proj(&camera()).unwrap();
        let p = Vec3::new(3.0, -2.0, -10.0);
        let a = locate(vp, p, (0, 0, 640, 480)).unwrap();
        let b = locate(vp, p, (0, 0, 1920, 1080)).unwrap();
        assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3);
    }

    #[test]
    fn a_person_is_looked_at_a_metre_up_and_a_body_at_its_box_middle() {
        let at = Vec3::new(5.0, 2.0, 1.0);
        assert_eq!(aim_point(at, true, None), Vec3::new(5.0, 3.0, 1.0));
        let b = (Vec3::new(4.0, 2.0, 0.0), Vec3::new(6.0, 4.0, 4.0));
        assert_eq!(aim_point(at, false, Some(b)), Vec3::new(5.0, 3.0, 2.0));
        // Corners in either order.
        assert_eq!(
            aim_point(at, false, Some((b.1, b.0))),
            Vec3::new(5.0, 3.0, 2.0)
        );
        assert_eq!(aim_point(at, false, None), at);
        // A person's lift wins over a box.
        assert_eq!(aim_point(at, true, Some(b)), Vec3::new(5.0, 3.0, 1.0));
    }

    /// Through the scripts: a soldier ahead answers two numbers (looked
    /// at a metre up), one to the side answers nothing, and a missing
    /// guid a nil.
    #[test]
    fn the_scripts_get_two_numbers_or_nothing() {
        use std::cell::RefCell;
        use std::rc::Rc;

        use crate::api::{self, Object};
        use crate::script::ScriptHost;

        let host = ScriptHost::new().unwrap();
        let world: Shared = Rc::new(RefCell::new(ScriptWorld::default()));
        api::install(host.lua(), &world).unwrap();
        {
            let mut w = world.borrow_mut();
            w.camera = Some(Camera {
                eye: [0.0, 1.0, 0.0],
                ..camera()
            });
            w.player = Some(1);
            w.objects.insert(1, Object::default());
            w.objects.insert(
                2,
                Object {
                    position: [0.0, 0.0, -10.0],
                    labels: vec!["Soldier".into()],
                    ..Object::default()
                },
            );
            w.objects.insert(
                3,
                Object {
                    position: [50.0, 0.0, -10.0],
                    ..Object::default()
                },
            );
        }
        let n: (Option<f64>, Option<f64>, usize, usize, bool) = host
            .lua()
            .load(
                r##"
                local me = Sys.StringToGuid("1")
                local x, y = Gui.FindGuiLocation(me, Sys.StringToGuid("2"))
                local side = select("#", Gui.FindGuiLocation(me, Sys.StringToGuid("3")))
                local bad = select("#", Gui.FindGuiLocation(me))
                return x, y, side, bad, Gui.FindGuiLocation(me) == nil
                "##,
            )
            .eval()
            .unwrap();
        let (x, y) = (n.0.unwrap(), n.1.unwrap());
        // A metre up from 0 is level with the eye: the screen's middle.
        assert!(
            (x - 320.0).abs() < 1e-3 && (y - 240.0).abs() < 1e-3,
            "{x} {y}"
        );
        assert_eq!((n.2, n.3, n.4), (0, 1, true));
    }
}
