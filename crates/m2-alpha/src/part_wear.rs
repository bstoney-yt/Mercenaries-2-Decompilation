//! A building worn down part by part: which of its parts a hit or a blast
//! damages, and what of it the whole takes ([`crate::destruct`] deals it).
//!
//! From the 360 code:
//!
//! - A round or shell striking an object (0x82296940, through 0x8228D270,
//!   0x8228BFA8 and 0x82287CF8) damages the part it struck, by the damage
//!   table's cell for that part's `ModifierKey`: its node's own, else one
//!   on a node above it, else the object's (0x82398B18). The struck part
//!   is the struck shape's node, or the nearest above it that has a state
//!   machine (0x824276B0; 0x8222D850 marks those nodes), else the model's
//!   root. A node with no name leaves the hit to the object in full
//!   (0x82288868); a blast passes such a shape by.
//! - That node's health takes it (0x82289020, [`m2_engine::node_health`]);
//!   a node the object's table hasn't takes nothing, nor does the object
//!   (0x82187C10 finds no entry). The object then takes the node's
//!   `DamagePassThrough` share, or dies with the last shown node that had
//!   health.
//! - A blast (0x82291640) is as strong everywhere on an object as at the
//!   nearest place of its model's box. Each of its parts with a shape
//!   whose box is within the radius takes that by its own cell, passing
//!   nothing on; the object takes it once, by its own cell, and only if a
//!   part reached passes damage on at all.
//! - A part's state sending damage (`SendDamage`, 0x8222F748) deals that
//!   share of the other part's most health, kind 0, passed on as a round's
//!   (0x8222F7C0); node 0 is the object itself, a share of its own most
//!   health (0x823F7F50): a slice coming down brings its neighbours down.
//!
//! Inferred: a shape's part is told by the place struck (the port's
//! building is one body, [`ModelParts::part_at`]); a shape's box is its
//! box along the model's axes.
//!
//! Invented (the port's own rule): an object whose shapes stand on no part
//! with health is worn whole. On the 360 a hit on a named node its table
//! hasn't does nothing, to the node or the object (0x82289020, 0x82187C10).

use m2_engine::ModelParts;
use m2_engine::destroy_route;
use m2_engine::node_health::{NodeHit, NodeTable};
use m2_math::glam::Vec3;

/// The label a building's template carries (0x82289650 looks it up).
pub const BUILDING: u32 = 0xe612_4e8d;

/// What a hit did to a building's parts, and leaves its whole to take.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Worn {
    /// The nodes that took damage: (node, the damage, what it did).
    pub nodes: Vec<(u32, f32, NodeHit)>,
    /// The damage the whole takes, its cell counted already.
    pub passed: f32,
    /// The whole takes the hit's own damage by its own cell (a blast).
    pub whole: bool,
    /// No shown part has health left: the whole dies.
    pub dies: bool,
}

/// The names a hit on a shape of `part` goes by: its part's node and those
/// above it, or for a shape on no part the model's root.
pub fn names(parts: &ModelParts, part: Option<usize>) -> Vec<u32> {
    match part {
        Some(k) => parts.names_up(k),
        None => parts.node_name(0).into_iter().collect(),
    }
}

/// A building's parts as they stand.
pub struct Standing<'a> {
    pub parts: &'a ModelParts,
    /// Whether part `k` is down (nothing of its own shown).
    pub down: &'a dyn Fn(usize) -> bool,
    /// The damage table's cell a node's names (it and those above it, the
    /// nearest first) take of the hit.
    pub cell: &'a dyn Fn(&[u32]) -> f32,
}

