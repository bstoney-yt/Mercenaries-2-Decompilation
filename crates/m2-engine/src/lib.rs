//! The engine runtime the native game is built on.
//!
//! - [`anim`]: skeletons, clip sampling, blending and locomotion.
//! - [`assets`]: finding the install and reading models and textures from
//!   its archives.
//! - [`model`]: models and their textures uploaded to a render backend.
//! - [`world`]: the island's layout and its terrain as meshes.
//! - [`stream`]: a loader thread and the streamed island around the camera.
//! - [`technique`]: what each material shader does, by its id.
//!
//! The original plan put raw `#[repr(C)]` mirrors of the executable's
//! classes here for hooking. The engine code is encrypted and can't be
//! read, so this crate instead hosts the clean-room runtime that reads the
//! game's data directly (see `docs/alpha-roadmap.md`).

pub mod ai;
pub mod ai_anchor;
pub mod ai_board;
pub mod ai_close;
pub mod ai_cover;
pub mod ai_dither;
pub mod ai_goals;
pub mod ai_investigate;
pub mod ai_mover;
pub mod ai_plan;
pub mod ai_plan_run;
pub mod ai_sense;
pub mod ai_target;
pub mod aim_assist;
pub mod aim_sweep;
pub mod alarm_goal;
pub mod ambience;
pub mod ambience_stack;
pub mod anim;
pub mod assets;
pub mod atmosphere;
pub mod audio;
pub mod bink;
pub mod binocular_camera;
pub mod blast_cover;
pub mod blend;
pub mod blob_shadow;
pub mod boat_attack;
pub mod bone_spin;
pub mod camera_blend;
pub mod camera_clear;
pub mod camera_focus;
pub mod camera_shake;
pub mod car_ahead;
pub mod car_attack;
pub mod car_driver;
pub mod chatter;
pub mod chatter_lines;
pub mod civ_panic;
pub mod close_foliage;
pub mod coarse_log;
pub mod collision_layers;
pub mod crush;
pub mod danger;
pub mod death;
pub mod decals;
pub mod destroy_route;
pub mod disposer;
pub mod durability;
pub mod face_expression;
pub mod face_graph;
pub mod fake_wheel;
pub mod fire;
pub mod foliage_push;
pub mod gate;
pub mod gps_route;
pub mod grapple;
pub mod grapple_aim;
pub mod gun_sounds;
pub mod gunner_aim;
pub mod hand_ik;
pub mod heli_land;
pub mod heli_path;
pub mod heli_pilot;
pub mod hero_action;
pub mod hibernation;
pub mod hijack;
pub mod human_state;
pub mod infractions;
pub mod initial_velocity;
pub mod ladder;
pub mod lights;
pub mod lip_sync;
pub mod material_anim;
pub mod melee;
pub mod memory;
pub mod mind_timers;
pub mod model;
pub mod motion;
pub mod music_decks;
pub mod music_source;
pub mod node_health;
pub mod on_foot;
pub mod ordnance;
pub mod osprey;
pub mod osprey_mesh;
pub mod pad_camera;
pub mod part_runner;
pub mod particles;
pub mod partition;
pub mod path_curve;
pub mod path_follower;
pub mod path_move;
pub mod path_search;
pub mod path_trail;
pub mod ped_chat;
pub mod people_solid;
pub mod physics;
pub mod pickup;
pub mod population;
pub mod projection;
pub mod pursuit_units;
pub mod ragdoll_camera;
pub mod ragdoll_inertia;
pub mod ragdoll_launch;
pub mod read_order;
pub mod reporters;
pub mod reverb;
pub mod road_driver;
pub mod road_graph;
pub mod road_population;
pub mod road_ring;
pub mod run_over;
pub mod scatter;
pub mod screen_fade;
pub mod sea;
pub mod seat_aim;
pub mod seats;
pub mod sign_log;
pub mod social_use;
pub mod sound_gears;
pub mod sound_limits;
pub mod sound_regions;
pub mod sound_table;
pub mod spawn_fade;
pub mod spawn_sound;
pub mod spawner_look;
pub mod stagger;
pub mod stand_idle;
pub mod standin;
pub mod stimulus;
pub mod stream;
pub mod streaming;
pub mod surface;
pub mod tank_attack;
pub mod target_record;
pub mod technique;
pub mod touch_break;
pub mod tuning;
pub mod turret_way;
pub mod vehicle;
pub mod vehicle_class;
pub mod vehicle_damage;
pub mod vehicle_disguise;
pub mod vehicle_door;
pub mod vehicle_lamps;
pub mod vehicle_parts;
pub mod water_effects;
pub mod weapons;
pub mod winch;
pub mod wind_sway;
pub mod world;

pub use ai::{AiFlags, AiProfile};
pub use anim::{Animator, BoundClip, Gait, Locomotion, Pose, Skeleton};
pub use assets::{AssetError, AssetSource, DecodedTexture, Install, ModelData};
pub use atmosphere::Atmosphere;
pub use audio::{
    Category, MOVIE_GAIN, Mixer, Play, SoundBuffer, SoundLibrary, Streams, VoiceId, Voices,
};
pub use model::{
    CpuModel, GpuModel, Looks, MaterialCache, ModelParts, MorphedFace, PieceMorph, StateFx,
    StateMessage,
};
pub use physics::{
    Breakup, Character, CollisionShape, DEBRIS_BODY_MIN, DEBRIS_POINT_GRAVITY, DebrisId, Driver,
    Loose, LoosePiece, Physics, RagdollId, SentOff, StaticKey, VehicleControls, VehicleId,
};
pub use stream::{Frustum, World, WorldSettings, WorldStats};
pub use technique::Technique;
pub use tuning::VehicleTuning;
pub use vehicle::{Catalogue, CatalogueEntry, PersonModel, Rest, VehicleSpec};
pub use world::{Arming, TemplateInfo, TemplatePlacement, Templates, VehicleKind, WorldIndex};
