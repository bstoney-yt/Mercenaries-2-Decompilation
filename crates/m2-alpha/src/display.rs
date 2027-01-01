//! The window on the monitor: windowed, borderless fullscreen or
//! exclusive fullscreen ([`DisplayMode`]), the modes the video screens
//! list, and putting the window into the one the player kept
//! ([`crate::pause::Video`]).
//!
//! - Windowed: a framed window, `[window] width` x `height` (no larger
//!   than the monitor).
//! - Borderless: fullscreen over the monitor at its own (desktop) mode;
//!   nothing on the monitor changes, so switching is quick.
//! - Exclusive: fullscreen with the monitor switched to `width` x `height`
//!   at `refresh` hertz (0: its own rate). A size or rate it doesn't offer
//!   falls back to that size at the nearest slower rate, then to the
//!   monitor's own mode, then to borderless; the log says which. On
//!   Windows this is winit's display-mode change under a topmost window
//!   (the swapchain stays wgpu's flip model, which the compositor hands
//!   the screen to directly); the monitor goes back to its own mode on
//!   leaving it and when the process ends.
//!
//! F11 and Alt+Enter (the PC convention) toggle between a window and the
//! last fullscreen kind used (borderless unless the settings or the menus
//! chose exclusive), keeping the window's size for coming back
//! ([`Display`]). A menu kept rate is fullscreen at that mode: exclusive,
//! or, at the monitor's own size and rate, the fullscreen kind in use
//! (borderless from a window).
//!
//! The window system may take a mode and leave the window at its size, as
//! XWayland did in play (issue 1750: 1280 x 720 kept, the picture still
//! 1920 x 1200). The surface always has the window's size, so in exclusive
//! the size of the mode taken is also the world's drawing size
//! ([`Display::picture`]), stretched to whatever window comes. Where a size can't be had (one
//! larger than the screen kept, or a window the system sizes itself), the
//! menus say so ([`Display::note`]), and the log says what was asked for and
//! what came ([`Display::settled`]).
//!
//! All of it is invented: the game's executable, which did this on the
//! PC, isn't read; the movie only shows the texts it is given (see
//! [`crate::pause`]).

use std::time::{Duration, Instant};

use winit::dpi::PhysicalSize;
use winit::monitor::{MonitorHandle, VideoModeHandle};
use winit::window::{Fullscreen, Window};

pub use crate::config::DisplayMode;
use crate::config::WindowConfig;
use crate::pause::{Mode, Video};

/// Millihertz to whole hertz, rounded (59.94 Hz is 60).
fn hz(millihertz: u32) -> u32 {
    (millihertz + 500) / 1000
}

/// The monitor's own refresh rate in hertz (60 if it doesn't say).
pub fn own_rate(monitor: Option<&MonitorHandle>) -> u32 {
    monitor
        .and_then(MonitorHandle::refresh_rate_millihertz)
        .map_or(60, hz)
}

/// The refresh rate of the monitor `window` is on, in millihertz, for the
/// log: none if the system doesn't say, where [`own_rate`] takes 60. On
/// Windows it comes in whole hertz (59.94 Hz may read 59 or 60).
pub fn refresh(window: &Window) -> Option<u32> {
    known(window.current_monitor()?.refresh_rate_millihertz())
}

/// A rate that is one: Windows gives 0 or 1 Hz for "the hardware's default".
fn known(millihertz: Option<u32>) -> Option<u32> {
    millihertz.filter(|&r| r > 1000)
}

/// The modes `monitor` offers, each size and rate once.
pub fn modes(monitor: Option<&MonitorHandle>) -> Vec<Mode> {
    let mut modes: Vec<Mode> = monitor
        .map(|m| {
            m.video_modes()
                .map(|v| Mode {
                    width: v.size().width,
                    height: v.size().height,
                    hz: hz(v.refresh_rate_millihertz()),
                })
                .collect()
        })
        .unwrap_or_default();
    modes.sort_unstable();
    modes.dedup();
    modes
}

/// The primary monitor's modes, without a window: for the offscreen
/// pictures (`--pause`), which have no event loop of their own. Only once
/// a run (winit allows one event loop).
pub fn primary_modes() -> Vec<Mode> {
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, EventLoop};
    use winit::window::WindowId;

    #[derive(Default)]
    struct Probe(Vec<Mode>);
    impl ApplicationHandler for Probe {
        fn resumed(&mut self, event_loop: &ActiveEventLoop) {
            self.0 = modes(event_loop.primary_monitor().as_ref());
            event_loop.exit();
        }
        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
    }
    let mut probe = Probe::default();
    if let Ok(event_loop) = EventLoop::new() {
        let _ = event_loop.run_app(&mut probe);
    }
    probe.0
}

/// A mode a monitor offers, as numbers to choose among.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Offer {
    width: u32,
    height: u32,
    hz: u32,
    depth: u16,
}

/// How [`pick`] found the mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    /// The size and rate asked for.
    Asked,
    /// The size, at another rate.
    OtherRate,
    /// The monitor's own mode (the size isn't offered).
    Own,
}

