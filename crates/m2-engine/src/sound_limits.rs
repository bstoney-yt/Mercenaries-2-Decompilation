//! The sound frame's three small limits: the one-shot pools the contact
//! and hit sounds play through, the cap on copies of one cue on one
//! object, and the pick of a shot's variation.
//!
//! # One-shot pools (from the 360 code)
//!
//! Each frame the sound pump keeps the three loudest contacts and the
//! three loudest hits (0x82361CE8, lists at the sound manager's +0x10 and
//! +0x4C; ranked by mass and by the damage cell). Then
//! `SoundOneShots_Update` (0x8235EEB8) ages every slot in use by one and
//! posts each of the frame's six into its pool (`SoundOneShots_Post`
//! 0x82361DB8): two pools of [`ONE_SHOT_SLOTS`] slots, contacts at +0x88
//! and hits at +0x150. A slot holds the sound's value (its level times
//! its priority), its age in frames and the sound.
//! `SoundOneShots_PickSlot` (0x823620B0) takes the first free slot;
//! with none, the oldest slot whose value is not above the new one's
//! (the walk starts from slot 0, so slot 0 is the pick when no slot is
//! older than it, and is then refused if its value is above); with none,
//! the sound is not played. A taken slot's sound is stopped first. A slot
//! is freed when the Pal engine reports its sound finished (0x82361EE0).
//!
//! # Copies of one cue on one object (from the 360 code)
//!
//! For the engine's own object sounds (event type 6: shots and the other
//! item sounds, not the scripts' `Sound.CueSound`, which is type 4),
//! `SoundCueRefs_Add` (0x82362470) counts how many of each object's cues
//! are playing: [`CUE_REF_OBJECTS`] objects, [`CUE_REF_CUES`] cues each.
//! A start of a cue that already plays three times first posts a stop of
//! that cue on the object, which stops its oldest copy (the emitter's
//! voices are kept in the order they started, 0x82366AC0, and the stop
//! takes the first that matches, 0x82366C28). A finished sound counts
//! down (0x82362378, from the frame's finished list, 0x8235CD20); an
//! object whose counts all reach 0 gives its row up. An object with no
//! row free, or a sixth cue on one object, is not counted.
//!
//! # Variations (from the 360 code)
//!
//! An item sound's parameter is `variant_1` to `variant_6`
//! ([`VARIANTS`], table 0x820B81B0), picked per object
//! (`SoundItem_OnMessage` 0x82360FA8): the last [`VARIATION_OBJECTS`]
//! objects keep theirs (a ring at +0x38). A new object's comes from
//! `Sound_PickVariation` (0x82361AE8), by its sound set: for a set among
//! the last [`VARIATION_SETS`] seen, a draw of 0 to 4, or 5 when that
//! repeats the set's last pick; for a new set, a draw of 0 to 5. Each
//! pick is kept as the set's last.

//!
//! # In the port
//!
//! `m2-alpha`'s `GameAudio::play_fight` is the sound frame: each call
//! ages the pools and frees what finished (Inferred: the game tick's
//! sounds stand for the 360's sound frame). The cue limit is kept for
//! shots, by shooter; the port plays its other item sounds (reload,
//! pickup) flat, unlimited. The variation's draw is uniform over 0 to
//! 29, so both `% 5` and `% 6` are even (Inferred: the engine's random
//! numbers, 0x821B1298, are not reproduced). A contact's cue not yet
//! read plays when it is, outside the pool. Nothing invented.

/// Slots in each one-shot pool.
pub const ONE_SHOT_SLOTS: usize = 10;
/// Objects the cue counts keep.
pub const CUE_REF_OBJECTS: usize = 50;
/// Cues counted per object.
pub const CUE_REF_CUES: usize = 5;
/// Copies of one cue that may play on one object.
pub const CUE_COPIES: u8 = 3;
/// Objects that keep their variation.
pub const VARIATION_OBJECTS: usize = 15;
/// Sound sets whose last variation is kept.
pub const VARIATION_SETS: usize = 6;
/// The variation parameters, by variation: `variant_1` to `variant_6`.
pub const VARIANTS: [u32; 6] = [
    0x6333_F2BC,
    0x3D31_7853,
    0x5B2F_68F6,
    0x6540_C1D5,
    0x3B3E_4120,
    0xE53B_7B27,
];

/// One slot of a one-shot pool.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Slot<T> {
    sound: Option<T>,
    value: f32,
    age: u32,
}

/// A pool of [`ONE_SHOT_SLOTS`] one-shot slots, each holding a sound of
/// the caller's (a voice).
#[derive(Clone, Debug)]
pub struct OneShotPool<T> {
    slots: [Slot<T>; ONE_SHOT_SLOTS],
}

