//! A model's part state machines run over time once its object is
//! destroyed (a burning canopy coming down a piece at a time): the
//! messages each state takes, the states it sets, the messages it sends to
//! the model's other parts and the states it sets later, each part's
//! changes told by its node's name (the machine the scripts'
//! `OnStateChange` is told of: `Slice00`, a canopy's crown).
//!
//! **From the 360 code and the models' state machines** (`STAM`, read by
//! [`m2_assets::model::PartStates`]):
//!
//! - A part destroyed takes `DestroyMsg` or `0x3D0D4C99` (0x82289020,
//!   [`crate::destroy_route`]); a state's `0xE1142510` (`ON_MESSAGE`)
//!   names the state a message sends it to (0: none).
//! - Entering a state runs its commands in order: `SetState` on another
//!   part, `SendMessage` to another part ([`StateActs::told`]), and
//!   `0xBD3403A0`, a `SetState` after a delay of `a + r (b - a)` seconds
//!   (0x82231C58, `r` the engine's random fraction; [`StateActs::delayed`]),
//!   posted to the timed queue 0x83568398.
//! - The large jungle canopy (`jungle_env_largecanopy01`): its trunk,
//!   destroyed either way, enters `CollapseFireState` (a fire on node 4),
//!   tells the crown `Slice00` `0x1B071983` and is gone 2.5 to 3 s later;
//!   the crown goes to `0x3CC4E770` on that message and comes down
//!   (`CollapseFireState`, its burnt material's cue) 3 to 12 s later, and
//!   is destroyed 3 to 4.1 s after that.
//!
//! - `CreateObject` (0x82230030) sends a part off as an object of its
//!   own, made of the template its key names (the object's
//!   `OSMParameter` of that name, else the template so named), its
//!   machine starting in the state named; a key that names neither makes
//!   nothing, and the part stays ([`Runner::with_keys`]). For example: a burning palm's leaves in `FireDebrisState`, their
//!   embers (`0xE4AF6CDC`) and burning leaf (`0x602D65D7`); a palm shot
//!   down's in `DebrisState`. Their changes are the new objects'
//!   ([`Change::sent_off`]).
//!
//! **Inferred:** a machine starts in its `InitState`'s state (the part
//! whole), told of no change, or in `InitState` itself when that sets no
//! other state (from samples: the island fortress's `cf37044a`, which
//! takes `DestroyMsg` there); the random fraction is this module's own
//! (a fixed sequence per object, [`Runner::new`]'s `seed`), as the engine's
//! generator (0x8215E260) isn't followed.

use m2_assets::model::{PartStates, StateActs};

/// A part's state change, told by its machine's (node's) name hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub machine: u32,
    pub state: u32,
    /// The part went off as an object of its own (`CreateObject`), whose
    /// machine this is: the change is its, not the object's it left.
    pub sent_off: bool,
}

#[derive(Clone, Debug)]
struct Machine {
    node: Option<u16>,
    name: u32,
    states: Vec<u32>,
    acts: Vec<StateActs>,
    current: Option<u32>,
    /// Sent off as an object of its own ([`StateActs::creates`]).
    sent_off: bool,
}

/// The part machines of one object, from its destruction on.
#[derive(Clone, Debug)]
pub struct Runner {
    machines: Vec<Machine>,
    /// States due later: (when, state, part's node).
    timers: Vec<(f32, u32, u16)>,
    now: f32,
    seed: u32,
    changes: Vec<Change>,
    /// The parts sent off since last asked: (the part's node, the other
    /// node it is made at).
    sent: Vec<(u16, Option<u16>, u32)>,
    /// The damage its states sent its parts since last asked: (share of
    /// the part's most health, the part's node name hash).
    hurts: Vec<(f32, u32)>,
    /// The template keys a `CreateObject` can make something of
    /// ([`Runner::with_keys`]); `None`: every key.
    keys: Option<Keys>,
}

/// Which template keys resolve ([`Runner::with_keys`]).
#[derive(Clone)]
struct Keys(std::sync::Arc<dyn Fn(u32) -> bool + Send + Sync>);

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys")
    }
}

/// Each template's `OSMParameter`s, by id, as (name, value): the
/// `CreateObject` keys its objects resolve of their own (beside the
/// templates' own names), each to the template its value names.
pub fn create_keys(db: &m2_assets::Layer<'_>) -> std::collections::HashMap<u32, Vec<(u32, u32)>> {
    let osm = crate::tuning::Table::new(db, "OSMParameter");
    let name = m2_assets::name_hash("Name");
    osm.templates()
        .map(|id| {
            let keys = osm
                .of_template(id)
                .iter()
                .filter_map(|r| {
                    Some((
                        osm.word(r, name)?,
                        osm.word(r, crate::durability::OSM_VALUE).unwrap_or(0),
                    ))
                })
                .collect();
            (id, keys)
        })
        .collect()
}

