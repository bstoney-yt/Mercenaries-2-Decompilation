//! A fade from the pose last on screen, whatever made it.
//!
//! [`Animator`](crate::Animator) fades its own clips. What is laid over
//! them afterwards, a person's aim ([`crate::aim_sweep`]), it knows
//! nothing of: the aim coming on or going off, or an action cutting it
//! short, has to fade from the whole pose as it was drawn.
//!
//! # Provenance
//!
//! From the 360 code: the aim is inputs of the same blend as the gaits.
//! Going on (0x8280B6E8, 0x8280AE60) their weights rise over 0.2 s as the
//! loose movement's falls, and going off the other way round
//! ([`blend::LAYER`](crate::blend::LAYER), the float at 0x8206F938); an
//! action, or a new stance's node, fades in over a snapshot of the pose on
//! screen, aim and all (0x82421C80, 0x8280E548). In straight lines either
//! way, so a fade from the drawn pose over the same time is the same
//! motion. Inferred: that the pose faded from may stand still for the
//! 0.2 s where the 360's weighted inputs play on.

use std::sync::OnceLock;

use crate::anim::Pose;

/// A pose drawn longer ago than this was not seen to change: no fade
/// (someone out of sight, or only just posed again).
const SEEN: f32 = 0.1;

/// The fade, stepped once a tick ([`step`](Self::step)) and laid over the
/// pose to draw ([`draw`](Self::draw)).
#[derive(Clone, Debug, Default)]
pub struct ScreenFade {
    /// What was drawn since the last step.
    drawn: OnceLock<Pose>,
    /// The last pose drawn, and how long ago.
    shown: Option<(Pose, f32)>,
    /// The pose faded from, how long the fade takes and how far in it is,
    /// seconds.
    from: Option<(Pose, f32, f32)>,
}

impl ScreenFade {
    /// Moves on `dt` seconds; with `begin`, a change starts a fade of that
    /// many seconds from the pose last drawn (none, for a change that
    /// snaps or was not seen).
    pub fn step(&mut self, dt: f32, begin: Option<f32>) {
        if let Some(p) = self.drawn.take() {
            self.shown = Some((p, 0.0));
        }
        if let Some(over) = begin {
            self.from = self
                .shown
                .as_ref()
                .filter(|s| s.1 < SEEN && over >= crate::blend::INSTANT)
                .map(|s| (s.0.clone(), over, 0.0));
        }
        if let Some((_, _, at)) = &mut self.from {
            *at += dt;
        }
        self.from.take_if(|(_, over, at)| at >= over);
        if let Some((_, age)) = &mut self.shown {
            *age += dt;
        }
    }

    /// Whether a fade is under way: the pose faded from has every fade
    /// before it in it already.
    pub fn fading(&self) -> bool {
        self.from.is_some()
    }

    /// The pose to draw where the clips and the aim now make `live`.
    pub fn draw(&self, live: Pose) -> Pose {
        let pose = match &self.from {
            Some((from, over, at)) => {
                let mut p = from.clone();
                p.blend(&live, at / over);
                p
            }
            None => live,
        };
        let _ = self.drawn.set(pose.clone());
        pose
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::Local;
    use m2_math::glam::{Quat, Vec3};

    fn turned(by: f32) -> Pose {
        Pose(vec![Local {
            translation: Vec3::ZERO,
            rotation: Quat::from_rotation_x(by),
            scale: Vec3::ONE,
        }])
    }

    fn turn(p: &Pose) -> f32 {
        let q = p.0[0].rotation;
        2.0 * q.x.atan2(q.w)
    }

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn a_change_fades_from_what_was_drawn_in_a_straight_line() {
        let mut f = ScreenFade::default();
        assert_eq!(turn(&f.draw(turned(0.0))), 0.0);
        f.step(DT, Some(0.2));
        let mut last = turn(&f.draw(turned(1.2)));
        for _ in 0..11 {
            f.step(DT, None);
            let now = turn(&f.draw(turned(1.2)));
            assert!((now - last - 0.1).abs() < 0.01, "{last} to {now}");
            last = now;
        }
        assert!(!f.fading());
        assert!((last - 1.2).abs() < 1e-4);
    }

    #[test]
    fn a_change_part_way_goes_on_from_there() {
        let mut f = ScreenFade::default();
        f.draw(turned(0.0));
        f.step(DT, Some(0.2));
        for _ in 0..5 {
            f.draw(turned(1.2));
            f.step(DT, None);
        }
        let half = turn(&f.draw(turned(1.2)));
        f.step(DT, Some(0.2));
        let next = turn(&f.draw(turned(0.0)));
        assert!((0.5..0.7).contains(&half));
        assert!((next - half).abs() < 0.1);
    }

    #[test]
    fn a_snap_and_an_unseen_change_do_not_fade() {
        let mut f = ScreenFade::default();
        f.draw(turned(0.0));
        f.step(DT, Some(0.0));
        assert!(!f.fading());
        // Not drawn for a while: nothing to fade from.
        for _ in 0..10 {
            f.step(DT, None);
        }
        f.step(DT, Some(0.2));
        assert!(!f.fading());
        assert!(!ScreenFade::default().fading());
    }
}
