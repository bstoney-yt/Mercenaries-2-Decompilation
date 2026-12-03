//! The music's markers (`MusicMarkers`, type 0xE8DF4D87): for each music
//! stream, where a crossfade may enter it and where it may leave it.
//!
//! Layout, as the 360's lookups read it (`MusicMarkers_NextExit`
//! 0x8282EB38, `MusicMarkers_PickEntry` 0x8282ED68) and checked against
//! the data (62 of the 68 cue keys are music stream hashes):
//!
//! - the `data` chunk `T` starts 0x14 past its tag: `T+4` the cue count,
//!   `T+8` the base the cue offsets count from, `T+0xC` the offset (from
//!   `T`) of the cue offsets, one word a cue;
//! - a cue `C`: `+0` its key (the music stream's hash), `+4` its entry
//!   markers' count, `+8` its exit markers', `+0xC` and `+0x10` their
//!   offsets from `C`;
//! - a marker, 12 bytes: its name hash, its number, its time (seconds).

/// The markers' asset type.
pub const MUSIC_MARKERS_TYPE: u32 = 0xe8df_4d87;

/// A marker in a stream.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marker {
    pub name: u32,
    pub number: u32,
    pub time: f32,
}

/// One stream's markers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CueMarkers {
    pub key: u32,
    pub entries: Vec<Marker>,
    pub exits: Vec<Marker>,
}

/// Every stream's markers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MusicMarkers {
    pub cues: Vec<CueMarkers>,
}

fn word(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl MusicMarkers {
    pub fn parse(data: &[u8]) -> Option<Self> {
        let t = data.windows(4).position(|w| w == b"data")? + 0x14;
        let count = word(data, t + 4)? as usize;
        let base = word(data, t + 8)? as usize;
        let offsets = t + word(data, t + 0xc)? as usize;
        if count > 4096 {
            return None;
        }
        let markers = |at: usize, n: usize| -> Option<Vec<Marker>> {
            (0..n)
                .map(|k| {
                    let m = at + 12 * k;
                    Some(Marker {
                        name: word(data, m)?,
                        number: word(data, m + 4)?,
                        time: f32::from_bits(word(data, m + 8)?),
                    })
                })
                .collect()
        };
        let cues = (0..count)
            .map(|i| {
                let c = t + base + word(data, offsets + 4 * i)? as usize;
                let (ne, nx) = (word(data, c + 4)? as usize, word(data, c + 8)? as usize);
                if ne > 4096 || nx > 4096 {
                    return None;
                }
                Some(CueMarkers {
                    key: word(data, c)?,
                    entries: markers(c + word(data, c + 0xc)? as usize, ne)?,
                    exits: markers(c + word(data, c + 0x10)? as usize, nx)?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { cues })
    }

    pub fn of(&self, key: u32) -> Option<&CueMarkers> {
        self.cues.iter().find(|c| c.key == key)
    }
}

impl CueMarkers {
    /// The exit after `position` (0x8282EB38): the exit marker that ends
    /// the stretch between two exit markers `position` lies in; none past
    /// the last.
    pub fn next_exit(&self, position: f32) -> Option<Marker> {
        self.exits
            .windows(2)
            .find(|w| w[0].time <= position && position <= w[1].time)
            .map(|w| w[1])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset() -> Vec<u8> {
        let mut d = vec![0u8; 0x14];
        d.extend_from_slice(b"data");
        d.resize(0x28, 0);
        // T: magic, count 1, base 0x10, offsets at 0x40 (after the cue).
        for w in [0xcccc_cc1du32, 1, 0x10, 0x10 + 0x14 + 24 + 36] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        // The cue at T + 0x10: key, 2 entries, 3 exits, their offsets.
        for w in [0xabcdu32, 2, 3, 0x14, 0x14 + 24] {
            d.extend_from_slice(&w.to_le_bytes());
        }
        for (name, n, t) in [
            (1u32, 0u32, 0.0f32),
            (2, 1, 10.0),
            (3, 2, 0.0),
            (4, 3, 4.0),
            (5, 4, 9.0),
        ] {
            d.extend_from_slice(&name.to_le_bytes());
            d.extend_from_slice(&n.to_le_bytes());
            d.extend_from_slice(&t.to_le_bytes());
        }
        d.extend_from_slice(&0u32.to_le_bytes());
        d
    }

    #[test]
    fn markers_parse_and_find_the_next_exit() {
        let m = MusicMarkers::parse(&asset()).unwrap();
        let c = m.of(0xabcd).unwrap();
        assert_eq!(c.entries.len(), 2);
        assert_eq!(c.entries[1].time, 10.0);
        assert_eq!(c.exits.len(), 3);
        assert_eq!(c.next_exit(5.0).map(|e| e.time), Some(9.0));
        assert_eq!(c.next_exit(1.0).map(|e| e.time), Some(4.0));
        assert_eq!(c.next_exit(9.5), None, "past the last");
    }
}