impl Standing<'_> {
    /// Whether any of its shapes stands on a part `table` has health for:
    /// otherwise it is worn whole (the port's own rule, see the module).
    pub fn worn_by_part(parts: &ModelParts, table: &NodeTable) -> bool {
        parts.meshes.iter().any(|m| {
            names(parts, m.0)
                .first()
                .is_some_and(|&n| table.get(n).is_some())
        })
    }

    /// Whether node `n` is a piece of the model still shown: one on no
    /// part always is.
    fn shown(&self, n: u32) -> bool {
        self.parts.has_node(n)
            && self
                .parts
                .part_named(n)
                .is_none_or(|k| self.parts.stands(k, self.down))
    }

    /// `node` takes `damage` of kind `kind` (`spared`: a blast's).
    fn take(
        &self,
        table: &mut NodeTable,
        node: u32,
        damage: f32,
        (kind, spared): (u32, bool),
        worn: &mut Worn,
    ) -> f32 {
        let Some(hit) = table.damage(node, damage, kind, spared, true) else {
            return 0.0;
        };
        worn.dies |= !table.any_left(|n| self.shown(n));
        worn.nodes.push((node, damage, hit));
        hit.pass_through
    }

    /// A round or shell of `damage` and damage key `key` striking at `at`
    /// (model space). `None` if the model has no shapes to tell by.
    pub fn struck(&self, table: &mut NodeTable, at: Vec3, damage: f32, key: u32) -> Option<Worn> {
        let part = self.parts.part_at(at, self.down)?;
        let mut worn = Worn::default();
        let names = names(self.parts, part);
        let damage = damage * (self.cell)(&names);
        if damage > 0.0 {
            worn.passed = match names.first() {
                Some(&node) if node != 0 => {
                    let how = (1, destroy_route::blast_burns(key));
                    self.take(table, node, damage, how, &mut worn)
                }
                _ => damage,
            };
        }
        Some(worn)
    }

    /// A blast at `at` (model space) reaching `radius` metres, doing
    /// `damage` to this building.
    pub fn blasted(
        &self,
        table: &mut NodeTable,
        (at, radius): (Vec3, f32),
        damage: f32,
        key: u32,
    ) -> Worn {
        let mut worn = Worn::default();
        for part in (0..self.parts.count()).map(Some).chain([None]) {
            let near = self
                .parts
                .shapes_box(part)
                .is_some_and(|(lo, hi)| at.distance(at.clamp(lo, hi)) <= radius);
            if !near || part.is_some_and(|k| !self.parts.stands(k, self.down)) {
                continue;
            }
            let names = names(self.parts, part);
            let Some((&node, passes)) = names
                .first()
                .and_then(|n| Some((n, table.get(*n)?.pass_share() > 0.0)))
            else {
                continue;
            };
            worn.whole |= passes;
            let damage = damage * (self.cell)(&names);
            if damage > 0.0 {
                let how = (1, destroy_route::blast_burns(key));
                self.take(table, node, damage, how, &mut worn);
            }
        }
        worn
    }

    /// `node` takes `share` of its most health from another part's state;
    /// node 0, the whole of its own, `most`.
    pub fn sent(&self, table: &mut NodeTable, node: u32, share: f32, most: f32) -> Worn {
        let mut worn = Worn::default();
        if node == 0 {
            worn.passed = share * most;
        } else if let Some(damage) = table.send_damage(node, share) {
            worn.passed = self.take(table, node, damage, (0, false), &mut worn);
        }
        worn
    }
}

#[cfg(test)]
mod tests {
    use m2_assets::model::DESTROY_MSG;
    use m2_engine::model::PartMesh;
    use m2_engine::node_health::NodeRecord;

    use super::*;

    const LEFT: u32 = 0x11;
    const RIGHT: u32 = 0x12;
    const SIGN: u32 = 0x13;
    const PLINTH: u32 = 0x14;
    const SHELL: u32 = 0x5e11;

    /// A front 20 m wide: a left and a right slice of 600 health passing
    /// all on, a sign of 50 passing nothing on, and a plinth the table
    /// hasn't.
    fn front() -> (ModelParts, NodeTable) {
        let boxes = [
            (Vec3::new(-10.0, 1.0, 0.0), Vec3::new(0.0, 20.0, 0.0)),
            (Vec3::new(0.0, 1.0, 0.0), Vec3::new(10.0, 20.0, 0.0)),
            (Vec3::new(-6.0, 4.0, -0.5), Vec3::new(-4.0, 6.0, -0.5)),
            (Vec3::new(-10.0, 0.0, 0.0), Vec3::new(10.0, 1.0, 0.0)),
        ];
        let meshes = boxes.iter().enumerate().map(|(k, &(lo, hi))| -> PartMesh {
            let corner = |x: f32, y: f32| Vec3::new(x, y, lo.z);
            let v = vec![
                lo,
                corner(hi.x, lo.y),
                corner(hi.x, hi.y),
                corner(lo.x, hi.y),
            ];
            (Some(k), v, vec![[0, 1, 2], [0, 2, 3]], true)
        });
        let parts = ModelParts::by_hand(&[LEFT, RIGHT, SIGN, PLINTH], &boxes, meshes.collect());
        let rec = |node, health, pass_through| NodeRecord {
            node,
            health,
            pass_through,
            threshold: 0.0,
        };
        let table = NodeTable::new(&[
            rec(LEFT, 600.0, 1.0),
            rec(RIGHT, 600.0, 1.0),
            rec(SIGN, 50.0, 0.0),
        ]);
        (parts, table)
    }

