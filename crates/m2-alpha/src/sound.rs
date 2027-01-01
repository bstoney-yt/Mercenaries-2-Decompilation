//! The game's sound: an output device fed by the engine's mixer, the
//! island's ambient sounds, music on demand, and the fight's gunshots and
//! blasts.
//!
//! Which sound in a bank is a shot or a blast is not known (sounds are
//! named by hash), so they are picked by measuring, as in the viewer: the
//! rifle bank's loudest short mono sound, the RPG bank's loudest short one,
//! and the artillery bank's loudest 1.5-3 s mono sound.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use std::time::{Duration, Instant};

use crate::mem_log::{Every, SAY_EVERY};
use m2_engine::ambience::{AmbiencePlan, Layers};
use m2_engine::ambience_stack::{AmbienceStack, Change, Entry, Inside};
use m2_engine::audio::{
    EngineCue, EngineSounds, Falloff, KeySounds, Play, SoundLibrary, VoiceBank, VoiceState,
};
use m2_engine::gun_sounds::GunCues;
use m2_engine::memory::{self, Held};
use m2_engine::{Category, Install, Mixer, SoundBuffer, Streams, VoiceId, Voices};

#[cfg(any(target_os = "linux", test))]
mod pipe;

use crate::alarm_log::AlarmRaised;
use crate::combat::{Blasted, Remark, Sound};
use crate::hero::Hero;
use crate::scene::Cue;
use m2_assets::name_hash;
use m2_assets::voice::{CueStart, NamedBy, Part};
use m2_math::glam::Vec3;

/// The mixer, and what plays it: a device stream, or on Linux a player
/// program fed by a thread (the `pipe` module). None where there is no
/// output: other platforms, no sound device, or no player.
pub struct AudioOut {
    pub mixer: Arc<Mutex<Mixer>>,
    #[cfg(any(windows, target_os = "android"))]
    _stream: Option<cpal::Stream>,
    #[cfg(target_os = "linux")]
    player: Option<pipe::Output>,
}

impl std::fmt::Debug for AudioOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioOut").finish_non_exhaustive()
    }
}

impl AudioOut {
    #[cfg(any(windows, target_os = "android"))]
    pub fn start() -> Self {
        match open_device() {
            Ok((mixer, stream)) => Self {
                mixer,
                _stream: Some(stream),
            },
            Err(e) => {
                eprintln!("sound: {e:#}; playing silently");
                Self {
                    mixer: Arc::new(Mutex::new(Mixer::new(48_000))),
                    _stream: None,
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub fn start() -> Self {
        let mixer = Arc::new(Mutex::new(Mixer::new(pipe::RATE)));
        let player = pipe::Output::start(mixer.clone());
        Self { mixer, player }
    }

    #[cfg(not(any(windows, target_os = "android", target_os = "linux")))]
    pub fn start() -> Self {
        eprintln!("sound: no output on this platform yet; playing silently");
        Self {
            mixer: Arc::new(Mutex::new(Mixer::new(48_000))),
        }
    }

    /// A mixer with no device: what the offscreen runs hear through
    /// ([`GameAudio::silent`]), mixed by hand ([`GameAudio::run_silent`]).
    pub fn silent() -> Self {
        Self {
            mixer: Arc::new(Mutex::new(Mixer::new(48_000))),
            #[cfg(any(windows, target_os = "android"))]
            _stream: None,
            #[cfg(target_os = "linux")]
            player: None,
        }
    }

    /// Stops the device playing (`paused`) or starts it again, as the app
    /// goes to the background and comes back. Nothing without a device.
    pub fn set_paused(&self, paused: bool) {
        #[cfg(any(windows, target_os = "android"))]
        if let Some(stream) = &self._stream {
            use cpal::traits::StreamTrait as _;
            let done = if paused {
                stream.pause()
            } else {
                stream.play()
            };
            if let Err(e) = done {
                eprintln!(
                    "sound: could not {}: {e}",
                    if paused { "pause" } else { "play" }
                );
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(player) = &self.player {
            player.set_paused(paused);
        }
        #[cfg(not(any(windows, target_os = "android", target_os = "linux")))]
        let _ = paused;
    }

    /// Lets the device go, and the thread feeding it with it; what is
    /// asked of the mixer afterwards is not heard.
    pub fn close(&mut self) {
        #[cfg(any(windows, target_os = "android"))]
        drop(self._stream.take());
        #[cfg(target_os = "linux")]
        drop(self.player.take());
    }

    /// Runs `f` on the mixer (a poisoned lock is taken anyway: the mixer
    /// holds no invariants a panic could break).
    pub fn with<T>(&self, f: impl FnOnce(&mut Mixer) -> T) -> T {
        let mut m = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut m)
    }
}

#[cfg(any(windows, target_os = "android"))]
fn open_device() -> anyhow::Result<(Arc<Mutex<Mixer>>, cpal::Stream)> {
    use anyhow::Context as _;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let device = cpal::default_host()
        .default_output_device()
        .context("no sound output device")?;
    let supported = device.default_output_config()?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let channels = usize::from(config.channels.max(1));
    let mixer = Arc::new(Mutex::new(Mixer::new(config.sample_rate)));
    let shared = mixer.clone();
    let mut stereo = Vec::new();
    let mut fill = move |frames: usize, mut put: Box<dyn FnMut(usize, f32) + '_>| {
        stereo.resize(frames * 2, 0.0);
        shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .mix(&mut stereo);
        for f in 0..frames {
            for c in 0..channels {
                let s = if c < 2 { stereo[f * 2 + c] } else { 0.0 };
                put(f * channels + c, s);
            }
        }
    };
    let error = |e| eprintln!("sound: {e}");
    let stream = match format {
        cpal::SampleFormat::F32 => device.build_output_stream::<f32, _, _>(
            config,
            move |data, _| {
                let frames = data.len() / channels;
                fill(frames, Box::new(|i, s| data[i] = s));
            },
            error,
            None,
        )?,
        cpal::SampleFormat::I16 => device.build_output_stream::<i16, _, _>(
            config,
            move |data, _| {
                let frames = data.len() / channels;
                fill(frames, Box::new(|i, s| data[i] = (s * 32767.0) as i16));
            },
            error,
            None,
        )?,
        other => anyhow::bail!("unsupported sample format {other:?}"),
    };
    stream.play()?;
    Ok((mixer, stream))
}

/// A script's change to a category of sounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CategoryChange {
    Fade {
        category: Category,
        level: f32,
        seconds: f32,
    },
    Pitch {
        category: Category,
        pitch: f32,
        seconds: f32,
    },
}

/// Ambience and music.
#[derive(Debug)]
pub struct GameAudio {
    pub out: AudioOut,
    streams: Option<Arc<Streams>>,
    /// The music's two decks ([`m2_engine::music_decks`]): their state,
    /// each one's voice, its decoded stream, a start waiting for its
    /// stream to decode, and whether its cue loops.
    decks: m2_engine::music_decks::Decks,
    music: [Option<VoiceId>; 2],
    deck_buffers: [Option<SoundBuffer>; 2],
    deck_start: [Option<f32>; 2],
    deck_looped: [bool; 2],
    /// The music ran out ([`Self::take_music_ended`]).
    music_ended: bool,
    /// When the decks were last stepped.
    decks_at: Option<Instant>,
    /// The music stream asked for (by hash) and whether it loops: a
    /// decoded stream that is not it was overtaken and is dropped.
    music_wanted: Option<(u32, bool)>,
    /// Where the music asked for plays from: a radio's place and reach
    /// ([`GameAudio::music_cue_at`]).
    music_place: Option<(Vec3, f32)>,
    next_track: usize,
    decoded: (Sender<Decoded>, Receiver<Decoded>),
    /// Rifle shot, rocket launch, explosion, tank gun, grenade launcher,
    /// a building coming down.
    fight: [Option<SoundBuffer>; 6],
    /// Short sounds of the town (`amb_citymed`) and the jungle
    /// (`amb_jungle`) played now and then around the listener.
    ambient: [Vec<SoundBuffer>; 2],
    /// Engine sounds by bank name hash, once read (`None`: the bank has
    /// none); banks are read on a thread the first time they're driven.
    engines: HashMap<u32, Option<Arc<EngineSounds>>>,
    /// Engine cues by key, once read (`None`: none plays).
    engine_cues: HashMap<u32, Option<Arc<EngineCue>>>,
    engine_cue_loads: (Sender<EngineCueLoad>, Receiver<EngineCueLoad>),
    engine_loads: (Sender<EngineLoad>, Receiver<EngineLoad>),
    install: Option<Install>,
    /// The engine running now.
    engine: Option<Engine>,
    /// The horn sounding, and the resident bank's two horns (a car's and a
    /// lorry's: [`load_horns`]), once read on a thread.
    horn: Option<VoiceId>,
    spare_horns: Option<SpareHorns>,
    horns_loading: Option<Receiver<SpareHorns>>,
    /// The rotors heard, by helicopter: a voice per loop.
    rotors: HashMap<u32, Vec<VoiceId>>,
    /// The strike aircraft in the air whose fly-past cue has been asked
    /// for, by guid, and its voices: one a track of a mix that plays on (none:
    /// its set has no cue, or the cue no sound).
    flybys: HashMap<u32, Vec<VoiceId>>,
    /// Where [`Self::run_silent`] mixes to.
    silent_buffer: Vec<f32>,
    /// `Sound.LockListenerPosition`: the listener stays where it is.
    listener_locked: bool,
    /// Others' engines heard: their cue and a voice per track.
    others: HashMap<usize, (Arc<EngineCue>, Vec<Drawn>)>,
    /// The driving events answered so far, each set's, for the log.
    drives_heard: HashSet<(u32, u32)>,
    /// Banks read and found to have no engine sounds.
    silent: HashSet<u32>,
    /// Seconds to the next one.
    ambient_wait: f32,
    /// The regions' ambience, once read (on a thread); it takes over from
    /// the town and jungle one-shots.
    zone_sounds: Option<Arc<ZoneSounds>>,
    zone_loading: Option<Receiver<Option<ZoneSounds>>>,
    /// The region cue playing (`None`: in no ambience region), and what
    /// it plays.
    zone_cue: Option<u32>,
    zone: Option<Zone>,
    /// The ambiences asked for (by the scripts and the regions the
    /// listener is in), and the regions they are in.
    ambiences: AmbienceStack,
    ambience_regions: Inside,
    /// Beds fading: voice, its gain now and where it goes (out: 0, then
    /// stopped).
    zone_fades: Vec<(VoiceId, f32, f32, f32)>,
    seed: u64,
    /// The characters' voices, once read (on a thread: `English.wad`).
    voices: Option<Arc<Voices>>,
    voices_loading: Option<Receiver<Voices>>,
    /// Voice banks the scripts have loaded (`vo_job_pmc.english`: the
    /// HQ's briefings), by name in lower case, once read (on a thread).
    voice_banks: HashMap<String, Arc<VoiceBank>>,
    voice_banks_loading: (Sender<VoiceBank>, Receiver<VoiceBank>),
    /// Decoded lines waiting to play: where (`None` flat) and how.
    said: (Sender<Spoken>, Receiver<Spoken>),
    /// When each line now playing or decoding ends.
    speaking: Vec<Instant>,
    /// The barks heard this frame ([`m2_engine::chatter`]).
    chatter: m2_engine::chatter::Chatter<Bark>,
    /// Bark lines (by stream) waiting before they may play again.
    bark_waits: m2_engine::chatter::Waits,
    /// Chatter lines (by id) waiting before they may play again.
    line_waits: m2_engine::chatter::Waits,
    /// The talker slots held ([`m2_engine::chatter::Talkers`]), each with
    /// the chatter line it played, if one.
    talkers: m2_engine::chatter::Talkers<Option<crate::npc::LineTag>>,
    /// Chatter lines whose hold ran out, for [`GameAudio::take_lines_ended`].
    lines_ended: Vec<crate::npc::LineTag>,
    /// Whose remarks on her disguise the log has told of, with the event.
    picks_told: std::collections::HashSet<(usize, u32)>,
    /// Who the player is: whose voice set their remarks come from.
    pub hero: Hero,
    /// Her own chatter table ([`GameAudio::set_hero_chatter`]).
    hero_chatter: Option<m2_assets::chatter::ChatterTable>,
    /// Her table's lines waiting after being said, until when.
    hero_waits: HashMap<u32, Instant>,
    hero_chatter_of: Option<Hero>,
    /// When the hero may speak again.
    quiet_until: Instant,
    /// The last remark nothing was said about, and why (log).
    unsaid: Option<(std::mem::Discriminant<Remark>, &'static str)>,
    /// Scripted lines playing, by the mission's id for them, with when
    /// each ends if played through.
    lines: HashMap<u32, (VoiceId, Instant)>,
    /// Interface sounds started, by cue in lower case.
    ui_playing: HashMap<String, Vec<VoiceId>>,
    /// Scripted lines stopped before they were decoded.
    hushed: HashSet<u32>,
    /// The sounds the clips' events play, once read (on a thread).
    clip_sounds: Option<ClipSounds>,
    clip_sounds_loading: Option<Receiver<ClipSounds>>,
    /// The interface's sounds (`ui_hud`), once read (on a thread).
    ui: Option<UiSounds>,
    ui_loading: Option<Receiver<UiSounds>>,
    /// What each template `SoundKey` asked for plays, once read (`None`:
    /// nothing found for it); keys are read on a thread the first time one
    /// is heard ([`KeySounds::resolve`]).
    keys: HashMap<u32, Option<Arc<KeySounds>>>,
    /// The voice on each effect object whose cue loops, by the object's
    /// number ([`GameAudio::burning`]).
    burning: HashMap<u64, Burning>,
    /// The fires heard since they were last logged ([`FireWatch`]).
    fire_watch: Option<FireWatch>,
    /// Effects heard as they came into being whose cue was still being
    /// read: the cue, where and when.
    created_waiting: Vec<(u32, Vec3, Instant)>,
    /// Each voice group's memory between starts, by (voice set, cue)
    /// ([`GameAudio::voice_start`]).
    voice_memory: HashMap<(u32, u32), m2_assets::voice::VariantMemory>,
    /// Scripted lines not found, by their cue's hash: each is looked for
    /// in the whole of `English.wad` once ([`GameAudio::line_not_found`]).
    lines_sought: HashSet<u32>,
    /// The sounds playing on objects ([`GameAudio::object_sound`]): by
    /// object and cue hash (a cue not read yet starts once it is, if still
    /// wanted).
    on_objects: HashMap<(u32, u32), OnObject>,
    /// Alarms raised, their lines waiting for their cues to be read
    /// ([`GameAudio::alarm_raised`]).
    alarms_raised: Vec<AlarmRaised>,
    key_loads: (Sender<KeyLoad>, Receiver<KeyLoad>),
    /// Keys whose reading has started.
    key_asked: HashSet<u32>,
    /// The world's cue tables, read once by the first key's thread for
    /// every later one.
    key_tables: Arc<Mutex<Option<Arc<Vec<m2_assets::CueTable>>>>>,
    /// Breaks heard before their key's sounds were read: the key, where,
    /// and when (played once read, if still fresh).
    key_waiting: Vec<(u32, Vec3, f32, Instant)>,
    /// Flat cues the interface's tables don't have, waiting for the
    /// world's cue tables to be read for them (the survival mode's
    /// `sfx_survival_lp`, a mixed cue of the world's): the cue and its
    /// key.
    ui_key_waiting: Vec<(String, u32)>,
    /// Which cue each gun's sound set fires with (the `Sounds` table),
    /// and the shot cues heard so far (each logged once).
    gun_cues: GunCues,
    /// The `Sounds` table whole, for the clips' sound events
    /// ([`m2_engine::sound_table`]).
    sound_table: m2_engine::sound_table::SoundTable,
    shots_heard: HashSet<u32>,
    /// The contacts' and the hits' one-shot pools (from the 360 code,
    /// [`m2_engine::sound_limits::OneShotPool`]).
    one_shots: [m2_engine::sound_limits::OneShotPool<VoiceId>; 2],
    /// The breaks' own one-shot pool ([`Self::play_breaks`]).
    break_shots: m2_engine::sound_limits::OneShotPool<VoiceId>,
    /// What is heard over the second after a blast or a break, to log.
    blast_watch: Option<BlastWatch>,
    /// How many copies of each shooter's shot cue play
    /// ([`m2_engine::sound_limits::CueRefs`]), and the voices counted, in
    /// the order they started.
    cue_refs: m2_engine::sound_limits::CueRefs,
    shot_voices: HashMap<(u32, u32), std::collections::VecDeque<VoiceId>>,
    /// Each shooter's variation of a shot
    /// ([`m2_engine::sound_limits::Variations`]).
    variations: m2_engine::sound_limits::Variations,
    /// (sound set, variation) pairs heard so far (each logged once).
    variations_heard: HashSet<(u32, usize)>,
    /// Contacts and hits the pools dropped, and shot copies stopped for
    /// a fourth (logged now and then).
    limited: (u32, u32),
    /// Each gun cue's punch ([`KeySounds::punch`]), once measured.
    punches: HashMap<u32, f32>,
    /// Shots heard with their own cue, and with the rifle's standing in.
    shots: (u32, u32),
    /// Launches, lobs and cannon shots heard with their weapon's own cue,
    /// and with the alpha's sound standing in.
    launches: (u32, u32),
    /// Blasts heard with their own cue, silent as their template says,
    /// and with the beta's blast standing in.
    blasts_heard: [u32; 3],
    /// Objects the effects a state started came into being as
    /// ([`Sound::Created`]): heard with their template's own cue, silent
    /// as their template says, and silent for want of a `Sounds` row.
    created_heard: [u32; 3],
    /// Events object state messages started ([`Sound::ObjectEvent`]):
    /// with their set's own cue, and with no `Sounds` row.
    objects_heard: [u32; 2],
    /// Whether the blast templates' cues have been asked for.
    blasts_primed: bool,
    /// Spinning guns firing now: their loop's voice ([`GunCues::spin`]).
    spins: Vec<Spin>,
}

/// A spinning gun's loop playing ([`GunCues::spin`]): its sound set, who
/// fires it, where, and when it last fired.
#[derive(Clone, Copy, Debug)]
struct Spin {
    voice: VoiceId,
    set: u32,
    npc: bool,
    at: Vec3,
    last: Instant,
}

/// A spinning gun's loop stops, with its tail, as its shooter lets go
/// of the trigger ([`Sound::TriggerUp`]): from the 360 code, the trigger
/// starts and stops it (0x82283070, 0x822832F8, heard at 0x823617F8).
/// One whose let-go never comes (its shooter killed or gone mid-burst)
/// stops this long after its last round, seconds (the alpha's own
/// safety, invented).
const SPIN_LOST: f32 = 1.0;
/// A let-go stops the loops of that kind of shooter this near it, metres
/// (the alpha keeps its loops by place, not by gun: invented).
const SPIN_LET_GO: f32 = 8.0;
/// Rounds this close to a loop playing are that gun's, metres (invented).
const SPIN_SAME: f32 = 4.0;

/// A sound key read: the key, and what it plays.
type KeyLoad = (u32, Option<KeySounds>);

/// The world's cue tables, read from `source` by the first thread to
/// want them and kept in `held` for every later one.
fn held_tables(
    held: &Mutex<Option<Arc<Vec<m2_assets::CueTable>>>>,
    source: &mut m2_engine::AssetSource<std::io::BufReader<std::fs::File>>,
) -> Arc<Vec<m2_assets::CueTable>> {
    let mut held = held.lock().unwrap_or_else(|e| e.into_inner());
    held.get_or_insert_with(|| {
        let t = m2_engine::audio::world_cue_tables(source);
        eprintln!("sound: {} cue tables in the world archive", t.len());
        Arc::new(t)
    })
    .clone()
}

/// How long a break waits for its key's sounds to be read before it is
/// let go unheard (a key read late shouldn't sound seconds after the
/// fence went down).
const KEY_FRESH: Duration = Duration::from_millis(750);

/// How long after a blast or a break what is heard is watched.
const BLAST_WATCH: Duration = Duration::from_secs(1);

/// How often the fires being heard are logged.
const FIRE_LOG: Duration = Duration::from_secs(5);

/// Metres within which two fires are at one place (invented).
const SAME_PLACE: f32 = 1.0;

/// Whether the effect template named `name` is a fire's.
fn is_fire(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("fire") || name.contains("flame")
}

/// An effect object's looping sound.
#[derive(Clone, Debug)]
struct Burning {
    /// Its voices: one for a record's sound, one a track for a mix's
    /// ([`KeySounds::layers`]).
    voices: Vec<VoiceId>,
    /// Whether its template is a fire's ([`is_fire`]).
    fire: bool,
    cue: u32,
    at: Vec3,
}

/// The fires heard since they were last logged.
#[derive(Debug)]
struct FireWatch {
    since: Instant,
    /// The mix's highest samples ([`Mixer::take_peaks`]).
    peaks: (f32, f32),
    /// The most fires heard at once, their waves, and copies held back.
    fires: usize,
    waves: usize,
    held_back: usize,
}

/// What a play test needs to tell what stacked: the second after a blast or
/// a break, logged as it ends.
#[derive(Debug)]
struct BlastWatch {
    opened: Instant,
    /// The mix's highest samples ([`Mixer::take_peaks`]).
    peaks: (f32, f32),
    /// The most voices at once.
    voices: usize,
    /// Effect objects' sounds started, by cue; this frame's, and the most
    /// in a frame.
    effects: BTreeMap<u32, u32>,
    frame: u32,
    most_in_frame: u32,
}

/// The interface's sound bank, `ui_hud`: its cue table (cue name hash to
/// record, record to the bank's sound) and its sounds; the front end's,
/// `ui_shell` (in `shell.wad`: the menus' clicks and whooshes, which
/// `ui_hud` doesn't have); and the music's cue table (records name
/// streams of `music.pws`).
#[derive(Debug, Default)]
pub struct UiSounds {
    cues: Option<m2_assets::CueTable>,
    sounds: Vec<SoundBuffer>,
    shell_cues: Option<m2_assets::CueTable>,
    shell_sounds: Vec<SoundBuffer>,
    music: Option<m2_assets::CueTable>,
}

/// A bank's cue table and sounds, from `source`, by the bank's name.
fn ui_bank<R: std::io::Read + std::io::Seek>(
    source: &mut m2_engine::AssetSource<R>,
    name: &str,
) -> (Option<m2_assets::CueTable>, Vec<SoundBuffer>) {
    let bank = m2_assets::name_hash(name);
    let cues = source
        .asset(bank, m2_assets::voice::CUE_TABLE_TYPE)
        .ok()
        .and_then(|d| m2_assets::CueTable::parse(&d).ok());
    let library = SoundLibrary::load_banks(source, &[bank]);
    let sounds = library
        .bank_hash(bank)
        .map(|(_, s)| s.to_vec())
        .unwrap_or_default();
    (cues, sounds)
}

impl UiSounds {
    fn load(install: &Install) -> Self {
        let Ok(mut source) = install.open_world() else {
            return Self::default();
        };
        let (cues, sounds) = ui_bank(&mut source, "ui_hud");
        let music = source
            .asset(
                m2_assets::name_hash("music"),
                m2_assets::voice::CUE_TABLE_TYPE,
            )
            .ok()
            .and_then(|d| m2_assets::CueTable::parse(&d).ok());
        let (shell_cues, shell_sounds) = std::fs::File::open(install.data.join("shell.wad"))
            .ok()
            .and_then(|f| m2_engine::AssetSource::new(std::io::BufReader::new(f)).ok())
            .map(|mut shell| ui_bank(&mut shell, "ui_shell"))
            .unwrap_or_default();
        Self {
            cues,
            sounds,
            shell_cues,
            shell_sounds,
            music,
        }
    }

    /// The music stream cue `cue` plays, and whether it loops.
    ///
    /// A cue in the cue list (`mu_fac_pmc_explore_01`) loops when its
    /// seconds are negative. 81 of the table's 156 records are in no cue
    /// list entry, only a line's or a group's (the pause menu's
    /// `mu_shell_01`: playtest 12 asked for it 16 times and heard nothing);
    /// those are read by their record ([`CueTable::record_of`]) and loop
    /// (inferred: the data says nothing, and a menu piece that ended in
    /// silence would be odd).
    fn music(&self, cue: &str) -> Option<(usize, bool)> {
        let table = self.music.as_ref()?;
        let (record, looped) = one_track(table, cue).or_else(|| cue_record(table, cue))?;
        let &(_, index, _) = record.variants.iter().find(|v| v.0 == table.hash)?;
        Some((index as usize, looped.unwrap_or(true)))
    }

    /// The sound cue `cue` plays, its volume (the first of its record's
    /// variants that is this bank's) and whether it loops.
    /// Looks in `ui_hud`, then the front end's `ui_shell`. A cue in no cue
    /// list entry, only a group's (the PDA's `ui_SatDes_BG_Loop`), loops
    /// when its name says so ([`named_loop`]).
    fn find(&self, cue: &str) -> Option<(SoundBuffer, f32, bool)> {
        [
            (&self.cues, &self.sounds),
            (&self.shell_cues, &self.shell_sounds),
        ]
        .into_iter()
        .find_map(|(cues, sounds)| {
            let table = cues.as_ref()?;
            let (record, looped) = cue_record(table, cue)?;
            let &(_, index, _) = record.variants.iter().find(|v| v.0 == table.hash)?;
            let looped = looped.unwrap_or_else(|| named_loop(cue));
            Some((sounds.get(index as usize)?.clone(), record.volume, looped))
        })
    }
}

/// The record a mixed cue of one track plays, and whether it loops
/// (negative seconds). 35 of the music's cues are kept so, some of the
/// radios' songs among them (`MU_SRC_UP_OP_04_for_HQ`, `mu_src_civ`),
/// whose names their records don't have.
fn one_track<'t>(
    table: &'t m2_assets::CueTable,
    cue: &str,
) -> Option<(&'t m2_assets::voice::Record, Option<bool>)> {
    let mix = table.mix(m2_assets::name_hash(cue))?;
    let [track] = mix.tracks.as_slice() else {
        return None;
    };
    (track.table == table.hash)
        .then(|| table.records.get(track.record as usize))
        .flatten()
        .map(|r| (r, Some(mix.seconds < 0.0)))
}

/// The record cue `cue` plays in `table`, and whether it loops: through
/// the cue list when the cue is in it (negative seconds loop), else by the
/// record's own cue (a line's or a group's), which says nothing about
/// looping (`None`).
fn cue_record<'t>(
    table: &'t m2_assets::CueTable,
    cue: &str,
) -> Option<(&'t m2_assets::voice::Record, Option<bool>)> {
    let hash = m2_assets::name_hash(cue);
    match table.plain_cue(hash) {
        Some(plain) => Some((
            table.records.get(plain.record as usize)?,
            Some(plain.seconds < 0.0),
        )),
        None => Some((table.record_of(hash)?, None)),
    }
}

/// The `weapon_fire_tail` of a shot's sound set, for the log. No shot
/// plays it (only a spinning gun's loop ends with one).
enum TailHeard<'a> {
    /// The set has no row.
    NoRow,
    /// Its cue is not read yet.
    Unread(u32),
    /// Its cue finds no sound.
    Silent(u32),
    /// Its cue finds sounds, this way ([`KeySounds::how`]).
    Found(u32, &'a str),
}

/// A gun's shot as it starts, for the log.
struct ShotHeard<'a> {
    tail: TailHeard<'a>,
    set: u32,
    npc: bool,
    cue: u32,
    /// The gain it plays at, levelled, and its cue's punch.
    gain: f32,
    punch: f32,
    /// From the listener, metres.
    distance: f32,
}

impl ShotHeard<'_> {
    /// The line: its set, cue and wave; its gain, with the cue's level and
    /// punch it comes from; the distances it carries (the mixer's default
    /// where its cue gives none) and what they leave of it where the
    /// listener is; its set's tail cue; and, with `how`, how its cue and
    /// the tail's were found ([`KeySounds::how`]).
    fn line(&self, wave: &SoundBuffer, found: &KeySounds, how: bool) -> String {
        let falloff = found.falloff.unwrap_or_default();
        let mut line = format!(
            "sound: shot, set {:08x}{}, cue {:08x}: sound {:08x} ({:.2} s), gain {:.3} \
             (level {:.3}, punch {:.1} dBFS), {:.0} to {:.0} m{}, x{:.2} at {:.1} m",
            self.set,
            if self.npc { " (not the hero)" } else { "" },
            self.cue,
            wave.hash,
            wave.seconds(),
            self.gain,
            found.volume,
            20.0 * self.punch.max(1e-5).log10(),
            falloff.near,
            falloff.far,
            if found.falloff.is_some() {
                ""
            } else {
                " (default)"
            },
            falloff.gain(self.distance),
            self.distance
        );
        line.push_str(&match self.tail {
            TailHeard::NoRow => "; tail cue none".to_owned(),
            TailHeard::Unread(cue) => format!("; tail cue {cue:08x} (not read yet)"),
            TailHeard::Silent(cue) => format!("; tail cue {cue:08x} (no sound)"),
            TailHeard::Found(cue, _) => format!("; tail cue {cue:08x} (has a sound, not played)"),
        });
        if how {
            line.push_str("; ");
            line.push_str(&found.how);
            if let TailHeard::Found(_, tail) = self.tail {
                line.push_str("; tail: ");
                line.push_str(tail);
            }
        }
        line
    }
}

/// A sound cued on an object ([`GameAudio::object_sound`]).
#[derive(Clone, Debug)]
enum OnObject {
    /// Its cue, by name, is not read yet.
    Waiting(String),
    Playing(ObjectVoices),
}

/// An object's cue started.
#[derive(Clone, Debug)]
struct ObjectVoices {
    /// Its voices: one, or one a track for a mix that plays on
    /// ([`KeySounds::layers`]).
    voices: Vec<VoiceId>,
    /// Each voice's level at no distance, and how far it carries.
    levels: Vec<(f32, Falloff)>,
    /// What says it loops; `None` for one that plays once.
    loops: Option<LoopSaid>,
}

impl ObjectVoices {
    /// Its loudest voice `distance` metres away: its level there, its level
    /// at no distance, and how far it carries.
    fn level_at(&self, distance: f32) -> Option<(f32, f32, Falloff)> {
        self.levels
            .iter()
            .map(|&(gain, falloff)| (gain * falloff.gain(distance), gain, falloff))
            .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)))
    }
}

/// What says an object's cue loops ([`object_cue_loops`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoopSaid {
    CueList,
    Record,
    Name,
}

impl LoopSaid {
    fn text(self) -> &'static str {
        match self {
            Self::CueList => "its cue list entry says so",
            Self::Record => "its record says so",
            Self::Name => "inferred from its name",
        }
    }
}

/// Whether an object's cue loops, and what says so: its cue list entry's
/// negative seconds ([`KeySounds::looped`]); for a cue no cue list entry
/// covers, its record ([`KeySounds::plays_on`], from the 360 code: the
/// repeats 0x82837D90 gives its wave), else its name ([`named_loop`],
/// inferred). Inferred: that an entry with a length plays once whatever its
/// record says.
/// From the 360 code: the cue starts in the sound middleware
/// (0x82366AC0 -> 0x82366D10 -> 0x828316F8, with its end callback
/// 0x823667A0), which plays it as its data says; neither the request
/// (0x82340F08) nor the pump (0x8235ED50, 0x8236C0D8, 0x8236C1F0) carries
/// a loop flag of its own.
fn object_cue_loops(found: &KeySounds, cue: &str) -> Option<LoopSaid> {
    match found.looped {
        Some(listed) => listed.then_some(LoopSaid::CueList),
        None if found.plays_on() => Some(LoopSaid::Record),
        None => named_loop(cue).then_some(LoopSaid::Name),
    }
}

/// Whether a cue's name says it loops (`ui_SatDes_BG_Loop`,
/// `sfx_survival_lp`), for cues the cue list doesn't flag. Inferred from
/// the names.
fn named_loop(cue: &str) -> bool {
    let lower = cue.to_ascii_lowercase();
    lower.ends_with("loop") || lower.ends_with("_lp")
}

/// The zone ambience's sounds: the `ambience` cue table, which says what
/// each region's cue plays ([`AmbiencePlan`]), and the banks its one-shots
/// come from.
#[derive(Debug)]
pub struct ZoneSounds {
    table: m2_assets::CueTable,
    banks: HashMap<u32, Vec<SoundBuffer>>,
}

impl ZoneSounds {
    fn load(install: &Install) -> Option<Self> {
        let mut source = install.open_world().ok()?;
        let data = source
            .asset(
                m2_assets::name_hash("ambience"),
                m2_assets::voice::CUE_TABLE_TYPE,
            )
            .ok()?;
        let table = m2_assets::CueTable::parse(&data).ok()?;
        let mut hashes: Vec<u32> = table
            .records
            .iter()
            .flat_map(|r| r.variants.iter().map(|v| v.0))
            .filter(|&b| b != table.hash)
            .collect();
        hashes.sort_unstable();
        hashes.dedup();
        let library = SoundLibrary::load_banks(&mut source, &hashes);
        let banks = hashes
            .iter()
            .filter_map(|&h| library.bank_hash(h).map(|(_, s)| (h, s.to_vec())))
            .collect();
        Some(Self { table, banks })
    }

    /// What region cue `cue` plays.
    fn plan(&self, cue: u32) -> Option<AmbiencePlan> {
        AmbiencePlan::of(&self.table, cue)
    }

    fn sound(&self, bank: u32, index: u32) -> Option<&SoundBuffer> {
        self.banks.get(&bank)?.get(index as usize)
    }
}

/// The zone ambience playing: the region's cue and plan, when its layers
/// fire, and its bed's voice once decoded.
#[derive(Debug)]
struct Zone {
    plan: AmbiencePlan,
    layers: Layers,
    /// The bed stream asked for (by hash), until it plays.
    bed_wanted: Option<u32>,
    bed: Option<VoiceId>,
    /// Seconds it has played (for the log).
    age: f32,
}

/// How loud the music plays.
const MUSIC_GAIN: f32 = 0.6;

/// How a radio's song carries ([`GameAudio::music_cue_at`]): full within
/// a quarter of its `reach`, silent at it.
fn radio_falloff(reach: f32) -> Falloff {
    Falloff {
        near: (reach * 0.25).max(1.0),
        far: reach.max(2.0),
        exponent: None,
    }
}

/// Banks the clips' sound events are found in, by name: the resident
/// foley (`fol_rustle_human_02`, `fol_grenade_sidethrow_01`, ...).
const CUE_BANKS: [&str; 1] = ["fol_shared"];
/// Endings a cue's sounds carry besides none: its variants (round 91's
/// survey found `_01` to `_04`).
const CUE_VARIANTS: usize = 12;
/// How loud the clips' sounds play, and how far they carry.
const CUE_GAIN: f32 = 0.55;
const CUE_FALLOFF: Falloff = Falloff {
    near: 2.0,
    far: 35.0,
    exponent: None,
};
/// Most clip sounds started in one tick.
const CUES_AT_ONCE: usize = 6;

