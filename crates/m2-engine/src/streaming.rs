//! Which archive read starts next, as the 360's resource manager picks it.
//!
//! # Provenance
//!
//! From the 360 code: `ResMgr_StartReads` (0x82846768) walks the pending
//! read requests in list order and keeps one, replacing it with a later
//! request when:
//!
//! - none is kept yet, or the later one's priority value is lower (the
//!   block's 4-bit priority, [`m2_assets::wad::Block::priority`], copied in
//!   by `ReadReq_Init` 0x82849848); or
//! - (with the mode byte 0x8313418A clear, as it is in play) the later one
//!   is at the same quality level as the kept one, its block id is smaller,
//!   and its block id is above that of the last read started (+0x4C364).
//!
//! So reads go coarse tiers first (priority 0 is `_Q3`), and within a level
//! forward through the archive from the last read. The second test compares
//! levels, not priorities, and does not ask for an equal priority; it is
//! reproduced as the code has it. In the archives every block's priority is
//! 3 minus its level, so the two never disagree on the shipped data.
//!
//! **Not ported**: the byte and read-count budgets (+0x4C350, +0x4C358) and
//! the free-memory checks; the PC reads from disk with far more memory.

/// A pending read: its block's priority value, quality level and id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingRead {
    pub priority: u8,
    pub level: u8,
    pub block: u16,
}

/// The index in `pending` (in list order) of the read the 360 starts
/// next, after the read of block `last` (`None` before any, taken as 0:
/// the field's first value is not traced).
pub fn next_read(pending: &[PendingRead], last: Option<u16>) -> Option<usize> {
    let mut kept: Option<usize> = None;
    for (i, r) in pending.iter().enumerate() {
        let Some(k) = kept.map(|k| pending[k]) else {
            kept = Some(i);
            continue;
        };
        let forward = r.level == k.level && r.block < k.block && r.block > last.unwrap_or(0);
        if r.priority < k.priority || forward {
            kept = Some(i);
        }
    }
    kept
}

/// The order the 360 starts every read in `pending`, each removed once
/// started: [`next_read`] again and again.
pub fn read_order(pending: &[PendingRead]) -> Vec<usize> {
    let mut left: Vec<usize> = (0..pending.len()).collect();
    let mut order = Vec::with_capacity(left.len());
    let mut last = None;
    while !left.is_empty() {
        let reads: Vec<PendingRead> = left.iter().map(|&i| pending[i]).collect();
        let Some(n) = next_read(&reads, last) else {
            break;
        };
        let i = left.remove(n);
        last = Some(pending[i].block);
        order.push(i);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(priority: u8, block: u16) -> PendingRead {
        PendingRead {
            priority,
            level: 3 - priority,
            block,
        }
    }

    /// The lowest priority value goes first, whatever the list order.
    #[test]
    fn coarse_tiers_first() {
        let p = [read(2, 5), read(0, 40), read(1, 3)];
        assert_eq!(next_read(&p, None), Some(1));
        assert_eq!(read_order(&p), [1, 2, 0]);
    }

    /// Within a level, reads go forward through the archive from the last
    /// one started: the smallest block above it, then on.
    #[test]
    fn a_level_reads_forward_from_the_last_read() {
        let p = [read(0, 30), read(0, 10), read(0, 20), read(0, 25)];
        // After block 15: 20, the smallest above 15.
        assert_eq!(next_read(&p, Some(15)), Some(2));
        // Then 25, then 30; 10 (below the last) only once nothing above is
        // left, as the first kept read.
        let mut left = vec![p[0], p[1], p[3]];
        assert_eq!(left[next_read(&left, Some(20)).unwrap()].block, 25);
        left.remove(2);
        assert_eq!(left[next_read(&left, Some(25)).unwrap()].block, 30);
        left.remove(0);
        assert_eq!(next_read(&left, Some(30)), Some(0));
        // From the start: list order picks the first, then forward.
        assert_eq!(
            read_order(&p)
                .iter()
                .map(|&i| p[i].block)
                .collect::<Vec<_>>(),
            [10, 20, 25, 30]
        );
    }

    /// The forward test compares levels, not priorities: a later read at
    /// the kept one's level wins on block id even at a higher priority
    /// value (never so on the shipped data, where priority = 3 - level).
    #[test]
    fn the_forward_test_compares_levels() {
        let a = PendingRead {
            priority: 0,
            level: 3,
            block: 50,
        };
        let b = PendingRead {
            priority: 2,
            level: 3,
            block: 20,
        };
        assert_eq!(next_read(&[a, b], Some(10)), Some(1));
        assert_eq!(next_read(&[a, b], Some(30)), Some(0));
    }
}
