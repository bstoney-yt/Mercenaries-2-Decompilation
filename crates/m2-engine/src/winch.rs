//! A helicopter's winch: its `Winch` component and the state of its
//! cable (the 360's `PhysicsActorWinch`, 0x823C5BA8, one a helicopter in
//! the store 0x83657220).
//!
//! From the 360 code:
//! - **The component** (`Winch`, registered 0x823AAF28, fields and
//!   defaults 0x823EC538): `Length` 5, `WinchBone`, `MagnetRadius` 1,
//!   `Deployed`, `CameraZoomOffset` -4, `CameraZoomOffsetAttached` 0,
//!   `VertFocusOffset` -7, `VertFocusOffsetAttached` -6, `CameraYawOffset`
//!   -35, `CameraPitchOffset` -14.324, `RetractAutodropWhenLengthShorter`
//!   10 000 000.
//! - **The actor** (built by 0x823FE8B0 through 0x821952E8): the cable is
//!   a chain of links 2 x 0.08 m long (+0x150); at most
//!   `max(7, trunc(Length x 6.25 + 1))` of them (+0x160); it lets its
//!   cargo drop when retracted to `max(4, trunc(autodrop x 6.25))` links
//!   or fewer (+0x200). It starts deployed if `Deployed` is set (+0x140).
//! - **Its states** (+0x140; `Object.GetWinchState`'s names, 0x823336E8):
//!   0 retracted, 1 deployed, 2 deploying, 3 retracting.
//! - **Paying out and reeling in** (0x82197FC0, each step of the update
//!   0x82195780): deploying at 6 m/s, retracting at 3 m/s, in links of
//!   0.16 m; +0x16C is how far the end link is out (deploying, the part
//!   still to go; retracting, the part out). Links are added by 0x821962B8
//!   (two at once for the first) and taken by 0x82197360. Deploying, once
//!   all links are out and the end one fully (0x82196AC0) it is deployed;
//!   retracting, with no link left (0x82197360) it is retracted. Deployed
//!   with no links it pays them all out at once; retracted with links, it
//!   takes them all in.
//! - **Its buttons** (0x82198118, actions 0xA4E4316F and 0xB422F25E, each
//!   on a press above 0): the first reels in a deployed or deploying
//!   winch. The second pays out a retracted one, or one retracting that
//!   isn't stretched; else, with cargo on and no more links out than the
//!   autodrop count, drops the cargo; else reels in a deployed or
//!   deploying one.
//! - **Stretched** (0x82198308): deployed, the cable is stretched when
//!   any two links next to each other are 4 x their length squared apart
//!   or more, or on average 1.21 x; stretched over 0.2 s, it drops its
//!   cargo, or with none reels in.
//! - **Cargo** (the update): reeling in with cargo on and no more links
//!   out than the autodrop count, or retracted, the cargo drops.
//!
//! - **The magnet** (0x82197710, each step of the update): what it takes
//!   ([`magnet`]); its search is a sphere twice `MagnetRadius` about the
//!   hook (0x825F7E60 shape, 0x82153748 query), its candidates' hang
//!   points their hardpoints (store 0x83652244) nearest the hook. The
//!   player has no hook button: the pad's input (0x824307C0) sends only
//!   the second of the two above, which pays out, drops and reels in by
//!   turns, from one button; the magnet hooks.
//! - **Deploying near the ground** (0x821962B8, before the first links
//!   only): a ray from 0.1 m above the bone to 1.0 m below it
//!   ([`DEPLOY_RAY`]), passing the helicopter. A hit sends the winch back
//!   to retracted and nothing goes out ([`Winch::ground_below`]).
//! - 0x824AFFD8 and 0x824B0440 are the network apply and encode of a
//!   winch's state (state, cargo flag, cargo handle), and 0x82458DB8 the
//!   co-op pass: not single-player input.
//!
//! Not ported here: when +0x168 (seconds empty) starts again from 0, the
//! links' bodies and their physics (0x821962B8,
//! 0x82196BB8, read through VMX), the attach and the hook (0x82195C30,
//! 0x82196238), and the sounds each change plays (0x82174F88). The hook
//! model's own bounds for the deploy ray (resource 0x42740E1B) are not
//! read: its defaults are used ([`DEPLOY_RAY`]).

