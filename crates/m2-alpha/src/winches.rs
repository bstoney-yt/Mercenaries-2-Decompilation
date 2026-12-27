//! The helicopters' winches in play: each helicopter whose template has a
//! `Winch` gets the 360's winch state ([`m2_engine::winch::Winch`]) and,
//! once it pays out, its cable of links in the physics world
//! ([`m2_engine::Physics::add_cable`]).
//!
//! # Provenance
//!
//! From the 360 code:
//! - Which helicopters have one: a template's `Winch` component (the
//!   actor `PhysicsActorWinch` is built for it, 0x823FE8B0 ->
//!   0x821952E8), its params from that record.
//! - Where the cable hangs from (+0x1D0, 0x82198568, each step): the
//!   hardpoint `WinchBone` names, found by 0x8241E478 as a node of the
//!   helicopter's model by its name hash; finding none (no such node, no
//!   `WinchBone`), the helicopter's origin, and it still has its winch.
//! - Each physics step runs the winch's update (0x82195780): its state
//!   work (pay out, reel in, the stretch check 0x82198308) and what that
//!   asks of the links and the cargo. Here it runs as many times a frame
//!   as the physics steps ([`m2_engine::physics::frame_steps`]), each with
//!   a step's time.
//! - `Object.SetWinchState` sets the state (+0x140) and the update does
//!   the rest: deployed with no links pays them all out, retracted with
//!   links takes them in.
//! - Taking cargo (0x82195C30, for `Object.AttachCargoToWinch`
//!   0x82333460 and the magnet 0x82197710): only out (deployed or
//!   deploying), not a helicopter; it hangs from the cargo's
//!   `ConnectPoint` (store 0x83652244: `Name`, `BoneName`) whose node is
//!   nearest the hook, else the fallback point (0x82197C28,
//!   [`m2_engine::Physics::cargo_hang_point`]). Letting go (0x82195FF8)
//!   with cargo on starts the time hung empty again (+0x168), which
//!   grows each step while out and empty (0x82195780); the magnet looks
//!   once it is over two seconds. A step: the state's work, the magnet,
//!   the time hung empty, then the stretch check (0x82198308).
//! - `Object.IsWinched` (0x82333330) answers from the cargo's body's
//!   constraints the winch whose cargo (+0x170) it is: so the scripts
//!   hear of what a magnet took ([`Winches::told`]).
//! - The links' radius is 0.3 ([`m2_engine::physics::LINK_RADIUS`]) and
//!   the hook 320 kg, the other links 5 each.
//!
//! - What the magnet may take: anything whose main body has mass and is
//!   no helicopter, whatever it weighs: vehicles, and the props that are
//!   bodies of their own ([`crate::props::Props::loads_near`]). What it
//!   finds but can't hook yet it draws the hook to
//!   ([`m2_engine::winch::Magnet::Draws`]).
//! - The player's button ([`Winches::press`]): her helicopter's input
//!   (0x824307C0) sends 0xB422F25E on one press, the d-pad's left, and
//!   never 0xA4E4316F `WinchRetract`. From the game's texts: the hint
//!   `[Tutorial.Winch]` names that control `[sswitch]`, the secondary
//!   weapon's switch (the d-pad's left on foot too), so it is
//!   [`crate::input::Action::Explosive`] on the keys as on the pad.
//!
//! Not here, for want of 360 evidence or of the pieces it needs:
//! - People as cargo: whether their kind (1) says it may be carried
//!   (its vtable +0xC0) has not been read.
//! - A hardpoint record's own link radius (+0x1F4).

use std::collections::HashMap;

use m2_engine::physics::{CableId, LINK_RADIUS, frame_steps};
use m2_engine::winch::{
    Change, ConnectPoint, DEPLOY_RAY, MAGNET_PULL, MAGNET_SEARCH, MAGNET_WAIT, Magnet,
    MagnetCandidate, Winch, WinchParams, WinchState,
};
use m2_engine::{DebrisId, Physics, VehicleId};
use m2_math::glam::{Mat4, Vec3};

/// One helicopter's winch.
#[derive(Clone, Debug)]
pub struct HeliWinch {
    pub params: WinchParams,
    pub winch: Winch,
    /// Its `WinchBone` node, in the helicopter's space (its origin when
    /// it has none).
    pub at: Vec3,
    cable: Option<CableId>,
    /// What hangs on it.
    cargo: Option<VehicleId>,
    /// A loose body hanging on it instead (a delivery's crate, a prop).
    held: Option<DebrisId>,
    /// That body's prop, when its magnet took one of the world's.
    prop: Option<u32>,
    /// How long it has hung empty while out (+0x168), s.
    empty: f32,
    /// The cargo it has let go of since [`Winches::take_dropped`] last
    /// asked (0x82195FF8).
    dropped: Vec<VehicleId>,
    /// The props it has let go of, likewise ([`Winches::take_freed`]).
    freed: Vec<u32>,
}

