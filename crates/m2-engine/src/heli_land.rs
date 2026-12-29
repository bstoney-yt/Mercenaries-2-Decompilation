//! Where an AI helicopter lands, as the 360 code finds it: its `HeliLand`
//! task (0x822AF3D8) asks the landing-zone manager (0x822CE968, 32 at
//! once, stepped each frame by 0x822CEB80) for a spot near its target,
//! and the manager works outward from it in a square spiral of cells
//! (0x822CDB60), three rays a think, until a 3x3 patch is level enough,
//! dry, and clear above.
//!
//! The scripts' `Ai.TestDropZone` (0x82312540) queues the same search
//! with the sizes its table gives ([`DropZone`]) and hears the outcome
//! through its `Callback`: `(found, x, y, z)`, the spot (0x822CEB80: the
//! first value is whether the search's state is 5, found; then the
//! window's centre, 0x822CD988).
//!
//! The upper clearance check passes through trees (from the 360 code:
//! 0x822CDB60 gathers the bodies in a box the clear radius wide over the
//! spot, puts every one of kind 6 whose object is labelled `tree`,
//! 0x71246D6D, on its cast's ignore list with the helicopter, then casts
//! by 0x822CE820; the lower check, before it, ignores only the
//! helicopter): [`PilotWorld::column_past_trees`], the trees being the
//! objects whose template's `Label` is `tree`
//! ([`crate::world::Templates::trees`]; the island's tree-table trees by
//! their species' template).
//!
//! The clearance checks sweep a disc, not a ball (from the 360 code,
//! Round 4 of the landing-filter trace). 0x822CE820 casts a cylinder
//! 0.1 m tall with a 0.05 m skin straight down:
//! - first of `InnerRadius`, from `OuterHeightTolerance` over the patch's
//!   lowest cell down to `InnerHeightTolerance`;
//! - then of `OuterRadius`, from `HeightMax` down to
//!   `OuterHeightTolerance`.
//!
//! So a box, a fence or a dumpster lower than the tolerance under the
//! disc doesn't count ([`crate::Physics::disc_meets_below`]). Both casts
//! use the search's own layer mask (0x502DBF6E), which sees solid shapes.
//!
//! Provenance: from the 360 code, but where noted. Inferred: that the
//! terrain is on a layer that mask sees. Open:
//! - how the hit collector (vtable 0x820C7BF4) skips the bodies on its
//!   ignore list (taken as: never counted);
//! - what body kind 6 is, whose `tree`-labelled (0x71246D6D) entities the
//!   upper check leaves out (taken as every placed object).

use m2_math::glam::Vec3;

use crate::heli_pilot::PilotWorld;

/// A cell with nothing under it within 10 m (the grid's -127).
const MISS: f32 = f32::MIN;

/// How a search stands (its record's +0x4C).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Search {
    /// Still looking.
    Looking,
    /// A spot: where the helicopter sets down.
    Found(Vec3),
    /// None within its radius (or the ground at the target too far off).
    Failed,
}

/// A drop zone test as the scripts' `Ai.TestDropZone` asks it
/// (0x82312540): its table's fields, by where the 360 keeps them in the
/// request (0x822CE968 copies them into the search's slot).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropZone {
    /// `SearchRadius` (+0xC).
    pub search_radius: f32,
    /// `InnerRadius` (+0x10): the cell's size.
    pub inner_radius: f32,
    /// `OuterRadius` (+0x14): the clear radius over the spot.
    pub outer_radius: f32,
    /// `InnerHeightTolerance` (+0x18): the most the patch may rise.
    pub inner_height: f32,
    /// `OuterHeightTolerance` (+0x1C) and `HeightMax` (+0x20): the
    /// heights the clearance is checked between.
    pub outer_height: f32,
    pub height_max: f32,
    /// `Water` (+0x2C): a spot on the water (the search's other branch,
    /// not modelled here).
    pub water: bool,
    /// `NoHeightRestriction` (+0x2D): the point may be off the ground.
    pub no_height_restriction: bool,
}