use std::collections::HashMap;

use m2_assets::layer::Layer;
use m2_assets::name_hash;
use m2_math::glam::Vec3;

use crate::tuning::Table;

/// A link of the cable, metres (2 x 0.08, +0x150).
pub const LINK: f32 = 0.16;
/// Paying out, m/s (0x820B7B50).
pub const DEPLOY_SPEED: f32 = 6.0;
/// Reeling in, m/s (0x820C7A20).
pub const RETRACT_SPEED: f32 = 3.0;
/// How long the cable may be stretched before it gives (0x820B8054), s.
pub const STRETCH_GIVES: f32 = 0.2;

/// The `Winch` component's fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WinchParams {
    pub length: f32,
    pub bone: Option<u32>,
    pub magnet_radius: f32,
    pub deployed: bool,
    pub camera_zoom_offset: f32,
    pub camera_zoom_offset_attached: f32,
    pub vert_focus_offset: f32,
    pub vert_focus_offset_attached: f32,
    pub camera_yaw_offset: f32,
    pub camera_pitch_offset: f32,
    pub retract_autodrop_when_length_shorter: f32,
}

impl Default for WinchParams {
    /// 0x823EC538's defaults.
    fn default() -> Self {
        Self {
            length: 5.0,
            bone: None,
            magnet_radius: 1.0,
            deployed: false,
            camera_zoom_offset: -4.0,
            camera_zoom_offset_attached: 0.0,
            vert_focus_offset: -7.0,
            vert_focus_offset_attached: -6.0,
            camera_yaw_offset: -35.0,
            camera_pitch_offset: -14.324,
            retract_autodrop_when_length_shorter: 10_000_000.0,
        }
    }
}

/// Every template's `Winch`, by template id.
pub fn read(db: &Layer<'_>) -> HashMap<u32, WinchParams> {
    let t = Table::new(db, "Winch");
    let h = name_hash;
    let d = WinchParams::default();
    t.templates()
        .filter_map(|id| {
            let r = *t.of_template(id).first()?;
            let f = |name: &str, dflt: f32| t.float(r, h(name)).unwrap_or(dflt);
            Some((
                id,
                WinchParams {
                    length: f("Length", d.length),
                    bone: t.word(r, h("WinchBone")).filter(|&b| b != 0),
                    magnet_radius: f("MagnetRadius", d.magnet_radius),
                    deployed: t.word(r, h("Deployed")).is_some_and(|b| b != 0),
                    camera_zoom_offset: f("CameraZoomOffset", d.camera_zoom_offset),
                    camera_zoom_offset_attached: f(
                        "CameraZoomOffsetAttached",
                        d.camera_zoom_offset_attached,
                    ),
                    vert_focus_offset: f("VertFocusOffset", d.vert_focus_offset),
                    vert_focus_offset_attached: f(
                        "VertFocusOffsetAttached",
                        d.vert_focus_offset_attached,
                    ),
                    camera_yaw_offset: f("CameraYawOffset", d.camera_yaw_offset),
                    camera_pitch_offset: f("CameraPitchOffset", d.camera_pitch_offset),
                    retract_autodrop_when_length_shorter: f(
                        "RetractAutodropWhenLengthShorter",
                        d.retract_autodrop_when_length_shorter,
                    ),
                },
            ))
        })
        .collect()
}

/// A `ConnectPoint` (store 0x83652244; fields `Name`, `BoneName`, the
/// default record 0x823ECC70): where a winch may hang the template's
/// objects from, the node `bone` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectPoint {
    pub name: u32,
    pub bone: u32,
}

/// A `ConnectPoint` of this name keeps its object off every winch
/// (0x82195C30, through 0x823DA3C8). No template's has it.
pub const NOT_CONNECTABLE: u32 = 0xd211_1b26;

