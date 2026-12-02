//! Dynamic roads: the bridge and elevated-freeway pieces whose roads the
//! 360's road manager builds when they come in and closes when they go.
//!
//! # Provenance
//!
//! From the 360 code:
//! - **Which pieces.** A `PopulationDynamicRoad` record (12 bytes: a
//!   `DynamicRoadTypeEnum`, Overpass, Wall, Road, then two words the
//!   reader at 0x823F3050 takes as entity references) whose first word is
//!   2 ([`ROAD`]) makes its object a dynamic road (`RoadMgr_OnRoadAdded`
//!   0x82267530, run for the objects queued at 0x82DBED80 by
//!   `RoadMgr_AddPending` 0x82267738 each road-manager update, 0x822639A0).
//!   An object with a `Road` record of its own only joins the active list;
//!   the others get their road built from their own `RoadIntersection`
//!   record (its six road slots, and per slot an end point, +0x1C + 12 i,
//!   that counts when the word at +0x64 + 4 i is not 0: an *arm*) and
//!   their `IntersectionToIntersection` record (the neighbouring pieces).
//!   A record of the template stands in for one the object lacks
//!   (`CompStore_Find`'s fall-back, see `docs/fidelity/components.md`).
//! - **Its two ends** ([`build`]): with both neighbours (0x82268FF8), one
//!   (0x82269420) or none (0x82269718). With a neighbour, the piece's model
//!   is searched for the road nodes at 0x820BB2F8 ([`PATH_NODES`], in
//!   order, stopping at the first one missing; 0x82268078); with two or
//!   more, the arms nearest the path's first and last node are the ends
//!   (0x822688C0, nearest by squared distance under 1e8) and every road in
//!   a slot other than those two ends' is closed there and then
//!   (0x82268DB0, [`Built::closed`]). Without such a path, both neighbours
//!   take the first two arms; one neighbour takes the end whose slot holds
//!   the first road and the first other arm. With no neighbour the first
//!   two roads in the slots are the ends, on the first two arms. Slot
//!   *ranks* (an arm's place among the arms) pick an end's road
//!   (0x82268C28): that slot's road, or, when it is empty, the neighbour.
//! - **Its junctions** (0x82268C28): each end gets a new junction entity
//!   joining the piece to the end's road (`RoadMgr_MakeJunction`
//!   0x82267CB8, whose `RoadIntersection` holds the road, then the piece)
//!   or to the neighbour (0x82267EF0: the neighbour's, the piece's, unless
//!   the neighbour's road already shares one with the piece). The road
//!   that ended at the piece now ends at the new junction (0x82268838).
//! - **When it goes** (`RoadMgr_OnObjectGone` 0x82263058): the object
//!   events (queue 0x831B21C0, posted when an object dies: a vehicle's
//!   death 0x82289F40, lethal damage swapping in its wreck model
//!   0x8222DF18, a kill for an object without health 0x824AF290 and
//!   0x824B2F10) close, for a type-2 piece with a road, its lanes
//!   (`Road_CloseLanes` 0x82267B38: all four lane kinds 3), take it off the
//!   active list, and close every road of both its end junctions
//!   (`Junction_CloseArms` 0x82267BD0): the piece and the road or
//!   neighbour each end joins ([`Piece::closes`]).
//!
//! From samples (vz.wad): 17 templates are type 2 (bridges and elevated
//! freeway pieces: `_maracaibo_bridge_segmenta`, `_cumana_bridge_end`,
//! `_global_freewayelevatedlong`...), none is Overpass or Wall; their
//! referenced words are 0. 133 pieces are placed from them.
//!
//! Inferred:
//! - Which neighbour joins which end when both are there: the 360 weighs
//!   them by a measure of the neighbour's junction against the ends
//!   (0x8223F618) not yet read; here the neighbour placed nearer the end.
//! - Road node places are taken in model space (the node lookup
//!   0x8241E478 asks the piece's model; the arms are in the piece's space).
//! - The 360 moves the path's end points 4 m inward (0x82268078) before
//!   matching arms; here the nodes are matched as they are. In the shipped
//!   pieces each end arm sits on an end node, and no other arm is within
//!   4 m of one, so the match is the same.
//!
//! Not ported: the road the 360 builds along the piece (its lanes and its
//! box, 0x82268620, from the path), and the Overpass branch of the
//! removal (no shipped piece is one).

use std::collections::HashMap;
use std::io::{Read, Seek};

use m2_assets::Layer;
use m2_math::glam::{Quat, Vec3};