impl<T: Copy> Default for OneShotPool<T> {
    fn default() -> Self {
        Self {
            slots: [Slot {
                sound: None,
                value: 0.0,
                age: 0,
            }; ONE_SHOT_SLOTS],
        }
    }
}

impl<T: Copy + PartialEq> OneShotPool<T> {
    /// A frame passes: every slot in use grows a frame older.
    pub fn age(&mut self) {
        for s in &mut self.slots {
            if s.sound.is_some() {
                s.age += 1;
            }
        }
    }

    /// Frees the slots whose sound `finished` says is done.
    pub fn free_finished(&mut self, finished: impl Fn(T) -> bool) {
        for s in &mut self.slots {
            if s.sound.is_some_and(&finished) {
                *s = Slot {
                    sound: None,
                    value: 0.0,
                    age: 0,
                };
            }
        }
    }

    /// The slot a sound of `value` would take, if any (0x823620B0).
    pub fn pick(&self, value: f32) -> Option<usize> {
        let mut free = None;
        let mut best = 0;
        for (i, s) in self.slots.iter().enumerate() {
            if s.sound.is_none() && free.is_none() {
                free = Some(i);
            }
            if s.value <= value && s.age > self.slots[best].age {
                best = i;
            }
        }
        if free.is_some() {
            return free;
        }
        (value >= self.slots[best].value).then_some(best)
    }

    /// Posts a sound of `value`: `Some((slot, sound it replaces))` when a
    /// slot takes it (the caller stops the replaced sound and plays the
    /// new one, then [`Self::fill`]s the slot), `None` when it is dropped.
    pub fn post(&self, value: f32) -> Option<(usize, Option<T>)> {
        let i = self.pick(value)?;
        Some((i, self.slots[i].sound))
    }

    /// Puts `sound` of `value` in slot `i`, new.
    pub fn fill(&mut self, i: usize, sound: T, value: f32) {
        self.slots[i] = Slot {
            sound: Some(sound),
            value,
            age: 0,
        };
    }

    /// The slots in use.
    pub fn in_use(&self) -> usize {
        self.slots.iter().filter(|s| s.sound.is_some()).count()
    }
}

/// One object's row: the object and its cues with their counts.
type CueRow = (u32, Vec<(u32, u8)>);

/// The cue counts of [`CUE_REF_OBJECTS`] objects (0x82362470).
#[derive(Clone, Debug)]
pub struct CueRefs {
    /// Each row: its object and its cues with their counts.
    rows: Vec<Option<CueRow>>,
}

impl Default for CueRefs {
    fn default() -> Self {
        Self::new()
    }
}

impl CueRefs {
    pub fn new() -> Self {
        Self {
            rows: vec![None; CUE_REF_OBJECTS],
        }
    }

    /// Cue `cue` starts on `object`. Returns whether the oldest copy
    /// playing must be stopped first (three play already), and whether
    /// the start was counted (so its end must be told).
    pub fn start(&mut self, object: u32, cue: u32) -> (bool, bool) {
        let mut empty = None;
        for (i, row) in self.rows.iter_mut().enumerate() {
            match row {
                Some((o, cues)) if *o == object => {
                    if let Some((_, n)) = cues.iter_mut().find(|(c, _)| *c == cue) {
                        let stop = *n >= CUE_COPIES;
                        *n = n.saturating_add(1);
                        return (stop, true);
                    }
                    if cues.len() < CUE_REF_CUES {
                        cues.push((cue, 1));
                        return (false, true);
                    }
                    return (false, false);
                }
                None => empty = Some(i),
                Some(_) => {}
            }
        }
        // The 360 takes the last empty row it passed.
        match empty {
            Some(i) => {
                self.rows[i] = Some((object, vec![(cue, 1)]));
                (false, true)
            }
            None => (false, false),
        }
    }

    /// A counted copy of `cue` on `object` finished (0x82362378): its
    /// count goes down; a row whose counts are all 0 is given up.
    pub fn finished(&mut self, object: u32, cue: u32) {
        for row in &mut self.rows {
            if let Some((o, cues)) = row
                && *o == object
            {
                if let Some((_, n)) = cues.iter_mut().find(|(c, _)| *c == cue) {
                    *n = n.saturating_sub(1);
                }
                if cues.iter().all(|(_, n)| *n == 0) {
                    *row = None;
                }
                return;
            }
        }
    }

    /// How many copies of `cue` on `object` are counted as playing.
    pub fn playing(&self, object: u32, cue: u32) -> u8 {
        self.rows
            .iter()
            .flatten()
            .find(|(o, _)| *o == object)
            .and_then(|(_, cues)| cues.iter().find(|(c, _)| *c == cue))
            .map_or(0, |(_, n)| *n)
    }
}

/// The variation picks (0x82360FA8, 0x82361AE8).
#[derive(Clone, Debug, Default)]
pub struct Variations {
    /// The objects that keep their variation, a ring.
    objects: Vec<(u32, usize)>,
    next_object: usize,
    /// The sound sets' last picks, a ring.
    sets: Vec<(u32, usize)>,
    next_set: usize,
}

