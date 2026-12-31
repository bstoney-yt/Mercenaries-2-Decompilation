//! Sound: the game's sound banks and streamed music and ambience, mixed in
//! software.
//!
//! [`Mixer`] holds the playing voices and fills an interleaved stereo
//! buffer for whatever audio device the game opens (the device is the
//! game's concern; this module has no platform code). Voices play a
//! [`SoundBuffer`] once or looped, at a pitch, either flat (music, the HUD)
//! or placed in the world, where they fade with distance and pan around
//! the listener.
//!
//! [`SoundLibrary`] reads banks by the name of the block they sit in
//! (`wpn_assaultrifle`, `veh_jeep`, `amb_citymed`, ...), and [`Streams`]
//! decodes tracks from `data/Audios/music.pws` and `ambience.pws`.
//!
//! # Provenance
//!
//! Formats as `m2_assets::sound` decodes them. From the 360 code: how a
//! sound read from a cue record fades with distance ([`Falloff`]). The
//! mixing and panning are ordinary game-audio practice, not the game's,
//! and so is the fade of a sound with no record ([`Falloff::default`]).
//! Invented: the fires' shared limit ([`FIRE_CEILING`]) and their share of
//! the waves ([`FIRE_WAVES`]), and the whole mix's limiter
//! ([`Mixer::take_peaks`]).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::Arc;

use m2_assets::sound::{SOUND_BANK_TYPE, decode_xbox_adpcm};
use m2_assets::voice::{CUE_TABLE_TYPE, CueStart, VariantMemory, start_cue};
use m2_assets::{BlockContents, CueTable, SoundBank, StreamIndex, name_hash};
use m2_math::glam::Vec3;

use crate::assets::{AssetError, AssetSource, Install};

/// Decoded 16-bit samples, channels interleaved.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundBuffer {
    pub hash: u32,
    pub channels: u16,
    pub rate: u32,
    pub samples: Arc<[i16]>,
}

impl SoundBuffer {
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }

    pub fn seconds(&self) -> f32 {
        self.frames() as f32 / self.rate.max(1) as f32
    }

    /// Root-mean-square level, 0 to 1.
    pub fn loudness(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let sum: f64 = self
            .samples
            .iter()
            .map(|&s| (f64::from(s) / 32768.0).powi(2))
            .sum();
        (sum / self.samples.len() as f64).sqrt() as f32
    }

    /// Root-mean-square level of its loudest tenth of a second, 0 to 1:
    /// how loud a short sound (a shot) strikes, whatever its tail.
    pub fn punch(&self) -> f32 {
        let ch = usize::from(self.channels.max(1));
        let n = (self.rate as usize / 10).max(1) * ch;
        self.samples
            .chunks(n)
            .map(|w| {
                let sum: f64 = w.iter().map(|&s| (f64::from(s) / 32768.0).powi(2)).sum();
                (sum / w.len() as f64).sqrt() as f32
            })
            .fold(0.0, f32::max)
    }

    /// Level of each tenth of the sound, dB below full scale (silence is
    /// -100).
    pub fn tenths_db(&self) -> Vec<f32> {
        let n = self.frames();
        let tenth = (n / 10).max(1);
        (0..10)
            .map(|k| self.window_db(k * tenth, ((k + 1) * tenth).min(n)))
            .collect()
    }

    /// Level of frames `from..to`, dB below full scale (all channels).
    fn window_db(&self, from: usize, to: usize) -> f32 {
        let ch = usize::from(self.channels.max(1));
        let samples = self.samples.get(from * ch..to * ch).unwrap_or_default();
        if samples.is_empty() {
            return -100.0;
        }
        let sum: f64 = samples
            .iter()
            .map(|&s| (f64::from(s) / 32768.0).powi(2))
            .sum();
        let rms = (sum / samples.len() as f64).sqrt();
        if rms <= 1e-5 {
            -100.0
        } else {
            (20.0 * rms.log10()) as f32
        }
    }

    /// Whether its level holds steady, as an engine's loop does: from
    /// tenth to tenth, and over 0.1 s windows (between their quietest and
    /// loudest tenth, so single clicks don't count).
    pub fn is_steady(&self) -> bool {
        let tenths = self.tenths_db();
        let (lo, hi) = tenths
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &d| (lo.min(d), hi.max(d)));
        if hi - lo > STEADY_TENTHS {
            return false;
        }
        let w = (self.rate as usize / 10).max(1);
        let mut windows: Vec<f32> = (0..self.frames() / w)
            .map(|k| self.window_db(k * w, (k + 1) * w))
            .collect();
        if windows.len() < 10 {
            return false;
        }
        windows.sort_by(f32::total_cmp);
        let (p10, p90) = (windows[windows.len() / 10], windows[windows.len() * 9 / 10]);
        p90 - p10 <= STEADY_WINDOWS
    }

    /// Whether it is one note held level from end to end, as a horn is:
    /// every 0.1 s of it repeats itself a period on almost exactly (a
    /// self-likeness of at least [`TONE_ALIKE`] at some period between 60
    /// and 1,500 Hz) and no tenth's level is more than [`TONE_LEVEL`] dB
    /// off another's. Under 0.3 s is no note.
    pub fn is_tone(&self) -> bool {
        let w = (self.rate as usize / 10).max(1);
        let n = self.frames() / w;
        if n < 3 {
            return false;
        }
        let levels: Vec<f32> = (0..n).map(|k| self.window_db(k * w, (k + 1) * w)).collect();
        let (lo, hi) = levels
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &d| (lo.min(d), hi.max(d)));
        if hi - lo > TONE_LEVEL {
            return false;
        }
        let lags = (self.rate as usize / 1500).max(1)..(self.rate as usize / 60).min(w / 2);
        (0..n).all(|k| {
            let x: Vec<f32> = (k * w..(k + 1) * w).map(|i| self.frame(i).0).collect();
            let power = x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
            power > 0.0
                && lags.clone().any(|lag| {
                    let c = x[..x.len() - lag]
                        .iter()
                        .zip(&x[lag..])
                        .map(|(a, b)| a * b)
                        .sum::<f32>()
                        / (x.len() - lag) as f32;
                    c >= power * TONE_ALIKE
                })
        })
    }

    /// Zero crossings a second, first channel: high for hiss and whine,
    /// low for a rumble.
    pub fn crossing_rate(&self) -> f32 {
        let ch = usize::from(self.channels.max(1));
        let n = self.frames();
        if n < 2 {
            return 0.0;
        }
        let crossings = (1..n)
            .filter(|&i| (self.samples[(i - 1) * ch] < 0) != (self.samples[i * ch] < 0))
            .count();
        crossings as f32 / self.seconds().max(1e-3)
    }

    /// The rate of the strongest repeating pattern in its middle second,
    /// Hz, between 20 and 400 Hz (an engine's firing rate), if one stands
    /// out: the period whose stretch of sound most resembles the next, the
    /// shortest of those nearly as alike as the best (not a multiple of it).
    pub fn fundamental(&self) -> Option<f32> {
        // Block averages down to about 4 kHz: a crude low-pass that keeps
        // the engine's beat and drops its hiss.
        let ch = usize::from(self.channels.max(1));
        let step = ((self.rate as f32 / 4000.0).round() as usize).max(1);
        let rate = self.rate as f32 / step as f32;
        let n = self.frames() / step;
        let keep = (rate as usize).min(n);
        let from = (n - keep) / 2;
        let mut x: Vec<f32> = (from..from + keep)
            .map(|i| {
                let block = &self.samples[i * step * ch..(i + 1) * step * ch];
                block.iter().map(|&s| f32::from(s)).sum::<f32>() / block.len() as f32
            })
            .collect();
        let mean = x.iter().sum::<f32>() / x.len().max(1) as f32;
        for v in &mut x {
            *v -= mean;
        }
        let (lo, hi) = ((rate / 400.0) as usize, (rate / 20.0) as usize);
        if lo < 1 || x.len() < hi * 3 {
            return None;
        }
        let alike = |lag: usize| -> f32 {
            let (mut xy, mut xx, mut yy) = (0.0f64, 0.0f64, 0.0f64);
            for i in 0..x.len() - lag {
                let (a, b) = (f64::from(x[i]), f64::from(x[i + lag]));
                xy += a * b;
                xx += a * a;
                yy += b * b;
            }
            if xx <= 0.0 || yy <= 0.0 {
                0.0
            } else {
                (xy / (xx * yy).sqrt()) as f32
            }
        };
        let r: Vec<f32> = (lo..=hi).map(alike).collect();
        let best = r.iter().copied().fold(f32::MIN, f32::max);
        if best < 0.3 {
            return None;
        }
        let k = (1..r.len() - 1)
            .find(|&k| r[k] >= best * 0.85 && r[k] >= r[k - 1] && r[k] >= r[k + 1])?;
        Some(rate / (lo + k) as f32)
    }

    fn frame(&self, i: usize) -> (f32, f32) {
        let ch = usize::from(self.channels.max(1));
        let at = i * ch;
        let s = |k: usize| f32::from(self.samples.get(at + k).copied().unwrap_or(0)) / 32768.0;
        if ch == 1 { (s(0), s(0)) } else { (s(0), s(1)) }
    }
}

/// Distances, metres, for placed sounds: full volume within `near`,
/// silent past `far`, and between them fading as the game's sound
/// records say.
///
/// From the 360 code (the sound engine's fade, `0x828424A0`, called
/// with the listener's distance by `0x828375F8`): the level is 1 at the
/// near distance or closer, 0 at the far distance or beyond, and between
/// them `1 - ((d - near) / (far - near)) ^ power`, the power the
/// record's own ([`m2_assets::voice::Record::exponent`]).
///
/// A falloff with no power (`exponent: None`) is one made up here for a
/// sound whose record is not read: it falls off as `near / distance`,
/// faded out over the last fifth (invented).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Falloff {
    pub near: f32,
    pub far: f32,
    /// The power of the game's fade; `None` for the stand-in curve.
    pub exponent: Option<f32>,
}

impl Default for Falloff {
    fn default() -> Self {
        Self {
            near: 4.0,
            far: 250.0,
            exponent: None,
        }
    }
}

impl Falloff {
    /// A cue record's distances and power (`min_distance`,
    /// `max_distance`, `exponent`). `None` for a record that gives none
    /// (a far of 0 or less, or no further than the near, or no power).
    pub fn of_record(min_distance: f32, max_distance: f32, exponent: f32) -> Option<Self> {
        (min_distance.is_finite()
            && max_distance.is_finite()
            && exponent.is_finite()
            && exponent > 0.0
            && max_distance > 0.0
            && max_distance > min_distance)
            .then_some(Self {
                near: min_distance,
                far: max_distance,
                exponent: Some(exponent),
            })
    }

    /// The falloff of `record`.
    pub fn of(record: &m2_assets::voice::Record) -> Option<Self> {
        Self::of_record(record.min_distance, record.max_distance, record.exponent)
    }

    pub fn gain(&self, distance: f32) -> f32 {
        if distance >= self.far {
            return 0.0;
        }
        match self.exponent {
            Some(power) => {
                if distance <= self.near {
                    return 1.0;
                }
                1.0 - ((distance - self.near) / (self.far - self.near)).powf(power)
            }
            None => {
                let g = self.near / distance.max(self.near);
                // Fade the last fifth to zero so sounds don't cut out.
                let edge = ((self.far - distance) / (self.far * 0.2)).clamp(0.0, 1.0);
                g * edge
            }
        }
    }
}

/// Which of the game's sound categories a sound is in. The scripts fade
/// and pitch them by name (`MrxSoundCategories` sets): `non_ui` is the
/// world's own sounds, and dialogue, barks and music go separately (the
/// fanfare fades `non_ui` and `vo` both, and the survival rescue pitches
/// barks less than the world; inferred, the engine's tree not decoded).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Category {
    /// `non_ui`: everything placed in the world, engines, guns, ambience.
    #[default]
    World,
    /// `chatter`: people's barks.
    Chatter,
    /// `music`.
    Music,
    /// `vo`: scripted dialogue, the radio's included.
    Vo,
    /// The interface's sounds, which no script fades.
    Ui,
    /// The full-screen movies' sound. From the 360 code: the movie player
    /// (`0x824B6788`) plays it through Bink's own sound, not the sound
    /// engine, so neither the scripts' master level
    /// ([`Mixer::script_master`]; they set it to 0 before a cut-scene)
    /// nor their category fades reach it; its level is the player's
    /// dialog volume (see [`MOVIE_GAIN`]). No script names it.
    Movie,
}

/// The gain the movies' sound plays at, on top of the player's dialog
/// volume. From the 360 code: the movie player sets each Bink track's
/// volume to the dialog volume (the options' `audioSetDialogVolume`
/// level, third of the sound manager's three) times 43691, where Bink's
/// 32768 is the sound as made: so 4/3.
pub const MOVIE_GAIN: f32 = 43_691.0 / 32_768.0;

impl Category {
    const ALL: usize = 6;

    /// The category a script names (`non_ui`, `chatter`, ...), if one we
    /// play.
    pub fn named(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "non_ui" => Self::World,
            "chatter" => Self::Chatter,
            "music" => Self::Music,
            "vo" => Self::Vo,
            "ui" => Self::Ui,
            _ => return None,
        })
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// A value gliding to a goal at a steady rate.
#[derive(Clone, Copy, Debug)]
struct Glide {
    now: f32,
    goal: f32,
    /// Change per second.
    rate: f32,
}

impl Glide {
    const ONE: Self = Self {
        now: 1.0,
        goal: 1.0,
        rate: f32::MAX,
    };

    fn to(&mut self, goal: f32, seconds: f32) {
        self.goal = goal;
        self.rate = if seconds > 1e-3 {
            (goal - self.now).abs() / seconds
        } else {
            f32::MAX
        };
    }

    fn step(&mut self, seconds: f32) {
        let step = self.rate * seconds;
        self.now += (self.goal - self.now).clamp(-step, step);
    }
}

/// How to play a sound.
#[derive(Clone, Debug, PartialEq)]
pub struct Play {
    pub buffer: SoundBuffer,
    pub gain: f32,
    /// Playback rate multiplier (1 plays as recorded).
    pub pitch: f32,
    pub looping: bool,
    /// Where it is in the world; `None` plays it flat.
    pub position: Option<Vec3>,
    pub falloff: Falloff,
    /// Its category, which [`Mixer::fade`] and [`Mixer::pitch`] work on.
    pub category: Category,
    /// Seconds it waits, silent, before it plays
    /// ([`m2_assets::voice::Record::wait`]).
    pub wait: f32,
    /// Seconds it ramps in over as it starts, and out over once let go
    /// ([`Mixer::let_go`]; [`m2_assets::voice::Record::envelope`]).
    pub ramps: (f32, f32),
    /// A fire's loop: the fires are summed apart and held together under
    /// [`FIRE_CEILING`]. The number is the fire's own, which the voices of
    /// its tracks share.
    pub fire: Option<u64>,
    /// Held while the world is ([`Mixer::hold`]), whatever its category: a
    /// sound of play that is no category the pause menu holds.
    pub waits: bool,
}

impl Play {
    pub fn flat(buffer: SoundBuffer) -> Self {
        Self {
            buffer,
            gain: 1.0,
            pitch: 1.0,
            looping: false,
            position: None,
            falloff: Falloff::default(),
            category: Category::World,
            wait: 0.0,
            ramps: (0.0, 0.0),
            fire: None,
            waits: false,
        }
    }

    pub fn at(buffer: SoundBuffer, position: Vec3) -> Self {
        Self {
            position: Some(position),
            ..Self::flat(buffer)
        }
    }

    /// Marks it a loop of fire number `id` ([`FIRE_CEILING`]).
    pub fn fire(self, id: u64) -> Self {
        Self {
            fire: Some(id),
            ..self
        }
    }

    pub fn looped(self) -> Self {
        Self {
            looping: true,
            ..self
        }
    }

    pub fn gain(self, gain: f32) -> Self {
        Self { gain, ..self }
    }

    pub fn falloff(self, falloff: Falloff) -> Self {
        Self { falloff, ..self }
    }

    /// Starts it as its cue's `record` has it: after its wait, drawn by
    /// `draw` (0 to 1), and over its ramp in.
    pub fn as_recorded(self, record: &m2_assets::voice::Record, draw: f32) -> Self {
        let (least, most) = record.wait;
        Self {
            wait: least + (most - least) * draw.clamp(0.0, 1.0),
            ramps: record.envelope.unwrap_or_default(),
            ..self
        }
    }

    /// Marks it held while the world is ([`Play::waits`]).
    pub fn waits(self) -> Self {
        Self {
            waits: true,
            ..self
        }
    }

    /// Marks it an interface sound, which no script fades.
    pub fn ui(self) -> Self {
        self.category(Category::Ui)
    }

    pub fn category(self, category: Category) -> Self {
        Self { category, ..self }
    }
}

/// The master level the scripts set (`Sound.SetMasterVolume(level,
/// seconds)`): every sound's level is multiplied by it.
///
/// From the 360 code: the sound engine keeps one fade (at +0x1E0; its
/// level, +0x1E4, is what `PalSoundInstance::Update` `0x82838558`
/// multiplies each sound by). [`Self::set`] is the setter (`0x82834B20`)
/// and [`Self::step`] its update (`0x82834D38`, run each frame by
/// `0x82835058`), both followed branch by branch, with what they do to a
/// fade already under way:
///
/// - no time given: the level is set at once and the fade is idle;
/// - idle: a fade starts from the level it is at, over the time given;
/// - rising, asked lower: it falls instead, over the new time, but still
///   from where the rise began, the clock back at 0;
/// - rising, asked higher: only where it is going changes;
/// - falling, asked lower: only where it is going changes;
/// - falling, asked higher: it rises from the level it is at, but the
///   fall's time stands and the new time is written to the clock (so the
///   rise begins that far along).
///
/// The level starts at 1.0 (the engine's start value was not traced;
/// inferred from the scripts fading down from, and back up to, 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MasterFade {
    state: FadeState,
    level: f32,
    target: f32,
    clock: f32,
    time: f32,
    from: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FadeState {
    Idle,
    Rising,
    Falling,
}

impl Default for MasterFade {
    fn default() -> Self {
        Self {
            state: FadeState::Idle,
            level: 1.0,
            target: 1.0,
            clock: 0.0,
            time: 0.0,
            from: 1.0,
        }
    }
}

impl MasterFade {
    /// The level now.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// `Sound.SetMasterVolume(level, seconds)`.
    pub fn set(&mut self, level: f32, seconds: f32) {
        if seconds <= 0.0 {
            self.level = level;
            self.state = FadeState::Idle;
            return;
        }
        match self.state {
            FadeState::Idle => {
                if level < self.level {
                    self.state = FadeState::Falling;
                } else if level > self.level {
                    self.state = FadeState::Rising;
                }
                self.time = seconds;
                self.clock = 0.0;
                self.from = self.level;
                self.target = level;
            }
            FadeState::Rising => {
                if level < self.target {
                    self.state = FadeState::Falling;
                    self.time = seconds;
                    self.clock = 0.0;
                    self.target = level;
                } else if level > self.target {
                    self.target = level;
                }
            }
            FadeState::Falling => {
                if level < self.target {
                    self.target = level;
                } else if level > self.target {
                    self.state = FadeState::Rising;
                    self.from = self.level;
                    self.clock = seconds;
                    self.target = level;
                }
            }
        }
    }

    /// Moves the fade on `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        if self.state == FadeState::Idle {
            return;
        }
        let at = (self.from + (self.target - self.from) / self.time * self.clock).clamp(0.0, 1.0);
        self.level = at;
        self.clock += dt;
        let there = match self.state {
            FadeState::Rising => at >= self.target,
            _ => at <= self.target,
        };
        if there {
            self.state = FadeState::Idle;
        }
    }
}

/// A playing sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VoiceId(u64);

/// Whether a voice is being heard, and if not, why ([`Mixer::voice_state`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VoiceState {
    /// It has a wave, is past its wait and is not held.
    Heard,
    /// It has a wave and starts in this many seconds ([`Play::wait`]).
    Delayed(f32),
    /// Held with its category ([`Mixer::hold`]).
    Held,
    /// A loop waiting for a wave: too faint yet, or none is free.
    NoWave,
}

#[derive(Debug)]
struct Voice {
    id: VoiceId,
    play: Play,
    /// Position in source frames.
    cursor: f64,
    /// Gains last used, ramped towards each buffer to avoid clicks.
    current: (f32, f32),
    /// Held where it is, silent ([`Mixer::hold`]).
    held: bool,
    /// Its level as eased up towards its target ([`ease_source`]), from
    /// its first mix on.
    eased: Option<f32>,
    /// A loop without a wave ([`WAVES`]): silent, at its start, until it
    /// gets one.
    waiting: bool,
    /// Seconds since it was started, its wait included.
    age: f32,
    /// Seconds since it was let go ([`Mixer::let_go`]).
    let_go: Option<f32>,
}

impl Voice {
    /// Whether it has a wave, is past its wait and is not held.
    fn heard(&self) -> bool {
        self.state() == VoiceState::Heard
    }

    fn state(&self) -> VoiceState {
        if self.waiting {
            VoiceState::NoWave
        } else if self.held {
            VoiceState::Held
        } else if self.age < self.play.wait {
            VoiceState::Delayed(self.play.wait - self.age)
        } else {
            VoiceState::Heard
        }
    }

    /// What its ramps leave of its level, 0 to 1. From the 360 code
    /// (0x82838558): up in a line over the first float of its record's
    /// envelope, and once stopped down in a line over the second.
    fn ramp(&self) -> f32 {
        let (up, down) = self.play.ramps;
        let part = |t: f32, over: f32| if over > 0.0 { (t / over).min(1.0) } else { 1.0 };
        let rise = part((self.age - self.play.wait).max(0.0), up);
        rise * self.let_go.map_or(1.0, |t| 1.0 - part(t, down))
    }
}

/// How many waves the 360's sound engine has, and so how many sounds it
/// plays at once: the pool `PalInstance_StartWave` (0x82837D90) takes one
/// from holds 0x40, by the settings 0x8236B3A0 starts the engine with.
pub const WAVES: usize = 0x40;

