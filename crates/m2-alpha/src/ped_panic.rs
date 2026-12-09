//! How a panicking passer-by runs: the parts of the 360's pedestrian
//! `Flee` state ([civilians.md](../../../docs/fidelity/civilians.md)).
//!
//! From the 360 code (traced):
//!
//! - `Flee` (its table at 0x820D35E8) chooses its parts with the weighted
//!   selector (`AiSelector_Weighted` 0x822FCE78). A part that is running
//!   keeps running while it still wants to. Otherwise one is drawn at
//!   random, weighted by how much each wants to run.
//! - `RunInPanic` (0x82300CA8) wants **3** once its block has passed and
//!   never ends by itself. `Cower` (0x823009C8) wants **1** once its block
//!   has passed. `RunInDir` (0x82300F90) wants **1** while its direction is
//!   set.
//! - A plain panic (`AIPed_Panic` 0x82301670) blocks `Cower` for **8 s**
//!   and frees `RunInPanic`.
//! - A panic from something coming at them (`AIPed_PanicFrom`
//!   0x82301710, a vehicle) blocks both for 8 s. It also sets `RunInDir`
//!   to run sideways to the threat's motion, away from the threat.
//! - `RunInDir` (0x82300FB8, 0x823010C0) paths **10 m** that way and ends
//!   after **2 s**.
//! - `Cower` (0x823009F8 to 0x82300AC8) plays `Cower` and ends after
//!   **10 s**. On exit it plays `Stand` and blocks itself for another 8 s.
//!
//! So after a near miss, they run aside for 2 s and then stand until the
//! blocks pass. Then one in four cowers (1 against 3) and the rest run.
//!
//! Inferred:
//! - `RunInDir`'s exit (0x823010B0, not decompiled) clears its direction.
//! - The order of the parts in the draw: it only matters for which rolls
//!   give which part.

use m2_math::glam::Vec3;

/// How long a panic keeps `Cower` (and, from a threat, `RunInPanic`)
/// from starting (0x820CA19C).
pub const BLOCK: f32 = 8.0;
/// How long `Cower` lasts (0x820BAEEC).
pub const COWER_TIME: f32 = 10.0;
/// How long `RunInDir` lasts (0x820C77A4).
pub const RUN_IN_DIR_TIME: f32 = 2.0;
/// How far `RunInDir` paths (0x820BAEEC).
pub const RUN_IN_DIR_REACH: f32 = 10.0;
/// How much each part wants to run (0x820C7A20, 0x820BAEE8).
const RUN_WANT: f32 = 3.0;
const COWER_WANT: f32 = 1.0;
const DIR_WANT: f32 = 1.0;

/// The part of the flight running.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// Running away.
    RunInPanic,
    /// Running to `to` (10 m aside), since `since`.
    RunInDir { to: Vec3, since: f32 },
    /// Kneeling, cowering, since `since`.
    Cower { since: f32 },
}

/// A panicking person's parts: their blocks and the one running.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PanicParts {
    /// Seconds since the flight began.
    pub clock: f32,
    cower_from: f32,
    run_from: f32,
    dir: Option<Vec3>,
    /// The part running.
    pub part: Option<Part>,
}

/// What a step changed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stepped {
    /// A cower ended: they stand (`Stand`, `Cower` `Getup`).
    pub stood: bool,
}

impl PanicParts {
    /// `AIPed_Panic`: `Cower` blocked for 8 s, `RunInPanic` free.
    pub fn panic(&mut self) {
        self.cower_from = self.cower_from.max(self.clock + BLOCK);
        self.run_from = 0.0;
    }

    /// `AIPed_PanicFrom`, for someone at `at`: something at `threat`
    /// moving at `velocity`. Both runs are blocked for 8 s. They are to
    /// run sideways to its motion, away from it.
    pub fn panic_from(&mut self, at: Vec3, threat: Vec3, velocity: Vec3) {
        self.cower_from = self.cower_from.max(self.clock + BLOCK);
        self.run_from = self.run_from.max(self.clock + BLOCK);
        let mut side = Vec3::new(-velocity.z, 0.0, velocity.x).normalize_or(Vec3::X);
        if side.dot(threat - at) > 0.0 {
            side = -side;
        }
        self.dir = Some(side);
    }

    fn want(&self, part: &Part) -> f32 {
        match part {
            Part::RunInPanic if self.clock > self.run_from => RUN_WANT,
            Part::Cower { .. } if self.clock > self.cower_from => COWER_WANT,
            Part::RunInDir { .. } if self.dir.is_some() => DIR_WANT,
            _ => 0.0,
        }
    }