/// The sounds the clips' sound events play: an event's name, bare or with
/// a variant's ending (`fol_rustle_human_02`), among [`CUE_BANKS`]'
/// sounds.
#[derive(Debug, Default)]
pub struct ClipSounds {
    by_hash: HashMap<u32, SoundBuffer>,
    /// Each name's sounds, by its hash, once looked for.
    found: HashMap<u32, Vec<SoundBuffer>>,
}

impl ClipSounds {
    /// Reads [`CUE_BANKS`] from the install's world archive.
    pub fn load(install: &Install) -> Self {
        let hashes: Vec<u32> = CUE_BANKS.iter().map(|b| name_hash(b)).collect();
        let library = install
            .open_world()
            .map(|mut source| SoundLibrary::load_banks(&mut source, &hashes))
            .unwrap_or_default();
        let by_hash = hashes
            .iter()
            .filter_map(|&h| library.bank_hash(h))
            .flat_map(|(_, sounds)| sounds.iter().map(|s| (s.hash, s.clone())))
            .collect();
        Self::new(by_hash)
    }

    fn new(by_hash: HashMap<u32, SoundBuffer>) -> Self {
        Self {
            by_hash,
            found: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.by_hash.len()
    }

    /// The sounds event `name` plays: itself and its variants (`_01`,
    /// `_1`, `01`, ...) that the banks hold. Empty when none.
    pub fn sounds(&mut self, name: &str) -> &[SoundBuffer] {
        let by_hash = &self.by_hash;
        self.found.entry(name_hash(name)).or_insert_with(|| {
            let mut names = vec![name.to_owned()];
            for n in 1..=CUE_VARIANTS {
                names.push(format!("{name}_{n:02}"));
                names.push(format!("{name}_{n}"));
                names.push(format!("{name}{n:02}"));
            }
            let mut out: Vec<SoundBuffer> = names
                .iter()
                .filter_map(|n| by_hash.get(&name_hash(n)).cloned())
                .collect();
            out.dedup_by_key(|s| s.hash);
            out
        })
    }
}

/// A decoded voice line: the sound, where it is said (`None` flat: the
/// player's own), its falloff and volume, and the scripted line it is.
type Spoken = (SoundBuffer, Option<Vec3>, Falloff, f32, Option<u32>);

/// Voice sets, by the name hash of their name: two of Venezuelan army
/// soldiers, `vo_vzSoldier_01` and `_02` (so not everyone sounds alike),
/// and two each of civilian men and women, `vo_vzCiv_01`, `_02`,
/// `vo_vzCiv_female_01` and `_02`.
pub const VZ_SOLDIERS: [u32; 2] = [0x5078_7bff, 0x467a_aad8];
pub const CIVILIANS: [u32; 2] = [0x6b0c_3b0b, 0x910e_b574];
pub const CIVILIAN_WOMEN: [u32; 2] = [0x3a6e_c728, 0xc46b_cecf];
/// The chatter event and facts her own table answers `remark` with, when
/// it has one. From samples (each hero's table, read by its keys' name
/// hashes): `Destroy` sets name the dead (a faction's people, or
/// `Civilians`) with `Self` as the second key, and one names `Self` alone;
/// `Damage` sets name `Self` hurt by an `Enemy`; `Hijack` sets name a
/// vehicle (or any) with `Self` second. Inferred from those keys: her
/// kill is a `Destroy` of the dead by her, her going down a `Destroy` of
/// herself, a hit a `Damage` of her by an enemy, getting into a vehicle a
/// `Hijack`. An enemy's vehicle she wrecks is a `Destroy` as well, its
/// victim's words holding `Enemy`, which is the sets' `Hostile` (both ask
/// whether the relation is below 0: 0x82254450). Any other wreck has no
/// set in any hero's table, so nothing is said of it.
pub fn hero_event(remark: &Remark) -> Option<(u32, m2_engine::chatter_lines::Facts)> {
    use m2_engine::chatter_lines::{DAMAGE, DESTROY, Facts, HIJACK, TargetWord};
    let me = vec![TargetWord::Myself.hash()];
    Some(match remark {
        Remark::Kill(victim) => (
            DESTROY,
            Facts {
                hostile: victim.contains(&TargetWord::Enemy.hash()).then_some(true),
                target: victim.clone(),
                second: me,
                ..Facts::default()
            },
        ),
        Remark::Down => (
            DESTROY,
            Facts {
                target: me,
                ..Facts::default()
            },
        ),
        Remark::Hurt => (
            DAMAGE,
            Facts {
                target: me,
                second: vec![TargetWord::Enemy.hash()],
                ..Facts::default()
            },
        ),
        Remark::Vehicle => (
            HIJACK,
            Facts {
                second: me,
                ..Facts::default()
            },
        ),
        Remark::Worn(event) => (
            *event,
            Facts {
                target: me,
                ..Facts::default()
            },
        ),
        Remark::Fire => (m2_engine::chatter_lines::FIRE, Facts::default()),
        Remark::Wreck => return None,
    })
}

/// The hero's lines for what happens to them, by cue (a line, or a group
/// of variants to pick from) in their voice set ([`Hero::voice_set`]),
/// chosen by reading their subtitles. Stand-ins for a hero whose chatter
/// table isn't read; none for a vehicle's wreck: those that were here are
/// lines for one kind of victim (Chris's `edea2685` for a soldier of the
/// oil company he killed, Mattias's `1da2d5ed` for a hostile APC), and
/// were said at every wreck.
pub fn hero_cues(hero: Hero, remark: &Remark) -> &'static [u32] {
    let vehicle = m2_engine::chatter_lines::TargetWord::Vehicle.hash();
    if matches!(remark, Remark::Kill(victim) if victim.contains(&vehicle)) {
        return &[];
    }
    match hero {
        Hero::Jennifer => jennifer_cues(remark),
        Hero::Mattias => mattias_cues(remark),
        Hero::Chris => chris_cues(remark),
    }
}

/// Mattias's, in `vo_mattias` (heroes round 03, by their subtitles).
fn mattias_cues(remark: &Remark) -> &'static [u32] {
    match remark {
        // Two pairs about dead Venezuelan troops, two said to anyone.
        Remark::Kill(_) => &[
            0xfac0_4d90,
            0xe4c2_6985,
            0xdab1_10a6,
            0xe4bd_ec57,
            0xe7d3_c09f,
            0x05d1_b142,
            0xdfcf_36d9,
            0xd488_2edc,
        ],
        Remark::Wreck => &[],
        // His group of pain grunts, and short lines about being hit.
        Remark::Hurt => &[
            0x67f1_8134,
            0x01d7_f391,
            0x7fd0_6b26,
            0xa1d2_df43,
            0x9fdf_a810,
            0x89e1_c405,
            0x27da_6dfa,
            0x89dd_46d7,
        ],
        // No group of his is labelled as death cries; not chosen yet.
        Remark::Down => &[],
        Remark::Vehicle => &[0xdf7d_d41a, 0x4185_2a25],
        Remark::Worn(_) | Remark::Fire => &[],
    }
}

/// Chris's, in `vo_Chris` (heroes round 03, by their subtitles).
fn chris_cues(remark: &Remark) -> &'static [u32] {
    match remark {
        Remark::Kill(_) => &[
            0x5f13_cf48,
            0xc916_b4bd,
            0x6911_a06f,
            0xbf05_5bde,
            0x05db_41c3,
            0xf899_1c61,
            0x813f_807f,
            0xedea_2685,
        ],
        Remark::Wreck => &[],
        Remark::Hurt => &[
            0x2707_1f3c,
            0x8598_39a3,
            0xb5c0_ed36,
            0x37c8_75a1,
            0xbdc5_76fc,
            0x3fcc_ff67,
            0x1dca_8b4a,
            0xbfd2_4615,
        ],
        // His group of death cries.
        Remark::Down => &[0x5650_1137],
        Remark::Vehicle => &[0x151f_3354, 0x9524_7a02],
        Remark::Worn(_) | Remark::Fire => &[],
    }
}

/// Jennifer's, in `vo_Jen`.
fn jennifer_cues(remark: &Remark) -> &'static [u32] {
    match remark {
        // Two about dead Venezuelan troops (everyone she fights here) and
        // two said to anyone.
        Remark::Kill(_) => &[0xdcad_44ab, 0x02af_bf14, 0x5157_a743, 0x8eee_b3db],
        Remark::Wreck => &[],
        // Her group of pain grunts, and short lines about being hit.
        Remark::Hurt => &[
            0x559f_e5ef,
            0x3aab_17ee,
            0x8dae_e9a4,
            0x85aa_5fde,
            0x8fbb_b8bd,
            0x339d_71d2,
            0x0db4_3052,
        ],
        // Her group of death cries.
        Remark::Down => &[0x33e7_b94d],
        // Two of her lines for taking someone's car.
        Remark::Vehicle => &[0x84b6_cf3b, 0x88d4_409c],
        Remark::Worn(_) | Remark::Fire => &[],
    }
}
/// How often she says something about it (she doesn't remark on every
/// hit), and the least time between her remarks, seconds.
fn remark_chance(remark: &Remark) -> f32 {
    match remark {
        Remark::Kill(_) => 0.3,
        Remark::Wreck | Remark::Vehicle => 0.8,
        Remark::Hurt => 0.3,
        // As the 360 posts them, each time.
        Remark::Down | Remark::Worn(_) | Remark::Fire => 1.0,
    }
}

/// Whether she may say something about `remark` at `now`, her last line
/// and the [`REMARK_GAP`] after it ending at `quiet_until`. Going down cuts
/// in; what the 360's own events ask for waits for the line alone, as the
/// gap is the port's.
fn remark_may(remark: &Remark, now: Instant, quiet_until: Instant) -> bool {
    let gap = Duration::from_secs_f32(REMARK_GAP);
    match remark {
        Remark::Down => true,
        Remark::Worn(_) | Remark::Fire => now + gap >= quiet_until,
        _ => now >= quiet_until,
    }
}
const REMARK_GAP: f32 = 10.0;
/// A bark in the chatter manager's list: a stand-in shout of a voice set,
/// or a chatter line.
#[derive(Clone, Debug)]
enum Bark {
    /// A stand-in shout: its voice set, where, and who gives it.
    Set(u32, Vec3, String),
    Line(crate::npc::LinePost),
}

/// Shouts are the sets' short lines said where the speaker stands.
const SHOUT_LONGEST: f32 = 3.5;

/// How much sooner than its length a scripted line may stop on its own
/// before it counts as cut off (the mixer's blocks; inferred).
const LINE_SLACK: Duration = Duration::from_millis(250);

/// Picks the loudest sound in `bank` passing `keep`.
fn pick(
    library: &SoundLibrary,
    bank: &str,
    keep: impl Fn(&SoundBuffer) -> bool,
) -> Option<SoundBuffer> {
    library
        .bank(bank)
        .iter()
        .filter(|s| s.frames() > 0 && keep(s))
        .max_by(|a, b| a.loudness().total_cmp(&b.loudness()))
        .cloned()
}

/// Ambient one-shots no longer than this, seconds (the banks' longer
/// sounds are loops).
const AMBIENT_LONGEST: f32 = 8.0;

/// Engine banks for vehicles whose template doesn't name one (the
/// template database's `SoundEffect` does for most), by kind and label
/// words, first match: the banks the templates give such vehicles.
const ENGINES: [(&str, &str); 18] = [
    // Boats first: their labels may hold other kinds' words. The
    // playthroughs' start boat is a racing speedboat.
    ("jetski", "veh_boatjetski"),
    ("fishing|trawler", "veh_boatbigfishing"),
    ("cruiser|yacht", "veh_boatcruiser"),
    ("outboard|skiff", "veh_boatoutboard"),
    ("boat", "veh_boatracing"),
    ("helicopter", "veh_helicoptermedium"),
    ("hmmwv|humvee|valiant", "veh_largegascrappy"),
    ("m151|jeep", "veh_jeep"),
    ("amx", "veh_tankmed"),
    // The Stryker is the game's LAV III.
    ("stryker|lav", "veh_largedieselold"),
    ("m113|apc", "veh_tankdiesel"),
    ("tank", "veh_tankbig"),
    ("semi", "veh_semi"),
    ("bus", "veh_bus"),
    ("pickup|truck", "veh_8cylindertruck"),
    ("honda|crx", "veh_4cylinderold"),
    ("van", "veh_largegasnew"),
    ("", "veh_4cylindernew"),
];

/// The engine bank for a vehicle of `kind` named `label`, when its
/// template doesn't say.
pub fn engine_bank(kind: &str, label: &str) -> &'static str {
    let key = format!("{kind} {label}").to_lowercase();
    ENGINES
        .iter()
        .find(|(words, _)| words.is_empty() || words.split('|').any(|w| key.contains(w)))
        .map_or("veh_4cylindernew", |e| e.1)
}

/// How many engines the sound system tracks at once (from the 360 code:
/// the pool 0x8236A528 builds, which 0x82403758 draws on, is 64 strong).
pub const ENGINES_TRACKED: usize = 64;

/// A vehicle someone else drives, as its engine is heard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeardEngine {
    /// Tells it from the others (its place in the scene's list).
    pub id: usize,
    pub at: Vec3,
    /// Its sound set.
    pub set: u32,
    /// Speed and top speed, m/s.
    pub speed: f32,
    pub top: f32,
    /// Its engine's revs over its top (none for a tank), its sideways
    /// speed (m/s), the surface's class under it, whether it is heard
    /// braking ([`others_brake`]), and whether it rolls backwards: the
    /// rest of what the 360's wheeled engine controller fills
    /// ([`EngineInput`]), as for her own.
    pub revs: Option<f32>,
    pub slide: f32,
    pub surface: f32,
    pub braking: bool,
    pub reversing: bool,
    /// No wheel on the ground.
    pub airborne: bool,
    /// Its engine's gain over its cue's (1 but for a semi:
    /// [`crate::config::EnhancedConfig::semi_engine_gain`]).
    pub gain: f32,
}

impl HeardEngine {
    /// The values its engine cue's curves read (see
    /// [`Sound::others_engines`]). The load (its eased throttle) is left
    /// out, its curves passed over as before: the drivers' throttle is
    /// not to hand here.
    pub fn params(&self) -> Vec<(u32, f32)> {
        use m2_engine::audio::{
            PARAM_AIR, PARAM_BRAKE, PARAM_REVERSE, PARAM_REVS, PARAM_SLIDE, PARAM_SPEED,
            PARAM_SURFACE,
        };
        let top = self.top.max(1.0);
        let mut p = vec![
            (PARAM_SPEED, (self.speed.abs() / top).min(1.0)),
            (PARAM_SLIDE, (self.slide.abs() * 2.5 / top).min(1.0)),
            (PARAM_SURFACE, self.surface),
            (PARAM_BRAKE, f32::from(self.braking)),
            (PARAM_REVERSE, f32::from(self.reversing)),
            (PARAM_AIR, f32::from(self.airborne)),
        ];
        if let Some(r) = self.revs {
            p.push((PARAM_REVS, r));
        }
        p
    }
}

/// Whether a vehicle someone else drives is heard braking.
///
/// From the 360 code: a wheeled vehicle's controller (0x823696E8) sets
/// its cues' brake to 0 unless the player drives it (its +0x1C, set by
/// 0x82368E50 from what 0x8236DF48 passes), so no wheeled vehicle in
/// traffic ever squeals as it brakes; the tracked one's (0x82369518) goes
/// by the brake whoever drives.
pub fn others_brake(tracked: bool, braking: bool) -> bool {
    tracked && braking
}

/// The engine of the vehicle being driven, as the game sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineInput {
    /// The name hash of its sound bank (`veh_jeep`).
    pub bank: u32,
    /// Its sound set (0: none), whose `Sounds` rows give its engine's
    /// start and stop ([`engine_cues`]).
    pub set: u32,
    /// Speed and top speed, m/s.
    pub speed: f32,
    pub top: f32,
    /// The driver's throttle, -1 (reverse) to 1.
    pub throttle: f32,
    /// The horn held.
    pub horn: bool,
    /// Heard with a lorry's horn rather than a car's where its bank holds
    /// none of its own ([`load_horns`]).
    pub heavy: bool,
    /// The engine's revs over its top revs, where a gearbox gives them.
    pub revs: Option<f32>,
    /// Sideways speed, m/s, what it stands on ([`surface::tyre_class`]
    /// of it), and whether it brakes.
    ///
    /// [`surface::tyre_class`]: m2_engine::surface::tyre_class
    pub slide: f32,
    pub surface: f32,
    pub braking: bool,
    /// Its sound gearbox's `LoadTransitionTime`, seconds, where its set
    /// has one ([`m2_engine::sound_gears::ease_load`]).
    pub load_time: Option<f32>,
    /// No wheel on the ground; and whether it goes on wheels, rather than
    /// tracks or water ([`m2_engine::sound_gears::DriveSounds`]).
    pub airborne: bool,
    pub wheeled: bool,
    /// Its engine's gain over its cue's (1 but for a semi:
    /// [`crate::config::EnhancedConfig::semi_engine_gain`]).
    pub gain: f32,
}

impl EngineInput {
    /// Standing, its engine running, on a surface of no class.
    pub fn standing(bank: u32, set: u32, top: f32) -> Self {
        Self {
            bank,
            set,
            speed: 0.0,
            top,
            throttle: 0.0,
            horn: false,
            heavy: false,
            revs: None,
            slide: 0.0,
            surface: 0.0,
            braking: false,
            load_time: None,
            airborne: false,
            wheeled: false,
            gain: 1.0,
        }
    }

    /// What vehicle `id` of `p`, whose set has sound gearbox `gears`, does
    /// now.
    pub fn moved(
        &mut self,
        p: &m2_engine::Physics,
        id: m2_engine::VehicleId,
        gears: Option<&m2_engine::sound_gears::SoundGearbox>,
    ) {
        // Over the sound gearbox's top revs (`UpExitRPM`, 0x823696E8),
        // else its `GearMaxRPM` default of 8000. The rpm itself is the
        // physics gearbox's, not the 360's sound-side simulation
        // (0x82368080, not implemented).
        let top_rpm = gears
            .map(|g| g.max_rpm)
            .filter(|&r| r > 0.0)
            .unwrap_or(8000.0);
        self.speed = p.vehicle_rolling(id);
        self.revs = p.vehicle_gear(id).map(|(_, rpm)| (rpm / top_rpm).min(1.0));
        self.braking = p.vehicle_braking(id);
        self.wheeled = p.vehicle_gear(id).is_some();
        self.airborne = self.wheeled && p.vehicle_grounded(id, true) == Some(false);
        if let Some(at) = p.vehicle_transform(id) {
            self.slide = p.vehicle_velocity(id).dot(at.x_axis.truncate());
            self.surface = m2_engine::surface::tyre_class(p.vehicle_ground(id, 5.0));
        }
    }

    /// The values every one of its cues' curves read, with its eased
    /// `load` and what comes and goes with the driving (`drive`), as the
    /// 360's wheeled controller sends them all to each (0x82368EE0,
    /// 0x82369BE0).
    pub fn params(
        &self,
        load: f32,
        drive: &m2_engine::sound_gears::DriveSounds,
    ) -> Vec<(u32, f32)> {
        use m2_engine::audio::{
            PARAM_AIR, PARAM_BRAKE, PARAM_GEAR, PARAM_LAUNCH, PARAM_LOAD, PARAM_REVERSE,
            PARAM_REVS, PARAM_SLIDE, PARAM_SPEED, PARAM_SURFACE,
        };
        let top = self.top.max(1.0);
        vec![
            (PARAM_SPEED, (self.speed.abs() / top).min(1.0)),
            (PARAM_LOAD, load),
            (PARAM_REVS, self.revs.unwrap_or(0.0)),
            // Moving backwards, whatever the throttle (0x823696E8: the
            // controller's +0x14 is 1 while the speed is below 0).
            (PARAM_REVERSE, f32::from(self.speed < 0.0)),
            (PARAM_SLIDE, (self.slide.abs() * 2.5 / top).min(1.0)),
            (PARAM_SURFACE, self.surface),
            (PARAM_BRAKE, f32::from(self.braking)),
            (PARAM_GEAR, 0.0),
            (PARAM_AIR, drive.air()),
            (PARAM_LAUNCH, drive.launch()),
        ]
    }
}

/// The resident bank's horns: a car's, then a lorry's.
type SpareHorns = [Option<SoundBuffer>; 2];

/// How loud a horn is, as the engine is [`ENGINE_GAIN`] (invented).
const HORN_GAIN: f32 = 0.6;

/// The two horns the resident bank holds (`resident_P000_Q3`, always
/// loaded), a car's and a lorry's: the same two recordings the banks that
/// have a horn hold ([`m2_engine::audio::HORN_FRAMES`], in that order), so
/// a vehicle whose own bank has none (a tank's, a boat's, an old car's) is
/// heard with one of these (from samples; which one, by
/// [`EngineInput::heavy`], is invented).
pub fn load_horns(install: &Install) -> SpareHorns {
    let library = install.open_world().and_then(|mut source| {
        SoundLibrary::load_hashes(&mut source, &[m2_assets::name_hash("resident")])
    });
    let library = match library {
        Ok(l) => l,
        Err(e) => {
            eprintln!("sound: no resident horns ({e})");
            return [None, None];
        }
    };
    let sounds = library.bank("resident");
    let horns = m2_engine::audio::HORN_FRAMES.map(|frames| {
        sounds
            .iter()
            .find(|s| s.frames() == frames && s.is_tone())
            .cloned()
    });
    let hash = |h: &Option<SoundBuffer>| h.as_ref().map(|s| format!("{:08x}", s.hash));
    eprintln!(
        "sound: resident horns: car {:?}, lorry {:?}",
        hash(&horns[0]),
        hash(&horns[1])
    );
    horns
}

/// The cues vehicle sound set `set` plays as its engine starts and as it
/// stops: its `Sounds` rows for
/// [`ENGINE_START_EVENT`](m2_engine::spawn_sound::ENGINE_START_EVENT) and
/// [`ENGINE_OFF_EVENT`](m2_engine::spawn_sound::ENGINE_OFF_EVENT) with
/// the wildcard `Param`, as the sound system starts them as the player
/// gets in to drive and out (0x82367800, 0x82367E30). Where a set has
/// none, or its cue finds no sound, the bank's own start or stop plays
/// (from samples, by name; none where the bank names none).
pub fn engine_cues(cues: &GunCues, set: u32) -> (Option<u32>, Option<u32>) {
    if set == 0 {
        return (None, None);
    }
    (
        cues.cue_of(set, m2_engine::spawn_sound::ENGINE_START_EVENT),
        cues.cue_of(set, m2_engine::spawn_sound::ENGINE_OFF_EVENT),
    )
}

/// The cue vehicle sound set `set` sounds its horn with: its `Sounds` row
/// for [`HORN_EVENT`](m2_engine::spawn_sound::HORN_EVENT). Where it has
/// none, or its cue finds no sound, the bank's horn or a resident one
/// sounds ([`load_horns`]).
pub fn horn_cue(cues: &GunCues, set: u32) -> Option<u32> {
    (set != 0)
        .then(|| cues.cue_of(set, m2_engine::spawn_sound::HORN_EVENT))
        .flatten()
}

/// An engine cue, read on a thread.
type EngineCueLoad = (u32, Option<EngineCue>);

/// A bank's engine sounds, read on a thread.
type EngineLoad = (u32, Option<EngineSounds>);

/// A track of a cue playing: its voice, and what its start drew its gain
/// and rate to be scaled by ([`m2_engine::audio::EngineTrack::started`]).
type Drawn = (VoiceId, f32, f32);

/// A sound of a vehicle's driving that comes and goes (its engine
/// pulling, let go, its tyres pulling away), its cue moved by the
/// vehicle's values as it plays, as its engine's is.
#[derive(Debug)]
struct Moving {
    /// The `Sounds` event it answers, and its cue.
    event: u32,
    key: u32,
    /// The cue once read, and a voice per track once that has started.
    /// Until it is read its time stands still.
    cue: Option<(Arc<EngineCue>, Vec<Option<Drawn>>)>,
    time: f32,
}

impl Moving {
    fn voices(&self) -> impl Iterator<Item = VoiceId> + '_ {
        let tracks = self.cue.iter().flat_map(|(_, v)| v);
        tracks.flatten().map(|v| v.0)
    }
}

/// An engine running: its sounds, a voice per loop, and how hard it runs.
#[derive(Debug)]
struct Engine {
    /// Its set's tyre cue, once read, with a voice per track.
    tyres: Option<(Arc<EngineCue>, Vec<Drawn>)>,
    tyre_key: Option<u32>,
    /// Its set's engine cue, played in place of the bank's loops.
    cue: Option<Arc<EngineCue>>,
    /// The load, eased at its set's `LoadTransitionTime` (from the 360
    /// code, [`m2_engine::sound_gears::ease_load`]); without a gearbox at
    /// [`ENGINE_EASE`] (invented).
    load: f32,
    bank: u32,
    /// Its vehicle's sound set (0: none).
    set: u32,
    sounds: Arc<EngineSounds>,
    voices: Vec<Drawn>,
    /// What the driving starts and stops, and what of it plays.
    drive: m2_engine::sound_gears::DriveSounds,
    moving: Vec<Moving>,
    /// 0 idling to 1 flat out, eased.
    rpm: f32,
    /// Seconds since it started.
    running: f32,
}

/// The events of a vehicle's driving
/// ([`m2_engine::sound_gears::DriveSounds`]).
const DRIVE_EVENTS: [u32; 4] = {
    use m2_engine::spawn_sound as s;
    [
        s::THROTTLE_ON_EVENT,
        s::THROTTLE_OFF_EVENT,
        s::LAUNCH_LOOP_EVENT,
        s::LAUNCH_END_EVENT,
    ]
};

/// Told apart from a key in [`GameAudio::key_asked`]: an engine cue's read.
const ENGINE_CUE_ASKED: u32 = 0x5a5a_5a5a;

/// How loud the engine is, and how long its loops take to come in (under
/// the start sound, if it has one).
const ENGINE_GAIN: f32 = 0.45;
const ENGINE_FADE_IN: f32 = 0.6;
/// How quickly the engine's revs follow speed and throttle, per second.
const ENGINE_EASE: f32 = 3.0;
/// The most a loop is pitched from as recorded.
const ENGINE_BEND: (f32, f32) = (0.7, 1.45);

impl Engine {
    /// Each loop's gain and pitch with the engine at `rpm`.
    fn mix(sounds: &EngineSounds, rpm: f32) -> Vec<(f32, f32)> {
        let n = sounds.loops.len();
        if n == 1 {
            let (idle, top) = sounds.heard.unwrap_or((0.8, 1.5));
            return vec![(1.0, idle + (top - idle) * rpm)];
        }
        let at = rpm.clamp(0.0, 1.0) * (n - 1) as f32;
        let k = (at.floor() as usize).min(n - 2);
        let t = at - k as f32;
        // Measured pitches, if every loop has one and they rise sensibly:
        // the engine's note runs smoothly from the lowest loop's to the
        // highest's and each loop is pitched to it.
        let pitches: Option<Vec<f32>> = sounds.loops.iter().map(|l| l.1).collect();
        let rising = pitches.as_ref().filter(|p| {
            p.windows(2)
                .all(|w| (1.05..=3.0).contains(&(w[1] / w[0].max(1.0))))
        });
        (0..n)
            .map(|j| {
                let gain = if j == k {
                    (t * std::f32::consts::FRAC_PI_2).cos()
                } else if j == k + 1 {
                    (t * std::f32::consts::FRAC_PI_2).sin()
                } else {
                    0.0
                };
                let pitch = match rising {
                    Some(p) => {
                        // The note between the two loops either side.
                        let (lo, hi) = (p[k], p[k + 1]);
                        lo * (hi / lo).powf(t) / p[j]
                    }
                    None => 1.0 + (at - j as f32) * 0.25,
                };
                (gain, pitch.clamp(ENGINE_BEND.0, ENGINE_BEND.1))
            })
            .collect()
    }
}

/// The bank a helicopter's rotors are heard from, how loud its blades
/// and its turbine are, and how far off they carry.
const ROTOR_BANK: &str = "veh_helicoptermedium";
const ROTOR_GAIN: f32 = 0.8;
const ROTOR_WHINE: f32 = 0.3;
const ROTOR_FALLOFF: Falloff = Falloff {
    near: 20.0,
    far: 800.0,
    exponent: None,
};

/// A tank's main gun: the loudest of its bank's sounds 0.4 to 4 s long.
fn tank_gun(library: &SoundLibrary) -> Option<SoundBuffer> {
    pick(library, "wpn_tankgun", |s| {
        (0.4..=4.0).contains(&s.seconds())
    })
    .inspect(|s| eprintln!("sound: tank gun {:08x} ({:.2} s)", s.hash, s.seconds()))
}

/// Reads and logs which sound a tank's gun plays (for the drive test,
/// whose picture has no sound).
pub fn log_tank_gun(install: &Install) {
    let library = install
        .open_world()
        .and_then(|mut source| SoundLibrary::load(&mut source, &["wpn_tankgun"]));
    match library {
        Ok(l) => {
            if tank_gun(&l).is_none() {
                eprintln!("sound: no tank gun shot in wpn_tankgun");
            }
        }
        Err(e) => eprintln!("sound: no tank gun ({e})"),
    }
}

/// What a blast is heard as, by its template's `SoundEffect`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlastHeard {
    /// The cue its sound set plays as it comes into being.
    Cue(u32),
    /// Nothing: its record plays nothing then (no set, another mode, or
    /// the chance missed).
    Silent,
    /// The data doesn't say: no record, or a set with no `Sounds` row
    /// for the event (5 sets, 10 of the 59 blast templates).
    Unknown,
}

/// What a blast whose template's `SoundEffect` is `spawn` plays, for a
/// draw of `draw` in [0, 1): from the 360 code (0x82403758), its sound
/// set's cue for [`CREATE_EVENT`](m2_engine::spawn_sound::CREATE_EVENT)
/// with the wildcard `Param`.
pub fn blast_heard(
    spawn: Option<&m2_engine::spawn_sound::SpawnSound>,
    cues: &GunCues,
    draw: f32,
) -> BlastHeard {
    let Some(spawn) = spawn else {
        return BlastHeard::Unknown;
    };
    let Some(set) = spawn.on_create(draw) else {
        return BlastHeard::Silent;
    };
    cues.cue_of(set, m2_engine::spawn_sound::CREATE_EVENT)
        .map_or(BlastHeard::Unknown, BlastHeard::Cue)
}

/// The template id of blast `b`: its own, or the template so named.
fn blast_template(db: &m2_engine::world::Templates, b: Blasted) -> Option<u32> {
    match b {
        Blasted::Id(id) => Some(id),
        Blasted::Named(name) => db
            .names
            .iter()
            .filter(|(_, n)| n.as_str() == name)
            .map(|(&id, _)| id)
            .min(),
    }
}

/// Sounds read from the banks: the fight's and the ambient one-shots.
type BankSounds = ([Option<SoundBuffer>; 6], [Vec<SoundBuffer>; 2]);

/// A building coming down (a mission's gate the bomb brings down): the
/// rumble of the building destruction bank (`bulding_destruct`, the
/// game's spelling), `sfx_dest_dist_rumble_genericd`, found by its name's
/// hash with its bank's debris sounds (`sfx_debris_distant_hut_mid_03a`
/// and `_03b`). The gate's own script names its sounds through emitters
/// not yet read.
const COLLAPSE_SOUND: u32 = 0x9204_a89a;

/// How many of the fight's sounds the banks have, read as play reads
/// them (each logs what it picked, the collapse's rumble among them): a
/// check for headless runs, which play no sound.
pub fn fight_sounds_found(install: &Install) -> usize {
    bank_sounds(install).0.iter().flatten().count()
}

/// The fight's sounds and the ambient one-shots.
fn bank_sounds(install: &Install) -> BankSounds {
    let library = install.open_world().and_then(|mut source| {
        SoundLibrary::load(
            &mut source,
            &[
                "wpn_assaultrifle",
                "wpn_rpg",
                "support_artillery",
                "wpn_tankgun",
                "wpn_grenadelauncher",
                "amb_citymed",
                "amb_jungle",
                "bulding_destruct",
            ],
        )
    });
    match library {
        Ok(l) => {
            let short = |bank: &str| -> Vec<SoundBuffer> {
                l.bank(bank)
                    .iter()
                    .filter(|s| s.frames() > 0 && s.seconds() <= AMBIENT_LONGEST)
                    .cloned()
                    .collect()
            };
            (
                [
                    pick(&l, "wpn_assaultrifle", |s| {
                        s.channels == 1 && s.seconds() < 0.6
                    }),
                    pick(&l, "wpn_rpg", |s| s.seconds() < 1.5),
                    pick(&l, "support_artillery", |s| {
                        s.channels == 1 && (1.5..=3.0).contains(&s.seconds())
                    }),
                    tank_gun(&l),
                    // The launcher's thump: its loudest short sound.
                    pick(&l, "wpn_grenadelauncher", |s| s.seconds() < 1.2).inspect(|s| {
                        eprintln!(
                            "sound: grenade launcher {:08x} ({:.2} s)",
                            s.hash,
                            s.seconds()
                        )
                    }),
                    pick(&l, "bulding_destruct", |s| s.hash == COLLAPSE_SOUND).inspect(|s| {
                        eprintln!("sound: collapse {:08x} ({:.2} s)", s.hash, s.seconds())
                    }),
                ],
                [short("amb_citymed"), short("amb_jungle")],
            )
        }
        Err(e) => {
            eprintln!("sound: no weapon or ambient sounds ({e})");
            Default::default()
        }
    }
}

/// Every engine bank, to name a template's bank (a name hash) in logs.
const ENGINE_BANKS: [&str; 30] = [
    "veh_boatbigfishing",
    "veh_boatoutboard",
    "veh_boatoutboard2",
    "veh_boatrib",
    "veh_boatcruiser",
    "veh_boatracing",
    "veh_boatjetski",
    "veh_boatcrappy",
    "veh_semi",
    "veh_bus",
    "veh_jeep",
    "veh_tankbig",
    "veh_tankmed",
    "veh_tanksmall",
    "veh_tankdiesel",
    "veh_8cylinderold",
    "veh_8cylinderold_cobra",
    "veh_8cylindertruck",
    "veh_8cylindernew",
    "veh_8cylinderluxury",
    "veh_8cylinderjapanese",
    "veh_4cylindernew",
    "veh_4cylinderold",
    "veh_4cylinderracing",
    "veh_largedieselnew",
    "veh_largedieselold",
    "veh_largegasnew",
    "veh_largegasold",
    "veh_largegascrappy",
    "veh_helicoptermedium",
];