/// How far the ground under a test's point may lie from the point's
/// height (0x822CDB60, after 0x822CD9F8), metres.
const GROUND_TOLERANCE: f32 = 2.0;

/// The ground under `at` as a search's first check reads it (0x822CD9F8):
/// the first thing a ray meets from 1000 m down to -1000 m (the search's
/// layer mask, 0x502DBF6E: solid shapes, a building's roof among them),
/// or the water over it if higher; -10000 for neither.
pub fn ground_at(world: &mut dyn PilotWorld, at: Vec3) -> f32 {
    let hit = world
        .ground(
            Vec3::new(at.x, 1000.0, at.z),
            Vec3::new(at.x, -1000.0, at.z),
        )
        .map(|p| p.y);
    match (hit, world.water(at)) {
        (Some(h), Some(w)) => h.max(w),
        (Some(h), None) => h,
        (None, Some(w)) => w,
        (None, None) => -10000.0,
    }
}

/// Whether a drop zone test for a point lying at `at` gets past its
/// first check ([`ground_at`] within 2 m of its height): not under a
/// roof, nor a tree's crown, nor a bridge.
pub fn sky_open(world: &mut dyn PilotWorld, at: Vec3) -> bool {
    (ground_at(world, at) - at.y).abs() <= GROUND_TOLERANCE
}

/// How far ahead of the thrower a thrown designator (a delivery's smoke)
/// comes to rest, metres. From the logs: ChiCon053 (nightly 2026-12-12),
/// thrown from [-3251.5, 13.8, 396.3], lay at [-3252.8, 13.8, 404.4].
pub const SMOKE_LANDS: f32 = 8.0;
/// How far from where it was meant to land a thrown designator may come
/// to rest, metres: every spot that far round the landing must be under
/// open sky too. From the logs: ChiCon051 (#1365's check at 55550897),
/// 16 throws planned to land at [-1920.5, 15.4, 926.5] lay up to 3.6 m
/// off it, under the edge of an outpost object 5 m up, and every test
/// failed at once. Autoplayer tuning, not game behaviour.
pub const SMOKE_SCATTER: f32 = 4.0;
/// A driver within this of its stand (metres, flat) throws from there.
/// Autoplayer tuning, not game behaviour.
pub const SMOKE_STAND: f32 = 2.5;
/// The rings round a place a driver looks for a stand on (metres out),
/// and the ways round each. Autoplayer tuning, not game behaviour.
const STAND_RINGS: [f32; 7] = [3.0, 6.0, 9.0, 12.0, 15.0, 18.0, 21.0];
const STAND_WAYS: usize = 12;

/// A soldier delivery's drop zone test as its smoke's script asks it
/// (`MrxSupportDesignator.ValidateLandingZone`): `InnerRadius` 3,
/// `InnerHeightTolerance` 2, `SearchRadius` 20, not on water; the
/// helicopter's `nOuterRadius` and `nHeightMax` from the script's
/// `_heliTemplateData`, and its `nOuterHeightTolerance` plus 8. These are
/// the table's `default` entry's (13, 16, 2.5): the CH delivery's
/// `Ka29b (Full)` has 11, 16, 2.5 and the GR one's `UH1 Transport (GR)
/// (Full)` 13, 16, 2.5, so a spot this passes passes theirs. From the
/// scripts.
pub const DELIVERY_ZONE: DropZone = DropZone {
    search_radius: 20.0,
    inner_radius: 3.0,
    outer_radius: 13.0,
    inner_height: 2.0,
    outer_height: 10.5,
    height_max: 16.0,
    water: false,
    no_height_restriction: false,
};

/// Runs a drop zone test for a point lying at `at` to its end: the spot
/// found, if any.
pub fn test_finds(world: &mut dyn PilotWorld, at: Vec3, zone: &DropZone) -> Option<Vec3> {
    let mut s = LandingSearch::drop_zone(at, zone);
    // Each think moves the window a cell; the spiral is at most
    // (2 * rings + 1)^2 cells, with a few to fill the window first.
    let rings = (zone.search_radius / zone.inner_radius.max(0.1)) as usize;
    for _ in 0..(2 * rings + 3).pow(2) + 8 {
        match s.step(world) {
            Search::Looking => {}
            Search::Found(p) => return Some(p),
            Search::Failed => return None,
        }
    }
    None
}

