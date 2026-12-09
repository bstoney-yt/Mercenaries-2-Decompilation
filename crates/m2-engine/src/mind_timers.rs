//! An AI object's ten stimulus timers: each lets it send one kind of
//! stimulus about itself at most once every 8 to 10 s.
//!
//! From the 360 code:
//! - `MindTimers_Init` (0x822D7118, from the AI object's constructor
//!   0x822D82C8, at its +0x1778): ten timers at 0 (0x820BAF14), each with
//!   a period of 8 (0x820CA19C) plus 2 (0x820C77A4) times a roll; the
//!   second period halved (0x820D9EDC, 0.5).
//! - `MindTimers_Tick` (0x822D7238, from the update 0x822D9C10): each
//!   timer above 0 counts down by the frame's time.
//! - `MindTimers_Emit` (0x822D71A0): while its timer is above 0, nothing.
//!   Otherwise a point stimulus at the object (0x822D4E98 to
//!   `Stimulus_CreateAt` 0x822F1038, whose first radius is the
//!   record's heard +0x5C and its second the seen +0x58, 0x822F0F20):
//!   heard within `scale x 40` m (0x820BAFA8), seen within 1.2
//!   (0x820C9BB8) times that, 1.5 m (0x820BB6AC)
//!   above the object's place ([`radii`], [`UP`]); its kind bits `kind & 0x78 | 5`. Then the timer starts
//!   from its period and a new period of 8 to 10 s is rolled.
//!
//! Its senders ([`SENDERS`]), traced; what each kind means to the minds
//! that sense it is not:
//! - timer 0, kind 0x18, scale 0.8 (0x820B8034): the mind's update
//!   (0x822D8890);
//! - timer 1, kind 0x58, scale 0.7 (0x82DE8C3C): the drive step
//!   (0x822C95D8, with driver action 0x065BD62D) and the AI message
//!   handler's case 0x15 (0x822DC468), with its target;
//! - timer 7, kind 0x48, scale 0.8: with remark 0x253CFD09 while the AI
//!   object's +0x1366 bit 0x40 is set (0x822DADA0, which tests and
//!   restarts the timer itself);
//! - timers 8 and 9, kinds 0x60 and 0x68, scale 0.7: the remark step
//!   (0x822DAA18; 8 for message 0x939E5ED5, else 9).
//!
//! ## Answers ([`remark_signal`], [`answer`])
//!
//! From the 360 code. When the chatter manager plays or finishes a line
//! (`Chatter_TryPlay` 0x82253B70, `Chatter_TickTalking` 0x82253A58), it
//! hands the line's entry to its speaker's mind (0x822F9260, +0x1734..):
//! the speaker, the line's event, and the mode its poster gave
//! (`Chatter_Post` wrapper 0x822D2920's last word but one). The mind's
//! remark step (0x822DAA18) then, for mode 2 or 3, sends a stimulus by
//! the event: kind 0x60 through timer 8 for 0x939E5ED5 and `Spot`
//! (0x7962CAF5), naming the line's target; kind 0x68 through timer 9 for
//! the closing-in callout 0xBF0C1F5D. A mind that senses kind 0x60 says
//! line 0x5BB12A5A about the one the caller's line named (the stimulus's
//! +0x48), and one that senses 0x68 says
//! 0xDC7060F2, each at 50 m (0x822DE528, through 0x822D2920 with mode
//! 0: no answer to an answer). The events are entries of the 50 chatter
//! event kinds (table 0x831334F8, filled by 0x821A9BF8): 0xDC7060F2 is
//! kind 11 and 0x5BB12A5A kind 43, both of priority 1 (table
//! 0x831335C0). The closing-in callout is posted with mode 2 (0x822C53F8,
//! 0x822C6868), so each one said draws answers.

/// The number of timers.
pub const COUNT: usize = 10;
/// A period's least and its spread, seconds (0x820CA19C, 0x820C77A4).
pub const PERIOD_MIN: f32 = 8.0;
pub const PERIOD_SPREAD: f32 = 2.0;
/// Heard from `scale` times this, metres (0x820BAFA8).
pub const HEARD_FROM: f32 = 40.0;
/// Seen from this times the heard distance (0x820C9BB8).
pub const SEEN_SCALE: f32 = 1.2;
/// The stimulus stands this far above the object's place, metres
/// (0x820BB6AC).
pub const UP: f32 = 1.5;

/// A sender: its timer, its kind, its scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sender {
    pub timer: usize,
    pub kind: u32,
    pub scale: f32,
}

/// The senders traced (see the module notes).
pub const SENDERS: [Sender; 5] = [
    Sender {
        timer: 0,
        kind: 0x18,
        scale: 0.8,
    },
    Sender {
        timer: 1,
        kind: 0x58,
        scale: 0.7,
    },
    Sender {
        timer: 7,
        kind: 0x48,
        scale: 0.8,
    },
    Sender {
        timer: 8,
        kind: 0x60,
        scale: 0.7,
    },
    Sender {
        timer: 9,
        kind: 0x68,
        scale: 0.7,
    },
];

