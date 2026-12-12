//! The GPS route: the way along the island's roads from her to the
//! destination she set on the PDA map, and the trail of points the map
//! movie draws it with.
//!
//! **From the 360 code** ([road-routes.md], [front-end-gui-and-shell.md]):
//! - The road graph (`RoadGraph_Build` 0x8225E9A0): an edge for every road
//!   with an open lane (a `LaneData` strip of kind 0, 0x8225F1B0), joining
//!   the junctions its record names at its ends, with a cost each way; a
//!   node for every junction with at least one such road among its first
//!   four road slots, at the junction's place.
//! - An edge's cost (0x8225E9A0, `RoadGraph_SetEdgeCost` 0x8225F9B8) is a
//!   float of the road's path resource (`bcfe6314`, +0x38) cut to a whole
//!   number. **Inferred from its other reader** (`Mover_FollowRoute`
//!   0x822C1240 divides 1 by it, at least 0.01, to turn a speed into a
//!   fraction of the path a second): it is the path's length, metres.
//! - The search (`RoadRoute_Search` 0x82260A68, `RoadRoute_OpenNode`
//!   0x82260E40, `RoadRoute_ScoreNode` 0x82260D88, heap 0x82260D20): an A*
//!   over the junctions, whole-number costs, the estimate the
//!   `|dx| + |dz|` from a junction to the goal, the open list a binary
//!   heap by cost so far plus estimate. A junction is closed as it leaves
//!   the heap; a neighbour is reached along each of its four road slots
//!   whose cost that way is not closed off; one already open is
//!   re-parented when the new way is cheaper. The search ends when the
//!   goal closes; the closed junction nearest the goal (by the estimate)
//!   is kept, and with no way through the route ends there.
//! - The ends (`RoadRoute_Begin` 0x822607B0, 0x8225F248): the junction
//!   nearest each end, by `|dx| + |dz|` cut to a whole number. A route is
//!   kept while both ends have moved less than 1 m.
//! - The way back (`RoadRoute_TraceBack` 0x82260F70): between each pair of
//!   junctions, the cheapest of the four road slots joining them; the
//!   roads at the two ends are then swapped for the road joining the same
//!   junctions that passes nearest that end (`RoadRoute_PickEndRoad`
//!   0x822612B0, a road's distance its nearest polyline point's,
//!   `Road_NearestPoint` 0x8225FC00).
//! - A road's part of the route (`Road_AppendPoints` 0x8225FE90): its
//!   polyline points from the one nearest where the route comes on to the
//!   one nearest where it goes off, either way along it.
//! - The trail (`GpsTrail_AddPoint` 0x82388798): at most 256 points, a
//!   point added only when it is 30 m or more from the last one added
//!   (the squared distance against 900); when full, the eight oldest go.
//! - The lines (`Gps_SendLines` 0x82388870): the map movie's `removeGPS`,
//!   then a `GPSsystem` per pair of neighbouring points, the newest pair
//!   first and marked as the start, each end moved by (+35, +40) in x and
//!   z.
//!
//! **Inferred:** the order the route's points are laid in from her to the
//! destination (start, the roads from the start junction on, the
//! destination); the 360's `RoadRoute_BuildPoints` (0x82260330) also
//! trims the ends by a test (0x8243E500) and a road search (0x8225F338)
//! that are not traced. The heap's pop is taken to be the usual one (the
//! last entry to the root, sifted down).
//!
//! [road-routes.md]: ../../../docs/fidelity/road-routes.md
//! [front-end-gui-and-shell.md]: ../../../docs/fidelity/front-end-gui-and-shell.md

use m2_math::glam::Vec3;
use std::collections::HashMap;

/// The most junctions the search holds (its arrays, 0x822607B0).
pub const MOST_JUNCTIONS: usize = 1200;
/// A route is searched again once an end has moved this far, metres.
pub const MOVED: f32 = 1.0;
/// The trail's most points (0x82388798).
pub const TRAIL_MOST: usize = 256;
/// A point joins the trail this far or more from the last, metres
/// (0x820F8C14 holds 900, its square).
pub const TRAIL_GAP: f32 = 30.0;
/// How many of the oldest points go when the trail is full.
pub const TRAIL_DROP: usize = 8;
/// What the lines add to x and z for the map movie (0x820F8DC0,
/// 0x820BAFA8).
pub const MAP_OFFSET: [f32; 2] = [35.0, 40.0];