/// Where a driver (the autoplay) stands to throw a delivery's designator
/// by `point`, and where it is to land ([`SMOKE_LANDS`] on): a stand and
/// the way out under open sky ([`sky_open`]), and a landing spot that
/// `zone`'s test passes ([`test_finds`]). Where she is, `her`, if she
/// may throw from there (towards the point first); else the nearest to
/// her of the stands round the point ([`STAND_RINGS`]), thrown outwards.
/// `None` where there is none.
///
/// Autoplayer tuning (the test driver, not the game): a player steps out
/// from under a roof and away from the buildings to throw; the 360's test fails a smoke that rests under a
/// roof, and one whose spot has no room (ChiCon053's capture point is in
/// a shack amid the outpost's buildings).
pub fn throw_spot(
    world: &mut dyn PilotWorld,
    zone: &DropZone,
    point: Vec3,
    her: Vec3,
) -> Option<(Vec3, Vec3)> {
    let way = |k: usize| {
        let a = std::f32::consts::TAU * k as f32 / STAND_WAYS as f32;
        Vec3::new(a.sin(), 0.0, a.cos())
    };
    let here = her.with_y(point.y);
    let toward = (point - here).with_y(0.0).normalize_or_zero();
    // (how far she goes, stand, way thrown), nearest first.
    let mut tries: Vec<(f32, Vec3, Vec3)> = Vec::new();
    if toward != Vec3::ZERO {
        tries.push((0.0, here, toward));
    }
    tries.extend((0..STAND_WAYS).map(|k| (0.0, here, way(k))));
    for r in STAND_RINGS {
        for k in 0..STAND_WAYS {
            let stand = point + way(k) * r;
            tries.push((stand.distance(here), stand, way(k)));
        }
    }
    tries.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, stand, u) in tries {
        let lands = stand + u * SMOKE_LANDS;
        if !(sky_open(world, stand) && sky_open(world, stand + u * (SMOKE_LANDS * 0.5))) {
            continue;
        }
        let ground = ground_at(world, lands);
        if (ground - lands.y).abs() > GROUND_TOLERANCE {
            continue;
        }
        let scattered = (0..STAND_WAYS).any(|k| {
            let at = lands.with_y(ground) + way(k) * SMOKE_SCATTER;
            !sky_open(world, at)
        });
        if scattered {
            continue;
        }
        if test_finds(world, lands.with_y(ground), zone).is_some() {
            return Some((stand, lands.with_y(ground)));
        }
    }
    None
}

/// A landing-zone request and its search, as the manager keeps it (0x50
/// bytes a slot).
#[derive(Clone, Debug, PartialEq)]
pub struct LandingSearch {
    /// The point asked for, its height the ground there once found
    /// (+0x0..+0x8).
    pub target: Vec3,
    /// How far out it looks (+0xC: 20), its cell's size (+0x10), the
    /// clear radius over the spot (+0x14), the most the patch may rise
    /// (+0x18, `LandingSlopeTolerance`), and the two heights the
    /// clearance is checked between over it (+0x1C, `OuterHeightTolerance`;
    /// +0x20, the helicopter's box height plus its `MinAltitude`).
    pub radius: f32,
    pub step: f32,
    pub clear: f32,
    pub slope: f32,
    pub low: f32,
    pub high: f32,
    /// Where the window is (+0x34, +0x3C) and the spot's height in it
    /// (+0x38).
    centre: Vec3,
    /// The window's heights (+0x40..+0x48: rows -z to +z, columns -x to
    /// +x), the steps in this side of the spiral (+0x49), the ring
    /// (+0x4A) and the side (+0x4C: 0 filling, 1..4 the sides).
    grid: [f32; 9],
    counter: i32,
    ring: i32,
    side: u8,
    done: Option<Search>,
    /// The request's `Water` or `NoHeightRestriction` (+0x2C, +0x2D):
    /// a point off the ground doesn't fail it (0x822CDB60).
    anywhere: bool,
}

