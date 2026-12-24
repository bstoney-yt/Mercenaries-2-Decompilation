//! Her GPS destination (the beacon she sets on the PDA's map), the route
//! kept to it, and when the route goes to the PDA's movie.
//!
//! From the 360 code: the GPS step (0x82439930) works the route out
//! (0x8243E780, searched along the roads again once she or the beacon has
//! moved 1 m, [`m2_engine::gps_route`]), then sends it whole (0x82260278
//! -> 0x82388870) to the PDA widget's own movie, `topbar` (the widget at
//! +900, a Flash one): `ClearGPS` (0x820D2688), then an `AddGPSLine`
//! (0x820DAD18) per line, which `topbar` passes on to its map on
//! `_level1`; then it waits [`RESEND`] and does it again. The minimap
//! draws the same trail (0x82388DC0). **Inferred** from that: the step
//! runs whether the PDA is open or not (not traced). The scripts'
//! `SetPlayerPDAWidget` (0x82321D40), called as the PDA opens, calls the
//! sending (0x82260278) too, so an opened map does not wait for the step.
//!
//! **Inferred:** the sending on opening goes once the port's map movie has
//! loaded, which takes it some frames.

use m2_engine::gps_route::{GpsRoute, RoadGraph};
use m2_math::glam::Vec3;

/// Seconds between the GPS step's sendings of her route (0x820B7B44,
/// 15.0: the wait the step 0x82439930 sets after sending, then counts
/// down).
pub const RESEND: f32 = 15.0;

/// A call to the PDA's movie.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    /// `ClearGPS()`.
    Clear,
    /// `AddGPSLine(start, x1, z1, x2, z2)`.
    Line(bool, [f32; 4]),
}

/// What a step has to work with.
pub struct Frame<'a> {
    pub dt: f32,
    pub graph: Option<&'a RoadGraph>,
    /// Where she is.
    pub her: Option<[f32; 3]>,
    /// The PDA's movie while the scripts have it open, and how often it
    /// was started: another one is another opening.
    pub pda: Option<(u32, u32)>,
    /// Its map is loaded, so there is something to send to.
    pub map: bool,
}

#[derive(Default)]
pub struct Gps {
    /// x and z.
    dest: Option<[f32; 2]>,
    route: GpsRoute,
    /// A beacon was cleared, and the map not yet told.
    cleared: bool,
    /// The route is to go to the map as soon as there is one.
    send: bool,
    pda: Option<(u32, u32)>,
    /// Seconds to the step's next go.
    wait: f32,
}

impl Gps {
    pub fn dest(&self) -> Option<[f32; 2]> {
        self.dest
    }

    /// Sets the destination, or (`None`) forgets it and its route.
    pub fn set(&mut self, dest: Option<[f32; 2]>) {
        self.dest = dest;
        self.route = GpsRoute::default();
        self.cleared = dest.is_none();
        self.send = false;
        self.wait = 0.0;
    }

    /// One frame: the calls the PDA's movie gets. What it did goes in
    /// `log`.
    pub fn step(&mut self, f: &Frame, log: &mut Vec<String>) -> Vec<Call> {
        let mut calls = Vec::new();
        // With no map loaded there is no line to take away: the next map
        // starts empty.
        if std::mem::take(&mut self.cleared) && f.map {
            calls.push(Call::Clear);
        }
        self.wait -= f.dt;
        if self.pda != f.pda {
            self.pda = f.pda;
            self.send |= f.pda.is_some();
        }
        let (Some([x, z]), Some(her)) = (self.dest, f.her) else {
            return calls;
        };
        if let Some(graph) = f.graph
            && self.wait < 0.0
        {
            self.wait = RESEND;
            self.send = true;
            if self.route.update(graph, her.into(), Vec3::new(x, 0.0, z)) {
                let p = &self.route.trail.points;
                log.push(format!(
                    "gps: route of {} points from her at [{:.0}, {:.0}] to the beacon at \
                     [{x:.0}, {z:.0}]: {:.0?} to {:.0?}",
                    p.len(),
                    her[0],
                    her[2],
                    p.first(),
                    p.last(),
                ));
            }
        }
        if self.send && f.map && self.route.ends.is_some() {
            self.send = false;
            calls.push(Call::Clear);
            let lines = self.route.trail.lines([her[0], her[2]]);
            log.push(format!("gps: {} lines to the map", lines.len()));
            calls.extend(lines.into_iter().map(|(first, l)| Call::Line(first, l)));
        }
        calls
    }