/// The engine bank whose name hashes to `hash`.
pub fn bank_name(hash: u32) -> Option<&'static str> {
    ENGINE_BANKS
        .iter()
        .copied()
        .find(|n| m2_assets::name_hash(n) == hash)
}

/// Reads bank `bank`'s engine sounds (from an install's world archive),
/// and logs what it picked.
pub fn load_engine(install: &Install, bank: u32) -> Option<EngineSounds> {
    let library = install
        .open_world()
        .and_then(|mut source| SoundLibrary::load_hashes(&mut source, &[bank]));
    let library = match library {
        Ok(l) => l,
        Err(e) => {
            eprintln!("engine: bank {bank:08x}: {e}");
            return None;
        }
    };
    let Some((name, sounds)) = library.bank_hash(bank) else {
        eprintln!("engine: no bank {bank:08x}");
        return None;
    };
    let picked = EngineSounds::pick(name, sounds);
    let loops: Vec<String> = picked
        .loops
        .iter()
        .map(|(s, f)| {
            format!(
                "{:08x} {:.2} s {}",
                s.hash,
                s.seconds(),
                f.map_or("no pitch".to_owned(), |f| format!("{f:.0} Hz"))
            )
        })
        .collect();
    eprintln!(
        "engine: {name}, {} sounds: {} loops{} [{}], start {}, stop {}",
        sounds.len(),
        picked.loops.len(),
        if picked.named {
            " by name"
        } else if picked.heard.is_some() {
            " as heard in a playthrough"
        } else {
            " measured"
        },
        loops.join(", "),
        picked.start.is_some(),
        picked.stop.is_some()
    );
    (!picked.loops.is_empty()).then_some(picked)
}

