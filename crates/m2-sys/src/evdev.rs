//! A gamepad on Linux's evdev (`/dev/input/event*`): what its events mean
//! as [`PadState`], with XInput's button bits.
//!
//! This part decodes and runs on any host, so its tests do; finding and
//! reading the device is `evdev/linux.rs`, and its motors are [`rumble`].
//! It is the port's own (nothing of the 360's). The event codes are Linux's `input-event-codes.h`; which
//! a pad reports is its driver's choice, read at v6.12 (and xone's and
//! xpadneo's `master` on 2026-12-24):
//!
//! - **`xpad`** (USB, the 360's wireless receiver;
//!   `drivers/input/joystick/xpad.c`, `xpadone_process_packet` and
//!   `xpad360_process_packet`): `BTN_A B X Y TL TR SELECT START THUMBL
//!   THUMBR`, the sticks on `ABS_X Y` and `ABS_RX RY` (Y down positive:
//!   the driver inverts the pad's), the triggers on `ABS_Z` (left) and
//!   `ABS_RZ`, the d-pad on `ABS_HAT0X Y`, or on `BTN_TRIGGER_HAPPY1..4`
//!   (left, right, up, down) for the wireless receiver.
//! - **`xone`** (the wireless dongle; `driver/gamepad.c`): as `xpad`.
//! - **`xpadneo`** (Bluetooth; `hid-xpadneo/src/xpadneo/mappings.c` and
//!   `events.c`): as `xpad`, sticks -32768..32767 unless its
//!   `gamepad_compliance` parameter is turned off.
//! - **`hid-microsoft` / `hid-generic`** (Bluetooth; `hid-microsoft.c`
//!   only adds rumble to these pads, so `hid-input.c` names the codes from
//!   the pad's own report descriptor): the right stick on `ABS_Z RZ`, the
//!   triggers on `ABS_BRAKE` (left) and `ABS_GAS`, buttons numbered from
//!   `BTN_GAMEPAD` with gaps that land on the names above, View sometimes
//!   the consumer page's `KEY_BACK`. A pad that numbers its ten buttons
//!   without gaps lands on [`CONTIGUOUS`] instead.
//!
//! The kernel holds no copy of the pads' descriptors, so **what a given
//! firmware reports over Bluetooth without `xpadneo` is not confirmed from
//! source**. SDL's `gamecontrollerdb.txt` Linux entries for them (045e:0b13
//! and 0b20, by index) agree with the gapped layout; nothing here has been
//! tried with a pad.
//!
//! The pad is picked by what it reports, not who made it, so another
//! maker's pad is taken too; one whose driver names its face buttons by
//! position (Sony's) has X and Y the other way round.

use std::io::{ErrorKind, Read};

use crate::xinput::{LEFT_DEAD_ZONE, PadState, RIGHT_DEAD_ZONE, buttons as xb, stick, trigger};

#[cfg(target_os = "linux")]
pub(crate) mod linux;
pub mod rumble;

/// `input-event-codes.h`.
pub mod codes {
    pub const EV_SYN: u16 = 0x00;
    pub const EV_KEY: u16 = 0x01;
    pub const EV_ABS: u16 = 0x03;
    pub const EV_FF: u16 = 0x15;
    pub const SYN_REPORT: u16 = 0;
    pub const SYN_DROPPED: u16 = 3;

    pub const KEY_BACK: u16 = 158;
    /// `BTN_SOUTH`, also `BTN_GAMEPAD`.
    pub const BTN_A: u16 = 0x130;
    /// `BTN_EAST`.
    pub const BTN_B: u16 = 0x131;
    pub const BTN_C: u16 = 0x132;
    /// `BTN_NORTH`.
    pub const BTN_X: u16 = 0x133;
    /// `BTN_WEST`.
    pub const BTN_Y: u16 = 0x134;
    pub const BTN_Z: u16 = 0x135;
    pub const BTN_TL: u16 = 0x136;
    pub const BTN_TR: u16 = 0x137;
    pub const BTN_TL2: u16 = 0x138;
    pub const BTN_TR2: u16 = 0x139;
    pub const BTN_SELECT: u16 = 0x13a;
    pub const BTN_START: u16 = 0x13b;
    pub const BTN_THUMBL: u16 = 0x13d;
    pub const BTN_THUMBR: u16 = 0x13e;
    pub const BTN_DPAD_UP: u16 = 0x220;
    pub const BTN_DPAD_DOWN: u16 = 0x221;
    pub const BTN_DPAD_LEFT: u16 = 0x222;
    pub const BTN_DPAD_RIGHT: u16 = 0x223;
    pub const BTN_TRIGGER_HAPPY1: u16 = 0x2c0;
    pub const BTN_TRIGGER_HAPPY2: u16 = 0x2c1;
    pub const BTN_TRIGGER_HAPPY3: u16 = 0x2c2;
    pub const BTN_TRIGGER_HAPPY4: u16 = 0x2c3;
    pub const KEY_MAX: u16 = 0x2ff;