/// Every template's `ConnectPoint`s, by template id, in record order.
pub fn connect_points(db: &Layer<'_>) -> HashMap<u32, Vec<ConnectPoint>> {
    let t = Table::new(db, "ConnectPoint");
    t.templates()
        .map(|id| {
            let points = t
                .of_template(id)
                .iter()
                .filter_map(|r| {
                    Some(ConnectPoint {
                        name: t.word(r, name_hash("Name"))?,
                        bone: t.word(r, name_hash("BoneName"))?,
                    })
                })
                .collect();
            (id, points)
        })
        .collect()
}

/// Where cargo with `points` (each with its node's place in its space
/// where its model has it) hangs from (0x82195C30): `None` when it may
/// not be carried ([`NOT_CONNECTABLE`]); else the point nearest `hook`
/// of those its model has (`to_world` places one in the world), or
/// `Some(None)` with none, for the fallback
/// ([`crate::Physics::cargo_hang_point`]).
pub fn hang_point(
    points: &[(ConnectPoint, Option<Vec3>)],
    hook: Vec3,
    to_world: impl Fn(Vec3) -> Vec3,
) -> Option<Option<Vec3>> {
    if points.iter().any(|(p, _)| p.name == NOT_CONNECTABLE) {
        return None;
    }
    let mut best: Option<(f32, Vec3)> = None;
    for &(_, at) in points {
        let Some(at) = at else { continue };
        let d = to_world(at).distance_squared(hook);
        // The first of equals (the walk keeps a later one only nearer).
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, at));
        }
    }
    Some(best.map(|(_, at)| at))
}

/// The winch's state (+0x140), as `Object.GetWinchState` names it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum WinchState {
    #[default]
    Retracted = 0,
    Deployed = 1,
    Deploying = 2,
    Retracting = 3,
}

impl WinchState {
    /// `Object.GetWinchState`'s name (0x823336E8).
    pub fn name(self) -> &'static str {
        match self {
            WinchState::Retracted => "retracted",
            WinchState::Deployed => "deployed",
            WinchState::Deploying => "deploying",
            WinchState::Retracting => "retracting",
        }
    }

    /// `Object.SetWinchState`'s argument (0x823337E8): one of the names.
    pub fn named(name: &str) -> Option<Self> {
        [
            WinchState::Retracted,
            WinchState::Deployed,
            WinchState::Deploying,
            WinchState::Retracting,
        ]
        .into_iter()
        .find(|s| s.name().eq_ignore_ascii_case(name))
    }
}

/// What a step or a press asks of the cable's bodies and its cargo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// Links to add at the hook end, and to take off.
    pub add: usize,
    pub take: usize,
    /// The cargo is let go.
    pub drop: bool,
}

/// A winch's cable state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Winch {
    pub state: WinchState,
    /// Links out (+0x50), at most `max_links`.
    pub links: usize,
    pub max_links: usize,
    /// Links out at or under which reeling in drops the cargo (+0x200).
    pub autodrop_links: usize,
    /// How far the end link is out (+0x16C).
    pub end: f32,
    /// How long the cable has been stretched (+0x1FC), s.
    pub stretched: f32,
    /// Cargo is on it (+0x170).
    pub cargo: bool,
    /// Something lies within [`DEPLOY_RAY`] under its bone now: set by
    /// its owner each step before [`step_state`](Self::step_state) while
    /// no link is out. Paying out its first links then sends it back to
    /// retracted instead (0x821962B8).
    pub ground_below: bool,
}

/// The ray 0x821962B8 casts before its first links go out: from this far
/// above the winch's bone (0.1 m) straight down to this far below it
/// (0.4 m plus the hook model's two bounds, |0.3| + |-0.3| by default:
/// 1.0 m).
pub const DEPLOY_RAY: (f32, f32) = (0.1, 1.0);

impl Winch {
    /// 0x821952E8.
    pub fn new(p: &WinchParams) -> Self {
        Self {
            state: if p.deployed {
                WinchState::Deployed
            } else {
                WinchState::Retracted
            },
            links: 0,
            max_links: ((p.length * 6.25 + 1.0) as i32).max(7) as usize,
            autodrop_links: ((p.retract_autodrop_when_length_shorter * 6.25) as i32).max(4)
                as usize,
            end: 0.0,
            stretched: 0.0,
            cargo: false,
            ground_below: false,
        }
    }