use crate::assets::AssetSource;

/// `DynamicRoadTypeEnum`'s Road: the only kind that builds or closes a
/// road (0x82267530, 0x82263058).
pub const ROAD: u32 = 2;

/// The road nodes a piece's model may hold, in path order: the first row
/// of the table at 0x820BB2F8 (13 name hashes; 0x82268078 asks row 0).
pub const PATH_NODES: [u32; 13] = [
    0xa876_daca,
    0x4a7e_9595,
    0x207c_14e0,
    0x226f_4c13,
    0x406d_3cb6,
    0xc274_c521,
    0x4871_c67c,
    0xca65_c72f,
    0xa863_5312,
    0x2a6a_db7d,
    0xc067_f608,
    0x425b_f6bb,
    0x2059_829e,
];

/// The squared distance an arm must be nearer than to be a path's end
/// (`*0x820F8D64` = 1e8).
const NEAREST: f32 = 1.0e8;

/// `RoadIntersection`'s end points: slot `i`'s at +0x1C + 12 i.
const ARM_POINTS: usize = 0x1c;
/// Whether slot `i` is an arm: the word at +0x64 + 4 i.
const ARM_FLAGS: usize = 0x64;

/// A piece's `RoadIntersection`: its road slots and, per slot, its end
/// point when the slot is an arm.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Intersection {
    pub slots: [u32; 6],
    pub arms: [Option<Vec3>; 6],
}

impl Intersection {
    /// Reads a `RoadIntersection` record (0x7C bytes).
    pub fn parse(rec: &[u8]) -> Option<Self> {
        let word = |o: usize| {
            rec.get(o..o + 4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        let float = |o: usize| word(o).map(f32::from_bits);
        let mut out = Self::default();
        for i in 0..6 {
            out.slots[i] = word(i * 4)?;
            if word(ARM_FLAGS + i * 4)? != 0 {
                let o = ARM_POINTS + i * 12;
                out.arms[i] = Some(Vec3::new(float(o)?, float(o + 4)?, float(o + 8)?));
            }
        }
        Some(out)
    }

    /// The arm slots, in order.
    fn armed(&self) -> Vec<usize> {
        (0..6).filter(|&i| self.arms[i].is_some()).collect()
    }

    /// Slot `slot`'s rank among the arms (0x82268FF8: the count of arms up
    /// to and including it, less one).
    fn rank(&self, slot: usize) -> usize {
        self.armed()
            .iter()
            .take_while(|&&a| a <= slot)
            .count()
            .max(1)
            - 1
    }
}

/// A dynamic-road template: its type and, for type 2, its own
/// `RoadIntersection` and the road path its model's nodes lay.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Template {
    pub kind: u32,
    pub intersection: Option<Intersection>,
    pub path: Vec<Vec3>,
}

/// The template database's dynamic-road templates, by id. `nodes` gives a
/// model's nodes (name hash, place in model space) for its `ModelName`.
pub fn read(
    db: &Layer<'_>,
    mut nodes: impl FnMut(u32) -> Option<Vec<(u32, Vec3)>>,
) -> HashMap<u32, Template> {
    let Some(c) = db.component("PopulationDynamicRoad") else {
        return HashMap::new();
    };
    let intersections: HashMap<u32, Intersection> = db
        .component("RoadIntersection")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(id, rec)| Some((id, Intersection::parse(rec)?)))
        .collect();
    let models = db.hashes("ModelName");
    c.records()
        .unwrap_or_default()
        .into_iter()
        .map(|(id, rec)| {
            let kind = rec
                .get(0..4)
                .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            let path = models
                .get(&id)
                .and_then(|&m| nodes(m))
                .map(|n| path(&n))
                .unwrap_or_default();
            (
                id,
                Template {
                    kind,
                    intersection: intersections.get(&id).cloned(),
                    path,
                },
            )
        })
        .collect()
}

/// Model `model`'s nodes: name hash and place in model space.
pub fn model_nodes<R: Read + Seek>(
    source: &mut AssetSource<R>,
    model: u32,
) -> Option<Vec<(u32, Vec3)>> {
    let data = source.model(model).ok()?;
    let m = data.parse().ok()?;
    Some(
        (0..m.nodes.len())
            .filter_map(|i| {
                let at = m.node_to_model(u16::try_from(i).ok()?)?.w_axis.truncate();
                Some((m.nodes[i].name_hash, at))
            })
            .collect(),
    )
}