/// How deep a chain of states set by states may go (a guard against a
/// machine that sets itself round for ever).
const DEPTH: usize = 16;

impl Runner {
    /// `states`' machines, each in the state its `InitState` gives it;
    /// `node_name` is each node's name hash, `seed` the object's own.
    pub fn new(states: &PartStates, node_name: impl Fn(u16) -> u32, seed: u32) -> Self {
        let machines = states
            .machines
            .iter()
            .map(|m| Machine {
                node: m.node,
                name: m.node.map_or(0, &node_name),
                states: m.states.iter().map(|s| s.0).collect(),
                acts: m.acts.clone(),
                // A part whose `InitState` sets no other state stays in
                // it (the island fortress's whole, `cf37044a`, whose
                // `DestroyMsg` handler is there).
                current: m.starts[0].or_else(|| {
                    m.states
                        .iter()
                        .any(|s| s.0 == m2_assets::model::STATE_INIT)
                        .then_some(m2_assets::model::STATE_INIT)
                }),
                sent_off: false,
            })
            .collect();
        Self {
            machines,
            timers: Vec::new(),
            now: 0.0,
            seed: seed | 1,
            changes: Vec::new(),
            sent: Vec::new(),
            hurts: Vec::new(),
            keys: None,
        }
    }

    /// Only the `CreateObject`s whose template key `makes` says resolves
    /// send their part off: on the 360 the key is looked up in the
    /// object's `OSMParameter`s, then as a template's own name, and a key
    /// that is neither spawns nothing (0x82230030 returns when the spawn
    /// gives no object). [`create_keys`] gives what an object's template
    /// resolves.
    pub fn with_keys(mut self, makes: impl Fn(u32) -> bool + Send + Sync + 'static) -> Self {
        self.keys = Some(Keys(std::sync::Arc::new(makes)));
        self
    }

