//! The ground and the water at a point, apart from [`Physics`]: what the
//! scripts ask while the game still holds the physics world.
//!
//! From the 360 code: `Pg.FindPointFromCamera` (0x823374C0) and
//! `Pg.SpawnFromCamera` (0x82336E58) take the terrain's height (the ground
//! query by x and z, 0x82194E20) or the water's (`Water_HeightAt`,
//! 0x821D15A0) at their point, whichever is higher.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use m2_math::glam::Vec3;
use rapier3d::prelude as r;

use super::{Physics, vector};

/// The loaded terrain cells' shapes and places, by cell.
pub(super) type Cells = Arc<HashMap<u32, (r::SharedShape, r::Pose)>>;

/// Every terrain cell there is, loaded or not: cell and centre
/// ([`Physics::set_terrain_cells`]).
pub(super) type Known = Arc<Vec<(u32, Vec3)>>;

/// The terrain and water as they were when taken
/// ([`Physics::ground_snapshot`]). Cheap to take: the shapes are shared.
#[derive(Clone)]
pub struct GroundSnapshot {
    cells: Cells,
    known: Known,
    sea: Option<f32>,
    inland: Option<Arc<m2_assets::water::WaterHeights>>,
    time: f32,
}

impl fmt::Debug for GroundSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroundSnapshot")
            .field("cells", &self.cells.len())
            .field("sea", &self.sea)
            .finish()
    }
}

impl GroundSnapshot {
    /// The terrain's height at `x`, `z`, the highest of the loaded cells
    /// there, as [`Physics::terrain_height`] reads it.
    pub fn terrain_height(&self, x: f32, z: f32) -> Option<f32> {
        let top = crate::seats::WORLD_HEIGHT;
        let ray = r::Ray::new(vector(Vec3::new(x, top, z)), vector(Vec3::NEG_Y));
        self.cells
            .values()
            .filter_map(|(shape, at)| {
                let b = shape.compute_aabb(at);
                if x < b.mins.x || x > b.maxs.x || z < b.mins.z || z > b.maxs.z {
                    return None;
                }
                shape.cast_ray(at, &ray, top * 2.0, true).map(|t| top - t)
            })
            .reduce(f32::max)
    }

    /// The water's surface at `x`, `z`, waves and all
    /// ([`crate::sea::surface`], 0x821D15A0): the higher of the sea's and a
    /// river's or pool's, as [`Physics::water_at`] has them. None where the
    /// water heights say there is no water at all ([`Physics::sea_at`]).
    /// Not ported: the moving surface's term (0x821D2F80), which the 360
    /// adds for these callers.
    pub fn water_height(&self, x: f32, z: f32) -> Option<f32> {
        let heights = self.inland.as_deref();
        let sea = self.sea.filter(|_| !heights.is_some_and(|w| w.dry(x, z)));
        let level = match (sea, heights.and_then(|w| w.surface(x, z))) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }?;
        Some(crate::sea::surface(level, x, z, self.time))
    }

    /// Whether a terrain cell's square holds `x`, `z` and that cell is not
    /// loaded: what stands there, land or sea bed, is not known.
    pub fn cell_unloaded(&self, x: f32, z: f32) -> bool {
        self.known.iter().any(|&(cell, centre)| {
            !self.cells.contains_key(&cell) && crate::world::square_distance(centre, x, z) <= 0.0
        })
    }

    /// The higher of the terrain and the water at `x`, `z`. The 360 asks
    /// for the water from the terrain's height there and refuses it more
    /// than [`crate::sea::RISE`] under that; such water is the lower of the
    /// two in any case, so the higher is the same.
    ///
    /// Invented: `None` while no terrain is loaded at all, or where no
    /// loaded cell gives a height and [`Self::cell_unloaded`] (the sea alone
    /// would put a point over unread land under it), or where there is
    /// neither; and the water alone where there is no cell. The 360 takes a
    /// terrain height of 0 wherever no loaded cell answers (0x82194E20).
    pub fn height(&self, x: f32, z: f32) -> Option<f32> {
        if self.cells.is_empty() {
            return None;
        }
        let terrain = self.terrain_height(x, z);
        if terrain.is_none() && self.cell_unloaded(x, z) {
            return None;
        }
        match (terrain, self.water_height(x, z)) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }
}

impl Physics {
    /// Tells every terrain cell there is, by cell and centre, so a snapshot
    /// knows one that is not loaded from open sea
    /// ([`GroundSnapshot::cell_unloaded`]).
    pub fn set_terrain_cells(&mut self, cells: impl IntoIterator<Item = (u32, Vec3)>) {
        self.known_cells = Arc::new(cells.into_iter().collect());
    }