    fn add(&mut self, n: usize, c: &mut Change) {
        // 0x821962B8: no more than the rest; the first goes out as two.
        let mut n = n.min(self.max_links - self.links);
        if n == 0 {
            return;
        }
        // Before the first links go out, the ground ray: something
        // under the bone sends it back to retracted, nothing out.
        if self.links == 0 && self.ground_below {
            self.state = WinchState::Retracted;
            return;
        }
        if n < 2 && self.links == 0 {
            self.end = 0.0;
            n = 2;
        }
        self.links += n;
        c.add += n;
    }

    fn take(&mut self, n: usize, c: &mut Change) {
        // 0x82197360: with two or fewer left, all of them.
        let n = if self.links.saturating_sub(n) < 2 {
            self.links
        } else {
            n
        };
        if self.links - n <= self.autodrop_links && self.cargo {
            self.drop(c);
        }
        self.links -= n;
        c.take += n;
        if self.links == 0 {
            self.state = WinchState::Retracted;
            self.end = 0.0;
        }
    }

    fn drop(&mut self, c: &mut Change) {
        if self.cargo {
            self.cargo = false;
            c.drop = true;
        }
    }

    /// The first button (0xA4E4316F): reel in.
    pub fn press_retract(&mut self) {
        if matches!(self.state, WinchState::Deployed | WinchState::Deploying) {
            self.state = WinchState::Retracting;
        }
    }

    /// The second button (0xB422F25E): pay out, drop, or reel in.
    pub fn press_deploy(&mut self) -> Change {
        let mut c = Change::default();
        match self.state {
            WinchState::Retracted => self.state = WinchState::Deploying,
            WinchState::Retracting if self.stretched == 0.0 => {
                self.state = WinchState::Deploying;
            }
            _ if self.cargo && self.links <= self.autodrop_links => self.drop(&mut c),
            WinchState::Deployed | WinchState::Deploying => {
                self.state = WinchState::Retracting;
            }
            WinchState::Retracting => {}
        }
        c
    }

    /// One step of `dt` (0x82195780's state work and 0x82198308);
    /// `stretched`: the links are as far apart as 0x82198308 counts as
    /// stretched. [`step_state`](Self::step_state) then
    /// [`step_stretch`](Self::step_stretch), with nothing between (the
    /// 360's update runs the magnet between them).
    pub fn step(&mut self, dt: f32, stretched: bool) -> Change {
        let mut c = self.step_state(dt);
        let s = self.step_stretch(dt, stretched);
        c.add += s.add;
        c.take += s.take;
        c.drop |= s.drop;
        c
    }

    /// The first part of a step (0x82195780): the state's work, paying
    /// out or reeling in, and the cargo dropped reeling in.
    pub fn step_state(&mut self, dt: f32) -> Change {
        let mut c = Change::default();
        match self.state {
            WinchState::Retracted => {
                if self.links > 0 {
                    self.take(self.links, &mut c);
                }
                self.end = 0.0;
            }
            WinchState::Deployed => {
                if self.links == 0 {
                    self.add(self.max_links, &mut c);
                }
            }
            WinchState::Deploying | WinchState::Retracting => self.pay(dt, &mut c),
        }
        // The cargo drops reeling in at the autodrop length, or retracted.
        if self.cargo
            && (self.state == WinchState::Retracted
                || self.state == WinchState::Retracting && self.links <= self.autodrop_links)
        {
            self.drop(&mut c);
        }
        c
    }

    /// The last part of a step, 0x82198308: stretched over 0.2 s, the
    /// cargo drops, or with none it reels in.
    pub fn step_stretch(&mut self, dt: f32, stretched: bool) -> Change {
        let mut c = Change::default();
        if self.state == WinchState::Deployed && self.links > 1 && stretched {
            self.stretched += dt;
        } else if self.state != WinchState::Retracting {
            // Not stretched, or retracted: it starts again.
            self.stretched = 0.0;
        }
        if self.stretched > STRETCH_GIVES {
            if self.cargo {
                self.drop(&mut c);
                self.stretched = 0.0;
            } else {
                self.state = WinchState::Retracting;
            }
        }
        c
    }

