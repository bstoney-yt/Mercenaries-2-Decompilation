//! `m2-alpha`: the native game, playing from the player's own install.
//!
//! ```text
//! m2-alpha [--install <dir>] [--spawn <x>,<z>] [--model <hash>]... [--gait <gait>]
//!          [--config <file>]
//!          [--size <w>x<h>] [--vsync on|off] [--fullscreen] [--double-sided] [--fly]
//!          [--display windowed|borderless|exclusive] [--refresh <hz>]
//!          [--sea <metres>]
//!          [--screenshot <out.ppm> [--drive | --fight]] [--write-config]
//! ```
//!
//! Settings come from `m2-alpha.toml` (in the working directory or beside
//! the executable) and the command line overrides them. `--write-config`
//! prints a settings file with every option at its current value.
//! `--screenshot` renders one frame without opening a window, for checking
//! a machine's GPU setup.
//!
//! Right now this opens a window on the island, streamed from the install
//! around the player: Jennifer on foot with a third-person camera
//! (`--spawn` picks where to start; the default is the PMC's headquarters,
//! where free roam begins after the first contract). WASD
//! runs, Shift sprints, Left Ctrl held walks, Space jumps (the PC game's
//! keys, [`input`]). E gets in and out of
//! vehicles: in free roam also those parked ahead of the spawn, with a
//! mission only those the layers and scripts place (WASD drive, Space
//! brakes, R rights an overturned one). F4 switches to a
//! free-flying camera and back (`--fly` starts flying): WASD/Space/C fly,
//! Shift speeds up. With `--model` it shows those models on a ground grid
//! instead, characters playing the game's locomotion clips in place (N
//! steps through idle, walk, run and sprint; `--gait` picks the first).
//! A click captures the mouse (F2 lets it go), F11 or Alt+Enter toggles
//! fullscreen ([`display`]), F3 toggles back-face culling, Escape releases
//! the mouse, then quits.
//!
//! `--screenshot` on the island waits for the ground, lands the player and,
//! with `--gait walk|run|sprint`, runs her forward for three seconds before
//! taking the picture, printing where she got to. With `--drive` she gets
//! in the nearest parked vehicle instead and drives it forward; with
//! `--fight` she shoots the nearest soldier, fires a rocket at a vehicle and
//! throws a grenade.
//!
//! Built with `--features windowed` (the play builds) it is a windowed
//! program: Windows opens no console with it, the log goes to
//! `last-run.log` ([`errlog`]) and a start that fails says so in a message
//! box. Without it (the default, for the dev scripts) it stays a console
//! program.

// No console window with a windowed build.
#![cfg_attr(all(windows, feature = "windowed"), windows_subsystem = "windows")]

mod action_prompt;
mod alarm_log;
#[cfg(target_os = "android")]
mod android;
mod autoplay;
mod autoplay_check;
mod bars;
mod beam_check;
mod bench;
mod bike_bars_check;
mod bike_log;
mod binoculars;
mod blip;
mod boarding;
mod breakables;
mod cache;
mod camera;
mod camera_check;
mod camera_log;
mod car_pad;
mod carry_check;
mod cheats;
mod combat;
mod combat_music_check;
mod config;
mod coop;
mod coupled_guns_check;
mod cover;
mod crew_gun_check;
mod death;
mod decal_draw;
mod destruct;
mod disguise;
mod display;
mod drive_controls;
mod drop_zones;
mod drops;
mod drown_check;
mod entrance_marker;
mod errlog;
mod fanfare_check;
mod fence_sight_check;
mod flicker;
mod flights;
mod flow;
mod frametimes;
mod game;
mod game_icon;
mod gamehud;
mod gps;
mod gps_check;
mod grapple;
mod gunner_wander_check;
mod gunships;
mod halt;
mod hands;
mod held;
mod held_watch;
mod hero;
mod hijack;
mod hijack_camera;
mod hijack_camera_log;
mod homing;
mod input;
mod jobs;
mod jump_check;
mod jump_fire_check;
mod keytable;
mod knockdown_check;
mod ladders;
mod loading;
mod local_time;
mod low_health_check;
mod low_roof_check;
mod marker_models;
mod mem_log;
mod mines;
mod mission;
mod mounted_gun_check;
mod movie;
mod moving;
mod multiply;
mod npc;
mod orders;
mod pad;
mod padtable;
mod paradrop_check;
mod part_wear;
mod particles;
mod passers_by_check;
mod path_hints;
mod paths;
mod pause;
mod pda_check;
mod pda_map;
mod ped_panic;
mod photo;
mod pickup_marker;
mod placed;
mod player;
mod prompt_row;
mod props;
mod puppet;
mod pursuers;
mod raised_vehicle_check;
mod raw;
mod reinforce;
mod requests;
mod restart_check;
mod ride;
mod ridehijack;
mod right_tank_check;
mod roads;
mod roof_edge_check;
mod round_check;
mod route;
mod save;
mod scene;
mod scenes;
mod scripted_prop_check;
mod sea_check;
mod shell;
mod shopcheck;
mod slung_tank_check;
mod social;
mod soldier_round_check;
mod sound;
mod spans;
mod spawn_fade_check;
mod spawn_log;
mod spray_check;
mod stack;
mod startup;
mod strikes;
mod structure_check;
mod stumble_check;
mod subtitles;
mod support;
mod support_press;
mod tank_camera_log;
mod tank_pad;
mod touch;
mod touch_break;
mod traffic;
mod traffic_log;
mod ui;
mod unload;
mod used_spawner_check;
mod vehicle_lines;
mod vehicle_round_check;
mod vehicle_sounds_check;
mod walk_check;
mod walk_over_check;
mod warmup;
mod winch_check;
mod winch_lift;
mod winches;

use crate::hero::Hero;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context as _, bail};
use m2_engine::memory::Held;
use m2_engine::physics::PLANE_SPEED;
use m2_engine::{Gait, Install, WorldSettings};
use m2_render::gpu::WgpuBackend;
use m2_render::{DrawQueue, RenderBackend};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
#[cfg(not(target_os = "android"))]
use winit::window::CursorGrabMode;
use winit::window::{Window, WindowId};

use camera::FlyCamera;
use config::Config;
use game::Game;
use input::{Action, Input};
use player::Intent;
use scene::Scene;

/// Simulation rate; rendering runs as fast as presentation allows.
const TICK: Duration = Duration::from_nanos(1_000_000_000 / 60);
/// How long `--newgame-cover-check` waits for the intro (invented).
const COVER_CHECK_LIMIT: Duration = Duration::from_secs(240);
/// How long `--launch-check` waits for play to start (invented).
const LAUNCH_CHECK_LIMIT: Duration = Duration::from_secs(240);
/// Seconds of play before `--save-check` saves (invented: the island and
/// the scripts' first steps are in by then).
const SAVE_CHECK_AFTER: f32 = 20.0;
/// How near a start `--load-check` wants her (or the saved place for
/// it to count as restored), metres (invented).
const WORLD_CHECK_METRES: f32 = 10.0;
/// Longest real time a single frame may advance the simulation by, so a
/// stall (dragging the window, a breakpoint) doesn't fast-forward the game.
const MAX_FRAME: Duration = Duration::from_millis(250);
/// How far off people's clip sounds (foley, footsteps) are heard, metres:
/// as far as those sounds carry.
const CUE_REACH: f32 = 35.0;

#[derive(Debug, Default)]
struct Options {
    config_path: Option<PathBuf>,
    install: Option<PathBuf>,
    models: Vec<u32>,
    /// With `--model`: a clip for each model to play instead of a gait,
    /// or to hold still this many seconds in.
    clips: Vec<(u32, Option<f32>)>,
    /// With `--model`: degrees to turn the models (90 shows their side).
    turn: f32,
    spawn: Option<(f32, f32)>,
    /// `--face-deg <d>` with `--screenshot` on foot: she starts facing
    /// that way, degrees from +z towards +x (90 is +x), the camera behind
    /// her, so a gait walks her that way.
    face_deg: Option<f32>,
    /// Who to play (`--hero`), over the settings'.
    hero: Option<Hero>,
    /// Online co-op (`--host`, `--join <invite>`), with `--coop-local`
    /// and `--name`.
    coop: Option<coop::Setup>,
    /// With `--screenshot` and co-op: seconds of play together before
    /// the picture (default 30).
    coop_seconds: f32,
    /// Weapons to start with, by template name (`--gun`, repeated:
    /// `Shotgun`, `Stinger`, `C4`).
    guns: Vec<String>,
    gait: Option<Gait>,
    double_sided: bool,
    /// `--bench <seconds>`: fly the [`bench::Route`] headless for so long
    /// and log the frame rate and where the time goes.
    bench: Option<f32>,
    fly: bool,
    /// The developer's keys in the whole game's launch too (`--dev`): the
    /// free camera, quick save and load, culling, the gait cycle.
    dev: bool,
    /// With `--alpha` (or `--mission --movies --screenshot`): the scripts'
    /// skip mode ends once their start has run (the default), rather than
    /// staying on for the session (`--skip-mode-on`). Left on, the flow
    /// skips the fade before the villa's closing movie and the move into
    /// the PMC HQ, and Fiona's Talk never comes.
    skip_mode_off: bool,
    /// The scripts' "player joined" callback is not called for her
    /// (`--no-script-join`; [`m2_game::mission::Mission::set_script_join`]).
    /// It is by default, as the 360 does: the scripts make her interface
    /// and watch for her death in it, so without it her death reaches no
    /// script. `--script-join` asks for the default.
    no_script_join: bool,
    /// With `--mission`: the story skipped to this contract the game's
    /// developer way, and whether to its briefing (`--skip-to <id>[,briefing]`).
    skip_to: Option<(String, bool)>,
    /// With `--skip-to` a job: she is put this far from its nearest
    /// target once it is tracked (`--job-near <m>`, a test shortcut).
    job_near: Option<f32>,
    drive: bool,
    /// With `--drive`: back up flat out instead of driving ahead, and
    /// log the fastest it backs up (`drive: reverse`).
    drive_reverse: bool,
    /// With `--screenshot` on foot: jump just before the picture.
    jump: bool,
    /// With `--screenshot` on foot: press jump ten times a second all the
    /// way (a player spamming it), each take-off in the log.
    jump_spam: bool,
    /// With `--screenshot` on foot: throw a grenade just before it.
    throw: bool,
    /// With `--screenshot` on foot: bash just before it.
    bash: bool,
    /// With `--screenshot` on foot: change the rifle's clip just before it.
    reload: bool,
    /// With `--bash`: the clip (by hash) to bash with, rather than the one
    /// chosen.
    bash_clip: Option<u32>,
    /// With `--jump`, `--throw` or `--bash`: seconds before the picture she
    /// starts.
    lead: Option<f32>,
    fight: bool,
    /// `--shuffle-test`: a soldier standing aimed while she steps round
    /// him ([`shuffle_test`]).
    shuffle_test: bool,
    /// With `--screenshot`: rocket the nearest fuel tank or barrel.
    blast: bool,
    /// With `--blast`: shoot it with the rifle instead.
    blast_rifle: bool,
    /// With `--screenshot`: rocket the nearest building until it comes
    /// down, at most this many rockets.
    demolish: Option<u32>,
    /// With `--drive`: park the vehicle facing the nearest thing of this
    /// kind it breaks or shoves (fence, plant, lamp, box) and drive
    /// straight through it.
    plough: Option<String>,
    /// With `--drive`: wreck it at speed at the end and watch it stop.
    wreck: bool,
    /// `--wreck-rider-check`: her car (a Ridgeline and a semi too, where
    /// loaded) wrecked under her, her throw and landing checked against
    /// the 360's (`wreck-rider-check:` lines, [`wreck_rider_check`]).
    wreck_rider_check: bool,
    /// `--exit-land-check`: she gets out of the car she drives and must
    /// land at once, whatever streams ([`exit_land_check`]).
    exit_land_check: bool,
    /// `--sunk-exit-check`: she gets out of cars partly or wholly under
    /// the ground and must not end up under it ([`sunk_exit_check`]).
    sunk_exit_check: bool,
    /// `--menu-use-check`: the use key beside a hijackable vehicle with
    /// the support menu open, then shut ([`menu_use_check`]).
    menu_use_check: bool,
    /// `--crawl-exit-check`: she crawls out of her car on its side and on
    /// its roof to a clear spot and gets up ([`crawl_exit_check`]).
    crawl_exit_check: bool,
    /// `--roof-edge-check`: a soldier keeps to a roof no way leads off, and
    /// out of her car past its edge she falls ([`roof_edge_check`]).
    roof_edge_check: bool,
    /// `--pda-pause-check`: the world stands while she has the PDA open
    /// ([`pda_pause_check`]).
    pda_pause_check: bool,
    /// `--no-blast-check`: a chain cannon's round (no blast) fired at a
    /// soldier ([`no_blast_check`]).
    no_blast_check: bool,
    /// `--pipelines-check`: with `--screenshot`, the first frame drawn
    /// must log the pipelines it made ([`pipelines_check`]).
    pipelines_check: bool,
    /// `--pipeline-warm-check`: with `--screenshot`, no pipeline may be
    /// built by a draw once play has begun ([`warmup::verdict`]).
    pipeline_warm_check: bool,
    /// `--pipeline-cache-dir`: where the pipelines' list and the driver's
    /// cache are kept, instead of the settings' folder ([`warmup`]).
    pipeline_cache_dir: Option<PathBuf>,
    /// With `--drive` and `--wreck` or `--shoot-up`: get out of the wreck,
    /// walk to the fuel can it left and take it (testing).
    fuel_check: bool,
    /// `--ragdoll-check`: the ragdoll camera driven by a scripted look,
    /// offscreen, PASS/FAIL against the 360 ([`game::ragdoll_check`]).
    ragdoll_check: bool,
    /// `--fanfare-check`: the contract-complete panel closed with Enter
    /// ([`fanfare_check`]).
    fanfare_check: bool,
    /// `--combat-music-check`: the score by the scripts' own states, with
    /// soldiers aware of her and without ([`combat_music_check`]).
    combat_music_check: bool,
    /// `--sea-check`: the sea's foam over a flat bed, offscreen
    /// ([`sea_check`]).
    sea_check: bool,
    /// `--pda-check`: the PDA's map opened, panned and zoomed with
    /// objectives on it ([`pda_check`]).
    pda_check: bool,
    /// `--gps-check`: her GPS route's lines on the PDA's map
    /// ([`gps_check`]).
    gps_check: bool,
    /// `--gps-route-check`: how the minimap draws her GPS route
    /// ([`gps_check::run_look`]).
    gps_route_check: bool,
    /// `--knockdown-check`: people knocked down out of the game's clips,
    /// offscreen, against their ragdoll's limits ([`knockdown_check`]).
    knockdown_check: bool,
    /// `--beam-check`: a searchlight's beam by night and day, offscreen
    /// ([`beam_check`]).
    beam_check: bool,
    /// `--round-check`: what is seen of guns' rounds in flight, offscreen
    /// ([`round_check`]).
    round_check: bool,
    /// `--spray-check`: boats' own spray as they go over open water
    /// ([`spray_check`]).
    spray_check: bool,
    /// `--soldier-round-check`: how fast soldiers' rounds and hers fly
    /// ([`soldier_round_check`]).
    soldier_round_check: bool,
    /// `--bike-bars-check`: whether motorbikes' handlebars are drawn turning
    /// ([`bike_bars_check`]).
    bike_bars_check: bool,
    /// `--crew-gun-check`: which guns of crewed vehicles fire at her
    /// ([`crew_gun_check`]).
    crew_gun_check: bool,
    /// `--mounted-gun-check`: whether the wager's three mounted guns are
    /// drawn and show their reticles, and hers after ([`mounted_gun_check`]).
    mounted_gun_check: bool,
    /// `--vehicle-round-check`: how fast her vehicles' shells and rockets
    /// fly, and an AI gunner's ([`vehicle_round_check`]).
    vehicle_round_check: bool,
    /// `--vehicle-sounds-check`: each vehicle's idle, pull, brake and
    /// handbrake, in its data and as ours plays them
    /// ([`vehicle_sounds_check`]).
    vehicle_sounds_check: bool,
    /// `--gunner-wander-check`: how far apart a crewed gun truck's rounds
    /// at her go ([`gunner_wander_check`]).
    gunner_wander_check: bool,
    /// `--coupled-guns-check`: how many rounds real vehicles' coupled guns
    /// and pods fire at a shot and a second ([`coupled_guns_check`]).
    coupled_guns_check: bool,
    /// `--binocular-check`: the binoculars driven by a scripted look and
    /// zoom, offscreen, PASS/FAIL against the 360 ([`binoculars::check`]).
    binocular_check: bool,
    /// `--back-blast-check`: which way the RPG's back blast goes
    /// ([`particles::back_blast_check`]).
    back_blast_check: bool,
    /// `--papers-check`: whether the drifting papers, which the game draws
    /// as a model, are drawn as squares ([`particles::papers_check`]).
    papers_check: bool,
    /// `--camera-check <kind>`: the pad's cameras driven by a scripted
    /// stick, offscreen, PASS/FAIL against the 360 ([`camera_check`]).
    camera_check: Option<String>,
    /// `--wreck-blast-check`: the car she drives is wrecked with her
    /// 5.9 m off, and its flight and her health are logged against the
    /// 360's (`wreck-blast-check:` lines, [`wreck_blast_check`]).
    wreck_blast_check: bool,
    /// `--blast-repeat-check`: the car she drives is wrecked and watched:
    /// no explosion effect may start again or be held on it
    /// ([`blast_repeat_check`]).
    blast_repeat_check: bool,
    /// `--wreck-blast-at <m>`: how far from the car's middle
    /// `--wreck-blast-check` stands her.
    wreck_blast_at: Option<f32>,
    /// `--survival-check`: her health clamp and survival mode on the
    /// game's own code, offscreen ([`combat::survival_check`]); then exit.
    survival_check: bool,
    /// `--log-check`: the log's own check ([`errlog::check`]); then exit.
    log_check: bool,
    /// `--quit-limit-check`: a quit that gets stuck ([`unload::check`]).
    quit_limit_check: Option<unload::Stuck>,
    /// With `--drive`: stop and put this many rifle rounds into its parts.
    shoot_up: Option<u32>,
    /// With `--drive`: fire from the next seat with a weapon (put there
    /// directly: no key moves her in play).
    gunner: bool,
    /// With `--drive`: a vehicle whose name holds this.
    vehicle: Option<String>,
    /// With `--drive`: swing the camera this far (radians) before the picture.
    look: f32,
    /// With `--screenshot`: how many of the nearest spawns to list.
    list_spawns: usize,
    /// With `--fight`: seconds to wait after it before the picture; with
    /// `--blast`, after the rocket's blast.
    fight_wait: f32,
    /// With `--screenshot`: seconds of play to watch the traffic for.
    traffic: Option<f32>,
    /// A line for each road car every 0.1 s of game time to this file
    /// ([`traffic_log`]).
    traffic_log: Option<PathBuf>,
    /// With `--screenshot` on foot: face this way (radians from +z towards
    /// +x) before the picture.
    face: Option<f32>,
    /// With `--screenshot` on foot: tilt the camera this far (radians)
    /// before the picture, to frame the sky.
    pitch: Option<f32>,
    /// With `--screenshot` on foot: hold the weapon up to aim at the end.
    aim: bool,
    /// With `--screenshot` on foot: the weapon she has up.
    weapon: Option<combat::Weapon>,
    /// With `--screenshot` on foot: switch to the other weapon (`--lead`
    /// seconds before the picture), or pick a weapon up then.
    switch: bool,
    pickup: bool,
    /// Weapons held as worked out from the hands (`--grip hands`), not
    /// on the hand's attach node as posed.
    hands_grip: bool,
    /// With `--screenshot` on foot: take the picture close up, from her
    /// right and a little ahead, at chest height, to see her hands.
    closeup: bool,
    /// With `--screenshot` on foot: take the picture close up from behind
    /// her, to see what hangs on her back.
    behind: bool,
    /// `--flicker-check`: with `--screenshot` on foot, pan past the
    /// nearest tree and measure flicker ([`flicker::check`]); exits 0 on a
    /// PASS, 1 on a FAIL.
    flicker_check: bool,
    /// `--flicker-grass`: the same, looking down at the nearest ground
    /// clump.
    flicker_grass: bool,
    /// With `--screenshot` on foot: give her this weapon in the
    /// launcher's place without taking it up (`--slung gl`: the crate's
    /// grenade launcher on her back while the carbine is up).
    slung: Option<combat::Weapon>,
    /// With `--screenshot`: cast rays around where she stands and list
    /// what they hit, to find unseen obstacles.
    probe: bool,
    /// `--riders`: seat the vehicles' riders before the picture.
    riders: bool,
    /// `--take` (with `--riders`): she takes the nearest seated driver's
    /// vehicle before the picture.
    take: bool,
    /// With `--aim` (or `--drive --look`): fire just before the picture.
    fire: bool,
    /// `--fire-rounds N`: after the `--fire` shot, she holds the main gun's
    /// trigger long enough for N more shells, then the coax's for 3 s,
    /// and every vehicle round is logged (`vfire round:`).
    fire_rounds: Option<u32>,
    /// `--homing-check`: her vehicle is seen by every homing weapon.
    homing_check: bool,
    /// `--paradrop-check`: with `--mission`, the Allied paradrop plane is
    /// put 100 m over her and its drop followed to PASS or FAIL.
    paradrop_check: bool,
    /// `--gravity-check`: measure the physics world's gravity ([`gravity_check`]).
    gravity_check: bool,
    /// `--vehicle-gravity-check`: her vehicle's fall in the air by its
    /// template's gravity scale ([`vehicle_gravity_check`]).
    vehicle_gravity_check: bool,
    /// `--toss-check crash|exit`: (turns on --drive) her vehicle into a
    /// wall, or left at 17.5 m/s, against the 360's toss ([`toss_check`]).
    toss_check: Option<String>,
    /// `--runover-check`: (turns on --drive) her vehicle driven into her
    /// on foot at set speeds, against the 360's proxy contact damage
    /// ([`runover_check`]).
    runover_check: bool,
    /// `--slow-push-check`: (turns on --drive) her vehicle driven slowly
    /// into someone standing ([`slow_push_check`]).
    slow_push_check: bool,
    /// `--ditch-check`: (turns on --drive) out of her car at 18 m/s and
    /// what she plays on foot after ([`ditch_check`]).
    ditch_check: bool,
    /// `--autoplay-check <scene>`: (some turn on --drive) one of the
    /// autoplayer's rules in a spawned scene ([`autoplay_check`]).
    autoplay_check: Option<String>,
    /// `--stagger-check`: her stagger's exemptions ([`stagger_check`]).
    stagger_check: bool,
    /// `--stumble-check`: what her body plays while a blast moves her
    /// ([`stumble_check`]).
    stumble_check: bool,
    /// `--disguise-check`: her vehicle disguise and a run-over
    /// ([`disguise_check`]).
    disguise_check: bool,
    /// `--provoked-disguise-check`: soldiers she provoked, and her disguise
    /// as their faction ([`provoked_disguise_check`]).
    provoked_disguise_check: bool,
    /// With `--screenshot` on foot: hits she takes just before the
    /// picture, from these directions (degrees clockwise from where the
    /// camera looks), to see the HUD's hit arcs.
    hit_from: Vec<f32>,
    /// With `--screenshot`: seconds the game's HUD runs before the
    /// picture (2, or 0.5 with `--hit-from`).
    hud_seconds: Option<f64>,
    /// With `--screenshot`: the picture is of the loading screen this many
    /// seconds after it came up (as at the start, the island loading).
    loading_seconds: Option<f64>,
    /// With `--screenshot`: the loading screen comes up over the world
    /// (its wipe plays) and the picture is this many seconds after; with
    /// a second number the screen is let go then (its wipe back plays)
    /// and the picture is that many seconds later.
    loading_wipe: Option<(f64, Option<f64>)>,
    /// With `--screenshot` on foot: call a Satellite Guided Bomb on the
    /// spot ahead of her, the picture with the support menu open (menu),
    /// through the satellite's view, with the timing wheel up, or after
    /// the bomb lands.
    satellite: Option<SatelliteShot>,
    /// With `--screenshot`: the picture with her PDA open.
    pda: bool,
    /// With `--screenshot` on foot: the picture through her binoculars at
    /// this zoom, their screen up ([`binoculars`]).
    binoculars: Option<u8>,
    /// With `--screenshot`: the picture with the game's pause menu open,
    /// `--pda-key`'s keys typed into it one by one.
    pause: bool,
    /// With `--pda`: keys pressed (Flash key codes, 36 the map's current
    /// contract, 87 W to move the map) half way through the HUD's run and
    /// held to its end.
    pda_keys: Vec<i32>,
    /// Clicks among them (`--pda-click x,y`, screen pixels): the key slot
    /// each takes, and where.
    pda_clicks: Vec<(usize, [f32; 2])>,
    /// With `--pda`: the pad's right stick held this far up (`--pda-zoom y`,
    /// -1 to 1) for the HUD's whole run: the map's zoom.
    pda_zoom: f32,
    /// With `--mission --screenshot`: take the picture from this far from
    /// the nearest marker, looking at it.
    mission_look: Option<f32>,
    /// With `--screenshot`: take the picture from this far from the
    /// pickup lying nearest her, looking down at it.
    look_pickup: Option<f32>,
    mission: bool,
    mission_drivers: Vec<(String, String)>,
    /// `--answer-prompts`: with `--mission` and no `--autoplay`, the
    /// prompts of a hijack the scripts play are answered at once, for a
    /// test scene.
    answer_prompts: bool,
    /// Every hijackable vehicle is crewed by this human template, to test
    /// hijacking ([`hijack`]) before the island's vehicles have crews.
    hijack_crew: Option<String>,
    /// `--support`: support items to stock and call in once the scripts
    /// run, as if bought, for testing.
    support: Vec<String>,
    /// `--shop-check all|<key,...>`: with `--mission`, every support item
    /// (or those) bought and called in, one after another
    /// ([`shopcheck`]), for testing.
    shop_check: Option<Vec<String>>,
    /// `--shop-key <s>`: with `--mission --after-contract`, the shop key
    /// pressed this many seconds after the contract is done (the store
    /// screen, [`open_store`]), for testing.
    shop_key: Option<f32>,
    /// `--cheat-check`: with `--mission`, every cheat of the menu tried
    /// once she is ashore ([`cheats::Check`]), for testing.
    cheat_check: bool,
    /// `--console-cheat-check`: the same for the console cheat codes
    /// ([`cheats::ConsoleCheck`]).
    console_cheat_check: bool,
    /// `--bombs`: with `--mission --autoplay`, whenever she drives a
    /// vehicle with a bomb bay, she drops a bomb every two seconds, for
    /// testing.
    bombs: bool,
    /// `--cheat-menu <page>`: with `--screenshot`, the cheat menu up at
    /// that page, over plain black.
    cheat_menu: Option<cheats::Tab>,
    /// With `--screenshot --drive`: hijack the vehicle instead of getting
    /// in, answering every prompt at once.
    hijack: bool,
    /// `--autoplay-avoid <id>[,<id>...]`: contracts autoplay leaves on
    /// offer (testing: a story run moves on past a contract it failed to
    /// finish in a few tries, taking the others the flow offers).
    autoplay_avoid: Vec<String>,
    /// `--grapple`: she may grapple without the scripts' leave (testing;
    /// with `--screenshot --drive --hijack`, she grapples to the nearest
    /// crewed helicopter from 40 m and hijacks it).
    grapple: bool,
    /// With `--mission`: try every placed pickup, crate and emplaced gun
    /// as the layers put them out ([`placed::check`]), for testing.
    placed_check: bool,
    /// Every minute of the run, and at its end, how many people were
    /// placed in the air and how many a fall hurt or killed soon after
    /// ([`npc::spawn_check_line`]), for testing.
    spawn_check: bool,
    /// With `--mission`: once the scripts offer a context action whose
    /// prompt reads this (`exit`, `talk`), put her at its object and take
    /// it with the use key, logging where she is after
    /// ([`context_check`]), for testing.
    context: Option<String>,
    /// With `--mission`: the keys pressed in a dialog box the scripts put
    /// up (`up`, `down`, `accept`, `back`, comma-separated), for testing.
    dialog_keys: Option<String>,
    /// `--press-support-at`: where the support key is pressed
    /// ([`support_press`]).
    press_support_at: Vec<support_press::Place>,
    /// `--store-keys <code,...>`: with `--mission`, the pad keys pressed
    /// in turn while the shop's store screen is up (16 is its B).
    store_keys: Vec<i32>,
    /// With `--mission`: the game's HUD runs whenever a dialog box of the
    /// scripts is up, and each box is pictured a second and a half after
    /// it opens (`<out>-dialog<seq>.ppm`), for comparing the menus.
    dialog_shots: bool,
    /// `--hud-play`: with `--mission`, the game's HUD runs every frame
    /// from the start, as in play, not only after the contract: for the
    /// HUD's events log (`hud events at ..`) over the route.
    hud_play: bool,
    /// With `--mission --dialog-shots`: each Flash movie the scripts' HUD
    /// widgets start is pictured a second and a half after it starts
    /// (`<out>-flash-<movie>-<widget>.ppm`): the shop's `store`.
    flash_shots: bool,
    /// With `--mission --after-contract`: the seconds after the contract
    /// is done at which the scene and the game's HUD are pictured
    /// (`<out>-late<s>.ppm`), for comparing its end screens.
    late_shots: Vec<f32>,
    /// `--mission-shots <s>,<s>...` with `--mission --screenshot`: the
    /// scene at those seconds of play (`<out>-t<s>.ppm`, zero-padded so
    /// they sort), for side-by-side comparisons with footage.
    mission_shots: Vec<f32>,
    /// `--record <from>,<to>[,<fps>]` with `--mission --screenshot`: every
    /// frame of play from `from` to `to` seconds at `fps` (default 30), as
    /// numbered pictures in `<out>-rec/` (`000000.ppm`...), for trailers and
    /// side-by-side clips. Offscreen and on the fixed tick, so a run records
    /// the same frames each time.
    record: Option<Record>,
    /// With `--screenshot` on foot and `--gait`: she goes on this long
    /// (seconds, default 3), logging where she is each second.
    walk_seconds: Option<f32>,
    /// `--jump-check`: her feet at take-off ([`jump_check`]).
    jump_check: bool,
    /// `--low-health-check`: the red at low health ([`low_health_check`]).
    low_health_check: bool,
    /// `--low-roof-check`: swum in under a quay ([`low_roof_check`]).
    low_roof_check: bool,
    /// `--structure-check`: what each kind of structure loses to each
    /// weapon class, against the damage table ([`structure_check`]).
    structure_check: bool,
    /// `--drown-check` with `--mission --skip-to OilCon020`: who dies in
    /// deep water and who swims ([`drown_check`]).
    drown_check: bool,
    /// `--passers-by-check` with `--mission`: people walk a city street
    /// ([`passers_by_check`]).
    passers_by_check: bool,
    /// `--spawn-fade-check` with `--mission`: traffic comes up over its
    /// time ([`spawn_fade_check`]).
    spawn_fade_check: bool,
    /// `--walk-check`: steps lost with the stick held ([`walk_check`]).
    walk_check: bool,
    /// `--jump-fire-check` ([`jump_fire_check`]).
    jump_fire_check: bool,
    /// `--knock-nearest <s>` with `--screenshot` on foot: that many
    /// seconds in, she is put 1.2 m from the nearest person, facing
    /// them, and bashes them a fifth of a second after; then each second
    /// what that person does is logged (knock-check lines). With `r`
    /// after the seconds (`4r`) they are run into instead, by a car that
    /// is not there (1.5 t at 6 m/s, as the vehicles' ram is taken): for
    /// checking a knockdown without playing a contract. With `k` they are
    /// knocked down at once, unhurt (a knockdown's own time, for the limp
    /// body and the getting up); with `s` they take a light direct hit
    /// from her that leaves them alive (for a stagger). The nearest
    /// soldier is picked if there is one, else the nearest person.
    knock_nearest: Option<(f32, KnockHow)>,
    /// `--check-node-damage <s>` with `--screenshot`: that many seconds
    /// into play, the scripts' vehicle nearest her whose template gives
    /// node health has a node sent a share of 1 by
    /// `ObjectState.SendDamage`; `nodedamage` lines log its health before
    /// and after and the message the node took.
    check_node_damage: Option<f32>,
    /// `--check-building-damage <s>` with `--screenshot`: that many
    /// seconds into play, the scripts' object nearest her (not a vehicle)
    /// whose template gives node health has every node sent a share of 1,
    /// one at a time, until it is destroyed; `buildingdamage` lines log
    /// its node and object health and whether it was.
    check_building_damage: Option<f32>,
    /// `--part-destroy-check`: the island fortress's nodes destroyed by
    /// the scripts, each part's `DestroyMsg` through its state machine
    /// ([`mission::PartDestroyCheck`]).
    part_destroy_check: bool,
    /// `--sat-blip-check`: the satellite bomb's radar square on and off by
    /// the game's own scripts ([`mission::SatBlipCheck`]).
    sat_blip_check: bool,
    /// `--spawn-height-check`: the height the scripts' pursuit helicopters
    /// start at ([`mission::SpawnHeightCheck`]).
    spawn_height_check: bool,
    /// `--check-shots <s>,<s>...` with `--screenshot` on foot: the scene
    /// is pictured at those seconds in too (`<out>-at<s>.ppm`).
    check_shots: Vec<f32>,
    /// `--use-nearest <s>` with `--screenshot` on foot: that many seconds
    /// in, the usable thing with seats nearest her calls the person
    /// nearest it over at once (whatever its timer and the candidate
    /// rules say); then each second where that person is at (use-check
    /// lines).
    use_nearest: Option<f32>,
    /// `--face-test <s>` with `--screenshot` on foot: that many seconds
    /// in, the nearest person (and she) says a line for 3 s, then shows
    /// `Angry`; their face's weights are logged every tenth of a second
    /// for 8 s (face-check lines), as are hers.
    face_test: Option<f32>,
    /// `--people-watch` with `--screenshot` on foot: each second, how
    /// many people are in play by what they are doing, and the nearest
    /// five's state, clip and distance (people-watch lines).
    people_watch: bool,
    /// In play (the window, not `--screenshot`): open the pause menu as
    /// Escape would, this many seconds after play begins. For testing what
    /// pausing asks of the sound (the pause music).
    pause_at: Option<f32>,
    /// `--newgame-cover-check`: in the window, New Game is started as
    /// soon as the front end is up; each frame logs the cover's state, and
    /// the run ends at the intro movie with PASS or FAIL ([`cover::Check`]).
    newgame_cover_check: bool,
    /// `--new-game` or `--load-slot <n>` (the launcher's Play): what the
    /// front end does as soon as it is up, as its own New Game or Load
    /// Game would.
    start: Option<flow::Start>,
    /// `--launch-check`: with `--new-game` or `--load-slot`, the run ends
    /// once play has started from it, PASS if it started as asked (the
    /// save read and its hero up, or a new game as the `--hero`), FAIL on
    /// anything else or after [`LAUNCH_CHECK_LIMIT`].
    launch_check: bool,
    /// `--quit-check`.
    quit_check: bool,
    /// `--restart-check`, or `--restart-check-empty` (`restart_empty` too),
    /// which never looks for the game's files.
    restart_check: bool,
    restart_empty: bool,
    /// `--save-check <slot>`: with `--screenshot --mission`, once the
    /// scripts have run [`SAVE_CHECK_AFTER`] seconds the game is saved to
    /// that pause-menu slot in the 360's record layout, read back and its
    /// fields compared with what was saved; PASS or FAIL, and the run ends.
    save_check: Option<u32>,
    /// `--load-check` (`--save-check-no-world` still names it): with
    /// `--load <save> --screenshot --mission`, [`SAVE_CHECK_AFTER`] seconds
    /// into the load her place, health, rifle rounds and the scripts' clock
    /// are compared with run A's note ([`CheckNote`]); PASS when she is
    /// back at a start, at full health and ammo, the story data back.
    load_check: bool,
    /// `--save-check-move`: with `--save-check`, she is first sent over
    /// [`MOVE_CHECK_METRES`] from where play began, hurt and re-armed
    /// ([`move_check`]); what was saved and the start are kept beside the
    /// save ([`CheckNote`]) for `--load-check`.
    save_check_move: bool,
    /// The file `--load` read.
    load_path: Option<PathBuf>,
    /// With `--screenshot` on foot and `--gait`: put the nearest soldier
    /// this many metres ahead of her at the start, at the water's height
    /// there, and log each second whether he swims (`npc-swim:` lines).
    /// For testing.
    npc_swim: Option<f32>,
    /// With `--gait` on the island: once she has swum this many seconds,
    /// she turns for the nearest shore she can stand on and swims there
    /// (`swim-ashore:` lines). For testing.
    swim_ashore: Option<f32>,
    /// With `--mission --after-contract`: this many seconds after the
    /// contract, take the pause menu's Medevac (if the scripts allow it).
    medevac: Option<f32>,
    /// With `--mission --after-contract`: visit a faction's soldiers (`All`,
    /// `Oil`...) and hurt one, logging their sides (faction-check lines).
    visit_faction: Option<String>,
    /// `--bash-target <s>`: that long after the contract, bash the person
    /// the scripts' first marker is over.
    bash_target: Option<f32>,
    /// `--bash-target <s>k`: knock them down instead (as a bash does a
    /// boss it doesn't hurt), to try the capture on anyone.
    knock_target: bool,
    /// `--bash-target <s>d`: kill them instead, to try the photo verify.
    kill_target: bool,
    /// `--carry-check <s>`: from that long into play, knock down, subdue
    /// and carry the nearest person, and check how they are carried
    /// ([`carry_check`]).
    carry_check: Option<f32>,
    /// `--winch-check`: in PmcCon013, hook its toolbox with her winch's
    /// button, carry it and stack it ([`winch_check`]).
    winch_check: bool,
    /// `--call-extraction <s>`: that long after the contract, call in the
    /// extraction helicopter and go to it once it is down.
    call_extraction: Option<f32>,
    /// With `--mission --autoplay --after-contract`: the Enter pressed
    /// every four seconds after the contract jumps too, as the pad's A
    /// does; where she is while the scripts hold her controls is logged
    /// (`held:` lines). For testing.
    jump_with_enter: bool,
    /// With `--mission`: hit every placed prop as `--props-check` says
    /// (`vehicle`, `gun` or `blast`), once she stands in `--props-area`
    /// (x, z corners) if given, and stop ([`breakables::check`]).
    props_check: Option<breakables::HitKind>,
    props_area: Option<[f32; 4]>,
    /// With `--screenshot --drive`: load the seats' clips first, so she
    /// is seen sitting in the vehicle as she drives it.
    seated: bool,
    /// With `--screenshot --drive`: walk up to the vehicle's front right
    /// door and get in and out with the use key, logging the entrance,
    /// seat and exit the rules give.
    board: bool,
    /// With `--screenshot --drive`: walk to the nearest placed ladder and
    /// climb it with the use key and the stick, logging each rung
    /// (`ladder-check:` lines): up and off the top, back on and down, for
    /// 0; for more, held up that many seconds and left on it for the
    /// picture.
    ladder_check: Option<f32>,
    /// With `--screenshot --drive`: put her in the nearest deep water and
    /// swim her forward walking, at her pace and sprinting, logging how
    /// fast she goes (`swim-check:` lines).
    swim_check: bool,
    /// `--touch-check`: (turns on --drive) the break-on-touch piles'
    /// templates and the touch rule ([`touch_break::check`]), offscreen; then exit.
    touch_check: bool,
    /// `--cargo-check`: Xenia's El Grande drive with its crates aboard
    /// ([`cargo_check`]): each crate's shift, phase by phase.
    cargo_check: bool,
    /// `--fence-sight-check`: people see through a chain-link fence
    /// ([`fence_sight_check`]).
    fence_sight_check: bool,
    /// `--raised-vehicle-check`: AllCon003's tank authored over the ground
    /// comes into play ([`raised_vehicle_check`]).
    raised_vehicle_check: bool,
    /// `--cargo-settle-check`: the contract's loaded truck left parked
    /// ([`cargo_settle_check`]).
    cargo_settle_check: bool,
    /// `--parked-car-sleeps-check`: the parked cars and tanks the layers
    /// put out at the mission's start go to sleep and stay put
    /// ([`ParkedSleep`]).
    parked_car_sleeps_check: bool,
    /// `--prop-bodies-check`: props that come loose whole as bodies of
    /// their own from the start (gap P7, [`prop_bodies_check`]).
    prop_bodies_check: bool,
    /// `--low-box`: `--prop-bodies-check` drives at a box too low for the
    /// car's hull to meet ([`clear_run`]).
    low_box: bool,
    /// `--parked-settle-check`: the layers' parked vehicles, placed as
    /// authored, keep to their authored pose ([`parked_settle_check`]).
    parked_settle_check: bool,
    /// With `--parked-settle-check`: at least this many of the scripts'
    /// vehicles placed where they said must be judged, or it fails
    /// (`--settle-given <n>`).
    settle_given: usize,
    /// With `--parked-settle-check`: at least this many vehicles must be
    /// judged here, or it fails (`--settle-least <n>`).
    settle_least: usize,
    /// `--prop-limits-check`: what blasts throw, kept in check by the
    /// disposer, and hulls meeting loose pieces ([`prop_limits_check`]).
    prop_limits_check: bool,
    /// `--sink-check`: a parked car is put in deep water with her in it,
    /// then a helicopter set down on the sea, each held past its
    /// `Buoyancy` delay; PASS when each sinks and she is put out.
    sink_check: bool,
    /// `--walk-over-check`: pickups walked over ([`walk_over_check`]).
    walk_over_check: bool,
    /// `--used-spawner-check`: a spawner that sends once has its vehicle
    /// destroyed ([`used_spawner_check`]).
    used_spawner_check: bool,
    /// `--roof-check`: a car is laid on its roof near her and left
    /// ([`roof_check`]).
    roof_check: bool,
    /// `--slung-tank-check`: a tank hooked for a delivery, by how far it is
    /// brought to the hook ([`slung_tank_check`]).
    slung_tank_check: bool,
    /// `--sink-jennifer`: `--sink-check` as Xenia's Jennifer run (100 of
    /// 100): the car's put-out must leave her at the health clamp's floor.
    sink_jennifer: bool,
    /// `--right-tank-check`: an overturned tank turned back up
    /// ([`right_tank_check`]).
    right_tank_check: bool,
    /// `--mine-check`: in the mission, the nearest placed mine is blasted
    /// by an RPG and, should it stand, run into by a jeep; logs
    /// `mine-check:` lines ([`mines::MineCheck`]).
    mine_check: bool,
    /// `--scripted-prop-check`: an intercom the scripts spawn, turn and
    /// offer an action on ([`scripted_prop_check`]).
    scripted_prop_check: bool,
    /// `--object-sound-check`: her C4 put down in the mission, its
    /// object-attached beep logged ([`mission::ObjectSoundCheck`]).
    object_sound_check: bool,
    /// `--credits-check`: in the mission, the scripts' end credits started
    /// and followed to the front end ([`mission::CreditsCheck`]).
    credits_check: bool,
    /// `--impact-check`: rounds struck into the ground round her, by
    /// surface ([`impact_check`]).
    impact_check: bool,
    /// With `--board`: the entrance she stands at, by name or hash
    /// (`entrance_driver`, `8efe45f3`); else the front right one.
    entrance: Option<u32>,
    /// `--seat-check`: as `--board`, by the first gunner's seat's own
    /// entrance of the nearest vehicle that has one; logs the seat she
    /// sits in and its turret camera record.
    seat_check: bool,
    /// With `--seat-check`: stay in the gunner's seat after firing, so the
    /// `--screenshot` is from inside it (the getting-out checks are skipped).
    seat_stay: bool,
    /// With `--board`: how far out from the entrance she is put, metres
    /// (0.6 when not given; further, off a boat, she swims).
    board_off: Option<f32>,
    mission_seconds: f32,
    /// With `--mission --autoplay`: she plays on through this many
    /// contracts (the first, then the story's next ones) before she stops
    /// (`--contracts`, default 1).
    contracts: u32,
    /// A save to start from (`--load`): her place, the world's wrecks
    /// and, with the scripts, their own data.
    load: Option<save::SaveGame>,
    /// Seconds into play to load the player's own save, as the pause menu does
    /// (`--load-at`).
    load_at: Option<f32>,
    /// With `--screenshot`, where to write a save once the run ends
    /// (`--save-to`).
    save_to: Option<PathBuf>,
    /// The whole game as it launches: the boot movies, the front end, the
    /// first contract with its movies, then on (also with no options).
    alpha: bool,
    /// `--alpha` without the boot movies and front end.
    no_boot: bool,
    /// Starts at the front end, without the boot movies (`--to-front-end`:
    /// what the pause menu's Quit starts the alpha again with).
    to_front_end: bool,
    /// With `--mission --screenshot`: the scripts' movies wait for the
    /// game, which opens each, decodes a few frames and pictures one.
    movies: bool,
    /// With `--mission --screenshot`: the game's sound runs, through a
    /// mixer with no device, and logs what it plays (`--sound`).
    sound: bool,
    /// The HUD and the scripts take an Xbox pad to be playing, with none
    /// there (`--pad`): its button pictures in texts, the tutorials'
    /// pad texts (`Gui.ControllerInUse`), for checking them offscreen.
    pad: bool,
    /// With `--screenshot`: the front end alone (the shell's menus),
    /// pictured as `--shell-key`s are pressed.
    front_end: bool,
    /// Flash key codes pressed in the front end, two seconds apart
    /// ([`CLICK`] for a click, at its place in `shell_clicks`).
    shell_keys: Vec<i32>,
    /// Clicks in the front end (`--shell-click x,y`, screen pixels): the
    /// key slot each takes, and where.
    shell_clicks: Vec<(usize, [f32; 2])>,
    /// `--fling-check` ([`mission::FlingCheck`]).
    fling_check: bool,
    /// With `--mission --autoplay --screenshot`: seconds to play on after
    /// the contract is done.
    after_contract: f32,
    /// Each step aboard a tank writes where its camera is
    /// (`--tank-camera-log`, [`tank_camera_log`]).
    tank_camera_log: bool,
    /// Each frame of a hijack writes where its camera is
    /// (`--hijack-camera-log`, [`hijack_camera_log`]).
    hijack_camera_log: bool,
    /// Our stand-in HUD instead of the game's own.
    old_hud: bool,
    /// Fire and smoke as the old spheres, not the game's own effects (to
    /// compare).
    old_fx: bool,
    /// No fire or smoke drawn at all (to measure what they cover).
    no_fx: bool,
    /// With `--mission --screenshot`: her health drops to this eight
    /// seconds in, to see the scripts' healing and survival rescue.
    hurt: Option<f32>,
    /// `--pickup-event-check`: a crate's contents laid at her feet and
    /// taken, its `WeaponEvent` "pickup" logged ([`PickupEventCheck`]).
    pickup_event_check: bool,
    /// `--death-check`: lethal damage dealt her until she dies, then her
    /// death through the scripts to their revive logged (`death-check:`
    /// lines, [`DeathCheck`]).
    death_check: bool,
    /// With `--mission`: driving, the horn is held half a second every
    /// this many seconds (to hear it, and what the gates, the disguise
    /// and friendly soldiers make of it).
    honk_every: Option<f32>,
    /// With `--mission --screenshot`: she plays the mission herself, by
    /// its markers, until it is done or the seconds are up.
    autoplay: bool,
    /// Switch the smarter enemy soldiers on (the settings'
    /// `[enhanced.smarter_ai] enabled`).
    smarter_ai: bool,
    /// Photo mode on F10 (the settings' `[enhanced] photo_mode`; invented,
    /// [`photo`]).
    photo_mode: bool,
    /// `--photo-check`: with `--screenshot` on foot, photo mode entered,
    /// flown and pictured, and left ([`photo::check`]); PASS/FAIL.
    photo_check: bool,
    /// With `--screenshot`: bring down the mission's gates as the bomb
    /// does, logging where their pieces go ([`gates_for_screenshot`]).
    gates: bool,
    /// With `--screenshot`: stands a race's markers (a tripwire, a ring,
    /// a finish and a pin) in front of the camera and pictures them
    /// ([`marker_test`]).
    marker_test: bool,
    sea: Option<f32>,
    size: Option<(u32, u32)>,
    vsync: Option<bool>,
    /// `--gpu`: the adapter to draw with (index or part of its name).
    gpu: Option<String>,
    fullscreen: bool,
    /// `--display`: windowed, borderless or exclusive.
    display: Option<display::DisplayMode>,
    /// `--refresh`: exclusive fullscreen's rate.
    refresh: Option<u32>,
    screenshot: Option<PathBuf>,
    write_config: bool,
}

/// How far a `--satellite` call goes with the bomb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SatelliteShot {
    /// The support menu open, the bomb in it.
    Menu,
    /// Looking through the satellite, over the spot.
    View,
    /// The timing wheel, after the first press.
    Wheel,
    /// The bomb landed.
    Bomb,
}

/// A `--satellite` call's spot lies this far ahead of her, metres
/// (`M2_SAT_AHEAD=<m>` moves it, to measure the blast from nearer or
/// farther).
const SATELLITE_AHEAD: f32 = 45.0;

fn satellite_ahead() -> f32 {
    std::env::var("M2_SAT_AHEAD")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(SATELLITE_AHEAD)
}

/// The install its installer recorded in the registry (`Install Dir`,
/// seen on one real install; whether every edition's installer writes
/// it is not checked), for a game put somewhere other than Program Files.
fn registry_install() -> Option<Install> {
    const KEYS: [&str; 2] = [
        r"SOFTWARE\WOW6432Node\EA Games\Mercenaries 2 World in Flames",
        r"SOFTWARE\EA Games\Mercenaries 2 World in Flames",
    ];
    KEYS.iter()
        .filter_map(|k| m2_sys::registry::local_machine_string(k, "Install Dir"))
        .find_map(|dir| Install::find(std::path::Path::new(&dir)).ok())
}

fn parse_args(given: &[String]) -> anyhow::Result<Options> {
    let mut o = Options {
        skip_mode_off: true,
        coop_seconds: 30.0,
        ..Options::default()
    };
    let (mut coop_role, mut coop_local, mut coop_name) = (None, false, None);
    let mut args = given.iter().cloned();
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--config" => o.config_path = Some(value()?.into()),
            "--install" => o.install = Some(value()?.into()),
            "--model" => {
                let v = value()?;
                o.models.push(
                    u32::from_str_radix(v.trim_start_matches("0x"), 16)
                        .with_context(|| format!("--model {v}: expected a hex hash"))?,
                );
            }
            "--clip" => {
                let v = value()?;
                let (hash, at) = match v.split_once('@') {
                    Some((h, t)) => (
                        h,
                        Some(
                            t.parse()
                                .with_context(|| format!("--clip {v}: expected seconds after @"))?,
                        ),
                    ),
                    None => (v.as_str(), None),
                };
                o.clips.push((
                    u32::from_str_radix(hash.trim_start_matches("0x"), 16)
                        .with_context(|| format!("--clip {v}: expected a hex hash"))?,
                    at,
                ));
            }
            "--turn" => o.turn = value()?.parse().context("--turn expects degrees")?,
            "--gun" => o.guns.push(value()?),
            "--host" => coop_role = Some(coop::Role::Host),
            "--join" => {
                let v = value()?;
                let invite = v
                    .parse::<m2_net::Invite>()
                    .with_context(|| format!("--join expects an invite code or link, not {v}"))?;
                coop_role = Some(coop::Role::Join(invite));
            }
            "--coop-local" => coop_local = true,
            "--name" => coop_name = Some(value()?),
            "--coop-seconds" => {
                o.coop_seconds = value()?.parse().context("--coop-seconds expects seconds")?
            }
            "--hero" => {
                let v = value()?;
                o.hero = Some(Hero::parse(&v).with_context(|| {
                    format!("--hero expects mattias, jennifer or chris, not {v}")
                })?);
            }
            "--face-deg" => o.face_deg = Some(value()?.parse()?),
            "--spawn" => {
                let v = value()?;
                let (x, z) = v.split_once(',').context("--spawn expects X,Z")?;
                o.spawn = Some((x.trim().parse()?, z.trim().parse()?));
            }
            "--gait" => {
                o.gait = Some(match value()?.as_str() {
                    "idle" => Gait::Idle,
                    "walk" => Gait::Walk,
                    "run" => Gait::Run,
                    "sprint" => Gait::Sprint,
                    v => bail!("--gait {v}: expected idle, walk, run or sprint"),
                });
            }
            "--size" => {
                let v = value()?;
                let (w, h) = v.split_once('x').context("--size expects WxH")?;
                o.size = Some((w.parse()?, h.parse()?));
            }
            "--vsync" => {
                o.vsync = Some(match value()?.as_str() {
                    "on" => true,
                    "off" => false,
                    v => bail!("--vsync {v}: expected on or off"),
                })
            }
            "--fullscreen" => o.fullscreen = true,
            "--gpu" => o.gpu = Some(value()?),
            "--display" => {
                o.display = Some(
                    value()?
                        .parse()
                        .map_err(|e: String| anyhow::anyhow!("--display {e}"))?,
                )
            }
            "--refresh" => o.refresh = Some(value()?.parse().context("--refresh expects hertz")?),
            "--double-sided" => o.double_sided = true,
            "--fly" => o.fly = true,
            "--bench" => {
                o.bench = Some(
                    value()?
                        .parse()
                        .context("--bench expects seconds of flight")?,
                );
                o.fly = true;
            }
            "--dev" => o.dev = true,
            // The default since round 25; kept so old launch lines work.
            "--skip-mode-off" => o.skip_mode_off = true,
            "--skip-mode-on" => o.skip_mode_off = false,
            "--script-join" => o.no_script_join = false,
            "--no-script-join" => o.no_script_join = true,
            "--skip-to" => {
                let v = value()?;
                o.skip_to = Some(match v.split_once(',') {
                    Some((id, "briefing")) => (id.to_owned(), true),
                    Some(_) => bail!("--skip-to expects <contract>[,briefing], not {v}"),
                    None => (v, false),
                });
            }
            "--job-near" => o.job_near = Some(value()?.parse()?),
            "--drive" => o.drive = true,
            "--drive-reverse" => {
                o.drive = true;
                o.drive_reverse = true;
            }
            "--gunner" => o.gunner = true,
            "--jump" => o.jump = true,
            "--jump-spam" => o.jump_spam = true,
            "--throw" => o.throw = true,
            "--bash" => o.bash = true,
            "--reload" => o.reload = true,
            "--bash-clip" => {
                let v = value()?;
                o.bash_clip = Some(
                    u32::from_str_radix(v.trim_start_matches("0x"), 16)
                        .context("--bash-clip expects a clip's hash (8 hex digits)")?,
                );
            }
            "--lead" => o.lead = Some(value()?.parse().context("--lead expects seconds")?),
            "--fight" => o.fight = true,
            "--shuffle-test" => o.shuffle_test = true,
            "--blast" => o.blast = true,
            "--blast-rifle" => {
                o.blast = true;
                o.blast_rifle = true;
            }
            "--demolish" => {
                o.demolish = Some(
                    value()?
                        .parse()
                        .context("--demolish expects a rocket count")?,
                )
            }
            "--plough" => o.plough = Some(value()?.to_ascii_lowercase()),
            "--wreck" => o.wreck = true,
            "--wreck-rider-check" => {
                o.wreck_rider_check = true;
                o.drive = true;
            }
            "--exit-land-check" => {
                o.exit_land_check = true;
                o.drive = true;
            }
            "--sunk-exit-check" => {
                o.sunk_exit_check = true;
                o.drive = true;
            }
            "--menu-use-check" => {
                o.menu_use_check = true;
                o.drive = true;
            }
            "--roof-edge-check" => {
                o.roof_edge_check = true;
                o.drive = true;
            }
            "--crawl-exit-check" => {
                o.crawl_exit_check = true;
                o.drive = true;
            }
            "--pda-pause-check" => o.pda_pause_check = true,
            "--pipelines-check" => o.pipelines_check = true,
            "--pipeline-warm-check" => o.pipeline_warm_check = true,
            "--pipeline-cache-dir" => o.pipeline_cache_dir = Some(value()?.into()),
            "--no-blast-check" => {
                o.no_blast_check = true;
                o.drive = true;
            }
            "--fuel-check" => o.fuel_check = true,
            "--ragdoll-check" => o.ragdoll_check = true,
            "--fanfare-check" => o.fanfare_check = true,
            "--combat-music-check" => o.combat_music_check = true,
            "--sea-check" => o.sea_check = true,
            "--pda-check" => o.pda_check = true,
            "--gps-check" => o.gps_check = true,
            "--gps-route-check" => o.gps_route_check = true,
            "--knockdown-check" => o.knockdown_check = true,
            "--beam-check" => o.beam_check = true,
            "--round-check" => o.round_check = true,
            "--spray-check" => o.spray_check = true,
            "--soldier-round-check" => o.soldier_round_check = true,
            "--bike-bars-check" => o.bike_bars_check = true,
            "--crew-gun-check" => o.crew_gun_check = true,
            "--mounted-gun-check" => o.mounted_gun_check = true,
            "--vehicle-round-check" => o.vehicle_round_check = true,
            "--vehicle-sounds-check" => o.vehicle_sounds_check = true,
            "--gunner-wander-check" => o.gunner_wander_check = true,
            "--coupled-guns-check" => o.coupled_guns_check = true,
            "--binocular-check" => o.binocular_check = true,
            "--back-blast-check" => o.back_blast_check = true,
            "--papers-check" => o.papers_check = true,
            "--wreck-blast-check" => {
                o.wreck_blast_check = true;
                o.drive = true;
                // Xenia's phys3-6 bands are a Phoenix's (q728 ran a Semi
                // and was judged against them); `--vehicle` still picks.
                o.vehicle
                    .get_or_insert_with(|| WRECK_BLAST_VEHICLE.to_owned());
            }
            "--blast-repeat-check" => {
                o.blast_repeat_check = true;
                o.drive = true;
            }
            "--wreck-blast-at" => {
                o.wreck_blast_at = Some(
                    value()?
                        .parse()
                        .context("--wreck-blast-at expects metres")?,
                )
            }
            "--survival-check" => o.survival_check = true,
            "--log-check" => o.log_check = true,
            "--quit-limit-check" => {
                let name = value()?;
                o.quit_limit_check = Some(
                    unload::Stuck::parse(&name)
                        .ok_or_else(|| anyhow::anyhow!("--quit-limit-check {name}?"))?,
                );
            }
            "--shoot-up" => {
                o.shoot_up = Some(
                    value()?
                        .parse()
                        .context("--shoot-up expects a round count")?,
                )
            }
            "--vehicle" => o.vehicle = Some(value()?.to_ascii_lowercase()),
            "--look" => {
                o.look = value()?
                    .parse::<f32>()
                    .context("--look expects degrees")?
                    .to_radians()
            }
            "--mission" => o.mission = true,
            "--alpha" => o.alpha = true,
            "--no-boot" => o.no_boot = true,
            "--to-front-end" => o.to_front_end = true,
            "--movies" => o.movies = true,
            "--sound" => o.sound = true,
            "--pad" => o.pad = true,
            "--front-end" => o.front_end = true,
            "--shell-key" => o.shell_keys.push(
                value()?
                    .parse()
                    .context("--shell-key expects a Flash key code")?,
            ),
            "--shell-click" => {
                let v = value()?;
                let (x, y) = v
                    .split_once(',')
                    .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)))
                    .context("--shell-click expects x,y")?;
                o.shell_clicks.push((o.shell_keys.len(), [x, y]));
                o.shell_keys.push(CLICK);
            }
            "--after-contract" => o.after_contract = value()?.parse()?,
            "--old-hud" => o.old_hud = true,
            "--tank-camera-log" => o.tank_camera_log = true,
            "--hijack-camera-log" => o.hijack_camera_log = true,
            "--old-fx" => o.old_fx = true,
            "--no-fx" => o.no_fx = true,
            "--hijack-crew" => o.hijack_crew = Some(value()?),
            "--hijack" => o.hijack = true,
            "--autoplay-avoid" => {
                o.autoplay_avoid = value()?.split(',').map(str::to_owned).collect();
            }
            "--grapple" => o.grapple = true,
            "--placed-check" => o.placed_check = true,
            "--spawn-check" => o.spawn_check = true,
            "--context" => o.context = Some(value()?),
            "--dialog-keys" => o.dialog_keys = Some(value()?),
            "--press-support-at" => {
                o.press_support_at = support_press::Place::list(&value()?)?;
            }
            "--store-keys" => {
                o.store_keys = value()?
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()?
            }
            "--dialog-shots" => o.dialog_shots = true,
            "--hud-play" => o.hud_play = true,
            "--flash-shots" => o.flash_shots = true,
            "--late-shots" => {
                o.late_shots = value()?
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()?
            }
            "--mission-shots" => {
                o.mission_shots = value()?
                    .split(',')
                    .map(|s| s.trim().parse())
                    .collect::<Result<_, _>>()
                    .context("--mission-shots expects seconds")?;
                o.mission_shots.sort_by(f32::total_cmp);
            }
            "--record" => o.record = Some(Record::parse(&value()?)?),
            "--medevac" => o.medevac = Some(value()?.parse()?),
            "--visit-faction" => o.visit_faction = Some(value()?),
            "--call-extraction" => o.call_extraction = Some(value()?.parse()?),
            "--carry-check" => o.carry_check = Some(value()?.parse()?),
            "--winch-check" => o.winch_check = true,
            "--fling-check" => (o.fling_check, o.mission) = (true, true),
            "--bash-target" => {
                let v = value()?;
                o.knock_target = v.ends_with('k');
                o.kill_target = v.ends_with('d');
                o.bash_target = Some(v.trim_end_matches(['k', 'd']).parse()?);
            }
            "--jump-with-enter" => o.jump_with_enter = true,
            "--props-check" => {
                let v = value()?;
                o.props_check = Some(breakables::HitKind::parse(&v).with_context(|| {
                    format!("--props-check expects vehicle, gun or blast, not {v}")
                })?);
            }
            "--props-area" => {
                let v: Vec<f32> = value()?
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()
                    .context("--props-area expects x0,z0,x1,z1")?;
                o.props_area = Some(
                    v.try_into()
                        .map_err(|_| anyhow::anyhow!("--props-area expects x0,z0,x1,z1"))?,
                );
            }
            "--camera-check" => o.camera_check = Some(value()?),
            "--seated" => o.seated = true,
            "--board" => o.board = true,
            // Needs no `--drive`: it runs where `--board` does.
            "--seat-check" => {
                o.drive = true;
                o.board = true;
                o.seat_check = true;
                // The M151 unless `--vehicle` names another (either order).
                o.vehicle.get_or_insert_with(|| "m151".to_owned());
            }
            "--seat-stay" => o.seat_stay = true,
            "--swim-check" => o.swim_check = true,
            "--touch-check" => {
                o.touch_check = true;
                o.drive = true;
            }
            "--cargo-check" => {
                o.cargo_check = true;
                o.mission = true;
            }
            "--fence-sight-check" => {
                o.fence_sight_check = true;
                o.mission = true;
            }
            "--raised-vehicle-check" => {
                o.raised_vehicle_check = true;
                o.mission = true;
            }
            "--cargo-settle-check" => {
                o.cargo_settle_check = true;
                o.mission = true;
            }
            "--parked-car-sleeps-check" => {
                o.parked_car_sleeps_check = true;
                o.mission = true;
            }
            "--prop-bodies-check" => {
                o.prop_bodies_check = true;
                o.drive = true;
            }
            "--low-box" => {
                o.low_box = true;
                o.prop_bodies_check = true;
                o.drive = true;
            }
            "--settle-least" => {
                o.settle_least = value()?.parse().context("--settle-least expects a count")?;
            }
            "--parked-settle-check" => {
                o.parked_settle_check = true;
                o.drive = true;
            }
            "--settle-given" => {
                o.settle_given = value()?.parse().context("--settle-given expects a count")?;
            }
            "--prop-limits-check" => {
                o.prop_limits_check = true;
                o.drive = true;
            }
            "--sink-check" => {
                o.sink_check = true;
                o.drive = true;
            }
            "--used-spawner-check" => {
                o.used_spawner_check = true;
                o.drive = true;
            }
            "--walk-over-check" => {
                o.walk_over_check = true;
                o.drive = true;
            }
            "--roof-check" => {
                o.roof_check = true;
                o.drive = true;
            }
            "--slung-tank-check" => {
                o.slung_tank_check = true;
                o.drive = true;
            }
            "--sink-jennifer" => {
                o.sink_check = true;
                o.sink_jennifer = true;
                o.drive = true;
            }
            "--right-tank-check" => {
                o.right_tank_check = true;
                o.drive = true;
            }
            "--mine-check" => {
                o.mine_check = true;
                o.mission = true;
            }
            "--scripted-prop-check" => {
                o.scripted_prop_check = true;
                o.mission = true;
            }
            "--credits-check" => {
                o.credits_check = true;
                o.mission = true;
            }
            "--object-sound-check" => {
                o.object_sound_check = true;
                o.mission = true;
            }
            "--impact-check" => {
                o.impact_check = true;
                o.drive = true;
            }
            "--ladder-check" => {
                o.ladder_check = Some(
                    value()?
                        .parse::<f32>()
                        .context("--ladder-check expects seconds")?,
                );
            }
            "--board-off" => o.board_off = Some(value()?.parse()?),
            "--entrance" => {
                let v = value()?;
                o.entrance = Some(
                    u32::from_str_radix(v.trim_start_matches("0x"), 16)
                        .unwrap_or_else(|_| m2_assets::name_hash(&v)),
                );
            }
            "--load" => {
                let path = PathBuf::from(value()?);
                o.load = Some(save::SaveGame::read(&path)?);
                o.load_path = Some(path);
            }
            "--save-to" => o.save_to = Some(value()?.into()),
            "--load-at" => o.load_at = Some(value()?.parse().context("--load-at expects seconds")?),
            // The same, its Lua given inline: a game check's driver (the
            // check runs in its own folder, away from the checkout).
            "--mission-run" => o.mission_drivers.push(("--mission-run".into(), value()?)),
            "--mission-driver" => {
                let path = value()?;
                let code =
                    std::fs::read_to_string(&path).with_context(|| format!("reading {path}"))?;
                o.mission_drivers.push((path, code));
            }
            // A hijack's prompts answered at once without --autoplay, for a
            // test scene.
            "--answer-prompts" => o.answer_prompts = true,
            "--support" => o.support.push(value()?),
            "--cheat-check" => o.cheat_check = true,
            "--console-cheat-check" => o.console_cheat_check = true,
            "--bombs" => o.bombs = true,
            "--cheat-menu" => {
                let v = value()?;
                o.cheat_menu = Some(cheats::Tab::named(&v).with_context(|| {
                    format!("--cheat-menu expects weapons, vehicles, support or player, not {v}")
                })?);
            }
            "--shop-key" => o.shop_key = Some(value()?.parse()?),
            "--shop-check" => {
                let v = value()?;
                o.shop_check = Some(if v == "all" {
                    Vec::new()
                } else {
                    v.split(',').map(str::to_owned).collect()
                });
            }
            "--spawns" => o.list_spawns = value()?.parse().context("--spawns expects a count")?,
            "--face" => {
                o.face = Some(
                    value()?
                        .parse::<f32>()
                        .context("--face expects degrees")?
                        .to_radians(),
                )
            }
            "--pitch" => {
                o.pitch = Some(
                    value()?
                        .parse::<f32>()
                        .context("--pitch expects degrees")?
                        .to_radians(),
                )
            }
            "--aim" => o.aim = true,
            "--hit-from" => {
                for d in value()?.split(',') {
                    o.hit_from
                        .push(d.parse().context("--hit-from expects degrees")?);
                }
            }
            "--hud-seconds" => {
                o.hud_seconds = Some(value()?.parse().context("--hud-seconds expects seconds")?)
            }
            "--loading-screen" => {
                o.loading_seconds = Some(
                    value()?
                        .parse()
                        .context("--loading-screen expects seconds")?,
                )
            }
            "--loading-wipe" => {
                let v = value()?;
                let mut parts = v.split(',').map(str::parse::<f64>);
                let up = parts
                    .next()
                    .and_then(Result::ok)
                    .context("--loading-wipe expects seconds[,seconds]")?;
                let out = parts
                    .next()
                    .transpose()
                    .context("--loading-wipe expects seconds[,seconds]")?;
                o.loading_wipe = Some((up, out));
            }
            "--weapon" => {
                o.weapon = Some(match value()?.as_str() {
                    "rifle" => combat::Weapon::Rifle,
                    "rpg" => combat::Weapon::Rpg,
                    "gl" => combat::Weapon::GrenadeLauncher,
                    v => bail!("--weapon {v}: expected rifle, rpg or gl"),
                })
            }
            "--switch" => o.switch = true,
            "--pickup" => o.pickup = true,
            "--closeup" => o.closeup = true,
            "--flicker-check" => o.flicker_check = true,
            "--flicker-grass" => o.flicker_grass = true,
            "--pda" => o.pda = true,
            "--pda-zoom" => {
                o.pda_zoom = value()?.parse().context("--pda-zoom expects a number")?;
            }
            "--pause" => o.pause = true,
            "--binoculars" => {
                o.binoculars = Some(
                    value()?
                        .parse()
                        .context("--binoculars expects a zoom level")?,
                )
            }
            "--pda-key" => o.pda_keys.push(
                value()?
                    .parse()
                    .context("--pda-key expects a Flash key code")?,
            ),
            "--pda-click" => {
                let v = value()?;
                let (x, y) = v
                    .split_once(',')
                    .and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?)))
                    .context("--pda-click expects x,y")?;
                o.pda_clicks.push((o.pda_keys.len(), [x, y]));
                o.pda_keys.push(CLICK);
            }
            "--behind" => o.behind = true,
            "--slung" => {
                o.slung = Some(match value()?.as_str() {
                    "rpg" => combat::Weapon::Rpg,
                    "gl" => combat::Weapon::GrenadeLauncher,
                    v => bail!("--slung {v}: expected rpg or gl"),
                })
            }
            "--satellite" => {
                o.satellite = Some(match value()?.as_str() {
                    "menu" => SatelliteShot::Menu,
                    "view" => SatelliteShot::View,
                    "wheel" => SatelliteShot::Wheel,
                    "bomb" => SatelliteShot::Bomb,
                    v => bail!("--satellite {v}: expected menu, view, wheel or bomb"),
                })
            }
            "--grip" => {
                o.hands_grip = match value()?.as_str() {
                    "attach" => false,
                    "hands" => true,
                    v => bail!("--grip {v}: expected attach or hands"),
                }
            }
            "--probe" => o.probe = true,
            "--riders" => o.riders = true,
            "--take" => o.take = true,
            "--fire" => o.fire = true,
            "--fire-rounds" => {
                o.fire = true;
                o.fire_rounds = Some(value()?.parse().context("--fire-rounds expects a count")?)
            }
            "--homing-check" => {
                o.homing_check = true;
                o.drive = true;
            }
            "--paradrop-check" => o.paradrop_check = true,
            "--ditch-check" => {
                o.ditch_check = true;
                o.drive = true;
            }
            "--autoplay-check" => {
                let scene = value()?.to_ascii_lowercase();
                let Some(drives) = autoplay_check::at_the_wheel(&scene) else {
                    anyhow::bail!(
                        "--autoplay-check expects one of {:?}",
                        autoplay_check::SCENES.map(|s| s.0)
                    );
                };
                o.autoplay_check = Some(scene);
                o.drive |= drives;
            }
            "--gravity-check" => {
                o.gravity_check = true;
                o.drive = true;
            }
            "--vehicle-gravity-check" => {
                o.vehicle_gravity_check = true;
                o.drive = true;
            }
            "--toss-check" => {
                o.toss_check = Some(value()?.to_ascii_lowercase());
                o.drive = true;
            }
            "--runover-check" => {
                o.runover_check = true;
                o.drive = true;
            }
            "--slow-push-check" => {
                o.slow_push_check = true;
                o.drive = true;
            }
            "--stagger-check" => o.stagger_check = true,
            "--stumble-check" => o.stumble_check = true,
            "--disguise-check" => o.disguise_check = true,
            "--provoked-disguise-check" => o.provoked_disguise_check = true,
            "--look-pickup" => {
                o.look_pickup = Some(value()?.parse().context("--look-pickup expects metres")?)
            }
            "--mission-look" => {
                o.mission_look = Some(value()?.parse().context("--mission-look expects metres")?)
            }
            "--traffic" => o.traffic = Some(value()?.parse().context("--traffic expects seconds")?),
            "--traffic-log" => o.traffic_log = Some(value()?.into()),
            "--fight-wait" => {
                o.fight_wait = value()?.parse().context("--fight-wait expects seconds")?
            }
            "--autoplay" => o.autoplay = true,
            "--smarter-ai" => o.smarter_ai = true,
            "--photo-mode" => o.photo_mode = true,
            "--photo-check" => o.photo_check = true,
            "--hurt" => o.hurt = Some(value()?.parse().context("--hurt expects health")?),
            "--pickup-event-check" => {
                o.pickup_event_check = true;
                o.mission = true;
            }
            "--death-check" => {
                o.death_check = true;
                o.mission = true;
            }
            "--honk-every" => {
                o.honk_every = Some(value()?.parse().context("--honk-every expects seconds")?)
            }
            "--gates" => o.gates = true,
            "--marker-test" => o.marker_test = true,
            "--jump-check" => o.jump_check = true,
            "--low-health-check" => (o.low_health_check, o.mission) = (true, true),
            "--low-roof-check" => o.low_roof_check = true,
            "--structure-check" => o.structure_check = true,
            "--drown-check" => o.drown_check = true,
            "--passers-by-check" => o.passers_by_check = true,
            "--spawn-fade-check" => o.spawn_fade_check = true,
            "--walk-check" => o.walk_check = true,
            "--jump-fire-check" => o.jump_fire_check = true,
            "--walk-seconds" => o.walk_seconds = Some(value()?.parse()?),
            "--part-destroy-check" => {
                o.part_destroy_check = true;
                o.mission = true;
            }
            "--sat-blip-check" => {
                o.sat_blip_check = true;
                o.mission = true;
            }
            "--spawn-height-check" => {
                o.spawn_height_check = true;
                o.mission = true;
            }
            "--check-building-damage" => {
                o.check_building_damage = Some(
                    value()?
                        .parse()
                        .context("--check-building-damage expects seconds")?,
                )
            }
            "--check-node-damage" => {
                o.check_node_damage = Some(
                    value()?
                        .parse()
                        .context("--check-node-damage expects seconds")?,
                )
            }
            "--knock-nearest" => {
                let v = value()?;
                let (seconds, how) = match v.chars().last() {
                    Some('r') => (&v[..v.len() - 1], KnockHow::Ram),
                    Some('k') => (&v[..v.len() - 1], KnockHow::Knock),
                    Some('s') => (&v[..v.len() - 1], KnockHow::Hit),
                    _ => (v.as_str(), KnockHow::Bash),
                };
                o.knock_nearest = Some((
                    seconds
                        .parse()
                        .context("--knock-nearest expects seconds, then r, k or s if any")?,
                    how,
                ));
            }
            "--check-shots" => {
                for s in value()?.split(',') {
                    o.check_shots
                        .push(s.trim().parse().context("--check-shots expects seconds")?);
                }
            }
            "--people-watch" => o.people_watch = true,
            "--use-nearest" => {
                o.use_nearest = Some(value()?.parse().context("--use-nearest expects seconds")?)
            }
            "--face-test" => {
                o.face_test = Some(value()?.parse().context("--face-test expects seconds")?)
            }
            "--pause-at" => o.pause_at = Some(value()?.parse()?),
            "--new-game" => o.start = Some(flow::Start::NewGame),
            "--launch-check" => o.launch_check = true,
            "--quit-check" => o.quit_check = true,
            "--restart-check" => o.restart_check = true,
            "--restart-check-empty" => {
                o.restart_check = true;
                o.restart_empty = true;
            }
            "--load-check" | "--save-check-no-world" => o.load_check = true,
            "--save-check-move" => o.save_check_move = true,
            "--save-check" => {
                let n: u32 = value()?
                    .parse()
                    .context("--save-check expects a slot number")?;
                anyhow::ensure!(
                    n <= PAUSE_SLOTS,
                    "--save-check: slot {n}: the slots go 0 to {PAUSE_SLOTS}"
                );
                o.save_check = Some(n);
            }
            "--load-slot" => {
                let n: u32 = value()?
                    .parse()
                    .context("--load-slot expects a slot number")?;
                anyhow::ensure!(
                    n <= PAUSE_SLOTS,
                    "--load-slot {n}: slots go to {PAUSE_SLOTS}"
                );
                o.start = Some(flow::Start::Slot(n));
            }
            "--newgame-cover-check" => {
                o.newgame_cover_check = true;
                o.alpha = true;
            }
            "--contracts" => {
                o.contracts = value()?.parse().context("--contracts expects a count")?
            }
            "--swim-ashore" => {
                o.swim_ashore = Some(value()?.parse().context("--swim-ashore expects seconds")?)
            }
            "--npc-swim" => {
                o.npc_swim = Some(value()?.parse().context("--npc-swim expects metres")?)
            }
            "--mission-seconds" => {
                o.mission_seconds = value()?
                    .parse()
                    .context("--mission-seconds expects seconds")?
            }
            "--sea" => o.sea = Some(value()?.parse().context("--sea expects metres")?),
            "--screenshot" => o.screenshot = Some(value()?.into()),
            "--write-config" => o.write_config = true,
            "-h" | "--help" => {
                println!("{}", include_str!("usage.txt"));
                errlog::exit(0);
            }
            _ => bail!("unknown argument {arg} (try --help)"),
        }
    }
    // Launched plainly (only where the game is, the window and settings
    // named): the whole game, as `--alpha`.
    const PLAIN: [&str; 29] = [
        "--install",
        "--config",
        "--gpu",
        "--size",
        "--fullscreen",
        "--display",
        "--refresh",
        "--vsync",
        "--no-boot",
        "--to-front-end",
        "--smarter-ai",
        "--photo-mode",
        "--dev",
        "--skip-mode-off",
        "--skip-mode-on",
        "--script-join",
        "--no-script-join",
        // Only logs: the launch stays what it is without them.
        "--tank-camera-log",
        "--hijack-camera-log",
        // The launcher's Play.
        "--new-game",
        "--load-slot",
        "--hero",
        "--launch-check",
        "--quit-check",
        // Only a log: the same game is played.
        "--traffic-log",
        // Co-op plays the whole game too.
        "--host",
        "--join",
        "--coop-local",
        "--name",
    ];
    if given
        .iter()
        .all(|a| !a.starts_with("--") || PLAIN.contains(&a.as_str()))
    {
        o.alpha = true;
    }
    if o.restart_check {
        // The whole game from its front end, in the window whatever else is
        // asked: only a window is started again.
        if o.screenshot.take().is_some() {
            eprintln!("restart-check: takes no picture: it plays in the window");
        }
        o.alpha = true;
        o.to_front_end = true;
    }
    if o.alpha {
        o.mission = true;
    }
    if coop_role.is_none() && o.alpha && !o.restart_check {
        // The join page copies `m2coop:<code>` before the download: the
        // whole game, launched plain, joins it.
        coop_role = m2_sys::clipboard::text()
            .filter(|t| t.trim_start().starts_with("m2coop:"))
            .and_then(|t| t.parse::<m2_net::Invite>().ok())
            .map(|invite| {
                eprintln!("coop: joining the invite on the clipboard");
                coop::Role::Join(invite)
            });
    }
    o.coop = coop_role.map(|role| coop::Setup {
        role,
        name: coop_name.unwrap_or_else(|| "Player".into()),
        relay: !coop_local,
        copy_link: o.screenshot.is_none(),
    });
    Ok(o)
}

/// `--record <from>,<to>[,<fps>]`: a stretch of play to write out frame by
/// frame. Frame `k` shows play at `from + k / fps` seconds, up to and
/// including `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Record {
    from: f32,
    to: f32,
    fps: f32,
}

impl Record {
    fn parse(s: &str) -> anyhow::Result<Self> {
        let v = s
            .split(',')
            .map(|p| p.trim().parse::<f32>())
            .collect::<Result<Vec<_>, _>>()
            .context("--record expects <from>,<to>[,<fps>] in seconds")?;
        let (from, to, fps) = match v[..] {
            [from, to] => (from, to, 30.0),
            [from, to, fps] => (from, to, fps),
            _ => anyhow::bail!("--record expects <from>,<to>[,<fps>]"),
        };
        anyhow::ensure!(
            from.is_finite() && to.is_finite() && from >= 0.0 && to > from,
            "--record: <to> must come after <from>, both at or after 0 s"
        );
        anyhow::ensure!(
            fps.is_finite() && fps > 0.0 && fps <= 120.0,
            "--record: fps must be above 0 and at most 120"
        );
        Ok(Self { from, to, fps })
    }

    /// How many frames the stretch holds.
    fn frames(&self) -> u32 {
        ((self.to - self.from) * self.fps + 1e-3).floor() as u32 + 1
    }

    /// How many frames are due by `now` seconds of play.
    fn due(&self, now: f32) -> u32 {
        if now + 1e-4 < self.from {
            return 0;
        }
        (((now - self.from) * self.fps + 1e-3).floor() as u32 + 1).min(self.frames())
    }
}

/// The options only the offscreen run (`--screenshot`) reads: the window
/// has no autoplay, mission clock or scripted hijack.
const SCREENSHOT_ONLY: &[&str] = &[
    "--autoplay",
    "--mission-seconds",
    "--contracts",
    "--after-contract",
    "--hijack",
    "--autoplay-avoid",
    "--movies",
    "--sound",
    "--mission-shots",
    "--record",
    "--pipelines-check",
    "--pipeline-warm-check",
    "--flicker-check",
    "--flicker-grass",
    "--press-support-at",
];

/// Those of [`SCREENSHOT_ONLY`] given without `--screenshot`, in the order
/// given, each once.
fn screenshot_only_ignored(given: &[String]) -> Vec<&'static str> {
    if given.iter().any(|a| a == "--screenshot") {
        return Vec::new();
    }
    let mut ignored = Vec::new();
    for a in given {
        if let Some(&flag) = SCREENSHOT_ONLY.iter().find(|f| **f == a.as_str())
            && !ignored.contains(&flag)
        {
            ignored.push(flag);
        }
    }
    ignored
}

/// Panics are also written to `m2-alpha-crash.log` (beside the settings
/// file or the exe), with a backtrace, since a windowed game has no console
/// to read.
fn keep_crash_reports() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        let path = Config::file_beside("m2-alpha-crash.log");
        let report = format!(
            "Mercenaries 2 beta {} crashed: {info}\n\n{}\n",
            env!("CARGO_PKG_VERSION"),
            std::backtrace::Backtrace::force_capture()
        );
        let written = std::fs::write(&path, &report).is_ok();
        if written {
            eprintln!("crash report written to {}", path.display());
        }
        // The process ends here (panics abort): the log's last lines out.
        errlog::finish();
        if errlog::own_file().is_some() {
            // The box waits for the player, past a quit's limit too.
            unload::stay();
            let whence = if written {
                format!("\n\nThe report is in {}.", path.display())
            } else {
                String::new()
            };
            error_box(&format!("The game crashed: {info}{whence}"));
        }
    }));
}

/// When `--hurt` takes her health: after the start's fade, which keeps her
/// from harm.
const HURT_AT: f32 = 8.0;

/// The pickups `--pickup-event-check` lays at her feet, one after the
/// other, as a crate's contents would lie: cash, then fuel (both taken
/// by walking onto them), then a munitions laptop (#660: its script's
/// `PickupMunitions` calls the HUD's PDA, `UpdateSupport`).
const PICKUP_CHECK_ITEMS: [&str; 3] = ["Cash (Small)", "Fuel Pickup (Large)", "Munitions (Laptop)"];

/// The least a `--pickup-event-check` run plays, seconds: its 10 s, the
/// three items 4 s apart and 20 s to take them, with time to spare for her to
/// come down on foot.
const PICKUP_CHECK_SECONDS: f32 = 90.0;

/// `--pickup-event-check`: from 10 s in (if she is seated then, as the
/// mission's start seats her in its speed boat, she is put on foot at the
/// default spawn, logged), once she is on foot and down,
/// each of [`PICKUP_CHECK_ITEMS`] is laid at her feet as a crate's
/// contents lie (no object of its own here, `flights::Pickup` from a
/// crate 0xC4EC0001 of the check's own), 4 s apart, for her to take as
/// she would. Each taken logs `mission: she picks up <name> (<guid>,
/// loose: WeaponEvent pickup)` (the mission's). Ends `pickup-event-check:
/// PASS N of N taken` once all are gone from the ground, else `FAIL`
/// after 20 s; a run that ends before then says `FAIL` and the step it
/// was on ([`finish`](Self::finish)). The run plays at least
/// [`PICKUP_CHECK_SECONDS`].
#[derive(Debug, Default)]
struct PickupEventCheck {
    t: f32,
    /// She was taken out of the vehicle the mission seated her in.
    put_ashore: bool,
    /// No pickup carries her rifle's rounds (the full-rifle case can't be
    /// laid).
    ammo_none: bool,
    laid: usize,
    next: f32,
    done: bool,
    /// The last of the scripts' HUD calls looked at, and whether one was
    /// the PDA's `UpdateSupport` (the laptop's `PickupMunitions`).
    seen: u64,
    support: bool,
}

/// The crate the check's pickups say they came from (not one of the
/// scripts': its own, so no placed pickup's).
const PICKUP_CHECK_CRATE: u32 = 0xc4ec_0001;

impl PickupEventCheck {
    /// The run ended: `FAIL` and where the check stood, unless it is done.
    fn finish(&self, game: &Game) {
        if self.done {
            return;
        }
        let p = game.scene.player.as_ref();
        let step = if self.t < 10.0 {
            format!("waiting for 10 s in (the run ended at {:.1} s)", self.t)
        } else if self.laid == 0 {
            format!(
                "waiting for her on foot and down (landed {}, driving {})",
                p.is_some_and(|p| p.landed),
                p.is_some_and(|p| p.driving.is_some())
            )
        } else {
            let lying = game
                .scene
                .flights
                .pickups()
                .iter()
                .filter(|p| p.from == PICKUP_CHECK_CRATE)
                .count();
            format!(
                "{} of {} laid, {lying} still lying",
                self.laid,
                PICKUP_CHECK_ITEMS.len() + 1
            )
        };
        eprintln!(
            "pickup-event-check: FAIL the run ended {:.1} s in: {step}",
            self.t
        );
    }

    fn tick(&mut self, game: &mut Game, link: &mission::MissionLink, dt: f32) {
        if self.done {
            return;
        }
        self.t += dt;
        for c in link.hud_calls_after(self.seen) {
            if c.seq <= self.seen {
                continue;
            }
            self.seen = c.seq;
            if c.group == "PdaWidget" && c.method == "UpdateSupport" {
                self.support = true;
                eprintln!("pickup-event-check: pda call UpdateSupport {:?}", c.data);
            }
        }
        // Seated (the mission's start has her in its speed boat): she is
        // put on foot on land at the default spawn, once, for the check.
        if self.t >= 10.0
            && !self.put_ashore
            && let Some(p) = game.scene.player.as_mut()
            && p.driving.is_some()
        {
            self.put_ashore = true;
            p.driving = None;
            let (x, z) = crate::scene::DEFAULT_SPAWN;
            p.drop_at(m2_math::glam::Vec3::new(x, 400.0, z));
            game.ride = None;
            game.on_foot = true;
            eprintln!("pickup-event-check: she was seated; put on foot at ({x:.0}, {z:.0})");
        }
        let ready = game
            .scene
            .player
            .as_ref()
            .is_some_and(|p| p.landed && p.driving.is_none());
        if self.t < 10.0 || !ready {
            return;
        }
        let lying = |game: &Game| {
            game.scene
                .flights
                .pickups()
                .iter()
                .filter(|p| p.from == PICKUP_CHECK_CRATE)
                .count()
        };
        if self.laid < PICKUP_CHECK_ITEMS.len() && self.t >= self.next {
            let name = PICKUP_CHECK_ITEMS[self.laid];
            let Some(world) = game.scene.world.as_ref() else {
                return;
            };
            let db = &world.index.template_db;
            let what = db.id(name).and_then(|id| mission::pickup(db, id));
            let at = game.focus();
            match what {
                Some(what) => {
                    eprintln!("pickup-event-check: {name} laid at her feet at {at:.1}");
                    game.scene.flights.leave(flights::Pickup {
                        from: PICKUP_CHECK_CRATE,
                        what,
                        at,
                        yaw: 0.0,
                    });
                }
                None => eprintln!("pickup-event-check: no pickup template {name}"),
            }
            self.laid += 1;
            self.next = self.t + 4.0;
            return;
        }
        // Then ammunition for her rifle, her rifle full: walked over, it is
        // taken all the same (the 360 takes ammunition whenever a weapon of
        // hers matches, 0x8228F5E8 -> 0x82285C98).
        if self.laid == PICKUP_CHECK_ITEMS.len() && self.t >= self.next {
            self.laid += 1;
            self.next = self.t + 4.0;
            let Some(world) = game.scene.world.as_ref() else {
                return;
            };
            let db = &world.index.template_db;
            let mut ids: Vec<u32> = db.leavings.pickups.keys().copied().collect();
            ids.sort_unstable();
            let pick = ids.into_iter().find_map(|id| {
                let what = mission::pickup(db, id)?;
                let rifle = mission::refill(db, &game.combat, &what).rifle;
                (rifle > 0
                    && what.weapon.is_none()
                    && !what.is_money()
                    && mission::offer(db, &game.combat, &what) == mission::Offer::Walk)
                    .then_some((id, what))
            });
            let Some((id, what)) = pick else {
                eprintln!("pickup-event-check: no walked-over pickup carries her rifle's rounds");
                self.ammo_none = true;
                return;
            };
            let full = game.combat.rifle.spare;
            game.combat.rifle_rounds.stored = full;
            let at = game.focus();
            eprintln!(
                "pickup-event-check: {} ({id:#x}) laid at her feet at {at:.1}, her {} full ({full} spare)",
                db.names.get(&id).map_or("?", String::as_str),
                game.combat.rifle.name
            );
            game.scene.flights.leave(flights::Pickup {
                from: PICKUP_CHECK_CRATE,
                what,
                at,
                yaw: 0.0,
            });
            return;
        }
        if self.laid > PICKUP_CHECK_ITEMS.len() && self.t >= self.next {
            let left = lying(game);
            // All taken, and the laptop's script has called the PDA.
            if left == 0 && self.support {
                self.done = true;
                eprintln!(
                    "pickup-event-check: PASS {n} of {n} taken (each with its WeaponEvent line), the last ammunition for her full rifle,                      and the laptop's script called the PDA's UpdateSupport",
                    n = PICKUP_CHECK_ITEMS.len() + 1
                );
            } else if self.ammo_none {
                self.done = true;
                eprintln!(
                    "pickup-event-check: FAIL no walked-over pickup carries her rifle's rounds"
                );
            } else if self.t >= self.next + 20.0 {
                self.done = true;
                if left > 0 {
                    eprintln!("pickup-event-check: FAIL {left} still lying after 20 s");
                } else {
                    eprintln!(
                        "pickup-event-check: FAIL all taken, but no pda call UpdateSupport in 20 s \
                         (the laptop's PickupMunitions never ran)"
                    );
                }
            }
        }
    }
}

/// `--death-check`: from [`HURT_AT`] on, lethal damage is dealt her each
/// [`DEATH_HIT_EVERY`] s until she dies (the scripts' health clamp turns
/// the first into their survival rescue; with it off, the next kills).
/// Then it waits up to [`DEATH_WAIT`] s for the scripts' revive (their
/// `PlayerDied` -> `MoveToSickbay` -> `Object.Revive`). Logs
/// `death-check: PASS died at T s, revived at T2 s with H health at P`,
/// else `FAIL <why>`.
#[derive(Debug, Default)]
struct DeathCheck {
    t: f32,
    next_hit: f32,
    hits: u32,
    died_at: Option<f32>,
    answered: bool,
    done: bool,
}

const DEATH_HIT_EVERY: f32 = 3.0;
const DEATH_HITS: u32 = 10;
const DEATH_WAIT: f32 = 90.0;

impl DeathCheck {
    fn tick(&mut self, game: &mut Game, dt: f32) {
        if self.done {
            return;
        }
        self.t += dt;
        if self.t < HURT_AT {
            return;
        }
        let c = &game.combat;
        match self.died_at {
            None if c.down > 0.0 && c.hp < crate::death::DEATH_BELOW => {
                self.died_at = Some(self.t);
                eprintln!(
                    "death-check: she died at {:.1} s after {} hits",
                    self.t, self.hits
                );
            }
            None if self.hits >= DEATH_HITS && self.t >= self.next_hit => {
                self.done = true;
                eprintln!(
                    "death-check: FAIL {DEATH_HITS} lethal hits and she lives ({:.1} health, clamp {})",
                    c.hp, c.health_clamp
                );
            }
            None if self.t >= self.next_hit => {
                self.hits += 1;
                self.next_hit = self.t + DEATH_HIT_EVERY;
                eprintln!(
                    "death-check: lethal hit {} (health {:.1}, clamp {})",
                    self.hits, c.hp, c.health_clamp
                );
                game.combat.pending_hurt.push(1.0e6);
            }
            Some(at)
                if c.down <= 0.0
                    && c.hp >= crate::death::DEATH_BELOW
                    && c.revived_by_scripts == Some(false) =>
            {
                self.done = true;
                eprintln!(
                    "death-check: FAIL died at {at:.1} s, stood up at {:.1} s by the alpha's own fallback, not the scripts' revive",
                    self.t
                );
            }
            Some(at) if c.down <= 0.0 && c.hp >= crate::death::DEATH_BELOW => {
                self.done = true;
                let her = game.focus();
                eprintln!(
                    "death-check: PASS died at {at:.1} s, revived at {:.1} s with {:.1} health at {her:.0}",
                    self.t, c.hp
                );
            }
            Some(at) if self.t - at > DEATH_WAIT => {
                self.done = true;
                eprintln!("death-check: FAIL died at {at:.1} s, no revive in {DEATH_WAIT} s");
            }
            _ => {}
        }
    }
}

/// With `--mission --hijack`, how long an action marker's vehicle is left
/// before she hijacks it, seconds: the villa tank comes through the hall
/// wall first (in the PC footage it bursts in 4 s before "Hijack tank" is
/// added; inferred, not measured from the game).
const HIJACK_WAIT: f32 = 8.0;
/// With --autoplay --hijack: her use key starts a hijack within this of
/// the marked vehicle's middle, metres (invented: a tank's hull is about
/// 7 m long).
const HIJACK_REACH: f32 = 6.0;

/// With `--mission --placed-check`, how often what the layers put out is
/// tried, seconds.
const PLACED_CHECK_EVERY: f32 = 5.0;

/// With `--mission --props-check`, how long she is ashore where the props
/// are hit before they are, seconds: for the contract's layers to be in.
const PROPS_CHECK_AFTER: f32 = 20.0;

// The Android build's entry point is `android::android_main`.
#[cfg_attr(target_os = "android", allow(dead_code))]
/// The loop's lap for the autoplay: what it reads of the game and
/// scripts, and its own choices. The `pace:` line tells it apart from the
/// game's own time.
const AUTOPLAY_LAP: &str = "loop: autoplay and what it reads";

fn main() -> anyhow::Result<()> {
    mem_log::start();
    keep_crash_reports();
    errlog::start();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let asked = |check: &str| args.iter().any(|a| a == check);
    let out = if cfg!(windows) && asked("--quit-limit-check") {
        run_with_stack(&args, 64 << 20)
    } else if asked("--restart-check") || asked("--restart-check-empty") {
        let out = run_with_stack(&args, restart_check::STACK);
        if let Err(e) = &out {
            eprintln!("restart-check: FAIL {e:#}");
        }
        out
    } else {
        run(&args, EventLoop::new)
    };
    if let (Err(e), Some(log)) = (&out, errlog::own_file()) {
        // A windowed build has no console to show the error in.
        eprintln!("error: {e:#}");
        errlog::finish();
        error_box(&format!(
            "The game could not start: {e:#}\n\nThe log is in {}.",
            log.display()
        ));
    }
    if out.is_ok() {
        unload::end_if_closed();
    }
    errlog::finish();
    out
}

/// The game on a thread whose stack has `size` bytes, for a check: plenty
/// where the stack is not what it checks, or what Windows gives the main
/// thread ([`restart_check::STACK`]).
#[cfg(any(windows, target_os = "linux"))]
fn run_with_stack(args: &[String], size: usize) -> anyhow::Result<()> {
    let args = args.to_vec();
    std::thread::Builder::new()
        .stack_size(size)
        .spawn(move || {
            stack::begin();
            run(&args, any_thread_loop)
        })?
        .join()
        .map_err(|_| anyhow::anyhow!("the game's thread panicked"))?
}

#[cfg(not(any(windows, target_os = "linux")))]
fn run_with_stack(_: &[String], _: usize) -> anyhow::Result<()> {
    bail!("only the main thread may have the window here, and its stack has the system's size")
}

/// An event loop for a thread that is not the main one.
#[cfg(windows)]
fn any_thread_loop() -> Result<EventLoop<()>, winit::error::EventLoopError> {
    use winit::platform::windows::EventLoopBuilderExtWindows as _;
    EventLoop::builder().with_any_thread(true).build()
}

#[cfg(target_os = "linux")]
fn any_thread_loop() -> Result<EventLoop<()>, winit::error::EventLoopError> {
    use winit::platform::{wayland, x11};
    let mut builder = EventLoop::builder();
    wayland::EventLoopBuilderExtWayland::with_any_thread(&mut builder, true);
    x11::EventLoopBuilderExtX11::with_any_thread(&mut builder, true);
    builder.build()
}

/// Tells the player, in a message box, why the game stopped (Windows only;
/// a windowed build has nowhere else to say it).
fn error_box(text: &str) {
    #[cfg(windows)]
    m2_sys::stdio::error_box("Mercenaries 2 (beta)", text);
    #[cfg(not(windows))]
    let _ = text;
}

/// Why the game must start again on X11, if that is what `e` says.
fn needs_x11(e: &anyhow::Error) -> Option<&str> {
    match e.downcast_ref::<m2_render::backend::BackendError>() {
        Some(m2_render::backend::BackendError::NeedsX11(why)) => Some(why),
        _ => None,
    }
}

/// Replaces this process with the game on X11 (XWayland): winit takes one
/// event loop a process, so the window system can't be changed in place.
/// With no Wayland named in the environment, winit and the drivers use X11.
#[cfg(target_os = "linux")]
fn restart_on_x11(args: &[String], why: &str) -> anyhow::Result<()> {
    use std::os::unix::process::CommandExt;
    eprintln!("gpu: {why}; starting again on X11 (XWayland)");
    errlog::finish();
    let e = std::process::Command::new(std::env::current_exe()?)
        .args(args)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .exec();
    Err(anyhow::anyhow!(
        "{why}; starting again on X11 failed ({e}): run with WAYLAND_DISPLAY unset"
    ))
}

/// Only Linux has a Wayland window to leave.
#[cfg(not(target_os = "linux"))]
fn restart_on_x11(_: &[String], why: &str) -> anyhow::Result<()> {
    anyhow::bail!("{why}; run through X11")
}

/// The game, given its arguments and how to make its event loop (the
/// Android build hands over the activity's).
fn run(
    args: &[String],
    event_loop: impl FnOnce() -> Result<EventLoop<()>, winit::error::EventLoopError>,
) -> anyhow::Result<()> {
    spans::start_profiler();
    if let Some(file) = scenes::file_arg(args) {
        return scenes::run(args, &file);
    }
    let mut options = parse_args(args)?;
    if let Some(g) = &options.gpu {
        m2_render::gpu::pick::set_choice(g);
    }
    if options.log_check {
        errlog::check();
    }
    if let Some(stuck) = options.quit_limit_check {
        unload::check(stuck);
    }
    if options.survival_check {
        // Exit 1 on a failure, as the other checks do.
        errlog::exit(if combat::survival_check() { 0 } else { 1 });
    }
    let ignored = screenshot_only_ignored(args);
    if !ignored.is_empty() {
        eprintln!(
            "warning: {} only work with --screenshot (offscreen); ignored in the window",
            ignored.join(" ")
        );
    }
    combat::use_attach_frame(!options.hands_grip);
    gamehud::force_pad(options.pad);
    let config_path = options
        .config_path
        .clone()
        .unwrap_or_else(Config::default_path);
    let mut config = Config::load(&config_path)?;
    warmup::set_dir(options.pipeline_cache_dir.clone().unwrap_or_else(|| {
        config_path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), std::path::Path::to_path_buf)
    }));
    if let Some(hero) = options.hero {
        config.hero = hero;
    }
    if let Some(install) = &options.install {
        config.install = Some(install.clone());
    }
    if let Some((w, h)) = options.size {
        config.window.width = w;
        config.window.height = h;
    }
    if let Some(v) = options.vsync {
        config.window.vsync = v;
    }
    if options.fullscreen && config.window.mode == display::DisplayMode::Windowed {
        config.window.mode = display::DisplayMode::Borderless;
    }
    if let Some(mode) = options.display {
        config.window.mode = mode;
    }
    if let Some(hz) = options.refresh {
        config.window.refresh = hz;
    }
    if let Some(sea) = options.sea {
        config.world.sea_level = sea;
    }
    config.enhanced.smarter_ai.enabled |= options.smarter_ai;
    config.enhanced.photo_mode |= options.photo_mode;
    if options.write_config {
        print!("{}", config.to_toml());
        return Ok(());
    }
    if options.ragdoll_check {
        errlog::exit(if game::ragdoll_check() { 0 } else { 1 });
    }
    if options.binocular_check {
        errlog::exit(if binoculars::check() { 0 } else { 1 });
    }
    let install = match &config.install {
        _ if options.restart_empty => None,
        Some(dir) => Some(Install::find(dir)?),
        None => match Install::detect().or_else(registry_install) {
            Some(found) => {
                eprintln!("found the game in {}", found.root.display());
                Some(found)
            }
            None => {
                eprintln!(
                    "Mercenaries 2 not found: set `install` in {} or pass --install <dir>. Showing the ground only.",
                    config_path.display()
                );
                None
            }
        },
    };
    if options.restart_check && !options.restart_empty && install.is_none() {
        bail!("--restart-check needs the game (--install)");
    }
    if let Some(kind) = &options.camera_check {
        let Some(install) = &install else {
            anyhow::bail!("--camera-check needs the game (--install)");
        };
        let pass = camera_check::run(install, kind)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.beam_check {
        let Some(install) = &install else {
            anyhow::bail!("--beam-check needs the game (--install)");
        };
        let pass = beam_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.round_check {
        let Some(install) = &install else {
            anyhow::bail!("--round-check needs the game (--install)");
        };
        let pass = round_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.soldier_round_check {
        let Some(install) = &install else {
            anyhow::bail!("--soldier-round-check needs the game (--install)");
        };
        let pass = soldier_round_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.bike_bars_check {
        let Some(install) = &install else {
            anyhow::bail!("--bike-bars-check needs the game (--install)");
        };
        let pass = bike_bars_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.crew_gun_check {
        let Some(install) = &install else {
            anyhow::bail!("--crew-gun-check needs the game (--install)");
        };
        let pass = crew_gun_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.mounted_gun_check {
        let Some(install) = &install else {
            anyhow::bail!("--mounted-gun-check needs the game (--install)");
        };
        let pass = mounted_gun_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.vehicle_round_check {
        let Some(install) = &install else {
            anyhow::bail!("--vehicle-round-check needs the game (--install)");
        };
        let pass = vehicle_round_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.vehicle_sounds_check {
        let Some(install) = &install else {
            anyhow::bail!("--vehicle-sounds-check needs the game (--install)");
        };
        let pass = vehicle_sounds_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.gunner_wander_check {
        let Some(install) = &install else {
            anyhow::bail!("--gunner-wander-check needs the game (--install)");
        };
        let pass = gunner_wander_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.coupled_guns_check {
        let Some(install) = &install else {
            anyhow::bail!("--coupled-guns-check needs the game (--install)");
        };
        let pass = coupled_guns_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.fanfare_check {
        let Some(install) = &install else {
            anyhow::bail!("--fanfare-check needs the game (--install)");
        };
        errlog::exit(if fanfare_check::run(install) { 0 } else { 1 });
    }
    if options.combat_music_check {
        let Some(install) = &install else {
            anyhow::bail!("--combat-music-check needs the game (--install)");
        };
        errlog::exit(if combat_music_check::run(install) {
            0
        } else {
            1
        });
    }
    if options.sea_check {
        let Some(install) = &install else {
            anyhow::bail!("--sea-check needs the game (--install)");
        };
        let pass = sea_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.pda_check {
        let Some(install) = &install else {
            anyhow::bail!("--pda-check needs the game (--install)");
        };
        errlog::exit(if pda_check::run(install) { 0 } else { 1 });
    }
    if options.gps_check {
        let Some(install) = &install else {
            anyhow::bail!("--gps-check needs the game (--install)");
        };
        errlog::exit(if gps_check::run(install) { 0 } else { 1 });
    }
    if options.gps_route_check {
        let Some(install) = &install else {
            anyhow::bail!("--gps-route-check needs the game (--install)");
        };
        errlog::exit(if gps_check::run_look(install) { 0 } else { 1 });
    }
    if options.spray_check {
        let Some(install) = &install else {
            anyhow::bail!("--spray-check needs the game (--install)");
        };
        let pass = spray_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.knockdown_check {
        let Some(install) = &install else {
            anyhow::bail!("--knockdown-check needs the game (--install)");
        };
        let pass = knockdown_check::run(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.back_blast_check {
        let Some(install) = &install else {
            anyhow::bail!("--back-blast-check needs the game (--install)");
        };
        let pass = particles::back_blast_check(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    if options.papers_check {
        let Some(install) = &install else {
            anyhow::bail!("--papers-check needs the game (--install)");
        };
        let pass = particles::papers_check(install)?;
        errlog::exit(if pass { 0 } else { 1 });
    }
    // No models named: the island (or, without an install, Jennifer's
    // grid, which shows only the ground).
    let gait = options.gait.unwrap_or(Gait::Idle);
    let mode = if !options.models.is_empty() {
        Mode::Models(Showcase {
            models: options.models.clone(),
            gait,
            clips: options.clips.clone(),
            turn: options.turn,
        })
    } else if install.is_some() {
        // Free roam starts at the PMC's headquarters, a mission at the
        // first contract's spawn point (both found in the layers).
        Mode::Island(options.spawn)
    } else {
        Mode::Models(Showcase {
            models: vec![scene::DEFAULT_MODEL],
            gait,
            clips: Vec::new(),
            turn: 0.0,
        })
    };

    if let (Some(out), true, Some(install)) = (&options.screenshot, options.front_end, &install) {
        // Continue or Load Game picked: play starts from that save, as
        // `--load` starts it.
        let input = (&options.shell_keys[..], &options.shell_clicks[..]);
        let Some(path) = front_end_offscreen(&config, install, input, out)? else {
            return Ok(());
        };
        let s = save::SaveGame::read(&path)?;
        config.hero = s.hero.unwrap_or(config.hero);
        eprintln!(
            "front end: play starts from {} as {}",
            path.display(),
            config.hero
        );
        options.load = Some(s);
        let out = out.with_file_name(format!(
            "{}-play.ppm",
            out.file_stem()
                .map_or("shot".into(), |s| s.to_string_lossy())
        ));
        return screenshot(&config, Some(install), &mode, &options, &out);
    }
    if let Some(out) = &options.screenshot {
        let shot = screenshot(&config, install.as_ref(), &mode, &options, out);
        if options.pipeline_warm_check {
            if let Err(e) = &shot {
                eprintln!("pipeline-warm-check: the run failed: {e:#}");
            }
            let (ok, line) = warmup::verdict();
            eprintln!("pipeline-warm-check: {line}");
            errlog::exit(if ok && shot.is_ok() { 0 } else { 1 });
        }
        if options.pipelines_check {
            if let Err(e) = &shot {
                eprintln!("pipelines-check: the run failed: {e:#}");
            }
            pipelines_check();
        }
        return shot;
    }

    let event_loop = event_loop()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App {
        config,
        install,
        mode,
        double_sided: options.double_sided,
        fly: options.fly,
        // The whole game plays as it launches, without the developer's
        // keys, unless asked for; the test launches keep them.
        dev: options.dev || options.fly || !options.alpha,
        grapple: options.grapple,
        mission: options.mission,
        mission_drivers: options.mission_drivers.clone(),
        coop: options.coop.clone(),
        old_hud: options.old_hud,
        tank_camera_log: options.tank_camera_log,
        hijack_camera_log: options.hijack_camera_log,
        hijack_crew: options.hijack_crew.clone(),
        support: options.support.clone(),
        alpha: options.alpha,
        no_boot: options.no_boot,
        skip_mode_off: options.skip_mode_off,
        script_join: !options.no_script_join,
        skip_to: options.skip_to.clone(),
        guns: options.guns.clone(),
        traffic_log: options.traffic_log.clone(),
        traffic_log_kept: None,
        once: Once {
            load: options.load.clone(),
            start: options.start,
            start_save: None,
            load_at: options.load_at,
            pause_at: options.pause_at,
            to_front_end: options.to_front_end,
        },
        newgame_cover_check: options.newgame_cover_check,
        launch_check: options.launch_check,
        quit_check: options.quit_check.then(QuitCheck::default),
        quit_limit_check: options.quit_limit_check,
        restart_check: options
            .restart_check
            .then(restart_check::RestartCheck::default),
        state: None,
        error: None,
    };
    let ran = event_loop.run_app(&mut app);
    // As the player quit, if they did: watched, and with a limit.
    let unload = unload::take_leave();
    let error = app.error.take();
    if let Some(state) = app.state.take() {
        // The window goes with the renderer, as it did when all of play
        // dropped at once (the renderer's surface held it), not after the
        // rest.
        state.let_go(&unload, |w| unload.run("the window", || drop(w)));
    }
    unload.run("the launch's own data", || drop(app));
    // An error is told to the player, who may take their time; the Android
    // app's process is not ours to end.
    if ran.is_err() || error.is_some() || cfg!(target_os = "android") {
        unload.finish();
    } else {
        unload::last_step(unload);
    }
    ran?;
    match error {
        Some(e) => match needs_x11(&e) {
            Some(why) => restart_on_x11(args, why),
            None => Err(e),
        },
        None => Ok(()),
    }
}

/// The player quits the program, by what `said` tells the log: the window
/// loop ends after this event, and the process within a limit
/// ([`unload::leave`]), set first in case the log takes nothing.
fn quit(event_loop: &ActiveEventLoop, said: &str) {
    unload::leave();
    eprintln!("{said}");
    event_loop.exit();
}

/// What to show.
#[derive(Clone, Debug)]
enum Mode {
    /// The streamed island, starting above (x, z), or at the PMC's
    /// headquarters.
    Island(Option<(f32, f32)>),
    /// These models on a ground grid, characters in this gait.
    Models(Showcase),
}

/// Models shown side by side (`--model`): what characters play.
#[derive(Clone, Debug)]
pub struct Showcase {
    pub models: Vec<u32>,
    pub gait: Gait,
    /// A clip per model (by hash) played instead of the gait, or held
    /// still this many seconds in.
    pub clips: Vec<(u32, Option<f32>)>,
    /// Degrees each model is turned about the vertical.
    pub turn: f32,
}

/// Builds the scene on `backend` and points a camera at it.
/// Frames timed before a screenshot.
const FRAMES_TIMED: u32 = 60;

#[allow(clippy::too_many_arguments)]
fn build_scene(
    backend: &mut dyn RenderBackend,
    install: Option<&Install>,
    mode: &Mode,
    double_sided: bool,
    sea_level: f32,
    mission: bool,
    hero: Hero,
    park: bool,
) -> anyhow::Result<Box<Game>> {
    let mut scene = new_scene(backend)?;
    scene.hero = hero;
    // The catalogue's vehicles are no mission's, nor a check's of the
    // game's own placings (`park`).
    scene.park = park && !mission;
    if double_sided {
        scene.materials.set_double_sided(backend, true)?;
    }
    if let Some(install) = install {
        match mode {
            Mode::Island(spawn) => {
                let settings = WorldSettings {
                    sea_level,
                    ..WorldSettings::default()
                };
                let start = if mission {
                    scene::MISSION_START
                } else {
                    scene::FREE_ROAM_START
                };
                scene.open_world(backend, install, settings, *spawn, start)?;
            }
            Mode::Models(show) => {
                scene.open(install)?;
                if let Err(e) = scene.load_models(backend, show) {
                    eprintln!("could not load models: {e:#}");
                }
            }
        }
    }
    let (eye, target) = scene.focus;
    let mut game = new_game(scene, FlyCamera::looking_at(eye, target));
    if let (Some(_), Mode::Island(_)) = (install, mode) {
        // A state layer's people wait for the scripts to load it.
        game.scene.people.state_layers = Some(HashSet::new());
    }
    Ok(game)
}

/// An empty scene and the game made of one, on the heap. Not inlined: what
/// they take of the stack to make them must not be held while
/// [`build_scene`] opens the island.
#[inline(never)]
fn new_scene(backend: &mut dyn RenderBackend) -> anyhow::Result<Box<Scene>> {
    Ok(Box::new(Scene::new(backend)?))
}

#[inline(never)]
fn new_game(scene: Box<Scene>, camera: FlyCamera) -> Box<Game> {
    Box::new(Game::new(*scene, camera))
}

/// The most fail fanfares autoplay answers with Retry in a run (invented:
/// the race scripts give more time from the 4th and 7th attempt, so this
/// reaches the longest).
const AUTOPLAY_RETRIES: u32 = 8;

/// The most tries at one contract that may end in her death, the first
/// included: at the third the play ends there (the owner's rule for the
/// nightly, 2026-12-26; a tooling limit, not the game's). Cancels by the
/// scripts (a race's timer) don't count: only [`AUTOPLAY_RETRIES`] holds
/// those. The play's time limit (`--mission-seconds`) ends it sooner.
const AUTOPLAY_DEATH_TRIES: u32 = 3;

/// How soon after her Retry the failed contract must be on again to count
/// as the retry's doing (the nightly's `retry-failed` rule), seconds.
const RETRY_BACK_SECONDS: f32 = 30.0;
/// Play after a retried contract is back on that shows the retry held:
/// the bug it checks came back 0.1 s after the Retry (OilCon020), so a
/// check passes on this much with no second cancel. Autoplayer tuning.
const RETRY_HOLD_SECONDS: f32 = 120.0;

/// Whether autoplay takes Retry on a failed contract's fanfare: when a
/// retry save is kept for it, the fanfare lets a Retry retry (`allowed`,
/// [`mission::MissionLink::fanfare_allows_retry`]: not a wager's) and she
/// has retried fewer than [`AUTOPLAY_RETRIES`] times; otherwise Continue.
/// `deaths`: where her death cancelled it, the tries at this contract her
/// deaths have ended, this one among them; at [`AUTOPLAY_DEATH_TRIES`] she
/// has had them all.
fn retry_or_continue(kept: bool, allowed: bool, retries: u32, deaths: Option<u32>) -> bool {
    kept && allowed && retries < AUTOPLAY_RETRIES && !out_of_tries(deaths)
}

/// Whether her deaths have used up her tries at the contract (`deaths` as
/// for [`retry_or_continue`]).
fn out_of_tries(deaths: Option<u32>) -> bool {
    deaths.is_some_and(|n| n >= AUTOPLAY_DEATH_TRIES)
}

/// The tries her deaths have ended, counted for one contract at a time.
#[derive(Default)]
struct DeathTries {
    contract: Option<String>,
    ended: u32,
}

impl DeathTries {
    /// Her death ended a try at `contract`: how many have at it by now.
    fn end_one(&mut self, contract: Option<&str>) -> u32 {
        if self.contract.as_deref() != contract {
            self.contract = contract.map(str::to_owned);
            self.ended = 0;
        }
        self.ended += 1;
        self.ended
    }
}

/// Free roam: the island's vehicles, people and state layers are those
/// the game's start-up layers hold (with `--mission` the scripts' own
/// layers are). With `save` (`--load`) the start-up carries on from its
/// campaign, so a mid-game save gets that act's layers.
fn start_startup(
    game: &mut Game,
    install: Option<&Install>,
    mode: &Mode,
    mission: bool,
    save: Option<&save::SaveGame>,
) {
    if let (Some(install), Mode::Island(_), false) = (install, mode, mission) {
        game.startup = Some(startup::Startup::start(install, game.scene.hero, save));
    }
}

/// Hands her the weapons `--gun` names.
fn give_guns(game: &mut Game, guns: &[String]) {
    for name in guns {
        if !game.give(name) {
            eprintln!("--gun {name}: no hand weapon of that name in the templates");
        }
    }
}

/// The shop key's vendor ([`config::ShopCheat::vendor`]) in
/// [`mission::SHOPS`]: the Allied Nations' when empty or unknown.
fn shop_vendor(vendor: &str) -> (&'static str, &'static str) {
    mission::SHOPS
        .iter()
        .copied()
        .find(|(key, _)| key.eq_ignore_ascii_case(vendor))
        .unwrap_or(mission::SHOPS[0])
}

/// Takes the shop key's press: whether it asks for the shop. Not in photo
/// mode, whose HUD key is the same H by default; the press is forgotten
/// then. `photo`: photo mode is on; `photo_key`: its key may turn it on,
/// so a press of that in the same tick counts as on (a slow frame gathers
/// both). Both keys are the port's own (invented).
fn shop_key(input: &mut Input, photo: bool, photo_key: bool) -> bool {
    let photo = photo || (photo_key && input.pressed(Action::PhotoMode));
    input.take_pressed(Action::Shop) && !photo
}

/// Opens the vendor's shop as a contact's Shop option does
/// (`MrxShop.Open`): the scripts fill `Hud.Shop`, whose calls go on to
/// the game's HUD, and its `MrxGuiSupportShop` puts up the `store` screen
/// with the items; purchases and leaving come back as its callbacks, as
/// for a contact. With `unlock_all` everything is unlocked first. Not
/// again while a shop is up. Whether the scripts put it up.
fn open_store(link: &mut mission::MissionLink, shop: &config::ShopCheat) -> bool {
    if link.shop_open() {
        return true;
    }
    let (key, name) = shop_vendor(&shop.vendor);
    match link.open_shop(key, shop.unlock_all) {
        Some(view) => {
            eprintln!(
                "shop: {name}'s store screen, {} things on sale",
                view.items.len()
            );
            true
        }
        None => {
            eprintln!("shop: {name}'s shop isn't there until the scripts run");
            false
        }
    }
}

/// What the HUD shows: the game's, with the mission's objectives and the
/// view their markers are placed with.
/// The game's own HUD, on the island with the game's files (unless
/// `--old-hud`), its scripts' player the hero `game` plays.
fn game_hud(
    install: Option<&Install>,
    mode: &Mode,
    old: bool,
    game: &Game,
) -> Option<gamehud::GameHud> {
    match (install, mode) {
        (Some(install), Mode::Island(_)) if !old => Some(gamehud::GameHud::start(
            install,
            game.scene.hero,
            game.combat.max_hp,
        )),
        _ => None,
    }
}

/// The game's loading screen from the install's `Loading.wad`, if it
/// reads.
fn loading_screen(install: Option<&Install>) -> Option<loading::LoadingScreen> {
    match loading::LoadingScreen::open(&install?.data) {
        Ok(screen) => {
            eprintln!(
                "loading screen: {} read, {} of {} hints",
                loading::MOVIE,
                screen.hints_read(),
                loading::HINTS
            );
            Some(screen)
        }
        Err(e) => {
            eprintln!("loading screen: none ({e})");
            None
        }
    }
}

/// Writes the game to `path`, with her cash, fuel and support stock and
/// the scripts' own save data as the scripts hold them. Whether it was
/// written.
/// The world's aspect ratio in a `w` x `h` picture: the picture's, or
/// 4:3 with the video screen's Aspect Ratio at 4:3 (the world as on a
/// 4:3 screen, stretched over the picture).
fn view_aspect(window: &config::WindowConfig, w: u32, h: u32) -> f32 {
    if window.wide {
        w as f32 / h.max(1) as f32
    } else {
        4.0 / 3.0
    }
}

/// `--shell-click`'s place among the `--shell-key`s.
const CLICK: i32 = -1;

/// The game's pause menu's save slots go up to this; slot 0 is the
/// scripts' autosave.
const PAUSE_SLOTS: u32 = 20;

/// The slot of the newest save there is (what the front end's Continue
/// loads), by when its file was written.
fn newest_save() -> Option<u32> {
    (0..=PAUSE_SLOTS)
        .filter_map(|n| Some((save::SaveGame::modified(&pause_save_path(n))?, n)))
        .max()
        .map(|(_, n)| n)
}

/// Where the pause menu's save slot `n` is: the scripts' autosave for 0.
fn pause_save_path(n: u32) -> std::path::PathBuf {
    if n == 0 {
        save::SaveGame::slot_path(m2_game::api::AUTOSAVE)
    } else {
        save::SaveGame::slot_path(&format!("save{n}"))
    }
}

/// The saves there are, as the menus' save screens list them: each as its
/// hero's, `hero`'s if it doesn't say whose it is (saves from before).
fn pause_saves(hero: Hero) -> Vec<pause::SaveEntry> {
    saves_listed(hero, pause_save_path, local_time::system)
}

/// The pause menu's Save in slot `n`: `write` writes it to its `path`, and
/// the menu's list has it at once (the HUD's next frame hands the menu
/// `settings`).
fn save_slot(
    n: u32,
    settings: &mut pause::Settings,
    hero: Hero,
    path: impl Fn(u32) -> PathBuf,
    zone: local_time::Zone,
    write: impl FnOnce(&std::path::Path),
) {
    write(&path(n));
    settings.saves = saves_listed(hero, path, zone);
}

/// Writes the game to `path` ([`write_save`]) and, once written, puts the
/// save icon up.
fn save_with_icon(game: &mut Game, link: Option<&mission::MissionLink>, path: &std::path::Path) {
    if write_save(game, link, path) {
        game.save_icon = game::SAVE_ICON_SECONDS;
    }
}

/// The saves at `path` of each slot, their times in `zone`.
fn saves_listed(
    hero: Hero,
    path: impl Fn(u32) -> PathBuf,
    zone: local_time::Zone,
) -> Vec<pause::SaveEntry> {
    (0..=PAUSE_SLOTS)
        .filter_map(|n| {
            let path = path(n);
            let when = save::SaveGame::modified(&path)?;
            let s = save::SaveGame::read(&path).ok()?;
            // The record's own stamp (from the 360 code: `addSaveGame`'s
            // fields, 0x8237E2F0); the file's time for an old TOML save.
            let secs = match s.info.saved_at {
                0 => when
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs()),
                t => t,
            };
            let legacy = s.info.saved_at == 0;
            let pmc = s.pmc.unwrap_or_default();
            Some(pause::SaveEntry {
                number: n,
                timestamp: pause::timestamp(secs, zone),
                character: match s.hero.unwrap_or(hero) {
                    Hero::Mattias => 1,
                    Hero::Chris => 2,
                    Hero::Jennifer => 3,
                },
                money: pmc.cash,
                fuel: pmc.fuel,
                played: if legacy {
                    String::new()
                } else {
                    m2_game::save_record::played_text(s.info.played)
                },
                last_contract: s.info.contract,
                auto: n == 0 || s.info.autosave,
                percent: f64::from(s.info.percent),
            })
        })
        .collect()
}

fn write_save(game: &Game, mission: Option<&mission::MissionLink>, path: &std::path::Path) -> bool {
    let Some(mut s) = game.save() else {
        eprintln!("nothing to save until the island has loaded");
        return false;
    };
    s.pmc = mission.and_then(mission::MissionLink::pmc_save);
    s.scripts = mission.and_then(mission::MissionLink::script_save);
    // The record's stamp (from the 360 code, 0x8230C4A8): what the
    // scripts' last `Sys.RequestAutosave` said, and whether this is their
    // autosave's slot (0x8239ACB0).
    let said = mission
        .and_then(mission::MissionLink::autosave_info)
        .unwrap_or_default();
    s.info.played = said.played.max(0.0) as u32;
    s.info.contract = said.contract;
    s.info.percent = said.percent;
    s.info.autosave = path.file_stem().is_some_and(|n| n == "m2-alpha-autosave");
    match s.write(path) {
        Ok(()) => {
            eprintln!(
                "game saved to {} (cash {}, scripts' data {} bytes, played {}, last contract {:?}, {}% done)",
                path.display(),
                s.pmc.as_ref().map_or(0.0, |p| p.cash),
                s.scripts.as_ref().map_or(0, String::len),
                m2_game::save_record::played_text(s.info.played),
                s.info.contract,
                s.info.percent
            );
            if let Some(c) = mission.and_then(mission::MissionLink::contracts) {
                eprintln!("game saved with {c}");
            }
            true
        }
        Err(e) => {
            eprintln!("could not save: {e:#}");
            false
        }
    }
}

/// Where a load left her (`--load-check`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadVerdict {
    /// Within [`WORLD_CHECK_METRES`] of where she was saved.
    Restored,
    /// Within it of a start (where run A's play began, or this run's), not
    /// of the saved place: the 360's load, which leaves her place to the
    /// scripts' start.
    ResetToStart,
    /// Near neither.
    Elsewhere,
}

impl LoadVerdict {
    /// From her distances to the saved place and to the starts known.
    fn from_gaps(saved: f32, starts: &[f32]) -> Self {
        if saved <= WORLD_CHECK_METRES {
            Self::Restored
        } else if starts.iter().any(|&d| d <= WORLD_CHECK_METRES) {
            Self::ResetToStart
        } else {
            Self::Elsewhere
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Restored => "RESTORED",
            Self::ResetToStart => "RESET_TO_START",
            Self::Elsewhere => "ELSEWHERE",
        }
    }
}

/// Her state as the load checks compare it.
#[derive(Clone, Debug, Default, PartialEq)]
struct CheckState {
    position: [f32; 3],
    hp: f32,
    max_hp: f32,
    /// The rifle's rounds in its clip and stored, and a full clip.
    rifle: [u32; 2],
    rifle_full: u32,
    grenades: u32,
    weapon: String,
}

impl CheckState {
    fn of(game: &Game) -> Option<Self> {
        let p = game.scene.player.as_ref()?;
        let c = &game.combat;
        Some(Self {
            position: p.character.position.to_array(),
            hp: c.hp,
            max_hp: c.max_hp,
            rifle: [c.rifle_rounds.clip, c.rifle_rounds.stored],
            rifle_full: c.rifle.clip,
            grenades: c.grenades,
            weapon: format!("{:?}", c.weapon),
        })
    }

    fn summary(&self) -> String {
        format!(
            "{:?}, health {:.0} of {:.0}, {} up, rifle {:?} (full clip {}), grenades {}",
            self.position,
            self.hp,
            self.max_hp,
            self.weapon,
            self.rifle,
            self.rifle_full,
            self.grenades
        )
    }
}

/// What run A (`--save-check-move`) keeps beside the save for run B
/// (`m2-alpha-save<n>.check.txt`; invented, for the checks only): where
/// play began, her state as saved, and the seconds played the record has.
#[derive(Clone, Debug, Default, PartialEq)]
struct CheckNote {
    start: [f32; 3],
    saved: CheckState,
    played: u32,
}

impl CheckNote {
    fn path(save: &std::path::Path) -> std::path::PathBuf {
        let name = save
            .file_name()
            .map_or(String::new(), |n| n.to_string_lossy().into_owned());
        let stem = name.split('.').next().unwrap_or("save").to_owned();
        save.with_file_name(format!("{stem}.check.txt"))
    }

    fn to_text(&self) -> String {
        let [x, y, z] = self.start;
        let [a, b, c] = self.saved.position;
        format!(
            "start {x} {y} {z}\nsaved {a} {b} {c}\nhp {} {}\nrifle {} {} {}\ngrenades {}\nplayed {}\n",
            self.saved.hp,
            self.saved.max_hp,
            self.saved.rifle[0],
            self.saved.rifle[1],
            self.saved.rifle_full,
            self.saved.grenades,
            self.played
        )
    }

    fn from_text(text: &str) -> Option<Self> {
        let mut n = Self::default();
        for line in text.lines() {
            let mut w = line.split_whitespace();
            let key = w.next()?;
            let v: Vec<f32> = w.filter_map(|x| x.parse().ok()).collect();
            match (key, v.as_slice()) {
                ("start", [x, y, z]) => n.start = [*x, *y, *z],
                ("saved", [x, y, z]) => n.saved.position = [*x, *y, *z],
                ("hp", [h, m]) => (n.saved.hp, n.saved.max_hp) = (*h, *m),
                ("rifle", [c, s, f]) => {
                    n.saved.rifle = [*c as u32, *s as u32];
                    n.saved.rifle_full = *f as u32;
                }
                ("grenades", [g]) => n.saved.grenades = *g as u32,
                ("played", [p]) => n.played = *p as u32,
                _ => return None,
            }
        }
        Some(n)
    }
}

/// `--load-check` (or `--save-check-no-world`): where she is after a load
/// (now always the 360's way: the record and the scripts' `LoadSingleton`),
/// against run A's note ([`CheckNote`]) and where this run began
/// (`own_start`): place, health, rifle rounds, and the scripts' own clock
/// (whether their save data came back). PASS when the load did what the
/// 360's does: she is at a start ([`LoadVerdict::ResetToStart`]), at full
/// health with a full rifle clip, and the scripts' clock carried on from
/// the record's play time.
fn load_check(
    game: &Game,
    link: &mut mission::MissionLink,
    note: Option<&CheckNote>,
    own_start: Option<[f32; 3]>,
) -> bool {
    use m2_math::glam::Vec3;
    let Some(note) = note else {
        eprintln!(
            "load-check: FAIL: no check note beside the save (run A with --save-check-move first)"
        );
        return false;
    };
    let Some(now) = CheckState::of(game) else {
        eprintln!("load-check: FAIL: she is not on the island");
        return false;
    };
    let here = Vec3::from(now.position);
    let gap = |to: [f32; 3]| here.distance(Vec3::from(to));
    let level = |to: [f32; 3]| (here - Vec3::from(to)).with_y(0.0).length();
    eprintln!("load-check: now: {}", now.summary());
    eprintln!("load-check: saved: {}", note.saved.summary());
    let mut starts = Vec::new();
    for (what, at, start) in [
        ("the saved place", Some(note.saved.position), false),
        ("run A's start", Some(note.start), true),
        ("this run's start", own_start, true),
    ] {
        match at {
            Some(at) => {
                eprintln!(
                    "load-check: place vs {what} {at:?}: {:.1} m apart ({:.1} m level)",
                    gap(at),
                    level(at)
                );
                if start {
                    starts.push(gap(at));
                }
            }
            None => eprintln!("load-check: place vs {what}: not known"),
        }
    }
    let verdict = LoadVerdict::from_gaps(gap(note.saved.position), &starts);
    let full_health = (now.hp - now.max_hp).abs() < 0.5;
    let full_clip = now.rifle[0] == now.rifle_full;
    let clock = link.stamp_pause().map_or(0, |s| s.played.max(0.0) as u32);
    let story = clock >= note.played;
    let mut ok = verdict == LoadVerdict::ResetToStart;
    for (what, good, said) in [
        (
            "health full",
            full_health,
            format!(
                "{:.0} of {:.0} (saved {:.0})",
                now.hp, now.max_hp, note.saved.hp
            ),
        ),
        (
            "rifle clip full",
            full_clip,
            format!("{:?} (saved {:?})", now.rifle, note.saved.rifle),
        ),
        (
            "story data restored",
            story,
            format!(
                "the scripts' clock {clock} s, the record's {} s",
                note.played
            ),
        ),
    ] {
        eprintln!(
            "load-check: {} {what}: {said}",
            if good { "ok  " } else { "BAD " }
        );
        ok &= good;
    }
    eprintln!(
        "load-check: {} ({:.1} m from the saved place; {WORLD_CHECK_METRES} m counts)",
        verdict.name(),
        gap(note.saved.position)
    );
    eprintln!("load-check: {}", if ok { "PASS" } else { "FAIL" });
    ok
}

/// `--save-check-move`'s preparation for run A: where play began, when
/// she was sent away.
#[derive(Debug, Default)]
struct MoveCheck {
    start: Option<[f32; 3]>,
    sent_at: Option<f32>,
}

/// When `--save-check-move` sends her away, seconds into play; how long
/// she has to land there; how long after landing she is changed and
/// saved (invented).
const MOVE_CHECK_AT: f32 = 10.0;
const MOVE_CHECK_LAND_LIMIT: f32 = 90.0;
const MOVE_CHECK_SETTLE: f32 = 3.0;
/// How far she must be from the start for run A to count.
const MOVE_CHECK_METRES: f32 = 100.0;

/// `--save-check-move`, a tick at `t` seconds: sends her to the first
/// town ([`scene::DEFAULT_SPAWN`], land; from the boat start about 4.6
/// km), and once she has landed there hurts her to half health, spends
/// rifle rounds and a grenade and puts her second weapon up. `Some`
/// when it is time to save (whether the preparation held), with the note
/// for run B (its played time filled in once saved), else `None`.
fn move_check(game: &mut Game, check: &mut MoveCheck, t: f32) -> Option<(bool, CheckNote)> {
    use m2_math::glam::Vec3;
    if t < MOVE_CHECK_AT {
        return None;
    }
    let Some(sent) = check.sent_at else {
        let p = game.scene.player.as_mut()?;
        let start = p.character.position.to_array();
        check.start = Some(start);
        p.driving = None;
        let (x, z) = scene::DEFAULT_SPAWN;
        p.drop_at(Vec3::new(x, 400.0, z));
        game.ride = None;
        game.on_foot = true;
        check.sent_at = Some(t);
        eprintln!("save-check-move: play began at {start:?}; sent to ({x:.0}, {z:.0}) on foot");
        return None;
    };
    let landed = game
        .scene
        .player
        .as_ref()
        .is_some_and(|p| p.landed && p.driving.is_none());
    if !landed {
        if t - sent > MOVE_CHECK_LAND_LIMIT {
            eprintln!("save-check-move: FAIL: she had not landed {MOVE_CHECK_LAND_LIMIT} s after");
            return Some((false, CheckNote::default()));
        }
        return None;
    }
    if t - sent < MOVE_CHECK_SETTLE {
        return None;
    }
    let before = CheckState::of(game)?;
    let c = &mut game.combat;
    c.hp = (c.max_hp * 0.5).round().max(1.0);
    c.rifle_rounds.clip = c.rifle_rounds.clip.saturating_sub(7);
    c.grenades = c.grenades.saturating_sub(1);
    if let Some(w) = c.second {
        c.weapon = w;
    }
    let after = CheckState::of(game)?;
    let start = check.start.unwrap_or_default();
    let away = Vec3::from(after.position).distance(Vec3::from(start));
    eprintln!("save-check-move: before: {}", before.summary());
    eprintln!(
        "save-check-move: saving: {} ({away:.0} m from the start)",
        after.summary()
    );
    let moved = away > MOVE_CHECK_METRES;
    let hurt = (after.hp - before.hp).abs() >= 0.5;
    let armed = after.rifle != before.rifle
        || after.grenades != before.grenades
        || after.weapon != before.weapon;
    for (what, ok) in [
        ("moved over 100 m", moved),
        ("health changed", hurt),
        ("weapons or rounds changed", armed),
    ] {
        eprintln!(
            "save-check-move: {} {what}",
            if ok { "ok  " } else { "BAD " }
        );
    }
    Some((
        moved && hurt && armed,
        CheckNote {
            start,
            saved: after,
            played: 0,
        },
    ))
}

/// `--save-check`: saves the game to pause-menu slot `slot`, reads the
/// file back and compares it with what was saved: the 360's record
/// length and header, the character, cash and fuel, the scripts' save
/// text, and the time played, contract and percent the pause screen
/// stamped as it opened. Each line logged; whether all held.
fn save_check(game: &Game, link: &mission::MissionLink, slot: u32) -> bool {
    let path = pause_save_path(slot);
    eprintln!("save-check: saving to slot {slot} ({})", path.display());
    if !write_save(game, Some(link), &path) {
        eprintln!("save-check: FAIL: nothing was saved");
        return false;
    }
    let mut ok = true;
    let mut check = |what: &str, good: bool, said: String| {
        eprintln!(
            "save-check: {} {what}: {said}",
            if good { "ok  " } else { "BAD " }
        );
        ok &= good;
    };
    let bytes = std::fs::read(&path).unwrap_or_default();
    check(
        "record length",
        bytes.len() == m2_game::save_record::FILE_LEN,
        format!("{:#x} bytes", bytes.len()),
    );
    let header = bytes.get(..8).map(|b| {
        (
            u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
            u32::from_be_bytes([b[4], b[5], b[6], b[7]]),
        )
    });
    check(
        "record header",
        header
            == Some((
                m2_game::profile::RECORD_VERSION,
                m2_game::profile::RECORD_SIZE,
            )),
        format!("version and size {header:x?}"),
    );
    let back = match save::SaveGame::read(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("save-check: FAIL: it does not read back: {e:#}");
            return false;
        }
    };
    check(
        "character",
        back.hero == Some(game.scene.hero),
        format!("{:?} for {}", back.hero, game.scene.hero),
    );
    let pmc = link.pmc_save().unwrap_or_default();
    let got = back.pmc.clone().unwrap_or_default();
    check(
        "cash and fuel",
        (got.cash, got.fuel) == (pmc.cash.max(0.0).round(), pmc.fuel.round()),
        format!(
            "{} and {} (held {} and {})",
            got.cash, got.fuel, pmc.cash, pmc.fuel
        ),
    );
    let text = link.script_save();
    check(
        "scripts' save text",
        back.scripts.is_some() && back.scripts == text,
        format!(
            "{} bytes back, {} held",
            back.scripts.as_ref().map_or(0, String::len),
            text.as_ref().map_or(0, String::len)
        ),
    );
    let said = link.autosave_info().unwrap_or_default();
    check(
        "time played, contract, percent",
        (
            back.info.played,
            back.info.contract.as_str(),
            back.info.percent,
        ) == (
            said.played.max(0.0) as u32,
            said.contract.as_str(),
            said.percent,
        ),
        format!(
            "{} {:?} {}%",
            m2_game::save_record::played_text(back.info.played),
            back.info.contract,
            back.info.percent
        ),
    );
    let now = save::now_secs();
    check(
        "time stamp",
        back.info.saved_at <= now && now - back.info.saved_at < 60,
        format!(
            "{} ({} s ago)",
            back.info.saved_at,
            now.saturating_sub(back.info.saved_at)
        ),
    );
    let world = path.with_extension(save::STALE_WORLD_EXT);
    check(
        "the record alone (no world file)",
        !world.exists(),
        format!(
            "{} {}",
            world.display(),
            if world.exists() { "there" } else { "absent" }
        ),
    );
    eprintln!("save-check: {}", if ok { "PASS" } else { "FAIL" });
    ok
}

fn hud_info(
    game: &Game,
    mission: Option<&mission::MissionLink>,
    fov: f32,
    aspect: f32,
) -> ui::HudInfo {
    let mut info = game.hud_info(mission.and_then(mission::MissionLink::strings));
    if let Some(m) = mission {
        info.mission = Some(m.view());
    }
    let view = game.view(fov, aspect);
    info.view_proj = Some(view.projection * view.view);
    info
}

/// Woken vehicles pictured in a `--screenshot` run (`-wakeN`).
const VEHICLE_WAKE_SHOTS: usize = 8;

/// How often the GPU memory line is logged, seconds of wall clock.
const GPU_LOG_EVERY: u64 = 60;

/// Logs what the backend holds on the GPU (`WgpuBackend::memory`) and
/// what the island has streamed in, every [`GPU_LOG_EVERY`] seconds, to
/// follow video memory over a long run.
fn log_gpu_memory(backend: &WgpuBackend, game: &Game) {
    use std::sync::Mutex;
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let Ok(mut last) = LAST.lock() else {
        return;
    };
    let now = Instant::now();
    if last.is_some_and(|t| now.duration_since(t).as_secs() < GPU_LOG_EVERY) {
        return;
    }
    *last = Some(now);
    let m = backend.memory();
    let mb = |b: u64| b as f64 / (1024.0 * 1024.0);
    eprintln!(
        "gpu memory: {} textures {:.0} MB, {} vertex buffers {:.0} MB, {} index buffers {:.0} MB,          {} materials; world {:?}",
        m.textures,
        mb(m.texture_bytes),
        m.vertex_buffers,
        mb(m.vertex_bytes),
        m.index_buffers,
        mb(m.index_bytes),
        m.materials,
        game.scene.world.as_ref().map(|w| w.stats())
    );
    eprintln!("gpu memory by owner: {}", gpu_owners(backend, &game.scene));
}

/// What the scene and the renderer hold, for the memory log: on the heap,
/// then not. The buffers' pages are the GPU's, but for the `noop`
/// backend's, which the playtest bot runs: those are plain heap.
fn memory_held(backend: &WgpuBackend, game: &Game) -> (Vec<(&'static str, Vec<Held>)>, Vec<Held>) {
    let mut owners = game.scene.memory();
    let m = backend.memory();
    let pages = Held::new("buffer pages", m.pages, m.page_bytes);
    let mut renderer = vec![Held::new(
        "index copies",
        m.index_buffers,
        m.index_copy_bytes,
    )];
    let mut outside = vec![Held::new("textures", m.textures, m.texture_bytes)];
    if backend.is_noop() {
        renderer.push(pages);
    } else {
        outside.push(pages);
    }
    owners.push(("the renderer", renderer));
    owners.push(("the fight", game.combat.memory()));
    (owners, outside)
}

/// Whose models hold the textures on the GPU: per owner its models, and
/// the textures they hold and those textures' MB (a texture two owners
/// share counts in both), then the textures no model holds.
fn gpu_owners(backend: &WgpuBackend, scene: &scene::Scene) -> String {
    use std::collections::HashSet;
    let materials = &scene.materials;
    let mut all = HashSet::new();
    let mut owner = |name: &str, models: &mut dyn Iterator<Item = &m2_engine::GpuModel>| {
        let mut held = HashSet::new();
        let mut count = 0;
        for m in models {
            count += 1;
            for &id in m.material_ids() {
                held.extend(materials.material_textures_held(id).iter().copied());
            }
        }
        let bytes: u64 = (held.iter())
            .filter_map(|&h| materials.uploaded(h))
            .filter_map(|u| backend.texture_bytes(u.handle))
            .sum();
        let textures = held.len();
        all.extend(held);
        format!(
            "{name} {count} models, {textures} textures {:.0} MB",
            bytes as f64 / (1024.0 * 1024.0)
        )
    };
    let island = match &scene.world {
        Some(w) => owner("island", &mut w.gpu_models()),
        None => owner("island", &mut std::iter::empty()),
    };
    let props = owner("state layers", &mut scene.props.gpu_models());
    let moving = owner("moving", &mut scene.moving_gpu_models());
    let flights = owner("flights", &mut scene.flights.gpu_models());
    let asleep = (scene.vehicles.iter())
        .filter(|v| v.model.is_unloaded())
        .count();
    let vehicles = owner(
        "vehicles",
        &mut scene
            .vehicles
            .iter()
            .map(|v| &v.model)
            .filter(|m| !m.is_unloaded()),
    );
    let m = backend.memory();
    let held: u64 = (all.iter())
        .filter_map(|&h| materials.uploaded(h))
        .filter_map(|u| backend.texture_bytes(u.handle))
        .sum();
    format!(
        "{island}; {props}; {moving}; {flights}; {vehicles}, {asleep} asleep; held by none {} textures {:.0} MB",
        m.textures.saturating_sub(all.len()),
        m.texture_bytes.saturating_sub(held) as f64 / (1024.0 * 1024.0)
    )
}

/// What the frames have made of pipelines, for `--pipelines-check`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct PipelineFrames {
    /// Frames noted, and the first one's pipelines made (and ms).
    frames: u64,
    first: Option<(u32, f32)>,
    /// Frames that made any, and the most one made (and ms).
    making: u64,
    most: (u32, f32),
}

impl PipelineFrames {
    /// A frame made `made` pipelines in `ms`.
    fn note(&mut self, made: u32, ms: f32) {
        self.frames += 1;
        self.first.get_or_insert((made, ms));
        if made > 0 {
            self.making += 1;
            if ms > self.most.1 {
                self.most = (made, ms);
            }
        }
    }

    /// `--pipelines-check`'s verdict: the first frame drawn must have
    /// made pipelines (the scene's kinds of draw, met for the first time),
    /// and say so.
    fn verdict(&self) -> (bool, String) {
        let summary = format!(
            "{} frames, {} made pipelines, the most +{} in {:.0} ms",
            self.frames, self.making, self.most.0, self.most.1
        );
        match self.first {
            Some((made, ms)) if made > 0 => (
                true,
                format!("PASS the first frame made +{made} in {ms:.0} ms; {summary}"),
            ),
            Some(_) => (false, format!("FAIL the first frame made none; {summary}")),
            None => (false, "FAIL no frame was drawn".to_owned()),
        }
    }
}

thread_local! {
    static PIPELINE_FRAMES: std::cell::Cell<PipelineFrames> =
        const { std::cell::Cell::new(PipelineFrames { frames: 0, first: None, making: 0, most: (0, 0.0) }) };
}

/// The pipelines the backend made for this frame's draws: their time is
/// the `draw: pipelines` span (inside `draw`), and a frame that made any
/// logs `pipelines: +N (total M) in X ms`.
fn note_pipelines(backend: &mut WgpuBackend) {
    let work = backend.take_pipeline_work();
    let ms = work.took.as_secs_f32() * 1000.0;
    PIPELINE_FRAMES.with(|p| {
        let mut f = p.get();
        f.note(work.made, ms);
        p.set(f);
    });
    if let Some(line) = work.line() {
        spans::add("draw: pipelines", work.took);
        eprintln!("{line}");
    }
    warmup::drew(backend, work.made);
}

/// `--pipelines-check`: prints the verdict of the run's frames
/// ([`PipelineFrames::verdict`]) and exits 1 on a FAIL, 0 on a PASS.
fn pipelines_check() -> ! {
    let (ok, line) = PIPELINE_FRAMES.with(|p| p.get().verdict());
    eprintln!("pipelines-check: {line}");
    errlog::exit(if ok { 0 } else { 1 });
}

/// Streams around the player (or camera) and draws a frame.
fn render(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    hud: Option<&mut ui::Hud>,
) -> anyhow::Result<()> {
    render_frame(backend, game, fov, aspect, hud, true)
}

/// As [`render`]; `world` false streams but draws no world (the new
/// game's cover, [`cover`], before she is placed): the frame is the HUD's
/// alone.
fn render_frame(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    hud: Option<&mut ui::Hud>,
    world: bool,
) -> anyhow::Result<()> {
    let focus = game.focus();
    render_around(backend, game, focus, (fov, aspect), hud, world)
}

/// As [`render_frame`], the world streamed in round `focus` whatever the
/// camera sees.
fn render_around(
    backend: &mut WgpuBackend,
    game: &mut Game,
    focus: m2_math::glam::Vec3,
    (fov, aspect): (f32, f32),
    hud: Option<&mut ui::Hud>,
    world: bool,
) -> anyhow::Result<()> {
    game.lens = (fov, aspect);
    let mut view = game.view(fov, aspect);
    if game.scene.world.is_some() {
        view.lighting.fog_density = 0.00025;
    }
    warmup::step(backend);
    spans::time("stream", || game.scene.update(backend, focus))?;
    log_gpu_memory(backend, game);
    mem_log::log(|| memory_held(backend, game));
    backend.set_repeated_frame(game.scene.repeated_frame);
    let mut queue = DrawQueue::new();
    spans::time("draw", || -> anyhow::Result<()> {
        backend.begin_frame(&view)?;
        if world {
            game.scene.draw(backend, &mut queue, &view, &game.combat)?;
        }
        spans::drawn(queue.flush(&view, backend)?.draws);
        Ok(())
    })?;
    note_pipelines(backend);
    spans::time("present", || match hud {
        Some(hud) => backend.end_frame_with(&mut |t| hud.paint(t)),
        None => backend.end_frame(),
    })?;
    // Within `present`: the frame waiting on the last one's submit, and on
    // the window's next picture (the GPU behind, or vsync).
    let waits = backend.take_waits();
    spans::add("present: submit wait", waits.submit);
    spans::add("present: window wait", waits.window);
    Ok(())
}

/// Renders one frame offscreen and writes it as a binary PPM. On the
/// island, once it has streamed in, the player lands and (with `gait`
/// walk, run or sprint) heads forward for three seconds first.
/// Plays `seconds` on, logging the traffic every five seconds.
/// `--riders`: seats the riders of the vehicles near her, as play does
/// every tick ([`hijack::Hijacks::seat`]), waiting up to 90 s for the
/// clips and their people's models, and logs how they came out. `take`:
/// then she takes the nearest seated driver's vehicle, as the use key
/// does, and the log says where whoever was put out is 3 s on.
fn riders_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    install: &Install,
    fov: f32,
    aspect: f32,
    take: bool,
) -> anyhow::Result<()> {
    let tick = TICK.as_secs_f32();
    let mut h = hijack::Hijacks::start(install, None);
    let mut input = Input::default();
    let waited = Instant::now();
    while h.loading() && waited.elapsed() < Duration::from_secs(120) {
        h.tick(game, &mut input, tick);
        game.step(Intent::default(), tick);
    }
    let waited = Instant::now();
    for i in 0.. {
        h.tick(game, &mut input, tick);
        game.step(Intent::default(), tick);
        h.seat(game, tick);
        // The scene takes what has loaded (people's models) as it draws.
        if i % 10 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
        let done = i > 60 && h.riders.no_kind == 0;
        if done || waited.elapsed() > Duration::from_secs(90) {
            break;
        }
    }
    // Beside the nearest one seated, looking at them, for the picture.
    let here = game.focus();
    let nearest = game
        .scene
        .riders
        .iter()
        .map(|r| {
            let side = r.frame.transform_vector3(m2_math::glam::Vec3::X);
            (r.frame.transform_point3(m2_math::glam::Vec3::ZERO), side)
        })
        .min_by(|a, b| a.0.distance(here).total_cmp(&b.0.distance(here)));
    if let (Some((at, side)), Some(p)) = (nearest, game.scene.player.as_mut()) {
        // Out from the driver's side (the seat's +x), level with them.
        let side = side.with_y(0.0).normalize_or(m2_math::glam::Vec3::X);
        let spot = at + side * 5.0 + m2_math::glam::Vec3::Y * 0.5;
        p.character.position = spot;
        p.character.velocity = m2_math::glam::Vec3::ZERO;
        p.landed = false;
        p.facing = (at.x - spot.x).atan2(at.z - spot.z);
        p.yaw = p.facing;
        eprintln!("riders: the picture from beside {:.1?}", at.to_array());
        for _ in 0..20 {
            game.step(Intent::default(), tick);
            h.seat(game, tick);
        }
    }
    eprintln!("riders: for the picture {:?}", h.riders);
    if take {
        take_for_screenshot(backend, game, &mut h, fov, aspect)?;
    }
    Ok(())
}

/// `--take`: she takes the vehicle of the nearest seated driver; 3 s on,
/// where those put out are and what they do.
fn take_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    h: &mut hijack::Hijacks,
    fov: f32,
    aspect: f32,
) -> anyhow::Result<()> {
    let tick = TICK.as_secs_f32();
    let here = game.focus();
    let driven = |v: &scene::ParkedVehicle| {
        v.crew
            .iter()
            .any(|(seat, _)| seat.to_ascii_lowercase().contains("driver"))
    };
    let pick = game
        .scene
        .riders
        .iter()
        .filter(|r| game.scene.vehicles.get(r.vehicle).is_some_and(driven))
        .map(|r| {
            (
                r.vehicle,
                r.frame.transform_point3(m2_math::glam::Vec3::ZERO),
            )
        })
        .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)));
    let Some((i, at)) = pick else {
        eprintln!("take: no seated driver to take a vehicle from");
        return Ok(());
    };
    let before = game.scene.people.npcs.len();
    if let Some(p) = game.scene.player.as_mut() {
        p.character.position = at;
        p.driving = Some(i);
        p.landed = true;
    }
    game.take_from_driver(i);
    let out = game.scene.people.npcs.len() - before;
    eprintln!(
        "take: the {} at {:.1?}: {out} put out",
        game.scene.vehicles[i].spec.label,
        at.to_array()
    );
    for t in 0..180 {
        game.step(Intent::default(), tick);
        h.seat(game, tick);
        if t % 10 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
    }
    let seated = game
        .scene
        .riders
        .iter()
        .filter(|r| r.prop.is_none() && r.vehicle == i)
        .count();
    for n in &game.scene.people.npcs[before..] {
        let p = n.character.position;
        eprintln!(
            "take: put out, 3 s on: {:.1} m from the seat at {:.1?}, {}, alive {}, landed {}",
            p.distance(at),
            p.to_array(),
            n.doing(),
            n.alive,
            n.landed
        );
    }
    eprintln!("take: riders still drawn in it: {seated}");
    Ok(())
}

fn traffic_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    seconds: f32,
) -> anyhow::Result<()> {
    let tick = TICK.as_secs_f32();
    let mut t = 0.0;
    let mut next_log = 0.0;
    // What lives near her, every 2 s.
    game.census.get_or_insert((2.0, 0.0, 2.0));
    // Out of every road spawner's reach (q770, e763fcb9: "no traffic car
    // came out" in 30 s at the start), she is stood by the nearest one
    // that sends a car along a road: check set-up, not the game's.
    for _ in 0..(2.0 / tick) as u32 {
        game.step(Intent::default(), tick);
    }
    let focus = game.focus();
    let people = &game.scene.people;
    let (road, rejects) = game.traffic.nearest_road(focus, |l| people.layer_in(l));
    eprintln!(
        "traffic: road spawners turned away: {} standing (no route), {} with nothing listed, {} with their layer not in",
        rejects.standing, rejects.nothing_listed, rejects.layer_out
    );
    match road {
        Some((e, name, at, forward, reach)) => {
            let off = flat_distance(at, focus);
            if off > reach * TRAFFIC_STAND {
                let side = forward.cross(m2_math::glam::Vec3::Y).normalize_or_zero();
                let stand = at + side * TRAFFIC_ASIDE;
                if let Some(p) = game.scene.player.as_mut() {
                    p.drop_at(stand);
                }
                eprintln!(
                    "traffic: she is put {TRAFFIC_ASIDE} m beside spawner {e:#x} ({name}, reach {reach:.0} m), {off:.0} m from where she was"
                );
                let waited = Instant::now();
                while !game.scene.player.as_ref().is_some_and(|p| p.landed)
                    && waited.elapsed() < Duration::from_secs(60)
                {
                    game.step(Intent::default(), tick);
                    render(backend, game, fov, aspect, None)?;
                }
            } else {
                eprintln!(
                    "traffic: spawner {e:#x} ({name}) is {off:.0} m off, within its reach {reach:.0} m"
                );
            }
        }
        None => eprintln!(
            "traffic: no road spawner with its layer in to stand her by (see the counts above)"
        ),
    }
    // Each traffic car seen: where first seen and the farthest from there.
    let mut seen: std::collections::HashMap<u32, (m2_math::glam::Vec3, f32)> =
        std::collections::HashMap::new();
    while t <= seconds {
        if t >= next_log {
            next_log += 5.0;
            if let Some(world) = &game.scene.world {
                let focus = game.focus();
                eprintln!("traffic at {t:.0} s:");
                for line in game
                    .traffic
                    .report(&world.physics, &game.scene.vehicles, focus)
                {
                    eprintln!("{line}");
                }
                for line in
                    game.roads
                        .report(&world.physics, &game.scene.vehicles, &world.index.roads)
                {
                    eprintln!("{line}");
                }
            }
        }
        game.step(Intent::default(), tick);
        render(backend, game, fov, aspect, None)?;
        t += tick;
        if let Some(world) = &game.scene.world {
            for v in &game.scene.vehicles {
                let (Some((e, _, _)), Some(id)) = (v.spot, v.id) else {
                    continue;
                };
                if !game.traffic.is_traffic(e) {
                    continue;
                }
                let Some(m) = world.physics.vehicle_transform(id) else {
                    continue;
                };
                let at = m.w_axis.truncate();
                let entry = seen.entry(e).or_insert((at, 0.0));
                entry.1 = entry.1.max(at.distance(entry.0));
            }
        }
    }
    let upside_down: Vec<String> = game.scene.world.as_ref().map_or(Vec::new(), |world| {
        game.scene
            .vehicles
            .iter()
            .filter(|v| v.spot.is_some_and(|(e, _, _)| game.traffic.is_traffic(e)))
            .filter_map(|v| {
                let m = world.physics.vehicle_transform(v.id?)?;
                (m.transform_vector3(m2_math::glam::Vec3::Y)
                    .normalize_or_zero()
                    .y
                    < 0.0)
                    .then(|| v.spec.label.clone())
            })
            .collect()
    });
    let moved = seen
        .values()
        .filter(|(_, far)| *far >= TRAFFIC_MOVED)
        .count();
    eprintln!(
        "traffic: {} traffic cars seen in {seconds:.0} s, {moved} went at least {TRAFFIC_MOVED} m, {} upside down",
        seen.len(),
        upside_down.len()
    );
    match traffic_verdict(seen.len(), moved, &upside_down) {
        Ok(()) => eprintln!("traffic: PASS"),
        Err(why) => eprintln!("traffic: FAIL {why}"),
    }
    Ok(())
}

/// How far a traffic car must get from where it was first seen to count
/// as going, metres (`--traffic`).
const TRAFFIC_MOVED: f32 = 10.0;

/// `--traffic` stands her by the nearest road spawner when she is farther
/// from it than this share of its reach, this many metres to the side of
/// where its car starts (check set-up; invented).
const TRAFFIC_STAND: f32 = 0.5;
const TRAFFIC_ASIDE: f32 = 15.0;

/// Level distance between two points, metres.
fn flat_distance(a: m2_math::glam::Vec3, b: m2_math::glam::Vec3) -> f32 {
    a.with_y(0.0).distance(b.with_y(0.0))
}

/// `--traffic`'s verdict: at least one traffic car seen, at least one
/// going ([`TRAFFIC_MOVED`]), none upside down.
fn traffic_verdict(seen: usize, moved: usize, upside_down: &[String]) -> Result<(), String> {
    if seen == 0 {
        return Err("no traffic car came out".to_owned());
    }
    if moved == 0 {
        return Err(format!(
            "none of {seen} traffic cars went {TRAFFIC_MOVED} m"
        ));
    }
    if !upside_down.is_empty() {
        return Err(format!("upside down: {}", upside_down.join(", ")));
    }
    Ok(())
}

fn screenshot(
    config: &Config,
    install: Option<&Install>,
    mode: &Mode,
    options: &Options,
    out: &std::path::Path,
) -> anyhow::Result<()> {
    let (mut backend, mut game) = screenshot_open(config, install, mode, options)?;
    screenshot_scene(&mut backend, &mut game, config, install, mode, options, out)
}

/// The offscreen backend and the world for [`screenshot_scene`]: what
/// several scenes of one launch share (`--scenes`, [`scenes`]).
fn screenshot_open(
    config: &Config,
    install: Option<&Install>,
    mode: &Mode,
    options: &Options,
) -> anyhow::Result<(WgpuBackend, Box<Game>)> {
    let (w, h) = (config.window.width, config.window.height);
    let mut backend = WgpuBackend::headless(w, h)?;
    eprintln!("adapter: {:?}", backend.adapter_summary());
    warmup::start(&mut backend, true);
    let mut game = build_scene(
        &mut backend,
        install,
        mode,
        options.double_sided,
        config.world.sea_level,
        options.mission,
        config.hero,
        // Not by a check of how the layers' vehicles stand: the
        // catalogue's are the port's own (q769h: two landed on trailers).
        !options.parked_settle_check,
    )?;
    start_startup(
        &mut game,
        install,
        mode,
        options.mission,
        options.load.as_ref(),
    );
    game.scene.people.smarter = config.enhanced.smarter_ai;
    game.semi_gain = config.enhanced.semi_engine_gain;
    Ok((backend, game))
}

/// One offscreen scene in a world [`screenshot_open`] made: waits for the
/// island about her, then plays what `options` ask for and writes `out`.
/// The body is the one `screenshot` had when it owned the backend and the
/// game, left as it was (so its `&mut backend` and `&mut game` are borrows
/// of borrows).
#[allow(clippy::needless_borrow, clippy::too_many_arguments)]
fn screenshot_scene(
    backend: &mut WgpuBackend,
    game: &mut Game,
    config: &Config,
    install: Option<&Install>,
    mode: &Mode,
    options: &Options,
    out: &std::path::Path,
) -> anyhow::Result<()> {
    let (w, h) = (config.window.width, config.window.height);
    // Under the names the body has always used for them.
    let (mut backend, mut game) = (backend, game);
    give_guns(&mut game, &options.guns);
    game.roads.log_to(options.traffic_log.as_deref())?;
    // Each scene of `--scenes` by its own arguments.
    game.tank_camera_log = options.tank_camera_log;
    game.hijack_camera_log = options.hijack_camera_log;
    if options.fly {
        game.on_foot = false;
    }
    let route = options
        .bench
        .and(game.scene.world.as_ref())
        .map(|w| bench::Route::new(&w.index));
    if let Some(r) = &route {
        game.camera = r.pose(0.0);
    }
    let fov = config.camera.fov;
    let mut aspect = w as f32 / h as f32;
    let tick = TICK.as_secs_f32();
    // Characters a little way into their clip, mid-stride when moving.
    game.scene.tick(0.4);
    render(&mut backend, &mut game, fov, aspect, None)?;
    // Let the island stream in before the picture is taken.
    let started = Instant::now();
    while let Some(world) = &game.scene.world {
        let stats = world.stats();
        let waiting = game
            .scene
            .player
            .as_ref()
            .is_some_and(|p| game.on_foot && !p.landed);
        if (stats.pending == 0 && !waiting) || started.elapsed() > Duration::from_secs(180) {
            eprintln!("{stats:?} after {:.1} s", started.elapsed().as_secs_f32());
            eprintln!("atmosphere: {:?}", world.index.atmosphere);
            for r in &world.index.atmosphere_regions {
                let names: Vec<String> = r
                    .settings
                    .iter()
                    .map(|(n, a)| {
                        format!(
                            "{n:08x} light time {} intensity {}",
                            a.light_time[0], a.light_intensity
                        )
                    })
                    .collect();
                eprintln!(
                    "atmosphere region {} {:08x}: {} corners, {:.0} m2, {}",
                    r.name,
                    r.entity,
                    r.outline.len(),
                    r.area,
                    names.join("; ")
                );
            }
            break;
        }
        game.step(Intent::default(), tick);
        render(&mut backend, &mut game, fov, aspect, None)?;
    }
    // And for the vehicles and people, and the people to find their feet,
    // and for the vehicles to be parked by her (a look for a spot can take
    // a while: not timed). The island's own vehicles get half a minute, as
    // one may fail, and the props within reach two minutes: the frames
    // are timed as play goes, not as the island first loads.
    while game.scene.world.is_some()
        && (game.scene.vehicles_loading()
            || (game.on_foot
                && game.scene.player.as_ref().is_some_and(|p| p.landed)
                && !game.parking_done())
            || (game.island_vehicles_loading() && started.elapsed() < Duration::from_secs(30))
            || (!game.scene.props.settled() && started.elapsed() < Duration::from_secs(120)))
        && started.elapsed() < Duration::from_secs(300)
    {
        game.step(Intent::default(), tick);
        render(&mut backend, &mut game, fov, aspect, None)?;
    }
    eprintln!(
        "props within reach {} after {:.1} s",
        if game.scene.props.settled() {
            "loaded"
        } else {
            "still loading"
        },
        started.elapsed().as_secs_f32()
    );
    if let Some(setup) = &options.coop {
        let walk = options.gait.filter(|_| game.on_foot);
        return coop::offscreen(
            &mut backend,
            &mut game,
            setup,
            options.coop_seconds,
            walk,
            fov,
            aspect,
            out,
        );
    }
    if let (Some(seconds), Some(route)) = (options.bench, &route) {
        run_bench(&mut backend, &mut game, route, seconds, fov, aspect)?;
        write_ppm(&backend, out)?;
        return Ok(());
    }
    // The last frames are timed: the frame rate here, for checking.
    // Where the time goes: the tick, streaming, building the draws, and
    // submitting the frame.
    let timed = Instant::now();
    let mut parts = [0.0f32; 4];
    game.scene.streamed = Default::default();
    for _ in 0..FRAMES_TIMED {
        let mut lap = Instant::now();
        let mut split = |i: usize, lap: &mut Instant| {
            parts[i] += lap.elapsed().as_secs_f32();
            *lap = Instant::now();
        };
        game.step(Intent::default(), tick);
        split(0, &mut lap);
        let mut view = game.view(fov, aspect);
        view.lighting.fog_density = 0.00025;
        let focus = game.focus();
        game.scene.update(&mut *backend, focus)?;
        split(1, &mut lap);
        let mut queue = DrawQueue::new();
        backend.begin_frame(&view)?;
        game.scene
            .draw(&mut *backend, &mut queue, &view, &game.combat)?;
        queue.flush(&view, &mut *backend)?;
        split(2, &mut lap);
        backend.end_frame()?;
        split(3, &mut lap);
    }
    let each = timed.elapsed().as_secs_f32() / FRAMES_TIMED as f32;
    let ms = parts.map(|p| p * 1000.0 / FRAMES_TIMED as f32);
    let streamed = game
        .scene
        .streamed
        .map(|d| d.as_secs_f32() * 1000.0 / FRAMES_TIMED as f32);
    eprintln!(
        "frames: {:.2} ms each ({:.0} fps) over {FRAMES_TIMED}, with a tick each: \
         tick {:.2}, streaming {:.2} (the island {:.2}, vehicles and people {:.2}, \
         props {:.2}), draws {:.2}, submit {:.2} ms",
        each * 1000.0,
        1.0 / each.max(1e-6),
        ms[0],
        ms[1],
        streamed[0],
        streamed[1],
        streamed[2],
        ms[2],
        ms[3]
    );
    eprintln!("props: {}", game.scene.props.counts());
    let people = &game.scene.people;
    eprintln!(
        "people: {} kinds, {} about ({} soldiers, {} story characters, {} patrolling, {} landed) after {:.1} s",
        people.kinds.len(),
        people.npcs.len(),
        people.npcs.iter().filter(|n| n.soldier).count(),
        people.npcs.iter().filter(|n| n.held).count(),
        people.npcs.iter().filter(|n| n.patrolling()).count(),
        people.npcs.iter().filter(|n| n.landed).count(),
        started.elapsed().as_secs_f32()
    );
    if let Some(world) = &game.scene.world {
        // Where the soldiers' spawns are, for checking placement.
        let focus = game.focus();
        let spawns = &world.index.spawns;
        let mut near: Vec<(f32, &m2_engine::world::SpawnPoint)> = spawns
            .iter()
            .map(|s| (s.position.distance(focus), s))
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        eprintln!(
            "spawns: {} ({} named for a soldier); nearest: {}",
            spawns.len(),
            spawns
                .iter()
                .filter(|s| people.kind_for(&s.name).is_some())
                .count(),
            near.iter()
                .take(6)
                .map(|(d, s)| format!("{:?} {d:.0} m", s.name))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for (d, s) in near.iter().take(options.list_spawns) {
            eprintln!(
                "  spawn {:08x} {:?} {d:.0} m at {:.0}, template {:?}, layer {} ({}), {} route points, {}{}{}",
                s.entity,
                s.name,
                s.position,
                s.template,
                match (s.layer, s.static_layer) {
                    (Some(l), true) => format!("static {l:08x}"),
                    (Some(l), false) => format!("{l:08x}"),
                    (None, _) => "none".to_owned(),
                },
                if people.layer_in(s.layer) {
                    "in"
                } else {
                    "out"
                },
                s.route.len(),
                people.stands_as(s),
                if people.mission_soldiers.contains(&s.entity) {
                    ", a mission's target"
                } else {
                    ""
                },
                if people.npcs.iter().any(|n| n.spawn == Some(s.entity)) {
                    ", standing"
                } else {
                    ""
                }
            );
        }
    }
    if let Some(seconds) = options.traffic {
        traffic_for_screenshot(&mut backend, &mut game, fov, aspect, seconds)?;
    }
    if options.riders
        && let Some(install) = install
    {
        riders_for_screenshot(&mut backend, &mut game, install, fov, aspect, options.take)?;
    }
    game.scene.hide_fx = options.no_fx;
    if options.old_fx {
        game.scene.particles = None;
    }
    if options.probe {
        probe_for_screenshot(&game);
    }
    let mut link = None;
    if options.mission
        && let Some(install) = install
    {
        link = Some(mission_for_screenshot(
            &mut backend,
            &mut game,
            install,
            options,
            fov,
            aspect,
            out,
        )?);
    } else if options.load.is_some() {
        // Without the scripts only the world's reset of the 360's load
        // (0x8230C740) is done: the rest is the scripts'.
        game.reset_for_load();
    }
    if let Some(path) = &options.save_to {
        write_save(&game, link.as_ref(), path);
    }
    if options.gates {
        if let Some(install) = install {
            eprintln!(
                "sound: {} of the fight's 6 sounds found",
                sound::fight_sounds_found(install)
            );
        }
        gates_for_screenshot(&mut backend, &mut game, fov, aspect, out)?;
    }
    if let Some(stage) = options
        .satellite
        .filter(|_| game.on_foot && game.scene.player.is_some())
    {
        satellite_for_screenshot(
            &mut backend,
            &mut game,
            fov,
            aspect,
            stage,
            options.fight_wait,
        )?;
    } else if options.stagger_check && game.on_foot && game.scene.player.is_some() {
        stagger_check(&mut game);
    } else if options.stumble_check && game.on_foot && game.scene.player.is_some() {
        let mut i = 0u32;
        stumble_check::run(&mut game, tick, |game, intent| {
            game.step(intent, tick);
            i += 1;
            if i.is_multiple_of(30) {
                render(&mut backend, game, fov, aspect, None)?;
            }
            Ok(())
        })?;
    } else if options.jump_check && game.on_foot && game.scene.player.is_some() {
        let mut i = 0u32;
        jump_check::run(&mut game, tick, |game, intent| {
            game.step(intent, tick);
            i += 1;
            if i.is_multiple_of(30) {
                render(&mut backend, game, fov, aspect, None)?;
            }
            Ok(())
        })?;
    } else if options.jump_fire_check && game.on_foot && game.scene.player.is_some() {
        let mut i = 0u32;
        jump_fire_check::run(&mut game, tick, |game, intent| {
            game.step(intent, tick);
            i += 1;
            if i.is_multiple_of(30) {
                render(&mut backend, game, fov, aspect, None)?;
            }
            Ok(())
        })?;
    } else if options.low_roof_check && game.on_foot && game.scene.player.is_some() {
        let mut i = 0u32;
        low_roof_check::run(&mut game, tick, |game, intent| {
            game.step(intent, tick);
            i += 1;
            if i.is_multiple_of(30) {
                render(&mut backend, game, fov, aspect, None)?;
            }
            Ok(())
        })?;
    } else if options.spawn_fade_check && game.on_foot && game.scene.player.is_some() {
        let mut i = 0u32;
        spawn_fade_check::run(&mut game, tick, |game, intent| {
            game.step(intent, tick);
            i += 1;
            if i.is_multiple_of(spawn_fade_check::EVERY) {
                render(&mut backend, game, fov, aspect, None)?;
            }
            Ok(())
        })?;
    } else if options.passers_by_check && game.on_foot && game.scene.player.is_some() {
        let mut i = 0u32;
        passers_by_check::run(&mut game, tick, |game, intent| {
            game.step(intent, tick);
            i += 1;
            if i.is_multiple_of(10) {
                render(&mut backend, game, fov, aspect, None)?;
            }
            Ok(())
        })?;
    } else if options.structure_check && game.on_foot && game.scene.player.is_some() {
        let mut i = 0u32;
        structure_check::run(&mut game, tick, |game, intent| {
            game.step(intent, tick);
            i += 1;
            if i.is_multiple_of(30) {
                render(&mut backend, game, fov, aspect, None)?;
            }
            Ok(())
        })?;
    } else if options.walk_check && game.on_foot && game.scene.player.is_some() {
        let mut i = 0u32;
        walk_check::run(&mut game, tick, |game, intent| {
            game.step(intent, tick);
            i += 1;
            if i.is_multiple_of(30) {
                render(&mut backend, game, fov, aspect, None)?;
            }
            Ok(())
        })?;
    } else if let Some(scene) = options
        .autoplay_check
        .as_deref()
        .filter(|s| autoplay_check::at_the_wheel(s) == Some(false))
        .filter(|_| game.on_foot && game.scene.player.is_some())
    {
        let mut i = 0u32;
        autoplay_check::run(&mut game, scene, tick, |game, intent| {
            game.step(intent, tick);
            i += 1;
            if i.is_multiple_of(30) {
                render(&mut backend, game, fov, aspect, None)?;
            }
            Ok(())
        })?;
    } else if options.provoked_disguise_check {
        provoked_disguise_check();
    } else if options.disguise_check {
        disguise_check();
    } else if options.pda_pause_check && game.on_foot && game.scene.player.is_some() {
        pda_pause_check(&mut game, tick);
    } else if options.photo_check && game.on_foot && game.scene.player.is_some() {
        photo::check(&mut backend, &mut game, fov, aspect, out);
    } else if options.shuffle_test && game.on_foot && game.scene.player.is_some() {
        shuffle_test(&mut game);
    } else if options.fight && game.on_foot && game.scene.player.is_some() {
        fight_for_screenshot(&mut backend, &mut game, fov, aspect, options.fight_wait)?;
    } else if let Some(rockets) = options
        .demolish
        .filter(|_| game.on_foot && game.scene.player.is_some())
    {
        demolish_for_screenshot(&mut backend, &mut game, fov, aspect, rockets, out)?;
    } else if options.blast && game.on_foot && game.scene.player.is_some() {
        blast_for_screenshot(&mut backend, &mut game, fov, aspect, options)?;
    } else if options.drive && game.on_foot && game.scene.player.is_some() {
        drive_for_screenshot(&mut backend, &mut game, fov, aspect, options, install)?;
    } else if game.on_foot && game.scene.player.is_some() {
        let gait = options.gait.unwrap_or(Gait::Idle);
        let intent = Intent {
            movement: if gait == Gait::Idle {
                Default::default()
            } else {
                m2_math::glam::Vec2::Y
            },
            walk: gait == Gait::Walk,
            sprint: matches!(gait, Gait::Sprint | Gait::FullSprint),
            ..Intent::default()
        };
        let from = game.scene.player.as_ref().map(|p| p.character.position);
        // A jump, throw or bash starts this many ticks before the picture.
        let lead = (options.lead.unwrap_or(0.2) * 60.0)
            .round()
            .clamp(1.0, 179.0) as usize;
        // The crate's grenade launcher, as she takes it up: three clips.
        if options.weapon == Some(combat::Weapon::GrenadeLauncher) {
            game.combat
                .equip(combat::Weapon::GrenadeLauncher, 3 * combat::LAUNCHER_CLIP);
        }
        game.combat.homing_check = options.homing_check;
        // A launcher on her back, the rifle up.
        if let Some(w) = options.slung {
            game.combat.equip(w, 3 * combat::LAUNCHER_CLIP);
            game.combat.weapon = options.weapon.unwrap_or(combat::Weapon::Rifle);
        }
        // `--reload`: rounds spent first, so the clip has room.
        if options.reload {
            let r = &mut game.combat.rifle_rounds;
            r.clip = r.clip.saturating_sub(5);
        }
        // `--walk-seconds`: she goes on this long (3 s by default).
        let ticks = options
            .walk_seconds
            .map_or(180, |s| (s * 60.0).round() as usize);
        // `--npc-swim`: the soldier put in the water.
        let (mut swimmer, mut swim_gave_up): (Option<u32>, bool) = (None, false);
        // `--knock-nearest`: the person picked (index into the people).
        let mut knocked: Option<usize> = None;
        // `--swim-ashore`: how long she has swum.
        let mut swum = 0.0f32;
        // `--swim-ashore`: her first turn for the shore (heading, tick),
        // logged each frame until she faces it.
        let mut turn_to: Option<(f32, usize)> = None;
        let knock_tick = options
            .knock_nearest
            .map(|(s, how)| ((s * 60.0).round() as usize, how));
        // `--face-deg`: the way she starts facing, the camera behind her.
        if let (Some(d), Some(p)) = (options.face_deg, game.scene.player.as_mut()) {
            let yaw = d.to_radians();
            p.facing = yaw;
            p.yaw = yaw;
            eprintln!("face: she starts facing {d:.0} degrees from +z");
        }
        // Where she was asked to start, and where she is.
        if let (Some((x, z)), Some(p)) = (options.spawn, game.scene.player.as_ref()) {
            let at = p.character.position;
            let off = m2_math::glam::Vec2::new(at.x - x, at.z - z).length();
            eprintln!(
                "spawn: asked for {x:.0},{z:.0}; she is at {at:.1}, {off:.0} m from it{}",
                if off > 50.0 { " (NOT where asked)" } else { "" }
            );
        }
        // `--use-nearest`: the tick, and the person called over.
        let use_tick = options.use_nearest.map(|s| (s * 60.0).round() as usize);
        let mut user: Option<usize> = None;
        // `--face-test`: the person picked, and the tick it starts.
        let face_tick = options.face_test.map(|s| (s * 60.0).round() as usize);
        let mut face_who: Option<usize> = None;
        for i in 0..ticks {
            if let Some(at) = face_tick {
                face_test_step(&mut game, &mut face_who, i, at);
            }
            if use_tick == Some(i) {
                user = use_pick(&mut game);
            }
            if let (Some(at), Some(k)) = (use_tick, user)
                && i > at
                && (i - at).is_multiple_of(60)
                && let Some(n) = game.scene.people.npcs.get(k)
            {
                eprintln!(
                    "use-check: {} s: person {k} {} ({:?}), at {:.1}",
                    (i - at) / 60,
                    if n.seated_at_use() {
                        "seated"
                    } else if n.using().is_some() {
                        "on the way"
                    } else {
                        "not using it"
                    },
                    n.using(),
                    n.character.position
                );
            }
            if let Some((at, how)) = knock_tick
                && i == at
            {
                knocked = knock_pick(&mut game, how);
            }
            if let (Some((at, how)), Some(k)) = (knock_tick, knocked)
                && i == at + 12
            {
                knock_other(&mut game, k, how);
            }
            let knock_bash = matches!(knock_tick, Some((at, KnockHow::Bash)) if i == at + 12)
                && knocked.is_some();
            if let (Some(face), Some(p)) = (options.face, game.scene.player.as_mut()) {
                p.yaw = face;
                if i == 0 {
                    p.facing = face;
                }
            }
            if let (Some(pitch), Some(p)) = (options.pitch, game.scene.player.as_mut()) {
                p.pitch = pitch;
            }
            // The bash clip asked for, with its blow's time.
            if let (Some(want), Some(p)) = (options.bash_clip, game.scene.player.as_mut())
                && i == 0
            {
                let found = p.model.as_ref().and_then(|(_, rig)| {
                    let c = rig.clips.iter().position(|c| c.hash == want)?;
                    let at = rig.clips[c]
                        .clip
                        .events
                        .iter()
                        .find(|e| e.name.eq_ignore_ascii_case("meleebash"))
                        .map_or(0.37, |e| e.time);
                    Some((c, at))
                });
                match found {
                    Some(clip) => p.clips.bash = Some(clip),
                    None => eprintln!("--bash-clip {want:08x}: she has no such clip"),
                }
            }
            // A jump takes the picture on the way up (by default), a
            // throw with the grenade still in her hand; aiming, the
            // weapon comes up for the last second.
            let jump = (options.jump && i == ticks - lead) || (options.jump_spam && i % 6 == 0);
            // With --jump-with-enter too, the scripts take her controls a
            // moment into the jump, as the contract's end does when its
            // fanfare is closed with the pad's A (playtest 8: she hung in
            // the air till the screen went black); where she is after.
            if options.jump && options.jump_with_enter && i > ticks - lead {
                if i == ticks - lead + 5 {
                    game.input_locked = true;
                    eprintln!("held: her controls taken 5 ticks into the jump");
                }
                if i % 6 == 0
                    && let Some(p) = &game.scene.player
                {
                    eprintln!(
                        "held: tick {i}, she is at {:.2}, landed {}, grounded {}, rising {:.2} m/s",
                        p.character.position,
                        p.landed,
                        p.character.grounded,
                        p.character.velocity.y
                    );
                }
            }
            let trigger = combat::Trigger {
                aim: options.aim && i + 60 >= ticks,
                // The last shot's flash is still up for the picture.
                fire: options.fire && i + 3 == ticks,
                throw: options.throw && i == ticks - lead,
                melee: (options.bash && i == ticks - lead) || knock_bash,
                reload: options.reload && i == ticks - lead,
                select: options.weapon.filter(|_| i == 0).or_else(|| {
                    (options.switch && i == ticks - lead).then_some(match game.combat.weapon {
                        combat::Weapon::Rifle => combat::Weapon::Rpg,
                        _ => combat::Weapon::Rifle,
                    })
                }),
                ..combat::Trigger::default()
            };
            // `--npc-swim`: once a soldier is in play, the nearest is put in
            // the nearest water out of his depth (2 m deep) from `ahead`
            // metres out, at its surface, and she 8 m back from him.
            if let (Some(ahead), None, false) = (options.npc_swim, swimmer, swim_gave_up)
                && game
                    .scene
                    .people
                    .npcs
                    .iter()
                    .any(|n| n.soldier && n.alive && n.landed)
                && let (Some(p), Some(w)) = (&game.scene.player, &game.scene.world)
            {
                let her = p.character.position;
                let deep = |to: m2_math::glam::Vec3| {
                    let s = w.physics.water_at(to.x, to.z)?;
                    let (d, _) =
                        w.physics
                            .cast_ray(to.with_y(s + 30.0), -m2_math::glam::Vec3::Y, 400.0)?;
                    (d - 30.0 > 2.0).then_some(s)
                };
                let found = (0..40).map(|r| ahead + r as f32 * 10.0).find_map(|r| {
                    (0..16).find_map(|k| {
                        let a = p.facing + k as f32 * std::f32::consts::TAU / 16.0;
                        let way = m2_math::glam::Vec3::new(a.sin(), 0.0, a.cos());
                        let to = her + way * r;
                        deep(to).map(|s| (to.with_y(s), way))
                    })
                });
                match found {
                    Some((to, way)) => {
                        let back = her + (to - her).with_y(0.0) - way * 8.0;
                        let n = game
                            .scene
                            .people
                            .npcs
                            .iter_mut()
                            .filter(|n| n.soldier && n.alive && n.landed)
                            .min_by(|a, b| {
                                let d = |n: &npc::Npc| n.character.position.distance_squared(her);
                                d(a).total_cmp(&d(b))
                            })
                            .expect("a soldier is in play");
                        eprintln!(
                            "npc-swim: {:08x} put from {:.1} to {to:.1}, {:.0} m from where she was; she goes to {:.1}",
                            n.spawn.unwrap_or(0),
                            n.character.position,
                            to.distance(her),
                            back
                        );
                        n.character.position = to;
                        n.character.velocity = m2_math::glam::Vec3::ZERO;
                        n.alert = false;
                        swimmer = n.spawn;
                        if let Some(p) = game.scene.player.as_mut() {
                            p.drop_at(back + m2_math::glam::Vec3::Y * 2.0);
                            p.facing = way.x.atan2(way.z);
                            p.yaw = p.facing;
                        }
                    }
                    None => {
                        eprintln!(
                            "npc-swim: no water out of his depth within {:.0} m",
                            ahead + 390.0
                        );
                        swim_gave_up = true;
                    }
                }
            }
            if options.pickup
                && i == ticks - lead
                && let Some(p) = game.scene.player.as_mut()
                && !p.start_pickup()
            {
                eprintln!("--pickup: she has no pickup clip, or is busy");
            }
            // `--swim-ashore`: after so long in the water, each second she
            // turns for the nearest shore she can stand on.
            if let (Some(after), Some(p)) = (options.swim_ashore, game.scene.player.as_mut()) {
                swum = if p.swimming() { swum + tick } else { 0.0 };
                if swum >= after
                    && i % 60 == 0
                    && let Some(w) = game.scene.world.as_ref()
                {
                    let at = p.character.position;
                    match npc::shore(&w.physics, at, p.character.radius) {
                        Some(s) => {
                            let face = (s.x - at.x).atan2(s.z - at.z);
                            if turn_to.is_none() {
                                turn_to = Some((face, i));
                            }
                            p.yaw = face;
                            eprintln!(
                                "swim-ashore: {swum:.0} s in, turning to the shore at {s:.1}, {:.1} m off",
                                (s - at).with_y(0.0).length()
                            );
                        }
                        None => {
                            eprintln!("swim-ashore: {swum:.0} s in, no shore found from {at:.1}")
                        }
                    }
                }
            }
            let mut intent = Intent {
                jump,
                hold_jump: jump,
                trigger,
                ..intent
            };
            // Her gun's lens as she aims (as play does; no scope press).
            game.aim_lens(&mut intent, false, 0, tick);
            game.step(intent, tick);
            // `--swim-ashore`: her heading each frame of that first turn,
            // to time it (`swim-turn:` lines), until within a degree.
            if let (Some((face, from)), Some(p)) = (turn_to, game.scene.player.as_ref())
                && from != usize::MAX
            {
                let off = (p.facing - face + std::f32::consts::PI)
                    .rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                eprintln!(
                    "swim-turn: {:.3} s heading {:.1} deg, {:.1} deg off the shore",
                    (i - from) as f32 * tick,
                    p.facing.to_degrees(),
                    off.to_degrees()
                );
                if off.abs() < 1f32.to_radians() {
                    eprintln!(
                        "swim-turn: faced the shore in {:.3} s",
                        (i - from) as f32 * tick
                    );
                    turn_to = Some((face, usize::MAX));
                }
            }
            // With `--walk-seconds`, where she is each second: how deep the
            // sea is over her feet, and whether she swims.
            if options.walk_seconds.is_some()
                && i % 60 == 59
                && let (Some(p), Some(w)) = (&game.scene.player, &game.scene.world)
            {
                let at = p.character.position;
                let body = p.model_matrix().w_axis.y;
                eprintln!(
                    "walk: {:.0} s at {at:.1}, sea {} over her feet, model origin {}, {}",
                    (i + 1) as f32 / 60.0,
                    w.physics
                        .water()
                        .map_or("none".to_owned(), |s| format!("{:.2} m", s - at.y)),
                    w.physics
                        .water_at(at.x, at.z)
                        .map_or("-".to_owned(), |s| format!(
                            "{:.2} m under the surface",
                            s - body
                        )),
                    if p.swimming() {
                        "swimming"
                    } else {
                        "on her feet"
                    }
                );
            }
            // With `--npc-swim`, each second: where the soldier put in the
            // water is, how deep it is over his feet, and what he does.
            if options.npc_swim.is_some()
                && i % 60 == 59
                && let (Some(p), Some(w)) = (&game.scene.player, &game.scene.world)
                && let Some(n) = game
                    .scene
                    .people
                    .npcs
                    .iter()
                    .find(|n| swimmer.is_some() && n.spawn == swimmer)
            {
                let at = n.character.position;
                let water = w.physics.water_at(at.x, at.z);
                let ground = w
                    .physics
                    .cast_ray(
                        at.with_y(at.y.max(water.unwrap_or(at.y)) + 1.0),
                        -m2_math::glam::Vec3::Y,
                        400.0,
                    )
                    .map(|(d, _)| at.y.max(water.unwrap_or(at.y)) + 1.0 - d);
                let clip = n
                    .rig
                    .animator
                    .current()
                    .map_or(0, |(c, _)| n.rig.clips[c].hash);
                eprintln!(
                    "npc-swim: {:.0} s {:08x} at {at:.2}, water {} over his feet, ground {} under the surface, model origin {}, shore {:?}, {}, clip {clip:08x}, {:.1} m from her",
                    (i + 1) as f32 / 60.0,
                    n.spawn.unwrap_or(0),
                    water.map_or("none".to_owned(), |s| format!("{:.2} m", s - at.y)),
                    match (water, ground) {
                        (Some(s), Some(g)) => format!("{:.2} m", s - g),
                        _ => "-".to_owned(),
                    },
                    water.map_or("-".to_owned(), |s| format!(
                        "{:.2} m under the surface",
                        s - n.model_matrix().w_axis.y
                    )),
                    n.swim.and_then(|s| s.goal),
                    if n.swimming() {
                        "swimming"
                    } else {
                        "on his feet"
                    },
                    at.distance(p.character.position)
                );
            }
            if i % 60 == 59 {
                let second = (i + 1) / 60;
                if let Some(k) = knocked {
                    knock_log(&game, k, second);
                }
                if options.people_watch {
                    people_watch(&game, second);
                }
            }
            let t = (i + 1) as f32 / 60.0;
            for &s in options
                .check_shots
                .iter()
                .filter(|&&s| t >= s && t - 1.0 / 60.0 < s)
            {
                render(&mut backend, &mut game, fov, aspect, None)?;
                let stem = out
                    .file_stem()
                    .map_or("shot".into(), |n| n.to_string_lossy().into_owned());
                let path = out.with_file_name(format!("{stem}-at{s}.ppm"));
                write_ppm(&backend, &path)?;
                eprintln!("check-shot: {s} s in: {}", path.display());
            }
            if i % 30 == 0 {
                // Keep streaming around her as she goes.
                render(&mut backend, &mut game, fov, aspect, None)?;
            }
        }
        if let (Some(p), Some(from)) = (&game.scene.player, from) {
            let hash = |c: usize| p.model.as_ref().map_or(0, |(_, r)| r.clips[c].hash);
            eprintln!(
                "player: {:?} from {from:.2} to {:.2}, grounded {}, clip {:?}, upper {:?}, throwing {:?}, grenade in hand {}, grenades out {}, bashing {:?}",
                gait,
                p.character.position,
                p.character.grounded,
                p.model
                    .as_ref()
                    .and_then(|(_, r)| r.animator.current())
                    .map(|(c, t)| format!("{:08x} at {t:.2} s", hash(c))),
                p.model
                    .as_ref()
                    .and_then(|(_, r)| r.animator.upper())
                    .map(|c| format!("{:08x}", hash(c))),
                p.throwing,
                game.combat.grenade_in_hand(),
                game.combat
                    .projectiles()
                    .filter(|(what, ..)| *what == combat::Flying::Grenade)
                    .count(),
                p.bashing,
            );
        }
    }
    if options.closeup
        && let Some(p) = &game.scene.player
    {
        // From her right and a little ahead, at chest height.
        let chest = p.character.position + m2_math::glam::Vec3::Y * 1.25;
        let ahead = m2_math::glam::Vec3::new(p.facing.sin(), 0.0, p.facing.cos());
        let right = m2_math::glam::Vec3::new(-ahead.z, 0.0, ahead.x);
        game.on_foot = false;
        game.camera = FlyCamera::looking_at(chest + right * 1.3 + ahead * 0.9, chest);
        eprintln!("closeup: chest {chest:.2}, facing {ahead:.2}");
        if let Some(line) = describe_hold(&game) {
            eprintln!("closeup: {line}");
        }
    }
    if options.behind
        && let Some(p) = &game.scene.player
    {
        // From behind her and a little to her right, at shoulder height.
        let shoulders = p.character.position + m2_math::glam::Vec3::Y * 1.4;
        let ahead = m2_math::glam::Vec3::new(p.facing.sin(), 0.0, p.facing.cos());
        let right = m2_math::glam::Vec3::new(-ahead.z, 0.0, ahead.x);
        game.on_foot = false;
        game.camera = FlyCamera::looking_at(shoulders - ahead * 1.6 + right * 0.5, shoulders);
        for line in describe_slung(&game) {
            eprintln!("behind: {line}");
        }
    }
    if options.flicker_check || options.flicker_grass {
        let grass = options.flicker_grass;
        let ok = flicker::check(&mut backend, &mut game, fov, aspect, out, grass)?;
        errlog::exit(if ok { 0 } else { 1 });
    }
    if let (Some(reach), Some(link)) = (options.mission_look, &link) {
        look_at_marker(&mut backend, &mut game, link, reach, fov, aspect)?;
    }
    if let Some(reach) = options.look_pickup {
        look_at_pickup(&mut game, reach);
    }
    if options.marker_test {
        marker_test(&mut backend, &mut game, fov, aspect)?;
    }
    if let Some(p) = game.scene.player.as_ref().filter(|_| game.on_foot) {
        // Hits from around her, as the camera sees it: 0 ahead, 90 right.
        let at = p.character.position + m2_math::glam::Vec3::Y;
        let look = FlyCamera {
            yaw: game.view_heading(),
            ..game.camera
        };
        let ahead = look.forward().with_y(0.0).normalize_or_zero();
        let right = look.right();
        for d in &options.hit_from {
            let (s, c) = d.to_radians().sin_cos();
            game.combat
                .hurt_from(15.0, at + (ahead * c + right * s) * 10.0);
        }
    }
    if let Some(zoom) = options.binoculars
        && let Some(p) = game.scene.player.as_mut()
    {
        let mut b = binoculars::Binoculars::up(p.yaw, p.pitch);
        b.camera.zoom = f32::from(zoom).clamp(b.camera.params.min, b.camera.params.max);
        p.binoculars = Some(b);
    }
    if options.pda {
        game.support.pda = true;
    }
    // The picture, with the HUD (the game's, once its scripts have
    // started and run two seconds, for its boxes to have opened and the
    // gun box to have switched; half of one for hits, whose arcs fade).
    let mut hud = ui::Hud::new();
    hud.game = game_hud(install, mode, options.old_hud, &game);
    hud.loading = loading_screen(install);
    let mut settings = config.clone();
    let mut info = hud_info(&game, link.as_ref(), fov, aspect);
    if hud.game.is_some() {
        // The video screen as for a window of the picture's size, its
        // lists the primary monitor's modes.
        let video = pause::Video {
            width: w,
            height: h,
            fullscreen: None,
        };
        let modes = if options.pause {
            display::primary_modes()
        } else {
            Vec::new()
        };
        if options.pause {
            eprintln!("pause: the monitor offers {} modes", modes.len());
        }
        let mut state = gamehud::HudState::of(&mut game);
        state.pause = options.pause;
        state.pause_settings.profile = game.scene.hero.full_name().into();
        state.pause_settings.video = video;
        state.pause_settings.modes = modes.clone();
        // For checking the joystick table without a pad: one reads as
        // connected, and this button answers the table's waits.
        if let Ok(button) = std::env::var("M2_FAKE_PAD") {
            state.pause_pad = pause::PadReport {
                connected: true,
                held: button.clone(),
                captured: pad::Button::by_name(&button).into_iter().collect(),
            };
        }
        state.right_stick = [0.0, options.pda_zoom];
        info.game = Some(state);
        let seconds = options
            .hud_seconds
            .unwrap_or(if options.hit_from.is_empty() {
                2.0
            } else {
                0.5
            });
        hud.settle(
            &info,
            (w, h),
            seconds,
            (&options.pda_keys, &options.pda_clicks),
            // Clicks are typed in turn, as in the pause menu.
            options.pause || !options.pda_clicks.is_empty(),
            Duration::from_secs(120),
        );
        let mut state = gamehud::HudState::of(&mut game);
        state.pause = options.pause;
        state.pause_settings.profile = game.scene.hero.full_name().into();
        state.pause_settings.video = video;
        state.pause_settings.modes = modes;
        info.game = Some(state);
        // What the game's pause menu asked of play, for the log.
        if let Some(g) = hud.game.as_mut() {
            let news = g.take_pause_news();
            if let Some(v) = news.video.filter(|&v| v != video) {
                // Offscreen there is no window to put into it.
                eprintln!(
                    "pause: video kept: {}, {} (a window would now be {})",
                    v.resolution_text(),
                    v.refresh_text(),
                    match v.fullscreen {
                        Some(_) => "fullscreen at that mode",
                        None => "resized to it",
                    }
                );
            }
            // What play would do with it: the settings kept go into the
            // settings file and the picture; Quit goes back to the front
            // end.
            if let Some(s) = &news.settings {
                settings.keep_menu_settings(s);
                game.picture.brightness = s.brightness;
                game.set_view_distance(s.view_distance);
                aspect = view_aspect(&settings.window, w, h);
                eprintln!(
                    "pause: settings kept: brightness {}, view distance {}, wide {}, subtitles {}",
                    s.brightness, s.view_distance, s.wide, s.subtitles
                );
            }
            if news.quit {
                eprintln!("pause: Quit: play would go back to the front end");
            }
            if news != pause::News::default() {
                eprintln!("pause news: {news:?}");
            }
        }
    }
    // The loading screen as at the start (`--loading-screen`): up from
    // the first frame, run at 30 fps. `M2_LOADING_HINT=n` shows hint `n`.
    let mut time = 1.0;
    if let Some(seconds) = options.loading_seconds {
        info.loading = true;
        if let (Some(screen), Some(n)) = (
            hud.loading.as_mut(),
            std::env::var("M2_LOADING_HINT")
                .ok()
                .and_then(|v| v.parse().ok()),
        ) {
            screen.cycle.show_next(n);
        }
        let frames = (seconds * 30.0).round() as u32;
        for i in 0..frames {
            let t = f64::from(i) / 30.0;
            let _ = hud.build(ui::headless_input(w, h, t), &info, &mut settings);
        }
        time = f64::from(frames) / 30.0;
    }
    // The wipes (`--loading-wipe`): a frame without the screen first, so
    // it comes up over the world, not over black. `M2_WIPE_EVERY` also
    // writes each frame on the way (`<picture>.fNNN.ppm`).
    if let Some((up, out_seconds)) = options.loading_wipe {
        let every = std::env::var_os("M2_WIPE_EVERY").is_some();
        info.loading = false;
        // It pictures the wipe, not the wait: the scene counts as ready.
        info.scene = loading::Scene::default();
        let _ = hud.build(ui::headless_input(w, h, 0.0), &info, &mut settings);
        info.loading = true;
        let frames_up = (up * 30.0).round() as u32;
        let frames = frames_up + out_seconds.map_or(0, |s| (s * 30.0).round() as u32);
        for i in 1..=frames {
            if i == frames_up + 1 {
                info.loading = false;
            }
            let _ = hud.build(
                ui::headless_input(w, h, f64::from(i) / 30.0),
                &info,
                &mut settings,
            );
            if every {
                render(&mut backend, &mut game, fov, aspect, Some(&mut hud))?;
                write_ppm(&backend, &out.with_extension(format!("f{i:03}.ppm")))?;
            }
        }
        time = f64::from(frames + 1) / 30.0;
    }
    if let Some(tab) = options.cheat_menu {
        let screen = cheats::CheatScreen::read(&game, link.as_ref());
        eprintln!("cheat menu: {}, the {} page", screen.counts(), tab.name());
        hud.cheats = Some(cheats::CheatScreen {
            tab,
            plain: true,
            ..screen
        });
        hud.menu = true;
        // The menu alone: no loading screen over it.
        hud.loading = None;
        info.loading = false;
        // A new egui window sizes itself on its first frame and fades in
        // over the next few.
        for _ in 0..10 {
            let _ = hud.build(ui::headless_input(w, h, time), &info, &mut settings);
            time += 0.1;
        }
    }
    let _ = hud.build(ui::headless_input(w, h, time), &info, &mut settings);
    render(&mut backend, &mut game, fov, aspect, Some(&mut hud))?;
    write_ppm(&backend, out)?;
    eprintln!("wrote {}", out.display());
    // The same frame without the HUD's fades, to compare (`M2_PAINT_AB`).
    if std::env::var_os("M2_PAINT_AB").is_some()
        && let Some(g) = hud.game.as_mut()
    {
        g.skip_covers = true;
        let _ = hud.build(ui::headless_input(w, h, 1.0), &info, &mut settings);
        render(&mut backend, &mut game, fov, aspect, Some(&mut hud))?;
        let plain = out.with_extension("nocover.ppm");
        write_ppm(&backend, &plain)?;
        eprintln!("wrote {}", plain.display());
    }
    Ok(())
}

/// Puts the camera `reach` metres off the pickup lying nearest her, a
/// little above it and looking at it, and says which it is and whether
/// its model has loaded.
/// Seconds of flight between `bench:` lines.
const BENCH_EVERY: f32 = 10.0;

/// Flies `route` for `seconds` (one tick a frame, no more than two frames
/// on the GPU at once), logging a `bench:` line every [`BENCH_EVERY`]
/// seconds of flight and a `bench summary:` at the end: the frame rate
/// and its 1% low, the frame time's median and 99th percentile, the CPU's
/// milliseconds a frame in the tick, streaming, building the draws,
/// submitting and waiting for the GPU, the GPU's in each stage, and draws
/// a frame.
/// A bench frame this slow (ms) logs a `bench hitch:` line.
const BENCH_HITCH_MS: f32 = 50.0;

fn run_bench(
    backend: &mut WgpuBackend,
    game: &mut Game,
    route: &bench::Route,
    seconds: f32,
    fov: f32,
    aspect: f32,
) -> anyhow::Result<()> {
    // `scene`: the scene putting up its draws; `queue`: sorting them and
    // handing each to the backend (together, the old `draws`).
    const PARTS: [&str; 6] = ["tick", "stream", "scene", "queue", "submit", "wait"];
    let tick = TICK.as_secs_f32();
    let frames = (seconds / tick).ceil().max(1.0) as u32;
    eprintln!(
        "bench: flying {:.0} m round the loop for {seconds:.0} s ({frames} frames)",
        route.length()
    );
    let _ = backend.take_gpu_times();
    let (mut all, mut span) = (
        frametimes::FrameTimes::default(),
        frametimes::FrameTimes::default(),
    );
    let (mut cpu_all, mut cpu_span) = ([0.0f64; PARTS.len()], [0.0f64; PARTS.len()]);
    let (mut gpu_all, mut draws_all, mut draws_span) =
        (m2_render::gpu::timer::GpuTimes::default(), 0u64, 0u64);
    let mut next_line = BENCH_EVERY;
    for k in 1..=frames {
        let t = k as f32 * tick;
        let start = Instant::now();
        let mut lap = start;
        let part = |i: usize, lap: &mut Instant, cpu: &mut [f64; PARTS.len()]| {
            cpu[i] += lap.elapsed().as_secs_f64() * 1000.0;
            *lap = Instant::now();
        };
        let mut cpu = [0.0f64; PARTS.len()];
        game.camera = route.pose(t);
        game.step(Intent::default(), tick);
        part(0, &mut lap, &mut cpu);
        let mut view = game.view(fov, aspect);
        view.lighting.fog_density = 0.00025;
        let focus = game.focus();
        game.scene.update(backend, focus)?;
        part(1, &mut lap, &mut cpu);
        let mut queue = DrawQueue::new();
        backend.begin_frame(&view)?;
        game.scene.draw(backend, &mut queue, &view, &game.combat)?;
        part(2, &mut lap, &mut cpu);
        let drawn = queue.flush(&view, backend)?.draws as u64;
        note_pipelines(backend);
        part(3, &mut lap, &mut cpu);
        backend.end_frame()?;
        part(4, &mut lap, &mut cpu);
        backend.wait_for_frame_before_last()?;
        part(5, &mut lap, &mut cpu);
        let ms = start.elapsed().as_secs_f32() * 1000.0;
        all.push(ms);
        span.push(ms);
        // A slow frame says where its time went, which the 1% low can't.
        let spent = spans::take_frame();
        if ms >= BENCH_HITCH_MS {
            eprintln!(
                "bench hitch: {t:.1} s, {ms:.0} ms; cpu ms {}; spans ms {}",
                PARTS
                    .iter()
                    .zip(cpu)
                    .filter(|(_, v)| *v >= 1.0)
                    .map(|(name, v)| format!("{name} {v:.0}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                spans::describe(&spent, 1.0, 8)
            );
        }
        for i in 0..PARTS.len() {
            cpu_all[i] += cpu[i];
            cpu_span[i] += cpu[i];
        }
        draws_all += drawn;
        draws_span += drawn;
        if t >= next_line || k == frames {
            next_line += BENCH_EVERY;
            let gpu = backend.take_gpu_times().unwrap_or_default();
            gpu_all.frames += gpu.frames;
            gpu_all.cpu_frames += gpu.cpu_frames;
            gpu_all.keep_slowest(gpu.slowest);
            for (a, b) in gpu_all.stages.iter_mut().zip(gpu.stages) {
                *a += b;
            }
            for (a, b) in gpu_all.cpu.iter_mut().zip(gpu.cpu) {
                *a += b;
            }
            let n = span.summary().frames.max(1) as f64;
            let s = span.summary();
            let p = game.camera.position;
            eprintln!(
                "bench: {t:.0} s at ({:.0}, {:.0}, {:.0}): {:.1} fps, 1% low {:.1}, p50 {:.1} p99 {:.1} ms;                  cpu ms a frame {}; gpu {}; {} draws a frame",
                p.x,
                p.y,
                p.z,
                s.fps,
                s.low1,
                s.p50,
                s.p99,
                PARTS
                    .iter()
                    .zip(cpu_span)
                    .map(|(name, v)| format!("{name} {:.2}", v / n))
                    .collect::<Vec<_>>()
                    .join(", "),
                gpu_line(&gpu),
                draws_span / n as u64,
            );
            span = frametimes::FrameTimes::default();
            cpu_span = [0.0; PARTS.len()];
            draws_span = 0;
        }
    }
    let s = all.summary();
    let n = s.frames.max(1) as f64;
    eprintln!(
        "bench summary: {} frames, {:.1} fps, 1% low {:.1} fps, 0.1% low {:.1} fps, p50 {:.1} p99 {:.1} slowest {:.1} ms;          cpu ms a frame {}; gpu {}; {} draws a frame",
        s.frames,
        s.fps,
        s.low1,
        s.low01,
        s.p50,
        s.p99,
        s.slowest,
        PARTS
            .iter()
            .zip(cpu_all)
            .map(|(name, v)| format!("{name} {:.2}", v / n))
            .collect::<Vec<_>>()
            .join(", "),
        gpu_line(&gpu_all),
        draws_all / n as u64,
    );
    Ok(())
}

fn look_at_pickup(game: &mut Game, reach: f32) {
    let Some(her) = game.scene.player.as_ref().map(|p| p.character.position) else {
        return;
    };
    let flights = &game.scene.flights;
    let Some(p) = flights
        .pickups()
        .iter()
        .min_by(|a, b| a.at.distance(her).total_cmp(&b.at.distance(her)))
    else {
        eprintln!("look-pickup: nothing lies to be taken");
        return;
    };
    eprintln!(
        "look-pickup: {:#x} at {:.1}, {:.1} m from her, model {:?} {}",
        p.what.template,
        p.at,
        p.at.distance(her),
        p.what.model,
        if p.what.model.is_some_and(|m| flights.has_model(m)) {
            "loaded"
        } else {
            "not loaded"
        }
    );
    // Its marker, if it shows one near her.
    match flights
        .marker_points(her, pickup_marker::NEAR_HER)
        .into_iter()
        .find(|(_, q)| q.key() == p.key())
    {
        Some((top, q)) => eprintln!(
            "look-pickup: marker icon {:08x} over {top:.2}{}",
            q.what.icon.unwrap_or(0),
            if q.what.icon_flat { ", flat" } else { "" }
        ),
        None => eprintln!(
            "look-pickup: no marker (icon {:?}, {:.0} m from her)",
            p.what.icon,
            p.at.distance(her)
        ),
    }
    let at = p.at + m2_math::glam::Vec3::Y * 0.2;
    // Who lies or stands by it (the soldier who left it).
    if let Some(n) = game
        .scene
        .people
        .npcs
        .iter()
        .filter(|n| n.character.position.distance(p.at) < 3.0)
        .min_by(|a, b| {
            a.character
                .position
                .distance(p.at)
                .total_cmp(&b.character.position.distance(p.at))
        })
    {
        eprintln!(
            "look-pickup: a person {:.1} m away, {}, {}",
            n.character.position.distance(p.at),
            if n.alive { "alive" } else { "dead" },
            if n.ragdoll.is_some() {
                "limp"
            } else {
                "not limp"
            }
        );
    }
    // From above, so that a body by it doesn't hide it.
    let back = (her - at).with_y(0.0).normalize_or(m2_math::glam::Vec3::Z);
    game.on_foot = false;
    game.camera =
        FlyCamera::looking_at(at + back * reach * 0.5 + m2_math::glam::Vec3::Y * reach, at);
}

/// What stands where a bomb fell (`at`, x and z), as its pictures are
/// taken: the state layers' models near it and how each stands (a gate
/// the bomb broke: its pieces, how far the rest has sunk, what is drawn
/// of it), and the island's own placed models whose boxes cover the spot
/// (round 99's broken gates still showed an arch and doors at 8 s, when
/// the gate's own wreck is drawn no more).
fn describe_bombed(game: &Game, at: m2_math::glam::Vec2, fov: f32, aspect: f32) {
    let Some(world) = &game.scene.world else {
        return;
    };
    let props = &game.scene.props;
    let mut near: Vec<(f32, u32)> = props
        .shown()
        .map(|(e, p)| {
            (
                p.position
                    .with_y(0.0)
                    .distance(m2_math::glam::Vec3::new(at.x, 0.0, at.y)),
                e,
            )
        })
        .filter(|&(d, _)| d < BOMBED_REACH)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (d, e) in near.iter().take(4) {
        if let Some(s) = props.describe(&world.physics, *e) {
            eprintln!("  prop {d:.1} m from the bomb: {s}");
        }
    }
    let spot = near
        .first()
        .and_then(|&(_, e)| props.centre(e))
        .unwrap_or(m2_math::glam::Vec3::new(at.x, game.focus().y, at.y));
    let eye = game.view(fov, aspect).eye();
    let over: Vec<String> = world
        .covering(spot, eye, 2.0)
        .into_iter()
        .map(|(model, place, size)| {
            format!(
                "{model:08x} at {place:.1}, {:.1}x{:.1}x{:.1} m",
                size.x, size.y, size.z
            )
        })
        .collect();
    eprintln!(
        "  the island's models drawn over {spot:.1}: {}",
        if over.is_empty() {
            "none".to_owned()
        } else {
            over.join("; ")
        }
    );
}

/// How far from where a bomb fell [`describe_bombed`] looks for the state
/// layers' models (metres): a gate's middle, as far as from one end of it.
const BOMBED_REACH: f32 = 40.0;

/// The mission's gates' model (`_jungle_wallgate`'s), which the gate test
/// brings down wherever a state layer places it.
const GATE_MODEL: u32 = 0x1923_143c;

/// How fast the gate test throws a gate's pieces each time it brings it
/// down, and whether everything else in its box is taken down first: as
/// in play first (and pictured), then slower and faster, to see how the
/// look depends on it, then as in play alone (and pictured).
const GATE_TRIES: [(f32, bool); 4] = [(1.0, false), (0.6, false), (1.6, false), (1.0, true)];

/// How much of another model's box has to be inside a gate's for the
/// gate test's last try to take it down.
const GATE_ALONE_SHARE: f32 = 0.5;

/// How many of the other models in a gate's box the gate test lists.
const GATE_LISTED: usize = 12;

/// How far (metres) a gate's piece may have gone and still be listed as
/// held, with what it touches: round 101's gatehouse pieces went 1 to 2 m.
const GATE_HELD: f32 = 2.5;

/// With `--gates`: brings down each of the mission's gates (the state
/// layers' [`GATE_MODEL`]s) as the satellite bomb does, its blast on the
/// middle of the gate's top, once for each of [`GATE_TRIES`], logging how
/// its pieces set off (`gate N, try T: sets off: ...`) and where they are
/// 2 s and 8 s on. First it lists what else stands in the gate's box (the
/// state layers' models, with the layer that put each up, and every
/// static collider) and pictures the place without the gate
/// (`<out>-gateN-without.ppm`): round 101's gates still showed whole walls
/// either side 8 s after the bomb, where the gate has no pieces, and its
/// gatehouse's pieces were held where they started. The first time,
/// pictures from 50 m south of it (as the mission comes at it) of the rest
/// of it alone and its pieces alone as it breaks (`-gateN-rest`,
/// `-gateN-pieces`), and of all of it 2 s and 8 s on (`-gateN-2s`,
/// `-gateN-8s`), with the pieces still near where they started and what
/// they touch at 2 s; the last time, with the other models mostly in its
/// box taken down and the island's statics in it (its ground aside) gone,
/// the same at 2 s and 8 s (`-gateN-alone-2s`, `-gateN-alone-8s`).
fn gates_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    out: &std::path::Path,
) -> anyhow::Result<()> {
    use m2_math::glam::Vec3;
    let tick = TICK.as_secs_f32();
    let stem = out
        .file_stem()
        .map_or("shot".into(), |s| s.to_string_lossy());
    let picture = |name: String| out.with_file_name(format!("{stem}-{name}.ppm"));
    let Some(world) = &game.scene.world else {
        return Ok(());
    };
    let mut gates: Vec<(u32, Vec3)> = world
        .index
        .state_objects
        .iter()
        .filter(|(_, o)| o.model == GATE_MODEL)
        .map(|(&e, o)| (e, o.position))
        .collect();
    gates.sort_by_key(|g| g.0);
    eprintln!(
        "gates: {} placed: {}",
        gates.len(),
        gates
            .iter()
            .map(|(e, at)| format!("{e:#x} at {at:.1}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    game.on_foot = false;
    // Steps the game `seconds` on, drawing every tenth tick so the island
    // streams around the camera.
    let run = |backend: &mut WgpuBackend, game: &mut Game, seconds: f32| {
        for i in 0..(seconds / tick).round() as u32 {
            game.step(Intent::default(), tick);
            if i % 10 == 0 {
                render(backend, game, fov, aspect, None)?;
            }
        }
        anyhow::Ok(())
    };
    for (k, &(gate, position)) in gates.iter().enumerate() {
        let n = k + 1;
        // From the south, 50 m off and above the ground there, as the
        // mission comes at it.
        let look = |game: &mut Game, at: Vec3| {
            let mut eye = at + Vec3::new(0.0, 6.0, -50.0);
            if let Some(ground) = game
                .scene
                .world
                .as_ref()
                .and_then(|w| w.physics.island_below(eye.with_y(eye.y + 200.0), 400.0))
            {
                eye.y = eye.y.max(ground + 2.0);
            }
            game.camera = FlyCamera::looking_at(eye, at);
            eye
        };
        look(game, position + Vec3::Y * 8.0);
        game.scene.show_props([gate]);
        let started = Instant::now();
        // The gate, the start-up layers' models round it and the island
        // there all in.
        while game.scene.props.get(gate).is_none_or(|(_, loaded)| !loaded)
            || game.startup.as_ref().is_some_and(startup::Startup::loading)
            || game.scene.props.counts().loading + game.scene.props.counts().waiting_near > 0
            || game
                .scene
                .world
                .as_ref()
                .is_some_and(|w| w.stats().pending > 0)
        {
            if started.elapsed() > Duration::from_secs(120) {
                break;
            }
            run(backend, game, 0.5)?;
        }
        let (Some(centre), Some(top)) = (game.scene.props.centre(gate), game.scene.props.top(gate))
        else {
            eprintln!("gate {n} ({gate:#x}): its model never loaded");
            continue;
        };
        let eye = look(game, centre);
        let facing = game
            .scene
            .props
            .get(gate)
            .map_or(Vec3::Z, |(p, _)| p.rotation * Vec3::Z);
        eprintln!(
            "gate {n} ({gate:#x}) at {position:.1}, seen from {eye:.1}, its z axis {facing:.2}"
        );
        if let Some(world) = &game.scene.world {
            let props = &game.scene.props;
            let others = props.others_in_box(&world.physics, gate);
            eprintln!(
                "gate {n}: {} other models in its box, biggest first: {}",
                others.len(),
                others
                    .iter()
                    .take(GATE_LISTED)
                    .map(|(_, _, line)| line.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            );
            if let Some((place, bounds)) = props.placed_bounds(gate) {
                let statics: Vec<String> = world
                    .physics
                    .statics_in_box(place, bounds)
                    .into_iter()
                    .filter(|&k| k != m2_engine::StaticKey::Entity(gate))
                    .map(|k| gate_static_name(world, props, k))
                    .collect();
                eprintln!(
                    "gate {n}: {} statics in its box: {}",
                    statics.len(),
                    statics.join("; ")
                );
            }
        }
        game.scene.props.skip = Some(gate);
        render(backend, game, fov, aspect, None)?;
        write_ppm(backend, &picture(format!("gate{n}-without")))?;
        game.scene.props.skip = None;
        // The bomb goes off on its top.
        let blast = top - Vec3::Y * 0.2;
        // Pushing the pieces as the bomb's blasts do.
        let push = game
            .scene
            .world
            .as_ref()
            .and_then(|w| {
                crate::game::bomb_blasts(&w.index.template_db, blast)
                    .first()
                    .map(|b| b.push)
            })
            .unwrap_or(m2_engine::durability::BlastPush::none(blast));
        for (t, &(scale, alone)) in GATE_TRIES.iter().enumerate() {
            if alone && let Some(world) = &mut game.scene.world {
                // Everything else mostly in its box taken down, and the
                // island's statics in it but its ground.
                let props = &mut game.scene.props;
                let others: Vec<u32> = props
                    .others_in_box(&world.physics, gate)
                    .into_iter()
                    .filter(|o| o.1 >= GATE_ALONE_SHARE)
                    .map(|o| o.0)
                    .collect();
                let statics: Vec<m2_engine::StaticKey> = props
                    .placed_bounds(gate)
                    .map(|(place, bounds)| world.physics.statics_in_box(place, bounds))
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|k| {
                        matches!(
                            k,
                            m2_engine::StaticKey::Object(_) | m2_engine::StaticKey::Member(..)
                        )
                    })
                    .collect();
                props.hide(&mut world.physics, others.iter().copied());
                for &k in &statics {
                    world.physics.remove_static(k);
                }
                eprintln!(
                    "gate {n}, alone: took down {} other models and {} island statics",
                    others.len(),
                    statics.len()
                );
            }
            // Whole again.
            if let Some(world) = &mut game.scene.world {
                game.scene.props.hide(&mut world.physics, [gate]);
            }
            game.scene.show_props([gate]);
            run(backend, game, 0.1)?;
            let Some(world) = &mut game.scene.world else {
                break;
            };
            if !game
                .scene
                .props
                .wreck_scaled(&mut world.physics, gate, Some(push), scale)
            {
                eprintln!("gate {n}: it would not break");
                break;
            }
            let try_n = t + 1;
            eprintln!(
                "gate {n}, try {try_n} ({scale} times as fast{}), blast at {blast:.1}: sets off: \
                 {}",
                if alone { ", alone" } else { "" },
                game.scene
                    .props
                    .pieces_report(&world.physics, gate)
                    .unwrap_or_else(|| "no pieces".to_owned())
            );
            let first = t == 0;
            let tag = if alone { "-alone" } else { "" };
            if first {
                // What its `CollapseState` starts, as in play.
                let shows = game
                    .scene
                    .props
                    .state_effects(gate, m2_engine::StateFx::COLLAPSE);
                game.combat.state_shows(Some(gate), shows);
                for (parts, name) in [
                    (props::Parts::Rest, "rest"),
                    (props::Parts::Pieces, "pieces"),
                ] {
                    game.scene.props.parts = parts;
                    render(backend, game, fov, aspect, None)?;
                    write_ppm(backend, &picture(format!("gate{n}-{name}")))?;
                }
                game.scene.props.parts = props::Parts::All;
            }
            let mut gone = 0.0;
            for (on, name) in [(2.0, "2s"), (8.0, "8s")] {
                run(backend, game, on - gone)?;
                gone = on;
                let Some(world) = &game.scene.world else {
                    break;
                };
                let props = &game.scene.props;
                eprintln!(
                    "gate {n}, try {try_n}: {on} s on: {}; {}",
                    props.pieces_moved(&world.physics, gate).unwrap_or_default(),
                    props.describe(&world.physics, gate).unwrap_or_default()
                );
                if (first || alone) && on < 8.0 {
                    let held: Vec<String> = props
                        .pieces_held(&world.physics, gate, GATE_HELD)
                        .into_iter()
                        .map(|(node, keys)| {
                            let by: Vec<String> = keys
                                .into_iter()
                                .map(|k| gate_static_name(world, props, k))
                                .collect();
                            format!(
                                "n{node} by {}",
                                if by.is_empty() {
                                    "nothing static".to_owned()
                                } else {
                                    by.join(", ")
                                }
                            )
                        })
                        .collect();
                    eprintln!(
                        "gate {n}, try {try_n}: {on} s on, {} pieces within {GATE_HELD} m of \
                         where they started: {}",
                        held.len(),
                        held.join("; ")
                    );
                }
                if first || alone {
                    render(backend, game, fov, aspect, None)?;
                    write_ppm(backend, &picture(format!("gate{n}{tag}-{name}")))?;
                }
            }
        }
    }
    Ok(())
}

/// A HUD post's numbers ([`gamehud::Post`]) as the mission takes them.
fn numbers(data: &[(String, f64)]) -> Vec<(&str, f64)> {
    data.iter().map(|(k, v)| (k.as_str(), *v)).collect()
}

/// Draws a frame with the HUD (and the mission's objectives) and writes
/// it to `out` as a binary PPM.
fn hud_picture(
    backend: &mut WgpuBackend,
    game: &mut Game,
    link: &mission::MissionLink,
    fov: f32,
    aspect: f32,
    out: &std::path::Path,
) -> anyhow::Result<()> {
    let (w, h) = backend.size();
    let mut hud = ui::Hud::new();
    let mut settings = config::Config::default();
    let info = hud_info(game, Some(link), fov, aspect);
    let _ = hud.build(ui::headless_input(w, h, 1.0), &info, &mut settings);
    render(backend, game, fov, aspect, Some(&mut hud))?;
    write_ppm(backend, out)
}

/// Writes the frame just rendered offscreen as a binary PPM.
fn write_ppm(backend: &WgpuBackend, out: &std::path::Path) -> anyhow::Result<()> {
    let (w, h) = backend.size();
    let rgba = backend.read_pixels()?;
    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
    ppm.extend(rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    std::fs::write(out, ppm).with_context(|| format!("writing {}", out.display()))
}

/// A picture of a delivery, from 30 m off its drop point `to` on her
/// side and 6 m up (clear of the ground there), looking at `at`; written
/// to `out`, the camera going back to her after. The world stays streamed
/// in round her: round a delivery 3.4 km off, the ground went from under
/// her and the soldiers by her, and they fell through (GurCon005 on the
/// 12-16 nightly). One so far off shows little but itself.
#[allow(clippy::too_many_arguments)]
fn delivery_picture(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    to: m2_math::glam::Vec3,
    at: m2_math::glam::Vec3,
    eye: Option<m2_math::glam::Vec3>,
    out: &std::path::Path,
) -> anyhow::Result<m2_math::glam::Vec3> {
    use m2_math::glam::Vec3;
    let eye = eye.unwrap_or_else(|| {
        let away = (game.focus() - to)
            .with_y(0.0)
            .try_normalize()
            .unwrap_or(Vec3::X);
        let mut eye = to + away * 30.0 + Vec3::Y * 6.0;
        if let Some(world) = &game.scene.world {
            let top = eye + Vec3::Y * 300.0;
            if let Some((t, _)) = world.physics.cast_ray(top, Vec3::NEG_Y, 600.0) {
                eye.y = eye.y.max(top.y - t + 2.0);
            }
        }
        eye
    });
    let (on_foot, camera) = (game.on_foot, game.camera);
    let hers = game.focus();
    game.on_foot = false;
    game.camera = FlyCamera::looking_at(eye, at);
    render_around(backend, game, hers, (fov, aspect), None, true)?;
    let written = write_ppm(backend, out);
    game.on_foot = on_foot;
    game.camera = camera;
    written?;
    eprintln!(
        "delivery picture: wrote {} from {eye:.1} looking at {at:.1}",
        out.display()
    );
    Ok(eye)
}

/// How she holds her weapon, for close-ups: where its barrel and its top
/// point (ahead, to her right, up; and degrees below level), and where the
/// grip and muzzle are from her right hand's attach point, in metres
/// (ahead, right, up).
fn describe_hold(game: &Game) -> Option<String> {
    use m2_math::glam::Vec3;
    let p = game.scene.player.as_ref()?;
    let (_, rig) = p.model.as_ref()?;
    let arsenal = &game.scene.arsenal;
    let w = match game.combat.weapon {
        combat::Weapon::Rifle => arsenal.rifle.as_ref()?,
        combat::Weapon::Rpg => arsenal.rpg.as_ref()?,
        combat::Weapon::GrenadeLauncher => arsenal.launcher.as_ref()?,
    };
    let (nodes, _) = rig.posed();
    let body = p.model_matrix();
    let held = arsenal.in_hand(
        w,
        body,
        &nodes,
        (arsenal.hand, arsenal.attach),
        rig.two_handed,
    )?;
    let ahead = Vec3::new(p.facing.sin(), 0.0, p.facing.cos());
    let right = Vec3::new(-ahead.z, 0.0, ahead.x);
    let local = |v: Vec3| Vec3::new(v.dot(ahead), v.dot(right), v.y);
    let barrel = held.transform_vector3(w.muzzle).normalize_or_zero();
    let top = held.transform_vector3(Vec3::Y).normalize_or_zero();
    let palm = (body * nodes[arsenal.attach?]).w_axis.truncate();
    let grip = held.w_axis.truncate();
    let muzzle = held.transform_point3(w.muzzle);
    Some(format!(
        "{:?} held {}, barrel {:.2} ({:.0} deg below level), top {:.2}, grip {:.2} and muzzle {:.2} from the palm",
        game.combat.weapon,
        if rig.two_handed {
            "two-handed"
        } else {
            "in the right hand"
        },
        local(barrel),
        (-barrel.y).asin().to_degrees(),
        local(top),
        local(grip - palm),
        local(muzzle - palm),
    ))
}

/// How the weapons on her back hang: for each, which side, which way its
/// barrel and its top point (ahead, right, up of her), and where its grip
/// and muzzle are from the middle of her back at the attach points'
/// height.
fn describe_slung(game: &Game) -> Vec<String> {
    use m2_math::glam::Vec3;
    let Some(p) = game.scene.player.as_ref() else {
        return Vec::new();
    };
    let Some((_, rig)) = p.model.as_ref() else {
        return Vec::new();
    };
    let arsenal = &game.scene.arsenal;
    let (nodes, _) = rig.posed();
    let body = p.model_matrix();
    let ahead = Vec3::new(p.facing.sin(), 0.0, p.facing.cos());
    let right = Vec3::new(-ahead.z, 0.0, ahead.x);
    let local = |v: Vec3| Vec3::new(v.dot(ahead), v.dot(right), v.y);
    let holding = !game.combat.designator && p.throwing.is_none() && !p.down;
    let mut lines = Vec::new();
    for (slot, slung) in game.combat.slung(holding).into_iter().enumerate() {
        let Some(weapon) = slung else { continue };
        let model = match weapon {
            combat::Weapon::Rifle => arsenal.of_gun(&game.combat.rifle),
            combat::Weapon::Rpg | combat::Weapon::GrenadeLauncher => {
                arsenal.of_gun(&game.combat.launcher)
            }
        };
        let side = ["right", "left"][slot];
        let Some((w, at)) = model.and_then(|w| Some((w, arsenal.on_back(w, body, &nodes, slot)?)))
        else {
            lines.push(format!(
                "{weapon:?} on her {side}: no model or attach point"
            ));
            continue;
        };
        let middle = body.transform_point3(Vec3::new(0.0, 1.4, 0.0));
        // Along its length (its box's longest side), toward its muzzle's end.
        let (lo, hi) = w.model.bounds;
        let size = hi - lo;
        let long = (0..3).fold(0, |a, b| if size[b] > size[a] { b } else { a });
        let mut length = Vec3::ZERO;
        length[long] = if w.muzzle[long] < (lo[long] + hi[long]) * 0.5 {
            -1.0
        } else {
            1.0
        };
        let barrel = at.transform_vector3(length).normalize_or_zero();
        let top = at.transform_vector3(Vec3::Y).normalize_or_zero();
        // Its box's corners, from her middle (ahead, right, up).
        let corners: Vec<Vec3> = (0..8)
            .map(|k| {
                let pick = |bit: usize, a: f32, b: f32| if k & bit == 0 { a } else { b };
                let c = Vec3::new(
                    pick(1, lo.x, hi.x),
                    pick(2, lo.y, hi.y),
                    pick(4, lo.z, hi.z),
                );
                local(at.transform_point3(c) - middle)
            })
            .collect();
        let span = |i: usize| {
            corners
                .iter()
                .map(|c| c[i])
                .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)))
        };
        let (ahead_span, right_span, up_span) = (span(0), span(1), span(2));
        let muzzle_end = if barrel.y < 0.0 { "down" } else { "up" };
        lines.push(format!(
            "{weapon:?} on her {side}: length {:.2} ({:.0} deg above level, muzzle end {muzzle_end}), \
             from {:.2} to {:.2} m above her feet, {:.2} to {:.2} m to her right, {:.2} to {:.2} m \
             ahead of her middle; top {:.2}, grip {:.2} and muzzle {:.2} from her back's middle",
            local(barrel),
            barrel.y.asin().to_degrees(),
            up_span.0 + 1.4,
            up_span.1 + 1.4,
            right_span.0,
            right_span.1,
            ahead_span.0,
            ahead_span.1,
            local(top),
            local(at.w_axis.truncate() - middle),
            local(at.transform_point3(w.muzzle) - middle),
        ));
    }
    lines
}

/// Puts the camera `reach` metres from the mission marker nearest the
/// player, on her side of it and a little above, looking at it, and lets
/// the island stream in around it.
fn look_at_marker(
    backend: &mut WgpuBackend,
    game: &mut Game,
    link: &mission::MissionLink,
    reach: f32,
    fov: f32,
    aspect: f32,
) -> anyhow::Result<()> {
    use m2_math::glam::Vec3;
    let here = game.focus();
    let view = link.view();
    // The icon markers and those drawn as models (a race's gates).
    let models = view
        .models
        .iter()
        .map(|m| (m.at, format!("model {:08x}", m.model)));
    let Some((at, label)) = view
        .markers
        .iter()
        .map(|m| (m.at, m.label()))
        .chain(models)
        .min_by(|a, b| a.0.distance(here).total_cmp(&b.0.distance(here)))
    else {
        eprintln!("mission look: no markers");
        return Ok(());
    };
    let side = (here - at).with_y(0.0).normalize_or(Vec3::X);
    let eye = at + side * reach + Vec3::Y * (reach * 0.4);
    eprintln!("mission look: {label} at {at:.1} from {eye:.1}");
    game.on_foot = false;
    game.camera = FlyCamera::looking_at(eye, at);
    let tick = TICK.as_secs_f32();
    let started = Instant::now();
    for i in 0.. {
        game.step(Intent::default(), tick);
        if i % 10 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
        let pending = game.scene.world.as_ref().map_or(0, |w| w.stats().pending);
        if (i > 120 && pending == 0) || started.elapsed() > Duration::from_secs(60) {
            break;
        }
    }
    Ok(())
}

/// With `--marker-test`: a tripwire 20 m wide in red, a ring and a
/// finish in yellow and a pin in white, 25 m ahead of the camera, the
/// camera looking at them from 1.5 m up, once their models have loaded.
fn marker_test(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
) -> anyhow::Result<()> {
    use crate::marker_models::{MarkerModel, PIN_MODEL, TRIPWIRE_MODEL};
    use m2_math::glam::Vec3;
    let ground = game.focus();
    let ahead = game.camera.forward().with_y(0.0).normalize_or(Vec3::Z);
    let at = ground + ahead * 25.0;
    let yaw = ahead.x.atan2(ahead.z);
    let side = Vec3::new(ahead.z, 0.0, -ahead.x);
    let model = |model, at, yaw, scale, width, colour| MarkerModel {
        model,
        at,
        yaw,
        scale,
        width,
        colour,
    };
    game.scene.marker_models = vec![
        model(TRIPWIRE_MODEL, at, Some(yaw), 1.0, Some(20.0), [255, 0, 0]),
        model(
            m2_assets::name_hash("global_airring"),
            at + side * 14.0 + Vec3::Y * 4.0,
            // Its one face is its +z side: turned to the camera.
            Some(yaw + std::f32::consts::PI),
            6.0,
            None,
            [255, 255, 0],
        ),
        model(
            m2_assets::name_hash("global_tripwirefinish"),
            at - side * 14.0,
            Some(yaw),
            1.0,
            None,
            [255, 255, 0],
        ),
        model(
            PIN_MODEL,
            at + ahead * 4.0 + Vec3::Y * 2.0,
            None,
            0.25,
            None,
            [255; 3],
        ),
    ];
    game.on_foot = false;
    game.camera = FlyCamera::looking_at(ground + Vec3::Y * 2.0 + ahead * 6.0, at + Vec3::Y * 2.0);
    // `M2_MARKER_TEST_ONLY=<n>` keeps the nth alone, in the middle.
    if let Some(n) = std::env::var("M2_MARKER_TEST_ONLY")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        let mut m = game.scene.marker_models.swap_remove(n);
        m.at = at + Vec3::Y * 2.0;
        game.scene.marker_models = vec![m];
    }
    for m in &game.scene.marker_models {
        eprintln!("marker test: {:08x} at {:.1}", m.model, m.at);
    }
    let tick = TICK.as_secs_f32();
    let started = Instant::now();
    for i in 0.. {
        game.step(Intent::default(), tick);
        if i % 10 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
        if (i > 240) || started.elapsed() > Duration::from_secs(60) {
            break;
        }
    }
    Ok(())
}

/// [`static_name`], with the layer that put up a state layer's model
/// (the gate test's lists).
fn gate_static_name(
    world: &m2_engine::World,
    props: &props::Props,
    key: m2_engine::StaticKey,
) -> String {
    let name = static_name(world, Some(key));
    match key {
        m2_engine::StaticKey::Entity(e) => {
            format!("{name} of {}", props.layer(e).unwrap_or("no layer noted"))
        }
        _ => name,
    }
}

/// What a static collider is: a placed object and its model, a building
/// of a batch, a terrain cell or a state layer's model (`None`: something
/// not static, such as a vehicle).
pub(crate) fn static_name(world: &m2_engine::World, key: Option<m2_engine::StaticKey>) -> String {
    use m2_engine::StaticKey;
    match key {
        Some(StaticKey::Object(i)) => world.index.objects.get(i).map_or_else(
            || format!("object {i}"),
            |o| format!("object {i}, model {:08x} at {:.1}", o.model, o.position),
        ),
        Some(StaticKey::Member(i, k)) => world.index.objects.get(i).map_or_else(
            || format!("building {k} of object {i}"),
            |o| format!("building {k} of object {i} (batch {:08x})", o.model),
        ),
        Some(StaticKey::Cell(h)) => format!("terrain cell {h:08x}"),
        Some(StaticKey::Entity(e)) => world.index.state_objects.get(&e).map_or_else(
            || format!("state layer entity {e:08x}"),
            |o| format!("state layer entity {e:08x}, model {:08x}", o.model),
        ),
        None => "something not static".to_owned(),
    }
}

/// Looks for what stops vehicles where she stands: rays out to 25 m in
/// 16 directions at four heights over the ground, and the ground's height
/// every metre along lines through the spot, printing what each hits.
fn probe_for_screenshot(game: &Game) {
    use m2_engine::StaticKey;
    use m2_math::glam::Vec3;
    let (Some(world), Some(player)) = (&game.scene.world, &game.scene.player) else {
        return;
    };
    let here = player.character.position;
    let what = |key: Option<StaticKey>| static_name(world, key);
    let down = |x: f32, z: f32| {
        let top = here.y + 60.0;
        world
            .physics
            .cast_ray_keyed(Vec3::new(x, top, z), -Vec3::Y, 200.0)
            .map(|(d, n, k)| (top - d, n, k))
    };
    let Some((ground, normal, key)) = down(here.x, here.z) else {
        eprintln!("probe: no ground under {here:.1}");
        return;
    };
    eprintln!(
        "probe: at {here:.1}, ground {ground:.2}, normal {normal:.2} ({})",
        what(key)
    );
    for up in [0.2, 0.6, 1.2, 2.5] {
        let from = Vec3::new(here.x, ground + up, here.z);
        let mut hits = Vec::new();
        for k in 0..16 {
            let a = k as f32 * std::f32::consts::TAU / 16.0;
            let dir = Vec3::new(a.sin(), 0.0, a.cos());
            if let Some((d, n, key)) = world.physics.cast_ray_keyed(from, dir, 25.0) {
                hits.push(format!(
                    "{:>3.0} deg: {d:4.1} m, normal {n:.2}, {}",
                    a.to_degrees(),
                    what(key)
                ));
            }
        }
        eprintln!("probe: {up} m up, {} of 16 rays hit:", hits.len());
        for h in hits {
            eprintln!("  {h}");
        }
    }
    for (label, axis) in [("x", Vec3::X), ("z", Vec3::Z)] {
        let mut last: Option<(f32, Option<StaticKey>)> = None;
        let mut notes = Vec::new();
        for step in -30..=30 {
            let p = here + axis * step as f32;
            match down(p.x, p.z) {
                Some((y, _, key)) => {
                    if let Some((ly, lk)) = last {
                        if (y - ly).abs() > 0.25 {
                            notes.push(format!("{:+.2} m at {step:+} ({})", y - ly, what(key)));
                        } else if lk != key {
                            notes.push(format!("onto {} at {step:+}", what(key)));
                        }
                    }
                    last = Some((y, key));
                }
                None => notes.push(format!("no ground at {step:+}")),
            }
        }
        eprintln!(
            "probe: along {label} from -30 to +30 m: {}",
            if notes.is_empty() {
                "smooth".to_owned()
            } else {
                notes.join("; ")
            }
        );
    }
}

/// Starts the mission scripts, waits for them to read the archive and
/// start the first contract, then plays on while the island streams in
/// where they put the player, printing the objectives.
/// Offscreen, the front end alone (`--front-end`): the shell's own menus
/// start as after the boot movies, and once up are pictured
/// (`<out>-front-<n>.ppm`) before the first of `keys` (Flash's key
/// codes), and a second and a half after each; their backdrop movie plays
/// in its box under them. Ends two seconds after the last key, when they
/// start a new game, or after a minute without them coming up.
fn front_end_offscreen(
    config: &Config,
    install: &Install,
    (keys, clicks): (&[i32], &[(usize, [f32; 2])]),
    out: &std::path::Path,
) -> anyhow::Result<Option<PathBuf>> {
    let mut config = config.clone();
    let (w, h) = (config.window.width, config.window.height);
    let mut backend = WgpuBackend::headless(w, h)?;
    let mut game = build_scene(
        &mut backend,
        None,
        &Mode::Models(Showcase {
            models: Vec::new(),
            gait: Gait::Idle,
            clips: Vec::new(),
            turn: 0.0,
        }),
        false,
        config.world.sea_level,
        false,
        config.hero,
        true,
    )?;
    let mut hud = ui::Hud::new();
    let mut shell = gamehud::GameHud::start_shell(install);
    let modes = display::primary_modes();
    let ffmpeg = movie::ffmpeg();
    let mut backdrop: Option<(movie::Movie, [f32; 4])> = None;
    let mut texture: Option<egui::TextureHandle> = None;
    let stem = out
        .file_stem()
        .map_or("shot".into(), |s| s.to_string_lossy().into_owned());
    let step = 1.0 / 30.0;
    let (mut t, mut up_at) = (0.0f64, None::<f64>);
    let mut pictured = 0usize;
    // The player's settings and saves, as the menus show them, with the
    // video screen as for a window of the picture's size, its lists the
    // primary monitor's modes.
    let settings = pause::Settings {
        profile: config.hero.full_name().into(),
        video: pause::Video {
            width: w,
            height: h,
            fullscreen: None,
        },
        modes: modes.clone(),
        saves: pause_saves(config.hero),
        ..config.menu_settings()
    };
    eprintln!("front end: {} saves listed", settings.saves.len());
    let mut chosen = None;
    // `M2_SHELL_PRESS_START`: start the shell from its press-start
    // screen first, the keys counting from then.
    let mut waiting_start = std::env::var_os("M2_SHELL_PRESS_START").is_some();
    let (mut attract_seen, mut woken) = (false, false);
    loop {
        t += step;
        let since = up_at.map(|u| t - u);
        // Keys at 3 s, 5 s...; pictures 1.5 s before each and after the
        // last.
        let mut pressed = Vec::new();
        // Up, the menus wait at their press-start screen: Enter each
        // second until it takes, and the keys count from then (the legal
        // screen before it takes a varying while).
        if waiting_start && shell.ready() {
            if shell.shell().started {
                waiting_start = false;
                eprintln!("front end: started from press-start at {t:.1} s");
                up_at = Some(t);
            } else if (t / 1.0).fract() < step {
                pressed.extend([(13, true), (13, false)]);
            }
        }
        let mut picture = false;
        let mut pointer = None;
        let mut clicked = Vec::new();
        if let Some(since) = since {
            for (i, &k) in keys.iter().enumerate() {
                let at = 3.0 + 2.0 * i as f64;
                let up = at + 0.2;
                let (down_now, up_now) = (
                    since < at && since + step >= at,
                    since < up && since + step >= up,
                );
                if k == CLICK {
                    // The pointer goes there a frame before the button.
                    let Some(&(_, p)) = clicks.iter().find(|(n, _)| *n == i) else {
                        continue;
                    };
                    if since + 2.0 * step >= at && since < up + step {
                        pointer = Some(p);
                    }
                    if down_now || up_now {
                        clicked.push(down_now);
                        if down_now {
                            eprintln!("front end: click at {p:?} at {t:.1} s");
                        }
                    }
                    continue;
                }
                // Key 0 only waits.
                if down_now && k != 0 {
                    pressed.push((k, true));
                    eprintln!("front end: key {k} at {t:.1} s");
                }
                // Let go a fifth of a second on, as a hand does.
                if up_now && k != 0 {
                    pressed.push((k, false));
                }
            }
            for i in 0..=keys.len() {
                let at = 1.5 + 2.0 * i as f64;
                if since < at && since + step >= at {
                    picture = true;
                }
            }
            if since > 4.0 + 2.0 * keys.len() as f64 {
                break;
            }
        } else if t > if waiting_start { 180.0 } else { 60.0 } {
            eprintln!("front end: the menus did not come up in a minute");
            break;
        }
        if shell.failed() {
            break;
        }
        // The backdrop the menus ask for.
        let wanted = shell.shell().movie.clone();
        if wanted.as_ref().map(|(n, _)| n) != backdrop.as_ref().map(|(m, _)| &m.name) {
            backdrop = None;
            if let (Some((name, rect)), Some(ffmpeg)) = (&wanted, &ffmpeg) {
                eprintln!("front end: plays {name} in {rect:?}");
                match movie::Movie::open(ffmpeg, install, name) {
                    Ok(m) => backdrop = Some((m, *rect)),
                    Err(e) => eprintln!("front end: {name}: {e:#}"),
                }
            }
        }
        if let Some((m, rect)) = &mut backdrop {
            *rect = wanted.map_or(*rect, |(_, r)| r);
            // Whole frames over its rate, looping at its end.
            let due = (t * m.info.fps.max(1.0)) as u64;
            while m.frame.as_ref().is_none_or(|(n, _)| *n < due) {
                if m.next_frame().is_none() {
                    break;
                }
            }
        }
        // Left long enough, the menus wait in their attract state (see
        // `shell::ATTRACT_STATE`): the next key (not 0) or click takes them
        // back, and they don't see it.
        let attract = shell.shell().attract;
        if attract != attract_seen {
            attract_seen = attract;
            woken = false;
            eprintln!(
                "front end: {} at {t:.1} s",
                if attract {
                    "the menus wait in their attract state"
                } else {
                    "the menus are back"
                }
            );
        }
        if attract && (pressed.iter().any(|&(_, down)| down) || clicked.contains(&true)) {
            woken = true;
            pressed.clear();
            clicked.clear();
        }
        let input = ui::headless_input(w, h, t);
        let state = gamehud::HudState {
            size: [w as f32, h as f32],
            dt: if up_at.is_some() || (waiting_start && shell.ready()) {
                step
            } else {
                0.0
            },
            shell_wake: woken,
            keys: pressed,
            pause_settings: settings.clone(),
            pointer,
            clicks: clicked,
            ..Default::default()
        };
        let _ = hud.build_screen(input, |ui| {
            let ctx = ui.ctx().clone();
            shell.update_and_wait(&ctx, state.clone(), Duration::from_secs(5));
            let screen = ctx.content_rect();
            let painter = ui.painter_at(screen);
            painter.rect_filled(screen, 0.0, egui::Color32::BLACK);
            // `M2_BACKDROP_TOP`: the backdrop over the menus, to see what
            // covers it.
            let top = std::env::var_os("M2_BACKDROP_TOP").is_some();
            if top {
                shell.paint(&painter);
            } else {
                shell.paint_under(&painter);
            }
            if let Some((m, [x0, y0, x1, y1])) = &backdrop
                && let Some((_, rgba)) = &m.frame
                && picture
            {
                let size = [m.info.width as usize, m.info.height as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, rgba);
                let t = texture.get_or_insert_with(|| {
                    ctx.load_texture("backdrop", image.clone(), egui::TextureOptions::LINEAR)
                });
                t.set(image, egui::TextureOptions::LINEAR);
                painter.image(
                    t.id(),
                    egui::Rect::from_min_max(egui::pos2(*x0, *y0), egui::pos2(*x1, *y1)),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            if !top {
                shell.paint_over(&painter);
            }
        });
        if up_at.is_none() && shell.ready() && !waiting_start {
            eprintln!("front end: the menus are up after {t:.1} s");
            up_at = Some(t);
        }
        let news = shell.take_shell_news();
        if let Some(v) = news.video {
            eprintln!(
                "front end: video kept: {}, {} (a window would now be {})",
                v.resolution_text(),
                v.refresh_text(),
                if v.fullscreen.is_some() {
                    "fullscreen at that mode"
                } else {
                    "resized to it"
                }
            );
        }
        for unused in &news.unused {
            eprintln!("front end: {unused} kept in the menu; the beta has nothing for it");
        }
        if let Some(s) = &news.settings {
            config.keep_menu_settings(s);
            config.save("front end");
        }
        if let Some(table) = news.keys {
            table.apply(&mut config.keys);
            config.save("front end");
        }
        if let Some(table) = news.pad_table {
            config.options.pad_buttons = table.names();
            config.save("front end");
        }
        if let Some(n) = news.delete {
            let path = pause_save_path(n);
            match std::fs::remove_file(&path) {
                Ok(()) => eprintln!("front end: save {n} deleted ({})", path.display()),
                Err(e) => eprintln!("front end: could not delete {}: {e}", path.display()),
            }
        }
        let load = if news.continue_game {
            newest_save()
        } else {
            news.load
        };
        if let Some(n) = load {
            eprintln!(
                "front end: {} slot {n}",
                if news.continue_game {
                    "Continue:"
                } else {
                    "Load Game:"
                }
            );
            chosen = Some(pause_save_path(n));
        }
        if news.quit {
            eprintln!("front end: Exit");
        }
        if let Some(who) = shell.take_new_game() {
            eprintln!(
                "front end: a new game as {who} ({})",
                shell::hero(&who).map_or("no hero", Hero::name)
            );
            picture = true;
        }
        if picture {
            if let Some((m, rect)) = &backdrop {
                eprintln!(
                    "front end: backdrop {} frame {:?} in {rect:?}, over {} prims",
                    m.name,
                    m.frame.as_ref().map(|(n, _)| n),
                    shell.shell().under
                );
                // The backdrop's frame alone, to tell it from what covers
                // it.
                if let Some((_, rgba)) = &m.frame {
                    let (bw, bh) = (m.info.width, m.info.height);
                    let mut ppm = format!("P6\n{bw} {bh}\n255\n").into_bytes();
                    ppm.extend(rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
                    let path = out.with_file_name(format!("{stem}-backdrop-{pictured}.ppm"));
                    let _ = std::fs::write(path, ppm);
                }
            }
            render(
                &mut backend,
                &mut game,
                60.0,
                w as f32 / h as f32,
                Some(&mut hud),
            )?;
            let path = out.with_file_name(format!("{stem}-front-{pictured}.ppm"));
            write_ppm(&backend, &path)?;
            eprintln!("front end: pictured {}", path.display());
            pictured += 1;
        }
        if chosen.is_some() {
            break;
        }
    }
    eprintln!("front end: done after {t:.1} s");
    Ok(chosen)
}

/// Offscreen, the movies the scripts are waiting on (`--movies`): each is
/// opened, a frame three seconds in is pictured (`<out>-movie-<name>.ppm`)
/// and its sound decoded, and the scripts are told it is over.
fn movies_offscreen(link: &mut mission::MissionLink, install: &Install, out: &std::path::Path) {
    while let Some((name, lines)) = link.take_movie() {
        eprintln!("movies: the scripts play {name}");
        let captions = lines.as_ref().map(|lines| {
            let strings = link.strings().cloned().unwrap_or_default();
            (subtitles::Captions::load(install, strings), lines.clone())
        });
        match &captions {
            None => eprintln!("movies: {name} has no subtitles"),
            Some((Err(e), _)) => eprintln!("movies: {name} subtitles: {e}"),
            Some((Ok(c), lines)) => {
                for l in lines {
                    eprintln!(
                        "movies: {name} subtitle at {:.2} s{}{}: {}",
                        l.time,
                        l.seconds
                            .map(|s| format!(" for {s:.2} s"))
                            .unwrap_or_default(),
                        if l.top { " (top)" } else { "" },
                        c.plain(&l.text).replace('\n', " / ")
                    );
                }
            }
        }
        match movie::ffmpeg() {
            None => eprintln!("movies: no ffmpeg; {name} skipped"),
            Some(ffmpeg) => match movie::Movie::open(&ffmpeg, install, &name) {
                Err(e) => eprintln!("movies: {name}: {e:#}"),
                Ok(mut m) => {
                    // Three seconds in, or half a second into its first
                    // subtitle, with the subtitles up then drawn on it.
                    let mut shown = captions.as_ref().and_then(|(c, lines)| {
                        let c = c.as_ref().ok()?;
                        Some((c, subtitles::MovieSubtitles::new(lines.clone(), true)?))
                    });
                    let first = captions.as_ref().and_then(|(_, lines)| {
                        lines
                            .iter()
                            .filter(|l| !l.top && l.time > 0.0)
                            .map(|l| l.time)
                            .reduce(f64::min)
                    });
                    let seconds = first.map_or(3.0, |t| t + 0.5);
                    // The scripts count the movie's time as its frame over
                    // 30.
                    let at = if first.is_some() {
                        (seconds * 30.0) as usize
                    } else {
                        (m.info.fps * seconds) as usize
                    };
                    let (w, h) = (m.info.width, m.info.height);
                    let mut frame = None;
                    for n in 0..=at {
                        match m.next_frame() {
                            Some(f) => frame = Some(f.to_vec()),
                            None => break,
                        }
                        if let Some((_, s)) = &mut shown {
                            s.update(n as u64);
                        }
                    }
                    if let (Some(rgba), Some((c, s))) = (&mut frame, &shown) {
                        c.composite(rgba, w, h, s.bottom(), s.top());
                    }
                    let stem = out
                        .file_stem()
                        .map_or("shot".into(), |s| s.to_string_lossy());
                    let path = out.with_file_name(format!("{stem}-movie-{name}.ppm"));
                    if let Some(rgba) = frame {
                        let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
                        ppm.extend(rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
                        match std::fs::write(&path, ppm) {
                            Ok(()) => eprintln!("movies: pictured {name}: {}", path.display()),
                            Err(e) => eprintln!("movies: {}: {e}", path.display()),
                        }
                    }
                    eprintln!("movies: {name} sound {:?} s", m.sound_seconds());
                }
            },
        }
        link.movie_done();
    }
}

fn mission_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    install: &Install,
    options: &Options,
    fov: f32,
    aspect: f32,
    out: &std::path::Path,
) -> anyhow::Result<mission::MissionLink> {
    let tick = TICK.as_secs_f32();
    if options.load_check && options.load.is_none() {
        eprintln!("load-check: FAIL needs --load <save>");
    }
    let mut link = mission::MissionLink::start(install, options.mission_drivers.clone())
        .with_save(options.load.clone())
        .with_support(options.support.clone())
        .with_movies(options.movies)
        .with_skip_mode_off(options.skip_mode_off)
        .with_script_join(!options.no_script_join)
        .with_skip_to(options.skip_to.clone())
        .with_job_near(options.job_near)
        .with_mine_check(options.mine_check)
        .with_scripted_prop_check(options.scripted_prop_check)
        .with_object_sound_check(options.object_sound_check)
        .with_paradrop_check(options.paradrop_check);
    link.check_node_damage = options.check_node_damage;
    link.check_building_damage = options.check_building_damage;
    link.fling_check = options.fling_check.then(Default::default);
    if options.part_destroy_check {
        link.part_destroy_check = Some(mission::PartDestroyCheck::default());
    }
    if options.sat_blip_check {
        link.sat_blip_check = Some(mission::SatBlipCheck::default());
    }
    if options.spawn_height_check {
        link.spawn_height_check = Some(mission::SpawnHeightCheck::default());
    }
    if options.credits_check {
        link.credits_check = Some(mission::CreditsCheck::default());
    }
    let started = Instant::now();
    while !link.running() && started.elapsed() < Duration::from_secs(300) {
        link.tick(game, tick);
        game.dress(backend);
        if options.movies {
            movies_offscreen(&mut link, install, out);
        }
        if link
            .view()
            .status
            .is_some_and(|s| s.starts_with("Mission scripts stopped"))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    eprintln!(
        "mission scripts {} after {:.1} s",
        if link.running() {
            "running"
        } else {
            "not running"
        },
        started.elapsed().as_secs_f32()
    );
    // Ten seconds of play (or as asked), streaming as it goes; with
    // --autoplay she plays it herself, until the contract is done.
    let seconds = if options.mission_seconds > 0.0 {
        options.mission_seconds
    } else {
        10.0
    };
    // `--pickup-event-check` needs its 10 s, two items 4 s apart and
    // 20 s to take them: a run long enough for all of it.
    let seconds = if options.pickup_event_check {
        seconds.max(PICKUP_CHECK_SECONDS)
    } else {
        seconds
    };
    // `--record`: on long enough for its last frame, at `to` itself (the
    // loop's last tick is one short of `seconds`).
    let seconds = options
        .record
        .map_or(seconds, |r| seconds.max(r.to + 2.0 * tick));
    let mut auto = options.autoplay.then(autoplay::Autoplay::default);
    // How long the scripts' transit map has been up.
    let mut transit_up = 0.0f32;
    // Taking a contract on offer (autoplay off a contract): the flow's
    // contracts on offer, read each second; how long the scripts' box has
    // been up; and the contract picked in it, until the scripts make it
    // active.
    let mut on_offer: Vec<String> = Vec::new();
    let mut been_on_contract = false;
    let mut box_up = 0.0f32;
    let mut accepting: Option<String> = None;
    let mut offered_actions: Vec<u32> = Vec::new();
    let mut delivery_key: Vec<(u32, usize, usize)> = Vec::new();
    let mut contract_done: Option<u32> = None;
    let mut carry_check = options.carry_check.map(carry_check::CarryCheck::new);
    let mut winch_check = options.winch_check.then(winch_check::WinchCheck::new);
    let mut drown_check = options.drown_check.then(drown_check::DrownCheck::new);
    let mut shop_pressed = 0u8;
    // The latest contract done: the tick and how many were then (for
    // `--late-shots`).
    let mut last_done: Option<(u32, u32)> = None;
    // With --contracts N, she plays on through the later contracts: the
    // tick the Nth was done, and how many have been.
    let mut play_done: Option<u32> = None;
    let mut contracts_seen = 0;
    // Contracts cancelled so far, and when she answers the last one's
    // fanfare (tick number).
    let (mut cancels_seen, mut continue_due): (u32, Option<u32>) = (0, None);
    // The fail fanfares she has answered with Retry.
    let mut retries = 0u32;
    // Cancels her deaths made so far, the tries they ended at the contract
    // she is on, and that count where the cancel to answer is one of them.
    let (mut death_cancels, mut death_tries) = (0u32, DeathTries::default());
    let mut cancel_deaths: Option<u32> = None;
    // Timed fanfares waiting, by HUD call, and the tick each was first seen.
    let mut timed_seen: std::collections::HashMap<u64, u32> = Default::default();
    let mut late_hud: Option<(ui::Hud, Config)> = None;
    // `--dialog-shots`: the boxes pictured so far, and how long the open
    // one has been up.
    let (mut dialog_shot, mut shot_up) = (Vec::<u64>::new(), 0.0f32);
    // `--flash-shots`: Flash movies seen, by widget: seconds since each
    // started (None once pictured).
    let mut flash_seen: HashMap<u32, Option<f32>> = HashMap::new();
    // The loading screen's steps over the scripts' fades until the late HUD
    // (which draws it) runs, logged.
    let mut screen_cycle = loading::Cycle::default();
    let played = Instant::now();
    let every = if auto.is_some() { 10 } else { 30 };
    // The wall clock at the last `pace:` line, and the spans from before
    // play dropped.
    let mut pace_since = Instant::now();
    let _ = spans::take();
    // With --autoplay, a picture of each delivery as its helicopter
    // hovers over the drop point (`<out>-delivery1.ppm`, ...), and one
    // from the same place once the load has come down (`-down`).
    let stem = out
        .file_stem()
        .map_or("shot".into(), |s| s.to_string_lossy());
    let picture = |name: String| out.with_file_name(format!("{stem}-{name}.ppm"));
    let mut pictured: HashSet<u32> = HashSet::new();
    let mut down: Vec<(u32, usize, m2_math::glam::Vec3, m2_math::glam::Vec3)> = Vec::new();
    // And the start's boat from the chase camera once it planes (round
    // 89's, five seconds after she was seated, caught it barely moving),
    // or twenty seconds after she is seated if it never does (`-boat`),
    // and her three seconds after she gets out of it (`-ashore`): the
    // tick she was seated and the tick each picture is due.
    let mut seated: Option<u32> = None;
    let mut boat_shot: Option<u32> = None;
    let mut ashore_shot: Option<u32> = None;
    // And what each crate broken open left, as soon as it lies there
    // (she takes it within a second or two), from 5 m off (`-pickupN`):
    // the crates seen, and the pictures due (tick, crate).
    let mut opened: HashSet<(u32, u32)> = HashSet::new();
    // When to picture each, which, and its number.
    let mut pickup_shots: Vec<(u32, (u32, u32), usize)> = Vec::new();
    // Vehicles woken so far, and the pictures due (tick, vehicle, number).
    let mut woken = 0usize;
    let mut wake_shots: Vec<(u32, usize, usize)> = Vec::new();
    // And the satellite's view as the timing wheel comes up for each
    // call (`-satelliteN`), her PDA as she opens it (`-pdaN`), and her own
    // view two seconds after each bomb lands (`-bombN`) and eight
    // (`-bombN-late`, when the videos' gates lie broken: round 96), all
    // with the HUD: whether the wheel (the PDA) was up, the pictures taken
    // and those due (tick, number, seconds after).
    let mut wheel_up = false;
    let mut satellite_shots = 0;
    let (mut pda_shots, mut pda_up) = (0, false);
    let mut bombs = 0;
    let mut bomb_shots: Vec<(u32, usize, u32, m2_math::glam::Vec2)> = Vec::new();
    // The tutorial box's line as last shown, its keys named (round 99's
    // `[sprint]` showed in no picture).
    let mut tutorial_shown: Option<String> = None;
    // The clips' sound events met, by category and name: how many hers,
    // how many others' within earshot.
    let mut heard: std::collections::BTreeMap<(String, String), (u32, u32)> = Default::default();
    let mut strike_seen: Option<u32> = None;
    // With --hijack, or --autoplay (their host also seats the HQ's desk
    // starters: story run r1104's PmcCon001 and OilCon021 stood idle
    // without it), the hijacks run as in the game, and she hijacks the
    // vehicle an objective's "action" marker is on (PmcCon001's villa
    // tank): once the marker has been up HIJACK_WAIT (the tank comes
    // through the wall first), she is put beside it ([`hijack::beside`]),
    // presses the use key a second later and answers its prompts at once
    // ([`hijack::Autopad`]). For testing.
    let mut hijacks = (options.hijack || options.autoplay)
        .then(|| hijack::Hijacks::start(install, options.hijack_crew.clone()));
    let mut hijack_input = Input::default();
    let mut hijack_pad = hijack::Autopad::default();
    let (mut hijack_tries, mut hijack_use, mut hijack_t) = (0, None, 0.0);
    // The scripts' own hijacks ([`ridehijack`]), answered as --hijack's.
    let (mut ride_input, mut ride_pad, mut ride_t) =
        (Input::default(), hijack::Autopad::default(), 0.0f32);
    let (mut hijack_running, mut hijack_shots) = (0.0f32, 0u32);
    let mut action_since: Option<u32> = None;
    let mut placed_tried = std::collections::HashSet::new();
    let mut pickup_check = options.pickup_event_check.then(PickupEventCheck::default);
    let mut low_health = low_health_check::Check::asked(options, install, game);
    let mut death_check = options.death_check.then(DeathCheck::default);
    // Seconds she has been where --props-check hits the props.
    let mut props_ready = 0.0;
    let mut cargo_wait =
        (options.cargo_check || options.cargo_settle_check).then(CargoWait::default);
    let mut fence_sight = (options.fence_sight_check).then(fence_sight_check::Check::default);
    let mut raised = (options.raised_vehicle_check).then(raised_vehicle_check::Check::default);
    let mut parked_sleep = options.parked_car_sleeps_check.then(ParkedSleep::default);
    let mut shop_check = options.shop_check.clone().map(shopcheck::ShopCheck::new);
    let mut cheat_check = options.cheat_check.then(cheats::Check::default);
    let mut support_press = (!options.press_support_at.is_empty())
        .then(|| support_press::SupportPress::new(options.press_support_at.clone()));
    let mut console_check = options
        .console_cheat_check
        .then(cheats::ConsoleCheck::default);
    let mut context = ContextCheck::default();
    let (mut dialog_up, mut dialog_pressed) = (0.0f32, 0usize);
    let (mut store_up, mut store_pressed) = (0.0f32, 0usize);
    let (mut medevac_done, mut medevac_from) = (false, None::<(f32, m2_math::glam::Vec3)>);
    let mut visit: Option<f32> = None;
    // `--call-extraction`: its step (0 waiting, 1 menu up, 2 calling, 3 by
    // it), the designator's tap, and seconds the helicopter has been about.
    let (mut extraction, mut extraction_tap, mut extraction_seen) = (0u8, false, 0.0f32);
    let (mut locked_was, mut locked_for) = (false, 0.0f32);
    let mut on_contract: Option<(String, i64)> = None;
    // The contract she last failed, until she is on one again: its giver's
    // HQ door is the way in she takes to take it again.
    let mut failed_contract: Option<String> = None;
    // The tick she last took Retry at: the contract back within
    // [`RETRY_BACK_SECONDS`] is the retry's doing, not a new accept.
    let mut retried_at: Option<u32> = None;
    // Message box calls with a callback, while the game's HUD isn't
    // running: when each is due back, by call number; the last seen.
    let (mut boxed, mut boxed_seen): (Vec<(f32, u64)>, u64) = (Vec::new(), 0);
    let mut lap = spans::Lap::new();
    // The game's sound, heard by nobody: what it plays is logged.
    let mut audio = options.sound.then(|| {
        let mut audio = sound::GameAudio::silent(Some(install));
        audio.hero = game.scene.hero;
        audio
    });
    let mut was_driving = false;
    // `--mission-shots` pictured so far (they are kept sorted).
    let mut mission_shots_taken = 0;
    // `--record`: frames written so far, and whether the end was logged.
    let (mut recorded, mut record_done) = (0u32, false);
    let record_dir = out.with_file_name(format!("{stem}-rec"));
    if options.record.is_some() {
        std::fs::create_dir_all(&record_dir)
            .with_context(|| format!("--record: {}", record_dir.display()))?;
    }
    let mut support_denials = 0u32;
    // A retried contract back on, and the step it came back at, until
    // [`RETRY_HOLD_SECONDS`] pass or it ends.
    let mut back_since: Option<(String, u32)> = None;
    let mut move_prep = MoveCheck::default();
    let mut own_start: Option<[f32; 3]> = None;
    for i in 0..(seconds / tick).round() as u32 {
        lap.mark("loop: pictures and checks");
        let intent = match auto.as_mut().filter(|_| play_done.is_none()) {
            Some(a) => {
                let contract = spans::time("autoplay read: contract", || link.contract());
                if contract != on_contract {
                    been_on_contract |= contract.is_some();
                    eprintln!(
                        "autoplay {:.1} s: on contract {:?}",
                        i as f32 * tick,
                        contract
                    );
                    if let Some((name, _)) = &contract {
                        if let Some(at) = retried_at.take()
                            && failed_contract.as_deref() == Some(name.as_str())
                        {
                            let after = (i - at) as f32 * tick;
                            if after <= RETRY_BACK_SECONDS {
                                eprintln!(
                                    "autoplay: {name} is back on {after:.1} s after Retry {retries}"
                                );
                                back_since = Some((name.clone(), i));
                            } else {
                                eprintln!(
                                    "autoplay: {name} came back only {after:.1} s after Retry {retries}: taken again from the offer"
                                );
                            }
                        }
                        failed_contract = None;
                    }
                    if contract.as_ref().map(|c| &c.0) != back_since.as_ref().map(|b| &b.0) {
                        back_since = None;
                    }
                    a.contract_changed(contract.is_some());
                    on_contract = contract;
                }
                if let Some((name, at)) = &back_since
                    && (i - at) as f32 * tick >= RETRY_HOLD_SECONDS
                {
                    eprintln!(
                        "autoplay: {name} held {RETRY_HOLD_SECONDS:.0} s after Retry {retries} with no cancel"
                    );
                    back_since = None;
                }
                a.sights = spans::time("autoplay read: sight_targets", || link.sight_targets(game));
                if i % (1.0 / tick).round().max(1.0) as u32 == 0 {
                    let offer = if spans::time("autoplay read: contract", || link.contract())
                        .is_none()
                        && spans::time("autoplay read: job", || link.job()).is_none()
                        // `--skip-to` takes its own contract: none from the
                        // offers before it has (or it has had a minute).
                        && (options.skip_to.is_none()
                            || been_on_contract
                            || i as f32 * tick >= 60.0)
                    {
                        let mut offer = spans::time("autoplay read: contracts_on_offer", || {
                            link.contracts_on_offer()
                        });
                        offer.retain(|c| !options.autoplay_avoid.contains(c));
                        offer
                    } else {
                        Vec::new()
                    };
                    if offer != on_offer && !offer.is_empty() {
                        eprintln!("accept: on offer [{}]", offer.join(" "));
                    }
                    // While contracts are on offer, the context actions
                    // offered, each time they change.
                    let actions = if offer.is_empty() {
                        Vec::new()
                    } else {
                        spans::time("autoplay read: context_list", || link.context_list())
                    };
                    let guids: Vec<u32> = actions.iter().map(|a| a.0).collect();
                    if guids != offered_actions {
                        for (g, shown, id, at) in &actions {
                            eprintln!(
                                "accept: {:.0} s: context action {g:#x} {id:?} ({shown:?}) at {at:?}",
                                i as f32 * tick
                            );
                        }
                        offered_actions = guids;
                    }
                    on_offer = offer;
                }
                let talks = spans::time("autoplay read: talk_offers", || link.talk_offers(game));
                let own = spans::time("autoplay read: own_hq_starters", || {
                    link.own_hq_starters(&on_offer)
                });
                // The HQ's own starter of a contract on offer, in play, is
                // gone to before any other talk (a recruit's nearer by).
                let own_talks: Vec<_> = talks
                    .iter()
                    .copied()
                    .filter(|t| own.contains(&Some(t.0)))
                    .collect();
                let choose = if own_talks.is_empty() {
                    &talks
                } else {
                    &own_talks
                };
                a.starter = autoplay::starter_for(&on_offer, choose, game.focus());
                a.talks = talks;
                a.own_starters = own;
                a.on_offer.clone_from(&on_offer);
                let deliveries = spans::time("autoplay read: deliveries", || link.deliveries());
                // Each delivery read, as it comes or changes.
                let key: Vec<(u32, usize, usize)> = deliveries
                    .iter()
                    .map(|d| (d.dest, d.quota, d.targets.len()))
                    .collect();
                if key != delivery_key {
                    for d in &deliveries {
                        eprintln!("delivery: read {}", d.config());
                    }
                    delivery_key = key;
                }
                a.deliveries = deliveries;
                a.race_next = link.race_next();
                // A support call the scripts turned down since the last
                // tick: the autoplay keeps off that call for its target.
                let denials =
                    spans::time("autoplay read: support_denials", || link.support_denials());
                if denials > support_denials {
                    a.support_denied = true;
                }
                support_denials = denials;
                // Asked only once a call is turned down.
                a.anti_air = if a.wants_anti_air() {
                    link.anti_air()
                } else {
                    Vec::new()
                };
                let deaths = spans::time("autoplay read: deaths_watched", || {
                    link.deaths_watched(game)
                });
                if deaths.len() != a.death_watched.len() {
                    eprintln!(
                        "autoplay: the scripts wait for {} object(s) to die",
                        deaths.len()
                    );
                }
                a.death_watched = deaths;
                // The boundaries she is kept within, and one she has left
                // while the scripts wait for her to come back into it (an
                // out-of-bounds timer running: PmcCon018 cancels 10 s on).
                let exits = spans::time("autoplay read: kept_within", || link.kept_within());
                let entries =
                    spans::time("autoplay read: entries_watched", || link.entries_watched());
                let keep = a.sort_regions(exits, entries);
                if keep.len() != a.keep.len() {
                    eprintln!(
                        "autoplay: kept within {} region(s) the scripts watch her leave: {:x?}",
                        keep.len(),
                        keep.iter().map(|k| k.guid).collect::<Vec<_>>()
                    );
                }
                a.keep = keep;
                let marks = spans::time("autoplay read: contract_marks", || link.contract_marks());
                a.offers = spans::time("autoplay read: offers", || link.offers(game));
                a.in_hq = spans::time("autoplay read: in_hq", || link.in_hq());
                a.exits = spans::time("autoplay read: exit_offers", || link.exit_offers());
                a.enters = spans::time("autoplay read: enter_offers_for", || {
                    link.enter_offers_for(failed_contract.as_deref())
                });
                let objectives = spans::time("autoplay read: objectives", || link.objectives());
                let awaited = spans::time("autoplay read: awaited", || link.awaited());
                spans::time("autoplay", || {
                    a.step(game, &marks, &objectives, &awaited, tick)
                })
            }
            None => Intent::default(),
        };
        lap.mark(AUTOPLAY_LAP);
        if let Some(c) = &mut pickup_check {
            c.tick(game, &link, tick);
        }
        if let Some(hp) = options.hurt
            && i == (HURT_AT / tick).round() as u32
        {
            // Through the health change, as a hit's damage (her floor, the
            // scripts' clamp and her death apply), not set outright.
            let damage = (game.combat.hp - hp).max(0.0);
            eprintln!(
                "hurt: {damage:.1} to deal her ({:.1} -> {hp:.1})",
                game.combat.hp
            );
            game.combat.pending_hurt.push(damage);
        }
        low_health_check::tick(&mut low_health, game, &link, (fov, aspect), tick);
        if let Some(c) = &mut death_check {
            c.tick(game, tick);
            // Her death cancels the contract under way (`PlayerDied`:
            // `mission:Cancel()`), whose fanfare waits for her answer;
            // Continue (not Retry) ends it (`MrxTaskContract`'s end,
            // 2f0b1589 line 560: no retry, her character dead) in
            // `MrxPlayer.MoveToSickbay`. 3 s on it is answered so.
            if c.died_at.is_some_and(|at| c.t >= at + 3.0)
                && !c.answered
                && let Some(seq) = link.waiting_fanfare()
            {
                c.answered = true;
                eprintln!(
                    "death-check: she takes Continue on the failed contract's fanfare (HUD call {seq})"
                );
                link.answer_fanfare(seq, false);
            }
        }
        // With --support she throws the marker the scripts hand her.
        let mut intent = intent;
        if let Some(n) = options.honk_every.filter(|n| *n > 0.0) {
            intent.honk = (i as f32 * tick) % n < 0.5;
        }
        // With --jump-with-enter, the Enter pressed after the contract (to
        // close a fanfare) is the pad's A, which jumps too.
        if options.jump_with_enter
            && contract_done.is_some()
            && i % (4.0 / tick).round() as u32 == 0
        {
            intent.jump = true;
        }
        // Where she is while the scripts hold her controls, the first
        // few seconds of each hold (playtest 8: she hung in the air as
        // the screen went to black).
        if options.jump_with_enter {
            if game.input_locked != locked_was {
                locked_was = game.input_locked;
                locked_for = 0.0;
            }
            locked_for += tick;
            if game.input_locked
                && locked_for <= 4.0
                && i % (0.25 / tick).round() as u32 == 0
                && let Some(p) = game.scene.player.as_ref()
            {
                eprintln!(
                    "held: {locked_for:.2} s into the hold she is at {:.2}, landed {}, \
                     grounded {}, falling {:.2} m/s, driving {:?}",
                    p.character.position,
                    p.landed,
                    p.character.grounded,
                    p.character.velocity.y,
                    p.driving
                );
            }
        }
        if (!options.support.is_empty() || options.cheat_check) && game.combat.to_throw {
            intent.trigger.throw = true;
        }
        // With --bombs she drops a bomb every two seconds from a bay.
        let bomb_every = (2.0 / tick).round().max(1.0) as u32;
        if options.bombs
            && game
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.driving.is_some())
            && i % bomb_every == 0
        {
            intent.trigger.throw = true;
        }
        // With --shop-check she buys and calls in every support item.
        if let Some(sc) = &mut shop_check {
            // Ashore once the scripts have set her objectives and none is
            // still the landing: at the start, before they set any, she is
            // still at sea in the boat (#1069's run had her climb out
            // there and swim).
            let objectives = link.view().objectives;
            let ashore = !objectives.is_empty()
                && !objectives.iter().any(|o| o.contains("Land on the beach"))
                && game.scene.player.as_ref().is_some_and(|p| p.landed);
            if let Some(i) = sc.step(game, &mut link, ashore, tick) {
                intent = i;
            }
            if sc.finished() {
                break;
            }
        }
        // With --cheat-check, every cheat is tried once she is ashore.
        if cheat_check.is_some() || console_check.is_some() {
            let ashore = !link
                .view()
                .objectives
                .iter()
                .any(|o| o.contains("Land on the beach"))
                && game.scene.player.as_ref().is_some_and(|p| p.landed);
            if let Some(cc) = &mut cheat_check
                && cc.step(game, &mut link, ashore, tick)
            {
                break;
            }
            if let Some(cc) = &mut console_check
                && cc.step(game, &mut link, ashore, tick)
            {
                break;
            }
        }
        // `--bash-target <s>`: that long after the contract, she is put
        // 1.2 m from the person the first of the scripts' markers is over,
        // facing them, and bashes them the tick after (verify-check lines).
        if let (Some(at), Some(done)) = (options.bash_target, contract_done) {
            let t = i.saturating_sub(done) as f32 * tick;
            // 20 s before: out of the HQ, onto the PMC villa's grounds below
            // it, where the layers place people (a VZ soldier by the road,
            // from earlier runs), so there is someone to try it on.
            if (t - (at - 20.0)).abs() < tick / 2.0
                && let Some(p) = game.scene.player.as_mut()
                && p.character.position.y > 300.0
            {
                p.drop_at(m2_math::glam::Vec3::new(2362.0, 0.0, -1150.0));
                eprintln!("verify-check: out of the HQ, onto the villa's grounds");
            }
            // 10 s before: the nearest placed person to her is named to the
            // scripts as `__m2_test_target` (a test driver gives them a
            // verify objective), unless a driver named one already.
            if (t - (at - 10.0)).abs() < tick / 2.0
                && link.global_guid("__m2_test_target").is_none()
                && let Some(her) = game.scene.player.as_ref().map(|p| p.character.position)
            {
                let nearest = game
                    .scene
                    .people
                    .npcs
                    .iter()
                    .filter(|n| n.alive && n.landed && !n.held)
                    // A layer's person, not one the scripts made (a
                    // starter out of her seat: guids from 0x40000000).
                    .filter_map(|n| {
                        Some((
                            n.spawn.filter(|&s| s < 0x4000_0000)?,
                            n.character.position.distance(her),
                        ))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                match nearest {
                    Some((g, d)) => {
                        eprintln!("verify-check: names {g:#x} ({d:.0} m off) the test target");
                        link.run_lua(&format!("__m2_test_target = Sys.StringToGuid('{g:#x}')"));
                    }
                    None => eprintln!("verify-check: nobody placed near her to name"),
                }
            }
            // A test driver's target (`__m2_test_target`), else the
            // markers' people.
            let wanted: Vec<u32> = link
                .global_guid("__m2_test_target")
                .map(|g| vec![g])
                .unwrap_or_else(|| link.marks().iter().map(|m| m.target).collect());
            if (t - at).abs() < tick / 2.0 {
                let target = wanted.iter().find_map(|&g| {
                    let n = game
                        .scene
                        .people
                        .npcs
                        .iter()
                        .find(|n| n.alive && n.spawn == Some(g))?;
                    Some((g, n.character.position))
                });
                match (target, game.scene.player.as_mut()) {
                    (Some((g, there)), Some(p)) => {
                        let her = p.character.position;
                        let back = (her - there)
                            .with_y(0.0)
                            .normalize_or(m2_math::glam::Vec3::X);
                        p.drop_at(there + back * 1.2);
                        p.facing = (-back.x).atan2(-back.z);
                        eprintln!("verify-check: put 1.2 m from {g:#x} at {there:.1}");
                    }
                    _ => eprintln!(
                        "verify-check: none of {wanted:x?} is a person here (people's guids: {:x?})",
                        game.scene
                            .people
                            .npcs
                            .iter()
                            .filter_map(|n| n.spawn)
                            .filter(|s| *s >= 0x4000_0000)
                            .collect::<Vec<_>>()
                    ),
                }
            }
            if (t - at - 1.0).abs() < tick / 2.0 {
                if options.knock_target || options.kill_target {
                    if let Some(n) = game
                        .scene
                        .people
                        .npcs
                        .iter_mut()
                        .find(|n| n.alive && n.spawn.is_some_and(|s| wanted.contains(&s)))
                    {
                        if options.kill_target {
                            eprintln!("verify-check: {:?} is killed", n.spawn);
                            n.hurt(f32::INFINITY, m2_math::glam::Vec3::ZERO);
                        } else {
                            eprintln!("verify-check: {:?} is knocked down", n.spawn);
                            n.knock_down();
                        }
                    }
                } else {
                    eprintln!("verify-check: she bashes");
                    // Her weapons, put away by the HQ, in hand again.
                    if let Some(p) = game.scene.player.as_mut() {
                        p.holstered = false;
                    }
                    intent.trigger.melee = true;
                }
            }
        }
        if let Some(cc) = carry_check.as_mut() {
            cc.step(game, i as f32 * tick);
            if cc.holding() {
                intent = Intent::default();
            }
        }
        if let Some(dc) = drown_check.as_mut() {
            dc.step(game, i as f32 * tick);
        }
        if let Some(wc) = winch_check.as_mut() {
            let hers = wc.step(game, i as f32 * tick, tick);
            if wc.holding() {
                intent = hers;
            }
        }
        // `--call-extraction <s>`: that long after the contract, the
        // support menu's extraction helicopter (the verify objective's
        // free `Extraction_*` item) is called in as a player would, its
        // designator thrown; once the helicopter has been down a while she
        // is put by it (verify-check lines).
        if let (Some(at), Some(done)) = (options.call_extraction, contract_done) {
            use crate::support::{Aim, Entry, Phase};
            let t = i.saturating_sub(done) as f32 * tick;
            match extraction {
                0 if t >= at => {
                    let index = game.support.entries().iter().position(
                        |e| matches!(e, Entry::Stocked(s) if s.key.starts_with("Extraction")),
                    );
                    match index {
                        Some(k) => {
                            eprintln!("verify-check: she calls in the extraction helicopter");
                            game.support.selected = k;
                            intent.trigger.support = true;
                            extraction = 1;
                        }
                        None => {
                            eprintln!("verify-check: no extraction helicopter in the support menu");
                            extraction = 9;
                        }
                    }
                }
                // The menu up: her pick. Her PDA open keeps it shut (closed
                // first, as `--shop-check` does), and it is asked again
                // each second till it opens.
                1 => {
                    extraction_seen += tick;
                    if game.support.phase == Phase::Menu {
                        intent.use_pressed = true;
                        extraction = 2;
                        extraction_seen = 0.0;
                    } else if game.support.pda {
                        extraction_tap = !extraction_tap;
                        intent.trigger.pda = extraction_tap;
                    } else if extraction_seen >= 1.0 {
                        eprintln!(
                            "verify-check: the support menu is {:?}; asked again",
                            game.support.phase
                        );
                        intent.trigger.support = true;
                        extraction_seen = 0.0;
                    }
                }
                2 => {
                    if game.combat.to_throw {
                        intent.trigger.throw = true;
                    }
                    extraction_tap = !extraction_tap;
                    match game.support.phase {
                        Phase::Designating { aim, .. } => {
                            intent.trigger.fire = match aim {
                                Aim::Satellite => extraction_tap,
                                Aim::Laser => true,
                            };
                        }
                        // A satellite item's view and wheel.
                        Phase::Viewing { .. } => intent.trigger.fire = extraction_tap,
                        Phase::Timing { .. } => {
                            intent.trigger.fire = extraction_tap && game.support.wheel_ready();
                        }
                        _ => {}
                    }
                    if let Some((heli, there)) =
                        link.labelled("ExtractionHelicopter").first().copied()
                    {
                        extraction_seen += tick;
                        if extraction_seen >= 45.0
                            && let Some(p) = game.scene.player.as_mut()
                        {
                            let back = (p.character.position - there)
                                .with_y(0.0)
                                .normalize_or(m2_math::glam::Vec3::X);
                            p.drop_at(there + back * 5.0);
                            eprintln!(
                                "verify-check: put 5 m from the extraction helicopter {heli:#x} at {there:.1}"
                            );
                            extraction = 3;
                            extraction_seen = 0.0;
                        }
                    }
                }
                // By it, carrying the prisoner: a metre out from its
                // nearest entrance with a seat free, facing it, the use key
                // stows them (`StowHvt`), asked each second.
                3 => {
                    extraction_seen += tick;
                    let her = game.scene.player.as_ref().filter(|p| p.carrying);
                    if extraction_seen >= 1.0
                        && let Some(her) = her.map(|p| p.character.position)
                        && let Some((heli, _)) =
                            link.labelled("ExtractionHelicopter").first().copied()
                        && let Some((door, centre)) = game.stow_entrance(heli, her)
                        && let Some(p) = game.scene.player.as_mut()
                    {
                        extraction_seen = 0.0;
                        let out = (door - centre)
                            .with_y(0.0)
                            .normalize_or(m2_math::glam::Vec3::X);
                        p.drop_at(door + out);
                        p.yaw = (-out.x).atan2(-out.z);
                        p.facing = p.yaw;
                        intent.use_pressed = true;
                        eprintln!(
                            "verify-check: at the extraction helicopter's door {door:.1}, use"
                        );
                    }
                }
                _ => {}
            }
        }
        // `--press-support-at`: her keys while it presses and watches.
        if let Some(p) = &mut support_press
            && let Some(hers) = p.before(support_press::Seen::of(game), tick)
        {
            intent = hers;
        }
        lap.mark("loop: before the step");
        let use_left = spans::time("game", || step_leaving_use(game, intent, tick));
        if let Some(p) = &mut support_press {
            for line in p.after(support_press::Seen::of(game), tick) {
                eprintln!("{line}");
            }
        }
        spans::time("scripts", || link.tick(game, tick));
        // `--part-destroy-check`'s pictures of the fortress, from above
        // and off its side.
        let shots = (link.part_destroy_check.as_mut()).map_or_else(Vec::new, |c| c.take_shots());
        for (name, at) in shots {
            let eye = at + m2_math::glam::Vec3::new(70.0, 45.0, 30.0);
            delivery_picture(
                backend,
                game,
                fov,
                aspect,
                at,
                at,
                Some(eye),
                &picture(format!("fortress-{name}")),
            )?;
            eprintln!("part-destroy-check: pictured the fortress {name}");
        }
        // The clips' sound cues the sound took this tick, for the tally
        // below: taking them twice would leave one side none.
        let mut played_cues = None;
        if let Some(audio) = &mut audio {
            spans::time("sound", || {
                mission_sounds(audio, &mut link);
                played_cues = Some(world_sounds(audio, game, &mut was_driving, tick));
                audio.run_silent(tick);
            });
        } else {
            for raised in link.take_alarms_raised() {
                eprintln!(
                    "{}",
                    raised.line(game.listener().0, Some("no sound in this run"))
                );
            }
        }
        lap.mark("loop: step and scripts");
        // In a starter's box (her menu, then a contract's terms), autoplay
        // picks after a moment the contract on offer and then Accept, as a
        // player taking it would; the game's HUD answers the scripts' box
        // the same way ([`mission::MissionLink::hud_choice`]).
        if auto.is_some() {
            match link.open_dialog() {
                Some(d) => {
                    box_up += tick;
                    if box_up > 2.0 {
                        box_up = 0.0;
                        match mission::contract_pick(&d, &on_offer) {
                            Some((n, id)) => {
                                eprintln!(
                                    "accept: in the box {:?} ({}) of {:?}, she picks {n} for {id}",
                                    d.text, d.method, d.options
                                );
                                accepting = Some(id);
                                link.hud_choice(d.seq, n);
                            }
                            None => match mission::exit_pick(&d) {
                                // Nothing to take here: out, by its Exit.
                                Some(n) => {
                                    eprintln!(
                                        "accept: the box {:?} ({}) of {:?} offers no contract on offer: she picks {n}, its Exit",
                                        d.text, d.method, d.options
                                    );
                                    link.hud_choice(d.seq, n);
                                }
                                None => eprintln!(
                                    "accept: the box {:?} ({}) of {:?} offers no contract on offer",
                                    d.text, d.method, d.options
                                ),
                            },
                        }
                    }
                }
                None => box_up = 0.0,
            }
            if let (Some(id), Some((now, _))) = (&accepting, link.contract())
                && now.eq_ignore_ascii_case(id)
            {
                eprintln!(
                    "accept: {now} is active, taken from its starter after {:.1} s of play",
                    i as f32 * tick
                );
                accepting = None;
            }
        }
        // At the scripts' transit map, autoplay picks after a moment, by
        // the same options a player has
        // ([`mission::TransitOpen::autoplay_pick`]).
        if auto.is_some() {
            match link.transit_open() {
                Some(map) => {
                    transit_up += tick;
                    if transit_up > 3.0 {
                        let pick = map.autoplay_pick(&link.marked_places(), game.aboard.is_some());
                        eprintln!(
                            "autoplay: at the transit map, of {} zones she picks option {pick}",
                            map.zones.len()
                        );
                        if !gamehud::draws_box("Transit") {
                            eprintln!(
                                "autoplay: only autoplay answers this Transit box: the HUD can't draw it"
                            );
                        }
                        link.hud_choice(map.seq, pick);
                        transit_up = 0.0;
                    }
                }
                None => transit_up = 0.0,
            }
        }
        lap.mark("loop: autoplay picks");
        game.dress(backend);
        lap.mark("loop: dress");
        // `--context exit,enter,talk`: each in turn, once the last is done.
        if let Some(want) = options
            .context
            .as_deref()
            .and_then(|c| c.split(',').nth(context.step))
        {
            context_check(game, &link, want, &mut context, tick);
            if context.logged.contains(&10.0) || context.logged.contains(&0.0) {
                context = ContextCheck {
                    step: context.step + 1,
                    ..ContextCheck::default()
                };
            }
        }
        // The saves the scripts ask for are written, as in play.
        for slot in link.take_saves() {
            save_with_icon(game, Some(&link), &save::SaveGame::slot_path(&slot));
        }
        // `--save-check-move`: she is sent away, hurt and re-armed first;
        // the save waits for it.
        let prepared = match (options.save_check, options.save_check_move) {
            (Some(_), true) => move_check(game, &mut move_prep, i as f32 * tick),
            (Some(_), false) => {
                (i as f32 * tick >= SAVE_CHECK_AFTER).then(|| (true, CheckNote::default()))
            }
            _ => None,
        };
        if let (Some(slot), Some((ready, mut note))) = (options.save_check, prepared) {
            // Saved from the pause menu, as the 360 saves: the pause
            // screen opening stamps the progress first.
            link.stamp_pause();
            let saved = save_check(game, &link, slot);
            if options.save_check_move {
                // For run B: what was saved, and where play began.
                let path = pause_save_path(slot);
                note.played = save::SaveGame::read(&path).map_or(0, |s| s.info.played);
                if let Err(e) = std::fs::write(CheckNote::path(&path), note.to_text()) {
                    eprintln!("save-check-move: could not keep the check note: {e}");
                }
            }
            errlog::exit(if ready && saved { 0 } else { 1 });
        }
        if options.load_check && own_start.is_none() {
            own_start = game
                .scene
                .player
                .as_ref()
                .map(|p| p.character.position.to_array());
        }
        if options.load_check && i as f32 * tick >= SAVE_CHECK_AFTER {
            let note = options
                .load_path
                .as_deref()
                .and_then(|p| std::fs::read_to_string(CheckNote::path(p)).ok())
                .and_then(|t| CheckNote::from_text(&t));
            errlog::exit(if load_check(game, &mut link, note.as_ref(), own_start) {
                0
            } else {
                1
            });
        }
        // With --spawn-check, the drops from where people are placed so
        // far, every minute.
        if options.spawn_check && i > 0 && i % (60.0 / tick).round() as u32 == 0 {
            eprintln!("{}", npc::spawn_check_line());
        }
        // With --placed-check, what the layers have put out is tried
        // every few seconds ([`placed::check`]).
        // Not before she is ashore: the first contract's boat ride is
        // the scripts' to end.
        if options.placed_check
            && i % (PLACED_CHECK_EVERY / tick).round() as u32 == 0
            && !link
                .view()
                .objectives
                .iter()
                .any(|o| o.contains("Land on the beach"))
            && game.scene.player.as_ref().is_some_and(|p| p.landed)
        {
            placed::check(game, &mut placed_tried, tick);
        }
        // With --cargo-check, once the contract has put out a vehicle with
        // cargo aboard (she is put by it so it streams in), it is driven
        // ([`cargo_check`]); then the run ends.
        if let Some(w) = &mut cargo_wait
            && i % (1.0 / tick).round() as u32 == 0
            && w.tick(
                game,
                link.place_named(CARGO_TRUCK),
                &link.marked_places(),
                1.0,
            )
        {
            if options.cargo_settle_check {
                cargo_settle_check(game, tick);
            } else {
                cargo_check(game, tick);
            }
            break;
        }
        // With --fence-sight-check, she is put by the oil base's fence.
        if let Some(c) = &mut fence_sight
            && c.tick(game, tick)
        {
            break;
        }
        // With --raised-vehicle-check, she is put by the contract's tank.
        if let Some(c) = &mut raised
            && c.tick(
                game,
                link.place_named(raised_vehicle_check::TANK_NAME),
                tick,
            )
        {
            break;
        }
        // With --parked-car-sleeps-check, the layers' parked cars and tanks
        // are watched from when each is placed; then the run ends.
        if let Some(w) = &mut parked_sleep
            && w.tick(game, tick)
        {
            break;
        }
        // With --props-check, every placed prop is hit once she has been
        // ashore (and in --props-area, if given) a while, for the
        // contract's layers to be in; then the run ends.
        if let Some(hit) = options.props_check
            && i % (PLACED_CHECK_EVERY / tick).round() as u32 == 0
        {
            let ashore = !link
                .view()
                .objectives
                .iter()
                .any(|o| o.contains("Land on the beach"));
            let there = game
                .scene
                .player
                .as_ref()
                .filter(|p| p.landed)
                .map(|p| p.character.position)
                .is_some_and(|at| {
                    options.props_area.is_none_or(|[x0, z0, x1, z1]| {
                        (x0..=x1).contains(&at.x) && (z0..=z1).contains(&at.z)
                    })
                });
            props_ready = if ashore && there {
                props_ready + PLACED_CHECK_EVERY
            } else {
                0.0
            };
            if props_ready > PROPS_CHECK_AFTER
                && breakables::check(game, hit, options.props_area, tick, &mut |g| {
                    // The world and the props stream in as a frame is drawn.
                    if let Err(e) = render(backend, g, fov, aspect, None) {
                        eprintln!("props-check: drawing a frame failed: {e}");
                    }
                }) > 0
            {
                break;
            }
        }
        // A hijack the scripts play on a vehicle of theirs (PmcCon004's
        // Mi35): with --autoplay or --answer-prompts its prompts are
        // answered at once.
        if (auto.is_some() || options.answer_prompts)
            && let Some(prompts) = link.hijack_prompts()
        {
            ride_t += tick;
            ride_pad.answer(&prompts, &mut ride_input, ride_t);
            let (pressed, held) = hijack::pad_buttons(&mut ride_input);
            link.hijack_pad(&pressed, &held);
        }
        if let Some(h) = &mut hijacks {
            if hijack_use == Some(i) {
                hijack_input.button(Action::Use, true);
            }
            h.tick(game, &mut hijack_input, tick);
            hijack_input.button(Action::Use, false);
            h.place(game, tick);
            h.seat(game, tick);
            hijack_t += tick;
            let on_foot = game
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.driving.is_none());
            let action = link
                .marks()
                .iter()
                .filter(|m| m.kind == "action" && m.alive)
                .find_map(|m| {
                    let v = game
                        .scene
                        .vehicles
                        .iter()
                        .find(|v| v.guid == Some(m.target))?;
                    Some(v.spec.label.to_ascii_lowercase())
                });
            action_since = action.as_ref().and(action_since.or(Some(i)));
            if h.running() {
                let prompts = h.view().map(|v| v.prompts).unwrap_or_default();
                hijack_pad.answer(&prompts, &mut hijack_input, hijack_t);
                // A picture each second and a half of the hijack (eight
                // at most), with where she is in the vehicle.
                hijack_running += tick;
                if hijack_shots < 8 && hijack_running >= 1.5 * hijack_shots as f32 {
                    hijack_shots += 1;
                    render(backend, game, fov, aspect, None)?;
                    let shot = out.with_file_name(format!("{stem}-hijack{hijack_shots}.ppm"));
                    write_ppm(backend, &shot)?;
                    eprintln!(
                        "hijack shot {hijack_shots} at {hijack_running:.1} s: her in the vehicle {:.2?}",
                        h.her_in_vehicle(game)
                            .map(|(at, _, clip)| (at.to_array(), clip))
                    );
                }
            } else if auto.is_some() {
                // With --autoplay she walks up to it herself (her goal
                // for a vehicle the scripts mark), and her use key there
                // starts the hijack, as a player's does.
                let near = |g: &Game| {
                    let here = g.focus();
                    let world = g.scene.world.as_ref()?;
                    link.marks()
                        .iter()
                        .filter(|m| m.kind == "action" && m.alive)
                        .filter_map(|m| g.scene.vehicles.iter().find(|v| v.guid == Some(m.target)))
                        .filter_map(|v| {
                            let at = world.physics.vehicle_transform(v.id?)?;
                            let d = at
                                .transform_point3(m2_math::glam::Vec3::ZERO)
                                .distance(here);
                            (d < HIJACK_REACH).then(|| (v.spec.label.clone(), d))
                        })
                        .next()
                        // Or any crewed vehicle whose hijack is in her reach
                        // by the game's own rule ([`Game::hijack_near`]): a
                        // tank with no action marker (ChiCon001's ZTZ98,
                        // "Kill gunner to hijack tank"; #1387's check: her
                        // presses there never reached the hijack).
                        .or_else(|| {
                            let v = g.scene.vehicles.get(g.hijack_near?)?;
                            let at = world.physics.vehicle_transform(v.id?)?;
                            let d = at
                                .transform_point3(m2_math::glam::Vec3::ZERO)
                                .distance(here);
                            Some((v.spec.label.clone(), d))
                        })
                };
                if !h.loading()
                    && on_foot
                    && use_left
                    && hijack_use.is_none_or(|u| i > u + (3.0 / tick) as u32)
                    && let Some((label, d)) = near(&*game)
                {
                    hijack_tries += 1;
                    hijack_use = Some(i + 1);
                    eprintln!(
                        "hijack: try {hijack_tries}: she presses use {d:.1} m from the {label}                          the action marker is on, {:.1} s in",
                        i as f32 * tick
                    );
                }
            } else if !h.loading()
                && on_foot
                && hijack_tries < 5
                && action_since.is_some_and(|s| i >= s + (HIJACK_WAIT / tick).round() as u32)
                && hijack_use.is_none_or(|u| i > u + (10.0 / tick) as u32)
                && let Some(label) = action
                && hijack::beside(game, h, Some(&label)).is_some()
            {
                hijack_tries += 1;
                hijack_use = Some(i + (1.0 / tick).round() as u32);
                eprintln!(
                    "hijack: try {hijack_tries} at the {label} the action marker is on, {:.1} s in",
                    i as f32 * tick
                );
            }
        }
        if options.movies {
            movies_offscreen(&mut link, install, out);
        }
        lap.mark("loop: saves, checks and hijacks");
        // Until the contract is done the game's HUD doesn't run here, so
        // its message box can't call back as each message ends: an
        // objective's added message, which the objective waits on before
        // going on (`fOnInitialNotesComplete`: GurCon002's cathedral
        // countdown). Each is called back once its `nDuration` is up
        // (inferred: the box shows one at a time, which isn't kept).
        if late_hud.is_none() {
            let now = i as f32 * tick;
            for c in link.hud_calls_after(boxed_seen) {
                if c.seq <= boxed_seen {
                    continue;
                }
                boxed_seen = c.seq;
                if c.callback && c.group == "MessageBox" && c.method == "AddMessage" {
                    boxed.push((now + message_seconds(&c.data), c.seq));
                }
            }
            boxed.retain(|&(due, seq)| {
                if due > now {
                    return true;
                }
                link.hud_callback(seq);
                false
            });
        }
        if late_hud.is_none() {
            let wanted = screen_cycle.wanted(game.arrival.is_some(), link.black(), tick);
            // No frames here to uncover, and little streams between
            // pictures: nothing for the wipe back to wait for.
            let still = loading::Scene::default();
            for step in screen_cycle.update(wanted, still, tick, false) {
                eprintln!("loading screen: {step:?} at {:.1} s", i as f32 * tick);
            }
            warmup::screen(screen_cycle.up());
        }
        // `--shop-key`: the shop key pressed, by the clock, as in play,
        // with cash given her as the contract ends (as if picked up) for
        // the harness's Enter presses to buy with; Escape 15 s later.
        if let (Some(at), Some(done)) = (options.shop_key, contract_done) {
            let t = i.saturating_sub(done) as f32 * tick;
            if shop_pressed == 0 {
                shop_pressed = 1;
                game.earned.push((1_000_000, 0));
            } else if shop_pressed == 1 && t >= at {
                shop_pressed = 2;
                eprintln!("shop-key: she presses the shop key");
                open_store(&mut link, &config::ShopCheat::default());
            } else if shop_pressed == 2 && t >= at + 15.0 {
                shop_pressed = 3;
                let open = link.shop_open();
                eprintln!("shop-key: she presses Escape (shop open: {open})");
                if open {
                    link.close_shop();
                }
            } else if shop_pressed == 3 && t >= at + 18.0 {
                shop_pressed = 4;
                eprintln!("shop-key: shop open 3 s after: {}", link.shop_open());
            }
        }
        // `--mission-shots`: the scene (without the game's HUD, which only
        // runs once the contract is done) at those seconds of play, each
        // once, on the first tick that gets here at or after it.
        let now = i as f32 * tick;
        while let Some(&s) = options
            .mission_shots
            .get(mission_shots_taken)
            .filter(|&&s| now >= s)
        {
            mission_shots_taken += 1;
            render(backend, game, fov, aspect, None)?;
            let path = out.with_file_name(format!("{stem}-t{s:05.1}.ppm"));
            write_ppm(backend, &path)?;
            eprintln!("mission-shot: {s} s: {}", path.display());
        }
        // `--record`: one picture per frame due by now (a frame rate above
        // the tick's repeats the tick's picture, so the clip keeps time).
        if let Some(rec) = options.record.filter(|_| !record_done) {
            let due = rec.due(now);
            if due > recorded {
                render(backend, game, fov, aspect, None)?;
                while recorded < due {
                    write_ppm(backend, &record_dir.join(format!("{recorded:06}.ppm")))?;
                    recorded += 1;
                }
            }
            if recorded == rec.frames() {
                record_done = true;
                eprintln!(
                    "record: done {recorded} frames at {} fps: {}",
                    rec.fps,
                    record_dir.display()
                );
            }
        }
        lap.mark("loop: late hud");
        // After the contract (--after-contract) the game's HUD runs too:
        // the flow waits on its fanfare closing.
        let boxed_now = (options.dialog_shots || options.dialog_keys.is_some())
            && (late_hud.is_some() || link.dialog_open());
        if options.hud_play || contract_done.is_some() || boxed_now {
            let (hud, settings) = late_hud.get_or_insert_with(|| {
                let mut hud = ui::Hud::new();
                hud.game = game_hud(Some(install), &Mode::Island(None), false, game);
                hud.loading = loading_screen(Some(install));
                hud.wait = true;
                if let Some(g) = &mut hud.game {
                    g.log_to(&out.with_file_name(format!("{stem}-late-hud.log")));
                }
                (hud, Config::default())
            });
            let mut info = hud_info(game, Some(&link), fov, aspect);
            // As for `screen_cycle`: nothing for the wipe back to wait for.
            info.scene = loading::Scene::default();
            let mut state = gamehud::HudState::of(game);
            // She presses Enter every four seconds, as a player would to
            // close the contract's fanfare.
            if i % (4.0 / tick).round() as u32 == 0
                && (options.dialog_keys.is_none() || !link.dialog_open())
                && (options.store_keys.is_empty() || store_up == 0.0)
                && (contract_done.is_some() || !options.hud_play)
            {
                state.buttons.push("selection".into());
            }
            // `--dialog-keys`: with a dialog box of the scripts up, its keys
            // in turn, the first 3 s after it opened and each 2 s on.
            if link.dialog_open() || link.shop_open() {
                dialog_up += tick;
                let keys: Vec<&str> = options
                    .dialog_keys
                    .as_deref()
                    .map(|k| k.split(',').collect())
                    .unwrap_or_default();
                let due = ((dialog_up - 3.0) / 2.0).floor();
                if due >= 0.0 && (due as usize) == dialog_pressed && dialog_pressed < keys.len() {
                    let name = keys[dialog_pressed];
                    let b = match name {
                        "up" => Some("BUTTON_PAD1_U"),
                        "down" => Some("BUTTON_PAD1_D"),
                        "left" => Some("BUTTON_PAD1_L"),
                        "right" => Some("BUTTON_PAD1_R"),
                        "accept" => Some("BUTTON_PAD2_D"),
                        "back" => Some("BUTTON_PAD2_R"),
                        _ => None,
                    };
                    eprintln!(
                        "dialog-check: {:.0} s into the box, she presses {name}",
                        dialog_up
                    );
                    state.dialog_keys.extend(b);
                    dialog_pressed += 1;
                }
            } else if dialog_up > 0.0 {
                eprintln!("dialog-check: the box closed after {dialog_up:.1} s");
                dialog_up = 0.0;
            }
            // `--store-keys`: with the shop's store screen up, the pad's
            // keys in turn (the 360 GUI layer's codes, 16 its B), the
            // first 3 s after it came up and each 2 s on.
            if hud.game.as_ref().is_some_and(gamehud::GameHud::store_up) {
                store_up += tick;
                let due = ((store_up - 3.0) / 2.0).floor();
                if due >= 0.0
                    && (due as usize) == store_pressed
                    && let Some(&code) = options.store_keys.get(store_pressed)
                {
                    eprintln!("store-check: {store_up:.0} s into the store, the pad key {code}");
                    state.pad_keys.extend([(code, true), (code, false)]);
                    store_pressed += 1;
                }
            } else if store_up > 0.0 {
                eprintln!("store-check: the store closed after {store_up:.1} s");
                store_up = 0.0;
            }
            info.game = Some(state);
            let (w, h) = backend.size();
            let mut input = ui::headless_input(w, h, f64::from(i) * f64::from(tick));
            // And the Enter key itself, down then up, for the movie that
            // has the controls (the fanfare's Key listener).
            let every = (4.0 / tick).round() as u32;
            // Not while `--store-keys` steps the store (Enter would buy).
            let storing = !options.store_keys.is_empty() && store_up > 0.0;
            if i % every <= 1 && !storing && (contract_done.is_some() || !options.hud_play) {
                input.events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: i % every == 0,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            // At the HUD movies' own rate, not each tick (its clock is the
            // play time given, so nothing runs slow): a build each tick
            // after the first contract was the largest cost of a long
            // story run (qstory: "loop: dialog and done" 13-14 ms of a
            // 40 ms tick). Each tick still while keys are pressed.
            let keyed = i % every <= 1 || dialog_up > 0.0 || store_up > 0.0 || boxed_now;
            if late_hud_due(i, keyed) {
                let _ = hud.build(input, &info, settings);
            }
            // `--late-shots`: the scene and the HUD at those seconds after
            // each contract was done (its fanfare, the screens after).
            if let Some((done, n)) = last_done {
                let since = (i - done) as f32 * tick;
                for &s in options
                    .late_shots
                    .iter()
                    .filter(|&&s| since >= s && since - tick < s)
                {
                    render(backend, game, fov, aspect, Some(hud))?;
                    let path = out.with_file_name(format!("{stem}-c{n}-late{s}.ppm"));
                    write_ppm(backend, &path)?;
                    eprintln!("late-shot: {s} s after contract {n}: {}", path.display());
                }
            }
            // `--dialog-shots`: the box as the game's HUD draws it over the
            // scene, a second and a half after it opened.
            match link.open_dialog().filter(|_| options.dialog_shots) {
                Some(d) if !dialog_shot.contains(&d.seq) => {
                    shot_up += tick;
                    if shot_up >= 1.5 {
                        dialog_shot.push(d.seq);
                        render(backend, game, fov, aspect, Some(hud))?;
                        let path = out.with_file_name(format!("{stem}-dialog{}.ppm", d.seq));
                        write_ppm(backend, &path)?;
                        eprintln!(
                            "dialog-shot: box {} {:?} ({}) of {:?}: {}",
                            d.seq,
                            d.text,
                            d.method,
                            d.options,
                            path.display()
                        );
                    }
                }
                Some(_) => {}
                None => shot_up = 0.0,
            }
            // `--flash-shots`: each Flash movie the scripts start (the
            // shop's `store`), a second and a half in.
            let movies = match &hud.game {
                Some(g) if options.flash_shots => g.flash_movies(),
                _ => Vec::new(),
            };
            for (id, swf) in movies {
                let up = flash_seen.entry(id).or_insert(Some(0.0));
                let Some(t) = up else { continue };
                *t += tick;
                if *t >= 1.5 {
                    *up = None;
                    render(backend, game, fov, aspect, Some(hud))?;
                    let path = out.with_file_name(format!("{stem}-flash-{swf}-{id}.ppm"));
                    write_ppm(backend, &path)?;
                    eprintln!("flash-shot: {swf} (widget {id}): {}", path.display());
                }
            }
            if let Some(g) = &mut hud.game {
                for seq in g.take_callbacks() {
                    eprintln!("after contract: the HUD called back call {seq}");
                    link.hud_callback(seq);
                }
                for (seq, args) in g.take_callback_args() {
                    eprintln!("after contract: the HUD called back call {seq} with {args:?}");
                    link.hud_callback_with(seq, &args);
                }
                for (seq, picked) in g.take_choices() {
                    eprintln!("dialog-check: box {seq} closed on option {picked}");
                    link.hud_choice(seq, picked);
                }
                for (name, data) in g.take_posts() {
                    link.hud_post(&name, &numbers(&data));
                }
            }
        }
        lap.mark("loop: dialog and done");
        // `--visit-faction <abbrev>`: 30 s after the contract, she is put
        // 25 m from the nearest soldier spawn of that faction whose layer
        // is in; 15 s on, she hurts the nearest of them; who stands with
        // which side is logged every 5 s from the visit.
        if let (Some(f), Some(done)) = (options.visit_faction.as_deref(), contract_done) {
            // `Oil:watch`: she only watches, hurting nobody.
            let (f, hurts) = f.strip_suffix(":watch").map_or((f, true), |f| (f, false));
            let t = i.saturating_sub(done) as f32 * tick;
            if visit.is_none() && t >= 30.0 {
                let her = game.focus();
                // `Radio`: the nearest radio whose layer is in, 10 m off.
                let radio = f == "Radio";
                let spot = game.scene.world.as_ref().and_then(|w| {
                    if radio {
                        return w
                            .index
                            .music_sources
                            .iter()
                            .filter(|s| game.scene.people.layer_in(Some(s.layer)))
                            .min_by(|a, b| a.at.distance(her).total_cmp(&b.at.distance(her)))
                            .map(|s| (s.at, format!("radio {:#x}", s.entity)));
                    }
                    w.index
                        .spawns
                        .iter()
                        .filter(|s| game.scene.people.layer_in(s.layer) && s.ai.is_some())
                        .filter(|s| {
                            [s.template.as_deref(), Some(s.name.as_str())]
                                .into_iter()
                                .flatten()
                                .find_map(npc::faction_of)
                                == Some(f)
                        })
                        .min_by(|a, b| {
                            a.position
                                .distance(her)
                                .total_cmp(&b.position.distance(her))
                        })
                        .map(|s| (s.position, s.name.clone()))
                });
                match (spot, game.scene.player.as_mut()) {
                    (Some((at, name)), Some(p)) => {
                        let away = (her - at).with_y(0.0).normalize_or(m2_math::glam::Vec3::X);
                        let off = if radio { 10.0 } else { 25.0 };
                        p.drop_at(at + away * off);
                        eprintln!("faction-check: {f}: put {off:.0} m from {name} at {at:.1}");
                        visit = Some(0.0);
                    }
                    _ => {
                        eprintln!(
                            "faction-check: {f}: no soldier spawn of theirs in a layer that is in"
                        );
                        visit = Some(f32::INFINITY);
                    }
                }
            }
            if let Some(v) = visit.as_mut().filter(|v| v.is_finite()) {
                *v += tick;
                let her = game.focus();
                if hurts && (*v - 15.0).abs() < tick / 2.0 {
                    let near = game
                        .scene
                        .people
                        .npcs
                        .iter_mut()
                        .filter(|n| n.alive && n.faction == Some(f))
                        .min_by(|a, b| {
                            a.character
                                .position
                                .distance(her)
                                .total_cmp(&b.character.position.distance(her))
                        });
                    if let Some(n) = near {
                        n.hurt(10.0, m2_math::glam::Vec3::ZERO);
                        eprintln!(
                            "faction-check: she hurts one of them at {:.1}",
                            n.character.position
                        );
                    }
                }
                if ((*v / 5.0).fract() * 5.0) < tick && *v < 45.0 {
                    let near: Vec<&npc::Npc> = game
                        .scene
                        .people
                        .npcs
                        .iter()
                        .filter(|n| {
                            n.alive
                                && n.faction == Some(f)
                                && n.character.position.distance(her) < 120.0
                        })
                        .collect();
                    eprintln!(
                        "faction-check: {:.0} s: {} of {f} within 120 m, {} fighting her, {} on alert; pursuit {:?}; hostile {:?}",
                        *v,
                        near.len(),
                        near.iter().filter(|n| n.soldier).count(),
                        near.iter().filter(|n| n.alert).count(),
                        game.scene.people.pursuit,
                        game.scene.people.hostile
                    );
                }
                // And a picture with the game's HUD (its faction meters)
                // 40 s on.
                if (*v - 40.0).abs() < tick / 2.0
                    && let Some((hud, _)) = late_hud.as_mut()
                {
                    render(backend, game, fov, aspect, Some(hud))?;
                    write_ppm(backend, &picture("faction40".into()))?;
                }
            }
        }
        // `--medevac <s>`: that long after the contract, the pause menu's
        // Medevac as confirmed, if the scripts let her have it then.
        if let (Some(at), Some(done)) = (options.medevac, contract_done)
            && !medevac_done
            && i.saturating_sub(done) as f32 * tick >= at
        {
            medevac_done = true;
            let state = link.medevac_state();
            eprintln!(
                "medevac-check: at {:.1} the scripts answer {state:?} (can, cost); cash {:.0}",
                game.focus(),
                link.view().cash.unwrap_or(0.0)
            );
            if state.is_some_and(|(can, _)| can) {
                link.medevac();
                medevac_from = Some((0.0, game.focus()));
            }
        }
        if let Some((t, from)) = &mut medevac_from {
            *t += tick;
            for after in [1.0f32, 10.0, 30.0] {
                if (*t - after).abs() < tick / 2.0 {
                    eprintln!(
                        "medevac-check: {after:.0} s after (from {from:.1}) she is at {:.1}, cash {:.0}",
                        game.focus(),
                        link.view().cash.unwrap_or(0.0)
                    );
                }
            }
        }
        lap.mark("loop: visits and medevac");
        // After the contract (--after-contract), where she is every five
        // seconds.
        if contract_done.is_some() && i % (5.0 / tick).round() as u32 == 0 {
            let view = link.view();
            eprintln!(
                "after contract: {:.0} s, she is at {:.1}, health {:.0}, objectives {:?}",
                i as f32 * tick,
                game.focus(),
                game.combat.hp,
                view.objectives
            );
            eprintln!(
                "after contract tally {:.0} s: {}; {}; {}",
                i as f32 * tick,
                game.combat.tally.line(game.combat.fired.total()),
                game.scene.people.idle.line(),
                game.scene.people.fight_summary()
            );
            eprintln!(
                "after contract checks {:.0} s: {}",
                i as f32 * tick,
                game.scene.people.checks.line()
            );
        }
        // And the strike is pictured 2 s and 6 s after its first ordnance
        // goes off (`-strike`, `-strike-late`).
        if !options.support.is_empty() {
            let strikes = &game.scene.strikes;
            if strikes.went_off > 0 && strike_seen.is_none() {
                strike_seen = Some(i);
                eprintln!(
                    "support: first ordnance went off at {:.1}, {:.1} s in",
                    strikes.first.unwrap_or_default(),
                    i as f32 * tick
                );
            }
            for (after, name) in [(2.0, "strike"), (6.0, "strike-late")] {
                if strike_seen.is_some_and(|s| i == s + (after / tick) as u32) {
                    let path = picture(name.into());
                    hud_picture(backend, game, &link, fov, aspect, &path)?;
                    eprintln!(
                        "support: pictured her view {after} s after the first blast ({} gone off), health {:.0}: {}",
                        game.scene.strikes.went_off,
                        game.combat.hp,
                        path.display()
                    );
                }
            }
        }
        if auto.is_some() {
            let shown = link.tutorial();
            if shown != tutorial_shown {
                eprintln!(
                    "autoplay: the tutorial box reads {shown:?} at {:.1} s",
                    i as f32 * tick
                );
                tutorial_shown = shown;
            }
        }
        let (focus, held) = (game.focus(), game.combat.held_sound_set());
        let combat = &game.combat;
        let cues = played_cues.take().unwrap_or_else(|| {
            game.scene
                .take_cues(focus, CUE_REACH, held, |t| combat.gun_sound_set(t))
        });
        for c in cues {
            let e = heard.entry((c.category, c.name)).or_default();
            if c.hers {
                e.0 += 1;
            } else {
                e.1 += 1;
            }
        }
        // Lost (round 88 went on 40 minutes at NaN): nothing more to see.
        if auto.is_some() && !game.focus().is_finite() {
            eprintln!(
                "autoplay: her position is not a number after {:.1} s of play: stopping",
                i as f32 * tick
            );
            break;
        }
        lap.mark("loop: after the scripts");
        if i % every == 0 {
            render(backend, game, fov, aspect, None)?;
        }
        lap.mark("loop: frame");
        // Each minute of play, where the wall clock went (`pace: autoplay`):
        // the play it got through for each second, and the parts of a tick
        // ([`spans`]: the game's steps, the scripts, and the frames drawn
        // every `every` ticks) in milliseconds a tick, longest first.
        let ticks_a_minute = (60.0 / tick).round() as u32;
        if i > 0 && i % ticks_a_minute == 0 {
            let wall = pace_since.elapsed().as_secs_f32();
            let spent = spans::take();
            // The autoplay's own share (its reads of the game and its
            // choices), which a player doesn't pay: the game alone is the
            // rest ([`AUTOPLAY_LAP`]).
            let autoplay_ms = spent
                .iter()
                .find(|(n, _)| *n == AUTOPLAY_LAP)
                .map_or(0.0, |(_, t)| t.as_secs_f32() * 1000.0)
                / ticks_a_minute as f32;
            let tick_ms = wall * 1000.0 / ticks_a_minute as f32;
            eprintln!(
                "pace: autoplay {:.0} s of play: {:.2} s of play a second, {:.1} ms a tick, {} people, {} vehicles ({} placed), game alone {:.1} ms a tick, autoplay {:.1} ms a tick; ms a tick: {}",
                i as f32 * tick,
                60.0 / wall.max(1e-3),
                tick_ms,
                game.scene.people.npcs.len(),
                vehicles_there(&game.scene.vehicles),
                game.scene
                    .vehicles
                    .iter()
                    .filter(|v| v.id.is_some())
                    .count(),
                (tick_ms - autoplay_ms).max(0.0),
                autoplay_ms,
                spans::describe(&spent, ticks_a_minute as f32, 40)
            );
            eprintln!("{}", vehicle_kinds(&game.scene.vehicles));
            // What the physics holds (`physics census:`): the dead bodies
            // still awake were most of a crowded tick (GurCon005).
            if let Some(w) = game.scene.world.as_ref() {
                let npcs = &game.scene.people.npcs;
                eprintln!(
                    "physics census: {} alive of {} people, {} dead bodies cleared; {}",
                    npcs.iter().filter(|n| n.alive).count(),
                    npcs.len(),
                    game.scene.people.corpses_cleared,
                    w.physics.census()
                );
                // The disposer's pools (`loose held:`): at most 172 loose
                // objects about, as on the 360 ([`m2_engine::disposer`]).
                let (pools, refused) = game.scene.props.disposer_pools();
                let held: usize = pools.iter().sum();
                let most = m2_engine::disposer::MOST_HELD;
                eprintln!(
                    "loose held: {held} of at most {most} (pools {pools:?}), {refused} refused"
                );
                // The game check's verdict, once ten minutes are played.
                let played = i as f32 * tick;
                if (played / 60.0).round() as u32 == 10 {
                    let verdict = if held <= most { "PASS" } else { "FAIL" };
                    eprintln!(
                        "loose-check: {verdict} after {played:.0} s: {held} loose held of at most {most}, \
                         {} blasts threw, {refused} refused",
                        game.scene.props.blast_thrown_count()
                    );
                }
            }
            pace_since = Instant::now();
        }
        if auto.is_some() {
            for (copter, at, to) in game.scene.flights.hovering() {
                if pictured.insert(copter) {
                    let n = pictured.len();
                    let look = (at + to) * 0.5;
                    let path = picture(format!("delivery{n}"));
                    let eye = delivery_picture(backend, game, fov, aspect, to, look, None, &path)?;
                    let vehicles = &game.scene.vehicles;
                    for (l, hangs, found) in game.scene.flights.hung_from(copter, vehicles) {
                        match found.map(|i| &vehicles[i]) {
                            Some(v) => eprintln!(
                                "delivery picture: {} ({:#x}) hangs at {hangs:.1}, {:.1} m from the eye, \
                                 its box {:.2}..{:.2}{}",
                                v.spec.label,
                                l.guid,
                                hangs.distance(eye),
                                v.model.bounds.0,
                                v.model.bounds.1,
                                if v.id.is_some() { ", also in play" } else { "" }
                            ),
                            None if l.model.is_some() => eprintln!(
                                "delivery picture: crate {:#x} hangs at {hangs:.1}",
                                l.guid
                            ),
                            None => eprintln!(
                                "delivery picture: vehicle {:#x} hangs at {hangs:.1} but has not loaded: not drawn",
                                l.guid
                            ),
                        }
                    }
                    // Hovering, letting go and four seconds' fall and
                    // settling.
                    down.push((i + (6.0 / tick) as u32, n, eye, to));
                }
            }
            let due: Vec<_> = down.iter().filter(|d| d.0 <= i).copied().collect();
            down.retain(|d| d.0 > i);
            for (_, n, eye, to) in due {
                let path = picture(format!("delivery{n}-down"));
                let look = to + m2_math::glam::Vec3::Y;
                delivery_picture(backend, game, fov, aspect, to, look, Some(eye), &path)?;
            }
            let in_boat = game
                .scene
                .player
                .as_ref()
                .and_then(|p| p.driving)
                .and_then(|v| game.scene.vehicles.get(v))
                .is_some_and(|v| v.spec.is_boat());
            if in_boat {
                let since = *seated.get_or_insert(i);
                let planing = game.driving().is_some_and(|(_, s)| s >= PLANE_SPEED);
                if boat_shot.is_none() && (planing || i >= since + (20.0 / tick) as u32) {
                    boat_shot = Some(i);
                }
            } else if seated.is_some() {
                ashore_shot.get_or_insert(i + (3.0 / tick) as u32);
            }
            // Not what the layers place: hundreds stand from the start.
            for p in game.scene.flights.pickups() {
                if !game.placed.is_pickup(p.from) && opened.insert(p.key()) {
                    // Two seconds on, when the soldier who left it has
                    // fallen.
                    pickup_shots.push((i + (2.0 / tick) as u32, p.key(), opened.len()));
                }
            }
            let due: Vec<((u32, u32), usize)> = pickup_shots
                .iter()
                .filter(|s| s.0 == i)
                .map(|s| (s.1, s.2))
                .collect();
            for (key, n) in due {
                let lying = game
                    .scene
                    .flights
                    .pickups()
                    .iter()
                    .find(|p| p.key() == key)
                    .copied();
                let Some(p) = lying else {
                    eprintln!(
                        "pickup picture: the {:#x} the crate {:#x} left was taken first",
                        key.1, key.0
                    );
                    continue;
                };
                let away = (p.at - game.focus())
                    .with_y(0.0)
                    .try_normalize()
                    .unwrap_or(m2_math::glam::Vec3::X);
                // Steeply from above, so that a body by it doesn't hide it.
                let eye = p.at + away * 1.5 + m2_math::glam::Vec3::Y * 3.5;
                delivery_picture(
                    backend,
                    game,
                    fov,
                    aspect,
                    p.at,
                    p.at,
                    Some(eye),
                    &picture(format!("pickup{n}")),
                )?;
                eprintln!(
                    "pickup picture: {:#x} lies at {:.1}, its model {}",
                    p.what.template,
                    p.at,
                    match p.what.model {
                        Some(m) if game.scene.flights.has_model(m) => format!("{m:08x} drawn"),
                        Some(m) => format!("{m:08x} not loaded: not drawn"),
                        None => "none".into(),
                    }
                );
            }
            // Sleeping vehicles woken as she nears (`-wakeN`, the first
            // VEHICLE_WAKE_SHOTS, a second after each comes back, from 12 m
            // off): whether each is drawn whole again, and how long its
            // model took.
            for (v, took) in game.scene.take_woken() {
                let at = game.scene.vehicles.get(v).and_then(|veh| match veh.id {
                    Some(id) => (game.scene.world.as_ref())
                        .and_then(|w| w.physics.vehicle_transform(id))
                        .map(|m| m.w_axis.truncate()),
                    None => veh.spot.map(|(_, at, _)| at),
                });
                let Some(at) = at else { continue };
                woken += 1;
                let away = (at - game.focus()).with_y(0.0).length();
                eprintln!(
                    "vehicle woke: {} ({v}) {away:.0} m from her, model back in {took:.2} s",
                    game.scene.vehicles[v].spec.label
                );
                if woken <= VEHICLE_WAKE_SHOTS {
                    wake_shots.push((i + (1.0 / tick) as u32, v, woken));
                }
            }
            for (_, v, n) in wake_shots
                .iter()
                .filter(|s| s.0 == i)
                .copied()
                .collect::<Vec<_>>()
            {
                let veh = &game.scene.vehicles[v];
                let at = match veh.id {
                    Some(id) => (game.scene.world.as_ref())
                        .and_then(|w| w.physics.vehicle_transform(id))
                        .map(|m| m.w_axis.truncate()),
                    None => veh.spot.map(|(_, at, _)| at),
                };
                let Some(at) = at else { continue };
                let (label, asleep) = (veh.spec.label.clone(), veh.model.is_unloaded());
                // From 12 m off on her side and 4 m up, kept 2 m over the
                // ground, so a hill between doesn't fill the picture.
                let toward = (game.focus() - at)
                    .with_y(0.0)
                    .try_normalize()
                    .unwrap_or(m2_math::glam::Vec3::X);
                let mut eye = at + toward * 12.0 + m2_math::glam::Vec3::Y * 4.0;
                if let Some(world) = &game.scene.world {
                    let top = eye + m2_math::glam::Vec3::Y * 300.0;
                    if let Some((t, _)) =
                        world
                            .physics
                            .cast_ray(top, m2_math::glam::Vec3::NEG_Y, 600.0)
                    {
                        eye.y = eye.y.max(top.y - t + 2.0);
                    }
                }
                let look = at + m2_math::glam::Vec3::Y * 1.0;
                delivery_picture(
                    backend,
                    game,
                    fov,
                    aspect,
                    at,
                    look,
                    Some(eye),
                    &picture(format!("wake{n}")),
                )?;
                eprintln!(
                    "wake picture {n}: {label} at {at:.0}, {}",
                    if asleep {
                        "asleep again: not drawn"
                    } else {
                        "drawn"
                    }
                );
            }
            let timing = matches!(game.support.phase, support::Phase::Timing { .. });
            if timing && !wheel_up {
                satellite_shots += 1;
                let path = picture(format!("satellite{satellite_shots}"));
                hud_picture(backend, game, &link, fov, aspect, &path)?;
                eprintln!(
                    "autoplay: pictured the satellite's view over {:.1} from her at {:.1}: {}",
                    game.support.looking().unwrap_or_default(),
                    game.focus(),
                    path.display()
                );
            }
            wheel_up = timing;
            if game.support.pda && !pda_up {
                pda_shots += 1;
                let path = picture(format!("pda{pda_shots}"));
                hud_picture(backend, game, &link, fov, aspect, &path)?;
                eprintln!(
                    "autoplay: pictured her PDA open, the tutorial line {:?}: {}",
                    link.view().tutorial,
                    path.display()
                );
            }
            pda_up = game.support.pda;
            if let Some(at) = game.support.landed.iter().find_map(|l| match l {
                support::Impact::Bomb(at) => Some(*at),
                _ => None,
            }) {
                bombs += 1;
                for after in [2, 8] {
                    bomb_shots.push((i + (after as f32 / tick) as u32, bombs, after, at));
                }
            }
            let due: Vec<(usize, u32, m2_math::glam::Vec2)> = bomb_shots
                .iter()
                .filter(|s| s.0 == i)
                .map(|s| (s.1, s.2, s.3))
                .collect();
            for (n, after, at) in due {
                let late = if after > 2 { "-late" } else { "" };
                let path = picture(format!("bomb{n}{late}"));
                hud_picture(backend, game, &link, fov, aspect, &path)?;
                eprintln!(
                    "autoplay: pictured her view {after} s after bomb {n}, from {:.1}, health {:.0}: {}",
                    game.focus(),
                    game.combat.hp,
                    path.display()
                );
                describe_bombed(game, at, fov, aspect);
            }
            for (due, name) in [(boat_shot, "boat"), (ashore_shot, "ashore")] {
                if due == Some(i) {
                    render(backend, game, fov, aspect, None)?;
                    write_ppm(backend, &picture(name.into()))?;
                    match game.driving() {
                        Some((_, speed)) => eprintln!(
                            "autoplay: pictured {name} at {:.1} going {speed:.1} m/s, {:.1} s after she was seated",
                            game.focus(),
                            (i - seated.unwrap_or(i)) as f32 * tick
                        ),
                        None => eprintln!("autoplay: pictured {name} at {:.1}", game.focus()),
                    }
                }
            }
        }
        // The scripts' Lua memory every five minutes of play, so a long run
        // shows whether it grows.
        if i > 0
            && i % (LUA_LOG_EVERY / tick).round().max(1.0) as u32 == 0
            && let Some(kb) = link.lua_kb()
        {
            eprintln!("lua: {kb} KB after {:.0} s of play", i as f32 * tick);
        }
        if auto.is_some() && link.contracts_completed() > contracts_seen {
            contracts_seen = link.contracts_completed();
            eprintln!(
                "autoplay: contract {contracts_seen} completed after {:.1} s of play ({:.0} s here){}",
                i as f32 * tick,
                played.elapsed().as_secs_f32(),
                link.lua_kb()
                    .map(|kb| format!("; lua {kb} KB"))
                    .unwrap_or_default()
            );
            contract_done.get_or_insert(i);
            last_done = Some((i, contracts_seen));
            // She stops playing once the last asked for is done; the
            // scripts go on (--after-contract).
            if contracts_seen >= options.contracts.max(1) {
                play_done = Some(i);
            }
        }
        // A contract failed (the scripts' `Pg.ContractCancelled`): its
        // fanfare waits for her answer, and with no game HUD here nothing
        // answers it. 3 s on she takes Retry ([`retry_or_continue`]: the
        // scripts load the retry save taken as the contract started,
        // `Pg.LoadGame("retry")`, and it starts again), or Continue (the
        // contract is cancelled and goes back on offer, and she goes to
        // take it again as a player would). Her deaths get fewer Retries
        // than the scripts' own cancels, and once her tries are up she
        // stops there ([`AUTOPLAY_DEATH_TRIES`]) rather than take the
        // contract again from its offer.
        if auto.is_some() && link.contracts_cancelled() > cancels_seen {
            cancels_seen = link.contracts_cancelled();
            failed_contract = on_contract.as_ref().map(|(c, _)| c.clone());
            let died = link.cancelled_by_death() > death_cancels;
            death_cancels = link.cancelled_by_death();
            if died {
                cancel_deaths = Some(death_tries.end_one(failed_contract.as_deref()));
            } else if continue_due.is_none() {
                // One more cancel before she has answered a death's leaves
                // it a death's.
                cancel_deaths = None;
            }
            continue_due = Some(i + (3.0 / tick).round() as u32);
            eprintln!(
                "autoplay: contract cancelled ({cancels_seen} so far) after {:.1} s of play{}",
                i as f32 * tick,
                if died {
                    ": by her death"
                } else {
                    ": by the scripts, not her death"
                }
            );
        }
        if auto.is_some()
            && continue_due.is_some_and(|d| i >= d)
            && let Some(seq) = link.waiting_fanfare()
        {
            continue_due = None;
            let allowed = link.fanfare_allows_retry(seq);
            if retry_or_continue(link.has_retry(), allowed, retries, cancel_deaths) {
                retries += 1;
                eprintln!(
                    "autoplay: she takes Retry on the failed contract's fanfare (HUD call {seq}, retry {retries})"
                );
                link.answer_fanfare(seq, true);
                retried_at = Some(i);
            } else {
                eprintln!(
                    "autoplay: she takes Continue on the failed contract's fanfare (HUD call {seq}){}",
                    if allowed {
                        ""
                    } else {
                        ": it offers no Retry (a wager)"
                    }
                );
                link.answer_fanfare(seq, false);
                // m2-nightly reads this line (`stopped_by`, its tries.rs).
                if out_of_tries(cancel_deaths) && play_done.is_none() {
                    eprintln!(
                        "autoplay: out of tries: her deaths ended {AUTOPLAY_DEATH_TRIES} tries at the contract, she stops after {:.1} s of play",
                        i as f32 * tick
                    );
                    play_done = Some(i);
                }
            }
        }
        // A timed fanfare the scripts wait on (an outpost contact's
        // business card before her first briefing there) and no game HUD
        // to show it: called back once it would have been shown its time,
        // as the HUD does (the sweep's GurCon003 and PirCon004 stood in
        // their outposts for good).
        if auto.is_some() && late_hud.is_none() {
            for (seq, shown) in link.timed_fanfares() {
                let since = *timed_seen.entry(seq).or_insert(i);
                if (i - since) as f32 * tick >= shown {
                    eprintln!(
                        "autoplay: the timed fanfare of HUD call {seq} shown its {shown} s, called back (no game HUD)"
                    );
                    link.hud_callback(seq);
                }
            }
        }
        // The job she was skipped to, done (a set job or a collection
        // completed, a standing bounty paid): she stops as for a contract.
        if auto.is_some()
            && play_done.is_none()
            && let Some(job) = link.job().filter(|j| j.finished())
        {
            eprintln!(
                "autoplay: job {} done after {:.1} s of play ({:.0} s here): {} counted{}, cash {:.0}",
                job.id,
                i as f32 * tick,
                played.elapsed().as_secs_f32(),
                job.view.counted,
                if job.view.completed {
                    ", completed"
                } else {
                    ""
                },
                link.resources().unwrap_or_default().0
            );
            play_done = Some(i);
        }
        if play_done.is_some_and(|d| i >= d + (options.after_contract / tick).round() as u32) {
            break;
        }
    }
    if let Some(c) = &pickup_check {
        c.finish(game);
    }
    if let Some(line) = support_press.as_mut().and_then(|p| p.finish()) {
        eprintln!("{line}");
    }
    if options.spawn_check {
        eprintln!("{} (run's end)", npc::spawn_check_line());
    }
    if let Some(sc) = &shop_check {
        for line in sc.summary() {
            eprintln!("{line}");
        }
        let (cash, fuel) = link.resources().unwrap_or_default();
        eprintln!("shop-check: she ends with cash {cash:.0}, fuel {fuel:.0}");
    }
    if auto.is_some() {
        let mut sounds = sound::ClipSounds::load(install);
        let rows: Vec<String> = heard
            .iter()
            .map(|((category, name), (hers, others))| {
                format!(
                    "{category}/{name} {hers}+{others} ({} sounds)",
                    sounds.sounds(name).len()
                )
            })
            .collect();
        eprintln!(
            "clip cues met (hers+others'; the sounds they play of {}): {}",
            sounds.len(),
            rows.join(", ")
        );
    }
    (link.fling_check.iter_mut()).for_each(mission::FlingCheck::finish);
    // A `--part-destroy-check` that never passed or failed fails here,
    // naming the step it was waiting on.
    if let Some(c) = link.part_destroy_check.as_mut() {
        c.finish();
    }
    if let Some(c) = link.sat_blip_check.as_mut() {
        c.finish();
    }
    if let Some(c) = link.spawn_height_check.as_mut() {
        c.finish();
    }
    if auto.is_some() {
        link.log_recruits("at the end");
    }
    if let Some(a) = &auto {
        eprintln!(
            "autoplay: {}{}",
            a.summary(),
            if link.completed() {
                ""
            } else {
                "; the contract was not completed"
            }
        );
        look_at_story_character(game);
    }
    while let Some(world) = &game.scene.world {
        let waiting = game.scene.player.as_ref().is_some_and(|p| !p.landed);
        if (world.stats().pending == 0 && !waiting) || started.elapsed() > Duration::from_secs(400)
        {
            break;
        }
        game.step(Intent::default(), tick);
        link.tick(game, tick);
        game.dress(backend);
        render(backend, game, fov, aspect, None)?;
    }
    let view = link.view();
    eprintln!(
        "mission: player at {:.1}; objectives {:?}; {} markers; message {:?}; status {:?}",
        game.focus(),
        view.objectives,
        view.markers.len(),
        view.message,
        view.status
    );
    for (label, at) in mission::MissionLink::vehicles(game) {
        match at {
            Some(at) => eprintln!("mission vehicle {label} at {at:.1}"),
            None => eprintln!("mission vehicle {label} not placed"),
        }
    }
    for line in link.report(game) {
        eprintln!("mission: {line}");
    }
    Ok(link)
}

/// Turns the camera onto the nearest story character within 40 m (the
/// last picture shows them), saying whether anything stands between.
fn look_at_story_character(game: &mut Game) {
    let here = game.focus();
    let people = &game.scene.people;
    let Some((name, chest)) = people
        .npcs
        .iter()
        .filter(|n| n.held)
        .map(|n| (people.kinds[n.kind].role.clone(), n.chest()))
        .filter(|(_, c)| c.distance(here) < 40.0)
        .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)))
    else {
        eprintln!("autoplay: no story character within 40 m");
        return;
    };
    aim_at(game, chest);
    let (Some(world), Some(p)) = (&game.scene.world, &game.scene.player) else {
        return;
    };
    let eye = p.eye();
    let to = chest - eye;
    let between = world
        .physics
        .cast_ray_keyed(eye, to, to.length())
        .map(|(d, _, key)| format!("{} at {d:.1} m", static_name(world, key)));
    eprintln!(
        "autoplay: looking at {name} at {chest:.1}, {:.1} m from the camera; in the way: {}",
        to.length(),
        between.as_deref().unwrap_or("nothing")
    );
}

/// Waits for the parked vehicles, gets in the nearest and drives it
/// forward for four seconds (backing out first if it is parked close
/// behind something, and steering round what it meets), printing how it
/// went.
/// How `--knock-nearest` deals with the one it picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KnockHow {
    /// She bashes them.
    Bash,
    /// A car that is not there runs into them.
    Ram,
    /// Knocked down at once, unhurt.
    Knock,
    /// A light direct hit from her.
    Hit,
}

/// `--knock-nearest` with `r`, `k` or `s`: what is done to person `k`
/// (a bash is her own, by the trigger).
fn knock_other(game: &mut Game, k: usize, how: KnockHow) {
    use m2_math::glam::Vec3;
    match how {
        KnockHow::Bash => {}
        KnockHow::Ram => knock_ram(game, k),
        KnockHow::Knock => {
            let seconds = m2_engine::melee::knockdown_seconds(
                m2_engine::melee::KNOCKDOWN_SECONDS,
                false,
                0.5,
            );
            eprintln!("knock-check: person {k} knocked down for {seconds:.1} s, unhurt");
            game.scene.people.npcs[k].knock_down_for(seconds, Vec3::ZERO);
        }
        KnockHow::Hit => {
            let her = game.scene.player.as_ref().map(|p| p.character.position);
            let n = &mut game.scene.people.npcs[k];
            let chest = n.chest();
            let way = her.map_or(Vec3::X, |h| (chest - h - Vec3::Y).normalize_or(Vec3::X));
            n.last_hit = Some((chest, way));
            let killed = n.hurt(1.0, way * 0.2);
            eprintln!(
                "knock-check: person {k} hit lightly from her (health {:.0}, killed {killed})",
                n.hp
            );
        }
    }
}

/// `--knock-nearest`: puts her 1.2 m from the nearest soldier on their
/// feet (the nearest person if there is no soldier), facing them. Their
/// index into the people, if anyone is about. A knockdown of her own
/// (`k`) takes the nearest person of any kind: the nearest soldier may
/// be hundreds of metres off in a fight, where the one knocked down was
/// shot dead lying there before he could get up (#1314's first check).
fn knock_pick(game: &mut Game, how: KnockHow) -> Option<usize> {
    let her = game.scene.player.as_ref()?.character.position;
    let up = |n: &npc::Npc| n.alive && n.landed && !n.held && n.down.is_none();
    let any_soldier =
        how != KnockHow::Knock && game.scene.people.npcs.iter().any(|n| up(n) && n.soldier);
    let (k, there) = game
        .scene
        .people
        .npcs
        .iter()
        .enumerate()
        .filter(|(_, n)| up(n) && (n.soldier || !any_soldier))
        .map(|(k, n)| (k, n.character.position))
        .min_by(|a, b| a.1.distance(her).total_cmp(&b.1.distance(her)))
        .or_else(|| {
            eprintln!("knock-check: nobody on their feet in play to knock down");
            None
        })?;
    let back = (her - there)
        .with_y(0.0)
        .normalize_or(m2_math::glam::Vec3::X);
    let p = game.scene.player.as_mut()?;
    p.drop_at(there + back * 1.2);
    p.facing = (-back.x).atan2(-back.z);
    p.yaw = p.facing;
    let n = &game.scene.people.npcs[k];
    eprintln!(
        "knock-check: person {k} ({:08x}, {}) at {there:.1}, {:.0} m off; she is put 1.2 m from them",
        n.spawn.unwrap_or(0),
        if n.soldier { "soldier" } else { "civilian" },
        there.distance(her)
    );
    Some(k)
}

/// `--knock-nearest <s>r`: person `k` is run into by a car that is not
/// there, coming from behind her at 6 m/s (1.5 t, a box 2 m wide and
/// 4 m long), as [`npc::People::traffic`] takes a vehicle's ram.
fn knock_ram(game: &mut Game, k: usize) {
    use m2_math::glam::{Mat4, Quat, Vec3};
    let Some(n) = game.scene.people.npcs.get(k) else {
        return;
    };
    let there = n.character.position;
    let her = game
        .scene
        .player
        .as_ref()
        .map_or(there - Vec3::Z, |p| p.character.position);
    let way = (there - her).with_y(0.0).normalize_or(Vec3::Z);
    let at = Mat4::from_rotation_translation(
        Quat::from_rotation_y(way.x.atan2(way.z)),
        there - way * 1.0,
    );
    let hp = n.hp;
    let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
    let killed = game.scene.people.traffic(
        &[(at, way * 6.0, bounds, 1500.0)],
        game.combat.damage_table.as_ref(),
    );
    let n = &game.scene.people.npcs[k];
    eprintln!(
        "knock-check: person {k} run into at 6 m/s: health {hp:.0} to {:.0}, {}, killed {killed}",
        n.hp,
        n.human_state()
    );
}

/// `--knock-nearest`: what person `k` is doing, `second` seconds in.
fn knock_log(game: &Game, k: usize, second: usize) {
    let Some(n) = game.scene.people.npcs.get(k) else {
        return;
    };
    let her = game
        .scene
        .player
        .as_ref()
        .map_or(n.character.position, |p| p.character.position);
    let limp = n
        .ragdoll
        .and_then(|d| game.scene.world.as_ref()?.physics.ragdoll_nodes(d))
        .and_then(|nodes| nodes.first().map(|m| m.w_axis.truncate()));
    eprintln!(
        "knock-check: {second} s: person {k} {}, {}, health {:.0}, at {:.1} ({:.1} m from her), clip {:08x}, limp body {}",
        if n.alive { "alive" } else { "dead" },
        n.human_state(),
        n.hp,
        n.character.position,
        n.character.position.distance(her),
        n.rig
            .animator
            .current()
            .map_or(0, |(c, _)| n.rig.clips[c].hash),
        limp.map_or("none".to_owned(), |p| format!("at {p:.1}")),
    );
    if !n.alive {
        eprintln!("knock-check: the one knocked down is dead");
    }
}

/// `--use-nearest`: the nearest usable thing calls the person nearest
/// it over. That person's index into the people, if it took.
fn use_pick(game: &mut Game) -> Option<usize> {
    let her = game.scene.player.as_ref()?.character.position;
    let world = game.scene.world.as_ref()?;
    game.social
        .force_call(
            &world.index,
            &world.destroyed,
            game.scene.source.as_mut(),
            &mut game.scene.people,
            her,
        )
        .map(|(_, who)| who)
}

/// `--face-test`: at tick `at` the nearest person to her and she start
/// saying a line; 3 s on they stop and the person shows `Angry`; every
/// tenth of a second for 8 s both faces' weights are logged.
fn face_test_step(game: &mut Game, who: &mut Option<usize>, i: usize, at: usize) {
    use m2_engine::face_expression::{ANGRY, BLINK, FLAP};
    if i == at {
        let her = game.scene.player.as_ref().map(|p| p.character.position);
        *who = her.and_then(|h| {
            game.scene
                .people
                .npcs
                .iter()
                .enumerate()
                .filter(|(_, n)| n.alive && n.landed)
                .min_by(|a, b| {
                    a.1.character
                        .position
                        .distance(h)
                        .total_cmp(&b.1.character.position.distance(h))
                })
                .map(|(k, _)| k)
        });
        match *who {
            Some(k) => eprintln!(
                "face-check: person {k} ({:08x}) and she start speaking",
                game.scene.people.npcs[k].spawn.unwrap_or(0)
            ),
            None => eprintln!("face-check: nobody in play; only her face"),
        }
        if let Some(k) = *who {
            game.scene.people.npcs[k].speak(true);
        }
        if let Some(p) = game.scene.player.as_mut() {
            p.speak(true);
        }
    }
    if i == at + 180 {
        if let Some(k) = *who {
            let n = &mut game.scene.people.npcs[k];
            n.speak(false);
            n.show(ANGRY, m2_engine::face_expression::ANGRY_SECONDS);
        }
        if let Some(p) = game.scene.player.as_mut() {
            p.speak(false);
        }
        eprintln!("face-check: they stop speaking; the person shows Angry");
    }
    if i >= at && i < at + 480 && (i - at).is_multiple_of(6) {
        let t = (i - at) as f32 / 60.0;
        let w = |f: &m2_engine::face_expression::Face| {
            format!(
                "blink {:.2} flap {:.2} angry {:.2}",
                f.weight(BLINK),
                f.weight(FLAP),
                f.weight(ANGRY)
            )
        };
        let theirs = who
            .and_then(|k| game.scene.people.npcs.get(k))
            .map_or("-".to_owned(), |n| w(&n.face));
        let hers = game
            .scene
            .player
            .as_ref()
            .map_or("-".to_owned(), |p| w(&p.face));
        eprintln!("face-check: {t:.1} s: person {theirs}; she {hers}");
    }
}

/// `--people-watch`: how many people are in play by what they are
/// doing, and the nearest five to her, `second` seconds in.
fn people_watch(game: &Game, second: usize) {
    let Some(her) = game.scene.player.as_ref().map(|p| p.character.position) else {
        return;
    };
    let mut counts: Vec<(&str, usize)> = Vec::new();
    let mut near: Vec<(f32, usize)> = Vec::new();
    for (k, n) in game.scene.people.npcs.iter().enumerate() {
        if !n.alive || !n.landed {
            continue;
        }
        let state = n.human_state();
        match counts.iter_mut().find(|c| c.0 == state) {
            Some(c) => c.1 += 1,
            None => counts.push((state, 1)),
        }
        near.push((n.character.position.distance(her), k));
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let counts: Vec<String> = counts.iter().map(|(s, n)| format!("{n} {s}")).collect();
    let near: Vec<String> = near
        .iter()
        .take(5)
        .map(|&(d, k)| {
            let n = &game.scene.people.npcs[k];
            use m2_engine::face_expression::{ANGRY, BLINK, FLAP};
            format!(
                "{k}: {}{} {:08x} {d:.0} m, face blink {:.2} flap {:.2} angry {:.2}",
                n.human_state(),
                if n.seated_at_use() {
                    " seated"
                } else if n.using().is_some() {
                    " to-seat"
                } else {
                    ""
                },
                n.rig
                    .animator
                    .current()
                    .map_or(0, |(c, _)| n.rig.clips[c].hash),
                n.face.weight(BLINK),
                n.face.weight(FLAP),
                n.face.weight(ANGRY),
            )
        })
        .collect();
    eprintln!(
        "people-watch: {second} s: {}; nearest {}",
        counts.join(", "),
        near.join("; ")
    );
}

/// One step of the game with autoplay's keys: whether its use press is left
/// to start a hijack with. A press goes to one thing: with the support menu
/// or view up as it came, it is theirs ([`support::Support::keeps_keys`]),
/// though it shut them. (OilCon052 on the 12-28 nightly: the press that
/// called the soldiers in also started an M113's hijack.) Aboard a vehicle
/// it gets her out, no more.
fn step_leaving_use(game: &mut Game, intent: Intent, tick: f32) -> bool {
    let aboard = (game.scene.player.as_ref()).is_some_and(|p| p.driving.is_some());
    let taken = aboard || game.support.keeps_keys();
    game.step(intent, tick);
    intent.use_pressed && !taken && !game.support.keeps_keys()
}

/// `--menu-use-check` (it turns on `--drive`): beside a hijackable vehicle
/// with her support menu open she presses the use key, as a player does;
/// then the same with it shut. `PASS` when the first press takes the
/// menu's item and starts no hijack and the second starts it; else
/// `FAIL`. Before (2026-12-17) the first started the hijack.
fn menu_use_check(
    backend: &mut WgpuBackend,
    game: &mut Game,
    install: &Install,
    options: &Options,
    tick: f32,
) -> anyhow::Result<()> {
    let mut hijacks = hijack::Hijacks::start(install, options.hijack_crew.clone());
    let mut input = Input::default();
    let config = Config::default();
    let waited = Instant::now();
    while hijacks.loading() && waited.elapsed() < Duration::from_secs(120) {
        hijacks.tick(game, &mut input, tick);
        game.step(Intent::default(), tick);
    }
    let beside = hijack::beside(game, &mut hijacks, options.vehicle.as_deref());
    let mut steps = |game: &mut Game, hijacks: &mut hijack::Hijacks, keys: &[Action], n: u32| {
        for &k in keys {
            input.button(k, true);
            input.button(k, false);
        }
        for _ in 0..n {
            hijacks.tick(game, &mut input, tick);
            game.tick(&mut input, &config.camera, false, tick);
        }
    };
    // Put there, she is held until the world round her has streamed in,
    // which takes as long as the loads do (and only goes on while the
    // scene is updated); until she lands her menu doesn't open. So:
    // landed, with the hijack's prompt up.
    let landed = |game: &Game| game.scene.player.as_ref().is_some_and(|p| p.landed);
    let (waited, mut held) = (Instant::now(), 0);
    while !(landed(game) && hijacks.view().is_some()) && waited.elapsed() < Duration::from_secs(60)
    {
        let focus = game.focus();
        game.scene.update(backend, focus)?;
        steps(game, &mut hijacks, &[], 1);
        held += 1;
    }
    eprintln!("menu-use-check: landed beside it after {held} ticks");
    if !landed(game) {
        let state = game.scene.player.as_ref().map(|p| p.landing_state());
        eprintln!(
            "menu-use-check: FAIL she never landed: {}",
            state.unwrap_or_default()
        );
        return Ok(());
    }
    let (Some(i), Some(_)) = (beside, hijacks.view()) else {
        eprintln!("menu-use-check: FAIL no hijack in her reach");
        return Ok(());
    };
    game.support.grant(support::Kind::SatelliteBomb, 1, None);
    let menu = Intent {
        trigger: combat::Trigger {
            support: true,
            ..Default::default()
        },
        ..Intent::default()
    };
    game.step(menu, tick);
    steps(game, &mut hijacks, &[], 5);
    let opened = game.support.phase == support::Phase::Menu;
    steps(game, &mut hijacks, &[Action::Use], 5);
    let (early, taken) = (
        hijacks.running(),
        game.support.phase != support::Phase::Menu,
    );
    steps(game, &mut hijacks, &[Action::Rifle], 30);
    let shut = game.support.phase == support::Phase::Idle;
    steps(game, &mut hijacks, &[Action::Use], 5);
    let started = hijacks.running();
    let ok = opened && !early && taken && shut && started;
    eprintln!(
        "menu-use-check: beside the {}: menu open {opened}; use with it open: item taken {taken}, hijack started {early}; menu shut {shut}; use with it shut: hijack started {started}",
        game.scene.vehicles[i].spec.label
    );
    eprintln!("menu-use-check: {}", if ok { "PASS" } else { "FAIL" });
    Ok(())
}

/// With `--screenshot --drive --hijack`: puts her beside the nearest
/// hijackable vehicle (`--vehicle`'s, if given), starts the hijack and
/// answers its prompts at once ([`hijack::Autopad`]), and leaves her in the
/// picture where it ends: driving it, or let go beside it.
fn hijack_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    options: &Options,
    install: &Install,
) -> anyhow::Result<()> {
    let tick = TICK.as_secs_f32();
    let mut hijacks = hijack::Hijacks::start(install, options.hijack_crew.clone());
    let mut input = Input::default();
    let started = Instant::now();
    // The game's HUD, for the buttons the scripts put up.
    let mut hud = ui::Hud::new();
    hud.game = game_hud(Some(install), &Mode::Island(None), options.old_hud, game);
    hud.wait = true;
    if let (Some(g), Some(out)) = (&mut hud.game, &options.screenshot) {
        g.log_to(&out.with_file_name(format!(
            "{}-hud.log",
            out.file_stem().and_then(|s| s.to_str()).unwrap_or("hijack")
        )));
    }
    let mut settings = Config::default();
    while hijacks.loading() && started.elapsed() < Duration::from_secs(120) {
        hijacks.tick(game, &mut input, tick);
        game.step(Intent::default(), tick);
    }
    eprintln!(
        "hijack: scripts {} after {:.1} s",
        if hijacks.loading() {
            "still loading"
        } else {
            "loaded"
        },
        started.elapsed().as_secs_f32()
    );
    let Some(i) = hijack::beside(game, &mut hijacks, options.vehicle.as_deref()) else {
        eprintln!("hijack: no hijackable vehicle with a driver parked");
        return Ok(());
    };
    // Let her land.
    for _ in 0..60 {
        hijacks.tick(game, &mut input, tick);
        game.step(Intent::default(), tick);
    }
    // `--grapple`: from 40 m off, facing it, she hooks the helicopter and
    // is pulled to its entrance, which starts its hijack.
    if options.grapple && !grapple_in(game, &mut hijacks, &mut input, i, tick) {
        return Ok(());
    }
    let Some(view) = hijacks.view() else {
        eprintln!(
            "hijack: no prompt beside the {}",
            game.scene.vehicles[i].spec.label
        );
        return Ok(());
    };
    eprintln!("hijack: prompt \"Hijack {}\"", view.vehicle);
    // As a player walks up, the crewman's model streams in.
    let waiting = Instant::now();
    while !hijacks.crew_in(game) && waiting.elapsed() < Duration::from_secs(60) {
        let focus = game.focus();
        game.scene.update(backend, focus)?;
        hijacks.tick(game, &mut input, tick);
        game.step(Intent::default(), tick);
    }
    eprintln!(
        "hijack: crewman {} after {:.1} s",
        if hijacks.crew_in(game) {
            "in"
        } else {
            "not in"
        },
        waiting.elapsed().as_secs_f32()
    );
    // The HUD up before she starts (its scripts load in the background).
    if hud.game.is_some() {
        let mut info = hud_info(game, None, fov, aspect);
        info.game = Some(gamehud::HudState::of(game));
        let (w, h) = backend.size();
        let _ = hud.build(ui::headless_input(w, h, 0.0), &info, &mut settings);
    }
    input.button(Action::Use, true);
    let mut pad = hijack::Autopad::default();
    let mut t = 0.0;
    let mut shots = 0;
    // Pictures of the buttons the scripts put up: just after each shows,
    // and a second on (a tap's prompt stays up while she taps).
    let mut button_shots: Vec<f32> = Vec::new();
    let mut button_shot = 0;
    loop {
        hijacks.tick(game, &mut input, tick);
        input.button(Action::Use, false);
        game.step(Intent::default(), tick);
        hijacks.place(game, tick);
        hijacks.seat(game, tick);
        t += tick;
        if hud.game.is_some() {
            let mut info = hud_info(game, None, fov, aspect);
            let mut state = gamehud::HudState::of(game);
            state.gui_calls = hijacks.take_gui_calls();
            for c in &state.gui_calls {
                eprintln!("hijack: t={t:.1} HUD call {}.{}", c.module, c.method);
                if c.method == "ShowButton" {
                    button_shots.extend([t + 0.1, t + 1.0]);
                }
            }
            info.game = Some(state);
            let (w, h) = backend.size();
            let _ = hud.build(ui::headless_input(w, h, f64::from(t)), &info, &mut settings);
        }
        // A picture every two seconds of it, beside the one at the end.
        if t >= 2.0 * (shots + 1) as f32 && options.screenshot.is_some() {
            shots += 1;
            if let Some((her, (lo, hi), body)) = hijacks.her_in_vehicle(game) {
                eprintln!(
                    "hijack: t={t:.1} her feet in the vehicle's space {:.2?} (its box {:.2?} to {:.2?}) {body}",
                    her.to_array(),
                    lo.to_array(),
                    hi.to_array()
                );
            }
            render(backend, game, fov, aspect, Some(&mut hud))?;
            if let Some(out) = &options.screenshot {
                let path = out.with_file_name(format!(
                    "{}-{shots:02}.ppm",
                    out.file_stem().and_then(|s| s.to_str()).unwrap_or("hijack")
                ));
                write_ppm(backend, &path)?;
            }
        }
        if let Some(k) = button_shots.iter().position(|&at| t >= at) {
            button_shots.remove(k);
            button_shot += 1;
            render(backend, game, fov, aspect, Some(&mut hud))?;
            if let Some(out) = &options.screenshot {
                let path = out.with_file_name(format!(
                    "{}-button{button_shot:02}.ppm",
                    out.file_stem().and_then(|s| s.to_str()).unwrap_or("hijack")
                ));
                eprintln!("hijack: t={t:.1} button picture {}", path.display());
                write_ppm(backend, &path)?;
            }
        }
        if !hijacks.running() || t > 60.0 {
            break;
        }
        let prompts = hijacks.view().map(|v| v.prompts).unwrap_or_default();
        pad.answer(&prompts, &mut input, t);
    }
    let driving = game.scene.player.as_ref().and_then(|p| p.driving) == Some(i);
    eprintln!("hijack: over after {t:.1} s; driving it: {driving}");
    render(backend, game, fov, aspect, None)?;
    Ok(())
}

/// Where `--context` is: seconds since she was put at the action's object,
/// and since she took it (each `None` until then).
#[derive(Debug, Default)]
struct ContextCheck {
    put: Option<f32>,
    taken: Option<(f32, m2_math::glam::Vec3)>,
    /// Her place was logged this long after taking it (0: never offered).
    logged: Vec<f32>,
    /// Times she was put by it again, moved away from it.
    moved: u32,
    /// Which of the comma-separated actions asked for this is.
    step: usize,
}

/// The pad button a key stands for in a dialog box the scripts put up
/// (`MrxGuiDialogBox._HandleInputEvent` reads the pad's d-pad or left
/// stick up and down, A to take the option, B to back out; the wager's
/// `MrxGuiNumericBox` left and right too, between its digits and its
/// buttons): the arrows or WASD step, Enter, Space or E take, Escape or
/// Backspace back out. Which keys is invented (the PC's bindings for the
/// boxes aren't read).
fn dialog_button(code: KeyCode) -> Option<&'static str> {
    Some(match code {
        KeyCode::ArrowUp | KeyCode::KeyW => "BUTTON_PAD1_U",
        KeyCode::ArrowDown | KeyCode::KeyS => "BUTTON_PAD1_D",
        KeyCode::ArrowLeft | KeyCode::KeyA => "BUTTON_PAD1_L",
        KeyCode::ArrowRight | KeyCode::KeyD => "BUTTON_PAD1_R",
        KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space | KeyCode::KeyE => "BUTTON_PAD2_D",
        KeyCode::Escape | KeyCode::Backspace => "BUTTON_PAD2_R",
        _ => return None,
    })
}

/// The pad button a menu key read from the pad stands for in a dialog box
/// ([`dialog_button`]'s, for the pad).
fn dialog_pad_button(key: pad::MenuKey) -> Option<&'static str> {
    use pad::MenuKey;
    match key {
        MenuKey::Up => Some("BUTTON_PAD1_U"),
        MenuKey::Down => Some("BUTTON_PAD1_D"),
        MenuKey::Enter => Some("BUTTON_PAD2_D"),
        MenuKey::Escape => Some("BUTTON_PAD2_R"),
        MenuKey::Left | MenuKey::Right => None,
    }
}

/// `--grapple` with `--screenshot --drive --hijack`: puts her 40 m from
/// helicopter `i`'s entrance, lets her land, fires the grappling hook at
/// it as if aimed and keyed, and runs the line until the helicopter's
/// hijack starts (logging the hook's flight, the pull and the hand-off).
/// False if it never starts.
fn grapple_in(
    game: &mut Game,
    hijacks: &mut hijack::Hijacks,
    input: &mut Input,
    i: usize,
    tick: f32,
) -> bool {
    use m2_math::glam::Vec3;
    let label = game.scene.vehicles[i].spec.label.clone();
    let Some(door) = grapple::entrance(game, i) else {
        eprintln!("grapple: the {label} is no helicopter");
        return false;
    };
    if let Some(p) = game.scene.player.as_mut() {
        let here = p.character.position;
        let away = (here - door).with_y(0.0).normalize_or(Vec3::X);
        p.character.position = (door + away * 40.0).with_y(here.y);
        p.character.velocity = Vec3::ZERO;
        p.landed = false;
    }
    for _ in 0..90 {
        hijacks.tick(game, input, tick);
        game.step(Intent::default(), tick);
    }
    let Some(her) = game.scene.player.as_ref().map(|p| p.character.position) else {
        return false;
    };
    eprintln!(
        "grapple: {:.1} m from the {label}'s entrance ({:.1} m up)",
        her.distance(door),
        door.y - her.y
    );
    let mut g = std::mem::take(&mut game.grapple);
    g.enabled = true;
    g.aim(game, door - her);
    let fired = g.fire();
    game.grapple = g;
    if !fired {
        eprintln!("grapple: the {label} is not in her sights within reach");
        return false;
    }
    eprintln!("grapple: hook fired at the {label}");
    for _ in 0..(20.0 / tick) as usize {
        hijacks.tick(game, input, tick);
        if hijacks.running() {
            eprintln!("grapple: the {label}'s hijack started");
            return true;
        }
        game.step(Intent::default(), tick);
    }
    eprintln!("grapple: no hijack started in 20 s");
    false
}

/// The grappling hook's keys, each frame on foot ([`grapple`]): with the
/// grapple `allowed`, the helicopter in her sights is picked; the use key
/// fires the hook at it, or, on the line, lets go ("Stop grappling"). None
/// of it with the PDA open, which has the world stand.
fn grapple_keys(game: &mut Game, input: &mut Input, allowed: bool) {
    if game.pda_pauses() {
        return;
    }
    let mut g = std::mem::take(&mut game.grapple);
    g.enabled = allowed;
    if g.grappling() {
        if input.take_pressed(Action::Use) {
            eprintln!("grapple: she lets go of the line");
            g.release();
        }
    } else {
        let yaw = game.view_heading();
        g.aim(game, m2_math::glam::Vec3::new(yaw.sin(), 0.0, yaw.cos()));
        if g.target.is_some() && input.take_pressed(Action::Use) {
            let label = g
                .target
                .and_then(|(i, _)| game.scene.vehicles.get(i))
                .map(|v| v.spec.label.clone())
                .unwrap_or_default();
            if g.fire() {
                eprintln!("grapple: hook fired at the {label}");
            }
        }
    }
    game.grapple = g;
}

/// How long the message box shows a message (its call's `nDuration`,
/// seconds; 5 when not given, as the objectives' messages ask).
/// Ticks between builds of the game's HUD after a contract: 30 builds a
/// second against the game's 60 ticks (invented; the HUD steps by the
/// play time it is given, [`gamehud::GameHud::frame_time`], so a gap of
/// two ticks only coarsens it).
const LATE_HUD_EVERY: u32 = 2;

/// Whether the HUD after a contract is built on tick `i`: at its movies'
/// rate, and each tick a key goes to it (`keyed`: Enter's down and up,
/// a dialog's or the store's keys), so no press is missed.
fn late_hud_due(i: u32, keyed: bool) -> bool {
    keyed || i.is_multiple_of(LATE_HUD_EVERY)
}

fn message_seconds(data: &gamehud::Plain) -> f32 {
    use gamehud::Plain;
    let Plain::Table(t) = data else {
        return 5.0;
    };
    t.iter()
        .find_map(|(k, v)| match (k, v) {
            (Plain::Text(k), Plain::Number(n)) if k == "nDuration" => Some(*n as f32),
            _ => None,
        })
        .unwrap_or(5.0)
}

/// With `--context`: once the scripts offer a context action whose prompt
/// reads `want`, she is put 1.5 m from its object; once the game offers it
/// her (a second on), she takes it as the use key does. Her place is
/// logged 1, 4 and 10 s after (`context-check:` lines): an HQ exit takes
/// her out of the interior, 450 m up, to the villa's grounds.
fn context_check(
    game: &mut Game,
    link: &mission::MissionLink,
    want: &str,
    c: &mut ContextCheck,
    tick: f32,
) {
    use m2_math::glam::Vec3;
    let here = game.scene.player.as_ref().map(|p| p.character.position);
    if let Some((since, from)) = &mut c.taken {
        *since += tick;
        for after in [1.0, 4.0, 10.0] {
            if *since >= after && !c.logged.contains(&after) {
                c.logged.push(after);
                eprintln!(
                    "context-check: {after:.0} s after taking {want:?} (at {from:.1}) she is at {:.1}",
                    here.unwrap_or(Vec3::NAN)
                );
            }
        }
        return;
    }
    let Some((g, at)) = link.context_spot(want) else {
        return;
    };
    // A person's action is where they stand in play (Fiona's starter is
    // placed 45 m off her desk, over no floor).
    let at = game
        .scene
        .people
        .npcs
        .iter()
        .find(|n| n.spawn == Some(g))
        .map_or(at, |n| n.character.position);
    match &mut c.put {
        None => {
            if let Some(p) = game.scene.player.as_mut() {
                // 0.6 m short of it, from where she stands (the wardrobe's
                // reaches 1 m): a starter sits at
                // a desk she would be put into.
                let from = (p.character.position - at)
                    .with_y(0.0)
                    .normalize_or(Vec3::X);
                p.character.position = at + from * 0.6;
                p.character.velocity = Vec3::ZERO;
            }
            eprintln!("context-check: {want:?} offered at {g:#x} ({at:.1}): she is put by it");
            c.put = Some(0.0);
        }
        Some(t) => {
            *t += tick;
            let offered = game.context.as_ref().filter(|(o, _)| *o == g);
            // Soon: put by a starter whose spot has no floor under it, she
            // falls out of its reach within the second.
            if *t >= 0.2
                && let Some((_, text)) = offered
            {
                eprintln!("context-check: the prompt reads {text:?}; she takes it");
                game.context_taken = Some(g);
                c.taken = Some((0.0, here.unwrap_or(at)));
            } else if *t >= 2.0 && here.is_some_and(|h| h.distance(at) > 5.0) && c.moved < 5 {
                // Moved away by the scripts (the move into the HQ came
                // after the action was offered): put by it again.
                c.moved += 1;
                c.put = None;
            } else if *t >= 10.0 && c.logged.is_empty() {
                c.logged.push(0.0);
                eprintln!(
                    "context-check: not offered her in 10 s (she is at {:.1}; offered {:?})",
                    here.unwrap_or(Vec3::NAN),
                    game.context
                );
            }
        }
    }
}

/// Parks the vehicle she drives 12 m short of the nearest placed object
/// of `kind` (within 150 m) that vehicles break or shove: "fence" (broken
/// by a heavy enough vehicle), "plant" (flattened), "lamp" (knocked over)
/// or "box" (loose, no such property), facing it. True if it found one.
fn plough_at(game: &mut Game, kind: &str) -> bool {
    use m2_engine::durability::CrashHow;
    use m2_math::glam::{Quat, Vec3};
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        return false;
    };
    let Some(world) = game.scene.world.as_mut() else {
        return false;
    };
    let Some(id) = game.scene.vehicles[i].id else {
        return false;
    };
    let Some(here) = world
        .physics
        .vehicle_transform(id)
        .map(|t| t.w_axis.truncate())
    else {
        return false;
    };
    // `prop:<entity>`: a state layer's prop (Solano's villa gate,
    // `prop:a3b32`), put up here as its layer would.
    if let Some(e) = kind
        .strip_prefix("prop:")
        .and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok())
    {
        let Some(placed) = world.index.state_objects.get(&e).copied() else {
            eprintln!("plough: {e:#x} is no state layer's prop");
            return false;
        };
        let at = placed.position;
        // Straight at it along its own facing (its z axis: a gate's way
        // through), from whichever side she is.
        let axis = (placed.rotation * Vec3::Z)
            .with_y(0.0)
            .normalize_or(Vec3::X);
        let back = if (here - at).dot(axis) >= 0.0 {
            axis
        } else {
            -axis
        };
        let spot = at + back * 14.0;
        let ground = world
            .physics
            .island_below(spot.with_y(spot.y + 200.0), 400.0)
            .unwrap_or(spot.y);
        let ahead = -back;
        let turn = Quat::from_rotation_y(ahead.x.atan2(ahead.z));
        world.physics.remove_vehicle(id);
        let v = &mut game.scene.vehicles[i];
        v.id = Some(
            world
                .physics
                .add_vehicle_turned(&v.spec, spot.with_y(ground + 1.0), turn),
        );
        let label = v.spec.label.clone();
        game.scene.props.note_layer([e], "--plough");
        let shown = game.scene.show_props([e]);
        eprintln!(
            "plough: prop {e:#x} (model {:08x}, template {:08x}) at {at:.1}, put up {shown}; \
             the {label} parked 14 m short at {:.1}, facing it",
            placed.model,
            placed.template,
            spot.with_y(ground)
        );
        return true;
    }
    // `car`: the nearest other vehicle parked (within 150 m), to crash
    // into ([`crate::combat::Combat::vehicle_crashes`]).
    if kind == "car" {
        let Some((j, at)) = game
            .scene
            .vehicles
            .iter()
            .enumerate()
            .filter(|&(j, v)| j != i && !v.wrecked)
            .filter_map(|(j, v)| {
                let at = world.physics.vehicle_transform(v.id?)?.w_axis.truncate();
                Some((j, at))
            })
            .filter(|(_, at)| at.distance(here) < 150.0)
            .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)))
        else {
            eprintln!("plough: no other vehicle within 150 m of {here:.1}");
            return false;
        };
        let back = (here - at).with_y(0.0).normalize_or(Vec3::X);
        let spot = at + back * 14.0;
        let ground = world
            .physics
            .island_below(spot.with_y(spot.y + 200.0), 400.0)
            .unwrap_or(spot.y);
        let ahead = -back;
        let turn = Quat::from_rotation_y(ahead.x.atan2(ahead.z));
        world.physics.remove_vehicle(id);
        let v = &mut game.scene.vehicles[i];
        v.id = Some(
            world
                .physics
                .add_vehicle_turned(&v.spec, spot.with_y(ground + 1.0), turn),
        );
        let (mine, theirs) = (
            v.spec.label.clone(),
            game.scene.vehicles[j].spec.label.clone(),
        );
        eprintln!("plough: the {mine} parked 14 m short of the {theirs} at {at:.1}, facing it");
        return true;
    }
    // `at:<x>,<z>,<to x>,<to z>`: parked at (x, z) facing (to x, to z)
    // (where PmcCon001's villa tank ends its path, heading into the HQ).
    if let Some(v) = kind.strip_prefix("at:") {
        let n: Vec<f32> = v.split(',').filter_map(|s| s.trim().parse().ok()).collect();
        let [x, z, tx, tz] = n[..] else {
            eprintln!("plough: at: wants x,z,to x,to z");
            return false;
        };
        // What it stands on along the way, 5 m under the roofs.
        for k in 0..=10 {
            let p = Vec3::new(
                x + (tx - x) * k as f32 / 10.0,
                here.y + 5.0,
                z + (tz - z) * k as f32 / 10.0,
            );
            let hit = world.physics.cast_ray_keyed(p, Vec3::NEG_Y, 60.0);
            eprintln!(
                "plough: under {:.1}: {}",
                p.with_y(0.0),
                hit.map_or("nothing".into(), |(d, _, key)| format!(
                    "{:.2} ({})",
                    p.y - d,
                    static_name(world, key)
                ))
            );
        }
        let spot = Vec3::new(x, here.y, z);
        let ground = world
            .physics
            .cast_ray(spot.with_y(spot.y + 5.0), Vec3::NEG_Y, 60.0)
            .map_or(spot.y, |(d, _)| spot.y + 5.0 - d);
        let ahead = Vec3::new(tx - x, 0.0, tz - z).normalize_or(Vec3::Z);
        let turn = Quat::from_rotation_y(ahead.x.atan2(ahead.z));
        world.physics.remove_vehicle(id);
        let v = &mut game.scene.vehicles[i];
        v.id = Some(
            world
                .physics
                .add_vehicle_turned(&v.spec, spot.with_y(ground + 1.0), turn),
        );
        eprintln!(
            "plough: the {} parked at {:.1}, facing [{tx}, {tz}]",
            v.spec.label,
            spot.with_y(ground)
        );
        return true;
    }
    // `template:<hex>`: the nearest placed object of that template (the
    // PMC outpost's HQ, 8000735c, that PmcCon001's villa tank runs into).
    let template = kind
        .strip_prefix("template:")
        .and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok());
    let wanted = |w: &m2_engine::World, o: usize| {
        let t = w.index.objects[o].template;
        if let Some(want) = template {
            return t == want;
        }
        let crash = w.index.template_db.crashable.get(&t).map(|c| c.how);
        match kind {
            "fence" => crash == Some(CrashHow::Breaks),
            "plant" => crash == Some(CrashHow::Flattened),
            "lamp" => crash == Some(CrashHow::KnockedOver),
            "box" => crash.is_none() && w.loose_mass(o).is_some(),
            _ => crash.is_some(),
        }
    };
    let Some((o, d)) = world
        .near(here, 150.0)
        .into_iter()
        .filter(|&(o, _)| wanted(world, o))
        .min_by(|a, b| a.1.total_cmp(&b.1))
    else {
        eprintln!("plough: no {kind} within 150 m of {here:.1}");
        return false;
    };
    let target = world.index.objects[o];
    let back = (here - target.position).with_y(0.0).normalize_or(Vec3::X);
    let spot = target.position + back * 12.0;
    let ground = world
        .physics
        .island_below(spot.with_y(spot.y + 200.0), 400.0)
        .unwrap_or(spot.y);
    let ahead = -back;
    let turn = Quat::from_rotation_y(ahead.x.atan2(ahead.z));
    world.physics.remove_vehicle(id);
    let v = &mut game.scene.vehicles[i];
    v.id = Some(
        world
            .physics
            .add_vehicle_turned(&v.spec, spot.with_y(ground + 1.0), turn),
    );
    eprintln!(
        "plough: {kind}: object {o} (model {:08x}, template {:08x}, crash {:?}, loose {:?}) at \
         {:.1}, {d:.1} m off; the {} parked 12 m short at {:.1}, facing it",
        target.model,
        target.template,
        world.index.template_db.crashable.get(&target.template),
        world.loose_mass(o),
        target.position,
        v.spec.label,
        spot.with_y(ground)
    );
    true
}

/// How far in front of her vehicle `--homing-check` puts its soldier, m.
const HOMING_CHECK_RANGE: f32 = 40.0;
/// How long `--homing-check` waits for the lock, the shot and the hit, s.
const HOMING_CHECK_SECONDS: f32 = 60.0;

/// `--homing-check` (it turns on `--drive`): her vehicle parked, the nearest
/// soldier is put [`HOMING_CHECK_RANGE`] in front of it holding a locking
/// launcher up, and the run waits up to [`HOMING_CHECK_SECONDS`] for his
/// lock, his shot and its hit. Logs `homing-check: PASS ...` or
/// `homing-check: FAIL <why>`.
/// `--stagger-check`: her stagger as the 360's picker (0x824220B0) has it
/// for a player, run on her own clips: a grenade's blast behind her
/// staggers her standing (control); not aimed in (`Crouched`); not while
/// invincible (`Object.GetInvincible`, 0x8228CB80); a bash aimed in
/// still does. Prints a line each and PASS or FAIL.
fn stagger_check(game: &mut Game) {
    use m2_engine::stagger::Event;
    use m2_math::glam::Vec3;
    let Some(p) = game.scene.player.as_mut() else {
        eprintln!("stagger-check: FAIL no player");
        return;
    };
    let blast = Event {
        direction: Vec3::new(p.facing.sin(), 0.0, p.facing.cos()),
        direct: false,
        melee: false,
        key: Some(m2_assets::name_hash("Explosion")),
    };
    let bash = Event {
        direction: -Vec3::new(p.facing.sin(), 0.0, p.facing.cos()),
        direct: true,
        melee: true,
        key: None,
    };
    let cases: [(&str, &Event, bool, bool, bool); 4] = [
        ("standing, a blast behind her", &blast, false, false, true),
        ("aimed in, a blast behind her", &blast, true, false, false),
        ("invincible, a blast behind her", &blast, false, true, false),
        ("aimed in, a bash from ahead", &bash, true, false, true),
    ];
    let mut all = true;
    for (what, event, aimed, invincible, want) in cases {
        p.forget_stagger();
        p.aiming = aimed;
        let got = p.stagger(event, invincible);
        let ok = got == want;
        all &= ok;
        eprintln!(
            "stagger-check: {what}: {}, want {}: {}",
            if got { "staggers" } else { "no stagger" },
            if want { "staggers" } else { "no stagger" },
            if ok { "PASS" } else { "FAIL" }
        );
    }
    p.aiming = false;
    p.forget_stagger();
    eprintln!("stagger-check: {}", if all { "PASS" } else { "FAIL" });
}

/// `--disguise-check`: her vehicle disguise against a run-over, on the
/// game's own people and disguise code, offscreen: disguised as the VZ in
/// their vehicle (scene vehicle 0), the car hits a passer-by of no
/// faction at 10 m/s ([`crate::npc::People::traffic`]); the hit is
/// counted for the vehicle she rides and gives the disguise away
/// ([`crate::npc::VEHICLE_HIT_GIVES_AWAY`], 0x82445938). Control: a
/// parked car hits nobody and the disguise holds. Prints a line each and
/// PASS or FAIL.
fn disguise_check() -> bool {
    use crate::disguise::{Disguise, Tick};
    use crate::npc::{Brain, Npc, People};
    use m2_math::glam::{Mat4, Vec3};
    let bounds = (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 1.5, 2.0));
    let run = |speed: f32| -> (bool, bool) {
        let mut people = People::default();
        let mut n = Npc::new(
            0,
            &crate::npc::empty_rig(),
            Vec3::new(0.3, 0.0, 1.5),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(9),
        );
        n.landed = true;
        n.soldier = false;
        n.faction = None;
        people.npcs.push(n);
        people.traffic(
            &[(Mat4::IDENTITY, Vec3::new(0.0, 0.0, speed), bounds, 1500.0)],
            None,
        );
        let ran_over = people.vehicle_hits.contains(&0);
        let mut d = Disguise::default();
        let tick = |hit| Tick {
            enabled: true,
            vehicle: Some(0),
            faction: Some("Vza"),
            scale: Some(m2_engine::vehicle_disguise::DisguiseScale::default()),
            hit,
            ..Tick::default()
        };
        // Disguised first: the gauge fills over its 10 s unwatched.
        for _ in 0..660 {
            d.update(tick(false), 1.0 / 60.0);
        }
        let holds = d
            .update(tick(ran_over), 1.0 / 60.0)
            .0
            .is_some_and(|(_, h)| h);
        (ran_over, holds)
    };
    let mut all = true;
    for (what, speed, want_hit, want_holds) in [
        (
            "disguised in a VZ jeep at 10 m/s into a passer-by",
            10.0,
            true,
            false,
        ),
        (
            "disguised in a VZ jeep, parked by a passer-by",
            0.0,
            false,
            true,
        ),
    ] {
        let (hit, holds) = run(speed);
        let ok = hit == want_hit && holds == want_holds;
        all &= ok;
        eprintln!(
            "disguise-check: {what}: {}, disguise {}: {}",
            if hit { "hit" } else { "no hit" },
            if holds { "holds" } else { "given away" },
            if ok { "PASS" } else { "FAIL" }
        );
    }
    eprintln!("disguise-check: {}", if all { "PASS" } else { "FAIL" });
    all
}

/// `--provoked-disguise-check`: whether soldiers she provoked let her be
/// while she is disguised as their faction, on the game's own people code,
/// offscreen. A VZ soldier she hurt and one who saw nothing of it fight
/// her; disguised as VZ, neither does (the 360 judges a disguised player
/// by her vehicle's faction in place of a mind's own feeling, 0x822CED18);
/// the disguise gone, both do again. Prints a line each and PASS or FAIL.
fn provoked_disguise_check() -> bool {
    use crate::npc::{Brain, Npc, People};
    use m2_math::glam::Vec3;
    let mut people = People::default();
    for k in 0..2u32 {
        let mut n = Npc::new(
            0,
            &crate::npc::empty_rig(),
            Vec3::X * 5.0 * k as f32,
            0.0,
            Brain::Post { facing: 0.0 },
            Some(9 + k),
        );
        n.landed = true;
        n.soldier = false;
        n.faction = Some("Vza");
        people.npcs.push(n);
    }
    // VZ at peace with her: only the provocation turns them on her.
    people.set_hostile(Default::default());
    people.npcs[0].hurt(1.0, Vec3::ZERO);
    let mut all = true;
    for (what, disguise, want) in [
        ("one hurt, no disguise", None, true),
        ("then disguised as VZ", Some("Vza"), false),
        ("then the disguise gone", None, true),
    ] {
        people.set_disguise(disguise);
        people.pursue(1.0 / 60.0);
        let fight = [people.npcs[0].soldier, people.npcs[1].soldier];
        let ok = fight == [want; 2];
        all &= ok;
        eprintln!(
            "provoked-disguise-check: {what}: the one she hurt {}, the other {}: {}",
            if fight[0] { "fights" } else { "lets her be" },
            if fight[1] { "fights" } else { "lets her be" },
            if ok { "PASS" } else { "FAIL" }
        );
    }
    eprintln!(
        "provoked-disguise-check: {}",
        if all { "PASS" } else { "FAIL" }
    );
    all
}

fn homing_check(game: &mut Game, tick: f32) {
    use m2_math::glam::Vec3;
    let Some(world) = game.scene.world.as_ref() else {
        eprintln!("homing-check: FAIL no world");
        return;
    };
    let launcher = npc::locking_launcher(
        game.scene.people.npcs.iter().filter_map(|n| n.launcher),
        &world.index.template_db.arms.weapons,
    );
    let Some(launcher) = launcher else {
        eprintln!("homing-check: FAIL no launcher in the templates locks");
        return;
    };
    let Some(vi) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("homing-check: FAIL she drives nothing");
        return;
    };
    let Some(id) = game.scene.vehicles[vi].id else {
        eprintln!("homing-check: FAIL her vehicle has no body");
        return;
    };
    let Some(body) = world.physics.vehicle_transform(id) else {
        eprintln!("homing-check: FAIL her vehicle has no body");
        return;
    };
    let at = body.transform_point3(Vec3::ZERO);
    let nose = body
        .transform_vector3(Vec3::Z)
        .with_y(0.0)
        .normalize_or(Vec3::Z);
    // A spot [`HOMING_CHECK_RANGE`] off whose line to her vehicle's middle
    // meets it first (the military line has walls and parked vehicles
    // about: ahead of the nose was blocked), trying twelve bearings from
    // the nose round.
    let (lo, hi) = game.scene.vehicles[vi].spec.bounds;
    let middle = body.transform_point3((lo + hi) * 0.5);
    let spot = (0..12).find_map(|k| {
        let way =
            m2_math::glam::Quat::from_rotation_y(k as f32 * std::f32::consts::TAU / 12.0) * nose;
        let above = at + way * HOMING_CHECK_RANGE + Vec3::Y * 60.0;
        let (down, _) = world.physics.cast_ray(above, Vec3::NEG_Y, 120.0)?;
        let ground = above - Vec3::Y * down;
        let eye = ground + Vec3::Y * 1.7;
        let to = middle - eye;
        let (_, meets) = world.physics.cast_ray_vehicle(
            eye,
            to.normalize_or(Vec3::Z),
            to.length() + 5.0,
            None,
        )?;
        (meets == Some(id)).then_some((k * 30, ground))
    });
    let Some((bearing, here)) = spot else {
        eprintln!("homing-check: FAIL no spot {HOMING_CHECK_RANGE} m off sees her vehicle");
        return;
    };
    let soldier = game
        .scene
        .people
        .npcs
        .iter()
        .enumerate()
        .filter(|(_, n)| n.soldier && n.alive)
        .min_by(|a, b| {
            let d = |n: &npc::Npc| n.character.position.distance(at);
            d(a.1).total_cmp(&d(b.1))
        })
        .map(|(i, _)| i);
    let Some(i) = soldier else {
        eprintln!("homing-check: FAIL no soldier here");
        return;
    };
    let s = launcher.seeker.unwrap_or(m2_engine::weapons::Seeker {
        kind: 0,
        min_signature: 0.0,
        cone: 0.0,
        range: 0.0,
        lock_time: 0.0,
    });
    {
        let n = &mut game.scene.people.npcs[i];
        n.character.position = here + Vec3::Y * 0.5;
        n.character.velocity = Vec3::ZERO;
        n.landed = false;
        n.hold_launcher(launcher);
    }
    let spawn = game.scene.people.npcs[i].spawn;
    let label = game.scene.vehicles[vi].spec.label.clone();
    eprintln!(
        "homing-check: soldier {i} holds {:#x} (kind {}, least signature {}, cone {} deg, \
         range {} m, lock {} s) {HOMING_CHECK_RANGE} m off her {label}, {bearing} deg round from its nose",
        launcher.template, s.kind, s.min_signature, s.cone, s.range, s.lock_time
    );
    let middle = |game: &Game| {
        game.scene
            .world
            .as_ref()
            .and_then(|w| w.physics.vehicle_transform(id))
            .map_or(at, |b| b.transform_point3((lo + hi) * 0.5))
    };
    let fired = game.combat.homing_fired;
    let bursts = game.combat.homing_bursts;
    let (mut locked, mut shot) = (None, None);
    let mut damage = game.scene.vehicles[vi].damage;
    let ticks = (HOMING_CHECK_SECONDS / tick).round() as usize;
    for t in 0..ticks {
        let now = (t + 1) as f32 * tick;
        // People come and go: find him again by his spawn.
        let found = match spawn {
            Some(sp) => game
                .scene
                .people
                .npcs
                .iter()
                .position(|n| n.spawn == Some(sp)),
            None => Some(i).filter(|&i| i < game.scene.people.npcs.len()),
        };
        let Some(j) = found else {
            eprintln!("homing-check: FAIL soldier {i} gone at {now:.1} s");
            return;
        };
        if !game.scene.people.npcs[j].alive {
            eprintln!("homing-check: FAIL soldier {j} died at {now:.1} s");
            return;
        }
        game.scene.people.npcs[j].hold_launcher(launcher);
        game.step(Intent::default(), tick);
        let n = &game.scene.people.npcs[j];
        let her = game
            .scene
            .world
            .as_ref()
            .and_then(|w| w.physics.vehicle_transform(id))
            .map_or(at, |b| b.transform_point3(Vec3::ZERO));
        let off = n.character.position.distance(her);
        let locking = n.seeking.lock.target() == Some(id);
        if t % 60 == 59 {
            // What his seeker's line to her vehicle meets first.
            let (from, to) = (n.chest() + Vec3::Y * 0.4, middle(game));
            let meets = game.scene.world.as_ref().and_then(|w| {
                w.physics
                    .cast_ray_vehicle(from, (to - from).normalize_or(Vec3::Z), s.range, None)
            });
            eprintln!(
                "homing-check: {now:.0} s: soldier {j} {off:.1} m off, landed {}, \
                 weapon {:?}, foe {}, named {:.1}, locking {locking}, his line meets {}",
                n.landed,
                n.weapon,
                n.foe_at.is_some(),
                n.seeking.named,
                match meets {
                    Some((d, Some(v))) if v == id => format!("her vehicle at {d:.1} m"),
                    Some((d, Some(_))) => format!("another vehicle at {d:.1} m"),
                    Some((d, None)) => format!("the world at {d:.1} m"),
                    None => "nothing".to_owned(),
                }
            );
        }
        if locked.is_none() && locking {
            locked = Some(now);
            eprintln!("homing-check: lock started at {now:.2} s ({off:.1} m)");
        }
        if shot.is_none() && game.combat.homing_fired > fired {
            shot = Some(now);
            damage = game.scene.vehicles[vi].damage;
            eprintln!("homing-check: fired at {now:.2} s ({off:.1} m)");
            continue;
        }
        let hurt = game.scene.vehicles[vi].damage - damage;
        if let (Some(from), Some(fire)) = (locked, shot)
            && hurt > 0.0
        {
            let how = if game.combat.homing_bursts > bursts {
                "burst by its proximity radius"
            } else {
                "on contact"
            };
            eprintln!(
                "homing-check: PASS lock {:.2} s, hit {:.2} s after the shot ({hurt:.0} damage,                  {how})",
                fire - from,
                now - fire
            );
            return;
        }
    }
    let why = match (locked, shot) {
        (None, _) => "no lock",
        (Some(_), None) => "locked, never fired",
        (Some(_), Some(_)) => "fired, never hit",
    };
    eprintln!("homing-check: FAIL {why} in {HOMING_CHECK_SECONDS} s");
}

/// How far `--drive`'s 4 s at full throttle must take her vehicle,
/// metres (the "hardly moved" line's own 8 m).
const DRIVE_MOVED: f32 = 8.0;

/// `--drive`'s verdict: she still drives (`moved` is how far it went,
/// `None` when she doesn't), it went [`DRIVE_MOVED`] or more, it stands
/// upright (`up`, its up axis's height, over 0.5) and isn't wrecked.
/// Ploughing (let go to settle) asks only that it is upright and whole.
fn drive_verdict(
    moved: Option<f32>,
    up: Option<f32>,
    wrecked: bool,
    ploughing: bool,
) -> Result<(), String> {
    let Some(moved) = moved else {
        return Err("she drives nothing at the end".to_owned());
    };
    if wrecked {
        return Err("her vehicle is wrecked".to_owned());
    }
    match up {
        Some(u) if u > 0.5 => {}
        Some(u) => return Err(format!("not upright (up {u:.2})")),
        None => return Err("her vehicle has no body".to_owned()),
    }
    if !ploughing && moved < DRIVE_MOVED {
        return Err(format!("it went {moved:.1} m, not {DRIVE_MOVED}"));
    }
    Ok(())
}

fn drive_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    options: &Options,
    install: Option<&Install>,
) -> anyhow::Result<()> {
    game.combat.homing_check = options.homing_check;
    if (options.prop_bodies_check || options.prop_limits_check)
        && let Some(w) = game.scene.world.as_mut()
    {
        // The island's placed objects that come loose whole are bodies
        // from stream-in (`World::bodies_on`); any standing already now.
        let made = w.make_bodies();
        eprintln!(
            "prop-bodies-check: she is at {:.0}; {made} placed objects standing became bodies",
            game.focus()
        );
    }
    let tick = TICK.as_secs_f32();
    let started = Instant::now();
    loop {
        game.step(Intent::default(), tick);
        render(backend, game, fov, aspect, None)?;
        if (!game.scene.vehicles_loading() && game.parking_done())
            || started.elapsed() > Duration::from_secs(300)
        {
            break;
        }
    }
    eprintln!(
        "vehicles: {} parked after {:.1} s",
        game.scene
            .vehicles
            .iter()
            .filter(|v| v.id.is_some())
            .count(),
        started.elapsed().as_secs_f32()
    );
    // Let them settle on their suspension.
    for _ in 0..90 {
        game.step(Intent::default(), tick);
    }
    if options.vehicle_gravity_check {
        return vehicle_gravity_check(backend, game, fov, aspect, tick, options.vehicle.as_deref());
    }
    // A vehicle asked for that isn't parked here: one is parked. With
    // `--seat-check` it must have a gunner's own entrance (the island's
    // own M151 Softtop has none), so the start position doesn't matter.
    let only_model = wreck_blast_model(game, options);
    if let Some(want) = &options.vehicle {
        let fits = |v: &crate::scene::ParkedVehicle| {
            v.id.is_some()
                && v.spec.label.to_ascii_lowercase().contains(want.as_str())
                && only_model.is_none_or(|m| v.spec.model == m)
                && (!options.seat_check
                    || v.spec
                        .seating
                        .as_deref()
                        .and_then(m2_engine::seats::gunner_entrance)
                        .is_some())
        };
        let have = |game: &Game| game.scene.vehicles.iter().any(fits);
        if !have(game) {
            let models: Vec<m2_engine::CatalogueEntry> = game
                .scene
                .catalogue
                .as_ref()
                .map(|c| {
                    c.vehicles
                        .iter()
                        .filter(|e| e.label.to_ascii_lowercase().contains(want.as_str()))
                        .filter(|e| only_model.is_none_or(|m| e.model == m))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            eprintln!(
                "drive: no {want} parked; parking one of [{}]",
                models
                    .iter()
                    .map(|e| format!("{} ({}, model {:08x})", e.label, e.kind, e.model))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            if options.seat_check {
                // One model at a time: the first parked has a gunner's
                // entrance, or the next is tried (its seats come from the
                // first of its model's templates that has any).
                for m in models {
                    let placed = |game: &Game| {
                        game.scene
                            .vehicles
                            .iter()
                            .filter(|v| v.id.is_some())
                            .count()
                    };
                    let before = placed(game);
                    let label = m.label.clone();
                    game.park_more(vec![m]);
                    let waited = Instant::now();
                    while placed(game) == before && waited.elapsed() < Duration::from_secs(30) {
                        game.step(Intent::default(), tick);
                        render(backend, game, fov, aspect, None)?;
                    }
                    for _ in 0..90 {
                        game.step(Intent::default(), tick);
                    }
                    let ok = have(game);
                    eprintln!(
                        "seat-check: parked {label}: {}",
                        if placed(game) == before {
                            "not placed in 30 s"
                        } else if ok {
                            "has a gunner's own entrance"
                        } else {
                            "no gunner's own entrance, trying the next"
                        }
                    );
                    if ok {
                        break;
                    }
                }
            } else if !models.is_empty() {
                game.park_more(models);
                let waited = Instant::now();
                while !have(game) && waited.elapsed() < Duration::from_secs(90) {
                    game.step(Intent::default(), tick);
                    render(backend, game, fov, aspect, None)?;
                }
                for _ in 0..90 {
                    game.step(Intent::default(), tick);
                }
            }
        }
    }
    if options.hijack {
        if let Some(install) = install {
            hijack_for_screenshot(backend, game, fov, aspect, options, install)?;
        }
        return Ok(());
    }
    if options.board {
        if options.seated
            && let Some(install) = install
        {
            return board_animated(backend, game, fov, aspect, options, install);
        }
        return board_for_check(game, options, tick);
    }
    if options.prop_bodies_check {
        return prop_bodies_check(backend, game, fov, aspect, tick, options.low_box);
    }
    if options.parked_settle_check {
        return parked_settle_check(
            backend,
            game,
            fov,
            aspect,
            tick,
            options.settle_given,
            options.settle_least,
        );
    }
    if options.prop_limits_check {
        return prop_limits_check(backend, game, fov, aspect, tick);
    }
    if options.swim_check {
        swim_check(game, tick);
        return Ok(());
    }
    if options.touch_check {
        match game.scene.world.as_ref() {
            Some(w) => {
                let db = &w.index.template_db;
                touch_break::check(&db.touch_breakers, &db.uncrushable, &db.names);
            }
            None => println!("touch-check: FAIL no world"),
        }
        return Ok(());
    }
    if options.sink_check {
        sink_check(game, tick, options.sink_jennifer);
        return Ok(());
    }
    if options.used_spawner_check {
        return used_spawner_check::run(game, tick, |game| {
            render(backend, game, fov, aspect, None)
        });
    }
    if options.walk_over_check {
        walk_over_check::run(game, tick);
        return Ok(());
    }
    if options.roof_check {
        roof_check(game, tick);
        return Ok(());
    }
    if options.slung_tank_check {
        slung_tank_check::run(game, options.vehicle.as_deref());
        return Ok(());
    }
    if options.impact_check {
        impact_check(game, tick);
        return Ok(());
    }
    if options.right_tank_check {
        return right_tank(backend, game, fov, aspect, tick);
    }
    if let Some(hold) = options.ladder_check {
        ladder_check(game, hold, tick);
        return Ok(());
    }
    let entered = match &options.vehicle {
        Some(want) => {
            let here = game.focus();
            let world = game.scene.world.as_ref();
            let pick = game
                .scene
                .vehicles
                .iter()
                .enumerate()
                .filter(|(_, v)| v.spec.label.to_ascii_lowercase().contains(want.as_str()))
                .filter(|(_, v)| only_model.is_none_or(|m| v.spec.model == m))
                .filter_map(|(i, v)| {
                    let at = world?
                        .physics
                        .vehicle_transform(v.id?)?
                        .transform_point3(m2_math::glam::Vec3::ZERO);
                    Some((i, at.distance(here)))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i);
            if let (Some(i), Some(p)) = (pick, game.scene.player.as_mut()) {
                p.driving = Some(i);
                game.take_from_driver(i);
            }
            pick.is_some()
        }
        None => game.enter_nearest(f32::INFINITY),
    };
    if !entered {
        eprintln!("drive: no vehicle to get in");
        return Ok(());
    }
    if options.homing_check {
        homing_check(game, tick);
        return Ok(());
    }
    if options.gravity_check {
        gravity_check(game);
        return Ok(());
    }
    if let Some(mode) = options.toss_check.as_deref() {
        toss_check(game, tick, mode);
        return Ok(());
    }
    if options.runover_check {
        let ok = runover_check(game, tick);
        errlog::exit(if ok { 0 } else { 1 });
    }
    if options.slow_push_check {
        let ok = slow_push_check(game, tick);
        errlog::exit(if ok { 0 } else { 1 });
    }
    if let Some(scene) = options.autoplay_check.as_deref() {
        autoplay_check::run(game, scene, tick, |game, intent| {
            game.step(intent, tick);
            render(backend, game, fov, aspect, None)
        })?;
        return Ok(());
    }
    if options.ditch_check {
        ditch_check(game, tick);
        return Ok(());
    }
    // No drive: the car is put at Xenia's wreck spot as it stands
    // (q728m, q728n: the drive left it upside down on the coast).
    if options.wreck_blast_check {
        wreck_blast_check(game, tick, options.wreck_blast_at);
        return Ok(());
    }
    if options.blast_repeat_check {
        blast_repeat_check(game, tick);
        return Ok(());
    }
    let label = game
        .scene
        .player
        .as_ref()
        .and_then(|p| p.driving)
        .map(|i| game.scene.vehicles[i].spec.label.clone())
        .unwrap_or_default();
    // Seated: wait for the clips, then a picture of her sitting still.
    let mut seats = match install {
        Some(install) if options.seated => {
            let mut h = hijack::Hijacks::start(install, None);
            let mut input = Input::default();
            let waited = Instant::now();
            while h.loading() && waited.elapsed() < Duration::from_secs(120) {
                h.tick(game, &mut input, tick);
                game.step(Intent::default(), tick);
            }
            for _ in 0..60 {
                h.tick(game, &mut input, tick);
                game.step(Intent::default(), tick);
                h.seat(game, tick);
            }
            if let Some(p) = &game.scene.player {
                eprintln!(
                    "seat: in the {label}: seated {} at {:.2?}",
                    p.seated,
                    p.character.position.to_array()
                );
            }
            render(backend, game, fov, aspect, None)?;
            if let Some(out) = &options.screenshot {
                let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("drive");
                write_ppm(backend, &out.with_file_name(format!("{stem}-seated.ppm")))?;
            }
            Some(h)
        }
        _ => None,
    };
    let driven = |game: &Game| {
        let i = game.scene.player.as_ref()?.driving?;
        let v = &game.scene.vehicles[i];
        Some((v.id?, v.spec.hull))
    };
    // Parked close behind another (the Stryker in the military line):
    // back out first, as a player would, then drive on round it.
    if let (Some(world), Some((id, hull))) = (game.scene.world.as_ref(), driven(game))
        && autoplay::blocked_ahead(&world.physics, id, hull, 2.0)
    {
        eprintln!("drive: something within 2 m ahead: backing out for 2 s");
        let back = Intent {
            movement: m2_math::glam::Vec2::NEG_Y,
            ..Intent::default()
        };
        for _ in 0..120 {
            game.step(back, tick);
        }
        let brake = Intent {
            hold_jump: true,
            ..Intent::default()
        };
        for _ in 0..30 {
            game.step(brake, tick);
        }
    }
    // A helicopter climbs for three seconds first, then flies on.
    let flies = game
        .scene
        .player
        .as_ref()
        .and_then(|p| p.driving)
        .is_some_and(|i| game.scene.vehicles[i].spec.is_helicopter());
    if flies {
        let ground = game.driving().map(|(at, _)| at.y);
        let climb = Intent {
            hold_jump: true,
            ..Intent::default()
        };
        for _ in 0..180 {
            game.step(climb, tick);
        }
        for _ in 0..60 {
            game.step(Intent::default(), tick);
        }
        if let (Some(ground), Some((at, speed))) = (ground, game.driving()) {
            eprintln!(
                "drive: helicopter climbed {:.1} m in 3 s, hovering at {speed:.1} m/s",
                at.y - ground
            );
        }
    }
    let ploughing = options
        .plough
        .as_deref()
        .is_some_and(|kind| plough_at(game, kind));
    let from = game.driving().map(|(at, _)| at);
    // Who is about, to see they keep moving while she drives.
    let before: Vec<m2_math::glam::Vec3> = game
        .scene
        .people
        .npcs
        .iter()
        .map(|n| n.character.position)
        .collect();
    let mut reverse_fastest = 0.0f32;
    // Backing up runs until its speed levels off (under 0.1 m/s gained
    // over the last 2 s), for at most 30 s; ahead, 4 s.
    let mut reverse_speeds: Vec<f32> = Vec::new();
    let steps = if options.drive_reverse { 1800 } else { 240 };
    for i in 0..steps {
        let steer = match (game.scene.world.as_ref(), driven(game)) {
            (Some(w), Some((id, hull))) if !ploughing => {
                autoplay::steer_round(&w.physics, id, hull)
            }
            _ => 0.0,
        };
        // Backing up: straight back, the stick held down (the gearbox
        // goes into reverse once she is all but still).
        let throttle = Intent {
            movement: if options.drive_reverse {
                m2_math::glam::Vec2::NEG_Y
            } else {
                m2_math::glam::Vec2::new(steer, 1.0)
            },
            ..Intent::default()
        };
        game.step(throttle, tick);
        if options.drive_reverse
            && let Some((_, speed)) = game.driving()
        {
            reverse_fastest = reverse_fastest.max(speed.abs());
            // A knock (over 3 m/s lost in a tick: a bump, a kerb, the
            // ground's lip) ends the measure: what it held before it is
            // its top backing up there.
            if let Some(&last) = reverse_speeds.last()
                && last - speed.abs() > 3.0
            {
                eprintln!(
                    "drive: reverse knocked from {last:.1} to {:.1} m/s after {:.1} s; it held {:.1} m/s ({:.0} km/h) before",
                    speed.abs(),
                    reverse_speeds.len() as f32 * tick,
                    reverse_fastest,
                    reverse_fastest * 3.6
                );
                break;
            }
            reverse_speeds.push(speed.abs());
            let n = reverse_speeds.len();
            // Level: within 0.1 m/s, up or down, over the last 2 s.
            if n > 240 && (reverse_speeds[n - 1] - reverse_speeds[n - 121]).abs() < 0.1 {
                eprintln!(
                    "drive: reverse levels off at {:.1} m/s ({:.0} km/h) after {:.1} s",
                    reverse_speeds[n - 1],
                    reverse_speeds[n - 1] * 3.6,
                    n as f32 * tick
                );
                break;
            }
        }
        if let Some(h) = &mut seats {
            h.seat(game, tick);
        }
        if i % 30 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
    }
    // Ploughing: let go and watch where it settles, and whether it stays
    // on the ground (PmcCon001's villa tank sank through it at the HQ).
    if ploughing {
        for i in 0..1800 {
            game.step(Intent::default(), tick);
            if i % 15 == 14
                && let (Some(w), Some((at, _)), Some((id, _))) =
                    (game.scene.world.as_ref(), game.driving(), driven(game))
            {
                let touching = w.physics.vehicle_touching(id);
                eprintln!(
                    "plough: let go {:.2} s: at {at:.2}, velocity {:.2}, asleep {}, touching {} \
                     ({} static)",
                    (i + 1) as f32 * tick,
                    w.physics.vehicle_velocity(id),
                    w.physics.vehicle_asleep(id),
                    touching.len(),
                    touching.iter().filter(|t| t.0.is_some()).count()
                );
                if at.y < -40.0 {
                    break;
                }
            }
        }
    }
    {
        let driven_now = game
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .map(|i| &game.scene.vehicles[i]);
        let up = driven_now
            .and_then(|v| game.scene.world.as_ref()?.physics.vehicle_transform(v.id?))
            .map(|m| {
                m.transform_vector3(m2_math::glam::Vec3::Y)
                    .normalize_or_zero()
                    .y
            });
        let verdict = drive_verdict(
            from.zip(game.driving()).map(|(a, (b, _))| (b - a).length()),
            up,
            driven_now.is_some_and(|v| v.wrecked),
            ploughing,
        );
        if options.drive_reverse {
            eprintln!(
                "drive: reverse fastest {reverse_fastest:.1} m/s ({:.0} km/h)",
                reverse_fastest * 3.6
            );
        }
        match verdict {
            Ok(()) => eprintln!("drive: PASS"),
            Err(why) => eprintln!("drive: FAIL {why}"),
        }
    }
    if let (Some(from), Some((to, speed))) = (from, game.driving()) {
        eprintln!(
            "drive: {label} from {from:.2} to {to:.2} ({:.1} m), {speed:.1} m/s, {} objects knocked loose",
            (to - from).length(),
            game.scene.world.as_ref().map_or(0, |w| w.knocked())
        );
        // Hardly moved, or stopped: what holds it.
        if ((to - from).length() < 8.0 || speed.abs() < 1.0)
            && let Some(world) = game.scene.world.as_ref()
            && let Some(v) = game
                .scene
                .player
                .as_ref()
                .and_then(|p| p.driving)
                .map(|i| &game.scene.vehicles[i])
            && let Some(id) = v.id
        {
            eprintln!(
                "drive: held: {}",
                autoplay::stuck_report(world, id, v.spec.hull, false)
            );
        }
    }
    if let Some(v) = game
        .scene
        .player
        .as_ref()
        .and_then(|p| p.driving)
        .map(|i| &game.scene.vehicles[i])
    {
        eprintln!(
            "drive: {} wheels, {} road wheels, tracked {}, wheels rolled {:.1} m, turret pivot {:?}, gun pivot {:?} ({} nodes, muzzle on it {})",
            v.spec.wheels.len(),
            v.spec.road_wheels.len(),
            v.spec.tracked,
            v.rolled,
            v.spec.pivot,
            v.spec.gun_pivot,
            v.spec.gun.iter().filter(|g| **g).count(),
            v.spec.muzzle_on_gun
        );
        let (lo, hi) = v.spec.hull;
        let stand = |w: &m2_engine::vehicle::WheelSpec| format!("{:.2}", w.centre);
        eprintln!(
            "drive: hull {lo:.2} to {hi:.2}, turret box {:.2?}, mass {:.0} kg, wheels at [{}]",
            v.spec.turret_box,
            v.spec.mass,
            v.spec
                .wheels
                .iter()
                .map(stand)
                .collect::<Vec<_>>()
                .join(", ")
        );
        let t = &v.spec.tuning;
        if v.spec.is_helicopter() {
            eprintln!(
                "drive: helicopter: flight {:?}, chase {:?}, {} rotors",
                t.flight,
                t.chase,
                v.spec.rotors.len()
            );
        }
        eprintln!(
            "drive: template tuning: top speed {:?} m/s, turret {:?}, camera {:?}, gun {:?}",
            t.max_speed,
            t.turret.map(|t| format!(
                "{:.0} deg/s, gun {:.0}..{:.0} deg at {:.0} deg/s",
                t.yaw_speed.to_degrees(),
                t.pitch.0.to_degrees(),
                t.pitch.1.to_degrees(),
                t.pitch_speed.to_degrees()
            )),
            t.camera,
            t.gun.map(|g| format!(
                "{:08x}: {:.0} a minute, {} rounds, {:.0} m/s (most {:.0}), gravity x{:.1}, flash {:?} s, bank {:08x?}",
                g.weapon, g.rate_of_fire, g.rounds, g.velocity, g.max_velocity, g.gravity_scale, g.flash, g.sound_bank
            ))
        );
        eprintln!(
            "drive: health {:?}, armour {:?}, blasts x{:?}, burns below {:?}, rounds x{:?}",
            t.health, t.armour, t.blast_scale, t.burns_below, t.rounds
        );
        let arm = game.scene.world.as_ref().and_then(|w| {
            w.index
                .template_db
                .armament_for(&v.spec.label, v.spec.model)
        });
        eprintln!(
            "drive: armament {:?}; armed {:?}; her seat {}",
            arm.map(|a| (&a.seats, a.mounts.len(), &a.couplings)),
            v.spec
                .armed
                .iter()
                .map(|m| (m.seat, m.priority, m.weapon.name.as_str(), &m.nodes))
                .collect::<Vec<_>>(),
            game.combat.seat
        );
        let templated = game
            .scene
            .world
            .as_ref()
            .and_then(|w| w.index.template_db.engine_for_model(v.spec.model))
            .is_some();
        if let (Some(w), Some(id)) = (game.scene.world.as_ref(), v.id) {
            eprintln!(
                "drive: ground word {:08x}",
                w.physics.vehicle_ground(id, 5.0)
            );
        }
        if let Some(e) = game.engine() {
            eprintln!(
                "drive: engine bank {:08x} {} ({}), sound set {:08x}, throttle {:.1}, surface class {:.1}",
                e.bank,
                sound::bank_name(e.bank).unwrap_or("?"),
                if templated {
                    "its template's"
                } else {
                    "by kind"
                },
                e.set,
                e.throttle,
                e.surface
            );
            // What it plays (read here: the picture has no sound).
            if let Some(install) = install {
                sound::load_engine(install, e.bank);
                let tank = game
                    .scene
                    .player
                    .as_ref()
                    .and_then(|p| p.driving)
                    .is_some_and(|i| game.scene.vehicles[i].spec.cannon());
                if tank {
                    sound::log_tank_gun(install);
                }
            }
        }
    }
    let npcs = &game.scene.people.npcs;
    let moved = npcs
        .iter()
        .zip(&before)
        .filter(|(n, b)| n.alive && n.character.position.distance(**b) > 0.5)
        .count();
    // What those who stayed put are doing.
    let mut still = std::collections::BTreeMap::<&str, usize>::new();
    for (n, b) in npcs.iter().zip(&before) {
        if !(n.alive && n.character.position.distance(*b) > 0.5) {
            *still.entry(n.doing()).or_default() += 1;
        }
    }
    eprintln!(
        "drive: {moved} of {} people moved more than 0.5 m during the drive; the rest: {}",
        npcs.len().min(before.len()),
        still
            .iter()
            .map(|(what, k)| format!("{k} {what}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    if options.wreck_rider_check {
        wreck_rider_check(game, tick);
        return Ok(());
    }
    if options.exit_land_check {
        exit_land_check(game, tick);
        return Ok(());
    }
    if options.sunk_exit_check {
        sunk_exit_check(game, tick);
        return Ok(());
    }
    if options.menu_use_check {
        let Some(install) = &install else {
            anyhow::bail!("--menu-use-check needs the game (--install)");
        };
        return menu_use_check(backend, game, install, options, tick);
    }
    if options.crawl_exit_check {
        let Some(install) = &install else {
            anyhow::bail!("--crawl-exit-check needs the game (--install)");
        };
        crawl_exit_check(game, install, tick);
        return Ok(());
    }
    if options.roof_edge_check {
        let Some(install) = &install else {
            anyhow::bail!("--roof-edge-check needs the game (--install)");
        };
        roof_edge_check::run(game, install, tick, &mut |game| {
            render(backend, game, fov, aspect, None)
        })?;
        return Ok(());
    }
    if options.no_blast_check {
        no_blast_check(game, tick);
        return Ok(());
    }
    if options.wreck {
        wreck_at_speed(game, tick);
    }
    if let Some(rounds) = options.shoot_up {
        shoot_up(game, rounds, tick);
    }
    if options.fuel_check {
        fuel_check(game, tick);
    }
    if options.look != 0.0 || options.fire {
        game.combat.log_rounds = options.fire_rounds.is_some();
        // Stop, then swing the camera and watch the turret follow.
        let brake = Intent {
            hold_jump: true,
            ..Intent::default()
        };
        for _ in 0..60 {
            game.step(brake, tick);
        }
        let swing = 10;
        for i in 0..90 {
            // `--switch`: the weapon switch pressed as a player presses it
            // (Tab, the pad's right bumper), through the input and the
            // game's tick, to the vehicle's other gun (playtest 8).
            if options.switch && i == 0 {
                let mut input = input::Input::default();
                input.button(input::Action::SwitchWeapon, true);
                game.tick(&mut input, &config::CameraConfig::default(), false, tick);
            }
            let look = if i < swing {
                m2_math::glam::Vec2::new(options.look / swing as f32, 0.0)
            } else {
                m2_math::glam::Vec2::ZERO
            };
            // `--gunner`: put at the vehicle's next armed seat first (a
            // test's shortcut: no key moves her there in play).
            if options.gunner && i == 0 {
                game.combat.seat = 1;
            }
            let trigger = combat::Trigger {
                fire: options.fire && i == 89,
                ..combat::Trigger::default()
            };
            game.step(
                Intent {
                    look,
                    trigger,
                    ..brake
                },
                tick,
            );
            if i % 15 == 14
                && let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving)
            {
                let v = &game.scene.vehicles[i];
                // The hull's heading, for the turret's on the island.
                let heading =
                    v.id.zip(game.scene.world.as_ref())
                        .and_then(|(id, w)| w.physics.vehicle_transform(id))
                        .map_or(0.0, |at| {
                            let f = at.transform_vector3(m2_math::glam::Vec3::Z);
                            f.x.atan2(f.z)
                        });
                let island = (heading + v.turret).to_degrees().rem_euclid(360.0);
                eprintln!(
                    "drive: turret at {:.0} deg on the hull ({island:.0} deg on the island, hull {:.0}), gun raised {:.1} deg, camera yaw {:.0} deg, pitch {:.0} deg",
                    v.turret.to_degrees(),
                    heading.to_degrees().rem_euclid(360.0),
                    v.gun.to_degrees(),
                    game.scene
                        .player
                        .as_ref()
                        .map_or(0.0, |p| p.yaw.to_degrees().rem_euclid(360.0)),
                    game.scene
                        .player
                        .as_ref()
                        .map_or(0.0, |p| p.pitch.to_degrees())
                );
                for (a, &(yaw, pitch)) in v.spec.aimers.iter().zip(&v.aims) {
                    eprintln!(
                        "drive: turret {:08x} at {:.0} deg on the hull (arc {:.0}..{:.0}), raised {:.1} deg",
                        a.record.name,
                        yaw.to_degrees(),
                        a.record.yaw.0.to_degrees(),
                        a.record.yaw.1.to_degrees(),
                        pitch.to_degrees(),
                    );
                }
            }
        }
        if let Some(n) = options.fire_rounds {
            // Long enough for N shells at the slowest cannon read (45 a
            // minute), then the coax held.
            let shells = (n as f32 * 60.0 / 45.0 / tick).ceil() as usize + 30;
            let coax = (3.0 / tick).ceil() as usize;
            for k in 0..shells + coax {
                let trigger = combat::Trigger {
                    fire: k < shells,
                    aim: k >= shells,
                    ..combat::Trigger::default()
                };
                game.step(Intent { trigger, ..brake }, tick);
            }
            eprintln!("vfire: {n} shells' time and 3 s of the coax held");
        }
        if options.fire {
            describe_vehicle_fire(game);
        }
    }
    Ok(())
}

/// Where the gun of the vehicle she drives fired from: its muzzle on the
/// model, and where its flash is, on the model and in the world.
/// `--board`: she is put 0.6 m out from the front right door of the
/// parked vehicle nearest (of `--vehicle`'s, if given), looking at it,
/// presses the use key, sits a second, and presses it again to get out.
/// The game's log lines (`enter:`, `exit:`) say which entrance, seat and
/// exit the rules chose.
fn board_for_check(game: &mut Game, options: &Options, tick: f32) -> anyhow::Result<()> {
    let Some((i, at)) = board_stand(game, options, tick) else {
        if options.seat_check {
            eprintln!("seat-check: FAIL no parked vehicle with a gunner's own entrance");
            eprintln!("seat-check: RESULT FAIL");
        }
        return Ok(());
    };
    if options.seat_check {
        seat_check(game, tick, i, options.seat_stay);
        return Ok(());
    }
    board_pressed(game, options, tick, i, at)
}

/// The M151's gunner's seat and its `CameraTurret` record, as the data
/// and the 360 give them (#717's recipe): seat `1b217b8a`, 2.0 and 1.8
/// rad/s, yaw -1.25..1.25, pitch -0.19..0.85, keeps 0.95/0.91 and
/// 0.97/0.9.
const M151_GUNNER: (u32, m2_engine::seats::SeatCamera) = (
    0x1b21_7b8a,
    m2_engine::seats::SeatCamera {
        yaw_speed: 2.0,
        pitch_speed: 1.8,
        yaw: (-1.25, 1.25),
        pitch: (-0.19, 0.85),
        yaw_keep: [0.95, 0.91],
        pitch_keep: [0.97, 0.9],
        turret: None,
    },
);

/// `--seat-check`, standing at vehicle `i`'s gunner's own entrance
/// ([`board_stand`]): the use key with getting in locked, then unlocked;
/// her seat, its turret and camera record; the use key with getting out
/// locked, then unlocked. Prints `seat-check: PASS ...` or `FAIL ...` for
/// each and `seat-check: RESULT PASS` when all pass.
fn seat_check(game: &mut Game, tick: f32, i: usize, stay: bool) {
    let mut ok = true;
    let mut check = |pass: bool, what: String| {
        ok &= pass;
        eprintln!("seat-check: {} {what}", if pass { "PASS" } else { "FAIL" });
    };
    let use_key = Intent {
        use_pressed: true,
        ..Intent::default()
    };
    let label = game.scene.vehicles[i].spec.label.clone();
    let seating = game.scene.vehicles[i].spec.seating.clone();
    let Some((want, entrance)) = seating
        .as_deref()
        .and_then(m2_engine::seats::gunner_entrance)
    else {
        check(false, format!("the {label} has no gunner's own entrance"));
        eprintln!("seat-check: RESULT FAIL");
        return;
    };
    let seats = seating.as_deref().map_or(&[][..], |s| &s.seats[..]);
    let want_seat = seats[want].clone();
    let driving = |game: &Game| game.scene.player.as_ref().and_then(|p| p.driving);
    // Waits up to `limit` seconds for `done`.
    let wait = |game: &mut Game, limit: f32, done: &dyn Fn(&Game) -> bool| {
        let mut t = 0.0;
        while t < limit && !done(game) {
            game.step(Intent::default(), tick);
            t += tick;
        }
        done(game)
    };
    // Getting in locked (+0x44D clear): the use key seats her nowhere.
    game.seat_locks = [false, true, true];
    game.step(use_key, tick);
    let held_out = !wait(game, 2.0, &|g| driving(g).is_some());
    check(
        held_out,
        format!("enter lock: use at entrance {entrance:08x} with +0x44D clear leaves her out"),
    );
    // Unlocked: she gets in by the gunner's entrance, into the gunner's seat.
    game.seat_locks = [true; 3];
    game.step(use_key, tick);
    let boarded = wait(game, 6.0, &|g| {
        driving(g) == Some(i) && g.boarding.is_none()
    });
    let seat = game.ride.filter(|r| r.0 == i).map(|r| r.1);
    check(
        boarded && seat == Some(want_seat.name),
        format!(
            "boarded the {label} by entrance {entrance:08x}: seat {seat:08x?}, expected {:08x} ({:?})",
            want_seat.name,
            want_seat.role()
        ),
    );
    check(
        want_seat.role() == m2_engine::seats::Role::Gunner,
        format!("seat {:08x} is a gunner's seat", want_seat.name),
    );
    eprintln!(
        "seat-check: seat {:08x} turret {:08x?} camera {:?}",
        want_seat.name, want_seat.turret, want_seat.camera
    );
    check(
        want_seat.camera.is_some(),
        format!("seat {:08x} has its CameraTurret record", want_seat.name),
    );
    // Her seat's weapons' own models are loaded to stand at their
    // hardpoints ([`m2_engine::weapons::mount_models`]).
    let mounts = m2_engine::weapons::mount_models(&game.scene.vehicles[i].spec.armed);
    let loaded = mounts
        .iter()
        .filter(|(_, m)| game.scene.arsenal.by_model.contains_key(m))
        .count();
    eprintln!(
        "seat-check: weapon models at hardpoints {:x?}, {loaded} loaded",
        mounts
    );
    if !mounts.is_empty() {
        check(
            loaded == mounts.len(),
            format!("{loaded} of {} mounted weapon models loaded", mounts.len()),
        );
    }
    // A second of fire from her seat: its gun's counter goes down by the
    // rounds it fired (one a shot, `Gun_ShotLoop` 0x82283A10).
    let rounds = |g: &Game| {
        g.scene.vehicles[i]
            .seat_rounds(g.combat.seat, g.combat.vehicle_gun)
            .map(|(w, n)| (w.name.clone(), n, w.clip, w.rate_of_fire))
    };
    let before = rounds(game);
    let fire = Intent {
        trigger: combat::Trigger {
            fire: true,
            ..combat::Trigger::default()
        },
        ..Intent::default()
    };
    let mut held = 0.0;
    while held < 1.0 {
        game.step(fire, tick);
        held += tick;
    }
    let after = rounds(game);
    eprintln!("seat-check: her seat's gun before {before:?}, after 1 s of fire {after:?}");
    if let (Some((name, b, clip, rate)), Some((_, a, _, _))) = (&before, &after) {
        check(
            *b == *clip && *a < *b && (*b - *a) as f32 <= rate / 60.0 + 1.0,
            format!(
                "{name}: {b} of {clip} rounds, {a} after 1 s ({} fired, at most {:.1} at {rate} a minute)",
                b - a,
                rate / 60.0 + 1.0
            ),
        );
    }
    if stay {
        eprintln!("seat-check: RESULT {}", if ok { "PASS" } else { "FAIL" });
        return;
    }
    if label.to_ascii_lowercase().contains("m151") {
        check(
            want_seat.name == M151_GUNNER.0 && want_seat.camera == Some(M151_GUNNER.1),
            format!(
                "M151 gunner seat {:08x} and camera match 1b217b8a, 2.0/1.8 rad/s, yaw -1.25..1.25, pitch -0.19..0.85",
                want_seat.name
            ),
        );
    }
    // Getting out locked (+0x44E clear): the use key keeps her in.
    game.seat_locks = [true, false, true];
    game.step(use_key, tick);
    let kept_in = !wait(game, 2.0, &|g| driving(g).is_none());
    check(
        kept_in,
        "exit lock: use with +0x44E clear keeps her in".to_owned(),
    );
    // Unlocked: out.
    game.seat_locks = [true; 3];
    game.step(use_key, tick);
    let out = wait(game, 6.0, &|g| driving(g).is_none() && g.boarding.is_none());
    check(
        out,
        "exit: use with the locks clear gets her out".to_owned(),
    );
    eprintln!("seat-check: RESULT {}", if ok { "PASS" } else { "FAIL" });
}

/// `--board --seated`: as `--board`, with the clips of her getting in and
/// out played ([`boarding`]): pictures every quarter second while she
/// gets in, seated, and while she gets out (`<stem>-in-NN.ppm`,
/// `<stem>-out-NN.ppm`), and the door's angle and her place logged.
fn board_animated(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    options: &Options,
    install: &Install,
) -> anyhow::Result<()> {
    let tick = TICK.as_secs_f32();
    let mut h = hijack::Hijacks::start(install, None);
    let mut input = Input::default();
    let waited = Instant::now();
    while h.loading() && waited.elapsed() < Duration::from_secs(120) {
        h.tick(game, &mut input, tick);
        game.step(Intent::default(), tick);
    }
    let Some((i, at)) = board_stand(game, options, tick) else {
        return Ok(());
    };
    let stem = options
        .screenshot
        .as_ref()
        .and_then(|o| o.file_stem().and_then(|s| s.to_str()).map(str::to_owned))
        .unwrap_or_else(|| "board".to_owned());
    let shoot = |backend: &mut WgpuBackend, game: &mut Game, name: String| -> anyhow::Result<()> {
        let Some(out) = &options.screenshot else {
            return Ok(());
        };
        render(backend, game, fov, aspect, None)?;
        write_ppm(backend, &out.with_file_name(format!("{stem}-{name}.ppm")))
    };
    let log = |game: &Game, t: f32, phase: &str| {
        let v = &game.scene.vehicles[i];
        let her = game
            .scene
            .player
            .as_ref()
            .map(|p| at.inverse().transform_point3(p.character.position));
        let clip = game
            .scene
            .player
            .as_ref()
            .and_then(|p| p.model.as_ref())
            .and_then(|(_, r)| r.animator.current().map(|(c, ct)| (r.clips[c].hash, ct)));
        eprintln!(
            "board: {phase} t={t:.2} step {:?} swimming {} her local {:.2?} clip {clip:08x?} doors {:?}",
            game.boarding.as_ref().and_then(|b| b.step),
            game.scene.player.as_ref().is_some_and(|p| p.swimming()),
            her.map(|h| h.to_array()),
            v.door_turns
                .iter()
                .map(|d| (d.0, (d.2.to_degrees() * 10.0).round() / 10.0))
                .collect::<Vec<_>>()
        );
    };
    let use_key = Intent {
        use_pressed: true,
        ..Intent::default()
    };
    for (phase, press) in [("in", true), ("seated", false), ("out", true)] {
        if press {
            game.step(use_key, tick);
        }
        let mut t = 0.0;
        let mut shots = 0;
        let mut was_driving = true;
        // Until the boarding ends (and the door shuts), at most 6 s; a
        // second seated.
        while t < 6.0 {
            h.tick(game, &mut input, tick);
            game.step(Intent::default(), tick);
            h.seat(game, tick);
            t += tick;
            if t >= 0.25 * shots as f32 {
                log(game, t, phase);
                if phase != "seated" {
                    shoot(backend, game, format!("{phase}-{shots:02}"))?;
                }
                shots += 1;
            }
            let driving = game.scene.player.as_ref().and_then(|p| p.driving).is_some();
            if was_driving && !driving {
                eprintln!("board: out after {t:.2} s");
            }
            was_driving = driving;
            let done = game.boarding.is_none() && game.scene.vehicles[i].door_turns.is_empty();
            if (phase == "seated" && t >= 1.0) || (phase != "seated" && done && t > 0.3) {
                break;
            }
        }
        log(game, t, phase);
        eprintln!("board: {phase} took {t:.2} s");
    }
    shoot(backend, game, "end".to_owned())?;
    Ok(())
}

/// `--board`'s start: the parked vehicle nearest (of `--vehicle`'s), her
/// put 0.6 m out from its entrance (`--entrance`, else the front right
/// door), looking at it, landed; the vehicle and where it stands.
fn board_stand(
    game: &mut Game,
    options: &Options,
    tick: f32,
) -> Option<(usize, m2_math::glam::Mat4)> {
    use m2_math::glam::Vec3;
    let want = options.vehicle.as_deref().unwrap_or("");
    let here = game.focus();
    let world = game.scene.world.as_ref();
    let pick = game
        .scene
        .vehicles
        .iter()
        .enumerate()
        .filter(|(_, v)| v.spec.label.to_ascii_lowercase().contains(want))
        .filter(|(_, v)| !v.spec.entrances.is_empty())
        .filter(|(_, v)| {
            !options.seat_check
                || v.spec
                    .seating
                    .as_deref()
                    .and_then(m2_engine::seats::gunner_entrance)
                    .is_some()
        })
        .filter_map(|(i, v)| {
            let at = world?.physics.vehicle_transform(v.id?)?;
            Some((i, at, at.transform_point3(Vec3::ZERO).distance(here)))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2));
    let Some((i, at, _)) = pick else {
        eprintln!("board: no parked vehicle with entrance data");
        return None;
    };
    let spec = &game.scene.vehicles[i].spec;
    // `--seat-check`: the gunner's seat's own entrance.
    let gunner = options
        .seat_check
        .then(|| {
            spec.seating
                .as_deref()
                .and_then(m2_engine::seats::gunner_entrance)
        })
        .flatten();
    if let (Some((seat, e)), Some(s)) = (gunner, spec.seating.as_deref()) {
        eprintln!(
            "seat-check: the {}: gunner's seat {:08x} by its entrance {e:08x}",
            spec.label, s.seats[seat].name
        );
    }
    let right = options
        .entrance
        .or(gunner.map(|g| g.1))
        .unwrap_or_else(|| m2_assets::name_hash("entrance_front_right"));
    let &(e, local) = spec
        .entrances
        .iter()
        .find(|(e, _)| e.name == right)
        .or(spec.entrances.first())?;
    let label = spec.label.clone();
    for s in spec.seating.iter().flat_map(|s| s.seats.iter()) {
        eprintln!(
            "board: seat {:08x} {:?} usable {} hijackable {} links {:x?} entrances {:x?}",
            s.name,
            s.role(),
            s.player_use,
            s.hijackable,
            s.links,
            s.rows
                .iter()
                .filter(|r| r.can_enter)
                .map(|r| r.link_name)
                .collect::<Vec<_>>()
        );
    }
    for (e, p) in &spec.entrances {
        eprintln!(
            "board: entrance {:08x} at local {:.2?} hijack-only {} long-search {} dive {}",
            e.name,
            p.to_array(),
            e.params.hijack_only,
            e.params.long_search,
            e.params.use_dive
        );
    }
    let (door, centre) = (at.transform_point3(local), at.transform_point3(Vec3::ZERO));
    let off = options.board_off.unwrap_or(0.6);
    let mut stand = door + (door - centre).with_y(0.0).normalize_or_zero() * off;
    // Off a boat, out where the water is deepest (to swim there); she is
    // let swim before the use key (pressed as she lands, before her swim
    // has begun, it found her standing: the check run's first press).
    let swim = game.scene.vehicles[i].spec.is_boat() && off > 1.5;
    if swim && let Some(world) = game.scene.world.as_ref() {
        let physics = &world.physics;
        let depth = |p: Vec3| {
            let water = physics.water_at(p.x, p.z)?;
            let top = water + 50.0;
            let ground = physics
                .cast_ray(p.with_y(top), Vec3::NEG_Y, 600.0)
                .map(|(d, _)| top - d)?;
            Some((water, water - ground))
        };
        let best = (0..16)
            .filter_map(|k| {
                let a = k as f32 / 16.0 * std::f32::consts::TAU;
                let p = door + Vec3::new(a.sin(), 0.0, a.cos()) * off;
                depth(p).map(|(w, d)| (p.with_y(w), d))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((p, d)) = best {
            eprintln!("board: {d:.1} m of water {off} m off the entrance");
            stand = p;
        }
    }
    eprintln!(
        "board: the {label}: standing by entrance {:#010x} at local {:.2?}",
        e.name,
        local.to_array()
    );
    if let Some(p) = game.scene.player.as_mut() {
        p.drop_at(stand + Vec3::Y);
        let to = centre - stand;
        p.yaw = to.x.atan2(to.z);
        p.pitch = 0.0;
        p.facing = p.yaw;
    }
    for _ in 0..600 {
        if game
            .scene
            .player
            .as_ref()
            .is_some_and(|p| p.landed && (!swim || p.swimming()))
        {
            break;
        }
        game.step(Intent::default(), tick);
    }
    Some((i, at))
}

/// `--board` once she stands at the entrance: the use key, what her seat
/// lets her do, and the use key again.
fn board_pressed(
    game: &mut Game,
    options: &Options,
    tick: f32,
    i: usize,
    at: m2_math::glam::Mat4,
) -> anyhow::Result<()> {
    let marks = game.hud_info(None).entrance_markers;
    eprintln!(
        "board: {} entrance markers: {:?}",
        marks.len(),
        marks
            .iter()
            .map(|m| (m.role, at.inverse().transform_point3(m.at).to_array()))
            .collect::<Vec<_>>()
    );
    let use_key = Intent {
        use_pressed: true,
        ..Intent::default()
    };
    game.step(use_key, tick);
    let driving = game.scene.player.as_ref().and_then(|p| p.driving);
    eprintln!(
        "board: pressed use: in {:?}",
        driving.map(|d| &game.scene.vehicles[d].spec.label)
    );
    eprintln!(
        "board: her seat {:x?}, armed seat {}, HUD {:?}",
        game.ride.map(|r| r.1),
        game.combat.seat,
        game.hud_info(None).driving.map(|d| d.0)
    );
    if options.seat_check {
        let v = &game.scene.vehicles[i];
        let seat = game.ride.filter(|r| r.0 == i).and_then(|r| {
            let s = v.spec.seating.as_deref()?;
            s.seats.get(s.seat(r.1)?)
        });
        match seat {
            Some(s) => eprintln!(
                "seat-check: she sits in {:08x} ({:?}), aiming turret {:08x?}, its camera {:?}",
                s.name,
                s.role(),
                s.turret,
                s.camera
            ),
            None => eprintln!("seat-check: she sits in no seat of the {}", v.spec.label),
        }
    }
    // `--look`: the camera swung, and the turret her seat aims following
    // (to the end of its arc, at its pace).
    if options.look != 0.0 {
        let swing = 10;
        for k in 0..90 {
            let look = if k < swing {
                m2_math::glam::Vec2::new(options.look / swing as f32, 0.0)
            } else {
                m2_math::glam::Vec2::ZERO
            };
            game.step(
                Intent {
                    look,
                    ..Intent::default()
                },
                tick,
            );
            if k % 15 == 14 {
                let v = &game.scene.vehicles[i];
                let aims: Vec<String> = v
                    .spec
                    .aimers
                    .iter()
                    .zip(&v.aims)
                    .map(|(a, &(yaw, pitch))| {
                        format!(
                            "{:08x} at {:.0} deg (arc {:.0}..{:.0}) raised {:.1}",
                            a.record.name,
                            yaw.to_degrees(),
                            a.record.yaw.0.to_degrees(),
                            a.record.yaw.1.to_degrees(),
                            pitch.to_degrees()
                        )
                    })
                    .collect();
                eprintln!(
                    "board: main turret at {:.0} deg; her seat's turrets {aims:?}",
                    v.turret.to_degrees()
                );
            }
        }
    }
    // Fire with each of the guns the switch gives, and drive ahead: what
    // her seat lets her do.
    let start = game
        .scene
        .world
        .as_ref()
        .zip(game.scene.vehicles[i].id)
        .and_then(|(w, id)| w.physics.vehicle_transform(id))
        .map(|m| m.w_axis.truncate());
    for gun in 0..2 {
        let fired = |g: &Game| {
            let v = &g.scene.vehicles[i];
            (v.fired, v.mg_fired, g.combat.shots.values().sum::<u32>())
        };
        let before = fired(game);
        let mut pull = Intent::default();
        pull.trigger.fire = true;
        pull.movement.y = 1.0;
        for _ in 0..120 {
            game.step(pull, tick);
        }
        eprintln!(
            "board: gun {gun} ({}): fired (cannon, mg, shots) {:?} -> {:?}",
            game.combat.vehicle_gun,
            before,
            fired(game)
        );
        game.combat.vehicle_gun = (game.combat.vehicle_gun + 1) % 2;
    }
    let moved = game
        .scene
        .world
        .as_ref()
        .zip(game.scene.vehicles[i].id)
        .and_then(|(w, id)| w.physics.vehicle_transform(id))
        .map(|m| m.w_axis.truncate())
        .zip(start)
        .map(|(a, b)| a.distance(b));
    eprintln!("board: 4 s on the pedal moved it {moved:.2?} m");
    // Out, she is drawn from the first frame on (not landed she is not).
    let (mut out, mut unseen) = (0, 0);
    for k in 0..240 {
        game.step(if k == 0 { use_key } else { Intent::default() }, tick);
        if let Some(p) = game.scene.player.as_ref().filter(|p| p.driving.is_none()) {
            out += 1;
            unseen += u32::from(!p.landed);
        }
    }
    eprintln!(
        "board: out-check: {} {unseen} of {out} frames out of the vehicle without her",
        if out > 0 && unseen == 0 {
            "PASS"
        } else {
            "FAIL"
        }
    );
    if let (Some(p), Some(w)) = (&game.scene.player, &game.scene.world)
        && let Some(at) = game.scene.vehicles[i]
            .id
            .and_then(|id| w.physics.vehicle_transform(id))
    {
        let her = at.inverse().transform_point3(p.character.position);
        eprintln!(
            "board: pressed use again: driving {:?}, she stands at local {:.2?}",
            p.driving,
            her.to_array()
        );
    }
    Ok(())
}

fn describe_vehicle_fire(game: &Game) {
    let Some(v) = game
        .scene
        .player
        .as_ref()
        .and_then(|p| p.driving)
        .map(|i| &game.scene.vehicles[i])
    else {
        return;
    };
    // The gun chosen, and what the HUD's gun box counts for it
    // ([`gamehud::HudState::of`]: the machine gun's while it is chosen
    // and has a `WeaponUI`).
    let mg = v
        .machine_gun()
        .filter(|_| game.combat.vehicle_gun == 1)
        .and_then(|(w, left)| Some((w.ui?, left, w.clip)));
    eprintln!(
        "drive: fire: {} chosen; gun box {}",
        if game.combat.vehicle_gun == 1 {
            "machine gun"
        } else {
            "main gun"
        },
        match (mg, v.rounds()) {
            (Some((_, left, of)), _) => format!("machine gun, {left} of {of} rounds"),
            (None, Some(left)) => format!("cannon, {left} shells"),
            _ => "none".to_owned(),
        }
    );
    let body =
        v.id.zip(game.scene.world.as_ref())
            .and_then(|(id, w)| w.physics.vehicle_transform(id));
    let flash = game
        .combat
        .effects
        .iter()
        .rev()
        .find_map(|(e, ..)| match e {
            combat::Effect::Flash { at, size, .. } => Some((*at, *size)),
            _ => None,
        });
    match (v.spec.muzzle, body, flash) {
        (None, ..) => eprintln!("drive: fire: no gun (no muzzle on a turret)"),
        (Some(m), Some(body), Some((at, size))) => eprintln!(
            "drive: fire: muzzle {m:.2} on the model, turret at {:.0} deg, gun raised {:.1} deg; flash {size:.2} m at {:.2} on the model, {at:.2} in the world; {} shells, {} rockets flying",
            v.turret.to_degrees(),
            v.gun.to_degrees(),
            body.inverse().transform_point3(at),
            game.combat.shells(),
            game.combat
                .projectiles()
                .filter(|(what, ..)| matches!(what, combat::Flying::Rocket(_)))
                .count()
        ),
        // The game's own flash leaves none of the alpha's to place.
        (Some(m), _, None) => eprintln!(
            "drive: fire: muzzle {m:.2} on the model; {} of the game's flashes; {} shells",
            game.combat.flashes.0,
            game.combat.shells()
        ),
        (Some(m), None, _) => eprintln!("drive: fire: muzzle {m:.2}, vehicle not placed"),
    }
}

/// Stops the vehicle she drives and puts `rounds` rifle rounds (9
/// damage, a `Car` taking a fortieth) into it, one part after another at
/// each part's middle, as the game's soldiers would; then logs what its
/// parts came to: how many changed state and look, those thrown off, the
/// effects running, and its health.
fn shoot_up(game: &mut Game, rounds: u32, tick: f32) {
    let brake = Intent {
        hold_jump: true,
        ..Intent::default()
    };
    for _ in 0..60 {
        game.step(brake, tick);
    }
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("shoot-up: not driving");
        return;
    };
    let Some(body) = game.scene.vehicles[i]
        .id
        .and_then(|id| game.scene.world.as_ref()?.physics.vehicle_transform(id))
    else {
        return;
    };
    // Let its parts get their health from its template.
    game.step(brake, tick);
    let v = &mut game.scene.vehicles[i];
    let Some(dm) = v.spec.damage.clone() else {
        eprintln!("shoot-up: {} has no part states", v.spec.label);
        return;
    };
    let targets: Vec<m2_math::glam::Vec3> = (0..dm.boxes.len())
        .filter(|&k| Some(k) != v.parts.as_ref().and_then(|p| p.body))
        .filter_map(|k| dm.boxes[k].map(|(lo, hi)| (lo + hi) * 0.5))
        .collect();
    if targets.is_empty() {
        eprintln!("shoot-up: {} has no parts to hit", v.spec.label);
        return;
    }
    let start = v
        .parts
        .as_ref()
        .map(|p| p.state.clone())
        .unwrap_or_default();
    let looks_before = v.parts.as_ref().map(|p| p.hidden(&dm));
    let scale = v.spec.tuning.rounds.map_or(0.0, |r| r.bullet);
    for k in 0..rounds as usize {
        let at = body.transform_point3(targets[k % targets.len()]);
        v.hit_parts(body, at, 9.0);
        v.damage = (v.damage + 9.0 * scale).min(v.most_health() - 1.0);
    }
    // Five seconds: long enough for a car shot down to where it burns
    // to burn out.
    for _ in 0..300 {
        game.step(brake, tick);
    }
    let v = &game.scene.vehicles[i];
    let Some(p) = &v.parts else { return };
    let changed = p.state.iter().zip(&start).filter(|(a, b)| a != b).count();
    let looks_changed = looks_before.is_some_and(|h| h != p.hidden(&dm));
    eprintln!(
        "shoot-up: {} took {rounds} rounds over {} parts: {changed} of {} parts changed state, look changed {looks_changed}, {} thrown off lying, {} effects running, health {:.0}, wrecked {}",
        v.spec.label,
        targets.len(),
        dm.states.machines.len(),
        v.loose.len(),
        p.emitters(&dm).len(),
        v.health(),
        v.wrecked
    );
}

/// With `--fuel-check`: out of the wreck she drove, to the pickups its
/// death left, and logs what each gave (`fuel-check:` lines).
/// `--swim-check`: she is put in the nearest water over 4 m deep (looked
/// for in rings out to 600 m) and swims forward for 4 s walking, at her
/// pace and sprinting, through the game's tick; logs her speed each time.
/// `--cargo-check`: Xenia's El Grande profile (`elgrande-crates.md`) on
/// the first vehicle with cargo aboard (OilCon020's El Grande and its
/// crates), her at the wheel: standing 3 s, full throttle straight 6 s
/// (held to 11 m/s), a hard left turn at speed 2 s, hard braking (reverse
/// throttle) until it stops or 4 s, then standing 3 s. Each crate's shift
/// in the truck's frame from where it started is logged 4 times a
/// second, and at each phase's end the median and most shift of those
/// still aboard and how many have come off, as `cargo-check: <phase>:
/// median <m> m, max <m> m, <n> of <k> off`.
/// How long `--cargo-check` waits for a vehicle with cargo aboard after
/// she is put by one that might carry some, seconds.
const CARGO_WAIT: f32 = 60.0;

/// OilCon020's El Grande with the gun crates: its layer entity's name
/// (`vz_state_oilcon020`, guid 0xFA056, at about [2756, -34, -423]).
/// From samples. The q680g run went to the scripts' first marker instead,
/// [2632, -14, -998], 590 m from the truck, and it never streamed in.
const CARGO_TRUCK: &str = "GunPickup";

/// `--cargo-check`'s wait in the mission for a vehicle with cargo aboard
/// (the contract's layers put out OilCon020's El Grande and its crates):
/// each second, once a vehicle carries cargo it is time; before that,
/// she is put 8 m from an El Grande that is out, else from the contract's
/// truck where its layer has it ([`CARGO_TRUCK`]), else from the place the
/// scripts mark first, else from
/// the first vehicle, so the truck and its crates stream in; [`CARGO_WAIT`] s after, a `FAIL` with what was there.
#[derive(Debug, Default)]
struct CargoWait {
    t: f32,
    put_at: Option<f32>,
    /// When she was put at [`CARGO_APPROACH`] from the contract's truck.
    near_at: Option<f32>,
    done: bool,
}

/// How far from the contract's truck she is first put, metres: within its
/// `HibernationControl` reach (1.2 x 250 = 300 m: it comes out and its
/// springs settle it) but beyond its crates' (1.2 x 100 and 1.2 x 65), as
/// she comes up to it in Xenia cargo1 (the truck out with her 240 m away,
/// asleep 2.6 s after; the crates out at 120 and 78 m, 18 and 22 s later).
/// Once it sleeps she is put by it.
const CARGO_APPROACH: f32 = 200.0;

impl CargoWait {
    fn tick(
        &mut self,
        game: &mut Game,
        truck: Option<m2_math::glam::Vec3>,
        marks: &[m2_math::glam::Vec3],
        dt: f32,
    ) -> bool {
        use m2_math::glam::Vec3;
        if self.done {
            return false;
        }
        self.t += dt;
        let vehicles = &game.scene.vehicles;
        if (0..vehicles.len()).any(|i| {
            vehicles[i].id.is_some() && !vehicles[i].wrecked && game.scene.props.carrying(i)
        }) {
            self.done = true;
            eprintln!(
                "cargo-check: a vehicle has cargo aboard after {:.0} s",
                self.t
            );
            return true;
        }
        // Not before the contract's layers have had a moment.
        if self.put_at.is_none() && self.t >= 10.0 {
            // The El Grande if it is out; else the contract's truck where
            // its layer has it (so it and its crates stream in there);
            // else the place the scripts mark first; else the first
            // vehicle.
            let grande = vehicles
                .iter()
                .position(|v| v.id.is_some() && !v.wrecked && v.spec.label.contains("El Grande"));
            if grande.is_none()
                && self.near_at.is_none()
                && let Some(at) = truck
            {
                eprintln!(
                    "cargo-check: she is put {CARGO_APPROACH:.0} m from the contract's truck {CARGO_TRUCK} at {at:.0}"
                );
                if let Some(p) = game.scene.player.as_mut() {
                    p.driving = None;
                    p.drop_at(at + Vec3::X * CARGO_APPROACH + Vec3::Y * 2.0);
                }
                game.ride = None;
                game.on_foot = true;
                self.near_at = Some(self.t);
                return false;
            }
            // Come up to it: once it is out and asleep (or after
            // [`CARGO_WAIT`] s), she is put by it.
            if self.near_at.is_some_and(|t| self.t - t <= CARGO_WAIT)
                && !grande.is_some_and(|i| {
                    vehicles[i]
                        .id
                        .zip(game.scene.world.as_ref())
                        .is_some_and(|(id, w)| w.physics.vehicle_asleep(id))
                })
            {
                return false;
            }
            let to_mark = grande.is_none().then(|| marks.first().copied()).flatten();
            if let Some(at) = to_mark {
                eprintln!("cargo-check: she is put 8 m from the scripts' marker at {at:.0}");
                if let Some(p) = game.scene.player.as_mut() {
                    p.driving = None;
                    p.drop_at(at + Vec3::X * 8.0 + Vec3::Y * 2.0);
                }
                game.ride = None;
                game.on_foot = true;
                self.put_at = Some(self.t);
                return false;
            }
            let pick =
                grande.or_else(|| vehicles.iter().position(|v| v.id.is_some() && !v.wrecked));
            let at = pick.and_then(|i| {
                let id = vehicles[i].id?;
                let m = game.scene.world.as_ref()?.physics.vehicle_transform(id)?;
                Some((i, m.w_axis.truncate(), m.x_axis.truncate()))
            });
            match at {
                Some((i, at, side)) => {
                    eprintln!(
                        "cargo-check: she is put 8 m from the {} at {at:.0}",
                        vehicles[i].spec.label
                    );
                    if let Some(p) = game.scene.player.as_mut() {
                        p.driving = None;
                        p.drop_at(at + side.normalize_or(Vec3::X) * 8.0 + Vec3::Y);
                    }
                    game.ride = None;
                    game.on_foot = true;
                }
                None => eprintln!("cargo-check: no vehicle out yet at {:.0} s", self.t),
            }
            self.put_at = Some(self.t);
        }
        if self.put_at.is_some_and(|t| self.t - t > CARGO_WAIT) {
            self.done = true;
            let props = &game.scene.props;
            eprintln!(
                "cargo-check: FAIL no vehicle with cargo aboard {CARGO_WAIT} s after she was put by one ({} vehicles, {} props loaded on any, {} shown)",
                game.scene.vehicles.len(),
                props.cargo_places().len(),
                props.shown().count()
            );
        }
        false
    }
}

fn cargo_check(game: &mut Game, tick: f32) {
    use m2_math::glam::{Vec2, Vec3};
    let vehicles = &game.scene.vehicles;
    let Some(i) = (0..vehicles.len()).find(|&i| {
        vehicles[i].id.is_some() && !vehicles[i].wrecked && game.scene.props.carrying(i)
    }) else {
        eprintln!("cargo-check: FAIL no vehicle with cargo aboard");
        return;
    };
    let Some(id) = game.scene.vehicles[i].id else {
        return;
    };
    let label = game.scene.vehicles[i].spec.label.clone();
    if let Some(p) = game.scene.player.as_mut() {
        p.driving = Some(i);
        p.landed = true;
    }
    // A clear, level straight to drive (q680h drove its parked heading
    // into a tall rock 25 m on): its heading if that is clear, else the
    // first of seven others, the truck and its cargo turned to it where
    // it stands.
    if !cargo_clear_straight(game, i, id, &label) {
        return;
    }
    let local = |game: &Game| -> Vec<(u32, Vec3, bool)> {
        let Some(world) = game.scene.world.as_ref() else {
            return Vec::new();
        };
        let Some(at) = world.physics.vehicle_transform(id) else {
            return Vec::new();
        };
        let inv = at.inverse();
        // From the crates' bodies, not where they were last shown: the
        // first reading is taken right after the rigid move, before the
        // props follow (q680, 3d99c9b7: judged against the old place,
        // standing measured 39.85 m).
        game.scene
            .props
            .cargo_riding_now(&world.physics)
            .into_iter()
            .filter(|c| c.1 == i)
            .map(|(e, _, centre, aboard)| (e, inv.transform_point3(centre), aboard))
            .collect()
    };
    // Crates already off the truck when the check starts (q680 1555b736:
    // 0x11d39d fell off 17 s before, as the El Grande, now placed as
    // authored on its 10-degree slope, rose and settled where it was
    // parked) are not the check's to judge: logged, and left out of every
    // phase.
    let (start, before) = cargo_split_start(local(game));
    for e in &before {
        eprintln!(
            "cargo-check: {e:#x} was already off the {label} before the check began (while it stood where it was parked): not counted"
        );
    }
    let local = |game: &Game| -> Vec<(u32, Vec3, bool)> {
        local(game)
            .into_iter()
            .filter(|c| !before.contains(&c.0))
            .collect()
    };
    eprintln!(
        "cargo-check: the {label}, {} crates aboard ({} already off, not counted)",
        start.len(),
        before.len()
    );
    if !cargo_ground_slope(game, i, id, &label) {
        return;
    }
    // Each phase's fastest speed, its most turn from where it began and
    // its longest run with no wheel down (after the first second).
    let mut sane: Vec<Result<(), String>> = Vec::new();
    let yaw = |game: &Game| {
        game.scene
            .world
            .as_ref()
            .and_then(|w| w.physics.vehicle_transform(id))
            .map_or(0.0, |m| {
                let f = m.transform_vector3(Vec3::Z);
                f.x.atan2(f.z).to_degrees()
            })
    };
    let speed = |game: &Game| {
        game.scene
            .world
            .as_ref()
            .map_or(0.0, |w| w.physics.vehicle_speed(id))
    };
    let mut table = Vec::new();
    // Each phase's median and most shift of those aboard, how many off,
    // and how many in all: for the verdict.
    let mut ends: Vec<(&str, f32, f32, usize, usize)> = Vec::new();
    let every = ((0.25 / tick) as u32).max(1);
    for (phase, seconds) in [
        ("standing", 3.0f32),
        ("straight", 6.0),
        ("hard turn", 2.0),
        ("braking", 4.0),
        ("standing after", 3.0),
    ] {
        let ticks = (seconds / tick) as u32;
        let yaw0 = yaw(game);
        let (mut fastest, mut turned, mut air, mut longest) = (0.0f32, 0.0f32, 0u32, 0u32);
        for t in 0..ticks {
            let v = speed(game);
            let movement = match phase {
                "straight" => Vec2::new(0.0, if v < 11.0 { 1.0 } else { 0.0 }),
                "hard turn" => Vec2::new(-1.0, if v < 11.0 { 1.0 } else { 0.0 }),
                "braking" => Vec2::new(0.0, if v > 0.5 { -1.0 } else { 0.0 }),
                _ => Vec2::ZERO,
            };
            game.step(
                crate::player::Intent {
                    movement,
                    ..Default::default()
                },
                tick,
            );
            // Log only: the first steps after the move, each with its
            // speed and what the truck's body and wheels touch (q680
            // ee4254c5: it drifted at -2.0 m/s while standing).
            if phase == "standing" && t < CARGO_FIRST_STEPS {
                cargo_step_log(game, i, id, t + 1);
            }
            fastest = fastest.max(speed(game).abs());
            turned = turned.max(((yaw(game) - yaw0 + 540.0).rem_euclid(360.0) - 180.0).abs());
            let down = game
                .scene
                .world
                .as_ref()
                .map_or(0, |w| w.physics.vehicle_contacts(id).0);
            let settling = phase == "standing" && (t as f32) * tick < 1.0;
            air = if down == 0 && !settling { air + 1 } else { 0 };
            longest = longest.max(air);
            if t % every == 0 {
                let now = local(game);
                let shifts: Vec<String> = now
                    .iter()
                    .filter_map(|(e, p, aboard)| {
                        let s = start.iter().find(|s| s.0 == *e)?;
                        let d = *p - s.1;
                        Some(format!(
                            "{e:#x} {:+.2},{:+.2},{:+.2}{}",
                            d.x,
                            d.y,
                            d.z,
                            if *aboard { "" } else { " off" }
                        ))
                    })
                    .collect();
                eprintln!(
                    "cargo-check: {phase} {:.2} s, {:.1} m/s, yaw {:.0}, truck at {:.2}: {}",
                    t as f32 * tick,
                    speed(game),
                    yaw(game),
                    game.scene
                        .world
                        .as_ref()
                        .and_then(|w| w.physics.vehicle_transform(id))
                        .map_or(Vec3::NAN, |m| m.transform_point3(Vec3::ZERO)),
                    shifts.join("; ")
                );
            }
            if phase == "braking" && speed(game) < 0.5 && t as f32 * tick > 0.5 {
                break;
            }
        }
        let now = local(game);
        let mut aboard: Vec<f32> = now
            .iter()
            .filter(|c| c.2)
            .filter_map(|(e, p, _)| Some((*p - start.iter().find(|s| s.0 == *e)?.1).length()))
            .collect();
        let off = now.iter().filter(|c| !c.2).count();
        let (median, most) = median_and_most(&mut aboard);
        let line = format!(
            "{phase}: median {median:.2} m, max {most:.2} m, {off} of {} off (yaw {:.0} -> {:.0}, {:.1} m/s)",
            now.len(),
            yaw0,
            yaw(game),
            speed(game)
        );
        eprintln!("cargo-check: {line}");
        table.push(line);
        ends.push((phase, median, most, off, now.len()));
        sane.push(cargo_sane(phase, fastest, turned, longest as f32 * tick));
    }
    eprintln!("cargo-check: TABLE (shift from start in the truck's frame, of those still aboard)");
    for l in table {
        eprintln!("cargo-check:   {l}");
    }
    let verdict = sane.into_iter().find(Result::is_err).map_or_else(
        || cargo_verdict(&ends),
        |e| e.map_err(|why| format!("not a drive on its wheels: {why}")),
    );
    match verdict {
        Ok(()) => eprintln!(
            "cargo-check: PASS the crates kept still standing, stayed aboard driving straight, and slid as they went"
        ),
        Err(why) => eprintln!("cargo-check: FAIL {why}"),
    }
}

/// `--cargo-check`'s crates at its start split into those aboard (its
/// judged set) and the ids of those already off (fallen before the check
/// began, while the truck stood where it was parked).
fn cargo_split_start(
    crates: Vec<(u32, m2_math::glam::Vec3, bool)>,
) -> (Vec<(u32, m2_math::glam::Vec3, bool)>, Vec<u32>) {
    let (aboard, off): (Vec<_>, Vec<_>) = crates.into_iter().partition(|c| c.2);
    (aboard, off.into_iter().map(|c| c.0).collect())
}

/// How long `--cargo-settle-check` watches the parked truck, seconds:
/// Xenia settle3's window (20 s from the truck's first record).
const CARGO_SETTLE_WATCH: f32 = 20.0;
/// The most a crate may have moved on the bed from where it was loaded,
/// in the truck's frame, metres, judged by its place (its origin, as
/// Xenia settle3 read each crate's record position): settle3's 21 crates
/// moved 0.24 to 0.50 m (load-time depenetration, 0x11D3A0 the most).
const CARGO_SETTLE_MOST: f32 = 0.50;

/// `--cargo-settle-check` (it turns on `--mission`; start it with
/// `--skip-to OilCon020`): once the contract's truck has its cargo aboard
/// (as `--cargo-check` waits for it), the truck is left where it was
/// parked, nobody driving, for [`CARGO_SETTLE_WATCH`] s more. Logs each
/// crate's move on the bed from where it was loaded (the truck's frame)
/// and whether it is aboard, each second the truck's place, and at the
/// end each crate's line. `PASS` when every crate is aboard, none came off
/// before the watch began, and none moved more than
/// [`CARGO_SETTLE_MOST`] (Xenia settle3: none off, 0.24-0.50 m); else
/// `FAIL` with which.
fn cargo_settle_check(game: &mut Game, tick: f32) {
    use m2_math::glam::Vec3;
    let vehicles = &game.scene.vehicles;
    let Some(i) = (0..vehicles.len()).find(|&i| {
        vehicles[i].id.is_some() && !vehicles[i].wrecked && game.scene.props.carrying(i)
    }) else {
        eprintln!("cargo-settle-check: FAIL no vehicle with cargo aboard");
        return;
    };
    let Some(id) = game.scene.vehicles[i].id else {
        return;
    };
    let label = game.scene.vehicles[i].spec.label.clone();
    let read = |game: &Game| {
        game.scene
            .world
            .as_ref()
            .map(|w| game.scene.props.cargo_from_loaded(&w.physics, i, id))
            .unwrap_or_default()
    };
    let start = read(game);
    let before = start.iter().filter(|c| !c.2).count();
    eprintln!(
        "cargo-settle-check: the {label} parked with {} crates loaded, {before} already off",
        start.len()
    );
    let mut most: Vec<(u32, f32)> = start.iter().map(|c| (c.0, c.1)).collect();
    let steps = (CARGO_SETTLE_WATCH / tick) as u32;
    let every = (1.0 / tick).round().max(1.0) as u32;
    for k in 1..=steps {
        game.step(crate::player::Intent::default(), tick);
        for (e, d, _) in read(game) {
            if let Some(m) = most.iter_mut().find(|m| m.0 == e) {
                m.1 = m.1.max(d);
            }
        }
        if k % every == 0 {
            let at = game
                .scene
                .world
                .as_ref()
                .and_then(|w| w.physics.vehicle_transform(id))
                .map_or(Vec3::NAN, |m| m.w_axis.truncate());
            let off = read(game).iter().filter(|c| !c.2).count();
            eprintln!(
                "cargo-settle-check: {:.0} s: the {label} at {at:.2}, {off} off",
                k as f32 * tick
            );
            // Log only: whether the truck and each crate are asleep, and
            // each crate's offset from where it was loaded (the truck's
            // frame): what wakes the load.
            if let Some(w) = game.scene.world.as_ref() {
                let states: Vec<String> = game
                    .scene
                    .props
                    .cargo_states(&w.physics, i, id)
                    .into_iter()
                    .map(|(e, d, asleep)| {
                        let z = match asleep {
                            Some(true) => "asleep",
                            Some(false) => "awake",
                            None => "gone",
                        };
                        format!("{e:#x} {z} {:+.3},{:+.3},{:+.3}", d.x, d.y, d.z)
                    })
                    .collect();
                eprintln!(
                    "cargo-settle-check: {:.0} s: the {label} {}; on its bed: {}",
                    k as f32 * tick,
                    if w.physics.vehicle_asleep(id) {
                        "asleep"
                    } else {
                        "awake"
                    },
                    states.join("; ")
                );
            }
        }
    }
    let end = read(game);
    for (e, d, aboard) in &end {
        let m = most.iter().find(|m| m.0 == *e).map_or(*d, |m| m.1);
        eprintln!(
            "cargo-settle-check: {e:#x} moved {d:.2} m on the bed from where it was loaded (most {m:.2}){}",
            if *aboard { "" } else { ", OFF" }
        );
    }
    match cargo_settle_verdict(&end, &most, before) {
        Ok(()) => eprintln!(
            "cargo-settle-check: PASS all {} crates aboard the parked {label} for {CARGO_SETTLE_WATCH} s, none off before, most moved {:.2} m",
            end.len(),
            most.iter().map(|m| m.1).fold(0.0f32, f32::max)
        ),
        Err(why) => eprintln!("cargo-settle-check: FAIL {why}"),
    }
}

/// `--cargo-settle-check`'s verdict: every crate aboard at the end
/// (`end`), none off before the watch began (`before`), and none moved
/// more than [`CARGO_SETTLE_MOST`] from where it was loaded (`most`).
fn cargo_settle_verdict(
    end: &[(u32, f32, bool)],
    most: &[(u32, f32)],
    before: usize,
) -> Result<(), String> {
    if end.is_empty() {
        return Err("no crates loaded".into());
    }
    if before > 0 {
        return Err(format!("{before} already off before the watch began"));
    }
    let off: Vec<String> = end
        .iter()
        .filter(|c| !c.2)
        .map(|c| format!("{:#x}", c.0))
        .collect();
    if !off.is_empty() {
        return Err(format!(
            "{} came off the parked truck: {}",
            off.len(),
            off.join(", ")
        ));
    }
    let far: Vec<String> = most
        .iter()
        .filter(|m| m.1 > CARGO_SETTLE_MOST)
        .map(|m| format!("{:#x} {:.2} m", m.0, m.1))
        .collect();
    if !far.is_empty() {
        return Err(format!(
            "moved more than {CARGO_SETTLE_MOST} m on the bed: {}",
            far.join(", ")
        ));
    }
    Ok(())
}

/// How long after it is placed `--parked-car-sleeps-check` gives a parked
/// car or tank to be asleep, seconds: the 360's time to sleep for a body
/// that keeps still, 6 checks 0.2 s apart (0x824CE9C8; the world's
/// `highFrequencyDeactivationPeriod`, 0x820AA278) and one period more for
/// the first check (1.4 s), plus a second for one dropped onto its wheels
/// to settle (invented). A layer's car is added asleep, at 0 s.
const PARKED_SLEEP_BY: f32 = 2.4;
/// The most a parked car or tank may move from where it fell asleep while
/// `--parked-car-sleeps-check` watches it, metres: the 360's reference
/// distance (0.02 m, 0x820AA278) plus 3 cm for its springs (invented).
const PARKED_SLEEP_MOVE: f32 = 0.05;
/// How long `--parked-car-sleeps-check` watches, seconds from the first
/// parked vehicle placed.
const PARKED_SLEEP_WATCH: f32 = 20.0;
/// The most parked vehicles it watches (the first placed).
const PARKED_SLEEP_MOST: usize = 12;

/// One parked vehicle `--parked-car-sleeps-check` watches: when it was
/// placed (s), when and where it first fell asleep, and the most it has
/// moved from there.
#[derive(Clone, Debug)]
struct ParkedWatch {
    index: usize,
    label: String,
    placed: f32,
    asleep: Option<(f32, m2_math::glam::Vec3)>,
    moved: f32,
    awake_after: bool,
}

/// `--parked-car-sleeps-check` (it turns on `--mission`): every parked car
/// and tank a layer put out (one with a layer guid, no crew, not a boat or
/// a helicopter, nobody driving it), up to [`PARKED_SLEEP_MOST`], is
/// watched from when it is placed for [`PARKED_SLEEP_WATCH`] s from the
/// first. `PASS` when each was asleep within [`PARKED_SLEEP_BY`] s of being
/// placed and moved no more than [`PARKED_SLEEP_MOVE`] from where it fell
/// asleep; else `FAIL` with which.
#[derive(Default)]
struct ParkedSleep {
    t: f32,
    first: Option<f32>,
    watched: Vec<ParkedWatch>,
}

impl ParkedSleep {
    /// One step: true once it has judged.
    fn tick(&mut self, game: &Game, dt: f32) -> bool {
        self.t += dt;
        let Some(physics) = game.scene.world.as_ref().map(|w| &w.physics) else {
            return false;
        };
        let driven = game.scene.player.as_ref().and_then(|p| p.driving);
        for (i, v) in game.scene.vehicles.iter().enumerate() {
            let Some(id) = v.id else { continue };
            if self.watched.len() >= PARKED_SLEEP_MOST
                || self.watched.iter().any(|w| w.index == i)
                || v.wrecked
                || v.guid.is_none()
                || !v.crew.is_empty()
                || v.spec.is_boat()
                || v.spec.is_helicopter()
                || driven == Some(i)
                || physics.vehicle_transform(id).is_none()
            {
                continue;
            }
            eprintln!(
                "parked-car-sleeps-check: the {} ({:#x}) placed at {:.2} s",
                v.spec.label,
                v.guid.unwrap_or(0),
                self.t
            );
            self.first.get_or_insert(self.t);
            self.watched.push(ParkedWatch {
                index: i,
                label: v.spec.label.clone(),
                placed: self.t,
                asleep: None,
                moved: 0.0,
                awake_after: false,
            });
        }
        for w in &mut self.watched {
            let Some(id) = game.scene.vehicles.get(w.index).and_then(|v| v.id) else {
                continue;
            };
            let Some(at) = physics.vehicle_transform(id).map(|m| m.w_axis.truncate()) else {
                continue;
            };
            let asleep = physics.vehicle_asleep(id);
            match w.asleep {
                None if asleep => {
                    eprintln!(
                        "parked-car-sleeps-check: the {} asleep {:.2} s after it was placed",
                        w.label,
                        self.t - w.placed
                    );
                    w.asleep = Some((self.t, at));
                }
                Some((_, from)) => {
                    w.moved = w.moved.max(at.distance(from));
                    if !asleep && !w.awake_after {
                        w.awake_after = true;
                        eprintln!(
                            "parked-car-sleeps-check: the {} woke at {:.2} s",
                            w.label, self.t
                        );
                    }
                }
                None => {}
            }
        }
        let Some(first) = self.first else {
            if self.t > 60.0 {
                eprintln!("parked-car-sleeps-check: FAIL no parked car or tank placed in 60 s");
                return true;
            }
            return false;
        };
        if self.t - first < PARKED_SLEEP_WATCH {
            return false;
        }
        for w in &self.watched {
            eprintln!(
                "parked-car-sleeps-check: the {}: {}, moved {:.3} m{}",
                w.label,
                w.asleep
                    .map_or("never asleep".to_string(), |(t, _)| format!(
                        "asleep {:.2} s after placed",
                        t - w.placed
                    )),
                w.moved,
                if w.awake_after { ", woke again" } else { "" }
            );
        }
        match parked_sleep_verdict(&self.watched) {
            Ok(()) => eprintln!(
                "parked-car-sleeps-check: PASS all {} asleep within {PARKED_SLEEP_BY} s and within {PARKED_SLEEP_MOVE} m for {PARKED_SLEEP_WATCH} s",
                self.watched.len()
            ),
            Err(why) => eprintln!("parked-car-sleeps-check: FAIL {why}"),
        }
        true
    }
}

/// `--parked-car-sleeps-check`'s verdict on what it watched.
fn parked_sleep_verdict(watched: &[ParkedWatch]) -> Result<(), String> {
    if watched.is_empty() {
        return Err("no parked car or tank watched".into());
    }
    let mut bad = Vec::new();
    for w in watched {
        match w.asleep {
            None => bad.push(format!("the {} never slept", w.label)),
            Some((t, _)) if t - w.placed > PARKED_SLEEP_BY => bad.push(format!(
                "the {} slept {:.2} s after placed",
                w.label,
                t - w.placed
            )),
            Some(_) if w.moved > PARKED_SLEEP_MOVE => {
                bad.push(format!("the {} moved {:.3} m", w.label, w.moved));
            }
            Some(_) => {}
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(bad.join(", "))
    }
}

/// How many steps after the move `--cargo-check` logs one by one.
const CARGO_FIRST_STEPS: u32 = 10;

/// Logs `--cargo-check`'s truck `id` (vehicle `i`) after standing step
/// `n`: its speed and spin, its wheels down, each spring's squeeze, what
/// its body touches, and the speed of each crate still aboard. Log only.
fn cargo_step_log(game: &Game, i: usize, id: m2_engine::VehicleId, n: u32) {
    let Some(world) = game.scene.world.as_ref() else {
        return;
    };
    let physics = &world.physics;
    let (down, wheels) = physics.vehicle_contacts(id);
    let squeeze: Vec<String> = physics
        .vehicle_suspension(id)
        .iter()
        .map(|s| format!("{s:.3}"))
        .collect();
    let touching: Vec<String> = physics
        .vehicle_touching(id)
        .iter()
        .map(|(k, at, _)| format!("{k:?} at {at:.2}"))
        .collect();
    let crates: Vec<String> = game
        .scene
        .props
        .cargo_pieces(i)
        .into_iter()
        .filter_map(|d| Some(format!("{:.2}", physics.debris_velocity(d)?.0)))
        .collect();
    eprintln!(
        "cargo-check: step {n}: v {:.3}, spin {:.3}, wheels down {down} of {wheels}, springs squeezed [{}] m, touching [{}], crates [{}]",
        physics.vehicle_velocity(id),
        physics.vehicle_spin(id),
        squeeze.join(", "),
        touching.join("; "),
        crates.join("; ")
    );
}

/// Logs the ground under `--cargo-check`'s truck `id` (vehicle `i`) where
/// it now stands: the height under each corner of its hull's footprint,
/// and the ground's slope along it and across it, degrees. Log only.
fn cargo_ground_slope(game: &Game, i: usize, id: m2_engine::VehicleId, label: &str) -> bool {
    use m2_math::glam::Vec3;
    let Some(world) = game.scene.world.as_ref() else {
        return false;
    };
    let physics = &world.physics;
    let Some(m) = physics.vehicle_transform(id) else {
        return false;
    };
    let (lo, hi) = game.scene.vehicles[i].spec.hull;
    // Front left, front right, back left, back right (model +Z ahead).
    let corners = [(lo.x, hi.z), (hi.x, hi.z), (lo.x, lo.z), (hi.x, lo.z)]
        .map(|(x, z)| m.transform_point3(Vec3::new(x, lo.y, z)));
    let ground = corners.map(|c| {
        physics
            .cast_ray_fixed(c + Vec3::Y * 20.0, Vec3::NEG_Y, 60.0)
            .map(|(d, _)| c.y + 20.0 - d)
    });
    let [Some(fl), Some(fr), Some(bl), Some(br)] = ground else {
        eprintln!(
            "cargo-check: FAIL ground under the {label}'s corners: {ground:.2?} (one or more with none)"
        );
        return false;
    };
    let length = corners[0].with_y(0.0).distance(corners[2].with_y(0.0));
    let width = corners[0].with_y(0.0).distance(corners[1].with_y(0.0));
    let along = (((fl + fr) - (bl + br)) * 0.5).atan2(length).to_degrees();
    let across = (((fr + br) - (fl + bl)) * 0.5).atan2(width).to_degrees();
    eprintln!(
        "cargo-check: ground under the {label}'s corners (front left, front right, back left, back right) {fl:.2}, {fr:.2}, {bl:.2}, {br:.2}: slope {along:+.1} deg along it (up ahead +), {across:+.1} deg across it (up to the right +); hull bottom corners at {:.2}, {:.2}, {:.2}, {:.2}",
        corners[0].y, corners[1].y, corners[2].y, corners[3].y
    );
    let under: Vec<f32> = corners
        .iter()
        .zip([fl, fr, bl, br])
        .map(|(c, g)| c.y - g)
        .collect();
    if let Err(why) = cargo_hull_over_ground(&under) {
        eprintln!("cargo-check: FAIL the {label} {why}");
        return false;
    }
    true
}

/// How far a hull's bottom corner may sit under the ground it reads,
/// metres, before `--cargo-check` fails: its tyres' squeeze and a little
/// more.
const CARGO_HULL_UNDER: f32 = 0.3;

/// Whether the hull's bottom corners, each so far over the ground under
/// it (`over`, metres, under is negative), stand on it: none more than
/// [`CARGO_HULL_UNDER`] under.
fn cargo_hull_over_ground(over: &[f32]) -> Result<(), String> {
    match over.iter().copied().reduce(f32::min) {
        Some(least) if least < -CARGO_HULL_UNDER => Err(format!(
            "stands in the ground: its hull's bottom corners {over:.2?} m over the ground under them"
        )),
        _ => Ok(()),
    }
}

/// The sane range of `--cargo-check`'s drive: never faster than this,
/// m/s (its straight is held to 11), nor turned more than this on its
/// straight or standing, degrees, nor without a wheel on the ground more
/// than this many seconds running after the first second.
const CARGO_SANE_SPEED: f32 = 14.0;
const CARGO_SANE_YAW: f32 = 20.0;
const CARGO_SANE_AIRBORNE: f32 = 0.5;

/// Whether a phase of `--cargo-check`'s drive was a drive on its wheels:
/// its fastest speed (either way), how far it turned from where it began
/// (degrees; only a standing or straight phase is held to it), and its
/// longest run with no wheel down, seconds (q680 6d991f6e: no wheel down
/// any step, -24.6 and -84.4 m/s, turned 93 degrees on its straight).
fn cargo_sane(phase: &str, fastest: f32, turned: f32, airborne: f32) -> Result<(), String> {
    if fastest > CARGO_SANE_SPEED {
        return Err(format!(
            "{phase}: {fastest:.1} m/s, over {CARGO_SANE_SPEED}"
        ));
    }
    if matches!(phase, "standing" | "straight" | "standing after") && turned > CARGO_SANE_YAW {
        return Err(format!(
            "{phase}: turned {turned:.0} degrees, over {CARGO_SANE_YAW}"
        ));
    }
    if airborne > CARGO_SANE_AIRBORNE {
        return Err(format!(
            "{phase}: no wheel down for {airborne:.2} s running, over {CARGO_SANE_AIRBORNE}"
        ));
    }
    Ok(())
}

/// Where `--cargo-check` puts its truck: at `at`'s level place, upright
/// (no tilt or roll: what it stood on before doesn't come with it), its
/// origin `ride` over the ground at `ground` (its wheels on it, its
/// springs as its model has them: their rest, #766), heading `yaw`
/// (radians, from +z towards +x) turned `k` eighths.
fn cargo_upright(
    at: m2_math::glam::Vec3,
    ground: f32,
    ride: f32,
    yaw: f32,
    k: i32,
) -> m2_math::glam::Mat4 {
    use m2_math::glam::{Mat4, Quat, Vec3};
    Mat4::from_rotation_translation(
        Quat::from_rotation_y(yaw + k as f32 * std::f32::consts::FRAC_PI_4),
        Vec3::new(at.x, ground + ride, at.z),
    )
}

/// How long `--cargo-check`'s straight must be, level and open, metres:
/// its 6 s held to 11 m/s.
const CARGO_STRAIGHT: f32 = 40.0;

/// Finds `--cargo-check` a clear, level [`CARGO_STRAIGHT`] for vehicle
/// `i` (`id`): its own heading if clear, else the first clear one of the
/// seven others 45 degrees apart, to which the truck and what rides on it
/// are turned where they stand. A heading is clear when the ground under
/// a sample every 4 m stays within 1.5 m of the truck's and a 3.2 m wide,
/// 2.1 m tall box over each is free of every placed object and building
/// (as `--prop-limits-check`'s lane). False, with `cargo-check: FAIL no
/// clear straight`, if none is.
fn cargo_clear_straight(game: &mut Game, i: usize, id: m2_engine::VehicleId, label: &str) -> bool {
    use m2_math::glam::{Quat, Vec3};
    let Some(world) = game.scene.world.as_mut() else {
        return false;
    };
    let Some(m) = world.physics.vehicle_transform(id) else {
        return false;
    };
    let here = m.w_axis.truncate();
    let ahead = m
        .transform_vector3(Vec3::Z)
        .with_y(0.0)
        .normalize_or(Vec3::Z);
    // Snapped to the nearest of eight world headings, so the search is the
    // same from run to run (q680: eb5b8507 and the run before moved the
    // truck to different places from headings a few degrees apart).
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (ahead.x.atan2(ahead.z) / step).round() * step;
    let ahead = Vec3::new(snapped.sin(), 0.0, snapped.cos());
    let physics = &world.physics;
    // The truck's and its crates' footprint corners (model space of the
    // truck): every one must have ground under it where it is moved to.
    let (lo, hi) = game.scene.vehicles[i].spec.hull;
    let ride = game.scene.vehicles[i].spec.ride_height();
    let snapped_yaw = snapped;
    let inv = m.inverse();
    let mut corners: Vec<Vec3> = [(lo.x, lo.z), (hi.x, lo.z), (lo.x, hi.z), (hi.x, hi.z)]
        .iter()
        .map(|&(x, z)| Vec3::new(x, lo.y, z))
        .collect();
    for d in game.scene.props.cargo_pieces(i) {
        if let Some(at) = physics.debris_place(d) {
            corners.push(inv.transform_point3(at.w_axis.truncate()));
        }
    }
    // What stands fixed only: from above, a plain ray met the truck's own
    // bed and crates 2 m up, and the truck was moved 2 m into the ground
    // (q680 6d991f6e: its hull 2.1-2.4 m under the ground it read).
    let ground = |x: f32, z: f32, near: f32| {
        physics
            .cast_ray_fixed(Vec3::new(x, near + 20.0, z), Vec3::NEG_Y, 60.0)
            .map(|(d, _)| near + 20.0 - d)
    };
    let Some(floor) = ground(here.x, here.z, here.y) else {
        eprintln!("cargo-check: FAIL no clear straight (no ground under the {label})");
        return false;
    };
    // A clear, level straight from `from` (on the ground at `base`) along
    // `way`: the ground loaded and within 1.5 m of `base` every 4 m, and a
    // 3.2 m wide box over each free of placed objects and buildings.
    let clear = |from: Vec3, base: f32, way: Vec3| {
        (0..=((CARGO_STRAIGHT / 4.0) as i32)).all(|k| {
            let c = from + way * (5.0 + 4.0 * k as f32);
            let Some(y) = ground(c.x, c.z, base).filter(|y| (y - base).abs() <= 1.5) else {
                return false;
            };
            let c = Vec3::new(c.x, y, c.z);
            physics.box_clear(
                c + Vec3::new(-1.6, 0.4, -1.6),
                c + Vec3::new(1.6, 2.5, 1.6),
                |key| !matches!(key, m2_engine::StaticKey::Cell(_)),
            )
        })
    };
    let turned = |k: i32| Quat::from_rotation_y(k as f32 * std::f32::consts::FRAC_PI_4) * ahead;
    if let Some(k) = (0..8).find(|&k| clear(here, floor, turned(k))) {
        if k == 0 {
            eprintln!("cargo-check: the {label}'s own heading is clear for {CARGO_STRAIGHT} m");
            return true;
        }
        // Turned where it stands, upright on its wheels, its cargo with it.
        let target = cargo_upright(here, floor, ride, snapped_yaw, k);
        let turn = target * inv;
        {
            let (_, r, t) = target.to_scale_rotation_translation();
            world.physics.place_vehicle(id, t, r);
        }
        for d in game.scene.props.cargo_pieces(i) {
            if let Some(at) = world.physics.debris_place(d) {
                world.physics.move_debris(d, turn * at);
            }
        }
        eprintln!(
            "cargo-check: the {label} is turned {} degrees where it stands: its own heading is blocked, that one is clear for {CARGO_STRAIGHT} m",
            k * 45
        );
        return true;
    }
    // None here (q680 at a6fcbef0: on the waterfront): the nearest clear,
    // level straight on ground already loaded within 200 m, rings 20 m
    // apart, 16 places a ring, eight headings each; the place itself must
    // have ground under it and room for the truck. Truck and cargo are
    // moved there by one rigid move, as high over the ground as here.
    let mut found = None;
    // Places clear and level but with a truck or crate corner over no
    // ground (or ground not loaded yet).
    let mut ungrounded = 0;
    'rings: for r in (1..=10).map(|n| n as f32 * 20.0) {
        for a in 0..16 {
            let turn = Quat::from_rotation_y(a as f32 * std::f32::consts::TAU / 16.0);
            let at = here + turn * Vec3::Z * r;
            let Some(base) = ground(at.x, at.z, here.y) else {
                continue;
            };
            let spot = Vec3::new(at.x, base, at.z);
            if !physics.box_clear(
                spot + Vec3::new(-2.0, 0.4, -2.0),
                spot + Vec3::new(2.0, 3.0, 2.0),
                |key| !matches!(key, m2_engine::StaticKey::Cell(_)),
            ) {
                continue;
            }
            if let Some(k) = (0..8).find(|&k| clear(spot, base, turned(k))) {
                // Ground under every truck and crate corner there.
                let target = cargo_upright(spot, base, ride, snapped_yaw, k);
                let bare = corners
                    .iter()
                    .map(|&c| target.transform_point3(c))
                    .filter(|c| ground(c.x, c.z, c.y).is_none_or(|y| (y - c.y).abs() > 3.0))
                    .count();
                if bare > 0 {
                    ungrounded += 1;
                    continue;
                }
                found = Some((spot, base, k));
                break 'rings;
            }
        }
    }
    let Some((spot, base, k)) = found else {
        if ungrounded > 0 {
            eprintln!(
                "cargo-check: FAIL no ground under the move target: {ungrounded} clear, level places within 200 m had a truck or crate corner over no ground"
            );
            return false;
        }
        eprintln!(
            "cargo-check: FAIL no clear straight within 200 m: none of eight headings at the {label} ({here:.0}) or at any loaded place round it has {CARGO_STRAIGHT} m of level, open ground"
        );
        return false;
    };
    // Upright on its wheels on the ground there, heading as cleared: not
    // the tilt it stood with where it was (q680 5e4483a5: moved keeping it,
    // its hull's bottom corners read -0.10, 0.36, -0.33 and 0.13 m over
    // ground level within 0.03 m).
    let target = cargo_upright(spot, base, ride, snapped_yaw, k);
    let to = target.w_axis.truncate();
    let moved = target * inv;
    // Ground under every corner of the truck and under every crate where
    // they are moved to (q680 eb5b8507: moved onto no ground, the truck
    // fell 33 m in 2.75 s).
    let missing: Vec<Vec3> = corners
        .iter()
        .map(|&c| target.transform_point3(c))
        .filter(|c| ground(c.x, c.z, c.y).is_none_or(|y| (y - c.y).abs() > 3.0))
        .collect();
    if !missing.is_empty() {
        eprintln!(
            "cargo-check: FAIL no ground under the move target {to:.0}: {} of {} truck and crate corners have none within 3 m ({:.0?})",
            missing.len(),
            corners.len(),
            missing
        );
        return false;
    }
    {
        let (_, r, t) = target.to_scale_rotation_translation();
        world.physics.place_vehicle(id, t, r);
    }
    for d in game.scene.props.cargo_pieces(i) {
        if let Some(at) = world.physics.debris_place(d) {
            world.physics.move_debris(d, moved * at);
        }
    }
    eprintln!(
        "cargo-check: the {label} and its cargo are moved {:.0} m to {to:.0}, turned {} degrees from its own heading (now {:.0} degrees, from +z towards +x): a clear, level {CARGO_STRAIGHT} m straight",
        to.with_y(0.0).distance(here.with_y(0.0)),
        k * 45,
        (snapped_yaw + k as f32 * std::f32::consts::FRAC_PI_4).to_degrees()
    );
    true
}

/// `--cargo-check`'s verdict on its phases' ends (phase, median and most
/// shift of those aboard, how many off so far, how many in all), against
/// Xenia's crate runs (eg2, and block 2, `crates-hold.md`: 19 crates on
/// the El Grande, each a plain dynamic body under its gravity scaler, no
/// attach link). There they shift as physics starts and slide in the bed
/// from the first pull-away, so how far they move is **not** gated. What
/// is gated: none comes off standing, on a gentle straight or in a hard
/// brake; a hard turn may shed a few (Xenia: 4 of 19), but most stay (no
/// more than half off by the end).
fn cargo_verdict(ends: &[(&str, f32, f32, usize, usize)]) -> Result<(), String> {
    let at = |name: &str| ends.iter().find(|e| e.0 == name).copied();
    let (Some(still), Some(straight), Some(turn), Some(brake), Some(last)) = (
        at("standing"),
        at("straight"),
        at("hard turn"),
        at("braking"),
        at("standing after"),
    ) else {
        return Err("the drive ended before all its phases".into());
    };
    if still.4 == 0 {
        return Err("no crates aboard".into());
    }
    if still.3 > 0 {
        return Err(format!("{} came off standing", still.3));
    }
    if straight.3 > still.3 {
        return Err(format!(
            "{} came off driving straight",
            straight.3 - still.3
        ));
    }
    if brake.3 > turn.3 {
        return Err(format!("{} came off braking", brake.3 - turn.3));
    }
    if last.3 * 2 > last.4 {
        return Err(format!(
            "{} of {} came off: most should stay",
            last.3, last.4
        ));
    }
    Ok(())
}

/// The median and the most of `shifts` (0 for none), as the Xenia
/// table gives them: the upper middle of an even count.
fn median_and_most(shifts: &mut [f32]) -> (f32, f32) {
    shifts.sort_by(f32::total_cmp);
    (
        shifts.get(shifts.len() / 2).copied().unwrap_or(0.0),
        shifts.last().copied().unwrap_or(0.0),
    )
}

/// `--sink-check`: the first car loaded (no boat, no helicopter; parked
/// or, with nowhere to park by her, not) is put on water more than 6 m
/// deep near her with her at the wheel, and held
/// its `Buoyancy` delay (5 s without one) and 10 s more, its time under
/// the water logged each second; then the first helicopter likewise
/// (its delay 0), held 3 s, if one is loaded (else skipped, said so).
/// Each passes when it has sunk and she is no
/// longer in it while it stays whole (not wrecked), logging what she
/// lost. The car passes only near Xenia's ([`SINK_XENIA`], within
/// [`SINK_SLACK`]): put out 5.8 s after it went in, 100.4 lost, the car
/// alive. One line `sink-check: PASS` or `FAIL ...` at the end.
/// Xenia's car sinking with her at the wheel (`sinking.md`, run sink1:
/// Mattias 120 of 120, the Phoenix): put out 5.8 s after it went in,
/// 100.4 of her health lost.
const SINK_XENIA: (f32, f32) = (5.8, 100.4);
/// How near Xenia's the car's put-out must come: seconds, health.
const SINK_SLACK: (f32, f32) = (0.6, 1.0);

fn sink_check(game: &mut Game, tick: f32, jennifer: bool) {
    use m2_math::glam::Vec3;
    let mut fails: Vec<String> = Vec::new();
    let mut passed: Vec<String> = Vec::new();
    for (kind, heli, extra) in [("car", false, 10.0f32), ("helicopter", true, 3.0)] {
        let Some(world) = game.scene.world.as_ref() else {
            fails.push("no island".into());
            break;
        };
        let here = game.focus();
        // Any loaded vehicle of the kind, parked or not (with nowhere to
        // park by her, the loaded ones wait unplaced): the check places
        // it itself.
        let pick = game
            .scene
            .vehicles
            .iter()
            .position(|v| !v.wrecked && !v.spec.is_boat() && v.spec.is_helicopter() == heli);
        let Some(i) = pick else {
            if heli {
                eprintln!("sink-check: no helicopter model loaded here: its part is skipped");
            } else {
                fails.push(format!("no {kind} model loaded"));
            }
            continue;
        };
        let physics = &world.physics;
        let ground = |x: f32, z: f32| {
            let top = 600.0;
            physics
                .cast_ray(Vec3::new(x, top, z), Vec3::NEG_Y, 1200.0)
                .map(|(d, _)| top - d)
        };
        let Some(at) = crate::game::deep_spot(here, ground, |x, z| physics.water_at(x, z), 6.0)
        else {
            fails.push(format!("no water 6 m deep within 600 m of {here:.0}"));
            break;
        };
        let label = game.scene.vehicles[i].spec.label.clone();
        let after = world.index.template_db.buoyancy_for(&label).sink_after;
        eprintln!("sink-check: the {label} ({kind}) put in at {at:.1}, its delay {after} s");
        // On the water, at rest, her at the wheel.
        let world = game.scene.world.as_mut().expect("an island");
        let v = &mut game.scene.vehicles[i];
        if let Some(id) = v.id.take() {
            world.physics.remove_vehicle(id);
        }
        v.id = Some(world.physics.add_vehicle(&v.spec, at + Vec3::Y * 0.5, 0.0));
        if let Some(p) = game.scene.player.as_mut() {
            p.driving = Some(i);
            p.landed = true;
        }
        let ticks = ((after + extra) / tick) as u32;
        let every = ((1.0 / tick) as u32).max(1);
        let mut sunk_at = None;
        // As Xenia's run (Mattias, 120 of 120): her whole health 120, so
        // the loss isn't cut by a lower whole; with `--sink-jennifer` as
        // Jennifer's (100 of 100), where the clamp stops it.
        let whole = if jennifer { 100.0 } else { 120.0 };
        game.combat.max_hp = whole;
        game.combat.hp = whole;
        // As the scripts have it in play (`Player.SetHealthClamp`: Xenia's
        // Jennifer run was in a mission); this check runs no scripts.
        if jennifer {
            game.combat.health_clamp = true;
        }
        let mut lost = 0.0;
        let mut left = whole;
        // Her least health from going in to 2 s after she is out: her
        // health comes back after (the q760 run read 1.42: 1 and 0.42 of
        // it).
        let mut least = whole;
        let mut out_at = None;
        for t in 0..ticks {
            game.step(Intent::default(), tick);
            if out_at.is_none_or(|o| t < o + (2.0 / tick) as u32) {
                least = least.min(game.combat.hp);
            }
            if out_at.is_none()
                && game
                    .scene
                    .player
                    .as_ref()
                    .is_some_and(|p| p.driving != Some(i))
            {
                out_at = Some(t);
            }
            if t % every == 0 {
                eprintln!(
                    "sink-check: {:.0} s: {:.1} s a quarter under, sunk {}",
                    t as f32 * tick,
                    game.in_water(i),
                    game.sunk(i)
                );
            }
            if game.sunk(i) && sunk_at.is_none() {
                sunk_at = Some(t as f32 * tick);
                lost = whole - game.combat.hp;
                left = if jennifer { least } else { game.combat.hp };
                eprintln!(
                    "sink-check: {kind} put her out: {whole:.0} -> {left:.2} (clamp {})",
                    game.combat.health_clamp
                );
            }
        }
        let out = game
            .scene
            .player
            .as_ref()
            .is_none_or(|p| p.driving != Some(i));
        match sunk_at {
            Some(s) if out && game.scene.vehicles[i].wrecked => fails.push(format!(
                "{kind} sank at {s:.1} s but was wrecked (the 360's stays whole)"
            )),
            // Jennifer (Xenia: 100 -> 3.00): the clamp's floor, 3.
            Some(s) if out && !heli && jennifer && (left - 3.0).abs() > 0.01 => {
                fails.push(format!(
                    "{kind} sank at {s:.1} s, she is out at {left:.2} health (Xenia's Jennifer 3.00)"
                ))
            }
            Some(s) if out && !heli && !jennifer && (lost - SINK_XENIA.1).abs() > SINK_SLACK.1 => {
                fails.push(format!(
                    "{kind} sank at {s:.1} s, she is out but lost {lost:.1} (Xenia {})",
                    SINK_XENIA.1
                ))
            }
            Some(s) if out && !heli && (s - SINK_XENIA.0).abs() > SINK_SLACK.0 => fails.push(
                format!("{kind} put her out at {s:.1} s (Xenia {} s)", SINK_XENIA.0),
            ),
            Some(s) if out => passed.push(format!(
                "{kind} sank at {s:.1} s whole, she is out, {lost:.1} of her health lost"
            )),
            Some(s) => fails.push(format!("{kind} sank at {s:.1} s but she is still in it")),
            None => fails.push(format!("{kind} did not sink in {:.0} s", after + extra)),
        }
    }
    if fails.is_empty() {
        eprintln!("sink-check: PASS {}", passed.join("; "));
    } else {
        eprintln!(
            "sink-check: FAIL {} (passed: {})",
            fails.join("; "),
            passed.join("; ")
        );
    }
}

/// `--roof-check`: the first car loaded that burns is laid on its roof 20
/// m from her, nobody in it, and left. It passes when it catches fire 5 s
/// after it comes to lie still ([`m2_engine::durability::OnRoof`]) and is
/// then wrecked by its burning alone (a knock as it settles doesn't count
/// as burning). One line `roof-check: PASS` or
/// `FAIL ...` at the end.
fn roof_check(game: &mut Game, tick: f32) {
    use m2_math::glam::{Quat, Vec3};
    let here = game.focus();
    let pick = game.scene.vehicles.iter().position(|v| {
        !v.wrecked && v.spec.is_car() && v.spec.tuning.burns_below.is_some_and(|b| b > 0.0)
    });
    let (Some(i), Some(world)) = (pick, game.scene.world.as_mut()) else {
        eprintln!("roof-check: FAIL no car loaded that burns");
        return;
    };
    let v = &mut game.scene.vehicles[i];
    let at = here + Vec3::X * 20.0;
    let top = at.y + 50.0;
    let Some((d, _)) = world.physics.cast_ray(at.with_y(top), Vec3::NEG_Y, 200.0) else {
        eprintln!("roof-check: FAIL no ground at {at:.0}");
        return;
    };
    let floor = at.with_y(top - d);
    let label = v.spec.label.clone();
    if let Some(id) = v.id.take() {
        world.physics.remove_vehicle(id);
    }
    let id = world.physics.add_vehicle(&v.spec, floor, 0.0);
    world.physics.place_vehicle(
        id,
        floor + Vec3::Y * (v.spec.bounds.1.y + 0.2),
        Quat::from_rotation_z(std::f32::consts::PI),
    );
    v.id = Some(id);
    v.damage = 0.0;
    let below = v.spec.tuning.burns_below.unwrap_or_default();
    eprintln!("roof-check: the {label} laid on its roof at {floor:.1}");
    let (mut still, mut alight, mut gone) = (None, None, None);
    // Its time, its burning at 2 a second, and 10 s to come to rest.
    let ticks = ((10.0 + m2_engine::durability::ROOF_TIME + below * 0.5) / tick) as u32;
    for t in 0..ticks {
        game.step(Intent::default(), tick);
        let now = t as f32 * tick;
        let v = &game.scene.vehicles[i];
        if game.combat.lies_on_roof(id) {
            still.get_or_insert(now);
        }
        // Under its burning threshold, not merely hurt: settling on to its
        // roof knocks a point or two off it.
        let left = v.most_health() - v.damage;
        if left < below {
            alight.get_or_insert((now, left));
        }
        if v.wrecked {
            gone = Some(now);
            break;
        }
    }
    match (still, alight, gone) {
        (Some(s), Some((a, left)), Some(g))
            if (a - s - m2_engine::durability::ROOF_TIME).abs() < 0.1
                && (left - below).abs() < 0.6 =>
        {
            eprintln!(
                "roof-check: PASS the {label} lay still at {s:.1} s, caught fire at {a:.1} s with {left:.1} health left (burns below {below:.0}), wrecked at {g:.1} s"
            )
        }
        _ => eprintln!(
            "roof-check: FAIL the {label}: on its roof at {still:?} s, burning (s, health left) {alight:?}, below {below:.0}, wrecked at {gone:?} s"
        ),
    }
}

/// `--right-tank-check`: the check itself is [`right_tank_check::run`]; here
/// the island's tanks are parked first when none is loaded, waiting up to
/// 90 s.
fn right_tank(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    tick: f32,
) -> anyhow::Result<()> {
    if right_tank_check::pick(game).is_none() {
        let all = game.scene.catalogue.as_ref().map(|c| &c.vehicles);
        let tanks: Vec<m2_engine::CatalogueEntry> = (all.into_iter().flatten())
            .filter(|e| e.kind == "tank")
            .cloned()
            .collect();
        eprintln!("right-tank-check: parking {} tanks", tanks.len());
        if !tanks.is_empty() {
            game.park_more(tanks);
            let waited = Instant::now();
            while right_tank_check::pick(game).is_none()
                && waited.elapsed() < Duration::from_secs(90)
            {
                game.step(Intent::default(), tick);
                render(backend, game, fov, aspect, None)?;
            }
        }
    }
    right_tank_check::run(game);
    Ok(())
}

/// `--impact-check`: rounds fired straight down at the ground every 4 m
/// over 200 m round her (and at the water where there is any), each
/// struck as one of hers strikes the world ([`Combat::impact_probe`]):
/// one line per surface word met, how many rounds struck it, and whether
/// the particle table gave its effect (`by the table`) or the surface's
/// own pick did (`by its own pick`); then the vehicles' crash cues the
/// sound table gives for every pair of the scene's vehicles. For the
/// impact tables (#684): grass, dirt and water are seldom struck in play.
fn impact_check(game: &mut Game, tick: f32) {
    use m2_math::glam::Vec3;
    use std::collections::BTreeMap;
    let here = game.focus();
    let Some(world) = game.scene.world.as_ref() else {
        eprintln!("impact-check: FAIL no island");
        return;
    };
    let physics = &world.physics;
    let mut by: BTreeMap<String, (u32, u32)> = BTreeMap::new();
    for i in -50..=50 {
        for k in -50..=50 {
            let from = Vec3::new(
                here.x + i as f32 * 4.0,
                here.y + 300.0,
                here.z + k as f32 * 4.0,
            );
            let Some((t, _)) = physics.cast_ray(from, Vec3::NEG_Y, 1200.0) else {
                continue;
            };
            let (surface, by_table) = game.combat.impact_probe(physics, from, Vec3::NEG_Y, t);
            let word = m2_engine::surface::word(surface)
                .map_or_else(|| format!("{surface:08x}"), str::to_owned);
            let e = by.entry(word).or_default();
            e.0 += 1;
            e.1 += u32::from(by_table);
        }
    }
    for (word, (n, table)) in &by {
        eprintln!(
            "impact-check: {word}: {n} rounds, {table} by the table, {} by its own pick",
            n - table
        );
    }
    let db = &world.index.template_db;
    let key = |v: &crate::scene::ParkedVehicle| {
        crate::game::vehicle_sound_key(db, &v.spec.label, v.spec.model)
    };
    let (mut pairs, mut cued) = (0, 0);
    let vehicles = &game.scene.vehicles;
    for (a, va) in vehicles.iter().enumerate() {
        for vb in &vehicles[a + 1..] {
            pairs += 1;
            if let (Some(ka), Some(kb), Some(t)) = (key(va), key(vb), db.sound_table.as_ref())
                && t.either(ka, kb).is_some()
            {
                cued += 1;
            }
        }
    }
    eprintln!("impact-check: vehicle pairs {pairs}, {cued} with a crash cue");
    eprintln!(
        "impact-check: {} surface words met, {} decided by the table",
        by.len(),
        by.values().filter(|v| v.1 > 0).count()
    );
    car_into_car(game, tick);
}

/// `--impact-check`'s car-into-car hit: she takes the nearest land
/// vehicle if she is at no wheel (waiting up to 30 s for the parked ones),
/// then the car she drives is driven at
/// 8 m/s into another vehicle (the first other one loaded, put 10 m ahead
/// of it, still), 3 s. Logs `impact-check: car into car: the <a> into
/// the <b>: N vehicle contacts heard` (the heard ones log their own
/// `contact: the … met Vehicle(…)` lines).
fn car_into_car(game: &mut Game, tick: f32) {
    use m2_math::glam::{Vec2, Vec3};
    // Not at a wheel (the recipe's default spawn, no `--spawn`): she takes
    // the nearest land vehicle that stands, once the parked ones are in.
    if game
        .scene
        .player
        .as_ref()
        .is_some_and(|p| p.driving.is_none())
    {
        for _ in 0..(30.0 / tick) as u32 {
            if !game.scene.vehicles_loading() && game.parking_done() {
                break;
            }
            game.step(crate::player::Intent::default(), tick);
        }
        let here = game.focus();
        let pick = game.scene.world.as_ref().and_then(|world| {
            (game.scene.vehicles.iter().enumerate())
                .filter(|(_, v)| !v.wrecked && !v.spec.is_boat())
                .filter_map(|(i, v)| {
                    let at = world.physics.vehicle_transform(v.id?)?.w_axis.truncate();
                    Some((i, at.distance(here)))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });
        if let (Some(i), Some(p)) = (pick, game.scene.player.as_mut()) {
            p.driving = Some(i);
            p.landed = true;
            game.take_from_driver(i);
            eprintln!(
                "impact-check: car into car: she takes the {} (not at a wheel)",
                game.scene.vehicles[i].spec.label
            );
        }
    }
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("impact-check: car into car: FAIL she drives nothing (no land vehicle loaded)");
        return;
    };
    let Some(j) = (0..game.scene.vehicles.len()).find(|&j| {
        j != i && !game.scene.vehicles[j].wrecked && !game.scene.vehicles[j].spec.is_boat()
    }) else {
        eprintln!("impact-check: car into car: FAIL no other vehicle loaded");
        return;
    };
    let (Some(world), Some(a)) = (game.scene.world.as_mut(), game.scene.vehicles[i].id) else {
        return;
    };
    let Some(at) = world.physics.vehicle_transform(a) else {
        return;
    };
    let ahead = at
        .transform_vector3(Vec3::Z)
        .with_y(0.0)
        .normalize_or(Vec3::Z);
    let yaw = ahead.x.atan2(ahead.z);
    let spot = at.w_axis.truncate() + ahead * 10.0 + Vec3::Y * 0.5;
    let v = &mut game.scene.vehicles[j];
    if let Some(id) = v.id.take() {
        world.physics.remove_vehicle(id);
    }
    v.id = Some(world.physics.add_vehicle(&v.spec, spot, yaw));
    let before = game.combat.vehicle_contacts_heard;
    for _ in 0..(3.0 / tick) as u32 {
        let speed = game
            .scene
            .world
            .as_ref()
            .map_or(0.0, |w| w.physics.vehicle_speed(a));
        let intent = crate::player::Intent {
            movement: Vec2::new(0.0, if speed < 8.0 { 1.0 } else { 0.0 }),
            ..crate::player::Intent::default()
        };
        game.step(intent, tick);
    }
    eprintln!(
        "impact-check: car into car: the {} into the {}: {} vehicle contacts heard",
        game.scene.vehicles[i].spec.label,
        game.scene.vehicles[j].spec.label,
        game.combat.vehicle_contacts_heard - before
    );
}

fn swim_check(game: &mut Game, tick: f32) {
    use m2_math::glam::{Vec2, Vec3};
    let here = game.focus();
    let Some(world) = game.scene.world.as_ref() else {
        return;
    };
    let physics = &world.physics;
    let depth_at = |p: Vec3| {
        let water = physics.water_at(p.x, p.z)?;
        let top = water + 50.0;
        let ground = physics
            .cast_ray(p.with_y(top), Vec3::NEG_Y, 600.0)
            .map(|(d, _)| top - d)?;
        Some((water, water - ground))
    };
    let mut found = None;
    'rings: for r in (0..=600).step_by(20) {
        let n = (r / 5).max(1);
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            let p = here + Vec3::new(a.sin(), 0.0, a.cos()) * r as f32;
            if let Some((water, depth)) = depth_at(p)
                && depth > 4.0
            {
                found = Some((p.with_y(water), depth));
                break 'rings;
            }
        }
    }
    let Some((at, depth)) = found else {
        eprintln!("swim-check: no water over 4 m deep within 600 m of {here:.0}");
        return;
    };
    eprintln!("swim-check: water {depth:.1} m deep at {at:.1}");
    // Out toward the deepest water 15 m off.
    let heading = (0..16)
        .map(|k| k as f32 / 16.0 * std::f32::consts::TAU)
        .max_by(|a, b| {
            let d = |y: f32| {
                depth_at(at + Vec3::new(y.sin(), 0.0, y.cos()) * 15.0).map_or(0.0, |w| w.1)
            };
            d(*a).total_cmp(&d(*b))
        })
        .unwrap_or(0.0);
    if let Some(p) = game.scene.player.as_mut() {
        p.character.position = at;
        p.character.velocity = Vec3::ZERO;
        p.landed = true;
    }
    for _ in 0..60 {
        game.step(Intent::default(), tick);
    }
    let swimming = game.scene.player.as_ref().is_some_and(|p| p.swimming());
    eprintln!("swim-check: swimming {swimming}");
    for (label, walk, sprint) in [
        ("walk", true, false),
        ("pace", false, false),
        ("sprint", false, true),
    ] {
        let intent = Intent {
            movement: Vec2::new(0.0, 1.0),
            walk,
            sprint,
            ..Intent::default()
        };
        if let Some(p) = game.scene.player.as_mut() {
            p.character.position = at;
            p.yaw = heading;
            p.pitch = 0.0;
        }
        for _ in 0..10 {
            game.step(Intent::default(), tick);
        }
        let from = game
            .scene
            .player
            .as_ref()
            .map_or(Vec3::ZERO, |p| p.character.position);
        for _ in 0..(4.0 / tick) as u32 {
            game.step(intent, tick);
        }
        let p = game.scene.player.as_ref();
        let to = p.map_or(Vec3::ZERO, |p| p.character.position);
        eprintln!(
            "swim-check: {label}: {:.2} m/s, still swimming {}, weapons away {}",
            (to - from).with_y(0.0).length() / 4.0,
            p.is_some_and(|p| p.swimming()),
            p.is_some_and(|p| p.weapons_away())
        );
    }
}

/// `--ladder-check`: she walks to the nearest placed ladder's bottom and
/// climbs it with the use key and the stick, through the game's tick,
/// logging each rung. `hold` 0: up and off the top, then back on there
/// and down; else held up `hold` seconds and left on it.
fn ladder_check(game: &mut Game, hold: f32, tick: f32) {
    use m2_math::glam::{Vec2, Vec3};
    let here = game.focus();
    let Some(world) = game.scene.world.as_ref() else {
        return;
    };
    let found = game
        .ladders
        .nearest(&world.index, game.scene.source.as_mut(), here);
    let Some((object, ladder, place)) = found else {
        eprintln!("ladder-check: no ladder near {here:.0}");
        return;
    };
    let name = world
        .index
        .template_db
        .names
        .get(&world.index.objects[object].template)
        .cloned()
        .unwrap_or_default();
    eprintln!(
        "ladder-check: {name} (object {object}) {:.0} m away: bottom {:.2} top {:.2} ({:.2} m), facing {:.2}",
        place.distance(here),
        ladder.bottom,
        ladder.top,
        ladder.length(),
        ladder.facing
    );
    let face = |p: &mut crate::player::Player, f: Vec3| {
        p.yaw = f.x.atan2(f.z);
        p.pitch = 0.0;
        p.facing = p.yaw;
    };
    if let Some(p) = game.scene.player.as_mut() {
        p.drop_at(place - ladder.facing * 0.9 + Vec3::Y);
        face(p, ladder.facing);
    }
    let settle = |game: &mut Game| {
        for _ in 0..600 {
            if game.scene.player.as_ref().is_some_and(|p| p.landed) {
                break;
            }
            game.step(Intent::default(), tick);
        }
        for _ in 0..90 {
            game.step(Intent::default(), tick);
        }
    };
    settle(game);
    let feet = |game: &Game| {
        game.scene
            .player
            .as_ref()
            .map_or(Vec3::ZERO, |p| p.character.position)
    };
    eprintln!(
        "ladder-check: she stands at {:.2}, {:.2} m from the entrance",
        feet(game),
        feet(game).distance(place)
    );
    let use_key = Intent {
        use_pressed: true,
        ..Intent::default()
    };
    // Climbs with the stick at `stick` until she is off (or `limit` s).
    let climb = |game: &mut Game, stick: f32, limit: f32| {
        let push = Intent {
            movement: Vec2::new(0.0, stick),
            ..Intent::default()
        };
        let (mut t, mut rung) = (0.0, None);
        while t < limit && game.climb.is_some() {
            game.step(push, tick);
            t += tick;
            let now = game.climb.map(|c| c.climb.rung);
            if now.is_some() && now != rung {
                rung = now;
                eprintln!(
                    "ladder-check: {t:5.2} s rung {} feet y {:.2}",
                    now.unwrap_or(0),
                    feet(game).y
                );
            }
        }
        t
    };
    game.step(use_key, tick);
    if game.climb.is_none() {
        eprintln!("ladder-check: the use key didn't put her on it");
        return;
    }
    if hold > 0.0 {
        climb(game, 1.0, hold);
        eprintln!("ladder-check: left on it at {:.2}", feet(game));
        return;
    }
    let t = climb(game, 1.0, 120.0);
    // What she may stand on round the top: floor heights down from 2 m
    // over it, along the facing (-1.5..1.5 m) and across.
    if let Some(w) = game.scene.world.as_ref() {
        let side = Vec3::Y.cross(ladder.facing);
        let probe: Vec<String> = [-1.5f32, -0.75, 0.0, 0.42, 0.75, 1.5]
            .iter()
            .flat_map(|&a| [-0.75f32, 0.0, 0.75].map(|s| (a, s)))
            .map(|(a, s)| {
                let from = ladder.top + ladder.facing * a + side * s + Vec3::Y * 2.0;
                let hit = w.physics.cast_ray(from, -Vec3::Y, 6.0);
                format!(
                    "({a:+.2},{s:+.2}):{}",
                    hit.map_or("-".into(), |(d, _)| format!(
                        "{:+.2}",
                        from.y - d - ladder.top.y
                    ))
                )
            })
            .collect();
        eprintln!("ladder-check: floors round the top {}", probe.join(" "));
    }
    settle(game);
    let top = feet(game);
    eprintln!(
        "ladder-check: off the top after {t:.2} s, standing at {top:.2} ({:+.2} m from the top end)",
        top.y - ladder.top.y
    );
    // Back on from the top, facing the ladder's end behind her.
    if let Some(p) = game.scene.player.as_mut() {
        face(p, -ladder.facing);
    }
    game.step(use_key, tick);
    if game.climb.is_none() {
        eprintln!("ladder-check: the use key didn't put her on it at the top");
        return;
    }
    let t = climb(game, -1.0, 120.0);
    settle(game);
    let bottom = feet(game);
    eprintln!(
        "ladder-check: off the bottom after {t:.2} s, standing at {bottom:.2} ({:+.2} m from the bottom end)",
        bottom.y - ladder.bottom.y
    );
}

fn fuel_check(game: &mut Game, tick: f32) {
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("fuel-check: not driving");
        return;
    };
    let v = &game.scene.vehicles[i];
    let (label, wrecked) = (v.spec.label.clone(), v.wrecked);
    let from = v.guid.unwrap_or(0x4000_0000 | i as u32);
    for _ in 0..30 {
        game.step(Intent::default(), tick);
    }
    let left: Vec<_> = game
        .scene
        .flights
        .pickups()
        .iter()
        .filter(|p| p.from == from)
        .copied()
        .collect();
    eprintln!(
        "fuel-check: {label} wrecked {wrecked}: left {} pickups: {:?}",
        left.len(),
        left.iter()
            .map(|p| (p.what.template, p.what.fuel, p.at))
            .collect::<Vec<_>>()
    );
    if let (Some(world), Some(player)) = (game.scene.world.as_ref(), game.scene.player.as_mut()) {
        game::get_out(&world.physics, &game.scene.vehicles[i], None, player);
    }
    for p in left {
        let before = game.earned.iter().map(|e| e.1).sum::<u32>();
        if let Some(player) = game.scene.player.as_mut() {
            player.drop_at(p.at + m2_math::glam::Vec3::Y * 0.5);
        }
        for _ in 0..60 {
            game.step(Intent::default(), tick);
        }
        let gone = !game
            .scene
            .flights
            .pickups()
            .iter()
            .any(|q| q.key() == p.key());
        let fuel = game.earned.iter().map(|e| e.1).sum::<u32>() - before;
        eprintln!(
            "fuel-check: at {:.1}: taken {gone}, fuel earned {fuel}",
            p.at
        );
    }
}

/// `--wreck-rider-check` (it turns on `--drive`): she is seated in the
/// car she drives, then in a Ridgeline and a semi if their models are
/// loaded (each put where she is, whole). Each is wrecked through the
/// vehicles' own damage ([`combat::Combat::kill_vehicle`]) at full
/// health and her death exit watched until she is up (12 s at most,
/// [`combat::DeathExit`]). Each passes if her health is unchanged, her
/// ragdoll went live within two of the 360's frames, its launch was 10
/// m/s level away from the vehicle ([`game::death_launch`]), and she got
/// up; how high and far she went and when she rose are printed against
/// Xenia's (+2.81 m, 8.75 m, 2.7 s), not gated. One
/// `wreck-rider-check: PASS` or `FAIL ...` line.
fn wreck_rider_check(game: &mut Game, tick: f32) {
    use m2_math::glam::Vec3;
    let Some(first) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("wreck-rider-check: FAIL she drives nothing");
        return;
    };
    let mut picks = vec![first];
    for name in ["Ridgeline", "Semi"] {
        if let Some(i) = game
            .scene
            .vehicles
            .iter()
            .position(|v| !v.wrecked && v.spec.label.contains(name))
            .filter(|i| !picks.contains(i))
        {
            picks.push(i);
        }
    }
    let (mut passed, mut fails) = (Vec::new(), Vec::new());
    for i in picks {
        let label = game.scene.vehicles[i].spec.label.clone();
        // Put where she is (on the ground), whole, her at the wheel.
        let here = game.focus();
        if let Some(world) = game.scene.world.as_mut() {
            let v = &mut game.scene.vehicles[i];
            if v.wrecked {
                fails.push(format!("the {label} is already a wreck"));
                continue;
            }
            if i != first || v.id.is_none() {
                if let Some(id) = v.id.take() {
                    world.physics.remove_vehicle(id);
                }
                v.id = Some(
                    world
                        .physics
                        .add_vehicle(&v.spec, here + Vec3::Y * 0.5, 0.0),
                );
            }
        }
        if let Some(p) = game.scene.player.as_mut() {
            p.driving = Some(i);
            p.landed = true;
        }
        game.ride = None;
        for _ in 0..(1.5 / tick) as u32 {
            game.step(Intent::default(), tick);
        }
        game.combat.death_exit_done = None;
        let hp = game.combat.hp;
        game.on_foot = true;
        if let Some(world) = game.scene.world.as_mut() {
            let v = &mut game.scene.vehicles[i];
            game.combat.kill_vehicle(&mut world.physics, v, i);
        }
        eprintln!("wreck-rider-check: the {label} wrecked under her at {hp:.1} health");
        let mut done = None;
        let every = ((0.1 / tick).round() as u32).max(1);
        let half = ((0.5 / tick).round() as u32).max(1);
        let mut last_root: Option<Vec3> = None;
        for k in 0..(12.0 / tick) as u32 {
            game.step(Intent::default(), tick);
            // Each half second her limp body is down: where its root is,
            // how far it moved in that half second, how far it lies from
            // the wreck's hull, and what each limb touches (v vehicle, o
            // her own limb, g ground, w other fixed collision, d a loose
            // body: debris, prop body, goods or pickup, r another ragdoll).
            if k % half == 0
                && let (Some(p), Some(w)) = (game.scene.player.as_ref(), game.scene.world.as_ref())
                && let Some(doll) = p.ragdoll
                && let Some(root) = crate::npc::limp_root(&w.physics, doll)
            {
                let hull = game.scene.vehicles[i]
                    .id
                    .and_then(|id| w.physics.vehicle_body_box(id))
                    .map_or(f32::NAN, |(lo, hi)| root.clamp(lo, hi).distance(root));
                let moved = last_root.replace(root).map_or(0.0, |q| q.distance(root));
                let limbs: Vec<String> = w
                    .physics
                    .ragdoll_limb_contacts(doll)
                    .iter()
                    .filter(|l| !l.2.is_empty() || l.1 >= 0.2)
                    .map(|l| format!("{}:{:.2}{}", l.0, l.1, l.2))
                    .collect();
                eprintln!(
                    "wreck-rider-check: {:.1} s: her limp root at {root:.2}, moved {moved:.2} m in 0.5 s, {hull:.2} m from the wreck's hull; limbs (index:speed m/s, touching) {}",
                    k as f32 * tick,
                    limbs.join(" ")
                );
            }
            // Her limp body's root each tenth of a second.
            if k % every == 0
                && let Some(p) = game.scene.player.as_ref()
            {
                let root = p
                    .ragdoll
                    .zip(game.scene.world.as_ref())
                    .and_then(|(id, w)| crate::npc::limp_root(&w.physics, id));
                eprintln!(
                    "wreck-rider-check: {:.1} s: she is at {:.2}, her limp body's root at {}, down {}",
                    k as f32 * tick,
                    p.character.position,
                    root.map_or("-".to_owned(), |r| format!("{r:.2}")),
                    p.down
                );
            }
            if let Some(d) = game.combat.death_exit_done.take() {
                done = Some(d);
                break;
            }
        }
        // Two of the 360's frames.
        const LIVE_BY: f32 = 2.0 / 30.0;
        match done {
            None => fails.push(format!("the {label}: no death exit seen in 12 s")),
            Some(d) => {
                let level = d.launch.with_y(0.0);
                let away = (d.out - d.vehicle).with_y(0.0).normalize_or_zero();
                let (out, up) = (
                    crate::game::DEATH_EXIT_LAUNCH * crate::game::DEATH_EXIT_ANGLE.cos(),
                    crate::game::DEATH_EXIT_LAUNCH * crate::game::DEATH_EXIT_ANGLE.sin(),
                );
                let by_rule = (level.length() - out).abs() <= 0.01
                    && (d.launch.y - up).abs() <= 0.01
                    && level.normalize_or_zero().dot(away) > 0.999;
                let line = format!(
                    "the {label}: launch {:.2} ({}), ragdoll live {}, peak +{:.2} m at {:.2} s, {:.2} m out, up {} (Xenia: +2.81 m at 0.6 s, 8.75 m, up 2.7 s; recorded, not gated), health {:.1} -> {:.1}",
                    d.launch,
                    if by_rule {
                        "by the rule"
                    } else {
                        "NOT by the rule"
                    },
                    d.live_at
                        .map_or("never".to_owned(), |t| format!("at {t:.3} s")),
                    d.peak,
                    d.peak_at,
                    d.lay,
                    d.up_at
                        .map_or("not in 10 s".to_owned(), |t| format!("at {t:.2} s")),
                    d.hp,
                    d.hp_up
                );
                let ok = (d.hp_up - d.hp).abs() < 0.01
                    && d.live_at.is_some_and(|t| t <= LIVE_BY + 1e-4)
                    && by_rule
                    && d.up_at.is_some();
                if ok {
                    passed.push(line);
                } else {
                    fails.push(line);
                }
            }
        }
        // Back on her feet for the next.
        for _ in 0..(1.0 / tick) as u32 {
            game.step(Intent::default(), tick);
        }
    }
    if fails.is_empty() {
        eprintln!("wreck-rider-check: PASS {}", passed.join("; "));
    } else {
        eprintln!(
            "wreck-rider-check: FAIL {} (passed: {})",
            fails.join("; "),
            passed.join("; ")
        );
    }
}

/// The 360's car wreck in Xenia (a Phoenix shot dead, GodMode off, the
/// hero 5.9 m from its middle): the car rose 5.3 m at 1.1 s, landed
/// 16.4-16.6 m off (its last samples; landed 11.0-15.6, see
/// [`XENIA_WRECK_LANDS`]); she lost 74.6 and slid 1.7 m. Its speed is
/// phys8a's the step after the explosions ([`XENIA_NEXT_SPEED`]; the
/// differenced 17-18 m/s is not a body speed).
const XENIA_WRECK: (f32, f32, f32, f32) = (5.3, 16.5, XENIA_NEXT_SPEED, 74.6);

/// The vehicle `--wreck-blast-check` wrecks unless `--vehicle` names
/// another: Xenia's phys3-6 runs, whose bands it is judged by, wrecked a
/// Phoenix.
const WRECK_BLAST_VEHICLE: &str = "phoenix";

/// The template whose car `--wreck-blast-check` wrecks: Xenia's
/// phys3-6 Phoenix, 2500 kg. Its model is `global_veh_phoenix_body`; the
/// catalogue's `civ_veh_car_phoenix` is "Phoenix (crappy)"'s, 2000 kg
/// (q728k drove that one, the first catalogue label with "phoenix").
const WRECK_BLAST_TEMPLATE: &str = "Phoenix";

/// The model `--wreck-blast-check` must wreck when it picks its own
/// vehicle ([`WRECK_BLAST_TEMPLATE`]'s), else none asked.
fn wreck_blast_model(game: &Game, options: &Options) -> Option<u32> {
    if !options.wreck_blast_check || options.vehicle.as_deref() != Some(WRECK_BLAST_VEHICLE) {
        return None;
    }
    game.scene
        .world
        .as_ref()?
        .index
        .template_db
        .get(WRECK_BLAST_TEMPLATE)?
        .model
}

/// Where `--wreck-blast-check` wrecks its car, level (x, z): where
/// Xenia's phys3-8 wrecked theirs, the Phoenix parked at the OilCon020
/// start (phys8a: body at (2653.789, -13.786, -996.733) as it stood).
/// Run with `--spawn 2654,-997` so the world round it is loaded.
const WRECK_SPOT: (f32, f32) = (2653.8, -996.7);

/// How Xenia's Phoenix stood there, its turn (x, y, z, w): facing -137.5
/// degrees (from +z towards +x). Its wrecks always landed along that,
/// bearing -126 to -153 degrees, whichever side she stood
/// (car-blast-source.md, "Wreck landing spread": yaw quat (~0, -0.932,
/// ~0, 0.362)).
const WRECK_TURN: (f32, f32, f32, f32) = (0.0, -0.932, 0.0, 0.362);

/// How far out `--wreck-blast-check` logs the ground and what stands
/// round its spot, metres: Xenia's wrecks land 11-15.6 m out.
const WRECK_PATH: f32 = 16.0;

/// Puts vehicle `id` (which she drives) at [`WRECK_SPOT`] for
/// `--wreck-blast-check`: upright on its wheels on the ground there, its
/// heading kept, still; then holds it still until the world has no loads
/// pending (at least 1 s, at most 10 s). Logs, along eight headings, the
/// ground 4, 8, 12 and 16 m out against the car's, and each placed object
/// or building of 1 m or more within [`WRECK_PATH`] (log only: the flight
/// is judged by its own numbers). False, with `wreck-blast-check: FAIL`,
/// when there is no ground at the spot.
fn wreck_at_spot(game: &mut Game, id: m2_engine::VehicleId, label: &str, tick: f32) -> bool {
    use m2_math::glam::{Quat, Vec3};
    let Some(i) = game.scene.vehicles.iter().position(|v| v.id == Some(id)) else {
        return false;
    };
    let ride = game.scene.vehicles[i].spec.ride_height();
    let (x, z) = WRECK_SPOT;
    let ground_at = |game: &Game, x: f32, z: f32| {
        let physics = &game.scene.world.as_ref()?.physics;
        physics
            .cast_ray(Vec3::new(x, 400.0, z), Vec3::NEG_Y, 800.0)
            .map(|(d, _)| 400.0 - d)
    };
    let Some(base) = ground_at(game, x, z) else {
        eprintln!(
            "wreck-blast-check: FAIL no ground at the wreck spot ({x}, {z}): run with --spawn 2654,-997"
        );
        return false;
    };
    let Some(world) = game.scene.world.as_mut() else {
        return false;
    };
    let to = Vec3::new(x, base + ride + 0.05, z);
    let (qx, qy, qz, qw) = WRECK_TURN;
    world
        .physics
        .place_vehicle(id, to, Quat::from_xyzw(qx, qy, qz, qw).normalize());
    eprintln!(
        "wreck-blast-check: the {label} put upright at Xenia's wreck spot {to:.2} (ground {base:.2}), facing {:.1} deg as Xenia's",
        2.0 * qy.atan2(qw).to_degrees()
    );
    let waited = Instant::now();
    let mut k = 0u32;
    loop {
        if let Some(w) = game.scene.world.as_mut() {
            w.physics.set_vehicle_velocity(id, Vec3::ZERO);
            w.physics.set_vehicle_spin(id, Vec3::ZERO);
        }
        game.step(Intent::default(), tick);
        k += 1;
        let pending = game.scene.world.as_ref().map_or(0, |w| w.stats().pending);
        if (k as f32 * tick >= 1.0 && pending == 0) || waited.elapsed() > Duration::from_secs(10) {
            eprintln!(
                "wreck-blast-check: waited {:.1} s at the spot, {pending} loads pending",
                k as f32 * tick
            );
            break;
        }
    }
    // The ground as read before the car stood there (a ray at the spot
    // now meets its roof: q728p read the paths 1.5 m below it).
    for h in 0..8 {
        let way = Quat::from_rotation_y(h as f32 * std::f32::consts::FRAC_PI_4) * Vec3::Z;
        let heights: Vec<String> = [4.0, 8.0, 12.0, 16.0]
            .iter()
            .map(|&d| {
                let c = Vec3::new(x, 0.0, z) + way * d;
                ground_at(game, c.x, c.z).map_or("none".to_owned(), |y| format!("{:+.2}", y - base))
            })
            .collect();
        eprintln!(
            "wreck-blast-check: path {:>3} deg (from +z towards +x): ground 4/8/12/16 m out {}",
            h * 45,
            heights.join(" ")
        );
    }
    if let Some(world) = game.scene.world.as_ref() {
        let r = WRECK_PATH;
        let mut near: Vec<(f32, f32, Vec3)> = world
            .physics
            .fixed_near(
                Vec3::new(x - r, base + 0.3, z - r),
                Vec3::new(x + r, base + 4.0, z + r),
            )
            .into_iter()
            .filter(|&(_, size)| size >= 1.0)
            .map(|(c, size)| (c.with_y(0.0).distance(Vec3::new(x, 0.0, z)) - size, size, c))
            .filter(|&(gap, _, _)| gap < r)
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        eprintln!(
            "wreck-blast-check: {} placed objects of 1 m or more within {r} m (0.3-4 m up): {}",
            near.len(),
            near.iter()
                .take(8)
                .map(|(gap, size, c)| format!("{gap:.1} m off (size {size:.1}, at {c:.1})"))
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    true
}

/// How long `--blast-repeat-check` lets a wreck's own blasts go on, s, and
/// how long it then watches, s; how near the wreck it looks, m; and how
/// far off she stands, m.
const REPEAT_SETTLE: f32 = 5.0;
const REPEAT_WATCH: f32 = 40.0;
const REPEAT_REACH: f32 = 15.0;
const REPEAT_STAND: f32 = 25.0;

/// `--blast-repeat-check` (it turns on `--drive`): the car she drives is
/// wrecked with her [`REPEAT_STAND`] m off. `PASS` when its wreck shows an
/// explosion, and then none starts again or is held within
/// [`REPEAT_REACH`] m of it over [`REPEAT_WATCH`] s from
/// [`REPEAT_SETTLE`] s on (playtest 2026-12-17: cars went up over and
/// over); else `FAIL` with which.
fn blast_repeat_check(game: &mut Game, tick: f32) {
    use m2_math::glam::Vec3;
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("blast-repeat-check: FAIL she drives nothing");
        return;
    };
    let middle = |game: &Game| {
        let v = &game.scene.vehicles[i];
        let m = game
            .scene
            .world
            .as_ref()?
            .physics
            .vehicle_transform(v.id?)?;
        let (lo, hi) = v.spec.bounds;
        Some((
            m.transform_point3((lo + hi) * 0.5),
            m.x_axis.truncate().normalize_or(Vec3::X),
        ))
    };
    let Some((start, side)) = middle(game) else {
        eprintln!("blast-repeat-check: FAIL her vehicle has no body");
        return;
    };
    let explosions = match (game.scene.particles.as_ref(), game.scene.world.as_ref()) {
        (Some(p), Some(w)) => p.explosion_effects(&w.index.template_db),
        _ => {
            eprintln!("blast-repeat-check: FAIL no particles");
            return;
        }
    };
    if let (Some(world), Some(p)) = (game.scene.world.as_ref(), game.scene.player.as_mut()) {
        game::get_out(&world.physics, &game.scene.vehicles[i], None, p);
        p.step_out_at(&world.physics, start + side * REPEAT_STAND);
    }
    game.ride = None;
    game.on_foot = true;
    for _ in 0..(2.0 / tick) as u32 {
        game.step(Intent::default(), tick);
    }
    game.combat.max_hp = 10_000.0;
    game.combat.hp = 10_000.0;
    eprintln!(
        "blast-repeat-check: the {} at {start:.1}, {} explosion effects known",
        game.scene.vehicles[i].spec.label,
        explosions.len()
    );
    game.combat.wreck_now(i);
    // Each explosion effect's starts while the wreck's own go on, its
    // starts after, its steps held after, and the last time seen so.
    let mut seen: std::collections::BTreeMap<u32, (u32, u32, u32, f32)> = Default::default();
    for k in 0..((REPEAT_SETTLE + REPEAT_WATCH) / tick) as u32 {
        game.step(Intent::default(), tick);
        let t = (k + 1) as f32 * tick;
        let (Some((at, _)), Some(p)) = (middle(game), game.scene.particles.as_ref()) else {
            eprintln!("blast-repeat-check: FAIL the wreck was gone after {t:.1} s");
            return;
        };
        for (h, held, age) in p.near(at, REPEAT_REACH) {
            if !explosions.contains_key(&h) {
                continue;
            }
            let s = seen.entry(h).or_default();
            let started = age <= tick * 1.5;
            if t <= REPEAT_SETTLE {
                s.0 += u32::from(started);
            } else {
                s.1 += u32::from(started);
                s.2 += u32::from(held);
                if started || held {
                    s.3 = t;
                }
            }
        }
    }
    for (h, (first, again, held, last)) in &seen {
        eprintln!(
            "blast-repeat-check: {} ({h:08x}): {first} starts at first, {again} after {REPEAT_SETTLE} s, held {:.1} s, last {last:.1} s",
            explosions[h],
            *held as f32 * tick
        );
    }
    let left = middle(game)
        .zip(game.scene.particles.as_ref())
        .map_or((0, 0), |((at, _), p)| {
            p.near(at, REPEAT_REACH)
                .fold((0, 0), |(n, h), (_, held, _)| {
                    (n + 1, h + usize::from(held))
                })
        });
    eprintln!(
        "blast-repeat-check: at the end {} effects run by the wreck, {} of them held",
        left.0, left.1
    );
    let repeats = seen.values().filter(|s| s.1 > 0 || s.2 > 0).count();
    if !game.scene.vehicles[i].wrecked {
        eprintln!("blast-repeat-check: FAIL the car was not wrecked");
    } else if seen.values().all(|s| s.0 == 0) {
        eprintln!("blast-repeat-check: FAIL its wreck showed no explosion");
    } else if repeats > 0 {
        eprintln!("blast-repeat-check: FAIL {repeats} explosion effects went on or started again");
    } else {
        eprintln!("blast-repeat-check: PASS no explosion repeated in {REPEAT_WATCH} s");
    }
}

/// Xenia's car death launch (phys8a, Phoenix 0x40005ED5, counter c69):
/// the rebuilt body's change of speed, applied at once in the death
/// frame, `10 x normalize(rx, 4, rz)` plus 2 square to it: |10.198| =
/// sqrt(10² + 2²). The rebuilt body takes the old one's speed first
/// (0.036 there), so its speed after differs from that by no more than
/// what it had.
const XENIA_LAUNCH: f32 = 10.198;
/// How near its speed as launched must come to that: the speed it had
/// before (held still, under 0.1 m/s) plus a little.
const LAUNCH_SLACK: f32 = 0.12;
/// How many steps from the wreck on `--wreck-blast-check` logs, with
/// their dt and speed.
const WRECK_STEPS_LOGGED: usize = 8;

/// The fall it flies under after (0.30 m/s a 1/30 s step, phys6).
const XENIA_WRECK_G: f32 = 9.0;
/// How near that a fitted fall must be.
const WRECK_G_SLACK: f32 = 0.5;
/// How near where it stood a wreck must have come back down to count as
/// landed, metres: Xenia's band's own measure (car-blast-source.md: the
/// first sample after the peak within 0.6 m of its rest height).
const WRECK_LAND_HEIGHT: f32 = 0.6;
/// Its speed on the step after its explosions, all of it (phys8a, c70:
/// launch (-2.623, 9.707, 1.583) and the explosions' (-2.416, 0, -5.610),
/// |(-5.04, 9.71, -4.03)| = 11.66; gravity's 0.15 over the step aside),
/// and how near it must come: 1.5 m/s, the level part of a launch being
/// random per wreck (its direction from rx and rz, `death_launch`), so
/// the port's draw and phys8a's single one add to the explosions'
/// differently. One sample: phys8b/c can narrow it. Replaces the 17-18
/// m/s "top speed in the first 0.5 s" (blast-launch.md), differenced from
/// 15-20 Hz positions on uneven wall time (gren2's step 5: |15.2| on a
/// 23.7 ms gap), which no body speed in phys8a reaches.
const XENIA_NEXT_SPEED: f32 = 11.66;
const NEXT_SPEED_SLACK: f32 = 1.5;
/// Its highest rise and where it lands, metres (phys3-6). The rise's top
/// holds Xenia's own launch (changed 2026-11-25): its up speed 9.813 m/s
/// at the 360's gravity of 9 rises 9.813² / (2 x 9) = 5.3497 m, which
/// Xenia prints rounded as "5.3"; 5.35, inclusive, is the least two-place
/// value that holds it (was 5.3).
const XENIA_WRECK_PEAK: (f32, f32) = (4.9, 5.35);
const XENIA_WRECK_LANDS: (f32, f32) = (11.0, 15.6);
/// The step after: its blasts' change, level only (up topped away, as
/// 0x8215BF38 tops it; phys8a: they land a frame after the launch, as
/// deferred pushes flushed after that frame's step), its level change
/// at least the least. Its up change is that step's gravity plus what
/// the ground still under it takes off: at most this much more than
/// gravity's alone, or this little less (phys8a: the contact solve took
/// 0.193, then 0.156, 0.035 and 0.116 a substep while the rebuilt car
/// still touched the ground).
const WRECK_NEXT_UP_SLACK: f32 = 0.15;
const WRECK_NEXT_CONTACT: f32 = 0.4;
const WRECK_NEXT_LEAST_LEVEL: f32 = 1.0;

/// Her health lost to a car's wreck in Xenia, by her distance from its
/// middle (metres, health; full health, GodMode off): runs carblast24,
/// dmg3b, dmg6b, carblast3n, carblast6m and the 2.9 m read.
const XENIA_WRECK_HITS: [(f32, f32); 6] = [
    (2.9, 88.7),
    (3.21, 85.1),
    (3.8, 86.4),
    (5.8, 73.2),
    (5.9, 74.6),
    (6.42, 69.2),
];

/// How near Xenia's her loss must come for `--wreck-blast-check` to
/// pass, of it.
const WRECK_HIT_SLACK: f32 = 0.06;

/// The blasts a car's wreck must set off for `--wreck-blast-check` to
/// pass: `fx_Explosion_Large` and its `PhysicalLink`'d `Explosion (RPG
/// Frag)`, the two area-damage objects Xenia saw on the death frame.
const WRECK_BLASTS: [u32; 2] = [0x8000_5695, 0x8000_a27b];

/// `--wreck-blast-check` (it turns on `--drive`): she gets out of the
/// car she drives and stands 5.9 m from its middle; it is wrecked
/// ([`combat::Combat::wreck_now`]: its blast goes off at the next step)
/// and watched 6 s. Logs its blast, its highest rise and when, how far
/// off it came down, its top speed in the first 0.5 s, and her health
/// lost and how far she moved, each beside Xenia's
/// ([`XENIA_WRECK`]). `--wreck-blast-at <m>` stands her that far from
/// its middle instead (2.9, 3.21, 3.8, 5.8, 5.9 or 6.42: Xenia's,
/// [`XENIA_WRECK_HITS`]). Ends `wreck-blast-check: PASS` when it flew
/// as Xenia's ([`wreck_flight_verdict`]: its death step, the level-only
/// step after, its fall, rise and landing), the wreck set off both of
/// [`WRECK_BLASTS`] and her loss is within [`WRECK_HIT_SLACK`] of Xenia's
/// at that distance, else `FAIL` with why.
fn wreck_blast_check(game: &mut Game, tick: f32, at: Option<f32>) {
    use m2_math::glam::Vec3;
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("wreck-blast-check: FAIL she drives nothing");
        return;
    };
    let Some(id) = game.scene.vehicles[i].id else {
        eprintln!("wreck-blast-check: FAIL her vehicle has no body");
        return;
    };
    // Judged by a Phoenix's bands: another vehicle can't pass.
    let label = game.scene.vehicles[i].spec.label.clone();
    if !label.to_ascii_lowercase().contains(WRECK_BLAST_VEHICLE) {
        eprintln!(
            "wreck-blast-check: FAIL she drives the {label}, not a {WRECK_BLAST_VEHICLE} (Xenia's bands are a Phoenix's)"
        );
        return;
    }
    let phoenix = game
        .scene
        .world
        .as_ref()
        .and_then(|w| w.index.template_db.get(WRECK_BLAST_TEMPLATE))
        .and_then(|t| t.model);
    if phoenix.is_some_and(|m| game.scene.vehicles[i].spec.model != m) {
        eprintln!(
            "wreck-blast-check: FAIL she drives the {label} (model {:08x}), not the template {WRECK_BLAST_TEMPLATE:?}'s model {:08x?} (Xenia's 2500 kg Phoenix)",
            game.scene.vehicles[i].spec.model, phoenix
        );
        return;
    }
    eprintln!(
        "wreck-blast-check: the {label}: spec {:.0} kg, body {:.0?} kg ({WRECK_BLAST_TEMPLATE:?} is 2500, as Xenia's)",
        game.scene.vehicles[i].spec.mass,
        game.scene
            .world
            .as_ref()
            .and_then(|w| w.physics.vehicle_chassis_mass(id))
    );
    if !wreck_at_spot(game, id, &label, tick) {
        return;
    }
    // Stopped, a while, then her out and 5.9 m off its middle. The car
    // is held still all the while (driverless it would roll on, and her
    // distance from it with it: the q728 runs' blasts went off 1 to 5 m
    // from where she was measured from).
    let still = |game: &mut Game| {
        if let Some(w) = game.scene.world.as_mut() {
            w.physics.set_vehicle_velocity(id, Vec3::ZERO);
            w.physics.set_vehicle_spin(id, Vec3::ZERO);
        }
    };
    for _ in 0..(1.0 / tick) as u32 {
        still(game);
        game.step(Intent::default(), tick);
    }
    let place = |game: &Game| {
        let physics = &game.scene.world.as_ref()?.physics;
        let (lo, hi) = game.scene.vehicles[i].spec.bounds;
        let m = physics.vehicle_transform(id)?;
        Some((
            m.transform_point3((lo + hi) * 0.5),
            physics.vehicle_velocity(id),
        ))
    };
    let Some((start, _)) = place(game) else {
        return;
    };
    if let (Some(world), Some(p)) = (game.scene.world.as_ref(), game.scene.player.as_mut()) {
        game::get_out(&world.physics, &game.scene.vehicles[i], None, p);
    }
    let side = game.scene.world.as_ref().map_or(Vec3::X, |world| {
        game.scene.vehicles[i]
            .id
            .and_then(|id| world.physics.vehicle_transform(id))
            .map_or(Vec3::X, |m| m.x_axis.truncate().normalize_or(Vec3::X))
    });
    game.ride = None;
    // On foot: only then is she stepped, and lands where she was put
    // (the q728c runs: never set, she hung where she was dropped).
    game.on_foot = true;
    // Put down at its side, then, if she doesn't come down there (the
    // q728d runs at 2.9 and 3.8 m), at the other side: the distance from
    // its middle is what Xenia's are, not the side. Each waits 1 s, then
    // up to 5 s more for her to land.
    let mut down = false;
    for (k, way) in [side, -side].into_iter().enumerate() {
        // Beside the car she just left: the ground is in, she lands at
        // once ([`crate::player::Player::step_out_at`]; q728d: put down by
        // `drop_at`, she waited on the whole world's streaming, which
        // never stopped).
        if let (Some(w), Some(p)) = (game.scene.world.as_ref(), game.scene.player.as_mut()) {
            p.step_out_at(&w.physics, start + way * at.unwrap_or(5.9));
        }
        for _ in 0..(6.0 / tick) as u32 {
            if game.scene.player.as_ref().is_some_and(|p| p.landed) {
                break;
            }
            still(game);
            game.step(Intent::default(), tick);
        }
        if game.scene.player.as_ref().is_some_and(|p| p.landed) {
            down = true;
            break;
        }
        eprintln!(
            "wreck-blast-check: side {k}: she did not come down: {}",
            game.scene
                .player
                .as_ref()
                .map_or("no player".to_owned(), |p| p.landing_state())
        );
    }
    for _ in 0..(1.0 / tick) as u32 {
        still(game);
        game.step(Intent::default(), tick);
    }
    if !down || !game.scene.player.as_ref().is_some_and(|p| p.landed) {
        eprintln!("wreck-blast-check: FAIL she never came down where she was put (either side)");
        return;
    }
    still(game);
    // As Xenia's runs (Mattias, 120 of 120): so a near blast's loss is not
    // cut by a lower whole health or her clamp.
    game.combat.max_hp = 120.0;
    game.combat.hp = 120.0;
    let her = |game: &Game| game.scene.player.as_ref().map(|p| p.character.position);
    let (hp, her_from) = (game.combat.hp, her(game));
    // Where the car is now, as it is wrecked: her distance from its
    // middle is what Xenia's are.
    let start = place(game).map_or(start, |(m, _)| m);
    let off = her_from.map_or(0.0, |h| h.with_y(0.0).distance(start.with_y(0.0)));
    eprintln!(
        "wreck-blast-check: the {} at {start:.1}, she {off:.1} m off with {hp:.1} health",
        game.scene.vehicles[i].spec.label,
    );
    if (off - at.unwrap_or(5.9)).abs() > 0.3 {
        eprintln!(
            "wreck-blast-check: FAIL she stands {off:.1} m from the car's middle, not {:.2}",
            at.unwrap_or(5.9)
        );
        return;
    }
    game.combat.wreck_now(i);
    // Its speed each step from the one it is wrecked in (the death step),
    // and the time then.
    let mut flight: Vec<(f32, Vec3)> = Vec::new();
    let (mut top, mut top_at, mut fastest, mut landed) = (0.0f32, 0.0, 0.0f32, None);
    let mut falling = false;
    // Her least health in the watch: the blasts' loss, before her health
    // comes back (4 s on, at 25 a second: by 6 s some 50 of it).
    let mut least = game.combat.hp;
    // Log only: each step's dt and speed from the wreck on (the port
    // steps at 1/60 s, Xenia's counters are 1/30 s), and where it first
    // touches anything after it has left the ground, apart from where it
    // comes to rest.
    let (mut logged, mut airborne, mut first_touch) = (0, false, None);
    // Landed as Xenia's band measures it (car-blast-source.md, "Wreck
    // landing spread"): the first sample after its peak within
    // [`WRECK_LAND_HEIGHT`] of where it stood, its distance level from
    // there.
    let mut came_down: Option<(f32, f32)> = None;
    for k in 0..(6.0 / tick) as u32 {
        game.step(Intent::default(), tick);
        least = least.min(game.combat.hp);
        let t = (k + 1) as f32 * tick;
        let Some((at, v)) = place(game) else {
            break;
        };
        if game.scene.vehicles[i].wrecked && landed.is_none() {
            flight.push((t, v));
            if logged < WRECK_STEPS_LOGGED {
                logged += 1;
                eprintln!(
                    "wreck-blast-check: step {logged} at {t:.4} s, dt {tick:.4} s: v {v:.3}, |v| {:.2}",
                    v.length()
                );
            }
            let touching = game
                .scene
                .world
                .as_ref()
                .is_some_and(|w| !w.physics.vehicle_touching(id).is_empty());
            if !touching {
                airborne = true;
            } else if airborne && first_touch.is_none() {
                let d = at.with_y(0.0).distance(start.with_y(0.0));
                eprintln!(
                    "wreck-blast-check: first touch after leaving the ground at {t:.2} s, {d:.1} m off, v {v:.2}"
                );
                first_touch = Some(d);
            }
        }
        let rise = at.y - start.y;
        if rise > top {
            (top, top_at) = (rise, t);
        }
        if came_down.is_none() && top > 0.5 && t > top_at && rise <= WRECK_LAND_HEIGHT {
            came_down = Some((at.with_y(0.0).distance(start.with_y(0.0)), t));
        }
        if t <= 0.5 {
            fastest = fastest.max(v.length());
        }
        // Down again: falling after its height, then its fall stopped (a
        // wreck at rest on its side or roof keeps its middle higher than
        // it began: the q728c runs never saw it within 0.3 m).
        if v.y < -2.0 && t > top_at {
            falling = true;
        }
        if landed.is_none() && top > 0.5 && falling && v.y > -0.5 {
            landed = Some(at.with_y(0.0).distance(start.with_y(0.0)));
        }
    }
    let (rise, off, speed, lost) = XENIA_WRECK;
    eprintln!(
        "wreck-blast-check: came down (first step after its peak within {WRECK_LAND_HEIGHT} m of where it stood, as Xenia's band) {} m off at {} s; first touch {} m off, at rest {} m off (360 lands {:?})",
        came_down.map_or("never".to_owned(), |(d, _)| format!("{d:.1}")),
        came_down.map_or("never".to_owned(), |(_, t)| format!("{t:.2}")),
        first_touch.map_or("never".to_owned(), |d| format!("{d:.1}")),
        landed.map_or("never".to_owned(), |d| format!("{d:.1}")),
        XENIA_WRECK_LANDS
    );
    eprintln!(
        "wreck-blast-check: rose {top:.1} m at {top_at:.2} s (360 {rise}), landed {} m off (360 {off}), top speed in 0.5 s {fastest:.1} m/s (360 the step after its explosions {speed}); she lost {:.1} (360 {lost}) and moved {:.1} m",
        landed.map_or("never".to_owned(), |d| format!("{d:.1}")),
        hp - least,
        her(game)
            .zip(her_from)
            .map_or(0.0, |(a, b)| a.with_y(0.0).distance(b.with_y(0.0)))
    );
    // Judged per frame (the port's frame is one step, `tick`), its gravity
    // undone over the frame: the 360's death frame is its launch, then its
    // explosions' level-only pushes, then the frame's substeps of gravity
    // (docs/fidelity/physics-frame.md).
    eprintln!(
        "wreck-blast-check: judged per frame of {tick:.4} s; launched {:.3}",
        game.combat.launched.unwrap_or(Vec3::NAN)
    );
    let flew = wreck_flight_verdict(
        &flight,
        top,
        came_down.map(|(d, _)| d),
        game.combat.launched,
    );
    for line in &flew.lines {
        eprintln!("wreck-blast-check: {line}");
    }
    let away = at.unwrap_or(5.9);
    let lost = hp - least;
    let fired = &game.combat.part_blasts_fired;
    let missing: Vec<String> = WRECK_BLASTS
        .iter()
        .filter(|t| !fired.contains(t))
        .map(|t| format!("{t:08x}"))
        .collect();
    let want = XENIA_WRECK_HITS
        .iter()
        .find(|(d, _)| (d - away).abs() < 0.01)
        .map(|&(_, h)| h);
    match want {
        _ if !flew.fails.is_empty() => eprintln!(
            "wreck-blast-check: FAIL its flight: {}",
            flew.fails.join("; ")
        ),
        _ if !missing.is_empty() => eprintln!(
            "wreck-blast-check: FAIL the {} set off {fired:08x?}, not {}",
            game.scene.vehicles[i].spec.label,
            missing.join(", ")
        ),
        None => eprintln!(
            "wreck-blast-check: FAIL {away} m is none of Xenia's distances (2.9, 3.21, 3.8, 5.8, 5.9, 6.42)"
        ),
        Some(h) if (lost - h).abs() <= h * WRECK_HIT_SLACK => {
            eprintln!(
                "wreck-blast-check: PASS it flew as Xenia's and she lost {lost:.1} at {away} m (Xenia {h})"
            )
        }
        Some(h) => eprintln!(
            "wreck-blast-check: FAIL she lost {lost:.1} at {away} m, Xenia {h} (within {:.0}% asked)",
            WRECK_HIT_SLACK * 100.0
        ),
    }
}

/// What `--wreck-blast-check` makes of a wreck's flight: its lines and
/// why it fails, if it does.
struct FlightVerdict {
    lines: Vec<String>,
    fails: Vec<String>,
}

/// Judges a wreck's flight against Xenia's (phys3-6, phys8a): `flight`
/// is its speed each step from the death step on, `(time, velocity)`;
/// `top` its highest rise, `landed` how far off it came down and
/// `launch` its speed as launched. The port's frame steps physics first,
/// then the actions, so its death sample is the launch alone and the
/// next carries that step's gravity, ground contact and its explosions.
/// The launch's change within [`LAUNCH_SLACK`] of [`XENIA_LAUNCH`] (its
/// speed before is under 0.1 m/s while it stands); the next step's
/// change level only (its up change gravity's alone, less
/// [`WRECK_NEXT_CONTACT`] to more by [`WRECK_NEXT_UP_SLACK`], its level
/// change at least [`WRECK_NEXT_LEAST_LEVEL`], its whole speed within
/// [`NEXT_SPEED_SLACK`] of [`XENIA_NEXT_SPEED`]); `landed` as Xenia's
/// band measures it ([`WRECK_LAND_HEIGHT`]); after that a fall fitted within
/// [`WRECK_G_SLACK`] of [`XENIA_WRECK_G`] while it rises; its rise within
/// [`XENIA_WRECK_PEAK`] and its landing within [`XENIA_WRECK_LANDS`].
fn wreck_flight_verdict(
    flight: &[(f32, m2_math::glam::Vec3)],
    top: f32,
    landed: Option<f32>,
    launch: Option<m2_math::glam::Vec3>,
) -> FlightVerdict {
    let mut lines = Vec::new();
    let mut fails = Vec::new();
    let within = |x: f32, (lo, hi): (f32, f32)| (lo..=hi).contains(&x);
    let Some(&(_, death)) = flight.first() else {
        fails.push("it never was wrecked".to_owned());
        return FlightVerdict { lines, fails };
    };
    // Its launch, all at once in the death frame (phys8a): the death
    // sample is it, gravity not yet (the port's frame steps physics, then
    // runs the launch). Its change: the speed it had (held still, under
    // 0.1 m/s) taken off by no more than that.
    let launched = launch.unwrap_or(death);
    lines.push(format!(
        "death step {death:.3}, launched {launched:.3} |{:.3}| (360's change |{XENIA_LAUNCH}|)",
        launched.length()
    ));
    if (launched.length() - XENIA_LAUNCH).abs() > LAUNCH_SLACK {
        fails.push(format!(
            "death step launched |{:.3}|, not |{XENIA_LAUNCH}| (10 + 2 square to it)",
            launched.length()
        ));
    }
    match launch {
        // The death step carries the launch alone (q728p: the explosions
        // landed in it too, z 1.94 -> 7.50).
        Some(l) if (death - l).length() > 0.05 => fails.push(format!(
            "death step {death:.3} carries more than its launch {l:.3}: the explosions landed in it, not the step after"
        )),
        Some(_) => {}
        None => fails.push("no launch logged".to_owned()),
    }
    // Its explosions, the step after (phys8a: the frame after the death
    // frame, deferred): level only, beside that step's gravity and what
    // the ground under it takes.
    match flight.get(1) {
        Some(&(t1, next)) => {
            let dt = t1 - flight[0].0;
            let change = next - death;
            let level = change.with_y(0.0).length();
            let gravity = -XENIA_WRECK_G * dt;
            let up = change.y;
            lines.push(format!(
                "next step's explosions: change {change:.3}, level {level:.2}, up {up:.3} (gravity alone {gravity:.3}); |v| {:.2} (360 {XENIA_NEXT_SPEED} +/- {NEXT_SPEED_SLACK})",
                next.length()
            ));
            if (next.length() - XENIA_NEXT_SPEED).abs() > NEXT_SPEED_SLACK {
                fails.push(format!(
                    "|v| {:.2} the step after its explosions, not {XENIA_NEXT_SPEED} +/- {NEXT_SPEED_SLACK}",
                    next.length()
                ));
            }
            if up > gravity + WRECK_NEXT_UP_SLACK
                || up < gravity - WRECK_NEXT_CONTACT
                || level < WRECK_NEXT_LEAST_LEVEL
            {
                fails.push(format!(
                    "the next step's explosions not level only (level {level:.2}, up {up:.3} against gravity's {gravity:.3})"
                ));
            }
        }
        None => fails.push("no step after the death step".to_owned()),
    }
    // The fall while it rises, from the frame after the death frame.
    let rising: Vec<(f32, f32)> = flight
        .iter()
        .skip(1)
        .take_while(|(_, v)| v.y > 0.0)
        .map(|&(t, v)| (t, v.y))
        .collect();
    match (rising.first(), rising.last()) {
        (Some(&(t0, a)), Some(&(t1, b))) if t1 > t0 => {
            let g = (a - b) / (t1 - t0);
            lines.push(format!(
                "falls at {g:.2} m/s/s while rising (360 {XENIA_WRECK_G})"
            ));
            if (g - XENIA_WRECK_G).abs() > WRECK_G_SLACK {
                fails.push(format!("falls at {g:.2}, not {XENIA_WRECK_G}"));
            }
        }
        _ => fails.push("no rise to fit its fall to".to_owned()),
    }
    lines.push(format!(
        "rose {top:.2} m (360 {:?}), landed {} m off (360 {:?})",
        XENIA_WRECK_PEAK,
        landed.map_or("never".to_owned(), |d| format!("{d:.1}")),
        XENIA_WRECK_LANDS
    ));
    if !within(top, XENIA_WRECK_PEAK) {
        fails.push(format!("rose {top:.2}, not {:?}", XENIA_WRECK_PEAK));
    }
    if !landed.is_some_and(|d| within(d, XENIA_WRECK_LANDS)) {
        fails.push(format!(
            "landed {} off, not {:?}",
            landed.map_or("never".to_owned(), |d| format!("{d:.1}")),
            XENIA_WRECK_LANDS
        ));
    }
    FlightVerdict { lines, fails }
}

/// Wrecks the vehicle she drives, as it goes, and logs how it comes to
/// rest: how fast it went, how far it slid, and how much lower it sits.
/// `--exit-land-check` (it turns on `--drive`): the car she drives is
/// stopped, she gets out as the game gets her out ([`game::get_out`]) and
/// is played on foot; logs each step's world loads pending and whether
/// she has landed. `PASS` when she lands within 0.5 s, else `FAIL` with
/// her landing state at 2 s (q728d, q673j: put out while the world still
/// streamed, she hung where she got out).
fn exit_land_check(game: &mut Game, tick: f32) {
    use m2_math::glam::Vec3;
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("exit-land-check: FAIL she drives nothing");
        return;
    };
    let Some(id) = game.scene.vehicles[i].id else {
        eprintln!("exit-land-check: FAIL her vehicle has no body");
        return;
    };
    for _ in 0..(1.0 / tick) as u32 {
        if let Some(w) = game.scene.world.as_mut() {
            w.physics.set_vehicle_velocity(id, Vec3::ZERO);
        }
        game.step(Intent::default(), tick);
    }
    if let (Some(world), Some(p)) = (game.scene.world.as_ref(), game.scene.player.as_mut()) {
        game::get_out(&world.physics, &game.scene.vehicles[i], None, p);
    }
    game.ride = None;
    game.on_foot = true;
    let mut landed_at = None;
    let mut pending_max = 0;
    for k in 0..(2.0 / tick) as u32 {
        game.step(Intent::default(), tick);
        let pending = game.scene.world.as_ref().map_or(0, |w| w.stats().pending);
        pending_max = pending_max.max(pending);
        if landed_at.is_none() && game.scene.player.as_ref().is_some_and(|p| p.landed) {
            landed_at = Some(k as f32 * tick);
        }
    }
    eprintln!(
        "exit-land-check: landed {} s after getting out; the world's loads pending up to {pending_max}",
        landed_at.map_or("never".to_owned(), |t| format!("{t:.2}"))
    );
    match landed_at {
        Some(t) if t <= 0.5 => eprintln!("exit-land-check: PASS"),
        _ => eprintln!(
            "exit-land-check: FAIL {}",
            game.scene
                .player
                .as_ref()
                .map_or("no player".to_owned(), |p| p.landing_state())
        ),
    }
}

/// `--sunk-exit-check` (it turns on `--drive`): the car she drives is put
/// upright, on its side and on its roof with its middle 0.5 m over, level
/// with and 0.5, 1.5 and 3 m under the terrain where it stands; she gets
/// out of each as the game gets her out ([`game::get_out`]) and is played
/// for 2 s. `PASS` when she is never more than 0.6 m under the terrain
/// ([`m2_engine::seats::SPOT_RISE`]) and ends landed; else `FAIL` with the
/// cases (JetCon001, 2026-12-17: out of a jeep sunk on its side, the exit
/// 0.5 m under the sea bed, she fell under the world).
fn sunk_exit_check(game: &mut Game, tick: f32) {
    use m2_math::glam::{Quat, Vec3};
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("sunk-exit-check: FAIL she drives nothing");
        return;
    };
    let spot = game.scene.vehicles[i].id.zip(game.scene.world.as_ref());
    let Some((id, start)) =
        spot.and_then(|(id, w)| Some((id, w.physics.vehicle_transform(id)?.w_axis.truncate())))
    else {
        eprintln!("sunk-exit-check: FAIL her vehicle has no body");
        return;
    };
    let mut fails = 0;
    for (way, roll) in [
        ("upright", 0.0),
        ("on its side", std::f32::consts::FRAC_PI_2),
        ("on its roof", std::f32::consts::PI),
    ] {
        for depth in [-0.5f32, 0.0, 0.5, 1.5, 3.0] {
            if let Some(w) = game.scene.world.as_mut() {
                let ground = w.physics.terrain_height(start.x, start.z);
                let at = start.with_y(ground.unwrap_or(start.y) - depth);
                w.physics.place_vehicle(id, at, Quat::from_rotation_z(roll));
            }
            if let (Some(world), Some(p)) = (game.scene.world.as_ref(), game.scene.player.as_mut())
            {
                p.driving = Some(i);
                game::get_out(&world.physics, &game.scene.vehicles[i], None, p);
            }
            game.ride = None;
            game.on_foot = true;
            let (mut under, mut landed) = (f32::NEG_INFINITY, false);
            for _ in 0..(2.0 / tick) as u32 {
                // The car is held where it is, not thrown up out of the
                // ground at her.
                if let Some(w) = game.scene.world.as_mut() {
                    w.physics.set_vehicle_velocity(id, Vec3::ZERO);
                }
                game.step(Intent::default(), tick);
                let (Some(w), Some(p)) = (&game.scene.world, &game.scene.player) else {
                    continue;
                };
                let at = p.character.position;
                if let Some(t) = w.physics.terrain_height(at.x, at.z) {
                    under = under.max(t - at.y);
                }
                landed = p.landed && p.character.grounded;
            }
            let bad = under > m2_engine::seats::SPOT_RISE || !landed;
            fails += usize::from(bad);
            eprintln!(
                "sunk-exit-check: {way}, {depth:.1} m under: she was at most {under:.2} m under the ground, landed {landed}{}",
                if bad { " (bad)" } else { "" }
            );
        }
    }
    if fails == 0 {
        eprintln!("sunk-exit-check: PASS");
    } else {
        eprintln!("sunk-exit-check: FAIL {fails} of 15 cases");
    }
}

/// `--crawl-exit-check` (it turns on `--drive`): the car she drives is
/// put on its left side, its right side and its roof, left to lie for a
/// second, and the use key pressed. `PASS` when each time she slides out
/// at [`m2_engine::seats::CRAWL_SPEED`], is out where the slide ends with
/// her capsule clear of everything and her feet on the ground, and is up
/// with her controls back 3 s after; else `FAIL`. Before (2026-12-17) she
/// was put by her door at once.
fn crawl_exit_check(game: &mut Game, install: &Install, tick: f32) {
    use m2_engine::seats::CRAWL_SPEED;
    use m2_math::glam::{Quat, Vec3};
    use std::f32::consts::{FRAC_PI_2, PI};
    let start = game.scene.player.as_ref().and_then(|p| p.driving);
    let start = start.and_then(|i| {
        let id = game.scene.vehicles[i].id?;
        let w = game.scene.world.as_ref()?;
        Some((i, id, w.physics.vehicle_transform(id)?.w_axis.truncate()))
    });
    let Some((i, id, start)) = start else {
        eprintln!("crawl-exit-check: FAIL she drives nothing");
        return;
    };
    let mut h = hijack::Hijacks::start(install, None);
    let mut input = Input::default();
    let waited = Instant::now();
    while h.loading() && waited.elapsed() < Duration::from_secs(120) {
        h.tick(game, &mut input, tick);
        game.step(Intent::default(), tick);
    }
    let mut fails = 0;
    for (way, roll) in [
        ("on its left side", FRAC_PI_2),
        ("on its right side", -FRAC_PI_2),
        ("on its roof", PI),
    ] {
        if let (Some(w), Some(p)) = (game.scene.world.as_mut(), game.scene.player.as_mut()) {
            let ground = w.physics.terrain_height(start.x, start.z);
            let at = start.with_y(ground.unwrap_or(start.y) + 1.2);
            w.physics.place_vehicle(id, at, Quat::from_rotation_z(roll));
            p.driving = Some(i);
        }
        game.on_foot = true;
        let mut step = |game: &mut Game, intent: Intent| {
            h.tick(game, &mut input, tick);
            game.step(intent, tick);
            h.seat(game, tick);
        };
        for _ in 0..(1.5 / tick) as u32 {
            step(game, Intent::default());
        }
        let press = Intent {
            use_pressed: true,
            ..Intent::default()
        };
        step(game, press);
        let slide = game.boarding.as_ref().and_then(|b| b.crawl);
        let mut slid = 0.0;
        while game.boarding.is_some() && slid < 10.0 {
            step(game, Intent::default());
            slid += tick;
        }
        let her = |game: &Game| {
            let p = game.scene.player.as_ref()?;
            Some((p.character.position, p.driving.is_none(), p.down))
        };
        let out = her(game);
        let (r, low, high) = game::EXIT_CAPSULE;
        let clear = out.zip(game.scene.world.as_ref()).is_some_and(|(o, w)| {
            !w.physics
                .capsule_blocked_past(o.0, o.0, r, (low, high), None)
        });
        let mut rose = 0.0;
        for _ in 0..(3.0 / tick) as u32 {
            step(game, Intent::default());
            if her(game).is_some_and(|o| o.2) {
                rose += tick;
            }
        }
        let up = her(game);
        let grounded = game
            .scene
            .player
            .as_ref()
            .is_some_and(|p| p.landed && p.character.grounded);
        let length = slide.map_or(0.0, |s| s.from.distance(s.to));
        let ok = slide.is_some()
            && (slid - length / CRAWL_SPEED).abs() < 0.1
            && out.zip(slide).is_some_and(|(o, s)| {
                o.1 && (o.0 - s.to).with_y(0.0).length() < 0.3 && (o.0.y - s.to.y).abs() < 0.5
            })
            && clear
            && grounded
            && rose > 0.0
            && up.is_some_and(|u| !u.2);
        fails += usize::from(!ok);
        let off = out.map_or(Vec3::ZERO, |o| o.0 - start);
        eprintln!(
            "crawl-exit-check: {way}: crawled {length:.2} m in {slid:.2} s, out {off:.1} from where it stood, clear {clear}, on her feet {grounded}, got up in {rose:.2} s, up 3 s after {}{}",
            up.is_some_and(|u| !u.2),
            if ok { "" } else { " (bad)" }
        );
    }
    if fails == 0 {
        eprintln!("crawl-exit-check: PASS");
    } else {
        eprintln!("crawl-exit-check: FAIL {fails} of 3 cases");
    }
}

/// `--pda-pause-check`: she is put 20 m over the ground, and in the air the
/// PDA is opened for a second with its key, then shut with it. `PASS` when
/// she hangs where she was and nobody in play moved while it was open, and
/// she falls on once it is shut; else `FAIL`.
fn pda_pause_check(game: &mut Game, tick: f32) {
    use m2_math::glam::Vec3;
    let second = (1.0 / tick) as u32;
    let her = |game: &Game| {
        let p = game.scene.player.as_ref();
        p.map_or(Vec3::ZERO, |p| p.character.position)
    };
    let mut key = Intent::default();
    key.trigger.pda = true;
    for _ in 0..2 * second {
        game.step(Intent::default(), tick);
    }
    let on_foot = (game.scene.player.as_mut())
        .filter(|p| p.landed && p.driving.is_none())
        .map(|p| p.character.position.y += 20.0);
    if on_foot.is_none() {
        eprintln!("pda-pause-check: FAIL she is not on foot on the ground");
        return;
    }
    for _ in 0..second / 5 {
        game.step(Intent::default(), tick);
    }
    game.step(key, tick);
    let opened = game.support.pda;
    let people = |game: &Game| -> Vec<Vec3> {
        let npcs = &game.scene.people.npcs;
        npcs.iter().map(|n| n.character.position).collect()
    };
    let (at, them) = (her(game), people(game));
    for _ in 0..second {
        game.step(Intent::default(), tick);
    }
    let fell = at.y - her(game).y;
    let after = people(game);
    let moved = if after.len() == them.len() {
        let pairs = them.iter().zip(&after);
        pairs.filter(|(a, b)| a.distance(**b) > 0.01).count()
    } else {
        after.len().abs_diff(them.len())
    };
    game.step(key, tick);
    let shut = !game.support.pda;
    let at = her(game);
    for _ in 0..second / 2 {
        game.step(Intent::default(), tick);
    }
    let fell_after = at.y - her(game).y;
    let ok = opened && shut && fell.abs() < 0.01 && moved == 0 && fell_after > 0.5;
    eprintln!(
        "pda-pause-check: {} opened {opened}, she fell {fell:.2} m in the second it was open, {moved} of {} people moved; shut {shut}, she fell {fell_after:.2} m in the half second after",
        if ok { "PASS" } else { "FAIL" },
        them.len()
    );
}

/// `--no-blast-check` (it turns on `--drive`): the `Mounted Chain
/// Cannon`'s round (`Minigun Bullet`: no `Explosive` reached from it, so
/// no area damage on the 360) is fired from 10 m at the soldier nearest
/// her, and 1 s is watched. `PASS` when the soldier struck lost health,
/// every other person within 6 m of him lost none and was not pushed
/// (speed changed by under 0.5 m/s), and she lost none; else `FAIL` with
/// why. Logs each bystander's distance, health and speed before and
/// after.
fn no_blast_check(game: &mut Game, tick: f32) {
    use m2_math::glam::Vec3;
    let ammo = game
        .scene
        .arms()
        .and_then(|a| a.named("Mounted Chain Cannon"))
        .map(|w| w.ammo);
    let Some(ammo) = ammo else {
        eprintln!("no-blast-check: FAIL no Mounted Chain Cannon template");
        return;
    };
    if ammo.burst().is_some() {
        eprintln!(
            "no-blast-check: FAIL its round has a blast ({:?})",
            ammo.burst()
        );
        return;
    }
    let her = game.focus();
    let people = &game.scene.people.npcs;
    let Some(t) = (0..people.len())
        .filter(|&j| people[j].alive)
        .min_by(|&a, &b| {
            people[a]
                .chest()
                .distance(her)
                .total_cmp(&people[b].chest().distance(her))
        })
    else {
        eprintln!("no-blast-check: FAIL no one about");
        return;
    };
    let chest = people[t].chest();
    let near: Vec<usize> = (0..people.len())
        .filter(|&j| j != t && people[j].alive && people[j].chest().distance(chest) < 6.0)
        .collect();
    let before: Vec<(f32, f32)> = near
        .iter()
        .map(|&j| (people[j].hp, people[j].character.velocity.length()))
        .collect();
    let (target_hp, her_hp) = (people[t].hp, game.combat.hp);
    // From 10 m off, level, from the side away from her.
    let away = (chest - her).with_y(0.0).normalize_or(Vec3::X);
    let from = chest + away * 10.0;
    eprintln!(
        "no-blast-check: Mounted Chain Cannon ({:.0} damage, key {:08x}) fired at a soldier {:.1} m from her, {} within 6 m of him",
        ammo.damage,
        ammo.key.unwrap_or(0),
        chest.distance(her),
        near.len()
    );
    game.combat.fire_round(from, chest, &ammo);
    let mut most_push = 0.0f32;
    for _ in 0..(1.0 / tick) as u32 {
        game.step(Intent::default(), tick);
        let people = &game.scene.people.npcs;
        for (k, &j) in near.iter().enumerate() {
            if let Some(n) = people.get(j) {
                most_push = most_push.max((n.character.velocity.length() - before[k].1).abs());
            }
        }
    }
    let people = &game.scene.people.npcs;
    let struck = people.get(t).map_or(0.0, |n| target_hp - n.hp);
    let mut hurt = Vec::new();
    for (k, &j) in near.iter().enumerate() {
        let Some(n) = people.get(j) else { continue };
        eprintln!(
            "no-blast-check: bystander {j} {:.1} m off: health {:.1} -> {:.1}",
            n.chest().distance(chest),
            before[k].0,
            n.hp
        );
        if n.hp < before[k].0 {
            hurt.push(j);
        }
    }
    let her_lost = her_hp - game.combat.hp;
    eprintln!(
        "no-blast-check: the soldier struck lost {struck:.1}; bystanders hurt {hurt:?}, most speed change {most_push:.2} m/s; she lost {her_lost:.1}"
    );
    if struck > 0.0 && hurt.is_empty() && most_push < 0.5 && her_lost <= 0.0 {
        eprintln!("no-blast-check: PASS");
    } else {
        eprintln!(
            "no-blast-check: FAIL struck {struck:.1}, bystanders hurt {}, pushed {most_push:.2} m/s, she lost {her_lost:.1}",
            hurt.len()
        );
    }
}

fn wreck_at_speed(game: &mut Game, tick: f32) {
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        return;
    };
    let Some(id) = game.scene.vehicles[i].id else {
        return;
    };
    let state = |game: &Game| {
        let physics = &game.scene.world.as_ref()?.physics;
        Some((
            physics.vehicle_transform(id)?.w_axis.truncate(),
            physics.vehicle_velocity(id).length(),
        ))
    };
    let Some((from, speed)) = state(game) else {
        return;
    };
    game.scene.vehicles[i].wrecked = true;
    if let Some(world) = game.scene.world.as_mut() {
        world.physics.wreck_vehicle(id);
    }
    let mut stopped = None;
    for k in 0..240 {
        game.step(Intent::default(), tick);
        if stopped.is_none() && state(game).is_some_and(|(_, v)| v < 0.3) {
            stopped = Some(k as f32 * tick);
        }
    }
    if let Some((to, now)) = state(game) {
        eprintln!(
            "drive: wrecked at {speed:.1} m/s; slid {:.1} m, {:.2} m lower, moving {now:.2} m/s after 4 s, stopped {}",
            (to - from).with_y(0.0).length(),
            from.y - to.y,
            stopped.map_or("never".to_owned(), |t| format!("after {t:.1} s"))
        );
    }
}

/// Turns the player's camera so the crosshair is on `target`.
fn aim_at(game: &mut Game, target: m2_math::glam::Vec3) {
    if let Some(p) = game.scene.player.as_mut() {
        p.aim_crosshair_at(target);
    }
}

/// Fights for the screenshot: shoots the nearest soldier, fires a rocket
/// at the nearest parked vehicle and throws a grenade, printing how it
/// went, then takes the picture aiming at the soldier.
/// `--shuffle-test`: a soldier standing aimed while she steps round him.
/// She stands 15 m from the nearest soldier, alerted to her, and every
/// two seconds moves to 100 degrees off where he faces
/// (to his left, ahead, to his right, ahead); his body's heading, his feet's and the shuffles
/// he plays are logged (`shuffle-test:` lines and the `anim: soldier
/// shuffle` ones), for the standing locomotion ([`m2_engine::on_foot::Shuffle`]).
fn shuffle_test(game: &mut Game) {
    let tick = TICK.as_secs_f32();
    let here = game.focus();
    let Some(i) = game
        .scene
        .people
        .npcs
        .iter()
        .enumerate()
        .filter(|(_, n)| n.soldier && n.alive && n.landed)
        .min_by(|a, b| {
            let d = |n: &npc::Npc| n.character.position.distance(here);
            d(a.1).total_cmp(&d(b.1))
        })
        .map(|(i, _)| i)
    else {
        eprintln!("shuffle-test: no soldier near");
        return;
    };
    let spawn = game.scene.people.npcs[i].spawn;
    let find = |game: &Game| {
        game.scene
            .people
            .npcs
            .iter()
            .position(|n| n.spawn.is_some() && n.spawn == spawn)
    };
    let round = [0.0f32, 100.0, 0.0, -100.0, 0.0, 100.0, 0.0, -100.0, 0.0];
    let mut feet_off_max = 0.0f32;
    let mut standing = 0;
    for (step, deg) in round.iter().enumerate() {
        let Some(i) = find(game) else {
            eprintln!("shuffle-test: lost him at step {step}");
            return;
        };
        let n = &mut game.scene.people.npcs[i];
        n.alert = true;
        let at = n.character.position;
        let start = n.facing;
        // Round him from where he faced at the start.
        let a = start + deg.to_radians();
        if let Some(p) = game.scene.player.as_mut() {
            p.character.position = at + m2_math::glam::Vec3::new(a.sin(), 0.0, a.cos()) * 15.0;
            p.character.velocity = m2_math::glam::Vec3::ZERO;
        }
        for t in 0..(2.0 / tick) as usize {
            game.step(Intent::default(), tick);
            let Some(i) = find(game) else { break };
            let n = &game.scene.people.npcs[i];
            let mut off = (n.feet() - n.facing).rem_euclid(std::f32::consts::TAU);
            if off > std::f32::consts::PI {
                off -= std::f32::consts::TAU;
            }
            let still = n.character.velocity.length() < 0.05;
            if still {
                standing += 1;
                feet_off_max = feet_off_max.max(off.abs());
            }
            if t % 10 == 0 {
                eprintln!(
                    "shuffle-test: step {step} ({deg:+.0}) t {:.2} body {:.0} feet {:.0} off {:+.0} still {still} clip {:?} alive {}",
                    t as f32 * tick,
                    n.facing.to_degrees(),
                    n.feet().to_degrees(),
                    off.to_degrees(),
                    n.rig.animator.current().map(|c| n.rig.clips[c.0].hash),
                    n.alive,
                );
            }
        }
    }
    eprintln!(
        "shuffle-test: done; {standing} still ticks, feet off the body at most {:.0} deg",
        feet_off_max.to_degrees()
    );
}

fn fight_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    wait: f32,
) -> anyhow::Result<()> {
    use combat::{Trigger, Weapon};
    let tick = TICK.as_secs_f32();
    let here = game.focus();
    let mut soldier = game
        .scene
        .people
        .npcs
        .iter()
        .enumerate()
        .filter(|(_, n)| n.soldier && n.alive && n.landed)
        .min_by(|a, b| {
            a.1.character
                .position
                .distance(here)
                .total_cmp(&b.1.character.position.distance(here))
        })
        .map(|(i, _)| i);
    let fire = |select| Intent {
        trigger: Trigger {
            fire: true,
            aim: true,
            select,
            ..Trigger::default()
        },
        ..Intent::default()
    };
    if let Some(i) = soldier {
        // Spawns are hundreds of metres out: start the fight 25 m away.
        let at = game.scene.people.npcs[i].character.position;
        if let Some(p) = game.scene.player.as_mut() {
            let away = (here - at)
                .with_y(0.0)
                .try_normalize()
                .unwrap_or(m2_math::glam::Vec3::X);
            p.character.position = at + away * 25.0 + m2_math::glam::Vec3::Y * 2.0;
            p.character.velocity = m2_math::glam::Vec3::ZERO;
            p.landed = false;
        }
        // People come and go as she moves, so find him again by spawn.
        let spawn = game.scene.people.npcs[i].spawn;
        for _ in 0..90 {
            game.step(Intent::default(), tick);
        }
        soldier = game
            .scene
            .people
            .npcs
            .iter()
            .position(|n| n.spawn.is_some() && n.spawn == spawn);
    }
    if let Some(i) = soldier {
        let here = game.focus();
        let at = game.scene.people.npcs[i].character.position;
        eprintln!(
            "fight: shooting the soldier at {at:.1} ({:.1} m)",
            at.distance(here)
        );
        aim_at(game, game.scene.people.npcs[i].chest());
        if let (Some(world), Some(player)) = (&game.scene.world, &game.scene.player) {
            let n = &game.scene.people.npcs[i];
            let (eye, dir) = (player.eye(), player.aim_forward());
            let to = n.chest() - eye;
            let miss = (to - dir * to.dot(dir)).length();
            let blocked = world.physics.cast_ray(eye, to, to.length()).map(|h| h.0);
            eprintln!(
                "fight: eye {eye:.1} dir {dir:.2} chest {:.1} ({:.1} m, ray passes {miss:.2} m off); \
                 alive {} landed {}; world between at {blocked:?}",
                n.chest(),
                to.length(),
                n.alive,
                n.landed,
            );
            let probe = combat::Combat::aim_probe(&world.physics, &game.scene.people, player);
            eprintln!(
                "fight: aim hits {}",
                match probe {
                    Some((d, Some(j))) => format!("person {j} at {d:.1} m (target {i})"),
                    Some((d, None)) => format!("the world at {d:.1} m"),
                    None => "nothing".to_owned(),
                }
            );
        }
        for _ in 0..90 {
            let chest = game.scene.people.npcs[i].chest();
            aim_at(game, chest);
            game.step(fire(Some(Weapon::Rifle)), tick);
        }
        let n = &game.scene.people.npcs[i];
        eprintln!("fight: soldier alive {}, hp {:.0}", n.alive, n.hp);
    } else {
        eprintln!("fight: no soldier near");
    }
    // A rocket at the nearest parked vehicle in range, else by the
    // soldier.
    let here = game.focus();
    let vehicle = game
        .scene
        .vehicles
        .iter()
        .filter_map(|v| {
            let id = v.id?;
            let world = game.scene.world.as_ref()?;
            Some(
                world
                    .physics
                    .vehicle_transform(id)?
                    .transform_point3(m2_math::glam::Vec3::Y),
            )
        })
        .filter(|at| at.distance(here) < 80.0)
        .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)))
        .or_else(|| {
            soldier.map(|i| {
                game.scene.people.npcs[i].character.position + m2_math::glam::Vec3::X * 2.0
            })
        });
    if let Some(at) = vehicle {
        aim_at(game, at);
        game.step(fire(Some(Weapon::Rpg)), tick);
        for _ in 0..120 {
            game.step(Intent::default(), tick);
        }
        eprintln!(
            "fight: rocket at {at:.1}; {} wrecked",
            game.scene.vehicles.iter().filter(|v| v.wrecked).count()
        );
    }
    game.step(
        Intent {
            trigger: Trigger {
                throw: true,
                select: Some(Weapon::Rifle),
                ..Trigger::default()
            },
            ..Intent::default()
        },
        tick,
    );
    for _ in 0..200 {
        game.step(Intent::default(), tick);
    }
    // Wrecks should stay put, not slide on.
    if let Some(world) = &game.scene.world {
        for v in game.scene.vehicles.iter().filter(|v| v.wrecked) {
            if let Some(id) = v.id {
                eprintln!(
                    "fight: wreck {} at {:.1}, moving {:.2} m/s",
                    v.spec.label,
                    world
                        .physics
                        .vehicle_transform(id)
                        .map_or(m2_math::glam::Vec3::ZERO, |t| t
                            .transform_point3(m2_math::glam::Vec3::ZERO)),
                    world.physics.vehicle_velocity(id).length()
                );
            }
        }
    }
    let c = &game.combat;
    let people = &game.scene.people.npcs;
    eprintln!(
        "fight: {} hits, {} blasts; player hp {:.0}{}; {} of {} people dead ({} limp), {} soldiers alert",
        c.hits,
        c.blasts,
        c.hp,
        if c.down > 0.0 { " (down)" } else { "" },
        people.iter().filter(|n| !n.alive).count(),
        people.len(),
        people.iter().filter(|n| n.ragdoll.is_some()).count(),
        people.iter().filter(|n| n.alert).count(),
    );
    // Smoke clears and bodies settle.
    for i in 0..(wait / tick) as usize {
        game.step(Intent::default(), tick);
        if i % 30 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
    }
    // A body to look at: stand a few metres from it.
    let body = soldier.and_then(|i| {
        let doll = game.scene.people.npcs.get(i)?.ragdoll?;
        let nodes = game.scene.world.as_ref()?.physics.ragdoll_nodes(doll)?;
        let points: Vec<_> = nodes
            .iter()
            .map(|m| m.transform_point3(m2_math::glam::Vec3::ZERO))
            .collect();
        let (lo, hi) = points.iter().fold(
            (
                m2_math::glam::Vec3::splat(f32::MAX),
                m2_math::glam::Vec3::splat(f32::MIN),
            ),
            |(lo, hi), p| (lo.min(*p), hi.max(*p)),
        );
        eprintln!(
            "fight: body at {:.1}, {} nodes spanning {:.2}",
            (lo + hi) / 2.0,
            points.len(),
            hi - lo
        );
        Some((lo + hi) / 2.0)
    });
    // The picture: the body from close above, else aiming, with
    // soldiers firing back.
    if let (Some(at), Some(i)) = (body, soldier) {
        let n = &game.scene.people.npcs[i];
        eprintln!(
            "fight: body drawn: landed {}, {:.1} m from her",
            n.landed,
            n.character.position.distance(game.focus())
        );
        game.on_foot = false;
        game.camera = FlyCamera::looking_at(at + m2_math::glam::Vec3::new(1.5, 2.5, 1.5), at);
        render(backend, game, fov, aspect, None)?;
        return Ok(());
    } else if let Some(i) = soldier {
        let chest = game.scene.people.npcs[i].chest();
        aim_at(game, chest + m2_math::glam::Vec3::Y * 0.5);
    }
    for _ in 0..20 {
        game.step(
            Intent {
                trigger: Trigger {
                    aim: true,
                    ..Trigger::default()
                },
                ..Intent::default()
            },
            tick,
        );
    }
    // How far the aim clip alone points off the crosshair, and what is
    // left once the pose is turned to it.
    if let Some((_, rig)) = game.scene.player.as_ref().and_then(|p| p.model.as_ref())
        && let Some(want) = rig.aim
    {
        let pose = rig.animator.pose(&rig.skeleton, &rig.clips);
        let off = rig.aim_error(&pose, want);
        let left = rig.aimed_pose().and_then(|p| rig.aim_error(&p, want));
        let deg = |e: Option<(f32, f32)>| {
            e.map(|(y, p)| format!("yaw {:.0} pitch {:.0}", y.to_degrees(), p.to_degrees()))
        };
        eprintln!(
            "aim: clip off by {:?}, turned off by {:?}",
            deg(off),
            deg(left)
        );
    }
    render(backend, game, fov, aspect, None)?;
    Ok(())
}

/// Calls a Satellite Guided Bomb on the spot [`SATELLITE_AHEAD`] metres
/// ahead of her as a player would (the support key, the use key, the view
/// steered over it and confirmed, the wheel pressed in each wedge), for
/// the picture: the support menu just opened, looking through the
/// satellite, with the timing wheel's check after the first press, or
/// `wait` seconds (at least 0.8) after the bomb lands, from her camera.
fn satellite_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    stage: SatelliteShot,
    wait: f32,
) -> anyhow::Result<()> {
    use combat::Trigger;
    use m2_math::glam::{Vec2, Vec3};
    let tick = TICK.as_secs_f32();
    let Some(p) = game.scene.player.as_ref() else {
        return Ok(());
    };
    let her = p.character.position;
    let spot = her + Vec3::new(p.yaw.sin(), 0.0, p.yaw.cos()) * satellite_ahead();
    let goal = Vec2::new(spot.x, spot.z);
    game.support.grant(support::Kind::SatelliteBomb, 1, Some(1));
    let press = |game: &mut Game, intent: Intent| {
        game.step(intent, tick);
        game.step(Intent::default(), tick);
    };
    let keys = |trigger: Trigger| Intent {
        trigger,
        ..Intent::default()
    };
    press(
        game,
        keys(Trigger {
            support: true,
            ..Trigger::default()
        }),
    );
    if stage == SatelliteShot::Menu {
        return Ok(());
    }
    press(
        game,
        Intent {
            use_pressed: true,
            ..Intent::default()
        },
    );
    // The designator comes up, and the view opens.
    for _ in 0..60 {
        if !game.support.holding() {
            break;
        }
        game.step(Intent::default(), tick);
    }
    for i in 0..1200 {
        let Some(at) = game.support.looking() else {
            break;
        };
        let to = goal - at;
        if to.length() < 0.3 {
            break;
        }
        // Screen right is the world's -x, looking down.
        let movement = Vec2::new(-to.x, to.y).clamp_length_max(1.0);
        game.step(
            Intent {
                movement,
                ..Intent::default()
            },
            tick,
        );
        if i % 30 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
    }
    eprintln!(
        "satellite: {:?}, her at {her:.1}, the spot {goal:.1}",
        game.support.phase
    );
    if stage == SatelliteShot::View {
        return Ok(());
    }
    press(
        game,
        keys(Trigger {
            fire: true,
            ..Trigger::default()
        }),
    );
    // A press as the marker passes through each wedge; the wheel's
    // picture is of the marker in the first, before the press (as the
    // footage shows the wheel turning).
    for wedge in 0..2 {
        for _ in 0..600 {
            if game.support.wheel_ready() {
                break;
            }
            game.step(Intent::default(), tick);
        }
        if stage == SatelliteShot::Wheel {
            return Ok(());
        }
        press(
            game,
            Intent {
                use_pressed: true,
                ..Intent::default()
            },
        );
        eprintln!("satellite: wedge {wedge}: {:?}", game.support.phase);
    }
    let (hp, alive) = (
        game.combat.hp,
        game.scene.people.npcs.iter().filter(|n| n.alive).count(),
    );
    let mut landed = false;
    for i in 0..1200 {
        game.step(Intent::default(), tick);
        landed |= game
            .support
            .landed
            .iter()
            .any(|l| matches!(l, support::Impact::Bomb(_)));
        if i % 30 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
        if landed {
            break;
        }
    }
    for i in 0..(wait.max(0.8) / tick) as usize {
        game.step(Intent::default(), tick);
        if i % 10 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
    }
    eprintln!(
        "satellite: the bomb {}; her health {hp:.0} -> {:.0}, people standing {alive} -> {}, \
         script light {}, a shake of {:.2} s",
        if landed { "landed" } else { "never landed" },
        game.combat.hp,
        game.scene.people.npcs.iter().filter(|n| n.alive).count(),
        if game.sky.scripted() {
            "showing"
        } else {
            "gone"
        },
        game.support
            .shake
            .shakes
            .first()
            .map_or(0.0, |s| s.duration)
    );
    Ok(())
}

/// Blows up the fuel tank or barrel nearest where she starts for the
/// screenshot: stands 25 m off, fires a rocket at it, and takes the
/// picture looking at where it stood.
fn blast_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    options: &Options,
) -> anyhow::Result<()> {
    use combat::{Trigger, Weapon};
    let wait = options.fight_wait;
    let tick = TICK.as_secs_f32();
    let here = game.focus();
    // With the rifle, a state layer's prop that blows up (a red barrel)
    // if one is shown, else the island's nearest explosive.
    let barrel = options
        .blast_rifle
        .then(|| {
            let db = &game.scene.world.as_ref()?.index.template_db;
            let props = &game.scene.props;
            let found: Vec<(u32, m2_math::glam::Vec3)> = props
                .shown()
                .filter(|(_, p)| destruct::explodes(db, p.template))
                .filter(|(_, p)| {
                    db.names
                        .get(&p.template)
                        .is_some_and(|n| n.to_ascii_lowercase().contains("barrel"))
                })
                .filter_map(|(e, _)| Some((e, props.centre(e)?)))
                .collect();
            eprintln!("blast: {} props shown that blow up", found.len());
            found
                .into_iter()
                .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)))
                .map(|(_, at)| at)
        })
        .flatten();
    // With --vehicle, the nearest such vehicle.
    let vehicle = options.vehicle.as_deref().and_then(|want| {
        let w = game.scene.world.as_ref()?;
        game.scene
            .vehicles
            .iter()
            .filter(|v| v.spec.label.to_ascii_lowercase().contains(want))
            .filter_map(|v| {
                let m = w.physics.vehicle_transform(v.id?)?;
                let (lo, hi) = v.spec.bounds;
                Some(m.transform_point3((lo + hi) * 0.5))
            })
            .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)))
    });
    let Some(at) = vehicle.or(barrel).or_else(|| {
        game.scene
            .explosives
            .iter()
            .map(|e| e.at)
            .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)))
    }) else {
        eprintln!("blast: no explosives");
        return Ok(());
    };
    let near = |game: &Game, r: f32| {
        game.scene
            .explosives
            .iter()
            .filter(|e| e.at.distance(at) < r)
            .count()
    };
    eprintln!(
        "blast: explosive at {at:.1} ({:.0} m off); {} within 10 m, {} within 30 m",
        at.distance(here),
        near(game, 10.0),
        near(game, 30.0)
    );
    // Somewhere 20 m off with a clear line to it, trying round from
    // where she starts.
    let toward = (here - at).with_y(0.0);
    let start = toward.z.atan2(toward.x);
    let stand = (0..16)
        .map(|k| {
            let a = start + k as f32 * std::f32::consts::TAU / 16.0;
            at + m2_math::glam::Vec3::new(a.cos(), 0.0, a.sin()) * 20.0
        })
        .find(|&p| {
            let Some(world) = &game.scene.world else {
                return false;
            };
            let eye = p + m2_math::glam::Vec3::Y * 1.5;
            let to = at - eye;
            world
                .physics
                .cast_ray(eye, to, to.length())
                .is_none_or(|h| h.0 > to.length() - 6.0)
        });
    eprintln!("blast: standing at {stand:.1?}");
    if let Some(p) = game.scene.player.as_mut() {
        let toward = toward.try_normalize().unwrap_or(m2_math::glam::Vec3::X);
        p.character.position = stand.unwrap_or(at + toward * 20.0) + m2_math::glam::Vec3::Y * 2.0;
        p.character.velocity = m2_math::glam::Vec3::ZERO;
        p.landed = false;
    }
    for _ in 0..90 {
        game.step(Intent::default(), tick);
    }
    aim_at(game, at);
    if let (Some(world), Some(player)) = (&game.scene.world, &game.scene.player) {
        let (eye, dir) = (player.eye(), player.aim_forward());
        eprintln!(
            "blast: eye {eye:.1}, {:.1} m to it, aim ray hits at {:?}",
            eye.distance(at),
            world.physics.cast_ray(eye, dir, 100.0).map(|h| h.0)
        );
    }
    // Shoulder the launcher first, as a player would.
    let aim = |fire, select| Intent {
        trigger: Trigger {
            fire,
            aim: true,
            select,
            ..Trigger::default()
        },
        ..Intent::default()
    };
    if options.blast_rifle {
        // The rifle, held on it for up to 6 s, logging its health.
        let hp = |game: &Game| {
            game.scene
                .explosives
                .iter()
                .find(|e| e.at == at)
                .map(|e| (e.hp, e.gone))
        };
        game.step(aim(false, Some(Weapon::Rifle)), tick);
        for _ in 0..30 {
            aim_at(game, at);
            game.step(aim(false, None), tick);
        }
        eprintln!("blast: rifle on it, health {:?}", hp(game));
        let before = game.combat.fired.rifle;
        for i in 0..360 {
            aim_at(game, at);
            game.step(aim(true, None), tick);
            if i % 60 == 59 {
                eprintln!(
                    "blast: {} rounds, health {:?}",
                    game.combat.fired.rifle - before,
                    hp(game)
                );
            }
            if hp(game).is_some_and(|h| h.1) {
                break;
            }
        }
    } else if options.vehicle.is_some() {
        // Rockets at the vehicle until it is down to 80 health (six at
        // most), logging its health and its parts' effects after each.
        let seen = |game: &Game| {
            let w = game.scene.world.as_ref()?;
            game.scene.vehicles.iter().find_map(|v| {
                let m = w.physics.vehicle_transform(v.id?)?;
                let (lo, hi) = v.spec.bounds;
                (m.transform_point3((lo + hi) * 0.5).distance(at) < 0.5).then(|| {
                    let fx = v
                        .parts
                        .as_ref()
                        .zip(v.spec.damage.as_deref())
                        .map_or(0, |(p, dm)| p.emitters(dm).len());
                    (v.health(), fx)
                })
            })
        };
        game.step(aim(false, Some(Weapon::Rpg)), tick);
        for k in 0..6 {
            for _ in 0..30 {
                aim_at(game, at);
                game.step(aim(false, None), tick);
            }
            game.step(aim(true, None), tick);
            for _ in 0..180 {
                aim_at(game, at);
                game.step(aim(false, None), tick);
            }
            let s = seen(game);
            eprintln!("blast: rocket {}: (health, part effects) {s:?}", k + 1);
            if s.is_none_or(|s| s.0 <= 80.0) {
                break;
            }
        }
    } else {
        game.step(aim(false, Some(Weapon::Rpg)), tick);
        for _ in 0..30 {
            aim_at(game, at);
            game.step(aim(false, None), tick);
        }
        game.step(aim(true, None), tick);
    }
    eprintln!(
        "blast: rocket from {:.1?} towards {:.1?}",
        game.combat.last_launch.map(|l| l.0),
        game.combat.last_launch.map(|l| l.1)
    );
    // Until the rocket bursts (4 s at most), so the wait counts from it.
    let before = game.combat.blasts;
    for _ in 0..240 {
        game.step(Intent::default(), tick);
        if game.combat.blasts > before {
            break;
        }
    }
    let spent = game.scene.explosives.iter().filter(|e| e.gone).count();
    eprintln!(
        "blast: {} blasts, the last at {:.1?}; {spent} of {} explosives spent; player hp {:.0}",
        game.combat.blasts,
        game.combat.last_blast,
        game.scene.explosives.len(),
        game.combat.hp
    );
    if let Some(p) = &game.scene.particles {
        eprintln!(
            "blast: {} particles alive, {:.2} m from the blast on average",
            p.live(),
            p.mean_distance(at)
        );
    }
    for i in 0..(wait / tick) as usize {
        game.step(Intent::default(), tick);
        if i % 30 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
    }
    aim_at(game, at);
    game.step(Intent::default(), tick);
    render(backend, game, fov, aspect, None)?;
    if let Some(p) = &game.scene.particles {
        eprintln!(
            "blast: {} particles alive at the picture, {:.2} m from the blast on average, {} draws, {} lights",
            p.live(),
            p.mean_distance(at),
            p.draw_runs,
            p.lights_lit()
        );
    }
    // The vehicles it was at: their health and what their parts run.
    let world = game.scene.world.as_ref();
    for v in &game.scene.vehicles {
        let Some(c) = world
            .zip(v.id)
            .and_then(|(w, id)| w.physics.vehicle_transform(id))
            .map(|m| m.w_axis.truncate())
            .filter(|c| c.distance(at) < 8.0)
        else {
            continue;
        };
        let fx = v
            .parts
            .as_ref()
            .zip(v.spec.damage.as_deref())
            .map_or(0, |(p, dm)| p.emitters(dm).len());
        eprintln!(
            "blast: the {} at {c:.1}: health {:.0}, {fx} part effects running",
            v.spec.label,
            v.health()
        );
    }
    Ok(())
}

/// Rockets the nearest of the island's buildings (an object whose
/// template has health and a collapse, its model a wreck) until it comes
/// down, at most `rockets`, printing the damage it takes; pictures before,
/// and 1 s and 6 s after it comes down, beside `out`.
fn demolish_for_screenshot(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    rockets: u32,
    out: &std::path::Path,
) -> anyhow::Result<()> {
    use combat::{Trigger, Weapon};
    use m2_math::glam::Vec3;
    let tick = TICK.as_secs_f32();
    let stem = out
        .file_stem()
        .map_or("shot".into(), |s| s.to_string_lossy());
    let picture = |name: &str| out.with_file_name(format!("{stem}-{name}.ppm"));
    // The island round her in first.
    for i in 0..600 {
        game.step(Intent::default(), tick);
        if i % 30 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
        if i > 120
            && game
                .scene
                .world
                .as_ref()
                .is_some_and(|w| w.stats().pending == 0)
        {
            break;
        }
    }
    let here = game.focus();
    let Some(world) = &game.scene.world else {
        return Ok(());
    };
    let db = &world.index.template_db;
    let mut blasts: Vec<String> = db
        .explosions
        .iter()
        .filter_map(|(id, e)| {
            let n = db.names.get(id)?;
            Some(format!(
                "{n:?} {:.0} m {:.0}..{:.0}",
                e.radius, e.damage, e.least
            ))
        })
        .collect();
    blasts.sort();
    eprintln!("demolish: blasts: {}", blasts.join("; "));
    let target = world
        .near(here, 150.0)
        .into_iter()
        .filter(|&(i, _)| {
            let o = &world.index.objects[i];
            world.loose_mass(i).is_none()
                && world.object_model(i).is_some_and(|m| m.has_wreck())
                && db
                    .durability
                    .get(&o.template)
                    .is_some_and(|d| !d.invincible && d.health > 0.0 && d.collapse.is_some())
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let Some((i, _)) = target else {
        eprintln!("demolish: no building within 150 m of {here:.1}");
        return Ok(());
    };
    let o = world.index.objects[i];
    let (lo, hi) = world
        .object_model(i)
        .map_or((Vec3::ZERO, Vec3::ZERO), |m| m.bounds);
    let at = o.position + o.rotation * ((lo + hi) * 0.5);
    eprintln!(
        "demolish: object {i} model {:08x} template {:08x} {:?} at {:.1}, {:.1?} m, {:?}",
        o.model,
        o.template,
        db.names.get(&o.template),
        o.position,
        hi - lo,
        db.durability.get(&o.template)
    );
    // Stand 35 m off with a clear line to it, trying round from where she
    // starts.
    let toward = (here - at).with_y(0.0);
    let start = toward.z.atan2(toward.x);
    let far = 35.0 + (hi - lo).with_y(0.0).length() * 0.5;
    let stand = (0..16)
        .map(|k| {
            let a = start + k as f32 * std::f32::consts::TAU / 16.0;
            at.with_y(o.position.y) + Vec3::new(a.cos(), 0.0, a.sin()) * far
        })
        .find(|&p| {
            let eye = p + Vec3::Y * 1.5;
            let to = at - eye;
            world
                .physics
                .cast_ray(eye, to, to.length())
                .is_none_or(|h| h.0 > to.length() - (hi - lo).length() * 0.5)
        });
    // On the ground there, which needn't be as high as the building's foot.
    let stand = stand.unwrap_or(at.with_y(o.position.y) + toward.normalize_or(Vec3::X) * far);
    let stand = world
        .physics
        .island_below(stand.with_y(stand.y + 200.0), 400.0)
        .map_or(stand, |g| stand.with_y(g));
    eprintln!("demolish: standing at {stand:.1}");
    if let Some(p) = game.scene.player.as_mut() {
        p.character.position = stand + Vec3::Y * 2.0;
        p.character.velocity = Vec3::ZERO;
        p.landed = false;
    }
    for k in 0..120 {
        game.step(Intent::default(), tick);
        if k % 30 == 0 {
            render(backend, game, fov, aspect, None)?;
        }
    }
    let aim = |fire, select| Intent {
        trigger: Trigger {
            fire,
            aim: true,
            select,
            ..Trigger::default()
        },
        ..Intent::default()
    };
    aim_at(game, at);
    game.step(aim(false, Some(Weapon::Rpg)), tick);
    render(backend, game, fov, aspect, None)?;
    write_ppm(backend, &picture("before"))?;
    eprintln!(
        "demolish: player at {:.1?}, landed {:?}, on foot {}, weapon {:?}",
        game.scene.player.as_ref().map(|p| p.character.position),
        game.scene.player.as_ref().map(|p| p.landed),
        game.on_foot,
        game.combat.weapon
    );
    let mut fired = 0;
    while fired < rockets && !game.destruction.destroyed.contains(&i) {
        for _ in 0..30 {
            aim_at(game, at);
            game.step(aim(false, None), tick);
        }
        game.step(aim(true, None), tick);
        fired += 1;
        for _ in 0..120 {
            aim_at(game, at);
            game.step(aim(false, None), tick);
        }
        eprintln!(
            "demolish: rocket {fired} from {:.1?}, {} blasts, the last at {:.1?}; damage {:.0}",
            game.combat.last_launch.map(|l| l.0),
            game.combat.blasts,
            game.combat.last_blast,
            game.destruction.damage(i)
        );
    }
    // No rocket left her (she hasn't landed where she stands): blasts at
    // its middle as a rocket's would be, to see it come down all the same.
    if game.combat.last_launch.is_none()
        && let (Some(world), Some(install)) =
            (game.scene.world.as_mut(), game.scene.install.as_ref())
    {
        for k in 0..rockets {
            if game.destruction.destroyed.contains(&i) {
                break;
            }
            for blast in crate::game::rocket_blasts(&world.index.template_db, at) {
                game.destruction
                    .blast(world, &mut game.scene.props, Some(install), blast);
            }
            eprintln!(
                "demolish: no rocket left her; direct blast {} at {at:.1}: damage {:.0}",
                k + 1,
                game.destruction.damage(i)
            );
        }
    }
    if !game.destruction.destroyed.contains(&i) {
        eprintln!("demolish: still standing after {fired} rockets");
        return Ok(());
    }
    for (name, wait) in [("1s", 1.0), ("2s", 1.0), ("6s", 4.0)] {
        for k in 0..(wait / tick) as usize {
            aim_at(game, at);
            game.step(Intent::default(), tick);
            if k % 30 == 0 {
                render(backend, game, fov, aspect, None)?;
            }
        }
        render(backend, game, fov, aspect, None)?;
        write_ppm(backend, &picture(name))?;
        eprintln!(
            "demolish: {name}: taken {}, {}; player at {:.1?}",
            game.scene.world.as_ref().is_some_and(|w| w.is_taken(i)),
            game.scene.props.counts(),
            game.scene.player.as_ref().map(|p| p.character.position)
        );
        if let Some(world) = &game.scene.world
            && let Some(report) = game
                .scene
                .props
                .pieces_report(&world.physics, destruct::key(i))
        {
            eprintln!("demolish: {name}: pieces {report}");
        }
        if let Some(world) = &game.scene.world
            && let Some(s) = game.scene.props.describe(&world.physics, destruct::key(i))
        {
            eprintln!("demolish: {name}: {s}");
        }
    }
    Ok(())
}

/// A frame this long always logs a `hitch:` line with its parts' times.
const HITCH_MS: f32 = 100.0;
/// One this long does when it also took [`HITCH_OVER`] times what frames
/// lately take: a stutter shows, and a steady 17 frames a second doesn't
/// log every one of them.
const HITCH_LEAST_MS: f32 = 50.0;
const HITCH_OVER: f32 = 1.5;

/// Tells the frames that log a `hitch:` line from the rest. Invented, as
/// all the log is.
#[derive(Debug, Default)]
struct Hitches {
    /// Milliseconds a frame lately, as a running average.
    usual: f32,
}

impl Hitches {
    /// Takes in a frame of `ms`: what frames usually took before it, when
    /// it is a hitch.
    fn note(&mut self, ms: f32) -> Option<f32> {
        let usual = self.usual;
        self.usual = if usual > 0.0 {
            usual * 0.9 + ms * 0.1
        } else {
            ms
        };
        (ms >= HITCH_MS || (ms >= HITCH_LEAST_MS && ms >= usual * HITCH_OVER)).then_some(usual)
    }
}

/// The spans a frame is made of, none within another.
const FRAME_PARTS: [&str; 5] = ["ticks", "hud", "stream", "draw", "present"];

/// Milliseconds of a frame of `ms` in none of [`FRAME_PARTS`].
fn untimed(ms: f32, spent: &[(&'static str, Duration)]) -> f32 {
    let timed: f32 = spent
        .iter()
        .filter(|(name, _)| FRAME_PARTS.contains(name))
        .map(|(_, t)| t.as_secs_f32() * 1000.0)
        .sum();
    (ms - timed).max(0.0)
}

/// The vehicles there are, for the log: all, those with a body in the
/// world, wrecks, and the road traffic out against the most its zone
/// wants (0x82266090).
fn vehicle_line(vehicles: &[scene::ParkedVehicle], (out, wanted): (usize, usize)) -> String {
    format!(
        "{} vehicles ({} in the world, {} wrecked, road traffic {out} of {wanted} wanted)",
        vehicles_there(vehicles),
        vehicles.iter().filter(|v| v.id.is_some()).count(),
        vehicles.iter().filter(|v| v.wrecked).count(),
    )
}

/// How many vehicles there are: the scene's list, but for the empty slots
/// of those gone for good ([`scene::ParkedVehicle::leave`]).
fn vehicles_there(vehicles: &[scene::ParkedVehicle]) -> usize {
    vehicles.iter().filter(|v| !v.gone).count()
}

/// The vehicles by who put them there (`vehicles by kind:`), so a count
/// that climbs says of what: how many each has, and of those how many have
/// a body in the world and how many are wrecks. The log's own.
fn vehicle_kinds(vehicles: &[scene::ParkedVehicle]) -> String {
    let mut kinds = [
        "the scripts' own",
        "the layers', the scripts' now",
        "the layers' and their spawners'",
        "road traffic",
        "sent by a pursuit",
        "parked by us",
    ]
    .map(|name| (name, [0; 3]));
    for v in vehicles.iter().filter(|v| !v.gone) {
        let k = match (v.guid, v.spot) {
            (Some(g), _) if g >= m2_game::api::FIRST_SPAWNED => 0,
            (Some(_), _) => 1,
            (None, Some((e, _, _))) if e >= pursuers::FIRST_ENTITY => 4,
            (None, Some((e, _, _))) if e >= roads::BASE => 3,
            (None, Some(_)) => 2,
            (None, None) => 5,
        };
        let n = &mut kinds[k].1;
        n[0] += 1;
        n[1] += usize::from(v.id.is_some());
        n[2] += usize::from(v.wrecked);
    }
    let list: Vec<String> = kinds
        .iter()
        .filter(|(_, n)| n[0] > 0)
        .map(|(name, [n, placed, wrecks])| {
            format!("{name} {n} ({placed} placed, {wrecks} wrecked)")
        })
        .collect();
    let empty = vehicles.iter().filter(|v| v.gone).count();
    format!("vehicles by kind: {}; empty slots {empty}", list.join(", "))
}

/// The GPU's milliseconds in each stage, by name.
fn stage_line(stages: &[f64]) -> String {
    m2_render::gpu::timer::STAGES
        .iter()
        .zip(stages)
        .map(|(name, ms)| format!("{name} {ms:.2}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Seconds between the frame-rate lines play logs ([`Pace`]).
const PACE_EVERY: f32 = 30.0;

/// Seconds of play between a headless run's `lua:` memory lines.
const LUA_LOG_EVERY: f32 = 300.0;

/// The frame rate in play, logged every [`PACE_EVERY`] seconds as a
/// `pace:` line: frames a second, the slowest frame, and how many frames
/// took over 50 ms (under 20 fps), so a playtest's log says where play
/// slowed, which a title bar's count can't (playtest 5's report of a
/// lower frame rate had no numbers behind it).
#[derive(Debug, Default)]
struct Pace {
    /// When the current span started, and the last frame.
    since: Option<(Instant, Instant)>,
    frames: u32,
    slowest: Duration,
    slow: u32,
    /// The span's frame times, for its 1% low and percentiles.
    times: frametimes::FrameTimes,
}

impl Pace {
    /// A frame drawn at `now` in a window `size` pixels: the line to log
    /// when a span is over, and its seconds.
    fn frame(&mut self, now: Instant, size: (u32, u32)) -> Option<(String, f32)> {
        let Some((start, last)) = self.since else {
            self.since = Some((now, now));
            // What was timed before play (loading) is not the span's.
            let _ = spans::take();
            return None;
        };
        let took = now - last;
        self.frames += 1;
        self.times.push(took.as_secs_f32() * 1000.0);
        self.slowest = self.slowest.max(took);
        if took > Duration::from_millis(50) {
            self.slow += 1;
        }
        self.since = Some((start, now));
        let span = (now - start).as_secs_f32();
        if span < PACE_EVERY {
            return None;
        }
        let t = self.times.summary();
        let line = format!(
            "pace: {:.0} fps over {span:.0} s, slowest frame {:.0} ms, {} over 50 ms, {}x{}, \
             1% low {:.0} fps, 0.1% low {:.0} fps, frame ms p50 {:.1} p99 {:.1}",
            self.frames as f32 / span,
            self.slowest.as_secs_f32() * 1000.0,
            self.slow,
            size.0,
            size.1,
            t.low1,
            t.low01,
            t.p50,
            t.p99
        );
        *self = Self {
            since: Some((now, now)),
            ..Self::default()
        };
        Some((line, span))
    }
}

/// GPU milliseconds a frame, all stages and each
/// ([`m2_render::gpu::timer::STAGES`]), over the frames timed, then the
/// CPU's milliseconds encoding each stage and finishing the submit.
fn gpu_line(g: &m2_render::gpu::timer::GpuTimes) -> String {
    let n = f64::from(g.frames.max(1));
    let stages = stage_line(&g.stages.map(|ms| ms / n));
    let c = f64::from(g.cpu_frames.max(1));
    let cpu: Vec<String> = m2_render::gpu::timer::STAGES
        .iter()
        .chain(&["finish", "submit"])
        .zip(g.cpu)
        .map(|(name, ms)| format!("{name} {:.2}", ms / c))
        .collect();
    format!(
        "ms a frame {:.2} over {} frames ({stages}), slowest {:.2} ({}); encode cpu ms a frame ({})",
        g.per_frame(),
        g.frames,
        g.slowest.iter().sum::<f64>(),
        stage_line(&g.slowest),
        cpu.join(", ")
    )
}

struct Running {
    window: Arc<Window>,
    backend: Box<WgpuBackend>,
    game: Box<Game>,
    audio: sound::GameAudio,
    /// Online co-op, when hosting or joining.
    coop: Option<coop::Coop>,
    /// Whether she was driving last tick (getting in is worth a word).
    was_driving: bool,
    input: Input,
    /// The Xbox pad, read each frame into `input`.
    pad: pad::Pad,
    /// The mouse is captured and its pointer hidden: in play, as the
    /// game's (the pointer shows only in the front end and the pause
    /// menu), unless the mouse key let it go (`released`) or the window
    /// lost the focus.
    mouse_look: bool,
    released: bool,
    /// Keyboard input is ignored while another window has focus.
    focused: bool,
    /// Alt is held (Alt+Enter toggles fullscreen).
    alt: bool,
    /// What F11 and Alt+Enter toggle between.
    display: display::Display,
    /// The pause menu's keyboard table waits for a key or mouse button:
    /// the next one pressed goes to it, not to play.
    capturing: bool,
    culling: bool,
    /// In the background (Android): no surface to draw to, and play waits.
    background: bool,
    last: Instant,
    lag: Duration,
    fps: (Instant, u32),
    /// The frame rate as logged ([`Pace`]).
    pace: Pace,
    hitches: Hitches,
    title: String,
    hud: ui::Hud,
    egui: egui_winit::State,
    mission: Option<mission::MissionLink>,
    hijacks: Option<hijack::Hijacks>,
    /// The launch's movies and front end (`--alpha`).
    flow: Option<flow::Flow>,
    /// The GUI's named buttons pressed since the last frame (Enter is
    /// `"selection"`), for the game HUD's scripts.
    buttons: Vec<String>,
    /// The pad buttons pressed for a dialog box the scripts have up
    /// ([`dialog_button`]), for the game HUD's.
    dialog_keys: Vec<&'static str>,
    /// The developer's keys work ([`App::dev`]).
    dev: bool,
    /// `--grapple`: the grappling hook without the scripts' leave.
    grapple: bool,
    /// The cheat menu's god mode and infinite ammo ([`cheats::keep_up`]).
    cheats: cheats::Toggles,
    /// The console cheat codes as they are typed on the PDA, and the
    /// presses the keys made for them since the last tick.
    console_cheats: m2_game::console_cheats::Entry,
    console_keys: Vec<m2_game::console_cheats::Button>,
    /// The letters typed in play, for the cheat menu's code ([`cheats::CODE`]).
    cheat_code: cheats::CodeWatch,
    /// The code was typed: the cheat menu comes up on the next frame.
    cheat_typed: bool,
    /// Play is to start again ([`App::start_again`]): the pause menu's
    /// Quit, or a load that starts the scripts again.
    again: Option<Again>,
    /// The unloading that `again` leads to, watched.
    unload: Option<unload::Unload>,
    /// The save play starts from once the front end is up
    /// ([`Once::start_save`]).
    start_save: Option<PathBuf>,
    /// `--quit-check`, as far as it is ([`QuitCheck`]).
    quit_check: Option<QuitCheck>,
    /// `--restart-check`, as far as it is.
    restart_check: Option<restart_check::RestartCheck>,
    /// What has the world's sounds held ([`m2_engine::Mixer::hold`]).
    sound_held: SoundHold,
    /// When to load the player's own save as the pause menu does (`--load-at`):
    /// a test of loading in play.
    load_at: Option<Instant>,
    /// When to open the pause menu as Escape does (`--pause-at`): a test of
    /// pausing in play (the pause music).
    pause_at: Option<Instant>,
    /// `--newgame-cover-check`'s frames, and when it gives up.
    cover_check: Option<(cover::Check, Instant)>,
    /// The new game was started for the check.
    cover_check_started: bool,
    /// `--new-game` or `--load-slot`, not yet done.
    start: Option<flow::Start>,
    /// `--launch-check`: what was asked, the hero play should start as
    /// once known (the save's, read as it loads), and when it gives up.
    launch_check: Option<LaunchCheck>,
}

/// `--launch-check`'s state.
#[derive(Debug)]
struct LaunchCheck {
    start: flow::Start,
    want: Option<Hero>,
    limit: Instant,
}

struct App {
    config: Config,
    install: Option<Install>,
    mode: Mode,
    /// Start with back-face culling off.
    double_sided: bool,
    /// Start flying rather than on foot.
    fly: bool,
    /// The developer's keys work: the free camera, quick save and load,
    /// back-face culling, the gait cycle. Off in the whole game's launch
    /// (`--alpha`, or no options) unless `--dev` asks: there the free
    /// camera would leave her body wherever the scripts lose track of
    /// it, and a quick load puts the world back without the scripts'
    /// state.
    dev: bool,
    /// `--grapple`: the grappling hook without the scripts' leave.
    grapple: bool,
    /// Run the mission scripts.
    mission: bool,
    /// Lua to run before they start (`--mission-driver`, `--mission-run`).
    mission_drivers: Vec<(String, String)>,
    /// Online co-op to host or join (`--host`, `--join`).
    coop: Option<coop::Setup>,
    /// Each step aboard a tank writes where its camera is
    /// (`--tank-camera-log`, [`tank_camera_log`]).
    tank_camera_log: bool,
    /// Each frame of a hijack writes where its camera is
    /// (`--hijack-camera-log`, [`hijack_camera_log`]).
    hijack_camera_log: bool,
    /// Our stand-in HUD instead of the game's own.
    old_hud: bool,
    hijack_crew: Option<String>,
    /// Support items to call in (`--support`).
    support: Vec<String>,
    /// The whole game's launch (`--alpha`): boot movies (unless
    /// `no_boot`), front end, the scripts' movies.
    alpha: bool,
    no_boot: bool,
    /// End the scripts' skip mode after their start (unless
    /// `--skip-mode-on`).
    skip_mode_off: bool,
    /// The scripts' "player joined" callback is called for her
    /// (not `--no-script-join`).
    script_join: bool,
    /// The story skipped to this contract (`--skip-to`).
    skip_to: Option<(String, bool)>,
    /// Weapons to start with (`--gun`).
    guns: Vec<String>,
    /// Where each road car is logged (`--traffic-log`).
    traffic_log: Option<PathBuf>,
    /// That log, between one world and the next ([`Self::start_again`]).
    traffic_log_kept: Option<Box<traffic_log::TrafficLog>>,
    once: Once,
    /// `--newgame-cover-check`.
    newgame_cover_check: bool,
    /// `--launch-check`.
    launch_check: bool,
    /// `--quit-check`.
    quit_check: Option<QuitCheck>,
    /// `--quit-limit-check`, until its quit.
    quit_limit_check: Option<unload::Stuck>,
    /// `--restart-check`, as far as it is.
    restart_check: Option<restart_check::RestartCheck>,
    /// On the heap, as `Running::game` is: every copy of either on the way
    /// here took its size again of the main thread's stack, and Windows
    /// gives that 1 MB (`docs/fidelity/gaps/quit-stack-overflow.md`).
    state: Option<Box<Running>>,
    error: Option<anyhow::Error>,
}

/// What the launch asked for that is done once: play started again in the
/// same window ([`App::start_again`]) doesn't do it again.
#[derive(Clone, Debug, Default)]
struct Once {
    /// A save to start from (`--load`).
    load: Option<save::SaveGame>,
    /// `--new-game` or `--load-slot`.
    start: Option<flow::Start>,
    /// A save loaded in play, which play starts from once the front end is
    /// up, as from its Load Game.
    start_save: Option<PathBuf>,
    /// Seconds into play to load the player's own save (`--load-at`).
    load_at: Option<f32>,
    pause_at: Option<f32>,
    /// Start at the front end, without the boot movies (`--to-front-end`).
    to_front_end: bool,
}

impl Once {
    /// What is asked of the next start for `what`, `menus` if the game has
    /// its front end.
    fn again(&mut self, what: &Again, menus: bool) {
        *self = Self {
            to_front_end: menus,
            ..Self::default()
        };
        match what {
            Again::Save(path) if menus => self.start_save = Some(path.clone()),
            Again::Save(path) => match save::SaveGame::read(path) {
                Ok(s) => self.load = Some(s),
                Err(e) => eprintln!("load: could not load: {e:#}"),
            },
            Again::FrontEnd => {}
        }
    }
}

/// Why play starts again ([`App::start_again`]).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Again {
    /// The pause menu's Quit: the game goes back to its main menu.
    FrontEnd,
    /// Loading a save with the scripts' data starts the world and the
    /// scripts afresh, as the game does.
    Save(PathBuf),
}

/// `--quit-check`: play, Quit, the front end and play again, four Quits in
/// all (the third hung on 2026-12-24, [`unload`]), then play, save and load
/// that save, all in the one window.
#[derive(Clone, Copy, Debug)]
struct QuitCheck {
    /// Quits taken so far.
    quits: u32,
    /// When the last one was taken (the start, before any).
    since: Instant,
    /// The window it all has to stay in.
    window: Option<WindowId>,
    /// The save it made is being loaded, or has been.
    loading: bool,
}

impl Default for QuitCheck {
    fn default() -> Self {
        Self {
            quits: 0,
            since: Instant::now(),
            window: None,
            loading: false,
        }
    }
}

/// `--quit-check`'s Quits, and how long each step may take (both invented:
/// a check's).
const QUIT_CHECK_QUITS: u32 = 4;
const QUIT_CHECK_LIMIT: Duration = Duration::from_secs(240);

impl App {
    /// Opens the window.
    fn open_window(
        &self,
        event_loop: &ActiveEventLoop,
    ) -> anyhow::Result<(Arc<Window>, display::Display)> {
        let w = &self.config.window;
        let monitor = display::first_monitor(event_loop);
        // Windowed, no larger than the monitor; fullscreen as the
        // settings keep it ([`display`]).
        let (full, put) =
            display::fullscreen_for(monitor.clone(), w.mode, (w.width, w.height), w.refresh);
        let mut attributes = Window::default_attributes()
            .with_title("Mercenaries 2 (beta)")
            .with_inner_size(display::fit((w.width, w.height), monitor.as_ref()))
            .with_fullscreen(full);
        // The original game's icon, from the install.
        if let Some(icons) = self.install.as_ref().and_then(|i| game_icon::load(&i.root)) {
            #[cfg(windows)]
            {
                use winit::platform::windows::WindowAttributesExtWindows;
                attributes = attributes.with_taskbar_icon(Some(icons.taskbar));
            }
            #[cfg(not(windows))]
            let _ = icons.taskbar;
            attributes = attributes.with_window_icon(Some(icons.window));
        }
        let window = Arc::new(event_loop.create_window(attributes)?);
        let mut display = display::Display::new(w);
        eprintln!("{}", display.start(&*window, &put, w));
        Ok((window, display))
    }

    /// Ends play and starts it again in the same window, as the game goes
    /// back to its main menu or loads a save: a second copy of the program
    /// was started for it before, whose window came up behind this one's
    /// while this one was still closing (playtest 2026-12-17).
    ///
    /// Not inlined, nor is what it calls to end play and to start it: the
    /// window's every event would hold their stack, and the start that of
    /// the end.
    #[inline(never)]
    fn start_again(&mut self, event_loop: &ActiveEventLoop, what: &Again) {
        let Some(mut old) = self.state.take() else {
            return;
        };
        let began = Instant::now();
        let unload = old
            .unload
            .take()
            .unwrap_or_else(|| unload::Unload::start("starting again"));
        unload.step("letting the mouse go");
        old.set_mouse_look(false);
        self.quit_check = old.quit_check;
        self.restart_check = old.restart_check;
        self.traffic_log_kept = old.game.roads.take_log();
        let menus = old.flow.is_some();
        // The world and the GPU go first: a window has one swap chain.
        let window = old.let_go(&unload, |w| w);
        let dropped = began.elapsed();
        self.once.again(what, menus);
        // Without the front end the save is read here.
        if let (Some(check), Some(_)) = (&mut self.restart_check, &self.once.load) {
            check.save_loaded();
        }
        let started = unload.run(unload::NEW_WORLD, || self.start(window, Some(&unload)));
        unload.finish();
        match started {
            Ok(state) => {
                eprintln!(
                    "start again: {what:?}: the old world gone in {dropped:.1?}, the new one \
                     up in {:.1?}",
                    began.elapsed()
                );
                state.window.request_redraw();
                self.state = Some(state);
            }
            Err(e) => self.fail(event_loop, e),
        }
    }

    /// Starts the game in `window`; after another's `unload`, as steps of
    /// that, each with the time a step may take. In parts, none of which holds
    /// the stack of another: the scene's goes deepest.
    #[inline(never)]
    fn start(
        &mut self,
        (window, display): (Arc<Window>, display::Display),
        unload: Option<&unload::Unload>,
    ) -> anyhow::Result<Box<Running>> {
        let step = |step| {
            if let Some(unload) = unload {
                unload.step(step);
            }
        };
        let mut backend = self.start_renderer(&window, &display)?;
        step("the new world's scene");
        let game = self.start_game(&mut backend)?;
        self.start_play((window, display), backend, game, &step)
    }

    /// The renderer of a start ([`Self::start`]).
    #[inline(never)]
    fn start_renderer(
        &self,
        window: &Arc<Window>,
        display: &display::Display,
    ) -> anyhow::Result<Box<WgpuBackend>> {
        let w = &self.config.window;
        let size = window.inner_size();
        let mut backend =
            WgpuBackend::for_window(window.clone(), size.width, size.height, w.vsync)?;
        eprintln!("adapter: {:?}", backend.adapter_summary());
        warmup::start(&mut backend, false);
        backend.set_render_scale(w.render_scale);
        backend.set_world_size(display.picture());
        backend.set_motion_blur(w.motion_blur);
        if !w.motion_blur {
            eprintln!("motion blur: off ([window] motion_blur in the settings)");
        }
        backend.set_light_shadows(cfg!(target_os = "android"));
        if w.render_scale < 1.0 {
            eprintln!(
                "render scale: the world drawn at {:.2} of the window",
                w.render_scale
            );
        }
        Ok(Box::new(backend))
    }

    /// The world and the game of a start ([`Self::start`]).
    #[inline(never)]
    fn start_game(&mut self, backend: &mut WgpuBackend) -> anyhow::Result<Box<Game>> {
        let mut game = build_scene(
            backend,
            self.install.as_ref(),
            &self.mode,
            self.double_sided,
            self.config.world.sea_level,
            self.mission,
            self.config.hero,
            true,
        )?;
        start_startup(
            &mut game,
            self.install.as_ref(),
            &self.mode,
            self.mission,
            self.once.load.as_ref(),
        );
        game.scene.people.smarter = self.config.enhanced.smarter_ai;
        game.semi_gain = self.config.enhanced.semi_engine_gain;
        game.tank_camera_log = self.tank_camera_log;
        game.hijack_camera_log = self.hijack_camera_log;
        give_guns(&mut game, &self.guns);
        game.roads.keep_log(self.traffic_log_kept.take());
        game.roads.log_to(self.traffic_log.as_deref())?;
        if self.fly {
            game.on_foot = false;
        }
        Ok(game)
    }

    /// The rest of a start ([`Self::start`]), on `backend` and with `game`.
    #[inline(never)]
    fn start_play(
        &mut self,
        (window, display): (Arc<Window>, display::Display),
        backend: Box<WgpuBackend>,
        game: Box<Game>,
        step: &dyn Fn(&'static str),
    ) -> anyhow::Result<Box<Running>> {
        let adapter = backend.adapter_summary();
        let size = window.inner_size();
        let focused = window.has_focus();
        step("the new world's HUD");
        let mut hud = ui::Hud::new();
        hud.game = game_hud(self.install.as_ref(), &self.mode, self.old_hud, &game);
        hud.loading = loading_screen(self.install.as_ref());
        // The loading hints count on from the profile's counter.
        hud.profile = true;
        hud.dev = self.dev;
        eprintln!(
            "keys: the developer's (F4 free camera, F5/F9 quick save and load, F3 culling, \
             N gait, F7 cheat menu) {}",
            if self.dev { "on" } else { "off (--dev)" }
        );
        let egui = egui_winit::State::new(
            hud.ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        step("the new world's sound, scripts and front end");
        let mut running = Box::new(Running {
            title: format!(
                "Mercenaries 2 (beta) - {} on {}",
                adapter.name, adapter.backend
            ),
            window,
            display,
            backend,
            game,
            audio: {
                let mut audio = sound::GameAudio::start(self.install.as_ref());
                audio.hero = self.config.hero;
                audio
            },
            coop: self
                .coop
                .as_ref()
                .map(|s| coop::Coop::start(s, self.config.hero)),
            was_driving: false,
            input: Input::default(),
            pad: {
                let mut pad = pad::Pad::default();
                pad.touch.resize(size.width, size.height);
                pad
            },
            mouse_look: false,
            released: false,
            focused,
            alt: false,
            capturing: false,
            culling: !self.double_sided,
            background: false,
            last: Instant::now(),
            lag: Duration::ZERO,
            fps: (Instant::now(), 0),
            pace: Pace::default(),
            hitches: Hitches::default(),
            egui,
            hud,
            mission: match (&self.install, &self.mode) {
                (Some(install), Mode::Island(_)) if self.mission => Some(
                    mission::MissionLink::start(install, self.mission_drivers.clone())
                        .with_save(self.once.load.take())
                        .with_keys(self.config.keys.clone())
                        .with_support(self.support.clone())
                        .with_movies(self.alpha)
                        .with_skip_mode_off(self.skip_mode_off)
                        .with_script_join(self.script_join)
                        .with_skip_to(self.skip_to.clone())
                        .with_subtitles(self.config.options.subtitles),
                ),
                _ => None,
            },
            hijacks: match (&self.install, &self.mode) {
                (Some(install), Mode::Island(_)) => {
                    Some(hijack::Hijacks::start(install, self.hijack_crew.clone()))
                }
                _ => None,
            },
            flow: match &self.install {
                Some(install) if self.alpha => Some(flow::Flow::new(
                    install.clone(),
                    !self.no_boot || self.once.to_front_end,
                    !self.once.to_front_end,
                    self.config.hero,
                    self.config.options.subtitles,
                )),
                _ => None,
            },
            buttons: Vec::new(),
            dialog_keys: Vec::new(),
            dev: self.dev,
            grapple: self.grapple,
            cheats: cheats::Toggles::default(),
            console_cheats: m2_game::console_cheats::Entry::default(),
            console_keys: Vec::new(),
            cheat_code: cheats::CodeWatch::default(),
            cheat_typed: false,
            again: None,
            unload: None,
            start_save: self.once.start_save.take(),
            quit_check: self.quit_check,
            restart_check: self.restart_check,
            sound_held: SoundHold::None,
            load_at: self
                .once
                .load_at
                .map(|s| Instant::now() + Duration::from_secs_f32(s)),
            pause_at: self
                .once
                .pause_at
                .map(|s| Instant::now() + Duration::from_secs_f32(s)),
            cover_check: self.newgame_cover_check.then(|| {
                eprintln!(
                    "newgame-cover-check: New Game once the front end is up; PASS needs no world                      frame before the intro and her placed and standing when the cover drops"
                );
                let decoder = movie::ffmpeg();
                eprintln!(
                    "newgame-cover-check: movie decoder {}",
                    decoder
                        .as_ref()
                        .map_or("none (a skipped intro passes, noted)".to_owned(), |p| {
                            format!("{} (the intro must present a frame)", p.display())
                        })
                );
                (
                    cover::Check {
                        decoder: decoder.is_some(),
                        ..cover::Check::default()
                    },
                    Instant::now() + COVER_CHECK_LIMIT,
                )
            }),
            cover_check_started: false,
            launch_check: match (self.launch_check, self.once.start) {
                (true, Some(start)) => {
                    eprintln!(
                        "launch-check: {start:?} once the front end is up; PASS needs play started from it as the hero asked"
                    );
                    Some(LaunchCheck {
                        start,
                        want: matches!(start, flow::Start::NewGame).then_some(self.config.hero),
                        limit: Instant::now() + LAUNCH_CHECK_LIMIT,
                    })
                }
                (true, None) => {
                    eprintln!("launch-check: FAIL needs --new-game or --load-slot");
                    errlog::exit(1);
                }
                _ => None,
            },
            start: self.once.start.take(),
        });
        running.apply_options(&self.config);
        Ok(running)
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, e: anyhow::Error) {
        // Not an end: [`run`] starts again on X11 and says why.
        if needs_x11(&e).is_none() {
            eprintln!("error: {e:#}");
        }
        self.error = Some(e);
        event_loop.exit();
    }
}

impl Running {
    /// Play is to start again: [`App::start_again`] takes it up at the
    /// window's next event. The unloading is watched from here on, so a
    /// frame that never ends is seen too. A Quit that never gets past a
    /// step of its unloading, or of the start after it, closes the program
    /// instead, as a failure, so that the launcher says so; its limit is set
    /// before `said` goes to the log, in case that takes nothing. The frames
    /// after the start have no limit, nor has loading a save.
    fn go_again(&mut self, what: Again, said: &str) {
        const FROM: &str = "the last frame";
        let quits = what == Again::FrontEnd;
        self.again = Some(what);
        self.unload.get_or_insert_with(|| {
            if quits {
                unload::Unload::start_limited(FROM, unload::QUIT_LIMIT, 1)
            } else {
                unload::Unload::start(FROM)
            }
        });
        eprintln!("{said}");
    }

    /// Drops play a step at a time, each said in the log ([`unload`]), in
    /// the order the fields stand in (the order it all went in before).
    /// The window and how it is shown go to `window_to` once the renderer
    /// is gone; what it gives comes back.
    #[inline(never)]
    fn let_go<T>(
        self: Box<Self>,
        unload: &unload::Unload,
        window_to: impl FnOnce((Arc<Window>, display::Display)) -> T,
    ) -> T {
        let Self {
            window,
            backend,
            mut game,
            mut audio,
            coop,
            pad,
            display,
            mut hud,
            egui,
            mission,
            hijacks,
            flow,
            // Plain values: nothing to wait for.
            ..
        } = *self;
        unload.run("the renderer", || drop(backend));
        let kept = window_to((window, display));
        unload.run("the streamed island and its loader", || {
            drop(game.scene.world.take());
        });
        unload.run("the rest of the game", || drop(game));
        unload.run("the sound's output", || audio.out.close());
        unload.run("the rest of the sound", || drop(audio));
        unload.run("co-op and the pad", || drop((coop, pad)));
        hud.let_go(unload);
        unload.run("the window's interface state", || drop((hud, egui)));
        unload.run("the mission's scripts", || drop(mission));
        unload.run("the hijack scripts", || drop(hijacks));
        unload.run("the front end and movies", || drop(flow));
        kept
    }

    fn set_mouse_look(&mut self, on: bool) {
        // winit has no grab on Android: the activity captures the pointer.
        #[cfg(target_os = "android")]
        let grab = {
            android::capture_pointer(on);
            Ok::<(), ()>(())
        };
        #[cfg(not(target_os = "android"))]
        let grab = if on {
            self.window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| self.window.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            self.window.set_cursor_grab(CursorGrabMode::None)
        };
        if grab.is_ok() {
            self.window.set_cursor_visible(!on);
            self.mouse_look = on;
        }
    }

    /// Captures the mouse and hides its pointer in play, and lets it go
    /// in the front end and the pause menu, as the game does; the pointer
    /// was left showing over play until a click captured it (round 2 of
    /// the owner's play tests). The PDA frees it too: the PC's PDA is
    /// clicked. Each change is logged.
    fn keep_mouse(&mut self) {
        let menus = self.hud.menu
            || self.game.support.pda
            || self.flow.as_ref().is_some_and(flow::Flow::in_menus);
        let want = !menus && self.focused && !self.released;
        if want != self.mouse_look {
            self.set_mouse_look(want);
            if self.mouse_look != want {
                // The window wouldn't grab it: not again until a click.
                eprintln!("mouse: the window would not capture it");
                self.released = true;
                return;
            }
            eprintln!(
                "mouse: {} ({})",
                if self.mouse_look {
                    "captured, pointer hidden"
                } else {
                    "free, pointer shown"
                },
                if menus {
                    "menus"
                } else if !self.focused {
                    "window not focused"
                } else if self.released {
                    "let go by its key"
                } else {
                    "play"
                }
            );
        }
    }

    /// The UI's output to the window, the pointer hidden while the mouse
    /// is captured: egui shows it again whenever its own pointer icon
    /// changes, as it does on the window's first frames and each time the
    /// pointer comes back in.
    /// Photo mode's picture asked for: the frame about to be drawn is
    /// copied as it is shown ([`photo`]).
    fn photo_request(&mut self) {
        if let Some(p) = &mut self.game.photo
            && p.shot_pending
            && !self.backend.request_capture()
        {
            p.shot_pending = false;
            eprintln!("photo mode: this window's frames can't be copied: no picture");
        }
    }

    /// Photo mode's picture, once its frame is copied: saved as a PNG under
    /// the user's data folder ([`photo::screenshot_dir`]).
    fn photo_save(&mut self) {
        let Some(p) = self.game.photo.as_mut().filter(|p| p.shot_pending) else {
            return;
        };
        let Some((w, h, rgba)) = self.backend.take_capture() else {
            return;
        };
        p.shot_pending = false;
        p.shots += 1;
        let unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let path =
            photo::screenshot_dir(|k| std::env::var(k).ok()).join(photo::shot_name(unix, p.shots));
        match photo::write_png(&path, w, h, &rgba) {
            Ok(()) => {
                eprintln!("photo mode: saved {} ({w}x{h})", path.display());
                p.saved = Some((path, 0.0));
            }
            Err(e) => eprintln!("photo mode: {e:#}"),
        }
    }

    fn platform_output(&mut self, mut output: egui::PlatformOutput) {
        if self.mouse_look {
            output.cursor_icon = egui::CursorIcon::None;
        }
        self.egui.handle_platform_output(&self.window, output);
    }

    /// `--quit-check`: Quit once she stands in play, New Game from the
    /// front end it leads to, and the verdict after the last.
    fn step_quit_check(&mut self) {
        let (Some(check), Some(flow)) = (&mut self.quit_check, &mut self.flow) else {
            return;
        };
        let fail = |why: String| -> ! {
            eprintln!("quit-check: FAIL {why}");
            errlog::exit(1);
        };
        let first = *check.window.get_or_insert(self.window.id());
        if first != self.window.id() {
            fail(format!("after {} quits another window is up", check.quits));
        }
        if check.since.elapsed() > QUIT_CHECK_LIMIT {
            fail(format!("stuck after {} quits", check.quits));
        }
        if flow.at_front_end()
            && self.start.is_none()
            && self.start_save.is_none()
            && !check.loading
        {
            eprintln!(
                "quit-check: front end up {:.1} s after quit {}, window focused {}, minimized {:?}",
                check.since.elapsed().as_secs_f32(),
                check.quits,
                self.window.has_focus(),
                self.window.is_minimized()
            );
            self.start = Some(flow::Start::NewGame);
        } else if !flow.holds() && !flow.cover.covered() && self.game.standing() {
            if check.loading {
                eprintln!(
                    "quit-check: PASS {} quits and a save loaded in one window, play {:.1} s \
                     after the load",
                    check.quits,
                    check.since.elapsed().as_secs_f32()
                );
                errlog::exit(0);
            }
            check.since = Instant::now();
            if check.quits < QUIT_CHECK_QUITS {
                check.quits += 1;
                let said = format!("quit-check: in play; Quit {}", check.quits);
                self.go_again(Again::FrontEnd, &said);
                return;
            }
            check.loading = true;
            let path = std::env::temp_dir().join("m2-alpha-quit-check.sav");
            eprintln!("quit-check: in play; saves and loads it");
            self.save_to(&path);
            self.load_from(&path);
            if self.again.is_none() {
                eprintln!("quit-check: FAIL the save did not start the game again");
                errlog::exit(1);
            }
        }
    }

    /// Advances the simulation by whole ticks (none while the menu is
    /// open) and draws a frame with the HUD.
    fn frame(&mut self, config: &mut Config, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        if self.background {
            return Ok(());
        }
        spans::frame_mark();
        let now = Instant::now();
        let dt = (now - self.last).min(MAX_FRAME).as_secs_f64();
        self.read_pad(dt);
        // The look keys (I J K L) turn the view as the pad's stick does.
        if self.focused && !self.hud.menu {
            self.input.key_look(dt);
        }
        self.lag += (now - self.last).min(MAX_FRAME);
        self.last = now;
        // With no tick due this frame draws the last one's step again, and
        // the motion blur keeps to it.
        self.game.scene.repeated_frame = self.lag < TICK;
        let mut ticks = 0;
        while self.lag >= TICK {
            self.lag -= TICK;
            ticks += 1;
            spans::time("ticks", || self.tick(config, event_loop));
        }
        // The new game's cover is updated once a frame, as the 360's
        // Loading and WaitForStreaming count their updates ([`cover`]).
        if let Some(flow) = self.flow.as_mut().filter(|f| f.cover.covered()) {
            let inputs = cover::Inputs {
                loads: self.game.loads_left(),
                scripts: self
                    .mission
                    .as_ref()
                    .is_some_and(mission::MissionLink::running),
                standing: self.game.standing(),
                placements: self.game.placements,
                pipelines_left: warmup::pending(),
            };
            if let Some(line) = flow.cover.tick(inputs, dt as f32) {
                eprintln!("{line}");
            }
        }
        if let Some(check) = &self.launch_check {
            let playing = self
                .flow
                .as_ref()
                .is_some_and(|f| f.stage == flow::Stage::Game);
            let hero = self.game.scene.hero;
            match check.want {
                Some(want) if playing && hero == want => {
                    eprintln!(
                        "launch-check: PASS {:?}: play started as {hero}",
                        check.start
                    );
                    errlog::exit(0);
                }
                Some(want) if playing => {
                    eprintln!(
                        "launch-check: FAIL {:?}: play started as {hero}, not {want}",
                        check.start
                    );
                    errlog::exit(1);
                }
                _ if now >= check.limit => {
                    eprintln!(
                        "launch-check: FAIL {:?}: play had not started from it after {} s",
                        check.start,
                        LAUNCH_CHECK_LIMIT.as_secs()
                    );
                    errlog::exit(1);
                }
                _ => {}
            }
        }
        self.step_quit_check();
        self.step_restart_check();
        if let Some((check, limit)) = &self.cover_check
            && (check.done() || now >= *limit)
        {
            let (ok, line) = check.verdict();
            eprintln!("newgame-cover-check: {line}");
            errlog::exit(if ok { 0 } else { 1 });
        }
        self.keep_mouse();
        // What the video screens have to say, while a menu is up.
        self.hud.note = (self.hud.menu || self.flow.as_ref().is_some_and(flow::Flow::in_menus))
            .then(|| self.display.note(now))
            .flatten()
            .map(str::to_owned);
        let vsync = config.window.vsync;
        let input = self.egui.take_egui_input(&self.window);
        let frame_dt = dt as f32;
        if let Some(flow) = self.flow.as_mut().filter(|f| f.covers()) {
            flow.cover.frame(frame_dt);
            if let (Some((check, _)), true) = (&mut self.cover_check, self.cover_check_started) {
                // The flow's own screen (black, the movie) is opaque.
                let line = check.frame(
                    &flow.cover,
                    true,
                    false,
                    flow.cover.placed,
                    self.game.standing(),
                );
                eprintln!("{line}");
            }
            let output = self.hud.build_screen(input, |ui| flow.paint(ui));
            self.platform_output(output);
            let (w, h) = self.backend.size();
            return render(
                &mut self.backend,
                &mut self.game,
                config.camera.fov,
                w as f32 / h as f32,
                Some(&mut self.hud),
            );
        }
        // Photo mode with the game's HUD hidden: its help alone over the
        // world (none in a picture being taken).
        if let Some(lines) = self
            .game
            .photo
            .as_ref()
            .filter(|p| p.hide_hud)
            .map(photo::PhotoMode::overlay_lines)
        {
            let output = self
                .hud
                .build_screen(input, |ui| photo::paint_overlay(ui, &lines));
            self.platform_output(output);
            self.photo_request();
            let (w, h) = self.backend.size();
            render(
                &mut self.backend,
                &mut self.game,
                config.camera.fov,
                view_aspect(&config.window, w, h),
                Some(&mut self.hud),
            )?;
            self.photo_save();
            return Ok(());
        }
        self.photo_request();
        let (w, h) = self.backend.size();
        let mut info = hud_info(
            &self.game,
            self.mission.as_ref(),
            config.camera.fov,
            w as f32 / h as f32,
        );
        if let Some(v) = self.hijacks.as_ref().and_then(hijack::Hijacks::view) {
            // The game's own prompt (`Hijack %s`); the buttons it asks
            // for are the HUD's to draw.
            info.prompt = (!v.running).then(|| format!("Hijack {}", v.vehicle));
            // The engine's own prompt for it (kind 11, named with the
            // vehicle's `LocalizedName`); while it runs, the hijack
            // scripts drive the HUD.
            info.action = (!v.running).then(|| {
                let a = action_prompt::Action::Hijack;
                let key = self.game.scene.world.as_ref().and_then(|w| {
                    let db = &w.index.template_db;
                    db.ids(&v.vehicle)
                        .iter()
                        .find_map(|id| db.localized.get(id).copied())
                });
                (a.kind(), a.text(key))
            });
            // With the keyboard, which keys the arrow means (playtest 12:
            // no tap of 9 rounds reached the scripts).
            // Only with the Key Names setting (ours): the game shows its
            // icon alone.
            if v.running && !self.input.pad() && config.options.key_prompts {
                info.hijack_keys = v
                    .prompts
                    .first()
                    .and_then(|p| hijack::key_hint(p, &config.keys));
            }
            info.can_enter = None;
        }
        // The same keys for a hijack the mission's scripts play.
        if !self.input.pad()
            && config.options.key_prompts
            && let Some(prompts) = self.mission.as_ref().and_then(|m| m.hijack_prompts())
        {
            info.hijack_keys = prompts
                .first()
                .and_then(|p| hijack::key_hint(p, &config.keys));
        }
        // The hijack scripts' calls to the HUD, taken whether it runs or
        // not.
        let mut gui_calls = self
            .hijacks
            .as_ref()
            .map(hijack::Hijacks::take_gui_calls)
            .unwrap_or_default();
        if let Some(m) = &self.mission {
            gui_calls.extend(m.take_gui_calls());
        }
        let buttons = std::mem::take(&mut self.buttons);
        let selected = buttons.iter().any(|b| b == "selection");
        let told = selected && !self.hud.menu;
        mission::selection(self.mission.as_mut(), &self.game, told);
        if self.hud.game.is_some() {
            let mut state = gamehud::HudState::of(&mut self.game);
            state.buttons = buttons;
            state.dialog_keys = std::mem::take(&mut self.dialog_keys);
            state.pad_keys = std::mem::take(&mut self.pad.pda_keys);
            state.medevac = self
                .mission
                .as_ref()
                .and_then(mission::MissionLink::medevac_state);
            state.gui_calls = gui_calls;
            state.pad = self.input.pad();
            state.stick = self.input.stick();
            state.right_stick = self.pad.right_stick();
            info.game = Some(state);
        }
        self.pad.pda_keys.clear();
        if self.pad.touch.used {
            info.touch = Some(self.pad.touch.picture());
        }
        // The new game's cover: black and the loading screen, from the
        // first frame after New Game ([`cover`]).
        let (covered, placed) = self
            .flow
            .as_ref()
            .map_or((false, false), |f| (f.cover.covered(), f.cover.placed));
        if covered {
            info.loading = true;
        }
        self.hud.blackout = covered;
        let (action, output) = spans::time("hud", || self.hud.build(input, &info, config));
        self.platform_output(output);
        if let Some(news) = self
            .hud
            .game
            .as_mut()
            .map(gamehud::GameHud::take_pause_news)
        {
            self.pause_news(news, config, event_loop);
        }
        hear_pda(&mut self.game, self.hud.game.as_ref());
        // The mission's callbacks the game's HUD called (the contract
        // fanfare closing), back to the mission's scripts.
        if let (Some(g), Some(m)) = (&mut self.hud.game, &mut self.mission) {
            m.hud_calls_taken(g.last_call());
            for seq in g.take_callbacks() {
                m.hud_callback(seq);
            }
            for (seq, args) in g.take_callback_args() {
                m.hud_callback_with(seq, &args);
            }
            // And the options picked in its dialog boxes.
            for (seq, picked) in g.take_choices() {
                m.hud_choice(seq, picked);
            }
            // And what its scripts posted for the contracts (the PDA's
            // beacon, which OilCon020's tutorial waits for).
            for (name, data) in g.take_posts() {
                m.hud_post(&name, &numbers(&data));
            }
        }
        // With no game HUD to show the transit map, it is left rather than
        // hold her input for good.
        if !self.hud.game.as_ref().is_some_and(gamehud::GameHud::ready)
            && let Some(m) = &mut self.mission
        {
            m.leave_transit();
        }
        // With no game HUD to show the contract's fanfare (`--old-hud`,
        // its scripts not up or broken, or the fanfare's call failed in
        // them), Enter closes it as the fanfare's own Enter does, and the
        // flow goes on; a failed contract's is answered Continue.
        let no_fanfare = self
            .hud
            .game
            .as_ref()
            .is_none_or(|g| !g.ready() || g.dropped_fanfare());
        if let Some(m) = &mut self.mission
            && selected
            && no_fanfare
            && !self.hud.menu
        {
            m.close_fanfare_without_hud();
        }
        if config.window.vsync != vsync {
            self.backend.set_vsync(config.window.vsync);
        }
        match action {
            Some(ui::MenuAction::Resume) => self.close_menu(),
            Some(ui::MenuAction::SaveSettings) => {
                let path = config::Config::default_path();
                match std::fs::write(&path, config.to_toml()) {
                    Ok(()) => eprintln!("settings saved to {}", path.display()),
                    Err(e) => eprintln!("could not save {}: {e}", path.display()),
                }
            }
            Some(ui::MenuAction::SaveGame) => self.save_game(),
            Some(ui::MenuAction::LoadGame) => {
                self.load_game();
                self.close_menu();
            }
            Some(ui::MenuAction::Hero(hero)) => {
                eprintln!("hero: playing as {hero}");
                self.set_hero(hero);
            }
            Some(ui::MenuAction::Display(mode)) => {
                let how = self.display.set(&self.window, mode, &mut config.window);
                eprintln!("pause: display: {how}");
                config.save("pause");
            }
            Some(ui::MenuAction::Quit) => quit(event_loop, "menu: Quit"),
            Some(ui::MenuAction::Cheats) => {
                self.close_menu();
                self.show_cheats();
            }
            Some(ui::MenuAction::Cheat(a)) => self.cheat_action(a),
            None => {}
        }
        let (w, h) = self.backend.size();
        // Under the cover the world is drawn only once she is placed (so
        // its pipelines are built under the cover), never shown.
        let world = !covered || placed;
        render_frame(
            &mut self.backend,
            &mut self.game,
            config.camera.fov,
            view_aspect(&config.window, w, h),
            Some(&mut self.hud),
            world,
        )?;
        self.photo_save();
        if let (Some((check, _)), true) = (&mut self.cover_check, self.cover_check_started)
            && let Some(flow) = &self.flow
        {
            let line = check.frame(
                &flow.cover,
                world,
                world && !covered,
                flow.cover.placed,
                self.game.standing(),
            );
            eprintln!("{line}");
        }
        self.fps.1 += 1;
        let elapsed = now - self.fps.0;
        if elapsed >= Duration::from_secs(1) {
            let fps = f64::from(self.fps.1) / elapsed.as_secs_f64();
            let p = self.game.focus();
            self.window.set_title(&format!(
                "{} - {fps:.0} fps - ({:.0}, {:.0}, {:.0})",
                self.title, p.x, p.y, p.z
            ));
            self.fps = (now, 0);
        }
        // A hitch's frame logs what it spent its time on, which the
        // pace line's sums over its span can't tell apart.
        let took = now.elapsed().as_secs_f32() * 1000.0;
        let parts = spans::take_frame();
        if let Some(usual) = self.hitches.note(took) {
            let s = &self.game.scene;
            // The GPU runs behind: the newest frame it has given times for.
            let gpu = match self.backend.last_gpu_times() {
                Some((stages, ago)) => format!(
                    "{:.1} ms {ago} frames before ({})",
                    stages.iter().sum::<f64>(),
                    stage_line(&stages)
                ),
                None => "not timed".to_owned(),
            };
            eprintln!(
                "hitch: {took:.0} ms frame, usually {usual:.0}, {ticks} ticks; ms: {}, untimed {:.0}; gpu {gpu}; {}; {}, {} people, {} chunks",
                spans::describe(&parts, 1.0, 14),
                untimed(took, &parts),
                self.backend.last_draw_work().line(),
                vehicle_line(&s.vehicles, self.game.roads.tally()),
                s.people.npcs.len(),
                s.chunks.len(),
            );
        }
        if let Some((line, span)) = self.pace.frame(now, (w, h)) {
            let s = &self.game.scene;
            let p = self.game.focus();
            let objects = self
                .mission
                .as_ref()
                .and_then(mission::MissionLink::object_counts)
                .map(|(n, l)| format!(", {n} script objects ({l} labelled)"))
                .unwrap_or_default();
            let lua = match self.mission.as_ref().and_then(mission::MissionLink::lua_kb) {
                Some(kb) => format!("; lua {kb} KB"),
                None => String::new(),
            };
            let gpu = self
                .backend
                .take_gpu_times()
                .map_or("; gpu not timed".to_owned(), |g| {
                    format!("; gpu {}", gpu_line(&g))
                });
            let work = self.backend.take_draw_work().line();
            eprintln!(
                "{line}; at ({:.0}, {:.0}), {}, {} people, {} riders{objects}, {} draws a frame; {work}; ms a second: {}{lua}{gpu}",
                p.x,
                p.z,
                vehicle_line(&s.vehicles, self.game.roads.tally()),
                s.people.npcs.len(),
                s.riders.len(),
                spans::take_draws(),
                spans::describe(&spans::take(), span, 16)
            );
        }
        Ok(())
    }

    /// Reads the Xbox pad into the input (`dt` seconds since the last
    /// read), and hands its menu keys on: to the front end while it holds
    /// the screen, else as keys to the menus and the HUD's movies (the
    /// PDA, a fanfare), A being Enter.
    fn read_pad(&mut self, dt: f64) {
        if !self.focused {
            return;
        }
        // The layout of what she drives: a car's, a tank's or a
        // helicopter's (`tControlMap`, [`pad::Mode`]).
        let mode = match self.game.driving() {
            None => pad::Mode::OnFoot,
            Some(_) => self
                .game
                .scene
                .player
                .as_ref()
                .and_then(|p| p.driving)
                .and_then(|i| self.game.scene.vehicles.get(i))
                .map_or(pad::Mode::Car, |v| {
                    pad::Mode::of_vehicle(v.spec.is_helicopter(), v.spec.tracked)
                }),
        };
        for seconds in std::mem::take(&mut self.game.rumble) {
            self.pad.rumble(seconds);
        }
        // A dialog box the scripts put up has the pad: its stick and
        // buttons step and take the box, not move her (playtest: at
        // Fiona's contract menu the stick walked her about). So does the
        // shop's store screen, which takes the controls while it is up
        // (`MrxGuiSupportShop._RunShop`'s `GetControlFocus`): she stands.
        // An open satellite view keeps the pad from either: its layer lies
        // over the GUI's (0x17 and 0x18 to 0x15, from the 360 code).
        let dialog = !self.hud.menu
            && self.game.support.looking().is_none()
            && self
                .mission
                .as_ref()
                .is_some_and(|m| m.dialog_open() || m.shop_open());
        if dialog != self.game.dialog_up {
            self.game.dialog_up = dialog;
            self.input.clear();
            eprintln!(
                "dialog box {}: the pad steps it",
                if dialog { "up" } else { "gone" }
            );
        }
        self.pad.stick_menu = dialog;
        self.pad.transit_map = dialog
            && self
                .mission
                .as_ref()
                .is_some_and(mission::MissionLink::transit_up);
        // Each thing [`Self::tick`] holds the world for.
        self.pad.paused = self.hud.menu
            || self.game.photo.is_some()
            || self.flow.as_ref().is_some_and(flow::Flow::holds);
        // The PDA open, or the shop's store screen up (and no menu over
        // either): their movies hear the pad as the 360's GUI layer hands
        // its movies the pad, as keys ([`pad::PDA_BUTTON_KEYS`]: the
        // d-pad steps the store's list, A buys, B is its cancel, 16),
        // handed on with the HUD's state.
        let store = self
            .hud
            .game
            .as_ref()
            .is_some_and(gamehud::GameHud::store_up);
        self.pad.pda = (self.game.support.pda || store) && !self.hud.menu;
        // Aiming in, the camera turns by its aimed presets.
        self.pad.aiming = self.game.scene.player.as_ref().is_some_and(|p| p.aiming);
        // A helicopter's pilot camera, while she flies one.
        let heli = self
            .game
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| self.game.scene.vehicles.get(i)?.spec.tuning.heli_camera);
        if heli != self.pad.heli_tuning {
            self.pad.heli_camera = Default::default();
        }
        self.pad.heli_tuning = heli;
        // An emplaced gun's turret camera while she mans one (its limits
        // about its facing), else the turret camera of the seat she rides
        // in, if it has one (a gunner's, the M113 AA driver's; its limits
        // about the vehicle's heading, inferred).
        let manned = self.game.combat.manned.as_ref().and_then(|m| {
            let w = self.game.scene.world.as_ref()?;
            Some((
                *w.index.template_db.turret_cameras.get(&m.template)?,
                m.facing,
            ))
        });
        let driven = self
            .game
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| {
                let v = self.game.scene.vehicles.get(i)?;
                let seat = self.game.ride.filter(|r| r.0 == i).map(|r| r.1);
                let c = crate::ride::seat_camera(crate::ride::Ride::of(v), seat)?;
                let at = self
                    .game
                    .scene
                    .world
                    .as_ref()?
                    .physics
                    .vehicle_transform(v.id?)?;
                Some((
                    m2_engine::pad_camera::TurretLookTuning::from(&c),
                    crate::ride::seat_camera_base(&v.spec, &c, at),
                ))
            });
        self.pad.turret_base = manned
            .map(|(_, facing)| (facing, 0.0))
            .or(driven.map(|(_, base)| base));
        let driven = driven.map(|(t, _)| t);
        let turret = manned.map(|(t, _)| t).or(driven);
        if turret != self.pad.turret_tuning {
            self.pad.turret_camera = Default::default();
        }
        self.pad.turret_tuning = turret;
        // Her seat's tank camera's look tuning, if it has one.
        let tank = self
            .game
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| drive_controls::tank_look(&self.game.scene.vehicles.get(i)?.spec));
        self.pad.drives_tank(
            tank,
            self.game.camera_drive,
            self.game.scene.player.as_mut(),
        );
        // Her pitch, and the held item's camera row (its template's
        // `HumanCameraModifier`; none known: row 0).
        if let Some(p) = self.game.scene.player.as_ref() {
            // Without a helicopter's nose lift: its stick pitch is the
            // camera's own ([`m2_engine::pad_camera::HeliFollow`]).
            self.pad.pitch = p.pitch - p.heli_lift;
            self.pad.yaw = p.yaw;
            self.pad.assist_target = !p.look_targets.is_empty();
        }
        let held = match self.game.combat.weapon {
            combat::Weapon::Rifle => self.game.combat.rifle.name.clone(),
            combat::Weapon::Rpg => "RPG".to_owned(),
            combat::Weapon::GrenadeLauncher => "Grenade Launcher".to_owned(),
        };
        self.pad.camera_row = self
            .game
            .scene
            .world
            .as_ref()
            .and_then(|w| w.index.template_db.camera_row(&held))
            .unwrap_or(0);
        let mut held = Input::default();
        let target = if dialog { &mut held } else { &mut self.input };
        let keys = self.pad.poll(target, mode, dt);
        // The joystick table's wait for a button, and what it shows.
        let captured = self.pad.take_captured();
        if captured.is_some() {
            self.capturing = false;
        }
        let (connected, held) = (self.pad.connected(), self.pad.held_text());
        match self.flow.as_mut().filter(|f| f.in_menus()) {
            Some(flow) => flow.pad(connected, held, captured),
            None => {
                self.hud.pause_pad.connected = connected;
                self.hud.pause_pad.held = held;
                self.hud.pause_pad.captured.extend(captured);
            }
        }
        for key in keys {
            use pad::MenuKey;
            if let Some(flow) = self.flow.as_mut().filter(|f| f.holds()) {
                flow.key(match key {
                    MenuKey::Enter => KeyCode::Enter,
                    MenuKey::Escape => KeyCode::Escape,
                    MenuKey::Up => KeyCode::ArrowUp,
                    MenuKey::Down => KeyCode::ArrowDown,
                    MenuKey::Left => KeyCode::ArrowLeft,
                    MenuKey::Right => KeyCode::ArrowRight,
                });
                continue;
            }
            // A dialog box the scripts put up takes the pad's d-pad, A
            // and B ([`dialog_pad_button`]).
            if !self.hud.menu
                && self.game.support.looking().is_none()
                && self
                    .mission
                    .as_ref()
                    .is_some_and(mission::MissionLink::dialog_open)
            {
                self.dialog_keys.extend(dialog_pad_button(key));
                continue;
            }
            // Our pause menu's buttons are egui's: up and down step its
            // focus as Tab does (egui's arrows need one focused first).
            // The game's own takes the arrows (its movie's keys: up and
            // down through its list, left and right a setting, Enter);
            // B leaves it as Escape does, as Start would.
            let own = self.hud.menu
                && self
                    .hud
                    .game
                    .as_ref()
                    .is_some_and(gamehud::GameHud::pause_available);
            let menu = self.hud.menu && !own;
            let (egui_key, modifiers) = match key {
                MenuKey::Enter => (egui::Key::Enter, egui::Modifiers::NONE),
                MenuKey::Escape => {
                    // B leaves the pause menu as Escape does (in play, B
                    // is the bash).
                    if self.hud.menu {
                        self.close_menu();
                    }
                    continue;
                }
                MenuKey::Up if menu => (egui::Key::Tab, egui::Modifiers::SHIFT),
                MenuKey::Down if menu => (egui::Key::Tab, egui::Modifiers::NONE),
                MenuKey::Up => (egui::Key::ArrowUp, egui::Modifiers::NONE),
                MenuKey::Down => (egui::Key::ArrowDown, egui::Modifiers::NONE),
                MenuKey::Left => (egui::Key::ArrowLeft, egui::Modifiers::NONE),
                MenuKey::Right => (egui::Key::ArrowRight, egui::Modifiers::NONE),
            };
            if key == MenuKey::Enter && !self.hud.menu {
                self.buttons.push("selection".into());
            }
            let events = &mut self.egui.egui_input_mut().events;
            for pressed in [true, false] {
                events.push(egui::Event::Key {
                    key: egui_key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                });
            }
        }
    }

    fn open_menu(&mut self) {
        // As the 360's pause screen opens it hands the engine the time
        // played, last contract and percent its saves are stamped with
        // (`_GuiInternal.SetFlashPauseMenu`, 0x82322D50).
        if let Some(m) = &mut self.mission {
            m.stamp_pause();
        }
        self.hud.menu = true;
        self.keep_mouse();
        self.input.clear();
    }

    fn close_menu(&mut self) {
        self.hud.cheats = None;
        self.hud.menu = false;
        self.capturing = false;
        self.input.clear();
        self.released = false;
        self.keep_mouse();
    }

    /// The player's options as the game's pause menu shows them, with the
    /// window as it is and the saves there are.
    fn pause_settings(&self, config: &Config) -> pause::Settings {
        pause::Settings {
            profile: self.game.scene.hero.full_name().into(),
            video: self.display.video(&*self.window),
            modes: display::modes(self.window.current_monitor().as_ref()),
            saves: pause_saves(self.game.scene.hero),
            ..config.menu_settings()
        }
    }

    /// The window as a video screen kept it (`menu`'s: the pause menu's
    /// or the front end's), into the settings: a size, or fullscreen at
    /// a mode.
    fn keep_video(&mut self, menu: &str, v: pause::Video, config: &mut Config) {
        if v == self.display.video(&*self.window) {
            return;
        }
        let how = self
            .display
            .apply(&*self.window, menu, v, &mut config.window);
        eprintln!(
            "{menu}: video kept: {}, {}: {how}",
            v.resolution_text(),
            v.refresh_text()
        );
    }

    /// Applies the player's options that live outside the settings file's
    /// readers: the volumes, the pad, the scripts' subtitles and tips.
    fn apply_options(&mut self, config: &Config) {
        let o = &config.options;
        self.set_volumes([o.sfx_volume, o.music_volume, o.dialog_volume]);
        self.pad.look = Some(pause::pad_scale(o.pad_sensitivity));
        // The on-foot camera's sensitivity: the menu's 0 to 100 over 100
        // (inferred; 50 is the 360's start value, 0.5).
        self.pad.sensitivity = Some((o.pad_sensitivity / 100.0).clamp(0.0, 1.0) as f32);
        self.pad.invert = o.invert_pad;
        self.pad.rumble_on = o.rumble;
        self.pad.table = Some(padtable::PadTable::from_names(&o.pad_buttons));
        // The advanced video screen's fourth option is shadows.
        self.game.picture = game::Picture {
            brightness: o.brightness,
            shadows: o.advanced_video[3] != 0.0,
        };
        self.game.set_view_distance(o.view_distance);
        if let Some(m) = &mut self.mission {
            m.set_options(o);
        }
        if let Some(f) = &mut self.flow {
            f.set_subtitles(o.subtitles);
        }
        // What the HUD's scripts are told, with the pause menu down too.
        self.hud.keep_options(config);
        eprintln!("subtitles: {}", if o.subtitles { "on" } else { "off" });
    }

    /// The SFX, music and dialog volumes, 0 to 100 (see
    /// [`pause::Settings`] for what each covers).
    fn set_volumes(&mut self, [sfx, music, dialog]: [f64; 3]) {
        use m2_engine::Category;
        let level = |v: f64| (v / 100.0) as f32;
        self.audio.out.with(|m| {
            for c in [Category::World, Category::Chatter, Category::Ui] {
                m.set_volume(c, level(sfx));
            }
            m.set_volume(Category::Music, level(music));
            m.set_volume(Category::Vo, level(dialog));
            // The movies play at the dialog volume (see `movie`).
            m.set_volume(Category::Movie, level(dialog));
        });
    }

    /// Does what the game's pause menu asked: leaving it, saving, its
    /// settings kept (written to the settings file, as the game saves its
    /// profile), its sounds.
    fn pause_news(&mut self, news: pause::News, config: &mut Config, event_loop: &ActiveEventLoop) {
        for cue in &news.stops {
            self.audio.stop_ui_sound(cue);
        }
        for cue in &news.sounds {
            self.audio.ui_sound(cue);
        }
        if let Some(v) = news.volumes {
            self.set_volumes(v);
        }
        if news.medevac
            && let Some(m) = &mut self.mission
        {
            m.medevac();
        }
        if let Some(cue) = news.music {
            let audio = &mut self.audio;
            match &mut self.mission {
                Some(m) => m.pause_music(cue, |cue, at| audio.music_cue_at(cue, at)),
                None => audio.music_cue(cue.as_deref()),
            }
        }
        for unused in &news.unused {
            eprintln!("pause: {unused} kept in the menu; the beta has nothing for it");
        }
        if let Some(c) = news.capture {
            self.capturing = c;
        }
        if let Some(c) = news.pad_capture {
            self.pad.capture = c;
        }
        if let Some(table) = news.pad_table {
            self.keep_pad_table(config, table, "pause");
        }
        if let Some(table) = news.keys {
            table.apply(&mut config.keys);
            let path = config::Config::default_path();
            match std::fs::write(&path, config.to_toml()) {
                Ok(()) => eprintln!("pause: keys kept, saved to {}", path.display()),
                Err(e) => eprintln!("pause: could not save {}: {e}", path.display()),
            }
        }
        if let Some(s) = news.settings {
            self.keep_settings(&s, news.video, "pause", config);
        }
        if let Some(n) = news.save {
            eprintln!("pause: the game saved in slot {n}");
            save_slot(
                n,
                &mut self.hud.pause_settings,
                self.game.scene.hero,
                pause_save_path,
                local_time::system,
                |path| save_with_icon(&mut self.game, self.mission.as_ref(), path),
            );
        }
        if let Some(n) = news.load {
            eprintln!("pause: loading slot {n}");
            self.load_from(&pause_save_path(n));
            self.close_menu();
        }
        if news.quit {
            // The game goes back to its main menu: with the front end
            // (the whole game as it launches), the alpha starts again at
            // it; without, it closes.
            if self.flow.is_some() {
                self.go_again(Again::FrontEnd, "pause: Quit: back to the front end");
            } else {
                quit(
                    event_loop,
                    "pause: Quit: the beta closes (it has no front end up)",
                );
            }
        } else if news.resume && self.hud.menu {
            self.close_menu();
        }
    }

    /// The settings a menu (`menu`: the pause menu's or the front end's)
    /// kept: into the settings file, which is written (as the game saves
    /// its profile), and applied; `video` is its video screen's
    /// Resolution and Refresh Rate, if they were kept.
    fn keep_settings(
        &mut self,
        s: &pause::Settings,
        video: Option<pause::Video>,
        menu: &str,
        config: &mut Config,
    ) {
        let vsync = config.window.vsync;
        config.keep_menu_settings(s);
        // At once, from the front end too: only the pause menu's was.
        if config.window.vsync != vsync {
            self.backend.set_vsync(config.window.vsync);
            eprintln!(
                "{menu}: vertical sync {}",
                if config.window.vsync { "on" } else { "off" }
            );
        }
        // The video screen's Resolution and Refresh Rate, as kept (only on
        // keeping: dropped changes leave the window be).
        if let Some(v) = video {
            self.keep_video(menu, v, config);
        }
        self.apply_options(config);
        config.save(menu);
    }

    /// Does what the front end's menus asked: their settings kept, their
    /// sounds, a save deleted, leaving, and Continue or Load Game: play
    /// starts from that save ([`Running::start_from`]).
    fn shell_news(&mut self, news: pause::News, config: &mut Config, event_loop: &ActiveEventLoop) {
        for cue in &news.stops {
            self.audio.stop_ui_sound(cue);
        }
        for cue in &news.sounds {
            self.audio.ui_sound(cue);
        }
        if let Some(v) = news.volumes {
            self.set_volumes(v);
        }
        for unused in &news.unused {
            eprintln!("front end: {unused} kept in the menu; the beta has nothing for it");
        }
        if let Some(c) = news.capture {
            self.capturing = c;
        }
        if let Some(c) = news.pad_capture {
            self.pad.capture = c;
        }
        if let Some(table) = news.pad_table {
            self.keep_pad_table(config, table, "front end");
        }
        if let Some(table) = news.keys {
            table.apply(&mut config.keys);
            let path = config::Config::default_path();
            match std::fs::write(&path, config.to_toml()) {
                Ok(()) => eprintln!("front end: keys kept, saved to {}", path.display()),
                Err(e) => eprintln!("front end: could not save {}: {e}", path.display()),
            }
        }
        if let Some(s) = news.settings {
            self.keep_settings(&s, news.video, "front end", config);
        } else if let Some(v) = news.video {
            self.keep_video("front end", v, config);
            config.save("front end");
        }
        if let Some(n) = news.delete {
            let path = pause_save_path(n);
            match std::fs::remove_file(&path) {
                Ok(()) => eprintln!("front end: save {n} deleted ({})", path.display()),
                Err(e) => eprintln!("front end: could not delete {}: {e}", path.display()),
            }
        }
        if news.continue_game {
            match newest_save() {
                Some(n) => {
                    eprintln!("front end: Continue: slot {n}");
                    self.start_from(&pause_save_path(n), config);
                }
                None => eprintln!("front end: Continue: no saves"),
            }
        } else if let Some(n) = news.load {
            eprintln!("front end: Load Game: slot {n}");
            self.start_from(&pause_save_path(n), config);
        }
        if news.quit {
            quit(event_loop, "front end: Exit");
        }
    }

    /// Starts play from the save at `path`, play not having started (the
    /// front end's Continue and Load Game): as its hero, with the world
    /// and the scripts' data from it as the scripts start
    /// ([`mission::MissionLink::set_save`]).
    fn start_from(&mut self, path: &std::path::Path, config: &mut Config) {
        let s = match save::SaveGame::read(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("front end: could not load: {e:#}");
                return;
            }
        };
        let hero = s.hero.unwrap_or(config.hero);
        if let Some(check) = &mut self.launch_check {
            eprintln!("launch-check: the save is read ({})", path.display());
            check.want = Some(hero);
        }
        config.hero = hero;
        if hero != self.game.scene.hero {
            eprintln!("hero: playing as {hero}");
            self.set_hero(hero);
        }
        let taken = self.mission.as_mut().is_some_and(|m| m.set_save(s));
        if let (Some(check), true) = (&mut self.restart_check, taken) {
            check.save_loaded();
        }
        eprintln!(
            "front end: play starts from {}{}",
            path.display(),
            if taken {
                ""
            } else {
                " (world only: the scripts already run)"
            }
        );
        if !taken {
            self.load_from(path);
        }
    }

    /// The joystick table accepted in the `menu`: the pad does as it
    /// says from now on, and the settings file keeps it.
    fn keep_pad_table(&mut self, config: &mut Config, table: padtable::PadTable, menu: &str) {
        self.pad.table = Some(table);
        config.options.pad_buttons = table.names();
        let path = config::Config::default_path();
        match std::fs::write(&path, config.to_toml()) {
            Ok(()) => eprintln!("{menu}: joystick table kept, saved to {}", path.display()),
            Err(e) => eprintln!("{menu}: could not save {}: {e}", path.display()),
        }
    }

    /// The key or button a menu's keyboard table waited for: the front
    /// end's while it is up, else the pause menu's.
    fn captured(&mut self, control: input::Control) {
        match &mut self.flow {
            Some(flow) if flow.in_menus() => flow.captured(control),
            _ => self.hud.pause_captured.push(control),
        }
    }

    /// Plays as `hero` from now on: the body, clips, health and voice, and
    /// the scripts' player (the mission's and the hijacks'; the HUD's hears
    /// with its next state). What the scripts already chose by the old
    /// hero stays theirs.
    fn set_hero(&mut self, hero: Hero) {
        self.game.set_hero(&mut *self.backend, hero);
        self.audio.hero = hero;
        let max = self.game.combat.max_hp;
        if let Some(m) = &mut self.mission {
            m.set_hero(hero, max);
        }
        if let Some(h) = &mut self.hijacks {
            h.set_hero(hero, max);
        }
    }

    fn save_game(&mut self) {
        self.save_to(&save::SaveGame::default_path());
    }

    /// Writes the game to `path`, with her cash, fuel and support stock as
    /// the scripts hold them.
    fn save_to(&mut self, path: &std::path::Path) {
        save_with_icon(&mut self.game, self.mission.as_ref(), path);
    }

    /// Loads the newest save: the player's own, or the scripts' autosave.
    fn load_game(&mut self) {
        self.load_from(&save::SaveGame::newest_path());
    }

    /// Loads the save at `path`.
    fn load_from(&mut self, path: &std::path::Path) {
        let path = path.to_path_buf();
        match save::SaveGame::read(&path) {
            // The scripts' part loads only into scripts starting afresh,
            // as the game loads a save into a world started again.
            Ok(s) if s.scripts.is_some() && self.mission.is_some() => {
                let said = format!(
                    "load: {} has the scripts' data: the game starts again from it",
                    path.display()
                );
                self.go_again(Again::Save(path), &said);
            }
            Ok(mut s) => {
                let pmc = s.pmc.take();
                self.game.reset_for_load();
                if let (Some(pmc), Some(m)) = (pmc, &mut self.mission) {
                    m.restore(&pmc);
                }
                eprintln!("game loaded from {}", path.display());
            }
            Err(e) => eprintln!("could not load: {e:#}"),
        }
    }

    /// The console cheat codes typed on the PDA since the last tick, by
    /// the keys or the pad ([`m2_game::console_cheats`]).
    fn console_codes(&mut self) {
        let mut typed = std::mem::take(&mut self.console_keys);
        typed.append(&mut self.pad.pda_codes);
        let closed = !self.game.support.pda;
        if !closed {
            self.console_cheats.pda(true);
        }
        let found: Vec<_> = typed
            .into_iter()
            .filter_map(|b| self.console_cheats.press(b))
            .collect();
        let enabled = closed && self.console_cheats.pda(false);
        if let Some(m) = &mut self.mission {
            if enabled {
                m.console_cheats_enabled();
            }
            for cheat in found {
                cheats::console(m, &mut self.cheats, cheat);
            }
        }
    }

    /// Puts the cheat menu up ([`cheats`]), in the pause menu's place, its
    /// lists read from the game's data and the scripts' catalogue.
    fn show_cheats(&mut self) {
        let mut screen = cheats::CheatScreen::read(&self.game, self.mission.as_ref());
        screen.toggles = self.cheats;
        eprintln!("cheats: {}", screen.counts());
        self.hud.cheats = Some(screen);
        self.open_menu();
    }

    fn cheat_action(&mut self, action: cheats::CheatAction) {
        use cheats::CheatAction as A;
        match action {
            A::Close => self.close_menu(),
            A::Tab(tab) => {
                if let Some(c) = &mut self.hud.cheats {
                    c.tab = tab;
                    c.filter.clear();
                    c.said = None;
                }
            }
            A::Filter(f) => {
                if let Some(c) = &mut self.hud.cheats {
                    c.filter = f;
                }
            }
            action => {
                let done = cheats::apply(
                    &mut self.game,
                    self.mission.as_mut(),
                    &mut self.cheats,
                    action,
                );
                eprintln!("cheat: {}", done.said);
                if done.close {
                    self.close_menu();
                } else if let Some(c) = &mut self.hud.cheats {
                    c.toggles = self.cheats;
                    c.said = Some(done.said);
                }
            }
        }
    }

    /// Puts the shop up on the game's own store screen, as a contact's
    /// Shop does ([`open_store`]); the store has the controls while it is
    /// up. Only once the scripts run.
    fn show_shop(&mut self, shop: &config::ShopCheat) {
        if let Some(m) = &mut self.mission {
            open_store(m, shop);
        }
    }

    /// Writes the saves the scripts asked for: their autosaves after a
    /// contract (`Sys.RequestAutosave`) and checkpoints, each to its
    /// slot's file ([`save::SaveGame::slot_path`]). With `autosave` off
    /// (the pause menu's option) the autosaves are left out.
    fn answer_saves(&mut self, autosave: bool) {
        let Some(slots) = self.mission.as_mut().map(|m| m.take_saves()) else {
            return;
        };
        for slot in slots {
            if !autosave && slot == m2_game::api::AUTOSAVE {
                eprintln!("save: the scripts' autosave left out (Auto Save is off)");
                continue;
            }
            self.save_to(&save::SaveGame::slot_path(&slot));
        }
    }

    fn tick(&mut self, config: &mut Config, event_loop: &ActiveEventLoop) {
        // The front end's option screens and save list: the player's
        // settings and saves (asked once), and the window as it is.
        let settings = self
            .flow
            .as_ref()
            .is_some_and(flow::Flow::wants_settings)
            .then(|| self.pause_settings(config));
        if let Some(flow) = &mut self.flow {
            if let Some(s) = settings {
                flow.settings(s);
            }
            flow.window(self.display.video(&*self.window));
            if let Ok(mut mixer) = self.audio.out.mixer.lock() {
                flow.tick(self.mission.as_mut(), &mut mixer);
            }
            // `--newgame-cover-check`: New Game as soon as the front end
            // is up (past the boot movies).
            if self.cover_check.is_some() && !self.cover_check_started && flow.at_front_end() {
                self.cover_check_started = true;
                if let Ok(mut mixer) = self.audio.out.mixer.lock() {
                    flow.start_new_game(&mut mixer);
                }
            }
            // The launcher's Play: New Game or Load Game as soon as the
            // front end is up.
            if flow.at_front_end()
                && let Some(start) = self.start.take()
                && let Ok(mut mixer) = self.audio.out.mixer.lock()
            {
                flow.start(start, &mut mixer);
            }
            // A save loaded in play goes on from here as from the front
            // end's Load Game.
            let start_save = if flow.at_front_end() {
                self.start_save.take()
            } else {
                None
            };
            if start_save.is_some()
                && let Ok(mut mixer) = self.audio.out.mixer.lock()
            {
                flow.leave_for_save(&mut mixer);
            }
            if let Some(how) = flow.take_intro_started()
                && let Some((check, _)) = &mut self.cover_check
            {
                check.intro(how);
            }
            if flow.cover.covered() {
                // The cover stands in for the arrival screen of the
                // scripts' first move of her.
                self.game.arrival = None;
            }
            let news = flow.take_news();
            // The hero picked in the front end, before the scripts start;
            // the pause menu offers them as the settings' hero.
            let picked = flow.take_pick();
            let holds = flow.holds();
            self.shell_news(news, config, event_loop);
            if let Some(path) = start_save {
                self.start_from(&path, config);
            }
            if let Some(hero) = picked {
                config.hero = hero;
                if hero != self.game.scene.hero {
                    eprintln!("hero: playing as {hero}");
                    self.set_hero(hero);
                }
            }
            if holds {
                // The world waits under the movie or the front end.
                self.input.clear();
                let (ear, facing) = self.game.listener();
                self.audio.update(ear, facing);
                return;
            }
        }
        // With the store screen up, Escape leaves it (the scripts' close
        // callback, then `MrxShop.Close`), as its back button does.
        let store = !self.hud.menu
            && self
                .mission
                .as_ref()
                .is_some_and(mission::MissionLink::shop_open);
        if self.input.take_pressed(Action::Quit) {
            if self.hud.menu {
                self.close_menu();
            } else if store {
                eprintln!("shop: Escape leaves the store screen");
                if let Some(m) = &mut self.mission {
                    m.close_shop();
                }
            } else {
                self.hud.pause_settings = self.pause_settings(config);
                self.open_menu();
            }
        }
        let photo = self.game.photo.is_some();
        let photo_key = config.enhanced.photo_mode;
        if shop_key(&mut self.input, photo, photo_key) && !self.hud.menu && !store {
            self.show_shop(&config.enhanced.shop);
        }
        // The cheat menu: its key (F7) or its code typed in play, by
        // anyone (playtest 2026-11-14: a play build without `--dev` had
        // only the code).
        let typed = std::mem::take(&mut self.cheat_typed);
        if (self.input.take_pressed(Action::Cheats) || typed) && !self.hud.menu {
            self.show_cheats();
        }
        hold_sounds(
            &mut self.sound_held,
            self.hud.menu,
            &self.game,
            &self.audio.out,
        );
        if self.hud.menu {
            // Paused: the world waits.
            waiting_tick(&mut self.game, &mut self.audio);
            return;
        }
        // Photo mode ([`photo`]; invented, off unless the settings'
        // `[enhanced] photo_mode` or `--photo-mode` turn it on): F10 in
        // and out. While it is on the world waits as for the pause menu:
        // nothing below ticks.
        if self.input.take_pressed(Action::PhotoMode) && config.enhanced.photo_mode {
            if self.game.photo.take().is_some() {
                self.game.scene.hide_player = false;
                eprintln!("photo mode: off, back to play");
            } else {
                let (w, h) = self.backend.size();
                let view = self
                    .game
                    .view(config.camera.fov, view_aspect(&config.window, w, h));
                self.game.photo = Some(photo::PhotoMode::enter(&view, config.camera.fov));
                eprintln!(
                    "photo mode: on at {:.1}; pictures go to {}",
                    view.eye(),
                    photo::screenshot_dir(|k| std::env::var(k).ok()).display()
                );
            }
        }
        if let Some(p) = &mut self.game.photo {
            let c = photo::Controls::read(
                &mut self.input,
                config.camera.mouse_sensitivity,
                config.camera.invert_y,
                self.mouse_look,
            );
            p.step(&mut self.input, c, TICK.as_secs_f32());
            self.game.scene.hide_player = p.hide_player;
            waiting_tick(&mut self.game, &mut self.audio);
            return;
        }
        if self.input.take_pressed(Action::ToggleMouse) {
            self.released = self.mouse_look;
        }
        if self.input.take_pressed(Action::Fullscreen) {
            let how = self.display.toggle(&self.window, &mut config.window);
            eprintln!("display: F11: {how}");
            config.save("display");
        }
        // The developer's keys are taken either way, and do nothing
        // without `--dev` in the whole game's launch.
        let dev = self.dev;
        if !dev {
            self.input.take_pressed(Action::ToggleFly);
        }
        if self.input.take_pressed(Action::QuickSave) && dev {
            self.save_game();
        }
        if self.input.take_pressed(Action::QuickLoad) && dev {
            self.load_game();
        }
        // `--load-at`: the same load, by the clock, to test it in a window.
        if self.load_at.is_some_and(|at| Instant::now() >= at) {
            self.load_at = None;
            eprintln!("load: --load-at: loading as the pause menu does");
            self.load_from(&save::SaveGame::default_path());
        }
        // `--pause-at`: Escape, by the clock, to test pausing in a window.
        if self.pause_at.is_some_and(|at| Instant::now() >= at) && !self.hud.menu {
            self.pause_at = None;
            eprintln!("pause: --pause-at: opening the pause menu as Escape does");
            self.hud.pause_settings = self.pause_settings(config);
            self.open_menu();
        }
        if self.input.take_pressed(Action::ToggleMusic) {
            self.audio.toggle_music();
        }
        if self.input.take_pressed(Action::NextGait) && dev {
            self.game.scene.cycle_gaits();
        }
        if self.input.take_pressed(Action::ToggleCulling) && dev {
            self.culling = !self.culling;
            if let Err(e) = self
                .game
                .scene
                .materials
                .set_double_sided(&mut *self.backend, !self.culling)
            {
                eprintln!("culling toggle failed: {e}");
            }
            eprintln!(
                "back-face culling {}",
                if self.culling { "on" } else { "off" }
            );
        }
        spans::time("hijacks", || {
            ridehijack::tick_hijacks(
                self.mission.as_mut(),
                self.hijacks.as_mut(),
                &mut self.game,
                &mut self.input,
                TICK.as_secs_f32(),
            );
        });
        // The grappling hook: on once the scripts allow it (or with
        // `--grapple`); the use key fires it at the helicopter in her
        // sights, or lets go of the line.
        let allowed = self.grapple || self.mission.as_ref().is_some_and(|m| m.grapple_enabled());
        grapple_keys(&mut self.game, &mut self.input, allowed);
        if let Some(m) = &mut self.mission {
            m.set_grappling(self.game.grapple.grappling());
        }
        spans::time("game", || {
            mission::play_tick(
                self.mission.as_mut(),
                &mut self.game,
                &mut self.input,
                &config.camera,
                self.mouse_look,
                TICK.as_secs_f32(),
            );
        });
        self.console_codes();
        cheats::keep_up(&mut self.game, self.cheats);
        if let Some(c) = &mut self.coop {
            c.tick(&mut self.game, &mut *self.backend, TICK.as_secs_f32());
        }
        if let Some(h) = &mut self.hijacks {
            ridehijack::place_hijacks(h, &mut self.game, TICK.as_secs_f32());
        }
        if let Some(m) = &mut self.mission {
            spans::time("scripts", || m.tick(&mut self.game, TICK.as_secs_f32()));
            self.game.dress(&mut *self.backend);
            mission_sounds(&mut self.audio, m);
        }
        self.answer_saves(config.options.autosave);
        // The scripts leave play (`Pg.ResetSingletonDone`, `vz`'s quit):
        // as the pause menu's Quit. From the 360 code: the game's flow
        // leaves its playing state when the flag is set (0x82210480).
        if self
            .mission
            .as_mut()
            .is_some_and(mission::MissionLink::take_leave_play)
        {
            if self.flow.is_some() {
                self.go_again(
                    Again::FrontEnd,
                    "mission: the scripts leave play: back to the front end",
                );
            } else {
                eprintln!("mission: the scripts leave play (no front end up: play goes on)");
            }
        }
        world_sounds(
            &mut self.audio,
            &mut self.game,
            &mut self.was_driving,
            TICK.as_secs_f32(),
        );
    }
}

/// A tick in which the world waits, under the pause menu or in photo mode:
/// the sound goes on, and so does the save icon's time.
fn waiting_tick(game: &mut Game, audio: &mut sound::GameAudio) {
    game.count_save_icon(TICK.as_secs_f32());
    let (ear, facing) = game.listener();
    audio.update(ear, facing);
}

/// Tells the game whether the HUD's scripts have the PDA open
/// ([`Game::pda_pauses`]).
fn hear_pda(game: &mut Game, hud: Option<&gamehud::GameHud>) {
    game.pda_open = hud.and_then(gamehud::GameHud::pda_open);
}

/// Has the world's sounds wait, or go on, as the pause menu (`menu`), photo
/// mode and the PDA have it now; `held` is what they waited for till now.
fn hold_sounds(held: &mut SoundHold, menu: bool, game: &Game, out: &sound::AudioOut) {
    let hold = if menu || game.photo.is_some() {
        SoundHold::Menu
    } else if game.pda_pauses() {
        SoundHold::Pda
    } else {
        SoundHold::None
    };
    if hold != *held {
        out.with(|m| hold.follow(*held, m));
        *held = hold;
    }
}

/// What has the world's sounds waiting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SoundHold {
    #[default]
    None,
    /// The pause menu or photo mode: the world's sounds, the dialogue and
    /// the music playing wait with the world; the menu's own sounds and
    /// music play.
    Menu,
    /// The PDA ([`Game::pda_pauses`]). From the 360 code: its enter
    /// (0x82213070) arms the pause at 0x82C4CB0A, and the sound update
    /// (0x8235CD20), with no game time passing, pauses the sounds playing
    /// and the music; until time runs again it starts only the scripts' own
    /// cues and voice lines (kinds 2, 4 and 5, 0x8235ED50). Ours starts
    /// those too, but keeps an interface sound already playing on.
    Pda,
}

impl SoundHold {
    /// Goes from what `was` held to this.
    fn follow(self, was: Self, mixer: &mut m2_engine::Mixer) {
        use m2_engine::Category::{Chatter, Music, Vo, World};
        // From one hold to the other: the first ends, so new sounds wait
        // only as this one has them.
        if was != Self::None {
            mixer.release();
        }
        match self {
            Self::None => {}
            Self::Menu => mixer.hold(&[World, Chatter, Vo, Music], &[World, Chatter, Vo]),
            Self::Pda => mixer.hold(&[World, Chatter, Vo, Music], &[World, Chatter]),
        }
    }
}

/// Hands the sound what the scripts asked for since the last tick: voice
/// lines and their banks, category fades, interface sounds, music,
/// reverb and ambience. The window and the offscreen runs (`--sound`)
/// alike.
fn mission_sounds(audio: &mut sound::GameAudio, m: &mut mission::MissionLink) {
    audio.voice_banks(m.take_voice_banks());
    let (lines, hushed) = m.take_lines();
    for (id, cue, at) in lines {
        if let Some(seconds) = audio.say(id, &cue, at) {
            m.line_length(id, seconds);
        }
    }
    for id in hushed {
        audio.hush(id);
    }
    for change in m.take_fades() {
        audio.change_category(change);
    }
    for (cue, stop) in m.take_sounds() {
        if stop {
            audio.stop_ui_sound(&cue);
        } else {
            audio.ui_sound(&cue);
        }
    }
    for (guid, cue, stop, at) in m.take_object_sounds() {
        audio.object_sound(guid, &cue, at, stop);
    }
    for raised in m.take_alarms_raised() {
        audio.alarm_raised(raised);
    }
    audio.follow_objects(|g| m.object_at(g));
    if audio.take_music_ended() {
        m.music_ended();
    }
    if let Some(cue) = m.take_music() {
        audio.music_cue_at(cue.as_deref(), m.music_at());
    }
    if let Some(preset) = m.take_reverb() {
        audio.set_reverb(preset);
    }
    for (level, seconds) in m.take_master_volumes() {
        audio.master_volume(level, seconds);
    }
    audio.lock_listener(m.listener_locked());
    for (cue, on) in m.take_ambiences() {
        audio.script_ambience(cue, on);
    }
    audio.silence_ambience(m.ambience_silenced());
}

/// Hands the sound what the world did over `dt` seconds (none, if the PDA
/// had it stand in the last step): the listener,
/// ambience, shouts, the fight, clip sounds, engines, rotors, strike
/// aircraft and her remarks. The window and the offscreen runs
/// (`--sound`) alike.
/// Returns the clips' sound cues it played, so a caller tallying them
/// (`clip cues met`) need not take them from the scene a second time.
fn world_sounds(
    audio: &mut sound::GameAudio,
    game: &mut Game,
    was_driving: &mut bool,
    dt: f32,
) -> Vec<scene::Cue> {
    let dt = if game.pda_paused { 0.0 } else { dt };
    let (ear, facing) = game.listener();
    audio.update(ear, facing);
    // Every ambience region the listener is in asks for its ambience,
    // as the scripts do; the one the list picks plays its bed and
    // one-shots. Until they are read, the town's or jungle's stand in.
    let inside: Vec<_> = game.scene.world.as_ref().map_or_else(Vec::new, |w| {
        m2_engine::sound_regions::ambiences_at(&w.index.sound_regions, ear.x, ear.z)
            .filter_map(|r| Some((r.entity, r.ambience?)))
            .collect()
    });
    let zone = audio.ambience_heard(&inside);
    if !audio.zone_ambience(zone, ear, dt) && audio.ambient_due(dt) {
        let town = game.near_town();
        audio.play_ambient(town, ear);
    }
    for post in game.scene.people.take_posts() {
        audio.post_line(post, ear);
    }
    // The stand-in shouts after the tables' own lines: one is tried only
    // if no line of its priority played.
    for (i, shout, at) in game.scene.people.take_shouts() {
        let sets = match shout {
            npc::Shout::Alert => sound::VZ_SOLDIERS,
            npc::Shout::Flee if game.scene.people.is_woman(i) => sound::CIVILIAN_WOMEN,
            npc::Shout::Flee => sound::CIVILIANS,
        };
        // The kinds' priorities (table 0x831335C0) are not mapped: 0.
        audio.shout(sets[i % sets.len()], at, ear, 0);
    }
    audio.flush_barks(dt);
    for tag in audio.take_lines_ended() {
        game.scene.people.line_ended(tag);
    }
    let sounds = game.combat.take_sounds();
    let db = game.scene.world.as_ref().map(|w| &w.index.template_db);
    audio.play_fight(&sounds, db);
    // The locks on her vehicle she hears ([`homing::Warnings`]).
    for (cue, stop) in game.combat.take_warning_cues() {
        if stop {
            audio.stop_ui_sound(cue);
        } else {
            audio.ui_sound(cue);
        }
    }
    let cues = game
        .scene
        .take_cues(ear, CUE_REACH, game.combat.held_sound_set(), |t| {
            game.combat.gun_sound_set(t)
        });
    audio.play_cues(&cues);
    let engine = game.engine();
    audio.engine(engine, dt);
    audio.rotors(&game.scene.flights.sounding());
    audio.flybys(&game.scene.strikes.sounding());
    audio.burning(
        game.scene.particles.as_ref().map_or(&[], |p| p.sounding()),
        game.scene.world.as_ref().map(|w| &w.index.template_db),
    );
    let others = game.others_engines(ear);
    audio.others_engines(&others, ear);
    let driving = game.driving().is_some();
    // Her own chatter table, from her template's `ChatterSet`, for her
    // remarks.
    if audio.hero_chatter_of() != Some(audio.hero)
        && let Some(world) = game.scene.world.as_ref()
    {
        let templates = &world.index.template_db;
        let table = templates
            .chatter_of
            .get(&audio.hero.template().to_ascii_lowercase())
            .and_then(|h| templates.chatter_tables.get(h))
            .cloned();
        eprintln!(
            "voice: {}'s chatter table: {} sets",
            audio.hero,
            table.as_ref().map_or(0, |t| t.sets.len())
        );
        audio.set_hero_chatter(audio.hero, table);
    }
    let mut remarks = game.combat.take_remarks();
    if driving && !*was_driving && game.car_remark_due() {
        remarks.push(combat::Remark::Vehicle);
    }
    if !driving {
        game.scripts_seated = false;
    }
    *was_driving = driving;
    for remark in remarks {
        // Her mouth flaps while her line plays, as every speaker's does
        // (0x822782D8, 0x822531D8: the voice systems post `Flap` for
        // whoever speaks, the player as anyone).
        if let Some(seconds) = audio.remark(&remark)
            && let Some(p) = game.scene.player.as_mut()
        {
            eprintln!("face: she remarks ({remark:?}) for {seconds:.1} s");
            p.speak_for(seconds);
        }
    }
    cues
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // Back from the background: a new surface for the window, and play
        // goes on from where it waited.
        if let Some(state) = self.state.as_mut() {
            if std::mem::take(&mut state.background) {
                let size = state.window.inner_size();
                match state
                    .backend
                    .resume(state.window.clone(), size.width, size.height)
                {
                    Ok(()) => eprintln!("back from the background"),
                    Err(e) => {
                        eprintln!("back from the background: no surface ({e}); closing");
                        event_loop.exit();
                    }
                }
                state.last = Instant::now();
                state.audio.out.set_paused(false);
            }
            return;
        }
        let started = self
            .open_window(event_loop)
            .and_then(|w| self.start(w, None));
        match started {
            Ok(state) => self.state = Some(state),
            Err(e) => self.fail(event_loop, e),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if let Some(what) = state.again.take() {
            self.start_again(event_loop, &what);
            return;
        }
        // A game controller's buttons: Android reports them as keys of its
        // own, which go to the pad and nowhere else.
        if let WindowEvent::KeyboardInput { event: key, .. } = &event
            && let PhysicalKey::Unidentified(winit::keyboard::NativeKeyCode::Android(code)) =
                key.physical_key
            && state
                .pad
                .events
                .key(code, key.state == ElementState::Pressed)
        {
            return;
        }
        // Alt+Enter toggles fullscreen, as F11 does (the PC convention),
        // in play and menus alike; its Enter goes no further.
        // Alt from the modifiers and from the Alt keys themselves: a
        // ModifiersChanged can come before the Focused that would clear it.
        match &event {
            WindowEvent::ModifiersChanged(m) => state.alt = m.state().alt_key(),
            WindowEvent::KeyboardInput { event: key, .. }
                if matches!(
                    key.physical_key,
                    PhysicalKey::Code(KeyCode::AltLeft | KeyCode::AltRight)
                ) =>
            {
                state.alt = key.state == ElementState::Pressed;
            }
            _ => {}
        }
        if let WindowEvent::KeyboardInput { event: key, .. } = &event
            && state.alt
            && matches!(
                key.physical_key,
                PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter)
            )
        {
            if key.state == ElementState::Pressed && !key.repeat {
                let how = state.display.toggle(&state.window, &mut self.config.window);
                eprintln!("display: Alt+Enter: {how}");
                self.config.save("display");
            }
            return;
        }
        // Fingers on the screen in play are the touch controls'; in the
        // menus and the front end they are egui's (taps as clicks), and
        // whatever the controls held is let go.
        if let WindowEvent::Touch(t) = &event {
            let playing = !state.hud.menu && state.flow.as_ref().is_none_or(|f| !f.holds());
            if playing {
                let at = [t.location.x as f32, t.location.y as f32];
                match t.phase {
                    winit::event::TouchPhase::Started => state.pad.touch.down(t.id, at),
                    winit::event::TouchPhase::Moved => state.pad.touch.moved(t.id, at),
                    winit::event::TouchPhase::Ended | winit::event::TouchPhase::Cancelled => {
                        state.pad.touch.up(t.id);
                    }
                }
                return;
            }
            state.pad.touch.clear();
            // A tap skips a movie or presses start, as Enter does.
            if t.phase == winit::event::TouchPhase::Started
                && !state.hud.menu
                && let Some(flow) = state.flow.as_mut().filter(|f| f.holds())
            {
                flow.tap();
            }
        }
        // The menu takes the mouse and keys while it is open (Escape still
        // closes it).
        let to_menu = state.hud.menu
            && state.egui.on_window_event(&state.window, &event).consumed
            && !matches!(event, WindowEvent::KeyboardInput { .. });
        if to_menu {
            return;
        }
        if !state.hud.menu {
            // Keep egui's idea of the window (size, scale) current, and
            // hand it the keys: the HUD's movies that hold the controls
            // (the PDA, a fanfare's Enter) take them from its events.
            let _ = state.egui.on_window_event(&state.window, &event);
        }
        match event {
            WindowEvent::CloseRequested => quit(event_loop, "window: closed"),
            WindowEvent::Resized(size) => {
                state.backend.resize(size.width, size.height);
                state.pad.touch.resize(size.width, size.height);
                state.display.resized(&state.window, size);
                let (sw, sh) = state.backend.size();
                let (ww, wh) = state.backend.world_size();
                eprintln!(
                    "display: resized: {}, swapchain {sw}x{sh}, world drawn at {ww}x{wh}",
                    display::describe(&state.window)
                );
            }
            WindowEvent::Focused(focused) => {
                // Keys pressed or released elsewhere never reach us, so start
                // clean either way.
                state.focused = focused;
                if !focused {
                    state.alt = false;
                }
                state.input.clear();
                state.keep_mouse();
            }
            // The pause menu's keyboard table takes the next key or button.
            WindowEvent::KeyboardInput { event, .. } if state.focused && state.capturing => {
                if let PhysicalKey::Code(code) = event.physical_key
                    && event.state == ElementState::Pressed
                    && !event.repeat
                {
                    state.capturing = false;
                    state.captured(code.into());
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } if state.focused && state.capturing => {
                let control = match button {
                    winit::event::MouseButton::Left => Some(input::Mouse::Left),
                    winit::event::MouseButton::Right => Some(input::Mouse::Right),
                    winit::event::MouseButton::Middle => Some(input::Mouse::Middle),
                    _ => None,
                };
                if let Some(c) = control {
                    state.capturing = false;
                    state.captured(c.into());
                }
            }
            WindowEvent::MouseWheel { .. } if state.focused && state.capturing => {
                state.capturing = false;
                state.captured(input::Mouse::WheelUp.into());
            }
            WindowEvent::KeyboardInput { event, .. }
                if state.focused && state.flow.as_ref().is_some_and(flow::Flow::holds) =>
            {
                if let PhysicalKey::Code(code) = event.physical_key
                    && event.state == ElementState::Pressed
                    && !event.repeat
                    && let Some(flow) = &mut state.flow
                {
                    flow.key(code);
                }
            }
            // A dialog box the scripts put up (Fiona's briefing menu) takes
            // the menu keys, as the pad's buttons it reads; she stays put.
            WindowEvent::KeyboardInput { event, .. }
                if state.focused
                    && state.game.support.looking().is_none()
                    && state
                        .mission
                        .as_ref()
                        .is_some_and(mission::MissionLink::dialog_open)
                    && matches!(event.physical_key, PhysicalKey::Code(c) if dialog_button(c).is_some()) =>
            {
                if let PhysicalKey::Code(code) = event.physical_key
                    && event.state == ElementState::Pressed
                    && !event.repeat
                    && let Some(b) = dialog_button(code)
                {
                    state.dialog_keys.push(b);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if state.focused => {
                if let PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) = event.physical_key
                    && event.state == ElementState::Pressed
                    && !event.repeat
                {
                    state.buttons.push("selection".into());
                }
                if let PhysicalKey::Code(code) = event.physical_key {
                    if event.state == ElementState::Pressed
                        && !event.repeat
                        && state.cheat_code.key(input::letter(code))
                    {
                        eprintln!("cheats: code typed");
                        state.cheat_typed = true;
                    }
                    if event.state == ElementState::Pressed
                        && !event.repeat
                        && state.game.support.pda
                        && !state.hud.menu
                    {
                        state
                            .console_keys
                            .extend(cheats::console_key(&self.config.keys, code));
                    }
                    state.input.key(
                        &self.config.keys,
                        code,
                        event.state == ElementState::Pressed,
                        event.repeat,
                    );
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: winit::event::MouseButton::Right | winit::event::MouseButton::Left,
                ..
            } if !state.mouse_look && !state.hud.menu => {
                state.released = false;
                state.input.mouse_used();
            }
            // With the mouse captured, its buttons and wheel do what they
            // are bound to (by default the PC game's: fire, the secondary
            // attack, melee, and the wheel switches weapon).
            WindowEvent::MouseInput {
                state: pressed,
                button,
                ..
            } if state.mouse_look && state.focused => {
                let control = match button {
                    winit::event::MouseButton::Left => Some(input::Mouse::Left),
                    winit::event::MouseButton::Right => Some(input::Mouse::Right),
                    winit::event::MouseButton::Middle => Some(input::Mouse::Middle),
                    _ => None,
                };
                if let Some(c) = control {
                    let down = pressed == ElementState::Pressed;
                    if down {
                        state.input.mouse_used();
                    }
                    state.input.key(&self.config.keys, c, down, false);
                }
            }
            WindowEvent::MouseWheel { delta, .. } if state.mouse_look && state.focused => {
                let up = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(p) => p.y as f32,
                };
                if up != 0.0 {
                    let c = if up > 0.0 {
                        input::Mouse::WheelUp
                    } else {
                        input::Mouse::WheelDown
                    };
                    state.input.mouse_used();
                    state.input.key(&self.config.keys, c, true, false);
                    state.input.key(&self.config.keys, c, false, false);
                }
            }
            WindowEvent::RedrawRequested => {
                // The swapchain at the window's size now: going in and out
                // of fullscreen, the `Resized` events come late and carry
                // sizes on the way, so a frame could be drawn at a size the
                // window has left, in a corner of it.
                let size = state.window.inner_size();
                if (size.width, size.height) != state.backend.size() {
                    state.backend.resize(size.width, size.height);
                }
                // And the world at the resolution chosen, whatever window
                // the window system gave for it.
                state.backend.set_world_size(state.display.picture());
                if let Err(e) = state.frame(&mut self.config, event_loop) {
                    self.fail(event_loop, e);
                } else {
                    let line = state.display.drawn(&state.window);
                    let settled = state.display.settled(
                        &*state.window,
                        state.backend.size(),
                        state.backend.world_size(),
                        Instant::now(),
                    );
                    for line in line.into_iter().chain(settled) {
                        eprintln!("{line}");
                    }
                    if let Some(stuck) = self.quit_limit_check.take() {
                        unload::before_checked_quit(stuck);
                        if stuck.to_menu() {
                            state.go_again(Again::FrontEnd, "quit-limit-check: Quit");
                        } else {
                            quit(event_loop, "quit-limit-check: Exit");
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        match event {
            DeviceEvent::MouseMotion { delta } => state.input.mouse_motion(delta.0, delta.1),
            // A game controller's sticks, triggers and hat (Android's AXIS_*
            // numbers, from the patched winit of the Android build).
            DeviceEvent::Motion { axis, value } if cfg!(target_os = "android") => {
                state.pad.events.axis(axis, value as f32);
            }
            _ => {}
        }
    }

    /// Android takes the window's surface away when the app goes to the
    /// background: the renderer lets it go and keeps all else, and play
    /// waits (no ticks, no sound) until [`resumed`](Self::resumed).
    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(state) = self.state.as_mut() {
            eprintln!("sent to the background: play waits");
            state.backend.suspend();
            state.background = true;
            state.audio.out.set_paused(true);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(state) = self.state.as_ref() else {
            return;
        };
        // In the background no frames are asked for, and the loop sleeps
        // until something happens: play waits.
        if state.background {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        // With a frame rate cap (the phone's, for its battery), the loop
        // sleeps out the rest of each frame's time.
        let cap = self.config.window.max_fps;
        if cap > 0 {
            let due = state.last + Duration::from_secs_f64(1.0 / f64::from(cap));
            if Instant::now() < due {
                event_loop.set_control_flow(ControlFlow::WaitUntil(due));
                return;
            }
        }
        event_loop.set_control_flow(ControlFlow::Poll);
        state.window.request_redraw();
    }
}

#[cfg(test)]
mod tests {
    /// In the pause menu the world waits, and the saving notice still ends
    /// after its time (playtest item 81: it hung until Resume).
    #[test]
    fn the_saving_notice_ends_while_the_world_waits() {
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera =
            crate::camera::FlyCamera::looking_at(m2_math::glam::Vec3::ZERO, m2_math::glam::Vec3::Z);
        let mut game = super::Game::new(scene, camera);
        let mut audio = crate::sound::GameAudio::silent(None);
        game.save_icon = crate::game::SAVE_ICON_SECONDS;
        let ticks = (crate::game::SAVE_ICON_SECONDS / super::TICK.as_secs_f32()) as u32;
        for _ in 0..ticks - 2 {
            super::waiting_tick(&mut game, &mut audio);
        }
        assert!(game.save_icon > 0.0);
        for _ in 0..4 {
            super::waiting_tick(&mut game, &mut audio);
        }
        assert_eq!(game.save_icon, 0.0);
    }

    /// Saved from the menu in an empty slot, the slot is in the menu's list
    /// at once and its movie is told, with the time on the player's clock
    /// (items 81 and 82: 21:52:13 on the 29th read 02:52:13 on the 30th).
    #[test]
    fn a_save_from_the_menu_fills_its_slot_at_once() {
        use crate::save::SaveGame;
        let dir = std::env::temp_dir().join(format!("m2-alpha-listed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut settings = crate::pause::Settings::default();
        let mut menu = crate::pause::Native::default();
        menu.calls(&settings);
        let record = m2_game::save_record::SaveRecord::default().to_bytes();
        let save = SaveGame::from_record(&record).unwrap();
        super::save_slot(
            2,
            &mut settings,
            super::Hero::Jennifer,
            |n| dir.join(format!("m2-alpha-save{n}.sav")),
            crate::local_time::eastern_2026,
            |path| std::fs::write(path, save.to_record(1_798_599_133).unwrap()).unwrap(),
        );
        let _ = std::fs::remove_dir_all(&dir);
        let saves = &settings.saves;
        assert_eq!(saves.len(), 1);
        assert_eq!(
            (saves[0].number, saves[0].timestamp.as_str(), saves[0].auto),
            (2, "21:52:13 | 12/29/2026", false)
        );
        let told: Vec<_> = menu.calls(&settings).into_iter().map(|c| c.0).collect();
        assert_eq!(told, ["clearSaveGames", "addSaveGame"]);
    }

    // 0x8235CD20 and 0x8235ED50: with the PDA open the sounds playing wait
    // and a voice line said since plays; the pause menu over it holds that
    // too, and closing it all lets every one go on.
    #[test]
    fn the_pda_holds_the_worlds_sounds_but_not_a_line_said_in_it() {
        use super::SoundHold::{self, Menu, Pda};
        use m2_engine::{Category, Mixer, Play, SoundBuffer};
        // Ten seconds each, at 100 samples a second.
        let play = |m: &mut Mixer, category| {
            m.play(
                Play::flat(SoundBuffer {
                    hash: 1,
                    channels: 1,
                    rate: 100,
                    samples: vec![1000; 1000].into(),
                })
                .category(category),
            )
        };
        let hear = |m: &mut Mixer, seconds: usize| m.mix(&mut vec![0.0; seconds * 100 * 2]);
        let all = [Category::World, Category::Vo, Category::Music];
        let mut m = Mixer::new(100);
        let before = all.map(|c| play(&mut m, c));
        hear(&mut m, 1);
        Pda.follow(SoundHold::None, &mut m);
        let [world, line] = [Category::World, Category::Vo].map(|c| play(&mut m, c));
        hear(&mut m, 5);
        Menu.follow(Pda, &mut m);
        hear(&mut m, 20);
        assert!(m.is_playing(line), "it waits under the menu");
        SoundHold::None.follow(Menu, &mut m);
        hear(&mut m, 6);
        assert!(!m.is_playing(line), "5 s of it were heard in the PDA");
        for id in before.into_iter().chain([world]) {
            assert!(m.is_playing(id), "{id:?} waited");
        }
        hear(&mut m, 5);
        assert!(before.iter().all(|&id| !m.is_playing(id)), "and went on");
    }

    // The dock's trailers are judged by how far back along their own
    // length they rest against Xenia sub1's (0.50 m for the Fuel Trailer),
    // whichever way they face.
    #[test]
    fn a_dock_trailer_is_judged_by_its_ease_back() {
        use m2_math::glam::{Quat, Vec3};
        let turn = Quat::from_rotation_y(1.62);
        let authored = Vec3::new(1269.755, -27.547, 381.730);
        let back = turn * Vec3::NEG_Z;
        let at = |d: f32| authored + back * d + Vec3::NEG_Y * 0.07;
        assert!(trailer_settled(at(0.42), authored, turn, 0.50, 0.7, 1.0, 0.0).is_ok());
        assert!(trailer_settled(at(0.78), authored, turn, 0.50, 0.7, 1.0, 0.0).is_err());
        assert!(trailer_settled(at(0.00), authored, turn, 0.50, 0.7, 1.0, 0.0).is_err());
        // Forward instead of back.
        assert!(trailer_settled(at(-0.50), authored, turn, 0.50, 0.7, 1.0, 0.0).is_err());
        // Moving, or turned past 5 degrees.
        assert!(trailer_settled(at(0.50), authored, turn, 0.50, 0.7, 1.0, 0.2).is_err());
        assert!(trailer_settled(at(0.50), authored, turn, 0.50, 9.0, 1.0, 0.0).is_err());
    }

    // The dock-side Dinghy is judged by its 360 rest on the bank: its drop,
    // its tilt and the way it tilts, and where it rests level.
    #[test]
    fn the_dinghy_is_judged_by_its_360_rest() {
        use m2_math::glam::Vec3;
        let authored = Vec3::new(2719.971, -33.299, -399.1224);
        let rest = Vec3::new(2719.989, -34.3372, -399.1161);
        let up = Vec3::from(super::DINGHY_UP).normalize();
        assert!(super::dinghy_settled(rest, up, authored, 0.0).is_ok());
        // Level, as a floating boat would rest: fails the tilt.
        assert!(super::dinghy_settled(rest, Vec3::Y, authored, 0.0).is_err());
        // Tilted the other way: fails the up's direction.
        let other = Vec3::new(-up.x, up.y, up.z);
        assert!(super::dinghy_settled(rest, other, authored, 0.0).is_err());
        // 6 cm off the 360's rest level, or not dropped: fails.
        assert!(super::dinghy_settled(rest + Vec3::X * 0.06, up, authored, 0.0).is_err());
        assert!(super::dinghy_settled(authored, up, authored, 0.0).is_err());
        // Still moving: fails.
        assert!(super::dinghy_settled(rest, up, authored, 0.2).is_err());
    }

    use super::*;

    /// `--slow-push-check` in a world made by hand: it passes with the
    /// vehicle pushing the soldier on, and fails when a wall holds the
    /// vehicle just short of him, or him under the vehicle.
    #[test]
    fn the_slow_push_check_wants_him_moved() {
        use m2_math::glam::{Quat, Vec3};
        // Nose at 3 m, him 3 m on from it: a wall half a metre short of his
        // middle holds a nose, not him.
        for (walled, passes) in [(true, false), (false, true)] {
            let mut index = m2_engine::WorldIndex::default();
            index.template_db.names.insert(1, "VZ Soldier".to_owned());
            let mut world = m2_engine::World::by_hand(index).unwrap();
            world.physics = npc::tests::ground();
            if walled {
                let shape = m2_engine::CollisionShape::cuboid(Vec3::new(6.0, 1.0, 0.04));
                let key = m2_engine::StaticKey::Cell(2);
                let at = Vec3::new(0.0, 1.0, 5.54);
                world.physics.add_static(key, &shape, at, Quat::IDENTITY);
            }
            let spec = npc::tests::tank(Default::default());
            let id = world.physics.add_vehicle(&spec, Vec3::Y * 0.1, 0.0);
            let mut backend = m2_render::NullBackend::new();
            let scene = scene::Scene::new(&mut backend).unwrap();
            let camera = camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
            let mut game = Game::new(scene, camera);
            let mut her = player::Player::new(0.0, 0.0, 0.0, None);
            her.driving = Some(0);
            game.scene.player = Some(her);
            game.scene.vehicles = vec![traffic::tests::parked(spec, id, 0x50)];
            game.scene.world = Some(world);
            (game.scene.people).add_kind(npc::tests::kind("vz_hum_soldier", false));
            assert_eq!(slow_push_check(&mut game, 1.0 / 60.0), passes);
        }
        // Held up just short of him, over him, and as it should be.
        assert!(!slow_push_ok(true, 0.0, 0.0));
        assert!(!slow_push_ok(true, 0.6, 1.5));
        assert!(slow_push_ok(true, 0.6, 0.2));
    }

    /// The soldier's part of `--roof-edge-check` as the game runs it, in a
    /// world made by hand: his template has a model of its own, which is not
    /// in yet and comes in only by the drawing's [`scene::Scene::update`]. It
    /// passes on the platform alone, and fails with him penned in short of
    /// the edge (he stays up there, but not for the ledge) or with another
    /// roof 1 m under the edge (he goes on).
    #[test]
    fn the_roof_edge_check_wants_the_ledge_to_hold_him() {
        use m2_math::glam::{Quat, Vec3};
        let top = Vec3::Y * 8.0;
        for (what, why) in [
            ("free", None),
            ("penned in", Some("he stayed on the platform, but")),
            ("no drop", Some("he left the platform at [")),
        ] {
            let mut index = m2_engine::WorldIndex::default();
            let info = m2_engine::world::TemplateInfo {
                model: Some(0x501d),
                vehicle: None,
                engine: None,
                person: true,
                human: true,
            };
            index.template_db.by_name.insert("vz soldier".into(), info);
            let mut world = m2_engine::World::by_hand(index).unwrap();
            world.physics = npc::tests::ground();
            roof_edge_check::add_platform(&mut world.physics, top);
            let mut add = |k: u32, half: Vec3, at: Vec3| {
                let shape = m2_engine::CollisionShape::cuboid(half);
                let key = m2_engine::StaticKey::Entity(k);
                world.physics.add_static(key, &shape, at, Quat::IDENTITY);
            };
            match what {
                "penned in" => {
                    for (k, way) in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z]
                        .iter()
                        .enumerate()
                    {
                        let half = Vec3::new(1.0, 2.0, 1.0) - way.abs() * 0.9;
                        add(k as u32, half, top + way * 1.0 + Vec3::Y * 2.0);
                    }
                }
                "no drop" => add(9, Vec3::new(5.0, 3.5, 10.0), Vec3::new(0.0, 3.5, 15.0)),
                _ => {}
            }
            world.physics.step(1.0 / 60.0);
            let mut backend = m2_render::NullBackend::new();
            let scene = scene::Scene::new(&mut backend).unwrap();
            let camera = camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
            let mut game = Game::new(scene, camera);
            let mut her = player::Player::new(20.0, 0.0, 0.0, None);
            her.landed = true;
            game.scene.player = Some(her);
            game.scene.world = Some(world);
            // No game files here, so nothing is read: what the drawing took
            // the request for is put in as read.
            let mut draw = |game: &mut Game| {
                let asked = game.scene.people.wanted.clone();
                let at = game.focus();
                game.scene.update(&mut backend, at)?;
                assert!(
                    game.scene.people.wanted.is_empty(),
                    "the drawing takes them"
                );
                for (_, template) in asked {
                    (game.scene.people).add_kind(npc::tests::kind(&template, true));
                }
                Ok(())
            };
            let told =
                roof_edge_check::soldier_stays(&mut game, &mut draw, 1.0 / 60.0, top).unwrap();
            match (why, told) {
                (None, told) => assert!(told.unwrap().contains("held before a ledge"), "{what}"),
                (Some(why), told) => {
                    let told = told.unwrap_err();
                    assert!(told.contains(why), "{what}: {told}");
                }
            }
        }
    }

    /// The use press that takes the support menu's item starts no hijack as
    /// well, though the menu is shut by the time the hijack is asked.
    #[test]
    fn autoplays_pick_from_the_support_menu_starts_no_hijack() {
        use m2_math::glam::Vec3;
        const DT: f32 = 1.0 / 60.0;
        let mut backend = m2_render::NullBackend::new();
        let scene = scene::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        let mut p = player::Player::new(0.0, 0.0, 0.0, None);
        p.landed = true;
        game.on_foot = true;
        game.scene.player = Some(p);
        let press = Intent {
            use_pressed: true,
            ..Intent::default()
        };
        let mut menu = Intent::default();
        menu.trigger.support = true;
        // With no menu up the press is hers, and no press is none.
        assert!(step_leaving_use(&mut game, press, DT));
        assert!(!step_leaving_use(&mut game, Intent::default(), DT));
        game.support.grant(support::Kind::SatelliteBomb, 1, None);
        assert!(!step_leaving_use(&mut game, menu, DT));
        assert!(game.support.keeps_keys(), "{:?}", game.support.phase);
        assert!(!step_leaving_use(&mut game, press, DT));
        assert!(!game.support.keeps_keys(), "{:?}", game.support.phase);
    }

    /// Nor does the press that gets her out of a vehicle.
    #[test]
    fn autoplays_press_to_get_out_starts_no_hijack() {
        use m2_math::glam::Vec3;
        let mut backend = m2_render::NullBackend::new();
        let scene = scene::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(scene, FlyCamera::looking_at(Vec3::ZERO, Vec3::Z));
        game.scene.vehicles.push(hijack::tests::truck(7, &[]));
        let mut p = player::Player::new(0.0, 0.0, 0.0, None);
        p.landed = true;
        p.driving = Some(0);
        game.on_foot = true;
        game.scene.player = Some(p);
        let press = Intent {
            use_pressed: true,
            ..Intent::default()
        };
        assert!(!step_leaving_use(&mut game, press, 1.0 / 60.0));
    }

    /// H in photo mode shows the game's HUD and does not open the shop, the
    /// key's other use. The key events are those the window hands on for a
    /// key held down: down, the system's repeats, up.
    #[test]
    fn h_in_photo_mode_shows_the_hud_and_opens_no_shop() {
        use m2_math::glam::Vec3;
        let keys = input::Bindings::default();
        let mut input = Input::default();
        let press = |input: &mut Input, key: KeyCode| {
            input.key(&keys, key, true, false);
            input.key(&keys, key, true, true);
            input.key(&keys, key, true, true);
            input.key(&keys, key, false, false);
        };
        let view = FlyCamera::looking_at(Vec3::ZERO, Vec3::Z).view(70.0, 1.0);
        let mut photo = photo::PhotoMode::enter(&view, 70.0);
        assert!(photo.hide_hud);
        for hidden in [false, true] {
            press(&mut input, KeyCode::KeyH);
            // In the tick's order: the shop's key first, then photo mode.
            assert!(!shop_key(&mut input, true, true), "H opened the shop");
            photo.step(&mut input, photo::Controls::default(), 1.0 / 60.0);
            assert_eq!(photo.hide_hud, hidden);
        }
        // Back in play no press is left over, and H opens the shop again.
        assert!(!shop_key(&mut input, false, true));
        press(&mut input, KeyCode::KeyH);
        assert!(shop_key(&mut input, false, true));
        // F10 and H gathered by one tick: photo mode comes on with it.
        press(&mut input, KeyCode::F10);
        press(&mut input, KeyCode::KeyH);
        assert!(!shop_key(&mut input, false, true));
        assert!(input.pressed(Action::PhotoMode) && input.pressed(Action::PhotoHud));
        // With photo mode not allowed, F10 does nothing to H.
        press(&mut input, KeyCode::KeyH);
        assert!(shop_key(&mut input, false, false));
    }

    // The HUD after a contract: every other tick, and each tick a key
    // goes to it (qstory spent 13-14 ms a tick building it every tick).
    #[test]
    fn the_late_hud_is_built_at_half_the_tick_rate_unless_keyed() {
        let built = (0..60).filter(|&i| late_hud_due(i, false)).count();
        assert_eq!(built, 30);
        assert!(!late_hud_due(1, false));
        assert!(late_hud_due(1, true));
    }

    /// `--save-check-no-world`'s verdict: the saved place first, then
    /// any start.
    #[test]
    fn the_load_check_names_where_she_landed() {
        assert_eq!(
            LoadVerdict::from_gaps(0.0, &[4600.0]),
            LoadVerdict::Restored
        );
        assert_eq!(
            LoadVerdict::from_gaps(4600.0, &[3.0, 80.0]),
            LoadVerdict::ResetToStart
        );
        assert_eq!(
            LoadVerdict::from_gaps(4600.0, &[80.0]),
            LoadVerdict::Elsewhere
        );
        assert_eq!(LoadVerdict::from_gaps(50.0, &[]).name(), "ELSEWHERE");
        assert_eq!(
            CheckNote::path(std::path::Path::new("d/m2-alpha-save20.sav")),
            std::path::Path::new("d/m2-alpha-save20.check.txt")
        );
        let note = CheckNote {
            start: [-1728.8, -36.2, 2070.3],
            saved: CheckState {
                position: [450.0, 12.5, -1950.0],
                hp: 50.0,
                max_hp: 100.0,
                rifle: [23, 90],
                rifle_full: 30,
                grenades: 3,
                weapon: String::new(),
            },
            played: 41,
        };
        assert_eq!(CheckNote::from_text(&note.to_text()), Some(note));
        assert_eq!(CheckNote::from_text("start 1 2\n"), None);
    }

    // A flight like Xenia's phys8a passes: launched (-2.623, 9.707,
    // 1.583) at once, |10.20|; the next step its explosions push it level
    // only, beside gravity and the ground's 0.19; then it falls at 9. A
    // launch without the +2 (|10.0|) fails, as do explosions that lift it
    // or none at all.
    #[test]
    fn a_wreck_flight_like_xenias_passes_and_an_unfallen_one_fails() {
        use m2_math::glam::Vec3;
        let dt = 1.0 / 60.0;
        let launched = Vec3::new(-2.6233, 9.7074, 1.5834);
        let next = launched + Vec3::new(-2.416, -9.0 * dt - 0.19, -5.610);
        let mut flight = vec![(dt, launched), (2.0 * dt, next)];
        let mut v = next;
        for k in 3..40 {
            v.y -= 9.0 * dt;
            flight.push((k as f32 * dt, v));
        }
        let ok = wreck_flight_verdict(&flight, 5.1, Some(13.0), Some(launched));
        assert!(ok.fails.is_empty(), "{:?}", ok.fails);
        let short = launched.normalize() * 10.0;
        let mut plain = flight.clone();
        plain[0].1 = short;
        let bad = wreck_flight_verdict(&plain, 5.1, Some(13.0), Some(short));
        assert!(
            bad.fails.iter().any(|f| f.starts_with("death step")),
            "{:?}",
            bad.fails
        );
        let mut lifted = flight.clone();
        lifted[1].1.y += 1.0;
        let lift = wreck_flight_verdict(&lifted, 5.1, Some(13.0), Some(launched));
        assert!(
            lift.fails.iter().any(|f| f.contains("not level only")),
            "{:?}",
            lift.fails
        );
        // A speed the step after its explosions far from phys8a's 11.66
        // (the differenced 17.5 the old band took).
        let mut fast = flight.clone();
        fast[1].1 += Vec3::new(-3.0, 0.0, -3.5);
        let quick = wreck_flight_verdict(&fast, 5.1, Some(13.0), Some(launched));
        assert!(
            quick
                .fails
                .iter()
                .any(|f| f.contains("the step after its explosions")),
            "{:?}",
            quick.fails
        );
        // The explosions in the death step with the launch (q728p).
        let mut early = flight.clone();
        early[0].1 += Vec3::new(0.0, 0.0, 5.563);
        let same = wreck_flight_verdict(&early, 5.1, Some(13.0), Some(launched));
        assert!(
            same.fails
                .iter()
                .any(|f| f.contains("carries more than its launch")),
            "{:?}",
            same.fails
        );
        let mut still = flight.clone();
        still[1].1 = launched - Vec3::Y * 9.0 * dt;
        let none = wreck_flight_verdict(&still, 5.1, Some(13.0), Some(launched));
        assert!(
            none.fails.iter().any(|f| f.contains("not level only")),
            "{:?}",
            none.fails
        );
        assert!(!wreck_flight_verdict(&[], 0.0, None, None).fails.is_empty());
    }

    // A parked car passes asleep within its time to sleep and still; one
    // never asleep, asleep late or moving fails, as does none watched.
    #[test]
    fn the_parked_car_sleep_check_wants_each_asleep_soon_and_still() {
        use m2_math::glam::Vec3;
        let w = |asleep: Option<f32>, moved: f32| ParkedWatch {
            index: 0,
            label: "Phoenix".into(),
            placed: 1.0,
            asleep: asleep.map(|t| (t, Vec3::ZERO)),
            moved,
            awake_after: false,
        };
        assert!(parked_sleep_verdict(&[w(Some(1.0), 0.0), w(Some(3.3), 0.04)]).is_ok());
        assert!(parked_sleep_verdict(&[w(None, 0.0)]).is_err());
        assert!(parked_sleep_verdict(&[w(Some(3.5), 0.0)]).is_err());
        assert!(parked_sleep_verdict(&[w(Some(1.0), 0.06)]).is_err());
        assert!(parked_sleep_verdict(&[]).is_err());
    }

    // The wreck's rise band holds the rise of Xenia's own launch (up
    // 9.813 m/s at the 360's gravity of 9), and no more than to two places.
    #[test]
    fn the_wreck_rise_band_holds_xenias_own_launch() {
        let rise = 9.813_f32 * 9.813 / (2.0 * 9.0);
        assert!(rise > 5.3 && rise <= XENIA_WRECK_PEAK.1, "{rise}");
        assert!(XENIA_WRECK_PEAK.1 - rise < 0.01);
    }

    // The parked truck's crates pass when all stay aboard, none fell
    // before, and none moved past Xenia's 0.50 m.
    #[test]
    fn the_parked_cargo_check_passes_only_when_all_stay_near_where_loaded() {
        let end = [(1, 0.3, true), (2, 0.5, true)];
        let most = [(1, 0.31), (2, 0.5)];
        assert!(cargo_settle_verdict(&end, &[(1, 0.31), (2, 0.52)], 0).is_err());
        assert!(cargo_settle_verdict(&end, &most, 0).is_ok());
        assert!(cargo_settle_verdict(&end, &most, 1).is_err());
        assert!(cargo_settle_verdict(&[(1, 1.4, false)], &[(1, 1.4)], 0).is_err());
        assert!(cargo_settle_verdict(&end, &[(1, 0.31), (2, 0.8)], 0).is_err());
        assert!(cargo_settle_verdict(&[], &[], 0).is_err());
    }

    // Crates off before the check began are not judged: only those aboard
    // at its start (q680 1555b736: 0x11d39d fell 17 s before, as the truck
    // settled where it was parked, and was counted as off standing).
    #[test]
    fn crates_off_before_the_cargo_check_are_not_judged() {
        use m2_math::glam::Vec3;
        let crates = vec![
            (0x11d39d, Vec3::new(-1.3, -0.4, 0.4), false),
            (0x11d39e, Vec3::ZERO, true),
            (0x11d397, Vec3::X, true),
        ];
        let (aboard, before) = cargo_split_start(crates);
        assert_eq!(before, vec![0x11d39d]);
        assert_eq!(aboard.len(), 2);
        assert!(aboard.iter().all(|c| c.2));
    }

    // The truck is put upright where it is moved, whatever tilt it stood
    // with: its hull's bottom corners level over level ground (q680
    // 5e4483a5: kept, a 10-degree roll read -0.10..0.36 m), its origin its
    // ride height over the ground, its heading the cleared one.
    #[test]
    fn a_moved_cargo_truck_stands_upright_on_its_wheels() {
        use m2_math::glam::{Mat4, Quat, Vec3};
        let tilted = Mat4::from_rotation_translation(
            Quat::from_rotation_y(0.3) * Quat::from_rotation_z(0.18),
            Vec3::new(5.0, 2.0, 5.0),
        );
        let target = cargo_upright(
            Vec3::new(40.0, 9.0, -20.0),
            -31.34,
            0.47,
            -std::f32::consts::FRAC_PI_4,
            1,
        );
        assert!((target.y_axis.truncate() - Vec3::Y).length() < 1e-5);
        assert!((target.w_axis.y - (-31.34 + 0.47)).abs() < 1e-5);
        let f = target.transform_vector3(Vec3::Z);
        assert!(f.x.atan2(f.z).abs() < 1e-5, "heading {}", f.x.atan2(f.z));
        let (lo, hi) = (Vec3::new(-1.2, 0.1, -3.0), Vec3::new(1.2, 2.5, 3.0));
        let ys: Vec<f32> = [(lo.x, lo.z), (hi.x, lo.z), (lo.x, hi.z), (hi.x, hi.z)]
            .iter()
            .map(|&(x, z)| target.transform_point3(Vec3::new(x, lo.y, z)).y)
            .collect();
        assert!(ys.iter().all(|y| (y - ys[0]).abs() < 1e-4), "{ys:?}");
        // What the old move did: its tilt carried over.
        let kept = (Mat4::from_translation(Vec3::new(40.0, 0.0, -20.0)) * tilted)
            .transform_point3(Vec3::new(lo.x, lo.y, lo.z))
            .y
            - (Mat4::from_translation(Vec3::new(40.0, 0.0, -20.0)) * tilted)
                .transform_point3(Vec3::new(hi.x, lo.y, lo.z))
                .y;
        assert!(kept.abs() > 0.3, "{kept}");
    }

    // q680 6d991f6e's drive fails as not on its wheels: no wheel down,
    // -24.6 m/s standing, 93 degrees on its straight; its hull 2.1-2.4 m
    // under the ground it read. A real drive's numbers pass.
    #[test]
    fn a_cargo_drive_off_its_wheels_or_in_the_ground_fails() {
        assert!(cargo_sane("standing", 24.6, 3.0, 0.0).is_err());
        assert!(cargo_sane("straight", 11.0, 93.0, 0.0).is_err());
        assert!(cargo_sane("standing", 0.1, 3.0, 2.9).is_err());
        assert!(cargo_sane("straight", 11.2, 4.0, 0.0).is_ok());
        assert!(cargo_sane("hard turn", 9.0, 120.0, 0.1).is_ok());
        assert!(cargo_hull_over_ground(&[-2.12, -1.66, -2.38, -1.91]).is_err());
        assert!(cargo_hull_over_ground(&[0.35, 0.38, 0.31, 0.33]).is_ok());
        assert!(cargo_hull_over_ground(&[-0.1, 0.2, 0.0, 0.1]).is_ok());
    }

    // A boat may drop and tilt as it settles (the 360's moored boats
    // dropped up to 2.33 m, boat1) but not move level more than a few
    // centimetres, nor capsize.
    #[test]
    fn a_boat_settles_where_it_was_authored_however_far_it_drops() {
        use m2_math::glam::Vec3;
        let authored = Vec3::new(10.0, -31.713, 5.0);
        let dropped = Vec3::new(10.01, -34.045, 5.0);
        assert!(boat_settled(dropped, authored, 0.99,).is_ok());
        // Tilted 7 degrees: still fine.
        assert!(boat_settled(dropped, authored, 7f32.to_radians().cos()).is_ok());
        assert!(boat_settled(dropped, authored, 0.2).is_err());
        assert!(boat_settled(Vec3::new(10.3, -34.0, 5.0), authored, 0.99).is_err());
    }

    // The M1A2 with its turret and gun each a hundredth of its 32,000 kg
    // chassis (0x82273E48): 18 + 9 x 32000/32640 = 26.82, Xenia tank3b's
    // 26.83 (all three bodies, -0.4471 a 1/60 s step); with its records'
    // 14,132 kg it was 24.25.
    #[test]
    fn an_m1a2_falls_as_xenia_measured_with_its_hinged_parts_sized() {
        let fall = joined_tank_fall(2.0, 2.0, 32_000.0, 640.0);
        assert!((fall - XENIA_M1A2_FALL).abs() < 0.05, "{fall}");
        assert!((joined_tank_fall(2.0, 2.0, 32_000.0, 14_132.0) - 24.25).abs() < 0.05);
    }

    // A scaled tank's airborne fall by the code: 18 for all its bodies,
    // plus the tracks' 9 on its chassis shared over all its mass; 27 with
    // no turret, less with one.
    #[test]
    fn a_joined_tank_falls_at_18_plus_its_chassis_share_of_9() {
        assert!((joined_tank_fall(2.0, 2.0, 50_000.0, 0.0) - 27.0).abs() < 1e-4);
        assert!((joined_tank_fall(2.0, 2.0, 30_000.0, 10_000.0) - 24.75).abs() < 1e-3);
        assert!((joined_tank_fall(1.0, 1.0, 30_000.0, 10_000.0) - 9.0).abs() < 1e-4);
    }

    // `--drive`: it went 8 m or more, upright and whole, with her in it;
    // ploughing asks only upright and whole.
    #[test]
    fn drive_passes_only_driven_upright_whole_and_far_enough() {
        assert!(drive_verdict(Some(20.0), Some(0.99), false, false).is_ok());
        assert!(drive_verdict(Some(3.0), Some(0.99), false, false).is_err());
        assert!(drive_verdict(Some(3.0), Some(0.99), false, true).is_ok());
        assert!(drive_verdict(Some(20.0), Some(0.2), false, false).is_err());
        assert!(drive_verdict(Some(20.0), Some(0.99), true, false).is_err());
        assert!(drive_verdict(None, Some(0.99), false, false).is_err());
        assert!(drive_verdict(Some(20.0), None, false, false).is_err());
    }

    // `--traffic`: some came out, some went, none upside down.
    #[test]
    fn traffic_passes_only_when_some_go_and_none_are_upside_down() {
        assert!(traffic_verdict(4, 2, &[]).is_ok());
        assert!(traffic_verdict(0, 0, &[]).is_err());
        assert!(traffic_verdict(4, 0, &[]).is_err());
        assert!(traffic_verdict(4, 2, &["Taxi".to_owned()]).is_err());
    }

    #[test]
    fn the_cargo_check_tables_the_median_and_most_shift() {
        assert_eq!(median_and_most(&mut [0.5, 0.1, 2.0]), (0.5, 2.0));
        assert_eq!(median_and_most(&mut [0.3, 0.1]), (0.3, 0.3));
        assert_eq!(median_and_most(&mut []), (0.0, 0.0));
    }

    #[test]
    fn autoplay_retries_a_failed_contract_only_with_a_retry_save_and_not_forever() {
        assert!(retry_or_continue(true, true, 0, None));
        assert!(retry_or_continue(true, true, AUTOPLAY_RETRIES - 1, None));
        assert!(!retry_or_continue(true, true, AUTOPLAY_RETRIES, None));
        assert!(
            !retry_or_continue(false, true, 0, None),
            "no retry save: Continue"
        );
        assert!(
            !retry_or_continue(true, false, 0, None),
            "a wager's fanfare: Continue"
        );
    }

    // The owner's rule for the nightly (2026-12-26): three tries at a
    // contract may end in her death; the scripts' own cancels keep the
    // longer count, whatever her deaths before them.
    #[test]
    fn autoplay_has_three_tries_at_a_contract_when_she_dies() {
        let mut tries = DeathTries::default();
        let mut die = |c: &str, retries| {
            let deaths = Some(tries.end_one(Some(c)));
            (
                retry_or_continue(true, true, retries, deaths),
                out_of_tries(deaths),
            )
        };
        assert_eq!(die("PmcCon001", 0), (true, false));
        assert_eq!(die("PmcCon001", 1), (true, false));
        assert_eq!(die("PmcCon001", 2), (false, true), "the third is the last");
        // Another contract starts its own count.
        assert_eq!(die("PmcCon002", 2), (true, false));
        // A race's timer: up to the longer count, and never out of tries.
        for retries in 0..AUTOPLAY_RETRIES {
            assert!(retry_or_continue(true, true, retries, None));
        }
        assert!(!out_of_tries(None));
        // The longer count holds her deaths too.
        assert!(!retry_or_continue(true, true, AUTOPLAY_RETRIES, Some(1)));
        // A wager offers no Retry, but her tries at it still run out.
        assert!(!retry_or_continue(true, false, 0, Some(1)));
        assert!(!out_of_tries(Some(1)));
    }

    #[test]
    fn the_shop_key_opens_the_vendor_named_or_the_allied_nations() {
        assert_eq!(shop_vendor("Chi").0, "Chi");
        assert_eq!(shop_vendor("pmc").0, "Pmc");
        assert_eq!(shop_vendor("").0, "All");
        assert_eq!(shop_vendor("Nobody").0, "All");
    }

    #[test]
    fn autoplay_avoid_lists_the_contracts_left_on_offer() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = parse_args(&args(&["--gpu", "1", "--install", "x"])).unwrap();
        assert_eq!(o.gpu.as_deref(), Some("1"));
        // Still a plain launch: the whole game.
        assert!(o.alpha);
        assert!(parse_args(&args(&["--gpu"])).is_err());
        assert_eq!(o.traffic_log, None);
        let o = parse_args(&args(&["--traffic-log", "cars.txt"])).unwrap();
        assert_eq!(o.traffic_log, Some("cars.txt".into()));
        assert!(o.alpha, "the log plays the same game");
        let o = parse_args(&args(&["--autoplay-avoid", "OilCon020,PmcCon031"])).unwrap();
        assert_eq!(o.autoplay_avoid, ["OilCon020", "PmcCon031"]);
        assert!(parse_args(&args(&[])).unwrap().autoplay_avoid.is_empty());
    }

    #[test]
    fn the_tank_camera_log_is_off_unless_asked_and_changes_no_launch() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(
            !parse_args(&args(&["--install", "x"]))
                .unwrap()
                .tank_camera_log
        );
        // Alone it is still the whole game; it works in the window too.
        let o = parse_args(&args(&["--tank-camera-log"])).unwrap();
        assert!(o.tank_camera_log && o.alpha && o.mission);
        assert!(screenshot_only_ignored(&args(&["--tank-camera-log"])).is_empty());
        let o = parse_args(&args(&["--tank-camera-log", "--drive"])).unwrap();
        assert!(o.tank_camera_log && !o.alpha);
    }

    #[test]
    fn the_hijack_camera_log_is_off_unless_asked_and_changes_no_launch() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = parse_args(&args(&["--install", "x"])).unwrap();
        assert!(!o.hijack_camera_log);
        // Alone it is still the whole game; it works in the window too.
        let o = parse_args(&args(&["--hijack-camera-log"])).unwrap();
        assert!(o.hijack_camera_log && o.alpha && o.mission);
        assert!(!o.tank_camera_log, "neither turns the other on");
        assert!(screenshot_only_ignored(&args(&["--hijack-camera-log"])).is_empty());
        let o = parse_args(&args(&["--hijack-camera-log", "--drive"])).unwrap();
        assert!(o.hijack_camera_log && !o.alpha);
        // Beside the other logs.
        let all = ["--hijack-camera-log", "--tank-camera-log", "--traffic-log"];
        let o = parse_args(&args(&[&all[..], &["cars.txt"]].concat())).unwrap();
        assert!(o.hijack_camera_log && o.tank_camera_log && o.alpha);
        assert_eq!(o.traffic_log, Some("cars.txt".into()));
        let o = parse_args(&args(&["--tank-camera-log"])).unwrap();
        assert!(!o.hijack_camera_log);
        assert!(include_str!("usage.txt").contains("\n  --hijack-camera-log "));
    }

    #[test]
    fn the_tank_camera_and_traffic_logs_can_be_asked_for_together() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = parse_args(&args(&["--tank-camera-log", "--traffic-log", "cars.txt"])).unwrap();
        assert!(o.tank_camera_log);
        assert_eq!(o.traffic_log, Some("cars.txt".into()));
        assert!(o.alpha && o.mission, "still the whole game");
        // Neither turns the other on.
        let o = parse_args(&args(&["--traffic-log", "cars.txt"])).unwrap();
        assert!(!o.tank_camera_log);
        let o = parse_args(&args(&["--tank-camera-log"])).unwrap();
        assert_eq!(o.traffic_log, None);
    }

    #[test]
    fn the_flicker_check_is_an_offscreen_flag() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(
            parse_args(&args(&["--flicker-check"]))
                .unwrap()
                .flicker_check
        );
        assert_eq!(
            screenshot_only_ignored(&args(&["--flicker-check"])),
            ["--flicker-check"]
        );
    }

    #[test]
    fn mission_shots_are_seconds_of_play() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = parse_args(&args(&["--mission-shots", "12.5,5, 30"])).unwrap();
        assert_eq!(o.mission_shots, [5.0, 12.5, 30.0]);
        assert!(parse_args(&args(&["--mission-shots", "5,x"])).is_err());
        assert_eq!(
            screenshot_only_ignored(&args(&["--mission", "--mission-shots", "5"])),
            ["--mission-shots"]
        );
    }

    #[test]
    fn record_takes_a_stretch_of_play_frame_by_frame() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = parse_args(&args(&["--record", "10, 12"])).unwrap();
        let r = o.record.unwrap();
        assert_eq!((r.from, r.to, r.fps), (10.0, 12.0, 30.0));
        // Both ends included: 2 s at 30 fps.
        assert_eq!(r.frames(), 61);
        assert_eq!(r.due(9.99), 0);
        assert_eq!(r.due(10.0), 1);
        // One 60 Hz tick past the start: still the first frame only.
        assert_eq!(r.due(10.0 + 1.0 / 60.0), 1);
        assert_eq!(r.due(10.0 + 2.0 / 60.0), 2);
        assert_eq!(r.due(12.0), 61);
        assert_eq!(r.due(500.0), 61);
        // 60 fps on the 60 Hz tick: one frame each tick.
        let r = Record::parse("0,1,60").unwrap();
        assert_eq!(r.frames(), 61);
        for k in 0..=60u32 {
            assert_eq!(r.due(k as f32 / 60.0), k + 1);
        }
        for bad in ["5", "5,x", "12,10", "-1,2", "0,2,0", "0,2,500", "1,2,3,4"] {
            assert!(Record::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(
            screenshot_only_ignored(&args(&["--mission", "--record", "0,1"])),
            ["--record"]
        );
    }

    #[test]
    fn the_pipelines_check_passes_only_when_the_first_frame_made_some() {
        // No frame drawn: FAIL.
        assert!(!PipelineFrames::default().verdict().0);
        // The first frame made none (a warm cache would): FAIL, even if a
        // later frame made some.
        let mut f = PipelineFrames::default();
        f.note(0, 0.0);
        f.note(3, 40.0);
        let (ok, line) = f.verdict();
        assert!(!ok);
        assert!(line.starts_with("FAIL the first frame made none"), "{line}");
        // The first frame made some: PASS, and the costliest frame named.
        let mut f = PipelineFrames::default();
        f.note(12, 3400.0);
        f.note(0, 0.0);
        f.note(2, 4000.0);
        let (ok, line) = f.verdict();
        assert!(ok);
        assert_eq!(
            line,
            "PASS the first frame made +12 in 3400 ms; 3 frames, 2 made pipelines, the most +2 in 4000 ms"
        );
    }

    #[test]
    fn the_pipelines_check_is_read_offscreen_only() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(
            parse_args(&args(&["--pipelines-check"]))
                .unwrap()
                .pipelines_check
        );
        assert_eq!(
            screenshot_only_ignored(&args(&["--mission", "--pipelines-check"])),
            ["--pipelines-check"]
        );
    }

    #[test]
    fn screenshot_only_options_are_named_when_windowed() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let windowed = args(&[
            "--mission",
            "--movies",
            "--autoplay",
            "--contracts",
            "1",
            "--mission-seconds",
            "300",
            "--autoplay",
            "--hijack",
        ]);
        assert_eq!(
            screenshot_only_ignored(&windowed),
            [
                "--movies",
                "--autoplay",
                "--contracts",
                "--mission-seconds",
                "--hijack"
            ]
        );
        let mut offscreen = windowed.clone();
        offscreen.extend(args(&["--screenshot", "out.ppm"]));
        assert!(screenshot_only_ignored(&offscreen).is_empty());
        assert!(screenshot_only_ignored(&args(&["--mission", "--hijack-crew", "x"])).is_empty());
        // The offscreen sound is the offscreen run's alone.
        assert_eq!(screenshot_only_ignored(&args(&["--sound"])), ["--sound"]);
        let o = parse_args(&args(&["--mission", "--screenshot", "o.ppm", "--sound"])).unwrap();
        assert!(o.sound);
        // A pad taken to play, window or not.
        assert!(!o.pad);
        assert!(parse_args(&args(&["--pad"])).unwrap().pad);
        assert!(screenshot_only_ignored(&args(&["--pad"])).is_empty());
    }

    #[test]
    fn the_silent_mixer_runs_its_voices_out() {
        let mut audio = sound::GameAudio::silent(None);
        let tone = m2_engine::SoundBuffer {
            hash: 1,
            channels: 1,
            rate: 48_000,
            samples: vec![1000; 4800].into(),
        };
        let voice = audio.out.with(|m| m.play(m2_engine::Play::flat(tone)));
        assert!(audio.out.with(|m| m.is_playing(voice)));
        // 0.1 s of sound: gone after a little more than that.
        audio.run_silent(0.06);
        assert!(audio.out.with(|m| m.is_playing(voice)));
        audio.run_silent(0.06);
        assert!(!audio.out.with(|m| m.is_playing(voice)));
    }

    /// What `--sound`'s mixing costs a nightly run
    /// (docs/nightly-autoplay.md): 300 s of play in ticks of 1/60 s, told
    /// for the 1500 s a run plays at most, at several counts of sounds at
    /// once, 64 the most the mixer plays ([`m2_engine::audio::WAVES`]).
    #[test]
    #[ignore = "a measurement: run it in release with --nocapture"]
    fn what_mixing_a_nightly_runs_sound_costs() {
        use m2_math::glam::Vec3;
        for (voices, reverb) in [(0, false), (8, true), (24, true), (64, true)] {
            let mut audio = sound::GameAudio::silent(None);
            audio.out.with(|m| {
                if reverb {
                    m.set_reverb(Some(
                        m2_engine::reverb::ReverbPreset::city_light_reflections(),
                    ));
                }
                for i in 0..voices {
                    let samples: Vec<i16> = (0..88_200u32)
                        .map(|s| (s.wrapping_mul(7919 + i) % 2000) as i16 - 1000)
                        .collect();
                    let sound = m2_engine::SoundBuffer {
                        hash: i,
                        channels: 2,
                        rate: 44_100,
                        samples: samples.into(),
                    };
                    m.play(m2_engine::Play {
                        looping: true,
                        gain: 0.05,
                        ..m2_engine::Play::at(sound, Vec3::new(1.0 + i as f32 * 0.1, 0.0, 0.0))
                    });
                }
            });
            let tick = TICK.as_secs_f32();
            let ticks = (300.0 / tick).round() as u32;
            let since = Instant::now();
            for _ in 0..ticks {
                audio.run_silent(tick);
            }
            let took = since.elapsed().as_secs_f64();
            let still = audio.out.with(|m| m.voice_count());
            println!(
                "{voices} sounds ({still} at the end), reverb {reverb}: {:.1} s for 1500 s of play, {:.3} ms a tick",
                took * 5.0,
                took * 1000.0 / f64::from(ticks)
            );
        }
    }

    #[test]
    fn four_by_three_keeps_its_shape_on_any_window() {
        let mut w = config::WindowConfig::default();
        assert_eq!(view_aspect(&w, 1920, 1080), 1920.0 / 1080.0);
        w.wide = false;
        assert_eq!(view_aspect(&w, 1920, 1080), 4.0 / 3.0);
    }

    #[test]
    fn starting_again_drops_what_the_launch_asked_once() {
        let launch = Once {
            load: Some(save::SaveGame::of(Hero::Chris)),
            start: Some(flow::Start::NewGame),
            start_save: None,
            load_at: Some(30.0),
            pause_at: Some(5.0),
            to_front_end: false,
        };
        // Quit: the front end without the boot movies, nothing loaded.
        let mut once = launch.clone();
        once.again(&Again::FrontEnd, true);
        assert!(once.to_front_end);
        assert!(once.load.is_none() && once.start.is_none() && once.start_save.is_none());
        assert!(once.load_at.is_none() && once.pause_at.is_none());
        // A save loaded in play: through the front end, as its Load Game.
        let path = std::path::PathBuf::from("no such save.toml");
        let mut once = launch.clone();
        once.again(&Again::Save(path.clone()), true);
        assert!(once.to_front_end && once.load.is_none());
        assert_eq!(once.start_save, Some(path.clone()));
        // Without the front end the scripts start with the save itself;
        // one that can't be read starts play afresh.
        let mut once = launch;
        once.again(&Again::Save(path), false);
        assert!(!once.to_front_end && once.start_save.is_none() && once.load.is_none());
    }

    #[test]
    fn a_stutter_logs_and_a_steady_slow_frame_rate_does_not() {
        let mut h = Hitches::default();
        // A steady 17 frames a second (#1759's city), once it is usual.
        assert!(h.note(59.0).is_some(), "nothing was usual yet");
        assert!((0..100).all(|_| h.note(59.0).is_none()));
        let usual = h.note(95.0).expect("half as long again");
        assert!((usual - 59.0).abs() < 0.1, "{usual}");
        // A quick game's stutter under the limit is let be; one past 100 ms
        // always logs.
        let mut h = Hitches::default();
        assert!((0..100).all(|_| h.note(8.0).is_none()));
        assert!(h.note(40.0).is_none());
        assert!(h.note(60.0).is_some());
        let mut h = Hitches::default();
        assert!((0..100).all(|_| h.note(110.0).is_some()));
    }

    #[test]
    fn a_hitch_s_untimed_rest_leaves_out_what_is_within_other_spans() {
        let ms = Duration::from_millis;
        let spent = [
            ("ticks", ms(60)),
            ("strike: harm", ms(50)),
            ("present", ms(20)),
            ("present: window wait", ms(15)),
        ];
        assert!((untimed(100.0, &spent) - 20.0).abs() < 1e-3);
        assert_eq!(untimed(70.0, &spent), 0.0);
    }

    #[test]
    fn the_logs_name_the_gpu_s_slowest_frame_and_the_vehicles() {
        let mut g = m2_render::gpu::timer::GpuTimes {
            frames: 2,
            stages: [4.0, 40.0, 2.0, 0.0, 10.0],
            ..Default::default()
        };
        g.keep_slowest([3.0, 30.0, 1.0, 0.0, 5.0]);
        let line = gpu_line(&g);
        assert!(line.starts_with(
            "ms a frame 28.00 over 2 frames (shadows 2.00, world 20.00, water 1.00, glows 0.00, \
             post 5.00), slowest 39.00 (shadows 3.00, world 30.00,"
        ));
        assert_eq!(
            vehicle_line(&[], (12, 16)),
            "0 vehicles (0 in the world, 0 wrecked, road traffic 12 of 16 wanted)"
        );
    }

    /// The empty slots counted as vehicles, so the bot's log said 101
    /// where 31 were left (PmcCon001, 2026-12-27).
    #[test]
    fn the_log_counts_vehicles_not_empty_slots_and_by_kind() {
        use crate::scene::tests::parked;
        let made = m2_game::api::FIRST_SPAWNED + 1;
        let mut wreck = parked(Some(0x20), None);
        wreck.wrecked = true;
        let mut gone = parked(Some(0x21), Some(0x21));
        gone.leave();
        let all = [
            parked(None, Some(made)),
            parked(Some(0x10), Some(0x10)),
            wreck,
            parked(Some(crate::roads::BASE), None),
            parked(Some(crate::pursuers::FIRST_ENTITY), None),
            gone,
        ];
        assert_eq!(vehicles_there(&all), 5);
        assert!(vehicle_line(&all, (1, 2)).starts_with("5 vehicles (0 in the world, 1 wrecked"));
        assert_eq!(
            vehicle_kinds(&all),
            "vehicles by kind: the scripts' own 1 (0 placed, 0 wrecked), \
             the layers', the scripts' now 1 (0 placed, 0 wrecked), \
             the layers' and their spawners' 1 (0 placed, 1 wrecked), \
             road traffic 1 (0 placed, 0 wrecked), \
             sent by a pursuit 1 (0 placed, 0 wrecked); empty slots 1"
        );
    }

    #[test]
    fn pace_logs_each_span_with_its_slowest_frame() {
        let mut pace = Pace::default();
        let t0 = Instant::now();
        assert!(pace.frame(t0, (1280, 720)).is_none());
        let mut t = t0;
        let mut line = None;
        // 16 ms frames, one of 80 ms, until the span is over.
        for k in 0.. {
            t += Duration::from_millis(if k == 10 { 80 } else { 16 });
            line = pace.frame(t, (1280, 720)).map(|(l, _)| l);
            if line.is_some() {
                break;
            }
        }
        let line = line.unwrap();
        assert!(line.starts_with("pace: 6"), "{line}");
        assert!(
            line.contains("slowest frame 80 ms, 1 over 50 ms, 1280x720"),
            "{line}"
        );
        // The next span starts clean.
        t += Duration::from_millis(16);
        assert!(pace.frame(t, (1280, 720)).is_none());
        assert_eq!((pace.frames, pace.slow), (1, 0));
    }
}

/// `--gravity-check`: the world's gravity, measured in fresh physics
/// worlds of the Beta's own (`m2_engine::Physics`), against the 360's
/// 9.0 m/s^2 ([`m2_engine::physics::WORLD_GRAVITY`]): a block dropped
/// 20 m, the vehicle she is in driven off a 10 m ledge, and a parked boat
/// (if one is near) left to settle on still water. Prints a line each and
/// PASS or FAIL.
/// The 360's bail-out at 18 m/s, as the Xenia capture of a car exit has
/// it (knockdown-time.md, the per-frame read): no knockdown and no
/// damage; put 0.5 m over the car's origin, she plays `Jump`
/// (0x6FBE1165) for 0.44 s, then `JumpLandStationary` (0xC9592BE4) for
/// 0.49 s, then stands.
const DITCH_SPEED: f32 = 18.0;
const DITCH_JUMP: (u32, f32) = (0x6fbe_1165, 0.44);
const DITCH_LAND: (u32, f32) = (0xc959_2be4, 0.49);
/// How far off Xenia's times an action may run, seconds (two frames at
/// 30 fps, and the capture's own frame).
const DITCH_SLACK: f32 = 0.1;

/// `--ditch-check`: her car, on the ground where she got in, set going at
/// [`DITCH_SPEED`] along its heading; the use key pressed as a player
/// presses it (the game's own exit path); then 3 s on foot, logging each
/// action she plays and for how long, her root's highest rise over where
/// she stood, her health and any knockdown. Prints `ditch-check:` lines
/// and PASS or FAIL against Xenia's [`DITCH_JUMP`] and [`DITCH_LAND`].
fn ditch_check(game: &mut Game, tick: f32) {
    use m2_math::glam::Vec3;
    let verdict = |ok: bool| if ok { "PASS" } else { "FAIL" };
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("ditch-check: FAIL not in a vehicle");
        return;
    };
    let label = game.scene.vehicles[i].spec.label.clone();
    let Some(world) = game.scene.world.as_mut() else {
        eprintln!("ditch-check: FAIL no world");
        return;
    };
    let Some(id) = game.scene.vehicles[i].id else {
        eprintln!("ditch-check: FAIL the {label} has no body");
        return;
    };
    let Some(at) = world.physics.vehicle_transform(id) else {
        eprintln!("ditch-check: FAIL the {label} has no place");
        return;
    };
    let ahead = at
        .transform_vector3(Vec3::Z)
        .with_y(0.0)
        .normalize_or(Vec3::Z);
    world.physics.set_vehicle_velocity(id, ahead * DITCH_SPEED);
    let hp = game.combat.hp;
    let mut input = input::Input::default();
    input.button(input::Action::Use, true);
    // From the tick she gets out on: the press, the release, then 3 s.
    let mut actions: Vec<(u32, f32)> = Vec::new();
    let mut rise = 0.0f32;
    let mut knocked = false;
    let mut base = None;
    let mut sample = |game: &Game| {
        let Some(p) = game.scene.player.as_ref() else {
            return;
        };
        if p.driving.is_some() {
            return;
        }
        let y0 = *base.get_or_insert(p.character.position.y);
        knocked |= p.down || p.ragdoll.is_some();
        rise = rise.max(p.character.position.y - y0);
        let a = p
            .model
            .as_ref()
            .and_then(|(_, r)| r.animator.action())
            .unwrap_or(0);
        match actions.last_mut() {
            Some((last, d)) if *last == a => *d += tick,
            _ => actions.push((a, tick)),
        }
    };
    game.tick(&mut input, &config::CameraConfig::default(), false, tick);
    sample(game);
    let mut input = input::Input::default();
    input.button(input::Action::Use, false);
    game.tick(&mut input, &config::CameraConfig::default(), false, tick);
    sample(game);
    let on_foot = game
        .scene
        .player
        .as_ref()
        .is_some_and(|p| p.driving.is_none());
    let mut t = 0.0;
    while t < 3.0 {
        game.step(Intent::default(), tick);
        t += tick;
        sample(game);
    }
    let line: Vec<String> = actions
        .iter()
        .map(|(a, d)| format!("{a:08x} {d:.2} s"))
        .collect();
    eprintln!(
        "ditch-check: out of the {label} at {DITCH_SPEED} m/s: on foot {on_foot}; actions {}",
        line.join(", ")
    );
    let find = |want: u32| actions.iter().position(|&(a, _)| a == want);
    let (jump, land) = (find(DITCH_JUMP.0), find(DITCH_LAND.0));
    let near =
        |k: Option<usize>, want: f32| k.is_some_and(|k| (actions[k].1 - want).abs() <= DITCH_SLACK);
    let ok_order = matches!((jump, land), (Some(j), Some(l)) if j < l);
    let ok = on_foot && ok_order && near(jump, DITCH_JUMP.1) && near(land, DITCH_LAND.1);
    eprintln!(
        "ditch-check: Jump {:.2} s (Xenia {}), JumpLandStationary {:.2} s (Xenia {}), in that order: {}",
        jump.map_or(0.0, |k| actions[k].1),
        DITCH_JUMP.1,
        land.map_or(0.0, |k| actions[k].1),
        DITCH_LAND.1,
        verdict(ok)
    );
    let ok2 = !knocked && game.combat.hp >= hp;
    eprintln!(
        "ditch-check: root rose {rise:.2} m over where she was put (Xenia 0.05 at 30 Hz), health {hp:.0} -> {:.0}, knocked down {knocked}: {}",
        game.combat.hp,
        verdict(ok2)
    );
    eprintln!("ditch-check: {}", verdict(ok && ok2));
}

/// How near `--vehicle-gravity-check` asks a scaled tank's airborne fall
/// to come to [`joined_tank_fall`]'s, m/s².
const SCALED_TANK_SLACK: f32 = 0.5;

/// The M1A2's airborne fall in Xenia tank3b, m/s²: all three of its bodies
/// (chassis, turret, gun) -0.4471 m/s a 1/60 s step.
const XENIA_M1A2_FALL: f32 = 26.83;

/// A scaled tank's airborne fall, m/s², by the 360 code (measured: Xenia
/// tank3b's M1A2, [`XENIA_M1A2_FALL`], with its turret and gun sized as
/// the code sizes them, `Physics`' `hinge_body`): every one of its object's moving bodies,
/// chassis, turret and gun, is pulled at `scale` x the world's 9.0 by
/// its gravity action (0x821831B0 gives each one, 0x82180778); and every
/// step, with no gate on being airborne, `_TankPhysics`' step
/// (0x821A49E8) calls 0x821A4F10, which counts its six track points in
/// contact (bytes +0x80 .. +0x300 of the tracks, stride 0x80) and pulls
/// the **chassis** (its own mass, 0x8262C120 of the body at +0x18) down
/// by (GravityFactor - 1) x (6 - those) x mass x 1.5 (0x820D2F6C) through
/// its motion (vfunc +0x58 with the step's dt, taken as a force over it:
/// unverified). The turret and gun ride on the chassis by their hinges,
/// so the whole takes the chassis's pull over all its mass: `scale x 9 +
/// (GravityFactor - 1) x 6 x 1.5 x chassis / (chassis + turret and
/// gun)`. For the M1A2 (scale 2, factor 2): 18 + 9 x its chassis share.
fn joined_tank_fall(scale: f32, gravity_factor: f32, chassis: f32, others: f32) -> f32 {
    let share = chassis / (chassis + others).max(1e-3);
    m2_engine::physics::WORLD_GRAVITY * scale + (gravity_factor - 1.0) * 6.0 * 1.5 * share
}

/// `--vehicle-gravity-check` (it turns on `--drive`): a tank whose
/// template carries a `PhysicsPropertyGravityScaler` of 2 (one whose label
/// holds `--vehicle`'s name first, an M1A2 asked), from those loaded, or,
/// with none, the island's tanks parked for it and waited for (up to
/// 90 s). Its spec, alone in an empty physics world 500 m up, is let fall
/// 0.5 s; its fall (m/s², from its speed) is logged beside the world's
/// gravity times its scale. Nothing is seated: q771 (ace782f1, ffe269f7)
/// asked her into an M1A2 and got `drive: no vehicle to get in`, and no
/// verdict. `PASS` when it falls within [`SCALED_TANK_SLACK`] of [`joined_tank_fall`]; else `FAIL`
/// with why, no scaled tank among them included.
fn vehicle_gravity_check(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    tick: f32,
    want: Option<&str>,
) -> anyhow::Result<()> {
    use m2_engine::Physics;
    use m2_engine::physics::{WORLD_GRAVITY, vehicle_gravity_scale};
    use m2_math::glam::{Quat, Vec3};
    const DT: f32 = 1.0 / 60.0;
    let pick = |game: &Game| -> Option<usize> {
        let scaled = |v: &crate::scene::ParkedVehicle| v.spec.tuning.gravity_scale == Some(2.0);
        let named = |v: &crate::scene::ParkedVehicle| {
            want.is_some_and(|w| v.spec.label.to_ascii_lowercase().contains(w))
        };
        let vs = &game.scene.vehicles;
        (0..vs.len())
            .find(|&i| scaled(&vs[i]) && named(&vs[i]))
            .or_else(|| (0..vs.len()).find(|&i| scaled(&vs[i])))
    };
    if pick(game).is_none() {
        let tanks: Vec<m2_engine::CatalogueEntry> = game
            .scene
            .catalogue
            .as_ref()
            .map(|c| {
                let mut t: Vec<_> = c
                    .vehicles
                    .iter()
                    .filter(|e| e.kind == "tank")
                    .cloned()
                    .collect();
                // The asked one first.
                t.sort_by_key(|e| !want.is_some_and(|w| e.label.to_ascii_lowercase().contains(w)));
                t
            })
            .unwrap_or_default();
        eprintln!(
            "vehicle-gravity-check: no scaled tank loaded; parking the island's {} tanks",
            tanks.len()
        );
        if !tanks.is_empty() {
            game.park_more(tanks);
            let waited = Instant::now();
            while pick(game).is_none() && waited.elapsed() < Duration::from_secs(90) {
                game.step(Intent::default(), tick);
                render(backend, game, fov, aspect, None)?;
            }
        }
    }
    let Some(i) = pick(game) else {
        let loaded: Vec<String> = game
            .scene
            .vehicles
            .iter()
            .map(|v| format!("{} {:?}", v.spec.label, v.spec.tuning.gravity_scale))
            .collect();
        eprintln!(
            "vehicle-gravity-check: FAIL no tank with a gravity scale of 2 loaded or parked in 90 s (loaded: {})",
            loaded.join(", ")
        );
        return Ok(());
    };
    let spec = &game.scene.vehicles[i].spec;
    let scale = spec.tuning.gravity_scale;
    let mut p = Physics::new();
    let id = p.add_vehicle_turned(spec, Vec3::new(0.0, 500.0, 0.0), Quat::IDENTITY);
    let steps = 30;
    for _ in 0..steps {
        p.step(DT);
    }
    let fall = -p.vehicle_velocity(id).y / (steps as f32 * DT);
    // Each term that pulls a chassis down in the air, as the port has
    // them (log only): the world's gravity times its scale (the gravity
    // action, 0x82180778); a tracked vehicle's pull on each track point
    // off the ground, (GravityFactor - 1) x 1.5 m/s² a point
    // (`drive_tracks`, 0x821A4F10); a car's GravityFactor pull
    // (x GRAVITY_360) applies only with most wheels down, so none here.
    let points = spec.wheels.len();
    let track = spec.tuning.tank.map(|t| {
        (
            t.gravity_factor,
            (t.gravity_factor - 1.0) * points as f32 * 1.5,
        )
    });
    let car = spec.tuning.springs.map(|s| s.gravity_factor);
    eprintln!(
        "vehicle-gravity-check: terms: world {WORLD_GRAVITY} x scale {} = {:.2}; tracks {} ({points} points off the ground, GravityFactor {:?}) = {:.2}; car GravityFactor {car:?} (wheels down only: 0 in the air); sum {:.2}, measured {fall:.2}",
        vehicle_gravity_scale(scale),
        WORLD_GRAVITY * vehicle_gravity_scale(scale),
        if track.is_some() { "pull" } else { "none" },
        track.map(|t| t.0),
        track.map_or(0.0, |t| t.1),
        WORLD_GRAVITY * vehicle_gravity_scale(scale) + track.map_or(0.0, |t| t.1),
    );
    let (chassis, others) = p.vehicle_body_masses(id).unwrap_or((spec.mass, 0.0));
    let gravity_factor = spec.tuning.tank.map_or(1.0, |t| t.gravity_factor);
    let want_fall = joined_tank_fall(
        vehicle_gravity_scale(scale),
        gravity_factor,
        chassis,
        others,
    );
    let slack = SCALED_TANK_SLACK;
    eprintln!(
        "vehicle-gravity-check: bodies: chassis {chassis:.0} kg, turret and gun {others:.0} kg; GravityFactor {gravity_factor}; the 360's joined fall {want_fall:.2}"
    );
    eprintln!(
        "vehicle-gravity-check: the {} (scale {scale:?}) falls at {fall:.2} m/s/s in the air; the world's {WORLD_GRAVITY} x {} = {:.2}; a scaled tank's {want_fall} with its six track points' pull (code-derived, not yet measured)",
        spec.label,
        vehicle_gravity_scale(scale),
        WORLD_GRAVITY * vehicle_gravity_scale(scale)
    );
    // The M1A2 against Xenia's own measure too (tank3b).
    let m1a2 = spec.label.starts_with("M1A2");
    if m1a2 {
        eprintln!(
            "vehicle-gravity-check: Xenia tank3b's M1A2 fell at {XENIA_M1A2_FALL} (all three bodies); this one {fall:.2}"
        );
    }
    let xenia_ok = !m1a2 || (fall - XENIA_M1A2_FALL).abs() <= slack;
    if (fall - want_fall).abs() <= slack && xenia_ok {
        eprintln!("vehicle-gravity-check: PASS");
    } else if !xenia_ok {
        eprintln!(
            "vehicle-gravity-check: FAIL it falls at {fall:.2}, not Xenia's {XENIA_M1A2_FALL} +- {slack}"
        );
    } else {
        eprintln!("vehicle-gravity-check: FAIL it falls at {fall:.2}, not {want_fall} +- {slack}");
    }
    Ok(())
}

/// `--toss-check crash|exit`, against the 360's toss (0x822A2B60,
/// 0x8218A138) and Xenia's runs (knockdown-time.md).
///
/// - `crash`: a wall stood 15 m ahead of her vehicle, which is set going
///   at 20 m/s into it. On a seat with a `TossSpeedChange` (a bike: the
///   Chopper's 15) she is thrown off on the update it lurches past it,
///   knocked down, and up again within 4 s, losing no health (Xenia:
///   |dv| 18.34 and 21.08 m/s, limp 1.70 and 2.44 s, get-up 0.95 s,
///   health 100 -> 100). On a seat without one (a car) she stays in
///   (Xenia: a Phoenix at |dv| 28.58 m/s).
/// - `exit`: her vehicle at a steady 17.5 m/s and the use key pressed:
///   a ditch, not a toss, and no knockdown (Xenia: the Chopper at 17.5).
///
/// Prints `toss-check:` lines and PASS or FAIL.
fn toss_check(game: &mut Game, tick: f32, mode: &str) {
    use m2_engine::{CollisionShape, StaticKey};
    use m2_math::glam::{Quat, Vec3};
    let verdict = |ok: bool| if ok { "PASS" } else { "FAIL" };
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        println!("toss-check: FAIL not in a vehicle");
        return;
    };
    let label = game.scene.vehicles[i].spec.label.clone();
    let toss = game.scene.vehicles[i]
        .spec
        .seating
        .as_deref()
        .and_then(|s| s.driver().map(|d| s.seats[d].toss_speed))
        .unwrap_or(-1.0);
    let Some(id) = game.scene.vehicles[i].id else {
        println!("toss-check: FAIL the {label} has no body");
        return;
    };
    let Some(world) = game.scene.world.as_mut() else {
        println!("toss-check: FAIL no world");
        return;
    };
    let Some(at) = world.physics.vehicle_transform(id) else {
        println!("toss-check: FAIL the {label} has no place");
        return;
    };
    let ahead = at
        .transform_vector3(Vec3::Z)
        .with_y(0.0)
        .normalize_or(Vec3::Z);
    // Run on a floor of the check's own, high over the island: from where
    // she was parked the run-up can meet anything (a bus ahead of the
    // nearest car launched it over the wall, into a lake it then sank in).
    let origin = at.transform_point3(Vec3::ZERO) + Vec3::Y * 300.0;
    let facing = Quat::from_rotation_y(ahead.x.atan2(ahead.z));
    world.physics.add_static(
        StaticKey::Cell(0xffff_fff1),
        &CollisionShape::cuboid(Vec3::new(30.0, 1.0, 500.0)),
        origin + ahead * 450.0 - Vec3::Y,
        facing,
    );
    world
        .physics
        .place_vehicle(id, origin + Vec3::Y * 0.5, facing);
    for _ in 0..(2.0 / tick) as u32 {
        game.step(Intent::default(), tick);
    }
    let Some(world) = game.scene.world.as_mut() else {
        println!("toss-check: FAIL no world");
        return;
    };
    let Some(at) = world.physics.vehicle_transform(id) else {
        println!("toss-check: FAIL the {label} has no place");
        return;
    };
    let origin = at.transform_point3(Vec3::ZERO);
    let hp = game.combat.hp;
    let has_toss = toss > 0.0;
    // How far its nose is ahead of its middle: the wall stands that much
    // further, or a long car meets it while still held at speed.
    let nose = game.scene.vehicles[i].model.bounds.1.z.max(0.0);
    let wall_at = 16.0 + nose;
    match mode {
        "crash" => {
            let wall = CollisionShape::cuboid(Vec3::new(15.0, 4.0, 1.0));
            world.physics.add_static(
                StaticKey::Cell(0xffff_fff0),
                &wall,
                origin + ahead * wall_at + Vec3::Y * 3.0,
                facing,
            );
            world.physics.set_vehicle_velocity(id, ahead * 20.0);
            let (mut thrown, mut knocked, mut up, mut most) = (None, None, None, 0.0f32);
            // After the toss: her body's (its root's) height over the bike
            // and gap to it, against Xenia's (knockdown-time.md): thrown
            // 2.6-2.8 m over the bike, out to about 4.8 m at +1.0 s, the
            // gap never back under about 3 m while limp.
            let (mut top, mut far, mut far_at, mut near_after) =
                (f32::MIN, 0.0f32, 0.0f32, f32::MAX);
            let mut trace: Vec<String> = Vec::new();
            let mut last_root: Option<Vec3> = None;
            let mut t = 0.0;
            while t < 20.0 && up.is_none() {
                // The run-up: held at 20 m/s along her heading each update
                // until its middle is 13 m along (the bike's drag would bleed
                // it off in the 16 m), then let go the last 2 m to the wall's
                // face so the crash's drop counts as the jolt; the toss is
                // the head-on crash.
                if thrown.is_none()
                    && let Some(w) = game.scene.world.as_mut()
                {
                    let along = w.physics.vehicle_transform(id).map_or(0.0, |m| {
                        (m.transform_point3(Vec3::ZERO) - origin).dot(ahead)
                    });
                    if along < 13.0 {
                        let v = w.physics.vehicle_velocity(id);
                        w.physics
                            .hold_vehicle_velocity(id, ahead * 20.0 + Vec3::Y * v.y);
                    }
                }
                if let Some(w) = game.scene.world.as_ref() {
                    most = most.max(w.physics.vehicle_jolt(id));
                    if thrown.is_none() && ((t * 4.0f32).round() - t * 4.0).abs() < tick * 2.0 {
                        let p = w
                            .physics
                            .vehicle_transform(id)
                            .map_or(Vec3::ZERO, |m| m.transform_point3(Vec3::ZERO));
                        println!(
                            "toss-check: before: {t:.2} s: the {label} {:.2} m along, {:.2} m/s, held {}, wall at {wall_at:.1}",
                            (p - origin).dot(ahead),
                            w.physics.vehicle_velocity(id).length(),
                            w.physics.vehicle_held(id)
                        );
                    }
                }
                game.step(
                    Intent {
                        movement: m2_math::glam::Vec2::new(0.0, 1.0),
                        ..Intent::default()
                    },
                    tick,
                );
                t += tick;
                let out = game
                    .scene
                    .player
                    .as_ref()
                    .is_some_and(|p| p.driving.is_none());
                if out && thrown.is_none() {
                    thrown = Some(t);
                }
                if game.combat.knocked.is_some() && knocked.is_none() {
                    knocked = Some(t);
                }
                if knocked.is_some() && game.combat.knocked.is_none() && up.is_none() {
                    up = Some(t);
                }
                if let (Some(t0), Some(w), Some(p)) = (
                    thrown,
                    game.scene.world.as_ref(),
                    game.scene.player.as_ref(),
                ) {
                    let her = p
                        .ragdoll
                        .and_then(|r| w.physics.ragdoll_nodes(r))
                        .and_then(|n| n.first().map(|m| m.w_axis.truncate()))
                        .unwrap_or(p.character.position);
                    let speed = p
                        .ragdoll
                        .and_then(|r| w.physics.ragdoll_speed(r))
                        .unwrap_or(0.0);
                    if let Some(bike) = w.physics.vehicle_transform(id) {
                        let b = bike.transform_point3(Vec3::ZERO);
                        let gap = (her - b).with_y(0.0).length();
                        let dt = t - t0;
                        top = top.max(her.y - b.y);
                        if gap > far {
                            far = gap;
                            far_at = dt;
                        }
                        if dt > 1.0 && knocked.is_some() && up.is_none() {
                            near_after = near_after.min(gap);
                        }
                        if trace.len() < 400 && ((dt * 10.0).round() - dt * 10.0).abs() < tick * 5.0
                        {
                            let limbs = p
                                .ragdoll
                                .map(|r| w.physics.ragdoll_limb_speeds(r))
                                .unwrap_or_default();
                            let moved_from = last_root.replace(her);
                            let moving: Vec<String> = limbs
                                .iter()
                                .filter(|l| l.1 >= 0.2)
                                .map(|l| format!("{}:{:.2}{}", l.0, l.1, l.2))
                                .collect();
                            trace.push(format!(
                                "toss-check: +{dt:.1} s: her root {:.2} m over the bike, gap {gap:.2} m, body speed {speed:.2} m/s, root moved {:.2} m in 0.1 s; limbs over 0.2 m/s (index:speed, touching v vehicle s itself g ground); bike {:.2} m/s [{}] of {}",
                                her.y - b.y,
                                moved_from.map_or(0.0, |q: Vec3| q.distance(her)),
                                w.physics.vehicle_velocity(id).length(),
                                moving.join(" "),
                                limbs.len()
                            ));
                        }
                    }
                }
            }
            println!(
                "toss-check: the {label} (TossSpeedChange {toss}) into a wall at 20 m/s: \
                 most |dv| in an update {most:.1} m/s; thrown at {thrown:?} s, knocked down at \
                 {knocked:?} s, up at {up:?} s; health {hp:.0} -> {:.0}",
                game.combat.hp
            );
            for l in &trace {
                println!("{l}");
            }
            if thrown.is_some() {
                println!(
                    "toss-check: after the toss: highest {top:.2} m over the bike (Xenia 2.6-2.8), \
                     farthest {far:.2} m at +{far_at:.1} s (Xenia ~4.8 m at +1.0 s), nearest while \
                     limp after +1 s {near_after:.2} m (Xenia no closer than ~3 m)"
                );
            }
            // The throw, against Xenia's (knockdown-time.md): at least 2 m
            // over the bike, out at least 3.5 m, no nearer than 2.5 m while
            // limp after +1 s.
            // The launch, from the code (0x82428658): out min(L, 15), up
            // 0.4 of it. The run-out against a flat wall is for the record.
            let last = game.scene.player.as_ref().and_then(|p| p.last_toss);
            let thrown_far = last.is_some_and(|(carried, launch)| {
                let level = carried.with_y(0.0).length();
                let out = launch.with_y(0.0).length();
                println!(
                    "toss-check: launch: level {level:.2} m/s before the jolt -> out {out:.2} m/s, up {:.2} m/s",
                    launch.y
                );
                (out - level.min(15.0)).abs() < 0.05 && (launch.y - 0.4 * out).abs() < 0.05
            });
            if has_toss {
                println!(
                    "toss-check: the launch (out min(L, 15), up 0.4 of it; 0x82428658): {}",
                    verdict(thrown_far)
                );
            }
            // A run that never met the wall says nothing of either rule.
            let hit = most > 5.0;
            let ok = if !hit {
                println!("toss-check: the {label} never met the wall");
                false
            } else if has_toss {
                thrown.is_some()
                    && knocked.is_some()
                    && thrown_far
                    && up.zip(knocked).is_some_and(|(u, k)| u - k < 4.0)
                    && game.combat.hp >= hp
            } else {
                thrown.is_none() && knocked.is_none()
            };
            println!(
                "toss-check: {}: {}",
                if has_toss {
                    "thrown off, knocked down and up again within 4 s, no health lost"
                } else {
                    "no TossSpeedChange: she stays in"
                },
                verdict(ok)
            );
            println!("toss-check: {}", verdict(ok));
        }
        "exit" => {
            world.physics.set_vehicle_velocity(id, ahead * 17.5);
            let mut input = input::Input::default();
            input.button(input::Action::Use, true);
            game.tick(&mut input, &config::CameraConfig::default(), false, tick);
            let mut input = input::Input::default();
            input.button(input::Action::Use, false);
            game.tick(&mut input, &config::CameraConfig::default(), false, tick);
            let out = game
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.driving.is_none());
            let mut knocked = false;
            let mut t = 0.0;
            while t < 3.0 {
                game.step(Intent::default(), tick);
                t += tick;
                knocked |= game.combat.knocked.is_some();
            }
            let ok = out && !knocked && game.combat.hp >= hp;
            println!(
                "toss-check: out of the {label} (TossSpeedChange {toss}) at a steady 17.5 m/s: \
                 out {out}, knocked down {knocked}, health {hp:.0} -> {:.0}: {}",
                game.combat.hp,
                verdict(ok)
            );
            println!("toss-check: {}", verdict(ok));
        }
        _ => println!("toss-check: FAIL unknown mode {mode:?} (crash or exit)"),
    }
}

/// `--slow-push-check`: a soldier who neither fights nor runs is stood 3 m
/// ahead of her vehicle, which is driven straight at him for 4 s at 2 and
/// at 4 m/s, under the 6 m/s of closing from which a vehicle hurts
/// ([`m2_engine::run_over::PERSON_CLOSING`]).
///
/// Pass: the vehicle reaches him each time, moves him on from where he
/// stood when it did, and his middle is never more than half a metre inside
/// its hull ([`slow_push_ok`]).
fn slow_push_check(game: &mut Game, tick: f32) -> bool {
    use m2_math::glam::Vec3;
    const WHO: &str = "VZ Soldier";
    const GUID: u32 = 0x7E57_0051;
    let Some((i, id)) = (game.scene.player.as_ref())
        .and_then(|p| p.driving)
        .and_then(|i| Some((i, game.scene.vehicles[i].id?)))
    else {
        println!("slow-push-check: FAIL not in a vehicle");
        return false;
    };
    let label = game.scene.vehicles[i].spec.label.clone();
    let (lo, hi) = game.scene.vehicles[i].spec.hull;
    let place = |game: &Game| {
        let world = game.scene.world.as_ref()?;
        world.physics.vehicle_transform(id)
    };
    let Some(start) = place(game) else {
        println!("slow-push-check: FAIL the {label} has no place");
        return false;
    };
    let (_, facing, home) = start.to_scale_rotation_translation();
    let ahead = (start.transform_vector3(Vec3::Z).with_y(0.0)).normalize_or(Vec3::Z);
    let mut all = true;
    for speed in [2.0f32, 4.0] {
        if let Some(w) = game.scene.world.as_mut() {
            w.physics.place_vehicle(id, home + Vec3::Y * 0.2, facing);
        }
        let spot = home + ahead * (hi.z + 3.0);
        let ground = (game.scene.world.as_ref())
            .and_then(|w| w.physics.cast_ray(spot + Vec3::Y * 3.0, -Vec3::Y, 10.0))
            .map_or(spot.y, |(d, _)| spot.y + 3.0 - d);
        let spot = Vec3::new(spot.x, ground + 0.05, spot.z);
        // His model may still have to load.
        let mut waited = 0.0;
        let stood = loop {
            let model =
                (game.scene.world.as_ref()).and_then(|w| w.index.template_db.get(WHO)?.model);
            let people = &mut game.scene.people;
            if people.stand_scripted(GUID, WHO, model, None, spot, 0.0) {
                break true;
            }
            if waited > 30.0 {
                break false;
            }
            game.step(Intent::default(), tick);
            waited += tick;
        };
        let him = |game: &Game| {
            let mut people = game.scene.people.npcs.iter();
            let n = people.find(|n| n.spawn == Some(GUID))?;
            Some(n.character.position)
        };
        if !stood || him(game).is_none() {
            println!("slow-push-check: FAIL no {WHO} came in to stand there");
            return false;
        }
        if let Some(n) = (game.scene.people.npcs.iter_mut()).find(|n| n.spawn == Some(GUID)) {
            n.character.position = spot;
        }
        let (mut t, mut met, mut deepest) = (0.0, false, 0.0f32);
        // Where he stood as it reached him, and how far on from there he
        // was moved.
        let (mut stood, mut moved) = (spot, 0.0f32);
        while t < 4.0 {
            if let Some(w) = game.scene.world.as_mut() {
                let v = w.physics.vehicle_velocity(id);
                let v = ahead * speed + Vec3::Y * v.y.min(0.0);
                w.physics.set_vehicle_velocity(id, v);
            }
            game.step(Intent::default(), tick);
            t += tick;
            let (Some(at), Some(p)) = (place(game), him(game)) else {
                println!("slow-push-check: FAIL he or the {label} is gone after {t:.1} s");
                return false;
            };
            if met {
                moved = moved.max((p - stood).dot(ahead));
            } else {
                stood = p;
            }
            let p = at.inverse().transform_point3(p);
            // How far inside the hull his middle is, from its nearest side.
            let inside = (p.x - lo.x).min(hi.x - p.x).min(p.z - lo.z).min(hi.z - p.z);
            met |= inside > -0.6;
            deepest = deepest.max(inside);
        }
        let ok = slow_push_ok(met, moved, deepest);
        all &= ok;
        println!(
            "slow-push-check: the {label} at {speed:.0} m/s: {}, moved him {moved:.2} m on, at most \
             {deepest:.2} m inside its hull: {}",
            if met {
                "reached him"
            } else {
                "never reached him"
            },
            if ok { "good" } else { "bad" }
        );
    }
    println!("slow-push-check: {}", if all { "PASS" } else { "FAIL" });
    all
}

/// Whether a run of [`slow_push_check`] is as it should be: the vehicle
/// `met` him, `moved` him on by more than half a metre, and he was never
/// more than half a metre inside it (`deepest`). One that stops just short
/// of him does not move him, one that goes over him has him inside. Both
/// half metres are ours: the hull's box is a little more than its shapes.
fn slow_push_ok(met: bool, moved: f32, deepest: f32) -> bool {
    met && moved > 0.5 && deepest <= 0.5
}

/// `--runover-check`: she gets out of her vehicle, stands 7 m ahead of
/// it, and it is driven straight at her for 3 s at 0, 4, 8 and 12 m/s,
/// against the 360's proxy contact damage ([`m2_engine::run_over`]). The
/// per-update `run over: contact:` lines (stderr) give the closing, the
/// event size and the damage.
///
/// Pass: at 0 m/s she loses nothing (the 360: a driverless bike lying by
/// her); at 8 m/s she loses health; at 12 m/s more than at 8. The 4 m/s
/// push is printed, not gated: the 360's code gives nothing there for
/// her standing still (closing under 6 m/s), while Xenia saw 2.1-2.6 a
/// frame on slow pushes with her walking about the lane.
fn runover_check(game: &mut Game, tick: f32) -> bool {
    use m2_math::glam::Vec3;
    let verdict = |ok: bool| if ok { "PASS" } else { "FAIL" };
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        println!("runover-check: FAIL not in a vehicle");
        return false;
    };
    let label = game.scene.vehicles[i].spec.label.clone();
    let mass = game.scene.vehicles[i].spec.mass;
    let Some(id) = game.scene.vehicles[i].id else {
        println!("runover-check: FAIL the {label} has no body");
        return false;
    };
    let mut input = input::Input::default();
    input.button(input::Action::Use, true);
    game.tick(&mut input, &config::CameraConfig::default(), false, tick);
    let mut input = input::Input::default();
    input.button(input::Action::Use, false);
    game.tick(&mut input, &config::CameraConfig::default(), false, tick);
    let mut t = 0.0;
    while t < 2.0 {
        game.step(Intent::default(), tick);
        t += tick;
    }
    if game
        .scene
        .player
        .as_ref()
        .is_none_or(|p| p.driving.is_some())
    {
        println!("runover-check: FAIL she did not get out of the {label}");
        return false;
    }
    let Some(start) = game
        .scene
        .world
        .as_ref()
        .and_then(|w| w.physics.vehicle_transform(id))
    else {
        println!("runover-check: FAIL the {label} has no place");
        return false;
    };
    let (_, facing, home) = start.to_scale_rotation_translation();
    let ahead = start
        .transform_vector3(Vec3::Z)
        .with_y(0.0)
        .normalize_or(Vec3::Z);
    let mut lost = Vec::new();
    for speed in [0.0f32, 4.0, 8.0, 12.0] {
        // Each run from where she parked it, her 7 m ahead.
        if let Some(w) = game.scene.world.as_mut() {
            w.physics.place_vehicle(id, home + Vec3::Y * 0.2, facing);
        }
        let spot = home + ahead * 7.0;
        let ground = game
            .scene
            .world
            .as_ref()
            .and_then(|w| w.physics.cast_ray(spot + Vec3::Y * 3.0, -Vec3::Y, 10.0))
            .map_or(spot.y, |(d, _)| spot.y + 3.0 - d);
        game.combat.hp = 100.0;
        game.combat.down = 0.0;
        let before = game.combat.run_overs;
        if let Some(p) = game.scene.player.as_mut() {
            p.character.position = Vec3::new(spot.x, ground, spot.z);
            p.character.velocity = Vec3::ZERO;
        }
        let mut t = 0.0;
        while t < 3.0 {
            if let Some(w) = game.scene.world.as_mut() {
                let v = w.physics.vehicle_velocity(id);
                w.physics
                    .set_vehicle_velocity(id, ahead * speed + Vec3::Y * v.y.min(0.0));
            }
            game.step(Intent::default(), tick);
            // Kept alive (her health back to full each update) so every
            // contact update is counted: a heavy vehicle would kill her
            // and the dead take no more (each update's damage is logged).
            game.combat.hp = game.combat.max_hp;
            t += tick;
        }
        let hits = game.combat.run_overs.0 - before.0;
        let health = game.combat.run_overs.1 - before.1; // kept alive: the damage done
        println!(
            "runover-check: the {label} ({mass:.0} kg) at {speed:.0} m/s into her standing:              {hits} damaging contact updates, {health:.1} health lost"
        );
        lost.push(health);
    }
    let still = lost[0] == 0.0;
    let fast = lost[2] > 0.0;
    let faster = lost[3] > lost[2];
    println!("runover-check: at rest it does nothing: {}", verdict(still));
    println!("runover-check: at 8 m/s it hurts her: {}", verdict(fast));
    println!(
        "runover-check: at 12 m/s more than at 8: {}",
        verdict(faster)
    );
    println!(
        "runover-check: slow push at 4 m/s: {:.1} lost (360 code: none for her standing;          Xenia: 2.1-2.6 a frame with her walking): not gated",
        lost[1]
    );
    let ok = still && fast && faster;
    println!("runover-check: {}", verdict(ok));
    ok
}

fn gravity_check(game: &Game) {
    use m2_engine::physics::{WORLD_GRAVITY, float_depth};
    use m2_engine::{CollisionShape, Physics, StaticKey, VehicleControls};
    use m2_math::glam::{Quat, Vec3};
    const DT: f32 = 1.0 / 60.0;
    let quad = |lo: Vec3, hi: Vec3| {
        CollisionShape::mesh(
            &[
                Vec3::new(lo.x, lo.y, lo.z),
                Vec3::new(hi.x, lo.y, lo.z),
                Vec3::new(hi.x, lo.y, hi.z),
                Vec3::new(lo.x, lo.y, hi.z),
            ],
            &[[0, 2, 1], [0, 3, 2]],
        )
    };
    let verdict = |ok: bool| if ok { "PASS" } else { "FAIL" };
    let mut all = true;
    let h = 20.0;
    let fell = free_fall_seconds(h);
    let want = (2.0 * h / WORLD_GRAVITY).sqrt();
    let ok = fell.is_some_and(|t| (t - want).abs() < 0.05);
    all &= ok;
    eprintln!(
        "gravity-check: free fall {h} m: {:.3} s, want {want:.3} s (9.81 would give {:.3} s): {}",
        fell.unwrap_or(f32::NAN),
        (2.0 * h / 9.81f32).sqrt(),
        verdict(ok)
    );
    // Her vehicle, driven at full throttle off a 10 m ledge onto flat
    // ground.
    let driving = game.scene.player.as_ref().and_then(|pl| pl.driving);
    match driving.map(|i| &game.scene.vehicles[i].spec) {
        Some(spec) if !spec.is_boat() => {
            let mut p = Physics::new();
            let ledge = 10.0;
            if let (Some(top), Some(ground)) = (
                quad(Vec3::new(-50.0, ledge, -300.0), Vec3::new(50.0, ledge, 0.0)),
                quad(Vec3::new(-50.0, 0.0, 0.0), Vec3::new(50.0, 0.0, 400.0)),
            ) {
                p.add_static(StaticKey::Cell(1), &top, Vec3::ZERO, Quat::IDENTITY);
                p.add_static(StaticKey::Cell(2), &ground, Vec3::ZERO, Quat::IDENTITY);
            }
            p.step(DT);
            let id = p.add_vehicle(
                spec,
                Vec3::new(0.0, ledge + spec.ride_height() + 0.5, -200.0),
                0.0,
            );
            p.set_player_aboard(id, true);
            let full = VehicleControls {
                throttle: 1.0,
                ..VehicleControls::default()
            };
            let mut off: Option<(f32, f32, f32)> = None;
            let mut landed: Option<(f32, f32)> = None;
            for k in 0..3600 {
                p.drive(id, full);
                p.step(DT);
                let Some(m) = p.vehicle_transform(id) else {
                    break;
                };
                let at = m.w_axis.truncate();
                let t = k as f32 * DT;
                match off {
                    None if at.z > 0.0 => off = Some((t, at.z, p.vehicle_velocity(id).z)),
                    Some((t0, z0, _)) if landed.is_none() && at.y < spec.ride_height() + 0.6 => {
                        landed = Some((t - t0, at.z - z0));
                        break;
                    }
                    _ => {}
                }
            }
            match (off, landed) {
                (Some((_, _, speed)), Some((air, dist))) => {
                    let want = (2.0 * ledge / WORLD_GRAVITY).sqrt();
                    let ok = (air - want).abs() < 0.1 * want;
                    all &= ok;
                    eprintln!(
                        "gravity-check: {} off a {ledge} m ledge at {speed:.1} m/s: {air:.2} s in the air, {dist:.1} m out, want about {want:.2} s and {:.1} m: {}",
                        spec.label,
                        speed * want,
                        verdict(ok)
                    );
                }
                _ => {
                    all = false;
                    eprintln!(
                        "gravity-check: {} never left the ledge or never landed: FAIL",
                        spec.label
                    );
                }
            }
        }
        _ => eprintln!("gravity-check: not driving a ground vehicle: ledge SKIP"),
    }
    // A boat parked nearby, left on still water.
    match game.scene.vehicles.iter().find(|v| v.spec.is_boat()) {
        Some(v) => {
            let mut p = Physics::new();
            p.set_water(0.0);
            let id = p.add_vehicle(&v.spec, Vec3::new(0.0, 1.5, 0.0), 0.0);
            for _ in 0..900 {
                p.drive(id, VehicleControls::default());
                p.step(DT);
            }
            let y = p.vehicle_transform(id).map_or(f32::NAN, |m| m.w_axis.y);
            let want = -float_depth(&v.spec);
            let ok = (y - want).abs() < 0.05;
            all &= ok;
            eprintln!(
                "gravity-check: boat {} settles with its origin at {y:.3} m, want {want:.3} m: {}",
                v.spec.label,
                verdict(ok)
            );
        }
        None => eprintln!("gravity-check: no boat parked near: boat SKIP"),
    }
    eprintln!("gravity-check: {}", verdict(all));
}

/// How long a 100 kg block takes to fall `h` metres onto flat ground in a
/// fresh physics world, seconds, at 60 steps a second.
fn free_fall_seconds(h: f32) -> Option<f32> {
    use m2_engine::physics::LoosePiece;
    use m2_engine::{CollisionShape, Physics, StaticKey};
    use m2_math::glam::{Mat4, Quat, Vec3};
    const DT: f32 = 1.0 / 60.0;
    let mut p = Physics::new();
    let ground = CollisionShape::mesh(
        &[
            Vec3::new(-50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, 50.0),
            Vec3::new(-50.0, 0.0, 50.0),
        ],
        &[[0, 2, 1], [0, 3, 2]],
    )?;
    p.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
    let block = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 100.0);
    let id = p.add_debris(
        &block,
        Mat4::from_translation(Vec3::new(0.0, h + 0.5, 0.0)),
        Vec3::ZERO,
        Vec3::ZERO,
    );
    for k in 1..600 {
        p.step(DT);
        if p.debris_place(id)?.w_axis.y <= 0.52 {
            return Some(k as f32 * DT);
        }
    }
    None
}

#[cfg(test)]
mod gravity_check_tests {
    /// The world falls at the 360's 9.0 m/s^2: 20 m in 2.11 s.
    #[test]
    fn a_block_falls_as_the_worlds_gravity_has_it() {
        let t = super::free_fall_seconds(20.0).unwrap();
        let want = (2.0 * 20.0 / m2_engine::physics::WORLD_GRAVITY).sqrt();
        assert!((t - want).abs() < 0.05, "{t} vs {want}");
    }
}

/// `--prop-bodies-check` (it turns on `--drive`, with props that come
/// loose whole as bodies of their own from the start: gap P7): 10 s at
/// rest where she spawns (a town: `--spawn`), then the car she drives is
/// put 12 m short of the nearest such prop, facing it, and driven at it
/// for 4 s. Logs how many props are bodies, how many of their bodies are
/// awake after the rest, the physics step's median and worst
/// milliseconds, and how far the prop moved and how fast the car went
/// on. `prop-bodies-check: PASS` when there are some, none is awake at
/// rest and the car moved the prop, else `FAIL`. A fake physics prop is
/// taken before a real one, and `prop-bodies-check: knocked away: PASS`
/// is logged when it left at a quarter of the car's top speed or more and
/// the car was not flung on by it (a fake
/// one was once driven through and left standing). The world is drawn as
/// it goes (props stream in only so), and if she is at no wheel (the
/// check runs before `--drive` seats her) she takes the nearest land
/// vehicle standing, logged.
///
/// With `--low-box` the prop is one too low for the car's hull to meet
/// (its top [`LOW_TOP`] off the ground: town boxes of 0.44 m, which cars
/// went over untouched before they had their bumper shapes), the car the
/// nearest Valiant or M151 that has a bumper shape, and the line
/// `prop-bodies-check: low box: PASS`, which also wants the car to stay
/// upright.
/// How long `--parked-settle-check` watches, seconds, and how long after
/// its placing each vehicle is judged.
const SETTLE_WATCH: f32 = 45.0;
const SETTLE_AFTER: f32 = 5.0;
/// What `--parked-settle-check` allows a vehicle placed as authored, 5 s
/// on: metres from its authored place, degrees from its authored turn,
/// and m/s. From Xenia: the 360's El Grande, placed at its layer
/// transform, settled on its suspension 0.18 m up and 0.20 m sideways
/// (0.27 m in all) with its roll 0.75 degrees off; 0.35 m is that with
/// about a third more for other vehicles' suspension, and 5 degrees is
/// well over its tilt.
const SETTLE_MOST: (f32, f32, f32) = (0.35, 5.0, 0.05);
/// Over how long before it is judged `--parked-settle-check` measures how
/// fast a vehicle is moving, seconds.
const SETTLE_STILL_OVER: f32 = 0.5;

/// How long `--parked-settle-check` notes what each vehicle touches after
/// it is placed, seconds, and the one whose every touch is logged as it
/// goes (q766 B's Phoenix, flipped 152 deg): log lines only.
const SETTLE_TOUCH_WATCH: f32 = 1.0;
const SETTLE_TOUCH_WATCHED: u32 = 0x0010_d5d8;

/// What a vehicle touches, named for `--parked-settle-check`'s log: a
/// terrain cell, a static layer's placed object (its entity guid and
/// template's name), a state layer's entity, or a moving body.
fn settle_touch_name(world: &m2_engine::World, key: Option<m2_engine::StaticKey>) -> String {
    use m2_engine::StaticKey;
    let object = |i: usize| {
        world
            .index
            .objects
            .get(i)
            .map_or(format!("object #{i}"), |o| {
                let name = world
                    .index
                    .template_db
                    .by_id(o.template)
                    .map_or(format!("model {:08x}", o.model), |(n, _)| n.to_owned());
                format!("{:#x} {name} (a static layer's)", o.entity)
            })
    };
    match key {
        Some(StaticKey::Cell(h)) => format!("terrain cell {h:08x}"),
        Some(StaticKey::Object(i)) => object(i),
        Some(StaticKey::Member(i, k)) => format!("building {k} of {}", object(i)),
        Some(StaticKey::Entity(g)) => format!("{g:#x} (a state layer's)"),
        None => "a moving body (a vehicle, prop body or debris)".to_owned(),
    }
}

/// What `--parked-settle-check` allows a boat: metres it may move level
/// from its authored place, and the least up (its up axis's height: not
/// capsized). From Xenia's boat1 (OilCon020, 2026-11-25): the 360's moored
/// boats appear at their authored transforms and drop and settle within
/// about 7 s, then stay put. GunningBoat 0xFA47B dropped 0.906 m and
/// drifted 2.2 cm in its last 20 s; the fishing boats 0xD5FC6, 0xD5FC4 and
/// 0xD5FC7 dropped 0.765, 2.332 and 0.673 m, tilted 6-7 degrees, and moved
/// under 1 cm level. So any drop and any tilt short of capsizing are
/// allowed; level movement must stay within a few centimetres.
const BOAT_SETTLE: (f32, f32) = (0.05, 0.5);

/// Where `--parked-settle-check` expects the dock's trailers to rest, by
/// entity: metres back along their own length from their authored place,
/// as Xenia sub1 measured (2026-11-26): the Fuel Trailer 0xF0309 0.50 m
/// (1269.259, 381.708 from 1269.755, 381.730), the Box Trailer 0x10001EA5
/// 0.25 m (1272.022, 397.758 from 1272.254, 397.668); each one's twin
/// likewise. Their kick pitches them and they ease back as they land.
const TRAILER_SETTLE: [(u32, f32); 4] = [
    (0x000f_0309, 0.50),
    (0x000f_030b, 0.50),
    (0x1000_1ea5, 0.25),
    (0x1000_1ea6, 0.25),
];
/// How far from [`TRAILER_SETTLE`]'s target a trailer may rest, metres.
/// Invented.
const TRAILER_SETTLE_WIDTH: f32 = 0.20;

/// A dock trailer judged by [`TRAILER_SETTLE`]: at `now`, authored at
/// `authored` turned `turn`; `back` its target. Its offset back along its
/// own length (its authored -z) must be within [`TRAILER_SETTLE_WIDTH`] of
/// it; it may not be turned past 5 degrees, on its side, or moving. Returns
/// its offset back.
fn trailer_settled(
    now: m2_math::glam::Vec3,
    authored: m2_math::glam::Vec3,
    turn: m2_math::glam::Quat,
    back: f32,
    turned: f32,
    up: f32,
    speed: f32,
) -> Result<f32, String> {
    let along = -(now - authored).dot(turn * m2_math::glam::Vec3::Z);
    let off = (along - back).abs();
    if off > TRAILER_SETTLE_WIDTH || turned > SETTLE_MOST.1 || up <= 0.5 || speed >= SETTLE_MOST.2 {
        return Err(format!(
            "{along:.2} m back along its length (Xenia sub1 {back:.2} +-{TRAILER_SETTLE_WIDTH:.2}), {turned:.1} deg turned, up {up:.2}, {speed:.3} m/s"
        ));
    }
    Ok(along)
}

/// The dock-side Dinghy 0xD5FBF's rest on the 360 (Xenia dinghy1,
/// 2026-11-26): it falls from its authored pose onto the bank, not into
/// the water, and lands rigidly: dropped 1.038 m, moved (0.0179, 0.0063)
/// level, its up (0.1333, 0.99106, 0.00596), 7.7 degrees off vertical.
const DINGHY: u32 = 0x000d_5fbf;
const DINGHY_DROP: f32 = 1.038;
const DINGHY_LEVEL_MOVE: (f32, f32) = (0.0179, 0.0063);
const DINGHY_UP: [f32; 3] = [0.1333, 0.99106, 0.00596];
/// How far the Dinghy may rest from [`DINGHY`]'s 360 rest: metres of
/// drop, degrees of tilt, degrees between the two ups, metres level from
/// the 360's rest place. INVENTED.
const DINGHY_WITHIN: (f32, f32, f32, f32) = (0.05, 2.0, 3.0, 0.05);

/// The Dinghy judged by its 360 rest ([`DINGHY`]): at `now`, up `up`
/// (unit), authored at `authored`, moving at `speed`. Its drop, tilt and
/// up error as a line, `Err` when it fails.
fn dinghy_settled(
    now: m2_math::glam::Vec3,
    up: m2_math::glam::Vec3,
    authored: m2_math::glam::Vec3,
    speed: f32,
) -> Result<String, String> {
    use m2_math::glam::Vec3;
    let (drop_within, tilt_within, up_within, level_within) = DINGHY_WITHIN;
    let target_up = Vec3::from(DINGHY_UP).normalize();
    let drop = authored.y - now.y;
    let tilt = up.y.clamp(-1.0, 1.0).acos().to_degrees();
    let target_tilt = target_up.y.acos().to_degrees();
    let up_off = up.angle_between(target_up).to_degrees();
    let rest = authored + Vec3::new(DINGHY_LEVEL_MOVE.0, 0.0, DINGHY_LEVEL_MOVE.1);
    let level = now.with_y(0.0).distance(rest.with_y(0.0));
    let off = (now - rest).with_y(0.0);
    let line = format!(
        "dropped {drop:.3} m (360 {DINGHY_DROP:.3}), tilted {tilt:.1} deg (360 {target_tilt:.1}), up {up:.3} {up_off:.1} deg off the 360's, {level:.3} m level from the 360's rest, {speed:.3} m/s; at {now:.4}, off the 360's rest by {off:.4}"
    );
    let ok = (drop - DINGHY_DROP).abs() <= drop_within
        && (tilt - target_tilt).abs() <= tilt_within
        && up_off <= up_within
        && level <= level_within
        && speed < SETTLE_MOST.2;
    if ok { Ok(line) } else { Err(line) }
}

/// A boat judged by [`BOAT_SETTLE`]: at `now`, authored at `authored`,
/// `up` its up axis's height. It may drop and tilt as it settles; it must
/// stay where it was authored, level, and not capsize.
fn boat_settled(
    now: m2_math::glam::Vec3,
    authored: m2_math::glam::Vec3,
    up: f32,
) -> Result<(), String> {
    let (level, least_up) = BOAT_SETTLE;
    let off = now.with_y(0.0).distance(authored.with_y(0.0));
    let drop = authored.y - now.y;
    if up < least_up {
        return Err(format!(
            "capsized (up {up:.2}); dropped {drop:+.2} m, {off:.3} m level"
        ));
    }
    if off > level {
        return Err(format!(
            "{off:.3} m level from its authored place (dropped {drop:+.2} m)"
        ));
    }
    Ok(())
}

/// `--parked-settle-check` (it turns on `--drive`; give a `--spawn`): for
/// [`SETTLE_WATCH`] s the game runs as played, the layers' parked vehicles
/// coming in as she stands there, each placed as authored ([`game::place`]).
/// Each is judged [`SETTLE_AFTER`] s after it was placed against its
/// authored pose, structures included: within [`SETTLE_MOST`] of its place
/// and turn, not on its side or roof, and still. A failing one is named
/// with how far, how turned, how fast, and what is under it now (the
/// terrain, something else, or nothing within 3 m), as its likely cause.
/// One `parked-settle-check: PASS` or `FAIL ...` line.
fn parked_settle_check(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    tick: f32,
    given_least: usize,
    least: usize,
) -> anyhow::Result<()> {
    use m2_math::glam::{Quat, Vec3};
    use std::collections::HashMap;
    // Entity -> (authored place, authored turn, seconds since placed).
    // Entity -> (authored place, authored turn, seconds since placed,
    // label, what it touched in its first second).
    #[allow(clippy::type_complexity)]
    let mut watched: HashMap<
        u32,
        (
            Vec3,
            Quat,
            f32,
            String,
            std::collections::BTreeSet<String>,
            Option<Vec3>,
        ),
    > = HashMap::new();
    let (mut passed, mut failed) = (0usize, Vec::new());
    let mut judged = std::collections::HashSet::new();
    // The scripts' vehicles placed where they said, judged.
    let mut given_judged = 0usize;
    let mut t = 0.0f32;
    while t < SETTLE_WATCH {
        game.step(Intent::default(), tick);
        render(backend, game, fov, aspect, None)?;
        t += tick;
        let Some(world) = game.scene.world.as_ref() else {
            continue;
        };
        for v in &game.scene.vehicles {
            if v.id.is_none() {
                continue;
            }
            // A layer's parked vehicle (by entity) or a mission's (by its
            // guid, its layer entity's `Transform`).
            let authored = match (v.spot, v.guid) {
                (Some((entity, at, _)), _) => game.authored_turn(entity).map(|t| (entity, at, t)),
                (None, Some(g)) => game
                    .authored_guids
                    .get(&g)
                    .or_else(|| game.given_guids.get(&g))
                    .map(|&(at, t)| (g, at, t)),
                _ => None,
            };
            let Some((key, at, turn)) = authored else {
                continue;
            };
            if judged.contains(&key) || watched.contains_key(&key) {
                continue;
            }
            let given =
                v.spot.is_none() && v.guid.is_some_and(|g| game.given_guids.contains_key(&g));
            let label = if given {
                format!("{} (where the scripts said)", v.spec.label)
            } else {
                v.spec.label.clone()
            };
            // As it is placed: how far each corner of its hull's bottom is
            // over what is under it (past its own bodies; negative: in it),
            // to tell a hull put into the ground (q766 B: the Phoenix
            // 0x10d5d8 flipped 178 deg touching only the terrain). Log only.
            if let Some(m) =
                v.id.and_then(|id| world.physics.vehicle_transform(id).zip(Some(id)))
            {
                let (m, id) = m;
                let (lo, hi) = v.spec.hull;
                let gaps: Vec<String> = [(lo.x, lo.z), (hi.x, lo.z), (lo.x, hi.z), (hi.x, hi.z)]
                    .iter()
                    .map(|&(x, z)| {
                        let corner = m.transform_point3(Vec3::new(x, lo.y, z));
                        world
                            .physics
                            .cast_ray_past(corner + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0, id)
                            .map_or("none".to_owned(), |(d, _)| format!("{:+.2}", d - 2.0))
                    })
                    .collect();
                eprintln!(
                    "parked-settle-check: {key:#x} {} placed: its hull's bottom corners over the ground [{}] m",
                    v.spec.label,
                    gaps.join(", ")
                );
            }
            watched.insert(
                key,
                (
                    at,
                    turn,
                    0.0,
                    label,
                    std::collections::BTreeSet::new(),
                    None,
                ),
            );
        }
        let mut done = Vec::new();
        for (&entity, (at, turn, since, label, touched, mark)) in &mut watched {
            *since += tick;
            // What it touches as it is placed and over its first second
            // (log lines only; q766 B's Phoenix 0x10d5d8 flipped 152 deg
            // from a pose authored on the terrain).
            if *since <= SETTLE_TOUCH_WATCH + tick
                && let Some(id) = game
                    .scene
                    .vehicles
                    .iter()
                    .find(|v| v.spot.is_some_and(|s| s.0 == entity) || v.guid == Some(entity))
                    .and_then(|v| v.id)
            {
                let now: Vec<String> = world
                    .physics
                    .vehicle_touching(id)
                    .into_iter()
                    .map(|(key, _, _)| settle_touch_name(world, key))
                    .collect();
                if entity == SETTLE_TOUCH_WATCHED {
                    eprintln!(
                        "parked-settle-check: {entity:#x} {label} at {:.2} s touches [{}]",
                        *since,
                        now.join("; ")
                    );
                }
                touched.extend(now);
            }
            // Where it is half a second before it is judged: it is still
            // if it has moved under SETTLE_MOST.2 m/s since.
            if mark.is_none()
                && *since >= SETTLE_AFTER - SETTLE_STILL_OVER
                && let Some(id) = game
                    .scene
                    .vehicles
                    .iter()
                    .find(|v| v.spot.is_some_and(|s| s.0 == entity) || v.guid == Some(entity))
                    .and_then(|v| v.id)
                && let Some(m) = world.physics.vehicle_transform(id)
            {
                *mark = Some(m.w_axis.truncate());
            }
            if *since < SETTLE_AFTER {
                continue;
            }
            done.push(entity);
            if label.ends_with("(where the scripts said)") {
                given_judged += 1;
            }
            let Some(v) = game
                .scene
                .vehicles
                .iter()
                .find(|v| v.spot.is_some_and(|s| s.0 == entity) || v.guid == Some(entity))
            else {
                continue;
            };
            let Some(id) = v.id else {
                continue;
            };
            let Some(m) = world.physics.vehicle_transform(id) else {
                continue;
            };
            let (_, now_turn, now_at) = m.to_scale_rotation_translation();
            let moved = now_at.distance(*at);
            let turned = now_turn.angle_between(*turn).to_degrees();
            let up = m.transform_vector3(Vec3::Y).normalize_or_zero().y;
            // Its whole speed: `vehicle_speed` is the signed speed along
            // its heading, so one rolling back at 0.6 m/s passed as still
            // (q769: two Fuel Trailers judged at -0.68 and -0.58 m/s).
            let speed = world.physics.vehicle_velocity(id).length();
            // Every vehicle in the scene that is this entity, the layers' or
            // the scripts' (#766: one per entity), so a run shows it is one.
            // Log only.
            let copies: Vec<String> = game
                .scene
                .vehicles
                .iter()
                .filter(|c| c.spot.is_some_and(|(e, _, _)| e == entity) || c.guid == Some(entity))
                .map(|c| {
                    let whose = if c.guid.is_some() {
                        "the scripts'"
                    } else {
                        "the layers'"
                    };
                    let at =
                        c.id.and_then(|i| world.physics.vehicle_transform(i))
                            .map_or("unplaced".to_owned(), |m| {
                                format!("{:.2}", m.w_axis.truncate())
                            });
                    format!("{whose} {:?} at {at}", c.id)
                })
                .collect();
            eprintln!(
                "parked-settle-check: {entity:#x} {label}: {} copies of this entity in the scene [{}]",
                copies.len(),
                copies.join("; ")
            );
            // A trailer (q769: Fuel Trailers 0.4-0.5 m off): its wheels as
            // its spec has them and its pitch now, 5 s on. Log only.
            if v.spec.label.to_ascii_lowercase().contains("trailer") {
                let ahead = m.transform_vector3(Vec3::Z).normalize_or_zero();
                let pitch = ahead.y.clamp(-1.0, 1.0).asin().to_degrees();
                let wheels: Vec<String> = v
                    .spec
                    .wheels
                    .iter()
                    .map(|w| format!("{:.2}", w.centre))
                    .collect();
                eprintln!(
                    "parked-settle-check: {entity:#x} {label}: pitch {pitch:+.1} deg at {SETTLE_AFTER} s; {} wheels at [{}] (model space)",
                    wheels.len(),
                    wheels.join(", ")
                );
            }
            // A boat floats where the water puts it (`game::place`: level,
            // at its float depth), not at its authored height or tilt: it
            // is judged by its own rule.
            // The dock-side Dinghy by its 360 rest on the bank ([`DINGHY`]).
            if entity == DINGHY {
                let still = mark.map_or(speed, |p| now_at.distance(p) / SETTLE_STILL_OVER);
                let up_axis = m.transform_vector3(Vec3::Y).normalize_or_zero();
                // And that offset in its own frame (log only).
                let rest = *at + Vec3::new(DINGHY_LEVEL_MOVE.0, 0.0, DINGHY_LEVEL_MOVE.1);
                let off = (now_at - rest).with_y(0.0);
                let ahead = m.transform_vector3(Vec3::Z).with_y(0.0).normalize_or_zero();
                let side = m.transform_vector3(Vec3::X).with_y(0.0).normalize_or_zero();
                eprintln!(
                    "parked-settle-check: {entity:#x} {label}: off the 360's rest {:+.3} m along its hull, {:+.3} m across",
                    off.dot(ahead),
                    off.dot(side)
                );
                match dinghy_settled(now_at, up_axis, *at, still) {
                    Ok(line) => {
                        eprintln!(
                            "parked-settle-check: {entity:#x} {label} (by its 360 rest): {line}: kept"
                        );
                        passed += 1;
                    }
                    Err(line) => {
                        let line = format!("{entity:#x} {label} (by its 360 rest): {line}");
                        eprintln!("parked-settle-check: off: {line}");
                        failed.push(line);
                    }
                }
                continue;
            }
            if v.spec.is_boat() {
                // Its offset split, level and down (boat1: the 360's drops
                // were 0.67-2.33 m, its level movement under 1 cm).
                eprintln!(
                    "parked-settle-check: {entity:#x} {label} (a boat): {:.3} m level, dropped {:+.3} m, up {up:.2}",
                    now_at.with_y(0.0).distance(at.with_y(0.0)),
                    at.y - now_at.y
                );
                match boat_settled(now_at, *at, up) {
                    Ok(()) => passed += 1,
                    Err(why) => {
                        let line = format!(
                            "{entity:#x} {label} (a boat): {why}; touched in its first second: [{}]",
                            touched.iter().cloned().collect::<Vec<_>>().join("; ")
                        );
                        eprintln!("parked-settle-check: off: {line}");
                        failed.push(line);
                    }
                }
                continue;
            }
            // How fast it moved over the last half second (q766: one
            // step's velocity read 0.06 m/s on every vehicle at rest).
            let instant = speed;
            let speed = mark.map_or(instant, |p| now_at.distance(p) / SETTLE_STILL_OVER);
            // The dock's trailers by Xenia sub1's rest ([`TRAILER_SETTLE`]).
            if let Some(&(_, back)) = TRAILER_SETTLE.iter().find(|(e, _)| *e == entity) {
                match trailer_settled(now_at, *at, *turn, back, turned, up, speed) {
                    Ok(along) => {
                        eprintln!(
                            "parked-settle-check: {entity:#x} {label}: {along:.2} m back along its length (Xenia sub1 {back:.2} +-{TRAILER_SETTLE_WIDTH:.2}): kept"
                        );
                        passed += 1;
                    }
                    Err(why) => {
                        let line = format!("{entity:#x} {label}: {why}");
                        eprintln!("parked-settle-check: off: {line}");
                        failed.push(line);
                    }
                }
                continue;
            }
            let ok = moved <= SETTLE_MOST.0
                && turned <= SETTLE_MOST.1
                && up > 0.5
                && speed < SETTLE_MOST.2;
            if ok {
                passed += 1;
            } else {
                // Past its own bodies (q769: a Fuel Trailer's tank, taller
                // than the probe's 2 m start, met the probe at once).
                let from = *at + Vec3::Y * 2.0;
                let under = world
                    .physics
                    .cast_ray_past(from, Vec3::NEG_Y, 5.0, id)
                    .map_or(
                        "nothing within 3 m under its authored place (past its own bodies)"
                            .to_owned(),
                        |(d, _)| {
                            format!(
                                "something {:+.2} m under its authored place (past its own bodies)",
                                d - 2.0
                            )
                        },
                    );
                let line = format!(
                    "{entity:#x} {label}: {moved:.2} m from its authored place, {turned:.1} deg turned, up {up:.2}, {speed:.3} m/s over the last {SETTLE_STILL_OVER} s ({instant:.2} m/s this step); {under}; touched in its first second: [{}]",
                    touched.iter().cloned().collect::<Vec<_>>().join("; ")
                );
                eprintln!("parked-settle-check: off: {line}");
                failed.push(line);
            }
        }
        for e in done {
            watched.remove(&e);
            judged.insert(e);
        }
    }
    eprintln!(
        "parked-settle-check: {} judged ({passed} kept their authored pose), {} still settling at the end",
        judged.len(),
        watched.len()
    );
    eprintln!(
        "parked-settle-check: {given_judged} of them the scripts' placed where they said (at least {given_least} asked)"
    );
    if judged.is_empty() {
        eprintln!("parked-settle-check: FAIL no parked vehicle placed as authored here");
    } else if given_judged < given_least {
        eprintln!(
            "parked-settle-check: FAIL {given_judged} of the scripts' vehicles placed where they said were judged, not at least {given_least}"
        );
    } else if judged.len() < least {
        eprintln!(
            "parked-settle-check: FAIL {} judged here, not at least {least}",
            judged.len()
        );
    } else if failed.is_empty() {
        eprintln!("parked-settle-check: PASS {passed} parked vehicles kept their authored pose");
    } else {
        eprintln!(
            "parked-settle-check: FAIL {} of {} left their authored pose: {}",
            failed.len(),
            judged.len(),
            failed.join("; ")
        );
    }
    Ok(())
}

/// How far off the ground the top of `--low-box`'s prop may be, metres:
/// under a Valiant's hull (from 0.68 m up), over its bumper's lower edge.
const LOW_TOP: std::ops::RangeInclusive<f32> = 0.3..=0.6;

/// A prop's body with 12 m of open ground before it.
struct Run {
    /// Its key among the bodies looked at.
    key: u32,
    id: m2_engine::DebrisId,
    at: m2_math::glam::Vec3,
    /// The way to drive at it, level.
    way: m2_math::glam::Vec3,
    /// The ground 12 m short of it.
    start: m2_math::glam::Vec3,
    /// How far off the ground its top is, m.
    top: f32,
}

/// The first of `near` (key, body, place) with a clear run at it: 12 m of
/// open ground short of it (the q740c run put the car among a town's walls
/// and it never moved), from any of eight sides. `low`: one whose top is in
/// [`LOW_TOP`], with nothing on it; else one that stands to bonnet height.
fn clear_run(
    physics: &m2_engine::Physics,
    near: impl Iterator<Item = (u32, m2_engine::DebrisId, m2_math::glam::Vec3)>,
    low: bool,
) -> Option<Run> {
    use m2_math::glam::Vec3;
    let ground = |x: f32, z: f32, from: f32| {
        physics
            .cast_ray(Vec3::new(x, from + 20.0, z), Vec3::NEG_Y, 60.0)
            .map(|(d, _)| from + 20.0 - d)
    };
    for (key, id, at) in near {
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            let way = Vec3::new(a.sin(), 0.0, a.cos());
            let start = at - way * 12.0;
            let Some(floor) = ground(start.x, start.z, at.y) else {
                continue;
            };
            // Level enough, and at bonnet height nothing in the way until
            // the prop itself, which stands that tall: the car's hull, 0.68 m
            // up, passed over a 0.44 m box (the ff7b676e run).
            if (floor - at.y).abs() > 1.5 {
                continue;
            }
            let start = Vec3::new(start.x, floor, start.z);
            let top = ground(at.x, at.z, at.y).map_or(0.0, |y| y - floor);
            if low && !LOW_TOP.contains(&top) {
                continue;
            }
            let eye = if low { 0.5 * top } else { 0.8 };
            let from = start + Vec3::Y * eye;
            let to = Vec3::new(at.x, floor + eye, at.z);
            let met = physics
                .cast_ray(from, (to - from).normalize_or(way), 14.0)
                .is_some_and(|(d, _)| (10.5..=12.5).contains(&d));
            // And the lane itself free of any placed object or building,
            // from behind the car to 2 m short of the prop: a ray from
            // inside a wall doesn't see it (q740d: the car was put inside a
            // building's member and held at full throttle; the 4d5de36e
            // run: its tail in a bench, which turned it off its line).
            let lane = (-3..=10).all(|k| {
                let c = start + way * (k as f32);
                physics.box_clear(
                    c + Vec3::new(-1.3, 0.4, -1.3),
                    c + Vec3::new(1.3, 1.8, 1.3),
                    |key| !matches!(key, m2_engine::StaticKey::Cell(_)),
                )
            });
            if met && lane {
                return Some(Run {
                    key,
                    id,
                    at,
                    way,
                    start,
                    top,
                });
            }
        }
    }
    None
}

/// The steering (right positive) that keeps a car at `car` headed for
/// `at`: full at 30 degrees off, none once it is nearly on it or past it.
fn steer_at(car: m2_math::glam::Mat4, at: m2_math::glam::Vec3) -> f32 {
    let to = car.inverse().transform_point3(at);
    if to.z < 3.0 {
        return 0.0;
    }
    (-to.x.atan2(to.z) / std::f32::consts::FRAC_PI_6).clamp(-1.0, 1.0)
}

/// What became of a prop a car was driven at.
struct Knock {
    /// The prop's top speed the way the car was driven, and the car's, m/s.
    prop_top: f32,
    car_top: f32,
    /// The least distance between the two, m.
    closest: f32,
    /// The least upward share of the car's own up.
    upright: f32,
}

impl Knock {
    fn new() -> Self {
        Self {
            prop_top: 0.0,
            car_top: 0.0,
            closest: f32::MAX,
            upright: 1.0,
        }
    }

    /// Takes in one step.
    fn watch(&mut self, physics: &m2_engine::Physics, run: &Run, car: m2_engine::VehicleId) {
        let gone = physics
            .debris_velocity(run.id)
            .map_or(0.0, |(v, _)| v.dot(run.way));
        self.prop_top = self.prop_top.max(gone);
        self.car_top = self.car_top.max(physics.vehicle_speed(car));
        if let Some(b) = physics.vehicle_transform(car) {
            self.upright = self.upright.min(b.y_axis.y);
            if let Some(a) = physics.debris_place(run.id) {
                self.closest = self.closest.min((a.w_axis - b.w_axis).truncate().length());
            }
        }
    }

    /// A quarter of the car's top speed: one struck off its middle spins
    /// as well (a 0.93 m box met by the hull's lower edge, headless: 0.6 of
    /// the car's speed); what a car went through without a push had 0.3 m/s.
    /// And the car takes no speed from it, nor, for a low one, goes over
    /// more than 45 degrees.
    fn passes(&self, low: bool) -> bool {
        self.prop_top >= 0.25 * self.car_top
            && (3.0..20.0).contains(&self.car_top)
            && (!low || self.upright > std::f32::consts::FRAC_1_SQRT_2)
    }

    /// The check's line.
    fn line(&self, run: &Run, fake: bool, low: bool) -> String {
        format!(
            "prop-bodies-check: {}: {} (fake {fake}; the prop's top speed {:.1} m/s, the car's {:.1}; \
             {:.1} m between them at the closest; its top {:.2} m up; the car's least upright {:.2})",
            if low { "low box" } else { "knocked away" },
            if self.passes(low) { "PASS" } else { "FAIL" },
            self.prop_top,
            self.car_top,
            self.closest,
            run.top,
            self.upright,
        )
    }
}

#[cfg(test)]
mod knock_tests {
    use super::{Knock, steer_at};
    use m2_math::glam::{Mat4, Vec3};

    #[test]
    fn the_check_steers_for_the_box_until_it_is_on_it() {
        let car = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2);
        // Facing +x: its right is +z.
        assert!(steer_at(car, Vec3::new(10.0, 0.0, 0.0)).abs() < 1e-3);
        assert!(steer_at(car, Vec3::new(10.0, 0.0, 2.0)) > 0.2);
        assert!(steer_at(car, Vec3::new(10.0, 0.0, -2.0)) < -0.2);
        assert_eq!(steer_at(car, Vec3::new(2.0, 0.0, 2.0)), 0.0, "on it");
    }

    #[test]
    fn a_low_box_passes_only_when_it_is_shoved_and_the_car_stays_up() {
        let k = |prop_top, car_top, upright| Knock {
            prop_top,
            car_top,
            closest: 2.0,
            upright,
        };
        assert!(k(12.6, 12.1, 0.98).passes(true));
        // Gone over untouched (the ff7b676e run), the car flung on, the car
        // turned over.
        assert!(!k(0.0, 12.2, 0.98).passes(true));
        assert!(!k(12.6, 25.0, 0.98).passes(true));
        assert!(!k(12.6, 12.1, 0.2).passes(true));
    }
}

fn prop_bodies_check(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    tick: f32,
    low: bool,
) -> anyhow::Result<()> {
    use m2_math::glam::{Vec2, Vec3};
    let mut ms = Vec::new();
    // Steps with loads still coming in (models, tiles: bodies and
    // collision going up), to leave out of the settled median.
    let mut loading = Vec::new();
    let mut last = None;
    for _ in 0..(10.0 / tick) as u32 {
        game.step(Intent::default(), tick);
        render(backend, game, fov, aspect, None)?;
        if let Some(w) = game.scene.world.as_ref() {
            ms.push(w.physics.last_step_ms);
            // What the world has in: anything arriving (a tile, a cell, a
            // model, a body) or still asked for changes it (q764: a pending
            // count alone read empty at once, before models came in).
            let st = w.stats();
            let now = (
                st.tiles,
                st.cells,
                st.models,
                w.as_bodies().count(),
                game.scene.props.as_bodies().count(),
                w.loads_pending(),
            );
            loading.push(last != Some(now) || now.5 > 0);
            // What the gate sees, each half second of the first 3 s and at
            // any change after (the evidence for where it settled).
            let k = ms.len();
            if (k as f32 * tick <= 3.0 && k % ((0.5 / tick).round().max(1.0) as usize) == 0)
                || (last.is_some() && last != Some(now))
            {
                eprintln!(
                    "prop-bodies-check: world at {:.2} s: tiles {}, cells {}, models {}, bodies {} + {}, loads pending {}; step {:.2} ms",
                    k as f32 * tick,
                    now.0,
                    now.1,
                    now.2,
                    now.3,
                    now.4,
                    now.5,
                    w.physics.last_step_ms
                );
            }
            last = Some(now);
        }
    }
    // The step cost once streaming has settled: the steps after the last
    // one with anything arriving or pending. Steps while loads come in also time the
    // bodies and collision being put up and the loader threads' share of
    // the machine; the cost of the bodies standing is what is measured
    // (q764: whole-watch medians 1.47, 2.77, 1.30 ms from one start, run
    // b's slow steps all 0.48-1.42 s in, while models came in).
    let settled_from = loading.iter().rposition(|&l| l).map_or(0, |k| k + 1);
    let mut settled: Vec<f32> = ms[settled_from.min(ms.len())..].to_vec();
    settled.sort_by(f32::total_cmp);
    match settled.get(settled.len() / 2) {
        Some(m) if settled.len() as f32 * tick >= 2.0 => eprintln!(
            "prop-bodies-check: streaming settled {:.2} s in: physics step median {m:.2} ms, worst {:.2} ms over the {} steps after",
            settled_from as f32 * tick,
            settled.last().copied().unwrap_or(0.0),
            settled.len()
        ),
        _ => eprintln!(
            "prop-bodies-check: FAIL streaming never settled for 2 s of the watch (last load {:.2} s in)",
            settled_from as f32 * tick
        ),
    }
    if game
        .scene
        .player
        .as_ref()
        .is_some_and(|p| p.driving.is_none())
    {
        let here = game.focus();
        let pick = game.scene.world.as_ref().and_then(|world| {
            (game.scene.vehicles.iter().enumerate())
                .filter(|(_, v)| !v.wrecked && !v.spec.is_boat())
                .filter(|(_, v)| {
                    let label = v.spec.label.to_ascii_lowercase();
                    !low || !v.spec.bumpers.is_empty()
                        && (label.contains("valiant") || label.contains("m151"))
                })
                .filter_map(|(i, v)| {
                    let at = world.physics.vehicle_transform(v.id?)?.w_axis.truncate();
                    Some((i, at.distance(here)))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });
        if let (Some(i), Some(p)) = (pick, game.scene.player.as_mut()) {
            p.driving = Some(i);
            p.landed = true;
            game.take_from_driver(i);
            eprintln!(
                "prop-bodies-check: she takes the {} (not at a wheel)",
                game.scene.vehicles[i].spec.label
            );
        }
    }
    // The slowest steps of the watch, and when (q740e: one of 149 ms
    // against a median of 3).
    let mut slowest: Vec<(usize, f32)> = ms.iter().copied().enumerate().collect();
    slowest.sort_by(|a, b| b.1.total_cmp(&a.1));
    eprintln!(
        "prop-bodies-check: slowest physics steps of the watch: {}",
        slowest
            .iter()
            .take(3)
            .map(|&(k, t)| format!("{t:.1} ms at step {k} ({:.2} s in)", k as f32 * tick))
            .collect::<Vec<_>>()
            .join(", ")
    );
    ms.sort_by(f32::total_cmp);
    let Some(world) = game.scene.world.as_ref() else {
        eprintln!("prop-bodies-check: FAIL no island");
        return Ok(());
    };
    let physics = &world.physics;
    // A state layer's props and the island's placed objects alike (the
    // latter by object index, marked with the top bit).
    let mut bodies: Vec<(u32, Vec<m2_engine::DebrisId>)> = game
        .scene
        .props
        .as_bodies()
        .map(|(e, ids)| (e, ids.to_vec()))
        .collect();
    let props_bodies = bodies.len();
    bodies.extend(
        world
            .as_bodies()
            .map(|(i, ids)| (i as u32 | 0x8000_0000, ids.to_vec())),
    );
    let pieces: usize = bodies.iter().map(|b| b.1.len()).sum();
    // Each body by a key that is the same every run (a placed object's
    // layer entity id, a prop's own entity), and the order its bodies were
    // made in (their handles): one hash for all, the same run to run if
    // the bodies were made in the same order.
    let stable = |e: u32| -> u32 {
        if e & 0x8000_0000 != 0 {
            world
                .index
                .objects
                .get((e & 0x7fff_ffff) as usize)
                .map_or(e, |o| o.entity)
        } else {
            e
        }
    };
    let mut keyed: Vec<(u32, String)> = bodies
        .iter()
        .map(|(e, ids)| (stable(*e), format!("{ids:?}")))
        .collect();
    keyed.sort();
    let order = keyed.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, (k, ids)| {
        format!("{k:x}:{ids};")
            .bytes()
            .fold(h, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
    });
    eprintln!(
        "prop-bodies-check: body order {order:016x} over {} bodies by layer entity",
        keyed.len()
    );
    eprintln!(
        "prop-bodies-check: at {:.0}: {} props shown, {props_bodies} of them bodies; {} placed \
         objects bodies",
        game.focus(),
        game.scene.props.shown().count(),
        bodies.len() - props_bodies
    );
    let awake = physics.debris_awake();
    // Which (q753d: 4 awake at rest): whose, where, how fast, how far from
    // her.
    for (id, at, speed) in physics.debris_awake_list().into_iter().take(10) {
        let whose = bodies
            .iter()
            .find(|(_, ids)| ids.contains(&id))
            .map_or("none of the bodies".to_owned(), |(e, _)| format!("{e:#x}"));
        eprintln!(
            "prop-bodies-check: awake at rest: piece {id:?} of {whose} at {at:.1}, {speed:.2} m/s, {:.1} m from her",
            at.distance(game.focus())
        );
    }
    let (median, worst) = (
        ms.get(ms.len() / 2).copied().unwrap_or(0.0),
        ms.last().copied().unwrap_or(0.0),
    );
    eprintln!(
        "prop-bodies-check: {} props are bodies ({pieces} bodies); after 10 s at rest {awake} \
         awake; physics step median {median:.2} ms, worst {worst:.2} ms",
        bodies.len()
    );
    // The car at the nearest one.
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("prop-bodies-check: FAIL she drives nothing");
        return Ok(());
    };
    let Some(car) = game.scene.vehicles[i].id else {
        eprintln!("prop-bodies-check: FAIL her vehicle has no body");
        return Ok(());
    };
    let here = physics
        .vehicle_transform(car)
        .map_or(Vec3::ZERO, |m| m.w_axis.truncate());
    // The nearest with a clear run at it ([`clear_run`]).
    let mut near: Vec<(u32, m2_engine::DebrisId, Vec3)> = bodies
        .iter()
        .filter_map(|(e, ids)| Some((*e, *ids.first()?)))
        .filter_map(|(e, id)| Some((e, id, physics.debris_place(id)?.w_axis.truncate())))
        .collect();
    // Nearest first by where each was placed (a placed object's layer
    // place, a prop's shown place), not where its body has settled, and
    // by id between equals: objects placed together (q764: three at
    // [2952.6, -35.5, -991.9]) settle a little differently as the frame
    // their model came in differs, which picked a different one each run.
    let placed = |e: u32, body: Vec3| {
        if e & 0x8000_0000 != 0 {
            world
                .index
                .objects
                .get((e & 0x7fff_ffff) as usize)
                .map_or(body, |o| o.position)
        } else {
            game.scene.props.place_of(e).unwrap_or(body)
        }
    };
    near.sort_by(|a, b| {
        (!physics.debris_fake(a.1))
            .cmp(&!physics.debris_fake(b.1))
            .then(
                placed(a.0, a.2)
                    .distance(here)
                    .total_cmp(&placed(b.0, b.2).distance(here)),
            )
            .then(a.0.cmp(&b.0))
    });
    // A low one may be farther off.
    let most = if low { near.len() } else { 200 };
    let run = clear_run(physics, near.iter().copied().take(most), low);
    let Some(run) = run else {
        eprintln!(
            "prop-bodies-check: FAIL no body here has 12 m of open ground before it ({} looked at)",
            near.len().min(most)
        );
        return Ok(());
    };
    let (e, id, at, way, start) = (run.key, run.id, run.at, run.way, run.start);
    let prop_entity = stable(e);
    let fake = physics.debris_fake(id);
    eprintln!(
        "prop-bodies-check: the car is put at {start:.1}, 12 m short of {e:#x} (fake {fake}) at {at:.1}"
    );
    let mut knock = Knock::new();
    let yaw = way.x.atan2(way.z);
    if let Some(world) = game.scene.world.as_mut() {
        let v = &mut game.scene.vehicles[i];
        if let Some(old) = v.id.take() {
            world.physics.remove_vehicle(old);
        }
        v.id = Some(
            world
                .physics
                .add_vehicle(&v.spec, start + Vec3::Y * 0.5, yaw),
        );
    }
    let Some(car) = game.scene.vehicles[i].id else {
        return Ok(());
    };
    let ticks = (4.0 / tick) as u32;
    let each = (1.0 / tick).round().max(1.0) as u32;
    for k in 0..ticks {
        let speed = game
            .scene
            .world
            .as_ref()
            .map_or(0.0, |w| w.physics.vehicle_speed(car));
        let throttle = if speed < 12.0 { 1.0 } else { 0.0 };
        let steer = (game.scene.world.as_ref())
            .and_then(|w| w.physics.vehicle_transform(car))
            .map_or(0.0, |t| steer_at(t, at));
        let intent = Intent {
            // Her car shapes the stick; this steering is meant as it is.
            movement: Vec2::new(m2_engine::tuning::PlayerCar::push_for(steer), throttle),
            ..Intent::default()
        };
        // Each quarter second: where it is and what its body touches
        // (q740f: 4.3 then 1.5 m/s, stopped short of the prop, which the
        // a18f368d run from the same spot reached).
        if k % (each / 4).max(1) == 0
            && let Some(w) = game.scene.world.as_ref()
        {
            let at = w
                .physics
                .vehicle_transform(car)
                .map_or(Vec3::ZERO, |m| m.w_axis.truncate());
            let touching: Vec<String> = w
                .physics
                .vehicle_touching(car)
                .into_iter()
                .map(|(key, point, _)| format!("{key:?} at {point:.2}"))
                .collect();
            eprintln!(
                "prop-bodies-check: t {:.2} s: the car at {at:.2}, {:.1} m/s, touching [{}]",
                k as f32 * tick,
                w.physics.vehicle_speed(car),
                touching.join("; ")
            );
        }
        // Each second: the throttle asked, and how fast it goes.
        if k % each == 0 {
            eprintln!(
                "prop-bodies-check: t {:.0} s: throttle {throttle:.1}, {speed:.1} m/s, driving {:?}",
                k as f32 * tick,
                game.scene.player.as_ref().and_then(|p| p.driving)
            );
        }
        game.step(intent, tick);
        render(backend, game, fov, aspect, None)?;
        if let Some(w) = game.scene.world.as_ref() {
            knock.watch(&w.physics, &run, car);
        }
    }
    let Some(world) = game.scene.world.as_ref() else {
        return Ok(());
    };
    eprintln!("{}", knock.line(&run, fake, low));
    let moved = world
        .physics
        .debris_place(id)
        .map_or(0.0, |m| m.w_axis.truncate().distance(at));
    let speed = world.physics.vehicle_speed(car);
    eprintln!(
        "prop-bodies-check: the {} driven at prop {e:#x} (layer entity {prop_entity:#x}): the prop moved {moved:.1} m, the car \
         at {speed:.1} m/s after",
        game.scene.vehicles[i].spec.label
    );
    let (met, broke) = game.destruction.bodies_met;
    eprintln!(
        "prop-bodies-check: the crash rules took {met} meetings of vehicles and prop bodies, {broke} broke"
    );
    if !bodies.is_empty() && awake == 0 && moved > 0.5 && met > 0 {
        eprintln!("prop-bodies-check: PASS");
    } else {
        eprintln!(
            "prop-bodies-check: FAIL {} props as bodies, {awake} awake at rest, the prop moved \
             {moved:.1} m",
            bodies.len()
        );
    }
    Ok(())
}

#[cfg(test)]
mod disguise_check_tests {
    /// The `--disguise-check` cases pass on the game's own code.
    #[test]
    fn the_disguise_check_passes() {
        assert!(super::disguise_check());
    }

    /// The `--provoked-disguise-check` cases pass on the game's own code.
    #[test]
    fn the_provoked_disguise_check_passes() {
        assert!(super::provoked_disguise_check());
    }
}

#[cfg(test)]
mod cargo_verdict_tests {
    use super::cargo_verdict;

    // Xenia's run eg2 passes; crates that never move, or fall off driving
    // straight, fail.
    #[test]
    fn xenias_crates_pass_and_frozen_or_spilled_ones_fail() {
        let xenia = [
            ("standing", 0.0, 0.01, 0, 19),
            ("straight", 0.33, 0.52, 0, 19),
            ("hard turn", 0.54, 1.80, 3, 19),
            ("braking", 0.70, 2.36, 3, 19),
            ("standing after", 0.68, 2.68, 3, 19),
        ];
        assert_eq!(cargo_verdict(&xenia), Ok(()));
        // Block 2: they settle as physics starts (up to 0.47 m in the
        // truck's frame) and slide from the first pull-away, 4 of 19 off
        // in the hard turn: passes, however far they slid.
        let block2 = [
            ("standing", 0.3, 0.47, 0, 19),
            ("straight", 0.4, 0.9, 0, 19),
            ("hard turn", 0.6, 2.0, 4, 19),
            ("braking", 0.7, 2.2, 4, 19),
            ("standing after", 0.7, 2.2, 4, 19),
        ];
        assert_eq!(cargo_verdict(&block2), Ok(()));
        let mut spilled = xenia;
        spilled[1] = ("straight", 0.3, 0.5, 2, 19);
        assert!(cargo_verdict(&spilled).is_err());
        let mut braked = block2;
        braked[3] = ("braking", 0.7, 2.2, 6, 19);
        assert!(cargo_verdict(&braked).is_err());
        let mut emptied = block2;
        emptied[4] = ("standing after", 0.7, 2.2, 12, 19);
        assert!(cargo_verdict(&emptied).is_err());
    }
}

/// `--prop-limits-check` (it turns on `--drive`; a town: `--spawn`): 5 s
/// at rest, then a blast every half second for 20 s, each 8 m from the
/// last round her in rings 15 to 60 m out, throwing what loose props are
/// there (the disposer takes each, [`m2_engine::disposer`]). Logs how many
/// the blasts threw, the most the disposer held at once and how many it
/// took away, and the physics step's median and worst milliseconds. Then
/// the car she drives is put 12 m short of the nearest piece still lying
/// knocked loose, facing it, and driven at it for 4 s (hulls meet loose
/// pieces now): how far the piece moved. `prop-limits-check: PASS` when
/// over 40 were thrown, the disposer never held over 40, it took away at
/// least one, and the car moved the piece over half a metre; else `FAIL`.
fn prop_limits_check(
    backend: &mut WgpuBackend,
    game: &mut Game,
    fov: f32,
    aspect: f32,
    tick: f32,
) -> anyhow::Result<()> {
    use m2_math::glam::{Vec2, Vec3};
    let mut ms = Vec::new();
    let mut step = |game: &mut Game, intent: Intent, ms: &mut Vec<f32>| -> anyhow::Result<()> {
        game.step(intent, tick);
        render(backend, game, fov, aspect, None)?;
        if let Some(w) = game.scene.world.as_ref() {
            ms.push(w.physics.last_step_ms);
        }
        Ok(())
    };
    for _ in 0..(5.0 / tick) as u32 {
        step(game, Intent::default(), &mut ms)?;
    }
    ms.clear();
    // At no wheel (the check runs before `--drive` seats her): she takes
    // the nearest land vehicle standing, for the drive at the end.
    if game
        .scene
        .player
        .as_ref()
        .is_some_and(|p| p.driving.is_none())
    {
        let here = game.focus();
        let pick = game.scene.world.as_ref().and_then(|world| {
            (game.scene.vehicles.iter().enumerate())
                .filter(|(_, v)| !v.wrecked && !v.spec.is_boat())
                .filter_map(|(i, v)| {
                    let at = world.physics.vehicle_transform(v.id?)?.w_axis.truncate();
                    Some((i, at.distance(here)))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        });
        if let (Some(i), Some(p)) = (pick, game.scene.player.as_mut()) {
            p.driving = Some(i);
            p.landed = true;
            game.take_from_driver(i);
            eprintln!(
                "prop-limits-check: she takes the {} (not at a wheel)",
                game.scene.vehicles[i].spec.label
            );
        }
    }
    let centre = game.focus();
    // `fx_Explosion_Large`'s blast and its `PhysicalLink`'d frag
    // (`Explosion (RPG Frag)`), 7 m and 15 m, as the template database
    // has them, both at the blast's point.
    let blasts: Vec<(Vec3, m2_engine::weapons::Blast)> = game
        .scene
        .world
        .as_ref()
        .map(|w| {
            let db = &w.index.template_db;
            [0x8000_5695u32, 0x8000_a27b]
                .into_iter()
                .filter_map(|t| {
                    let e = db.explosions.get(&t)?;
                    Some((
                        Vec3::ZERO,
                        m2_engine::weapons::Blast {
                            template: t,
                            radius: e.radius,
                            damage: e.damage,
                            min_damage: e.least,
                            max_force: e.force,
                            key: (e.kind != 0).then_some(e.kind),
                            detail: 0,
                            arc: 0.0,
                        },
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    eprintln!(
        "prop-limits-check: each blast is {:08x?}",
        blasts.iter().map(|(_, b)| b.template).collect::<Vec<_>>()
    );
    let (mut most, mut disposed) = (0, 0);
    let every = (0.5 / tick).round().max(1.0) as u32;
    // Where the blasts go: at the bodies of their own nearest her (the
    // island's placed objects that came loose whole), so each throws
    // some (q744e: blasts on rings 15 to 60 m out threw 16 in all, short
    // of the pool's 40); the rings where there are too few.
    let targets: Vec<Vec3> = game.scene.world.as_ref().map_or(Vec::new(), |w| {
        let mut at: Vec<Vec3> = w
            .as_bodies()
            .filter_map(|(_, ids)| Some(w.physics.debris_place(*ids.first()?)?.w_axis.truncate()))
            .collect();
        at.sort_by(|a, b| a.distance(centre).total_cmp(&b.distance(centre)));
        // One blast for each spread of bodies: none closer than 6 m to the
        // last chosen.
        let mut picked: Vec<Vec3> = Vec::new();
        // The nearest, whatever the distance (q744f: none within 120 m of
        // her), at most the 40 blasts' worth.
        for p in at {
            if picked.len() < 40 && picked.iter().all(|q| q.distance(p) > 6.0) {
                picked.push(p);
            }
        }
        picked
    });
    eprintln!(
        "prop-limits-check: {} blast points at bodies near her",
        targets.len()
    );
    for i in 0..(20.0 / tick) as u32 {
        if i % every == 0 {
            // Rings 15, 30, 45 and 60 m out, 8 m between blasts.
            let n = i / every;
            let ring = 15.0 * (1 + n % 4) as f32;
            let turn = n as f32 * 8.0 / ring;
            let at = targets
                .get(n as usize)
                .copied()
                .unwrap_or(centre + Vec3::new(turn.cos(), 0.0, turn.sin()) * ring);
            let ground = game.scene.world.as_ref().and_then(|w| {
                let top = at + Vec3::Y * 200.0;
                w.physics
                    .cast_ray(top, Vec3::NEG_Y, 400.0)
                    .map(|(t, _)| top - Vec3::Y * t)
            });
            // A car's death blasts, as the game has them (q744d: the
            // alpha's old blast, `None`, pushes nothing, so what it
            // knocked loose lay where it stood and the disposer dropped
            // it unseen, and it never reached the island's bodies).
            let at = ground.unwrap_or(at);
            if blasts.is_empty() {
                game.combat.set_off(at, None);
            }
            for &(offset, b) in &blasts {
                game.combat.set_off(at + offset, Some(b));
            }
        }
        step(game, Intent::default(), &mut ms)?;
        most = most.max(game.scene.props.disposer_held());
        disposed += game.scene.props.take_disposed().len();
    }
    ms.sort_by(f32::total_cmp);
    let thrown = game.scene.props.blast_thrown_count();
    let (median, worst) = (
        ms.get(ms.len() / 2).copied().unwrap_or(0.0),
        ms.last().copied().unwrap_or(0.0),
    );
    eprintln!(
        "prop-limits-check: 40 blasts threw {thrown} props; the disposer held at most {most}, \
         took {disposed} away; physics step median {median:.2} ms, worst {worst:.2} ms"
    );
    // The car at the nearest piece lying loose.
    let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
        eprintln!("prop-limits-check: FAIL she drives nothing");
        return Ok(());
    };
    let Some(world) = game.scene.world.as_ref() else {
        eprintln!("prop-limits-check: FAIL no island");
        return Ok(());
    };
    let here = game.scene.vehicles[i]
        .id
        .and_then(|c| world.physics.vehicle_transform(c))
        .map_or(centre, |m| m.w_axis.truncate());
    // A piece lying loose (a prop's, or an island object's body), the
    // nearest with 12 m of level, open ground before it from any of eight
    // sides: the car is put on the ground there (the q744c run's car,
    // put among walls, never moved).
    let mut near: Vec<(m2_engine::DebrisId, Vec3)> = game
        .scene
        .props
        .knocked_pieces()
        .into_iter()
        .chain(
            world
                .as_bodies()
                .filter_map(|(_, ids)| ids.first().copied()),
        )
        .filter_map(|id| Some((id, world.physics.debris_place(id)?.w_axis.truncate())))
        .collect();
    near.sort_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)));
    let physics = &world.physics;
    let ground = |x: f32, z: f32, from: f32| {
        physics
            .cast_ray(Vec3::new(x, from + 20.0, z), Vec3::NEG_Y, 60.0)
            .map(|(d, _)| from + 20.0 - d)
    };
    let run = near.iter().take(60).find_map(|&(id, at)| {
        (0..8).find_map(|k| {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            let way = Vec3::new(a.sin(), 0.0, a.cos());
            let start = at - way * 12.0;
            let floor = ground(start.x, start.z, at.y)?;
            if (floor - at.y).abs() > 1.5 {
                return None;
            }
            let from = Vec3::new(start.x, floor + 0.8, start.z);
            let to = Vec3::new(at.x, floor + 0.8, at.z);
            let gap = physics
                .cast_ray(from, (to - from).normalize_or(way), 14.0)
                .map_or(f32::MAX, |(d, _)| d);
            // And the lane free of every placed object and building (a
            // ray from inside a wall doesn't see it: #740's q740d).
            let lane = (0..=10).all(|k| {
                let c = Vec3::new(start.x, floor, start.z) + way * (k as f32);
                physics.box_clear(
                    c + Vec3::new(-1.3, 0.4, -1.3),
                    c + Vec3::new(1.3, 1.8, 1.3),
                    |key| !matches!(key, m2_engine::StaticKey::Cell(_)),
                )
            });
            (gap >= 10.5 && lane).then_some((id, at, way, Vec3::new(start.x, floor, start.z)))
        })
    });
    let Some((id, at, way, start)) = run else {
        eprintln!(
            "prop-limits-check: FAIL no piece lying loose has 12 m of open ground before it ({} looked at)",
            near.len().min(60)
        );
        return Ok(());
    };
    eprintln!("prop-limits-check: the car is put at {start:.1}, 12 m short of a piece at {at:.1}");
    let yaw = way.x.atan2(way.z);
    if let Some(world) = game.scene.world.as_mut() {
        let v = &mut game.scene.vehicles[i];
        if let Some(old) = v.id.take() {
            world.physics.remove_vehicle(old);
        }
        v.id = Some(
            world
                .physics
                .add_vehicle(&v.spec, start + Vec3::Y * 0.5, yaw),
        );
    }
    let Some(car) = game.scene.vehicles[i].id else {
        return Ok(());
    };
    for _ in 0..(4.0 / tick) as u32 {
        let speed = game
            .scene
            .world
            .as_ref()
            .map_or(0.0, |w| w.physics.vehicle_speed(car));
        let intent = Intent {
            movement: Vec2::new(0.0, if speed < 12.0 { 1.0 } else { 0.0 }),
            ..Intent::default()
        };
        // Where the car is, how fast, and what its body touches (q744f:
        // the piece moved 0.0 m).
        if let Some(w) = game.scene.world.as_ref() {
            let t = ms.len();
            if t % 15 == 0 {
                let at = w
                    .physics
                    .vehicle_transform(car)
                    .map_or(Vec3::ZERO, |m| m.w_axis.truncate());
                let touching: Vec<String> = w
                    .physics
                    .vehicle_touching(car)
                    .into_iter()
                    .map(|(key, point, _)| format!("{key:?} at {point:.2}"))
                    .collect();
                eprintln!(
                    "prop-limits-check: the car at {at:.2}, {speed:.1} m/s, touching [{}]",
                    touching.join("; ")
                );
            }
        }
        step(game, intent, &mut ms)?;
    }
    let moved = game
        .scene
        .world
        .as_ref()
        .and_then(|w| w.physics.debris_place(id))
        .map_or(0.0, |m| m.w_axis.truncate().distance(at));
    eprintln!(
        "prop-limits-check: the {} driven at a piece lying loose: it moved {moved:.1} m",
        game.scene.vehicles[i].spec.label
    );
    if thrown > 40 && most <= 40 && disposed > 0 && moved > 0.5 {
        eprintln!("prop-limits-check: PASS");
    } else {
        eprintln!(
            "prop-limits-check: FAIL thrown {thrown}, held at most {most}, took away {disposed}, \
             the piece moved {moved:.1} m"
        );
    }
    Ok(())
}