/// `|dx| + |dz|`, the route's measure of distance.
fn flat(a: Vec3, b: Vec3) -> f32 {
    (a.x - b.x).abs() + (a.z - b.z).abs()
}

/// A road as the graph takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct RoadIn {
    pub entity: u32,
    /// The junction entities at its first and last points (0 for none).
    pub ends: [u32; 2],
    /// Its polyline, in the world.
    pub points: Vec<Vec3>,
    /// Whether it has an open lane.
    pub open: bool,
}

/// A junction as the graph takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct JunctionIn {
    pub entity: u32,
    pub at: Vec3,
    /// Its road slots, in order (0 for none); the graph takes the first
    /// four.
    pub roads: Vec<u32>,
}

/// An edge: a road between two junctions.
#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub road: u32,
    /// Its ends, as node indices (the record's first and last).
    pub ends: [Option<usize>; 2],
    /// The cost from its first end to its last, and back; `None` closed.
    pub cost: [Option<u32>; 2],
    pub points: Vec<Vec3>,
}

/// A node: a junction with roads.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub entity: u32,
    pub at: Vec3,
    /// Its first four road slots, as edge indices.
    pub roads: [Option<usize>; 4],
}

/// The road graph (0x82F0EC8C).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoadGraph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

/// A path's length, metres.
fn length(points: &[Vec3]) -> f32 {
    points.windows(2).map(|w| w[0].distance(w[1])).sum()
}

impl RoadGraph {
    /// Builds the graph from the roads and junctions (0x8225E9A0).
    pub fn build(roads: &[RoadIn], junctions: &[JunctionIn]) -> Self {
        let mut edges = Vec::new();
        let mut by_road = HashMap::new();
        for r in roads.iter().filter(|r| r.open && r.points.len() >= 2) {
            let cost = length(&r.points) as u32;
            by_road.insert(r.entity, edges.len());
            edges.push(Edge {
                road: r.entity,
                ends: [None; 2],
                cost: [Some(cost); 2],
                points: r.points.clone(),
            });
        }
        let mut nodes = Vec::new();
        let mut by_junction = HashMap::new();
        for j in junctions {
            let mut slots = [None; 4];
            for (slot, road) in slots.iter_mut().zip(&j.roads) {
                *slot = by_road.get(road).copied();
            }
            if slots.iter().all(Option::is_none) || nodes.len() >= MOST_JUNCTIONS {
                continue;
            }
            by_junction.insert(j.entity, nodes.len());
            nodes.push(Node {
                entity: j.entity,
                at: j.at,
                roads: slots,
            });
        }
        for (r, e) in roads
            .iter()
            .filter_map(|r| Some((r, by_road.get(&r.entity)?)))
        {
            edges[*e].ends = r.ends.map(|j| by_junction.get(&j).copied());
        }
        Self { nodes, edges }
    }

    /// The graph of the world's roads with a lane of traffic and their
    /// junctions: a road is open when one of its four `LaneData` strips is
    /// of kind 0 (traffic), at any width (from the 360 code, 0x8225F1B0;
    /// a road with no `LaneData` is left out). **Inferred:** a junction's road slots are its first
    /// four roads named (the 360 reads its first four slots; the index
    /// keeps the named ones of six).
    pub fn of_world(roads: &[crate::world::Road], junctions: &[crate::world::Junction]) -> Self {
        let roads: Vec<RoadIn> = roads
            .iter()
            .map(|r| RoadIn {
                entity: r.entity,
                ends: r.ends,
                points: r.points.clone(),
                // 0x8225F1B0: a strip of kind 0, whatever its width.
                open: r.lanes.is_some_and(|l| {
                    l.strips
                        .iter()
                        .any(|&(k, _)| k == crate::population::LANE_TRAFFIC)
                }),
            })
            .collect();
        let junctions: Vec<JunctionIn> = junctions
            .iter()
            .map(|j| JunctionIn {
                entity: j.entity,
                at: j.position,
                roads: j.ports.iter().map(|p| p.0).collect(),
            })
            .collect();
        Self::build(&roads, &junctions)
    }

    /// The node nearest `at` by `|dx| + |dz|` cut to a whole number, the
    /// first on a tie (0x8225F248).
    pub fn nearest(&self, at: Vec3) -> Option<usize> {
        let mut best: Option<(usize, u32)> = None;
        for (i, n) in self.nodes.iter().enumerate() {
            let d = flat(n.at, at) as u32;
            if best.is_none_or(|(_, b)| d < b) {
                best = Some((i, d));
            }
        }
        best.map(|(i, _)| i)
    }