/// A finished decode: which kind of stream, and its samples.
type Decoded = (&'static str, SoundBuffer);

/// A start of voice stream `stream` alone, at `volume`.
fn stream_start(stream: u32, volume: f32) -> CueStart {
    CueStart {
        parts: vec![Part {
            bank: None,
            sound: stream,
            start: 0.0,
            level: 1.0,
        }],
        volume,
        min_distance: 0.0,
        max_distance: 0.0,
        positional: false,
        named_by: NamedBy::Record,
        table: 0,
    }
}

/// How far a voice cue's start carries.
fn line_falloff(start: &CueStart) -> Falloff {
    let near = start.min_distance;
    Falloff {
        near: near.max(1.0),
        far: start.max_distance.max(near + 1.0),
        exponent: None,
    }
}

/// For the log: that a line was found otherwise than by a record of its
/// name.
fn named_how(start: &CueStart) -> String {
    match start.named_by {
        NamedBy::Record => String::new(),
        NamedBy::CueList => format!(", by the cue list of set {:08x}", start.table),
        NamedBy::Mix => format!(
            ", {} sounds mixed by set {:08x}",
            start.parts.len(),
            start.table
        ),
    }
}

impl GameAudio {
    /// Opens the output and, with an install, starts the ambience.
    pub fn start(install: Option<&Install>) -> Self {
        Self::start_with(AudioOut::start(), install)
    }

    /// As [`Self::start`], with no device: everything the game asks for
    /// is read, started and logged as in the window, and the mixer is run
    /// by [`Self::run_silent`] so that sounds end when they would. For
    /// the offscreen runs (`--screenshot --sound`), whose logs are how
    /// the sound is checked.
    pub fn silent(install: Option<&Install>) -> Self {
        eprintln!("sound: offscreen, mixed silently");
        Self::start_with(AudioOut::silent(), install)
    }

    /// Mixes `seconds` of sound into nothing: what the device would have
    /// pulled ([`Self::silent`]).
    pub fn run_silent(&mut self, seconds: f32) {
        let rate = self.out.with(|m| m.rate());
        let frames = (seconds * rate as f32).round() as usize;
        self.silent_buffer.resize(frames * 2, 0.0);
        let mut buffer = std::mem::take(&mut self.silent_buffer);
        self.out.with(|m| m.mix(&mut buffer));
        self.silent_buffer = buffer;
    }

    /// Each sound playing, by its hash, its gain and its rate.
    pub fn playing(&self) -> Vec<(u32, f32, f32)> {
        self.out.with(|m| m.playing())
    }

    /// The cue set `set` has for `event`.
    pub fn cue_of(&self, set: u32, event: u32) -> Option<u32> {
        (set != 0)
            .then(|| self.gun_cues.cue_of(set, event))
            .flatten()
    }

    /// Whether the engine of bank `bank` and set `set` runs with every cue
    /// asked for it read, or has nothing to run on.
    pub fn engine_read(&self, bank: u32, set: u32) -> bool {
        use m2_engine::spawn_sound as s;
        if self.engine.is_none()
            && self.silent.contains(&bank)
            && self.cue_of(set, s::ENGINE_LOOP_EVENT).is_none()
        {
            return true;
        }
        let asked = [
            s::ENGINE_LOOP_EVENT,
            s::TYRE_LOOP_EVENT,
            s::THROTTLE_ON_EVENT,
        ];
        self.engine.as_ref().is_some_and(|e| e.set == set)
            && asked.iter().all(|&event| {
                self.cue_of(set, event).is_none_or(|key| {
                    self.engine_cues.contains_key(&key)
                        || !self.key_asked.contains(&(key ^ ENGINE_CUE_ASKED))
                })
            })
    }

    fn start_with(out: AudioOut, install: Option<&Install>) -> Self {
        let streams = install.and_then(|install| {
            let loaded = install
                .open_world()
                .and_then(|mut source| Streams::load(install, &mut source));
            match loaded {
                Ok(s) => Some(Arc::new(s)),
                Err(e) => {
                    eprintln!("sound: no music or ambience ({e})");
                    None
                }
            }
        });
        let (fight, ambient) = install.map(bank_sounds).unwrap_or_default();
        // The recorded ambience (ambience.pws) isn't played: which of its
        // tracks is which place is not known, and the first is a tank
        // rolling by. The banks' short sounds stand in, as in the viewer.
        let mut audio = Self {
            out,
            streams,
            decks: Default::default(),
            music: [None; 2],
            deck_buffers: [None, None],
            deck_start: [None; 2],
            deck_looped: [false; 2],
            music_ended: false,
            decks_at: None,
            music_wanted: None,
            music_place: None,
            next_track: 0,
            decoded: channel(),
            fight,
            ambient,
            engines: HashMap::new(),
            engine_loads: channel(),
            install: install.cloned(),
            engine: None,
            engine_cues: HashMap::new(),
            engine_cue_loads: std::sync::mpsc::channel(),
            horn: None,
            spare_horns: None,
            horns_loading: install.map(|install| {
                let install = install.clone();
                let (tx, rx) = channel();
                std::thread::spawn(move || drop(tx.send(load_horns(&install))));
                rx
            }),
            rotors: HashMap::new(),
            flybys: HashMap::new(),
            silent_buffer: Vec::new(),
            listener_locked: false,
            others: HashMap::new(),
            drives_heard: HashSet::new(),
            silent: HashSet::new(),
            ambient_wait: 3.0,
            zone_sounds: None,
            zone_loading: install.map(|install| {
                let install = install.clone();
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let zone = ZoneSounds::load(&install);
                    match &zone {
                        Some(z) => eprintln!(
                            "ambience: table of {} cues and {} mixes, {} banks, {} sounds",
                            z.table.cues.len(),
                            z.table.mixes.len(),
                            z.banks.len(),
                            z.banks.values().map(Vec::len).sum::<usize>()
                        ),
                        None => {
                            eprintln!("ambience: no ambience cue table; town and jungle sounds")
                        }
                    }
                    let _ = tx.send(zone);
                });
                rx
            }),
            zone_cue: None,
            ambiences: AmbienceStack::new(),
            ambience_regions: Inside::default(),
            zone: None,
            zone_fades: Vec::new(),
            seed: 0x9e37_79b9_7f4a_7c15,
            voices: None,
            voices_loading: install.map(|install| {
                let install = install.clone();
                let (tx, rx) = channel();
                std::thread::spawn(move || match Voices::load(&install) {
                    Ok(v) => {
                        eprintln!(
                            "voices: {} sets, {} lines",
                            v.sets.len(),
                            v.index.streams.len()
                        );
                        let _ = tx.send(v);
                    }
                    Err(e) => eprintln!("voices: {e}"),
                });
                rx
            }),
            said: channel(),
            voice_banks: HashMap::new(),
            voice_banks_loading: channel(),
            lines: HashMap::new(),
            ui_playing: HashMap::new(),
            hushed: HashSet::new(),
            speaking: Vec::new(),
            chatter: Default::default(),
            bark_waits: Default::default(),
            line_waits: Default::default(),
            talkers: Default::default(),
            lines_ended: Vec::new(),
            picks_told: Default::default(),
            hero: Hero::default(),
            hero_chatter: None,
            hero_waits: HashMap::new(),
            hero_chatter_of: None,
            quiet_until: Instant::now(),
            unsaid: None,
            clip_sounds: None,
            clip_sounds_loading: install.map(|install| {
                let install = install.clone();
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let sounds = ClipSounds::load(&install);
                    eprintln!("clip sounds: {} foley sounds", sounds.len());
                    let _ = tx.send(sounds);
                });
                rx
            }),
            ui: None,
            ui_loading: install.map(|install| {
                let install = install.clone();
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let ui = UiSounds::load(&install);
                    eprintln!(
                        "ui sounds: {} cues, {} sounds; front end's: {} cues, {} sounds; music: {} cues",
                        ui.cues.as_ref().map_or(0, |c| c.cues.len()),
                        ui.sounds.len(),
                        ui.shell_cues.as_ref().map_or(0, |c| c.cues.len()),
                        ui.shell_sounds.len(),
                        ui.music.as_ref().map_or(0, |c| c.cues.len())
                    );
                    let _ = tx.send(ui);
                });
                rx
            }),
            keys: HashMap::new(),
            burning: HashMap::new(),
            fire_watch: None,
            created_waiting: Vec::new(),
            voice_memory: HashMap::new(),
            lines_sought: HashSet::new(),
            on_objects: HashMap::new(),
            alarms_raised: Vec::new(),
            key_loads: channel(),
            key_asked: HashSet::new(),
            key_tables: Arc::default(),
            key_waiting: Vec::new(),
            ui_key_waiting: Vec::new(),
            sound_table: install
                .and_then(|install| install.open_world().ok())
                .and_then(|mut source| {
                    m2_engine::sound_table::SoundTable::from_source(&mut source).ok()
                })
                .unwrap_or_default(),
            gun_cues: install.map_or_else(GunCues::default, |install| {
                match GunCues::read(install) {
                    Ok(c) => {
                        eprintln!(
                            "sound: Sounds table: {} gun sound sets fire, {} as others, {} with \
                             variants by shooter, {} reload",
                            c.sets_with(m2_engine::gun_sounds::FIRE),
                            c.sets_with(m2_engine::gun_sounds::FIRE_NPC),
                            c.varied(),
                            c.reloading()
                        );
                        c
                    }
                    Err(e) => {
                        eprintln!("sound: no Sounds table ({e}): every gun fires the rifle's shot");
                        GunCues::default()
                    }
                }
            }),
            shots_heard: HashSet::new(),
            one_shots: Default::default(),
            break_shots: Default::default(),
            blast_watch: None,
            cue_refs: m2_engine::sound_limits::CueRefs::new(),
            shot_voices: HashMap::new(),
            variations: Default::default(),
            variations_heard: HashSet::new(),
            limited: (0, 0),
            punches: HashMap::new(),
            shots: (0, 0),
            launches: (0, 0),
            blasts_heard: [0; 3],
            created_heard: [0; 3],
            objects_heard: [0; 2],
            blasts_primed: false,
            spins: Vec::new(),
        };
        audio.prime_guns();
        audio
    }

    /// Starts reading every gun's firing cues ([`GunCues::firing_cues`]) on
    /// one thread, so that a gun's first shot plays its own cue rather than
    /// the rifle's standing in while the cue is read (playtest 5: the
    /// shotgun's and the assault rifle's first shots "almost silent").
    fn prime_guns(&mut self) {
        let Some(install) = self.install.clone() else {
            return;
        };
        let keys: Vec<u32> = self
            .gun_cues
            .firing_cues()
            .into_iter()
            .filter(|&k| self.key_asked.insert(k))
            .collect();
        if keys.is_empty() {
            return;
        }
        let tx = self.key_loads.0.clone();
        let tables = self.key_tables.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let Ok(mut source) = install.open_world() else {
                return;
            };
            let tables = held_tables(&tables, &mut source);
            let (mut found, mut bytes) = (0, 0);
            let mut missing = Vec::new();
            for &key in &keys {
                let sounds = KeySounds::resolve(&mut source, &tables, key);
                if let Some(k) = &sounds {
                    found += 1;
                    bytes += k
                        .sounds
                        .iter()
                        .map(|(s, _)| s.samples.len() * 2)
                        .sum::<usize>();
                } else {
                    missing.push(format!("{key:08x}"));
                }
                drop(tx.send((key, sounds)));
            }
            eprintln!(
                "sound: read {found} of {} gun firing cues ahead ({:.1} MB) in {:.2} s; none for [{}]",
                keys.len(),
                bytes as f32 / 1e6,
                started.elapsed().as_secs_f32(),
                missing.join(", ")
            );
        });
    }

    fn ui_loaded(&mut self) {
        if let Some(rx) = &self.ui_loading
            && let Ok(u) = rx.try_recv()
        {
            self.ui = Some(u);
            self.ui_loading = None;
        }
    }

    /// Runs the world's placed sounds through the scripts' reverb preset
    /// (the bootstrap's `CITY_KG_LIGHT_REFLECTIONS`), or none.
    pub fn set_reverb(&mut self, preset: Option<m2_engine::reverb::ReverbPreset>) {
        match &preset {
            Some(p) => eprintln!(
                "sound: reverb {} (room {} mB, decay {} s, reflections {} mB at {} s, \
                 reverb {} mB {} s later)",
                p.name,
                p.room,
                p.decay_time,
                p.reflections,
                p.reflections_delay,
                p.reverb,
                p.reverb_delay
            ),
            None => eprintln!("sound: reverb off"),
        }
        self.out.with(|m| m.set_reverb(preset));
    }

    /// Plays the scripts' music cue `cue` (`mu_fac_pmc_explore_01`) in
    /// place of what plays, looped unless it is a one-shot (a fanfare);
    /// `None` stops the music.
    pub fn music_cue(&mut self, cue: Option<&str>) {
        self.music_cue_at(cue, None);
    }

    /// [`Self::music_cue`], played from `at` (a radio's place and reach)
    /// when given: full within a quarter of its reach, fading to silence at
    /// it, and panned. Invented: the curve (the game's radio emitter is not
    /// read); flat at full level, the radios drowned everything near them.
    pub fn music_cue_at(&mut self, cue: Option<&str>, at: Option<(Vec3, f32)>) {
        self.ui_loaded();
        self.music_place = at;
        // A cue the music's table doesn't have leaves what plays playing.
        let found = cue.map(|c| (c, self.ui.as_ref().and_then(|u| u.music(c))));
        if let Some((cue, None)) = found {
            eprintln!("music: {cue} not found, what plays goes on");
            return;
        }
        let Some((cue, Some((stream, looped)))) = found else {
            self.stop_music();
            eprintln!("music: stopped");
            return;
        };
        let Some(hash) = self
            .streams
            .as_ref()
            .and_then(|s| s.music.streams.get(stream))
            .map(|s| s.hash)
        else {
            return;
        };
        if self.change_music(hash, looped) {
            eprintln!(
                "music: {cue}, stream {stream}{}",
                if looped { ", looped" } else { "" }
            );
            self.decode("music", stream);
        } else {
            eprintln!("music: {cue} not taken, both decks busy (as the 360's switch)");
        }
    }

    /// Stops both decks at once.
    fn stop_music(&mut self) {
        for k in 0..2 {
            if let Some(id) = self.music[k].take() {
                self.out.with(|m| m.stop(id));
            }
        }
        self.decks = Default::default();
        self.deck_buffers = [None, None];
        self.deck_start = [None; 2];
        self.music_wanted = None;
    }

    /// Asks the decks for stream `hash` (0x8282F230): false when both are
    /// busy and the change is not taken.
    fn change_music(&mut self, hash: u32, looped: bool) -> bool {
        let positions = self.deck_positions();
        let markers = self.streams.as_ref().and_then(|s| s.markers.as_ref());
        let actions = self.decks.switch(hash, false, positions, markers);
        if actions.is_empty() {
            return false;
        }
        if let Some(k) = (0..2).find(|&k| self.decks.decks[k].stream == Some(hash)) {
            self.deck_looped[k] = looped;
        }
        self.music_wanted = Some((hash, looped));
        self.apply_music(actions);
        true
    }

    /// Each deck's play position now.
    fn deck_positions(&mut self) -> [f32; 2] {
        let voices = self.music;
        self.out
            .with(|m| voices.map(|v| v.and_then(|v| m.play_position(v)).unwrap_or(0.0)))
    }

    /// Plays what the decks ask for on the mixer.
    fn apply_music(&mut self, actions: Vec<m2_engine::music_decks::Action>) {
        use m2_engine::music_decks::Action;
        for a in actions {
            match a {
                Action::Load { deck, .. } => {
                    self.deck_buffers[deck] = None;
                    self.deck_start[deck] = None;
                }
                Action::Start { deck, at } => match self.deck_buffers[deck].clone() {
                    Some(buffer) => self.start_deck(deck, buffer, at),
                    None => self.deck_start[deck] = Some(at),
                },
                Action::Level { deck, level } => {
                    if let Some(id) = self.music[deck] {
                        self.out.with(|m| m.set_gain(id, MUSIC_GAIN * level));
                    }
                }
                Action::Stop { deck } => {
                    if let Some(id) = self.music[deck].take() {
                        self.out.with(|m| m.stop(id));
                    }
                    self.deck_buffers[deck] = None;
                    self.deck_start[deck] = None;
                }
            }
        }
    }

    /// Plays `buffer` on `deck` from `at` seconds, silent (0x8282E3D0).
    fn start_deck(&mut self, deck: usize, buffer: SoundBuffer, at: f32) {
        let play = match self.music_place {
            Some((p, reach)) => Play::at(buffer, p).falloff(radio_falloff(reach)),
            None => Play::flat(buffer),
        }
        .gain(0.0)
        .category(Category::Music);
        let play = if self.deck_looped[deck] {
            play.looped()
        } else {
            play
        };
        if let Some(old) = self.music[deck].take() {
            self.out.with(|m| m.stop(old));
        }
        let id = self.out.with(|m| {
            let id = m.play(play);
            m.seek(id, at);
            id
        });
        self.music[deck] = Some(id);
        self.deck_start[deck] = None;
        eprintln!("music: deck {deck} in at {at:.2} s");
    }

    /// Steps the decks (0x8282E6C8).
    fn step_music(&mut self) {
        let now = Instant::now();
        let dt = self
            .decks_at
            .replace(now)
            .map_or(0.0, |t| (now - t).as_secs_f32());
        let positions = self.deck_positions();
        let voices = self.music;
        let pending = self.deck_start;
        let waiting = self
            .decks
            .decks
            .map(|d| d.state == m2_engine::music_decks::State::Waiting);
        let mut playing = [false; 2];
        for k in 0..2 {
            playing[k] = match voices[k] {
                Some(v) => self.out.with(|m| m.is_playing(v)),
                // Its stream still decoding: still to come.
                None => pending[k].is_some() || waiting[k],
            };
        }
        let on = self.decks.decks.iter().any(|d| d.stream.is_some());
        let actions = self.decks.update(dt, positions, playing);
        self.apply_music(actions);
        self.music_ended |= on && self.decks.decks.iter().all(|d| d.stream.is_none());
    }

    /// Whether the music ran out since last asked: the last cue on the
    /// decks played to its end.
    pub fn take_music_ended(&mut self) -> bool {
        std::mem::take(&mut self.music_ended)
    }

    /// Plays the interface's sound cue `cue` (`ui_HUD_Objective_New`),
    /// flat.
    pub fn ui_sound(&mut self, cue: &str) {
        self.ui_loaded();
        match self.ui.as_ref().and_then(|u| u.find(cue)) {
            Some((buffer, volume, looped)) => {
                eprintln!(
                    "ui sound: {cue} ({:.2} s{})",
                    buffer.seconds(),
                    if looped { ", looped" } else { "" }
                );
                let mut play = Play::flat(buffer).gain(volume.clamp(0.0, 2.0)).ui();
                if looped {
                    play = play.looped();
                }
                let voice = self.out.with(|m| m.play(play));
                self.ui_started(cue, vec![voice]);
            }
            // Not the interface's: the 360's `Sound.CueSound` (0x82340F08)
            // queues any cue by its name hash to the sound system, which
            // finds it in whatever cue tables are loaded; here, the
            // world's ([`KeySounds::resolve`]), read on a thread.
            None => {
                let key = m2_assets::name_hash(cue);
                match self.keys.get(&key) {
                    Some(Some(found)) => {
                        let found = found.clone();
                        self.play_flat_key(cue, &found);
                    }
                    Some(None) => eprintln!("ui sound: {cue} not found"),
                    None => {
                        eprintln!("ui sound: {cue} not the interface's; reading the world's cues");
                        self.ask_key(key);
                        self.ui_key_waiting.push((cue.to_owned(), key));
                    }
                }
            }
        }
    }

    /// Interface sound `cue` plays as `voices` from now on. Started again,
    /// those before stop, as a cue plays once per emitter.
    fn ui_started(&mut self, cue: &str, voices: Vec<VoiceId>) {
        if let Some(old) = self.ui_playing.insert(cue.to_ascii_lowercase(), voices) {
            self.out.with(|m| old.into_iter().for_each(|v| m.stop(v)));
        }
    }

    /// Plays world cue `cue` (read as `found`) flat, as the interface's:
    /// one of its takes, at its volume, looped when its name says so
    /// ([`named_loop`]); a mix that plays on, by its tracks
    /// ([`Self::play_flat_tracks`]).
    fn play_flat_key(&mut self, cue: &str, found: &KeySounds) {
        if found.sounds.is_empty() {
            eprintln!("ui sound: {cue} not found");
            return;
        }
        if let Some(layers) = &found.layers {
            self.play_flat_tracks(cue, layers);
            return;
        }
        // By the cue record's mode ([`KeySounds::start`]).
        let pick = self.random();
        let Some(buffer) = found.start(pick).cloned() else {
            return;
        };
        let looped = named_loop(cue);
        eprintln!(
            "ui sound: {cue} ({:.2} s{}, the world's: {})",
            buffer.seconds(),
            if looped { ", looped" } else { "" },
            found.how
        );
        let mut play = Play::flat(buffer).gain(found.volume.clamp(0.0, 2.0)).ui();
        if looped {
            play = play.looped();
        }
        let voice = self.out.with(|m| m.play(play));
        self.ui_started(cue, vec![voice]);
    }

    /// Plays the tracks `layers` of cue `cue`, which plays until it is
    /// stopped, flat and a voice each: a track whose record loops loops, one
    /// that loops itself is started again each pass
    /// ([`m2_engine::audio::Layer::pass`]), and any other plays once
    /// (`sfx_survival_lp`, her heartbeat under 10 health, has two of the
    /// first, two of the second and one of the last).
    ///
    /// From the 360 code: a wave a track, started as the cue's time reaches
    /// it (0x82844A20, 0x82842088), over its record's ramp in, and out over
    /// the other when stopped (0x82838558). Not done: the wobble events of
    /// two of the heartbeat's tracks (0x828444B0).
    ///
    /// It waits in the pause menu, as the world's sounds do. From the 360
    /// code: the menu's enter (0x8220E0D0) arms a pause of every cue playing,
    /// whatever its category (0x8235CD20, 0x8236BE50). Inferred: that this
    /// one is among them, as no exception was found.
    fn play_flat_tracks(&mut self, cue: &str, layers: &[m2_engine::audio::Layer]) {
        let mut voices = Vec::new();
        let mut told = Vec::new();
        for layer in layers {
            let pick = self.random();
            let Some(sound) = layer.sounds.start(pick).cloned() else {
                continue;
            };
            let (gain, rate) = layer.sounds.started(self.random(), self.random());
            let mut play = Play::flat(sound).gain(gain).ui().waits();
            play.pitch = rate;
            if let Some(record) = layer.sounds.record() {
                play = play.as_recorded(record, self.random());
            }
            let mut how = "once";
            if let Some((pass, from)) = layer.pass(&play.buffer, rate) {
                how = "again each pass";
                play = Play {
                    buffer: pass,
                    pitch: 1.0,
                    looping: true,
                    wait: play.wait + from,
                    ..play
                };
            } else {
                play.wait += layer.start;
                if layer.sounds.plays_on() {
                    how = "looped";
                    play.looping = true;
                }
            }
            told.push(format!("{:.2} s x{gain:.2} {how}", play.buffer.seconds()));
            voices.push(self.out.with(|m| m.play(play)));
        }
        eprintln!("ui sound: {cue}, by its tracks: {}", told.join(", "));
        self.ui_started(cue, voices);
    }

    /// Fades or pitches a category of sounds as the scripts' sound sets
    /// ask (the world ducks under conversations and slows in the survival
    /// rescue).
    pub fn change_category(&mut self, change: CategoryChange) {
        match change {
            CategoryChange::Fade {
                category,
                level,
                seconds,
            } => {
                eprintln!("{category:?} sounds fade to {level:.2} over {seconds:.2} s");
                self.out.with(|m| m.fade(category, level, seconds));
            }
            CategoryChange::Pitch {
                category,
                pitch,
                seconds,
            } => {
                eprintln!("{category:?} sounds pitch to {pitch:.2} over {seconds:.2} s");
                self.out.with(|m| m.pitch(category, pitch, seconds));
            }
        }
    }

    /// Starts (or `stop`s) cue `cue` on object `guid`, at `at` and moving
    /// with it ([`follow_objects`](Self::follow_objects)): the scripts'
    /// `Sound.CueSound(object, cue)` (the 360's 0x82340F08 -> queue
    /// 0x83224D60 -> 0x8235ED50, which starts the cue on the object). A
    /// cue is found as the world's sound keys are (by its name's hash),
    /// and loops as its cue data says ([`object_cue_loops`]). A
    /// cue started again on the same object stops its last start first,
    /// as a cue plays once per emitter.
    pub fn object_sound(&mut self, guid: u32, cue: &str, at: Vec3, stop: bool) {
        let key = m2_assets::name_hash(cue);
        if let Some(OnObject::Playing(old)) = self.on_objects.remove(&(guid, key)) {
            self.out
                .with(|m| old.voices.iter().for_each(|&v| m.stop(v)));
        }
        if stop {
            return;
        }
        match self.keys.get(&key).cloned() {
            Some(Some(found)) => self.start_on_object(guid, cue, &found, at),
            Some(None) => eprintln!("object sound: {cue}: nothing found for it, silent"),
            None => {
                if self.install.is_some() {
                    self.ask_key(key);
                    self.on_objects
                        .insert((guid, key), OnObject::Waiting(cue.to_owned()));
                }
            }
        }
    }

    /// Starts cue `cue`, read as `found`, on object `guid` at `at`: a voice,
    /// or for a mix that plays on one for each track, as the 360 starts a
    /// wave for each ([`m2_engine::audio::Layer`]).
    fn start_on_object(&mut self, guid: u32, cue: &str, found: &KeySounds, at: Vec3) {
        let loops = object_cue_loops(found, cue);
        let layers = found.layers.as_ref().filter(|_| loops.is_some());
        let parts: Vec<(&KeySounds, f32, bool)> = match layers {
            Some(l) => l
                .iter()
                .map(|l| (&l.sounds, l.start, l.sounds.plays_on()))
                .collect(),
            None => vec![(found, 0.0, loops.is_some())],
        };
        let mut started = ObjectVoices {
            voices: Vec::new(),
            levels: Vec::new(),
            loops,
        };
        for (sounds, wait, looping) in parts {
            let pick = self.random();
            let Some(buffer) = sounds.start(pick).cloned() else {
                continue;
            };
            let (gain, pitch) = sounds.started(self.random(), self.random());
            let falloff = sounds.falloff.unwrap_or_default();
            let play = Play {
                pitch,
                looping,
                wait,
                falloff,
                ..Play::at(buffer, at).gain(gain)
            };
            started.voices.push(self.out.with(|m| m.play(play)));
            started.levels.push((gain, falloff));
        }
        if !started.voices.is_empty() {
            self.on_objects.insert(
                (guid, m2_assets::name_hash(cue)),
                OnObject::Playing(started),
            );
        }
    }

    /// Moves each sound playing on an object to where `at` says it is;
    /// a sound whose object is gone stops. From the 360 code: each
    /// frame 0x823667B8 moves an emitter's voices to its object's place
    /// in the frame's list of objects, and stops them all
    /// (0x82366C28(emitter, 0, 0, 1)) when its object isn't in that list
    /// (destroyed, or streamed out). Those whose cue was not read
    /// when cued start once it is, as they would have then.
    pub fn follow_objects(&mut self, at: impl Fn(u32) -> Option<Vec3>) {
        let read: Vec<(u32, u32, String)> = self
            .on_objects
            .iter()
            .filter_map(|(k, v)| match v {
                OnObject::Waiting(cue) if self.keys.contains_key(&k.1) => {
                    Some((k.0, k.1, cue.clone()))
                }
                _ => None,
            })
            .collect();
        for (guid, key, cue) in read {
            self.on_objects.remove(&(guid, key));
            match (self.keys.get(&key).cloned().flatten(), at(guid)) {
                (Some(found), Some(place)) => self.start_on_object(guid, &cue, &found, place),
                (None, _) => eprintln!("object sound: {cue}: nothing found for it, silent"),
                (_, None) => {}
            }
        }
        let out = &self.out;
        self.on_objects.retain(|k, v| {
            let OnObject::Playing(playing) = v else {
                return true;
            };
            let place = at(k.0);
            out.with(|m| {
                for &voice in &playing.voices {
                    match place {
                        Some(p) => m.set_position(voice, p),
                        None => m.stop(voice),
                    }
                }
            });
            place.is_some()
        });
        for line in self.alarm_lines(at) {
            eprintln!("{line}");
        }
    }

    /// An alarm was raised: its line is logged once its cue is read
    /// ([`AlarmRaised::line`]).
    pub fn alarm_raised(&mut self, raised: AlarmRaised) {
        self.alarms_raised.push(raised);
    }

    /// The lines of the alarms raised whose cues are read (or never will
    /// be); the others wait.
    fn alarm_lines(&mut self, at: impl Fn(u32) -> Option<Vec3>) -> Vec<String> {
        let mut lines = Vec::new();
        for raised in std::mem::take(&mut self.alarms_raised) {
            let on = raised
                .cue()
                .map(|(guid, cue)| (guid, m2_assets::name_hash(cue)));
            if on.is_some_and(|k| matches!(self.on_objects.get(&k), Some(OnObject::Waiting(_)))) {
                self.alarms_raised.push(raised);
                continue;
            }
            let ear = self.out.with(|m| m.listener());
            let heard = on.map(|k| match self.on_objects.get(&k) {
                Some(OnObject::Playing(p)) => {
                    let away = at(k.0).map_or(0.0, |a| a.distance(ear));
                    self.siren_text(p, away)
                }
                _ if self.keys.get(&k.1).is_some_and(Option::is_none) => {
                    "nothing found for it, silent".to_owned()
                }
                _ => "not started".to_owned(),
            });
            lines.push(raised.line(ear, heard.as_deref()));
        }
        lines
    }

    /// How a siren `away` metres from the listener is heard, for the log.
    fn siren_text(&self, siren: &ObjectVoices, away: f32) -> String {
        let loops = siren.loops.map_or_else(
            || "plays once".to_owned(),
            |l| format!("loops ({})", l.text()),
        );
        let Some((level, gain, falloff)) = siren.level_at(away) else {
            return loops;
        };
        let (master, category, states) = self.out.with(|m| {
            let states: Vec<VoiceState> = siren
                .voices
                .iter()
                .filter_map(|&v| m.voice_state(v))
                .collect();
            (
                m.master_level(Category::World),
                m.level(Category::World) * m.volume(Category::World),
                states,
            )
        });
        let soonest = states
            .iter()
            .filter_map(|s| match s {
                VoiceState::Delayed(left) => Some(*left),
                _ => None,
            })
            .reduce(f32::min);
        let state = if states.contains(&VoiceState::Heard) {
            String::new()
        } else if states.contains(&VoiceState::Held) {
            ", held with the world's sounds".to_owned()
        } else if let Some(left) = soonest {
            format!(", its first track starts in {left:.2} s")
        } else if states.is_empty() {
            ", refused: too faint or no free wave".to_owned()
        } else {
            ", waiting: too faint yet or no free wave".to_owned()
        };
        format!(
            "{loops}, volume {:.3} at her position (level {gain:.3}, x{:.3} for {away:.1} m on \
             {:.0} to {:.0} m{}, x{category:.2} world sounds, x{master:.2} master){state}",
            level * category * master,
            falloff.gain(away),
            falloff.near,
            falloff.far,
            if falloff.exponent.is_some() {
                ""
            } else {
                " (default)"
            },
        )
    }

    /// Stops interface sound `cue` if it plays (`Sound.StopSound`).
    pub fn stop_ui_sound(&mut self, cue: &str) {
        // Stopped before it was read: it never starts.
        self.ui_key_waiting
            .retain(|(c, _)| !c.eq_ignore_ascii_case(cue));
        if let Some(voices) = self.ui_playing.remove(&cue.to_ascii_lowercase()) {
            eprintln!("ui sound: {cue} stopped");
            // Out over its record's ramp, if it has one.
            self.out
                .with(|m| voices.into_iter().for_each(|v| m.let_go(v)));
        }
    }

    /// Plays what the clips' sound events ask for, where they happen (a
    /// few a tick at most); events no sound answers stay silent.
    ///
    /// From the 360 code: a clip's sound event becomes a sound system
    /// event (`SoundEvt_OnItemMessage` 0x8235DBA0, handle 0x4DFAB0F8)
    /// naming the person's sound set, the event's name as its handle and
    /// a parameter ([`Cue::param`]); its cue is the `Sounds` table's
    /// ([`m2_engine::sound_table`]), played as the cue's record has it.
    /// Without the table (no install read), the alpha's own lookup by
    /// name among the foley bank's sounds stands in.
    pub fn play_cues(&mut self, cues: &[Cue]) {
        if !self.sound_table.is_empty() {
            for cue in cues.iter().take(CUES_AT_ONCE) {
                let handle = name_hash(&cue.name);
                match self.sound_table.find(cue.set, handle, cue.param) {
                    Some(key) => {
                        let _ = self.play_key_in(key, cue.at, 1.0, cue.water);
                    }
                    None => eprintln!(
                        "sound: clip {} {} (set {:08x}, param {:08x}): no row, silent",
                        cue.category, cue.name, cue.set, cue.param
                    ),
                }
            }
            return;
        }
        if let Some(rx) = &self.clip_sounds_loading
            && let Ok(c) = rx.try_recv()
        {
            self.clip_sounds = Some(c);
            self.clip_sounds_loading = None;
        }
        let mut started = 0;
        for cue in cues {
            if started >= CUES_AT_ONCE {
                break;
            }
            let pick = self.random();
            let Some(sounds) = self.clip_sounds.as_mut() else {
                return;
            };
            let list = sounds.sounds(&cue.name);
            if list.is_empty() {
                continue;
            }
            let buffer = list[((pick * list.len() as f32) as usize).min(list.len() - 1)].clone();
            let play = Play {
                falloff: CUE_FALLOFF,
                ..Play::at(buffer, cue.at)
            };
            self.out.with(|m| m.play(play.gain(CUE_GAIN)));
            started += 1;
        }
    }

    /// A bark of voice set `set` said at `at` with `priority`, heard by
    /// her at `ear` only within the chatter radius (50 m): it joins the
    /// frame's list ([`GameAudio::flush_barks`]).
    /// `who` gives it, for the log.
    pub fn shout(&mut self, set: u32, at: Vec3, ear: Vec3, priority: u8, who: String) {
        self.chatter
            .add(ear, at, None, priority, Bark::Set(set, at, who));
    }

    /// A chatter line posted ([`crate::npc::LinePost`]), heard by her at
    /// `ear` within its radius: it joins the frame's list.
    pub fn post_line(&mut self, post: crate::npc::LinePost, ear: Vec3) {
        let (at, radius, priority) = (post.at, post.radius, post.priority);
        self.chatter
            .add(ear, at, Some(radius), priority, Bark::Line(post));
    }

    /// The frame's barks (`Chatter_Flush` 0x82253FC0): none while a talker
    /// slot is held; otherwise tried forced first, then by priority, until
    /// one plays; the rest are dropped. One that plays holds a slot for
    /// 15 s ([`m2_engine::chatter::HOLD`]). Waits and holds run down by
    /// `dt`.
    pub fn flush_barks(&mut self, dt: f32) {
        self.bark_waits.tick(dt);
        self.line_waits.tick(dt);
        let ended = self.talkers.tick(dt);
        self.lines_ended.extend(ended.into_iter().flatten());
        let talking = self.talkers.talking();
        for bark in self.chatter.flush(talking) {
            let played = match bark {
                Bark::Set(set, at, who) => {
                    let played = self.bark(set, Some(at));
                    if played {
                        eprintln!("chatter: {who} gives a stand-in shout of voice set {set:08x}");
                    }
                    played.then_some(None)
                }
                Bark::Line(post) => {
                    // The manager's pick, whether a voice then plays it
                    // or not (no voice banks loaded: an offscreen check).
                    // Those who watch her disguised post each update: told
                    // once each.
                    use m2_engine::ai_sense::{SEEN_THROUGH_DISGUISE, SEEN_UNDISGUISED};
                    let (speaker, event) = (post.tag.speaker, post.tag.event);
                    let often = [SEEN_THROUGH_DISGUISE, SEEN_UNDISGUISED].contains(&event);
                    if !often || self.picks_told.insert((speaker, event)) {
                        eprintln!(
                            "chatter: {} is picked for event {:08x}{}",
                            speaker,
                            event,
                            if self.voices.is_some() {
                                ""
                            } else {
                                " (no voices loaded)"
                            }
                        );
                    }
                    self.play_line(&post).then_some(Some(post.tag))
                }
            };
            if let Some(tag) = played {
                self.talkers.start(tag);
                break;
            }
        }
    }

    /// The chatter lines whose talker hold ran out since the last call
    /// ([`crate::npc::People::line_ended`]).
    pub fn take_lines_ended(&mut self) -> Vec<crate::npc::LineTag> {
        std::mem::take(&mut self.lines_ended)
    }

    /// Plays a line of `post`'s sets (`Chatter_TryPlay` 0x82253B70): one
    /// not waiting ([`m2_engine::chatter_lines::choose`]) whose cue a
    /// voice set holds; it then waits its own time. Whether one played.
    /// Inferred: a line whose cue no resident voice set has is passed
    /// over for the next.
    fn play_line(&mut self, post: &crate::npc::LinePost) -> bool {
        let mut tried: Vec<u32> = Vec::new();
        let waits = self.line_waits.clone();
        loop {
            let mut rolls = [0.0f32; 64];
            for r in &mut rolls {
                *r = self.random();
            }
            let mut k = 0;
            let Some((id, wait)) = m2_engine::chatter_lines::choose(
                &post.sets,
                &|l| waits.waiting(l) || tried.contains(&l),
                &mut || {
                    k += 1;
                    rolls[(k - 1) % rolls.len()]
                },
            ) else {
                return false;
            };
            if self.play_cue(id, post.at) {
                self.line_waits.start(id, wait);
                eprintln!(
                    "chatter: {} says {id:08x} for event {:08x}",
                    post.tag.speaker, post.tag.event
                );
                return true;
            }
            tried.push(id);
        }
    }

    /// Says a short line of voice set `set` where `at` is (`None`: flat),
    /// one not waiting; whether one was said. The line then waits 5 s
    /// (the port's stand-in shouts have no chatter record).
    fn bark(&mut self, set: u32, at: Option<Vec3>) -> bool {
        let Some(voices) = self.voices.clone() else {
            return false;
        };
        let Some(table) = voices.set(set) else {
            return false;
        };
        let lines: Vec<_> = table
            .lines
            .iter()
            .filter(|l| {
                l.is_positional()
                    && !self.bark_waits.waiting(l.stream)
                    && voices
                        .index
                        .streams
                        .get(l.stream as usize)
                        .is_some_and(|s| s.seconds() <= SHOUT_LONGEST)
            })
            .cloned()
            .collect();
        if lines.is_empty() {
            return false;
        }
        let pick = ((self.random() * lines.len() as f32) as usize).min(lines.len() - 1);
        let line = lines[pick].clone();
        let falloff = Falloff {
            near: line.min_distance.max(1.0),
            far: line.max_distance.max(line.min_distance + 1.0),
            exponent: None,
        };
        self.bark_waits.start(line.stream, 0.0);
        self.speak(
            voices,
            stream_start(line.stream, line.volume),
            at,
            falloff,
            None,
        );
        true
    }

    /// The stream line or group `cue` of voice set `table` plays for a
    /// draw of 0 to 1, with its level, near and far distances and whether
    /// it is heard from where it is said: a line's one stream, a group's
    /// by its record's mode ([`m2_assets::voice::Group::pick_stream`]: in
    /// order, at random by weight, or shuffled), remembered per cue
    /// between starts as the 360's sound engine does.
    fn voice_start(&mut self, voices: &Voices, cue: u32) -> Option<CueStart> {
        let draw = self.random();
        let start = voices.start(cue, &mut self.voice_memory, draw)?;
        // The first few groups with a choice to make, for checking the
        // modes in play.
        static VARIANT_LOGS: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);
        if let Some(g) = voices
            .set(start.table)
            .and_then(|t| t.groups.iter().find(|g| g.cue == cue))
            && g.streams.len() > 1
            && VARIANT_LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20
        {
            eprintln!(
                "sound: voice group {cue:08x} of set {:08x}: {} variants ({:?}), plays stream {}",
                start.table,
                g.streams.len(),
                g.variation,
                start.parts[0].sound
            );
        }
        Some(start)
    }

    /// Plays cue `cue` where `at` is: found in any resident voice set
    /// (from samples, a chatter table's line ids are cues of its people's
    /// voice set: `VZ Soldier`'s in set 0x467AAAD8), one of a group's
    /// variants at random. Whether it plays: not if it is not found, nor
    /// if none of its sounds is a voice stream.
    fn play_cue(&mut self, cue: u32, at: Vec3) -> bool {
        let Some(voices) = self.voices.clone() else {
            return false;
        };
        let Some(start) = self.voice_start(&voices, cue) else {
            return false;
        };
        let falloff = line_falloff(&start);
        self.speak(voices, start, Some(at), falloff, None)
    }

    /// The hero says something about `remark`, now and then: a line of her
    /// own chatter table ([`hero_event`]: her template's `ChatterSet`, as
    /// the 360's people bark, `Chatter_TryPlay` 0x82253B70), else, for
    /// what her table has no event for, a cue from [`hero_cues`]; one of a
    /// group's variants, flat, as their own. Returns how long the line
    /// lasts, seconds, if one is said (their mouth flaps for as long,
    /// [`crate::player::Player::speak_for`]).
    pub fn remark(&mut self, remark: &Remark) -> Option<f32> {
        let now = Instant::now();
        if !remark_may(remark, now, self.quiet_until) || self.random() >= remark_chance(remark) {
            return None;
        }
        let Some(voices) = self.voices.clone() else {
            return self.unsaid(remark, "no voices are read");
        };
        let Some(table) = voices.set(self.hero.voice_set()) else {
            return self.unsaid(remark, "their voice set is not read");
        };
        let line = match (self.hero_chatter.clone(), hero_event(remark)) {
            (Some(chatter), Some((event, facts))) => {
                let sets = m2_engine::chatter_lines::matching(&chatter, event, &facts);
                let waits = self.hero_waits.clone();
                let waiting = move |id: u32| waits.get(&id).is_some_and(|until| *until > now);
                let Some((id, wait)) =
                    m2_engine::chatter_lines::choose(&sets, &waiting, &mut || self.random())
                else {
                    let why = if sets.is_empty() {
                        "their table has no set for it"
                    } else if sets.iter().flat_map(|s| &s.lines).any(|l| waiting(l.id)) {
                        "each line picked for it was said a while ago"
                    } else {
                        "their table's lines for it are none the game may say"
                    };
                    return self.unsaid(remark, why);
                };
                self.hero_waits
                    .insert(id, now + Duration::from_secs_f32(wait.max(0.0)));
                eprintln!(
                    "voice: {} says line {id:08x} of her table for {remark:?}",
                    self.hero
                );
                vec![id]
            }
            _ => hero_cues(self.hero, remark).to_vec(),
        };
        let streams: Vec<(u32, f32)> = line
            .iter()
            .filter_map(|&cue| {
                let volume = table
                    .lines
                    .iter()
                    .find(|l| l.cue == cue)
                    .map(|l| l.volume)
                    .or_else(|| table.groups.iter().find(|g| g.cue == cue).map(|g| g.volume))?;
                Some((table.streams(cue)?, volume))
            })
            .flat_map(|(streams, volume)| streams.into_iter().map(move |s| (s, volume)))
            .collect();
        if streams.is_empty() {
            return self.unsaid(remark, "their voice set lacks the line");
        }
        self.unsaid = None;
        let pick = ((self.random() * streams.len() as f32) as usize).min(streams.len() - 1);
        let (stream, volume) = streams[pick];
        let seconds = voices
            .index
            .streams
            .get(stream as usize)
            .map_or(0.0, |s| s.seconds());
        self.quiet_until = now + Duration::from_secs_f32(seconds + REMARK_GAP);
        eprintln!("voice: {}, {remark:?}, stream {stream}", self.hero);
        self.speak(
            voices,
            stream_start(stream, volume),
            None,
            Falloff::default(),
            None,
        );
        Some(seconds)
    }

    /// Logs why nothing is said about `remark`, once until something else
    /// is the matter or a line is said. Always `None`.
    fn unsaid(&mut self, remark: &Remark, why: &'static str) -> Option<f32> {
        let new = (std::mem::discriminant(remark), why);
        if self.unsaid.replace(new) != Some(new) {
            eprintln!("voice: {} says nothing about {remark:?}: {why}", self.hero);
        }
        None
    }

    /// Her own chatter table (her hero template's `ChatterSet`), for her
    /// remarks.
    pub fn set_hero_chatter(
        &mut self,
        hero: Hero,
        table: Option<m2_assets::chatter::ChatterTable>,
    ) {
        self.hero_chatter = table;
        self.hero_chatter_of = Some(hero);
        self.hero_waits.clear();
    }

    /// Which hero's chatter table [`Self::set_hero_chatter`] last took.
    pub fn hero_chatter_of(&self) -> Option<Hero> {
        self.hero_chatter_of
    }

    /// Plays the scripts' line `cue` (`Fiona-In-Mission-Contract-Vz01-146`,
    /// found by its name hash in any voice set) as line `id`: flat, or
    /// where `at` is if the line is heard from where it is said. Returns
    /// how long it lasts, or `None` if it cannot be played.
    pub fn say(&mut self, id: u32, cue: &str, at: Option<Vec3>) -> Option<f32> {
        let hash = m2_assets::name_hash(cue);
        let resident = self.voices.clone().and_then(|v| {
            let start = self.voice_start(&v, hash)?;
            let seconds = v.seconds(&start)?;
            Some((v, start, seconds))
        });
        let Some((voices, start, seconds)) = resident else {
            return self.say_from_bank(id, cue, hash, at);
        };
        self.say_streamed(id, cue, at, voices, start, seconds, "");
        Some(seconds)
    }

    /// Plays line `cue` as `start` has it, from the voice stream; `from`
    /// says for the log which bank named it.
    #[allow(clippy::too_many_arguments)]
    fn say_streamed(
        &mut self,
        id: u32,
        cue: &str,
        at: Option<Vec3>,
        voices: Arc<Voices>,
        start: CueStart,
        seconds: f32,
        from: &str,
    ) {
        // Jennifer keeps quiet while she is spoken to.
        let now = Instant::now();
        self.quiet_until = self
            .quiet_until
            .max(now + Duration::from_secs_f32(seconds + REMARK_GAP));
        eprintln!(
            "voice: line {cue} (#{id}), stream {}, {seconds:.1} s{}{from}",
            start.parts[0].sound,
            named_how(&start)
        );
        let (at, falloff) = (at.filter(|_| start.positional), line_falloff(&start));
        self.speak(voices, start, at, falloff, Some(id));
    }

    /// Plays line `cue` (hash `hash`) from a voice bank the scripts
    /// loaded ([`GameAudio::voice_banks`]): the HQ's briefing lines are
    /// only there (`Fiona-Briefing-Contract-Oil020-01` in `vo_job_pmc`).
    /// Its sound is decoded in the bank already, so it is handed straight
    /// to [`GameAudio::update`] to start. `None`, and logged, if no bank
    /// read has it.
    fn say_from_bank(&mut self, id: u32, cue: &str, hash: u32, at: Option<Vec3>) -> Option<f32> {
        self.take_voice_banks();
        let draw = self.random();
        let memory = &mut self.voice_memory;
        // A bank may only name streams of the voice stream, as the
        // resident sets do.
        let streamed = self.voices.clone().and_then(|v| {
            self.voice_banks.values().find_map(|b| {
                let start = b.streamed(hash, v.index.hash, memory, draw)?;
                let seconds = v.seconds(&start)?;
                Some((v.clone(), start, seconds, format!(", bank {}", b.name)))
            })
        });
        if let Some((voices, start, seconds, from)) = streamed {
            self.say_streamed(id, cue, at, voices, start, seconds, &from);
            return Some(seconds);
        }
        let memory = &mut self.voice_memory;
        let Some((bank, buffer, start)) = self.voice_banks.values().find_map(|b| {
            let (sound, start) = b.take(hash, memory, draw)?;
            Some((b.name.clone(), sound, start))
        }) else {
            self.line_not_found(id, cue, hash);
            return None;
        };
        let seconds = buffer.seconds();
        let now = Instant::now();
        self.quiet_until = self
            .quiet_until
            .max(now + Duration::from_secs_f32(seconds + REMARK_GAP));
        self.speaking
            .push(now + Duration::from_secs_f32(seconds + 0.3));
        eprintln!(
            "voice: line {cue} (#{id}), bank {bank}, {seconds:.1} s{}",
            named_how(&start)
        );
        let _ = self.said.0.send((
            buffer,
            at.filter(|_| start.positional),
            line_falloff(&start),
            start.volume.clamp(0.0, 2.0),
            Some(id),
        ));
        Some(seconds)
    }

    /// Logs a scripted line that nothing read holds: which set it should
    /// be in, whether that set is read, and (from a thread, once a cue)
    /// every place `English.wad` names it.
    fn line_not_found(&mut self, id: u32, cue: &str, hash: u32) {
        let set = m2_engine::audio::speakers_set(cue);
        let (sets, listing) = match &self.voices {
            Some(v) => {
                let theirs = match v.set(name_hash(&set)) {
                    Some(t) => format!(
                        "read ({} records, {} plain and {} mixed cues listed)",
                        t.records.len(),
                        t.cues.len(),
                        t.mixes.len()
                    ),
                    None => "not among them".to_owned(),
                };
                (
                    format!(
                        "{} voice sets read; its speaker's, {set} (inferred from its name), {theirs}",
                        v.sets.len()
                    ),
                    match v.start(hash, &mut HashMap::new(), 0.0) {
                        // Named, but none of its sounds is a voice stream.
                        Some(s) => format!(
                            "{}; its sounds are in banks {:08x?}, the voice stream is {:08x}",
                            m2_engine::audio::cue_listing(&v.sets, hash),
                            s.parts.iter().filter_map(|p| p.bank).collect::<Vec<_>>(),
                            v.index.hash
                        ),
                        None => m2_engine::audio::cue_listing(&v.sets, hash),
                    },
                )
            }
            None => ("the voice sets are not read".to_owned(), String::new()),
        };
        let named: Vec<String> = self
            .voice_banks
            .values()
            .filter(|b| {
                m2_assets::voice::start_cue(&b.sets, hash, &mut HashMap::new(), 0.0).is_some()
            })
            .map(|b| format!("; bank {} names it but not a sound we have", b.name))
            .collect();
        eprintln!(
            "voice: line {cue} (#{id}, {hash:08x}) is in no voice set or bank read ({} banks: {:?}): not heard; {sets}; {listing}{}",
            self.voice_banks.len(),
            self.voice_banks.keys().collect::<Vec<_>>(),
            named.concat()
        );
        let Some(install) = self
            .install
            .clone()
            .filter(|_| self.lines_sought.insert(hash))
        else {
            return;
        };
        let cue = cue.to_owned();
        std::thread::spawn(
            move || match m2_engine::audio::find_voice_cue(&install, hash) {
                Ok((places, blocks)) if places.is_empty() => eprintln!(
                    "voice: line {cue}: named nowhere in English.wad ({blocks} blocks read)"
                ),
                Ok((places, _)) => {
                    for p in places {
                        eprintln!("voice: line {cue}: in English.wad, {p}");
                    }
                }
                Err(e) => eprintln!("voice: line {cue}: English.wad: {e}"),
            },
        );
    }

    /// Reads the voice banks the scripts load (`vo_job_pmc.english`) and
    /// lets go of those they unload, in the order asked. What one call
    /// asks for is read in turn on one thread: the start-up script asks
    /// for 28 at once, and each bank is asked for twice (its cues, its
    /// sounds).
    pub fn voice_banks(&mut self, asked: Vec<(String, bool)>) {
        let mut wanted: Vec<String> = Vec::new();
        for (name, load) in asked {
            let key = name.to_ascii_lowercase();
            if !load {
                wanted.retain(|k| *k != key);
                if self.voice_banks.remove(&key).is_some() {
                    eprintln!("voice bank: {key} let go");
                }
            } else if !self.voice_banks.contains_key(&key) && !wanted.contains(&key) {
                wanted.push(key);
            }
        }
        let Some(install) = self.install.clone().filter(|_| !wanted.is_empty()) else {
            return;
        };
        let tx = self.voice_banks_loading.0.clone();
        std::thread::spawn(move || {
            for key in wanted {
                match VoiceBank::load(&install, &key) {
                    Ok(b) => {
                        eprintln!(
                            "voice bank: {} read: {} tables, {} lines, {} sounds",
                            b.name,
                            b.sets.len(),
                            b.sets
                                .iter()
                                .map(|t| t.lines.len() + t.groups.len())
                                .sum::<usize>(),
                            b.sounds.len()
                        );
                        let _ = tx.send(b);
                    }
                    Err(e) => eprintln!("voice bank: {key}: {e}"),
                }
            }
        });
    }

    /// Takes in the voice banks read since the last call.
    fn take_voice_banks(&mut self) {
        while let Ok(b) = self.voice_banks_loading.1.try_recv() {
            self.voice_banks.insert(b.name.clone(), Arc::new(b));
        }
    }

    /// Stops scripted line `id`, as the scripts asked (`VO.Cancel`), at
    /// once.
    pub fn hush(&mut self, id: u32) {
        match self.lines.remove(&id) {
            Some((voice, end)) => {
                let left = end.saturating_duration_since(Instant::now());
                eprintln!(
                    "voice: line #{id} cancelled by the scripts, {:.1} s before its end",
                    left.as_secs_f32()
                );
                self.out.with(|m| m.stop(voice));
            }
            None => {
                self.hushed.insert(id);
            }
        }
    }

    /// Decodes the voice streams `start` plays on a thread and plays them
    /// at `at`. False, and nothing done, if none is a voice stream.
    fn speak(
        &mut self,
        voices: Arc<Voices>,
        start: CueStart,
        at: Option<Vec3>,
        falloff: Falloff,
        line: Option<u32>,
    ) -> bool {
        let Some(seconds) = voices.seconds(&start) else {
            return false;
        };
        self.speaking
            .push(Instant::now() + Duration::from_secs_f32(seconds + 0.3));
        let tx = self.said.0.clone();
        std::thread::spawn(move || match voices.decode_start(&start) {
            Ok(b) => drop(tx.send((b, at, falloff, start.volume.clamp(0.0, 2.0), line))),
            Err(e) => eprintln!("voice line {}: {e}", start.parts[0].sound),
        });
        true
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    /// A script cues (`Sound.CueAmbience`) or stops (`Sound.StopAmbience`)
    /// the ambience of cue `cue`, a name hash. Anything else that wants
    /// an ambience heard (an alarm, an interior) asks the same way, with
    /// its own [`Entry`], through [`Self::cue_ambience`].
    pub fn script_ambience(&mut self, cue: u32, on: bool) {
        if on {
            self.cue_ambience(Entry::script(cue));
        } else {
            self.stop_ambience(cue, 0);
        }
    }

    /// Asks for an ambience; the list ([`AmbienceStack`]) decides which
    /// of those asked for plays.
    pub fn cue_ambience(&mut self, entry: Entry) {
        if !self.ambiences.cue(entry) {
            eprintln!("ambience: cue {:08x} dropped, the list is full", entry.cue);
        }
    }

    /// Takes back an ambience asked for, by its cue and overlay.
    pub fn stop_ambience(&mut self, cue: u32, overlay: u32) {
        self.ambiences.stop(cue, overlay);
    }

    /// `Sound.SilenceAmbience`: the ambience stops, or plays again.
    pub fn silence_ambience(&mut self, on: bool) {
        let change = self.ambiences.silence(on);
        self.ambience_changed(&change);
    }

    /// The listener is inside the ambience regions `inside` (each one's
    /// entity and ambience). Answers the cue to play now
    /// ([`Self::zone_ambience`]): the list's pick, none while silenced.
    pub fn ambience_heard(&mut self, inside: &[(u32, Entry)]) -> Option<u32> {
        self.ambience_regions.listen(&mut self.ambiences, inside);
        let change = self.ambiences.update();
        self.ambience_changed(&change);
        self.ambiences.heard()
    }

    /// Notes what a change of ambience asks for beyond the cue played:
    /// its bank (the regions' banks are all read at the start, so none
    /// is loaded here), its overlay cue and its reverb preset, which are
    /// not acted on (no region or script sets either).
    fn ambience_changed(&self, change: &Change) {
        if change.is_empty() {
            return;
        }
        eprintln!(
            "ambience: stop {:08x?}, bank {:08x?}, start {:08x?}, reverb {:08x?}",
            change.stop, change.bank, change.start, change.reverb
        );
    }

    /// The regions' ambience, once read: plays region cue `cue` (`None`:
    /// in no ambience region, where none plays) around `listener` for `dt`
    /// seconds. False until the ambience is read (or when it can't be),
    /// for the town and jungle one-shots to stand in.
    pub fn zone_ambience(&mut self, cue: Option<u32>, listener: Vec3, dt: f32) -> bool {
        if let Some(rx) = &self.zone_loading
            && let Ok(z) = rx.try_recv()
        {
            self.zone_sounds = z.map(Arc::new);
            self.zone_loading = None;
        }
        let Some(sounds) = self.zone_sounds.clone() else {
            return false;
        };
        // Beds fading in or out, linearly over their envelope's seconds
        // (as the 360's sound engine ramps a sound, 0x82838558; none: at
        // once).
        let mut stopped = Vec::new();
        for (voice, now, goal, seconds) in &mut self.zone_fades {
            let rate = if *seconds > 1e-4 {
                dt / *seconds * goal.max(*now).max(1e-3)
            } else {
                f32::INFINITY
            };
            *now += (*goal - *now).clamp(-rate, rate);
            let (v, g) = (*voice, *now);
            self.out.with(|m| m.set_gain(v, g));
            if g <= 0.0 {
                stopped.push(v);
            }
        }
        for v in &stopped {
            self.out.with(|m| m.stop(*v));
        }
        self.zone_fades
            .retain(|(v, now, goal, _)| !stopped.contains(v) && (now - goal).abs() > 1e-4);
        if cue != self.zone_cue {
            self.zone_cue = cue;
            if let Some(old) = self.zone.take()
                && let Some(v) = old.bed
            {
                let now = old.plan.bed.map_or(0.0, |b| b.volume);
                let out = old.plan.bed.and_then(|b| b.envelope).map_or(0.0, |e| e.1);
                self.zone_fades.retain(|f| f.0 != v);
                self.zone_fades.push((v, now, 0.0, out));
            }
            let plan = cue.and_then(|c| sounds.plan(c));
            match (&plan, cue) {
                (Some(p), Some(c)) => eprintln!(
                    "ambience: cue {c:08x}: bed {}, {} layers of {} sounds",
                    p.bed.map_or("none".to_owned(), |b| format!(
                        "stream {} at {:.2}",
                        b.stream, b.volume
                    )),
                    p.layers.len(),
                    p.layers.iter().map(|l| l.sounds.len()).sum::<usize>()
                ),
                (None, Some(c)) => eprintln!("ambience: cue {c:08x} not in the table"),
                _ => eprintln!("ambience: none here"),
            }
            if let Some(plan) = plan {
                let bed_wanted = plan.bed.and_then(|b| {
                    let hash = self
                        .streams
                        .as_ref()
                        .and_then(|s| s.ambience.streams.get(b.stream))
                        .map(|s| s.hash)?;
                    self.decode("ambience", b.stream);
                    Some(hash)
                });
                let mut seed = self.seed;
                let layers = Layers::new(&plan, || {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed >> 40) as f32 / (1u64 << 24) as f32
                });
                self.seed = seed;
                self.zone = Some(Zone {
                    plan,
                    layers,
                    bed_wanted,
                    bed: None,
                    age: 0.0,
                });
            }
        }
        let Some(mut zone) = self.zone.take() else {
            return true;
        };
        zone.age += dt;
        let fire = {
            let mut seed = self.seed;
            let fire = zone.layers.step(&zone.plan, dt, || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 40) as f32 / (1u64 << 24) as f32
            });
            self.seed = seed;
            fire
        };
        for i in fire {
            let layer = &zone.plan.layers[i];
            let Some((bank, index)) = layer.pick(self.random()) else {
                continue;
            };
            let Some(buffer) = sounds.sound(bank, index).cloned() else {
                continue;
            };
            eprintln!(
                "ambience: one-shot {i} of cue {:08x} at {:.2} s (its track: {:.2} s in, \
                 passes {}, span {:.2} to {:.2} s), sound {:08x}",
                zone.plan.cue,
                zone.age,
                layer.at,
                layer.looping.passes,
                layer.looping.start,
                layer.looping.end,
                buffer.hash
            );
            let angle = self.random() * std::f32::consts::TAU;
            let distance = 10.0 + self.random() * 30.0;
            let at = listener + Vec3::new(angle.cos() * distance, 2.0, angle.sin() * distance);
            let falloff =
                Falloff::of_record(layer.min_distance, layer.max_distance, layer.exponent)
                    .unwrap_or_default();
            let play = Play {
                pitch: layer.start.rate(self.random()),
                ..Play::at(buffer, at)
                    .gain(layer.volume * layer.start.level_scale(self.random()))
                    .falloff(falloff)
            };
            self.out.with(|m| m.play(play));
        }
        self.zone = Some(zone);
        true
    }

    /// A decoded ambience stream: the zone's bed, if it is the one asked
    /// for (else it was overtaken, and is dropped).
    fn bed_decoded(&mut self, buffer: SoundBuffer) {
        let Some(zone) = &mut self.zone else {
            return;
        };
        if zone.bed_wanted != Some(buffer.hash) {
            return;
        }
        zone.bed_wanted = None;
        let volume = zone.plan.bed.map_or(0.0, |b| b.volume);
        let fade_in = zone.plan.bed.and_then(|b| b.envelope).map_or(0.0, |e| e.0);
        let voice = self
            .out
            .with(|m| m.play(Play::flat(buffer).looped().gain(0.0)));
        zone.bed = Some(voice);
        self.zone_fades.push((voice, 0.0, volume, fade_in));
    }

    /// Counts down to the next ambient sound: true when one is due.
    pub fn ambient_due(&mut self, dt: f32) -> bool {
        self.ambient_wait -= dt;
        self.ambient_wait <= 0.0
    }

    /// Plays a town or jungle sound 10 to 40 m from `listener`, and waits
    /// 3 to 9 s for the next.
    pub fn play_ambient(&mut self, town: bool, listener: Vec3) {
        self.ambient_wait = 3.0 + self.random() * 6.0;
        let n = self.ambient[usize::from(!town)].len();
        if n == 0 {
            return;
        }
        let pick = ((self.random() * n as f32) as usize).min(n - 1);
        let angle = self.random() * std::f32::consts::TAU;
        let distance = 10.0 + self.random() * 30.0;
        let at = listener + Vec3::new(angle.cos() * distance, 2.0, angle.sin() * distance);
        let buffer = self.ambient[usize::from(!town)][pick].clone();
        self.out.with(|m| m.play(Play::at(buffer, at).gain(0.5)));
    }

    /// Decodes stream `i` of `which` ("music" or "ambience") on a thread.
    fn decode(&mut self, which: &'static str, i: usize) {
        let Some(streams) = self.streams.clone() else {
            return;
        };
        let tx = self.decoded.0.clone();
        std::thread::spawn(move || {
            let index = if which == "music" {
                &streams.music
            } else {
                &streams.ambience
            };
            match streams.decode(index, i) {
                Ok(b) => drop(tx.send((which, b))),
                Err(e) => eprintln!("sound: {which} {i}: {e}"),
            }
        });
    }

    /// Plays the fight's sounds where they happened.
    pub fn play_fight(&mut self, sounds: &[Sound], db: Option<&m2_engine::world::Templates>) {
        self.keys_loaded();
        self.spins_stopped();
        self.one_shot_frame();
        self.watch_blasts(sounds);
        // Where a building's state messages last played a cue of its own:
        // its collapse there needs no rumble standing in.
        let mut object_heard: Option<Vec3> = None;
        // What broke this frame, heard together once all are known
        // ([`Self::play_breaks`]).
        let mut breaks = Vec::new();
        for sound in sounds {
            let (i, at, gain) = match *sound {
                Sound::TriggerUp { at, npc } => {
                    let (done, going): (Vec<Spin>, Vec<Spin>) = self
                        .spins
                        .drain(..)
                        .partition(|s| s.npc == npc && s.at.distance(at) < SPIN_LET_GO);
                    self.spins = going;
                    self.spins_end(done);
                    continue;
                }
                Sound::Shot {
                    at,
                    set,
                    npc,
                    shooter,
                } => {
                    let own = self.play_shot(at, set, npc, shooter);
                    if own {
                        self.shots.0 += 1;
                    } else {
                        self.shots.1 += 1;
                    }
                    let (a, b) = self.shots;
                    if (a + b) % 200 == 0 {
                        eprintln!(
                            "sound: {} shots: {a} with their gun's own cue, {b} with the \
                             rifle's standing in",
                            a + b
                        );
                    }
                    if own {
                        continue;
                    }
                    (0, at, 0.9)
                }
                Sound::Launch { at, set } | Sound::Lob { at, set } | Sound::Cannon { at, set } => {
                    // Its weapon's own shot where its sound set has one
                    // (the RPG's, a tank gun's, a helicopter's
                    // missiles'), else the alpha's sound for its kind.
                    let own = self.play_shot(at, set, false, 0);
                    if own {
                        self.launches.0 += 1;
                    } else {
                        self.launches.1 += 1;
                    }
                    let (a, b) = self.launches;
                    if (a + b) % 20 == 1 {
                        eprintln!(
                            "sound: {} launches: {a} with their weapon's own cue, {b} with \
                             the beta's standing in",
                            a + b
                        );
                    }
                    if own {
                        continue;
                    }
                    match *sound {
                        Sound::Launch { .. } => (1, at, 1.0),
                        Sound::Cannon { .. } => (3, at, 1.3),
                        _ => (4, at, 1.0),
                    }
                }
                Sound::Explosion { at, of } => {
                    if self.play_blast(at, of, db) {
                        continue;
                    }
                    (2, at, 1.4)
                }
                Sound::Bomb { at, of } => {
                    if self.play_blast(at, of, db) {
                        continue;
                    }
                    (2, at, 2.5)
                }
                Sound::Frag { at, of } => {
                    self.play_blast(at, Some(of), db);
                    continue;
                }
                Sound::Taken { at, template } => {
                    let set = db
                        .and_then(|db| db.spawn_sounds.get(&template))
                        .map_or(0, |s| s.set);
                    let cue = (set != 0)
                        .then(|| {
                            self.gun_cues
                                .cue_of(set, m2_engine::spawn_sound::TAKEN_EVENT)
                        })
                        .flatten();
                    eprintln!(
                        "sound: pickup {template:08x} taken at {at:.1}: set {set:08x}, cue {cue:08x?}"
                    );
                    if let Some(cue) = cue {
                        self.play_key(cue, at);
                    }
                    continue;
                }
                Sound::Collapse(at) => {
                    if object_heard == Some(at) {
                        continue;
                    }
                    (5, at, 2.0)
                }
                Sound::ObjectEvent {
                    at,
                    template,
                    message,
                    param,
                } => {
                    if self.play_object_event(at, template, message, param, db) {
                        object_heard = Some(at);
                    }
                    continue;
                }
                Sound::Created { at, template } => {
                    self.play_created(at, template, db);
                    continue;
                }
                Sound::Break { at, key } => {
                    breaks.push((at, key));
                    continue;
                }
                Sound::Contact {
                    at,
                    key,
                    level,
                    priority,
                    hit,
                } => {
                    self.play_one_shot(key, at, level, priority, hit);
                    continue;
                }
                Sound::Blow { at, set, key } => {
                    self.play_blow(at, set, key);
                    continue;
                }
                Sound::Reload { set } => {
                    let cue = set.and_then(|s| self.gun_cues.reload(s));
                    self.play_flat("reload", set, cue);
                    continue;
                }
                Sound::Pickup { set } => {
                    let cue =
                        set.and_then(|s| self.gun_cues.cue(s, m2_engine::gun_sounds::EQUIP_PICKUP));
                    self.play_flat("pickup", set, cue);
                    continue;
                }
            };
            if let Some(buffer) = self.fight[i].clone() {
                self.out.with(|m| m.play(Play::at(buffer, at).gain(gain)));
            }
        }
        self.play_breaks(breaks);
    }

    /// The cue of a melee blow by the weapon of sound set `set` on
    /// something whose `SoundKey` is `key`. From the 360 code
    /// (0x8222B2E8): for each thing a bash strikes, the event
    /// [`BASH_EVENT`](m2_engine::spawn_sound::BASH_EVENT) with the
    /// striker's weapon's sound set (none: nothing is posted) and the
    /// struck thing's `SoundKey` as its parameter.
    fn blow_cue(&self, set: Option<u32>, key: u32) -> Option<u32> {
        self.sound_table
            .find(set?, m2_engine::spawn_sound::BASH_EVENT, key)
    }

    /// Plays a melee blow's cue ([`Self::blow_cue`]) at the striker.
    fn play_blow(&mut self, at: Vec3, set: Option<u32>, key: u32) {
        let cue = self.blow_cue(set, key);
        eprintln!("sound: a blow on key {key:08x} by weapon set {set:08x?}: cue {cue:08x?}");
        if let Some(cue) = cue {
            self.play_key(cue, at);
        }
    }

    /// Watches the mix from a blast or a break on, and logs what was heard
    /// over [`BLAST_WATCH`]: called once a frame, before its sounds start.
    fn watch_blasts(&mut self, sounds: &[Sound]) {
        let loud = sounds.iter().any(|s| {
            matches!(
                s,
                Sound::Explosion { .. }
                    | Sound::Bomb { .. }
                    | Sound::Frag { .. }
                    | Sound::Break { .. }
            )
        });
        let (peaks, voices) = self.out.with(|m| (m.take_peaks(), m.voice_count()));
        let most = |a: (f32, f32)| (a.0.max(peaks.0), a.1.max(peaks.1));
        if let Some(w) = &mut self.fire_watch {
            w.peaks = most(w.peaks);
        }
        if let Some(w) = &mut self.blast_watch {
            w.peaks = most(w.peaks);
            w.voices = w.voices.max(voices);
            w.frame = 0;
            if w.opened.elapsed() >= BLAST_WATCH {
                let cues: Vec<String> = w
                    .effects
                    .iter()
                    .map(|(cue, n)| format!("{cue:08x} x{n}"))
                    .collect();
                eprintln!(
                    "sound: the second after a blast or a break: mix peak {:.2} (over 1 clips), \
                     {:.2} before the limiter, most voices {}, effect sounds started {} (most {} in a frame): {}",
                    w.peaks.0,
                    w.peaks.1,
                    w.voices,
                    w.effects.values().sum::<u32>(),
                    w.most_in_frame,
                    cues.join(", ")
                );
                self.blast_watch = None;
            }
        }
        if loud && self.blast_watch.is_none() {
            self.blast_watch = Some(BlastWatch {
                opened: Instant::now(),
                peaks: (0.0, 0.0),
                voices,
                effects: BTreeMap::new(),
                frame: 0,
                most_in_frame: 0,
            });
        }
    }

    /// An effect object's sound of cue `cue` started, for the watch.
    fn effect_heard(&mut self, cue: u32) {
        if let Some(w) = &mut self.blast_watch {
            *w.effects.entry(cue).or_default() += 1;
            w.frame += 1;
            w.most_in_frame = w.most_in_frame.max(w.frame);
        }
    }

    /// Plays what broke in one frame. A blast among trees may break many
    /// things at once, heard by the same cue: played one voice each, the
    /// copies of one buffer add up and clip.
    ///
    /// From the 360 code: a break is no cue of its own but its pieces
    /// meeting what they come down on, a contact (`crate::destruct`), and
    /// the sound pump keeps [`CONTACTS_HEARD`](m2_engine::tuning::CONTACTS_HEARD)
    /// contacts a frame (0x82361CE8) and plays them through a one-shot pool
    /// (0x82361DB8). Invented: which three (the nearest with a sound, where
    /// the 360 takes the most mass, which a break here doesn't carry; a key
    /// not yet read only takes a place left over); and that breaks have
    /// their own three and their own pool, apart from the crashes' and
    /// bumps' contacts, so that neither refuses the other.
    fn play_breaks(&mut self, mut breaks: Vec<(Vec3, u32)>) {
        if breaks.is_empty() {
            return;
        }
        let ear = self.out.with(|m| m.listener());
        breaks.sort_by(|a, b| {
            a.0.distance_squared(ear)
                .total_cmp(&b.0.distance_squared(ear))
        });
        // Read with a sound, then not yet read; those found silent are out.
        let (mut heard, mut unread) = (Vec::new(), Vec::new());
        // By key: how many broke, and how many of them are played.
        let mut by_key: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
        for &(at, key) in &breaks {
            by_key.entry(key).or_default().0 += 1;
            match self.keys.get(&key) {
                Some(Some(_)) => heard.push((at, key)),
                Some(None) => {}
                None => {
                    // Asked for even if it gets no place this time.
                    self.ask_key(key);
                    unread.push((at, key));
                }
            }
        }
        let most = m2_engine::tuning::CONTACTS_HEARD;
        heard.truncate(most);
        unread.truncate(most - heard.len());
        for &(_, key) in heard.iter().chain(&unread) {
            by_key.entry(key).or_default().1 += 1;
        }
        let played = heard.len() + unread.len();
        if breaks.len() > played {
            let keys: Vec<String> = by_key
                .iter()
                .map(|(key, (broke, played))| {
                    let state = match self.keys.get(key) {
                        Some(Some(_)) => "",
                        Some(None) => ", silent",
                        None => ", not yet read",
                    };
                    format!("{key:08x} x{broke} ({played} played{state})")
                })
                .collect();
            eprintln!(
                "sound: {} things broken in one frame, {played} played: {}; {} voices before them",
                breaks.len(),
                keys.join(", "),
                self.out.with(|m| m.voice_count())
            );
        }
        for (at, key) in heard {
            let Some((slot, old)) = self.break_shots.post(1.0) else {
                continue;
            };
            if let Some(old) = old {
                self.out.with(|m| m.stop(old));
            }
            if let Some(voice) = self.play_key_at(key, at, 1.0) {
                self.break_shots.fill(slot, voice, 1.0);
            }
        }
        // Played once read, outside the pool, which keeps its voices.
        for (at, key) in unread {
            self.play_key(key, at);
        }
    }

    /// A blast going off at `at`, of template `of`: what its template's
    /// `SoundEffect` plays as it comes into being ([`blast_heard`]). True
    /// when the data decides it (its cue played, or nothing to play);
    /// false when it says nothing (no template known, no record, or a
    /// sound set the `Sounds` table has no row for), and the alpha's own
    /// blast stands in.
    fn play_blast(
        &mut self,
        at: Vec3,
        of: Option<Blasted>,
        db: Option<&m2_engine::world::Templates>,
    ) -> bool {
        if let Some(db) = db {
            self.prime_blasts(db);
        }
        let template = of.zip(db).and_then(|(b, db)| blast_template(db, b));
        let spawn = template
            .zip(db)
            .and_then(|(t, db)| db.spawn_sounds.get(&t).copied());
        let draw = self.random();
        let heard = blast_heard(spawn.as_ref(), &self.gun_cues, draw);
        let n = match heard {
            BlastHeard::Cue(cue) => {
                self.play_key(cue, at);
                0
            }
            BlastHeard::Silent => 1,
            BlastHeard::Unknown => 2,
        };
        self.blasts_heard[n] += 1;
        let [a, b, c] = self.blasts_heard;
        if (a + b + c) % 10 == 1 {
            eprintln!(
                "sound: {} blasts: {a} with their template's own cue, {b} silent as their \
                 template says, {c} with the beta's standing in",
                a + b + c
            );
        }
        heard != BlastHeard::Unknown
    }

    /// A message `message` (second operand `param`) an object of
    /// `template` sent from its model's state, at `at`: each event the
    /// 360's sound system starts for it
    /// ([`m2_engine::spawn_sound::object_event`]) plays the cue the
    /// `Sounds` table gives the template's `SoundEffect` set for it (the
    /// row whose `Param` is the wildcard, else the first: the buildings'
    /// rows sampled are all the wildcard's). True when one played. The
    /// events it stops are not followed: the cues play once
    /// (inferred).
    fn play_object_event(
        &mut self,
        at: Vec3,
        template: u32,
        message: u32,
        param: u32,
        db: Option<&m2_engine::world::Templates>,
    ) -> bool {
        let set = db
            .and_then(|db| db.spawn_sounds.get(&template))
            .map_or(0, |s| s.set);
        let mut played = false;
        for &(start, event) in m2_engine::spawn_sound::object_event(message) {
            if !start || set == 0 {
                continue;
            }
            let cue = self.gun_cues.cue_of(set, event);
            self.objects_heard[usize::from(cue.is_none())] += 1;
            if let Some(cue) = cue {
                self.play_key(cue, at);
                played = true;
            }
            let [a, b] = self.objects_heard;
            if (a + b) % 10 == 1 {
                eprintln!(
                    "sound: {} object events started: {a} with their set's own cue, {b} \
                     with no Sounds row (last: message {message:08x} {param:08x}, set \
                     {set:08x}, event {event:08x})",
                    a + b
                );
            }
        }
        played
    }

    /// An object of effect template `template` a model's state started
    /// coming into being at `at` ([`Sound::Created`]): its `SoundEffect`
    /// plays as for a blast ([`blast_heard`]); where the data says
    /// nothing, nothing is heard.
    fn play_created(&mut self, at: Vec3, template: u32, db: Option<&m2_engine::world::Templates>) {
        let spawn = db.and_then(|db| db.spawn_sounds.get(&template).copied());
        let draw = self.random();
        let n = match blast_heard(spawn.as_ref(), &self.gun_cues, draw) {
            BlastHeard::Cue(cue) => {
                match self.keys.get(&cue) {
                    // Started on its object, and let go with it.
                    Some(Some(found)) if found.plays_on() => {}
                    Some(found) => {
                        if found.is_some() {
                            self.effect_heard(cue);
                        }
                        self.play_key(cue, at);
                    }
                    None => {
                        self.ask_key(cue);
                        self.created_waiting.push((cue, at, Instant::now()));
                    }
                }
                0
            }
            BlastHeard::Silent => 1,
            BlastHeard::Unknown => 2,
        };
        self.created_heard[n] += 1;
        let [a, b, c] = self.created_heard;
        if (a + b + c) % 10 == 1 {
            eprintln!(
                "sound: {} state effects: {a} with their template's own cue, {b} silent as \
                 their template says, {c} silent for want of a Sounds row",
                a + b + c
            );
        }
    }

    /// Keeps the looping sounds of the effect `objects` there are now
    /// going: each on its object from as it comes into being until the
    /// object goes, as its template's `SoundEffect` says (a fire's crackle,
    /// a rocket's motor).
    ///
    /// From the 360 code: an effect is an object, whose sound starts as it
    /// comes into being (0x82403758), loops while its cue's record says to
    /// ([`m2_assets::voice::Record::loops`]), moves with it (0x823667B8)
    /// and is stopped as it goes (0x82403918), each start after its own
    /// wait and over its ramps ([`Play::as_recorded`]).
    ///
    /// Invented: a fire (a template named for fire or flame) plays at most
    /// [`CUE_COPIES`](m2_engine::sound_limits::CUE_COPIES) copies of one
    /// cue within [`SAME_PLACE`], a further one waiting until one of those
    /// goes; and the fires share a ceiling
    /// ([`m2_engine::audio::FIRE_CEILING`]) and half of the waves
    /// ([`m2_engine::audio::FIRE_WAVES`]). The 360 counts three copies
    /// only of an object's item sounds (0x82362470), and each effect is an
    /// object of its own, so it would play them all.
    pub fn burning(
        &mut self,
        objects: &[crate::particles::EffectObject],
        db: Option<&m2_engine::world::Templates>,
    ) {
        let gone: Vec<VoiceId> = {
            let there: HashSet<u64> = objects.iter().map(|o| o.id).collect();
            let gone = self.burning.extract_if(|id, _| !there.contains(id));
            gone.flat_map(|(_, b)| b.voices).collect()
        };
        if !gone.is_empty() {
            self.out
                .with(|m| gone.into_iter().for_each(|v| m.let_go(v)));
        }
        let Some(db) = db else { return };
        let mut held_back = 0;
        for o in objects {
            if let Some(b) = self.burning.get_mut(&o.id) {
                b.at = o.at;
                let voices = &b.voices;
                self.out
                    .with(|m| voices.iter().for_each(|&v| m.set_position(v, o.at)));
                continue;
            }
            let spawn = db.spawn_sounds.get(&o.template);
            let BlastHeard::Cue(cue) = blast_heard(spawn, &self.gun_cues, 0.0) else {
                continue;
            };
            let Some(found) = self.keys.get(&cue).cloned() else {
                self.ask_key(cue);
                continue;
            };
            let Some(found) = found.filter(|f| f.plays_on()) else {
                continue;
            };
            let fire = db.names.get(&o.template).is_some_and(|n| is_fire(n));
            let copies = |b: &&Burning| b.cue == cue && b.at.distance(o.at) <= SAME_PLACE;
            let most = usize::from(m2_engine::sound_limits::CUE_COPIES);
            if fire && self.burning.values().filter(copies).count() >= most {
                held_back += 1;
                continue;
            }
            // A mix's tracks each on their own, as the 360 starts a wave
            // for each.
            let voices: Vec<VoiceId> = match &found.layers {
                Some(layers) => layers
                    .iter()
                    .filter_map(|l| self.start_effect(o, cue, &l.sounds, l.start, fire))
                    .collect(),
                None => self
                    .start_effect(o, cue, &found, 0.0, fire)
                    .into_iter()
                    .collect(),
            };
            if voices.is_empty() {
                continue;
            }
            self.burning.insert(
                o.id,
                Burning {
                    voices,
                    fire,
                    cue,
                    at: o.at,
                },
            );
            self.effect_heard(cue);
        }
        self.watch_fires(held_back);
    }

    /// Starts one record's sound of effect object `o`'s cue `cue`, `after`
    /// seconds from now and its own wait: looping where its record does.
    fn start_effect(
        &mut self,
        o: &crate::particles::EffectObject,
        cue: u32,
        found: &KeySounds,
        after: f32,
        fire: bool,
    ) -> Option<VoiceId> {
        let buffer = found.start(self.random()).cloned()?;
        let (gain, pitch) = found.started(self.random(), self.random());
        let mut play = Play {
            pitch,
            fire: fire.then_some(o.id),
            looping: found.plays_on(),
            ..Play::at(buffer, o.at).gain(gain)
        };
        if let Some(f) = found.falloff {
            play = play.falloff(f);
        }
        if let Some(r) = found.record() {
            play = play.as_recorded(r, self.random());
        }
        play.wait += after;
        eprintln!(
            "sound: effect {} ({:08x}) sounds at {:.1}: cue {cue:08x}, sound {:08x}{}, level \
             {gain:.2}, after {:.2} s, in over {:.1} s, out over {:.1} s",
            o.id,
            o.template,
            o.at,
            play.buffer.hash,
            if play.looping { "" } else { " (once)" },
            play.wait,
            play.ramps.0,
            play.ramps.1
        );
        Some(self.out.with(|m| m.play(play)))
    }

    /// For a play test: while fires are heard, logs every [`FIRE_LOG`] how
    /// many played at once, on how many waves, and the whole mix's peaks
    /// after and before its limiter, and once more as the last goes out.
    fn watch_fires(&mut self, held_back: usize) {
        let burning = &self.burning;
        let (fires, waves) = self.out.with(|m| {
            let heard = |b: &&Burning| b.fire && b.voices.iter().any(|&v| m.is_heard(v));
            (burning.values().filter(heard).count(), m.fire_voices())
        });
        if waves > 0 && self.fire_watch.is_none() {
            self.fire_watch = Some(FireWatch {
                since: Instant::now(),
                peaks: (0.0, 0.0),
                fires: 0,
                waves: 0,
                held_back: 0,
            });
        }
        let Some(w) = &mut self.fire_watch else {
            return;
        };
        w.fires = w.fires.max(fires);
        w.waves = w.waves.max(waves);
        w.held_back = w.held_back.max(held_back);
        if waves == 0 || w.since.elapsed() >= FIRE_LOG {
            eprintln!(
                "sound: fires: most {} playing at once ({} copies held back), mix peak {:.2} \
                 (over 1 clips), {:.2} before the limiter, most waves {} of {}",
                w.fires,
                w.held_back,
                w.peaks.0,
                w.peaks.1,
                w.waves,
                m2_engine::audio::FIRE_WAVES
            );
            self.fire_watch = None;
        }
    }

    /// Starts reading every blast template's own cue, once a template
    /// database is at hand, so that the first blast of each is heard on
    /// time.
    fn prime_blasts(&mut self, db: &m2_engine::world::Templates) {
        if self.blasts_primed {
            return;
        }
        self.blasts_primed = true;
        let mut cues: Vec<u32> = db
            .ordnance
            .blasts
            .keys()
            .filter_map(|t| db.spawn_sounds.get(t))
            .filter_map(|s| match blast_heard(Some(s), &self.gun_cues, 0.0) {
                BlastHeard::Cue(c) => Some(c),
                _ => None,
            })
            .collect();
        cues.sort_unstable();
        cues.dedup();
        eprintln!(
            "sound: {} blast templates, {} cues of their own to read",
            db.ordnance.blasts.len(),
            cues.len()
        );
        for cue in cues {
            self.ask_key(cue);
        }
    }

    /// Plays what sound key `key` plays at `at`, as its cue's volume has
    /// it; a key not yet read is read on a thread, and played once read
    /// if still fresh ([`KEY_FRESH`]). A key that nothing answers stays
    /// silent: no other sound stands in for it.
    fn play_key(&mut self, key: u32, at: Vec3) {
        let _ = self.play_key_at(key, at, 1.0);
    }

    /// [`play_key`](Self::play_key) at `level` of its usual.
    /// One frame of the one-shot pools and the shot copies: slots and
    /// copies whose sound finished are freed, and the pools' slots grow a
    /// frame older (0x8235EEB8; the finished list, 0x8235CD20).
    fn one_shot_frame(&mut self) {
        let out = &self.out;
        for pool in self.one_shots.iter_mut().chain([&mut self.break_shots]) {
            pool.free_finished(|v| !out.with(|m| m.is_playing(v)));
            pool.age();
        }
        let mut ended = Vec::new();
        for (&(shooter, cue), voices) in &mut self.shot_voices {
            voices.retain(|&v| {
                let on = out.with(|m| m.is_playing(v));
                if !on {
                    ended.push((shooter, cue));
                }
                on
            });
        }
        self.shot_voices.retain(|_, v| !v.is_empty());
        for (shooter, cue) in ended {
            self.cue_refs.finished(shooter, cue);
        }
    }

    /// A contact's or a hit's cue `key` at `level`, through its one-shot
    /// pool by `level` x `priority` (0x82361DB8): into a free slot, else
    /// over the oldest no louder (its sound stopped), else not heard. A
    /// cue not yet read plays when it is, outside the pool.
    fn play_one_shot(&mut self, key: u32, at: Vec3, level: f32, priority: f32, hit: bool) {
        let value = level * priority;
        let pool = usize::from(hit);
        let Some((slot, old)) = self.one_shots[pool].post(value) else {
            self.limited.0 += 1;
            if self.limited.0 % 20 == 1 {
                eprintln!(
                    "sound: {} one-shots dropped, their pool full of louder ones",
                    self.limited.0
                );
            }
            return;
        };
        if let Some(old) = old {
            self.out.with(|m| m.stop(old));
        }
        if let Some(voice) = self.play_key_at(key, at, level) {
            self.one_shots[pool].fill(slot, voice, value);
        }
    }

    fn play_key_at(&mut self, key: u32, at: Vec3, level: f32) -> Option<VoiceId> {
        self.play_key_in(key, at, level, 0.0)
    }

    /// [`play_key_at`](Self::play_key_at) for someone with `water` of them
    /// under water ([`KeySounds::wet`]).
    fn play_key_in(&mut self, key: u32, at: Vec3, level: f32, water: f32) -> Option<VoiceId> {
        match self.keys.get(&key) {
            Some(Some(found)) => {
                let found = found.clone();
                let pick = self.random();
                if let Some(buffer) = found.wet(water, pick).or_else(|| found.pick(pick).cloned()) {
                    eprintln!(
                        "sound: key {key:08x}, sound {:08x} ({:.2} s) at {at:.1}, {water:.2} under water",
                        buffer.hash,
                        buffer.seconds()
                    );
                    let (gain, pitch) = found.started(self.random(), self.random());
                    let gain = gain * level;
                    eprintln!(
                        "sound: key {key:08x} starts at level {gain:.4}, rate {pitch:.4} \
                         (its record's ranges: {:?})",
                        found.start
                    );
                    let play = Play {
                        pitch,
                        ..Play::at(buffer, at).gain(gain)
                    };
                    let play = match found.falloff {
                        Some(f) => play.falloff(f),
                        None => play,
                    };
                    let play = match found.record() {
                        Some(r) => play.as_recorded(r, self.random()),
                        None => play,
                    };
                    return Some(self.out.with(|m| m.play(play)));
                }
                None
            }
            Some(None) => {
                eprintln!("sound: key {key:08x}: nothing found for it, silent");
                None
            }
            None => {
                if self.install.is_none() {
                    self.keys.insert(key, None);
                    return None;
                }
                self.key_waiting.push((key, at, water, Instant::now()));
                self.ask_key(key);
                None
            }
        }
    }

    /// A gun's shot at `at`, of sound set `set`, by the hero or someone
    /// else (`npc`, numbered `shooter`, whose variation of the shot it
    /// plays where the set has variants,
    /// [`m2_engine::sound_limits::Variations`]): the cue the `Sounds` table
    /// gives it (someone else's shot falls back to the hero's cue if its
    /// own plays nothing), at most three copies of it at once on the
    /// shooter ([`m2_engine::sound_limits::CueRefs`]).
    /// False when no cue of its is read yet or none plays anything: the
    /// rifle's shot stands in. A cue not yet read is read on a thread.
    fn play_shot(&mut self, at: Vec3, set: Option<u32>, npc: bool, shooter: u32) -> bool {
        let Some(set) = set else { return false };
        if let Some(cue) = self.gun_cues.spin(set, npc) {
            return self.spin(cue, set, npc, at);
        }
        // The shooter's variation (0x82360FA8): an integer draw of the
        // engine's, uniform over 0 to 29 so both % 5 and % 6 are even.
        let draw = (self.random() * 30.0) as u32;
        let variation = self.variations.of(shooter, set, draw);
        let own = self.gun_cues.shot_by(set, npc, variation);
        let event = if npc {
            m2_engine::gun_sounds::FIRE_NPC
        } else {
            m2_engine::gun_sounds::FIRE
        };
        if !self.gun_cues.variants(set, event).is_empty()
            && self.variations_heard.insert((set, variation))
        {
            eprintln!(
                "sound: variation {} (variant_{}) of set {set:08x} heard, shooter {shooter}: cue {:08x}",
                variation,
                variation + 1,
                own.unwrap_or(0)
            );
        }
        let hero = npc
            .then(|| self.gun_cues.cue(set, m2_engine::gun_sounds::FIRE))
            .flatten();
        for cue in [own, hero].into_iter().flatten() {
            match self.keys.get(&cue) {
                Some(Some(found)) => {
                    let found = found.clone();
                    let pick = self.random();
                    let Some(buffer) = found.pick(pick).cloned() else {
                        continue;
                    };
                    // As far as its cue's record carries (the carbine's 29
                    // to 1000 m), else the mixer's default; levelled.
                    let gain = self.shot_volume(cue, &found);
                    // The log names each of the hero's shots, and each
                    // cue the first time anyone's plays it.
                    let first = self.shots_heard.insert(cue);
                    if first || !npc {
                        let ear = self.out.with(|m| m.listener());
                        let punch = self.punches.get(&cue).copied().unwrap_or(0.0);
                        let tail = self.gun_cues.cue(set, m2_engine::gun_sounds::FIRE_TAIL);
                        let tail = match tail {
                            None => TailHeard::NoRow,
                            Some(tail) => match self.keys.get(&tail) {
                                None => TailHeard::Unread(tail),
                                Some(None) => TailHeard::Silent(tail),
                                Some(Some(k)) => TailHeard::Found(tail, &k.how),
                            },
                        };
                        let shot = ShotHeard {
                            tail,
                            set,
                            npc,
                            cue,
                            gain,
                            punch,
                            distance: at.distance(ear),
                        };
                        eprintln!("{}", shot.line(&buffer, &found, first));
                    }
                    let play = Play::at(buffer, at).gain(gain);
                    let play = match found.falloff {
                        Some(f) => play.falloff(f),
                        None => play,
                    };
                    // At most three copies of a cue on one shooter: a
                    // fourth stops the oldest first (0x82362470).
                    let (stop, counted) = self.cue_refs.start(shooter, cue);
                    let copies = self.shot_voices.entry((shooter, cue)).or_default();
                    if stop && let Some(oldest) = copies.pop_front() {
                        // Its end counts down, as the 360's finished list
                        // tells it.
                        self.out.with(|m| m.stop(oldest));
                        self.cue_refs.finished(shooter, cue);
                        self.limited.1 += 1;
                        if self.limited.1 % 50 == 1 {
                            eprintln!(
                                "sound: {} shot copies stopped for a fourth of the same cue on \
                                 one shooter",
                                self.limited.1
                            );
                        }
                    }
                    let voice = self.out.with(|m| m.play(play));
                    if counted {
                        copies.push_back(voice);
                    }
                    return true;
                }
                Some(None) => {}
                None => {
                    if self.install.is_none() {
                        self.keys.insert(cue, None);
                        continue;
                    }
                    self.ask_key(cue);
                    return false;
                }
            }
        }
        false
    }

    /// A sound of her gun of sound set `set` heard as her own (flat), at
    /// its volume: its reload cue ([`GunCues::reload`]) or the cue it plays
    /// taken up (`equip_pickup`), `what` saying which. A cue not yet read
    /// is read on a thread and this one goes unheard.
    /// Whether sound key `key` has been read and finds a sound.
    fn key_found(&self, key: u32) -> bool {
        matches!(self.keys.get(&key), Some(Some(_)))
    }

    fn play_flat(&mut self, what: &str, set: Option<u32>, cue: Option<u32>) {
        let Some(cue) = cue else {
            return;
        };
        match self.keys.get(&cue) {
            Some(Some(found)) => {
                let found = found.clone();
                let pick = self.random();
                if let Some(buffer) = found.pick(pick).cloned() {
                    if self.shots_heard.insert(cue) {
                        eprintln!(
                            "sound: {what}, set {:08x}, cue {cue:08x}: sound {:08x} ({:.2} s)",
                            set.unwrap_or(0),
                            buffer.hash,
                            buffer.seconds()
                        );
                    }
                    self.out
                        .with(|m| m.play(Play::flat(buffer).gain(found.volume.clamp(0.0, 2.0))));
                }
            }
            Some(None) => {}
            None => {
                if self.install.is_some() {
                    self.ask_key(cue);
                }
            }
        }
    }
    /// A spinning gun of sound set `set` fired a round at `at`: its loop
    /// (`cue`) plays on, moved to `at`, or starts. Whether it is heard.
    fn spin(&mut self, cue: u32, set: u32, npc: bool, at: Vec3) -> bool {
        let now = Instant::now();
        if let Some(s) = self
            .spins
            .iter_mut()
            .find(|s| s.set == set && s.npc == npc && s.at.distance(at) < SPIN_SAME)
        {
            s.at = at;
            s.last = now;
            let voice = s.voice;
            self.out.with(|m| m.set_position(voice, at));
            return true;
        }
        match self.keys.get(&cue) {
            Some(Some(found)) => {
                let found = found.clone();
                let Some(buffer) = found.pick(0.0).cloned() else {
                    return false;
                };
                if self.shots_heard.insert(cue) {
                    eprintln!(
                        "sound: spin, set {set:08x}{}, loop {cue:08x}: sound {:08x} ({:.2} s)",
                        if npc { " (not the hero)" } else { "" },
                        buffer.hash,
                        buffer.seconds()
                    );
                }
                let gain = self.shot_volume(cue, &found);
                let play = Play::at(buffer, at).looped().gain(gain);
                let play = match found.falloff {
                    Some(f) => play.falloff(f),
                    None => play,
                };
                let voice = self.out.with(|m| m.play(play));
                self.spins.push(Spin {
                    voice,
                    set,
                    npc,
                    at,
                    last: now,
                });
                true
            }
            Some(None) => false,
            None => {
                if self.install.is_none() {
                    self.keys.insert(cue, None);
                } else {
                    self.ask_key(cue);
                }
                false
            }
        }
    }

    /// Stops the loops whose let-go never came ([`SPIN_LOST`]).
    fn spins_stopped(&mut self) {
        let now = Instant::now();
        let (done, going): (Vec<Spin>, Vec<Spin>) = self
            .spins
            .drain(..)
            .partition(|s| now.duration_since(s.last).as_secs_f32() > SPIN_LOST);
        self.spins = going;
        self.spins_end(done);
    }

    /// Stops loops `done`, each with its tail (`weapon_fire_tail`), where
    /// read.
    fn spins_end(&mut self, done: Vec<Spin>) {
        for s in done {
            self.out.with(|m| m.stop(s.voice));
            let Some(tail) = self.gun_cues.cue(s.set, m2_engine::gun_sounds::FIRE_TAIL) else {
                continue;
            };
            match self.keys.get(&tail) {
                Some(Some(found)) => {
                    let found = found.clone();
                    if let Some(buffer) = found.pick(0.0).cloned() {
                        let gain = self.shot_volume(tail, &found);
                        let play = Play::at(buffer, s.at).gain(gain);
                        let play = match found.falloff {
                            Some(f) => play.falloff(f),
                            None => play,
                        };
                        self.out.with(|m| m.play(play));
                    }
                }
                Some(None) => {}
                None => {
                    if self.install.is_some() {
                        self.ask_key(tail);
                    }
                }
            }
        }
    }

    /// The gain gun cue `cue` (read as `found`) plays at: its volume,
    /// levelled ([`m2_engine::gun_sounds::shot_gain`]).
    fn shot_volume(&mut self, cue: u32, found: &KeySounds) -> f32 {
        let punch = *self.punches.entry(cue).or_insert_with(|| found.punch());
        m2_engine::gun_sounds::shot_gain(found.volume, punch)
    }

    /// Starts reading what sound key `key` plays on a thread, once.
    fn ask_key(&mut self, key: u32) {
        let Some(install) = self.install.clone() else {
            return;
        };
        // Read once, whatever is heard meanwhile.
        if !self.key_asked.insert(key) {
            return;
        }
        let tx = self.key_loads.0.clone();
        let tables = self.key_tables.clone();
        std::thread::spawn(move || {
            let found = install.open_world().ok().and_then(|mut source| {
                let tables = held_tables(&tables, &mut source);
                KeySounds::resolve(&mut source, &tables, key)
            });
            match &found {
                Some(k) => eprintln!("sound: key {key:08x} plays {}", k.how),
                None => eprintln!(
                    "sound: key {key:08x} is no cue of the world's cue tables, no bank \
                             and no block: not played (survey find:{key:08x} on the PC names it)"
                ),
            }
            drop(tx.send((key, found)));
        });
    }

    /// Takes in the sound keys read, and plays the breaks that waited for
    /// them while still fresh.
    fn keys_loaded(&mut self) {
        while let Ok((key, found)) = self.key_loads.1.try_recv() {
            self.keys.insert(key, found.map(Arc::new));
        }
        let waiting = std::mem::take(&mut self.ui_key_waiting);
        for (cue, key) in waiting {
            match self.keys.get(&key).cloned() {
                Some(Some(found)) => self.play_flat_key(&cue, &found),
                Some(None) => eprintln!("ui sound: {cue} not found"),
                None => self.ui_key_waiting.push((cue, key)),
            }
        }
        let now = Instant::now();
        for (cue, at, when) in std::mem::take(&mut self.created_waiting) {
            match self.keys.get(&cue) {
                _ if now.duration_since(when) >= KEY_FRESH => {}
                None => self.created_waiting.push((cue, at, when)),
                Some(Some(found)) if !found.plays_on() => {
                    self.effect_heard(cue);
                    self.play_key(cue, at);
                }
                Some(_) => {}
            }
        }
        let waiting = std::mem::take(&mut self.key_waiting);
        for (key, at, water, when) in waiting {
            if !self.keys.contains_key(&key) {
                if now.duration_since(when) < KEY_FRESH {
                    self.key_waiting.push((key, at, water, when));
                }
                continue;
            }
            if now.duration_since(when) < KEY_FRESH {
                let _ = self.play_key_in(key, at, 1.0, water);
            }
        }
    }

    /// Runs the engine of the vehicle being driven (`None`: on foot) for
    /// `dt` seconds: its bank's steady loops crossfaded and pitched as it
    /// revs with speed and throttle, its start and stop sounds as it is
    /// got in and out of. A bank is read the first time it's driven.
    pub fn engine(&mut self, driving: Option<EngineInput>, dt: f32) {
        self.sound_horn(driving);
        if self
            .engine
            .as_ref()
            .is_some_and(|e| Some((e.bank, e.set)) != driving.map(|d| (d.bank, d.set)))
            && let Some(e) = self.engine.take()
        {
            let off = engine_cues(&self.gun_cues, e.set)
                .1
                .filter(|c| self.key_found(*c));
            self.out.with(|m| {
                for v in e.voices.iter().chain(e.tyres.iter().flat_map(|t| &t.1)) {
                    m.stop(v.0);
                }
                for id in e.moving.iter().flat_map(Moving::voices) {
                    m.stop(id);
                }
                if off.is_none()
                    && let Some(stop) = &e.sounds.stop
                {
                    m.play(Play::flat(stop.clone()).gain(ENGINE_GAIN));
                }
            });
            self.play_flat("engine off", Some(e.set), off);
        }
        let Some(input) = driving else {
            return;
        };
        if self.engine.is_none() {
            // Being read, or without engine sounds: its set's cues need none
            // of its bank's.
            let sounds = match self.engine_sounds(input.bank) {
                Some(sounds) => sounds,
                None if self.silent.contains(&input.bank)
                    && self
                        .cue_of(input.set, m2_engine::spawn_sound::ENGINE_LOOP_EVENT)
                        .is_some() =>
                {
                    Arc::default()
                }
                None => return,
            };
            // The set's start and stop, read ahead; the engine waits for
            // its start.
            let (start, off) = engine_cues(&self.gun_cues, input.set);
            let horn = horn_cue(&self.gun_cues, input.set);
            for c in [start, off, horn].into_iter().flatten() {
                if !self.keys.contains_key(&c) {
                    self.ask_key(c);
                }
            }
            if start.is_some_and(|c| !self.keys.contains_key(&c)) && self.install.is_some() {
                return;
            }
            // Its set's engine cue, read first where there is one.
            while let Ok((key, cue)) = self.engine_cue_loads.1.try_recv() {
                eprintln!(
                    "engine: cue {key:08x}: {} tracks",
                    cue.as_ref().map_or(0, |c| c.tracks.len())
                );
                self.engine_cues.insert(key, cue.map(Arc::new));
            }
            let looped = (input.set != 0)
                .then(|| {
                    self.gun_cues
                        .cue_of(input.set, m2_engine::spawn_sound::ENGINE_LOOP_EVENT)
                })
                .flatten();
            if let (Some(key), Some(install)) = (looped, self.install.clone())
                && !self.engine_cues.contains_key(&key)
            {
                if self.key_asked.insert(key ^ ENGINE_CUE_ASKED) {
                    let tx = self.engine_cue_loads.0.clone();
                    let tables = self.key_tables.clone();
                    std::thread::spawn(move || {
                        let cue = install.open_world().ok().and_then(|mut source| {
                            let tables = held_tables(&tables, &mut source);
                            EngineCue::read(&mut source, &tables, key)
                        });
                        drop(tx.send((key, cue)));
                    });
                }
                return;
            }
            let cue = looped.and_then(|k| self.engine_cues.get(&k).cloned().flatten());
            let rolling = (input.set != 0)
                .then(|| {
                    self.gun_cues
                        .cue_of(input.set, m2_engine::spawn_sound::TYRE_LOOP_EVENT)
                })
                .flatten();
            if let (Some(key), Some(install)) = (rolling, self.install.clone())
                && !self.engine_cues.contains_key(&key)
                && self.key_asked.insert(key ^ ENGINE_CUE_ASKED)
            {
                let tx = self.engine_cue_loads.0.clone();
                let tables = self.key_tables.clone();
                std::thread::spawn(move || {
                    let cue = install.open_world().ok().and_then(|mut source| {
                        let tables = held_tables(&tables, &mut source);
                        EngineCue::read(&mut source, &tables, key)
                    });
                    drop(tx.send((key, cue)));
                });
            }
            let start = start.filter(|c| self.key_found(*c));
            if start.is_none()
                && let Some(start) = &sounds.start
            {
                self.out
                    .with(|m| m.play(Play::flat(start.clone()).gain(ENGINE_GAIN)));
            }
            let voices = match &cue {
                Some(c) => self.loop_tracks(c, None),
                None => self.out.with(|m| {
                    sounds
                        .loops
                        .iter()
                        .map(|(buffer, _)| {
                            let play = Play::flat(buffer.clone()).looped().gain(0.0);
                            (m.play(play), 1.0, 1.0)
                        })
                        .collect()
                }),
            };
            eprintln!(
                "engine: set {:08x}, cue {}, speed measured against {:.2} m/s",
                input.set,
                looped.map_or("none".to_owned(), |k| format!("{k:08x}")),
                input.top
            );
            self.play_flat("engine start", Some(input.set), start);
            // The sounds of its driving, read ahead.
            for event in DRIVE_EVENTS {
                let cue = (input.set != 0)
                    .then(|| self.gun_cues.cue_of(input.set, event))
                    .flatten();
                if let Some(cue) = cue {
                    self.moving_cue(cue);
                }
            }
            self.engine = Some(Engine {
                cue,
                tyres: None,
                tyre_key: rolling,
                load: 0.0,
                bank: input.bank,
                set: input.set,
                sounds,
                voices,
                drive: Default::default(),
                moving: Vec::new(),
                rpm: 0.0,
                running: 0.0,
            });
        }
        if let Some(mut e) = self.engine.take() {
            self.run_engine(&mut e, input, dt);
            self.engine = Some(e);
        }
    }

    /// Moves the running engine `e`'s sounds by its vehicle's `input`.
    fn run_engine(&mut self, e: &mut Engine, input: EngineInput, dt: f32) {
        e.running += dt;
        let load = input.throttle.abs().min(1.0);
        // The cue's load, as the 360's gearbox moves it (0x82368080): to
        // the throttle held to 0 to 1, 0 braking, a step of the frame
        // over the set's `LoadTransitionTime`. A set without a gearbox
        // keeps the invented ease toward the throttle's size.
        e.load = match input.load_time {
            Some(t) => {
                use m2_engine::sound_gears::{ease_load, load_target};
                ease_load(e.load, load_target(input.throttle, input.braking), dt, t)
            }
            None => e.load + (load - e.load) * (dt * ENGINE_EASE).min(1.0),
        };
        // The tyres join as soon as they are read.
        while let Ok((key, cue)) = self.engine_cue_loads.1.try_recv() {
            self.engine_cues.insert(key, cue.map(Arc::new));
        }
        if e.tyres.is_none()
            && let Some(cue) = e
                .tyre_key
                .and_then(|k| self.engine_cues.get(&k).cloned().flatten())
        {
            let voices = self.loop_tracks(&cue, None);
            e.tyres = Some((cue, voices));
        }
        let events = e.drive.step(
            input.throttle,
            input.speed,
            input.braking,
            input.airborne,
            input.wheeled,
            dt,
        );
        let params = input.params(e.load, &e.drive);
        for event in events {
            self.drive_event(e, event);
        }
        self.run_moving(&mut e.moving, &params, input.gain, dt);
        if let Some((cue, voices)) = &e.tyres {
            self.move_tracks(voices, &cue.mix(&params), 1.0, None);
        }
        if let Some(cue) = &e.cue {
            let fade = (e.running / ENGINE_FADE_IN).min(1.0);
            self.move_tracks(&e.voices, &cue.mix(&params), fade * input.gain, None);
            return;
        }
        let want = (input.speed.abs() / input.top.max(1.0)).min(1.0) * 0.8 + load * 0.2;
        e.rpm += (want - e.rpm) * (dt * ENGINE_EASE).min(1.0);
        let fade = (e.running / ENGINE_FADE_IN).min(1.0);
        let gain = ENGINE_GAIN * fade * (0.85 + 0.15 * load) * input.gain;
        let mix = Engine::mix(&e.sounds, e.rpm);
        self.move_tracks(&e.voices, &mix, gain, None);
    }

    /// Starts a loop of each of `cue`'s tracks, silent until it is moved
    /// ([`Self::move_tracks`]): at `at`, or flat.
    fn loop_tracks(&mut self, cue: &EngineCue, at: Option<Vec3>) -> Vec<Drawn> {
        cue.tracks
            .iter()
            .map(|t| {
                let (level, rate) = t.started(self.random(), self.random());
                let sound = t.sound.clone();
                let play = match (at, t.falloff) {
                    (Some(at), Some(f)) => Play::at(sound, at).falloff(f),
                    (Some(at), None) => Play::at(sound, at),
                    (None, _) => Play::flat(sound),
                };
                let id = self.out.with(|m| m.play(play.looped().gain(0.0)));
                (id, level, rate)
            })
            .collect()
    }

    /// Sets `voices`' gains and rates to `mix`, each by what its start
    /// drew, the gains by `gain` too, and puts them at `at`.
    fn move_tracks(&self, voices: &[Drawn], mix: &[(f32, f32)], gain: f32, at: Option<Vec3>) {
        self.out.with(|m| {
            for (&(id, level, rate), &(g, pitch)) in voices.iter().zip(mix) {
                if let Some(at) = at {
                    m.set_position(id, at);
                }
                m.set_gain(id, (g * level).min(1.0) * gain);
                m.set_pitch(id, pitch * rate);
            }
        });
    }

    /// Starts or stops a sound of the driving of `e`
    /// ([`m2_engine::sound_gears::DriveSounds`]): its set's cue for the
    /// event, nothing standing in for one it lacks.
    fn drive_event(&mut self, e: &mut Engine, event: m2_engine::sound_gears::DriveEvent) {
        use m2_engine::sound_gears::DriveEvent;
        let (of, starts) = match event {
            DriveEvent::Start(of) => (of, true),
            DriveEvent::Stop(of) => (of, false),
        };
        // One at a time of each: a start over one still playing ends it.
        for old in e.moving.extract_if(.., |m| m.event == of) {
            self.out.with(|m| old.voices().for_each(|id| m.stop(id)));
        }
        if !starts || e.set == 0 {
            return;
        }
        let key = self.gun_cues.cue_of(e.set, of);
        if self.drives_heard.insert((e.set, of)) {
            eprintln!(
                "engine: set {:08x}, event {of:08x}: {}",
                e.set,
                key.map_or("no cue, silent".to_owned(), |k| format!("cue {k:08x}"))
            );
        }
        if let Some(key) = key {
            e.moving.push(Moving {
                event: of,
                key,
                cue: None,
                time: 0.0,
            });
        }
    }

    /// Plays what of the driving is on (`moving`) `dt` seconds on: each
    /// track from when the cue's time comes to its start, moved by
    /// `params` and at `gain`. One played through goes.
    fn run_moving(&mut self, moving: &mut Vec<Moving>, params: &[(u32, f32)], gain: f32, dt: f32) {
        for m in moving.iter_mut() {
            if m.cue.is_none() {
                let Some(cue) = self.moving_cue(m.key) else {
                    continue;
                };
                let tracks = cue.tracks.len();
                m.cue = Some((cue, vec![None; tracks]));
            } else {
                m.time += dt;
            }
            let Some((cue, voices)) = &mut m.cue else {
                continue;
            };
            let mix = cue.mix(params);
            for ((track, voice), &(g, pitch)) in cue.tracks.iter().zip(voices).zip(&mix) {
                if let Some((id, level, rate)) = *voice {
                    self.out.with(|m| {
                        m.set_gain(id, (g * level).min(1.0) * gain);
                        m.set_pitch(id, pitch * rate);
                    });
                } else if m.time >= track.start {
                    let (level, rate) = track.started(self.random(), self.random());
                    let sound = track.take(self.random()).clone();
                    let play = Play {
                        gain: (g * level).min(1.0) * gain,
                        pitch: pitch * rate,
                        looping: track.loops,
                        ..Play::flat(sound)
                    };
                    let id = self.out.with(|m| m.play(play));
                    *voice = Some((id, level, rate));
                }
            }
        }
        moving.retain(|m| {
            m.cue.as_ref().is_none_or(|(_, voices)| {
                self.out.with(|out| {
                    voices
                        .iter()
                        .any(|v| v.is_none_or(|(id, ..)| out.is_playing(id)))
                })
            })
        });
    }

    /// The cue `key` of a sound of the driving, once read; the first ask
    /// reads it on a thread. One with no sound stays unread: silent.
    fn moving_cue(&mut self, key: u32) -> Option<Arc<EngineCue>> {
        self.read_cue(key, true)
    }

    /// Holds the horn of the vehicle driven while `driving` says it is
    /// held: its bank's own ([`EngineSounds::horn`]), else the resident
    /// bank's car's or lorry's, looped from the press to the release (each
    /// recording is one note held level, so it loops without a seam).
    fn sound_horn(&mut self, driving: Option<EngineInput>) {
        if let Some(rx) = &self.horns_loading
            && let Ok(h) = rx.try_recv()
        {
            self.spare_horns = Some(h);
            self.horns_loading = None;
        }
        let Some(input) = driving.filter(|d| d.horn) else {
            if let Some(id) = self.horn.take() {
                self.out.with(|m| m.stop(id));
            }
            return;
        };
        if self.horn.is_some() {
            return;
        }
        // Its sound set's horn, read ahead as the engine starts.
        if let Some(cue) = horn_cue(&self.gun_cues, input.set)
            && let Some(Some(found)) = self.keys.get(&cue).cloned()
        {
            let pick = self.random();
            if let Some(buffer) = found.pick(pick).cloned() {
                eprintln!(
                    "horn: set {:08x}, cue {cue:08x} ({:08x}, {:.2} s, looped)",
                    input.set,
                    buffer.hash,
                    buffer.seconds()
                );
                let play = Play::flat(buffer)
                    .looped()
                    .gain(found.volume.clamp(0.0, 2.0));
                self.horn = Some(self.out.with(|m| m.play(play)));
                return;
            }
        }
        let own = self
            .engine
            .as_ref()
            .filter(|e| e.bank == input.bank)
            .and_then(|e| e.sounds.horn.clone());
        let spare = self
            .spare_horns
            .as_ref()
            .and_then(|h| h[usize::from(input.heavy)].clone());
        let whose = if own.is_some() {
            "its bank's"
        } else if input.heavy {
            "the resident lorry's"
        } else {
            "the resident car's"
        };
        if let Some(buffer) = own.or(spare) {
            eprintln!(
                "horn: {whose} ({:08x}, {:.2} s, looped)",
                buffer.hash,
                buffer.seconds()
            );
            let play = Play::flat(buffer).looped().gain(HORN_GAIN);
            self.horn = Some(self.out.with(|m| m.play(play)));
        }
    }

    /// Bank `bank`'s engine sounds, once read (`None` while they're read,
    /// or if it has none); the first ask reads them on a thread.
    fn engine_sounds(&mut self, bank: u32) -> Option<Arc<EngineSounds>> {
        while let Ok((bank, sounds)) = self.engine_loads.1.try_recv() {
            if sounds.is_none() {
                self.silent.insert(bank);
            }
            self.engines.insert(bank, sounds.map(Arc::new));
        }
        if let Some(sounds) = self.engines.get(&bank) {
            return sounds.clone();
        }
        self.engines.insert(bank, None);
        if let Some(install) = self.install.clone() {
            let tx = self.engine_loads.0.clone();
            std::thread::spawn(move || drop(tx.send((bank, load_engine(&install, bank)))));
        }
        None
    }

    /// Engine cue `key`, once read; the first ask reads it on a thread.
    fn engine_cue(&mut self, key: u32) -> Option<Arc<EngineCue>> {
        self.read_cue(key, false)
    }

    /// Cue `key`, once read: only a loop, or `any`
    /// ([`EngineCue::read_any`]).
    fn read_cue(&mut self, key: u32, any: bool) -> Option<Arc<EngineCue>> {
        while let Ok((k, cue)) = self.engine_cue_loads.1.try_recv() {
            self.engine_cues.insert(k, cue.map(Arc::new));
        }
        if let Some(cue) = self.engine_cues.get(&key) {
            return cue.clone();
        }
        let install = self.install.clone()?;
        if self.key_asked.insert(key ^ ENGINE_CUE_ASKED) {
            let tx = self.engine_cue_loads.0.clone();
            let tables = self.key_tables.clone();
            std::thread::spawn(move || {
                let cue = install.open_world().ok().and_then(|mut source| {
                    let tables = held_tables(&tables, &mut source);
                    if any {
                        EngineCue::read_any(&mut source, &tables, key)
                    } else {
                        EngineCue::read(&mut source, &tables, key)
                    }
                });
                if cue.is_none() {
                    eprintln!("engine: cue {key:08x} finds no sound: not played");
                }
                drop(tx.send((key, cue)));
            });
        }
        None
    }

    /// Keeps the engines of the vehicles in `near` heard where they are:
    /// each one's set's cue for others' engines, moved by its speed, for
    /// as far as that cue's records carry from `ear`. One gone from the
    /// list or past that falls silent.
    pub fn others_engines(&mut self, near: &[HeardEngine], ear: Vec3) {
        let gone: Vec<usize> = self
            .others
            .iter()
            .filter(|(i, (cue, _))| {
                !near
                    .iter()
                    .any(|n| n.id == **i && n.at.distance(ear) <= cue.reach())
            })
            .map(|(i, _)| *i)
            .collect();
        for i in gone {
            if let Some((_, voices)) = self.others.remove(&i) {
                self.out
                    .with(|m| voices.into_iter().for_each(|v| m.stop(v.0)));
            }
        }
        for n in near {
            if !self.others.contains_key(&n.id) {
                let Some(cue) = self
                    .gun_cues
                    .cue_of(n.set, m2_engine::spawn_sound::OTHERS_ENGINE_EVENT)
                    .and_then(|k| self.engine_cue(k))
                    .filter(|c| n.at.distance(ear) <= c.reach())
                else {
                    continue;
                };
                let voices = self.loop_tracks(&cue, Some(n.at));
                self.others.insert(n.id, (cue, voices));
            }
            if let Some((cue, voices)) = self.others.get(&n.id) {
                // Every value the cue's curves read, not the speed alone:
                // a curve whose value is not given is passed over, so the
                // tyres' skid track (on the slide and the surface) had
                // played under every car in traffic (playtest 2026-11-14:
                // "traffic sounds like it brakes forever").
                self.move_tracks(voices, &cue.mix(&n.params()), n.gain, Some(n.at));
            }
        }
    }

    /// Starts fly-past cue `cue` of sound set `set`, read as `found`, at
    /// `at` ([`flybys`](Self::flybys)): one that loops as its record has
    /// it, a mix that plays on a voice a track.
    fn start_flyby(&mut self, (cue, set): (u32, u32), found: &KeySounds, at: Vec3) -> Vec<VoiceId> {
        // The row gives the cue's hash: no name to go by.
        let loops = object_cue_loops(found, "").is_some();
        let parts: Vec<(&KeySounds, f32, bool)> = match &found.layers {
            Some(l) => l
                .iter()
                .map(|l| (&l.sounds, l.start, l.sounds.plays_on()))
                .collect(),
            None => vec![(found, 0.0, loops)],
        };
        let mut voices = Vec::new();
        for (sounds, after, looping) in parts {
            let pick = self.random();
            let (gain, pitch) = sounds.started(self.random(), self.random());
            let Some(buffer) = sounds.pick(pick).cloned() else {
                continue;
            };
            let mut play = Play {
                pitch,
                looping,
                ..Play::at(buffer, at).gain(gain)
            };
            if let Some(f) = sounds.falloff.or(found.falloff) {
                play = play.falloff(f);
            }
            if loops && let Some(r) = sounds.record() {
                play = play.as_recorded(r, self.random());
            }
            play.wait += after;
            eprintln!(
                "sound: fly-past, set {set:08x}, cue {cue:08x}: sound {:08x} ({:.2} s{}) at \
                 {at:.0}, level {gain:.4}, rate {pitch:.4} (its record's ranges: {:?}), in over \
                 {:.1} s, out over {:.1} s",
                play.buffer.hash,
                play.buffer.seconds(),
                if looping { ", looped" } else { "" },
                sounds.start,
                play.ramps.0,
                play.ramps.1
            );
            voices.push(self.out.with(|m| m.play(play)));
        }
        voices
    }

    /// Whether sound set `set` has a row for a fly-past
    /// (`--flyby-sound-check`, as the next four).
    pub fn has_flyby(&self, set: u32) -> bool {
        (self.gun_cues)
            .cue_of(set, m2_engine::spawn_sound::FLYBY_EVENT)
            .is_some()
    }

    /// How many tracks of set `set`'s fly-past cue loop (0: it plays once,
    /// [`object_cue_loops`]) and its longest sound, seconds: `None` while it is being read, `Some(None)`
    /// for one with no sound.
    pub fn flyby_cue(&mut self, set: u32) -> Option<Option<(usize, f32)>> {
        self.keys_loaded();
        let cue = (self.gun_cues).cue_of(set, m2_engine::spawn_sound::FLYBY_EVENT);
        let Some(cue) = cue else {
            return Some(None);
        };
        let Some(found) = self.keys.get(&cue) else {
            if self.install.is_none() {
                return Some(None);
            }
            self.ask_key(cue);
            return None;
        };
        Some(found.as_ref().map(|k| {
            let seconds = k.sounds.iter().map(|(s, _)| s.seconds());
            let tracks = match &k.layers {
                Some(l) => l.iter().filter(|l| l.sounds.plays_on()).count(),
                None => usize::from(object_cue_loops(k, "").is_some()),
            };
            (tracks, seconds.fold(0.0, f32::max))
        }))
    }

    /// The voices strike aircraft `guid` was given.
    pub fn flyby_voices(&self, guid: u32) -> Vec<VoiceId> {
        self.flybys.get(&guid).cloned().unwrap_or_default()
    }

    /// How many of `voices` are heard: with a wave, near enough and past
    /// their wait.
    pub fn heard_of(&self, voices: &[VoiceId]) -> usize {
        (self.out).with(|m| voices.iter().filter(|&&v| m.is_heard(v)).count())
    }

    /// How many of `voices` are not over yet, heard or not.
    pub fn playing_of(&self, voices: &[VoiceId]) -> usize {
        (self.out).with(|m| voices.iter().filter(|&&v| m.is_playing(v)).count())
    }

    /// Keeps the strike aircraft in the air (`flying`: each one's guid,
    /// where it is and its sound set) heard where they are: each plays
    /// the cue the `Sounds` table gives its set for a fly-past
    /// ([`m2_engine::spawn_sound::FLYBY_EVENT`]) from when it is first
    /// seen, and the sound stays on it. A set with no such row, or a cue
    /// nothing answers, is silent: nothing stands in for it.
    ///
    /// From the 360 code: 0x82395258 starts the cue, kept on the plane as
    /// an engine loop is, and the message says nothing of looping: the
    /// cue's data does ([`object_cue_loops`]). As the plane goes its sounds
    /// are let go (0x82403918 -> 0x82366C28), each over its record's ramp
    /// out (0x828378E8). From the 360 data: the seven such cues found loop,
    /// each a mix of one to three tracks whose records loop and ramp in and
    /// out ([`Play::as_recorded`]). A cue whose data does not say it loops
    /// plays once through.
    ///
    /// Not done: the tracks' levels by distance
    /// (docs/fidelity/gaps/flyby-engine-sound.md).
    pub fn flybys(&mut self, flying: &[(u32, Vec3, u32)]) {
        let out = &self.out;
        self.flybys.retain(|guid, voices| {
            let there = flying.iter().any(|f| f.0 == *guid);
            if !there {
                out.with(|m| voices.iter().for_each(|&v| m.let_go(v)));
            }
            there
        });
        for &(guid, at, set) in flying {
            if let Some(voices) = self.flybys.get(&guid) {
                (self.out).with(|m| voices.iter().for_each(|&v| m.set_position(v, at)));
                continue;
            }
            let cue = self
                .gun_cues
                .cue_of(set, m2_engine::spawn_sound::FLYBY_EVENT);
            let Some(cue) = cue.filter(|_| set != 0) else {
                eprintln!("sound: fly-past, set {set:08x}: no Sounds row, silent");
                self.flybys.insert(guid, Vec::new());
                continue;
            };
            match self.keys.get(&cue) {
                Some(Some(found)) => {
                    let found = found.clone();
                    let voices = self.start_flyby((cue, set), &found, at);
                    self.flybys.insert(guid, voices);
                }
                Some(None) => {
                    eprintln!("sound: fly-past, cue {cue:08x}: nothing found for it, silent");
                    self.flybys.insert(guid, Vec::new());
                }
                // Not read yet: asked for, and tried again next tick.
                None => {
                    if self.install.is_none() {
                        self.keys.insert(cue, None);
                    } else {
                        self.ask_key(cue);
                    }
                }
            }
        }
    }

    /// Keeps the rotors of the helicopters in the air (`flying`: each
    /// one's guid, where it is and the sound bank its template names)
    /// heard where they are: the bank's lowest steady loop (the blades'
    /// beat) with its highest (the turbine) under it, from
    /// [`ROTOR_BANK`] where it names none (or one without them). One gone
    /// from the list falls silent.
    pub fn rotors(&mut self, flying: &[(u32, Vec3, Option<u32>)]) {
        let gone: Vec<u32> = self
            .rotors
            .keys()
            .filter(|g| !flying.iter().any(|f| f.0 == **g))
            .copied()
            .collect();
        for guid in gone {
            if let Some(voices) = self.rotors.remove(&guid) {
                self.out
                    .with(|m| voices.into_iter().for_each(|id| m.stop(id)));
            }
        }
        for &(guid, at, bank) in flying {
            if let Some(voices) = self.rotors.get(&guid) {
                self.out
                    .with(|m| voices.iter().for_each(|id| m.set_position(*id, at)));
                continue;
            }
            let bank = bank
                .filter(|b| !self.silent.contains(b))
                .unwrap_or_else(|| m2_assets::name_hash(ROTOR_BANK));
            let Some(sounds) = self.engine_sounds(bank) else {
                continue;
            };
            let n = sounds.loops.len();
            let voices = self.out.with(|m| {
                sounds
                    .loops
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| *k == 0 || *k + 1 == n)
                    .map(|(k, (buffer, _))| {
                        let play = Play {
                            falloff: ROTOR_FALLOFF,
                            ..Play::at(buffer.clone(), at)
                        };
                        m.play(
                            play.looped()
                                .gain(if k == 0 { ROTOR_GAIN } else { ROTOR_WHINE }),
                        )
                    })
                    .collect()
            });
            self.rotors.insert(guid, voices);
        }
    }

    /// Starts the next music track, or stops the music.
    pub fn toggle_music(&mut self) {
        if self.music.iter().any(Option::is_some) {
            self.stop_music();
            return;
        }
        let Some(count) = self.streams.as_ref().map(|s| s.music.streams.len()) else {
            return;
        };
        if count == 0 {
            return;
        }
        let track = self.next_track % count;
        self.next_track += 1;
        let Some(hash) = self
            .streams
            .as_ref()
            .and_then(|s| s.music.streams.get(track))
            .map(|s| s.hash)
        else {
            return;
        };
        if self.change_music(hash, false) {
            eprintln!("music: track {track} of {count}");
            self.decode("music", track);
        }
    }

    /// The decoded sounds it holds, for the memory log
    /// ([`crate::mem_log`]).
    fn memory(&self) -> Vec<Held> {
        let mut seen = memory::Seen::default();
        let keys = self.keys.values().flatten().flat_map(|k| k.buffers());
        let engines = self.engines.values().flatten().flat_map(|e| e.buffers());
        let cues = self.engine_cues.values().flatten();
        let cues = cues.flat_map(|c| c.tracks.iter().map(|t| &t.sound));
        let banks = self.voice_banks.values().flat_map(|b| &b.sounds);
        let zones = self.zone_sounds.iter().flat_map(|z| z.banks.values());
        let clips = self.clip_sounds.iter().flat_map(|c| c.by_hash.values());
        let ui = self
            .ui
            .iter()
            .flat_map(|u| u.sounds.iter().chain(&u.shell_sounds));
        let fight = self.fight.iter().flatten();
        let fight = fight.chain(self.ambient.iter().flatten());
        let mut held = vec![
            seen.sounds("keys and guns", keys),
            seen.sounds("engine banks", engines),
            seen.sounds("engine cues", cues),
            seen.sounds("voice banks", banks),
            seen.sounds("region ambience", zones.flatten()),
            seen.sounds("clips' sounds", clips),
            seen.sounds("interface", ui),
            seen.sounds("fight and town", fight),
            seen.sounds("music decks", self.deck_buffers.iter().flatten()),
        ];
        // The voices: what only they still hold.
        held.push(self.out.with(|m| {
            let mut playing = seen.sounds("only playing", m.buffers());
            playing.count = m.buffers().count();
            playing
        }));
        held
    }

    /// Starts what finished decoding and moves the listener.
    pub fn update(&mut self, listener: Vec3, forward: Vec3) {
        static SAID: Every = Every::new(SAY_EVERY);
        if SAID.due() {
            memory::publish("sound", self.memory());
        }
        if let Some(rx) = &self.voices_loading
            && let Ok(v) = rx.try_recv()
        {
            self.voices = Some(Arc::new(v));
            self.voices_loading = None;
        }
        self.take_voice_banks();
        while let Ok((buffer, at, falloff, gain, line)) = self.said.1.try_recv() {
            if let Some(l) = line.filter(|l| self.hushed.remove(l)) {
                eprintln!("voice: line #{l} cancelled by the scripts before it played");
                continue;
            }
            let end = Instant::now() + Duration::from_secs_f32(buffer.seconds());
            // Scripted lines (the radio's too) are dialogue; the rest,
            // hers included, are people's barks.
            let category = if line.is_some() {
                Category::Vo
            } else {
                Category::Chatter
            };
            let play = match at {
                Some(at) => Play {
                    falloff,
                    ..Play::at(buffer, at)
                },
                None => Play::flat(buffer),
            }
            .category(category);
            let voice = self.out.with(|m| m.play(play.gain(gain)));
            if let Some(l) = line {
                self.lines.insert(l, (voice, end));
            }
        }
        // A line gone before its end that the scripts did not cancel
        // ([`GameAudio::hush`]) was dropped by the mixer, every voice busy.
        let now = Instant::now();
        self.lines.retain(|id, (v, end)| {
            let playing = self.out.with(|m| m.is_playing(*v));
            if !playing && *end > now + LINE_SLACK {
                eprintln!(
                    "voice: line #{id} cut off {:.1} s before its end: the mixer dropped it",
                    (*end - now).as_secs_f32()
                );
            }
            playing
        });
        while let Ok((which, buffer)) = self.decoded.1.try_recv() {
            if which == "music" {
                let Some((hash, looped)) = self.music_wanted else {
                    continue;
                };
                if buffer.hash != hash {
                    continue;
                }
                self.music_wanted = None;
                // The deck it was asked for keeps it, and starts if its
                // start came while it decoded.
                if let Some(k) = (0..2).find(|&k| self.decks.decks[k].stream == Some(hash)) {
                    self.deck_looped[k] = looped;
                    self.deck_buffers[k] = Some(buffer.clone());
                    if let Some(at) = self.deck_start[k] {
                        self.start_deck(k, buffer, at);
                    }
                }
                continue;
            }
            self.bed_decoded(buffer);
        }
        self.step_music();
        // Locked, the listener stays where it was (from the 360 code,
        // the listener's update 0x8236D4D8: the camera's place is taken
        // only while the lock, the manager's byte at +0x50, is clear).
        if !self.listener_locked {
            self.out.with(|m| m.set_listener(listener, forward));
        }
    }

    /// `Sound.LockListenerPosition(on)` (0x823412D8).
    pub fn lock_listener(&mut self, on: bool) {
        if on != self.listener_locked {
            eprintln!("sound: listener {}", if on { "locked" } else { "unlocked" });
        }
        self.listener_locked = on;
    }

    /// `Sound.SetMasterVolume(level, seconds)` (0x82343FB8): every
    /// sound's level fades to `level` times its own over `seconds`
    /// ([`m2_engine::audio::MasterFade`]).
    pub fn master_volume(&mut self, level: f32, seconds: f32) {
        eprintln!("sound: master volume to {level:.2} over {seconds:.2} s");
        self.out.with(|m| m.script_master.set(level, seconds));
    }
}