/// A placed sound faded by its distance to under this isn't started
/// (0x82076454): a one-shot is dropped, a loop waits.
const FAINTEST_START: f32 = 0.01;

/// A sound source's level eased towards `target` over `dt` seconds, as
/// Pal's `PalSoundSource_Update` (0x8283CAB0) eases it: a rise of 0.1 or
/// more closes at 10 times the gap per second; a smaller rise, or any
/// fall, is taken at once. From the 360 code; that a new sound starts at
/// its level, not from silence, is inferred.
pub fn ease_source(level: f32, target: f32, dt: f32) -> f32 {
    let gap = target - level;
    if gap >= 0.1 {
        (level + 10.0 * gap * dt).min(target)
    } else {
        target
    }
}

/// Output frames over which a gain change glides.
const RAMP_FRAMES: usize = 64;

/// The loudest all the fires' loops together may be, of full scale. A lone
/// fire louder than this keeps its level, all its tracks together: the
/// ceiling is never under the peak of the loudest single fire.
///
/// Invented: the 360 program bounds its mix by its [`WAVES`] and the
/// levels alone (no limiter was found), and counts copies of a cue only
/// for an object's item sounds, not for effects. The value leaves the rest
/// of the mix about 3 dB.
pub const FIRE_CEILING: f32 = 0.7;

/// How many of the [`WAVES`] the fires' loops may hold: past it a fire's
/// track takes a quieter fire's wave or waits, as any sound does with all
/// 64 taken (0x82837BE0).
///
/// Invented: the 360's one pool has no such share. A fire is several
/// tracks, a wave each, so a burning field would otherwise fill the pool
/// and silence every quieter sound; what the 360 does there is not known.
pub const FIRE_WAVES: usize = WAVES / 2;

/// Seconds the limiters (the fires' and the whole mix's) take to give most
/// (63%) of a held-back level again (invented).
const LIMIT_RELEASE: f32 = 0.2;

/// What a limiter leaves of samples peaking at `peak`, for its `gain` so
/// far: turned down at once where they would pass `ceiling`.
fn limited(gain: f32, peak: f32, ceiling: f32) -> f32 {
    if peak * gain > ceiling {
        ceiling / peak
    } else {
        gain
    }
}

/// How far a limiter's gain comes back to 1 in one frame at `rate` Hz.
fn limit_release(rate: u32) -> f32 {
    1.0 - (-1.0 / (LIMIT_RELEASE * rate as f32)).exp()
}

/// Mixes voices to interleaved stereo `f32`.
#[derive(Debug)]
pub struct Mixer {
    rate: u32,
    voices: Vec<Voice>,
    next: u64,
    listener: Vec3,
    /// The listener's right, horizontal.
    right: Vec3,
    pub master: f32,
    /// The scripts' master level (`Sound.SetMasterVolume`), on top of
    /// `master`.
    pub script_master: MasterFade,
    /// Each category's level and pitch, glided by [`Self::fade`] and
    /// [`Self::pitch`] (the scripts duck the world under a radio
    /// conversation and slow it in the survival rescue).
    levels: [Glide; Category::ALL],
    pitches: [Glide; Category::ALL],
    /// Each category's volume as the player set it (the options' sliders),
    /// under the scripts' levels.
    volumes: [f32; Category::ALL],
    /// Most voices played at once ([`WAVES`]): past it a new sound takes
    /// the quietest one's place, or isn't started if it is no louder
    /// (0x82837BE0). A movie's sound is outside it.
    pub max_voices: usize,
    /// The environmental reverb the sounds placed in the world go
    /// through ([`crate::reverb`]), and its send.
    reverb: Option<crate::reverb::Reverb>,
    send: Vec<f32>,
    /// The categories whose sounds start held ([`Self::hold`]).
    holding: [bool; Category::ALL],
    /// Whether the world is held, and so those that wait with it
    /// ([`Play::waits`]).
    world_held: bool,
    /// The highest sample given out and the highest mixed, before the
    /// limiter ([`Self::take_peaks`]).
    peaks: (f32, f32),
    /// What the whole mix's limiter leaves of it.
    mix_gain: f32,
    /// Each fire's own sum in this buffer (its number, its tracks'
    /// samples), all of theirs, and what their limiter leaves of it.
    fires: Vec<(u64, Vec<f32>)>,
    fire_bus: Vec<f32>,
    fire_gain: f32,
}

impl Mixer {
    /// A mixer producing `rate` Hz.
    pub fn new(rate: u32) -> Self {
        Self {
            rate: rate.max(1),
            voices: Vec::new(),
            next: 1,
            listener: Vec3::ZERO,
            right: Vec3::X,
            master: 0.8,
            script_master: MasterFade::default(),
            levels: [Glide::ONE; Category::ALL],
            pitches: [Glide::ONE; Category::ALL],
            volumes: [1.0; Category::ALL],
            max_voices: WAVES,
            reverb: None,
            send: Vec::new(),
            holding: [false; Category::ALL],
            world_held: false,
            peaks: (0.0, 0.0),
            mix_gain: 1.0,
            fires: Vec::new(),
            fire_bus: Vec::new(),
            fire_gain: 1.0,
        }
    }

    /// Holds the sounds playing in `playing`'s categories where they are,
    /// silent, and those starting from now on in `starting`'s, until
    /// [`Self::release`] (a pause menu: the world's sounds wait with the
    /// world, while the menu's own, and its music, play). Those that wait
    /// with the world ([`Play::waits`]) are held in any category.
    pub fn hold(&mut self, playing: &[Category], starting: &[Category]) {
        for v in &mut self.voices {
            if v.play.waits || playing.contains(&v.play.category) {
                v.held = true;
            }
        }
        for c in starting {
            self.holding[c.index()] = true;
        }
        self.world_held = true;
    }

