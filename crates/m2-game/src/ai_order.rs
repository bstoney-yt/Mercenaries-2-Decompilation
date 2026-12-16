//! The `Ai.Goal` orders other than moving along a path or to a place:
//! getting into a seat and out of it, stopping, facing, speaking,
//! attacking, taking off and keeping within a boundary.
//!
//! From the 360 code (the goal builder 0x8230F920 and its readers, see
//! `docs/fidelity/lua-goals-event-queues-and-object-filters.md`):
//!
//! - `Enter` (0x8230EA20) needs a `Target` object; its `Role` is a mask of
//!   the seats it may take (0x8230CD20, [`role_mask`]). It reads no
//!   `Haste`, though the scripts give one.
//! - `Exit` and `Stop` read nothing.
//! - `Face` (0x8230E3A0) and `Speak` (0x8230F400) need a `Target`: an
//!   object, or with `Position` the place of it.
//! - `Attack` (0x8230E848) takes a `Location` before a `Target`.
//! - `HeliTakeoff` goes up from where it is.
//! - `MoveWithinBoundary` (0x8230E1D8) reads a place, `Radius` (10) and
//!   `Style`. The planner's goal switch (0x822DC468) has no case for its
//!   kind (0x19), so it is never planned: it fails as soon as it is
//!   looked at, whatever it was given, and its callback hears 0.
//! - `MoveToPos` (0x8230F2C0) reads its `Target` as a position and nothing
//!   else: `MrxApcDrop` gives it a `Location`, and gets no goal.
//! - A goal's `Priority`: see [`priority`].
//!
//! A goal without what it needs is not built: the AI keeps the goals it
//! had, and `Ai.Goal` answers nil.

use m2_assets::name_hash;
use mlua::{Table, Value};

/// What an order is aimed at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Aim {
    Object(u32),
    Place([f32; 3]),
}

/// An order ([the module](self)).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    /// Into a seat of `target` that `role` allows ([`role_mask`]).
    Enter {
        target: u32,
        role: i32,
    },
    Exit,
    Stop,
    Face(Aim),
    Speak(Aim),
    Attack {
        aim: Aim,
        priority: f32,
    },
    HeliTakeoff,
    MoveWithinBoundary,
}

/// The seats a `Role` allows, as a mask over a seat's type (4 the driver's,
/// 2 a gunner's, 1 a passenger's: `m2_engine::ai_board::seat_type`).
///
/// From the 360 code (0x8230CD20): `driver` 4, `gunner` 2, `passenger` 1,
/// `nopassenger` -2, `nogunner` -3, `nodriver` -5; any other name, or
/// none, -1: every seat. Names are matched by their hash, in any case.
pub fn role_mask(role: Option<&str>) -> i32 {
    let Some(role) = role else { return -1 };
    let h = name_hash(role);
    [
        ("driver", 4),
        ("gunner", 2),
        ("passenger", 1),
        ("nopassenger", -2),
        ("nogunner", -3),
        ("nodriver", -5),
    ]
    .iter()
    .find(|(n, _)| name_hash(n) == h)
    .map_or(-1, |r| r.1)
}

/// A goal's `Priority`: a number, or `"loPri"` 0.25, `"medPri"` 3 or
/// `"hiPri"` 14, as written; 4.5 when left out, unknown or below 0
/// (0x8230CC50, 0x8230F920, [`crate::path_order`]).
pub fn priority(t: &Table) -> f32 {
    const DEFAULT: f32 = 4.5;
    let given = match t.raw_get::<Value>("Priority") {
        Ok(Value::Number(n)) => n as f32,
        Ok(Value::Integer(i)) => i as f32,
        Ok(Value::String(s)) => match &*s.as_bytes() {
            b"loPri" => 0.25,
            b"medPri" => 3.0,
            b"hiPri" => 14.0,
            _ => DEFAULT,
        },
        _ => DEFAULT,
    };
    if given < 0.0 { DEFAULT } else { given }
}

/// A goal table read as an order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Read {
    /// Not one of this module's goals.
    Other,
    /// One without what it needs: no goal is built.
    NotBuilt,
    Built(Order),
}