    /// The terrain and water as they are now ([`GroundSnapshot`]).
    pub fn ground_snapshot(&self) -> GroundSnapshot {
        GroundSnapshot {
            cells: self.cells.clone(),
            known: self.known_cells.clone(),
            sea: self.water,
            inland: self.inland.clone(),
            time: self.time,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{CollisionShape, StaticKey};
    use m2_math::glam::Quat;

    #[test]
    fn the_snapshot_reads_the_cells_as_the_physics_does() {
        let mut p = Physics::new();
        let cell = CollisionShape::cuboid(Vec3::new(50.0, 5.0, 50.0));
        p.add_static(
            StaticKey::Cell(1),
            &cell,
            Vec3::new(100.0, 20.0, 0.0),
            Quat::IDENTITY,
        );
        // A building over it is not terrain.
        p.add_static(
            StaticKey::Member(1, 1),
            &cell,
            Vec3::new(100.0, 60.0, 0.0),
            Quat::IDENTITY,
        );
        p.step(1.0 / 30.0);
        let before = p.ground_snapshot();
        let near = |a: Option<f32>, b: f32| a.is_some_and(|a| (a - b).abs() < 1e-3);
        assert!(near(before.terrain_height(100.0, 0.0), 25.0));
        assert!(near(p.terrain_height(100.0, 0.0), 25.0));
        assert_eq!(before.terrain_height(200.0, 0.0), None);
        p.remove_static(StaticKey::Cell(1));
        // Taken before, it holds; taken after, the cell is gone.
        assert!(near(before.terrain_height(100.0, 0.0), 25.0));
        assert_eq!(p.ground_snapshot().terrain_height(100.0, 0.0), None);
        assert_eq!(p.ground_snapshot().height(100.0, 0.0), None);
    }

    #[test]
    fn an_unloaded_cell_is_not_open_sea() {
        let mut p = Physics::new();
        p.set_water(-36.0);
        // Two cells beside each other, the first loaded.
        p.set_terrain_cells([(1, Vec3::ZERO), (2, Vec3::new(400.0, 0.0, 0.0))]);
        let shape = CollisionShape::cuboid(Vec3::new(200.0, 5.0, 200.0));
        p.add_static(StaticKey::Cell(1), &shape, Vec3::ZERO, Quat::IDENTITY);
        let g = p.ground_snapshot();
        assert!(!g.cell_unloaded(0.0, 0.0));
        assert!(g.cell_unloaded(400.0, 0.0));
        assert_eq!(g.height(400.0, 0.0), None);
        // On the shared edge the loaded cell's ground is read.
        assert!(g.height(200.0, 0.0).is_some_and(|y| (y - 5.0).abs() < 1e-3));
        // Past the last cell there is only the sea.
        assert!(!g.cell_unloaded(900.0, 0.0));
        assert_eq!(g.height(900.0, 0.0), g.water_height(900.0, 0.0));
        // Dropped again, the first is unknown too.
        p.remove_static(StaticKey::Cell(1));
        assert!(p.ground_snapshot().cell_unloaded(0.0, 0.0));
    }

    // As `Physics::sea_at` has it: water heights with no water at a point
    // mean no sea there either, so low ground keeps its own height.
    #[test]
    fn where_the_water_heights_are_dry_there_is_no_sea() {
        const DRY: f32 = m2_assets::water::NO_WATER;
        let mut p = Physics::new();
        p.set_water(-36.0);
        let floor = CollisionShape::cuboid(Vec3::new(100.0, 1.0, 100.0));
        let at = Vec3::new(0.0, -46.0, 0.0);
        p.add_static(StaticKey::Cell(1), &floor, at, Quat::IDENTITY);
        // With no heights the sea is over it.
        let sea = crate::sea::surface(-36.0, 0.0, 0.0, 0.0);
        assert_eq!(p.ground_snapshot().height(0.0, 0.0), Some(sea));
        // Points at x -48, -16, 16, 48: sea, dry, dry, dry.
        p.set_inland(Arc::new(m2_assets::water::WaterHeights {
            columns: 4,
            rows: 2,
            cell: 32.0,
            origin: [-48.0, -16.0],
            heights: vec![-36.0, DRY, DRY, DRY, -36.0, DRY, DRY, DRY],
            wet: Vec::new(),
        }));
        let g = p.ground_snapshot();
        assert_eq!(g.water_height(0.0, 0.0), None);
        assert!(g.height(0.0, 0.0).is_some_and(|y| (y + 45.0).abs() < 1e-3));
        // The cell the sea's points bound keeps its water.
        assert!(g.water_height(-40.0, 0.0).is_some());
    }
}
