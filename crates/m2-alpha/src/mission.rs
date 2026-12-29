//! The game's mission scripts running alongside play (`--mission`): the
//! first contract starts as in the game, the scripts follow the player
//! about, and what they want shown (objectives, markers, messages) is
//! handed to the HUD.
//!
//! The scripts' world is [`m2_game::mission`]'s: the layers' entities by
//! name, with mission layers streamed in and out as the scripts ask.
//! Objective texts are the game's own English strings (read from `vz.wad`
//! by [`m2_game::mission::GameData`]). Soldiers of the island killed in
//! play die in the scripts' world too.
//! Ground vehicles of theirs near the player (dropped jeeps, a tank) are
//! loaded and placed where they say, to be driven; which model a vehicle
//! template is (`"M151 Softtop (VZ)"`) comes from the template database,
//! or is guessed from the models' texture names (`vz_veh_truck_m151`).
//! The models of the state layers they load (a mission's gates) stand
//! while the layer is in, and break when the scripts' object dies. A
//! target to destroy that is such a model (the first contract's gates)
//! falls only to a support strike: the videos' gates stood through
//! grenade-launcher hits and fell to the Satellite Guided Bomb, one of
//! which is given her free while such a target is marked
//! ([`crate::support`]); others to a blast by them or a vehicle driven
//! into them. Their
//! deliveries come by helicopter ([`crate::flights`]): the crate, the jeep
//! and the tank hang under it until it lets go over the drop point. Their
//! boats load as their ground vehicles do; a layer's boat on its own
//! patrol drives it ([`crate::traffic`]).
//!
//! The scripts' log goes to `m2-alpha-mission.log` beside the settings.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write as _};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use crate::mem_log::{Every, SAY_EVERY};
use m2_assets::{WadArchive, name_hash};
use m2_engine::heli_path::{AtEnd, HeliPath};
use m2_engine::memory::{self, Held};
use m2_engine::vehicle::DRIVABLE;
use m2_engine::winch::WinchState;
use m2_engine::world::member_stem;
use m2_engine::{
    CatalogueEntry, Install, Physics, StaticKey, TemplateInfo, Templates, VehicleKind,
};
use m2_game::api::{CONTEXT_REACH, Camera, Command, VISIBLE_RANGE};
use m2_game::events::World as _;
use m2_game::follow_role::FollowStep;
use m2_game::hud::ObjectiveMessage;
use m2_game::layers::LayerOp;
use m2_game::mission::{GameData, Mission, PLAYER};
use m2_game::vehicle_state::VehicleCommand;
use m2_math::glam::{Mat4, Quat, Vec3, Vec3Swizzles};

use crate::combat::{self, Weapon};
use crate::config::Config;
use crate::flights::{Copter, Leaves, Load, Seated, exit_point};
use crate::game::{Game, Put, RAISED_AFTER, RAISED_NEAR, get_out, place};
use crate::gamehud::{HudCall, Plain, RadarRegion};
use crate::hero::Hero;
use crate::ridehijack::{self, RideHijack};
use crate::scene::NOT_DRIVABLE;
use crate::support::{self, FALLBACK_AFTER, Kind};

#[cfg(test)]
mod pda_pause;
mod script_buttons;
pub use script_buttons::{play_tick, selection};

/// The scripts run ten times a second.
const STEP: f32 = 0.1;
/// Seconds after the scripts start from a save that where the story
/// stands is logged: by then they have taken the save in (invented).
const LOAD_REPORT_SECONDS: f32 = 15.0;
/// A scripted voice line to play: the mission's id for it, its cue, and
/// where it is said (`None`: flat).
pub type ScriptLine = (u32, String, Option<Vec3>);

/// The grenades' weapon template.
const GRENADE: &str = "Grenade";
/// What she throws to mark a support call: the scripts' support manager
/// runs on it (its `ObjectScript`), and it marks the spot when its timer
/// runs out (`TriggerOnTimer`; 4 s if the template can't be read).
const MARKER: &str = "Smoke Grenade Projectile";
const MARKER_TIMER: f32 = 4.0;
/// `--support` calls come this long into the scripts' run (seconds), once
/// she is on foot on land, with this much cash and fuel: enough for any
/// item.
const SUPPORT_AFTER: f64 = 2.0;
const SUPPORT_CASH: f64 = 1.0e7;
const SUPPORT_FUEL: f64 = 1000.0;
/// She is ashore this far above the water (metres): not seated in the
/// start's boat, which the scripts don't count as driving.
const ASHORE_HEIGHT: f32 = 2.0;
/// The scripts' steps between looks at her support stock, cash and fuel
/// (and at once after anything that changes them).
const STOCK_LOOK: u32 = 10;
/// ... for this long without a break (seconds): she stands ashore a moment
/// at the start, before the scripts seat her in the boat.
const SUPPORT_ASHORE: f32 = 10.0;
/// Her rifle's template in the first contract.
const CARBINE: &str = "Carbine";

/// The water's surface as the layers' boats and docks show it (8 patrol
/// boats and 4 air boats at exactly -36 m, docks at -36.0 to -36.4).
pub(crate) const WATERLINE: f32 = -36.0;
/// How close a blast destroys a target the scripts named, metres: from
/// its model's box, or from its place when it shows no model.
const BLAST_PAD: f32 = 4.0;
const BLAST_REACH: f32 = 10.0;
/// A target is rammed by driving into its box (padded this much, metres,
/// for the vehicle's front to its middle) at this speed or more (m/s), as
/// fast as it went in the last half second or so.
const RAM_PAD: f32 = 4.0;
const RAM_SPEED: f32 = 6.0;
const SPEED_FADE: f32 = 12.0;
/// Seconds an objective message stays up. A tutorial line stays until
/// the scripts take it down or put up another (their tutorial manager
/// shows one with no time of its own: round 96).
const MESSAGE_TIME: f32 = 6.0;
/// The scripts' vehicles are loaded within this far of the player, metres
/// (invented), or as far as they are awake if that is farther
/// ([`wanted_at`]). At most this many (invented) within that reach at once,
/// wrecks and those they removed not counted; one farther off loads only
/// while fewer than this many are in play near and far ([`may_load`]), so
/// with far ones out first there can be more in all.
const VEHICLE_REACH: f32 = 300.0;
const MAX_VEHICLES: usize = 24;
/// The scripts put vehicles they don't need yet far under the island
/// (about 40 km down): those below this height aren't placed.
const HIDDEN_BELOW: f32 = -1000.0;
/// Steps between looks for the scripts' vehicles near the player.
const VEHICLE_LOOK: u32 = 10;

/// What the HUD shows for the mission.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MissionView {
    /// A line about the scripts themselves (loading, failed), if any.
    pub status: Option<String>,
    /// How black the scripts' screen fade has it, 0 to 1 (as she is
    /// moved to the next contract).
    pub black: f32,
    /// The colour (RGBA, 0 to 1) the scripts cover her screen with, over
    /// the HUD: the red as her health falls under 10 ([`Cover`]).
    pub cover: Option<[f32; 4]>,
    /// The objectives to do, readable.
    pub objectives: Vec<String>,
    /// The tutorial line up, readable.
    pub tutorial: Option<String>,
    /// The same line with its key tokens (`[pda]`) as the scripts' text
    /// has them, for the game's own tutorial box to draw as glyphs.
    pub game_tutorial: Option<String>,
    /// The last support call turned down, numbered: the line the HUD's
    /// message box shows for it once ([`support::refusal`]).
    pub support_notice: Option<(u32, String)>,
    /// The keys bound to those tokens (`("pda", "P")`), for the game's own
    /// HUD to name those its fonts have no picture for.
    pub key_names: Vec<(String, String)>,
    /// Markers over targets.
    pub markers: Vec<MarkerView>,
    /// The radar's objective blips (`Hud.Radar.AddObjective`), what the
    /// minimap shows.
    pub radar: Vec<RadarView>,
    /// The markers drawn as models: tripwires, `Marker.Add3D`'s and
    /// `Marker.Add`'s ([`crate::marker_models`]).
    pub models: Vec<crate::marker_models::MarkerModel>,
    /// The newest objective message: completed (or else added), and text.
    pub message: Option<(bool, String)>,
    /// The same message as the scripts sent it, for the game's own HUD to
    /// word.
    pub game_message: Option<ObjectiveMessage>,
    /// The contract was just completed (for [`BANNER_TIME`] seconds).
    pub contract_complete: bool,
    /// Her cash, as the scripts hold it.
    pub cash: Option<f64>,
    /// Her fuel, and her support stock by item key (`MrxPmc`'s), for the
    /// HUD's own `MrxPmc` to answer as the scripts would (the shop's and
    /// the PDA's stockpile counts).
    pub fuel: Option<f64>,
    pub stock: Vec<(String, u32)>,
    /// The contract's fanfare waits for Enter to close it
    /// ([`MissionLink::close_fanfare_without_hud`]).
    pub fanfare_waiting: bool,
    /// That fanfare is a failed contract's.
    pub fanfare_failed: bool,
    /// The regions the scripts have on the radar (see [`RADAR_REGIONS`]).
    pub radar_regions: Vec<RadarRegion>,
    /// The scripts' latest calls to the HUD's interface (see [`HUD_CALLS`]).
    pub hud_calls: Vec<HudCall>,
    /// The contract's objective list for the PDA as the scripts send it
    /// (`Net.SendEvent_AddPDAMission`): text id and icon tag each.
    pub pda_objectives: Vec<(String, String)>,
    /// Whether she is trespassing in a faction's zone, and whose (`"Vz"`),
    /// as the zone's script last told the HUD (see [`TRESPASS`]).
    pub trespass: Trespass,
    /// The faction of the vehicle she rides, as the scripts have it: its
    /// template's guid. `None` on foot, and in a civilian's or the PMC's.
    pub vehicle_faction: Option<u32>,
    /// Whether vehicle disguises work, as the scripts set it.
    pub vehicle_disguise: bool,
    /// Her disguise while one holds: how much is left and whether it holds.
    pub disguise: Option<(f32, bool)>,
    /// The size and reach of the markers over pickups, as the scripts set
    /// them ([`crate::pickup_marker`]).
    pub pickup_markers: m2_game::hud::PickupMarkers,
}

/// An objective blip on the radar (`Hud.Radar.AddObjective`), as the
/// minimap shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct RadarView {
    /// Where (world): its target's place plus its offset, or its own.
    pub at: Vec3,
    /// Its texture (`objective_action`), from the scripts' radar icons;
    /// `None` for a blip given none.
    pub icon: Option<String>,
    /// RGBA.
    pub colour: [u8; 4],
    /// Kept on the rim while out of range (see [`m2_game::hud::Blip`]).
    pub sticky: bool,
    /// Draw order: lower over higher.
    pub sort: i64,
    /// Its sonar rings, under its icon: their texture and colour, and
    /// each one's width (radar units) and opacity
    /// ([`m2_game::radar_anim::SonarAnim`]).
    pub rings: Option<Rings>,
    /// Half its width and height, in the radar's own units (see
    /// [`m2_game::hud::Blip::size`]).
    pub size: [f32; 2],
    /// Its target's heading (yaw), when it has a target.
    pub yaw: Option<f32>,
    /// Turns with the map, and takes its target's heading (the scripts'
    /// `bRotate` and `bOriented`).
    pub rotate: bool,
    pub oriented: bool,
}

/// A blip's sonar rings: their texture and colour, and each one's width
/// and opacity.
pub type Rings = (String, [u8; 3], Vec<(f32, f32)>);

/// A marker the scripts put over one of their objects (`Marker.AddBlip`),
/// as the HUD shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerView {
    /// Where: its height over its target, and its lift; over the soldier a
    /// spawn target placed, where he is now.
    pub at: Vec3,
    /// How much of that is its target's body's height, metres
    /// ([`lift_markers`]).
    pub lift: f32,
    /// Its texture (`HUD_objective_destroy`).
    pub icon: String,
    /// RGBA.
    pub colour: [u8; 4],
    /// Its fade, metres: opaque within `near`, gone beyond `far` (see
    /// [`MarkerView::alpha_from`]).
    pub near: f32,
    pub far: f32,
    /// Its fade measures the distance over the ground only (the call's
    /// "2D only").
    pub flat: bool,
    /// Its size as the scripts ask (the call's first size, 32 in the first
    /// contract's).
    pub size: f32,
    /// Its edge distance, metres (-1: never held on the screen's edge;
    /// [`crate::blip::place`]).
    pub edge: f32,
    /// Its group, of which only the nearest few are drawn
    /// ([`crate::blip::within_limit`]).
    pub group: Option<String>,
    /// Its pulse's colour while it pulses (`Marker.Pulse`).
    pub pulse: Option<[u8; 3]>,
}

impl MarkerView {
    /// What the marker asks to be done there (`destroy`, `deliverable`):
    /// its texture's name without the prefix.
    pub fn label(&self) -> String {
        self.icon
            .trim_start_matches("HUD_objective_")
            .replace('_', " ")
    }

    /// How opaque it shows to someone at `from`, 0 to 1 (from the 360
    /// code, the marker renderer): 1 within `near`, 0 beyond `far`, and in
    /// between `(far² - d²) / (far² - near²)`, linear in the squared
    /// distance `d²`. A `flat` marker leaves height out of `d`.
    ///
    /// The game measures from the camera (from the 360 code: the
    /// renderer reads its view's camera-to-world translation), so `from`
    /// is the camera's position.
    pub fn alpha_from(&self, from: Vec3) -> f32 {
        let mut off = self.at - from;
        if self.flat {
            off.y = 0.0;
        }
        let d2 = off.length_squared();
        let (near2, far2) = (self.near * self.near, self.far * self.far);
        if d2 > far2 {
            0.0
        } else if d2 <= near2 {
            1.0
        } else {
            (far2 - d2) / (far2 - near2)
        }
    }
}

/// What `FactionZone` last told the HUD (`TrespassStateChange`): whether
/// she is trespassing, and the zone's faction as the HUD's radar names it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trespass {
    pub inside: bool,
    pub faction: Option<String>,
}

/// The radios ([`m2_engine::music_source`]): within a radio's reach (one
/// whose layer is in and whose playlist the scripts filled) its playlist
/// plays over the score, song after song; out of reach the score comes
/// back. From the 360 code (0x82362E30, 0x82363230, 0x82363300):
/// - Being in reach or out of it counts once it has stood for 1.5 s.
/// - A radio starts only over a state of the score it may take over
///   from ([`Mission::radio_may_play`]), and ends when the scripts ask the
///   score for another.
/// - The score goes to the radios' own state (`source`) as one begins, and
///   from there to the combat music as from any calm state; the radio ends
///   once the score has left that state.
/// - The score's state is kept as a radio begins, and asked for again on
///   leaving its reach. Inferred: not when the scripts ended the radio,
///   theirs being the newer state.
/// - The radio playing keeps playing until she leaves its own reach.
/// - The song is a random one of the playlist but the one just played,
///   one draw over the others; the next starts as one ends, after the
///   wait the playlist gives (0 on every one the scripts make).
///
/// Not as the 360's (docs/fidelity/GAPS.md): the song plays on the score's
/// decks, where the 360 plays it as a sound of the radio's.
#[derive(Debug, Default)]
struct Radio {
    /// The score's cue as the scripts last set it.
    score: Option<String>,
    /// The score's state as the radio playing began.
    kept: Option<String>,
    /// The radio playing over it (its entity, cue, place and reach).
    playing: Option<(u32, String, Vec3, f32)>,
    /// The random numbers the song draw takes (the engine's generator).
    seed: u32,
    /// The song last started, which the next draw leaves out.
    last: Option<String>,
    /// The song playing ran out.
    ended: bool,
    /// Whether a radio was in reach last frame, and for how long that has
    /// stood (seconds, to [`RADIO_SETTLE`]).
    in_reach: bool,
    settled: f32,
    /// The radio she hears, as last settled.
    heard: Option<m2_engine::music_source::MusicSource>,
    /// The scripts' asks of the score last frame.
    asks: u32,
    /// The score went to the radios' own state as the radio began.
    in_source: bool,
    /// The score's piece ran out (a one-off, a mission's success): it is
    /// not to come back after the pause menu.
    over: bool,
}

/// How long being in or out of a radio's reach must stand before it
/// counts (seconds, 0x820BB6AC).
const RADIO_SETTLE: f32 = 1.5;

/// Song `k` of `len` drawn by `random`, never `last` (when there is
/// another).
fn draw_song(len: usize, last: Option<usize>, random: u32) -> usize {
    match last.filter(|&l| l < len && len > 1) {
        Some(l) => {
            let k = random as usize % (len - 1);
            if k >= l { k + 1 } else { k }
        }
        None => random as usize % len.max(1),
    }
}

impl Radio {
    /// What the music changes to, when it does.
    fn update(&mut self, game: &Game, mission: &Mission, dt: f32) -> Option<Option<String>> {
        let her = game.focus();
        let in_reach: Vec<_> = game
            .scene
            .world
            .iter()
            .flat_map(|w| &w.index.music_sources)
            .filter(|s| game.scene.people.layer_in(Some(s.layer)))
            .filter(|s| s.at.distance(her) < s.reach)
            .copied()
            .collect();
        self.follow(&in_reach, her, mission, dt)
    }

    /// The score goes to `cue`: whether that is heard now, no radio
    /// playing over it.
    fn score_plays(&mut self, cue: &Option<String>) -> bool {
        self.score.clone_from(cue);
        self.over = false;
        self.playing.is_none()
    }

    /// The music ran out: a radio playing goes on to its next song, and
    /// the score's piece is over.
    fn ran_out(&mut self) {
        self.ended = true;
        self.over |= self.playing.is_none();
    }

    /// The pause menu's scripts changed the music to `cue` (its
    /// `mu_shell_01`, then nothing on leaving), which `play` does, given a
    /// cue and a radio's place and reach. The menu's state interrupts, and
    /// leaving it brings back what it took over from, though the scripts
    /// ask for `silence` (0x82363CE0): the radio's song, else the score's
    /// piece, unless that had run out. Not as the 360: it starts again,
    /// where that goes on from its place.
    fn pause_music(
        &mut self,
        mission: Option<&mut Mission>,
        cue: Option<String>,
        mut play: impl FnMut(Option<&str>, Option<(Vec3, f32)>),
    ) {
        play(cue.as_deref(), None);
        if cue.is_some() {
            return;
        }
        if let Some((_, song, at, reach)) = &self.playing {
            play(Some(song), Some((*at, *reach)));
        } else if let Some(piece) = mission
            .filter(|_| !self.over)
            .and_then(|m| m.music_playing())
        {
            play(Some(&piece), None);
        }
    }

    /// What the music changes to, when it does, with the radios `in_reach`
    /// of `her`.
    fn follow(
        &mut self,
        in_reach: &[m2_engine::music_source::MusicSource],
        her: Vec3,
        mission: &Mission,
        dt: f32,
    ) -> Option<Option<String>> {
        let asks = mission.music_asks();
        // Another state than the radio's: the scripts asked for it, or the
        // score went there by itself, to the combat music (0x82362E30).
        let asked = asks != std::mem::replace(&mut self.asks, asks)
            || (self.in_source && !mission.in_source_music());
        let near = self
            .settle(in_reach, her, dt)
            .filter(|_| match &self.playing {
                Some(_) => !asked,
                None => mission.radio_may_play(),
            });
        let was_playing = self.playing.is_some();
        let change = self.tune(near, |hash| mission.playlist(hash));
        let change = self.keep(
            was_playing,
            asked,
            change,
            || mission.music_state(),
            |kept| mission.restore_music(kept),
        );
        match (was_playing, self.playing.is_some()) {
            (false, true) => {
                self.in_source = mission.enter_source_music();
                if self.in_source {
                    self.score = None;
                }
            }
            (_, false) => self.in_source = false,
            _ => {}
        }
        if change.is_some() {
            self.over = false;
        }
        change
    }

    /// Keeps the score's `state` as a radio begins, and on leaving it has
    /// `restore` bring that back in place of `change`, unless the scripts
    /// `asked` for another.
    fn keep(
        &mut self,
        was_playing: bool,
        asked: bool,
        change: Option<Option<String>>,
        state: impl FnOnce() -> String,
        restore: impl FnOnce(&str) -> Option<String>,
    ) -> Option<Option<String>> {
        match (was_playing, self.playing.is_some()) {
            (false, true) => self.kept = Some(state()),
            (true, false) => {
                if let Some(kept) = self.kept.take().filter(|_| !asked) {
                    self.score = restore(&kept);
                    return Some(self.score.clone());
                }
            }
            _ => {}
        }
        change
    }

    /// The radio she hears of those `in_reach` of her: the one playing
    /// while she is in its reach, else the nearest, a change of being in
    /// reach or out of it counting after [`RADIO_SETTLE`].
    fn settle(
        &mut self,
        in_reach: &[m2_engine::music_source::MusicSource],
        her: Vec3,
        dt: f32,
    ) -> Option<m2_engine::music_source::MusicSource> {
        self.settled = (self.settled + dt).min(RADIO_SETTLE);
        if self.in_reach == in_reach.is_empty() {
            self.in_reach = !in_reach.is_empty();
            self.settled = 0.0;
        }
        let playing = self.playing.as_ref().map(|r| r.0);
        if self.settled < RADIO_SETTLE {
            return self.heard.filter(|s| playing == Some(s.entity));
        }
        self.heard = match playing {
            Some(p) => in_reach.iter().find(|s| s.entity == p).copied(),
            None => in_reach
                .iter()
                .min_by(|a, b| a.at.distance(her).total_cmp(&b.at.distance(her)))
                .copied(),
        };
        self.heard
    }

    /// The music's change as the radio in reach is `near`, its songs by
    /// its playlist's hash from `playlist`.
    fn tune(
        &mut self,
        near: Option<m2_engine::music_source::MusicSource>,
        playlist: impl Fn(u32) -> Vec<String>,
    ) -> Option<Option<String>> {
        let playing = self.playing.as_ref().map(|r| r.0);
        let ended = std::mem::take(&mut self.ended);
        match near {
            Some(s) if playing != Some(s.entity) || ended => {
                let list = playlist(s.playlist);
                if list.is_empty() {
                    return None;
                }
                self.seed = self
                    .seed
                    .wrapping_mul(0x0019_660d)
                    .wrapping_add(0x3c6e_f35f);
                let last = self
                    .last
                    .as_ref()
                    .and_then(|l| list.iter().position(|c| c == l));
                let cue = list[draw_song(list.len(), last, self.seed >> 16)].clone();
                self.last = Some(cue.clone());
                eprintln!(
                    "mission: radio {:#x} at {:.0} plays {cue} ({} in its playlist)",
                    s.entity,
                    s.at,
                    list.len()
                );
                self.playing = Some((s.entity, cue.clone(), s.at, s.reach));
                Some(Some(cue))
            }
            None if playing.is_some() => {
                eprintln!("mission: out of the radio's reach, the score again");
                self.playing = None;
                Some(self.score.clone())
            }
            _ => None,
        }
    }
}

/// How the score stands, for the log: why combat music does or does not
/// follow from those aware of her.
fn score_stands(mission: &Mission, radio: bool) -> String {
    let (moves, locked) = mission.music_moves();
    format!(
        "the score of {} is in {}{}{}{}",
        mission.music_faction(),
        mission.music_state(),
        if moves { "" } else { ", dynamic music off" },
        if locked { ", action level locked" } else { "" },
        if radio { ", a radio over it" } else { "" },
    )
}

/// The score and the radios of a mission without a world, as
/// [`MissionLink::update`] steps them in play: for `--combat-music-check`
/// and the tests.
#[derive(Default)]
pub(crate) struct ScoreRun {
    radio: Radio,
    /// What is heard: the last cue the music changed to.
    pub heard: Option<String>,
}

impl ScoreRun {
    /// A step of `dt` seconds, with the radios `near` her in reach and
    /// `aware` hostile and aware of her, by group.
    pub fn step(
        &mut self,
        m: &mut Mission,
        near: &[m2_engine::music_source::MusicSource],
        aware: [u32; 4],
        dt: f32,
    ) {
        if let Some(cue) = self.radio.follow(near, Vec3::ZERO, m, dt) {
            self.heard = cue;
        }
        m.set_hostile_aware(aware);
        m.tick(f64::from(dt));
        for c in m.take_commands() {
            if let Command::Music(cue) = c
                && self.radio.score_plays(&cue)
            {
                self.heard = cue;
            }
        }
    }

    /// The pause menu opened and closed again.
    pub fn pause(&mut self, m: &mut Mission) {
        for cue in [Some("mu_shell_01".to_owned()), None] {
            self.radio.pause_music(Some(&mut *m), cue, |cue, _| {
                self.heard = cue.map(str::to_owned);
            });
        }
    }
}

/// Seconds the contract's completion stays up.
const BANNER_TIME: f32 = 10.0;

/// The regions the scripts put on the radar (`Hud.Radar:AddLineRegion`:
/// the world's boundary, shaded outside, as `WifVzBoundary` draws it),
/// kept by the region's name (the port's `__m2_object_name`: the scripts'
/// `Object.GetName` answers a hash) in `__m2_radar_regions` for the game HUD,
/// which runs the radar in a Lua state of its own. Here the call reaches
/// no radar (there are no widgets in this state) and goes on as it would.
const RADAR_REGIONS: &str = r#"
__m2_radar_regions = {}
local radar = Hud and Hud.Radar
if radar then
    local add, remove = radar.AddLineRegion, radar.RemoveLineRegion
    radar.AddLineRegion = function(self, t)
        local name = t and t.uGuid and __m2_object_name and __m2_object_name(t.uGuid)
        if name then
            __m2_radar_regions[name] = {
                nRed = t.nRed, nGreen = t.nGreen, nBlue = t.nBlue,
                nAlpha = t.nAlpha, bInvert = t.bInvert and true or false,
            }
        end
        if add then return add(self, t) end
    end
    radar.RemoveLineRegion = function(self, t)
        local name = t and t.uGuid and __m2_object_name and __m2_object_name(t.uGuid)
        if name then __m2_radar_regions[name] = nil end
        if remove then return remove(self, t) end
    end
end
"#;

/// The faction zones' word to the HUD (`MrxGui.SendEvent{ EventType =
/// "TrespassStateChange", bTrespassing, sFaction }`): the game HUD runs in
/// a Lua state of its own, so the latest is kept in `__m2_trespass` for it.
/// The event then goes on as it would.
const TRESPASS: &str = r#"
__m2_trespass = { bTrespassing = false }
local gui = rawget(_G, "MrxGui")
if type(gui) == "table" and type(gui.SendEvent) == "function" then
    local send = gui.SendEvent
    gui.SendEvent = function(t, ...)
        if type(t) == "table" and t.EventType == "TrespassStateChange" then
            __m2_trespass = { bTrespassing = t.bTrespassing and true or false,
                sFaction = t.sFaction }
        end
        return send(t, ...)
    end
end
"#;

/// The scripts' calls to the HUD's interface through the engine's `Hud`
/// library (`Hud.Fanfare:Create`, `:AddItem`, `:Commence` as a contract
/// ends...), which the engine hands to the HUD's `HudInterface`: kept,
/// with their data copied as it was, in `__m2_hud_calls` (the latest 512)
/// for the game HUD, which runs in a Lua state of its
/// own. Each call then goes on as it would. The groups and methods are
/// those `MrxGuiInterface` gives `HudInterface`.
///
/// Inside such a call the scripts' `MrxGuiManager.ToggleHud` does nothing
/// here: the HUD runs the same call in its own state, so its own copy of
/// the widget puts the HUD to sleep and wakes it again as it closes. From
/// the scripts (no executable read): `ToggleHud(p, false)` adds one to the
/// player's `nHudState` and sleeps every HUD widget, `ToggleHud(p, true)`
/// takes one off and wakes them only once it is back to 0 (`MrxGuiManager`
/// `vz_73962eb2`, lines 146 to 197); `CommenceFanfare` hides the HUD if
/// `GetHudState` says it shows and `_EndFanfare` shows it again on that
/// note (`vz_da6af53d`, lines 635 to 638 and 954 to 955); the shop does the
/// same (`vz_16316efa`, 401 to 403 and 718 to 719). This state's copy of
/// the fanfare never closes (the HUD's callback reaches the mission's
/// callback directly), so its hide, passed on as a `GuiManager` call, left
/// the HUD's count at 1 and the HUD asleep once the contract's fanfare
/// closed (VzaCon001's end, as she comes out at the PMC's hut).
///
/// `Pda:SetSuppressed` does nothing here when a fanfare calls it, for the
/// same reason: `CommenceFanfare` suppresses the PDA and
/// `_DeleteFanfareWidget` lets it go (`MrxGuiHudMessage`, `vz_da6af53d`,
/// lines 648 to 650 and 1007 to 1008; recovered data). The HUD's copy does
/// both to the HUD's PDA. Here only the first ran, and after one fanfare
/// [`pda_refused`] held for good: the PDA never paused the game again.
/// Told by the caller's module, not by `__m2_in_hud_call`: `Commence` only
/// queues the fanfare, which starts after the call has returned when another
/// is up or `MrxState` has the queue paused (`_tFanfareQueue`,
/// `vz_7f4bf50e`, lines 1312 to 1374 and 1561 to 1567; recovered data).
/// `MrxState`'s and `MrxBriefing`'s own calls count as they would.
const HUD_CALLS: &str = r#"
__m2_hud_calls = {}
__m2_hud_call_count = 0
-- The latest calls kept: room for the PDA map's missions and blips, which
-- the contracts and HQs add all at once as the world starts.
__m2_hud_calls_kept = 512
-- Calls with a callback, by number, for the HUD to call back.
__m2_hud_callbacks = {}
-- Keeps call `c` by its number (`c.seq`), and lets go of the one
-- `__m2_hud_calls_kept` older. By number, not as a list: once let go of
-- ([`let_go_hud_calls`]), the list's `table.insert` went on from where it
-- had been (calls at 19, 20... with nothing at 1, which reads as none),
-- and no later call reached the HUD.
function __m2_keep_hud_call(c)
    rawset(__m2_hud_calls, c.seq, c)
    local old = c.seq - (__m2_hud_calls_kept or 512)
    if old > 0 then rawset(__m2_hud_calls, old, nil) end
end
local function copy(v, depth)
    if type(v) ~= "table" then
        -- Guids (userdata) go across; the HUD's state knows them.
        if type(v) == "function" then return nil end
        return v
    end
    if depth > 3 then return nil end
    local out = {}
    for k, x in pairs(v) do out[k] = copy(x, depth + 1) end
    return out
end
local methods = {
    Fanfare = { "Create", "AddItem", "Commence" },
    SupportFanfare = { "Create", "AddItem", "Commence" },
    ContactFanfare = { "Commence" },
    CardFanfare = { "Commence" },
    JobFanfare = { "Complete", "Failed" },
    EventFanfare = { "Commence" },
    TextFanfare = { "Commence" },
    Announcement = { "Show" },
    MapLabel = { "Show" },
    MessageBox = { "AddMessage", "ModifyPendingMessage", "RemovePendingMessage", "Clear" },
    SubtitleBuffer = { "AddMessage", "RemovePendingMessage", "Clear" },
    ObjectiveTray = { "SetSlotToText", "SetSlotToImage", "SetSlotToWidget", "ClearSlot" },
    ResourceCounter = { "SetCash", "SetFuel", "SetSuppressed", "Show", "Hide" },
    FactionDisplay = { "Show", "SetValue", "SetInsideFactionZone", "ConfigureThresholds",
        "AddMeter", "StartTimer", "StartPursuit", "HideMeter", "RemoveMeter",
        "RemoveAllMeters" },
    Tutorial = { "SetText", "ShowTutorialForObject", "ShowTutorialOnscreen" },
    -- The shop (`MrxShop.Open`, a contact's "Shop"): the HUD's
    -- `MrxGuiSupportShop` puts up the `store` movie with the items.
    Shop = { "Create", "AddItem", "AddItemFull", "SetCallback", "SetCloseCallback",
        "Commence", "Close" },
    -- The engine's `Pda` library goes to the HUD's `PdaInterface` the
    -- same way: its database is the PDA's Info pages (the factions'
    -- attitudes, the log, the people, the score).
    ["Pda.Database"] = { "SetFactionAttitude", "AddLogEntry", "AddHelpEntry",
        "AddDossierEntry", "AddStatisticCategory", "AddStatisticEntry" },
    -- The PDA map: the contracts' and jobs' missions and their blips
    -- (`Pda.Map:AddMission`, `:AddBlip`..., which the HUD keeps in the
    -- PDA widget's `tMissions` and `tMapBlips` and hands its map movie
    -- as it opens, `MrxGuiPda`), and OilCon020's beacon tutorial. Not the
    -- track callback ([`m2_game::mission`] keeps that), nor
    -- `GetSelectedMission`, which answers.
    ["Pda.Map"] = { "AddBlip", "RemoveBlip", "AddMission", "RemoveMission",
        "UpdateMission", "SetSelectedMission", "AddLineRegion", "RemoveLineRegion",
        "SetMissionTrackable", "SetMissionChangeAllowed", "SetFakePlayerLocation",
        "SetBeaconTutorialMode" },
}
for group, names in pairs(methods) do
    local g
    if group:sub(1, 4) == "Pda." then
        g = Pda and Pda[group:sub(5)]
    else
        g = Hud and Hud[group]
    end
    if type(g) == "table" then
        for _, name in ipairs(names) do
            local f = g[name]
            g[name] = function(self, t, ...)
                __m2_hud_call_count = __m2_hud_call_count + 1
                local callback = type(t) == "table" and type(t.fCallback) == "function"
                if callback then
                    __m2_hud_callbacks[__m2_hud_call_count] = t
                    __m2_hud_groups = __m2_hud_groups or {}
                    __m2_hud_groups[__m2_hud_call_count] = group
                    -- The contract's fanfare, which the flow waits on.
                    if group == "Fanfare" then __m2_fanfare = __m2_hud_call_count end
                end
                local data = copy(t, 0)
                -- A PDA map blip on an object goes where the object is:
                -- the HUD's own state knows no objects' places, where the
                -- engine's map reads them (`Object.GetPosition(uGuid)`,
                -- `MrxGuiPda`'s blip list).
                if group == "Pda.Map" and name == "AddBlip" and type(data) == "table"
                    and data.uGuid ~= nil and type(Object) == "table"
                    and type(Object.GetPosition) == "function" then
                    local x, _, z = Object.GetPosition(data.uGuid)
                    if type(x) == "number" and type(z) == "number" then
                        data.nX, data.nY = x, z
                    end
                end
                __m2_keep_hud_call({ seq = __m2_hud_call_count,
                    group = group, method = name, data = data,
                    callback = callback })
                local r
                if type(f) == "function" then
                    -- The HUD runs this call's widget code itself, and that
                    -- puts its HUD to sleep and wakes it: see `HUD_CALLS`.
                    local outer = __m2_in_hud_call
                    __m2_in_hud_call = true
                    local ok, out = pcall(f, self, t, ...)
                    __m2_in_hud_call = outer
                    if not ok then error(out, 0) end
                    r = out
                end
                -- A message added here gets the call's number as its id,
                -- for the HUD to tell its own message by: what the
                -- scripts keep to take it down again (`MrxSubtitle`'s
                -- `_tMsgIds`, passed back as `tMessageIds`). What the
                -- engine's own `Hud` answers here (a stub) means nothing
                -- to the HUD.
                if name == "AddMessage" then
                    r = { __m2_seq = __m2_hud_call_count }
                end
                return r
            end
        end
    end
end
if type(Pda) == "table" and type(Pda.SetSuppressed) == "function" then
    local suppress = Pda.SetSuppressed
    Pda.SetSuppressed = function(...)
        -- The caller's environment is its module: 3 is past `pcall` and
        -- this function.
        local ok, caller = pcall(getfenv, 3)
        if ok and type(caller) == "table"
            and type(rawget(caller, "CommenceFanfare")) == "function" then
            return
        end
        return suppress(...)
    end
end
"#;

/// The scripts' dialog boxes (`MrxGuiDialogBox.DisplayDialogBox(owner,
/// title, options, default, callback, callback args, ...)`, which
/// `MrxGui.DisplayDialogBox` names too): a box the game's HUD builds from
/// its widgets and works with the pad, so here each is a [`HUD_CALLS`]
/// call of its own group, `DialogBox` `Display` (title, option texts,
/// default and the plain arguments after), with a callback; the HUD's
/// answer is the option picked, and the callback runs as the box's own
/// `_CloseAndCallCallback` runs it, `callback(unpack(args), picked)`
/// ([`MissionLink::hud_callback`]). What the scripts get back stands for
/// the box: its `Close` (`MrxGuiDialogBox.Close`) is a `DialogBox`
/// `Close` call naming it. Run every tick: the scripts import the module
/// afresh as they go, over what was wrapped.
///
/// From the scripts (no executable read): the HQ's briefings put up their
/// menus this way (`MrxBriefing`'s `[Briefing.Bribe]`, `[Generic.Exit]`
/// list after `LTILibName.ChangeShellState(true)`), and the contract's
/// description with its Accept and Decline
/// (`MrxGuiDialogBox.DisplayScrollingDialogBox`, method `Scroll`), and a
/// recruit's wager its digit box (`MrxGui.DisplayNumericBox`, method
/// `Numeric`, with an accept and a cancel callback).
const DIALOG_BOXES: &str = r##"
__m2_dialog_wrapped = __m2_dialog_wrapped or setmetatable({}, { __mode = "k" })
local function plain(v)
    local t = type(v)
    if t == "string" or t == "number" or t == "boolean" then return v end
    return nil
end
local function texts(options)
    local out = {}
    if type(options) == "table" then
        for i, o in ipairs(options) do out[i] = plain(o) or "" end
    end
    return out
end
-- A box the HUD puts up for the call `seq`: what the scripts get back.
local function open(method, data, callback, args)
    __m2_hud_call_count = __m2_hud_call_count + 1
    local seq = __m2_hud_call_count
    __m2_hud_callbacks[seq] = { fCallback = callback, tCallbackData = args, dialog = true,
        method = method, data = data }
    __m2_keep_hud_call({ seq = seq, group = "DialogBox", method = method,
        data = data, callback = type(callback) == "function" })
    local box = { CustomData = {}, __m2_dialog = seq }
    box.Close = function()
        if __m2_hud_callbacks[seq] then __m2_hud_callbacks[seq] = nil end
        __m2_hud_call_count = __m2_hud_call_count + 1
        __m2_keep_hud_call({ seq = __m2_hud_call_count, group = "DialogBox",
            method = "Close", data = { nBox = seq }, callback = false })
    end
    -- Whatever else the scripts ask of a box does nothing here.
    return setmetatable(box, { __index = function() return function() end end })
end
local function rest(...)
    local out, n = {}, select("#", ...)
    for i = 1, n do out[i] = plain((select(i, ...))) end
    return out
end
-- DisplayDialogBox(owner, title, options, default, callback, args, ...).
local function display(owner, title, options, default, callback, args, ...)
    return open("Display", { sTitle = plain(title) or "", tOptions = texts(options),
        nDefault = plain(default), tRest = rest(...) }, callback, args)
end
-- DisplayScrollingDialogBox(owner, text, callback, args, wager, ...): the
-- contract's description with its Accept and Decline (a cancel picks 2),
-- and a third button, Change wager, only when `wager` is true
-- (`MrxBriefing` passes true for a contract with wager data,
-- `MrxRewardData.GetWagerData`; the recommendations box passes false).
local function scrolling(owner, text, callback, args, wager, ...)
    return open("Scroll", { sText = plain(text) or "", bWager = wager == true,
        tRest = rest(...) }, callback, args)
end
-- DisplayNumericBox(owner, title, text, prefix, suffix, start, min, max,
-- _, _, _, accept, accept args, cancel, cancel args, ...): the HQ's wager
-- (`[Briefing.ChangeWagerQuery]`). The HUD answers the value accepted, or
-- -1 - the value for a cancel; each callback gets its args and the value.
local function numeric(owner, ...)
    local a, n = { ... }, select("#", ...)
    local accept, aargs, cancel, cargs = a[11], a[12], a[13], a[14]
    local p = {}
    for i = 1, 10 do p[i] = plain(a[i]) end
    local tail = {}
    for i = 15, n do tail[i - 14] = plain(a[i]) end
    local function answer(v)
        local f, args = accept, aargs
        if v < 0 then f, args, v = cancel, cargs, -1 - v end
        local call = {}
        if type(args) == "table" then
            for i = 1, table.getn(args) do call[i] = args[i] end
        end
        table.insert(call, v)
        if type(f) == "function" then f(unpack(call)) end
    end
    return open("Numeric", { tArgs = p, nArgs = 10, tRest = tail, nRest = n - 14 }, answer, {})
end
__m2_dialog_wrapped[display] = true
__m2_dialog_wrapped[scrolling] = true
__m2_dialog_wrapped[numeric] = true
local function close(box)
    if type(box) == "table" and type(box.Close) == "function" and box.__m2_dialog then
        box.Close(box)
    end
end
__m2_dialog_wrapped[close] = true
-- The transit map: `MrxTransit.OpenInterface` asks the PDA, a widget of the
-- HUD's, to `OpenTransitInterface(zones, callback, data)`. On the 360 the
-- PDA's map shows the zones to pick from. INVENTED: here they are a list,
-- in the dialog box the HUD already draws and hears the pad and keys for
-- (`Display`), each option a zone by name and the last one leaving
-- (docs/fidelity/gaps/transit-map.md). The callback runs as the PDA's
-- `_InvokeCallback` runs it: callback(zone, picked, unpack(data)), with
-- (0, false) for leaving.
-- As many zones as a box shows at once (invented); past them, `More`.
local TRANSIT_PAGE = 7
local function transit(pda, zones, callback, data)
    -- One map at a time, as the PDA's own `bActive` has it: OilCon002's
    -- seat event asks again each time it fires.
    if __m2_transit_box and __m2_hud_callbacks[__m2_transit_box] then return end
    local list = {}
    if type(zones) == "table" then
        for k, z in pairs(zones) do
            if type(z) == "table" and type(k) == "number" then
                table.insert(list, { nZone = k, nSort = tonumber(plain(z.nSortOrder)) or 0,
                    sName = plain(z.sName) or ("Landing zone " .. tostring(k)) })
            end
        end
    end
    table.sort(list, function(a, b)
        if a.nSort ~= b.nSort then return a.nSort < b.nSort end
        return a.nZone < b.nZone
    end)
    local function tell(zone)
        local call, n = { zone, zone ~= 0 }, 2
        if type(data) == "table" then
            for i = 1, table.maxn(data) do call[i + 2] = data[i] end
            n = n + table.maxn(data)
        end
        if type(callback) == "function" then callback(unpack(call, 1, n)) end
    end
    local function show(first)
        local options, picks, more = {}, {}, nil
        for i = first, math.min(first + TRANSIT_PAGE - 1, #list) do
            table.insert(options, tostring(list[i].sName))
            table.insert(picks, list[i].nZone)
        end
        if first + TRANSIT_PAGE <= #list then
            table.insert(options, "More...")
            more = #options
        end
        table.insert(options, "[Generic.Exit]")
        -- The sixth value after the arguments is the option B picks
        -- (inferred from a play log: the root menu's box had 3 of 3
        -- there, and B answered 3).
        local box = open("Display", { sTitle = "Choose a landing zone", tOptions = options,
            nDefault = 1, tRest = { 48, 36, "left", "bottom", false, #options },
            bTransit = true },
            function(picked)
                if more and picked == more then return show(first + TRANSIT_PAGE) end
                tell(picks[picked] or 0)
            end, {})
        __m2_transit_box = box.__m2_dialog
        __m2_hud_callbacks[__m2_transit_box].transit = { tZones = picks, nMore = more }
    end
    show(1)
end
-- The PDA as the scripts find it (`MrxGui.GetWidgetByNameAndOwner("PDA",
-- player)`): the HUD's, in its own Lua state (on the 360 one state holds
-- both, and the scripts call the PDA widget itself: `MrxGuiManager`'s
-- `PdaLoaded` makes it). So a stand-in that opens the transit map, and
-- passes any other call on to the HUD's PDA as it was made (group
-- `PdaWidget`): the munitions laptop's and crates' `UpdateSupport`.
-- A call's arguments as they go across: plain values and guids.
local function plain(v, depth)
    if type(v) == "function" then return nil end
    if type(v) ~= "table" then return v end
    if depth > 3 then return nil end
    local out = {}
    for k, x in pairs(v) do out[k] = plain(x, depth + 1) end
    return out
end
local pda = setmetatable({ OpenTransitInterface = transit }, {
    __index = function(_, method)
        return function(_, ...)
            __m2_hud_call_count = __m2_hud_call_count + 1
            local args = { n = select("#", ...) }
            for i = 1, args.n do args[i] = plain((select(i, ...)), 0) end
            __m2_keep_hud_call({ seq = __m2_hud_call_count, group = "PdaWidget",
                method = method, data = args })
        end
    end,
})
-- The scripts' own PDA, once `MrxGuiManager.CreateGui` has made one in
-- their state: its `UpdateSupport` (the munitions laptop's and crates'
-- support page) is passed on to the HUD's PDA as the stand-in's calls are,
-- then runs as it would (q736i: the laptop's `PickupMunitions` ran, its
-- call went to the scripts' own PDA, and the HUD never heard it).
-- Its `OpenTransitInterface` is the stand-in's, instead of its own: that
-- opened the map in this state, which nobody draws or hands the pad, hid
-- the HUD and set the game state `PDA` for good (play of 2026-12-24).
local __m2_pda_passed = setmetatable({}, { __mode = "k" })
local function pass_on(w)
    if type(w) ~= "table" or __m2_pda_passed[w] then return w end
    __m2_pda_passed[w] = true
    local own = w.UpdateSupport
    if type(own) == "function" then
        w.UpdateSupport = function(self, ...)
            pda.UpdateSupport(self, ...)
            return own(self, ...)
        end
    end
    w.OpenTransitInterface = transit
    return w
end
local function lookup(original)
    local f = function(name, ...)
        local w = original(name, ...)
        if w == nil and name == "PDA" then return pda end
        if name == "PDA" then return pass_on(w) end
        return w
    end
    __m2_dialog_wrapped[f] = true
    return f
end
local function wrap(m, name, f)
    local d = rawget(m, name)
    if d ~= nil and not __m2_dialog_wrapped[d] then rawset(m, name, f) end
end
-- ToggleHud(player, on, reason): the HQ hides the HUD on entering
-- (`MrxHq.GlobalEnter`, through `MrxGuiBootstrap.ToggleHud`, reason
-- "briefing", which keeps the message box and subtitles) and shows it on
-- leaving. A `GuiManager` `ToggleHud` call for the HUD, which runs its own
-- `MrxGuiManager.ToggleHud`; the original then runs as it would.
-- Not from inside a HUD call (see `HUD_CALLS`): the HUD's own copy of the
-- widget (the fanfare's `CommenceFanfare`, the shop) hides its HUD and
-- shows it again as it closes, where this state's copy never closes.
local function toggling(m, name)
    local d = rawget(m, name)
    if type(d) ~= "function" or __m2_dialog_wrapped[d] then return end
    local f = function(player, on, reason, ...)
        if __m2_in_hud_call then return end
        -- The bootstrap's calls the manager's: one call for the HUD.
        if __m2_toggling then return d(player, on, reason, ...) end
        __m2_hud_call_count = __m2_hud_call_count + 1
        __m2_keep_hud_call({ seq = __m2_hud_call_count, group = "GuiManager",
            method = "ToggleHud", data = { bOn = on and true or false, sReason = plain(reason) },
            callback = false })
        __m2_toggling = true
        local ok, r = pcall(d, player, on, reason, ...)
        __m2_toggling = false
        if not ok then error(r, 0) end
        return r
    end
    __m2_dialog_wrapped[f] = true
    rawset(m, name, f)
end
function __m2_wrap_dialogs()
    for _, name in ipairs({ "MrxGuiBootstrap", "MrxGuiManager" }) do
        local m = rawget(_G, name)
        if type(m) == "table" then toggling(m, "ToggleHud") end
    end
    local m = rawget(_G, "MrxGuiDialogBox")
    if type(m) == "table" then
        wrap(m, "DisplayDialogBox", display)
        wrap(m, "DisplayScrollingDialogBox", scrolling)
        wrap(m, "Close", close)
    end
    local g = rawget(_G, "MrxGui")
    if type(g) == "table" then
        wrap(g, "DisplayDialogBox", display)
        wrap(g, "CloseDialogBox", close)
        wrap(g, "DisplayNumericBox", numeric)
        local o = rawget(g, "GetWidgetByNameAndOwner")
        if type(o) == "function" and not __m2_dialog_wrapped[o] then
            rawset(g, "GetWidgetByNameAndOwner", lookup(o))
        end
    end
    local nb = rawget(_G, "MrxGuiNumericBox")
    if type(nb) == "table" then
        wrap(nb, "DisplayNumericBox", numeric)
        wrap(nb, "Close", close)
    end
end
__m2_wrap_dialogs()
"##;

/// The factions whose attitude to the PMC the scripts have at
/// `Hostile` (`MrxFactionManager.GetAttitudeLabel(faction, "Pmc")`:
/// relations below -33 of -100..100, from the scripts' `_tAttitudes`),
/// by the manager's abbreviations; `None` before the manager runs.
fn hostile_factions(m: &Mission) -> Option<HashSet<&'static str>> {
    let hostile = factions_at(m, "hostile")?
        .into_iter()
        .chain(["Vza"])
        .collect();
    // The Venezuelans always fight her (the faction manager leaves them
    // out of reporting: "VZ, civilian, or reporting is disabled").
    Some(hostile)
}

/// How the factions regard each other (`MrxFactionManager.GetRelation`),
/// by the manager's abbreviations; `None` before the manager runs.
fn faction_relations(m: &Mission) -> Option<HashMap<(&'static str, &'static str), f32>> {
    const ARMIES: [&str; 6] = ["All", "Chi", "Gur", "Oil", "Pir", "Vza"];
    let got: Option<mlua::Table> = m
        .lua()
        .load(
            "local m = rawget(_G, 'MrxFactionManager') \
             if type(m) ~= 'table' or type(m.GetRelation) ~= 'function' then return nil end \
             local out = {} \
             for _, a in ipairs({ 'All', 'Chi', 'Gur', 'Oil', 'Pir', 'Vza' }) do \
                 for _, b in ipairs({ 'All', 'Chi', 'Gur', 'Oil', 'Pir', 'Vza', 'Pmc' }) do \
                     local ok, r = pcall(m.GetRelation, a, b) \
                     if ok and type(r) == 'number' then out[a .. b] = r end \
                 end \
             end \
             return out",
        )
        .eval()
        .ok()
        .flatten();
    let got = got?;
    let mut relations = HashMap::new();
    for a in ARMIES {
        // And how each regards her PMC, for their attitudes to her
        // ([`crate::npc::People::add_infraction`]).
        for b in ARMIES.into_iter().chain([crate::npc::PMC]) {
            if a != b
                && let Ok(Some(r)) = got.get::<Option<f32>>(format!("{a}{b}"))
            {
                relations.insert((a, b), r);
            }
        }
    }
    Some(relations)
}

/// The relations the scripts set for one person, as the people keep them;
/// a side that is neither an army nor one object is left out.
fn own_relations(
    w: &m2_game::api::ScriptWorld,
) -> HashMap<(crate::npc::Regards, crate::npc::Regards), f32> {
    use crate::npc::Regards;
    use m2_game::api::RelationSide;
    let side = |s: &RelationSide| match s {
        RelationSide::One(g) => Some(Regards::One(*g)),
        RelationSide::Template(t) => crate::npc::faction_by_label(t).map(Regards::Army),
    };
    w.own_relations
        .iter()
        .filter_map(|((a, b), r)| Some(((side(a)?, side(b)?), *r)))
        .collect()
}

/// The factions whose attitude to the PMC the scripts have at `label`
/// (`hostile`, `friendly`: `MrxFactionManager.GetAttitudeLabel(faction,
/// "Pmc")`), by the manager's abbreviations; `None` before the manager
/// runs.
fn factions_at(m: &Mission, label: &str) -> Option<HashSet<&'static str>> {
    let labels: Option<mlua::Table> = m
        .lua()
        .load(
            "local m = rawget(_G, 'MrxFactionManager') \
             if type(m) ~= 'table' or type(m.GetAttitudeLabel) ~= 'function' then return nil end \
             local out = {} \
             for _, f in ipairs({ 'All', 'Chi', 'Gur', 'Oil', 'Pir', 'Vza' }) do \
                 local ok, a = pcall(m.GetAttitudeLabel, f, 'Pmc') \
                 if ok then out[f] = type(a) == 'table' and a.sLabel or a end \
             end \
             return out",
        )
        .eval()
        .ok()
        .flatten();
    let labels = labels?;
    Some(
        ["All", "Chi", "Gur", "Oil", "Pir", "Vza"]
            .into_iter()
            .filter(|f| {
                labels
                    .get::<Option<String>>(*f)
                    .ok()
                    .flatten()
                    .is_some_and(|l| l.eq_ignore_ascii_case(label))
            })
            .collect(),
    )
}

/// How near her a friendly soldier hears her horn, metres (invented).
const ALLIES_HEAR: f32 = 20.0;

/// She honked: soldiers of the factions friendly to her (their attitude
/// to the PMC `Friendly`, `MrxFactionManager.GetAttitudeLabel`) within
/// [`ALLIES_HEAR`] jump into her vehicle's free gunner seats, nearest
/// first, and ride with her (out of play, as followers do: getting out
/// with her, [`ride_along`]). From the game's text ("Making a faction
/// happy has benefits: Their faction units will jump in your vehicle if
/// you honk your horn"; `Tutorial.VehicleHorn.Attract`: "Press [cancel]
/// to call allies into your vehicle"); that they take the seats with a
/// gun ([`crate::combat::armed_seats`] but the driver's) is inferred, the
/// reach invented. Riding, they man the guns ([`crate::combat`]'s gunners).
fn call_allies(game: &mut Game, mission: &mut Mission, riding: Option<u32>) {
    let Some(p) = game.scene.player.as_ref() else {
        return;
    };
    let her = p.character.position;
    let Some(v) = p.driving.and_then(|i| game.scene.vehicles.get(i)) else {
        return;
    };
    let free =
        (crate::combat::armed_seats(v).len() - 1).saturating_sub(game.scene.people.gunners());
    if free == 0 {
        return;
    }
    let friends = factions_at(mission, "friendly").unwrap_or_default();
    if friends.is_empty() {
        return;
    }
    let mut near: Vec<(f32, u32)> = game
        .scene
        .people
        .npcs
        .iter()
        .filter(|n| n.alive && !n.soldier && n.faction.is_some_and(|f| friends.contains(f)))
        .filter_map(|n| {
            let d = n.character.position.distance(her);
            (d <= ALLIES_HEAR).then_some((d, n.spawn?))
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let Some(world) = &mut game.scene.world else {
        return;
    };
    for (_, g) in near.into_iter().take(free) {
        if game.scene.people.board(&mut world.physics, g, true, her) {
            if let Some(v) = riding {
                mission.seat_in(g, v);
            }
            game.scene.people.man_guns(g);
            eprintln!("people: {g:08x} hears her horn and jumps in her vehicle");
        }
    }
}

/// The faction of the vehicle she rides, by the faction manager's
/// abbreviation (`MrxFactionManager.GetFactionAbbrev` of
/// `MrxUtil.GetFaction(Vehicle.GetFromRider(her))`, as
/// `GetPerceivedFaction` takes a disguised rider's): `None` on foot, in a
/// civilian's or a PMC vehicle, or before the scripts run.
fn vehicle_faction(m: &Mission) -> Option<&'static str> {
    let abbrev: Option<String> = m
        .lua()
        .load(
            "local u, f = rawget(_G, 'MrxUtil'), rawget(_G, 'MrxFactionManager') \
             if type(u) ~= 'table' or type(f) ~= 'table' then return nil end \
             local p = Player.GetLocalCharacter() \
             local v = p and Vehicle.GetFromRider(p) \
             if v == nil then return nil end \
             local ok, faction = pcall(u.GetFaction, v) \
             if not ok or faction == nil then return nil end \
             local ok2, a = pcall(f.GetFactionAbbrev, faction) \
             if ok2 and type(a) == 'string' then return a end \
             return nil",
        )
        .eval()
        .ok()
        .flatten();
    let abbrev = abbrev?;
    ["All", "Chi", "Gur", "Oil", "Pir", "Vza"]
        .into_iter()
        .find(|f| f.eq_ignore_ascii_case(&abbrev))
}

/// The faction of the scripts' object `guid` by the faction manager's
/// abbreviation (`MrxFactionManager.GetFactionAbbrev` of
/// `MrxUtil.GetFaction`): `None` for a civilian's or the PMC's, or before
/// the scripts run.
fn object_faction(m: &Mission, guid: u32) -> Option<&'static str> {
    let abbrev: Option<String> = m
        .lua()
        .load(format!(
            "local u, f = rawget(_G, 'MrxUtil'), rawget(_G, 'MrxFactionManager') \
             if type(u) ~= 'table' or type(f) ~= 'table' then return nil end \
             local ok, faction = pcall(u.GetFaction, Sys.StringToGuid('{guid:#x}')) \
             if not ok or faction == nil then return nil end \
             local ok2, a = pcall(f.GetFactionAbbrev, faction) \
             if ok2 and type(a) == 'string' then return a end \
             return nil"
        ))
        .eval()
        .ok()
        .flatten();
    let abbrev = abbrev?;
    ["All", "Chi", "Gur", "Oil", "Pir", "Vza"]
        .into_iter()
        .find(|f| f.eq_ignore_ascii_case(&abbrev))
}

/// How far a rider event is perceived from, metres. Inferred: the 360
/// makes the stimulus with no radius of its own (0x822F2EC8) and posts
/// the rider message 0xAC892801 with 50 alongside it; that 50 is taken
/// as the reach.
pub const RIDER_HEARD: f32 = 50.0;

/// One of her deeds against a faction's thing, for its people to tally.
struct ObjectDeed {
    guid: u32,
    template: String,
    event: u32,
    amount: f32,
    ridden: Option<bool>,
    at: Vec3,
    heard: f32,
}

/// Her deeds against the factions' vehicles this tick, for their people
/// ([`crate::npc::People::witness`]): from the 360 code (0x822DF388,
/// `docs/fidelity/reporters.md`),
///
/// - a vehicle she last hurt wrecked: event 1 (its death on the death
///   queue), heard from [`m2_engine::stimulus::OBJECT_EVENT_HEARD`];
/// - her car meeting one: event 0 at the contact's
///   [`m2_engine::infractions::crash_amount`], heard as the contact is
///   ([`m2_engine::stimulus::crash_radii`]);
/// - her taking one to drive: event 2 (the rider event), heard from
///   [`RIDER_HEARD`].
///
/// A vehicle with a `FactionValue` counts by it; one without counts as
/// ridden while its template seats a crew (inferred: the 360 asks whether
/// its percept carries a rider now).
fn vehicle_deeds(game: &mut Game) -> Vec<ObjectDeed> {
    use m2_engine::{infractions as inf, stimulus as st};
    let mut out = Vec::new();
    let Some(world) = game.scene.world.as_ref() else {
        game.combat.meetings.clear();
        return out;
    };
    let physics = &world.physics;
    let at_of = |v: &crate::scene::ParkedVehicle| {
        v.id.and_then(|id| physics.vehicle_transform(id))
            .map_or(Vec3::ZERO, |m| m.transform_point3(Vec3::ZERO))
    };
    let ridden = |v: &crate::scene::ParkedVehicle| Some(!v.crew.is_empty());
    for v in &game.scene.vehicles {
        if let (true, Some(id), Some(g)) = (v.wrecked, v.id, v.guid)
            && game.combat.hurt_by_her.remove(&id)
        {
            out.push(ObjectDeed {
                guid: g,
                template: v.spec.label.clone(),
                event: inf::DESTROY,
                amount: 1.0,
                ridden: ridden(v),
                at: at_of(v),
                heard: st::OBJECT_EVENT_HEARD,
            });
        }
    }
    let driven = game.scene.player.as_ref().and_then(|p| p.driving);
    for (struck, other, size, at) in std::mem::take(&mut game.combat.meetings) {
        let Some(v) = game.scene.vehicles.get(struck) else {
            continue;
        };
        if driven != Some(other) || driven == Some(struck) || v.wrecked {
            continue;
        }
        let Some(g) = v.guid else { continue };
        let (lo, hi) = v.spec.bounds;
        out.push(ObjectDeed {
            guid: g,
            template: v.spec.label.clone(),
            event: inf::DAMAGE,
            amount: inf::crash_amount(size),
            ridden: ridden(v),
            at,
            heard: st::crash_radii(size, (hi - lo).length()).0,
        });
    }
    if driven != game.deed_seat
        && let Some(i) = driven
        && let Some(v) = game.scene.vehicles.get(i)
        && let Some(g) = v.guid
    {
        out.push(ObjectDeed {
            guid: g,
            template: v.spec.label.clone(),
            event: inf::HIJACK,
            amount: 1.0,
            ridden: Some(true),
            at: at_of(v),
            heard: RIDER_HEARD,
        });
    }
    game.deed_seat = driven;
    out
}

/// Hands deeds against the factions' things to their people: each
/// thing's faction as the scripts have it, its `FactionValue` from its
/// template ([`m2_engine::infractions::Victim`]).
fn tell_object_deeds(game: &mut Game, mission: &Mission, deeds: Vec<ObjectDeed>) {
    use m2_engine::infractions::Victim;
    for d in deeds {
        let Some(faction) = object_faction(mission, d.guid) else {
            continue;
        };
        let value = game.scene.world.as_ref().and_then(|w| {
            w.index
                .template_db
                .faction_values
                .get(&d.template.to_ascii_lowercase())
                .copied()
        });
        let target = match (value, d.ridden) {
            (Some(v), _) => Victim::Valued(v),
            (None, Some(ridden)) => Victim::Unvalued { ridden },
            // A thing that is no vehicle without a value counts whole
            // (inferred: 0x822F0DE0's percept kinds 4 and 0xC are taken
            // as vehicles').
            (None, None) => Victim::Valued(1.0),
        };
        eprintln!(
            "witness: her deed {} against {faction}'s {} ({:#x})",
            d.event, d.template, d.guid
        );
        game.scene.people.object_deed(crate::npc::Infraction {
            faction,
            event: d.event,
            amount: d.amount,
            target,
            at: d.at,
            heard: d.heard,
            victim: None,
            witnesses: 0,
        });
    }
}

/// The transit map as the scripts have it up: a dialog box of the HUD's
/// ([`DIALOG_BOXES`]' `transit`), answered by option as any other.
pub struct TransitOpen {
    /// Its call's number, for [`MissionLink::hud_choice`].
    pub seq: u64,
    /// Where the zones it lists have their landing places
    /// (`MrxTransit._tLandingZones`' `uLocation1`), in its options' order:
    /// the first is option 1.
    pub zones: Vec<Vec3>,
    /// The option that shows the next zones, if there are more.
    pub more: Option<i64>,
}

impl TransitOpen {
    /// The option autoplay picks: the zone one of the scripts' markers
    /// stands at (where the contract sends her), else the next zones, else
    /// the first here (invented: how she chooses). Out of the helicopter
    /// by now (its transit done), she leaves the map: 0.
    pub fn autoplay_pick(&self, marked: &[Vec3], aboard: bool) -> i64 {
        if !aboard {
            return 0;
        }
        let near = |at: Vec3| {
            marked
                .iter()
                .map(|m| m.distance(at))
                .fold(f32::MAX, f32::min)
        };
        (1i64..)
            .zip(&self.zones)
            .map(|(option, &at)| (option, near(at)))
            .filter(|z| z.1 < 50.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|z| z.0)
            .or(self.more)
            .unwrap_or(i64::from(!self.zones.is_empty()))
    }
}

/// The transit map's dialog box waiting for a pick, if one is up.
fn transit_box(lua: &mlua::Lua) -> Option<u64> {
    lua.load(
        "if __m2_transit_box and __m2_hud_callbacks[__m2_transit_box] then \
           return __m2_transit_box end",
    )
    .eval::<Option<u64>>()
    .ok()
    .flatten()
}

/// Runs the callback of dialog box `seq` ([`DIALOG_BOXES`]) for option
/// `picked`: `callback(unpack(args), picked)`, as the game's box's own
/// `_CloseAndCallCallback` calls it.
fn choice_code(seq: u64, picked: i64) -> String {
    format!(
        "local t = __m2_hud_callbacks[{seq}]\n\
         __m2_hud_callbacks[{seq}] = nil\n\
         if t and type(t.fCallback) == 'function' then\n\
             local a = {{}}\n\
             if type(t.tCallbackData) == 'table' then\n\
                 for i = 1, table.getn(t.tCallbackData) do a[i] = t.tCallbackData[i] end\n\
             end\n\
             table.insert(a, {picked})\n\
             t.fCallback(unpack(a))\n\
         end"
    )
}

/// People this near a marker's target are listed with it, metres; story
/// characters' spawns this near the player.
const MARK_NEAR: f32 = 6.0;
const STORY_REACH: f32 = 450.0;
/// The player's verify photo clips, by hero ([`Command::DoAction`]), and
/// how long an action without a clip lasts (invented).
const VERIFY_CLIPS: [u32; 3] = [0x5ae2_cef2, 0x0053_81c4, 0xb448_382e];
const ACTION_SECONDS: f32 = 2.0;

/// A marker the scripts put up, over one of their objects.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub target: u32,
    /// What to do there: `"destroy"`, `"deliverable"` (get there),
    /// `"action"`; or `"objective"`, `"radar"` for an objective's target
    /// on the map or radar without a marker.
    pub kind: String,
    /// The object's name (`vza_beachguard_1`, `loc_vza_beach`).
    pub name: String,
    pub at: Vec3,
    /// The object is alive (not yet destroyed).
    pub alive: bool,
    /// The mission it is for, when the scripts say: the marker's
    /// (`"GurCon053"`), else that of an objective on the PDA about the
    /// same object.
    pub mission: Option<MarkFor>,
    /// Its marker is drawn in the secondary objectives' colour
    /// (`MrxUtil.GetSecondaryObjectiveRgb`: the jobs' and bounties'),
    /// not the primary ones' (a contract's).
    pub secondary: bool,
}

/// The mission a [`Mark`] is for, as the scripts name it.
#[derive(Clone, Debug, PartialEq)]
pub enum MarkFor {
    /// A marker's mission id (`"GurCon053"`).
    Id(String),
    /// A PDA objective's index in the mission data.
    Index(i64),
}

enum State {
    Loading(Receiver<Result<GameData, String>>),
    Running(Box<Mission>),
    Failed(String),
}

/// The mission scripts and what they want shown.
pub struct MissionLink {
    state: State,
    /// `--check-node-damage <s>`: seconds of play left before the nearest
    /// vehicle with node health has a node sent damage by the scripts'
    /// `ObjectState.SendDamage` ([`check_node_damage`]).
    pub check_node_damage: Option<f32>,
    /// `--check-building-damage <s>`: seconds of play left before the
    /// nearest object (not a vehicle) with node health has its nodes sent
    /// damage ([`check_building_damage`]).
    pub check_building_damage: Option<f32>,
    /// `--part-destroy-check` ([`PartDestroyCheck`]).
    pub part_destroy_check: Option<PartDestroyCheck>,
    /// `--sat-blip-check` ([`SatBlipCheck`]).
    pub sat_blip_check: Option<SatBlipCheck>,
    /// `--spawn-height-check` ([`SpawnHeightCheck`]).
    pub spawn_height_check: Option<SpawnHeightCheck>,
    /// `--fling-check` ([`FlingCheck`]).
    pub fling_check: Option<FlingCheck>,
    /// `--credits-check` ([`CreditsCheck`]).
    pub credits_check: Option<CreditsCheck>,
    /// The face rigs and sets read, and the sets the scripts mounted
    /// ([`m2_engine::lip_sync`]).
    faces: m2_engine::lip_sync::Library,
    /// The nodes of the models of props with hardpoints the scripts use,
    /// and of those the scripts' camera is put on, by model: name hash and
    /// transform in the model ([`prop_hardpoints`]).
    prop_nodes: HashMap<u32, Vec<(u32, m2_math::glam::Mat4)>>,
    /// The contract's unmarked action targets last logged
    /// ([`contract_marks`](Self::contract_marks)).
    acts_logged: std::cell::RefCell<Vec<u32>>,
    /// The flow's movies wait for the game to play them
    /// ([`Mission::hold_movies`]); otherwise they end at once.
    movies: bool,
    /// With [`movies`](Self::movies), the scripts' skip mode ends once the
    /// start has run ([`Mission::end_skip_mode`]; `--skip-mode-on` keeps
    /// it). Surveyed on the game's data (round 25): 7 scripts ask, 36
    /// times; the mission flow (27 of them) skips its fades and voice
    /// sequences with it, the PMC HQ its interior. Both contracts' flows
    /// were seen to finish with it off.
    end_skip: bool,
    /// The scripts' "player joined" callback is called for her, unless
    /// `--no-script-join` ([`Mission::set_script_join`]). The callback then
    /// makes her interface itself, so the stand-in call is left out.
    script_join: bool,
    /// The player has subtitles on.
    subtitles: bool,
    /// The player has the tutorial tips on.
    tutorials: bool,
    /// The player's inverted Y, rumble and autosave, as the scripts read
    /// them from her profile ([`m2_game::profile`]).
    profile_options: (bool, bool, bool),
    /// Time not yet given to the scripts.
    lag: f32,
    /// Her own screen fade ([`MissionView::cover`]).
    cover: Cover,
    /// The ten-second mark at which the scripts' place for her was last
    /// logged as apart from hers ([`log_held_apart`]).
    apart_logged: i64,
    /// What the log has said of the scripts' camera's nodes.
    camera_log: crate::camera_log::CameraLog,
    /// Her own camera is kept in place of the scripts' view.
    camera_kept: bool,
    log: Option<BufWriter<File>>,
    /// The newest objective message, its text readable, and its age.
    message: Option<(ObjectiveMessage, String, f32)>,
    drivers: Vec<(String, String)>,
    /// The story skipped to this contract (`--skip-to`), and whether to
    /// its briefing ([`Mission::set_skip_mission`]).
    skip_to: Option<(String, bool)>,
    /// The job `--skip-to` names, followed as she takes it on.
    job: Option<crate::jobs::JobRun>,
    /// What the scripts' streaming wait is held by, for the log.
    stream_wait: StreamWait,
    /// Skipped there: ticks left to find where the scripts' new game
    /// spawns her ([`spawn_point`]) and put her there.
    spawn_tries: u32,
    /// A save to start from ([`with_save`](Self::with_save)), until the
    /// scripts start.
    saved: Option<Box<crate::save::SaveGame>>,
    /// Seconds since the scripts started from a save, until where the
    /// story stands is logged ([`LOAD_REPORT_SECONDS`]).
    since_load: Option<f32>,
    /// The scripts put the player somewhere the island has no way to hold
    /// her (in the start's boat, at sea): she goes ashore once the ground
    /// there has loaded. Tries left.
    ashore: u32,
    /// The action hijack of a scripts' vehicle under way in the scripts
    /// ([`crate::ridehijack`]).
    hijack: Option<RideHijack>,
    /// The tutorial line up, with its key tokens.
    tutorial: Option<String>,
    /// Blasts since the scripts last ran.
    blasts: Vec<Vec3>,
    /// The contract's destroy objectives' targets, marked or not, and when
    /// they are next read again (seconds).
    unmarked: Vec<u32>,
    unmarked_for: f32,
    vehicles: Fleet,
    /// The faction of the vehicle she rides ([`MissionView::vehicle_faction`]).
    vehicle_faction: Option<&'static str>,
    /// Seconds she has been out of her vehicle with followers aboard
    /// ([`ride_along`]).
    out_for: f32,
    /// The armies' pursuit helicopters ([`crate::reinforce`]), read from
    /// the data once, and those under way.
    squads: Option<HashMap<&'static str, crate::reinforce::Squad>>,
    /// How many units each army's pursuit sends ([`crate::reinforce::Counts`]).
    pursuit_counts: Option<crate::reinforce::Counts>,
    /// The factions' pursuit lists of units ([`crate::gunships::Lists`]).
    pursuit_lists: Option<crate::gunships::Lists>,
    /// A custom pursuit's own lists, while one is under way.
    custom_lists: Option<crate::reinforce::CustomLists>,
    reinforcements: crate::reinforce::Reinforcements,
    /// `--paradrop-check` ([`crate::paradrop_check`]).
    paradrop_check: Option<crate::paradrop_check::Check>,
    /// The scripts' drop zone tests being searched ([`crate::drop_zones`]).
    drop_zones: crate::drop_zones::DropZones,
    /// The scripts' latest word on a contract was that it was cancelled.
    failed: bool,
    /// Seconds since the scripts said the contract was completed.
    completed: Option<f32>,
    /// How many times the scripts have said a contract was completed.
    contracts: u32,
    /// How many times they have said one was cancelled
    /// (`Pg.ContractCancelled`: failed, its fanfare up for Retry or not).
    cancelled: u32,
    /// How many of those her death made, and whether a script heard her
    /// last death with no cancel since ([`Self::cancelled_by_death`]).
    cancelled_by_death: u32,
    death_heard: bool,
    /// The speed of the vehicle she drives, held a little (m/s).
    speed: f32,
    /// The keys tutorial lines name.
    keys: crate::input::Bindings,
    /// Scripted voice lines to play, and lines to stop.
    lines: Vec<ScriptLine>,
    hushed: Vec<u32>,
    /// Voice banks the scripts loaded (true) or let go, by name
    /// (`vo_job_pmc.english`).
    voice_banks: Vec<(String, bool)>,
    /// Interface sounds the scripts cued (`ui_HUD_Objective_New`), and
    /// whether each is to stop instead.
    sounds: Vec<(String, bool)>,
    /// Objects made for loose pickups she took, to take away again once
    /// their `WeaponEvent` has been heard.
    loose_items: Vec<u32>,
    /// Loose items made last step whose `pickup` is told this step: by
    /// then their own scripts are waiting for it ([`Self::loose_items`]).
    loose_pickups: Vec<u32>,
    /// `--mine-check` ([`crate::mines::MineCheck`]).
    mine_check: Option<crate::mines::MineCheck>,
    /// `--scripted-prop-check` ([`crate::scripted_prop_check`]).
    scripted_prop_check: Option<crate::scripted_prop_check::Check>,
    /// Sounds the scripts cued on an object (`Sound.CueSound(object,
    /// cue)`: her C4's `wpn_bomb_timer_01_armed`), whether each is to stop
    /// instead, and where the object is ([`Self::take_object_sounds`]).
    object_sounds: Vec<(u32, String, bool, Vec3)>,
    /// Alarms raised, for the log ([`crate::alarm_log`]).
    alarms_raised: Vec<crate::alarm_log::AlarmRaised>,
    /// `--object-sound-check` ([`ObjectSoundCheck`]).
    object_sound_check: Option<ObjectSoundCheck>,
    /// Sound category fades and pitches the scripts asked for.
    fades: Vec<crate::sound::CategoryChange>,
    /// The music cue the scripts last switched to (`Some(None)`: none).
    music: Option<Option<String>>,
    /// The radio it plays from, if a radio's ([`Self::music_at`]).
    music_at: Option<(Vec3, f32)>,
    /// The radios near her ([`Radio`]).
    radio: Radio,
    /// The human state each placed person was last told to the scripts
    /// in ([`crate::npc::Down`]), by guid.
    states: HashMap<u32, &'static str>,
    /// The reverb to switch to, if the scripts changed it.
    reverb: Option<Option<m2_engine::reverb::ReverbPreset>>,
    /// The master volume fades the scripts asked for since last taken
    /// (`Sound.SetMasterVolume`: level, seconds), in order.
    master_volumes: Vec<(f32, f32)>,
    /// `Sound.LockListenerPosition`, as the scripts last set it.
    listener_locked: bool,
    /// The ambiences the scripts cued (true) or stopped since last taken,
    /// by name hash, in order.
    ambiences: Vec<(u32, bool)>,
    /// The music region she was last in, by entity (`Some(None)`: none).
    music_region: Option<Option<u32>>,
    /// Support items to stock and call in once the scripts run
    /// (`--support`).
    support: Vec<String>,
    /// Seconds she has been on foot ashore without a break.
    ashore_for: f32,
    /// Where the soldiers stand that markers' spawn targets placed, by
    /// target: the markers go over them, not over their spawns.
    marked: HashMap<u32, Vec3>,
    /// The markers logged, by handle.
    markers_logged: HashSet<u32>,
    /// How far each marker is raised over its target's body, by handle
    /// ([`lift_markers`]).
    marker_lifts: HashMap<u32, f32>,
    /// The radar's blips as last logged.
    blips_logged: BlipLog,
    /// Whether each object `ObjectIsVisible` events wait for was on
    /// screen at the last look, for the log.
    sighted: HashMap<u32, bool>,
    /// Saves the scripts asked for (`Pg.SaveGame`, `Sys.RequestAutosave`),
    /// by slot, for the game to write.
    saves: Vec<String>,
    /// Steps to the next look at her support stock.
    stock_look: u32,
    /// The counts last given to the score's action level (for the log).
    music_aware: [u32; 4],
    /// The minute of play the scripts' pending events were last counted
    /// for the log.
    events_counted: u32,
    /// The homing missiles fired on her vehicle that are the scripts'
    /// objects: their guids by round ([`homing_to_scripts`]).
    homing_rounds: HashMap<u32, u32>,
    /// Her support stock by item key, as last looked at.
    stock_counts: Vec<(String, u32)>,
    /// The last support call refused, for the HUD
    /// ([`MissionView::support_notice`]), and the scripts' denials so far.
    support_notice: Option<(u32, String)>,
    denials: u32,
    /// Aimed designators' marks (guid, where) waiting to settle, and the
    /// scripts' time they do.
    aimed: Vec<(u32, Vec3, f64)>,
    /// The pilots of support helicopters that have landed: they get out
    /// and walk off, and the helicopter stays for her.
    landed: HashSet<u32>,
    /// Her cash and fuel as the scripts last said, and the cash and fuel
    /// she has picked up in all.
    resources: Option<(f64, f64)>,
    pub earned: (u64, u64),
    /// What the support brought so far, for checks.
    pub counts: SupportCounts,
}

/// What the support brought in play: helicopters at their drop points
/// (deliveries and landings), aircraft over their marks, ordnance gone
/// off.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SupportCounts {
    pub arrived: u32,
    pub flown: u32,
    pub burst: u32,
}

/// The scripts' vehicles in play.
#[derive(Default)]
pub(crate) struct Fleet {
    /// Those asked for (loaded or loading).
    requested: HashSet<u32>,
    /// The one the player is in, as last told the scripts.
    riding: Option<u32>,
    /// Steps to the next look for vehicles near her.
    look: u32,
    /// In the scripts' streaming wait: how often she had been put somewhere
    /// at the last look ([`Fleet::look_in_wait`]).
    waited: Option<u32>,
    /// The script clock's time each vehicle now loading was asked for, for
    /// the log.
    asked: HashMap<u32, f64>,
    /// The one she was driving when the scripts moved it: she gets back in
    /// once it is placed again.
    reenter: Option<u32>,
    /// Let go by a delivery's helicopter, falling from where they hung:
    /// not placed afresh when the scripts move them to the drop point.
    dropped: HashSet<u32>,
    /// The scripts' passengers seated in a vehicle of theirs, by person:
    /// the vehicle, and which of its passengers they are (in the order
    /// seated). They get out at its exits
    /// ([`crate::flights::Flights::passenger_exit`]).
    pub(crate) passengers: HashMap<u32, (u32, Seated)>,
    /// Who sat down last in a vehicle's seat (hashed), of those in
    /// `passengers`: the seat is theirs, not that of one they put out.
    sitting: HashMap<(u32, u32), u32>,
    /// The people's orders ([`crate::orders`]).
    orders: crate::orders::Orders,
    /// Those given a goal nobody here can carry out: it fails.
    refused: Vec<u32>,
    /// Set out of a delivery's helicopter at its exit: not placed afresh
    /// where `Ai.Deploy` moves them (round the helicopter).
    set_out: HashSet<u32>,
    /// Those that have been in the world: one the scripts move is placed
    /// afresh here, but not sent off again ([`send_off`]).
    made: HashSet<u32>,
    /// Those let go, by the scripts' time until which the scripts keep
    /// them at the drop point as they fall and land.
    landing: HashMap<u32, f64>,
    /// Ticks left for the vehicle the scripts seated her in (the start's
    /// boat) to load and be placed, she waiting where it is ([`reenter`]
    /// names it); then she goes ashore instead.
    ///
    /// [`reenter`]: Self::reenter
    boarding: u32,
    /// The place the scripts sent her to (`Ai.Goal` `MoveTo` on the
    /// player: an outpost counts her among its rushers), and where it is:
    /// her goal is done once she stands within [`GOAL_REACH`] of it.
    player_goal: Option<(u32, Vec3)>,
    /// Vehicles waiting for a floor under them with her near and nothing
    /// still loading, by the scripts' time since when
    /// ([`crate::game::RAISED_AFTER`]).
    floorless: HashMap<u32, f64>,
}

impl std::fmt::Debug for MissionLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = match &self.state {
            State::Loading(_) => "loading",
            State::Running(_) => "running",
            State::Failed(_) => "failed",
        };
        f.debug_struct("MissionLink")
            .field("state", &state)
            .finish_non_exhaustive()
    }
}

/// A line of the mission's log about a subtitle: one put up, one that
/// cannot be shown, or a movie's.
fn is_subtitle_line(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("subtitles:") || (line.starts_with("t=") && line.contains(" subtitle "))
}

/// The bytes the scripts' game data took as it was last read, for the
/// memory log.
static DATA_READ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Her own screen fade ([`m2_game::gui_runtime::player_cover`]) between the
/// scripts' steps: drawn as it goes from the step before the last to the
/// last, so that it is smooth at any frame rate, and a step (0.1 s) late.
/// The port's own, as the scripts' interface runs in the scripts' steps
/// here; the 360 runs it each frame.
#[derive(Clone, Copy, Debug, Default)]
struct Cover {
    was: Option<[f32; 4]>,
    now: Option<[f32; 4]>,
}

impl Cover {
    /// The scripts took a step, after which it is `now`.
    fn step(&mut self, now: Option<[f32; 4]>) {
        self.was = std::mem::replace(&mut self.now, now);
    }

    /// Its colour `part` (0 to 1) of a step after the last.
    fn at(&self, part: f32) -> Option<[f32; 4]> {
        // Coming or going, it is clear at the other end.
        let clear = |c: [f32; 4]| [c[0], c[1], c[2], 0.0];
        let to = self.now.or(self.was.map(clear))?;
        let from = self.was.unwrap_or(clear(to));
        let part = part.clamp(0.0, 1.0);
        let c = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part);
        (c[3] > 0.0).then_some(c)
    }
}

impl MissionLink {
    /// Starts reading the scripts and layers from `install` in the
    /// background; play goes on meanwhile. `drivers` (a name for errors,
    /// and Lua) run before play starts, as the `mission` example's
    /// `--driver` files do: for testing.
    pub fn start(install: &Install, drivers: Vec<(String, String)>) -> Self {
        let wad = install.data.join("vz.wad");
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let building = memory::Building::start();
            let data = File::open(&wad)
                .map_err(|e| format!("{}: {e}", wad.display()))
                .and_then(|f| WadArchive::open(BufReader::new(f)).map_err(|e| e.to_string()))
                .and_then(|mut w| GameData::read(&mut w).map_err(|e| e.to_string()));
            DATA_READ.store(building.kept(), std::sync::atomic::Ordering::Relaxed);
            // The game may have quit meanwhile.
            let _ = tx.send(data);
        });
        let path = Config::file_beside("m2-alpha-mission.log");
        let log = match File::create(&path) {
            Ok(f) => {
                eprintln!("mission log: {}", path.display());
                Some(BufWriter::new(f))
            }
            Err(e) => {
                eprintln!("no mission log ({}): {e}", path.display());
                None
            }
        };
        Self {
            state: State::Loading(rx),
            check_node_damage: None,
            check_building_damage: None,
            part_destroy_check: None,
            sat_blip_check: None,
            spawn_height_check: None,
            fling_check: None,
            credits_check: None,
            prop_nodes: HashMap::new(),
            faces: Default::default(),
            movies: false,
            acts_logged: Default::default(),
            end_skip: false,
            script_join: true,
            subtitles: true,
            tutorials: true,
            profile_options: {
                let p = m2_game::profile::ProfileOptions::default();
                (p.invert_y != 0, p.rumble != 0, p.autosave != 0)
            },
            lag: 0.0,
            cover: Cover::default(),
            apart_logged: -1,
            camera_log: crate::camera_log::CameraLog::default(),
            camera_kept: false,
            log,
            message: None,
            drivers,
            skip_to: None,
            job: None,
            spawn_tries: 0,
            saved: None,
            since_load: None,
            ashore: 0,
            hijack: None,
            blasts: Vec::new(),
            tutorial: None,
            unmarked: Vec::new(),
            unmarked_for: 0.0,
            vehicles: Fleet::default(),
            stream_wait: StreamWait::default(),
            vehicle_faction: None,
            out_for: 0.0,
            squads: None,
            pursuit_counts: None,
            pursuit_lists: None,
            custom_lists: None,
            reinforcements: crate::reinforce::Reinforcements::default(),
            paradrop_check: None,
            drop_zones: crate::drop_zones::DropZones::default(),
            failed: false,
            completed: None,
            contracts: 0,
            cancelled: 0,
            cancelled_by_death: 0,
            death_heard: false,
            speed: 0.0,
            keys: Default::default(),
            lines: Vec::new(),
            hushed: Vec::new(),
            voice_banks: Vec::new(),
            loose_items: Vec::new(),
            loose_pickups: Vec::new(),
            sounds: Vec::new(),
            mine_check: None,
            scripted_prop_check: None,
            object_sounds: Vec::new(),
            alarms_raised: Vec::new(),
            object_sound_check: None,
            fades: Vec::new(),
            music: None,
            music_at: None,
            radio: Radio::default(),
            states: HashMap::new(),
            reverb: None,
            master_volumes: Vec::new(),
            listener_locked: false,
            ambiences: Vec::new(),
            music_region: None,
            support: Vec::new(),
            ashore_for: 0.0,
            marked: HashMap::new(),
            markers_logged: HashSet::new(),
            marker_lifts: HashMap::new(),
            blips_logged: BlipLog::default(),
            sighted: HashMap::new(),
            saves: Vec::new(),
            stock_look: 0,
            music_aware: [0; 4],
            events_counted: 0,
            homing_rounds: HashMap::new(),
            stock_counts: Vec::new(),
            support_notice: None,
            denials: 0,
            aimed: Vec::new(),
            landed: HashSet::new(),
            resources: None,
            earned: (0, 0),
            counts: SupportCounts::default(),
        }
    }

    /// Every item of the scripts' support catalogue, by key.
    /// Every item of the scripts' support catalogue: its key, and whether
    /// it is a strike (`sType` "Airstrike") rather than a delivery.
    pub fn support_keys(&self) -> Vec<(String, bool)> {
        match &self.state {
            State::Running(m) => m
                .support_items()
                .into_iter()
                .map(|i| (i.key, i.kind == "Airstrike"))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Every item of the scripts' support catalogue, readable, for the
    /// cheat menu ([`crate::cheats`]).
    pub fn cheat_support(&self) -> Vec<crate::cheats::SupportLine> {
        let State::Running(m) = &self.state else {
            return Vec::new();
        };
        let mut out: Vec<crate::cheats::SupportLine> = m
            .support_items()
            .into_iter()
            .map(|i| crate::cheats::SupportLine {
                name: m.text(&i.name),
                key: i.key,
                kind: i.kind,
            })
            .collect();
        out.sort_by(|a, b| (&a.kind, &a.name).cmp(&(&b.kind, &b.name)));
        out
    }

    /// The cheat menu's support: one of item `key` stocked free into her
    /// support menu, and called in at once if `call`, as `--support`
    /// does. The recruits that bring it are freed first, so a second call
    /// isn't kept waiting. Whether the scripts took the call (true when
    /// only stocked).
    pub fn cheat_support_item(&mut self, key: &str, call: bool) -> bool {
        self.free_recruits();
        let State::Running(m) = &mut self.state else {
            return false;
        };
        m.stock_support(key, 1, 0.0, 0.0);
        let took = !call || m.use_support(key);
        let lines = m.take_log();
        self.write(lines);
        self.stock_look = 0;
        took
    }

    /// The cheat menu's money: `cash` and `fuel` given the scripts' way.
    pub fn cheat_money(&mut self, cash: f64, fuel: f64) {
        if let State::Running(m) = &mut self.state {
            m.give_resources(cash, fuel, "[Generic.Pickups]");
            let lines = m.take_log();
            self.write(lines);
            self.stock_look = 0;
        }
    }

    /// Does a console cheat ([`m2_game::console_cheats`]). Whether the
    /// scripts ran it.
    pub fn console_cheat(&mut self, cheat: m2_game::console_cheats::Cheat, on: bool) -> bool {
        let State::Running(m) = &mut self.state else {
            return false;
        };
        let done = m.console_cheat(cheat, on);
        match &done {
            Ok(()) => eprintln!("console cheat: {}", cheat.said(on)),
            Err(e) => eprintln!("console cheat: {cheat:?} failed: {e}"),
        }
        let lines = m.take_log();
        self.write(lines);
        self.stock_look = 0;
        done.is_ok()
    }

    /// Says on the HUD that the console cheats are on.
    pub fn console_cheats_enabled(&mut self) {
        if let State::Running(m) = &mut self.state {
            use m2_game::console_cheats::{ENABLED, message};
            match m.run(&message(ENABLED), "console cheats") {
                Ok(()) => eprintln!("console cheat: {ENABLED}"),
                Err(e) => eprintln!("console cheat: no message: {e}"),
            }
        }
    }

    /// Puts the game's own developer cheat menu up
    /// (`MrxCheatBootstrap.DisplayOptions`, [`m2_game::cheat`]): its pages
    /// are the scripts' dialog boxes, which the HUD shows and the pad
    /// works. Why not, if it could not.
    pub fn game_cheat_menu(&mut self) -> Result<(), String> {
        let State::Running(m) = &mut self.state else {
            return Err("the mission scripts aren't running".to_owned());
        };
        let done = m.run(m2_game::cheat::OPEN_MENU, "game cheat menu");
        let lines = m.take_log();
        self.write(lines);
        done.map_err(|e| e.to_string())
    }

    /// Frees every recruit of the support's (the helicopter pilot, the jet
    /// pilot...) at once, their cooldowns and errands cut short: for a
    /// check calling one item after another.
    pub fn free_recruits(&mut self) {
        if let State::Running(m) = &mut self.state {
            let code = "local s = MrxSupportManager._tRecruitStates \
                        for k in pairs(s or {}) do s[k] = true end";
            if let Err(e) = m.run(code, "free recruits") {
                eprintln!("mission: could not free the recruits: {e}");
            }
        }
    }

    /// Whether the scripts asked to leave play since the last call
    /// (`Pg.ResetSingletonDone`, from `vz`'s quit to the front end).
    pub fn take_leave_play(&mut self) -> bool {
        let State::Running(m) = &mut self.state else {
            return false;
        };
        std::mem::take(&mut m.world().borrow_mut().misc.singleton_done)
    }

    /// The saves the scripts asked for since the last call, by slot
    /// ([`Command::Save`]).
    pub fn take_saves(&mut self) -> Vec<String> {
        std::mem::take(&mut self.saves)
    }

    /// Her cash and fuel as the scripts hold them, once they run.
    pub fn resources(&self) -> Option<(f64, f64)> {
        self.resources
    }

    /// Puts her cash, fuel and support stock back as a save had them:
    /// what she has now is made up to it the scripts' way
    /// ([`Mission::give_resources`], `MrxPmc.SetSupportQty`). An old TOML
    /// save may hold parts of a dollar or of a unit of fuel: they are cut
    /// off first, as the engine's whole numbers have none
    /// ([`m2_game::money`]); cut off the difference, they could leave one
    /// too many.
    pub fn restore(&mut self, pmc: &crate::save::PmcSave) {
        let State::Running(m) = &mut self.state else {
            return;
        };
        let (cash, fuel) = m.resources();
        m.give_resources(
            pmc.cash.trunc() - cash,
            pmc.fuel.trunc() - fuel,
            "[Generic.Pickups]",
        );
        for (key, count) in &pmc.stock {
            let code = format!("MrxPmc.SetSupportQty({key:?}, {count})");
            if let Err(e) = m.run(&code, "restore stock") {
                eprintln!("mission: could not restore {key}: {e}");
            }
        }
        self.resources = Some(m.resources());
        self.stock_look = 0;
    }

    /// Her cash, fuel and the support items she holds, to save.
    pub fn pmc_save(&self) -> Option<crate::save::PmcSave> {
        let State::Running(m) = &self.state else {
            return None;
        };
        let (cash, fuel) = m.resources();
        Some(crate::save::PmcSave {
            cash,
            fuel,
            stock: m
                .support_items()
                .into_iter()
                .filter(|i| i.stock > 0)
                .map(|i| (i.key, i.stock))
                .collect(),
        })
    }

    /// Where the story stands, once the scripts run
    /// ([`Mission::contracts`]).
    pub fn contracts(&self) -> Option<m2_game::savedata::Contracts> {
        let State::Running(m) = &self.state else {
            return None;
        };
        m.contracts()
            .map_err(|e| eprintln!("mission: the contracts' states: {e}"))
            .ok()
    }

    /// The scripts' own save data, to keep in a save
    /// ([`Mission::save_data`]).
    /// What `Sys.RequestAutosave` last told the game (the contract, time
    /// played and percent done a save's record is stamped with: from the
    /// 360 code, [`m2_game::save_record::AutosaveInfo`]).
    pub fn autosave_info(&self) -> Option<m2_game::save_record::AutosaveInfo> {
        let State::Running(m) = &self.state else {
            return None;
        };
        Some(m.world().borrow().autosave_info.clone())
    }

    /// The pause screen opening: what it tells the engine of the game's
    /// progress (`SetFlashPauseMenu`, [`m2_game::mission::Mission::stamp_pause`])
    /// is kept for the next save's record.
    pub fn stamp_pause(&mut self) -> Option<m2_game::save_record::AutosaveInfo> {
        let State::Running(m) = &mut self.state else {
            return None;
        };
        match m.stamp_pause() {
            Ok(info) => Some(info),
            Err(e) => {
                eprintln!("mission: the pause screen's progress: {e}");
                None
            }
        }
    }

    pub fn script_save(&self) -> Option<String> {
        let State::Running(m) = &self.state else {
            return None;
        };
        match m.save_data() {
            Ok(text) => Some(text),
            Err(e) => {
                eprintln!("mission: the scripts' save data: {e}");
                None
            }
        }
    }

    /// Opens faction `faction`'s shop as its contact does
    /// ([`Mission::open_shop`]); with `unlock_all`, everything it sells is
    /// unlocked first (a cheat: the scripts unlock items as contract
    /// rewards). What it sells, if it came up.
    pub fn open_shop(&mut self, faction: &str, unlock_all: bool) -> Option<ShopView> {
        let State::Running(m) = &mut self.state else {
            return None;
        };
        if unlock_all {
            let code = format!("{UNLOCK_ALL}\n__m2_unlock_all({faction:?})");
            if let Err(e) = m.run(&code, "unlock all") {
                eprintln!("mission: could not unlock the shop: {e}");
            }
        }
        let opened = m.open_shop(faction);
        let lines = m.take_log();
        self.write(lines);
        let State::Running(m) = &mut self.state else {
            return None;
        };
        opened.then(|| shop_view(m))
    }

    /// Buys one of shop item `id`; the shop as it is now, and whether it
    /// was sold.
    pub fn buy(&mut self, id: &str) -> Option<(ShopView, bool)> {
        let State::Running(m) = &mut self.state else {
            return None;
        };
        let bought = m.buy(id, 1);
        self.resources = Some(m.resources());
        self.stock_look = 0;
        eprintln!(
            "shop: {id} bought: {bought}; cash {:.0}",
            self.resources.map_or(0.0, |r| r.0)
        );
        let lines = m.take_log();
        self.write(lines);
        let State::Running(m) = &mut self.state else {
            return None;
        };
        Some((shop_view(m), bought))
    }

    /// The scripts have a shop up (`Hud.Shop` `Commence`d and not yet
    /// closed): the store screen has the controls while it is.
    pub fn shop_open(&self) -> bool {
        let State::Running(m) = &self.state else {
            return false;
        };
        m.lua()
            .load("return type(__m2_shop) == 'table' and __m2_shop.open == true")
            .eval::<bool>()
            .unwrap_or(false)
    }

    /// Leaves the shop.
    pub fn close_shop(&mut self) {
        if let State::Running(m) = &mut self.state {
            m.close_shop();
        }
    }

    /// The player's subtitles and tutorial tips, and her inverted Y,
    /// rumble and autosave as the scripts read them, from now on (the
    /// pause menu's options).
    pub fn set_options(&mut self, o: &crate::config::GameOptions) {
        self.subtitles = o.subtitles;
        self.tutorials = o.tutorials;
        self.profile_options = (o.invert_pad, o.rumble, o.autosave);
        if let State::Running(m) = &mut self.state {
            m.set_subtitles(o.subtitles);
            m.set_tutorials(o.tutorials);
            let (invert, rumble, autosave) = self.profile_options;
            m.set_profile_options(invert, rumble, autosave);
        }
    }

    /// Skips the story to this contract as the game's developer switch
    /// does (`--skip-to`): every story contract before it is completed as
    /// the flow unlocks it.
    pub fn with_skip_to(self, skip_to: Option<(String, bool)>) -> Self {
        let job = skip_to
            .as_ref()
            .and_then(|(id, _)| crate::jobs::JobRun::for_skip(id));
        Self {
            skip_to,
            job,
            ..self
        }
    }

    /// The job she was skipped to, and where it stands.
    pub fn job(&self) -> Option<&crate::jobs::JobRun> {
        self.job.as_ref()
    }

    /// `--mine-check`: the nearest placed mine is blasted and run into
    /// ([`crate::mines::MineCheck`]).
    pub fn with_mine_check(mut self, on: bool) -> Self {
        self.mine_check = on.then(crate::mines::MineCheck::default);
        self
    }

    /// `--scripted-prop-check` ([`crate::scripted_prop_check`]).
    pub fn with_scripted_prop_check(mut self, on: bool) -> Self {
        self.scripted_prop_check = on.then(Default::default);
        self
    }

    /// With a job to follow: she is put this far from its nearest target
    /// once it is tracked (`--job-near`).
    /// `--object-sound-check`: a C4 charge of hers is put down beside her
    /// once the scripts run, left 5 s and taken up again
    /// ([`ObjectSoundCheck`]).
    pub fn with_object_sound_check(mut self, on: bool) -> Self {
        self.object_sound_check = on.then(ObjectSoundCheck::default);
        self
    }

    pub fn with_job_near(mut self, near: Option<f32>) -> Self {
        if let Some(job) = &mut self.job {
            job.near = near;
        }
        self
    }

    /// With `--paradrop-check`: the paradrop plane put over her and its
    /// drop followed ([`crate::paradrop_check`]).
    pub fn with_paradrop_check(self, on: bool) -> Self {
        Self {
            paradrop_check: on.then(Default::default),
            ..self
        }
    }

    /// Stocks and calls in these support items once the scripts run.
    pub fn with_support(self, support: Vec<String>) -> Self {
        Self { support, ..self }
    }

    /// The HUD called back the mission's HUD call number `seq` with
    /// arguments of its own (the shop's purchase: the item's id and how
    /// many, `MrxShop._ShopSelection`'s): its `fCallback` runs with its
    /// `tCallbackData` and then those, and stays for the next.
    pub fn hud_callback_with(&mut self, seq: u64, args: &[crate::gamehud::CallArg]) {
        let State::Running(m) = &mut self.state else {
            return;
        };
        let given: Vec<String> = args.iter().map(|a| a.lua()).collect();
        // Kept for the next (the shop calls its purchase callback for each
        // item bought).
        let code = format!(
            "local t = __m2_hud_callbacks[{seq}]\n\
             if t and type(t.fCallback) == 'function' then\n\
               local a = {{}}\n\
               if type(t.tCallbackData) == 'table' then\n\
                 for _, v in ipairs(t.tCallbackData) do table.insert(a, v) end\n\
               end\n\
               for _, v in ipairs({{{}}}) do table.insert(a, v) end\n\
               t.fCallback(unpack(a))\n\
             end",
            given.join(", ")
        );
        if let Err(e) = m.run(&code, "hud callback") {
            self.write([format!("hud callback {seq} {given:?}: {e}")]);
        } else {
            self.write([format!("hud callback {seq} with {given:?}")]);
        }
    }

    /// The game's HUD has taken the mission's HUD calls through number
    /// `seq` ([`HUD_CALLS`]): they are let go, so each view copies only
    /// those still to take.
    pub fn hud_calls_taken(&self, seq: u64) {
        if let State::Running(m) = &self.state {
            let_go_hud_calls(m.lua(), seq);
        }
    }

    /// The HUD called back the mission's HUD call number `seq` (the
    /// contract fanfare closing): its `fCallback` runs, as the HUD's own
    /// interface would run it, with its `tCallbackData`.
    /// The timed fanfares the scripts wait on (a contact's business card,
    /// `Hud.CardFanfare:Commence({ nDisplayTime = 3, fCallback =
    /// _JobRequest })`, which an outpost's first briefing shows): each
    /// call's number and the seconds it is shown (`nDisplayTime`, else 3).
    /// The game's HUD calls back once it has shown one; with none, nobody
    /// does and the briefing waits for ever.
    pub fn timed_fanfares(&self) -> Vec<(u64, f32)> {
        let State::Running(m) = &self.state else {
            return Vec::new();
        };
        m.lua()
            .load(
                "local out = {} \
                 local timed = { CardFanfare = true, ContactFanfare = true, \
                   EventFanfare = true, TextFanfare = true } \
                 for seq, t in pairs(__m2_hud_callbacks or {}) do \
                   local g = (__m2_hud_groups or {})[seq] \
                   if type(t) == 'table' and timed[g] then \
                     table.insert(out, { seq, tonumber(t.nDisplayTime) or 3 }) \
                   end \
                 end \
                 return out",
            )
            .eval::<Vec<Vec<f64>>>()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| Some((*v.first()? as u64, *v.get(1)? as f32)))
            .collect()
    }

    /// Answers the failed contract's fanfare as its Retry (`retry`) or
    /// Continue would, with no game HUD to show it: what the HUD does as
    /// it closes (its script `vz_da6af53d`, line 979 on: her
    /// invincibility for the fanfare off, `MrxHqManager.UnlockAllHq`),
    /// then its callback, which for a contract's, a mission's or a wager's
    /// fanfare is handed the widget's `CustomData.bRetry` after its own
    /// data ([`FANFARE_ANSWER`]: `false` for a Retry, from the scripts).
    /// A Retry has the scripts load the retry save (`Pg.LoadGame("retry")`).
    pub fn answer_fanfare(&mut self, seq: u64, retry: bool) {
        let State::Running(m) = &mut self.state else {
            return;
        };
        let code = format!(
            "local c = Player.GetLocalCharacter()
             if c then Object.SetInvincible(c, false, \"Fanfare\") end
             if MrxHqManager and MrxHqManager.UnlockAllHq then MrxHqManager.UnlockAllHq() end
             local t = __m2_hud_callbacks[{seq}]
             __m2_hud_callbacks[{seq}] = nil
             {FANFARE_ANSWER}(t, {retry})"
        );
        match m.run(&code, "fanfare answer") {
            Ok(()) => self.write([format!(
                "fanfare {seq} answered: {}",
                if retry { "Retry" } else { "Continue" }
            )]),
            Err(e) => self.write([format!("fanfare answer {seq}: {e}")]),
        }
    }

    /// Enter on a contract's fanfare that the game's HUD can't show: a
    /// completed contract's closes; a failed one's is answered Continue
    /// (Invented: no Retry is offered without the game's HUD), on which
    /// the scripts take her to the sickbay if she is dead. Whether there
    /// was one.
    pub fn close_fanfare_without_hud(&mut self) -> bool {
        let Some(seq) = self.waiting_fanfare() else {
            return false;
        };
        if self.failed {
            self.answer_fanfare(seq, false);
        } else if self.completed() {
            self.hud_callback(seq);
        } else {
            return false;
        }
        eprintln!(
            "mission: Enter closes the contract's fanfare (HUD call {seq}), which the \
             game's HUD can't show"
        );
        true
    }

    /// Whether fail fanfare `seq` lets a Retry retry ([`allows_retry`]).
    pub fn fanfare_allows_retry(&self, seq: u64) -> bool {
        match &self.state {
            State::Running(m) => allows_retry(m.lua(), seq),
            _ => true,
        }
    }

    /// Whether the scripts have a retry save kept (`Pg.SaveGame("retry")`
    /// at the contract's start), for the fail fanfare's Retry to load.
    pub fn has_retry(&self) -> bool {
        match &self.state {
            State::Running(m) => m.has_retry(),
            _ => false,
        }
    }

    pub fn hud_callback(&mut self, seq: u64) {
        let State::Running(m) = &mut self.state else {
            return;
        };
        let code = format!(
            "local t = __m2_hud_callbacks[{seq}]\n\
             __m2_hud_callbacks[{seq}] = nil\n\
             if t then MrxUtil.CallWithOptionalArgs(t.fCallback, t.tCallbackData) end"
        );
        if let Err(e) = m.run(&code, "hud callback") {
            self.write([format!("hud callback {seq}: {e}")]);
        } else {
            self.write([format!("hud callback {seq}")]);
        }
    }

    /// A post the HUD's scripts made for the contracts (`MrxGuiPda`'s
    /// `"GPS Beacon Set"` with the beacon's `nX`, `nY`): the game ran both
    /// in one script state, so the contracts' watches hear it.
    pub fn hud_post(&mut self, name: &str, data: &[(&str, f64)]) {
        let State::Running(m) = &mut self.state else {
            return;
        };
        let waiting = m.awaited_posts().iter().filter(|n| *n == name).count();
        m.post_numbers(name, data);
        self.write([format!(
            "hud post {name:?} {data:?}, {waiting} script events waiting for it"
        )]);
    }

    /// The HUD's dialog box for the mission's call `seq` ([`DIALOG_BOXES`])
    /// closed on option `picked`: its callback runs with its arguments and
    /// then the option, as the game's box calls it.
    pub fn hud_choice(&mut self, seq: u64, picked: i64) {
        let State::Running(m) = &mut self.state else {
            return;
        };
        let transit = transit_box(m.lua()) == Some(seq);
        let code = choice_code(seq, picked);
        let line = match m.run(&code, "hud choice") {
            Ok(_) => format!("hud choice {seq}: option {picked}"),
            Err(e) => format!("hud choice {seq}: {e}"),
        };
        eprintln!("mission: dialog box {seq}: option {picked} picked");
        // The transit map is gone, picked in or left: play is not left in
        // the PDA's game state, should the scripts have asked for it (from
        // the play log: shutting their own PDA asks for `ingame`).
        if transit && transit_box(m.lua()).is_none() {
            let in_pda = m.world().borrow().game_state.eq_ignore_ascii_case("PDA");
            if in_pda && let Err(e) = m.run("Sys.RequestGameState('ingame')", "transit map shut") {
                eprintln!("mission: the transit map shut, but not the PDA's state: {e}");
            }
        }
        self.write([line]);
    }

    /// Whether the transit map is up ([`transit_open`](Self::transit_open)).
    pub fn transit_up(&self) -> bool {
        matches!(&self.state, State::Running(m) if transit_box(m.lua()).is_some())
    }

    /// Leaves the transit map, if one is up ([`transit_open`](Self::transit_open)):
    /// what B does, for when no HUD is there to show it.
    pub fn leave_transit(&mut self) {
        let State::Running(m) = &self.state else {
            return;
        };
        if let Some(seq) = transit_box(m.lua()) {
            eprintln!("mission: no game HUD to show the transit map: left");
            self.hud_choice(seq, 0);
        }
    }

    /// What the pause menu's Medevac reads (`MrxPlayer.CanMedEvac` and
    /// `GetMedEvacCost`), as the mission's scripts answer now: whether she
    /// can be flown out (alive, not in transit, a hijack, the HQ or a
    /// locked state) and its cost. `None` before they run.
    pub fn medevac_state(&self) -> Option<(bool, f64)> {
        let State::Running(m) = &self.state else {
            return None;
        };
        m.lua()
            .load(
                "local p = rawget(_G, 'MrxPlayer') \
                 if type(p) ~= 'table' then return nil end \
                 local ok, can = pcall(p.CanMedEvac) \
                 local okc, cost = pcall(p.GetMedEvacCost) \
                 return ok and can == true, okc and tonumber(cost) or 0",
            )
            .eval::<(Option<bool>, Option<f64>)>()
            .ok()
            .and_then(|(can, cost)| Some((can?, cost.unwrap_or(0.0))))
    }

    /// The pause menu's Medevac was confirmed: the scripts' own
    /// `MrxPlayer.MedEvac` runs (a contract under way is cancelled, else
    /// she goes to the sickbay).
    pub fn medevac(&mut self) {
        let State::Running(m) = &mut self.state else {
            return;
        };
        let line = match m.run("MrxPlayer.MedEvac()", "medevac") {
            Ok(_) => "medevac: MrxPlayer.MedEvac() ran".to_owned(),
            Err(e) => format!("medevac: {e}"),
        };
        eprintln!("mission: {line}");
        self.write([line]);
    }

    /// The pause menu's scripts changed the music to `cue`
    /// ([`Radio::pause_music`]).
    pub fn pause_music(
        &mut self,
        cue: Option<String>,
        play: impl FnMut(Option<&str>, Option<(Vec3, f32)>),
    ) {
        let mission = match &mut self.state {
            State::Running(m) => Some(&mut **m),
            _ => None,
        };
        self.radio.pause_music(mission, cue, play);
    }

    /// Whether a dialog box the scripts put up ([`DIALOG_BOXES`]) is still
    /// waiting for a pick: the menu keys go to it, not to her.
    pub fn dialog_open(&self) -> bool {
        let State::Running(m) = &self.state else {
            return false;
        };
        m.lua()
            .load(
                "for _, t in pairs(__m2_hud_callbacks or {}) do \
                 if type(t) == 'table' and t.dialog then return true end end return false",
            )
            .eval::<bool>()
            .unwrap_or(false)
    }

    /// The dialog box the scripts have up and waiting for a pick
    /// ([`DIALOG_BOXES`]): its call's number, its kind (`Transit` for the
    /// transit map, [`transit_open`](Self::transit_open); `Display` for a
    /// menu, `Scroll` for a contract's terms with Accept), its title or
    /// text, and its options as text ids.
    pub fn open_dialog(&self) -> Option<OpenDialog> {
        let State::Running(m) = &self.state else {
            return None;
        };
        let (seq, method, text, options) = m
            .lua()
            .load(
                "for seq, t in pairs(__m2_hud_callbacks or {}) do \
                   if type(t) == 'table' and t.dialog and type(t.data) == 'table' then \
                     local o = {} \
                     for i, v in ipairs(t.data.tOptions or {}) do o[i] = tostring(v) end \
                     return seq, t.transit and 'Transit' or t.method or '', t.data.sTitle or t.data.sText or '', o \
                   end \
                 end",
            )
            .eval::<(
                Option<u64>,
                Option<String>,
                Option<String>,
                Option<Vec<String>>,
            )>()
            .ok()?;
        Some(OpenDialog {
            seq: seq?,
            method: method.unwrap_or_default(),
            text: text.unwrap_or_default(),
            options: options.unwrap_or_default(),
        })
    }

    /// Whether she is inside an HQ, as the scripts have it
    /// ([`m2_game::mission::Mission::in_hq`]).
    pub fn in_hq(&self) -> bool {
        matches!(&self.state, State::Running(m) if m.in_hq())
    }

    /// The starters of the HQ she is in that offer a contract of
    /// `on_offer`: the object each one's talk is on, once set
    /// ([`m2_game::mission::Mission::own_hq_starters`]).
    pub fn own_hq_starters(&self, on_offer: &[String]) -> Vec<Option<u32>> {
        match &self.state {
            State::Running(m) => m.own_hq_starters(on_offer),
            _ => Vec::new(),
        }
    }

    /// The HQ's exits on offer (the context actions whose prompt is
    /// [`EXIT_PROMPT`], added by its portals while she is inside): each
    /// one's object, where it stands and its reach.
    pub fn exit_offers(&self) -> Vec<crate::autoplay::ActionAt> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        mission
            .context_actions()
            .into_iter()
            .filter(|(_, _, text, _)| text.eq_ignore_ascii_case(EXIT_PROMPT))
            .filter_map(|(g, at, _, reach)| Some((g, Vec3::from(at?), reach)))
            .collect()
    }

    /// The HQs' ways in on offer (the context actions whose prompt is
    /// [`ENTER_PROMPT`]): each one's object, where it stands and its reach.
    pub fn enter_offers(&self) -> Vec<crate::autoplay::ActionAt> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        mission
            .context_actions()
            .into_iter()
            .filter(|(_, _, text, _)| text.eq_ignore_ascii_case(ENTER_PROMPT))
            .filter_map(|(g, at, _, reach)| Some((g, Vec3::from(at?), reach)))
            .collect()
    }

    /// [`Self::enter_offers`], only the ways into the HQ of contract
    /// `contract`'s giver (by the HQ door's name, `Starter_Pir1_Entrance`
    /// for a `PirCon`), where any of those is on offer; else all.
    pub fn enter_offers_for(&self, contract: Option<&str>) -> Vec<crate::autoplay::ActionAt> {
        let all = self.enter_offers();
        let (Some(c), State::Running(mission)) = (contract, &self.state) else {
            return all;
        };
        let Some(giver) = c
            .get(..3)
            .map(|p| format!("starter_{}", p.to_ascii_lowercase()))
        else {
            return all;
        };
        let w = mission.world().borrow();
        let own: Vec<_> = all
            .iter()
            .copied()
            .filter(|(g, _, _)| {
                w.objects
                    .get(g)
                    .is_some_and(|o| o.name.to_ascii_lowercase().starts_with(&giver))
            })
            .collect();
        if own.is_empty() { all } else { own }
    }

    /// The starters' talks on offer (the context actions whose prompt is
    /// [`TALK_PROMPT`]): each one's object and where it stands, a person
    /// where one is that object, else its place.
    pub fn talk_offers(&self, game: &Game) -> Vec<crate::autoplay::ActionAt> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        mission
            .context_actions()
            .into_iter()
            .filter(|(_, _, text, _)| text.eq_ignore_ascii_case(TALK_PROMPT))
            // A starter riding a prop (the HQ's, at her desk) is where the
            // scripts last put her until the game seats her in play
            // (`crate::hijack`, which loads ~50 s after a save in headless
            // runs); till then her talk is at the building's origin, over
            // no floor (story run B3: she walked there and fell).
            .filter(|(g, _, _, _)| {
                let rides_prop = mission
                    .world()
                    .borrow()
                    .objects
                    .get(g)
                    .and_then(|o| *o.vehicle)
                    .is_some_and(|v| game.scene.props.get(v).is_some());
                let seated_in_play = game.scene.riders.iter().any(|r| r.guid == Some(*g));
                talk_ready(rides_prop, seated_in_play)
            })
            .filter_map(|(g, at, _, reach)| {
                let person = game
                    .scene
                    .people
                    .npcs
                    .iter()
                    .find(|n| n.spawn == Some(g))
                    .map(|n| n.character.position);
                Some((g, person.or_else(|| at.map(Vec3::from))?, reach))
            })
            .collect()
    }

    /// Every context action on offer, for the log: its object, its
    /// prompt's text id and that text as shown, and where it stands (if
    /// known).
    pub fn context_list(&self) -> Vec<(u32, String, String, Option<Vec3>)> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        mission
            .context_actions()
            .into_iter()
            .map(|(g, at, id, _)| (g, mission.text(&id), id, at.map(Vec3::from)))
            .collect()
    }

    /// The flow's contracts on offer now (not its jobs), in the scripts'
    /// order, while none is active: what a player off a contract goes to a
    /// starter for.
    pub fn contracts_on_offer(&self) -> Vec<String> {
        match self.contracts() {
            Some(c) if c.active.is_empty() => c
                .offered
                .into_iter()
                .filter(|id| is_flow_contract(id))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The transit map the scripts have open ([`DIALOG_BOXES`]'
    /// `transit`), if any.
    pub fn transit_open(&self) -> Option<TransitOpen> {
        let State::Running(m) = &self.state else {
            return None;
        };
        let (seq, zones, more) = m
            .lua()
            .load(
                "local seq = __m2_transit_box \
                 local t = seq and (__m2_hud_callbacks or {})[seq] \
                 if type(t) ~= 'table' or type(t.transit) ~= 'table' then return end \
                 local m = rawget(_G, 'MrxTransit') \
                 local all = type(m) == 'table' and type(m._tLandingZones) == 'table' \
                   and m._tLandingZones or {} \
                 local out = {} \
                 for _, k in ipairs(t.transit.tZones) do \
                   local z, x, y, w = all[k], 0, 0, 0 \
                   if type(z) == 'table' and z.uLocation1 then \
                     x, y, w = Object.GetPosition(z.uLocation1) \
                   end \
                   table.insert(out, { x or 0, y or 0, w or 0 }) \
                 end \
                 return seq, out, t.transit.nMore",
            )
            .eval::<(Option<u64>, Option<Vec<[f32; 3]>>, Option<i64>)>()
            .ok()?;
        Some(TransitOpen {
            seq: seq?,
            zones: zones?.into_iter().map(Vec3::from).collect(),
            more,
        })
    }

    /// Where the scripts' object named `name` stands (a layer entity's
    /// own name, as `GunPickup`), if one is in their world.
    pub fn place_named(&self, name: &str) -> Option<Vec3> {
        let State::Running(m) = &self.state else {
            return None;
        };
        let w = m.world().borrow();
        w.objects
            .values()
            .find(|o| o.name.eq_ignore_ascii_case(name))
            .map(|o| Vec3::from(o.position))
    }

    /// Where the scripts' markers stand: on their targets.
    pub fn marked_places(&self) -> Vec<Vec3> {
        let State::Running(m) = &self.state else {
            return Vec::new();
        };
        let w = m.world().borrow();
        w.hud
            .markers
            .values()
            .filter_map(|m| m.target)
            .filter_map(|g| w.objects.get(&g))
            .map(|o| Vec3::from(o.position))
            .collect()
    }

    /// Has the scripts' movies (`01_AOA_J`, `02_AOB_J`) wait for the game:
    /// [`take_movie`](Self::take_movie) hands them out.
    pub fn with_movies(self, movies: bool) -> Self {
        Self { movies, ..self }
    }

    /// Starts the scripts from `save` rather than a new game, as loading
    /// the 360 does: she is put out of any seat ([`crate::game::Game::reset_for_load`]),
    /// then the scripts are handed their own save data
    /// ([`Mission::load_save`]): the contracts done and on offer, her PMC,
    /// the factions. A save without script data (from before it was kept)
    /// starts a new game with her cash and stock made up to the save's.
    pub fn with_save(mut self, save: Option<crate::save::SaveGame>) -> Self {
        if let Some(save) = save {
            self.set_save(save);
        }
        self
    }

    /// As [`with_save`](Self::with_save), for a link already made whose
    /// scripts have not started (a front end holding play until a game is
    /// chosen). Whether it was taken: once the scripts run it is too late,
    /// and the save is not taken.
    pub fn set_save(&mut self, save: crate::save::SaveGame) -> bool {
        if !matches!(self.state, State::Loading(_)) {
            return false;
        }
        self.saved = Some(Box::new(save));
        true
    }

    /// Ends the scripts' skip mode once the start has run, when the movies
    /// wait for the game (unless `--skip-mode-on`).
    pub fn with_skip_mode_off(self, end_skip: bool) -> Self {
        Self { end_skip, ..self }
    }

    /// Whether the player has subtitles on (the game's option).
    pub fn with_subtitles(self, subtitles: bool) -> Self {
        Self { subtitles, ..self }
    }

    /// The next movie the scripts are waiting on, if any, with its
    /// subtitles if it has them: once it has played,
    /// [`movie_done`](Self::movie_done).
    pub fn take_movie(&mut self) -> Option<(String, Option<Vec<m2_game::subtitles::Line>>)> {
        let State::Running(m) = &mut self.state else {
            return None;
        };
        let name = m.take_movie();
        let subtitles = name.as_ref().and_then(|_| m.movie_subtitles());
        let lines = m.take_log();
        self.write(lines);
        name.map(|n| (n, subtitles))
    }

    /// How black the scripts' fade has the screen, 0 to 1 (0 until they
    /// run).
    pub fn black(&self) -> f32 {
        match &self.state {
            State::Running(m) => m.black(),
            _ => 0.0,
        }
    }

    /// The game's English strings, once the scripts run.
    pub fn strings(&self) -> Option<&m2_assets::StringTable> {
        match &self.state {
            State::Running(m) => Some(m.strings()),
            _ => None,
        }
    }

    /// The movie [`take_movie`](Self::take_movie) gave is over.
    pub fn movie_done(&mut self) {
        if let State::Running(m) = &mut self.state {
            m.movie_done();
            let lines = m.take_log();
            self.write(lines);
        }
    }

    /// Tutorial lines name these keys (else the usual ones).
    pub fn with_keys(self, keys: crate::input::Bindings) -> Self {
        Self { keys, ..self }
    }

    fn write(&mut self, lines: impl IntoIterator<Item = String>) {
        if let Some(log) = &mut self.log {
            for line in lines {
                // Subtitles put up, or not to be had, in the console's log
                // too, for a play test.
                if is_subtitle_line(&line) {
                    eprintln!("mission: {}", line.trim_start());
                }
                let _ = writeln!(log, "{line}");
            }
            let _ = log.flush();
        }
    }

    /// The prompts of the hijack the scripts play on a vehicle of theirs
    /// ([`crate::ridehijack`]), while one is under way.
    pub fn hijack_prompts(&self) -> Option<Vec<m2_game::hijack::Minigame>> {
        let (Some(_), State::Running(m)) = (&self.hijack, &self.state) else {
            return None;
        };
        Some(RideHijack::prompts(m))
    }

    /// The calls such a hijack's scripts made to the HUD (the buttons it
    /// shows and hides) since the last time, its last ones after it too.
    pub fn take_gui_calls(&self) -> Vec<crate::hijack::GuiCall> {
        match &self.state {
            State::Running(m) => crate::hijack::take_gui_calls(m.lua()),
            _ => Vec::new(),
        }
    }

    /// The pad during that hijack: the buttons ([`m2_game::hijack::BUTTONS`]
    /// numbers) pressed since the last time, and those held.
    pub fn hijack_pad(&mut self, pressed: &[u32], held: &[u32]) {
        let (Some(h), State::Running(m)) = (&mut self.hijack, &mut self.state) else {
            return;
        };
        for &b in pressed {
            RideHijack::press(m, b);
        }
        h.hold(m, held);
    }

    /// Advances the scripts by `dt` seconds of play: tells them where the
    /// player is and who died, and carries out what they ask of the
    /// player.
    ///
    /// With the PDA open the world stands ([`Game::pda_pauses`]): what goes
    /// by its time gets none here, and the scripts' own clocks see to
    /// theirs ([`Mission::set_pda_paused`]).
    pub fn tick(&mut self, game: &mut Game, dt: f32) {
        let refused = match &self.state {
            State::Running(m) if game.support.pda => pda_refused(m.lua(), game.pda_paused),
            _ => false,
        };
        if refused != std::mem::replace(&mut game.pda_refused, refused) && refused {
            eprintln!("PDA: the scripts would not have it open now; play runs on");
        }
        let real_dt = dt;
        let (dt, world_step) = if game.pda_paused {
            (0.0, 0.0)
        } else {
            (dt, STEP)
        };
        static SAID: Every = Every::new(SAY_EVERY);
        if SAID.due()
            && let State::Running(m) = &self.state
        {
            let mut held = m.world().borrow().memory();
            let lua = m.lua().used_memory() as u64;
            held.push(Held::new("Lua", 1, lua));
            // Mostly kept for good, so its size as it was read stands.
            let data = DATA_READ.load(std::sync::atomic::Ordering::Relaxed);
            held.push(Held::new("game data as read", 1, data));
            memory::publish("the scripts", held);
        }
        game.in_hq = self.in_hq();
        // The markers drawn as models, as the scripts left them last tick.
        game.scene.marker_models = match &self.state {
            State::Running(m) => self.marker_models(&m.world().borrow()),
            _ => Vec::new(),
        };
        // The scripts' quality references, for the props' levels.
        if let State::Running(m) = &self.state {
            let w = m.world().borrow();
            game.scene
                .props
                .set_quality_holds(w.quality_refs.values().copied());
        }
        if let Some((_, _, age)) = &mut self.message {
            *age += dt;
        }
        if let Some(age) = &mut self.completed {
            *age += dt;
        }
        if let State::Loading(rx) = &self.state {
            match rx.try_recv() {
                Ok(Ok(data)) => self.begin(data, game),
                Ok(Err(e)) => self.fail(format!("could not read the scripts: {e}")),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.fail("script reader stopped".into()),
            }
            // Without the scripts, every state layer's people stand.
            if matches!(self.state, State::Failed(_)) {
                game.scene.people.state_layers = None;
            }
        }
        // The scripts take a save's data in as the world streams in: where
        // the story stands, and where she is, is logged once they have.
        if let Some(t) = &mut self.since_load {
            *t += dt;
            if *t >= LOAD_REPORT_SECONDS {
                self.since_load = None;
                if let Some(c) = self.contracts() {
                    let at = game.focus();
                    eprintln!(
                        "load: {LOAD_REPORT_SECONDS} s on, the scripts hold {c}; she is at ({:.0}, {:.0}, {:.0})",
                        at.x, at.y, at.z
                    );
                }
            }
        }
        let State::Running(mission) = &mut self.state else {
            return;
        };
        // Who can't wake yet: those whose models are still to come in.
        mission.world().borrow_mut().unready = game.scene.unready_guids();
        // `Graphics.Effect.CameraFade`'s constants, for the particles.
        if let Some(p) = game.scene.particles.as_mut() {
            let mut w = mission.world().borrow_mut();
            p.camera_fade = w.effects.camera_fade;
            // `Graphics.Effect.Terrain`'s calls, for the particles to start.
            p.terrain_asks.append(&mut w.effects.terrain);
        }
        // `Graphics.Camera.SetFocusParams` and `RestoreFocusParams` for the
        // first view: a new call starts the focus's blend, which runs on
        // every tick (0x824B8208).
        let ask = mission.world().borrow().effects.focus[0];
        if ask.calls != game.focus_calls {
            game.focus_calls = ask.calls;
            game.focus.ask(ask.params, ask.seconds);
            eprintln!(
                "camera: the scripts set the focus to {:?} over {} s",
                ask.params, ask.seconds
            );
        }
        // Through the binoculars or a scope the camera's own focus is the
        // binocular camera's (0x824BF700).
        game.binocular_rays();
        let own = game
            .binocular_lens_focus()
            .unwrap_or(m2_engine::camera_focus::OWN);
        game.focus.step(dt, own);
        // `Graphics.Camera.SetFovParams`, `SetNearFar` and their restores
        // for the first view: a new call starts that set's blend, and both
        // run on every tick (0x824B8208).
        {
            use m2_engine::projection::{FAR, FOV, NEAR};
            let (fov, near_far) = {
                let w = mission.world().borrow();
                (w.effects.fov[0], w.effects.near_far[0])
            };
            if fov.calls != game.camera_calls[0] {
                game.camera_calls[0] = fov.calls;
                game.fov_blend.ask(fov.params.map(|f| [f]), fov.seconds);
                eprintln!(
                    "camera: the scripts set the field of view to {:?} rad over {} s",
                    fov.params, fov.seconds
                );
            }
            if near_far.calls != game.camera_calls[1] {
                game.camera_calls[1] = near_far.calls;
                game.near_far_blend.ask(near_far.params, near_far.seconds);
                eprintln!(
                    "camera: the scripts set near and far to {:?} over {} s",
                    near_far.params, near_far.seconds
                );
            }
            game.fov_blend.step(dt, [FOV]);
            game.near_far_blend.step(dt, [NEAR, FAR]);
        }
        // The lines that started and stopped: the speaker's mouth flaps
        // while theirs plays, as the 360's voice manager has it
        // (0x822782D8, 0x82278440; [`m2_engine::face_expression`]).
        // The scripts' own expressions (`Animation.PlayFacialExpression`,
        // 0x82316078): the same table as the engine's, by the
        // expression's name; a name not in it does nothing (0x8241DF40).
        // The scripts' seat movement locks, once set (0x8233DAD8).
        if let Some(locks) = mission.world().borrow().sp.seat_movement_locks {
            game.seat_locks = locks;
        }
        let facial = std::mem::take(&mut mission.world().borrow_mut().sp.facial);
        for f in facial {
            let name = m2_assets::name_hash(&f.expression);
            if m2_engine::face_expression::expression(name).is_none()
                && name != m2_engine::face_expression::DISABLE_ALL
            {
                eprintln!(
                    "face: the scripts ask {:#x} for {:?}: no such expression",
                    f.character, f.expression
                );
                continue;
            }
            let face = if f.character == m2_game::mission::PLAYER {
                game.scene.player.as_mut().map(|p| &mut p.face)
            } else {
                game.scene
                    .people
                    .npcs
                    .iter_mut()
                    .find(|n| n.spawn == Some(f.character))
                    .map(|n| &mut n.face)
            };
            let Some(face) = face else { continue };
            eprintln!(
                "face: the scripts give {:#x} {:?} at {:.2} for {:.1} s",
                f.character, f.expression, f.a, f.b
            );
            if name == m2_engine::face_expression::DISABLE_ALL {
                face.disable_all();
            } else {
                face.play(name, f.a, f.b, [0.5, 0.25, 0.75, 0.5]);
            }
        }
        // The face sets the scripts mounted, on the rig of each
        // character's template (`Animation.BindFaceAnimSet`, 0x82315CF8:
        // the set goes on the rig asset, so everyone with it has it). The
        // hero is looked up as anyone is, by her own template
        // ([`face_template`]).
        let binds = std::mem::take(&mut mission.world().borrow_mut().sp.face_sets);
        for mut b in binds {
            b.template = face_template(b.template.take(), b.character, game.scene.hero);
            let templates = game.scene.world.as_ref().map(|w| &w.index.template_db);
            let rig = b
                .template
                .as_deref()
                .and_then(|t| templates.and_then(|db| db.face_actor(t)));
            match rig {
                Some(rig) if b.bind => self.faces.bind(rig, b.set),
                Some(rig) => self.faces.unbind(rig, b.set),
                None => {}
            }
            eprintln!(
                "facefx: {} set {:08x} {} {:#x} ({:?}, rig {})",
                if b.bind { "bind" } else { "unbind" },
                b.set,
                if b.bind { "to" } else { "from" },
                b.character,
                b.template,
                rig.map_or("none".to_owned(), |r| format!("{r:08x}"))
            );
        }
        // The lines that started and stopped. In the voice manager's
        // cinematic mode the 360 plays the speaker's face animation named
        // by the line (0x822782D8 posts the line's hash, 0x8241D270 finds
        // it in the sets mounted on their rig; [`m2_engine::lip_sync`]);
        // out of it their mouth flaps while it plays (`Flap`). In it, a
        // line with no face animation moves nothing ([`line_flaps`]).
        let cinematic = mission.world().borrow().vo.cinematic;
        let speeches = mission.world().borrow_mut().vo.take_speech();
        for speech in speeches {
            let (on, speaker, cue) = match speech {
                m2_game::vo::Speech::Started { speaker, cue, .. } => (true, speaker, cue),
                m2_game::vo::Speech::Stopped { speaker, cue, .. } => (false, speaker, cue),
            };
            let Some(guid) = speaker else { continue };
            let lip = if on && cinematic {
                let template = face_template(
                    mission
                        .world()
                        .borrow()
                        .objects
                        .get(&guid)
                        .map(|o| o.name.clone()),
                    guid,
                    game.scene.hero,
                );
                let templates = game.scene.world.as_ref().map(|w| &w.index.template_db);
                let rig = template
                    .as_deref()
                    .and_then(|t| templates.and_then(|db| db.face_actor(t)));
                let source = game.scene.source.as_mut();
                match (rig, source) {
                    (Some(rig), Some(source)) => {
                        let lip = self.faces.find(rig, cue, |h, ty| source.asset(h, ty).ok());
                        match &lip {
                            Some(l) => eprintln!(
                                "facefx: cue {cue:08x} anim {:08x} curves {} ({:.1} s, set {:08x}, rig {rig:08x}, speaker {guid:#x})",
                                m2_assets::name_hash(&l.animation().name),
                                l.curves(),
                                l.animation().seconds(),
                                l.set_hash
                            ),
                            None => eprintln!(
                                "facefx: cue {cue:08x} has no animation in the {} sets on rig {rig:08x} (speaker {guid:#x}): the mouth stays still",
                                self.faces.bound(rig).len()
                            ),
                        }
                        lip
                    }
                    _ => {
                        eprintln!(
                            "facefx: cue {cue:08x}: speaker {guid:#x} ({template:?}) has no face rig: the mouth stays still"
                        );
                        None
                    }
                }
            } else {
                None
            };
            let lips = lip.is_some();
            // Her own lines.
            if guid == m2_game::mission::PLAYER {
                if let Some(p) = game.scene.player.as_mut() {
                    eprintln!(
                        "face: she {} speaking (line {cue:08x})",
                        if on { "starts" } else { "stops" }
                    );
                    if let Some((_, rig)) = &mut p.model
                        && (lips || !on)
                    {
                        rig.lip = lip;
                    }
                    if line_flaps(cinematic) {
                        p.speak(on);
                    }
                }
                continue;
            }
            match game
                .scene
                .people
                .npcs
                .iter_mut()
                .find(|n| n.spawn == Some(guid))
            {
                Some(n) => {
                    eprintln!(
                        "face: {guid:#x} {} speaking (line {cue:08x})",
                        if on { "starts" } else { "stops" }
                    );
                    if lips || !on {
                        n.rig.lip = lip;
                    }
                    if line_flaps(cinematic) {
                        n.speak(on);
                    }
                }
                None if on => {
                    eprintln!("face: line {cue:08x}'s speaker {guid:#x} is no person here")
                }
                None => {}
            }
        }
        let focus = game.focus();
        let mut lap = crate::spans::Lap::new();
        // The music region she is in: the free-play score follows it.
        if let Some(world) = &game.scene.world {
            let region =
                m2_engine::sound_regions::music_at(&world.index.sound_regions, focus.x, focus.z);
            let entity = region.map(|r| r.entity);
            if self.music_region != Some(entity) {
                self.music_region = Some(entity);
                mission.music_region(region.and_then(|r| r.faction));
                eprintln!(
                    "music: region {} at ({:.0}, {:.0}), score {}",
                    region.map_or("none", |r| r.name.as_str()),
                    focus.x,
                    focus.z,
                    mission.music_faction()
                );
            }
        }
        lap.mark("scripts: music");
        // Deliveries fly on; the scripts hear of each load let go (but the
        // pursuits' helicopters', [`crate::reinforce`]).
        let scene = &mut game.scene;
        if let Some(world) = &mut scene.world {
            // The scripts' drop zone tests, a think a frame each
            // ([`crate::drop_zones`]).
            let tests = {
                let mut w = mission.world().borrow_mut();
                w.search_drop_zones();
                w.drop_tests()
            };
            let ended = self.drop_zones.step(
                &tests,
                &mut crate::drop_zones::Ground {
                    physics: &world.physics,
                    index: &world.index,
                },
            );
            for (id, found, at) in ended {
                // A failed test: what the first ray down over its point
                // meets (0x822CD9F8; a test fails at once when that lies
                // over 2 m off the point's height), to tell a smoke under
                // cover from a spot with no room.
                let over = if found {
                    String::new()
                } else {
                    tests
                        .iter()
                        .find(|(t, _, _)| *t == id)
                        .map(|(_, p, _)| {
                            let top = Vec3::new(p[0], 1000.0, p[2]);
                            match world.physics.cast_ray_keyed(top, Vec3::NEG_Y, 2000.0) {
                                Some((d, _, key)) => format!(
                                    "; its point [{:.1}, {:.1}, {:.1}], first met {:.1} up on {}",
                                    p[0],
                                    p[1],
                                    p[2],
                                    top.y - d - p[1],
                                    crate::static_name(world, key)
                                ),
                                None => String::new(),
                            }
                        })
                        .unwrap_or_default()
                };
                eprintln!(
                    "drop zone: test {id} {} at ({:.1}, {:.1}, {:.1}){over}",
                    if found { "found" } else { "failed" },
                    at[0],
                    at[1],
                    at[2]
                );
                mission.world().borrow_mut().answer_drop_test(id, found, at);
            }
            if scene
                .flights
                .index
                .as_ref()
                .is_none_or(|i| !std::sync::Arc::ptr_eq(i, &world.index))
            {
                scene.flights.index = Some(world.index.clone());
            }
            for g in scene.flights.sought() {
                let place = mission
                    .world()
                    .borrow()
                    .objects
                    .get(&g)
                    .filter(|o| o.alive)
                    .map(|o| (Vec3::from(*o.position), object_turn(o)));
                scene.flights.lies(g, place);
            }
            let releases = scene
                .flights
                .step(dt, &mut world.physics, &mut scene.vehicles, focus);
            for r in releases {
                for &g in &r.dropped {
                    self.vehicles.landing.insert(g, mission.now() + LANDING);
                }
                r.tell(mission);
                self.vehicles.dropped.extend(r.dropped);
                self.counts.arrived += u32::from(r.done);
            }
            for (g, copter) in scene.flights.take_taken() {
                mission.set_winched(g, Some(copter));
            }
            scene.flights.tell_slipped(mission);
            for (pilot, done) in scene.flights.take_picked() {
                mission.goal_ended(pilot, done);
            }
            for (pilot, home) in scene.flights.take_home() {
                eprintln!("delivery: {pilot} flies out of sight on its way home");
                mission.arrived(pilot, home.to_array());
            }
        }
        lap.mark("scripts: deliveries");
        // A crate she broke open is destroyed for the scripts too (what
        // it held, it leaves of itself: no script spawns it).
        for (g, at) in scene.flights.take_broken() {
            let none = Templates::default();
            let templates = scene.world.as_ref().map_or(&none, |w| &w.index.template_db);
            let left: Vec<String> = scene
                .flights
                .pickups()
                .iter()
                .filter(|p| p.from == g)
                .map(|p| {
                    // A weapon comes with its rounds; ammunition gives by
                    // its records, to what she carries when she comes.
                    let giving = match p.what.gives {
                        Some((w, n)) => format!("{n} rounds for her {w:?}"),
                        None => format!(
                            "{} (for her now {:?})",
                            records(templates, p.what.template),
                            refill(templates, &game.combat, &p.what)
                        ),
                    };
                    format!(
                        "{} ({:#x}), model {}, giving {giving}",
                        templates.by_id(p.what.template).map_or("?", |t| t.0),
                        p.what.template,
                        p.what.model.map_or("none".into(), |m| format!("{m:08x}")),
                    )
                })
                .collect();
            eprintln!(
                "mission: crate {g:#x} broken open at {at:.1}: it leaves {}",
                if left.is_empty() {
                    "nothing".to_owned()
                } else {
                    left.join("; ")
                }
            );
            mission.kill(g);
        }
        lap.mark("scripts: crates");
        // People the scripts sent somewhere got there, and she got where
        // they sent her: their goals are done.
        for (spawn, at) in game.scene.people.take_route_ends() {
            if !self.vehicles.orders.way_ended(spawn) {
                mission.arrived(spawn, at.to_array());
            }
        }
        // Vehicles the scripts sent along a path drove it to its end, or
        // gave up past the goal's `Timeout` ([`crate::paths`]).
        let flown = game.gunships.take_ended();
        for (by, done) in game.paths.take_ended().into_iter().chain(flown) {
            mission.goal_ended(by, done);
        }
        // The orders they have besides ([`crate::orders`]).
        let mut orders = std::mem::take(&mut self.vehicles.orders);
        let ended = orders.step(game, mission, &mut self.vehicles, dt);
        self.vehicles.orders = orders;
        for (who, done) in ended {
            mission.goal_ended(who, done);
        }
        for who in std::mem::take(&mut self.vehicles.refused) {
            mission.goal_ended(who, false);
        }
        // Those with a `Follow` role on her (0x822D12A8): they give it up
        // past its `MaxDistance` (or when she is gone), get into her
        // vehicle and out of it when she is on foot.
        let her = game.scene.player.as_ref().map(|p| {
            let at = p
                .driving
                .and_then(|i| game.scene.vehicles.get(i)?.id)
                .zip(game.scene.world.as_ref())
                .and_then(|(id, w)| w.physics.vehicle_transform(id))
                .map_or(p.character.position, |m| m.w_axis.truncate());
            (at, p.driving.is_some())
        });
        for (guid, step) in game.scene.people.follow_steps(her) {
            let at = her.map_or(Vec3::ZERO, |h| h.0);
            match step {
                FollowStep::End(why) => {
                    eprintln!("people: {guid:08x} gives up following her: {why}");
                    game.scene.people.follow(guid, None, None);
                    mission.role_ended(guid, why);
                }
                FollowStep::GetIn | FollowStep::GetOut(_) => {
                    let entering = step == FollowStep::GetIn;
                    if let Some(world) = &mut game.scene.world
                        && game
                            .scene
                            .people
                            .board(&mut world.physics, guid, entering, at)
                    {
                        eprintln!(
                            "people: {guid:08x} {} her vehicle, following her",
                            if entering { "gets into" } else { "gets out of" }
                        );
                        if !entering
                            && !is_spawn(world, guid)
                            && let Some((template, model)) =
                                scripted_person(mission, &world.index.template_db, guid)
                        {
                            game.scene.people.bring_scripted(guid, &template, model, at);
                        }
                    }
                }
                FollowStep::Stay | FollowStep::MoveTo(_) => {}
            }
        }
        if let Some((to, at)) = self.vehicles.player_goal
            && game.scene.player.as_ref().is_some_and(|p| {
                p.driving.is_none() && p.character.position.distance(at) < GOAL_REACH
            })
        {
            self.vehicles.player_goal = None;
            eprintln!("mission: she got to {to:#x}, where the scripts sent her");
            mission.arrived(PLAYER, at.to_array());
        }
        // Skipped to a later contract: the world opened at the first
        // contract's start, but the scripts' new game spawns her where
        // they name (the contract's start, or by the PMC's offices); there
        // once that point has loaded.
        if self.spawn_tries > 0 {
            self.spawn_tries -= 1;
            if let Some((name, at)) = spawn_point(mission)
                && let Some(p) = game.scene.player.as_mut()
            {
                self.spawn_tries = 0;
                if p.character.position.distance(at) > SPAWN_NEAR {
                    p.drop_at(at);
                    game.placements = game.placements.wrapping_add(1);
                    p.driving = None;
                    p.chase_target = None;
                    eprintln!("mission: she starts at the scripts' spawn point {name} ({at:.1})");
                }
            }
        }
        // The job she follows, tracked: put near its nearest target once
        // (`--job-near`, a test shortcut past the drive there).
        if let Some(job) = &mut self.job
            && let Some((name, at)) = job.start_near(mission, game.focus())
            && let Some(p) = game.scene.player.as_mut()
        {
            p.drop_at(at);
            p.driving = None;
            p.chase_target = None;
            eprintln!("jobs: test shortcut: she starts at {at:.1}, near {name}");
        }
        // The vehicle she was seated in never came: ashore instead.
        if self.vehicles.boarding > 0 {
            self.vehicles.boarding -= 1;
            if self.vehicles.boarding == 0
                && let Some(g) = self.vehicles.reenter.take()
            {
                eprintln!("mission: {g:#x} to seat her in did not load: she goes ashore");
                self.ashore = ASHORE_TRIES;
            }
        }
        if self.ashore > 0 && game.scene.player.as_ref().is_some_and(|p| p.landed) {
            self.ashore -= 1;
            // Thousands of rays a look: twice a second is plenty.
            if self.ashore.is_multiple_of(30) && go_ashore(game, &[]).is_some() {
                self.ashore = 0;
            }
        }
        // The last step's, still there while the PDA has the world stand.
        if !game.pda_paused {
            self.blasts.extend(game.combat.explosions());
        }
        lap.mark("scripts: blasts");
        // The support's steps (the satellite's, the PDA's), posted as the
        // game's interface posts them, for the scripts waiting on them
        // (the first contract's).
        for &name in &game.support.posts {
            let waiting = mission
                .awaited_posts()
                .iter()
                .filter(|n| n.as_str() == name)
                .count();
            eprintln!("mission: posted {name:?}, {waiting} script events waiting for it");
            match name {
                support::PDA_OPEN => mission.post_net_event(name, true),
                // `MrxGuiPda` posts its closing with its owner too.
                support::PDA_CLOSE => mission.post_net_event(name, true),
                _ => mission.post(name),
            }
        }
        if let Some([x, z]) = game.support.beacon.take() {
            let waiting = mission
                .awaited_posts()
                .iter()
                .filter(|n| n.as_str() == support::GPS_BEACON_SET)
                .count();
            eprintln!(
                "mission: posted {:?} at [{x:.0}, {z:.0}], {waiting} script events waiting for it",
                support::GPS_BEACON_SET
            );
            mission.post_numbers(
                support::GPS_BEACON_SET,
                &[("nX", f64::from(x)), ("nY", f64::from(z))],
            );
        }
        // And the sounds the interface cues with them (the timing wheel's
        // beeps, its correct and failed presses).
        self.sounds
            .extend(game.support.cues.iter().map(|&c| (c.to_owned(), false)));
        lap.mark("scripts: posts");
        // The scripts' context actions (the HQ's exits, a starter's talk):
        // the one she stands at is offered, and taken with the use key.
        if let Some(g) = game.context_taken.take() {
            if game.aboard == Some(g) {
                leave_ride(game, mission, g);
            } else if rides(game, mission).iter().any(|r| r.0 == g) {
                // One with an action hijack in the data is hijacked
                // ([`crate::ridehijack`]), else boarded.
                match ridehijack::entrance(game, mission, g)
                    .and_then(|(t, e)| RideHijack::start(mission, g, &t, &e))
                {
                    Some(h) => {
                        game.input_locked = true;
                        self.hijack = Some(h);
                    }
                    None => board_ride(game, mission, g),
                }
            } else {
                let text = mission.context_text(g).unwrap_or_default();
                mission.take_context_action(g);
                // The verify objective's prompts no script answers: the engine
                // subdues a knocked-down target, and picks a subdued one up
                // (from the scripts: `MrxTaskObjectiveVerify` offers them and
                // waits on the states; who acts on them is inferred).
                if let Some(n) = game
                    .scene
                    .people
                    .npcs
                    .iter_mut()
                    .find(|n| n.spawn == Some(g))
                {
                    // The subdue lasts her `SubdueAttacker` clip, she faces
                    // them from 1 m (`Subdue_Start` 0x8225BE88), and only
                    // one lying down, by her with no one on her shoulder.
                    let lying = n
                        .down
                        .is_some_and(|d| matches!(d, crate::npc::Down::Knocked(_)));
                    let free = game
                        .scene
                        .player
                        .as_ref()
                        .is_some_and(|p| !p.carrying && p.driving.is_none());
                    if text.eq_ignore_ascii_case("[ContextAction.Subdue]") && lying && free {
                        let at = n.character.position;
                        let seconds = game.scene.player.as_mut().and_then(|p| p.start_subdue(at));
                        n.subdue(seconds);
                        eprintln!(
                            "mission: she subdues {g:#x} ({})",
                            seconds.map_or("no clip".to_owned(), |s| format!("{s:.2} s clip"))
                        );
                    } else if text.eq_ignore_ascii_case("[ContextAction.Carry]") && n.carry(true) {
                        eprintln!("mission: she picks {g:#x} up");
                        // `Carrying` `Pickup`: a driven action.
                        if let Some(p) = game.scene.player.as_mut() {
                            let clip = p.moves.carry_pickup;
                            p.start_driven(clip, false);
                        }
                    }
                }
            }
        }
        lap.mark("scripts: context taken");
        // Whom she carries is linked to her skeleton root with no offset
        // (`Carry_Start` 0x8225C248 -> `HumanPair_Attach` 0x8225BCC8, key
        // 0xCBC1EB51): placed where she is, facing as she does, their
        // `Carried` clips putting them on her shoulder, by her carry gait
        // (her `CarryMove*`). Inferred: her root is where she stands.
        if let Some(p) = game.scene.player.as_ref() {
            let (at, facing) = (p.character.position, p.facing);
            let moved = Vec3::new(p.character.velocity.x, 0.0, p.character.velocity.z).length();
            let gait = m2_engine::blend::carry_gait(p.carry_paces, moved);
            for n in game
                .scene
                .people
                .npcs
                .iter_mut()
                .filter(|n| n.down == Some(crate::npc::Down::Carried))
            {
                n.character.position = at;
                n.facing = facing;
                n.carried_gait = gait;
            }
        }
        // Stowing the prisoner she carries (the verify objective's HVT): the
        // use key at a vehicle's entrance with a free seat (`StowHvt`, from
        // the 360 code: `Player_PickUseAction` 0x82432F68, `Player_OnFootUse`
        // 0x824333E0) seats them there, the seat event the objective waits
        // on (`ObjectInSeat { target, "ExtractionHelicopter", "a", "e" }`),
        // and they leave with it. Not ported: a prisoner riding any other
        // vehicle (they are seated in it for the scripts, and no longer drawn).
        if let Some((i, _seat)) = game.stow.take()
            && let Some(k) = game
                .scene
                .people
                .npcs
                .iter()
                .position(|n| n.down == Some(crate::npc::Down::Carried))
            && let Some(g) = game.scene.people.npcs[k].spawn
            && let Some(heli) = game.scene.vehicles.get(i).and_then(|v| v.guid)
        {
            eprintln!("mission: she stows {g:#x} in {heli:#x}");
            game.scene.people.npcs.remove(k);
            // Gone with it: their spawn places nobody again.
            game.scene.people.killed.insert(g);
            mission.set_human_state(g, "InVehicle.Subdued");
            self.states.insert(g, "InVehicle.Subdued");
            mission.seat_in(g, heli);
        }
        lap.mark("scripts: carry");
        // Keyed actions run out: `HumanActionComplete` fires. Hers with a
        // clip ends on the driver's `Complete`, as her clip played once
        // reaches its end (0x82420A00); or, inferred, once something else
        // has taken over her body.
        let her_clip = game
            .scene
            .player
            .as_mut()
            .and_then(|p| p.model.as_mut())
            .map(|(_, rig)| {
                (
                    std::mem::take(&mut rig.completed),
                    rig.animator.current().map(|c| c.0),
                )
            });
        for a in &mut game.actions {
            if a.2.is_infinite() {
                if let (Some((done, playing)), Some(clip)) = (her_clip, game.action_clip) {
                    if done || playing != Some(clip) {
                        a.2 = 0.0;
                    }
                } else {
                    a.2 = 0.0;
                }
            } else {
                a.2 -= dt;
            }
        }
        let (done, left): (Vec<_>, Vec<_>) = std::mem::take(&mut game.actions)
            .into_iter()
            .partition(|a| a.2 <= 0.0);
        game.actions = left;
        for (g, action, _) in done {
            eprintln!("mission: {g:#x}'s {action} ends");
            mission.action_finished(g);
        }
        // Whom she carries, for `Human.IsCarrying`.
        let carried = game
            .scene
            .people
            .npcs
            .iter()
            .find(|n| n.down == Some(crate::npc::Down::Carried))
            .and_then(|n| n.spawn);
        mission.set_carrying(PLAYER, carried);
        let carrying = game
            .scene
            .people
            .npcs
            .iter()
            .any(|n| n.down == Some(crate::npc::Down::Carried));
        if let Some(p) = game.scene.player.as_mut() {
            p.carrying = carrying;
        }
        lap.mark("scripts: actions");
        // Civilians worn down to a casualty (0x822D9990): the faction
        // manager's `ResolveCivCasualty(target, cause, killer)`, as the
        // engine calls it; the script charges the player's casualties
        // (`ChargeCivCasualty`: the collateral penalty, its cash, the
        // `CollateralDamage` event, the tutorial and the heroes' lines).
        // The engine pushes two nils and then the damage's attacker
        // (0x822D9990, 0x822F1FB0); the script reads only the third, and
        // only whether it is a player's character. So it is her handle
        // when the hit was hers, else nil, which charges nothing
        // ([`resolve_civ_casualty`]).
        {
            let civ = m2_assets::name_hash("Civ");
            let human = m2_assets::name_hash("Human");
            let w = mission.world().borrow();
            for n in &mut game.scene.people.npcs {
                if n.civ_label.is_none()
                    && let Some(o) = n.spawn.and_then(|g| w.objects.get(&g))
                {
                    // Only a person's object answers: a spawner's person
                    // stands on the spawner's own (MERCS2-DEV,
                    // 2026-12-18, PR 1654: those have neither `Civ` nor
                    // `Human`), and so read as no civilian.
                    let labels = o.all_labels();
                    if labels.contains(&civ) {
                        n.civ_label = Some(true);
                    } else if labels.contains(&human) {
                        n.civ_label = Some(false);
                    }
                }
            }
        }
        for c in game.scene.people.take_casualties() {
            eprintln!("{}", tell_casualty(mission, &c));
        }
        // The placed people's human states, as they change, for the
        // scripts' `HumanStateTransition` events.
        for n in &game.scene.people.npcs {
            let Some(g) = n.spawn else { continue };
            let state = n.human_state();
            if self.states.get(&g).copied().unwrap_or("Upright.Idle") != state {
                self.states.insert(g, state);
                mission.set_human_state(g, state);
            }
        }
        // What the clips the scripts hold people in met: their events
        // (a briefing frame's start and end) and their voice lines.
        for (g, met) in game.raw.take_met() {
            match met {
                crate::raw::Met::Event(e) => {
                    eprintln!("raw-clip: {g:#x} meets {e}");
                    mission.animation_event(g, &e);
                }
                crate::raw::Met::Line(cue) => mission.clip_line(g, &cue),
            }
        }
        lap.mark("scripts: states");
        // Her deeds, as each witness of the victim's faction tallied them
        // ([`crate::npc::People::witness`], 0x822DEFC0); then the AI
        // manager's reporter slots pick at most one reporter a faction,
        // the best scorer near her by his own tally, a faction waiting
        // 120 s from the start of its last report
        // ([`m2_engine::reporters`], 0x822F7158).
        let deeds = vehicle_deeds(game);
        tell_object_deeds(game, mission, deeds);
        game.scene.people.witness();
        for inf in game.scene.people.take_infractions() {
            eprintln!(
                "mission: {} against {}: {} witness(es) tally it",
                inf.kind().name(),
                crate::npc::faction_label(inf.faction),
                inf.witnesses
            );
        }
        {
            use m2_engine::reporters::{Candidate, NEAR_FLAT, NEAR_HEIGHT, ReportEvent};
            let (config, delays) = {
                let mut w = mission.world().borrow_mut();
                (w.reports.init, std::mem::take(&mut w.reports.delays))
            };
            let c = &mut game.report_slots.config;
            if let Some(n) = config.0 {
                c.simultaneous = n.max(0) as usize;
            }
            if let Some(t) = config.1 {
                c.loss_threshold = t;
            }
            if let Some(p) = config.2 {
                c.goal_priority = p;
            }
            for (g, s) in delays {
                game.report_slots.set_delay(g, s);
            }
            let her = game.scene.player.as_ref().map(|p| p.character.position);
            let reporting: HashSet<u32> = game.reporters.iter().map(|r| r.0).collect();
            let candidates: Vec<Candidate> = game
                .scene
                .people
                .npcs
                .iter()
                .filter(|n| n.alive)
                .filter_map(|n| {
                    let f = n.faction.filter(|&f| f != "Vza")?;
                    let who = n.spawn.filter(|g| !reporting.contains(g))?;
                    let total = n.tally.total();
                    let near = her.is_some_and(|h| {
                        let d = n.character.position - h;
                        d.with_y(0.0).length() <= NEAR_FLAT && d.y.abs() <= NEAR_HEIGHT
                    });
                    Some(Candidate {
                        who,
                        faction: m2_assets::name_hash(f),
                        near,
                        priority: n.goals.top().map_or(0.0, |g| g.priority),
                        total,
                    })
                })
                .collect();
            let npcs = &game.scene.people.npcs;
            let fit = |g: u32| npcs.iter().any(|n| n.spawn == Some(g) && n.alive);
            let events = game.report_slots.update(dt, fit, &candidates);
            for e in events {
                match e {
                    ReportEvent::Start { who, .. } => {
                        let Some((f, tally)) = game
                            .scene
                            .people
                            .npcs
                            .iter()
                            .find(|n| n.spawn == Some(who))
                            .and_then(|n| Some((n.faction?, n.tally)))
                        else {
                            continue;
                        };
                        let label = crate::npc::faction_label(f);
                        if mission.begin_report(who, tally) {
                            eprintln!(
                                "mission: {who:#x} of {label} reports her: {} deed(s), total {:.2}",
                                tally.deeds(),
                                tally.total()
                            );
                            game.reporters.push((who, f, 0.0));
                        } else {
                            eprintln!("mission: {who:#x} of {label} was turned down as a reporter");
                            game.report_slots.end(who);
                        }
                    }
                    ReportEvent::Lost { who } => {
                        eprintln!("mission: reporter {who:#x} was stopped before he reported");
                        mission.stop_report(who);
                        game.reporters.retain(|r| r.0 != who);
                    }
                }
            }
        }
        lap.mark("scripts: infractions");
        // Her vehicle disguise ([`crate::disguise`]): the faction of the
        // vehicle she rides, as the scripts have it; the faction's
        // soldiers take her for one of theirs while it holds, and the
        // scripts and the HUD's gauge hear how it stands.
        for g in game.take_sunk() {
            mission.vehicle_sinking(g);
        }
        let honks = game.take_honks();
        if honks > 0 {
            mission.honk();
            eprintln!(
                "horn: she honks; the faction gates hear her for {} s",
                m2_game::api::HONK_HEARD
            );
            call_allies(game, mission, self.vehicles.riding);
        }
        let riding = game.scene.player.as_ref().and_then(|p| p.driving);
        let faction = riding.and_then(|_| vehicle_faction(mission));
        self.vehicle_faction = faction;
        let her = game.scene.player.as_ref().map(|p| p.character.position);
        let car = riding.and_then(|i| game.scene.vehicles.get(i));
        let scale = car.and_then(|v| v.spec.tuning.disguise);
        // Shots from her vehicle since the last tick (0x822FA410).
        let shots = car.map(|v| v.fired + v.mg_fired);
        let fired = match (riding, shots, game.disguise_shots) {
            (Some(i), Some(n), Some((j, before))) => i == j && n > before,
            _ => false,
        };
        game.disguise_shots = riding.zip(shots);
        // Soldiers whose fresh, seen record of her is within the radius
        // (0x822DF988), by their spawn's guid.
        let radius = scale.unwrap_or_default().radius;
        let watchers: Vec<(u32, f32)> = match (faction, her) {
            (Some(_), Some(_)) => game
                .scene
                .people
                .npcs
                .iter()
                .filter(|n| n.alive)
                .filter_map(|n| {
                    let rec = n.senses.get(crate::npc::HER)?;
                    m2_engine::ai_sense::feeds_disguise(rec, &n.disguise_gate(), radius)
                        .then_some((n.spawn?, rec.distance))
                })
                .collect(),
            _ => Vec::new(),
        };
        let enabled = mission.world().borrow().vehicle_disguise;
        // The vehicle she rides hit someone, anyone, for at least 1: the
        // 360 gives away the disguise of every player riding it
        // (0x824203F0 → 0x82445938 → 0x824457F8).
        let ran_over = riding.is_some_and(|i| game.vehicles_hit_someone.contains(&i));
        game.vehicles_hit_someone.clear();
        let (state, events) = game.disguise.update(
            crate::disguise::Tick {
                enabled,
                vehicle: riding,
                faction,
                scale,
                honks,
                ai_rider: !game.scene.people.aboard().is_empty(),
                hit: ran_over,
                fired,
                watchers,
            },
            dt,
        );
        mission.world().borrow_mut().disguise = state;
        let player = mission.world().borrow().player;
        for e in events {
            let told = match e {
                m2_engine::vehicle_disguise::DisguiseEvent::Changed(on) => {
                    eprintln!("disguise: {}", if on { "disguised" } else { "undisguised" });
                    m2_game::vehicle_state::disguise_changed(mission.lua(), mission.world(), on)
                }
                m2_engine::vehicle_disguise::DisguiseEvent::Watcher { who, came } => {
                    m2_game::api::investigator(mission.lua(), player, who, came)
                }
                m2_engine::vehicle_disguise::DisguiseEvent::LookAgain => Ok(()),
            };
            if let Err(e) = told {
                eprintln!("disguise: script callback failed: {e}");
            }
        }
        game.scene.people.set_disguise(game.disguise.holds());
        // Reporters: each gets through (state 1) at the next planner pass
        // after his report goal starts (`AiState_Report_Begin` 0x822C5078;
        // inferred: the next tick); the faction manager's own timer
        // finishes his report.
        let mut through = Vec::new();
        for &(g, _, _) in &game.reporters {
            if let Some(n) = game.scene.people.npcs.iter().find(|n| n.spawn == Some(g)) {
                mission.update_report_tally(g, n.tally);
            }
        }
        for (g, _, t) in &mut game.reporters {
            let before = *t;
            *t += dt;
            if before == 0.0 {
                through.push(*g);
            }
        }
        for g in through {
            eprintln!("mission: reporter {g:#x} got through");
            mission.report_through(g);
        }
        for (g, done) in mission.take_report_ends() {
            // `Report.Completed` clears the tallies of his whole faction
            // (0x822F6E18), so the same deeds are not reported twice.
            let faction = game
                .reporters
                .iter()
                .find(|r| r.0 == g)
                .map(|r| r.1)
                .or_else(|| {
                    let npcs = &game.scene.people.npcs;
                    npcs.iter()
                        .find(|n| n.spawn == Some(g))
                        .and_then(|n| n.faction)
                });
            if done && let Some(f) = faction {
                let mut cleared = 0;
                for n in game.scene.people.npcs.iter_mut() {
                    if n.faction == Some(f) && n.tally.deeds() > 0 {
                        n.tally.clear();
                        cleared += 1;
                    }
                }
                eprintln!(
                    "mission: {} reported: {cleared} tallies of theirs cleared",
                    crate::npc::faction_label(f)
                );
            }
            game.reporters.retain(|r| r.0 != g);
            game.report_slots.end(g);
            eprintln!(
                "mission: the faction manager is done with reporter {g:#x} (reported: {done})"
            );
        }
        // The radios near her play over the score, from where they stand.
        if let Some(cue) = self.radio.update(game, mission, dt) {
            self.music = Some(cue);
            self.music_at = self.radio.playing.as_ref().map(|r| (r.2, r.3));
        }
        // A pursuit brings its army's helicopter with soldiers.
        if self.squads.is_none()
            && let Some(world) = &game.scene.world
        {
            let w = mission.world().borrow();
            let squads = crate::reinforce::squads(
                &w.template_passengers,
                &w.template_drivers,
                &world.index.template_db,
            );
            let mut names: Vec<String> = squads
                .iter()
                .map(|(f, s)| format!("{f} {} ({} soldiers)", s.template, s.soldiers.len()))
                .collect();
            names.sort();
            eprintln!("reinforcements: pursuit helicopters {names:?}");
            self.squads = Some(squads);
        }
        if self.pursuit_counts.is_none()
            && let Some(source) = game.scene.source.as_mut()
        {
            use m2_assets::animation_table::{ANIMATION_TABLE_TYPE, AnimationTable};
            let counts = source
                .asset(crate::reinforce::COUNTS_TABLE, ANIMATION_TABLE_TYPE)
                .ok()
                .and_then(|a| AnimationTable::parse(&a).ok())
                .map(|t| crate::reinforce::Counts::of(&t))
                .unwrap_or_default();
            if counts.is_empty() {
                eprintln!("reinforcements: no pursuit counts table: no helicopters are sent");
            } else {
                eprintln!("reinforcements: pursuit counts for {} rows", counts.len());
            }
            self.pursuit_counts = Some(counts);
        }
        if self.pursuit_lists.is_none()
            && let (Some(source), Some(world)) = (game.scene.source.as_mut(), &game.scene.world)
        {
            use m2_assets::animation_table::{ANIMATION_TABLE_TYPE, AnimationTable};
            let names: HashMap<u32, String> = world
                .index
                .template_db
                .names
                .values()
                .map(|n| (m2_assets::name_hash(n), n.clone()))
                .collect();
            let mut seed: u32 = 0x2545_f491;
            let lists = crate::gunships::Lists::build(
                |h| {
                    source
                        .asset(h, ANIMATION_TABLE_TYPE)
                        .ok()
                        .and_then(|a| AnimationTable::parse(&a).ok())
                },
                &names,
                || {
                    seed = seed.wrapping_mul(0x0019_660d).wrapping_add(0x3c6e_f35f);
                    (seed >> 8) as f32 / (1u32 << 24) as f32
                },
            );
            eprintln!(
                "gunships: pursuit lists {}",
                if lists.is_empty() { "missing" } else { "read" }
            );
            self.pursuit_lists = Some(lists);
        }
        if let (Some(squads), Some(counts), Some(her)) = (
            &self.squads,
            &self.pursuit_counts,
            game.scene.player.as_ref().map(|p| p.character.position),
        ) {
            // The engine's pursuit, and the helicopters it wants out for
            // where she is.
            let mut clock = mission.world().borrow().pursuit.clock;
            let mut faction = clock.faction.filter(|_| clock.active).and_then(|g| {
                let w = mission.world().borrow();
                crate::npc::faction_by_label(w.template_name(g)?)
            });
            // What the scripts hold back (0x822371F8 reads the flags of
            // `RestrictAllPursuit`, `RestrictPursuitFaction` and
            // `RestrictPursuitType`): by the kind's index (Human, Car,
            // Tank, Boat, Helicopter).
            let sends = {
                let w = mission.world().borrow();
                let restrict = w.pursuit.restrict;
                let index = clock
                    .faction
                    .and_then(|g| w.template_name(g))
                    .and_then(m2_game::api::pursuit_faction);
                move |kind: usize| restrict.sends(index, kind)
            };
            // For a test run: `M2_TEST_PURSUIT=<faction label>,<level 0-2>`
            // keeps that faction's pursuit on (`VZ,0`).
            if let Ok(test) = std::env::var("M2_TEST_PURSUIT")
                && let Some((label, level)) = test.split_once(',')
                && let Some(f) = crate::npc::faction_by_label(label)
            {
                faction = Some(f);
                let level = level.split(',').next().unwrap_or(level);
                clock.level = level.trim().parse().unwrap_or(0);
            }
            // A custom pursuit sends from its own lists and counts, by her
            // state alone ([`m2_game::api::CustomPursuit`], 0x822371F8):
            // its lists shuffled when it starts.
            let custom = clock
                .custom
                .then(|| {
                    let w = mission.world().borrow();
                    w.pursuit
                        .custom
                        .clone()
                        .map(|c| (w.pursuit.custom_serial, c))
                })
                .flatten();
            match &custom {
                Some((serial, c)) => {
                    if self
                        .custom_lists
                        .as_ref()
                        .is_none_or(|l| l.serial != *serial)
                    {
                        let mut seed = game.pursuers.random();
                        self.custom_lists =
                            Some(crate::reinforce::CustomLists::new(*serial, c, || {
                                seed = (seed * 7919.17 + 0.123).fract();
                                seed
                            }));
                        eprintln!(
                            "pursuit: custom lists ({} templates) for {:?}",
                            c.lists.iter().flatten().map(Vec::len).sum::<usize>(),
                            faction
                        );
                    }
                }
                None => self.custom_lists = None,
            }
            let custom = custom.map(|(_, c)| c);
            // How many of a kind (its table name and index) are wanted out.
            let want = |f: &str, standing: crate::reinforce::Standing, name: &str, index: usize| {
                match &custom {
                    Some(c) => c.wanted(standing.index(), index),
                    None => counts.units(f, standing, name, clock.level.max(0) as usize),
                }
            };
            let wanted = faction.map(|f| {
                let standing = pursuit_standing(game, her);
                let n = match &custom {
                    Some(c) => c.wanted(standing.index(), 4),
                    None => counts.helicopters(f, standing, clock.level.max(0) as usize),
                };
                (f, n)
            });
            // No helicopter while they are held back.
            let wanted = wanted.map(|(f, n)| (f, if sends(4) { n } else { 0 }));
            if let Some((f, n)) = wanted
                && n > self.reinforcements.out(f) + game.gunships.out(f)
            {
                eprintln!(
                    "reinforcements: {f}'s pursuit at level {} ({} s left) wants {n} helicopter(s) out, she {:?}",
                    clock.level + 1,
                    clock.seconds,
                    pursuit_standing(game, her)
                );
            }
            // Each helicopter due is the next of the faction's list for her
            // state and the level ([`crate::gunships::Lists`]): its
            // transport sets soldiers down, any other is a gunship.
            let mut wanted = wanted;
            if let (Some((f, n)), Some(lists)) = (wanted, self.pursuit_lists.as_mut()) {
                let standing = pursuit_standing(game, her);
                let level = clock.level.max(0) as usize;
                let mut transports = 0;
                let mut out = self.reinforcements.out(f) + game.gunships.out(f);
                let mut tries = 0;
                while out < n && tries < 8 {
                    tries += 1;
                    let template = match self.custom_lists.as_mut() {
                        Some(c) => c.next(standing.index(), 4),
                        None => lists.next(f, standing.table_name(), "Helicopter", level),
                    };
                    let Some(template) = template else {
                        break;
                    };
                    out += 1;
                    if template.to_ascii_lowercase().contains("(pursuit)") {
                        transports += 1;
                        continue;
                    }
                    send_gunship(game, f, &template, her);
                }
                wanted = Some((f, self.reinforcements.out(f) + transports));
            }
            game.gunships.call_off(wanted.map(|(f, _)| f));
            // Its cars and tanks, by road ([`crate::pursuers`]): one of a
            // kind a think while its count for her state and the level is
            // above those out and its gate is open (0x822371F8, 0x822387C0,
            // 0x8223A410).
            game.pursuers.tick(dt);
            if let Some(f) = faction {
                let standing = pursuit_standing(game, her);
                let level = clock.level.max(0) as usize;
                use crate::pursuers::Kind;
                for (kind, index) in [(Kind::Car, 1), (Kind::Tank, 2), (Kind::Boat, 3)] {
                    if !sends(index) {
                        continue;
                    }
                    let n = want(f, standing, kind.table_name(), index);
                    if n > game.pursuers.out(f, kind)
                        && game.pursuers.may_send(kind, standing)
                        && let Some(world) = game.scene.world.as_ref()
                    {
                        game.pursuers
                            .net(&world.index.roads, &world.index.junctions);
                        let (at, forward) = her_on_road(game, her);
                        let r = game.pursuers.random();
                        let arrival = if kind == Kind::Boat {
                            let velocity =
                                game.scene.player.as_ref().map_or(Vec3::ZERO, |p| {
                                    match p.driving.and_then(|i| game.scene.vehicles.get(i)?.id) {
                                        Some(id) => world.physics.vehicle_velocity(id),
                                        None => p.character.velocity,
                                    }
                                });
                            game.pursuers
                                .boat_arrival(&world.physics, her, forward, velocity)
                        } else {
                            game.pursuers.arrival(kind, at, forward, standing, r)
                        };
                        let template = match self.custom_lists.as_mut() {
                            Some(c) => c.next(standing.index(), index),
                            None => self.pursuit_lists.as_mut().and_then(|l| {
                                l.next(f, standing.table_name(), kind.table_name(), level)
                            }),
                        };
                        if let Some(arrival) = arrival
                            && let Some(template) = template
                        {
                            send_pursuit_car(game, kind, f, &template, arrival);
                        }
                    }
                }
            }
            game.pursuers.call_off(faction);
            // Its transports: those gone from the scripts' world are out
            // no more; those called off with their passengers still aboard
            // are taken away; each one due comes in as an air unit does
            // and is its own script's from there (`pursuitcopter`: it
            // finds its drop zone by her, lands, sets its passengers down
            // and goes home; [`crate::reinforce`]).
            self.reinforcements
                .keep(|g| mission.world().borrow().objects.contains_key(&g));
            // The pursuit's leash (0x82236588): a helicopter more than
            // 400 m from her is taken off the pursuit and removed, with
            // whoever is still aboard.
            for copter in self.reinforcements.copters() {
                let (far, aboard) = {
                    let w = mission.world().borrow();
                    let far = w
                        .objects
                        .get(&copter)
                        .map(|o| Vec3::from(o.position).distance(her));
                    let mut aboard: Vec<u32> = w
                        .objects
                        .iter()
                        .filter(|(_, o)| o.vehicle == Some(copter))
                        .map(|(&g, _)| g)
                        .collect();
                    aboard.sort_unstable();
                    (far, aboard)
                };
                let Some(d) = far.filter(|&d| {
                    crate::reinforce::units::off_leash(crate::reinforce::units::Kind::Heli, d)
                }) else {
                    continue;
                };
                eprintln!(
                    "reinforcements: helicopter {copter:#x} {d:.0} m from her, off its leash: removed with {} aboard",
                    aboard.len()
                );
                self.reinforcements.drop_copter(copter);
                for g in aboard.into_iter().chain([copter]) {
                    if let Err(e) = mission.run(&format!("Object.Remove({g})"), "leash") {
                        eprintln!("reinforcements: {g:#x} not taken away: {e}");
                    }
                }
            }
            for copter in self.reinforcements.take_off() {
                let aboard: Vec<u32> = {
                    let w = mission.world().borrow();
                    let mut riders: Vec<u32> = w
                        .objects
                        .iter()
                        .filter(|(_, o)| o.vehicle == Some(copter))
                        .map(|(&g, _)| g)
                        .collect();
                    riders.sort_unstable();
                    riders
                };
                // Only its pilot left: its passengers are down, it goes
                // home by itself.
                if aboard.len() <= 1 {
                    continue;
                }
                eprintln!(
                    "reinforcements: helicopter {copter:#x} called off with {} aboard",
                    aboard.len()
                );
                for g in aboard.into_iter().chain([copter]) {
                    if let Err(e) = mission.run(&format!("Object.Remove({g})"), "call off") {
                        eprintln!("reinforcements: {g:#x} not taken away: {e}");
                    }
                }
            }
            for (f, template) in self.reinforcements.due(wanted, squads) {
                // In as any air unit (0x82239DA0, 0x8223ADD0).
                let Some(from) = air_unit_in(game, her) else {
                    eprintln!("reinforcements: no clear place for {f}'s {template}");
                    break;
                };
                match mission.spawn(&template, from.to_array()) {
                    Some(copter) => {
                        eprintln!(
                            "reinforcements: {f} send their {template} from {from:.0} as {copter:#x}"
                        );
                        self.reinforcements.sent(f, copter);
                    }
                    None => {
                        eprintln!("reinforcements: {f}'s {template} did not spawn");
                        break;
                    }
                }
            }
        }
        if let Some(check) = &mut self.paradrop_check
            && check.tick(game, mission, dt) == crate::paradrop_check::Ask::Ashore
            && game
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.landed || p.swimming())
        {
            let to = go_ashore(game, check.failed());
            check.put_ashore(to);
        }
        if let Some(check) = &mut self.object_sound_check {
            check.tick(game, mission, dt);
        }
        if let Some(check) = &mut self.sat_blip_check {
            check.tick(game, mission, dt);
        }
        if let Some(check) = &mut self.spawn_height_check {
            check.tick(game, mission, dt);
        }
        if let Some(check) = &mut self.fling_check {
            check.tick(game, mission, dt);
        }
        if let Some(check) = &mut self.credits_check {
            check.tick(mission, dt);
        }
        // A pursuit run out: the scripts read level 0 again.
        let pursued = !game.scene.people.pursuit.is_empty();
        if game.pursued && !pursued {
            mission.pursuit_over();
        }
        game.pursued = pursued;
        lap.mark("scripts: reporters");
        // The factions' attitudes, once a second: whose soldiers fight her.
        game.attitude_wait -= dt;
        if game.attitude_wait <= 0.0 {
            game.attitude_wait = 1.0;
            if let Some(hostile) = hostile_factions(mission) {
                game.scene.people.set_hostile(hostile);
            }
            if let Some(relations) = faction_relations(mission) {
                game.scene.people.set_relations(relations);
                let w = mission.world().borrow();
                let own = own_relations(&w);
                game.scene.people.vehicle_drivers = if own.is_empty() {
                    HashMap::new()
                } else {
                    w.drivers()
                };
                game.scene.people.set_own_relations(own);
            }
        }
        // Whether she swims, for `Human.IsSwimming`.
        let swimming = game
            .scene
            .player
            .as_ref()
            .is_some_and(|p| p.driving.is_none() && p.swimming());
        mission.set_swimming(PLAYER, swimming);
        // The scripts' camera in a scene: on with its objects, and its view
        // while a script directs it.
        {
            // The models of the props the camera is on, read once each.
            let on = mission.world().borrow().camera_bones_wanted();
            for (object, _) in on {
                let Some(model) = game.scene.props.get(object).map(|(p, _)| p.model) else {
                    continue;
                };
                if let Some(source) = game.scene.source.as_mut() {
                    self.prop_nodes
                        .entry(model)
                        .or_insert_with(|| crate::hijack::node_frames(source, model));
                }
            }
            // How tall an object is, from its model's bounds: hers, a
            // person's (by the guid it was spawned with) or a vehicle's.
            let scene = &game.scene;
            let height = |g: u32| -> Option<f32> {
                let tall = |(lo, hi): (Vec3, Vec3)| hi.y - lo.y;
                if g == PLAYER {
                    let p = scene.player.as_ref()?;
                    return p.model.as_ref().map(|(m, _)| tall(m.bounds));
                }
                if let Some(v) = scene.vehicles.iter().find(|v| v.guid == Some(g)) {
                    return Some(tall(v.model.bounds));
                }
                let people = &scene.people;
                let n = people.npcs.iter().find(|n| n.spawn == Some(g))?;
                people.kinds.get(n.kind).map(|k| tall(k.model.bounds))
            };
            let mut w = mission.world().borrow_mut();
            // Who the log says the camera sees: her and the people the
            // scripts made, where they are drawn (a briefing's clip drives
            // them off their places).
            let cast = || -> Vec<(u32, Vec3)> {
                let people = scene.people.npcs.iter().filter_map(|n| {
                    let g = n.spawn.filter(|&g| scene.people.made_by_scripts(g))?;
                    Some((
                        g,
                        drawn_feet(&n.rig, n.model_matrix(), n.character.position),
                    ))
                });
                let her = scene.player.iter().map(|p| {
                    let feet = p.character.position;
                    let rig = p.model.as_ref().map(|(_, rig)| rig);
                    let drawn = rig.map(|r| drawn_feet(r, p.model_matrix(), feet));
                    (PLAYER, drawn.unwrap_or(feet))
                });
                her.chain(people).collect()
            };
            // The bones and hardpoints the camera is put on, where their
            // models have them now.
            let camera_nodes = &self.prop_nodes;
            let camera_log = &mut self.camera_log;
            camera_log.tick(dt);
            let keep_hers = place_camera_bones(
                &mut w,
                |object, bone| {
                    actor_node(scene, object, bone).or_else(|| {
                        let (p, _) = scene.props.get(object)?;
                        let at =
                            m2_math::glam::Mat4::from_rotation_translation(p.rotation, p.position);
                        let nodes = camera_nodes.get(&p.model)?;
                        Some((p.position, prop_node(nodes, at, bone)))
                    })
                },
                |object| scene.vehicles.iter().any(|v| v.guid == Some(object)),
                |object, bone, origin, at| {
                    let held = actor_clip(scene, object);
                    let clip = held.map(|(clip, _)| clip);
                    let Some(why) = camera_log.due((object, bone), clip, at) else {
                        return;
                    };
                    match at {
                        Ok(node) => eprintln!(
                            "camera: on {object:#x}'s node {bone:08x} (clip {clip:08x?} at \
                             {:.2?} s, {why}): at {:.2}, {:.2} from its origin, looking {:.2} \
                             (against its z); its x {:.2}, y {:.2}; who, by its own axes: {}; \
                             solid along them (m): {}",
                            held.map(|(_, t)| t),
                            node.position,
                            node.position - origin,
                            -node.axes[2],
                            node.axes[0],
                            node.axes[1],
                            node.cast(&cast()),
                            node.solids(|from, along| {
                                let world = scene.world.as_ref()?;
                                Some(world.physics.cast_ray(from, along, 50.0)?.0)
                            }),
                        ),
                        Err(why) => eprintln!(
                            "camera: {object:#x}'s node {bone:08x} (clip {clip:08x?}, origin \
                             {origin:.1}): {why}"
                        ),
                    }
                },
            );
            if keep_hers && !std::mem::replace(&mut self.camera_kept, true) {
                eprintln!("camera: the scripts' view can't be placed; her own camera is kept");
            }
            self.camera_kept = keep_hers;
            w.update_script_camera(dt, &height);
            game.script_view = w
                .script_view()
                .filter(|_| !keep_hers)
                .map(|v| (v.eye, v.forward()));
        }

        // The physics bodies the scripts can ask the kind of
        // (`Object.GetPhysicsType`): hers and the people's (human), the
        // vehicles' by how they drive.
        {
            let mut w = mission.world().borrow_mut();
            physics_kinds(&game.scene, &mut w.physics_kinds);
        }

        // What her crosshair is on, for `Player.GetTargetUnderReticle`: the
        // point, and the person there if one (by the guid they were
        // spawned with). On foot only, as her crosshair is.
        {
            let reticle = match (game.walking(), game.scene.world.as_ref()) {
                (Some(p), Some(world)) => {
                    let at = combat::Combat::aim_point(&world.physics, &game.scene.people, p, None);
                    let who = combat::Combat::aim_probe(&world.physics, &game.scene.people, p)
                        .and_then(|(_, n)| game.scene.people.npcs.get(n?)?.spawn);
                    Some((at.to_array(), who))
                }
                _ => None,
            };
            mission.world().borrow_mut().reticle_target = reticle;
        }
        // A scene's camera shot, from where its two stand now.
        if let Some(mut shot) = game.shot.take() {
            let w = mission.world().borrow();
            let at = |g: &u32| w.objects.get(g).map(|o| Vec3::from(o.position));
            let base = at(&shot.base).map(|feet| {
                shot_actor(&game.scene, shot.base, shot.hardpoint()).unwrap_or(
                    crate::game::ShotActor {
                        feet,
                        facing: w.objects.get(&shot.base).map_or(0.0, |o| o.yaw),
                        hardpoint: None,
                    },
                )
            });
            if !shot.unplaced_logged
                && let Some(b) = base
            {
                shot.unplaced_logged = true;
                eprintln!(
                    "mission: camera shot {} from {:#x}: hardpoint {:08x} {}",
                    shot.name,
                    shot.base,
                    shot.hardpoint(),
                    if b.hardpoint.is_some() {
                        "found"
                    } else {
                        "not on its model"
                    }
                );
            }
            match (base, at(&shot.target)) {
                (Some(b), Some(t)) => shot.place(b, t),
                (b, t) if shot.view.is_none() && !shot.unplaced_logged => {
                    shot.unplaced_logged = true;
                    eprintln!(
                        "mission: camera shot {} not placed: {:#x} {}, {:#x} {}",
                        shot.name,
                        shot.base,
                        if b.is_some() { "found" } else { "missing" },
                        shot.target,
                        if t.is_some() { "found" } else { "missing" }
                    );
                }
                _ => {}
            }
            drop(w);
            game.shot = Some(shot);
        }
        lap.mark("scripts: attitudes");
        // The dialog boxes, as the scripts may have imported their module
        // afresh ([`DIALOG_BOXES`]).
        if let Ok(Some(wrap)) = mission
            .lua()
            .globals()
            .get::<Option<mlua::Function>>("__m2_wrap_dialogs")
            && let Err(e) = wrap.call::<()>(())
        {
            eprintln!("mission: dialog boxes: {e}");
        }
        lap.mark("scripts: dialog wrap");
        // Riders of the layers' props (the HQ interior's starter): drawn in
        // their seats by `crate::hijack`, which says where those are; the
        // scripts hear it, so what is offered by her (her `Talk`) is where
        // she sits, not at the building's origin.
        for (g, at, yaw) in std::mem::take(&mut game.scene.prop_rider_spots) {
            // Taken out of the seat since the spot was found (a briefing's
            // `Vehicle.Exit` and `SetTransformToObject`): the scripts' place
            // stands, or Fiona went back to her desk for the talk.
            let seated = mission
                .world()
                .borrow()
                .objects
                .get(&g)
                .is_some_and(|o| o.vehicle.is_some());
            if seated {
                mission.place(g, at.to_array(), yaw);
            }
        }
        let props = &game.scene.props;
        game.scene.prop_crews = mission.crews_aboard_of(|g| props.get(g).is_some());
        game.script_seats = self.vehicles.script_seats();
        lap.mark("scripts: crews aboard");
        // Out of their seats (a starter at her briefing spot), they stand
        // where the scripts have them; back in, they sit again.
        let scene = &mut game.scene;
        if let Some(world) = scene.world.as_mut() {
            for (_, crew) in &scene.prop_crews {
                for (_, rider, _) in crew {
                    scene.people.unstand_scripted(&mut world.physics, *rider);
                }
            }
            let here = scene.player.as_ref().map(|p| p.character.position);
            for (rider, from, who, at, yaw) in mission.crews_on_foot() {
                let at = Vec3::from(at);
                let near = here.is_some_and(|h| h.distance(at) <= crate::npc::DRAW_DISTANCE);
                if scene.props.get(from).is_none() || !near {
                    continue;
                }
                let model = world.index.template_db.get(&who).and_then(|t| t.model);
                scene
                    .people
                    .stand_scripted(rider, &who, model, None, at, yaw);
            }
        }
        lap.mark("scripts: crews on foot");
        let on_foot = game
            .scene
            .player
            .as_ref()
            .filter(|p| p.driving.is_none())
            .map(|p| p.character.position);
        // Riding in a scripts' helicopter its pilot flies: she is where
        // it is, and the use key takes her out again.
        if let Some(g) = game.aboard {
            let at = mission
                .world()
                .borrow()
                .objects
                .get(&g)
                .filter(|o| o.alive)
                .map(|o| Vec3::from(o.position));
            // In a passenger's seat of it, once it is in the scene (else
            // at its origin).
            let seat = her_ride_seat(game, mission, &self.vehicles, g);
            if let Some((s, at)) = seat
                && game.aboard_seat != Some(s)
            {
                game.aboard_seat = Some(s);
                eprintln!(
                    "mission: aboard {g:#x} she has seat {:08x}, at {:.2?} in its space",
                    s.seat,
                    at.w_axis.truncate().to_array()
                );
            }
            let at = at.map(|at| {
                seat.and_then(|(_, local)| {
                    let (_, place) = game.scene.flights.copter(g)?;
                    Some((place * local).w_axis.truncate())
                })
                .unwrap_or(at)
            });
            match (at, game.scene.player.as_mut()) {
                (Some(at), Some(p)) => {
                    p.character.position = at;
                    p.character.velocity = Vec3::ZERO;
                }
                _ => leave_ride(game, mission, g),
            }
        }
        if let Some(check) = &mut self.scripted_prop_check {
            check.tick(game, mission, dt);
        }
        // A person's action (a verified HVT's) is where they lie in play,
        // not where the scripts last placed them.
        let actions: Vec<_> = mission
            .context_actions()
            .into_iter()
            .map(|(g, at, text, reach)| {
                let person = game
                    .scene
                    .people
                    .npcs
                    .iter()
                    .find(|n| n.spawn == Some(g))
                    .map(|n| n.character.position.to_array());
                (g, person.or(at), text, reach)
            })
            .collect();
        let offered = match game.aboard {
            Some(g) => Some((g, RIDE_OUT.to_owned())),
            None => on_foot
                .and_then(|at| nearest_context(&actions, |g| object_box(game, g), at))
                .map(|(g, id)| (g, mission.text(&id)))
                .or_else(|| {
                    let at = on_foot?;
                    rides(game, mission)
                        .into_iter()
                        .find(|(g, p)| {
                            (p.with_y(0.0).distance(at.with_y(0.0)) <= RIDE_REACH
                                && (p.y - at.y).abs() <= CONTEXT_RISE)
                                || at_ride_door(game, &self.vehicles, *g, at)
                        })
                        .map(|(g, _)| (g, RIDE_IN.to_owned()))
                }),
        };
        // As the scripts wrote it, for their own HUD, which reads its
        // colour words and text ids itself (from the 360 code, 0x82207538:
        // the prompt's script is given the text the action was made with).
        game.context_script = offered.as_ref().and_then(|(g, text)| {
            let written = mission.context_text(*g)?;
            (mission.text(&written) == *text).then_some(written)
        });
        if offered != game.context {
            match &offered {
                Some((g, text)) => eprintln!("context: {text:?} offered at {g:#x}"),
                None => eprintln!("context: none offered"),
            }
            game.context = offered;
        }
        lap.mark("scripts: context offer");
        // Each frame, as the 360's minimap does (`m2_game::radar_anim`).
        mission.world().borrow_mut().hud.step_radar(dt);
        self.lag += real_dt;
        mission.set_pda_paused(game.pda_paused);
        let mut lines = Vec::new();
        while self.lag >= STEP {
            self.lag -= STEP;
            // Driving, she is where her vehicle is.
            let at = game
                .driving()
                .map(|(at, _)| at)
                .or_else(|| game.scene.player.as_ref().map(|p| p.character.position));
            if let Some(at) = at
                && self.vehicles.reenter.is_none()
            {
                mission.put_player(at.to_array());
            }
            log_held_apart(game, mission, &self.vehicles, &mut self.apart_logged);
            // The hardpoints of the props the scripts spawn (a faction
            // HQ's `HqInterior`, whose model holds `hp_playerA_enter`) and
            // of those people sit on: each node of the model where the
            // prop stands, for `Object.SetTransformToObject(.., hardpoint)`,
            // which `MrxUtil.TeleportHeroesToHardpoints` moves her into an
            // HQ with.
            let told = {
                let w = mission.world().borrow();
                prop_hardpoints(game, &mut self.prop_nodes, |g| w.objects.contains_key(&g))
            };
            for (g, at) in told {
                for (name, place, yaw) in at {
                    mission.set_hardpoint(g, name, place);
                    mission.set_hardpoint_yaw(g, name, yaw);
                }
            }
            // Soldiers running to raise their alarms, and the alarms they
            // reach raised ([`crate::npc::People::raise_alarms`]).
            let towers = {
                let w = mission.world().borrow();
                alarm_towers(game, &mut self.prop_nodes, &w.alarms)
            };
            if !towers.is_empty() {
                for t in game.scene.people.raise_alarms(&towers) {
                    eprintln!("people: alarm {t:#x} raised by a soldier");
                    mission
                        .world()
                        .borrow_mut()
                        .alarms
                        .post(t, m2_game::alarm::ON);
                }
            }
            // The scripts' vehicles' load beds, where they count the goods
            // on them (`Object.GetHardpointPosition(truck, "HP_Truckbed")`),
            // their mass (`Object.GetMass`, the jump and boost scripts')
            // and their winches' states (`Object.HasWinch`,
            // `Object.GetWinchState`).
            let mut hangs = Vec::new();
            if let Some(world) = game.scene.world.as_ref() {
                for v in &game.scene.vehicles {
                    if let Some(g) = v.guid {
                        mission.set_mass(g, v.id.and_then(|id| world.physics.vehicle_mass(id)));
                        let state = v.id.and_then(|id| game.winches.state(id));
                        mission.set_winch(g, state.map(|s| s as u8));
                        // What hangs on the winches in play
                        // (`Object.IsWinched`, 0x82333330: the winch whose
                        // cargo it is): a magnet's take too; none once let
                        // go.
                        let guid_of = |id| {
                            game.scene
                                .vehicles
                                .iter()
                                .find(|o| o.id == Some(id))
                                .and_then(|o| o.guid)
                        };
                        hangs.push((
                            g,
                            v.id.and_then(|id| game.winches.carrier_of(id))
                                .and_then(guid_of),
                        ));
                    }
                    if let (Some(g), Some(id)) = (v.guid, v.id)
                        && let Some(bed) = game.bed(v.spec.model)
                        && let Some(t) = world.physics.vehicle_transform(id)
                    {
                        mission.set_hardpoint(
                            g,
                            m2_assets::name_hash(crate::game::BED_NODE),
                            t.transform_point3(bed).to_array(),
                        );
                    }
                }
            }
            // The props too: first those let go, then those hanging now.
            for g in game.winches.take_freed() {
                eprintln!("winch: the prop {g:#x} is let go");
                hangs.push((g, None));
            }
            for (g, carrier) in game.winches.props_held() {
                let by = (game.scene.vehicles.iter())
                    .find(|o| o.id == Some(carrier))
                    .and_then(|o| o.guid);
                hangs.push((g, by));
            }
            for (g, hung) in hangs {
                if game.winches.told(g, hung.is_some()) || hung.is_some() {
                    mission.set_winched(g, hung);
                }
            }
            // What rides on a vehicle is where it rides, for the scripts
            // that count it there (`Pg.GetObjectsInArea`).
            // She took a placed pickup (the munitions laptop): as the
            // 360's hero hears its `pickup` message (0x82281CD0, from her
            // weapon messages 0x82282530), a `WeaponEvent` "pickup" for
            // her and the item.
            for item in std::mem::take(&mut game.picked_up) {
                eprintln!("mission: she picks up {item:#x} (WeaponEvent pickup)");
                mission.weapon_event(PLAYER, "pickup", item);
            }
            // Last step's loose items are taken away again: the event has
            // been heard.
            for g in std::mem::take(&mut self.loose_items) {
                mission.ammo_gone(g);
            }
            // Last step's loose items: their `pickup` now, a step after
            // they were made, so their own scripts are already waiting
            // for it (a munitions laptop's `Laptop` waits for
            // `WeaponEvent { "hero", "pickup", <itself> }`, and a wait
            // hears only events after it was made: told in the step that
            // made it, its `PickupMunitions` never ran, q736h).
            for g in std::mem::take(&mut self.loose_pickups) {
                mission.weapon_event(PLAYER, "pickup", g);
                self.loose_items.push(g);
            }
            // Something with no object of its own here (a crate's
            // contents, a dropped gun, cash): an object of its template is
            // made where it lay for the event to name, then taken away.
            for (template, at) in std::mem::take(&mut game.picked_up_loose) {
                let name = game
                    .scene
                    .world
                    .as_ref()
                    .and_then(|w| w.index.template_db.names.get(&template).cloned());
                let Some(name) = name else {
                    continue;
                };
                let g = mission.ammo_spawned(&name, at.to_array());
                eprintln!("mission: she picks up {name} ({g:#x}, loose: WeaponEvent pickup)");
                self.loose_pickups.push(g);
            }
            for (g, at, yaw, (lo, hi)) in game.scene.props.cargo_places() {
                mission.place(g, at.to_array(), yaw);
                mission.set_bounds(g, lo.to_array(), hi.to_array());
            }
            // What was knocked loose whole is where it went, for the
            // scripts that watch it (`Goal`'s ball entering `LR_Goal`).
            if let Some(world) = game.scene.world.as_ref() {
                for (g, at, yaw) in game.scene.props.loose_places(&world.physics) {
                    mission.place(g, at.to_array(), yaw);
                }
            }
            // The part states the props destroyed went to, for their
            // scripts' `OnStateChange` (a tree burnt down burns its
            // leaves), each with its machine: its part's node's name
            // (`Slice00`, a canopy's crown, as its script asks).
            // The island's trees among them: objects of the scripts' with
            // their template's script first (no layer places them).
            for (g, template, at) in game.destruction.take_adoptions() {
                let name = game
                    .scene
                    .world
                    .as_ref()
                    .and_then(|w| w.index.template_db.names.get(&template).cloned());
                if let Some(name) = name
                    && mission.adopt_scripted(g, &name, at.to_array())
                {
                    eprintln!("mission: {g:#x} ({name}) runs its template's script");
                }
            }
            for (g, machine, state) in game.destruction.take_state_changes() {
                eprintln!("mission: {g:#x}'s part {machine:08x} goes to {state:08x}");
                mission.object_state_changed(g, machine, state);
            }
            // Each spawn: the dangerous buildings' script hears of the
            // spawner's owner.
            for owner in std::mem::take(&mut game.scene.people.spawned_by) {
                mission.spawner_sent(owner);
            }
            for (g, at, yaw) in game.scene.flights.places(&game.scene.vehicles) {
                mission.place(g, at.to_array(), yaw);
            }
            self.vehicles.sync(
                game,
                mission,
                self.job.as_ref().map_or(&[][..], |j| j.bounty_quarry()),
            );
            scripts_foes_get_out(game, mission, &mut self.vehicles);
            ride_along(
                game,
                mission,
                &mut self.vehicles,
                &mut self.out_for,
                world_step,
            );
            // Those she killed die by her hand: a job's hero-only bounty
            // counts them.
            let hero = mission.world().borrow().player;
            spawned_explosives_gone(game, mission);
            let hers = game.scene.people.her_kills();
            // Their health as it changes (a fall, a round), for the scripts
            // watching it: the paratrooper's chute comes off below 100.
            for (guid, hp) in game.scene.people.take_health_changes() {
                mission.set_health(guid, hp);
            }
            // Gunners killed on their emplaced guns: their seats empty
            // (the crews' are of the living).
            for (guid, hers) in std::mem::take(&mut game.scene.gunners_killed) {
                match hero.filter(|_| hers) {
                    Some(h) => mission.kill_by(guid, h),
                    None => mission.kill(guid),
                }
            }
            for guid in game.scene.people.all_killed() {
                match hero.filter(|_| hers.contains(&guid)) {
                    Some(h) => mission.kill_by(guid, h),
                    None => mission.kill(guid),
                }
            }
            // The scripts' people are where they stand in play: the dead where
            // their bodies lie (a verify prompt is offered over the object; a
            // job's targets run from their spawns before they fall: jobs round
            // 3 found the prompt left at the spawn), the living where they went
            // (OilCon001's executive, following her to his drop-off, stayed at
            // his spawn for the scripts' delivery check: round 24).
            for n in &game.scene.people.npcs {
                // (The living by their own object only, not a spawner's place.)
                if let Some(g) = n.spawn
                    && (!n.alive || mission.world().borrow().objects.contains_key(&g))
                {
                    mission.place(g, n.character.position.to_array(), n.facing);
                }
            }
            // How fast the scripts' vehicles and people move, for
            // `Object.GetVelocity` (from the 360 code, 8232ED50: the
            // length of the body's velocity): OilCon003 and PirCon003 ask.
            if let Some(world) = game.scene.world.as_ref() {
                let vehicles = game
                    .scene
                    .vehicles
                    .iter()
                    .filter_map(|v| Some((v.guid?, world.physics.vehicle_velocity(v.id?))));
                let people = game
                    .scene
                    .people
                    .npcs
                    .iter()
                    .filter(|n| n.alive)
                    .filter_map(|n| Some((n.spawn?, n.character.velocity)));
                report_speeds(mission, vehicles.chain(people));
            }
            // These count play time: a step is `STEP` of it (the frame's
            // `dt` is a sixth of that; counting it ran them at a sixth of
            // the speed).
            if let Some(left) = &mut self.check_node_damage {
                *left -= STEP;
                if *left <= 0.0 {
                    self.check_node_damage = None;
                    check_node_damage(mission, game);
                }
            }
            if let Some(c) = &mut self.part_destroy_check {
                c.tick(game, mission, STEP);
            }
            if let Some(left) = &mut self.check_building_damage {
                *left -= STEP;
                if *left <= 0.0 {
                    self.check_building_damage = None;
                    check_building_damage(mission, game);
                }
            }
            // Targets to destroy: soldiers stand at those that are spawns,
            // and blasts close to the rest (gates, buildings) destroy them.
            // Those the contract's destroy objectives name with no marker
            // over them count too (PmcCon031's 50 columns), checked a few
            // times a second: the query walks the scripts' tasks.
            self.unmarked_for -= STEP;
            if self.unmarked_for <= 0.0 {
                self.unmarked_for = UNMARKED_EVERY;
                let now = contract_destroy_targets(mission);
                if now.len() != self.unmarked.len() {
                    let w = mission.world().borrow();
                    let alive = now
                        .iter()
                        .filter(|g| w.objects.get(g).is_some_and(|o| o.alive))
                        .count();
                    eprintln!(
                        "mission: the contract's destroy targets now {} ({alive} standing)",
                        now.len()
                    );
                }
                self.unmarked = now;
            }
            let targets: Vec<(u32, Vec3)> = {
                let w = mission.world().borrow();
                let marked = w
                    .hud
                    .markers
                    .values()
                    .filter(|m| m.icon.contains("destroy"))
                    .filter_map(|m| m.target);
                let mut seen = HashSet::new();
                marked
                    .chain(self.unmarked.iter().copied())
                    .filter(|g| seen.insert(*g))
                    .filter_map(|g| {
                        let o = w.objects.get(&g).filter(|o| o.alive)?;
                        Some((g, Vec3::from(o.position)))
                    })
                    // And a bounty's quarry, marked for her as these are.
                    .chain(
                        self.job
                            .iter()
                            .flat_map(|j| j.bounty_quarry())
                            .filter_map(|&g| {
                                let o = w.objects.get(&g).filter(|o| o.alive)?;
                                Some((g, Vec3::from(o.position)))
                            }),
                    )
                    .collect()
            };
            game.scene.people.mission_soldiers = targets.iter().map(|t| t.0).collect();
            // Those standing as models (the gates) fall only to a support
            // strike, which the scripts give her; should they not, one is
            // given her anyway after a while.
            // Not those whose template's damage row takes rounds or blasts
            // (the ranges' statues, targets and columns, PmcCon031-034):
            // they wear down as the data says, and breaking destroys them.
            let fragile = |g: u32| {
                let (Some((p, _)), Some(w)) = (game.scene.props.get(g), game.scene.world.as_ref())
                else {
                    return false;
                };
                let db = &w.index.template_db;
                let makeup = crate::breakables::Makeup::of(db, p.template);
                db.durability
                    .get(&p.template)
                    .is_some_and(|d| !d.invincible && d.health > 0.0)
                    && (makeup.bullet > 0.0 || makeup.explosion > 0.0)
            };
            let sturdy: HashSet<u32> = targets
                .iter()
                .map(|t| t.0)
                .filter(|&g| game.scene.props.get(g).is_some() && !fragile(g))
                .collect();
            if game
                .support
                .fallback(Kind::SatelliteBomb, !sturdy.is_empty(), world_step)
            {
                // Their own free bomb, as the first contract gives it.
                let given = mission.run(SAT_BOMB_FALLBACK, "satellite bomb fallback");
                eprintln!(
                    "mission: no bomb from the scripts in {FALLBACK_AFTER:.0} s with a gate to bring down: theirs is given her ({given:?})"
                );
                self.stock_look = 0;
            }
            // A vehicle driven hard into a target (a gate) breaks it too:
            // by its speed of late, as the gate stops it.
            let driving = game.driving();
            let speed = driving.map_or(0.0, |(_, v)| v.abs());
            self.speed = speed.max(self.speed - SPEED_FADE * world_step);
            let ram = driving
                .filter(|_| self.speed >= RAM_SPEED)
                .map(|(at, _)| at);
            let mut building_deeds = Vec::new();
            for (g, at) in &targets {
                let props = &game.scene.props;
                let hit = |p: Vec3, pad: f32| {
                    props
                        .touches(*g, p, pad)
                        .unwrap_or_else(|| p.distance(*at) <= BLAST_REACH)
                };
                let blasted = !sturdy.contains(g)
                    && (self.blasts.iter().any(|&b| hit(b, BLAST_PAD))
                        || ram.is_some_and(|r| props.touches(*g, r, RAM_PAD) == Some(true)));
                // Worn through by rounds or blasts, a support strike's
                // among them ([`crate::destruct::Destruction::blast`]).
                let wrecked = game.destruction.brought_down.contains(g)
                    || props.get(*g).is_some_and(|(p, _)| p.wrecked);
                if blasted || wrecked {
                    if sturdy.contains(g) {
                        eprintln!("mission: target {g:#x} is brought down");
                    }
                    if falls_to_another(game, mission, &self.blasts, ram, (*g, *at), wrecked) {
                        continue;
                    }
                    let props = &game.scene.props;
                    // Her blast, ram or the bomb she called in.
                    match hero {
                        Some(h) => mission.kill_by(*g, h),
                        None => mission.kill(*g),
                    }
                    // Its death is her deed for its faction's people
                    // (event 1, heard from 40 m), by its `FactionValue`.
                    let template = props.get(*g).and_then(|(p, _)| {
                        let w = game.scene.world.as_ref()?;
                        w.index.template_db.names.get(&p.template).cloned()
                    });
                    if let Some(template) = template {
                        building_deeds.push(ObjectDeed {
                            guid: *g,
                            template,
                            event: m2_engine::infractions::DESTROY,
                            amount: 1.0,
                            ridden: None,
                            at: props.centre(*g).unwrap_or(*at),
                            heard: m2_engine::stimulus::OBJECT_EVENT_HEARD,
                        });
                    }
                }
            }
            tell_object_deeds(game, mission, std::mem::take(&mut building_deeds));
            game.scene.props.sturdy = sturdy;
            // A target knocked loose (shoved over by a vehicle, thrown by a
            // blast) is destroyed too.
            for e in game.scene.props.take_knocked() {
                if targets.iter().any(|t| t.0 == e) {
                    mission.kill(e);
                }
            }
            // Placed mines run into or blasted, her mines armed.
            crate::mines::report(game, mission);
            if let Some(check) = &mut self.mine_check {
                check.tick(game, mission, STEP);
            }
            self.blasts.clear();
            game.combat.others_went_off.clear();
            game.destruction.brought_down.clear();
            game.destruction.brought_down_by_others.clear();
            // The scripts heal her and watch her health.
            game.combat.scripted_health = true;
            if std::mem::take(&mut game.combat.revived) {
                // Stood up by the alpha (no revive from the scripts in
                // time): her object lives again, as their `Object.Revive`
                // would have it. Left dead, every later death watch on her
                // fired at once (GurCon002, nightly 2026-12-10: the
                // cathedral delivery's `ObjectDeath` on her cancelled the
                // contract 3 s after it began) and her later deaths never
                // reached the scripts.
                mission.revive(PLAYER, game.combat.hp);
            }
            // Dead with the clamp off: her object dies, and the scripts'
            // `PlayerDied` takes it from there ([`crate::death`]).
            if std::mem::take(&mut game.combat.died) {
                // Said before the kill, which spends a one-off watch: a
                // play test's log shows whether any script will hear it.
                self.death_heard = mission.deaths_watched().contains(&PLAYER);
                eprintln!(
                    "death: she died (player joined: {}; a script watches her death: {})",
                    mission.player_joined(),
                    self.death_heard
                );
                // Before the scripts' next tick, so what they held as she
                // was hurt.
                if let Some(line) = died_invincible(mission) {
                    eprintln!("{line}");
                }
                mission.kill(PLAYER);
            }
            mission.set_health(PLAYER, game.combat.hp);
            // The failed contract's fanfare waits for her answer, and she
            // lies where she fell until the scripts move her: the alpha's
            // own stand-up must not come first ([`crate::death`]).
            // Only one Enter can close without the game's HUD
            // ([`Self::close_fanfare_without_hud`]): else she would lie
            // there for good.
            game.combat.fanfare_waiting = (self.failed || self.completed.is_some())
                && waiting_fanfare(mission.lua()).is_some();
            // Called on foot, on land, as the support menu is.
            let on_land = game.on_foot
                && game.scene.player.as_ref().is_some_and(|p| {
                    p.landed
                        && p.driving.is_none()
                        && !p.down
                        && p.character.position.y > WATERLINE + ASHORE_HEIGHT
                })
                && self.vehicles.riding.is_none();
            self.ashore_for = if on_land {
                self.ashore_for + world_step
            } else {
                0.0
            };
            if mission.now() >= SUPPORT_AFTER && self.ashore_for >= SUPPORT_ASHORE {
                for key in std::mem::take(&mut self.support) {
                    mission.stock_support(&key, 1, SUPPORT_CASH, SUPPORT_FUEL);
                    let took = mission.use_support(&key);
                    eprintln!("mission: support {key} called in: {took}");
                }
            }
            // The money she picked up is the scripts' to count.
            for (cash, fuel) in std::mem::take(&mut game.earned) {
                self.earned.0 += u64::from(cash);
                self.earned.1 += u64::from(fuel);
                mission.give_resources(f64::from(cash), f64::from(fuel), "[Generic.Pickups]");
                self.stock_look = 0;
            }
            // What she chose in the support menu, the scripts call in;
            // they hand her its designator.
            if let Some(key) = game.support.call_in.take() {
                let (cash, fuel) = mission.resources();
                let cost = mission
                    .support_items()
                    .into_iter()
                    .find(|i| i.key == key)
                    .map(|i| (i.cash, i.fuel));
                let took = mission.use_support(&key);
                eprintln!(
                    "mission: she calls in {key}: {took} (she has cash {cash:.0}, fuel {fuel:.0}; it costs {cost:?})"
                );
                if !took {
                    let busy = mission.busy_recruit(&key);
                    let name = game
                        .support
                        .stock
                        .iter()
                        .find(|s| s.key == key)
                        .map_or(key.as_str(), |s| s.name.as_str());
                    let line = support::refusal(name, busy.as_deref());
                    eprintln!("mission: the call is refused, she is told {line:?}");
                    tell(&mut self.support_notice, line);
                }
                self.stock_look = 0;
            }
            // Her laser on: its target object on the beam's end, and the
            // ordnance making for it with it.
            if let Some(at) = game.support.beam {
                let g = mission.laser_beam(PLAYER, at.to_array());
                game.scene.strikes.target_moved(g, at);
            }
            // The laser locked: the callback it was handed with
            // (`LaserFinished`) takes the target object.
            let laser = support::Aim::Laser.designator();
            if game.support.designated.is_some_and(|d| d.0 == laser) && mission.laser_locked(PLAYER)
            {
                game.support.designated = None;
                eprintln!("mission: her laser locks; its callback has the target");
                self.stock_look = 0;
            }
            if game.support.laser_released {
                mission.laser_released(PLAYER);
            }
            // An aimed designator came down with no callback for it: the
            // support manager takes the spot as it takes a thrown marker's.
            if let Some((what, at)) = game.support.designated.take() {
                let at = ground_under(game, at);
                let g = mission.designator_thrown(PLAYER, what, at.to_array());
                eprintln!("mission: her {what} marks {at:.1} ({g:#x})");
                self.aimed
                    .push((g, at, mission.now() + f64::from(MARKER_TIMER)));
                self.stock_look = 0;
            }
            // ... and settles there after a thrown marker's time: the
            // manager checks the spot in between (its validation queue),
            // and a mark settled at once is never taken up.
            if game.pda_paused {
                for t in (self.aimed.iter_mut().map(|a| &mut a.2))
                    .chain(self.vehicles.landing.values_mut())
                {
                    *t += f64::from(STEP);
                }
            }
            let now = mission.now();
            for (g, at, _) in self.aimed.extract_if(.., |a| a.2 <= now) {
                mission.designator_settled(g, at.to_array());
            }
            // Her stock, cash and fuel as the scripts hold them.
            if self.stock_look == 0 {
                let stock = crate::spans::time("scripts: stock", || stocked(mission));
                game.support.set_stock(stock);
                // A mark the scripts turned down once it lay there.
                let (denials, silent) = support_denials(mission.lua());
                if denials > self.denials
                    && let Some(why) = silent
                {
                    tell_denied(&mut self.support_notice, &why);
                }
                self.denials = denials;
                self.stock_counts = game
                    .support
                    .stock
                    .iter()
                    .map(|s| (s.key.clone(), s.count))
                    .collect();
                self.resources = Some(mission.resources());
                self.stock_look = STOCK_LOOK;
            }
            self.stock_look -= 1;
            let (flown, burst) =
                crate::spans::time("scripts: strikes", || report_strikes(game, mission));
            report_charges(game, mission);
            // The `Distance`s the scripts gave the people they hold awake
            // further off (those still in play).
            game.scene.people.set_distances = {
                let w = mission.world().borrow();
                w.set_distances
                    .keys()
                    .filter_map(|g| {
                        let set = *w.objects.get(g)?.hibernation_distance;
                        Some((*g, f32::from(set?)))
                    })
                    .collect()
            };
            self.counts.flown += flown;
            self.counts.burst += burst;
            mission.set_player_weapons(&game.combat.held_weapons());
            crate::spans::time("scripts: look", || look(game, mission, &mut self.sighted));
            // The score's action level, from those hostile and aware of
            // her, grouped as the 360 does by the seat they are in: the
            // soldiers on foot who are hostile and still have a strong
            // percept of her, and each vehicle gunner
            // settled on her are the fourth group; the driver of a
            // vehicle with such a gunner counts by its kind (inferred:
            // the game does not say what a driver is aware of).
            let mut aware = [0; 4];
            aware[m2_game::music_machine::group(0)] = game.scene.people.aware_of_her();
            if let Some(world) = game.scene.world.as_ref() {
                let mut crews = game.combat.crews_on_her();
                aware[m2_game::music_machine::group(m2_engine::vehicle_class::TURRET)] +=
                    crews.len() as u32;
                crews.sort_unstable();
                crews.dedup();
                for i in crews {
                    if let Some(v) = game.scene.vehicles.get(i).filter(|v| v.exhausting(false)) {
                        let class = world
                            .index
                            .template_db
                            .vehicle_class_for_model(v.spec.model);
                        aware[m2_game::music_machine::group(class)] += 1;
                    }
                }
                if aware != self.music_aware {
                    eprintln!(
                        "music: hostile and aware of her, by group (helicopter pilots, tank \
                         and boat drivers, car drivers, the rest): {aware:?}; {}",
                        score_stands(mission, self.radio.playing.is_some())
                    );
                    self.music_aware = aware;
                }
            }
            mission.set_hostile_aware(aware);
            mission.set_streaming(game.scene.updates, game.place_loading());
            homing_to_scripts(game, mission, &mut self.homing_rounds);
            crate::spans::time("scripts: lua", || mission.tick(f64::from(STEP)));
            game.stopped = mission.world_stopped();
            let waking = mission.world().borrow().wake_queue.len();
            if let Some(line) = self.stream_wait.step(game, waking, STEP) {
                eprintln!("{line}");
            }
            for (phase, took) in m2_game::tick_phases::take() {
                crate::spans::add(phase, took);
            }
            // Once a minute: the pending events by kind, and the scripts'
            // objects, for what the events' checks go over.
            let minute = (mission.now() / 60.0) as u32;
            if minute > self.events_counted {
                self.events_counted = minute;
                let mut kinds = std::collections::BTreeMap::<String, usize>::new();
                for k in mission.pending_events() {
                    *kinds.entry(k).or_default() += 1;
                }
                let objects = mission.world().borrow().objects.len();
                eprintln!(
                    "events census: {} pending, {objects} script objects: {kinds:?}",
                    kinds.values().sum::<usize>()
                );
                let [listed, movers, riders, looks, rebuilds] =
                    mission.world().borrow_mut().hib_census();
                eprintln!(
                    "hibernation census: {listed} listed, {movers} movers, {riders} riders; \
                     this minute {looks} looked at again, {rebuilds} full rebuilds"
                );
                // The scripts' outposts (`Outpost._tOutposts`): their health,
                // who has rushed, and how many rushers are out now, for a
                // capture that doesn't come.
                let outposts: String = mission
                    .lua()
                    .load(
                        "local s = ''
                        for _, o in pairs(Outpost and Outpost._tOutposts or {}) do
                            local out = 0
                            for _ in pairs(o.tRushers or {}) do out = out + 1 end
                            local done = 0
                            for _ in pairs(o.tRusherSuccess or {}) do done = done + 1 end
                            local black = 0
                            for _ in pairs(o.tBlacklist or {}) do black = black + 1 end
                            s = s .. string.format('%s health %s/%s, attackers %s, \
                                defenders %s, quota %s, rushers out %d, done %d, \
                                blacklisted %d; ',
                                tostring(o.uGuid), tostring(o.nCurrentHealth),
                                tostring(o.nStartingHealth), tostring(o.nAttackers),
                                tostring(o.nDefenders), tostring(o.nRusherQuota),
                                out, done, black)
                        end
                        return s",
                    )
                    .eval()
                    .unwrap_or_default();
                if !outposts.is_empty() {
                    eprintln!("outposts census: {outposts}");
                }
            }
            // The scripts' own interface runs too: its animations finish
            // and their callbacks run (`MrxGuiCinematic.ShowMovie` plays
            // a cutscene's movie only once its fade-in animation is done,
            // and the contract waits on the movie's end: PmcCon002's
            // 10_BRV_J and PmcCon003's 12_CAR_J never ended, rounds 23
            // and 28).
            m2_game::gui_runtime::tick(mission.lua(), f64::from(STEP));
            (self.cover).step(m2_game::gui_runtime::player_cover(mission.lua()));
            lines.extend(mission.take_log());
            // The parts' states applied last step: what they hid no
            // longer keeps the object alive (0x82289020's shown-piece
            // test), what they showed does again.
            for a in game.scene.props.take_applied() {
                if let Some(c) = &mut self.part_destroy_check {
                    c.landed(&a);
                }
                let w = mission.world();
                let mut w = w.borrow_mut();
                let hidden = w.hidden_nodes.entry(a.entity).or_default();
                hidden.extend(a.hidden.iter().copied());
                for n in &a.shown {
                    hidden.remove(n);
                }
            }
            let commands = mission.take_commands();
            let raised = mission.world().borrow_mut().alarms.take_raised();
            for tower in raised {
                let r = alarm_raised(game, mission, &self.prop_nodes, tower, &commands);
                self.alarms_raised.push(r);
            }
            if let Some(h) = &mut self.hijack
                && !h.follow(game, mission, &commands)
            {
                self.hijack = None;
                game.input_locked = false;
            }
            for c in commands {
                // Seated by the scripts in the driver's seat of one of theirs
                // with an action hijack (PmcCon004's `DockAttack`:
                // `Vehicle.Enter(mi35, hero, "d")`, 50 m from it): the
                // hijack plays ([`crate::ridehijack`]; inferred, the
                // engine's own seating is not read).
                if let Command::EnterVehicle {
                    guid,
                    vehicle,
                    seat,
                    ..
                } = &c
                    && *guid == PLAYER
                    && seat.eq_ignore_ascii_case("d")
                    && self.hijack.is_none()
                    && let Some((t, e)) = ridehijack::entrance(game, mission, *vehicle)
                    && let Some(h) = RideHijack::start(mission, *vehicle, &t, &e)
                {
                    game.input_locked = true;
                    self.hijack = Some(h);
                    continue;
                }
                match &c {
                    Command::Say { id, speaker, cue } => {
                        // The player's own lines (and the radio) are flat.
                        let at = speaker.filter(|&g| g != PLAYER).and_then(|g| {
                            let w = mission.world().borrow();
                            w.objects.get(&g).map(|o| Vec3::from_array(*o.position))
                        });
                        self.lines.push((*id, cue.clone(), at));
                    }
                    Command::Hush(id) => self.hushed.push(*id),
                    Command::VoiceBank { name, load } => {
                        self.voice_banks.push((name.clone(), *load));
                    }
                    Command::CueSound { at: None, cue } => {
                        // The scripts' countdown ticks each minute (`MrxTimer`'s cue):
                        // autoplay hurries while it runs.
                        if cue.starts_with("ui_HUD_Timer_") && cue != "ui_HUD_Timer_End" {
                            game.countdown_tick = true;
                        }
                        self.sounds.push((cue.clone(), false));
                    }
                    Command::StopSound { at: None, cue } => self.sounds.push((cue.clone(), true)),
                    // On an object: heard where it is, and moving with it
                    // (the 360's `Sound.CueSound`, 0x82340F08, posts the
                    // object and the cue to the sound queue 0x83224D60,
                    // whose handler 0x8235ED50 starts the cue on the object
                    // by 0x8236C0D8).
                    Command::CueSound { at: Some(g), cue }
                    | Command::StopSound { at: Some(g), cue } => {
                        let stop = matches!(c, Command::StopSound { .. });
                        let at = {
                            let w = mission.world().borrow();
                            w.objects.get(g).map(|o| Vec3::from_array(*o.position))
                        };
                        let at = at.unwrap_or_else(|| game.focus());
                        eprintln!(
                            "object sound: {cue} on {g:#x} {} at {at:.1}",
                            if stop { "stops" } else { "starts" }
                        );
                        if let Some(check) = &mut self.object_sound_check {
                            check.heard(*g, stop);
                        }
                        self.object_sounds.push((*g, cue.clone(), stop, at));
                    }
                    Command::FadeSound {
                        category,
                        level,
                        seconds,
                    } => match m2_engine::Category::named(category) {
                        Some(category) => self.fades.push(crate::sound::CategoryChange::Fade {
                            category,
                            level: *level,
                            seconds: *seconds,
                        }),
                        None => eprintln!("mission: no sounds of category {category} to fade"),
                    },
                    Command::PitchSound {
                        category,
                        pitch,
                        seconds,
                    } => match m2_engine::Category::named(category) {
                        Some(category) => self.fades.push(crate::sound::CategoryChange::Pitch {
                            category,
                            pitch: *pitch,
                            seconds: *seconds,
                        }),
                        None => eprintln!("mission: no sounds of category {category} to pitch"),
                    },
                    Command::InputEnabled(on) => {
                        eprintln!("mission: controls {}", if *on { "on" } else { "off" });
                        crate::warmup::controls(*on);
                        game.input_locked = !on;
                    }
                    Command::HealthClamp(on) => {
                        eprintln!("mission: health clamp {on}");
                        game.combat.health_clamp = *on;
                    }
                    // The scripts revived her (the sickbay's
                    // `RiseFromYourGrave`): she gets up where they put her.
                    Command::Revive { guid, health } if *guid == PLAYER => {
                        eprintln!(
                            "death: the scripts revive her with {health:.1} at {:.0} (the sickbay's RiseFromYourGrave)",
                            game.focus()
                        );
                        game.combat.revive_hp = Some(*health);
                    }
                    // A retry load: the world's resets, ahead of what the
                    // scripts do with the save (0x8230C740).
                    Command::LoadReset => {
                        eprintln!("mission: load reset");
                        game.reset_for_load();
                    }
                    Command::SurvivalMode { on, beat } => {
                        eprintln!("mission: survival mode {on}");
                        if *on != game.combat.survival {
                            eprintln!(
                                "combat: survival mode {} (the scripts)",
                                if *on { "on" } else { "off" }
                            );
                            // The beat flag goes with a change only
                            // (0x8243AED8).
                            game.combat.survival_beat = *beat;
                        }
                        game.combat.survival = *on;
                    }
                    Command::SetHealth { guid, health } if *guid == PLAYER => {
                        eprintln!(
                            "mission: scripts set her health {:.1} -> {health:.1}",
                            game.combat.hp
                        );
                        game.combat.hp = health.clamp(0.0, game.combat.max_hp);
                    }
                    // The score, unless a radio near her plays over it.
                    Command::Music(cue) => {
                        if self.radio.score_plays(cue) {
                            self.music = Some(cue.clone());
                            self.music_at = None;
                        }
                    }
                    Command::Reverb(preset) => self.reverb = Some(preset.clone()),
                    Command::MasterVolume { volume, seconds } => {
                        self.master_volumes.push((*volume, *seconds));
                    }
                    Command::Ported(m2_game::ported_player::PortedCommand::ListenerLocked(on)) => {
                        self.listener_locked = *on;
                    }
                    // Her GPS destination is the HUD's to forget.
                    Command::Ported(m2_game::ported_player::PortedCommand::ClearGps) => {
                        eprintln!("gps: the scripts clear her destination");
                        game.gps_clears += 1;
                    }
                    // The briefings' closer, sharper shadows.
                    Command::ShadowBaseDistance(d) => {
                        eprintln!("mission: shadow base distance {d}");
                        game.shadow_base = *d;
                    }
                    Command::Ambience { name, on } => {
                        self.ambiences.push((m2_assets::name_hash(name), *on));
                    }
                    Command::Invincible { guid, on } if *guid == PLAYER => {
                        game.combat.invincible = *on;
                    }
                    // Only written down, for the log ([`crate::held_watch`]).
                    Command::Invincible { guid, on } => {
                        game.scene.people.watch.note_invincible(*guid, *on);
                    }
                    // Kept from dying, though hurt (`Object.SetUnkillable`:
                    // the PMC's support planes, `SupportAirPlane`): her, a
                    // person, or a vehicle.
                    Command::Unkillable { guid, on } => {
                        if *guid == PLAYER {
                            game.combat.unkillable_her = *on;
                        } else {
                            if *on {
                                game.combat.unkillable.insert(*guid);
                            } else {
                                game.combat.unkillable.remove(guid);
                            }
                            game.scene.people.set_unkillable(*guid, *on);
                        }
                    }
                    // A body the scripts keep, or let go
                    // (`Human.SetAllowCorpseCleanup`).
                    Command::CorpseCleanup { guid, allow } => {
                        game.scene.people.set_corpse_cleanup(*guid, *allow);
                    }
                    // The shooting gallery holds her fire till it starts
                    // (`MrxShootingGallery`: `Human.SetFireLock`).
                    Command::FireLock { guid, on } if *guid == PLAYER => {
                        eprintln!(
                            "mission: her fire is {}",
                            if *on { "locked" } else { "free" }
                        );
                        game.combat.fire_lock = *on;
                    }
                    // `Player.SetScopeEnabled` (MrxState, MrxGuiSatellite,
                    // MrxGuiHudMessage): scopes off while any of them asks.
                    Command::ScopeEnabled(on) => {
                        game.combat.scope_off = !*on;
                    }
                    // Her weapons, as the contract's scripts hand them out:
                    // fresh ones come with nothing in reserve.
                    Command::Loadout { who, weapons } if *who == PLAYER => {
                        eprintln!(
                            "mission: her loadout is now {weapons:?}; her grenades, C4 and mines \
                             start at 0 until the scripts give them a reserve (the explosives \
                             box shows 0 till then)"
                        );
                        let arms = game.scene.arms();
                        game.combat.scripted_weapons(arms, weapons);
                        game.combat.scripted_loadout = true;
                    }
                    Command::Reserve {
                        who,
                        weapon,
                        rounds,
                    } if *who == PLAYER => {
                        eprintln!("mission: scripts give her {weapon} {rounds} in reserve");
                        game.combat.scripted_loadout = true;
                        if weapon.eq_ignore_ascii_case(GRENADE) {
                            game.combat.grenades = (*rounds).min(combat::MAX_GRENADES);
                        } else if weapon.eq_ignore_ascii_case("C4") {
                            game.combat.charges = *rounds;
                        } else if weapon.eq_ignore_ascii_case("Proximity Mine") {
                            game.combat.mines = *rounds;
                        } else if let Some(s) = game
                            .combat
                            .smoke
                            .as_mut()
                            .filter(|s| s.name.eq_ignore_ascii_case(weapon))
                        {
                            s.rounds = *rounds;
                        } else if weapon.eq_ignore_ascii_case(&game.combat.rifle.name)
                            && !weapon.eq_ignore_ascii_case(CARBINE)
                        {
                            // Clips of the gun she was handed (`Weapon.
                            // SetReserveAmmo` of `GetMaxReserveAmmo`: the
                            // Assault Rifle's 7), as for the carbine.
                            game.combat.rifle_rounds.stored = *rounds * game.combat.rifle.clip;
                        } else if weapon.eq_ignore_ascii_case(CARBINE) {
                            game.combat.rifle_rounds.stored =
                                (*rounds * combat::RIFLE_CLIP).min(combat::RIFLE_SPARE);
                        } else if game.combat.second.is_some()
                            && weapon.eq_ignore_ascii_case(&game.combat.launcher.name)
                        {
                            // Clips of the launcher she was handed, as for
                            // a gun in the rifle's place.
                            let clip = game.combat.launcher.clip.max(1);
                            if let Some(r) = game.combat.launcher_rounds.as_mut() {
                                r.stored = *rounds * clip;
                            }
                        }
                    }
                    // The scripts anchor someone (`Ai.Anchor`): to the
                    // object or the point they name, else where the
                    // person stands (from the 360 code, 82310EB8).
                    Command::Anchor {
                        guid,
                        radius,
                        target,
                        at,
                    } => {
                        let place = target
                            .and_then(|t| {
                                mission
                                    .world()
                                    .borrow()
                                    .objects
                                    .get(&t)
                                    .map(|o| *o.position)
                            })
                            .or(*at)
                            .map(Vec3::from);
                        let done = game.scene.people.anchor(*guid, place, *radius);
                        eprintln!(
                            "mission: {guid:#x} is anchored within {radius} m of {place:.1?}{}",
                            if done {
                                ""
                            } else {
                                ": not in play, and no place given"
                            }
                        );
                    }
                    // The scripts' changes to an object's attached
                    // spawners: which of them send anyone, and how often.
                    Command::TweakSpawners { guid, record } => {
                        eprintln!(
                            "mission: the spawners of {guid:#x} are changed: groups off {:?}",
                            (0..8).filter(|&g| record.off(g)).collect::<Vec<_>>()
                        );
                        game.scene.people.tweak_spawners(*guid, (**record).clone());
                    }
                    Command::DropWeapon { who, weapon } => {
                        eprintln!("mission: {who:#x} lets go of their {weapon}");
                    }
                    // The retry save stays in memory, kept by the scripts'
                    // side ([`Mission::keep_retry`]): the 360 never writes
                    // it as a user save (0x8230C4A8).
                    Command::Save { slot } if slot == m2_game::api::RETRY => {
                        eprintln!(
                            "mission: the scripts take the retry save (kept in memory: {})",
                            mission.has_retry()
                        );
                    }
                    Command::Save { slot } => {
                        eprintln!("mission: the scripts ask for a save ({slot})");
                        self.saves.push(slot.clone());
                    }
                    // An `AiBehavior` switch the scripts set on a person
                    // (`Ai.SetState`): their fighting goes by it.
                    Command::AiState { guid, state, on }
                        if game.scene.people.set_ai_state(*guid, state, *on) =>
                    {
                        eprintln!("mission: {guid:#x}'s {state} is {on}");
                    }
                    _ => {}
                }
                support_item(&c);
                strike(game, &c);
                fly(game, mission, &mut self.landed, &c);
                let changed = part_state_changes(game, &c);
                if obey(game, mission, &mut self.vehicles, &c) {
                    self.ashore = ASHORE_TRIES;
                }
                if let Some(c) = &mut self.part_destroy_check {
                    c.changes += changed.len() as u32;
                    for &(g, machine, state) in &changed {
                        c.entered(game, g, machine, state);
                    }
                }
                for (g, machine, state) in changed {
                    eprintln!(
                        "nodedamage: {g:#x} part {machine:#x} to state {state:#x}: OnStateChange"
                    );
                    mission.object_state_changed(g, machine, state);
                }
                if let Command::Spawn { what, position, .. } = &c {
                    crate::mines::spawned(game, what, Vec3::from(*position));
                }
                if c == Command::Notify("Pg.ContractCompleted".into()) {
                    self.completed = Some(0.0);
                    self.failed = false;
                    self.contracts += 1;
                    // The contract's locked pursuits end with it, and so do
                    // the helicopters they sent (invented: they landed in
                    // the villa she had just taken).
                    game.scene.people.clear_scripted_pursuit();
                    self.reinforcements.call_off();
                    eprintln!(
                        "mission: contract done: its pursuits end, their helicopters turn back"
                    );
                    log_recruits(mission, "contract completed");
                }
                if c == Command::Notify("Pg.ContractCancelled".into()) {
                    self.cancelled += 1;
                    if std::mem::take(&mut self.death_heard) && game.combat.down > 0.0 {
                        self.cancelled_by_death += 1;
                    }
                    self.failed = true;
                    eprintln!("mission: contract cancelled ({} so far)", self.cancelled);
                    // Who cancelled it: the scripts' call stack.
                    let from = std::mem::take(&mut mission.world().borrow_mut().cancelled_from);
                    for stack in from {
                        for frame in stack.lines() {
                            eprintln!("mission: cancelled from {frame}");
                        }
                    }
                }
            }
            if let Some(line) = tutorial(mission) {
                self.tutorial = line;
            }
            crate::spans::time("scripts: markers", || {
                follow_markers(game, mission, &mut self.marked, &mut self.markers_logged);
                let w = mission.world().borrow();
                let height = |g: u32| building_height(&game.scene, g);
                for (handle, lift) in lift_markers(&w.hud, &mut self.marker_lifts, height) {
                    let Some(m) = w.hud.markers.get(&handle) else {
                        continue;
                    };
                    let g = m.target.unwrap_or_default();
                    let Some(o) = w.objects.get(&g) else {
                        continue;
                    };
                    eprintln!(
                        "mission: marker {} on {:?} ({g:#x}) raised {lift:.1} m, its body's \
                         height, over {:.1}, {:.0} m from her",
                        m.icon,
                        o.name,
                        Vec3::from(o.position),
                        Vec3::from(o.position).distance(game.focus()),
                    );
                }
                let place = |g: u32| {
                    let o = w.objects.get(&g)?;
                    Some((o.name.clone(), Vec3::from(o.position)))
                };
                for line in (self.blips_logged).look(&w.hud.radar, place, game.focus(), STEP) {
                    eprintln!("{line}");
                }
            });
            if let Some(job) = &mut self.job {
                for line in job.update(mission, game.focus(), STEP) {
                    eprintln!("{line}");
                    lines.push(line);
                }
            }
            crate::spans::time("scripts: props", || break_props(game, mission));
            let w = mission.world().borrow();
            if let Some(m) = w.hud.messages.last() {
                self.message = Some((m.clone(), mission.text(&m.text), 0.0));
            }
            drop(w);
            mission.world().borrow_mut().hud.messages.clear();
        }
        self.write(lines);
    }

    /// Whether the scripts' "player joined" callback is called for her
    /// (it is unless `--no-script-join`).
    pub fn with_script_join(self, script_join: bool) -> Self {
        Self {
            script_join,
            ..self
        }
    }

    fn begin(&mut self, data: GameData, game: &mut Game) {
        let at = game
            .scene
            .player
            .as_ref()
            .map_or([0.0; 3], |p| p.character.position.to_array());
        match Mission::new(data, game.scene.hero.name(), at) {
            Ok(mut mission) => {
                set_hero(&mut mission, game.scene.hero, game.combat.max_hp, "mission");
                mission.fly_deliveries();
                if let Err(e) = mission.run(RADAR_REGIONS, "radar regions") {
                    self.write([format!("radar regions: {e}")]);
                }
                if let Err(e) = mission.run(HUD_CALLS, "hud calls") {
                    self.write([format!("hud calls: {e}")]);
                }
                if let Err(e) = mission.run(DIALOG_BOXES, "dialog boxes") {
                    self.write([format!("dialog boxes: {e}")]);
                }
                if let Err(e) = mission.run(TRESPASS, "trespass") {
                    self.write([format!("trespass: {e}")]);
                }
                if let Err(e) = mission.run(RESTORED_SUPPORT, "restored support") {
                    self.write([format!("restored support: {e}")]);
                }
                for (name, code) in std::mem::take(&mut self.drivers) {
                    if let Err(e) = mission.run(&code, &name) {
                        self.write([format!("{name}: {e}")]);
                    }
                }
                if self.movies {
                    mission.hold_movies();
                } else {
                    mission.retry_teleports();
                }
                mission.set_subtitles(self.subtitles);
                mission.set_tutorials(self.tutorials);
                let (invert, rumble, autosave) = self.profile_options;
                mission.set_profile_options(invert, rumble, autosave);
                if let Some((to, briefing)) = &self.skip_to {
                    mission.set_skip_mission(to, *briefing);
                    self.write([format!("skip to: {to} (briefing {briefing})")]);
                    self.spawn_tries = ASHORE_TRIES;
                }
                let loaded = self.saved.is_some();
                let pmc = self.saved.take().and_then(|save| {
                    let mut save = *save;
                    let pmc = save.pmc.take();
                    let scripts = save.scripts.take();
                    // The world's part of the 360's load (0x8230C740);
                    // her place, health and weapons are the scripts'.
                    game.reset_for_load();
                    match scripts {
                        Some(text) => {
                            mission.load_save(text);
                            None
                        }
                        None => pmc,
                    }
                });
                mission.set_script_join(self.script_join);
                mission.start();
                if let Some((to, _)) = &self.skip_to {
                    // What the scripts' skip is meant to hand her there,
                    // to set against what she holds on arrival.
                    self.write([match m2_game::cheat::stockpile(mission.lua(), to) {
                        Some(s) => format!("skip to: {to}'s cheat stockpile: {}", s.summary()),
                        None => format!("skip to: no cheat stockpile for {to}"),
                    }]);
                }
                // Her own interface, made in the scripts' state as the game
                // makes it, one state for all its scripts: the HUD's
                // layouts and the PDA, loaded as the GUI runtime ticks
                // (`MrxGuiManager.CreateGui`, `PdaLoaded`). Not drawn from
                // here (the game HUD's thread draws its own copy); the
                // mission's scripts find them: `Munitions.PickupMunitions`
                // updates the PDA's support page, and without one it
                // stopped ("No PDA found") and JetCon001's bunker busters
                // never counted.
                // The joined callback has made it
                // (`MrxPlayer.OnPlayerJoined`), unless no callback was
                // registered by now.
                if mission.player_joined() {
                    self.write(["player joined: her interface is the scripts' own".to_owned()]);
                } else if let Err(e) = mission.run(
                    "MrxGuiManager.CreateGui(Player.GetLocalPlayer())",
                    "create gui",
                ) {
                    eprintln!("mission: her interface: {e}");
                }
                if self.movies && self.end_skip {
                    // The movies wait for the game, so the scripts' skip
                    // mode has done its part.
                    mission.end_skip_mode();
                } else if self.movies {
                    eprintln!("mission: the scripts' skip mode stays on (--skip-mode-on)");
                }
                let lines = mission.take_log();
                for c in mission.take_commands() {
                    // The start-up script loads the characters' voice banks
                    // (`vo_Ewan.english` and 27 more, from a mission log):
                    // the sound reads them as it does any later one.
                    if let Command::VoiceBank { name, load } = &c {
                        self.voice_banks.push((name.clone(), *load));
                    }
                    if obey(game, &mission, &mut self.vehicles, &c) {
                        self.ashore = ASHORE_TRIES;
                    }
                }
                self.write(lines);
                self.state = State::Running(Box::new(mission));
                if let Some(pmc) = pmc {
                    self.restore(&pmc);
                }
                if loaded {
                    self.since_load = Some(0.0);
                }
            }
            Err(e) => self.fail(format!("could not start the scripts: {e}")),
        }
    }

    fn fail(&mut self, why: String) {
        eprintln!("mission: {why}");
        self.write([why.clone()]);
        self.state = State::Failed(why);
    }

    /// The context actions on offer: on what, and where it stands (a
    /// person where they are in play, else where the scripts have them).
    pub fn offers(&self, game: &Game) -> Vec<crate::autoplay::ActionAt> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        mission
            .context_actions()
            .into_iter()
            .filter_map(|(g, at, _, reach)| {
                let person = game
                    .scene
                    .people
                    .npcs
                    .iter()
                    .find(|n| n.spawn == Some(g))
                    .map(|n| n.character.position);
                // One about an object's box: she goes for its middle as
                // for one with no reach given (the bot's own way).
                let reach = if reach < 0.0 { CONTEXT_REACH } else { reach };
                Some((g, person.or_else(|| at.map(Vec3::from))?, reach))
            })
            .collect()
    }

    /// The first context action on offer whose prompt reads `text` (as
    /// shown, any case): its object and where that stands. For
    /// `--context`.
    pub fn context_spot(&self, text: &str) -> Option<(u32, Vec3)> {
        let State::Running(mission) = &self.state else {
            return None;
        };
        let text = text.to_ascii_lowercase();
        mission
            .context_actions()
            .into_iter()
            .filter(|(_, _, id, _)| mission.text(id).to_ascii_lowercase().contains(&text))
            .find_map(|(g, at, _, _)| Some((g, Vec3::from(at?))))
    }

    /// Scripted voice lines to play (id, cue, where said) and to stop,
    /// since the last call.
    pub fn take_lines(&mut self) -> (Vec<ScriptLine>, Vec<u32>) {
        (
            std::mem::take(&mut self.lines),
            std::mem::take(&mut self.hushed),
        )
    }

    /// Voice banks the scripts loaded or let go since the last call.
    pub fn take_voice_banks(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.voice_banks)
    }

    /// Sound category fades and pitches the scripts asked for since the
    /// last call.
    pub fn take_fades(&mut self) -> Vec<crate::sound::CategoryChange> {
        std::mem::take(&mut self.fades)
    }

    /// Interface sounds the scripts cued since the last call.
    /// The sounds the scripts cued on objects since last asked: the
    /// object, the cue, whether it is to stop, and where the object is.
    pub fn take_object_sounds(&mut self) -> Vec<(u32, String, bool, Vec3)> {
        std::mem::take(&mut self.object_sounds)
    }

    /// The alarms raised since last asked, for the log.
    pub fn take_alarms_raised(&mut self) -> Vec<crate::alarm_log::AlarmRaised> {
        std::mem::take(&mut self.alarms_raised)
    }

    /// Where object `guid` of the scripts' world is now.
    pub fn object_at(&self, guid: u32) -> Option<Vec3> {
        let State::Running(mission) = &self.state else {
            return None;
        };
        let w = mission.world().borrow();
        w.objects.get(&guid).map(|o| Vec3::from_array(*o.position))
    }

    pub fn take_sounds(&mut self) -> Vec<(String, bool)> {
        std::mem::take(&mut self.sounds)
    }

    /// The music cue to switch to, if the scripts changed it.
    pub fn take_music(&mut self) -> Option<Option<String>> {
        self.music.take()
    }

    /// The music ran out: a radio playing goes on to its next song.
    pub fn music_ended(&mut self) {
        self.radio.ran_out();
    }

    /// Where the music last switched to plays from, and how far it
    /// carries: a radio's place and reach; `None` for the score.
    pub fn music_at(&self) -> Option<(Vec3, f32)> {
        self.music_at
    }

    /// The master volume fades the scripts asked for since last asked
    /// (`Sound.SetMasterVolume`: level, seconds), in order.
    pub fn take_master_volumes(&mut self) -> Vec<(f32, f32)> {
        std::mem::take(&mut self.master_volumes)
    }

    /// Whether the scripts have the listener locked
    /// (`Sound.LockListenerPosition`).
    pub fn listener_locked(&self) -> bool {
        self.listener_locked
    }

    /// The reverb to switch to, if the scripts changed it.
    pub fn take_reverb(&mut self) -> Option<Option<m2_engine::reverb::ReverbPreset>> {
        self.reverb.take()
    }

    /// The ambiences the scripts cued (true) or stopped
    /// (`Sound.CueAmbience`, `Sound.StopAmbience`) since last asked, by
    /// name hash, in order.
    pub fn take_ambiences(&mut self) -> Vec<(u32, bool)> {
        std::mem::take(&mut self.ambiences)
    }

    /// Whether the scripts have the ambience silenced
    /// (`Sound.SilenceAmbience`).
    pub fn ambience_silenced(&self) -> bool {
        let State::Running(m) = &self.state else {
            return false;
        };
        m.world().borrow().sound.ambience_silenced
    }

    /// Scripted line `id` lasts `seconds`.
    pub fn line_length(&mut self, id: u32, seconds: f32) {
        if let State::Running(m) = &mut self.state {
            m.line_length(id, f64::from(seconds));
        }
    }

    /// She is `hero` from now on, whole at `max` health: the running
    /// scripts' player takes their name, labels and health (see
    /// [`set_hero`]). Scripts still loading start as whoever she is then.
    pub fn set_hero(&mut self, hero: Hero, max: f32) {
        if let State::Running(m) = &mut self.state {
            set_hero(m, hero, max, "mission");
            let lines = m.take_log();
            self.write(lines);
        }
    }

    /// The scripts are running (not still loading, not failed).
    pub fn running(&self) -> bool {
        matches!(self.state, State::Running(_))
    }

    /// How many objects the scripts' world holds, and how many of them
    /// carry labels (the `pace:` line's: the scripts' per-tick passes
    /// cost as many as there are).
    pub fn object_counts(&self) -> Option<(usize, usize)> {
        let State::Running(m) = &self.state else {
            return None;
        };
        let w = m.world().borrow();
        let labelled = w
            .objects
            .values()
            .filter(|o| !o.labels().is_empty() || !o.label_hashes().is_empty())
            .count();
        Some((w.objects.len(), labelled))
    }

    /// Whether the scripts let her grapple (`Player.SetGrappleEnabled`).
    pub fn grapple_enabled(&self) -> bool {
        matches!(&self.state, State::Running(m) if m.grapple_enabled())
    }

    /// Tells the scripts whether she is on her grappling hook's line.
    pub fn set_grappling(&mut self, on: bool) {
        if let State::Running(m) = &mut self.state {
            m.set_grappling(on);
        }
    }

    /// The scripts' vehicles in play: label, and where it stands if
    /// placed.
    pub fn vehicles(game: &Game) -> Vec<(String, Option<Vec3>)> {
        let physics = game.scene.world.as_ref().map(|w| &w.physics);
        game.scene
            .vehicles
            .iter()
            .filter(|v| v.guid.is_some())
            .map(|v| {
                let at =
                    v.id.zip(physics)
                        .and_then(|(id, p)| p.vehicle_transform(id))
                        .map(|m| m.transform_point3(Vec3::ZERO));
                (v.spec.label.clone(), at)
            })
            .collect()
    }

    /// A readable account of where the mission stands, for screenshot
    /// runs: the state layers loaded, and each marker with what stands at
    /// it (a soldier of the island, one of the scripts' vehicles).
    pub fn report(&self, game: &Game) -> Vec<String> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let layers: Vec<String> = mission
            .loaded_layers()
            .into_iter()
            .filter(|n| !m2_game::layers::LayerState::is_static(n))
            .collect();
        out.push(format!("state layers loaded: {}", layers.join(", ")));
        let at = game.focus();
        let w = mission.world().borrow();
        let spawns = game
            .scene
            .world
            .as_ref()
            .map(|w| w.index.spawns.as_slice())
            .unwrap_or_default();
        for m in w.hud.markers.values() {
            let Some(g) = m.target else { continue };
            let Some(o) = w.objects.get(&g) else {
                out.push(format!("marker {} on {g:#x}: no such object", m.icon));
                continue;
            };
            let p = Vec3::from(o.position);
            let mut what = Vec::new();
            if let Some(s) = spawns.iter().find(|s| s.entity == g) {
                what.push(format!(
                    "spawn {:?} {:.1} m off",
                    s.name,
                    s.position.distance(p)
                ));
            }
            if let Some(n) = game.scene.people.npcs.iter().find(|n| n.spawn == Some(g)) {
                what.push(format!(
                    "soldier {} at {:.1} ({}, {}, {})",
                    if n.alive { "alive" } else { "dead" },
                    n.character.position,
                    game.scene.people.kinds[n.kind].role,
                    if n.landed { "landed" } else { "not landed" },
                    n.doing()
                ));
            }
            if game.scene.people.all_killed().contains(&g) {
                what.push("killed".into());
            }
            if let Some((prop, loaded)) = game.scene.props.get(g) {
                what.push(format!(
                    "model {:08x} at {:.1}{}{}",
                    prop.model,
                    prop.position,
                    if loaded { "" } else { " (loading)" },
                    if prop.wrecked { ", wrecked" } else { "" }
                ));
            }
            if let Some(v) = game.scene.vehicles.iter().find(|v| v.guid == Some(g)) {
                what.push(format!(
                    "vehicle {} {}",
                    v.spec.label,
                    if v.id.is_some() {
                        "placed"
                    } else {
                        "not placed"
                    }
                ));
            }
            // Who else stands within a few metres of it.
            let near: Vec<String> = game
                .scene
                .people
                .npcs
                .iter()
                .filter(|n| n.spawn != Some(g) && n.character.position.distance(p) < MARK_NEAR)
                .map(|n| {
                    format!(
                        "{} {:.1} m off{}",
                        game.scene.people.kinds[n.kind].role,
                        n.character.position.distance(p),
                        if n.alive { "" } else { " (dead)" }
                    )
                })
                .collect();
            if !near.is_empty() {
                what.push(format!("near it: {}", near.join(", ")));
            }
            out.push(format!(
                "marker {} on {:?} ({g:#x}) at {p:.1}, {:.0} m away, {}: {}",
                m.icon.trim_start_matches("HUD_objective_"),
                o.name,
                p.distance(at),
                if o.alive { "alive" } else { "dead" },
                if what.is_empty() {
                    "nothing of the island's there".to_owned()
                } else {
                    what.join("; ")
                }
            ));
        }
        // Story characters: who stands, and the spawns that should.
        let people = &game.scene.people;
        for n in people.npcs.iter().filter(|n| n.held) {
            out.push(format!(
                "story character {} at {:.1}, {}, {}, {}",
                people.kinds[n.kind].role,
                n.character.position,
                if n.landed { "landed" } else { "not landed" },
                if n.alive { "alive" } else { "dead" },
                n.doing()
            ));
        }
        // A story character's template is one word (Carmona), a soldier's
        // several; those within reach.
        let story = |s: &&m2_engine::world::SpawnPoint| {
            s.model.is_some()
                && s.template.as_deref().is_some_and(|t| !t.contains(' '))
                && s.position.distance(at) < STORY_REACH
        };
        for s in spawns.iter().filter(story) {
            if !people.npcs.iter().any(|n| n.spawn == Some(s.entity)) {
                out.push(format!(
                    "story spawn {:?} ({:08x}) at {:.1}, {:.0} m away: not standing{}",
                    s.name,
                    s.entity,
                    s.position,
                    s.position.distance(at),
                    if people.layer_in(s.layer) {
                        ""
                    } else {
                        " (its layer is out)"
                    }
                ));
            }
        }
        out.push(format!("props: {}", game.scene.props.counts()));
        out
    }

    /// The scripts' objects carrying label `label`, and where each is.
    pub fn labelled(&self, label: &str) -> Vec<(u32, Vec3)> {
        let State::Running(m) = &self.state else {
            return Vec::new();
        };
        m.labelled(label)
            .into_iter()
            .map(|(g, at)| (g, Vec3::from(at)))
            .collect()
    }

    /// Runs `code` in the mission's scripts (a test harness's line).
    pub fn run_lua(&mut self, code: &str) {
        if let State::Running(m) = &mut self.state
            && let Err(e) = m.run(code, "harness")
        {
            eprintln!("mission: harness code failed: {e}");
        }
    }

    /// A guid the scripts keep in global `name` (a test driver's
    /// `__m2_test_target`), if the mission runs and it is one.
    pub fn global_guid(&self, name: &str) -> Option<u32> {
        let State::Running(m) = &self.state else {
            return None;
        };
        let v: mlua::Value = m.lua().globals().raw_get(name).ok()?;
        m2_game::events::as_guid(&v)
    }

    /// The markers the scripts have up, with what they are over; then the
    /// targets of the objectives on the map (`"objective"`) and of the
    /// radar's blips (`"radar"`) no marker is over.
    pub fn marks(&self) -> Vec<Mark> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        let w = mission.world().borrow();
        let on_pda = |g: u32| {
            w.hud
                .objectives
                .values()
                .find(|o| o.target == Some(g))
                .map(|o| MarkFor::Index(o.mission))
        };
        let secondary = mission
            .lua()
            .load(
                "local u = rawget(_G, 'MrxUtil')                  if type(u) ~= 'table' or type(u.GetSecondaryObjectiveRgb) ~= 'function' then return nil end                  return u.GetSecondaryObjectiveRgb()",
            )
            .eval::<(Option<f64>, Option<f64>, Option<f64>)>()
            .ok()
            .and_then(|(r, g, b)| Some([r? as u8, g? as u8, b? as u8]));
        let mark = |g: u32, kind: &str, for_mission: Option<MarkFor>, colour: Option<[u8; 3]>| {
            let o = w.objects.get(&g)?;
            Some(Mark {
                target: g,
                kind: kind.to_owned(),
                name: o.name.clone(),
                at: Vec3::from(o.position),
                alive: o.alive,
                mission: for_mission.or_else(|| on_pda(g)),
                secondary: colour.is_some() && colour == secondary,
            })
        };
        let mut out: Vec<Mark> = w
            .hud
            .markers
            .values()
            .filter_map(|m| {
                mark(
                    m.target?,
                    m.icon.trim_start_matches("HUD_objective_"),
                    (m.mission != "nil").then(|| MarkFor::Id(m.mission.clone())),
                    Some([m.colour[0], m.colour[1], m.colour[2]]),
                )
            })
            .collect();
        let others = w
            .hud
            .objectives
            .iter()
            .filter(|(name, _)| !name.ends_with("_PreMission"))
            .filter_map(|(_, o)| Some((o.target?, "objective")))
            .chain(
                w.hud
                    .radar
                    .values()
                    .filter_map(|b| Some((b.target?, "radar"))),
            );
        for (g, kind) in others {
            if !out.iter().any(|m| m.target == g)
                && let Some(m) = mark(g, kind, None, None)
            {
                out.push(m);
            }
        }
        out
    }

    /// The contract she is on (`MrxPlayState.GetCurrentMission`, its id
    /// without `Mission`) and its index in the mission data, if any.
    pub fn contract(&self) -> Option<(String, i64)> {
        let State::Running(mission) = &self.state else {
            return None;
        };
        current_contract(mission.lua())
    }

    /// The marks ([`marks`](Self::marks)) a player on the contract goes
    /// for: the objectives' (not the map's icons over the faction HQs'
    /// doors, `HUD_Outpost_GR`); of those, the contract's own while any
    /// is still to be done. (The jobs the flow unlocks put up markers of
    /// their own all over the island, which a player on a contract
    /// passes by.)
    pub fn contract_marks(&self) -> Vec<Mark> {
        let marks: Vec<Mark> = self
            .marks()
            .into_iter()
            .filter(|m| !m.kind.starts_with("HUD_"))
            .collect();
        let Some((id, index)) = self.contract() else {
            // Off a contract, on the job she was skipped to: its marks.
            if let (Some(job), State::Running(mission)) = (&self.job, &self.state)
                && job.view.active
            {
                return job.marks(marks, mission);
            }
            return marks;
        };
        let ours = |m: &Mark| match &m.mission {
            Some(MarkFor::Id(i)) => i.eq_ignore_ascii_case(&id),
            Some(MarkFor::Index(i)) => *i == index,
            None => false,
        };
        // The markers put up for the contract by name come first. The
        // objectives on the PDA count by the contract's index, which the
        // jobs' objectives shown during it share (round 20: PmcCon003's
        // "Get inside the PMC!" passed over for OilJob008's targets).
        let named =
            |m: &Mark| matches!(&m.mission, Some(MarkFor::Id(i)) if i.eq_ignore_ascii_case(&id));
        // A verify marker stays to do once its person is dead: the body is
        // verified (round 13: General Peng shot, then left for the jobs).
        let to_do = |m: &Mark| m.alive || m.kind == "verify";
        // A race running for the contract: its checkpoint now up, before
        // the markers named for the contract (PmcCon016 round 1: she went
        // for the pylons that only add time, and the race ran out at its
        // first checkpoint).
        if let Some(g) = self.contract_race() {
            let gate = marks.iter().find(|m| m.target == g).cloned().or_else(|| {
                let State::Running(mission) = &self.state else {
                    return None;
                };
                let w = mission.world().borrow();
                let o = w.objects.get(&g)?;
                Some(Mark {
                    target: g,
                    kind: "deliverable".to_owned(),
                    name: o.name.clone(),
                    at: Vec3::from(o.position),
                    alive: true,
                    mission: Some(MarkFor::Index(index)),
                    secondary: false,
                })
            });
            if let Some(gate) = gate {
                // The contract's timer targets near the gate are blown up
                // on the way: each adds time, which the race's own start
                // time doesn't cover (PmcCon016: 75 s for 27 gates, 15 s a
                // pylon; from the scripts). The reach is invented.
                let mut out: Vec<Mark> = marks
                    .iter()
                    .filter(|m| {
                        m.kind == "timer"
                            && m.alive
                            && named(m)
                            && m.at.distance(gate.at) < RACE_TIMER_NEAR
                    })
                    .map(|m| Mark {
                        kind: "destroy".to_owned(),
                        ..m.clone()
                    })
                    .collect();
                out.push(gate);
                return out;
            }
        }
        // The contract's active destroy objectives' targets the scripts
        // put no marker over, while what is named for it is only places
        // (PmcCon031 round 1: she stood 880 s at `MGStatueLoc` while its
        // 50 columns to bring down had no marker).
        if !marks
            .iter()
            .any(|m| m.alive && named(m) && m.kind != "objective")
        {
            let found = self.unmarked_targets(&marks, index);
            if !found.is_empty() {
                return found;
            }
            // A destroy objective by label only (`sTgtLabelFilter`, a
            // quota of anything carrying it): the scripts list and mark
            // no target, so the nearest that carry it now are hers to
            // destroy (PmcCon001 r2: "Kill Solano's Entourage" by "VZ",
            // 10 of them; she sat in the tank with nothing to do).
            let hunted = self.hunted(index);
            if !hunted.is_empty() {
                return hunted;
            }
        }
        let acts = self.contract_actions();
        if *self.acts_logged.borrow() != acts {
            eprintln!("mission: {id}'s action targets now {acts:x?}");
            *self.acts_logged.borrow_mut() = acts.clone();
        }
        if marks.iter().any(|m| to_do(m) && named(m)) {
            return marks.into_iter().filter(named).collect();
        }
        // None up for the contract: its active action objectives' targets,
        // which the scripts put no marker or blip over (PmcCon003's "Get
        // inside the PMC!" on `PlayerLocation_PMC`, round 16: she went
        // after the jobs' markers instead).
        let State::Running(mission) = &self.state else {
            return marks;
        };
        let w = mission.world().borrow();
        let found: Vec<Mark> = acts
            .iter()
            .filter_map(|&g| {
                // An entity the layers name but don't place as an object
                // (`PlayerLocation_PMC` in `vz_base`): at its entity's place.
                let (name, at, alive) = match w.objects.get(&g) {
                    Some(o) => (o.name.clone(), *o.position, o.alive),
                    None => (format!("{g:#x}"), *w.entities.get(&g)?, true),
                };
                Some(Mark {
                    target: g,
                    kind: "action".to_owned(),
                    name,
                    at: Vec3::from(at),
                    alive,
                    mission: Some(MarkFor::Index(index)),
                    secondary: false,
                })
            })
            .collect();
        drop(w);
        if !found.is_empty() {
            return found;
        }
        if marks.iter().any(|m| to_do(m) && ours(m)) {
            return marks.into_iter().filter(ours).collect();
        }
        // None for it at all (a race's jetski, whose marker's mission the
        // scripts give as a list): the primary objectives' marks. Not
        // those the scripts put up for no mission (the jobs' and the
        // island's treasures): between a contract's stages she went off
        // after `_global_treasures 97`, 230 m away (PmcCon031/032 round
        // 16), and the contract's timer ran out.
        let primary: Vec<Mark> = marks
            .iter()
            .filter(|m| !m.secondary && m.mission.is_some())
            .cloned()
            .collect();
        if primary.iter().any(|m| m.alive) {
            primary
        } else {
            marks.into_iter().filter(|m| m.mission.is_some()).collect()
        }
    }

    /// The nearest carriers of the labels of the contract's label-only
    /// destroy objectives ([`CONTRACT_LABELS`], [`hunt_order`]), as marks
    /// to destroy.
    fn hunted(&self, index: i64) -> Vec<Mark> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        let labels: Vec<u32> = match mission
            .lua()
            .load(CONTRACT_LABELS)
            .set_name("=contract labels")
            .eval::<Option<Vec<String>>>()
        {
            Ok(l) => l
                .unwrap_or_default()
                .iter()
                .map(|l| m2_assets::name_hash(l))
                .collect(),
            Err(e) => {
                eprintln!(
                    "mission: contract labels: {}",
                    m2_game::mission::first_lines(&e.to_string())
                );
                return Vec::new();
            }
        };
        if labels.is_empty() {
            return Vec::new();
        }
        let w = mission.world().borrow();
        let Some((me, her)) = w
            .player
            .and_then(|p| Some((p, Vec3::from(w.objects.get(&p)?.position))))
        else {
            return Vec::new();
        };
        let carried: Vec<(u32, Vec3, bool, Vec<u32>)> = w
            .objects
            .iter()
            .filter(|&(&g, _)| g != me)
            .map(|(&g, o)| (g, Vec3::from(o.position), o.alive, o.all_labels()))
            .collect();
        hunt_order(
            carried
                .iter()
                .map(|(g, at, a, l)| (*g, *at, *a, l.as_slice())),
            &labels,
            her,
        )
        .into_iter()
        .filter_map(|g| {
            let o = w.objects.get(&g)?;
            Some(Mark {
                target: g,
                kind: "destroy".to_owned(),
                name: o.name.clone(),
                at: Vec3::from(o.position),
                alive: true,
                mission: Some(MarkFor::Index(index)),
                secondary: false,
            })
        })
        .collect()
    }

    /// The standing targets of the current contract's active destroy
    /// objectives ([`CONTRACT_TARGETS`]) that no mark is over, as marks
    /// to destroy.
    fn unmarked_targets(&self, marks: &[Mark], index: i64) -> Vec<Mark> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        let found = contract_destroy_targets(mission);
        let w = mission.world().borrow();
        found
            .into_iter()
            .filter(|g| !marks.iter().any(|m| m.target == *g))
            .filter_map(|g| {
                let o = w.objects.get(&g).filter(|o| o.alive)?;
                Some(Mark {
                    target: g,
                    kind: "destroy".to_owned(),
                    name: o.name.clone(),
                    at: Vec3::from(o.position),
                    alive: true,
                    mission: Some(MarkFor::Index(index)),
                    secondary: false,
                })
            })
            .collect()
    }

    /// The checkpoint of the current contract's running race
    /// ([`CONTRACT_RACE`]), if one is running.
    fn contract_race(&self) -> Option<u32> {
        let State::Running(mission) = &self.state else {
            return None;
        };
        let g = mission
            .lua()
            .load(CONTRACT_RACE)
            .set_name("=contract race")
            .eval::<mlua::Value>()
            .ok()?;
        m2_game::events::as_guid(&g)
    }

    /// Where the checkpoint after the one up in the current contract's
    /// race stands ([`CONTRACT_RACE_NEXT`]), if the race has one.
    pub fn race_next(&self) -> Option<Vec3> {
        let State::Running(mission) = &self.state else {
            return None;
        };
        let g = mission
            .lua()
            .load(CONTRACT_RACE_NEXT)
            .set_name("=contract race next")
            .eval::<mlua::Value>()
            .ok()?;
        let g = m2_game::events::as_guid(&g)?;
        let w = mission.world().borrow();
        w.objects.get(&g).map(|o| Vec3::from(o.position))
    }

    /// The current contract's active deliveries, each with whether what
    /// it waits for is at its destination now ([`CONTRACT_DELIVERIES`]):
    /// by its region where it has one (the scripts' own test,
    /// `World::inside`), else within its radius of its place.
    pub fn deliveries(&self) -> Vec<crate::autoplay::Delivery> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        let Ok(found) = mission
            .lua()
            .load(CONTRACT_DELIVERIES)
            .set_name("=contract deliveries")
            .eval::<mlua::Table>()
        else {
            return Vec::new();
        };
        let w = mission.world().borrow();
        let place = |g: u32| w.objects.get(&g).map(|o| Vec3::from(o.position));
        // A player wildcard among the targets (`vTgtInclude =
        // Player.GetAllCharacters()`, VzaCon001's "Land on the beach")
        // stands for her, as the scripts' filter has it.
        let resolve = |g: u32| player_target(g, w.player);
        found
            .sequence_values::<mlua::Table>()
            .flatten()
            .filter_map(|d| {
                // Guids reach here as the scripts hold them: userdata.
                let guid_of = |k: &str| {
                    d.get::<mlua::Value>(k)
                        .ok()
                        .and_then(|v| m2_game::events::as_guid(&v))
                };
                let dest = guid_of("dest");
                let region = guid_of("region");
                let targets: Vec<u32> = d
                    .get::<Option<mlua::Table>>("targets")
                    .ok()
                    .flatten()
                    .map(|t| {
                        t.sequence_values::<mlua::Value>()
                            .flatten()
                            .filter_map(|v| m2_game::events::as_guid(&v))
                            .filter_map(resolve)
                            .collect()
                    })
                    .unwrap_or_default();
                let at = dest.and_then(place)?;
                let radius = d.get::<Option<f32>>("dist").ok().flatten();
                let xz = d.get::<bool>("xz").unwrap_or(false);
                let quota = d.get::<Option<usize>>("quota").ok().flatten().unwrap_or(1);
                let placed: Vec<(u32, Vec3, Option<bool>)> = targets
                    .iter()
                    .filter_map(|&t| {
                        let inside = region.and_then(|r| w.inside(t, r));
                        Some((t, place(t)?, inside))
                    })
                    .collect();
                let of_her = w.player.is_some_and(|her| targets.contains(&her));
                let enter = region.filter(|_| of_her).and_then(|g| {
                    let o = w.objects.get(&g)?;
                    let keep = crate::autoplay::Keep {
                        guid: g,
                        region: w.regions.get(&g)?.clone(),
                        centre: [o.position[0], o.position[2]],
                        yaw: o.yaw,
                    };
                    Some(crate::autoplay::enter_point(&keep, at))
                });
                Some(crate::autoplay::Delivery {
                    dest: dest?,
                    at,
                    radius,
                    xz,
                    quota,
                    targets: placed,
                    of_her,
                    enter,
                })
            })
            .collect()
    }

    /// The targets of the current contract's active action objectives
    /// (`MrxTaskObjectiveAction`, their `_uTgtObjFilter`), from the
    /// scripts' own tasks.
    fn contract_actions(&self) -> Vec<u32> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        let found = match mission
            .lua()
            .load(CONTRACT_ACTIONS)
            .set_name("=contract actions")
            .eval::<Option<mlua::Table>>()
        {
            Ok(found) => found,
            Err(e) => {
                eprintln!(
                    "mission: contract actions: {}",
                    m2_game::mission::first_lines(&e.to_string())
                );
                return Vec::new();
            }
        };
        found
            .into_iter()
            .flat_map(|t| {
                t.sequence_values::<mlua::Value>()
                    .flatten()
                    .collect::<Vec<_>>()
            })
            .filter_map(|v| m2_game::events::as_guid(&v))
            .collect()
    }

    /// Where the things are that the scripts wait for her to see
    /// (`Event.ObjectIsVisible`), as the game looks at them.
    pub fn sight_targets(&self, game: &Game) -> Vec<Vec3> {
        let State::Running(m) = &self.state else {
            return Vec::new();
        };
        let w = m.world().borrow();
        m.sight_watched()
            .into_iter()
            .filter_map(|g| {
                let o = w.objects.get(&g)?;
                Some(
                    game.scene
                        .props
                        .centre(g)
                        .unwrap_or(Vec3::from(o.position) + Vec3::Y * SIGHT_HEIGHT),
                )
            })
            .collect()
    }

    /// The objects the scripts wait to die, where each stands now: what
    /// they score (PmcCon018's vehicles and barrels).
    pub fn deaths_watched(&self, game: &crate::game::Game) -> Vec<(u32, Vec3)> {
        let State::Running(m) = &self.state else {
            return Vec::new();
        };
        let w = m.world().borrow();
        m.deaths_watched()
            .into_iter()
            .filter_map(|g| {
                let at = game
                    .scene
                    .vehicles
                    .iter()
                    .find(|v| v.guid == Some(g) && !v.wrecked)
                    .and_then(|v| {
                        let m = game
                            .scene
                            .world
                            .as_ref()?
                            .physics
                            .vehicle_transform(v.id?)?;
                        Some(m.w_axis.truncate())
                    })
                    .or_else(|| w.objects.get(&g).map(|o| Vec3::from(o.position)))?;
                Some((g, at))
            })
            .collect()
    }

    /// The regions she must not leave, as the scripts watch them
    /// (`Event.Boundary` on "exit": PmcCon034's out-of-bounds, which
    /// cancels it): each outline with where it is placed and its turn.
    pub fn kept_within(&self) -> Vec<crate::autoplay::Keep> {
        self.regions_watched(true)
    }

    /// The regions the scripts wait for her to come into (`Event.Boundary`
    /// on "enter"): a checkpoint's, or a boundary she has left while its
    /// out-of-bounds timer runs (PmcCon018's), which the autoplay tells
    /// apart by having kept her within it first.
    pub fn entries_watched(&self) -> Vec<crate::autoplay::Keep> {
        self.regions_watched(false)
    }

    fn regions_watched(&self, exits: bool) -> Vec<crate::autoplay::Keep> {
        let State::Running(m) = &self.state else {
            return Vec::new();
        };
        let w = m.world().borrow();
        let guids = if exits {
            m.exits_watched()
        } else {
            m.entries_watched()
        };
        guids
            .into_iter()
            // Not the static world's: its place names (`poi_*`) and
            // atmosphere regions (`rgn_atmo_*`) are watched on "exit" by
            // scripts that run whatever the contract, and keeping her in
            // them held her in the town she started in (the nightlies of
            // 11-28 to 12-01: ChiCon001-003 stood 600 s at the edge of
            // `poi_cumanafortress`, 100 m across). A contract's own bounds
            // are its state layer's (`vz_state_pmc`'s `LR_PMCOOB`,
            // `vz_state_pmccon018`'s `PMCCon018OutOfBounds`).
            .filter(|&g| !m.static_region(g))
            .filter_map(|g| {
                let (r, o) = (w.regions.get(&g)?, w.objects.get(&g)?);
                Some(crate::autoplay::Keep {
                    guid: g,
                    region: r.clone(),
                    centre: [o.position[0], o.position[2]],
                    yaw: o.yaw,
                })
            })
            .collect()
    }

    /// How many support calls the scripts have turned down so far
    /// (`MrxSupport.DenialMessage`, called with the reason as each is: the
    /// anti-air level `TestAALevel` found up, "jammer", "nodrop", ...). The
    /// count is kept by a wrapper put round it the first time this is read,
    /// for the autoplay; the scripts' own call goes on unchanged.
    pub fn support_denials(&self) -> u32 {
        let State::Running(mission) = &self.state else {
            return 0;
        };
        support_denials(mission.lua()).0
    }

    /// The anti-air up that the scripts' last refused support call was
    /// refused for ([`ANTI_AIR`]), each with where it is, for the autoplay.
    pub fn anti_air(&self) -> Vec<(u32, Vec3)> {
        let State::Running(m) = &self.state else {
            return Vec::new();
        };
        let w = m.world().borrow();
        anti_air_up(m.lua())
            .into_iter()
            .filter_map(|g| Some((g, Vec3::from(w.objects.get(&g)?.position))))
            .collect()
    }

    /// The names of the events the scripts wait for the game to post
    /// (`"PDA Open"`).
    pub fn awaited(&self) -> Vec<String> {
        match &self.state {
            State::Running(m) => m.awaited_posts(),
            _ => Vec::new(),
        }
    }

    /// The scripts have said the contract is completed.
    pub fn completed(&self) -> bool {
        self.completed.is_some()
    }

    /// How many contracts the scripts have said are completed.
    pub fn contracts_completed(&self) -> u32 {
        self.contracts
    }

    /// How many contracts the scripts have said are cancelled.
    pub fn contracts_cancelled(&self) -> u32 {
        self.cancelled
    }

    /// How many of those her death made: a script's `ObjectDeath` watch
    /// heard her die, and she still lay dead at the cancel
    /// (`MrxPlayer.PlayerDied`, [`crate::death`]). The rest are the
    /// scripts' own (a timer up, a target lost). Told by the two together,
    /// not by who called the cancel (inferred).
    pub fn cancelled_by_death(&self) -> u32 {
        self.cancelled_by_death
    }

    /// The kilobytes the scripts' Lua state holds, while they run: logged
    /// with each `pace:` line so a long session shows whether it grows
    /// (one run ran out of Lua reference slots).
    pub fn lua_kb(&self) -> Option<usize> {
        match &self.state {
            State::Running(m) => Some(m.lua().used_memory() / 1024),
            _ => None,
        }
    }

    /// The newest of the scripts' fanfare calls (`Hud.Fanfare`) whose
    /// callback is still to be called: the contract's, which the flow
    /// waits on until the fanfare's Enter closes it.
    pub fn waiting_fanfare(&self) -> Option<u64> {
        match &self.state {
            State::Running(m) => waiting_fanfare(m.lua()),
            _ => None,
        }
    }

    /// What the HUD shows.
    /// The scripts' markers drawn as models ([`crate::marker_models`]),
    /// where they stand now.
    fn marker_models(
        &self,
        w: &m2_game::api::ScriptWorld,
    ) -> Vec<crate::marker_models::MarkerModel> {
        use crate::marker_models::{DISC_MODEL, MarkerModel, PIN_MODEL, TRIPWIRE_MODEL};
        let hud = &w.hud;
        let place = |g: u32| -> Option<(Vec3, f32)> {
            let o = w.objects.get(&g)?;
            let at = self
                .marked
                .get(&g)
                .copied()
                .unwrap_or_else(|| Vec3::from(o.position));
            Some((at, o.yaw))
        };
        let wires = hud.tripwires.values().map(|t| MarkerModel {
            model: TRIPWIRE_MODEL,
            at: Vec3::from(t.at),
            yaw: Some(t.yaw.to_radians()),
            scale: 1.0,
            width: Some(t.width),
            colour: t.colour,
        });
        // Where its target stands and faces (the 360 takes both when it
        // is called; a race's gates stand still).
        let models = hud.models.values().filter_map(|m| {
            let (at, yaw) = place(m.target?)?;
            Some(MarkerModel {
                model: m2_assets::name_hash(&m.model),
                at,
                yaw: Some(yaw),
                scale: m.scale,
                width: None,
                colour: m.colour,
            })
        });
        let pins = hud.pins.values().filter_map(|p| {
            let offset = Vec3::from(p.offset);
            let at = match p.target {
                Some(g) => place(g)?.0 + offset,
                None => offset,
            };
            Some(MarkerModel {
                model: PIN_MODEL,
                at,
                yaw: None,
                scale: p.scale,
                width: None,
                colour: p.colour,
            })
        });
        // A disc: at its point, else where its target stands, lifted.
        let discs = hud.discs.values().filter_map(|d| {
            let at = match (d.at, d.target) {
                (Some(p), _) => Vec3::from(p),
                (None, Some(g)) => place(g)?.0,
                (None, None) => return None,
            };
            Some(MarkerModel {
                model: DISC_MODEL,
                at: at + Vec3::Y * d.lift,
                yaw: None,
                scale: d.radius,
                width: None,
                colour: d.colour,
            })
        });
        wires.chain(models).chain(pins).chain(discs).collect()
    }

    pub fn view(&self) -> MissionView {
        let recent = self.message.as_ref().filter(|m| m.2 < MESSAGE_TIME);
        let message = recent.map(|(m, text, _)| (m.done(), text.clone()));
        let game_message = recent.map(|(m, ..)| m.clone());
        let mission = match &self.state {
            // Until the scripts run, the screen stays black under the
            // loading screen: they place her and start the contract's
            // opening (its fade and movie), and before they do she stands
            // where the island put her, swimming off the start (playtest:
            // the hero swam a moment before the first cutscene). The
            // game's load covers the scripts' start as well as the
            // island's (inferred from the footage, which never shows the
            // world before the opening).
            State::Loading(_) => {
                return MissionView {
                    status: Some("Reading the mission scripts...".into()),
                    black: 1.0,
                    ..MissionView::default()
                };
            }
            State::Failed(why) => {
                return MissionView {
                    status: Some(format!("Mission scripts stopped: {why}")),
                    ..MissionView::default()
                };
            }
            State::Running(m) => m,
        };
        let w = mission.world().borrow();
        let hud = &w.hud;
        let objectives = objective_texts(mission, hud);
        let place = |g: u32| {
            let o = w.objects.get(&g)?;
            let at = self.marked.get(&g).copied();
            Some((at.unwrap_or_else(|| Vec3::from(o.position)), o.yaw))
        };
        let markers = marker_views(hud, &self.marker_lifts, place);
        let models = self.marker_models(&w);
        let radar = radar_views(mission.lua(), &hud.radar, place);
        MissionView {
            status: None,
            black: mission.black(),
            cover: self.cover.at(self.lag / STEP),
            tutorial: self.tutorial(),
            game_tutorial: self.tutorial.clone(),
            key_names: crate::input::token_keys(&self.keys),
            objectives,
            markers,
            radar,
            models,
            message,
            game_message,
            contract_complete: self.completed.is_some_and(|age| age < BANNER_TIME),
            cash: self.resources.map(|r| r.0),
            fuel: self.resources.map(|r| r.1),
            stock: self.stock_counts.clone(),
            support_notice: self.support_notice.clone(),
            fanfare_waiting: (self.failed || self.completed.is_some())
                && waiting_fanfare(mission.lua()).is_some(),
            fanfare_failed: self.failed,
            radar_regions: radar_regions(mission.lua()),
            hud_calls: hud_calls(mission.lua()),
            pda_objectives: hud.mission.clone(),
            trespass: trespass(mission.lua()),
            vehicle_faction: self.vehicle_faction.map(crate::npc::faction_guid),
            vehicle_disguise: w.vehicle_disguise,
            disguise: w.disguise,
            pickup_markers: hud.pickup_markers,
        }
    }

    /// [`view`](Self::view)'s objectives alone. The whole view costs 3 to
    /// 6 ms in a busy contract (its markers, radar and the scripts' kept
    /// tables), which the autoplay run paid three times a tick for three
    /// of its fields; these three read only what they give.
    pub fn objectives(&self) -> Vec<String> {
        let State::Running(mission) = &self.state else {
            return Vec::new();
        };
        objective_texts(mission, &mission.world().borrow().hud)
    }

    /// [`view`](Self::view)'s HUD calls numbered after `seq`, oldest
    /// first: only those are read (up to 512 are kept, each with a copy
    /// of its data, and reading them all cost 3 to 5 ms).
    pub fn hud_calls_after(&self, seq: u64) -> Vec<HudCall> {
        match &self.state {
            State::Running(mission) => hud_calls_after(mission.lua(), seq),
            _ => Vec::new(),
        }
    }

    /// [`view`](Self::view)'s tutorial text alone, its keys named and its
    /// flags left out.
    pub fn tutorial(&self) -> Option<String> {
        if !matches!(self.state, State::Running(_)) {
            return None;
        }
        self.tutorial
            .as_ref()
            .map(|t| crate::input::name_keys(&m2_game::hud::without_pictures(t), &self.keys))
    }
}

/// The objectives on the map, else the mission's list, each text once.
fn objective_texts(mission: &Mission, hud: &m2_game::hud::Hud) -> Vec<String> {
    let mut objectives: Vec<String> = hud
        .objectives
        .iter()
        .filter(|(name, _)| !name.ends_with("_PreMission"))
        .map(|(_, o)| mission.text(&o.text))
        .collect();
    if objectives.is_empty() {
        objectives = hud.mission.iter().map(|(t, _)| mission.text(t)).collect();
    }
    // Each text once, in order: the map has an objective for each
    // target, with its job's text (a log listed "Destroy targets
    // (0/13)" six times for two jobs' 26 targets).
    let mut seen = HashSet::new();
    objectives.retain(|o| seen.insert(o.clone()));
    objectives
}

/// Makes the player of `mission` (the mission's scripts, the hijack
/// scripts' or the HUD's) `hero`, whole at `max` health: their name, the
/// labels their template has in the data, and their health
/// ([`Mission::set_hero`]). Says so on stderr after `who`.
/// How far above or below a context action's object she may stand and
/// still be offered it (metres; invented: a floor's height, so the HQ's
/// upper landing doesn't offer what stands below it).
const CONTEXT_RISE: f32 = 2.5;

/// The context action (`(object, position, text id, reach)`, as
/// [`m2_game::mission::Mission::context_actions`] lists them) nearest `at`
/// within its reach, measured flat, and within [`CONTEXT_RISE`] of it up
/// or down: its object and text id. One whose reach is less than 0 is in
/// reach within that much of its object's box (`boxes`: where it stands
/// and its model's box), as
/// [`ContextAction::reach`](m2_game::api::ContextAction::reach) has it.
/// One whose box is not known is taken from its place, within
/// [`CONTEXT_REACH`]: a stand-in (the 360 offers nothing until the model
/// is there).
fn nearest_context(
    actions: &[(u32, Option<[f32; 3]>, String, f32)],
    boxes: impl Fn(u32) -> Option<(Mat4, (Vec3, Vec3))>,
    at: Vec3,
) -> Option<(u32, String)> {
    actions
        .iter()
        .filter_map(|(g, pos, text, reach)| {
            let p = Vec3::from(pos.as_ref()?.to_owned());
            let flat = p.with_y(0.0).distance(at.with_y(0.0));
            let about = |reach: f32| flat <= reach && (p.y - at.y).abs() <= CONTEXT_RISE;
            let (near, off) = match (*reach < 0.0).then(|| boxes(*g)) {
                None => (about(*reach), flat),
                Some(Some((place, (lo, hi)))) => {
                    let local = place.inverse().transform_point3(at);
                    let within = local.cmpge(lo + *reach).all() && local.cmple(hi - *reach).all();
                    let origin = place.w_axis.truncate();
                    (within, origin.with_y(at.y).distance(at))
                }
                Some(None) => (about(CONTEXT_REACH), flat),
            };
            near.then_some((off, g, text))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, &g, text)| (g, text.clone()))
}

/// Where the scripts' object `g` is now (one pushed off its spot, where it
/// has got to) and its model's box: a prop, a vehicle or one of the
/// island's own objects; `None` for anything else, or while its model is
/// not there.
fn object_box(game: &Game, g: u32) -> Option<(Mat4, (Vec3, Vec3))> {
    let world = game.scene.world.as_ref()?;
    let props = &game.scene.props;
    if let Some(shown) = props.bounds_now(&world.physics, g) {
        return Some(shown);
    }
    if let Some(v) = game.scene.vehicles.iter().find(|v| v.guid == Some(g)) {
        return Some((world.physics.vehicle_transform(v.id?)?, v.model.bounds));
    }
    let object = world.object_of_entity(g)?;
    // Put up as a prop (some of its parts broken), it is that.
    let adopted = props.bounds_now(&world.physics, crate::destruct::key(object));
    adopted.or_else(|| {
        Some((
            world.object_place(object)?,
            world.object_model(object)?.bounds,
        ))
    })
}

/// A scripts' helicopter with its own pilot that an action objective's
/// marker is over (PmcCon003's "Board the Lucky Lady",
/// `MrxTaskObjectiveEnterVehicle` with `bUseAnySeat`; from the scripts) is
/// boarded within this far of it, flat, metres, with this prompt; aboard,
/// the use key gets her out with the second. The reach and both prompts
/// are invented: the game's own entering is not known.
const RIDE_REACH: f32 = 4.0;
const RIDE_IN: &str = "Get in";
const RIDE_OUT: &str = "Get out";

/// The scripts' helicopters with their own pilot ([`ai_flown`]) that an
/// action objective's marker is over, and where they are: hers to board
/// as a passenger ([`board_ride`]). And the one she last got out of
/// herself, marked or not: the scripts take OilCon002's marker off as she
/// boards and only put it back once she is 20 m away, so by the helicopter
/// she could not get in again (play of 2026-12-24). No model or objective is asked
/// of it: it was hers to board before.
fn rides(game: &Game, mission: &Mission) -> Vec<(u32, Vec3)> {
    let Some(catalogue) = &game.scene.catalogue else {
        return Vec::new();
    };
    let island = game.scene.world.as_ref();
    let enter = contract_targets(mission, "MrxTaskObjectiveEnterVehicle");
    let w = mission.world().borrow();
    w.hud
        .markers
        .values()
        .filter(|m| m.icon == "HUD_objective_action")
        .filter_map(|m| m.target)
        .map(|g| (g, true))
        .chain(game.rode.map(|g| (g, false)))
        .filter_map(|(g, marked)| {
            let o = w.objects.get(&g).filter(|o| o.alive)?;
            let placed = w.placed_as.get(&g).map(String::as_str);
            let models = object_models(g, &o.name, placed, island, &catalogue.vehicles);
            // Or one nobody is in that the alpha doesn't have as hers
            // (PmcCon004's "Get Solano", the `Mi35 (Solano Hijack)` an
            // `MrxTaskObjectiveEnterVehicle` names: round 7 stood 1400 s by
            // it with nothing offered). Boarded the same way (inferred).
            // (The Mi35's template matches no catalogue model, so it is
            // known by the objective that names it.)
            let heli = models
                .iter()
                .any(|m| m.kind == m2_engine::vehicle::HELICOPTER)
                || enter.contains(&g);
            let hers = game.scene.vehicles.iter().any(|v| v.guid == Some(g));
            (ai_flown(&w, g, &models) || ((heli || !marked) && !hers))
                .then(|| (g, Vec3::from(o.position)))
        })
        .collect()
}

/// She gets into the scripts' helicopter `g` its pilot flies, as a
/// passenger: the scripts are told (their seat events fire), and she is
/// kept where it is until she gets out ([`leave_ride`]). It is not one of
/// hers: the alpha shows it only while it flies a delivery.
fn board_ride(game: &mut Game, mission: &mut Mission, g: u32) {
    eprintln!("mission: she boards {g:#x} as a passenger");
    if let (Some((spec, place)), Some(p)) =
        (game.scene.flights.copter(g), game.scene.player.as_ref())
    {
        eprintln!(
            "mission: she stood at {:.2?} in its space; its entrances {:.2?}",
            place
                .inverse()
                .transform_point3(p.character.position)
                .to_array(),
            spec.entrances
                .iter()
                .map(|(e, at)| (e.name, at.to_array()))
                .collect::<Vec<_>>()
        );
    }
    mission.ride_as_passenger(g);
    game.aboard = Some(g);
}

/// Which seat of the scripts' helicopter `g`, a `spec`, is hers: the one
/// she has (`held`), kept until she gets out whoever else comes or goes;
/// else the next free passenger's ([`crate::flights::next_passenger_seat`]).
fn her_ride_seat_name(
    held: Option<crate::game::AboardSeat>,
    spec: &m2_engine::VehicleSpec,
    fleet: &Fleet,
    g: u32,
) -> Option<u32> {
    if let Some(s) = held.filter(|s| s.copter == g) {
        return Some(s.seat);
    }
    let taken: Vec<Seated> = (fleet.passengers.values())
        .filter(|(v, _)| *v == g)
        .map(|&(_, s)| s)
        .collect();
    crate::flights::next_passenger_seat(spec, &taken)
}

/// The passenger's seat of `vehicle` one more rider the scripts seat there
/// takes: the next free one ([`crate::flights::next_passenger`]), not the
/// one she has ([`crate::game::Game::aboard_seat`]). Not in the scene yet,
/// its seats aren't known (nor has she one): by how many ride it.
fn next_rider_seat(game: &Game, fleet: &Fleet, vehicle: u32) -> Seated {
    let taken: Vec<Seated> = (fleet.passengers.values())
        .filter(|(v, _)| *v == vehicle)
        .map(|&(_, s)| s)
        .collect();
    let hers = (game.aboard_seat)
        .filter(|s| s.copter == vehicle && game.aboard == Some(vehicle))
        .map(|s| s.seat);
    let k = (game.scene.flights.copter(vehicle))
        .and_then(|(spec, _)| crate::flights::next_passenger(spec, &taken, hers))
        .unwrap_or_else(|| {
            let by_count = |s: &&Seated| matches!(s, Seated::Passenger(_));
            taken.iter().filter(by_count).count()
        });
    Seated::Passenger(k)
}

/// Her seat in the scripts' helicopter `g` and where it is in its model.
/// `None` until it flies in the scene, or with no passenger's seat.
fn her_ride_seat(
    game: &Game,
    mission: &Mission,
    fleet: &Fleet,
    g: u32,
) -> Option<(crate::game::AboardSeat, m2_math::glam::Mat4)> {
    let (spec, _) = game.scene.flights.copter(g)?;
    let seat = her_ride_seat_name(game.aboard_seat, spec, fleet, g)?;
    let at = crate::flights::seat_hardpoint(spec, seat)?;
    let w = mission.world().borrow();
    let db = &game.scene.world.as_ref()?.index.template_db;
    let template = *db.ids(&w.objects.get(&g)?.name).first()?;
    Some((
        crate::game::AboardSeat {
            copter: g,
            template,
            seat,
        },
        at,
    ))
}

/// Whether she, at `at`, is by a door of the scripts' helicopter `g` that
/// her seat in it is got in through.
fn at_ride_door(game: &Game, fleet: &Fleet, g: u32, at: Vec3) -> bool {
    (game.scene.flights.copter(g)).is_some_and(|(spec, place)| {
        her_ride_seat_name(None, spec, fleet, g)
            .is_some_and(|seat| crate::flights::at_seat_entrance(spec, place, seat, at))
    })
}

/// How far the scripts' place for her may lie from where she is before
/// it is logged (invented: a logging threshold only).
const HELD_APART: f32 = 50.0;

/// Logs, at most every 10 s of script time, when the scripts hold her
/// more than [`HELD_APART`] from where she is in play, with what the
/// position sync depends on: what is near her is judged from their place
/// (hibernation, `Event.ObjectHibernation`), so a stale one puts what she
/// marks to sleep.
fn log_held_apart(game: &Game, mission: &Mission, fleet: &Fleet, logged: &mut i64) {
    let Some(her) = game.scene.player.as_ref() else {
        return;
    };
    let (held, rides) = {
        let w = mission.world().borrow();
        let Some(o) = w.objects.get(&PLAYER) else {
            return;
        };
        (Vec3::from(o.position), o.vehicle)
    };
    let apart = held.distance(her.character.position);
    let mark = (mission.now() / 10.0) as i64;
    if apart > HELD_APART && mark != *logged {
        *logged = mark;
        eprintln!(
            "mission: the scripts hold her at {held:.1}, {apart:.0} m from {:.1} (driving {:?}, aboard {:?}, waiting to re-enter {:?}, their vehicle for her {rides:?})",
            her.character.position, her.driving, game.aboard, fleet.reenter
        );
    }
}

/// She gets out of the helicopter `g` she rode in ([`put_out_of_ride`]),
/// and the scripts are told.
fn leave_ride(game: &mut Game, mission: &mut Mission, g: u32) {
    eprintln!("mission: she gets out of {g:#x}");
    put_out_of_ride(game, g);
    game.rode = Some(g);
    mission.ride(None);
}

/// Puts her out of the helicopter `g` she rides in, by the use key or by
/// the scripts: at her seat's exit ([`crate::flights::exit_point`]), else
/// beside where she is (3 m off, invented).
fn put_out_of_ride(game: &mut Game, g: u32) {
    let seat = game.aboard_seat.take().filter(|s| s.copter == g);
    let exit = seat.and_then(|s| {
        let flights = &game.scene.flights;
        flights.passenger_exit(g, Seated::Seat(s.seat))
    });
    eprintln!(
        "mission: she is put out of {g:#x} from seat {:08x?}, at {exit:.2?}",
        seat.map(|s| s.seat)
    );
    game.aboard = None;
    if let Some(p) = game.scene.player.as_mut() {
        p.drop_at(exit.unwrap_or(p.character.position + Vec3::new(3.0, 0.0, 0.0)));
    }
}

pub fn set_hero(mission: &mut Mission, hero: Hero, max: f32, who: &str) {
    let labels = mission.set_hero(hero.name(), hero.template(), max);
    eprintln!(
        "{who}: the scripts' player is {hero}, {max} health, {labels} labels from template {}",
        hero.template()
    );
}

/// Lets go of the kept HUD calls ([`HUD_CALLS`]) through number `seq`,
/// from the scripts' side. Not with mlua's `Table::clear`, which leaves
/// the table on the Lua stack each time (mlua 0.11's own code: it pushes
/// it and never pops it).
fn let_go_hud_calls(lua: &mlua::Lua, seq: u64) {
    let _ = lua
        .load(
            r#"
            local seq, t = ..., __m2_hud_calls
            if type(t) ~= "table" then return end
            for k in pairs(t) do
                if type(k) ~= "number" or k <= seq then t[k] = nil end
            end
            "#,
        )
        .set_name("=m2-hud calls let go")
        .call::<()>(seq as f64);
}

/// The calls [`HUD_CALLS`] keeps numbered after `seq`, oldest first: by
/// number up to the latest (`__m2_hud_call_count`), so those seen already
/// aren't read again.
fn hud_calls_after(lua: &mlua::Lua, seq: u64) -> Vec<HudCall> {
    let g = lua.globals();
    let (Ok(Some(calls)), Ok(Some(latest))) = (
        g.get::<Option<mlua::Table>>("__m2_hud_calls"),
        g.get::<Option<u64>>("__m2_hud_call_count"),
    ) else {
        return Vec::new();
    };
    (seq + 1..=latest)
        .filter_map(|k| calls.raw_get::<Option<mlua::Table>>(k).ok().flatten())
        .map(|t| HudCall {
            seq: t.get("seq").unwrap_or(0),
            group: t.get("group").unwrap_or_default(),
            method: t.get("method").unwrap_or_default(),
            data: Plain::of(&t.get("data").unwrap_or(mlua::Value::Nil)),
            callback: t.get("callback").unwrap_or(false),
        })
        .collect()
}

/// The calls [`HUD_CALLS`] keeps, oldest first.
fn hud_calls(lua: &mlua::Lua) -> Vec<HudCall> {
    let Ok(Some(calls)) = lua.globals().get::<Option<mlua::Table>>("__m2_hud_calls") else {
        return Vec::new();
    };
    let mut out: Vec<HudCall> = calls
        .pairs::<mlua::Value, mlua::Table>()
        .flatten()
        .map(|(_, t)| HudCall {
            seq: t.get("seq").unwrap_or(0),
            group: t.get("group").unwrap_or_default(),
            method: t.get("method").unwrap_or_default(),
            data: Plain::of(&t.get("data").unwrap_or(mlua::Value::Nil)),
            callback: t.get("callback").unwrap_or(false),
        })
        .collect();
    out.sort_by_key(|c| c.seq);
    out
}

/// The fanfare call [`HUD_CALLS`] kept last with a callback, while that
/// callback has not been called.
/// Calls a fanfare's callback `t` as the fanfare widget's delete does
/// (from the scripts: the HUD's fanfare script, `_DeleteFanfareWidget`'s
/// target): `fCallback(unpack(tCallbackData))`, with the widget's
/// `CustomData.bRetry` added after the data for a fanfare of `sType`
/// "contract", "mission" or "wager".
///
/// That field reads the other way round from its name (from the scripts):
/// the HUD's `_EndFanfare` sets it `false` for the flash's answer "true"
/// (Retry) and `true` for "false" (closed: the co-op client's
/// `NetClientCloseFanfare`, where Retry is never offered, answers
/// "false"), and the contract's callback (`MrxTaskContract`, its line
/// 476 on) takes `not` it, and its retry allowance, as `Cancel`'s
/// `bRetry`. So a Retry hands `false` here. Handing `true` (round 4's
/// reading) made every Retry a Continue: the contract went back on offer
/// and the retry save was never loaded (the nightly trial's PirCon001).
const FANFARE_ANSWER: &str = "(function(t, bRetry)
    if type(t) ~= 'table' or type(t.fCallback) ~= 'function' then return end
    local a = {}
    if type(t.tCallbackData) == 'table' then
        for i = 1, table.getn(t.tCallbackData) do a[i] = t.tCallbackData[i] end
    end
    if t.sType == 'contract' or t.sType == 'mission' or t.sType == 'wager' then
        a[table.getn(a) + 1] = not bRetry
    end
    t.fCallback(unpack(a))
end)";

/// Whether fanfare `seq` lets a Retry retry. From the scripts: a
/// contract's fail fanfare (`MrxTaskContract`'s `Cancel2`, its line 450)
/// is created with `bAllowRetry` the contract's `sStarter`, and `false` for
/// a wager (`tRewards.nWager` or `nWagerPercent`: PmcCon034's shooting
/// gallery); the HUD hands it to the fanfare's movie
/// (`SetFanfareParameters`), and the fanfare's callback (its line 488 on)
/// takes the answer as `(not bRetry) and bAllowRetry`, so with it `false`
/// a Retry is a Continue: the contract goes back on offer and the retry
/// save is never loaded (the sniper3 check of PmcCon034, 11-27: "she takes
/// Retry", then 606 s on no contract). Any other value lets it retry.
fn allows_retry(lua: &mlua::Lua, seq: u64) -> bool {
    let Ok(callbacks) = lua.globals().get::<mlua::Table>("__m2_hud_callbacks") else {
        return true;
    };
    let Ok(Some(t)) = callbacks.get::<Option<mlua::Table>>(seq) else {
        return true;
    };
    !matches!(
        t.get::<mlua::Value>("bAllowRetry"),
        Ok(mlua::Value::Boolean(false))
    )
}

/// Whether the mission's scripts would not have the PDA open: the HUD's
/// PDA, in a Lua state of its own, can't ask them.
///
/// Recovered data: `MrxGuiPda`'s `Open` gives up while `MrxState` is locked
/// or the PDA is suppressed; its `SetSuppressed`, which `MrxState` calls as
/// it fades out and in, also closes one that is open. So a lock counts only
/// until the PDA is open (`open`). The rest that `Open` looks at (a dialog
/// box up, someone else holding the controls) is the HUD's own to know.
fn pda_refused(lua: &mlua::Lua, open: bool) -> bool {
    lua.load(
        r#"
        local open = ...
        local s = rawget(_G, "MrxState")
        if not open and type(s) == "table" and type(s.IsLocked) == "function"
            and s.IsLocked() then return true end
        local g = rawget(_G, "MrxGui")
        if type(g) ~= "table" or type(g.GetWidgetByNameAndOwner) ~= "function" then
            return false
        end
        local w = g.GetWidgetByNameAndOwner("PDA", Player.GetLocalPlayer())
        local d = type(w) == "table" and rawget(w, "CustomData")
        local n = type(d) == "table" and d.nSuppressedCount
        return type(n) == "number" and n > 0.5
        "#,
    )
    .set_name("pda refused")
    .call(open)
    .unwrap_or(false)
}

fn waiting_fanfare(lua: &mlua::Lua) -> Option<u64> {
    let g = lua.globals();
    let seq = g.get::<Option<u64>>("__m2_fanfare").ok().flatten()?;
    let callbacks = g.get::<mlua::Table>("__m2_hud_callbacks").ok()?;
    callbacks.contains_key(seq).ok()?.then_some(seq)
}

/// What [`TRESPASS`] keeps.
fn trespass(lua: &mlua::Lua) -> Trespass {
    let Ok(Some(t)) = lua.globals().get::<Option<mlua::Table>>("__m2_trespass") else {
        return Trespass::default();
    };
    Trespass {
        inside: t.get("bTrespassing").unwrap_or(false),
        faction: t.get("sFaction").ok().flatten(),
    }
}

/// The regions [`RADAR_REGIONS`] keeps, by name.
fn radar_regions(lua: &mlua::Lua) -> Vec<RadarRegion> {
    let Ok(Some(regions)) = lua
        .globals()
        .get::<Option<mlua::Table>>("__m2_radar_regions")
    else {
        return Vec::new();
    };
    let mut out: Vec<RadarRegion> = regions
        .pairs::<String, mlua::Table>()
        .flatten()
        .map(|(name, t)| RadarRegion {
            colour: ["nRed", "nGreen", "nBlue", "nAlpha"]
                .map(|k| t.get::<Option<f64>>(k).ok().flatten()),
            invert: t.get("bInvert").unwrap_or(false),
            name,
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The markers the scripts have up as the HUD shows them: each over its
/// target's place (`place`), raised by its lift in `lifts`
/// ([`lift_markers`]). One whose target isn't in the world is kept and
/// shows once it is.
fn marker_views(
    hud: &m2_game::hud::Hud,
    lifts: &HashMap<u32, f32>,
    place: impl Fn(u32) -> Option<(Vec3, f32)>,
) -> Vec<MarkerView> {
    hud.markers
        .iter()
        .filter_map(|(handle, m)| {
            let (at, _) = place(m.target?)?;
            let lift = lifts.get(handle).copied().unwrap_or(0.0);
            Some(MarkerView {
                at: at + Vec3::Y * (m.height + lift),
                lift,
                icon: m.icon.clone(),
                colour: m.colour,
                near: m.near,
                far: m.far,
                flat: m.flat,
                size: m.size,
                edge: m.edge,
                group: m.group.clone(),
                pulse: hud.pulses.get(handle).copied(),
            })
        })
        .collect()
}

/// The radar's blips `radar` as the minimap shows them: each at its
/// target's place (`place`, none if gone) plus its offset, or at the
/// offset itself without a target (from the 360 code, the minimap's
/// objective update 82388320), its icon named by the scripts' own
/// `MrxUtil.MarkerGetNameByIndex_Radar`.
fn radar_views(
    lua: &mlua::Lua,
    radar: &std::collections::BTreeMap<String, m2_game::hud::Blip>,
    place: impl Fn(u32) -> Option<(Vec3, f32)>,
) -> Vec<RadarView> {
    let name_of = lua
        .globals()
        .get::<Option<mlua::Table>>("MrxUtil")
        .ok()
        .flatten()
        .and_then(|u| {
            u.get::<Option<mlua::Function>>("MarkerGetNameByIndex_Radar")
                .ok()
                .flatten()
        });
    radar
        .values()
        .filter_map(|b| {
            let offset = Vec3::from(b.offset);
            let (at, yaw) = match b.target {
                Some(g) => {
                    let (at, yaw) = place(g)?;
                    (at + offset, Some(yaw))
                }
                None => (offset, None),
            };
            // Its texture, else its icon's by index; else none, which
            // the minimap draws as a square in its colour, outlined.
            let icon = b
                .texture
                .clone()
                .or_else(|| {
                    name_of
                        .as_ref()
                        .filter(|_| b.icon != m2_game::hud::NO_ICON)
                        .and_then(|f| f.call::<Option<String>>(b.icon).ok().flatten())
                })
                .filter(|s| !s.is_empty());
            let [r, g, bl] = b.colour;
            Some(RadarView {
                at,
                icon,
                colour: [r, g, bl, b.alpha],
                sticky: b.sticky,
                sort: b.sort,
                rings: b
                    .anims
                    .sonar
                    .as_ref()
                    .map(|s| (s.texture.clone(), s.colour, s.rings())),
                size: b.size,
                yaw,
                rotate: b.rotate,
                oriented: b.oriented,
            })
        })
        .collect()
}

/// Whether `guid`, waiting for a floor under it, is to be put without one:
/// it has had her `near` with nothing still loading for [`RAISED_AFTER`]
/// ([`Put::Raised`]). `since` keeps from when; `now` is the scripts' time.
fn no_floor_comes(since: &mut HashMap<u32, f64>, guid: u32, near: bool, now: f64) -> bool {
    if !near {
        since.remove(&guid);
        return false;
    }
    now - *since.entry(guid).or_insert(now) >= RAISED_AFTER
}

impl Fleet {
    /// The vehicles' seats the scripts sat someone in ([`Game::script_seats`]).
    fn script_seats(&self) -> HashSet<(u32, u32)> {
        (self.passengers.values())
            .filter_map(|&(v, s)| match s {
                Seated::Seat(seat) => Some((v, seat)),
                _ => None,
            })
            .collect()
    }

    /// `guid` sits down in `seat` (hashed) of `vehicle`, in place of anyone there.
    pub(crate) fn sits(&mut self, guid: u32, vehicle: u32, seat: u32) {
        self.passengers.insert(guid, (vehicle, Seated::Seat(seat)));
        self.sitting.insert((vehicle, seat), guid);
    }

    /// Whether somebody else has `guid`'s seat `at` (vehicle, seat) by now.
    fn seat_taken(&self, guid: u32, at: (u32, u32)) -> bool {
        let there = Some(&(at.0, Seated::Seat(at.1)));
        (self.sitting.get(&at)).is_some_and(|g| *g != guid && self.passengers.get(g) == there)
    }

    /// `guid`'s goal cannot be carried out, for `why`: it fails, and the
    /// next of theirs starts.
    fn refuse(&mut self, guid: u32, why: &str) {
        eprintln!("mission: {guid:#x}'s goal fails: {why}");
        self.refused.push(guid);
    }

    /// In the scripts' streaming wait (`wait` says how often she has been
    /// put somewhere; none outside it) the vehicles near her are looked for
    /// at once, as it begins and after each move: the wait lasts until
    /// those have loaded, so they are asked for before it can end. Invented,
    /// as the looks are.
    fn look_in_wait(&mut self, wait: Option<u32>) {
        if wait.is_some() && wait != self.waited {
            self.look = 0;
        }
        self.waited = wait;
    }

    /// Keeps the scripts' vehicles and the island's in step: loads those
    /// near the player, places them where the scripts say, tells the
    /// scripts where they went, which one she is in, and which are wrecked.
    fn sync(&mut self, game: &mut Game, mission: &mut Mission, quarry: &[u32]) {
        let (focus, now) = (game.focus(), mission.now());
        let waits = |v: &crate::scene::ParkedVehicle| v.id.is_none() && v.guid.is_some();
        let loaded = game.scene.vehicles.iter().any(waits) && !game.place_loading();
        let Some(world) = &mut game.scene.world else {
            return;
        };
        let physics = &mut world.physics;
        let driving = game.scene.player.as_ref().and_then(|p| p.driving);
        let riding = driving.and_then(|i| game.scene.vehicles.get(i)?.guid);
        if riding != self.riding && self.reenter.is_none() {
            // In the seat she took; from the one she sat down in first,
            // when she slid over to drive ([`crate::ride`]).
            let seat = (game.ride.filter(|r| Some(r.0) == driving)).map(|r| r.1);
            let slid = game.slid_from.take().filter(|_| seat.is_some());
            match riding {
                Some(v) => mission.ride_in(v, seat, slid),
                None => mission.ride(None),
            }
            self.riding = riding;
        }
        let mut seated = false;
        let mut as_authored = Vec::new();
        {
            let w = mission.world().borrow();
            for (i, v) in game.scene.vehicles.iter_mut().enumerate() {
                let Some(g) = v.guid else { continue };
                // Placed once the scripts have let go of it (a winch) and
                // the ground under it has loaded.
                let placed = v.id.is_none()
                    && w.objects
                        .get(&g)
                        .filter(|o| o.alive && o.position[1] > HIDDEN_BELOW)
                        .is_some_and(|o| {
                            let turn = o.rotation.map(m2_math::glam::Quat::from_array);
                            let at = Vec3::from(o.position);
                            // As its layer authored it, or where the
                            // scripts made or moved it.
                            // One flown for its pilot's order may be in
                            // the air.
                            let flown = v.spec.is_helicopter() && game.gunships.owns(g);
                            let put = match turn {
                                Some(q) if flown => Put::Flown(q),
                                Some(q)
                                    if no_floor_comes(
                                        &mut self.floorless,
                                        g,
                                        loaded && at.xz().distance(focus.xz()) <= RAISED_NEAR,
                                        now,
                                    ) =>
                                {
                                    Put::Raised(q)
                                }
                                Some(q) => Put::Authored(q),
                                None => Put::Given,
                            };
                            if w.winch.get(&g).is_some_and(Option::is_some)
                                || game.scene.flights.carrying(g)
                                || !place(physics, v, at, o.yaw, put)
                            {
                                return false;
                            }
                            self.floorless.remove(&g);
                            if self.made.insert(g) {
                                let name = w.placed_as.get(&g).unwrap_or(&o.name);
                                send_off(physics, &world.index.template_db, v, name);
                            }
                            // For `--parked-settle-check`.
                            if !v.spec.is_boat() && !flown {
                                let given = turn.is_none();
                                let t = turn
                                    .unwrap_or_else(|| m2_math::glam::Quat::from_rotation_y(o.yaw));
                                as_authored.push((g, at, t, given));
                            }
                            true
                        });
                if placed
                    && self.reenter == Some(g)
                    && let Some(p) = game.scene.player.as_mut()
                {
                    p.driving = Some(i);
                    // Seated, she no longer waits to land.
                    p.landed = true;
                    self.reenter = None;
                    self.boarding = 0;
                    seated = true;
                    eprintln!(
                        "mission: she is seated in {} ({g:#x}){}",
                        v.spec.label,
                        if v.spec.is_boat() { ", afloat" } else { "" }
                    );
                }
            }
        }
        if seated {
            game.scripts_seated = true;
        }
        for v in game.scene.vehicles.iter().filter(|v| v.id.is_some()) {
            if let Some(asked) = v.guid.and_then(|g| self.asked.remove(&g)) {
                eprintln!(
                    "mission vehicle {:#x}: in the world at t={:.1}, {:.1} s after it was asked for",
                    v.guid.unwrap_or(0),
                    mission.now(),
                    mission.now() - asked
                );
            }
        }
        for (g, at, turn, given) in as_authored {
            // Its first steps logged as an island vehicle's are (the
            // contract's El Grande against Xenia p769b), log only.
            if let Some(id) = game
                .scene
                .vehicles
                .iter()
                .find(|v| v.guid == Some(g))
                .and_then(|v| v.id)
                && let Some(m) = physics.vehicle_transform(id)
                && !game.just_placed.iter().any(|w| w.id == id)
            {
                game.just_placed.push(crate::game::Watched::new(g, id, m));
            }
            if given {
                game.given_guids.insert(g, (at, turn));
            } else {
                game.authored_guids.insert(g, (at, turn));
            }
        }
        {
            let w = mission.world().borrow();
            let vehicles = game.scene.vehicles.iter().filter_map(|v| v.guid);
            game.traffic.sleep(asleep_of(&w, vehicles));
        }
        let now = mission.now();
        self.landing.retain(|_, until| *until > now);
        // The scripts' vehicles' seats ([`m2_game::vehicle_seats`]), from
        // their templates' `SeatLink`s and `SeatParameters`.
        {
            let mut w = mission.world().borrow_mut();
            for v in &mut game.scene.vehicles {
                let (Some(g), Some(seating)) = (v.guid, v.spec.seating.as_mut()) else {
                    continue;
                };
                w.seats
                    .add(g, seating.seats.iter().map(m2_game::vehicle_seats::row));
                // `Vehicle.SetCanPlayerUse` (0x82346D10): the seats she may
                // take, as the scripts last set them.
                let barred: Vec<(u32, bool)> =
                    w.seats.of(g).map(|(_, s)| (s.name, s.player_use)).collect();
                for (name, can) in barred {
                    if let Some(i) = seating.seat(name)
                        && seating.seats[i].player_use != can
                    {
                        std::sync::Arc::make_mut(seating).seats[i].player_use = can;
                    }
                }
            }
        }
        for v in &game.scene.vehicles {
            let (Some(g), Some(id)) = (v.guid, v.id) else {
                continue;
            };
            // A ruin stands wrecked from the start: nothing died.
            if v.wrecked && !game.scene.ruins.contains(&g) {
                // Her bounty's quarry wrecked: by her, who went for it
                // (inferred: the wreck doesn't say who did it).
                let hers = quarry.contains(&g);
                let hero = mission.world().borrow().player.filter(|_| hers);
                match hero {
                    Some(h) => mission.kill_by(g, h),
                    None => mission.kill(g),
                }
            }
            if self.landing.contains_key(&g) {
                continue;
            }
            if let Some(m) = physics.vehicle_transform(id) {
                let f = m.transform_vector3(Vec3::Z);
                mission.place(g, m.transform_point3(Vec3::ZERO).to_array(), f.x.atan2(f.z));
            }
            // On the ground and flipped, as the 360's physics kinds have
            // them (`ObjectIsGrounded`, `Vehicle.IsFlipped`): a car is
            // `_CarPhysicsV2`, kind 2 (no tank, boat, helicopter or jet).
            let car = v.spec.is_car();
            let mut w = mission.world().borrow_mut();
            if physics.vehicle_grounded(id, car) == Some(false) {
                w.airborne.insert(g);
            } else {
                w.airborne.remove(&g);
            }
            if physics.vehicle_flipped(id, car) == Some(true) {
                w.flipped.insert(g);
            } else {
                w.flipped.remove(&g);
            }
        }
        self.look_in_wait(mission.world_stopped().then_some(game.placements));
        if self.look > 0 {
            self.look -= 1;
            return;
        }
        self.look = VEHICLE_LOOK;
        let (Some(catalogue), Some(player)) = (&game.scene.catalogue, &game.scene.player) else {
            return;
        };
        let near = player.character.position;
        let island = game.scene.world.as_ref();
        let w = mission.world().borrow();
        let mut wanted: Vec<(f32, u32, Vec<CatalogueEntry>)> = w
            .objects
            .iter()
            .filter(|(g, o)| may_load_as_vehicle(**g, o) && !self.requested.contains(*g))
            .filter_map(|(&g, o)| {
                let at = Vec3::from(o.position);
                // One ordered to fly comes first, from wherever it is.
                let d = match game.gunships.owns(g) {
                    true => -1.0,
                    false => wanted_at(at, near, o.wake_radius())?,
                };
                Some((d, g, o))
            })
            .filter_map(|(d, g, o)| {
                let placed = w.placed_as.get(&g).map(String::as_str);
                let models = object_models(g, &o.name, placed, island, &catalogue.vehicles);
                (!models.is_empty()).then_some((d, g, models))
            })
            .filter(|(_, g, models)| game.gunships.owns(*g) || !ai_flown(&w, *g, models))
            // One of the layers' patrol boats the traffic already put out
            // ([`crate::traffic`]), or road traffic, is that one: left to it.
            .filter(|(_, g, _)| {
                !game.scene.vehicles.iter().any(|v| {
                    v.spot.is_some_and(|(e, _, _)| e == *g)
                        && (game.traffic.owns(*g) || game.roads.owns(v))
                })
            })
            .collect();
        // Those the scripts still have in play near her count against the
        // most: the first contract's boats and jeeps, kilometres behind
        // her, mustn't keep the villa's tank from loading (playtest 4).
        let live = in_play_near(
            self.requested
                .iter()
                .filter_map(|g| w.objects.get(g))
                .filter(|o| o.alive)
                .map(|o| Vec3::from(o.position)),
            near,
        );
        // Those farther off that are awake count against farther ones only,
        // so they never keep one near her from loading.
        let live_far = (self.requested.iter())
            .filter_map(|g| w.objects.get(g))
            .filter(|o| {
                o.alive && wanted_at(Vec3::from(o.position), near, o.wake_radius()).is_some()
            })
            .count();
        drop(w);
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let distances: Vec<f32> = wanted.iter().map(|v| v.0).collect();
        let most = may_load(&distances, live, live_far);
        let w = mission.world().borrow();
        for (_, g, models) in wanted.into_iter().take(most) {
            self.requested.insert(g);
            // A vehicle's ruin (`M151_Ruin`) stands wrecked.
            if let (Some(o), Some(island)) = (w.objects.get(&g), game.scene.world.as_ref())
                && is_ruin(&island.index.template_db, &o.name)
            {
                game.scene.ruins.insert(g);
            }
            let crew = mission.crew_of(g);
            if !crew.is_empty() {
                game.scene.mission_crews.insert(g, crew);
            }
            // One vehicle per entity: the layers' own, placed or loading,
            // is the scripts' (q766: each of B, C and E's cars was loaded a
            // second time by the scripts and the two shoved apart).
            game.scene.script_owned.insert(g);
            match crate::scene::scripts_find(&game.scene.vehicles, |e| game.layers_asked(e), g) {
                crate::scene::ScriptsFind::Layers(i) => {
                    let crew = game.scene.mission_crews.get(&g).cloned();
                    let ruin = game.scene.ruins.contains(&g);
                    let v = &mut game.scene.vehicles[i];
                    v.take_for_scripts(g, crew.as_ref(), ruin);
                    crate::scene::seat_boarded(&mut v.crew, game.scene.boarded.remove(&g));
                    eprintln!(
                        "mission vehicle {g:#x}: the layers' {}, taken over",
                        v.spec.label
                    );
                }
                crate::scene::ScriptsFind::LayersLoading => {
                    game.scene.adopt_on_load.insert(g);
                    eprintln!(
                        "mission vehicle {g:#x}: the layers' still loading, theirs as it loads"
                    );
                }
                crate::scene::ScriptsFind::Nothing => {
                    self.asked.insert(g, mission.now());
                    // The waves' helicopters come up over their time
                    // (0x8223AB38), no other of the scripts' spawns does.
                    if w.heli_waves.following().contains(&g) {
                        game.scene.spawn_fades.ask(g);
                    }
                    game.scene.load_vehicle(g, models);
                }
            }
        }
    }
}

/// Sends vehicle `v`, just made as template `name`, off at the speed and
/// spin of the template's `InitialVelocity`, if it has one: all that makes
/// the weapons wager's cars fly (PmcCon031's script only spawns them).
///
/// From the 360 code: 0x82186C58, as an object's physics actor first gets
/// its bodies (0x821831B0). See [`m2_engine::initial_velocity`].
fn send_off(
    physics: &mut m2_engine::Physics,
    db: &Templates,
    v: &crate::scene::ParkedVehicle,
    name: &str,
) {
    let ids = db.ids(name);
    let Some(launch) = ids.iter().find_map(|id| db.initial_velocities.get(id)) else {
        return;
    };
    let Some((id, m)) = (v.id).and_then(|id| Some((id, physics.vehicle_transform(id)?))) else {
        return;
    };
    let (_, turn, at) = m.to_scale_rotation_translation();
    if let Some((velocity, spin)) = launch.launch(turn) {
        physics.set_vehicle_velocity(id, velocity);
        physics.set_vehicle_spin(id, spin);
        eprintln!("mission: {name} sent off from {at:.1} at {velocity:.1} m/s");
    }
}

/// How long the scripts' streaming wait has lasted and what still loaded
/// meanwhile, seconds, for one log line as it ends.
#[derive(Debug, Default)]
struct StreamWait {
    whole: f32,
    /// Props near her and the world's pieces.
    place: f32,
    models: f32,
    waking: f32,
}

impl StreamWait {
    fn step(&mut self, game: &Game, waking: usize, dt: f32) -> Option<String> {
        if !game.stopped {
            let w = std::mem::take(self);
            return (w.whole > 0.0).then(|| {
                format!(
                    "streaming wait: over after {:.1} s; loading meanwhile: props and world \
                     pieces {:.1} s, vehicles' and people's models {:.1} s, objects to wake \
                     {:.1} s; {} models still to come",
                    w.whole,
                    w.place,
                    w.models,
                    w.waking,
                    game.scene.models_coming()
                )
            });
        }
        let counts = game.scene.props.counts();
        let pieces = (game.scene.world.as_ref()).map_or(0, |w| w.stats().pending);
        self.whole += dt;
        for (sum, on) in [
            (
                &mut self.place,
                counts.loading + counts.waiting_near + pieces > 0,
            ),
            (&mut self.models, game.models_loading()),
            (&mut self.waking, waking > 0),
        ] {
            if on {
                *sum += dt;
            }
        }
        None
    }
}

/// Whether the scripts' object `guid` may be loaded and placed as a
/// vehicle: one alive in the world, not an object template. A template
/// (`"RTR (racing)"`, made when the scripts name one, say for the PMC
/// garage) is a record they copy with `Pg.Spawn`, kept at the origin and
/// never in the world; loaded, it stood in the sea there, sank and fell
/// below the island for good, and sent its `VehicleSinking` to the
/// scripts (AllCon001 runs: the RTR, Pony and Veyron 0x3000xxxx).
fn may_load_as_vehicle(guid: u32, o: &m2_game::api::Object) -> bool {
    o.alive && !m2_game::api::is_template_guid(guid)
}

/// How far off a scripts' vehicle at `at` is from her at `near`, if it is
/// to be loaded: within [`VEHICLE_REACH`], or on the level inside its
/// `wake` radius. From the 360 code: an object is awake inside 1.2 x its
/// `HibernationControl` `Distance` (`HibGrid_TestCellSlots` 0x8285B030;
/// OilCon002's armoured trucks have 425 m, so 510). One put away under the
/// island ([`HIDDEN_BELOW`]) is not, however near on the level.
fn wanted_at(at: Vec3, near: Vec3, wake: f32) -> Option<f32> {
    let d = at.distance(near);
    let flat = (at - near).with_y(0.0).length();
    (d <= VEHICLE_REACH || (at.y > HIDDEN_BELOW && flat < wake)).then_some(d)
}

/// How many of the vehicles wanted at `distances` (nearest first) may load,
/// with `live` in play within [`VEHICLE_REACH`] and `all` counting those
/// awake beyond it too. The nearer ones go by `live` alone: those far off
/// never keep one from loading.
fn may_load(distances: &[f32], live: usize, all: usize) -> usize {
    let near = distances.iter().filter(|d| **d <= VEHICLE_REACH).count();
    let nearer = near.min(MAX_VEHICLES.saturating_sub(live));
    nearer.max(distances.len().min(MAX_VEHICLES.saturating_sub(all)))
}

/// Those of `vehicles` asleep in the scripts' world `w`.
fn asleep_of(w: &m2_game::api::ScriptWorld, vehicles: impl Iterator<Item = u32>) -> HashSet<u32> {
    vehicles
        .filter(|g| w.objects.get(g).is_some_and(|o| !*o.awake))
        .collect()
}

/// How many of the loaded vehicles at `positions` count against
/// [`MAX_VEHICLES`]: those within [`VEHICLE_REACH`] of `near`.
fn in_play_near(positions: impl IntoIterator<Item = Vec3>, near: Vec3) -> usize {
    positions
        .into_iter()
        .filter(|p| p.distance(near) <= VEHICLE_REACH)
        .count()
}

/// A ray from the camera that stops this far short of an object (metres)
/// still reaches it: what it hits there is the object itself or stands
/// right by it (a tank's hull, the wall it is parked against).
const SIGHT_PAD: f32 = 4.0;
/// How high above its place an object is looked at (metres): about a
/// vehicle's middle (inferred).
const SIGHT_HEIGHT: f32 = 1.5;
/// A ray from the camera passes through at most this many vehicles and
/// people (her own body first): they don't hide what is behind them.
const SIGHT_SKIPS: usize = 8;

/// Tells the scripts where her camera is and how wide it sees, and which
/// of the objects their `ObjectIsVisible` events wait for stand behind
/// something solid from it: the island's ground and buildings, the state
/// layers' models (vehicles and people don't hide what is behind them).
/// Logs each as it comes on screen or leaves it.
fn look(game: &Game, mission: &mut Mission, sighted: &mut HashMap<u32, bool>) {
    let (eye, forward) = game.listener();
    let (fov, aspect) = game.lens;
    let camera = Camera {
        eye: eye.to_array(),
        forward: forward.to_array(),
        fov_y: fov.to_radians(),
        aspect,
        range: VISIBLE_RANGE,
    };
    mission.set_camera(camera);
    mission.world().borrow_mut().light_now = game.light_now();
    // What stands under a point ahead of her camera, for the natives that
    // place things there.
    mission.world().borrow_mut().ground =
        (game.scene.world.as_ref()).map(|w| w.physics.ground_snapshot());
    let watched = mission.sight_watched();
    sighted.retain(|g, _| watched.contains(g));
    if watched.is_empty() {
        return;
    }
    // Looked at: a prop's middle, else a little above its place.
    let targets: Vec<(u32, Vec3, String)> = {
        let w = mission.world().borrow();
        watched
            .iter()
            .filter_map(|&g| {
                let Some(o) = w.objects.get(&g) else {
                    if sighted.insert(g, false).is_none() {
                        eprintln!(
                            "mission: ObjectIsVisible waits for {g:#x}, not in play (its layer \
                             isn't loaded): never on screen"
                        );
                    }
                    return None;
                };
                let at = game
                    .scene
                    .props
                    .centre(g)
                    .unwrap_or(Vec3::from(o.position) + Vec3::Y * SIGHT_HEIGHT);
                Some((g, at, o.name.clone()))
            })
            .collect()
    };
    let mut unseen = HashSet::new();
    let mut viewed = Vec::new();
    for (g, at, name) in targets {
        let in_view = camera.sees(at.to_array());
        let behind = in_view
            && game
                .scene
                .world
                .as_ref()
                .is_some_and(|world| behind_something(&world.physics, eye, at, g));
        if behind {
            unseen.insert(g);
        }
        viewed.push((g, name, at, in_view, behind));
    }
    mission.set_unseen(unseen);
    let w = mission.world().borrow();
    for (g, name, at, in_view, behind) in viewed {
        let seen = w.is_visible(g) == Some(true);
        if sighted.insert(g, seen) != Some(seen) {
            eprintln!(
                "mission: {name} ({g:#x}) at {at:.1} {} for the scripts (in view {in_view}, \
                 behind something {behind}, {:.0} m from the camera)",
                if seen { "on screen" } else { "not on screen" },
                at.distance(eye)
            );
        }
    }
}

/// Whether something solid stands between `eye` and `at`, short of
/// [`SIGHT_PAD`]: the island's or a state layer's model other than
/// `target`'s own, passing through vehicles and people.
fn behind_something(physics: &Physics, eye: Vec3, at: Vec3, target: u32) -> bool {
    let way = at - eye;
    let reach = way.length() - SIGHT_PAD;
    let dir = way.normalize_or_zero();
    let (mut from, mut gone) = (eye, 0.0);
    for _ in 0..SIGHT_SKIPS {
        if reach - gone <= 0.0 {
            return false;
        }
        match physics.cast_ray_keyed(from, dir, reach - gone) {
            None => return false,
            Some((_, _, Some(StaticKey::Entity(e)))) if e == target => return false,
            Some((_, _, Some(_))) => return true,
            Some((t, _, None)) => {
                from += dir * (t + 0.1);
                gone += t + 0.1;
            }
        }
    }
    false
}

/// Seconds the scripts keep a vehicle a helicopter let go at its drop
/// point (where they moved it) while it falls the last few metres and
/// settles, so they see it delivered there.
const LANDING: f64 = 3.0;

/// Ticks the player gets to go ashore: about ten seconds for the ground
/// around her to load.
const ASHORE_TRIES: u32 = 600;

/// The contract she is on and its index in the mission data, from the
/// scripts' own modules (`MrxPlayState`, `WifMissionData`).
const CURRENT_CONTRACT: &str = r#"
local ps, data = rawget(_G, "MrxPlayState"), rawget(_G, "WifMissionData")
if type(ps) ~= "table" or type(data) ~= "table" then return nil end
local m = ps.GetCurrentMission and ps.GetCurrentMission()
if type(m) ~= "table" or type(m.GetName) ~= "function" then return nil end
local id = string.gsub(m:GetName(), "Mission$", "")
local index = data.GetMissionIndexFromId and data.GetMissionIndexFromId(id)
if type(index) ~= "number" then return nil end
return id, index
"#;

/// What [`CURRENT_CONTRACT`] finds.
fn current_contract(lua: &mlua::Lua) -> Option<(String, i64)> {
    lua.load(CURRENT_CONTRACT)
        .set_name("=current contract")
        .eval::<(Option<String>, Option<i64>)>()
        .ok()
        .and_then(|(id, index)| Some((id?, index?)))
}

/// The targets of the current contract's active action objectives: its
/// task's children, depth first, that are active and act on a target
/// filter with an action prompt (`sActionLabel`).
const CONTRACT_ACTIONS: &str = r#"
local ps = rawget(_G, "MrxPlayState")
if type(ps) ~= "table" or not ps.GetCurrentMission then return nil end
local m = ps.GetCurrentMission()
if type(m) ~= "table" then return nil end
local out = {}
local function walk(t, depth)
    if depth > 6 or type(t) ~= "table" then return end
    local ok, kids = pcall(function() return t:GetChildren() end)
    if not ok or type(kids) ~= "table" then return end
    for _, c in pairs(kids) do
        local okActive, active = pcall(function() return c:IsActive() end)
        active = okActive and active
        local cfg = type(c.GetConfig) == "function" and c:GetConfig() or {}
        if active and c._uTgtObjFilter and type(cfg) == "table" and cfg.sActionLabel then
            for _, g in ipairs(ObjectFilter.GetObjects(c._uTgtObjFilter)) do
                out[#out + 1] = g
            end
        end
        walk(c, depth + 1)
    end
end
walk(m, 0)
return out
"#;

/// The checkpoint the current contract's running race waits for: under
/// an active `MrxTaskRace` (it alone has `_tCourseLocs`), the active
/// checkpoint objective's `vDestLoc` (from the scripts).
const CONTRACT_RACE: &str = r#"
local ps = rawget(_G, "MrxPlayState")
if type(ps) ~= "table" or not ps.GetCurrentMission then return nil end
local m = ps.GetCurrentMission()
if type(m) ~= "table" then return nil end
local function walk(t, depth)
    if depth > 6 or type(t) ~= "table" then return nil end
    local ok, kids = pcall(function() return t:GetChildren() end)
    if not ok or type(kids) ~= "table" then return nil end
    for _, c in pairs(kids) do
        local okActive, active = pcall(function() return c:IsActive() end)
        if okActive and active and type(rawget(c, "_tCourseLocs")) == "table" then
            -- The gate up is its active checkpoint objective's place
            -- (`iCurLoc` runs one ahead of it: round 2 went for gate 3).
            local okGates, gates = pcall(function() return c:GetChildren() end)
            for _, gate in pairs(okGates and gates or {}) do
                local okUp, up = pcall(function() return gate:IsActive() end)
                local gc = type(gate.GetConfig) == "function" and gate:GetConfig() or {}
                if okUp and up and type(gc) == "table" and gc.vDestLoc then
                    local d = gc.vDestLoc
                    if type(d) == "string" then d = Pg.GetGuidByName(d) end
                    return d
                end
            end
        end
        local g = walk(c, depth + 1)
        if g then return g end
    end
    return nil
end
return walk(m, 0)
"#;

/// The checkpoint after the one up in the current contract's running
/// race: the course (`_tCourseLocs`, names or guids, a place listed more
/// than once where the course comes back by it, as MecCon001's warm-up
/// does: from the scripts) is searched for the gate up, as
/// [`CONTRACT_RACE`] finds it, nearest the race's `iCurLoc` (one ahead of
/// the gate up), and the entry after it returned. Nil at the finish.
const CONTRACT_RACE_NEXT: &str = r#"
local ps = rawget(_G, "MrxPlayState")
if type(ps) ~= "table" or not ps.GetCurrentMission then return nil end
local m = ps.GetCurrentMission()
if type(m) ~= "table" then return nil end
local function guid(v)
    if type(v) == "table" then v = rawget(v, "vDestLoc") or v[1] end
    if type(v) == "string" then return Pg.GetGuidByName(v) end
    return v
end
local function walk(t, depth)
    if depth > 6 or type(t) ~= "table" then return nil end
    local ok, kids = pcall(function() return t:GetChildren() end)
    if not ok or type(kids) ~= "table" then return nil end
    for _, c in pairs(kids) do
        local okActive, active = pcall(function() return c:IsActive() end)
        local locs = rawget(c, "_tCourseLocs")
        if okActive and active and type(locs) == "table" then
            local up
            local okGates, gates = pcall(function() return c:GetChildren() end)
            for _, gate in pairs(okGates and gates or {}) do
                local okUp, isUp = pcall(function() return gate:IsActive() end)
                local gc = type(gate.GetConfig) == "function" and gate:GetConfig() or {}
                if okUp and isUp and type(gc) == "table" and gc.vDestLoc then
                    up = guid(gc.vDestLoc)
                    break
                end
            end
            if up == nil then return nil end
            local cur = tonumber(rawget(c, "iCurLoc")) or 1
            local best, bestOff
            for i = 1, #locs do
                local okG, g = pcall(guid, locs[i])
                if okG and g == up then
                    local off = math.abs(i - (cur - 1))
                    if bestOff == nil or off < bestOff then best, bestOff = i, off end
                end
            end
            if best == nil or best >= #locs then return nil end
            local okN, n = pcall(guid, locs[best + 1])
            if okN then return n end
            return nil
        end
        local g = walk(c, depth + 1)
        if g then return g end
    end
    return nil
end
return walk(m, 0)
"#;

/// The current contract's active deliveries (`MrxTaskObjectiveDeliver`,
/// from their configs): each one's destination place (`vDestLoc`) and
/// region (`vDestRegion`) as guids, its drop-off radius (`fDist`), whether
/// it is measured flat (`bXZOnly`), how many of its targets must be there
/// (`nQuota`) and those targets (`vTgtInclude`). OilCon020's guns: a place
/// and 15 m, flat, 1 of its pickups, no region (from the scripts).
/// A target as the game finds it: a player wildcard
/// (`Player.GetAnyCharacter`, `GetAllCharacters`: 0xf0000000, 0xf0000001)
/// is the players' characters, with one player `her`; anything else is
/// itself.
/// Whether a speaker's mouth flaps while their line plays: only out of
/// the voice manager's cinematic mode.
///
/// **From the 360 code:** a line's start (0x822782D8) posts the face
/// expression `Flap` (0xD388246C) at 1 until put off (-1, 0x82DE896C) when
/// the mode's flag (0x82C4D0D8) is clear, else only the line's face
/// animation (queue 0x8320A758); its end (0x82278440) puts `Flap` off, or
/// in the mode stops the animation (0xE2EC63DD). So in the mode a line
/// with no face animation leaves the mouth still.
fn line_flaps(cinematic: bool) -> bool {
    !cinematic
}

/// The template whose face rig a character's face sets go on and whose
/// rig speaks their lines: their object's, else, for the hero, hers
/// ([`Hero::template`]), whose `HumanAnimationSystem` names her rig as
/// anyone's does.
///
/// **From the 360 code:** `Animation.BindFaceAnimSet` (0x82315CF8) finds
/// the character's own `HumanAnimationSystem` record (store 0x83652B9C,
/// keyed by the character) and mounts the set on the rig its +8 word
/// names; nothing there treats the hero apart. **From samples:** every
/// hero template names a rig, each hero's costumes and upgrades the same
/// one (`mattias` and `MattiasV2` `0bba3066`, `Jen` and `JenChickensuit`
/// `76f25a90`, `Chris` and `ChrisUpgrade1` `39f47e08`), so which outfit
/// she wears does not change it.
fn face_template(object: Option<String>, character: u32, hero: Hero) -> Option<String> {
    object.or_else(|| (character == PLAYER).then(|| hero.template().to_owned()))
}

fn player_target(g: u32, her: Option<u32>) -> Option<u32> {
    match g {
        m2_game::events::ANY_CHARACTER | m2_game::events::ALL_CHARACTERS => her,
        g => Some(g),
    }
}

/// Counts the scripts' support denials ([`MissionLink::support_denials`]):
/// wraps `MrxSupport.DenialMessage` once (the module's functions find it in
/// the module's table, their environment) and returns the count, then the
/// last one's reason if the scripts showed nothing of it: their
/// `DenialMessage` reaches the port only as a `print`, with no call to the
/// HUD's message box (play test of 2026-12-24).
const SUPPORT_DENIALS: &str = r#"
local s = rawget(_G, "MrxSupport")
if type(s) ~= "table" or type(s.DenialMessage) ~= "function" then return 0 end
if not rawget(s, "__m2_denials") then
    local f = s.DenialMessage
    rawset(s, "__m2_denials", 0)
    s.DenialMessage = function(...)
        rawset(s, "__m2_denials", rawget(s, "__m2_denials") + 1)
        local calls = rawget(_G, "__m2_hud_call_count")
        local why = tostring((...) or "")
        rawset(s, "__m2_denied", why)
        rawset(s, "__m2_denied_for", why)
        local r = f(...)
        if rawget(_G, "__m2_hud_call_count") ~= calls then rawset(s, "__m2_denied", nil) end
        return r
    end
end
return rawget(s, "__m2_denials"), rawget(s, "__m2_denied")
"#;

/// [`SUPPORT_DENIALS`]'s count and reason.
fn support_denials(lua: &mlua::Lua) -> (u32, Option<String>) {
    lua.load(SUPPORT_DENIALS)
        .set_name("=support denials")
        .eval()
        .unwrap_or((0, None))
}

/// The guids of the anti-air that makes the scripts refuse what they last
/// refused ([`SUPPORT_DENIALS`]' reason). From the game's scripts
/// (Recovered): `MrxSupport.tAA` holds a count by level name and, by guid, a
/// table with its `level` for each hostile gun up (`AddAntiAir` line 647,
/// `RemoveAntiAir` line 690); `TestAALevel` (line 711) refuses for guns of
/// the level tested, and for "medium" ones too where that is "basic". The
/// reason given is that level, or "aa" from the laser designator, whose
/// level is "medium". Any other reason ("fuel", "nodrop") is no gun's.
const ANTI_AIR: &str = r#"
local s = rawget(_G, "MrxSupport")
local t = type(s) == "table" and rawget(s, "tAA")
local level = type(s) == "table" and rawget(s, "__m2_denied_for")
if type(t) ~= "table" or not level then return {} end
level = string.lower(level)
if level == "aa" then level = "medium" end
local up = {}
for g, v in pairs(t) do
    if type(v) == "table" and (v.level == level or level == "basic" and v.level == "medium") then
        table.insert(up, g)
    end
end
return up
"#;

/// [`ANTI_AIR`]'s guids, which the scripts hold as userdata.
fn anti_air_up(lua: &mlua::Lua) -> Vec<u32> {
    match lua
        .load(ANTI_AIR)
        .set_name("=anti-air up")
        .eval::<Vec<mlua::Value>>()
    {
        Ok(up) => up.iter().filter_map(m2_game::events::as_guid).collect(),
        Err(e) => {
            eprintln!("mission: the anti-air up isn't read: {e}");
            Vec::new()
        }
    }
}

/// Puts `line` up as her next support notice ([`MissionView::support_notice`]).
fn tell(notice: &mut Option<(u32, String)>, line: String) {
    *notice = Some((notice.as_ref().map_or(1, |n| n.0 + 1), line));
}

/// Tells her a mark is turned down. `why` is the scripts' key for the
/// reason ("basic"), not words for her: it is only logged
/// ([`support::DENIED`]).
fn tell_denied(notice: &mut Option<(u32, String)>, why: &str) {
    eprintln!("mission: the scripts refuse her mark ({why:?}), and she is told so");
    tell(notice, support::DENIED.to_owned());
}

const CONTRACT_DELIVERIES: &str = r#"
local ps = rawget(_G, "MrxPlayState")
if type(ps) ~= "table" or not ps.GetCurrentMission then return {} end
local m = ps.GetCurrentMission()
if type(m) ~= "table" then return {} end
local function guid(v)
    if type(v) == "string" then return Pg.GetGuidByName(v) end
    return v
end
local out = {}
local function walk(t, depth)
    if depth > 6 or type(t) ~= "table" then return end
    local ok, kids = pcall(function() return t:GetChildren() end)
    if not ok or type(kids) ~= "table" then return end
    for _, c in pairs(kids) do
        local okActive, active = pcall(function() return c:IsActive() end)
        local gc = type(c.GetConfig) == "function" and c:GetConfig() or {}
        if okActive and active and type(gc) == "table"
            and gc.sModuleName == "MrxTaskObjectiveDeliver" then
            local targets = {}
            local inc = gc.vTgtInclude
            if type(inc) == "table" then
                for _, v in pairs(inc) do table.insert(targets, guid(v)) end
            elseif inc ~= nil then
                table.insert(targets, guid(inc))
            end
            table.insert(out, { dest = guid(gc.vDestLoc), region = guid(gc.vDestRegion),
                dist = gc.fDist, xz = gc.bXZOnly == true, quota = gc.nQuota or 1,
                targets = targets })
        end
        walk(c, depth + 1)
    end
end
walk(m, 0)
return out
"#;

/// How often the contract's destroy targets are read again (seconds;
/// invented).
const UNMARKED_EVERY: f32 = 0.5;

/// A race's timer targets this near its gate now up (metres) are blown
/// up on the way to it (invented).
const RACE_TIMER_NEAR: f32 = 120.0;

/// The targets of the current contract's active objectives of module
/// `sModule` (their `_uTgtObjFilter`; from the scripts), read with
/// `sModule` set: `MrxTaskObjectiveDestroy`, `MrxTaskObjectiveEnterVehicle`.
const CONTRACT_TARGETS: &str = r#"
local sModule = ...
local ps = rawget(_G, "MrxPlayState")
if type(ps) ~= "table" or not ps.GetCurrentMission then return nil end
local m = ps.GetCurrentMission()
if type(m) ~= "table" then return nil end
local out = {}
local function walk(t, depth)
    if depth > 6 or type(t) ~= "table" then return end
    local ok, kids = pcall(function() return t:GetChildren() end)
    if not ok or type(kids) ~= "table" then return end
    for _, c in pairs(kids) do
        local okActive, active = pcall(function() return c:IsActive() end)
        local cfg = type(c.GetConfig) == "function" and c:GetConfig() or {}
        if okActive and active and type(cfg) == "table"
            and cfg.sModuleName == sModule and c._uTgtObjFilter then
            for _, g in ipairs(ObjectFilter.GetObjects(c._uTgtObjFilter)) do
                out[#out + 1] = g
            end
        end
        walk(c, depth + 1)
    end
end
walk(m, 0)
return out
"#;

/// The labels of the current contract's active destroy objectives that
/// name no targets, only a label (`sTgtLabelFilter`; from the scripts:
/// `MrxTaskObjective` keeps it in its `_uTgtObjFilter`, whose
/// `ObjectFilter.GetObjects` lists nothing for a label).
const CONTRACT_LABELS: &str = r#"
local ps = rawget(_G, "MrxPlayState")
if type(ps) ~= "table" or not ps.GetCurrentMission then return nil end
local m = ps.GetCurrentMission()
if type(m) ~= "table" then return nil end
local out = {}
local function walk(t, depth)
    if depth > 6 or type(t) ~= "table" then return end
    local ok, kids = pcall(function() return t:GetChildren() end)
    if not ok or type(kids) ~= "table" then return end
    for _, c in pairs(kids) do
        local okActive, active = pcall(function() return c:IsActive() end)
        local cfg = type(c.GetConfig) == "function" and c:GetConfig() or {}
        if okActive and active and type(cfg) == "table"
            and cfg.sModuleName == "MrxTaskObjectiveDestroy"
            and type(cfg.sTgtLabelFilter) == "string" and cfg.vTgtInclude == nil then
            out[#out + 1] = cfg.sTgtLabelFilter
        end
        walk(c, depth + 1)
    end
end
walk(m, 0)
return out
"#;

/// At most this many of a label's carriers are hers to hunt at once
/// (invented).
const HUNT_MOST: usize = 6;

/// Only those this near her, metres (invented: the reach of a fight
/// she can see).
const HUNT_REACH: f32 = 400.0;

/// The nearest `HUNT_MOST` alive objects within [`HUNT_REACH`] of `from`
/// carrying one of `labels` (name hashes), nearest first.
fn hunt_order<'a>(
    objects: impl Iterator<Item = (u32, Vec3, bool, &'a [u32])>,
    labels: &[u32],
    from: Vec3,
) -> Vec<u32> {
    let mut found: Vec<(u32, f32)> = objects
        .filter(|&(_, _, alive, carried)| alive && carried.iter().any(|l| labels.contains(l)))
        .map(|(g, at, _, _)| (g, at.distance(from)))
        .filter(|&(_, d)| d < HUNT_REACH)
        .collect();
    found.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    found.into_iter().take(HUNT_MOST).map(|(g, _)| g).collect()
}

/// The targets of the current contract's active destroy objectives
/// ([`CONTRACT_TARGETS`]), marked or not.
fn contract_destroy_targets(mission: &Mission) -> Vec<u32> {
    contract_targets(mission, "MrxTaskObjectiveDestroy")
}

/// The targets of the current contract's active objectives of `module`
/// ([`CONTRACT_TARGETS`]).
fn contract_targets(mission: &Mission, module: &str) -> Vec<u32> {
    let found = match mission
        .lua()
        .load(CONTRACT_TARGETS)
        .set_name("=contract targets")
        .call::<Option<mlua::Table>>(module)
    {
        Ok(found) => found,
        Err(e) => {
            eprintln!(
                "mission: contract targets ({module}): {}",
                m2_game::mission::first_lines(&e.to_string())
            );
            return Vec::new();
        }
    };
    found
        .into_iter()
        .flat_map(|t| {
            t.sequence_values::<mlua::Value>()
                .flatten()
                .collect::<Vec<_>>()
        })
        .filter_map(|v| m2_game::events::as_guid(&v))
        .collect()
}

/// She has got where the scripts sent her within this, metres (invented:
/// the autoplay's and the people's own arrival distance).
const GOAL_REACH: f32 = 2.5;

/// Further than this from the scripts' spawn point (metres), she is put
/// there ([`spawn_point`]).
const SPAWN_NEAR: f32 = 20.0;

/// Where the scripts' new game spawns the player: the first of
/// `MrxPlayer.SetSpawnLocations`' points (from the scripts: the
/// bootstrap names the contract skipped to's start, else
/// `Starter_Pmc_Start1`), once a layer has placed it.
fn spawn_point(mission: &Mission) -> Option<(String, Vec3)> {
    let name: String = mission
        .lua()
        .load(
            "local p = rawget(_G, 'MrxPlayer')              local t = type(p) == 'table' and rawget(p, '_tSpawnLocations')              return type(t) == 'table' and t[1] or nil",
        )
        .eval::<Option<String>>()
        .ok()??;
    let w = mission.world().borrow();
    let at = w.objects.get(&w.by_name(&name)?)?.position;
    Some((name, Vec3::from(at)))
}

/// Ticks a vehicle the scripts seat her in gets to load and be placed:
/// about 30 seconds.
const BOARDING: u32 = 1800;

/// Moves a player standing under the sea to the nearest dry ground within
/// 1.5 km. True once she stands on dry ground (moved there, or there
/// already); false while none around her has loaded.
/// `--object-sound-check`: once the scripts run, her C4 charge is put
/// down 2 m from her (`C4 Projectile`, whose `C4` object script arms and
/// beeps it: `wpn_bomb_timer_01_armed` on the object), left 5 s and taken
/// up (gone, which stops the beep). Logs each object sound started and
/// stopped (`object sound:` lines) and, after, `object-sound-check: PASS`
/// once the charge's cue started and stopped, else `FAIL`.
#[derive(Debug, Default)]
pub struct ObjectSoundCheck {
    t: f32,
    charge: Option<u32>,
    started: u32,
    stopped: u32,
    done: bool,
}

impl ObjectSoundCheck {
    /// A sound cued on object `guid` started (or stopped).
    fn heard(&mut self, guid: u32, stop: bool) {
        if self.charge == Some(guid) {
            if stop {
                self.stopped += 1;
            } else {
                self.started += 1;
            }
        }
    }

    fn tick(&mut self, game: &Game, mission: &mut m2_game::mission::Mission, dt: f32) {
        if self.done {
            return;
        }
        self.t += dt;
        if self.charge.is_none() && self.t > 2.0 {
            let at = game.focus() + Vec3::X * 2.0;
            let g = mission.ammo_spawned("C4 Projectile", at.to_array());
            eprintln!("object-sound-check: her C4 put down at {at:.1} ({g:#x})");
            self.charge = Some(g);
        }
        if let Some(g) = self.charge
            && self.t > 7.0
        {
            mission.ammo_gone(g);
            if self.t > 8.0 {
                self.done = true;
                if self.started > 0 && self.stopped > 0 {
                    eprintln!(
                        "object-sound-check: PASS its cue started {} times, stopped {}",
                        self.started, self.stopped
                    );
                } else {
                    eprintln!(
                        "object-sound-check: FAIL its cue started {} times, stopped {}",
                        self.started, self.stopped
                    );
                }
            }
        }
    }
}

/// `--credits-check`: the ending's credits, started as the end of the
/// story starts them, and followed to the front end.
///
/// From the scripts (`WifMissionFlow`, read 2026-11-27): after the final
/// contract's cinematic the flow calls `_ClientStartCredits`, which opens
/// a full-screen Flash widget playing the `credits` movie with
/// `_ClientEndCredits` as its set-up; that hooks the movie's `creditsEnd`
/// event to `_ClientQuitToShell`, which leaves the game for the front
/// end. This check wraps `_ClientQuitToShell` to count its call, starts
/// the credits once the scripts have run [`CREDITS_START`] seconds, and
/// logs each step: `credits-check: PASS` once the movie has sent
/// `creditsEnd` and the quit runs, `FAIL` after [`CREDITS_LIMIT`].
#[derive(Debug, Default)]
pub struct CreditsCheck {
    t: f32,
    started: bool,
    done: bool,
}

/// When the check starts the credits, seconds after the scripts start.
pub const CREDITS_START: f32 = 5.0;
/// How long the credits may run before the check fails, seconds.
pub const CREDITS_LIMIT: f32 = 900.0;

impl CreditsCheck {
    fn tick(&mut self, mission: &mut m2_game::mission::Mission, dt: f32) {
        if self.done {
            return;
        }
        self.t += dt;
        if !self.started && self.t >= CREDITS_START {
            self.started = true;
            let ok: bool = mission
                .lua()
                .load(
                    "if type(_ClientStartCredits) ~= 'function' then return false end \
                     local quit = _ClientQuitToShell \
                     __m2_credits_quit = 0 \
                     _ClientQuitToShell = function(...) \
                         __m2_credits_quit = __m2_credits_quit + 1 \
                         if type(quit) == 'function' then return quit(...) end \
                     end \
                     _ClientStartCredits() \
                     return true",
                )
                .eval()
                .unwrap_or(false);
            if ok {
                eprintln!(
                    "credits-check: the scripts' credits started at {:.1} s",
                    self.t
                );
            } else {
                self.done = true;
                eprintln!("credits-check: FAIL the scripts have no _ClientStartCredits");
            }
            return;
        }
        if !self.started {
            return;
        }
        let quits: i64 = mission
            .lua()
            .globals()
            .get("__m2_credits_quit")
            .unwrap_or(0);
        if quits > 0 {
            self.done = true;
            eprintln!(
                "credits-check: PASS creditsEnd came after {:.1} s of credits; the quit to the front end ran",
                self.t - CREDITS_START
            );
        } else if self.t - CREDITS_START > CREDITS_LIMIT {
            self.done = true;
            eprintln!("credits-check: FAIL no creditsEnd in {CREDITS_LIMIT:.0} s of credits");
        } else if (self.t / 60.0).floor() != ((self.t - dt) / 60.0).floor() {
            eprintln!(
                "credits-check: {:.0} s of credits, no creditsEnd yet",
                self.t - CREDITS_START
            );
        }
    }
}
/// `--sat-blip-check`: the satellite bomb's square on the radar, put on
/// and taken off by the game's own scripts. Two seconds into play a
/// `Smart Bomb Projectile` is spawned 60 m over her and blipped as the
/// satellite bomb's script blips it (`MrxSupport.BlipAircraft(bomb,
/// {255, 0, 0})`, which takes the square off on the bomb's
/// `ObjectDeath` or `ObjectHibernation`); a second later it goes off
/// ([`m2_game::mission::Mission::ordnance_burst`]), and two seconds after
/// that the radar is looked at. Prints `sat-blip-check: PASS` when the
/// square was on and is gone, else `sat-blip-check: FAIL <why>`; a run
/// that ends first fails ([`SatBlipCheck::finish`]).
#[derive(Debug, Default)]
pub struct SatBlipCheck {
    t: f32,
    bomb: Option<(u32, Vec3)>,
    burst: bool,
    done: bool,
}

impl SatBlipCheck {
    /// Whether the scripts' radar has a blip on `guid`.
    fn blipped(mission: &m2_game::mission::Mission, guid: u32) -> bool {
        let w = mission.world().borrow();
        w.hud.radar.values().any(|b| b.target == Some(guid))
    }

    fn fail(&mut self, why: &str) {
        self.done = true;
        eprintln!("sat-blip-check: FAIL {why}");
    }

    fn tick(&mut self, game: &Game, mission: &mut m2_game::mission::Mission, dt: f32) {
        if self.done {
            return;
        }
        self.t += dt;
        if self.bomb.is_none() && self.t > 2.0 {
            let at = game.focus() + Vec3::Y * 60.0;
            let g = mission.ammo_spawned("Smart Bomb Projectile", at.to_array());
            let blip = mission
                .lua()
                .load(
                    "local bomb = ...                      if type(MrxSupport) ~= 'table' or type(MrxSupport.BlipAircraft) ~= 'function' then                        return false end                      MrxSupport.BlipAircraft(bomb, { 255, 0, 0 }) return true",
                )
                .set_name("=sat-blip-check")
                .call::<bool>(m2_game::events::guid_value(g));
            eprintln!("sat-blip-check: bomb {g:#x} at {at:.1}, blipped by the scripts: {blip:?}");
            self.bomb = Some((g, at));
            match blip {
                Ok(true) if Self::blipped(mission, g) => {}
                Ok(true) => return self.fail("BlipAircraft put no blip on the radar"),
                Ok(false) => return self.fail("the scripts have no MrxSupport.BlipAircraft"),
                Err(e) => return self.fail(&format!("BlipAircraft: {e}")),
            }
        }
        let Some((g, at)) = self.bomb else { return };
        if !self.burst && self.t > 3.0 {
            self.burst = true;
            eprintln!("sat-blip-check: bomb {g:#x} goes off");
            mission.ordnance_burst(g, at.to_array());
        }
        if self.burst && self.t > 5.0 {
            self.done = true;
            if Self::blipped(mission, g) {
                eprintln!(
                    "sat-blip-check: FAIL its square is still on the radar 2 s after it went off"
                );
            } else {
                eprintln!("sat-blip-check: PASS its square came off the radar as it went off");
            }
        }
    }

    /// The run ended: one with no verdict fails.
    pub fn finish(&mut self) {
        if !self.done {
            self.fail(&format!(
                "the run ended at {:.1} s of play, before a verdict",
                self.t
            ));
        }
    }
}

/// `--spawn-height-check`: a pursuit helicopter asked for as PmcCon002's
/// script asks (`Pg.SpawnFromCamera(<template>, 300, 100)`), and the
/// height it is first seen at in the scene. Two seconds into play it is
/// asked for; prints `spawn-height-check: PASS` when it comes up within
/// [`SPAWN_HEIGHT_SLACK`] of 100 m over the terrain or water at its point
/// (where she stood while the terrain there is not loaded), else
/// `spawn-height-check: FAIL <why>`. It waits [`SPAWN_HEIGHT_WAIT`] for
/// the helicopter; a run that ends first fails.
#[derive(Debug, Default)]
pub struct SpawnHeightCheck {
    t: f32,
    /// The helicopter's guid, and the height it was asked for at.
    asked: Option<(u32, f32)>,
    done: bool,
}

/// The helicopter [`SpawnHeightCheck`] asks for, and how.
const PURSUIT_HELI: &str = "Alouette3 Transport (VZ) (Pursuit)";
const PURSUIT_HELI_UP: f32 = 100.0;
/// How far off its height it may be first seen, metres (a test limit).
const SPAWN_HEIGHT_SLACK: f32 = 5.0;
/// How long it may take to come up, seconds of play (a test limit).
const SPAWN_HEIGHT_WAIT: f32 = 120.0;

impl SpawnHeightCheck {
    fn fail(&mut self, why: &str) {
        self.done = true;
        eprintln!("spawn-height-check: FAIL {why}");
    }

    fn tick(&mut self, game: &Game, mission: &mut m2_game::mission::Mission, dt: f32) {
        if self.done {
            return;
        }
        self.t += dt;
        let Some((guid, want)) = self.asked else {
            if self.t <= 2.0 {
                return;
            }
            let feet = (mission.world().borrow().objects.get(&PLAYER)).map(|o| o.position[1]);
            let Some(feet) = feet else {
                return;
            };
            let heli = mission
                .lua()
                .load("return Pg.SpawnFromCamera(...)")
                .set_name("=spawn-height-check")
                .call::<mlua::Value>((PURSUIT_HELI, 300, PURSUIT_HELI_UP));
            match heli.map(|v| m2_game::events::as_guid(&v)) {
                Ok(Some(g)) => {
                    let at = (mission.world().borrow().objects.get(&g)).map(|o| *o.position);
                    let ground = at
                        .zip(game.scene.world.as_ref())
                        .and_then(|(at, w)| w.physics.ground_snapshot().height(at[0], at[2]));
                    let want = ground.unwrap_or(feet) + PURSUIT_HELI_UP;
                    eprintln!(
                        "spawn-height-check: {g:#x} asked for {PURSUIT_HELI_UP} m over the \
                         ground at its point ({ground:?}, her feet {feet:.1}): {want:.1}"
                    );
                    self.asked = Some((g, want));
                }
                Ok(None) => self.fail("Pg.SpawnFromCamera gave no helicopter"),
                Err(e) => self.fail(&format!("Pg.SpawnFromCamera: {e}")),
            }
            return;
        };
        // Its crew fly it off at once, so it is among the flights; one
        // that only stands there is among the vehicles.
        let flown = game.scene.flights.copter(guid).map(|(_, m)| m);
        let seen = flown.or_else(|| {
            let v = (game.scene.vehicles.iter()).find(|v| v.guid == Some(guid))?;
            let world = game.scene.world.as_ref()?;
            world.physics.vehicle_transform(v.id?)
        });
        if let Some(y) = seen.map(|m| m.w_axis.y) {
            if (y - want).abs() <= SPAWN_HEIGHT_SLACK {
                self.done = true;
                eprintln!("spawn-height-check: PASS it starts at {y:.1}, asked for {want:.1}");
            } else {
                self.fail(&format!("it starts at {y:.1}, asked for {want:.1}"));
            }
        } else if self.t > SPAWN_HEIGHT_WAIT {
            self.fail("the helicopter never came up in the scene");
        }
    }

    /// The run ended: one with no verdict fails.
    pub fn finish(&mut self) {
        if !self.done {
            self.fail(&format!(
                "the run ended at {:.1} s of play, before a verdict",
                self.t
            ));
        }
    }
}

/// `--fling-check`: the four cars of the weapons wager's recoilless rifle
/// part, made as its script makes them (`Pg.Spawn(<template>, x, y, z)`),
/// but on the ground round her ([`FLING_ROUND`]), all at once. Prints
/// `fling-check: PASS` when each is first seen moving within
/// [`FLING_SLACK`] of its template's launch velocity and rises at least
/// [`FLING_RISE`] within [`FLING_WATCH`], else `fling-check: FAIL <why>`.
///
/// Run it with `--skip-to PmcCon001 --mission-seconds 125`: it waits until
/// she has stood on the contract's ground for [`FLING_STOOD`], since the
/// skip moves her there from the new game's start, kilometres away, and it
/// takes up to [`FLING_WAIT`] over all, where play ends after 10 s unless
/// told otherwise.
#[derive(Debug, Default)]
pub struct FlingCheck {
    t: f32,
    /// Where she stands on a contract, and for how long, seconds.
    stood: Option<(Vec3, f32)>,
    /// Each car made, in [`FLUNG`]'s order.
    cars: Vec<FlungCar>,
    done: bool,
}

#[derive(Debug)]
struct FlungCar {
    guid: u32,
    /// Where and how fast it was first seen, at what time, and the highest
    /// it has been since.
    first: Option<(Vec3, Vec3, f32)>,
    top: f32,
}

/// The wager's flung cars: template, where its script makes it, and how
/// fast its template sends it off. From the scripts: PmcCon031's `_SpawnCar`
/// (places). From samples: the templates' `InitialVelocity`
/// `LinearVelocityLocalSpace`, m/s, here also the world's, since the script
/// gives no yaw.
const FLUNG: [(&str, Vec3, Vec3); 4] = [
    (
        "L300 (Fling Forward)",
        Vec3::new(2759.98, -14.32, -867.99),
        Vec3::new(0.0, 20.0, 17.0),
    ),
    (
        "R90 (Fling Right)",
        Vec3::new(2821.72, -14.03, -838.66),
        Vec3::new(-15.0, 15.0, 10.0),
    ),
    (
        "R90 (Fling Left)",
        Vec3::new(2688.67, -14.32, -809.67),
        Vec3::new(15.0, 20.0, 0.0),
    ),
    (
        "L300 (Fling Backward)",
        Vec3::new(2773.62, -21.57, -710.31),
        Vec3::new(-5.0, 18.0, -20.0),
    ),
];
/// How far off its launch velocity a car may be first seen, m/s; how high
/// it must rise and within how long, metres and seconds; and how long all
/// of it may take, seconds of play (test limits).
const FLING_SLACK: f32 = 3.0;
const FLING_RISE: f32 = 6.0;
const FLING_WATCH: f32 = 1.5;
const FLING_WAIT: f32 = 120.0;
/// How long she must have stood in one place before the cars are made,
/// seconds, and how far she may stir meanwhile, metres (test limits).
const FLING_STOOD: f32 = 2.0;
const FLING_STILL: f32 = 1.0;
/// Moved this far from there before all cars came up, she gets new ones,
/// metres (a test limit).
const FLING_LEFT: f32 = 100.0;
/// Where round her `--fling-check` makes [`FLUNG`]'s cars (x, z), metres:
/// each flies away from her (a test's choice). The wager's own places are
/// too far from any contract the check can be run in.
const FLING_ROUND: [(f32, f32); 4] = [(0.0, 25.0), (-25.0, 0.0), (25.0, 0.0), (0.0, -25.0)];

impl FlingCheck {
    fn fail(&mut self, why: &str) {
        self.done = true;
        eprintln!("fling-check: FAIL {why}");
    }

    /// Where she is and where round her the cars go, once she has stood
    /// still on a contract for [`FLING_STOOD`] and the ground there is in.
    fn places(&mut self, game: &Game, mission: &Mission, dt: f32) -> Option<(Vec3, [Vec3; 4])> {
        let player = game.scene.player.as_ref().filter(|p| p.landed);
        let her = player.map(|p| p.character.position);
        let her = her.filter(|_| !game.stopped && current_contract(mission.lua()).is_some());
        let last = self.stood.take();
        let her = her?;
        let (from, stood) = last
            .filter(|(from, _)| from.distance(her) <= FLING_STILL)
            .map_or((her, 0.0), |(from, stood)| (from, stood + dt));
        self.stood = Some((from, stood));
        let world = game.scene.world.as_ref().filter(|_| stood >= FLING_STOOD)?;
        let ground = world.physics.ground_snapshot();
        let mut places = [Vec3::ZERO; 4];
        for (place, (x, z)) in places.iter_mut().zip(FLING_ROUND) {
            let (x, z) = (her.x + x, her.z + z);
            *place = Vec3::new(x, ground.height(x, z)? + 0.3, z);
        }
        Some((her, places))
    }

    fn tick(&mut self, game: &Game, mission: &mut m2_game::mission::Mission, dt: f32) {
        if self.done {
            return;
        }
        self.t += dt;
        if self.cars.is_empty() {
            let Some((her, places)) = self.places(game, mission, dt) else {
                if self.t > FLING_WAIT {
                    self.fail("she never stood on a contract with ground round her");
                }
                return;
            };
            eprintln!("fling-check: she is at {her:.1}, {:.1} s into play", self.t);
            for ((template, _, _), at) in FLUNG.into_iter().zip(places) {
                let Some(guid) = mission.spawn(template, at.to_array()) else {
                    self.fail(&format!("Pg.Spawn gave no {template}"));
                    return;
                };
                self.cars.push(FlungCar {
                    guid,
                    first: None,
                    top: f32::NEG_INFINITY,
                });
            }
            return;
        }
        let Some(world) = game.scene.world.as_ref() else {
            return;
        };
        // Moved on before they came up: too far off to load, they are made
        // anew where she stands next.
        let her = (game.scene.player.as_ref()).map(|p| p.character.position);
        if self.cars.iter().any(|c| c.first.is_none())
            && let (Some(her), Some((from, _))) = (her, self.stood)
            && her.distance(from) > FLING_LEFT
        {
            eprintln!("fling-check: she was moved to {her:.1}; the cars are made anew");
            self.cars.clear();
            self.stood = None;
            return;
        }
        for (car, (template, _, _)) in self.cars.iter_mut().zip(FLUNG) {
            let id = (game.scene.vehicles.iter())
                .find(|v| v.guid == Some(car.guid))
                .and_then(|v| v.id);
            let Some((id, m)) = id.and_then(|id| Some((id, world.physics.vehicle_transform(id)?)))
            else {
                continue;
            };
            let (at, v) = (m.w_axis.truncate(), world.physics.vehicle_velocity(id));
            if car.first.is_none() {
                eprintln!("fling-check: {template} first seen at {at:.2}, going {v:.2} m/s");
            }
            let &mut (_, _, from) = car.first.get_or_insert((at, v, self.t));
            if self.t - from <= FLING_WATCH {
                car.top = car.top.max(at.y);
            }
        }
        let watched = (self.cars.iter())
            .all(|c| (c.first).is_some_and(|(_, _, from)| self.t - from > FLING_WATCH));
        if !watched {
            if self.t > FLING_WAIT {
                self.fail("not all four cars came up in the scene");
            }
            return;
        }
        let mut off = Vec::new();
        for (car, (template, _, want)) in self.cars.iter().zip(FLUNG) {
            let Some((at, v, _)) = car.first else {
                continue;
            };
            let rose = car.top - at.y;
            eprintln!("fling-check: {template} rose {rose:.1} m in {FLING_WATCH} s");
            if v.distance(want) > FLING_SLACK || rose < FLING_RISE {
                off.push(format!(
                    "{template} went off at {v:.1} m/s, not {want:.1}, and rose {rose:.1} m"
                ));
            }
        }
        if off.is_empty() {
            self.done = true;
            eprintln!("fling-check: PASS all four cars fly off at their templates' speeds");
        } else {
            self.fail(&off.join("; "));
        }
    }

    /// The run ended: one with no verdict fails.
    pub fn finish(&mut self) {
        if !self.done {
            self.fail(&format!(
                "the run ended at {:.1} s of play, before a verdict",
                self.t
            ));
        }
    }
}

fn go_ashore(game: &mut Game, avoid: &[Vec3]) -> Option<Vec3> {
    let (Some(world), Some(player)) = (&game.scene.world, &mut game.scene.player) else {
        return None;
    };
    // Boats and docks the layers place float at -36 m: dry ground is
    // above that, whatever height the sea is drawn at.
    let sea = world.settings.sea_level.max(WATERLINE);
    // The island's own ground only (its terrain's cells), not a dock or
    // a boat's deck over the water, and not where a put failed.
    let ground = |x: f32, z: f32| {
        if avoid
            .iter()
            .any(|a| a.with_y(0.0).distance(Vec3::new(x, 0.0, z)) < AVOID)
        {
            return None;
        }
        let top = 600.0;
        let (t, normal, key, _) =
            world
                .physics
                .cast_ray_surface(Vec3::new(x, top, z), Vec3::NEG_Y, 1200.0)?;
        matches!(key, Some(m2_engine::StaticKey::Cell(_))).then_some((top - t, normal.y))
    };
    let to = dry_spot(
        player.character.position,
        ground,
        |x, z| world.physics.water_at(x, z),
        sea,
    )?;
    // Already standing on it: left as she is.
    let from = player.character.position;
    if player.landed && (to - from).with_y(0.0).length() < 1e-3 {
        return Some(to);
    }
    // Out of any seat first: seated (VzaCon001 starts her at the wheel
    // of its speed boat) she stays where the seat is, and the put came to
    // nothing (the #618 game check: put ashore three times, each time
    // back in the boat at the start).
    let seated = player.driving.take().is_some();
    if seated {
        player.seated = false;
        player.chase_target = None;
        eprintln!("ashore: she leaves the vehicle she sits in to be put ashore");
    }
    // As a teleport puts her down (her swim and landing state too).
    player.drop_at(to);
    if seated {
        game.ride = None;
        game.on_foot = true;
    }
    Some(to)
}

/// How far from a spot she was put ashore on and wasn't dry after the
/// next try must be, metres.
const AVOID: f32 = 25.0;

/// The nearest dry ground to `from` (its own spot first, then rings out
/// every 25 m to 1.5 km): where the ground (`ground`: its height and the
/// up part of its normal at x, z) is level enough (normal over 0.7) and
/// more than 0.5 m over the water there (`water`, else `sea`, and never
/// under `sea`), as the paradrop check's own dry test has it. A metre
/// over that ground, to drop onto it; `None` where there is none.
pub(crate) fn dry_spot(
    from: Vec3,
    ground: impl Fn(f32, f32) -> Option<(f32, f32)>,
    water: impl Fn(f32, f32) -> Option<f32>,
    sea: f32,
) -> Option<Vec3> {
    let dry = |x: f32, z: f32| {
        let (y, up) = ground(x, z)?;
        let surface = water(x, z).unwrap_or(sea).max(sea);
        (y > surface + 0.5 && up > 0.7).then_some(Vec3::new(x, y + 1.0, z))
    };
    if let Some(here) = dry(from.x, from.z) {
        return Some(here);
    }
    for r in (1..=60).map(|i| i as f32 * 25.0) {
        let n = ((r / 10.0) as usize).max(8);
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            if let Some(to) = dry(from.x + r * a.cos(), from.z + r * a.sin()) {
                return Some(to);
            }
        }
    }
    None
}

/// Whether `guid` is a layer entity that places a person.
/// A rider the scripts seated in a vehicle of theirs, put out of it (a
/// soldier delivery's, by `Ai.Deploy` once the helicopter has landed),
/// gets out at their seat's exit ([`exit_point`]: of the helicopter in
/// flight, else of the scene's vehicle, else where the scripts hold it),
/// and then, from the 360 code (`Rider_SnapToGroundOrFall`, 0x822A23F8),
/// stands where they are, is put on the ground, or falls
/// ([`m2_engine::seats::set_down`]). The ground is looked for from 2 m
/// over the exit, past vehicles and people (invented: the 360's probe,
/// 0x822ED5D8, is not traced). They come into play there. False when
/// they weren't aboard (in play already: left as before) or there's no
/// such vehicle.
fn set_out_at_exit(
    (flights, vehicles, world): (
        &crate::flights::Flights,
        &[crate::scene::ParkedVehicle],
        Option<&m2_engine::World>,
    ),
    people: &mut crate::npc::People,
    mission: &Mission,
    fleet: &mut Fleet,
    guid: u32,
) -> bool {
    use m2_engine::seats::{SetDown, set_down};
    let Some(&(vehicle, seated)) = fleet.passengers.get(&guid) else {
        return false;
    };
    let exit = flights
        .passenger_exit(vehicle, seated)
        .or_else(|| {
            let v = vehicles.iter().find(|v| v.guid == Some(vehicle))?;
            let place = world?.physics.vehicle_transform(v.id?)?;
            Some(exit_point(Some(&v.spec), place, seated))
        })
        .or_else(|| {
            let w = mission.world().borrow();
            let o = w.objects.get(&vehicle)?;
            let place = m2_math::glam::Mat4::from_rotation_translation(
                m2_math::glam::Quat::from_rotation_y(o.yaw),
                Vec3::from(o.position),
            );
            Some(exit_point(None, place, seated))
        });
    let (Some(exit), Some(world)) = (exit, world) else {
        return false;
    };
    // Not under the terrain (a car sunk on its side: 0x8229A8D8).
    let exit = crate::game::above_ground(&world.physics, exit);
    let from = exit + Vec3::Y * 2.0;
    let ground = world
        .physics
        .cast_ray_fixed(from, Vec3::NEG_Y, 400.0)
        .map(|(d, _)| from.y - d);
    let (at, falls) = match set_down(exit.y, ground) {
        SetDown::Stay => (exit, false),
        SetDown::Ground(g) => (exit.with_y(g), false),
        SetDown::Fall => (exit, true),
    };
    if !people.set_out(guid, at, falls) {
        return false;
    }
    fleet.passengers.remove(&guid);
    fleet.set_out.insert(guid);
    eprintln!(
        "people: {guid:08x} gets out of {vehicle:#x} ({seated:?}) at {at:.1}{}",
        match ground {
            Some(g) => format!(", {:.2} m over the ground", exit.y - g),
            None => ", no ground found".into(),
        } + if falls { ": falls" } else { "" }
    );
    true
}

/// Fills `kinds` with each object's physics body kind, for
/// `Object.GetPhysicsType`: hers and the people's, the vehicles' by how they
/// drive, and the delivery helicopters', which fly outside the scene's
/// vehicles ([`crate::flights`]). From the 360 code (0x82331E30): a
/// helicopter is told by its body, or with none by its component table. The
/// outpost script leaves those aboard a helicopter alone by it as it sends
/// for rushers; without it, it ordered delivered soldiers out in mid-air
/// (OilCon052 on the 12-28 nightly: 7.47 m up, dead of the fall).
fn physics_kinds(scene: &crate::scene::Scene, kinds: &mut std::collections::HashMap<u32, u8>) {
    use m2_game::ported_physics::vehicle_physics_kind;
    kinds.clear();
    kinds.insert(PLAYER, 1);
    kinds.extend(scene.people.npcs.iter().filter_map(|n| Some((n.spawn?, 1))));
    let helicopter = vehicle_physics_kind(m2_engine::vehicle::HELICOPTER);
    kinds.extend(
        scene
            .flights
            .copters()
            .filter_map(|g| Some((g, helicopter?))),
    );
    kinds.extend(
        scene
            .vehicles
            .iter()
            .filter_map(|v| Some((v.guid?, vehicle_physics_kind(&v.spec.kind)?))),
    );
}

/// `guid` gets out of the vehicle they ride, at their seat's exit
/// ([`set_out_at_exit`]), whether the scripts seated them or they were of
/// its crew from the start; the scripts hear of it. A driver's path ends.
pub(crate) fn bring_out(game: &mut Game, mission: &mut Mission, fleet: &mut Fleet, guid: u32) {
    let (vehicle, seat, held, drove, name) = {
        let mut w = mission.world().borrow_mut();
        let Some(v) = w.vehicle_of(guid) else { return };
        let held = w.seat_held(guid);
        let seat = w.seats.seat_of(guid).and_then(|s| w.seats.get(s));
        let name = w.objects.get(&guid).map(|o| o.name.clone());
        let seat = seat.map(|s| s.name);
        (v, seat, held, w.driver_of(v) == Some(guid), name)
    };
    if drove {
        game.paths.quit(vehicle);
    }
    let seated = seat.map_or(Seated::Driver, Seated::Seat);
    fleet.passengers.entry(guid).or_insert((vehicle, seated));
    game.scene.people.rides(guid);
    let of = (
        &game.scene.flights,
        &game.scene.vehicles[..],
        game.scene.world.as_ref(),
    );
    let out = set_out_at_exit(of, &mut game.scene.people, mission, fleet, guid);
    fleet.set_out.remove(&guid);
    if let Some(at) = held {
        off_seat(game, fleet, guid, at);
    }
    mission.unseat(guid);
    let at = game.scene.people.put_at(guid).filter(|_| out);
    let (Some(at), Some(world), Some(name)) = (at, &game.scene.world, name) else {
        return;
    };
    if let Some(o) = mission.world().borrow_mut().objects.get_mut(&guid) {
        *o.position = at.to_array();
    }
    if !is_spawn(world, guid) {
        let model = world.index.template_db.get(&name).and_then(|t| t.model);
        game.scene.people.bring_scripted(guid, &name, model, at);
    }
}

/// She has taken a vehicle ([`Game::taken`]): the people the scripts seated
/// in it who are her foes get out at their seats' exits, drawn aboard or
/// not, and so do those whose seats she emptied. From the 360 code
/// (0x822D8F10): a passenger or gunner with a hostile boarder leaves,
/// however he came to sit there. A driver is the hijack's own.
fn scripts_foes_get_out(game: &mut Game, mission: &mut Mission, fleet: &mut Fleet) {
    let Some((vehicle, seats)) = game.taken.take() else {
        return;
    };
    let mut out: Vec<u32> = {
        let w = mission.world().borrow();
        (fleet.passengers.iter())
            .filter(|(_, at)| at.0 == vehicle)
            .filter(|&(g, &(_, seated))| {
                let emptied = matches!(seated, Seated::Seat(s) if seats.contains(&s));
                let foe = w.objects.get(g).is_some_and(|o| {
                    o.not_driving
                        && crate::npc::faction_of(&o.name)
                            .is_some_and(|f| game.scene.people.fights_for(f))
                });
                emptied || foe
            })
            .map(|(&g, _)| g)
            .collect()
    };
    out.sort_unstable();
    for g in out {
        eprintln!("hijack: the scripts' {g:#x} gets out of {vehicle:#x}");
        bring_out(game, mission, fleet, g);
    }
}

/// `guid`, seated by the scripts, is leaving: their vehicle's crew forgets
/// them, unless someone else has the seat by now.
fn off_crew(game: &mut Game, fleet: &mut Fleet, guid: u32) {
    if let Some(&(vehicle, Seated::Seat(seat))) = fleet.passengers.get(&guid) {
        off_seat(game, fleet, guid, (vehicle, seat));
    }
}

/// `guid` leaves their seat `at` (vehicle, seat): it is empty, in the
/// vehicle's crew and among those waiting for it, unless somebody else has
/// it by now. From the 360 code (0x822A03F8): who takes a seat puts out the
/// one there, who has no part in it any more.
fn off_seat(game: &mut Game, fleet: &mut Fleet, guid: u32, at: (u32, u32)) {
    if fleet.seat_taken(guid, at) {
        return;
    }
    fleet.sitting.remove(&at);
    crate::orders::leave_crew(&mut game.scene.vehicles, at.0, at.1);
    await_vehicle(&mut game.scene, at.0, at.1, None);
}

/// `who` (nobody if `None`) has seat `seat` (hashed) of `vehicle` as it comes
/// into play ([`crate::scene::Scene::boarded`]). Nothing for one the scripts
/// have in play: its crew is its own. One of a layer's not taken over yet
/// has the crew it is taken over with replaced, so its riders wait too.
fn await_vehicle(scene: &mut crate::scene::Scene, vehicle: u32, seat: u32, who: Option<String>) {
    let i = crate::orders::vehicle_index(&scene.vehicles, vehicle);
    if i.is_some_and(|i| scene.vehicles[i].guid.is_some()) {
        return;
    }
    let waiting = scene.boarded.entry(vehicle).or_default();
    waiting.retain(|r| crate::hijack::seat_hash(&r.0) != seat);
    waiting.push((m2_engine::population::seat_name(seat), who));
}

/// The scripts put `guid` in a seat of `vehicle`, one she isn't in
/// (`Vehicle.Enter`, `Vehicle.EnterBySeatGuid`): out of play in that seat,
/// drawn as one of its crew, in place of anyone there. Whether they were.
///
/// A vehicle made in the same breath isn't in yet: they wait for it in
/// their seat ([`crate::scene::Scene::boarded`]), and are its crew once it
/// is in. One whose seat isn't known rides it unseen, as does a
/// helicopter's passenger, who has the next free seat.
fn seat_aboard(
    game: &mut Game,
    mission: &Mission,
    fleet: &mut Fleet,
    guid: u32,
    vehicle: u32,
) -> bool {
    let (seat, name, at) = {
        let mut w = mission.world().borrow_mut();
        let seat = (w.seat_held(guid)).filter(|s| s.0 == vehicle);
        let (Some(o), Some(v)) = (w.objects.get(&guid), w.objects.get(&vehicle)) else {
            return false;
        };
        (seat.map(|s| s.1), o.name.clone(), Vec3::from(*v.position))
    };
    let copter = flies_paths(game, mission, vehicle);
    let scene = &mut game.scene;
    let Some(world) = &mut scene.world else {
        return false;
    };
    scene.people.ride_elsewhere(&mut world.physics, guid, at);
    let i = crate::orders::vehicle_index(&scene.vehicles, vehicle);
    let driver = name_hash("seat_driver");
    let seat = seat.filter(|&s| i.is_some() || !copter || s == driver);
    let seated = match seat {
        Some(seat) => {
            await_vehicle(scene, vehicle, seat, Some(name.clone()));
            crate::orders::join_crew(&mut scene.vehicles, vehicle, seat, name);
            fleet.sits(guid, vehicle, seat);
            Seated::Seat(seat)
        }
        None => {
            let seated = next_rider_seat(game, fleet, vehicle);
            fleet.passengers.insert(guid, (vehicle, seated));
            seated
        }
    };
    eprintln!("people: {guid:08x} rides {vehicle:#x} ({seated:x?})");
    true
}

/// What a flown path does at its end, by its goal's `Mode`.
fn heli_at_end(mode: m2_game::path_order::PathMode) -> AtEnd {
    use m2_game::path_order::PathMode;
    match mode {
        PathMode::Oneway => AtEnd::Done,
        PathMode::Loop => AtEnd::Loop,
        PathMode::Bounce => AtEnd::Bounce,
    }
}

/// Whether the scripts' object `vehicle` is a helicopter (its template's
/// physics is `_HelicopterPhysics`), by its own name.
fn script_helicopter(game: &Game, mission: &Mission, vehicle: u32) -> bool {
    let Some(world) = game.scene.world.as_ref() else {
        return false;
    };
    let w = mission.world().borrow();
    w.objects.get(&vehicle).is_some_and(|o| {
        world.index.template_db.get(&o.name).and_then(|t| t.vehicle)
            == Some(m2_engine::world::VehicleKind::Helicopter)
    })
}

/// Whether `vehicle`, whose driver is sent along a path, is a helicopter:
/// by what it is in play, else by the template its layer placed it as, else
/// by its name. A path is often given as its layer comes in, before the
/// vehicle is loaded, and a layer's entity has a name of its own
/// (`JetCon001_AttackCopter`), which [`script_helicopter`] doesn't know.
fn flies_paths(game: &Game, mission: &Mission, vehicle: u32) -> bool {
    use m2_engine::world::VehicleKind;
    if let Some(i) = crate::orders::vehicle_index(&game.scene.vehicles, vehicle) {
        return game.scene.vehicles[i].spec.is_helicopter();
    }
    let templates = game.scene.world.as_ref().map(|w| &w.index.template_db);
    let w = mission.world().borrow();
    let placed = w.placed_as.get(&vehicle);
    let name = placed.or_else(|| w.objects.get(&vehicle).map(|o| &o.name));
    let template = name.and_then(|n| templates?.get(n));
    template.is_some_and(|t| t.vehicle == Some(VehicleKind::Helicopter))
}

/// The helicopter `pilot` drives and flies to a place they are sent
/// (`MoveTo`): one in play, or of a layer.
fn flown_to_place(game: &Game, mission: &Mission, pilot: u32) -> Option<u32> {
    let w = mission.world().borrow();
    let v = w.driven_by(pilot)?;
    let known = crate::orders::vehicle_index(&game.scene.vehicles, v).is_some()
        || w.placed_as.contains_key(&v);
    (known && flies_paths(game, mission, v)).then_some(v)
}

fn is_spawn(world: &m2_engine::World, guid: u32) -> bool {
    world.index.spawns.iter().any(|s| s.entity == guid)
}

/// Those following her ride with her (inferred: the engine's `Follow`
/// role boards the leader's vehicle; the scripts board a follower only
/// for the transit helicopter, `MrxFollow` on `transitStart`): one within
/// [`BOARD_REACH`] gets in as she drives, rides out of play where she is
/// (the scripts' delivery checks see them there), and gets out with her.
///
/// Out of a vehicle, they stay aboard [`OUT_AFTER`] seconds first, and go
/// on with her if she gets into another meanwhile (invented: the autoplay
/// swaps a stuck vehicle for another, and ChiCon001's VIP, out in a fight
/// meanwhile, was shot).
/// Tells the scripts how fast each of their objects among `moving` goes
/// (`Mission::set_speed`): the length of its velocity, m/s. Those the
/// scripts hold no object for are left out.
/// `--check-node-damage`: the scripts' vehicle nearest her whose template
/// gives node health to one of its model's damage parts has that node (the
/// first with health left) sent a share of 1 (`ObjectState.SendDamage`, as
/// the island fortress's script sends its slices). Logs the node's health
/// before and after; the message it takes is logged as the command is
/// carried out (`nodedamage:`). A node no part of the model is (the 668
/// records naming `c851b695`, which no model has: the first contract's
/// speed boat's only one) is passed over: on the 360 its message goes to
/// no part ([`m2_engine::vehicle_damage::UNNAMED_WHOLE`]).
fn check_node_damage(mission: &mut Mission, game: &Game) {
    let at = game.focus();
    let mut near: Vec<(f32, u32)> = {
        let w = mission.world().borrow();
        game.scene
            .vehicles
            .iter()
            .filter(|v| v.parts.is_some())
            .filter_map(|v| {
                let g = v.guid?;
                let o = w.objects.get(&g)?;
                Some((Vec3::from(o.position).distance(at), g))
            })
            .collect()
    };
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (d, guid) in near {
        // The vehicle's damage parts: a node is checked only if one is it.
        let part = |node: u32| {
            game.scene
                .vehicles
                .iter()
                .find(|v| v.guid == Some(guid))
                .and_then(|v| v.spec.damage.as_deref())
                .and_then(|dm| dm.part_named(node))
                .is_some()
        };
        let node = {
            let mut w = mission.world().borrow_mut();
            let Some(t) = w.node_table(guid) else {
                continue;
            };
            let Some(e) = t.entries().iter().find(|e| e.health > 0 && part(e.node)) else {
                continue;
            };
            (e.node, e.health, e.most, t.entries().len())
        };
        let (n, before, most, count) = node;
        let code = format!(
            "ObjectState.SendDamage(Sys.StringToGuid('{guid:#x}'), Sys.StringToGuid('{n:#x}'), 1)"
        );
        let ran = mission.run(&code, "node damage check");
        let after = mission
            .world()
            .borrow_mut()
            .node_table(guid)
            .map(|t| t.health(n));
        eprintln!(
            "nodedamage check: {guid:#x} at {d:.1} m, {count} nodes; node {n:#x} health {before}/{most} -> {after:?} ({})",
            if ran.is_ok() { "ran" } else { "script error" }
        );
        return;
    }
    eprintln!("nodedamage check: no vehicle with node health on a damage part near");
}

/// `--check-building-damage`: the scripts' object nearest her that is
/// not a vehicle and whose template gives node health (a building: the
/// island fortress, a bridge) has each node with health left sent a share
/// of 1 (`ObjectState.SendDamage`), one at a time, until it dies. Logs
/// each node's health and the object's after it, and at the end whether
/// the whole object was destroyed and by which node.
fn check_building_damage(mission: &mut Mission, game: &Game) {
    check_building_damage_on(mission, game, None);
}

/// [`check_building_damage`] on object `only` if given, else the nearest.
/// True if it destroyed one.
fn check_building_damage_on(mission: &mut Mission, game: &Game, only: Option<u32>) -> bool {
    let at = game.focus();
    let mut near: Vec<(f32, u32, String)> = {
        let w = mission.world().borrow();
        w.objects
            .iter()
            .filter(|(g, o)| o.alive && !game.scene.vehicles.iter().any(|v| v.guid == Some(**g)))
            .filter(|(g, _)| only.is_none_or(|o| o == **g))
            .map(|(g, o)| (Vec3::from(o.position).distance(at), *g, o.name.clone()))
            .collect()
    };
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (d, guid, name) in near {
        let nodes: Vec<u32> = {
            let mut w = mission.world().borrow_mut();
            let Some(t) = w.node_table(guid) else {
                continue;
            };
            t.entries().iter().map(|e| e.node).collect()
        };
        let (most, before) = {
            let w = mission.world().borrow();
            w.objects
                .get(&guid)
                .map_or((0.0, 0.0), |o| (o.max_health, o.health))
        };
        eprintln!(
            "buildingdamage check: {guid:#x} {name} at {d:.1} m, {} nodes, object health {before:.1}/{most:.1}",
            nodes.len()
        );
        let mut by = None;
        for (i, n) in nodes.iter().enumerate() {
            let left = mission
                .world()
                .borrow_mut()
                .node_table(guid)
                .map_or(0.0, |t| t.health(*n));
            if left <= 0.0 {
                continue;
            }
            let code = format!(
                "ObjectState.SendDamage(Sys.StringToGuid('{guid:#x}'), Sys.StringToGuid('{n:#x}'), 1)"
            );
            let ran = mission.run(&code, "building damage check");
            let w = mission.world().borrow();
            let (health, alive) = w
                .objects
                .get(&guid)
                .map_or((0.0, false), |o| (o.health, o.alive));
            eprintln!(
                "buildingdamage: node {i} {n:#x} health {left} -> 0, object health {health:.1}, alive {alive} ({})",
                if ran.is_ok() { "ran" } else { "script error" }
            );
            if !alive {
                by = Some(*n);
                break;
            }
        }
        let w = mission.world().borrow();
        let (health, alive) = w
            .objects
            .get(&guid)
            .map_or((0.0, false), |o| (o.health, o.alive));
        eprintln!(
            "buildingdamage check: {guid:#x} {name}: object health {before:.1} -> {health:.1}, {}",
            match by {
                Some(n) if !alive => format!("destroyed (node {n:#x} was its last)"),
                _ if !alive => "destroyed".to_owned(),
                _ => "not destroyed".to_owned(),
            }
        );
        return !alive;
    }
    eprintln!("buildingdamage check: no object with node health near");
    false
}

/// `--part-destroy-check`: the island fortress (the `islandfortress`
/// entity of `vz_state_gurcon001_fortress`, alive with node health in the
/// scripts' world) is looked for each step until 70 s of play; found, she
/// is put 40 m from it, so its model streams in; 15 s on, its nodes are destroyed one at a time by the scripts'
/// `ObjectState.SendDamage` ([`check_building_damage`]), each node's
/// `DestroyMsg` going through its part's state machine
/// ([`part_state_changes`]). Each change logs what the state entered
/// shows and hides (`part-destroy-check: ... enters ...`), and each
/// object's states applied log the nodes that showed and hid and how many
/// steps after the message that was (`... the break lands 1 step after
/// the message`: [`Props::apply_states`](crate::props::Props::apply_states)).
/// It pictures the fortress a second before (`<out>-fortress-before.ppm`),
/// as its states first land (`-fortress-parts`) and at the end
/// (`-fortress-after`), the pictures kept by the machine. 30 s after it
/// was found it logs `part-destroy-check: PASS ...` if some part changed
/// state, the object died, and every application hid some node and
/// landed exactly one step after its message; else `FAIL`.
#[derive(Debug, Default)]
pub struct PartDestroyCheck {
    t: f32,
    target: Option<u32>,
    at: Option<Vec3>,
    sent: Option<bool>,
    pub(crate) changes: u32,
    /// States applied one step after their message, and otherwise; how
    /// many nodes they hid.
    on_time: u32,
    late: u32,
    hid: usize,
    /// Pictures due: (name, where the fortress is).
    shots: Vec<(&'static str, Vec3)>,
    pictured: HashSet<&'static str>,
    done: bool,
    /// Seconds of play when the fortress was found, and the find step's
    /// conditions last logged.
    found: Option<f32>,
    seen: String,
    /// The step it is waiting on, logged once each ([`waiting`]).
    ///
    /// [`waiting`]: Self::waiting
    step: &'static str,
}

impl PartDestroyCheck {
    /// It waits on `step` until `until` seconds of play: logged once, as
    /// it starts waiting.
    fn waiting(&mut self, step: &'static str, until: f32) {
        if self.step != step {
            self.step = step;
            eprintln!(
                "part-destroy-check: at {:.1} s of play, waiting until {until:.0} s to {step}",
                self.t
            );
        }
    }

    /// The run ended: if it hadn't passed or failed, it fails, naming
    /// the step it was on.
    pub fn finish(&mut self) {
        if !self.done {
            self.done = true;
            let step = if self.step.is_empty() {
                "start"
            } else {
                self.step
            };
            eprintln!(
                "part-destroy-check: FAIL the run ended at {:.1} s of play, still waiting to {step}",
                self.t
            );
        }
    }

    /// Pictures due since last asked: (name, where to look).
    pub fn take_shots(&mut self) -> Vec<(&'static str, Vec3)> {
        std::mem::take(&mut self.shots)
    }

    fn shoot(&mut self, name: &'static str) {
        if let Some(at) = self.at
            && self.pictured.insert(name)
        {
            self.shots.push((name, at));
        }
    }

    /// Part `machine` of `g` went to `state` on a message: what entering
    /// it shows and hides.
    fn entered(&self, game: &Game, g: u32, machine: u32, state: u32) {
        let list = game
            .scene
            .props
            .model_parts(g)
            .map(|p| p.entered(machine, state))
            .unwrap_or_default();
        let (shows, hides): (Vec<_>, Vec<_>) = list.iter().partition(|x| x.1);
        let names =
            |v: &[&(u32, bool)]| v.iter().map(|x| format!("{:08x}", x.0)).collect::<Vec<_>>();
        eprintln!(
            "part-destroy-check: {g:#x} part {machine:08x} enters {state:08x}: shows {:?}, hides {:?}",
            names(&shows),
            names(&hides)
        );
    }

    /// `a`'s states were applied.
    fn landed(&mut self, a: &crate::props::Applied) {
        let after = a.landed.saturating_sub(a.sent);
        if after == 1 {
            self.on_time += 1;
        } else {
            self.late += 1;
        }
        self.hid += a.hidden.len();
        let hex = |v: &[u32]| v.iter().map(|n| format!("{n:08x}")).collect::<Vec<_>>();
        eprintln!(
            "part-destroy-check: {:#x}'s states applied at step {} (message at step {}): the break lands {after} step(s) after the message; shown {:?}, hidden {:?}; {} parts down",
            a.entity,
            a.landed,
            a.sent,
            hex(&a.shown),
            hex(&a.hidden),
            a.down
        );
        self.shoot("parts");
    }

    fn tick(&mut self, game: &mut Game, mission: &mut Mission, dt: f32) {
        if self.done {
            return;
        }
        self.t += dt;
        let Some(found) = self.found else {
            self.find(game, mission);
            return;
        };
        let (damage_at, judge_at) = (found + Self::DAMAGE_AFTER, found + Self::JUDGE_AFTER);
        if self.sent.is_none() {
            self.waiting("destroy its nodes", damage_at);
        }
        if self.t >= damage_at - 1.0 {
            self.shoot("before");
        }
        if let Some(g) = self.target
            && self.sent.is_none()
            && self.t >= damage_at
        {
            let shown = game.scene.props.model_parts(g).is_some();
            eprintln!("part-destroy-check: its model's parts in: {shown}");
            self.sent = Some(check_building_damage_on(mission, game, Some(g)));
            return;
        }
        if self.sent.is_some() {
            self.waiting("judge the parts' states", judge_at);
        }
        if let Some(destroyed) = self.sent
            && self.t >= judge_at
        {
            self.done = true;
            self.shoot("after");
            let what = format!(
                "{} part state changes, destroyed {destroyed}; states applied {} times one step after their message, {} otherwise, {} nodes hidden",
                self.changes, self.on_time, self.late, self.hid
            );
            if self.changes > 0 && destroyed && self.on_time > 0 && self.late == 0 && self.hid > 0 {
                eprintln!("part-destroy-check: PASS {what}");
            } else {
                eprintln!("part-destroy-check: FAIL {what}");
            }
        }
    }

    /// Seconds of play it looks for the fortress before it fails; after
    /// it is found, when its nodes are destroyed and when it is judged.
    /// The worst case, 70 + 30 s, ends inside a 120 s run.
    const FIND_BY: f32 = 70.0;
    const DAMAGE_AFTER: f32 = 15.0;
    const JUDGE_AFTER: f32 = 30.0;
    /// The find step, each step until it is found or [`FIND_BY`]: the
    /// fortress is the `islandfortress` entity of the first layer (by
    /// name) that has one, `vz_state_gurcon001_fortress`'s 0x8a5b0 (not
    /// the ruined one of `..._destroyed`), which the scripts load early;
    /// found once it is in the scripts' world, alive, with node health.
    /// Each change of those conditions is logged. Found, she is put 40 m
    /// off it.
    ///
    /// [`FIND_BY`]: Self::FIND_BY
    fn find(&mut self, game: &mut Game, mission: &mut Mission) {
        self.waiting("find the fortress and put her by it", Self::FIND_BY);
        let entity = mission.entity_with_script(m2_game::mission::ISLAND_FORTRESS);
        let seen = entity.as_ref().map(|(layer, g, _)| {
            let mut w = mission.world().borrow_mut();
            let o = w
                .objects
                .get(g)
                .map(|o| (o.alive, o.health, Vec3::from(o.position)));
            let nodes = w.node_table(*g).map(|t| t.entries().len());
            let model = game.scene.props.model_parts(*g).is_some();
            (layer.clone(), *g, o, nodes, model)
        });
        let line = match &seen {
            None => "no layer entity runs islandfortress".to_owned(),
            Some((layer, g, o, nodes, model)) => format!(
                "{g:#x} of layer {layer}: in the scripts' world {}, alive {:?}, health {:?}, nodes {nodes:?}, model parts in {model}",
                o.is_some(),
                o.map(|o| o.0),
                o.map(|o| o.1)
            ),
        };
        if self.seen != line {
            eprintln!("part-destroy-check: at {:.1} s of play, {line}", self.t);
            self.seen = line;
        }
        if let Some((_, g, Some((true, _, at)), Some(_), _)) = seen {
            eprintln!(
                "part-destroy-check: {g:#x} at {at:.0} found at {:.1} s of play, she is put 40 m off",
                self.t
            );
            if let Some(p) = game.scene.player.as_mut() {
                p.driving = None;
                p.drop_at(at + Vec3::new(40.0, 5.0, 0.0));
            }
            game.ride = None;
            game.on_foot = true;
            self.target = Some(g);
            self.at = Some(at);
            self.found = Some(self.t);
            return;
        }
        if self.t >= Self::FIND_BY {
            self.done = true;
            eprintln!(
                "part-destroy-check: FAIL no fortress with node health by {:.0} s of play ({})",
                Self::FIND_BY,
                self.seen
            );
        }
    }
}

fn report_speeds(mission: &mut Mission, moving: impl Iterator<Item = (u32, Vec3)>) {
    let known: Vec<(u32, f32)> = {
        let w = mission.world().borrow();
        moving
            .filter(|(g, _)| w.objects.contains_key(g))
            .map(|(g, v)| (g, v.length()))
            .collect()
    };
    for (g, speed) in known {
        mission.set_speed(g, speed);
    }
}

fn ride_along(
    game: &mut Game,
    mission: &mut Mission,
    fleet: &mut Fleet,
    out_for: &mut f32,
    dt: f32,
) {
    const BOARD_REACH: f32 = 6.0;
    const OUT_AFTER: f32 = 15.0;
    let Some(p) = game.scene.player.as_ref() else {
        return;
    };
    let (her, driving) = (p.character.position, p.driving.is_some());
    let Some(world) = &mut game.scene.world else {
        return;
    };
    let people = &mut game.scene.people;
    // Those the scripts seated and then had follow her (OilCon002's
    // hostage, in the van she takes) get out once she has, as the rest.
    let along: Vec<u32> = (fleet.passengers.keys().copied())
        .filter(|&g| people.follows_her(g))
        .collect();
    if driving {
        for g in people.followers_within(her, BOARD_REACH) {
            if people.board(&mut world.physics, g, true, her) {
                if let Some(v) = fleet.riding {
                    mission.seat_in(g, v);
                }
                eprintln!("people: {g:08x} gets in her vehicle with her");
            }
        }
        *out_for = 0.0;
    } else if !people.aboard().is_empty() || !along.is_empty() {
        *out_for += dt;
        if *out_for >= OUT_AFTER {
            for g in people.aboard() {
                people.board(&mut world.physics, g, false, her);
                mission.unseat(g);
                eprintln!("people: {g:08x} gets out with her at {her:.1}");
            }
            for g in along {
                bring_out(game, mission, fleet, g);
            }
        }
    }
    for g in game.scene.people.aboard() {
        mission.place(g, her.to_array(), 0.0);
    }
    // Those the scripts seated in a vehicle are where it is, for what waits
    // on how near they are (OilCon002's hostage at his landing site).
    for (&g, &(v, _)) in &fleet.passengers {
        let at = mission
            .world()
            .borrow()
            .objects
            .get(&v)
            .map(|o| (*o.position, o.yaw));
        if let Some((at, yaw)) = at {
            mission.place(g, at, yaw);
        }
    }
}

/// One of the scripts' own people on foot (spawned by them, not placed by
/// a layer: a soldier delivery's soldiers): their template's name, and
/// its model. People by their `Human` label, as `Pg.FastCollectHumans`
/// finds them.
fn scripted_person(
    mission: &Mission,
    templates: &Templates,
    guid: u32,
) -> Option<(String, Option<u32>)> {
    let w = mission.world().borrow();
    let o = w.objects.get(&guid)?;
    let human = [m2_assets::name_hash("human"), m2_assets::name_hash("Human")];
    if o.vehicle.is_some() || !o.all_labels().iter().any(|l| human.contains(l)) {
        return None;
    }
    let model = templates.get(&o.name).and_then(|t| t.model);
    Some((o.name.clone(), model))
}

/// Where the soldiers stand whom the markers' spawn targets placed (the
/// first contract's "destroy" markers are on spawns, and the scripts'
/// world keeps the spawn's place while he moves), by target; and each new
/// marker logged once, with what the scripts asked of it.
fn follow_markers(
    game: &Game,
    mission: &Mission,
    marked: &mut HashMap<u32, Vec3>,
    logged: &mut HashSet<u32>,
) {
    let w = mission.world().borrow();
    marked.clear();
    for (&handle, m) in &w.hud.markers {
        let Some(g) = m.target else { continue };
        if let Some(n) = game.scene.people.npcs.iter().find(|n| n.spawn == Some(g)) {
            marked.insert(g, n.character.position);
        }
        if logged.insert(handle) {
            eprintln!(
                "mission: marker {} on {:?} ({g:#x}) for {}: colour {:?}, {} m up, fades {}..{} m, sizes {:?}, 2D only {}{}{}",
                m.icon,
                w.objects.get(&g).map_or("?", |o| o.name.as_str()),
                m.mission,
                m.colour,
                m.height,
                m.near,
                m.far,
                (m.size, m.edge),
                m.flat,
                if marked.contains_key(&g) {
                    ", over the soldier it placed"
                } else {
                    ""
                },
                emplaced_marked(game, g, w.objects.get(&g).map_or("", |o| &o.name))
            );
        }
    }
}

/// Raises the markers over the buildings they are on: each up in `hud`
/// whose target `height` has a body for goes that body's height over its
/// place, kept in `lifts` by handle while the marker is up. Returns the
/// ones just raised.
///
/// From the 360 code: `Marker.AddBlip` leaves a marker's lift at -1
/// (0x8231AEE8, 0x823815D8). While it is not over 0, each update takes the
/// height of the followed object's physics body for it, its box in its own
/// space (0x82382578, 0x82182FF8): one whose body isn't there yet asks
/// again, one that has it keeps it. The blip list adds it to the object's
/// place and the script's offset (0x82377FD8).
fn lift_markers(
    hud: &m2_game::hud::Hud,
    lifts: &mut HashMap<u32, f32>,
    height: impl Fn(u32) -> Option<f32>,
) -> Vec<(u32, f32)> {
    lifts.retain(|handle, _| hud.markers.contains_key(handle));
    let mut raised = Vec::new();
    for (&handle, m) in &hud.markers {
        if lifts.contains_key(&handle) {
            continue;
        }
        if let Some(h) = m.target.and_then(&height).filter(|h| *h > 0.0) {
            lifts.insert(handle, h);
            raised.push((handle, h));
        }
    }
    raised
}

/// How high the body of object `g` is, if it is a building or another
/// fixed prop. None for people and vehicles, whose markers stay where the
/// script's own offset puts them: the 360's rule covers them as well, but
/// what it comes to for them is not established
/// (docs/fidelity/gaps/bounty-markers.md).
fn building_height(scene: &crate::scene::Scene, g: u32) -> Option<f32> {
    use m2_engine::StaticKey;
    let world = scene.world.as_ref()?;
    let own = world.physics.static_height(StaticKey::Entity(g));
    own.or_else(|| {
        let i = world.object_of_entity(g)?;
        world.physics.static_height(StaticKey::Object(i))
    })
}

/// The radar's blips on an object as last logged: each one's target,
/// whether that was in the world, and the seconds it has been up. For
/// play checks: which object the scripts blip, whether there was anything
/// to put the blip on, and for how long.
#[derive(Debug, Default)]
struct BlipLog(HashMap<String, (u32, bool, f32)>);

impl BlipLog {
    /// `dt` on, with `radar` up and her at `her`: a line for each blip
    /// put up, whose target has come into the world, or taken off.
    /// `place` gives an object's name and place, if it is in the world.
    fn look(
        &mut self,
        radar: &std::collections::BTreeMap<String, m2_game::hud::Blip>,
        place: impl Fn(u32) -> Option<(String, Vec3)>,
        her: Vec3,
        dt: f32,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        self.0.retain(|name, (target, _, up)| {
            let on = radar.get(name).is_some_and(|b| b.target == Some(*target));
            if !on {
                lines.push(format!(
                    "mission: radar blip {name:?} on {target:#x} off after {up:.1} s"
                ));
            }
            *up += dt;
            on
        });
        lines.sort_unstable();
        for (name, b) in radar {
            let Some(g) = b.target else { continue };
            let known = self.0.get(name).map(|k| k.1);
            if known == Some(true) {
                continue;
            }
            let at = place(g);
            match &at {
                Some((object, at)) => lines.push(format!(
                    "mission: radar blip {name:?} on {object:?} ({g:#x}) {} at {at:.1}, {:.0} m \
                     from her, kept on the rim {}",
                    if known.is_none() {
                        "put up"
                    } else {
                        "now has its object,"
                    },
                    at.with_y(0.0).distance(her.with_y(0.0)),
                    b.sticky
                )),
                None if known.is_none() => lines.push(format!(
                    "mission: radar blip {name:?} put up on {g:#x}, which isn't in the world yet: \
                     shown once it is"
                )),
                None => {}
            }
            let entry = self.0.entry(name.clone()).or_insert((g, false, 0.0));
            entry.1 = at.is_some();
        }
        lines
    }
}

/// For a marker's log line: what stands of emplaced gun `g`, by its name
/// (`Emplaced ZU23 (Driver)`, whose marker was seen over nothing in the play
/// of 2026-12-24); empty for anything else.
fn emplaced_marked(game: &Game, g: u32, name: &str) -> String {
    if !name.to_ascii_lowercase().starts_with("emplaced ") {
        return String::new();
    }
    let scene = &game.scene;
    let index = scene.world.as_ref().map(|w| &w.index);
    let layers = index.map_or("no world", |i| {
        if i.state_objects.contains_key(&g) {
            "a layer's model"
        } else if i.state_vehicles.contains_key(&g) {
            "a layer's vehicle"
        } else {
            "in no layer's models or vehicles"
        }
    });
    format!(
        "; emplaced gun: stands {}, {layers}{}",
        scene.props.get(g).is_some() || scene.vehicles.iter().any(|v| v.guid == Some(g)),
        index
            .and_then(|i| i.emplaced_notes.get(&g))
            .map_or(String::new(), |n| format!(", {n}"))
    )
}

/// The scripts' newest tutorial line since the last call, if they asked
/// for one: its text, the tokens the game's box draws as pictures kept
/// (`[pda] Open PDA`, `Disguised as [flagvz].`), or none if they cleared
/// it. Each call is logged with its arguments.
pub(crate) fn tutorial(mission: &Mission) -> Option<Option<String>> {
    let calls = std::mem::take(&mut mission.world().borrow_mut().hud.tutorials);
    for args in &calls {
        eprintln!("mission: tutorial line {args:?}");
    }
    let args = calls.last()?;
    let strings = mission.strings();
    Some(m2_game::hud::tutorial_text(args).map(|t| m2_game::hud::render_for_box(t, strings)))
}

/// What the scripts' strike modules fly (`Airstrike`): the aircraft and
/// ordnance, and the designator she is handed to throw.
fn strike(game: &mut Game, c: &Command) {
    let none = Templates::default();
    let templates = game
        .scene
        .world
        .as_ref()
        .map_or(&none, |w| &w.index.template_db);
    game.scene.strikes.start(c, templates);
    match c {
        // A smoke grenade, flare or beacon is thrown; the satellite and
        // laser designators are aimed ([`support::Aim`]).
        Command::EquipDesignator { who, kind, .. } if *who == PLAYER => {
            let thrown = ["Smoke", "Flare", "Beacon"]
                .iter()
                .any(|k| kind.contains(k));
            game.scene.strikes.designator = if thrown {
                designator_ammo(game, kind)
            } else {
                None
            };
            game.combat.smoke = thrown.then(|| {
                let t = game.scene.arms().and_then(|a| a.thrown(kind));
                combat::Smoke::of(kind, t)
            });
            let aimed = !thrown && game.support.equip(kind);
            eprintln!("mission: the scripts hand her a {kind} (thrown: {thrown}, aimed: {aimed})");
            game.combat.to_throw = thrown;
        }
        Command::RemoveDesignator { who } if *who == PLAYER => {
            game.combat.to_throw = false;
            game.combat.smoke = None;
            game.support.unequip();
        }
        Command::DirectedEffect { what, at, .. } => {
            eprintln!("mission: effect {what} at {at:?} (not drawn yet)");
        }
        _ => {}
    }
}

/// The template designator weapon `kind` (`"Beacon Designator"`) throws:
/// its `WeaponThrown` ammunition's.
fn designator_ammo(game: &Game, kind: &str) -> Option<String> {
    let t = &game.scene.world.as_ref()?.index.template_db;
    let ammo = t.arms.thrown(kind)?.ammo.template;
    t.names.get(&ammo).cloned()
}

/// Her C4 as objects of the scripts' world: each made one as it leaves
/// her hand (`C4 Projectile`, whose script blinks and beeps it), moved
/// as it flies, and taken away once it has gone off.
fn report_charges(game: &mut Game, mission: &mut Mission) {
    let lying: Vec<(u32, u32, Vec3)> = game.combat.charges_lying().collect();
    let guids = &mut game.combat.charge_guids;
    for &(id, ammo, at) in &lying {
        match guids.get(&id) {
            Some(&g) => mission.ammo_moved(g, at.to_array()),
            None => {
                let name = game
                    .scene
                    .world
                    .as_ref()
                    .and_then(|w| w.index.template_db.names.get(&ammo).cloned());
                if let Some(name) = name {
                    let g = mission.ammo_spawned(&name, at.to_array());
                    eprintln!("mission: her {name} is out ({g:#x})");
                    guids.insert(id, g);
                }
            }
        }
    }
    guids.retain(|id, g| {
        let out = lying.iter().any(|l| l.0 == *id);
        if !out {
            eprintln!("mission: her charge {g:#x} is gone");
            mission.ammo_gone(*g);
        }
        out
    });
}

/// Tells the scripts of her designators thrown and come to rest, the
/// aircraft over their marks and the ordnance gone off; how many of the
/// last two there were.
fn report_strikes(game: &mut Game, mission: &mut Mission) -> (u32, u32) {
    let settle = game
        .scene
        .world
        .as_ref()
        .and_then(|w| {
            let t = &w.index.template_db;
            let id = t.id(MARKER)?;
            t.ordnance.projectiles.get(&id)?.timer.map(|t| t.0)
        })
        .unwrap_or(MARKER_TIMER);
    // What she throws: her designator's own ammunition (a beacon for
    // the cruise missile and artillery), and its template's timer.
    let what = game
        .scene
        .strikes
        .designator
        .clone()
        .unwrap_or_else(|| MARKER.to_owned());
    let timer = game.scene.world.as_ref().and_then(|w| {
        let t = &w.index.template_db;
        t.ordnance.timers.get(&t.id(&what)?).copied()
    });
    let settle = timer.map_or(settle, |t| t.seconds);
    let mut gone = Vec::new();
    for t in &mut game.combat.thrown {
        match t.guid {
            None => {
                let g = mission.designator_thrown(PLAYER, &what, t.at.to_array());
                eprintln!("mission: she throws her marker, {what} ({g:#x})");
                t.guid = Some(g);
            }
            Some(g) if !t.settled && t.age >= settle => {
                eprintln!("mission: her marker lies at {:.1}", t.at);
                mission.designator_settled(g, t.at.to_array());
                t.settled = true;
                // Its timer's response takes it away (the beacon; the
                // smoke stays): 0x8227ED30.
                if timer.is_some_and(|t| t.removes) {
                    eprintln!("mission: her marker {g:#x} goes");
                    mission.ammo_gone(g);
                    gone.push(g);
                }
            }
            _ => {}
        }
    }
    game.combat
        .thrown
        .retain(|t| !t.guid.is_some_and(|g| gone.contains(&g)));
    let strikes = &mut game.scene.strikes;
    let counts = (strikes.arrived.len() as u32, strikes.burst.len() as u32);
    {
        let w = mission.world().borrow();
        strikes.follow_targets(|g| {
            let object = w.objects.get(&g).map(|o| *o.position);
            object
                .or_else(|| w.entities.get(&g).copied())
                .map(Vec3::from)
        });
    }
    // The planes in the air, where they are (their radar blips follow
    // them), and those flown off.
    for (g, at, yaw) in strikes.jets().chain(strikes.ordnance()) {
        mission.place(g, at.to_array(), yaw);
    }
    for g in strikes.gone.drain(..) {
        mission.flyby_gone(g);
    }
    for (g, at) in strikes.arrived.drain(..) {
        mission.flyby_arrived(g, at.to_array());
    }
    for (g, _, at) in strikes.burst.drain(..) {
        mission.ordnance_burst(g, at.to_array());
    }
    counts
}

/// The scripts' free satellite guided bomb, given her by the fallback
/// (`MrxSupportData.AddFreebie` as its own loop calls it: key, one, no
/// player, true; at most one).
const SAT_BOMB_FALLBACK: &str = "MrxSupportData.AddFreebie(\"VzaCon01_SatBomb\", 1, nil, true, 1)";

/// The ground under `at` (a satellite's mark is on the ground she stands
/// on); `at` itself where nothing is found.
/// Where she is as the pursuit tables read it (from the 360 code,
/// 0x822644E0): her vehicle's kind (a helicopter, a tank, a boat); else
/// on a road or within [`crate::reinforce::NEAR_ROAD`] of one, `Driving`
/// in a vehicle going 4 m/s or more (the constant at 0x820B7B6C) and
/// `Stopped` otherwise; off the roads `OffRoad`.
/// Sends one of `faction`'s gunships, `template`, in for her at `her`
/// ([`crate::gunships`]): from 350 m about the way she faces, its
/// vehicle loaded as the island's are.
/// Where a pursuit's air unit comes in for her at `her`
/// ([`crate::gunships::coming_in`], 0x8223ADD0), the next of the
/// gunships' random numbers taken; `None` where nowhere is clear.
fn air_unit_in(game: &mut Game, her: Vec3) -> Option<Vec3> {
    let heading = game.scene.player.as_ref().map_or(0.0, |p| p.yaw);
    let r = game.gunships.random();
    let physics = &game.scene.world.as_ref()?.physics;
    crate::gunships::coming_in(
        her,
        heading,
        r,
        |p| {
            physics
                .cast_ray(Vec3::new(p.x, 1000.0, p.z), Vec3::NEG_Y, 2000.0)
                .map(|(d, _)| 1000.0 - d)
        },
        |p| {
            let half = Vec3::splat(crate::gunships::CLEAR);
            physics
                .statics_in_box(m2_math::glam::Mat4::from_translation(p), (-half, half))
                .is_empty()
        },
    )
}

fn send_gunship(game: &mut Game, faction: &'static str, template: &str, her: Vec3) {
    if game.scene.world.is_none() || game.scene.catalogue.is_none() {
        return;
    }
    let Some(at) = air_unit_in(game, her) else {
        eprintln!("gunships: no clear place for {faction}'s {template}");
        return;
    };
    let (Some(world), Some(catalogue)) = (&game.scene.world, &game.scene.catalogue) else {
        return;
    };
    let models = template_models(template, &world.index.template_db, &catalogue.vehicles);
    if models.is_empty() {
        eprintln!("gunships: no model for {faction}'s {template}");
        return;
    }
    let crew = world.index.template_db.crew(template);
    let entity = game.gunships.send(faction, template.to_owned(), at, her);
    let toward = (her - at).with_y(0.0);
    game.scene
        .load_world_vehicle(entity, at, toward.x.atan2(toward.z), crew, models);
    eprintln!("gunships: {faction} send their {template} from {at:.0}");
}

fn pursuit_standing(game: &Game, her: Vec3) -> crate::reinforce::Standing {
    use crate::reinforce::Standing;
    // For a test run: `M2_TEST_PURSUIT=<faction>,<level>,<state>` takes
    // her state as that one (its pursuit-table name: `Tank`, `Driving`...).
    if let Ok(test) = std::env::var("M2_TEST_PURSUIT")
        && let Some(name) = test.split(',').nth(2)
        && let Some(s) = [
            Standing::Heli,
            Standing::Tank,
            Standing::Boat,
            Standing::OffRoad,
            Standing::Stopped,
            Standing::Driving,
        ]
        .into_iter()
        .find(|s| s.table_name().eq_ignore_ascii_case(name.trim()))
    {
        return s;
    }
    let riding = game
        .scene
        .player
        .as_ref()
        .and_then(|p| p.driving)
        .and_then(|i| game.scene.vehicles.get(i));
    if let Some(v) = riding {
        if v.spec.is_helicopter() {
            return Standing::Heli;
        }
        if v.spec.tracked {
            return Standing::Tank;
        }
        if v.spec.is_boat() {
            return Standing::Boat;
        }
    }
    let at = game.driving().map_or(her, |(at, _)| at);
    let near = game.scene.world.as_ref().is_some_and(|w| {
        w.index.roads.iter().any(|r| {
            r.points.windows(2).any(|s| {
                let (a, b) = (s[0].with_y(0.0), s[1].with_y(0.0));
                let p = at.with_y(0.0);
                let ab = b - a;
                let t = ((p - a).dot(ab) / ab.length_squared().max(1e-6)).clamp(0.0, 1.0);
                p.distance(a + ab * t) <= crate::reinforce::NEAR_ROAD
            })
        })
    });
    match (near, game.driving()) {
        (false, _) => Standing::OffRoad,
        (true, Some((_, speed))) if speed >= 4.0 => Standing::Driving,
        (true, _) => Standing::Stopped,
    }
}

fn ground_under(game: &Game, at: Vec3) -> Vec3 {
    const ABOVE: f32 = 300.0;
    let top = at + Vec3::Y * ABOVE;
    game.scene
        .world
        .as_ref()
        .and_then(|w| w.physics.cast_ray(top, Vec3::NEG_Y, ABOVE * 2.0))
        .map_or(at, |(d, _)| top - Vec3::Y * d)
}

/// A death that can't be right, for the log: she died while the scripts
/// hold her invincible (`Object.SetInvincible`, any reason enough: from
/// the 360 code she then takes nothing, 0x822889F8). [`crate::combat`]
/// hurts her by its own copy of that hold, so this says the two parted.
/// The hijack's scripts run in a host of their own and are not asked.
fn died_invincible(mission: &Mission) -> Option<String> {
    let w = mission.world().borrow();
    let reasons = w.invincible.get(&PLAYER).filter(|r| !r.is_empty())?;
    // m2-nightly reads this line's start (`Kind::DiedInvincible`).
    Some(format!(
        "death: FAULT: she died while the scripts hold her invincible (for {reasons:?})"
    ))
}

/// Logs who has joined her PMC and what they let her call in
/// ([`m2_game::support::recruits`]), saying when.
fn log_recruits(mission: &Mission, when: &str) {
    match mission.recruits() {
        Ok(r) => eprintln!(
            "mission: recruits ({when}): copter {}, mechanic {}, pilot {}; starters {:?}; \
             support items she may call in {}, refused for a missing recruit {}",
            r.copter, r.mechanic, r.pilot, r.starters, r.equippable, r.refused
        ),
        Err(e) => eprintln!("mission: recruits ({when}): {e}"),
    }
}

impl MissionLink {
    /// Logs who has joined her PMC now ([`log_recruits`]).
    pub fn log_recruits(&self, when: &str) {
        if let State::Running(m) = &self.state {
            log_recruits(m, when);
        }
    }
}

/// The factions whose contacts keep a shop, as the scripts name them
/// (`MrxFactionManager`'s keys), and as the shop's tabs name them.
pub const SHOPS: [(&str, &str); 6] = [
    ("All", "Allied Nations"),
    ("Chi", "China"),
    ("Gur", "PLAV"),
    ("Pir", "Pirates"),
    ("Oil", "Universal Petroleum"),
    ("Pmc", "Your PMC"),
];

/// Lua that unlocks everything faction `f`'s shop could ever sell, as
/// the contracts' rewards would one by one (`MrxRewardData`'s potential
/// shop items; a support item is unlocked by its `tUnlockStatus` for the
/// faction, equipment by `WifEquipmentData.UnlockItem`). The recruits the
/// support needs (the helicopter and jet pilots, the mechanic: the story
/// brings them one by one, and without them a strike is refused, "Pilot
/// unavailable") join too, as the scripts' own setters have them.
const UNLOCK_ALL: &str = r#"
function __m2_unlock_all(f)
    MrxSupportData.SetHeliPilotRecruited(true)
    MrxSupportData.SetJetPilotRecruited(true)
    MrxSupportData.SetMechanicRecruited(true)
    local support, equipment = MrxRewardData.GetAllPotentialShopItems(f)
    local seen = MrxSupportData._knUnlockStatusViewed or 2
    for _, key in ipairs(support or {}) do
        local item = MrxSupportData.tSupportData[key]
        if item then
            item.tUnlockStatus = item.tUnlockStatus or {}
            if item.tUnlockStatus[f] == nil then item.tUnlockStatus[f] = seen end
        end
    end
    for _, key in ipairs(equipment or {}) do
        WifEquipmentData.UnlockItem(key, f)
    end
end
"#;

/// Lua that adds cut content back to the support catalogue (see
/// `m2_engine::standin`), each item built as the game's own of its kind:
///
/// - the V-22 Osprey, flown in as the helicopters are
///   (`mrxsupportcopterdelivery` with its `V22 (Delivery)` template, which
///   the game keeps), under its own PDA icon `vehicles_plane_v22`;
/// - `DLC_M1A1`, slung under the Mi-26 as the M1A2 is, under the M1A2's
///   icon;
/// - the cut hand weapons, each in its supply crate
///   (`m2_engine::standin::SUPPLY_DROPS`), dropped as the game's crates
///   are, under the icon of the crate each is shaped as.
///
/// The game has no strings for them, so names and descriptions are
/// written here; the prices are invented, near the game's for their
/// kind (the Endriago's 45,000 and 140 fuel, the M1A2's 425,000 and 240,
/// a weapon crate's 10,000 and 40).
const RESTORED_SUPPORT: &str = r#"
local data = MrxSupportData and MrxSupportData.tSupportData
local function lookup(name)
    return (MrxSupportData and MrxSupportData[name]) or rawget(_G, name)
end
local copter, crates = lookup("mrxsupportcopterdelivery"), lookup("mrxcratedelivery")
local function add(key, item, support)
    if data and support and not data[key] then
        item.nMaxStock = 99
        item.oSupport = support
        data[key] = item
    end
end
if copter then
    local o = copter:Create()
    o:SetDeliveryVehicle("V22 (Delivery)")
    add("v22osprey", {
        sName = "V-22 Osprey",
        sDescription = "Tiltrotor transport, cut from the game and flown back in.",
        sIcon = "vehicles_plane_v22", nCashCost = 150000, nFuelCost = 200, sType = "Heli",
    }, o)
end
if crates then
    local o = crates:Create()
    o:SetCargo("DLC_M1A1")
    o:SetDeliveryVehicle("Mi26 (PMC) (Driver)")
    add("dlcm1a1", {
        sName = "M1A1 Abrams",
        sDescription = "The cut M1A1, slung in under a Mi-26.",
        sIcon = "vehicles_tank_m1a2", nCashCost = 400000, nFuelCost = 240, sType = "Heavy",
    }, o)
    for _, w in ipairs({
        { "coilgun", "Supply Drop (Coilgun)", "Coilgun", "supplies_sniper_kit", 25000 },
        { "riotgun", "Supply Drop (Riot Gun)", "Riot Gun", "supplies_cqb", 10000 },
        { "cheatrpg", "Supply Drop (Cheat RPG)", "Cheat RPG", "supplies_rpg", 50000 },
        { "dlc50cal", "Supply Drop (50 Cal)", ".50 Cal", "supplies_light_mg", 15000 },
    }) do
        local o = crates:Create()
        o:SetCargo(w[2])
        o:SetCareless(true)
        add(w[1], {
            sName = w[3] .. " crate",
            sDescription = "A cut weapon, dropped in its own crate.",
            sIcon = w[4], nCashCost = w[5], nFuelCost = 40, sType = "Supply",
        }, o)
    end
end
-- Who sells them: the Osprey Universal Petroleum alone (Brendan's call,
-- 2026-10-18), the M1A1 the Allies as they sell the M1A2, the weapons'
-- crates your PMC (invented). A shop lists what `MrxRewardData`'s rewards
-- name for its faction (`GetAllPotentialShopItems`, cached in
-- `gtAllSupport`); each is unlocked there from the start. The Cheat RPG's
-- crate is sold nowhere: the cheat menu and `--support` call it.
local rewards = MrxRewardData and MrxRewardData._tRewards
if data and rewards and not rewards.__m2_restored then
    local sold = { { "v22osprey", "Oil" }, { "dlcm1a1", "All" },
        { "coilgun", "Pmc" }, { "riotgun", "Pmc" }, { "dlc50cal", "Pmc" } }
    local listed = {}
    for _, s in ipairs(sold) do
        local item = data[s[1]]
        if item then
            item.tUnlockStatus = { [s[2]] = 2 }
            table.insert(listed, s)
        end
    end
    rewards.__m2_restored = { tSupport = listed }
    MrxRewardData.gtAllSupport = nil
end
"#;

/// A shop as the player sees it: her cash, and each thing on sale.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShopView {
    pub cash: f64,
    pub fuel: f64,
    pub items: Vec<ShopLine>,
}

/// A thing on sale, readable.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShopLine {
    /// What buying it names.
    pub id: String,
    pub name: String,
    pub description: String,
    pub price: f64,
    /// How many she holds, and the most she may.
    pub stock: i64,
    pub most: i64,
    pub unlocked: bool,
}

/// The shop the scripts have up, its texts read.
fn shop_view(m: &Mission) -> ShopView {
    let (cash, fuel) = m.resources();
    let items = m
        .shop()
        .items
        .into_iter()
        .map(|i| ShopLine {
            name: m.text(&i.name),
            description: m.text(&i.description),
            id: i.id,
            price: i.cash,
            stock: i.stock,
            most: i.max_stock,
            unlocked: i.unlocked,
        })
        .collect();
    ShopView { cash, fuel, items }
}

/// The scripts' support items she holds (bought or free), readable, for
/// the support menu.
fn stocked(m: &Mission) -> Vec<support::Stocked> {
    m.support_items()
        .into_iter()
        .filter(|i| i.stock > 0 || i.free > 0 || i.active)
        .map(|i| support::Stocked {
            name: {
                let shown = m.text(&i.name);
                if shown.is_empty() {
                    i.key.clone()
                } else {
                    shown
                }
            },
            method: i.designator.trim_end_matches(" Designator").to_owned(),
            count: u32::try_from(i.stock.max(0) + i.free.max(0))
                .unwrap_or(0)
                .max(u32::from(i.active)),
            free: i.free > 0 || i.active,
            uncounted: i.stock <= 0 && i.free <= 0,
            cash: i.cash.round() as u32,
            fuel: i.fuel.round() as u32,
            busy: m.busy_recruit(&i.key),
            key: i.key,
        })
        .collect()
}

/// The scripts' free support items, given her or taken back.
fn support_item(c: &Command) {
    match c {
        Command::Freebie {
            key,
            quantity,
            limit,
        } => {
            // Their item, in her stock as the scripts hold it
            // ([`stocked`]): called in, their own script brings it.
            eprintln!("mission: the scripts give her {quantity} {key:?} free (at most {limit:?})");
        }
        Command::RemoveFreebie(key) => {
            eprintln!("mission: the scripts take back her free {key:?}");
        }
        _ => {}
    }
}

/// Whether target `g` at `at`, brought down now, is another's strike's
/// doing ([`crate::strikes::Strikes::hers`]): it then dies to the scripts
/// as nobody's kill. `blasts` went off since the last look, `ram` is
/// where she drives hard, `wrecked` whether it was worn through.
fn falls_to_another(
    game: &mut Game,
    mission: &mut Mission,
    blasts: &[Vec3],
    ram: Option<Vec3>,
    (g, at): (u32, Vec3),
    wrecked: bool,
) -> bool {
    let (props, others) = (&game.scene.props, &game.combat.others_went_off);
    let caught = |p: Vec3| {
        let touches = props.touches(g, p, BLAST_PAD);
        touches.unwrap_or_else(|| p.distance(at) <= BLAST_REACH)
    };
    let hers = ram.is_some_and(|r| props.touches(g, r, RAM_PAD) == Some(true))
        || blasts.iter().any(|b| !others.contains(b) && caught(*b));
    let fell = game.destruction.felled_by_others(g, wrecked, hers);
    if fell {
        mission.kill(g);
    }
    fell
}

/// Breaks the state layers' models whose objects the scripts' world has
/// dead (a gate blown up), and takes down those it no longer has.
fn break_props(game: &mut Game, mission: &Mission) {
    // The last blast's push where it is known (it broke them), else
    // none: they come down where they stood.
    let blast = match (game.combat.last_blast, game.combat.last_push) {
        (Some(at), Some(push)) if push.at == at => Some(push),
        (at, _) => at.map(m2_engine::durability::BlastPush::none),
    };
    let scene = &mut game.scene;
    let Some(world) = &mut scene.world else {
        return;
    };
    let w = mission.world().borrow();
    let (dead, gone): (Vec<u32>, Vec<u32>) = {
        let mut dead = Vec::new();
        let mut gone = Vec::new();
        for (e, p) in scene.props.shown() {
            match w.objects.get(&e) {
                Some(o) if !o.alive && !p.wrecked => dead.push(e),
                // Not the scripts' (one of the island's, brought down).
                None if crate::destruct::adopted(e) => {}
                None => gone.push(e),
                _ => {}
            }
        }
        (dead, gone)
    };
    drop(w);
    let (mut fires, mut falling) = (Vec::new(), Vec::new());
    for e in dead {
        scene.props.wreck(&mut world.physics, e, blast);
        let shows = scene.props.state_effects(e, m2_engine::StateFx::COLLAPSE);
        fires.push((e, shows, game.destruction.struck_by_others(e)));
        if scene.props.broke_apart(e)
            && let Some(at) = scene.props.centre(e)
        {
            let template = scene.props.get(e).map_or(0, |(p, _)| p.template);
            let sent = scene
                .props
                .state_messages(e, m2_engine::StateFx::COLLAPSE, false);
            falling.push((at, template, sent));
            scene.props.heard_collapse(e);
        }
    }
    scene.props.hide(&mut world.physics, gone);
    // What broke apart shows what its model's `CollapseState` starts
    // (its smoke, the collapse's bits), and is heard coming down as its
    // state's messages say.
    for (e, shows, others) in fires {
        game.combat.state_shows_of(Some(e), shows, others);
    }
    for (at, template, sent) in falling {
        game.combat.collapse(at, template, &sent);
    }
}

/// How object `o` is turned: as its layer authored it, else by its yaw.
fn object_turn(o: &m2_game::api::Object) -> Quat {
    o.rotation
        .map_or_else(|| Quat::from_rotation_y(o.yaw), Quat::from_array)
}

/// The helicopter `pilot` flies (itself, if it is one), its template's
/// name and where it is.
fn copter_of(
    w: &m2_game::api::ScriptWorld,
    templates: &Templates,
    pilot: u32,
) -> Option<(Copter, String, Vec3)> {
    let guid = w
        .objects
        .get(&pilot)
        .and_then(|o| *o.vehicle)
        .unwrap_or(pilot);
    let o = w.objects.get(&guid)?;
    let template = templates.get(&o.name);
    let copter = Copter {
        guid,
        pilot,
        model: template.and_then(|t| t.model),
        bank: template.and_then(|t| t.engine),
    };
    Some((copter, o.name.clone(), Vec3::from(*o.position)))
}

/// Object `g` as a winch's load. A vehicle of theirs is the scene's;
/// anything else hangs as its template's model. A layer's object goes by
/// the template it was placed as, not by its own name (JetCon001's bomb
/// `JetCon001_BunkerBuster01` is a `Munitions (Bunker Buster)`).
fn load_of(
    w: &m2_game::api::ScriptWorld,
    templates: &Templates,
    catalogue: &[CatalogueEntry],
    g: u32,
) -> Option<Load> {
    let own = w.objects.get(&g)?.name.as_str();
    let name = (w.placed_as.get(&g).map(String::as_str))
        .filter(|t| templates.get(t).is_some())
        .unwrap_or(own);
    let vehicle = !template_models(name, templates, catalogue).is_empty();
    Some(Load {
        guid: g,
        model: (!vehicle)
            .then(|| templates.get(name).and_then(|t| t.model))
            .flatten(),
        leaves: if vehicle {
            Vec::new()
        } else {
            leaves(templates, name)
        },
        weight: templates
            .id(name)
            .and_then(|t| crate::game::pickup_weight(templates, t)),
        health: templates.health(name),
    })
}

/// Starts the helicopter a delivery's pilot flies (an `Ai.Deliver` order)
/// with what hangs from its winch, sends it home once it has let go (the
/// scripts' `MoveTo`), and takes away crates the scripts remove. A
/// delivery whose helicopter the scripts don't have arrives at once.
///
/// A support helicopter's landing ([`m2_game::mission::LAND`]) is flown
/// the same way, with nothing on the winch, down to the ground under its
/// goal's location: the copter delivery's is 50 m over the mark (its
/// script adds 50 to the mark's height), a soldier delivery's is the
/// mark itself (`MrxSoldierDelivery`; landed 50 m under it, its soldiers
/// came down underground). Once down its pilot gets out and walks off, and
/// the helicopter stays: its pilot's `MoveTo` doesn't send it home
/// (`landed`). It can't be flown in this game yet.
fn fly(game: &mut Game, mission: &mut Mission, landed: &mut HashSet<u32>, c: &Command) {
    match c {
        // The munitions helicopter's `Pickup` of what she tagged
        // (`MrxMunitionsPickup`: Ewan's UH1, its goal's target the
        // munition): its hook brought down onto it, its winch's magnet
        // takes it and it rises with it (the 360's `HeliPickup`,
        // `HeliPilot::pick_up`); then its goal is done, and the scripts'
        // callback takes every tagged munition up (`Munitions.
        // PickupAllMunitions`, which posts `MunitionsPickup`).
        Command::Goal {
            guid,
            goal,
            location: None,
            target: Some(t),
            ..
        } if goal == "Pickup" => {
            let none = Templates::default();
            let templates = game
                .scene
                .world
                .as_ref()
                .map_or(&none, |w| &w.index.template_db);
            let catalogue = game
                .scene
                .catalogue
                .as_ref()
                .map_or(&[][..], |c| c.vehicles.as_slice());
            let flight = {
                let w = mission.world().borrow();
                let copter = copter_of(&w, templates, *guid);
                w.objects
                    .get(t)
                    .map(|o| (Vec3::from(*o.position), object_turn(o)))
                    .zip(load_of(&w, templates, catalogue, *t))
                    .zip(copter)
            };
            match flight {
                Some((((at, turn), load), (copter, _, from))) => {
                    eprintln!(
                        "mission: {guid:#x} flies to pick up {t:#x} at {at:.1} from {from:.1}: {load:?}"
                    );
                    if load.model.is_none() {
                        eprintln!("mission: {t:#x} has no model for a magnet to take");
                    }
                    game.scene.flights.pick_up(copter, load, from, at, turn);
                }
                None => {
                    eprintln!("mission: {guid:#x} sent to pick up {t:#x}, not in the world");
                    mission.goal_ended(*guid, false);
                }
            }
        }
        Command::Goal {
            guid,
            goal,
            location: Some(to),
            haste,
            ..
        } if goal == "Deliver" || goal == m2_game::mission::LAND => {
            let to = &if goal == m2_game::mission::LAND {
                landed.insert(*guid);
                ground_under(game, Vec3::from(*to)).to_array()
            } else {
                *to
            };
            let none = Templates::default();
            let templates = game
                .scene
                .world
                .as_ref()
                .map_or(&none, |w| &w.index.template_db);
            let catalogue = game
                .scene
                .catalogue
                .as_ref()
                .map_or(&[][..], |c| c.vehicles.as_slice());
            let flight = {
                let w = mission.world().borrow();
                copter_of(&w, templates, *guid).map(|(copter, name, from)| {
                    let mut loads: Vec<Load> = w
                        .winch
                        .iter()
                        .filter(|(_, c)| **c == Some(copter.guid))
                        .filter_map(|(&g, _)| load_of(&w, templates, catalogue, g))
                        .collect();
                    loads.sort_by_key(|l| l.guid);
                    (copter, name, from, loads)
                })
            };
            match flight {
                Some((copter, name, from, loads)) => {
                    // A vehicle to carry that is already down (it loaded
                    // before the scripts hung it on the winch) is taken up,
                    // with her got out of it first.
                    for l in loads.iter().filter(|l| l.model.is_none()) {
                        let (Some(i), Some(world)) = (
                            game.scene
                                .vehicles
                                .iter()
                                .position(|v| v.guid == Some(l.guid)),
                            &mut game.scene.world,
                        ) else {
                            continue;
                        };
                        if let Some(p) = game.scene.player.as_mut().filter(|p| p.driving == Some(i))
                        {
                            let seat = game.ride.filter(|r| r.0 == i).map(|r| r.1);
                            get_out(&world.physics, &game.scene.vehicles[i], seat, p);
                        }
                        if let Some(id) = game.scene.vehicles[i].id.take() {
                            world.physics.remove_vehicle(id);
                            eprintln!("mission: {:#x} taken up to be carried", l.guid);
                        }
                    }
                    // A crate to carry is the one the scripts spawned, not a
                    // second: the prop put up where they spawned it goes
                    // while it hangs and once it is let go (the flight draws
                    // it). From the scripts: `MrxCopterDrop.Create` spawns
                    // its cargo once (`Pg.SpawnFromCamera`, out of her
                    // sight) and hangs that object on the winch
                    // (`Object.AttachCargoToWinch`); VzaCon001's grenade
                    // launcher drop stood twice, at its spawn too.
                    if let Some(world) = &mut game.scene.world {
                        for l in loads.iter().filter(|l| l.model.is_some()) {
                            if game.scene.props.get(l.guid).is_some() {
                                game.scene.props.hide(&mut world.physics, [l.guid]);
                                eprintln!(
                                    "mission: {:#x} taken down where it was spawned, to be carried",
                                    l.guid
                                );
                            }
                        }
                    }
                    eprintln!(
                        "mission: {name} flies a delivery from {from:.1} to {:.1}, model {}, \
                         sound bank {}, carrying {:?}",
                        Vec3::from(*to),
                        copter
                            .model
                            .map_or("unknown".to_owned(), |m| format!("{m:08x}")),
                        copter.bank.map_or("none".to_owned(), |b| format!(
                            "{b:08x} {}",
                            crate::sound::bank_name(b).unwrap_or("?")
                        )),
                        loads
                    );
                    game.scene
                        .flights
                        .start(copter, loads, from, Vec3::from(*to));
                    // `Ai.Deliver`'s fifth value: how low its load comes
                    // before it lets go (0x82311C50 puts it in the order,
                    // 0x822DC468 takes it so).
                    if let Some(h) = haste {
                        game.scene.flights.drop_height(*guid, *h);
                    }
                    if goal == m2_game::mission::LAND {
                        game.scene.flights.land(*guid);
                    }
                }
                None => mission.arrived(*guid, *to),
            }
        }
        Command::Goal {
            guid,
            goal,
            location: Some(to),
            ..
        } if goal == "MoveTo"
            && game.scene.flights.flying(*guid)
            // Landed, it stays once its pilot is out (a copter delivery's);
            // with the pilot still aboard (a soldier delivery's, once its
            // soldiers are down: `MrxSupport.GoHome`) it goes, freeing the
            // support's recruit for the next call.
            && (!landed.contains(guid) || mission.world().borrow().vehicle_of(*guid).is_some()) =>
        {
            eprintln!(
                "delivery: {guid} sent home (MoveTo) to {:.1}",
                Vec3::from(*to)
            );
            game.scene.flights.send_home(*guid, Vec3::from(*to));
        }
        // Sent off from a landing but kept where it is: say why, so a run
        // shows where the send-home chain stops.
        Command::Goal {
            guid,
            goal,
            location: Some(_),
            ..
        } if goal == "MoveTo" && landed.contains(guid) => {
            eprintln!(
                "delivery: {guid} sent off from its landing but stays (flying {}, seated {})",
                game.scene.flights.flying(*guid),
                mission.world().borrow().vehicle_of(*guid).is_some()
            );
        }
        Command::Remove(guid) => game
            .scene
            .flights
            .removed(*guid, game.scene.world.as_mut().map(|w| &mut w.physics)),
        _ => {}
    }
}

/// Carries out a script command about the player, the scripts' vehicles
/// or the layers they stream; true when it seated her in a vehicle the
/// island doesn't show, so she stands where it is.
/// The scripts' turret angle ([`VehicleCommand::Turret`]) on vehicle `v`:
/// its main turret (`main_turret`) through its physics, else the aimer
/// whose `Turret` record the hash names. A name it has no turret of does
/// nothing.
fn set_turret(
    v: &mut crate::scene::ParkedVehicle,
    physics: Option<&mut m2_engine::Physics>,
    turret: u32,
    angle: f32,
    yaw: bool,
) {
    let main = v.spec.tuning.turret.is_some_and(|t| t.main)
        && turret == m2_assets::name_hash(m2_engine::tuning::MAIN_TURRET);
    if main {
        match (yaw, v.id, physics) {
            (true, Some(id), Some(p)) => {
                p.turn_turret(id, angle);
                v.turret = p.turret_yaw(id).unwrap_or(angle);
            }
            (false, Some(id), Some(p)) => {
                p.aim_gun(id, angle);
                v.gun = p.gun_pitch(id).unwrap_or(angle);
            }
            (true, ..) => v.turret = angle,
            (false, ..) => v.gun = angle,
        }
        return;
    }
    if let Some(k) = v.spec.aimers.iter().position(|a| a.record.name == turret) {
        v.aims.resize(v.spec.aimers.len(), (0.0, 0.0));
        if yaw {
            v.aims[k].0 = angle;
        } else {
            v.aims[k].1 = angle;
        }
    }
}

/// A node's message to a prop's part (a building's `DestroyMsg`): the
/// part's state machine takes it from the state it is in now
/// ([`crate::props::Props::send_part`]), and each change of state it makes
/// is (the object, the part's machine name hash, the state's name hash),
/// for its object script's `OnStateChange` (0x82231380: the island
/// fortress's hears its part `cf37044a` go to `694683eb`). From the 360
/// code: a node destroyed sends its part's machine the message (0x82289020)
/// and the hook is called on each real change of state, with the machine
/// and state as name hashes ([`m2_game::object_hooks`]); the parts keep
/// their states between messages.
fn part_state_changes(game: &mut Game, c: &Command) -> Vec<(u32, u32, u32)> {
    let Command::NodeDamage {
        guid,
        node,
        message: Some(msg),
        ..
    } = c
    else {
        return Vec::new();
    };
    let props = &game.scene.props;
    let standing = props
        .model_parts(*guid)
        .and_then(|parts| parts.part_named(*node))
        .is_some_and(|k| !props.part_down(*guid, k));
    if !standing {
        return Vec::new();
    }
    game.scene
        .props
        .send_part(*guid, *node, *msg)
        .into_iter()
        .filter(|ch| !ch.sent_off)
        .map(|ch| (*guid, ch.machine, ch.state))
        .collect()
}

/// The scripts' local player (`Player.GetLocalPlayer`), the target's
/// player of the locks on her.
const LOCAL_PLAYER: u32 = 1;

/// Hands the scripts the locks on her vehicle since the last step
/// ([`crate::homing::ScriptSide`]): each missile fired on one becomes an
/// object of theirs (its template's `HomingMissile` script run on it),
/// then the events go to `AntiAir`'s handlers with the guids they know;
/// a missile in flight is kept where it is, and one burst or gone leaves
/// their world.
fn homing_to_scripts(
    game: &mut Game,
    mission: &mut m2_game::mission::Mission,
    rounds: &mut HashMap<u32, u32>,
) {
    use m2_game::mission::{HomingKind, HomingPost};
    let (fired, posts) = game.combat.scripts.take();
    let names = game
        .scene
        .world
        .as_ref()
        .map(|w| &w.index.template_db.names);
    for (round, template, at) in fired {
        let name = names.and_then(|n| n.get(&template).or_else(|| n.get(&(template | 1 << 31))));
        if let Some(name) = name {
            let guid = mission.homing_round(name, at.to_array());
            eprintln!("homing: the scripts' missile {guid:#x} ({name}), round {round}");
            rounds.insert(round, guid);
        }
    }
    for p in posts {
        let kind = match p.event {
            crate::homing::LockEvent::Start => HomingKind::Start,
            crate::homing::LockEvent::Update(s) => HomingKind::Update(s),
            crate::homing::LockEvent::Clear => HomingKind::Clear,
            crate::homing::LockEvent::Launched => HomingKind::Launched,
        };
        let post = HomingPost {
            kind,
            player: LOCAL_PLAYER,
            owner: p.locker.owner,
            vehicle: p.locker.vehicle,
            ammo: p.round.and_then(|r| rounds.get(&r).copied()),
        };
        let ran = mission.homing_post(post);
        if !matches!(kind, HomingKind::Update(_)) {
            eprintln!(
                "homing: AntiAir.{} owner {:#x} vehicle {:?} ammo {:?}: ran {ran}",
                kind.handler(),
                post.owner,
                post.vehicle.map(|v| format!("{v:#x}")),
                post.ammo.map(|a| format!("{a:#x}"))
            );
        }
    }
    let flying = game.combat.rounds_flying();
    rounds.retain(|round, guid| match flying.iter().find(|f| f.0 == *round) {
        Some(&(_, at, yaw)) => {
            mission.place(*guid, at.to_array(), yaw);
            true
        }
        None => {
            eprintln!("homing: the scripts' missile {guid:#x} is gone");
            mission.round_gone(*guid);
            false
        }
    });
}

/// The scripts' explosives destroyed since the last look die to them
/// (`ObjectDeath`; their blast has gone off already) and show their
/// wreck; those the scripts took away are let go.
fn spawned_explosives_gone(game: &mut Game, mission: &mut Mission) {
    let mut dead = Vec::new();
    let props = &game.scene.props;
    let blew_up = &game.destruction.blew_up;
    game.scene.explosives.retain(|e| match e.entity {
        Some(g) => match explosive_end(e.gone, blew_up.contains(&g), props.get(g).is_some()) {
            ExplosiveEnd::Dies { wreck } => {
                dead.push((g, wreck));
                false
            }
            ExplosiveEnd::Stands => true,
            ExplosiveEnd::TakenAway => false,
        },
        None => true,
    });
    for (g, wreck) in dead {
        eprintln!("mission: the scripts' explosive {g:#x} is destroyed");
        if wreck && let Some(w) = game.scene.world.as_mut() {
            game.scene.props.wreck(&mut w.physics, g, None);
        }
        mission.kill(g);
    }
}

/// What became of one of the scripts' explosives since the last look
/// ([`explosive_end`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExplosiveEnd {
    /// Destroyed: it dies to the scripts (`ObjectDeath`), showing its
    /// wreck if it has one to show (`wreck`).
    Dies { wreck: bool },
    /// Still standing.
    Stands,
    /// The scripts took it away: let go, no death.
    TakenAway,
}

/// What became of one of the scripts' explosives: destroyed by its own
/// health (`gone`, the fight's count) or blown up by the wear its prop
/// took (`blew_up`, [`crate::destruct::Destruction::blew_up`]: its blast
/// already gone off, nothing left of it), it dies, once, whichever broke
/// it. The 360 has one health for the object, so either is its death
/// (0x822889F8); the port counts its wear twice, as an explosive and as
/// a prop, and the run gc-1400-b7d5a315's fuel tank 0x40000289, broken
/// by a barrel's blast as a prop, never told the scripts (PmcCon018's
/// five points for it lost). Else, still there (`exists`) it stands;
/// gone from the props, the scripts took it away.
fn explosive_end(gone: bool, blew_up: bool, exists: bool) -> ExplosiveEnd {
    match (gone, blew_up, exists) {
        (_, true, _) => ExplosiveEnd::Dies { wreck: false },
        (true, false, _) => ExplosiveEnd::Dies { wreck: true },
        (false, false, true) => ExplosiveEnd::Stands,
        (false, false, false) => ExplosiveEnd::TakenAway,
    }
}

/// The vehicle command `c` takes off the patrol its layer gave it
/// ([`crate::traffic::Traffic::take_orders`]): the one whose driver is
/// given somewhere to go, told to stop, idle, attack or get out, or has
/// their goals cleared. Not for a passenger's goals, an order to speak or
/// turn, or a move with nowhere to go (it fails). The port's own rule: the
/// scripts' order has the last word, as before placed cars and tanks had
/// patrols.
fn ordered_off_patrol(mission: &Mission, c: &Command) -> Option<u32> {
    use m2_game::ai_order::Order;
    let w = mission.world().borrow();
    match c {
        Command::Goal {
            guid,
            goal,
            location,
            target,
            ..
        } => {
            let goes = match goal.as_str() {
                "MoveTo" => {
                    location.is_some() || target.is_some_and(|t| w.objects.contains_key(&t))
                }
                // Along a path whoever aboard is sent, their vehicle goes.
                "PathMove" => {
                    return w
                        .vehicle_of(*guid)
                        .filter(|_| target.is_some_and(|t| !mission.path(t).is_empty()));
                }
                "Idle" => true,
                _ => false,
            };
            w.driven_by(*guid).filter(|_| goes)
        }
        Command::Order { guid, order } => w
            .driven_by(*guid)
            .filter(|_| !matches!(order, Order::Speak(_) | Order::Face(_))),
        Command::ClearGoals { guid } => w.driven_by(*guid),
        _ => None,
    }
}

/// Takes the vehicles of a layer going out of the world (`entities`, the
/// layer's guids) away with it: their bodies out of the physics, the
/// scripts' guid and the layers' spot off them, and their guids forgotten
/// by the fleet, so the layer loaded again asks for and gets fresh ones.
/// How many went.
///
/// From the 360 code: `Pg.UnloadLayer` (0x82335DF8) releases the layer's
/// resource (type 0xE6B81A54, through 0x82336170 mode 1 and 0x8230AD60
/// to the resource manager's release 0x82846D48), and the layer
/// resource's unload (vtable 0x820EBE98, slot 0x82422978) frees every
/// instance record it made. Damage to an object marks its layer's
/// resource changed (+0x18 bit 0x10, 0x823F8670, called from
/// `Object.SetHealth` and the damage paths) so `Pg.ReloadLayer` reads it
/// afresh (0x8230AD60 mode 2) instead of keeping it. A Retry's scripts
/// unload the contract's layers and load them again, then watch the
/// layer's truck afresh (`MrxTaskObjectiveEnterVehicle`'s `ObjectDeath`).
/// Inferred: the instance records' release takes the world objects with
/// them (the exact call that frees a vehicle's object is not traced).
///
/// Before this the game kept the wreck through the reload and reported
/// it dead to the scripts every step, so the restarted contract's
/// `ObjectDeath` watcher on it cancelled the contract again at once
/// (nightly 2026-12-14: OilCon020, PirCon003, PirCon004 cancelled eight
/// times in a row).
fn drop_layer_vehicles(game: &mut Game, fleet: &mut Fleet, entities: &[u32]) -> usize {
    game.traffic.release(entities);
    let driving = game.scene.player.as_ref().and_then(|p| p.driving);
    let gone = layer_vehicles_gone(&mut game.scene.vehicles, driving, entities);
    if let Some(world) = game.scene.world.as_mut() {
        for &id in &gone.bodies {
            world.physics.remove_vehicle(id);
        }
    }
    if gone.hers
        && let Some(p) = game.scene.player.as_mut()
    {
        p.driving = None;
        p.chase_target = None;
    }
    for g in &gone.guids {
        fleet.requested.remove(g);
        game.scene.script_owned.remove(g);
        game.scene.ruins.remove(g);
        game.scene.mission_crews.remove(g);
        game.scene.boarded.remove(g);
        game.scene.adopt_on_load.remove(g);
    }
    gone.count
}

/// What [`layer_vehicles_gone`] took off the layer's vehicles.
#[derive(Debug, Default, PartialEq)]
struct LayerVehiclesGone {
    /// Their bodies, to take out of the physics.
    bodies: Vec<m2_engine::VehicleId>,
    /// The scripts' guids and the layers' entities they were.
    guids: Vec<u32>,
    /// Whether she was driving one.
    hers: bool,
    count: usize,
}

/// A vehicle of the scripts' own (`Pg.Spawn`), its body out, that `c`
/// removes is gone for good (`Object.Remove`: `Obj_RemoveHibernate`
/// 0x8225ACB8): no layer brings it again. A layer's keeps its entry, for
/// the layer may come again with the same guid, and so does one she sits
/// in (`hers`).
fn removed_for_good(v: &mut crate::scene::ParkedVehicle, c: &Command, hers: bool) {
    let own = v.guid.is_some_and(|g| g >= m2_game::api::FIRST_SPAWNED);
    if matches!(c, Command::Remove(_)) && own && !hers {
        v.leave();
    }
}

/// Detaches the vehicles of the layer whose guids are `entities`: the
/// scripts' (by guid) and the layers' own (by spot). Each keeps its slot
/// (the scene's vehicles are kept by index) but loses its body, guid,
/// spot and crew ([`leave`](crate::scene::ParkedVehicle::leave)), so
/// nothing finds, places or reports it again.
fn layer_vehicles_gone(
    vehicles: &mut [crate::scene::ParkedVehicle],
    driving: Option<usize>,
    entities: &[u32],
) -> LayerVehiclesGone {
    let entities: HashSet<u32> = entities.iter().copied().collect();
    let mut gone = LayerVehiclesGone::default();
    for (i, v) in vehicles.iter_mut().enumerate() {
        let of_layer = v.guid.is_some_and(|g| entities.contains(&g))
            || v.spot.is_some_and(|(e, _, _)| entities.contains(&e));
        if !of_layer {
            continue;
        }
        gone.hers |= driving == Some(i);
        gone.guids.extend(v.guid);
        gone.guids.extend(v.spot.map(|s| s.0));
        gone.bodies.extend(v.leave());
        gone.count += 1;
    }
    gone
}

/// Runs `script` as a contract's and does what it asks of `game`, with no
/// mission going (for `--mounted-gun-check`).
pub(crate) fn run_script(game: &mut Game, script: &str) -> anyhow::Result<()> {
    let failed = |e: m2_game::mission::MissionError| anyhow::anyhow!("{e}");
    let data = m2_game::mission::GameData::default();
    let mut mission = Mission::new(data, "Mattias", [0.0; 3]).map_err(failed)?;
    mission.run(script, "check").map_err(failed)?;
    for c in mission.take_commands() {
        obey(game, &mission, &mut Fleet::default(), &c);
    }
    Ok(())
}

fn obey(game: &mut Game, mission: &Mission, fleet: &mut Fleet, c: &Command) -> bool {
    if let Some(v) = ordered_off_patrol(mission, c) {
        game.traffic.take_orders(v);
    }
    // Whoever is put in another seat is out of their own first. From the 360
    // code: 0x822A03F8 calls 0x822A1280 on the newcomer too.
    if let Command::EnterVehicle {
        guid,
        left: Some(at),
        ..
    } = c
        && *guid != PLAYER
    {
        off_seat(game, fleet, *guid, *at);
    }
    // A goal, or none, in place of an order being carried out
    // ([`crate::orders`]).
    if let Command::Goal { guid, .. }
    | Command::Order { guid, .. }
    | Command::ClearGoals { guid }
    | Command::Remove(guid) = c
        && fleet.orders.cancel(*guid)
    {
        game.scene.people.release(*guid);
        game.gunships.hold(*guid);
    }
    // And of a path flown ([`crate::gunships`]).
    if let Command::Goal { guid, .. }
    | Command::Order { guid, .. }
    | Command::ClearGoals { guid }
    | Command::Remove(guid) = c
        && game.gunships.quit_path(*guid)
    {
        eprintln!("mission: {guid:#x} leaves the path they fly");
    }
    // A person the scripts make (`Pg.Spawn` of a person's template) stands
    // as a layer's spawn would; one they take away goes.
    match c {
        Command::Spawn {
            guid,
            what,
            position,
            yaw,
        } => {
            // The smoke a refused call leaves (its designator's `OnDeny`).
            if game.combat.smoke_spawned(what, Vec3::from(*position)) {
                eprintln!("mission: {what} at {position:.1?}");
            }
            // One whose template scales gravity (a paratrooper) falls from
            // where it was made.
            if let Some((s, scale)) = game.scene.world.as_ref().and_then(|w| {
                let db = &w.index.template_db;
                let s = db.scripted_spawn(*guid, what, Vec3::from(*position), *yaw)?;
                let scale = db
                    .ids(what)
                    .first()
                    .and_then(|id| db.gravity_scales.get(id).copied());
                Some((s, scale))
            }) {
                game.scene.people.scripted_spawn(s, scale);
            }
            // A prop of theirs (PirCon004's organ boxes) stands as a
            // layer's would.
            if let (Some(w), Some(install)) =
                (game.scene.world.as_ref(), game.scene.install.as_ref())
                && let Some(o) =
                    w.index
                        .template_db
                        .scripted_prop(*guid, what, Vec3::from(*position), *yaw)
                && game
                    .scene
                    .props
                    .show_spawned(install, &w.index.template_db, &o)
            {
                eprintln!("mission: {what} put up as {guid:#x} at {:.1?}", position);
                // One that blows up when destroyed (an explosive barrel,
                // a fuel tank) is worn down by blasts, rounds and blows as
                // the island's own are: the 360 makes a scripts' object
                // from its template as it does a placed one, its health
                // and what it leaves on dying with it (inferred: the
                // spawn's path through the object factory isn't traced).
                // PmcCon018's 41 barrels stood through every strike.
                if let Some(e) = game.scene.world.as_ref().and_then(|w| {
                    crate::combat::explosive(
                        &w.index.template_db,
                        o.template,
                        o.position,
                        crate::combat::SPAWNED,
                        Some(*guid),
                    )
                }) {
                    game.scene.explosives.push(e);
                }
            }
        }
        // The armies go for it before anything else (0x822E0988).
        Command::PriorityTarget(guid) => {
            eprintln!("war: {guid:#x} is made a priority target");
            game.scene.people.priority.insert(*guid);
        }
        // An effect the scripts start on a prop's hardpoint, or stop
        // (`ObjectState.StartEmitter` / `StopEmitter`). From the 360 code:
        // 0x8222FA68 finds the hardpoint on the object's model (0x8241E720:
        // a node of that name, else a skeleton bone of it) and starts
        // nothing when there is none; else it spawns the template there and
        // links it to the object, which it then follows (0x83656008).
        // 0x8222FD78 stops every one linked to the object from that
        // template.
        Command::Emitter {
            guid,
            hardpoint,
            effect,
            on,
        } => {
            let owner = crate::combat::prop_owner(*guid);
            if *on && game.combat.marker_smokes(*guid, *effect) {
                eprintln!("emitter: her marker {guid:#x} starts {effect:08x}");
            } else if !*on {
                let stopped = game
                    .scene
                    .particles
                    .as_mut()
                    .map_or(0, |p| p.stop(owner, *effect));
                let fires = game.combat.ignitors.stop(owner, Some(*effect));
                eprintln!(
                    "emitter: {guid:#x} stops {effect:08x}: {stopped} running, {fires} burning"
                );
            } else if let Some(((local, turn), (place, rotation))) =
                game.scene.props.hardpoint(*guid, *hardpoint)
            {
                let scene = &mut game.scene;
                let surface = scene.props.get(*guid).map(|(p, _)| p.model).and_then(|m| {
                    let hidden = scene.props.hidden_now(*guid)?;
                    let data = scene.source.as_mut()?.model(m).ok()?;
                    let model = data.parse().ok()?;
                    Some(std::sync::Arc::new(m2_engine::particles::Surface::of(
                        &model, *hardpoint, &hidden,
                    )))
                });
                eprintln!(
                    "emitter: {guid:#x} starts {effect:08x} on hardpoint {hardpoint:08x} at {:.2?}",
                    (place + rotation * local).to_array()
                );
                game.combat.game_fx.push(crate::combat::GameFx {
                    template: crate::combat::FxTemplate::Hash(*effect),
                    at: place + rotation * local,
                    hold: None,
                    turn: Some(rotation * turn),
                    owner: Some((owner, local, turn)),
                    // Its prop's surface under the hardpoint, for a
                    // template that gives off over it (0x8222FA68).
                    surface: surface.map(|s| (s, (place, rotation))),
                });
            } else {
                eprintln!(
                    "emitter: {guid:#x} has no hardpoint {hardpoint:08x}: {effect:08x} not started"
                );
            }
        }
        Command::Remove(guid) => {
            // Her smoke grenade goes, and with it, as with any object, the
            // effects started on it and their fires. From the 360 code:
            // what is linked to it (0x83656008) sleeps and is destroyed
            // with it (0x82259B78, 0x82409E30), its effect's record too
            // (0x82404390), and an effect without one gives off nothing
            // more (0x8240ADF8, 0x821DBE70).
            game.combat.marker_gone(*guid);
            game.combat.object_gone(*guid);
            game.destruction.object_gone(*guid);
            let ended = game
                .scene
                .particles
                .as_mut()
                .map_or(0, |p| p.object_gone(*guid));
            if ended > 0 {
                eprintln!("emitter: {guid:#x} is taken away: {ended} of its effects end");
            }
            game.scene.people.priority.remove(guid);
            game.scene
                .people
                .scripted_gone(game.scene.world.as_mut().map(|w| &mut w.physics), *guid);
            if let Some(w) = game.scene.world.as_mut() {
                game.scene.props.hide(&mut w.physics, [*guid]);
            }
        }
        _ => {}
    }
    let index = |vehicles: &[crate::scene::ParkedVehicle], guid: &u32| {
        vehicles.iter().position(|v| v.guid == Some(*guid))
    };
    match c {
        // The scripts push one of their vehicles (`Object.ApplyImpulse`,
        // `Object.ApplyPointImpulse`): in its own space turned (and the
        // point placed) by its transform first, as the 360 natives do.
        Command::Impulse {
            guid,
            impulse,
            local,
        } => {
            if let Some(id) =
                index(&game.scene.vehicles, guid).and_then(|i| game.scene.vehicles[i].id)
                && let Some(world) = game.scene.world.as_mut()
                && let Some(t) = world.physics.vehicle_transform(id)
            {
                let mut push = Vec3::from(*impulse);
                if *local {
                    push = t.transform_vector3(push);
                }
                world.physics.impulse_vehicle(id, push);
            }
        }
        Command::PointImpulse {
            guid,
            impulse,
            point,
            local,
        } => {
            if let Some(id) =
                index(&game.scene.vehicles, guid).and_then(|i| game.scene.vehicles[i].id)
                && let Some(world) = game.scene.world.as_mut()
                && let Some(t) = world.physics.vehicle_transform(id)
            {
                let (mut push, mut at) = (Vec3::from(*impulse), Vec3::from(*point));
                if *local {
                    push = t.transform_vector3(push);
                    at = t.transform_point3(at);
                }
                world.physics.push_vehicle(id, push, at);
            }
        }
        // `Object.SetWinchState` on one of the scripts' helicopters: its
        // winch takes that state and pays out or reels in to match.
        // `Vehicle.SetTurretYaw` / `SetTurretPitch` (0x82347E00,
        // 0x82347D20): the turret the name hash names takes that angle as
        // its target, radians as the script gives it (the turret message
        // 0x82275CD8 sets yaw +0x0C or pitch +0x10 unconverted, which the
        // turret action turns towards, 0x82275608): the main turret
        // through its physics, another (a seat's) as its aim.
        Command::Vehicle(VehicleCommand::Turret {
            vehicle,
            turret,
            angle,
            yaw,
        }) => {
            if let Some(i) = index(&game.scene.vehicles, vehicle) {
                let physics = game.scene.world.as_mut().map(|w| &mut w.physics);
                set_turret(&mut game.scene.vehicles[i], physics, *turret, *angle, *yaw);
            }
        }
        // `Vehicle.SetParts` (0x82348AF8): an alarm tower's lamp and
        // turning bone ([`crate::props::Props::switch_part`]).
        Command::Vehicle(VehicleCommand::Part { vehicle, part, on }) => {
            game.scene
                .props
                .switch_part(*vehicle, u32::from(*part), *on);
        }
        Command::WinchState { carrier, state } => {
            let s = [
                WinchState::Retracted,
                WinchState::Deployed,
                WinchState::Deploying,
                WinchState::Retracting,
            ][usize::from(state & 3)];
            if let Some(id) =
                index(&game.scene.vehicles, carrier).and_then(|i| game.scene.vehicles[i].id)
            {
                game.winches.set_state(id, s);
            }
        }
        // `Object.AttachCargoToWinch` (0x82333460 -> 0x82195C30) and
        // `Object.DetachCargoFromWinch` (0x82333640 -> 0x82195FF8) on one
        // of the scripts' helicopters with a winch in play: hooked at its
        // hang point, or let go. Others hang their cargo as
        // [`crate::flights`] carries it.
        Command::Winch { cargo, carrier } => {
            let id =
                |g: &u32| index(&game.scene.vehicles, g).and_then(|i| game.scene.vehicles[i].id);
            let (cargo_id, carrier_id) = (id(cargo), carrier.as_ref().and_then(id));
            match (carrier_id, cargo_id) {
                (Some(heli), Some(load)) => {
                    let all = game.winch_cargo();
                    if let Some(c) = all
                        .iter()
                        .find(|c| c.id == crate::winches::Load::Vehicle(load))
                        && let Some(world) = game.scene.world.as_mut()
                    {
                        let hooked = game.winches.attach(&mut world.physics, heli, c);
                        eprintln!(
                            "mission: winch cargo {cargo:#x} on {carrier:x?}: hooked {hooked}"
                        );
                    }
                }
                (None, Some(load)) if carrier.is_none() => {
                    if let Some(heli) = game.winches.carrier_of(load)
                        && let Some(world) = game.scene.world.as_mut()
                    {
                        game.winches.detach(&mut world.physics, heli);
                    }
                }
                (None, None) if carrier.is_none() => {
                    let held = game.winches.props_held();
                    if let Some(&(_, heli)) = held.iter().find(|(g, _)| g == cargo)
                        && let Some(world) = game.scene.world.as_mut()
                    {
                        game.winches.detach(&mut world.physics, heli);
                    }
                }
                _ => {}
            }
        }
        // Seated in one of the scripts' vehicles that is placed: drive it.
        Command::EnterVehicle { guid, vehicle, .. } if *guid == PLAYER => {
            if let Some(i) = index(&game.scene.vehicles, vehicle)
                .filter(|&i| game.scene.vehicles[i].id.is_some())
                && let Some(p) = game.scene.player.as_mut()
            {
                p.driving = Some(i);
                game.scripts_seated = true;
                return false;
            }
            // One still to load (the start's boat): she waits where it is,
            // to be seated once it is placed.
            let w = mission.world().borrow();
            let catalogue = game
                .scene
                .catalogue
                .as_ref()
                .map_or(&[][..], |c| c.vehicles.as_slice());
            let models = w.objects.get(vehicle).map(|o| {
                let placed = w.placed_as.get(vehicle).map(String::as_str);
                object_models(
                    *vehicle,
                    &o.name,
                    placed,
                    game.scene.world.as_ref(),
                    catalogue,
                )
            });
            // A helicopter its pilot flies (the scripts' transit seats her
            // in the Lucky Lady again, "p"): she rides in it.
            if models.as_ref().is_some_and(|m| ai_flown(&w, *vehicle, m)) {
                drop(w);
                if game.aboard != Some(*vehicle) {
                    eprintln!("mission: the scripts seat her in {vehicle:#x} as a passenger");
                    game.aboard = Some(*vehicle);
                }
                return false;
            }
            if let Some(o) = w.objects.get(vehicle)
                && models.is_some_and(|m| !m.is_empty())
            {
                let at = Vec3::from(o.position);
                drop(w);
                fleet.reenter = Some(*vehicle);
                fleet.boarding = BOARDING;
                fleet.look = 0;
                if let Some(p) = game.scene.player.as_mut() {
                    p.character.position = at;
                    p.character.velocity = Vec3::ZERO;
                    p.driving = None;
                    p.chase_target = None;
                }
                eprintln!("mission: she waits at {at:.1} for {vehicle:#x} to load, to be seated");
                return false;
            }
        }
        // Turned by the scripts (`Object.SetYaw`, or put at a locator with
        // `Object.SetTransformToObject`: the HQ's briefing faces her to
        // its starter). Their yaw is taken as her facing, both about
        // +y from +z (inferred: the briefing's two spots face each other
        // by it, 0.58 and -2.54).
        Command::Turn { guid, yaw } if *guid == PLAYER => {
            if let Some(p) = game.scene.player.as_mut()
                && p.driving.is_none()
            {
                p.facing = *yaw;
            }
            return false;
        }
        Command::Turn { guid, yaw } => {
            game.scene.people.turn_scripted(*guid, *yaw);
            // A prop too (an outpost's intercom, put on its set's
            // hardpoint).
            if let Some(world) = &mut game.scene.world {
                game.scene.props.turn(&mut world.physics, *guid, *yaw);
            }
            return false;
        }
        // The briefings' camera shots: held until the scene ends.
        Command::CameraShot { shot, base, target } => {
            eprintln!("mission: camera shot {shot} from {base:#x} to {target:#x}");
            game.shot = Some(crate::game::Shot {
                name: shot.clone(),
                base: *base,
                target: *target,
                view: None,
                unplaced_logged: false,
            });
            return false;
        }
        // `Camera.SetPitch` on her camera, as the camera she has takes it
        // (the 360's `0xDD8FBBCF` handlers: 0x824C2480, 0x824C0DF0,
        // 0x824C5E18).
        Command::CameraPitch(radians) => {
            if let Some(p) = game.scene.player.as_mut() {
                p.set_camera_pitch(*radians);
                eprintln!("mission: her camera's pitch set by {radians:.3} rad");
            }
            return false;
        }
        // `Camera.SetYaw` on her camera, as the camera she has takes it
        // (the 360's `0xC5F069BC`: 0x824C5E18 on foot, no other).
        Command::CameraYaw(radians) => {
            if let Some(p) = game.scene.player.as_mut() {
                if p.set_camera_yaw(*radians) {
                    eprintln!(
                        "mission: her camera turned by the scripts' {radians:.3} rad: she faces {:.3}, it looks {:.3}",
                        p.facing, p.yaw
                    );
                } else {
                    eprintln!("mission: the scripts' camera yaw is not for the camera she has");
                }
            }
            return false;
        }
        Command::AimMode(on) => {
            // No change to her reticle. Inferred: no reader of the flag
            // was found in the original's HUD code, which is no proof
            // that there is none. PmcCon031 turns it off for the whole
            // contract, with a gun in her hands. Its movement message
            // is not ported
            // (docs/fidelity/gaps/mounted-gun-models-and-reticles.md).
            eprintln!(
                "mission: her aim mode {} (her reticle stays)",
                if *on { "on" } else { "off" }
            );
            return false;
        }
        Command::Cinematic(on) => {
            if game.cinematic != *on {
                game.cinematic = *on;
                eprintln!(
                    "mission: cinematic mode {}: her controls are {}",
                    if *on { "on" } else { "off" },
                    if *on { "the scene's" } else { "hers again" }
                );
            }
            if !on && game.shot.take().is_some() {
                eprintln!("mission: the scene ends; the camera is hers again");
            }
            if !on && game.raw.held() > 0 {
                eprintln!(
                    "raw-clip: the scene ends; {} let go of their clips",
                    game.raw.held()
                );
                game.raw.release(&mut game.scene);
            }
            return false;
        }
        // A briefing frame's clip for one of its actors, by name.
        // The scripts hear how long it runs, drawn or not (`Event.
        // HumanAnimationNearlyCompleted`: the briefings' spiel lines).
        Command::RawClip { guid, clip, driven } => {
            let person = game.scene.people.made_by_scripts(*guid)
                || game
                    .scene
                    .world
                    .as_ref()
                    .is_some_and(|w| is_spawn(w, *guid));
            let started = game
                .raw
                .start(&mut game.scene, *guid, clip, *driven, person);
            let length = match started {
                Ok((length, drawn)) => {
                    let yet = if drawn { "" } else { ", not drawn yet" };
                    eprintln!("raw-clip: {guid:#x} plays {clip} ({length:.2} s{yet})");
                    Some(length)
                }
                Err(why) => {
                    let length = crate::raw::length(&mut game.scene, clip);
                    eprintln!(
                        "raw-clip: {guid:#x} cannot play {clip}: {why}; it runs {length:?} s"
                    );
                    length
                }
            };
            if let Some(seconds) = length {
                mission.world().borrow_mut().raw_clip_length(*guid, seconds);
            }
            return false;
        }
        // The wardrobe's pick: put on her before the next frame.
        Command::Outfit { guid, model } if *guid == PLAYER => {
            game.outfit_wanted = Some(model.clone());
            return false;
        }
        Command::ExitVehicle(guid) if *guid == PLAYER => {
            fleet.reenter = None;
            if let Some(g) = game.aboard {
                eprintln!("mission: the scripts take her out of {g:#x}");
                put_out_of_ride(game, g);
                game.rode = None;
                return false;
            }
            let (Some(world), Some(p)) = (&game.scene.world, game.scene.player.as_mut()) else {
                return false;
            };
            if let Some(i) = p.driving
                && let Some(v) = game.scene.vehicles.get(i)
            {
                let seat = game.ride.filter(|r| r.0 == i).map(|r| r.1);
                get_out(&world.physics, v, seat, p);
            }
            return false;
        }
        // Every goal of an AI cleared (`Ai.RemoveGoal` with `Handle` 0:
        // OilCon001's executive, PmcCon003's pursuers before their next
        // goal): a route it runs on foot is dropped, a path its vehicle
        // drives is left, and her own `MoveTo` is forgotten.
        Command::ClearGoals { guid } => {
            if *guid == PLAYER {
                fleet.player_goal = None;
            }
            game.scene.people.clear_goals(*guid);
            let vehicle = mission.world().borrow().vehicle_of(*guid);
            if game.paths.stop(vehicle.unwrap_or(*guid)) {
                eprintln!("mission: {guid:#x}'s goals cleared: its vehicle leaves its path");
            }
            return false;
        }
        // An order ([`crate::orders`]): the way or path they were on is
        // left for it.
        Command::Order { guid, order } => {
            if *guid == PLAYER {
                return false;
            }
            eprintln!("orders: {guid:#x} is told to {order:x?}");
            game.scene.people.clear_goals(*guid);
            if let Some(v) = mission.world().borrow().driven_by(*guid) {
                game.paths.quit(v);
            }
            fleet.orders.give(*guid, *order);
            return false;
        }
        // A vehicle's door the scripts open or shut (`Vehicle.OpenDoor`:
        // PmcCon033's targets stand up on their `pivot`; a tank's hatch):
        // it swings as her boarding's do ([`crate::hijack::Hijacks`]).
        Command::Door { guid, door, open } => {
            game.door_requests.push((*guid, *door, *open));
            return false;
        }
        // In or out of the living world (`Ai.LivingWorld`: `MrxFollow`
        // takes out one following her): out, pushed off their post they
        // stay where they end up.
        Command::LivingWorld { guid, on } => {
            game.scene.people.set_living_world(*guid, *on);
            return false;
        }
        // A helicopter idling on its goal keeps its rotor turning, or not
        // (`MaintainRotorSpeed`: 0x822AF0E0).
        Command::KeepRotor { guid, keep } => {
            game.scene.flights.keep_rotor(*guid, *keep);
            eprintln!("delivery: {guid} keeps its rotor turning: {keep}");
            return false;
        }
        // Someone following her (`Ai.Role` `Follow`: a VIP to deliver).
        Command::Follow {
            guid,
            target,
            near,
            role,
        } => {
            game.scene
                .people
                .follow(*guid, target.is_some().then_some(*near), *role);
            return false;
        }
        // One the scripts seated in a vehicle of theirs (a soldier
        // delivery's riders, its pilot) gets out at its exit
        // ([`set_out_at_exit`]).
        Command::ExitVehicle(guid)
            if *guid != PLAYER && fleet.passengers.contains_key(guid) && {
                off_crew(game, fleet, *guid);
                let place = (
                    &game.scene.flights,
                    &game.scene.vehicles[..],
                    game.scene.world.as_ref(),
                );
                set_out_at_exit(place, &mut game.scene.people, mission, fleet, *guid)
            } =>
        {
            return false;
        }
        // Made by the scripts and seated at once in a helicopter of theirs
        // (a soldier delivery's riders and pilot, a pursuit helicopter's,
        // made with it in the air): aboard from the start, out of play,
        // as the 360 makes them in their seats, not falling from where
        // they were made; their seat noted, to get out by its exit.
        // Others the scripts seat at once (a tank's commander) are left
        // as before.
        Command::EnterVehicle {
            guid,
            vehicle,
            seat,
            ..
        } if *guid != PLAYER
            && fleet.riding != Some(*vehicle)
            && script_helicopter(game, mission, *vehicle)
            && game.scene.people.seat_made(*guid) =>
        {
            let seated = if seat.eq_ignore_ascii_case("d") {
                Seated::Driver
            } else {
                next_rider_seat(game, fleet, *vehicle)
            };
            fleet.passengers.insert(*guid, (*vehicle, seated));
            eprintln!("people: {guid:08x} made in their seat ({seated:?}) in {vehicle:#x}");
            return false;
        }
        // Anyone else they seat in a vehicle that isn't hers rides in it.
        // Before, they were taken for followers: gone from play and, 15 s
        // on, set down at her side; one not in play yet stayed out of it
        // and stood where they were made (OilCon002's hostage, 30 m from
        // the van he is held in).
        Command::EnterVehicle { guid, vehicle, .. }
            if *guid != PLAYER
                && fleet.riding != Some(*vehicle)
                && !game.scene.people.follows_her(*guid)
                && seat_aboard(game, mission, fleet, *guid, *vehicle) =>
        {
            return false;
        }
        // A follower gets into her vehicle (`MrxFollow`: `Vehicle.Enter(v,
        // actor, "p")`) and rides it, out of play, or gets out beside her.
        Command::EnterVehicle { guid, .. } | Command::ExitVehicle(guid) if *guid != PLAYER => {
            let entering = matches!(c, Command::EnterVehicle { .. });
            let at = game.focus();
            if let Some(world) = &mut game.scene.world
                && game
                    .scene
                    .people
                    .board(&mut world.physics, *guid, entering, at)
            {
                eprintln!(
                    "people: {guid:08x} {} her vehicle",
                    if entering { "rides" } else { "gets out of" }
                );
                if !entering
                    && !is_spawn(world, *guid)
                    && let Some((template, model)) =
                        scripted_person(mission, &world.index.template_db, *guid)
                {
                    game.scene
                        .people
                        .bring_scripted(*guid, &template, model, at);
                }
            }
            return false;
        }
        // A delivery's load let go: falling from where it hung.
        Command::Move { guid, .. } if fleet.dropped.remove(guid) => return false,
        // Set out at their helicopter's exit: not moved round it.
        Command::Move { guid, .. } if fleet.set_out.remove(guid) => return false,
        // Moved by the scripts: a vehicle is placed afresh where they now
        // say, with her back in it if she was driving it; a layer's model
        // or person just moves.
        Command::Move { guid, .. } | Command::Remove(guid) if *guid != PLAYER => {
            if matches!(c, Command::Remove(_)) {
                off_crew(game, fleet, *guid);
                fleet.passengers.remove(guid);
            }
            if let (Some(i), Some(world)) =
                (index(&game.scene.vehicles, guid), &mut game.scene.world)
                && let Some(id) = game.scene.vehicles[i].id.take()
            {
                world.physics.remove_vehicle(id);
                let driving = game.scene.player.as_ref().and_then(|p| p.driving);
                // She goes with it, as when they seat her in one: there,
                // so the ground loads around it and it is placed, with
                // the same time to be. Not where they hide it under the
                // island; there she stays on foot.
                if let Command::Move { position, .. } = c
                    && driving == Some(i)
                    && position[1] > HIDDEN_BELOW
                    && let Some(p) = game.scene.player.as_mut()
                {
                    fleet.reenter = Some(*guid);
                    fleet.boarding = BOARDING;
                    p.drop_at(Vec3::from(*position));
                    p.driving = None;
                    p.chase_target = None;
                    eprintln!(
                        "mission: the scripts moved {guid:#x} with her in it: she waits at \
                         {:.1?} to be seated again",
                        position
                    );
                }
            }
            if let Some(i) = index(&game.scene.vehicles, guid) {
                let hers = game.scene.player.as_ref().and_then(|p| p.driving) == Some(i);
                removed_for_good(&mut game.scene.vehicles[i], c, hers);
            }
            // Gone, or hidden, while she waited to get in: the wait ends
            // on the next step as if it had run out, so she stays out (and
            // goes ashore if she waits in the sea, as for the start's boat)
            // and the scripts hear where she is again.
            if fleet.reenter == Some(*guid)
                && match c {
                    Command::Move { position, .. } => position[1] <= HIDDEN_BELOW,
                    _ => true,
                }
            {
                fleet.boarding = 1;
            }
            let scene = &mut game.scene;
            if let Some(world) = &mut scene.world {
                match c {
                    Command::Move { position, .. } => {
                        let at = Vec3::from(*position);
                        scene.props.put(&mut world.physics, *guid, at);
                        // A person the layers place (a story character):
                        // there they stand. One the scripts made (the HQ
                        // briefings' starter, made at the origin and then
                        // put at a hardpoint): comes in there, or moves if
                        // in play. Any other of theirs on foot (a soldier
                        // delivery's, set down): brought into play there.
                        if is_spawn(world, *guid) {
                            scene.people.put(*guid, at);
                        } else if (seated(mission, *guid) || !scene.people.move_scripted(*guid, at))
                            && let Some((template, model)) =
                                scripted_person(mission, &world.index.template_db, *guid)
                        {
                            scene.people.bring_scripted(*guid, &template, model, at);
                        }
                    }
                    _ if is_spawn(world, *guid) => {
                        scene.people.script_kill(&mut world.physics, *guid, true);
                    }
                    _ => {}
                }
            }
            return false;
        }
        // Sent somewhere herself (an outpost's rushers, those near its flag,
        // include the player): her goal is done when she gets there.
        Command::Goal {
            guid,
            goal,
            target: Some(to),
            ..
        } if goal == "MoveTo" && *guid == PLAYER => {
            let at = mission
                .world()
                .borrow()
                .objects
                .get(to)
                .map(|o| Vec3::from(o.position));
            if let Some(at) = at
                && fleet.player_goal.is_none_or(|g| g.0 != *to)
            {
                eprintln!("mission: the scripts send her to {to:#x} at {at:.1}");
                fleet.player_goal = Some((*to, at));
            }
            return false;
        }
        // A helicopter's pilot sent to a place flies there: the 360's
        // `HeliMove` (0x822AEF08), what 0x822DC468 has them do for this goal
        // too, is the first leg of a path, here one of a single point. One in
        // play or of a layer; any other the scripts made is refused below, as
        // a delivery's is once its flight is over.
        Command::Goal {
            guid,
            goal,
            location,
            target,
            ..
        } if goal == "MoveTo"
            && *guid != PLAYER
            && !game.scene.flights.flying(*guid)
            && flown_to_place(game, mission, *guid).is_some() =>
        {
            let (at, label) = {
                let w = mission.world().borrow();
                let of = |g: &u32| w.objects.get(g).map(|o| *o.position);
                let at = location.or_else(|| target.as_ref().and_then(of));
                let v = w.driven_by(*guid).and_then(|v| w.objects.get(&v));
                (at.map(Vec3::from), v.map(|o| o.name.clone()))
            };
            let flight = at.and_then(|at| HeliPath::new(&[at], &[at], AtEnd::Done, None, 0.0));
            match (flown_to_place(game, mission, *guid), at, flight) {
                (Some(v), Some(at), Some(flight)) => {
                    eprintln!("mission: {guid:#x} flies {v:#x} to {at:.1} (MoveTo)");
                    game.gunships
                        .send_along(v, *guid, &label.unwrap_or_default(), flight);
                }
                _ => fleet.refuse(*guid, "its place is not in the world"),
            }
            return false;
        }
        // Sent to a place given as such, or at the wheel: a car, tank or
        // boat is driven there as along a path of one point
        // ([`crate::paths`]), and one on foot runs.
        Command::Goal {
            guid,
            goal,
            location,
            target,
            haste,
            ..
        } if goal == "MoveTo" && *guid != PLAYER && !game.scene.flights.flying(*guid) && {
            let drives = mission.world().borrow().driven_by(*guid);
            let copter = drives.is_some_and(|v| script_helicopter(game, mission, v));
            !copter && (drives.is_some() || (target.is_none() && location.is_some()))
        } =>
        {
            let (drives, at) = {
                let w = mission.world().borrow();
                let of = |g: &u32| w.objects.get(g).map(|o| *o.position);
                let at = location.or_else(|| target.as_ref().and_then(of));
                (w.driven_by(*guid), at.map(Vec3::from))
            };
            let Some(at) = at else {
                fleet.refuse(*guid, "its place is not in the world");
                return false;
            };
            match drives {
                Some(v) => {
                    eprintln!("mission: {guid:#x} drives {v:#x} to {at:.1}");
                    let mode = m2_game::path_order::PathMode::Oneway;
                    game.paths
                        .start(v, *guid, vec![at], vec![at], mode, *haste, 0.0);
                }
                None if mission.world().borrow().vehicle_of(*guid).is_none() => {
                    eprintln!("mission: {guid:#x} runs to {at:.1}");
                    game.scene.people.walk(*guid, vec![at]);
                }
                None => fleet.refuse(*guid, "they ride and don't drive"),
            }
            return false;
        }
        // A person on foot sent to a place (PmcCon001's beaten soldiers
        // running for `loc_EntourageFleePoint`, an outpost's rushers for its
        // flag, the scripts' own soldiers too): they run there.
        Command::Goal {
            guid,
            goal,
            target: Some(to),
            ..
        } if goal == "MoveTo"
            && game.scene.world.as_ref().is_some_and(|w| {
                is_spawn(w, *guid)
                    || scripted_person(mission, &w.index.template_db, *guid).is_some()
            }) =>
        {
            let at = mission
                .world()
                .borrow()
                .objects
                .get(to)
                .map(|o| Vec3::from(o.position));
            if let Some(at) = at {
                eprintln!("mission: {guid:#x} runs to {to:#x} at {at:.1}");
                game.scene.people.walk(*guid, vec![at]);
            } else {
                fleet.refuse(*guid, "its place is not in the world");
            }
            return false;
        }
        // A driver sent along a path (PmcCon001's villa tank, through the
        // garage wall the scripts have just killed): its vehicle drives it
        // ([`crate::paths`]). A person on foot runs it ([`People::walk`]:
        // the villa's wave soldiers).
        //
        // [`People::walk`]: crate::npc::People::walk
        Command::Goal {
            guid,
            goal,
            target: Some(path),
            haste,
            path: order,
            ..
        } if goal == "PathMove" => {
            let vehicle = mission.world().borrow().vehicle_of(*guid);
            // Where on the path it starts, which way it goes and what it
            // does at the end are the goal's own (from the 360 code,
            // `m2_game::path_order`): unless told otherwise, from the
            // point of the path nearest it.
            let order = order.unwrap_or_default();
            let points = mission.path(*path).to_vec();
            let from = {
                let w = mission.world().borrow();
                vehicle
                    .and_then(|v| w.objects.get(&v))
                    .or_else(|| w.objects.get(guid))
                    .map(|o| *o.position)
            };
            let to_vec = |ps: Vec<[f32; 3]>| ps.into_iter().map(Vec3::from).collect::<Vec<_>>();
            let lap = to_vec(order.lap(&points));
            let route = match from {
                Some(from) => to_vec(order.route(&points, from)),
                None => lap.clone(),
            };
            match vehicle {
                // A helicopter's pilot flies it ([`m2_engine::heli_path`]).
                Some(v) if flies_paths(game, mission, v) => {
                    let (driver, label) = {
                        let w = mission.world().borrow();
                        let label = w.objects.get(&v).map(|o| o.name.clone());
                        (w.driver_of(v), label.unwrap_or_default())
                    };
                    let flying = game.scene.flights.flying(*guid);
                    let at_end = heli_at_end(order.mode);
                    let flight = HeliPath::new(&route, &lap, at_end, *haste, order.timeout);
                    match flight {
                        // Not ported: one a delivery's flight has.
                        _ if flying => fleet.refuse(*guid, "its helicopter is on a delivery"),
                        _ if driver != Some(*guid) => {
                            fleet.refuse(*guid, "they ride and don't fly it");
                        }
                        None => fleet.refuse(*guid, "its path has no points"),
                        Some(flight) => {
                            eprintln!(
                                "mission: {guid:#x} flies {v:#x} along path {path:#x} ({} \
                                 points, haste {haste:?}): {:.1?} to {:.1?}",
                                route.len(),
                                route[0],
                                route[route.len() - 1],
                            );
                            game.gunships.send_along(v, *guid, &label, flight);
                        }
                    }
                }
                Some(v) if !route.is_empty() => {
                    eprintln!(
                        "mission: {guid:#x} drives {v:#x} along path {path:#x} ({} points, haste \
                         {haste:?}): {:.1?} to {:.1?}",
                        route.len(),
                        route[0],
                        route[route.len() - 1]
                    );
                    game.paths
                        .start(v, *guid, route, lap, order.mode, *haste, order.timeout);
                }
                // A person on foot (the villa's wave soldiers, coming in
                // through the garage and over the walls): they run it.
                None if !route.is_empty()
                    && game
                        .scene
                        .world
                        .as_ref()
                        .is_some_and(|w| is_spawn(w, *guid)) =>
                {
                    eprintln!(
                        "mission: {guid:#x} runs along path {path:#x} ({} points) to {:.1?}",
                        route.len(),
                        route[route.len() - 1]
                    );
                    game.scene.people.walk(*guid, route);
                }
                _ => {
                    eprintln!(
                        "mission: PathMove for {guid:#x} along {path:#x} not driven (vehicle \
                         {vehicle:x?}, {} points)",
                        route.len()
                    );
                    fleet.refuse(*guid, "nobody here to go along it");
                }
            }
            return false;
        }
        // A goal nothing here carries out: it fails, or those queued
        // behind it would wait for good (`m2_game::goal_queue`). An `Idle`
        // is meant to last, and the flights have theirs ([`fly`]).
        Command::Goal { guid, goal, .. }
            if *guid != PLAYER
                && !["Idle", "Deliver", "Pickup", m2_game::mission::LAND].contains(&&**goal)
                && !game.scene.flights.flying(*guid) =>
        {
            fleet.refuse(*guid, &format!("no {goal} for them here"));
            return false;
        }
        // A node's damage (`ObjectState.SendDamage`, or its object's death
        // destroying it): its message goes to its part's state machine, as
        // a vehicle's parts take theirs (`m2_engine::node_health`). A
        // prop's part (a building's slice) a destroying message reaches
        // has gone to the state its machine sends it to
        // (`part_state_changes`), which shows and hides its nodes a step
        // on (`Props::apply_states`, as the 360's 0x8222D2F0); one whose
        // parts take no messages breaks alone (`Props::wreck_part`;
        // inferred: its state's own wreck shown as a vehicle's crash
        // shows it). The object's share
        // is already off its health (`m2_game::node_damage`); its death
        // follows as `Kill`.
        Command::NodeDamage {
            guid,
            node,
            damage,
            health,
            message,
            pass_through,
            object_health,
        } => {
            let mut to = "no part";
            if let (Some(i), Some(msg)) = (index(&game.scene.vehicles, guid), message) {
                let v = &mut game.scene.vehicles[i];
                if let (Some(parts), Some(dm)) = (v.parts.as_mut(), v.spec.damage.as_deref())
                    && let Some(k) = dm.part_named(*node)
                {
                    parts.send(dm, k, *msg);
                    to = "vehicle part";
                }
            } else if message.is_some() && game.scene.props.parts_by_state(*guid) {
                to = "prop part (its state shows a step on)";
            } else if let Some(msg) = message
                && (*msg == m2_assets::model::DESTROY_MSG
                    || *msg == m2_engine::node_health::DESTROY_OTHER_MSG)
                && let Some(k) = game
                    .scene
                    .props
                    .model_parts(*guid)
                    .and_then(|p| p.part_named(*node))
                && let Some(world) = game.scene.world.as_mut()
            {
                let hides = game
                    .scene
                    .props
                    .model_parts(*guid)
                    .map(|p| p.hidden_by(k))
                    .unwrap_or_default();
                let broke = game
                    .scene
                    .props
                    .wreck_part(&mut world.physics, *guid, k, |_| (Vec3::ZERO, Vec3::ZERO));
                // Its pieces, and what hangs under them, no longer keep
                // the object alive (0x82289020's shown-piece test).
                if broke {
                    mission
                        .world()
                        .borrow_mut()
                        .hidden_nodes
                        .entry(*guid)
                        .or_default()
                        .extend(hides);
                }
                to = if broke {
                    "prop part"
                } else {
                    "prop part (down)"
                };
            }
            eprintln!(
                "nodedamage: {guid:#x} node {node:#x} took {damage:.1}, health {health:?}, \
                 message {message:x?} to {to}, object's share {pass_through:.1}, object health \
                 {object_health:.1}"
            );
            return false;
        }
        Command::Kill(guid) => {
            if let Some(i) = index(&game.scene.vehicles, guid) {
                game.scene.vehicles[i].wrecked = true;
            }
            // A prop the scripts kill (PmcCon001's garage entrance, the
            // villa hall's wall the tank comes through) breaks: its wreck,
            // else it goes.
            let scene = &mut game.scene;
            if let Some(world) = &mut scene.world
                && scene.props.get(*guid).is_some()
            {
                let centre = scene.props.centre(*guid);
                let push = centre.map(m2_engine::durability::BlastPush::none);
                let broke = scene.props.wreck(&mut world.physics, *guid, push);
                eprintln!(
                    "mission: the scripts killed prop {guid:#x}: {}",
                    if broke { "broken" } else { "already broken" }
                );
            }
            // Wrecked while she waited to get in: the wait ends, as above.
            if fleet.reenter == Some(*guid) {
                fleet.boarding = 1;
            }
            // A rider killed aboard (out of play; their vehicle died,
            // [`Mission::kill`]) is pulled out at their seat's exit first,
            // as the 360's rider death handler does (0x822A1280, place 1):
            // their body lies there.
            let out = *guid != PLAYER
                && fleet.passengers.contains_key(guid)
                && {
                    off_crew(game, fleet, *guid);
                    let place = (
                        &game.scene.flights,
                        &game.scene.vehicles[..],
                        game.scene.world.as_ref(),
                    );
                    set_out_at_exit(place, &mut game.scene.people, mission, fleet, *guid)
                }
                && game.scene.people.killed_at_exit(*guid);
            fleet.passengers.remove(guid);
            let scene = &mut game.scene;
            if !out
                && let Some(world) = &mut scene.world
                && (is_spawn(world, *guid)
                    || scripted_person(mission, &world.index.template_db, *guid).is_some())
            {
                scene.people.script_kill(&mut world.physics, *guid, false);
            }
            return false;
        }
        // A gate or door opened (PmcCon001's villa gates): its leaves
        // swing or slide open, as the 360's joints do
        // ([`m2_engine::gate`]). One whose model has neither (the villa's front arch,
        // `_pmcoutpost_gate_open`) has no joint for the 360's OpenGate
        // (0x82332DD8) to drive: it stands as it is.
        // A material animation the scripts play on an object (a burnt
        // tree's leaves: `Object.PlayMaterialAnimation`, 0x82332B70): its
        // values go in place of the prop's materials' own as it plays
        // ([`m2_engine::material_anim`]).
        Command::MaterialAnimation { guid, name, looped } => {
            let scene = &mut game.scene;
            let hash = m2_assets::name_hash(name);
            let anim = scene
                .source
                .as_mut()
                .and_then(|s| s.asset(hash, m2_assets::animation::ANIMATION_TYPE).ok())
                .and_then(|data| m2_assets::MaterialAnimation::parse(&data).ok());
            match anim {
                Some(anim) => {
                    eprintln!(
                        "mission: {guid:#x} plays material animation {name} ({} materials, {} frames{})",
                        anim.materials.len(),
                        anim.frames,
                        if *looped { ", looped" } else { "" }
                    );
                    scene.props.play_material_animation(*guid, anim, *looped);
                }
                None => eprintln!("mission: material animation {name} for {guid:#x}: not found"),
            }
            return false;
        }
        Command::CarelessDelivery(guid) => {
            game.scene.flights.careless(*guid);
            return false;
        }
        Command::OpenGate(guid) => {
            let name = mission
                .world()
                .borrow()
                .objects
                .get(guid)
                .map_or_else(|| "?".to_owned(), |o| o.name.clone());
            let scene = &mut game.scene;
            let Some(world) = &mut scene.world else {
                return false;
            };
            let said = match scene.props.open_gate(&mut world.physics, *guid, true) {
                Some(true) => "its leaves open",
                Some(false) => "no joint in its model: it stands as it is",
                None => "no model of it up to open",
            };
            eprintln!("mission: Object.OpenGate {name} ({guid:#x}): {said}");
            return false;
        }
        // An infraction the scripts add against her (`Ai.AddInfraction`:
        // AllCon003 turns China on her, a munitions pickup of another's
        // crate by 5): those of the faction (every one, for 0) who sense
        // her now turn on her.
        Command::Infraction {
            who,
            faction,
            amount,
        } if *who == PLAYER => {
            let army = if *faction == 0 {
                None
            } else {
                let w = mission.world().borrow();
                match w
                    .template_name(*faction)
                    .and_then(crate::npc::faction_by_label)
                {
                    Some(f) => Some(f),
                    None => {
                        eprintln!("mission: an infraction for {faction:#x}, not an army here");
                        return false;
                    }
                }
            };
            game.scene.people.add_infraction(army, *amount);
            return false;
        }
        // The scripts' pursuit: that army's soldiers fight her for a while,
        // or until it is cleared.
        Command::Pursuit { faction, seconds } => match crate::npc::faction_by_label(faction) {
            Some(f) => game.scene.people.scripted_pursuit(f, *seconds),
            None => eprintln!("mission: a pursuit by {faction}, not an army here"),
        },
        Command::PursuitClear => game.scene.people.clear_scripted_pursuit(),
        // A keyed action: the player's verify photo plays her hero's
        // `VerifyCamera` clip (the on-foot tables' handle fe0ead5a: rifle
        // 5ae2cef2 Jennifer's, 005381c4 Mattias's, b448382e Chris's, from
        // samples) and ends with it; anyone else's ends at once (no clip
        // is looked up for theirs yet).
        Command::DoAction { guid, action } if *guid == PLAYER => {
            let mut seconds = ACTION_SECONDS;
            if action.eq_ignore_ascii_case("VerifyCamera")
                && let Some(p) = game.scene.player.as_mut()
                && let Some((_, rig)) = p.model.as_mut()
                && let Some(i) = VERIFY_CLIPS.iter().find_map(|&h| {
                    rig.clips
                        .iter()
                        .position(|c| c.hash == h && !rig.foreign.contains(&h))
                })
            {
                seconds = f32::INFINITY;
                rig.animator.play_once(i);
                rig.completed = false;
                game.action_clip = Some(i);
            }
            eprintln!("mission: she plays {action} ({seconds:.1} s)");
            game.actions.push((*guid, action.clone(), seconds));
        }
        Command::DoAction { guid, action } => {
            eprintln!("mission: {guid:#x} plays {action}");
            game.actions.push((*guid, action.clone(), 0.0));
        }
        Command::Drop(guid) => {
            for n in &mut game.scene.people.npcs {
                if n.carry(false) {
                    eprintln!("mission: {guid:#x} puts down {:?}", n.spawn);
                    // `Carrying` `Drop`: a driven action.
                    if let Some(p) = game.scene.player.as_mut() {
                        let clip = p.moves.carry_drop;
                        p.start_driven(clip, false);
                    }
                }
            }
        }
        // Shut: a gate the scripts opened swings back, its collision back
        // up once shut. Like the 360's CloseGate (0x82332F18), which only
        // sets its joints' targets, it does nothing to a gate never opened
        // (PmcCon001 shuts the middle gate before opening it, and the HQ
        // door it never opened) or to one with no hinge.
        Command::CloseGate(guid) => {
            let scene = &mut game.scene;
            if let Some(world) = &mut scene.world
                && scene.props.open_gate(&mut world.physics, *guid, false) == Some(true)
            {
                eprintln!("mission: Object.CloseGate {guid:#x}: its leaves shut");
            }
            return false;
        }
        Command::Weapons { guid, on } if *guid == PLAYER => {
            if let Some(p) = game.scene.player.as_mut()
                && p.holstered == *on
            {
                p.holstered = !on;
                if !*on {
                    game.combat.put_weapons_away();
                    // Her hands are empty at once: no grab or throw plays on.
                    p.grabbing = None;
                    p.throwing = None;
                }
                eprintln!(
                    "mission: her weapons {}",
                    if *on { "back in her hands" } else { "put away" }
                );
            }
            return false;
        }
        Command::Usable { guid, on } => {
            let changed = if *on {
                game.unusable.remove(guid)
            } else {
                game.unusable.insert(*guid)
            };
            if changed {
                eprintln!(
                    "mission: vehicle {guid:#x} {} to her",
                    if *on { "usable again" } else { "kept from" }
                );
            }
            return false;
        }
        Command::Atmosphere { region, setting } => {
            game.atmosphere_setting(*region, setting);
            return false;
        }
        Command::AtmosphereImmediate(on) => {
            game.sky.immediate = *on;
            return false;
        }
        // A mission script's `Graphics.Atmosphere` block (the hijack's
        // bloom contrast): laid over the region's light.
        Command::ScriptLight(light) => {
            match game.script_light(light) {
                Some(unused) => eprintln!(
                    "atmosphere: the scripts set the light ({} values, in over {} s, restored over {:?} s; not drawn: {unused:?})",
                    light.edits.len(),
                    light.interpolate,
                    light.restore
                ),
                None => eprintln!(
                    "atmosphere: the scripts' light is kept off: a change of higher priority is running"
                ),
            }
            return false;
        }
        // Up until the scripts take it down ([`Game::arrival`]).
        Command::LoadingScreen(on) => {
            match (on, game.arrival) {
                (true, None) => eprintln!("arrival: the scripts put the loading screen up"),
                (false, Some(t)) => {
                    let at = game
                        .scene
                        .player
                        .as_ref()
                        .map_or(Vec3::ZERO, |p| p.character.position);
                    eprintln!(
                        "arrival: the scripts took the loading screen down at [{:.0}, {:.0}] after {t:.1} s ({})",
                        at.x,
                        at.z,
                        if game.place_loading() {
                            "still loading"
                        } else {
                            "nothing loading"
                        }
                    );
                }
                _ => {}
            }
            game.arrival = on.then_some(0.0);
            return false;
        }
        // A state layer in or out: its models and people with it.
        Command::Layer { op, name } => {
            let entities: Vec<u32> = mission
                .layer(name)
                .into_iter()
                .flatten()
                .map(|e| e.guid)
                .collect();
            // Its vehicles go with it, wrecks too: the layer loaded again
            // brings them fresh ([`drop_layer_vehicles`]).
            if *op != LayerOp::Load {
                let gone = drop_layer_vehicles(game, fleet, &entities);
                if gone > 0 {
                    eprintln!("layer {name}: {gone} of its vehicles taken away with it");
                }
                // So do its people, the dead too ([`People::layer_gone`]).
                if let Some(world) = game.scene.world.as_mut() {
                    let set: HashSet<u32> = entities.iter().copied().collect();
                    let gone = game.scene.people.layer_gone(&mut world.physics, &set);
                    if gone > 0 {
                        eprintln!("layer {name}: {gone} of its people taken away with it");
                    }
                }
            }
            let scene = &mut game.scene;
            if let Some(set) = &mut scene.people.state_layers {
                if *op == LayerOp::Unload {
                    set.remove(&name_hash(name));
                } else {
                    set.insert(name_hash(name));
                }
            }
            if let Some(world) = &mut scene.world
                && *op != LayerOp::Load
            {
                let before = scene
                    .player
                    .as_ref()
                    .and_then(|p| p.floor_under(&world.physics));
                scene
                    .props
                    .hide(&mut world.physics, entities.iter().copied());
                // The floor she stood on, or was put down on, went with it
                // (playtest 7: the villa garage's, as PmcCon001 ended and
                // put her out of the tank; she fell to y -55.7 and stayed):
                // she waits there for what the next layers put in its
                // place, and lands on it ([`Player::layer_went`]).
                if let Some(p) = scene.player.as_mut()
                    && p.driving.is_none()
                {
                    let after = p.floor_under(&world.physics);
                    if p.layer_went(before, after) {
                        eprintln!(
                            "layer {name}: the floor under her at {:.1?} went with it: she \
                             waits for what comes in its place",
                            p.character.position.to_array()
                        );
                    } else if let Some(b) = before
                        && p.character.position.y - b > 0.3
                    {
                        eprintln!(
                            "layer {name}: she is {:.2} m over her floor, which stays: she \
                             comes down on it",
                            p.character.position.y - b
                        );
                    }
                }
            }
            if *op != LayerOp::Unload {
                // Its vehicles are looked for at the next step.
                fleet.look = 0;
                scene.props.note_layer(entities.iter().copied(), name);
                let shown = scene.show_props(entities);
                if shown > 0 {
                    eprintln!("layer {name}: {shown} models put up");
                }
            }
            return false;
        }
        _ => {}
    }
    let to = match c {
        Command::Move { guid, position } if *guid == PLAYER => Some(*position),
        // Seated in a vehicle the island doesn't show (the start's boat):
        // stand where it is.
        Command::EnterVehicle { guid, vehicle, .. } if *guid == PLAYER => mission
            .world()
            .borrow()
            .objects
            .get(vehicle)
            .map(|o| *o.position),
        _ => None,
    };
    let Some(to) = to else { return false };
    if game.scene.player.is_some() {
        game.teleported();
    }
    if let Some(p) = game.scene.player.as_mut() {
        // At the height they give: onto the floor or ground there, not a
        // roof over it.
        p.drop_at(Vec3::from(to));
        p.driving = None;
        p.chase_target = None;
    }
    matches!(c, Command::EnterVehicle { .. })
}

/// The model a vehicle template of the scripts' drives as: the template
/// database's, when it has the template and it drives on the ground or
/// floats (helicopters don't fly yet); else the catalogue models whose
/// name fits the template's words ([`vehicle_models`]).
pub(crate) fn template_models(
    name: &str,
    templates: &Templates,
    catalogue: &[CatalogueEntry],
) -> Vec<CatalogueEntry> {
    match templates.get(name) {
        Some(&TemplateInfo {
            model: Some(model),
            vehicle:
                Some(
                    kind @ (VehicleKind::Car
                    | VehicleKind::Tank
                    | VehicleKind::Boat
                    | VehicleKind::Helicopter),
                ),
            ..
        }) => vec![CatalogueEntry {
            model,
            kind: match kind {
                VehicleKind::Tank => "tank",
                VehicleKind::Boat => m2_engine::vehicle::BOAT,
                VehicleKind::Helicopter => m2_engine::vehicle::HELICOPTER,
                _ => "car",
            }
            .to_owned(),
            label: member_stem(name).to_owned(),
        }],
        Some(&TemplateInfo {
            vehicle: Some(VehicleKind::Boat | VehicleKind::Helicopter),
            ..
        }) => Vec::new(),
        // A template the database knows with no vehicle physics is no
        // vehicle, whatever its name's words: `68Valiant_Ruin`, a burnt
        // car its own model draws, isn't a Valiant to drive (round 8:
        // the two ruins by VzaCon001's huts stood twice, intact too).
        Some(&TemplateInfo { vehicle: None, .. }) => Vec::new(),
        // A prop the layers place by its model's name (a leading `_`)
        // or a ruin's or wreck's name: drawn as itself, no vehicle
        // (playtest 4: `_global_veh_ruin_68valiant`, by the porch hut,
        // stood a second, drivable Valiant).
        _ if placed_prop_or_ruin(name) => Vec::new(),
        _ => vehicle_models(name, catalogue),
    }
}

/// Whether an object's `name` is a prop placed by its model's name or a
/// ruin's or wreck's (the words `m2_assets::vehicle` keeps out of its
/// shared models).
fn placed_prop_or_ruin(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with('_') || n.contains("ruin") || n.contains("wreck")
}

/// What the scripts' object `name` (a supply crate) leaves once destroyed:
/// the pickups its template's `SpawnOnDeath`s name, in data order (the
/// first contract's: a grenade launcher, then rockets). One with the
/// model of a weapon of hers is that weapon, loaded; any other gives what
/// [`refill`] reads off its records when she comes to it. A weapon's
/// `rounds` count clips: the grenade launcher's 3 are the HUD's "6 2" in
/// the footage, 6 loaded and 2 clips more. What isn't a pickup it doesn't
/// leave for her.
pub(crate) fn leaves(templates: &Templates, name: &str) -> Vec<Leaves> {
    let Some(left) = templates
        .id(name)
        .and_then(|id| templates.leavings.spawns.get(&id))
    else {
        return Vec::new();
    };
    left.iter()
        .filter_map(|&left| pickup(templates, left))
        .collect()
}

/// What pickup template `id` is, as [`leaves`] reads it: a weapon taken
/// up, else ammunition and health (`Health Pickup`: 50, points of her
/// 100; `Ammo Pickup (Small)`: 3, beside its rounds).
pub(crate) fn pickup(templates: &Templates, id: u32) -> Option<Leaves> {
    let info = templates.leavings.pickups.get(&id)?;
    pickup_of(templates, id, info).map(|l| Leaves {
        icon: marker_icon(templates, id, info),
        icon_flat: info.marker_flat(),
        ..l
    })
}

/// The icon pickup template `id`'s marker shows: its `WeaponUI` texture
/// if it has one (a gun lying there shows its HUD picture,
/// `weapons_assault_rifle`), else its `Pickup` record's `TextureModel`.
/// From the 360 code: the marker queue (82378890) looks the pickup up in
/// the `WeaponUI` table (83652844, named at 823AD978) first; weapons'
/// own `Pickup` records name no texture (PC data: the `Assault Rifle`).
pub(crate) fn marker_icon(
    templates: &Templates,
    id: u32,
    info: &m2_engine::pickup::PickupInfo,
) -> Option<u32> {
    templates
        .arms
        .weapons
        .get(&id)
        .and_then(|w| w.ui.as_ref())
        .map(|ui| ui.icon)
        .or(info.icon)
}

fn pickup_of(
    templates: &Templates,
    id: u32,
    info: &m2_engine::pickup::PickupInfo,
) -> Option<Leaves> {
    let model = templates.by_id(id).and_then(|(_, t)| t.model);
    // Money: cash or fuel, as much as its rounds field says.
    if matches!(info.kind, m2_engine::pickup::CASH | m2_engine::pickup::FUEL) {
        let cash = info.kind == m2_engine::pickup::CASH;
        return Some(Leaves {
            template: id,
            model,
            reach: info.radius,
            cash: if cash { info.rounds } else { 0 },
            fuel: if cash { 0 } else { info.rounds },
            ..Leaves::default()
        });
    }
    // The pickup itself, when it is a gun with that model (the restored
    // crates' `Cheat RPG`, which shares its model with the `Fuel-Air
    // RPG`); else a gun of the templates' with its model (of several,
    // the lowest).
    let own = templates
        .arms
        .weapons
        .get(&id)
        .filter(|w| w.class.is_some() && model.is_some() && w.model == model);
    let gun = own.or_else(|| {
        model.and_then(|m| {
            templates
                .arms
                .weapons
                .values()
                .filter(|w| w.class.is_some() && w.model == Some(m))
                .min_by_key(|w| w.template)
        })
    });
    if let Some(spec) = gun {
        let slot = combat::Rifle::from_spec(spec).slot();
        // Its clips: its first record's amount (the crate launcher's 3);
        // else, where that is none (the soldiers' `Assault Rifle`, whose
        // equipment record gives no amount), what its ammunition records
        // give that the gun takes (its 8 `Assault Rifle Bullet`); else one.
        let fires = Some(spec.ammo.template);
        let ammo: u32 = info
            .walked
            .iter()
            .filter(|&&(a, _)| takes(templates, Some(spec.template), fires, a))
            .map(|&(_, n)| n)
            .sum();
        let clips = match info.rounds {
            0 if ammo > 0 => ammo,
            0 => 1,
            n => n,
        };
        return Some(Leaves {
            template: id,
            model,
            reach: info.radius,
            weapon: Some(slot),
            gun: Some(spec.template),
            gives: Some((slot, clips * spec.clip.max(1))),
            ..Leaves::default()
        });
    }
    let weapon = Weapon::ALL
        .into_iter()
        .find(|w| model == Some(name_hash(w.model_name())));
    Some(Leaves {
        template: id,
        model,
        reach: info.radius,
        weapon,
        gun: None,
        // Its own rounds, whatever its record names: the launcher's names
        // "Grenade Launcher Projectile", not the "GL Projectile" it fires
        // (round 94: taken up empty).
        gives: weapon.map(|w| (w, info.rounds.max(1) * w.clip())),
        // Every health record's, not only a health pickup's: the small
        // ammunition box heals 3 as well.
        health: info.heals as f32,
        ..Leaves::default()
    })
}

/// How she takes a pickup lying within reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    /// As she walks over it, unworded.
    Walk,
    /// A gun, with the use key, worded "Take Ammo": its ammunition only.
    TakeAmmo,
    /// With the use key, worded "Equip <its name>": the weapon taken up
    /// in place of one of hers.
    Equip,
}

/// How she takes pickup `what`: a gun lying there with the use key, worded
/// "Equip <its name>", or "Take Ammo" where she carries one that fires its
/// ammunition; anything else as she walks over it, unworded.
///
/// From the 360 code: walking over (`Pickup_WalkOver` 0x8228F5E8) takes no
/// pickup with an equipment record (`Type` 2); any other goes that way,
/// under the conditions of `usable_pickup` (`game.rs`). The use picker
/// (0x82432F68, 0x8228F450) offers those with an equipment record alone.
/// Brendan chose this on 2026-12-29 in place of the PC footage's use key for
/// ammunition boxes (his choice of 2026-10-27).
///
/// Not the 360 code's: a thrown weapon lying there as itself (a soldier's
/// `Grenade (AI)`: 6 grenades and an equipment record; 360 data) is walked
/// over too, by the same decision (a prompt only for guns). The 360 code
/// would ask for the key.
pub(crate) fn offer(templates: &Templates, combat: &combat::Combat, what: &Leaves) -> Offer {
    let info = templates.leavings.pickups.get(&what.template);
    // One of no known template is a gun she left.
    let equipment = info.is_none_or(|p| p.kind == m2_engine::pickup::EQUIPMENT);
    if what.weapon.is_some() && equipment {
        let is = |t: Option<u32>| t.is_some() && (t == what.gun || t == Some(what.template));
        // From the 360 code (0x8228FC30): a weapon lying there is offered
        // only while no weapon she carries uses any of its ammunition
        // records; else it gives her that ammunition. Its own record
        // is none: every weapon's names the one `Equipment` (8000436c, PC
        // data), so all of them looked carried (#1534).
        let records: Vec<u32> = info
            .map(|p| p.walked.iter().map(|g| g.0).collect())
            .unwrap_or_default();
        let uses = |r: &combat::Rifle| {
            let fires = r.ammo.map(|a| a.template);
            records
                .iter()
                .any(|&a| takes(templates, r.template, fires, a))
        };
        let carries = is(combat.rifle.template)
            || (combat.second.is_some() && is(combat.launcher.template))
            || uses(&combat.rifle)
            || (combat.second.is_some() && uses(&combat.launcher));
        return if carries {
            Offer::TakeAmmo
        } else {
            Offer::Equip
        };
    }
    Offer::Walk
}

/// Whether a `Pickup` record's ammunition `ammo` is for weapon template
/// `weapon`, which fires `fires` (its `AmmoTemplate`), by the links the
/// templates give: it is that ammunition, or the weapon itself (or one of
/// the same name); it is what the weapon's own `Pickup`s give, lying as a
/// pickup (the grenade launcher's `Grenade Launcher Projectile`, not the
/// `GL Projectile` it fires); or a gun of the weapon's model fires it.
pub(crate) fn takes(
    templates: &Templates,
    weapon: Option<u32>,
    fires: Option<u32>,
    ammo: u32,
) -> bool {
    let name = |id: u32| templates.names.get(&id);
    let same = |a: u32| {
        a == ammo
            || name(a)
                .zip(name(ammo))
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    if fires.is_some_and(same) {
        return true;
    }
    let Some(weapon) = weapon else {
        return false;
    };
    if same(weapon) {
        return true;
    }
    let own = templates
        .leavings
        .pickups
        .get(&weapon)
        .is_some_and(|p| p.gives.iter().any(|&(a, _)| same(a)));
    let model = templates.by_id(weapon).and_then(|(_, t)| t.model);
    own || model.is_some_and(|m| {
        templates
            .leavings
            .ammo
            .iter()
            .any(|(&w, &a)| same(a) && templates.by_id(w).is_some_and(|(_, t)| t.model == Some(m)))
    })
}

/// What pickup `what` gives her now, as ammunition: every `Pickup`
/// record of its template, each to the weapon of hers that [`takes`] it.
/// A weapon lying there is taken up; as she walks over it, it gives only
/// what its ammunition records (`Type` 1) give a weapon of hers (a dead
/// soldier's `Assault Rifle`: its 8 `Assault Rifle Bullet` to a rifle
/// that fires them), none for most.
pub(crate) fn refill(
    templates: &Templates,
    combat: &combat::Combat,
    what: &Leaves,
) -> combat::Refill {
    let records = given(templates, what);
    combat.refill(records, |weapon, fires, ammo| {
        takes(templates, weapon, fires, ammo)
    })
}

/// The `Pickup` records of `what`'s template that count walking over it:
/// every one, or a weapon lying there's ammunition records alone.
fn given<'a>(templates: &'a Templates, what: &Leaves) -> &'a [(u32, u32)] {
    templates
        .leavings
        .pickups
        .get(&what.template)
        .map_or(&[][..], |p| {
            if what.weapon.is_some() {
                p.walked.as_slice()
            } else {
                p.gives.as_slice()
            }
        })
}

/// Why pickup `what` gives her nothing now, for the log: the records
/// [`refill`] reads, each to the weapon of hers that [`takes`] it and that
/// weapon's room, or to none ([`combat::Combat::refusal`]).
pub(crate) fn refusal(templates: &Templates, combat: &combat::Combat, what: &Leaves) -> String {
    let records = given(templates, what);
    combat.refusal(
        records,
        what.health,
        |weapon, fires, ammo| takes(templates, weapon, fires, ammo),
        |id| {
            templates
                .names
                .get(&id)
                .cloned()
                .unwrap_or_else(|| format!("{id:#x}"))
        },
    )
}

/// Pickup template `id`'s `Pickup` records, for the log: each
/// ammunition's name and amount.
pub(crate) fn records(templates: &Templates, id: u32) -> String {
    let records = templates
        .leavings
        .pickups
        .get(&id)
        .map_or(&[][..], |p| p.gives.as_slice());
    let named: Vec<String> = records
        .iter()
        .map(|&(ammo, n)| match templates.names.get(&ammo) {
            Some(name) => format!("{name} {n}"),
            None => format!("{ammo:#x} {n}"),
        })
        .collect();
    format!("[{}]", named.join(", "))
}

/// A helicopter of the scripts' with someone other than her aboard (the
/// pilot a `(Driver)` spawn comes with): it is in the air, flown by them,
/// and only shown while it flies a delivery ([`fly`]). Parked as a vehicle
/// of hers it stood on the ground where it was made, rotors turning, with
/// nothing to bump into (playtest 3, BUGLIST #3, alpha recording 7:42).
/// One she is in herself is still hers (inferred).
fn ai_flown(w: &m2_game::api::ScriptWorld, guid: u32, models: &[CatalogueEntry]) -> bool {
    models
        .iter()
        .any(|m| m.kind == m2_engine::vehicle::HELICOPTER)
        && w.objects
            .iter()
            .any(|(&g, o)| o.vehicle == Some(guid) && Some(g) != w.player)
}

/// The models one of the scripts' objects drives as
/// ([`template_models`]): by its name, else (a state layer's renamed
/// entity, the first contract's `VzaCon001_StartingBoat`) by the template
/// it is an instance of.
/// Whether the template an object or entity named `name` is an instance
/// of stands destroyed ([`Templates::ruined`]: its `Health` is 0): a
/// vehicle's ruin (`M151_Ruin`, `AMX30_RUIN`) has its intact twin's
/// model and physics, to stand wrecked.
pub(crate) fn is_ruin(templates: &Templates, name: &str) -> bool {
    templates
        .ids(name)
        .iter()
        .any(|id| templates.ruined.contains(id))
}

///
/// A layer entity placed as a template the database knows is that
/// template, whatever its name's words: MecCon001's `meccon_monster` is a
/// `location` (from samples: `vz_state_meccon001`'s entity 0xf0030, the
/// spot its script spawns the `Monster Truck` at, `MrxUtil.SpawnObject(
/// "Monster Truck", "meccon_monster")`), no truck of its own (the sweep's
/// MecCon001 stood a second truck there and she boarded the wrong one).
fn object_models(
    guid: u32,
    name: &str,
    placed_as: Option<&str>,
    world: Option<&m2_engine::World>,
    catalogue: &[CatalogueEntry],
) -> Vec<CatalogueEntry> {
    let none = Templates::default();
    let templates = world.map_or(&none, |w| &w.index.template_db);
    if placed_as.is_some_and(|t| templates.get(t).is_some_and(|i| i.vehicle.is_none())) {
        return Vec::new();
    }
    let models = template_models(name, templates, catalogue);
    match world.and_then(|w| w.index.state_vehicles.get(&guid)) {
        Some(t) if models.is_empty() => template_models(&t.name, templates, catalogue),
        _ => models,
    }
}

/// Catalogue models that could be a vehicle template of the scripts', best
/// first: those whose model name (the texture name's last part,
/// `m151` of `vz_veh_truck_m151`) is a word of the template's name (or
/// starts like it, `alouette` of `Alouette3`), its faction's first. Only
/// ground vehicles to drive. `name` is an object's (`"M151 Softtop (VZ)
/// 0x0012abcd"`) or a template's.
pub(crate) fn vehicle_models(name: &str, catalogue: &[CatalogueEntry]) -> Vec<CatalogueEntry> {
    let template = name
        .rfind(" 0x")
        .map_or(name, |i| &name[..i])
        .to_ascii_lowercase();
    let faction = [
        ("(vz)", "vz_"),
        ("(gl)", "gr_"),
        ("(gr)", "gr_"),
        ("(ch)", "ch_"),
        ("(al)", "al_"),
        ("(pmc)", "pmc_"),
        ("(civ)", "civ_"),
    ]
    .iter()
    .find(|(tag, _)| template.contains(tag))
    .map_or("vz_", |(_, prefix)| prefix);
    // The name without its (tags).
    let mut plain = String::new();
    let mut depth = 0;
    for c in template.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    let words: Vec<&str> = plain
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| w.len() >= 3)
        .collect();
    let fits = |part: &str| {
        words.iter().any(|w| {
            let stem = w.trim_end_matches(|c: char| c.is_ascii_digit());
            part == *w || (stem.len() >= 4 && stem.len() < w.len() && part.starts_with(stem))
        })
    };
    let mut out: Vec<CatalogueEntry> = catalogue
        .iter()
        .filter(|e| {
            DRIVABLE.contains(&e.kind.as_str())
                || (e.label.starts_with("global_") && !NOT_DRIVABLE.contains(&e.kind.as_str()))
        })
        .filter(|e| e.label.rsplit('_').next().is_some_and(fits))
        .cloned()
        .collect();
    out.sort_by_key(|e| !e.label.starts_with(faction));
    out
}

/// A starter's talk, as the scripts' HQs offer it (`[ContextAction.Talk]`,
/// `WifPmcInterior._EnableStarter`; from the scripts).
pub const TALK_PROMPT: &str = "[ContextAction.Talk]";

/// An HQ portal's way out (`WifPmcInterior`'s `_AddPortal` with `bIsAnExit`,
/// from the scripts).
pub const EXIT_PROMPT: &str = "[ContextAction.Exit]";

/// An HQ portal's way in (`WifPmcInterior`'s `_AddPortal` outside, from
/// the scripts; the story run's offered three by the PMC compound).
pub const ENTER_PROMPT: &str = "[ContextAction.Enter]";

/// A dialog box the scripts have up ([`MissionLink::open_dialog`]).
#[derive(Clone, Debug, PartialEq)]
pub struct OpenDialog {
    pub seq: u64,
    pub method: String,
    pub text: String,
    pub options: Vec<String>,
}

/// Whether a starter's talk can be gone to: one riding a prop only once
/// the game has seated her in play ([`MissionLink::talk_offers`]).
pub fn talk_ready(rides_prop: bool, seated_in_play: bool) -> bool {
    !rides_prop || seated_in_play
}

/// Whether `id` names one of the flow's contracts (`OilCon020`), not a
/// job (`PmcJob001`).
pub fn is_flow_contract(id: &str) -> bool {
    m2_game::script::is_contract_module(id) && id.get(3..6) == Some("Con")
}

/// What a player taking a contract picks in a starter's box: in her menu
/// (`Display`), the first option naming the title of a contract on
/// `offered` (the HQ's reads `[yellow][shop.new] [white]"[OilCon020.Title]"`);
/// in a contract's terms (`Scroll`, naming `[OilCon020.Terms.Summary]`)
/// for one on offer, `[Generic.Accept]` (the first, when the box gives no
/// options). Contracts are found by their localization tokens inside the
/// shown text, whatever colour tags and quotes surround them. Options count from 1, as the scripts'
/// callbacks get them. None: the box isn't one for taking a contract on
/// offer.
pub fn contract_pick(dialog: &OpenDialog, offered: &[String]) -> Option<(i64, String)> {
    let number = |i: usize| i64::try_from(i + 1).ok();
    let names = |text: &str, tail: &str| {
        offered
            .iter()
            .find(|c| text.contains(&format!("[{c}{tail}")))
            .cloned()
    };
    match dialog.method.as_str() {
        "Display" => dialog
            .options
            .iter()
            .enumerate()
            .find_map(|(i, o)| Some((number(i)?, names(o, ".Title]")?))),
        // The terms box names the contract by its terms' token; with no
        // options of its own it is the game's Accept and Decline, Accept
        // first (a cancel picks 2: see [`DIALOG_BOXES`]).
        "Scroll" => {
            let id = names(&dialog.text, ".Terms")?;
            let n = match dialog
                .options
                .iter()
                .position(|o| o.contains("[Generic.Accept]"))
            {
                Some(i) => number(i)?,
                None if dialog.options.is_empty() => 1,
                None => return None,
            };
            Some((n, id))
        }
        _ => None,
    }
}

/// The option that leaves a briefing's menu (counting from 1): with no
/// contract on offer in it to take ([`contract_pick`]), a player picks
/// `[Generic.Exit]` and walks out. AllCon053 (nightly 12-12): the scripts
/// put her in the Allied outpost's briefing, its menu only
/// `[Briefing.Shop]` and `[Generic.Exit]`, and she stood in it 614 s.
pub fn exit_pick(dialog: &OpenDialog) -> Option<i64> {
    if dialog.method != "Display" || !dialog.text.contains("[Briefing.RootMenuDialog]") {
        return None;
    }
    let i = dialog
        .options
        .iter()
        .position(|o| o.contains("[Generic.Exit]"))?;
    i64::try_from(i + 1).ok()
}

/// A prop's hardpoints where it stands: name hash, place, and the way it
/// faces (its z axis as a yaw), if not straight up or down.
type Hardpoints = Vec<(u32, [f32; 3], Option<f32>)>;

/// The props whose hardpoints the scripts are told: every prop they
/// spawned (`Pg.Spawn`: a faction HQ's interior, which `MrxUtil.SpawnActor`
/// makes from the HQ's template when no `HqInterior` exists), those
/// `scripts_have` among the spawns' guids (not the destructibles the game
/// adopts above them), and those people sit on (the PMC's interior, its
/// starter aboard). In guid order.
fn hardpoint_props(
    crewed: impl Iterator<Item = u32>,
    shown: impl Iterator<Item = u32>,
    scripts_have: impl Fn(u32) -> bool,
) -> Vec<u32> {
    let mut out: Vec<u32> = crewed
        .chain(shown.filter(|&g| g >= m2_game::api::FIRST_SPAWNED && scripts_have(g)))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Each prop of [`hardpoint_props`] that is shown, and its model's nodes
/// where it stands (name hash, place); each model's nodes are read once
/// (`nodes`, by model).
fn prop_hardpoints(
    game: &mut Game,
    nodes: &mut HashMap<u32, Vec<(u32, m2_math::glam::Mat4)>>,
    scripts_have: impl Fn(u32) -> bool,
) -> Vec<(u32, Hardpoints)> {
    let scene = &game.scene;
    let props: Vec<(u32, u32, m2_math::glam::Mat4)> = hardpoint_props(
        scene.prop_crews.iter().map(|(g, _)| *g),
        scene.props.shown().map(|(g, _)| g),
        scripts_have,
    )
    .into_iter()
    .filter_map(|g| {
        let (p, _) = scene.props.get(g)?;
        Some((
            g,
            p.model,
            m2_math::glam::Mat4::from_rotation_translation(p.rotation, p.position),
        ))
    })
    .collect();
    props
        .into_iter()
        .map(|(g, model, at)| {
            let known = nodes.entry(model).or_insert_with(|| {
                let found = game
                    .scene
                    .source
                    .as_mut()
                    .map(|s| crate::hijack::node_frames(s, model))
                    .unwrap_or_default();
                let enter = found
                    .iter()
                    .any(|(n, _)| *n == name_hash("hp_playerA_enter"));
                eprintln!(
                    "hardpoints: prop {g:#x} model {model:08x}: {} nodes, hp_playerA_enter {}",
                    found.len(),
                    if enter { "found" } else { "not found" }
                );
                found
            });
            (g, hardpoints_at(known, at))
        })
        .collect()
}

/// The alarms in play that stand as props, as their soldiers see them:
/// where each is, its faction (its `Association`, by [`faction_of`]),
/// whether its flag is on, and where its model's four alarm hardpoints
/// are ([`m2_engine::alarm_goal::HARDPOINTS`]); each model's nodes are
/// read once (`nodes`).
///
/// [`faction_of`]: crate::npc::faction_of
fn alarm_towers(
    game: &mut Game,
    nodes: &mut HashMap<u32, Vec<(u32, m2_math::glam::Mat4)>>,
    alarms: &m2_game::alarm::Alarms,
) -> Vec<crate::npc::AlarmTower> {
    let mut out = Vec::new();
    for (&guid, &on) in &alarms.on {
        let Some((p, _)) = game.scene.props.get(guid) else {
            continue;
        };
        let (model, at) = (
            p.model,
            m2_math::glam::Mat4::from_rotation_translation(p.rotation, p.position),
        );
        let position = p.position;
        let known = nodes.entry(model).or_insert_with(|| {
            game.scene
                .source
                .as_mut()
                .map(|s| crate::hijack::node_frames(s, model))
                .unwrap_or_default()
        });
        let placed = hardpoints_at(known, at);
        let hardpoints = m2_engine::alarm_goal::HARDPOINTS
            .iter()
            .filter_map(|h| placed.iter().find(|p| p.0 == *h))
            .map(|p| Vec3::from_array(p.1))
            .collect();
        out.push(crate::npc::AlarmTower {
            guid,
            at: position,
            faction: alarms
                .factions
                .get(&guid)
                .and_then(|f| crate::npc::faction_of(&format!("{f} "))),
            on,
            hardpoints,
        });
    }
    out.sort_by_key(|t| t.guid);
    out
}

/// Lamps the layers place this near a tower are told in its line, metres
/// (invented).
const LAMPS_BY: f32 = 15.0;

/// What the log tells of `tower`'s alarm, raised in the step that asked for
/// `commands` ([`crate::alarm_log`]).
fn alarm_raised(
    game: &Game,
    mission: &m2_game::mission::Mission,
    nodes: &HashMap<u32, Vec<(u32, m2_math::glam::Mat4)>>,
    tower: u32,
    commands: &[Command],
) -> crate::alarm_log::AlarmRaised {
    let (name, at) = {
        let w = mission.world().borrow();
        w.objects.get(&tower).map_or_else(
            || ("(gone)".to_owned(), Vec3::ZERO),
            |o| (o.name.clone(), Vec3::from_array(*o.position)),
        )
    };
    let props = &game.scene.props;
    let index = game.scene.world.as_ref().map(|w| &w.index);
    let template = props.template_of(tower);
    let parts = template.and_then(|t| index?.template_db.alarm_parts.get(&t));
    let spins = template
        .and_then(|t| index?.template_db.alarm_spins.get(&t))
        .map_or(&[][..], Vec::as_slice);
    let hidden = props.hidden_now(tower).unwrap_or_default();
    let known = props.placed(tower).and_then(|(model, _)| nodes.get(&model));
    let node = |name: u32| {
        let i = known?.iter().position(|n| n.0 == name)?;
        Some(hidden.get(i).copied().unwrap_or(false))
    };
    let lamps = index.map_or(0, |i| {
        let people = &game.scene.people;
        i.lamps
            .iter()
            .filter(|l| l.at.distance(at) <= LAMPS_BY && people.layer_in(l.layer))
            .count()
    });
    crate::alarm_log::AlarmRaised {
        tower,
        name,
        at,
        cues: crate::alarm_log::cues(tower, commands),
        lights: crate::alarm_log::lights(
            tower,
            commands,
            parts.map(Vec::as_slice),
            spins,
            node,
            lamps,
        ),
    }
}

/// Where the scripts' character `guid` stands for a camera shot: the
/// player, someone the scripts stand, or someone seated on a prop (the
/// PMC HQ's starter), with node `hardpoint` of their posed model in the
/// world, if their model has it. `None` for anyone else.
fn shot_actor(
    scene: &crate::scene::Scene,
    guid: u32,
    hardpoint: u32,
) -> Option<crate::game::ShotActor> {
    let node = |rig: &crate::scene::Rig, to_world: m2_math::glam::Mat4| {
        let i = rig
            .skeleton
            .name_hashes
            .iter()
            .position(|&h| h == hardpoint)?;
        let (nodes, _) = rig.posed();
        Some(to_world.transform_point3(nodes.get(i)?.w_axis.truncate()))
    };
    if guid == PLAYER {
        let p = scene.player.as_ref()?;
        return Some(crate::game::ShotActor {
            feet: p.character.position,
            facing: p.facing,
            hardpoint: p
                .model
                .as_ref()
                .and_then(|(_, rig)| node(rig, p.model_matrix())),
        });
    }
    if let Some(n) = scene
        .people
        .npcs
        .iter()
        .find(|n| n.spawn == Some(guid) && n.alive)
    {
        return Some(crate::game::ShotActor {
            feet: n.character.position,
            facing: n.facing,
            hardpoint: node(&n.rig, n.model_matrix()),
        });
    }
    let r = scene.riders.iter().find(|r| r.guid == Some(guid))?;
    let forward = r.frame.transform_vector3(Vec3::Z);
    Some(crate::game::ShotActor {
        feet: r.frame.w_axis.truncate(),
        facing: forward.x.atan2(forward.z),
        hardpoint: node(&r.rig, r.frame),
    })
}

/// Whether the scripts have `guid` in a seat: a move of theirs doesn't
/// stand them on foot.
fn seated(mission: &Mission, guid: u32) -> bool {
    let w = mission.world().borrow();
    w.objects.get(&guid).is_some_and(|o| o.vehicle.is_some())
}

/// The feet of drawn character `guid` (as [`shot_actor`] finds them) and
/// node `name` of their posed model in the world, if it has it.
fn actor_node(
    scene: &crate::scene::Scene,
    guid: u32,
    name: u32,
) -> Option<(Vec3, Option<m2_math::glam::Mat4>)> {
    let node = |rig: &crate::scene::Rig, to_world: m2_math::glam::Mat4| {
        let i = rig.skeleton.name_hashes.iter().position(|&h| h == name)?;
        Some(to_world * *rig.posed().0.get(i)?)
    };
    if guid == PLAYER {
        let p = scene.player.as_ref()?;
        let (_, rig) = p.model.as_ref()?;
        return Some((p.character.position, node(rig, p.model_matrix())));
    }
    if let Some(n) = scene
        .people
        .npcs
        .iter()
        .find(|n| n.spawn == Some(guid) && n.alive)
    {
        return Some((n.character.position, node(&n.rig, n.model_matrix())));
    }
    let r = scene.riders.iter().find(|r| r.guid == Some(guid))?;
    Some((r.frame.w_axis.truncate(), node(&r.rig, r.frame)))
}

/// The clip the scripts hold `guid` in, by hash, and how far in (s).
fn actor_clip(scene: &crate::scene::Scene, guid: u32) -> Option<(u32, f32)> {
    let rig = if guid == PLAYER {
        &scene.player.as_ref()?.model.as_ref()?.1
    } else {
        &scene
            .people
            .npcs
            .iter()
            .find(|n| n.spawn == Some(guid))?
            .rig
    };
    rig.scripted.as_ref().map(|held| (held.clip.hash, held.at))
}

/// Where `rig`'s body stands as drawn by `to_world`: under its pelvis in
/// a clip the scripts hold it in, else its own place `feet`.
fn drawn_feet(rig: &crate::scene::Rig, to_world: m2_math::glam::Mat4, feet: Vec3) -> Vec3 {
    let pelvis = rig.scripted.as_ref().and(rig.skeleton.pelvis());
    let node = pelvis.and_then(|i| rig.posed().0.get(i).copied());
    node.map_or(feet, |m| (to_world * m).w_axis.truncate().with_y(feet.y))
}

/// Node `name` of a prop's model (`nodes`) with the prop standing at `at`.
fn prop_node(
    nodes: &[(u32, m2_math::glam::Mat4)],
    at: m2_math::glam::Mat4,
    name: u32,
) -> Option<m2_math::glam::Mat4> {
    let (_, local) = nodes.iter().find(|(n, _)| *n == name)?;
    Some(at * *local)
}

/// Gives the scripts' camera the bones and hardpoints it is on: `find`
/// answers an object's own place and its node in the world (`None` for an
/// object it knows nothing of), and `tell` hears what came of each. True
/// when her own camera is to be kept (invented): eye and look are one node
/// that can't be placed, so the view from the object's place would look
/// level from it to nowhere. A `vehicle` `find` doesn't know keeps the
/// scripts' view from its place, as does any camera with two ends.
fn place_camera_bones(
    w: &mut m2_game::api::ScriptWorld,
    find: impl Fn(u32, u32) -> Option<(Vec3, Option<m2_math::glam::Mat4>)>,
    vehicle: impl Fn(u32) -> bool,
    mut tell: impl FnMut(u32, u32, Vec3, Result<crate::camera_log::Node, &'static str>),
) -> bool {
    let one_node = w.script_camera.as_ref().is_some_and(|c| {
        let (eye, look) = (c.camera.eye, c.camera.look);
        (eye.object, eye.bone) == (look.object, look.bone)
    });
    let mut keep_hers = false;
    for (object, bone) in w.camera_bones_wanted() {
        let found = find(object, bone);
        if found.is_none() && vehicle(object) {
            w.place_camera_bone(object, bone, None);
            continue;
        }
        let origin = found
            .map(|f| f.0)
            .or_else(|| w.objects.get(&object).map(|o| Vec3::from(o.position)))
            .unwrap_or_default();
        let at = match found {
            Some((origin, node)) => camera_bone(bone, node, origin),
            None => Err("it isn't drawn"),
        };
        // The log hears the whole node.
        let whole = found.and_then(|f| f.1).map(crate::camera_log::Node::new);
        tell(
            object,
            bone,
            origin,
            at.and_then(|_| whole.ok_or("its model has no such node")),
        );
        keep_hers |= one_node && at.is_err();
        w.place_camera_bone(object, bone, at.ok());
    }
    keep_hers
}

/// A briefing camera lower than this over its actor's feet, metres, is no
/// shot of theirs (invented).
const CAMERA_BONE_LOWEST: f32 = 0.5;

/// Where the scripts' camera stands on bone or hardpoint `bone`, at `node`
/// in the world (its object standing at `feet`), looking against its z axis
/// (from the 360 code: 0x824c77e8 negates it), or why it can't. The height is asked only of the cinematic
/// state's bone, which a briefing frames its shot with (invented: the
/// 360's camera takes the bone wherever it is).
fn camera_bone(
    bone: u32,
    node: Option<m2_math::glam::Mat4>,
    feet: Vec3,
) -> Result<m2_game::script_camera::BoneAt, &'static str> {
    let m = node.ok_or("its model has no such node")?;
    let position = m.w_axis.truncate();
    if bone == m2_game::script_camera::CINEMATIC_BONE && position.y - feet.y < CAMERA_BONE_LOWEST {
        return Err("it is at floor height: nothing moves it");
    }
    Ok(m2_game::script_camera::BoneAt {
        position,
        forward: (-m.z_axis.truncate()).normalize_or(Vec3::Z),
    })
}

/// Where a model's `nodes` (name hash, transform in the model) stand, and
/// the way they face, with the model placed at `at`.
fn hardpoints_at(nodes: &[(u32, m2_math::glam::Mat4)], at: m2_math::glam::Mat4) -> Hardpoints {
    nodes
        .iter()
        .map(|&(name, local)| {
            let m = at * local;
            let ahead = m.z_axis.truncate().normalize_or_zero();
            let yaw = (ahead.with_y(0.0).length() > 1e-3).then(|| ahead.x.atan2(ahead.z));
            (name, m.w_axis.truncate().to_array(), yaw)
        })
        .collect()
}

/// Where she is for the road network (her vehicle's place, if she
/// drives) and the way she faces (her vehicle's heading, else her own).
fn her_on_road(game: &Game, her: Vec3) -> (Vec3, Vec3) {
    let at = game.driving().map_or(her, |(at, _)| at);
    let player = game.scene.player.as_ref();
    let vehicle = player
        .and_then(|p| p.driving)
        .and_then(|i| game.scene.vehicles.get(i)?.id)
        .zip(game.scene.world.as_ref())
        .and_then(|(id, w)| w.physics.vehicle_transform(id));
    let forward = match vehicle {
        Some(m) => m
            .transform_vector3(Vec3::Z)
            .with_y(0.0)
            .normalize_or(Vec3::Z),
        None => {
            let yaw = player.map_or(0.0, |p| p.yaw);
            Vec3::new(yaw.sin(), 0.0, yaw.cos())
        }
    };
    (at, forward)
}

/// Sends one of `faction`'s pursuit cars, `template`, in by `arrival`
/// ([`crate::pursuers`]), its vehicle and crew loaded as the island's are.
fn send_pursuit_car(
    game: &mut Game,
    kind: crate::pursuers::Kind,
    faction: &'static str,
    template: &str,
    arrival: m2_engine::road_ring::Arrival,
) {
    let (Some(world), Some(catalogue)) = (&game.scene.world, &game.scene.catalogue) else {
        return;
    };
    let models = template_models(template, &world.index.template_db, &catalogue.vehicles);
    if models.is_empty() {
        eprintln!("pursuers: no model for {faction}'s {template}");
        return;
    }
    let crew = world.index.template_db.crew(template);
    let entity = game
        .pursuers
        .send(kind, faction, template.to_owned(), arrival);
    let yaw = m2_engine::car_driver::yaw(arrival.facing);
    game.scene
        .load_world_vehicle(entity, arrival.at, yaw, crew, models);
    eprintln!(
        "pursuers: {faction} send their {template} by road to {:.0}",
        arrival.at
    );
}

/// The faction manager's `ResolveCivCasualty(nil, nil, attacker)` for a
/// civilian casualty: false if the scripts have no faction manager. The
/// attacker is her character as the scripts know it (the guid's handle,
/// `Player.GetLocalCharacter()`) when the hit was hers, else nil: the
/// script charges only a player's character, and a bare number is none
/// (MERCS2-DEV, 2026-12-18, PR 1654: passing 1 left the cash as it was,
/// her handle took 5,000 off).
fn resolve_civ_casualty(mission: &Mission, hers: bool) -> mlua::Result<bool> {
    let killer = if hers {
        "Player.GetLocalCharacter()"
    } else {
        "nil"
    };
    let call = format!(
        "local m = rawget(_G, 'MrxFactionManager') \
         if type(m) == 'table' and type(m.ResolveCivCasualty) == 'function' then \
         m.ResolveCivCasualty(nil, nil, {killer}) return true end return false"
    );
    mission.lua().load(call).eval::<bool>()
}

/// Tells the scripts of casualty `c`, once: their object remembers it, so
/// that the faction manager doesn't judge its `ObjectDeath` again
/// ([`m2_game::api::Object::casualty_told`]), hers or nobody's. Its log
/// line: who, how, the penalty and what reacted.
pub(crate) fn tell_casualty(mission: &Mission, c: &crate::npc::Casualty) -> String {
    let before = mission.resources().0;
    let told = resolve_civ_casualty(mission, c.by_her);
    let after = mission.resources().0;
    if matches!(told, Ok(true))
        && let Some(g) = c.spawn
        && let Some(o) = mission.world().borrow_mut().objects.get_mut(&g)
    {
        o.casualty_told = true;
    }
    let penalty = match told {
        Ok(true) => format!(
            "penalty {:.0} (cash {before:.0} -> {after:.0})",
            before - after
        ),
        Ok(false) => "no penalty: faction manager not loaded".to_owned(),
        Err(e) => format!("no penalty: ResolveCivCasualty failed: {e}"),
    };
    format!(
        "casualty: civilian {} ({}) at {:.1} {} by {}, {}; {penalty}; own line {}; {} within {:.0} m run",
        c.uid,
        c.spawn
            .map_or_else(|| "no spawn".to_owned(), |g| format!("{g:#x}")),
        c.at,
        if c.killed { "killed" } else { "knocked down" },
        c.how.name(),
        if c.by_her { "hers" } else { "not hers" },
        if c.cried { "posted" } else { "none" },
        c.fled,
        crate::npc::CASUALTY_PANIC,
    )
}

/// A mission with civilians `labelled` and a stand-in for the faction
/// manager, its functions in their module's own table as the host runs
/// them: it charges 5,000 for a player's kill, the penalty economy.md gives,
/// and watches the deaths of `"civ && human"` through a function of its own.
/// Another script watches the same deaths (`seen_by_her`).
#[cfg(test)]
pub(crate) fn stand_in_faction_manager(labelled: &[u32]) -> Mission {
    let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
    for &g in labelled {
        let o = m2_game::api::Object::new("civ", [0.0; 3])
            .with_label_hashes(["Civ", "Human"].map(m2_assets::name_hash));
        m.world().borrow_mut().insert(g, o);
    }
    m.lua()
        .load(
            r#"cash, calls, seen_by_her = 100000, 0, 0
             MrxPmc = { GetCashQty = function() return cash end }
             MrxFactionManager = setmetatable({}, { __index = _G })
             setfenv(function()
                 function ResolveCivCasualty(target, with, killer)
                     _G.calls = _G.calls + 1
                     if killer ~= nil and killer == Player.GetLocalCharacter() then
                         _G.cash = _G.cash - 5000
                     end
                 end
                 Event.CreatePersistent(Event.ObjectDeath, { "civ && human" },
                     function(...) ResolveCivCasualty(...) end, {})
             end, MrxFactionManager)()
             Event.CreatePersistent(Event.ObjectDeath, { "civ && human" },
                 function(target, with, killer)
                     if killer == Player.GetLocalCharacter() then
                         seen_by_her = seen_by_her + 1
                     end
                 end, {})"#,
        )
        .exec()
        .unwrap();
    m
}

#[cfg(test)]
mod tests {

    /// Her screen fade runs evenly between the scripts' steps, in and out,
    /// and is gone a step after they end it at once.
    #[test]
    fn a_cover_is_smooth_between_the_scripts_steps() {
        let red = |alpha: f32| Some([1.0, 0.0, 0.0, alpha]);
        let alpha = |c: &Cover, part| c.at(part).map_or(0.0, |c| c[3]);
        let mut c = Cover::default();
        assert_eq!(c.at(0.5), None);
        c.step(red(0.2));
        assert!((alpha(&c, 0.5) - 0.1).abs() < 1e-6);
        assert_eq!(c.at(0.5).unwrap()[..3], [1.0, 0.0, 0.0]);
        c.step(red(0.4));
        assert!((alpha(&c, 0.0) - 0.2).abs() < 1e-6);
        assert!((alpha(&c, 0.5) - 0.3).abs() < 1e-6);
        c.step(None);
        assert!((alpha(&c, 0.5) - 0.2).abs() < 1e-6);
        assert_eq!(c.at(1.0), None);
        c.step(None);
        assert_eq!(c.at(0.0), None);
    }

    /// A target a blast catches falls to whoever's the blast is; one another's
    /// strike caught as well as hers is hers, and one she rams too. Another's
    /// is dead to the scripts at once, nobody's kill.
    #[test]
    fn a_target_only_anothers_blast_caught_is_nobodys_kill() {
        use m2_math::glam::Vec3;
        let (theirs, hers, far) = (Vec3::X, Vec3::Z, Vec3::X * 50.0);
        for (blasts, ram, another) in [
            (vec![theirs], None, true),
            (vec![theirs, far], None, true),
            (vec![hers], None, false),
            (vec![theirs, hers], None, false),
            (vec![theirs], Some(Vec3::ZERO), false),
        ] {
            let mut m = super::stand_in_faction_manager(&[7]);
            let mut scene = crate::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
            scene.props.show_for_test(7, Vec3::ZERO);
            let camera = crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
            let mut game = crate::Game::new(scene, camera);
            game.combat.others_went_off.push(theirs);
            let target = (7, Vec3::ZERO);
            let fell = super::falls_to_another(&mut game, &mut m, &blasts, ram, target, false);
            assert_eq!(fell, another, "{blasts:?} {ram:?}");
            assert_eq!(m.world().borrow().objects[&7].alive, !another);
        }
    }

    /// A target another's strike brought down is wrecked as the scripts
    /// have it dead: what its collapse shows is marked that strike's.
    #[test]
    fn the_wreck_of_anothers_strike_lights_no_fire_of_hers() {
        use m2_assets::name_hash;
        use m2_math::glam::Vec3;
        for others in [true, false] {
            let m = super::stand_in_faction_manager(&[7]);
            m.world().borrow_mut().objects.get_mut(&7).unwrap().alive = false;
            let mut index = m2_engine::world::WorldIndex::default();
            index.template_db.names.insert(0xf1e, "test_fire".into());
            let ignitor = m2_engine::fire::Ignitor {
                radius: 2.0,
                least: 10.0,
                most: 50.0,
            };
            let fire = m2_engine::fire::FireTemplate {
                ignitor,
                life: None,
            };
            index.template_db.fires.insert(0xf1e, fire);
            let mut scene = crate::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
            let mut world = m2_engine::World::by_hand(index).unwrap();
            let props = &mut scene.props;
            props.show_loose_for_test(&mut world.physics, 7, Vec3::ZERO);
            let fx = m2_engine::StateFx {
                part: 0,
                state: m2_engine::StateFx::COLLAPSE,
                effect: name_hash("test_fire"),
                at: Some(Vec3::ZERO),
            };
            props.state_fx_for_test(7, vec![fx]);
            scene.world = Some(world);
            let camera = crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
            let mut game = crate::Game::new(scene, camera);
            game.destruction.felled_by_others(7, false, !others);
            super::break_props(&mut game, &m);
            let asked = std::mem::take(&mut game.combat.game_fx);
            let db = &game.scene.world.as_ref().unwrap().index.template_db;
            game.combat.start_fires(&asked, db);
            assert_eq!(game.combat.fires_of_others(), [others]);
        }
    }

    /// #1641, on a stand-in faction manager that charges as economy.md has
    /// it (5,000, only for a player's character) and watches the deaths of
    /// `"civ && human"` with the same function: a civilian she kills costs
    /// her once, whether or not the scripts' object is labelled, another's
    /// kill nothing; the line says who, how, the penalty and what reacted.
    #[test]
    fn a_civilian_she_kills_costs_her_once() {
        const LABELLED: u32 = 0x40;
        const HIS: u32 = 0x41;
        let mut m = super::stand_in_faction_manager(&[LABELLED, HIS]);
        let hero = m.world().borrow().player.unwrap();
        let mut c = crate::npc::Casualty {
            uid: 7,
            spawn: Some(LABELLED),
            at: Vec3::ZERO,
            how: crate::npc::How::Shot,
            by_her: true,
            told: true,
            killed: true,
            cried: true,
            fled: 3,
        };
        let line = tell_casualty(&m, &c);
        for part in [
            "civilian 7 (0x40)",
            "killed by a shot, hers",
            "penalty 5000 (cash 100000 -> 95000)",
            "own line posted",
            "3 within 10 m run",
        ] {
            assert!(line.contains(part), "{line}");
        }
        // Their death reaches the watch, with nobody to charge.
        m.kill_by(LABELLED, hero);
        m.tick(0.1);
        assert_eq!(m.resources().0, 95_000.0);
        let globals = m.lua().globals();
        assert_eq!(globals.get::<u32>("calls").unwrap(), 2);
        // Another script's watch on civilians hears who did it.
        assert_eq!(globals.get::<u32>("seen_by_her").unwrap(), 1);
        // A labelled one the meter never told (a rider): the watch's own.
        m.kill_by(HIS, hero);
        m.tick(0.1);
        assert_eq!(m.resources().0, 90_000.0);
        // No object at all, by her; then another's kill.
        (c.spawn, c.how) = (None, crate::npc::How::RunOver);
        assert!(tell_casualty(&m, &c).contains("a vehicle, hers; penalty 5000"));
        c.by_her = false;
        assert!(tell_casualty(&m, &c).contains("not hers; penalty 0"));
        assert_eq!(m.resources().0, 85_000.0);
        // The bare number the port used to pass is not her.
        m.lua()
            .load("MrxFactionManager.ResolveCivCasualty(nil, nil, 1)")
            .exec()
            .unwrap();
        assert_eq!(m.resources().0, 85_000.0);
    }

    /// Seconds of game time until `models` asked for have all been taken
    /// in, drawing `fps` frames a second. The first is read `first` seconds
    /// of the clock on the wall after the asking and one more every 0.1 s.
    /// With `wait`, they are asked for in the scripts' streaming wait, as
    /// OilCon002's trucks are: its layer comes in inside it.
    fn game_time_until_in(fps: u32, models: usize, first: f32, wait: bool) -> f32 {
        const TICKS: u32 = 60;
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let view = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, view);
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        if wait {
            m.world().borrow_mut().game_state = "WaitForStreaming".into();
            game.stopped = m.world_stopped();
            assert!(game.stopped);
        }
        let mut asked: std::collections::VecDeque<_> =
            (0..models).map(|_| game.scene.ask_for_test()).collect();
        let (mut ticks, mut played, mut frame) = (0, 0, 0);
        while game.scene.models_coming() > 0 {
            // As `frame` in main.rs: the ticks due, then the streaming.
            for _ in 0..TICKS / fps {
                if ticks % (STEP * TICKS as f32) as u32 == 0 {
                    m.set_streaming(game.scene.updates, game.place_loading());
                    m.tick(f64::from(STEP));
                    game.stopped = m.world_stopped();
                }
                ticks += 1;
                played += u32::from(!game.stopped);
                game.step(crate::player::Intent::default(), 1.0 / TICKS as f32);
            }
            frame += 1;
            let wall = frame as f32 / fps as f32;
            let read = ((wall - first) / 0.1 + 1.0).floor().max(0.0) as usize;
            while asked.len() > models.saturating_sub(read) {
                let none = crate::scene::Loaded::NoPerson(0, String::new());
                asked.pop_front().unwrap().send(none);
            }
            game.scene.update(&mut backend, Vec3::ZERO).unwrap();
            assert!(wall < 60.0, "never in");
        }
        played as f32 / TICKS as f32
    }

    /// 0x8220F0D0: the wait lasts while anything asked for still loads, so
    /// no game time passes before the vehicles are in, at 60 frames a
    /// second or at 4 with the reading four times as slow.
    #[test]
    fn no_game_time_passes_until_the_vehicles_are_in_at_any_frame_rate() {
        let quick = game_time_until_in(60, 20, 4.0, true);
        let slow = game_time_until_in(4, 20, 16.0, true);
        assert_eq!((quick, slow), (0.0, 0.0));
    }

    /// In play, models already read are taken in by the tick: twenty at
    /// once took 20 frames, 0.33 s at 60 a second and 2 s at 10. Slower
    /// than 10 a second, the most a frame takes in holds them back.
    #[test]
    fn models_are_taken_in_after_the_same_game_time_down_to_ten_frames_a_second() {
        let quick = game_time_until_in(60, 20, -10.0, false);
        let slow = game_time_until_in(10, 20, -10.0, false);
        // Within the 0.1 s one of the slow frames lasts.
        assert!((quick - slow).abs() <= 0.1, "{quick} s and {slow} s");
    }

    /// The vehicles near her are looked for at once when the streaming wait
    /// begins, when she is moved in it, and when a layer comes in, not up
    /// to [`VEHICLE_LOOK`] ticks later.
    #[test]
    fn vehicles_are_looked_for_at_once_in_the_streaming_wait() {
        let mut fleet = Fleet {
            look: 7,
            ..Default::default()
        };
        fleet.look_in_wait(None);
        assert_eq!(fleet.look, 7, "no wait");
        for (moved, look) in [(3, 0), (3, 7), (4, 0)] {
            fleet.look = 7;
            fleet.look_in_wait(Some(moved));
            assert_eq!(fleet.look, look);
        }
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let view = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, view);
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        for (op, look) in [(LayerOp::Unload, 7), (LayerOp::Load, 0)] {
            fleet.look = 7;
            let name = "a_layer".into();
            obey(&mut game, &m, &mut fleet, &Command::Layer { op, name });
            assert_eq!(fleet.look, look);
        }
    }

    /// The intercom scene and the Rubin scene's menu: the script puts eye
    /// and look on a hardpoint of the set ("Position - 0x4000024c::
    /// hp_camera_a"). Before, the view stood at the set's origin looking
    /// level.
    #[test]
    fn a_camera_on_a_sets_hardpoint_stands_and_looks_as_it_does() {
        use super::{place_camera_bones, prop_node};
        use m2_game::api::{Object, Shared, install};
        use m2_game::script::ScriptHost;
        use m2_math::glam::{Mat4, Quat, Vec3};
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        let origin = Vec3::new(3750.0, 450.0, -3840.0);
        {
            let mut w = world.borrow_mut();
            w.insert(1, Object::new("Chris", [3739.0, 450.2, -3831.0]));
            w.insert(
                50,
                Object::new("_ocoutpost_exterior_job", origin.to_array()),
            );
            w.player = Some(1);
        }
        install(host.lua(), &world).unwrap();
        host.lua()
            .load(
                "Player.SetCinematicMode(true)
                 local cam = Player.GetCamera()
                 local set = Pg.GetGuidByName('_ocoutpost_exterior_job')
                 Camera.SetPosition(cam, set, 'hp_camera_a')
                 Camera.SetLookAt(cam, set, 'hp_camera_a', true)",
            )
            .exec()
            .unwrap();
        let hardpoint = m2_assets::name_hash("hp_camera_a");
        let local =
            Mat4::from_rotation_translation(Quat::from_rotation_y(1.2), Vec3::new(-9.0, 1.5, 7.0));
        let turned = Mat4::from_rotation_translation(Quat::from_rotation_y(0.5), origin);
        let nodes = [(hardpoint, local)];
        let w = &mut world.borrow_mut();
        let place = |nodes: &[(u32, Mat4)], w: &mut m2_game::api::ScriptWorld| {
            place_camera_bones(
                w,
                |g, bone| (g == 50).then(|| (origin, prop_node(nodes, turned, bone))),
                |_| false,
                |_, _, _, _| {},
            )
        };
        assert!(!place(&nodes, w));
        w.update_script_camera(0.1, &|_| None);
        let v = w.script_view().unwrap();
        let want = turned * local;
        assert!(v.eye.distance(want.w_axis.truncate()) < 1e-2, "{}", v.eye);
        assert!(v.forward().distance(-want.z_axis.truncate()) < 1e-3);
        // A model without it: her own camera, not the set's origin.
        assert!(place(&[], w));
    }

    /// A camera with two ends, one on a node nobody has, still has a view.
    #[test]
    fn only_a_camera_on_one_missing_node_is_given_up() {
        use super::place_camera_bones;
        use m2_game::script_camera::{Anchor, Cinematic};
        let mut w = m2_game::api::ScriptWorld::default();
        let mut c = Cinematic {
            directed: true,
            ..Cinematic::default()
        };
        let anchor = |object, bone| Anchor {
            object,
            bone,
            ..Anchor::default()
        };
        c.camera.set_position(anchor(5, 6));
        c.camera.set_look_at(anchor(7, 0), false);
        w.script_camera = Some(c);
        let none = |_, _| None;
        assert!(!place_camera_bones(
            &mut w,
            none,
            |_| false,
            |_, _, _, _| {}
        ));
        w.script_camera
            .as_mut()
            .unwrap()
            .camera
            .set_look_at(anchor(5, 6), false);
        assert!(place_camera_bones(&mut w, none, |_| false, |_, _, _, _| {}));
        // A vehicle's is left to the script camera.
        assert!(!place_camera_bones(&mut w, none, |_| true, |_, _, _, _| {}));
    }

    #[test]
    fn a_camera_bone_at_floor_height_keeps_her_own_camera() {
        use super::camera_bone;
        use m2_game::script_camera::CINEMATIC_BONE;
        use m2_math::glam::{Mat4, Quat, Vec3};
        let feet = Vec3::new(3742.0, 449.85, -3843.0);
        let posed = |up: f32| {
            Mat4::from_rotation_translation(Quat::from_rotation_y(1.0), feet + Vec3::Y * up)
        };
        let shot = camera_bone(CINEMATIC_BONE, Some(posed(1.6)), feet).unwrap();
        assert!(shot.position.distance(feet + Vec3::Y * 1.6) < 1e-3);
        assert!(
            shot.forward
                .distance(-Vec3::new(1.0f32.sin(), 0.0, 1.0f32.cos()))
                < 1e-5
        );
        assert!(camera_bone(CINEMATIC_BONE, Some(posed(0.0)), feet).is_err());
        assert!(camera_bone(CINEMATIC_BONE, None, feet).is_err());
        // Any other bone stands where it is.
        assert!(camera_bone(1, Some(posed(0.0)), feet).is_ok());
    }

    #[test]
    fn a_scripts_explosive_blown_up_as_a_prop_dies_to_them() {
        use super::{ExplosiveEnd, explosive_end};
        // PmcCon018's fuel tank broken by a barrel's blast as a prop: it
        // dies (its blast went off with the prop; no wreck left).
        assert_eq!(
            explosive_end(false, true, true),
            ExplosiveEnd::Dies { wreck: false }
        );
        assert_eq!(
            explosive_end(false, true, false),
            ExplosiveEnd::Dies { wreck: false }
        );
        // Destroyed by its own count: dies, its wreck shown.
        assert_eq!(
            explosive_end(true, false, true),
            ExplosiveEnd::Dies { wreck: true }
        );
        assert_eq!(explosive_end(false, false, true), ExplosiveEnd::Stands);
        assert_eq!(explosive_end(false, false, false), ExplosiveEnd::TakenAway);
    }

    /// A call taken: the scripts start its colour on her smoke grenade and
    /// take both away 10 s later. One refused: the grenade goes at once,
    /// its colour's fainter smoke left where it lay.
    #[test]
    fn the_scripts_smoke_starts_on_her_marker_and_goes_with_it() {
        use crate::combat::{FxTemplate, Thrown};
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let mut fleet = Fleet::default();
        let at = Vec3::new(4.0, 1.0, 2.0);
        let shown = |game: &mut Game| -> Vec<(u32, Vec3)> {
            game.combat
                .game_fx
                .drain(..)
                .map(|fx| match fx.template {
                    FxTemplate::Hash(h) => (h, fx.at),
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        for denied in [false, true] {
            game.combat.thrown.push(Thrown::lying(77, at));
            let commands = if denied {
                vec![
                    Command::Remove(77),
                    Command::Spawn {
                        guid: 78,
                        what: "global_particle_flaresmoke_green_fail".into(),
                        position: at.to_array(),
                        yaw: 0.0,
                    },
                ]
            } else {
                vec![Command::Emitter {
                    guid: 77,
                    hardpoint: 0x1651_6bb1,
                    effect: m2_assets::name_hash("global_particle_flaresmoke_green"),
                    on: true,
                }]
            };
            for c in &commands {
                obey(&mut game, &m, &mut fleet, c);
            }
            let name = if denied {
                "global_particle_flaresmoke_green_fail"
            } else {
                "global_particle_flaresmoke_green"
            };
            assert_eq!(shown(&mut game), [(m2_assets::name_hash(name), at)]);
            assert_eq!(game.combat.thrown.len(), usize::from(!denied));
            obey(&mut game, &m, &mut fleet, &Command::Remove(77));
            assert!(game.combat.thrown.is_empty());
        }
    }

    /// AllCon003's third anti-air tank, on made-up data: its layer has it
    /// tilted 5 m over the ground, nothing else under it. Once she is by it
    /// it comes into play, and falls onto the ground.
    #[test]
    fn a_tank_its_layer_has_over_the_ground_comes_into_play() {
        const TANK: u32 = 0x70;
        const DT: f32 = 1.0 / 60.0;
        let start = Vec3::new(10.0, 5.0, 20.0);
        let turn = Quat::from_rotation_x(0.39);
        let mut data = GameData::default();
        let tank = m2_game::mission::Entity {
            guid: TANK,
            name: "The_Tank".into(),
            at: start.to_array(),
            yaw: 0.0,
            rotation: turn.to_array(),
            region: None,
            labels: Vec::new(),
            script: None,
            script_data: None,
            faction: None,
            path: Vec::new(),
            template: Some("A Tank".into()),
            crew: Vec::new(),
            alarm: false,
            association: None,
            skirmish: None,
            localized: None,
        };
        data.layers.insert("a_layer".into(), vec![tank]);
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        m.run(r#"Pg.LoadLayer("a_layer", function() end, {})"#, "a layer")
            .unwrap();
        let mut backend = m2_render::NullBackend::new();
        let mut scene = crate::Scene::new(&mut backend).unwrap();
        let mut world = m2_engine::World::by_hand(Default::default()).unwrap();
        world.physics.add_static(
            m2_engine::physics::StaticKey::Cell(1),
            &m2_engine::physics::CollisionShape::cuboid(Vec3::new(900.0, 5.0, 900.0)),
            Vec3::new(0.0, -5.0, 0.0),
            Quat::IDENTITY,
        );
        world.physics.step(DT);
        scene.world = Some(world);
        scene.catalogue = Some(Default::default());
        // Her, at first too far off to know that no floor is coming.
        scene.player = Some(crate::player::Player::new(0.0, -200.0, 0.0, None));
        scene.vehicles.push(crate::scene::ParkedVehicle {
            spec: crate::npc::tests::tank(Default::default()),
            model: crate::npc::tests::empty_model(),
            id: None,
            wrecked: false,
            guid: Some(TANK),
            spot: None,
            crew: Vec::new(),
            turret: 0.0,
            hijack_nodes: Vec::new(),
            door_turns: Vec::new(),
            gun: 0.0,
            aims: Vec::new(),
            rolled: 0.0,
            fake_wheels: None,
            fired: 0,
            mg_fired: 0,
            mount_fired: Vec::new(),
            damage: 0.0,
            hit: 0.0,
            parts: None,
            loose: Vec::new(),
            debris_thrown: false,
            gone: false,
        });
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        game.on_foot = true;
        let mut fleet = Fleet::default();
        let steps = |s: f32, game: &mut Game, m: &mut Mission, fleet: &mut Fleet| {
            for _ in 0..(s / DT) as usize {
                m.tick(f64::from(DT));
                fleet.sync(game, m, &[]);
                game.scene.world.as_mut().unwrap().physics.step(DT);
            }
        };
        steps(3.0, &mut game, &mut m, &mut fleet);
        assert!(game.scene.vehicles[0].id.is_none(), "placed with her far");
        let her = &mut game.scene.player.as_mut().unwrap().character;
        her.position = Vec3::new(10.0, 0.0, -20.0);
        steps(0.5, &mut game, &mut m, &mut fleet);
        assert!(game.scene.vehicles[0].id.is_none(), "it did not wait");
        steps(6.0, &mut game, &mut m, &mut fleet);
        let id = game.scene.vehicles[0].id.expect("it never comes into play");
        let physics = &game.scene.world.as_ref().unwrap().physics;
        let at = physics.vehicle_transform(id).unwrap();
        assert!((-0.5..2.0).contains(&at.w_axis.y), "it is not down: {at}");
        assert!(at.y_axis.y > 0.9, "it is not upright: {at}");
    }

    #[test]
    fn only_her_near_with_nothing_loading_says_no_floor_comes() {
        let mut since = HashMap::new();
        let mut comes = |near, now| super::no_floor_comes(&mut since, 7, near, now);
        assert!(!comes(true, 100.0));
        assert!(!comes(true, 100.9));
        // Something loads, or she goes: from the start again.
        assert!(!comes(false, 101.5));
        assert!(!comes(true, 102.0));
        assert!(!comes(true, 102.9));
        assert!(comes(true, 103.0));
    }

    /// The scripts' helicopter waves come up over their time (0x8223AB38
    /// asks for it); a helicopter the scripts spawn themselves (0x82336790
    /// does not) stands there whole.
    #[test]
    fn a_waves_helicopter_comes_up_and_the_scripts_own_stands_whole() {
        use m2_game::api::Object;
        const WAVES: u32 = 0x4000_0070;
        const SCRIPTS: u32 = 0x4000_0071;
        struct Sends;
        impl m2_game::heliwaves::WaveWorld for Sends {
            fn player(&self) -> Option<([f32; 3], f32)> {
                Some(([0.0; 3], 0.0))
            }
            fn spawn(&mut self, _: u32, _: [f32; 3], _: f32) -> Option<u32> {
                Some(WAVES)
            }
            fn alive_at(&self, _: u32) -> Option<[f32; 3]> {
                Some([0.0; 3])
            }
        }
        let mut index = m2_engine::world::WorldIndex::default();
        let info = m2_engine::world::TemplateInfo {
            model: Some(1),
            vehicle: Some(m2_engine::world::VehicleKind::Helicopter),
            engine: None,
            person: false,
            human: false,
        };
        index.template_db.by_name.insert("a copter".into(), info);
        let mut scene = crate::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
        scene.world = Some(m2_engine::World::by_hand(index).unwrap());
        scene.catalogue = Some(Default::default());
        scene.player = Some(crate::player::Player::new(0.0, 0.0, 0.0, None));
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        {
            let mut w = m.world().borrow_mut();
            for g in [WAVES, SCRIPTS] {
                w.insert(g, Object::new("A Copter", [0.0, 0.0, 20.0]));
            }
            w.heli_waves.start(vec![m2_game::heliwaves::Wave {
                count: 1,
                delay: 0.0,
                distance: 200.0,
                units: vec![(1, 1)],
            }]);
            w.heli_waves.update(0.1, &mut Sends);
            assert_eq!(w.heli_waves.following(), [WAVES]);
        }
        let mut fleet = Fleet::default();
        fleet.sync(&mut game, &mut m, &[]);
        let fades = &mut game.scene.spawn_fades;
        for (slot, (g, opacity)) in [(WAVES, 0.0), (SCRIPTS, 1.0)].into_iter().enumerate() {
            assert!(fleet.requested.contains(&g), "{g:#x} is not loaded");
            fades.model_up(slot, Some(g));
            assert_eq!(fades.vehicle(slot), opacity, "{g:#x}");
        }
    }

    /// JetCon001's attack, on made-up data: a layer with a helicopter, its
    /// pilot aboard, comes in, and its callback sends the pilot along a
    /// path, before the vehicle can have loaded and under a name that is no
    /// template's. The goal's callback hears of it only at the path's end.
    /// Loaded from `start`, over ground or none; where it was, each step.
    fn copter_sent_by_its_layer(start: Vec3, ground: bool, ends: [Vec3; 2]) -> Vec<Vec3> {
        copter_given(
            r#"Goal = "PathMove", Target = Pg.GetGuidByName("A_Path"),
               Start = "Nearest", Mode = "Oneway", Haste = 1"#,
            start,
            ground,
            ends,
        )
    }

    /// The same, given the goal `goal`, which is to end at `ends[1]`.
    fn copter_given(goal: &str, start: Vec3, ground: bool, ends: [Vec3; 2]) -> Vec<Vec3> {
        use m2_engine::world::{TemplateInfo, VehicleKind};
        const COPTER: u32 = 0x70;
        const TRUCK: u32 = 0x73;
        const DT: f32 = 1.0 / 60.0;
        let entity = |guid: u32, name: &str, at: Vec3| m2_game::mission::Entity {
            guid,
            name: name.into(),
            at: at.to_array(),
            yaw: 0.0,
            rotation: [0.0, 0.0, 0.0, 1.0],
            region: None,
            labels: Vec::new(),
            script: None,
            script_data: None,
            faction: None,
            path: Vec::new(),
            template: None,
            crew: Vec::new(),
            alarm: false,
            association: None,
            skirmish: None,
            localized: None,
        };
        let mut copter = entity(COPTER, "The_Attacker", start);
        copter.template = Some("A Copter (Driver)".into());
        copter.crew = vec![("seat_driver".into(), "A Pilot".into())];
        let mut truck = entity(TRUCK, "The_Truck", start);
        truck.template = Some("A Truck".into());
        let mut path = entity(0x72, "A_Path", ends[0]);
        path.path = ends.map(|p| p.to_array()).to_vec();
        let mut data = GameData::default();
        data.layers
            .insert("a_layer".into(), vec![copter, truck, path]);
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();

        let mut index = m2_engine::world::WorldIndex::default();
        for (guid, name, kind) in [
            (COPTER, "a copter (driver)", VehicleKind::Helicopter),
            (TRUCK, "a truck", VehicleKind::Car),
        ] {
            let info = TemplateInfo {
                model: Some(1),
                vehicle: Some(kind),
                engine: None,
                person: false,
                human: false,
            };
            index.template_db.by_name.insert(name.into(), info);
            // As the index has a state layer's vehicles.
            let placement = m2_engine::world::TemplatePlacement {
                entity: guid,
                name: name.into(),
                position: start,
                rotation: m2_math::glam::Quat::IDENTITY,
                model: Some(1),
                kind,
                layer: 0,
            };
            index.state_vehicles.insert(guid, placement);
        }
        let mut backend = m2_render::NullBackend::new();
        let mut scene = crate::Scene::new(&mut backend).unwrap();
        let mut world = m2_engine::World::by_hand(index).unwrap();
        if ground {
            world.physics.add_static(
                m2_engine::physics::StaticKey::Cell(1),
                &m2_engine::physics::CollisionShape::cuboid(Vec3::new(900.0, 5.0, 900.0)),
                Vec3::new(0.0, -5.0, 0.0),
                m2_math::glam::Quat::IDENTITY,
            );
        }
        world.physics.step(DT);
        scene.world = Some(world);
        scene.catalogue = Some(Default::default());
        // Her, out of the reach vehicles are loaded in.
        scene.player = Some(crate::player::Player::new(0.0, -2000.0, 0.0, None));
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let mut fleet = Fleet::default();

        m.run(
            &format!(
                r#"path_over = -1
               Pg.LoadLayer("a_layer", function()
                   Ai.Goal({{ AIGuid = Vehicle.GetDriver(Pg.GetGuidByName("The_Attacker")),
                       {goal},
                       Callback = function(who, how) path_over = how end }})
               end, {{}})"#
            ),
            "a layer with a helicopter",
        )
        .unwrap();
        for c in m.take_commands() {
            obey(&mut game, &m, &mut fleet, &c);
        }
        assert!(game.scene.vehicles.is_empty(), "ordered before it loads");
        assert!(fleet.refused.is_empty(), "the order is refused");
        assert!(game.gunships.owns(COPTER), "its pilot does not fly it");
        assert!(!super::flies_paths(&game, &m, TRUCK));

        // It is asked for though she is far and its pilot is aboard; then
        // its model comes in.
        fleet.sync(&mut game, &mut m, &[]);
        assert!(fleet.requested.contains(&COPTER), "it is never loaded");
        assert!(!fleet.requested.contains(&TRUCK));
        let mut spec = crate::npc::tests::tank(Default::default());
        spec.kind = m2_engine::vehicle::HELICOPTER.to_owned();
        spec.wheels.clear();
        spec.mass = 1500.0;
        spec.tuning.flight = Some(m2_engine::tuning::FlightTuning::DEFAULT);
        spec.tuning.flight_ai = spec.tuning.flight;
        game.scene.vehicles.push(crate::scene::ParkedVehicle {
            spec,
            model: crate::npc::tests::empty_model(),
            id: None,
            wrecked: false,
            guid: Some(COPTER),
            spot: None,
            crew: Vec::new(),
            turret: 0.0,
            hijack_nodes: Vec::new(),
            door_turns: Vec::new(),
            gun: 0.0,
            aims: Vec::new(),
            rolled: 0.0,
            fake_wheels: None,
            fired: 0,
            mg_fired: 0,
            mount_fired: Vec::new(),
            damage: 0.0,
            hit: 0.0,
            parts: None,
            loose: Vec::new(),
            debris_thrown: false,
            gone: false,
        });
        fleet.sync(&mut game, &mut m, &[]);
        let id = game.scene.vehicles[0].id.expect("it is never placed");

        let over = |m: &Mission| m.lua().globals().get::<i64>("path_over").unwrap();
        let mut been = Vec::new();
        while over(&m) < 0 && been.len() < 60 * 60 {
            let Game {
                gunships, scene, ..
            } = &mut game;
            let physics = &mut scene.world.as_mut().unwrap().physics;
            let vehicles = &mut scene.vehicles;
            gunships.fly(physics, vehicles, Vec3::ZERO, Vec3::ZERO, None, || 0.5, DT);
            physics.step(DT);
            been.push(physics.vehicle_transform(id).unwrap().w_axis.truncate());
            for (by, done) in gunships.take_ended() {
                m.goal_ended(by, done);
            }
        }
        let at = *been.last().unwrap();
        assert_eq!(over(&m), 1, "at {at}");
        assert!(at.distance(ends[1]) < 15.0, "over at {at}");

        // Another goal takes them off a path, and nobody hears of it.
        let pilot = m.world().borrow().driver_of(COPTER).unwrap();
        let flight = HeliPath::new(&ends, &ends, AtEnd::Loop, None, 0.0).unwrap();
        game.gunships
            .send_along(COPTER, pilot, "a helicopter", flight);
        let none = Command::ClearGoals { guid: pilot };
        obey(&mut game, &m, &mut fleet, &none);
        assert!(!game.gunships.quit_path(pilot), "still on it");
        assert!(game.gunships.take_ended().is_empty());
        been
    }

    /// Placed in the air, with nothing under it.
    #[test]
    fn a_helicopters_pilot_flies_the_path_the_scripts_give() {
        let ends = [Vec3::new(0.0, 40.0, 60.0), Vec3::new(40.0, 40.0, 200.0)];
        let been = copter_sent_by_its_layer(Vec3::new(0.0, 30.0, 0.0), false, ends);
        assert!(been.iter().all(|p| p.y > 20.0), "it fell");
    }

    /// Sent to a place (`MoveTo`) instead of along a path, they fly there
    /// and the goal is done: the layer's name for the helicopter is no
    /// template's, and it was handed to the driver of cars (#1753).
    #[test]
    fn a_helicopters_pilot_flies_to_the_place_the_scripts_give() {
        let ends = [Vec3::ZERO, Vec3::new(40.0, 40.0, 200.0)];
        let goal = r#"Goal = "MoveTo", Location = { 40, 40, 200 }"#;
        let been = copter_given(goal, Vec3::new(0.0, 30.0, 0.0), false, ends);
        assert!(been.iter().all(|p| p.y > 20.0), "it fell");
    }

    /// Placed on the ground, it goes up 10 m before it goes anywhere.
    #[test]
    fn a_layers_helicopter_on_the_ground_takes_off_for_its_path() {
        let ends = [Vec3::new(0.0, 40.0, 60.0), Vec3::new(40.0, 40.0, 200.0)];
        let been = copter_sent_by_its_layer(Vec3::new(0.0, 0.1, 0.0), true, ends);
        let low = been.iter().take_while(|p| p.y < 9.0);
        let gone = low.map(|p| p.with_y(0.0).length()).fold(0.0, f32::max);
        assert!(gone < 3.0, "{gone} m off before it was up");
    }

    /// A `proximity` bomb hears each frame where its target is in the
    /// scripts' world: it goes off by a truck that has driven under it,
    /// and flies on past the place of one that has been removed.
    #[test]
    fn a_proximity_bomb_goes_by_where_its_target_is_in_the_world() {
        use m2_game::airstrike::{Fuse, Launch};
        let physics = m2_engine::Physics::default();
        for removed in [false, true] {
            let mut backend = m2_render::NullBackend::new();
            let scene = crate::Scene::new(&mut backend).unwrap();
            let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
            let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
            // At launch the truck is far off if it is to drive in, and
            // already under the bomb if it is to be removed.
            let under = [0.0, 40.0, 0.0];
            let first = if removed { under } else { [500.0, 0.0, 0.0] };
            let truck = m2_game::api::Object::new("A Truck", first);
            m.world().borrow_mut().insert(0x70, truck);
            game.scene.strikes.start(
                &Command::Ordnance {
                    guid: 0x71,
                    what: "Test Bomb".into(),
                    at: [0.0, 100.0, 0.0],
                    launch: Launch::Velocity([0.0, -60.0, 0.0]),
                    fuse: Fuse::Proximity(8.0),
                    target: Some((Some(0x70), first)),
                    owner: None,
                },
                &Templates::default(),
            );
            if removed {
                m.world().borrow_mut().take_object(0x70);
            } else {
                m.place(0x70, under, 0.0);
            }
            let mut bursts = 0;
            for _ in 0..60 {
                bursts += report_strikes(&mut game, &mut m).1;
                game.scene.strikes.step(&physics, 1.0 / 30.0);
            }
            assert_eq!(bursts, u32::from(!removed), "removed: {removed}");
        }
    }

    /// Taking a prop away ends every effect on it: a script's and its
    /// model's state's, running or asked for in the same step. Another
    /// prop's runs on, and so does one on nothing.
    #[test]
    fn a_removed_props_effects_end_with_it() {
        use crate::combat::{FxTemplate, GameFx, prop_owner};
        const EFFECT: u32 = 7;
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let mut fleet = Fleet::default();
        let mut t = m2_engine::world::Templates::default();
        t.names.insert(0x8000_0001, "Smoke Stack".into());
        let smoke = m2_assets::name_hash("Smoke Stack");
        game.scene.particles = Some(crate::particles::ParticleDraw::endless(
            &mut backend,
            0x8000_0001,
            EFFECT,
        ));
        let ask = |game: &mut Game, guid: u32| {
            game.combat.game_fx.push(GameFx {
                template: FxTemplate::Hash(smoke),
                at: Vec3::ZERO,
                hold: None,
                turn: None,
                owner: Some((prop_owner(guid), Vec3::ZERO, Quat::IDENTITY)),
                surface: None,
            });
            game.combat
                .state_shows(Some(guid), vec![(smoke, Vec3::ZERO)]);
        };
        let run = |game: &mut Game| -> (usize, usize) {
            let asked = std::mem::take(&mut game.combat.game_fx);
            let p = game.scene.particles.as_mut().unwrap();
            p.take(asked, &t);
            p.step(0.1);
            (p.near(Vec3::ZERO, 1.0).count(), p.sounding().len())
        };
        ask(&mut game, 77);
        ask(&mut game, 78);
        game.combat.state_shows(None, vec![(smoke, Vec3::ZERO)]);
        assert_eq!(run(&mut game), (5, 5));
        // Asked for and taken away before it is set off.
        ask(&mut game, 77);
        obey(&mut game, &m, &mut fleet, &Command::Remove(77));
        assert_eq!(run(&mut game), (3, 3), "77's run on");
        obey(&mut game, &m, &mut fleet, &Command::Remove(78));
        assert_eq!(run(&mut game), (1, 1), "78's run on");
    }

    /// A barrel shot until it catches alight shows it a step later. Taken
    /// away in between it shows nothing; another alight with it does.
    #[test]
    fn a_prop_removed_as_it_catches_alight_shows_no_fire() {
        use crate::combat::prop_state_owner;
        use m2_engine::durability::{BurnDown, Durability, Explosion};
        use m2_engine::physics::StaticKey;
        const BARREL: u32 = 0x7e;
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        db.durability.insert(
            BARREL,
            Durability {
                health: 50.0,
                invincible: false,
                collapse: None,
                burn: Some(BurnDown {
                    below: 49.0,
                    damage: 5.0,
                    every: 0.5,
                }),
            },
        );
        db.leavings.spawns.insert(BARREL, vec![10]);
        db.explosions.insert(
            10,
            Explosion {
                radius: 6.0,
                damage: 300.0,
                least: 0.0,
                force: 500.0,
                kind: 0,
            },
        );
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let mut world = m2_engine::World::by_hand(index).unwrap();
        for guid in [77, 78] {
            let props = &mut game.scene.props;
            let fire = (m2_engine::StateFx::DAMAGE, 7);
            props.show_effect_for_test(guid, Vec3::ZERO, BARREL, fire);
            let (key, hit) = (StaticKey::Entity(guid), (2.0, 0, 1.0));
            let broke = (game.destruction).wear(&mut world, props, None, key, hit, Vec3::ZERO);
            assert!(!broke);
        }
        game.scene.world = Some(world);
        obey(&mut game, &m, &mut Fleet::default(), &Command::Remove(77));
        let world = game.scene.world.as_mut().unwrap();
        (game.destruction).update(world, &mut game.scene.props, &mut game.combat, None);
        let on: Vec<_> = (game.combat.game_fx.iter())
            .map(|fx| fx.owner.map(|o| o.0))
            .collect();
        assert_eq!(on, [Some(prop_state_owner(78))]);
    }

    /// A prop taken away before its effects are set off takes them out of
    /// the list: the fires of those left keep whose strike lit them.
    #[test]
    fn a_removed_props_effects_leave_the_others_blame_as_it_was() {
        let mut t = m2_engine::world::Templates::default();
        t.names.insert(0xf1e, "test_fire".into());
        let fire = m2_engine::fire::FireTemplate {
            ignitor: m2_engine::fire::Ignitor {
                radius: 2.0,
                least: 10.0,
                most: 50.0,
            },
            life: None,
        };
        t.fires.insert(0xf1e, fire);
        let lights = m2_assets::name_hash("test_fire");
        // On what each was started, and whether by another's strike.
        let asked = [
            (Some(77), false),
            (Some(78), true),
            (None, false),
            (Some(77), true),
            (Some(79), false),
            (Some(80), true),
        ];
        for (gone, left) in [
            (77, vec![true, false, false, true]),
            (78, vec![false, false, true, false, true]),
            (80, vec![false, true, false, true, false]),
            (81, vec![false, true, false, true, false, true]),
        ] {
            let scene = crate::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
            let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
            let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
            for (on, others) in asked {
                (game.combat).state_shows_of(on, vec![(lights, Vec3::ZERO)], others);
            }
            obey(&mut game, &m, &mut Fleet::default(), &Command::Remove(gone));
            let asked = std::mem::take(&mut game.combat.game_fx);
            game.combat.start_fires(&asked, &t);
            assert_eq!(game.combat.fires_of_others(), left, "{gone} taken away");
        }
    }

    /// An effect that burns, started on a prop by a script (the oil rig
    /// tower's flame, with a second fire linked to it), burns no more once
    /// the script stops it or takes the prop away. Neither fire has an end
    /// of its own. Another prop's burns on.
    #[test]
    fn a_stopped_emitters_fires_go_out() {
        use crate::combat::{FxTemplate, GameFx, prop_owner};
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let mut fleet = Fleet::default();
        let (flame, linked) = (0x8000_0001, 0x8000_0002);
        let mut t = m2_engine::world::Templates::default();
        t.names.insert(flame, "Tower Flame".into());
        for id in [flame, linked] {
            let ignitor = m2_engine::fire::Ignitor {
                radius: 1.0,
                least: 10.0,
                most: 50.0,
            };
            t.fires.insert(
                id,
                m2_engine::fire::FireTemplate {
                    ignitor,
                    life: None,
                },
            );
        }
        t.links.insert(
            flame,
            vec![m2_engine::lights::Link {
                child: linked,
                offset: Vec3::Y,
                turn: Quat::IDENTITY,
            }],
        );
        let effect = m2_assets::name_hash("Tower Flame");
        for by_removal in [false, true] {
            game.combat.ignitors.areas.clear();
            let asked = [77, 78].map(|guid| GameFx {
                template: FxTemplate::Hash(effect),
                at: Vec3::ZERO,
                hold: None,
                turn: None,
                owner: Some((prop_owner(guid), Vec3::ZERO, Quat::IDENTITY)),
                surface: None,
            });
            game.combat.start_fires(&asked, &t);
            assert_eq!(game.combat.ignitors.areas.len(), 4);
            let stop = |effect| Command::Emitter {
                guid: 77,
                hardpoint: 1,
                effect,
                on: false,
            };
            // Another effect's stop leaves them.
            obey(&mut game, &m, &mut fleet, &stop(effect ^ 1));
            assert_eq!(game.combat.ignitors.areas.len(), 4);
            let c = if by_removal {
                Command::Remove(77)
            } else {
                stop(effect)
            };
            obey(&mut game, &m, &mut fleet, &c);
            let left = &game.combat.ignitors.areas;
            assert_eq!(left.len(), 2, "by removal: {by_removal}");
            assert!(
                left.iter()
                    .all(|a| a.from == Some((prop_owner(78), effect)))
            );
        }
    }

    // Which of the scripts' commands take a placed truck off its layer's
    // patrol: its driver's moves, stops and cleared goals, not its
    // gunner's, a word spoken, or a move to nowhere.
    #[test]
    fn a_drivers_orders_take_their_truck_off_its_patrol() {
        use m2_game::ai_order::{Aim, Order};
        use m2_game::api::{Command, Object};
        use m2_game::mission::{GameData, Mission};
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        {
            let mut w = m.world().borrow_mut();
            w.insert(0x70, Object::new("A Truck", [0.0; 3]));
            for (guid, gunner) in [(0x71, false), (0x72, true)] {
                let mut o = Object::new("A Soldier", [0.0; 3]);
                *o.vehicle = Some(0x70);
                o.not_driving = gunner;
                w.insert(guid, o);
            }
        }
        let off = |c: Command| super::ordered_off_patrol(&m, &c);
        let goal = |guid, goal: &str, location| Command::Goal {
            guid,
            goal: goal.into(),
            location,
            target: None,
            haste: None,
            path: None,
        };
        let order = |guid, order| Command::Order { guid, order };
        let truck = Some(0x70);
        assert_eq!(off(order(0x71, Order::Stop)), truck);
        assert_eq!(off(Command::ClearGoals { guid: 0x71 }), truck);
        assert_eq!(off(goal(0x71, "MoveTo", Some([9.0; 3]))), truck);
        assert_eq!(off(goal(0x71, "Idle", None)), truck);
        assert_eq!(off(goal(0x71, "MoveTo", None)), None);
        assert_eq!(off(goal(0x71, "PathMove", None)), None);
        assert_eq!(off(order(0x71, Order::Speak(Aim::Object(0x72)))), None);
        assert_eq!(off(order(0x72, Order::Stop)), None);
        assert_eq!(off(Command::ClearGoals { guid: 0x72 }), None);
    }

    // A contract that blips its trucks one at a time, then marks one (as
    // OilCon002's scripts are logged to), with made-up trucks: each blip and
    // the marker are kept while their truck isn't in the world, and show
    // on it once it is; only the ones up are shown.
    #[test]
    fn a_blip_and_a_marker_put_up_before_their_truck_show_once_it_is_there() {
        use m2_game::mission::{GameData, Mission};
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let run = |s: &str| m.lua().load(s).exec().unwrap();
        run(r#"
            Hud.Radar:AddObjective({ sName = "truck_4", uGuid = 0x71, nX = 0, nY = 0, nZ = 0 })
            Hud.Radar:AddObjective({ sName = "truck_14", uGuid = 0x72, nX = 0, nY = 0, nZ = 0 })
            Hud.Radar:RemoveObjective({ sName = "truck_4" })
            __h = Marker.AddBlip(0x72, "HUD_objective_action", 32, 255, 200, 0, 255, 0,
                5, 175, 32, "Test", false)"#);
        let w = m.world().borrow();
        let radar = |there: &[u32]| {
            super::radar_views(m.lua(), &w.hud.radar, |g| {
                there.contains(&g).then(|| (Vec3::X * g as f32, 0.0))
            })
        };
        let marks = |there: &[u32]| {
            super::marker_views(&w.hud, &HashMap::new(), |g| {
                there.contains(&g).then(|| (Vec3::X * g as f32, 0.0))
            })
        };
        assert!(radar(&[]).is_empty() && marks(&[]).is_empty());
        let up = radar(&[0x71, 0x72]);
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].at, Vec3::X * 0x72 as f32);
        let up = marks(&[0x71, 0x72]);
        assert_eq!(up.len(), 1);
        assert_eq!(up[0].at, Vec3::X * 0x72 as f32);
    }

    /// A marker on a tall building stands on top of it, not at its foot (a
    /// bounty's tower), from when the building's body is there, and keeps
    /// its height when the body goes.
    #[test]
    fn a_marker_stands_its_buildings_height_over_its_place() {
        use m2_game::mission::{GameData, Mission};
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let run = |s: &str| m.lua().load(s).exec().unwrap();
        run(r#"
            __tower = Marker.AddBlip(0x71, "HUD_objective_destroy", 32, 51, 204, 153, 255, 0,
                5, 175, 32)
            __man = Marker.AddBlip(0x72, "HUD_objective_destroy", 32, 51, 204, 153, 255, 2,
                5, 175, 32)"#);
        let foot = Vec3::new(20.0, -34.0, 13.0);
        let mut lifts = HashMap::new();
        let mut look = |tower: Option<f32>| {
            let w = m.world().borrow();
            let raised = super::lift_markers(&w.hud, &mut lifts, |g| tower.filter(|_| g == 0x71));
            let views = super::marker_views(&w.hud, &lifts, |_| Some((foot, 0.0)));
            let mut up: Vec<_> = views.iter().map(|v| (v.at.y - foot.y, v.lift)).collect();
            up.sort_by(|a, b| a.0.total_cmp(&b.0));
            (raised.len(), up)
        };
        let man = (2.0, 0.0);
        assert_eq!(look(None), (0, vec![(0.0, 0.0), man]), "no body yet");
        assert_eq!(
            look(Some(0.0)),
            (0, vec![(0.0, 0.0), man]),
            "nothing to go by"
        );
        assert_eq!(look(Some(60.0)), (1, vec![man, (60.0, 60.0)]));
        assert_eq!(look(None), (0, vec![man, (60.0, 60.0)]), "kept");
        run("Marker.Remove(__tower)");
        assert_eq!(look(None), (0, vec![man]));
        assert!(lifts.is_empty(), "forgotten with its marker");
    }

    // From the scripts' call to the HUD's view, through the tick: a layer's
    // prop and one of the island's own buildings raise their markers by
    // their collision, a vehicle and a person don't, nor does a building
    // whose collision isn't in yet, until it is.
    #[test]
    fn a_tick_raises_the_markers_on_buildings_alone() {
        use m2_engine::StaticKey;
        use m2_engine::world::ObjectPlacement;
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        let super::State::Running(mission) = &mut link.state else {
            panic!("the scripts run");
        };
        let mut put = |icon: &str| {
            let g = mission.spawn("Thing", [40.0, 3.0, 0.0]).unwrap();
            let add =
                format!("Marker.AddBlip({g}, '{icon}', 32, 51, 204, 153, 255, 2, 5, 175, 32)");
            mission.run(&add, "test").unwrap();
            g
        };
        let [prop, own, late, truck, _man] = ["prop", "own", "late", "truck", "man"].map(&mut put);

        let mut index = m2_engine::WorldIndex::default();
        index.objects.push(ObjectPlacement {
            entity: own,
            model: 0,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
            template: 0,
        });
        let mut world = m2_engine::World::by_hand(index).unwrap();
        let far = Vec3::new(500.0, 0.0, 500.0);
        let stand = |world: &mut m2_engine::World, key, high: f32| {
            let shape = m2_engine::CollisionShape::cuboid(Vec3::new(4.0, high / 2.0, 4.0));
            (world.physics).add_static(key, &shape, far, Quat::IDENTITY);
        };
        stand(&mut world, StaticKey::Entity(prop), 60.0);
        stand(&mut world, StaticKey::Object(0), 25.0);
        let spec = crate::npc::tests::tank(Default::default());
        let id = world
            .physics
            .add_vehicle(&spec, far.with_y(3.0) * Vec3::new(2.0, 1.0, 2.0), 0.0);
        (game.scene.vehicles).push(crate::traffic::tests::parked(spec, id, truck));
        game.scene.world = Some(world);

        let up = |link: &super::MissionLink| {
            let mut up: Vec<_> = (link.view().markers.iter())
                .map(|m| (m.icon.clone(), (m.at.y - 3.0).round(), m.lift.round()))
                .collect();
            up.sort_by(|a, b| a.0.cmp(&b.0));
            up
        };
        let is = |icon: &str, at: f32, lift: f32| (icon.to_owned(), at, lift);
        link.tick(&mut game, 0.1);
        let mut want = vec![
            is("late", 2.0, 0.0),
            is("man", 2.0, 0.0),
            is("own", 27.0, 25.0),
            is("prop", 62.0, 60.0),
            is("truck", 2.0, 0.0),
        ];
        assert_eq!(up(&link), want);

        let world = game.scene.world.as_mut().unwrap();
        stand(world, StaticKey::Entity(late), 10.0);
        link.tick(&mut game, 0.1);
        want[0] = is("late", 12.0, 10.0);
        assert_eq!(up(&link), want);
    }

    #[test]
    fn the_log_follows_each_blip() {
        use m2_game::mission::{GameData, Mission};
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let run = |s: &str| m.lua().load(s).exec().unwrap();
        run(r#"Hud.Radar:AddObjective({ sName = "truck_4", uGuid = 0x71 })"#);
        let mut log = super::BlipLog::default();
        let mut look = |there: bool| {
            let place = |_| there.then(|| ("Truck 1".to_owned(), Vec3::new(30.0, 5.0, 40.0)));
            log.look(&m.world().borrow().hud.radar, place, Vec3::ZERO, 0.5)
        };
        let lines = look(false);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].contains("0x71, which isn't in the world yet"),
            "{lines:?}"
        );
        assert!(look(false).is_empty(), "said once");
        let lines = look(true);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("now has its object") && lines[0].contains("50 m from her"));
        assert!(look(true).is_empty(), "said once");
        run(r#"Hud.Radar:RemoveObjective({ sName = "truck_4" })"#);
        assert_eq!(
            look(true),
            [r#"mission: radar blip "truck_4" on 0x71 off after 1.5 s"#]
        );
        assert!(look(true).is_empty());
    }

    /// A Retry unloads the contract's layer and loads it again: its
    /// vehicles, the wreck too, lose their guid and spot so the reload
    /// brings fresh ones; others stay as they are.
    #[test]
    fn a_layer_going_out_takes_its_vehicles_and_their_guids() {
        use crate::scene::tests::parked;
        let mut wreck = parked(None, Some(0xfa056));
        wreck.wrecked = true;
        let mut vehicles = vec![
            parked(None, Some(0x1234)),
            wreck,
            parked(Some(0xfa47a), None),
            parked(Some(0x999), Some(0x40000100)),
        ];
        let gone = super::layer_vehicles_gone(&mut vehicles, Some(1), &[0xfa056, 0xfa47a, 0x7]);
        assert_eq!(gone.count, 2);
        assert_eq!(gone.guids, vec![0xfa056, 0xfa47a]);
        assert!(gone.hers);
        assert!(gone.bodies.is_empty());
        assert_eq!(vehicles[1].guid, None);
        assert_eq!(vehicles[2].spot, None);
        // Not the layer's: untouched.
        assert_eq!(vehicles[0].guid, Some(0x1234));
        assert_eq!(vehicles[3].guid, Some(0x40000100));
        assert!(vehicles[3].spot.is_some());
        // Nor are they parked ahead of her as a vehicle of ours would be.
        assert!(!vehicles.iter().any(crate::game::parkable));
        assert!(crate::game::parkable(&parked(None, None)));
        // Its two slots are empty, for the next that load.
        assert_eq!(crate::vehicles_there(&vehicles), 2);
        // Nothing of the layer's left to take a second time.
        let again = super::layer_vehicles_gone(&mut vehicles, None, &[0xfa056, 0xfa47a]);
        assert_eq!(again, super::LayerVehiclesGone::default());
    }

    /// A vehicle the scripts made and then remove leaves an empty slot. A
    /// layer's keeps its entry, as the layer may bring it again, and so
    /// does one that only moves.
    #[test]
    fn what_the_scripts_made_and_remove_is_gone_for_good() {
        use crate::scene::tests::parked;
        let made = m2_game::api::FIRST_SPAWNED + 5;
        let after = |guid, remove, hers: bool| {
            let mut backend = m2_render::NullBackend::new();
            let scene = crate::Scene::new(&mut backend).unwrap();
            let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
            let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
            game.scene.vehicles = vec![parked(None, Some(guid))];
            let mut p = crate::player::Player::new(0.0, 0.0, 0.0, None);
            p.driving = hers.then_some(0);
            game.scene.player = Some(p);
            let c = match remove {
                true => Command::Remove(guid),
                false => Command::Move {
                    guid,
                    position: [0.0; 3],
                },
            };
            obey(&mut game, &m, &mut Fleet::default(), &c);
            let v = &game.scene.vehicles[0];
            (v.gone, v.guid)
        };
        assert_eq!(after(made, true, false), (true, None));
        assert_eq!(after(made, false, false), (false, Some(made)));
        assert_eq!(after(made, true, true), (false, Some(made)));
        assert_eq!(after(0xfa056, true, false), (false, Some(0xfa056)));
    }

    #[test]
    fn a_radio_goes_on_to_another_song_as_one_ends() {
        let hq = m2_engine::music_source::MusicSource {
            entity: 0xcc77f,
            layer: 0,
            at: Vec3::ZERO,
            playlist: 1,
            reach: 25.0,
        };
        let songs = |_| vec!["a".to_owned(), "b".to_owned(), "c".to_owned()];
        let mut radio = super::Radio {
            score: Some("score".into()),
            ..Default::default()
        };
        let mut last = radio.tune(Some(hq), songs).flatten().expect("a song");
        assert_eq!(radio.tune(Some(hq), songs), None, "it plays on");
        for _ in 0..20 {
            radio.ended = true;
            let next = radio.tune(Some(hq), songs).flatten().expect("the next");
            assert_ne!(next, last);
            last = next;
            assert_eq!(radio.tune(Some(hq), songs), None);
        }
        assert_eq!(radio.tune(None, songs), Some(Some("score".into())));
        // The score running out starts no song.
        radio.ended = true;
        assert_eq!(radio.tune(None, songs), None);
    }

    #[test]
    fn leaving_a_radio_brings_back_the_state_kept_as_it_began() {
        let hq = m2_engine::music_source::MusicSource {
            entity: 0xcc77f,
            layer: 0,
            at: Vec3::ZERO,
            playlist: 1,
            reach: 25.0,
        };
        let songs = |_| vec!["a".to_owned(), "b".to_owned()];
        let mut radio = super::Radio::default();
        // `state` is the score's as this step runs.
        let mut step = |near, asked, state: &str, score: &str| {
            radio.score = Some(score.to_owned());
            let was = radio.playing.is_some();
            let change = radio.tune(near, songs);
            let mut restored = None;
            let change = radio.keep(
                was,
                asked,
                change,
                || state.to_owned(),
                |kept| {
                    restored = Some(kept.to_owned());
                    Some(format!("mu_{kept}"))
                },
            );
            (change.flatten(), restored)
        };
        // The score drifts while the radio plays: the first state returns.
        step(Some(hq), false, "explore", "mu_explore");
        step(Some(hq), false, "none", "mu_none");
        assert_eq!(
            step(None, false, "none", "mu_none"),
            (Some("mu_explore".into()), Some("explore".into()))
        );
        // The scripts asked for another: theirs stands.
        step(Some(hq), false, "explore", "mu_explore");
        assert_eq!(
            step(None, true, "action", "mu_action"),
            (Some("mu_action".into()), None)
        );
        // The next radio keeps the state as it begins.
        step(Some(hq), false, "silence", "mu_silence");
        assert_eq!(
            step(None, false, "none", "mu_none").1,
            Some("silence".into())
        );
    }

    /// A mission whose score is declared as the scripts do, as far as the
    /// radios go: calm in `explore`, `action` above it, `source` for the
    /// radios, and a radio's playlist of one song.
    fn with_a_radio() -> (
        m2_game::mission::Mission,
        m2_engine::music_source::MusicSource,
    ) {
        let data = m2_game::mission::GameData::default();
        let mut m = m2_game::mission::Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        m.run(
            r#"
            Sound.AddFactionMusic("field")
            Sound.AddMusicState("explore", 0, 0, 0, 5, 0)
            Sound.AddMusicState("action", 0, 3, 0, 15, 0)
            Sound.AddMusicState("source", 0, 0, 0, 5, 4)
            Sound.SetActionThresholdsMusic("explore", 2, 0)
            Sound.AddMusicTransition("explore", "action", 1, 0, 0)
            Sound.AddMusicTransition("source", "action", 1, 0, 0)
            Sound.AddMusicTransition("action", "explore", 1, 0, 0)
            Sound.BindMusicCue("mu_explore", "explore")
            Sound.BindMusicCue("mu_action", "action")
            Sound.SetSourceMusic("source")
            Sound.AddSourceMusicEntryState("explore")
            Sound.AddMusicSourcePlaylist("songs", 0)
            Sound.AddCueToMusicSourcePlaylist("songs", "mu_song")
            Sound.TransitionMusic("explore")
            "#,
            "field music",
        )
        .unwrap();
        let radio = m2_engine::music_source::MusicSource {
            entity: 1,
            layer: 0,
            at: Vec3::ZERO,
            playlist: m2_assets::name_hash("songs"),
            reach: 25.0,
        };
        (m, radio)
    }

    /// Runs the score for `seconds` with `aware` on foot aware of her: what
    /// the music changed to.
    fn play_on(
        run: &mut super::ScoreRun,
        m: &mut m2_game::mission::Mission,
        near: &[m2_engine::music_source::MusicSource],
        aware: u32,
        seconds: f32,
    ) -> Vec<Option<String>> {
        let dt = 0.1;
        let mut heard = Vec::new();
        for _ in 0..(seconds / dt).round() as usize {
            let was = run.heard.clone();
            run.step(m, near, [0, 0, 0, aware], dt);
            if run.heard != was {
                heard.push(run.heard.clone());
            }
        }
        heard
    }

    // 0x82362E30: the score is in the radios' own state while one plays,
    // and as it leaves that for the combat music the radio ends.
    #[test]
    fn combat_music_starts_over_a_radio() {
        let (mut m, hq) = with_a_radio();
        let mut run = super::ScoreRun::default();
        let cue = |c: &str| Some(c.to_owned());
        let near = [hq];
        assert_eq!(
            play_on(&mut run, &mut m, &near, 0, 20.0),
            [cue("mu_explore"), cue("mu_song")]
        );
        assert_eq!(m.music_state(), "source");
        // The pause menu gives the radio its song back.
        run.pause(&mut m);
        assert_eq!(run.heard, cue("mu_song"));
        // One is enough there: the state has no thresholds of its own.
        assert_eq!(
            play_on(&mut run, &mut m, &near, 1, 10.0),
            [cue("mu_action")]
        );
        assert_eq!(m.music_state(), "action");
        // The fight over, exploring, and the radio may play again.
        assert_eq!(
            play_on(&mut run, &mut m, &near, 0, 20.0),
            [cue("mu_explore"), cue("mu_song")]
        );
        // Out of its reach the state it began over comes back.
        let left = play_on(&mut run, &mut m, &[], 0, 5.0);
        assert_eq!(left.last(), Some(&cue("mu_explore")), "{left:?}");
        assert_eq!(m.music_state(), "explore");
    }

    // 0x82363CE0: `pause` interrupts, and leaving it brings back what it
    // took over from, whatever the scripts ask for; by the link's own
    // call, which play makes. A piece that had run out does not come back.
    #[test]
    fn after_the_pause_menu_what_it_interrupted_plays_again() {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        let pause = |link: &mut super::MissionLink| {
            let mut heard = Vec::new();
            for cue in [Some("mu_shell_01".to_owned()), None] {
                link.pause_music(cue, |cue, _| heard.push(cue.map(str::to_owned)));
            }
            heard
        };
        let menu = [Some("mu_shell_01".to_owned()), None];
        assert_eq!(pause(&mut link), menu, "nothing played before");
        let (mut m, _) = with_a_radio();
        m.set_hostile_aware([0, 0, 0, 3]);
        for _ in 0..100 {
            m.tick(0.1);
        }
        assert_eq!(m.music_state(), "action");
        link.state = super::State::Running(Box::new(m));
        let [tune, none] = menu;
        let action = Some("mu_action".to_owned());
        assert_eq!(pause(&mut link), [tune.clone(), none.clone(), action]);
        link.music_ended();
        assert_eq!(pause(&mut link), [tune, none], "it had run out");
    }

    // The score is told of those `People::aware_of_her` counts: not of one
    // alert to another army's man, whom the count of all alert took in.
    #[test]
    fn the_score_hears_of_those_aware_of_her() {
        use m2_game::music_machine::group;
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        let mut n = crate::npc::tests::alert_soldier();
        n.foe_at = Some(Vec3::Z);
        game.scene.people.npcs.push(n);
        let told = |link: &super::MissionLink| {
            let super::State::Running(m) = &link.state else {
                panic!("the scripts run");
            };
            m.world().borrow().music.aware[group(0)]
        };
        link.tick(&mut game, 0.1);
        assert_eq!(told(&link), 0, "on to another");
        game.scene.people.npcs[0].senses_her_for_test();
        link.tick(&mut game, 0.1);
        assert_eq!(told(&link), 1);
    }

    #[test]
    fn a_radio_is_heard_after_a_second_and_a_half_in_its_reach() {
        let at = |entity, x| m2_engine::music_source::MusicSource {
            entity,
            layer: 0,
            at: Vec3::new(x, 0.0, 0.0),
            playlist: 1,
            reach: 25.0,
        };
        let (a, b) = (at(1, 0.0), at(2, 30.0));
        let songs = |_| vec!["song".to_owned()];
        let mut radio = super::Radio::default();
        let mut step = |near: &[_], x: f32, n: usize| {
            (0..n)
                .filter_map(|_| {
                    let s = radio.settle(near, Vec3::new(x, 0.0, 0.0), 0.5);
                    radio.tune(s, songs)
                })
                .collect::<Vec<_>>()
        };
        let song = Some("song".to_owned());
        // In reach for three half seconds after the first frame there.
        assert_eq!(step(&[a], 1.0, 3), []);
        assert_eq!(step(&[a], 1.0, 1), [song]);
        // Nearer the other, she still hears the first.
        assert_eq!(step(&[a, b], 20.0, 9), []);
        // A short step out does not end it; staying out does.
        assert_eq!(step(&[], 60.0, 2), []);
        assert_eq!(step(&[a], 1.0, 9), []);
        assert_eq!(step(&[], 60.0, 3), []);
        assert_eq!(step(&[], 60.0, 1), [None]);
    }

    #[test]
    fn a_radio_never_plays_its_last_song_twice() {
        let mut last = None;
        let mut seen = [0usize; 3];
        for r in 0..300u32 {
            let k = super::draw_song(3, last, r.wrapping_mul(2654435761) >> 7);
            assert_ne!(Some(k), last);
            seen[k] += 1;
            last = Some(k);
        }
        assert!(seen.iter().all(|&n| n > 50), "{seen:?}");
        assert_eq!(super::draw_song(1, Some(0), 7), 0, "one song repeats");
    }

    #[test]
    fn a_cinematic_line_moves_only_its_face_animation() {
        assert!(super::line_flaps(false));
        assert!(!super::line_flaps(true));
    }

    #[test]
    fn the_hero_s_face_sets_go_on_her_own_template_s_rig() {
        use super::{Hero, PLAYER, face_template};
        // The hero is no script object: her face sets and lines go to
        // her template, which names her rig.
        assert_eq!(
            face_template(None, PLAYER, Hero::Jennifer).as_deref(),
            Some("Jen")
        );
        assert_eq!(
            face_template(None, PLAYER, Hero::Mattias).as_deref(),
            Some("mattias")
        );
        // Anyone else's is their object's; one not in play has none.
        let fiona = Some("Fiona".to_owned());
        assert_eq!(
            face_template(fiona, 0x1234, Hero::Chris).as_deref(),
            Some("Fiona")
        );
        assert_eq!(face_template(None, 0x1234, Hero::Chris), None);
    }

    #[test]
    fn a_label_only_destroy_hunts_the_nearest_living_carriers() {
        use m2_math::glam::Vec3;

        let vz = [m2_assets::name_hash("VZ")];
        let pmc = [m2_assets::name_hash("PMC")];
        let objs: Vec<(u32, Vec3, bool, &[u32])> = vec![
            (10, Vec3::new(50.0, 0.0, 0.0), true, &vz),
            (11, Vec3::new(20.0, 0.0, 0.0), true, &vz),
            (12, Vec3::new(5.0, 0.0, 0.0), false, &vz),
            (13, Vec3::new(3.0, 0.0, 0.0), true, &pmc),
            (14, Vec3::new(900.0, 0.0, 0.0), true, &vz),
        ];
        let got = super::hunt_order(objs.iter().copied(), &vz, Vec3::ZERO);
        assert_eq!(got, vec![11, 10]);
        let many: Vec<(u32, Vec3, bool, &[u32])> = (0..20)
            .map(|i| (i, Vec3::new(i as f32, 0.0, 0.0), true, &vz[..]))
            .collect();
        assert_eq!(
            super::hunt_order(many.into_iter(), &vz, Vec3::ZERO),
            (0..super::HUNT_MOST as u32).collect::<Vec<_>>()
        );
    }

    // `Vehicle.SetTurretYaw` / `SetTurretPitch` (0x82347E00, 0x82347D20
    // -> 0x82275CD8): the named turret's target, radians as given.
    #[test]
    fn the_scripts_turn_a_turret_by_its_name() {
        use m2_engine::vehicle::Aimer;
        use m2_engine::{Physics, seats::TurretRecord};
        let mut spec = crate::npc::tests::tank(m2_engine::tuning::VehicleTuning {
            turret: Some(m2_engine::tuning::TurretTuning {
                main: true,
                yaw_speed: 1.0,
                yaw_accel: 1.0,
                pitch: (-0.2, 0.5),
                pitch_speed: 1.0,
                pitch_accel: 1.0,
                yaw: None,
            }),
            ..Default::default()
        });
        let cupola = m2_assets::name_hash("cupola");
        spec.aimers = vec![Aimer {
            record: TurretRecord {
                name: cupola,
                bone_yaw: None,
                bone_pitch: None,
                yaw: (-1.0, 1.0),
                yaw_speed: 1.0,
                pitch: (-0.2, 0.5),
                pitch_speed: 1.0,
            },
            yaw_nodes: Vec::new(),
            pitch_nodes: Vec::new(),
            yaw_pivot: None,
            pitch_pivot: None,
        }];
        let mut physics = Physics::new();
        let id = physics.add_vehicle(&spec, Vec3::ZERO, 0.0);
        let mut v = crate::scene::ParkedVehicle {
            spec,
            model: crate::npc::tests::empty_model(),
            id: Some(id),
            wrecked: false,
            guid: Some(77),
            spot: None,
            crew: Vec::new(),
            turret: 0.0,
            hijack_nodes: Vec::new(),
            door_turns: Vec::new(),
            gun: 0.0,
            aims: Vec::new(),
            rolled: 0.0,
            fake_wheels: None,
            fired: 0,
            mg_fired: 0,
            mount_fired: Vec::new(),
            damage: 0.0,
            hit: 0.0,
            parts: None,
            loose: Vec::new(),
            debris_thrown: false,
            gone: false,
        };
        let main = m2_assets::name_hash("main_turret");
        set_turret(&mut v, Some(&mut physics), main, 1.2, true);
        assert!((v.turret - 1.2).abs() < 1e-5, "{}", v.turret);
        set_turret(&mut v, Some(&mut physics), main, 0.3, false);
        assert!((v.gun - 0.3).abs() < 1e-5, "{}", v.gun);
        set_turret(&mut v, Some(&mut physics), cupola, -0.5, true);
        set_turret(&mut v, Some(&mut physics), cupola, 0.25, false);
        assert_eq!(v.aims, vec![(-0.5, 0.25)]);
        // A name it has no turret of: nothing.
        set_turret(
            &mut v,
            Some(&mut physics),
            m2_assets::name_hash("x"),
            2.0,
            true,
        );
        assert!((v.turret - 1.2).abs() < 1e-5, "{}", v.turret);
        assert_eq!(v.aims, vec![(-0.5, 0.25)]);
    }

    // Playtest: while the scripts are still being read the screen stays
    // black (she would be seen swimming off the start before the
    // opening's movie); once they run, theirs is the fade.
    #[test]
    fn the_screen_is_black_until_the_scripts_run() {
        let nowhere = std::env::temp_dir().join("m2-alpha-no-install");
        let install = m2_engine::Install {
            root: nowhere.clone(),
            data: nowhere,
        };
        let link = super::MissionLink::start(&install, Vec::new());
        let view = link.view();
        assert_eq!(view.black, 1.0);
        assert!(view.status.is_some());
    }

    /// Stands in for `MrxPlayer`: the joined callback sets the watch on
    /// her death (`OnPlayerJoined`), which cancels the contract and puts
    /// up its fanfare (`PlayerDied` -> `mission:Cancel()`). Continue takes
    /// her to the sickbay's revive, Retry loads the retry save.
    const SYNTHETIC_MRX_PLAYER: &str = r#"
        function join_her()
            Player.SetPlayerJoinedCallback(function()
                Event.Create(Event.ObjectDeath, { Player.GetCharacter(1) }, function()
                    Pg.ContractCancelled()
                    __m2_hud_callbacks = { [1] = { sType = "contract", fCallback = function(cont)
                        if cont then
                            Object.Revive(Player.GetCharacter(1))
                        else
                            Pg.LoadGame("retry")
                        end
                    end } }
                    __m2_fanfare = 1
                end, {})
            end)
        end
    "#;

    fn test_game() -> crate::game::Game {
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        crate::game::Game::new(
            scene,
            crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
        )
    }

    /// The alpha's link as it is made (no switch asked for), started with
    /// no game files and the stand-in's scripts. A new game's `MrxPlayer`
    /// registers in the bootstrap's `Init`; a save's here only in its
    /// `LoadSingleton`, so the join is the one inside the scripts' start.
    fn linked(game: &mut crate::game::Game, load: bool) -> super::MissionLink {
        linked_with(game, load, "")
    }

    /// [`linked`], with `more` run in the bootstrap's `Init`.
    fn linked_with(game: &mut crate::game::Game, load: bool, more: &str) -> super::MissionLink {
        let save = load.then(|| crate::save::SaveGame {
            version: 0,
            hero: None,
            pmc: None,
            scripts: Some("{}".into()),
            info: Default::default(),
        });
        linked_from(game, save, more, "", m2_game::mission::GameData::default())
    }

    /// [`linked_with`], from `save` and `data`, with `scripts` run once the
    /// bootstrap is there.
    fn linked_from(
        game: &mut crate::game::Game,
        save: Option<crate::save::SaveGame>,
        more: &str,
        scripts: &str,
        data: m2_game::mission::GameData,
    ) -> super::MissionLink {
        let install = m2_engine::Install {
            root: "nowhere".into(),
            data: "nowhere".into(),
        };
        let (init, on_load) = if save.is_some() {
            ("", "join_her()")
        } else {
            ("join_her()", "")
        };
        let bootstrap = format!(
            "{SYNTHETIC_MRX_PLAYER}
             Scripts = Scripts or {{}}
             Scripts['{:08x}'] = {{
                 Init = function() {init} {more} end,
                 LoadSingleton = function()
                     {on_load}
                     Object.SetHealth(Player.GetCharacter(1), 60)
                 end,
             }}
             {scripts}",
            m2_game::mission::BOOTSTRAP
        );
        let mut link =
            super::MissionLink::start(&install, vec![("stand-in".to_owned(), bootstrap)]);
        if let Some(save) = save {
            assert!(link.set_save(save));
        }
        link.begin(data, game);
        // The join inside the scripts' start, not a later tick's.
        let super::State::Running(mission) = &link.state else {
            panic!("the scripts run");
        };
        assert!(mission.player_joined());
        link
    }

    // The scripts load the pilots' voice banks as they start, before the
    // first tick: those requests were dropped (play test of 2026-12-24,
    // Ewan silent on support deliveries).
    #[test]
    fn the_voice_banks_the_scripts_load_at_start_reach_the_sound() {
        let mut game = test_game();
        let mut link = linked_with(
            &mut game,
            false,
            r#"Sound.LoadBankWithCallback("vo_Ewan.english", "soundbank", nil)
               Sound.LoadBankWithCallback("vo_Misha.english", "soundbank", nil)"#,
        );
        assert_eq!(
            link.take_voice_banks(),
            [
                ("vo_Ewan.english".to_owned(), true),
                ("vo_Misha.english".to_owned(), true)
            ]
        );
    }

    // The scripts put a VZ gunner and the hostage in a vehicle she then
    // takes: he gets out as any foe does, known to the scripts; the hostage
    // and their driver (the hijack's to deal with) don't.
    #[test]
    fn a_foe_the_scripts_seated_gets_out_of_a_vehicle_she_takes() {
        let mut game = test_game();
        let hostile = ["Vza"].into_iter().collect();
        game.scene.people.set_hostile(hostile);
        let data = m2_game::mission::GameData::default();
        let mut mission = super::Mission::new(data, "Jennifer", [0.0; 3]).unwrap();
        let mut fleet = super::Fleet::default();
        let car = mission.spawn("Truck", [0.0; 3]).unwrap();
        let seat = |name: &str, driver, gunner| {
            let params = m2_game::vehicle_seats::SeatParams {
                driver,
                gunner,
                ..Default::default()
            };
            (crate::hijack::seat_hash(name), params, false, vec![])
        };
        let seats = [
            seat("seat_driver", true, false),
            seat("47c8bcd3", false, true),
            seat("seat_front_right", false, false),
            seat("seat_rear_left", false, false),
        ];
        mission.world().borrow_mut().seats.add(car, seats);
        let mut v = crate::hijack::tests::truck(car, &[("seat_driver", "VZ Soldier")]);
        let mut seated = Vec::new();
        for (who, kind, seat) in [
            ("VZ Soldier", "d", "seat_driver"),
            ("VZ Heavy", "g", "47c8bcd3"),
            ("OC Executive", "p", "seat_front_right"),
        ] {
            let g = mission.spawn(who, [0.0; 3]).unwrap();
            let enter = format!("Vehicle.Enter({car}, {g}, {kind:?})");
            mission.run(&enter, "test").unwrap();
            assert_eq!(mission.world().borrow().vehicle_of(g), Some(car), "{who}");
            let seat_name = crate::hijack::seat_hash(seat);
            let at = (car, super::Seated::Seat(seat_name));
            fleet.passengers.insert(g, at);
            if kind != "d" {
                v.crew.push((seat.into(), who.into()));
            }
            seated.push(g);
        }
        // One aboard a vehicle that wasn't in yet: his seat isn't known.
        let unseen = mission.spawn("VZ Officer", [0.0; 3]).unwrap();
        let enter = format!("Vehicle.Enter({car}, {unseen}, \"p\")");
        mission.run(&enter, "test").unwrap();
        let at = (car, super::Seated::Passenger(0));
        fleet.passengers.insert(unseen, at);
        game.scene.vehicles.push(v);
        game.script_seats = fleet.script_seats();
        assert_eq!(game.script_seats.len(), 3);

        game.foes_get_out(0);
        assert_eq!(game.scene.vehicles[0].crew.len(), 3, "left to the mission");
        super::scripts_foes_get_out(&mut game, &mut mission, &mut fleet);
        let crew: Vec<&str> = (game.scene.vehicles[0].crew.iter())
            .map(|c| c.1.as_str())
            .collect();
        assert_eq!(crew, ["VZ Soldier", "OC Executive"]);
        let aboard = |g: u32| mission.world().borrow().vehicle_of(g) == Some(car);
        assert_eq!(
            seated.iter().map(|&g| aboard(g)).collect::<Vec<_>>(),
            [true, false, true]
        );
        assert!(!aboard(unseen));
        // Once for each vehicle taken: they may be seated in it again.
        assert!(game.taken.is_none());
    }

    /// A boat of the scripts' own (a helicopter if `flies`), not in play
    /// yet, whose template has a driver, a gunner and one more for a crew.
    /// The scripts know a driver's and a gunner's seat of it, or none if
    /// not `seated`.
    fn boat_to_come(seated: bool, flies: bool) -> (crate::game::Game, super::Mission, u32) {
        use m2_engine::WorldIndex;
        use m2_engine::world::{TemplateInfo, VehicleKind};
        let (gun, roof) = ("seat_gunner", "seat_commander");
        let hash = crate::hijack::seat_hash;
        let kind = if flies {
            VehicleKind::Helicopter
        } else {
            VehicleKind::Boat
        };
        // The boat's template seats a driver, a gunner and one more.
        let mut index = WorldIndex::default();
        let db = &mut index.template_db;
        for (id, name, vehicle) in [
            (0x8000_0001, "a boat (full)", Some(kind)),
            (0x8000_0002, "vz soldier", None),
        ] {
            let info = TemplateInfo {
                model: Some(1),
                vehicle,
                engine: None,
                person: vehicle.is_none(),
                human: vehicle.is_none(),
            };
            db.by_name.insert(name.into(), info);
            db.names.insert(id, name.into());
        }
        let riders = ["seat_driver", gun, roof].map(|s| (hash(s), 0x8000_0002));
        db.population.riders.insert(0x8000_0001, riders.to_vec());
        let mut game = test_game();
        game.scene.world = Some(m2_engine::World::by_hand(index).unwrap());

        let data = m2_game::mission::GameData::default();
        let mut mission = super::Mission::new(data, "Jennifer", [0.0; 3]).unwrap();
        let boat = mission.spawn("A Boat (Full)", [0.0; 3]).unwrap();
        let seat = |name: &str, driver, gunner| {
            let params = m2_game::vehicle_seats::SeatParams {
                driver,
                gunner,
                ..Default::default()
            };
            (hash(name), params, false, vec![])
        };
        let seats = [seat("seat_driver", true, false), seat(gun, false, true)];
        let seats = seats.into_iter().filter(|_| seated);
        mission.world().borrow_mut().seats.add(boat, seats);
        (game, mission, boat)
    }

    /// The scripts make a `who` and seat them in `boat` in a seat of `kind`.
    fn enters(
        (game, mission, boat): &mut (crate::game::Game, super::Mission, u32),
        fleet: &mut super::Fleet,
        who: &str,
        kind: &str,
    ) -> (u32, super::Seated) {
        let g = mission.spawn(who, [0.0; 3]).unwrap();
        let run = format!("Vehicle.Enter({boat}, {g}, {kind:?}, true)");
        mission.run(&run, "test").unwrap();
        obeyed(game, mission, fleet);
        (g, fleet.passengers[&g].1)
    }

    /// Those the scripts seated since are, as in the game.
    fn obeyed(
        game: &mut crate::game::Game,
        mission: &mut super::Mission,
        fleet: &mut super::Fleet,
    ) {
        let commands = mission.take_commands();
        for c in commands {
            if matches!(c, m2_game::api::Command::EnterVehicle { .. }) {
                super::obey(game, mission, fleet, &c);
            }
        }
    }

    /// Who waits for `boat` in which seat.
    fn waiting(game: &crate::game::Game, boat: u32) -> Vec<(u32, String)> {
        let riders = game.scene.boarded.get(&boat).into_iter().flatten();
        let named = |r: &crate::scene::Boarded| {
            Some((crate::hijack::seat_hash(&r.0), r.1.as_ref()?.to_lowercase()))
        };
        riders.filter_map(named).collect()
    }

    /// The scripts seat a gunner, then a driver, in a vehicle not in play
    /// yet: each has their own seat as it comes in, and the rest of its
    /// template's crew keep theirs (360 0x822A03F8 puts out only who sits
    /// in that seat). One who leaves before then isn't in it.
    #[test]
    fn those_seated_before_a_vehicle_is_in_play_join_its_crew() {
        let (gun, roof) = ("seat_gunner", "seat_commander");
        let hash = crate::hijack::seat_hash;
        let mut made = boat_to_come(true, false);
        let boat = made.2;
        let mut fleet = super::Fleet::default();
        let crew = |game: &mut crate::game::Game| {
            let mut crew = game.scene.mission_crew(boat, "A Boat (Full)");
            crew.sort();
            let named = crew.iter().map(|(s, w)| (hash(s), w.to_lowercase()));
            named.collect::<Vec<_>>()
        };
        let want = |driver: &str, gunner: &str| {
            [(roof, "vz soldier"), ("seat_driver", driver), (gun, gunner)]
                .map(|(s, w)| (hash(s), w.to_owned()))
                .to_vec()
        };

        let (_, at) = enters(&mut made, &mut fleet, "VZ Heavy", "g");
        assert_eq!(at, super::Seated::Seat(hash(gun)));
        assert_eq!(crew(&mut made.0), want("vz soldier", "vz heavy"));
        let (_, at) = enters(&mut made, &mut fleet, "VZ Officer", "d");
        assert_eq!(at, super::Seated::Seat(hash("seat_driver")));
        assert_eq!(crew(&mut made.0), want("vz officer", "vz soldier"));
        // Another, whose gunner gets out again before it is in.
        let mut made = boat_to_come(true, false);
        assert_eq!(made.2, boat);
        let mut fleet = super::Fleet::default();
        let (g, at) = enters(&mut made, &mut fleet, "VZ Heavy", "g");
        assert_eq!(at, super::Seated::Seat(hash(gun)));
        super::off_crew(&mut made.0, &mut fleet, g);
        let empty = want("vz soldier", "")[..2].to_vec();
        assert_eq!(crew(&mut made.0), empty, "nobody has his seat");
    }

    /// In a helicopter not in play yet a driver too takes only his own seat
    /// (0x822A03F8): the template's gunners stay. Its passengers and
    /// gunners are not drawn as its crew.
    #[test]
    fn a_driver_joins_the_crew_of_a_helicopter_to_come() {
        let mut made = boat_to_come(true, true);
        let boat = made.2;
        let mut fleet = super::Fleet::default();
        let (_, at) = enters(&mut made, &mut fleet, "VZ Heavy", "g");
        assert!(matches!(at, super::Seated::Passenger(_)), "{at:?}");
        enters(&mut made, &mut fleet, "VZ Officer", "d");
        let crew = made.0.scene.mission_crew(boat, "A Boat (Full)");
        let hash = crate::hijack::seat_hash;
        let mut crew: Vec<_> = (crew.iter())
            .map(|(s, w)| (hash(s), w.to_lowercase()))
            .collect();
        let mut want = [
            ("seat_driver", "vz officer"),
            ("seat_gunner", "vz soldier"),
            ("seat_commander", "vz soldier"),
        ]
        .map(|(s, w)| (hash(s), w.to_owned()));
        crew.sort();
        want.sort();
        assert_eq!(crew, want);
    }

    /// One without a seat of their own gets out of a vehicle not in play
    /// yet, full or of no known seats: whoever waits for its driver's seat
    /// waits on. Its driver, whose seat isn't known either, does leave it.
    #[test]
    fn a_rider_without_a_seat_leaves_the_waiting_driver_his() {
        for seated in [true, false] {
            let mut made = boat_to_come(seated, false);
            let boat = made.2;
            let mut fleet = super::Fleet::default();
            let (driver, _) = enters(&mut made, &mut fleet, "VZ Officer", "d");
            if seated {
                enters(&mut made, &mut fleet, "VZ Heavy", "g");
            }
            let all = waiting(&made.0, boat);
            assert_eq!(all.len(), 1 + usize::from(seated));
            let (rider, at) = enters(&mut made, &mut fleet, "VZ Soldier", "p");
            assert!(matches!(at, super::Seated::Passenger(_)), "{at:?}");
            let (game, mission, _) = &mut made;
            super::bring_out(game, mission, &mut fleet, rider);
            assert_eq!(waiting(game, boat), all, "seats known: {seated}");
            super::bring_out(game, mission, &mut fleet, driver);
            assert_eq!(waiting(game, boat), all[1..], "seats known: {seated}");
        }
    }

    /// One put in another seat leaves their own (0x822A03F8 calls 0x822A1280
    /// on them): of a vehicle to come, of one in play, and of another vehicle.
    #[test]
    fn one_who_changes_seats_is_not_left_in_the_old_one() {
        let (driver, gun) = (
            m2_assets::name_hash("seat_driver"),
            m2_assets::name_hash("seat_gunner"),
        );
        let mut made = boat_to_come(true, false);
        let boat = made.2;
        let mut fleet = super::Fleet::default();
        let other = made.1.spawn("A Boat (Full)", [9.0; 3]).unwrap();
        let (g, _) = enters(&mut made, &mut fleet, "VZ Heavy", "g");
        assert_eq!(waiting(&made.0, boat), [(gun, "vz heavy".to_owned())]);
        let (game, mission, _) = &mut made;
        let mut moves = |game: &mut crate::game::Game, to: u32, kind: &str| {
            let run = format!("Vehicle.Enter({to}, {g}, {kind:?}, true)");
            mission.run(&run, "test").unwrap();
            obeyed(game, mission, &mut fleet);
        };
        moves(game, boat, "d");
        assert_eq!(waiting(game, boat), [(driver, "vz heavy".to_owned())]);

        // In play: only the crew as it is.
        let truck = crate::hijack::tests::truck(boat, &[("seat_driver", "VZ Heavy")]);
        game.scene.boarded.clear();
        game.scene.vehicles.push(truck);
        let crew = |game: &crate::game::Game| -> Vec<u32> {
            let crew = game.scene.vehicles[0].crew.iter();
            crew.map(|c| crate::hijack::seat_hash(&c.0)).collect()
        };
        moves(game, boat, "g");
        assert_eq!(crew(game), [gun]);
        assert!(game.scene.boarded.is_empty(), "none waits for it");
        // Into another.
        moves(game, other, "d");
        assert!(crew(game).is_empty());
        assert_eq!(waiting(game, other), [(driver, "vz heavy".to_owned())]);
    }

    /// A template's own rider, whom the scripts never seated, leaves his seat
    /// too as they put him in another.
    #[test]
    fn a_crews_own_rider_changes_seats() {
        let (mut game, mut mission, boat) = boat_to_come(true, false);
        let gun = m2_assets::name_hash("seat_gunner");
        let mut fleet = super::Fleet::default();
        let own = 0x4321;
        let mut o = m2_game::api::Object::new("VZ Soldier", [0.0; 3]);
        *o.vehicle = Some(boat);
        o.comes_in_seat = Some(gun);
        mission.world().borrow_mut().insert(own, o);
        let run = format!("Vehicle.Enter({boat}, {own}, 'd', true)");
        mission.run(&run, "test").unwrap();
        obeyed(&mut game, &mut mission, &mut fleet);
        let crew = game.scene.mission_crew(boat, "A Boat (Full)");
        assert_eq!(crew.len(), 2);
        assert!(!crew.iter().any(|c| crate::hijack::seat_hash(&c.0) == gun));
    }

    /// Two drivers in turn, the boat's seats known or not: the first gets out
    /// and the second stays; the second gets out and neither is its driver.
    #[test]
    fn a_driver_put_out_of_his_seat_does_not_take_it_with_him() {
        for (seated, first) in [(true, true), (true, false), (false, true), (false, false)] {
            let mut made = boat_to_come(seated, false);
            let boat = made.2;
            let mut fleet = super::Fleet::default();
            let (a, _) = enters(&mut made, &mut fleet, "VZ Officer", "d");
            let (b, _) = enters(&mut made, &mut fleet, "VZ Heavy", "d");
            let theirs = waiting(&made.0, boat);
            let driver = m2_assets::name_hash("seat_driver");
            assert_eq!(theirs, [(driver, "vz heavy".to_owned())]);
            let (game, mission, _) = &mut made;
            if first {
                super::bring_out(game, mission, &mut fleet, a);
                assert_eq!(waiting(game, boat), theirs, "seats known: {seated}");
            }
            super::bring_out(game, mission, &mut fleet, b);
            assert_eq!(waiting(game, boat), [], "seats known: {seated}");
        }
    }

    // A cancel of the scripts' own, she alive, is no death's; nor is one
    // after she was revived from a death that cancelled nothing.
    #[test]
    fn a_cancel_while_she_lives_is_not_her_deaths() {
        for died_before in [false, true] {
            let mut game = test_game();
            let mut link = linked(&mut game, false);
            link.tick(&mut game, 0.1);
            link.death_heard = died_before;
            assert_eq!(game.combat.down, 0.0);
            run_script(&mut link, "Pg.ContractCancelled()");
            link.tick(&mut game, 0.1);
            assert_eq!(link.contracts_cancelled(), 1);
            assert_eq!(link.cancelled_by_death(), 0, "died before: {died_before}");
        }
    }

    /// Stands in for `MrxGui`'s fade of her own screen and for the hero
    /// module: `to(seconds, alpha)` fades, and her death ends the red and a
    /// heartbeat at once, and is counted.
    const RED: &str = r#"
        local G = _GuiInternal
        red = G.CreateImageWidget()
        G.SetWidgetFullscreen(red, true)
        G.SetWidgetColor(red, 255, 0, 0, 0)
        G.ActivateWidget(red, true)
        MrxGuiBase = { WidgetIdIndex = { [red] = { BasicData = {
            name = "Fullscreen Fade Effect Widget", uOwnerGuid = 1 } } } }
        function to(seconds, alpha)
            local k = -4096
            G.InterpolateWidget(red, seconds, k, k, k, k, k, k, k, alpha)
        end
        deaths = 0
        Hero = { OnDeath = function(her)
            if not Object.IsPlayerControlled(her) then return end
            deaths = deaths + 1
            to(0, 0)
            Sound.StopSound(0, "made_up_beat")
        end }
    "#;

    /// How strong the red over her screen is, of 255.
    fn red_level(link: &super::MissionLink) -> f32 {
        link.view().cover.map_or(0.0, |c| c[3] * 255.0)
    }

    /// The red of her survival mode, from the scripts' widget to the HUD's
    /// view: in over 0.3 s, held, out over 3 s, a step late at most and
    /// moving each frame.
    #[test]
    fn the_scripts_red_reaches_the_hud_in_their_time() {
        const DT: f32 = 1.0 / 60.0;
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        run_script(&mut link, RED);
        // The levels of the next `seconds`, a frame each.
        let mut play = |link: &mut super::MissionLink, seconds: f32| -> Vec<f32> {
            (0..(seconds / DT).round() as u32)
                .map(|_| {
                    link.tick(&mut game, DT);
                    red_level(link)
                })
                .collect()
        };
        assert!(play(&mut link, 0.5).iter().all(|&a| a == 0.0));
        run_script(&mut link, "to(0.3, 100)");
        let up = play(&mut link, 3.0);
        let full = up.iter().position(|&a| a > 99.5).unwrap() as f32 * DT;
        assert!((0.28..=0.52).contains(&full), "{full}");
        assert!(up[(0.55 / DT) as usize..].iter().all(|&a| a > 99.5));
        run_script(&mut link, "to(3, 0)");
        let out = play(&mut link, 3.5);
        let gone = out.iter().position(|&a| a == 0.0).unwrap() as f32 * DT;
        assert!((2.95..=3.25).contains(&gone), "{gone}");
        let fading = &out[(0.3 / DT) as usize..(2.7 / DT) as usize];
        assert!(fading.windows(2).all(|w| w[1] < w[0]), "{fading:?}");
    }

    /// Her death ends the red while she still lies there, and her
    /// heartbeat with it: the scripts' own `OnDeath` is told as she dies,
    /// once, not as she is stood up again.
    #[test]
    fn her_death_ends_the_scripts_red_at_once() {
        for stood_up_by_the_scripts in [true, false] {
            let mut game = test_game();
            let mut link = linked(&mut game, false);
            run_script(&mut link, RED);
            run_script(&mut link, "to(0, 100)");
            for _ in 0..3 {
                link.tick(&mut game, 0.1);
            }
            assert!(red_level(&link) > 99.5);
            link.take_sounds();
            die(&mut link, &mut game);
            assert!(game.combat.down > 0.0, "still down");
            assert_eq!(red_level(&link), 0.0);
            assert_eq!(link.take_sounds(), [("made_up_beat".to_owned(), true)]);
            if stood_up_by_the_scripts {
                run_script(&mut link, "Object.Revive(Player.GetCharacter(1))");
                link.tick(&mut game, 0.1);
                assert!(game.combat.revive_hp.is_some());
            } else {
                // As the alpha stands her up ([`crate::combat`]).
                game.combat.down = 0.0;
                game.combat.hp = 100.0;
                game.combat.revived = true;
            }
            for _ in 0..3 {
                link.tick(&mut game, 0.1);
            }
            let told: i64 = lua_of(&link).load("return deaths").eval().unwrap();
            assert_eq!(told, 1);
        }
    }

    /// A retry loads in place, in the same scripts: the red up then goes
    /// as their load ends her survival mode, over 0.1 s (from the 360's
    /// script b4420059). A save loaded starts everything anew.
    #[test]
    fn a_retry_load_ends_the_scripts_red() {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        run_script(&mut link, RED);
        run_script(
            &mut link,
            r#"for _, s in pairs(Scripts) do
                   local load = s.LoadSingleton
                   if load then s.LoadSingleton = function(...) load(...) to(0.1, 0) end end
               end
               to(0, 100)"#,
        );
        let super::State::Running(mission) = &mut link.state else {
            panic!("the scripts run");
        };
        mission.world().borrow_mut().retry_save = Some("{}".into());
        for _ in 0..3 {
            link.tick(&mut game, 0.1);
        }
        assert!(red_level(&link) > 99.5);
        run_script(&mut link, r#"Pg.LoadGame("retry")"#);
        for _ in 0..5 {
            link.tick(&mut game, 0.1);
        }
        assert_eq!(red_level(&link), 0.0);
    }

    // The 360's minimap steps its blips' animations every frame. Stepped
    // with the scripts, ten times a second, a truck's fade between 0.1 and
    // 0.5 at 4 a second had only those two values, and a round took longer.
    #[test]
    fn a_blips_fade_moves_each_frame_between_the_scripts_steps() {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        run_script(
            &mut link,
            r#"Hud.Radar:AddObjective({ sName = "van", nX = 0, nY = 0, nZ = 0 })
               Hud.Radar:AnimateObjectiveAlpha({ sName = "van", nDuration = 30,
                   nMinAlpha = 0.1, nMaxAlpha = 0.5, nSpeed = 4 })"#,
        );
        let alphas: Vec<u8> = (0..60)
            .map(|_| {
                link.tick(&mut game, 1.0 / 60.0);
                link.view().radar[0].colour[3]
            })
            .collect();
        let held = alphas.windows(3).filter(|w| w[0] == w[1] && w[1] == w[2]);
        assert_eq!(held.count(), 0, "{alphas:?}");
        // From the most to the least and back in about 0.23 s.
        let lows = alphas.windows(2).filter(|w| w[0] > 40 && w[1] <= 40);
        assert!((4..=5).contains(&lows.count()), "{alphas:?}");
    }

    /// Runs `code` in the link's scripts, as in play.
    fn run_script(link: &mut super::MissionLink, code: &str) {
        let super::State::Running(mission) = &mut link.state else {
            panic!("the scripts run");
        };
        mission.run(code, "test").unwrap();
    }

    /// A hijack's script as the Mi35's asks its buttons through
    /// `MrxActionHijack`: each shown as its press is asked, hidden on
    /// success, failed on anything else.
    const SYNTHETIC_RIDE_HIJACK: &str = r#"
        MrxGuiManager = { ToggleHud = function() end }
        MrxGuiHudActionHijack = { ShowButton = function() end, HideButton = function() end,
            ShowFail = function() end }
        local function ask(her, buttons, i)
            if not buttons[i] then
                MrxGuiManager.ToggleHud(her, true)
                return
            end
            Event.Create(Event.Minigame, { her, 2.5, "press", buttons[i] }, function(status)
                if status == "success" then
                    MrxGuiHudActionHijack.HideButton(her)
                    ask(her, buttons, i + 1)
                else
                    MrxGuiHudActionHijack.ShowFail(her)
                end
            end, {})
            MrxGuiHudActionHijack.ShowButton(her, buttons[i], 2.5, 0.2)
        end
        Scripts["000000aa"] = { StartHijack = function(her)
            MrxGuiManager.ToggleHud(her, false, "hijack")
            Human.SetState(her, "InVehicle", "ActionHijackHijackerA")
            Event.Create(Event.HumanActionComplete, { her }, function()
                ask(her, { Controller.RPad_Right, Controller.LStick_Left, Controller.RPad_Down }, 1)
            end, {})
            return true
        end }
    "#;

    // The buttons PmcCon004's Mi35 asks for reach the HUD's own module as
    // the script shows them and go as it hides them, and the keys pressed
    // for them reach the script, past the ordinary hijacks' host.
    #[test]
    fn a_scripts_hijack_shows_its_buttons_and_hears_her_keys() {
        use crate::input::Action;
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        run_script(&mut link, SYNTHETIC_RIDE_HIJACK);
        link.tick(&mut game, 0.1);
        let nowhere = m2_engine::Install {
            root: "nowhere".into(),
            data: "nowhere".into(),
        };
        let mut hijacks = crate::hijack::Hijacks::start(&nowhere, None);
        let hud = mlua::Lua::new();
        hud.load(
            "MrxGuiHudActionHijack = {
                ShowButton = function(p, button, seconds) up = button; time = seconds end,
                HideButton = function() up = nil end,
                ShowFail = function() up = nil; failed = true end }",
        )
        .exec()
        .unwrap();
        // What the HUD has up once it took the scripts' calls.
        let up = |link: &super::MissionLink| {
            for c in link.take_gui_calls() {
                assert_ne!(
                    c.module, "MrxGuiManager",
                    "the mission's own wrapper sends it"
                );
                assert!(crate::gamehud::gui_call(&hud, &c).unwrap(), "{c:?}");
            }
            hud.globals().get::<Option<u32>>("up").unwrap()
        };
        assert_eq!(up(&link), None);
        {
            let super::State::Running(m) = &mut link.state else {
                panic!("the scripts run");
            };
            let car = m.spawn("Mi35 (Solano)", [0.0; 3]).unwrap();
            let man = m.spawn("Solano", [0.0; 3]).unwrap();
            m.run(&format!("Vehicle.Enter({car}, {man}, \"p\")"), "test")
                .unwrap();
            let entrance = m2_engine::hijack::HijackEntrance {
                entrance: 1,
                script: 0xaa,
                point: None,
                radius: 3.0,
                hardpoint: None,
                name: None,
                flag: None,
            };
            link.hijack = crate::ridehijack::RideHijack::start(m, car, "Mi35", &entrance);
        }
        assert!(link.hijack.is_some());
        assert_eq!(up(&link), None, "nothing asked while her action plays");
        let keys = crate::input::Bindings::default();
        let mut input = crate::input::Input::default();
        for (button, action, key) in [
            (8, Action::PadB, "F"),
            (9, Action::MoveLeft, "A"),
            (6, Action::PadA, "Space"),
        ] {
            let shown = (0..40).any(|_| {
                link.tick(&mut game, 0.1);
                up(&link).is_some()
            });
            assert!(shown, "button {button} never came up");
            assert_eq!(up(&link), Some(button));
            assert_eq!(hud.globals().get::<f64>("time").unwrap(), 2.5);
            // The keyboard's hint is the same prompt's.
            let prompts = link.hijack_prompts().unwrap();
            let hint = crate::hijack::key_hint(&prompts[0], &keys);
            assert_eq!(hint.as_deref(), Some(key));
            // Pressed in the PDA, it is not the hijack's.
            game.support.pda = true;
            input.button(action, true);
            crate::ridehijack::tick_hijacks(
                Some(&mut link),
                Some(&mut hijacks),
                &mut game,
                &mut input,
                0.1,
            );
            game.support.pda = false;
            input.button(action, false);
            input.clear_pressed();
            link.tick(&mut game, 0.1);
            assert_eq!(up(&link), Some(button), "still asked for");
            input.button(action, true);
            crate::ridehijack::tick_hijacks(
                Some(&mut link),
                Some(&mut hijacks),
                &mut game,
                &mut input,
                0.1,
            );
            input.button(action, false);
            link.tick(&mut game, 0.1);
            assert_ne!(up(&link), Some(button), "{button} is taken down");
        }
        link.tick(&mut game, 0.1);
        assert_eq!(up(&link), None);
        assert!(link.hijack_prompts().unwrap().is_empty());
        assert!(!hud.globals().contains_key("failed").unwrap());
    }

    fn fault(link: &super::MissionLink) -> Option<String> {
        let super::State::Running(mission) = &link.state else {
            panic!("the scripts run");
        };
        super::died_invincible(mission)
    }

    // Dead though the scripts hold her invincible is a fault of the port:
    // the log says so. Once no reason holds, a death is a death.
    #[test]
    fn a_death_while_the_scripts_hold_her_invincible_is_a_fault() {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        assert_eq!(fault(&link), None);
        run_script(
            &mut link,
            r#"Object.SetInvincible(Player.GetCharacter(1), true, "Test")"#,
        );
        link.tick(&mut game, 0.1);
        assert!(game.combat.invincible);
        let line = fault(&link).expect("held");
        assert!(
            line.starts_with("death: FAULT: she died while the scripts hold her invincible"),
            "{line}"
        );
        assert!(line.contains("Test"), "{line}");
        run_script(
            &mut link,
            r#"Object.SetInvincible(Player.GetCharacter(1), false, "Test")"#,
        );
        assert_eq!(fault(&link), None);
    }

    /// As the lethal hit leaves her ([`crate::combat`]), then a few ticks.
    fn die(link: &mut super::MissionLink, game: &mut crate::game::Game) {
        game.combat.hp = 0.0;
        game.combat.down = crate::death::SCRIPTS_WAIT;
        game.combat.died = true;
        for _ in 0..3 {
            link.tick(game, 0.1);
        }
    }

    // She dies with the clamp off: the scripts hear of it, the contract is
    // cancelled, and the 30 s stand-up waits for the fanfare's answer.
    fn dies_in_a_contract(load: bool) {
        let mut game = test_game();
        let mut link = linked(&mut game, load);
        link.tick(&mut game, 0.1);
        assert_eq!(link.contracts_cancelled(), 0);
        die(&mut link, &mut game);
        assert_eq!(link.contracts_cancelled(), 1, "the contract fails");
        assert_eq!(link.cancelled_by_death(), 1, "by her death");
        assert!(link.waiting_fanfare().is_some());
        assert!(game.combat.fanfare_waiting, "she waits for her answer");
    }

    #[test]
    fn her_death_fails_the_contract_in_a_new_game() {
        dies_in_a_contract(false);
    }

    #[test]
    fn her_death_fails_the_contract_after_loading_a_save() {
        dies_in_a_contract(true);
    }

    /// The scripts' PDA as play has it: one of their own, in their own
    /// state, whose map nobody can see or work. It counts its openings and
    /// asks for the PDA's game state, as the play log has it.
    const SYNTHETIC_PDA: &str = r#"
        own_opened = 0
        local own = { OpenTransitInterface = function()
            own_opened = own_opened + 1
            Sys.RequestGameState("PDA")
        end }
        MrxGui = MrxGui or {}
        MrxGui.GetWidgetByNameAndOwner = function(name)
            if name == "PDA" then return own end
        end
        function ask(zones)
            Sys.RequestGameState("PDA")
            MrxGui.GetWidgetByNameAndOwner("PDA", 1):OpenTransitInterface(zones,
                function(zone, picked, who) told = { zone, picked, who } end, { "Ewan" })
        end
        two_zones = { [4] = { sName = "[0x36fc76c1]", nSortOrder = 2 },
            [9] = { sName = "[0x00000009]", nSortOrder = 1 } }
    "#;

    /// The HUD's own dialog box, by its log: up and down step it, A takes
    /// the option it is on, B the option its sixth value after the
    /// arguments names.
    const SYNTHETIC_BOX: &str = r#"
        MrxGuiDialogBox = { DisplayDialogBox = function(owner, title, options, default,
                callback, args, x, y, h, v, flag, back)
            shown = { title = title, options = options }
            local at = default
            press = function(button)
                if button == "BUTTON_PAD1_D" then at = math.min(at + 1, #options)
                elseif button == "BUTTON_PAD1_U" then at = math.max(at - 1, 1)
                elseif button == "BUTTON_PAD2_D" then callback(at)
                elseif button == "BUTTON_PAD2_R" then callback(back) end
            end
            return {}
        end }
        Player = { GetLocalPlayer = function() return 1 end }
    "#;

    /// Play with no autoplay: a link whose scripts have a PDA of their own,
    /// and the HUD's state.
    fn transit_play() -> (crate::game::Game, super::MissionLink, mlua::Lua) {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        lua_of(&link).load(SYNTHETIC_PDA).exec().unwrap();
        link.tick(&mut game, 0.1);
        let hud = mlua::Lua::new();
        hud.load(SYNTHETIC_BOX).exec().unwrap();
        (game, link, hud)
    }

    fn lua_of(link: &super::MissionLink) -> &mlua::Lua {
        let super::State::Running(m) = &link.state else {
            panic!("the scripts run");
        };
        m.lua()
    }

    fn game_state(link: &super::MissionLink) -> String {
        let super::State::Running(m) = &link.state else {
            panic!("the scripts run");
        };
        m.world().borrow().game_state.clone()
    }

    /// The box the scripts have up, put up by the HUD: its options.
    fn show_box(link: &super::MissionLink, hud: &mlua::Lua) -> Vec<String> {
        let call = hud_calls(lua_of(link))
            .into_iter()
            .rfind(|c| c.group == "DialogBox")
            .expect("a box for the HUD to draw");
        assert!(call.callback);
        let up: bool = hud
            .load(crate::gamehud::DIALOG_CALL)
            .call((
                call.method.as_str(),
                call.data.to_lua(hud).unwrap(),
                call.seq,
            ))
            .unwrap();
        assert!(up, "the HUD draws it");
        hud.load("return shown.options").eval().unwrap()
    }

    // Autoplay asks `draws_box` of the kind it answers; the nightly's
    // `undrawn-box` alarm goes off at a no. So it has to say yes of the box
    // the scripts really put up here, and the HUD really draws that one.
    #[test]
    fn the_transit_map_is_named_among_the_boxes_the_hud_draws() {
        let (_, link, hud) = transit_play();
        lua_of(&link).load("ask(two_zones)").exec().unwrap();
        let kind = link.open_dialog().expect("the map is up").method;
        assert_eq!(kind, "Transit");
        assert!(crate::gamehud::draws_box(&kind));
        let call = hud_calls(lua_of(&link)).pop().unwrap();
        assert!(crate::gamehud::draws_box(&call.method));
        assert_eq!(show_box(&link, &hud).len(), 3);
    }

    /// Presses pad buttons in the HUD's box, and hands its answer back.
    fn press(link: &mut super::MissionLink, hud: &mlua::Lua, buttons: &[&str]) {
        for b in buttons {
            hud.load("press(...)").call::<()>(*b).unwrap();
        }
        let choices: Vec<Vec<i64>> = hud
            .load("local c = __m2_hud_choices or {} __m2_hud_choices = nil return c")
            .eval()
            .unwrap();
        for c in choices {
            link.hud_choice(c[0] as u64, c[1]);
        }
    }

    fn told(link: &super::MissionLink) -> (i64, bool, String) {
        lua_of(link)
            .load("return told[1], told[2], told[3]")
            .eval()
            .unwrap()
    }

    fn not_told(link: &super::MissionLink) -> bool {
        lua_of(link).load("return told == nil").eval().unwrap()
    }

    // OilCon002's ride home (play of 2026-12-24): the map was opened on the
    // scripts' own PDA, unseen, and play was left without HUD or input.
    // With no autoplay, the pad and the keyboard each pick a zone in a box
    // the HUD draws.
    #[test]
    fn a_player_picks_where_to_fly_with_the_pad_and_the_keyboard() {
        use crate::pad::MenuKey;
        use winit::keyboard::KeyCode;
        let pad = [MenuKey::Down, MenuKey::Enter].map(|k| crate::dialog_pad_button(k).unwrap());
        let keys = [KeyCode::ArrowDown, KeyCode::Enter].map(|k| crate::dialog_button(k).unwrap());
        for buttons in [pad, keys] {
            let (_, mut link, hud) = transit_play();
            lua_of(&link).load("ask(two_zones)").exec().unwrap();
            assert!(link.dialog_open(), "the menu keys go to it");
            assert_eq!(
                lua_of(&link)
                    .load("return own_opened")
                    .eval::<i64>()
                    .unwrap(),
                0,
                "not opened where nobody sees it"
            );
            // In the scripts' order, by name.
            assert_eq!(
                show_box(&link, &hud),
                ["[0x00000009]", "[0x36fc76c1]", "[Generic.Exit]"]
            );
            press(&mut link, &hud, &buttons);
            assert_eq!(told(&link), (4, true, "Ewan".into()));
            assert!(!link.dialog_open(), "her input is hers again");
            assert_eq!(game_state(&link), "ingame", "not left in the PDA's");
        }
    }

    #[test]
    fn a_player_leaves_the_transit_map_with_b_back_escape_or_its_exit_and_can_ask_again() {
        use winit::keyboard::KeyCode;
        // The pad's buttons as play reads them with the map up.
        let pad = |buttons| {
            let mut pad = crate::pad::Pad::default();
            pad.stick_menu = true;
            pad.transit_map = true;
            let now = m2_sys::xinput::PadState {
                buttons,
                ..Default::default()
            };
            let keys = pad.keys(&now, 0.016);
            keys.into_iter()
                .filter_map(crate::dialog_pad_button)
                .collect::<Vec<_>>()
        };
        let (b, back) = (
            pad(m2_sys::xinput::buttons::B),
            pad(m2_sys::xinput::buttons::BACK),
        );
        let escape = crate::dialog_button(KeyCode::Escape).unwrap();
        let (down, a) = ("BUTTON_PAD1_D", "BUTTON_PAD2_D");
        for buttons in [b, back, vec![escape], vec![down, down, a]] {
            let (_, mut link, hud) = transit_play();
            for _ in 0..2 {
                lua_of(&link)
                    .load("told = nil ask(two_zones)")
                    .exec()
                    .unwrap();
                assert!(link.transit_up());
                show_box(&link, &hud);
                press(&mut link, &hud, &buttons);
                assert_eq!(told(&link), (0, false, "Ewan".into()));
                assert!(!link.dialog_open() && !link.transit_up());
                assert_eq!(game_state(&link), "ingame");
            }
        }
    }

    // More zones than a box holds come in turn; each option is its zone.
    #[test]
    fn many_landing_zones_are_shown_a_box_at_a_time() {
        let (_, mut link, hud) = transit_play();
        lua_of(&link)
            .load("local z = {} for i = 1, 9 do z[i] = { sName = 'z' .. i } end ask(z)")
            .exec()
            .unwrap();
        let first = show_box(&link, &hud);
        assert_eq!(first.len(), 9);
        assert_eq!(first[6..], ["z7", "More...", "[Generic.Exit]"]);
        assert_eq!(link.transit_open().unwrap().more, Some(8));
        hud.load("press('BUTTON_PAD1_D')").exec().unwrap();
        press(&mut link, &hud, &["BUTTON_PAD1_D"; 6]);
        press(&mut link, &hud, &["BUTTON_PAD2_D"]);
        assert!(not_told(&link), "nothing picked yet");
        assert!(link.dialog_open());
        assert_eq!(show_box(&link, &hud), ["z8", "z9", "[Generic.Exit]"]);
        press(&mut link, &hud, &["BUTTON_PAD1_D", "BUTTON_PAD2_D"]);
        assert_eq!(told(&link), (9, true, "Ewan".into()));
        assert!(!link.dialog_open());
    }

    // With no HUD to show it, the map is left rather than hold her input.
    #[test]
    fn a_transit_map_nothing_can_show_is_left() {
        let (_, mut link, hud) = transit_play();
        lua_of(&link).load("ask(two_zones)").exec().unwrap();
        link.leave_transit();
        assert_eq!(told(&link), (0, false, "Ewan".into()));
        assert!(!link.dialog_open());
        // The HUD's own word that a box isn't up: left, too.
        lua_of(&link)
            .load("told = nil ask(two_zones)")
            .exec()
            .unwrap();
        hud.load("MrxGuiDialogBox = nil").exec().unwrap();
        let call = hud_calls(lua_of(&link)).pop().unwrap();
        let mut log = Vec::new();
        crate::gamehud::put_up_box(&hud, &call, &mut log);
        assert!(log[0].contains("the HUD has no dialog box"), "{log:?}");
        press(&mut link, &hud, &[]);
        assert_eq!(told(&link), (0, false, "Ewan".into()));
        assert!(!link.dialog_open());
    }

    // Autoplay answers by the options a player has, and no other way.
    #[test]
    fn autoplay_picks_an_option_of_the_transit_map_a_player_sees() {
        let zone = |x: f32| Vec3::new(x, 0.0, 0.0);
        let mut map = super::TransitOpen {
            seq: 1,
            zones: vec![zone(0.0), zone(500.0)],
            more: Some(3),
        };
        assert_eq!(map.autoplay_pick(&[zone(510.0)], true), 2);
        assert_eq!(
            map.autoplay_pick(&[zone(9000.0)], true),
            3,
            "the next zones"
        );
        map.more = None;
        assert_eq!(map.autoplay_pick(&[zone(9000.0)], true), 1);
        assert_eq!(map.autoplay_pick(&[zone(510.0)], false), 0, "already out");
    }

    // Her seat in a helicopter is hers until she gets out: riders who get
    // out, or in, while she is aboard don't move her to another.
    #[test]
    fn she_keeps_her_seat_as_other_riders_come_and_go() {
        use crate::flights::Seated;
        let heli = 0x4000_0299;
        let spec = crate::flights::tests::cabin_of_three();
        let mut fleet = super::Fleet::default();
        fleet.passengers.insert(1, (heli, Seated::Passenger(0)));
        fleet.passengers.insert(2, (heli, Seated::Seat(12)));
        fleet.passengers.insert(3, (77, Seated::Seat(13)));
        let seat = super::her_ride_seat_name(None, &spec, &fleet, heli);
        assert_eq!(seat, Some(13), "the one free");
        let held = seat.map(|seat| crate::game::AboardSeat {
            copter: heli,
            template: 0,
            seat,
        });
        let now = |f: &super::Fleet| super::her_ride_seat_name(held, &spec, f, heli);
        fleet.passengers.remove(&1);
        assert_eq!(now(&fleet), Some(13), "a rider got out");
        fleet.passengers.clear();
        assert_eq!(now(&fleet), Some(13), "all of them did");
        // A seat in another helicopter is not one in this.
        assert_eq!(super::her_ride_seat_name(held, &spec, &fleet, 78), Some(11));
    }

    // Riders the scripts seat after she boards don't get her seat; once she
    // is out it is theirs again.
    #[test]
    fn riders_seated_after_her_leave_her_seat() {
        use crate::flights::Seated;
        let heli = 0x4000_0299;
        let mut game = test_game();
        let mut fleet = super::Fleet::default();
        // Not in the scene yet: by count, as they come.
        assert_eq!(
            super::next_rider_seat(&game, &fleet, heli),
            Seated::Passenger(0)
        );
        fleet.passengers.insert(1, (heli, Seated::Passenger(0)));
        assert_eq!(
            super::next_rider_seat(&game, &fleet, heli),
            Seated::Passenger(1)
        );
        let spec = crate::flights::tests::cabin_of_three();
        game.scene.flights = crate::flights::tests::in_flight(heli, spec);
        // She has the second passenger's seat, 12.
        game.aboard = Some(heli);
        game.aboard_seat = Some(crate::game::AboardSeat {
            copter: heli,
            template: 0,
            seat: 12,
        });
        let next = super::next_rider_seat(&game, &fleet, heli);
        assert_eq!(next, Seated::Passenger(2));
        fleet.passengers.insert(2, (heli, next));
        super::put_out_of_ride(&mut game, heli);
        assert_eq!(
            super::next_rider_seat(&game, &fleet, heli),
            Seated::Passenger(1)
        );
    }

    // The outpost script's own test for whom it may order out of a vehicle
    // to run for its point: nobody aboard a helicopter. A delivery's is told
    // as one, its model in or not.
    #[test]
    fn a_delivery_helicopter_is_a_helicopter_to_the_scripts() {
        let heli = 0x4000_0288;
        let mut game = test_game();
        let spec = crate::flights::tests::cabin_of_three();
        game.scene.flights = crate::flights::tests::in_flight(heli, spec);
        let host = m2_game::script::ScriptHost::new().unwrap();
        let world = m2_game::api::Shared::default();
        m2_game::api::install(host.lua(), &world).unwrap();
        super::physics_kinds(&game.scene, &mut world.borrow_mut().physics_kinds);
        let kind = |g: u32| -> String {
            host.lua()
                .load(format!(
                    "return tostring(Object.GetPhysicsType(Sys.StringToGuid('{g:#x}')))"
                ))
                .eval()
                .unwrap()
        };
        assert_eq!(kind(heli), "helicopter");
        assert_eq!(kind(super::PLAYER), "human");
        assert_eq!(kind(0x51), "false");
    }

    // The scripts take her out as the use key does, her seat let go.
    #[test]
    fn put_out_of_a_ride_her_seat_is_let_go() {
        let mut game = test_game();
        game.aboard = Some(5);
        game.aboard_seat = Some(crate::game::AboardSeat {
            copter: 5,
            template: 0,
            seat: 13,
        });
        super::put_out_of_ride(&mut game, 5);
        assert_eq!((game.aboard, game.aboard_seat), (None, None));
    }

    // Out of the scripts' helicopter with its marker gone (OilCon002 takes
    // it off as she boards), she is still offered it.
    #[test]
    fn she_can_board_the_helicopter_she_got_out_of_again() {
        use m2_game::api::Object;
        let heli = 0x4000_0299;
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        game.scene.catalogue = Some(m2_engine::vehicle::Catalogue {
            vehicles: vec![entry(4, "helicopter", "pmc_veh_helicopter_uh1")],
            ..Default::default()
        });
        let super::State::Running(mission) = &mut link.state else {
            panic!("the scripts run");
        };
        {
            let mut w = mission.world().borrow_mut();
            w.insert(heli, Object::new("UH1 Transport (PMC) (Driver)", [0.0; 3]));
            let mut pilot = Object::new("Pilot", [0.0; 3]);
            *pilot.vehicle = Some(heli);
            w.insert(0x4000_029a, pilot);
        }
        let offered = |game: &crate::game::Game, m: &Mission| {
            super::rides(game, m).iter().any(|r| r.0 == heli)
        };
        assert!(!offered(&game, mission), "never boarded, nor marked");
        super::board_ride(&mut game, mission, heli);
        super::leave_ride(&mut game, mission, heli);
        assert!(offered(&game, mission), "hers to board again");
        super::board_ride(&mut game, mission, heli);
        assert_eq!(game.aboard, Some(heli));
        assert_eq!(
            *mission.world().borrow().objects[&m2_game::mission::PLAYER].vehicle,
            Some(heli),
            "the scripts are told"
        );
        // Gone, it is offered no more.
        super::leave_ride(&mut game, mission, heli);
        mission.world().borrow_mut().objects.remove(&heli);
        assert!(!offered(&game, mission));
    }

    // The scripts' teleport (`MrxUtil`) turns her and asks for yaw 0: the
    // call was queued and nothing read it, so the view kept its old way.
    #[test]
    fn the_scripts_camera_yaw_puts_the_view_behind_her() {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        link.tick(&mut game, 0.1);
        let mut p = crate::player::Player::new(0.0, 0.0, 0.0, None);
        (p.facing, p.yaw) = (0.0, -2.0);
        game.scene.player = Some(p);
        run_script(
            &mut link,
            "Object.SetYaw(Player.GetCharacter(1), 90)
             Camera.SetYaw(Player.GetCamera(Player.GetLocalPlayer()), 0)",
        );
        link.tick(&mut game, 0.1);
        let p = game.scene.player.as_ref().unwrap();
        let east = std::f32::consts::FRAC_PI_2;
        assert!((p.facing - east).abs() < 1e-5, "{}", p.facing);
        assert!((p.yaw - east).abs() < 1e-5, "{}", p.yaw);
    }

    // With no game HUD to show the fail fanfare, Enter answers it: the
    // scripts go on to revive her, so the held stand-up strands nobody.
    #[test]
    fn enter_answers_the_fail_fanfare_without_the_game_hud() {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        link.tick(&mut game, 0.1);
        die(&mut link, &mut game);
        let view = link.view();
        assert!(view.fanfare_waiting && view.fanfare_failed);
        assert!(link.close_fanfare_without_hud());
        link.tick(&mut game, 0.1);
        assert!(game.combat.revive_hp.is_some(), "the scripts revive her");
        assert!(!game.combat.fanfare_waiting);
        assert!(!link.close_fanfare_without_hud(), "answered once");
    }

    // A fanfare nothing but the game's HUD can close doesn't hold the
    // stand-up: no contract was cancelled or completed.
    #[test]
    fn a_fanfare_enter_cannot_close_does_not_hold_her_down() {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        let super::State::Running(mission) = &mut link.state else {
            panic!("the scripts run");
        };
        mission
            .run(
                "__m2_hud_callbacks = { [1] = {} } __m2_fanfare = 1",
                "fanfare",
            )
            .unwrap();
        link.tick(&mut game, 0.1);
        assert!(!game.combat.fanfare_waiting);
    }

    // Retry loads the retry save in place: she is up as the load begins,
    // what the load sets of her health holds, and her next death waits for
    // the scripts again.
    #[test]
    fn retry_after_her_death_stands_her_up() {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        link.tick(&mut game, 0.1);
        let super::State::Running(mission) = &mut link.state else {
            panic!("the scripts run");
        };
        mission.world().borrow_mut().retry_save = Some("{}".into());
        die(&mut link, &mut game);
        // As a revive the scripts asked while she was still up leaves it.
        game.combat.revive_hp = Some(100.0);
        link.answer_fanfare(1, true);
        for _ in 0..3 {
            link.tick(&mut game, 0.1);
        }
        assert_eq!(game.combat.down, 0.0, "on her feet");
        assert_eq!(game.combat.hp, 60.0, "the load's health holds");
        assert!(game.combat.revive_hp.is_none() && !game.combat.revived);
        let super::State::Running(mission) = &link.state else {
            panic!("the scripts run");
        };
        assert!(mission.world().borrow().objects[&m2_game::mission::PLAYER].alive);
    }

    /// What `MrxPlayer` does with her weapons: its save keeps each one's
    /// template and reserve; its load waits until she is awake, hands them
    /// back, and fills each new weapon's reserve once that is awake.
    const KEEPS_HER_WEAPONS: &str = r#"
        local her = Player.GetCharacter(1)
        Scripts['%'].GenerateSaveData = function()
            local kept = {}
            for i, w in ipairs(Human.Inventory.GetAllWeapons(her, true)) do
                kept[i] = { Object.GetParent(w), Weapon.GetReserveAmmo(w) }
            end
            return { tEquipment = kept }
        end
        Scripts['%'].LoadSingleton = function(saved)
            Event.Create(Event.ObjectHibernation, { her, "a" }, function(kept)
                local list = {}
                for i, e in ipairs(kept) do list[i] = e[1] end
                Human.Inventory.SetAllWeapons(her, list)
                for i, w in ipairs(Human.Inventory.GetAllWeapons(her)) do
                    Event.Create(Event.ObjectHibernation, { w, "a" },
                        Weapon.SetReserveAmmo, { w, kept[i][2] })
                end
            end, { saved.tEquipment })
        end
    "#;

    /// The rest of a save's data, as builds up to bf71552c wrote it: names,
    /// counts, a placed object's guid as a value and as a key, and a guid
    /// kept as text that looks like a template's number.
    const REST_OF_A_SAVE: &str = "\
[\"tPmcData\"] = {
[\"nCash\"] = 125000.000000,
[\"tStockpile\"] = {
[\"clusterbomb\"] = {
[\"nAmt\"] = 2.000000,
[\"bNew\"] = false,
},
},
},
[\"tFlowData\"] = {
[\"tMyFlowData\"] = {
[\"VzaCon001\"] = 1.000000,
},
[\"tActiveMissions\"] = {
[\"GurJob012\"] = {
[\"tCollected\"] = {
[1.000000] = Sys.StringToGuid( '0x0009F305' ),
},
},
},
},
[\"tStatsData\"] = {
[\"tFavVehicle\"] = {
[\"AMX30\"] = 61.500000,
},
},
[\"tLockedGates\"] = {
[\"0x3000006C\"] = true,
},
[Sys.StringToGuid( '0x0009F306' )] = -12.500000,
[\"nAvailableCostumes\"] = 3.000000,
";

    /// The save's text as lines `path = value` in order, her weapons apart:
    /// what is in it, whatever the order it was written in.
    fn contents(text: &str) -> (Vec<String>, Vec<String>) {
        let lua = mlua::Lua::new();
        lua.globals().set("text", text).unwrap();
        let all: Vec<String> = lua
            .load(
                r#"
                Sys = { StringToGuid = function(s) return "guid " .. s end }
                Pg = { GetGuidByName = function(s) return "template " .. s end }
                local out = {}
                local function walk(t, path)
                    for k, v in pairs(t) do
                        local at = path .. "/" .. type(k) .. " " .. tostring(k)
                        if type(v) == "table" then
                            out[#out + 1] = at
                            walk(v, at)
                        else
                            out[#out + 1] = at .. " = " .. type(v) .. " " .. tostring(v)
                        end
                    end
                end
                walk(assert(loadstring("return " .. text))(), "")
                table.sort(out)
                return out
                "#,
            )
            .eval()
            .unwrap();
        all.into_iter()
            .partition(|l| l.starts_with("/string tEquipment"))
    }

    /// A save from when the port kept money as fractions: the whole part
    /// comes back, whether she holds less than it or more, and what is saved
    /// from then on reads back the same.
    #[test]
    fn an_old_save_with_parts_of_a_dollar_loads_whole() {
        use crate::save::SaveGame;
        for (cash, fuel) in [(10, 20), (900_000, 290)] {
            let old = SaveGame::from_toml(
                "version = 1\nhero = \"jennifer\"\n\
                 [pmc]\ncash = 125000.7\nfuel = 240.6\nstock = []\n",
            )
            .unwrap();
            // The scripts' own way to the engine's cash and fuel.
            let scripts = format!(
                "MrxPmc = {{
                     GetCashQty = function() return Player.GetCash() end,
                     GetFuelQty = function() return Player.GetFuel() end,
                     AddCashQty = function(n) Player.SetCash(Player.GetCash() + n) end,
                     AddFuelQty = function(n) Player.AddFuel(n) end,
                 }}
                 Player.SetCash({cash}) Player.SetFuel({fuel})"
            );
            let mut game = test_game();
            let mut link = linked_from(&mut game, None, "", &scripts, Default::default());
            // As `load_from` does with a save from before the scripts' data.
            link.restore(old.pmc.as_ref().unwrap());
            assert_eq!(link.resources(), Some((125_000.0, 240.0)), "from {cash}");
            let again = SaveGame {
                pmc: link.pmc_save(),
                ..SaveGame::of(crate::hero::Hero::Jennifer)
            };
            let back = SaveGame::from_record(&again.to_record(1_795_000_000).unwrap()).unwrap();
            assert_eq!(back.pmc, again.pmc);
        }
    }

    /// Loads a save whose weapon list is `equipment`, through the file's
    /// own bytes; plays a little, and gives the game and what it then
    /// saves. The scripts are stand-ins: they keep her weapons as
    /// `MrxPlayer` does and hand the rest back as it came.
    fn load_old_save(equipment: &str) -> (crate::game::Game, String) {
        use crate::save::{PmcSave, SaveGame};
        let text = format!("{{\n[\"tEquipment\"] = {{\n{equipment}}},\n{REST_OF_A_SAVE}}}\n");
        let written = SaveGame {
            pmc: Some(PmcSave {
                cash: 125_000.0,
                fuel: 240.0,
                stock: Vec::new(),
            }),
            scripts: Some(text.clone()),
            ..SaveGame::of(crate::hero::Hero::Jennifer)
        };
        let save = SaveGame::from_record(&written.to_record(1_795_000_000).unwrap()).unwrap();
        assert_eq!(save.scripts, written.scripts);
        assert_eq!((save.pmc.clone(), save.hero), (written.pmc, written.hero));
        let scripts = format!(
            r#"
            local s = Scripts['%']
            local join = s.LoadSingleton
            {KEEPS_HER_WEAPONS}
            local keep, load, rest = s.GenerateSaveData, s.LoadSingleton, {{}}
            s.LoadSingleton = function(saved)
                rest = saved
                join()
                load(saved)
            end
            s.GenerateSaveData = function()
                local t = keep()
                for k, v in pairs(rest) do
                    if not (k == "tEquipment") then t[k] = v end
                end
                return t
            end
            -- Templates this session has used before the save loads.
            for _, name in ipairs({{ "AMX30", "RPG", "Grenade" }}) do
                Pg.GetGuidByName(name)
            end
            "#
        )
        .replace('%', &format!("{:08x}", m2_game::mission::BOOTSTRAP));
        let data = m2_game::mission::GameData {
            template_names: ["amx30", "rpg", "grenade", "c4", "carbine"]
                .map(String::from)
                .into(),
            ..Default::default()
        };
        let mut game = test_game();
        game.combat.set_thrown(
            crate::combat::tests::thrown_weapon(20, "Grenade", 9, 1),
            Some(crate::combat::tests::thrown_weapon(30, "C4", 5, 2)),
            None,
        );
        let mut link = linked_from(&mut game, Some(save), "", &scripts, data);
        for _ in 0..8 {
            link.tick(&mut game, 0.1);
        }
        let again = link.script_save().expect("the scripts save");
        let (_, was) = contents(&text);
        let (_, is) = contents(&again);
        assert_eq!(is, was, "nothing else in the save is lost or changed");
        assert!(was.len() > 15, "{was:?}");
        (game, again)
    }

    /// She has the carbine alone, one clip in it, and that is what is
    /// saved from then on, by name.
    fn has_the_carbine_alone(game: &crate::game::Game, saved: &str) {
        use crate::combat::Rounds;
        let c = &game.combat;
        assert_eq!(c.rifle.name, "Carbine");
        assert_eq!(c.rifle_rounds, Rounds::of(30, 30));
        assert_eq!(c.second, None);
        assert_eq!((c.grenades, c.charges), (0, 0));
        let (weapons, _) = contents(saved);
        assert!(
            weapons
                .contains(&"/string tEquipment/number 1/number 1 = string template Carbine".into()),
            "{weapons:?}"
        );
        assert!(!saved.contains("'0x3"), "no template's number: {saved}");
    }

    /// A save of builds up to bf71552c with no weapon in it, as most of
    /// theirs are: the 360's `SetAllWeapons` would leave her nothing at
    /// all (0x82326218); the port's carbine stays, and no more.
    #[test]
    fn an_old_save_with_no_weapons_loads_whole() {
        let (game, saved) = load_old_save("");
        has_the_carbine_alone(&game, &saved);
    }

    /// One with weapons by those builds' own numbers, counted in the order
    /// of first use: 0x30000000 and 0x30000001 would be the AMX30 and the
    /// RPG if this session still counted. They are none here.
    #[test]
    fn an_old_save_with_old_weapon_numbers_loads_whole() {
        let (game, saved) = load_old_save(
            "[1.000000] = {\n[1.000000] = Sys.StringToGuid( '0x30000001' ),\n[2.000000] = 9.000000,\n},\n\
             [2.000000] = {\n[1.000000] = Sys.StringToGuid( '0x30000000' ),\n[2.000000] = 4.000000,\n},\n\
             [3.000000] = {\n[1.000000] = Sys.StringToGuid( '0x3000009E' ),\n[2.000000] = 2.000000,\n},\n",
        );
        has_the_carbine_alone(&game, &saved);
    }

    /// One written now, by name, gives her the weapons themselves.
    #[test]
    fn a_new_save_gives_her_weapons_back_in_the_next_session() {
        use crate::combat::{Rounds, Weapon};
        let (game, saved) = load_old_save(
            "[1.000000] = {\n[1.000000] = Pg.GetGuidByName( \"Carbine\" ),\n[2.000000] = 5.000000,\n},\n\
             [2.000000] = {\n[1.000000] = Pg.GetGuidByName( \"RPG\" ),\n[2.000000] = 2.000000,\n},\n\
             [3.000000] = {\n[1.000000] = Pg.GetGuidByName( \"Grenade\" ),\n[2.000000] = 3.000000,\n},\n",
        );
        let c = &game.combat;
        assert_eq!(c.rifle_rounds, Rounds::of(30 + 5 * 30, 30));
        assert_eq!(c.second, Some(Weapon::Rpg));
        assert_eq!(c.launcher_rounds, Some(Rounds::of(3, 1)));
        assert_eq!(c.grenades, 3);
        assert!(!saved.contains("'0x3"), "{saved}");
        assert!(saved.contains(r#"Pg.GetGuidByName( "RPG" )"#), "{saved}");
    }

    /// A Retry gives her back the weapons she had as the contract started:
    /// her own rifle and launcher, which no script had handed her, and
    /// what she throws. She got an empty loadout (bot night 2026-12-28:
    /// 30 rounds, no rockets, no grenades on every second and third try).
    #[test]
    fn a_retry_gives_her_back_the_weapons_she_started_with() {
        use crate::combat::{Rounds, Weapon, tests::thrown_weapon};
        let mut game = test_game();
        game.combat.set_thrown(
            thrown_weapon(20, "Grenade", 9, 1),
            Some(thrown_weapon(30, "C4", 5, 2)),
            None,
        );
        game.combat.rifle_rounds = Rounds::of(240, 30);
        (game.combat.grenades, game.combat.charges) = (4, 3);
        let mut link = linked(&mut game, false);
        let super::State::Running(mission) = &mut link.state else {
            panic!("the scripts run");
        };
        let bootstrap = format!("{:08x}", m2_game::mission::BOOTSTRAP);
        mission
            .run(&KEEPS_HER_WEAPONS.replace('%', &bootstrap), "weapons")
            .unwrap();
        for _ in 0..2 {
            link.tick(&mut game, 0.1);
        }
        let super::State::Running(mission) = &mut link.state else {
            panic!("the scripts run");
        };
        mission.keep_retry().unwrap();
        // She spends most of it, and dies.
        game.combat.rifle_rounds = Rounds::of(12, 30);
        game.combat.launcher_rounds = Some(Rounds::default());
        (game.combat.grenades, game.combat.charges) = (0, 0);
        die(&mut link, &mut game);
        link.answer_fanfare(1, true);
        for _ in 0..8 {
            link.tick(&mut game, 0.1);
        }
        let c = &game.combat;
        assert_eq!(c.rifle_rounds, Rounds::of(240, 30));
        assert_eq!(c.second, Some(Weapon::Rpg));
        assert_eq!(
            c.launcher_rounds,
            Some(Rounds::of(1 + crate::combat::RPG_SPARE, 1))
        );
        assert_eq!((c.grenades, c.charges), (4, 3));
        assert_eq!(c.weapon, Weapon::Rifle, "the rifle is in hand");
    }

    /// #1639: the scripts' `Player.ClearGPS` reaches the game, which the
    /// HUD reads it from.
    #[test]
    fn the_scripts_clearing_the_gps_is_counted_for_the_hud() {
        use m2_game::mission::{GameData, Mission};
        // No archive there: the link's own load is replaced below.
        let nowhere = std::path::PathBuf::from("no-install");
        let mut link = super::MissionLink::start(
            &m2_engine::assets::Install {
                data: nowhere.join("data"),
                root: nowhere,
            },
            Vec::new(),
        );
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.run("Player.ClearGPS(Player.GetLocalPlayer())", "clear")
            .unwrap();
        link.state = super::State::Running(Box::new(m));
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera =
            crate::camera::FlyCamera::looking_at(m2_math::glam::Vec3::ZERO, m2_math::glam::Vec3::Z);
        let mut game = crate::game::Game::new(scene, camera);
        link.tick(&mut game, 0.1);
        assert_eq!(game.gps_clears, 1);
    }

    /// The scripts' shadow base distance is the first slice's length and
    /// the others go with it (0x82569110): a briefing's 2 m, and 10 again
    /// after it.
    #[test]
    fn the_scripts_shadow_base_distance_shortens_the_suns_shadows() {
        use m2_game::mission::{GameData, Mission};
        let nowhere = std::path::PathBuf::from("no-install");
        let mut link = super::MissionLink::start(
            &m2_engine::assets::Install {
                data: nowhere.join("data"),
                root: nowhere,
            },
            Vec::new(),
        );
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera =
            crate::camera::FlyCamera::looking_at(m2_math::glam::Vec3::ZERO, m2_math::glam::Vec3::Z);
        let mut game = crate::game::Game::new(scene, camera);
        let usual = m2_render::Lighting::default().shadow_distance;
        let reach = |game: &crate::game::Game| game.view(60.0, 1.5).lighting.shadow_distance;
        assert_eq!(reach(&game), usual, "before any script");
        for (base, share) in [(2.0, 0.2), (10.0, 1.0)] {
            let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
            m.run(&format!("Graphics.SetShadowBaseDistance({base})"), "base")
                .unwrap();
            link.state = super::State::Running(Box::new(m));
            link.tick(&mut game, 0.1);
            let got = reach(&game);
            assert!((got - usual * share).abs() < 1e-3, "{base}: {got}");
        }
    }

    // The scripts read how fast their objects move as one number.
    #[test]
    fn the_scripts_objects_speeds_are_told() {
        use m2_game::mission::{GameData, Mission};
        use m2_math::glam::Vec3;
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.world().borrow_mut().insert(
            9,
            m2_game::api::Object::new("OilCon003_Truck", [5.0, 0.0, 0.0]),
        );
        // 3-4-12: 13 m/s. One the scripts don't hold is left out.
        super::report_speeds(
            &mut m,
            [(9, Vec3::new(3.0, 4.0, 12.0)), (10, Vec3::X)].into_iter(),
        );
        m.run("__v = Object.GetVelocity(Sys.StringToGuid('0x9'))", "speed")
            .unwrap();
        assert_eq!(m.lua().globals().get::<f64>("__v").unwrap(), 13.0);
        assert!(!m.world().borrow().speeds.contains_key(&10));
    }

    // The props the scripts spawn have their hardpoints told, as do
    // those people sit on (a faction HQ's spawned interior and the PMC's
    // crewed one), each once; a layer's other props don't.
    #[test]
    fn spawned_and_crewed_props_have_their_hardpoints_told() {
        let spawned = m2_game::api::FIRST_SPAWNED + 7;
        // The game's own above the spawns' guids (destructibles it adopts)
        // aren't the scripts'.
        let adopted = 0xa000_e67f;
        let props = hardpoint_props(
            [0xc73ad, 0xc73ad].into_iter(),
            [0x1234, spawned, adopted, 0xc73ad].into_iter(),
            |g| g != adopted,
        );
        assert_eq!(props, [0xc73ad, spawned]);
    }

    // A prop's hardpoints are its model's nodes where the prop stands:
    // turned and moved with it (a faction HQ's interior at its anchor).
    #[test]
    fn a_props_hardpoints_turn_and_move_with_it() {
        use m2_math::glam::{Mat4, Quat};
        let enter = name_hash("hp_playerA_enter");
        // Itself turned the other way by a third of a turn in the model.
        let third = std::f32::consts::TAU / 3.0;
        let nodes = [(
            enter,
            Mat4::from_rotation_translation(
                Quat::from_rotation_y(-third),
                Vec3::new(40.0, 0.0, -8.0),
            ),
        )];
        let at = Mat4::from_rotation_translation(
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            Vec3::new(3750.0, 450.0, -3840.0),
        );
        let placed = hardpoints_at(&nodes, at);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].0, enter);
        let p = Vec3::from(placed[0].1);
        assert!(p.distance(Vec3::new(3742.0, 450.0, -3880.0)) < 1e-3, "{p}");
        let yaw = placed[0].2.unwrap();
        let want = std::f32::consts::FRAC_PI_2 - third;
        assert!((yaw - want).abs() < 1e-4, "{yaw}");
        // One facing straight up has no heading.
        let up = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        assert_eq!(hardpoints_at(&[(enter, up)], at)[0].2, None);
    }

    /// An HQ briefing, made up: a set standing unturned, its two actors on
    /// hardpoints turned to face each other, and the shot, on a bone of
    /// hers, over her shoulder at the other. Before, both kept the set's
    /// yaw, so it looked past them.
    #[test]
    fn a_briefings_shot_frames_the_actors_on_a_sets_turned_hardpoints() {
        use super::place_camera_bones;
        use m2_game::api::{Object, Shared, install};
        use m2_game::script::ScriptHost;
        use m2_game::script_camera::CINEMATIC_BONE;
        use m2_math::glam::{Mat4, Quat};
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        let set = Vec3::new(3750.0, 450.0, -3840.0);
        let spot =
            |yaw: f32, at: Vec3| Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), at);
        let nodes = [
            (
                name_hash("hp_oc02_player"),
                spot(1.77, Vec3::new(-8.2, 0.0, -3.0)),
            ),
            (
                name_hash("hp_oc02_starter"),
                spot(-1.37, Vec3::new(-7.2, 0.0, -3.2)),
            ),
        ];
        {
            let mut w = world.borrow_mut();
            w.insert(1, Object::new("Chris", [0.0; 3]));
            w.insert(7, Object::new("Starter", [0.0; 3]));
            w.insert(50, Object::new("OilHq_Interior", set.to_array()));
            w.player = Some(1);
            for (name, at, yaw) in hardpoints_at(&nodes, Mat4::from_translation(set)) {
                w.hijack.set_hardpoint(50, name, at);
                w.hijack.set_hardpoint_yaw(50, name, yaw);
            }
        }
        install(host.lua(), &world).unwrap();
        host.lua()
            .load(
                "Object.SetTransformToObject(1, 50, 'hp_oc02_player')
                 Object.SetTransformToObject(7, 50, 'hp_oc02_starter')
                 Player.SetCinematicMode(true)
                 local cam = Player.GetCamera()
                 Camera.SetPosition(cam, 1, 'Bone_Attach_Root')
                 Camera.SetLookAt(cam, 1, 'Bone_Attach_Root', true)",
            )
            .exec()
            .unwrap();
        let w = &mut world.borrow_mut();
        // In her own space the starter is 1 m ahead of her; the bone's back
        // is to them, as a camera looks against its z.
        let bone = spot(std::f32::consts::PI - 0.2, Vec3::new(0.5, 1.5, -1.0));
        let feet = |w: &m2_game::api::ScriptWorld, g: u32| Vec3::from(*w.objects[&g].position);
        let her = spot(w.objects[&1].yaw, feet(w, 1));
        let at = feet(w, 1);
        assert!(!place_camera_bones(
            w,
            |g, b| ((g, b) == (1, CINEMATIC_BONE)).then_some((at, Some(her * bone))),
            |_| false,
            |_, _, _, _| {},
        ));
        w.update_script_camera(0.1, &|_| None);
        let v = w.script_view().unwrap();
        let to = (feet(w, 7) + Vec3::Y * 1.5 - v.eye).normalize();
        assert!(v.forward().dot(to) > 0.95, "{} to {to}", v.forward());
    }

    use std::collections::HashMap;

    // A starter's menu: the first contract on offer among its options is
    // picked (counting from 1); a job or a contract not on offer isn't.
    // Its terms: Accept, for a contract on offer only. Other boxes: none.
    #[test]
    fn a_contract_on_offer_is_picked_then_accepted() {
        let offered = ["OilCon020".to_owned(), "PmcCon031".to_owned()];
        let box_of = |method: &str, text: &str, options: &[&str]| OpenDialog {
            seq: 4,
            method: method.into(),
            text: text.into(),
            options: options.iter().map(|o| (*o).to_owned()).collect(),
        };
        let menu = box_of(
            "Display",
            "[Briefing.RootMenuDialog]",
            // As the PMC HQ's menu offered them in the story run (B3).
            &[
                "[PmcJob001.Title]",
                "[GurCon002.Title]",
                "[yellow][shop.new] [white]\"[OilCon020.Title]\"",
                "[yellow][shop.new] [white]\"[PmcCon031.Title]\" ([Generic.Level] 1)",
                "[Briefing.Hint]",
                "[Generic.Exit]",
            ],
        );
        assert_eq!(
            contract_pick(&menu, &offered),
            Some((3, "OilCon020".into()))
        );
        let terms = box_of(
            "Scroll",
            "[OilCon020.Terms.Summary]",
            &["[Generic.Accept]", "[Generic.Decline]"],
        );
        assert_eq!(
            contract_pick(&terms, &offered),
            Some((1, "OilCon020".into()))
        );
        // The terms box as the PMC HQ put it up in the story run (B3): no
        // options of its own, so Accept is the first.
        let real_terms = box_of(
            "Scroll",
            "\"[OilCon020.Title]\"\n\n[Briefing.Faction]: [flagpmc] [Generic.Factions.Pmc.Short]\n\n\
             [OilCon020.Terms.Summary]\n\n[Generic.Rewards]:\n[OilCon020.Objectives.CustomReward]\n",
            &[],
        );
        assert_eq!(
            contract_pick(&real_terms, &offered),
            Some((1, "OilCon020".into()))
        );
        let other = box_of("Scroll", "[GurCon002.Terms.Summary]", &["[Generic.Accept]"]);
        assert_eq!(contract_pick(&other, &offered), None);
        let exit_only = box_of("Display", "[Briefing.RootMenuDialog]", &["[Generic.Exit]"]);
        assert_eq!(contract_pick(&exit_only, &offered), None);
        assert_eq!(contract_pick(&menu, &[]), None);
        // With none to take, she leaves by Exit: the menu's last option,
        // or AllCon053's outpost menu's second; not out of another box.
        assert_eq!(exit_pick(&exit_only), Some(1));
        assert_eq!(exit_pick(&menu), Some(6));
        let outpost = box_of(
            "Display",
            "[Briefing.RootMenuDialog]",
            &["[Briefing.Shop]", "[Generic.Exit]"],
        );
        assert_eq!(contract_pick(&outpost, &offered), None);
        assert_eq!(exit_pick(&outpost), Some(2));
        assert_eq!(exit_pick(&terms), None);
        let shop = box_of("Display", "[Briefing.Shop]", &["[Generic.Exit]"]);
        assert_eq!(exit_pick(&shop), None);
    }

    // AllCon003: `MrxSupport.DenialMessage("medium")` for each bunker
    // buster the Chinese AA turns down; counted, and still the scripts' own.
    #[test]
    fn the_scripts_support_denials_are_counted() {
        let lua = mlua::Lua::new();
        let count = |lua: &mlua::Lua| lua.load(SUPPORT_DENIALS).eval::<u32>().unwrap();
        assert_eq!(count(&lua), 0, "no MrxSupport yet");
        lua.load(
            r#"
            said = {}
            MrxSupport = {}
            function MrxSupport.DenialMessage(why) said[table.getn(said) + 1] = why end
            "#,
        )
        .exec()
        .unwrap();
        assert_eq!(count(&lua), 0);
        lua.load(r#"MrxSupport.DenialMessage("medium"); MrxSupport.DenialMessage("jammer")"#)
            .exec()
            .unwrap();
        assert_eq!(count(&lua), 2);
        // Wrapped once only: a second read doesn't wrap the wrapper.
        lua.load(r#"MrxSupport.DenialMessage("medium")"#)
            .exec()
            .unwrap();
        assert_eq!(count(&lua), 3);
        let said: Vec<String> = lua.load("return said").eval::<Vec<String>>().unwrap();
        assert_eq!(said, ["medium", "jammer", "medium"]);
        // Shown nowhere by the scripts: the reason is there to tell her.
        assert_eq!(support_denials(&lua), (3, Some("medium".to_owned())));
        // One the scripts put in the message box themselves is not told
        // a second time.
        lua.load(
            r#"
            __m2_hud_call_count = 4
            function show() __m2_hud_call_count = __m2_hud_call_count + 1 end
            MrxSupport = { DenialMessage = show }
            "#,
        )
        .exec()
        .unwrap();
        assert_eq!(support_denials(&lua), (0, None));
        lua.load(r#"MrxSupport.DenialMessage("jammer")"#)
            .exec()
            .unwrap();
        assert_eq!(support_denials(&lua), (1, None));
    }

    /// The guns that turned a call down, by the reason the scripts gave: a
    /// level's own, "medium" ones too for "basic", the laser designator's
    /// "aa" for "medium"; none for a reason that is no gun's.
    #[test]
    fn the_anti_air_that_turned_a_call_down_is_read_from_the_scripts() {
        let lua = mlua::Lua::new();
        assert_eq!(anti_air_up(&lua), []);
        for (name, g) in [("a", 0xa1_u32), ("b", 0xb2), ("c", 0xc3)] {
            lua.globals()
                .set(name, m2_game::events::guid_value(g))
                .unwrap();
        }
        lua.load(
            r#"MrxSupport = { DenialMessage = function() end, tAA = {
                basic = 1, medium = 1, advanced = 0, jammer = 1,
                [a] = { level = "medium" }, [b] = { level = "basic" },
                [c] = { level = "jammer" } } }"#,
        )
        .exec()
        .unwrap();
        support_denials(&lua);
        assert_eq!(anti_air_up(&lua), [], "nothing refused yet");
        let refused = |why: &str| {
            lua.load(format!("MrxSupport.DenialMessage({why:?})"))
                .exec()
                .unwrap();
            let mut up = anti_air_up(&lua);
            up.sort_unstable();
            up
        };
        assert_eq!(refused("aa"), [0xa1]);
        assert_eq!(refused("medium"), [0xa1]);
        assert_eq!(refused("basic"), [0xa1, 0xb2]);
        assert_eq!(refused("jammer"), [0xc3]);
        assert_eq!(refused("fuel"), []);
        // One gone (`RemoveAntiAir`) is off the list.
        assert_eq!(refused("aa"), [0xa1]);
        lua.load("MrxSupport.tAA[a] = nil").exec().unwrap();
        assert_eq!(anti_air_up(&lua), []);
    }

    // The play test of 2026-12-24's OilCon002 marks were denied as "basic".
    #[test]
    fn a_denied_marks_reason_key_is_not_shown_to_her() {
        let mut notice = None;
        for (n, why) in ["basic", "medium", "jammer", "nodrop"].iter().enumerate() {
            tell_denied(&mut notice, why);
            let line = "[red][PDA.Support.denied.denied]".to_owned();
            assert_eq!(notice, Some((n as u32 + 1, line)));
        }
    }

    #[test]
    fn a_wagers_fail_fanfare_lets_no_retry_retry() {
        // From the scripts: `Cancel2` creates a contract's fail fanfare
        // with `bAllowRetry` its `sStarter` (a name), and `false` for a
        // wager; a fanfare without the field is answered as before.
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            local cb = function() end
            __m2_hud_callbacks = {
                [1] = { sType = 'wager', bAllowRetry = false, fCallback = cb },
                [2] = { sType = 'contract', bAllowRetry = 'Starter_Pmc', fCallback = cb },
                [3] = { sType = 'contract', fCallback = cb },
            }
            "#,
        )
        .exec()
        .unwrap();
        assert!(!allows_retry(&lua, 1), "a wager: no Retry");
        assert!(allows_retry(&lua, 2));
        assert!(allows_retry(&lua, 3));
        assert!(allows_retry(&lua, 4), "no such call");
    }

    // The race's next checkpoint: the course entry after the gate up,
    // the repeat nearest `iCurLoc` where the course comes back by a place
    // (MecCon001's warm-up: 001 002 003 004 001 005), nil at the finish.
    #[test]
    fn the_race_reads_its_next_checkpoint() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            local ids = { a = 1, b = 2, c = 3, d = 4, e = 5 }
            Pg = { GetGuidByName = function(n) return ids[n] end }
            local function node(t, kids)
                t.GetChildren = function() return kids end
                t.IsActive = function() return t.active end
                return t
            end
            gate = node({ active = true, GetConfig = function() return { vDestLoc = up } end }, {})
            race = node({ active = true, _tCourseLocs = { "a", "b", "c", "d", "a", "e" } }, { gate })
            local mission = node({ active = true }, { race })
            MrxPlayState = { GetCurrentMission = function() return mission end }
            "#,
        )
        .exec()
        .unwrap();
        let next = |up: &str, cur: u32| -> Option<u32> {
            lua.load(format!("up = '{up}'; race.iCurLoc = {cur}"))
                .exec()
                .unwrap();
            lua.load(CONTRACT_RACE_NEXT).eval::<Option<u32>>().unwrap()
        };
        assert_eq!(next("a", 2), Some(2));
        assert_eq!(next("b", 3), Some(3));
        // The second time by "a": on to the finish, not to "b" again.
        assert_eq!(next("a", 6), Some(5));
        assert_eq!(next("e", 7), None);
        // No race running: nothing.
        lua.load("race.active = false").exec().unwrap();
        assert_eq!(next("a", 2), None);
    }

    // The fail fanfare's answer reaches a contract's callback as the
    // fanfare widget's delete hands it: its `CustomData.bRetry` (false for
    // a Retry) after the callback's own data, only for a contract's, a
    // mission's or a wager's fanfare.
    #[test]
    fn the_fanfare_answer_hands_a_contract_its_retry() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            got = {}
            function cb(self, retry) got[table.getn(got) + 1] = { self, retry } end
            "#,
        )
        .exec()
        .unwrap();
        let answer = |t: &str, retry: bool| {
            lua.load(format!("{FANFARE_ANSWER}({t}, {retry})"))
                .exec()
                .unwrap();
        };
        answer(
            "{ sType = 'contract', fCallback = cb, tCallbackData = { 'mission' } }",
            true,
        );
        answer(
            "{ sType = 'contract', fCallback = cb, tCallbackData = { 'mission' } }",
            false,
        );
        answer("{ fCallback = cb, tCallbackData = { 'other' } }", true);
        answer("{ sType = 'contract' }", true);
        let got: Vec<(String, Option<bool>)> = lua
            .load("local o = {} for i, g in ipairs(got) do o[i] = { g[1], g[2] } end return o")
            .eval::<Vec<mlua::Table>>()
            .unwrap()
            .into_iter()
            .map(|t| (t.get(1).unwrap(), t.get(2).unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                ("mission".to_owned(), Some(false)),
                ("mission".to_owned(), Some(true)),
                ("other".to_owned(), None),
            ]
        );
        // ...and the contract's own callback (`MrxTaskContract`'s, as its
        // line 476 on reads it: `not` the answer, with retries allowed)
        // then cancels with `bRetry` true for a Retry.
        lua.load(
            r#"
            cancelled = {}
            local bAllowRetry = true
            function contract_cb(b)
                if b ~= nil then b = not b end
                b = bAllowRetry and b
                cancelled[table.getn(cancelled) + 1] = b
            end
            "#,
        )
        .exec()
        .unwrap();
        answer("{ sType = 'contract', fCallback = contract_cb }", true);
        answer("{ sType = 'contract', fCallback = contract_cb }", false);
        let cancelled: Vec<bool> = lua.load("return cancelled").eval().unwrap();
        assert_eq!(
            cancelled,
            [true, false],
            "Retry cancels with bRetry, Continue without"
        );
    }

    // The contract's fanfare hides the HUD as it commences (its widget's
    // `CommenceFanfare`, inside `Hud.Fanfare:Commence`): the HUD's own
    // copy does that and shows it again as it closes, so this state's copy
    // passes nothing on and leaves its own count alone. The HQ's toggle
    // outside any HUD call still goes over.
    #[test]
    fn a_toggle_inside_a_hud_call_stays_with_the_hud() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            ran = 0
            MrxGuiManager = { ToggleHud = function(p, on, why) ran = ran + 1 end }
            Hud = { Fanfare = {
                Create = function() end,
                AddItem = function() end,
                Commence = function(self, t)
                    MrxGuiManager.ToggleHud(1, false)
                    if t.bBroken then error("broken") end
                end,
            } }
            "#,
        )
        .exec()
        .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(DIALOG_BOXES).exec().unwrap();
        lua.load("Hud.Fanfare:Commence({ fCallback = function() end })")
            .exec()
            .unwrap();
        let calls = hud_calls(&lua);
        let groups: Vec<_> = calls
            .iter()
            .map(|c| (c.group.as_str(), c.method.as_str()))
            .collect();
        assert_eq!(groups, [("Fanfare", "Commence")]);
        assert_eq!(lua.globals().get::<i64>("ran").unwrap(), 0);
        // Out of the call again, a toggle goes over as before.
        lua.load("MrxGuiManager.ToggleHud(1, true)").exec().unwrap();
        let calls = hud_calls(&lua);
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[1].group, "GuiManager");
        assert_eq!(lua.globals().get::<i64>("ran").unwrap(), 1);
        // And an error inside the call does not leave toggles cut off.
        let ok: bool = lua
            .load("return (pcall(function() Hud.Fanfare:Commence({ bBroken = true }) end))")
            .eval()
            .unwrap();
        assert!(!ok);
        assert!(
            !lua.globals()
                .get::<Option<bool>>("__m2_in_hud_call")
                .unwrap()
                .unwrap_or(false)
        );
    }

    // The HQ hides the HUD on entering (`MrxHq.GlobalEnter`: the
    // bootstrap's ToggleHud, which calls the manager's): one call for the
    // HUD, with its switch and reason, and the scripts' own still runs.
    #[test]
    fn the_hqs_hud_toggle_goes_to_the_hud_once() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            Hud = {}
            ran = 0
            MrxGuiManager = { ToggleHud = function(p, on, why) ran = ran + 1 end }
            MrxGuiBootstrap = { ToggleHud = function(p, on, why)
                MrxGuiManager.ToggleHud(p, on, why) end }
            "#,
        )
        .exec()
        .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(DIALOG_BOXES).exec().unwrap();
        lua.load(r#"MrxGuiBootstrap.ToggleHud(1, false, "briefing")"#)
            .exec()
            .unwrap();
        let calls = hud_calls(&lua);
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!(
            (calls[0].group.as_str(), calls[0].method.as_str()),
            ("GuiManager", "ToggleHud")
        );
        let Plain::Table(data) = &calls[0].data else {
            panic!("{:?}", calls[0].data);
        };
        assert!(data.contains(&(Plain::Text("bOn".into()), Plain::Bool(false))));
        assert!(data.contains(&(
            Plain::Text("sReason".into()),
            Plain::Text("briefing".into())
        )));
        assert_eq!(lua.globals().get::<i64>("ran").unwrap(), 1);
    }

    // The box's call keeps what it shows: its kind, title and options,
    // which autoplay reads to pick a contract on offer.
    #[test]
    fn an_open_box_keeps_its_kind_title_and_options() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            Hud = {}
            MrxGuiDialogBox = { DisplayDialogBox = function() end,
                DisplayScrollingDialogBox = function() end, Close = function() end }
            MrxGui = { DisplayDialogBox = MrxGuiDialogBox.DisplayDialogBox }
            "#,
        )
        .exec()
        .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(DIALOG_BOXES).exec().unwrap();
        lua.load(
            r#"MrxGui.DisplayDialogBox(1, "[Briefing.RootMenuDialog]",
                { "[OilCon020.Title]", "[Generic.Exit]" }, 1, function() end, {})"#,
        )
        .exec()
        .unwrap();
        let (method, title, first): (String, String, String) = lua
            .load(
                "for _, t in pairs(__m2_hud_callbacks) do \
                   if type(t) == 'table' and t.dialog then \
                     return t.method, t.data.sTitle, t.data.tOptions[1] end end",
            )
            .eval()
            .unwrap();
        assert_eq!(
            (method.as_str(), title.as_str(), first.as_str()),
            ("Display", "[Briefing.RootMenuDialog]", "[OilCon020.Title]")
        );
    }

    // The PDA the scripts find (the munitions laptop's): the HUD's, in its
    // own state, so a call on it is kept for the HUD with its arguments.
    #[test]
    fn a_call_on_the_pda_goes_to_the_huds() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            Hud = {}
            MrxGui = { GetWidgetByNameAndOwner = function() return nil end }
            "#,
        )
        .exec()
        .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(DIALOG_BOXES).exec().unwrap();
        lua.load(
            r#"local pda = MrxGui.GetWidgetByNameAndOwner("PDA", 1)
               pda:UpdateSupport("artillery", nil, 3)"#,
        )
        .exec()
        .unwrap();
        let calls = hud_calls(&lua);
        let call = calls
            .iter()
            .find(|c| c.group == "PdaWidget")
            .expect("a PDA call");
        assert_eq!(call.method, "UpdateSupport");
        let Plain::Table(args) = &call.data else {
            panic!("{:?}", call.data);
        };
        assert!(args.contains(&(Plain::Number(1.0), Plain::Text("artillery".into()))));
        assert!(args.contains(&(Plain::Number(3.0), Plain::Number(3.0))));
        assert!(args.contains(&(Plain::Text("n".into()), Plain::Number(3.0))));
    }

    // The scripts' own PDA (made by `MrxGuiManager.CreateGui` in their
    // state): its `UpdateSupport` is passed on to the HUD's too, and still
    // runs on their PDA (q736i: the laptop's call went to it alone).
    #[test]
    fn a_call_on_the_scripts_own_pda_goes_to_the_huds_too() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            Hud = {}
            own_pda = { got = nil }
            function own_pda:UpdateSupport(item, x, n) self.got = { item, n } end
            MrxGui = { GetWidgetByNameAndOwner = function(name) if name == "PDA" then return own_pda end end }
            "#,
        )
        .exec()
        .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(DIALOG_BOXES).exec().unwrap();
        let (item, n): (String, f64) = lua
            .load(
                r#"local pda = MrxGui.GetWidgetByNameAndOwner("PDA", 1)
                   pda:UpdateSupport("carpetbomb", nil, 1)
                   -- Found again, it is passed on once, not twice.
                   MrxGui.GetWidgetByNameAndOwner("PDA", 1)
                   return own_pda.got[1], own_pda.got[2]"#,
            )
            .eval()
            .unwrap();
        assert_eq!((item.as_str(), n), ("carpetbomb", 1.0));
        let calls: Vec<_> = hud_calls(&lua)
            .into_iter()
            .filter(|c| c.group == "PdaWidget" && c.method == "UpdateSupport")
            .collect();
        assert_eq!(calls.len(), 1);
    }

    // A starter on a prop is gone to only once she is seated in play;
    // one on foot at once.
    #[test]
    fn a_seated_starter_is_gone_to_once_seated_in_play() {
        assert!(talk_ready(false, false));
        assert!(!talk_ready(true, false));
        assert!(talk_ready(true, true));
    }

    // The flow's contracts are told from its jobs by their ids.
    #[test]
    fn flow_contracts_are_told_from_jobs() {
        assert!(is_flow_contract("OilCon020"));
        assert!(!is_flow_contract("PmcJob001"));
        assert!(!is_flow_contract("OilCon20"));
    }

    // The contract's active deliveries are read from their tasks' configs,
    // found below the current mission (OilCon020's gun drop: a place and
    // 15 m, flat, 1 of its pickups); inactive ones and other tasks aren't.
    #[test]
    fn active_deliveries_are_read_from_their_configs() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            Pg = { GetGuidByName = function(n) return ({ loc_GunDrop = 0xfa748 })[n] end }
            local function task(cfg, active, kids)
                return { GetConfig = function() return cfg end,
                         IsActive = function() return active end,
                         GetChildren = function() return kids or {} end }
            end
            local guns = task({ sModuleName = "MrxTaskObjectiveDeliver", vDestLoc = "loc_GunDrop",
                vTgtInclude = { 0x101, 0x102 }, nQuota = 1, fDist = 15, bXZOnly = true }, true)
            local old = task({ sModuleName = "MrxTaskObjectiveDeliver", vDestLoc = "loc_GunDrop" }, false)
            local steal = task({ sModuleName = "MrxTaskObjectiveAction" }, true, { guns })
            MrxPlayState = { GetCurrentMission = function() return task({}, true, { steal, old }) end }
            "#,
        )
        .exec()
        .unwrap();
        let found: mlua::Table = lua.load(CONTRACT_DELIVERIES).eval().unwrap();
        assert_eq!(found.raw_len(), 1);
        let d: mlua::Table = found.get(1).unwrap();
        assert_eq!(d.get::<u32>("dest").unwrap(), 0xfa748);
        assert_eq!(d.get::<f32>("dist").unwrap(), 15.0);
        assert!(d.get::<bool>("xz").unwrap());
        assert_eq!(d.get::<usize>("quota").unwrap(), 1);
        assert_eq!(d.get::<mlua::Table>("targets").unwrap().raw_len(), 2);
    }

    #[test]
    fn the_nearest_context_action_in_reach_is_offered() {
        // The HQ's exits stand at its doors, a floor up in the sky
        // (y 450); its starter's talk reaches 4 m.
        let actions = vec![
            (
                1,
                Some([0.0, 450.0, 0.0]),
                "[ContextAction.Exit]".into(),
                2.0,
            ),
            (
                2,
                Some([3.0, 450.0, 0.0]),
                "[ContextAction.Talk]".into(),
                4.0,
            ),
            (3, None, "[ContextAction.Exit]".into(), 2.0),
            (
                4,
                Some([1.0, 446.0, 0.0]),
                "[ContextAction.Exit]".into(),
                2.0,
            ),
        ];
        let at = |x: f32, y: f32| Vec3::new(x, y, 0.0);
        let near = |p| nearest_context(&actions, |_| None, p).map(|(g, _)| g);
        // Beside the exit: it, though the talk reaches too.
        assert_eq!(near(at(0.5, 450.0)), Some(1));
        // Nearer the starter.
        assert_eq!(near(at(2.5, 450.0)), Some(2));
        // Out of reach of all; one a floor below never offered.
        assert_eq!(near(at(10.0, 450.0)), None);
        assert_eq!(near(at(1.0, 446.0 - CONTEXT_RISE - 0.5)), None);
        assert_eq!(
            nearest_context(&actions, |_| None, at(0.0, 450.0)),
            Some((1, "[ContextAction.Exit]".to_owned()))
        );
    }

    /// Playtest item 56: no prompt beside an oil tank. Its script gives a
    /// reach of -3: within 3 m of its box, wherever its origin is.
    #[test]
    fn an_action_with_a_reach_below_zero_is_offered_about_its_objects_box() {
        let tag = "[ContextAction.TagFuel]";
        let tank = Vec3::new(100.0, 20.0, 50.0);
        let actions = vec![(7, Some(tank.to_array()), tag.to_owned(), -3.0)];
        // Hand-made: 5 m by 8.5 m, turned a quarter, so its long side
        // lies along x.
        let place = Mat4::from_rotation_translation(
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            tank,
        );
        let bounds = (Vec3::new(-2.5, 0.0, -4.25), Vec3::new(2.5, 3.0, 4.25));
        let by = |offset: Vec3| {
            nearest_context(
                &actions,
                |g| (g == 7).then_some((place, bounds)),
                tank + offset,
            )
        };
        let offered = Some((7, tag.to_owned()));
        // Beside it, up to 3 m off either side.
        assert_eq!(by(Vec3::new(0.0, 0.0, 3.0)), offered);
        assert_eq!(by(Vec3::new(7.2, 0.0, 0.0)), offered);
        assert_eq!(by(Vec3::new(0.0, 0.0, 5.4)), offered);
        assert_eq!(by(Vec3::new(7.3, 0.0, 0.0)), None);
        assert_eq!(by(Vec3::new(0.0, 0.0, 5.6)), None);
        // And over and under it.
        assert_eq!(by(Vec3::new(0.0, 5.9, 0.0)), offered);
        assert_eq!(by(Vec3::new(0.0, 6.1, 0.0)), None);
        assert_eq!(by(Vec3::new(0.0, -3.1, 0.0)), None);
        // Its box not known: from its place, as one with no reach given.
        let bare = |x: f32| nearest_context(&actions, |_| None, tank + Vec3::X * x);
        assert_eq!(bare(1.9), offered);
        assert_eq!(bare(2.1), None);
    }

    /// The game's HUD is given the prompt as the scripts wrote it, with
    /// its colour word; the bot is given a reach it can walk to.
    #[test]
    fn a_munitions_prompt_goes_to_the_hud_as_written() {
        let mut game = test_game();
        let mut link = linked(&mut game, false);
        let State::Running(mission) = &mut link.state else {
            panic!("the scripts run");
        };
        let tank = mission.spawn("Thing", [40.0, 3.0, 0.0]).unwrap();
        let add = format!("Pg.AddContextAction({tank}, '[neut]Tag it', -3)");
        mission.run(&add, "test").unwrap();
        game.scene.player = Some(crate::player::Player::new(41.0, 0.0, 0.0, None));
        (game.scene.player.as_mut().unwrap()).drop_at(Vec3::new(41.0, 3.0, 0.0));
        game.on_foot = true;
        link.tick(&mut game, 0.1);
        assert_eq!(game.context, Some((tank, "Tag it".to_owned())));
        let hud = game.hud_info(None);
        assert_eq!(hud.context_action.as_deref(), Some("[neut]Tag it"));
        let offers = link.offers(&game);
        let reach = offers.iter().find(|o| o.0 == tank).map(|o| o.2);
        assert_eq!(reach, Some(CONTEXT_REACH));
    }

    /// The scripts' turn reaches their props, not only their people.
    #[test]
    fn a_turn_by_the_scripts_reaches_a_prop() {
        let mut game = test_game();
        game.scene.world = Some(m2_engine::World::by_hand(Default::default()).unwrap());
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let guid = m2_game::api::FIRST_SPAWNED + 5;
        game.scene.props.show_for_test(guid, Vec3::ONE);
        let turn = Command::Turn { guid, yaw: 1.5 };
        obey(&mut game, &m, &mut Fleet::default(), &turn);
        let (p, _) = game.scene.props.get(guid).expect("shown");
        assert!(p.rotation.angle_between(Quat::from_rotation_y(1.5)) < 1e-3);
        assert_eq!(p.position, Vec3::ONE);
    }

    /// A munition pushed off its spot takes its prompt with it.
    #[test]
    fn a_moved_props_action_is_offered_where_it_has_got_to() {
        let mut game = test_game();
        let mut world = m2_engine::World::by_hand(Default::default()).unwrap();
        let guid = m2_game::api::FIRST_SPAWNED + 5;
        let was = Vec3::new(10.0, 1.0, 0.0);
        (game.scene.props).show_body_for_test(&mut world.physics, guid, was);
        let moved = was + Vec3::X * 20.0;
        let (_, ids) = game.scene.props.as_bodies().next().expect("a body");
        let body = ids[0];
        let quarter = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        (world.physics).move_debris(body, Mat4::from_rotation_translation(quarter, moved));
        game.scene.world = Some(world);
        let (place, _) = super::object_box(&game, guid).expect("shown");
        let to = Mat4::from_rotation_translation(quarter, moved);
        assert!(place.abs_diff_eq(to, 1e-4), "{place}");
        let actions = vec![(guid, Some(moved.to_array()), "Tag".to_owned(), -3.0)];
        let by = |at: Vec3| nearest_context(&actions, |g| object_box(&game, g), at).is_some();
        assert!(by(moved + Vec3::Z * 2.9));
        assert!(!by(was));
    }

    /// An island object put up as a prop has the prop's box.
    #[test]
    fn an_island_object_put_up_as_a_prop_has_its_box() {
        let mut game = test_game();
        let at = Vec3::new(4.0, 0.0, 2.0);
        let mut index = m2_engine::WorldIndex::default();
        index.objects.push(m2_engine::world::ObjectPlacement {
            entity: 77,
            model: 0,
            position: at,
            rotation: Quat::IDENTITY,
            named: false,
            fade: None,
            template: 0,
        });
        game.scene.world = Some(m2_engine::World::by_hand(index).unwrap());
        assert!(super::object_box(&game, 77).is_none(), "no model yet");
        let bounds = (Vec3::NEG_ONE, Vec3::splat(2.0));
        let key = crate::destruct::key(0);
        game.scene.props.show_box_for_test(key, at, 0, bounds);
        let (place, found) = super::object_box(&game, 77).expect("shown");
        assert_eq!((place.w_axis.truncate(), found), (at, bounds));
    }

    /// The box is that of the prop as it stands in play.
    #[test]
    fn a_props_box_is_found_for_its_action() {
        let mut game = test_game();
        game.scene.world = Some(m2_engine::World::by_hand(Default::default()).unwrap());
        let (at, bounds) = (Vec3::new(1.0, 2.0, 3.0), (Vec3::NEG_ONE, Vec3::splat(2.0)));
        game.scene.props.show_box_for_test(7, at, 0, bounds);
        let (place, found) = super::object_box(&game, 7).expect("shown");
        assert_eq!((place.w_axis.truncate(), found), (at, bounds));
        assert!(super::object_box(&game, 8).is_none());
    }

    use super::*;

    // A template the scripts named (the garage's `RTR (racing)`, at the
    // origin) is never loaded as a vehicle; a spawned or placed one is,
    // while alive.
    #[test]
    fn object_templates_are_not_loaded_as_vehicles() {
        let o = m2_game::api::Object::new("RTR (racing)", [0.0; 3]);
        assert!(!may_load_as_vehicle(
            m2_game::api::FIRST_TEMPLATE + 0x6c,
            &o
        ));
        assert!(may_load_as_vehicle(m2_game::api::FIRST_SPAWNED + 1, &o));
        assert!(may_load_as_vehicle(0x0014_3590, &o));
        let mut dead = o.clone();
        dead.alive = false;
        assert!(!may_load_as_vehicle(0x0014_3590, &dead));
    }

    #[test]
    fn she_is_put_on_dry_ground_not_on_the_sea() {
        // The sea at -36 everywhere; an island whose shore is 100 m east
        // of her (ground at -34 from x 100 on, the sea floor -50 before),
        // and a lagoon over it at -33.8 from x 100 to 120.
        let sea = -36.0;
        let ground = |x: f32, _z: f32| {
            Some(if x >= 100.0 {
                (-34.0, 1.0)
            } else {
                (-50.0, 1.0)
            })
        };
        let water = |x: f32, _z: f32| {
            Some(if (100.0..120.0).contains(&x) {
                -33.8
            } else {
                -36.0
            })
        };
        let at = dry_spot(Vec3::new(0.0, -36.0, 0.0), ground, water, sea).unwrap();
        // Out of the lagoon, on the ground past it, a metre over it.
        assert!(at.x >= 120.0, "{at}");
        assert!((at.y - -33.0).abs() < 1e-3, "{at}");
        // Already on dry ground: where she is.
        let here = dry_spot(Vec3::new(130.0, -34.0, 0.0), ground, water, sea).unwrap();
        assert_eq!(here, Vec3::new(130.0, -33.0, 0.0));
        // A slope too steep, or all sea: nowhere.
        assert!(dry_spot(Vec3::ZERO, |_, _| Some((-34.0, 0.5)), |_, _| None, sea).is_none());
        assert!(dry_spot(Vec3::ZERO, |_, _| Some((-50.0, 1.0)), |_, _| None, sea).is_none());
        // Ground under the waterline where no water is reported: still sea.
        assert!(dry_spot(Vec3::ZERO, |_, _| Some((-35.8, 1.0)), |_, _| None, sea).is_none());
    }

    #[test]
    fn the_object_sound_check_counts_its_charges_cue_only() {
        let mut check = ObjectSoundCheck {
            charge: Some(0x40),
            ..ObjectSoundCheck::default()
        };
        check.heard(0x40, false);
        check.heard(0x41, false);
        check.heard(0x40, false);
        check.heard(0x40, true);
        assert_eq!((check.started, check.stopped), (2, 1));
    }

    // VzaCon001's "Land on the beach": `vTgtInclude =
    // Player.GetAllCharacters()` read as no target ("quota 1 of 0
    // targets") after #507 made it the wildcard. It is her.
    #[test]
    fn a_player_wildcard_target_is_her() {
        use m2_game::events::{ALL_CHARACTERS, ANY_CHARACTER};
        assert_eq!(player_target(ALL_CHARACTERS, Some(1)), Some(1));
        assert_eq!(player_target(ANY_CHARACTER, Some(1)), Some(1));
        assert_eq!(player_target(ALL_CHARACTERS, None), None);
        assert_eq!(player_target(0x4000_0176, Some(1)), Some(0x4000_0176));
    }

    fn entry(model: u32, kind: &str, label: &str) -> CatalogueEntry {
        CatalogueEntry {
            model,
            kind: kind.into(),
            label: label.into(),
        }
    }

    #[test]
    fn a_ruin_prop_placed_by_its_models_name_is_no_vehicle() {
        let catalogue = [entry(1, "car", "global_veh_68valiant")];
        let none = Templates::default();
        assert!(
            template_models("_global_veh_ruin_68valiant 0x000d8eac", &none, &catalogue).is_empty()
        );
        assert!(template_models("68Valiant Wreck", &none, &catalogue).is_empty());
        // A script's car by that name still finds its model.
        assert_eq!(
            template_models("68Valiant 0x000fab16", &none, &catalogue).len(),
            1
        );
    }

    #[test]
    fn only_the_vehicles_near_her_count_against_the_most() {
        // Playtest 4: 37 loaded from the first contract, 4 km behind her
        // at the villa, left no room for the tank.
        let villa = Vec3::new(2625.0, -13.0, -953.0);
        let island = Vec3::new(-1500.0, 0.0, 600.0);
        let far = std::iter::repeat_n(island, 37);
        assert_eq!(in_play_near(far.clone(), villa), 0);
        let near = std::iter::repeat_n(villa + Vec3::X * 50.0, 3);
        assert_eq!(in_play_near(far.chain(near), villa), 3);
        assert_eq!(
            in_play_near([villa + Vec3::Z * (VEHICLE_REACH + 1.0)], villa),
            0
        );
    }

    // OilCon002's trucks 3 and 4 stand 315 and 366 m from its start, awake
    // to 510 m; the first, 564 m off, sleeps.
    #[test]
    fn a_vehicle_awake_past_the_reach_is_loaded() {
        let far = |m: f32| wanted_at(Vec3::X * m, Vec3::ZERO, 510.0).is_some();
        assert!(far(228.0) && far(315.0) && far(366.0));
        assert!(!far(564.0));
        // One that sleeps sooner is still loaded within the reach.
        let near = |m: f32| wanted_at(Vec3::X * m, Vec3::ZERO, 120.0).is_some();
        assert!(near(250.0) && !near(315.0));
        // One put away under the island is not, right below her or not.
        let hidden = |x: f32| wanted_at(Vec3::new(x, -40_000.0, 0.0), Vec3::ZERO, 510.0);
        assert!(hidden(0.0).is_none() && hidden(315.0).is_none());
    }

    #[test]
    fn the_scripts_sleeping_vehicles_are_told_to_the_traffic() {
        let mut w = m2_game::api::ScriptWorld::default();
        for g in [1, 2] {
            w.insert(g, m2_game::api::Object::new("A Truck", [0.0; 3]));
        }
        *w.objects.get_mut(&1).unwrap().awake = false;
        *w.objects.get_mut(&2).unwrap().awake = true;
        assert_eq!(asleep_of(&w, [1, 2, 3].into_iter()), [1].into());
    }

    #[test]
    fn far_vehicles_never_keep_a_near_one_from_loading() {
        // Nothing out: all of them.
        assert_eq!(may_load(&[10.0, 400.0, 500.0], 0, 0), 3);
        // As many far ones out as may be: the near one alone, one more in
        // all than that.
        assert_eq!(may_load(&[10.0, 400.0], 0, MAX_VEHICLES), 1);
        assert_eq!(may_load(&[400.0], 0, MAX_VEHICLES), 0);
        // The most near her out already: none.
        assert_eq!(may_load(&[10.0], MAX_VEHICLES, MAX_VEHICLES), 0);
    }

    #[test]
    fn cash_and_the_objective_tray_reach_the_hud_with_their_guids() {
        let lua = mlua::Lua::new();
        lua.load("Hud = { ResourceCounter = {}, ObjectiveTray = {}, Radar = function() end }")
            .exec()
            .unwrap();
        lua.globals()
            .set("me", m2_game::events::guid_value(1))
            .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(
            r#"Hud.ResourceCounter:SetCash({ vPlayer = me, nValue = 25000 })
            Hud.ObjectiveTray:SetSlotToText({ vPlayer = me, nSlot = 1, sText = "4" })"#,
        )
        .exec()
        .unwrap();
        let calls = hud_calls(&lua);
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].group, "ResourceCounter");
        let Plain::Table(cash) = &calls[0].data else {
            panic!("{:?}", calls[0].data);
        };
        assert!(cash.contains(&(Plain::Text("vPlayer".into()), Plain::Guid(1))));
        assert_eq!(calls[1].method, "SetSlotToText");
    }

    #[test]
    fn the_pdas_database_reaches_the_hud_as_pda_calls() {
        let lua = mlua::Lua::new();
        lua.load("Hud = {} Pda = { Database = {} }").exec().unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(
            r#"Pda.Database:SetFactionAttitude({ sName = "China", sTexture = "t", nAttitude = 60 })
            Pda.Database:AddLogEntry({ sText = "x" })"#,
        )
        .exec()
        .unwrap();
        let calls = hud_calls(&lua);
        let names: Vec<(&str, &str)> = calls
            .iter()
            .map(|c| (c.group.as_str(), c.method.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                ("Pda.Database", "SetFactionAttitude"),
                ("Pda.Database", "AddLogEntry")
            ]
        );
    }

    #[test]
    fn the_pda_maps_missions_and_blips_reach_the_hud_all_of_them() {
        // The scripts' calls as the world starts (`Pda.Map:AddMission`,
        // then each contract's and HQ's `:AddBlip`): hundreds at once.
        let lua = mlua::Lua::new();
        lua.load("Hud = {} Pda = { Map = {} }").exec().unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(
            r#"Pda.Map:AddMission({ sName = "PmcCon001", sLabel = "l", sFaction = "PMC" })
            for i = 1, 300 do
                Pda.Map:AddBlip({ sName = "b" .. i, nX = i, nY = -i, sMission = "PmcCon001",
                    sTexture = "icon_action_3_mc", sLabel = "l", sDesc = "d", sFaction = "PMC" })
            end
            Pda.Map:RemoveBlip({ sName = "b1" })
            Object = { GetPosition = function(g) return 10, 2, -30 end }
            Pda.Map:AddBlip({ sName = "on", uGuid = 5, nX = 0, nY = 0 })"#,
        )
        .exec()
        .unwrap();
        let t = std::time::Instant::now();
        let calls = hud_calls(&lua);
        eprintln!("{} calls copied in {:?}", calls.len(), t.elapsed());
        assert_eq!(calls.len(), 303);
        assert_eq!(
            (calls[0].group.as_str(), calls[0].method.as_str()),
            ("Pda.Map", "AddMission")
        );
        assert_eq!(calls[1].method, "AddBlip");
        assert_eq!(calls[301].method, "RemoveBlip");
        // One on an object: where the object is (x, and z as the map's y).
        let Plain::Table(on) = &calls[302].data else {
            panic!("{:?}", calls[302].data);
        };
        assert!(on.contains(&(Plain::Text("nX".into()), Plain::Number(10.0))));
        assert!(on.contains(&(Plain::Text("nY".into()), Plain::Number(-30.0))));
    }

    #[test]
    fn the_scripts_dialog_boxes_go_to_the_hud_and_the_pick_comes_back() {
        // The HQ's briefing menu: `MrxGui.DisplayDialogBox(owner, title,
        // options, default, callback, args, ...)`; the box's own module
        // stands in the mission's state until it is wrapped.
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            Hud = {}
            MrxGuiDialogBox = { DisplayDialogBox = function() error("drawn here") end,
                DisplayScrollingDialogBox = function() error("drawn here") end,
                Close = function() end }
            MrxGui = { DisplayDialogBox = MrxGuiDialogBox.DisplayDialogBox }
            "#,
        )
        .exec()
        .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(DIALOG_BOXES).exec().unwrap();
        lua.load(
            r#"
            picked = nil
            box = MrxGui.DisplayDialogBox(1, "[Briefing.RootMenuDialog]",
                { "[OilCon020.Title]", "[Generic.Exit]" }, 1,
                function(who, n) picked = { who, n } end, { "Fiona" }, 48, 36, "left")
            "#,
        )
        .exec()
        .unwrap();
        let calls = hud_calls(&lua);
        assert_eq!(calls.len(), 1);
        assert_eq!(
            (calls[0].group.as_str(), calls[0].method.as_str()),
            ("DialogBox", "Display")
        );
        assert!(calls[0].callback);
        let Plain::Table(data) = &calls[0].data else {
            panic!("{:?}", calls[0].data);
        };
        assert!(data.contains(&(
            Plain::Text("sTitle".into()),
            Plain::Text("[Briefing.RootMenuDialog]".into())
        )));
        // The HUD's pick: the callback, with its args and then the option.
        lua.load(choice_code(calls[0].seq, 2)).exec().unwrap();
        let (who, n): (String, i64) = lua.load("return picked[1], picked[2]").eval().unwrap();
        assert_eq!((who.as_str(), n), ("Fiona", 2));
        // The scrolling box (the contract's Accept) goes the same way, and
        // closing a box tells the HUD.
        lua.load(
            r#"s = MrxGuiDialogBox.DisplayScrollingDialogBox(1, "[OilCon020.Terms.Summary]",
                function(n) picked = n end, {}, false)
            s:Close()"#,
        )
        .exec()
        .unwrap();
        let calls = hud_calls(&lua);
        let methods: Vec<&str> = calls.iter().map(|c| c.method.as_str()).collect();
        assert_eq!(methods, ["Display", "Scroll", "Close"]);
        // Its fifth argument is whether it offers Change wager: false
        // stays false (it once went over as a table, which offered it).
        let Plain::Table(data) = &calls[1].data else {
            panic!("{:?}", calls[1].data);
        };
        assert!(data.contains(&(Plain::Text("bWager".into()), Plain::Bool(false))));
        // The wager's digit box, as the HQ's `_ChangeWager` calls it: the
        // HUD answers the value, or -1 - the value for a cancel.
        lua.load(
            r#"MrxGui.DisplayNumericBox = function() error("drawn here") end
            __m2_wrap_dialogs()
            local function n(...) MrxGui.DisplayNumericBox(1, "[Briefing.ChangeWagerQuery]", "",
                "$", ".0 K", 20000, 10000, 50000, 5, 3, 5,
                function(tag, v) picked = { tag, v } end, { "accept" },
                function(tag, v) picked = { tag, v } end, { "cancel" },
                48, 36, "right", "bottom", false) end
            n() n()"#,
        )
        .exec()
        .unwrap();
        let calls = hud_calls(&lua);
        let numeric: Vec<u64> = calls
            .iter()
            .filter(|c| c.method == "Numeric")
            .map(|c| c.seq)
            .collect();
        assert_eq!(numeric.len(), 2);
        let answer = |seq, v| {
            lua.load(choice_code(seq, v)).exec().unwrap();
            lua.load("return picked[1], picked[2]")
                .eval::<(String, i64)>()
                .unwrap()
        };
        assert_eq!(answer(numeric[0], 30000), ("accept".into(), 30000));
        assert_eq!(answer(numeric[1], -1 - 20000), ("cancel".into(), 20000));
    }

    #[test]
    fn the_scripts_hud_calls_are_kept_as_they_were_made() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            Hud = { Fanfare = {} }
            got = 0
            function Hud.Fanfare:AddItem(t) got = got + 1 end
            "#,
        )
        .exec()
        .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(
            r#"
            Hud.Fanfare:Create({ sType = "contract", fCallback = function() end })
            local item = { sDescription = "[Fanfare.Completion.Total]", nValue = 5 }
            Hud.Fanfare:AddItem(item)
            item.nValue = 7
            "#,
        )
        .exec()
        .unwrap();
        let calls = hud_calls(&lua);
        assert_eq!(calls.len(), 2);
        assert_eq!((calls[0].seq, calls[0].method.as_str()), (1, "Create"));
        // The callback is left out; the item is as it was when added.
        assert_eq!(
            calls[0].data,
            Plain::Table(vec![(
                Plain::Text("sType".into()),
                Plain::Text("contract".into())
            )])
        );
        let Plain::Table(item) = &calls[1].data else {
            panic!("{:?}", calls[1].data);
        };
        assert!(item.contains(&(Plain::Text("nValue".into()), Plain::Number(5.0))));
        // The call still reaches what was there.
        assert_eq!(lua.globals().get::<i64>("got").unwrap(), 1);
    }

    #[test]
    fn the_contract_fanfare_waits_until_called_back() {
        let lua = mlua::Lua::new();
        lua.load("Hud = { Fanfare = {}, SubtitleBuffer = {} }")
            .exec()
            .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        assert_eq!(waiting_fanfare(&lua), None);
        lua.load(
            r#"
            Hud.Fanfare:Create({ sType = "contract", fCallback = function() end })
            Hud.Fanfare:Commence({})
            Hud.SubtitleBuffer:AddMessage({ fCallback = function() end })
            "#,
        )
        .exec()
        .unwrap();
        // The fanfare's, not the subtitle's after it.
        assert_eq!(waiting_fanfare(&lua), Some(1));
        // Called back (as `MissionLink::hud_callback` does): no longer.
        lua.load("__m2_hud_callbacks[1] = nil").exec().unwrap();
        assert_eq!(waiting_fanfare(&lua), None);
    }

    #[test]
    fn only_guns_are_worded_and_the_rest_walked_over() {
        use m2_engine::pickup::{AMMUNITION, HEALTH, Leavings, PickupInfo};
        let info = |kind, heals, gives: Vec<(u32, u32)>| PickupInfo {
            kind,
            radius: 1.0,
            ammo: None,
            rounds: 0,
            walked: gives.clone(),
            gives,
            heals,
            icon: None,
            effect: None,
        };
        // The PC data's `Health Pickup` (50), `Ammo Pickup (Small)` (3
        // rounds and 3 health), `Ammo Pickup (Bullet)` (20 rounds).
        let (health, small, bullet) = (0x8000_6ea9, 0x8000_a286, 0x8000_233e);
        let db = Templates {
            leavings: Leavings {
                pickups: HashMap::from([
                    (health, info(HEALTH, 50, Vec::new())),
                    (small, info(AMMUNITION, 3, vec![(0x8000_4375, 3)])),
                    (bullet, info(AMMUNITION, 0, vec![(0x8000_4375, 20)])),
                ]),
                ..Leavings::default()
            },
            ..Templates::default()
        };
        let mut combat = combat::Combat::default();
        let lying = |template, weapon: Option<Weapon>| Leaves {
            template,
            weapon,
            ..Leaves::default()
        };
        assert_eq!(offer(&db, &combat, &lying(health, None)), Offer::Walk);
        assert_eq!(offer(&db, &combat, &lying(small, None)), Offer::Walk);
        assert_eq!(offer(&db, &combat, &lying(bullet, None)), Offer::Walk);
        // A box with a gun's model is still a box: its record says so.
        let boxed = lying(bullet, Some(Weapon::Rifle));
        assert_eq!(offer(&db, &combat, &boxed), Offer::Walk);
        // A soldier's `Assault Rifle`: "Equip" over her carbine, "Take
        // Ammo" once she carries one.
        let ak = lying(0x8000_436f, Some(Weapon::Rifle));
        combat.rifle.template = Some(0x8000_af91);
        assert_eq!(offer(&db, &combat, &ak), Offer::Equip);
        combat.rifle.template = Some(0x8000_436f);
        assert_eq!(offer(&db, &combat, &ak), Offer::TakeAmmo);
        // #1534: every weapon's own record names the same `Equipment`, so
        // it is no sign that she carries one; the grenade launcher is
        // "Equip" over her rifle, with her second slot empty.
        let (launcher, rifle, equipment) = (0x8000_6ea4, 0x8000_436f, 0x8000_436c);
        let gun = |ammo| PickupInfo {
            gives: vec![(equipment, 0), (ammo, 8)],
            walked: vec![(ammo, 8)],
            ..info(m2_engine::pickup::EQUIPMENT, 0, Vec::new())
        };
        let mut db = db;
        (db.leavings.pickups).extend([(launcher, gun(0x8000_6ea6)), (rifle, gun(0x8000_4375))]);
        let mgl = lying(launcher, Some(Weapon::GrenadeLauncher));
        assert_eq!(offer(&db, &combat, &mgl), Offer::Equip);
        assert_eq!(offer(&db, &combat, &ak), Offer::TakeAmmo);
        // A soldier's own grenade, with its equipment record, is no gun:
        // Brendan's decision (2026-12-29), not the 360 code's.
        let grenade = 0x8000_8a0b;
        (db.leavings.pickups).insert(grenade, gun(0x8000_2332));
        assert_eq!(offer(&db, &combat, &lying(grenade, None)), Offer::Walk);
    }

    #[test]
    fn a_soldiers_rifle_lies_loaded_and_gives_its_bullets_walked_over() {
        use m2_engine::pickup::{EQUIPMENT, Leavings, PickupInfo};
        use m2_engine::weapons::{Ammo, Arms, WeaponSpec};
        // The PC data's `Assault Rifle` (8000436f): an equipment record of
        // radius 1.5 and a record of 8 `Assault Rifle Bullet`, the ak47's
        // model. Its clip here is made up for the test.
        let (ak, bullet) = (0x8000_436f, 0x8000_0b01);
        let model = name_hash("global_weapon_ak47");
        let spec = WeaponSpec {
            template: ak,
            name: "Assault Rifle".into(),
            model: Some(model),
            class: Some(name_hash("Rifle")),
            clip_name: None,
            semi: false,
            rate_of_fire: 600.0,
            aim_ai: 15f32.to_radians(),
            clip: 30,
            reserve_clips: 8,
            pellets: 1,
            rounds_per_reload: 0,
            scatter: 1.0,
            ammo: Ammo {
                template: bullet,
                velocity: 300.0,
                max_velocity: 0.0,
                human_boost: 1.0,
                gravity: 0.0,
                damage: 10.0,
                damage_min: 10.0,
                falloff: (0.0, 0.0),
                dropoff: 1.0,
                hero: 1.0,
                key: None,
                blast: None,
                timer: None,
                timer_blast: None,
                homing: None,
                model: None,
                sticky: false,
                noise: None,
            },
            lock_on: None,
            seeker: None,
            pickup: Some(8),
            feel: Default::default(),
            hint: None,
            ui: None,
            assist: None,
            camera: None,
            scope: None,
        };
        let db = Templates {
            infos: HashMap::from([(
                ak,
                TemplateInfo {
                    model: Some(model),
                    vehicle: None,
                    engine: None,
                    person: false,
                    human: false,
                },
            )]),
            names: HashMap::from([
                (ak, "Assault Rifle".to_owned()),
                (bullet, "Assault Rifle Bullet".to_owned()),
            ]),
            leavings: Leavings {
                pickups: HashMap::from([(
                    ak,
                    PickupInfo {
                        kind: EQUIPMENT,
                        radius: 1.5,
                        ammo: None,
                        rounds: 0,
                        gives: vec![(bullet, 8)],
                        walked: vec![(bullet, 8)],
                        heals: 0,
                        icon: None,
                        effect: None,
                    },
                )]),
                ammo: HashMap::from([(ak, bullet)]),
                ..Leavings::default()
            },
            arms: Arms {
                weapons: HashMap::from([(ak, spec.clone())]),
                ..Arms::default()
            },
            ..Templates::default()
        };
        // Taken up: the rifle, with its 8 clips of bullets.
        let gun = pickup(&db, ak).unwrap();
        assert_eq!(
            gun,
            Leaves {
                template: ak,
                model: Some(model),
                reach: 1.5,
                weapon: Some(Weapon::Rifle),
                gun: Some(ak),
                gives: Some((Weapon::Rifle, 240)),
                ..Leaves::default()
            }
        );
        // Walked over with a rifle that fires its bullets: they are hers.
        let mut combat = combat::Combat::default();
        combat.rifle = combat::Rifle::from_spec(&spec);
        assert_eq!(refill(&db, &combat, &gun).rifle, 240);
        // With a rifle that fires another round: nothing; it is taken up.
        combat.rifle.template = Some(0x8000_0c01);
        combat.rifle.ammo = None;
        combat.rifle.model_hash = None;
        assert_eq!(refill(&db, &combat, &gun), combat::Refill::default());
        // The PC data's `Ammo Pickup (Small)` (8000a286): a record for each
        // of 18 rounds (the shotgun's first, the rifles' 3 clips) and one
        // of 3 health. With the rifle back, walked over, its bullets go to
        // the rifle and it heals; once the rifle is full the log says why
        // it lies.
        let (small, shotgun) = (0x8000_a286, 0x8000_56a0);
        let mut db = db;
        // Its marker: none from its `Pickup` records; its HUD picture once
        // it has a `WeaponUI` (the 360's marker queue looks there first).
        assert_eq!(gun.icon, None);
        let picture = name_hash("weapons_assault_rifle");
        db.arms.weapons.get_mut(&ak).unwrap().ui = Some(m2_engine::weapons::GunUi {
            icon: picture,
            reticle: 1,
            crosshair: true,
            reticle_type: 0,
            health_type: 0,
        });
        assert_eq!(pickup(&db, ak).unwrap().icon, Some(picture));
        let records = vec![(shotgun, 3), (bullet, 3)];
        db.leavings.pickups.insert(
            small,
            PickupInfo {
                kind: 1,
                radius: 1.0,
                ammo: Some(shotgun),
                rounds: 3,
                gives: records.clone(),
                walked: records,
                heals: 3,
                icon: None,
                effect: None,
            },
        );
        combat.rifle = combat::Rifle::from_spec(&spec);
        let small = pickup(&db, small).unwrap();
        assert_eq!((small.weapon, small.health), (None, 3.0));
        assert_eq!(refill(&db, &combat, &small).rifle, 90);
        combat.rifle_rounds.stored = combat.rifle.spare;
        let why = refusal(&db, &combat, &small);
        assert!(
            why.contains("Assault Rifle Bullet 3 to her Assault Rifle, full at 30+240 of 240"),
            "{why}"
        );
        assert!(
            why.contains("1 of 2 records for no weapon of hers"),
            "{why}"
        );
    }

    #[test]
    fn a_broken_supply_crate_leaves_a_grenade_launcher_and_rockets() {
        use m2_engine::pickup::{Leavings, PickupInfo};
        let info = |model| TemplateInfo {
            model,
            vehicle: None,
            engine: None,
            person: false,
            human: false,
        };
        let (crate_id, launcher, grenade, rockets, rpg, missile) = (
            0x8000_9ae9,
            0x8000_6ea4,
            0x8000_6ea6,
            0x8000_56dc,
            0x8000_437b,
            0x8000_4379,
        );
        let pickup = |ammo, rounds| PickupInfo {
            kind: 1,
            radius: 1.0,
            ammo: Some(ammo),
            rounds,
            gives: vec![(ammo, rounds)],
            walked: vec![(ammo, rounds)],
            heals: 0,
            icon: None,
            effect: None,
        };
        let db = Templates {
            by_name: HashMap::from([
                ("supply drop (gl)".to_owned(), info(Some(0x81c7_1c96))),
                ("ammo pickup (rocket)".to_owned(), info(Some(0x8e77_a04d))),
                ("rpg".to_owned(), info(Some(name_hash("global_weapon_rpg")))),
                (
                    "grenade launcher".to_owned(),
                    info(Some(name_hash("global_weapon_mgl"))),
                ),
            ]),
            names: HashMap::from([
                (crate_id, "Supply Drop (GL)".to_owned()),
                (rockets, "Ammo Pickup (Rocket)".to_owned()),
                (rpg, "RPG".to_owned()),
                (launcher, "Grenade Launcher".to_owned()),
                (missile, "Rocket".to_owned()),
                (0x8000_0003, "rocket".to_owned()),
            ]),
            leavings: Leavings {
                // Not a pickup, so not left for her.
                spawns: HashMap::from([(crate_id, vec![launcher, rockets, 0x8000_0001])]),
                pickups: HashMap::from([
                    (launcher, pickup(grenade, 3)),
                    (rockets, pickup(missile, 20)),
                ]),
                ammo: HashMap::from([(rpg, missile), (launcher, grenade)]),
                labels: HashMap::new(),
                soldiers: Default::default(),
            },
            ..Templates::default()
        };
        // The launcher, loaded with its 3 clips; the rockets, whose rounds
        // go by the weapons she carries when she comes to them.
        let left = leaves(&db, "Supply Drop (GL) 0x40000001");
        assert_eq!(
            left,
            [
                Leaves {
                    template: launcher,
                    model: Some(name_hash("global_weapon_mgl")),
                    reach: 1.0,
                    weapon: Some(Weapon::GrenadeLauncher),
                    gives: Some((Weapon::GrenadeLauncher, 18)),
                    // Their records are ammunition's: markers fading by the
                    // distance over the ground.
                    icon_flat: true,
                    ..Leaves::default()
                },
                Leaves {
                    template: rockets,
                    model: Some(0x8e77_a04d),
                    reach: 1.0,
                    weapon: None,
                    icon_flat: true,
                    ..Leaves::default()
                },
            ]
        );
        // Carrying the RPG (its template, the round it fires unread): 20
        // rockets, one a clip, by its model's link. The launcher is taken
        // up, not walked over.
        let mut combat = combat::Combat::default();
        combat.launcher.template = Some(rpg);
        assert_eq!(refill(&db, &combat, &left[1]).launcher, 20);
        assert_eq!(refill(&db, &combat, &left[0]), combat::Refill::default());
        // The launcher's own record names what refills it, whatever it
        // fires; a round of the same name as hers is hers, and a record
        // naming the weapon itself is for it.
        assert!(takes(&db, Some(launcher), Some(0x8000_0002), grenade));
        assert!(takes(&db, None, Some(0x8000_0003), missile));
        assert!(takes(&db, Some(rpg), None, rpg));
        assert!(!takes(&db, None, Some(0x8000_0002), missile));
        assert_eq!(records(&db, rockets), "[Rocket 20]");
        // Ammunition for no weapon of hers gives her nothing, but a weapon
        // comes loaded whatever its record names; a template that leaves
        // nothing, nothing at all.
        let mut db = db;
        db.leavings.ammo.clear();
        let left = leaves(&db, "Supply Drop (GL)");
        assert_eq!(left[0].gives, Some((Weapon::GrenadeLauncher, 18)));
        assert_eq!(refill(&db, &combat, &left[1]), combat::Refill::default());
        assert!(leaves(&db, "RPG").is_empty());
    }

    #[test]
    fn templates_find_their_vehicles() {
        let catalogue = [
            entry(1, "truck", "gr_veh_truck_m151"),
            entry(2, "truck", "vz_veh_truck_m151"),
            entry(3, "tank", "vz_veh_tank_amx30"),
            entry(4, "helicopter", "vz_veh_helicopter_alouetteiii"),
            entry(5, "transport", "global_veh_transport"),
            entry(6, "car", "civ_veh_car_van"),
        ];
        let models = |n: &str| -> Vec<u32> {
            vehicle_models(n, &catalogue)
                .iter()
                .map(|e| e.model)
                .collect()
        };
        assert_eq!(models("M151 Softtop (VZ) 0x0012abcd"), [2, 1]);
        assert_eq!(models("M151 Softtop (GL)"), [1, 2]);
        assert_eq!(models("AMX30"), [3]);
        // Not ground vehicles to drive.
        assert!(models("Alouette3 Transport (VZA Intro) (Driver)").is_empty());
        assert!(models("VZ Soldier 0x00000001").is_empty());
        assert!(models("Supply Drop (GL)").is_empty());
    }

    #[test]
    fn a_burnt_car_is_no_car_to_drive_and_a_vehicle_ruin_stands_wrecked() {
        let catalogue = [
            entry(1, "car", "global_veh_68valiant"),
            entry(2, "truck", "vz_veh_truck_m151"),
        ];
        let mut db = Templates::default();
        // `68Valiant_Ruin`: a burnt car of its own model, no vehicle
        // physics; `M151_Ruin`: the jeep's model and physics, `Health` 0.
        for (id, name, vehicle) in [
            (0x8000_6a30, "68Valiant_Ruin", None),
            (0x9000_01f6, "M151_Ruin", Some(VehicleKind::Car)),
        ] {
            let info = TemplateInfo {
                model: Some(id),
                vehicle,
                engine: None,
                person: false,
                human: false,
            };
            db.by_name.insert(name.to_ascii_lowercase(), info);
            db.infos.insert(id, info);
            db.names.insert(id, name.to_owned());
            db.ruined.insert(id);
        }
        // Its name's words (`68valiant`) found the Valiant to drive.
        assert_eq!(
            vehicle_models("68Valiant_Ruin 0x00133154", &catalogue).len(),
            1
        );
        assert!(template_models("68Valiant_Ruin 0x00133154", &db, &catalogue).is_empty());
        assert_eq!(
            template_models("M151_Ruin 0x000aef56", &db, &catalogue).len(),
            1
        );
        assert!(is_ruin(&db, "M151_Ruin 0x000aef56"));
        assert!(!is_ruin(&db, "M151 Softtop (VZ) 0x0012abcd"));
    }

    #[test]
    fn helicopters_their_pilots_fly_are_not_parked_for_her() {
        use m2_game::api::{Object, ScriptWorld};
        let heli = [entry(4, "helicopter", "vz_veh_helicopter_alouetteiii")];
        let tank = [entry(3, "tank", "vz_veh_tank_amx30")];
        let mut w = ScriptWorld::default();
        w.player = Some(1);
        w.insert(1, Object::new("Jennifer", [0.0; 3]));
        w.insert(
            10,
            Object::new("Alouette3 Transport (VZA Intro) (Driver)", [0.0; 3]),
        );
        w.insert(20, Object::new("AMX30", [0.0; 3]));
        // Empty, it is hers to take.
        assert!(!ai_flown(&w, 10, &heli));
        let mut pilot = Object::new("Pilot", [0.0; 3]);
        *pilot.vehicle = Some(10);
        w.insert(11, pilot);
        assert!(ai_flown(&w, 10, &heli));
        // A crewed ground vehicle is still parked; one she flies is hers.
        let mut driver = Object::new("Pilot", [0.0; 3]);
        *driver.vehicle = Some(20);
        w.insert(21, driver);
        assert!(!ai_flown(&w, 20, &tank));
        w.objects.remove(&11);
        *w.objects.get_mut(&1).unwrap().vehicle = Some(10);
        assert!(!ai_flown(&w, 10, &heli));
    }

    #[test]
    fn the_template_database_names_the_model_first() {
        let catalogue = [entry(1, "truck", "gr_veh_truck_m151")];
        let info = |model, vehicle| TemplateInfo {
            model,
            vehicle,
            engine: None,
            person: false,
            human: false,
        };
        let db = Templates {
            by_name: HashMap::from([
                (
                    "m151 softtop (vz)".to_owned(),
                    info(Some(0xabc), Some(VehicleKind::Car)),
                ),
                (
                    "amx30 (full)".to_owned(),
                    info(Some(0xdef), Some(VehicleKind::Tank)),
                ),
                (
                    "patrol boat (vz)".to_owned(),
                    info(Some(0x123), Some(VehicleKind::Boat)),
                ),
                (
                    "m151 softtop (gl)".to_owned(),
                    info(None, Some(VehicleKind::Car)),
                ),
            ]),
            ..Templates::default()
        };
        let models = |n: &str| -> Vec<(u32, String)> {
            template_models(n, &db, &catalogue)
                .into_iter()
                .map(|e| (e.model, e.kind))
                .collect()
        };
        // The database's model, whatever the case and the entity's id.
        assert_eq!(
            models("M151 Softtop (VZ) 0x0012abcd"),
            [(0xabc, "car".to_owned())]
        );
        assert_eq!(models("AMX30 (Full)"), [(0xdef, "tank".to_owned())]);
        // A boat floats.
        assert_eq!(models("Patrol Boat (VZ)"), [(0x123, "boat".to_owned())]);
        // Without a model in the database, the words find the catalogue's.
        assert_eq!(models("M151 Softtop (GL)"), [(1, "truck".to_owned())]);
    }

    /// The soft-top asked for by an object's name keeps that template, and
    /// takes no gun from the gun jeep sharing its model.
    #[test]
    fn a_soft_top_asked_for_is_not_armed_as_the_gun_jeep() {
        let info = TemplateInfo {
            model: Some(0xabc),
            vehicle: Some(VehicleKind::Car),
            engine: None,
            person: false,
            human: false,
        };
        let mut db = Templates {
            by_name: HashMap::from([
                ("m151 softtop (vz)".to_owned(), info),
                ("m151 .50cal (vz)".to_owned(), info),
            ]),
            names: HashMap::from([
                (0x8000_0001, "M151 Softtop (VZ)".to_owned()),
                (0x8000_0002, "M151 .50Cal (VZ)".to_owned()),
            ]),
            ..Templates::default()
        };
        db.arms.armaments.insert(
            0x8000_0002,
            m2_engine::weapons::Armament {
                mounts: vec![m2_engine::weapons::Mount {
                    link: 1,
                    weapon: 2,
                    hardpoint: 3,
                }],
                ..Default::default()
            },
        );
        let armed = |asked: &str| {
            let vehicle = &template_models(asked, &db, &[])[0];
            db.armament_for(&vehicle.label, vehicle.model).is_some()
        };
        assert!(!armed("M151 Softtop (VZ) 0x0012abcd"));
        assert!(armed("M151 .50Cal (VZ) 0x0012abcd"));
    }

    #[test]
    fn markers_fade_from_near_to_far() {
        // The first contract's: 2 m over its target, fading 5 m to 175 m.
        let mut m = MarkerView {
            at: Vec3::new(0.0, 2.0, 0.0),
            lift: 0.0,
            icon: "HUD_objective_deliverable".into(),
            colour: [255, 200, 0, 255],
            near: 5.0,
            far: 175.0,
            flat: false,
            size: 32.0,
            edge: -1.0,
            group: None,
            pulse: None,
        };
        assert_eq!(m.label(), "deliverable");
        // Close by it shows in full: the beta hid it within `near`.
        assert_eq!(m.alpha_from(Vec3::new(3.0, 2.0, 0.0)), 1.0);
        assert_eq!(m.alpha_from(Vec3::new(0.0, 2.0, 0.0)), 1.0);
        assert_eq!(m.alpha_from(Vec3::new(0.0, 2.0, 5.0)), 1.0);
        // Between, linear in the squared distance: at 100 m,
        // (175² - 100²) / (175² - 5²).
        let mid = m.alpha_from(Vec3::new(0.0, 2.0, 100.0));
        assert!((mid - 20_625.0 / 30_600.0).abs() < 1e-6, "{mid}");
        // Not linear in the distance itself (that would be 75/170).
        assert!((mid - 75.0 / 170.0).abs() > 0.1);
        // It thins further out, and is gone beyond `far`.
        assert!(m.alpha_from(Vec3::new(0.0, 2.0, 150.0)) < mid);
        assert_eq!(m.alpha_from(Vec3::new(0.0, 2.0, 175.0)), 0.0);
        assert_eq!(m.alpha_from(Vec3::new(0.0, 2.0, 175.5)), 0.0);
        assert_eq!(m.alpha_from(Vec3::new(0.0, 0.0, 200.0)), 0.0);
        // Height counts, unless it is "2D only".
        let above = Vec3::new(0.0, 202.0, 3.0);
        assert_eq!(m.alpha_from(above), 0.0);
        m.flat = true;
        assert_eq!(m.alpha_from(above), 1.0);
    }

    #[test]
    fn markers_without_a_fade_show_to_200_m_and_fade_out_by_300() {
        let m = MarkerView {
            at: Vec3::ZERO,
            lift: 0.0,
            icon: "HUD_objective_destroy".into(),
            colour: [255, 0, 0, 255],
            near: m2_game::hud::MARKER_NEAR,
            far: m2_game::hud::MARKER_FAR,
            flat: false,
            size: 32.0,
            edge: -1.0,
            group: None,
            pulse: None,
        };
        // 5 m off: shown (the beta's 5 m default hid it there).
        assert_eq!(m.alpha_from(Vec3::new(3.0, 0.0, 0.0)), 1.0);
        assert_eq!(m.alpha_from(Vec3::new(200.0, 0.0, 0.0)), 1.0);
        let a = m.alpha_from(Vec3::new(250.0, 0.0, 0.0));
        assert!((a - 27_500.0 / 50_000.0).abs() < 1e-6, "{a}");
        // Shown at 200 to 300 m, where the beta's 175 m hid it.
        assert!(m.alpha_from(Vec3::new(290.0, 0.0, 0.0)) > 0.0);
        assert_eq!(m.alpha_from(Vec3::new(301.0, 0.0, 0.0)), 0.0);
    }

    #[test]
    fn hud_calls_let_go_leave_the_new_ones_to_take() {
        let lua = mlua::Lua::new();
        // A list append that goes on from its own count, as the game's did
        // for this table once it was emptied: the calls must not depend on
        // it.
        lua.load("local n = 0; table.insert = function(t, v) n = n + 1; rawset(t, n, v) end")
            .exec()
            .unwrap();
        lua.load(HUD_CALLS).exec().unwrap();
        lua.load(
            r#"
            function add(n)
                for _ = 1, n do
                    __m2_hud_call_count = __m2_hud_call_count + 1
                    __m2_keep_hud_call({ seq = __m2_hud_call_count,
                        group = "Pda.Map", method = "AddBlip", data = {}, callback = false })
                end
            end
            "#,
        )
        .exec()
        .unwrap();
        let mut last = 0;
        for n in [3, 500, 1, 0, 5] {
            lua.load(format!("add({n})")).exec().unwrap();
            let new: Vec<u64> = hud_calls(&lua)
                .iter()
                .map(|c| c.seq)
                .filter(|&s| s > last)
                .collect();
            assert_eq!(new.len(), n, "after adding {n}: {new:?}");
            // Read by number, the same ones.
            let after: Vec<u64> = hud_calls_after(&lua, last).iter().map(|c| c.seq).collect();
            assert_eq!(after, new);
            last = new.last().copied().unwrap_or(last);
            let_go_hud_calls(&lua, last);
            assert!(hud_calls(&lua).is_empty());
        }
    }

    // A part-destroy check the run ends on without a verdict fails,
    // naming its step; its steps are logged once each.
    #[test]
    fn a_sat_blip_check_without_a_verdict_fails_at_the_end() {
        let mut check = SatBlipCheck::default();
        check.finish();
        assert!(check.done, "a run with no verdict ends failed");
    }

    #[test]
    fn a_spawn_height_check_without_a_verdict_fails_at_the_end() {
        let mut check = SpawnHeightCheck::default();
        check.finish();
        assert!(check.done, "a run with no verdict ends failed");
    }

    #[test]
    fn a_fling_check_without_a_verdict_fails_at_the_end() {
        let mut check = FlingCheck::default();
        check.finish();
        assert!(check.done, "a run with no verdict ends failed");
    }

    /// The fling check waits for her to stand on a contract, and has its
    /// verdict within the time its game check plays (`--mission-seconds`),
    /// even where no car ever comes up. The 10 s played without that option
    /// are not enough for it.
    #[test]
    fn a_fling_check_waits_for_the_contract_and_ends_within_its_play() {
        const DT: f32 = 1.0 / 60.0;
        let line = "--fling-check --mission --skip-to PmcCon001 --mission-seconds 125";
        let options: Vec<String> = line.split(' ').map(str::to_owned).collect();
        let options = crate::parse_args(&options).unwrap();
        assert!(options.fling_check && options.mission);
        let mut backend = m2_render::NullBackend::new();
        let mut scene = crate::Scene::new(&mut backend).unwrap();
        let mut world = m2_engine::World::by_hand(Default::default()).unwrap();
        world.physics.add_static(
            m2_engine::physics::StaticKey::Cell(1),
            &m2_engine::physics::CollisionShape::cuboid(Vec3::new(100.0, 1.0, 100.0)),
            -Vec3::Y,
            m2_math::glam::Quat::IDENTITY,
        );
        world.physics.step(DT);
        scene.world = Some(world);
        let mut player = crate::player::Player::new(0.0, 0.0, 0.0, None);
        player.landed = true;
        scene.player = Some(player);
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let mut check = FlingCheck::default();
        let mut play = |check: &mut FlingCheck, game: &Game, seconds: f32| {
            for _ in 0..(seconds / DT).round() as u32 {
                check.tick(game, &mut m, DT);
            }
            m.lua().clone()
        };
        let lua = play(&mut check, &game, 9.0);
        assert!(check.cars.is_empty(), "off a contract no car is made");
        lua.load(
            r#"MrxPlayState = {GetCurrentMission = function()
                return {GetName = function() return "PmcCon001Mission" end}
            end}
            WifMissionData = {GetMissionIndexFromId = function() return 1 end}"#,
        )
        .exec()
        .unwrap();
        play(&mut check, &game, 1.0);
        assert!(check.cars.is_empty(), "she has not stood there long");
        assert!(!check.done, "no verdict in the 10 s of a plain run");
        // Moved, she must stand there anew.
        game.scene.player.as_mut().unwrap().character.position.x += 50.0;
        play(&mut check, &game, FLING_STOOD - 0.5);
        assert!(check.cars.is_empty(), "she was only just put there");
        play(&mut check, &game, 1.0);
        assert_eq!(check.cars.len(), FLUNG.len());
        // Moved far off before they came up, she gets new ones there.
        let first = check.cars[0].guid;
        game.scene.player.as_mut().unwrap().character.position.x -= 101.0;
        play(&mut check, &game, FLING_STOOD + 0.5);
        assert_ne!(check.cars[0].guid, first);
        let played = 10.0 + 2.0 * FLING_STOOD + 1.0;
        play(&mut check, &game, options.mission_seconds - played);
        assert!(check.done, "its own verdict, not the run's end");
    }

    /// The weapons wager's four cars (PmcCon031), made as its script makes
    /// them, where it makes them, fly at their templates' speeds and come
    /// down in front of its recoilless rifles, which look along +z.
    #[test]
    fn the_wagers_cars_fly_from_where_its_script_makes_them() {
        use m2_engine::initial_velocity::InitialVelocity;
        use m2_math::glam::Quat;
        const DT: f32 = 1.0 / 60.0;
        // The nearer rifle to the first car, from the wager's layer.
        let rifle = Vec3::new(2759.3, -14.0, -854.1);
        // The ground there, read in the 360's terrain cells: a level lawn,
        // and the slope past its edge the fourth car is made over, along
        // that car's way. (z, height), the same all along x.
        const LAWN: f32 = -14.04;
        const GROUND: [(f32, f32); 7] = [
            (-1000.0, LAWN),
            (-745.0, LAWN),
            (-740.0, -14.4),
            (-730.0, -17.1),
            (-720.0, -20.7),
            (-710.3, -23.9),
            (-700.0, -24.7),
        ];
        let mut index = m2_engine::world::WorldIndex::default();
        for (i, (name, _, velocity)) in FLUNG.into_iter().enumerate() {
            let id = 0x8000_0100 + i as u32;
            index.template_db.names.insert(id, name.into());
            let launch = InitialVelocity {
                linear_local: velocity,
                angular: Vec3::Y * 15.0,
                ..Default::default()
            };
            index.template_db.initial_velocities.insert(id, launch);
        }
        let mut backend = m2_render::NullBackend::new();
        let mut scene = crate::Scene::new(&mut backend).unwrap();
        let mut world = m2_engine::World::by_hand(index).unwrap();
        // A mesh seen from above, as a terrain cell is.
        let across = GROUND.map(|(z, y)| [Vec3::new(2600.0, y, z), Vec3::new(2900.0, y, z)]);
        let strips: Vec<_> = (0..GROUND.len() as u32 - 1)
            .map(|i| 2 * i)
            .flat_map(|i| [[i, i + 2, i + 1], [i + 1, i + 2, i + 3]])
            .collect();
        world.physics.add_static(
            m2_engine::physics::StaticKey::Cell(1),
            &m2_engine::physics::CollisionShape::mesh(across.as_flattened(), &strips).unwrap(),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        world.physics.step(DT);
        scene.world = Some(world);
        scene.catalogue = Some(Default::default());
        scene.player = Some(crate::player::Player::new(rifle.x, rifle.z, 0.0, None));
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let mut fleet = Fleet::default();
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let guids = FLUNG.map(|(name, at, _)| {
            let guid = m.spawn(name, at.to_array()).unwrap();
            let mut spec = crate::npc::tests::tank(Default::default());
            (spec.kind, spec.tracked, spec.mass) = ("car".into(), false, 1500.0);
            // Its springs, from its template's `_CarPhysicsV2`: the first
            // and third cars are made with their wheels in the lawn, and
            // the springs push them up out of it.
            let (strength, damping, stretch, squeeze, radius) = if name.starts_with("L300") {
                ((25.0, 23.0), (1.6, 1.6), (0.07, 0.07), (0.1, 0.1), 0.32)
            } else {
                ((45.0, 45.0), (3.0, 3.0), (0.1, 0.1), (0.2, 0.2), 0.37)
            };
            spec.tuning.springs = Some(m2_engine::tuning::Springs {
                strength,
                damping,
                stretch,
                squeeze,
                extra: if name.starts_with("L300") { 0.15 } else { 0.0 },
                gravity_factor: if name.starts_with("L300") { 2.0 } else { 1.7 },
                radius: (radius, radius),
            });
            for w in &mut spec.wheels {
                (w.radius, w.centre.y, w.steers) = (radius, radius, w.centre.z > 0.0);
            }
            game.scene.vehicles.push(crate::scene::ParkedVehicle {
                spec,
                model: crate::npc::tests::empty_model(),
                id: None,
                wrecked: false,
                guid: Some(guid),
                spot: None,
                crew: Vec::new(),
                turret: 0.0,
                hijack_nodes: Vec::new(),
                door_turns: Vec::new(),
                gun: 0.0,
                aims: Vec::new(),
                rolled: 0.0,
                fake_wheels: None,
                fired: 0,
                mg_fired: 0,
                mount_fired: Vec::new(),
                damage: 0.0,
                hit: 0.0,
                parts: None,
                loose: Vec::new(),
                debris_thrown: false,
                gone: false,
            });
            guid
        });
        fleet.sync(&mut game, &mut m, &[]);
        let ids: Vec<_> = (game.scene.vehicles.iter())
            .map(|v| v.id.expect("placed"))
            .collect();
        for (&id, (name, at, velocity)) in ids.iter().zip(FLUNG) {
            let physics = &game.scene.world.as_ref().unwrap().physics;
            let from = physics.vehicle_transform(id).unwrap().w_axis.truncate();
            assert!(from.distance(at) < 1e-2, "{name} at {from}");
            let v = physics.vehicle_velocity(id);
            assert!(v.distance(velocity) < 1e-3, "{name} goes off at {v}");
            // Its 15 radians a second, held to what a body may turn.
            let spin = physics.vehicle_spin(id).y;
            assert!((spin - m2_engine::physics::MAX_ANGULAR_SPEED).abs() < 1e-3);
        }
        // A second on, each is where a thrown body would be: the fourth just
        // so, those made on or in the lawn moved a little by their wheels.
        for _ in 0..60 {
            fleet.sync(&mut game, &mut m, &[]);
            game.scene.world.as_mut().unwrap().physics.step(DT);
        }
        for (&id, (name, at, velocity)) in ids.iter().zip(FLUNG) {
            let physics = &game.scene.world.as_ref().unwrap().physics;
            let now = physics.vehicle_transform(id).unwrap().w_axis.truncate();
            let want = at + velocity - Vec3::Y * (0.5 * m2_engine::physics::WORLD_GRAVITY);
            println!("{name}: {now:.1} after 1 s, {want:.1} as thrown");
            let off = if at.y < LAWN - 1.0 { 0.1 } else { 2.0 };
            assert!(now.distance(want) < off, "{name} at {now}, not {want}");
        }
        // All come down on the lawn in front of the rifles, 40 to 80 m out.
        let mut down = [None; 4];
        for _ in 0..240 {
            let world = game.scene.world.as_mut().unwrap();
            world.physics.step(DT);
            for (&id, down) in ids.iter().zip(&mut down) {
                let now = world.physics.vehicle_transform(id).unwrap().w_axis;
                if now.y < LAWN + 1.0 {
                    down.get_or_insert(now.truncate().with_y(rifle.y) - rifle);
                }
            }
        }
        for (down, (name, ..)) in down.into_iter().zip(FLUNG) {
            let ahead = down.expect("it comes down");
            println!("{name}: comes down {ahead:.1} from the rifle");
            assert!(ahead.z > ahead.x.abs(), "{name} {ahead}");
            assert!((40.0..80.0).contains(&ahead.length()), "{name} {ahead}");
        }
        // And stay on it.
        for (&id, (name, ..)) in ids.iter().zip(FLUNG) {
            let physics = &game.scene.world.as_ref().unwrap().physics;
            let y = physics.vehicle_transform(id).unwrap().w_axis.y;
            assert!((LAWN - 1.0..LAWN + 4.0).contains(&y), "{name} at {y}");
        }

        // Moved by the scripts, one is placed there and left standing.
        let to = Vec3::new(rifle.x + 100.0, LAWN, rifle.z);
        m.lua()
            .globals()
            .set("flung", m2_game::events::guid_value(guids[0]))
            .unwrap();
        m.run(
            &format!("Object.SetPosition(flung, {}, {}, {})", to.x, to.y, to.z),
            "a flung car moved",
        )
        .unwrap();
        for c in m.take_commands() {
            obey(&mut game, &m, &mut fleet, &c);
        }
        fleet.sync(&mut game, &mut m, &[]);
        let id = game.scene.vehicles[0].id.expect("placed again");
        let physics = &game.scene.world.as_ref().unwrap().physics;
        let at = physics.vehicle_transform(id).unwrap().w_axis.truncate();
        assert!(at.distance(to) < 1.0, "{at}");
        assert_eq!(physics.vehicle_velocity(id), Vec3::ZERO);
    }

    #[test]
    fn a_part_destroy_check_without_a_verdict_fails_at_the_end() {
        let mut c = super::PartDestroyCheck::default();
        c.waiting("destroy its nodes", 25.0);
        assert_eq!(c.step, "destroy its nodes");
        c.waiting("destroy its nodes", 25.0);
        assert!(!c.done);
        c.finish();
        assert!(c.done);
        // Once done, nothing more.
        c.finish();
        assert!(c.done);
    }

    // The worst case (found at the deadline, judged 30 s on) ends inside
    // the 120 s run the merge queue gives it; the help comes before the
    // deadline, in order.
    #[test]
    fn a_part_destroy_check_fits_in_a_two_minute_run() {
        use super::PartDestroyCheck as C;
        const { assert!(C::FIND_BY + C::JUDGE_AFTER < 120.0) };
        const { assert!(C::DAMAGE_AFTER < C::JUDGE_AFTER) };
    }

    /// A thing a layer places under a name of its own is carried as the
    /// template it was placed as: the magnet takes nothing without a
    /// model (JetCon001's bombs).
    #[test]
    fn a_placed_load_goes_by_its_template() {
        let bomb = "Munitions (Bunker Buster)";
        let info = m2_engine::TemplateInfo {
            model: Some(0xbbc0),
            vehicle: None,
            engine: None,
            person: false,
            human: false,
        };
        let db = Templates {
            by_name: HashMap::from([(bomb.to_ascii_lowercase(), info)]),
            ..Templates::default()
        };
        let mut w = m2_game::api::ScriptWorld::default();
        for (g, name) in [(1, "JetCon001_BunkerBuster01"), (2, bomb), (3, "a_spot")] {
            w.objects
                .insert(g, m2_game::api::Object::new(name, [0.0; 3]));
        }
        w.placed_as.insert(1, bomb.to_owned());
        w.placed_as.insert(3, "unknown".to_owned());
        let model = |g| load_of(&w, &db, &[], g).expect("in the world").model;
        assert_eq!(model(1), Some(0xbbc0));
        assert_eq!(model(2), Some(0xbbc0));
        assert_eq!(model(3), None);
        assert!(load_of(&w, &db, &[], 4).is_none());
    }

    /// `Vehicle.SetParts` as a tower's script calls it reaches the parts of
    /// the tower shown.
    #[test]
    fn a_scripts_set_parts_reaches_the_tower() {
        use m2_engine::vehicle_parts::Part;
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(
            scene,
            crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
        );
        let mission = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let props = &mut game.scene.props;
        props.show_for_test(7, Vec3::ZERO);
        let template = props.template_of(7).unwrap();
        let lamp = Part {
            kind: 3,
            node: 0x20,
            effect: 0,
        };
        props.switch_parts.insert(template, vec![lamp]);
        for on in [false, true] {
            let c = Command::Vehicle(VehicleCommand::Part {
                vehicle: 7,
                part: 3,
                on,
            });
            obey(&mut game, &mission, &mut Fleet::default(), &c);
            assert_eq!(game.scene.props.lamps_for_test(7), [(0x20, on)]);
        }
    }

    /// PmcCon031's script turns her aim mode off for the whole contract:
    /// her carbine keeps its reticle (inferred: in the original no HUD code
    /// was found to read the flag). Her weapons put away, as the HQ does, she has
    /// none.
    #[test]
    fn the_aim_mode_leaves_her_reticle_and_empty_hands_take_it() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let mut backend = m2_render::NullBackend::new();
        let mut scene = crate::Scene::new(&mut backend).unwrap();
        scene.world = Some(m2_engine::World::by_hand(Default::default()).unwrap());
        let mut player = crate::player::Player::new(0.0, 0.0, 0.0, None);
        player.landed = true;
        scene.player = Some(player);
        let mut game = Game::new(scene, crate::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        game.on_foot = true;
        let mut after = |script: &str| {
            m.run(script, "a contract").unwrap();
            for c in m.take_commands() {
                obey(&mut game, &m, &mut Fleet::default(), &c);
            }
            game.hud_info(None).crosshair.is_some()
        };
        let me = "Player.GetLocalCharacter()";
        assert!(after("Player.SetAimMode(Player.GetLocalPlayer(), false)"));
        assert!(!after(&format!("Human.DisableWeapons({me})")));
        assert!(after(&format!("Human.EnableWeapons({me})")));
    }
}