    pub const ABS_X: u16 = 0x00;
    pub const ABS_Y: u16 = 0x01;
    pub const ABS_Z: u16 = 0x02;
    pub const ABS_RX: u16 = 0x03;
    pub const ABS_RY: u16 = 0x04;
    pub const ABS_RZ: u16 = 0x05;
    pub const ABS_GAS: u16 = 0x09;
    pub const ABS_BRAKE: u16 = 0x0a;
    pub const ABS_HAT0X: u16 = 0x10;
    pub const ABS_HAT0Y: u16 = 0x11;
    pub const ABS_MAX: u16 = 0x3f;
}

use codes::*;

/// A bit for each key code, as `EVIOCGBIT` and `EVIOCGKEY` fill them (a
/// little-endian host's).
pub type KeyBits = [u8; KEY_MAX as usize / 8 + 1];
/// A bit for each axis code.
pub type AbsBits = [u8; ABS_MAX as usize / 8 + 1];

/// Whether bit `code` is set.
pub fn bit(bits: &[u8], code: u16) -> bool {
    bits.get(usize::from(code / 8))
        .is_some_and(|b| b & (1 << (code % 8)) != 0)
}

/// The kernel's `_IOR('E', nr, size)` as x86's and ARM's `ioctl.h` lay it
/// out (`asm-generic`): the request of every `EVIOCG*` read.
pub const fn ioctl_read(nr: u8, size: usize) -> u32 {
    (2 << 30) | ((size as u32 & 0x3fff) << 16) | ((b'E' as u32) << 8) | nr as u32
}

/// Ten buttons numbered from `BTN_GAMEPAD` without gaps (the Windows
/// order, the usages `xpadneo`'s `mappings.c` renames).
const CONTIGUOUS: [(u16, u16); 10] = [
    (BTN_A, xb::A),
    (BTN_B, xb::B),
    (BTN_C, xb::X),
    (BTN_X, xb::Y),
    (BTN_Y, xb::LEFT_SHOULDER),
    (BTN_Z, xb::RIGHT_SHOULDER),
    (BTN_TL, xb::BACK),
    (BTN_TR, xb::START),
    (BTN_TL2, xb::LEFT_THUMB),
    (BTN_TR2, xb::RIGHT_THUMB),
];

/// The names the drivers give a pad's buttons.
const NAMED: [(u16, u16); 10] = [
    (BTN_A, xb::A),
    (BTN_B, xb::B),
    (BTN_X, xb::X),
    (BTN_Y, xb::Y),
    (BTN_TL, xb::LEFT_SHOULDER),
    (BTN_TR, xb::RIGHT_SHOULDER),
    (BTN_SELECT, xb::BACK),
    (BTN_START, xb::START),
    (BTN_THUMBL, xb::LEFT_THUMB),
    (BTN_THUMBR, xb::RIGHT_THUMB),
];

/// Under either numbering.
const ALWAYS: [(u16, u16); 5] = [
    (KEY_BACK, xb::BACK),
    (BTN_DPAD_UP, xb::DPAD_UP),
    (BTN_DPAD_DOWN, xb::DPAD_DOWN),
    (BTN_DPAD_LEFT, xb::DPAD_LEFT),
    (BTN_DPAD_RIGHT, xb::DPAD_RIGHT),
];