    /// The neighbour along edge `e` from node `from`, and its cost
    /// (0x82260A68): from its first end, its last if open that way; else
    /// its first, if open the other way.
    fn across(&self, e: usize, from: usize) -> Option<(usize, u32)> {
        let edge = &self.edges[e];
        if edge.ends[0] == Some(from)
            && let (Some(to), Some(c)) = (edge.ends[1], edge.cost[0])
        {
            return Some((to, c));
        }
        Some((edge.ends[0]?, edge.cost[1]?))
    }

    /// The cost of going from node `a` to node `b` along edge `e`, if it
    /// joins them that way (0x82260F70).
    fn joins(&self, e: usize, a: usize, b: usize) -> Option<u32> {
        let edge = &self.edges[e];
        if edge.ends == [Some(a), Some(b)] && edge.cost[0].is_some() {
            return edge.cost[0];
        }
        if edge.ends == [Some(b), Some(a)] {
            return edge.cost[1];
        }
        None
    }

    /// The A* from node `start` to node `goal` (0x82260A68): the nodes
    /// from the start to the goal, or to the closed node nearest it when
    /// there is no way through.
    pub fn search(&self, start: usize, goal: usize) -> Vec<usize> {
        let n = self.nodes.len();
        let estimate = |i: usize| flat(self.nodes[i].at, self.nodes[goal].at) as u32;
        let mut cost = vec![0u32; n];
        let mut score = vec![0u32; n];
        let mut parent = vec![usize::MAX; n];
        // 0 untouched, 1 open, 2 closed.
        let mut state = vec![0u8; n];
        let mut heap: Vec<usize> = Vec::new();
        let up = |heap: &mut Vec<usize>, score: &[u32], mut i: usize| {
            while i > 0 {
                let p = (i - 1) / 2;
                if score[heap[p]] <= score[heap[i]] {
                    break;
                }
                heap.swap(p, i);
                i = p;
            }
        };
        let down = |heap: &mut Vec<usize>, score: &[u32]| {
            let mut i = 0;
            loop {
                let (l, r) = (2 * i + 1, 2 * i + 2);
                let mut m = i;
                if l < heap.len() && score[heap[l]] < score[heap[m]] {
                    m = l;
                }
                if r < heap.len() && score[heap[r]] < score[heap[m]] {
                    m = r;
                }
                if m == i {
                    break;
                }
                heap.swap(i, m);
                i = m;
            }
        };
        score[start] = estimate(start);
        state[start] = 1;
        heap.push(start);
        let mut nearest: Option<usize> = None;
        while let Some(&top) = heap.first() {
            let last = heap.pop().expect("not empty");
            if !heap.is_empty() {
                heap[0] = last;
                down(&mut heap, &score);
            }
            state[top] = 2;
            if nearest.is_none_or(|b| estimate(top) < estimate(b)) {
                nearest = Some(top);
            }
            for e in self.nodes[top].roads.into_iter().flatten() {
                let Some((next, c)) = self.across(e, top) else {
                    continue;
                };
                if state[next] == 2 {
                    continue;
                }
                let through = cost[top].saturating_add(c);
                if state[next] != 1 {
                    cost[next] = through;
                    score[next] = through.saturating_add(estimate(next));
                    parent[next] = top;
                    state[next] = 1;
                    heap.push(next);
                    let i = heap.len() - 1;
                    up(&mut heap, &score, i);
                } else if through < cost[next] {
                    cost[next] = through;
                    score[next] = through.saturating_add(estimate(next));
                    parent[next] = top;
                    if let Some(i) = heap.iter().position(|&h| h == next) {
                        up(&mut heap, &score, i);
                    }
                }
            }
            if state[goal] == 2 {
                break;
            }
        }
        let end = if state[goal] == 2 {
            goal
        } else {
            nearest.unwrap_or(start)
        };
        let mut way = vec![end];
        while let Some(&i) = way.last() {
            if i == start || parent[i] == usize::MAX {
                break;
            }
            way.push(parent[i]);
        }
        way.reverse();
        way
    }