    /// Plays every held sound on from where it was held.
    pub fn release(&mut self) {
        for v in &mut self.voices {
            v.held = false;
        }
        self.holding = [false; Category::ALL];
        self.world_held = false;
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Runs the world's placed sounds through `preset` (`Sound.SetReverb`),
    /// or through none.
    pub fn set_reverb(&mut self, preset: Option<crate::reverb::ReverbPreset>) {
        self.reverb = preset.map(|p| crate::reverb::Reverb::new(p, self.rate));
    }

    /// The reverb preset playing, if any.
    pub fn reverb(&self) -> Option<&crate::reverb::ReverbPreset> {
        self.reverb.as_ref().map(|r| &r.preset)
    }

    /// Glides `category`'s sounds to `level` over `seconds`
    /// (`Sound.FadeCategoryDown`/`Up`).
    pub fn fade(&mut self, category: Category, level: f32, seconds: f32) {
        self.levels[category.index()].to(level.clamp(0.0, 1.0), seconds);
    }

    /// Glides `category`'s sounds to `pitch` times their own over
    /// `seconds` (`Sound.PitchCategoryActivate`/`Deactivate`).
    pub fn pitch(&mut self, category: Category, pitch: f32, seconds: f32) {
        self.pitches[category.index()].to(pitch.clamp(0.05, 4.0), seconds);
    }

    /// The level `category`'s sounds play at now.
    pub fn level(&self, category: Category) -> f32 {
        self.levels[category.index()].now
    }

    /// Sets the player's volume for `category` (0 silent, 1 as made).
    pub fn set_volume(&mut self, category: Category, volume: f32) {
        self.volumes[category.index()] = volume.clamp(0.0, 1.0);
    }

    /// The player's volume for `category`.
    pub fn volume(&self, category: Category) -> f32 {
        self.volumes[category.index()]
    }

    /// Each sound playing, by its hash, and the gain and rate it is set to.
    pub fn playing(&self) -> Vec<(u32, f32, f32)> {
        let voices = self.voices.iter().filter(|v| v.let_go.is_none());
        voices
            .map(|v| (v.play.buffer.hash, v.play.gain, v.play.pitch))
            .collect()
    }

    /// The sounds its voices play, for the memory log ([`crate::memory`]).
    pub fn buffers(&self) -> impl Iterator<Item = &SoundBuffer> {
        self.voices.iter().map(|v| &v.play.buffer)
    }

    pub fn play(&mut self, play: Play) -> VoiceId {
        let id = VoiceId(self.next);
        self.next += 1;
        let waiting = !self.takes_wave(&play);
        if waiting && !play.looping {
            return id;
        }
        let held = self.holding[play.category.index()] || (play.waits && self.world_held);
        self.voices.push(Voice {
            id,
            play,
            cursor: 0.0,
            current: (0.0, 0.0),
            held,
            eased: None,
            waiting,
            age: 0.0,
            let_go: None,
        });
        id
    }

    /// Whether `play` gets a wave to start on (0x82837D90): not when its
    /// distance leaves it under [`FAINTEST_START`]; a free one, else the
    /// quietest playing sound's if `play` is louder, which then ends, or
    /// waits if it loops.
    fn takes_wave(&mut self, play: &Play) -> bool {
        if play.category == Category::Movie {
            return true;
        }
        if play.position.is_some() && self.distance_fade(play) < FAINTEST_START {
            return false;
        }
        // The fires' own share first: one over it only takes another's.
        (play.fire.is_none() || self.has_wave(play, FIRE_WAVES, |v| v.play.fire.is_some()))
            && self.has_wave(play, self.max_voices, |_| true)
    }

    /// Whether `play` finds a wave among the `most` that the voices `of`
    /// share: a free one, else the quietest one's if `play` is louder.
    fn has_wave(&mut self, play: &Play, most: usize, of: impl Fn(&Voice) -> bool) -> bool {
        let on = |v: &&Voice| !v.waiting && v.play.category != Category::Movie && of(v);
        if self.voices.iter().filter(on).count() < most {
            return true;
        }
        let quietest = self
            .voices
            .iter()
            .filter(on)
            .map(|v| (v.id, self.level_of(&v.play)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        let Some((quietest, level)) = quietest else {
            return false;
        };
        if self.level_of(play) <= level {
            return false;
        }
        self.gives_up_wave(quietest);
        true
    }

    /// Voice `id` gives up its wave (0x82837BE0): a one-shot is over, a
    /// loop waits to start again.
    fn gives_up_wave(&mut self, id: VoiceId) {
        self.voices.retain(|v| v.id != id || v.play.looping);
        if let Some(v) = self.voice_mut(id) {
            v.waiting = true;
            v.cursor = 0.0;
            v.current = (0.0, 0.0);
            v.eased = None;
        }
    }

    /// The waves' frame (0x82838558): a sound of the world whose distance
    /// has faded it out gives up its wave, and the loops waiting for one
    /// try again. The radios' songs keep playing unheard: the port's own,
    /// as it times a station by its voice.
    fn waves(&mut self) {
        let faded: Vec<VoiceId> = self
            .voices
            .iter()
            .filter(|v| {
                !v.waiting
                    && v.play.position.is_some()
                    && matches!(v.play.category, Category::World | Category::Chatter)
                    && self.distance_fade(&v.play) <= 0.0
            })
            .map(|v| v.id)
            .collect();
        for id in faded {
            self.gives_up_wave(id);
        }
        let waiting: Vec<(VoiceId, Play)> = self
            .voices
            .iter()
            .filter(|v| v.waiting)
            .map(|v| (v.id, v.play.clone()))
            .collect();
        for (id, play) in waiting {
            if self.takes_wave(&play)
                && let Some(v) = self.voice_mut(id)
            {
                v.waiting = false;
            }
        }
    }

    /// How much of `play` its distance from the listener leaves, 0 to 1
    /// (all of one that isn't placed).
    fn distance_fade(&self, play: &Play) -> f32 {
        play.position
            .map_or(1.0, |at| play.falloff.gain(at.distance(self.listener)))
    }

    /// The level sounds are ranked by for a wave: the sound's own by its
    /// distance fade (`PalInstance_Level`, 0x828379C0), not its category's
    /// or the master's.
    fn level_of(&self, play: &Play) -> f32 {
        play.gain * self.distance_fade(play)
    }

    pub fn stop(&mut self, id: VoiceId) {
        self.voices.retain(|v| v.id != id);
    }

    /// Lets voice `id` go: it ramps out as its record says
    /// ([`Play::ramps`]) and ends; one with no ramp out, or not yet heard,
    /// ends at once (0x828378E8, the 360's state 3).
    pub fn let_go(&mut self, id: VoiceId) {
        self.voices
            .retain(|v| v.id != id || (v.play.ramps.1 > 0.0 && !v.waiting && v.age >= v.play.wait));
        if let Some(v) = self.voice_mut(id) {
            v.let_go.get_or_insert(0.0);
        }
    }

    pub fn is_playing(&self, id: VoiceId) -> bool {
        self.voices.iter().any(|v| v.id == id)
    }

    pub fn voice_count(&self) -> usize {
        self.voices.len()
    }

    /// The fires' voices being heard: those with a wave, past their wait
    /// and not held.
    pub fn fire_voices(&self) -> usize {
        self.voices
            .iter()
            .filter(|v| v.play.fire.is_some() && v.heard())
            .count()
    }

    /// Whether voice `id` is being heard: it has a wave, is past its wait
    /// and is not held.
    pub fn is_heard(&self, id: VoiceId) -> bool {
        self.voices.iter().any(|v| v.id == id && v.heard())
    }

    /// How voice `id` stands; `None` for one that is over or was refused.
    pub fn voice_state(&self, id: VoiceId) -> Option<VoiceState> {
        self.voices.iter().find(|v| v.id == id).map(Voice::state)
    }

    fn voice_mut(&mut self, id: VoiceId) -> Option<&mut Voice> {
        self.voices.iter_mut().find(|v| v.id == id)
    }

    pub fn set_position(&mut self, id: VoiceId, position: Vec3) {
        if let Some(v) = self.voice_mut(id) {
            v.play.position = Some(position);
        }
    }

    pub fn set_pitch(&mut self, id: VoiceId, pitch: f32) {
        if let Some(v) = self.voice_mut(id) {
            v.play.pitch = pitch;
        }
    }

    /// Moves voice `id` to `seconds` into its buffer.
    pub fn seek(&mut self, id: VoiceId, seconds: f32) {
        if let Some(v) = self.voice_mut(id) {
            let frames = v.play.buffer.frames() as f64;
            let at = f64::from(seconds.max(0.0)) * f64::from(v.play.buffer.rate.max(1));
            v.cursor = if frames > 0.0 {
                at.min(frames - 1.0)
            } else {
                0.0
            };
        }
    }

    /// How far into its buffer voice `id` is, seconds.
    pub fn play_position(&self, id: VoiceId) -> Option<f32> {
        self.voices
            .iter()
            .find(|v| v.id == id)
            .map(|v| (v.cursor / f64::from(v.play.buffer.rate.max(1))) as f32)
    }

    pub fn set_gain(&mut self, id: VoiceId, gain: f32) {
        if let Some(v) = self.voice_mut(id) {
            v.play.gain = gain;
        }
    }

    /// The highest sample given out since the last call (over 1, the mix
    /// clipped), and the highest mixed before the limiter (over 1, it was
    /// turned down).
    ///
    /// The limiter is invented: no limiter or compressor was found in the
    /// 360's engine, and what it does with a mix over full scale is not
    /// known. It turns the whole mix down at once where it would pass full
    /// scale and gives it back over [`LIMIT_RELEASE`]; a mix that fits is
    /// not touched.
    pub fn take_peaks(&mut self) -> (f32, f32) {
        std::mem::take(&mut self.peaks)
    }

    /// Where the listener is.
    pub fn listener(&self) -> Vec3 {
        self.listener
    }

    /// Where the listener is and which way they face.
    pub fn set_listener(&mut self, position: Vec3, forward: Vec3) {
        self.listener = position;
        // Right-handed, +y up: facing +z, right is -x.
        let f = Vec3::new(forward.x, 0.0, forward.z).normalize_or(Vec3::Z);
        self.right = Vec3::new(-f.z, 0.0, f.x);
    }

    /// The master levels on `category`'s sounds: the mixer's own and the
    /// scripts'.
    pub fn master_level(&self, category: Category) -> f32 {
        // The movies' sound is Bink's own, outside the sound engine whose
        // master level the scripts set ([`Category::Movie`]).
        let script_master = match category {
            Category::Movie => 1.0,
            _ => self.script_master.level(),
        };
        self.master * script_master
    }

    /// Left and right gain for `play` from the listener.
    fn gains(&self, play: &Play) -> (f32, f32) {
        let g = play.gain
            * self.master_level(play.category)
            * self.level(play.category)
            * self.volume(play.category);
        let Some(at) = play.position else {
            return (g, g);
        };
        let offset = at - self.listener;
        let distance = offset.length();
        let g = g * play.falloff.gain(distance);
        // Constant-power pan, kept off the extremes so one ear never goes
        // silent.
        let pan = if distance > 1e-3 {
            (offset.dot(self.right) / distance).clamp(-1.0, 1.0) * 0.8
        } else {
            0.0
        };
        let angle = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        (
            g * angle.cos() * std::f32::consts::SQRT_2,
            g * angle.sin() * std::f32::consts::SQRT_2,
        )
    }

    /// Adds every voice into `out` (interleaved stereo, cleared first) and
    /// drops voices that finished.
    pub fn mix(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let frames = out.len() / 2;
        if frames == 0 {
            return;
        }
        let seconds = frames as f32 / self.rate as f32;
        for g in self.levels.iter_mut().chain(&mut self.pitches) {
            g.step(seconds);
        }
        self.script_master.step(seconds);
        self.waves();
        let pitches = self.pitches.map(|g| g.now);
        for v in self.voices.iter_mut().filter(|v| !v.held && !v.waiting) {
            v.age += seconds;
            if let Some(t) = &mut v.let_go {
                *t += seconds;
            }
        }
        self.voices
            .retain(|v| v.let_go.is_none_or(|t| t < v.play.ramps.1));
        let gains: Vec<(f32, f32)> = self
            .voices
            .iter()
            .map(|v| {
                let (l, r) = self.gains(&v.play);
                let ramp = v.ramp();
                (l * ramp, r * ramp)
            })
            .collect();
        let reverb = self.reverb.is_some();
        self.send.clear();
        self.send.resize(if reverb { frames } else { 0 }, 0.0);
        // How many of the fires' sums this buffer uses.
        let mut fires = 0;
        for (v, target) in self.voices.iter_mut().zip(gains) {
            if v.waiting {
                continue;
            }
            if v.age < v.play.wait {
                continue;
            }
            if v.held {
                // Silent where it is; it comes back in from silence.
                v.current = (0.0, 0.0);
                continue;
            }
            // Sounds placed in the world (not music, dialogue or the
            // interface, which play flat) go to the reverb too.
            let sends = reverb
                && v.play.position.is_some()
                && matches!(v.play.category, Category::World | Category::Chatter);
            let len = v.play.buffer.frames();
            if len == 0 {
                v.cursor = f64::MAX;
                continue;
            }
            let step = f64::from(v.play.buffer.rate) / f64::from(self.rate)
                * f64::from(v.play.pitch.max(0.01) * pitches[v.play.category.index()]);
            // Pal's source level rises no faster than its ease.
            let peak = target.0.max(target.1);
            let eased = v.eased.map_or(peak, |e| ease_source(e, peak, seconds));
            v.eased = Some(eased);
            let target = if peak > 0.0 {
                (target.0 * eased / peak, target.1 * eased / peak)
            } else {
                target
            };
            let (mut gl, mut gr) = v.current;
            let fire = v.play.fire;
            let bus = match fire {
                Some(id) => {
                    let known = self.fires[..fires].iter().position(|f| f.0 == id);
                    let k = known.unwrap_or_else(|| {
                        if fires == self.fires.len() {
                            self.fires.push((id, Vec::new()));
                        }
                        let (of, sum) = &mut self.fires[fires];
                        *of = id;
                        sum.clear();
                        sum.resize(frames * 2, 0.0);
                        fires += 1;
                        fires - 1
                    });
                    &mut self.fires[k].1[..]
                }
                None => &mut *out,
            };
            // Gain changes glide over a few milliseconds instead of clicking.
            let ramp = frames.min(RAMP_FRAMES);
            let (dl, dr) = ((target.0 - gl) / ramp as f32, (target.1 - gr) / ramp as f32);
            for f in 0..frames {
                if v.cursor >= len as f64 {
                    if v.play.looping {
                        v.cursor %= len as f64;
                    } else {
                        break;
                    }
                }
                let i = v.cursor as usize;
                let t = (v.cursor - i as f64) as f32;
                let a = v.play.buffer.frame(i);
                let next = if i + 1 < len {
                    i + 1
                } else if v.play.looping {
                    0
                } else {
                    i
                };
                let b = v.play.buffer.frame(next);
                if f < ramp {
                    gl += dl;
                    gr += dr;
                }
                let (sl, sr) = ((a.0 + (b.0 - a.0) * t) * gl, (a.1 + (b.1 - a.1) * t) * gr);
                bus[f * 2] += sl;
                bus[f * 2 + 1] += sr;
                if sends && fire.is_none() {
                    self.send[f] += (sl + sr) * 0.5;
                }
                v.cursor += step;
            }
            v.current = target;
        }
        self.voices
            .retain(|v| v.play.looping || v.cursor < v.play.buffer.frames() as f64);
        self.add_fires(out, fires);
        if let Some(r) = &mut self.reverb {
            r.process(&self.send, out);
        }
        let release = limit_release(self.rate);
        for frame in out.chunks_mut(2) {
            let peak = frame.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            self.mix_gain = limited(self.mix_gain, peak, 1.0);
            self.peaks.0 = self.peaks.0.max(peak * self.mix_gain);
            self.peaks.1 = self.peaks.1.max(peak);
            for s in frame {
                *s = (*s * self.mix_gain).clamp(-1.0, 1.0);
            }
            self.mix_gain += (1.0 - self.mix_gain) * release;
        }
    }

    /// Adds the sum of the first `fires` of [`Self::fires`] into `out` (and the reverb's send), turned down
    /// where it would pass their ceiling: at once, then back up over
    /// [`LIMIT_RELEASE`]. Below the ceiling nothing is changed.
    fn add_fires(&mut self, out: &mut [f32], fires: usize) {
        self.fire_bus.clear();
        self.fire_bus.resize(out.len(), 0.0);
        // The peak of the loudest single fire in this buffer.
        let mut loudest = 0.0f32;
        for (_, sum) in &self.fires[..fires] {
            for (all, s) in self.fire_bus.iter_mut().zip(sum) {
                *all += s;
                loudest = loudest.max(s.abs());
            }
        }
        let ceiling = FIRE_CEILING.max(loudest);
        let release = limit_release(self.rate);
        let frames = out.chunks_exact_mut(2).zip(self.fire_bus.chunks_exact(2));
        for (f, (o, bus)) in frames.enumerate() {
            let peak = bus[0].abs().max(bus[1].abs());
            self.fire_gain = limited(self.fire_gain, peak, ceiling);
            let (l, r) = (bus[0] * self.fire_gain, bus[1] * self.fire_gain);
            o[0] += l;
            o[1] += r;
            // Fires are placed in the world, so they ring in it.
            if let Some(s) = self.send.get_mut(f) {
                *s += (l + r) * 0.5;
            }
            self.fire_gain += (1.0 - self.fire_gain) * release;
        }
    }
}

/// Sound banks read by name.
#[derive(Debug, Default)]
pub struct SoundLibrary {
    /// Each bank: the name it was asked for (or its block's, `veh_jeep`),
    /// that name's hash, and its sounds.
    banks: Vec<(String, u32, Vec<SoundBuffer>)>,
}

impl SoundLibrary {
    /// Reads every bank in blocks whose path contains one of `names`.
    pub fn load<R: Read + Seek>(
        source: &mut AssetSource<R>,
        names: &[&str],
    ) -> Result<Self, AssetError> {
        Self::load_blocks(source, |path| {
            names
                .iter()
                .find(|n| path.contains(*n))
                .map(|n| ((*n).to_owned(), name_hash(n)))
        })
    }

    /// Reads the banks of the blocks whose name (`veh_jeep` of
    /// `blocks\VZ\veh_jeep_P000_Q3.block`) hashes to one of `hashes`: the
    /// template database names a vehicle's engine bank so.
    pub fn load_hashes<R: Read + Seek>(
        source: &mut AssetSource<R>,
        hashes: &[u32],
    ) -> Result<Self, AssetError> {
        Self::load_blocks(source, |path| {
            let name = crate::world::layer_name(path);
            let hash = name_hash(&name);
            hashes.contains(&hash).then_some((name, hash))
        })
    }

    /// Reads the banks whose own (asset) name hashes to one of `hashes`,
    /// wherever they sit (`fol_shared`, one of the resident block's
    /// several), each under its hash written out (`b796ae64`); banks
    /// missing or unreadable are left out.
    pub fn load_banks<R: Read + Seek>(source: &mut AssetSource<R>, hashes: &[u32]) -> Self {
        let banks = hashes
            .iter()
            .filter_map(|&h| {
                let data = source.asset(h, SOUND_BANK_TYPE).ok()?;
                let bank = SoundBank::parse(&data).ok()?;
                Some((
                    format!("{h:08x}"),
                    h,
                    bank.sounds.iter().map(buffer).collect(),
                ))
            })
            .collect();
        Self { banks }
    }

    /// Reads the banks of the blocks `pick` names (by path), under its name
    /// and hash.
    fn load_blocks<R: Read + Seek>(
        source: &mut AssetSource<R>,
        pick: impl Fn(&str) -> Option<(String, u32)>,
    ) -> Result<Self, AssetError> {
        let index = source.archive().index();
        let mut blocks: Vec<(usize, String, u32)> = index
            .assets()
            .iter()
            .filter(|a| index.type_hash(a) == SOUND_BANK_TYPE)
            .map(|a| usize::from(a.block))
            .filter_map(|b| {
                let (name, hash) = pick(&index.blocks()[b].path)?;
                Some((b, name, hash))
            })
            .collect();
        blocks.sort_unstable();
        blocks.dedup();
        let mut banks: Vec<(String, u32, Vec<SoundBuffer>)> = Vec::new();
        for (b, name, hash) in blocks {
            let decoded = source.block(b)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                if e.type_hash != SOUND_BANK_TYPE {
                    continue;
                }
                let Ok(bank) = SoundBank::parse(data) else {
                    continue;
                };
                let sounds = bank.sounds.iter().map(buffer);
                match banks.iter_mut().find(|(n, _, _)| *n == name) {
                    Some((_, _, list)) => list.extend(sounds),
                    None => banks.push((name.clone(), hash, sounds.collect())),
                }
            }
        }
        Ok(Self { banks })
    }

    /// The sounds of bank `name`.
    pub fn bank(&self, name: &str) -> &[SoundBuffer] {
        self.banks
            .iter()
            .find(|(n, _, _)| n == name)
            .map_or(&[], |(_, _, s)| s.as_slice())
    }

    /// The name and sounds of the bank whose name hashes to `hash`.
    pub fn bank_hash(&self, hash: u32) -> Option<(&str, &[SoundBuffer])> {
        self.banks
            .iter()
            .find(|(_, h, _)| *h == hash)
            .map(|(n, _, s)| (n.as_str(), s.as_slice()))
    }

    /// The loudest short sound in bank `name` no longer than `max_seconds`:
    /// a fair guess at a weapon's shot, since sounds are named only by hash.
    pub fn loudest(&self, name: &str, max_seconds: f32) -> Option<&SoundBuffer> {
        self.bank(name)
            .iter()
            .filter(|s| s.seconds() <= max_seconds && s.frames() > 0)
            .max_by(|a, b| a.loudness().total_cmp(&b.loudness()))
    }

    /// The longest sound in bank `name`: usually its loop (an engine, a
    /// place's ambience).
    pub fn longest(&self, name: &str) -> Option<&SoundBuffer> {
        self.bank(name)
            .iter()
            .max_by(|a, b| a.frames().cmp(&b.frames()))
    }
}

/// Every cue table the world archive holds (`ui_hud`'s, the music's, and
/// whatever others its blocks carry), each block read once; tables that
/// don't parse are left out.
pub fn world_cue_tables<R: Read + Seek>(source: &mut AssetSource<R>) -> Vec<CueTable> {
    let index = source.archive().index();
    let mut blocks: Vec<usize> = index
        .assets()
        .iter()
        .filter(|a| index.type_hash(a) == CUE_TABLE_TYPE)
        .map(|a| usize::from(a.block))
        .collect();
    blocks.sort_unstable();
    blocks.dedup();
    let mut tables: Vec<CueTable> = Vec::new();
    for b in blocks {
        let Ok(decoded) = source.block(b) else {
            continue;
        };
        let Ok(contents) = BlockContents::parse(&decoded) else {
            continue;
        };
        for (e, data) in contents.iter() {
            if e.type_hash != CUE_TABLE_TYPE {
                continue;
            }
            if let Ok(t) = CueTable::parse(data)
                && !tables.iter().any(|o| o.hash == t.hash)
            {
                tables.push(t);
            }
        }
    }
    tables
}

/// The parameters an engine cue's curves read, as the 360's wheeled
/// controller fills them (0x823696E8, 0x82368EE0): speed over the top
/// speed, the load (the throttle, eased), and reversing, 0 or 1.
pub const PARAM_SPEED: u32 = 0x15ba_509e;
pub const PARAM_LOAD: u32 = 0xe092_4df9;
pub const PARAM_REVERSE: u32 = 0xa09a_4dfd;
/// The engine's revs over its top revs (the same controller's
/// rpm / maximum, from the gearbox it simulates at 0x82368080).
pub const PARAM_REVS: u32 = 0x8834_a6b4;
/// Sideways speed times 2.5 over the top speed, the brake, and the
/// surface's class ([`crate::surface::tyre_class`]).
pub const PARAM_SLIDE: u32 = 0x79a9_e4cc;
pub const PARAM_BRAKE: u32 = 0xa922_b8ee;
pub const PARAM_SURFACE: u32 = 0xb2ba_fff9;
/// How far off the ground a wheeled vehicle counts as, 0 (a wheel down)
/// to 1, which silences its tyres' tracks; and how far into pulling away
/// from a stand it is ([`crate::sound_gears::DriveSounds`]).
///
/// From the 360 code: the wheeled controller's parameters (0x82369BE0, in
/// its table at 0x820D9E90) send both, from its +0x64 and +0x9C.
pub const PARAM_AIR: u32 = 0x04e8_f707;
pub const PARAM_LAUNCH: u32 = 0x62ab_37e2;
/// The gear, counted from 0, over how many there are (the wheeled
/// controller's +0x28): 0 on every vehicle's set, which has one gear.
pub const PARAM_GEAR: u32 = 0xb003_734c;
/// How much of a person is under water, 0 (dry) to 1, which crossfades
/// their footsteps' dry and wet tracks.
///
/// From the 360 code: a clip's surface sound sends it (0x8235DBA0) from
/// the first body of the person's physics actor (+0x50), where the water
/// action keeps the share of the body under water (0x821A7608); every
/// other clip sound sends 0.
pub const PARAM_WATER: u32 = 0x4dfa_b0f8;

/// A cue played track by track, each moved by its curves (an engine:
/// idle, low and high loops crossfaded as the data says).
#[derive(Clone, Debug)]
pub struct EngineCue {
    pub tracks: Vec<EngineTrack>,
}

/// One track of an [`EngineCue`].
#[derive(Clone, Debug)]
pub struct EngineTrack {
    pub sound: SoundBuffer,
    /// Its record's variants, each with its weight ([`Self::take`]).
    pub takes: Vec<(SoundBuffer, f32)>,
    /// Seconds from the cue's start.
    pub start: f32,
    /// Whether it plays until it is stopped, as its record says.
    pub loops: bool,
    /// The level and pitch a start is drawn at, about `volume`
    /// ([`Self::started`]).
    pub draw: m2_assets::voice::StartDraw,
    /// Its record's level.
    pub volume: f32,
    /// How far it carries, as its record says.
    pub falloff: Option<Falloff>,
    pub curves: Vec<m2_assets::voice::Curve>,
}

impl EngineTrack {
    /// A record's track, from the cue's start and with no curves; `None`
    /// where its first variant's sound is not there.
    fn of(
        record: &m2_assets::voice::Record,
        banks: &mut impl FnMut(&[u32]) -> SoundLibrary,
    ) -> Option<Self> {
        let library = banks(&banks_of([record]));
        let sound = |bank: u32, index: u32| {
            let (_, list) = library.bank_hash(bank)?;
            list.get(index as usize).cloned()
        };
        let &(bank, index, _) = record.variants.first()?;
        Some(Self {
            sound: sound(bank, index)?,
            takes: record
                .variants
                .iter()
                .filter_map(|&(b, i, w)| Some((sound(b, i)?, w.max(0.0))))
                .collect(),
            start: 0.0,
            loops: record.loops,
            draw: record.start,
            volume: if record.volume > 0.0 {
                record.volume
            } else {
                1.0
            },
            falloff: Falloff::of(record),
            curves: Vec::new(),
        })
    }

    /// The variant a start plays, `draw` (0 to 1) choosing by weight.
    pub fn take(&self, draw: f32) -> &SoundBuffer {
        let mut left = draw.clamp(0.0, 1.0) * self.takes.iter().map(|t| t.1).sum::<f32>();
        for (s, w) in &self.takes {
            if left < *w {
                return s;
            }
            left -= w;
        }
        &self.sound
    }

    /// What a start scales its gain and its rate by, for draws of 0 to 1:
    /// its record's level and pitch, each drawn between two ends as a
    /// sound starts ([`m2_assets::voice::StartDraw`], 0x82838320; the
    /// tyres' squeals, 2 semitones down to 1 up).
    pub fn started(&self, level: f32, pitch: f32) -> (f32, f32) {
        (self.draw.level_scale(level), self.draw.rate(pitch))
    }
}

impl EngineCue {
    /// Mixed cue `cue` of the `tables`, if it loops and its tracks find
    /// sounds. A track with several variants plays its first.
    pub fn read<R: Read + Seek>(
        source: &mut AssetSource<R>,
        tables: &[CueTable],
        cue: u32,
    ) -> Option<Self> {
        Self::looping(tables, cue, |b| SoundLibrary::load_banks(source, b))
    }

    /// [`read`](Self::read) with the banks `banks` loads.
    pub fn looping(
        tables: &[CueTable],
        cue: u32,
        banks: impl FnMut(&[u32]) -> SoundLibrary,
    ) -> Option<Self> {
        let mix = tables.iter().find_map(|t| t.mix(cue))?;
        if mix.seconds >= 0.0 {
            return None;
        }
        let read = Self::of(tables, cue, banks)?;
        (read.tracks.len() == mix.tracks.len()).then_some(read)
    }

    /// Cue `cue` of the `tables`, plain or mixed, looping or not, whose
    /// parameters move it as it plays (an engine pulling); its tracks
    /// that find sounds. `None` for none.
    pub fn read_any<R: Read + Seek>(
        source: &mut AssetSource<R>,
        tables: &[CueTable],
        cue: u32,
    ) -> Option<Self> {
        Self::of(tables, cue, |b| SoundLibrary::load_banks(source, b))
    }

    /// [`read_any`](Self::read_any) with the banks `banks` loads.
    pub fn of(
        tables: &[CueTable],
        cue: u32,
        mut banks: impl FnMut(&[u32]) -> SoundLibrary,
    ) -> Option<Self> {
        if let Some(mix) = tables.iter().find_map(|t| t.mix(cue)) {
            let tracks: Vec<EngineTrack> = mix
                .tracks
                .iter()
                .zip(&mix.curves)
                .filter_map(|(t, curves)| {
                    let record = tables
                        .iter()
                        .find(|c| c.hash == t.table)?
                        .records
                        .get(t.record as usize)?;
                    let mut track = EngineTrack::of(record, &mut banks)?;
                    track.start = t.start;
                    track.volume *= t.level;
                    track.curves = curves.clone();
                    Some(track)
                })
                .collect();
            return (!tracks.is_empty()).then_some(Self { tracks });
        }
        let (table, record) = tables.iter().find_map(|t| Some((t, t.cue_record(cue)?)))?;
        let mut track = EngineTrack::of(record, &mut banks)?;
        track.loops |= table.plain_cue(cue).is_some_and(|c| c.seconds < 0.0);
        Some(Self {
            tracks: vec![track],
        })
    }

    /// How far it carries: its farthest track's record's distance.
    pub fn reach(&self) -> f32 {
        self.tracks
            .iter()
            .map(|t| t.falloff.unwrap_or_default().far)
            .fold(0.0, f32::max)
    }

    /// Each track's gain and pitch with the parameters at `params` (hash,
    /// value): its volume curves multiplied together and into its
    /// record's level, the product held to 0 to 1, and its pitch curves
    /// added (as semitones, inferred). A curve of a parameter not given is
    /// passed over.
    ///
    /// From the 360 code: a track's events (0x82841308, each frame) start
    /// its volume at 1 and its pitch at 0; a parameter's curve (event
    /// kinds 5 and 6) reads the parameter's value from the cue's own list
    /// (0x82836800) and is joined straight between its points, flat past
    /// either end (0x82844418); a volume curve multiplies the volume, a
    /// pitch curve adds to the pitch. A voice's level (0x82838558) is its
    /// record's level times its track's volume times the category's,
    /// held to 0 to 1 as it is set.
    pub fn mix(&self, params: &[(u32, f32)]) -> Vec<(f32, f32)> {
        use m2_assets::voice::{CURVE_PITCH, CURVE_VOLUME};
        self.tracks
            .iter()
            .map(|t| {
                let (mut gain, mut semitones) = (t.volume, 0.0);
                for c in &t.curves {
                    let Some(&(_, x)) = params.iter().find(|p| p.0 == c.param) else {
                        continue;
                    };
                    match c.kind {
                        CURVE_VOLUME => gain *= c.at(x),
                        CURVE_PITCH => semitones += c.at(x),
                        _ => {}
                    }
                }
                (gain.clamp(0.0, 1.0), 2f32.powf(semitones / 12.0))
            })
            .collect()
    }
}

/// The sounds a template's `SoundKey` (a name hash, `prop_sheetmetal_sml`)
/// plays, each with its weight, how loud, and how they were found, for
/// the log.
#[derive(Clone, Debug, Default)]
pub struct KeySounds {
    pub sounds: Vec<(SoundBuffer, f32)>,
    pub volume: f32,
    /// The level and pitch each start is drawn at, about `volume` (a
    /// plain record's; a mix is rendered whole, at its tracks' middles).
    pub start: Option<m2_assets::voice::StartDraw>,
    /// How far it carries: its record's distances (a mixed cue's, the
    /// farthest of its tracks' records'), where the record gives them.
    pub falloff: Option<Falloff>,
    pub how: String,
    /// Whether it loops, as its cue says (a cue list entry's seconds,
    /// negative for a loop, [`m2_assets::voice::PlainCue::seconds`],
    /// [`m2_assets::MixedCue::seconds`]);
    /// `None` where no cue list entry says (a bank's or a block's sounds).
    pub looped: Option<bool>,
    /// For a cue record's sounds: how its starts pick among them
    /// ([`KeySounds::start`]).
    pub variants: Option<Variants>,
    /// The tracks of a mixed cue that [`PARAM_WATER`] moves, to mix again
    /// for someone in the water ([`KeySounds::wet`]); `sounds` has them
    /// mixed dry.
    pub tracks: Option<Arc<Vec<MixTrack>>>,
    /// The tracks of a mixed cue that plays until it is stopped (a fire's:
    /// its cue list entry's seconds negative and a track's record looping),
    /// to play a voice each ([`KeySounds::plays_on`]): looping tracks of
    /// unlike lengths don't come round together as one sound. `sounds` has
    /// them mixed, once through.
    pub layers: Option<Arc<Vec<Layer>>>,
}

/// A track of a mixed cue that plays on, as its record has it.
///
/// From the 360 code: a cue of several waves (`PalCueVar_MultiWave`,
/// 0x828451C0) starts a wave for each track as the cue's time reaches the
/// track's start (0x82844A20, 0x82842088), each at its record's drawn
/// level times its track's (0x82838558). A track that loops itself for
/// ever ([`m2_assets::voice::TrackLoop`]) over a record that doesn't is
/// played by its passes ([`Layer::pass`]) where a cue is started flat; on
/// objects and fires it is still played once, and one with a count of
/// passes is played once everywhere (not done).
#[derive(Clone, Debug)]
pub struct Layer {
    /// Seconds from the cue's start.
    pub start: f32,
    /// Its record's sounds; the volume is the record's level times the
    /// track's, on dry ground ([`level_at`]).
    pub sounds: KeySounds,
    /// How its track loops.
    pub looping: m2_assets::voice::TrackLoop,
}

impl Layer {
    /// One pass of its track's loop, of `sound` played at `rate` times its
    /// own, to be looped from the loop's start on; and that start, seconds
    /// after the cue's. `None` for a track that doesn't loop for ever, or
    /// whose record loops itself.
    ///
    /// From the 360 code: when the track's time reaches the loop's end it
    /// goes back to the loop's start, and the record is started again as
    /// its own start comes (0x82842088, 0x82841DA8, 0x82844BE8). A sound
    /// longer than what is left of its pass is cut there, where the 360
    /// starts another wave beside it (not done; the heartbeat's beats, the
    /// one use, are far shorter).
    pub fn pass(&self, sound: &SoundBuffer, rate: f32) -> Option<(SoundBuffer, f32)> {
        let over = &self.looping;
        let length = over.end - over.start;
        if !over.is_endless()
            || self.sounds.plays_on()
            || over.start < 0.0
            || length <= 0.0
            || !(over.start..over.end).contains(&self.start)
        {
            return None;
        }
        let sound = SoundBuffer {
            rate: (sound.rate as f32 * rate).round().max(1.0) as u32,
            ..sound.clone()
        };
        let mut pass = mix_layers(sound.hash, &[(&sound, self.start - over.start, 1.0)])?;
        let frames = (length * pass.rate as f32).round().max(1.0) as usize;
        let mut samples = pass.samples.to_vec();
        samples.resize(frames * usize::from(pass.channels), 0);
        pass.samples = samples.into();
        Some((pass, over.start))
    }
}

/// A mixed cue's track as [`KeySounds`] mixes it.
#[derive(Clone, Debug)]
pub struct MixTrack {
    /// Its record's variants.
    pub sounds: Vec<SoundBuffer>,
    /// Seconds from the cue's start.
    pub start: f32,
    /// Its record's level times its own.
    pub gain: f32,
    pub curves: Vec<m2_assets::voice::Curve>,
}

impl MixTrack {
    /// Its gain with `water` of the person under water: its volume curves
    /// of [`PARAM_WATER`] multiplied in, the product held to 0 to 1 (as
    /// [`EngineCue::mix`] has them). Curves of other parameters are passed
    /// over.
    fn gain_at(&self, water: f32) -> f32 {
        level_at(self.gain, &self.curves, water)
    }
}

/// `gain` as a track's `curves` move it with `water` of the person under
/// water ([`MixTrack::gain_at`]).
fn level_at(gain: f32, curves: &[m2_assets::voice::Curve], water: f32) -> f32 {
    use m2_assets::voice::CURVE_VOLUME;
    let mut moved = curves
        .iter()
        .filter(|c| c.param == PARAM_WATER && c.kind == CURVE_VOLUME)
        .map(|c| c.at(water))
        .peekable();
    if moved.peek().is_none() {
        return gain;
    }
    (gain * moved.product::<f32>()).clamp(0.0, 1.0)
}

/// Take `k` of a mixed cue with `water` of the person under water: each
/// track's `k`th variant (round its variants), its start and its gain.
fn take_of(tracks: &[MixTrack], k: usize, water: f32) -> Vec<(&SoundBuffer, f32, f32)> {
    tracks
        .iter()
        .map(|t| (&t.sounds[k % t.sounds.len()], t.start, t.gain_at(water)))
        .collect()
}

/// A cue record's variants as [`KeySounds`] holds them: the record (its
/// mode and weights), which of `sounds` each variant is (`None` for one
/// whose sound is not there), and the record's memory between starts,
/// shared by every copy (the 360 keeps one per cue).
#[derive(Clone, Debug)]
pub struct Variants {
    pub record: m2_assets::voice::Record,
    pub sound: Vec<Option<usize>>,
    pub memory: Arc<std::sync::Mutex<m2_assets::voice::VariantMemory>>,
}

impl KeySounds {
    /// Every decoded sound it holds, for the memory log
    /// ([`crate::memory`]).
    pub fn buffers(&self) -> Vec<&SoundBuffer> {
        let mut out: Vec<_> = self.sounds.iter().map(|(s, _)| s).collect();
        let tracks = self.tracks.iter().flat_map(|t| t.iter());
        out.extend(tracks.flat_map(|t| &t.sounds));
        for layer in self.layers.iter().flat_map(|l| l.iter()) {
            out.extend(layer.sounds.buffers());
        }
        out
    }

    /// What a start plays for someone with `water` of them under water
    /// (0 to 1), for `draw` evenly in 0 to 1: one of its takes with its
    /// tracks at that water's levels. `None` on dry ground and for a cue
    /// the water doesn't move: what [`pick`](Self::pick) gives is right.
    pub fn wet(&self, water: f32, draw: f32) -> Option<SoundBuffer> {
        let tracks = self.tracks.as_ref().filter(|_| water > 0.0)?;
        let takes = self.sounds.len();
        let k = ((draw * takes as f32) as usize).min(takes.saturating_sub(1));
        let hash = self.sounds.first()?.0.hash;
        mix_layers(hash, &take_of(tracks, k, water))
    }

    /// Its cue's record, where it has one.
    pub fn record(&self) -> Option<&m2_assets::voice::Record> {
        self.variants.as_ref().map(|v| &v.record)
    }

    /// Whether it plays until it is stopped, as its record says, or as its
    /// mixed cue and one of its tracks' records do ([`KeySounds::layers`]).
    pub fn plays_on(&self) -> bool {
        self.layers.is_some() || self.record().is_some_and(|r| r.loops)
    }

    /// What a start plays at, for draws of 0 to 1: its gain and its rate.
    pub fn started(&self, level_draw: f32, pitch_draw: f32) -> (f32, f32) {
        match &self.start {
            Some(s) => (self.volume * s.level_scale(level_draw), s.rate(pitch_draw)),
            None => (self.volume, 1.0),
        }
    }

    /// What sound key `key` plays: a cue of the world's cue `tables`
    /// ([`Self::of_cue`]); else a bank named so, each of its sounds alike
    /// (as a cue's variants would be: which is the break the bank doesn't
    /// say); else the banks of a block named so. `None` when none of these
    /// is there: the key names something not yet read.
    pub fn resolve<R: Read + Seek>(
        source: &mut AssetSource<R>,
        tables: &[CueTable],
        key: u32,
    ) -> Option<Self> {
        let banks = |b: &[u32]| SoundLibrary::load_banks(source, b);
        if let Some(found) = Self::of_cue(tables, key, banks) {
            return Some(found);
        }
        let library = SoundLibrary::load_banks(source, &[key]);
        if let Some(found) = library
            .bank_hash(key)
            .and_then(|(_, list)| Self::alike(list, "the bank named so".to_owned(), tables, key))
        {
            return Some(found);
        }
        let library = SoundLibrary::load_hashes(source, &[key]).ok()?;
        let (name, list) = library.bank_hash(key)?;
        Self::alike(list, format!("the banks of block {name}"), tables, key)
    }

    /// What cue `key` of the cue `tables` plays, its banks read by
    /// `banks`: a table at a time, the record or the tracks its cue list
    /// names for the cue; else, with the cue in no list, the first record
    /// whose own first word it is.
    ///
    /// Recovered code: the 360 looks a cue up in the loaded banks in order
    /// (0x82835EC8), through each bank's rows that lead from the cue to
    /// what it plays (0x82835BF8). Inferred: that those rows are the cue
    /// list. From samples (the log of 2026-12-24): a record may be named
    /// after a cue whose tracks don't have it (`709ec787`'s `da560b24#0`),
    /// so that name does not say what the cue plays. The fallback to it is
    /// the port's, for records no list names.
    pub fn of_cue(
        tables: &[CueTable],
        key: u32,
        mut banks: impl FnMut(&[u32]) -> SoundLibrary,
    ) -> Option<Self> {
        if key == 0 {
            return None;
        }
        let listed = tables.iter().find_map(|t| {
            t.cue_record(key)
                .and_then(|r| Self::plain(tables, t, r, key, &mut banks))
                .or_else(|| Self::mixed(tables, t.mix(key)?, &mut banks))
        });
        listed.or_else(|| {
            tables.iter().find_map(|t| {
                let r = t.records.iter().find(|r| r.cue == key)?;
                Self::plain(tables, t, r, key, &mut banks)
            })
        })
    }

    /// What cue `key` plays by one `record` of table `t`, at the record's
    /// level: 0 is silent, as the 360 has it (0x82842E40).
    fn plain(
        tables: &[CueTable],
        t: &CueTable,
        record: &m2_assets::voice::Record,
        key: u32,
        banks: &mut impl FnMut(&[u32]) -> SoundLibrary,
    ) -> Option<Self> {
        let names = banks_of([record]);
        let mut found = Self::of_record(&banks(&names), record)?;
        found.how = format!(
            "cue of table {:08x}: {} of its {} variants ({:?}; banks {}), volume {:.2}, heard {:.0} to {:.0} m; {}",
            t.hash,
            found.sounds.len(),
            record.variants.len(),
            record.variation,
            names
                .iter()
                .map(|b| format!("{b:08x}"))
                .collect::<Vec<_>>()
                .join(", "),
            record.volume,
            record.min_distance,
            record.max_distance,
            cue_listing(tables, key)
        );
        found.looped = t.plain_cue(key).map(|c| c.seconds < 0.0);
        Some(found)
    }

    /// A record's sounds in the banks of `library`, at the record's level.
    fn of_record(library: &SoundLibrary, record: &m2_assets::voice::Record) -> Option<Self> {
        let mut sounds: Vec<(SoundBuffer, f32)> = Vec::new();
        let sound = record
            .variants
            .iter()
            .map(|&(bank, i, weight)| {
                let (_, list) = library.bank_hash(bank)?;
                let s = list.get(i as usize).filter(|s| s.frames() > 0)?;
                sounds.push((s.clone(), weight.max(0.0)));
                Some(sounds.len() - 1)
            })
            .collect();
        (!sounds.is_empty()).then(|| Self {
            sounds,
            volume: record.volume.max(0.0),
            start: Some(record.start),
            falloff: Falloff::of(record),
            variants: Some(Variants {
                record: record.clone(),
                sound,
                memory: Default::default(),
            }),
            ..Self::default()
        })
    }

    /// The sounds of a bank or block named after cue `key`, each alike,
    /// found as `how` says. The log also gets how the cue `tables` name the
    /// cue ([`cue_listing`]): a mix there with no sound to layer ends here.
    fn alike(list: &[SoundBuffer], how: String, tables: &[CueTable], key: u32) -> Option<Self> {
        let sounds: Vec<(SoundBuffer, f32)> = list
            .iter()
            .filter(|s| s.frames() > 0)
            .map(|s| (s.clone(), 1.0))
            .collect();
        (!sounds.is_empty()).then(|| Self {
            start: None,
            variants: None,
            tracks: None,
            layers: None,
            how: format!(
                "{how}: {} sounds ({}), each alike; {}",
                sounds.len(),
                sounds
                    .iter()
                    .map(|(s, _)| format!("{:08x} {:.2} s", s.hash, s.seconds()))
                    .collect::<Vec<_>>()
                    .join(", "),
                cue_listing(tables, key)
            ),
            sounds,
            volume: 1.0,
            falloff: None,
            looped: None,
        })
    }

    /// A mixed cue's sounds: its tracks' records layered, each from its
    /// start, as [`MIXES`] takes of them (take `k` plays each record's
    /// `k`th variant, round its variants), each at its record's level times
    /// its track's: a level of 0 is silent, as the 360 has it (0x82842E40).
    fn mixed(
        tables: &[CueTable],
        mix: &m2_assets::MixedCue,
        banks: &mut impl FnMut(&[u32]) -> SoundLibrary,
    ) -> Option<Self> {
        let records: Vec<(&m2_assets::voice::Record, &m2_assets::voice::Track, &[_])> = mix
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let table = tables.iter().find(|c| c.hash == t.table)?;
                let curves = mix.curves.get(i).map_or(&[][..], Vec::as_slice);
                Some((table.records.get(t.record as usize)?, t, curves))
            })
            .collect();
        let library = banks(&banks_of(records.iter().map(|r| r.0)));
        // As far as its farthest-carrying record.
        let falloff = records
            .iter()
            .filter_map(|(r, _, _)| Falloff::of(r))
            .reduce(|a, b| if b.far > a.far { b } else { a });
        let mut layers: Vec<MixTrack> = records
            .iter()
            .map(|(r, track, curves)| {
                let sounds: Vec<SoundBuffer> = r
                    .variants
                    .iter()
                    .filter_map(|&(bank, i, _)| library.bank_hash(bank)?.1.get(i as usize).cloned())
                    .filter(|s| s.frames() > 0)
                    .collect();
                MixTrack {
                    sounds,
                    start: track.start,
                    gain: r.volume.max(0.0) * track.level,
                    curves: curves.to_vec(),
                }
            })
            .filter(|t| !t.sounds.is_empty())
            .collect();
        // A loop (-1 s) starts at its first track: no silence ahead of it
        // each time round (inferred; the minigun's starts 0.033 s in).
        let lead = if mix.seconds < 0.0 {
            layers.iter().map(|l| l.start).fold(f32::INFINITY, f32::min)
        } else {
            0.0
        };
        for t in &mut layers {
            t.start = (t.start - lead).max(0.0);
        }
        let most = layers.iter().map(|t| t.sounds.len()).max()?;
        let takes = most.clamp(1, MIXES);
        let mut peak = 0.0_f32;
        let sounds: Vec<(SoundBuffer, f32)> = (0..takes)
            .filter_map(|k| {
                let picked = take_of(&layers, k, 0.0);
                peak = peak.max(layers_peak(&picked).unwrap_or(0.0));
                Some((mix_layers(mix.cue, &picked)?, 1.0))
            })
            .collect();
        let watered = layers
            .iter()
            .any(|t| t.curves.iter().any(|c| c.param == PARAM_WATER));
        let plays_on = mix.seconds < 0.0 && records.iter().any(|(r, _, _)| r.loops);
        let voices = plays_on.then(|| {
            let layers = records.iter().filter_map(|(r, track, curves)| {
                let mut sounds = Self::of_record(&library, r)?;
                sounds.volume = level_at(sounds.volume * track.level, curves, 0.0);
                Some(Layer {
                    start: track.start,
                    sounds,
                    looping: track.looping,
                })
            });
            Arc::new(layers.collect())
        });
        (!sounds.is_empty()).then(|| Self {
            start: None,
            looped: Some(mix.seconds < 0.0),
            variants: None,
            layers: voices,
            how: format!(
                "mixed cue: {} of its {} tracks ({}), {} takes of {:.2} s, peak {peak:.2} of full scale; {}",
                layers.len(),
                mix.tracks.len(),
                layers
                    .iter()
                    .map(|t| format!(
                        "{} at {:.2} s x{:.2} ({} Hz)",
                        t.sounds.len(),
                        t.start,
                        t.gain_at(0.0),
                        t.sounds[0].rate
                    ))
                    .collect::<Vec<_>>()
                    .join(", "),
                sounds.len(),
                sounds[0].0.seconds(),
                track_levels(&records)
            ),
            sounds,
            volume: 1.0,
            falloff,
            tracks: watered.then(|| Arc::new(layers)),
        })
    }

