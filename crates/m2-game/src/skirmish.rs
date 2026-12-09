//! Faction skirmishes: squads of two factions spawned at a pair of
//! skirmish points near each other, each person sent to their place, the
//! fight left to the armies. The scripts' natives `Pg.SetSkirmishTable`,
//! `Pg.AddSkirmishTemplate` and `Pg.SetGlobalSkirmishState` fill and
//! switch it; placed `SkirmishZone` objects are its points.
//!
//! **Dormant in shipped play, as on the 360.** No script in the PC data
//! calls `SetSkirmishTable` or `AddSkirmishTemplate` (neither name is in
//! any script of `vz.wad`, `vz-patch.wad` or `shell.wad`), and the 360's
//! template look-up falls back to a default no code writes. With no
//! template, a point is never registered, so nothing spawns.
//!
//! From the 360 code:
//!
//! - **`Pg.SetSkirmishTable{ Faction, Type, list }`** (0x8233A9B8, stored
//!   by 0x8223C640): for a faction and a type 0 to 9, a list of
//!   `template, weight` pairs, at most 64; entries whose template isn't
//!   one are left out. It replaces what was there. Each of six factions
//!   has a table (0x8356D280, ten types).
//! - **`Pg.AddSkirmishTemplate{ name, setup, Faction }`** (0x8233AF50, the
//!   setup read by 0x8233AB98, stored by 0x8223C200): a formation of up
//!   to 8 rows, each row `{ { places }, a, b }` with up to 8 numeric
//!   places. A place of 0 is empty; otherwise its size is the person's
//!   type and a negative one faces backward. At most 64 templates; one of
//!   a name already known is overwritten. Its spacing is 5 m.
//! - **A point** (`SkirmishZone`, registered by 0x8223C778 from the
//!   placed object's create, 0x823FFEC0): the placed object's record
//!   names a template; with no such template it isn't registered. Points
//!   come from a pool of 128 (0x8356D508, 0x34 bytes each) and wait in a
//!   list of 32. The point takes its template's faction.
//! - **Pairing** (0x8223CBB8), when no pair is fighting, skirmishes are
//!   on and two or more points wait: the first two waiting points (in
//!   list order, the earlier first) of different factions whose relation
//!   is below 0 and that are within 100 m of each other become the
//!   fighting pair and leave the waiting list. One pair at a time.
//! - **The tick** (0x8223CAE8 -> 0x8223CE38), from the road population
//!   update (0x822639A0): each fighting point, last first, is updated
//!   (0x8223C128); one whose object is gone, or whose people are all done,
//!   ends (0x8223B980) and leaves the list. A lone point left ends too.
//!   Then pairing runs again.
//! - **A point's update** (0x8223C128): its squad spawns once
//!   (0x8223BE08). Each person of the template's places in order gets a
//!   template picked at random from the faction's table for their type
//!   (uniformly: the weights are stored but the spawn doesn't read them,
//!   0x821AD4D8) and spawns at their place facing their way. Then each
//!   person (0x8223BBC0) who is dead or gone is done (0x8223BA38); one
//!   just spawned with a mind is given a `moveto` (goal kind 0x20) to
//!   their place and is then on the way.
//! - **A place** (0x8223C330): along its row, counted over the row's
//!   places, empty ones included, from `count / 2` (less 0.5 for an even
//!   count) down, times the spacing, to the point's side; each row a
//!   spacing further behind the point.
//!
//! Inferred or invented here:
//!
//! - The 360's six factions are an index (0x822360C0); here a faction is
//!   its guid, and any faction may have a table.
//! - The 360's done test also ends a person in two cases not traced (a
//!   list at 0x83658008, and 0x8229DB28 for one with no AI); here a
//!   person is done when dead or gone.
//! - What ending a point does to its live people (0x82269CD0) and to its
//!   object (0x8223C9C8) is not traced; here they are left be.
//! - The `moveto`'s 0.998 and 14.0 (0x820F93A8, 0x820F9598) are not given
//!   a meaning; the alpha's `MoveTo` goal has no fields for them.
//! - The row's two floats are read and kept, unused (the 360's use isn't
//!   traced).
//! - The random numbers: the 360's generator (0x19660D, 0x3C6EF35F, two
//!   steps a pick), from a seed of 0 (the 360's seed isn't traced).

