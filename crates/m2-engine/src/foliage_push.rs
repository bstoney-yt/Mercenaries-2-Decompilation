//! The foliage-push pool and the wind parts it switches.
//!
//! From the 360 code:
//! - **The pool** is 10 slots in the world's wind record (0x82EC5620
//!   +0x134, pool at +0x178). Each slot holds a position, a strength, a
//!   radius, an id and a held flag. `FoliagePush_AddSource` 0x822028D8
//!   takes the free slot with the lowest strength. It stops early at one
//!   with strength 0 and never takes a held one. Ids run on, wrapping at
//!   10,000; with no slot left it gives -1. `FoliagePush_NextSource`
//!   0x822029C0 walks the slots with strength above 0. A source is dropped
//!   by setting its strength to 0, its id to -1 and its flag to 0.
//! - **People** (`HumanPhys_FoliagePush` 0x82177E00). While a person
//!   moves, their push is min(speed, 2). With no slot they take one at
//!   their place (radius 5 m) once that is above 1e-4. With one, it eases
//!   to 0.3 x push + 0.7 x what it was, its place following them. Once
//!   that falls to 1e-4 or below the slot goes: standing still, their
//!   push is 0, so it fades by 0.7 a step.
//! - **Helicopters** (`HeliPhys_VtC4` 0x8218C508). Their ground point is
//!   eased 0.95 x old + 0.05 x new each step, and their push is the
//!   value of their physics' vtable +100: their sim's +0x3C
//!   (0x8218BAD0). Above 1e-4 they hold a slot (radius 40 m, held), its
//!   place and strength refreshed each step; at or below it the slot
//!   goes.
//! - **Blasts** (`PhysAttach_Update` 0x8215C758). Once, while 3 x (1 -
//!   age / life)^2 is above 1e-4, a blast takes a slot of that strength
//!   at its centre and of its radius ([`BlastSource`]). The blast is the
//!   physics world's explosion action (0x82154F60, a slot of its vtable
//!   at 0x820C79C4), made only for a radius and a force both above 0;
//!   its constructor (0x8215C110) sets its radius (+0x228), force
//!   (+0x22C), least falloff (+0x230), age 0 (+8) and life 2.0 s
//!   (+0x23C, 0x820C77A4), then runs the update at once: so a slot of
//!   strength 3 at the moment it goes off, unless none is free, when
//!   each later update tries again with what is left. Its destruction
//!   (`PhysAttach_Detach` 0x8215C6D8) lets the slot go if it still holds
//!   it. Inferred: it is destroyed at the end of its life.
//! - **Wind parts** (`BoneCtrlWind`, `WindTrack_BindBones` 0x82414218,
//!   `WindTrack_Update` 0x82414440). A model with the record has two
//!   parts, 0x874AEE1B ([`STILL`]) and 0x4A403E02 ([`SWAYING`]). On
//!   binding, the swaying part is hidden and the still one shown (while
//!   the object has health). Each step the track sums, over the pool's
//!   sources within their radius of its model's bounds centre, (1 -
//!   distance / radius) x strength, clamped to 0..1. When that rises above
//!   0 it hides the still part and shows the swaying one. When it falls
//!   back to 0 it swaps them back. Only the swaying part is moved by the
//!   track's apply (0x824146C0, vector code not decoded).
//!
//! From samples (`windparts` example): 54 `BoneCtrlWind` records. All 44
//! whose models load (trees, palms, bushes, jungle plants) have both
//! nodes, and the alpha drew both sets at once on every one of them.
//!
//! Inferred: the helicopter's sim +0x3C is its rotor's speed (of full);
//! a part is the node of that name and every node under it. The swaying
//! bones' turn is [`crate::wind_sway`]; the alpha poses them by skinning
//! while the swaying set shows.

use m2_math::glam::Vec3;