/// Which of `offers` exclusive fullscreen at `want` (width, height,
/// hertz) takes, on a monitor whose own mode is `own`: a zero size or
/// rate is the monitor's own. The size at that rate, else at the fastest
/// slower rate (else its slowest), else the monitor's own mode; the
/// deepest color of each. `None`: not even that (borderless, then).
fn pick(offers: &[Offer], want: (u32, u32, u32), own: (u32, u32, u32)) -> Option<(usize, Found)> {
    let (w, h) = if want.0 == 0 || want.1 == 0 {
        (own.0, own.1)
    } else {
        (want.0, want.1)
    };
    let rate = if want.2 == 0 { own.2 } else { want.2 };
    let best = |keep: &dyn Fn(&Offer) -> bool, key: &dyn Fn(&Offer) -> (i64, u16)| {
        offers
            .iter()
            .enumerate()
            .filter(|(_, o)| keep(o))
            .max_by_key(|(_, o)| key(o))
            .map(|(i, _)| i)
    };
    let sized = |o: &Offer| (o.width, o.height) == (w, h);
    if let Some(i) = best(&|o| sized(o) && o.hz == rate, &|o| (0, o.depth)) {
        return Some((i, Found::Asked));
    }
    // Slower rates first, the fastest of them; then the slowest faster one.
    let near = |o: &Offer| {
        if o.hz <= rate {
            (i64::from(o.hz), o.depth)
        } else {
            (-i64::from(o.hz) - 1_000_000, o.depth)
        }
    };
    if let Some(i) = best(&sized, &near) {
        return Some((i, Found::OtherRate));
    }
    best(&|o| (o.width, o.height, o.hz) == own, &|o| (0, o.depth)).map(|i| (i, Found::Own))
}

/// The size of the mode [`pick`] took of `offers`, which the world is drawn
/// at: not the size asked for, where the monitor doesn't offer it. `None`:
/// no mode taken (borderless), the window's own size.
fn picture_of(offers: &[Offer], picked: Option<(usize, Found)>) -> Option<(u32, u32)> {
    picked.map(|(i, _)| (offers[i].width, offers[i].height))
}

/// What was asked of the window.
#[derive(Clone, Debug, Default)]
pub struct Put {
    /// It in words, for the log.
    pub how: String,
    /// Exclusive's size, as taken ([`picture_of`]).
    picture: Option<(u32, u32)>,
    /// A window's size.
    window: Option<(u32, u32)>,
}

impl Put {
    fn new(how: impl Into<String>) -> Self {
        Self {
            how: how.into(),
            ..Self::default()
        }
    }
}

/// The monitor to open the window on: the primary. winit's X11 gives a
/// stand-in that lists no modes where none is marked primary, which a kept
/// exclusive mode can't be found on: the first real one, then.
pub fn first_monitor(event_loop: &winit::event_loop::ActiveEventLoop) -> Option<MonitorHandle> {
    let primary = event_loop.primary_monitor()?;
    if primary.video_modes().next().is_some() {
        return Some(primary);
    }
    let real = event_loop
        .available_monitors()
        .find(|m| m.video_modes().next().is_some());
    Some(real.unwrap_or(primary))
}

/// The monitor's own mode: its size and rate now.
fn own_mode(m: &MonitorHandle) -> (u32, u32, u32) {
    let s = m.size();
    (s.width, s.height, own_rate(Some(m)))
}

/// The fullscreen `mode` asks for on `monitor` (exclusive at `size` and
/// `rate`, see [`pick`]), `None` windowed; and what it is.
pub fn fullscreen_for(
    monitor: Option<MonitorHandle>,
    mode: DisplayMode,
    size: (u32, u32),
    rate: u32,
) -> (Option<Fullscreen>, Put) {
    match mode {
        DisplayMode::Windowed => (None, Put::new("windowed")),
        DisplayMode::Borderless => (
            Some(Fullscreen::Borderless(monitor)),
            Put::new("borderless fullscreen at the monitor's own mode"),
        ),
        DisplayMode::Exclusive => {
            let Some(m) = monitor else {
                return (
                    Some(Fullscreen::Borderless(None)),
                    Put::new("borderless fullscreen (no monitor to change the mode of)"),
                );
            };
            let handles: Vec<VideoModeHandle> = m.video_modes().collect();
            let offers: Vec<Offer> = handles
                .iter()
                .map(|v| Offer {
                    width: v.size().width,
                    height: v.size().height,
                    hz: hz(v.refresh_rate_millihertz()),
                    depth: v.bit_depth(),
                })
                .collect();
            let picked = pick(&offers, (size.0, size.1, rate), own_mode(&m));
            let picture = picture_of(&offers, picked);
            match picked {
                Some((i, found)) => {
                    let o = offers[i];
                    let how = match found {
                        Found::Asked => String::new(),
                        Found::OtherRate => format!(" ({rate} Hz isn't offered at that size)"),
                        Found::Own => format!(
                            " ({}x{} isn't offered: the monitor's own mode)",
                            size.0, size.1
                        ),
                    };
                    (
                        Some(Fullscreen::Exclusive(handles[i].clone())),
                        Put {
                            picture,
                            ..Put::new(format!(
                                "exclusive fullscreen at {}x{} {} Hz{how}",
                                o.width, o.height, o.hz
                            ))
                        },
                    )
                }
                None => (
                    Some(Fullscreen::Borderless(Some(m))),
                    Put::new("borderless fullscreen (the monitor lists no mode to switch to)"),
                ),
            }
        }
    }
}