/// The road path of a model with `nodes`: [`PATH_NODES`] in order up to the
/// first one it lacks; none under two (0x82268078).
pub fn path(nodes: &[(u32, Vec3)]) -> Vec<Vec3> {
    let out: Vec<Vec3> = PATH_NODES
        .iter()
        .map_while(|h| nodes.iter().find(|(n, _)| n == h).map(|(_, at)| *at))
        .collect();
    if out.len() < 2 { Vec::new() } else { out }
}

/// The arm slots nearest a path's first and last point (0x822688C0).
fn path_ends(ri: &Intersection, path: &[Vec3]) -> Option<(usize, usize)> {
    let (first, last) = (*path.first()?, *path.last()?);
    let nearest = |p: Vec3| {
        let mut best = (None, NEAREST);
        for (i, a) in ri.arms.iter().enumerate() {
            if let Some(a) = a {
                let d = a.distance_squared(p);
                if d < best.1 {
                    best = (Some(i), d);
                }
            }
        }
        best.0
    };
    Some((nearest(first)?, nearest(last)?))
}

/// What a piece's road joins at its two ends, and the roads its slots hold
/// that the build closes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Built {
    /// Per end: the road there, or the neighbouring piece (0 for none).
    pub ends: [u32; 2],
    /// Slot roads closed when the road was built (0x82268DB0).
    pub closed: Vec<u32>,
}

/// Builds a piece's road ends as `RoadMgr_OnRoadAdded` does: from its
/// `RoadIntersection`, its neighbours (`IntersectionToIntersection`, as
/// stored) and its model's road path. `nearer(n, end)` says whether
/// neighbour `n` is the nearer to the end at slot `end` (Inferred, see
/// the module notes). `None` when no road is built.
pub fn build(
    ri: &Intersection,
    neighbours: Option<[u32; 2]>,
    path: &[Vec3],
    nearer: impl Fn(u32, usize) -> bool,
) -> Option<Built> {
    let armed = ri.armed();
    let slot_road = |rank: usize| ri.slots.get(rank).copied().unwrap_or(0);
    // The ends from the path, with the roads the build closes.
    let from_path = || -> Option<(usize, usize, Vec<u32>)> {
        let (s, e) = path_ends(ri, path)?;
        let (rs, re) = (ri.rank(s), ri.rank(e));
        let closed = (0..6)
            .filter(|&i| i != rs && i != re && ri.slots[i] != 0)
            .map(|i| ri.slots[i])
            .collect();
        Some((s, e, closed))
    };
    match neighbours {
        Some([a, b]) if a != 0 && b != 0 => {
            // 0x82268FF8: the path's ends, or the first two arms.
            let (s, e, closed) = match from_path() {
                Some(p) => p,
                None if armed.len() >= 2 => (armed[0], armed[1], Vec::new()),
                None => return None,
            };
            let (rs, re) = (ri.rank(s), ri.rank(e));
            let (ns, ne) = if nearer(a, s) { (a, b) } else { (b, a) };
            let pick = |rank: usize, n: u32| match slot_road(rank) {
                0 => n,
                r => r,
            };
            Some(Built {
                ends: [pick(rs, ns), pick(re, ne)],
                closed,
            })
        }
        Some([a, b]) if a != 0 || b != 0 => {
            // 0x82269420: one neighbour.
            let n = if a != 0 { a } else { b };
            let pick = |rank: usize| match slot_road(rank) {
                0 => n,
                r => r,
            };
            if !path.is_empty() {
                let (s, e, closed) = from_path()?;
                return Some(Built {
                    ends: [pick(ri.rank(s)), pick(ri.rank(e))],
                    closed,
                });
            }
            // The first slot with a road; the arm of that rank; the first
            // other arm.
            let k = ri.slots.iter().position(|&r| r != 0)?;
            let at = armed.get(k).copied().unwrap_or(5);
            let other = armed.iter().copied().find(|&s| s != at)?;
            Some(Built {
                ends: [slot_road(k), pick(ri.rank(other))],
                closed: Vec::new(),
            })
        }
        _ => {
            // 0x82269718: the first two roads in the slots, on the first
            // two arms.
            if armed.len() < 2 {
                return None;
            }
            let mut roads = ri.slots.iter().copied().filter(|&r| r != 0);
            Some(Built {
                ends: [roads.next()?, roads.next()?],
                closed: Vec::new(),
            })
        }
    }
}

/// A placed dynamic road with its road built.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub entity: u32,
    pub at: Vec3,
    pub built: Built,
}