#[cfg(test)]
pub(crate) mod tests {

    #[test]
    fn others_engines_hear_the_slide_brake_and_surface_too() {
        use m2_engine::audio::{PARAM_BRAKE, PARAM_REVS, PARAM_SLIDE, PARAM_SPEED};
        let n = HeardEngine {
            id: 0,
            at: Vec3::ZERO,
            set: 1,
            speed: 16.0,
            top: 32.0,
            revs: None,
            slide: 0.0,
            surface: 0.0,
            braking: false,
            reversing: false,
            airborne: false,
            gain: 1.0,
        };
        let p = n.params();
        let get = |k: u32| p.iter().find(|x| x.0 == k).map(|x| x.1);
        assert_eq!(get(PARAM_SPEED), Some(0.5));
        // Rolling straight, off the brake: the skid track's curves read 0.
        assert_eq!(get(PARAM_SLIDE), Some(0.0));
        assert_eq!(get(PARAM_BRAKE), Some(0.0));
        assert_eq!(get(PARAM_REVS), None, "no gearbox, no revs");
        let skid = HeardEngine {
            slide: 6.4,
            braking: true,
            revs: Some(0.4),
            ..n
        }
        .params();
        assert!(skid.contains(&(PARAM_SLIDE, 0.5)) && skid.contains(&(PARAM_BRAKE, 1.0)));
        assert!(skid.contains(&(PARAM_REVS, 0.4)));
    }