/// What hangs, or might: a vehicle, or a prop by its entity and body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Vehicle(VehicleId),
    Prop(u32, DebrisId),
}

impl Load {
    fn place(self, physics: &Physics) -> Option<Mat4> {
        match self {
            Self::Vehicle(id) => physics.vehicle_transform(id),
            Self::Prop(_, id) => physics.debris_place(id),
        }
    }

    fn within(self, physics: &Physics, at: Vec3, reach: f32) -> bool {
        match self {
            Self::Vehicle(id) => physics.vehicle_within(id, at, reach),
            Self::Prop(_, id) => physics.debris_within(id, at, reach),
        }
    }
}

/// Something a winch might take: what is in play, its `ConnectPoint`s
/// with where each one's node is in its space (`None`: its model lacks
/// it), and whether it may be carried at all (no helicopter, kind 4;
/// every vehicle's vtable +0xC0, 0x822A2F80, answers yes).
#[derive(Clone, Debug)]
pub struct Cargo {
    pub id: Load,
    pub points: Vec<(ConnectPoint, Option<Vec3>)>,
    pub carriable: bool,
}

/// The winches of the helicopters in play, by physics id.
#[derive(Debug, Default)]
pub struct Winches {
    by_vehicle: HashMap<VehicleId, HeliWinch>,
    /// The vehicles looked at for a winch, with one or not.
    seen: std::collections::HashSet<VehicleId>,
    /// Each model's nodes (name hash, place in its space), as looked up.
    nodes: HashMap<u32, Vec<(u32, Vec3)>>,
    /// The cargo (guids) the scripts were told hangs on a winch.
    told: std::collections::HashSet<u32>,
    /// The props (entities) let go of since
    /// [`take_freed`](Self::take_freed).
    freed: Vec<u32>,
}

impl Winches {
    /// Gives `id` its winch, if it has none yet: `params` its template's,
    /// `at` its `WinchBone` node in its space.
    pub fn add(&mut self, id: VehicleId, params: WinchParams, at: Vec3) {
        self.by_vehicle.entry(id).or_insert_with(|| HeliWinch {
            params,
            winch: Winch::new(&params),
            at,
            cable: None,
            cargo: None,
            held: None,
            prop: None,
            empty: 0.0,
            dropped: Vec::new(),
            freed: Vec::new(),
        });
    }

    /// The cargo the winches have let go of since last asked, and the
    /// helicopter each hung from: one a player sits in has it land
    /// [`m2_engine::winch::DROP_CRASH_SCALE`] times as hard, once
    /// (0x82195FF8).
    pub fn take_dropped(&mut self) -> Vec<(VehicleId, VehicleId)> {
        self.by_vehicle
            .iter_mut()
            .flat_map(|(&by, w)| w.dropped.drain(..).map(move |cargo| (by, cargo)))
            .collect()
    }

    /// Her winch button (0xB422F25E, 0x82198118): pays out, or drops what
    /// hangs on a cable reeled in short, or reels in. Answers the state it
    /// goes to; `None`: the helicopter has no winch.
    pub fn press(&mut self, physics: &mut Physics, id: VehicleId) -> Option<WinchState> {
        let w = self.by_vehicle.get_mut(&id)?;
        let c = w.winch.press_deploy();
        apply(physics, id, w, c);
        Some(w.winch.state)
    }

    /// `id`'s winch: its bone in the helicopter's space, and how long its
    /// cable is paid out. `None`: it has none (yet).
    pub fn rig(&self, id: VehicleId) -> Option<(Vec3, f32)> {
        let w = self.by_vehicle.get(&id)?;
        Some((w.at, w.params.length))
    }

    /// Whether anything hangs on `id`'s winch.
    pub fn loaded(&self, id: VehicleId) -> bool {
        (self.by_vehicle.get(&id)).is_some_and(|w| w.cargo.is_some() || w.held.is_some())
    }

    /// The props hanging on winches: each entity, and whose winch.
    pub fn props_held(&self) -> Vec<(u32, VehicleId)> {
        (self.by_vehicle.iter())
            .filter_map(|(&id, w)| Some((w.prop?, id)))
            .collect()
    }

    /// The props let go of since the last call.
    pub fn take_freed(&mut self) -> Vec<u32> {
        let now = self
            .by_vehicle
            .values_mut()
            .flat_map(|w| std::mem::take(&mut w.freed));
        let mut out: Vec<u32> = now.collect();
        out.append(&mut self.freed);
        out
    }

    /// Where each winch whose magnet could look now has its hook, and how
    /// far it looks, m.
    pub fn searches(&self, physics: &Physics) -> Vec<(Vec3, f32)> {
        (self.by_vehicle.values())
            .filter(|w| ready(w))
            .filter_map(|w| {
                let hook = physics.cable_hook(w.cable?)?;
                Some((hook, w.params.magnet_radius * MAGNET_SEARCH))
            })
            .collect()
    }