    /// The loudest of its sounds' [`SoundBuffer::punch`].
    pub fn punch(&self) -> f32 {
        self.sounds
            .iter()
            .map(|(s, _)| s.punch())
            .fold(0.0, f32::max)
    }

    /// What a start plays, for `draw` evenly in 0 to 1: a cue record's
    /// sounds by the record's mode ([`m2_assets::voice::Record::pick_variant`]:
    /// in order, at random by weight, or shuffled without repeating the
    /// last), remembered between starts; else [`pick`](Self::pick). A
    /// variant whose sound is not there falls back to `pick`.
    pub fn start(&self, draw: f32) -> Option<&SoundBuffer> {
        if let Some(v) = &self.variants {
            let mut memory = v.memory.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = v
                .record
                .pick_variant(&mut memory, draw)
                .and_then(|k| v.sound.get(k).copied().flatten())
            {
                return self.sounds.get(i).map(|s| &s.0);
            }
        }
        self.pick(draw)
    }

    /// One of its sounds, `pick` (0 to 1) choosing by weight.
    pub fn pick(&self, pick: f32) -> Option<&SoundBuffer> {
        let total: f32 = self.sounds.iter().map(|s| s.1).sum();
        if total <= 0.0 {
            let i = (pick * self.sounds.len() as f32) as usize;
            return self
                .sounds
                .get(i.min(self.sounds.len().saturating_sub(1)))
                .map(|s| &s.0);
        }
        let mut left = pick.clamp(0.0, 1.0) * total;
        for (s, w) in &self.sounds {
            if left <= *w {
                return Some(s);
            }
            left -= w;
        }
        self.sounds.last().map(|s| &s.0)
    }
}

/// The banks `records` play from, each once.
fn banks_of<'r>(records: impl IntoIterator<Item = &'r m2_assets::voice::Record>) -> Vec<u32> {
    let mut banks: Vec<u32> = records
        .into_iter()
        .flat_map(|r| r.variants.iter().map(|v| v.0))
        .collect();
    banks.sort_unstable();
    banks.dedup();
    banks
}

/// The levels a mix's `records` are played at, for the log: each track's
/// record, the record's level times the track's, and whether it loops.
fn track_levels(
    records: &[(
        &m2_assets::voice::Record,
        &m2_assets::voice::Track,
        &[m2_assets::voice::Curve],
    )],
) -> String {
    let each: Vec<String> = records
        .iter()
        .map(|(r, t, _)| {
            format!(
                "{:08x}#{} {:.2} x {:.2}{}",
                t.table,
                t.record,
                r.volume,
                t.level,
                if r.loops { " looping" } else { "" }
            )
        })
        .collect();
    format!("levels {}", each.join(", "))
}

/// The most records named after a cue [`cue_listing`] writes out.
const LISTED_RECORDS: usize = 8;

/// Every way the cue `tables` name cue `key`, for the log: its cue list
/// entries, plain or mixed (a mix's tracks each by table, record, start
/// and level), and the records whose own first word it is.
///
/// [`KeySounds::of_cue`] goes by the list; a record so named is only taken
/// where no list has the cue.
pub fn cue_listing(tables: &[CueTable], key: u32) -> String {
    let mut listed = Vec::new();
    let mut named = Vec::new();
    for t in tables {
        if let Some(c) = t.plain_cue(key) {
            listed.push(format!(
                "plain in {:08x} (record {}, {:.2} s)",
                t.hash, c.record, c.seconds
            ));
        }
        if let Some(m) = t.mix(key) {
            let tracks: Vec<String> = m
                .tracks
                .iter()
                .map(|k| {
                    format!(
                        "{:08x}#{} at {:.2} s x{:.2}",
                        k.table, k.record, k.start, k.level
                    )
                })
                .collect();
            listed.push(format!(
                "mixed in {:08x} ({:.2} s: {})",
                t.hash,
                m.seconds,
                tracks.join(", ")
            ));
        }
        named.extend(
            t.records
                .iter()
                .enumerate()
                .filter(|(_, r)| r.cue == key && key != 0)
                .map(|(i, r)| {
                    format!(
                        "{:08x}#{i} level {:.2}, {} variants",
                        t.hash,
                        r.volume,
                        r.variants.len()
                    )
                }),
        );
    }
    let more = named.len().saturating_sub(LISTED_RECORDS);
    named.truncate(LISTED_RECORDS);
    let or_none = |v: Vec<String>| {
        if v.is_empty() {
            "none".to_owned()
        } else {
            v.join("; ")
        }
    };
    format!(
        "cue list: {}; records named so: {}{}",
        or_none(listed),
        or_none(named),
        if more > 0 {
            format!("; and {more} more")
        } else {
            String::new()
        }
    )
}

/// Most takes a mixed cue is pre-mixed into (each a different pick of
/// its records' variants).
const MIXES: usize = 4;

/// `layers` (a sound, its start in seconds and its gain) summed into one
/// sound hashed `hash`: at the highest rate among them (the others joined
/// straight between their samples), stereo if any layer is (a mono layer
/// goes to both sides), scaled to fit 16 bits. `None` if there are none.
pub fn mix_layers(hash: u32, layers: &[(&SoundBuffer, f32, f32)]) -> Option<SoundBuffer> {
    let (sum, channels, rate) = sum_layers(layers)?;
    // Scaled down as a whole where the layers' sum overflows (invented:
    // the game's mixer is not decoded; clipped, a pistol's five layers
    // cut off over 1,000 samples).
    let peak = sum.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    let fit = if peak > 32767.0 { 32767.0 / peak } else { 1.0 };
    Some(SoundBuffer {
        hash,
        channels,
        rate,
        samples: sum
            .iter()
            .map(|v| (v * fit).round().clamp(-32768.0, 32767.0) as i16)
            .collect(),
    })
}
/// `layers` summed (see [`mix_layers`]): the samples, channels and rate.
fn sum_layers(layers: &[(&SoundBuffer, f32, f32)]) -> Option<(Vec<f32>, u16, u32)> {
    let layers: Vec<_> = layers.iter().filter(|l| l.0.rate > 0).collect();
    let rate = layers.iter().map(|l| l.0.rate).max()?;
    let channels: u16 = if layers.iter().any(|l| l.0.channels > 1) {
        2
    } else {
        1
    };
    let ch = usize::from(channels);
    let offset = |start: f32| (start.max(0.0) * rate as f32).round() as usize;
    let length = |s: &SoundBuffer| {
        (s.frames() as u64 * u64::from(rate)).div_ceil(u64::from(s.rate)) as usize
    };
    let frames = layers
        .iter()
        .map(|(s, start, _)| offset(*start) + length(s))
        .max()?;
    let mut sum = vec![0.0_f32; frames * ch];
    for (s, start, gain) in &layers {
        let at = offset(*start);
        let sc = usize::from(s.channels.max(1));
        let Some(last) = s.frames().checked_sub(1) else {
            continue;
        };
        let step = f64::from(s.rate) / f64::from(rate);
        for f in 0..length(s) {
            let from = f as f64 * step;
            let i = (from as usize).min(last);
            let part = (from - i as f64) as f32;
            for c in 0..ch {
                let v = |i: usize| f32::from(s.samples[i * sc + c.min(sc - 1)]);
                let v = v(i) + (v((i + 1).min(last)) - v(i)) * part;
                sum[(at + f) * ch + c] += v * gain;
            }
        }
    }
    Some((sum, channels, rate))
}

/// How loud `layers` summed peak, as a share of 16 bits' full scale
/// (above 1: the sum overflows).
pub fn layers_peak(layers: &[(&SoundBuffer, f32, f32)]) -> Option<f32> {
    let (sum, _, _) = sum_layers(layers)?;
    Some(sum.iter().fold(0.0_f32, |m, v| m.max(v.abs())) / 32767.0)
}

/// A bank's sound, decoded.
fn buffer(s: &m2_assets::sound::Sound) -> SoundBuffer {
    SoundBuffer {
        hash: s.hash,
        channels: s.channels,
        rate: s.rate,
        samples: s
            .pcm
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect(),
    }
}

/// Steady engine loops run this long, seconds (shorter sounds are horns
/// and gear changes, longer ones sweeps).
const LOOP_SHORTEST: f32 = 1.8;
const LOOP_LONGEST: f32 = 8.5;
/// A steady loop's level varies at most this much, dB: from tenth to
/// tenth of it, and (between its quietest and loudest tenth of 0.1 s
/// windows) within them, where a rev or a gear change would show.
const STEADY_TENTHS: f32 = 3.5;
const STEADY_WINDOWS: f32 = 6.0;

/// How alike each tenth of a second of a held note is to itself a period
/// on, at least, and how far apart its tenths' levels may be, dB
/// ([`SoundBuffer::is_tone`]). The horns measure 0.98 to 1.00 and 0.1 dB.
const TONE_ALIKE: f32 = 0.95;
const TONE_LEVEL: f32 = 1.5;

/// A vehicle's horn, as its engine bank holds one: a held note exactly
/// this many frames long at [`HORN_RATE`]. No name says so (no
/// `<bank>_horn`, `_honk` or the like hashes to any sound or cue), but two
/// recordings recur bank after bank, each one note held level for 0.83 s
/// with nothing before or after it, as a horn played while held is: a
/// car's (36,567 frames, in the banks of the jeep, the Ferrari, the dune
/// buggy, the dirt bike and the newer four-cylinder cars) and a lorry's
/// (36,597 frames, in the bus's, the semi's and both large diesels'). No
/// other sound of either length is in any bank, and tanks, boats and
/// helicopters hold neither (from samples: the 514 sounds of the 38
/// vehicle banks measured; which the engine plays as the horn is inferred).
pub const HORN_FRAMES: [usize; 2] = [36_567, 36_597];
pub const HORN_RATE: u32 = 44_100;
/// Most loops an engine crossfades between.
const ENGINE_LOOPS: usize = 4;
/// Engines heard in a playthrough, for banks that name no loops: the bank,
/// the loop that plays, and how far it is pitched idling and flat out. The
/// Xbox 360 playthrough's AMX-30 runs on `veh_tankmed`'s 13515df7 at 0.84
/// to 0.97 of its own pitch, from idle to 10 m/s (the other steady sounds
/// of that bank, measured as loops, are its tracks' and others' it
/// shares with the other tank banks).
const HEARD: [(&str, u32, (f32, f32)); 1] = [("veh_tankmed", 0x1351_5df7, (0.84, 1.0))];

