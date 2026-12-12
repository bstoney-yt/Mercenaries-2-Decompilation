//! The cue a sound event plays: the `Sounds` table's lookup by sound set,
//! event handle and parameter.
//!
//! Game code asks the sound system for a sound by posting an event naming
//! an object, a sound set, an event handle and a parameter
//! ([`crate::gun_sounds`] reads the same table for the guns). The cue is
//! the `SoundID` of a row of the `Sounds` table (`SoundSet`, `EventHandle`,
//! `Param`, `SoundID`).
//!
//! # Provenance
//!
//! From the 360 code (`SoundTable_FindCue` 0x8236CD40, called by the
//! event drain `SoundEvents_Drain` 0x8235EAA8): the table's row search
//! finds a row for the three keys, a row's [`ANY`] matching any key; the
//! row is then scored key by key, +1 for an exact match, 0 where the row
//! holds [`ANY`] and -3 for anything else. A score must be above 0, so a
//! row matched by wildcards alone gives nothing. The best of the two
//! tables' rows wins (the `Sounds` tables of `vz.wad` and `shell.wad`
//! hold the same rows, so one is read here; Inferred).
//!
//! The row search is the animation tables' (0x82411638): of the rows
//! (after row 0, the table's defaults) whose keys are each the one asked
//! for or [`ANY`], the one setting the most, ties to the first, as
//! [`m2_assets::animation_table::AnimationTable::best`] has it. Inferred:
//! that a wildcard asked for meets a row's wildcard as a match (+1).

use std::io::{Read, Seek};

use crate::assets::AssetSource;
use m2_assets::animation_table::{ANIMATION_TABLE_TYPE, ANY, AnimationTable};

use crate::gun_sounds::SOUNDS_TABLE;

/// The `Sounds` table's rows: `[SoundSet, EventHandle, Param, SoundID]`.
#[derive(Clone, Debug, Default)]
pub struct SoundTable {
    rows: Vec<[u32; 4]>,
}

/// A row key's score against the key asked for.
fn score(row: u32, asked: u32) -> i32 {
    if row == asked {
        1
    } else if row == ANY {
        0
    } else {
        -3
    }
}

impl SoundTable {
    pub fn from_rows(rows: impl IntoIterator<Item = [u32; 4]>) -> Self {
        Self {
            rows: rows.into_iter().collect(),
        }
    }

    /// From the parsed table; `None` if it lacks one of its columns.
    pub fn from_table(table: &AnimationTable) -> Option<Self> {
        let cols = [
            table.column("SoundSet")?,
            table.column("EventHandle")?,
            table.column("Param")?,
            table.column("SoundID")?,
        ];
        // Row 0 is the table's defaults, not a row the search reads.
        Some(Self::from_rows((1..table.rows()).filter_map(|r| {
            Some([
                table.cell(r, cols[0])?,
                table.cell(r, cols[1])?,
                table.cell(r, cols[2])?,
                table.cell(r, cols[3])?,
            ])
        })))
    }

    /// Reads the table from an archive holding it.
    pub fn from_source<R: Read + Seek>(source: &mut AssetSource<R>) -> Result<Self, String> {
        let data = source
            .asset(SOUNDS_TABLE, ANIMATION_TABLE_TYPE)
            .map_err(|e| e.to_string())?;
        let table = AnimationTable::parse(&data).map_err(|e| e.to_string())?;
        Self::from_table(&table).ok_or_else(|| "the Sounds table lacks a column".to_owned())
    }

    /// The rows `[SoundSet, EventHandle, Param, SoundID]`.
    pub fn rows(&self) -> &[[u32; 4]] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The cue sound set `set` plays for event `handle` with parameter
    /// `param` ([`ANY`] for "any set" or "any parameter"), as
    /// `SoundTable_FindCue` finds it; `None` for no row scoring above 0
    /// or a row naming no cue.
    pub fn find(&self, set: u32, handle: u32, param: u32) -> Option<u32> {
        let asked = [set, handle, param];
        let fits = |r: &[u32; 4]| (0..3).all(|k| r[k] == asked[k] || r[k] == ANY);
        // The fitting row setting the most keys, ties to the first (the
        // animation tables' row search, `AnimationTable::best`).
        let set_cells = |r: &[u32; 4]| (0..3).filter(|&k| r[k] != ANY).count();
        let mut row: Option<&[u32; 4]> = None;
        for r in self.rows.iter().filter(|r| fits(r)) {
            if row.is_none_or(|b| set_cells(r) > set_cells(b)) {
                row = Some(r);
            }
        }
        let row = row?;
        let total: i32 = (0..3).map(|k| score(row[k], asked[k])).sum();
        (total > 0 && row[3] != ANY && row[3] != 0).then_some(row[3])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SET: u32 = 0x68ec_ad2a;
    const RUN: u32 = 0x1000;
    const RUSTLE: u32 = 0x2000;
    const RELOAD: u32 = 0x3000;
    const DIRT: u32 = 0xbffd_e8f8;
    const RIFLE: u32 = 0x7473_fe68;

    fn table() -> SoundTable {
        SoundTable::from_rows([
            [SET, RUN, DIRT, 1],
            [SET, RUN, 0xaaaa, 2],
            [ANY, RUSTLE, ANY, 3],
            [ANY, RELOAD, RIFLE, 4],
            [ANY, ANY, 0xbbbb, 5],
            [SET, RUSTLE, ANY, 6],
        ])
    }

    #[test]
    fn a_cue_is_the_row_its_keys_score_above_nothing_for() {
        let t = table();
        // The set's footstep on its ground.
        assert_eq!(t.find(SET, RUN, DIRT), Some(1));
        assert_eq!(t.find(SET, RUN, 0xaaaa), Some(2));
        // A row matched by wildcards and its parameter alone scores 1.
        assert_eq!(t.find(SET, RUN, 0xbbbb), Some(5));
        // A ground it has no row for: nothing.
        assert_eq!(t.find(SET, RUN, 0xcccc), None);
        // No ground known (any parameter): the surface rows don't fit it.
        assert_eq!(t.find(SET, RUN, ANY), None);
        // Anyone's foley by the event alone; a set's own row before it.
        assert_eq!(t.find(SET, RUSTLE, ANY), Some(6));
        assert_eq!(t.find(ANY, RUSTLE, ANY), Some(3));
        // A reload by the weapon's set, and none for a weapon without.
        assert_eq!(t.find(SET, RELOAD, RIFLE), Some(4));
        assert_eq!(t.find(SET, RELOAD, ANY), None);
    }
}