    /// A slice takes 0.4 of a shell and nothing of an explosion; the sign
    /// all of a shell and half an explosion.
    fn cell(key: u32) -> impl Fn(&[u32]) -> f32 {
        move |names| match (names[0] == SIGN, key == destroy_route::EXPLOSION) {
            (true, true) => 0.5,
            (true, false) => 1.0,
            (false, true) => 0.0,
            (false, false) => 0.4,
        }
    }

    #[test]
    fn a_shell_wears_the_slice_it_strikes_until_it_falls() {
        let (parts, mut table) = front();
        let cell = cell(SHELL);
        let b = Standing {
            parts: &parts,
            down: &|_| false,
            cell: &cell,
        };
        let at = Vec3::new(5.0, 10.0, 0.0);
        let mut passed = 0.0;
        for n in 1..=15 {
            let worn = b.struck(&mut table, at, 100.0, SHELL).unwrap();
            let [(RIGHT, 40.0, hit)] = worn.nodes[..] else {
                panic!("{worn:?}")
            };
            assert_eq!(hit.message, (n == 15).then_some(DESTROY_MSG), "shell {n}");
            assert!(!worn.dies && !worn.whole);
            passed += worn.passed;
        }
        assert_eq!((table.health(LEFT), table.health(RIGHT)), (600.0, 0.0));
        // The whole took it all too (a share of 1 reads as 1.02).
        assert!((passed - 612.0).abs() < 0.1, "{passed}");
        // A part with no health of its own takes nothing, nor the whole.
        let worn = b.struck(&mut table, Vec3::new(5.0, 0.5, 0.0), 100.0, SHELL);
        assert_eq!(worn, Some(Worn::default()));
    }

    #[test]
    fn a_shells_blast_breaks_only_the_small_part_near_it() {
        let (parts, mut table) = front();
        let cell = cell(destroy_route::EXPLOSION);
        let b = Standing {
            parts: &parts,
            down: &|_| false,
            cell: &cell,
        };
        let key = destroy_route::EXPLOSION;
        // Out of the sign's reach: the slices take nothing of it.
        let far = b.blasted(&mut table, (Vec3::new(9.0, 10.0, 0.0), 5.0), 200.0, key);
        assert!(far.nodes.is_empty() && far.whole);
        let near = b.blasted(&mut table, (Vec3::new(-2.0, 5.0, 0.0), 5.0), 200.0, key);
        let [(SIGN, 100.0, hit)] = near.nodes[..] else {
            panic!("{near:?}")
        };
        assert_eq!(hit.message, Some(destroy_route::FIRE_DESTROY_MSG));
        assert_eq!(near.passed, 0.0);
        assert_eq!((table.health(LEFT), table.health(SIGN)), (600.0, 0.0));
        // Reaching only a part that passes nothing on, the whole is spared.
        let only = b.blasted(&mut table, (Vec3::new(-5.0, 5.0, -1.4), 1.0), 200.0, key);
        assert!(!only.whole);
    }

    #[test]
    fn a_fallen_slice_brings_its_neighbour_and_the_whole_down() {
        let (parts, mut table) = front();
        let cell = cell(SHELL);
        let b = Standing {
            parts: &parts,
            down: &|_| false,
            cell: &cell,
        };
        for _ in 0..15 {
            b.struck(&mut table, Vec3::new(5.0, 10.0, 0.0), 100.0, SHELL);
        }
        let worn = b.sent(&mut table, LEFT, 1.0, 1000.0);
        assert_eq!(worn.nodes[0].2.message, Some(DESTROY_MSG));
        assert!((worn.passed - 612.0).abs() < 0.1);
        assert!(!worn.dies, "the sign still has health");
        assert!(b.sent(&mut table, SIGN, 1.0, 1000.0).dies);
        // None left: a second one does nothing.
        assert_eq!(
            b.sent(&mut table, LEFT, 1.0, 1000.0).nodes[0].2.message,
            None
        );
    }