/// What an engine sound is for: a steady loop (0 idling, 1 slow, 2 at
/// middling revs, 3 fast), or starting or stopping the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Loop(usize),
    Start,
    Stop,
}

/// The endings of an engine's sounds' names, by part: `veh_semi_idle_loop`,
/// `veh_bus_slow_loop_02`, a BMW's `_low_loop` and `_hi_loop`.
const PARTS: &[(&str, Part)] = &[
    ("idle_loop", Part::Loop(0)),
    ("slow_loop", Part::Loop(1)),
    ("slow_loop_01", Part::Loop(1)),
    ("slow_loop_02", Part::Loop(1)),
    ("low_loop", Part::Loop(1)),
    ("med_loop", Part::Loop(2)),
    ("fast_loop", Part::Loop(3)),
    ("hi_loop", Part::Loop(3)),
    ("high_loop", Part::Loop(3)),
    ("start", Part::Start),
    ("start_01", Part::Start),
    ("stop", Part::Stop),
];

/// Banks whose sounds are named after the vehicle recorded, not the bank:
/// the fire engine's in `veh_largedieselnew` (`veh_firetruck_idle_loop`),
/// a BMW 5's, an old Cobra's.
const NAMED_AFTER: &[(&str, &str)] = &[
    ("veh_largedieselnew", "veh_firetruck"),
    ("veh_8cylinderluxury", "veh_bmw5"),
    ("veh_8cylinderold", "veh_cobra"),
];

/// And the sounds of banks named after a vehicle not yet known, by hash.
/// Each is `veh_<vehicle>_` and one of [`PARTS`]' endings: every beginning
/// of up to seven letters was tried before every ending, and in each bank
/// these hashes agree on one beginning (a few endings more were found
/// after it). `veh_largegasold` plays the pickup's `slow_loop_02`, which it
/// holds too. The Cobra's bank names its idle and slow loops after the
/// Cobra but its middling and fast ones (`_med`, `_fast`) after another.
const HASHED_PARTS: &[(u32, Part)] = &[
    // veh_4cylindernew
    (0x806e_54cf, Part::Loop(0)),
    (0xb0b6_46f3, Part::Loop(1)),
    (0xd66f_dc8a, Part::Loop(3)),
    (0xc59a_cfb0, Part::Start),
    (0x12d9_a610, Part::Stop),
    // veh_4cylinderracing
    (0xda04_337e, Part::Loop(0)),
    (0x9c68_99c2, Part::Loop(3)),
    (0x7025_6f71, Part::Start),
    (0xa5e4_b543, Part::Stop),
    // veh_8cylinderold (the Cobra's middling and fast loops)
    (0x2194_c12c, Part::Loop(2)),
    (0xec9d_e3e4, Part::Loop(3)),
    // veh_8cylinderjapanese
    (0x1a26_2d1e, Part::Loop(0)),
    (0xc32a_00a0, Part::Loop(1)),
    (0x0c80_36b8, Part::Loop(2)),
    (0x26ae_5f1c, Part::Loop(3)),
    (0xae95_0291, Part::Start),
    (0xde08_1363, Part::Stop),
    // veh_8cylindertruck (the Ford F-150)
    (0x0de2_278b, Part::Loop(0)),
    (0xff10_6b9c, Part::Loop(1)),
    (0x9640_0153, Part::Loop(2)),
    (0x0487_aa57, Part::Loop(3)),
    (0x49e3_4594, Part::Start),
    (0x73df_8c1c, Part::Stop),
    // veh_largedieselold (the LAV III)
    (0x47b1_b7af, Part::Loop(0)),
    (0x225b_7aff, Part::Loop(2)),
    (0x64f9_32c3, Part::Loop(3)),
    (0xf50d_d090, Part::Start),
    (0xc235_e3f0, Part::Stop),
    // veh_largegascrappy (the HMMWV, the Valiant)
    (0x6ade_f5c7, Part::Loop(0)),
    (0xb651_da77, Part::Loop(2)),
    (0x48b8_3c9b, Part::Loop(3)),
    (0x2c70_e102, Part::Start),
    (0x2fab_d948, Part::Stop),
    // veh_largegasnew
    (0x7eb8_4787, Part::Loop(0)),
    (0x9158_db37, Part::Loop(2)),
    (0x0595_f25b, Part::Loop(3)),
    (0xa9c1_e748, Part::Start),
    (0x3170_b608, Part::Stop),
    // veh_largegasold
    (0x9c59_602d, Part::Loop(0)),
    (0x3729_cd61, Part::Loop(1)),
    (0xeee1_ef9a, Part::Start),
    (0xdbb0_da8e, Part::Stop),
    // veh_tankdiesel: its one loop (`_lp`) and its stop.
    (0x4a4f_9c2f, Part::Loop(0)),
    (0xbf33_f8fb, Part::Stop),
];

/// How far a bank's lone loop is pitched idling and flat out, when its
/// name says it is the idle (a tank diesel's, a hatchback's with no
/// other).
const LONE_LOOP: (f32, f32) = (1.0, 1.8);

/// A vehicle engine's sounds from its bank: steady loops from idle up,
/// and the one-shots of starting and stopping it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineSounds {
    /// Steady loops, idle first, each with its pitch (Hz) where one could
    /// be measured.
    pub loops: Vec<(SoundBuffer, Option<f32>)>,
    pub start: Option<SoundBuffer>,
    pub stop: Option<SoundBuffer>,
    /// Picked by name (`veh_semi_idle_loop`, ...), rather than measured.
    pub named: bool,
    /// A single loop's pitch idling and flat out: as heard in a
    /// playthrough ([`HEARD`]), or a bank's only named loop's
    /// ([`LONE_LOOP`]).
    pub heard: Option<(f32, f32)>,
    /// Its horn, played for as long as it is held ([`Self::horn_of`]).
    pub horn: Option<SoundBuffer>,
}

impl EngineSounds {
    /// Every decoded sound it holds, for the memory log
    /// ([`crate::memory`]).
    pub fn buffers(&self) -> impl Iterator<Item = &SoundBuffer> {
        let loops = self.loops.iter().map(|(s, _)| s);
        loops.chain(&self.start).chain(&self.stop).chain(&self.horn)
    }

    /// The engine sounds of `sounds`, bank `bank` (see [`Self::engine`]),
    /// and the bank's horn ([`Self::horn_of`]).
    pub fn pick(bank: &str, sounds: &[SoundBuffer]) -> Self {
        Self {
            horn: Self::horn_of(sounds),
            ..Self::engine(bank, sounds)
        }
    }

    /// The horn among a bank's sounds: the held note of a length
    /// [`HORN_FRAMES`] gives.
    pub fn horn_of(sounds: &[SoundBuffer]) -> Option<SoundBuffer> {
        sounds
            .iter()
            .find(|s| s.rate == HORN_RATE && HORN_FRAMES.contains(&s.frames()) && s.is_tone())
            .cloned()
    }

    /// The engine sounds of `sounds`, bank `bank` (`veh_semi`): by name
    /// where the bank names them (`<bank>_idle_loop`, `_slow_loop`,
    /// `_med_loop`, `_fast_loop`, `_start`, `_stop`, or after the vehicle
    /// recorded: [`NAMED_AFTER`], [`HASHED_PARTS`]), else its steady loops
    /// (no revs, sweeps or gear changes), the lowest pitched first, at
    /// most four spread from lowest to highest. Which unnamed one-shot
    /// starts or stops the engine can't be told by measuring: none.
    fn engine(bank: &str, sounds: &[SoundBuffer]) -> Self {
        let after = NAMED_AFTER
            .iter()
            .find(|(b, _)| *b == bank)
            .map_or(bank, |(_, vehicle)| *vehicle);
        let part = |s: &SoundBuffer| {
            PARTS
                .iter()
                .find(|(ending, _)| name_hash(&format!("{after}_{ending}")) == s.hash)
                .map(|(_, p)| *p)
                .or_else(|| {
                    HASHED_PARTS
                        .iter()
                        .find(|(h, _)| *h == s.hash)
                        .map(|(_, p)| *p)
                })
        };
        let parts: Vec<(&SoundBuffer, Part)> = sounds
            .iter()
            .filter(|s| s.frames() > 0)
            .filter_map(|s| Some((s, part(s)?)))
            .collect();
        let find = |want: Part| {
            parts
                .iter()
                .find(|(_, p)| *p == want)
                .map(|(s, _)| (*s).clone())
        };
        let loops: Vec<SoundBuffer> = (0..4).filter_map(|k| find(Part::Loop(k))).collect();
        if !loops.is_empty() {
            let lone = loops.len() == 1;
            return Self {
                loops: loops
                    .into_iter()
                    .map(|s| {
                        let f = s.fundamental();
                        (s, f)
                    })
                    .collect(),
                start: find(Part::Start),
                stop: find(Part::Stop),
                named: true,
                heard: lone.then_some(LONE_LOOP),
                horn: None,
            };
        }
        if let Some((s, pitch)) = HEARD.iter().find_map(|&(b, hash, pitch)| {
            let s = sounds
                .iter()
                .find(|s| b == bank && s.hash == hash && s.frames() > 0)?;
            Some((s, pitch))
        }) {
            return Self {
                loops: vec![(s.clone(), s.fundamental())],
                start: None,
                stop: None,
                named: false,
                heard: Some(pitch),
                horn: None,
            };
        }
        let mut steady: Vec<(&SoundBuffer, Option<f32>)> = sounds
            .iter()
            .filter(|s| (LOOP_SHORTEST..=LOOP_LONGEST).contains(&s.seconds()) && s.is_steady())
            .map(|s| (s, s.fundamental()))
            .collect();
        // By pitch where every loop has one, else by how busy they sound.
        if steady.iter().all(|(_, f)| f.is_some()) {
            steady.sort_by(|a, b| a.1.unwrap_or(0.0).total_cmp(&b.1.unwrap_or(0.0)));
        } else {
            steady.sort_by(|a, b| a.0.crossing_rate().total_cmp(&b.0.crossing_rate()));
        }
        let n = steady.len();
        let picks: Vec<usize> = if n <= ENGINE_LOOPS {
            (0..n).collect()
        } else {
            let mut p: Vec<usize> = (0..ENGINE_LOOPS)
                .map(|k| (k * (n - 1) + (ENGINE_LOOPS - 1) / 2) / (ENGINE_LOOPS - 1))
                .collect();
            p.dedup();
            p
        };
        Self {
            loops: picks
                .into_iter()
                .map(|i| (steady[i].0.clone(), steady[i].1))
                .collect(),
            start: None,
            stop: None,
            named: false,
            heard: None,
            horn: None,
        }
    }
}

/// The streamed music and ambience.
#[derive(Debug, Clone)]
pub struct Streams {
    /// `data/Audios`.
    dir: PathBuf,
    pub music: StreamIndex,
    pub ambience: StreamIndex,
    /// The music's entry and exit markers (`MusicMarkers`), for the decks'
    /// crossfades ([`crate::music_decks`]).
    pub markers: Option<m2_assets::music_markers::MusicMarkers>,
}

impl Streams {
    /// Reads the music and ambience indexes from the install's archive.
    pub fn load<R: Read + Seek>(
        install: &Install,
        source: &mut AssetSource<R>,
    ) -> Result<Self, AssetError> {
        let index = source.archive().index();
        let blocks: Vec<usize> = (0..index.blocks().len())
            .filter(|&b| {
                let p = &index.blocks()[b].path;
                p.contains("music") || p.contains("sound_resident")
            })
            .collect();
        let (mut music, mut ambience, mut markers) = (None, None, None);
        for b in blocks {
            let decoded = source.block(b)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                if e.type_hash == m2_assets::music_markers::MUSIC_MARKERS_TYPE {
                    markers = m2_assets::music_markers::MusicMarkers::parse(data);
                    continue;
                }
                if e.type_hash != SOUND_BANK_TYPE {
                    continue;
                }
                if let Ok(idx) = StreamIndex::parse(data) {
                    match idx.file.as_str() {
                        "music.pws" => music = Some(idx),
                        "ambience.pws" => ambience = Some(idx),
                        _ => {}
                    }
                }
            }
        }
        let missing = |what: &str| AssetError::Io {
            path: install.world_archive(),
            source: std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no {what} index in the archive"),
            ),
        };
        Ok(Self {
            dir: install.data.join("Audios"),
            music: music.ok_or_else(|| missing("music"))?,
            ambience: ambience.ok_or_else(|| missing("ambience"))?,
            markers,
        })
    }

    /// Reads and decodes stream `i` of `index` (one of this set's).
    pub fn decode(&self, index: &StreamIndex, i: usize) -> Result<SoundBuffer, AssetError> {
        decode_stream(&self.dir.join(&index.file), index, i)
    }
}

/// Reads and decodes stream `i` of `index` from the stream file at `path`.
fn decode_stream(
    path: &std::path::Path,
    index: &StreamIndex,
    i: usize,
) -> Result<SoundBuffer, AssetError> {
    let io = |source| AssetError::Io {
        path: path.to_path_buf(),
        source,
    };
    let s = index.streams.get(i).ok_or_else(|| {
        io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("no stream {i}"),
        ))
    })?;
    let mut f = File::open(path).map_err(io)?;
    f.seek(SeekFrom::Start(u64::from(s.offset))).map_err(io)?;
    let mut data = vec![0u8; s.encoded_len as usize];
    f.read_exact(&mut data).map_err(io)?;
    Ok(SoundBuffer {
        hash: s.hash,
        channels: s.channels,
        rate: s.rate,
        samples: decode_xbox_adpcm(&data, s.channels).into(),
    })
}

/// The characters' voices: the voice stream (`vo_stream.english.pws`)
/// and the resident voice sets' cue tables, from `English.wad`. A set is
/// keyed by the name hash of its name (`vo_jen`); each line names the
/// stream it plays and is keyed by its subtitle's text id.
#[derive(Debug, Clone)]
pub struct Voices {
    path: PathBuf,
    pub index: StreamIndex,
    pub sets: Vec<CueTable>,
}

impl Voices {
    /// Reads the voice index and the `vo_resident` cue tables from the
    /// install's `English.wad`.
    pub fn load(install: &Install) -> Result<Self, AssetError> {
        let wad = install.data.join("English.wad");
        let io = |source| AssetError::Io {
            path: wad.clone(),
            source,
        };
        let file = File::open(&wad).map_err(io)?;
        let mut source = AssetSource::new(std::io::BufReader::new(file))?;
        let paths: Vec<String> = source
            .archive()
            .index()
            .blocks()
            .iter()
            .map(|b| b.path.clone())
            .collect();
        let (mut index, mut sets) = (None, Vec::new());
        for (b, path) in paths.iter().enumerate() {
            let resident = path.contains("vo_resident");
            if !resident && !path.contains("\\resident_P") {
                continue;
            }
            let decoded = source.block(b)?;
            for (e, data) in BlockContents::parse(&decoded)?.iter() {
                match e.type_hash {
                    SOUND_BANK_TYPE => {
                        if let Ok(i) = StreamIndex::parse(data)
                            && i.file.starts_with("vo_stream")
                        {
                            index = Some(i);
                        }
                    }
                    CUE_TABLE_TYPE if resident => {
                        if let Ok(t) = CueTable::parse(data) {
                            sets.push(t);
                        }
                    }
                    _ => {}
                }
            }
        }
        let index = index.ok_or_else(|| {
            io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no voice stream index",
            ))
        })?;
        // On disk the stream carries the language: `vo_stream.english.pws`.
        let file = index.file.replace(".pws", ".english.pws");
        Ok(Self {
            path: install.data.join("Audios").join(file),
            index,
            sets,
        })
    }

    /// The voice set keyed by `hash` (`name_hash("vo_jen")`).
    pub fn set(&self, hash: u32) -> Option<&CueTable> {
        self.sets.iter().find(|t| t.hash == hash)
    }

    /// Voices of an index and sets already read, their streams in the
    /// file at `path`.
    pub fn new(path: PathBuf, index: StreamIndex, sets: Vec<CueTable>) -> Self {
        Self { path, index, sets }
    }

    /// Reads and decodes voice stream `i`.
    pub fn decode(&self, i: usize) -> Result<SoundBuffer, AssetError> {
        decode_stream(&self.path, &self.index, i)
    }

    /// What a start of cue `cue` plays, from any of the sets
    /// ([`start_cue`]).
    pub fn start(
        &self,
        cue: u32,
        memory: &mut HashMap<(u32, u32), VariantMemory>,
        draw: f32,
    ) -> Option<CueStart> {
        start_cue(&self.sets, cue, memory, draw)
    }

    /// How long `start` lasts, seconds: to the end of its last sound.
    /// `None` when none of its sounds is a voice stream.
    pub fn seconds(&self, start: &CueStart) -> Option<f32> {
        start
            .parts
            .iter()
            .filter(|p| p.bank.is_none_or(|b| b == self.index.hash))
            .filter_map(|p| Some(p.start + self.index.streams.get(p.sound as usize)?.seconds()))
            .reduce(f32::max)
    }

    /// Reads and decodes `start`'s sounds, layered if there are several.
    /// Those in another bank than the voice stream are left out.
    pub fn decode_start(&self, start: &CueStart) -> Result<SoundBuffer, AssetError> {
        let mut sounds = Vec::new();
        for p in &start.parts {
            if p.bank.is_none_or(|b| b == self.index.hash) {
                sounds.push((self.decode(p.sound as usize)?, p.start, p.level));
            }
        }
        layered(sounds).ok_or_else(|| AssetError::Io {
            path: self.path.clone(),
            source: std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "none of the cue's sounds is a voice stream",
            ),
        })
    }
}

/// The sounds one start of a voice cue plays (each with its start and
/// level) as one: a lone one as it is.
fn layered(mut sounds: Vec<(SoundBuffer, f32, f32)>) -> Option<SoundBuffer> {
    if let [(_, start, level)] = sounds[..]
        && start <= 0.0
        && level == 1.0
    {
        return sounds.pop().map(|s| s.0);
    }
    let hash = sounds.first()?.0.hash;
    let layers: Vec<_> = sounds.iter().map(|(s, at, by)| (s, *at, *by)).collect();
    mix_layers(hash, &layers)
}

/// The resident voice set a scripted line's speaker has, by its name's
/// first word: `vo_ewan` for `Ewan-None-Freeplay-Support-73`. Inferred
/// from the sets' names in the scripts' start-up requests (`vo_Ewan`,
/// `vo_Misha`, `vo_Fiona`) beside the lines' names; for the log only.
pub fn speakers_set(cue: &str) -> String {
    let speaker = cue.split(['-', '.']).next().unwrap_or(cue);
    format!("vo_{}", speaker.to_ascii_lowercase())
}

/// Every place `English.wad` names cue `cue`, for the log of a line that
/// was not found: one entry a place ([`cue_places`]), and how many blocks
/// were read. Reads the whole archive: call it on a thread.
pub fn find_voice_cue(install: &Install, cue: u32) -> Result<(Vec<String>, usize), AssetError> {
    let wad = install.data.join("English.wad");
    let file = File::open(&wad).map_err(|source| AssetError::Io { path: wad, source })?;
    let mut source = AssetSource::new(std::io::BufReader::new(file))?;
    let paths: Vec<String> = source
        .archive()
        .index()
        .blocks()
        .iter()
        .map(|b| b.path.clone())
        .collect();
    let (mut places, mut read) = (Vec::new(), 0);
    for (b, path) in paths.iter().enumerate() {
        // One block that does not read must not hide the others.
        let Ok(decoded) = source.block(b) else {
            places.push(format!("{path}: not read"));
            continue;
        };
        let Ok(contents) = BlockContents::parse(&decoded) else {
            places.push(format!("{path}: not read"));
            continue;
        };
        read += 1;
        let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
        for (e, data) in contents.iter() {
            places.extend(
                cue_places(e.type_hash, data, cue)
                    .map(|p| format!("{file}, asset {:08x}: {p}", e.name_hash)),
            );
        }
    }
    Ok((places, read))
}

/// How an asset of type `type_hash` names cue `cue`: the word offsets its
/// hash stands at (the first few), the six words after the first (a plain
/// cue's entry, to read by eye if ours is not made of it) and, for a cue table, what our reader
/// makes of it ([`cue_listing`]). `None` when it does not hold the hash.
fn cue_places(type_hash: u32, data: &[u8], cue: u32) -> Option<String> {
    let at: Vec<String> = data
        .chunks_exact(4)
        .enumerate()
        .filter(|(_, w)| **w == cue.to_le_bytes())
        .map(|(i, _)| format!("{:#x}", i * 4))
        .take(LISTED_RECORDS)
        .collect();
    if at.is_empty() {
        return None;
    }
    let after: Vec<String> = data
        .chunks_exact(4)
        .skip_while(|w| **w != cue.to_le_bytes())
        .skip(1)
        .take(6)
        .map(|w| format!("{:08x}", u32::from_le_bytes([w[0], w[1], w[2], w[3]])))
        .collect();
    let kind = match type_hash {
        CUE_TABLE_TYPE => match CueTable::parse(data) {
            Ok(t) => {
                let listing = cue_listing(std::slice::from_ref(&t), cue);
                format!("cue table {:08x}, {listing}", t.hash)
            }
            Err(e) => format!("cue table that does not read ({e})"),
        },
        SOUND_BANK_TYPE => "sound bank".to_owned(),
        // `SoundDb` (docs/fidelity/audio-system.md, Banks).
        0xe527_3c14 => "sound database".to_owned(),
        t => format!("asset type {t:08x}"),
    };
    Some(format!(
        "{kind}, at {}, then {}",
        at.join(", "),
        after.join(" ")
    ))
}