    use super::*;

    // A shot's line names its cue, gain and wave, and, the first time,
    // how the cue was found.
    #[test]
    fn a_shots_line_names_its_cue_gain_and_wave() {
        let wave = SoundBuffer {
            hash: 0xce23_b981,
            channels: 1,
            rate: 10,
            samples: vec![16384; 15].into(),
        };
        let found = KeySounds {
            volume: 0.5,
            how: "cue of table 0000abcd".to_owned(),
            ..Default::default()
        };
        let mut shot = ShotHeard {
            tail: TailHeard::NoRow,
            set: 0xfa8f_ba6d,
            npc: false,
            cue: 0x9f32_cb3c,
            gain: 0.355,
            punch: found.volume,
            distance: 4.0,
        };
        let line = "sound: shot, set fa8fba6d, cue 9f32cb3c: sound ce23b981 (1.50 s), gain 0.355 \
                    (level 0.500, punch -6.0 dBFS), 4 to 250 m (default), x1.00 at 4.0 m";
        let none = format!("{line}; tail cue none");
        assert_eq!(shot.line(&wave, &found, false), none);
        assert_eq!(
            shot.line(&wave, &found, true),
            format!("{none}; cue of table 0000abcd")
        );
        shot.tail = TailHeard::Unread(0x0bb3_1676);
        assert_eq!(
            shot.line(&wave, &found, false),
            format!("{line}; tail cue 0bb31676 (not read yet)")
        );
        shot.tail = TailHeard::Silent(0x0bb3_1676);
        assert_eq!(
            shot.line(&wave, &found, false),
            format!("{line}; tail cue 0bb31676 (no sound)")
        );
        shot.tail = TailHeard::Found(0x0bb3_1676, "the bank named so");
        assert_eq!(
            shot.line(&wave, &found, true),
            format!(
                "{line}; tail cue 0bb31676 (has a sound, not played); cue of table 0000abcd; \
                 tail: the bank named so"
            )
        );
    }

    #[test]
    fn an_object_cue_loops_as_its_cue_says_else_as_its_name_does() {
        let cue = |looped| KeySounds {
            looped,
            ..Default::default()
        };
        // Its cue list entry says, whatever the name.
        let once = "wpn_bomb_timer_01_armed";
        assert_eq!(
            object_cue_loops(&cue(Some(true)), once),
            Some(LoopSaid::CueList)
        );
        assert_eq!(object_cue_loops(&cue(Some(false)), "sfx_alarm_lp"), None);
        // No entry: its record, else the name.
        assert_eq!(
            object_cue_loops(&cue(None), "sfx_alarm_lp"),
            Some(LoopSaid::Name)
        );
        assert_eq!(object_cue_loops(&cue(None), once), None);
        let on = KeySounds {
            layers: Some(Arc::new(Vec::new())),
            ..cue(None)
        };
        assert_eq!(object_cue_loops(&on, once), Some(LoopSaid::Record));
    }

