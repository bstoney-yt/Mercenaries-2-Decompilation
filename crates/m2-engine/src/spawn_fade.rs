//! A new vehicle comes up over three quarters of a second, its riders
//! with it (docs/fidelity/road-routes.md).
//!
//! From the 360 code: a spawn can ask for it (bit 2 of `Template_Spawn`
//! 0x82409B38's flags, kept in the object's byte +0x1B). Road traffic
//! (0x8226C2F0), the live spawners (0x82243CA0, 0x82244D40) and the
//! scripts' helicopter waves (0x8223AB38) ask; the layers' own vehicles,
//! the pursuit's (0x82239AD0) and the scripts' other spawns (0x82336790,
//! 0x82336E58) do not. Each time such a vehicle's model is made (0x823FCB98)
//! it starts at opacity 0 and `SpawnFade_Start` 0x82261BF0 takes one of 128
//! places; `SpawnFade_Update` 0x82261F28 counts its time down each frame,
//! the vehicle's opacity the share of it gone, its riders' that squared once
//! over one half and none before. It is over when the time is up, when she
//! rides the vehicle, or when its model is gone (0x82261E80).
//!
//! That the object still asks when its model is made again on waking is
//! inferred: nothing was found that clears the bit. Not reproduced: with
//! all 128 places taken the 360 leaves the model at opacity 0; here it
//! comes up whole.

use std::collections::{HashMap, HashSet};

/// How long a vehicle takes to come up, seconds (0x820CAF1C).
pub const SECONDS: f32 = 0.75;
/// The most coming up at once.
pub const MOST: usize = 128;
/// The vehicle's opacity its riders are not drawn up to (0x820D9EDC).
pub const RIDERS_FROM: f32 = 0.5;

/// How a vehicle coming up stands, for [`SpawnFades::step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Its model is up but it has no place in the world yet: it waits.
    Waiting,
    /// In the world.
    Placed,
    /// She rides it: it is whole at once.
    Hers,
    /// Its model, or the vehicle, is gone.
    Gone,
}

/// The vehicles coming up, by their slot in the scene.
#[derive(Debug, Default)]
pub struct SpawnFades {
    /// The objects whose spawn asked for it.
    asked: HashSet<u32>,
    /// The seconds each has left.
    left: HashMap<usize, f32>,
}

impl SpawnFades {
    /// Object `id` is spawned to come up so.
    pub fn ask(&mut self, id: u32) {
        self.asked.insert(id);
    }

    /// The model of the vehicle in `slot`, object `id`, was made.
    pub fn model_up(&mut self, slot: usize, id: Option<u32>) {
        self.left.remove(&slot);
        if id.is_some_and(|id| self.asked.contains(&id)) && self.left.len() < MOST {
            self.left.insert(slot, SECONDS);
        }
    }

    /// `dt` seconds pass, each vehicle standing as `standing` says.
    pub fn step(&mut self, dt: f32, standing: impl Fn(usize) -> Standing) {
        self.left.retain(|&slot, left| match standing(slot) {
            Standing::Waiting => true,
            Standing::Hers | Standing::Gone => false,
            Standing::Placed if dt > *left => false,
            Standing::Placed => {
                *left -= dt;
                true
            }
        });
    }

    /// The opacity of the vehicle in `slot`.
    pub fn vehicle(&self, slot: usize) -> f32 {
        self.left
            .get(&slot)
            .map_or(1.0, |left| 1.0 - left / SECONDS)
    }

    /// The opacity of its riders.
    pub fn riders(&self, slot: usize) -> f32 {
        let p = self.vehicle(slot);
        if p > RIDERS_FROM { p * p } else { 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: u32 = 0xf200_0001;

    fn up() -> SpawnFades {
        let mut f = SpawnFades::default();
        f.ask(ID);
        f.model_up(3, Some(ID));
        f
    }

    #[test]
    fn a_vehicle_comes_up_evenly_and_its_riders_by_the_square_past_half() {
        let mut f = up();
        assert_eq!((f.vehicle(3), f.riders(3)), (0.0, 0.0));
        // Eighths of the time, exact in binary.
        let mut seen = Vec::new();
        for _ in 0..8 {
            f.step(SECONDS / 8.0, |_| Standing::Placed);
            seen.push((f.vehicle(3), f.riders(3)));
        }
        let want = [
            (0.125, 0.0),
            (0.25, 0.0),
            (0.375, 0.0),
            (0.5, 0.0),
            (0.625, 0.625 * 0.625),
            (0.75, 0.75 * 0.75),
            (0.875, 0.875 * 0.875),
            (1.0, 1.0),
        ];
        assert_eq!(seen, want);
        f.step(0.01, |_| Standing::Placed);
        assert!(f.left.is_empty());
    }

    #[test]
    fn it_waits_for_its_place_and_ends_when_she_boards_or_it_goes() {
        let mut f = up();
        f.step(10.0, |_| Standing::Waiting);
        assert_eq!(f.vehicle(3), 0.0);
        f.step(0.1, |_| Standing::Placed);
        f.step(0.1, |_| Standing::Hers);
        assert_eq!((f.vehicle(3), f.riders(3)), (1.0, 1.0));
        // Woken again it comes up again.
        f.model_up(3, Some(ID));
        assert_eq!(f.vehicle(3), 0.0);
        f.step(0.1, |_| Standing::Gone);
        assert_eq!(f.vehicle(3), 1.0);
    }

    #[test]
    fn only_one_that_asked_and_finds_a_place_fades() {
        let mut f = up();
        // Another vehicle in its slot that did not ask, and one of no
        // object at all.
        f.model_up(3, Some(7));
        assert_eq!(f.vehicle(3), 1.0);
        f.model_up(3, None);
        assert_eq!((f.vehicle(3), f.riders(3)), (1.0, 1.0));
        for slot in 0..MOST + 1 {
            f.model_up(slot, Some(ID));
        }
        assert_eq!(f.vehicle(MOST - 1), 0.0);
        assert_eq!(f.vehicle(MOST), 1.0, "no place left: whole");
    }
}
