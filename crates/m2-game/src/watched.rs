//! Object values whose writes are noted, so that the hibernation list
//! ([`crate::api::ScriptWorld::update_hibernation`]) hears of every object
//! that moved, woke, slept, got into a vehicle or had its distance set
//! without going over all of them each update.
//!
//! From the 360 code: the hibernation grid (set up by 0x82279480, scanned
//! each frame by the job 0x8285B958 over every block in use) keeps each
//! placed object's position packed in its cell; an object that moves is
//! taken out (0x8227B030) and put back. Here a [`Watched`] value tells its
//! world when it is written to, by way of [`touched`], and the world looks
//! at that object again at its next update.

use std::cell::RefCell;
use std::ops::{Deref, DerefMut};

thread_local! {
    /// The `(world, guid)` tags of the values written to since their
    /// worlds last asked ([`touched`]).
    static TOUCHED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

/// A value whose writes (through [`DerefMut`]) are noted for the world
/// that owns the object. Reads go through [`Deref`]: `*o.position` for the
/// value, `o.position[0]` and `o.vehicle.is_some()` as before.
#[derive(Clone, Copy, Debug, Default)]
pub struct Watched<T> {
    value: T,
    /// `(world << 32) | guid` once its object is in a world; 0 before.
    tag: u64,
    /// Noted since its world last looked: noted once only until then.
    noted: bool,
}

impl<T> Watched<T> {
    /// `value`, not yet in a world.
    pub const fn new(value: T) -> Self {
        Self {
            value,
            tag: 0,
            noted: false,
        }
    }

    /// Sets `value` (as `*w = value` does).
    pub fn set(&mut self, value: T) {
        **self = value;
    }

    /// Ties it to object `guid` of world `world`: writes from now on are
    /// noted for that world.
    pub(crate) fn tie(&mut self, world: u32, guid: u32) {
        self.tag = (u64::from(world) << 32) | u64::from(guid);
        self.noted = false;
    }
}

impl<T: PartialEq> PartialEq for Watched<T> {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

/// `o.vehicle == Some(v)` asks of the value.
impl<T: PartialEq> PartialEq<T> for Watched<T> {
    fn eq(&self, other: &T) -> bool {
        self.value == *other
    }
}

impl From<Watched<[f32; 3]>> for m2_math::glam::Vec3 {
    fn from(w: Watched<[f32; 3]>) -> Self {
        Self::from(w.value)
    }
}

impl<T> From<T> for Watched<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl<T> Deref for Watched<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Watched<T> {
    fn deref_mut(&mut self) -> &mut T {
        if self.tag != 0 && !std::mem::replace(&mut self.noted, true) {
            TOUCHED.with_borrow_mut(|t| t.push(self.tag));
        }
        &mut self.value
    }
}

/// The objects of world `world` whose watched values were written to since
/// the last call (possibly some twice), leaving other worlds' notes.
pub(crate) fn touched(world: u32) -> Vec<u32> {
    TOUCHED.with_borrow_mut(|t| {
        let mut mine = Vec::new();
        t.retain(|&tag| {
            if (tag >> 32) as u32 == world {
                mine.push(tag as u32);
                false
            } else {
                true
            }
        });
        mine
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_are_noted_once_for_their_world_until_looked_at_again() {
        let mut a = Watched::new([1.0f32, 2.0, 3.0]);
        a[0] = 5.0;
        assert!(touched(7).is_empty(), "not in a world yet");
        a.tie(7, 42);
        let mut b = Watched::new(false);
        b.tie(8, 9);
        assert_eq!(a[1], 2.0);
        assert!(touched(7).is_empty(), "a read is no write");
        a[2] = 1.0;
        a.set([0.0; 3]);
        *b = true;
        assert_eq!(touched(7), [42]);
        a[0] = 1.0;
        assert!(touched(7).is_empty(), "noted already");
        a.tie(7, 42);
        a[0] = 2.0;
        assert_eq!(touched(7), [42]);
        assert_eq!(touched(8), [9]);
        assert_eq!(*a, [2.0, 0.0, 0.0]);
    }
}