use std::collections::HashMap;

/// Types of person in a formation (0 to 9).
pub const TYPES: usize = 10;
/// Most templates in one faction's list for one type.
pub const MAX_LIST: usize = 64;
/// Most formations.
pub const MAX_TEMPLATES: usize = 64;
/// Most rows in a formation, and places in a row.
pub const MAX_ROWS: usize = 8;
pub const MAX_PLACES: usize = 8;
/// Metres between places and between rows (0x820BAF84).
pub const SPACING: f32 = 5.0;
/// The points' pool, and how many may wait to be paired.
pub const POOL: usize = 128;
pub const WAITING: usize = 32;
/// How near two points must be to be paired, squared (0x820F8C18:
/// 100 m).
pub const PAIR_SQUARED: f32 = 10_000.0;

/// A formation (`AddSkirmishTemplate`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Formation {
    /// Its name's hash.
    pub name: u32,
    /// Its faction's guid.
    pub faction: u32,
    /// Its rows: each its places (0 empty; the size is the type, a
    /// negative one faces backward) and its two floats.
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub places: Vec<i32>,
    pub floats: [f32; 2],
}

impl Formation {
    /// How many people it holds: its places that aren't empty.
    pub fn people(&self) -> usize {
        self.rows
            .iter()
            .map(|r| r.places.iter().filter(|&&p| p != 0).count())
            .sum()
    }

    /// Where person `index` stands (counting the places that aren't
    /// empty, row by row), as metres to the point's side and behind it,
    /// whether they face backward, and their type.
    pub fn place(&self, index: usize) -> Option<Place> {
        let mut left = index;
        for (r, row) in self.rows.iter().enumerate() {
            let filled = row.places.iter().filter(|&&p| p != 0).count();
            if left >= filled {
                left -= filled;
                continue;
            }
            let (column, &value) = row
                .places
                .iter()
                .enumerate()
                .filter(|(_, p)| **p != 0)
                .nth(left)?;
            let count = row.places.len() as i32;
            let mut across = (count >> 1) as f32 - column as f32;
            if count & 1 == 0 {
                across -= 0.5;
            }
            return Some(Place {
                side: across * SPACING,
                behind: r as f32 * SPACING,
                backward: value < 0,
                kind: value.unsigned_abs() as usize,
            });
        }
        None
    }
}

/// A person's place in a formation ([`Formation::place`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub side: f32,
    pub behind: f32,
    pub backward: bool,
    pub kind: usize,
}

/// One faction's lists for one type: templates and their weights.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct List {
    pub templates: Vec<u32>,
    pub weights: Vec<u32>,
}

/// Where a squad member is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Dead, gone, or never spawned.
    Done,
    /// Spawned, not yet sent to their place.
    Spawned,
    /// Sent to their place.
    Going,
}

/// A squad member.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Member {
    pub guid: Option<u32>,
    pub state: State,
    pub at: [f32; 3],
    pub yaw: f32,
}

/// A skirmish point.
#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    /// Its placed object.
    pub object: u32,
    pub at: [f32; 3],
    /// Its formation's name hash, and the faction it takes.
    pub formation: u32,
    pub faction: u32,
    pub spawned: bool,
    pub squad: Vec<Member>,
}

/// What skirmishes ask of the world.
pub trait SkirmishWorld {
    /// The relation of faction `a` to faction `b` (-100 to 100).
    fn relation(&self, a: u32, b: u32) -> f32;
    /// Where placed object `guid` is and which way it faces (radians
    /// about the vertical axis, forward `(sin, 0, cos)`), while it is
    /// there.
    fn object(&self, guid: u32) -> Option<([f32; 3], f32)>;
    /// Spawns template `template` at `at` facing `yaw`; its guid.
    fn spawn(&mut self, template: u32, at: [f32; 3], yaw: f32) -> Option<u32>;
    /// Whether `guid` is dead or gone.
    fn done(&self, guid: u32) -> bool;
    /// Sends `guid` to `at` (the 360's `moveto`, goal kind 0x20), if it
    /// has a mind; whether it was sent.
    fn move_to(&mut self, guid: u32, at: [f32; 3]) -> bool;
}