/// The closing-in callout's event (0x822C53F8, 0x822C6868).
pub const CLOSING_IN: u32 = 0xBF0C_1F5D;
/// The `Spot` remark's event.
pub const SPOT: u32 = 0x7962_CAF5;
/// The other remark that draws kind 0x60 (Open: its name).
pub const REMARK_939E: u32 = 0x939E_5ED5;
/// How far an answer is heard, metres (0x820B7FB8).
pub const ANSWER_RADIUS: f32 = 50.0;
/// An answer's chatter priority (kinds 11 and 43 of table 0x831335C0).
pub const ANSWER_PRIORITY: u8 = 1;

/// The sender a line of `event`, said with `mode`, has the speaker's
/// remark step send (0x822DAA18): modes 2 and 3 only.
pub fn remark_signal(event: u32, mode: u8) -> Option<Sender> {
    if !matches!(mode, 2 | 3) {
        return None;
    }
    let timer = match event {
        REMARK_939E | SPOT => 8,
        CLOSING_IN => 9,
        _ => return None,
    };
    SENDERS.iter().copied().find(|s| s.timer == timer)
}

/// The line a mind that senses a stimulus of `kind` says back (0x822DE528).
pub fn answer(kind: u32) -> Option<u32> {
    match kind {
        0x60 => Some(0x5BB1_2A5A),
        0x68 => Some(0xDC70_60F2),
        _ => None,
    }
}

/// The stimulus's heard and seen distances for `scale`, metres.
pub fn radii(scale: f32) -> (f32, f32) {
    let heard = scale * HEARD_FROM;
    (heard, heard * SEEN_SCALE)
}

/// The stimulus's kind bits for a sender's `kind`.
pub fn kind_bits(kind: u32) -> u32 {
    kind & 0x78 | 5
}

/// One AI object's timers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MindTimers {
    pub left: [f32; COUNT],
    pub period: [f32; COUNT],
}

impl MindTimers {
    /// New timers, all at 0; `roll` gives a random 0..1 for each period.
    pub fn new(mut roll: impl FnMut() -> f32) -> Self {
        let mut period = [0.0; COUNT];
        for p in &mut period {
            *p = roll() * PERIOD_SPREAD + PERIOD_MIN;
        }
        period[1] *= 0.5;
        Self {
            left: [0.0; COUNT],
            period,
        }
    }

    /// Counts the running timers down by `dt`.
    pub fn tick(&mut self, dt: f32) {
        for t in &mut self.left {
            if *t > 0.0 {
                *t -= dt;
            }
        }
    }

    /// Whether timer `i` lets its stimulus go now; if so it restarts from
    /// its period and a new period is rolled (`roll`, 0..1).
    pub fn emit(&mut self, i: usize, roll: f32) -> bool {
        if self.left[i] > 0.0 {
            return false;
        }
        self.left[i] = self.period[i];
        self.period[i] = roll * PERIOD_SPREAD + PERIOD_MIN;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 0x822DAA18 / 0x822DE528: the closing-in callout (mode 2) sends 0x68
    // through timer 9, answered with 0xDC7060F2; Spot sends 0x60; mode 0
    // and other lines send nothing.
    #[test]
    fn a_closing_in_callout_draws_its_answer() {
        let s = remark_signal(CLOSING_IN, 2).unwrap();
        assert_eq!((s.timer, s.kind), (9, 0x68));
        assert_eq!(answer(s.kind), Some(0xDC70_60F2));
        let s = remark_signal(SPOT, 3).unwrap();
        assert_eq!(
            (s.timer, s.kind, answer(s.kind)),
            (8, 0x60, Some(0x5BB1_2A5A))
        );
        assert!(remark_signal(CLOSING_IN, 0).is_none());
        assert!(remark_signal(0xDC70_60F2, 2).is_none());
        assert!(answer(0x18).is_none());
    }

    // 0x822D7118: at 0, periods 8..10, the second halved.
    #[test]
    fn they_start_ready_with_periods_of_8_to_10_s() {
        let t = MindTimers::new(|| 0.5);
        assert_eq!(t.left, [0.0; COUNT]);
        assert_eq!(t.period[0], 9.0);
        assert_eq!(t.period[1], 4.5);
    }

    // 0x822D71A0 with 0x822D7238: once, then not again until the period
    // has run down, then again on a newly rolled period.
    #[test]
    fn one_stimulus_a_kind_per_period() {
        let mut t = MindTimers::new(|| 0.0);
        assert!(t.emit(0, 1.0));
        assert_eq!(t.left[0], 8.0);
        assert_eq!(t.period[0], 10.0);
        for _ in 0..79 {
            t.tick(0.1);
            assert!(!t.emit(0, 1.0));
        }
        t.tick(0.1);
        t.tick(0.001);
        assert!(t.emit(0, 0.0));
        assert_eq!(t.left[0], 10.0);
        // Another timer is its own.
        assert!(t.emit(7, 0.0));
    }

    #[test]
    fn its_stimulus_is_heard_at_scale_times_40_m_and_seen_1_2_times_that() {
        let (heard, seen) = radii(0.7);
        assert!((heard - 28.0).abs() < 1e-4 && (seen - 33.6).abs() < 1e-4);
        assert_eq!(kind_bits(0x58), 0x5D);
        assert_eq!(SENDERS.len(), 5);
    }
}