/// The wireless receiver's d-pad (`xpad.c`'s `MAP_DPAD_TO_BUTTONS`).
const HAPPY_DPAD: [(u16, u16); 4] = [
    (BTN_TRIGGER_HAPPY1, xb::DPAD_LEFT),
    (BTN_TRIGGER_HAPPY2, xb::DPAD_RIGHT),
    (BTN_TRIGGER_HAPPY3, xb::DPAD_UP),
    (BTN_TRIGGER_HAPPY4, xb::DPAD_DOWN),
];

/// Where a pad's controls are among the codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Buttons numbered without gaps ([`CONTIGUOUS`]).
    pub contiguous: bool,
    /// The right stick's across and down.
    pub right: [u16; 2],
    /// The left and right triggers.
    pub triggers: [u16; 2],
}

impl Layout {
    /// The layout of a device with these keys and axes, or `None` for one
    /// that is no gamepad: it needs the A button, two sticks and two
    /// analogue triggers, which no keyboard or mouse has.
    pub fn of(keys: &KeyBits, abs: &AbsBits) -> Option<Self> {
        let has = |codes: &[u16]| codes.iter().all(|&c| bit(abs, c));
        if !bit(keys, BTN_A) || !has(&[ABS_X, ABS_Y, ABS_Z, ABS_RZ]) {
            return None;
        }
        let (right, triggers) = if has(&[ABS_GAS, ABS_BRAKE]) {
            ([ABS_Z, ABS_RZ], [ABS_BRAKE, ABS_GAS])
        } else if has(&[ABS_RX, ABS_RY]) {
            ([ABS_RX, ABS_RY], [ABS_Z, ABS_RZ])
        } else {
            return None;
        };
        Some(Self {
            // Every driver's named layout has a Start by that name.
            contiguous: !bit(keys, BTN_START),
            right,
            triggers,
        })
    }

    /// The axes read, for their ranges.
    pub fn axes(&self) -> [u16; 8] {
        let [rx, ry] = self.right;
        let [lt, rt] = self.triggers;
        [ABS_X, ABS_Y, rx, ry, lt, rt, ABS_HAT0X, ABS_HAT0Y]
    }
}

/// An axis's limits and value, from `EVIOCGABS`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Axis {
    pub value: i32,
    pub min: i32,
    pub max: i32,
}

impl Axis {
    /// The value's place in its range, over `0..=top`; `None` without a
    /// range.
    fn scaled(self, top: i64) -> Option<i64> {
        let span = i64::from(self.max) - i64::from(self.min);
        let at = i64::from(self.value.clamp(self.min, self.max.max(self.min)));
        (span > 0).then(|| (at - i64::from(self.min)) * top / span)
    }

    /// As one of XInput's stick axes, -32768..=32767.
    pub fn stick(self) -> i16 {
        self.scaled(65535).map_or(0, |v| (v - 32768) as i16)
    }

    /// As one of XInput's triggers, 0..=255.
    pub fn trigger(self) -> u8 {
        self.scaled(255).map_or(0, |v| v as u8)
    }
}

/// One `struct input_event`'s type, code and value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

/// `struct input_event`'s size: a `timeval` of two longs (a pointer's
/// width on Linux), then the type, code and value.
pub const EVENT_SIZE: usize = 2 * size_of::<usize>() + 8;

impl Event {
    /// Reads one from its bytes, the time left out.
    pub fn parse(b: &[u8; EVENT_SIZE]) -> Self {
        let at = EVENT_SIZE - 8;
        Self {
            kind: u16::from_ne_bytes([b[at], b[at + 1]]),
            code: u16::from_ne_bytes([b[at + 2], b[at + 3]]),
            value: i32::from_ne_bytes([b[at + 4], b[at + 5], b[at + 6], b[at + 7]]),
        }
    }
}

/// What an event leaves to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Nothing yet.
    Wait,
    /// A report is complete: the state may be read.
    Report,
    /// Events were lost: read the keys and axes afresh.
    Resync,
}

/// A pad's keys and axes as its events leave them.
#[derive(Clone, Debug)]
pub struct Device {
    pub layout: Layout,
    /// The keys down.
    pub keys: KeyBits,
    pub axes: [Axis; ABS_MAX as usize + 1],
    /// The kernel's queue overflowed: the events up to the next report
    /// are to be thrown away.
    dropped: bool,
}

