//! Chatter tables: which lines a kind of person may bark for each event.
//!
//! `vz.wad` holds 22 of them (asset type `fa0b8dbc`); a template's
//! `ChatterSet` component names the one its people use (VZ soldiers,
//! civilians of each sort, each hero, ...). Each is a `UCFX` container
//! whose `data` section is a list of sets:
//!
//! ```text
//! data:
//! 0x00  u32  version (1, 2 or 3)
//! 0x04  u32  set count
//! then each set:
//!       u32 x 6  keys: the event (a chatter event's hash), then five
//!                tests of the target and others by word hash
//!                (0x27DE7135 where a key is not used)
//!       u32      line count
//!       then each line, 24 bytes (28 in version 3):
//!       u32  line id (a cue of the speaker's voice set)
//!       f32  weight
//!       u32 x 3  mission gates A, B, C (mission name hashes, 0 for none)
//!       u32  flags (bit 0x10: may be chosen)
//!       f32  a second value (version 3 only; 100 otherwise)
//! ```
//!
//! # Provenance
//!
//! From the 360 code: `ChatterTable_ReadChunks` (0x821AD130) reads every
//! `data` section; `ChatterTable_Read` (0x821ACED0) a version word of 1 to
//! 3, a set count and the sets; `ChatterTable_ReadSet` (0x821ACB00) six
//! key words, each mapped through its own enum table, a line count and
//! the lines (id, weight, three mission hashes, flags, and a second float
//! in version 3). From samples: all 22 tables of a legally installed copy
//! parse to their end; the unused-key word is the one that fills unused
//! keys there. No bytes from the archives are committed.

use crate::bytes::{OutOfBounds, Reader};
use crate::ucfx::{Ucfx, UcfxError};

/// Asset type hash of chatter tables.
pub const CHATTER_TABLE_TYPE: u32 = 0xfa0b_8dbc;
/// The word that fills a set's unused keys (from samples).
pub const NO_KEY: u32 = 0x27de_7135;
/// A line's flag: it may be chosen (`ChatterSet_PickLine` 0x821AC400).
pub const LINE_ENABLED: u32 = 0x10;

#[derive(Debug, thiserror::Error)]
pub enum ChatterError {
    #[error("container: {0}")]
    Ucfx(#[from] UcfxError),
    #[error("truncated: needed {len} bytes at {offset:#x}")]
    Truncated { offset: usize, len: usize },
    #[error("no data section")]
    NoData,
    #[error("unknown version {0}")]
    Version(u32),
}

impl From<OutOfBounds> for ChatterError {
    fn from(e: OutOfBounds) -> Self {
        Self::Truncated {
            offset: e.offset,
            len: e.len,
        }
    }
}

/// One line of a set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChatterLine {
    /// The cue it plays in the speaker's voice set.
    pub id: u32,
    pub weight: f32,
    /// Mission gates: after A, during B, until C (0: none).
    pub missions: [u32; 3],
    pub flags: u32,
    /// Version 3's second value (100 otherwise); what it does is open.
    pub second: f32,
}

impl ChatterLine {
    /// Whether it may be chosen at all (its flag 0x10).
    pub fn enabled(&self) -> bool {
        self.flags & LINE_ENABLED != 0
    }
}

/// One set: an event, five more keys, its lines.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatterSet {
    /// The six keys as stored; the first is the event.
    pub keys: [u32; 6],
    pub lines: Vec<ChatterLine>,
}

impl ChatterSet {
    /// The chatter event it answers.
    pub fn event(&self) -> u32 {
        self.keys[0]
    }

    /// Its other keys that are used, by place (1 to 5).
    pub fn tests(&self) -> impl Iterator<Item = (usize, u32)> + '_ {
        self.keys
            .iter()
            .copied()
            .enumerate()
            .skip(1)
            .filter(|&(_, k)| k != NO_KEY && k != 0)
    }
}

/// A chatter table.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatterTable {
    pub version: u32,
    pub sets: Vec<ChatterSet>,
}

impl ChatterTable {
    /// Parses a chatter table asset.
    pub fn parse(asset: &[u8]) -> Result<Self, ChatterError> {
        let data = Ucfx::parse(asset)?
            .top_level(*b"data")
            .ok_or(ChatterError::NoData)?;
        Self::parse_data(data)
    }

    /// Parses its `data` section.
    pub fn parse_data(data: &[u8]) -> Result<Self, ChatterError> {
        let mut r = Reader::at(data, 0);
        let version = r.u32()?;
        if !(1..=3).contains(&version) {
            return Err(ChatterError::Version(version));
        }
        let count = r.u32()? as usize;
        let f32_at = |r: &mut Reader<'_>| r.u32().map(f32::from_bits);
        let mut sets = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let mut keys = [0u32; 6];
            for k in &mut keys {
                *k = r.u32()?;
            }
            let n = r.u32()? as usize;
            let mut lines = Vec::with_capacity(n.min(1024));
            for _ in 0..n {
                let id = r.u32()?;
                let weight = f32_at(&mut r)?;
                let missions = [r.u32()?, r.u32()?, r.u32()?];
                let flags = r.u32()?;
                let second = if version > 2 { f32_at(&mut r)? } else { 100.0 };
                lines.push(ChatterLine {
                    id,
                    weight,
                    missions,
                    flags,
                    second,
                });
            }
            sets.push(ChatterSet { keys, lines });
        }
        Ok(Self { version, sets })
    }

    /// Its sets for `event`, in table order.
    pub fn sets_for(&self, event: u32) -> impl Iterator<Item = &ChatterSet> + '_ {
        self.sets.iter().filter(move |s| s.event() == event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|x| x.to_le_bytes()).collect()
    }

    // 0x821ACED0 / 0x821ACB00: version, sets of six keys and lines; the
    // second float only in version 3.
    #[test]
    fn it_reads_sets_and_lines_by_version() {
        let half = 0.5f32.to_bits();
        let v3 = words(&[
            3,
            1,
            0xb4da_003b,
            NO_KEY,
            NO_KEY,
            0x1234,
            NO_KEY,
            NO_KEY,
            1,
            0xd065_bc30,
            half,
            0,
            0,
            0,
            0x19,
            100f32.to_bits(),
        ]);
        let t = ChatterTable::parse_data(&v3).unwrap();
        assert_eq!(t.sets.len(), 1);
        let s = &t.sets[0];
        assert_eq!(s.event(), 0xb4da_003b);
        assert_eq!(s.tests().collect::<Vec<_>>(), [(3, 0x1234)]);
        assert_eq!(s.lines[0].id, 0xd065_bc30);
        assert!(s.lines[0].enabled() && s.lines[0].weight == 0.5);
        assert_eq!(t.sets_for(0xb4da_003b).count(), 1);
        let v2 = words(&[2, 1, 7, 0, 0, 0, 0, 0, 1, 9, half, 0, 0, 0, 0]);
        let t = ChatterTable::parse_data(&v2).unwrap();
        assert!(!t.sets[0].lines[0].enabled() && t.sets[0].lines[0].second == 100.0);
        assert!(ChatterTable::parse_data(&words(&[4, 0])).is_err());
        assert!(ChatterTable::parse_data(&words(&[3, 1, 1])).is_err());
    }
}