/// The fullscreen kind `window` is in.
pub fn mode(window: &Window) -> DisplayMode {
    match window.fullscreen() {
        Some(Fullscreen::Exclusive(_)) => DisplayMode::Exclusive,
        Some(Fullscreen::Borderless(_)) => DisplayMode::Borderless,
        None => DisplayMode::Windowed,
    }
}

/// How `window` is shown now, by its own size.
fn current(window: &Window) -> Video {
    let size = window.inner_size();
    let fullscreen = match window.fullscreen() {
        Some(Fullscreen::Exclusive(mode)) => Some(hz(mode.refresh_rate_millihertz())),
        Some(Fullscreen::Borderless(_)) => Some(own_rate(window.current_monitor().as_ref())),
        None => None,
    };
    Video {
        width: size.width,
        height: size.height,
        fullscreen,
    }
}

/// A window of `size` that fits on `monitor` with its frame: no more
/// than nine tenths of the monitor's own mode either way (scaled down
/// whole, keeping its shape), nor smaller than 320 x 200.
pub fn fit(size: (u32, u32), monitor: Option<&MonitorHandle>) -> PhysicalSize<u32> {
    let room = monitor.map(|m| (m.size().width * 9 / 10, m.size().height * 9 / 10));
    let (w, h) = fit_in(size, room);
    PhysicalSize::new(w, h)
}

fn fit_in((w, h): (u32, u32), room: Option<(u32, u32)>) -> (u32, u32) {
    let (w, h) = (w.max(320), h.max(200));
    match room {
        Some((rw, rh)) if rw > 0 && rh > 0 && (w > rw || h > rh) => {
            let scale = (f64::from(rw) / f64::from(w)).min(f64::from(rh) / f64::from(h));
            (
                ((f64::from(w) * scale) as u32).max(1),
                ((f64::from(h) * scale) as u32).max(1),
            )
        }
        _ => (w, h),
    }
}

/// The mode a kept [`Video`] means, from `now` (the window's): a window;
/// fullscreen at the monitor's own size and rate (`own`) is the kind in
/// use, borderless from a window; at any other mode, exclusive.
fn mode_of_video(v: Video, own: (u32, u32, u32), now: DisplayMode) -> DisplayMode {
    match v.fullscreen {
        None => DisplayMode::Windowed,
        Some(rate) if (v.width, v.height, rate) == own => match now {
            DisplayMode::Windowed => DisplayMode::Borderless,
            full => full,
        },
        Some(_) => DisplayMode::Exclusive,
    }
}

/// The window, as putting a choice into it needs it: the tests stand one
/// in that keeps its size.
pub trait Screen {
    /// Its size, and fullscreen's rate.
    fn current(&self) -> Video;
    fn shown(&self) -> Shown;
    /// Asks for `mode` at `size` and `rate` ([`show`]); what was asked.
    fn ask(&self, mode: DisplayMode, size: (u32, u32), rate: u32) -> Put;
}

impl Screen for Window {
    fn current(&self) -> Video {
        current(self)
    }

    fn shown(&self) -> Shown {
        Shown::of(self)
    }

    fn ask(&self, mode: DisplayMode, size: (u32, u32), rate: u32) -> Put {
        show(self, mode, size, rate)
    }
}

/// Puts `window` into `mode` (a window of `size`, or exclusive at `size`
/// and `rate`); what it asked for.
fn show(window: &Window, mode: DisplayMode, size: (u32, u32), rate: u32) -> Put {
    let monitor = window.current_monitor();
    let (full, put) = fullscreen_for(monitor.clone(), mode, size, rate);
    match full {
        Some(full) => {
            set_pending(None);
            window.set_fullscreen(Some(full));
            put
        }
        None => {
            // Out of exclusive, the monitor is still at its mode, not
            // the desktop's a window fits on: the size was fitted when
            // it was a window, or at the start.
            let size = if self::mode(window) == DisplayMode::Exclusive {
                size
            } else {
                let s = fit(size, monitor.as_ref());
                (s.width, s.height)
            };
            window.set_fullscreen(None);
            window.set_maximized(false);
            let _ = window.request_inner_size(PhysicalSize::new(size.0, size.1));
            set_pending(Some((size, 3)));
            Put {
                window: Some(size),
                ..Put::new(format!("a {}x{} window", size.0, size.1))
            }
        }
    }
}

/// Back to a window: the size asked for, and how many more times to ask.
/// Leaving fullscreen, Windows puts back the place the window had before
/// it, which can come after our size and undo it (a window created
/// fullscreen had no place but its first). One window a process.
static PENDING: std::sync::Mutex<Option<((u32, u32), u8)>> = std::sync::Mutex::new(None);

fn set_pending(p: Option<((u32, u32), u8)>) {
    if let Ok(mut pending) = PENDING.lock() {
        *pending = p;
    }
}

/// What a window reports of itself.
#[derive(Clone, Copy, Debug)]
pub struct Shown {
    mode: DisplayMode,
    size: (u32, u32),
    /// The monitor's mode; `None` while the window system hasn't said which
    /// monitor the window is on (Wayland, until its first frames are up).
    monitor: Option<(u32, u32, u32)>,
}

impl Shown {
    fn of(window: &Window) -> Self {
        let size = window.inner_size();
        Self {
            mode: mode(window),
            size: (size.width, size.height),
            monitor: window.current_monitor().as_ref().map(own_mode),
        }
    }

