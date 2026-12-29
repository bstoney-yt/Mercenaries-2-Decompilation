//! Rumble through evdev's force feedback: the kernel's `ff_effect` as
//! rumble fills it, and when the one effect is uploaded, played and
//! stopped. This part runs on any host, so its tests do; the ioctl and the
//! writes are `evdev/linux.rs`'s. It is the port's own (nothing of the
//! 360's).
//!
//! From Linux v6.12:
//!
//! - `include/uapi/linux/input.h`: `ff_replay` (line 310), `ff_trigger`
//!   (320), `ff_periodic_effect`, the union's largest member (405),
//!   `ff_rumble_effect` (426: the strong, heavy motor, then the weak one,
//!   each 0..=0xffff), `ff_effect` (454), `EVIOCSFF` (182), `FF_RUMBLE`
//!   (474), `FF_MAX` (515); `EV_FF` is `input-event-codes.h:47`, and
//!   `_IOW` `asm-generic/ioctl.h:87`.
//! - `drivers/input/ff-memless.c` (behind `xpad` and `hid-microsoft`): a
//!   play runs `replay.length` milliseconds (`ml_ff_playback`, line 432),
//!   and an upload over a running effect restarts it (`ml_ff_upload`,
//!   462).
//! - `drivers/input/evdev.c:426` and `ff-core.c:235` and 171: closing the
//!   last descriptor, as a process's end does, stops and erases its
//!   effects.
//!
//! So a motor can't outlive what asked for it: a request stands for
//! [`LEASE`], the kernel stops a play after [`PLAY`] should this thread
//! stall, and the kernel stops everything when the game ends.

use std::io;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::xinput::motor;

pub const FF_RUMBLE: u16 = 0x50;
pub const FF_MAX: u16 = 0x7f;

/// A bit for each force feedback code, as `EVIOCGBIT(EV_FF)` fills them.
pub type FfBits = [u8; FF_MAX as usize / 8 + 1];

/// How long a request stands unless asked again.
pub const LEASE: Duration = Duration::from_millis(250);
/// How long the kernel runs one play.
pub const PLAY: Duration = Duration::from_millis(500);
/// How old a play may get before an unchanged request plays it again.
pub const REPLAY_AFTER: Duration = Duration::from_millis(200);

/// `struct ff_trigger`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FfTrigger {
    pub button: u16,
    pub interval: u16,
}

/// `struct ff_replay`, in milliseconds.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FfReplay {
    pub length: u16,
    pub delay: u16,
}

/// `struct ff_rumble_effect`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FfRumble {
    pub strong_magnitude: u16,
    pub weak_magnitude: u16,
}

/// `ff_effect`'s union as rumble sees it: the rumble first, then room up
/// to the size and alignment of `ff_periodic_effect`, its largest member,
/// which ends in a `__u32` and a pointer (so 32 bytes aligned to 8 on a
/// 64-bit host).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FfUnion {
    pub rumble: FfRumble,
    unused: [u16; 7],
    custom_len: u32,
    custom_data: usize,
}

/// `struct ff_effect`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FfEffect {
    pub kind: u16,
    /// -1 to have the kernel make a new effect and write its id here.
    pub id: i16,
    pub direction: u16,
    pub trigger: FfTrigger,
    pub replay: FfReplay,
    pub u: FfUnion,
}

impl FfEffect {
    /// A rumble of `[strong, weak]` that runs for [`PLAY`], as effect `id`.
    pub fn rumble(id: i16, [strong_magnitude, weak_magnitude]: [u16; 2]) -> Self {
        Self {
            kind: FF_RUMBLE,
            id,
            replay: FfReplay {
                length: PLAY.as_millis() as u16,
                delay: 0,
            },
            u: FfUnion {
                rumble: FfRumble {
                    strong_magnitude,
                    weak_magnitude,
                },
                ..FfUnion::default()
            },
            ..Self::default()
        }
    }
}

/// The kernel's `_IOW('E', nr, size)` (`asm-generic/ioctl.h`).
pub const fn ioctl_write(nr: u8, size: usize) -> u32 {
    (1 << 30) | ((size as u32 & 0x3fff) << 16) | ((b'E' as u32) << 8) | nr as u32
}

/// `EVIOCSFF`.
pub const EVIOCSFF: u32 = ioctl_write(0x80, size_of::<FfEffect>());