/// The pool's slots (0x822028D8 walks 10).
pub const SLOTS: usize = 10;
/// Ids wrap at this (0x83133EB8 mod 10,000).
pub const ID_WRAP: u32 = 10_000;
/// Below this a push is let go (0x820B7A44).
pub const FLOOR: f32 = 1e-4;
/// A person's reach, metres (0x820BAF84).
pub const PERSON_RADIUS: f32 = 5.0;
/// A person's push at most, m/s (0x820C77A4).
pub const PERSON_MOST: f32 = 2.0;
/// A person's push eases: new x 0.3 + old x 0.7 (0x820BAF0C, 0x82DE8C3C).
pub const PERSON_TAKE: f32 = 0.3;
pub const PERSON_KEEP: f32 = 0.7;
/// A helicopter's reach, metres (0x820BAFA8).
pub const HELI_RADIUS: f32 = 40.0;
/// A helicopter's ground point eases: old x 0.95 + new x 0.05
/// (0x82DE8C28, 0x820F8CAC).
pub const HELI_KEEP: f32 = 0.95;
pub const HELI_TAKE: f32 = 0.05;
/// A blast's push: this x (1 - age / life)^2 (0x820C7A20).
pub const BLAST_SCALE: f32 = 3.0;
/// A blast's life, seconds (+0x23C, 0x820C77A4, 0x8215C110).
pub const BLAST_LIFE: f32 = 2.0;

/// The wind track's still part (shown at rest) and swaying part.
pub const STILL: u32 = 0x874a_ee1b;
pub const SWAYING: u32 = 0x4a40_3e02;

/// One slot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub position: Vec3,
    pub strength: f32,
    pub radius: f32,
    pub id: i32,
    /// Never taken by another (a helicopter's).
    pub held: bool,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            strength: 0.0,
            radius: 0.0,
            id: -1,
            held: false,
        }
    }
}

/// The world's 10 push sources.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pool {
    pub slots: [Slot; SLOTS],
    next: u32,
}

impl Pool {
    /// Takes a slot for a source (0x822028D8): the free one with the
    /// lowest strength, the first with none at once. `None` when every
    /// slot is held.
    pub fn add(&mut self, position: Vec3, strength: f32, radius: f32, held: bool) -> Option<i32> {
        let mut pick = None;
        let mut lowest = f32::MAX;
        for (i, s) in self.slots.iter().enumerate() {
            if s.strength <= lowest && !s.held {
                lowest = s.strength;
                pick = Some(i);
                if s.strength == 0.0 {
                    break;
                }
            }
        }
        let i = pick?;
        let id = self.next as i32;
        self.next = (self.next + 1) % ID_WRAP;
        self.slots[i] = Slot {
            position,
            strength,
            radius,
            id,
            held,
        };
        Some(id)
    }

    /// Source `id`'s slot, if it still has one (another may have taken
    /// it).
    pub fn get_mut(&mut self, id: i32) -> Option<&mut Slot> {
        self.slots.iter_mut().find(|s| s.id == id)
    }

    /// Lets source `id` go.
    pub fn remove(&mut self, id: i32) {
        if let Some(s) = self.get_mut(id) {
            *s = Slot::default();
        }
    }

    /// The live sources (0x822029C0).
    pub fn sources(&self) -> impl Iterator<Item = &Slot> {
        self.slots.iter().filter(|s| s.strength > 0.0)
    }

    /// The wind track's strength at `point` (0x82414440): each source
    /// within its radius adds (1 - distance / radius) x strength, the sum
    /// kept within 0..1.
    pub fn strength_at(&self, point: Vec3) -> f32 {
        self.sources().fold(0.0, |sum, s| {
            let d = s.position.distance(point);
            if d < s.radius {
                (sum + (1.0 - d / s.radius) * s.strength).clamp(0.0, 1.0)
            } else {
                sum
            }
        })
    }

    /// A blast at `centre` of `radius`, `age` of `life` seconds in, takes
    /// a slot once (0x8215C758); `None` when its push is spent or no slot
    /// is free.
    pub fn blast(&mut self, centre: Vec3, radius: f32, age: f32, life: f32) -> Option<i32> {
        let left = (1.0 - age / life).clamp(0.0, 1.0);
        let push = left * left * BLAST_SCALE;
        (push > FLOOR)
            .then(|| self.add(centre, push, radius, false))
            .flatten()
    }
}