    fn text(self) -> String {
        let (w, h) = self.size;
        match self.monitor {
            Some((mw, mh, mhz)) => {
                let mode = self.mode.text();
                format!("{mode}, window {w}x{h}, monitor {mw}x{mh} {mhz} Hz")
            }
            // A fullscreen reported is true; "windowed" may only mean the
            // fullscreen asked for isn't confirmed yet.
            None if self.mode.is_fullscreen() => {
                let mode = self.mode.text();
                format!("{mode}, window {w}x{h}, monitor not reported yet")
            }
            None => format!("window {w}x{h}, monitor and mode not reported yet"),
        }
    }
}

/// What `window` is on, for the log: its mode, its size and the
/// monitor's mode now.
pub fn describe(window: &Window) -> String {
    Shown::of(window).text()
}

/// Frames to wait for the monitor before the start is logged without it.
const START_FRAMES: u8 = 120;

/// The second start line, for a window that didn't say its monitor at
/// first: once it does, or after `frames` runs out.
fn late_start(shown: Shown, frames: u8) -> Option<String> {
    (shown.monitor.is_some() || frames == 0).then(|| format!("display: start: {}", shown.text()))
}

/// How long the window system is given to settle before what came of a
/// choice is said (invented: a mode change can take most of a second).
const SETTLE: Duration = Duration::from_secs(1);

/// How long the menus show [`Display::note`] (invented).
const NOTE: Duration = Duration::from_secs(12);

/// A choice asked of the window, until what came of it is said.
#[derive(Clone, Debug)]
struct Asked {
    /// Who asked, for the log.
    who: String,
    mode: DisplayMode,
    size: (u32, u32),
    /// Hertz; 0 is the monitor's own.
    rate: u32,
    /// A menu asked, which says it if it can't be had.
    menu: bool,
    /// When to say what came of it.
    due: Instant,
}

/// What a menu says of `size` asked for in `mode`, the window having come to
/// `window` and the world being drawn at `drawn`; `None` if it was had, or
/// needs no saying.
fn note_for(
    mode: DisplayMode,
    size: (u32, u32),
    window: (u32, u32),
    drawn: (u32, u32),
) -> Option<String> {
    let text = |(w, h): (u32, u32)| format!("{w} x {h}");
    if size == window {
        return None;
    }
    let (asked, window_text) = (text(size), text(window));
    match mode {
        DisplayMode::Borderless => None,
        DisplayMode::Windowed => Some(format!(
            "A {asked} window can't be had here: the window is {window_text}, and the game is \
             drawn at that size."
        )),
        DisplayMode::Exclusive if drawn == size => Some(format!(
            "The game world is now drawn at {asked}. This display keeps the screen at \
             {window_text}, so the picture is stretched to it."
        )),
        DisplayMode::Exclusive => Some(format!(
            "{asked} can't be shown here: this display keeps the screen at {window_text}. The \
             game world is drawn at {}.",
            text(drawn)
        )),
    }
}

/// How the window is shown and drawn to: what F11 and Alt+Enter go back and
/// forth between, the size the world is drawn at, and what was last asked.
#[derive(Clone, Debug)]
pub struct Display {
    /// The size of the exclusive mode taken, which the world is drawn at
    /// whether or not the window takes it.
    picture: Option<(u32, u32)>,
    asked: Option<Asked>,
    /// What the menus say, and until when.
    note: Option<(String, Instant)>,
    /// The window's size to come back to (its place winit keeps).
    windowed: (u32, u32),
    /// The fullscreen kind to go to from a window.
    full: DisplayMode,
    /// Exclusive's size and rate (0: the monitor's own).
    exclusive: (u32, u32, u32),
    /// Frames left to wait to report the start, if it isn't reported.
    unreported: Option<u8>,
}

impl Display {
    pub fn new(config: &WindowConfig) -> Self {
        let size = (config.width, config.height);
        Self {
            picture: None,
            asked: None,
            note: None,
            unreported: None,
            windowed: size,
            full: match config.mode {
                DisplayMode::Windowed => DisplayMode::Borderless,
                full => full,
            },
            exclusive: match config.mode {
                DisplayMode::Exclusive => (size.0, size.1, config.refresh),
                _ => (0, 0, 0),
            },
        }
    }

    /// The start line for the window just made, asked for `put`. Where the
    /// window doesn't know its monitor yet, [`Self::drawn`] reports again.
    pub fn start(&mut self, screen: &impl Screen, put: &Put, config: &WindowConfig) -> String {
        self.picture = put.picture;
        let shown = screen.shown();
        self.unreported = shown.monitor.is_none().then_some(START_FRAMES);
        let size = (config.width, config.height);
        self.expect("start", (config.mode, size, config.refresh), false);
        format!("display: start {}: {}", put.how, shown.text())
    }

    /// After a frame: the start line still owed, once it can be told.
    pub fn drawn(&mut self, window: &Window) -> Option<String> {
        let frames = self.unreported?;
        let line = late_start(Shown::of(window), frames);
        self.unreported = line.is_none().then(|| frames - 1);
        line
    }

    /// The size to draw the world at, if the player chose one the window may
    /// not have; the window's own otherwise.
    pub fn picture(&self) -> Option<(u32, u32)> {
        self.picture
    }