/// A device's force feedback.
pub trait Haptics {
    /// `EVIOCSFF`: makes the effect, or changes the one its id names.
    fn upload(&mut self, effect: &mut FfEffect) -> io::Result<()>;
    /// An `EV_FF` event: plays effect `id` once, or stops it.
    fn play(&mut self, id: i16, on: bool) -> io::Result<()>;
}

/// What is to be done to the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Upload these levels and play them: a start, a change, or a play
    /// running out.
    Play([u16; 2]),
    Stop,
}

/// The one effect, and what it is playing.
#[derive(Debug)]
pub struct Motors {
    /// -1 until the first upload.
    id: i16,
    /// The levels playing and when they were last played.
    playing: Option<([u16; 2], Instant)>,
}

impl Default for Motors {
    fn default() -> Self {
        Self {
            id: -1,
            playing: None,
        }
    }
}

impl Motors {
    /// What it takes to run the motors at `want` (`[strong, weak]`), if
    /// anything.
    pub fn due(&self, want: [u16; 2], now: Instant) -> Option<Command> {
        match self.playing {
            _ if want == [0; 2] => self.playing.map(|_| Command::Stop),
            Some((levels, at)) if levels == want && now.duration_since(at) < REPLAY_AFTER => None,
            _ => Some(Command::Play(want)),
        }
    }

    /// When the play going is next to be played again.
    pub fn replay_at(&self) -> Option<Instant> {
        self.playing.map(|(_, at)| at + REPLAY_AFTER)
    }

    pub fn apply(
        &mut self,
        command: Command,
        device: &mut impl Haptics,
        now: Instant,
    ) -> io::Result<()> {
        match command {
            Command::Play(levels) => {
                let mut effect = FfEffect::rumble(self.id, levels);
                device.upload(&mut effect)?;
                self.id = effect.id;
                // Marked first: a failed play is still to be stopped.
                self.playing = Some((levels, now));
                device.play(self.id, true)
            }
            Command::Stop => {
                self.playing = None;
                device.play(self.id, false)
            }
        }
    }
}

/// What the game has asked of one pad's motors.
#[derive(Debug, Default)]
struct Asked {
    levels: [u16; 2],
    /// When last asked.
    at: Option<Instant>,
    /// The pad is gone, or its motors are given up on.
    closed: bool,
}

impl Asked {
    fn want(&self, now: Instant) -> [u16; 2] {
        match self.at {
            Some(at) if !self.closed && now.duration_since(at) < LEASE => self.levels,
            _ => [0; 2],
        }
    }
}

/// Where the game leaves its requests for the thread that drives the pad,
/// so that it never waits on the device: [`drive`] holds no lock while it
/// talks to it.
#[derive(Debug, Default)]
pub struct Mailbox {
    asked: Mutex<Asked>,
    changed: Condvar,
}

impl Mailbox {
    fn lock(&self) -> MutexGuard<'_, Asked> {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks for the left (strong, heavy) and right (weak, light) motors,
    /// 0..=1, for the next [`LEASE`]; 0 and 0 stop them. False once the
    /// motors are closed.
    pub fn ask(&self, left: f32, right: f32, now: Instant) -> bool {
        let mut asked = self.lock();
        if asked.closed {
            return false;
        }
        asked.levels = [motor(left), motor(right)];
        asked.at = Some(now);
        self.changed.notify_one();
        true
    }

    /// Stops the motors for good.
    pub fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_one();
    }
}