    /// A siren cued before its cue was read, out of earshot, loops once it
    /// is read and is heard as she comes near. Before, it was started to
    /// play once, was refused as too faint, and never came.
    #[test]
    fn a_siren_read_late_loops_and_is_heard_on_coming_near() {
        const TOWER: u32 = 0x5150;
        let at = Vec3::new(0.0, 0.0, 400.0);
        for (cue, looped) in [("made_up_siren", Some(true)), ("made_up_siren_lp", None)] {
            let key = name_hash(cue);
            let mut audio = audio_with_key(key);
            let mut found = KeySounds::clone(audio.keys[&key].as_ref().unwrap());
            found.looped = looped;
            audio.keys.insert(key, Some(Arc::new(found)));
            audio
                .on_objects
                .insert((TOWER, key), OnObject::Waiting(cue.into()));
            audio.follow_objects(|_| Some(at));
            let Some(OnObject::Playing(p)) = audio.on_objects.get(&(TOWER, key)).cloned() else {
                panic!("not started");
            };
            assert!(p.loops.is_some());
            let mut out = vec![0.0; 9600];
            audio.out.with(|m| {
                assert!(m.is_playing(p.voices[0]) && !m.is_heard(p.voices[0]));
                m.set_listener(at, Vec3::Z);
                // Past the sound's tenth of a second, twice over.
                for _ in 0..3 {
                    m.mix(&mut out);
                }
                assert!(m.is_heard(p.voices[0]));
            });
            audio.object_sound(TOWER, cue, at, true);
            assert!(!audio.out.with(|m| m.is_playing(p.voices[0])));
        }
    }

    const PLANE: u32 = 0x7001;
    pub(crate) const PLANES: u32 = 0x9557;

    /// A silent audio whose set [`PLANES`] has a fly-past cue of a tenth of
    /// a second, as `change` makes it.
    pub(crate) fn audio_with_flyby(change: impl FnOnce(&mut KeySounds)) -> GameAudio {
        const CUE: u32 = 0x1234_5678;
        let mut audio = audio_with_key(CUE);
        let event = m2_engine::spawn_sound::FLYBY_EVENT;
        let any = m2_assets::animation_table::ANY;
        audio.gun_cues = GunCues::from_rows([[PLANES, event, any, CUE]]);
        let mut found = KeySounds::clone(audio.keys[&CUE].as_ref().unwrap());
        change(&mut found);
        audio.keys.insert(CUE, Some(Arc::new(found)));
        audio
    }

    /// The record of a looping track that ramps over `envelope`, and the
    /// memory of its one variant.
    fn looping_record(envelope: Option<(f32, f32)>) -> m2_engine::audio::Variants {
        use m2_assets::voice::{Record, StartDraw, Variation};
        m2_engine::audio::Variants {
            record: Record {
                cue: 0,
                volume: 1.0,
                min_distance: 200.0,
                max_distance: 600.0,
                start: StartDraw::FLAT,
                positional: true,
                exponent: 1.0,
                envelope,
                wait: (0.0, 0.0),
                loops: true,
                variants: vec![(1, 0, 1.0)],
                variation: Variation::Random,
            },
            sound: vec![Some(0)],
            memory: Default::default(),
        }
    }

    /// Makes `found` a mix that plays on, of tracks with these starts and
    /// ramps.
    pub(crate) fn looping_mix(found: &mut KeySounds, tracks: &[(f32, (f32, f32))]) {
        let one = found.clone();
        let layer = |&(start, ramps): &(f32, (f32, f32))| m2_engine::audio::Layer {
            start,
            looping: m2_assets::voice::TrackLoop::ONCE,
            sounds: KeySounds {
                variants: Some(looping_record(Some(ramps))),
                ..one.clone()
            },
        };
        found.looped = Some(true);
        found.layers = Some(Arc::new(tracks.iter().map(layer).collect()));
    }

    /// The loudest of `seconds` of what `audio` plays.
    fn loudest(audio: &GameAudio, seconds: f32) -> f32 {
        let mut out = vec![0.0; (seconds * 48_000.0) as usize * 2];
        audio.out.with(|m| m.mix(&mut out));
        out.iter().fold(0.0, |a, b| a.max(b.abs()))
    }

    /// A fly-past cue its cue list says loops plays on past its sound's
    /// length, on its plane, and stops when the plane is gone.
    #[test]
    fn a_looping_fly_past_plays_until_its_plane_is_gone() {
        let mut audio = audio_with_flyby(|k| k.looped = Some(true));
        for x in 0..10 {
            audio.flybys(&[(PLANE, Vec3::new(x as f32, 0.0, 1.0), PLANES)]);
            assert!(loudest(&audio, 0.1) > 0.0, "silent at step {x}");
            assert_eq!(audio.out.with(|m| m.voice_count()), 1);
        }
        audio.flybys(&[]);
        assert_eq!(audio.out.with(|m| m.voice_count()), 0);
    }

    /// One its cue list says plays once does so, and is not started again
    /// while its plane flies on.
    #[test]
    fn a_fly_past_of_one_shot_plays_once() {
        let mut audio = audio_with_flyby(|k| k.looped = Some(false));
        let flying = [(PLANE, Vec3::Z, PLANES)];
        audio.flybys(&flying);
        assert!(loudest(&audio, 0.05) > 0.0);
        loudest(&audio, 0.1);
        for _ in 0..3 {
            audio.flybys(&flying);
            assert_eq!(loudest(&audio, 0.1), 0.0);
        }
    }

    /// A mix that plays on sounds a voice a track, each ramping in and,
    /// once its plane is gone, out as its own record says.
    #[test]
    fn a_fly_past_ramps_in_and_out_as_its_records_say() {
        let mut audio =
            audio_with_flyby(|k| looping_mix(k, &[(0.0, (0.4, 0.6)), (0.0, (0.6, 1.0))]));
        audio.flybys(&[(PLANE, Vec3::Z, PLANES)]);
        let voices = audio.flyby_voices(PLANE);
        assert_eq!(voices.len(), 2);
        let first = loudest(&audio, 0.05);
        loudest(&audio, 0.6);
        let full = loudest(&audio, 0.05);
        assert!(first > 0.0 && first < full * 0.5, "{first} of {full}");
        audio.flybys(&[]);
        assert_eq!(audio.playing_of(&voices), 2);
        loudest(&audio, 0.55);
        let fading = loudest(&audio, 0.1);
        assert!(fading > 0.0 && fading < full * 0.5, "{fading} of {full}");
        assert_eq!(audio.playing_of(&voices), 1);
        loudest(&audio, 0.4);
        assert_eq!(audio.playing_of(&voices), 0);
    }

    /// A track that starts later in the mix is silent until then, and loops
    /// from there on.
    #[test]
    fn a_fly_pasts_later_track_waits_for_its_start() {
        let none = (0.0, 0.0);
        let mut audio = audio_with_flyby(|k| looping_mix(k, &[(0.0, none), (0.5, none)]));
        audio.flybys(&[(PLANE, Vec3::Z, PLANES)]);
        let voices = audio.flyby_voices(PLANE);
        let one = loudest(&audio, 0.4);
        assert_eq!(audio.heard_of(&voices), 1);
        loudest(&audio, 0.2);
        let both = loudest(&audio, 0.1);
        assert_eq!(audio.heard_of(&voices), 2);
        assert!(one > 0.0 && both > one * 1.5, "{one}, then {both}");
    }

    /// A looping one too far off to be heard as its plane sets out is heard
    /// as it comes near. Played once, it was refused as too faint.
    #[test]
    fn a_fly_past_begun_out_of_earshot_is_heard_on_coming_near() {
        let mut audio = audio_with_flyby(|k| {
            k.falloff = m2_engine::audio::Falloff::of_record(200.0, 600.0, 1.0);
            k.looped = Some(true);
        });
        audio.flybys(&[(PLANE, Vec3::Z * 900.0, PLANES)]);
        assert_eq!(loudest(&audio, 0.3), 0.0);
        audio.flybys(&[(PLANE, Vec3::Z * 100.0, PLANES)]);
        assert!(loudest(&audio, 0.1) > 0.0);
    }

    /// A mix that plays on sounds a voice a track, all stopped together.
    #[test]
    fn a_siren_of_two_tracks_is_two_voices_stopped_as_one() {
        let cue = "made_up_siren";
        let key = name_hash(cue);
        let mut audio = audio_with_key(key);
        let one = KeySounds::clone(audio.keys[&key].as_ref().unwrap());
        let layer = |start| m2_engine::audio::Layer {
            start,
            looping: m2_assets::voice::TrackLoop::ONCE,
            sounds: one.clone(),
        };
        let mix = KeySounds {
            looped: Some(true),
            layers: Some(Arc::new(vec![layer(0.0), layer(0.5)])),
            ..one.clone()
        };
        audio.keys.insert(key, Some(Arc::new(mix)));
        audio.object_sound(7, cue, Vec3::Z, false);
        assert_eq!(audio.out.with(|m| m.voice_count()), 2);
        audio.object_sound(7, cue, Vec3::Z, true);
        assert_eq!(audio.out.with(|m| m.voice_count()), 0);
    }

    /// A raised alarm's line waits for its cue to be read, then says how the
    /// siren stands just as it starts: heard, its tracks still to come, held
    /// with the world, or without a wave.
    #[test]
    fn a_raised_alarms_line_says_why_its_siren_is_not_heard() {
        const TOWER: u32 = 0x5150;
        let cue = "made_up_siren";
        let key = name_hash(cue);
        let near = Vec3::new(0.0, 0.0, 2.0);
        let line = |start: f32, at: Vec3, held: bool| {
            let mut audio = audio_with_key(key);
            let one = KeySounds::clone(audio.keys[&key].as_ref().unwrap());
            let layer = |start| m2_engine::audio::Layer {
                start,
                looping: m2_assets::voice::TrackLoop::ONCE,
                sounds: KeySounds {
                    looped: Some(true),
                    layers: Some(Arc::new(Vec::new())),
                    ..one.clone()
                },
            };
            let mix = KeySounds {
                looped: Some(true),
                layers: Some(Arc::new(vec![layer(start), layer(start + 0.5)])),
                ..one.clone()
            };
            if held {
                audio.out.with(|m| m.hold(&[], &[Category::World]));
            }
            let read = audio.keys.remove(&key);
            assert!(read.is_some());
            audio
                .on_objects
                .insert((TOWER, key), OnObject::Waiting(cue.into()));
            audio.alarm_raised(AlarmRaised {
                tower: TOWER,
                name: "tower".into(),
                at,
                cues: vec![(TOWER, cue.into())],
                lights: String::new(),
            });
            assert!(audio.alarm_lines(|_| Some(at)).is_empty());
            audio.start_on_object(TOWER, cue, &mix, at);
            let lines = audio.alarm_lines(|_| Some(at));
            assert!(audio.alarms_raised.is_empty());
            let [line] = lines.as_slice() else {
                panic!("{lines:?}");
            };
            assert!(line.contains("siren made_up_siren: loops"), "{line}");
            line.clone()
        };
        assert!(line(0.0, near, false).contains("master); lights"));
        assert!(line(0.25, near, false).contains("master), its first track starts in 0.25 s;"));
        assert!(line(0.0, near, true).contains("master), held with the world's sounds;"));
        let far = Vec3::new(0.0, 0.0, 400.0);
        assert!(line(0.25, far, false).contains("master), waiting: too faint yet"));
    }

    #[test]
    fn a_sirens_log_text_gives_its_level_where_she_stands() {
        let audio = GameAudio::silent(None);
        let siren = |loops| ObjectVoices {
            voices: Vec::new(),
            levels: vec![(0.8, Falloff::of_record(10.0, 110.0, 1.0).unwrap())],
            loops,
        };
        assert_eq!(
            audio.siren_text(&siren(Some(LoopSaid::CueList)), 60.0),
            "loops (its cue list entry says so), volume 0.320 at her position (level 0.800, \
             x0.500 for 60.0 m on 10 to 110 m, x1.00 world sounds, x0.80 master), refused: too \
             faint or no free wave"
        );
        // The scripts' own master level counts too.
        audio.out.with(|m| m.script_master.set(0.0, 0.0));
        assert!(
            audio
                .siren_text(&siren(None), 60.0)
                .starts_with("plays once, volume 0.000 ")
        );
        assert!(
            audio
                .siren_text(&siren(None), 200.0)
                .starts_with("plays once, volume 0.000 ")
        );
    }

    /// The grenade's blast as the data has it: set `701d113d`, whose
    /// only `Sounds` row is the create event's, cue `19152b89`.
    fn grenade_blast() -> (m2_engine::spawn_sound::SpawnSound, GunCues) {
        let any = m2_assets::animation_table::ANY;
        let set = 0x701d_113d;
        (
            m2_engine::spawn_sound::SpawnSound {
                set,
                mode: 1,
                chance: 1.0,
                reach: Some(125.0),
                engine: false,
            },
            GunCues::from_rows([[set, m2_engine::spawn_sound::CREATE_EVENT, any, 0x1915_2b89]]),
        )
    }

    #[test]
    fn a_horn_is_its_sets_row() {
        let any = m2_assets::animation_table::ANY;
        let cues = GunCues::from_rows([[
            0xbac4_4630,
            m2_engine::spawn_sound::HORN_EVENT,
            any,
            0x219e_5c43,
        ]]);
        assert_eq!(horn_cue(&cues, 0xbac4_4630), Some(0x219e_5c43));
        assert_eq!(horn_cue(&cues, 0), None);
        assert_eq!(horn_cue(&cues, 1), None);
    }

    /// The HMMWV's set (`ef7403d8`) as the data has it: start `5c551331`,
    /// stop `59b70d03`.
    #[test]
    fn an_engine_starts_and_stops_with_its_sets_rows() {
        use m2_engine::spawn_sound::{ENGINE_OFF_EVENT, ENGINE_START_EVENT};
        let any = m2_assets::animation_table::ANY;
        let set = 0xef74_03d8;
        let cues = GunCues::from_rows([
            [set, ENGINE_START_EVENT, any, 0x5c55_1331],
            [set, ENGINE_OFF_EVENT, any, 0x59b7_0d03],
        ]);
        assert_eq!(
            engine_cues(&cues, set),
            (Some(0x5c55_1331), Some(0x59b7_0d03))
        );
        assert_eq!(engine_cues(&cues, 0), (None, None));
        assert_eq!(engine_cues(&cues, 0x1234_5678), (None, None));
    }

    #[test]
    fn a_blast_plays_its_sets_create_cue() {
        let (g, cues) = grenade_blast();
        assert_eq!(
            blast_heard(Some(&g), &cues, 0.3),
            BlastHeard::Cue(0x1915_2b89)
        );
    }

    #[test]
    fn a_blast_whose_record_plays_nothing_is_silent_not_stood_in_for() {
        let (g, cues) = grenade_blast();
        let frag = m2_engine::spawn_sound::SpawnSound { set: 0, ..g };
        assert_eq!(blast_heard(Some(&frag), &cues, 0.0), BlastHeard::Silent);
        let half = m2_engine::spawn_sound::SpawnSound { chance: 0.5, ..g };
        assert_eq!(blast_heard(Some(&half), &cues, 0.9), BlastHeard::Silent);
    }

    #[test]
    fn a_blast_the_data_says_nothing_of_is_unknown() {
        let (g, cues) = grenade_blast();
        assert_eq!(blast_heard(None, &cues, 0.0), BlastHeard::Unknown);
        let rowless = m2_engine::spawn_sound::SpawnSound {
            set: 0x90df_6e5b,
            ..g
        };
        assert_eq!(blast_heard(Some(&rowless), &cues, 0.0), BlastHeard::Unknown);
    }

    #[test]
    fn a_named_blast_is_the_lowest_id_so_named() {
        let mut db = m2_engine::world::Templates::default();
        db.names
            .insert(0x8000_8e3f, "Explosion (Airstike Bomb)".into());
        db.names
            .insert(0x8000_9000, "Explosion (Airstike Bomb)".into());
        db.names.insert(0x8000_0001, "Other".into());
        assert_eq!(
            blast_template(&db, Blasted::Named("Explosion (Airstike Bomb)")),
            Some(0x8000_8e3f)
        );
        assert_eq!(blast_template(&db, Blasted::Id(7)), Some(7));
        assert_eq!(blast_template(&db, Blasted::Named("None")), None);
    }

    #[test]
    fn a_radio_is_full_close_by_and_silent_at_its_reach() {
        let f = radio_falloff(25.0);
        assert_eq!(f.gain(5.0), 1.0);
        assert!(f.gain(15.0) < 1.0 && f.gain(15.0) > 0.0);
        assert_eq!(f.gain(25.0), 0.0);
    }

    #[test]
    fn a_heard_engine_runs_between_its_heard_pitches() {
        let mut e = engine(&[Some(125.0)]);
        e.heard = Some((0.84, 1.0));
        assert_eq!(Engine::mix(&e, 0.0), vec![(1.0, 0.84)]);
        assert_eq!(Engine::mix(&e, 1.0), vec![(1.0, 1.0)]);
    }

    #[test]
    fn engines_go_by_kind_and_name() {
        assert_eq!(engine_bank("tank", "al_veh_tank_m1"), "veh_tankbig");
        assert_eq!(
            engine_bank("car", "al_veh_apc_stryker"),
            "veh_largedieselold"
        );
        assert_eq!(engine_bank("apc", "vz_veh_apc_m113"), "veh_tankdiesel");
        assert_eq!(engine_bank("truck", "semi_orange"), "veh_semi");
        assert_eq!(
            engine_bank("car", "global_veh_68valiant4door"),
            "veh_largegascrappy"
        );
        assert_eq!(
            engine_bank("truck", "al_veh_truck_hmmwv"),
            "veh_largegascrappy"
        );
        assert_eq!(
            engine_bank("car", "global_veh_hondacrx"),
            "veh_4cylinderold"
        );
        assert_eq!(engine_bank("truck", "vz_veh_truck_m151"), "veh_jeep");
        assert_eq!(engine_bank("boat", "Speedboat"), "veh_boatracing");
        assert_eq!(engine_bank("boat", "Jetski (CIV)"), "veh_boatjetski");
        assert_eq!(engine_bank("car", "civ_veh_car_sedan"), "veh_4cylindernew");
        // The template database's banks, by name hash.
        assert_eq!(bank_name(0x3714_581c), Some("veh_largegascrappy"));
        assert_eq!(bank_name(0x3621_dfe1), Some("veh_jeep"));
        // Round 88's boat banks, by the hashes in the world archive.
        assert_eq!(bank_name(0xa3ca_3b95), Some("veh_boatracing"));
        assert_eq!(bank_name(0xad17_2ebf), Some("veh_boatjetski"));
    }

    /// Voices of made-up sets: `vo_ewan` and `vo_misha`, each with a line
    /// a record names, one only the cue list names and one it mixes, over
    /// a stream file of four loud streams of 0.25 s. How the game's own
    /// sets name the pilots' support lines is not known.
    fn pilots_voices(path: &std::path::Path) -> Voices {
        use m2_assets::sound::{Stream, StreamIndex};
        use m2_assets::voice::{
            Line, MixedCue, PlainCue, RADIO, Record, StartDraw, Track, TrackLoop, Variation,
        };
        const BANK: u32 = 0x5757_0001;
        // 187 blocks of 64 frames at 48 kHz: steady, at a third of full
        // scale (each block its first sample and codes of no step).
        let block: Vec<u8> = [&10_000i16.to_le_bytes()[..], &[0; 34]].concat();
        let stream = block.repeat(187);
        std::fs::write(path, stream.repeat(4)).unwrap();
        let streams = (0..4)
            .map(|i| Stream {
                hash: i,
                channels: 1,
                rate: 48_000,
                offset: i * stream.len() as u32,
                encoded_len: stream.len() as u32,
                decoded_len: 187 * 64 * 2,
            })
            .collect();
        let set = |who: &str| {
            let cue = |rest: &str| name_hash(&format!("{who}-{rest}"));
            let hash = name_hash(&format!("vo_{}", who.to_ascii_lowercase()));
            let record = |cue, stream| Record {
                cue,
                volume: 0.8,
                min_distance: 10.0,
                max_distance: 1000.0,
                start: StartDraw::FLAT,
                positional: false,
                exponent: 1.0,
                envelope: None,
                wait: (0.0, 0.0),
                loops: false,
                variants: vec![(BANK, stream, 1.0)],
                variation: Variation::Single,
            };
            let track = |record, start| Track {
                table: hash,
                record,
                start,
                weight: 1.0,
                level: 1.0,
                looping: TrackLoop::ONCE,
            };
            m2_assets::CueTable {
                hash,
                lines: vec![Line {
                    cue: cue("In-Mission-1"),
                    category: RADIO,
                    volume: 0.8,
                    min_distance: 10.0,
                    max_distance: 1000.0,
                    stream: 0,
                }],
                groups: Vec::new(),
                records: vec![record(cue("In-Mission-1"), 0), record(0, 1), record(0, 2)],
                cues: vec![PlainCue {
                    cue: cue("None-Freeplay-Support-1"),
                    record: 1,
                    a: 0.5,
                    seconds: 0.25,
                }],
                mixes: vec![MixedCue {
                    cue: cue("None-Freeplay-Support-2"),
                    seconds: 0.5,
                    tracks: vec![track(1, 0.0), track(2, 0.25)],
                    curves: vec![Vec::new(); 2],
                }],
            }
        };
        let index = StreamIndex {
            hash: BANK,
            file: "vo_stream.pws".to_owned(),
            streams,
        };
        Voices::new(path.to_path_buf(), index, vec![set("Ewan"), set("Misha")])
    }

    // Play test of 2026-12-24: Ewan's support lines were not heard though
    // his set was read. Only a line whose record has its name was found.
    #[test]
    fn a_pilots_support_line_his_sets_cue_list_names_is_heard() {
        let path = std::env::temp_dir().join(format!("m2-pilots-{}.pws", std::process::id()));
        let voices = Arc::new(pilots_voices(&path));
        let mut id = 0;
        for who in ["Ewan", "Misha"] {
            for (line, long) in [
                ("In-Mission-1", 0.25),
                ("None-Freeplay-Support-1", 0.25),
                ("None-Freeplay-Support-2", 0.5),
            ] {
                let mut audio = GameAudio::silent(None);
                audio.voices = Some(voices.clone());
                id += 1;
                let cue = format!("{who}-{line}");
                let seconds = audio.say(id, &cue, None);
                assert!(
                    seconds.is_some_and(|s| (s - long).abs() < 0.01),
                    "{cue}: {seconds:?}"
                );
                // It is decoded on a thread; then the mixer has it.
                let asked = Instant::now();
                while !audio.lines.contains_key(&id) && asked.elapsed().as_secs() < 20 {
                    std::thread::sleep(Duration::from_millis(5));
                    audio.update(Vec3::ZERO, Vec3::Z);
                }
                assert!(audio.lines.contains_key(&id), "{cue} did not start");
                let peak = audio.out.with(|m| {
                    m.mix(&mut vec![0.0; 9600]);
                    m.take_peaks().1
                });
                assert!(peak > 0.1, "{cue} is silent ({peak})");
            }
            // One in no set is still not said to be heard.
            let mut audio = GameAudio::silent(None);
            audio.voices = Some(voices.clone());
            assert_eq!(audio.say(99, &format!("{who}-None-Lost-1"), None), None);
        }
        let _ = std::fs::remove_file(path);
    }

    // The start-up banks (`vo_ewan`): a line only a loaded bank names is
    // heard, from the voice stream when that is the bank its record names.
    #[test]
    fn a_line_a_loaded_bank_names_in_the_voice_stream_is_heard() {
        let path = std::env::temp_dir().join(format!("m2-bank-{}.pws", std::process::id()));
        let mut voices = pilots_voices(&path);
        let sets = std::mem::take(&mut voices.sets);
        let mut audio = GameAudio::silent(None);
        audio.voices = Some(Arc::new(voices));
        assert_eq!(audio.say(1, "Ewan-In-Mission-1", None), None);
        let bank = VoiceBank {
            name: "vo_ewan.english".into(),
            hash: None,
            sets,
            sounds: Vec::new(),
        };
        audio.voice_banks_loading.0.send(bank).unwrap();
        for (id, line) in [
            (2, "Ewan-In-Mission-1"),
            (3, "Ewan-None-Freeplay-Support-1"),
        ] {
            assert!(audio.say(id, line, None).is_some(), "{line}");
            let asked = Instant::now();
            while !audio.lines.contains_key(&id) && asked.elapsed().as_secs() < 20 {
                std::thread::sleep(Duration::from_millis(5));
                audio.update(Vec3::ZERO, Vec3::Z);
            }
            assert!(audio.lines.contains_key(&id), "{line} did not start");
        }
        let _ = std::fs::remove_file(path);
    }

    // Chatter whose sound is in no bank we have must not count as said:
    // its speaker would hold the talker's place in silence.
    #[test]
    fn a_chatter_cue_with_no_voice_stream_does_not_count_as_said() {
        let path = std::env::temp_dir().join(format!("m2-chatter-{}.pws", std::process::id()));
        let mut voices = pilots_voices(&path);
        let cue = name_hash("Ewan-None-Freeplay-Support-1");
        let mut audio = GameAudio::silent(None);
        audio.voices = Some(Arc::new(voices.clone()));
        assert!(audio.play_cue(cue, Vec3::ZERO));
        for r in voices.sets.iter_mut().flat_map(|t| &mut t.records) {
            r.variants[0].0 ^= 1;
        }
        audio.voices = Some(Arc::new(voices));
        assert!(!audio.play_cue(cue, Vec3::ZERO));
        // The first is being read on a thread still.
        let _ = std::fs::remove_file(path);
    }