impl Variations {
    /// The variation (0 to 5) of `object`, whose sound set is `set`;
    /// `draw` is the engine's random number, an integer draw.
    pub fn of(&mut self, object: u32, set: u32, draw: u32) -> usize {
        if let Some(&(_, v)) = self.objects.iter().find(|(o, _)| *o == object) {
            return v;
        }
        let v = self.pick(set, draw);
        let entry = (object, v);
        if self.objects.len() < VARIATION_OBJECTS {
            self.objects.push(entry);
        } else {
            self.objects[self.next_object] = entry;
        }
        self.next_object = (self.next_object + 1) % VARIATION_OBJECTS;
        v
    }

    /// `Sound_PickVariation` (0x82361AE8).
    fn pick(&mut self, set: u32, draw: u32) -> usize {
        if let Some((_, last)) = self.sets.iter_mut().find(|(s, _)| *s == set) {
            let mut v = (draw % 5) as usize;
            if v == *last {
                v = 5;
            }
            *last = v;
            return v;
        }
        let v = (draw % 6) as usize;
        if self.sets.len() < VARIATION_SETS {
            self.sets.push((set, v));
        } else {
            self.sets[self.next_set] = (set, v);
        }
        self.next_set = (self.next_set + 1) % VARIATION_SETS;
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_are_the_hashes_of_their_names() {
        for (i, v) in VARIANTS.iter().enumerate() {
            assert_eq!(m2_assets::name_hash(&format!("variant_{}", i + 1)), *v);
        }
    }

    #[test]
    fn a_pool_takes_a_free_slot_then_the_oldest_no_louder() {
        let mut p: OneShotPool<u32> = OneShotPool::default();
        for n in 0..ONE_SHOT_SLOTS as u32 {
            let (i, old) = p.post(1.0 + n as f32).unwrap();
            assert_eq!((i, old), (n as usize, None));
            p.fill(i, n, 1.0 + n as f32);
            p.age();
        }
        // Full: slot 0 is oldest (age 10) and no louder than 5.
        assert_eq!(p.post(5.0), Some((0, Some(0))));
        p.fill(0, 100, 5.0);
        // Now slot 1 (value 2, age 9) is the oldest no louder.
        assert_eq!(p.post(5.0), Some((1, Some(1))));
        // Quieter than everything but slot 0 is the walk's start: slot 0
        // (value 5) is above 1.5, so the sound is dropped.
        assert_eq!(p.post(1.5), None);
        // A finished sound frees its slot, which is then taken first.
        p.free_finished(|s| s == 7);
        assert_eq!(p.post(0.1), Some((7, None)));
        assert_eq!(p.in_use(), 9);
    }

    #[test]
    fn a_fourth_copy_stops_the_oldest_and_ends_count_down() {
        let mut r = CueRefs::new();
        assert_eq!(r.start(9, 1), (false, true));
        assert_eq!(r.start(9, 1), (false, true));
        assert_eq!(r.start(9, 1), (false, true));
        assert_eq!(r.start(9, 1), (true, true));
        assert_eq!(r.playing(9, 1), 4);
        // The stopped one finishing brings it back to three.
        r.finished(9, 1);
        assert_eq!(r.playing(9, 1), 3);
        // Another cue on the object is its own count.
        assert_eq!(r.start(9, 2), (false, true));
        // Five cues an object; a sixth is not counted.
        for c in 3..=5 {
            assert_eq!(r.start(9, c), (false, true));
        }
        assert_eq!(r.start(9, 6), (false, false));
        // All counts down: the row is given up.
        for c in 1..=5 {
            while r.playing(9, c) > 0 {
                r.finished(9, c);
            }
        }
        assert!(r.rows.iter().all(Option::is_none));
        // Fifty objects at most.
        for o in 0..CUE_REF_OBJECTS as u32 {
            assert_eq!(r.start(o, 1), (false, true));
        }
        assert_eq!(r.start(999, 1), (false, false));
    }

    #[test]
    fn an_object_keeps_its_variation_and_a_set_never_repeats_at_once() {
        let mut v = Variations::default();
        // New set: draw % 6.
        assert_eq!(v.of(1, 0xA, 4), 4);
        // Kept for the object, whatever the draw.
        assert_eq!(v.of(1, 0xA, 2), 4);
        // Another object of the same set: draw % 5, 4 repeats -> 5.
        assert_eq!(v.of(2, 0xA, 9), 5);
        assert_eq!(v.of(3, 0xA, 7), 2);
        // Fifteen objects kept: the first is forgotten after fifteen more.
        for o in 10..25 {
            v.of(o, 0xB, o);
        }
        assert_eq!(v.of(1, 0xA, 3), 3);
    }
}