    /// The trail the minimap draws, from her end, in the world (x, z);
    /// empty with no destination.
    pub fn trail(&self, her: [f32; 2]) -> Vec<[f32; 2]> {
        if self.dest.is_none() {
            return Vec::new();
        }
        self.route.trail.path(her)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use m2_engine::gps_route::{JunctionIn, RoadIn};

    /// Two roads meeting at a corner: 300 m east, then 300 m north.
    pub fn corner() -> RoadGraph {
        let p = |x: f32, z: f32| Vec3::new(x, 0.0, z);
        let road = |entity, ends, points| RoadIn {
            entity,
            ends,
            points,
            open: true,
        };
        let junction = |entity, at, roads: &[u32]| JunctionIn {
            entity,
            at,
            roads: roads.to_vec(),
        };
        RoadGraph::build(
            &[
                road(
                    1,
                    [10, 11],
                    (0..=6).map(|i| p(i as f32 * 50.0, 0.0)).collect(),
                ),
                road(
                    2,
                    [11, 12],
                    (0..=6).map(|i| p(300.0, i as f32 * 50.0)).collect(),
                ),
            ],
            &[
                junction(10, p(0.0, 0.0), &[1]),
                junction(11, p(300.0, 0.0), &[1, 2]),
                junction(12, p(300.0, 300.0), &[2]),
            ],
            &[],
        )
    }

    const HER: [f32; 3] = [5.0, 0.0, 3.0];
    const DEST: [f32; 2] = [310.0, 290.0];

    fn frame(graph: &RoadGraph, pda: Option<(u32, u32)>, map: bool) -> Frame<'_> {
        Frame {
            dt: 0.1,
            graph: Some(graph),
            her: Some(HER),
            pda,
            map,
        }
    }

    fn lines(calls: &[Call]) -> usize {
        calls.iter().filter(|c| matches!(c, Call::Line(..))).count()
    }

    /// #1639: set on the open map, the PDA closed, played on for minutes
    /// and opened again: the destination stays, and the new map has its
    /// route on its first frame, not at the step's next 15 s.
    #[test]
    fn a_waypoint_outlives_the_pda_and_is_on_its_next_map_at_once() {
        let g = corner();
        let mut gps = Gps::default();
        let mut log = Vec::new();
        gps.set(Some(DEST));
        let calls = gps.step(&frame(&g, Some((7, 1)), true), &mut log);
        assert_eq!((lines(&calls), &calls[0]), (12, &Call::Clear));
        for closed in [10, 1500, 1537] {
            for _ in 0..closed {
                assert!(gps.step(&frame(&g, None, false), &mut log).is_empty());
            }
            assert_eq!(gps.dest(), Some(DEST));
            // Opened: the movie starts again, its map comes frames later.
            assert!(
                gps.step(&frame(&g, Some((7, closed)), false), &mut log)
                    .is_empty()
            );
            let calls = gps.step(&frame(&g, Some((7, closed)), true), &mut log);
            assert_eq!(lines(&calls), 12, "closed for {closed} frames");
            // Once, till the step's next go.
            assert!(
                gps.step(&frame(&g, Some((7, closed)), true), &mut log)
                    .is_empty()
            );
        }
    }

    /// The minimap's trail does not need the PDA: it is worked out with it
    /// shut, and again as she goes.
    #[test]
    fn the_route_is_worked_out_with_the_pda_shut() {
        let g = corner();
        let mut gps = Gps::default();
        let mut log = Vec::new();
        assert!(gps.trail([5.0, 3.0]).is_empty());
        gps.set(Some(DEST));
        gps.step(&frame(&g, None, false), &mut log);
        let trail = gps.trail([5.0, 3.0]);
        assert_eq!(trail.first(), Some(&[0.0, 0.0]));
        assert_eq!(trail.last(), Some(&[300.0, 300.0]));
        assert!(trail.contains(&[300.0, 0.0]), "round the corner: {trail:?}");
        let on = Frame {
            her: Some([205.0, 0.0, 0.0]),
            ..frame(&g, None, false)
        };
        for _ in 0..151 {
            gps.step(&on, &mut log);
        }
        // Past the road's middle the next junction is the nearer, and the
        // route starts there (0x8225F248).
        assert_eq!(gps.trail([205.0, 0.0]).first(), Some(&[300.0, 0.0]));
    }

    /// Cleared, the line goes from the map and the trail from the minimap,
    /// and neither comes back.
    #[test]
    fn a_cleared_waypoint_takes_its_route_along() {
        let g = corner();
        let mut gps = Gps::default();
        let mut log = Vec::new();
        gps.set(Some(DEST));
        gps.step(&frame(&g, Some((7, 1)), true), &mut log);
        gps.set(None);
        assert_eq!(
            gps.step(&frame(&g, Some((7, 1)), true), &mut log),
            [Call::Clear]
        );
        // Cleared with the PDA shut: nothing for a map that is not there
        // (play's log had `removeGPS on undefined`).
        gps.set(Some(DEST));
        gps.step(&frame(&g, None, false), &mut log);
        gps.set(None);
        assert!(gps.step(&frame(&g, None, false), &mut log).is_empty());
        for _ in 0..200 {
            assert!(
                gps.step(&frame(&g, Some((7, 1)), true), &mut log)
                    .is_empty()
            );
        }
        assert!(gps.trail([5.0, 3.0]).is_empty());
    }
}