    /// The cheapest road from node `a` to node `b` among `a`'s road slots
    /// (0x82260F70 looks at the slots of each node's parent).
    fn cheapest(&self, a: usize, b: usize) -> Option<usize> {
        let mut best: Option<(usize, u32)> = None;
        for e in self.nodes[a].roads.into_iter().flatten() {
            if let Some(c) = self.joins(e, a, b)
                && best.is_none_or(|(_, bc)| c < bc)
            {
                best = Some((e, c));
            }
        }
        best.map(|(e, _)| e)
    }

    /// Of the roads joining the same two junctions as edge `e` (open
    /// either way, among its first end's slots), the one whose polyline
    /// passes nearest `to`; `e` unless another is nearer (0x822612B0).
    fn nearest_road(&self, e: usize, to: Vec3) -> usize {
        let near = |e: usize| {
            self.edges[e]
                .points
                .iter()
                .map(|&p| flat(p, to))
                .fold(f32::INFINITY, f32::min)
        };
        let edge = &self.edges[e];
        let (Some(a), Some(b)) = (edge.ends[0], edge.ends[1]) else {
            return e;
        };
        let mut best = (e, near(e));
        for o in self.nodes[a].roads.into_iter().flatten() {
            let other = &self.edges[o];
            let joins = (other.ends[0] == Some(a) && other.cost[0].is_some())
                || (other.ends[1] == Some(a) && other.cost[1].is_some());
            if joins && other.ends.contains(&Some(b)) {
                let d = near(o);
                if d < best.1 {
                    best = (o, d);
                }
            }
        }
        best.0
    }

    /// The roads along `way` (its nodes), the cheapest between each pair,
    /// the first and last swapped for the nearest to `from` and `to`.
    pub fn roads(&self, way: &[usize], from: Vec3, to: Vec3) -> Vec<usize> {
        let mut roads: Vec<usize> = way
            .windows(2)
            .filter_map(|w| self.cheapest(w[0], w[1]))
            .collect();
        if let Some(last) = roads.last_mut() {
            *last = self.nearest_road(*last, to);
        }
        if roads.len() > 1 {
            roads[0] = self.nearest_road(roads[0], from);
        }
        roads
    }

    /// The points of edge `e` between the ones nearest `a` and `b`, in
    /// that order (0x8225FE90).
    fn part(&self, e: usize, a: Vec3, b: Vec3) -> Vec<Vec3> {
        let points = &self.edges[e].points;
        let nearest = |to: Vec3| {
            let mut best = (0, f32::INFINITY);
            for (i, &p) in points.iter().enumerate() {
                let d = flat(p, to);
                if d < best.1 {
                    best = (i, d);
                }
            }
            best.0
        };
        let (i, j) = (nearest(a), nearest(b));
        if i <= j {
            points[i..=j].to_vec()
        } else {
            points[j..=i].iter().rev().copied().collect()
        }
    }

    /// The route's points from `from` to `to`: `from`, each road's part
    /// from junction to junction (the first from `from`, the last to
    /// `to`), then `to`.
    pub fn points(&self, way: &[usize], from: Vec3, to: Vec3) -> Vec<Vec3> {
        let roads = self.roads(way, from, to);
        let mut out = vec![from];
        for (k, &e) in roads.iter().enumerate() {
            let a = if k == 0 { from } else { self.nodes[way[k]].at };
            let b = if k + 1 == roads.len() {
                to
            } else {
                self.nodes[way[k + 1]].at
            };
            out.extend(self.part(e, a, b));
        }
        out.push(to);
        out
    }
}

/// The trail the map movie draws (0x82388798): newest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trail {
    /// x and z, the newest first.
    pub points: Vec<[f32; 2]>,
}

impl Trail {
    /// Adds a point if it is [`TRAIL_GAP`] or more from the newest;
    /// when full the [`TRAIL_DROP`] oldest go first.
    pub fn add(&mut self, x: f32, z: f32) {
        if let Some(&[nx, nz]) = self.points.first()
            && (x - nx).powi(2) + (z - nz).powi(2) < TRAIL_GAP * TRAIL_GAP
        {
            return;
        }
        if self.points.len() >= TRAIL_MOST {
            self.points.truncate(TRAIL_MOST - TRAIL_DROP);
        }
        self.points.insert(0, [x, z]);
    }

    /// The trail of a route's points, added in order.
    pub fn of(points: &[Vec3]) -> Self {
        let mut t = Self::default();
        for p in points {
            t.add(p.x, p.z);
        }
        t
    }