    /// How the game is shown now, for the video screens: the window's size
    /// and rate, or the size the world is drawn at in it.
    pub fn video(&self, screen: &impl Screen) -> Video {
        let v = screen.current();
        let (width, height) = m2_render::world_size((v.width, v.height), self.picture, 1.0);
        Video { width, height, ..v }
    }

    /// Puts `screen` into the `video` a menu (`who`) kept, and the settings
    /// with it; what it asked for, for the log. The surface follows the
    /// window; the world takes [`Self::picture`] at the next frame.
    pub fn apply(
        &mut self,
        screen: &impl Screen,
        who: &str,
        video: Video,
        config: &mut WindowConfig,
    ) -> String {
        let shown = screen.shown();
        let mode = mode_of_video(video, shown.monitor.unwrap_or((0, 0, 0)), shown.mode);
        let size = (video.width, video.height);
        let rate = match mode {
            DisplayMode::Exclusive => video.fullscreen.unwrap_or(0),
            _ => 0,
        };
        config.mode = mode;
        (config.width, config.height) = size;
        config.refresh = rate;
        let put = screen.ask(mode, size, rate);
        self.picture = put.picture;
        self.expect(who, (mode, size, rate), true);
        put.how
    }

    /// `asked` (mode, size, rate) was asked of the window by `who`:
    /// [`Self::settled`] says what came of it.
    fn expect(
        &mut self,
        who: &str,
        (mode, size, rate): (DisplayMode, (u32, u32), u32),
        menu: bool,
    ) {
        self.note = None;
        self.asked = Some(Asked {
            who: who.to_owned(),
            mode,
            size,
            rate,
            menu,
            due: Instant::now() + SETTLE,
        });
    }

    /// After a frame: once the window has had time to settle, the log line
    /// that says what was asked for and what came: the window, the surface
    /// and the images the world is drawn into.
    pub fn settled(
        &mut self,
        screen: &impl Screen,
        surface: (u32, u32),
        world: (u32, u32),
        now: Instant,
    ) -> Option<String> {
        let a = self.asked.take_if(|a| a.due <= now)?;
        let shown = screen.shown();
        if a.menu {
            let drawn = m2_render::world_size(shown.size, self.picture, 1.0);
            self.note = note_for(a.mode, a.size, shown.size, drawn).map(|n| (n, now + NOTE));
        }
        let rate = match (a.mode, a.rate) {
            (DisplayMode::Exclusive, 1..) => format!(" {} Hz", a.rate),
            (DisplayMode::Exclusive, 0) => " at the monitor's own rate".into(),
            _ => String::new(),
        };
        Some(format!(
            "display: {}: asked for {}{}{rate}; got {}, surface {}x{}, world drawn at {}x{}",
            a.who,
            a.mode.text(),
            match a.mode {
                // The monitor's own size: none was asked for.
                DisplayMode::Borderless => String::new(),
                _ => format!(" {}x{}", a.size.0, a.size.1),
            },
            shown.text(),
            surface.0,
            surface.1,
            world.0,
            world.1,
        ))
    }

    /// What the menus have to say of the last size chosen in them, for a
    /// while: that the screen didn't take it, and what is drawn instead.
    pub fn note(&self, now: Instant) -> Option<&str> {
        let (text, until) = self.note.as_ref()?;
        (now < *until).then_some(text)
    }

    /// The window was resized: as a plain window (not fullscreen,
    /// maximized or minimized), the size to come back to.
    pub fn resized(&mut self, window: &Window, size: PhysicalSize<u32>) {
        let plain = window.fullscreen().is_none()
            && !window.is_maximized()
            && window.is_minimized() != Some(true);
        // A `Resized` can carry a size the window has already left (on
        // the way in or out of fullscreen); the window's own is the one.
        let inner = window.inner_size();
        if !plain || size != inner || size.width == 0 || size.height == 0 {
            return;
        }
        let now = (size.width, size.height);
        let pending = PENDING.lock().ok().and_then(|p| *p);
        match pending {
            Some((asked, tries)) if asked != now && tries > 0 => {
                set_pending(Some((asked, tries - 1)));
                let _ = window.request_inner_size(PhysicalSize::new(asked.0, asked.1));
                return;
            }
            Some(_) => set_pending(None),
            None => {}
        }
        // Our own size fitted to a small monitor isn't the player's: the
        // size asked for stays, to fit whole on a larger one next time.
        let fitted = fit(self.windowed, window.current_monitor().as_ref());
        if now != (fitted.width, fitted.height) {
            self.windowed = now;
        }
    }

    /// F11 or Alt+Enter: a window to the fullscreen kind last used, or
    /// fullscreen to a window, and the settings with it; what it did.
    pub fn toggle(&mut self, window: &Window, config: &mut WindowConfig) -> String {
        let now = window.fullscreen();
        let to = match &now {
            None => self.full,
            Some(Fullscreen::Borderless(_)) => {
                self.full = DisplayMode::Borderless;
                DisplayMode::Windowed
            }
            Some(Fullscreen::Exclusive(m)) => {
                self.full = DisplayMode::Exclusive;
                self.exclusive = (
                    m.size().width,
                    m.size().height,
                    hz(m.refresh_rate_millihertz()),
                );
                DisplayMode::Windowed
            }
        };
        self.set(window, to, config)
    }