    /// 0x82197FC0.
    fn pay(&mut self, dt: f32, c: &mut Change) {
        let deploying = self.state == WinchState::Deploying;
        let rate = if deploying {
            DEPLOY_SPEED
        } else {
            RETRACT_SPEED
        };
        let left = if deploying { self.end } else { 1.0 - self.end };
        let go = rate * dt / LINK;
        if left > go {
            let rest = left - go;
            self.end = if deploying { rest } else { 1.0 - rest };
            self.settle();
            return;
        }
        if deploying && self.max_links == self.links {
            self.end = 0.0;
            self.settle();
            return;
        }
        let over = go - left;
        let mut n = over as usize;
        let part = over - n as f32;
        if part <= 0.0 {
            self.end = if deploying { 0.0 } else { 1.0 };
        } else {
            n += 1;
            self.end = if deploying { 1.0 - part } else { part };
        }
        if n == 0 {
            self.settle();
        } else if deploying {
            self.add(n, c);
        } else {
            self.take(n, c);
        }
    }

    /// 0x82196AC0: all out, deployed.
    fn settle(&mut self) {
        if self.state == WinchState::Deploying && self.end == 0.0 && self.links == self.max_links {
            self.state = WinchState::Deployed;
        }
    }

    /// How much cable is out, metres.
    pub fn length(&self) -> f32 {
        self.links as f32 * LINK
    }
}

/// The magnet's reach: twice `MagnetRadius` for the search (0x82197710's
/// sphere), `MagnetRadius` for the take.
pub const MAGNET_SEARCH: f32 = 2.0;
/// Seconds a winch hangs empty before its magnet looks (0x820C77A4).
pub const MAGNET_WAIT: f32 = 2.0;

/// How many times as big the first collision event of a car the winch
/// let go of is (from the 360 code: `Winch_ReleaseCargo` 0x82195FF8
/// gives each part of a kind-2 cargo Havok property 0x2006 = 120.0;
/// `Contact_PostCollisionEvent` 0x82162BB8 multiplies the next event's
/// size by the first side's 0x2006, then removes it from that actor's
/// every part, so it applies once).
pub const DROP_CRASH_SCALE: f32 = 120.0;

/// Something under the hook the magnet may take (0x82197710's loop).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MagnetCandidate {
    pub id: u32,
    /// Where it would hang from: its hardpoint nearest the hook, or the
    /// fallback point (0x82197C28) when it has none.
    pub at: Vec3,
    /// A shape of it meets the search sphere, [`MAGNET_SEARCH`] x
    /// `MagnetRadius` about the hook (0x82153748): its hang point may be
    /// well outside it.
    pub near: bool,
    /// It has a body with mass, is not the helicopter, has no hardpoint
    /// named 0xD2111B26, is not of kind 4, and says it may be carried
    /// (its vtable +0xC0).
    pub eligible: bool,
}

/// What the magnet does about what it finds ([`magnet`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Magnet {
    /// Hooks this candidate, at this point of it.
    Takes(u32, Vec3),
    /// Too far off, or the hook under it: draws the hook this way (a unit
    /// vector), at [`MAGNET_PULL`].
    Draws(Vec3),
}

/// How hard the magnet draws the hook link toward what it can't hook yet,
/// N (0x820F9854, given with the step's time to 0x821687C8).
pub const MAGNET_PULL: f32 = 4800.0;

/// It draws the hook to a point no more than this many `MagnetRadius`
/// away (its square, 2500, 0x820F8C98).
pub const MAGNET_PULL_REACH: f32 = 50.0;

