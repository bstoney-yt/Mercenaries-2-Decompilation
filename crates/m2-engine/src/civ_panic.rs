//! Civilian panic: what frightens a civilian, how long they run, and how
//! the fright spreads. Pure rules; `m2-alpha`'s people carry them out.
//!
//! From the 360 code (the research thread's civilians map; addresses in
//! `docs/fidelity/civilians.md`):
//!
//! - **Causes.** A shot or an impact within [`SHOT_REACH`] frightens them
//!   by force; after a forced fright, unforced alerts are ignored for
//!   [`FORCED_BLOCK`] seconds. Damage over [`DAMAGE_LEAST`] frightens
//!   those within [`damage_reach`] of it. A collapsing object frightens
//!   those within its size. Her vehicle at [`CAR_SPEED`] or more passing
//!   within [`CAR_NEAR`] frightens them, checked every [`CAR_EVERY`].
//! - **Fleeing.** One flagged to panic flees with a [`FLEE_CHANCE`] chance
//!   at each choice their brain makes. A flee lasts [`flee_seconds`],
//!   spreads panic to others within [`SPREAD`], and makes those within
//!   [`WATCH_REACH`] watch for [`watch_seconds`].
//! - **Running.** `RunInPanic` runs [`RUN_FIRST`] on entry, then legs of
//!   [`RUN_LEG`]. `RunInDir` goes square to the threat's motion,
//!   [`DIR_RUN`] metres for [`DIR_SECONDS`]. `Cower` lasts
//!   [`COWER_SECONDS`], with [`COWER_BLOCK`] before it may start again.
//! - **A slow bump** by a vehicle (under [`BUMP_SPEED`], under
//!   [`BUMP_DAMAGE`]) makes them settle or step aside rather than flee.
//! - **Playing dead.** The `FakeDead` meter is [`fake_dead_meter`]; a
//!   civilian casualty goes to the scripts (`ResolveCivCasualty`) with her
//!   as the attacker; down [`DOWN_MOST`] at most, then panic.
//! - **The crowd cue** to the scripts' queue at a crowd panic share of
//!   [`CROWD_CUES`], no closer than [`CROWD_GAP`] apart.

/// A shot or impact frightens civilians within this, metres.
pub const SHOT_REACH: f32 = 20.0;
/// After a forced fright, unforced alerts are ignored this long, seconds.
pub const FORCED_BLOCK: f32 = 10.0;
/// Damage over this frightens those near it.
pub const DAMAGE_LEAST: f32 = 5.0;
/// Her vehicle frightens them passing this near, metres, at this speed or
/// more, m/s, checked this often, seconds.
pub const CAR_NEAR: f32 = 2.0;
pub const CAR_SPEED: f32 = 10.0;
pub const CAR_EVERY: f32 = 0.5;
/// The chance a frightened civilian flees at each of their brain's
/// choices.
pub const FLEE_CHANCE: f32 = 0.6;
/// A flee spreads panic within this, and sets watchers within that,
/// metres.
pub const SPREAD: f32 = 10.0;
pub const WATCH_REACH: f32 = 30.0;
/// `RunInPanic`: the first run and each leg after, metres.
pub const RUN_FIRST: f32 = 50.0;
pub const RUN_LEG: f32 = 30.0;
/// `RunInDir`: how far and how long.
pub const DIR_RUN: f32 = 10.0;
pub const DIR_SECONDS: f32 = 2.0;
/// `Cower`: how long, and how long before it may start again.
pub const COWER_SECONDS: f32 = 10.0;
pub const COWER_BLOCK: f32 = 8.0;
/// A vehicle's bump under this speed (m/s) and damage is slow.
pub const BUMP_SPEED: f32 = 1.0;
pub const BUMP_DAMAGE: f32 = 2.0;
/// Most seconds a casualty lies down before panicking.
pub const DOWN_MOST: f32 = 5.0;
/// The crowd's panic shares at which the scripts get a cue, and the
/// least gap between cues, seconds.
pub const CROWD_CUES: [f32; 2] = [0.2, 0.4];
pub const CROWD_GAP: f32 = 2.0;

/// The camera's cone a fleeing civilian is seen in, degrees across
/// (about 36).
pub const VIEW_CONE_DEGREES: f32 = 36.0;
/// A flee ends once she has seen them without a break longer than this,
/// by view level 0 to 3, seconds (0x82301500).
pub const SEEN_LIMIT: [f32; 4] = [2.0, 5.0, 10.0, 15.0];
/// A flee ends once it has run longer than this, by view level.
pub const RUN_CAP: [f32; 4] = [10.0, 10.0, 30.0, 999.0];