/// A blast's push source over its life (`PhysAttach`, 0x8215C110,
/// 0x8215C758, 0x8215C6D8).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlastSource {
    pub centre: Vec3,
    pub radius: f32,
    /// Seconds since it went off.
    pub age: f32,
    /// Its slot, once it has one.
    pub id: Option<i32>,
}

impl BlastSource {
    /// A blast at `centre` of `radius` and `force`: `None` unless both
    /// are above 0 (0x82154F60). It tries for a slot at once.
    pub fn new(pool: &mut Pool, centre: Vec3, radius: f32, force: f32) -> Option<Self> {
        if radius <= 0.0 || force <= 0.0 {
            return None;
        }
        let mut b = Self {
            centre,
            radius,
            age: 0.0,
            id: None,
        };
        b.id = pool.blast(centre, radius, 0.0, BLAST_LIFE);
        Some(b)
    }

    /// One step of `dt` seconds: without a slot it tries again with what
    /// is left of its push; at the end of its life it lets its slot go.
    /// Whether it is still going.
    pub fn step(&mut self, pool: &mut Pool, dt: f32) -> bool {
        self.age += dt;
        if self.age >= BLAST_LIFE {
            if let Some(id) = self.id.take() {
                pool.remove(id);
            }
            return false;
        }
        if self.id.is_none() {
            self.id = pool.blast(self.centre, self.radius, self.age, BLAST_LIFE);
        }
        true
    }
}

/// A person's push (0x82177E00): their slot, if they hold one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PersonPush {
    pub id: Option<i32>,
}

impl PersonPush {
    /// One step: `moved` when their place changed since the last, at
    /// `speed`.
    pub fn step(&mut self, pool: &mut Pool, position: Vec3, moved: bool, speed: f32) {
        let push = if moved { speed.min(PERSON_MOST) } else { 0.0 };
        let mut kept = false;
        match self.id {
            None => {
                if push > FLOOR {
                    self.id = pool.add(position, push, PERSON_RADIUS, false);
                    kept = true;
                }
            }
            Some(id) => match pool.get_mut(id) {
                Some(s) => {
                    let eased = push * PERSON_TAKE + s.strength * PERSON_KEEP;
                    if eased > FLOOR {
                        s.strength = eased;
                        if moved {
                            s.position = position;
                        }
                        kept = true;
                    }
                }
                None => self.id = None,
            },
        }
        if !kept && let Some(id) = self.id.take() {
            pool.remove(id);
        }
    }
}

/// A helicopter's push (0x8218C508): its eased ground point and slot.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeliPush {
    pub id: Option<i32>,
    pub point: Option<Vec3>,
}

impl HeliPush {
    /// One step: its ground point now, and its rotor's push.
    pub fn step(&mut self, pool: &mut Pool, ground: Vec3, push: f32) {
        let point = self
            .point
            .map_or(ground, |p| p * HELI_KEEP + ground * HELI_TAKE);
        self.point = Some(point);
        if push <= FLOOR {
            if let Some(id) = self.id.take() {
                pool.remove(id);
            }
            return;
        }
        match self.id {
            None => self.id = pool.add(point, push, HELI_RADIUS, true),
            Some(id) => {
                if let Some(s) = pool.get_mut(id) {
                    s.position = point;
                    s.strength = push;
                }
            }
        }
    }
}

/// A wind part's state (0x82414440): pushed (swaying shown) or at rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindPart {
    pub pushed: bool,
}

impl WindPart {
    /// Takes the strength at it; `true` when it swapped.
    pub fn update(&mut self, strength: f32) -> bool {
        let pushed = strength > 0.0;
        let swapped = pushed != self.pushed;
        self.pushed = pushed;
        swapped
    }
}