/// Runs `device`'s motors as `mailbox` asks until it is closed, and leaves
/// them stopped. An error from the device closes it and is handed back.
pub fn drive(mailbox: &Mailbox, device: &mut impl Haptics) -> io::Result<()> {
    let mut motors = Motors::default();
    let mut asked = mailbox.lock();
    loop {
        let now = Instant::now();
        if let Some(command) = motors.due(asked.want(now), now) {
            drop(asked);
            if let Err(e) = motors.apply(command, device, now) {
                mailbox.close();
                if let Some(stop) = motors.due([0; 2], now) {
                    // It has failed already; the first error is the one told.
                    let _ = motors.apply(stop, device, now);
                }
                return Err(e);
            }
            asked = mailbox.lock();
            continue;
        }
        if asked.closed {
            return Ok(());
        }
        // Playing: wake to play it again or to let it lapse. Idle: sleep
        // until asked.
        let wake = motors
            .replay_at()
            .zip(asked.at)
            .map(|(replay, at)| replay.min(at + LEASE));
        asked = match wake {
            Some(wake) => {
                mailbox
                    .changed
                    .wait_timeout(asked, wake.saturating_duration_since(now))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => mailbox
                .changed
                .wait(asked)
                .unwrap_or_else(PoisonError::into_inner),
        };
    }
}

#[cfg(test)]
mod tests {
    use std::mem::offset_of;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, Sender, channel};

    use super::*;

    /// x86_64 Linux's layout; a 32-bit host's union is 4 aligned and 28
    /// long, as its `ff_periodic_effect` is.
    #[test]
    fn the_effect_is_laid_out_as_the_kernels() {
        let wide = size_of::<usize>() == 8;
        assert_eq!(size_of::<FfEffect>(), if wide { 48 } else { 44 });
        assert_eq!(offset_of!(FfEffect, kind), 0);
        assert_eq!(offset_of!(FfEffect, id), 2);
        assert_eq!(offset_of!(FfEffect, direction), 4);
        assert_eq!(offset_of!(FfEffect, trigger), 6);
        assert_eq!(offset_of!(FfEffect, replay), 10);
        assert_eq!(offset_of!(FfEffect, u), 16);
        assert_eq!(size_of::<FfUnion>(), if wide { 32 } else { 28 });
        assert_eq!(align_of::<FfUnion>(), if wide { 8 } else { 4 });
        assert_eq!(offset_of!(FfUnion, rumble), 0);
        assert_eq!(offset_of!(FfUnion, custom_len), 20);
        assert_eq!(offset_of!(FfUnion, custom_data), 24);
        assert_eq!(offset_of!(FfRumble, strong_magnitude), 0);
        assert_eq!(offset_of!(FfRumble, weak_magnitude), 2);
        if wide {
            assert_eq!(EVIOCSFF, 0x4030_4580);
        }
        // EVIOCRMFF is `_IOW('E', 0x81, int)`.
        assert_eq!(ioctl_write(0x81, 4), 0x4004_4581);
    }

    /// What a device was told, in order.
    #[derive(Debug, PartialEq, Eq)]
    enum Told {
        /// The id given (-1: a new one) and the levels.
        Upload(i16, [u16; 2]),
        Play(i16, bool),
    }

    struct Fake {
        told: Sender<Told>,
        fail_play: bool,
    }

    impl Haptics for Fake {
        fn upload(&mut self, e: &mut FfEffect) -> io::Result<()> {
            let FfRumble {
                strong_magnitude,
                weak_magnitude,
            } = e.u.rumble;
            assert_eq!((e.kind, e.replay.length, e.replay.delay), (0x50, 500, 0));
            let _ = self
                .told
                .send(Told::Upload(e.id, [strong_magnitude, weak_magnitude]));
            e.id = 7;
            Ok(())
        }

        fn play(&mut self, id: i16, on: bool) -> io::Result<()> {
            let _ = self.told.send(Told::Play(id, on));
            if on && self.fail_play {
                return Err(io::Error::other("no"));
            }
            Ok(())
        }
    }

    fn fake(fail_play: bool) -> (Fake, Receiver<Told>) {
        let (told, rx) = channel();
        (Fake { told, fail_play }, rx)
    }

    #[test]
    fn levels_scale_to_the_strong_and_weak_motors() {
        let m = Mailbox::default();
        let now = Instant::now();
        for (asked, levels) in [
            ((1.0, 0.0), [65535, 0]),
            ((0.0, 1.0), [0, 65535]),
            ((0.25, 0.75), [16384, 49151]),
            ((-1.0, 2.0), [0, 65535]),
            ((f32::NAN, 0.0), [0, 0]),
        ] {
            assert!(m.ask(asked.0, asked.1, now));
            assert_eq!(m.lock().want(now), levels);
        }
    }

    #[test]
    fn one_effect_is_started_changed_kept_up_and_stopped() {
        let (mut device, told) = fake(false);
        let mut motors = Motors::default();
        let t = Instant::now();
        let mut run = |want, after: u64| {
            let now = t + Duration::from_millis(after);
            if let Some(c) = motors.due(want, now) {
                motors.apply(c, &mut device, now).unwrap();
            }
            told.try_iter().collect::<Vec<_>>()
        };
        assert_eq!(run([0, 0], 0), []);
        // Start: a new effect.
        assert_eq!(
            run([1, 2], 0),
            [Told::Upload(-1, [1, 2]), Told::Play(7, true)]
        );
        assert_eq!(run([1, 2], 199), []);
        // Update: the same effect.
        assert_eq!(
            run([3, 2], 199),
            [Told::Upload(7, [3, 2]), Told::Play(7, true)]
        );
        // Kept up before the kernel's play runs out.
        assert_eq!(
            run([3, 2], 399),
            [Told::Upload(7, [3, 2]), Told::Play(7, true)]
        );
        // Stop, once.
        assert_eq!(run([0, 0], 400), [Told::Play(7, false)]);
        assert_eq!(run([0, 0], 900), []);
        // And the same effect again.
        assert_eq!(
            run([0, 5], 900),
            [Told::Upload(7, [0, 5]), Told::Play(7, true)]
        );
    }

    #[test]
    fn a_request_lapses_unless_asked_again() {
        let m = Mailbox::default();
        let t = Instant::now();
        assert_eq!(m.lock().want(t), [0, 0]);
        m.ask(1.0, 1.0, t);
        assert_eq!(
            m.lock().want(t + LEASE - Duration::from_millis(1)),
            [65535; 2]
        );
        assert_eq!(m.lock().want(t + LEASE), [0, 0]);
        const { assert!(LEASE.as_millis() < PLAY.as_millis()) };
        const { assert!(REPLAY_AFTER.as_millis() < PLAY.as_millis()) };
    }

    /// How long a drive that never does what it should can hang a test. No
    /// passing test comes near it, however late its threads run.
    const HUNG: Duration = Duration::from_secs(60);

    /// How late the pad's thread first looks at its mailbox: at once, and
    /// as on a busy machine, once a request made meanwhile has lapsed.
    const LATE: [Duration; 2] = [Duration::ZERO, LEASE.saturating_mul(2)];

    fn spawn(
        mailbox: &Arc<Mailbox>,
        fail_play: bool,
        late: Duration,
    ) -> (std::thread::JoinHandle<io::Result<()>>, Receiver<Told>) {
        let (mut device, told) = fake(fail_play);
        let mailbox = Arc::clone(mailbox);
        let drive = move || {
            std::thread::sleep(late);
            drive(&mailbox, &mut device)
        };
        (std::thread::spawn(drive), told)
    }

    /// When a request is made that must not lapse during a test: ahead of
    /// the clock, so it stands as if the game kept asking. One made now is
    /// gone after [`LEASE`], and is never played if the thread first looks
    /// later than that.
    fn held() -> Instant {
        Instant::now() + Duration::from_secs(3600)
    }

    /// The next stop the device is told, past any uploads and plays.
    fn wait_for_stop(told: &Receiver<Told>) {
        let hung = Instant::now() + HUNG;
        // One deadline for them all: a held request is played for ever.
        while told
            .recv_timeout(hung.saturating_duration_since(Instant::now()))
            .expect("no stop")
            != Told::Play(7, false)
        {}
    }

    #[test]
    fn the_motors_stop_when_the_game_stops_asking() {
        for late in LATE {
            let mailbox = Arc::new(Mailbox::default());
            let (thread, told) = spawn(&mailbox, false, late);
            assert!(mailbox.ask(1.0, 0.0, held()));
            assert_eq!(told.recv_timeout(HUNG), Ok(Told::Upload(-1, [65535, 0])));
            // The last time it asks: this one lapses.
            assert!(mailbox.ask(1.0, 0.0, Instant::now()));
            wait_for_stop(&told);
            mailbox.close();
            thread.join().unwrap().unwrap();
            assert_eq!(told.try_iter().count(), 0);
        }
    }

    #[test]
    fn a_disconnect_stops_the_motors_and_takes_no_more() {
        for late in LATE {
            let mailbox = Arc::new(Mailbox::default());
            let (thread, told) = spawn(&mailbox, false, late);
            // Held, so that it is the disconnect that stops the motors.
            assert!(mailbox.ask(0.0, 1.0, held()));
            assert_eq!(told.recv_timeout(HUNG), Ok(Told::Upload(-1, [0, 65535])));
            mailbox.close();
            wait_for_stop(&told);
            thread.join().unwrap().unwrap();
            assert!(!mailbox.ask(1.0, 1.0, Instant::now()));
        }
    }

    #[test]
    fn a_device_that_fails_is_stopped_and_given_up() {
        for late in LATE {
            let mailbox = Arc::new(Mailbox::default());
            let (thread, told) = spawn(&mailbox, true, late);
            assert!(mailbox.ask(1.0, 1.0, held()));
            wait_for_stop(&told);
            assert!(thread.join().unwrap().is_err());
            assert!(!mailbox.ask(1.0, 1.0, Instant::now()));
        }
    }
}
