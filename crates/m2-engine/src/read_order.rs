//! Which streaming read starts next, as the 360's resource manager picks
//! ([`docs/fidelity/streaming.md`](../../../docs/fidelity/streaming.md)).
//!
//! **From the 360 code** (`ResMgr_StartReads` 0x82846768):
//! - While the bytes in flight are under the byte budget and fewer reads
//!   than the count cap are in flight, the pending read with the lowest
//!   priority value goes next.
//! - A tie goes to the read whose block is the first at or after the last
//!   one started, so reads go forward through the archive (mode byte
//!   0x8313418A clear).
//! - With reads already in flight, a read bigger than half of what the
//!   budget has left waits.
//!
//! **From the 360 code and samples:** the priority is the block's authored
//! `P` ([`m2_assets::wad::Block::priority`]), 3 minus its quality tier, so
//! the coarse tiers are read first.
//!
//! **Invented:** the caps' values (the PC reads from disk with far more
//! memory than the 360's heaps; [`Caps::default`]), and going back to the
//! archive's start when no read of the lowest priority lies after the last
//! one started.

use std::collections::HashMap;

use m2_assets::wad::WadIndex;

/// What decides a read's place: its block's priority, its quality level,
/// the block, and its decoded size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadKey {
    pub priority: u8,
    /// 0 (finest) to 3 (coarsest).
    pub level: u8,
    pub block: u32,
    pub bytes: u64,
}

impl ReadKey {
    /// A read the archive tables don't name: after every authored one.
    pub const UNKNOWN: Self = Self {
        priority: 15,
        level: 3,
        block: u32::MAX,
        bytes: 0,
    };
}

/// The limits on reads in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    pub reads: usize,
    pub bytes: u64,
}

impl Default for Caps {
    /// Six reads (the port's count before this) and 64 MB (invented).
    fn default() -> Self {
        Self {
            reads: 6,
            bytes: 64 << 20,
        }
    }
}

/// The read keys of every asset, by (name hash, type hash): for the block
/// the port reads it from, the lowest-numbered block holding it
/// ([`crate::assets::AssetSource::asset`]). Which level the 360 asks for
/// beyond level 3 is not traced, so that choice is the port's.
pub fn keys(index: &WadIndex) -> HashMap<(u32, u32), ReadKey> {
    let blocks = index.blocks();
    let mut out: HashMap<(u32, u32), ReadKey> = HashMap::new();
    for a in index.assets() {
        let ty = index.type_hash(a);
        let Some((level, b)) = (0..4)
            .filter_map(|l| a.level_block(l).map(|b| (l as u8, u32::from(b))))
            .min_by_key(|&(_, b)| b)
        else {
            continue;
        };
        let Some(block) = blocks.get(b as usize) else {
            continue;
        };
        let key = ReadKey {
            priority: block.priority(),
            level,
            block: b,
            bytes: block.decoded_len(),
        };
        out.entry((a.name_hash, ty))
            .and_modify(|k| {
                if key.block < k.block {
                    *k = key;
                }
            })
            .or_insert(key);
    }
    out
}

/// How a tie in priority is broken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tie {
    /// Forward through the archive from the last read started (the 360).
    Archive,
    /// The first in the pending list's own order.
    Listed,
}

/// The order reads start in, across frames.
#[derive(Clone, Debug, Default)]
pub struct ReadOrder {
    /// The block of the last read started (`+0x4C364`).
    last_block: Option<u32>,
}

