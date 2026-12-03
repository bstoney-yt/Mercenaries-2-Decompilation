//! The music player's two decks: a change of cue holds the old one to its
//! next exit marker, starts the new one at a random entry marker, and
//! crossfades them.
//!
//! From the 360 code (the music player, global 0x82E7D600):
//!
//! - **The switch** (`MusicDeck_Switch` 0x8282F230): the idle deck takes
//!   the new cue, the other one goes out; with both busy the change is not
//!   taken. `MusicDeck_PlanTransition` (0x8282F080) gives the outgoing
//!   deck its exit (the next exit marker after its play position,
//!   0x8282EB38; its play position when the change is immediate or there
//!   is none) and the incoming deck a random entry marker (0x8282ED68, the
//!   engine's own random numbers; 0 when the cue has none). The incoming
//!   deck loads its cue and waits (state 4), the outgoing deck plays on
//!   (state 5). On the player's first change ever the incoming deck starts
//!   its fade-in at once.
//! - **The exit** (`MusicDeck_Update` 0x8282E6C8, state 5): once its play
//!   position reaches the exit (or, an exit of 0, has come round to within
//!   0.07 s of its start; started past its exit, once it has come round
//!   below it), the incoming deck starts at its entry point at level 0
//!   and fades in (state 2), and the outgoing deck fades out (state 3).
//!   An outgoing cue that ends on its own starts the incoming one too.
//! - **The fades**: linear, over the deck's own fade length (+0x14):
//!   1.5 s when the player is made (0x8282EEB8), 0.5 s from the first time
//!   the deck idles (0x8282E500, run each update while idle). A fade-out
//!   ends by stopping the cue (0x8282E438).
//! - `MusicTransitions_Find` (0x8282E9A0) is asked for the pair's lengths
//!   (5 s / 5 s without an entry, 0.2 s when immediate), but the switch
//!   never stores them (they go to stack slots 0x58 and 0x5C, which
//!   nothing reads, 0x8282F2BC to 0x8282F334): in this build the table's
//!   lengths are not used.
//!
//! The caller plays what [`Action`]s say on its mixer and reports each
//! deck's play position and whether its cue still plays.

use m2_assets::music_markers::MusicMarkers;

/// A deck's fade length when the player is made, and once it has idled.
pub const FADE_FIRST: f32 = 1.5;
pub const FADE: f32 = 0.5;
/// How near its start a cue that came round counts as back at it.
pub const LOOPED_NEAR: f32 = 0.07;

/// A deck's state (its +0xC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// 0: playing.
    Playing,
    /// 1: idle.
    Idle,
    /// 2: fading in.
    FadingIn,
    /// 3: fading out.
    FadingOut,
    /// 4: loaded, waiting for the outgoing deck's exit.
    Waiting,
    /// 5: playing on to its exit.
    Leaving,
}

/// One deck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deck {
    /// The stream it plays (its hash).
    pub stream: Option<u32>,
    pub state: State,
    /// Its level now, 0..1.
    pub level: f32,
    /// Its fade length, and the time into the fade.
    pub fade: f32,
    pub elapsed: f32,
    /// Leaving: its exit, and its play position when the change came.
    pub exit: f32,
    pub from: f32,
    /// Waiting: where it starts.
    pub entry: f32,
    /// Leaving: the deck it hands over to.
    pub linked: Option<usize>,
}

impl Default for Deck {
    fn default() -> Self {
        Self {
            stream: None,
            state: State::Idle,
            level: 0.0,
            fade: FADE_FIRST,
            elapsed: 0.0,
            exit: 0.0,
            from: 0.0,
            entry: 0.0,
            linked: None,
        }
    }
}

/// What the caller does to its mixer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Load `stream` on `deck`, silent, not yet playing.
    Load { deck: usize, stream: u32 },
    /// Play `deck`'s stream from `at` seconds at level 0.
    Start { deck: usize, at: f32 },
    /// Set `deck`'s level.
    Level { deck: usize, level: f32 },
    /// Stop `deck`.
    Stop { deck: usize },
}

/// The two decks.
#[derive(Clone, Debug, PartialEq)]
pub struct Decks {
    pub decks: [Deck; 2],
    /// No change has been made yet (+0x61).
    first: bool,
    /// The engine's random numbers (0x82B4DD78's generator).
    seed: u32,
}