    /// A silent audio with cue `key` read: a tenth of a second at a fifth
    /// of full scale, so one copy is well under it.
    fn audio_with_key(key: u32) -> GameAudio {
        let mut audio = GameAudio::silent(None);
        let buffer = SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 48_000,
            samples: Arc::from(vec![6554i16; 4800]),
        };
        audio.keys.insert(
            key,
            Some(Arc::new(KeySounds {
                sounds: vec![(buffer, 1.0)],
                volume: 1.0,
                start: None,
                falloff: None,
                how: String::new(),
                looped: None,
                variants: None,
                tracks: None,
                layers: None,
            })),
        );
        audio.out.with(|m| m.set_listener(Vec3::ZERO, Vec3::Z));
        audio
    }

    /// A bash is heard by the cue of what it lands on, at the striker; one
    /// with a weapon of no sound set by none (0x8222B2E8).
    #[test]
    fn a_blow_plays_the_cue_of_what_it_strikes() {
        use m2_engine::spawn_sound::BASH_EVENT;
        const SOLDIER: u32 = 0x5001;
        const FLESH: u32 = 0x1234_5678;
        const GUN: u32 = 0x6001;
        let mut audio = audio_with_key(FLESH);
        let any = m2_assets::animation_table::ANY;
        audio.sound_table = m2_engine::sound_table::SoundTable::from_rows([
            [any, BASH_EVENT, any, 0x0bad_0bad],
            [any, BASH_EVENT, SOLDIER, FLESH],
        ]);
        assert_eq!(audio.blow_cue(Some(GUN), SOLDIER), Some(FLESH));
        assert_eq!(audio.blow_cue(Some(GUN), 7), Some(0x0bad_0bad));
        let blow = |set| Sound::Blow {
            at: Vec3::new(0.0, 0.0, 1.0),
            set,
            key: SOLDIER,
        };
        audio.play_fight(&[blow(None)], None);
        assert_eq!(audio.out.with(|m| m.voice_count()), 0);
        audio.play_fight(&[blow(Some(GUN))], None);
        assert_eq!(audio.out.with(|m| m.voice_count()), 1);
    }

    const SET: u32 = 0x9840_173e;

    /// A cue of one looping track, its gain `param` itself.
    fn moved_cue(param: u32) -> Arc<EngineCue> {
        use m2_assets::voice::{CURVE_VOLUME, Curve, StartDraw};
        let sound = SoundBuffer {
            hash: param,
            channels: 1,
            rate: 48_000,
            samples: Arc::from(vec![6554i16; 4800]),
        };
        Arc::new(EngineCue {
            tracks: vec![m2_engine::audio::EngineTrack {
                takes: vec![(sound.clone(), 1.0)],
                sound,
                start: 0.0,
                loops: true,
                draw: StartDraw::FLAT,
                volume: 1.0,
                falloff: None,
                curves: vec![Curve {
                    kind: CURVE_VOLUME,
                    param,
                    points: vec![(0.0, 0.0), (1.0, 1.0)],
                }],
            }],
        })
    }

    /// The vehicle of set `SET` standing in first gear with its engine on.
    fn standing() -> EngineInput {
        EngineInput {
            bank: 1,
            set: SET,
            speed: 0.0,
            top: 20.0,
            throttle: 0.0,
            horn: false,
            heavy: false,
            revs: Some(0.0),
            slide: 0.0,
            surface: 0.2,
            braking: false,
            load_time: Some(0.1),
            airborne: false,
            wheeled: true,
            gain: 1.0,
        }
    }

    /// A silent audio whose set `SET` plays `rows` (an event and a cue
    /// moved by a value each), its bank one loop.
    fn audio_with_engine(rows: &[(u32, u32)]) -> GameAudio {
        let mut audio = GameAudio::silent(None);
        let any = m2_assets::animation_table::ANY;
        audio.gun_cues =
            GunCues::from_rows(rows.iter().map(|&(event, param)| [SET, event, any, param]));
        for &(_, param) in rows {
            audio.engine_cues.insert(param, Some(moved_cue(param)));
        }
        let sound = moved_cue(1).tracks[0].sound.clone();
        let sounds = EngineSounds {
            loops: vec![(sound, None)],
            ..Default::default()
        };
        audio.engines.insert(1, Some(Arc::new(sounds)));
        audio
    }

    /// The gains of the sounds playing, by their cue's value.
    fn gains(audio: &GameAudio) -> Vec<(u32, f32)> {
        let playing = audio.playing().into_iter();
        playing.map(|(hash, gain, _)| (hash, gain)).collect()
    }

    /// A vehicle's loops and the sounds of its driving, and another's
    /// engine, each start at a level and a pitch drawn between their
    /// record's ends (0x82838320), and keep them as the curves move them.
    #[test]
    fn a_vehicles_sounds_start_at_a_drawn_level_and_pitch() {
        use m2_assets::voice::StartDraw;
        use m2_engine::audio::{PARAM_BRAKE, PARAM_LOAD, PARAM_SPEED};
        use m2_engine::spawn_sound::{
            ENGINE_LOOP_EVENT, OTHERS_ENGINE_EVENT, THROTTLE_ON_EVENT, TYRE_LOOP_EVENT,
        };
        // An octave up, whatever is drawn; a level from half to all again
        // of the middle one.
        let drawn = |param| {
            let mut cue = (*moved_cue(param)).clone();
            cue.tracks[0].draw = StartDraw {
                level: (0.2, 0.6),
                pitch: (12.0, 12.0),
            };
            // The brake is all or nothing: room above it for the draw.
            if param == PARAM_BRAKE {
                cue.tracks[0].volume = 0.4;
            }
            Some(Arc::new(cue))
        };
        const OTHER: u32 = 0x5eed;
        let mut levels = std::collections::HashMap::<u32, Vec<f32>>::new();
        for seed in 1..=8u64 {
            let mut audio = audio_with_engine(&[
                (ENGINE_LOOP_EVENT, PARAM_SPEED),
                (THROTTLE_ON_EVENT, PARAM_LOAD),
                (TYRE_LOOP_EVENT, PARAM_BRAKE),
                (OTHERS_ENGINE_EVENT, OTHER),
            ]);
            audio.seed = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            for param in [PARAM_SPEED, PARAM_BRAKE] {
                audio.engine_cues.insert(param, drawn(param));
            }
            // The pull's and the other's go by the speed too.
            for param in [PARAM_LOAD, OTHER] {
                let mut cue = (*drawn(param).unwrap()).clone();
                cue.tracks[0].curves[0].param = PARAM_SPEED;
                audio.engine_cues.insert(param, Some(Arc::new(cue)));
            }
            let input = EngineInput {
                speed: 8.0,
                throttle: 0.4,
                ..standing()
            };
            let near = HeardEngine {
                id: 3,
                at: Vec3::ZERO,
                set: SET,
                speed: 8.0,
                top: 20.0,
                revs: None,
                slide: 0.0,
                surface: 0.2,
                braking: false,
                reversing: false,
                airborne: false,
                gain: 1.0,
            };
            let mut heard = |input: EngineInput| {
                audio.engine(Some(input), 0.5);
                audio.others_engines(&[near], Vec3::ZERO);
                audio.playing()
            };
            // The engine's own sound faded in, the throttle still off.
            for _ in 0..2 {
                heard(EngineInput {
                    throttle: 0.0,
                    ..input
                });
            }
            // As the pull starts, and as it goes on: at the one it drew.
            let mut drew = std::collections::HashMap::<u32, f32>::new();
            for _ in 0..3 {
                for (hash, gain, rate) in heard(input) {
                    if [PARAM_SPEED, PARAM_LOAD, OTHER].contains(&hash) {
                        assert!((rate - 2.0).abs() < 1e-4, "{hash:08x} at {rate}");
                        assert!((0.19..=0.61).contains(&gain), "{hash:08x} at {gain}");
                        let first = *drew.entry(hash).or_insert(gain);
                        assert!(
                            (gain - first).abs() < 1e-4,
                            "{hash:08x} from {first} to {gain}"
                        );
                        levels.entry(hash).or_default().push(gain);
                    }
                }
            }
            let braked = heard(EngineInput {
                braking: true,
                ..input
            });
            let squeal = braked.iter().find(|p| p.0 == PARAM_BRAKE).unwrap();
            assert!((squeal.2 - 2.0).abs() < 1e-4, "the squeal at {}", squeal.2);
            levels.entry(PARAM_BRAKE).or_default().push(squeal.1);
        }
        for (hash, count) in [
            (PARAM_SPEED, 24),
            (PARAM_LOAD, 24),
            (OTHER, 24),
            (PARAM_BRAKE, 8),
        ] {
            let of = &levels[&hash];
            assert_eq!(of.len(), count, "{hash:08x}");
            let ends = of
                .iter()
                .fold((9.0f32, 0.0f32), |e, &g| (e.0.min(g), e.1.max(g)));
            assert!(ends.1 > ends.0 * 1.2, "{hash:08x} drawn {ends:?}");
        }
    }

    /// The sport bike's shape: its engine cue goes quiet as it pulls, and
    /// the pull is a cue of its own (`a99c0571`), started by the throttle
    /// and stopped as it is let go or braked (0x823685B8).
    #[test]
    fn a_vehicle_pulling_plays_its_pull() {
        use m2_engine::audio::PARAM_LOAD;
        use m2_engine::audio::PARAM_REVERSE;
        use m2_engine::spawn_sound::{ENGINE_LOOP_EVENT, THROTTLE_ON_EVENT};
        let mut audio = audio_with_engine(&[
            (ENGINE_LOOP_EVENT, PARAM_REVERSE),
            (THROTTLE_ON_EVENT, PARAM_LOAD),
        ]);
        let pull = |audio: &GameAudio| gains(audio).into_iter().find(|g| g.0 == PARAM_LOAD);
        let idle = standing();
        audio.engine(Some(idle), 0.1);
        audio.engine(Some(idle), 0.1);
        assert_eq!(pull(&audio), None, "standing");
        let on = EngineInput {
            throttle: 1.0,
            ..idle
        };
        for _ in 0..3 {
            audio.engine(Some(on), 0.1);
        }
        assert_eq!(pull(&audio), Some((PARAM_LOAD, 1.0)), "pulling");
        let braked = EngineInput {
            braking: true,
            ..on
        };
        audio.engine(Some(braked), 0.1);
        assert_eq!(pull(&audio), None, "braking");
        audio.engine(Some(on), 0.1);
        assert!(pull(&audio).is_some());
        // Got out of: all of it stops.
        audio.engine(None, 0.1);
        assert!(gains(&audio).is_empty(), "{:?}", gains(&audio));
    }

    /// A vehicle whose bank has no engine loops runs on its set's cue; one
    /// with neither is silent.
    #[test]
    fn an_engine_needs_no_bank_where_its_set_has_a_cue() {
        use m2_engine::audio::PARAM_REVERSE;
        use m2_engine::spawn_sound::ENGINE_LOOP_EVENT;
        for (rows, heard) in [(vec![(ENGINE_LOOP_EVENT, PARAM_REVERSE)], 1), (vec![], 0)] {
            let mut audio = audio_with_engine(&rows);
            audio.engines.insert(1, None);
            audio.silent.insert(1);
            audio.engine(Some(standing()), 0.1);
            assert_eq!(gains(&audio).len(), heard);
            assert!(audio.engine_read(1, SET));
        }
    }

    /// The check over every vehicle: one whose sounds all play is not
    /// missed, and the pull and the brakes are when nothing starts them or
    /// the road is not found under it.
    #[test]
    fn the_check_of_every_vehicle_misses_what_is_silent() {
        use crate::vehicle_sounds_check::{Cues, Moved, faults, listen};
        use m2_engine::audio::{PARAM_BRAKE, PARAM_LOAD, PARAM_SURFACE};
        use m2_engine::spawn_sound::{ENGINE_LOOP_EVENT, THROTTLE_ON_EVENT, TYRE_LOOP_EVENT};
        let engine = (ENGINE_LOOP_EVENT, PARAM_LOAD ^ 1);
        let pull = (THROTTLE_ON_EVENT, PARAM_LOAD);
        let tyres = (TYRE_LOOP_EVENT, PARAM_BRAKE);
        // The squeal is of the road's class alone.
        let of = |param| (*moved_cue(param)).clone();
        let mut squeal = of(PARAM_BRAKE);
        let road = m2_assets::voice::Curve {
            param: PARAM_SURFACE,
            ..squeal.tracks[0].curves[0].clone()
        };
        squeal.tracks[0].curves.push(road);
        let cues = Cues {
            engine: Some(of(PARAM_LOAD ^ 1)),
            pull: Some(of(PARAM_LOAD)),
            tyres: Some(squeal.clone()),
        };
        let run = |rows: &[(u32, u32)], surface: f32, speed: f32| {
            let mut audio = audio_with_engine(rows);
            audio
                .engine_cues
                .insert(PARAM_BRAKE, Some(Arc::new(squeal.clone())));
            listen(&mut audio, &cues, 1.0, |throttle, foot, hand| EngineInput {
                throttle,
                speed,
                surface,
                braking: foot || hand,
                ..standing()
            })
        };
        let hear = |rows: &[(u32, u32)], surface: f32| {
            run(rows, surface, 10.0).map(|e| (e.has, e.missing()))
        };
        assert_eq!(hear(&[engine, pull, tyres], 1.0), [(true, false); 4]);
        let (yes, no) = ((true, false), (true, true));
        assert_eq!(hear(&[engine, tyres], 1.0), [yes, no, yes, yes]);
        assert_eq!(hear(&[engine, pull, tyres], 0.0), [yes, yes, no, no]);
        // One that never gets going has tried no brake, and one not stood
        // on the road neither; a boat has no road.
        let all = [engine, pull, tyres];
        let going = run(&all, 1.0, 10.0);
        assert!(faults(&going, Moved::Driven).is_empty());
        let stuck = faults(&run(&all, 1.0, 0.5), Moved::Driven);
        assert_eq!(stuck.len(), 2, "{stuck:?}");
        assert!(stuck.iter().all(|f| f.contains("brake not tried")));
        assert_eq!(faults(&going, Moved::NotStood).len(), 2);
        assert!(faults(&going, Moved::MadeUp).is_empty());
        let silent = faults(&run(&[engine, pull, tyres], 0.0, 10.0), Moved::Driven);
        assert_eq!(silent, ["brake silent", "handbrake silent"]);
    }

    /// The check over every vehicle does not pass on cues that are not
    /// read, but for those the original has nowhere, nor on nothing.
    #[test]
    fn the_check_of_every_vehicle_does_not_pass_unread() {
        use crate::vehicle_sounds_check::{cue_fault, passes};
        assert_eq!(cue_fault(0xa25c_431c, true, true), None);
        assert!(cue_fault(0xa25c_431c, false, true).is_some());
        assert!(cue_fault(0xa25c_431c, false, false).is_some());
        assert_eq!(cue_fault(0xba71_c11c, false, false), None);
        assert!(cue_fault(0xba71_c11c, false, true).is_some());
        assert!(passes(&[], &[[2, 2]; 4]));
        assert!(!passes(&[], &[[0, 0]; 4]), "nothing read");
        assert!(!passes(&[], &[[2, 2], [2, 2], [2, 2], [0, 0]]));
        assert!(!passes(&["x".to_owned()], &[[2, 2]; 4]));
    }

    /// The handbrake reaches the tyres' cue; a wheeled vehicle someone
    /// else drives squeals at none (0x823696E8), a tank by its brake.
    #[test]
    fn a_brake_is_heard_on_her_own_vehicle_and_no_others_car() {
        use m2_engine::audio::PARAM_BRAKE;
        use m2_engine::spawn_sound::{ENGINE_LOOP_EVENT, TYRE_LOOP_EVENT};
        let mut audio = audio_with_engine(&[
            (ENGINE_LOOP_EVENT, m2_engine::audio::PARAM_REVERSE),
            (TYRE_LOOP_EVENT, PARAM_BRAKE),
        ]);
        let squeal = |audio: &GameAudio| {
            gains(audio)
                .into_iter()
                .find(|g| g.0 == PARAM_BRAKE)
                .map(|g| g.1)
        };
        let rolling = EngineInput {
            speed: 10.0,
            ..standing()
        };
        audio.engine(Some(rolling), 0.1);
        assert_eq!(squeal(&audio), Some(0.0));
        let braked = EngineInput {
            braking: true,
            ..rolling
        };
        audio.engine(Some(braked), 0.1);
        assert_eq!(squeal(&audio), Some(1.0));
        assert!(!others_brake(false, true));
        assert!(others_brake(true, true) && !others_brake(true, false));
    }

    /// Keys with no sound, broken nearer than one with a sound, don't
    /// take its place.
    #[test]
    fn silent_breaks_take_no_place_from_one_that_is_heard() {
        const KEY: u32 = 0x1234_5678;
        const SILENT: u32 = 0x0bad_0bad;
        let mut audio = audio_with_key(KEY);
        audio.keys.insert(SILENT, None);
        let mut sounds: Vec<Sound> = (0..5)
            .map(|i| Sound::Break {
                at: Vec3::new(0.0, 0.0, 1.0 + i as f32 * 0.1),
                key: SILENT,
            })
            .collect();
        sounds.push(Sound::Break {
            at: Vec3::new(0.0, 0.0, 9.0),
            key: KEY,
        });
        audio.play_fight(&sounds, None);
        assert_eq!(audio.out.with(|m| m.voice_count()), 1);
    }

    /// A contacts' pool full of heavy ones doesn't refuse a break.
    #[test]
    fn a_break_is_heard_with_the_contacts_pool_full() {
        const KEY: u32 = 0x1234_5678;
        let mut audio = audio_with_key(KEY);
        let at = Vec3::new(0.0, 0.0, 2.0);
        let contact = Sound::Contact {
            at,
            key: KEY,
            level: 1.0,
            priority: 1000.0,
            hit: false,
        };
        audio.play_fight(&[contact; m2_engine::sound_limits::ONE_SHOT_SLOTS], None);
        assert_eq!(audio.out.with(|m| m.voice_count()), 10);
        audio.play_fight(&[Sound::Break { at, key: KEY }], None);
        assert_eq!(audio.out.with(|m| m.voice_count()), 11);
    }

    /// A made-up cue of `sfx_survival_lp`'s shape: two short beats whose
    /// tracks loop over 0.8 s, two looping records, and a third of a second
    /// that plays once. Only the beats are not silent.
    fn heartbeat() -> KeySounds {
        use m2_assets::voice::{Record, StartDraw, TrackLoop, Variation};
        use m2_engine::audio::Variants;
        let every = TrackLoop {
            passes: 0xff,
            start: 0.0,
            end: 0.8,
        };
        let layer = |start, looping, seconds: f32, volume, loops: bool| {
            let record = Record {
                cue: 0,
                volume,
                min_distance: 0.0,
                max_distance: 0.0,
                start: StartDraw::FLAT,
                positional: false,
                exponent: 1.0,
                envelope: loops.then_some((0.0, 0.5)),
                wait: (0.0, 0.0),
                loops,
                variants: vec![(0, 0, 1.0)],
                variation: Variation::Single,
            };
            let buffer = SoundBuffer {
                hash: 1,
                channels: 1,
                rate: 48_000,
                samples: vec![16_384; (seconds * 48_000.0) as usize].into(),
            };
            m2_engine::audio::Layer {
                start,
                looping,
                sounds: KeySounds {
                    sounds: vec![(buffer, 1.0)],
                    volume,
                    variants: Some(Variants {
                        record,
                        sound: vec![Some(0)],
                        memory: Default::default(),
                    }),
                    ..Default::default()
                },
            }
        };
        let layers = vec![
            layer(0.1, every, 0.05, 1.0, false),
            layer(0.3, every, 0.05, 1.0, false),
            layer(0.0, TrackLoop::ONCE, 0.25, 0.0, true),
            layer(0.0, TrackLoop::ONCE, 0.4, 0.0, true),
            layer(0.0, TrackLoop::ONCE, 0.3, 0.0, false),
        ];
        KeySounds {
            sounds: layers[0].sounds.sounds.clone(),
            volume: 1.0,
            looped: Some(true),
            layers: Some(Arc::new(layers)),
            ..Default::default()
        }
    }

    /// Runs `audio` on in hundredths of a second and says which of the next
    /// `n` were heard.
    fn heard(audio: &GameAudio, n: usize) -> Vec<usize> {
        audio.out.with(|m| {
            let mut out = vec![0.0; m.rate() as usize / 100 * 2];
            (0..n)
                .filter(|_| {
                    m.mix(&mut out);
                    out.iter().any(|s| s.abs() > 0.01)
                })
                .collect()
        })
    }

    /// Her heartbeat goes by its tracks: the beats come again each pass and
    /// the loops go on, while the track that plays once does so once each
    /// time the cue starts. Stopped, the beats end and the loops ramp out.
    #[test]
    fn a_heartbeats_once_only_track_plays_once_while_its_beats_go_on() {
        const CUE: &str = "made_up_survival_lp";
        let mut audio = GameAudio::silent(None);
        let key = name_hash(CUE);
        audio.keys.insert(key, Some(Arc::new(heartbeat())));
        let playing = |audio: &GameAudio, voices: &[VoiceId]| -> Vec<bool> {
            let on = |m: &mut m2_engine::Mixer| voices.iter().map(|&v| m.is_playing(v)).collect();
            audio.out.with(on)
        };
        for _ in 0..2 {
            audio.ui_sound(CUE);
            let voices = audio.ui_playing[CUE].clone();
            assert_eq!(playing(&audio, &voices), [true; 5]);
            let beats = heard(&audio, 320);
            for pass in 0..4 {
                for (from, on) in [(0, false), (11, true), (18, false), (31, true), (38, false)] {
                    let at = pass * 80 + from;
                    assert_eq!(beats.contains(&at), on, "{at}: {beats:?}");
                }
            }
            assert_eq!(playing(&audio, &voices), [true, true, true, true, false]);
            audio.stop_ui_sound(CUE);
            assert_eq!(playing(&audio, &voices), [false, false, true, true, false]);
            assert!(heard(&audio, 60).is_empty());
            assert_eq!(audio.out.with(|m| m.voice_count()), 0);
        }
    }

    /// In the pause menu her heartbeat waits, whether it was playing or is
    /// only started then (its cue read meanwhile), and goes on from there
    /// after; the menu's own sounds play.
    #[test]
    fn a_heartbeat_waits_in_the_pause_menu() {
        use m2_engine::Category::{Chatter, Music, Vo, World};
        let pause = |audio: &GameAudio| {
            let (playing, starting) = ([World, Chatter, Vo, Music], [World, Chatter, Vo]);
            audio.out.with(|m| m.hold(&playing, &starting));
        };
        const CUE: &str = "made_up_survival_lp";
        for before in [true, false] {
            let mut audio = GameAudio::silent(None);
            let key = name_hash(CUE);
            audio.keys.insert(key, Some(Arc::new(heartbeat())));
            if before {
                audio.ui_sound(CUE);
                assert!(heard(&audio, 12).contains(&11));
            }
            pause(&audio);
            if !before {
                audio.ui_sound(CUE);
            }
            // (The first hundredth lets a sound cut off glide out.)
            assert_eq!(heard(&audio, 200), Vec::<usize>::new());
            let menu = SoundBuffer {
                hash: 2,
                channels: 1,
                rate: 48_000,
                samples: vec![16_384; 4800].into(),
            };
            audio.out.with(|m| m.play(Play::flat(menu).ui()));
            assert_eq!(heard(&audio, 20).len(), 10);
            audio.out.with(|m| m.release());
            // Where it was: 0.12 s in, or at its start.
            let on = heard(&audio, 80);
            let first = if before { 0 } else { 10 };
            assert_eq!(on.first(), Some(&first), "{on:?}");
            // The once-only track waited too, and has run out by now.
            assert_eq!(audio.out.with(|m| m.voice_count()), 4);
        }
    }

    /// One blast among trees: everything it breaks is heard the same
    /// frame by the same cue. Before the limit, 30 breaks were 30 copies
    /// of one buffer and the mix clipped.
    #[test]
    fn breaks_in_one_frame_do_not_stack_past_the_contact_limit() {
        const KEY: u32 = 0x1234_5678;
        let mut audio = audio_with_key(KEY);
        // `n` things broken in one frame, further off one by one: the
        // voices playing and the mix's peak.
        let mixed = |audio: &mut GameAudio, n: usize| {
            audio.out.with(|m| {
                *m = Mixer::new(48_000);
                m.set_listener(Vec3::ZERO, Vec3::Z);
            });
            let sounds: Vec<Sound> = (0..n)
                .map(|i| Sound::Break {
                    at: Vec3::new(0.0, 0.0, 2.0 + i as f32 * 0.1),
                    key: KEY,
                })
                .collect();
            audio.play_fight(&sounds, None);
            let mut out = vec![0.0; 2 * 960];
            audio.out.with(|m| {
                m.mix(&mut out);
                let peak = out.iter().fold(0.0f32, |p, s| p.max(s.abs()));
                (m.voice_count(), peak)
            })
        };
        let (one, level) = mixed(&mut audio, 1);
        assert_eq!(one, 1);
        let (voices, peak) = mixed(&mut audio, 30);
        eprintln!("one break {level:.3}; 30 in a frame: {voices} voices, peak {peak:.3}");
        assert_eq!(voices, m2_engine::tuning::CONTACTS_HEARD);
        assert!(peak < 1.0, "clipped: {peak}");
        assert!(peak <= level * 3.0 + 1e-3);
    }

    const FIRE: u32 = 0x8000_9e4f;
    const FIRE_CUE: u32 = 0x72a1_8b02;

    /// A silent audio with a looping fire cue read, full scale at the
    /// session log's level 0.79, and a template database naming the box
    /// flame that plays it.
    fn audio_with_fire() -> (GameAudio, m2_engine::world::Templates) {
        use m2_assets::voice::{Record, StartDraw, Variation};
        use m2_engine::audio::{KeySounds, Variants};
        let mut audio = GameAudio::silent(None);
        let set = 0x1111_2222;
        audio.gun_cues = GunCues::from_rows([[
            set,
            m2_engine::spawn_sound::CREATE_EVENT,
            m2_assets::animation_table::ANY,
            FIRE_CUE,
        ]]);
        let buffer = SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 48_000,
            samples: Arc::from(vec![i16::MAX; 48_000]),
        };
        let record = Record {
            cue: FIRE_CUE,
            volume: 0.79,
            min_distance: 4.0,
            max_distance: 100.0,
            start: StartDraw::FLAT,
            positional: true,
            exponent: 1.0,
            envelope: None,
            wait: (0.0, 0.0),
            loops: true,
            variants: vec![(0, 0, 1.0)],
            variation: Variation::Single,
        };
        audio.keys.insert(
            FIRE_CUE,
            Some(Arc::new(KeySounds {
                sounds: vec![(buffer, 1.0)],
                volume: 0.79,
                start: None,
                falloff: None,
                how: String::new(),
                looped: None,
                variants: Some(Variants {
                    record,
                    sound: vec![Some(0)],
                    memory: Default::default(),
                }),
                tracks: None,
                layers: None,
            })),
        );
        let mut db = m2_engine::world::Templates::default();
        db.names.insert(
            FIRE,
            "global_particle_firemediumsmoke_vehicle_box_flame".into(),
        );
        db.spawn_sounds.insert(
            FIRE,
            m2_engine::spawn_sound::SpawnSound {
                set,
                mode: 1,
                chance: 1.0,
                reach: None,
                engine: false,
            },
        );
        audio.out.with(|m| m.set_listener(Vec3::ZERO, Vec3::Z));
        (audio, db)
    }

    /// Mixes a tenth of a second: the peak before clipping.
    fn peak_of(audio: &mut GameAudio) -> f32 {
        audio.out.with(|m| {
            let mut out = vec![0.0; 2 * 4800];
            m.take_peaks();
            m.mix(&mut out);
            m.take_peaks().1
        })
    }

    /// The tree fire of 2026-12-24: one effect template started again and
    /// again at one place with one cue, each a voice in step with the
    /// others. Eight were eight times the level of one.
    #[test]
    fn identical_fires_at_one_place_do_not_stack() {
        let (mut audio, db) = audio_with_fire();
        let at = Vec3::new(0.0, 0.0, 2.0);
        let fire = |id| crate::particles::EffectObject::still(id, FIRE, at);
        audio.burning(&[fire(1)], Some(&db));
        assert_eq!(audio.out.with(|m| m.voice_count()), 1);
        let lone = peak_of(&mut audio);
        let eight: Vec<_> = (1..=8).map(fire).collect();
        audio.burning(&eight, Some(&db));
        let voices = audio.out.with(|m| m.voice_count());
        let peak = peak_of(&mut audio);
        eprintln!("one fire {lone:.3}; eight: {voices} voices, peak {peak:.3}");
        assert_eq!(voices, 3);
        assert!(peak <= lone.max(0.7) + 1e-3, "stacked: {peak} from {lone}");
        // One goes out: a waiting copy takes its place.
        let seven: Vec<_> = (2..=8).map(fire).collect();
        audio.burning(&seven, Some(&db));
        assert_eq!(audio.out.with(|m| m.fire_voices()), 3);
        // Another place is another three.
        let mut two: Vec<_> = seven.clone();
        two.extend(
            (9..=16).map(|id| {
                crate::particles::EffectObject::still(id, FIRE, Vec3::new(8.0, 0.0, 2.0))
            }),
        );
        audio.burning(&two, Some(&db));
        assert_eq!(audio.out.with(|m| m.fire_voices()), 6);
    }

    /// Much grass alight: thirty fires apart from each other, each cue of
    /// four looping tracks (the box flame's shape), beside a loud shot. A
    /// fire plays a voice a track, all go with it, and thirty neither take
    /// more than the fires' waves nor clip the mix.
    #[test]
    fn a_field_of_fires_keeps_to_its_waves_and_does_not_clip() {
        use m2_engine::audio::{FIRE_WAVES, Layer};
        let (mut audio, db) = audio_with_fire();
        let one = audio.keys[&FIRE_CUE].clone().expect("the fire's cue");
        let layers = (0..4)
            .map(|i| Layer {
                start: 0.01 * i as f32,
                looping: m2_assets::voice::TrackLoop::ONCE,
                sounds: KeySounds::clone(&one),
            })
            .collect();
        let mix = KeySounds {
            sounds: one.sounds.clone(),
            volume: 1.0,
            layers: Some(Arc::new(layers)),
            ..Default::default()
        };
        audio.keys.insert(FIRE_CUE, Some(Arc::new(mix)));
        let fire = |i: u64| {
            let at = Vec3::new((i % 6) as f32 * 2.0, 0.0, (i / 6) as f32 * 2.0);
            crate::particles::EffectObject::still(i, FIRE, at)
        };
        audio.burning(&[fire(0)], Some(&db));
        let lone = peak_of(&mut audio);
        assert_eq!(audio.out.with(|m| m.fire_voices()), 4);
        // Not turned down as many fires are: its four tracks, each of 0.79
        // under the mixer's own master.
        let master = audio.out.with(|m| m.master);
        assert!((lone - 4.0 * 0.79 * master).abs() < 0.01, "{lone}");
        let field: Vec<_> = (0..30).map(fire).collect();
        audio.burning(&field, Some(&db));
        let shot = one.sounds[0].0.clone();
        audio.out.with(|m| m.play(Play::flat(shot)));
        audio.out.with(|m| m.take_peaks());
        audio.out.with(|m| m.mix(&mut vec![0.0; 2 * 4800]));
        let waves = audio.out.with(|m| m.fire_voices());
        assert_eq!(waves, FIRE_WAVES);
        let (given, mixed) = audio.out.with(|m| m.take_peaks());
        assert!(given <= 1.0 + 1e-6 && mixed > 1.0, "{given} of {mixed}");
        audio.burning(&[], Some(&db));
        peak_of(&mut audio);
        assert_eq!(audio.out.with(|m| m.fire_voices()), 0);
    }

    #[test]
    fn a_cue_plays_its_variants() {
        let mut c = ClipSounds::new(
            [
                "fol_rustle_human_02",
                "fol_grenade_sidethrow_01",
                "fol_typing_01",
                "fol_typing_02",
            ]
            .map(|n| (name_hash(n), sound(name_hash(n))))
            .into(),
        );
        assert_eq!(c.sounds("fol_rustle_human").len(), 1);
        assert_eq!(c.sounds("FOL_Typing").len(), 2);
        assert!(c.sounds("footstep_walk").is_empty());
        assert_eq!(c.found.len(), 3);
    }

    fn sound(hash: u32) -> SoundBuffer {
        SoundBuffer {
            hash,
            channels: 1,
            rate: 100,
            samples: Arc::from(vec![0i16; 300]),
        }
    }

    fn engine(pitches: &[Option<f32>]) -> EngineSounds {
        EngineSounds {
            loops: pitches
                .iter()
                .enumerate()
                .map(|(i, &p)| (sound(i as u32), p))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn an_engine_idles_on_its_lowest_loop_and_crossfades_up() {
        let e = engine(&[Some(40.0), Some(80.0), Some(160.0)]);
        let idle = Engine::mix(&e, 0.0);
        assert_eq!(idle[0], (1.0, 1.0));
        assert!(idle[1].0.abs() < 1e-6 && idle[2].0 == 0.0);
        // Halfway between the first two loops: both, at one note.
        let mid = Engine::mix(&e, 0.25);
        assert!((mid[0].0 - mid[1].0).abs() < 1e-5);
        assert!((40.0 * mid[0].1 - 80.0 * mid[1].1).abs() < 0.5, "{mid:?}");
        let top = Engine::mix(&e, 1.0);
        assert!(top[2].0 > 0.999 && (top[2].1 - 1.0).abs() < 1e-5);
        // Gains keep their power across the crossfade.
        for rpm in [0.1, 0.4, 0.6, 0.9] {
            let p: f32 = Engine::mix(&e, rpm).iter().map(|(g, _)| g * g).sum();
            assert!((p - 1.0).abs() < 1e-4, "{rpm}: {p}");
        }
    }

    #[test]
    fn unmeasured_loops_bend_a_little_and_one_loop_bends_with_revs() {
        let e = engine(&[Some(40.0), None]);
        let mid = Engine::mix(&e, 0.5);
        assert!((mid[0].1 - 1.125).abs() < 1e-5 && (mid[1].1 - 0.875).abs() < 1e-5);
        let one = engine(&[None]);
        assert_eq!(Engine::mix(&one, 0.0), vec![(1.0, 0.8)]);
        assert_eq!(Engine::mix(&one, 1.0), vec![(1.0, 1.5)]);
    }

    /// The music table as the install has it: `mu_fac_pmc_explore_01` is a
    /// plain cue (looped, seconds -1) over record 1; `mu_shell_01` is only a
    /// group over record 2 (stream 89).
    fn music_table() -> m2_assets::CueTable {
        use m2_assets::voice::{Group, MixedCue, PlainCue, Record, Track, TrackLoop};
        let table = m2_assets::name_hash("music");
        let record = |cue: &str, stream: u32| Record {
            cue: m2_assets::name_hash(cue),
            volume: 1.0,
            min_distance: 10.0,
            max_distance: 1000.0,
            start: m2_assets::voice::StartDraw::FLAT,
            positional: false,
            exponent: 1.0,
            envelope: None,
            wait: (0.0, 0.0),
            loops: false,
            variants: vec![(table, stream, 1.0)],
            variation: m2_assets::voice::Variation::Single,
        };
        m2_assets::CueTable {
            hash: table,
            lines: Vec::new(),
            groups: vec![Group {
                cue: m2_assets::name_hash("mu_shell_01"),
                category: 0x9fe0_dcad,
                volume: 1.0,
                min_distance: 10.0,
                max_distance: 1000.0,
                streams: vec![(89, 1.0)],
                variation: m2_assets::voice::Variation::Random,
            }],
            records: vec![
                record("", 0),
                record("mu_fac_pmc_explore_01", 32),
                record("mu_shell_01", 89),
                record("ui_SatDes_BG_Loop", 54),
                record("mu_src_up_op_04", 144),
            ],
            cues: vec![PlainCue {
                cue: m2_assets::name_hash("mu_fac_pmc_explore_01"),
                record: 1,
                a: 0.5,
                seconds: -1.0,
            }],
            mixes: vec![MixedCue {
                cue: m2_assets::name_hash("MU_SRC_UP_OP_04_for_HQ"),
                seconds: 103.4,
                tracks: vec![Track {
                    table,
                    record: 4,
                    start: 0.0,
                    weight: 1.0,
                    level: 1.0,
                    looping: TrackLoop {
                        passes: 0,
                        start: -1.0,
                        end: -1.0,
                    },
                }],
                curves: vec![Vec::new()],
            }],
        }
    }

    #[test]
    fn a_music_cue_in_no_cue_list_entry_plays_by_its_record_and_loops() {
        let ui = UiSounds {
            music: Some(music_table()),
            ..Default::default()
        };
        assert_eq!(ui.music("mu_fac_pmc_explore_01"), Some((32, true)));
        // The pause menu's piece: a group, no plain cue (playtest 12: not
        // found, 16 times).
        assert_eq!(ui.music("mu_shell_01"), Some((89, true)));
        // A radio's song: a mixed cue of one track, over a record of
        // another name. It plays once (issue 1537: not found, so the PMC's
        // interior was silent).
        assert_eq!(ui.music("MU_SRC_UP_OP_04_for_HQ"), Some((144, false)));
        assert_eq!(ui.music("mu_src_radio"), None);
    }

    #[test]
    fn a_ui_cue_in_no_cue_list_entry_plays_by_its_record_looping_by_its_name() {
        let buffer = |hash: u32| SoundBuffer {
            hash,
            channels: 1,
            rate: 22050,
            samples: std::sync::Arc::from(vec![0i16; 2205]),
        };
        let ui = UiSounds {
            cues: Some(music_table()),
            sounds: (0..90).map(buffer).collect(),
            ..Default::default()
        };
        let (b, volume, looped) = ui.find("ui_SatDes_BG_Loop").unwrap();
        assert_eq!((b.hash, volume, looped), (54, 1.0, true));
        let (b, _, looped) = ui.find("mu_shell_01").unwrap();
        assert_eq!((b.hash, looped), (89, false));
        assert!(ui.find("ui_signal_ding_up").is_none());
        assert!(named_loop("sfx_survival_lp") && !named_loop("ui_HUD_Objective_New"));
    }
    // Playtest of 2026-12-29, 44: `edea2685` is one of Chris's lines for a
    // soldier of the oil company he killed (his table's `Destroy` set with
    // that person and `Self`), and was said at every wreck.
    #[test]
    fn a_wrecked_vehicle_gets_no_line_meant_for_a_person() {
        use m2_assets::chatter::{ChatterLine, ChatterSet, ChatterTable, NO_KEY};
        use m2_engine::chatter_lines::{DESTROY, TargetWord, faction_word, matching};
        let (me, oc) = (TargetWord::Myself.hash(), faction_word("OC").unwrap());
        let hostile = m2_assets::name_hash("Hostile");
        let set = |keys: [u32; 6], id| ChatterSet {
            keys,
            lines: vec![ChatterLine {
                id,
                weight: 1.0,
                missions: [0; 3],
                flags: 0x19,
                second: 100.0,
            }],
        };
        let table = ChatterTable {
            version: 3,
            sets: vec![
                set([DESTROY, oc, me, NO_KEY, NO_KEY, NO_KEY], 0xedea_2685),
                // Mattias's.
                set(
                    [
                        DESTROY,
                        TargetWord::Apc.hash(),
                        NO_KEY,
                        NO_KEY,
                        hostile,
                        NO_KEY,
                    ],
                    0x1da2_d5ed,
                ),
            ],
        };
        let ids = |words: &[u32]| {
            let (event, facts) = hero_event(&Remark::Kill(words.to_vec())).unwrap();
            let sets = matching(&table, event, &facts);
            sets.iter().map(|s| s.lines[0].id).collect::<Vec<_>>()
        };
        let (vehicle, foe) = (TargetWord::Vehicle.hash(), TargetWord::Enemy.hash());
        let (car, apc) = (TargetWord::Car.hash(), TargetWord::Apc.hash());
        assert_eq!(ids(&[TargetWord::Soldier.hash(), oc]), [0xedea_2685]);
        assert_eq!(ids(&[vehicle, car, foe]), []);
        assert_eq!(ids(&[vehicle, apc, foe]), [0x1da2_d5ed]);
        assert_eq!(ids(&[vehicle, apc]), [], "no foe's");
        // Nor by the stand-ins, with no table read.
        for hero in [Hero::Chris, Hero::Mattias, Hero::Jennifer] {
            assert!(hero_cues(hero, &Remark::Wreck).is_empty(), "{hero}");
            let wreck = Remark::Kill(vec![vehicle, car, foe]);
            assert!(hero_cues(hero, &wreck).is_empty(), "{hero}");
        }
    }

    #[test]
    fn her_remarks_find_her_tables_sets_by_their_keys() {
        use m2_assets::chatter::{ChatterLine, ChatterSet, ChatterTable, NO_KEY};
        use m2_engine::chatter_lines::{DAMAGE, DESTROY, TargetWord, faction_word, matching};
        let me = TargetWord::Myself.hash();
        let vz = faction_word("VZ").unwrap();
        let line = |id| ChatterLine {
            id,
            weight: 1.0,
            missions: [0; 3],
            flags: 0x10,
            second: 100.0,
        };
        let set = |keys: [u32; 6], id| ChatterSet {
            keys,
            lines: vec![line(id)],
        };
        // As in each hero's table: a VZ soldier killed by her, a civilian
        // killed by her, her own death, a hit on her by an enemy.
        let table = ChatterTable {
            version: 3,
            sets: vec![
                set([DESTROY, vz, me, NO_KEY, NO_KEY, NO_KEY], 1),
                set(
                    [
                        DESTROY,
                        TargetWord::Civilians.hash(),
                        me,
                        NO_KEY,
                        NO_KEY,
                        NO_KEY,
                    ],
                    2,
                ),
                set([DESTROY, me, NO_KEY, NO_KEY, NO_KEY, NO_KEY], 3),
                set(
                    [DAMAGE, me, TargetWord::Enemy.hash(), NO_KEY, NO_KEY, NO_KEY],
                    4,
                ),
            ],
        };
        let ids = |r: &Remark| {
            let (event, facts) = hero_event(r).unwrap();
            matching(&table, event, &facts)
                .iter()
                .map(|s| s.lines[0].id)
                .collect::<Vec<_>>()
        };
        let vz_soldier = vec![TargetWord::Soldier.hash(), vz];
        assert_eq!(ids(&Remark::Kill(vz_soldier)), [1]);
        assert_eq!(ids(&Remark::Kill(vec![TargetWord::Civilians.hash()])), [2]);
        assert_eq!(ids(&Remark::Down), [3]);
        assert_eq!(ids(&Remark::Hurt), [4]);
        // 0x82252150 and 0x8220D160: the event alone, she the target of the
        // first; neither waits for the port's own gap, only for the line
        // before.
        use m2_engine::chatter_lines::{FIRE, WORN};
        let (event, facts) = hero_event(&Remark::Worn(WORN)).unwrap();
        assert_eq!((event, facts.target), (WORN, vec![me]));
        assert_eq!(hero_event(&Remark::Fire).unwrap().0, FIRE);
        let now = Instant::now();
        let after = |s: f32| now + Duration::from_secs_f32(s);
        for r in [Remark::Worn(WORN), Remark::Fire] {
            assert!(remark_may(&r, now, after(REMARK_GAP - 1.0)));
            assert!(!remark_may(&r, now, after(REMARK_GAP + 1.0)));
        }
        assert!(!remark_may(&Remark::Hurt, now, after(1.0)));
        assert!(remark_may(&Remark::Down, now, after(REMARK_GAP + 1.0)));
        // A kill with nobody known answers no set.
        assert!(ids(&Remark::Kill(Vec::new())).is_empty());
        assert!(hero_event(&Remark::Wreck).is_none());
    }
}