    /// One step of `dt` for someone at `at`; `roll` in [0, 1) draws a part
    /// when one has to be drawn.
    pub fn step(&mut self, dt: f32, at: Vec3, roll: f32) -> Stepped {
        self.clock += dt;
        let mut out = Stepped::default();
        match self.part {
            Some(Part::Cower { since }) if self.clock - since >= COWER_TIME => {
                self.cower_from = self.cower_from.max(self.clock + BLOCK);
                self.part = None;
                out.stood = true;
            }
            Some(Part::RunInDir { since, .. }) if self.clock - since > RUN_IN_DIR_TIME => {
                self.dir = None;
                self.part = None;
            }
            _ => {}
        }
        if let Some(p) = self.part
            && self.want(&p) > 0.0
        {
            return out;
        }
        let candidates = [
            Part::Cower { since: self.clock },
            Part::RunInPanic,
            Part::RunInDir {
                to: at + self.dir.unwrap_or(Vec3::ZERO) * RUN_IN_DIR_REACH,
                since: self.clock,
            },
        ];
        let total: f32 = candidates.iter().map(|p| self.want(p)).sum();
        if total <= 0.0 {
            self.part = None;
            return out;
        }
        let mut pick = roll.clamp(0.0, 0.999_999) * total;
        for p in candidates {
            let w = self.want(&p);
            if w > 0.0 && pick < w {
                if matches!(self.part, Some(Part::Cower { .. })) && !matches!(p, Part::Cower { .. })
                {
                    out.stood = true;
                }
                self.part = Some(p);
                return out;
            }
            pick -= w;
        }
        out
    }

    /// The flight is over: a cower in progress ends with `Stand`.
    pub fn end(&mut self) -> Stepped {
        let stood = matches!(self.part, Some(Part::Cower { .. }));
        *self = Self::default();
        Stepped { stood }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_panic_runs_at_once_and_keeps_running() {
        let mut p = PanicParts::default();
        p.panic();
        p.step(0.1, Vec3::ZERO, 0.0);
        assert_eq!(p.part, Some(Part::RunInPanic));
        for _ in 0..200 {
            p.step(0.1, Vec3::ZERO, 0.0);
        }
        assert_eq!(p.part, Some(Part::RunInPanic), "running is never cut short");
    }

    #[test]
    fn after_a_near_miss_they_run_aside_then_stand_then_draw() {
        let mut p = PanicParts::default();
        // A car going +z passes to their left (-x).
        p.panic_from(
            Vec3::ZERO,
            Vec3::new(-2.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 10.0),
        );
        p.step(0.1, Vec3::ZERO, 0.5);
        let Some(Part::RunInDir { to, .. }) = p.part else {
            panic!("{:?}", p.part);
        };
        assert!(to.x > 9.9, "aside, away from the car: {to}");
        // Past 2 s they stand: nothing wants to run until the blocks pass.
        while p.clock < 3.0 {
            p.step(0.1, Vec3::ZERO, 0.5);
        }
        assert_eq!(p.part, None);
        // At 8 s both are free: a low roll cowers (1 of 4), a high one runs.
        let mut cowers = p;
        while cowers.clock < 8.2 {
            cowers.step(0.1, Vec3::ZERO, 0.1);
        }
        assert!(matches!(cowers.part, Some(Part::Cower { .. })));
        let mut runs = p;
        while runs.clock < 8.2 {
            runs.step(0.1, Vec3::ZERO, 0.5);
        }
        assert_eq!(runs.part, Some(Part::RunInPanic));
    }

    #[test]
    fn a_cower_lasts_ten_seconds_then_they_stand_and_run() {
        let mut p = PanicParts::default();
        p.panic_from(Vec3::ZERO, Vec3::X, Vec3::Z);
        while !matches!(p.part, Some(Part::Cower { .. })) {
            p.step(0.1, Vec3::ZERO, 0.0);
            assert!(p.clock < 9.0);
        }
        let began = p.clock;
        let mut stood = false;
        while p.clock < began + 10.5 {
            stood |= p.step(0.1, Vec3::ZERO, 0.0).stood;
        }
        assert!(stood);
        // Blocked again for 8 s: only running is left.
        assert_eq!(p.part, Some(Part::RunInPanic));
    }

    #[test]
    fn ending_the_flight_mid_cower_stands_them_up() {
        let mut p = PanicParts {
            part: Some(Part::Cower { since: 0.0 }),
            ..PanicParts::default()
        };
        assert!(p.end().stood);
        assert_eq!(p, PanicParts::default());
    }
}