impl LandingSearch {
    /// A request as `HeliLand` makes it (0x822AF3D8): for a helicopter
    /// whose box is `size` (lo, hi, model space) with its `MinAltitude`,
    /// `LandingSlopeTolerance` and `OuterHeightTolerance`, near `target`.
    /// It sets the request's `NoHeightRestriction` (+0x2D, at 0x822AF5D8):
    /// a point under a roof or a tree doesn't fail it, as it does a smoke's
    /// `Ai.TestDropZone` that leaves it out.
    pub fn new(
        target: Vec3,
        size: (Vec3, Vec3),
        min_altitude: f32,
        slope: f32,
        outer: f32,
    ) -> Self {
        let (lo, hi) = size;
        let clear = (hi - lo).with_y(0.0).length() * 0.375;
        let step = clear * 0.3;
        Self {
            target,
            radius: 20.0,
            step,
            clear,
            slope,
            low: outer,
            high: (hi.y - lo.y) + min_altitude,
            // It starts three cells to +z and fills its window coming
            // back (0x822CE968).
            centre: Vec3::new(target.x, target.y, target.z + 3.0 * step),
            grid: [MISS; 9],
            counter: 0,
            ring: 0,
            side: 0,
            done: None,
            anywhere: true,
        }
    }

    /// The search for a drop zone test (`Ai.TestDropZone`) near `target`.
    pub fn drop_zone(target: Vec3, zone: &DropZone) -> Self {
        let step = zone.inner_radius.max(0.1);
        Self {
            target,
            radius: zone.search_radius,
            step,
            clear: zone.outer_radius,
            slope: zone.inner_height,
            low: zone.outer_height,
            high: zone.height_max,
            centre: Vec3::new(target.x, target.y, target.z + 3.0 * step),
            grid: [MISS; 9],
            counter: 0,
            ring: 0,
            side: 0,
            done: None,
            anywhere: zone.water || zone.no_height_restriction,
        }
    }

    /// Where the window stands (+0x34..+0x3C): what the callback hears.
    pub fn centre(&self) -> Vec3 {
        self.centre
    }

    /// How it stands.
    pub fn result(&self) -> Search {
        self.done.unwrap_or(Search::Looking)
    }