/// Every skirmish.
#[derive(Clone, Debug)]
pub struct Skirmishes {
    /// By faction guid: a list per type.
    pub tables: HashMap<u32, [List; TYPES]>,
    pub formations: Vec<Formation>,
    /// Points registered and not yet ended (at most [`POOL`]).
    pub points: Vec<Point>,
    /// Points waiting, and the pair fighting (indices into `points`).
    pub waiting: Vec<usize>,
    pub fighting: Vec<usize>,
    /// `SetGlobalSkirmishState`; on from the start (0x82B7C15B holds 1).
    pub on: bool,
    seed: u32,
    /// Points ended, for the log.
    pub ended: u32,
}

impl Default for Skirmishes {
    fn default() -> Self {
        Self {
            tables: HashMap::new(),
            formations: Vec::new(),
            points: Vec::new(),
            waiting: Vec::new(),
            fighting: Vec::new(),
            on: true,
            seed: 0,
            ended: 0,
        }
    }
}

impl Skirmishes {
    /// `SetSkirmishTable`: faction `faction`'s list for type `kind`,
    /// `(template, weight)` pairs (templates already resolved; at most
    /// [`MAX_LIST`] kept).
    pub fn set_table(&mut self, faction: u32, kind: usize, list: &[(u32, u32)]) {
        if kind >= TYPES {
            return;
        }
        let l = &mut self.tables.entry(faction).or_default()[kind];
        let list = &list[..list.len().min(MAX_LIST)];
        l.templates = list.iter().map(|e| e.0).collect();
        l.weights = list.iter().map(|e| e.1).collect();
    }

    /// `AddSkirmishTemplate`: a formation (rows and places cut to
    /// [`MAX_ROWS`] and [`MAX_PLACES`]), replacing one of its name.
    pub fn add_formation(&mut self, mut f: Formation) {
        f.rows.truncate(MAX_ROWS);
        for r in &mut f.rows {
            r.places.truncate(MAX_PLACES);
        }
        if let Some(old) = self.formations.iter_mut().find(|o| o.name == f.name) {
            *old = f;
        } else if self.formations.len() < MAX_TEMPLATES {
            self.formations.push(f);
        }
    }

    fn formation(&self, name: u32) -> Option<&Formation> {
        self.formations.iter().find(|f| f.name == name)
    }

    /// `SetGlobalSkirmishState`: on or off; on, pairing runs at once.
    pub fn set_on(&mut self, on: bool, world: &impl SkirmishWorld) {
        self.on = on;
        if on {
            self.pair(world);
        }
    }

    /// A `SkirmishZone` object placed: a point for formation `formation`,
    /// if there is such a formation and room. Whether it was registered.
    pub fn register(
        &mut self,
        object: u32,
        formation: u32,
        at: [f32; 3],
        world: &impl SkirmishWorld,
    ) -> bool {
        let Some(faction) = self.formation(formation).map(|f| f.faction) else {
            return false;
        };
        if self.points.len() >= POOL {
            return false;
        }
        self.points.push(Point {
            object,
            at,
            formation,
            faction,
            spawned: false,
            squad: Vec::new(),
        });
        let i = self.points.len() - 1;
        if self.waiting.len() < WAITING {
            self.waiting.push(i);
            if self.fighting.is_empty() {
                self.pair(world);
            }
        }
        true
    }