    /// The front standing on a wall of its own, on no part, under a root
    /// named `root`.
    fn front_on_a_wall(root: u32) -> ModelParts {
        let (mut parts, _) = front();
        let v = [(-10.0, -9.0), (10.0, -9.0), (10.0, -5.0), (-10.0, -5.0)];
        let v = v.map(|(x, y)| Vec3::new(x, y, 0.0)).to_vec();
        parts
            .meshes
            .push((None, v, vec![[0, 1, 2], [0, 2, 3]], true));
        parts.rooted(root)
    }

    #[test]
    fn a_shape_on_no_part_is_the_roots() {
        const ROOT: u32 = 0x7;
        let wall = Vec3::new(0.0, -7.0, 0.0);
        let cell = cell(SHELL);
        let (_, mut table) = front();
        let hit = |parts: &ModelParts, table: &mut NodeTable| {
            let b = Standing {
                parts,
                down: &|_| false,
                cell: &cell,
            };
            let struck = b.struck(table, wall, 100.0, SHELL).unwrap();
            (struck, b.blasted(table, (wall, 1.0), 100.0, SHELL))
        };
        // A root without health of its own: nothing, nor for the whole.
        let nothing = (Worn::default(), Worn::default());
        assert_eq!(hit(&front_on_a_wall(ROOT), &mut table), nothing);
        // One with no name: the whole takes a round, a blast passes it by.
        let (struck, blasted) = hit(&front_on_a_wall(0), &mut table);
        assert_eq!((struck.passed, struck.nodes.len()), (40.0, 0));
        assert_eq!(blasted, Worn::default());
        // One with health takes both.
        let mut table = NodeTable::new(&[NodeRecord {
            health: 90.0,
            pass_through: 1.0,
            ..NodeRecord::new(ROOT)
        }]);
        let parts = front_on_a_wall(ROOT);
        assert!(Standing::worn_by_part(&parts, &table));
        let (struck, blasted) = hit(&parts, &mut table);
        assert!((struck.passed - 40.8).abs() < 0.01);
        assert!(blasted.whole);
        assert_eq!(table.health(ROOT), 10.0);
    }

    #[test]
    fn damage_sent_to_node_0_is_the_wholes_own() {
        let (parts, mut table) = front();
        let cell = cell(SHELL);
        let b = Standing {
            parts: &parts,
            down: &|_| false,
            cell: &cell,
        };
        let worn = b.sent(&mut table, 0, 0.25, 2000.0);
        assert_eq!((worn.passed, worn.nodes.len()), (500.0, 0));
    }

    #[test]
    fn a_part_gone_from_view_keeps_nothing_alive() {
        let (parts, mut table) = front();
        let cell = cell(SHELL);
        // The sign is down with 50 health left, the left slice too.
        let b = Standing {
            parts: &parts,
            down: &|k| k == 2 || k == 0,
            cell: &cell,
        };
        assert!(b.sent(&mut table, RIGHT, 1.0, 1000.0).dies);
    }

    #[test]
    fn health_on_a_node_the_model_lacks_keeps_nothing_alive() {
        let (parts, _) = front();
        let rec = |node| NodeRecord {
            health: 10.0,
            ..NodeRecord::new(node)
        };
        let cell = cell(SHELL);
        let b = Standing {
            parts: &parts,
            down: &|_| false,
            cell: &cell,
        };
        let mut table = NodeTable::new(&[rec(LEFT), rec(0x999)]);
        assert!(b.sent(&mut table, LEFT, 1.0, 1000.0).dies);
        let mut table = NodeTable::new(&[rec(LEFT), rec(RIGHT)]);
        assert!(!b.sent(&mut table, LEFT, 1.0, 1000.0).dies);
    }

    #[test]
    fn a_model_with_no_health_on_its_shapes_is_worn_whole() {
        let (parts, table) = front();
        assert!(Standing::worn_by_part(&parts, &table));
        assert!(!Standing::worn_by_part(&parts, &NodeTable::default()));
    }
}