impl Piece {
    /// What its going closes (0x82263058): its own road and, through its
    /// two end junctions, the road or neighbour each end joins.
    pub fn closes(&self) -> Vec<u32> {
        std::iter::once(self.entity)
            .chain(self.built.ends.iter().copied().filter(|&r| r != 0))
            .collect()
    }
}

/// The type-2 dynamic roads `layer` places (of `templates`), each with its
/// road built.
pub fn placed(layer: &Layer<'_>, templates: &HashMap<u32, Template>) -> Vec<Piece> {
    let own_ri: HashMap<u32, Intersection> = layer
        .component("RoadIntersection")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(e, rec)| Some((e, Intersection::parse(rec)?)))
        .collect();
    let links: HashMap<u32, [u32; 2]> = layer
        .component("IntersectionToIntersection")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(e, rec)| {
            let w = |o: usize| {
                rec.get(o..o + 4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            };
            Some((e, [w(0)?, w(4)?]))
        })
        .collect();
    let placements = layer.placements();
    let mut out = Vec::new();
    for (&entity, p) in &placements {
        let Some(t) = templates.get(&p.parent) else {
            continue;
        };
        if t.kind != ROAD {
            continue;
        }
        let Some(ri) = own_ri.get(&entity).or(t.intersection.as_ref()) else {
            continue;
        };
        let at = Vec3::from(p.position);
        let q = Quat::from_array(p.rotation);
        let q = if q.is_finite() && q.length() > 0.5 {
            q.normalize()
        } else {
            Quat::IDENTITY
        };
        let nearer = |n: u32, slot: usize| {
            let end = at + q * ri.arms[slot].unwrap_or(Vec3::ZERO);
            let other = links
                .get(&entity)
                .and_then(|l| l.iter().copied().find(|&o| o != n));
            let d = |e: u32| {
                placements
                    .get(&e)
                    .map_or(f32::INFINITY, |p| Vec3::from(p.position).distance(end))
            };
            other.is_none_or(|o| d(n) <= d(o))
        };
        if let Some(built) = build(ri, links.get(&entity).copied(), &t.path, nearer) {
            out.push(Piece { entity, at, built });
        }
    }
    out.sort_by_key(|p| p.entity);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An intersection with roads in `slots` and arms at `arms`.
    fn ri(slots: [u32; 6], arms: &[(usize, Vec3)]) -> Intersection {
        let mut out = Intersection {
            slots,
            ..Default::default()
        };
        for &(i, a) in arms {
            out.arms[i] = Some(a);
        }
        out
    }

    fn le(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }

    #[test]
    fn parses_slots_and_arms() {
        // `_global_freewayelevatedlong`'s record: arms at slots 0 and 1.
        let mut w = [0u32; 31];
        w[6] = 0xe921_9c8a;
        w[8] = 7f32.to_bits();
        w[9] = 32f32.to_bits();
        w[11] = 7f32.to_bits();
        w[12] = (-32f32).to_bits();
        w[25] = 0x3083_3e3b;
        w[26] = 0x1685_53e4;
        w[1] = 0x0012_1e91;
        let r = Intersection::parse(&le(&w)).unwrap();
        assert_eq!(r.slots, [0, 0x0012_1e91, 0, 0, 0, 0]);
        assert_eq!(r.arms[0], Some(Vec3::new(0.0, 7.0, 32.0)));
        assert_eq!(r.arms[1], Some(Vec3::new(0.0, 7.0, -32.0)));
        assert!(r.arms[2..].iter().all(Option::is_none));
        assert!(Intersection::parse(&le(&w[..20])).is_none());
    }

    #[test]
    fn path_stops_at_the_first_missing_node() {
        let n = |h: u32, z: f32| (h, Vec3::new(0.0, 0.0, z));
        let nodes = [
            n(PATH_NODES[1], 1.0),
            n(PATH_NODES[0], 0.0),
            n(PATH_NODES[3], 3.0),
        ];
        assert_eq!(path(&nodes), vec![Vec3::ZERO, Vec3::Z]);
        assert!(path(&[n(PATH_NODES[0], 0.0)]).is_empty());
        assert!(path(&[n(PATH_NODES[1], 0.0), n(PATH_NODES[2], 1.0)]).is_empty());
    }

    #[test]
    fn no_neighbours_takes_the_first_two_roads() {
        // A `_maracaibo_freewaytrenchbridge01_overpass_autobridge`: arms at
        // slots 0 and 2, roads in slots 0 and 1 (0x82269718).
        let r = ri(
            [11, 12, 0, 0, 0, 0],
            &[
                (0, Vec3::new(0.0, 8.2, -20.0)),
                (2, Vec3::new(0.0, 8.2, 20.0)),
            ],
        );
        let b = build(&r, None, &[], |_, _| true).unwrap();
        assert_eq!(b.ends, [11, 12]);
        assert!(b.closed.is_empty());
        // `IntersectionToIntersection` of zeros is the same branch.
        assert_eq!(build(&r, Some([0, 0]), &[], |_, _| true), Some(b));
        // One road, or one arm: no road.
        let one = ri([11, 0, 0, 0, 0, 0], &[(0, Vec3::ZERO), (2, Vec3::Z)]);
        assert_eq!(build(&one, None, &[], |_, _| true), None);
        let arm = ri([11, 12, 0, 0, 0, 0], &[(0, Vec3::ZERO)]);
        assert_eq!(build(&arm, None, &[], |_, _| true), None);
    }

    #[test]
    fn one_neighbour_without_a_path() {
        // A `_cumana_bridge_end`: arms at slots 0 and 2, its road in slot 0,
        // a neighbour (0x82269420): that road, then the neighbour.
        let r = ri([21, 0, 0, 0, 0, 0], &[(0, Vec3::X), (2, -Vec3::X)]);
        let b = build(&r, Some([0, 99]), &[], |_, _| true).unwrap();
        assert_eq!(b.ends, [21, 99]);
        // Its road in slot 1 (rank 1): the arm of rank 1, then the first
        // other (rank 0), whose slot 0 is empty.
        let r = ri([0, 22, 0, 0, 0, 0], &[(0, Vec3::X), (2, -Vec3::X)]);
        assert_eq!(
            build(&r, Some([99, 0]), &[], |_, _| true).unwrap().ends,
            [22, 99]
        );
        // No road in any slot: no road.
        let r = ri([0; 6], &[(0, Vec3::X), (2, -Vec3::X)]);
        assert_eq!(build(&r, Some([99, 0]), &[], |_, _| true), None);
    }

    #[test]
    fn both_neighbours_without_a_path() {
        // A `_cumana_bridge_midA` in a chain: no roads, two arms; each end
        // joins a neighbour, the nearer one at each.
        let r = ri([0; 6], &[(0, Vec3::Z), (2, -Vec3::Z)]);
        let b = build(&r, Some([7, 8]), &[], |n, slot| (n == 8) == (slot == 0)).unwrap();
        assert_eq!(b.ends, [8, 7]);
        // A road in slot 0 takes that end.
        let r = ri([31, 0, 0, 0, 0, 0], &[(0, Vec3::Z), (2, -Vec3::Z)]);
        assert_eq!(
            build(&r, Some([7, 8]), &[], |_, _| true).unwrap().ends,
            [31, 8]
        );
    }

    #[test]
    fn a_path_picks_the_ends_and_closes_the_rest() {
        // A `_global_freewayelevatedonofframp`: four arms, roads in slots
        // 1, 2 and 3; its path runs from (0, 7, 96) to (0, 7, -96), the
        // arms at slots 0 and 2 (ranks 0 and 2).
        let r = ri(
            [0, 41, 42, 43, 0, 0],
            &[
                (0, Vec3::new(0.0, 7.0, 96.0)),
                (1, Vec3::new(-31.0, -11.0, 96.0)),
                (2, Vec3::new(0.0, 7.0, -96.0)),
                (3, Vec3::new(31.0, -11.0, 96.0)),
            ],
        );
        let path = [Vec3::new(0.0, 7.0, 96.0), Vec3::new(0.0, 7.0, -96.0)];
        let b = build(&r, Some([0, 9]), &path, |_, _| true).unwrap();
        assert_eq!(b.ends, [9, 42]);
        assert_eq!(b.closed, vec![41, 43]);
        // Without the path: its first road (slot 1, rank 1, the arm at
        // slot 1), then the first other arm (slot 0, rank 0: no road).
        let b = build(&r, Some([0, 9]), &[], |_, _| true).unwrap();
        assert_eq!(b.ends, [41, 9]);
        assert!(b.closed.is_empty());
    }

    #[test]
    fn a_piece_closes_itself_and_what_its_ends_join() {
        let p = Piece {
            entity: 5,
            at: Vec3::ZERO,
            built: Built {
                ends: [11, 0],
                closed: vec![],
            },
        };
        assert_eq!(p.closes(), vec![5, 11]);
    }
}