impl Read {
    /// Reads goal `name` with its `Target` and `Location` as given, and
    /// the rest from its table `t`; `place_of` is where an object is.
    pub fn goal(
        name: &str,
        t: &Table,
        target: Option<u32>,
        location: Option<[f32; 3]>,
        place_of: impl Fn(u32) -> Option<[f32; 3]>,
    ) -> Self {
        let target = target.filter(|&g| g != 0);
        // A `Target` given as a place: a list of its coordinates.
        let place = || match t.raw_get::<Value>("Target").ok()? {
            Value::Table(l) => Some([
                l.raw_get::<f32>(1).ok()?,
                l.raw_get::<f32>(2).ok()?,
                l.raw_get::<f32>(3).ok()?,
            ]),
            _ => None,
        };
        let aim = || target.map(Aim::Object).or_else(|| place().map(Aim::Place));
        let built = |o: Option<Order>| o.map_or(Read::NotBuilt, Read::Built);
        let is = |n: &str| name.eq_ignore_ascii_case(n);
        if is("Enter") {
            let role = t.raw_get::<Option<String>>("Role").ok().flatten();
            built(target.map(|target| Order::Enter {
                target,
                role: role_mask(role.as_deref()),
            }))
        } else if is("Exit") {
            Read::Built(Order::Exit)
        } else if is("Stop") {
            Read::Built(Order::Stop)
        } else if is("Face") {
            let there = matches!(t.raw_get::<Value>("Position"), Ok(Value::Boolean(true)));
            built(
                aim()
                    .map(|a| match a {
                        Aim::Object(g) if there => place_of(g).map_or(a, Aim::Place),
                        a => a,
                    })
                    .map(Order::Face),
            )
        } else if is("Speak") {
            built(aim().map(Order::Speak))
        } else if is("Attack") {
            built(
                location
                    .map(Aim::Place)
                    .or_else(|| target.map(Aim::Object))
                    .map(|aim| Order::Attack {
                        aim,
                        priority: priority(t),
                    }),
            )
        } else if is("HeliTakeoff") {
            Read::Built(Order::HeliTakeoff)
        } else if is("MoveWithinBoundary") {
            Read::Built(Order::MoveWithinBoundary)
        } else if is("MoveToPos") && place().is_none() {
            Read::NotBuilt
        } else {
            Read::Other
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, table: &str, target: Option<u32>, at: Option<[f32; 3]>) -> Read {
        let lua = mlua::Lua::new();
        let t: Table = lua.load(table).eval().unwrap();
        Read::goal(name, &t, target, at, |_| Some([1.0, 2.0, 3.0]))
    }

    /// 0x8230CD20's names and masks.
    #[test]
    fn a_role_names_the_seats_it_allows() {
        assert_eq!(role_mask(Some("driver")), 4);
        assert_eq!(role_mask(Some("Gunner")), 2);
        assert_eq!(role_mask(Some("passenger")), 1);
        assert_eq!(role_mask(Some("nodriver")), -5);
        assert_eq!(role_mask(Some("nogunner")), -3);
        assert_eq!(role_mask(Some("nopassenger")), -2);
        assert_eq!(role_mask(Some("cook")), -1);
        assert_eq!(role_mask(None), -1);
    }

    #[test]
    fn a_goal_without_what_it_needs_is_not_built() {
        assert_eq!(read("Enter", "{Role='driver'}", None, None), Read::NotBuilt);
        assert_eq!(
            read("Enter", "{Role='driver', Haste=1.5}", Some(9), None),
            Read::Built(Order::Enter { target: 9, role: 4 })
        );
        assert_eq!(read("Attack", "{}", None, None), Read::NotBuilt);
        assert_eq!(read("Face", "{}", None, None), Read::NotBuilt);
        // `MrxApcDrop`'s: a place given as `Location`, not `Target`.
        let at = Some([4.0, 5.0, 6.0]);
        assert_eq!(read("MoveToPos", "{}", None, at), Read::NotBuilt);
        assert_eq!(read("MoveTo", "{}", None, at), Read::Other);
    }

    #[test]
    fn an_attack_goes_by_its_place_first_and_a_face_by_its_targets() {
        let at = [4.0, 5.0, 6.0];
        assert_eq!(
            read("Attack", "{Priority='hiPri'}", Some(9), Some(at)),
            Read::Built(Order::Attack {
                aim: Aim::Place(at),
                priority: 14.0
            })
        );
        // `"MedPri"` is not `"medPri"`.
        assert_eq!(
            read("Attack", "{Priority='MedPri'}", Some(9), None),
            Read::Built(Order::Attack {
                aim: Aim::Object(9),
                priority: 4.5
            })
        );
        assert_eq!(
            read("Face", "{Position=true}", Some(9), None),
            Read::Built(Order::Face(Aim::Place([1.0, 2.0, 3.0])))
        );
        assert_eq!(
            read("Face", "{Target={7, 8, 9}}", None, None),
            Read::Built(Order::Face(Aim::Place([7.0, 8.0, 9.0])))
        );
    }
}