    /// The map movie's `GPSsystem` calls (0x82388870): per neighbouring
    /// pair, newest first, whether it is the first, and its ends moved by
    /// [`MAP_OFFSET`].
    pub fn lines(&self) -> Vec<(bool, [f32; 4])> {
        let [ox, oz] = MAP_OFFSET;
        self.points
            .windows(2)
            .enumerate()
            .map(|(i, w)| {
                (
                    i == 0,
                    [w[0][0] + ox, w[0][1] + oz, w[1][0] + ox, w[1][1] + oz],
                )
            })
            .collect()
    }
}

/// A kept route: its ends and its trail, searched again only when an end
/// moves [`MOVED`] or more (0x822607B0).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GpsRoute {
    pub ends: Option<(Vec3, Vec3)>,
    pub trail: Trail,
}

impl GpsRoute {
    /// Routes from `from` to `to` over `graph`; whether the trail is new
    /// (the lines are to be sent again).
    pub fn update(&mut self, graph: &RoadGraph, from: Vec3, to: Vec3) -> bool {
        if let Some((f, t)) = self.ends
            && flat(f, from) < MOVED
            && flat(t, to) < MOVED
        {
            return false;
        }
        self.ends = Some((from, to));
        let points = match (graph.nearest(from), graph.nearest(to)) {
            (Some(a), Some(b)) => graph.points(&graph.search(a, b), from, to),
            _ => vec![from, to],
        };
        let trail = Trail::of(&points);
        let new = trail != self.trail;
        self.trail = trail;
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn road(entity: u32, ends: [u32; 2], points: &[[f32; 2]]) -> RoadIn {
        RoadIn {
            entity,
            ends,
            points: points.iter().map(|p| Vec3::new(p[0], 0.0, p[1])).collect(),
            open: true,
        }
    }

    fn junction(entity: u32, at: [f32; 2], roads: &[u32]) -> JunctionIn {
        JunctionIn {
            entity,
            at: Vec3::new(at[0], 0.0, at[1]),
            roads: roads.to_vec(),
        }
    }

    /// A square of four junctions 100 m apart, A (0,0) B (100,0)
    /// C (100,100) D (0,100), roads AB, BC, CD and DA, and a long way
    /// round from A to C by a bend.
    fn square() -> RoadGraph {
        let roads = [
            road(1, [10, 11], &[[0.0, 0.0], [50.0, 0.0], [100.0, 0.0]]),
            road(2, [11, 12], &[[100.0, 0.0], [100.0, 50.0], [100.0, 100.0]]),
            road(3, [12, 13], &[[100.0, 100.0], [0.0, 100.0]]),
            road(4, [13, 10], &[[0.0, 100.0], [0.0, 0.0]]),
            road(5, [10, 12], &[[0.0, 0.0], [-200.0, 300.0], [100.0, 100.0]]),
        ];
        let junctions = [
            junction(10, [0.0, 0.0], &[1, 4, 5]),
            junction(11, [100.0, 0.0], &[1, 2]),
            junction(12, [100.0, 100.0], &[2, 3, 5]),
            junction(13, [0.0, 100.0], &[3, 4]),
        ];
        RoadGraph::build(&roads, &junctions)
    }

    /// An edge costs its road's length, cut to whole metres.
    #[test]
    fn an_edge_costs_its_roads_length() {
        let g = square();
        assert_eq!(g.edges[0].cost, [Some(100), Some(100)]);
        assert_eq!(g.edges.len(), 5);
        assert_eq!(g.nodes.len(), 4);
    }

    /// The A* takes the cheapest way, not the one with fewest roads: A to
    /// C round by B (200 m), not the bend (over 600 m).
    #[test]
    fn the_search_takes_the_cheapest_way() {
        let g = square();
        let way = g.search(0, 2);
        assert_eq!(way.len(), 3);
        assert_eq!(way[0], 0);
        assert_eq!(way[2], 2);
        let roads = g.roads(&way, Vec3::ZERO, Vec3::new(100.0, 0.0, 100.0));
        assert_eq!(roads.len(), 2);
        assert!(!roads.contains(&4), "not the bend");
    }

    /// A closed road is not taken, and with no way through the route ends
    /// at the junction nearest the goal it reached.
    #[test]
    fn with_no_way_through_it_ends_nearest_the_goal() {
        let roads = [
            road(1, [10, 11], &[[0.0, 0.0], [100.0, 0.0]]),
            road(2, [12, 13], &[[300.0, 0.0], [400.0, 0.0]]),
        ];
        let junctions = [
            junction(10, [0.0, 0.0], &[1]),
            junction(11, [100.0, 0.0], &[1]),
            junction(12, [300.0, 0.0], &[2]),
            junction(13, [400.0, 0.0], &[2]),
        ];
        let g = RoadGraph::build(&roads, &junctions);
        assert_eq!(g.search(0, 3), [0, 1]);
    }

    /// A road with no open lane is not in the graph, nor a junction with
    /// none of them.
    #[test]
    fn roads_without_an_open_lane_are_left_out() {
        let mut shut = road(1, [10, 11], &[[0.0, 0.0], [100.0, 0.0]]);
        shut.open = false;
        let g = RoadGraph::build(
            &[shut],
            &[
                junction(10, [0.0, 0.0], &[1]),
                junction(11, [100.0, 0.0], &[1]),
            ],
        );
        assert!(g.edges.is_empty() && g.nodes.is_empty());
    }

    /// Only a junction's first four road slots count.
    #[test]
    fn a_junction_has_four_road_slots() {
        let roads: Vec<RoadIn> = (1..=5)
            .map(|i| road(i, [10, 20 + i], &[[0.0, 0.0], [i as f32 * 10.0, 0.0]]))
            .collect();
        let mut junctions = vec![junction(10, [0.0, 0.0], &[1, 2, 3, 4, 5])];
        junctions.extend((1..=5).map(|i| junction(20 + i, [i as f32 * 10.0, 0.0], &[i])));
        let g = RoadGraph::build(&roads, &junctions);
        assert_eq!(g.nodes[0].roads.iter().flatten().count(), 4);
    }

    /// The route's points: her place, the roads' polylines from junction
    /// to junction, the destination.
    #[test]
    fn the_route_follows_the_roads_polylines() {
        let g = square();
        let to = Vec3::new(100.0, 0.0, 100.0);
        let points = g.points(&g.search(0, 2), Vec3::ZERO, to);
        let flat: Vec<[f32; 2]> = points.iter().map(|p| [p.x, p.z]).collect();
        assert!(flat.contains(&[50.0, 0.0]) && flat.contains(&[100.0, 50.0]));
        assert_eq!(flat.first(), Some(&[0.0, 0.0]));
        assert_eq!(flat.last(), Some(&[100.0, 100.0]));
    }

    /// The trail takes a point only 30 m or more from the last, newest
    /// first, and drops the eight oldest when full.
    #[test]
    fn the_trail_keeps_points_30_m_apart_and_256_at_most() {
        let mut t = Trail::default();
        t.add(0.0, 0.0);
        t.add(29.0, 0.0);
        assert_eq!(t.points.len(), 1, "29 m: not added");
        t.add(30.0, 0.0);
        assert_eq!(t.points, [[30.0, 0.0], [0.0, 0.0]]);
        let mut t = Trail::default();
        for i in 0..256 {
            t.add(i as f32 * 30.0, 0.0);
        }
        assert_eq!(t.points.len(), 256);
        t.add(256.0 * 30.0, 0.0);
        assert_eq!(t.points.len(), 249);
        assert_eq!(t.points[0], [7680.0, 0.0]);
        assert_eq!(t.points[248], [8.0 * 30.0, 0.0], "the eight oldest gone");
    }

    /// The lines: newest pair first and marked, ends moved by (35, 40).
    #[test]
    fn the_lines_go_newest_first_moved_for_the_map() {
        let t = Trail::of(&[
            Vec3::ZERO,
            Vec3::new(40.0, 0.0, 0.0),
            Vec3::new(80.0, 0.0, 0.0),
        ]);
        assert_eq!(
            t.lines(),
            [
                (true, [115.0, 40.0, 75.0, 40.0]),
                (false, [75.0, 40.0, 35.0, 40.0])
            ]
        );
    }

    /// A route is searched again only once an end moves 1 m.
    #[test]
    fn a_route_is_kept_until_an_end_moves_a_metre() {
        let g = square();
        let mut r = GpsRoute::default();
        let to = Vec3::new(100.0, 0.0, 100.0);
        assert!(r.update(&g, Vec3::ZERO, to));
        assert!(!r.update(&g, Vec3::new(0.5, 0.0, 0.0), to));
        assert_eq!(r.ends.unwrap().0, Vec3::ZERO);
        r.update(&g, Vec3::new(0.0, 0.0, 2.0), to);
        assert_eq!(r.ends.unwrap().0, Vec3::new(0.0, 0.0, 2.0));
    }
}