    /// Model `model`'s nodes, looked up once by `find`.
    pub fn nodes(&mut self, model: u32, find: impl FnOnce() -> Vec<(u32, Vec3)>) -> &[(u32, Vec3)] {
        self.nodes.entry(model).or_insert_with(find)
    }

    /// Whether `id` is yet to be looked at for a winch (true once).
    pub fn unseen(&mut self, id: VehicleId) -> bool {
        self.seen.insert(id)
    }

    /// `id`'s winch's `Length` (its template's), m, and its bone in the
    /// helicopter's space: what a delivery's pilot is told of it.
    pub fn length(&self, id: VehicleId) -> Option<(f32, Vec3)> {
        self.by_vehicle.get(&id).map(|w| (w.params.length, w.at))
    }

    /// Where the hook of `id`'s winch hangs, with links out.
    pub fn hook(&self, physics: &Physics, id: VehicleId) -> Option<Vec3> {
        physics.cable_hook(self.by_vehicle.get(&id)?.cable?)
    }

    /// Whether `id`'s magnet (0x82197710) would take now something that
    /// hangs from `at`: for a thing that becomes a body only once hooked
    /// (what a pickup is sent for).
    pub fn magnet_takes(&self, physics: &Physics, id: VehicleId, at: Vec3) -> bool {
        let Some(w) = self.by_vehicle.get(&id).filter(|w| ready(w)) else {
            return false;
        };
        let (Some(hook), Some(t)) = (self.hook(physics, id), physics.vehicle_transform(id)) else {
            return false;
        };
        let candidate = MagnetCandidate {
            id: 0,
            at,
            near: at.distance(hook) <= w.params.magnet_radius * MAGNET_SEARCH,
            eligible: true,
        };
        let found = m2_engine::winch::magnet(
            &w.winch,
            w.empty,
            w.params.magnet_radius,
            hook,
            t.transform_point3(w.at),
            &[candidate],
        );
        matches!(found, Some(Magnet::Takes(..)))
    }

    /// `id`'s winch's state.
    pub fn state(&self, id: VehicleId) -> Option<WinchState> {
        self.by_vehicle.get(&id).map(|w| w.winch.state)
    }

    /// `Object.SetWinchState` (0x823337E8): the state as asked; the next
    /// steps pay out or reel in to match.
    pub fn set_state(&mut self, id: VehicleId, state: WinchState) {
        if let Some(w) = self.by_vehicle.get_mut(&id) {
            w.winch.state = state;
        }
    }

    /// Whether a winch's magnet could look now (0x82197710's own test:
    /// out, empty, seven links or more, empty over two seconds), so that
    /// what it might take is worth gathering.
    pub fn magnet_ready(&self) -> bool {
        self.by_vehicle.values().any(ready)
    }

    /// Notes that the scripts were told `cargo` (a guid) hangs on a
    /// winch, or no longer; answers whether they had been told it did.
    pub fn told(&mut self, cargo: u32, hangs: bool) -> bool {
        if hangs {
            !self.told.insert(cargo)
        } else {
            self.told.remove(&cargo)
        }
    }

    /// Whether vehicle `cargo` hangs on `id`'s winch.
    pub fn holds_vehicle(&self, id: VehicleId, cargo: VehicleId) -> bool {
        (self.by_vehicle.get(&id)).is_some_and(|w| w.cargo == Some(cargo))
    }

    /// Whether loose body `body` hangs on `id`'s winch.
    pub fn holds_body(&self, id: VehicleId, body: DebrisId) -> bool {
        (self.by_vehicle.get(&id)).is_some_and(|w| w.held == Some(body))
    }

    /// The helicopter whose winch `cargo` hangs on.
    pub fn carrier_of(&self, cargo: VehicleId) -> Option<VehicleId> {
        self.by_vehicle
            .iter()
            .find(|(_, w)| w.cargo == Some(cargo))
            .map(|(&id, _)| id)
    }

    /// `Object.AttachCargoToWinch` (0x82333460 -> 0x82195C30): hooks
    /// `cargo` on `carrier`'s winch at its hang point. False when the
    /// winch is not out or has too few links, or `cargo` may not hang.
    pub fn attach(&mut self, physics: &mut Physics, carrier: VehicleId, cargo: &Cargo) -> bool {
        let Some(w) = self.by_vehicle.get_mut(&carrier) else {
            return false;
        };
        hook_on(physics, w, cargo)
    }