    /// A random fraction, 0 to 1 (xorshift).
    fn fraction(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Every part takes `message` (`DestroyMsg` or the fire-destroy
    /// message, as the object is destroyed).
    pub fn deliver(&mut self, message: u32) {
        for m in 0..self.machines.len() {
            self.deliver_to(m, message, 0);
        }
    }

    /// The part whose machine is named `name` (its node's name hash)
    /// takes `message` (a node's `DestroyMsg`, as `ObjectState.SendDamage`
    /// destroys that node: 0x82289020), from the state it is in now.
    /// False if no machine has that name.
    pub fn deliver_named(&mut self, name: u32, message: u32) -> bool {
        let Some(m) = self.machines.iter().position(|m| m.name == name) else {
            return false;
        };
        self.deliver_to(m, message, 0);
        true
    }

    fn deliver_to(&mut self, m: usize, message: u32, depth: usize) {
        let Some(current) = self.machines[m].current else {
            return;
        };
        let Some(k) = self.machines[m].states.iter().position(|&s| s == current) else {
            return;
        };
        let to = self.machines[m].acts.get(k).and_then(|a| {
            a.on.iter()
                .find(|(msg, _)| *msg == message)
                .map(|&(_, to)| to)
        });
        if let Some(to) = to.filter(|&to| to != 0) {
            self.enter(m, to, depth);
        }
    }

    fn by_node(&self, node: u16) -> Option<usize> {
        self.machines.iter().position(|m| m.node == Some(node))
    }

    fn enter(&mut self, m: usize, state: u32, depth: usize) {
        if depth > DEPTH {
            return;
        }
        let machine = &mut self.machines[m];
        let Some(k) = machine.states.iter().position(|&s| s == state) else {
            return;
        };
        machine.current = Some(state);
        self.changes.push(Change {
            machine: machine.name,
            state,
            sent_off: machine.sent_off,
        });
        let acts = machine.acts.get(k).cloned().unwrap_or_default();
        if !machine.sent_off {
            let shares = acts.sends.iter().map(|&(s, to)| (s.clamp(0.0, 1.0), to));
            self.hurts.extend(shares);
        }
        for &(to, node) in &acts.sets {
            if let Some(other) = self.by_node(node) {
                self.enter(other, to, depth + 1);
            }
        }
        for &(message, node) in &acts.told {
            if let Some(other) = self.by_node(node) {
                self.deliver_to(other, message, depth + 1);
            }
        }
        for &(to, node, key, at) in &acts.creates {
            if self.keys.as_ref().is_some_and(|k| !(k.0)(key)) {
                continue;
            }
            self.sent.push((node, at, key));
            if let Some(other) = self.by_node(node) {
                self.machines[other].sent_off = true;
                self.enter(other, to, depth + 1);
            }
        }
        for &(to, node, a, b) in &acts.delayed {
            let r = self.fraction();
            self.timers.push((self.now + a + r * (b - a), to, node));
        }
    }

    /// Time passes: the states due come in, in time order.
    pub fn advance(&mut self, dt: f32) {
        self.now += dt;
        self.timers.sort_by(|a, b| a.0.total_cmp(&b.0));
        while let Some(&(when, to, node)) = self.timers.first() {
            if when > self.now {
                break;
            }
            self.timers.remove(0);
            if let Some(m) = self.by_node(node) {
                self.enter(m, to, 0);
            }
        }
    }

    /// The parts sent off as objects of their own since the last call
    /// (`CreateObject`): (the part's node, the other node it is made at,
    /// the template key).
    pub fn take_sent(&mut self) -> Vec<(u16, Option<u16>, u32)> {
        std::mem::take(&mut self.sent)
    }

    /// The damage the states entered since the last call sent the object's
    /// parts (`SendDamage`): (share of the part's most health, 0 to 1, the
    /// part's node name hash). From the 360 code: the verb's handler
    /// (0x8222F748) keeps the share to 0..1 and goes through the script
    /// native's own routine (0x8222F7C0, [`crate::node_health`]). Its
    /// holder deals it: the parts' health isn't the machines'. (What a
    /// part sent off as its own object sends is left out.)
    pub fn take_hurts(&mut self) -> Vec<(f32, u32)> {
        std::mem::take(&mut self.hurts)
    }

    /// The changes since the last call, in order.
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// The state the part whose machine is named `name` is in.
    pub fn state_of(&self, name: u32) -> Option<u32> {
        self.machines.iter().find(|m| m.name == name)?.current
    }

    /// The state each part is in, in the order of its object's machines
    /// ([`PartStates::machines`]): `None` for one never put in any.
    pub fn states(&self) -> Vec<Option<u32>> {
        self.machines.iter().map(|m| m.current).collect()
    }

    /// Whether nothing more is due.
    pub fn settled(&self) -> bool {
        self.timers.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::model::{DESTROY_MSG, PartMachine};

    const PRISTINE: u32 = 0xacb5_1200;
    const COLLAPSE_FIRE: u32 = 0x0753_c8f7;
    const WAITING: u32 = 0x3cc4_e770;
    const DESTROYED: u32 = 0x7687_df41;
    const TOLD: u32 = 0x1b07_1983;

    fn machine(node: u16, states: Vec<(u32, StateActs)>) -> PartMachine {
        PartMachine {
            node: Some(node),
            states: states.iter().map(|(s, _)| (*s, Vec::new())).collect(),
            starts: [Some(PRISTINE), None],
            acts: states.into_iter().map(|(_, a)| a).collect(),
        }
    }

    /// The large jungle canopy's two machines, as its `STAM` has them.
    fn canopy() -> PartStates {
        let crown = machine(
            3,
            vec![
                (
                    PRISTINE,
                    StateActs {
                        on: vec![(TOLD, WAITING)],
                        ..Default::default()
                    },
                ),
                (
                    WAITING,
                    StateActs {
                        delayed: vec![(COLLAPSE_FIRE, 3, 3.0, 12.0)],
                        ..Default::default()
                    },
                ),
                (
                    COLLAPSE_FIRE,
                    StateActs {
                        delayed: vec![(DESTROYED, 3, 3.0, 4.1)],
                        ..Default::default()
                    },
                ),
                (DESTROYED, StateActs::default()),
            ],
        );
        let trunk = machine(
            1,
            vec![
                (
                    PRISTINE,
                    StateActs {
                        on: vec![(DESTROY_MSG, COLLAPSE_FIRE), (0x3d0d_4c99, COLLAPSE_FIRE)],
                        ..Default::default()
                    },
                ),
                (
                    COLLAPSE_FIRE,
                    StateActs {
                        told: vec![(TOLD, 3)],
                        delayed: vec![(WAITING, 1, 2.5, 3.0)],
                        ..Default::default()
                    },
                ),
                (
                    WAITING,
                    StateActs {
                        sets: vec![(DESTROYED, 1)],
                        ..Default::default()
                    },
                ),
                (DESTROYED, StateActs::default()),
            ],
        );
        PartStates {
            machines: vec![crown, trunk],
            ..Default::default()
        }
    }

    /// A slice struck down collapses, and a while on its next state sends
    /// its neighbour all the damage it can take (the share kept to 1).
    #[test]
    fn a_falling_slice_sends_its_neighbour_damage_once_it_is_due() {
        let slice = machine(
            1,
            vec![
                (
                    PRISTINE,
                    StateActs {
                        on: vec![(DESTROY_MSG, COLLAPSE_FIRE)],
                        ..Default::default()
                    },
                ),
                (
                    COLLAPSE_FIRE,
                    StateActs {
                        delayed: vec![(WAITING, 1, 0.75, 1.5)],
                        ..Default::default()
                    },
                ),
                (
                    WAITING,
                    StateActs {
                        sends: vec![(3.0, SLICE00)],
                        ..Default::default()
                    },
                ),
            ],
        );
        let states = PartStates {
            machines: vec![slice],
            ..Default::default()
        };
        let mut r = Runner::new(&states, name, 7);
        assert!(r.deliver_named(TRUNK, DESTROY_MSG));
        r.advance(0.7);
        assert_eq!(r.take_hurts(), []);
        r.advance(0.9);
        assert_eq!(r.take_hurts(), [(1.0, SLICE00)]);
        assert_eq!(r.take_hurts(), []);
    }

    const SLICE00: u32 = 0x4a59_4fe9;
    const TRUNK: u32 = 0x501d_5fd7;

    fn name(n: u16) -> u32 {
        if n == 3 { SLICE00 } else { TRUNK }
    }

    #[test]
    fn a_destroyed_canopy_comes_down_a_piece_at_a_time() {
        for seed in [1, 7, 99, 12345] {
            let mut r = Runner::new(&canopy(), name, seed);
            r.deliver(DESTROY_MSG);
            let change = |machine, state| Change {
                machine,
                state,
                sent_off: false,
            };
            assert_eq!(
                r.take_changes(),
                [change(TRUNK, COLLAPSE_FIRE), change(SLICE00, WAITING)]
            );
            // When each came, ticking 0.1 s.
            let mut seen: Vec<(f32, Change)> = Vec::new();
            for i in 1..=200 {
                r.advance(0.1);
                let t = 0.1 * i as f32;
                seen.extend(r.take_changes().into_iter().map(|c| (t, c)));
            }
            let when = |c: Change| seen.iter().find(|s| s.1 == c).map(|s| s.0).unwrap();
            // The trunk is gone 2.5 to 3 s on.
            let gone = when(change(TRUNK, DESTROYED));
            assert!((2.5..=3.1).contains(&gone), "{gone}");
            assert_eq!(when(change(TRUNK, WAITING)), gone);
            // The crown comes down 3 to 12 s after it was told, then is
            // gone 3 to 4.1 s after that.
            let down = when(change(SLICE00, COLLAPSE_FIRE));
            let out = when(change(SLICE00, DESTROYED));
            assert!((3.0..=12.1).contains(&down), "{down}");
            assert!((2.9..=4.2).contains(&(out - down)), "{out} {down}");
            assert!(r.settled());
            // Each part's state, in its machines' order, as the last
            // change left it.
            let states = r.states();
            assert_eq!(states.len(), canopy().machines.len());
            assert!(r.state_of(TRUNK).is_some());
            assert!(states.contains(&r.state_of(TRUNK)));
            assert!(states.contains(&r.state_of(SLICE00)));
        }
    }

    /// A burning palm: its trunk's `CollapseFireState` sends its leaf off
    /// in `FireDebrisState` (its embers), as an object of its own.
    #[test]
    fn a_burning_palm_sends_its_leaves_off_burning() {
        const FIRE_DEBRIS: u32 = 0x4c88_281b;
        let trunk = machine(
            1,
            vec![
                (
                    PRISTINE,
                    StateActs {
                        on: vec![(0x3d0d_4c99, COLLAPSE_FIRE)],
                        ..Default::default()
                    },
                ),
                (
                    COLLAPSE_FIRE,
                    StateActs {
                        creates: vec![(FIRE_DEBRIS, 14, m2_assets::model::DEBRIS_TEMPLATE, None)],
                        ..Default::default()
                    },
                ),
            ],
        );
        let leaf = machine(
            14,
            vec![
                (PRISTINE, StateActs::default()),
                (FIRE_DEBRIS, StateActs::default()),
            ],
        );
        let states = PartStates {
            machines: vec![trunk, leaf],
            ..Default::default()
        };
        let mut r = Runner::new(&states, u32::from, 3);
        r.deliver(0x3d0d_4c99);
        assert_eq!(
            r.take_changes(),
            [
                Change {
                    machine: 1,
                    state: COLLAPSE_FIRE,
                    sent_off: false
                },
                Change {
                    machine: 14,
                    state: FIRE_DEBRIS,
                    sent_off: true
                },
            ]
        );
    }

    // A `CreateObject` whose key the object can't resolve makes nothing:
    // the part stays where it is (0x82230030 gets no object).
    #[test]
    fn a_key_nothing_resolves_sends_no_part_off() {
        const FIRE_DEBRIS: u32 = 0x4c88_281b;
        let trunk = machine(
            1,
            vec![
                (
                    PRISTINE,
                    StateActs {
                        on: vec![(0x3d0d_4c99, COLLAPSE_FIRE)],
                        ..Default::default()
                    },
                ),
                (
                    COLLAPSE_FIRE,
                    StateActs {
                        creates: vec![(FIRE_DEBRIS, 14, 0x4e68_d76d, None)],
                        ..Default::default()
                    },
                ),
            ],
        );
        let leaf = machine(
            14,
            vec![
                (PRISTINE, StateActs::default()),
                (FIRE_DEBRIS, StateActs::default()),
            ],
        );
        let states = PartStates {
            machines: vec![trunk, leaf],
            ..Default::default()
        };
        let mut r = Runner::new(&states, u32::from, 3).with_keys(|k| k == 7);
        r.deliver(0x3d0d_4c99);
        assert_eq!(r.take_changes().len(), 1);
        assert!(r.take_sent().is_empty());
        let mut r = Runner::new(&states, u32::from, 3).with_keys(|k| k == 0x4e68_d76d);
        r.deliver(0x3d0d_4c99);
        assert_eq!(r.take_changes().len(), 2);
        assert_eq!(r.take_sent(), [(14, None, 0x4e68_d76d)]);
    }

    // One part told a message by name (a building's node destroyed by the
    // scripts): only that part moves, from the state it is in, and a
    // second `DestroyMsg` finds it moved on (no change); a name no machine
    // has is refused.
    #[test]
    fn a_part_told_by_name_moves_alone_and_keeps_its_state() {
        let mut r = Runner::new(&canopy(), name, 1);
        assert!(r.deliver_named(TRUNK, DESTROY_MSG));
        let changes = r.take_changes();
        assert_eq!(changes[0].machine, TRUNK);
        assert_eq!(changes[0].state, COLLAPSE_FIRE);
        assert_eq!(r.state_of(TRUNK), Some(COLLAPSE_FIRE));
        // The crown was told by the trunk's state, not by the message.
        assert_eq!(r.state_of(SLICE00), Some(WAITING));
        assert!(r.deliver_named(TRUNK, DESTROY_MSG));
        assert!(r.take_changes().is_empty());
        assert!(!r.deliver_named(0x1234_5678, DESTROY_MSG));
    }

    #[test]
    fn a_message_a_state_drops_or_does_not_know_changes_nothing() {
        let mut r = Runner::new(&canopy(), name, 1);
        r.deliver(0x1234_5678);
        assert!(r.take_changes().is_empty());
    }

    // The island fortress's whole: its InitState sets no state, so it
    // stays there and takes DestroyMsg there.
    #[test]
    fn a_part_that_stays_in_its_init_state_takes_messages_there() {
        use m2_assets::model::{STATE_INIT, StateActs};
        const COLLAPSE: u32 = 0x6946_83eb;
        let states = PartStates {
            machines: vec![PartMachine {
                node: Some(0),
                states: vec![(STATE_INIT, vec![]), (COLLAPSE, vec![])],
                starts: [None, None],
                acts: vec![
                    StateActs {
                        on: vec![(DESTROY_MSG, COLLAPSE)],
                        ..Default::default()
                    },
                    StateActs::default(),
                ],
            }],
            ..Default::default()
        };
        let mut r = Runner::new(&states, |_| 0xcf37_044a, 1);
        assert_eq!(r.states(), [Some(STATE_INIT)]);
        assert!(r.deliver_named(0xcf37_044a, DESTROY_MSG));
        assert_eq!(
            r.take_changes().iter().map(|c| c.state).collect::<Vec<_>>(),
            [COLLAPSE]
        );
    }
}