    /// Puts `window` into `mode` (the menus' choice of the three), and the
    /// settings with it: a window at the size it had, exclusive at the
    /// mode last used (the monitor's own at first); what it did.
    pub fn set(&mut self, window: &Window, mode: DisplayMode, config: &mut WindowConfig) -> String {
        if mode.is_fullscreen() {
            self.full = mode;
        }
        if let Some(Fullscreen::Exclusive(m)) = window.fullscreen() {
            self.exclusive = (
                m.size().width,
                m.size().height,
                hz(m.refresh_rate_millihertz()),
            );
        }
        let (size, rate) = match mode {
            DisplayMode::Windowed => (self.windowed, 0),
            DisplayMode::Borderless => (self.windowed, 0),
            DisplayMode::Exclusive => ((self.exclusive.0, self.exclusive.1), self.exclusive.2),
        };
        let put = show(window, mode, size, rate);
        self.picture = put.picture;
        self.expect("window", (mode, put.window.unwrap_or(size), rate), false);
        config.mode = mode;
        if mode == DisplayMode::Exclusive {
            // The mode it took (a size it asked for may not be offered).
            if let Some(Fullscreen::Exclusive(m)) = window.fullscreen() {
                (config.width, config.height) = (m.size().width, m.size().height);
                config.refresh = hz(m.refresh_rate_millihertz());
                let took = (config.width, config.height);
                self.expect("window", (mode, took, config.refresh), false);
                return put.how;
            }
        }
        (config.width, config.height) = size;
        config.refresh = rate;
        put.how
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// A mode, size and rate.
    type Ask = (DisplayMode, (u32, u32), u32);

    /// A window on a 1920 x 1200 monitor: `takes` a size asked for, or keeps
    /// its own whatever the mode, as XWayland did in play.
    struct Stub {
        takes: bool,
        /// The modes its monitor lists.
        offers: Vec<Offer>,
        now: Cell<Ask>,
        asked: RefCell<Vec<Ask>>,
    }

    impl Stub {
        fn new(takes: bool, mode: DisplayMode) -> Self {
            Self {
                takes,
                offers: [(1920, 1200), (1280, 720), (2560, 1440), (1600, 900)]
                    .map(|(w, h)| offer(w, h, 60, 32))
                    .into(),
                now: Cell::new((mode, (1920, 1200), 60)),
                asked: RefCell::default(),
            }
        }
    }

    impl Screen for Stub {
        fn current(&self) -> Video {
            let (mode, (width, height), rate) = self.now.get();
            Video {
                width,
                height,
                fullscreen: mode.is_fullscreen().then_some(rate),
            }
        }

        fn shown(&self) -> Shown {
            let (mode, size, _) = self.now.get();
            Shown {
                mode,
                size,
                monitor: Some((1920, 1200, 60)),
            }
        }

        fn ask(&self, mode: DisplayMode, size: (u32, u32), rate: u32) -> Put {
            self.asked.borrow_mut().push((mode, size, rate));
            let took = if self.takes && mode != DisplayMode::Borderless {
                size
            } else {
                (1920, 1200)
            };
            self.now
                .set((mode, took, if rate == 0 { 60 } else { rate }));
            Put {
                picture: (mode == DisplayMode::Exclusive)
                    .then(|| pick(&self.offers, (size.0, size.1, rate), (1920, 1200, 60)))
                    .and_then(|picked| picture_of(&self.offers, picked)),
                ..Put::default()
            }
        }
    }

    fn video(width: u32, height: u32, fullscreen: Option<u32>) -> Video {
        Video {
            width,
            height,
            fullscreen,
        }
    }

    /// The size the renderer makes the world's images at (`frame`'s calls).
    fn world(d: &Display, s: &Stub) -> (u32, u32) {
        m2_render::world_size(s.shown().size, d.picture(), 1.0)
    }

    fn settle(d: &mut Display, s: &Stub) -> (Option<String>, Option<String>) {
        let size = s.shown().size;
        assert_eq!(d.settled(s, size, world(d, s), Instant::now()), None);
        let later = Instant::now() + SETTLE;
        let line = d.settled(s, size, world(d, s), later);
        (line, d.note(later).map(str::to_owned))
    }

    /// Issue 1750: exclusive fullscreen on a window system that takes the
    /// mode and leaves the window as it was.
    #[test]
    fn a_resolution_is_drawn_at_once_where_the_window_keeps_its_size() {
        let mut config = WindowConfig {
            width: 1920,
            height: 1200,
            mode: DisplayMode::Exclusive,
            refresh: 60,
            ..WindowConfig::default()
        };
        let s = Stub::new(false, DisplayMode::Exclusive);
        let mut d = started(&config, &s);
        assert_eq!(world(&d, &s), (1920, 1200));
        let v = video(1280, 720, Some(60));
        d.apply(&s, "pause", v, &mut config);
        assert_eq!(
            *s.asked.borrow(),
            [(DisplayMode::Exclusive, (1280, 720), 60)]
        );
        assert_eq!(world(&d, &s), (1280, 720));
        // The menu goes on from the choice, not from the window.
        assert_eq!(d.video(&s), v);
        let (line, note) = settle(&mut d, &s);
        assert_eq!(
            line.unwrap(),
            "display: pause: asked for Fullscreen 1280x720 60 Hz; got Fullscreen, window \
             1920x1200, monitor 1920x1200 60 Hz, surface 1920x1200, world drawn at 1280x720"
        );
        assert!(note.unwrap().contains("drawn at 1280 x 720"));
        // Said once, and the note goes.
        let much_later = Instant::now() + SETTLE + NOTE + NOTE;
        assert_eq!(d.settled(&s, (1, 1), (1, 1), much_later), None);
        assert_eq!(d.note(much_later), None);

        // After a restart, from the settings file.
        let kept = crate::config::Config {
            window: config,
            ..Default::default()
        };
        let back: crate::config::Config = toml::from_str(&kept.to_toml()).unwrap();
        let again = started(&back.window, &s);
        assert_eq!(back.window.mode, DisplayMode::Exclusive);
        assert_eq!(world(&again, &s), (1280, 720));
    }

    /// The game started with `config` in a window that comes up as `s`.
    fn started(config: &WindowConfig, s: &Stub) -> Display {
        let mut d = Display::new(config);
        let put = s.ask(config.mode, (config.width, config.height), config.refresh);
        s.asked.borrow_mut().clear();
        d.start(s, &put, config);
        d
    }

    /// A settings file from another monitor, or the default size: the world
    /// is drawn at the mode taken, not at the size refused.
    #[test]
    fn a_kept_size_the_monitor_lacks_starts_at_its_own() {
        let config = WindowConfig {
            width: 1366,
            height: 768,
            mode: DisplayMode::Exclusive,
            ..WindowConfig::default()
        };
        let mut s = Stub::new(false, DisplayMode::Exclusive);
        assert_eq!(started(&config, &s).picture(), Some((1920, 1200)));
        // No mode to switch to at all: borderless, at the window's size.
        s.offers.clear();
        let d = started(&config, &s);
        assert_eq!(d.picture(), None);
        assert_eq!(world(&d, &s), (1920, 1200));
    }

    /// A choice too large for the window one way only: the video screen
    /// shows a size the monitor lists, with its rates to step through.
    #[test]
    fn the_video_screen_never_mixes_two_sizes() {
        let mut config = WindowConfig::default();
        let mut d = Display::new(&config);
        let s = Stub::new(false, DisplayMode::Exclusive);
        d.apply(&s, "pause", video(1600, 900, Some(60)), &mut config);
        s.now.set((DisplayMode::Exclusive, (1280, 1024), 60));
        assert_eq!(world(&d, &s), (1280, 1024));
        let v = d.video(&s);
        assert_eq!(v, video(1280, 1024, Some(60)));
        let modes = [Mode {
            width: 1280,
            height: 1024,
            hz: 60,
        }];
        assert_eq!(
            crate::pause::rates(&modes, (v.width, v.height)),
            [Some(60), None]
        );
    }

    #[test]
    fn a_resolution_the_window_takes_needs_no_note() {
        for (v, mode) in [
            (video(1280, 720, Some(60)), DisplayMode::Exclusive),
            (video(1280, 720, None), DisplayMode::Windowed),
            (video(1920, 1200, Some(60)), DisplayMode::Borderless),
        ] {
            let mut config = WindowConfig::default();
            let mut d = Display::new(&config);
            let s = Stub::new(true, DisplayMode::Windowed);
            d.apply(&s, "front end", v, &mut config);
            assert_eq!(config.mode, mode);
            assert_eq!(world(&d, &s), (v.width, v.height));
            assert_eq!(d.video(&s), v);
            let (line, note) = settle(&mut d, &s);
            assert!(line.is_some());
            assert_eq!(note, None, "{v:?}");
        }
    }

    #[test]
    fn a_size_that_cannot_be_had_is_said_plainly() {
        let mut config = WindowConfig::default();
        let mut d = Display::new(&config);
        let s = Stub::new(false, DisplayMode::Borderless);
        // Larger than the screen kept.
        d.apply(&s, "pause", video(2560, 1440, Some(60)), &mut config);
        assert_eq!(world(&d, &s), (1920, 1200));
        let note = settle(&mut d, &s).1.unwrap();
        assert!(
            note.starts_with("2560 x 1440 can't be shown here"),
            "{note}"
        );
        assert!(note.ends_with("drawn at 1920 x 1200."), "{note}");
        // A window the window system sizes itself: drawn at the size it has.
        d.apply(&s, "pause", video(1280, 720, None), &mut config);
        assert_eq!(world(&d, &s), (1920, 1200));
        let note = settle(&mut d, &s).1.unwrap();
        assert!(
            note.starts_with("A 1280 x 720 window can't be had"),
            "{note}"
        );
    }

    fn offer(width: u32, height: u32, hz: u32, depth: u16) -> Offer {
        Offer {
            width,
            height,
            hz,
            depth,
        }
    }

    const OWN: (u32, u32, u32) = (1920, 1080, 60);

    fn offers() -> Vec<Offer> {
        vec![
            offer(1920, 1080, 60, 32),
            offer(1920, 1080, 60, 16),
            offer(1920, 1080, 144, 32),
            offer(1280, 720, 60, 32),
            offer(1280, 720, 120, 32),
            offer(1024, 768, 75, 32),
        ]
    }

    #[test]
    fn rates_round_to_whole_hertz() {
        assert_eq!(hz(59_940), 60);
        assert_eq!(hz(164_999), 165);
        assert_eq!(hz(143_856), 144);
        assert_eq!(own_rate(None), 60);
        // The log says so instead of taking 60.
        assert_eq!(known(None), None);
        assert_eq!(known(Some(0)), None);
        assert_eq!(known(Some(1000)), None);
        assert_eq!(known(Some(59_940)), Some(59_940));
        assert!(modes(None).is_empty());
    }

    #[test]
    fn exclusive_takes_the_mode_asked_for_at_its_deepest_color() {
        let o = offers();
        assert_eq!(pick(&o, (1920, 1080, 144), OWN), Some((2, Found::Asked)));
        assert_eq!(pick(&o, (1280, 720, 60), OWN), Some((3, Found::Asked)));
        // Zero is the monitor's own: size, rate or both; 32 bits over 16.
        assert_eq!(pick(&o, (0, 0, 0), OWN), Some((0, Found::Asked)));
        assert_eq!(pick(&o, (1920, 1080, 0), OWN), Some((0, Found::Asked)));
        assert_eq!(pick(&o, (0, 0, 144), OWN), Some((2, Found::Asked)));
    }

    #[test]
    fn exclusive_falls_back_to_a_near_rate_then_the_monitors_own() {
        let o = offers();
        // 100 Hz at 1280x720: the fastest slower rate, 60.
        assert_eq!(pick(&o, (1280, 720, 100), OWN), Some((3, Found::OtherRate)));
        // 50 Hz: nothing slower, so the slowest faster one.
        assert_eq!(pick(&o, (1024, 768, 50), OWN), Some((5, Found::OtherRate)));
        assert_eq!(
            pick(&o, (1920, 1080, 240), OWN),
            Some((2, Found::OtherRate))
        );
        // A size it doesn't offer: the monitor's own mode.
        assert_eq!(pick(&o, (1600, 900, 60), OWN), Some((0, Found::Own)));
        // Nothing at all: borderless.
        assert_eq!(pick(&[], (1600, 900, 60), OWN), None);
        assert_eq!(pick(&o[3..], (1600, 900, 60), OWN), None);
    }

    #[test]
    fn a_window_fits_on_the_monitor_with_its_frame() {
        let room = Some((2304, 1296)); // nine tenths of 2560 x 1440
        assert_eq!(fit_in((1280, 720), room), (1280, 720));
        assert_eq!(fit_in((2304, 1296), room), (2304, 1296));
        // Too big: scaled down whole, its shape kept.
        assert_eq!(fit_in((2560, 1440), room), (2304, 1296));
        assert_eq!(fit_in((4000, 3000), room), (1728, 1296));
        assert_eq!(fit_in((10, 10), room), (320, 200));
        assert_eq!(fit_in((4000, 3000), None), (4000, 3000));
    }

    #[test]
    fn a_kept_video_means_a_mode() {
        let window = Video {
            width: 1280,
            height: 720,
            fullscreen: None,
        };
        let own = Video {
            width: 1920,
            height: 1080,
            fullscreen: Some(60),
        };
        let other = Video {
            width: 1280,
            height: 720,
            fullscreen: Some(60),
        };
        use DisplayMode::*;
        for now in DisplayMode::ALL {
            assert_eq!(mode_of_video(window, OWN, now), Windowed);
            assert_eq!(mode_of_video(other, OWN, now), Exclusive);
        }
        assert_eq!(mode_of_video(own, OWN, Windowed), Borderless);
        assert_eq!(mode_of_video(own, OWN, Borderless), Borderless);
        assert_eq!(mode_of_video(own, OWN, Exclusive), Exclusive);
    }

    #[test]
    fn the_start_line_waits_for_the_monitor() {
        // Wayland before the first frames: no monitor, and not yet
        // fullscreen; neither is claimed.
        let mut shown = Shown {
            mode: DisplayMode::Windowed,
            size: (1920, 1200),
            monitor: None,
        };
        assert_eq!(
            shown.text(),
            "window 1920x1200, monitor and mode not reported yet"
        );
        assert_eq!(late_start(shown, 5), None);
        assert_eq!(
            late_start(shown, 0).unwrap(),
            "display: start: window 1920x1200, monitor and mode not reported yet"
        );
        shown.mode = DisplayMode::Borderless;
        assert_eq!(
            shown.text(),
            format!(
                "{}, window 1920x1200, monitor not reported yet",
                DisplayMode::Borderless.text()
            )
        );
        shown.monitor = Some((1920, 1200, 60));
        assert_eq!(
            late_start(shown, 5).unwrap(),
            format!(
                "display: start: {}, window 1920x1200, monitor 1920x1200 60 Hz",
                DisplayMode::Borderless.text()
            )
        );
    }

    #[test]
    fn display_starts_from_the_settings() {
        let mut config = WindowConfig::default();
        let d = Display::new(&config);
        assert_eq!(
            (d.windowed, d.full, d.exclusive),
            ((1600, 900), DisplayMode::Borderless, (0, 0, 0))
        );
        config.mode = DisplayMode::Exclusive;
        (config.width, config.height, config.refresh) = (1280, 720, 120);
        let d = Display::new(&config);
        assert_eq!(
            (d.full, d.exclusive),
            (DisplayMode::Exclusive, (1280, 720, 120))
        );
    }
}