    /// One think of the search (0x822CDB60).
    pub fn step(&mut self, world: &mut dyn PilotWorld) -> Search {
        if let Some(d) = self.done {
            return d;
        }
        let s = self.step;
        let rings = (self.radius / s) as i32;
        // First the ground at the target itself (0x822CD9F8): the first
        // thing down from 1000 m, or the water over it.
        if self.side == 0 && self.counter == 0 {
            let at = self.target;
            let ground = ground_at(world, at);
            if !self.anywhere && (at.y - ground).abs() > GROUND_TOLERANCE {
                self.done = Some(Search::Failed);
                return Search::Failed;
            }
            self.target.y = ground;
            self.centre.y = ground;
        }
        let g = &mut self.grid;
        let (cx, cz) = (self.centre.x, self.centre.z);
        let mut evaluate = true;
        // The window moves a cell and three new cells are cast.
        let cells: [(f32, f32, usize); 3] = match self.side {
            0 | 1 => {
                self.counter += 1;
                if self.side == 0 {
                    evaluate = self.counter == 3;
                    if evaluate {
                        self.counter = 0;
                        self.side = 1;
                    }
                } else if self.counter == self.ring * 2 + 1 {
                    self.ring += 1;
                    if rings < self.ring {
                        self.done = Some(Search::Failed);
                        return Search::Failed;
                    }
                    self.counter = 0;
                    self.side = 2;
                }
                // Towards -z.
                *g = [MISS, MISS, MISS, g[0], g[1], g[2], g[3], g[4], g[5]];
                self.centre.z -= s;
                [
                    (cx - s, cz - 2.0 * s, 0),
                    (cx, cz - 2.0 * s, 1),
                    (cx + s, cz - 2.0 * s, 2),
                ]
            }
            2 => {
                self.counter += 1;
                if self.counter == self.ring * 2 - 1 {
                    self.counter = 0;
                    self.side = 3;
                }
                // Towards +x.
                *g = [g[1], g[2], MISS, g[4], g[5], MISS, g[7], g[8], MISS];
                self.centre.x += s;
                [
                    (cx + 2.0 * s, cz - s, 2),
                    (cx + 2.0 * s, cz, 5),
                    (cx + 2.0 * s, cz + s, 8),
                ]
            }
            3 => {
                self.counter += 1;
                if self.counter == self.ring * 2 {
                    self.counter = 0;
                    self.side = 4;
                }
                // Towards +z.
                *g = [g[3], g[4], g[5], g[6], g[7], g[8], MISS, MISS, MISS];
                self.centre.z += s;
                [
                    (cx - s, cz + 2.0 * s, 6),
                    (cx, cz + 2.0 * s, 7),
                    (cx + s, cz + 2.0 * s, 8),
                ]
            }
            _ => {
                self.counter += 1;
                if self.counter == self.ring * 2 {
                    self.counter = 0;
                    self.side = 1;
                }
                // Towards -x.
                *g = [MISS, g[0], g[1], MISS, g[3], g[4], MISS, g[6], g[7]];
                self.centre.x -= s;
                [
                    (cx - 2.0 * s, cz - s, 0),
                    (cx - 2.0 * s, cz, 3),
                    (cx - 2.0 * s, cz + s, 6),
                ]
            }
        };
        // Each cell: the first thing between 10 m over and 10 m under the
        // ground at the target, kept to a 128th of 10 m (a byte).
        let y = self.target.y;
        for (x, z, i) in cells {
            let hit = world.ground(Vec3::new(x, y + 10.0, z), Vec3::new(x, y - 10.0, z));
            self.grid[i] = match hit {
                Some(p) => {
                    let b = ((p.y - y) * 0.1 * 128.0) as i32 as i8;
                    f32::from(b.max(-126)) / 128.0 * 10.0 + y
                }
                None => MISS,
            };
        }
        if !evaluate {
            return Search::Looking;
        }
        // Level and dry enough: the patch's highest (or the water) less
        // its lowest under its slope tolerance.
        let lowest = self.grid.iter().copied().fold(f32::MAX, f32::min);
        let mut highest = self.grid.iter().copied().fold(f32::MIN, f32::max);
        let spot = Vec3::new(self.centre.x, self.centre.y - 10.0, self.centre.z);
        if let Some(w) = world.water(spot) {
            highest = highest.max(w);
        }
        if lowest == MISS || self.slope <= highest - lowest {
            self.centre.y = y + 1.0;
            return Search::Looking;
        }
        self.centre.y = lowest;
        // Clear near the ground (a ball the cell's size from `low` over
        // the spot down to `slope` over it), then clear above (one the
        // clear radius wide from `high` down to `low`).
        let at = |h: f32| Vec3::new(self.centre.x, lowest + h, self.centre.z);
        if world.column(at(self.low), self.low - self.slope, self.step) {
            return Search::Looking;
        }
        if world.column_past_trees(at(self.high), self.high - self.low, self.clear) {
            return Search::Looking;
        }
        let found = Search::Found(Vec3::new(self.centre.x, lowest, self.centre.z));
        self.done = Some(found);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_math::glam::Quat;

    /// Level ground at 0 but a block over x < 5 (3 m high), and a pole at
    /// (`pole`) that fills the column checks.
    struct Field {
        pole: Option<Vec3>,
    }

    impl PilotWorld for Field {
        fn ground(&mut self, from: Vec3, to: Vec3) -> Option<Vec3> {
            let h = if from.x < 5.0 { 3.0 } else { 0.0 };
            (from.y >= h && to.y <= h).then(|| Vec3::new(from.x, h, from.z))
        }
        fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
            1.0
        }
        fn column(&mut self, top: Vec3, _: f32, radius: f32) -> bool {
            self.pole
                .is_some_and(|p| (p - top).with_y(0.0).length() < radius + 0.5)
        }
    }