impl Device {
    pub fn new(layout: Layout) -> Self {
        Self {
            layout,
            keys: [0; KEY_MAX as usize / 8 + 1],
            axes: [Axis::default(); ABS_MAX as usize + 1],
            dropped: false,
        }
    }

    /// Takes one event (`Documentation/input/event-codes.rst` on
    /// `SYN_DROPPED`).
    pub fn event(&mut self, e: Event) -> Next {
        if e.kind == EV_SYN {
            if e.code == SYN_DROPPED {
                self.dropped = true;
            } else if e.code == SYN_REPORT {
                return if std::mem::take(&mut self.dropped) {
                    Next::Resync
                } else {
                    Next::Report
                };
            }
        } else if !self.dropped {
            if e.kind == EV_KEY && e.code <= KEY_MAX {
                let (byte, mask) = (usize::from(e.code / 8), 1 << (e.code % 8));
                if e.value == 0 {
                    self.keys[byte] &= !mask;
                } else {
                    self.keys[byte] |= mask;
                }
            } else if e.kind == EV_ABS
                && let Some(axis) = self.axes.get_mut(usize::from(e.code))
            {
                axis.value = e.value;
            }
        }
        Next::Wait
    }

    /// The pad in XInput's terms, with its dead zones and trigger
    /// threshold.
    pub fn state(&self) -> PadState {
        let axis = |code: u16| self.axes[usize::from(code)];
        let across = |code: u16| axis(code).stick();
        // evdev's Y grows downwards, XInput's upwards.
        let up = |code: u16| axis(code).stick().saturating_neg();

        let named = if self.layout.contiguous {
            &CONTIGUOUS
        } else {
            &NAMED
        };
        // Only beside the drivers that number buttons this way: the
        // Elite's descriptor over Bluetooth repeats its face buttons there
        // (`xpadneo`'s `mappings.c`, usages 0x90010 on).
        let happy: &[(u16, u16)] = if self.layout.right == [ABS_RX, ABS_RY] {
            &HAPPY_DPAD
        } else {
            &[]
        };
        let mut buttons = 0;
        for &(code, button) in named.iter().chain(&ALWAYS).chain(happy) {
            if bit(&self.keys, code) {
                buttons |= button;
            }
        }
        let (hx, hy) = (axis(ABS_HAT0X).value, axis(ABS_HAT0Y).value);
        for (held, button) in [
            (hy < 0, xb::DPAD_UP),
            (hy > 0, xb::DPAD_DOWN),
            (hx < 0, xb::DPAD_LEFT),
            (hx > 0, xb::DPAD_RIGHT),
        ] {
            if held {
                buttons |= button;
            }
        }

        let [lx, ly] = [across(ABS_X), up(ABS_Y)];
        let [rx, ry] = [across(self.layout.right[0]), up(self.layout.right[1])];
        let [lt, rt] = self.layout.triggers;
        PadState {
            buttons,
            left: stick(lx, ly, LEFT_DEAD_ZONE),
            right: stick(rx, ry, RIGHT_DEAD_ZONE),
            left_raw: [
                (f32::from(lx) / 32767.0).max(-1.0),
                (f32::from(ly) / 32767.0).max(-1.0),
            ],
            right_raw: [
                (f32::from(rx) / 32767.0).max(-1.0),
                (f32::from(ry) / 32767.0).max(-1.0),
            ],
            left_trigger: trigger(axis(lt).trigger()),
            right_trigger: trigger(axis(rt).trigger()),
        }
    }
}