impl Default for Decks {
    fn default() -> Self {
        Self {
            decks: [Deck::default(); 2],
            first: true,
            seed: 0x1234_5678,
        }
    }
}

impl Decks {
    /// A random number as the entry pick takes it (0x8282ED68): two steps
    /// of the generator, the first's high half under the second's.
    fn random(&mut self) -> u32 {
        self.seed = self
            .seed
            .wrapping_mul(0x0019_660d)
            .wrapping_add(0x3c6e_f35f);
        let low = self.seed >> 16;
        self.seed = self
            .seed
            .wrapping_mul(0x0019_660d)
            .wrapping_add(0x3c6e_f35f);
        (self.seed & 0xffff_0000) | low
    }

    /// Changes to `stream` (0x8282F230): `positions` each deck's play
    /// position now; `immediate` leaves the old cue now.
    pub fn switch(
        &mut self,
        stream: u32,
        immediate: bool,
        positions: [f32; 2],
        markers: Option<&MusicMarkers>,
    ) -> Vec<Action> {
        let (inc, out) = if self.decks[0].state == State::Idle {
            (0, 1)
        } else if self.decks[1].state == State::Idle {
            (1, 0)
        } else {
            return Vec::new();
        };
        let now = positions[out];
        let exit = (!immediate)
            .then(|| {
                let s = self.decks[out].stream?;
                markers?.of(s)?.next_exit(now)
            })
            .flatten()
            .map_or(now, |m| m.time);
        let entries = markers
            .and_then(|m| m.of(stream))
            .map(|c| c.entries.clone())
            .unwrap_or_default();
        let entry = if entries.is_empty() {
            0.0
        } else {
            let k = (self.random() % entries.len() as u32) as usize;
            entries[k].time
        };
        let mut actions = Vec::new();
        let o = &mut self.decks[out];
        o.exit = exit;
        o.from = now;
        o.linked = Some(inc);
        o.state = State::Leaving;
        let i = &mut self.decks[inc];
        i.stream = Some(stream);
        i.entry = entry;
        i.state = State::Waiting;
        actions.push(Action::Load { deck: inc, stream });
        if std::mem::take(&mut self.first) {
            actions.extend(self.start(inc));
        }
        actions
    }

    /// Starts `deck` at its entry, silent, fading in (0x8282E3D0, state 2).
    fn start(&mut self, deck: usize) -> Vec<Action> {
        let d = &mut self.decks[deck];
        d.state = State::FadingIn;
        d.level = 0.0;
        d.elapsed = 0.0;
        vec![
            Action::Start { deck, at: d.entry },
            Action::Level { deck, level: 0.0 },
        ]
    }