/// Per node, which a wind part hides: the swaying node and those under
/// it at rest, the still node and those under it when pushed. `None` for
/// a model without both nodes.
pub fn wind_hidden(names: &[u32], parents: &[Option<u16>], pushed: bool) -> Option<Vec<bool>> {
    let still = names.iter().position(|&n| n == STILL)?;
    let swaying = names.iter().position(|&n| n == SWAYING)?;
    let top = if pushed { still } else { swaying };
    Some(
        (0..names.len())
            .map(|k| {
                let mut at = Some(k as u16);
                for _ in 0..=names.len() {
                    match at {
                        Some(c) if usize::from(c) == top => return true,
                        Some(c) => at = parents.get(usize::from(c)).copied().flatten(),
                        None => break,
                    }
                }
                false
            })
            .collect(),
    )
}

/// Per node of a model, the swaying set hidden while nothing pushes it
/// (0x82414218); empty for a model without both sets.
pub fn hidden_at_rest(nodes: &[m2_assets::model::Node]) -> Vec<bool> {
    let names: Vec<u32> = nodes.iter().map(|n| n.name_hash).collect();
    let parents: Vec<Option<u16>> = nodes.iter().map(|n| n.parent).collect();
    wind_hidden(&names, &parents, false).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    // 0x82414218: a tree at rest shows its trunk and still leaves, and
    // none of its swaying set; a model without both sets hides nothing.
    #[test]
    fn a_plant_at_rest_hides_its_swaying_leaves_alone() {
        let node = |name_hash, parent| m2_assets::model::Node {
            name_hash,
            flags: 0,
            first_child: None,
            parent,
            next_sibling: None,
            unk_0x0c: 0,
            local: Default::default(),
            inverse_bind: Default::default(),
            bounds_min: [0.0; 4],
            bounds_max: [0.0; 4],
        };
        let mut nodes = vec![
            node(1, None),
            node(STILL, Some(0)),
            node(SWAYING, Some(0)),
            node(2, Some(1)),
            node(3, Some(2)),
        ];
        assert_eq!(hidden_at_rest(&nodes), [false, false, true, false, true]);
        nodes[1].name_hash = 4;
        assert!(hidden_at_rest(&nodes).is_empty());
    }

    #[test]
    fn the_pool_takes_the_weakest_free_slot_and_never_a_held_one() {
        let mut pool = Pool::default();
        let heli = pool.add(Vec3::ZERO, 0.1, 40.0, true).unwrap();
        for i in 0..9 {
            assert!(pool.add(Vec3::X, 1.0 + i as f32, 5.0, false).is_some());
        }
        // Full: the weakest free one (strength 1) goes, not the held 0.1.
        let id = pool.add(Vec3::Y, 7.5, 5.0, false).unwrap();
        assert_eq!(id, 10);
        assert!(pool.get_mut(heli).is_some());
        assert!(pool.slots.iter().all(|s| s.strength != 1.0));
        pool.remove(id);
        assert_eq!(pool.sources().count(), 9);
    }

    #[test]
    fn a_helicopter_20_m_from_a_palm_adds_half_its_push() {
        let mut pool = Pool::default();
        let mut heli = HeliPush::default();
        heli.step(&mut pool, Vec3::ZERO, 0.8);
        assert!((pool.strength_at(Vec3::new(20.0, 0.0, 0.0)) - 0.4).abs() < 1e-5);
        assert_eq!(pool.strength_at(Vec3::new(40.0, 0.0, 0.0)), 0.0);
        // Its point eases 5% a step towards where it is now.
        heli.step(&mut pool, Vec3::new(10.0, 0.0, 0.0), 0.8);
        assert!((heli.point.unwrap().x - 0.5).abs() < 1e-5);
        // Rotor stopped: its slot goes.
        heli.step(&mut pool, Vec3::ZERO, 0.0);
        assert_eq!(pool.sources().count(), 0);
        // The sum stops at 1.
        heli.step(&mut pool, Vec3::ZERO, 1.0);
        pool.add(Vec3::ZERO, 1.0, 5.0, false);
        assert_eq!(pool.strength_at(Vec3::ZERO), 1.0);
    }

    #[test]
    fn a_walker_pushes_up_to_2_eased_and_lets_go_standing_still() {
        let mut pool = Pool::default();
        let mut p = PersonPush::default();
        p.step(&mut pool, Vec3::ZERO, true, 5.0);
        let id = p.id.unwrap();
        assert_eq!(pool.get_mut(id).unwrap().strength, 2.0);
        assert_eq!(pool.get_mut(id).unwrap().radius, 5.0);
        p.step(&mut pool, Vec3::X, true, 1.0);
        let s = *pool.get_mut(id).unwrap();
        assert!((s.strength - (0.3 + 1.4)).abs() < 1e-5);
        assert_eq!(s.position, Vec3::X);
        // Standing still it fades by 0.7 a step until it is let go.
        p.step(&mut pool, Vec3::X, false, 0.0);
        assert!((pool.get_mut(id).unwrap().strength - 0.7 * 1.7).abs() < 1e-5);
        for _ in 0..40 {
            p.step(&mut pool, Vec3::X, false, 0.0);
        }
        assert_eq!(p.id, None);
        assert_eq!(pool.sources().count(), 0);
    }

    #[test]
    fn a_blast_holds_its_slot_for_its_life_and_waits_for_one() {
        let mut pool = Pool::default();
        assert_eq!(BlastSource::new(&mut pool, Vec3::ZERO, 0.0, 10.0), None);
        assert_eq!(BlastSource::new(&mut pool, Vec3::ZERO, 8.0, 0.0), None);
        let mut b = BlastSource::new(&mut pool, Vec3::ZERO, 8.0, 100.0).unwrap();
        let id = b.id.unwrap();
        assert_eq!(pool.get_mut(id).unwrap().strength, 3.0);
        // Its strength stays as it was set.
        assert!(b.step(&mut pool, 1.0));
        assert_eq!(pool.get_mut(id).unwrap().strength, 3.0);
        assert!(!b.step(&mut pool, 1.0), "2 s on, it is gone");
        assert!(pool.get_mut(id).is_none());
        assert_eq!(pool.sources().count(), 0);
        // With every slot held, it waits, and takes one with what is
        // left: 3 x (1 - 0.5)^2 a second on.
        for i in 0..SLOTS {
            pool.add(Vec3::X * i as f32, 1.0, 5.0, true);
        }
        let mut late = BlastSource::new(&mut pool, Vec3::ZERO, 8.0, 100.0).unwrap();
        assert_eq!(late.id, None);
        pool.slots[0] = Slot::default();
        assert!(late.step(&mut pool, 1.0));
        let id = late.id.unwrap();
        assert!((pool.get_mut(id).unwrap().strength - 0.75).abs() < 1e-6);
    }

    #[test]
    fn a_blast_pushes_three_times_what_is_left_of_it_squared() {
        let mut pool = Pool::default();
        let id = pool.blast(Vec3::ZERO, 8.0, 0.5, 1.0).unwrap();
        assert!((pool.get_mut(id).unwrap().strength - 0.75).abs() < 1e-6);
        assert_eq!(pool.blast(Vec3::ZERO, 8.0, 1.0, 1.0), None);
    }

    #[test]
    fn a_wind_part_shows_its_still_set_until_pushed() {
        // 0 root, 1 still, 2 its leaves, 3 swaying, 4 its branch.
        let names = [0, STILL, 7, SWAYING, 9];
        let parents = [None, Some(0), Some(1), Some(0), Some(3)];
        assert_eq!(
            wind_hidden(&names, &parents, false).unwrap(),
            vec![false, false, false, true, true]
        );
        assert_eq!(
            wind_hidden(&names, &parents, true).unwrap(),
            vec![false, true, true, false, false]
        );
        assert_eq!(wind_hidden(&[0, STILL], &[None, Some(0)], false), None);
        let mut part = WindPart::default();
        assert!(!part.update(0.0));
        assert!(part.update(0.2));
        assert!(!part.update(0.5));
        assert!(part.update(0.0));
    }
}