    /// Level ground at 0 under a shack's roof, 4 m up over |x|, |z| < 5.
    struct Shack;

    impl PilotWorld for Shack {
        fn ground(&mut self, from: Vec3, to: Vec3) -> Option<Vec3> {
            let roof = from.x.abs() < 5.0 && from.z.abs() < 5.0;
            let h = if roof && from.y >= 4.0 { 4.0 } else { 0.0 };
            (from.y >= h && to.y <= h).then(|| from.with_y(h))
        }
        fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
            1.0
        }
    }

    // ChiCon053 (nightly 2026-12-12): her smoke lay in the shack round
    // the capture point, the test's first ray met the roof 7 m over it,
    // and the test failed at once, eight calls running.
    #[test]
    fn a_smoke_under_a_roof_fails_its_test_at_once() {
        let zone = DropZone {
            search_radius: 20.0,
            inner_radius: 3.0,
            outer_radius: 13.0,
            inner_height: 2.0,
            outer_height: 2.5,
            height_max: 16.0,
            water: false,
            no_height_restriction: false,
        };
        let mut s = LandingSearch::drop_zone(Vec3::new(1.0, 0.0, 0.0), &zone);
        assert_eq!(s.step(&mut Shack), Search::Failed);
        // Answered where the window started: 3 cells to +z.
        assert_eq!(s.centre(), Vec3::new(1.0, 0.0, 9.0));
        assert!(!sky_open(&mut Shack, Vec3::new(1.0, 0.0, 0.0)));
        assert!(sky_open(&mut Shack, Vec3::new(9.0, 0.0, 0.0)));
    }

    #[test]
    fn a_driver_in_the_shack_steps_out_to_throw() {
        let zone = DropZone {
            outer_radius: 4.0,
            height_max: 3.0,
            ..DELIVERY_ZONE
        };
        let point = Vec3::ZERO;
        // In the shack: out to a stand whose throw lands where the test
        // finds a spot.
        let (stand, lands) =
            throw_spot(&mut Shack, &zone, point, Vec3::new(1.0, 0.0, -2.0)).unwrap();
        assert!(sky_open(&mut Shack, stand) && sky_open(&mut Shack, lands));
        assert!(test_finds(&mut Shack, lands, &zone).is_some());
        assert!((lands - stand).length() > SMOKE_LANDS - 1e-3);
        // Already out, with room ahead: from where she is.
        let her = Vec3::new(0.0, 0.0, -18.0);
        let (stand, lands) = throw_spot(&mut Shack, &zone, point, her).unwrap();
        assert_eq!(stand, her);
        assert!(test_finds(&mut Shack, lands, &zone).is_some());
    }

    // ChiCon051 (#1365's check at 55550897): thrown from where she stood,
    // her smoke was to land just clear of an outpost object's edge, rolled
    // under it (up to 3.6 m off) and failed its test, 16 calls running.
    #[test]
    fn a_throw_meant_to_land_by_a_roof_edge_is_taken_further_out() {
        let zone = DropZone {
            outer_radius: 4.0,
            height_max: 3.0,
            ..DELIVERY_ZONE
        };
        // From z = -14 towards the point it lands at z = -6, 1 m off the
        // roof's edge: thrown another way.
        let her = Vec3::new(0.0, 0.0, -14.0);
        let (_, lands) = throw_spot(&mut Shack, &zone, Vec3::ZERO, her).unwrap();
        assert!(lands.distance(Vec3::new(0.0, 0.0, -6.0)) > 1.0, "{lands}");
        for k in 0..STAND_WAYS {
            let a = std::f32::consts::TAU * k as f32 / STAND_WAYS as f32;
            let at = lands + Vec3::new(a.sin(), 0.0, a.cos()) * SMOKE_SCATTER;
            assert!(sky_open(&mut Shack, at), "{at}");
        }
        assert!(test_finds(&mut Shack, lands, &zone).is_some());
    }

    fn search(at: Vec3) -> LandingSearch {
        let size = (Vec3::new(-2.0, 0.0, -6.0), Vec3::new(2.0, 3.0, 6.0));
        LandingSearch::new(at, size, 10.0, 1.0, 1.5)
    }

    /// Level open ground with one tree (`tree`), 1 m across: every
    /// clearance check it falls in meets it, but the upper one when that
    /// passes through trees (`past_trees`), as the 360's does.
    struct Grove {
        tree: Vec3,
        past_trees: bool,
        upper_checks: u32,
    }

    impl PilotWorld for Grove {
        fn ground(&mut self, from: Vec3, _: Vec3) -> Option<Vec3> {
            Some(from.with_y(0.0))
        }
        fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
            1.0
        }
        fn column(&mut self, top: Vec3, _: f32, radius: f32) -> bool {
            (self.tree - top).with_y(0.0).length() < radius + 0.5
        }
        fn column_past_trees(&mut self, top: Vec3, down: f32, radius: f32) -> bool {
            self.upper_checks += 1;
            !self.past_trees && self.column(top, down, radius)
        }
    }

    // A tree 8 m from the target is inside the soldier delivery's 13 m
    // clear radius: the 360's upper check passes through it and lands on
    // the target; one meeting it (the port before) spirals away from it.
    #[test]
    fn the_upper_clearance_check_passes_through_trees() {
        let zone = DropZone {
            search_radius: 20.0,
            inner_radius: 3.0,
            outer_radius: 13.0,
            inner_height: 2.0,
            outer_height: 2.5,
            height_max: 16.0,
            water: false,
            no_height_restriction: false,
        };
        let target = Vec3::new(100.0, 0.0, 100.0);
        let run = |past_trees| {
            let mut w = Grove {
                tree: target + Vec3::new(8.0, 0.0, 0.0),
                past_trees,
                upper_checks: 0,
            };
            let mut s = LandingSearch::drop_zone(target, &zone);
            for _ in 0..2000 {
                if let Search::Found(p) = s.step(&mut w) {
                    return (Some(p), w.upper_checks);
                }
                if s.result() == Search::Failed {
                    break;
                }
            }
            (None, w.upper_checks)
        };
        let (spot, checks) = run(true);
        assert_eq!(spot, Some(target), "on the target past the tree");
        assert_eq!(checks, 1);
        let (spot, checks) = run(false);
        let spot = spot.expect("a spot clear of the tree");
        assert!((spot - target).length() > 1.0, "{spot}");
        assert!(checks > 1);
    }

    // On level open ground it settles on the target itself once its
    // window has filled (three thinks).
    #[test]
    fn on_open_level_ground_it_lands_on_the_point() {
        let mut s = search(Vec3::new(20.0, 0.0, 0.0));
        let mut w = Field { pole: None };
        assert_eq!(s.step(&mut w), Search::Looking);
        assert_eq!(s.step(&mut w), Search::Looking);
        let Search::Found(p) = s.step(&mut w) else {
            panic!("{:?}", s.result());
        };
        assert!((p - Vec3::new(20.0, 0.0, 0.0)).length() < 1e-3, "{p}");
    }

    // At the edge of a 3 m step the patch isn't level: it spirals out to
    // a level patch clear of the edge.
    #[test]
    fn at_a_step_it_spirals_out_to_level_ground() {
        let mut s = search(Vec3::new(5.0, 0.0, 0.0));
        let mut w = Field { pole: None };
        let mut found = None;
        for _ in 0..400 {
            if let Search::Found(p) = s.step(&mut w) {
                found = Some(p);
                break;
            }
        }
        let p = found.expect("a spot");
        assert!(p.x - s.step >= 5.0 || p.x + s.step < 5.0, "{p}");
    }

    // Something standing over the target keeps it off the target; asked
    // for a point far over the ground it lands on the ground under it, the
    // helicopter's own request having no height restriction (0x822AF5D8).
    #[test]
    fn it_keeps_clear_of_what_stands_there_and_lands_under_a_point_in_the_air() {
        let mut s = search(Vec3::new(20.0, 0.0, 0.0));
        let mut w = Field {
            pole: Some(Vec3::new(20.0, 0.0, 0.0)),
        };
        let mut found = None;
        for _ in 0..400 {
            if let Search::Found(p) = s.step(&mut w) {
                found = Some(p);
                break;
            }
        }
        let p = found.expect("a spot");
        assert!(
            (p - Vec3::new(20.0, 0.0, 0.0)).with_y(0.0).length() > s.clear,
            "{p}"
        );
        // Asked far off the ground: the ground there is its height.
        let mut s = search(Vec3::new(20.0, 30.0, 0.0));
        let mut w = Field { pole: None };
        let found = (0..3).map(|_| s.step(&mut w)).last();
        assert_eq!(found, Some(Search::Found(Vec3::new(20.0, 0.0, 0.0))));
    }

    /// `pursuitcopter`'s test (its `FindLZ`): inner radius 6, outer 19,
    /// heights 1, 2.5 and 20, searched 40 m out, dry.
    const PURSUIT: DropZone = DropZone {
        search_radius: 40.0,
        inner_radius: 6.0,
        outer_radius: 19.0,
        inner_height: 1.0,
        outer_height: 2.5,
        height_max: 20.0,
        water: false,
        no_height_restriction: false,
    };

    // A drop zone test searches with the script's sizes: on open level
    // ground the point itself; by a pole, a spot clear of it by the outer
    // radius, within the search radius; asked off the ground, it fails
    // unless the test says the height doesn't matter.
    #[test]
    fn a_drop_zone_test_searches_with_the_scripts_sizes() {
        let at = Vec3::new(40.0, 0.0, 0.0);
        let mut s = LandingSearch::drop_zone(at, &PURSUIT);
        assert_eq!((s.radius, s.step, s.clear), (40.0, 6.0, 19.0));
        let mut w = Field { pole: None };
        let found = (0..3).map(|_| s.step(&mut w)).last();
        assert_eq!(found, Some(Search::Found(at)));
        let mut s = LandingSearch::drop_zone(at, &PURSUIT);
        let mut w = Field { pole: Some(at) };
        let p = (0..2000)
            .find_map(|_| match s.step(&mut w) {
                Search::Found(p) => Some(p),
                _ => None,
            })
            .expect("a spot");
        let off = (p - at).with_y(0.0).length();
        assert!(off > 19.0 && off <= 40.0 + 2.0 * 6.0, "{p}");
        let high = at + Vec3::Y * 30.0;
        let mut w = Field { pole: None };
        assert_eq!(
            LandingSearch::drop_zone(high, &PURSUIT).step(&mut w),
            Search::Failed
        );
        let free = DropZone {
            no_height_restriction: true,
            ..PURSUIT
        };
        assert_ne!(
            LandingSearch::drop_zone(high, &free).step(&mut w),
            Search::Failed
        );
    }

    // Over open water nothing is found within the search radius: the
    // cells under the water's surface are out of reach or not level with
    // it.
    #[test]
    fn a_dry_drop_zone_test_over_deep_water_fails() {
        struct Sea;
        impl PilotWorld for Sea {
            fn ground(&mut self, from: Vec3, to: Vec3) -> Option<Vec3> {
                (from.y >= -40.0 && to.y <= -40.0).then(|| from.with_y(-40.0))
            }
            fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
                1.0
            }
            fn water(&mut self, _: Vec3) -> Option<f32> {
                Some(0.0)
            }
        }
        let mut s = LandingSearch::drop_zone(Vec3::ZERO, &PURSUIT);
        let end = (0..5000)
            .map(|_| s.step(&mut Sea))
            .find(|r| *r != Search::Looking);
        assert_eq!(end, Some(Search::Failed));
    }
}