    /// One update of `dt` seconds (0x8282E6C8): `positions` each deck's
    /// play position, `playing` whether its cue still plays.
    pub fn update(&mut self, dt: f32, positions: [f32; 2], playing: [bool; 2]) -> Vec<Action> {
        let mut actions = Vec::new();
        for k in 0..2 {
            let d = self.decks[k];
            if d.state == State::Waiting {
                continue;
            }
            if !playing[k] {
                // Its cue ended (or none): a leaving deck hands over.
                if d.state == State::Leaving
                    && let Some(n) = d.linked
                {
                    actions.extend(self.start(n));
                    self.decks[k].linked = None;
                }
                self.decks[k].state = State::Idle;
            }
            let d = &mut self.decks[k];
            match d.state {
                State::Idle => {
                    // 0x8282E500: stopped, cleared, the fade back to 0.5 s.
                    if d.stream.take().is_some() {
                        actions.push(Action::Stop { deck: k });
                    }
                    d.elapsed = 0.0;
                    d.fade = FADE;
                    d.level = 0.0;
                }
                State::FadingIn => {
                    d.elapsed += dt;
                    d.level = (d.elapsed / d.fade).min(1.0);
                    actions.push(Action::Level {
                        deck: k,
                        level: d.level,
                    });
                    if d.elapsed >= d.fade {
                        d.state = State::Playing;
                        d.elapsed = 0.0;
                        d.level = 1.0;
                    }
                }
                State::FadingOut => {
                    d.elapsed += dt;
                    d.level = (1.0 - d.elapsed / d.fade).max(0.0);
                    actions.push(Action::Level {
                        deck: k,
                        level: d.level,
                    });
                    if d.elapsed >= d.fade {
                        // 0x8282E438: stopped, idle.
                        actions.push(Action::Stop { deck: k });
                        d.stream = None;
                        d.state = State::Idle;
                        d.elapsed = 0.0;
                    }
                }
                State::Leaving => {
                    let pos = positions[k];
                    let exit = d.exit;
                    if d.from <= exit {
                        let came_round = exit == 0.0 && pos <= LOOPED_NEAR;
                        let reached = exit != 0.0 && pos >= exit;
                        if came_round || reached {
                            let n = d.linked.take();
                            d.state = State::FadingOut;
                            d.elapsed = 0.0;
                            if let Some(n) = n {
                                actions.extend(self.start(n));
                            }
                        }
                    } else if pos <= exit {
                        d.from = 0.0;
                    }
                }
                State::Playing | State::Waiting => {}
            }
        }
        actions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::music_markers::{CueMarkers, Marker};

    fn markers() -> MusicMarkers {
        let m = |time| Marker {
            name: 0,
            number: 0,
            time,
        };
        MusicMarkers {
            cues: vec![
                CueMarkers {
                    key: 1,
                    entries: vec![m(0.0)],
                    exits: vec![m(0.0), m(8.0), m(16.0)],
                },
                CueMarkers {
                    key: 2,
                    entries: vec![m(4.0)],
                    exits: vec![],
                },
            ],
        }
    }

    // Explore (1) playing, action (2) asked for at 5 s: explore plays on
    // to its exit at 8 s, then the two cross over 0.5 s, action starting
    // at its entry, 4 s in.
    #[test]
    fn a_change_holds_to_the_exit_then_crossfades() {
        let mk = markers();
        let mut d = Decks::default();
        // The player runs a while before any music: its decks idle, their
        // fades down to 0.5 s.
        d.update(0.1, [0.0, 0.0], [false, false]);
        assert_eq!(d.decks[1].fade, FADE);
        let a = d.switch(1, false, [0.0, 0.0], Some(&mk));
        assert!(
            a.contains(&Action::Start { deck: 0, at: 0.0 }),
            "the first starts at once"
        );
        for _ in 0..20 {
            d.update(0.1, [0.0, 0.0], [true, false]);
        }
        assert_eq!(d.decks[0].state, State::Playing);
        let a = d.switch(2, false, [5.0, 0.0], Some(&mk));
        assert_eq!(a, vec![Action::Load { deck: 1, stream: 2 }]);
        assert_eq!(d.decks[0].exit, 8.0);
        // Still before the exit: nothing starts.
        let a = d.update(0.1, [7.9, 0.0], [true, true]);
        assert!(a.is_empty(), "{a:?}");
        let a = d.update(0.1, [8.0, 0.0], [true, true]);
        assert!(a.contains(&Action::Start { deck: 1, at: 4.0 }), "{a:?}");
        assert_eq!(d.decks[0].state, State::FadingOut);
        // Half way through the 0.5 s fade.
        d.update(0.25, [8.25, 4.25], [true, true]);
        assert!((d.decks[0].level - 0.5).abs() < 1e-5);
        // The incoming deck is stepped after the outgoing one, so its fade
        // began in the update that reached the exit (0.1 s further on).
        assert!((d.decks[1].level - 0.7).abs() < 1e-5);
        let a = d.update(0.25, [8.5, 4.5], [true, true]);
        assert!(a.contains(&Action::Stop { deck: 0 }));
        assert_eq!(d.decks[1].state, State::Playing);
    }

    #[test]
    fn an_immediate_change_leaves_now_and_busy_decks_refuse() {
        let mk = markers();
        let mut d = Decks::default();
        d.switch(1, false, [0.0, 0.0], Some(&mk));
        d.update(0.1, [0.0, 0.0], [true, false]);
        d.switch(2, true, [5.0, 0.0], Some(&mk));
        assert_eq!(d.decks[0].exit, 5.0);
        // Both decks busy: a third change is not taken.
        assert!(d.switch(1, false, [5.0, 0.0], Some(&mk)).is_empty());
        // Past the last exit: it leaves now too; a cue ending on its own
        // hands over.
        let a = d.update(0.1, [5.0, 0.0], [false, true]);
        assert!(a.contains(&Action::Start { deck: 1, at: 4.0 }), "{a:?}");
    }
}