/// A voice bank the scripts load for a while (`Sound.LoadTempBank`, by
/// `MrxSoundBanks`): an HQ's briefings (`vo_job_pmc`, `vo_job_heros`), a
/// contract's lines (`vo_oilCon001`). Its `English.wad` block holds the
/// cue table naming its lines and the sounds themselves, decoded in the
/// block (not streamed like the resident sets' `vo_stream`).
///
/// From samples: `vo_job_pmc` holds a cue table (hash `c0c53e15`), its
/// sound bank and a cue index; the table's lines name the bank by the
/// table's hash and a sound by its place in the bank
/// (`Fiona-Briefing-Contract-Oil020-01` is sound 4). The blocks are named
/// `<bank>.<language>_P000_Q3`, the bank name as the scripts give it with
/// the language added (`MrxSoundBanks._GetLocalizedName`).
#[derive(Debug)]
pub struct VoiceBank {
    pub name: String,
    /// Its sound bank's own hash, if it has one.
    pub hash: Option<u32>,
    pub sets: Vec<CueTable>,
    pub sounds: Vec<SoundBuffer>,
}

impl VoiceBank {
    /// Reads bank `name` (`vo_job_pmc.english`, any case) from the
    /// install's `English.wad`.
    pub fn load(install: &Install, name: &str) -> Result<Self, AssetError> {
        let wad = install.data.join("English.wad");
        let io = |source| AssetError::Io {
            path: wad.clone(),
            source,
        };
        let file = File::open(&wad).map_err(io)?;
        let mut source = AssetSource::new(std::io::BufReader::new(file))?;
        let block = source
            .archive()
            .index()
            .blocks()
            .iter()
            .position(|b| bank_block_is(&b.path, name))
            .ok_or_else(|| {
                io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("no voice bank {name}"),
                ))
            })?;
        let decoded = source.block(block)?;
        let (mut hash, mut sets, mut sounds) = (None, Vec::new(), Vec::new());
        for (e, data) in BlockContents::parse(&decoded)?.iter() {
            match e.type_hash {
                CUE_TABLE_TYPE => {
                    if let Ok(t) = CueTable::parse(data) {
                        sets.push(t);
                    }
                }
                SOUND_BANK_TYPE => {
                    if let Ok(b) = SoundBank::parse(data) {
                        hash = Some(b.hash);
                        sounds = b.sounds.iter().map(buffer).collect();
                    }
                }
                _ => {}
            }
        }
        Ok(Self {
            name: name.to_ascii_lowercase(),
            hash,
            sets,
            sounds,
        })
    }

    /// The sounds cue `cue` may play (one, or a group's variants), with
    /// the line's volume, falloff distances and whether it is heard from
    /// where it is said.
    pub fn line(&self, cue: u32) -> Option<(Vec<&SoundBuffer>, f32, f32, f32, bool)> {
        self.sets.iter().find_map(|t| {
            let (volume, near, far, positional) = t
                .lines
                .iter()
                .find(|l| l.cue == cue)
                .map(|l| (l.volume, l.min_distance, l.max_distance, l.is_positional()))
                .or_else(|| {
                    t.groups
                        .iter()
                        .find(|g| g.cue == cue)
                        .map(|g| (g.volume, g.min_distance, g.max_distance, g.is_positional()))
                })?;
            let sounds: Vec<&SoundBuffer> = t
                .streams(cue)?
                .into_iter()
                .filter_map(|i| self.sounds.get(i as usize))
                .collect();
            (!sounds.is_empty()).then_some((sounds, volume, near, far, positional))
        })
    }

    /// The take line `cue` plays for a draw of 0 to 1 ([`start_cue`]):
    /// its sound (a mixed cue's layered) and how it is played. `memory`
    /// is kept per (voice set, cue) between starts as the 360's sound
    /// engine keeps one word a cue. Sounds in another bank are left out.
    pub fn take(
        &self,
        cue: u32,
        memory: &mut HashMap<(u32, u32), VariantMemory>,
        draw: f32,
    ) -> Option<(SoundBuffer, CueStart)> {
        let start = start_cue(&self.sets, cue, memory, draw)?;
        // The bank's own sounds go by its sound bank's hash; from samples
        // (`vo_job_pmc`) that is its cue table's hash too.
        let ours = |b: u32| self.hash == Some(b) || self.sets.iter().any(|t| t.hash == b);
        let sounds = start
            .parts
            .iter()
            .filter(|p| p.bank.is_none_or(ours))
            .filter_map(|p| {
                let s = self.sounds.get(p.sound as usize)?;
                Some((s.clone(), p.start, p.level))
            })
            .collect();
        Some((layered(sounds)?, start))
    }

    /// What a start of cue `cue` plays if its records' bank words name the
    /// voice stream (`stream`, its index's hash) and not a bank of this
    /// block: from samples, the resident sets' lines are so, and a start-up
    /// bank (`vo_ewan`) may hold a table with no sounds of its own.
    pub fn streamed(
        &self,
        cue: u32,
        stream: u32,
        memory: &mut HashMap<(u32, u32), VariantMemory>,
        draw: f32,
    ) -> Option<CueStart> {
        let named = |p: &m2_assets::voice::Part| {
            p.bank.or_else(|| {
                let records = self.sets.iter().flat_map(|t| &t.records);
                records
                    .filter(|r| r.cue == cue)
                    .flat_map(|r| &r.variants)
                    .find(|v| v.1 == p.sound)
                    .map(|v| v.0)
            })
        };
        start_cue(&self.sets, cue, memory, draw)
            .filter(|s| s.parts.iter().any(|p| named(p) == Some(stream)))
    }
}