    /// Picks the fighting pair from the waiting points.
    fn pair(&mut self, world: &impl SkirmishWorld) {
        if !self.on || !self.fighting.is_empty() || self.waiting.len() < 2 {
            return;
        }
        for i in 0..self.waiting.len() {
            for j in i + 1..self.waiting.len() {
                let (a, b) = (&self.points[self.waiting[i]], &self.points[self.waiting[j]]);
                if a.faction == b.faction || world.relation(a.faction, b.faction) >= 0.0 {
                    continue;
                }
                let d2: f32 = (0..3).map(|k| (a.at[k] - b.at[k]).powi(2)).sum();
                if d2 >= PAIR_SQUARED {
                    continue;
                }
                self.fighting = vec![self.waiting[i], self.waiting[j]];
                self.waiting.swap_remove(j);
                self.waiting.swap_remove(i);
                return;
            }
        }
    }

    /// One tick (the 360's from the road population update).
    pub fn tick(&mut self, world: &mut impl SkirmishWorld) {
        if self.fighting.is_empty() {
            return;
        }
        for k in (0..self.fighting.len()).rev() {
            let p = self.fighting[k];
            if !self.update(p, world) {
                self.fighting.swap_remove(k);
                self.end(p);
            }
        }
        if self.fighting.len() == 1 {
            let p = self.fighting.pop().expect("one left");
            self.end(p);
        }
        // Ended points leave the pool.
        self.compact();
        self.pair(world);
    }

    fn end(&mut self, p: usize) {
        self.points[p].squad.clear();
        self.points[p].spawned = false;
        self.points[p].formation = 0;
        self.ended += 1;
    }

    /// Drops ended points, keeping the lists' indices right.
    fn compact(&mut self) {
        let keep: Vec<bool> = self
            .points
            .iter()
            .enumerate()
            .map(|(i, p)| {
                p.formation != 0 || self.waiting.contains(&i) || self.fighting.contains(&i)
            })
            .collect();
        let mut map = vec![usize::MAX; self.points.len()];
        let mut n = 0;
        for (i, k) in keep.iter().enumerate() {
            if *k {
                map[i] = n;
                n += 1;
            }
        }
        let mut i = 0;
        self.points.retain(|_| {
            i += 1;
            keep[i - 1]
        });
        for w in self.waiting.iter_mut().chain(self.fighting.iter_mut()) {
            *w = map[*w];
        }
    }

    /// A point's update (0x8223C128): whether it fights on.
    fn update(&mut self, p: usize, world: &mut impl SkirmishWorld) -> bool {
        let Some((at, yaw)) = world.object(self.points[p].object) else {
            return false;
        };
        if !self.points[p].spawned {
            self.spawn(p, at, yaw, world);
            self.points[p].spawned = true;
        }
        for m in &mut self.points[p].squad {
            if m.state == State::Done {
                continue;
            }
            if m.guid.is_none_or(|g| world.done(g)) {
                m.state = State::Done;
                m.guid = None;
                continue;
            }
            if m.state == State::Spawned
                && let Some(g) = m.guid
                && world.move_to(g, m.at)
            {
                m.state = State::Going;
            }
        }
        self.points[p].squad.iter().any(|m| m.state != State::Done)
    }

    /// The squad spawns (0x8223BE08).
    fn spawn(&mut self, p: usize, at: [f32; 3], yaw: f32, world: &mut impl SkirmishWorld) {
        let Some(f) = self.formation(self.points[p].formation).cloned() else {
            return;
        };
        let faction = self.points[p].faction;
        let (sin, cos) = yaw.sin_cos();
        let (forward, side) = ([sin, 0.0, cos], [cos, 0.0, -sin]);
        let mut squad = Vec::new();
        for i in 0..f.people() {
            let Some(place) = f.place(i) else { continue };
            let spot = [0, 1, 2].map(|k| at[k] + side[k] * place.side - forward[k] * place.behind);
            let facing = if place.backward {
                yaw + std::f32::consts::PI
            } else {
                yaw
            };
            let list = self
                .tables
                .get(&faction)
                .and_then(|t| t.get(place.kind))
                .map(|l| l.templates.clone())
                .unwrap_or_default();
            let template = (!list.is_empty()).then(|| list[self.pick(list.len())]);
            let guid = template.and_then(|t| world.spawn(t, spot, facing));
            squad.push(Member {
                guid,
                state: if guid.is_some() {
                    State::Spawned
                } else {
                    State::Done
                },
                at: spot,
                yaw: facing,
            });
        }
        self.points[p].squad = squad;
    }