    /// [`attach`](Self::attach) for a vehicle made for the cable (a
    /// delivery's): first put with the point it hangs from at the hook and
    /// going as `carrier` goes. A cable carrying a load further off than it
    /// is long counts as stretched and lets go after 0.2 s (0x82198308): the
    /// AMX30, put by the top of its box, hung 7.0 m down 5.1 m of cable and
    /// fell as soon as it was there (#1525).
    pub fn attach_under(
        &mut self,
        physics: &mut Physics,
        carrier: VehicleId,
        cargo: &Cargo,
    ) -> bool {
        // Found before it is moved: its shapes follow its body only at the
        // next step.
        let moved = match (cargo.id, self.hook(physics, carrier)) {
            (Load::Vehicle(id), Some(hook)) => hang_point(physics, cargo, hook)
                .zip(physics.vehicle_transform(id))
                .map(|(at, t)| (id, t, hook - t.transform_point3(at))),
            _ => None,
        };
        if !self.attach(physics, carrier, cargo) {
            return false;
        }
        if let Some((id, t, by)) = moved {
            let (_, turn, place) = t.to_scale_rotation_translation();
            let going = physics.vehicle_velocity(carrier);
            physics.place_vehicle(id, place + by, turn);
            physics.set_vehicle_velocity(id, going);
        }
        true
    }

    /// As [`attach`](Self::attach), a loose body (a delivery's crate) hooked
    /// at `at` in its own space: 0x82195C30 takes any object with a
    /// physics body. Out and with seven links or more, it lets go of what
    /// it had and hooks it (0x82195E58).
    pub fn attach_body(
        &mut self,
        physics: &mut Physics,
        carrier: VehicleId,
        body: DebrisId,
        at: Vec3,
    ) -> bool {
        let Some(w) = self.by_vehicle.get_mut(&carrier) else {
            return false;
        };
        if !matches!(w.winch.state, WinchState::Deployed | WinchState::Deploying) {
            return false;
        }
        let Some(cable) = w.cable else {
            return false;
        };
        let_go(physics, w);
        if !physics.cable_attach_debris(cable, body, at) {
            return false;
        }
        w.held = Some(body);
        w.winch.cargo = true;
        true
    }

    /// `Object.DetachCargoFromWinch` (0x82333640 -> 0x82195FF8): lets go.
    pub fn detach(&mut self, physics: &mut Physics, carrier: VehicleId) {
        if let Some(w) = self.by_vehicle.get_mut(&carrier) {
            let_go(physics, w);
        }
    }

    /// The frame's winch updates, one per physics step of `dt`'s frame
    /// (0x82195780): the state's work, then the magnet (0x82197710)
    /// among `cargo`, then the time hung empty. Answers what each winch
    /// took, (carrier, cargo).
    pub fn step(
        &mut self,
        physics: &mut Physics,
        dt: f32,
        cargo: &[Cargo],
    ) -> Vec<(VehicleId, Load)> {
        let mut took = Vec::new();
        let (n, each) = frame_steps(dt);
        for _ in 0..n {
            for (&id, w) in &mut self.by_vehicle {
                // What hung on it is gone from play (broken, taken away).
                if w.cargo
                    .is_some_and(|c| physics.vehicle_transform(c).is_none())
                    || w.held.is_some_and(|h| physics.debris_place(h).is_none())
                {
                    let_go(physics, w);
                }
                w.winch.ground_below = ground_below(physics, id, w);
                let c = w.winch.step_state(each);
                apply(physics, id, w, c);
                if let Some(taken) = magnet(physics, id, w, cargo, each) {
                    took.push((id, taken));
                }
                if w.cargo.is_none() && w.held.is_none() && w.winch.state != WinchState::Retracted {
                    w.empty += each;
                }
                let stretched = w.cable.is_some_and(|c| physics.cable_stretched(c));
                let c = w.winch.step_stretch(each, stretched);
                apply(physics, id, w, c);
            }
        }
        took
    }

    /// Lets the winches of vehicles gone from play go.
    pub fn retain(&mut self, live: impl Fn(VehicleId) -> bool) {
        let freed = &mut self.freed;
        self.by_vehicle.retain(|&id, w| {
            let stays = live(id);
            if !stays {
                freed.append(&mut w.freed);
                freed.extend(w.prop.take());
            }
            stays
        });
        self.seen.retain(|&id| live(id));
    }
}

/// 0x821962B8's ray before its first links go out: anything solid but the
/// helicopter itself from [`DEPLOY_RAY`]'s 0.1 m above its bone to 1.0 m
/// below it. Cast only while no link is out and it would pay out.
fn ground_below(physics: &Physics, id: VehicleId, w: &HeliWinch) -> bool {
    if w.winch.links > 0 || !matches!(w.winch.state, WinchState::Deployed | WinchState::Deploying) {
        return false;
    }
    let Some(bone) = physics
        .vehicle_transform(id)
        .map(|t| t.transform_point3(w.at))
    else {
        return false;
    };
    let (above, below) = DEPLOY_RAY;
    physics
        .cast_ray_past(bone + Vec3::Y * above, Vec3::NEG_Y, above + below, id)
        .is_some()
}