/// Whether archive block `path` (`blocks\English\vo_job_pmc.english_P000_Q3.block`)
/// holds voice bank `name` (`vo_job_pmc.english`).
fn bank_block_is(path: &str, name: &str) -> bool {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    let file = file.to_ascii_lowercase();
    let name = name.to_ascii_lowercase();
    file.strip_prefix(&name)
        .is_some_and(|rest| rest.starts_with("_p") && rest.ends_with(".block"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A shot's cue the list mixes, whose name one record also has: the
    // log says both.
    // Made-up records under the shotgun's cue name; the game's own are
    // not known.
    #[test]
    fn a_cues_listing_names_the_mix_a_record_of_its_name_stands_for() {
        use m2_assets::voice::{MixedCue, Record, StartDraw, Track, TrackLoop, Variation};
        let key = name_hash("wpn_shotgun_fire");
        let record = |cue: u32, volume: f32| Record {
            cue,
            volume,
            min_distance: 10.0,
            max_distance: 1000.0,
            start: StartDraw::FLAT,
            positional: true,
            exponent: 1.0,
            envelope: None,
            wait: (0.0, 0.0),
            loops: false,
            variants: vec![(1, 0, 1.0)],
            variation: Variation::Single,
        };
        let track = |record: u32, level: f32| Track {
            table: 0xabcd,
            record,
            start: 0.0,
            weight: 1.0,
            level,
            looping: TrackLoop::ONCE,
        };
        let table = CueTable {
            hash: 0xabcd,
            lines: Vec::new(),
            groups: Vec::new(),
            records: vec![record(key, 0.25), record(0, 1.0)],
            cues: Vec::new(),
            mixes: vec![MixedCue {
                cue: key,
                seconds: 1.5,
                tracks: vec![track(0, 1.0), track(1, 0.5)],
                curves: vec![Vec::new(), Vec::new()],
            }],
        };
        assert_eq!(table.record_of(key).map(|r| r.volume), Some(0.25));
        assert_eq!(
            cue_listing(std::slice::from_ref(&table), key),
            "cue list: mixed in 0000abcd (1.50 s: 0000abcd#0 at 0.00 s x1.00, \
             0000abcd#1 at 0.00 s x0.50); records named so: 0000abcd#0 level 0.25, 1 variants"
        );
        assert_eq!(
            cue_listing(&[table], 7),
            "cue list: none; records named so: none"
        );
    }

    /// Made-up cue data: bank 1 holds a second of full scale to each of
    /// `levels`' records (level, cue name, whether it loops).
    fn cue_table(
        records: &[(f32, u32, bool)],
        cue: u32,
        seconds: f32,
        tracks: &[u32],
    ) -> (CueTable, impl Fn(&[u32]) -> SoundLibrary) {
        use m2_assets::voice::{MixedCue, Record, StartDraw, Track, TrackLoop, Variation};
        let n = records.len();
        let table = CueTable {
            hash: 0xabcd,
            lines: Vec::new(),
            groups: Vec::new(),
            records: records
                .iter()
                .enumerate()
                .map(|(i, &(volume, cue, loops))| Record {
                    cue,
                    volume,
                    min_distance: 30.0,
                    max_distance: 90.0 + i as f32,
                    start: StartDraw::FLAT,
                    positional: true,
                    exponent: 1.0,
                    envelope: None,
                    wait: (0.0, 0.0),
                    loops,
                    variants: vec![(1, i as u32, 1.0)],
                    variation: Variation::Random,
                })
                .collect(),
            cues: Vec::new(),
            mixes: vec![MixedCue {
                cue,
                seconds,
                tracks: tracks
                    .iter()
                    .map(|&record| Track {
                        table: 0xabcd,
                        record,
                        start: 0.0,
                        weight: 1.0,
                        level: 1.0,
                        looping: TrackLoop::ONCE,
                    })
                    .collect(),
                curves: vec![Vec::new(); tracks.len()],
            }],
        };
        let sounds: Vec<SoundBuffer> = (0..n)
            .map(|i| SoundBuffer {
                hash: i as u32,
                channels: 1,
                rate: 100,
                samples: vec![i16::MAX; 100].into(),
            })
            .collect();
        let banks = move |hashes: &[u32]| {
            assert_eq!(hashes, [1]);
            SoundLibrary {
                banks: vec![("bank".to_owned(), 1, sounds.clone())],
            }
        };
        (table, banks)
    }

    /// The shotgun's shape in the log of 2026-12-24: nine tracks, one of
    /// them a quiet record (0.10) of the cue's own name. All nine are
    /// heard, each at its level; the quiet one alone was.
    #[test]
    fn a_mixed_shot_is_all_its_tracks_not_the_record_of_its_name() {
        let key = name_hash("wpn_shotgun_fire");
        let mut records = [(0.08, 0, false); 10];
        records[1] = (0.10, key, false);
        let (table, banks) = cue_table(&records, key, 1.0, &[3, 2, 4, 5, 6, 1, 8, 9, 7]);
        let found = KeySounds::of_cue(&[table], key, banks).expect("the cue");
        let (gain, _) = found.started(0.5, 0.5);
        let sample = f32::from(found.sounds[0].0.samples[0]) / 32767.0;
        assert!((gain * sample - 0.74).abs() < 1e-3, "{gain} x {sample}");
        assert_eq!(found.falloff.map(|f| f.far), Some(99.0));
        assert!(found.layers.is_none() && !found.plays_on());
        assert_eq!(found.looped, Some(false));
        assert!(
            found.how.contains("0000abcd#1 0.10 x 1.00"),
            "{}",
            found.how
        );
    }

    /// The RPD's shape: the record of the cue's name is none of its tracks,
    /// so it is not heard at all. A cue no list has still plays by it.
    #[test]
    fn a_record_of_a_listed_cues_name_is_not_what_it_plays() {
        let (key, unlisted) = (name_hash("listed"), name_hash("unlisted"));
        let records = [(0.67, key, false), (0.2, 0, false), (0.3, unlisted, false)];
        let (table, banks) = cue_table(&records, key, 1.0, &[1]);
        let tables = [table];
        let found = KeySounds::of_cue(&tables, key, &banks).expect("the cue");
        let sample = f32::from(found.sounds[0].0.samples[0]) / 32767.0;
        assert!((found.volume * sample - 0.2).abs() < 1e-3);
        let found = KeySounds::of_cue(&tables, unlisted, &banks).expect("the record");
        assert_eq!(found.volume, 0.3);
    }

    /// A fire's shape: an endless mix of looping records plays on, a voice
    /// a track at its own level; a track that doesn't loop is among them.
    #[test]
    fn an_endless_mix_plays_on_track_by_track() {
        let key = name_hash("fire");
        let records = [(0.79, key, true), (0.3, 0, true), (0.5, 0, false)];
        let (table, banks) = cue_table(&records, key, -1.0, &[0, 1, 2]);
        let found = KeySounds::of_cue(&[table], key, banks).expect("the cue");
        assert!(found.plays_on());
        let layers = found.layers.expect("its tracks");
        let of: Vec<_> = layers
            .iter()
            .map(|l| (l.sounds.volume, l.sounds.plays_on()))
            .collect();
        assert_eq!(of, [(0.79, true), (0.3, true), (0.5, false)]);
    }

    /// A cue of several tracks loops as its cue list entry says, whether
    /// its tracks' records loop or not.
    #[test]
    fn a_mixed_cues_seconds_say_whether_it_loops() {
        let key = name_hash("siren");
        for (seconds, record_loops) in [(-1.0, true), (-1.0, false), (2.0, false)] {
            let records = [(0.5, 0, record_loops); 2];
            let (table, banks) = cue_table(&records, key, seconds, &[0, 1]);
            let found = KeySounds::of_cue(&[table], key, banks).expect("the cue");
            assert_eq!(found.looped, Some(seconds < 0.0));
        }
    }

    // A bank named after a cue the list also mixes: the log says both.
    #[test]
    fn a_banks_sounds_are_logged_with_the_cues_listing() {
        use m2_assets::voice::MixedCue;
        let key = name_hash("wpn_shotgun_fire");
        let table = CueTable {
            hash: 0xabcd,
            lines: Vec::new(),
            groups: Vec::new(),
            records: Vec::new(),
            cues: Vec::new(),
            mixes: vec![MixedCue {
                cue: key,
                seconds: 1.5,
                tracks: Vec::new(),
                curves: Vec::new(),
            }],
        };
        let sound = SoundBuffer {
            hash: 0x12,
            channels: 1,
            rate: 10,
            samples: vec![1; 5].into(),
        };
        let found = KeySounds::alike(&[sound], "the bank named so".to_owned(), &[table], key)
            .expect("a sound");
        assert_eq!(
            found.how,
            "the bank named so: 1 sounds (00000012 0.50 s), each alike; \
             cue list: mixed in 0000abcd (1.50 s: ); records named so: none"
        );
    }

    #[test]
    fn voice_banks_are_found_by_their_block_name() {
        let path = "blocks\\English\\vo_job_pmc.english_P000_Q3.block";
        assert!(bank_block_is(path, "vo_job_pmc.english"));
        assert!(bank_block_is(path, "VO_Job_PMC.English"));
        assert!(!bank_block_is(path, "vo_job_pm.english"));
        assert!(!bank_block_is(path, "vo_job_pmc"));
        assert!(bank_block_is(
            "blocks\\English\\vo_oilcon001.english_P000_Q3.block",
            "vo_oilCon001.english"
        ));
    }

    /// A HMMWV's idle track as the data has it, and a pitched track.
    fn engine_cue() -> EngineCue {
        use m2_assets::voice::{CURVE_PITCH, CURVE_VOLUME, Curve};
        let sound = SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 44100,
            samples: vec![0; 8].into(),
        };
        let track = EngineTrack {
            sound,
            takes: Vec::new(),
            start: 0.0,
            loops: true,
            draw: m2_assets::voice::StartDraw::FLAT,
            volume: 1.0,
            falloff: None,
            curves: Vec::new(),
        };
        EngineCue {
            tracks: vec![
                EngineTrack {
                    volume: 1.0,
                    falloff: None,
                    curves: vec![Curve {
                        kind: CURVE_VOLUME,
                        param: PARAM_SPEED,
                        points: vec![(0.0, 0.6), (0.2, 0.0), (1.0, 0.0)],
                    }],
                    ..track.clone()
                },
                EngineTrack {
                    volume: 0.5,
                    falloff: None,
                    curves: vec![
                        Curve {
                            kind: CURVE_PITCH,
                            param: PARAM_SPEED,
                            points: vec![(0.0, 0.0), (1.0, 12.0)],
                        },
                        Curve {
                            kind: CURVE_PITCH,
                            param: PARAM_LOAD,
                            points: vec![(0.0, -12.0), (1.0, 0.0)],
                        },
                    ],
                    ..track
                },
            ],
        }
    }

    #[test]
    fn an_engine_cues_curves_set_each_tracks_gain_and_pitch() {
        let c = engine_cue();
        let idle = c.mix(&[(PARAM_SPEED, 0.0), (PARAM_LOAD, 1.0)]);
        assert_eq!(idle, vec![(0.6, 1.0), (0.5, 1.0)]);
        let top = c.mix(&[(PARAM_SPEED, 1.0), (PARAM_LOAD, 1.0)]);
        assert_eq!(top, vec![(0.0, 1.0), (0.5, 2.0)]);
        // Semitones add: speed up an octave, load down one.
        let coasting = c.mix(&[(PARAM_SPEED, 1.0), (PARAM_LOAD, 0.0)]);
        assert_eq!(coasting[1], (0.5, 1.0));
    }

    #[test]
    fn an_engine_cue_reaches_as_far_as_its_farthest_track() {
        let mut c = engine_cue();
        c.tracks[0].falloff = Falloff::of_record(35.0, 75.0, 1.0);
        c.tracks[1].falloff = Falloff::of_record(10.0, 80.0, 1.0);
        assert_eq!(c.reach(), 80.0);
    }

    /// The Austin semi's middle track as its cue (`c28d6b28`) has it: a
    /// load curve falling 0.90 to 0.36 times a speed curve, at its
    /// record's level of 0.5 (shapes from samples, rule from 0x82841308).
    #[test]
    fn a_tracks_volume_curves_multiply_and_the_product_is_held_to_1() {
        use m2_assets::voice::{CURVE_VOLUME, Curve};
        let mut c = engine_cue();
        c.tracks[1].volume = 0.5;
        c.tracks[1].curves = vec![
            Curve {
                kind: CURVE_VOLUME,
                param: PARAM_LOAD,
                points: vec![(0.0, 0.9005), (1.0, 0.3559)],
            },
            Curve {
                kind: CURVE_VOLUME,
                param: PARAM_SPEED,
                points: vec![(0.0, 0.0), (0.0194, 0.5818), (0.0831, 0.7644)],
            },
        ];
        let flat_out = c.mix(&[(PARAM_SPEED, 0.0831), (PARAM_LOAD, 1.0)])[1].0;
        assert!((flat_out - 0.5 * 0.3559 * 0.7644).abs() < 1e-5);
        let coasting = c.mix(&[(PARAM_SPEED, 0.0831), (PARAM_LOAD, 0.0)])[1].0;
        assert!((coasting - 0.5 * 0.9005 * 0.7644).abs() < 1e-5);
        // A record level above 1 is held to 1 (0x82838558).
        c.tracks[1].volume = 3.0;
        assert_eq!(c.mix(&[(PARAM_SPEED, 0.5), (PARAM_LOAD, 0.0)])[1].0, 1.0);
    }

    #[test]
    fn a_curve_of_a_parameter_not_given_is_passed_over() {
        assert_eq!(engine_cue().mix(&[])[0], (1.0, 1.0));
    }

    fn tone(rate: u32, frames: usize) -> SoundBuffer {
        SoundBuffer {
            hash: 1,
            channels: 1,
            rate,
            samples: (0..frames).map(|_| 16384i16).collect(),
        }
    }

    /// A pass of a track that loops for ever is as long as its loop, with
    /// the sound where its record starts; a track that loops otherwise, or
    /// whose record loops itself, has none.
    #[test]
    fn a_tracks_pass_is_as_long_as_its_loop() {
        use m2_assets::voice::TrackLoop;
        let layer = |start, passes, from, end| Layer {
            start,
            sounds: KeySounds::default(),
            looping: TrackLoop {
                passes,
                start: from,
                end,
            },
        };
        let sound = tone(1000, 100);
        let on = |s: &SoundBuffer| s.samples.iter().filter(|&&s| s != 0).count();
        let (pass, from) = layer(0.3, 0xff, 0.1, 0.9).pass(&sound, 1.0).unwrap();
        assert_eq!((pass.frames(), on(&pass), from), (800, 100, 0.1));
        assert_eq!((pass.samples[199], pass.samples[200]), (0, 16384));
        // A sound twice as fast, and one cut at the pass's end.
        let (pass, _) = layer(0.3, 0xff, 0.1, 0.9).pass(&sound, 2.0).unwrap();
        assert_eq!((pass.seconds(), on(&pass)), (0.8, 100));
        let (pass, _) = layer(0.3, 0xff, 0.1, 0.35).pass(&sound, 1.0).unwrap();
        assert_eq!((pass.frames(), on(&pass)), (250, 50));
        assert!(layer(0.3, 3, 0.1, 0.9).pass(&sound, 1.0).is_none());
        assert!(layer(0.0, 0, -1.0, -1.0).pass(&sound, 1.0).is_none());
        let mut looping = layer(0.3, 0xff, 0.1, 0.9);
        looping.sounds.layers = Some(Arc::default());
        assert!(looping.pass(&sound, 1.0).is_none());
    }

    #[test]
    fn a_key_picks_its_sounds_by_weight() {
        let sound = |hash| SoundBuffer {
            hash,
            ..tone(22050, 10)
        };
        let key = KeySounds {
            sounds: vec![(sound(1), 0.25), (sound(2), 0.75)],
            volume: 1.0,
            start: None,
            falloff: None,
            how: String::new(),
            looped: None,
            variants: None,
            tracks: None,
            layers: None,
        };
        assert_eq!(key.pick(0.0).map(|s| s.hash), Some(1));
        assert_eq!(key.pick(0.2).map(|s| s.hash), Some(1));
        assert_eq!(key.pick(0.3).map(|s| s.hash), Some(2));
        assert_eq!(key.pick(1.0).map(|s| s.hash), Some(2));
        // No weights: each alike.
        let alike = KeySounds {
            sounds: vec![(sound(1), 0.0), (sound(2), 0.0)],
            ..key
        };
        assert_eq!(alike.pick(0.1).map(|s| s.hash), Some(1));
        assert_eq!(alike.pick(0.9).map(|s| s.hash), Some(2));
        assert!(KeySounds::default().pick(0.5).is_none());
    }

    #[test]
    fn a_step_on_dry_ground_is_mixed_without_its_wet_tracks() {
        use m2_assets::voice::{CURVE_VOLUME, Curve};
        let flat = |level: i16| SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 22050,
            samples: vec![level; 8].into(),
        };
        let track = |level, points: &[(f32, f32)]| MixTrack {
            sounds: vec![flat(level)],
            start: 0.0,
            gain: 1.0,
            curves: vec![Curve {
                kind: CURVE_VOLUME,
                param: PARAM_WATER,
                points: points.to_vec(),
            }],
        };
        // A dry track fading out with the water and a wet one fading in.
        let tracks = vec![
            track(100, &[(0.0, 1.0), (0.5, 0.0), (1.0, 0.0)]),
            track(1000, &[(0.0, 0.0), (0.5, 1.0), (1.0, 1.0)]),
        ];
        let dry = mix_layers(7, &take_of(&tracks, 0, 0.0)).unwrap();
        assert_eq!(dry.samples[0], 100);
        let key = KeySounds {
            sounds: vec![(dry, 1.0)],
            volume: 1.0,
            tracks: Some(Arc::new(tracks)),
            ..Default::default()
        };
        assert!(key.wet(0.0, 0.5).is_none(), "dry: the mix it has");
        assert_eq!(key.wet(0.25, 0.5).unwrap().samples[0], 550);
        assert_eq!(key.wet(1.0, 1.0).unwrap().samples[0], 1000);
        // A cue the water doesn't move.
        assert!(
            KeySounds {
                tracks: None,
                ..key
            }
            .wet(1.0, 0.5)
            .is_none()
        );
    }

    #[test]
    fn a_script_banks_group_line_takes_its_sounds_in_its_records_order() {
        use m2_assets::voice::{Group, Variation};
        let sound = |hash| SoundBuffer {
            hash,
            ..tone(22050, 10)
        };
        let table = CueTable {
            hash: 7,
            lines: Vec::new(),
            groups: vec![Group {
                cue: 9,
                category: 0,
                volume: 1.0,
                min_distance: 10.0,
                max_distance: 50.0,
                streams: vec![(0, 0.5), (1, 0.5)],
                variation: Variation::InOrder,
            }],
            records: Vec::new(),
            cues: Vec::new(),
            mixes: Vec::new(),
        };
        let bank = VoiceBank {
            name: "vo_test".into(),
            hash: None,
            sets: vec![table],
            sounds: vec![sound(100), sound(200)],
        };
        let mut memory = std::collections::HashMap::new();
        let said: Vec<u32> = (0..3)
            .map(|_| bank.take(9, &mut memory, 0.0).map_or(0, |t| t.0.hash))
            .collect();
        assert_eq!(said, [100, 200, 100]);
        assert!(bank.take(8, &mut memory, 0.0).is_none());
    }

    // Made-up table: a line only the cue list names, over the bank's
    // second sound, and one in a bank that is not there.
    #[test]
    fn a_script_banks_line_only_its_cue_list_names_is_taken() {
        use m2_assets::voice::{NamedBy, PlainCue, Record, StartDraw, Variation};
        let record = |bank| Record {
            cue: 0,
            volume: 0.5,
            min_distance: 10.0,
            max_distance: 50.0,
            start: StartDraw::FLAT,
            positional: false,
            exponent: 1.0,
            envelope: None,
            wait: (0.0, 0.0),
            loops: false,
            variants: vec![(bank, 1, 1.0)],
            variation: Variation::Single,
        };
        let plain = |cue, record| PlainCue {
            cue,
            record,
            a: 0.5,
            seconds: 1.0,
        };
        let sound = |hash| SoundBuffer {
            hash,
            ..tone(22050, 10)
        };
        let bank = VoiceBank {
            name: "vo_test".into(),
            hash: None,
            sets: vec![CueTable {
                hash: 7,
                lines: Vec::new(),
                groups: Vec::new(),
                records: vec![record(7), record(8)],
                cues: vec![plain(9, 0), plain(10, 1)],
                mixes: Vec::new(),
            }],
            sounds: vec![sound(100), sound(200)],
        };
        let mut memory = HashMap::new();
        let (sound, start) = bank.take(9, &mut memory, 0.0).unwrap();
        assert_eq!((sound.hash, start.volume), (200, 0.5));
        assert_eq!(start.named_by, NamedBy::CueList);
        assert!(bank.take(10, &mut memory, 0.0).is_none());
        // Its record names bank 8: the block's own sound bank, or the
        // voice stream.
        assert!(bank.streamed(9, 8, &mut memory, 0.0).is_none());
        assert!(bank.streamed(10, 8, &mut memory, 0.0).is_some());
        let bank = VoiceBank {
            hash: Some(8),
            ..bank
        };
        assert_eq!(bank.take(10, &mut memory, 0.0).unwrap().0.hash, 200);
    }

    #[test]
    fn a_lost_lines_places_and_its_speakers_set_are_named() {
        let cue = name_hash("Ewan-None-Freeplay-Support-73");
        assert_eq!(speakers_set("Ewan-None-Freeplay-Support-73"), "vo_ewan");
        assert_eq!(speakers_set("Fiona.PMC.Greeting06"), "vo_fiona");
        let data: Vec<u8> = [1, cue, 2, cue, 3]
            .iter()
            .flat_map(|w: &u32| w.to_le_bytes())
            .collect();
        assert_eq!(
            cue_places(0xe527_3c14, &data, cue),
            Some(format!(
                "sound database, at 0x4, 0xc, then 00000002 {cue:08x} 00000003"
            ))
        );
        // A table our reader cannot take is said so, not passed over.
        let found = cue_places(CUE_TABLE_TYPE, &data, cue).unwrap();
        assert!(found.starts_with("cue table that does not read"), "{found}");
        assert_eq!(cue_places(CUE_TABLE_TYPE, &data, cue ^ 1), None);
    }

    #[test]
    fn a_category_volume_outside_0_to_1_is_held_to_the_nearer_end() {
        // From the 360 code: `PalCategory_SetVolume` (0x8282F578) and the
        // faded set (0x82830C40) take a value below 0 as 0 and above 1 as
        // 1, then set it (clamped, not refused).
        let mut m = Mixer::new(100);
        m.set_volume(Category::Music, -0.5);
        assert_eq!(m.volume(Category::Music), 0.0);
        m.set_volume(Category::Music, 1.5);
        assert_eq!(m.volume(Category::Music), 1.0);
        m.set_volume(Category::Music, 0.25);
        assert_eq!(m.volume(Category::Music), 0.25);
        m.fade(Category::Vo, 3.0, 0.0);
        m.fade(Category::Chatter, -1.0, 0.0);
        for _ in 0..4 {
            m.mix(&mut [0.0; 64]);
        }
        assert!(m.level(Category::Vo) <= 1.0);
        assert!(m.level(Category::Chatter) >= 0.0);
    }

    #[test]
    fn a_cue_starts_its_sounds_in_the_order_its_record_names() {
        use m2_assets::voice::{Record, StartDraw, Variation};
        // A record of three variants played in order (the 360's mode 0),
        // the second's sound not there.
        let sound = |hash| SoundBuffer {
            hash,
            ..tone(22050, 10)
        };
        let record = Record {
            cue: 1,
            volume: 1.0,
            min_distance: 0.0,
            max_distance: 0.0,
            start: StartDraw::FLAT,
            positional: false,
            exponent: 1.0,
            variants: vec![(0, 0, 0.2), (0, 1, 0.3), (0, 2, 0.5)],
            variation: Variation::InOrder,
            envelope: None,
            wait: (0.0, 0.0),
            loops: false,
        };
        let key = KeySounds {
            sounds: vec![(sound(10), 0.2), (sound(30), 0.5)],
            variants: Some(Variants {
                record,
                sound: vec![Some(0), None, Some(1)],
                memory: Default::default(),
            }),
            ..KeySounds::default()
        };
        // Every copy shares the record's memory, as the 360's one word a cue.
        let copy = key.clone();
        let started: Vec<u32> = (0..4)
            .map(|k| {
                let k = if k % 2 == 0 { &key } else { &copy };
                k.start(0.0).map_or(0, |s| s.hash)
            })
            .collect();
        // The first; the second's missing sound by weight (draw 0: the
        // first); the third; round again to the first.
        assert_eq!(started, [10, 10, 30, 10]);
    }

    #[test]
    fn placed_sounds_ring_in_the_reverb_and_music_stays_dry() {
        let rate = 48_000;
        let ringing = |play: Play| {
            let mut m = Mixer::new(rate);
            m.set_reverb(Some(crate::reverb::ReverbPreset::city_light_reflections()));
            m.play(play);
            let mut out = vec![0.0; 2 * rate as usize / 5];
            m.mix(&mut out);
            // After the 10 ms sound: what rings on from 20 ms.
            out[2 * 960..].iter().map(|s| s * s).sum::<f32>()
        };
        let placed = Play::at(tone(rate, 480), Vec3::new(0.0, 0.0, 2.0));
        assert!(ringing(placed) > 1e-3);
        let music = Play::flat(tone(rate, 480)).category(Category::Music);
        assert_eq!(ringing(music), 0.0);
        let mut m = Mixer::new(rate);
        assert!(m.reverb().is_none());
        m.set_reverb(Some(crate::reverb::ReverbPreset::city_light_reflections()));
        assert_eq!(
            m.reverb().map(|p| p.name.as_str()),
            Some("CITY_KG_LIGHT_REFLECTIONS")
        );
    }

    #[test]
    fn a_sources_level_eases_up_and_drops_at_once() {
        // A rise of 0.5 closes at 10 x the gap per second: 0.25 of it in
        // 0.05 s.
        assert!((ease_source(0.5, 1.0, 0.05) - 0.75).abs() < 1e-6);
        // Never past the target.
        assert_eq!(ease_source(0.5, 1.0, 1.0), 1.0);
        // A rise under 0.1 is taken at once; so is any fall.
        assert_eq!(ease_source(0.95, 1.0, 0.01), 1.0);
        assert_eq!(ease_source(1.0, 0.2, 0.01), 0.2);
    }

    #[test]
    fn flat_sounds_play_once_at_their_gain() {
        let mut m = Mixer::new(100);
        m.master = 1.0;
        let id = m.play(Play::flat(tone(100, 100)).gain(0.5));
        let mut out = vec![0.0; 400];
        m.mix(&mut out);
        // After the gain glide: half of half scale on both sides.
        assert!((out[2 * 80] - 0.25).abs() < 1e-3, "{}", out[160]);
        assert_eq!(out[2 * 80], out[2 * 80 + 1]);
        assert_eq!(out[2 * 150], 0.0, "finished");
        assert!(!m.is_playing(id));
    }

    #[test]
    fn held_sounds_wait_silent_and_play_on_from_where_they_were() {
        let mut m = Mixer::new(100);
        m.master = 1.0;
        let world = m.play(Play::flat(tone(100, 100)));
        let music = m.play(Play::flat(tone(100, 1000)).category(Category::Music));
        let ui = m.play(Play::flat(tone(100, 100)).ui());
        let mut out = vec![0.0; 2 * 50];
        m.mix(&mut out);
        m.hold(&[Category::World, Category::Music], &[Category::World]);
        // Started while held: the world's waits, new music plays.
        let later = m.play(Play::flat(tone(100, 100)));
        let piece = m.play(Play::flat(tone(100, 100)).category(Category::Music));
        for _ in 0..4 {
            m.mix(&mut out);
        }
        // The interface's sound and the new piece played out; the rest wait.
        assert!(!m.is_playing(ui) && !m.is_playing(piece));
        assert!(m.is_playing(world) && m.is_playing(music) && m.is_playing(later));
        assert_eq!(out[2 * 49], 0.0, "held sounds are silent");
        m.release();
        m.mix(&mut out);
        // The world's sound had 50 of its 100 frames left; `later`, all.
        assert!(!m.is_playing(world) && m.is_playing(later));
        assert!(out[2 * 49] > 0.0);
    }

    #[test]
    fn a_fade_ducks_its_own_category_alone() {
        let mut m = Mixer::new(100);
        m.master = 1.0;
        m.fade(Category::World, 0.25, 1.0);
        m.play(Play::flat(tone(100, 1000)).looped());
        let mut out = vec![0.0; 2 * 50];
        // Half a second in the world is at 0.625; a second in, at 0.25.
        m.mix(&mut out);
        m.mix(&mut out);
        assert!((out[2 * 49] - 0.5 * 0.25).abs() < 1e-3, "{}", out[98]);
        let mut m = Mixer::new(100);
        m.master = 1.0;
        m.fade(Category::World, 0.25, 0.0);
        m.play(Play::flat(tone(100, 1000)).looped().ui());
        m.mix(&mut out);
        m.mix(&mut out);
        assert!((out[2 * 49] - 0.5).abs() < 1e-3, "{}", out[98]);
    }

    #[test]
    fn the_players_volume_scales_its_category_under_the_scripts_level() {
        let mut m = Mixer::new(100);
        m.master = 1.0;
        m.set_volume(Category::Music, 0.5);
        m.fade(Category::Music, 0.5, 0.0);
        m.play(
            Play::flat(tone(100, 1000))
                .looped()
                .category(Category::Music),
        );
        m.play(Play::flat(tone(100, 1000)).looped().ui());
        let mut out = vec![0.0; 2 * 50];
        m.mix(&mut out);
        m.mix(&mut out);
        // Music at 0.5 x 0.5 of its 0.5, the interface's whole.
        assert!(
            (out[2 * 49] - (0.5 * 0.25 + 0.5)).abs() < 1e-3,
            "{}",
            out[98]
        );
        assert_eq!(m.volume(Category::Music), 0.5);
        m.set_volume(Category::Vo, 3.0);
        assert_eq!(m.volume(Category::Vo), 1.0);
    }

    #[test]
    fn a_pitched_category_plays_slower() {
        // Recorded at the mixer's rate: at half pitch each source frame
        // lasts two output frames, so a 10-frame sound takes 20.
        let mut m = Mixer::new(100);
        m.pitch(Category::World, 0.5, 0.0);
        let world = m.play(Play::flat(tone(100, 10)));
        let barks = m.play(Play::flat(tone(100, 10)).category(Category::Chatter));
        let mut out = vec![0.0; 2 * 15];
        m.mix(&mut out);
        assert!(m.is_playing(world));
        assert!(!m.is_playing(barks));
        m.mix(&mut out);
        assert!(!m.is_playing(world));
    }

    #[test]
    fn loops_keep_playing_and_resample() {
        let mut m = Mixer::new(100);
        // Recorded at 50 Hz: each source frame lasts two output frames.
        let id = m.play(Play::flat(tone(50, 10)).looped());
        let mut out = vec![0.0; 200];
        m.mix(&mut out);
        m.mix(&mut out);
        assert!(m.is_playing(id));
        assert!(out.iter().all(|&s| s > 0.0));
        m.stop(id);
        assert_eq!(m.voice_count(), 0);
    }

    #[test]
    fn placed_sounds_fade_and_pan() {
        let mut m = Mixer::new(100);
        m.master = 1.0;
        m.set_listener(Vec3::ZERO, Vec3::Z);
        let right = Play::at(tone(100, 1000), Vec3::new(-10.0, 0.0, 0.0)).looped();
        let near = m.gains(&right);
        assert!(near.1 > near.0, "louder in the right ear: {near:?}");
        let far = m.gains(&Play::at(tone(100, 1000), Vec3::new(-100.0, 0.0, 0.0)));
        assert!(far.1 < near.1 * 0.2);
        let gone = m.gains(&Play::at(tone(100, 1000), Vec3::new(400.0, 0.0, 0.0)));
        assert_eq!(gone, (0.0, 0.0));
        // Facing the other way swaps the ears.
        m.set_listener(Vec3::ZERO, -Vec3::Z);
        let turned = m.gains(&right);
        assert!(turned.0 > turned.1);
    }

    // A shot's punch is its loudest tenth of a second, whatever its tail:
    // a 0.1 s burst at half scale then 0.9 s at a tenth.
    #[test]
    fn punch_is_the_loudest_tenth_of_a_second() {
        let mut samples = vec![16384_i16; 100];
        samples.extend(std::iter::repeat_n(3277_i16, 900));
        let s = SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 1000,
            samples: samples.into(),
        };
        assert!((s.punch() - 0.5).abs() < 1e-3, "{}", s.punch());
        assert!(s.loudness() < 0.2);
        let k = KeySounds {
            sounds: vec![(s, 1.0)],
            ..KeySounds::default()
        };
        assert!((k.punch() - 0.5).abs() < 1e-3);
    }

    #[test]
    fn a_movies_sound_plays_under_the_scripts_master_level_at_the_dialog_volume() {
        // A cut-scene: the scripts take the master level to 0 and the
        // flow hushes the world and the music; the movie is still heard,
        // at the dialog volume (here a half) times its gain.
        let mut m = Mixer::new(100);
        m.master = 1.0;
        m.script_master.set(0.0, 0.0);
        m.fade(Category::World, 0.0, 0.0);
        m.fade(Category::Music, 0.0, 0.0);
        m.set_volume(Category::Movie, 0.5);
        m.set_volume(Category::Vo, 0.25);
        m.play(Play::flat(tone(100, 1000)).looped());
        m.play(Play::flat(tone(100, 1000)).looped().ui());
        m.play(
            Play::flat(tone(100, 1000))
                .looped()
                .category(Category::Movie)
                .gain(0.5),
        );
        let mut out = vec![0.0; 2 * 100];
        m.mix(&mut out);
        // Only the movie: half scale, at half its gain, at half volume.
        assert!((out[2 * 99] - 0.5 * 0.5 * 0.5).abs() < 1e-3, "{}", out[198]);
        assert!((MOVIE_GAIN - 4.0 / 3.0).abs() < 1e-4);
        // No script names it, so none can fade it.
        assert_eq!(Category::named("movie"), None);
    }

    #[test]
    fn the_master_level_fades_as_the_360_s_does() {
        let run = |f: &mut MasterFade, seconds: f32| {
            for _ in 0..(seconds * 100.0).round() as usize {
                f.step(0.01);
            }
        };
        let mut f = MasterFade::default();
        assert_eq!(f.level(), 1.0);
        // No time: at once.
        f.set(0.5, 0.0);
        assert_eq!(f.level(), 0.5);
        // Down to 0 over 2 s, in a straight line, then idle.
        f.set(0.0, 2.0);
        run(&mut f, 1.0);
        assert!((f.level() - 0.25).abs() < 0.01, "{f:?}");
        run(&mut f, 1.5);
        assert_eq!((f.level(), f.state), (0.0, FadeState::Idle));
        // Up to 1 over 1 s.
        f.set(1.0, 1.0);
        run(&mut f, 0.5);
        assert!((f.level() - 0.5).abs() < 0.02, "{f:?}");
        // Rising, asked lower: it falls from where the rise began (0),
        // which is already under where it is going: it lands on 0 and
        // stops there.
        f.set(0.2, 1.0);
        f.step(0.01);
        assert_eq!((f.level(), f.state), (0.0, FadeState::Idle));
        // Falling, asked higher: it rises from where it is, with the
        // fall's time (2 s) and the clock set to the new time (1 s), so
        // it starts half way along and is there a second later.
        let mut f = MasterFade::default();
        f.set(0.0, 2.0);
        run(&mut f, 1.0);
        let was = f.level();
        assert!((was - 0.5).abs() < 0.02, "{f:?}");
        f.set(0.8, 1.0);
        f.step(0.01);
        assert!(
            (f.level() - (was + (0.8 - was) * 0.5)).abs() < 0.01,
            "{f:?}"
        );
        run(&mut f, 1.1);
        // It stops on the step that reaches the end, a hair past it.
        assert_eq!(f.state, FadeState::Idle);
        assert!((f.level() - 0.8).abs() < 0.01, "{f:?}");
        // Rising, asked higher: only the end moves.
        let mut f = MasterFade::default();
        f.set(0.0, 0.0);
        f.set(0.5, 1.0);
        run(&mut f, 0.5);
        f.set(1.0, 9.0);
        run(&mut f, 0.6);
        assert_eq!((f.level(), f.state), (1.0, FadeState::Idle));
    }

    #[test]
    fn falloff_is_full_near_and_zero_far() {
        let f = Falloff::default();
        assert_eq!(f.gain(1.0), 1.0);
        assert!((f.gain(8.0) - 0.5).abs() < 1e-6);
        assert_eq!(f.gain(f.far), 0.0);
    }

    #[test]
    fn a_records_distances_set_how_far_it_carries() {
        // A gun shot's record: full to 10 m, gone at 1000 m.
        let f = Falloff::of_record(10.0, 1000.0, 1.0).unwrap();
        assert_eq!((f.near, f.far), (10.0, 1000.0));
        assert_eq!(f.gain(10.0), 1.0);
        assert!(f.gain(300.0) > 0.0 && f.gain(1000.0) == 0.0);
        // Nothing given, or nonsense: none.
        assert_eq!(Falloff::of_record(0.0, 0.0, 1.0), None);
        assert_eq!(Falloff::of_record(50.0, 20.0, 1.0), None);
        assert_eq!(Falloff::of_record(10.0, 100.0, 0.0), None);
        // The near is the record's own, however close.
        assert_eq!(Falloff::of_record(0.0, 40.0, 1.0).unwrap().near, 0.0);
    }

    #[test]
    fn a_record_fades_by_its_own_power_as_the_360_has_it() {
        // 1 - ((d - near) / (far - near)) ^ power.
        let at = |power: f32, d: f32| Falloff::of_record(10.0, 110.0, power).unwrap().gain(d);
        // Full at the near and closer, none at the far and beyond.
        for power in [0.25, 1.0, 2.0] {
            assert_eq!(at(power, 0.0), 1.0);
            assert_eq!(at(power, 10.0), 1.0);
            assert_eq!(at(power, 110.0), 0.0);
            assert_eq!(at(power, 500.0), 0.0);
        }
        // Power 1 is a straight line.
        assert!((at(1.0, 35.0) - 0.75).abs() < 1e-6);
        assert!((at(1.0, 60.0) - 0.5).abs() < 1e-6);
        // A power above 1 holds its level longer; below 1 it drops at once.
        assert!((at(2.0, 60.0) - 0.75).abs() < 1e-6);
        assert!((at(0.5, 35.0) - 0.5).abs() < 1e-6);
        assert!((at(0.25, 16.25) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn too_many_voices_drop_the_quietest() {
        let mut m = Mixer::new(100);
        m.max_voices = 2;
        let quiet = m.play(Play::flat(tone(100, 100)).gain(0.1));
        let loud = m.play(Play::flat(tone(100, 100)));
        let third = m.play(Play::flat(tone(100, 100)).gain(0.1));
        // As loud as the quietest is not louder: not started.
        assert!(m.is_playing(quiet) && m.is_playing(loud));
        assert!(!m.is_playing(third));
        let louder = m.play(Play::flat(tone(100, 100)).gain(0.6));
        assert!(!m.is_playing(quiet));
        assert!(m.is_playing(loud) && m.is_playing(louder));
    }

    /// 0x82838558: a start waits its time, ramps in over its record's
    /// first float and, let go, out over its second.
    #[test]
    fn a_fire_waits_ramps_in_and_once_let_go_out() {
        let mut m = Mixer::new(1000);
        let fire = Play {
            wait: 0.2,
            ramps: (1.0, 2.0),
            ..Play::flat(tone(1000, 1000)).looped()
        };
        let id = m.play(fire.clone());
        let mut out = vec![0.0; 2 * 100];
        let mut loudest = |m: &mut Mixer, tenths: usize| {
            for _ in 0..tenths {
                m.mix(&mut out);
            }
            out.iter().fold(0.0f32, |a, s| a.max(s.abs()))
        };
        assert_eq!(loudest(&mut m, 1), 0.0, "waiting");
        let half = loudest(&mut m, 6);
        let full = loudest(&mut m, 10);
        assert!((half / full - 0.5).abs() < 0.11, "{half} of {full}");
        m.let_go(id);
        let falling = loudest(&mut m, 10);
        assert!((falling / full - 0.5).abs() < 0.11, "{falling} of {full}");
        loudest(&mut m, 11);
        assert!(!m.is_playing(id));
        // Let go before it was heard: gone at once.
        let id = m.play(fire);
        m.let_go(id);
        assert!(!m.is_playing(id));
    }

    /// A loop that loses its wave waits silent and starts again once one
    /// is free; a placed one gives its wave up out of reach, where a
    /// one-shot isn't started at all (0x82838558, 0x82837BE0).
    #[test]
    fn a_loop_without_a_wave_waits_for_one() {
        let mut m = Mixer::new(100);
        m.max_voices = 1;
        let mut looped = Play::flat(tone(100, 100)).gain(0.1);
        looped.looping = true;
        let hum = m.play(looped);
        let bang = m.play(Play::flat(tone(100, 10)));
        assert!(m.is_playing(hum) && m.is_playing(bang));
        assert!(m.voices.iter().find(|v| v.id == hum).unwrap().waiting);
        let mut out = [0.0; 40];
        m.mix(&mut out);
        assert!(!m.is_playing(bang));
        m.mix(&mut out);
        assert!(!m.voices[0].waiting);

        let mut m = Mixer::new(100);
        let far = Vec3::new(1.0e6, 0.0, 0.0);
        let gone = m.play(Play::at(tone(100, 100), far));
        assert!(!m.is_playing(gone));
        let mut looped = Play::at(tone(100, 100), Vec3::ZERO);
        looped.looping = true;
        let hum = m.play(looped);
        assert!(!m.voices[0].waiting);
        m.set_position(hum, far);
        m.mix(&mut out);
        assert!(m.is_playing(hum) && m.voices[0].waiting);
    }

    /// Many fires about the listener are held together under their
    /// ceiling; a lone one and every other sound keep their level.
    #[test]
    fn many_fires_are_held_together_and_nothing_else_is() {
        let buffer = SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 48_000,
            samples: vec![i16::MAX; 4800].into(),
        };
        let mixed = |plays: &[Play]| {
            let mut m = Mixer::new(48_000);
            for p in plays {
                m.play(p.clone());
            }
            let mut out = vec![0.0; 2 * 960];
            m.mix(&mut out);
            (m.fire_voices(), m.take_peaks().1, out)
        };
        let fire = Play::flat(buffer.clone()).gain(0.79).looped().fire(0);
        let other = Play::flat(buffer.clone()).gain(0.2);
        // A lone fire, above and below the ceiling, is as without it.
        for gain in [0.3, 1.0] {
            let one = fire.clone().gain(gain);
            let plain = Play {
                fire: None,
                ..one.clone()
            };
            assert_eq!(mixed(&[one]).2, mixed(&[plain]).2);
        }
        // Thirty fires, each from its own side: no louder together than
        // the ceiling, or the loudest of them alone.
        let fires: Vec<Play> = (0..30)
            .map(|i| {
                let a = i as f32 * 0.4;
                Play {
                    position: Some(Vec3::new(a.cos(), 0.0, a.sin()) * 3.0),
                    ..fire.clone().fire(i)
                }
            })
            .collect();
        let loudest = fires
            .iter()
            .map(|f| mixed(std::slice::from_ref(f)).1)
            .fold(0.0f32, f32::max);
        let (voices, peak, _) = mixed(&fires);
        assert_eq!(voices, 30);
        assert!(peak <= FIRE_CEILING.max(loudest) + 1e-4, "{peak} {loudest}");
        assert!(peak < 1.0, "clipped: {peak}");
        // Another sound beside them is not turned down.
        let mut with = fires.clone();
        with.push(other.clone());
        let (_, both, _) = mixed(&with);
        let (_, alone, _) = mixed(&[other]);
        assert!((both - peak - alone).abs() < 1e-3, "{both} {peak} {alone}");
    }

    /// One fire of four tracks, together over the fires' ceiling though
    /// none is alone, is as without the ceiling; two of them share it.
    #[test]
    fn a_lone_fire_of_several_tracks_keeps_its_level() {
        let buffer = SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 48_000,
            samples: vec![i16::MAX; 960].into(),
        };
        let mixed = |fires: &[Option<u64>]| {
            let mut m = Mixer::new(48_000);
            m.master = 1.0;
            for &fire in fires {
                for gain in [0.3, 0.25, 0.2, 0.15] {
                    m.play(Play {
                        fire,
                        ..Play::flat(buffer.clone()).gain(gain).looped()
                    });
                }
            }
            let mut out = vec![0.0; 2 * 960];
            m.mix(&mut out);
            (m.take_peaks().1, out)
        };
        let (lone, fire) = mixed(&[Some(7)]);
        assert!((lone - 0.9).abs() < 1e-3 && lone > FIRE_CEILING, "{lone}");
        assert_eq!(fire, mixed(&[None]).1);
        let (two, _) = mixed(&[Some(7), Some(8)]);
        assert!((two - lone).abs() < 1e-3, "{two}");
    }

    /// A plain cue's level of 0 is silent, not full.
    #[test]
    fn a_record_of_level_0_is_silent() {
        let key = name_hash("silent");
        let records = [(0.0, key, false)];
        let (table, banks) = cue_table(&records, 1, 1.0, &[]);
        let found = KeySounds::of_cue(&[table], key, banks).expect("the record");
        assert_eq!(found.started(0.5, 0.5).0, 0.0);
    }

    /// An endless mix's track the water moves has its dry ground level.
    #[test]
    fn an_endless_mixs_wet_track_is_silent_on_dry_ground() {
        use m2_assets::voice::{CURVE_VOLUME, Curve};
        let key = name_hash("fire");
        let records = [(0.8, 0, true), (0.5, 0, true)];
        let (mut table, banks) = cue_table(&records, key, -1.0, &[0, 1]);
        table.mixes[0].curves[1] = vec![Curve {
            kind: CURVE_VOLUME,
            param: PARAM_WATER,
            points: vec![(0.0, 0.0), (1.0, 1.0)],
        }];
        let found = KeySounds::of_cue(&[table], key, banks).expect("the cue");
        let layers = found.layers.expect("its tracks");
        let levels: Vec<f32> = layers.iter().map(|l| l.sounds.volume).collect();
        assert_eq!(levels, [0.8, 0.0]);
    }

    /// Fires hold half the waves at most, the loudest of them; the rest
    /// wait, and other sounds find waves free.
    #[test]
    fn fires_leave_half_the_waves_to_the_rest() {
        let mut m = Mixer::new(100);
        for i in 0..100u64 {
            m.play(
                Play::flat(tone(100, 100))
                    .gain(0.3 + 0.005 * i as f32)
                    .looped()
                    .fire(i),
            );
        }
        m.mix(&mut [0.0; 20]);
        assert_eq!(m.fire_voices(), FIRE_WAVES);
        let quietest = m.voices.iter().filter(|v| v.heard()).map(|v| v.play.gain);
        assert!(quietest.fold(1.0, f32::min) > 0.6);
        for _ in 0..WAVES - FIRE_WAVES {
            let id = m.play(Play::flat(tone(100, 100)).gain(0.05));
            assert!(m.is_heard(id));
        }
    }

    /// Fires, a shot and a blast together pass full scale: the mix is
    /// turned down to fit instead of clipping, and given back. One that
    /// fits is not touched.
    #[test]
    fn a_mix_over_full_scale_is_turned_down_not_clipped() {
        let loud = |hash| SoundBuffer {
            hash,
            channels: 1,
            rate: 48_000,
            samples: vec![i16::MAX; 960].into(),
        };
        let mut m = Mixer::new(48_000);
        for i in 0..28 {
            m.play(Play::flat(loud(1)).gain(0.79).looped().fire(i));
        }
        m.play(Play::flat(loud(2)).gain(0.8));
        // The gains glide in: over full scale by the second half.
        let mut out = vec![0.0; 2 * 960];
        m.mix(&mut out);
        let (given, mixed) = m.take_peaks();
        assert!(given <= 1.0 + 1e-6 && mixed > 1.2, "{given} {mixed}");
        // A second on, the shot long over, the fires are at their ceiling.
        for _ in 0..100 {
            m.mix(&mut out);
        }
        assert!((out[0] - FIRE_CEILING).abs() < 0.01, "{}", out[0]);
        let mut m = Mixer::new(48_000);
        m.master = 1.0;
        m.play(Play::flat(loud(3)).gain(0.9));
        m.mix(&mut out);
        let (given, mixed) = m.take_peaks();
        assert_eq!((given, m.mix_gain), (mixed, 1.0));
        assert!((out[1000] - 0.9).abs() < 1e-3, "{}", out[1000]);
    }

    #[test]
    fn the_peaks_taken_are_those_after_and_before_the_limiter() {
        let mut m = Mixer::new(100);
        m.master = 1.0;
        let loud = SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 100,
            samples: vec![i16::MAX; 100].into(),
        };
        m.play(Play::flat(loud.clone()));
        m.play(Play::flat(loud));
        let mut out = [0.0; 40];
        m.mix(&mut out);
        assert!(out.iter().all(|s| *s <= 1.0));
        let (out, mixed) = m.take_peaks();
        assert!(out <= 1.0 + 1e-6 && mixed > 1.9, "{out} {mixed}");
        assert_eq!(m.take_peaks(), (0.0, 0.0));
    }

    /// The 360's engine is started with 64 waves.
    #[test]
    fn at_most_sixty_four_sounds_play_at_once() {
        let mut m = Mixer::new(100);
        for _ in 0..200 {
            m.play(Play::flat(tone(100, 100)));
        }
        assert_eq!(m.voice_count(), 64);
    }

    /// An engine-like sound: a pulse every `1 / hz` seconds, decaying,
    /// with its level swinging by `swing` (0 steady) `revs` times over its
    /// length.
    fn engine(hash: u32, hz: f32, seconds: f32, swing: f32, revs: f32) -> SoundBuffer {
        let rate = 22_050;
        let n = (seconds * rate as f32) as usize;
        let samples = (0..n)
            .map(|i| {
                let t = i as f32 / rate as f32;
                // Each firing alike: a ring that dies away.
                let phase = (t * hz).fract();
                let pulse = (-phase * 6.0).exp() * (phase * 3.0 * TAU).sin();
                let level = 1.0 - swing * 0.5 * (1.0 - (t / seconds * revs * TAU).cos());
                (pulse * level * 12_000.0) as i16
            })
            .collect();
        SoundBuffer {
            hash,
            channels: 1,
            rate,
            samples,
        }
    }

    use std::f32::consts::TAU;

    #[test]
    fn an_engines_beat_is_its_pitch() {
        for hz in [30.0, 55.0, 120.0, 240.0] {
            let f = engine(1, hz, 3.0, 0.0, 0.0).fundamental().unwrap();
            assert!((f - hz).abs() < hz * 0.06, "{hz} Hz heard as {f}");
        }
        let mut seed = 0x9e37_79b9_u32;
        let hiss = SoundBuffer {
            samples: (0..44_100)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    (seed >> 20) as i16 - 2048
                })
                .collect(),
            ..engine(1, 50.0, 0.1, 0.0, 0.0)
        };
        assert_eq!(hiss.fundamental(), None);
    }

    #[test]
    fn revs_and_sweeps_are_not_steady() {
        assert!(engine(1, 50.0, 4.0, 0.0, 0.0).is_steady());
        // Revved three times: steady tenth to tenth, not within them.
        let revving = engine(1, 50.0, 4.0, 0.9, 10.0);
        assert!(!revving.is_steady());
        // One slow swell.
        assert!(!engine(1, 50.0, 4.0, 0.9, 0.5).is_steady());
    }

    #[test]
    fn named_engine_sounds_are_picked_by_name() {
        let h = |s: &str| name_hash(&format!("veh_semi_{s}"));
        let bank = [
            engine(h("fast_loop"), 200.0, 4.0, 0.0, 0.0),
            engine(h("Idle_loop"), 40.0, 3.0, 0.0, 0.0),
            engine(h("accel_01"), 90.0, 5.0, 0.9, 0.5),
            engine(h("MED_loop"), 120.0, 3.0, 0.0, 0.0),
            engine(h("start"), 60.0, 1.6, 0.9, 0.5),
            engine(h("stop"), 60.0, 2.8, 0.9, 0.5),
        ];
        let e = EngineSounds::pick("veh_semi", &bank);
        assert!(e.named);
        let order: Vec<u32> = e.loops.iter().map(|l| l.0.hash).collect();
        assert_eq!(order, [h("idle_loop"), h("med_loop"), h("fast_loop")]);
        assert_eq!(e.start.map(|s| s.hash), Some(h("start")));
        assert_eq!(e.stop.map(|s| s.hash), Some(h("stop")));
    }

    #[test]
    fn engines_named_after_another_vehicle_or_by_hash_are_picked_too() {
        // The fire engine's, in a bank named for its engine.
        let h = |s: &str| name_hash(&format!("veh_firetruck_{s}"));
        let bank = [
            engine(h("med_loop"), 120.0, 3.0, 0.0, 0.0),
            engine(h("idle_loop"), 40.0, 3.0, 0.0, 0.0),
            engine(h("slow_loop"), 90.0, 3.0, 0.0, 0.0),
            engine(h("start"), 60.0, 1.6, 0.9, 0.5),
        ];
        let e = EngineSounds::pick("veh_largedieselnew", &bank);
        let order: Vec<u32> = e.loops.iter().map(|l| l.0.hash).collect();
        assert_eq!(order, [h("idle_loop"), h("slow_loop"), h("med_loop")]);
        assert!(e.named && e.start.is_some() && e.stop.is_none());
        // The pickup's, known by hash: idle, slow, medium, fast, whatever
        // their pitch (measured, its fast loop came second).
        let bank = [
            engine(0x0487_aa57, 79.0, 5.1, 0.0, 0.0),
            engine(0x0de2_278b, 24.0, 4.0, 0.0, 0.0),
            engine(0x9640_0153, 80.0, 4.2, 0.0, 0.0),
            engine(0xff10_6b9c, 100.0, 4.3, 0.0, 0.0),
            engine(0x49e3_4594, 60.0, 2.4, 0.9, 0.5),
        ];
        let e = EngineSounds::pick("veh_8cylindertruck", &bank);
        let order: Vec<u32> = e.loops.iter().map(|l| l.0.hash).collect();
        assert_eq!(order, [0x0de2_278b, 0xff10_6b9c, 0x9640_0153, 0x0487_aa57]);
        assert_eq!(e.start.map(|s| s.hash), Some(0x49e3_4594));
        assert_eq!(e.heard, None);
        // The Cobra's: idle and slow by its name, middling and fast by hash.
        let h = |s: &str| name_hash(&format!("veh_cobra_{s}"));
        let bank = [
            engine(0xec9d_e3e4, 150.0, 3.4, 0.0, 0.0),
            engine(0x2194_c12c, 110.0, 2.7, 0.0, 0.0),
            engine(h("idle_loop"), 40.0, 4.9, 0.0, 0.0),
            engine(h("slow_loop"), 80.0, 3.9, 0.0, 0.0),
        ];
        let e = EngineSounds::pick("veh_8cylinderold", &bank);
        let order: Vec<u32> = e.loops.iter().map(|l| l.0.hash).collect();
        assert_eq!(
            order,
            [h("idle_loop"), h("slow_loop"), 0x2194_c12c, 0xec9d_e3e4]
        );
        // A lone named loop is pitched up from its own note.
        let e = EngineSounds::pick(
            "veh_tankdiesel",
            &[engine(0x4a4f_9c2f, 30.0, 4.0, 0.0, 0.0)],
        );
        assert_eq!(e.heard, Some(LONE_LOOP));
    }

    #[test]
    fn each_hashed_engine_sound_has_one_part() {
        for (i, (h, _)) in HASHED_PARTS.iter().enumerate() {
            assert!(
                HASHED_PARTS[i + 1..].iter().all(|(o, _)| o != h),
                "{h:08x} twice"
            );
        }
    }

    #[test]
    fn unnamed_engines_use_their_steady_loops_lowest_first() {
        let bank = [
            engine(1, 160.0, 4.0, 0.0, 0.0),
            engine(2, 45.0, 3.0, 0.0, 0.0),
            // A rev sweep and a horn: not loops.
            engine(3, 70.0, 5.0, 0.9, 0.5),
            engine(4, 300.0, 0.8, 0.0, 0.0),
            engine(5, 90.0, 5.0, 0.0, 0.0),
        ];
        let e = EngineSounds::pick("veh_jeep", &bank);
        assert!(!e.named && e.start.is_none());
        let order: Vec<u32> = e.loops.iter().map(|l| l.0.hash).collect();
        assert_eq!(order, [2, 5, 1]);
        // More than four: four spread from the lowest to the highest.
        let many: Vec<SoundBuffer> = (0..7)
            .map(|k| engine(k, 30.0 + 40.0 * k as f32, 3.0, 0.0, 0.0))
            .collect();
        let e = EngineSounds::pick("veh_jeep", &many);
        let order: Vec<u32> = e.loops.iter().map(|l| l.0.hash).collect();
        assert_eq!(order, [0, 2, 4, 6]);
    }

    // Layers sum from their starts; a mono layer goes to both sides of a
    // stereo mix; a layer at another rate is joined up; a sum too loud
    // is scaled down whole.
    #[test]
    fn mixes_layers_from_their_starts() {
        let mono = SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 10,
            samples: vec![100, 200].into(),
        };
        let stereo = SoundBuffer {
            hash: 2,
            channels: 2,
            rate: 10,
            samples: vec![1, 2, 30_000, 30_000].into(),
        };
        let m = mix_layers(9, &[(&mono, 0.0, 1.0), (&stereo, 0.1, 1.0)]).unwrap();
        assert_eq!((m.hash, m.channels, m.rate, m.frames()), (9, 2, 10, 3));
        assert_eq!(&*m.samples, &[100, 100, 201, 202, 30_000, 30_000]);
        let loud = mix_layers(9, &[(&stereo, 0.0, 1.0), (&stereo, 0.0, 1.0)]).unwrap();
        assert_eq!((loud.samples[0], loud.samples[2]), (1, 32_767));
        // A layer at another rate is heard too, at the higher of the two.
        let other = SoundBuffer {
            hash: 3,
            channels: 1,
            rate: 20,
            samples: vec![5; 4].into(),
        };
        let m = mix_layers(9, &[(&mono, 0.0, 1.0), (&other, 0.0, 1.0)]).unwrap();
        assert_eq!(m.rate, 20);
        assert_eq!(&*m.samples, &[105, 155, 205, 205]);
        let half = mix_layers(9, &[(&mono, 0.0, 0.5)]).unwrap();
        assert_eq!(&*half.samples, &[50, 100]);
        assert!(mix_layers(9, &[]).is_none());
    }

    /// A note `frames` long at 44.1 kHz: a car horn's two tones, or
    /// (`noise`) hiss of the same level.
    fn note(hash: u32, frames: usize, noise: bool) -> SoundBuffer {
        let mut seed = 7u32;
        let samples = (0..frames)
            .map(|i| {
                let t = i as f32 / 44_100.0;
                let v = if noise {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 16) as f32 / 32_768.0 - 1.0
                } else {
                    0.5 * ((t * 400.0 * TAU).sin() + (t * 500.0 * TAU).sin())
                };
                (v * 9_000.0) as i16
            })
            .collect();
        SoundBuffer {
            hash,
            channels: 1,
            rate: 44_100,
            samples,
        }
    }

    #[test]
    fn a_banks_horn_is_its_held_note_of_a_horns_length() {
        let car = note(1, HORN_FRAMES[0], false);
        assert!(car.is_tone());
        // Hiss isn't a note; a note of another length isn't the horn.
        assert!(!note(2, HORN_FRAMES[0], true).is_tone());
        let bank = [
            note(2, HORN_FRAMES[0], true),
            note(3, 30_000, false),
            engine(4, 45.0, 3.0, 0.0, 0.0),
        ];
        assert_eq!(EngineSounds::horn_of(&bank), None);
        let mut bank = bank.to_vec();
        bank.push(note(5, HORN_FRAMES[1], false));
        assert_eq!(EngineSounds::horn_of(&bank).map(|h| h.hash), Some(5));
        // The engine's pick keeps it, and leaves it out of the loops.
        let picked = EngineSounds::pick("veh_jeep", &bank);
        assert_eq!(picked.horn.map(|h| h.hash), Some(5));
        assert!(picked.loops.iter().all(|(l, _)| l.hash != 5));
    }
}