    /// A random index under `n` (the 360's 0x821AD4D8, second stream).
    fn pick(&mut self, n: usize) -> usize {
        let a = self
            .seed
            .wrapping_mul(0x0019_660d)
            .wrapping_add(0x3c6e_f35f);
        let b = a.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
        self.seed = b;
        let v = (b & 0xffff_0000) | (a >> 16);
        v as usize % n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        objects: HashMap<u32, ([f32; 3], f32)>,
        people: HashMap<u32, (u32, [f32; 3], f32)>,
        dead: Vec<u32>,
        moves: Vec<(u32, [f32; 3])>,
        next: u32,
        hostile: bool,
    }

    impl SkirmishWorld for Fake {
        fn relation(&self, _: u32, _: u32) -> f32 {
            if self.hostile { -80.0 } else { 20.0 }
        }
        fn object(&self, guid: u32) -> Option<([f32; 3], f32)> {
            self.objects.get(&guid).copied()
        }
        fn spawn(&mut self, template: u32, at: [f32; 3], yaw: f32) -> Option<u32> {
            self.next += 1;
            self.people.insert(1000 + self.next, (template, at, yaw));
            Some(1000 + self.next)
        }
        fn done(&self, guid: u32) -> bool {
            self.dead.contains(&guid) || !self.people.contains_key(&guid)
        }
        fn move_to(&mut self, guid: u32, at: [f32; 3]) -> bool {
            self.moves.push((guid, at));
            true
        }
    }

    const VZ: u32 = 7;
    const CHINA: u32 = 9;

    fn row(places: &[i32]) -> Row {
        Row {
            places: places.to_vec(),
            floats: [0.0; 2],
        }
    }

    // A formation's places: three across 5 m apart, centred; two across
    // straddle the middle; each row 5 m further back; a negative place
    // faces backward; empty places keep their column.
    #[test]
    fn a_formation_spreads_its_places_on_a_5_m_grid() {
        let f = Formation {
            name: 1,
            faction: VZ,
            rows: vec![row(&[1, 2, 1]), row(&[0, -3]), row(&[4, 0, 4, 0])],
        };
        assert_eq!(f.people(), 6);
        let p = |i| f.place(i).unwrap();
        assert_eq!((p(0).side, p(1).side, p(2).side), (5.0, 0.0, -5.0));
        assert_eq!((p(1).kind, p(1).behind), (2, 0.0));
        assert_eq!(
            p(3),
            Place {
                side: -2.5,
                behind: 5.0,
                backward: true,
                kind: 3
            }
        );
        assert_eq!((p(4).side, p(5).side, p(5).behind), (7.5, -2.5, 10.0));
        assert!(f.place(6).is_none());
    }

    fn setup(world: &mut Fake) -> Skirmishes {
        let mut s = Skirmishes::default();
        s.set_table(VZ, 1, &[(100, 1), (101, 3)]);
        s.set_table(CHINA, 1, &[(200, 1)]);
        s.add_formation(Formation {
            name: 11,
            faction: VZ,
            rows: vec![row(&[1, 1])],
        });
        s.add_formation(Formation {
            name: 22,
            faction: CHINA,
            rows: vec![row(&[1, -1, 1])],
        });
        world.objects.insert(50, ([0.0; 3], 0.0));
        world
            .objects
            .insert(60, ([0.0, 0.0, 80.0], std::f32::consts::PI));
        s
    }