impl ReadOrder {
    /// Takes the reads to start this frame out of `pending`, in order,
    /// with `in_flight` reads of `in_flight_bytes` already going. With
    /// [`Tie::Archive`] a tie in priority goes forward through the
    /// archive, as the 360's; with [`Tie::Listed`], to the first in
    /// `pending`'s own order (invented: the port lists them nearest first).
    pub fn start<T>(
        &mut self,
        pending: &mut Vec<(ReadKey, T)>,
        mut in_flight: usize,
        mut in_flight_bytes: u64,
        caps: Caps,
        tie: Tie,
    ) -> Vec<(ReadKey, T)> {
        let mut started = Vec::new();
        while in_flight < caps.reads && in_flight_bytes < caps.bytes && !pending.is_empty() {
            let Some(best) = pending.iter().map(|(k, _)| k.priority).min() else {
                break;
            };
            let after = self.last_block.unwrap_or(0);
            let pick = |from: u32| {
                pending
                    .iter()
                    .enumerate()
                    .filter(|(_, (k, _))| k.priority == best && k.block >= from)
                    .min_by_key(|(_, (k, _))| k.block)
                    .map(|(i, _)| i)
            };
            let listed = || pending.iter().position(|(k, _)| k.priority == best);
            let found = match tie {
                Tie::Archive => pick(after).or_else(|| pick(0)),
                Tie::Listed => listed(),
            };
            let Some(i) = found else {
                break;
            };
            let bytes = pending[i].0.bytes;
            if in_flight > 0 && bytes > (caps.bytes - in_flight_bytes) / 2 {
                break;
            }
            let (key, item) = pending.remove(i);
            self.last_block = Some(key.block);
            in_flight += 1;
            in_flight_bytes += bytes;
            started.push((key, item));
        }
        started
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(priority: u8, block: u32, bytes: u64) -> ReadKey {
        ReadKey {
            priority,
            level: 3 - priority.min(3),
            block,
            bytes,
        }
    }

    fn names(started: &[(ReadKey, &'static str)]) -> Vec<&'static str> {
        started.iter().map(|(_, n)| *n).collect()
    }

    #[test]
    fn coarse_tiers_first_then_forward_through_the_archive() {
        let mut pending = vec![
            (key(3, 10, 1), "fine near"),
            (key(0, 50, 1), "coarse b"),
            (key(0, 20, 1), "coarse a"),
            (key(1, 5, 1), "q2"),
        ];
        let mut order = ReadOrder::default();
        let caps = Caps {
            reads: 10,
            bytes: 1 << 20,
        };
        let s = order.start(&mut pending, 0, 0, caps, Tie::Archive);
        assert_eq!(names(&s), ["coarse a", "coarse b", "q2", "fine near"]);
    }

    #[test]
    fn a_tie_goes_to_the_first_block_after_the_last_started_and_wraps() {
        let mut order = ReadOrder::default();
        let caps = Caps {
            reads: 1,
            bytes: 1 << 20,
        };
        let mut pending = vec![(key(0, 40, 1), "forty")];
        assert_eq!(
            names(&order.start(&mut pending, 0, 0, caps, Tie::Archive)),
            ["forty"]
        );
        let mut pending = vec![(key(0, 10, 1), "ten"), (key(0, 60, 1), "sixty")];
        // Forward from 40: 60 before 10.
        assert_eq!(
            names(&order.start(&mut pending, 0, 0, caps, Tie::Archive)),
            ["sixty"]
        );
        // Nothing after 60: back to the start.
        assert_eq!(
            names(&order.start(&mut pending, 0, 0, caps, Tie::Archive)),
            ["ten"]
        );
    }

    #[test]
    fn the_caps_hold_and_a_big_read_waits_while_others_are_in_flight() {
        let mut order = ReadOrder::default();
        let caps = Caps {
            reads: 2,
            bytes: 100,
        };
        let mut pending = vec![
            (key(0, 1, 10), "a"),
            (key(0, 2, 10), "b"),
            (key(0, 3, 10), "c"),
        ];
        assert_eq!(
            names(&order.start(&mut pending, 0, 0, caps, Tie::Archive)),
            ["a", "b"]
        );
        assert_eq!(pending.len(), 1);
        // 40 left of the budget: a read over 20 waits behind one in flight.
        let mut pending = vec![(key(0, 4, 30), "big")];
        assert!(
            order
                .start(&mut pending, 1, 60, caps, Tie::Archive)
                .is_empty()
        );
        // Alone, it goes.
        assert_eq!(
            names(&order.start(&mut pending, 0, 60, caps, Tie::Archive)),
            ["big"]
        );
        // Over the byte budget: nothing more.
        let mut pending = vec![(key(0, 5, 1), "small")];
        assert!(
            order
                .start(&mut pending, 1, 100, caps, Tie::Archive)
                .is_empty()
        );
    }

    #[test]
    fn listed_ties_keep_the_lists_order_within_a_priority() {
        let mut order = ReadOrder::default();
        let caps = Caps {
            reads: 10,
            bytes: 1 << 20,
        };
        // Nearest first as listed; the coarse tier still goes first.
        let mut pending = vec![
            (key(3, 1, 1), "fine near"),
            (key(0, 90, 1), "coarse near"),
            (key(0, 10, 1), "coarse far"),
        ];
        let s = order.start(&mut pending, 0, 0, caps, Tie::Listed);
        assert_eq!(names(&s), ["coarse near", "coarse far", "fine near"]);
    }
}