/// 0x82197710's own test before it looks.
fn ready(w: &HeliWinch) -> bool {
    matches!(w.winch.state, WinchState::Deployed | WinchState::Deploying)
        && w.cargo.is_none()
        && w.held.is_none()
        && w.winch.links >= 7
        && w.empty > MAGNET_WAIT
}

/// Whether what helicopter `by`'s winch let go of lands
/// [`m2_engine::winch::DROP_CRASH_SCALE`] times as hard, with the player in
/// vehicle `hers`.
///
/// From the 360 code: letting go (0x82195FF8) marks the cargo only when the
/// helicopter's physics actor answers yes at +0x30 (0x8217DC30, its byte
/// +0x40). That byte is set as people get in and out (0x82185408, through
/// +0x2C, 0x8217DC38): whether any of those in its seats is in the player
/// pool (0x824675F0, 0x83657FA8). So a delivery's helicopter, flown by the
/// AI, sets its load down as any other fall would (#1525: the jeep it
/// brought took 137 damage landing at 3.7 m/s).
pub fn lands_hard(by: VehicleId, hers: Option<VehicleId>) -> bool {
    hers == Some(by)
}

/// 0x82195FF8: lets the cargo go; with some on, the time hung empty
/// starts again (+0x168 to 0).
fn let_go(physics: &mut Physics, w: &mut HeliWinch) {
    if let Some(cable) = w.cable {
        physics.cable_detach(cable);
    }
    if let Some(cargo) = w.cargo.take() {
        w.empty = 0.0;
        w.dropped.push(cargo);
    }
    if w.held.take().is_some() {
        w.empty = 0.0;
    }
    w.freed.extend(w.prop.take());
    w.winch.cargo = false;
}

/// Where `cargo` hangs from in its space, with the hook at `hook`
/// (0x82195C30): its `ConnectPoint` nearest the hook, else the fallback
/// (0x82197C28); `None` when it may not hang.
fn hang_point(physics: &Physics, cargo: &Cargo, hook: Vec3) -> Option<Vec3> {
    if !cargo.carriable {
        return None;
    }
    let t = cargo.id.place(physics)?;
    match m2_engine::winch::hang_point(&cargo.points, hook, |p| t.transform_point3(p))? {
        Some(at) => Some(at),
        None => match cargo.id {
            Load::Vehicle(id) => physics.cargo_hang_point(id, hook),
            Load::Prop(_, id) => physics.debris_hang_point(id, hook),
        },
    }
}

/// 0x82195C30: out (deployed or deploying), it lets go of what it had
/// and hooks `cargo` (0x82195E58: seven links out or more).
fn hook_on(physics: &mut Physics, w: &mut HeliWinch, cargo: &Cargo) -> bool {
    if !matches!(w.winch.state, WinchState::Deployed | WinchState::Deploying) {
        return false;
    }
    let Some(cable) = w.cable else {
        return false;
    };
    let Some(hook) = physics.cable_hook(cable) else {
        return false;
    };
    let Some(at) = hang_point(physics, cargo, hook) else {
        return false;
    };
    let_go(physics, w);
    match cargo.id {
        Load::Vehicle(id) => {
            if !physics.cable_attach(cable, id, at) {
                return false;
            }
            w.cargo = Some(id);
        }
        Load::Prop(entity, id) => {
            if !physics.cable_attach_debris(cable, id, at) {
                return false;
            }
            w.held = Some(id);
            w.prop = Some(entity);
        }
    }
    w.winch.cargo = true;
    true
}

/// 0x82197710: the magnet takes the nearest eligible thing under the
/// hook ([`m2_engine::winch::magnet`]), its hang point as the hook
/// would take it, or draws the hook to it through this step of `dt`.
fn magnet(
    physics: &mut Physics,
    id: VehicleId,
    w: &mut HeliWinch,
    cargo: &[Cargo],
    dt: f32,
) -> Option<Load> {
    if !ready(w) {
        return None;
    }
    let cable = w.cable?;
    let hook = physics.cable_hook(cable)?;
    let reach = w.params.magnet_radius * MAGNET_SEARCH;
    let winch = physics.vehicle_transform(id)?.transform_point3(w.at);
    let others: Vec<&Cargo> = (cargo.iter())
        .filter(|c| c.id != Load::Vehicle(id))
        .collect();
    let candidates: Vec<MagnetCandidate> = others
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let t = c.id.place(physics)?;
            let at = hang_point(physics, c, hook);
            Some(MagnetCandidate {
                id: i as u32,
                at: at.map_or(t.w_axis.truncate(), |a| t.transform_point3(a)),
                near: c.id.within(physics, hook, reach),
                eligible: at.is_some(),
            })
        })
        .collect();
    let found = m2_engine::winch::magnet(
        &w.winch,
        w.empty,
        w.params.magnet_radius,
        hook,
        winch,
        &candidates,
    )?;
    match found {
        Magnet::Takes(i, _) => {
            let c = others[i as usize];
            hook_on(physics, w, c).then_some(c.id)
        }
        Magnet::Draws(way) => {
            physics.cable_pull_hook(cable, way * MAGNET_PULL, dt);
            None
        }
    }
}