/// 0x82197710: the winch's magnet. Deployed or deploying, empty, with
/// seven links or more out and empty for over two seconds (`empty`, its
/// +0x168), it looks at the eligible candidate whose hang point is
/// nearest the hook, of those near. One within `MagnetRadius` of the hook
/// that hangs below it (the way from the hook to it at no more than a
/// right angle to the way from the winch to the hook) it takes; else it
/// draws the hook toward that point.
pub fn magnet(
    w: &Winch,
    empty: f32,
    magnet_radius: f32,
    hook: Vec3,
    winch: Vec3,
    candidates: &[MagnetCandidate],
) -> Option<Magnet> {
    if !matches!(w.state, WinchState::Deployed | WinchState::Deploying)
        || w.cargo
        || w.links < 7
        || empty <= MAGNET_WAIT
    {
        return None;
    }
    let best = candidates
        .iter()
        .filter(|c| c.eligible && c.near)
        .min_by(|a, b| {
            a.at.distance_squared(hook)
                .total_cmp(&b.at.distance_squared(hook))
        })?;
    let off = hook - best.at;
    let (far, radius) = (off.length_squared(), magnet_radius * magnet_radius);
    if far < radius && (winch - hook).dot(off) >= 0.0 {
        return Some(Magnet::Takes(best.id, best.at));
    }
    (far < radius * MAGNET_PULL_REACH * MAGNET_PULL_REACH)
        .then(|| Magnet::Draws(-off.normalize_or_zero()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cargo_hangs_from_its_connect_point_nearest_the_hook() {
        let p = |name, bone| ConnectPoint { name, bone };
        let points = [
            (p(1, 10), Some(Vec3::new(0.0, 1.0, 2.0))),
            (p(2, 11), None),
            (p(3, 12), Some(Vec3::new(0.0, 1.0, -2.0))),
        ];
        let up = |v: Vec3| v + Vec3::Y * 5.0;
        assert_eq!(
            hang_point(&points, Vec3::new(0.0, 8.0, -3.0), up),
            Some(Some(Vec3::new(0.0, 1.0, -2.0)))
        );
        // None found on its model: the fallback.
        assert_eq!(hang_point(&points[1..2], Vec3::ZERO, up), Some(None));
        assert_eq!(hang_point(&[], Vec3::ZERO, up), Some(None));
        // One named 0xD2111B26: not carried at all.
        let barred = [(p(NOT_CONNECTABLE, 10), Some(Vec3::ZERO))];
        assert_eq!(hang_point(&barred, Vec3::ZERO, up), None);
    }

    fn heli() -> Winch {
        Winch::new(&WinchParams {
            length: 10.0,
            retract_autodrop_when_length_shorter: 2.0,
            ..WinchParams::default()
        })
    }

    #[test]
    fn the_magnet_takes_the_nearest_below_the_hook() {
        let mut w = heli();
        w.state = WinchState::Deployed;
        w.links = 10;
        let (hook, winch) = (Vec3::new(0.0, 10.0, 0.0), Vec3::new(0.0, 20.0, 0.0));
        let c = |id, y: f32, eligible| MagnetCandidate {
            id,
            at: Vec3::new(0.0, y, 0.0),
            near: true,
            eligible,
        };
        let under = [c(1, 9.5, true), c(2, 9.8, false), c(3, 9.2, true)];
        // Not yet empty two seconds.
        assert_eq!(magnet(&w, 1.0, 1.0, hook, winch, &under), None);
        assert_eq!(
            magnet(&w, 2.5, 1.0, hook, winch, &under),
            Some(Magnet::Takes(1, under[0].at))
        );
        // Its point above the hook, or past the radius: the hook is drawn
        // to it (0x82197710's other end), to fifty times the radius.
        let draws = |y| magnet(&w, 2.5, 1.0, hook, winch, &[c(4, y, true)]);
        assert_eq!(draws(10.5), Some(Magnet::Draws(Vec3::Y)));
        assert_eq!(draws(8.5), Some(Magnet::Draws(Vec3::NEG_Y)));
        assert_eq!(draws(-39.0), Some(Magnet::Draws(Vec3::NEG_Y)));
        assert_eq!(draws(-41.0), None);
        // None of its shapes meets the search: nothing.
        let off = MagnetCandidate {
            near: false,
            ..c(5, 9.5, true)
        };
        assert_eq!(magnet(&w, 2.5, 1.0, hook, winch, &[off]), None);
        // Too few links out, or cargo on.
        w.links = 6;
        assert_eq!(magnet(&w, 2.5, 1.0, hook, winch, &under), None);
    }

    // 0x821962B8: with the ground under the bone, paying out its first
    // links sends it back to retracted with nothing out; once links are
    // out the ray isn't cast again.
    #[test]
    fn it_wont_pay_out_its_first_links_onto_the_ground() {
        let dt = 1.0 / 60.0;
        let mut w = heli();
        w.ground_below = true;
        w.press_deploy();
        let mut added = 0;
        for _ in 0..30 {
            added += w.step(dt, false).add;
        }
        assert_eq!((w.state, w.links, added), (WinchState::Retracted, 0, 0));
        // Set deployed by a script: the same.
        w.state = WinchState::Deployed;
        assert_eq!(w.step(dt, false).add, 0);
        assert_eq!(w.state, WinchState::Retracted);
        // Clear of the ground it pays out, and the ground coming up under
        // it after that changes nothing.
        w.ground_below = false;
        w.press_deploy();
        while w.links == 0 {
            w.step(dt, false);
        }
        w.ground_below = true;
        for _ in 0..30 {
            w.step(dt, false);
        }
        assert!(w.links > 2 && w.state != WinchState::Retracted);
    }

    #[test]
    fn it_is_built_from_its_length() {
        let w = heli();
        assert_eq!((w.max_links, w.autodrop_links), (63, 12));
        assert_eq!(w.state, WinchState::Retracted);
        let d = Winch::new(&WinchParams {
            length: 0.1,
            deployed: true,
            ..WinchParams::default()
        });
        assert_eq!((d.max_links, d.state), (7, WinchState::Deployed));
        assert_eq!(WinchState::named("Deploying"), Some(WinchState::Deploying));
        assert_eq!(WinchState::Retracting.name(), "retracting");
    }

    #[test]
    fn it_pays_out_at_six_and_reels_in_at_three() {
        let mut w = heli();
        w.press_deploy();
        assert_eq!(w.state, WinchState::Deploying);
        let dt = 1.0 / 60.0;
        let mut t = 0.0;
        let mut added = 0;
        while w.state == WinchState::Deploying {
            added += w.step(dt, false).add;
            t += dt;
            assert!(t < 5.0);
        }
        // 63 links of 0.16 m at 6 m/s: 1.68 s.
        assert_eq!((w.state, w.links, added), (WinchState::Deployed, 63, 63));
        assert!((t - 63.0 * LINK / DEPLOY_SPEED).abs() < 0.05, "{t}");
        w.press_retract();
        let mut t = 0.0;
        while w.state == WinchState::Retracting {
            w.step(dt, false);
            t += dt;
            assert!(t < 10.0);
        }
        assert_eq!((w.state, w.links), (WinchState::Retracted, 0));
        assert!((t - 63.0 * LINK / RETRACT_SPEED).abs() < 0.1, "{t}");
    }

    #[test]
    fn the_cargo_drops_reeling_in_short_or_stretched() {
        let mut w = heli();
        w.state = WinchState::Deployed;
        w.step(0.1, false);
        w.cargo = true;
        // The second button with more out than the autodrop length reels
        // in; at the autodrop length the cargo drops.
        assert_eq!(w.press_deploy(), Change::default());
        assert_eq!(w.state, WinchState::Retracting);
        let mut dropped_at = None;
        for _ in 0..200 {
            if w.step(1.0 / 60.0, false).drop {
                dropped_at = Some(w.links);
                break;
            }
        }
        assert_eq!(dropped_at, Some(12));
        // Stretched over 0.2 s: the cargo drops, or with none it reels in.
        let mut w = heli();
        w.state = WinchState::Deployed;
        w.step(0.1, false);
        w.cargo = true;
        assert!(!w.step(0.15, true).drop);
        assert!(w.step(0.1, true).drop);
        assert_eq!(w.state, WinchState::Deployed);
        w.step(0.15, true);
        w.step(0.1, true);
        assert_eq!(w.state, WinchState::Retracting);
    }
}