/// Reads `source`'s events until the pad is gone, handing `publish` its
/// state now and after each report. `sync` reads the keys and axes afresh
/// after lost events. Returns when a read fails (`ENODEV` once the pad is
/// unplugged or switched off) or ends.
pub fn follow<R: Read>(
    source: &mut R,
    device: &mut Device,
    mut sync: impl FnMut(&R, &mut Device),
    mut publish: impl FnMut(PadState),
) {
    publish(device.state());
    let mut buffer = [0u8; EVENT_SIZE * 64];
    loop {
        let read = match source.read(&mut buffer) {
            Ok(0) => return,
            Ok(read) => read,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return,
        };
        // The kernel hands out whole events only.
        for bytes in buffer[..read].as_chunks::<EVENT_SIZE>().0 {
            match device.event(Event::parse(bytes)) {
                Next::Wait => {}
                Next::Report => publish(device.state()),
                Next::Resync => {
                    sync(source, device);
                    publish(device.state());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits<const N: usize>(codes: &[u16]) -> [u8; N] {
        let mut out = [0; N];
        for &c in codes {
            out[usize::from(c / 8)] |= 1 << (c % 8);
        }
        out
    }

    fn range(min: i32, max: i32, value: i32) -> Axis {
        Axis { value, min, max }
    }

    /// `xpad`'s keys and axes, at rest.
    fn xpad() -> Device {
        let keys: Vec<u16> = NAMED.iter().map(|&(c, _)| c).collect();
        let abs = [
            ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ, ABS_HAT0X, ABS_HAT0Y,
        ];
        let mut d = Device::new(Layout::of(&bits(&keys), &bits(&abs)).unwrap());
        for code in [ABS_X, ABS_Y, ABS_RX, ABS_RY] {
            d.axes[usize::from(code)] = range(-32768, 32767, 0);
        }
        for code in [ABS_Z, ABS_RZ] {
            d.axes[usize::from(code)] = range(0, 1023, 0);
        }
        d
    }

    /// A Bluetooth pad under `hid-microsoft`, at rest.
    fn bluetooth() -> Device {
        let mut keys: Vec<u16> = NAMED.iter().map(|&(c, _)| c).collect();
        keys.push(KEY_BACK);
        let abs = [
            ABS_X, ABS_Y, ABS_Z, ABS_RZ, ABS_GAS, ABS_BRAKE, ABS_HAT0X, ABS_HAT0Y,
        ];
        let mut d = Device::new(Layout::of(&bits(&keys), &bits(&abs)).unwrap());
        for code in [ABS_X, ABS_Y, ABS_Z, ABS_RZ] {
            d.axes[usize::from(code)] = range(0, 65535, 32768);
        }
        for code in [ABS_GAS, ABS_BRAKE] {
            d.axes[usize::from(code)] = range(0, 1023, 0);
        }
        d
    }

    fn key(d: &mut Device, code: u16, value: i32) {
        d.event(Event {
            kind: EV_KEY,
            code,
            value,
        });
    }

    fn abs(d: &mut Device, code: u16, value: i32) {
        d.event(Event {
            kind: EV_ABS,
            code,
            value,
        });
    }

    fn report(d: &mut Device) -> Next {
        d.event(Event {
            kind: EV_SYN,
            code: SYN_REPORT,
            value: 0,
        })
    }

    #[test]
    fn a_pad_at_rest_reads_as_nothing() {
        assert_eq!(xpad().state(), PadState::default());
        let s = bluetooth().state();
        assert_eq!((s.buttons, s.left, s.right), (0, [0.0; 2], [0.0; 2]));
        assert_eq!((s.left_trigger, s.right_trigger), (0.0, 0.0));
    }

    #[test]
    fn each_layout_reads_its_buttons() {
        for mut d in [xpad(), bluetooth()] {
            assert!(!d.layout.contiguous);
            for (code, button) in NAMED {
                key(&mut d, code, 1);
                assert_eq!(d.state().buttons, button, "code {code:#x}");
                key(&mut d, code, 0);
            }
        }
        let mut d = bluetooth();
        key(&mut d, KEY_BACK, 1);
        assert_eq!(d.state().buttons, xb::BACK);
    }

    #[test]
    fn ten_buttons_without_gaps_read_in_windows_order() {
        let keys: Vec<u16> = CONTIGUOUS.iter().map(|&(c, _)| c).collect();
        let layout = Layout::of(
            &bits(&keys),
            &bits(&[ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ]),
        )
        .unwrap();
        assert!(layout.contiguous);
        let mut d = Device::new(layout);
        let wanted = [
            xb::A,
            xb::B,
            xb::X,
            xb::Y,
            xb::LEFT_SHOULDER,
            xb::RIGHT_SHOULDER,
            xb::BACK,
            xb::START,
            xb::LEFT_THUMB,
            xb::RIGHT_THUMB,
        ];
        for (code, button) in (BTN_A..).zip(wanted) {
            key(&mut d, code, 1);
            assert_eq!(d.state().buttons, button, "code {code:#x}");
            key(&mut d, code, 0);
        }
    }

    #[test]
    fn the_right_stick_and_triggers_are_where_each_driver_puts_them() {
        for (mut d, [rx, ry], [lt, rt]) in [
            (xpad(), [ABS_RX, ABS_RY], [ABS_Z, ABS_RZ]),
            (bluetooth(), [ABS_Z, ABS_RZ], [ABS_BRAKE, ABS_GAS]),
        ] {
            assert_eq!((d.layout.right, d.layout.triggers), ([rx, ry], [lt, rt]));
            let max = d.axes[usize::from(rx)].max;
            abs(&mut d, rx, max);
            abs(&mut d, lt, 1023);
            let s = d.state();
            assert!(s.right[0] > 0.99 && s.right_raw[0] == 1.0);
            assert_eq!((s.left_trigger, s.right_trigger), (1.0, 0.0));
            abs(&mut d, lt, 0);
            abs(&mut d, rt, 1023);
            let s = d.state();
            assert_eq!((s.left_trigger, s.right_trigger), (0.0, 1.0));
        }
    }

    #[test]
    fn axes_scale_from_their_own_range() {
        assert_eq!(range(-32768, 32767, -32768).stick(), -32768);
        assert_eq!(range(-32768, 32767, 1234).stick(), 1234);
        assert_eq!(range(0, 65535, 0).stick(), -32768);
        assert_eq!(range(0, 65535, 65535).stick(), 32767);
        assert_eq!(range(0, 255, 255).stick(), 32767);
        assert_eq!(range(0, 255, 255).trigger(), 255);
        assert_eq!(range(0, 1023, 1023).trigger(), 255);
        assert_eq!(range(0, 1023, 2000).trigger(), 255);
        // No range, no push.
        assert_eq!(range(0, 0, 9).stick(), 0);
        assert_eq!(range(0, 0, 9).trigger(), 0);
    }

    #[test]
    fn up_is_positive() {
        for (mut d, ry) in [(xpad(), ABS_RY), (bluetooth(), ABS_RZ)] {
            let [top, bottom] = [
                d.axes[usize::from(ABS_Y)].min,
                d.axes[usize::from(ABS_Y)].max,
            ];
            abs(&mut d, ABS_Y, top);
            abs(&mut d, ry, top);
            let s = d.state();
            assert!(s.left[1] > 0.99 && s.right[1] > 0.99 && s.right_raw[1] > 0.99);
            abs(&mut d, ABS_Y, bottom);
            abs(&mut d, ry, bottom);
            let s = d.state();
            assert!(s.left[1] < -0.99 && s.right[1] < -0.99 && s.right_raw[1] < -0.99);
        }
    }

    #[test]
    fn dead_zones_and_the_trigger_threshold_are_windows() {
        let mut d = xpad();
        abs(&mut d, ABS_X, i32::from(LEFT_DEAD_ZONE));
        abs(&mut d, ABS_RX, i32::from(RIGHT_DEAD_ZONE));
        let s = d.state();
        assert_eq!((s.left, s.right), ([0.0; 2], [0.0; 2]));
        assert!(s.right_raw[0] > 0.0);
        abs(&mut d, ABS_X, i32::from(LEFT_DEAD_ZONE) + 100);
        abs(&mut d, ABS_RX, i32::from(RIGHT_DEAD_ZONE) + 100);
        let s = d.state();
        assert!(s.left[0] > 0.0 && s.right[0] > 0.0);
        // 120 of 1023 is XInput's 29 of 255, 121 its 30, 125 its 31.
        abs(&mut d, ABS_Z, 121);
        assert_eq!(d.state().left_trigger, 0.0);
        abs(&mut d, ABS_Z, 125);
        assert_eq!(d.state().left_trigger, trigger(31));
        assert!(d.state().left_trigger > 0.0);
    }

    #[test]
    fn the_d_pad_reads_from_its_hat_or_its_buttons() {
        for mut d in [xpad(), bluetooth()] {
            for (code, value, button) in [
                (ABS_HAT0X, -1, xb::DPAD_LEFT),
                (ABS_HAT0X, 1, xb::DPAD_RIGHT),
                (ABS_HAT0Y, -1, xb::DPAD_UP),
                (ABS_HAT0Y, 1, xb::DPAD_DOWN),
            ] {
                abs(&mut d, code, value);
                assert_eq!(d.state().buttons, button);
                abs(&mut d, code, 0);
            }
        }
        for (code, button) in HAPPY_DPAD {
            let mut d = xpad();
            key(&mut d, code, 1);
            assert_eq!(d.state().buttons, button);
            let mut d = bluetooth();
            key(&mut d, code, 1);
            assert_eq!(d.state().buttons, 0);
        }
    }

    #[test]
    fn keyboards_mice_and_other_devices_are_left_alone() {
        const KEY_A: u16 = 30;
        const BTN_LEFT: u16 = 0x110;
        const BTN_JOYSTICK: u16 = 0x120;
        let sticks = [ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ];
        assert_eq!(Layout::of(&bits(&[KEY_A, KEY_BACK]), &bits(&[])), None);
        assert_eq!(Layout::of(&bits(&[BTN_LEFT]), &bits(&[ABS_X, ABS_Y])), None);
        assert_eq!(Layout::of(&bits(&[BTN_JOYSTICK]), &bits(&sticks)), None);
        // A pad's motion sensors: axes and no buttons.
        assert_eq!(Layout::of(&bits(&[]), &bits(&sticks)), None);
        // An A button without two sticks and two triggers.
        assert_eq!(Layout::of(&bits(&[BTN_A]), &bits(&[ABS_X, ABS_Y])), None);
        assert_eq!(
            Layout::of(&bits(&[BTN_A]), &bits(&[ABS_X, ABS_Y, ABS_Z, ABS_RZ])),
            None
        );
    }

    #[test]
    fn lost_events_are_skipped_and_the_state_read_afresh() {
        let mut d = xpad();
        d.event(Event {
            kind: EV_SYN,
            code: SYN_DROPPED,
            value: 0,
        });
        key(&mut d, BTN_A, 1);
        assert_eq!(d.state().buttons, 0);
        assert_eq!(report(&mut d), Next::Resync);
        assert_eq!(report(&mut d), Next::Report);
    }

    /// Reads served in turn, then `ENODEV` (19), as an unplugged pad's.
    struct Unplugged(Vec<std::io::Result<Vec<u8>>>);

    impl Read for Unplugged {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                return Err(std::io::Error::from_raw_os_error(19));
            }
            self.0.remove(0).map(|bytes| {
                out[..bytes.len()].copy_from_slice(&bytes);
                bytes.len()
            })
        }
    }

    fn wire(events: &[(u16, u16, i32)]) -> Vec<u8> {
        let mut out = Vec::new();
        for &(kind, code, value) in events {
            out.extend([0u8; EVENT_SIZE - 8]);
            out.extend(kind.to_ne_bytes());
            out.extend(code.to_ne_bytes());
            out.extend(value.to_ne_bytes());
        }
        out
    }

    #[test]
    fn a_pad_is_followed_until_it_is_unplugged() {
        let press = wire(&[(EV_KEY, BTN_A, 1), (EV_SYN, SYN_REPORT, 0)]);
        let lost = wire(&[(EV_SYN, SYN_DROPPED, 0), (EV_SYN, SYN_REPORT, 0)]);
        let mut source = Unplugged(vec![
            Err(ErrorKind::Interrupted.into()),
            Ok(press),
            Ok(lost),
        ]);
        let mut seen = Vec::new();
        follow(
            &mut source,
            &mut xpad(),
            |_, d| d.keys = bits(&[BTN_B]),
            |s| seen.push(s.buttons),
        );
        assert_eq!(seen, [0, xb::A, xb::B]);
    }

    #[test]
    fn ioctl_requests_match_the_kernels() {
        // EVIOCGID, EVIOCGNAME(256) and EVIOCGABS(0) from `input.h`.
        assert_eq!(ioctl_read(0x02, 8), 0x8008_4502);
        assert_eq!(ioctl_read(0x06, 256), 0x8100_4506);
        assert_eq!(ioctl_read(0x40, 24), 0x8018_4540);
    }
}
