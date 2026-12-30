//! Her GPS destination (the beacon she sets on the PDA's map), the route
//! kept to it, and when the route goes to the PDA's movie.
//!
//! From the 360 code: the GPS step (0x82439930) works the route out
//! (0x8243E780, searched along the roads again once she or the beacon has
//! moved 1 m, [`m2_engine::gps_route`]), then sends it whole (0x82260278
//! -> 0x82388870) to the PDA widget's own movie, `topbar` (the widget at
//! +900, a Flash one): `ClearGPS` (0x820D2688), then an `AddGPSLine`
//! (0x820DAD18) per line, which `topbar` passes on to its map on
//! `_level1`; then it waits [`RESEND`] and does it again. **That wait is
//! all that starts another go**: nothing looks at whether she has left the
//! route (the step's state, slot +0x388, is set by the step, by a new
//! destination, 0x82438FD8, and by the clearing, 0x82439190, alone). So a
//! new route comes up to 15 s after she turns off the old one, and only if
//! it is no longer than what is left of that ([`GpsRoute::lay`]).
//!
//! The minimap draws the same trail (0x82388DC0) from her to its next
//! point and on, at every moment, and lets go of the points she has passed
//! ([`m2_engine::gps_route::Trail::pass`]). At the last one she has
//! arrived: the minimap's next update (0x82387F30) clears the destination
//! (0x82439190, what `Player.ClearGPS` calls). Its dashes run along it
//! once round the texture a second ([`Gps::flow`]).
//!
//! The port lets the points go here, each HUD frame, whether the minimap
//! shows or not; the 360 as it draws them. **Inferred:** the step
//! runs whether the PDA is open or not (not traced). The scripts'
//! `SetPlayerPDAWidget` (0x82321D40), called as the PDA opens, calls the
//! sending (0x82260278, which lays the trail first) too, so an opened map
//! does not wait for the step.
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
    /// She has reached the trail's end.
    arrived: bool,
    /// How far the minimap's dashes have run, of the texture's length.
    flow: f32,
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
        self.arrived = false;
    }

    /// Whether she has arrived since the last time: the destination is to
    /// be cleared (0x82387F30).
    pub fn take_arrived(&mut self) -> bool {
        std::mem::take(&mut self.arrived)
    }

    /// How far the minimap's dashes have run along the route, away from
    /// her, of the texture's length (0..=1): from the 360 code (the
    /// widget's +0xFF4, 0x82388420), the frame's time added up, less its
    /// whole part once it is over 1. **Inferred:** that time is in seconds.
    pub fn flow(&self) -> f32 {
        self.flow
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
        self.flow += f.dt;
        if self.flow > 1.0 {
            self.flow = self.flow.fract();
        }
        let opened = self.pda != f.pda && f.pda.is_some();
        if self.pda != f.pda {
            self.pda = f.pda;
            self.send |= f.pda.is_some();
        }
        let (Some([x, z]), Some(her)) = (self.dest, f.her) else {
            return calls;
        };
        if opened {
            self.route.lay([her[0], her[2]]);
        }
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
        if self.route.trail.pass([her[0], her[2]]) {
            log.push(format!("gps: arrived at [{:.0}, {:.0}]", her[0], her[2]));
            self.arrived = true;
        }
        calls
    }

    /// The points still ahead of her on the route, the next one first, in
    /// the world (x, z): the minimap draws from her to them. Empty with no
    /// destination.
    pub fn ahead(&self) -> &[[f32; 2]] {
        &self.route.trail.points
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
        // The road's first point, at her feet, is behind her from then on.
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
            assert_eq!(lines(&calls), 11, "closed for {closed} frames");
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
        assert!(gps.ahead().is_empty());
        gps.set(Some(DEST));
        gps.step(&frame(&g, None, false), &mut log);
        let trail = gps.ahead();
        assert_eq!(trail.first(), Some(&[50.0, 0.0]));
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
        assert_eq!(gps.ahead().first(), Some(&[300.0, 0.0]));
    }

    /// Off the route the original has no eye on her: the next route comes
    /// with the step's next go, 15 s after its last, not sooner and not
    /// later. Till then the old one runs from her to its next point.
    #[test]
    fn a_new_route_comes_with_the_steps_next_go() {
        let g = corner();
        let mut gps = Gps::default();
        let mut log = Vec::new();
        gps.set(Some(DEST));
        let at = |her: [f32; 3]| Frame {
            // A clock of our own, in steps a float holds exactly.
            dt: 0.125,
            her: Some(her),
            ..frame(&g, None, false)
        };
        gps.step(&at(HER), &mut log);
        // Off by the south, to where the corner is her nearest junction.
        let off = at([240.0, 0.0, -200.0]);
        let mut frames = 0;
        while gps.ahead().first() != Some(&[300.0, 0.0]) {
            assert_eq!(gps.ahead().first(), Some(&[50.0, 0.0]), "after {frames}");
            gps.step(&off, &mut log);
            frames += 1;
            assert!(frames < 1000, "no new route");
        }
        // Past 15 s, not at it (0x82439930 goes on below 0).
        assert_eq!(frames as f32 * 0.125, RESEND + 0.125);
    }

    /// On along the road the points behind her go, with no new search, and
    /// at the end she has arrived, once.
    #[test]
    fn the_route_shortens_as_she_goes_and_ends_on_arrival() {
        let g = corner();
        let mut gps = Gps::default();
        let mut log = Vec::new();
        gps.set(Some(DEST));
        let mut go = |gps: &mut Gps, x: f32, z: f32| {
            let f = Frame {
                her: Some([x, 0.0, z]),
                ..frame(&g, None, false)
            };
            gps.step(&f, &mut log);
            (gps.ahead().first().copied(), gps.take_arrived())
        };
        assert_eq!(go(&mut gps, 5.0, 3.0), (Some([50.0, 0.0]), false));
        assert_eq!(go(&mut gps, 110.0, 3.0), (Some([150.0, 0.0]), false));
        assert_eq!(go(&mut gps, 300.0, 210.0), (Some([300.0, 250.0]), false));
        assert_eq!(go(&mut gps, 300.0, 280.0), (None, true));
        assert_eq!(go(&mut gps, 300.0, 281.0), (None, false));
    }

    /// The dashes go once round the texture a second.
    #[test]
    fn the_dashes_run_by_the_clock() {
        let mut gps = Gps::default();
        let g = corner();
        let quarter = Frame {
            dt: 0.25,
            ..frame(&g, None, false)
        };
        let mut log = Vec::new();
        let seen: Vec<f32> = (0..6)
            .map(|_| {
                gps.step(&quarter, &mut log);
                gps.flow()
            })
            .collect();
        assert_eq!(seen, [0.25, 0.5, 0.75, 1.0, 0.25, 0.5]);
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
        assert!(gps.ahead().is_empty());
    }
}