    // Two hostile points within 100 m pair, spawn their squads once, send
    // each person to their place, and end once everyone is dead.
    #[test]
    fn a_hostile_pair_spawns_its_squads_and_ends_when_they_are_dead() {
        let mut w = Fake {
            hostile: true,
            ..Fake::default()
        };
        let mut s = setup(&mut w);
        // No formation of that name: not registered.
        assert!(!s.register(70, 99, [0.0; 3], &w));
        assert!(s.register(50, 11, [0.0; 3], &w));
        assert!(s.fighting.is_empty());
        assert!(s.register(60, 22, [0.0, 0.0, 80.0], &w));
        assert_eq!(s.fighting.len(), 2);
        assert!(s.waiting.is_empty());
        s.tick(&mut w);
        assert_eq!(w.people.len(), 5);
        assert_eq!(w.moves.len(), 5);
        // The VZ pair stands 2.5 m either side of their point, facing its
        // way; China's point faces back (pi), and its middle man faces
        // back from it.
        let vz: Vec<_> = w.people.values().filter(|p| p.0 != 200).collect();
        assert!(vz.iter().all(|p| (p.1[0].abs() - 2.5).abs() < 1e-4));
        let backward = w
            .people
            .values()
            .filter(|p| p.0 == 200 && (p.2 - std::f32::consts::TAU).abs() < 1e-4)
            .count();
        assert_eq!(backward, 1);
        // Spawned once only.
        s.tick(&mut w);
        assert_eq!(w.people.len(), 5);
        assert_eq!(w.moves.len(), 5);
        // All of China's dead: that point ends, and the lone VZ one too.
        w.dead
            .extend(w.people.iter().filter(|p| p.1.0 == 200).map(|p| *p.0));
        s.tick(&mut w);
        assert!(s.fighting.is_empty());
        assert_eq!(s.ended, 2);
        assert!(s.points.is_empty());
    }

    // Points of one faction, of friends, or more than 100 m apart don't
    // pair; switched off, none do until switched on.
    #[test]
    fn only_hostile_factions_near_each_other_pair() {
        let mut w = Fake::default();
        let mut s = setup(&mut w);
        s.register(50, 11, [0.0; 3], &w);
        s.register(60, 22, [0.0, 0.0, 80.0], &w);
        assert!(s.fighting.is_empty(), "friends");
        w.hostile = true;
        let mut s = setup(&mut w);
        s.register(50, 11, [0.0; 3], &w);
        s.register(60, 22, [0.0, 0.0, 120.0], &w);
        assert!(s.fighting.is_empty(), "120 m apart");
        let mut s = setup(&mut w);
        s.register(50, 11, [0.0; 3], &w);
        s.register(51, 11, [0.0; 3], &w);
        assert!(s.fighting.is_empty(), "one faction");
        let mut s = setup(&mut w);
        s.set_on(false, &w);
        s.register(50, 11, [0.0; 3], &w);
        s.register(60, 22, [0.0, 0.0, 80.0], &w);
        assert!(s.fighting.is_empty(), "off");
        s.set_on(true, &w);
        assert_eq!(s.fighting.len(), 2);
    }

    // The pool holds 128 points, 32 waiting; a point whose object is gone
    // ends; the table keeps 64 templates for a type.
    #[test]
    fn the_pool_and_lists_have_the_360s_limits() {
        let w = Fake::default();
        let mut s = setup(&mut Fake::default());
        for i in 0..200 {
            s.register(1000 + i, 11, [0.0; 3], &w);
        }
        assert_eq!((s.points.len(), s.waiting.len()), (POOL, WAITING));
        let long: Vec<(u32, u32)> = (0..100).map(|t| (t, 1)).collect();
        s.set_table(VZ, 2, &long);
        assert_eq!(s.tables[&VZ][2].templates.len(), MAX_LIST);
        s.set_table(VZ, 10, &long);
        let mut w = Fake {
            hostile: true,
            ..Fake::default()
        };
        let mut s = setup(&mut w);
        s.register(50, 11, [0.0; 3], &w);
        s.register(60, 22, [0.0, 0.0, 80.0], &w);
        s.tick(&mut w);
        w.objects.remove(&50);
        s.tick(&mut w);
        assert!(s.fighting.is_empty());
    }
}