/// Carries out what a step or a press asks of the cable.
fn apply(physics: &mut Physics, id: VehicleId, w: &mut HeliWinch, c: Change) {
    if c.drop {
        let_go(physics, w);
    }
    if c.add > 0 {
        if w.cable.is_none() {
            w.cable = physics.add_cable(id, w.at, LINK_RADIUS);
        }
        if let Some(cable) = w.cable {
            physics.cable_pay_out(cable, c.add);
        }
    }
    if c.take > 0
        && let Some(cable) = w.cable
    {
        physics.cable_reel_in(cable, c.take);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A body held still where a helicopter would hover (a tank's hull
    /// with no wheels: what flies it does not matter here).
    fn heli(p: &mut Physics) -> VehicleId {
        let spec = m2_engine::VehicleSpec {
            wheels: Vec::new(),
            tracked: false,
            ..crate::npc::tests::tank(Default::default())
        };
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 40.0, 0.0), 0.0);
        p.hold_vehicle(id, true);
        id
    }

    fn params() -> WinchParams {
        WinchParams {
            length: 5.0,
            ..WinchParams::default()
        }
    }

    #[test]
    fn a_deployed_winch_pays_out_its_links_and_reels_them_back_in() {
        let mut p = Physics::new();
        let id = heli(&mut p);
        let mut ws = Winches::default();
        ws.add(id, params(), Vec3::new(0.0, -1.0, 0.0));
        assert_eq!(ws.state(id), Some(WinchState::Retracted));
        let hook =
            |ws: &Winches, p: &Physics| ws.by_vehicle[&id].cable.and_then(|c| p.cable_hook(c));
        assert!(hook(&ws, &p).is_none());
        // Paid out at 6 m/s: 5 m (32 links) in a second, then deployed.
        ws.by_vehicle.get_mut(&id).unwrap().winch.press_deploy();
        for _ in 0..90 {
            ws.step(&mut p, 1.0 / 60.0, &[]);
            p.step_frame(1.0 / 60.0);
        }
        assert_eq!(ws.state(id), Some(WinchState::Deployed));
        let max = Winch::new(&params()).max_links;
        let w = &ws.by_vehicle[&id];
        assert_eq!(p.cable_links(w.cable.unwrap()), max);
        assert!(hook(&ws, &p).unwrap().y < 40.0);
        // Reeled in at 3 m/s: in after two seconds.
        ws.by_vehicle.get_mut(&id).unwrap().winch.press_retract();
        for _ in 0..150 {
            ws.step(&mut p, 1.0 / 60.0, &[]);
            p.step_frame(1.0 / 60.0);
        }
        assert_eq!(ws.state(id), Some(WinchState::Retracted));
        assert!(hook(&ws, &p).is_none());
    }

    #[test]
    fn the_scripts_setting_it_deployed_pay_it_all_out_at_once() {
        let mut p = Physics::new();
        let id = heli(&mut p);
        let mut ws = Winches::default();
        ws.add(id, params(), Vec3::ZERO);
        ws.set_state(id, WinchState::Deployed);
        ws.step(&mut p, 1.0 / 60.0, &[]);
        let max = Winch::new(&params()).max_links;
        assert_eq!(p.cable_links(ws.by_vehicle[&id].cable.unwrap()), max);
        ws.set_state(id, WinchState::Retracted);
        ws.step(&mut p, 1.0 / 60.0, &[]);
        assert_eq!(p.cable_links(ws.by_vehicle[&id].cable.unwrap()), 0);
        // One step per physics step: a 1/20 s frame is three, each paying
        // out 0.625 of a link; the first goes out as two with the end
        // link all the way in (0x821962B8), so the second adds one and
        // the third one more.
        ws.set_state(id, WinchState::Deploying);
        ws.step(&mut p, 1.0 / 20.0, &[]);
        assert_eq!(p.cable_links(ws.by_vehicle[&id].cable.unwrap()), 4);
    }

    /// A helicopter's winch, its bone 1 m under it (39 m up), set to
    /// deploy over flat ground whose top is `clear` metres under the
    /// bone; its state and links out after a second.
    fn deploy_over_ground(clear: f32) -> (Option<WinchState>, usize) {
        let mut p = Physics::new();
        let id = heli(&mut p);
        let top = 39.0 - clear;
        p.add_static(
            m2_engine::StaticKey::Object(1),
            &m2_engine::CollisionShape::cuboid(Vec3::new(20.0, 0.5, 20.0)),
            Vec3::new(0.0, top - 0.5, 0.0),
            m2_math::glam::Quat::IDENTITY,
        );
        p.step_frame(1.0 / 60.0);
        let mut ws = Winches::default();
        ws.add(id, params(), Vec3::new(0.0, -1.0, 0.0));
        ws.by_vehicle.get_mut(&id).unwrap().winch.press_deploy();
        for _ in 0..60 {
            ws.step(&mut p, 1.0 / 60.0, &[]);
            p.step_frame(1.0 / 60.0);
        }
        (ws.state(id), ws.by_vehicle[&id].winch.links)
    }

    // 0x821962B8: the ray from 0.1 m above the bone to 1.0 m below it.
    #[test]
    fn a_winch_over_the_ground_stays_in_and_one_clear_of_it_pays_out() {
        assert_eq!(deploy_over_ground(0.8), (Some(WinchState::Retracted), 0));
        let (state, links) = deploy_over_ground(1.2);
        assert_ne!(state, Some(WinchState::Retracted));
        assert!(links > 2, "{links} links out");
    }

    #[test]
    fn the_magnet_takes_what_hangs_under_the_hook_by_its_box_s_top() {
        let mut p = Physics::new();
        let id = heli(&mut p);
        let mut ws = Winches::default();
        ws.add(id, params(), Vec3::ZERO);
        // Retracted, nothing is taken.
        let spec = crate::npc::tests::tank(Default::default());
        let load = p.add_vehicle(&spec, Vec3::new(50.0, 0.0, 0.0), 0.0);
        p.hold_vehicle(load, true);
        let cargo = [Cargo {
            id: Load::Vehicle(load),
            points: Vec::new(),
            carriable: true,
        }];
        assert!(!ws.attach(&mut p, id, &cargo[0]));
        ws.by_vehicle.get_mut(&id).unwrap().winch.press_deploy();
        for _ in 0..60 {
            ws.step(&mut p, 1.0 / 60.0, &[]);
            p.step_frame(1.0 / 60.0);
        }
        // Under the hook, its box's top half a metre down: the magnet
        // looks once the winch has hung empty two seconds (the cable
        // swinging on, the hook within a metre of it).
        let hook = ws.by_vehicle[&id]
            .cable
            .and_then(|c| p.cable_hook(c))
            .unwrap();
        let w = &ws.by_vehicle[&id];
        assert!(w.empty > 0.9 && w.empty < 1.1, "{}", w.empty);
        let top = p.cargo_hang_point(load, hook).unwrap().y;
        let load2 = p.add_vehicle(&spec, hook - Vec3::Y * (top + 0.5), 0.0);
        p.hold_vehicle(load2, true);
        let cargo = [Cargo {
            id: Load::Vehicle(load2),
            points: Vec::new(),
            carriable: true,
        }];
        let mut took = Vec::new();
        for _ in 0..90 {
            took.extend(ws.step(&mut p, 1.0 / 60.0, &cargo));
            if !took.is_empty() {
                break;
            }
            p.step_frame(1.0 / 60.0);
        }
        assert_eq!(took, vec![(id, Load::Vehicle(load2))]);
        // The scripts hear of it once, and once it goes.
        assert!(!ws.told(9, true));
        assert!(ws.told(9, true));
        assert!(ws.told(9, false));
        assert!(!ws.told(9, false));
        assert_eq!(ws.carrier_of(load2), Some(id));
        assert!(ws.by_vehicle[&id].winch.cargo);
        // Let go: the time hung empty starts again, and what it let go
        // of is told once (0x82195FF8's mark for its landing).
        assert!(ws.take_dropped().is_empty());
        ws.detach(&mut p, id);
        assert_eq!(ws.carrier_of(load2), None);
        assert_eq!(ws.by_vehicle[&id].empty, 0.0);
        assert_eq!(ws.take_dropped(), vec![(id, load2)]);
        assert!(ws.take_dropped().is_empty());
        // A load made for the cable is brought to the hook, wherever it was
        // put (#1525: hung 2 m past the cable's end, it came off it).
        p.remove_vehicle(load2);
        let far = p.add_vehicle(&spec, hook - Vec3::Y * (top + 2.5) + Vec3::X, 0.0);
        let cargo = Cargo {
            id: Load::Vehicle(far),
            points: Vec::new(),
            carriable: true,
        };
        assert!(ws.attach_under(&mut p, id, &cargo));
        for _ in 0..60 {
            ws.step(&mut p, 1.0 / 60.0, &[]);
            p.step_frame(1.0 / 60.0);
        }
        assert_eq!(ws.carrier_of(far), Some(id));
        assert!(ws.take_dropped().is_empty());
        // Only from a helicopter the player is in does it land hard.
        assert!(lands_hard(id, Some(id)));
        assert!(!lands_hard(id, None));
        assert!(!lands_hard(id, Some(load2)));
        // A helicopter is never taken.
        let cargo = [Cargo {
            id: Load::Vehicle(load2),
            points: Vec::new(),
            carriable: false,
        }];
        assert!(!ws.attach(&mut p, id, &cargo[0]));
    }

    /// PmcCon013's task, flown: a prop asleep on the ground under a
    /// hovering helicopter is drawn to, hooked by nothing but the button
    /// and the magnet, carried onto a block `block` high, dropped there
    /// with the button, and lies still. The prop's height over where it
    /// lay for each quarter second of its last four.
    fn stack(piece: &m2_engine::physics::LoosePiece, params: WinchParams, block: f32) -> Vec<f32> {
        const DT: f32 = 1.0 / 60.0;
        let mut p = Physics::new();
        for (key, half, at) in [
            (1, Vec3::new(40.0, 0.5, 40.0), Vec3::new(0.0, -0.5, 0.0)),
            (
                2,
                Vec3::new(3.0, block * 0.5, 3.0),
                Vec3::new(10.0, block * 0.5, 0.0),
            ),
        ] {
            p.add_static(
                m2_engine::StaticKey::Object(key),
                &m2_engine::CollisionShape::cuboid(half),
                at,
                m2_math::glam::Quat::IDENTITY,
            );
        }
        let heli = heli(&mut p);
        let start = piece.from_model.inverse();
        let body = p.add_prop_body(piece, start, true);
        p.step_frame(DT);
        let load = Load::Prop(0xf9910, body);
        let cargo = [Cargo {
            id: load,
            points: Vec::new(),
            carriable: true,
        }];
        let low = p.debris_place(body).unwrap().w_axis.y;
        let top = (p.debris_hang_point(body, Vec3::Y * 50.0).unwrap()).y;
        // The hook `length` under it comes down to a metre over the top,
        // off to one side.
        let over = params.length + 1.0;
        let mut ws = Winches::default();
        ws.add(heli, params, Vec3::ZERO);
        let mut at = Vec3::new(0.8, top + over, 0.0);
        let mut fly = |ws: &mut Winches, p: &mut Physics, to: Vec3, seconds: f32| {
            let mut took = Vec::new();
            for _ in 0..(seconds / DT) as usize {
                at += (to - at).clamp_length_max(3.0 * DT);
                p.place_vehicle(heli, at, m2_math::glam::Quat::IDENTITY);
                took.extend(ws.step(p, DT, &cargo));
                p.step_frame(DT);
            }
            took
        };
        fly(&mut ws, &mut p, Vec3::new(0.8, top + over, 0.0), 0.5);
        assert_eq!(ws.press(&mut p, heli), Some(WinchState::Deploying));
        let took = fly(&mut ws, &mut p, Vec3::new(0.8, top + over, 0.0), 8.0);
        assert_eq!(took, vec![(heli, load)]);
        assert_eq!(ws.props_held(), vec![(0xf9910, heli)]);
        // It hangs still a while, then goes with the helicopter.
        let high = block + 4.0 + over;
        fly(&mut ws, &mut p, Vec3::new(0.0, high, 0.0), 12.0);
        let hung = p.debris_place(body).unwrap().w_axis.y;
        assert!(hung > block + 1.0, "carried up to {hung}");
        fly(&mut ws, &mut p, Vec3::new(10.0, high, 0.0), 12.0);
        let rest = block + top - low + params.length + 0.5;
        fly(&mut ws, &mut p, Vec3::new(10.0, rest, 0.0), 12.0);
        // The button lets it go, then reels the empty cable in.
        ws.press(&mut p, heli);
        assert!(ws.props_held().is_empty());
        assert_eq!(ws.take_freed(), vec![0xf9910]);
        assert_eq!(ws.press(&mut p, heli), Some(WinchState::Retracting));
        fly(&mut ws, &mut p, Vec3::new(10.0, rest, 0.0), 6.0);
        (0..16)
            .map(|_| {
                fly(&mut ws, &mut p, Vec3::new(10.0, high, 0.0), 0.25);
                p.debris_place(body).unwrap().w_axis.y - low
            })
            .collect()
    }

    #[test]
    fn a_crate_is_hooked_carried_and_stacked_with_the_one_button() {
        let piece = m2_engine::physics::LoosePiece::block(
            None,
            Vec3::new(0.0, 0.5, 0.0),
            Vec3::splat(0.5),
            200.0,
        );
        let params = WinchParams {
            magnet_radius: 2.0,
            ..params()
        };
        let heights = stack(&piece, params, 6.0);
        // Over 5 m up and not moving at all, as `PollHeight` asks.
        assert!(heights.iter().all(|h| *h > 5.0), "{heights:?}");
        assert!(heights.windows(2).all(|w| w[0] == w[1]), "{heights:?}");
    }
}