/// How near damage of `damage` frightens civilians, metres: a tenth of
/// it, held to 3..15. None for damage of [`DAMAGE_LEAST`] or less.
pub fn damage_reach(damage: f32) -> Option<f32> {
    (damage > DAMAGE_LEAST).then(|| (damage * 0.1).clamp(3.0, 15.0))
}

/// Whether her vehicle going `speed` m/s `distance` metres off frightens
/// them.
pub fn car_frightens(speed: f32, distance: f32) -> bool {
    speed >= CAR_SPEED && distance < CAR_NEAR
}

/// How long a flee lasts, seconds, for a uniform pick `r` in 0..1: 25
/// plus up to 10.
pub fn flee_seconds(r: f32) -> f32 {
    25.0 + 10.0 * r.clamp(0.0, 1.0)
}

/// How long a watcher watches, seconds, for a uniform pick `r`: 4 to 6.
pub fn watch_seconds(r: f32) -> f32 {
    4.0 + 2.0 * r.clamp(0.0, 1.0)
}

/// How well she sees them: 3 within 7 m, 2 within 20, 1 within 40, else
/// 0; one more inside the camera's cone (about 36 degrees).
pub fn view_level(distance: f32, in_cone: bool) -> usize {
    let base = if distance < 7.0 {
        3
    } else if distance < 20.0 {
        2
    } else if distance < 40.0 {
        1
    } else {
        0
    };
    base + usize::from(in_cone)
}

/// The `FakeDead` meter: their health, but at least 40.
pub fn fake_dead_meter(health: f32) -> f32 {
    health.max(40.0)
}

/// Whether the crowd's panic share going from `was` to `now` crosses one
/// of [`CROWD_CUES`], `since` seconds after the last cue.
pub fn crowd_cue(was: f32, now: f32, since: f32) -> bool {
    since >= CROWD_GAP && CROWD_CUES.iter().any(|&c| was < c && now >= c)
}

/// The way `RunInDir` runs: square to the threat's motion `motion`
/// (level), on the side away from it; `from_threat` is the way from the
/// threat to them.
pub fn run_in_dir(motion: [f32; 2], from_threat: [f32; 2]) -> [f32; 2] {
    let len = (motion[0] * motion[0] + motion[1] * motion[1]).sqrt();
    if len < 1e-4 {
        let l = (from_threat[0].powi(2) + from_threat[1].powi(2))
            .sqrt()
            .max(1e-4);
        return [from_threat[0] / l, from_threat[1] / l];
    }
    let side = [-motion[1] / len, motion[0] / len];
    if side[0] * from_threat[0] + side[1] * from_threat[1] >= 0.0 {
        side
    } else {
        [-side[0], -side[1]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_causes_have_the_360s_reaches() {
        assert_eq!(damage_reach(5.0), None);
        assert_eq!(damage_reach(10.0), Some(3.0));
        assert_eq!(damage_reach(80.0), Some(8.0));
        assert_eq!(damage_reach(500.0), Some(15.0));
        assert!(car_frightens(10.0, 1.9));
        assert!(!car_frightens(9.9, 1.0));
        assert!(!car_frightens(20.0, 2.0));
    }

    #[test]
    fn flees_last_25_to_35_s_and_view_levels_count_distance_and_cone() {
        assert_eq!((flee_seconds(0.0), flee_seconds(1.0)), (25.0, 35.0));
        assert_eq!((watch_seconds(0.0), watch_seconds(1.0)), (4.0, 6.0));
        assert_eq!(view_level(5.0, false), 3);
        assert_eq!(view_level(5.0, true), 4);
        assert_eq!(view_level(19.0, false), 2);
        assert_eq!(view_level(39.0, true), 2);
        assert_eq!(view_level(41.0, false), 0);
        assert_eq!(fake_dead_meter(25.0), 40.0);
        assert_eq!(fake_dead_meter(100.0), 100.0);
    }

    #[test]
    fn the_crowd_cue_comes_at_its_shares_two_seconds_apart() {
        assert!(crowd_cue(0.1, 0.25, 5.0));
        assert!(!crowd_cue(0.1, 0.25, 1.0));
        assert!(crowd_cue(0.3, 0.4, 2.0));
        assert!(!crowd_cue(0.25, 0.3, 5.0));
        let d = run_in_dir([1.0, 0.0], [0.0, -3.0]);
        assert!((d[0]).abs() < 1e-6 && (d[1] + 1.0).abs() < 1e-6);
    }
}
