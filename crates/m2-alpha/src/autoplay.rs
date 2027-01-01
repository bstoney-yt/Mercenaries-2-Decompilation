//! The mission played by itself (`--autoplay`, for testing): she heads for
//! the markers the scripts put up, shoots the soldiers and blows up the
//! things they mark, gets into the vehicles they bring and drives on, all
//! with a player's moves: an [`Intent`] a tick, as the keyboard and mouse
//! give. She goes the way planned round walls, the sea and ground too
//! steep ([`Route`]). What she does is logged, so a run shows whether the
//! mission can be played through and where she got stuck. Where she makes
//! no headway for a while she hops ahead (logged too): the run goes on to
//! the later objectives, and the hops show where the way is blocked.

use m2_engine::heli_land;
use m2_engine::physics::{StaticKey, float_depth};
use m2_engine::road_graph::RoadGraph;
use m2_engine::{Physics, Templates, VehicleControls, VehicleId, VehicleSpec};
use m2_math::glam::{Mat4, Quat, Vec2, Vec3};

use crate::combat::{Combat, Trigger, Weapon};
use crate::game::{Game, can_get_out, get_out, place};
use crate::mission::{Mark, WATERLINE};
use crate::player::{Intent, Player};
use crate::route::{Mover, Route};
use crate::support::{Aim, Entry, GPS_BEACON_SET, PDA_CLOSE, PDA_OPEN, Phase};
use crate::winch_lift::{Lift, Shape};

/// How fast she turns the camera, radians a second (a quick hand on the
/// mouse).
const TURN: f32 = 5.0;
/// The camera's pitch while she runs or drives, radians.
const CRUISE_PITCH: f32 = -0.2;
/// With nothing to do, she looks at what the scripts wait for her to
/// see from within this far (metres), and from at least this far off
/// (invented: the camera rides behind her). Looking from farther left
/// the thing behind walls: in the story run's PmcCon001 she stood 60 m
/// from the hall column, outside the villa, and looked at it 1,400 s
/// without its coming on screen; it was seen from 8 m inside.
const LOOK_NEAR: f32 = 15.0;
const LOOK_FROM: f32 = 6.0;
/// One farther than [`LOOK_NEAR`] but within this (metres) she walks back
/// to first, by the way round walls: in the story run's PmcCon001 the hall
/// column's wait began while she stood 2 m from it, too near to see it,
/// and she then took up ammo and fought her way 120 m off. Invented.
const LOOK_SEEK: f32 = 300.0;
/// Close enough to a place to be there, metres. Waiting there longer than
/// this (seconds), she walks round it this far out: the scripts' region
/// may lie to a side of their marker.
const ARRIVE: f32 = 2.5;
/// An action objective's mark (`MrxTaskObjectiveAction`): she goes this
/// close (metres, flat; invented, inside the 2 m reach the scripts put its
/// prompt on with), and takes its prompt again after this long (seconds)
/// while it is still offered.
const ACTION_KIND: &str = "action";
const ACTION_ARRIVE: f32 = 1.0;
/// How far from a region's marker a spot inside the region is looked for,
/// whole metres ([`enter_point`]).
const ENTER_REACH: u8 = 20;
const ACTION_AGAIN: f32 = 5.0;
/// Driving, she gets out within this of an action's object (metres, flat;
/// invented).
const ACTION_GET_OUT: f32 = 15.0;
/// Further above or below its object than this (metres; the alpha's
/// `CONTEXT_RISE`, a floor's height) an action's prompt isn't offered.
const ACTION_RISE: f32 = 2.5;
/// Riding in the scripts' helicopter, she gets out once it has stood still
/// this long (seconds; invented, longer than the transit's fade) and her
/// next place is elsewhere.
const RIDE_STILL: f32 = 20.0;
/// Still marked this long after she got in (seconds; invented), she gets
/// out and in again.
const RIDE_AGAIN: f32 = 10.0;
const CIRCLE_AFTER: f32 = 4.0;
/// Driven to a delivery point and waiting there this long (seconds) with
/// nothing happening, she gets out (invented).
const DELIVER_AFTER: f32 = 5.0;
const CIRCLE: f32 = 6.0;
/// At a place this long (seconds) with nothing happening, she takes one
/// of the scripts' vehicles standing within this far of it (metres): a
/// vehicle they brought her.
const TAKE_AFTER: f32 = 8.0;
const TAKE_NEAR: f32 = 40.0;
/// She shoots soldiers from within this far (metres), and blows things up
/// from between these.
const SHOOT_RANGE: f32 = 35.0;
/// Shooting a target with her rifle she fires this long (seconds) of
/// every so long (invented).
const TAP_FOR: f32 = 0.12;
const TAP_EVERY: f32 = 0.5;
/// She fires on a target with her rifle once her crosshair is within this
/// much of its middle, metres (invented: half a statue's width).
const SNIPE_WIDTH: f32 = 0.4;
/// Of spots to see a target from she tries this many, then passes it over
/// for now (invented). (Going down off PmcCon031's MG platform to the
/// columns below its rail, she was caught in its yard 180 s, round 31 of
/// its thread.)
const PERCH_TRIES: usize = 4;
/// A target an emplaced gun's round that blows up flies at is left this
/// long past its flight (seconds) before another at it (invented).
const LANDS: f32 = 0.5;
/// Nothing may stand this near an emplaced gun's muzzle (metres) on its
/// way to a target, for a round that blows up (invented: past its blast).
const MUZZLE_CLEAR: f32 = 8.0;
/// From an emplaced gun she holds her aim within this of the target's
/// middle, metres across (invented: a car's width).
const MANNED_WIDTH: f32 = 1.0;
/// An emplaced gun covers a target its turn and tilt bring within this
/// (a cosine: about 1 degree).
const COVERS: f32 = 0.9998;
/// A gun fires this far under a target's top (metres), when it can't tilt
/// to its middle (invented).
const TOP_IN: f32 = 0.5;
/// A target still standing after this long of her rifle (seconds, in
/// reach) is blown up instead (invented).
const RIFLE_TRY: f32 = 20.0;
/// ...or this long, of a kind her rounds have broken before (invented:
/// PmcCon031's columns break to about a second of them).
const RIFLE_RETRY: f32 = 5.0;
/// Targets that rounds break she shoots from within this far (metres;
/// invented, the ranges' furthest statues from their towers: PmcCon034's
/// Easy9, 151 m from where she shoots on the HQ's roof).
const SNIPE_RANGE: f32 = 170.0;
/// Shooting a target with her rifle she fires this long (seconds) of
/// every so long (invented). TAP_FOR: f32 = 0.12; TAP_EVERY: f32 = 0.5;
const BLAST_RANGE: (f32, f32) = (15.0, 45.0);
/// With nothing to blow things up with, she mans an emplaced gun this
/// near her (metres) that is this near the target (invented).
const MAN_SEEK: f32 = 80.0;

/// Where she sets a beacon on her PDA's map: the nearest of the contract's
/// live markers (not a job's), as a player sets it on where the contract
/// sends her.
fn beacon_mark(marks: &[Mark], from: Vec3) -> Option<&Mark> {
    marks
        .iter()
        .filter(|m| m.alive && !m.secondary)
        .filter(|m| matches!(m.kind.as_str(), "action" | "deliverable" | "destroy"))
        .min_by(|a, b| {
            from.distance_squared(a.at)
                .total_cmp(&from.distance_squared(b.at))
        })
}

/// Whether target `g` is a prop that rounds break (its template's damage
/// row takes her round's kind, with health to wear: the ranges' targets):
/// shot with her rifle rather than rockets or C4 (PmcCon033 round 11: C4
/// on each pistol-range target, 116 s against its 90 s to beat).
///
/// Her round is her rifle's own, as the game wears props by it
/// ([`crate::destruct`]: the round's damage times its `DamageKey`'s
/// column of the target's row): the Anti-Material Rifle's key is not a
/// `Bullet` (from samples: `0cce918f`, 90 damage), and PmcCon034's bonus
/// statue (`_pmcoutpost_statueSolanobust_lowHP`, health 5) takes 0.1 of
/// it, 9 a round, where it takes 0.025 of a `Bullet`: judged by the
/// `Bullet` column it was passed over as unworn, and its time cut
/// (`_MinusTime`) was never had (sniper3, 11-27). It is shot when its row
/// takes at least [`ROUNDS_TAKEN`] of her round, or a clip of hers breaks
/// it.
fn takes_rounds(game: &Game, g: u32) -> bool {
    let (Some((p, _)), Some(w)) = (game.scene.props.get(g), game.scene.world.as_ref()) else {
        return false;
    };
    let db = &w.index.template_db;
    let Some(d) = db
        .durability
        .get(&p.template)
        .filter(|d| !d.invincible && d.health > 0.0)
    else {
        return false;
    };
    if game.scene.props.sturdy.contains(&g) {
        return false;
    }
    let rifle = &game.combat.rifle;
    let kind = crate::combat::round_kind(rifle.ammo.and_then(|a| a.key));
    let scale = db
        .modifiers
        .get(&p.template)
        .zip(db.damage.as_ref())
        .and_then(|(&row, t)| t.scale(row, kind))
        .unwrap_or(0.0);
    let damage = rifle.ammo.map_or(rifle.damage, |a| a.damage);
    worn_by_rounds(scale, damage, d.health, rifle.clip)
}

/// Whether a target whose row takes `scale` of a round doing `damage`,
/// with `health`, is worn by rounds: it takes at least [`ROUNDS_TAKEN`] of
/// each, or `clip` of them break it (the clip's length invented as the
/// bound: what she fires before she reloads).
fn worn_by_rounds(scale: f32, damage: f32, health: f32, clip: u32) -> bool {
    scale >= ROUNDS_TAKEN || (scale > 0.0 && damage * scale * clip.max(1) as f32 >= health)
}

/// A target takes at least this much of a `Bullet`'s damage for her to
/// shoot it rather than blow it up (invented: PmcCon031's columns take a
/// little of rounds and stood through 240 s of her rifle, round 12; the
/// pistol range's targets take all of them).
const ROUNDS_TAKEN: f32 = 0.5;

/// She keeps to the target she is blowing up unless another is this much
/// nearer, metres (invented).
const KEEP_TARGET_BY: f32 = 10.0;
const MANNED_REACH: f32 = 90.0;
/// An emplaced gun this near her (metres) is manned whatever she carries
/// (invented).
const GUN_BY: f32 = 8.0;
/// ...if its rounds blow up and the target is this near it, metres
/// (invented: PmcCon031's flung cars stand up to 150 m from its recoilless
/// rifle, and she ran after them on foot, round 26 of its thread).
const BLAST_GUN_REACH: f32 = 170.0;
/// With the grenade launcher, whose rounds reach about 40 m.
const LOB_RANGE: (f32, f32) = (12.0, 32.0);
/// What only a support strike brings down (the first contract's gates)
/// she calls the bomb on from between these (metres): out of its frag's
/// reach, and near enough that the satellite's view (5 m/s) is soon over
/// it; she confirms the view within this of the target (metres).
const CALL_FROM: (f32, f32) = (crate::combat::BOMB_FRAG.0 + 8.0, 90.0);
const ON_SPOT: f32 = 0.5;
/// A tank's cannon reaches this far, metres.
const CANNON_RANGE: f32 = 90.0;
/// She fires once aimed this long (seconds) and this close (radians); a
/// turret must be this close to the camera's heading too.
const STEADY: f32 = 0.35;
const ON_TARGET: f32 = 0.03;
const TURRET_ON: f32 = 0.05;
/// Soldiers fighting her within this far are dealt with first, metres.
const DEFEND: f32 = 30.0;
/// With a countdown of the scripts' running she fights back only within
/// this (metres), and hurries this long after its last tick (seconds; the
/// countdown cues a tick each minute, from the logs). Invented.
const DEFEND_HURRIED: f32 = 12.0;
/// Places to deliver to that she leaves until the others are done.
/// OilCon002's posts: its 15 minutes start at the second, and post C, the
/// nearest the kidnappers' vans, last beat them in every round (6 of 6);
/// post B last lost them (round 5 here, 657 s on its leg). Invented: the
/// order is hers to choose.
const SAVE_FOR_LAST: &[&str] = &["oilcon002_loc_postC"];
const HURRY_FOR: f32 = 65.0;
/// Racing, she drives straight at the checkpoint while she has gained on
/// it within this long, seconds; else round what is in the way.
const RACE_STRAIGHT_FOR: f32 = 2.0;
/// Flying a helicopter (bot tuning, not the game's): how high she keeps
/// over the ground under her, metres; how high over a place she comes
/// down to within [`FLY_DESCEND`] of it (flat metres); her top speed
/// over the ground (m/s) and how quickly she wants to close a gap (per
/// second); the speed error a full stick answers (m/s); the height band
/// she holds without climbing or sinking (metres); and the most she
/// climbs to over the ground below her (the climb guard: round 38's
/// AllCon002 Coanda climbed to 62 km with the jump key held as a brake).
const FLY_CLEAR: f32 = 20.0;
const FLY_OVER: f32 = 5.0;
const FLY_DESCEND: f32 = 60.0;
const FLY_SPEED: f32 = 30.0;
const FLY_GAIN: f32 = 0.5;
const FLY_STICK: f32 = 5.0;
const FLY_BAND: f32 = 2.0;
const FLY_CEILING: f32 = 150.0;
/// Seated in a helicopter this long with no race to fly, she gets out
/// (seconds): the scripts post a race's objective a tick or so after
/// seating her (AllCon008 on the 12-14 nightly).
const FLY_SEATED_FOR: f32 = 3.0;
/// Aimed this long (seconds) with something in the way, she goes where she
/// can see her target from: on rings this far out (metres), no higher or
/// lower than she stands by more than this if she can (metres).
const BLOCKED: f32 = 4.0;
const VANTAGE_RINGS: [f32; 5] = [6.0, 10.0, 15.0, 20.0, 26.0];
/// A soldier she fought back with no clear shot and nowhere better to see
/// them from is left be this long, seconds, as are those within this of
/// where they stood, metres (round 3 here: 600 s aiming at one 21 m down a
/// cliff from her). Invented.
const LEAVE_UNSEEN: f32 = 60.0;
const UNSEEN_NEAR: f32 = 3.0;
/// A laser-guided strike (the bunker buster) is called from a spot on
/// these rings round its target (metres, out of the bomb's reach and
/// within the call's), with a clear line to within this of the
/// target's middle (metres, its own body), and not again sooner than
/// this (seconds) after a call. Invented, as is [`LASER_WALK`].
const LASER_RINGS: [f32; 4] = [30.0, 40.0, 55.0, 70.0];
const LASER_SHORT: f32 = LASER_NEAR;
const LASER_AGAIN: f32 = 20.0;
/// After her laser marks a spot she waits this long for its bomb before she
/// calls again, seconds (invented).
const LASER_FLIGHT: f32 = 60.0;
/// Her laser still on this long after its bomb was called, with what she
/// lases still standing: the bomb has come and not felled it (ChiCon001
/// on the 12-15 nightly: down 5 s after the lock, 30 m short, and the
/// laser held on for 245 s more). Invented.
const LASER_HELD: f32 = 20.0;
/// How long she makes for one such spot before trying another (seconds).
const LASER_WALK: f32 = 40.0;
/// The laser counts as on its target within this of it (metres), and
/// off it this long (seconds) she looks for another spot. Invented.
const LASER_NEAR: f32 = 12.0;
const LASER_OFF: f32 = 3.0;
const LASER_TRIES: u32 = 3;
/// The contract's nuke (PmcCon004) is lased only where its beam ends
/// within this of the target's own place across the ground (metres): the
/// script wants the burst within 20 m of it, measured flat, and a miss
/// cancels the contract. Less than the script's, for the bomb's own error
/// (tuning, as are its rings: out of the burst's 50 m).
const NUKE_NEAR: f32 = 14.0;
const NUKE_RINGS: [f32; 5] = [58.0, 64.0, 70.0, 76.0, 84.0];
/// A bunker buster's laser on what only that brings down ([`only_buster`])
/// has to end on its own body: within this of its model's box when she
/// picks the point (metres), a little more while the beam is held on it.
/// Invented.
const BODY_MARK: f32 = 0.5;
const BODY_HELD: f32 = 1.5;
/// Blowing something up, in range this long (seconds) without a shot
/// (something in the way, or her aim never settling), she goes where she
/// can fire from: on rings this far out (metres), inside the rockets' and
/// the grenades' ranges. Invented.
const BLAST_BLOCKED: f32 = 8.0;
const BLAST_RINGS: [f32; 4] = [20.0, 26.0, 32.0, 38.0];
const LOB_RINGS: [f32; 3] = [16.0, 22.0, 28.0];
/// A shot meeting something within this of what she is blowing up meets
/// the thing itself (metres; a truck's half length and more). Invented.
const BLAST_BODY: f32 = 6.0;
/// Out of rockets, she sets C4 on what she is blowing up: thrown from
/// within this (metres), set off from at least this far (metres) or once
/// she has been going this long (seconds). Invented.
const PLANT_FROM: f32 = 4.0;
const PLANT_SAFE: f32 = 18.0;
const PLANT_AWAY: f32 = 12.0;
/// A prompt at her goal is taken again after this long (seconds) if it is
/// still offered. Invented.
const PRESS_AGAIN: f32 = 3.0;
/// A spot to fire from more than this above or below her once she is
/// over it is one she can't get to (metres). Invented.
const SPOT_RISE: f32 = 2.5;
/// Rings (metres) round her looked on for a way out of the water.
/// Invented.
const LANDING_RINGS: [f32; 6] = [6.0, 12.0, 24.0, 48.0, 96.0, 192.0];
/// Ground this far (metres) over the water is out of it. Invented.
const LANDING_DRY: f32 = 0.3;
/// How far (metres) short of a way out, towards her, the water must be
/// shallow enough to stand in. Invented.
const LANDING_WADE: f32 = 2.0;
/// How deep the water there may be, metres (invented: about where she
/// wades rather than swims, as the swim rule gives no depth of its own).
const LANDING_WADE_DEEP: f32 = 0.68;
/// Ways out she doesn't get out at before she is hopped out. Invented.
const STRANDED_HOP: u32 = 2;
/// A thing to blow up lower than this (metres) over the waterline is on
/// the water. Invented.
const AFLOAT: f32 = 3.0;
/// Ground this far (metres) below her feet a step ahead is a drop she
/// doesn't step closer over. Invented.
const LEDGE_DROP: f32 = 3.0;
/// Seconds with no headway towards a spot to fire from before she tries
/// another (short of the hop's). Invented.
const SPOT_GIVE_UP: f32 = 20.0;
/// Searches finding nowhere to fire from before she goes for another of
/// the things to blow up, and for how long (seconds). Invented.
const PASS_AFTER: u32 = 3;
const PASS_FOR: f32 = 180.0;
/// A vehicle's cannon in range of her goal this long (seconds) without
/// bringing it down, she gets out. Invented.
const CANNON_GIVE_UP: f32 = 30.0;
/// Sooner (seconds) when the gun is at its stop with the goal beyond it.
/// Invented.
const CANNON_BEYOND: f32 = 4.0;
const VANTAGE_CLIMB: f32 = 3.0;
/// Driving: she eases off within this far of a place (metres) above this
/// speed (m/s); stuck this long (seconds), she backs out for this long.
/// How far ahead a driver looks for a clear way: this much, plus this
/// many seconds at its speed, at most this (metres); how far either side
/// of the heading it looks (radians); and how flat a surface must be
/// (its normal's height) not to be a wall.
const WAY_AHEAD: f32 = 6.0;
const WAY_TIME: f32 = 1.5;
const WAY_MOST: f32 = 25.0;
const WAY_FAN: f32 = 1.4;
const WALL: f32 = 0.8;
const SLOW_NEAR: f32 = 30.0;
const SLOW: f32 = 7.0;
const STALL: f32 = 2.0;
/// Seconds standing still on its side or its roof before she gets out of
/// her vehicle, to right it with a blow ([`crate::combat::overturned`]).
/// There is no key for it: the 360 has none (bot tuning).
const ON_ITS_SIDE: f32 = 2.0;
/// She bashes an overturned vehicle from this near its middle, over half
/// its length (metres, under a blow's 1.3 m reach; bot tuning).
const BASH_FROM: f32 = 0.5;
/// The ground this far below the vehicle 10 m on is a crest she slows for
/// (metres; invented), above [`CREST_SPEED`] (m/s; invented): the Monster
/// Truck took the strip mine's rock field at 25.5 m/s.
const CREST_DROP: f32 = 2.0;
const CREST_SPEED: f32 = 12.0;
const REVERSE: f32 = 1.5;
/// A stall within this of the last one, metres, is the same spot again:
/// she backs out the other way, and further, each time (invented: as a
/// player stuck at a corner tries the other side).
const STALL_SAME: f32 = 8.0;
/// Seconds more she backs out for each stall in a row at one spot, and
/// the most stalls counted.
const REVERSE_MORE: f32 = 1.0;
const STALL_REPEATS: u32 = 3;
/// A loose body (a prop, a piece of a building) she stalls against is
/// kept out of when it rises this far above the floor of her vehicle,
/// metres; lower, it is ground under her (invented).
const LOOSE_RISE: f32 = 1.0;
/// No headway (a metre closer) for this long, seconds: she jumps and
/// sidesteps; for this long, she hops this far ahead (metres).
const STUCK: f32 = 3.0;
const SIDESTEP: f32 = 1.2;
const HOP_AFTER: f32 = 25.0;
const HOP_AFTER_BOAT: f32 = 8.0;
/// Racing, she hops after this long without headway (seconds), and backs
/// out of what she ran into after this long stalled against it. A race
/// leg gives 10 s (MecCon001's `nAddTime`, from the scripts); MecCon001
/// r2 lost 4 to 9 s a leg at each of its stalls and was cancelled at
/// checkpoint 5 of 28. Invented.
const RACE_HOP_AFTER: f32 = 5.0;
const RACE_STALL: f32 = 1.0;
/// Standing still this soon (seconds) after she took the wheel is no
/// stall (bot tuning).
const PULL_AWAY: f32 = 3.0;
/// On foot this near the place she is after (metres), she hops as soon as
/// a boat does (invented).
const HOP_NEAR: f32 = 40.0;
/// A place more than this over the sea is ashore, for a boat, which goes
/// for the water this far short of it, metres (invented).
const ASHORE: f32 = 1.5;
const SHORT_OF_SHORE: f32 = 6.0;
const HOP: f32 = 25.0;
/// Coming closer counts towards the hop only once she has also gone this
/// far (metres) from where she last did: the way's length wobbles by a
/// few metres as it is planned again while she stands still (round 98's
/// 1 to 6 m put her hop off by up to a minute twice).
const HEADWAY_MOVE: f32 = 4.0;
/// A hop along her way goes at least this far, metres; a way ending
/// nearer than that is passed over for the place itself.
const HOP_LEAST: f32 = 8.0;
/// On foot this long (seconds) without coming [`WANDER_NEARER`] metres
/// nearer where she walks to, as the crow flies, she hops on, however much
/// she walks meanwhile; a place that moves less than [`WANDER_SAME`] is
/// the same place (invented).
const WANDER: f32 = 20.0;
const WANDER_NEARER: f32 = 3.0;
const WANDER_SAME: f32 = 5.0;
/// Walking without coming nearer, she passes one road point over for the
/// next; still within this (metres, flat) of where she did, she hops
/// instead of passing another (invented: wider than an HQ's grounds' ways
/// in, narrower than [`WANDER`] seconds on a road take her).
const WANDER_LEFT: f32 = 60.0;
/// A hop lands on the ground found from this far above the way's height
/// there, down to this far below it, metres; else on the highest there.
const HOP_ABOVE: f32 = 3.0;
const HOP_BELOW: f32 = 10.0;
/// A ride she has had is taken again for places further than this (flat,
/// [`worth_a_ride`]) when it stands within the second distance, metres.
const RIDE_FOR: f32 = 120.0;
const RIDE_NEAR: f32 = 40.0;
/// One of the scripts' vehicles she hasn't driven is taken from this far,
/// metres: they brought it for her.
const RIDE_FRESH: f32 = 150.0;
/// An outpost no further than this (metres, across the ground; invented) is
/// walked to. ChiCon050's is 655 m off: on foot she was there in 74 s. In the
/// client's own truck she ran its soldiers over, who then fought her, or left
/// it by the flag, where a grenade set it off beside her
/// (`docs/autoplay-long-walks.md`). One that was farther when she set out
/// for it is driven to from nearer too ([`Autoplay::far_outpost`]).
const OUTPOST_ON_FOOT: f32 = 1000.0;
/// For an outpost further than [`OUTPOST_ON_FOOT`] or a person further than
/// [`RIDE_FOR`], she sets out for an empty vehicle no farther than this share
/// of the way there (invented: 150 m back for a place 160 m off saves
/// nothing).
const RIDE_SHARE: f32 = 0.5;
/// A vehicle coming the other way within this far ahead (metres) and this
/// far either side of her line (metres) has her swerve this far to the
/// right of her way (radians) and ease off (invented).
const ONCOMING_AHEAD: f32 = 35.0;
/// On foot she fights no nearer than this to a vehicle with goods riding
/// on it, metres (invented: past a soldier's grenade thrown at her
/// landing a few metres off).
const CARGO_CLEAR: f32 = 15.0;
/// What a vehicle stuck on is kept out of with this much room round it,
/// metres; not what is wider than this (a building's whole batch).
const AVOID_ROOM: f32 = 2.0;
const AVOID_LARGEST: f32 = 40.0;
/// Held by the ground alone, she keeps out of this square (half its side,
/// metres) this far ahead of her vehicle's middle (invented).
const TERRAIN_HALF: f32 = 3.0;
const TERRAIN_AHEAD: f32 = 4.0;
/// Vehicles going slower than this, m/s, within this of her, metres, are
/// kept out of on her ways (invented).
const PARKED_SPEED: f32 = 1.0;
const PARKED_NEAR: f32 = 400.0;
/// With goods on board she gives way to a vehicle coming within this of
/// hers, metres, within this many seconds (invented).
const CROSS_CLOSE: f32 = 5.0;
const CROSS_SECONDS: f32 = 3.0;
/// Soldiers fighting her within this of a truck with goods on it, itself
/// within [`CARGO_NEAR`] of her on foot, are dealt with before she drives
/// it, metres (invented).
const CARGO_GUARD: f32 = 60.0;
const CARGO_NEAR: f32 = 100.0;
/// She clears them for at most this long, seconds (invented).
const GUARD_MOST: f32 = 90.0;
const ONCOMING_SIDE: f32 = 3.0;
const ONCOMING_SECONDS: f32 = 3.0;
/// In a boat, as far as she goes in this long, and what goes slower than
/// this (m/s) counts as standing (invented).
const BOAT_AHEAD_SECONDS: f32 = 5.0;
const CRAWLING: f32 = 3.0;
/// She steers round a vehicle standing within this ahead, metres
/// (invented).
const AHEAD_STANDING: f32 = 20.0;
const SWERVE: f32 = 0.35;
/// Waiting this long (seconds) in a vehicle she drove to a place to
/// deliver, she gets out of it.
const EXIT_AFTER: f32 = 4.0;
/// With goods riding on her vehicle she drives no faster than this, m/s
/// (invented: about 40 km/h).
const LADEN_SPEED: f32 = 11.0;
/// A vehicle of no more health than this is driven as if laden. Invented.
const FRAIL: f32 = 60.0;
/// And no faster than this in one, m/s: round 21 ran the 50-health
/// Devastator into a UP truck at 11 m/s (62 damage). Invented.
const FRAIL_SPEED: f32 = 6.0;
/// She takes an action the scripts offer within this of its object,
/// metres (a context action's reach is a few metres; within 1.5 m she
/// stalled against the body, GurCon002 round 14), and no farther than
/// this share of the action's own reach: the game offers it only inside
/// that reach (from the 360 code: the per-frame pick of context actions,
/// 0x82207538, compares the squared distance to the object with the
/// reach squared), so stopping between the two waits forever (story run
/// b3j: 2.46 m from the UP HQ entrance, reach 2, for 80 minutes). The
/// share is invented.
const USE_FROM: f32 = 2.5;
const USE_INSIDE: f32 = 0.8;
/// Driving, she gets out this near an outpost's flag (metres), to walk
/// the rest.
const FLAG_ON_FOOT: f32 = 15.0;
/// Out of a vehicle without a cannon this far from a target, metres.
const GET_OUT: f32 = 40.0;
/// Within this far of a vehicle's door she presses to get in, metres;
/// presses are this far apart, seconds (a press gets her in or out).
const DOOR: f32 = 2.5;
/// She presses at her way in once the camera looks within about 35
/// degrees of it (the cosine; invented).
const FACE_DOOR: f32 = 0.82;
/// Times she gets back out of a vehicle she is to drive and finds herself
/// in another seat of, before she rides on as she is (invented).
const WRONG_SEATS: u32 = 3;

/// How near (flat) her vehicle's door she presses to get in: within the
/// door entrance's reach, `UseDistance` + 1 m ([`m2_engine::seats`]), less
/// 0.6 m for her height over the hardpoint; [`DOOR`] for a vehicle without
/// entrance data.
fn door_reach(spec: &m2_engine::vehicle::VehicleSpec) -> f32 {
    let door = way_in(spec);
    spec.entrances
        .iter()
        .find(|(_, at)| door.is_some_and(|d| at.distance(d) < 0.01))
        .map_or(DOOR, |(e, _)| {
            (e.params.use_distance + m2_engine::seats::SEARCH_PAD - 0.6).clamp(0.3, DOOR)
        })
}

/// Where (model space) she goes to get in at the wheel: the first of the
/// vehicle's entrances the driver's seat has a `CanEnter` row for, as
/// the 360 seats her by the entrance she uses (0x8229A1C8,
/// [`m2_engine::seats::seat_for_entrance`]); else its door marker. The
/// driver's door marker is the seat's way *out* (its first `CanExit`
/// row), which on the Piranha is `bb7635ae`, an exit no seat is got in
/// by: the sweep's GurCon003 pressed there for 1,500 s with "no seat".
fn way_in(spec: &m2_engine::vehicle::VehicleSpec) -> Option<Vec3> {
    way_in_of(spec.seating.as_deref(), &spec.entrances, spec.door)
}

/// Whether she rides vehicle `i` in a seat other than its driver's while
/// its driver's seat, one she may use, is empty: nobody will drive it.
fn wrong_seat(game: &Game, i: usize) -> bool {
    let (Some((j, seat)), Some(v)) = (game.ride, game.scene.vehicles.get(i)) else {
        return false;
    };
    let ride = crate::ride::Ride::of(v);
    j == i && seat_off_the_wheel(ride, seat)
}

/// [`wrong_seat`] of a vehicle's seats as `ride` has them, her in `seat`.
fn seat_off_the_wheel(ride: crate::ride::Ride<'_>, seat: u32) -> bool {
    let Some(s) = ride.seating else {
        return false;
    };
    let Some(d) = s.driver() else {
        return false;
    };
    let wheel = &s.seats[d];
    wheel.name != seat && wheel.player_use && ride.rider(wheel.name).is_none()
}

/// [`way_in`] of a vehicle's seat data, its entrances (model space) and
/// its door marker.
fn way_in_of(
    seating: Option<&m2_engine::seats::VehicleSeats>,
    entrances: &[(m2_engine::seats::Entrance, Vec3)],
    door: Option<Vec3>,
) -> Option<Vec3> {
    let into = seating.and_then(|s| {
        let d = s.driver()?;
        s.seats[d]
            .rows
            .iter()
            .filter(|r| r.can_enter)
            .find_map(|r| entrances.iter().find(|(e, _)| e.name == r.link_name))
            .map(|&(_, at)| at)
    });
    into.or(door)
}
/// A soldier whose foe is within this of someone following her (metres)
/// is going for them (invented: `foe_at` is where that foe stood when the
/// soldier last looked).
const LED_NEAR: f32 = 2.0;
/// Within this of a crewed vehicle's middle she starts its hijack,
/// metres (invented; m2-alpha's `HIJACK_REACH` is 6).
const HIJACK_NEAR: f32 = 5.0;
/// With another entrance nearer her than her vehicle's door she steps to
/// this far out from the door (metres, invented).
const DOOR_OUT: f32 = 0.3;
const PRESS_GAP: f32 = 1.5;
/// Fallen this far under the ground (metres: a hole where the island
/// hadn't streamed in yet), she is put back on it.
const UNDER: f32 = 5.0;
/// Going down this fast (m/s) a driven vehicle's fall is logged.
const FALLING: f32 = 8.0;
/// From further than this from a place (metres), she goes the way planned
/// to it ([`Route`]): in cells this size on foot and driving (metres),
/// over ground up to this steep on foot, on wheels and on tracks; planned
/// again every this long (seconds: the island streams in as she goes),
/// when the place moves this far or she strays this far off it (metres).
/// She heads for a point this far on along it, plus this many seconds at
/// her speed, at most this (metres); taken to run at this speed (m/s).
const PLAN_FROM: f32 = 25.0;
const FOOT_CELL: f32 = 2.0;
const DRIVE_CELL: f32 = 4.0;
const ON_FOOT: f32 = 40f32.to_radians();
const ON_WHEELS: f32 = 22f32.to_radians();
const ON_TRACKS: f32 = 27f32.to_radians();
const REPLAN: f32 = 20.0;
/// And when a vehicle comes to stand within this of her, metres, so long
/// as this long has gone by, seconds (invented).
const STANDING_FRESH: f32 = 150.0;
const REPLAN_SOONEST: f32 = 2.0;
const REPLAN_MOVED: f32 = 5.0;
/// A place farther than this, flat, is gone to by road, metres: she heads
/// for a road point on the way ([`m2_engine::road_graph`]) this far ahead
/// of her, getting on and off within the reach; the way is found again
/// once the place moves or she strays this far (metres). PmcCon004's base
/// is 4.6 km from the contract's start, over hills the ground's way never
/// crossed (its ground way ended 1.7-2.2 km short). Invented numbers.
const ROAD_FROM: f32 = 800.0;
/// Once on her way by road, she keeps to it until the place is this near,
/// flat, metres, so a place about [`ROAD_FROM`] off doesn't flip her
/// between the road and the straight way each tick (PmcCon001 from the PMC's
/// start, story run: 1,081 ways by road found in 2,900 s on a beach 796 to
/// 800 m from the villa, and no headway). Invented.
const ROAD_UNTIL: f32 = 500.0;
const ROAD_REACH: f32 = 400.0;
const ROAD_AHEAD: f32 = 120.0;
const ROAD_REPLAN: f32 = 250.0;
/// With no road within [`ROAD_REACH`] of her, the way by road is looked
/// for again with roads this far off (metres): its first road point is
/// then reached by the ground's way (story runs b3f/b3h: 0 roads within
/// 400 m of (3219, -2005) on the PMC HQ's hillside, and a way with its
/// first point 317 m off from where she stalled). Invented.
const ROAD_REACH_WIDE: f32 = 1500.0;
/// She has come to the road point she heads for this near it (metres);
/// till then it stays hers. Invented.
const ROAD_ARRIVE: f32 = 40.0;
/// With goods riding on her vehicle she keeps to the road itself: straight
/// on only as far as the road between stays within this of that line, and
/// a road point is come to within this of it (metres). Invented: about a
/// lane, and a truck's length.
const LADEN_ROAD_SIDE: f32 = 3.0;
const LADEN_ROAD_ARRIVE: f32 = 8.0;
/// A hop that would put her back within this of where her last hop
/// started (metres), from within this of where it ended, is the two of
/// them hopping her to and fro (story run b3h: 297 hops between (2872,
/// -1493) and (2851, -1507) for 3000 s). Invented.
const OSCILLATE_NEAR: f32 = 5.0;
const STRAYED: f32 = 15.0;
const LOOK_AHEAD: f32 = 5.0;
const LOOK_TIME: f32 = 0.6;
const LOOK_MOST: f32 = 20.0;
const RUN: f32 = 6.0;
/// A boat's way keeps this much water under its keel, metres. Stuck, a
/// boat is put afloat over water that deep: on its way, back towards it
/// in steps this long, or this far to either side of it (metres).
const UNDER_KEEL: f32 = 0.6;
const AFLOAT_STEP: f32 = 5.0;
const AFLOAT_SIDES: [f32; 5] = [0.0, -8.0, 8.0, -16.0, 16.0];
/// Rays looking for open water start this far over the sea, metres (over
/// rocks standing out of it).
const OVER_WATER: f32 = 30.0;
/// A way planned this much longer than the straight one is logged, at
/// most every this long (seconds).
const ROUNDABOUT: f32 = 1.15;
const LOG_WAY: f32 = 30.0;
/// A supply crate down within this far (metres) is opened before going on,
/// standing this far from its side (with a bash's 1.8 m reach), turned to
/// it within this much (radians); one not open after this many seconds is
/// left. The crates are the deliveries' and land where the scripts call
/// her: in the real game's first contract she smashes the weapon crate
/// (1:18) before the beach guards (1:26); here the guards can draw her
/// 100 m up the beach before it lands (from the recordings; she still
/// fights back first when they're within [`DEFEND`]).
const OPEN_NEAR: f32 = 250.0;
/// With the launcher empty, rockets lying within this far (metres) are
/// fetched, those the layers placed too. Invented.
const RESTOCK_NEAR: f32 = 150.0;
/// With things still to blow up, a place to deliver to or something to use
/// (a tank to hijack), other pickups are fetched only within this (metres);
/// one she stands over this long (seconds, the walk to it not counted) that
/// doesn't come with the key is left. Invented.
const BUSY_NEAR: f32 = 30.0;
const TAKE_AT: f32 = 10.0;
/// She keeps to the pickup she is fetching unless another is this much
/// nearer, metres. Two an equal way off had her change between them every
/// 7.5 s, each change starting her counts anew, and no hop came for 100 s
/// (PmcCon001 on the 12-28 nightly). Invented.
const KEEP_PICKUP_BY: f32 = 2.0;
/// A vehicle she goes for and hasn't got into in this long (seconds) is
/// left. Invented.
const BOARD_FOR: f32 = 90.0;
/// A way on foot to a parked vehicle's door that ends farther short of it
/// than this (metres, flat) doesn't get there: the vehicle itself can stand
/// on the last cells ([`FOOT_CELL`]). Invented.
const DOOR_SHORT: f32 = 5.0;
const OPEN_FROM: f32 = 0.9;
const OPEN_FACING: f32 = 0.2;
const OPEN_FOR: f32 = 45.0;
/// A vehicle being brought to a drop point this near (metres) is waited
/// for this far from it (metres).
const AWAIT_REACH: f32 = 300.0;
const AWAIT_FROM: f32 = 15.0;
/// She looks at her PDA at least this long before shutting it, at most
/// this long (seconds).
const PDA_LOOK: f32 = 2.0;
const PDA_MOST: f32 = 15.0;
/// She opens it this long after the scripts begin waiting for that
/// (seconds): they put its prompt up two seconds after taking the last
/// line down (round 96), and she reads it first.
const PDA_PROMPT: f32 = 3.0;
/// Seconds between lines saying how she is getting on.
const REPORT: f32 = 15.0;
/// Under the place she is after but this far below it (metres: a prisoner
/// on a roof, ChiCon001's party official 56 m up), for this long
/// (seconds), she hops up there, logged as a hop: a player would land a
/// helicopter or grapple up.
const UNDER_BY: f32 = 4.0;
/// A building to destroy this near (metres, flat) under one she is to
/// reach is left standing meanwhile.
const HOLDS_UP: f32 = 20.0;
/// ...when they stand this much higher than its foot, metres (invented:
/// PmcCon033 round 5, she stood 0.1 m above the range's targets on the
/// same floor and left them standing as if on their roof).
const HOLDS_UP_RISE: f32 = 2.0;
/// She stands on a building to destroy when her feet are within this of
/// the top of its box, metres (invented). Beside it she doesn't: at a wall
/// of VzaCon001's second gate its whole box counted, the gate was left
/// standing as under her feet, and she had nothing to do for 680 s.
const STANDS_ON: f32 = 1.0;
/// Standing on the last thing to destroy she steps this far (metres,
/// invented) past its box, to bring it down from there.
const STEP_OFF: f32 = 6.0;
/// On foot she waits for one following her whom she has lost before on
/// this contract, once they fall this share of their role's `MaxDistance`
/// behind, until they are within the lesser share: past the whole of it
/// they give up (0x822D12A8). OilCon001 on the 12-28 nightly: she outran
/// the executive's 30 m five times in 40 s. One never lost is led as
/// before. The shares are invented; the limit is the role's.
const LED_WAIT: f32 = 0.6;
const LED_GO: f32 = 0.4;
/// One she waits for who comes no nearer for this long (seconds, invented)
/// is not waited for again until they have caught up.
const LED_STUCK: f32 = 8.0;
/// Driving up to one who followed her and was lost, she stops this near
/// (metres) and gives them this long (seconds), from [`ACTION_GET_OUT`]
/// on, to follow again before she gets out: `MrxFollow` takes them up
/// again within 15 m. Both invented.
const PICK_UP_NEAR: f32 = 10.0;
const PICK_UP_FOR: f32 = 5.0;

/// One following her left this far behind (metres) this long (seconds)
/// is brought to her: a test driver's shortcut, logged, for ways the
/// alpha has no means of (a VIP off a roof, which a player lifts off by
/// helicopter).
const LEFT_BEHIND: f32 = 30.0;
const LEFT_FOR: f32 = 20.0;
/// And so is one this far off once she has waited at a place this long
/// (metres, seconds): OilCon002's hostage, wanted within 15 m of the
/// rescue site, stood 25 m back past a wall she hopped (round 8 here,
/// 2300 s). Invented.
const LEFT_AT_PLACE: f32 = 8.0;
const WAITED_FOR: f32 = 10.0;
const UNDER_FOR: f32 = 6.0;
/// An outpost to capture (`HUD_objective_outpost` on its capture point):
/// she goes within this far (metres) and calls in the soldier delivery
/// she holds (the outpost gives her one of its attackers' free,
/// `Outpost.GetFreebieName`), at most once in this long (seconds), and
/// stands by while their soldiers take the point.
const OUTPOST_NEAR: f32 = 20.0;
const DELIVERY_AGAIN: f32 = 60.0;
/// She throws a delivery's designator once facing where it is to land
/// within this, radians. Invented.
const FACE_THROW: f32 = 0.15;
/// She calls in a delivery for a place this near it (its designator
/// thrown from here lands well inside a 30 m drop zone), and keeps at the
/// call while this near (round 5 walked 20 m off and dropped it), metres:
/// facing it, a smoke thrown from 12 m landed 1.7 m off, and post C's spot
/// lies in a crate she stops 23 m short of (round 16). Invented.
const DELIVER_NEAR: f32 = 25.0;
const DELIVER_KEEP: f32 = 40.0;
/// After calling a delivery in, she waits this long for the scripts to
/// hand her its designator (round 7: the call went out, and she walked off
/// the frame after, the smoke not yet in her hand), seconds. Invented.
const DESIGNATOR_WAIT: f32 = 3.0;
/// Driving, she drives up to within this of a scripts' vehicle she is to
/// get into before getting out for it, metres. Invented.
const BOARD_DRIVE: f32 = 25.0;

/// On foot, a vehicle the scripts mark for her (not to destroy) within this
/// of her is got into before she fights back, metres. Invented (autoplay
/// tooling), not an original-game value: soldiers' grenades wrecked the
/// marked ride while she fought beside it, which cancelled its contract.
const BOARD_FIRST: f32 = 40.0;

/// A vehicle as [`board_first`] sees it.
struct Ride {
    guid: Option<u32>,
    /// Where it stands (`None` without a body in the physics).
    at: Option<Vec3>,
    /// Not wrecked, with a body, nobody aboard, and no goods on it.
    usable: bool,
}

/// The nearest vehicle of `rides` that a live mark of `marks` is on, its
/// mark not one to destroy, usable and within [`BOARD_FIRST`] of `here`:
/// its index, mark and distance.
fn board_first<'a>(
    marks: &'a [Mark],
    rides: &[Ride],
    here: Vec3,
) -> Option<(usize, &'a Mark, f32)> {
    marks
        .iter()
        .filter(|m| m.alive && m.kind != "destroy")
        .filter_map(|m| {
            let i = rides
                .iter()
                .position(|r| r.usable && r.guid == Some(m.target))?;
            let d = rides[i].at?.distance(here);
            (d < BOARD_FIRST).then_some((i, m, d))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
}

/// Whether she has driven close enough to a person at `at` to go on on foot:
/// within [`GET_OUT`] across the ground, however high over it they are (by
/// the straight distance she would sit below a rooftop for good).
fn by_person(here: Vec3, at: Vec3) -> bool {
    (at - here).with_y(0.0).length() < GET_OUT
}

/// Into vehicle `i` (`label`), for `name`, `d` metres off.
fn board_for(i: usize, label: &str, name: &str, d: f32) -> (Goal, String) {
    (
        Goal::Board(i),
        format!("taking the {label} for {name} ({d:.0} m off)"),
    )
}

/// What she is after.
#[derive(Clone, Debug, PartialEq)]
enum Goal {
    /// Get to the scripts' object `target`, at `at`.
    Reach { target: u32, at: Vec3 },
    /// Shoot person `npcs[i]`.
    Shoot(usize),
    /// Blow up the scripts' object `target`, aiming at `at`.
    Blast { target: u32, at: Vec3 },
    /// Get into vehicle `vehicles[i]`.
    Board(usize),
    /// Break open the supply crate `target` (the scripts' object) with a
    /// bash.
    Open(u32),
    /// Take one thing a supply crate left (walking up to it), by its
    /// [`Pickup::key`](crate::flights::Pickup::key).
    Take((u32, u32)),
    /// Call in the scripts' support item `key` she holds (a soldier
    /// delivery, by an outpost): the support menu, then its designator.
    Deliver(String),
    /// Get out of the vehicle she is driving, by the place she is after
    /// (an outpost's flag).
    GetOut,
    /// Stay put (inside an HQ while the scripts take her out: its exits
    /// are gone and she isn't out yet).
    Hold,
    /// Take the action the scripts offer on their object `target` (a
    /// verified HVT's body), standing at `at`, offered within `reach`.
    Use { target: u32, at: Vec3, reach: f32 },
}

/// [`Autoplay::throw_plan`]: for (outpost, last call), the stand and
/// where the throw lands.
type ThrowPlan = Option<((u32, Option<f32>), Option<(Vec3, Vec3)>)>;

/// A context action the scripts offer: its object, where that stands and
/// the reach (metres) it is offered within.
pub type ActionAt = (u32, Vec3, f32);

/// The HQ state last logged: inside, the exits offered, the HQ's own
/// starters on offer and the talks in play.
type HqSeen = (bool, Vec<u32>, Vec<Option<u32>>, Vec<u32>);

/// What she does about an action she is to take, `flat` metres from its
/// object, offered within `reach` ([`USE_FROM`], [`USE_INSIDE`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum UseStep {
    /// The game offers it to her: the use key takes it.
    Press,
    /// Close enough and not offered (its object not yet in play, or the
    /// game offering another nearer one): she stays put and waits.
    Wait,
    /// Walk on in, to within this far.
    CloseIn(f32),
}

/// Where she stands about an action ([`UseStep`]): offered, she takes it;
/// within its reach (less a margin) she waits for the game to offer it;
/// short of that she walks on in, so a stop just outside the reach is
/// never taken for being there.
/// Within this of her (metres, flat) a goal is taken to be inside the HQ
/// she is in, else outside it (invented: the HQ interiors stand at one
/// anchor, the PMC's rooms within 100 m of it, the island far off).
const HQ_SPAN: f32 = 150.0;

/// How she gets to a goal at goal_at from here, given whether she is
/// in an HQ (`in_hq`) and its exits on offer (`exits`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum HqLeg {
    /// Straight there: not in an HQ, or the goal is inside it.
    Go,
    /// By the nearest exit the game offers: its action is taken as any
    /// other ([`UseStep`]).
    Exit(ActionAt),
    /// In the HQ with no exit on offer (the scripts took them away as she
    /// went out, `_EnableInteriorPortals(false)`, and she is not out until
    /// `MrxHq.GlobalExit`): she waits for the way out to finish.
    Wait,
    /// In the HQ with a contract on offer from its own starter, whose talk
    /// is not in play yet (Fiona, seated in the interior once her
    /// building's model is in): she waits inside for it.
    WaitStarter,
}

/// `starter_pending`: a contract on offer is the HQ's own and no talk
/// within the HQ is in play yet ([`starter_pending`]).
fn hq_leg(
    in_hq: bool,
    here: Vec3,
    goal_at: Option<Vec3>,
    exits: &[ActionAt],
    starter_pending: bool,
) -> HqLeg {
    let flat = |a: Vec3| a.with_y(0.0).distance(here.with_y(0.0));
    let Some(at) = goal_at.filter(|_| in_hq) else {
        return HqLeg::Go;
    };
    if flat(at) <= HQ_SPAN {
        return HqLeg::Go;
    }
    if starter_pending {
        return HqLeg::WaitStarter;
    }
    // Nearest in three dimensions: the PMC HQ's upper-floor exit
    // (0x143919, 8 m up) stands over the lower one (0x143918); by flat
    // distance she went for the one above and waited under it for an
    // offer the game made for the other (story run b3m, 56 s).
    exits
        .iter()
        .copied()
        .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)))
        .map_or(HqLeg::Wait, HqLeg::Exit)
}

/// Whether the HQ's own starter is still to come into play: a contract
/// on offer has one (`own`, the objects their talks are on, `None` while
/// unset) and none of their talks is among those in play (`talks`). Only
/// the contract's own starter counts: another of the HQ's talks (a
/// recruit's) in play doesn't end the wait.
fn starter_pending(own: &[Option<u32>], talks: &[ActionAt]) -> bool {
    !own.is_empty()
        && !own
            .iter()
            .flatten()
            .any(|g| talks.iter().any(|t| t.0 == *g))
}

fn use_step(flat: f32, reach: f32, offered: bool, locked: bool) -> UseStep {
    let near = USE_FROM.min(reach * USE_INSIDE);
    if locked {
        // Her controls off (a briefing's cinematic): the use key does
        // nothing for a player then (`Game::tick`), nor for her.
        UseStep::Wait
    } else if offered {
        UseStep::Press
    } else if flat <= near {
        UseStep::Wait
    } else {
        UseStep::CloseIn(near * 0.6)
    }
}

impl Goal {
    /// The same goal, though its target may have moved.
    fn same(&self, other: &Goal) -> bool {
        match (self, other) {
            (Goal::Reach { target: a, .. }, Goal::Reach { target: b, .. })
            | (Goal::Blast { target: a, .. }, Goal::Blast { target: b, .. }) => a == b,
            (Goal::Shoot(a), Goal::Shoot(b)) | (Goal::Board(a), Goal::Board(b)) => a == b,
            (Goal::Open(a), Goal::Open(b)) => a == b,
            (Goal::Take(a), Goal::Take(b)) => a == b,
            (Goal::Deliver(a), Goal::Deliver(b)) => a == b,
            (Goal::GetOut, Goal::GetOut) | (Goal::Hold, Goal::Hold) => true,
            (Goal::Use { target: a, .. }, Goal::Use { target: b, .. }) => a == b,
            _ => false,
        }
    }

    /// The same mark to reach as `old`, but at a place she may be there
    /// for the one and not the other ([`ARRIVE`]).
    fn elsewhere(&self, old: &Goal) -> bool {
        match (self, old) {
            (Goal::Reach { target: a, at }, Goal::Reach { target: b, at: was }) => {
                a == b && at.distance(*was) > ARRIVE
            }
            _ => false,
        }
    }
}

/// The way she is going ([`Route`]): when it was planned, and whether
/// for driving.
#[derive(Debug)]
struct Way {
    route: Route,
    planned: f32,
    driving: bool,
    /// The vehicles standing near her when it was planned (indices).
    standing: Vec<usize>,
}

/// A region she must not leave (the scripts end the contract when she
/// does): its outline, placed at `centre` (x, z) turned by `yaw`.
#[derive(Debug, Clone, PartialEq)]
pub struct Keep {
    /// The region's object.
    pub guid: u32,
    pub region: m2_assets::region::Region,
    pub centre: [f32; 2],
    pub yaw: f32,
}

impl Keep {
    /// Whether `p` is within it (it has no height).
    pub fn holds(&self, p: Vec3) -> bool {
        self.region.contains(self.centre, self.yaw, p.x, p.z)
    }
}

/// `goal` kept inside the regions in `keep` (the scripts cancel the
/// contract when she leaves one; invented: how she keeps to them).
/// Outside them all (she has left, and the scripts wait for her back), the
/// nearest one's centre; inside one, a goal outside it is brought back
/// along the way to [`KEEP_MARGIN`] inside its edge.
pub fn keep_goal(keep: &[Keep], here: Vec3, goal: Vec3) -> Vec3 {
    // Every region she stands in must hold the goal too: of nested ones
    // (PmcCon032: the contract's wide region and the 2.65 m gallery border
    // inside it), leaving the inner one is leaving one she is kept in (the
    // 11-27 check of #815: she walked out of the border towards a statue
    // 44 m off, her fire locked again, 13 times).
    let standing: Vec<&Keep> = keep.iter().filter(|k| k.holds(here)).collect();
    if keep.is_empty() || (!standing.is_empty() && standing.iter().all(|k| k.holds(goal))) {
        return goal;
    }
    let Some(k) = standing.into_iter().find(|k| !k.holds(goal)) else {
        // Outside: back to the nearest region's middle.
        let near = keep.iter().min_by(|a, b| {
            let d = |k: &Keep| Vec3::new(k.centre[0], here.y, k.centre[1]).distance(here);
            d(a).total_cmp(&d(b))
        });
        return near.map_or(goal, |k| Vec3::new(k.centre[0], here.y, k.centre[1]));
    };
    // The last point inside along the way, stepped in metres.
    let way = (goal - here).with_y(0.0);
    let len = way.length();
    let dir = way / len.max(1e-3);
    let mut inside = 0.0;
    let mut t = 0.0;
    while t <= len {
        if !k.holds(here + dir * t) {
            break;
        }
        inside = t;
        t += 1.0;
    }
    let back = (inside - KEEP_MARGIN).max(0.0);
    let out = here + dir * back;
    Vec3::new(out.x, goal.y, out.z)
}

/// Where she heads circling `at`, `a` radians round it, from `here`: not
/// out of her bounds, which leave her less room than the circle takes
/// ([`KEEP_MARGIN`]). `None` with no way on inside them: she stands till the
/// circle comes round, as heading for her own spot is heading due north
/// (the `region` scene's check on 2dbcd4da: out over the north edge).
fn circle_spot(keep: &[Keep], here: Vec3, at: Vec3, a: f32) -> Option<Vec3> {
    let spot = keep_goal(keep, here, at + Vec3::new(a.sin(), 0.0, a.cos()) * CIRCLE);
    ((spot - here).with_y(0.0).length() > 0.1).then_some(spot)
}

/// Where to go to be in `region` when its marker stands at `at`: the
/// nearest spot to it with [`ARRIVE`] and a metre round it all inside, as
/// she stops that near where she is going. A marker may stand on the
/// region's very edge (PmcCon001's `loc_PMC1a` on `reg_PMC001a`'s: the
/// nightly of 12-15 held her 540 s a metre outside). `at` itself when none
/// is found within [`ENTER_REACH`].
pub fn enter_point(region: &Keep, at: Vec3) -> Vec3 {
    const TURNS: u8 = 16;
    let round = |middle: Vec3, r: f32| {
        (0..TURNS).map(move |i| {
            let a = f32::from(i) * std::f32::consts::TAU / f32::from(TURNS);
            middle + Vec3::new(a.sin(), 0.0, a.cos()) * r
        })
    };
    let well_in =
        |p: Vec3| region.holds(p) && round(p, ARRIVE + 1.0).all(|edge| region.holds(edge));
    if well_in(at) {
        return at;
    }
    (1..=ENTER_REACH)
        .flat_map(|r| round(at, f32::from(r)))
        .find(|&p| well_in(p))
        .unwrap_or(at)
}

/// Whether `at` lies inside the regions in `keep` (anywhere, with none kept).
fn within(keep: &[Keep], at: Vec3) -> bool {
    keep.is_empty() || keep.iter().any(|k| k.holds(at))
}

/// How long a contract takes to watch its bounds, seconds. From the
/// logs: PmcCon018's region came under watch 10 s after its start, each
/// time; the rest is slack (invented).
const BOUNDS_COME: f32 = 12.0;

/// Whether a contract begun `since` seconds ago may still put her within
/// bounds (`keep`: those watched now). PmcCon018 hands her two strikes to
/// call from a roof and watches its edge 10 s on: gone for its marker at
/// once (the 12-17 nightly), she was off the roof by then and the contract
/// was cancelled; kept in, her goal is held at the edge and she strikes.
fn bounds_to_come(since: Option<f32>, keep: &[Keep]) -> bool {
    keep.is_empty() && since.is_some_and(|t| t < BOUNDS_COME)
}

/// Where she steps to: outside every region in `keep`, the nearest one's
/// middle (at her height); with her fire locked by the scripts
/// (`locked`), the nearest kept region she is outside of, though others
/// hold her (PmcCon032, the 11-27 check of #815: kept within 3-4 regions
/// at once, the contract's wide ones holding her, her fire locked and the
/// gallery border 4 m off; she never stepped in). `None` when nothing is to
/// be stepped into.
pub fn step_in_point(keep: &[Keep], here: Vec3, locked: bool) -> Option<Vec3> {
    if keep.is_empty() {
        return None;
    }
    let inside_all_needed = !locked;
    if inside_all_needed && keep.iter().any(|k| k.holds(here)) {
        return None;
    }
    let k = keep.iter().filter(|k| !k.holds(here)).min_by(|a, b| {
        let d = |k: &Keep| Vec3::new(k.centre[0], here.y, k.centre[1]).distance(here);
        d(a).total_cmp(&d(b))
    })?;
    Some(Vec3::new(k.centre[0], here.y, k.centre[1]))
}

/// How near a kept region's middle she walks when stepping into it
/// (metres; invented: well inside PmcCon032's 2.65 m border).
const STEP_IN_ARRIVE: f32 = 0.5;

/// How far inside a kept region's edge she stops short of a goal beyond it
/// (metres; invented).
const KEEP_MARGIN: f32 = 4.0;

/// Whether she counts as at her perch `spot` from `here`: within
/// [`PERCH_ARRIVE`] of it, or seeing the target already on the way, but
/// not with her sight of it distrusted (her rounds struck short of it).
fn at_perch(seen: bool, distrusted: bool, spot: Vec3, here: Vec3) -> bool {
    (seen && !distrusted) || spot.with_y(0.0).distance(here.with_y(0.0)) < PERCH_ARRIVE
}

/// Rounds struck short of a target in a row before her eye's line to it is
/// no longer trusted (invented).
const SHORT_GIVE_UP: u32 = 5;

/// How many of her own of `struck` (this step's rounds and blows on the
/// world, the soldiers' among them) landed short of `target` on her side
/// of it, as seen from `eye`: nearer her
/// than half the way, and more than [`SHOT_SHORT`] from it. Invented: a
/// strike that near her and that far from it is one of hers that met
/// something in between. Farther on only what met an object of the island's
/// within [`SHOT_LINE`] of the line to it counts, for a target that is a
/// prop or a vehicle (`put_up`): its own near side is no such object.
fn short_strikes(struck: &[crate::combat::Strike], eye: Vec3, target: Vec3, put_up: bool) -> u32 {
    let way = eye.distance(target);
    let dir = (target - eye).normalize_or_zero();
    struck
        .iter()
        .filter(|s| {
            let off = s.at - eye;
            let along = off.dot(dir);
            let island = matches!(s.key, Some(StaticKey::Object(_) | StaticKey::Member(..)));
            s.hers
                && s.at.distance(target) > SHOT_SHORT
                && (off.length() < way * 0.5
                    || (put_up && island && along < way && off.distance(dir * along) < SHOT_LINE))
        })
        .count() as u32
}

/// How near the line to her target a strike past half way is taken for one
/// of her rounds at it (metres; invented). PmcCon034's palm tree took them
/// 0.1 to 1.2 m off it, by where her eye and her aim may have been.
const SHOT_LINE: f32 = 2.0;

/// A round of hers that would strike something this much short of the
/// target (metres) has no clear shot at it (invented: more than a
/// statue's depth).
const SHOT_SHORT: f32 = 3.0;
/// Seconds aimed at a target with no round of hers fired before it is
/// passed over (invented).
const UNFIRED_GIVE_UP: f32 = 5.0;

/// Whether she has aimed at a target since `since` (now `now`) with no
/// round fired: her rounds counted `at` then and `fired` now.
fn gave_up_unfired(since: f32, now: f32, at: u32, fired: u32) -> bool {
    fired == at && now - since >= UNFIRED_GIVE_UP
}
/// Within the scripts' bounds, what she can't shoot from where she is is
/// passed over for this long (seconds; invented: short of PmcCon034's
/// 90 s for all its targets).
const KEEP_PASS: f32 = 15.0;
/// With no clear shot she looks for a spot to shoot from on rings this
/// far round her (metres), on ground no more than this above or below
/// hers (her roof), the way to it sampled this often (metres), and is
/// there within this (all invented).
const PERCH_RINGS: [f32; 8] = [3.0, 6.0, 9.0, 12.0, 16.0, 20.0, 25.0, 30.0];
const PERCH_LEVEL: f32 = 1.5;
const PERCH_STRIDE: f32 = 1.0;
const PERCH_ARRIVE: f32 = 1.0;

/// A fight broken off while she made for a spot to see the soldier from
/// ([`Autoplay::vantage`]): whom she fought (`npcs[who]`), the spot, where
/// she stood, when, and her headway to the spot till then
/// ([`Autoplay::best`], [`Autoplay::moved`]).
///
/// Taken up again from where she stood, the fight goes on counting: with
/// the count begun anew each time, a spot she couldn't get to held her for
/// good. The nightly of 12-26: ChiCon051's tower guard stood down 14.0 s
/// into each of 36 fights and fought again 1.0 s later; AllCon053's stood
/// at [`DEFEND`]'s edge and she stepped over it every 7 s, 62 times. No
/// fight came to [`HOP_AFTER`], and she stood by the outposts 544 and 454 s.
/// Bot tuning, not behaviour of the game.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BrokenOff {
    who: usize,
    spot: Vec3,
    here: Vec3,
    at: f32,
    best: (f32, f32),
    moved: Option<(Vec3, f32)>,
}

impl BrokenOff {
    /// This, its headway's times moved on to `now` (the time between
    /// doesn't count), if the fight taken up then from `here` is this one
    /// still: the same soldier and spot, and she hasn't gone
    /// [`HEADWAY_MOVE`] since.
    fn resumed(self, vantage: Option<(usize, Vec3)>, here: Vec3, now: f32) -> Option<Self> {
        let away = now - self.at;
        (vantage == Some((self.who, self.spot)) && self.here.distance(here) <= HEADWAY_MOVE).then(
            || Self {
                at: now,
                best: (self.best.0, self.best.1 + away),
                moved: self.moved.map(|(p, t)| (p, t + away)),
                ..self
            },
        )
    }
}

/// The player playing herself.
#[derive(Debug, Default)]
pub struct Autoplay {
    /// The regions she must stay within (set each tick:
    /// [`crate::mission::MissionLink::kept_within`]).
    pub keep: Vec<Keep>,
    /// Every region she has been kept within this contract (by guid): an
    /// "enter" watch on one of these is a boundary to go back into.
    pub boundaries: std::collections::HashSet<u32>,
    /// Regions the scripts first waited for her to come into: places where
    /// something starts, which end it as she leaves, no bounds of hers
    /// ([`Autoplay::sort_regions`]).
    triggers: std::collections::HashSet<u32>,
    /// The objects the scripts wait to die, and where (what they score).
    pub death_watched: Vec<(u32, Vec3)>,
    /// Seconds standing still at the wheel on its side or its roof.
    on_its_side: f32,
    /// What the scripts wait for her to see (`Event.ObjectIsVisible`:
    /// PmcCon001's hall column, which brings the tank through the wall):
    /// where each is, set each tick ([`crate::mission::MissionLink::
    /// sight_targets`]).
    pub sights: Vec<Vec3>,
    /// Off a contract, the flow's contracts on offer (set each tick:
    /// [`crate::mission::MissionLink::contracts_on_offer`]), and the
    /// starter she goes to for one: the nearest talk the scripts offer
    /// ([`starter_for`]).
    pub on_offer: Vec<String>,
    pub starter: Option<ActionAt>,
    /// The actions the scripts offer: on what, where it is and its reach
    /// (set each tick before [`step`](Self::step)).
    pub offers: Vec<ActionAt>,
    /// Whether she is inside an HQ as the scripts have it, and the HQ's
    /// exits on offer (`[ContextAction.Exit]`): set each tick
    /// ([`crate::mission::MissionLink::in_hq`],
    /// [`crate::mission::MissionLink::exit_offers`]).
    pub in_hq: bool,
    pub exits: Vec<ActionAt>,
    /// The HQs' ways in on offer (`[ContextAction.Enter]`, set each tick:
    /// [`crate::mission::MissionLink::enter_offers`]).
    pub enters: Vec<ActionAt>,
    /// The starters' talks ready in play ([`starter_for`]'s choice is
    /// among them), and the HQ's own starters of the contracts on offer:
    /// the object each one's talk is on, once the scripts set it (set
    /// each tick: [`crate::mission::MissionLink::own_hq_starters`]).
    pub talks: Vec<ActionAt>,
    pub own_starters: Vec<Option<u32>>,
    /// The HQ state and exits last logged.
    hq_seen: Option<HqSeen>,
    /// Whether her controls were off when last logged.
    locked_seen: bool,
    /// The current contract's active deliveries (set each tick:
    /// [`crate::mission::MissionLink::deliveries`]).
    pub deliveries: Vec<Delivery>,
    /// The checkpoint after the one up in the contract's race, where the
    /// course has one (set each tick:
    /// [`crate::mission::MissionLink::race_next`]).
    pub race_next: Option<Vec3>,
    /// The scripts turned down her last support call (`MrxSupport.
    /// DenialMessage`, script line 733, as `TestAALevel` of the designator's
    /// `sAATestLevel` finds anti-air up: "medium" for AllCon003's Chinese
    /// AA, which puts nothing in the message box); set by the game loop,
    /// taken each tick.
    pub support_denied: bool,
    /// What she is not to call support on again: what a call was turned
    /// down for (AllCon003's Chinese AA, "medium": 21 bunker busters
    /// turned down in 2400 s on her first try at it).
    no_strike: Vec<u32>,
    /// The anti-air that turned her last refused call down and is still up
    /// ([`crate::mission::MissionLink::anti_air`]); set by the game loop
    /// while [`wants_anti_air`](Self::wants_anti_air).
    pub anti_air: Vec<(u32, Vec3)>,
    /// The marks a call was turned down for while other guns were up: those
    /// guns first, then the call again (PmcCon003's bunker, which her own
    /// C4 did not fell, near two ZU-23s). Invented, the bot's own order.
    guns_first: Vec<u32>,
    /// The delivery she last got out at, and when: getting back into a
    /// vehicle while it still stands is a failed delivery, logged.
    pub delivery_exit: Option<(u32, f32)>,
    /// Seconds played.
    clock: f32,
    goal: Option<Goal>,
    /// What the goal is, for the log.
    what: String,
    /// The closest she has come to the goal (metres), and when.
    best: (f32, f32),
    /// Where she was when she last came closer having gone
    /// [`HEADWAY_MOVE`] from the time before, and when: the hop waits on
    /// this.
    moved: Option<(Vec3, f32)>,
    /// On foot: where she walks to, the nearest she has been to it (flat),
    /// and when she came that near ([`WANDER`]).
    wander: Option<(Vec3, f32, f32)>,
    /// The target the guns by her were last logged for.
    gun_logged: Option<u32>,
    /// Where the emplaced guns stand she fired dry (they are passed over).
    dry_guns: Vec<Vec3>,
    /// The rounds left in the emplaced gun she mans, as last seen.
    manned_rounds: Option<u32>,
    /// Targets an emplaced gun she manned couldn't turn to.
    uncovered: std::collections::HashSet<u32>,
    /// When she got to the place she is after, if she has.
    arrived: Option<f32>,
    /// The place she waits at (the scripts' object), and since when:
    /// kept while she goes for a vehicle standing by.
    waiting: Option<(u32, f32)>,
    /// Seconds she has been aiming steadily.
    steady: f32,
    /// Seconds she has been aimed with something in the way.
    blocked: f32,
    /// Where she goes to see the person she is shooting (`npcs[i]`, the
    /// spot), and the spots that turned out no better.
    vantage: Option<(usize, Vec3)>,
    tried: Vec<Vec3>,
    /// The fight she last broke off on her way to such a spot
    /// ([`BrokenOff`]).
    broken_off: Option<BrokenOff>,
    /// Soldiers she had no clear shot at and nowhere better to see from:
    /// where they stood, and until when she leaves them be
    /// ([`LEAVE_UNSEEN`]).
    unseen: Vec<(Vec3, f32)>,
    /// Where she goes to fire at what she is blowing up (its object, the
    /// spot); the spots no better go in `tried` too.
    blast_spot: Option<(u32, Vec3)>,
    /// The target last logged as one she has nothing to blow up with.
    no_gun_logged: Option<u32>,
    /// The target she last shot at with her rifle, and for how long
    /// within reach (seconds).
    rifle_on: Option<(u32, f32)>,
    /// The target she aims her rifle at, since when, and her rounds fired
    /// then ([`UNFIRED_GIVE_UP`]).
    unfired: Option<(u32, f32, u32)>,
    /// The templates of targets that stood through her rifle that long.
    rifle_failed: std::collections::HashSet<u32>,
    /// The templates of what she has broken with her rifle, and that of
    /// what she shoots at now.
    rifle_broke: std::collections::HashSet<u32>,
    rifle_kind: Option<u32>,
    /// The target whose shot she judges by her eye's line, not her aim's.
    trust_sight: Option<u32>,
    /// A target whose shots from her eye's line struck short anyway: her
    /// sight is not taken over her aim for it again ([`short_strikes`]).
    distrust: Option<u32>,
    /// The target her rounds last struck short of, and how many have (kept
    /// while she shoots at another in between).
    short_hits: (u32, u32),
    /// Whether her rifle, last aimed, had no clear shot (and nowhere on
    /// her level to see the target from).
    blocked_logged: bool,
    /// Where she goes to shoot the target her rifle is on from (a spot on
    /// her own level, [`perch`]), and since when; the spots no better.
    perch: Option<(Vec3, f32)>,
    perch_tried: Vec<Vec3>,
    /// The last goal she was kept inside a boundary to (logged once).
    clamp_said: Option<Vec3>,
    /// Since when her goal has lain outside the regions she is kept in
    /// (she is held at their edge): other actions may take over meanwhile
    /// (PmcCon018: its marker 106 m out, she stood at the edge 540 s).
    pub(crate) held_since: Option<f32>,
    /// When the contract she is on began, by [`clock`](Self::clock).
    contract_since: Option<f32>,
    /// When she last said she was stepping into a kept region.
    step_in_said: Option<f32>,
    /// Where she is swimming to climb out of the water (see [`landing`]).
    landing: Option<Vec3>,
    /// Searches in a row for a spot to fire from that found none, and the
    /// things to blow up she passed over for now (object, until when).
    nowhere: u32,
    passed: Vec<(u32, f32)>,
    /// Ways out of the water in a row she didn't get out at.
    stranded: u32,
    /// With the launcher empty, the C4 she set on what she is blowing up
    /// and when, while she gets clear to set it off.
    planted: Option<f32>,
    /// When she last took a prompt of the scripts' at her goal.
    context_pressed: f32,
    /// Seconds a vehicle's cannon has been in range of her goal.
    gunning: f32,
    /// The vehicle she is going for and since when, and those she gave up
    /// going for.
    boarding: Option<(usize, f32)>,
    left_rides: Vec<usize>,
    /// Vehicles she got out of, making no headway in them: not taken again
    /// for an outpost or a person ([`Self::ride_for`]).
    stalled_rides: Vec<usize>,
    /// The last outpost to take that was further than [`OUTPOST_ON_FOOT`]
    /// when it was her goal: on foot again on the way there, she takes the
    /// next vehicle from [`RIDE_FOR`] on.
    far_outpost: std::cell::Cell<Option<u32>>,
    /// The people's places of a headless test ([`Self::a_persons_place`]).
    #[cfg(test)]
    test_spawns: Vec<u32>,
    /// The load she is stacking with a winch ([`Autoplay::stack`]).
    lift: Option<Lift>,
    /// The helicopter she sits in and since when ([`FLY_SEATED_FOR`]).
    heli_seated: Option<(usize, f32)>,
    /// The vehicle at whose door she pressed the use key, and how many of
    /// those presses the game picked no way into it for.
    door_refused: (usize, u32),
    /// Times she got out, seated away from the wheel ([`WRONG_SEATS`]),
    /// and the ride she got out of to go round to its wheel.
    wrong_seats: u32,
    reboard: Option<usize>,
    /// Hops she has had driving to the goal she is after.
    drive_hops: u32,
    /// Sidestepping (-1 left, 1 right), seconds left.
    sidestep: Option<(f32, f32)>,
    /// Which way the next sidestep goes.
    side: f32,
    /// Backing a vehicle out: steering, seconds left.
    reversing: Option<(f32, f32)>,
    /// Seconds a vehicle has been stuck.
    stalled: f32,
    /// Where her vehicle last stalled, and how many stalls in a row came
    /// there ([`STALL_SAME`]).
    stall_spot: Option<(Vec3, u32)>,
    /// The vehicle she drove last, and all she has driven (indices into
    /// the scene's).
    ride: Option<usize>,
    ridden: Vec<usize>,
    /// Seconds since she last pressed to get in or out.
    pressed: f32,
    /// Getting out of the vehicle she is stuck in, to go on on foot.
    leave: bool,
    /// The way she is going, and when a roundabout one was last logged.
    way: Option<Way>,
    /// What her vehicles stuck on (each box's least and most corner, x
    /// and z, with room round it), kept out of on the ways she drives.
    avoid: Vec<(Vec2, Vec2)>,
    /// Until when (her clock) she clears the soldiers round a truck with
    /// goods on it before driving it ([`CARGO_GUARD`]), once begun.
    guard_until: std::cell::Cell<Option<f32>>,
    /// Where the scripts' delivery she calls in is to land (a deliverable
    /// place): she faces it to throw the designator.
    deliver_at: std::cell::Cell<Option<Vec3>>,
    /// Where she throws a delivery's designator by an outpost, and where it
    /// lands ([`heli_land::throw_spot`]), worked out once for each outpost
    /// and call (the outpost and when she last called).
    throw_plan: std::cell::Cell<ThrowPlan>,
    /// Until when she hurries: a countdown of the scripts' ticked lately.
    hurry_until: f32,
    /// When the vehicles near her boat were last logged.
    near_logged: f32,
    way_logged: f32,
    /// When she last logged something solid ahead in a race.
    rock_logged: f32,
    /// When she last logged keeping to a way round in a race.
    round_logged: f32,
    /// The island's roads as one graph, made the first time a place is
    /// far ([`Autoplay::by_road`]).
    roads: Option<RoadGraph>,
    /// The way by road to a far place ([`RoadWay`]).
    road_way: Option<RoadWay>,
    /// The road point she headed for proved out of reach (her hops went
    /// to and fro): the next one on is hers ([`Autoplay::hop`]).
    road_skip: bool,
    /// Where she was when she last passed a road point over for want of
    /// headway (cleared by a hop).
    passed_at: Option<Vec3>,
    /// Where she was when she last passed a road point over for coming no
    /// nearer on foot (cleared by the hop, [`WANDER_LEFT`]).
    wandered_at: Option<Vec3>,
    /// Hops: from, to.
    pub hops: Vec<(Vec3, Vec3)>,
    /// The objectives last logged.
    objectives: Vec<String>,
    next_report: f32,
    /// The supply crate she is opening and since when, and those she
    /// gave up on.
    opening: Option<(u32, f32)>,
    left_shut: Vec<u32>,
    /// The crate whose pickup she is going for and since when, and those
    /// whose pickups she gave up on.
    taking: Option<((u32, u32), f32)>,
    /// Seconds she has stood within reach of the pickup she is taking.
    over_it: f32,
    left_lying: Vec<(u32, u32)>,
    /// Fire as last pressed at the support (it takes presses, not holds),
    /// and the support's step last logged.
    tapped: bool,
    support_logged: &'static str,
    /// When she opened her PDA, while it is open; seconds since she last
    /// pressed its key; when the scripts began waiting for it to open,
    /// while they wait.
    pda_since: Option<f32>,
    pda_pressed: f32,
    pda_asked: Option<f32>,
    /// She set a beacon the scripts still wait on (their answer comes the
    /// next tick).
    beacon_set: bool,
    /// She is stopping to open her PDA (logged once).
    pda_stop_logged: bool,
    /// The action objective's object whose prompt she last took, and
    /// when; and the one she was last logged at without its prompt.
    acted: Option<(u32, f32)>,
    short_logged: Option<u32>,
    /// The helicopter she rides in, where it stood still and since when.
    ride_still: Option<(u32, Vec3, f32)>,
    /// The helicopter she got into, and when.
    boarded: Option<(u32, f32)>,
    /// When she last called in a soldier delivery by an outpost.
    delivered: Option<f32>,
    /// What she took the scripts' context action on (a munition tagged
    /// for pickup): its action marker, left up, is done with.
    tagged: std::collections::HashSet<u32>,
    /// When she last called a laser-guided item in, and the spot she
    /// went to for a clear line to its target.
    laser_called: Option<f32>,
    /// When she last chose one of the scripts' strikes in the menu.
    stock_called: Option<f32>,
    laser_spot: Option<Vec3>,
    laser_since: f32,
    /// Seconds her laser has been off its target.
    laser_off: f32,
    /// Spots for a clear line she gave up on; after [`LASER_TRIES`] she
    /// calls from where she is (the laser is held only while it lands).
    laser_failed: u32,
    /// What the scripts score that her laser found no line to from within
    /// her bounds: not struck again ([`strike_knot`] passes it over).
    unlased: Vec<u32>,
    /// The nuke's, and the bunker buster's on what only that brings down:
    /// where its beam is to end, whether that is on the target's body (the
    /// buster's), the spot she makes for to see it, how long she has made
    /// for it, the spots given up, and the target they are all for.
    nuke_mark: Option<Vec3>,
    nuke_body: bool,
    nuke_for: Option<u32>,
    nuke_spot: Option<Vec3>,
    nuke_walked: f32,
    nuke_tried: Vec<Vec3>,
    /// Seconds one following her has been left behind.
    left_behind: f32,
    /// Those who have followed her on this contract by a role, and those
    /// of them she has lost: marked for an action, following no more.
    led: std::collections::HashSet<u32>,
    lost: std::collections::HashSet<u32>,
    /// Those waited for in vain ([`LED_STUCK`]).
    not_coming: std::collections::HashSet<u32>,
    /// Who she drives up to to pick up, and since when they are within
    /// [`ACTION_GET_OUT`].
    pick_up: Option<(u32, f32)>,
    /// Waiting for one who follows her: the nearest the last of them has
    /// come, and when ([`Self::waits_for_led`]).
    led_wait: Option<(f32, f32)>,
    /// When a driven vehicle's fall was last logged, seconds ([`Self::watch_fall`]).
    fall_logged: f32,
    /// The vehicle she drives, since when and when last, seconds
    /// ([`at_the_wheel`]).
    wheel: Option<(usize, f32, f32)>,
    /// How far the reused slots are read
    /// ([`crate::scene::Scene::reused_since`]).
    reused_seen: usize,
}

impl Autoplay {
    /// Forgets what she did with the vehicles whose slot another has taken:
    /// one she never drove or left is there now.
    fn forget_reused(&mut self, scene: &crate::scene::Scene) {
        for i in scene.reused_since(&mut self.reused_seen) {
            self.stalled_rides.retain(|&r| r != i);
            self.left_rides.retain(|&r| r != i);
            self.ridden.retain(|&r| r != i);
            self.ride = self.ride.filter(|&r| r != i);
            self.reboard = self.reboard.filter(|&r| r != i);
            self.boarding = self.boarding.filter(|b| b.0 != i);
            self.heli_seated = self.heli_seated.filter(|h| h.0 != i);
            self.wheel = self.wheel.filter(|w| w.0 != i);
            if self.door_refused.0 == i {
                self.door_refused = (usize::MAX, 0);
            }
            if let Some(w) = &mut self.way {
                w.standing.retain(|&s| s != i);
            }
            if self.goal == Some(Goal::Board(i)) {
                self.goal = None;
            }
        }
    }

    /// Whether a race of the scripts' is on: its objective is shown
    /// (`MrxTaskRace`'s "Race to the checkpoint").
    fn racing(&self) -> bool {
        self.objectives
            .iter()
            .any(|o| o.starts_with("Race to the checkpoint"))
    }

    /// Whether the objective to stack a load is up (PmcCon013's "Stack the
    /// toolbox at least 5m off the ground").
    fn stacking(&self) -> bool {
        self.objectives
            .iter()
            .any(|o| o.starts_with("Stack the toolbox"))
    }

    /// Stacking and seated in a helicopter with a winch: her tick is the
    /// winch step's ([`crate::winch_lift`]). The load is what the scripts
    /// mark for a prompt that is a prop.
    fn stack(&mut self, game: &Game, marks: &[Mark], dt: f32) -> Option<Intent> {
        if !self.stacking() {
            self.lift = None;
            return None;
        }
        let p = game.scene.player.as_ref()?;
        let heli = game.scene.vehicles.get(p.driving?)?.id?;
        game.winches.rig(heli)?;
        if game.scene.vehicles[p.driving?].wrecked {
            return None;
        }
        // Not to be left while the load is to be stacked.
        self.leave = false;
        self.heli_seated = None;
        // Headless tests have no island: she sits still.
        let Some(world) = game.scene.world.as_ref() else {
            return Some(Intent::default());
        };
        if self.lift.is_none() {
            let (entity, (m, lo, hi)) =
                marks
                    .iter()
                    .filter(|m| m.alive && m.kind == ACTION_KIND)
                    .find_map(|m| Some((m.target, game.scene.props.model_box(m.target)?)))?;
            let start = game.scene.props.place_of(entity)?;
            let corners = (0..8).map(|i| {
                m.transform_point3(Vec3::new(
                    if i & 1 == 0 { lo.x } else { hi.x },
                    if i & 2 == 0 { lo.y } else { hi.y },
                    if i & 4 == 0 { lo.z } else { hi.z },
                ))
            });
            let (bottom, top) =
                corners.fold((f32::MAX, f32::MIN), |(b, t), c| (b.min(c.y), t.max(c.y)));
            self.lift = Some(Lift::new(Shape {
                entity,
                start,
                bottom: bottom - start.y,
                top: top - start.y,
                half: (hi.x - lo.x).min(hi.z - lo.z) * 0.5,
            }));
        }
        let lift = self.lift.as_mut()?;
        let entity = lift.load.entity;
        // Where it is now: loose once her hook was near it.
        let at = (game.scene.props.loose_origin(&world.physics, entity))
            .or_else(|| game.scene.props.place_of(entity))?;
        Some(lift.step(&world.physics, &game.winches, heli, p.yaw, at, dt))
    }

    /// One tick: how she plays it, from the scripts' markers. `objectives`
    /// (as shown) are logged as they change. May hop her ahead, or put
    /// her back on the ground.
    pub fn step(
        &mut self,
        game: &mut Game,
        marks: &[Mark],
        objectives: &[String],
        awaited: &[String],
        dt: f32,
    ) -> Intent {
        self.clock += dt;
        self.forget_reused(&game.scene);
        self.watch_fall(game);
        // Once in, the time she took to get in starts again for the next
        // time (OilCon021 round r2: out of the mail scooter after 90 s in
        // it, it counted as never reached, and was left for good).
        if game
            .scene
            .player
            .as_ref()
            .is_some_and(|p| p.driving.is_some())
        {
            self.boarding = None;
        }
        if std::mem::take(&mut game.countdown_tick) {
            self.hurry_until = self.clock + HURRY_FOR;
        }
        self.pressed += dt;
        self.pda_pressed += dt;
        if objectives != self.objectives.as_slice() {
            eprintln!("autoplay {:.1} s: objectives {objectives:?}", self.clock);
            self.objectives = objectives.to_vec();
        }
        // The HQ state and its exits on offer, logged as they change.
        let exits: Vec<u32> = self.exits.iter().map(|e| e.0).collect();
        let talks: Vec<u32> = self.talks.iter().map(|t| t.0).collect();
        let seen = (self.in_hq, exits, self.own_starters.clone(), talks);
        if self.hq_seen.as_ref() != Some(&seen) {
            eprintln!(
                "autoplay {:.1} s: HQ state: {}, exits offered [{}], own starters on offer {:x?}, talks in play [{}], at {:.1}",
                self.clock,
                if self.in_hq { "inside" } else { "outside" },
                self.exits
                    .iter()
                    .map(|(g, at, r)| format!("{g:#x} at {at:.1} reach {r}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                seen.2,
                seen.3
                    .iter()
                    .map(|g| format!("{g:#x}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                game.focus()
            );
            self.hq_seen = Some(seen);
        }
        // While the game has her controls off (the scripts' input switch,
        // `Command::InputEnabled(false)`: a briefing's cheap cinematic, from
        // its `GlobalEnter`), she neither moves, hops nor presses, as a
        // player can't: story run b3m walked (by hops) to the PMC HQ's exit
        // and took it through PmcCon031's briefing, which then unloaded the
        // interior under it; the briefing went on outside, put her back at
        // its seat in the gone interior (y 345) and its wait never ended.
        if game.input_locked != self.locked_seen {
            eprintln!(
                "autoplay {:.1} s: controls {}",
                self.clock,
                if game.input_locked {
                    "off: waiting"
                } else {
                    "on"
                }
            );
            self.locked_seen = game.input_locked;
        }
        // Nor behind the scripts' loading screen: the check of #1419 walked
        // into the HQ while a contract's start was bringing its place in,
        // and the two moves ran into each other.
        if game.input_locked || game.stopped || game.arrival.is_some() {
            return Intent::default();
        }
        let Some(p) = &game.scene.player else {
            return Intent::default();
        };
        if !game.on_foot || !p.landed || game.combat.down > 0.0 {
            return Intent::default();
        }
        match p.driving {
            Some(i) => {
                // Shot to a wreck under her: out, on foot or into another.
                if !self.leave && game.scene.vehicles.get(i).is_some_and(|v| v.wrecked) {
                    eprintln!(
                        "autoplay {:.1} s: the {} is wrecked: getting out",
                        self.clock, game.scene.vehicles[i].spec.label
                    );
                    self.leave = true;
                    self.fresh_headway();
                }
                self.ride = Some(i);
                if !self.ridden.contains(&i) {
                    self.ridden.push(i);
                }
            }
            None => self.leave = false,
        }
        self.ground(game);
        if let Some(intent) = self.stack(game, marks, dt) {
            return intent;
        }
        for (who, ..) in game.scene.people.follow_ranges() {
            self.led.insert(who);
        }
        for m in marks.iter().filter(|m| m.kind == ACTION_KIND) {
            if self.led.contains(&m.target) && !game.scene.people.follows_her(m.target) {
                self.lost.insert(m.target);
            }
        }
        // Those following her who fall behind (on foot, or while she
        // drives): brought to her after a while (a test shortcut).
        let here = game.focus();
        let waited = self
            .waiting
            .is_some_and(|(_, since)| self.clock - since > WAITED_FOR);
        let behind = game.scene.people.followers().iter().any(|f| {
            let d = f.with_y(0.0).distance(here.with_y(0.0));
            d > LEFT_BEHIND
                || (waited && d > LEFT_AT_PLACE)
                || (f.y - here.y).abs() > UNDER_BY * 3.0
        });
        self.left_behind = if behind { self.left_behind + dt } else { 0.0 };
        // Driving, once she has stopped: they get in by her (the contract
        // sweep's ChiCon001 drove the VIP's drop-off in a tank, the VIP
        // left 750 m back, and sat at it 1,100 s).
        let stopped = match game.scene.player.as_ref().map(|p| p.driving) {
            Some(None) => true,
            Some(Some(i)) => vehicle_state(game, i).is_some_and(|s| s.1 < 1.0),
            None => false,
        };
        if self.left_behind > LEFT_FOR && stopped {
            self.left_behind = 0.0;
            let n = game.scene.people.bring_followers(here);
            eprintln!(
                "autoplay {:.1} s: {n} following her left behind: brought to her at {here:.1} (test shortcut)",
                self.clock
            );
        }
        // The scripts wait for her to look at her PDA (the first contract,
        // at the first gate): she opens it, and shuts it again.
        let wants = |name: &str| awaited.iter().any(|a| a == name);
        // The stand-in PDA opens on foot only: driving when the scripts
        // ask for it (OilCon020's beacon tutorial comes on the road), she
        // stops and gets out first.
        if wants(PDA_OPEN)
            && game.support.phase == Phase::Idle
            && let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving)
            && self.may_get_out(game, i)
        {
            let speed = vehicle_state(game, i).map_or(0.0, |s| s.1);
            if !self.pda_stop_logged {
                self.pda_stop_logged = true;
                eprintln!(
                    "autoplay {:.1} s: the scripts ask for her PDA: she stops and gets out",
                    self.clock
                );
            }
            return self.press(speed);
        }
        self.pda_stop_logged = false;
        let asked = wants(PDA_OPEN)
            && game.support.phase == Phase::Idle
            && game
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.driving.is_none());
        self.pda_asked = asked.then(|| self.pda_asked.unwrap_or(self.clock));
        if !game.support.pda
            && self
                .pda_asked
                .is_some_and(|since| self.clock - since < PDA_PROMPT)
        {
            // Its prompt isn't up yet: she waits for it.
            return Intent::default();
        }
        // With her PDA open the scripts wait for a beacon on the map
        // (OilCon020's PDA tutorial): she sets one over the contract's
        // marker once she has looked a moment.
        if game.support.pda
            && wants(GPS_BEACON_SET)
            && self.pda_since.is_some_and(|t| self.clock - t > PDA_LOOK)
            && game.support.beacon.is_none()
            && !self.beacon_set
            && let Some(m) = beacon_mark(marks, game.focus())
        {
            self.beacon_set = true;
            // The PDA's map numbers a spot 35 m east and 40 m north of
            // where it is (from the scripts: `HandleBeaconCheck` takes 35
            // and 40 off a beacon's to test its ground).
            let at = [m.at.x + 35.0, m.at.z + 40.0];
            eprintln!(
                "autoplay {:.1} s: a beacon over {} at {:.0}: test shortcut, set on the stand-in PDA without its map",
                self.clock, m.name, m.at
            );
            game.support.beacon = Some(at);
        }
        if !wants(GPS_BEACON_SET) {
            self.beacon_set = false;
        }
        // Her beacon set, she keeps the PDA open until the scripts answer
        // it (shut at once, the tutorial's own "PDA Close" watch, that
        // nags her back, heard it first; OilCon020 round 1).
        if game.support.pda
            && (self.beacon_set || game.support.beacon.is_some())
            && self.pda_since.is_some_and(|t| self.clock - t < PDA_MOST)
        {
            return Intent::default();
        }
        if game.support.pda || asked {
            return self.pda(game.support.pda, wants(PDA_CLOSE));
        }
        // What she took an action on is forgotten once its marker is gone:
        // one the scripts put up again asks for it again (the contract
        // sweep: OilCon001's executive, marked again after she lost him,
        // and OilCon002's helicopter, "Enter the 'Lucky Lady'" once she
        // was out of it; she stood by each with nothing to do).
        self.tagged.retain(|g| marked_again(marks, *g));
        // The scripts offer their context action on what a marker of
        // theirs is on, and she stands at it (a prisoner to release,
        // `[ContextAction.ReleasePrisoner]`): she takes it with the use key.
        // Once taken, one not a contract's is left be (the contract
        // sweep: AllCon008, OilCon005 and PirCon001 each stood at fuel tanks
        // taking "Steal fuel" every 1.5 s, 1,100 times, to the time limit).
        if let Some((g, text)) = game.context.clone()
            && marks.iter().any(|m| {
                m.alive && m.target == g && (for_a_contract(m) || !self.tagged.contains(&g))
            })
        {
            // As the use key does in play (`Game::tick`, which her
            // intents don't pass through), as `--context` does too.
            if self.pressed > PRESS_GAP && !game.input_locked {
                self.pressed = 0.0;
                eprintln!("autoplay {:.1} s: taking {text:?} at {g:#x}", self.clock);
                game.context_taken = Some(g);
                self.tagged.insert(g);
            }
            return Intent::default();
        }
        let chosen = self
            .choose(game, marks)
            .map(|c| self.by_hq_exit(game.focus(), c))
            .map(|c| self.once_bounded(game, c));
        let changed = match (&chosen, &self.goal) {
            // A hold for another reason (out of the HQ, then its own
            // starter) is a new goal for the log (b3s logged the first
            // reason for both).
            // (By the reason, before its first comma: not what it is for,
            // whose distance changes as she falls out of the interior.)
            (Some((Goal::Hold, why)), Some(Goal::Hold)) => {
                why.split(',').next() != self.what.split(',').next()
            }
            (Some((a, _)), Some(b)) => !a.same(b),
            (None, None) => false,
            _ => true,
        };
        if changed {
            self.what = chosen
                .as_ref()
                .map_or_else(|| "nothing to do".to_owned(), |c| c.1.clone());
            eprintln!(
                "autoplay {:.1} s: {}, from {:.1}",
                self.clock,
                self.what,
                game.focus()
            );
            let here = game.focus();
            if let (Some(Goal::Shoot(i)), Some((who, spot))) = (&self.goal, self.vantage)
                && *i == who
            {
                self.broken_off = Some(BrokenOff {
                    who,
                    spot,
                    here,
                    at: self.clock,
                    best: self.best,
                    moved: self.moved,
                });
            }
            self.fresh_headway();
            if let Some((Goal::Shoot(i), _)) = &chosen
                && let Some(b) = self.broken_off.take()
                && b.who == *i
                && let Some(b) = b.resumed(self.vantage, here, self.clock)
            {
                (self.best, self.moved) = (b.best, b.moved);
            }
            self.arrived = None;
            self.steady = 0.0;
            self.blocked = 0.0;
            self.sidestep = None;
            self.reversing = None;
            self.stalled = 0.0;
            self.stall_spot = None;
            self.way = None;
            self.gunning = 0.0;
            self.drive_hops = 0;
        }
        // The same mark, but another place to stand for it (out from the
        // outpost's point to where she throws the smoke): not there yet,
        // or she goes round it without ever stepping on it (nightly 12-16:
        // ChiCon050 went round her spot for 770 s, one man short, and
        // never called the soldiers in again).
        if let (Some((new, _)), Some(old)) = (&chosen, &self.goal)
            && new.elsewhere(old)
        {
            self.arrived = None;
        }
        self.goal = chosen.map(|c| c.0);
        // Got out to deliver; back into a vehicle while the delivery still
        // stands is a delivery that failed (b3i: 1,985 times), logged.
        if changed {
            let standing = |g: u32| self.deliveries.iter().any(|d| d.dest == g);
            if matches!(self.goal, Some(Goal::GetOut))
                && let Some((g, _)) = self.waiting
                && standing(g)
            {
                self.delivery_exit = Some((g, self.clock));
            } else if self.what.starts_with("getting into")
                && let Some((g, at)) = self.delivery_exit.take()
                && standing(g)
            {
                eprintln!(
                    "autoplay {:.1} s: delivery failed: got out at {g:#x} {:.1} s ago and it still \
                     stands: {}",
                    self.clock,
                    self.clock - at,
                    self.what
                );
            }
        }
        // The scripts' prompt on what she went to (a verify on a body, a
        // starter's talk) is taken with the use key, as a player would.
        if let (Some(Goal::Reach { target, .. }), Some((g, text))) = (&self.goal, &game.context)
            && g == target
            && self.clock - self.context_pressed > PRESS_AGAIN
        {
            eprintln!(
                "autoplay {:.1} s: taking {text:?} at {}",
                self.clock, self.what
            );
            self.context_pressed = self.clock;
            game.context_taken = Some(*g);
            self.tagged.insert(*g);
        }
        // At a body to verify still driving: out, as the scripts offer the
        // prompt on foot (ChiCon003's HVT, shot from the M1A2: she sat on
        // him 1,400 s, the prompt never offered).
        if let (Some(Goal::Reach { target, .. }), Some(_)) = (&self.goal, self.arrived)
            && !self.leave
            && game
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.driving.is_some())
            && game
                .scene
                .people
                .npcs
                .iter()
                .any(|n| n.spawn == Some(*target) && !n.alive)
        {
            eprintln!(
                "autoplay {:.1} s: at the body to verify, driving: getting out",
                self.clock
            );
            self.leave = true;
        }
        // Kept to until she is out ([`Self::leave`]), her goal the same: a
        // goal to get out, judged anew each tick, came and went as she
        // rolled on.
        if !self.leave && self.out_by_nobody_yet(game, marks) {
            eprintln!(
                "autoplay {:.1} s: by the place, nobody standing there yet: getting out",
                self.clock
            );
            self.leave = true;
        }
        if let (Some(Goal::Reach { target, .. }), Some(t)) = (&self.goal, self.arrived)
            && self.waiting.is_none_or(|w| w.0 != *target)
        {
            self.waiting = Some((*target, t));
        }
        // Driven to a delivery point and nothing happens there: she gets
        // out. A delivery of the vehicle itself counts as she leaves it
        // (`MrxTaskObjectiveDeliver` hears her climb out; MecCon001's
        // "Park inside the garage": round 6 sat in the truck at 0 m for
        // 1500 s).
        if let (Some(Goal::Reach { target, .. }), Some((w, since))) = (&self.goal, self.waiting)
            && w == *target
            && !self.leave
            && self.clock - since > DELIVER_AFTER
            && marks
                .iter()
                .any(|m| m.target == w && m.alive && m.kind == "deliverable")
            // Not while what she brings is read as short of the place:
            // she drives on in first ([`Self::choose`]). (OilCon021, the
            // contract sweep: the scooter stood 10.6 m from the mail drop,
            // its radius 8 m; each time she got in to drive on in, the
            // wait kept from before got her out again, 1,450 s.)
            && !self
                .deliveries
                .iter()
                .any(|d| d.dest == w && !d.arrived())
            && let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving)
            && self.may_get_out(game, i)
        {
            eprintln!(
                "autoplay {:.1} s: at {} in the {} with nothing happening: getting out",
                self.clock, self.what, game.scene.vehicles[i].spec.label
            );
            self.leave = true;
        }
        if self.clock >= self.next_report {
            self.next_report = self.clock + REPORT;
            self.report(game);
        }
        // In a helicopter she can't fly (round 38's AllCon002: boarding at
        // the HQ she got the Coanda by the tank, which climbed to 62 km):
        // out, and not that one again.
        // A race she flies, though ([`Self::fly`]: AllCon008's Coanda,
        // run on foot past its 20 s legs on the 12-14 nightly).
        let heli = game
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .filter(|&i| game.scene.vehicles[i].spec.is_helicopter());
        let since = match (heli, self.heli_seated) {
            (Some(i), Some((j, t))) if i == j => t,
            (Some(i), _) => {
                self.heli_seated = Some((i, self.clock));
                self.clock
            }
            (None, _) => {
                self.heli_seated = None;
                self.clock
            }
        };
        if let Some(i) = heli
            && !self.racing()
            && self.clock - since > FLY_SEATED_FOR
            && !self.leave
        {
            eprintln!(
                "autoplay {:.1} s: in the {}, which she doesn't fly: getting out",
                self.clock, game.scene.vehicles[i].spec.label
            );
            self.leave = true;
            if !self.left_rides.contains(&i) {
                self.left_rides.push(i);
            }
        }
        let sturdy = |target: &u32| game.scene.props.sturdy.contains(target);
        // Her launcher spent (round 13: three tanks took all her rockets,
        // and she stood aimed at the fourth for 2100 s), a strike brings
        // down what she would have blown up.
        let spent = game.combat.launcher_rounds.is_some() && game.combat.launcher_empty();
        // Unless an emplaced gun in reach of it does instead (`blast`).
        let dry = self.dry_guns.clone();
        let gun = |at: &Vec3| {
            game.combat.manned.is_some()
                || game.scene.player.as_ref().is_some_and(|p| {
                    game.placed
                        .emplacement_for(
                            &game.scene.props,
                            p.character.position,
                            *at,
                            MAN_SEEK,
                            MANNED_REACH,
                            |g| {
                                !dry.iter().any(|d| {
                                    d.with_y(0.0).distance(g.with_y(0.0)) < crate::placed::MAN_REACH
                                })
                            },
                        )
                        .is_some()
                })
        };
        // Nor while she drives something with a cannon, which fires on it
        // (PmcCon016 round 4: out of the race's Panhard to call a bomb on a
        // pylon, and the race ran out).
        let cannon = game
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| game.scene.vehicles.get(i))
            .is_some_and(|v| v.spec.cannon());
        // (Not a sturdy one first: PmcCon031 round 11 tried her rifle on
        // each of its 50 columns in turn and brought none down.)
        let rifle = matches!(&self.goal, Some(Goal::Blast { target, at })
            if takes_rounds(game, *target)
                && Self::rifle_ready(game)
                // Not with an emplaced gun by her whose rounds blow up and
                // reach it (`blast`).
                && !game
                    .scene
                    .player
                    .as_ref()
                    .is_some_and(|p| self.gun_by(game, p.character.position, *target, *at).is_some())
                // Nor manning one (the last car out of its reach).
                && game.combat.manned.is_none()
                // Not one that has stood through her rounds a while: blown
                // up instead (PmcCon031 round 14: its columns stood through
                // 240 rounds from the MG platform).
                // Nor any other of its kind after that.
                && !game
                    .scene
                    .props
                    .get(*target)
                    .is_some_and(|(p, _)| self.rifle_failed.contains(&p.template))
                && self
                    .rifle_on
                    .is_none_or(|(t, spent)| t != *target || spent < self.rifle_try(game, t)));
        // One of a kind her rounds have broken before is only passed over
        // for now: the rest of its kind still fall to them (PmcCon031 round
        // 28: one column of 50, behind the MG platform's rail, and she put
        // her rockets into all the rest).
        if let Some((t, spent)) = self.rifle_on
            && spent >= self.rifle_try(game, t)
            && let Some((p, _)) = game.scene.props.get(t)
            && self.rifle_broke.contains(&p.template)
        {
            eprintln!(
                "autoplay {:.1} s: {t:#x} stood through {spent:.0} s of her rifle: passed over \
                 for {KEEP_PASS:.0} s (her rounds broke others of its kind)",
                self.clock
            );
            self.passed.push((t, self.clock + KEEP_PASS));
            self.rifle_on = None;
        } else if let Some((t, spent)) = self.rifle_on
            && spent >= RIFLE_TRY
            && let Some((p, _)) = game.scene.props.get(t)
            && self.rifle_failed.insert(p.template)
        {
            eprintln!(
                "autoplay {:.1} s: {t:#x} stood through {spent:.0} s of her rifle: its kind \
                 ({:08x}) is blown up from now on",
                self.clock, p.template
            );
        }
        self.guns_first
            .retain(|g| marks.iter().any(|m| m.target == *g && m.alive));
        // A call the scripts turned down: the guns that stop it first, or,
        // where it was for such a gun or none is known, not again on that.
        if std::mem::take(&mut self.support_denied)
            && let Some(Goal::Blast { target, .. }) = &self.goal
            && !self.no_strike.contains(target)
        {
            let own = !clears_first(&self.anti_air, marks, *target);
            eprintln!(
                "autoplay {:.1} s: support turned down for {target:#x} (anti-air up: {:x?}): {}",
                self.clock,
                self.anti_air.iter().map(|a| a.0).collect::<Vec<_>>(),
                if own {
                    "her own weapons from now on"
                } else {
                    "those first"
                }
            );
            if own {
                self.no_strike.push(*target);
            } else if !self.guns_first.contains(target) {
                self.guns_first.push(*target);
            }
        }
        let striking = !rifle
            && matches!(&self.goal, Some(Goal::Blast { target, at })
                if may_strike(&self.no_strike, *target)
                    // Nor on a gun that would turn it down.
                    && self.anti_air.iter().all(|a| a.0 != *target)
                    && ((sturdy(target) && !cannon) || (spent && !gun(at) && !cannon)))
            || matches!(self.goal, Some(Goal::Deliver(_)))
            // Her weapons put away by the scripts, or her goal held outside
            // her bounds, a strike on offer: what they score is struck
            // (PmcCon018).
            || (matches!(&self.goal, Some(Goal::Blast { target, .. })
                    if self.death_watched.iter().any(|(g, _)| g == target))
                && self.strike_scored(game));
        // A call she is no longer after is put away: the designator goes
        // with a weapon taken up (twice from the satellite's view).
        if !striking && (game.support.busy() || game.support.holding()) {
            return Intent {
                trigger: Trigger {
                    select: Some(Weapon::Rifle),
                    ..Trigger::default()
                },
                ..Intent::default()
            };
        }
        // Riding in the scripts' helicopter (the Lucky Lady): she sits
        // until it has stood still a while and what she is after is
        // elsewhere, then gets out.
        if let Some(h) = game.aboard {
            let here = game.focus();
            let since = match self.ride_still {
                Some((g, at, t)) if g == h && at.distance(here) < 1.0 => t,
                _ => {
                    self.ride_still = Some((h, here, self.clock));
                    self.clock
                }
            };
            let after_it = matches!(&self.goal, Some(Goal::Reach { target, .. }) if *target == h);
            // Still marked a while after she got in: the objective that
            // waits for her getting in came after she did (PmcCon003's
            // comes with Ewan's last line, round 4): out, and in again.
            let boarded = match self.boarded {
                Some(b) if b.0 == h => b,
                _ => *self.boarded.insert((h, self.clock)),
            };
            if after_it && self.clock - boarded.1 > RIDE_AGAIN && game.context_taken.is_none() {
                eprintln!(
                    "autoplay {:.1} s: {h:#x} still marked {RIDE_AGAIN:.0} s after getting in: out and in again",
                    self.clock
                );
                game.context_taken = Some(h);
                self.boarded = None;
                self.acted = Some((h, self.clock));
                return Intent::default();
            }
            if !after_it && self.clock - since > RIDE_STILL && game.context_taken.is_none() {
                eprintln!(
                    "autoplay {:.1} s: {h:#x} still for {RIDE_STILL:.0} s at {here:.1}: getting out",
                    self.clock
                );
                game.context_taken = Some(h);
                self.ride_still = None;
                self.boarded = None;
            }
            return Intent::default();
        }
        let acting = match &self.goal {
            Some(Goal::Reach { target, .. }) => marks
                .iter()
                .find(|m| m.target == *target && m.kind == ACTION_KIND)
                .map(|m| (m.target, m.at)),
            _ => None,
        };
        // Lost on the way and driven up to: they follow again from close by,
        // into her vehicle. OilCon001 on the 12-28 nightly: she got out
        // as the executive got in, and went for another vehicle 115 m off.
        // (Timed from where she got out before, not from where she stops:
        // something may stop her short.)
        let lost = acting.filter(|(target, _)| {
            self.lost.contains(target)
                && (game.scene.player.as_ref()).is_some_and(|p| p.driving.is_some())
        });
        self.pick_up = self
            .pick_up
            .filter(|(who, _)| lost.is_some_and(|(target, _)| target == *who));
        if let Some((target, at)) = lost
            && self.pick_up.is_none()
            && (at - game.focus()).with_y(0.0).length() < ACTION_GET_OUT
        {
            self.pick_up = Some((target, self.clock));
        }
        let picking_up = lost.is_some()
            && self
                .pick_up
                .is_none_or(|(_, t)| self.clock - t <= PICK_UP_FOR);
        if let Some((target, at)) = acting.filter(|_| !picking_up) {
            // Prompts are taken on foot: driving up to it she gets out
            // (round 30 sat in a tank 6 m from PlayerLocation_PMC for
            // 3700 s).
            let driving = game
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.driving.is_some());
            if driving && !self.leave && (at - game.focus()).with_y(0.0).length() < ACTION_GET_OUT {
                eprintln!(
                    "autoplay {:.1} s: by {target:#x}'s prompt in a vehicle: getting out",
                    self.clock
                );
                self.leave = true;
            }
            self.act(game, target, at);
        }
        // A place to get herself to (a delivery of her, on foot) is gone
        // to as close as an action's: its distance can be under her own
        // arrival's (PmcCon033 round 7: 2.3 m from the scripts, and she
        // stood 450 s 3 m off the pistol range's point).
        let close = game
            .scene
            .player
            .as_ref()
            .is_some_and(|p| p.driving.is_none())
            && matches!(&self.goal, Some(Goal::Reach { target, .. }) if marks
                .iter()
                .any(|m| m.target == *target && m.kind == "deliverable"));
        // Its rounds spent: off it, for good (PmcCon031 round 27: she stood
        // 190 s aimed at a column with the grenade launcher's 50 gone).
        if let Some(m) = &game.combat.manned
            && m.rounds == 0
        {
            if !self.fired_dry(m.pivot) {
                eprintln!(
                    "autoplay {:.1} s: the emplaced gun {:#x} is out of rounds: off it",
                    self.clock, m.entity
                );
                self.dry_guns.push(m.pivot);
            }
            return Intent {
                use_pressed: true,
                ..Intent::default()
            };
        }
        // Manning an emplaced gun, with nothing left for it to fire on:
        // off it (the use key again), to go on. With nothing at all to do
        // she stays on it: PmcCon031's cars come one at a time, up to 10 s
        // apart, each to be hit within 9 s (from the scripts).
        if game.combat.manned.is_some() && !matches!(self.goal, Some(Goal::Blast { .. }) | None) {
            return Intent {
                use_pressed: true,
                ..Intent::default()
            };
        }
        // At the wheel outside every region she is kept in (the scripts'
        // out-of-bounds timer running): straight back in, before anything
        // else.
        if let Some(p) = game.scene.player.as_ref()
            && p.driving.is_some()
            && !self.keep.is_empty()
            && !within(&self.keep, p.character.position)
        {
            let home = keep_goal(&self.keep, p.character.position, p.character.position);
            return self.travel(game, home, ARRIVE, dt);
        }
        // Outside a region the scripts keep her in, or wait for her to come
        // back into: into it before anything else, on foot (PmcCon032: an
        // "exit" from its gallery border 0x12D359 locks her fire, and only
        // stepping back in frees it; the bot stood 4.1 m off, by the
        // objective, and every trigger pull for 600 s was eaten).
        if let Some(p) = game.scene.player.as_ref()
            && p.driving.is_none()
            && game.combat.manned.is_none()
            && let Some(inside) =
                step_in_point(&self.keep, p.character.position, game.combat.fire_lock)
        {
            if self.step_in_said.is_none_or(|t| self.clock - t > 10.0) {
                self.step_in_said = Some(self.clock);
                eprintln!(
                    "autoplay {:.1} s: outside a region the scripts keep her in: stepping in at {inside:.1}",
                    self.clock
                );
            }
            return self.walk(game, inside, STEP_IN_ARRIVE, dt);
        }
        match self.goal.clone() {
            None => self.idle(game, dt),
            Some(Goal::Reach { at, .. }) if picking_up => self.travel(game, at, PICK_UP_NEAR, dt),
            Some(Goal::Reach { at, .. }) if acting.is_some() || close => {
                self.travel(game, at, ACTION_ARRIVE, dt)
            }
            Some(Goal::Reach { at, .. }) => self.travel(game, at, ARRIVE, dt),
            Some(Goal::Shoot(i)) => self.shoot(game, i, dt),
            Some(Goal::Blast { target, at }) if rifle => self.rifle_at(game, target, at, dt),
            Some(Goal::Blast { at, .. }) if striking => self.strike(game, at, dt),
            Some(Goal::Blast { target, at }) => self.blast(game, target, at, dt),
            Some(Goal::Board(i)) => self.board(game, i, dt),
            Some(Goal::Open(target)) => self.open(game, target, dt),
            Some(Goal::Take(key)) => self.take(game, key, dt),
            Some(Goal::Deliver(key)) => self.deliver(game, &key, dt),
            Some(Goal::Use { target, at, reach }) => {
                let here = game.focus();
                let driving = game.scene.player.as_ref().and_then(|p| p.driving);
                if driving.is_some() {
                    return self.travel(game, at, USE_FROM * 0.6, dt);
                }
                // The action the game offers her there is taken with the
                // use key, as the keyboard's use key takes it
                // (`Game::tick`), a press at a time; only the game's offer
                // counts, never being near.
                let offered = game.context.as_ref().is_some_and(|c| c.0 == target);
                let flat = here.with_y(0.0).distance(at.with_y(0.0));
                match use_step(flat, reach, offered, game.input_locked) {
                    UseStep::Press => {
                        if self.pressed > PRESS_GAP {
                            self.pressed = 0.0;
                            eprintln!(
                                "autoplay {:.1} s: taking the action at {target:#x}, offered, {flat:.2} m off flat (reach {reach})",
                                self.clock
                            );
                            game.context_taken = Some(target);
                        }
                        Intent::default()
                    }
                    UseStep::Wait => Intent::default(),
                    UseStep::CloseIn(arrive) => self.travel(game, at, arrive, dt),
                }
            }
            Some(Goal::Hold) => Intent::default(),
            Some(Goal::GetOut) => match game.scene.player.as_ref().and_then(|p| p.driving) {
                Some(i) => {
                    let speed = vehicle_state(game, i).map_or(0.0, |s| s.1);
                    self.press(speed)
                }
                None => self.idle(game, dt),
            },
        }
    }

    /// The emplaced gun by `here` ([`GUN_BY`]) that breaks `target` (at
    /// `at`): one whose rounds blow up, or any if rounds break it
    /// ([`takes_rounds`]); that reaches and turns to it
    /// ([`BLAST_GUN_REACH`]) and that she hasn't fired dry: where it stands.
    /// (PmcCon031's heavy MG broke its last three columns in a second, her
    /// rifle's 240 rounds spent on the rest, round 36 of its thread.)
    fn gun_by(&self, game: &Game, here: Vec3, target: u32, at: Vec3) -> Option<Vec3> {
        // Not for one a gun here couldn't turn to: the two heavy MGs on
        // PmcCon031's platform stand 1.5 m apart, and she walked to one and
        // manned the other, on and off it 5 times a tick (round 38).
        if self.uncovered.contains(&target) {
            return None;
        }
        let w = game.scene.world.as_ref()?;
        let props = &game.scene.props;
        let rounds = takes_rounds(game, target);
        game.placed
            .emplacement_for(props, here, at, GUN_BY, BLAST_GUN_REACH, |g| {
                !self.fired_dry(g)
                    && game
                        .placed
                        .emplacement_near(props, &w.index.template_db, g)
                        .is_some_and(|m| {
                            (rounds || m.weapon.ammo.blast.is_some())
                                && gun_point(game, &m, target, at).is_some()
                        })
            })
    }

    /// How long (seconds, with a clear shot) she gives her rifle on
    /// `target` before passing it over: less for a kind it has broken.
    /// Only near: far off, her rounds take longer (PmcCon034's statues at
    /// 150 m, passed over after 5 s, round 39 of PmcCon031's thread).
    fn rifle_try(&self, game: &Game, target: u32) -> f32 {
        let here = game.focus();
        match game.scene.props.get(target) {
            Some((p, _))
                if self.rifle_broke.contains(&p.template)
                    && p.position.distance(here) < SHOOT_RANGE =>
            {
                RIFLE_RETRY
            }
            _ => RIFLE_TRY,
        }
    }

    /// Whether the emplaced gun standing at `g` is one she fired dry.
    fn fired_dry(&self, g: Vec3) -> bool {
        self.dry_guns
            .iter()
            .any(|d| d.with_y(0.0).distance(g.with_y(0.0)) < crate::placed::MAN_REACH)
    }

    /// At an action objective's object `target` (`MrxTaskObjectiveAction`:
    /// "Enter office", "Board the Lucky Lady"), the prompt the scripts put
    /// on it (`Pg.AddContextAction`) is taken with the use key, as a player
    /// would; again after [`ACTION_AGAIN`] while it is still offered. There
    /// and not offered it (above or below her), she says so once.
    fn act(&mut self, game: &mut Game, target: u32, at: Vec3) {
        let offered = game.context.as_ref().is_some_and(|(g, _)| *g == target);
        let again = self
            .acted
            .is_none_or(|(g, t)| g != target || self.clock - t > ACTION_AGAIN);
        if offered && again && !game.input_locked && game.context_taken.is_none() {
            eprintln!(
                "autoplay {:.1} s: taking the prompt at {target:#x}",
                self.clock
            );
            game.context_taken = Some(target);
            self.acted = Some((target, self.clock));
        } else if !offered && self.arrived.is_some() && self.short_logged != Some(target) {
            let here = game.focus();
            eprintln!(
                "autoplay {:.1} s: at {target:#x} ({at:.1}) from {here:.1}, no prompt offered",
                self.clock
            );
            self.short_logged = Some(target);
            // Under or over it (the oil rig's office, a deck 43 m over
            // the ground she walked to: round 3), with no way up found:
            // she hops onto its floor, as a stuck way does.
            if (at.y - here.y).abs() > ACTION_RISE {
                let still = self.since_moved();
                self.hop(game, at, still);
                self.arrived = None;
                self.fresh_headway();
            }
        }
    }

    /// Calls in the support item `key` she holds, as a player does: her
    /// PDA shut, the item chosen in the support menu and taken, its
    /// designator thrown (or aimed and confirmed).
    fn deliver(&mut self, game: &mut Game, key: &str, dt: f32) -> Intent {
        let mut intent = Intent::default();
        if game.support.pda {
            self.tapped = !self.tapped;
            intent.trigger.pda = self.tapped;
            return intent;
        }
        // The menu open again with the smoke already handed her (round 12
        // reopened it the frame after the call, its item not yet taken off
        // her stock, and stood 3300 s with the menu up and the smoke
        // unthrown): a weapon taken up shuts it, then the throw.
        if game.combat.to_throw && game.support.phase == Phase::Menu {
            intent.trigger.select = Some(Weapon::Rifle);
            return intent;
        }
        if game.combat.to_throw {
            // Towards where it is to land, if that is known: a throw the
            // other way can fall outside a drop zone's reach.
            if let (Some(at), Some(p)) = (self.deliver_at.get(), game.scene.player.as_ref()) {
                let to = (at - p.character.position).with_y(0.0);
                let yaw = to.x.atan2(to.z);
                if wrap(yaw - p.yaw).abs() > FACE_THROW {
                    intent.look = turn_to(p, yaw, CRUISE_PITCH, dt);
                    return intent;
                }
            }
            intent.trigger.throw = true;
            return intent;
        }
        match game.support.phase {
            // Not again while the call just made is answered.
            Phase::Idle
                if self
                    .delivered
                    .is_some_and(|t| self.clock - t < DESIGNATOR_WAIT) => {}
            Phase::Idle => {
                if let Some(i) = game
                    .support
                    .entries()
                    .iter()
                    .position(|e| matches!(e, Entry::Stocked(s) if s.key == key))
                {
                    game.support.selected = i;
                    intent.trigger.support = true;
                }
            }
            Phase::Menu => {
                intent.use_pressed = true;
                self.delivered = Some(self.clock);
                eprintln!("autoplay {:.1} s: calling in {key}", self.clock);
            }
            Phase::Designating { aim, .. } => match aim {
                Aim::Satellite => {
                    self.tapped = !self.tapped;
                    intent.trigger.fire = self.tapped;
                }
                Aim::Laser => intent.trigger.fire = true,
            },
            // A satellite item's view and wheel: confirmed where it opens,
            // each wedge pressed as the needle comes into it.
            Phase::Viewing { .. } => {
                self.tapped = !self.tapped;
                intent.trigger.fire = self.tapped;
            }
            Phase::Timing { .. } => {
                self.tapped = !self.tapped;
                intent.trigger.fire = self.tapped && game.support.wheel_ready();
            }
            _ => {}
        }
        intent
    }

    /// What to do next, and words for the log.
    /// The regions she is to keep within, of those the scripts watch her
    /// leave (`exits`) and come into (`entries`): the bounds of her contract
    /// are watched on "exit" from the first (`MrxMissionBoundary`,
    /// `MrxShootingGallery`), and on "enter" only once she has left them;
    /// those are gone back into. One watched on "enter" first only starts
    /// something: AllCon002's `Reg_AllCon002_Strikes` brings the Chinese
    /// airstrikes down on her while she is in it and calls them off as she
    /// leaves. Kept in it on the 12-15 nightly, she stood at its edge, short
    /// of the launchers, till Caracas fell, twice.
    pub fn sort_regions(&mut self, exits: Vec<Keep>, entries: Vec<Keep>) -> Vec<Keep> {
        let mut keep: Vec<Keep> = exits
            .into_iter()
            .filter(|k| !self.triggers.contains(&k.guid))
            .collect();
        self.boundaries.extend(keep.iter().map(|k| k.guid));
        for k in entries {
            if !self.boundaries.contains(&k.guid) {
                self.triggers.insert(k.guid);
            } else if !keep.iter().any(|h| h.guid == k.guid) {
                keep.push(k);
            }
        }
        keep
    }

    /// The contract she is on changed: to another (`on`), or to none.
    pub fn contract_changed(&mut self, on: bool) {
        self.contract_since = on.then_some(self.clock);
        self.led.clear();
        self.lost.clear();
        self.not_coming.clear();
    }

    /// The goal chosen (`chosen`), put off while [`bounds_to_come`].
    fn once_bounded(&self, game: &Game, chosen: (Goal, String)) -> (Goal, String) {
        let on_foot = (game.scene.player.as_ref()).is_some_and(|p| p.driving.is_none());
        if matches!(chosen.0, Goal::Reach { .. })
            && on_foot
            && strike_line(&game.support.entries()).is_some()
            && bounds_to_come(self.contract_since.map(|t| self.clock - t), &self.keep)
        {
            return (
                Goal::Hold,
                format!(
                    "a strike in hand and no bounds watched yet, waiting for them before {}",
                    chosen.1
                ),
            );
        }
        chosen
    }

    /// The goal chosen (`chosen`), by way of the HQ's exit when she is in
    /// an HQ and it is outside ([`hq_leg`]).
    fn by_hq_exit(&self, here: Vec3, chosen: (Goal, String)) -> (Goal, String) {
        let at = match &chosen.0 {
            Goal::Reach { at, .. } | Goal::Blast { at, .. } | Goal::Use { at, .. } => Some(*at),
            _ => None,
        };
        let pending = starter_pending(&self.own_starters, &self.talks);
        match hq_leg(self.in_hq, here, at, &self.exits, pending) {
            HqLeg::Go => chosen,
            HqLeg::Exit((target, at, reach)) => (
                Goal::Use { target, at, reach },
                format!("leaving the HQ by its exit {target:#x} for {}", chosen.1),
            ),
            HqLeg::WaitStarter => (
                Goal::Hold,
                format!(
                    "in the HQ with a contract of its own starter on offer, waiting for the starter's talk, not {}",
                    chosen.1
                ),
            ),
            HqLeg::Wait => (
                Goal::Hold,
                format!(
                    "in the HQ with no exit offered, waiting to be out, for {}",
                    chosen.1
                ),
            ),
        }
    }

    fn choose(&self, game: &Game, marks: &[Mark]) -> Option<(Goal, String)> {
        // A race on, in a vehicle: the contract's next checkpoint before
        // anything else (round 35: OilCon005 left its race for a job's fuel,
        // ChiCon008 waited at a barrel).
        if self.racing()
            && let Some(p) = game.scene.player.as_ref()
            && p.driving.is_some()
            && let Some(m) = marks
                .iter()
                .filter(|m| m.alive && m.kind == "deliverable" && for_a_contract(m))
                .min_by(|a, b| {
                    a.at.distance(game.focus())
                        .total_cmp(&b.at.distance(game.focus()))
                })
        {
            let at = race_aim(m.at, self.race_next);
            return Some((
                Goal::Reach {
                    target: m.target,
                    at,
                },
                format!("racing to {} ({:#x}), aiming at {at:.0}", m.name, m.target),
            ));
        }
        // A race on and her out of the ride she got out of to reach its
        // wheel: back into it, at the wheel (the sweep's GurCon003 raced
        // on foot from the Piranha till its timer ran out).
        if self.racing()
            && let Some(i) = self.reboard
            && let Some(p) = game.scene.player.as_ref()
            && p.driving.is_none()
            && game.scene.vehicles.get(i).is_some_and(|v| !v.wrecked)
        {
            return Some((
                Goal::Board(i),
                format!(
                    "getting back into the {} at the wheel for the race",
                    game.scene.vehicles[i].spec.label
                ),
            ));
        }
        // Her weapons put away by the scripts and a strike to call (the
        // airstrike challenge, PmcCon018: weapons off, two practice laser
        // strikes, points for the vehicles and barrels it spawns): the
        // thickest knot of what they wait to die, in calling reach of her
        // bounds.
        // So too while her goal is held outside her bounds (the 11-27
        // checks: its marker 106 m out, she stood at the edge 540 s with
        // a practice laser in the menu and never called it).
        // Not off a contract with one on offer, though: the contract
        // comes first, as below (the sniper3 check of PmcCon034, 11-27:
        // her weapons put away by its cancel, she called satellite strikes
        // on PmcJob001's targets for 600 s instead of taking it again).
        if self.on_offer.is_empty()
            && self.strike_scored(game)
            && let Some((target, at, n)) = strike_knot(
                &self
                    .death_watched
                    .iter()
                    .filter(|(g, _)| !self.unlased.contains(g))
                    .copied()
                    .collect::<Vec<_>>(),
                &self.keep,
                game.focus(),
                call_reach(&game.support.entries()),
            )
        {
            return Some((
                Goal::Blast { target, at },
                format!(
                    "striking {target:#x} and {} more the scripts score, by it",
                    n - 1
                ),
            ));
        }
        // Off a contract with one on offer, a job's or collection's marks
        // wait: the contract comes first (story run B3: she called
        // satellite bombs on PmcJob001's treasures from the PMC HQ).
        let kept: Vec<Mark>;
        let marks = if !self.on_offer.is_empty() {
            kept = marks
                .iter()
                .filter(|m| for_a_contract(m))
                .cloned()
                .collect();
            &kept[..]
        } else {
            marks
        };
        // A countdown of the scripts' running (OilCon002's 15 minutes from
        // the second post; rounds 16 and 18 lost it to fights and pickups on
        // the way): only close fights, no detours for crates or pickups.
        let hurry = self.clock < self.hurry_until;
        let p = game.scene.player.as_ref()?;
        let here = game.focus();
        let npcs = &game.scene.people.npcs;
        let vehicles = &game.scene.vehicles;
        let driving = p.driving;
        // Soldiers fighting her close by, while she's on foot; and those
        // round a truck with goods on it near her, before she drives it
        // off (PirCon003 round 61: three ran after the parrot truck and
        // a grenade broke its boxes when it caught on a wall).
        // For at most [`GUARD_MOST`]: a base keeps sending more
        // (PirCon004 round 75: 1000 s went on its soldiers and their
        // drops before she took the truck).
        let guarding = self
            .guard_until
            .get()
            .is_none_or(|until| self.clock < until);
        let guarded: Vec<Vec3> = (0..vehicles.len())
            .filter(|_| guarding)
            .filter(|&j| game.scene.props.carrying(j))
            .filter_map(|j| vehicle_at(game, j))
            .map(|t| t.w_axis.truncate())
            .filter(|c| c.distance(here) < CARGO_NEAR)
            .collect();
        // Not while she swims: she can't fire (OilCon002 round 3), and
        // getting on to dry ground is the way out.
        // Nor with a delivery's smoke in her hand: thrown first, a second's
        // work (else it is put away and the call is lost).
        let throwing = matches!(self.goal, Some(Goal::Deliver(_)))
            && (game.combat.to_throw
                || self
                    .delivered
                    .is_some_and(|t| self.clock - t < DESIGNATOR_WAIT));
        let led = game.scene.people.followers();
        // Nor with her rifle empty: she can't (PmcCon001 round r3 aimed at one
        // for 2,170 s with no rounds left); she restocks first.
        if driving.is_none()
            && !p.swimming()
            && !throwing
            && game.combat.rifle_rounds.total() > 0
            && let Some((i, d)) = npcs
                .iter()
                .enumerate()
                // One going for someone following her as well (the
                // contract sweep's ChiCon001: an Allied soldier 6 m off
                // shot the VIP behind her, 14 s after she freed them, while
                // she walked on; the contract was cancelled).
                .filter(|(_, n)| {
                    n.alive
                        && n.soldier
                        && (n.alert
                            || n.foe_at
                                .is_some_and(|f| led.iter().any(|l| l.distance(f) < LED_NEAR)))
                })
                .filter(|(_, n)| {
                    !self.unseen.iter().any(|&(at, until)| {
                        until > self.clock && at.distance(n.character.position) < UNSEEN_NEAR
                    })
                })
                .map(|(i, n)| {
                    let at = n.character.position;
                    (
                        i,
                        at.distance(here),
                        guarded.iter().any(|c| c.distance(at) < CARGO_GUARD),
                    )
                })
                .filter(|&(_, d, guard)| d < if hurry { DEFEND_HURRIED } else { DEFEND } || guard)
                .inspect(|&(_, d, _)| {
                    if d >= DEFEND && self.guard_until.get().is_none() {
                        self.guard_until.set(Some(self.clock + GUARD_MOST));
                    }
                })
                .map(|(i, d, _)| (i, d))
                .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            // A ride the scripts mark for her close by: in it first, as a
            // fight beside it can wreck it (a grenade did, and the
            // contract was lost).
            let rides: Vec<Ride> = vehicles
                .iter()
                .enumerate()
                .map(|(j, v)| Ride {
                    guid: v.guid,
                    at: vehicle_at(game, j).map(|t| t.w_axis.truncate()),
                    usable: !v.wrecked
                        && v.id.is_some()
                        && v.crew.is_empty()
                        && !game.scene.props.carrying(j),
                })
                .collect();
            if let Some((j, m, dj)) = board_first(marks, &rides, here) {
                return Some((
                    Goal::Board(j),
                    format!(
                        "getting into {} ({}), {dj:.0} m off, before fighting back a soldier {d:.0} m off",
                        m.name, vehicles[j].spec.label
                    ),
                ));
            }
            return Some((
                Goal::Shoot(i),
                format!("fighting back a soldier {d:.0} m off"),
            ));
        }
        let mut live: Vec<&Mark> = marks
            .iter()
            .filter(|m| m.alive && !(m.kind == "action" && self.tagged.contains(&m.target)))
            .collect();
        // A place saved for last waits while others to deliver to are open.
        if live
            .iter()
            .any(|m| m.kind == "deliverable" && !SAVE_FOR_LAST.contains(&m.name.as_str()))
        {
            live.retain(|m| !SAVE_FOR_LAST.contains(&m.name.as_str()));
        }
        // Someone following her to a place to deliver them goes there
        // first: the rest waits (the contract sweep's ChiCon001 got out
        // with the VIP aboard to bomb a building on the way, and the
        // scripts sent the VIP to stand).
        if !game.scene.people.followers().is_empty() && live.iter().any(|m| m.kind == "deliverable")
        {
            live.retain(|m| m.kind == "deliverable");
        }
        // Every munition marked for her tagged (JetCon001's three bunker
        // busters, `Munitions.ActionTarget`): the pickup the tagging
        // stocked her with (`MunitionsPickup`, the munitions helicopter)
        // is called in, once a while (`DELIVERY_AGAIN`).
        if driving.is_none()
            && !live.iter().any(|m| m.kind == "action")
            && marks
                .iter()
                .any(|m| m.kind == "action" && self.tagged.contains(&m.target))
            // Kept at while its smoke is in her hand: thrown, not left
            // (the contract sweep's JetCon001 called it in five times,
            // never threw the smoke, and the scripts took it back).
            && (self
                .delivered
                .is_none_or(|t| self.clock - t > DELIVERY_AGAIN)
                || game.combat.to_throw
                || game.support.phase != Phase::Idle)
            && let Some(key) = game.support.entries().into_iter().find_map(|e| match e {
                Entry::Stocked(s) if s.key == "MunitionsPickup" => Some(s.key.clone()),
                _ => None,
            })
        {
            return Some((
                Goal::Deliver(key),
                "calling in the munitions pickup for what she tagged".to_owned(),
            ));
        }
        fn nearest(ms: Vec<&Mark>, here: Vec3) -> Option<&Mark> {
            ms.into_iter()
                .min_by(|a, b| a.at.distance(here).total_cmp(&b.at.distance(here)))
        }
        // An outpost to capture: there, the soldier delivery she holds
        // called in (its soldiers take the point), then she stands by.
        let outposts: Vec<&Mark> = live
            .iter()
            .copied()
            .filter(|m| m.kind == "outpost")
            .collect();
        if let Some(m) = nearest(outposts, here) {
            let d = m.at.distance(here);
            // By the flag in a vehicle: out of it, as she calls the soldiers
            // in on foot (OilCon052 on the 12-28 nightly: she sat in an M113
            // 2 m from the flag for 570 s, three soldiers short, and never
            // called again). A helicopter is left by its own rule
            // ([`FLY_SEATED_FOR`]).
            if let Some(i) = driving
                // Across the ground: a flag high over it is walked to.
                && m.at.with_y(0.0).distance(here.with_y(0.0)) < FLAG_ON_FOOT
                && !vehicles.get(i).is_some_and(|v| v.spec.is_helicopter())
                && self.may_get_out(game, i)
            {
                return Some((
                    Goal::GetOut,
                    format!("getting out by {}, to take it on foot", m.name),
                ));
            }
            let held = game.support.entries().into_iter().find_map(|e| match e {
                Entry::Stocked(s) if s.key.starts_with("SoldierDelivery") => Some(s.key.clone()),
                _ => None,
            });
            let again = self
                .delivered
                .is_none_or(|t| self.clock - t > DELIVERY_AGAIN);
            // Kept at while its smoke is in her hand or on its way to it,
            // as the munitions pickup's (nightly 12-12: AllCon050 called
            // SoldierDelivery_AL in 8 times by its outpost and threw the
            // smoke once, the goal back to taking the outpost the moment
            // the menu shut and the smoke put away for her rifle).
            let throwing = game.combat.to_throw
                || self
                    .delivered
                    .is_some_and(|t| self.clock - t < DESIGNATOR_WAIT);
            if d < OUTPOST_NEAR
                && driving.is_none()
                && let Some(key) =
                    held.filter(|_| again || throwing || game.support.phase != Phase::Idle)
            {
                // Out under open sky and clear of the buildings first: a
                // smoke that comes to rest under a roof, or with no room
                // round it, fails the drop zone test (ChiCon053's point is
                // in a shack among the outpost's buildings; nightly
                // 2026-12-12 threw it there 8 times, no delivery came).
                // Worked out once a call ([`heli_land::throw_spot`]).
                let throw = game.scene.world.as_ref().and_then(|w| {
                    let mut ground = crate::drop_zones::Ground {
                        physics: &w.physics,
                        index: &w.index,
                    };
                    let key = (m.target, self.delivered);
                    match self.throw_plan.get() {
                        Some((k, plan)) if k == key => plan,
                        _ => {
                            let plan = heli_land::throw_spot(
                                &mut ground,
                                &heli_land::DELIVERY_ZONE,
                                m.at.with_y(here.y),
                                here,
                            );
                            eprintln!(
                                "autoplay {:.1} s: by the outpost {} ({:#x}) she throws from {:.1?}",
                                self.clock,
                                m.name,
                                m.target,
                                plan
                            );
                            self.throw_plan.set(Some((key, plan)));
                            plan
                        }
                    }
                });
                if game.support.phase == Phase::Idle
                    && let Some((stand, lands)) = throw
                    && stand.with_y(0.0).distance(here.with_y(0.0)) > heli_land::SMOKE_STAND
                {
                    self.deliver_at.set(Some(lands));
                    return Some((
                        Goal::Reach {
                            target: m.target,
                            at: stand,
                        },
                        format!(
                            "stepping out to throw by the outpost {} ({:#x}), to {stand:.1}",
                            m.name, m.target
                        ),
                    ));
                }
                self.deliver_at.set(throw.map(|t| t.1));
                return Some((
                    Goal::Deliver(key.clone()),
                    format!(
                        "calling in {key} by the outpost {} ({:#x})",
                        m.name, m.target
                    ),
                ));
            }
            // Far off, driven there (PirCon052 on the 12-28 nightly: on foot
            // for 23 minutes, an empty jeep 27 m from where she set out).
            // Then from nearer too, should she be on foot again on the way:
            // that night she set out again after a fight 923 m off, empty
            // vehicles 97 to 138 m from her, and it took 800 s more.
            if (m.at - here).with_y(0.0).length() > OUTPOST_ON_FOOT {
                self.far_outpost.set(Some(m.target));
            }
            let beyond = if self.far_outpost.get() == Some(m.target) {
                RIDE_FOR
            } else {
                OUTPOST_ON_FOOT
            };
            if let Some(i) = self.ride_for(game, here, m.at, beyond, &live) {
                return Some(board_for(i, &vehicles[i].spec.label, &m.name, d));
            }
            return Some((
                Goal::Reach {
                    target: m.target,
                    at: m.at,
                },
                format!(
                    "taking the outpost {} ({:#x}), {d:.0} m off",
                    m.name, m.target
                ),
            ));
        }
        // A supply crate down near her or marked (or the one she set out
        // to open): broken open first, for what is inside.
        if driving.is_none()
            && let Some((target, d)) = game
                .scene
                .flights
                .crates_standing()
                .filter(|g| !self.left_shut.contains(g))
                // Only a supply drop, something inside to take, and never
                // a load the scripts wait to have delivered (OilCon002 on
                // the 12-14 nightly: the UH1 set the Listening Post down
                // 4.4 m from its point, and 2 s later she broke it open).
                .filter(|&g| game.scene.flights.crate_leaves_any(g))
                .filter(|&g| {
                    !self
                        .deliveries
                        .iter()
                        .any(|d| d.targets.iter().any(|t| t.0 == g))
                })
                .filter_map(|g| {
                    let (at, _) = game.scene.flights.crate_standing(g)?;
                    let d = at.distance(here);
                    let wanted = live.iter().any(|m| m.target == g)
                        || self.opening.is_some_and(|o| o.0 == g)
                        || (!hurry && d < OPEN_NEAR);
                    wanted.then_some((g, d))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
        {
            return Some((
                Goal::Open(target),
                format!("opening the supply crate {target:#x}, {d:.0} m off"),
            ));
        }
        // What a crate she broke open left for her: taken before going on.
        let none = Templates::default();
        let templates = game
            .scene
            .world
            .as_ref()
            .map_or(&none, |w| &w.index.template_db);
        // Places to deliver to count too: OilCon002's last post has 15 minutes
        // (round 11 went 240 m back for grenades and missed it by 30 s). And
        // what she is to use: PmcCon001's tank to hijack stopped 5 m from her
        // on the 12-28 nightly, and she went up to 164 m off for dead
        // soldiers' guns, for four and a half minutes.
        let busy = live
            .iter()
            .any(|m| matches!(m.kind.as_str(), "destroy" | "deliverable" | ACTION_KIND));
        let rockets_out = game.combat.second == Some(Weapon::Rpg)
            && game.combat.launcher_rounds.is_none_or(|r| r.total() == 0)
            && live.iter().any(|m| m.kind == "destroy");
        let rifle_out = game.combat.rifle_rounds.total() == 0;
        let swimming = p.swimming();
        if driving.is_none()
            && let Some((from, d)) = game
                .scene
                .flights
                .pickups()
                .iter()
                // What the layers place she leaves to the player: going out
                // of her way for each would keep her from the contract.
                // (Cheapest first: there are hundreds placed.)
                // Except rockets with the launcher empty and something
                // left to blow up (round 4's AllCon002: the boats).
                .filter(|p| {
                    let d = p.at.distance(here);
                    // Her rifle empty too, with targets left that rounds
                    // break (PmcCon032 round 14: 13 of 21 statues, then
                    // no rounds left). (Looked up only then: there are
                    // over a thousand pickups, and this runs each tick.)
                    let restock = (rockets_out || rifle_out) && d < RESTOCK_NEAR && {
                        let refill = crate::mission::refill(templates, &game.combat, &p.what);
                        rockets_out && refill.launcher > 0 || rifle_out && refill.rifle > 0
                    };
                    // With the contract's things still to blow up, only
                    // what lies close is worth the detour (round 16's
                    // AllCon002 lost the boats' race to pickups).
                    // Nor while the scripts wait for her to look at something
                    // (PmcCon001 round r2: the villa's column, which brings
                    // the tank in; she went 190 m off for a dead soldier's gun).
                    let reach = if busy || !self.sights.is_empty() {
                        BUSY_NEAR
                    } else {
                        OPEN_NEAR
                    };
                    // Nor what lies out of her depth: she can't fight
                    // swimming (OilCon002 round 17 swam 1100 s by the first
                    // post after a dead soldier's rifle in the harbour).
                    let sunk = game.scene.world.as_ref().is_some_and(|w| {
                        w.physics
                            .water_at(p.at.x, p.at.z)
                            .is_some_and(|s| s - p.at.y > crate::player::SWIM_START)
                    });
                    (restock || (!hurry && !game.placed.is_pickup(p.from) && d < reach))
                        && !sunk
                        && !(swimming && over_a_swimmer(here, p.at))
                        && !self.left_lying.contains(&p.key())
                        && wanted(templates, &game.combat, p)
                        // Nor what lies under the ground (PmcCon004 on
                        // 66b0def7: a pickup 29 m down, and her hop to it
                        // put her under the world).
                        && !game
                            .scene
                            .world
                            .as_ref()
                            .is_some_and(|w| buried(&w.physics, p.at))
                })
                .map(|p| (p.key(), p.at.distance(here)))
                .min_by(|a, b| {
                    // The one she is fetching first ([`KEEP_PICKUP_BY`]).
                    let far = |&(key, d): &((u32, u32), f32)| {
                        let hers = matches!(&self.goal, Some(Goal::Take(k)) if *k == key);
                        if hers { d - KEEP_PICKUP_BY } else { d }
                    };
                    far(a).total_cmp(&far(b))
                })
        {
            return Some((
                Goal::Take(from),
                format!(
                    "taking the {:#x} left by {:#x}, {d:.1} m off",
                    from.1, from.0
                ),
            ));
        }
        // A person to verify (AllCon003's General Peng): shot down once
        // she is near (a ride first if far), then she goes to the body,
        // where the scripts offer their verify prompt (taken in `step`).
        let verify: Vec<&Mark> = marks.iter().filter(|m| m.kind == "verify").collect();
        if let Some(m) = nearest(verify, here)
            && let Some(i) = npcs.iter().position(|n| n.spawn == Some(m.target))
        {
            let at = npcs[i].character.position;
            let d = at.distance(here);
            // Out of a rifle's reach, she goes up to them first (jobs round
            // 5: GurJob002's seventh stood 51 m off, and she aimed at him
            // there for 700 s).
            if npcs[i].alive && (SHOOT_RANGE..RIDE_FOR).contains(&d) {
                return Some((
                    Goal::Reach {
                        target: m.target,
                        at,
                    },
                    format!(
                        "closing on {} ({:#x}) to verify, {d:.0} m off",
                        m.name, m.target
                    ),
                ));
            }
            if npcs[i].alive && d < RIDE_FOR {
                return Some((
                    Goal::Shoot(i),
                    format!(
                        "shooting {} ({:#x}) to verify, {d:.0} m off",
                        m.name, m.target
                    ),
                ));
            }
            if !npcs[i].alive {
                return Some((
                    Goal::Reach {
                        target: m.target,
                        at,
                    },
                    format!("verifying {} ({:#x}), {d:.0} m off", m.name, m.target),
                ));
            }
        }
        // What to destroy, nearest first: soldiers are shot, things blown up.
        // An HVT to verify, once down: the scripts offer an action on the
        // body a few seconds on (`MrxTaskObjectiveVerify._SetupVerify`),
        // which she takes there.
        if let Some(&(target, at, reach)) = self
            .offers
            .iter()
            .find(|(g, _, _)| marks.iter().any(|m| m.target == *g && m.kind == "verify"))
        {
            return Some((
                Goal::Use { target, at, reach },
                format!(
                    "verifying {target:#x}: the action at {at:.1}, {:.0} m off",
                    at.distance(here)
                ),
            ));
        }
        // Not what someone she is to reach stands on (ChiCon001's party
        // official on a rooftop, among the bonus objective's buildings): it
        // waits until they are reached.
        // Nor what one following her stands on (him, released), nor what
        // she stands on herself (that roof, as she releases him).
        // Nor anything a strike would bring down near one following her
        // (the bomb's blast killed him, ChiCon001).
        let followers = game.scene.people.followers();
        let held_up = |m: &Mark| {
            live.iter()
                .filter(|n| matches!(n.kind.as_str(), "action" | "deliverable"))
                .map(|n| n.at)
                .chain(followers.iter().copied())
                .any(|at| {
                    at.y > m.at.y + HOLDS_UP_RISE
                        && at.with_y(0.0).distance(m.at.with_y(0.0)) < HOLDS_UP
                })
                || followers.iter().any(|f| {
                    f.with_y(0.0).distance(m.at.with_y(0.0)) < crate::combat::BOMB_FRAG.0 + HOLDS_UP
                })
        };
        // Herself only on it, her feet at its box: from PmcCon031's MG
        // platform, 4 m over its columns, those within 20 m were passed
        // over, and 12 stood (round 24 of its thread). Those wait for the
        // others, not for good: on the only one left (PmcCon002's oil rig,
        // PmcCon003's bunker) she stood with nothing to do for 50 minutes.
        let stands_on = |m: &Mark| {
            game.scene
                .props
                .stood_on(m.target, here, STANDS_ON)
                .unwrap_or(false)
        };
        let others_to_destroy = live
            .iter()
            .any(|m| m.kind == "destroy" && !held_up(m) && !stands_on(m));
        // What to destroy, and HVTs to verify still standing: shot first.
        let mut destroy: Vec<&Mark> = live
            .iter()
            .copied()
            .filter(|m| {
                (m.kind == "destroy" && !held_up(m) && !(others_to_destroy && stands_on(m)))
                    || (m.kind == "verify"
                        && npcs.iter().any(|n| n.spawn == Some(m.target) && n.alive))
            })
            .collect();
        // Not one she found nowhere to fire at for now, while others are
        // left (round 31's AllCon002: the second boat under its bank).
        let passed = |m: &&Mark| {
            self.passed
                .iter()
                .any(|&(t, until)| t == m.target && self.clock < until)
        };
        if destroy.iter().any(|m| !passed(m)) {
            destroy.retain(|m| !passed(m));
        }
        // The one she is on keeps her unless another is much nearer: of a
        // range's targets side by side the nearest changed as she stepped,
        // and she never fired (PmcCon033 round 8: five targets 20 m off,
        // a new one each 0.2 s for 470 s).
        let current = match &self.goal {
            Some(Goal::Blast { target, .. }) => {
                destroy.iter().copied().find(|m| m.target == *target)
            }
            _ => None,
        };
        let pick = match (current, nearest(destroy.clone(), here)) {
            (Some(c), Some(n)) if n.at.distance(here) + KEEP_TARGET_BY >= c.at.distance(here) => {
                Some(c)
            }
            (_, n) => n,
        };
        // On an emplaced gun with rounds left, what is out of its reach
        // waits: between PmcCon031's flung cars she went off after a
        // treasure 204 m away, and the next car came (round 29 of its
        // thread).
        if let Some(g) = &game.combat.manned
            && g.rounds > 0
            && pick.is_some_and(|m| m.at.distance(g.pivot) > BLAST_GUN_REACH)
        {
            return None;
        }
        if let Some(m) = pick {
            // The guns that stop its strike first.
            if self.guns_first.contains(&m.target)
                && let Some((target, at)) = gun_to_clear(&self.anti_air, here, &self.goal, |t| {
                    self.passed
                        .iter()
                        .any(|&(p, until)| p == t && self.clock < until)
                })
            {
                let at = game.scene.props.centre(target).unwrap_or(at + Vec3::Y);
                return Some((
                    Goal::Blast { target, at },
                    format!("blowing up the anti-air {target:#x} for {}", m.name),
                ));
            }
            // A vehicle to destroy is blown up, not its crew shot: the
            // crew aboard come into play under its guid (PmcCon003's
            // AMX30s: round 8 aimed at a tank's commander inside it,
            // with never a clear shot, for 1900 s).
            // So is a building that sends out its people under its own
            // guid (the contract sweep's GurCon002: she shot its garrison
            // for 1,800 s and the building stood).
            let a_vehicle = vehicles.iter().any(|v| v.guid == Some(m.target))
                || game.scene.props.get(m.target).is_some();
            if !a_vehicle
                && let Some(i) = npcs
                    .iter()
                    .position(|n| n.spawn == Some(m.target) && n.alive)
            {
                // Far off, driven there; from the vehicle she gets out
                // close to them ([`Self::at_target_driving`]).
                let at = npcs[i].character.position;
                if let Some(j) = self.ride_for(game, here, at, RIDE_FOR, &live) {
                    let d = at.distance(here);
                    return Some(board_for(j, &vehicles[j].spec.label, &m.name, d));
                }
                return Some((
                    Goal::Shoot(i),
                    format!("shooting {} ({:#x})", m.name, m.target),
                ));
            }
            if !a_vehicle && self.a_persons_place(game, m.target) {
                return Some(self.to_nobody_yet(game, here, m, &live));
            }
            let at = vehicles
                .iter()
                .position(|v| v.guid == Some(m.target))
                .and_then(|i| vehicle_at(game, i))
                .map(|t| t.transform_point3(Vec3::Y))
                .or_else(|| game.scene.props.centre(m.target))
                .unwrap_or(m.at + Vec3::Y);
            let sturdy = game.scene.props.sturdy.contains(&m.target);
            // A satellite bomb is called on the ground: by the middle of a
            // tall building (ChiCon003's Target04, 80 m up) no way is found.
            let at = match game.scene.props.get(m.target) {
                Some((prop, _)) if sturdy => at.with_y(prop.position.y),
                _ => at,
            };
            let how = if sturdy {
                "calling a satellite bomb on"
            } else {
                "blowing up"
            };
            // Far off, on foot, with a ride close: driven there (round
            // 4's AllCon002 walked 600 m to the boats while Caracas fell).
            // Not within the scripts' bounds, where she shoots from where
            // she is (PmcCon034 round 9 of its thread: off the HQ's roof
            // for the Phoenix by it, statues 122 m off).
            // Nor from an emplaced gun that blows it up (031's flung cars).
            if driving.is_none()
                && self.keep.is_empty()
                && worth_a_ride(here, at)
                && game.combat.manned.is_none()
                && self.gun_by(game, here, m.target, at).is_none()
                && let Some(i) = self
                    .ride_near(game, here, &live)
                    .or_else(|| self.ride_for(game, here, at, RIDE_FOR, &live))
            {
                return Some((
                    Goal::Board(i),
                    format!(
                        "taking the {} for {} ({:.0} m off)",
                        vehicles[i].spec.label,
                        m.name,
                        at.distance(here)
                    ),
                ));
            }
            return Some((
                Goal::Blast {
                    target: m.target,
                    at,
                },
                format!(
                    "{how} {} ({:#x}) at {at:.1}, {:.0} m off",
                    m.name,
                    m.target,
                    at.distance(here)
                ),
            ));
        }
        // A load to stack, and on foot: into the nearest helicopter with a
        // winch (in it, [`Autoplay::stack`] has the tick).
        if self.stacking()
            && driving.is_none()
            && let Some((d, i)) = (0..vehicles.len())
                .filter(|&i| !vehicles[i].wrecked && vehicles[i].spec.is_helicopter())
                .filter(|&i| {
                    vehicles[i]
                        .id
                        .is_some_and(|id| game.winches.rig(id).is_some())
                })
                .filter_map(|i| {
                    let at = vehicle_at(game, i)?.w_axis.truncate();
                    Some((at.distance(here), i))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
        {
            return Some((
                Goal::Board(i),
                format!(
                    "getting into the {} to winch the load, {d:.0} m off",
                    vehicles[i].spec.label
                ),
            ));
        }
        // The scripts' vehicles they mark: in, or by where it will be.
        // (Not one marked to destroy: PmcCon031 round 16 got into the
        // car she was blowing up.)
        for m in live.iter().filter(|m| m.kind != "destroy") {
            let Some(i) = vehicles
                .iter()
                .position(|v| v.guid == Some(m.target) && !v.wrecked)
            else {
                continue;
            };
            if driving == Some(i) {
                continue;
            }
            // Driving, and it far off: driven up to first (OilCon002 round
            // 13 got out 250 m short of the armoured truck to hijack, and
            // its timer ran out with her on foot).
            let at = vehicle_at(game, i).map_or(m.at, |t| t.w_axis.truncate());
            if driving.is_some() && vehicles[i].id.is_some() && at.distance(here) > BOARD_DRIVE {
                return Some((
                    Goal::Reach {
                        target: m.target,
                        at,
                    },
                    format!(
                        "driving up to {} ({}), {:.0} m off",
                        m.name,
                        vehicles[i].spec.label,
                        at.distance(here)
                    ),
                ));
            }
            return Some(if vehicles[i].id.is_some() {
                (
                    Goal::Board(i),
                    format!("getting into {} ({})", m.name, vehicles[i].spec.label),
                )
            } else {
                (
                    Goal::Reach {
                        target: m.target,
                        at: m.at,
                    },
                    format!("waiting by {} for it to come", m.name),
                )
            });
        }
        // A vehicle on its way to her (hanging from a delivery's
        // helicopter): on foot she waits near where it is to be put down,
        // out from under it, and takes it once it is (the tank brought for
        // the last leg; a ride of hers would carry her past it).
        if driving.is_none()
            && let Some((load, drop)) = game
                .scene
                .flights
                .bringing()
                .into_iter()
                .filter(|(_, to)| to.distance(here) < AWAIT_REACH)
                .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)))
        {
            let at = drop + (here - drop).with_y(0.0).normalize_or(Vec3::X) * AWAIT_FROM;
            return Some((
                Goal::Reach { target: load, at },
                format!(
                    "waiting for the vehicle {load:#x} being brought to {drop:.0}, {:.0} m off",
                    drop.distance(here)
                ),
            ));
        }
        // A place to deliver to, with the scripts' delivery for it held
        // (OilCon002's listening posts, "OilCon002_Delivery", given her by
        // each location: its designator must land within 30 m of it, from
        // `MrxOilCon002Delivery`'s drop-zone check): called in there, and
        // kept at until the designator is thrown (round 4 called it in,
        // then went for a truck and put the smoke away).
        let calling = match &self.goal {
            Some(Goal::Deliver(k))
                if !k.starts_with("SoldierDelivery")
                    && (game.support.phase != Phase::Idle
                        || game.combat.to_throw
                        || self
                            .delivered
                            .is_some_and(|t| self.clock - t < DESIGNATOR_WAIT)) =>
            {
                Some(k.clone())
            }
            _ => None,
        };
        if driving.is_none()
            && let Some(key) = calling.clone().or_else(|| held_delivery(game))
            && let Some(m) = nearest(
                live.iter()
                    .copied()
                    .filter(|m| m.kind == "deliverable")
                    .collect(),
                here,
            )
            && m.at.distance(here)
                < if calling.is_some() {
                    DELIVER_KEEP
                } else {
                    DELIVER_NEAR
                }
            && (calling.is_some()
                || self
                    .delivered
                    .is_none_or(|t| self.clock - t > DELIVERY_AGAIN))
        {
            self.deliver_at.set(Some(m.at));
            return Some((
                Goal::Deliver(key.clone()),
                format!("calling in {key} at {} ({:#x})", m.name, m.target),
            ));
        }
        // Places to get to (not the vehicle she is in): those marked, else
        // the objectives' on the map or radar.
        let riding = driving.and_then(|i| vehicles.get(i)?.guid);
        let unmarked = |m: &Mark| m.kind == "objective" || m.kind == "radar";
        let marked = live
            .iter()
            .any(|m| !unmarked(m) && Some(m.target) != riding);
        let places: Vec<&Mark> = live
            .iter()
            .copied()
            // A thing to destroy left standing for now (under someone she
            // is to reach) is no place to go.
            .filter(|m| m.kind != "destroy")
            .filter(|m| Some(m.target) != riding && (!marked || !unmarked(m)))
            .collect();
        // A contract's own places before the island's pickups and jobs'
        // marks: a player on a contract follows it (the contract sweep:
        // OilCon003, a timed contract, went 156 m out for a cash pickup
        // with its delivery 187 m off).
        let places = contract_first(places);
        // Nothing marked for a contract, off one with the flow's
        // contracts on offer: she goes to a starter and talks, as a player
        // takes a contract (her menu and its terms are answered by the
        // harness, [`crate::mission::contract_pick`]).
        if !places.iter().any(|m| for_a_contract(m))
            && let Some((target, at, reach)) = self.starter
        {
            return Some((
                Goal::Use { target, at, reach },
                format!(
                    "accept: on offer [{}]; going to the starter {target:#x} to talk, {:.0} m off",
                    self.on_offer.join(" "),
                    at.distance(here)
                ),
            ));
        }
        // No starter's talk in play (theirs are in an HQ, out of play
        // while she is outside it): in by the nearest HQ door, as a player
        // goes back for a contract that failed (story run: 2,575 s stood
        // idle after OilCon020 failed, three doors offered).
        // (Not in the first seconds, when one may be about to come on: the
        // 12-15 nightly's AllCon053, started by the Allied HQ's door, pressed
        // it at 4.4 s, was on her contract at 4.6 s, and began it in the
        // interior, 6.5 km from its outpost.)
        if self.clock > HQ_DOOR_FROM
            && !places.iter().any(|m| for_a_contract(m))
            && let Some((target, at, reach)) = hq_door(
                &self.on_offer,
                self.starter.is_some(),
                self.in_hq,
                &self.enters,
                here,
            )
        {
            return Some((
                Goal::Use { target, at, reach },
                format!(
                    "accept: on offer [{}], no starter's talk in play; going in by the HQ door {target:#x}, {:.0} m off",
                    self.on_offer.join(" "),
                    at.distance(here)
                ),
            ));
        }
        // Nowhere else to go, and what is left to destroy is what she
        // stands on: off it, for it to come down.
        if places.is_empty()
            && let Some((m, at)) = live.iter().find_map(|m| {
                let (place, (lo, hi)) = game.scene.props.placed_bounds(m.target)?;
                (m.kind == "destroy"
                    && game.scene.props.stood_on(m.target, here, STANDS_ON) == Some(true))
                .then(|| (m, off_the_box(place.w_axis.truncate(), lo, hi, here)))
            })
        {
            return Some((
                Goal::Reach {
                    target: m.target,
                    at,
                },
                format!("stepping off {} ({:#x}), to destroy it", m.name, m.target),
            ));
        }
        let m = nearest(places, here)?;
        if driving.is_none() {
            if worth_a_ride(here, m.at)
                && let Some(i) = self
                    .ride_near(game, here, &live)
                    .or_else(|| self.ride_for(game, here, m.at, RIDE_FOR, &live))
            {
                return Some((
                    Goal::Board(i),
                    format!(
                        "taking the {} for {} ({:.0} m off)",
                        vehicles[i].spec.label,
                        m.name,
                        m.at.distance(here)
                    ),
                ));
            }
            // There a while and nothing happening: the scripts' vehicle
            // standing by is hers. Not with someone following her to a place
            // to deliver them (OilCon001 round 23: in and out of the EXT 8 m
            // from the drop-off 3400 s, the executive wanted within 6 m).
            if let Some((_, since)) = self.waiting.filter(|w| w.0 == m.target)
                // Not for a prompt: it is taken on foot, and seated within
                // [`ACTION_GET_OUT`] of it she gets out again, the wait
                // still counting (PmcCon013, the 12-23 nightly: into a
                // helicopter 15 m from its mark and out, every 7 s for
                // 280 s, until a script timer cancelled the contract).
                && m.kind != ACTION_KIND
                && !(m.kind == "deliverable" && !followers.is_empty())
                // Nor where nothing is named to be brought yet: no vehicle
                // counts there, and what is wanted is called in from close
                // by (OilCon002's listening posts: #1453's check got in and
                // out of a truck 32 m off for 950 s, and at post A, the
                // call-in taken back as she drove out of its region, she did
                // it again 28 m off for 600 s).
                && !(m.kind == "deliverable" && nothing_to_bring(&self.deliveries, m.target))
                && self.clock - since > TAKE_AFTER
                && let Some(i) = vehicles
                    .iter()
                    .enumerate()
                    // Not one she brought goods there in: that is the
                    // delivery, done by leaving it (PirCon002 round 46).
                    .filter(|&(i, v)| {
                        v.guid.is_some()
                            && !v.wrecked
                            && !v.spec.is_boat()
                            && crate::game::can_get_into(&v.spec)
                            && !game.scene.props.carrying(i)
                    })
                    .filter_map(|(i, _)| {
                        let at = vehicle_at(game, i)?.w_axis.truncate();
                        let d = at.distance(m.at);
                        // Not one standing outside her bounds: going for it
                        // takes her out (PmcCon018, the 11-27 check of #811:
                        // out by 36.9 s walking to an M151, cancelled 10 s on).
                        (d < TAKE_NEAR && within(&self.keep, at)).then_some((i, d))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            {
                return Some((
                    Goal::Board(i),
                    format!(
                        "nothing at {}: getting into the {} standing by",
                        m.name, vehicles[i].spec.label
                    ),
                ));
            }
        }
        // Driven to a place to deliver it and nothing comes of it: the
        // scripts want her out of it there (`MrxTaskObjectiveDeliver`'s
        // `bStop` delivery of a vehicle shows "[objective.Deliver.
        // vehicleExit]" while she sits in it: PirCon002's rum truck). Only
        // once what she brings is inside its destination, by the
        // delivery's own region or radius ([`Delivery::arrived`]); short of
        // it she drives on in (story run b3i: stopped 15 m from OilCon020's
        // gun drop, its radius 15 m, she got out and back in 1,939 times).
        if driving.is_some()
            && m.kind == "deliverable"
            && self
                .waiting
                .is_some_and(|(g, since)| g == m.target && self.clock - since > EXIT_AFTER)
        {
            match self.deliveries.iter().find(|d| d.dest == m.target) {
                Some(d) if !d.arrived() => {
                    return Some((
                        Goal::Reach {
                            target: m.target,
                            at: d.enter.unwrap_or(d.at),
                        },
                        format!(
                            "delivery: what she brings is {} from {}, outside it: driving on in",
                            d.describe(),
                            m.name
                        ),
                    ));
                }
                found => {
                    // No delivery read for the place is a failure of the
                    // reading, said so, not passed off as a delivery made.
                    let inside = found.map_or_else(
                        || "DELIVERY READ FAILED: none read for this place; old rule".to_owned(),
                        |d| format!("{} off, inside", d.describe()),
                    );
                    return Some((
                        Goal::GetOut,
                        format!(
                            "getting out at {}, to deliver what she drove there ({inside})",
                            m.name
                        ),
                    ));
                }
            }
        }
        // Into a delivery's region, not just to its marker.
        let enter = self
            .deliveries
            .iter()
            .find(|d| d.dest == m.target && m.kind == "deliverable")
            .and_then(|d| d.enter);
        Some((
            Goal::Reach {
                target: m.target,
                at: enter.unwrap_or(m.at),
            },
            format!(
                "going to {} ({:#x}, {}), {:.0} m off",
                m.name,
                m.target,
                m.kind,
                m.at.distance(here)
            ),
        ))
    }

    /// A ride close to `here`, for somewhere far: the scripts' vehicle
    /// they brought last that she hasn't driven (the tank delivered for
    /// the next leg), else hers from before or another of theirs.
    fn ride_near(&self, game: &Game, here: Vec3, live: &[&Mark]) -> Option<usize> {
        let vehicles = &game.scene.vehicles;
        // Set out for one the map parked, and someone else drove it off: not
        // kept to.
        let near = |i: usize, within: f32| {
            (self.ridden.contains(&i) || takeable(game, i))
                && self.may_ride(game, i, here, within, live)
        };
        // The one she set out for while it is still close (round 6 turned
        // from vehicle to vehicle of the Chinese camp as she passed them).
        if let Some(Goal::Board(i)) = self.goal
            && near(i, RIDE_FRESH)
        {
            return Some(i);
        }
        (0..vehicles.len())
            .rev()
            // Not one with its own crew aboard (the enemy's).
            .filter(|&i| {
                vehicles[i].guid.is_some()
                    && vehicles[i].crew.is_empty()
                    && !self.ridden.contains(&i)
            })
            .find(|&i| near(i, RIDE_FRESH))
            .or_else(|| {
                // With someone following her, not one to take from its
                // crew: the contract sweep's ChiCon001 went for a crewed
                // Allied M1A2 with the VIP behind her, was run over by it
                // and lay 48 s by it; the contract was cancelled 14 s on.
                let led = !game.scene.people.followers().is_empty();
                self.ride
                    .into_iter()
                    .chain((0..vehicles.len()).filter(|&i| vehicles[i].guid.is_some()))
                    .filter(|&i| !led || vehicles[i].crew.is_empty())
                    .find(|&i| near(i, RIDE_NEAR))
            })
    }

    /// To where a person to shoot (`m`) is to stand, nobody there yet: far
    /// off, driven there (GurCon005 on the 12-28 nightly: 3 km on foot to
    /// its fourth target, empty vehicles on the way). By the place she gets
    /// out ([`Self::out_by_nobody_yet`]).
    fn to_nobody_yet(&self, game: &Game, here: Vec3, m: &Mark, live: &[&Mark]) -> (Goal, String) {
        let vehicles = &game.scene.vehicles;
        let d = m.at.distance(here);
        if let Some(i) = self.ride_for(game, here, m.at, RIDE_FOR, live) {
            return board_for(i, &vehicles[i].spec.label, &m.name, d);
        }
        (
            Goal::Reach {
                target: m.target,
                at: m.at,
            },
            format!(
                "heading for {} ({:#x}), {d:.0} m off, nobody standing there yet",
                m.name, m.target
            ),
        )
    }

    /// Whether `target` is a person's place with nobody standing there: made
    /// by a spawn, and no vehicle or prop.
    fn a_persons_place(&self, game: &Game, target: u32) -> bool {
        // A headless test has no island to read the spawns from.
        #[cfg(test)]
        if game.scene.world.is_none() {
            return self.test_spawns.contains(&target);
        }
        !game.scene.vehicles.iter().any(|v| v.guid == Some(target))
            && game.scene.props.get(target).is_none()
            && (game.scene.world.as_ref())
                .is_some_and(|w| w.index.spawns.iter().any(|s| s.entity == target))
    }

    /// Whether, driving to where a person to shoot is to stand, she is by it
    /// and nobody is there yet: out, to wait on foot as she did before she
    /// drove there. Not with a cannon, to fire it, nor from a helicopter,
    /// which is left by its own rule.
    fn out_by_nobody_yet(&self, game: &Game, marks: &[Mark]) -> bool {
        let Some(Goal::Reach { target, at }) = self.goal else {
            return false;
        };
        let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) else {
            return false;
        };
        by_person(game.focus(), at)
            // Marked to be shot, as [`Self::choose`] has it: not a place to
            // deliver to or someone to use.
            && (marks.iter())
                .any(|m| m.target == target && matches!(m.kind.as_str(), "destroy" | "verify"))
            && (game.scene.vehicles.get(i))
                .is_some_and(|v| !v.spec.is_helicopter() && !v.spec.cannon())
            && self.a_persons_place(game, target)
            && !(game.scene.people.npcs.iter()).any(|n| n.spawn == Some(target))
            && self.may_get_out(game, i)
    }

    /// Whether vehicle `i` stands within `within` metres of `here` and can be
    /// ridden somewhere: not a wreck, a boat or a helicopter, one she gave
    /// up or is to destroy (`live`), or one standing in the water.
    fn may_ride(&self, game: &Game, i: usize, here: Vec3, within: f32, live: &[&Mark]) -> bool {
        let vehicles = &game.scene.vehicles;
        vehicles
            .get(i)
            .is_some_and(|v| {
                !v.wrecked
                    && !v.spec.is_boat()
                    && !v.spec.is_helicopter()
                    && crate::game::can_get_into(&v.spec)
            })
            && !self.left_rides.contains(&i)
            // Not one she is to destroy (PmcCon031's flung cars: she
            // drove off in its targets, round 16).
            && !vehicles[i].guid.is_some_and(|g| {
                live.iter().any(|m| m.target == g && m.kind == "destroy")
            })
            // Nor one standing in the water, if not a boat's (#809's
            // 11-27 check of PmcCon031: she jumped for the flung R90,
            // which lay on the water and sank under her, fell 11.7 m
            // into the sea, swam out of the scripts' LR_PMCOOB and the
            // contract was cancelled at 140.3 s).
            && !game.vehicle_in_water(i)
            && vehicle_at(game, i).is_some_and(|t| t.w_axis.truncate().distance(here) < within)
    }

    /// On foot, the vehicle to take to an outpost or a person at `at`:
    /// farther than `beyond`, the nearest empty one she may ride within
    /// [`RIDE_FRESH`] of her and [`RIDE_SHARE`] of the way there; the one
    /// she has set out for while it stays close. Only an empty one: these
    /// goals took none before, and running after each car that passes on a
    /// long way would keep her from it. Not from inside the scripts'
    /// bounds to outside them.
    fn ride_for(
        &self,
        game: &Game,
        here: Vec3,
        at: Vec3,
        beyond: f32,
        live: &[&Mark],
    ) -> Option<usize> {
        let p = game.scene.player.as_ref()?;
        // Across the ground, as she drives: got out below someone on a
        // rooftop she doesn't get in again.
        let far = at.with_y(0.0).distance(here.with_y(0.0));
        if p.driving.is_some()
            || game.combat.manned.is_some()
            || far <= beyond
            || !within(&self.keep, at)
        {
            return None;
        }
        let vehicles = &game.scene.vehicles;
        let fit = |i: usize| -> Option<f32> {
            let v = vehicles.get(i)?;
            let stands = vehicle_at(game, i)?.w_axis.truncate();
            (takeable(game, i)
                && v.crew.is_empty()
                && !self.stalled_rides.contains(&i)
                // Goods on it are for somewhere else.
                && !game.scene.props.carrying(i)
                && within(&self.keep, stands)
                && self.may_ride(game, i, here, RIDE_FRESH, live))
            .then(|| stands.distance(here))
        };
        if let Some(Goal::Board(i)) = self.goal
            && fit(i).is_some()
        {
            return Some(i);
        }
        (0..vehicles.len())
            .filter_map(|i| Some((i, fit(i)?)))
            .filter(|&(_, d)| d < far * RIDE_SHARE)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// Opening supply crate `target`: to its side, turned to it, and a
    /// bash (low, at a crate on the ground); left shut if not open after
    /// [`OPEN_FOR`] seconds.
    fn open(&mut self, game: &mut Game, target: u32, dt: f32) -> Intent {
        let since = match self.opening {
            Some((g, t)) if g == target => t,
            _ => {
                self.opening = Some((target, self.clock));
                self.clock
            }
        };
        let Some((at, half)) = game.scene.flights.crate_standing(target) else {
            return Intent::default();
        };
        if self.clock - since > OPEN_FOR {
            eprintln!(
                "autoplay {:.1} s: the supply crate {target:#x} at {at:.1} would not open: left shut",
                self.clock
            );
            self.left_shut.push(target);
            return Intent::default();
        }
        self.bash_at(game, at, half + OPEN_FROM, dt)
    }

    /// Bashing what stands at `at`, from `from` metres off it: there, turned
    /// to it, and a blow.
    fn bash_at(&mut self, game: &mut Game, at: Vec3, from: f32, dt: f32) -> Intent {
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        let here = p.character.position;
        let to = (at - here).with_y(0.0);
        if to.length() > from {
            return self.walk(game, at, from, dt);
        }
        // Standing, she turns only to aim: so she aims round to it, and
        // bashes once she faces it.
        let yaw = to.x.atan2(to.z);
        let facing = wrap(yaw - p.facing).abs() < OPEN_FACING;
        Intent {
            look: turn_to(p, yaw, CRUISE_PITCH, dt),
            trigger: Trigger {
                aim: true,
                melee: facing,
                ..Trigger::default()
            },
            ..Intent::default()
        }
    }

    /// Taking what a supply crate left (`key`, [`Pickup::key`]): walking
    /// onto it and, at a gun, pressing the use key; left lying if
    /// not taken after [`OPEN_FOR`] seconds.
    ///
    /// [`Pickup::key`]: crate::flights::Pickup::key
    fn take(&mut self, game: &mut Game, key: (u32, u32), dt: f32) -> Intent {
        let since = match self.taking {
            Some((k, t)) if k == key => t,
            _ => {
                self.taking = Some((key, self.clock));
                self.over_it = 0.0;
                self.clock
            }
        };
        let Some(p) = game
            .scene
            .flights
            .pickups()
            .iter()
            .find(|p| p.key() == key)
            .copied()
        else {
            return Intent::default();
        };
        if self.clock - since > OPEN_FOR {
            eprintln!(
                "autoplay {:.1} s: the {:#x} the supply crate {:#x} left at {:.1} was not taken: left lying",
                self.clock, key.1, key.0, p.at
            );
            self.left_lying.push(key);
            return Intent::default();
        }
        let here = game
            .scene
            .player
            .as_ref()
            .map_or(p.at, |pl| pl.character.position);
        let close = (p.at - here).with_y(0.0).length();
        // Over it a while and it never goes (round 16's AllCon002: 45 s
        // stood 1.2 m from one while the boats went by): left lying. Counted
        // from where she can take it: counted from setting out, one more than
        // 10 s' walk off was left the moment she got there, the key never
        // pressed (PmcCon001 on the 12-28 nightly: 9 of 10 left).
        if close <= p.what.reach {
            self.over_it += dt;
        }
        if close <= p.what.reach && self.over_it > TAKE_AT {
            eprintln!(
                "autoplay {:.1} s: the {:#x} at {:.1} doesn't come with the key: left lying",
                self.clock, key.1, p.at
            );
            self.left_lying.push(key);
            return Intent::default();
        }
        if close <= p.what.reach * 0.8 {
            let press = self.pressed > PRESS_GAP;
            if press {
                self.pressed = 0.0;
            }
            let templates = game.scene.world.as_ref().map(|w| &w.index.template_db);
            // Supplies and ammunition go as she walks over them: no key,
            // which would only take a gun beside them.
            if templates.is_some_and(|t| {
                crate::mission::offer(t, &game.combat, &p.what) == crate::mission::Offer::Walk
            }) {
                return self.walk(game, p.at, p.what.reach * 0.3, dt);
            }
            // A rifle lying there is taken for its rounds ("Take Ammo"),
            // not taken up in place of hers ([`wanted`]).
            let equips = |q: &crate::flights::Pickup| {
                q.what.weapon == Some(Weapon::Rifle)
                    && templates.is_none_or(|t| {
                        crate::mission::offer(t, &game.combat, &q.what)
                            == crate::mission::Offer::Equip
                    })
            };
            let swap = equips(&p);
            // A gun lying within reach beside it would be taken up with
            // the key instead, in place of hers (PmcCon001's villa: a
            // dead soldier's grenade and rifle together, and she swapped
            // rifles back and forth for minutes): left lying.
            let beside = game.scene.flights.pickups().iter().any(|q| {
                q.key() != key && (q.at - here).with_y(0.0).length() <= q.what.reach && equips(q)
            });
            if beside && !swap {
                eprintln!(
                    "autoplay {:.1} s: the {:#x} at {:.1} lies by a gun the key would take up                      in place of hers: left lying",
                    self.clock, key.1, p.at
                );
                self.left_lying.push(key);
                return Intent::default();
            }
            return Intent {
                use_pressed: press && !swap,
                ..Intent::default()
            };
        }
        self.walk(game, p.at, p.what.reach * 0.5, dt)
    }

    /// Nothing to do: stand, or stop the vehicle.
    fn idle(&mut self, game: &mut Game, dt: f32) -> Intent {
        let driving = game
            .scene
            .player
            .as_ref()
            .is_some_and(|p| p.driving.is_some());
        // Nothing marked, and the scripts wait for her to look at
        // something: she goes back near it if she has wandered off, then
        // looks at it from a few metres off.
        if !driving
            && let Some(p) = game.scene.player.as_ref()
            && let Some(at) = nearest_sight(&self.sights, p.character.position)
        {
            let here = p.character.position;
            return match sight_step(at, here) {
                SightStep::Go => self.travel(game, at, LOOK_NEAR * 0.6, dt),
                SightStep::BackOff => {
                    let away = here + (here - at).with_y(0.0).normalize_or(Vec3::X) * LOOK_FROM;
                    self.walk(game, away, 1.0, dt)
                }
                SightStep::Look => Intent {
                    look: aim(p, at, dt).0,
                    ..Intent::default()
                },
            };
        }
        Intent {
            hold_jump: driving,
            ..Intent::default()
        }
    }

    /// Gets to `at`, on foot or in the vehicle she is in; within the
    /// regions the scripts keep her in ([`keep_goal`]).
    fn travel(&mut self, game: &mut Game, at: Vec3, arrive: f32, dt: f32) -> Intent {
        let at = match game.scene.player.as_ref() {
            Some(p) => {
                let goal = keep_goal(&self.keep, p.character.position, at);
                let held = goal.distance(at) > 0.5;
                match (held, self.held_since) {
                    (true, None) => self.held_since = Some(self.clock),
                    (false, Some(_)) => self.held_since = None,
                    _ => {}
                }
                if held && self.clamp_said.is_none_or(|s| s.distance(goal) > 5.0) {
                    eprintln!(
                        "autoplay {:.1} s: keeping inside the scripts' boundary: going to {goal:.1} \
                         rather than {at:.1}",
                        self.clock
                    );
                    self.clamp_said = Some(goal);
                }
                goal
            }
            None => at,
        };
        match game.scene.player.as_ref().and_then(|p| p.driving) {
            Some(i) => self.drive(game, i, at, arrive, dt),
            None => self.walk(game, at, arrive, dt),
        }
    }

    /// Whether she stands to let one following her catch up ([`LED_WAIT`]):
    /// going somewhere, not in a fight, a race or the water, nor outside
    /// the regions she is kept in. The seconds she stands count towards no
    /// hop, nor against the ride she is going for.
    fn waits_for_led(&mut self, game: &Game, here: Vec3, dt: f32) -> bool {
        let going = matches!(self.goal, Some(Goal::Reach { .. } | Goal::Board(_)))
            && !self.racing()
            && !game.scene.player.as_ref().is_some_and(|p| p.swimming())
            && (self.keep.is_empty() || within(&self.keep, here));
        let waiting = self.led_wait.is_some();
        // Those too far back, and the farthest of them.
        let mut behind: Vec<u32> = Vec::new();
        let mut farthest = 0.0f32;
        for (who, at, role) in game.scene.people.follow_ranges() {
            let d = (at - here).with_y(0.0).length();
            // Never nearer than they come by themselves.
            let go = (role.max_distance * LED_GO).max(role.move_distance + 1.0);
            let wait = (role.max_distance * LED_WAIT).max(go);
            if d <= go {
                self.not_coming.remove(&who);
            }
            if d > if waiting { go } else { wait }
                && self.lost.contains(&who)
                && !self.not_coming.contains(&who)
            {
                behind.push(who);
                farthest = farthest.max(d);
            }
        }
        if behind.is_empty() || !going {
            self.led_wait = None;
            return false;
        }
        let (best, since) = match self.led_wait {
            Some((best, since)) if farthest > best - 1.0 => (best, since),
            _ => (farthest, self.clock),
        };
        if !waiting {
            eprintln!(
                "autoplay {:.1} s: waiting for one following her, {farthest:.0} m behind",
                self.clock
            );
        }
        if self.clock - since > LED_STUCK {
            eprintln!(
                "autoplay {:.1} s: {} following her no nearer in {LED_STUCK:.0} s, {farthest:.0} m behind: going on",
                self.clock,
                behind.len()
            );
            self.not_coming.extend(behind);
            self.led_wait = None;
            return false;
        }
        self.led_wait = Some((best, since));
        self.best.1 += dt;
        if let Some((_, at)) = &mut self.moved {
            *at += dt;
        }
        if let Some((_, _, since)) = &mut self.wander {
            *since += dt;
        }
        if let Some((_, since)) = &mut self.boarding {
            *since += dt;
        }
        true
    }

    /// On foot to within `arrive` of `at` (then round it, as said at
    /// [`CIRCLE_AFTER`]).
    fn walk(&mut self, game: &mut Game, at: Vec3, arrive: f32, dt: f32) -> Intent {
        let Some(here) = game.scene.player.as_ref().map(|p| p.character.position) else {
            return Intent::default();
        };
        if self.waits_for_led(game, here, dt) {
            return Intent::default();
        }
        let at = keep_goal(&self.keep, here, at);
        let d = (at - here).with_y(0.0).length();
        let mut target = self.waypoint(game, None, here, at, RUN);
        if self.headway(game, at, self.left_to_go(here, at)) {
            return Intent::default();
        }
        // Walking all the while and no nearer it as the crow flies, her
        // ways replanned round and round (PmcCon031 round 25: 200 s in the
        // MG range's yard, 95 m from the car range's point): hopped on.
        let wander = match self.wander {
            Some((was, best, since)) if was.distance(at) < WANDER_SAME => {
                if d < best - WANDER_NEARER {
                    (at, d, self.clock)
                } else {
                    (was, best, since)
                }
            }
            _ => (at, d, self.clock),
        };
        self.wander = Some(wander);
        if d >= arrive.max(ARRIVE) * 2.0 && self.clock - wander.2 > WANDER {
            let to = self
                .way
                .as_mut()
                .map(|w| w.route.steer(here, HOP).0)
                .filter(|to| (*to - here).with_y(0.0).length() >= HOP_LEAST)
                .unwrap_or(at);
            eprintln!(
                "autoplay {:.1} s: no nearer {at:.0} in {WANDER:.0} s on foot ({d:.0} m off)",
                self.clock
            );
            self.wander = None;
            // One road point passed over, then a hop if that got her nowhere:
            // passed over every 20 s, they kept her from ever hopping
            // (nightly 12-15: ChiCon002 went round the Chinese HQ's yard for
            // 850 s, 39 points passed over and no hop, where ChiCon001 and
            // ChiCon003 left it by one; PirCon052 440 s over 30 m).
            if passes_again(self.wandered_at, here, WANDER_LEFT)
                && self.pass_road_point("the ground's way")
            {
                self.wandered_at = Some(here);
                return Intent::default();
            }
            self.wandered_at = None;
            self.hop(game, to, WANDER);
            return Intent::default();
        }
        if d < arrive || self.arrived.is_some() {
            let since = *self.arrived.get_or_insert(self.clock);
            if d < arrive && at.y - here.y > UNDER_BY && self.clock - since > UNDER_FOR {
                self.arrived = None;
                self.hop(game, at, self.clock - since);
                return Intent::default();
            }
            if self.clock - since < CIRCLE_AFTER {
                return Intent::default();
            }
            let a = (self.clock - since) * 0.6;
            match circle_spot(&self.keep, here, at, a) {
                Some(spot) => target = spot,
                None => return Intent::default(),
            }
        }
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        let to = (target - here).with_y(0.0);
        let look = turn_to(p, to.x.atan2(to.z), CRUISE_PITCH, dt);
        let mut movement = Vec2::Y;
        let mut jump = false;
        if let Some((side, left)) = &mut self.sidestep {
            jump = *left == SIDESTEP;
            *left -= dt;
            movement = Vec2::new(*side, 0.5).normalize();
            if *left <= 0.0 {
                self.sidestep = None;
            }
        }
        Intent {
            movement,
            sprint: d > 12.0,
            walk: d < 3.0,
            jump,
            hold_jump: jump,
            look,
            ..Intent::default()
        }
    }

    /// Flying helicopter `i` to `at`, as a player does with the game's
    /// helicopter controls (`Game`'s pad mapping, 0x824307C0): the stick,
    /// seen from the camera, moves it ahead and across; the jump key lifts
    /// it and the reload key lets it down. She keeps [`FLY_CLEAR`] over
    /// the ground, comes down to [`FLY_OVER`] over the place near it, and
    /// never climbs past [`FLY_CEILING`] over the ground. Within `arrive`
    /// (flat) she holds where she is.
    fn fly(&mut self, game: &Game, i: usize, at: Vec3, arrive: f32) -> Intent {
        let (Some(id), Some(world), Some(p)) = (
            game.scene.vehicles[i].id,
            game.scene.world.as_ref(),
            game.scene.player.as_ref(),
        ) else {
            return Intent::default();
        };
        let physics = &world.physics;
        let Some(m) = physics.vehicle_transform(id) else {
            return Intent::default();
        };
        let pos = m.w_axis.truncate();
        let vel = physics.vehicle_velocity(id);
        let over = physics
            .cast_ray_past(pos, Vec3::NEG_Y, FLY_CEILING * 2.0, id)
            .map_or(FLY_CEILING * 2.0, |(t, _)| t);
        let gap = (at - pos).with_y(0.0);
        let dist = gap.length();
        let want_y = if dist < FLY_DESCEND {
            at.y + FLY_OVER
        } else {
            (pos.y - over + FLY_CLEAR).max(at.y + FLY_OVER)
        };
        let climb = if over > FLY_CEILING || pos.y > want_y + FLY_BAND {
            -1
        } else if pos.y < want_y - FLY_BAND {
            1
        } else {
            0
        };
        let want_v = if dist < arrive {
            Vec3::ZERO
        } else {
            gap.normalize_or_zero() * (dist * FLY_GAIN).min(FLY_SPEED)
        };
        let push = ((want_v - vel.with_y(0.0)) / FLY_STICK).clamp_length_max(1.0);
        let ahead = Vec3::new(p.yaw.sin(), 0.0, p.yaw.cos());
        let right = Vec3::new(-p.yaw.cos(), 0.0, p.yaw.sin());
        if self.clock - self.rock_logged > LOG_ROCK {
            self.rock_logged = self.clock;
            eprintln!(
                "autoplay {:.1} s: flying the {} to {at:.0}: {dist:.0} m off, {over:.0} m over the ground, at {:.1} m/s",
                self.clock,
                game.scene.vehicles[i].spec.label,
                vel.length()
            );
        }
        Intent {
            movement: Vec2::new(push.dot(right), push.dot(ahead)),
            hold_jump: climb > 0,
            reload_held: climb < 0,
            ..Intent::default()
        }
    }

    /// Driving vehicle `i` to within `arrive` of `at`.
    fn drive(&mut self, game: &mut Game, i: usize, at: Vec3, arrive: f32, dt: f32) -> Intent {
        let Some((m, speed)) = vehicle_state(game, i) else {
            return Intent::default();
        };
        if self.leave {
            return self.press(speed);
        }
        if game.scene.vehicles[i].spec.is_helicopter() {
            return self.fly(game, i, at, arrive);
        }
        // To drive, but seated elsewhere with nobody at the wheel (the
        // sweep's GurCon003: a Piranha passenger, the race lost standing
        // still): out, to try its way in at the wheel again.
        // Not while the game is putting her up onto its deck from a
        // boarding entrance's seat (`Game::onto_deck`, 0x822A0C30), from
        // where she walks to the wheel: getting out then took the seat's
        // exit into the water by the bow instead (the GurCon003
        // diagnostic on c04cf8f9, three times in 45 s).
        // The deck she is put onto is still not the wheel: the race's
        // ride is hers to get back to (#1398's check: stood up on the
        // Piranha's deck, she ran the race on foot instead).
        if game.onto_deck.is_some_and(|(j, _)| j == i) && wrong_seat(game, i) {
            self.reboard = Some(i);
        }
        if self.wrong_seats < WRONG_SEATS
            && speed.abs() < 1.0
            && wrong_seat(game, i)
            && game.onto_deck.is_none_or(|(j, _)| j != i)
            && self.may_get_out(game, i)
        {
            self.wrong_seats += 1;
            self.reboard = Some(i);
            eprintln!(
                "autoplay {:.1} s: in the {} but not at the wheel ({} of {WRONG_SEATS}): getting out to go round to it",
                self.clock, game.scene.vehicles[i].spec.label, self.wrong_seats
            );
            self.leave = true;
            return self.press(speed);
        }
        let pos = m.w_axis.truncate();
        let d = (at - pos).with_y(0.0).length();
        let toward = self.waypoint(game, Some(i), pos, at, speed);
        if self.headway(game, at, self.left_to_go(pos, at)) {
            return Intent::default();
        }
        if d < arrive.max(6.0) {
            self.arrived.get_or_insert(self.clock);
            return Intent {
                hold_jump: speed.abs() > 0.3,
                ..Intent::default()
            };
        }
        let (angle, _) = heading_to(m, toward);
        // Round what stands in the way.
        let angle = match (
            game.scene.world.as_ref(),
            game.scene
                .vehicles
                .get(i)
                .and_then(|v| v.id.zip(Some(v.spec.hull))),
        ) {
            (Some(w), Some((id, hull))) => clear_way(&w.physics, id, m, hull, angle, speed),
            _ => angle,
        };
        // Another vehicle coming the other way in her lane: she keeps to
        // the right of it and eases off, as a driver would (PirCon002's
        // laden truck met a car head-on at 22 m/s closing, round 58).
        let oncoming = oncoming(game, i, m, speed);
        let angle = if oncoming {
            angle.max(0.0) + SWERVE
        } else {
            angle
        };
        // And round a vehicle standing in her way, to the side it isn't
        // on (PirCon004 round 78: her truck ran into a parked pickup and
        // a trailer by the drop-off, close by the way planned round them).
        let standing = standing_ahead(game, i, m, speed, toward);
        // In a boat: the nearest other vehicle, where in her frame and how
        // fast, each second (what she gives way to, or doesn't).
        if game.scene.vehicles[i].spec.is_boat() && self.clock - self.near_logged > 1.0 {
            self.near_logged = self.clock;
            let to_local = m.inverse();
            if let Some((j, l, s)) = (0..game.scene.vehicles.len())
                .filter(|&j| j != i)
                .filter_map(|j| {
                    let (t, s) = vehicle_state(game, j)?;
                    Some((j, to_local.transform_point3(t.w_axis.truncate()), s))
                })
                .min_by(|a, b| a.1.length().total_cmp(&b.1.length()))
                .filter(|(_, l, _)| l.length() < 200.0)
            {
                eprintln!(
                    "autoplay {:.1} s: boat at {pos:.0}, {speed:.1} m/s, heading for {toward:.0} ({:+.0} deg off); nearest the {} at {l:.1} (her frame), {s:.1} m/s; standing ahead {standing:?}",
                    self.clock,
                    angle.to_degrees(),
                    game.scene.vehicles[j].spec.label
                );
            }
        }
        // A boat, with no brakes, turns away harder and backs its engine
        // (GurCon003 round 84: her race boat met a moored fishing boat by
        // a gate at 31 m/s, easing off).
        let boat = game.scene.vehicles[i].spec.is_boat();
        let swerve = if boat { 2.0 * SWERVE } else { SWERVE };
        let angle = match standing {
            Some(x) => angle + if x > 0.0 { swerve } else { -swerve },
            None => angle,
        };
        let mut steer = (angle * 2.0).clamp(-1.0, 1.0);
        let mut throttle: f32 = if boat && standing.is_some() && speed > SLOW {
            -1.0
        } else if oncoming || standing.is_some() {
            0.3
        } else {
            1.0
        };
        // (Racing, no slowing for the checkpoint: it is passed within 10 m,
        // and the next leg's seconds start there.)
        let racing = self.racing();
        if (!racing && d < SLOW_NEAR && speed > SLOW) || (angle.abs() > 0.8 && speed > SLOW) {
            throttle = throttle.min(0.2);
        }
        // Goods riding on her truck (PirCon002's rum): no faster than a
        // careful driver goes, so a crash costs less of them.
        // So too in a frail vehicle (OilCon021's Devastator, a 50-health
        // scooter: round 20 ran it into an EXT at 14 m/s and lost it).
        // And with someone riding along who doesn't man a gun (OilCon002's
        // hostage: round 3 ran the 100-health bank truck into a tank at
        // 20 m/s, 240 damage, and the blast killed him).
        let frail = game.scene.vehicles[i].most_health() <= FRAIL
            || game.scene.people.aboard().len() > game.scene.people.gunners();
        // Not racing: the race's clock is what loses it (OilCon005 gives
        // 8 s, then 7 s a checkpoint: `nStartTime`, `nAddTime`).
        let laden = (game.scene.props.carrying(i) || frail) && !racing;
        if laden && speed > if frail { FRAIL_SPEED } else { LADEN_SPEED } {
            throttle = 0.0;
        }
        // And she gives way to a vehicle on course to cross ahead of her
        // (PirCon004 round 72: a car crossing her road at speed wrecked
        // the organ truck, 35.9 m/s closing); in a boat too (GurCon003
        // round 81: a pleasure boat wrecked her race boat, 34.8 m/s).
        // Not to one whose crew fights her: it keeps crossing her way, and
        // stopping for it is what it is after (nightly 12-15: OilCon020's
        // gun truck braked 14 times in 30 s for the jeep shooting at it and
        // was wrecked, OilCon003's 9 times).
        if (laden || boat)
            && let Some(j) = crossing(game, i, m)
        {
            throttle = if speed > 1.0 { -1.0 } else { 0.0 };
            if self.clock - self.near_logged > 1.0 {
                self.near_logged = self.clock;
                eprintln!(
                    "autoplay {:.1} s: giving way to the {} crossing ahead",
                    self.clock, game.scene.vehicles[j].spec.label
                );
            }
        }
        // Stuck against something: back out, turning towards the way on.
        // A vehicle she has just sat down in doesn't pull away at once:
        // that is no stall (the 12-15 nightly: 16 times in 7 contracts she
        // backed off from where it stood and kept out of the ground ahead
        // of it from then on).
        let wheel = at_the_wheel(self.wheel, i, self.clock);
        self.wheel = Some(wheel);
        if throttle > 0.5
            && speed.abs() < 1.0
            && self.reversing.is_none()
            && self.clock - wheel.1 > PULL_AWAY
        {
            self.stalled += dt;
        } else {
            self.stalled = 0.0;
        }
        if self.stalled > if racing { RACE_STALL } else { STALL } {
            self.stalled = 0.0;
            let here = m.w_axis.truncate();
            self.stall_spot = Some(match self.stall_spot {
                Some((spot, n)) if spot.distance(here) < STALL_SAME => {
                    (spot, (n + 1).min(STALL_REPEATS))
                }
                _ => (here, 0),
            });
            // Each stall logged, with what holds it (round 7 counts the
            // tank's over its jungle drive).
            if let (Some(w), Some(v)) = (game.scene.world.as_ref(), game.scene.vehicles.get(i))
                && let Some(id) = v.id
            {
                let way = self.way.as_ref().map_or_else(
                    || "none".to_owned(),
                    |w| {
                        let n = w.route.points.len();
                        format!(
                            "{n} points over {:.0} m, {}",
                            w.route.length(),
                            w.route
                                .points
                                .iter()
                                .take(4)
                                .map(|p| format!("{p:.0}"))
                                .collect::<Vec<_>>()
                                .join(" ")
                        )
                    },
                );
                eprintln!(
                    "autoplay {:.1} s: stalled driving the {} at {:.1}: {}; her way: {way}",
                    self.clock,
                    v.spec.label,
                    game.focus(),
                    stuck_report(w, id, v.spec.hull, false)
                );
                // What holds her is kept out of from here on (PirCon003
                // rounds 61-62: the way out of the parrots' base ran over
                // a bank its truck caught on, again each time planned).
                let kept = self.avoid.len();
                // A loose body too, not only the static world's: ChiCon008
                // (nightly 12-12) stalled its tank six times in 16 s on
                // bodies of no static key standing 4 m over its floor,
                // nothing kept out of but the ground, its way planned
                // through them again each time.
                let floor = here.y;
                for (key, _, (lo3, hi3)) in w.physics.vehicle_touching(id) {
                    let (lo, hi) = (
                        Vec2::new(lo3.x, lo3.z) - Vec2::splat(AVOID_ROOM),
                        Vec2::new(hi3.x, hi3.z) + Vec2::splat(AVOID_ROOM),
                    );
                    let keep = match key {
                        Some(k) => !matches!(k, StaticKey::Cell(_)),
                        None => loose_in_way(lo3, hi3, floor),
                    };
                    if keep
                        && (hi - lo).max_element() < AVOID_LARGEST
                        && !avoided(&self.avoid, lo, hi)
                    {
                        eprintln!(
                            "autoplay {:.1} s: keeping out of {} ({lo:.0} to {hi:.0}) from now on",
                            self.clock,
                            crate::static_name(w, key)
                        );
                        self.avoid.push((lo, hi));
                        self.way = None;
                    }
                }
                // Held by the ground alone (a bank too steep: PirCon004
                // rounds 71 and 79 stalled at one by a checkpoint, and a
                // grenade followed): the ground just ahead is kept out of,
                // unless that is where she is going. Not a boat's (the
                // races' shallows are in the way only for a moment).
                let ahead = m.transform_point3(Vec3::Z * TERRAIN_AHEAD);
                let (lo, hi) = (
                    Vec2::new(ahead.x, ahead.z) - Vec2::splat(TERRAIN_HALF),
                    Vec2::new(ahead.x, ahead.z) + Vec2::splat(TERRAIN_HALF),
                );
                let goal = Vec2::new(at.x, at.z);
                if self.avoid.len() == kept
                    && !v.spec.is_boat()
                    && !(goal.cmpge(lo).all() && goal.cmple(hi).all())
                {
                    eprintln!(
                        "autoplay {:.1} s: keeping out of the ground ahead ({lo:.0} to {hi:.0}) from now on",
                        self.clock
                    );
                    self.avoid.push((lo, hi));
                    self.way = None;
                }
            }
            // Stalled close to a place she is to get herself to: out, and
            // the rest on foot. VzaCon001's "Rescue Carmona" waits for her
            // in `region_vza_youwin`, the ruined hotel's courtyard, walled
            // by its buildings and entered by arches no tank fits through:
            // the walk round story run (main cf197509) drove the AMX30
            // round it from 371 s to its 500 s cap, stalling 6 times
            // 23-34 m off, never on foot.
            let leg = match &self.goal {
                Some(Goal::Reach { target, .. }) => {
                    self.deliveries.iter().find(|d| d.dest == *target)
                }
                _ => None,
            };
            let v = &game.scene.vehicles[i];
            if walk_in_from_stall(v.spec.is_boat(), game.scene.props.carrying(i), d, leg)
                && self.may_get_out(game, i)
            {
                eprintln!(
                    "autoplay {:.1} s: stalled in the {} {d:.0} m from where she is to get herself to: getting out to go on foot",
                    self.clock, v.spec.label
                );
                self.leave = true;
                return self.press(speed);
            }
            // A boat run aground near the place: out, into the shallows
            // (further off, it backs off the rocks). Not when the place
            // lies on open water (a race's checkpoint: she would lose
            // the race leaving her jetski, PirCon001 round 24).
            let place_afloat = game.scene.world.as_ref().is_some_and(|w| {
                let v = &game.scene.vehicles[i];
                v.id.is_some_and(|id| {
                    afloat_near(&w.physics, &v.spec, id, at - Vec3::X * 0.5, at, 0.0).is_some()
                })
            });
            if d < RIDE_FOR && !place_afloat && self.can_leave(game, i) {
                eprintln!(
                    "autoplay {:.1} s: the {} is aground {d:.0} m off: getting out",
                    self.clock, game.scene.vehicles[i].spec.label
                );
                self.leave = true;
                return self.press(speed);
            }
            let repeats = self.stall_spot.map_or(0, |(_, n)| n);
            if repeats > 0 {
                eprintln!(
                    "autoplay {:.1} s: stalled at the same spot {} times running: backing out the other way",
                    self.clock,
                    repeats + 1
                );
            }
            self.reversing = Some(back_out(angle, repeats));
            // And the way is planned again from where she backs out to:
            // the old one led her onto what holds her (PirCon001's jetski
            // cut a rock's corner each time round).
            self.way = None;
        }
        if let Some((s, left)) = &mut self.reversing {
            steer = *s;
            throttle = -1.0;
            *left -= dt;
            if *left <= 0.0 {
                self.reversing = None;
            }
        }
        // Over a crest fast: off the throttle till it is passed.
        let (down, drop) = game
            .scene
            .world
            .as_ref()
            .zip(game.scene.vehicles[i].id)
            .map_or((1, 0.0), |(w, id)| {
                (
                    w.physics.vehicle_contacts(id).0,
                    ground_drop(&w.physics, m, 10.0),
                )
            });
        // Not on water, where there is no crest to come off (PirCon001 on
        // the 12-14 nightly: the Jetski held at 12 m/s, with the seabed
        // ahead read as a drop).
        if throttle > 0.0 && !game.scene.vehicles[i].spec.is_boat() && crest_ahead(drop, speed) {
            throttle = 0.0;
        }
        // On its side or its roof: nothing she does at the wheel helps, so
        // out, and a blow from her turns it back up ([`Self::board`]).
        let up = m.transform_vector3(Vec3::Y).normalize_or_zero();
        self.on_its_side = if crate::combat::overturned(up) && speed.abs() < 1.0 {
            self.on_its_side + dt
        } else {
            0.0
        };
        if self.on_its_side > ON_ITS_SIDE && !self.leave && self.may_get_out(game, i) {
            self.on_its_side = 0.0;
            self.reversing = None;
            self.way = None;
            self.reboard = Some(i);
            self.leave = true;
            eprintln!(
                "autoplay {:.1} s: the {} is on its side (up {:.2}, {down} wheels down): getting out to right it",
                self.clock, game.scene.vehicles[i].spec.label, up.y
            );
            return self.press(speed);
        }
        // Her car shapes the stick; this steering is meant as it is.
        if game.scene.vehicles[i].spec.is_car() {
            steer = m2_engine::tuning::PlayerCar::push_for(steer);
        }
        Intent {
            movement: Vec2::new(steer, throttle),
            ..Intent::default()
        }
    }

    /// Shooting person `npcs[i]`: closer first if out of range; from a
    /// tank, with its cannon.
    fn shoot(&mut self, game: &mut Game, i: usize, dt: f32) -> Intent {
        let Some(target) = game.scene.people.npcs.get(i).map(|n| n.chest()) else {
            return Intent::default();
        };
        if let Some(v) = game.scene.player.as_ref().and_then(|p| p.driving) {
            // A story character (AllCon003's General Peng): out, and on foot
            // with the rifle once near (round 7's APC sat 79 m off his
            // bunker 1500 s, its gun never reaching him).
            let held = game.scene.people.npcs.get(i).is_some_and(|n| n.held);
            if held
                && !self.leave
                && target.distance(game.focus()) < SHOOT_RANGE * 2.0
                && self.may_get_out(game, v)
            {
                eprintln!(
                    "autoplay {:.1} s: {} near: getting out to go on foot",
                    self.clock, self.what
                );
                self.leave = true;
            }
            if self.leave {
                let speed = vehicle_state(game, v).map_or(0.0, |(_, s)| s);
                return self.press(speed);
            }
            return self.at_target_driving(game, v, target, dt);
        }
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        // Fighting beside a truck with goods on it draws the soldiers'
        // grenades onto them (PirCon003 round 60: one grenade broke all
        // 42 parrot boxes): away from it first.
        let here = p.character.position;
        if let Some(c) = cargo_near(game, here) {
            let away = (here - c).with_y(0.0).normalize_or(Vec3::X);
            return self.walk(game, c + away * (CARGO_CLEAR + 3.0), 1.0, dt);
        }
        let d = target.distance(here);
        if d > SHOOT_RANGE {
            return self.walk(game, target, SHOOT_RANGE - 5.0, dt);
        }
        let (look, error) = aim(p, target, dt);
        let clear = game.scene.world.as_ref().is_some_and(|w| {
            Combat::aim_probe(&w.physics, &game.scene.people, p)
                .is_some_and(|(_, who)| who == Some(i))
        });
        self.steady = if error < ON_TARGET {
            self.steady + dt
        } else {
            0.0
        };
        // No clear shot counts whether or not her aim has settled: one she
        // can't aim at never settles (OilCon002 round 1: 1700 s, 5 m from
        // three soldiers a floor below, no round fired).
        if clear {
            self.blocked = 0.0;
            self.vantage = None;
            self.tried.clear();
        } else {
            self.blocked += dt;
        }
        // Aimed a while with a wall in the way: from where she can see
        // the target; another spot if that one was no better.
        if self.blocked > BLOCKED {
            let at_spot = self
                .vantage
                .is_some_and(|(t, s)| t == i && s.with_y(0.0).distance(here.with_y(0.0)) < ARRIVE);
            if self.vantage.is_none_or(|(t, _)| t != i) || at_spot {
                if let Some((_, s)) = self.vantage {
                    self.tried.push(s);
                }
                self.blocked = 0.0;
                self.fresh_headway();
                self.vantage = game
                    .scene
                    .world
                    .as_ref()
                    .and_then(|w| {
                        vantage(&w.physics, target, here, &self.tried, &VANTAGE_RINGS, 1.0)
                    })
                    .map(|s| (i, s));
                // Fighting back one she can't see from anywhere near, she
                // leaves them be a while and goes on.
                if self.vantage.is_none() && self.what.starts_with("fighting back") {
                    self.unseen.retain(|&(_, until)| until > self.clock);
                    self.unseen.push((target, self.clock + LEAVE_UNSEEN));
                }
                eprintln!(
                    "autoplay {:.1} s: no clear shot at {} from {here:.1}: {}",
                    self.clock,
                    self.what,
                    self.vantage
                        .map_or("nowhere better to see it from".to_owned(), |(_, s)| {
                            format!("going to {s:.1}")
                        })
                );
            }
        }
        if let Some((t, spot)) = self.vantage
            && t == i
            && spot.with_y(0.0).distance(here.with_y(0.0)) >= ARRIVE
        {
            self.arrived = None;
            return self.walk(game, spot, 1.0, dt);
        }
        // Aimed, but something is in the way: closer.
        let movement = if !clear && self.steady > 1.0 && self.vantage.is_none() {
            Vec2::Y
        } else {
            Vec2::ZERO
        };
        Intent {
            look,
            movement,
            walk: true,
            trigger: Trigger {
                aim: true,
                fire: clear && self.steady > STEADY,
                select: (game.combat.weapon != Weapon::Rifle).then_some(Weapon::Rifle),
                ..Trigger::default()
            },
            ..Intent::default()
        }
    }

    /// Where the place she is going to is, for a goal that is one.
    fn goal_at(&self) -> Option<Vec3> {
        match &self.goal {
            Some(Goal::Reach { at, .. } | Goal::Blast { at, .. } | Goal::Use { at, .. }) => {
                Some(*at)
            }
            _ => None,
        }
    }

    /// Whether she can fire her rifle: on foot, her weapons out, no gun
    /// manned.
    fn rifle_ready(game: &Game) -> bool {
        game.scene
            .player
            .as_ref()
            .is_some_and(|p| p.driving.is_none() && !p.weapons_away())
            && game.combat.manned.is_none()
    }

    /// Shooting what stands at `at` with her rifle, from within
    /// [`SHOOT_RANGE`], once aimed a moment.
    fn rifle_at(&mut self, game: &mut Game, target: u32, at: Vec3, dt: f32) -> Intent {
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        let here = p.character.position;
        // What rounds break is shot at from further: from her sniper
        // tower, which she may not leave (PmcCon034 round 8: she walked
        // off it for a statue 98 m off, and left the contract's bounds).
        // So too a vehicle to destroy (PmcCon034's Easy16-19 "statues" are
        // L300 racing cars: she walked off the HQ's roof for one 97 m off,
        // round 7 of its thread).
        let a_vehicle = game
            .scene
            .vehicles
            .iter()
            .any(|v| v.guid == Some(target) && !v.wrecked);
        // Within the scripts' bounds, anything from where she stands.
        let range = if takes_rounds(game, target) || a_vehicle || !self.keep.is_empty() {
            SNIPE_RANGE
        } else {
            SHOOT_RANGE
        };
        // Within bounds, what is out of her reach, or has stood through
        // her rifle, is passed over for now rather than walked to
        // (PmcCon034 round 8 of its thread: off the HQ's roof for a bonus
        // statue 64 m off, she fell 15 m and the scripts took her weapons).
        let tried_out = self
            .rifle_on
            .is_some_and(|(t, spent)| t == target && spent >= self.rifle_try(game, t));
        // Nor what her rounds don't wear (the bonus statues: each stood 20 s
        // of them, round 13), with the contract's clock running (90 s for
        // all 19 the first time, its `nTimeLimit`).
        let unworn = !takes_rounds(game, target) && !a_vehicle;
        if !self.keep.is_empty() && (at.distance(here) > range || tried_out || unworn) {
            let again = self
                .passed
                .iter()
                .any(|&(t, until)| t == target && self.clock < until);
            if again {
                return Intent::default();
            }
            eprintln!(
                "autoplay {:.1} s: passing over {target:#x} for now ({:.0} m off, {})",
                self.clock,
                at.distance(here),
                if tried_out {
                    "stood through her rifle"
                } else if unworn {
                    "her rounds don't wear it"
                } else {
                    "out of her reach"
                }
            );
            self.passed.push((target, self.clock + KEEP_PASS));
            self.rifle_on = None;
            return Intent::default();
        }
        if at.distance(here) > range {
            return self.walk(game, at, range - 5.0, dt);
        }
        // What of it she can see (its middle hidden, a side of it).
        let at = visible_part(game, target, at, Combat::aim_ray(p).0).unwrap_or(at);
        let (look, error) = aim(p, at, dt);
        // Far off, the crosshair is held on it closer: 0.03 rad is 3 m at
        // 98 m, wider than a statue (PmcCon034 round 21: 20 anti-material
        // rounds, none broke one). The width is invented.
        let on = ON_TARGET.min(SNIPE_WIDTH / at.distance(p.eye()).max(1.0));
        self.steady = if error < on { self.steady + dt } else { 0.0 };
        // Aimed, a round would strike something of the world's well short
        // of it (PmcCon034 round 1 of its thread: all 24 anti-material
        // rounds on the HQ's roof she stands on, 7 m off, the statue 98 m
        // off and 35 m below): she goes to a spot on her own level she can
        // see it from ([`perch`]), within the scripts' bounds; no round
        // fired, nor her time with it counted, on the way. Judged once
        // aimed.
        if self.rifle_on.is_none_or(|(t, _)| t != target) {
            self.perch = None;
            self.perch_tried.clear();
            self.blocked_logged = false;
        }
        if self.trust_sight.is_some_and(|t| t != target) {
            self.trust_sight = None;
        }
        if self.steady > STEADY && self.perch.is_none() && self.trust_sight != Some(target) {
            let was = self.blocked_logged;
            self.blocked_logged = game.scene.world.as_ref().is_some_and(|w| {
                Combat::aim_probe(&w.physics, &game.scene.people, p).is_some_and(|(t, who)| {
                    // From where her shot starts (in front of the camera).
                    who.is_none() && t < at.distance(Combat::aim_ray(p).0) - SHOT_SHORT
                })
            });
            if self.blocked_logged && !was {
                // A few spots tried, none better: no more of them (PmcCon031
                // round 27: a new spot each 0.4 s for 10 s on the MG
                // platform, each in sight of it by a ray and not by her aim).
                let spot = game
                    .scene
                    .world
                    .as_ref()
                    .filter(|_| self.perch_tried.len() < PERCH_TRIES)
                    .and_then(|w| {
                        perch(
                            &w.physics,
                            &target_points(game, target, at),
                            here,
                            &self.perch_tried,
                            &self.keep,
                        )
                    });
                eprintln!(
                    "autoplay {:.1} s: no clear shot at {target:#x} from {here:.1}: {}",
                    self.clock,
                    spot.map_or(
                        "nowhere on her level to see it from".to_owned(),
                        |s| format!("going to {s:.1}")
                    )
                );
                self.perch_tried.push(here);
                if let Some(s) = spot {
                    self.perch = Some((s, self.clock));
                    self.blocked_logged = false;
                } else {
                    // Nowhere (within bounds) to see it from: the others
                    // first. (PmcCon031's MG platform: its rail hid one
                    // column, and she stood at it 20 s, round 25.)
                    // And when she comes back to it, it is blown up or
                    // bombed, not tried with her rifle again: the contract
                    // sweep's GurCon002 had only its building left, 149 m
                    // off, and found nowhere to see it from 81,000 times.
                    self.passed.push((target, self.clock + KEEP_PASS));
                    self.rifle_on = Some((target, self.rifle_try(game, target)));
                    return Intent::default();
                }
            }
        }
        if let Some((spot, since)) = self.perch {
            // Or where she sees it from on the way (round 13: 20 s walking
            // to a spot 2.6 m off, the statue in sight 1 m on).
            let eye = Combat::aim_ray(p).0;
            let seen = game.scene.world.as_ref().is_some_and(|w| {
                let (dir, len) = ((at - eye).normalize_or_zero(), at.distance(eye));
                w.physics
                    .cast_ray(eye, dir, (len - SHOT_SHORT).max(0.0))
                    .is_none()
            });
            // Not where her sight is no longer trusted: from there her eye
            // sees it but her rounds strike short (PmcCon034, the 11-27
            // check of #812: "going to [2619.2, 21.7, -982.9]" 181 times,
            // each at once counted as there because she saw the statue,
            // and she never took the 3 m).
            let there = at_perch(seen, self.distrust == Some(target), spot, here);
            if !there && self.clock - since < SPOT_GIVE_UP {
                // Not `arrived` where she stood (walk would keep her there).
                self.arrived = None;
                return self.walk(game, spot, PERCH_ARRIVE * 0.5, dt);
            }
            // There (or no nearer after a while): aimed again, she judges
            // the shot from here.
            if !there {
                self.perch_tried.push(spot);
            }
            // In sight from where her aim was blocked, without a step: her
            // eye's line is taken over her aim's, and she fires (PmcCon031
            // round 34: 122 spots on the MG platform in 150 s, each in
            // sight at once; the columns fall to her rounds from there).
            if seen
                && self.distrust != Some(target)
                && self
                    .perch_tried
                    .last()
                    .is_some_and(|t| t.distance(here) < PERCH_ARRIVE)
            {
                self.trust_sight = Some(target);
            }
            self.perch = None;
            self.steady = 0.0;
        }
        // Her sight taken over her aim, but her rounds strike short all the
        // same (PmcCon034, the 11-26 nightly: 362 rounds into the roof she
        // stood on, batch 0xd3c77, the statue 98 m off and 35 m below):
        // that sight is not trusted again for this target, and she looks
        // for another spot.
        // So too past half way there, and however the shot was judged
        // (PmcCon034, the 12-28 nightly: 187 rounds into a palm tree 58 m
        // off, the statue 110 m). The count outlasts a look at another
        // target: the bonus statues, passed over and due again, drew her
        // off that one every few seconds for 500 s, and her time with it
        // ([`rifle_try`](Self::rifle_try)) began anew each time.
        let put_up = a_vehicle || game.scene.props.get(target).is_some();
        let struck_short = short_strikes(&game.combat.struck, p.eye(), at, put_up);
        if struck_short > 0 {
            if self.short_hits.0 != target {
                self.short_hits = (target, 0);
            }
            self.short_hits.1 += struck_short;
        }
        if struck_short > 0 && self.short_hits.1 >= SHORT_GIVE_UP {
            let trusted = self.trust_sight == Some(target);
            eprintln!(
                "autoplay {:.1} s: {} of her rounds struck short of {target:#x} from \
                 [{:.1}, {:.1}, {:.1}]: {}",
                self.clock,
                self.short_hits.1,
                here.x,
                here.y,
                here.z,
                if trusted {
                    "her sight no longer trusted there"
                } else {
                    "another for now"
                }
            );
            self.short_hits.1 = 0;
            self.distrust = Some(target);
            self.steady = 0.0;
            if !trusted {
                // Her aim was clear and they strike short all the same: the
                // others first.
                self.passed.push((target, self.clock + KEEP_PASS));
                return Intent::default();
            }
            self.trust_sight = None;
            self.perch_tried.push(here);
        }
        // Aimed at it this long and no round of hers fired at all: passed
        // over (#856's check: 20 s on PmcCon034's bonus statue, her rifle
        // rounds 5000 to 5000).
        let fired = game.combat.fired.total();
        match self.unfired {
            Some((t, since, at)) if t == target => {
                if gave_up_unfired(since, self.clock, at, fired) {
                    eprintln!(
                        "autoplay {:.1} s: no round of hers fired at {target:#x} in {UNFIRED_GIVE_UP} s: passing over it",
                        self.clock
                    );
                    self.unfired = None;
                    self.passed.push((target, self.clock + KEEP_PASS));
                    self.rifle_on = None;
                    return Intent::default();
                }
                if fired != at {
                    self.unfired = Some((target, self.clock, fired));
                }
            }
            _ => self.unfired = Some((target, self.clock, fired)),
        }
        // Only her time with a clear shot counts toward giving it up.
        let short = self.blocked_logged;
        match &mut self.rifle_on {
            Some((t, spent)) if *t == target => {
                if !short {
                    *spent += dt;
                }
            }
            _ => {
                // The last she shot at broke: her rounds break its kind.
                if let Some((t, _)) = self.rifle_on
                    && let Some(kind) = self.rifle_kind
                    && (game.scene.props.broke_apart(t) || game.scene.props.get(t).is_none())
                {
                    self.rifle_broke.insert(kind);
                }
                self.rifle_kind = game.scene.props.get(target).map(|(p, _)| p.template);
                eprintln!(
                    "autoplay {:.1} s: shooting {target:#x} with her rifle",
                    self.clock
                );
                self.rifle_on = Some((target, 0.0));
            }
        }
        Intent {
            look,
            walk: true,
            trigger: Trigger {
                aim: true,
                // In short bursts, her spread settling between them (the
                // weapons' bloom): held down, 240 rounds broke 8 of
                // PmcCon032's 21 statues and her clips ran dry (round 13).
                // (So too PmcCon031's columns held down near, or in bursts
                // twice as often: her 240 went on about 42 of its 50, rounds
                // 33 and 36 of its thread.)
                fire: !short && self.steady > STEADY && self.clock.rem_euclid(TAP_EVERY) < TAP_FOR,
                select: (game.combat.weapon != Weapon::Rifle).then_some(Weapon::Rifle),
                ..Trigger::default()
            },
            ..Intent::default()
        }
    }

    /// Firing the emplaced gun she mans on what stands at `at`, once
    /// aimed a moment.
    fn fire_manned(&mut self, game: &mut Game, target: u32, at: Vec3, dt: f32) -> Intent {
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        // A round that blows up fired on it: the others meanwhile, while
        // it flies (its flight taken as half again its straight-line time,
        // invented). Held on one at a time, the grenade launcher's 50 went
        // on 45 of PmcCon031's columns and 5 stood (round 27 of its
        // thread); waiting on each, 6 fell in 25 s (round 29).
        if let Some(m) = &game.combat.manned {
            if self.manned_rounds.is_some_and(|r| m.rounds < r) && m.weapon.ammo.blast.is_some() {
                let flight = at.distance(m.pivot) / m.weapon.ammo.human_speed().max(1.0) * 1.5;
                self.passed.push((target, self.clock + flight + LANDS));
            }
            self.manned_rounds = Some(m.rounds);
        }
        // Not into what stands right by the gun: a round that blows up
        // there takes the gun with it (PmcCon031 round 32: a palm by its
        // grenade launcher, and both its launchers went, which ends the
        // contract). Another target meanwhile.
        let muzzle_clear = game.combat.manned.as_ref().is_none_or(|m| {
            m.weapon.ammo.blast.is_none()
                || game.scene.world.as_ref().is_none_or(|w| {
                    let dir = launch_dir(m, at);
                    w.physics
                        .cast_ray(m.muzzle(dir), dir, MUZZLE_CLEAR)
                        .is_none()
                })
        });
        if !muzzle_clear && self.steady > STEADY {
            let what = game.combat.manned.as_ref().and_then(|m| {
                let w = game.scene.world.as_ref()?;
                let dir = launch_dir(m, at);
                let from = m.muzzle(dir);
                w.physics
                    .cast_ray_keyed(from, dir, MUZZLE_CLEAR)
                    .map(|(t, _, key)| (key, from, dir, t))
            });
            // And how the gun stands: the turret's yaw and pitch now and
            // those the shot's way asks for (degrees), its hardpoint at rest
            // and as turned, and its pivot, to tell a turret still turning
            // (or posed wrong) from cover in the way.
            let stance = game.combat.manned.as_ref().map(|m| {
                let want = crate::combat::turret_angles(launch_dir(m, at), m.facing);
                (
                    m.turret
                        .as_ref()
                        .map(|t| (t.aim.0.to_degrees(), t.aim.1.to_degrees())),
                    (want.0.to_degrees(), want.1.to_degrees()),
                    m.barrel.map(|b| b.0),
                    m.turret
                        .as_ref()
                        .and_then(crate::combat::MannedTurret::hardpoint),
                    m.pivot,
                )
            });
            eprintln!(
                "autoplay {:.1} s: something by the gun is in the way of {target:#x} ({what:?}): \
                 another for {KEEP_PASS:.0} s; gun (turret aim, wanted, hardpoint at rest, \
                 turned, pivot) {stance:?}",
                self.clock
            );
            self.passed.push((target, self.clock + KEEP_PASS));
            self.steady = 0.0;
        }
        // A round flying straight leaves the muzzle along her crosshair's
        // line, not from her eye: that line is laid from the gun to it
        // (`Combat::manned_fire`), else it passes by as far off as her eye
        // is from the gun. (A lobbed one goes for where the crosshair
        // falls, so at it.)
        let sight = match &game.combat.manned {
            Some(m) if m.weapon.flight() != m2_engine::weapons::Flight::Lobbed => {
                p.eye() + (at - m.pivot)
            }
            _ => at,
        };
        let (look, error) = aim(p, sight, dt);
        // Far off, held closer on it: 0.03 rad is 4 m at 145 m, a car's
        // length, and 30 recoilless rounds missed PmcCon031's cars there
        // (round 32 of its thread).
        let on = ON_TARGET.min(MANNED_WIDTH / at.distance(p.eye()).max(1.0));
        self.steady = if error < on { self.steady + dt } else { 0.0 };
        Intent {
            look,
            trigger: Trigger {
                aim: true,
                fire: self.steady > STEADY
                    && muzzle_clear
                    && game.combat.manned.as_ref().is_none_or(|m| covers(m, at)),
                ..Trigger::default()
            },
            ..Intent::default()
        }
    }

    /// Blowing up what stands at `at` with what she carries in the
    /// launcher's place: rockets from between [`BLAST_RANGE`], grenades
    /// from between [`LOB_RANGE`]; from a tank, with its cannon.
    fn blast(&mut self, game: &mut Game, target: u32, at: Vec3, dt: f32) -> Intent {
        if let Some(v) = game.scene.player.as_ref().and_then(|p| p.driving) {
            return self.at_target_driving(game, v, at, dt);
        }
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        let here = p.character.position;
        let swimming_now = p.swimming();
        let d = at.distance(here);
        let lobbing = game.combat.second == Some(Weapon::GrenadeLauncher);
        let (near, far) = if lobbing {
            (
                LOB_RANGE.0,
                lob_reach(&game.combat.gl).unwrap_or(LOB_RANGE.1),
            )
        } else {
            BLAST_RANGE
        };
        if self.blast_spot.is_some_and(|(t, _)| t != target) {
            self.blast_spot = None;
            self.tried.clear();
            self.blocked = 0.0;
        }
        // Out of rockets (round 3's AllCon003: four for four AA guns, two
        // left standing): C4 instead, while she carries any.
        let rockets = game.combat.launcher_rounds.map_or(0, |r| r.total());
        // Not by an emplaced gun that blows it up (PmcCon031 round 28: C4 on
        // the flung cars from by the recoilless rifle, her rockets spent).
        if !lobbing
            && rockets == 0
            && (game.combat.charges > 0 || self.planted.is_some())
            && game.combat.manned.is_none()
            && self.gun_by(game, here, target, at).is_none()
        {
            return self.plant(game, at, dt);
        }
        // In the water she can't fire: out where she can climb, first.
        if let Some(intent) = self.out_of_water(game, here, at, swimming_now, dt) {
            return intent;
        }
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        // Nothing to blow it up with: an emplaced gun in reach of it,
        // manned and fired (PmcCon031 round 3: 50 columns to bring down,
        // the scripts' "MoveToMG" first, and she stood 370 s at one with
        // an empty launcher). So too with her weapons put away by the
        // scripts (round 4: its range's).
        let holstered = game.scene.player.as_ref().is_some_and(|p| p.weapons_away());
        // An emplaced gun right by her that reaches it: manned whatever
        // she carries (PmcCon031 round 17: at its grenade-launcher post she
        // shot 20 s with her rifle, then walked off round the range).
        // (One that breaks it: `gun_by`.)
        let by = self.gun_by(game, here, target, at);
        if self.gun_logged != Some(target) {
            self.gun_logged = Some(target);
            let (n, nearest) = game.placed.emplaced_nearest(&game.scene.props, here);
            eprintln!(
                "autoplay {:.1} s: for {target:#x}, {:.0} m off: a gun by her that blows it up \
                 {by:.1?}; nearest of {n} {nearest:x?}; manning {}",
                self.clock,
                at.distance(here),
                game.combat.manned.is_some()
            );
        }
        if (!lobbing && rockets == 0) || holstered || by.is_some() || game.combat.manned.is_some() {
            if let Some(m) = &game.combat.manned {
                let point = gun_point(game, m, target, at);
                // One that can't turn to it, with another by her that can:
                // off this one, for that.
                if point.is_none()
                    && by.is_some_and(|g| {
                        g.with_y(0.0).distance(m.pivot.with_y(0.0)) > crate::placed::MAN_REACH
                    })
                {
                    eprintln!(
                        "autoplay {:.1} s: the emplaced gun {:#x} doesn't turn to {target:#x}: \
                         to the one at {:.1}",
                        self.clock,
                        m.entity,
                        by.unwrap_or_default()
                    );
                    return Intent {
                        use_pressed: true,
                        ..Intent::default()
                    };
                }
                // Nor any gun by her: the others first, from this one; it
                // again with nothing else left, off the gun, for her own
                // weapons (PmcCon031 round 37: a column under the heavy MG's
                // tilt, 210 s aimed at it with 20 more to bring down).
                if point.is_none() {
                    if self.uncovered.insert(target) {
                        eprintln!(
                            "autoplay {:.1} s: the emplaced gun {:#x} doesn't turn to \
                             {target:#x}: the others first",
                            self.clock, m.entity
                        );
                        self.passed.push((target, self.clock + PASS_FOR));
                        return Intent::default();
                    }
                    eprintln!(
                        "autoplay {:.1} s: the emplaced gun {:#x} doesn't turn to {target:#x}: \
                         off it",
                        self.clock, m.entity
                    );
                    return Intent {
                        use_pressed: true,
                        ..Intent::default()
                    };
                }
                return self.fire_manned(game, target, point.unwrap_or(at), dt);
            }
            if let Some(gun) = by.or_else(|| {
                game.placed.emplacement_for(
                    &game.scene.props,
                    here,
                    at,
                    MAN_SEEK,
                    MANNED_REACH,
                    |g| !self.fired_dry(g),
                )
            }) {
                if gun.with_y(0.0).distance(here.with_y(0.0)) > crate::placed::MAN_REACH * 0.75 {
                    self.arrived = None;
                    return self.walk(game, gun, 0.5, dt);
                }
                return Intent {
                    use_pressed: true,
                    ..Intent::default()
                };
            }
            if self.no_gun_logged != Some(target) {
                self.no_gun_logged = Some(target);
                let (n, nearest) = game.placed.emplaced_nearest(&game.scene.props, here);
                let swimming = game.scene.player.as_ref().is_some_and(|p| p.swimming());
                eprintln!(
                    "autoplay {:.1} s: nothing to blow up {target:#x} with (rockets {rockets}, \
                     weapons away {holstered}, swimming {swimming}) and no emplaced gun in \
                     reach: {n} known, nearest {nearest:x?}",
                    self.clock
                );
            }
            // Her weapons out: rounds, which what breaks to them takes
            // (the ranges' targets, from their damage rows).
            if !holstered {
                return self.rifle_at(game, target, at, dt);
            }
            // Her weapons away and no gun to man: she stays where the
            // scripts put her until they give them back (PmcCon034 round
            // 8: she walked off its tower and the contract was cancelled
            // for leaving its bounds).
            return Intent::default();
        }
        // Going where she can fire from (in range, nothing in the way).
        if let Some((_, spot)) = self.blast_spot {
            let off = spot.with_y(0.0).distance(here.with_y(0.0));
            // Near enough once she gets no nearer (round 35's AllCon002:
            // stopped 3 m off, each such spot given up as unreached).
            let close = off < 2.0 * ARRIVE && self.since_moved() > SPOT_GIVE_UP;
            if off >= ARRIVE && !close {
                // One she gets no nearer to (round 28's AllCon002: 6 m short
                // of it, 2000 s of hops on the spot): another.
                if self.since_moved() > SPOT_GIVE_UP {
                    eprintln!(
                        "autoplay {:.1} s: no nearer the spot {spot:.1} in {SPOT_GIVE_UP} s: another",
                        self.clock
                    );
                    self.tried.push(spot);
                    self.blast_spot = None;
                    self.blocked = BLAST_BLOCKED;
                    self.fresh_headway();
                } else {
                    self.arrived = None;
                    return self.walk(game, spot, 1.0, dt);
                }
            }
            // Under it or over it (round 6's AllCon002: a roof by the
            // river, and she fell in under it): one she can't get to.
            if (spot.y - here.y).abs() > SPOT_RISE {
                eprintln!(
                    "autoplay {:.1} s: the spot {spot:.1} is {:.0} m from her height: another",
                    self.clock,
                    spot.y - here.y
                );
                self.tried.push(spot);
                self.blast_spot = None;
                self.blocked = BLAST_BLOCKED;
            }
        }
        if d > far {
            // A boat: from a dry spot in range, not straight out at it into
            // the river (rounds 30 to 33's AllCon002, 48 m short of the
            // first boat, in the water from there on).
            if self.blast_spot.is_none()
                && at.y < WATERLINE + AFLOAT
                && let Some(s) = game.scene.world.as_ref().and_then(|w| {
                    let rings: &[f32] = if lobbing { &LOB_RINGS } else { &BLAST_RINGS };
                    // Else the dry ground nearest it (round 34's AllCon002:
                    // no spot in range saw it, and she went in again).
                    // Within range of it (round 35's: spots 270 m off).
                    vantage(&w.physics, at, here, &self.tried, rings, BLAST_BODY).or_else(|| {
                        landing(&w.physics, at, here, &self.tried)
                            .filter(|s| s.distance(at) < far - ARRIVE)
                    })
                })
            {
                eprintln!(
                    "autoplay {:.1} s: {} is on the water: firing from {s:.1}",
                    self.clock, self.what
                );
                self.blast_spot = Some((target, s));
                self.fresh_headway();
                return self.walk(game, s, 1.0, dt);
            }
            // On the water with no dry ground in range of it (rounds 30 to
            // 37's first boat: she went in after it every time): another
            // for now, this one once the rest are done.
            if self.blast_spot.is_none()
                && at.y < WATERLINE + AFLOAT
                && !self
                    .passed
                    .iter()
                    .any(|&(t, until)| t == target && self.clock < until)
            {
                eprintln!(
                    "autoplay {:.1} s: no dry ground in range of {}: another for {PASS_FOR} s",
                    self.clock, self.what
                );
                self.passed.push((target, self.clock + PASS_FOR));
            }
            return self.walk(game, at, far - 5.0, dt);
        }
        if d < near {
            // Too close for a rocket or a round: back off, to a spot to
            // fire from if there is one (round 36's AllCon002: in the river
            // by the third boat, 1900 s getting no further off).
            if self.blast_spot.is_none()
                && let Some(s) = game.scene.world.as_ref().and_then(|w| {
                    let rings: &[f32] = if lobbing { &LOB_RINGS } else { &BLAST_RINGS };
                    vantage(&w.physics, at, here, &self.tried, rings, BLAST_BODY)
                })
            {
                eprintln!(
                    "autoplay {:.1} s: too close to {}: firing from {s:.1}",
                    self.clock, self.what
                );
                self.blast_spot = Some((target, s));
                self.fresh_headway();
                return self.walk(game, s, 1.0, dt);
            }
            let away = here + (here - at).with_y(0.0).normalize_or(Vec3::X) * 10.0;
            return self.walk(game, away, 1.0, dt);
        }
        let (look, error) = aim(p, at, dt);
        let reach = at.distance(p.pivot());
        let (from, dir) = Combat::aim_ray(p);
        // What the shot meets first: nothing, something past or near the
        // target, or its own body (a big vehicle's, round 3's MLRS, is hit
        // well short of its middle).
        let clear = game.scene.world.as_ref().is_some_and(|w| {
            Combat::aim_probe(&w.physics, &game.scene.people, p)
                .is_none_or(|(t, _)| t > reach - 4.0 || (from + dir * t).distance(at) < BLAST_BODY)
        });
        self.steady = if error < ON_TARGET {
            self.steady + dt
        } else {
            0.0
        };
        // In range a while with no shot (round 2's AllCon002: she stood
        // 2400 s aimed at the hilltop MLRS): from somewhere else on a ring
        // round it, another if that is no better.
        // Swimming she can't fire either.
        let swimming = game.scene.player.as_ref().is_some_and(|p| p.swimming());
        if clear && error < ON_TARGET && !swimming {
            self.blocked = 0.0;
        } else {
            self.blocked += dt;
        }
        if self.blocked > BLAST_BLOCKED {
            if let Some((_, s)) = self.blast_spot {
                self.tried.push(s);
            }
            self.blocked = 0.0;
            self.fresh_headway();
            let rings: &[f32] = if lobbing { &LOB_RINGS } else { &BLAST_RINGS };
            self.blast_spot = game
                .scene
                .world
                .as_ref()
                .and_then(|w| vantage(&w.physics, at, here, &self.tried, rings, BLAST_BODY))
                .map(|s| (target, s));
            self.nowhere = if self.blast_spot.is_none() {
                self.nowhere + 1
            } else {
                0
            };
            if self.nowhere >= PASS_AFTER {
                eprintln!(
                    "autoplay {:.1} s: nowhere to fire at {} from: another for {PASS_FOR} s",
                    self.clock, self.what
                );
                self.passed.push((target, self.clock + PASS_FOR));
                self.nowhere = 0;
                self.tried.clear();
            }
            eprintln!(
                "autoplay {:.1} s: no shot at {} from {here:.1} ({}, aim off {error:.3}): {}",
                self.clock,
                self.what,
                if clear {
                    "clear"
                } else {
                    "something in the way"
                },
                self.blast_spot
                    .map_or("nowhere better to fire from".to_owned(), |(_, s)| {
                        format!("going to {s:.1}")
                    })
            );
        }
        // Not over a drop, though (round 27's AllCon002: aimed at a boat
        // from the top of a bank, she stepped off it into the river).
        let ahead = here + (at - here).with_y(0.0).normalize_or_zero() * 2.0;
        let ledge = game.scene.world.as_ref().is_none_or(|w| {
            w.physics
                .cast_ray(ahead + Vec3::Y * 1.0, Vec3::NEG_Y, 1.0 + LEDGE_DROP)
                .is_none()
        });
        let movement = if !clear && self.steady > 1.0 && self.blast_spot.is_none() && !ledge {
            Vec2::Y
        } else {
            Vec2::ZERO
        };
        Intent {
            look,
            movement,
            walk: true,
            trigger: Trigger {
                aim: true,
                // A launcher fires once a pull: pulled and let go.
                fire: clear
                    && self.steady > STEADY
                    && Some(game.combat.weapon) == game.combat.second
                    && self.tap(),
                select: (Some(game.combat.weapon) != game.combat.second).then_some(Weapon::Rpg),
                ..Trigger::default()
            },
            ..Intent::default()
        }
    }

    /// C4 on what stands at `at`, as a player out of rockets would: up to
    /// within [`PLANT_FROM`], the C4 taken up and thrown at it, then off
    /// to [`PLANT_SAFE`] away (or [`PLANT_AWAY`] seconds on) and set off.
    /// Again while it stands and she has C4.
    fn plant(&mut self, game: &mut Game, at: Vec3, dt: f32) -> Intent {
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        let here = p.character.position;
        let d = (at - here).with_y(0.0).length();
        if let Some(since) = self.planted {
            if d >= PLANT_SAFE || self.clock - since > PLANT_AWAY {
                eprintln!(
                    "autoplay {:.1} s: setting off the C4 on {} from {d:.0} m",
                    self.clock, self.what
                );
                self.planted = None;
                return Intent {
                    trigger: Trigger {
                        detonate: true,
                        ..Trigger::default()
                    },
                    ..Intent::default()
                };
            }
            let away = at + (here - at).with_y(0.0).normalize_or(Vec3::X) * (PLANT_SAFE + 4.0);
            self.arrived = None;
            return self.walk(game, away, 1.0, dt);
        }
        if d > PLANT_FROM {
            return self.walk(game, at, PLANT_FROM - 1.0, dt);
        }
        // The C4 taken up (the throwables go round: grenades, C4, mines).
        if game.combat.explosive != 1 {
            return Intent {
                trigger: Trigger {
                    next_explosive: self.tap(),
                    ..Trigger::default()
                },
                ..Intent::default()
            };
        }
        let (look, error) = aim(p, at, dt);
        if error < ON_TARGET * 4.0 && self.tap() {
            eprintln!(
                "autoplay {:.1} s: C4 thrown at {} from {d:.1} m ({} left)",
                self.clock,
                self.what,
                game.combat.charges.saturating_sub(1)
            );
            self.planted = Some(self.clock);
            return Intent {
                look,
                trigger: Trigger {
                    throw: true,
                    ..Trigger::default()
                },
                ..Intent::default()
            };
        }
        Intent {
            look,
            ..Intent::default()
        }
    }

    /// Brings down `at`, which only a support strike fells: from between
    /// [`CALL_FROM`] off she calls the bomb as a player would (the support
    /// key, the use key, the view steered over it and confirmed, the
    /// wheel pressed in each wedge), then waits out of its reach.
    /// At her PDA: opened, looked at for [`PDA_LOOK`] seconds and shut
    /// once the scripts wait for that (else after [`PDA_MOST`]).
    fn pda(&mut self, open: bool, close_awaited: bool) -> Intent {
        let press = match open {
            false => true,
            true => {
                let looked = self.clock - *self.pda_since.get_or_insert(self.clock);
                (close_awaited && looked > PDA_LOOK) || looked > PDA_MOST
            }
        } && self.pda_pressed > PRESS_GAP;
        if press {
            self.pda_pressed = 0.0;
            if open {
                self.pda_since = None;
            }
            eprintln!(
                "autoplay {:.1} s: {} her PDA",
                self.clock,
                if open { "shutting" } else { "opening" }
            );
        }
        Intent {
            trigger: Trigger {
                pda: press,
                ..Trigger::default()
            },
            ..Intent::default()
        }
    }

    /// Whether she needs to know the anti-air up: a call was just turned
    /// down, or one waits for guns to fall.
    pub fn wants_anti_air(&self) -> bool {
        self.support_denied || !self.guns_first.is_empty()
    }

    /// Swimming, she can neither fire nor call in support (OilCon002
    /// round 3; AllCon003 on #631's check: 950 s treading water 58 m from
    /// its third AA gun, calling its bunker buster again and again): the
    /// way out where she can climb, as an intent, while she swims ([`landing`],
    /// hopped out after [`STRANDED_HOP`] banks she can't climb). `None` once
    /// she is out.
    fn out_of_water(
        &mut self,
        game: &mut Game,
        here: Vec3,
        at: Vec3,
        swimming: bool,
        dt: f32,
    ) -> Option<Intent> {
        if swimming {
            // One she swims at and can't climb out at: another.
            if let Some(l) = self.landing
                && self.since_moved() > SPOT_GIVE_UP
            {
                eprintln!(
                    "autoplay {:.1} s: no way out at {l:.1} in {SPOT_GIVE_UP} s: another",
                    self.clock
                );
                self.tried.push(l);
                self.landing = None;
                self.fresh_headway();
                self.stranded += 1;
                // Swimming she gets out at none of them (round 33's
                // AllCon002: 11 banks in 2000 s): hopped out, as a hop
                // anywhere she makes no headway, and logged with them.
                if self.stranded >= STRANDED_HOP
                    && let Some(p) = game.scene.player.as_mut()
                {
                    eprintln!(
                        "autoplay {:.1} s: no headway for {:.0} s at {here:.1} ({}): hopped to {l:.1}",
                        self.clock,
                        SPOT_GIVE_UP * self.stranded as f32,
                        self.what
                    );
                    p.character.position = l + Vec3::Y * 0.1;
                    p.character.velocity = Vec3::ZERO;
                    self.hops.push((here, l));
                    self.stranded = 0;
                    return Some(Intent::default());
                }
            }
            // The way out she chose is kept until she gives it up, as a
            // swimmer makes for one bank: chosen afresh each tick, it
            // flipped between banks 130 m apart twice a second (nightly
            // 12-12: AllCon003 swam 600 s at 47, 337, out at four banks
            // in turn).
            let out = self.landing.or_else(|| {
                game.scene
                    .world
                    .as_ref()
                    .and_then(|w| landing(&w.physics, here, at, &self.tried))
            });
            if let Some(out) = out {
                if self.landing.is_none_or(|l| l.distance(out) > 4.0) {
                    eprintln!(
                        "autoplay {:.1} s: in the water at {here:.1}: out at {out:.1}",
                        self.clock
                    );
                }
                self.landing = Some(out);
                self.blast_spot = None;
                self.blocked = 0.0;
                return Some(self.walk(game, out, 1.0, dt));
            }
        } else if here.y > WATERLINE + LANDING_DRY {
            // Only once out on dry ground: in the shallows she is in and out
            // of swimming (round 34's AllCon002: 12 ways out, never hopped),
            // and keeps to the way out she chose.
            self.stranded = 0;
            self.landing = None;
        }
        None
    }

    /// The contract's nuke, from where its beam can end near enough to the
    /// middle of what it is for ([`NUKE_NEAR`]): goes there, takes it out
    /// and holds the laser on that point. So too a bunker buster, on what
    /// only that brings down ([`only_buster`]), its beam to end on the
    /// thing's own body: a call is dear, and the script that hands them out
    /// (JetCon001) cancels once they are spent with the bunker up, so never
    /// blind. `None` while there is none to call, or she is still far off,
    /// or the menu is up (the strike's own steps do).
    fn nuke(&mut self, game: &mut Game, here: Vec3, dt: f32) -> Option<Intent> {
        let Some(Goal::Blast { target, at }) = self.goal else {
            return None;
        };
        let props = &game.scene.props;
        let origin = props.get(target)?.0.position;
        let nuke = game
            .support
            .entries()
            .iter()
            .position(|e| matches!(e, Entry::Stocked(s) if s.key.contains("Nuke")));
        let body = match game.support.phase {
            Phase::Idle => nuke.is_none(),
            _ => self.nuke_body,
        };
        // The script measures the nuke's burst from the thing's own place;
        // the buster goes by its box's middle, as the strike's steps do.
        let middle = if body { at } else { origin };
        let flat = |a: Vec3| a.with_y(0.0).distance(middle.with_y(0.0));
        let eye = here + Vec3::Y * 1.6;
        // Whether a beam's end is on the target's body, within `pad`.
        let on_body = |end: Vec3, pad: f32| {
            props
                .touches(target, end, pad)
                .unwrap_or_else(|| flat(end) < LASER_NEAR)
        };
        match game.support.phase {
            Phase::Idle => {
                if self.nuke_for != Some(target) {
                    self.nuke_for = Some(target);
                    self.nuke_mark = None;
                    self.nuke_spot = None;
                    self.nuke_tried.clear();
                }
                let i = nuke.or_else(|| buster_for(game, target))?;
                let what = if body { "bunker buster" } else { "nuke" };
                // In reach by the strike's own measure too (`at`): it stops
                // walking her there, so by the origin alone she could stand
                // short of a call for good.
                let off = here.with_y(0.0).distance(at.with_y(0.0));
                if flat(here).min(off) > CALL_FROM.1
                    || self
                        .laser_called
                        .is_some_and(|t| self.clock - t < LASER_AGAIN)
                {
                    return None;
                }
                let physics = &game.scene.world.as_ref()?.physics;
                let bounds = props
                    .world_box(target)
                    .unwrap_or((middle - Vec3::splat(4.0), middle + Vec3::splat(4.0)));
                let mark_from = |eye: Vec3| {
                    if body {
                        body_mark(physics, eye, bounds, &|end| on_body(end, BODY_MARK))
                    } else {
                        nuke_mark(physics, eye, middle)
                    }
                };
                let mark = mark_from(eye);
                if let Some(mark) = mark.filter(|_| flat(here) > NUKE_RINGS[0] - ARRIVE) {
                    eprintln!(
                        "autoplay {:.1} s: the {what}'s laser from {here:.1} onto {mark:.1}, {:.0} m from the middle",
                        self.clock,
                        flat(mark)
                    );
                    self.nuke_mark = Some(mark);
                    self.nuke_body = body;
                    self.nuke_spot = None;
                    self.laser_off = 0.0;
                    self.laser_called = Some(self.clock);
                    game.support.selected = i;
                    let mut intent = Intent::default();
                    intent.trigger.support = true;
                    return Some(intent);
                }
                // A spot she doesn't reach, or sees nothing from.
                self.nuke_walked += dt;
                if let Some(spot) = self.nuke_spot
                    && (self.nuke_walked > LASER_WALK
                        || spot.with_y(0.0).distance(here.with_y(0.0)) <= ARRIVE)
                {
                    self.nuke_tried.push(spot);
                    self.nuke_spot = None;
                }
                if self.nuke_spot.is_none() {
                    self.nuke_walked = 0.0;
                    // The buster's only within her bounds, as any laser's.
                    let fits = |s: Vec3| !body || within(&self.keep, s);
                    self.nuke_spot =
                        nuke_spot(physics, middle, here, &self.nuke_tried, &fits, &mark_from);
                    eprintln!(
                        "autoplay {:.1} s: no line for the {what}'s laser from {here:.1}: {} ({} given up)",
                        self.clock,
                        self.nuke_spot
                            .map_or("nowhere has one".to_owned(), |s| format!("going to {s:.1}")),
                        self.nuke_tried.len()
                    );
                    if self.nuke_spot.is_none() {
                        self.nuke_tried.clear();
                        // Not asked again every tick.
                        self.laser_called = Some(self.clock);
                    }
                }
                let spot = self.nuke_spot?;
                Some(self.walk(game, spot, ARRIVE - 1.0, dt))
            }
            Phase::Designating {
                aim: Aim::Laser,
                held,
                ..
            } => {
                let mark = self.nuke_mark?;
                if body && held > LASER_HELD {
                    // Its bomb has come and not felled it: let go by the
                    // strike's own step, the next from elsewhere.
                    self.nuke_mark = None;
                    self.nuke_tried.push(here);
                    return None;
                }
                // A hit puts it away before the lock: soon again then.
                let locked = held >= crate::support::LASE_TIME;
                self.laser_called = Some(
                    self.clock
                        + if locked {
                            LASER_FLIGHT - LASER_AGAIN
                        } else {
                            0.0
                        },
                );
                let (world, p) = (game.scene.world.as_ref()?, game.scene.player.as_ref()?);
                let end = Combat::aim_point(&world.physics, &game.scene.people, p, None);
                let lands = if body {
                    // Locked, the bomb is on its way to the beam's end: held
                    // on, and turned back to the mark if it slips.
                    locked || on_body(end, BODY_HELD)
                } else {
                    flat(end) < NUKE_NEAR
                };
                self.laser_off = if lands { 0.0 } else { self.laser_off + dt };
                let mut intent = Intent {
                    look: aim(p, mark, dt).0,
                    ..Intent::default()
                };
                intent.trigger.fire = lands;
                if self.laser_off > LASER_OFF {
                    // Something stands in the beam: put away, from
                    // another spot.
                    eprintln!(
                        "autoplay {:.1} s: the {}'s laser ends at {end:.1}, {:.0} m from the middle: another spot",
                        self.clock,
                        if body { "bunker buster" } else { "nuke" },
                        flat(end)
                    );
                    self.nuke_mark = None;
                    self.nuke_tried.push(here);
                    self.laser_called = None;
                    self.laser_off = 0.0;
                    intent.trigger.fire = false;
                    intent.trigger.support = true;
                }
                Some(intent)
            }
            _ => None,
        }
    }

    /// Swimming, on her way to call a strike on a target: on to the spot
    /// she lases a bunker buster from on what only that brings down, or,
    /// still out of the call's reach of it ([`swims_on`]), on towards it.
    /// `None`: out of the water here. (JetCon001 on bf71552c: the bunker
    /// across the water, she was turned back to the shore 410 m from it each
    /// time she swam, for 650 s; GurCon001 two nights running: its fortress
    /// on an island, turned back 557 m short.) Invented, as all her ways.
    fn swim_to_call(&mut self, game: &mut Game, here: Vec3, at: Vec3, dt: f32) -> Option<Intent> {
        let Some(Goal::Blast { target, .. }) = self.goal else {
            return None;
        };
        let buster = buster_for(game, target).is_some();
        // Not out to the edge of her bounds, to be held there in the water.
        if !buster && !within(&self.keep, at) {
            return None;
        }
        // As far off as [`Self::strike`] calls it from.
        let reach = if buster {
            CALL_FROM.1
        } else {
            call_reach(&game.support.entries())
        };
        if buster
            && self.nuke_for == Some(target)
            && let Some(spot) = self.nuke_spot
        {
            self.nuke_walked += dt;
            if self.nuke_walked <= LASER_WALK {
                self.landing = None;
                return Some(self.walk(game, spot, ARRIVE - 1.0, dt));
            }
            self.nuke_tried.push(spot);
            self.nuke_spot = None;
        }
        let flat = |a: Vec3| a.with_y(0.0).distance(at.with_y(0.0));
        let d = flat(here);
        let bank = self.landing.or_else(|| {
            let world = game.scene.world.as_ref().filter(|_| d <= reach)?;
            landing(&world.physics, here, at, &self.tried)
        });
        if !swims_on(d, bank.map(flat), reach) {
            return None;
        }
        self.landing = None;
        self.blocked = 0.0;
        // As she walks there on land, so that her way stays the same one.
        let arrive = if d > reach { reach - 15.0 } else { ARRIVE };
        Some(self.walk(game, at, arrive, dt))
    }

    fn strike(&mut self, game: &mut Game, at: Vec3, dt: f32) -> Intent {
        let flat = |a: Vec3| a.with_y(0.0).distance(at.with_y(0.0));
        if let Some(i) = game.scene.player.as_ref().and_then(|p| p.driving) {
            debug_assert_eq!(strike_step(true, false), StrikeStep::Drive);
            let speed = vehicle_state(game, i).map_or(0.0, |s| s.1);
            let d = vehicle_at(game, i).map_or(0.0, |m| flat(m.w_axis.truncate()));
            if d < CALL_FROM.1 {
                return self.press(speed);
            }
            return self.drive(game, i, at, CALL_FROM.1 - 15.0, dt);
        }
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        let here = p.character.position;
        // Out of the water first: swimming, the support menu is no use.
        let swimming = p.swimming();
        if swimming && let Some(intent) = self.swim_to_call(game, here, at, dt) {
            return intent;
        }
        if strike_step(false, swimming) == StrikeStep::OutOfWater
            && let Some(intent) = self.out_of_water(game, here, at, swimming, dt)
        {
            return intent;
        }
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        let here = p.character.position;
        let d = flat(here);
        if let Some(intent) = self.nuke(game, here, dt) {
            return intent;
        }
        let support = &game.support;
        let step = match support.phase {
            Phase::Idle => "idle",
            Phase::Menu => "the support menu",
            Phase::Holding { .. } => "the designator",
            Phase::Viewing { .. } => "the satellite's view",
            Phase::Timing { .. } => "the timing wheel",
            Phase::Confirmed { .. } => "confirmed",
            Phase::Designating { .. } => "aiming a designator",
        };
        if step != self.support_logged {
            self.support_logged = step;
            eprintln!(
                "autoplay {:.1} s: support: {step}, {d:.0} m from the target{}",
                self.clock,
                support
                    .inbound()
                    .map_or_else(String::new, |t| format!(", a bomb lands in {t:.1} s"))
            );
        }
        let away = at + (here - at).with_y(0.0).normalize_or(Vec3::X) * (CALL_FROM.0 + 10.0);
        // A strike of hers or the scripts' to call (#637: the first
        // contract's bomb is theirs now), and none just called in.
        let calling = self
            .stock_called
            .is_some_and(|t| self.clock - t < STOCK_CALL_WAIT);
        let inbound = support.inbound().is_some();
        let has_line = strike_line(&support.entries()).is_some();
        // A bunker buster's own steps ([`Self::nuke`]) go by the call's reach.
        let buster = matches!(self.goal, Some(Goal::Blast { target, .. })
            if buster_for(game, target).is_some());
        let far = if buster {
            CALL_FROM.1
        } else {
            call_reach(&support.entries())
        };
        let waiting = support.phase == Phase::Idle && (inbound || calling || !has_line);
        if waiting || support.phase == Phase::Idle {
            if d < CALL_FROM.0 {
                return self.walk(game, away, 2.0, dt);
            }
            // With no strike in her menu yet (the scripts' free bomb comes
            // [`crate::support::FALLBACK_AFTER`] on), she goes into calling
            // range meanwhile rather than wait where she is: #916's
            // ChiCon001 check stood 92 s at her start, 914 m off.
            if strike_wait(d, inbound, calling, has_line) == StrikeWait::Approach {
                return self.walk(game, at, CALL_FROM.1 - 15.0, dt);
            }
            if waiting {
                // Watching where it is to come down.
                let look = game
                    .scene
                    .player
                    .as_ref()
                    .map_or(Vec2::ZERO, |p| aim(p, at, dt).0);
                return Intent {
                    look,
                    ..Intent::default()
                };
            }
            if d > far {
                return self.walk(game, at, far - 15.0, dt);
            }
        }
        let mut intent = Intent::default();
        match support.phase {
            Phase::Idle => {
                // What only a bunker buster brings down (JetCon001's
                // bunker) is [`Self::nuke`]'s to call, never from here.
                if buster {
                    return intent;
                }
                // On other targets a bunker buster she holds goes first,
                // but only with a strike of [`strike_line`]'s in the menu as
                // well: with a buster alone she waits above. Else the menu's
                // line stands.
                // Its laser has to reach the target: from where nothing
                // stands between (round 19 marked a wall 40 m short and
                // spent all three), and not again while one is under way.
                // Its nuclear kin first: PmcCon004's bunker falls only to
                // the `PmcCon004_Nuke` the contract gives her (the scripts
                // wait for its `Nuked`, not a plain bunker buster's
                // `Busted`, which she spent there in story run r1104).
                let entries = game.support.entries();
                let laser = |nuke: bool| {
                    entries.iter().position(|e| {
                        matches!(e, Entry::Stocked(s)
                            if s.key == "bunkerbuster" && !nuke || nuke && s.key.contains("Nuke"))
                    })
                };
                if let Some(i) = laser(true).or_else(|| laser(false)) {
                    if self
                        .laser_called
                        .is_some_and(|t| self.clock - t < LASER_AGAIN)
                    {
                        return intent;
                    }
                    let eye = here + Vec3::Y * 1.6;
                    let seen = game.scene.world.as_ref().is_none_or(|w| {
                        let (dir, len) = ((at - eye).normalize_or_zero(), at.distance(eye));
                        w.physics
                            .cast_ray(eye, dir, (len - LASER_SHORT).max(0.0))
                            .is_none()
                    });
                    if !seen && self.laser_failed < LASER_TRIES {
                        let spot = self
                            .laser_spot
                            .filter(|s| s.distance(at) < CALL_FROM.1)
                            .or_else(|| {
                                game.scene.world.as_ref().and_then(|w| {
                                    vantage(
                                        &w.physics,
                                        at,
                                        here,
                                        &self.tried,
                                        &LASER_RINGS,
                                        LASER_SHORT,
                                    )
                                })
                            })
                            .filter(|&s| within(&self.keep, s));
                        if spot != self.laser_spot {
                            self.laser_since = self.clock;
                            eprintln!(
                                "autoplay {:.1} s: no clear line for the laser from {here:.1}: {}",
                                self.clock,
                                spot.map_or("calling it anyway".to_owned(), |s| format!(
                                    "going to {s:.1}"
                                ))
                            );
                        }
                        self.laser_spot = spot;
                        // A spot she can't get to in a while (round 20 stood
                        // 200 s short of one) is given up for the next.
                        if let Some(spot) = spot
                            && self.clock - self.laser_since > LASER_WALK
                        {
                            self.tried.push(spot);
                            self.laser_spot = None;
                            self.laser_failed += 1;
                            return intent;
                        }
                        if let Some(spot) = spot
                            && spot.with_y(0.0).distance(here.with_y(0.0)) > ARRIVE
                        {
                            return self.walk(game, spot, ARRIVE, dt);
                        }
                        if let Some(spot) = spot {
                            self.tried.push(spot);
                            self.laser_spot = None;
                        }
                    }
                    game.support.selected = i;
                    self.laser_called = Some(self.clock);
                } else if let Some(i) = strike_line(&game.support.entries()) {
                    if matches!(game.support.entries().get(i), Some(Entry::Stocked(_))) {
                        self.stock_called = Some(self.clock);
                    }
                    // Else her own strike, the line a player scrolls to:
                    // the menu's line as it stood was a delivery of the
                    // scripts' (the contract sweep: ChiCon001 and ChiCon003
                    // called in C4 42,000 and 14,000 times, 88 m and 59 m
                    // from their targets, and never a bomb).
                    game.support.selected = i;
                }
                intent.trigger.support = true;
            }
            Phase::Menu => intent.use_pressed = true,
            // The view opens by itself.
            Phase::Holding { .. } => {}
            Phase::Viewing { at: view, .. }
            | Phase::Designating {
                aim: Aim::Satellite,
                at: view,
                ..
            } => {
                let to = Vec2::new(at.x, at.z) - view;
                if d > crate::support::VIEW_REACH - ON_SPOT {
                    // Past the view's reach of her (the target changed
                    // under an open view: the contract sweep's ChiCon001
                    // held one 119 m from the next building for 24
                    // minutes): shut it, and she goes nearer.
                    eprintln!(
                        "autoplay {:.1} s: support: the target is {d:.0} m off, past the view's reach: shutting it",
                        self.clock
                    );
                    intent.trigger.support = true;
                } else if to.length() < ON_SPOT {
                    intent.trigger.fire = self.tap();
                } else {
                    // Screen right is the world's -x, looking down.
                    intent.movement = Vec2::new(-to.x, to.y).clamp_length_max(1.0);
                }
            }
            Phase::Timing { .. } => intent.trigger.fire = support.wheel_ready() && self.tap(),
            Phase::Confirmed { .. } => {}
            // Held on past its bomb: let go (the designator is put away),
            // to call it again from another spot.
            Phase::Designating {
                aim: Aim::Laser,
                held,
                ..
            } if held > LASER_HELD => {
                eprintln!(
                    "autoplay {:.1} s: the laser's bomb has not felled {} in {held:.0} s: letting go, to try from elsewhere",
                    self.clock, self.what
                );
                // [`LASER_FLIGHT`] from the lock, as below.
                self.laser_called = Some(self.clock + LASER_FLIGHT - LASER_AGAIN - held);
                self.laser_failed = 0;
                self.laser_spot = None;
                self.tried.push(here);
            }
            // The laser held on the target.
            Phase::Designating {
                aim: Aim::Laser, ..
            } => {
                // The call stands from when the laser comes off: its bomber
                // is under way then (PmcCon003 round r3: called again the
                // moment the laser marked the bunker, every call was lost).
                self.laser_called = Some(self.clock + LASER_FLIGHT - LASER_AGAIN);
                // Held only while it lands on the target (the laser's own
                // ray, from the camera: round 22 lased a building 40 m
                // short three times); kept off it a while, she goes
                // where she can see it from.
                let lands = match (game.scene.world.as_ref(), game.scene.player.as_ref()) {
                    (Some(w), Some(p)) => {
                        Combat::aim_point(&w.physics, &game.scene.people, p, None).distance(at)
                            < LASER_NEAR
                    }
                    _ => true,
                };
                if lands {
                    self.laser_off = 0.0;
                } else {
                    self.laser_off += dt;
                }
                if self.laser_off > LASER_OFF {
                    self.laser_off = 0.0;
                    self.tried.push(here);
                    // Only a spot inside her bounds: one outside them she
                    // is held short of where she stands, and each new one
                    // started her tries over (main 1deb447d's PmcCon018:
                    // kept on the HQ roof, she held her laser off its
                    // second target from 36 s to 900 s and never fired).
                    self.laser_spot = game
                        .scene
                        .world
                        .as_ref()
                        .and_then(|w| {
                            vantage(&w.physics, at, here, &self.tried, &LASER_RINGS, LASER_SHORT)
                        })
                        .filter(|&s| within(&self.keep, s));
                    self.laser_since = self.clock;
                    // Nowhere left to see it from (the contract sweep's
                    // AllCon001 stood 1,000 s lasing beside a plane's
                    // wreck): after that many it is lased as it stands.
                    if self.laser_spot.is_none() {
                        self.laser_failed += 1;
                        eprintln!(
                            "autoplay {:.1} s: no spot left to lase it from ({} of {LASER_TRIES})",
                            self.clock, self.laser_failed
                        );
                    }
                }
                // Nowhere to see one of the scripts' scored things from
                // (#1400's PmcCon018 check: lased as it stood, her laser
                // marked the roof's own edge 5 m off, the strike counted
                // and hurt her, and the points fell short): another of
                // them instead, the tries begun again.
                if !lands
                    && self.laser_failed >= LASER_TRIES
                    && let Some(Goal::Blast { target, .. }) = self.goal
                    && self.death_watched.iter().any(|(g, _)| *g == target)
                {
                    eprintln!(
                        "autoplay {:.1} s: no line for the laser to {target:#x} from within her bounds: another of what the scripts score",
                        self.clock
                    );
                    self.unlased.push(target);
                    self.laser_failed = 0;
                    self.laser_off = 0.0;
                    self.laser_spot = None;
                    self.tried.clear();
                    self.goal = None;
                    return intent;
                }
                let lands = lands || self.laser_failed >= LASER_TRIES;
                if !lands
                    && let Some(spot) = self.laser_spot
                    && spot.with_y(0.0).distance(here.with_y(0.0)) > ARRIVE
                    && self.clock - self.laser_since < LASER_WALK
                {
                    return self.walk(game, spot, ARRIVE, dt);
                }
                if let Some(p) = game.scene.player.as_ref() {
                    intent.look = aim(p, at, dt).0;
                }
                intent.trigger.fire = lands;
            }
        }
        intent
    }

    /// Fire pressed and let go on alternate ticks: presses, not a hold.
    fn tap(&mut self) -> bool {
        self.tapped = !self.tapped;
        self.tapped
    }

    /// At a target from vehicle `i`: a cannon (a tank's, the Stryker's)
    /// fires at it from within range; from anything else she gets out
    /// close to it.
    fn at_target_driving(&mut self, game: &mut Game, i: usize, target: Vec3, dt: f32) -> Intent {
        let Some((m, speed)) = vehicle_state(game, i) else {
            return Intent::default();
        };
        let Some(v) = game.scene.vehicles.get(i) else {
            return Intent::default();
        };
        if self.leave {
            return self.press(speed);
        }
        let cannon = v.spec.cannon();
        let d = target.distance(m.w_axis.truncate());
        if !cannon {
            // A person high over the ground too; a thing to blow up is left
            // to the straight distance.
            let below = matches!(self.goal, Some(Goal::Shoot(_)))
                && by_person(m.w_axis.truncate(), target)
                && self.may_get_out(game, i);
            if d < GET_OUT || below {
                return self.press(speed);
            }
            return self.drive(game, i, target, GET_OUT - 5.0, dt);
        }
        if d > CANNON_RANGE {
            return self.drive(game, i, target, CANNON_RANGE - 10.0, dt);
        }
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        let (look, error) = aim(p, target, dt);
        // The turret follows the camera at its own pace, and its gun
        // tilts after it (as far as it goes).
        let f = m.transform_vector3(Vec3::Z);
        let turret = f.x.atan2(f.z) + v.turret;
        let off = wrap(p.yaw + look.x - turret).abs();
        let laid = v.spec.muzzle_pose(v.turret, v.gun).is_none_or(|(at, dir)| {
            let (at, dir) = (m.transform_point3(at), m.transform_vector3(dir));
            let (down, up) = v.spec.elevation;
            let stopped = v.gun <= down + 0.01 || v.gun >= up - 0.01;
            stopped || (target - at).normalize_or(dir).angle_between(dir) < TURRET_ON
        });
        // Its gun at its stop with the goal past it (round 14's AMX30 under
        // the hilltop MLRS): out soon. In range this long and the goal
        // still there anyway (round 8's tank sat 250 s): out too, to go on
        // on foot.
        let beyond = v
            .spec
            .muzzle_pose(v.turret, v.gun)
            .is_some_and(|(at, dir)| {
                let (at, dir) = (m.transform_point3(at), m.transform_vector3(dir));
                let (down, up) = v.spec.elevation;
                let want = (target - at).normalize_or(dir);
                (v.gun >= up - 0.01 && want.y > dir.y + 0.05)
                    || (v.gun <= down + 0.01 && want.y < dir.y - 0.05)
            });
        self.gunning += dt;
        let give_up = if beyond {
            CANNON_BEYOND
        } else {
            CANNON_GIVE_UP
        };
        if self.gunning > give_up && self.may_get_out(game, i) {
            eprintln!(
                "autoplay {:.1} s: the {} has had {} in range {:.0} s: getting out",
                self.clock, v.spec.label, self.what, self.gunning
            );
            self.leave = true;
            return self.press(speed);
        }
        self.steady = if error < ON_TARGET && off < TURRET_ON && laid {
            self.steady + dt
        } else {
            0.0
        };
        Intent {
            look,
            hold_jump: speed.abs() > 0.3,
            trigger: Trigger {
                fire: self.steady > STEADY,
                ..Trigger::default()
            },
            ..Intent::default()
        }
    }

    /// Into vehicle `vehicles[i]`: to its door, then the use key; out of
    /// any other first.
    fn board(&mut self, game: &mut Game, i: usize, dt: f32) -> Intent {
        let Some(p) = game.scene.player.as_ref() else {
            return Intent::default();
        };
        if p.driving.is_none()
            && let Some(at) = vehicle_at(game, i).map(|m| m.w_axis.truncate())
            && !within(&self.keep, at)
            && !self.left_rides.contains(&i)
        {
            eprintln!(
                "autoplay {:.1} s: the {} stands outside the scripts' boundary: left",
                self.clock, game.scene.vehicles[i].spec.label
            );
            self.left_rides.push(i);
            self.goal = None;
            return Intent::default();
        }
        if let Some(other) = p.driving {
            let speed = vehicle_state(game, other).map_or(0.0, |s| s.1);
            return self.press(speed);
        }
        // Going for it this long without getting in (round 19's AllCon001:
        // 1330 s after a semi 320 m off, her way round replanned each time
        // so she never hopped): left, on foot or another.
        let since = match self.boarding {
            Some((j, t)) if j == i => t,
            _ => {
                self.boarding = Some((i, self.clock));
                self.clock
            }
        };
        if self.clock - since > BOARD_FOR && !self.left_rides.contains(&i) {
            eprintln!(
                "autoplay {:.1} s: the {} not reached in {BOARD_FOR:.0} s: left",
                self.clock, game.scene.vehicles[i].spec.label
            );
            self.left_rides.push(i);
        }
        let Some(m) = vehicle_at(game, i) else {
            return Intent::default();
        };
        let spec = &game.scene.vehicles[i].spec;
        // Its way in at the wheel, else beside it on the left.
        let door = way_in(spec).map_or_else(
            || {
                let (lo, hi) = spec.bounds;
                m.transform_point3(Vec3::new(hi.x + 0.8, 0.0, (lo.z + hi.z) * 0.5))
            },
            |d| m.transform_point3(d),
        );
        let here = p.character.position;
        // One the map parked is no more hers than the next: with no way to
        // it on foot, or a storey over or under her at its door, she leaves
        // it at once, not after hopping over the wall.
        let off_level = (door - here).with_y(0.0).length() < door_reach(spec)
            && (door.y - here.y).abs() > UNDER_BY;
        let no_way = (self.way.as_ref()).is_some_and(|w| !w.driving && no_way_to(&w.route, door));
        if game.scene.vehicles[i].guid.is_none()
            && !self.left_rides.contains(&i)
            && (off_level || no_way)
        {
            eprintln!(
                "autoplay {:.1} s: no way on foot to the parked {} at {door:.0}: left",
                self.clock, spec.label
            );
            self.left_rides.push(i);
            self.goal = None;
            self.way = None;
            return Intent::default();
        }
        // On its side or its roof the game offers no way in: a blow turns
        // it back up first (ChiCon009 on the 12-15 nightly: 570 s at the
        // door of an ambulance lying on its side).
        let v = &game.scene.vehicles[i];
        let up = m.transform_vector3(Vec3::Y).normalize_or_zero();
        if v.crew.is_empty() && !v.spec.is_boat() && crate::combat::overturned(up) {
            let (lo, hi) = v.model.bounds;
            let middle = m.transform_point3((lo + hi) * 0.5);
            let from = (hi - lo).max_element() * 0.5 + BASH_FROM;
            return self.bash_at(game, middle, from, dt);
        }
        // Crewed and taken only by its hijack (PmcCon001's villa tank):
        // the key anywhere close by starts it, door or not (round 4 stood
        // 3 m off its door for minutes, the way to it blocked). Before the
        // door's side below (round r5c circled the tank's hatch 420 s).
        let v = &game.scene.vehicles[i];
        // Its gunner standing out of the hatch (a `bIsRiderVulnerable`
        // seat, ChiCon001's ZTZ98: "Kill gunner to hijack tank") she shoots
        // first, as a player does, from where she stands if near.
        if game.hijack_only.contains(&v.spec.model)
            && Self::rifle_ready(game)
            && let Some(at) = exposed_rider(game, i)
            && at.distance(here) < SHOOT_RANGE
        {
            let (look, error) = aim(p, at, dt);
            self.steady = if error < ON_TARGET {
                self.steady + dt
            } else {
                0.0
            };
            if self.clock - self.near_logged > 5.0 {
                self.near_logged = self.clock;
                eprintln!(
                    "autoplay {:.1} s: shooting the {}'s exposed rider first",
                    self.clock, v.spec.label
                );
            }
            return Intent {
                look,
                walk: true,
                trigger: Trigger {
                    aim: true,
                    fire: self.steady > STEADY,
                    select: (game.combat.weapon != Weapon::Rifle).then_some(Weapon::Rifle),
                    ..Trigger::default()
                },
                ..Intent::default()
            };
        }
        let v = &game.scene.vehicles[i];
        if game.hijack_only.contains(&v.spec.model)
            && !v.crew.is_empty()
            && (m.w_axis.truncate() - here).length() < HIJACK_NEAR
        {
            // The key starts it only in reach of a hijack entrance (the
            // game's own rule, `game.hijack_near`): out of it, she steps in
            // to the hull (ChiCon001 round 1 on 66b0def7: 80 s pressing
            // beside the ZTZ98, no hijack begun).
            if game.hijack_near == Some(i) {
                return self.press(0.0);
            }
            if self.clock - self.near_logged > 10.0 {
                self.near_logged = self.clock;
                eprintln!(
                    "autoplay {:.1} s: the {}'s hijack not in reach from {here:.1}: stepping in to its hull",
                    self.clock, v.spec.label
                );
            }
            return self.walk(game, m.w_axis.truncate(), 0.0, dt);
        }
        // Another entrance nearer her than the door's is the one the use
        // key takes (the nearest, [`m2_engine::seats::pick`]): OilCon021's
        // mail scooter's pillion entrance, whose seat she may not use, had
        // her press 3,000 s from behind it. She steps round to the door.
        let flat = |a: Vec3| (a - here).with_y(0.0).length();
        let other_nearer = spec.door.is_some_and(|d| {
            spec.entrances
                .iter()
                .any(|(_, at)| at.distance(d) > 0.01 && flat(m.transform_point3(*at)) < flat(door))
        });
        if other_nearer && flat(door) < door_reach(spec) + 1.0 {
            let out = (door - m.w_axis.truncate()).with_y(0.0).normalize_or_zero();
            return self.walk(game, door + out * DOOR_OUT, 0.2, dt);
        }
        if (door - here).with_y(0.0).length() < door_reach(spec) {
            // The key takes the nearest entrance ahead of the camera
            // (0x82440F30): she faces her way in first, or another
            // entrance behind her back (GurCon003's Piranha: a passenger's
            // by the bow, 2.6 m off) is the one ahead.
            let to = door - p.eye();
            let look = turn_to(p, to.x.atan2(to.z), p.pitch, dt);
            let facing = p.camera_forward().with_y(0.0).normalize_or_zero();
            if to.with_y(0.0).length() > 0.2
                && facing.dot(to.with_y(0.0).normalize_or_zero()) < FACE_DOOR
            {
                if self.clock - self.near_logged > 10.0 {
                    self.near_logged = self.clock;
                    eprintln!(
                        "autoplay {:.1} s: at the {}'s door, turning to face it (facing {:.2} of {FACE_DOOR})",
                        self.clock,
                        spec.label,
                        facing.dot(to.with_y(0.0).normalize_or_zero())
                    );
                }
                return Intent {
                    look,
                    ..Intent::default()
                };
            }
            // Her way in among what the key would take from here, by the
            // game's own search (0x82440F30, [`m2_engine::seats::in_search`]:
            // ahead of the camera, within its `UseDistance` and pad), else
            // she looks at it first and steps nearer. On a boat's deck,
            // standing right over its wheel entrance 1.8 m below her, it
            // wasn't ahead of a level camera, and the key took the outboard
            // boarding entrance instead (#1398's GurCon003 checks, back
            // into the passenger seat each time).
            let way = spec
                .entrances
                .iter()
                .find(|(_, at)| m.transform_point3(*at).distance(door) < 0.01)
                .map(|(e, _)| e.params);
            // Not from the water, though: there her way aboard is a
            // boarding entrance, which stands her on the deck (#1398's
            // 04d06e3c check: swimming 1.81 m from the wheel's entrance,
            // out of its 1.10 m reach, she never pressed in 600 s).
            if let Some(params) = way.filter(|_| !p.swimming()) {
                let pad = m2_engine::seats::search_pad(&params, p.swimming(), spec.is_boat());
                let searched = |at: Vec3, e: &m2_engine::seats::EntranceParams| {
                    let pad = m2_engine::seats::search_pad(e, p.swimming(), spec.is_boat());
                    m2_engine::seats::in_search(
                        here,
                        p.eye(),
                        p.camera_forward(),
                        at,
                        e.use_distance,
                        pad,
                    )
                };
                // And no other of its entrances the search takes nearer
                // her (the pick is the nearest: d96b9c85's outboard
                // boarding entrance 1.27 m off, the wheel's 1.73 m).
                let beaten = spec.entrances.iter().any(|(e, at)| {
                    let at = m.transform_point3(*at);
                    at.distance(door) > 0.01
                        && searched(at, &e.params)
                        && here.distance(at) < here.distance(door)
                });
                if beaten || !searched(door, &params) {
                    if self.clock - self.near_logged > 10.0 {
                        self.near_logged = self.clock;
                        eprintln!(
                            "autoplay {:.1} s: the {}'s way in is not yet the key's to take ({:.2} m off, reach {:.2}): looking at it, stepping nearer",
                            self.clock,
                            spec.label,
                            here.distance(door),
                            params.use_distance + pad
                        );
                    }
                    let look = aim(p, door, dt).0;
                    if beaten || here.distance(door) >= params.use_distance + pad {
                        let step = self.walk(game, door, 0.1, dt);
                        return Intent { look, ..step };
                    }
                    return Intent {
                        look,
                        ..Intent::default()
                    };
                }
            }
            // What her last press here got: the game's own pick
            // (`game.use_picked`). Pressing at the door with no way in
            // picked (OilCon001 and ChiCon001 on 66b0def7: 90 s at the
            // door of an EXT, a PLZ45 and an LAVIII), she leaves the ride
            // after [`STALL_REPEATS`] such presses, saying what it was.
            if self.door_refused.0 != i {
                self.door_refused = (i, 0);
            }
            if let Some(picked) = game.use_picked.take()
                && picked != Some(i)
            {
                self.door_refused.1 += 1;
                if self.door_refused.1 >= STALL_REPEATS {
                    let v = &game.scene.vehicles[i];
                    eprintln!(
                        "autoplay {:.1} s: pressed at the {}'s door {} times and the game picked {} to get into (crew {}, hijack only {}, scripts' own {}): left",
                        self.clock,
                        v.spec.label,
                        self.door_refused.1,
                        picked.map_or("nothing".to_owned(), |j| format!("vehicle {j}")),
                        v.crew.len(),
                        game.hijack_only.contains(&v.spec.model),
                        v.guid.is_some_and(|g| game.unusable.contains(&g)),
                    );
                    self.door_refused = (usize::MAX, 0);
                    if !self.left_rides.contains(&i) {
                        self.left_rides.push(i);
                    }
                    self.goal = None;
                    return Intent::default();
                }
            }
            return Intent {
                look,
                ..self.press(0.0)
            };
        }
        self.walk(game, door, 1.0, dt)
    }

    /// Where to head for on her way by road to `at` from `pos`, once it is
    /// farther than [`ROAD_FROM`]: a road point [`ROAD_AHEAD`] on along
    /// the way, else `at` itself (no way by road, or near its end). With
    /// goods aboard (`laden`) she keeps to the road's bends and to its end
    /// ([`laden_head`]).
    fn by_road(&mut self, game: &Game, pos: Vec3, at: Vec3, laden: bool) -> Vec3 {
        let flat = |a: Vec3, b: Vec3| (a - b).with_y(0.0).length();
        if !goes_by_road(self.road_way.as_ref(), flat(pos, at), laden) {
            self.road_way = None;
            self.road_skip = false;
            return at;
        }
        let Some(world) = game.scene.world.as_ref() else {
            return at;
        };
        let roads = self
            .roads
            .get_or_insert_with(|| RoadGraph::new(&world.index.roads));
        let stale = self.road_way.as_ref().is_none_or(|w| w.stale(at, pos));
        if stale {
            // No road near her: one farther off, got onto by the ground's
            // way.
            let way = roads
                .way(pos, at, ROAD_REACH)
                .or_else(|| roads.way(pos, at, ROAD_REACH_WIDE))
                .unwrap_or_default();
            let length: f32 = way.windows(2).map(|w| w[0].distance(w[1])).sum();
            eprintln!(
                "autoplay {:.1} s: by road to {} ({:.0} m off): {}",
                self.clock,
                self.what,
                flat(pos, at),
                if way.is_empty() {
                    "no way".to_owned()
                } else {
                    format!("{} points, {length:.0} m", way.len())
                }
            );
            self.road_way = Some(RoadWay {
                goal: at,
                points: way,
                head: None,
                planned_at: pos,
            });
        }
        let skip = std::mem::take(&mut self.road_skip);
        let Some(road) = &mut self.road_way else {
            return at;
        };
        let was = road.head;
        road.head_on(pos, skip, laden);
        if skip && road.head != was {
            eprintln!(
                "autoplay {:.1} s: road point {} of {} out of reach: heading for point {}",
                self.clock,
                was.map_or(0, |i| i + 1),
                road.points.len(),
                road.head.map_or(0, |i| i + 1)
            );
        }
        road.head
            .and_then(|i| road.points.get(i))
            .copied()
            .unwrap_or(at)
    }

    /// Where to head for on her way to `at` from `pos` (driving vehicle
    /// `driving`, or on foot), going `speed` (m/s): along the way planned
    /// to it ([`Route`]), planned again as said at [`PLAN_FROM`]; straight
    /// at it from within that.
    fn waypoint(
        &mut self,
        game: &Game,
        driving: Option<usize>,
        pos: Vec3,
        at: Vec3,
        speed: f32,
    ) -> Vec3 {
        // In a boat, a place up out of the sea (PirCon001's checkpoint 30
        // stands on a dock 4 m up: her jetski ran into the dock, and lost
        // the gate) is gone for on the water short of it, on her side: a
        // race's checkpoint is passed within 10 m (`MrxTaskRace`'s
        // `fWidth`).
        let boat = driving
            .and_then(|i| game.scene.vehicles.get(i))
            .is_some_and(|v| v.spec.is_boat());
        let sea = game
            .scene
            .world
            .as_ref()
            .map_or(WATERLINE, |w| w.settings.sea_level.max(WATERLINE));
        let at = if boat && at.y > sea + ASHORE {
            let back = (pos - at).with_y(0.0).normalize_or_zero();
            (at + back * SHORT_OF_SHORE).with_y(sea)
        } else {
            at
        };
        // Far, by road.
        // Racing in a vehicle: straight at the checkpoint, no roads and no
        // ways round (the races' legs give seconds, not minutes: OilCon005
        // round 35 never came within 93 m of its second checkpoint by its
        // way round), while she gains on it; short of that for
        // [`RACE_STRAIGHT_FOR`] (a wall, a house in the way: ChiCon008
        // round 36 stood 19 s against one 103 m from its twelfth), round
        // what is in the way, not by road.
        let racing = self.racing() && driving.is_some();
        // Not straight into what stands in the way, though (MecCon001
        // round 6: the Monster Truck ran into the mine's boulders at up to
        // 25 m/s, three times in 40 s, and lost the race).
        let rock = racing
            .then(|| driving.and_then(|i| game.scene.vehicles.get(i)))
            .flatten()
            .and_then(|v| solid_ahead(&game.scene.world, v, pos, at, race_look(speed)));
        if let Some(o) = rock
            && self.clock - self.rock_logged > LOG_ROCK
        {
            self.rock_logged = self.clock;
            eprintln!(
                "autoplay {:.1} s: racing, something solid ahead at {:.1} ({:.0} m off at {speed:.1} m/s): round it",
                self.clock,
                o.point,
                (o.point - pos).with_y(0.0).length()
            );
        }
        // What she would run into is kept out of from now on, as what she
        // stuck on is, so her way goes round it before she touches it
        // (#814's 11-27 check: the mine's boulders, objects 42914 and
        // 42915, seen 23 m off at 15 m/s and run into all the same; she
        // stalled wedged on them, 2 of 4 wheels down, and lost the race).
        if let Some(o) = rock
            && let Some((lo, hi)) = keep_off_box(&o, Vec2::new(at.x, at.z))
            && !avoided(&self.avoid, lo, hi)
        {
            eprintln!(
                "autoplay {:.1} s: keeping out of what stands ahead ({lo:.0} to {hi:.0}) from now on",
                self.clock
            );
            self.avoid.push((lo, hi));
            self.way = None;
        }
        let rock = rock.is_some();
        // On a way round already, she keeps to it until nothing solid
        // stands on the straight line all the way to the checkpoint, not
        // only within her look ahead: turned from the rock she no longer
        // saw it, dropped her way, aimed at the checkpoint again and ran
        // into the next (MecCon001 on the 12-15 nightly: 233 sightings,
        // 19 ways planned and 36 hops, most in one rock field).
        let flat = (at - pos).with_y(0.0).length();
        let round = racing
            && !rock
            && self.way.as_ref().is_some_and(|w| {
                // Not the last checkpoint's way.
                w.route.goal.distance(at) <= REPLAN_MOVED
                    && worth_going_round(w.route.reaches, w.route.remaining(pos), flat)
            })
            && driving
                .and_then(|i| game.scene.vehicles.get(i))
                .is_some_and(|v| solid_ahead(&game.scene.world, v, pos, at, flat).is_some());
        if round && self.clock - self.round_logged > LOG_WAY {
            self.round_logged = self.clock;
            eprintln!(
                "autoplay {:.1} s: racing, keeping to her way round what stands before the checkpoint ({flat:.0} m off)",
                self.clock
            );
        }
        if racing && !rock && !round && self.clock - self.best.1 < RACE_STRAIGHT_FOR {
            self.way = None;
            return at;
        }
        let laden = driving.is_some_and(|i| game.scene.props.carrying(i));
        let place = at;
        let at = if boat || racing {
            at
        } else {
            self.by_road(game, pos, at, laden)
        };
        let straight = (at - pos).with_y(0.0).length();
        if straight_at_it(straight, laden && at != place) {
            self.way = None;
            return at;
        }
        // Driving, planned again as soon as a vehicle comes to stand near
        // her (PirCon004 round 77: a fuel trailer the scripts put on her
        // road, run into before the way was planned again).
        let standing = match driving {
            Some(i) => standing_near(game, i, pos, STANDING_FRESH),
            None => Vec::new(),
        };
        let stale = self.way.as_ref().is_none_or(|w| {
            w.driving != driving.is_some()
                || w.route.goal.distance(at) > REPLAN_MOVED
                || self.clock - w.planned > REPLAN
                || (self.clock - w.planned > REPLAN_SOONEST
                    && standing.iter().any(|j| !w.standing.contains(j)))
        });
        if stale && let Some(world) = game.scene.world.as_ref() {
            let mover = match driving.and_then(|i| game.scene.vehicles.get(i)) {
                Some(v) => Mover {
                    cell: DRIVE_CELL,
                    steepest: if v.spec.tracked { ON_TRACKS } else { ON_WHEELS },
                    wades: false,
                    skip: v.id,
                    afloat: v.spec.is_boat().then(|| keel_depth(&v.spec) + UNDER_KEEL),
                },
                None => Mover {
                    cell: FOOT_CELL,
                    steepest: ON_FOOT,
                    wades: true,
                    skip: None,
                    afloat: None,
                },
            };
            let sea = world.settings.sea_level.max(WATERLINE);
            // Driving, she keeps out of what she stuck on, and round the
            // vehicles standing near (PirCon004 rounds 63-70: her way ran
            // through a parked fuel trailer, which wrecked her truck).
            let avoid: Vec<(Vec2, Vec2)> = match driving {
                Some(i) => self
                    .avoid
                    .iter()
                    .copied()
                    .chain(parked_near(game, i, pos).into_iter().filter(|&(lo, hi)| {
                        // Not one standing where she is going.
                        let goal = Vec2::new(at.x, at.z);
                        !(goal.cmpge(lo).all() && goal.cmple(hi).all())
                    }))
                    .collect(),
                None => Vec::new(),
            };
            let route = Route::plan_avoiding(&world.physics, mover, (pos, at), sea, &avoid);
            if (!route.reaches || route.length() > straight * ROUNDABOUT)
                && self.clock - self.way_logged > LOG_WAY
            {
                self.way_logged = self.clock;
                let end = route.points.last().copied().unwrap_or(pos);
                let short = (route.goal - end).with_y(0.0).length();
                let how = if route.reaches {
                    format!(
                        "goes round: {:.0} m, not {straight:.0} m straight",
                        route.length()
                    )
                } else if short < 0.5 {
                    "is not found: no step brings her nearer, so straight at it".to_owned()
                } else {
                    format!(
                        "is not found: {:.0} m of way ends {short:.0} m short",
                        route.length()
                    )
                };
                eprintln!(
                    "autoplay {:.1} s: the way to {} from {pos:.0} {how}, by {} points",
                    self.clock,
                    self.what,
                    route.points.len()
                );
            }
            // Headway is measured along the new way from here on.
            let left = route.remaining(pos);
            if left > self.best.0 + 1.0 {
                self.best.0 = left;
            }
            self.way = Some(Way {
                route,
                planned: self.clock,
                driving: driving.is_some(),
                standing,
            });
        }
        let Some(way) = &mut self.way else {
            return at;
        };
        let ahead = (LOOK_AHEAD + speed.abs() * LOOK_TIME).min(LOOK_MOST);
        let (toward, off) = way.route.steer(pos, ahead);
        if off > STRAYED {
            self.way = None;
        }
        toward
    }

    /// How far she has still to go from `pos` to `at`, metres: along her
    /// way, else straight.
    fn left_to_go(&self, pos: Vec3, at: Vec3) -> f32 {
        self.way.as_ref().map_or_else(
            || (at - pos).with_y(0.0).length(),
            |w| w.route.remaining(pos),
        )
    }

    /// Measures headway afresh: a new goal, after a hop.
    fn fresh_headway(&mut self) {
        self.best = (f32::INFINITY, self.clock);
        self.moved = None;
    }

    /// Seconds since she last made headway that counts towards the hop.
    fn since_moved(&self) -> f32 {
        self.clock - self.moved.map_or(self.best.1, |(_, at)| at)
    }

    /// The use key, once a [`PRESS_GAP`]: stopped first when driving.
    fn press(&mut self, speed: f32) -> Intent {
        if speed.abs() > 1.0 {
            return Intent {
                hold_jump: true,
                ..Intent::default()
            };
        }
        let press = self.pressed > PRESS_GAP;
        if press {
            self.pressed = 0.0;
        }
        Intent {
            use_pressed: press,
            hold_jump: true,
            ..Intent::default()
        }
    }

    /// Whether she can get out of vehicle `i` where it is: anything on
    /// land, a boat not over deep water ([`Self::can_leave`]).
    fn may_get_out(&self, game: &Game, i: usize) -> bool {
        game.scene
            .vehicles
            .get(i)
            .is_some_and(|v| !v.spec.is_boat())
            || self.can_leave(game, i)
    }

    /// Whether vehicle `i` is a boat she can get out of where it is (not
    /// over deep water).
    fn can_leave(&self, game: &Game, i: usize) -> bool {
        let (Some(world), Some(v)) = (&game.scene.world, game.scene.vehicles.get(i)) else {
            return false;
        };
        v.spec.is_boat() && can_get_out(&world.physics, v)
    }

    /// Keeps track of how close she has come to `at` (`d` metres off, on
    /// her way): short of headway she sidesteps and jumps, long short of it
    /// she hops ahead (true then: nothing more this tick).
    fn headway(&mut self, game: &mut Game, at: Vec3, d: f32) -> bool {
        if d < self.best.0 - 1.0 {
            self.best = (d, self.clock);
            let here = game.focus();
            if self
                .moved
                .is_none_or(|(was, _)| was.distance(here) > HEADWAY_MOVE)
            {
                self.moved = Some((here, self.clock));
            }
            return false;
        }
        let stuck = self.clock - self.best.1;
        if self.arrived.is_some() {
            return false;
        }
        let still = self.since_moved();
        // A boat aground hops sooner: a race's gate waits no 25 s
        // (GurCon003 round 85 ran aground on a sandbar; its timer ran out
        // 16 s on).
        let afloat = game
            .scene
            .player
            .as_ref()
            .and_then(|p| p.driving)
            .and_then(|i| game.scene.vehicles.get(i))
            .is_some_and(|v| v.spec.is_boat());
        // So does one on foot stuck short of a place close by: the timed
        // ranges' points lie behind their counters (PmcCon033 round 9: 31
        // s of its 90 s lost 36 m short of the pistol range's second).
        let near = game
            .scene
            .player
            .as_ref()
            .is_some_and(|p| p.driving.is_none())
            && self
                .goal_at()
                .is_some_and(|at| at.distance(game.focus()) < HOP_NEAR);
        // Racing, at the wheel: the race's seconds are what she has.
        let racing = self.racing()
            && game
                .scene
                .player
                .as_ref()
                .is_some_and(|p| p.driving.is_some());
        if still > hop_after(afloat, near, racing) {
            // Stuck driving close to the place, or stuck driving a second
            // time on the way there (round 26: a truck hopped a few metres
            // at a time for 370 s, 165 m off): on foot from here. Not
            // with goods riding on her vehicle: they are what she brings
            // there (PirCon002's rum, left 162 m short in round 43); the
            // vehicle hops on with them instead.
            let driving = game.scene.player.as_ref().and_then(|p| p.driving);
            let near = (at - game.focus()).with_y(0.0).length() < RIDE_FOR;
            // Nor in a boat: off it she is in the sea, and a race is lost
            // (PirCon001 round 98 got off her jetski 58 m from a gate).
            // Nor in a race: on foot it is lost (the next leg's seconds
            // run out while she walks).
            if let Some(i) = driving
                && (near || self.drive_hops > 0)
                && !afloat
                && !racing
                && !game.scene.props.carrying(i)
                && game
                    .scene
                    .world
                    .as_ref()
                    .is_none_or(|w| can_get_out(&w.physics, &game.scene.vehicles[i]))
            {
                eprintln!(
                    "autoplay {:.1} s: no headway driving for {still:.0} s, {d:.0} m off: getting out",
                    self.clock
                );
                if !self.stalled_rides.contains(&i) {
                    self.stalled_rides.push(i);
                }
                self.leave = true;
                self.fresh_headway();
                return false;
            }
            // Ahead along her way, else (a way that ends where she is:
            // round 86 hopped her 2 m twice by gate 1, to the floor she
            // was on) straight at the place.
            let from = game.focus();
            let to = self
                .way
                .as_mut()
                .map(|w| w.route.steer(from, HOP).0)
                .filter(|to| (*to - from).with_y(0.0).length() >= HOP_LEAST)
                .unwrap_or(at);
            // The next road point instead of a hop, unless she hasn't
            // moved since she last passed one over for want of headway:
            // then what holds her is where she is, not the point (story
            // run b3r: the Valiant against the PMC HQ's building at the
            // B1 start, 40 points passed over in 1000 s without a hop).
            let here = game.focus();
            if passes_again(self.passed_at, here, PASS_MOVED) && self.pass_road_point("no headway")
            {
                self.passed_at = Some(here);
                self.fresh_headway();
                return true;
            }
            self.passed_at = None;
            if driving.is_some() {
                self.drive_hops += 1;
            }
            self.hop(game, to, still);
            return true;
        }
        if stuck > STUCK && self.sidestep.is_none() && (stuck % STUCK) < 0.05 {
            self.side = if self.side > 0.0 { -1.0 } else { 1.0 };
            self.sidestep = Some((self.side, SIDESTEP));
        }
        false
    }

    /// Moves her (and what she drives) up to [`HOP`] metres towards `at`,
    /// onto the ground there; a boat, onto water deep enough near there
    /// (else she gets out of it, onto the ground).
    /// Heading for a road point on her way by road that she can't get to
    /// (`why`): the next one on is hers instead of a hop, while one is
    /// left. Whether she passed one over.
    fn pass_road_point(&mut self, why: &str) -> bool {
        let Some(road) = &self.road_way else {
            return false;
        };
        let Some(i) = road.head.filter(|&i| i < road.points.len()) else {
            return false;
        };
        eprintln!(
            "autoplay {:.1} s: {why}: road point {} of {} out of reach from here: the next one on",
            self.clock,
            i + 1,
            road.points.len()
        );
        self.road_skip = true;
        true
    }

    /// The vehicle she is going to get into, if she is.
    pub fn going_for(&self) -> Option<usize> {
        match self.goal {
            Some(Goal::Board(i)) => Some(i),
            _ => None,
        }
    }

    pub fn hop(&mut self, game: &mut Game, at: Vec3, stuck: f32) {
        let from = game.focus();
        // Not back where the last hop started from where it ended: the
        // way she heads for can't be got to from here, so the next road
        // point is hers instead of a hop. With no road point to go on to she
        // does hop back: nightly 12-15's VzaCon001 was put down wedged in
        // the rocks and, the hop back refused every 20 s, stood there 634 s.
        let road_on = self
            .road_way
            .as_ref()
            .is_some_and(|r| r.head.is_some_and(|i| i < r.points.len()));
        let flat_to = from
            + (at - from).with_y(0.0).normalize_or_zero()
                * (at - from).with_y(0.0).length().min(HOP);
        if let Some((a, b)) = oscillation(&self.hops, from, flat_to, road_on) {
            eprintln!(
                "autoplay {:.1} s: stalled: oscillating between {a:.1} and {b:.1} ({} hops): no hop back; the next road point instead",
                self.clock,
                self.hops.len()
            );
            self.road_skip = true;
            self.fresh_headway();
            return;
        }
        let flat = (at - from).with_y(0.0);
        // Not onto what she is blowing up (round 20's AllCon003: hopped onto
        // the last AA gun, too close to fire and stuck on it 2000 s).
        // Kept off the thing itself, not off the point of her way hopped to
        // (round 29's AllCon002: a point 15 m on, 376 m from the boat, and
        // 56 hops of 0 m).
        let room = match self.goal {
            Some(Goal::Blast { at: t, .. }) => {
                (t - from).with_y(0.0).length() - (BLAST_RANGE.0 + 5.0)
            }
            _ => f32::INFINITY,
        };
        let step = flat.length().min(HOP).min(room.max(0.0));
        let mut to = from + flat.normalize_or_zero() * step;
        // Already nearer than that (round 36's AllCon002: 5 m from the third
        // boat, hopped straight down to the riverbed 25 times): out to it.
        if let Some(Goal::Blast { at: t, .. }) = self.goal
            && room < 0.0
        {
            to = from + (from - t).with_y(0.0).normalize_or(Vec3::X) * (-room).min(HOP);
        }
        // The ride she is after, if she is a hop from it.
        let by_ride = match self.goal {
            Some(Goal::Board(i)) => vehicle_at(game, i)
                .filter(|m| m.w_axis.truncate().distance(from) < HOP)
                .map(|_| i),
            _ => None,
        };
        let (Some(world), Some(p)) = (&mut game.scene.world, &mut game.scene.player) else {
            return;
        };
        // Onto the ground by the way's height there (the floor under a
        // roof), else the highest there is.
        let ground = |physics: &Physics, to: Vec3| {
            let near = Vec3::new(to.x, at.y + HOP_ABOVE, to.z);
            let high = Vec3::new(to.x, to.y.max(at.y) + 80.0, to.z);
            physics
                .cast_ray(near, Vec3::NEG_Y, HOP_ABOVE + HOP_BELOW)
                .map(|(t, _)| near.y - t)
                .or_else(|| {
                    physics
                        .cast_ray(high, Vec3::NEG_Y, 400.0)
                        .map(|(t, _)| high.y - t)
                })
        };
        // On foot, not into water out of her depth, where she can't fire
        // (OilCon002 round 3: hopped into the harbour by the first post,
        // then 1500 s swimming under three soldiers' fire): shorter, else
        // as far again, to dry ground.
        let wet = |physics: &Physics, to: Vec3, y: f32| {
            physics
                .water_at(to.x, to.z)
                .is_some_and(|w| w - y > crate::player::SWIM_START)
        };
        if p.driving.is_none()
            && let Some(y) = ground(&world.physics, to)
            && wet(&world.physics, to, y)
        {
            let dir = flat.normalize_or_zero();
            let reach = (to - from).with_y(0.0).length();
            let dry = (1..=8)
                .map(|k| reach - 3.0 * k as f32)
                .filter(|&l| l > 2.0)
                .chain((1..=8).map(|k| reach + 3.0 * k as f32))
                .map(|l| from + dir * l)
                .find(|&t| ground(&world.physics, t).is_some_and(|y| !wet(&world.physics, t, y)));
            if let Some(t) = dry {
                to = t;
            }
        }
        if let Some(y) = ground(&world.physics, to) {
            to.y = y;
        }
        // On foot, not into something solid: her body where she lands
        // clear of everything ([`crate::game::EXIT_CAPSULE`], the 360's
        // own capsule for a person put down), else nearer, else no hop
        // (#1394's VzaCon001 check: hopped to [-1429.5, -21.9, 2776.8],
        // wedged in the rocks there, and never moved again in 1350 s).
        if p.driving.is_none() {
            let (r, low, high) = crate::game::EXIT_CAPSULE;
            let clear = |physics: &Physics, t: Vec3| {
                !physics.capsule_blocked_past(t, t, r, (low, high), None)
            };
            if !clear(&world.physics, to) {
                let dir = (to - from).with_y(0.0).normalize_or_zero();
                let reach = (to - from).with_y(0.0).length();
                let nearer = (1..=8)
                    .map(|k| reach - 3.0 * k as f32)
                    .filter(|&l| l > 2.0)
                    .filter_map(|l| {
                        let t = from + dir * l;
                        ground(&world.physics, t).map(|y| t.with_y(y))
                    })
                    .find(|&t| clear(&world.physics, t));
                match nearer {
                    Some(t) => to = t,
                    // The ride she is after has its door there: another
                    // ride (nightly 12-15: GurCon001 tried for 90 s at a gun
                    // truck whose door she had no room to stand at, and ran
                    // out of time 670 m short of her target).
                    None => {
                        if let Some(i) = by_ride
                            && !self.left_rides.contains(&i)
                        {
                            eprintln!(
                                "autoplay {:.1} s: no room to stand at the {}'s door: left",
                                self.clock, game.scene.vehicles[i].spec.label
                            );
                            self.left_rides.push(i);
                            self.goal = None;
                            self.fresh_headway();
                            return;
                        }
                        eprintln!(
                            "autoplay {:.1} s: no headway for {stuck:.0} s at {from:.1} ({}): no clear ground to hop to toward {to:.1}; the next road point instead",
                            self.clock, self.what
                        );
                        self.road_skip = true;
                        self.fresh_headway();
                        return;
                    }
                }
            }
        }
        let yaw = flat.x.atan2(flat.z);
        // A boat she drives, and its body.
        let boat = p
            .driving
            .filter(|&i| game.scene.vehicles[i].spec.is_boat())
            .and_then(|i| game.scene.vehicles[i].id.map(|id| (i, id)));
        match (p.driving, boat) {
            // Round 88 hopped the start boat 35 m up onto the rocks it
            // was stuck on.
            (_, Some((i, id))) => {
                let v = &mut game.scene.vehicles[i];
                eprintln!(
                    "autoplay {:.1} s: stuck driving the {}: {}",
                    self.clock,
                    v.spec.label,
                    stuck_report(world, id, v.spec.hull, self.reversing.is_some())
                );
                match afloat_near(&world.physics, &v.spec, id, from, to, yaw) {
                    Some(spot) => {
                        world.physics.remove_vehicle(id);
                        v.id = None;
                        if !place(&mut world.physics, v, spot, yaw, crate::game::Put::Rest) {
                            eprintln!(
                                "autoplay: no water to put the {} on at {spot:.1}",
                                v.spec.label
                            );
                        }
                        to = spot;
                    }
                    None => {
                        eprintln!(
                            "autoplay: no water deep enough for the {} near {to:.1}: out of it",
                            v.spec.label
                        );
                        world.physics.drive(
                            id,
                            VehicleControls {
                                parked: true,
                                ..VehicleControls::default()
                            },
                        );
                        get_out(&world.physics, v, None, p);
                        p.character.position = to + Vec3::Y * 0.1;
                        p.character.velocity = Vec3::ZERO;
                    }
                }
            }
            (Some(i), None) => {
                let v = &mut game.scene.vehicles[i];
                if let Some(id) = v.id {
                    eprintln!(
                        "autoplay {:.1} s: stuck driving the {}: {}",
                        self.clock,
                        v.spec.label,
                        stuck_report(world, id, v.spec.hull, self.reversing.is_some())
                    );
                }
                let was = v.id.and_then(|id| world.physics.vehicle_transform(id));
                if let Some(id) = v.id.take() {
                    world.physics.remove_vehicle(id);
                }
                if !place(&mut world.physics, v, to, yaw, crate::game::Put::Rest) {
                    eprintln!(
                        "autoplay: no ground to put the {} on at {to:.1}",
                        v.spec.label
                    );
                }
                // The goods aboard go with it.
                if let (Some(was), Some(now)) =
                    (was, v.id.and_then(|id| world.physics.vehicle_transform(id)))
                {
                    game.scene
                        .props
                        .shift_cargo(&mut world.physics, i, was, now);
                }
            }
            (None, _) => {
                eprintln!(
                    "autoplay {:.1} s: stuck on foot: {}",
                    self.clock,
                    foot_report(world, from, to)
                );
                p.character.position = to + Vec3::Y * 0.1;
                p.character.velocity = Vec3::ZERO;
            }
        }
        eprintln!(
            "autoplay {:.1} s: no headway for {stuck:.0} s at {from:.1} ({}): hopped to {to:.1}",
            self.clock, self.what
        );
        let brought = game.scene.people.bring_followers(to);
        if brought > 0 {
            eprintln!(
                "autoplay {:.1} s: {brought} following her hopped with her",
                self.clock
            );
        }
        self.hops.push((from, to));
        // A ride she couldn't get to is left (round 10's AllCon002 spent
        // 160 s after a WZ551 behind a wall): another or on foot.
        if let Some(Goal::Board(i)) = self.goal
            && !self.left_rides.contains(&i)
        {
            self.left_rides.push(i);
        }
        self.fresh_headway();
        self.sidestep = None;
        self.reversing = None;
        self.way = None;
    }

    /// Fallen through a hole in the island (it hadn't streamed in under
    /// her): back up on the ground.
    fn ground(&mut self, game: &mut Game) {
        let (Some(world), Some(p)) = (&game.scene.world, &mut game.scene.player) else {
            return;
        };
        if p.driving.is_some() {
            return;
        }
        let at = p.character.position;
        // Something under her: not fallen through (a roof over her head
        // doesn't count).
        if world
            .physics
            .cast_ray(at + Vec3::Y, Vec3::NEG_Y, 300.0)
            .is_some()
        {
            return;
        }
        let top = Vec3::new(at.x, at.y + 300.0, at.z);
        let Some((t, _)) = world.physics.cast_ray(top, Vec3::NEG_Y, 600.0) else {
            return;
        };
        let ground = top.y - t;
        if at.y < ground - UNDER {
            eprintln!(
                "autoplay {:.1} s: fell through at {at:.1}; back up on the ground at {ground:.1}",
                self.clock
            );
            p.character.position.y = ground + 0.1;
            p.character.velocity = Vec3::ZERO;
        }
    }

    /// Says what lies under a vehicle she drives that is falling.
    fn watch_fall(&mut self, game: &Game) {
        let (Some(p), Some(w)) = (game.scene.player.as_ref(), game.scene.world.as_ref()) else {
            return;
        };
        let Some(id) = p
            .driving
            .and_then(|i| game.scene.vehicles.get(i))
            .filter(|v| !v.spec.is_helicopter() && !v.spec.is_boat())
            .and_then(|v| v.id)
        else {
            return;
        };
        let v = w.physics.vehicle_velocity(id);
        let Some(at) = w.physics.vehicle_transform(id).map(|m| m.w_axis.truncate()) else {
            return;
        };
        // Or sunk under the ground she drives on (the ground not found
        // from 2 m over its middle, within 6 m).
        let sunk = w
            .physics
            .cast_ray_past(at + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0, id)
            .is_none();
        if (v.y > -FALLING && !sunk) || self.clock - self.fall_logged < 0.5 {
            return;
        }
        self.fall_logged = self.clock;
        let top = at + Vec3::Y * 300.0;
        eprintln!(
            "autoplay {:.1} s: her vehicle falls or sinks at {v:.1} at {at:.1}: wheels on the ground {:?}, ground under it {:?}, from 300 m over {:?}, touching {}",
            self.clock,
            w.physics.vehicle_contacts(id),
            w.physics
                .cast_ray_past(at, Vec3::NEG_Y, 100.0, id)
                .map(|h| h.0),
            w.physics
                .cast_ray_past(top, Vec3::NEG_Y, 600.0, id)
                .map(|h| top.y - h.0),
            w.physics.vehicle_touching(id).len(),
        );
    }

    /// How she is getting on, for the log.
    fn report(&self, game: &Game) {
        let Some(p) = game.scene.player.as_ref() else {
            return;
        };
        let riding = p
            .driving
            .and_then(|i| game.scene.vehicles.get(i))
            .map(|v| format!("driving the {}", v.spec.label));
        // What may hold her still (round 97's tank stood 125 s).
        let mut holding = String::new();
        if let Some(since) = self.arrived {
            holding += &format!("; there {:.0} s", self.clock - since);
        }
        if game.support.busy() {
            holding += &format!("; support {:?}", game.support.phase);
        }
        // Why a fight goes on without rounds (OilCon002 rounds 1-2).
        if self.blocked > 0.0 || self.steady > 0.0 || self.vantage.is_some() {
            holding += &format!(
                "; aim steady {:.1} s, blocked {:.1} s, vantage {:?}, {} tried",
                self.steady,
                self.blocked,
                self.vantage.map(|(_, s)| s),
                self.tried.len()
            );
            if let Some(Goal::Shoot(i)) = self.goal
                && let Some(n) = game.scene.people.npcs.get(i)
            {
                holding += &format!(", target at {:.1}", n.character.position);
            }
        }
        eprintln!(
            "autoplay {:.1} s: at {:.1}, {}, health {:.0}, rifle rounds {}, {}; closest {:.0} m, {:.0} s ago; {} hops{holding}; {}",
            self.clock,
            game.focus(),
            riding.unwrap_or_else(|| "on foot".to_owned()),
            game.combat.hp,
            game.combat.rifle_rounds.total(),
            self.what,
            self.best.0,
            self.since_moved(),
            self.hops.len(),
            game.scene.people.fight_summary()
        );
        eprintln!(
            "autoplay tally {:.1} s: {}; {}; {}",
            self.clock,
            game.combat.tally.line(game.combat.fired.total()),
            game.scene.people.idle.line(),
            game.combat.shots_line()
        );
        eprintln!(
            "autoplay checks {:.1} s: {}; arrived {:?}, blocked {:.1} s, steady {:.1} s, landed {}",
            self.clock,
            game.scene.people.checks.line(),
            self.arrived.map(|t| self.clock - t),
            self.blocked,
            self.steady,
            p.landed
        );
    }

    /// A summary for the end of the run.
    pub fn summary(&self) -> String {
        format!(
            "{:.1} s played, {} hops{}",
            self.clock,
            self.hops.len(),
            self.hops
                .iter()
                .map(|(a, b)| format!("; {a:.0} to {b:.0}"))
                .collect::<String>()
        )
    }
}

/// Whether she wants what lies at `p`: a weapon she doesn't carry (one
/// she left herself only once what took its place is spent), or
/// ammunition or health she would take walking over it (its template's
/// `Pickup` records for the weapons she carries, with room for them). A
/// rifle lying there (a dead soldier's `Assault Rifle`) she wants only for
/// the rounds she would take walking over it: she keeps her own.
fn wanted(templates: &Templates, combat: &Combat, p: &crate::flights::Pickup) -> bool {
    match p.what.weapon {
        Some(w) if p.from == 0 => combat.second != Some(w) && !combat.second_loaded(),
        Some(w) if w != Weapon::Rifle => combat.second != Some(w),
        // A rifle she doesn't carry gives nothing short of taking it up.
        Some(_)
            if crate::mission::offer(templates, combat, &p.what)
                == crate::mission::Offer::Equip =>
        {
            false
        }
        _ => {
            let refill = crate::mission::refill(templates, combat, &p.what);
            combat.can_use(refill, p.what.health)
        }
    }
}

/// A spot she can stand on and see `target` from: on `rings` round it,
/// with ground under it and nothing between eye height there and `short`
/// of the target, not within a few metres of one already `tried`; of the
/// nearest ring with any, the one closest to `from`, preferring ground
/// about as high as hers.
fn vantage(
    physics: &Physics,
    target: Vec3,
    from: Vec3,
    tried: &[Vec3],
    rings: &[f32],
    short: f32,
) -> Option<Vec3> {
    let mut best: Option<(f32, Vec3)> = None;
    for &r in rings {
        for k in 0..24 {
            let a = k as f32 * std::f32::consts::TAU / 24.0;
            let (x, z) = (target.x + r * a.sin(), target.z + r * a.cos());
            let top = Vec3::new(x, target.y.max(from.y) + 30.0, z);
            let Some((d, n)) = physics.cast_ray(top, Vec3::NEG_Y, 120.0) else {
                continue;
            };
            let spot = Vec3::new(x, top.y - d, z);
            // Flat enough, out of the water, and not one tried.
            if n.y < 0.7 || spot.y < WATERLINE + 0.3 || tried.iter().any(|t| t.distance(spot) < 4.0)
            {
                continue;
            }
            let eye = spot + Vec3::Y * 1.6;
            let (dir, len) = ((target - eye).normalize_or_zero(), target.distance(eye));
            // Short of the target's own body.
            if physics.cast_ray(eye, dir, (len - short).max(0.0)).is_some() {
                continue;
            }
            let climb = (spot.y - from.y).abs();
            let cost = from.distance(spot) + if climb > VANTAGE_CLIMB { 100.0 } else { 0.0 };
            if best.is_none_or(|(c, _)| cost < c) {
                best = Some((cost, spot));
            }
        }
        if best.is_some_and(|(c, _)| c < 100.0) {
            break;
        }
    }
    best.map(|(_, s)| s)
}

/// Where a laser from `eye` can end nearest the middle of what stands at
/// `middle`, across the ground: within [`NUKE_NEAR`] of it, on the first
/// thing the beam meets.
fn nuke_mark(physics: &Physics, eye: Vec3, middle: Vec3) -> Option<Vec3> {
    let flat = |a: Vec3| a.with_y(0.0).distance(middle.with_y(0.0));
    let mut best: Option<Vec3> = None;
    for up in 0..16 {
        for across in -2..=2 {
            let side = (middle - eye)
                .with_y(0.0)
                .normalize_or(Vec3::X)
                .cross(Vec3::Y);
            let to = middle + Vec3::Y * (4.0 * up as f32 + 1.0) + side * (4.0 * across as f32);
            let dir = (to - eye).normalize_or_zero();
            let Some((d, _)) = physics.cast_ray(eye, dir, to.distance(eye) + NUKE_NEAR) else {
                continue;
            };
            let end = eye + dir * d;
            if flat(end) < NUKE_NEAR - 1.0 && best.is_none_or(|b| flat(end) < flat(b)) {
                best = Some(end);
            }
        }
    }
    best
}

/// Where a laser from `eye` can end on the body of what fills `bounds` (its
/// box in the world), nearest its middle across the ground: the first thing
/// the beam meets is `on` it.
fn body_mark(
    physics: &Physics,
    eye: Vec3,
    (lo, hi): (Vec3, Vec3),
    on: &dyn Fn(Vec3) -> bool,
) -> Option<Vec3> {
    let middle = (lo + hi) / 2.0;
    let half = (hi - lo) / 2.0;
    let flat = |a: Vec3| a.with_y(0.0).distance(middle.with_y(0.0));
    let side = (middle - eye)
        .with_y(0.0)
        .normalize_or(Vec3::X)
        .cross(Vec3::Y);
    // The box's half width as seen from there.
    let wide = side.x.abs() * half.x + side.z.abs() * half.z;
    let mut best: Option<Vec3> = None;
    for up in [0.0, 0.4, -0.4, 0.8, -0.8] {
        for across in [0.0, 0.3, -0.3, 0.6, -0.6] {
            let to = middle + Vec3::Y * (half.y * up) + side * (wide * across);
            let dir = (to - eye).normalize_or_zero();
            let Some((d, _)) = physics.cast_ray(eye, dir, to.distance(eye) + half.length()) else {
                continue;
            };
            let end = eye + dir * d;
            if on(end) && best.is_none_or(|b| flat(end) < flat(b)) {
                best = Some(end);
            }
        }
    }
    best
}

/// The menu's line with a bunker buster on it, if she holds one and it is
/// what `target` needs ([`only_buster`]).
fn buster_for(game: &Game, target: u32) -> Option<usize> {
    let world = game.scene.world.as_ref()?;
    let template = game.scene.props.get(target)?.0.template;
    if !only_buster(&world.index.template_db, template) {
        return None;
    }
    let entries = game.support.entries();
    entries
        .iter()
        .position(|e| matches!(e, Entry::Stocked(s) if s.key == "bunkerbuster"))
}

/// Whether only a bunker buster wears `template`'s things down: it has
/// health to lose, and its damage row takes the `BunkerBuster` kind and
/// none of what her weapons and the other strikes do. Recovered data:
/// JetCon001's bunker is of the row `Bunker`, which takes that kind alone;
/// the row `Building` takes others too (docs/fidelity/damage.md).
fn only_buster(db: &Templates, template: u32) -> bool {
    const OTHERS: [&str; 10] = [
        "Bullet",
        "BulletLarge",
        "BulletAM",
        "Rocket",
        "RocketLarge",
        "Explosion",
        "ExplosionLarge",
        "Airstrike",
        "Car",
        "Tank",
    ];
    let (Some(d), Some(&row), Some(table)) = (
        db.durability.get(&template),
        db.modifiers.get(&template),
        db.damage.as_ref(),
    ) else {
        return false;
    };
    let takes = |kind: &str| {
        table
            .scale(row, m2_assets::name_hash(kind))
            .is_some_and(|s| s > 0.0)
    };
    !d.invincible && d.health > 0.0 && takes("BunkerBuster") && !OTHERS.iter().any(|k| takes(k))
}

/// Whether she swims on, `d` metres (flat) from what she is to call a
/// strike on, the bank she could get out at `bank` metres from it (`None`:
/// none by her): getting out only helps where the call reaches from
/// (`reach` metres).
fn swims_on(d: f32, bank: Option<f32>, reach: f32) -> bool {
    d > reach || bank.is_none_or(|b| b > reach)
}

/// The spot nearest `from` on [`NUKE_RINGS`] round `middle` that `fits` and
/// has a `mark` for the beam from her eyes there, on flat dry ground (her
/// own level first), not near one `tried`.
fn nuke_spot(
    physics: &Physics,
    middle: Vec3,
    from: Vec3,
    tried: &[Vec3],
    fits: &dyn Fn(Vec3) -> bool,
    mark: &dyn Fn(Vec3) -> Option<Vec3>,
) -> Option<Vec3> {
    let mut best: Option<(f32, Vec3)> = None;
    for r in NUKE_RINGS {
        for k in 0..36 {
            let a = k as f32 * std::f32::consts::TAU / 36.0;
            let top = Vec3::new(
                middle.x + r * a.sin(),
                middle.y.max(from.y) + 30.0,
                middle.z + r * a.cos(),
            );
            let Some((d, n)) = physics.cast_ray(top, Vec3::NEG_Y, 120.0) else {
                continue;
            };
            let spot = top - Vec3::Y * d;
            if n.y < 0.7 || spot.y < WATERLINE + 0.3 || tried.iter().any(|t| t.distance(spot) < 4.0)
            {
                continue;
            }
            let climb = (spot.y - from.y).abs();
            let cost = from.distance(spot) + if climb > VANTAGE_CLIMB { 100.0 } else { 0.0 };
            if best.is_none_or(|(c, _)| cost < c)
                && fits(spot)
                && mark(spot + Vec3::Y * 1.6).is_some()
            {
                best = Some((cost, spot));
            }
        }
    }
    best.map(|(_, s)| s)
}

/// A spot on her own level she can shoot `target` from with her rifle:
/// on [`PERCH_RINGS`] round `from`, with ground under it no more than
/// [`PERCH_LEVEL`] above or below hers and all the way to it (no drop
/// off her roof between), nothing in her way there, within every region
/// of `keep`, not within 2 m of a spot `tried`, and nothing between eye
/// height there and the target's own body. Of the nearest ring with any,
/// the one nearest the target.
fn perch(
    physics: &Physics,
    targets: &[Vec3],
    from: Vec3,
    tried: &[Vec3],
    keep: &[Keep],
) -> Option<Vec3> {
    let target = *targets.first()?;
    // Her level's ground at (x, z), if there is some.
    let ground = |x: f32, z: f32| {
        let top = Vec3::new(x, from.y + PERCH_LEVEL + 0.5, z);
        physics
            .cast_ray(top, Vec3::NEG_Y, 2.0 * PERCH_LEVEL + 0.5)
            .filter(|&(_, n)| n.y >= 0.7)
            .map(|(d, _)| Vec3::new(x, top.y - d, z))
    };
    for &r in &PERCH_RINGS {
        let mut best: Option<(f32, Vec3)> = None;
        for k in 0..24 {
            let a = k as f32 * std::f32::consts::TAU / 24.0;
            let Some(spot) = ground(from.x + r * a.sin(), from.z + r * a.cos()) else {
                continue;
            };
            if tried.iter().any(|t| t.distance(spot) < 2.0) || !keep.iter().all(|k| k.holds(spot)) {
                continue;
            }
            // The way there: ground at every stride, nothing at her middle.
            let steps = (r / PERCH_STRIDE).ceil() as usize;
            let floor = (1..steps).all(|i| {
                let q = from.lerp(spot, i as f32 / steps as f32);
                ground(q.x, q.z).is_some()
            });
            let waist = from + Vec3::Y * 1.0;
            let to = spot + Vec3::Y * 1.0;
            if !floor
                || physics
                    .cast_ray(waist, (to - waist).normalize_or_zero(), waist.distance(to))
                    .is_some()
            {
                continue;
            }
            // Any part of it in sight from there (PmcCon034, the 11-27
            // check of #812: from the HQ roof no spot saw the 19th
            // statue's foot, the one point tried, for 590 s).
            let eye = spot + Vec3::Y * 1.6;
            let seen = targets.iter().any(|&t| {
                let (dir, len) = ((t - eye).normalize_or_zero(), t.distance(eye));
                physics.cast_ray(eye, dir, (len - 1.5).max(0.0)).is_none()
            });
            if !seen {
                continue;
            }
            let cost = spot.distance(target);
            if best.is_none_or(|(c, _)| cost < c) {
                best = Some((cost, spot));
            }
        }
        if let Some((_, s)) = best {
            return Some(s);
        }
    }
    None
}

/// Whether the anti-air `up` that turned down a call on `target` is cleared
/// first: some is known, `target` is no such gun itself, and it is one of the
/// `marks`, which she comes back to.
fn clears_first(up: &[(u32, Vec3)], marks: &[Mark], target: u32) -> bool {
    !up.is_empty()
        && up.iter().all(|a| a.0 != target)
        && marks.iter().any(|m| m.target == target && m.alive)
}

/// Which of the anti-air `up` she goes for from `here`: the one she is on,
/// else the nearest; not one `passed` over while another is left.
fn gun_to_clear(
    up: &[(u32, Vec3)],
    here: Vec3,
    goal: &Option<Goal>,
    passed: impl Fn(u32) -> bool,
) -> Option<(u32, Vec3)> {
    let on = |a: &(u32, Vec3)| matches!(goal, Some(Goal::Blast { target, .. }) if *target == a.0);
    up.iter()
        .min_by(|a, b| {
            let key = |a: &(u32, Vec3)| (passed(a.0), !on(a));
            key(a)
                .cmp(&key(b))
                .then(a.1.distance(here).total_cmp(&b.1.distance(here)))
        })
        .copied()
}

/// Whether `at` is far enough from `here` to take a ride there
/// ([`RIDE_FOR`]): on the flat, as she gets out to call a strike
/// ([`CALL_FROM`]) and when stuck driving. By the full distance she took
/// her car for ChiCon002's bridge, 71 m off and 118 m down, and got out
/// of it to call the bomb, by turns to the time limit. Bot tuning
/// (invented).
fn worth_a_ride(here: Vec3, at: Vec3) -> bool {
    (at - here).with_y(0.0).length() > RIDE_FOR
}

/// Whether she may call support on `target`: not on one a call was
/// turned down for (the scripts' anti-air test, [`Autoplay::support_denied`]).
fn may_strike(denied: &[u32], target: u32) -> bool {
    !denied.contains(&target)
}

/// Whether the delivery to place `dest` names nothing to bring there as
/// yet. A place with no delivery read isn't known to.
fn nothing_to_bring(deliveries: &[Delivery], dest: u32) -> bool {
    deliveries
        .iter()
        .find(|d| d.dest == dest)
        .is_some_and(|d| d.targets.is_empty())
}

/// The scripts' delivery she holds to call in at a place, if any.
fn held_delivery(game: &Game) -> Option<String> {
    game.support.entries().into_iter().find_map(|e| match e {
        Entry::Stocked(s) if is_place_delivery(&s.key) => Some(s.key.clone()),
        _ => None,
    })
}

/// Whether the support item `key` is a load the scripts want at a place
/// (OilCon002's "OilCon002_Delivery"), not soldiers for her.
fn is_place_delivery(key: &str) -> bool {
    key.ends_with("Delivery") && !key.starts_with("SoldierDelivery")
}

/// What she does first towards calling in a strike: driving, gets there
/// in her vehicle; swimming, gets out of the water (she can't call support
/// from it: AllCon003 on #631's check trod water 950 s by its third AA
/// gun, the support menu up and down); else the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StrikeStep {
    Drive,
    OutOfWater,
    Call,
}

/// What she does, on foot and out of the water, while no strike is to be
/// called yet: going into calling range, or watching where it is to come
/// down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StrikeWait {
    Approach,
    Watch,
}

/// [`StrikeWait`] at `d` metres (flat) from the target: with a strike on
/// its way (`inbound`) or just called (`calling`) she watches; with none
/// in her menu (`has_line` false) and beyond [`CALL_FROM`]'s far end she
/// approaches, as she would with one.
fn strike_wait(d: f32, inbound: bool, calling: bool, has_line: bool) -> StrikeWait {
    if !inbound && !calling && !has_line && d > CALL_FROM.1 {
        StrikeWait::Approach
    } else {
        StrikeWait::Watch
    }
}

fn strike_step(driving: bool, swimming: bool) -> StrikeStep {
    if driving {
        StrikeStep::Drive
    } else if swimming {
        StrikeStep::OutOfWater
    } else {
        StrikeStep::Call
    }
}

/// Where she can climb out of the water nearest `at`: ground on
/// [`LANDING_RINGS`] round her, flat enough, no deeper than she can stand
/// in and no more than [`SPOT_RISE`] over the water (round 27's AllCon002:
/// in the river under a bank 18 m high, she swam there 2000 s). Of the
/// nearest ring with any, the one closest to `toward`.
fn landing(physics: &Physics, at: Vec3, toward: Vec3, tried: &[Vec3]) -> Option<Vec3> {
    let ground = |x: f32, z: f32, water: f32| {
        let top = Vec3::new(x, water + 30.0, z);
        physics
            .cast_ray(top, Vec3::NEG_Y, 60.0)
            .map(|(d, n)| (top.y - d, n))
    };
    LANDING_RINGS.iter().find_map(|&r| {
        (0..24)
            .filter_map(|k| {
                let a = k as f32 * std::f32::consts::TAU / 24.0;
                let (x, z) = (at.x + r * a.sin(), at.z + r * a.cos());
                let water = physics.water_at(x, z).unwrap_or(WATERLINE).max(WATERLINE);
                let (y, n) = ground(x, z, water)?;
                let spot = Vec3::new(x, y, z);
                let rise = spot.y - water;
                // Dry: shallows she still swims in (round 30's AllCon002:
                // 1900 s from one to the next) are no way out.
                if n.y < 0.7
                    || !(LANDING_DRY..=SPOT_RISE).contains(&rise)
                    || tried.iter().any(|t| t.distance(spot) < 4.0)
                {
                    return None;
                }
                // And waded up to from her side, not a lip over deep water
                // (round 32's AllCon002: 2900 tries at banks 1 m up).
                let back = spot + (at - spot).with_y(0.0).normalize_or_zero() * LANDING_WADE;
                let (by, _) = ground(back.x, back.z, water)?;
                (water - by < LANDING_WADE_DEEP).then_some(spot)
            })
            .min_by(|a, b| a.distance(toward).total_cmp(&b.distance(toward)))
    })
}

/// Vehicle `vehicles[i]`'s model to world, if placed.
/// How far to the side (her left, +) the nearest vehicle standing still
/// within [`AHEAD_STANDING`] ahead of vehicle `i` (whose place is `m`,
/// going `speed`), or as far as it goes in [`ONCOMING_SECONDS`], and
/// within [`ONCOMING_SIDE`] of her line is, if one is (GurCon003 round 83:
/// her race boat ran into a fishing boat turning on its path at 23 m/s).
fn standing_ahead(game: &Game, i: usize, m: Mat4, speed: f32, toward: Vec3) -> Option<f32> {
    // A boat, slow to stop, looks further, and takes one crawling for
    // standing (GurCon003 rounds 84 and 86: a fishing boat at 1 to 3 m/s
    // on its path, met at 31 m/s).
    let boat = game.scene.vehicles.get(i).is_some_and(|v| v.spec.is_boat());
    let (seconds, still) = if boat {
        (BOAT_AHEAD_SECONDS, CRAWLING)
    } else {
        (ONCOMING_SECONDS, PARKED_SPEED)
    };
    let reach = AHEAD_STANDING.max(speed.abs() * seconds);
    // Along her heading, and along the line she turns onto, towards
    // where she steers (GurCon003 round 88: the fishing boat lay 19 m to
    // her side as she turned for the next gate, into it): (ahead, to her
    // left) of each.
    let here = m.w_axis.truncate().with_y(0.0);
    let forward = m
        .transform_vector3(Vec3::Z)
        .with_y(0.0)
        .normalize_or(Vec3::Z);
    let turning = (toward - here).with_y(0.0).normalize_or(forward);
    let frame = |dir: Vec3, p: Vec3| {
        let d = p.with_y(0.0) - here;
        (d.dot(dir), d.dot(Vec3::new(dir.z, 0.0, -dir.x)))
    };
    let in_way = |(z, x): (f32, f32)| z > 0.0 && z < reach && x.abs() < ONCOMING_SIDE;
    (0..game.scene.vehicles.len())
        .filter(|&j| j != i)
        .filter_map(|j| vehicle_state(game, j))
        .filter(|(_, speed)| speed.abs() <= still)
        .filter_map(|(t, _)| {
            let p = t.w_axis.truncate();
            [frame(turning, p), frame(forward, p)]
                .into_iter()
                .find(|&l| in_way(l))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, x)| x)
}

/// The vehicles other than `i` standing still within `reach` of `pos`.
fn standing_near(game: &Game, i: usize, pos: Vec3, reach: f32) -> Vec<usize> {
    (0..game.scene.vehicles.len())
        .filter(|&j| j != i)
        .filter(|&j| {
            vehicle_state(game, j).is_some_and(|(m, speed)| {
                speed.abs() <= PARKED_SPEED && m.w_axis.truncate().distance(pos) <= reach
            })
        })
        .collect()
}

/// The ground boxes (least and most corner, x and z, with [`AVOID_ROOM`]
/// round them) of the vehicles other than `i` standing still within
/// [`PARKED_NEAR`] of `pos`.
fn parked_near(game: &Game, i: usize, pos: Vec3) -> Vec<(Vec2, Vec2)> {
    (0..game.scene.vehicles.len())
        .filter(|&j| j != i)
        .filter_map(|j| {
            let (m, speed) = vehicle_state(game, j)?;
            let centre = m.w_axis.truncate();
            if speed.abs() > PARKED_SPEED || centre.distance(pos) > PARKED_NEAR {
                return None;
            }
            let (lo, hi) = game.scene.vehicles[j].model.bounds;
            let corners = [
                Vec3::new(lo.x, 0.0, lo.z),
                Vec3::new(lo.x, 0.0, hi.z),
                Vec3::new(hi.x, 0.0, lo.z),
                Vec3::new(hi.x, 0.0, hi.z),
            ]
            .map(|c| {
                let w = m.transform_point3(c);
                Vec2::new(w.x, w.z)
            });
            let least = corners.iter().fold(Vec2::splat(f32::MAX), |a, &c| a.min(c));
            let most = corners.iter().fold(Vec2::splat(f32::MIN), |a, &c| a.max(c));
            Some((
                least - Vec2::splat(AVOID_ROOM),
                most + Vec2::splat(AVOID_ROOM),
            ))
        })
        .collect()
}

/// Whether any of `crew` (each one's seat and human template) is of a
/// faction that `fights` her.
fn crew_fights(crew: &[(String, String)], fights: impl Fn(&str) -> bool) -> bool {
    crew.iter()
        .any(|(_, who)| crate::npc::faction_of(who).is_some_and(&fights))
}

/// Whether a vehicle other than `i` (whose place is `m`), its crew not
/// fighting her, going faster than [`PARKED_SPEED`] comes within [`CROSS_CLOSE`] of it in the next
/// [`CROSS_SECONDS`], each going on as it goes, where it would meet it
/// ahead of it.
fn crossing(game: &Game, i: usize, m: Mat4) -> Option<usize> {
    let physics = game.scene.world.as_ref().map(|w| &w.physics)?;
    let mine = game.scene.vehicles.get(i).and_then(|v| v.id)?;
    let here = m.w_axis.truncate().with_y(0.0);
    let v_mine = physics.vehicle_velocity(mine).with_y(0.0);
    let forward = m.transform_vector3(Vec3::Z).with_y(0.0).normalize_or_zero();
    game.scene.vehicles.iter().enumerate().position(|(j, v)| {
        let Some(id) = v.id.filter(|_| j != i) else {
            return false;
        };
        let Some(t) = physics.vehicle_transform(id) else {
            return false;
        };
        let theirs = physics.vehicle_velocity(id).with_y(0.0);
        let fights = |f: &str| game.scene.people.fights_for(f);
        if theirs.length() < PARKED_SPEED || crew_fights(&v.crew, fights) {
            return false;
        }
        let d = t.w_axis.truncate().with_y(0.0) - here;
        let closing = theirs - v_mine;
        let when = (-d.dot(closing) / closing.length_squared().max(1e-3)).clamp(0.0, CROSS_SECONDS);
        let meet = d + closing * when;
        when > 0.0 && meet.length() < CROSS_CLOSE && (d + theirs * when).dot(forward) > 0.0
    })
}

/// Of target `g` (a vehicle or a prop, standing at `at`), a point she can
/// see from `eye`: its middle, else one of its sides or its top, inside
/// its box (PmcCon034 round 10 of its thread: a palm tree hid the middle
/// of the L300 she was to destroy from all her roof). `None` for none.
fn visible_part(game: &Game, g: u32, at: Vec3, eye: Vec3) -> Option<Vec3> {
    let w = game.scene.world.as_ref()?;
    target_points(game, g, at).into_iter().find(|&p| {
        let (dir, len) = ((p - eye).normalize_or_zero(), p.distance(eye));
        w.physics.cast_ray(eye, dir, (len - 1.5).max(0.0)).is_none()
    })
}

/// Points of target `g` (a vehicle or a prop, standing at `at`) a shot may
/// be aimed at: `at`, then its box's middle, sides and top.
/// Whether `at` lies under the ground: nothing below it, and the ground
/// over it more than [`UNDER`] up (the test she is put back up by when
/// she has fallen through).
fn buried(physics: &Physics, at: Vec3) -> bool {
    if physics.cast_ray(at + Vec3::Y, Vec3::NEG_Y, 300.0).is_some() {
        return false;
    }
    let top = Vec3::new(at.x, at.y + 300.0, at.z);
    physics
        .cast_ray(top, Vec3::NEG_Y, 600.0)
        .is_some_and(|(t, _)| at.y < top.y - t - UNDER)
}

/// How far above her a pickup may lie while she swims, metres (autoplay's
/// own): a bank's height, not a deck's.
const BANK: f32 = 6.0;

/// Whether a pickup at `at` is out of a swimmer's reach overhead: she
/// would swim to and fro beneath it under fire (PmcCon002, bot night
/// 2026-12-28: two of her three deaths were under the oil rig, after
/// soldiers' grenades, `Grenade (AI)` 0x80008a0b, left on its deck 34 m
/// up). Out of the water she may go for it again.
fn over_a_swimmer(here: Vec3, at: Vec3) -> bool {
    at.y - here.y > BANK
}

/// The chest of vehicle `i`'s nearest living rider whose seat keeps
/// their body in the world (`bIsRiderVulnerable`), where her rounds
/// strike them ([`m2_engine::weapons::SeatedBody`]): its upper end, the
/// lower often being inside the hull.
fn exposed_rider(game: &Game, i: usize) -> Option<Vec3> {
    game.combat
        .rider_spots
        .iter()
        .filter(|r| r.vehicle == i && r.exposed && r.hp > 0.0)
        .map(|r| r.body.at(r.frame).0)
        .next()
}

fn target_points(game: &Game, g: u32, at: Vec3) -> Vec<Vec3> {
    let placed = game
        .scene
        .vehicles
        .iter()
        .position(|v| v.guid == Some(g) && !v.wrecked)
        .and_then(|i| Some((vehicle_at(game, i)?, game.scene.vehicles[i].model.bounds)))
        .or_else(|| game.scene.props.placed_bounds(g));
    let mut points = vec![at];
    if let Some((m, (lo, hi))) = placed {
        let (c, h) = ((lo + hi) * 0.5, (hi - lo) * 0.35);
        for d in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z, Vec3::Y] {
            points.push(m.transform_point3(c + d * h));
        }
    }
    points
}

/// Where she aims for checkpoint `gate`: [`RACE_CUT`] metres toward the
/// checkpoint after it (`next`), on the flat; the middle when there is
/// none (the finish) or it stands on the same spot.
fn race_aim(gate: Vec3, next: Option<Vec3>) -> Vec3 {
    let toward = next.map_or(Vec3::ZERO, |n| (n - gate).with_y(0.0).normalize_or_zero());
    gate + toward * RACE_CUT
}

/// How long (seconds) she goes without headway before she hops: in a
/// boat or on foot close by, [`HOP_AFTER_BOAT`]; racing at the wheel,
/// [`RACE_HOP_AFTER`] (the sooner of the two); else [`HOP_AFTER`].
fn hop_after(afloat: bool, near: bool, racing: bool) -> f32 {
    let mut after = HOP_AFTER;
    if afloat || near {
        after = after.min(HOP_AFTER_BOAT);
    }
    if racing {
        after = after.min(RACE_HOP_AFTER);
    }
    after
}

/// Whether vehicle `i` is one to look for a ride among: the scripts' own (by
/// its guid, crewed or not), or one the map or its spawners parked, which has
/// a spot and no guid, standing empty. Not the island's traffic or a
/// pursuit's car, which the port may drive with no crew listed
/// ([`Game::engine_running`]). Bot behaviour, not the game's: the use key
/// asks for no guid ([`crate::game::can_get_into`]).
fn takeable(game: &Game, i: usize) -> bool {
    game.scene.vehicles.get(i).is_some_and(|v| {
        v.guid.is_some()
            || (v.crew.is_empty()
                && (v.spec.tracked || v.spec.is_car())
                && !game.engine_running(i, v)
                && v.spot.is_some_and(|(e, ..)| !game.pursuers.owns(e)))
    })
}

/// Whether `route`, planned to a vehicle's door at `door`, ends more than
/// [`DOOR_SHORT`] from it, or found no step nearer to it at all.
fn no_way_to(route: &Route, door: Vec3) -> bool {
    let off = |p: Vec3| (p - door).with_y(0.0).length();
    !route.reaches
        && off(route.goal) <= REPLAN_MOVED
        && (route.points.last()).is_none_or(|&end| end == route.goal || off(end) > DOOR_SHORT)
}

fn vehicle_at(game: &Game, i: usize) -> Option<Mat4> {
    // A headless test has no island to drive on: a vehicle stands at its
    // spot.
    #[cfg(test)]
    if game.scene.world.is_none() {
        let spot = game.scene.vehicles.get(i)?.spot;
        return spot.map(|(_, at, _)| Mat4::from_translation(at));
    }
    let id = game.scene.vehicles.get(i)?.id?;
    game.scene.world.as_ref()?.physics.vehicle_transform(id)
}

/// And its forward speed (m/s).
fn vehicle_state(game: &Game, i: usize) -> Option<(Mat4, f32)> {
    // Headless it stands still at its spot, as for [`vehicle_at`].
    #[cfg(test)]
    if game.scene.world.is_none() {
        return Some((vehicle_at(game, i)?, 0.0));
    }
    let id = game.scene.vehicles.get(i)?.id?;
    let physics = &game.scene.world.as_ref()?.physics;
    Some((physics.vehicle_transform(id)?, physics.vehicle_speed(id)))
}

/// How far `at` lies off the heading of a vehicle at `m` (radians,
/// positive to its right), and how far away (metres).
/// Where a vehicle with goods riding on it is, within [`CARGO_CLEAR`] of
/// `at` (on the ground), if one is.
fn cargo_near(game: &Game, at: Vec3) -> Option<Vec3> {
    (0..game.scene.vehicles.len())
        .filter(|&j| game.scene.props.carrying(j))
        .filter_map(|j| vehicle_at(game, j))
        .map(|t| t.w_axis.truncate())
        .find(|c| c.with_y(0.0).distance(at.with_y(0.0)) < CARGO_CLEAR)
}

/// Whether a vehicle other than `i` (whose place is `m`, going `speed`)
/// is ahead of it within [`ONCOMING_AHEAD`] metres, or as far as it goes
/// in [`ONCOMING_SECONDS`], within [`ONCOMING_SIDE`] of its line, heading
/// the other way.
fn oncoming(game: &Game, i: usize, m: Mat4, speed: f32) -> bool {
    let reach = ONCOMING_AHEAD.max(speed.abs() * ONCOMING_SECONDS);
    let to_local = m.inverse();
    let forward = m.transform_vector3(Vec3::Z).with_y(0.0).normalize_or_zero();
    (0..game.scene.vehicles.len())
        .filter(|&j| j != i)
        .filter_map(|j| vehicle_at(game, j))
        .any(|t| {
            let l = to_local.transform_point3(t.w_axis.truncate());
            let theirs = t.transform_vector3(Vec3::Z).with_y(0.0).normalize_or_zero();
            l.z > 0.0 && l.z < reach && l.x.abs() < ONCOMING_SIDE && theirs.dot(forward) < -0.5
        })
}

fn heading_to(m: Mat4, at: Vec3) -> (f32, f32) {
    let f = m
        .transform_vector3(Vec3::Z)
        .with_y(0.0)
        .normalize_or(Vec3::Z);
    // Right-handed, +y up: right is forward turned clockwise from above.
    let right = Vec3::new(-f.z, 0.0, f.x);
    let to = (at - m.w_axis.truncate()).with_y(0.0);
    let d = to.length();
    let dir = to / d.max(1e-3);
    (dir.dot(right).atan2(dir.dot(f)), d)
}

/// The way to steer (radians off the heading, positive to the right)
/// nearest `want` that is clear for a little way, further the faster it
/// goes: rays from both front corners at bumper height, fanned out from
/// `want`. Walls, other vehicles and slopes too steep to drive up are in
/// the way; ground it can drive up isn't.
fn clear_way(
    physics: &Physics,
    id: VehicleId,
    m: Mat4,
    hull: (Vec3, Vec3),
    want: f32,
    speed: f32,
) -> f32 {
    let (lo, hi) = hull;
    let reach = (WAY_AHEAD + speed.abs() * WAY_TIME).min(WAY_MOST);
    let up = m.transform_vector3(Vec3::Y);
    let forward = m.transform_vector3(Vec3::Z);
    let clearance = |a: f32| {
        // Positive is to the right: clockwise from above.
        let dir = Quat::from_axis_angle(up, -a) * forward;
        [lo.x + 0.1, hi.x - 0.1]
            .iter()
            .map(|&x| {
                let from = m.transform_point3(Vec3::new(x, lo.y + 0.8, hi.z));
                match physics.cast_ray_past(from, dir, reach, id) {
                    Some((d, n)) if n.y < WALL => d,
                    _ => reach,
                }
            })
            .fold(reach, f32::min)
    };
    let want = want.clamp(-WAY_FAN, WAY_FAN);
    if clearance(want) >= reach {
        return want;
    }
    let mut best = (f32::NEG_INFINITY, want);
    for k in 1..=10 {
        for side in [-1.0, 1.0] {
            let a = (want + side * k as f32 * 0.15).clamp(-WAY_FAN, WAY_FAN);
            let score = clearance(a) - (a - want).abs() * 4.0;
            if score > best.0 {
                best = (score, a);
            }
        }
    }
    best.1
}

/// Where boat `spec` (body `id`), stuck at `from`, can be put afloat
/// facing `yaw` on its way to `to`: the furthest point along it, or to
/// either side of it, with water [`UNDER_KEEL`] under its keel all over its
/// hull's footprint, at the water's height.
fn afloat_near(
    physics: &Physics,
    spec: &VehicleSpec,
    id: VehicleId,
    from: Vec3,
    to: Vec3,
    yaw: f32,
) -> Option<Vec3> {
    let water = physics.water()?;
    let floor = water - keel_depth(spec) - UNDER_KEEL;
    let flat = (to - from).with_y(0.0);
    let length = flat.length();
    let ahead = flat.normalize_or_zero();
    let side = Vec3::new(ahead.z, 0.0, -ahead.x);
    let turn = Quat::from_rotation_y(yaw);
    let (lo, hi) = spec.hull;
    let footprint = [
        Vec3::ZERO,
        Vec3::new(lo.x, 0.0, lo.z),
        Vec3::new(hi.x, 0.0, lo.z),
        Vec3::new(lo.x, 0.0, hi.z),
        Vec3::new(hi.x, 0.0, hi.z),
    ];
    let open = |p: Vec3| {
        footprint.iter().all(|&q| {
            let at = p + turn * q;
            let top = Vec3::new(at.x, water + OVER_WATER, at.z);
            physics
                .cast_ray_past(top, Vec3::NEG_Y, top.y - floor, id)
                .is_none()
        })
    };
    let steps = (length / AFLOAT_STEP).ceil() as usize;
    (1..=steps)
        .rev()
        .flat_map(|k| {
            let along = from.with_y(water) + ahead * (length * k as f32 / steps as f32);
            AFLOAT_SIDES.map(|s| along + side * s)
        })
        .find(|&p| open(p))
}

/// Racing, she looks this far ahead for what stands in her way: as far as
/// she goes in [`RACE_LOOK`] seconds, at least [`RACE_LOOK_LEAST`] metres
/// (and never past the checkpoint), with a box her vehicle's width,
/// [`RACE_LOOK_HEIGHT`] metres over its bottom. Invented (was 1.5 s:
/// MecCon001 r2 found boulders 25 m off at 25 m/s, too late to go round
/// them, and ran into them).
const RACE_LOOK: f32 = 3.0;
/// Racing, she aims this far (metres) from the checkpoint's middle toward
/// the checkpoint after it, so the turn onto the next leg starts inside
/// the gate (`MrxTaskRace` passes it within its `fWidth`, 10 m: from the
/// scripts). Invented.
const RACE_CUT: f32 = 4.0;
/// Seconds between her logs of something solid ahead in a race.
const LOG_ROCK: f32 = 2.0;
const RACE_LOOK_LEAST: f32 = 15.0;
const RACE_LOOK_HEIGHT: f32 = 0.9;

/// Racing, a way round no longer than this many times the straight line
/// is kept to; a longer one is dropped as soon as she sees nothing ahead
/// (bot tuning: OilCon005 round 35 lost its race on a long way round;
/// MecCon001's ways round its rocks are 2 to 2.7 times the line).
const ROUND_MOST: f32 = 3.0;

/// Whether a way round that gets there (`reaches`) with `left` metres to
/// go is worth keeping to, the checkpoint `straight` metres off.
fn worth_going_round(reaches: bool, left: f32, straight: f32) -> bool {
    reaches && left <= straight * ROUND_MOST
}

/// The vehicle she drives, since when and when last (seconds), now that she
/// drives `i` at `now`: the same spell at the wheel as `was` unless it was
/// another vehicle or longer ago than half a second.
fn at_the_wheel(was: Option<(usize, f32, f32)>, i: usize, now: f32) -> (usize, f32, f32) {
    match was {
        Some((j, since, last)) if j == i && now - last < 0.5 => (i, since, now),
        _ => (i, now, now),
    }
}

/// How far ahead she looks at `speed` (m/s), racing.
fn race_look(speed: f32) -> f32 {
    (speed.max(0.0) * RACE_LOOK).max(RACE_LOOK_LEAST)
}

/// Where something solid other than the ground (a boulder, a wall, a
/// house, a parked vehicle) stands on the straight line from vehicle `v`
/// toward `at` within `look` metres (never past `at`), if anything does.
fn solid_ahead(
    world: &Option<m2_engine::World>,
    v: &crate::scene::ParkedVehicle,
    pos: Vec3,
    at: Vec3,
    look: f32,
) -> Option<m2_engine::path_search::Obstacle> {
    let (Some(w), Some(id)) = (world.as_ref(), v.id) else {
        return None;
    };
    let pos = w
        .physics
        .vehicle_transform(id)
        .map_or(pos, |m| m.w_axis.truncate());
    let d = (at - pos).with_y(0.0).length();
    if d < 1.0 {
        return None;
    }
    let reach = look.min(d);
    let (lo, hi) = v.spec.hull;
    let from = pos + Vec3::Y * (lo.y + RACE_LOOK_HEIGHT);
    let half = Vec3::new(((hi.x - lo.x) * 0.5).max(0.5), 0.3, 0.5);
    // Down (or up) the way the checkpoint lies, so a boulder down a slope
    // ahead is not swept over (MecCon001 round 2 of this fix: one 3 m
    // under her line at 24 m/s).
    w.physics
        .sweep_obstacle(from, from + (at - pos) * (reach / d), half, Some(id))
        .filter(|o| !o.ground)
}

/// The ground box ([`AVOID_ROOM`] round it) of what a sweep met, to be
/// kept out of: not one wider than [`AVOID_LARGEST`] (a building's
/// Whether the box `lo`..`hi` is already kept out of: its middle lies in
/// one of `avoid`'s. The same thing seen again a tick on comes out a
/// fraction of a metre different (OilCon005 on 66b0def7: one box at
/// [1809, 410]..[1822, 423] added 1,034 times over the race, each time
/// her way thrown away and planned again, until the race was lost).
fn avoided(avoid: &[(Vec2, Vec2)], lo: Vec2, hi: Vec2) -> bool {
    let mid = (lo + hi) * 0.5;
    avoid
        .iter()
        .any(|&(a, b)| mid.cmpge(a).all() && mid.cmple(b).all())
}

/// batch), nor one standing where she is going (`goal`).
fn keep_off_box(o: &m2_engine::path_search::Obstacle, goal: Vec2) -> Option<(Vec2, Vec2)> {
    let (at, turn) = o.pose;
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for k in 0..8 {
        let c = Vec3::new(
            if k & 1 == 0 { o.min.x } else { o.max.x },
            if k & 2 == 0 { o.min.y } else { o.max.y },
            if k & 4 == 0 { o.min.z } else { o.max.z },
        );
        let w = at + turn * c;
        lo = lo.min(Vec2::new(w.x, w.z));
        hi = hi.max(Vec2::new(w.x, w.z));
    }
    let (lo, hi) = (lo - Vec2::splat(AVOID_ROOM), hi + Vec2::splat(AVOID_ROOM));
    ((hi - lo).max_element() < AVOID_LARGEST && !(goal.cmpge(lo).all() && goal.cmple(hi).all()))
        .then_some((lo, hi))
}

/// How deep a boat's keel floats under the water, metres.
fn keel_depth(spec: &VehicleSpec) -> f32 {
    float_depth(spec) - spec.hull.0.y
}

/// Whether something stands within `within` metres of a vehicle's
/// bumper at its height (another parked close ahead, a wall): rays from
/// both front corners and the middle, a little inside the bumper.
pub(crate) fn blocked_ahead(
    physics: &Physics,
    id: VehicleId,
    hull: (Vec3, Vec3),
    within: f32,
) -> bool {
    let Some(m) = physics.vehicle_transform(id) else {
        return false;
    };
    let (lo, hi) = hull;
    let forward = m.transform_vector3(Vec3::Z);
    [lo.x + 0.1, 0.0, hi.x - 0.1].iter().any(|&x| {
        [0.8, 1.5].iter().any(|&h| {
            let from = m.transform_point3(Vec3::new(x, lo.y + h, hi.z - 0.2));
            physics
                .cast_ray_past(from, forward, within + 0.2, id)
                .is_some_and(|(_, n)| n.y < WALL)
        })
    })
}

/// How to steer a vehicle (-1 left to 1 right) to keep on its way round
/// what stands ahead ([`clear_way`]).
/// How she backs out of a stall: steering and seconds. The first time
/// away from where she was heading; stalled at the same spot again, the
/// other way each time and further ([`STALL_SAME`]).
fn back_out(angle: f32, repeats: u32) -> (f32, f32) {
    let away = -angle.signum();
    let steer = if repeats % 2 == 1 { -away } else { away };
    (
        steer,
        REVERSE + REVERSE_MORE * repeats.min(STALL_REPEATS) as f32,
    )
}

/// Whether a loose body she stalled against, filling `lo` to `hi`, is in
/// her way rather than ground under her vehicle, whose floor is at
/// height `floor`.
fn loose_in_way(lo: Vec3, hi: Vec3, floor: f32) -> bool {
    hi.y > floor + LOOSE_RISE && (hi - lo).with_y(0.0).max_element() < AVOID_LARGEST
}

pub(crate) fn steer_round(physics: &Physics, id: VehicleId, hull: (Vec3, Vec3)) -> f32 {
    physics.vehicle_transform(id).map_or(0.0, |m| {
        let way = clear_way(physics, id, m, hull, 0.0, physics.vehicle_speed(id));
        (way * 2.0).clamp(-1.0, 1.0)
    })
}

/// Whether the emplaced gun `m` turns and tilts far enough to fire at
/// `at` (its rounds leave clamped to its turn and tilt,
/// `Combat::manned_fire`).
fn covers(m: &crate::combat::Manned, at: Vec3) -> bool {
    let d = launch_dir(m, at);
    m.clamp(d).dot(d) > COVERS
}

/// Where on `target` (its middle at `at`) the emplaced gun `m` fires at:
/// its middle, else just under its top if the gun tilts down only that far
/// (PmcCon031's two columns under its MG platform, past the heavy MG's
/// 20 degrees at their middles, round 38 of its thread); `None` if
/// neither.
fn gun_point(game: &Game, m: &crate::combat::Manned, target: u32, at: Vec3) -> Option<Vec3> {
    if covers(m, at) {
        return Some(at);
    }
    let top = game.scene.props.top(target)? - Vec3::Y * TOP_IN;
    covers(m, top).then_some(top)
}

/// The way the emplaced gun `m`'s round leaves its muzzle for `at`: a
/// lobbed one on the lower of its arcs as the ordnance step flies it (as
/// `Combat::manned_fire` fires it; 45 degrees up when out of its reach),
/// else straight at it.
fn launch_dir(m: &crate::combat::Manned, at: Vec3) -> Vec3 {
    let d = at - m.pivot;
    if m.weapon.flight() != m2_engine::weapons::Flight::Lobbed {
        return d.normalize_or_zero();
    }
    let speed = m.weapon.ammo.human_speed().max(1.0);
    crate::combat::lob_round(m.pivot, at, speed, m.weapon.ammo.gravity).map_or_else(
        || (d.with_y(0.0).normalize_or(Vec3::Z) + Vec3::Y).normalize(),
        |v| v / speed,
    )
}

/// An angle wrapped to -π..π.
fn wrap(a: f32) -> f32 {
    let mut a = a.rem_euclid(std::f32::consts::TAU);
    if a > std::f32::consts::PI {
        a -= std::f32::consts::TAU;
    }
    a
}

/// The camera turn (yaw, pitch) towards heading `yaw` and `pitch`, as a
/// quick hand on the mouse turns it in `dt` seconds.
fn turn_to(p: &Player, yaw: f32, pitch: f32, dt: f32) -> Vec2 {
    let most = TURN * dt;
    Vec2::new(
        wrap(yaw - p.yaw).clamp(-most, most),
        (pitch - p.pitch).clamp(-most, most),
    )
}

/// The camera turn putting the crosshair on `target`, and how far off it
/// is now (radians).
fn aim(p: &Player, target: Vec3, dt: f32) -> (Vec2, f32) {
    // Shots follow the crosshair's line from the camera.
    let dir = (target - p.eye()).normalize_or(Vec3::Z);
    let error = p.aim_forward().angle_between(dir);
    // The crosshair sits above the camera's line.
    let lift = p.aim_forward().y.asin() - p.camera_forward().y.asin();
    (
        turn_to(
            p,
            dir.x.atan2(dir.z),
            dir.y.clamp(-1.0, 1.0).asin() - lift,
            dt,
        ),
        error,
    )
}

/// Why a vehicle may be stuck: its speed, how it sits (nose up, rolled),
/// how many wheels touch, what is just ahead of its bumper, how the
/// ground rises ahead and what its body touches (where on the model).
/// How far the ground `ahead` metres on along the vehicle at `m` lies
/// below the ground under it (positive: lower), 0 where either is unknown.
fn ground_drop(physics: &m2_engine::physics::Physics, m: Mat4, ahead: f32) -> f32 {
    let ground = |p: Vec3| {
        let top = p + Vec3::Y * 30.0;
        // The fixed ground only: not her own vehicle under the ray
        // (the porting thread's reading of PirCon001: the ray here met her
        // Jetski, the one ahead the seabed).
        physics
            .cast_ray_fixed(top, Vec3::NEG_Y, 80.0)
            .map(|(d, _)| top.y - d)
    };
    let here = m.transform_point3(Vec3::ZERO);
    let flat = m.transform_vector3(Vec3::Z).with_y(0.0).normalize_or_zero();
    match (ground(here), ground(here + flat * ahead)) {
        (Some(a), Some(b)) => a - b,
        _ => 0.0,
    }
}

/// Whether she comes off the throttle for a crest: the ground drops more
/// than [`CREST_DROP`] ahead and she is faster than [`CREST_SPEED`].
fn crest_ahead(drop: f32, speed: f32) -> bool {
    drop > CREST_DROP && speed > CREST_SPEED
}

pub(crate) fn stuck_report(
    world: &m2_engine::World,
    id: m2_engine::VehicleId,
    hull: (Vec3, Vec3),
    reversing: bool,
) -> String {
    let physics = &world.physics;
    let Some(m) = physics.vehicle_transform(id) else {
        return "not placed".to_owned();
    };
    let (lo, hi) = hull;
    let forward = m.transform_vector3(Vec3::Z);
    let right = m.transform_vector3(Vec3::X);
    let (down, wheels) = physics.vehicle_contacts(id);
    // Rays from the bumper at three heights, 6 m on.
    let ahead: Vec<String> = [0.3, 0.8, 1.5]
        .iter()
        .map(|&h| {
            let from = m.transform_point3(Vec3::new(0.0, lo.y + h, hi.z + 0.1));
            match physics.cast_ray_keyed(from, forward, 6.0) {
                Some((d, n, key)) => format!(
                    "{h} m up: {d:.1} m to {} (face {:.0} deg from flat)",
                    crate::static_name(world, key),
                    n.y.clamp(-1.0, 1.0).acos().to_degrees()
                ),
                None => format!("{h} m up: clear"),
            }
        })
        .collect();
    // The ground under the middle and 3, 6 and 10 m ahead.
    let ground = |p: Vec3| {
        let top = p + Vec3::Y * 30.0;
        physics
            .cast_ray(top, Vec3::NEG_Y, 80.0)
            .map(|(d, _)| top.y - d)
    };
    let centre = m.transform_point3((lo + hi) * 0.5);
    let flat = forward.with_y(0.0).normalize_or_zero();
    let rises: Vec<String> = [3.0, 6.0, 10.0]
        .iter()
        .map(|&k| match (ground(centre), ground(centre + flat * k)) {
            (Some(a), Some(b)) => format!("{:+.1} m at {k} m", b - a),
            _ => format!("? at {k} m"),
        })
        .collect();
    // What its body touches, where on the model, and the box what it
    // touches fills.
    let to_model = m.inverse();
    let touching: Vec<String> = physics
        .vehicle_touching(id)
        .iter()
        .map(|&(key, at, (lo, hi))| {
            format!(
                "{} at {:.1}, filling {:.1} to {:.1}",
                crate::static_name(world, key),
                to_model.transform_point3(at),
                lo,
                hi
            )
        })
        .collect();
    format!(
        "{:.1} m/s{}, nose {:+.0} deg, rolled {:+.0} deg, {down} of {wheels} wheels down; ahead [{}]; ground [{}]; body touching [{}]",
        physics.vehicle_speed(id),
        if reversing { " backing out" } else { "" },
        forward.y.clamp(-1.0, 1.0).asin().to_degrees(),
        right.y.clamp(-1.0, 1.0).asin().to_degrees(),
        ahead.join("; "),
        rises.join(", "),
        touching.join("; ")
    )
}

/// For the log, as she hops on foot: what stands between `from` and `to`
/// within 6 m, at three heights over her feet, and how much higher or
/// lower `to` is. (The nightly of 12-26 said where she stood stuck, not
/// against what.)
fn foot_report(world: &m2_engine::World, from: Vec3, to: Vec3) -> String {
    let way = (to - from).with_y(0.0);
    let ahead: Vec<String> = [0.3, 0.9, 1.5]
        .iter()
        .map(|&h| {
            let hit = world
                .physics
                .cast_ray_keyed(from + Vec3::Y * h, way, way.length().min(6.0));
            match hit {
                Some((d, n, key)) => format!(
                    "{h} m up: {d:.1} m to {} (face {:.0} deg from flat)",
                    crate::static_name(world, key),
                    n.y.clamp(-1.0, 1.0).acos().to_degrees()
                ),
                None => format!("{h} m up: clear"),
            }
        })
        .collect();
    format!(
        "{:.1} m to go, {:+.1} m up; toward it [{}]",
        way.length(),
        to.y - from.y,
        ahead.join("; ")
    )
}

/// Whether `m` was put up for one of the flow's contracts, by name.
fn for_a_contract(m: &Mark) -> bool {
    matches!(&m.mission, Some(crate::mission::MarkFor::Id(id)) if crate::mission::is_flow_contract(id))
}

/// The starter she goes to for a contract on offer: none unless a flow
/// contract is on offer, else the nearest of the talks offered (`talks`,
/// [`crate::mission::MissionLink::talk_offers`]) to `here`.
pub fn starter_for(on_offer: &[String], talks: &[ActionAt], here: Vec3) -> Option<ActionAt> {
    if on_offer.is_empty() {
        return None;
    }
    talks
        .iter()
        .copied()
        .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)))
}

/// The HQ door she goes in by for a contract on offer: none unless one is
/// on offer (`on_offer`), no starter's talk is in play (`starter`) and she
/// is outside (`in_hq`), else the nearest of the doors offered (`enters`)
/// to `here`. Invented: the scripts don't say which HQ's starter holds
/// which contract until she is inside, so the nearest door is tried.
/// Of places to go, a contract's only, where there are any.
fn contract_first(places: Vec<&Mark>) -> Vec<&Mark> {
    if !places.iter().any(|m| for_a_contract(m)) {
        return places;
    }
    let mine: Vec<&Mark> = places.into_iter().filter(|m| for_a_contract(m)).collect();
    // Of the contract's, its own objectives before its optional ones: an
    // optional objective's targets are marked in the secondary colour
    // (from the scripts: `MrxTaskObjective`'s `_GetTargetBlipColor` gives
    // `GetSecondaryObjectiveRgb` for `bOptional`), as PmcCon034's bonus
    // statue is (#856's 11-27 check: she went for it first, 72 m off where
    // the gallery's were 98 m, and its 19 targets took 550 s for 2).
    if mine.iter().any(|m| !m.secondary) {
        mine.into_iter().filter(|m| !m.secondary).collect()
    } else {
        mine
    }
}

/// The support menu's line with her own strike on it (the satellite
/// bomb), if she holds one.
fn strike_line(entries: &[Entry<'_>]) -> Option<usize> {
    entries.iter().position(|e| match e {
        Entry::Own(_) => true,
        // The scripts' own satellite guided bomb (the first contract's
        // `VzaCon01_SatBomb`, #637), and their laser-guided strikes
        // (PmcCon018's "Practice Laser" freebies): called in as theirs.
        Entry::Stocked(s) => {
            s.count > 0
                && (crate::support::Kind::from_freebie(&s.key).is_some()
                    || s.key.to_ascii_lowercase().contains("laser"))
        }
    })
}

/// Seconds her goal is held outside her bounds before the scripts' scored
/// objects are struck instead (invented).
const HELD_FOR: f32 = 5.0;

impl Autoplay {
    /// Whether what the scripts score is to be struck now: a strike in
    /// the menu, on foot or driving (not swimming), with her weapons put
    /// away by the scripts or her goal held outside her bounds for
    /// [`HELD_FOR`].
    fn strike_scored(&self, game: &Game) -> bool {
        let Some(p) = game.scene.player.as_ref() else {
            return false;
        };
        let held = self.held_since.is_some_and(|t| self.clock - t > HELD_FOR);
        !p.swimming()
            && (p.weapons_away() || held)
            && strike_line(&game.support.entries()).is_some()
    }
}

/// How far the grenade launcher `gl` reaches on level ground: its round's
/// speed squared over gravity (its farthest arc, 45 degrees up, as the
/// port fires a round that can't reach its goal: `combat::farthest`), plus
/// its burst's radius. From samples: `GL Projectile` 20 m/s and its
/// `Explosion (Grenade)`; `None` without its round.
fn lob_reach(gl: &crate::combat::Rifle) -> Option<f32> {
    let speed = gl.speed(0.0);
    if speed <= 0.0 {
        return None;
    }
    let radius = gl.blast().map_or(0.0, |b| b.radius);
    Some(speed * speed / m2_engine::physics::GRAVITY + radius)
}

/// A strike's reach for counting what it takes with it (metres): the
/// practice bomb's wider blast, `Explosion (Grenade Frag)`, 12 m in the
/// data.
const KNOT_REACH: f32 = 12.0;
/// What goes up takes what stands this near it along (metres; invented:
/// of 5 to 12 the one that best gives what PmcCon018's first strike took,
/// 24 of its 28 things).
const CHAIN_REACH: f32 = 9.0;
/// A laser is held on a target from as far as this (metres; invented: the
/// laser itself goes as far as her sight, where the satellite's view, which
/// [`CALL_FROM`] goes by, ends 100 m from her).
const LASER_FROM: f32 = 130.0;

/// From how far off she calls the strike her menu has for her
/// ([`strike_line`]), metres.
fn call_reach(entries: &[Entry<'_>]) -> f32 {
    match strike_line(entries).and_then(|i| entries.get(i)) {
        Some(Entry::Stocked(s)) if s.key.to_ascii_lowercase().contains("laser") => LASER_FROM,
        _ => CALL_FROM.1,
    }
}

/// Of `watched` (what the scripts wait to die, and where), the one a
/// strike on which takes the most with it, that she can call one on from
/// within `keep` (all, if none is kept): inside it, or within `reach` of
/// where she can stand nearest it inside ([`keep_goal`] from `here`). It,
/// where, and how many it takes: what stands within [`KNOT_REACH`] of it,
/// and of what the scripts spawned, each that stands within
/// [`CHAIN_REACH`] of another that goes. `None` for none.
///
/// PmcCon018's targets all stand 64 to 151 m outside its 27 x 17 m
/// region on the PMC HQ roof, which the script keeps her in while she
/// destroys them (the porting thread's reading of script 2a2114bc, line
/// 809); kept to targets inside it, she had none to strike and walked to
/// its marker instead. And its two strikes are all she gets, 15 s before
/// the script counts up (line 550): of 60 points four checks of #1400 made
/// 43 to 54, the first strike's fire going from barrel to barrel and the
/// second put on what stood alone, the rest past [`CALL_FROM`].
fn strike_knot(
    watched: &[(u32, Vec3)],
    keep: &[Keep],
    here: Vec3,
    reach: f32,
) -> Option<(u32, Vec3, usize)> {
    let inside = |at: Vec3| {
        keep.is_empty()
            || keep.iter().any(|k| k.holds(at))
            || keep_goal(keep, here, at)
                .with_y(0.0)
                .distance(at.with_y(0.0))
                <= reach
    };
    // What the scripts spawned themselves ([`m2_game::api::FIRST_SPAWNED`]
    // on) counts first: the contract's own targets, among the island's
    // placed things every script waits on (#1400's PmcCon018 checks: of
    // 1,562 watched, the knots she chose were the island's, and her
    // second strike took 2 of the contract's barrels).
    let theirs: Vec<Vec3> = watched
        .iter()
        .filter(|(g, _)| *g >= m2_game::api::FIRST_SPAWNED)
        .map(|&(_, at)| at)
        .collect();
    watched
        .iter()
        .filter(|(_, at)| inside(*at))
        .map(|&(g, at)| {
            let near = watched
                .iter()
                .filter(|(_, b)| b.distance(at) <= KNOT_REACH)
                .count();
            let direct = theirs
                .iter()
                .filter(|b| b.distance(at) <= KNOT_REACH)
                .count();
            let gone = chain(&theirs, at);
            (g, at, near - direct + gone, gone)
        })
        .max_by(|a, b| a.3.cmp(&b.3).then(a.2.cmp(&b.2)).then(b.0.cmp(&a.0)))
        .map(|(g, at, n, _)| (g, at, n))
}

/// How many of `things` a strike at `at` takes: those within
/// [`KNOT_REACH`], and on from each those within [`CHAIN_REACH`] of it.
fn chain(things: &[Vec3], at: Vec3) -> usize {
    let mut gone: Vec<bool> = things
        .iter()
        .map(|b| b.distance(at) <= KNOT_REACH)
        .collect();
    let mut next: Vec<usize> = (0..things.len()).filter(|&i| gone[i]).collect();
    while let Some(i) = next.pop() {
        for j in 0..things.len() {
            if !gone[j] && things[j].distance(things[i]) <= CHAIN_REACH {
                gone[j] = true;
                next.push(j);
            }
        }
    }
    gone.into_iter().filter(|g| *g).count()
}

/// Seconds she leaves the menu shut after calling one of the scripts'
/// items in: they hand her its designator a tick or so later (Invented).
const STOCK_CALL_WAIT: f32 = 3.0;

/// Whether a marker of the scripts' is still up on `g` (an action's, or a
/// pickup's whose context action she took: the fuel tanks' "Steal fuel").
fn marked_again(marks: &[Mark], g: u32) -> bool {
    marks.iter().any(|m| m.alive && m.target == g)
}

/// The way off a box (`lo`..`hi`, its model standing at `at`) from `here`
/// on it: straight out from its middle, past its widest reach.
fn off_the_box(at: Vec3, lo: Vec3, hi: Vec3, here: Vec3) -> Vec3 {
    let reach = lo.abs().max(hi.abs()).with_y(0.0).length();
    let out = (here - at).with_y(0.0).normalize_or(Vec3::X);
    at + out * (reach + STEP_OFF)
}

/// Seconds from the start before she goes in by an HQ door for a contract:
/// one begun at the start (`--skip-to`, a save) comes on about 5 s in.
/// Invented.
const HQ_DOOR_FROM: f32 = 10.0;

/// The HQ door she goes in by for a contract on offer, if she is to.
fn hq_door(
    on_offer: &[String],
    starter: bool,
    in_hq: bool,
    enters: &[ActionAt],
    here: Vec3,
) -> Option<ActionAt> {
    if on_offer.is_empty() || starter || in_hq {
        return None;
    }
    enters
        .iter()
        .copied()
        .min_by(|a, b| a.1.distance(here).total_cmp(&b.1.distance(here)))
}

/// The way by road to a far place: the place, the road points, the one
/// she heads for, and where she was when it was found.
#[derive(Debug)]
struct RoadWay {
    goal: Vec3,
    points: Vec<Vec3>,
    head: Option<usize>,
    planned_at: Vec3,
}

impl RoadWay {
    /// Heads for the next road point from `pos`: as [`next_head`] has it,
    /// or with goods aboard as [`laden_head`] has it.
    fn head_on(&mut self, pos: Vec3, skip: bool, laden: bool) {
        let head = if laden { laden_head } else { next_head };
        self.head = Some(head(&self.points, pos, self.head, skip));
    }

    /// Whether she heads for one of its points, not yet the place itself.
    fn under_way(&self) -> bool {
        self.head.is_some_and(|i| i < self.points.len())
    }

    /// Found again: the place has moved [`ROAD_REPLAN`], or she has strayed
    /// that much farther from its points than she was when it was found; a way of no points (no road found)
    /// only once she has moved that far from where it was looked for, not
    /// every tick (story run b3h: 125,426 "no way" plans).
    fn stale(&self, at: Vec3, pos: Vec3) -> bool {
        let flat = |a: Vec3, b: Vec3| (a - b).with_y(0.0).length();
        if flat(self.goal, at) > ROAD_REPLAN {
            return true;
        }
        if self.points.is_empty() {
            return flat(self.planned_at, pos) > ROAD_REPLAN;
        }
        // Strayed: that much farther from the way than she was when it
        // was found (its first point can lie farther than that, reached
        // over the ground: b3h's, 317 m off).
        let off = |at: Vec3| {
            self.points
                .iter()
                .map(|&p| flat(p, at))
                .fold(f32::INFINITY, f32::min)
        };
        off(pos) > off(self.planned_at) + ROAD_REPLAN
    }
}

/// The road point (by index) she heads for on `way` from `pos`: the one
/// she had (`head`) until she is within [`ROAD_ARRIVE`] of it; then, or
/// at first, the first one at least [`ROAD_AHEAD`] on from the nearest
/// not behind it; `skip` (the one she had out of reach): the next one on.
/// `way.len()` when none is left: the place itself.
fn next_head(way: &[Vec3], pos: Vec3, head: Option<usize>, skip: bool) -> usize {
    let flat = |a: Vec3, b: Vec3| (a - b).with_y(0.0).length();
    let from = head.unwrap_or(0);
    match head {
        Some(i) if skip => (i + 1).min(way.len()),
        Some(i) if way.get(i).is_some_and(|&p| flat(p, pos) >= ROAD_ARRIVE) => i,
        _ => {
            let here = (from..way.len())
                .min_by(|&a, &b| flat(way[a], pos).total_cmp(&flat(way[b], pos)))
                .unwrap_or(from);
            (here..way.len())
                .find(|&i| flat(way[i], pos) >= ROAD_AHEAD)
                .unwrap_or(way.len())
        }
    }
}

/// The road point (by index) a vehicle with goods on it heads for on `way`
/// from `pos`: the furthest within [`ROAD_AHEAD`] that lies straight along
/// the road, no point between her and it more than [`LADEN_ROAD_SIDE`] off
/// the line to it; so never over the ground inside a bend, as
/// [`next_head`]'s can be (PirCon002, nightly 12-28: its rum was lost twice
/// up the hillside inside a bend, up to 40 m off the road). `head`, `skip`
/// and what is returned at the end are [`next_head`]'s. Bot tuning: nothing
/// of the original's.
fn laden_head(way: &[Vec3], pos: Vec3, head: Option<usize>, skip: bool) -> usize {
    let flat = |p: Vec3| Vec2::new(p.x, p.z);
    let here = flat(pos);
    let off = |i: usize| flat(way[i]).distance(here);
    let mut i = match head {
        Some(i) => i + usize::from(skip),
        None => (0..way.len())
            .min_by(|&a, &b| off(a).total_cmp(&off(b)))
            .unwrap_or(0),
    };
    // Come to, or gone by: past the line across the road there (halfway
    // between the ways in and out of it, so not short of a corner).
    let passed = |i: usize| {
        let dir = |a: usize, b: usize| (flat(way[b]) - flat(way[a])).normalize_or_zero();
        let before = if i > 0 { dir(i - 1, i) } else { Vec2::ZERO };
        let after = if i + 1 < way.len() {
            dir(i, i + 1)
        } else {
            Vec2::ZERO
        };
        off(i) < LADEN_ROAD_ARRIVE
            || (off(i) < ROAD_ARRIVE && (here - flat(way[i])).dot(before + after) > 0.0)
    };
    while i < way.len() && passed(i) {
        i += 1;
    }
    if i >= way.len() {
        return way.len();
    }
    // How far `p` is off the straight line from `a` to `b`.
    let beside = |p: Vec2, a: Vec2, b: Vec2| {
        let line = b - a;
        let t = ((p - a).dot(line) / line.length_squared().max(1e-6)).clamp(0.0, 1.0);
        p.distance(a + line * t)
    };
    // The first point ahead of her own place on the road. Looked at from
    // there, not from point `i`: that is what she already heads for, so
    // the line would be let creep on round a bend a point at a time.
    let (mut next, mut nearest) = (i, f32::INFINITY);
    for k in (0..i).rev().take_while(|&k| off(k) <= ROAD_AHEAD) {
        let d = beside(here, flat(way[k]), flat(way[k + 1]));
        if d < nearest {
            (next, nearest) = (k + 1, d);
        }
    }
    (i + 1..way.len())
        .take_while(|&j| {
            off(j) <= ROAD_AHEAD
                && (next..j).all(|k| beside(flat(way[k]), here, flat(way[j])) <= LADEN_ROAD_SIDE)
        })
        .last()
        .unwrap_or(i)
}

/// Whether a hop from `from` to `to` would undo the last one (`hops`:
/// from, to): back within [`OSCILLATE_NEAR`] of where it started, from
/// within that of where it ended. The two places, if so; `None` without a
/// road point to go on to instead (`road_on`).
fn oscillation(hops: &[(Vec3, Vec3)], from: Vec3, to: Vec3, road_on: bool) -> Option<(Vec3, Vec3)> {
    if !road_on {
        return None;
    }
    let flat = |a: Vec3, b: Vec3| (a - b).with_y(0.0).length();
    let &(a, b) = hops.last()?;
    (flat(to, a) < OSCILLATE_NEAR && flat(from, b) < OSCILLATE_NEAR).then_some((a, b))
}

/// Moved this far (metres, flat) since she last passed a road point over
/// for want of headway, she may pass the next one over too; less, she
/// hops instead (invented: more than a vehicle's length).
const PASS_MOVED: f32 = 5.0;

/// Whether she may pass a road point over for want of headway, `here`,
/// having last done so at `last`: more than `moved` metres from there.
fn passes_again(last: Option<Vec3>, here: Vec3, moved: f32) -> bool {
    last.is_none_or(|p| p.with_y(0.0).distance(here.with_y(0.0)) > moved)
}

/// Whether she goes by road to a place `off` metres away, flat, when she
/// is (`on_road`) or isn't on her way by road already.
fn keeps_to_road(on_road: bool, off: f32) -> bool {
    off >= if on_road { ROAD_UNTIL } else { ROAD_FROM }
}

/// Whether she goes by road to a place `off` metres away, flat, on her way
/// by road `way` if she has one: with goods aboard, to that way's end, not
/// over the ground from [`ROAD_UNTIL`] on.
fn goes_by_road(way: Option<&RoadWay>, off: f32, laden: bool) -> bool {
    (laden && way.is_some_and(RoadWay::under_way)) || keeps_to_road(way.is_some(), off)
}

/// Whether what she heads for, `straight` metres off, is near enough to go
/// straight at. Not a laden truck's road point (`road_point`): on a bend
/// that is often nearer, and what stands there is gone round all the same.
fn straight_at_it(straight: f32, road_point: bool) -> bool {
    straight < PLAN_FROM && !road_point
}

/// What she does about something the scripts wait for her to see.
#[derive(Debug, PartialEq)]
enum SightStep {
    /// Go back near it.
    Go,
    /// Step off: too near for the camera to see it.
    BackOff,
    /// Look at it.
    Look,
}

/// The nearest of the things the scripts wait for her to see that she
/// will go back for (within [`LOOK_SEEK`] of `here`).
fn nearest_sight(sights: &[Vec3], here: Vec3) -> Option<Vec3> {
    sights
        .iter()
        .copied()
        .filter(|s| s.distance(here) < LOOK_SEEK)
        .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)))
}

/// What she does about a thing to see at `at` from `here`.
fn sight_step(at: Vec3, here: Vec3) -> SightStep {
    if at.distance(here) >= LOOK_NEAR {
        SightStep::Go
    } else if (at - here).with_y(0.0).length() < LOOK_FROM {
        SightStep::BackOff
    } else {
        SightStep::Look
    }
}

/// Whether a vehicle stalled `d` metres (flat) from the place of
/// `delivery` is left there for the rest on foot: a delivery of her
/// herself (on foot she counts as much as driven: the scripts' test,
/// `Event.Boundary` on its region or `Event.ObjectProximity` on its place,
/// is of her, or of the vehicle she rides in), not yet made, within
/// [`HOP_NEAR`]; not a boat (off it she is in the sea), nor a vehicle
/// with goods on it (they are what she brings).
fn walk_in_from_stall(boat: bool, carrying: bool, d: f32, delivery: Option<&Delivery>) -> bool {
    !boat && !carrying && d < HOP_NEAR && delivery.is_some_and(|l| l.of_her && !l.arrived())
}

/// One of the contract's active deliveries (`MrxTaskObjectiveDeliver`):
/// its destination place (`dest`, at `at`), its drop-off radius and
/// whether flat, how many targets must be there, and its targets with
/// where they are and, where it has a region, whether inside it; and
/// whether she herself is one of them (`of_her`: `vTgtInclude =
/// Player.GetAnyCharacter()`, VzaCon001's waypoints and "Rescue Carmona").
#[derive(Clone, Debug, PartialEq)]
pub struct Delivery {
    pub dest: u32,
    pub at: Vec3,
    pub radius: Option<f32>,
    pub xz: bool,
    pub quota: usize,
    pub targets: Vec<(u32, Vec3, Option<bool>)>,
    pub of_her: bool,
    /// Where she goes for a delivery of her into a region
    /// ([`enter_point`]).
    pub enter: Option<Vec3>,
}

impl Delivery {
    /// Whether at least its quota of targets is at the destination: inside
    /// its region where the scripts' region test answers, else within its
    /// radius of its place (flat where it says). With nothing known to
    /// measure by, it counts as there (the old behaviour).
    pub fn arrived(&self) -> bool {
        let Some(radius) = self.radius else {
            if self.targets.iter().all(|t| t.2.is_none()) {
                return true;
            }
            return self.targets.iter().filter(|t| t.2 == Some(true)).count() >= self.quota;
        };
        let there = |&(_, p, inside): &(u32, Vec3, Option<bool>)| match inside {
            Some(i) => i,
            None => self.off(p) <= radius,
        };
        if self.targets.is_empty() {
            return true;
        }
        self.targets.iter().filter(|t| there(t)).count() >= self.quota
    }

    fn off(&self, p: Vec3) -> f32 {
        if self.xz {
            (p - self.at).with_y(0.0).length()
        } else {
            p.distance(self.at)
        }
    }

    /// What was read of it, for the log.
    pub fn config(&self) -> String {
        format!(
            "place {:#x} at {:.1}, radius {}, {}, quota {} of {} targets {:?}",
            self.dest,
            self.at,
            self.radius
                .map_or_else(|| "none".to_owned(), |r| format!("{r:.0} m")),
            if self.xz { "flat (bXZOnly)" } else { "in 3D" },
            self.quota,
            self.targets.len(),
            self.targets
                .iter()
                .map(|t| format!("{:#x}", t.0))
                .collect::<Vec<_>>()
        )
    }

    /// How far its nearest target is from the place, against its radius.
    pub fn describe(&self) -> String {
        let near = self
            .targets
            .iter()
            .map(|t| self.off(t.1))
            .fold(f32::INFINITY, f32::min);
        match self.radius {
            Some(r) => format!("{near:.1} m (radius {r:.0} m)"),
            None => format!("{near:.1} m"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The night of 2026-12-27's PmcCon001: a Retry's jeep takes the slot of
    /// the last try's, which she drove and left. It is a ride she hasn't had.
    #[test]
    fn a_vehicle_in_a_reused_slot_is_one_she_has_not_had() {
        use crate::scene::tests::parked;
        let scene = crate::scene::Scene::new(&mut m2_render::NullBackend::new()).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        game.scene.vehicles = vec![parked(None, Some(7)), parked(None, Some(8))];
        let mut auto = Autoplay {
            left_rides: vec![0, 1],
            ridden: vec![0, 1],
            ride: Some(0),
            goal: Some(Goal::Board(0)),
            ..Default::default()
        };
        auto.step(&mut game, &[], &[], &[], 0.1);
        assert_eq!((auto.left_rides.len(), auto.ridden.len()), (2, 2));
        game.scene.vehicles[0].leave();
        game.scene.fill_slot_for_test(parked(None, Some(9)));
        auto.step(&mut game, &[], &[], &[], 0.1);
        assert_eq!((&auto.left_rides, &auto.ridden), (&vec![1], &vec![1]));
        assert!(auto.ride.is_none() && auto.goal.is_none());
    }

    /// Seated in a helicopter with no race and no load to stack, she never
    /// presses the winch's button and gets out after [`FLY_SEATED_FOR`].
    /// Not for good: a mark on it sends her back. With a load to stack and
    /// a winch on it she stays in, and on foot she goes back to it
    /// (PmcCon013; the flying is tested in [`crate::winch_lift`]). Bot
    /// tuning, not behaviour of the game.
    #[test]
    fn a_helicopter_that_is_not_racing_is_left_with_its_winch_unused() {
        let played = |objective: &str, marks: &[Mark], winch: bool| {
            let mut backend = m2_render::NullBackend::new();
            let scene = crate::scene::Scene::new(&mut backend).unwrap();
            let mut game = Game::new(
                scene,
                crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
            );
            let mut spec = crate::npc::tests::tank(Default::default());
            spec.kind = m2_engine::vehicle::HELICOPTER.to_owned();
            // A body's id, for a mark on it to be boarded.
            let id = m2_engine::Physics::new().add_vehicle(&spec, Vec3::ZERO, 0.0);
            if winch {
                game.winches.add(id, Default::default(), Vec3::ZERO);
            }
            game.scene.vehicles.push(crate::scene::ParkedVehicle {
                spec,
                model: crate::npc::tests::empty_model(),
                id: Some(id),
                wrecked: false,
                guid: Some(0xf9a29),
                // Where it stands, headless ([`vehicle_at`]).
                spot: Some((0xf9a29, Vec3::ZERO, 0.0)),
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
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.driving = Some(0);
            p.landed = true;
            game.on_foot = true;
            game.scene.player = Some(p);
            let mut auto = Autoplay::default();
            let objectives = [objective.to_owned()];
            let mut pressed = false;
            for _ in 0..600 {
                let intent = auto.step(&mut game, marks, &objectives, &[], 1.0 / 60.0);
                pressed |= intent.trigger.next_explosive;
            }
            let left = auto.left_rides.clone();
            // Out of it (the game takes the use key; not run here).
            if let Some(p) = game.scene.player.as_mut() {
                p.driving = None;
            }
            auto.step(&mut game, marks, &objectives, &[], 1.0 / 60.0);
            let back = matches!(auto.goal, Some(Goal::Board(0)));
            (pressed, left, back)
        };
        assert_eq!(played("Lift it 5 m", &[], true), (false, vec![0], false));
        // Marked by the scripts, it is gone back to though she left it.
        let mark = Mark {
            target: 0xf9a29,
            kind: "objective".into(),
            name: "PmcCon013_Copter01".into(),
            at: Vec3::ZERO,
            alive: true,
            mission: None,
            secondary: false,
        };
        assert_eq!(played("Lift it 5 m", &[mark], true), (false, vec![0], true));
        // A load to stack keeps her in the winch's helicopter, and takes
        // her back to it.
        let stack = "Stack the toolbox at least 5m off the ground";
        assert_eq!(played(stack, &[], true), (false, Vec::new(), true));
        // Not without a winch on it.
        assert_eq!(played(stack, &[], false), (false, vec![0], false));
        // A race is the one thing she flies for.
        assert_eq!(
            played("Race to the checkpoint", &[], true),
            (false, Vec::new(), false)
        );
    }

    // PmcCon013 (nightly 12-23, positions from its log): her prompt's mark
    // on foot, a helicopter the scripts no longer mark parked 15 m off it.
    // Waited by the mark, she boarded the helicopter as the vehicle standing
    // by; seated within 15 m of the prompt she got out to take it; and out,
    // the wait still counted, so back in at once.
    #[test]
    fn no_vehicle_standing_by_is_boarded_for_a_prompt_taken_on_foot() {
        let prompt = Vec3::new(2674.6, -13.8, -967.0);
        let reached = Vec3::new(2674.9, -13.8, -967.9);
        let stepped_out = Vec3::new(2682.31, -13.81, -979.55);
        let parked = Vec3::new(2673.7, -12.8, -981.7);
        let played = |kind: &str| {
            let mut backend = m2_render::NullBackend::new();
            let scene = crate::scene::Scene::new(&mut backend).unwrap();
            let mut game = Game::new(
                scene,
                crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
            );
            let mut spec = crate::npc::tests::tank(Default::default());
            spec.kind = m2_engine::vehicle::HELICOPTER.to_owned();
            let id = m2_engine::Physics::new().add_vehicle(&spec, parked, 0.0);
            game.scene.vehicles.push(crate::scene::ParkedVehicle {
                spec,
                model: crate::npc::tests::empty_model(),
                id: Some(id),
                wrecked: false,
                guid: Some(0xf9a29),
                spot: Some((0xf9a29, parked, 0.0)),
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
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.character.position = reached;
            p.landed = true;
            game.on_foot = true;
            game.scene.player = Some(p);
            let marks = [Mark {
                target: 0xf9910,
                kind: kind.into(),
                name: "PmcCon013_Target".into(),
                at: prompt,
                alive: true,
                mission: None,
                secondary: false,
            }];
            let objectives = ["Stack the toolbox at least 5m off the ground".to_owned()];
            let mut auto = Autoplay::default();
            // By the mark past `TAKE_AFTER`, nothing offered.
            for _ in 0..(TAKE_AFTER as usize + 2) * 60 {
                auto.step(&mut game, &marks, &objectives, &[], 1.0 / 60.0);
            }
            let waited = auto.goal.clone();
            // Where the exit clips put her, the wait kept from before.
            if let Some(p) = game.scene.player.as_mut() {
                p.character.position = stepped_out;
            }
            auto.step(&mut game, &marks, &objectives, &[], 1.0 / 60.0);
            (waited, auto.goal.clone())
        };
        let on_to_it = |goal: &Option<Goal>| {
            matches!(
                goal,
                Some(Goal::Reach {
                    target: 0xf9910,
                    ..
                })
            )
        };
        let (waited, out) = played(ACTION_KIND);
        assert!(on_to_it(&waited), "boarded for a prompt taken on foot");
        assert!(on_to_it(&out), "back in, out of it");
        // A mark not taken by a prompt: the vehicle standing by is hers.
        let (waited, out) = played("objective");
        assert!(matches!(waited, Some(Goal::Board(0))));
        assert!(matches!(out, Some(Goal::Board(0))));
    }

    #[test]
    fn no_vehicle_is_for_a_place_with_nothing_named_to_bring() {
        let to = |dest, targets| Delivery {
            dest,
            at: Vec3::ZERO,
            radius: Some(10.0),
            xz: false,
            quota: 1,
            targets,
            of_her: false,
            enter: None,
        };
        let found = [to(1, Vec::new()), to(2, vec![(7, Vec3::X, None)])];
        assert!(nothing_to_bring(&found, 1), "a post still to be called in");
        assert!(!nothing_to_bring(&found, 2), "a truck to be driven there");
        assert!(!nothing_to_bring(&found, 3), "no delivery read");
    }

    #[test]
    fn a_load_for_a_place_is_told_from_soldiers_and_strikes() {
        assert!(is_place_delivery("OilCon002_Delivery"));
        assert!(!is_place_delivery("SoldierDelivery"));
        assert!(!is_place_delivery("OC_ClusterBomb"));
    }

    // The Piranha's driver's seat (from samples, `vehicleseats`): got in
    // by `5a5610d8` (no entrance of the boat's) or `004fa930`, got out of
    // by `bb7635ae` (its door marker). She goes to `004fa930`.
    #[test]
    fn she_goes_to_the_way_in_at_the_wheel_not_its_way_out() {
        use m2_engine::seats::{Entrance, EntranceParams, EntranceToSeatRow, Seat, VehicleSeats};
        let row = |link: u32, can_enter: bool, can_exit: bool| EntranceToSeatRow {
            link_name: link,
            can_enter,
            can_exit,
        };
        let driver = Seat {
            name: 0xf8b8_325f,
            hardpoint: None,
            driver: true,
            gunner: false,
            hijackable: true,
            player_use: true,
            toss_speed: -1.0,
            min_ditch_speed: 5.0,
            die_action: Default::default(),
            rows: vec![
                row(0x5a56_10d8, true, true),
                row(0x004f_a930, true, false),
                row(0xbb76_35ae, false, true),
            ],
            links: Vec::new(),
            turret: None,
            flags: Default::default(),
            camera: None,
        };
        let entrance = |name: u32| Entrance {
            name,
            hardpoint: None,
            params: EntranceParams::default(),
        };
        let seats = VehicleSeats {
            seats: vec![driver],
            entrances: vec![entrance(0xbb76_35ae), entrance(0x004f_a930)],
            turrets: Vec::new(),
            couplings: Vec::new(),
            doors: Vec::new(),
        };
        let (out, into) = (Vec3::new(-0.92, 0.9, -3.45), Vec3::new(1.2, 0.9, -2.0));
        let entrances = [(entrance(0xbb76_35ae), out), (entrance(0x004f_a930), into)];
        assert_eq!(way_in_of(Some(&seats), &entrances, Some(out)), Some(into));
        // Without seat data, its door marker.
        assert_eq!(way_in_of(None, &entrances, Some(out)), Some(out));
    }

    // Off a contract, the nearest starter's talk is gone to, and only while
    // a flow contract is on offer.
    #[test]
    fn a_starter_is_gone_to_only_for_a_contract_on_offer() {
        let here = Vec3::ZERO;
        let talks = [
            (7, Vec3::new(30.0, 0.0, 0.0), 2.0),
            (9, Vec3::new(5.0, 0.0, 4.0), 2.0),
        ];
        assert_eq!(starter_for(&[], &talks, here), None);
        let offer = ["OilCon020".to_owned()];
        assert_eq!(starter_for(&offer, &talks, here), Some(talks[1]));
        assert_eq!(starter_for(&offer, &[], here), None);
    }

    // The scripts offer a starter's talk before its object is in play
    // (no place for it yet, so `talk_offers` lists nothing): she has no
    // starter to go to and waits; once the object is in play its talk is
    // listed and she goes to it, with its reach.
    #[test]
    fn a_starter_is_gone_to_once_its_object_is_in_play() {
        let offer = ["OilCon021".to_owned()];
        let here = Vec3::new(2531.1, -34.0, 1539.1);
        assert_eq!(starter_for(&offer, &[], here), None);
        let entrance = (0x142aed, Vec3::new(2542.9, -33.8, 1498.8), 2.0);
        assert_eq!(starter_for(&offer, &[entrance], here), Some(entrance));
    }

    // Story run b3j: 2.46 m flat from the UP HQ entrance, whose talk is
    // offered within 2 m, she stopped (then within USE_FROM 2.5 m) and
    // waited 80 minutes for an offer that could not come. Now she walks
    // on in; within the reach she waits for the game's offer, and only
    // the offer has her press.
    #[test]
    fn a_stop_just_outside_the_reach_walks_on_in() {
        let reach = 2.0;
        match use_step(2.46, reach, false, false) {
            UseStep::CloseIn(arrive) => assert!(arrive < reach),
            other => panic!("expected to close in, got {other:?}"),
        }
        assert_eq!(use_step(1.5, reach, false, false), UseStep::Wait);
        assert_eq!(use_step(1.5, reach, true, false), UseStep::Press);
        // Being near is never taking it: at the object, not offered, waits.
        assert_eq!(use_step(0.0, reach, false, false), UseStep::Wait);
        // Nor offered with her controls off (b3m: the HQ exit taken
        // through PmcCon031's briefing): she waits for them back.
        assert_eq!(use_step(0.0, reach, true, true), UseStep::Wait);
        assert_eq!(use_step(2.46, reach, false, true), UseStep::Wait);
    }

    // b3k: in the PMC HQ with the UP entrance's talk 5.5 km off, she
    // walked at it and stood inside. Now: in an HQ with an outside goal she
    // goes by the nearest exit the game offers, as a Use of its action;
    // with no exit on offer (the scripts taking her out) she holds; once
    // out (not in the HQ) she goes straight for it.
    #[test]
    fn an_outside_goal_from_an_hq_goes_by_its_exit() {
        let here = Vec3::new(3796.6, 450.0, -3852.6);
        let entrance = Some(Vec3::new(2542.9, -33.8, 1498.8));
        let exits = [
            (0x143918, Vec3::new(3794.0, 450.8, -3913.8), 2.0),
            (0x143917, Vec3::new(3794.0, 450.0, -3820.6), 2.0),
        ];
        assert_eq!(hq_leg(false, here, entrance, &exits, false), HqLeg::Go);
        assert_eq!(
            hq_leg(true, here, entrance, &exits, false),
            HqLeg::Exit(exits[1])
        );
        assert_eq!(hq_leg(true, here, entrance, &[], false), HqLeg::Wait);
        // Out: the island near the HQ's door, nothing of the HQ offered.
        let out = Vec3::new(2600.0, -30.0, 1400.0);
        assert_eq!(hq_leg(false, out, entrance, &[], false), HqLeg::Go);
        // A goal inside the HQ (its starter at her desk) is gone to.
        let fiona = Some(Vec3::new(3750.0, 450.0, -3840.0));
        assert_eq!(hq_leg(true, here, fiona, &exits, false), HqLeg::Go);
        // Of two exits one over the other, the one on her floor.
        let by_stairs = Vec3::new(3794.0, 450.8, -3911.0);
        let stacked = [
            (0x143919, Vec3::new(3794.0, 458.5, -3913.3), 2.0),
            (0x143918, Vec3::new(3794.0, 450.8, -3913.8), 2.0),
        ];
        assert_eq!(
            hq_leg(true, by_stairs, entrance, &stacked, false),
            HqLeg::Exit(stacked[1])
        );
    }

    // b3p: loaded into the PMC HQ with PmcCon031 on offer from Fiona (its
    // starter PmcBoss is the HQ's) and the UP entrance's talk outside, she
    // took the exit at 18 s, before Fiona was seated and her talk in play.
    // A contract on offer with no starter's talk in play (the story run's
    // OilCon020, failed, its starter inside the PMC HQ): she goes in by
    // the nearest HQ door; not with a talk in play, nothing on offer, or
    // already inside.
    #[test]
    fn a_contract_on_offer_with_no_talk_goes_in_by_the_nearest_door() {
        let here = Vec3::new(2707.8, -1.9, 343.9);
        let doors = [
            (0x14391b, Vec3::new(2562.2, -13.2, -928.1), 2.0),
            (0x14391d, Vec3::new(2595.4, -4.9, -920.2), 2.0),
        ];
        let offer = ["OilCon020".to_owned(), "PmcCon031".to_owned()];
        assert_eq!(hq_door(&offer, false, false, &doors, here), Some(doors[1]));
        assert_eq!(hq_door(&offer, true, false, &doors, here), None);
        assert_eq!(hq_door(&[], false, false, &doors, here), None);
        assert_eq!(hq_door(&offer, false, true, &doors, here), None);
        assert_eq!(hq_door(&offer, false, false, &[], here), None);
    }
    // Now: the HQ's own starter pending, she waits inside, and only that
    // starter's talk ends the wait (a recruit's in play doesn't); a
    // contract whose starter is outside keeps the exit.
    #[test]
    fn the_hqs_own_starter_is_waited_for_inside() {
        let here = Vec3::new(3794.0, 450.8, -3911.0);
        let entrance = Some(Vec3::new(2542.9, -33.8, 1498.8));
        let exits = [(0x143918, Vec3::new(3794.0, 450.8, -3913.8), 2.0)];
        let up = (0x142aed, Vec3::new(2542.9, -33.8, 1498.8), 2.0);
        let fiona = (0x400001f7, Vec3::new(3795.6, 450.0, -3854.1), 4.0);
        let recruit = (0xc73ec, Vec3::new(3790.0, 450.0, -3900.0), 4.0);
        // Fiona's object not set yet, or set but her talk not in play.
        for own in [vec![None], vec![Some(fiona.0)]] {
            assert!(starter_pending(&own, &[up]));
            assert!(starter_pending(&own, &[up, recruit]));
            assert_eq!(
                hq_leg(
                    true,
                    here,
                    entrance,
                    &exits,
                    starter_pending(&own, &[up, recruit])
                ),
                HqLeg::WaitStarter
            );
        }
        // Her talk in play: no longer pending.
        assert!(!starter_pending(&[Some(fiona.0)], &[up, recruit, fiona]));
        // Not the HQ's own (OilCon021 alone): the exit, as before.
        assert!(!starter_pending(&[], &[up]));
        assert_eq!(
            hq_leg(true, here, entrance, &exits, false),
            HqLeg::Exit(exits[0])
        );
        // Out of the HQ, pending or not, she goes.
        assert_eq!(hq_leg(false, here, entrance, &exits, true), HqLeg::Go);
    }
    // The exit is taken as any action: a Use of the game's own exit
    // action, pressed only once the game offers it ([`use_step`]); her
    // goal is still the outside one, named, and the starter's talk goal
    // itself is unchanged out of an HQ (#176).
    #[test]
    fn the_hq_exit_is_a_use_of_the_offered_exit_action() {
        let mut a = Autoplay::default();
        let here = Vec3::new(3796.6, 450.0, -3852.6);
        let talk = (
            Goal::Use {
                target: 0x142aed,
                at: Vec3::new(2542.9, -33.8, 1498.8),
                reach: 2.0,
            },
            "going to the starter".to_owned(),
        );
        let (g, what) = a.by_hq_exit(here, talk.clone());
        assert!(g.same(&talk.0));
        assert_eq!(what, talk.1);
        a.in_hq = true;
        a.exits = vec![(0x143917, Vec3::new(3794.0, 450.0, -3820.6), 2.0)];
        let (g, what) = a.by_hq_exit(here, talk.clone());
        assert!(matches!(g, Goal::Use { target: 0x143917, reach, .. } if reach == 2.0));
        assert!(what.contains("going to the starter"));
        assert_eq!(use_step(1.0, 2.0, false, false), UseStep::Wait);
        a.exits.clear();
        assert!(matches!(a.by_hq_exit(here, talk.clone()).0, Goal::Hold));
        a.in_hq = false;
        assert!(a.by_hq_exit(here, talk.clone()).0.same(&talk.0));
    }
    /// The outpost's point, then her throwing spot for it: the same goal,
    /// but elsewhere; a mark that moved a step isn't.
    #[test]
    fn the_same_mark_at_another_place_is_elsewhere() {
        let reach = |target, z| Goal::Reach {
            target,
            at: Vec3::new(-1995.1, -14.0, z),
        };
        let point = reach(0xf1154, 75.0);
        let spot = reach(0xf1154, 94.7);
        assert!(spot.same(&point) && spot.elsewhere(&point));
        assert!(!reach(0xf1154, 75.5).elsewhere(&point));
        assert!(!reach(0xf1155, 94.7).elsewhere(&point));
        assert!(!Goal::Hold.elsewhere(&point));
    }
    // Ordinary actions are unchanged: a reach of USE_FROM or more is
    // waited on from 2.5 m, as before, and an offer far off (a person
    // walking) is still taken.
    #[test]
    fn ordinary_reaches_keep_their_use_distance() {
        assert_eq!(use_step(2.4, 4.0, false, false), UseStep::Wait);
        assert_eq!(use_step(2.4, 4.0, true, false), UseStep::Press);
        assert!(
            matches!(use_step(3.0, 4.0, false, false), UseStep::CloseIn(a) if (a - USE_FROM * 0.6).abs() < 1e-6)
        );
        assert_eq!(use_step(3.5, 4.0, true, false), UseStep::Press);
    }

    #[test]
    fn circling_a_place_she_stays_inside_her_bounds() {
        let h = 8.0;
        let keep = [Keep {
            guid: 1,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![[-h, -h], [h, -h], [h, h], [-h, h]],
            },
            centre: [0.0, 0.0],
            yaw: 0.0,
        }];
        // Her place by a corner, 3 m from both edges; a minute at a run,
        // 6 m/s, as `walk` has her go round it.
        let at = Vec3::new(-5.0, 0.0, 5.0);
        let (mut here, mut stood) = (at, 0);
        for k in 0..3600 {
            let t = k as f32 / 60.0;
            match circle_spot(&keep, here, at, t * 0.6) {
                Some(to) => here += (to - here).normalize() * 0.1,
                None => stood += 1,
            }
            assert!(keep[0].holds(here), "out at {here} after {t:.1} s");
        }
        assert!(stood > 0 && stood < 3600, "stood {stood} steps of 3600");
        // Without bounds she circles as ever.
        let free = circle_spot(&[], at, at, 0.0).unwrap();
        assert!((free.distance(at) - CIRCLE).abs() < 1e-3);
    }

    // AllCon002's airstrike region is watched on "enter", then on "exit"
    // while she is in it: she may leave it. PmcCon018's bounds are watched
    // on "exit" first: kept, and gone back into once left.
    #[test]
    fn a_region_first_waited_for_is_no_boundary() {
        let region = |guid| Keep {
            guid,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: Vec::new(),
            },
            centre: [0.0, 0.0],
            yaw: 0.0,
        };
        let guids = |k: Vec<Keep>| k.iter().map(|k| k.guid).collect::<Vec<_>>();
        let (strikes, bounds) = (0x134dcb, 0x1400f3);
        let mut auto = Autoplay::default();
        assert_eq!(
            guids(auto.sort_regions(vec![region(bounds)], vec![region(strikes)])),
            [bounds]
        );
        assert_eq!(
            guids(auto.sort_regions(vec![region(bounds), region(strikes)], vec![])),
            [bounds]
        );
        assert_eq!(
            guids(auto.sort_regions(vec![region(strikes)], vec![region(bounds)])),
            [bounds]
        );
    }

    // b3r: stuck driving against a building at the start, she passed 40
    // road points over in 1000 s and never moved. A pass over is allowed
    // once she has moved PASS_MOVED since the last; before, she hops.
    #[test]
    fn road_points_are_passed_over_only_after_moving() {
        let stuck = Vec3::new(2771.7, -32.5, -1.9);
        let again = |to: Vec3| passes_again(Some(stuck), stuck + to, PASS_MOVED);
        assert!(passes_again(None, stuck, PASS_MOVED));
        assert!(!again(Vec3::new(0.3, 0.0, 0.2)));
        assert!(!again(Vec3::new(0.0, 4.0, 0.0)));
        assert!(again(Vec3::new(6.0, 0.0, 0.0)));
    }

    // Nightly 12-15: ChiCon002 in the Chinese HQ's yard and PirCon052
    // between two spots 30 m apart passed a road point over every 20 s and
    // never hopped. Still about where she last passed one over, she hops;
    // well on her way along the road, she may pass another.
    #[test]
    fn walking_round_and_round_passes_only_one_road_point_over() {
        let yard = Vec3::new(-2367.0, 11.0, 1008.0);
        assert!(passes_again(None, yard, WANDER_LEFT));
        for p in [
            Vec3::new(-2371.0, 11.0, 1006.0),
            Vec3::new(-2378.0, 11.0, 1016.0),
        ] {
            assert!(!passes_again(Some(yard), p, WANDER_LEFT));
        }
        let pier = Vec3::new(2090.7, -29.4, 1561.9);
        assert!(!passes_again(
            Some(pier),
            Vec3::new(2060.4, -29.4, 1559.7),
            WANDER_LEFT
        ));
        let on = yard + Vec3::new(0.0, 0.0, -RUN * WANDER);
        assert!(passes_again(Some(yard), on, WANDER_LEFT));
    }

    // b3h: no road within reach gives a way of no points; it is not found
    // again every tick, only once she has moved ROAD_REPLAN or the place
    // has.
    #[test]
    fn an_empty_road_way_is_kept_until_she_moves_on() {
        let goal = Vec3::new(2543.0, -34.0, 1499.0);
        let planned_at = Vec3::new(3219.7, 128.5, -2005.6);
        let w = RoadWay {
            goal,
            points: Vec::new(),
            head: None,
            planned_at,
        };
        assert!(!w.stale(goal, planned_at));
        assert!(!w.stale(goal, planned_at + Vec3::new(50.0, 0.0, 50.0)));
        assert!(w.stale(goal, planned_at + Vec3::new(ROAD_REPLAN + 1.0, 0.0, 0.0)));
        assert!(w.stale(goal + Vec3::new(ROAD_REPLAN + 1.0, 0.0, 0.0), planned_at));
        // A way with points: stale only once she has strayed from all.
        let road = vec![
            Vec3::new(2891.0, -25.0, -1192.0),
            Vec3::new(2819.0, -34.0, 1276.0),
        ];
        let w = RoadWay {
            goal,
            points: road,
            head: None,
            planned_at,
        };
        let w = RoadWay {
            planned_at: Vec3::new(2851.3, 18.3, -1506.9),
            ..w
        };
        assert!(!w.stale(goal, Vec3::new(2872.4, 16.3, -1493.4)));
        assert!(w.stale(goal, Vec3::new(2851.3, 18.3, -1506.9 - ROAD_REPLAN - 60.0)));
    }

    // The road point she heads for stays hers while she is short of it
    // (b3f/b3h: 317 m from the first); once there, the next one on.
    #[test]
    fn the_road_point_headed_for_is_kept_until_reached() {
        let way = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 300.0),
            Vec3::new(0.0, 0.0, 600.0),
            Vec3::new(0.0, 0.0, 900.0),
        ];
        let start = Vec3::new(0.0, 0.0, -317.0);
        let first = next_head(&way, start, None, false);
        assert_eq!(first, 0);
        // Wandering about short of it, never nearer than 40 m: still it.
        for p in [Vec3::new(30.0, 0.0, -100.0), Vec3::new(-25.0, 0.0, -60.0)] {
            assert_eq!(next_head(&way, p, Some(first), false), first);
        }
        // There: the first point at least ROAD_AHEAD on.
        assert_eq!(
            next_head(&way, Vec3::new(0.0, 0.0, -10.0), Some(first), false),
            1
        );
        // Out of reach (her hops went to and fro): the next one, though she
        // is nowhere near it.
        assert_eq!(next_head(&way, start, Some(first), true), 1);
        // Past the last: the place itself.
        assert_eq!(next_head(&way, start, Some(3), true), way.len());
    }

    // A road round the foot of a hill (invented), the hill inside its bend
    // no steeper than a truck takes, as where PirCon002's rum was lost
    // (nightly 12-28). She is taken along her way as `drive` steers for it:
    // laden, she stays by the road; empty, she cuts over the hill (what a
    // laden truck did too).
    #[test]
    fn a_laden_truck_keeps_to_the_road_round_a_hill() {
        let hill = |x: f32, z: f32| {
            let r = Vec2::new(x - 55.0, z - 55.0).length();
            (0.3 * (45.0 - r)).max(0.0)
        };
        let n = 91;
        let at = |i: u32| -20.0 + 2.0 * i as f32;
        let ground: Vec<Vec3> = (0..n * n)
            .map(|k| {
                let (x, z) = (at(k % n), at(k / n));
                Vec3::new(x, hill(x, z), z)
            })
            .collect();
        let mut triangles = Vec::new();
        for k in 0..n - 1 {
            for i in 0..n - 1 {
                let a = k * n + i;
                triangles.push([a, a + n, a + 1]);
                triangles.push([a + 1, a + n, a + n + 1]);
            }
        }
        let mut physics = Physics::new();
        let shape = m2_engine::CollisionShape::mesh(&ground, &triangles).unwrap();
        physics.add_static(
            StaticKey::Cell(1),
            &shape,
            Vec3::ZERO,
            m2_math::glam::Quat::IDENTITY,
        );
        physics.step(1.0 / 60.0);
        // Along z = 0, then up x = 100 (its corner cut off a little).
        let road: Vec<Vec3> = [
            (0.0, 0.0),
            (30.0, 0.0),
            (60.0, 0.0),
            (90.0, 0.0),
            (100.0, 10.0),
            (100.0, 40.0),
            (100.0, 70.0),
            (100.0, 100.0),
            (100.0, 140.0),
        ]
        .map(|(x, z)| Vec3::new(x, 0.0, z))
        .to_vec();
        let mover = Mover {
            cell: DRIVE_CELL,
            steepest: ON_WHEELS,
            wades: false,
            skip: None,
            afloat: None,
        };
        // How far up the hill and off the road she gets, and where to.
        let drive = |laden: bool| {
            let mut way = RoadWay {
                goal: *road.last().unwrap(),
                points: road.clone(),
                head: None,
                planned_at: Vec3::ZERO,
            };
            let (mut pos, mut up, mut off) = (Vec3::ZERO, 0f32, 0f32);
            let mut route: Option<Route> = None;
            for _ in 0..1000 {
                way.head_on(pos, false, laden);
                if !way.under_way() {
                    break;
                }
                let to = way.points[way.head.unwrap()];
                if route.as_ref().is_none_or(|r| r.goal != to) {
                    route = Some(Route::plan_avoiding(&physics, mover, (pos, to), -50.0, &[]));
                }
                let ahead = LOOK_AHEAD + LADEN_SPEED * LOOK_TIME;
                let (toward, _) = route.as_mut().unwrap().steer(pos, ahead);
                let step = (toward - pos).with_y(0.0).clamp_length_max(1.0);
                pos = (pos + step).with_y(hill(pos.x + step.x, pos.z + step.z));
                up = up.max(pos.y);
                let nearest = road
                    .windows(2)
                    .map(|w| {
                        let (a, line) = (w[0], w[1] - w[0]);
                        let p = pos.with_y(0.0);
                        let t = ((p - a).dot(line) / line.length_squared()).clamp(0.0, 1.0);
                        p.distance(a + line * t)
                    })
                    .fold(f32::INFINITY, f32::min);
                off = off.max(nearest);
            }
            (up, off, pos)
        };
        let (up, off, end) = drive(true);
        assert!(end.distance(*road.last().unwrap()) < 10.0, "got to {end}");
        // The hill's foot (0.3 up) comes to the road: no farther up it than
        // `LADEN_ROAD_SIDE` off the road there.
        assert!(
            up < 0.3 * LADEN_ROAD_SIDE && off < 6.0,
            "laden: {up:.1} m up, {off:.1} m off"
        );
        let (up, off, _) = drive(false);
        assert!(
            up > 2.0 && off > 15.0,
            "empty: {up:.1} m up, {off:.1} m off"
        );
    }

    // Laden, she leaves her way by road only at its end; and the way to a
    // road point close by is planned, round what she stuck on there.
    #[test]
    fn a_laden_truck_goes_by_road_to_the_roads_end() {
        let mut way = RoadWay {
            goal: Vec3::new(0.0, 0.0, 900.0),
            points: vec![Vec3::ZERO, Vec3::new(0.0, 0.0, 880.0)],
            head: Some(1),
            planned_at: Vec3::ZERO,
        };
        assert!(goes_by_road(Some(&way), ROAD_UNTIL - 100.0, true));
        assert!(!goes_by_road(Some(&way), ROAD_UNTIL - 100.0, false));
        way.head = Some(2);
        assert!(!goes_by_road(Some(&way), ROAD_UNTIL - 100.0, true));
        assert!(!goes_by_road(None, ROAD_FROM - 1.0, true));
        assert!(!straight_at_it(PLAN_FROM - 5.0, true));
        assert!(straight_at_it(PLAN_FROM - 5.0, false));
        assert!(!straight_at_it(PLAN_FROM + 5.0, false));
    }

    // Laden, a point is hers until she has come to it or gone by it: not
    // short of a corner, though the road beyond is near; one passed over
    // for want of headway is not gone back to.
    #[test]
    fn a_laden_trucks_road_point_is_kept_to_the_corner() {
        let p = |x: f32, z: f32| Vec3::new(x, 0.0, z);
        let way = [p(0.0, 0.0), p(50.0, 0.0), p(100.0, 0.0), p(100.0, 60.0)];
        assert_eq!(laden_head(&way, p(0.0, 0.0), None, false), 2);
        assert_eq!(laden_head(&way, p(75.0, 2.0), Some(2), false), 2);
        assert_eq!(laden_head(&way, p(95.0, 1.0), Some(2), false), 3);
        // Gone by wide of it, round what stood there.
        assert_eq!(laden_head(&way, p(110.0, 12.0), Some(2), false), 3);
        assert_eq!(laden_head(&way, p(75.0, 2.0), Some(2), true), 3);
        assert_eq!(laden_head(&way, p(100.0, 55.0), Some(3), false), way.len());
        assert_eq!(laden_head(&way, p(75.0, 2.0), Some(3), true), way.len());
        assert_eq!(laden_head(&[], p(0.0, 0.0), None, false), 0);
    }

    // Laden, her road point does not creep on round a bend, tick by tick: the
    // road from her place on it to that point stays by the straight line,
    // standing still and driving on. Round bends of closely set points, at
    // several sizes (invented).
    #[test]
    fn a_laden_trucks_road_point_does_not_creep_round_a_bend() {
        for (radius, apart) in [
            (60.0f32, 2.0f32),
            (60.0, 5.0),
            (100.0, 5.0),
            (100.0, 10.0),
            (200.0, 5.0),
        ] {
            let on = |s: f32| {
                let a = s / radius;
                Vec3::new(radius * a.sin(), 0.0, radius * (1.0 - a.cos()))
            };
            let length = 1.5 * std::f32::consts::PI * radius;
            let way: Vec<Vec3> = (0..=(length / apart) as usize)
                .map(|i| on(i as f32 * apart))
                .collect();
            // How far the road from `s` along it to point `head` strays
            // from the straight line there.
            let strays = |s: f32, head: usize| {
                let (from, line) = (on(s), way[head] - on(s));
                (0..head)
                    .filter(|&k| k as f32 * apart > s)
                    .map(|k| (way[k] - from).cross(line).length() / line.length())
                    .fold(0.0, f32::max)
            };
            // A little over: she drives on to a point once it is hers.
            let most = LADEN_ROAD_SIDE + 0.1;
            let mut head = None;
            for _ in 0..60 {
                head = Some(laden_head(&way, on(1.0), head, false));
                let off = strays(1.0, head.unwrap());
                assert!(off <= most, "standing, r {radius}, {apart} m: {off:.1} m");
            }
            let mut s = 1.0;
            while s < length - 20.0 {
                let next = laden_head(&way, on(s), head, false);
                assert!(Some(next) >= head, "never back");
                assert!(way[next].distance(on(s)) > 8.0, "ahead of her");
                let off = strays(s, next);
                assert!(off <= most, "driving, r {radius}, {apart} m: {off:.1} m");
                head = Some(next);
                s += 0.2;
            }
        }
    }

    // b3f/b3h: the first road point, 317 m off over the ground, can't be
    // got to. Instead of a hop, the next road point becomes hers; once
    // none is left, hopping is back to the old recovery.
    #[test]
    fn an_unreachable_first_road_point_is_passed_over_not_hopped_to() {
        let mut auto = Autoplay::default();
        assert!(!auto.pass_road_point("test"));
        let stall = Vec3::new(2851.3, 18.3, -1506.9);
        let points = vec![
            Vec3::new(2891.0, -25.0, -1192.0),
            Vec3::new(2880.0, -30.0, -900.0),
            Vec3::new(2819.0, -34.0, 1276.0),
        ];
        let mut road = RoadWay {
            goal: Vec3::new(2543.0, -34.0, 1499.0),
            points,
            head: Some(0),
            planned_at: stall,
        };
        road.head = Some(next_head(&road.points, stall, road.head, false));
        assert_eq!(road.head, Some(0));
        auto.road_way = Some(road);
        assert!(auto.pass_road_point("test"));
        assert!(auto.road_skip);
        let road = auto.road_way.as_mut().unwrap();
        road.head = Some(next_head(&road.points, stall, road.head, true));
        assert_eq!(road.head, Some(1));
        road.head = Some(road.points.len());
        assert!(!auto.pass_road_point("test"));
    }

    // b3h's hops: (2872.4, -1493.4) -> (2851.3, -1506.9), then back. The
    // hop back is the oscillation; a hop on elsewhere isn't.
    #[test]
    fn a_hop_back_where_the_last_started_is_an_oscillation() {
        let a = Vec3::new(2872.4, 16.3, -1493.4);
        let b = Vec3::new(2851.3, 18.3, -1506.9);
        let hops = [(a, b)];
        assert_eq!(oscillation(&hops, b, a, true), Some((a, b)));
        assert_eq!(
            oscillation(&hops, b, b + Vec3::new(0.0, 0.0, 25.0), true),
            None
        );
        assert_eq!(oscillation(&[], b, a, true), None);
        // Off the road there is nothing to do instead: back she hops.
        assert_eq!(oscillation(&hops, b, a, false), None);
        // From somewhere else, back to A: not the same to and fro.
        assert_eq!(
            oscillation(&hops, b + Vec3::new(30.0, 0.0, 0.0), a, true),
            None
        );
    }

    // She takes to the road beyond ROAD_FROM and, once on it, keeps to it
    // down to ROAD_UNTIL, so a place near ROAD_FROM can't flip her.
    #[test]
    fn the_road_is_kept_until_the_place_is_near() {
        assert!(!keeps_to_road(false, 796.0));
        assert!(keeps_to_road(false, 800.0));
        assert!(keeps_to_road(true, 796.0));
        assert!(keeps_to_road(true, ROAD_UNTIL));
        assert!(!keeps_to_road(true, ROAD_UNTIL - 1.0));
    }

    // A thing the scripts wait for her to see: the nearest within reach
    // is chosen; too near she steps back, a few metres off she looks, from
    // 60 m or 120 m she walks back to it, and beyond LOOK_SEEK she leaves it.
    #[test]
    fn a_thing_to_see_is_gone_back_to_then_looked_at() {
        let here = Vec3::new(100.0, 0.0, 100.0);
        let near = here + Vec3::new(120.0, 2.0, 0.0);
        let far = here + Vec3::new(LOOK_SEEK + 1.0, 0.0, 0.0);
        assert_eq!(nearest_sight(&[far, near], here), Some(near));
        assert_eq!(nearest_sight(&[far], here), None);
        let thing = near;
        assert_eq!(
            sight_step(thing, thing + Vec3::new(2.0, -1.0, 0.0)),
            SightStep::BackOff
        );
        assert_eq!(
            sight_step(thing, thing + Vec3::new(8.0, -1.0, 0.0)),
            SightStep::Look
        );
        assert_eq!(
            sight_step(thing, thing + Vec3::new(58.8, -1.0, -11.9)),
            SightStep::Go
        );
        assert_eq!(
            sight_step(thing, thing + Vec3::new(120.0, -1.0, -8.0)),
            SightStep::Go
        );
    }

    // OilCon020's gun drop: a place and 15 m, flat, 1 pickup of those on
    // the truck. b3i stopped just outside (the crates 15.6 m off); b3c 7 m
    // nearer, inside.
    #[test]
    fn a_delivery_is_there_only_inside_its_radius_or_region() {
        let at = Vec3::new(2510.0, -34.0, 1555.0);
        let gun = |off: f32| (7, at + Vec3::new(0.0, 3.0, -off), None);
        let d = |targets| Delivery {
            dest: 0xfa748,
            at,
            radius: Some(15.0),
            xz: true,
            quota: 1,
            targets,
            of_her: false,
            enter: None,
        };
        // Just outside, entering, inside.
        assert!(!d(vec![gun(15.6)]).arrived());
        assert!(d(vec![gun(15.0)]).arrived());
        assert!(d(vec![gun(7.0)]).arrived());
        // Flat: 3 m up doesn't count.
        assert!(d(vec![gun(14.9)]).arrived());
        // A quota of 2 needs two there.
        let two = Delivery {
            quota: 2,
            ..d(vec![gun(7.0), gun(20.0)])
        };
        assert!(!two.arrived());
        // A region answers for itself, whatever the radius says.
        let region = Delivery {
            radius: None,
            ..d(vec![(7, at + Vec3::new(0.0, 0.0, -40.0), Some(true))])
        };
        assert!(region.arrived());
        let outside = Delivery {
            radius: None,
            ..d(vec![(7, at, Some(false))])
        };
        assert!(!outside.arrived());
    }

    // PmcCon001's "Go to Solano's Villa": the marker on the edge of the
    // region, which lies to one side of it.
    #[test]
    fn she_goes_into_a_region_not_to_its_marker_on_the_edge() {
        let at = Vec3::new(2719.7, -13.9, -1083.7);
        let turned = std::f32::consts::FRAC_PI_4;
        let region = |centre: [f32; 2]| Keep {
            guid: 0xfab39,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![
                    [-100.0, -100.0],
                    [100.0, -100.0],
                    [100.0, 100.0],
                    [-100.0, 100.0],
                ],
            },
            centre,
            yaw: turned,
        };
        // Its middle 99.9 m from the marker, across the edge.
        let off = 99.9 * turned.sin();
        let villa = region([at.x - off, at.z + off]);
        assert!(villa.holds(at));
        assert!(!villa.holds(at + Vec3::new(1.0, 0.0, 0.0)));
        let to = enter_point(&villa, at);
        assert!(to.distance(at) <= 5.0, "{to}");
        // Stopping anywhere within reach of it is inside.
        for i in 0..36u8 {
            let a = f32::from(i) * 10f32.to_radians();
            assert!(villa.holds(to + Vec3::new(a.sin(), 0.0, a.cos()) * ARRIVE));
        }
        // A marker well inside is gone to itself, and so is one with no
        // region near.
        assert_eq!(enter_point(&region([at.x, at.z]), at), at);
        assert_eq!(enter_point(&region([at.x + 900.0, at.z]), at), at);
    }

    // VzaCon001's "Rescue Carmona": her to `region_vza_youwin`, the hotel
    // courtyard (the run on cf197509 stalled the AMX30 23-34 m off, outside
    // it, and drove round it till the cap).
    #[test]
    fn a_stall_near_a_delivery_of_her_is_walked_from() {
        let hotel = Vec3::new(-1421.5, 26.0, 3052.0);
        let her = |inside: bool| Delivery {
            dest: 0xb35d0,
            at: hotel,
            radius: Some(5.0),
            xz: true,
            quota: 1,
            targets: vec![(1, Vec3::new(-1447.3, 24.7, 3046.0), Some(inside))],
            of_her: true,
            enter: None,
        };
        let outside = her(false);
        assert!(walk_in_from_stall(false, false, 27.0, Some(&outside)));
        // Too far yet: driven on.
        assert!(!walk_in_from_stall(false, false, 60.0, Some(&outside)));
        // Already inside: nothing to walk to.
        assert!(!walk_in_from_stall(false, false, 27.0, Some(&her(true))));
        // A boat, goods aboard, or a delivery of something else: stays in.
        assert!(!walk_in_from_stall(true, false, 27.0, Some(&outside)));
        assert!(!walk_in_from_stall(false, true, 27.0, Some(&outside)));
        let truck = Delivery {
            of_her: false,
            ..outside.clone()
        };
        assert!(!walk_in_from_stall(false, false, 27.0, Some(&truck)));
        assert!(!walk_in_from_stall(false, false, 27.0, None));
    }

    // A box of the carbine's rounds is wanted while it has room for them,
    // as walking over it takes it.
    #[test]
    fn rifle_ammunition_is_wanted_while_there_is_room() {
        use crate::flights::{Leaves, Pickup};
        use m2_engine::TemplateInfo;
        use m2_engine::pickup::{Leavings, PickupInfo};
        use std::collections::HashMap;
        let (gun, round, small) = (0x8000_0010, 0x8000_0011, 0x8000_0012);
        let templates = Templates {
            by_name: HashMap::from([(
                "carbine".to_owned(),
                TemplateInfo {
                    model: Some(0xabc),
                    vehicle: None,
                    engine: None,
                    person: false,
                    human: false,
                },
            )]),
            names: HashMap::from([
                (gun, "Carbine".to_owned()),
                (round, "Carbine Round".to_owned()),
                (small, "Ammo Pickup (Small)".to_owned()),
            ]),
            leavings: Leavings {
                pickups: HashMap::from([(
                    small,
                    PickupInfo {
                        kind: 1,
                        radius: 1.0,
                        ammo: Some(round),
                        rounds: 3,
                        gives: vec![(round, 3)],
                        walked: vec![(round, 3)],
                        heals: 0,
                        icon: None,
                        effect: None,
                    },
                )]),
                // The carbine fires the round, by its model.
                ammo: HashMap::from([(gun, round)]),
                ..Leavings::default()
            },
            ..Templates::default()
        };
        let mut combat = Combat::default();
        combat.carbine.template = Some(gun);
        combat.carbine_only();
        let p = Pickup {
            from: 0x4000_0001,
            what: Leaves {
                template: small,
                ..Leaves::default()
            },
            at: Vec3::ZERO,
            yaw: 0.0,
        };
        assert!(combat.rifle_rounds.stored < combat.rifle.spare);
        assert!(wanted(&templates, &combat, &p));
        combat.rifle_rounds.stored = combat.rifle.spare;
        assert!(!wanted(&templates, &combat, &p));
        // Nothing of hers takes it: not wanted.
        assert!(!wanted(&Templates::default(), &Combat::default(), &p));
    }

    /// A weapon she would take up lying at `at`, left by `from`.
    fn a_launcher(from: u32, at: Vec3) -> crate::flights::Pickup {
        crate::flights::Pickup {
            from,
            what: crate::flights::Leaves {
                template: 0x8000_0010,
                reach: 1.0,
                weapon: Some(Weapon::Rpg),
                ..Default::default()
            },
            at,
            yaw: 0.0,
        }
    }

    /// Ammunition and supplies go as she walks over them, so the bot presses
    /// no key at them, which would take the gun beside them.
    #[test]
    fn the_bot_presses_no_key_at_what_is_walked_over() {
        use m2_engine::pickup::{AMMUNITION, PickupInfo};
        let (key, dt) = ((7, 60), 1.0 / 60.0);
        let mut rounds = a_launcher(7, Vec3::ZERO);
        (rounds.what.template, rounds.what.weapon) = (60, None);
        let mut game = on_foot_among(vec![rounds]);
        let mut index = m2_engine::WorldIndex::default();
        let info = PickupInfo {
            kind: AMMUNITION,
            radius: 1.0,
            ammo: None,
            rounds: 0,
            gives: Vec::new(),
            walked: Vec::new(),
            heals: 0,
            icon: None,
            effect: None,
        };
        index.template_db.leavings.pickups.insert(60, info);
        game.scene.world = Some(m2_engine::World::by_hand(index).unwrap());
        let mut auto = Autoplay {
            pressed: f32::INFINITY,
            ..Autoplay::default()
        };
        assert!(!auto.take(&mut game, key, dt).use_pressed);
    }

    /// A game with her on foot on made-up ground, with only her rifle, and
    /// `pickups` lying about.
    fn on_foot_among(pickups: Vec<crate::flights::Pickup>) -> Game {
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(
            scene,
            crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
        );
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.landed = true;
        game.on_foot = true;
        game.scene.player = Some(p);
        game.combat.carbine_only();
        for p in pickups {
            game.scene.flights.leave(p);
        }
        game
    }

    /// A vehicle parked at the origin.
    fn parked(spec: m2_engine::VehicleSpec) -> crate::scene::ParkedVehicle {
        crate::scene::ParkedVehicle {
            spec,
            model: crate::npc::tests::empty_model(),
            id: None,
            wrecked: false,
            guid: Some(0x82),
            spot: Some((0x82, Vec3::ZERO, 0.0)),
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
        }
    }

    fn stand_at(game: &mut Game, at: Vec3) {
        game.scene.player.as_mut().unwrap().character.position = at;
    }

    /// Her on foot at the origin by an unarmed car of hers, and a mark
    /// `kind` at `at`.
    fn by_her_car(kind: &str, at: Vec3) -> (Game, [Mark; 1]) {
        let mut game = on_foot_among(vec![]);
        let mut spec = crate::npc::tests::tank(Default::default());
        spec.kind = "car".into();
        spec.muzzle = None;
        game.scene.vehicles.push(parked(spec));
        let mark = Mark {
            target: 0x51,
            kind: kind.into(),
            name: "Made-up place".into(),
            at,
            alive: true,
            mission: None,
            secondary: false,
        };
        (game, [mark])
    }

    /// ChiCon002 on the 12-28 nightly, on made-up places: the bridge to
    /// bomb 71 m off on the flat and 118 m down, she got into her car for
    /// it and out again to call the bomb, by turns to the time limit. Bot
    /// behaviour, not the game's.
    #[test]
    fn a_target_far_above_or_below_is_not_boarded_for_and_left_by_turns() {
        const DT: f32 = 1.0 / 60.0;
        let played = |at: Vec3| {
            let (mut game, marks) = by_her_car("destroy", at);
            game.scene.props.sturdy.insert(0x51);
            game.scene.player.as_mut().unwrap().driving = Some(0);
            let mut auto = Autoplay::default();
            let (mut boarded, mut left) = (0, 0);
            for _ in 0..(20.0 / DT) as usize {
                let intent = auto.step(&mut game, &marks, &[], &[], DT);
                let p = game.scene.player.as_mut().unwrap();
                // The game's part, not run here: in and out at once.
                if p.driving.is_some() && intent.use_pressed {
                    p.driving = None;
                    left += 1;
                } else if p.driving.is_none() && matches!(auto.goal, Some(Goal::Board(0))) {
                    p.driving = Some(0);
                    boarded += 1;
                }
            }
            (boarded, left)
        };
        for y in [-118.0, 118.0] {
            assert_eq!(played(Vec3::new(71.0, y, 0.0)), (0, 1), "{y} m up");
        }
        // Far on the flat, the car is still taken.
        let (mut game, marks) = by_her_car("destroy", Vec3::X * (RIDE_FOR + 5.0));
        game.scene.props.sturdy.insert(0x51);
        let mut auto = Autoplay::default();
        auto.step(&mut game, &marks, &[], &[], DT);
        assert!(matches!(auto.goal, Some(Goal::Board(0))), "{:?}", auto.goal);
    }

    /// The same for a place to get to: stuck driving within [`RIDE_FOR`]
    /// of it on the flat she gets out, so its height is no reason to get
    /// back in. Bot behaviour, not the game's.
    #[test]
    fn a_place_far_above_or_below_is_walked_to() {
        let goal = |at: Vec3| {
            let (mut game, marks) = by_her_car("objective", at);
            let mut auto = Autoplay::default();
            auto.step(&mut game, &marks, &[], &[], 1.0 / 60.0);
            auto.goal
        };
        for y in [-118.0, 118.0] {
            let goal = goal(Vec3::new(71.0, y, 0.0));
            assert!(
                matches!(goal, Some(Goal::Reach { target: 0x51, .. })),
                "{y} m up: {goal:?}"
            );
        }
        let far = goal(Vec3::X * (RIDE_FOR + 5.0));
        assert!(matches!(far, Some(Goal::Board(0))), "{far:?}");
    }

    /// PmcCon001 on the 12-28 nightly, on made-up places: with a tank to
    /// hijack marked beside her she went up to 164 m off for dead soldiers'
    /// guns. With something to use marked, only what lies close is fetched.
    /// Bot behaviour, not the game's.
    #[test]
    fn a_tank_to_hijack_comes_before_far_pickups() {
        let goal = |off: f32, marked: bool| {
            let mut game = on_foot_among(vec![a_launcher(7, Vec3::X * off)]);
            let tank = Mark {
                target: 0x51,
                kind: ACTION_KIND.into(),
                name: "Made-up tank".into(),
                at: Vec3::new(0.0, 0.0, 5.0),
                alive: true,
                mission: None,
                secondary: false,
            };
            let marks: Vec<Mark> = marked.then_some(tank).into_iter().collect();
            let mut auto = Autoplay::default();
            auto.step(&mut game, &marks, &[], &[], 1.0 / 60.0);
            auto.goal
        };
        let took = |g: &Option<Goal>| matches!(g, Some(Goal::Take((7, _))));
        let far = goal(BUSY_NEAR + 5.0, true);
        assert!(far.is_some() && !took(&far), "{far:?}");
        assert!(took(&goal(BUSY_NEAR - 5.0, true)));
        // Nothing to do meanwhile: fetched from afar, as before.
        assert!(took(&goal(BUSY_NEAR + 5.0, false)));
    }

    /// The nightly of 12-28: a pickup more than 10 s' walk off was left
    /// lying as she got there. She presses the key for it, and leaves it
    /// only after [`TAKE_AT`] over it. The clock is the steps'.
    #[test]
    fn a_pickup_a_long_walk_off_is_still_taken() {
        const DT: f32 = 1.0 / 60.0;
        let (at, key) = (Vec3::X * 60.0, (7, 0x8000_0010));
        let mut game = on_foot_among(vec![a_launcher(7, at)]);
        let mut auto = Autoplay::default();
        for _ in 0..(1.5 * TAKE_AT / DT) as usize {
            auto.take(&mut game, key, DT);
            auto.clock += DT;
        }
        stand_at(&mut game, at);
        auto.pressed = PRESS_GAP + 1.0;
        assert!(auto.take(&mut game, key, DT).use_pressed);
        assert!(auto.left_lying.is_empty());
        // It never comes: left after a while over it.
        for _ in 0..((TAKE_AT - 0.5) / DT) as usize {
            auto.take(&mut game, key, DT);
            auto.clock += DT;
        }
        assert!(auto.left_lying.is_empty());
        for _ in 0..(1.0 / DT) as usize {
            auto.take(&mut game, key, DT);
            auto.clock += DT;
        }
        assert!(auto.left_lying.contains(&key));
    }

    /// The nightly of 12-28: two grenades 5.6 m off, and she went for the
    /// one and the other by turns for 100 s. She keeps to the one she set
    /// out for, unless another is clearly nearer.
    #[test]
    fn she_keeps_to_the_pickup_she_set_out_for() {
        let mut game = on_foot_among(vec![
            a_launcher(7, Vec3::new(5.0, 0.0, 3.0)),
            a_launcher(8, Vec3::new(5.0, 0.0, -3.0)),
        ]);
        let mut auto = Autoplay::default();
        let mut went = |z: f32| {
            stand_at(&mut game, Vec3::new(0.0, 0.0, z));
            auto.step(&mut game, &[], &[], &[], 1.0 / 60.0);
            match auto.goal {
                Some(Goal::Take((from, _))) => from,
                _ => panic!("{:?}", auto.goal),
            }
        };
        assert_eq!(went(0.3), 7);
        // Swaying either side of the middle, as she did.
        assert_eq!(went(-0.3), 7);
        assert_eq!(went(0.3), 7);
        assert_eq!(went(-3.0), 8);
    }

    const EXEC: u32 = 7;

    /// Her on foot at the origin, and [`EXEC`] following her as the
    /// scripts' `MrxFollow` has it: a move from 4 m, given up past 30 m.
    fn led_game() -> Game {
        use crate::npc::tests::{ground, kind, spawn};
        let mut game = on_foot_among(vec![]);
        let mut physics = ground();
        let people = &mut game.scene.people;
        people.kinds.push(kind("vz_hum_soldier", false));
        let layers = [spawn(EXEC, "VZ Soldier 01", 0.0)];
        for _ in 0..30 {
            people.update(&mut physics, &layers, Vec3::ZERO, None, 1.0 / 60.0);
        }
        let role = m2_game::follow_role::FollowRole {
            target: 1,
            min_distance: 2.0,
            move_distance: 4.0,
            max_distance: 30.0,
            priority: 12.6,
            idle_priority: -0.9,
            hard: true,
        };
        people.follow(EXEC, Some(4.0), Some(role));
        assert_eq!(people.follow_ranges().len(), 1);
        stand_at(&mut game, Vec3::ZERO);
        put_exec(&mut game, Vec3::ZERO);
        game
    }

    /// The bot having lost [`EXEC`] once, who follows her again.
    fn lost_once(game: &mut Game) -> Autoplay {
        let mut auto = Autoplay::default();
        auto.step(game, &[], &[], &[], 1.0 / 60.0);
        let (_, _, role) = game.scene.people.follow_ranges()[0];
        game.scene.people.follow(EXEC, None, None);
        let marks = [marked(EXEC, ACTION_KIND, Vec3::Z * 40.0)];
        auto.step(game, &marks, &[], &[], 1.0 / 60.0);
        assert!(auto.lost.contains(&EXEC));
        game.scene.people.follow(EXEC, Some(4.0), Some(role));
        auto
    }

    fn put_exec(game: &mut Game, at: Vec3) {
        let people = &mut game.scene.people;
        let i = people.index_of(EXEC).unwrap();
        people.npcs[i].character.position = at;
    }

    fn marked(target: u32, kind: &str, at: Vec3) -> Mark {
        Mark {
            target,
            kind: kind.into(),
            name: "Made-up mark".into(),
            at,
            alive: true,
            mission: None,
            secondary: false,
        }
    }

    /// OilCon001 on the 12-28 nightly, on made-up ground: she covers
    /// up to 12 m/s and the executive 5.7 (both from its log), and 30 m
    /// behind he gives up. Having lost him once she waits for him on the way,
    /// gets there with him
    /// at no great loss of time, and never hops. The places are moved here
    /// by the steps' clock. Bot behaviour, not the game's.
    #[test]
    fn she_does_not_outrun_one_following_her() {
        const DT: f32 = 1.0 / 60.0;
        let place = Vec3::Z * 120.0;
        let mut game = led_game();
        let mut auto = lost_once(&mut game);
        let (mut her, mut him) = (0.0f32, 0.0f32);
        let mut took = 0.0;
        while her < place.z - 3.0 {
            stand_at(&mut game, Vec3::Z * her);
            put_exec(&mut game, Vec3::Z * him);
            let steps = game.scene.people.follow_steps(Some((Vec3::Z * her, false)));
            assert!(steps.is_empty(), "{steps:?} at {her:.0} m");
            let marks = [marked(0x51, "deliverable", place)];
            let go = auto.step(&mut game, &marks, &[], &[], DT);
            if go.movement != Vec2::ZERO {
                her += 12.0 * DT;
            }
            if her - him > 4.0 {
                him += 5.7 * DT;
            }
            took += DT;
            assert!(took < 25.0, "at {her:.0} m, him at {him:.0} m");
        }
        assert!(auto.hops.is_empty());
    }

    /// Steps till she walks on toward a place 100 m off, with [`EXEC`] 20 m
    /// behind her and staying there: the seconds she stood.
    fn stands_for(game: &mut Game, auto: &mut Autoplay) -> f32 {
        const DT: f32 = 1.0 / 60.0;
        let marks = [marked(0x51, "deliverable", Vec3::Z * 100.0)];
        put_exec(game, Vec3::NEG_Z * 20.0);
        let mut stood = 0.0;
        while auto.step(game, &marks, &[], &[], DT).movement == Vec2::ZERO {
            stood += DT;
            assert!(stood < 60.0, "she stands for good");
        }
        stood
    }

    /// One held up on the way is waited for once, not without end, and
    /// again once he has caught up.
    #[test]
    fn one_who_comes_no_nearer_is_not_waited_for_again() {
        let mut game = led_game();
        let mut auto = lost_once(&mut game);
        let stood = stands_for(&mut game, &mut auto);
        assert!((stood - LED_STUCK).abs() < 1.0, "{stood}");
        for _ in 0..60 {
            assert_eq!(stands_for(&mut game, &mut auto), 0.0);
        }
        put_exec(&mut game, Vec3::NEG_Z * 5.0);
        auto.step(
            &mut game,
            &[marked(0x51, "deliverable", Vec3::Z * 100.0)],
            &[],
            &[],
            1.0 / 60.0,
        );
        assert!(stands_for(&mut game, &mut auto) > 1.0);
    }

    /// Not waited for: one she never lost (other contracts' escorts, led as
    /// before), one whose role lets him farther behind, and one the scripts
    /// sent along a route, whose role stands but who doesn't come.
    #[test]
    fn only_one_lost_before_and_following_is_waited_for() {
        let mut game = led_game();
        assert_eq!(stands_for(&mut game, &mut Autoplay::default()), 0.0);

        let mut game = led_game();
        let mut auto = lost_once(&mut game);
        let (_, _, mut role) = game.scene.people.follow_ranges()[0];
        role.max_distance = 50.0;
        game.scene.people.follow(EXEC, Some(4.0), Some(role));
        assert_eq!(stands_for(&mut game, &mut auto), 0.0);

        let mut game = led_game();
        let mut auto = lost_once(&mut game);
        game.scene.people.walk(EXEC, vec![Vec3::NEG_Z * 20.0]);
        assert!(game.scene.people.follows_her(EXEC));
        assert_eq!(stands_for(&mut game, &mut auto), 0.0);
    }

    /// OilCon001 on the 12-28 nightly, on made-up places: driving back to
    /// the executive she had lost, she got out 15 m from him, just as he
    /// followed again and got in. She stays at the wheel for him, for a
    /// while; for a prompt on anyone else she gets out, as before.
    #[test]
    fn she_stays_at_the_wheel_for_one_she_lost() {
        const DT: f32 = 1.0 / 60.0;
        let gets_out = |lost: bool, waited: Option<f32>| {
            let mut game = led_game();
            let mut auto = Autoplay::default();
            if lost {
                auto.step(&mut game, &[], &[], &[], DT);
            }
            game.scene.people.follow(EXEC, None, None);
            let spec = crate::npc::tests::tank(Default::default());
            game.scene.vehicles.push(parked(spec));
            game.scene.player.as_mut().unwrap().driving = Some(0);
            let at = game.focus() + Vec3::Z * 12.0;
            put_exec(&mut game, at);
            let marks = [marked(EXEC, ACTION_KIND, at)];
            auto.step(&mut game, &marks, &[], &[], DT);
            assert!(matches!(auto.goal, Some(Goal::Reach { target: EXEC, .. })));
            // Stopped where she is, 12 m off, short of [`PICK_UP_NEAR`].
            for _ in 0..(waited.unwrap_or(0.0) / DT) as usize {
                auto.step(&mut game, &marks, &[], &[], DT);
            }
            auto.leave
        };
        assert!(!gets_out(true, None));
        assert!(!gets_out(true, Some(PICK_UP_FOR - 1.0)));
        assert!(gets_out(true, Some(PICK_UP_FOR + 1.0)));
        assert!(gets_out(false, None));
    }

    /// An empty vehicle standing at `at`, a tank's data under another kind
    /// (no cannon).
    fn an_empty_car(guid: u32, at: Vec3) -> crate::scene::ParkedVehicle {
        let mut spec = crate::npc::tests::tank(Default::default());
        spec.kind = "car".to_owned();
        spec.muzzle = None;
        crate::scene::ParkedVehicle {
            spec,
            model: crate::npc::tests::empty_model(),
            id: None,
            wrecked: false,
            guid: Some(guid),
            spot: Some((guid, at, 0.0)),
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
        }
    }

    fn a_mark(kind: &str, off: f32) -> Mark {
        Mark {
            target: 0x51,
            kind: kind.into(),
            name: "Made-up place".into(),
            at: Vec3::Z * off,
            alive: true,
            mission: None,
            secondary: false,
        }
    }

    /// PirCon052 on the 12-28 nightly, on made-up places: 1.6 km to an
    /// outpost on foot, with an empty jeep 27 m from where she set out. Far
    /// off, she takes the nearest empty vehicle by her and drives; near, or
    /// with none to be had, she walks as before. Bot behaviour, not the
    /// game's.
    #[test]
    fn a_far_outpost_is_driven_to_in_an_empty_vehicle_by_her() {
        let on_foot = Some(Goal::Reach {
            target: 0x51,
            at: Vec3::ZERO,
        });
        let walks = |g: &Option<Goal>| {
            g.as_ref()
                .zip(on_foot.as_ref())
                .is_some_and(|(a, b)| a.same(b))
        };
        // The goal with cars at `cars` (metres off to a side), `with` done
        // to them and the bot first.
        type With<'a> = &'a dyn Fn(&mut Game, &mut Autoplay);
        let goal = |off: f32, cars: &[f32], with: With<'_>| {
            let mut game = on_foot_among(Vec::new());
            for (&x, guid) in cars.iter().zip(0x82..) {
                game.scene.vehicles.push(an_empty_car(guid, Vec3::X * x));
            }
            let mut auto = Autoplay::default();
            with(&mut game, &mut auto);
            auto.step(&mut game, &[a_mark("outpost", off)], &[], &[], 1.0 / 60.0);
            auto.goal
        };
        let as_is: With<'_> = &|_, _| ();
        assert_eq!(
            goal(1600.0, &[90.0, 27.0, 60.0], as_is),
            Some(Goal::Board(1))
        );
        // Kept to, once she has set out for it.
        let set_out: With<'_> = &|_, a| a.goal = Some(Goal::Board(0));
        assert_eq!(goal(1600.0, &[90.0, 27.0], set_out), Some(Goal::Board(0)));
        assert_eq!(
            goal(OUTPOST_ON_FOOT + 5.0, &[27.0], as_is),
            Some(Goal::Board(0))
        );
        // Up to that far it stays a walk, a car right by her or not
        // (ChiCon050 on the 12-30 and 12-31 nightlies: 655 m).
        assert!(walks(&goal(OUTPOST_ON_FOOT - 5.0, &[10.0], as_is)));
        assert!(walks(&goal(655.0, &[45.0], as_is)));
        // None to be had: too far off, crewed, wrecked, a boat, or one that
        // got her nowhere before.
        assert!(walks(&goal(1600.0, &[], as_is)));
        assert!(walks(&goal(1600.0, &[RIDE_FRESH + 5.0], as_is)));
        let crewed: With<'_> = &|g, _| {
            g.scene.vehicles[0].crew = vec![("seat_driver".into(), "A Driver".into())];
        };
        assert!(walks(&goal(1600.0, &[27.0], crewed)));
        assert!(walks(
            &goal(1600.0, &[27.0], &|g, _| g.scene.vehicles[0].wrecked = true)
        ));
        let boat: With<'_> = &|g, _| g.scene.vehicles[0].spec.kind = "boat".to_owned();
        assert!(walks(&goal(1600.0, &[27.0], boat)));
        assert!(walks(&goal(1600.0, &[27.0], &|_, a| a
            .stalled_rides
            .push(0))));
        // At the wheel she goes on to it.
        let driving: With<'_> = &|g, _| g.scene.player.as_mut().unwrap().driving = Some(0);
        assert!(walks(&goal(1600.0, &[0.0, 27.0], driving)));
    }

    /// A vehicle that got her nowhere is not taken again, but the next one
    /// in its slot is another vehicle: she takes that. Bot behaviour, not
    /// the game's.
    #[test]
    fn a_vehicle_in_a_stalled_ones_slot_is_taken_to_a_far_outpost() {
        let mut game = on_foot_among(Vec::new());
        (game.scene.vehicles).push(an_empty_car(0x82, Vec3::X * 27.0));
        let mut auto = Autoplay {
            stalled_rides: vec![0],
            ..Default::default()
        };
        let marks = [a_mark("outpost", 1600.0)];
        auto.step(&mut game, &marks, &[], &[], 1.0 / 60.0);
        assert!(matches!(auto.goal, Some(Goal::Reach { target: 0x51, .. })));
        game.scene.vehicles[0].leave();
        (game.scene).fill_slot_for_test(an_empty_car(0x83, Vec3::X * 27.0));
        assert_eq!(game.scene.vehicles.len(), 1);
        auto.step(&mut game, &marks, &[], &[], 1.0 / 60.0);
        assert_eq!(auto.goal, Some(Goal::Board(0)));
    }

    /// One the map or one of its spawners parked: a spot and no guid.
    fn a_parked_car(entity: u32, at: Vec3) -> crate::scene::ParkedVehicle {
        crate::scene::ParkedVehicle {
            guid: None,
            ..an_empty_car(entity, at)
        }
    }

    /// Her goal on foot with a parked car 27 m off and a mark `kind` at
    /// `off`, `with` done to them first.
    fn goal_by_a_parked_car(
        kind: &str,
        off: f32,
        with: &dyn Fn(&mut Game, &mut Autoplay),
    ) -> Option<Goal> {
        let mut game = on_foot_among(Vec::new());
        (game.scene.vehicles).push(a_parked_car(0x82, Vec3::X * 27.0));
        let mut auto = Autoplay::default();
        with(&mut game, &mut auto);
        auto.step(&mut game, &[a_mark(kind, off)], &[], &[], 1.0 / 60.0);
        auto.goal
    }

    /// OilCon001 and ten more on the 12-28 nightly, on made-up places: she
    /// walked kilometres past empty cars the map had parked, as they have no
    /// guid. Bot behaviour, not the game's.
    #[test]
    fn a_parked_car_is_taken_to_a_far_outpost() {
        let goal = |off| goal_by_a_parked_car("outpost", off, &|_, _| ());
        assert_eq!(goal(1600.0), Some(Goal::Board(0)));
        assert_eq!(goal(OUTPOST_ON_FOOT + 5.0), Some(Goal::Board(0)));
        // Up to [`OUTPOST_ON_FOOT`] the walk stays one, past a parked car
        // as past the scripts' (ChiCon050: 655 m).
        for off in [OUTPOST_ON_FOOT - 5.0, 655.0, RIDE_FOR - 5.0] {
            let goal = goal(off);
            assert!(
                matches!(goal, Some(Goal::Reach { .. })),
                "{off} m: {goal:?}"
            );
        }
    }

    /// PirCon052 on the 12-28 nightly, its distances on made-up places: she
    /// set out for an outpost 1596 m off, was on foot again 923 m from it
    /// after a fight, with an empty vehicle 97 m from her, and walked on for
    /// 800 s. One that was far when she set out is driven to from there too,
    /// in the scripts' vehicle or a parked one; one that never was is walked
    /// to. Bot behaviour, not the game's.
    #[test]
    fn on_foot_again_on_the_way_to_a_far_outpost_she_drives_on() {
        // Her goal `then` metres from an outpost first `off` metres from
        // her, a vehicle 97 m from her only by then.
        let goal = |off: f32, then: f32, car: crate::scene::ParkedVehicle| {
            let mut game = on_foot_among(Vec::new());
            let mut auto = Autoplay::default();
            let first = [a_mark("outpost", off)];
            auto.step(&mut game, &first, &[], &[], 1.0 / 60.0);
            assert!(matches!(auto.goal, Some(Goal::Reach { .. })));
            game.scene.vehicles.push(car);
            stand_at(&mut game, Vec3::Z * (off - then));
            auto.step(&mut game, &first, &[], &[], 1.0 / 60.0);
            auto.goal
        };
        let beside = |off: f32, then: f32| Vec3::new(97.0, 0.0, off - then);
        for (what, car) in [
            ("the scripts'", an_empty_car as fn(u32, Vec3) -> _),
            ("a parked one", a_parked_car),
        ] {
            let goal = |off, then| goal(off, then, car(0x82, beside(off, then)));
            assert_eq!(goal(1596.0, 923.0), Some(Goal::Board(0)), "{what}");
            // By the place she walks, and all the way to one no farther off
            // than that at first.
            for (off, then) in [(1596.0, RIDE_FOR - 5.0), (923.0, 923.0), (923.0, 655.0)] {
                let goal = goal(off, then);
                assert!(
                    matches!(goal, Some(Goal::Reach { .. })),
                    "{what}, {off} then {then} m: {goal:?}"
                );
            }
        }
    }

    /// The same, for a place to get to.
    #[test]
    fn a_parked_car_is_taken_to_a_far_place() {
        let goal = |off| goal_by_a_parked_car("objective", off, &|_, _| ());
        assert_eq!(goal(1600.0), Some(Goal::Board(0)));
        assert!(matches!(goal(RIDE_FOR - 5.0), Some(Goal::Reach { .. })));
    }

    /// The same, for a thing to blow up.
    #[test]
    fn a_parked_car_is_taken_to_a_far_thing_to_blow_up() {
        let goal = |off| goal_by_a_parked_car("destroy", off, &|_, _| ());
        assert_eq!(goal(1600.0), Some(Goal::Board(0)));
        assert!(matches!(goal(RIDE_FOR - 5.0), Some(Goal::Blast { .. })));
    }

    /// Wrecked, crewed (its driver or a passenger alone), no car at all, one
    /// she gave up, a pursuit's, or a spawner's on its path with no crew
    /// listed: she walks. Set out for and then got into by another, it is
    /// let go.
    #[test]
    fn a_parked_car_no_player_could_take_is_passed_by() {
        type With<'a> = &'a dyn Fn(&mut Game, &mut Autoplay);
        let crewed = |g: &mut Game, seat: &str| {
            g.scene.vehicles[0].crew = vec![(seat.into(), "Someone".into())];
        };
        let cases: [(&str, With<'_>); 10] = [
            ("wrecked", &|g, _| g.scene.vehicles[0].wrecked = true),
            ("driven", &|g, _| crewed(g, "seat_driver")),
            ("a passenger in it", &|g, _| crewed(g, "seat_passenger")),
            ("driven off", &|g, a| {
                crewed(g, "seat_driver");
                a.goal = Some(Goal::Board(0));
            }),
            ("got into by a passenger", &|g, a| {
                crewed(g, "seat_passenger");
                a.goal = Some(Goal::Board(0));
            }),
            ("a boat", &|g, _| {
                g.scene.vehicles[0].spec.kind = "boat".into()
            }),
            ("no wheels", &|g, _| {
                g.scene.vehicles[0].spec.tracked = false;
                g.scene.vehicles[0].spec.wheels.clear();
            }),
            ("given up", &|_, a| a.left_rides.push(0)),
            ("a pursuit's", &|g, _| {
                let arrival = m2_engine::road_ring::Arrival {
                    at: Vec3::ZERO,
                    facing: Vec3::Z,
                    velocity: Vec3::ZERO,
                };
                let kind = crate::pursuers::Kind::Car;
                let e = g.pursuers.send(kind, "Vza", "x".into(), arrival);
                g.scene.vehicles[0].spot = Some((e, Vec3::X * 27.0, 0.0));
            }),
            ("on a spawner's path", &|g, _| {
                on_a_spawners_path(g, 0x82);
                assert!(g.traffic.patrols(&g.scene.vehicles[0]));
            }),
        ];
        for kind in ["outpost", "objective", "destroy"] {
            for (what, with) in cases {
                let goal = goal_by_a_parked_car(kind, 1600.0, with);
                assert!(
                    matches!(goal, Some(Goal::Reach { .. } | Goal::Blast { .. })),
                    "{what}, to a {kind}: {goal:?}"
                );
            }
        }
    }

    /// Makes `entity` a traffic spawner whose vehicles drive a path.
    fn on_a_spawners_path(game: &mut Game, entity: u32) {
        let mut index = m2_engine::WorldIndex::default();
        index.traffic.push(m2_engine::world::TrafficPoint {
            entity,
            name: "Made-up spawner".into(),
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            layer: None,
            static_layer: false,
            spawner: m2_engine::population::Spawner {
                list: 0,
                seconds_per_cycle: 5.0,
                active_radius: 120.0,
                kind: 0,
                far: None,
                path_count: 0,
                path_spacing: 0.0,
                looks: Default::default(),
            },
            vehicles: Vec::new(),
            route: vec![Vec3::ZERO, Vec3::Z * 90.0],
            haste: None,
            owner_distance: 200.0,
            placed: false,
        });
        // Read by the traffic, then away again: headless, a vehicle stands
        // at its spot.
        game.scene.world = Some(m2_engine::World::by_hand(index).unwrap());
        game.scene.catalogue = Some(Default::default());
        (game.traffic).spawn(&mut game.scene, Vec3::ZERO, |_| false, 1.0 / 60.0);
        game.scene.world = None;
    }

    /// A parked car in a walled yard is left once no way on foot to it is
    /// found, and she walks on; with a gate in the wall, or no wall, she
    /// keeps to it. Bot behaviour, not the game's.
    #[test]
    fn a_parked_car_behind_a_wall_is_left() {
        use m2_engine::CollisionShape;
        const YARD: f32 = 15.0;
        // `gate`: the metres open in the wall on the far side.
        let goal = |walls: bool, gate: f32| {
            let mut world = m2_engine::World::by_hand(Default::default()).unwrap();
            world.physics = crate::npc::tests::ground();
            let car = Vec3::Z * 60.0;
            if walls {
                let long = YARD - gate * 0.5;
                for (key, half, at) in [
                    (2, Vec3::new(YARD, 3.0, 0.5), Vec3::Z * -YARD),
                    (3, Vec3::new(0.5, 3.0, YARD), Vec3::X * YARD),
                    (4, Vec3::new(0.5, 3.0, YARD), Vec3::X * -YARD),
                    (
                        5,
                        Vec3::new(long, 3.0, 0.5),
                        Vec3::new(-gate * 0.5, 0.0, YARD),
                    ),
                ] {
                    let shape = CollisionShape::cuboid(half);
                    let key = StaticKey::Cell(key);
                    (world.physics).add_static(key, &shape, car + at, Quat::IDENTITY);
                }
            }
            let mut v = a_parked_car(0x82, car);
            v.id = Some(world.physics.add_vehicle(&v.spec, car, 0.0));
            world.physics.step(1.0 / 60.0);
            let mut game = on_foot_among(Vec::new());
            game.scene.vehicles.push(v);
            game.scene.world = Some(world);
            let mut auto = Autoplay::default();
            let marks = [a_mark("objective", 190.0)];
            auto.step(&mut game, &marks, &[], &[], 1.0 / 60.0);
            assert_eq!(auto.goal, Some(Goal::Board(0)), "set out for it");
            for _ in 0..3 {
                auto.step(&mut game, &marks, &[], &[], 1.0 / 60.0);
            }
            auto.goal
        };
        let walled = goal(true, 0.0);
        assert!(matches!(walled, Some(Goal::Reach { .. })), "{walled:?}");
        assert_eq!(goal(true, 8.0), Some(Goal::Board(0)));
        assert_eq!(goal(false, 0.0), Some(Goal::Board(0)));
    }

    /// Nor does she stand under one parked on a roof.
    #[test]
    fn a_parked_car_a_storey_over_her_is_left() {
        let left = |up: f32| {
            let mut game = on_foot_among(Vec::new());
            // Her by its left side.
            let at = game.focus().with_y(up) - Vec3::X * 2.3;
            game.scene.vehicles.push(a_parked_car(0x82, at));
            let mut auto = Autoplay::default();
            let marks = [a_mark("outpost", 1600.0)];
            for _ in 0..3 {
                auto.step(&mut game, &marks, &[], &[], 1.0 / 60.0);
            }
            auto.left_rides == [0]
        };
        assert!(left(UNDER_BY + 5.0));
        assert!(!left(0.0));
    }

    /// GurCon005 on the 12-28 nightly, on made-up places: 3 km on foot to a
    /// person to shoot. Far off she drives, whether they stand there yet or
    /// not, and she gets out by the place. Bot behaviour, not the game's.
    #[test]
    fn a_far_person_to_shoot_is_driven_to_and_got_out_by() {
        let game_with = |off: f32| {
            let mut game = on_foot_among(Vec::new());
            game.scene.vehicles.push(an_empty_car(0x82, Vec3::X * 27.0));
            game.scene.people.npcs.push(crate::npc::Npc::new(
                0,
                &crate::npc::tests::rig(),
                Vec3::Z * off,
                0.0,
                crate::npc::Brain::Post { facing: 0.0 },
                Some(0x51),
            ));
            game
        };
        let shot = |off: f32| {
            let (mut game, mut auto) = (game_with(off), Autoplay::default());
            auto.step(&mut game, &[a_mark("destroy", off)], &[], &[], 1.0 / 60.0);
            auto.goal
        };
        assert_eq!(shot(3000.0), Some(Goal::Board(0)));
        assert_eq!(shot(RIDE_FOR - 5.0), Some(Goal::Shoot(0)));
        // An outpost's longer walk is not a person's.
        assert_eq!(shot(655.0), Some(Goal::Board(0)));
        // Going back for the vehicle would hardly shorten this one.
        let mut game = game_with(RIDE_FOR + 40.0);
        game.scene.vehicles[0] = an_empty_car(0x82, Vec3::X * 100.0);
        let (mut auto, marks) = (Autoplay::default(), [a_mark("destroy", RIDE_FOR + 40.0)]);
        auto.step(&mut game, &marks, &[], &[], 1.0 / 60.0);
        assert_eq!(auto.goal, Some(Goal::Shoot(0)));

        // Nobody there yet: the same.
        let nobody = |off: f32| {
            let (mut game, mut auto) = (game_with(off), Autoplay::default());
            game.scene.people.npcs.clear();
            auto.test_spawns = vec![0x51];
            auto.step(&mut game, &[a_mark("destroy", off)], &[], &[], 1.0 / 60.0);
            auto.goal
        };
        assert_eq!(nobody(3000.0), Some(Goal::Board(0)));
        let near = nobody(RIDE_FOR - 5.0);
        assert!(
            matches!(near, Some(Goal::Reach { target: 0x51, .. })),
            "{near:?}"
        );
    }

    /// At the wheel of a car at the origin.
    fn in_a_car() -> Game {
        let mut game = on_foot_among(Vec::new());
        game.scene.vehicles.push(an_empty_car(0x82, Vec3::ZERO));
        game.scene.player.as_mut().unwrap().driving = Some(0);
        game
    }

    /// Her car put at `at`, her in it.
    fn park_at(game: &mut Game, at: Vec3) {
        game.scene.vehicles[0].spot = Some((0x82, at, 0.0));
        stand_at(game, at);
    }

    /// Tick after tick by a place 150 m up where nobody stands yet: she
    /// keeps to getting out, rolling on past it too, her goal the same, and
    /// out of the car she doesn't get in again.
    #[test]
    fn by_a_high_place_with_nobody_there_she_gets_out_once() {
        const DT: f32 = 1.0 / 60.0;
        let mut game = in_a_car();
        let mut auto = Autoplay {
            test_spawns: vec![0x51],
            ..Autoplay::default()
        };
        let mut mark = a_mark("destroy", 0.0);
        mark.at = Vec3::new(0.0, 150.0, 200.0);
        let marks = [mark];
        let goes = |a: &Autoplay| matches!(a.goal, Some(Goal::Reach { target: 0x51, .. }));
        for _ in 0..10 {
            auto.step(&mut game, &marks, &[], &[], DT);
            assert!(goes(&auto) && !auto.leave, "driving there: {:?}", auto.goal);
        }
        // By it, right below it, and rolled on past it.
        let mut presses = 0;
        for z in [200.0 - GET_OUT + 5.0, 198.0, 200.0 + GET_OUT + 20.0] {
            park_at(&mut game, Vec3::Z * z);
            for _ in 0..(2.0 * PRESS_GAP / DT) as usize {
                let intent = auto.step(&mut game, &marks, &[], &[], DT);
                assert!(goes(&auto) && auto.leave, "at {z}: {:?}", auto.goal);
                presses += u32::from(intent.use_pressed);
            }
        }
        assert!(presses >= 3, "{presses}");
        game.scene.player.as_mut().unwrap().driving = None;
        for _ in 0..10 {
            auto.step(&mut game, &marks, &[], &[], DT);
            assert!(goes(&auto) && !auto.leave, "out of it: {:?}", auto.goal);
        }
    }

    /// Someone to deliver to or to use who is not there yet is driven up to
    /// as before.
    #[test]
    fn only_a_person_to_shoot_is_waited_for_on_foot() {
        let leaves = |kind: &str| {
            let mut game = in_a_car();
            let mut auto = Autoplay {
                test_spawns: vec![0x51],
                ..Autoplay::default()
            };
            let marks = [a_mark(kind, GET_OUT - 5.0)];
            auto.step(&mut game, &marks, &[], &[], 1.0 / 60.0);
            assert!(matches!(auto.goal, Some(Goal::Reach { target: 0x51, .. })));
            auto.leave
        };
        assert!(leaves("destroy"));
        assert!(!leaves("deliverable"));
        assert!(!leaves(ACTION_KIND));
    }

    /// At a target 60 m up in a car without a cannon: out for a person, and
    /// for a thing to blow up she drives on as she always did.
    #[test]
    fn below_a_high_target_she_gets_out_for_a_person_only() {
        let at_it = |goal: Goal, target: Vec3| {
            let mut game = in_a_car();
            let mut auto = Autoplay {
                goal: Some(goal),
                pressed: PRESS_GAP + 1.0,
                ..Autoplay::default()
            };
            // As left by a drive that came as near as it goes.
            auto.arrived = Some(0.0);
            auto.at_target_driving(&mut game, 0, target, 1.0 / 60.0)
                .use_pressed
        };
        let high = Vec3::new(0.0, 60.0, 30.0);
        let blast = |at: Vec3| Goal::Blast { target: 0x51, at };
        assert!(at_it(Goal::Shoot(0), high));
        assert!(!at_it(blast(high), high));
        // Not from afar; and near either, as before.
        let (far, near) = (Vec3::Z * (GET_OUT + 5.0), Vec3::Z * (GET_OUT - 5.0));
        assert!(!at_it(Goal::Shoot(0), far));
        assert!(at_it(Goal::Shoot(0), near));
        assert!(at_it(blast(near), near));
    }

    /// OilCon052 on the 12-28 nightly, on made-up places: driving, she goes
    /// to the outpost's flag, and by it she gets out, to call its soldiers in
    /// on foot; she sat in the vehicle there for 570 s. Bot behaviour, not
    /// the game's.
    #[test]
    fn she_gets_out_of_her_vehicle_by_an_outposts_flag() {
        let goal_up = |off: f32, up: f32, driving: bool, kind: Option<&str>| {
            let mut backend = m2_render::NullBackend::new();
            let scene = crate::scene::Scene::new(&mut backend).unwrap();
            let mut game = Game::new(
                scene,
                crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
            );
            let mut spec = crate::npc::tests::tank(Default::default());
            if let Some(kind) = kind {
                spec.kind = kind.to_owned();
            }
            game.scene.vehicles.push(parked(spec));
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.driving = driving.then_some(0);
            p.landed = true;
            game.on_foot = true;
            game.scene.player = Some(p);
            let flag = Mark {
                target: 0x51,
                kind: "outpost".into(),
                name: "Made-up outpost".into(),
                at: game.focus() + Vec3::new(0.0, up, off),
                alive: true,
                mission: None,
                secondary: false,
            };
            let mut auto = Autoplay::default();
            auto.step(&mut game, &[flag], &[], &[], 1.0 / 60.0);
            auto.goal
        };
        let goal_at = |off, driving, kind| goal_up(off, 0.0, driving, kind);
        let reach = |g: Option<Goal>| matches!(g, Some(Goal::Reach { target: 0x51, .. }));
        assert_eq!(goal_at(3.0, true, None), Some(Goal::GetOut));
        // High over the ground she can drive on, too.
        assert_eq!(goal_up(3.0, 20.0, true, None), Some(Goal::GetOut));
        assert!(reach(goal_at(FLAG_ON_FOOT + 5.0, true, None)));
        assert!(reach(goal_at(3.0, false, None)));
        // Not out of a helicopter in the air.
        let copter = Some(m2_engine::vehicle::HELICOPTER);
        assert!(reach(goal_at(3.0, true, copter)));
    }

    /// The nightly of 12-26, on made-up places: a guard up a tower she has
    /// no shot at, and a spot to see him from that she can't get to (she is
    /// held where she stands). ChiCon051: he stands down 14 s into each
    /// fight and fights again a second later. AllCon053: he stands at
    /// [`DEFEND`]'s edge and she is over it for a third of a second every
    /// 7 s. Broken off, the fight counts on, so she comes to the hop that
    /// takes her to the spot. Away from there, or after another spot, it
    /// counts anew. Bot tuning, not behaviour of the game.
    #[test]
    fn a_fight_broken_off_again_and_again_still_comes_to_a_hop() {
        const DT: f32 = 1.0 / 60.0;
        let outpost = Mark {
            target: 0x51,
            kind: "outpost".into(),
            name: "Made-up outpost".into(),
            at: Vec3::new(0.0, 0.0, -130.0),
            alive: true,
            mission: None,
            secondary: false,
        };
        // Fights of `on` s with `off` s between them, for `seconds`: the
        // guard calm between them, or her a step out of his reach; `moved`
        // is how far off she is put as each fight is taken up again. The
        // longest she counted without headway in a fight, and the fights.
        let played = |on: f32, off: f32, calms: bool, moved: f32, seconds: f32| {
            let mut backend = m2_render::NullBackend::new();
            let scene = crate::scene::Scene::new(&mut backend).unwrap();
            let mut game = Game::new(
                scene,
                crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
            );
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.landed = true;
            game.on_foot = true;
            game.scene.player = Some(p);
            let guard = Vec3::new(0.0, 7.0, 29.0);
            let mut n = crate::npc::Npc::new(
                0,
                &crate::npc::tests::rig(),
                guard,
                0.0,
                crate::npc::Brain::Post { facing: 0.0 },
                Some(7),
            );
            n.soldier = true;
            n.alert = true;
            game.scene.people.npcs.push(n);
            let mut auto = Autoplay::default();
            // Where she makes for: found once, never got to.
            let spot = Vec3::new(5.0, 7.0, 4.0);
            auto.vantage = Some((0, spot));
            let marks = [outpost.clone()];
            let (mut longest, mut fights, mut fought) = (0.0f32, 0, false);
            for k in 0..(seconds / DT) as usize {
                let t = k as f32 * DT;
                let round = (t / (on + off)).floor();
                let fighting = t - round * (on + off) < on;
                game.scene.people.npcs[0].alert = fighting || !calms;
                let at = if fighting || calms {
                    Vec3::new(0.0, 0.0, moved * (round % 2.0))
                } else {
                    Vec3::new(0.0, 0.0, -1.0)
                };
                game.scene.player.as_mut().unwrap().character.position = at;
                auto.step(&mut game, &marks, &[], &[], DT);
                let shooting = matches!(auto.goal, Some(Goal::Shoot(0)));
                assert_eq!(shooting, fighting, "{t} s: {:?}", auto.goal);
                if shooting {
                    fights += usize::from(!fought);
                    longest = longest.max(auto.since_moved());
                } else {
                    assert!(matches!(auto.goal, Some(Goal::Reach { target: 0x51, .. })));
                    assert!(auto.since_moved() < off + 0.1, "the walk counts by itself");
                }
                fought = shooting;
            }
            (longest, fights)
        };
        // Never broken off, as before.
        let (longest, fights) = played(40.0, 1.0, true, 0.0, 30.0);
        assert!(longest > HOP_AFTER && fights == 1, "{longest} {fights}");
        // ChiCon051's way: the hop is due in the second fight.
        let (longest, fights) = played(14.0, 1.0, true, 0.0, 29.0);
        assert!(longest > HOP_AFTER && fights == 2, "{longest} {fights}");
        // AllCon053's: in the fourth.
        let (longest, fights) = played(7.0, 0.33, false, 0.0, 29.0);
        assert!(longest > HOP_AFTER && fights == 4, "{longest} {fights}");
        // The time between fights isn't counted.
        let (longest, _) = played(14.0, 1.0, true, 0.0, 25.5);
        assert!(longest < HOP_AFTER, "{longest}");
        // Got somewhere between them: counted anew each time.
        let (longest, fights) = played(14.0, 1.0, true, HEADWAY_MOVE + 1.0, 60.0);
        assert!(longest < 14.1 && fights == 4, "{longest} {fights}");
    }

    /// A broken-off fight goes on only with the same soldier and spot.
    #[test]
    fn a_fight_for_another_spot_counts_anew() {
        let (spot, here) = (Vec3::new(5.0, 7.0, 4.0), Vec3::ZERO);
        let b = BrokenOff {
            who: 3,
            spot,
            here,
            at: 20.0,
            best: (6.0, 9.0),
            moved: Some((here, 8.0)),
        };
        assert_eq!(
            b.resumed(Some((3, spot)), here, 21.5),
            Some(BrokenOff {
                at: 21.5,
                best: (6.0, 10.5),
                moved: Some((here, 9.5)),
                ..b
            })
        );
        assert_eq!(b.resumed(Some((2, spot)), here, 21.5), None);
        assert_eq!(b.resumed(Some((3, spot + Vec3::X)), here, 21.5), None);
        assert_eq!(b.resumed(None, here, 21.5), None);
        let gone = here + Vec3::X * (HEADWAY_MOVE + 0.1);
        assert_eq!(b.resumed(Some((3, spot)), gone, 21.5), None);
    }

    #[test]
    fn a_target_behind_a_wall_is_seen_from_round_it() {
        use m2_engine::{CollisionShape, StaticKey};
        use m2_math::glam::Quat;
        let mut p = Physics::new();
        let quad = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
            CollisionShape::mesh(&[a, b, c, d], &[[0, 1, 2], [0, 2, 3]]).unwrap()
        };
        let ground = quad(
            Vec3::new(-50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, 50.0),
            Vec3::new(-50.0, 0.0, 50.0),
        );
        // A wall 3 m high across her way, 2 m ahead.
        let wall = quad(
            Vec3::new(-10.0, 0.0, 2.0),
            Vec3::new(10.0, 0.0, 2.0),
            Vec3::new(10.0, 3.0, 2.0),
            Vec3::new(-10.0, 3.0, 2.0),
        );
        p.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
        p.add_static(StaticKey::Cell(2), &wall, Vec3::ZERO, Quat::IDENTITY);
        p.step(1.0 / 60.0);
        let target = Vec3::new(0.0, 1.3, 4.0);
        let spot = vantage(&p, target, Vec3::ZERO, &[], &VANTAGE_RINGS, 1.0)
            .expect("somewhere to see it from");
        assert!(spot.z > 2.0, "still behind the wall at {spot}");
        assert!(spot.y.abs() < 0.1, "not on the ground: {spot}");
        // Not the same spot twice.
        let next = vantage(&p, target, Vec3::ZERO, &[spot], &VANTAGE_RINGS, 1.0).expect("another");
        assert!(next.distance(spot) >= 4.0, "{next} is {spot} again");
    }

    // PmcCon034: on a roof 20 m up, the target 60 m off on the ground is
    // hidden by the roof's own edge from its middle; she shoots from by
    // the edge, on the roof, unless that is out of the scripts' bounds.
    #[test]
    fn a_sniper_on_a_roof_shoots_from_by_its_edge_within_bounds() {
        use m2_engine::{CollisionShape, StaticKey};
        let mut p = Physics::new();
        let quad = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
            CollisionShape::mesh(&[a, b, c, d], &[[0, 1, 2], [0, 2, 3]]).unwrap()
        };
        let square = |half: f32, y: f32| {
            quad(
                Vec3::new(-half, y, -half),
                Vec3::new(half, y, -half),
                Vec3::new(half, y, half),
                Vec3::new(-half, y, half),
            )
        };
        p.add_static(
            StaticKey::Cell(1),
            &square(100.0, 0.0),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        p.add_static(
            StaticKey::Cell(2),
            &square(10.0, 20.0),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        p.step(1.0 / 60.0);
        let (from, target) = (Vec3::new(0.0, 20.0, 0.0), Vec3::new(0.0, 1.0, 60.0));
        let eye = from + Vec3::Y * 1.6;
        let dir = (target - eye).normalize();
        assert!(
            p.cast_ray(eye, dir, eye.distance(target) - 1.5).is_some(),
            "the roof hides it from its middle"
        );
        let spot = perch(&p, &[target], from, &[], &[]).expect("somewhere on the roof");
        assert!(spot.z > 4.0 && spot.z < 10.0, "not by the edge: {spot}");
        assert!((spot.y - 20.0).abs() < 0.1, "not on the roof: {spot}");
        // Bounds that end short of where it can be seen from: nowhere.
        let keep = Keep {
            guid: 1,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![[-20.0, -20.0], [20.0, -20.0], [20.0, 4.0], [-20.0, 4.0]],
            },
            centre: [0.0, 0.0],
            yaw: 0.0,
        };
        assert!(keep.holds(from) && !keep.holds(spot));
        assert_eq!(perch(&p, &[target], from, &[], &[keep]), None);
        // Its foot hidden by a wall by it, its top above the wall in sight:
        // a spot is found from its top (PmcCon034's 19th statue).
        let wall = quad(
            Vec3::new(-5.0, 0.0, 58.0),
            Vec3::new(5.0, 0.0, 58.0),
            Vec3::new(5.0, 3.0, 58.0),
            Vec3::new(-5.0, 3.0, 58.0),
        );
        p.add_static(StaticKey::Cell(3), &wall, Vec3::ZERO, Quat::IDENTITY);
        p.step(1.0 / 60.0);
        let foot = Vec3::new(0.0, 0.5, 60.0);
        let top = Vec3::new(0.0, 4.0, 60.0);
        assert_eq!(
            perch(&p, &[foot], from, &[], &[]),
            None,
            "its foot is hidden from everywhere"
        );
        let spot = perch(&p, &[foot, top], from, &[], &[]).expect("its top is seen");
        assert!((spot.y - 20.0).abs() < 0.1, "{spot}");
    }

    // Ground under the sea (round 6's riverbed): no spot to fire from.
    #[test]
    fn no_spot_is_under_the_water() {
        use m2_engine::{CollisionShape, StaticKey};
        let mut p = Physics::new();
        let y = WATERLINE - 4.0;
        let bed = CollisionShape::mesh(
            &[
                Vec3::new(-60.0, y, -60.0),
                Vec3::new(60.0, y, -60.0),
                Vec3::new(60.0, y, 60.0),
                Vec3::new(-60.0, y, 60.0),
            ],
            &[[0, 1, 2], [0, 2, 3]],
        )
        .unwrap();
        p.add_static(StaticKey::Cell(1), &bed, Vec3::ZERO, Quat::IDENTITY);
        p.step(1.0 / 60.0);
        let target = Vec3::new(0.0, y + 1.0, 0.0);
        assert_eq!(
            vantage(&p, target, target, &[], &BLAST_RINGS, BLAST_BODY),
            None
        );
    }

    // AllCon003: the Chinese AA turns down her bunker buster ("medium"),
    // 21 times in 2400 s; once turned down, not called on it again.
    #[test]
    fn a_strike_turned_down_is_not_called_again() {
        assert!(may_strike(&[], 0xf9a92));
        assert!(!may_strike(&[0xf9a92], 0xf9a92));
        assert!(may_strike(&[0xf9a92], 0xf9aa3));
    }

    /// PmcCon003 on the 12-29 nightly, on made-up places: the anti-air
    /// turned down the laser strike on its bunker, she spent her C4 on the
    /// bunker and stood by it for 460 s. The guns that turn the strike down
    /// are blown up first, the nearest one first and with no strike called
    /// on them, and then the strike is called again. Bot behaviour, not the
    /// game's.
    #[test]
    fn the_guns_that_stop_a_strike_are_blown_up_and_it_is_called_again() {
        const DT: f32 = 1.0 / 60.0;
        const BUNKER: u32 = 0x51;
        let guns = [(0x62, Vec3::X * -40.0), (0x61, Vec3::X * 25.0)];
        let mut game = on_foot_among(Vec::new());
        game.scene.props.sturdy.insert(BUNKER);
        // As she was there: her launcher spent, five of C4.
        game.combat.launcher_rounds = Some(crate::combat::Rounds::of(0, 1));
        game.combat.explosive = 1;
        game.combat.charges = 5;
        // Her own bomb, which she waits for, and the contract's.
        game.support.items = vec![crate::support::Item {
            kind: crate::support::Kind::SatelliteBomb,
            count: 1,
            free: true,
        }];
        game.support.set_stock(vec![crate::support::Stocked {
            key: "bunkerbuster".into(),
            name: "Bunker Buster".into(),
            method: "Laser".into(),
            count: 1,
            free: true,
            uncounted: false,
            cash: 0,
            fuel: 0,
            busy: None,
        }]);
        let marks = [Mark {
            target: BUNKER,
            kind: "destroy".into(),
            name: "Made-up bunker".into(),
            at: Vec3::Z * 60.0,
            alive: true,
            mission: None,
            secondary: false,
        }];
        let mut auto = Autoplay::default();
        // A step of hers, her view turned as she turns it.
        let tick = |auto: &mut Autoplay, game: &mut Game| {
            let intent = auto.step(game, &marks, &[], &[], DT);
            let p = game.scene.player.as_mut().unwrap();
            p.yaw += intent.look.x;
            p.pitch += intent.look.y;
            intent.trigger
        };
        let on = |auto: &Autoplay| match auto.goal {
            Some(Goal::Blast { target, .. }) => target,
            _ => panic!("{:?}", auto.goal),
        };
        assert!((0..10).any(|_| tick(&mut auto, &mut game).support));
        assert_eq!(on(&auto), BUNKER);
        assert!(!auto.wants_anti_air());

        auto.support_denied = true;
        assert!(auto.wants_anti_air());
        auto.anti_air = guns.to_vec();
        tick(&mut auto, &mut game);
        for (gun, at) in [guns[1], guns[0]] {
            tick(&mut auto, &mut game);
            assert_eq!(on(&auto), gun);
            assert!(auto.wants_anti_air());
            stand_at(&mut game, at + Vec3::Z * 3.0);
            let mut thrown = false;
            for _ in 0..300 {
                let t = tick(&mut auto, &mut game);
                assert!(!t.support, "a strike called on {gun:#x}");
                assert_eq!(on(&auto), gun);
                thrown |= t.throw;
                if thrown {
                    break;
                }
            }
            assert!(thrown, "no C4 thrown at {gun:#x}");
            stand_at(&mut game, at + Vec3::Z * (PLANT_SAFE + 1.0));
            assert!(tick(&mut auto, &mut game).detonate);
            // It blew up: the scripts take it off their list.
            auto.anti_air.retain(|a| a.0 != gun);
        }

        stand_at(&mut game, Vec3::ZERO);
        let wait = ((LASER_AGAIN + 1.0) / DT) as usize;
        assert!((0..wait).any(|_| tick(&mut auto, &mut game).support));
        assert_eq!(on(&auto), BUNKER);
    }

    /// Her own weapons, as before, where the strike was for such a gun
    /// itself (AllCon003's), no gun is known, or it was for no mark; and
    /// the gun she is on is kept to until it is passed over.
    #[test]
    fn only_other_guns_are_cleared_for_a_mark_and_one_at_a_time() {
        let (near, far) = ((0x61, Vec3::X * 60.0), (0x62, Vec3::X * -80.0));
        let up = [far, near];
        let marks = [0x51, near.0].map(|target| Mark {
            target,
            kind: "destroy".into(),
            name: "Made-up mark".into(),
            at: Vec3::ZERO,
            alive: true,
            mission: None,
            secondary: false,
        });
        assert!(clears_first(&up, &marks, 0x51));
        assert!(!clears_first(&up, &marks, near.0));
        assert!(!clears_first(&[], &marks, 0x51));
        assert!(!clears_first(&up, &marks, 0x99));

        let clear = |goal: &Option<Goal>, passed: &[u32]| {
            gun_to_clear(&up, Vec3::ZERO, goal, |t| passed.contains(&t)).map(|a| a.0)
        };
        assert_eq!(clear(&None, &[]), Some(near.0));
        let on_far = Some(Goal::Blast {
            target: far.0,
            at: far.1,
        });
        assert_eq!(clear(&on_far, &[]), Some(far.0));
        assert_eq!(clear(&on_far, &[far.0]), Some(near.0));
        assert_eq!(clear(&None, &[near.0, far.0]), Some(near.0));
    }

    // AllCon003 on #631's check: in the water by its third AA gun she
    // called the bunker buster from it again and again for 950 s.
    #[test]
    fn with_no_strike_yet_she_goes_into_calling_range() {
        // #916's ChiCon001 check: 914 m off, nothing in her menu for 92 s.
        assert_eq!(
            strike_wait(914.0, false, false, false),
            StrikeWait::Approach
        );
        // In range already, she waits for the bomb there.
        assert_eq!(
            strike_wait(CALL_FROM.1 - 1.0, false, false, false),
            StrikeWait::Watch
        );
        // One on its way or just called: she watches it come down.
        assert_eq!(strike_wait(914.0, true, false, false), StrikeWait::Watch);
        assert_eq!(strike_wait(914.0, false, true, true), StrikeWait::Watch);
    }

    // Nightly 12-15's OilCon020: the Venezuelans' jeep after her truck isn't
    // given way to; traffic and an empty vehicle rolling by are.
    #[test]
    fn a_crew_that_fights_her_is_told_from_traffic() {
        let crew = |who: &str| vec![("seat_driver".to_owned(), who.to_owned())];
        let vza = |f: &str| f == "Vza";
        assert!(crew_fights(&crew("VZ Soldier"), vza));
        assert!(!crew_fights(&crew("Chinese Tank Commander"), vza));
        assert!(!crew_fights(&crew("Civilian"), vza));
        assert!(!crew_fights(&[], vza));
    }

    #[test]
    fn a_strike_is_called_from_dry_ground() {
        assert_eq!(strike_step(false, true), StrikeStep::OutOfWater);
        assert_eq!(strike_step(false, false), StrikeStep::Call);
        assert_eq!(strike_step(true, false), StrikeStep::Drive);
    }

    // In a river with a bank 18 m high close by and a beach further off
    // (round 27's AllCon002): out at the beach, not under the bank.
    #[test]
    fn out_of_the_water_where_she_can_climb() {
        use m2_engine::{CollisionShape, StaticKey};
        let mut p = Physics::new();
        let flat = |x0: f32, x1: f32, y: f32| {
            CollisionShape::mesh(
                &[
                    Vec3::new(x0, y, -80.0),
                    Vec3::new(x1, y, -80.0),
                    Vec3::new(x1, y, 80.0),
                    Vec3::new(x0, y, 80.0),
                ],
                &[[0, 1, 2], [0, 2, 3]],
            )
            .unwrap()
        };
        let w = WATERLINE;
        p.add_static(
            StaticKey::Cell(1),
            &flat(-30.0, 0.0, w - 4.0),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        // Shallows nearer than the beach: still in the water.
        p.add_static(
            StaticKey::Cell(4),
            &flat(0.0, 20.0, w - 0.3),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        p.add_static(
            StaticKey::Cell(2),
            &flat(20.0, 80.0, w + 18.0),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        p.add_static(
            StaticKey::Cell(3),
            &flat(-80.0, -30.0, w + 0.5),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        p.step(1.0 / 60.0);
        let here = Vec3::new(10.0, w - 0.3, 0.0);
        let out = landing(&p, here, Vec3::new(30.0, w + 18.0, 0.0), &[]).expect("a way out");
        assert!(out.x < -30.0, "not on the beach: {out}");
        assert!((out.y - (w + 0.5)).abs() < 0.1, "{out}");
        // No beach at all: nowhere.
        let mut q = Physics::new();
        q.add_static(
            StaticKey::Cell(1),
            &flat(-300.0, 20.0, w - 4.0),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        q.add_static(
            StaticKey::Cell(2),
            &flat(20.0, 300.0, w + 18.0),
            Vec3::ZERO,
            Quat::IDENTITY,
        );
        q.step(1.0 / 60.0);
        assert_eq!(landing(&q, here, here, &[]), None);
    }

    // A truck-sized box round what she is blowing up (round 3's MLRS):
    // every line to its middle meets its own sides metres short, so only
    // stopping BLAST_BODY short finds her a spot to fire from.
    #[test]
    fn blast_spots_see_past_the_targets_own_body() {
        use m2_engine::{CollisionShape, StaticKey};
        let mut p = Physics::new();
        let quad = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
            CollisionShape::mesh(&[a, b, c, d], &[[0, 1, 2], [0, 2, 3]]).unwrap()
        };
        let ground = quad(
            Vec3::new(-60.0, 0.0, -60.0),
            Vec3::new(60.0, 0.0, -60.0),
            Vec3::new(60.0, 0.0, 60.0),
            Vec3::new(-60.0, 0.0, 60.0),
        );
        p.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
        // The box's four sides, 8 m by 3 m, 3 m high.
        let (x, z, h) = (4.0, 1.5, 3.0);
        let corners = [(-x, -z), (x, -z), (x, z), (-x, z)];
        for k in 0..4 {
            let (a, b) = (corners[k], corners[(k + 1) % 4]);
            let side = quad(
                Vec3::new(a.0, 0.0, a.1),
                Vec3::new(b.0, 0.0, b.1),
                Vec3::new(b.0, h, b.1),
                Vec3::new(a.0, h, a.1),
            );
            p.add_static(
                StaticKey::Cell(2 + k as u32),
                &side,
                Vec3::ZERO,
                Quat::IDENTITY,
            );
        }
        p.step(1.0 / 60.0);
        let target = Vec3::new(0.0, 1.3, 0.0);
        let from = Vec3::new(30.0, 0.0, 0.0);
        assert_eq!(vantage(&p, target, from, &[], &BLAST_RINGS, 1.0), None);
        let spot = vantage(&p, target, from, &[], &BLAST_RINGS, BLAST_BODY)
            .expect("somewhere to fire from");
        let d = spot.with_y(0.0).distance(target.with_y(0.0));
        assert!(
            (BLAST_RANGE.0..BLAST_RANGE.1).contains(&d),
            "{spot} is {d:.1} m off"
        );
    }

    /// PmcCon004's bunker is deep: its front is over 20 m from its middle,
    /// so a beam on the front is a miss for the script.
    #[test]
    fn the_nukes_laser_ends_near_the_middle_or_not_at_all() {
        use m2_engine::{CollisionShape, StaticKey};
        let mut p = Physics::new();
        let quad = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
            CollisionShape::mesh(&[a, b, c, d], &[[0, 1, 2], [0, 2, 3]]).unwrap()
        };
        let (v, w) = (Vec3::new, 100.0);
        let ground = quad(v(-w, 0.0, -w), v(w, 0.0, -w), v(w, 0.0, w), v(-w, 0.0, w));
        p.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
        // A wall 20 m high, 30 m in front of the middle to +z only, and
        // a tower's face 5 m from it.
        let wall = quad(
            v(-w, 0.0, 30.0),
            v(w, 0.0, 30.0),
            v(w, 20.0, 30.0),
            v(-w, 20.0, 30.0),
        );
        p.add_static(StaticKey::Cell(2), &wall, Vec3::ZERO, Quat::IDENTITY);
        let face = quad(
            v(-5.0, 0.0, -5.0),
            v(5.0, 0.0, -5.0),
            v(5.0, 9.0, -5.0),
            v(-5.0, 9.0, -5.0),
        );
        p.add_static(StaticKey::Cell(3), &face, Vec3::ZERO, Quat::IDENTITY);
        p.step(1.0 / 60.0);
        assert_eq!(nuke_mark(&p, v(0.0, 1.6, 60.0), Vec3::ZERO), None);
        let mark = nuke_mark(&p, v(0.0, 1.6, -60.0), Vec3::ZERO).expect("the open side");
        assert!(mark.with_y(0.0).length() < NUKE_NEAR, "{mark}");
        let spot = nuke_spot(&p, Vec3::ZERO, v(0.0, 0.0, 60.0), &[], &|_| true, &|eye| {
            nuke_mark(&p, eye, Vec3::ZERO)
        })
        .expect("round the wall");
        assert!(spot.z < 30.0 && spot.with_y(0.0).length() > 50.0, "{spot}");
    }

    const BUNKER: u32 = 0xb0;
    /// Where it stands: a metre over the water.
    const BUNKER_AT: Vec3 = Vec3::new(0.0, WATERLINE + 1.0, 0.0);

    /// A bunker of `row` 24 m wide, 6 m high and 40 m deep on flat
    /// ground, a bunker buster in stock, and her `off` metres from its middle
    /// (+z), turned to it.
    fn bunker_game(row: &str, off: f32) -> (Game, Autoplay) {
        bunker_game_with(row, off, 0.0)
    }

    /// [`bunker_game`], the model's origin `origin` metres (z) from its
    /// box's middle.
    fn bunker_game_with(row: &str, off: f32, origin: f32) -> (Game, Autoplay) {
        use m2_engine::CollisionShape;
        let hash = m2_assets::name_hash;
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        let kinds = ["ExplosionLarge", "BunkerBuster"].map(hash).to_vec();
        db.damage = Some(m2_engine::tuning::DamageTable::from_cells(
            vec![hash("Building"), hash("Bunker")],
            kinds,
            vec![1.5, 10.0, 0.0, 1.0],
        ));
        db.modifiers.insert(1, hash(row));
        db.durability.insert(
            1,
            m2_engine::durability::Durability {
                health: 100.0,
                invincible: false,
                collapse: None,
                burn: None,
            },
        );
        let mut world = m2_engine::World::by_hand(index).unwrap();
        let mut put = |key, half: Vec3, at: Vec3| {
            let shape = CollisionShape::cuboid(half);
            world
                .physics
                .add_static(key, &shape, BUNKER_AT + at, Quat::IDENTITY);
        };
        let (half, middle) = (Vec3::new(12.0, 3.0, 20.0), Vec3::Y * 3.0);
        put(
            StaticKey::Cell(1),
            Vec3::new(900.0, 5.0, 900.0),
            Vec3::Y * -5.0,
        );
        put(StaticKey::Entity(BUNKER), half, middle);
        world.physics.step(1.0 / 60.0);
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(
            scene,
            crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
        );
        game.scene.world = Some(world);
        let origin = Vec3::Z * origin;
        let bounds = (middle - half - origin, middle + half - origin);
        game.scene
            .props
            .show_box_for_test(BUNKER, BUNKER_AT + origin, 1, bounds);
        game.scene.props.sturdy.insert(BUNKER);
        let mut p = Player::new(0.0, off, std::f32::consts::PI, None);
        p.character.position.y = BUNKER_AT.y;
        p.landed = true;
        game.scene.player = Some(p);
        game.on_foot = true;
        game.support.set_stock(vec![crate::support::Stocked {
            key: "bunkerbuster".into(),
            name: "Bunker Buster".into(),
            method: "Laser".into(),
            count: 1,
            ..Default::default()
        }]);
        let auto = Autoplay {
            goal: Some(Goal::Blast {
                target: BUNKER,
                at: BUNKER_AT,
            }),
            ..Autoplay::default()
        };
        (game, auto)
    }

    fn swim(game: &mut Game) {
        game.scene.player.as_mut().unwrap().swim = Some(crate::player::Swim {
            since: 5.0,
            stand: 1.8,
        });
    }

    /// JetCon001 on bf71552c: its bunker across the water, she was turned
    /// back to the shore 410 m from it for 650 s, her buster never called.
    #[test]
    fn with_a_bunker_across_the_water_she_swims_on() {
        let far = 410.0;
        let (mut game, mut auto) = bunker_game("Bunker", far);
        swim(&mut game);
        auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        assert_eq!(auto.landing, None, "turned back to the shore");
        // In the call's reach she gets out, at a bank that is in it too.
        let (mut game, mut auto) = bunker_game("Bunker", 70.0);
        swim(&mut game);
        auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        assert!(auto.landing.is_some());
        let reach = CALL_FROM.1;
        assert!(swims_on(reach + 1.0, Some(10.0), reach));
        assert!(swims_on(80.0, Some(reach + 1.0), reach) && swims_on(80.0, None, reach));
        assert!(!swims_on(80.0, Some(70.0), reach));
    }

    /// A target 24 m wide that any strike brings down on an island, its
    /// shore 60 m from the middle, 4 m of water round it, and the bank she
    /// comes from (+z) 180 m off it, where she stands 3 m from the edge.
    fn island_game() -> (Game, Autoplay) {
        use m2_engine::CollisionShape;
        let (mut game, auto) = bunker_game("Building", 183.0);
        game.support.set_stock(vec![crate::support::Stocked {
            key: "VzaCon01_SatBomb".into(),
            count: 1,
            ..Default::default()
        }]);
        let physics = &mut game.scene.world.as_mut().unwrap().physics;
        // In place of its flat ground: the seabed, the island and the bank,
        // each shore a beach down to the bed, 1 in 4.
        physics.remove_static(StaticKey::Cell(1));
        let bed = WATERLINE - 4.0;
        let strip = |z: [f32; 2], y: [f32; 2]| {
            let v = |x: f32, i: usize| Vec3::new(x, y[i], z[i]);
            CollisionShape::mesh(
                &[v(-300.0, 0), v(-300.0, 1), v(300.0, 1), v(300.0, 0)],
                &[[0, 1, 2], [0, 2, 3]],
            )
            .unwrap()
        };
        let top = BUNKER_AT.y;
        let strips = [
            strip([-300.0, 60.0], [top, top]),
            strip([60.0, 80.0], [top, bed]),
            strip([80.0, 160.0], [bed, bed]),
            strip([160.0, 180.0], [bed, top]),
            strip([180.0, 400.0], [top, top]),
        ];
        for (k, s) in strips.iter().enumerate() {
            let key = StaticKey::Cell(10 + k as u32);
            physics.add_static(key, s, Vec3::ZERO, Quat::IDENTITY);
        }
        physics.set_water(WATERLINE);
        physics.step(1.0 / 60.0);
        (game, auto)
    }

    /// Plays [`Autoplay::strike`] until it calls, `seconds` at most: whether
    /// it did, and her distances (z) from the target's middle, a tick each,
    /// with whether she swam.
    fn play_strike(game: &mut Game, auto: &mut Autoplay, seconds: u32) -> (bool, Vec<(f32, bool)>) {
        let dt = 1.0 / 60.0;
        let mut way = Vec::new();
        for _ in 0..seconds * 60 {
            auto.clock += dt;
            let intent = auto.strike(game, BUNKER_AT, dt);
            if intent.trigger.support {
                return (true, way);
            }
            let physics = &game.scene.world.as_ref().unwrap().physics;
            let p = game.scene.player.as_mut().unwrap();
            p.update(physics, intent, dt);
            way.push((p.character.position.z, p.swimming()));
        }
        (false, way)
    }

    /// GurCon001, two nights running: its fortress on an island, she
    /// stepped into the water, was turned back to the bank she came from
    /// and tried again, 557 m short.
    #[test]
    fn a_strike_target_across_the_water_is_swum_to() {
        let (mut game, mut auto) = island_game();
        let (called, way) = play_strike(&mut game, &mut auto, 90);
        let end = way.last().unwrap();
        assert!(called, "never called: at {end:?}");
        assert!(end.0 < CALL_FROM.1 && !end.1, "{end:?}");
        assert!(way.iter().any(|w| w.1), "never swam");
        assert!(auto.hops.is_empty(), "hopped: {:?}", auto.hops);
        // Once swimming she never stands again but on the island's side.
        let swam = way.iter().skip_while(|w| !w.1);
        for w in swam {
            assert!(w.1 || w.0 < 90.0, "back on the bank: {w:?}");
        }
    }

    /// The bank by her in the call's reach is the right way: out there, no
    /// swim across. So it is where the target lies outside her bounds.
    #[test]
    fn by_a_bank_in_reach_of_a_strike_target_she_leaves_the_water() {
        let (mut game, mut auto) = island_game();
        // 85 m off, swimming off the island's beach.
        let start = Vec3::new(0.0, WATERLINE, 85.0);
        game.scene.player.as_mut().unwrap().character.position = start;
        game.scene.player.as_mut().unwrap().landed = true;
        swim(&mut game);
        auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        let out = auto.landing.expect("not out of the water");
        assert!(out.with_y(0.0).length() < 85.0, "{out}");
        let (called, way) = play_strike(&mut game, &mut auto, 30);
        let end = way.last().unwrap();
        assert!(called && !end.1, "still in the water: {end:?}");
        assert!(auto.hops.is_empty());

        // By the bank she came from, bounds round it keeping her there.
        let (mut game, mut auto) = island_game();
        let p = game.scene.player.as_mut().unwrap();
        p.character.position = Vec3::new(0.0, WATERLINE, 155.0);
        swim(&mut game);
        let h = 60.0;
        auto.keep = vec![Keep {
            guid: 1,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![[-h, -h], [h, -h], [h, h], [-h, h]],
            },
            centre: [0.0, 190.0],
            yaw: 0.0,
        }];
        auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        let out = auto.landing.expect("held in the water");
        assert!(out.z > 160.0, "{out}");
    }

    /// With a laser in the menu the call reaches further ([`LASER_FROM`]):
    /// she gets out at a bank within that, and swims on from beyond it.
    #[test]
    fn a_lasers_longer_reach_counts_for_a_swimmer() {
        for (key, out) in [("Practice Laser", true), ("VzaCon01_SatBomb", false)] {
            let (mut game, mut auto) = bunker_game("Building", 110.0);
            game.support.set_stock(vec![crate::support::Stocked {
                key: key.into(),
                count: 1,
                ..Default::default()
            }]);
            swim(&mut game);
            auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
            assert_eq!(auto.landing.is_some(), out, "{key}");
        }
    }

    /// The beam ends on the bunker's front, 20 m from its middle, and the
    /// buster is called there; with a wall between, she goes to where it can.
    #[test]
    fn a_bunker_buster_is_lased_onto_the_bunkers_own_body() {
        use m2_engine::CollisionShape;
        let (mut game, mut auto) = bunker_game("Bunker", 70.0);
        let intent = auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        assert!(intent.trigger.support, "not called");
        let mark = auto.nuke_mark.expect("a mark on it");
        assert!(
            (mark.z - 20.0).abs() < 0.1 && mark.y < BUNKER_AT.y + 6.1,
            "{mark}"
        );

        // The laser out, but aimed elsewhere: no fire, and put away before
        // the lock, nothing spent.
        game.support.phase = Phase::Designating {
            aim: Aim::Laser,
            at: Vec2::ZERO,
            open: 0.0,
            held: 0.0,
        };
        let p = game.scene.player.as_mut().unwrap();
        p.yaw = 0.0;
        let mut away = false;
        for _ in 0..240 {
            let intent = auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
            assert!(!intent.trigger.fire, "fired blind");
            away |= intent.trigger.support;
            if away {
                break;
            }
        }
        assert!(away && auto.nuke_mark.is_none());

        // A wall before her: nothing called, on to another spot.
        let (mut game, mut auto) = bunker_game("Bunker", 70.0);
        let world = game.scene.world.as_mut().unwrap();
        let wall = CollisionShape::cuboid(Vec3::new(20.0, 20.0, 0.5));
        let at = BUNKER_AT + Vec3::new(0.0, 20.0, 60.0);
        (world.physics).add_static(StaticKey::Cell(2), &wall, at, Quat::IDENTITY);
        world.physics.step(1.0 / 60.0);
        let intent = auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        assert!(!intent.trigger.support && auto.nuke_mark.is_none());
        let spot = auto.nuke_spot.expect("a spot with a line");
        let d = spot.with_y(0.0).length();
        assert!(d > CALL_FROM.0 - 1.0 && d < CALL_FROM.1, "{spot}");
    }

    /// The strike's steps stop walking her in 90 m from the box's middle: with
    /// the origin farther off she stood there for good, no call made.
    #[test]
    fn in_reach_of_a_bunkers_middle_she_never_just_stands() {
        for origin in [-15.0, -3.0, 0.0, 3.0, 15.0] {
            for off in [40.0, 60.0, 75.0, 89.0, 89.9, 91.0, 120.0] {
                let (mut game, mut auto) = bunker_game_with("Bunker", off, origin);
                let intent = auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
                assert!(
                    intent.trigger.support || intent.movement != Vec2::ZERO,
                    "stands {off} m off, the origin at {origin}"
                );
            }
        }
        // The contract's nuke, whose burst is measured from the origin.
        let (mut game, mut auto) = bunker_game_with("Bunker", 89.0, -3.0);
        game.support.set_stock(vec![crate::support::Stocked {
            key: "PmcCon004_Nuke".into(),
            count: 1,
            ..Default::default()
        }]);
        let intent = auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        assert!(intent.trigger.support || intent.movement != Vec2::ZERO);
    }

    /// Locked, the last one is spent and off her menu: the laser is still
    /// held on, and let go once its bomb has had its time, no call at once.
    #[test]
    fn a_locked_bunker_buster_is_held_on_to_its_bomb() {
        let (mut game, mut auto) = bunker_game("Bunker", 70.0);
        auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        game.support.set_stock(Vec::new());
        let lase = |held: f32| Phase::Designating {
            aim: Aim::Laser,
            at: Vec2::ZERO,
            open: 5.0,
            held,
        };
        game.support.phase = lase(5.0);
        let intent = auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        assert!(intent.trigger.fire && !intent.trigger.support);
        game.support.phase = lase(LASER_HELD + 1.0);
        let intent = auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        assert!(!intent.trigger.fire && !intent.trigger.support);
        // More in stock: not called again while it may yet land.
        let (other, _) = bunker_game("Bunker", 70.0);
        let stock = other.support.entries().into_iter().find_map(|e| match e {
            Entry::Stocked(s) => Some(s.clone()),
            Entry::Own(_) => None,
        });
        game.support.set_stock(stock.into_iter().collect());
        game.support.phase = Phase::Idle;
        let intent = auto.strike(&mut game, BUNKER_AT, 1.0 / 60.0);
        assert!(!intent.trigger.support, "called again at once");
    }

    // Stalled at one spot again and again, she backs out the other way
    // each time, and further, up to a limit.
    #[test]
    fn stalls_at_one_spot_back_out_both_ways() {
        let (s0, t0) = back_out(0.4, 0);
        let (s1, t1) = back_out(0.4, 1);
        let (s2, t2) = back_out(0.4, 2);
        assert_eq!(s0, -1.0);
        assert_eq!(s1, 1.0);
        assert_eq!(s2, -1.0);
        assert!(t0 < t1 && t1 < t2);
        assert_eq!(back_out(0.4, 9).1, back_out(0.4, STALL_REPEATS).1);
        // Heading the other way, the first back-out turns the other way.
        assert_eq!(back_out(-0.4, 0).0, 1.0);
    }

    // A loose body standing over her floor is in her way; one no higher
    // than her floor is ground under her, and one wider than a batch of
    // buildings is not kept out of.
    // PmcCon004 on 66b0def7: a pickup lying 29 m under the ground was her
    // goal, and her hop to it put her under the world. One on the ground or
    // just under its face is still to be taken.
    #[test]
    fn a_pickup_under_the_ground_is_buried() {
        let physics = crate::npc::tests::ground();
        assert!(buried(&physics, Vec3::new(0.0, -29.0, 0.0)));
        assert!(!buried(&physics, Vec3::new(0.0, 0.2, 0.0)));
        assert!(!buried(&physics, Vec3::new(0.0, -1.0, 0.0)));
        // Off the ground's edge: nothing over it either.
        assert!(!buried(&physics, Vec3::new(500.0, -29.0, 0.0)));
    }

    // PmcCon002 on bf71552c: swimming at the rig's legs, she went for the
    // grenades left on its deck. One on the shore is still to be taken.
    #[test]
    fn a_pickup_on_a_deck_is_over_a_swimmer() {
        let here = Vec3::new(2135.0, -36.0, -449.6);
        assert!(over_a_swimmer(here, Vec3::new(2150.0, -2.0, -440.0)));
        assert!(!over_a_swimmer(here, Vec3::new(2150.0, -33.0, -440.0)));
        assert!(!over_a_swimmer(here, here));
    }

    /// The same where she picks what to do next: a pickup on a deck is
    /// passed over only while she swims, one by the water never.
    #[test]
    fn a_swimmer_goes_for_no_pickup_on_a_deck() {
        let goes = |up: f32, swims: bool| {
            let mut backend = m2_render::NullBackend::new();
            let scene = crate::scene::Scene::new(&mut backend).unwrap();
            let mut game = Game::new(
                scene,
                crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
            );
            let mut p = Player::new(0.0, 0.0, 0.0, None);
            p.landed = true;
            p.swim = swims.then_some(crate::player::Swim {
                since: 0.0,
                stand: 1.8,
            });
            game.on_foot = true;
            game.scene.player = Some(p);
            // A launcher, and she has none: wanted.
            game.combat.second = None;
            game.scene.flights.leave(crate::flights::Pickup {
                from: 7,
                what: crate::flights::Leaves {
                    template: 9,
                    weapon: Some(Weapon::Rpg),
                    ..Default::default()
                },
                at: Vec3::new(5.0, up, 0.0),
                yaw: 0.0,
            });
            matches!(
                Autoplay::default().choose(&game, &[]),
                Some((Goal::Take(_), _))
            )
        };
        assert!(goes(20.0, false), "on foot, as before");
        assert!(!goes(20.0, true));
        assert!(goes(2.0, true), "on the bank");
    }

    // OilCon005 on 66b0def7: the boulder seen again a tick on, its box a
    // fraction of a metre off, is already kept out of; another isn't.
    #[test]
    fn an_obstacle_seen_again_is_avoided_once() {
        let avoid = [(Vec2::new(1809.0, 410.0), Vec2::new(1822.0, 423.0))];
        assert!(avoided(
            &avoid,
            Vec2::new(1808.4, 410.2),
            Vec2::new(1822.1, 423.3)
        ));
        assert!(!avoided(
            &avoid,
            Vec2::new(1840.0, 410.0),
            Vec2::new(1850.0, 420.0)
        ));
        assert!(!avoided(&[], Vec2::ZERO, Vec2::ONE));
    }

    #[test]
    fn loose_bodies_in_the_way() {
        let floor = -15.1;
        // ChiCon008's tank, nightly 12-12: the body 4 m over its floor,
        // and the one under it.
        assert!(loose_in_way(
            Vec3::new(-2050.3, -14.0, 40.7),
            Vec3::new(-2045.0, -10.1, 44.4),
            floor
        ));
        assert!(!loose_in_way(
            Vec3::new(-2052.1, -15.3, 43.2),
            Vec3::new(-2048.6, -14.1, 45.7),
            floor
        ));
        assert!(!loose_in_way(
            Vec3::new(-2100.0, -16.0, 0.0),
            Vec3::new(-2000.0, 0.0, 100.0),
            floor
        ));
    }

    // A wall across the way with a gap to its left: the driver steers
    // for the gap, and straight on once the way is clear.
    #[test]
    fn drivers_steer_round_a_wall() {
        use m2_engine::vehicle::WheelSpec;
        use m2_engine::{CollisionShape, StaticKey, VehicleSpec};
        let mut p = Physics::new();
        let quad = |a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
            CollisionShape::mesh(&[a, b, c, d], &[[0, 1, 2], [0, 2, 3]]).unwrap()
        };
        let ground = quad(
            Vec3::new(-50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, -50.0),
            Vec3::new(50.0, 0.0, 50.0),
            Vec3::new(-50.0, 0.0, 50.0),
        );
        // Facing +z, left is +x: the wall ends 4 m to the left.
        let wall = quad(
            Vec3::new(-30.0, 0.0, 10.0),
            Vec3::new(4.0, 0.0, 10.0),
            Vec3::new(4.0, 3.0, 10.0),
            Vec3::new(-30.0, 3.0, 10.0),
        );
        p.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
        p.add_static(StaticKey::Cell(2), &wall, Vec3::ZERO, Quat::IDENTITY);
        p.step(1.0 / 60.0);
        let wheel = |x: f32, z: f32| WheelSpec {
            centre: Vec3::new(x, 0.35, z),
            radius: 0.35,
            width: 0.25,
            steers: z > 0.0,
            up: Vec3::Y,
        };
        let hull = (Vec3::new(-1.0, 0.0, -2.2), Vec3::new(1.0, 1.5, 2.2));
        let spec = VehicleSpec {
            model: 1,
            kind: "car".into(),
            label: "test".into(),
            node_names: Vec::new(),
            armed: Vec::new(),
            wheels: vec![
                wheel(-0.9, 1.4),
                wheel(0.9, 1.4),
                wheel(-0.9, -1.3),
                wheel(0.9, -1.3),
            ],
            bounds: hull,
            seat: None,
            door: None,
            seating: None,
            entrances: Vec::new(),
            tracked: false,
            road_wheels: Vec::new(),
            rest: Vec::new(),
            node_wheel: Vec::new(),
            node_rolls: Vec::new(),
            mass: 1400.0,
            turret: Vec::new(),
            pivot: None,
            muzzle: None,
            gun: Vec::new(),
            gun_pivot: None,
            muzzle_on_gun: false,
            elevation: (0.0, 0.0),
            hull,
            turret_box: None,
            rotors: Vec::new(),
            tilts: Vec::new(),
            bomb_bay: None,
            node_parents: Vec::new(),
            aimers: Vec::new(),
            unarmed: false,
            damage: None,
            chassis: None,
            shapes: Default::default(),
            spring_wheels: None,
            material: None,
            path_unseen: Default::default(),
            bumpers: Default::default(),
            walk: Default::default(),
            turret_shapes: Default::default(),
            turret_mass: None,
            gun_body: None,
            wreck: None,
            tuning: Default::default(),
        };
        let id = p.add_vehicle(&spec, Vec3::new(0.0, 0.1, 0.0), 0.0);
        p.step(1.0 / 60.0);
        let m = p.vehicle_transform(id).unwrap();
        let target = Vec3::new(0.0, 0.0, 40.0);
        let (want, _) = heading_to(m, target);
        let way = clear_way(&p, id, m, hull, want, 5.0);
        assert!(way < -0.2, "steers {way} (left is negative)");
        // Past the wall's end: straight on.
        let m = Mat4::from_translation(Vec3::new(8.0, 0.0, 0.0));
        p.remove_vehicle(id);
        let id = p.add_vehicle(&spec, Vec3::new(8.0, 0.1, 0.0), 0.0);
        p.step(1.0 / 60.0);
        let (want, _) = heading_to(m, Vec3::new(8.0, 0.0, 40.0));
        assert_eq!(clear_way(&p, id, m, hull, want, 5.0), want);
    }

    // Racing she hops after 5 s stuck, sooner than a boat's 8 s and the
    // 25 s otherwise (a race's leg gives 10 s).
    #[test]
    fn a_race_hops_sooner() {
        assert_eq!(hop_after(false, false, false), HOP_AFTER);
        assert_eq!(hop_after(true, false, false), HOP_AFTER_BOAT);
        assert_eq!(hop_after(false, true, false), HOP_AFTER_BOAT);
        assert_eq!(hop_after(false, false, true), RACE_HOP_AFTER);
        assert_eq!(hop_after(true, false, true), RACE_HOP_AFTER);
        const { assert!(RACE_HOP_AFTER < 10.0 && RACE_STALL < STALL) };
    }

    // She aims inside the gate on the side of the next checkpoint, on the
    // flat, and at the middle of the last.
    #[test]
    fn a_race_aims_toward_the_next_checkpoint() {
        let gate = Vec3::new(10.0, 2.0, 0.0);
        let at = race_aim(gate, Some(Vec3::new(10.0, 30.0, 100.0)));
        assert!(
            (at - Vec3::new(10.0, 2.0, RACE_CUT)).length() < 1e-4,
            "{at}"
        );
        assert_eq!(race_aim(gate, None), gate);
        assert_eq!(race_aim(gate, Some(gate)), gate);
        // Within the gate's 10 m (`fWidth`).
        const { assert!(RACE_CUT < 10.0) };
    }

    #[test]
    fn a_place_to_the_right_steers_right() {
        // Facing +z, right is -x.
        let (angle, d) = heading_to(Mat4::IDENTITY, Vec3::new(-10.0, 0.0, 10.0));
        assert!(
            (angle - std::f32::consts::FRAC_PI_4).abs() < 1e-5,
            "{angle}"
        );
        assert!((d - 200f32.sqrt()).abs() < 1e-4);
        let (angle, _) = heading_to(Mat4::IDENTITY, Vec3::new(10.0, 0.0, 0.0));
        assert!(
            (angle + std::f32::consts::FRAC_PI_2).abs() < 1e-5,
            "{angle}"
        );
    }

    #[test]
    fn turns_take_the_short_way_round() {
        assert!(
            (wrap(3.0 * std::f32::consts::FRAC_PI_2) + std::f32::consts::FRAC_PI_2).abs() < 1e-5
        );
        assert!((wrap(-0.5) + 0.5).abs() < 1e-6);
    }

    #[test]
    fn the_crosshair_comes_onto_a_target() {
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.pitch = 0.0;
        let target = p.pivot() + Vec3::new(5.0, 0.0, 5.0);
        let mut error = f32::MAX;
        for _ in 0..120 {
            let (look, e) = aim(&p, target, 1.0 / 60.0);
            p.yaw += look.x;
            p.pitch += look.y;
            error = e;
        }
        assert!(error < 1e-3, "{error}");
        assert!(
            (p.yaw - std::f32::consts::FRAC_PI_4).abs() < 1e-3,
            "{}",
            p.yaw
        );
    }

    /// An emplaced gun at the origin facing +z, turning +-90 and tilting
    /// -20..30 degrees (PmcCon031's, from its log), firing rounds at
    /// `speed` that blow up and fall as `gravity` says.
    fn gun(speed: f32, gravity: f32) -> crate::combat::Manned {
        use m2_engine::weapons::{Ammo, Blast, WeaponSpec};
        let blast = Blast {
            template: 1,
            radius: 4.0,
            damage: 100.0,
            min_damage: 10.0,
            max_force: 0.0,
            key: None,
            detail: 0,
            arc: 0.0,
        };
        crate::combat::Manned {
            entity: 1,
            template: 2,
            pivot: Vec3::ZERO,
            facing: 0.0,
            yaw: (-90f32.to_radians(), 90f32.to_radians()),
            pitch: (-20f32.to_radians(), 30f32.to_radians()),
            weapon: WeaponSpec {
                template: 3,
                name: "Mounted Grenade Launcher".into(),
                model: None,
                class: None,
                clip_name: None,
                semi: false,
                rate_of_fire: 200.0,
                aim_ai: 15f32.to_radians(),
                clip: 50,
                reserve_clips: 0,
                pellets: 1,
                rounds_per_reload: 0,
                scatter: 0.0,
                ammo: Ammo {
                    template: 4,
                    velocity: speed,
                    max_velocity: 0.0,
                    human_boost: 1.0,
                    gravity,
                    damage: 0.0,
                    damage_min: 0.0,
                    falloff: (0.0, 0.0),
                    dropoff: 0.0,
                    hero: 1.0,
                    key: None,
                    blast: Some(blast),
                    timer: None,
                    timer_blast: None,
                    homing: None,
                    model: None,
                    sticky: false,
                    noise: None,
                },
                lock_on: None,
                seeker: None,
                pickup: None,
                feel: Default::default(),
                hint: None,
                ui: None,
                assist: None,
                camera: None,
                scope: None,
            },
            rounds: 50,
            model: 0,
            hardpoint: 0,
            barrel: None,
            seat: None,
            seat_link: None,
            turret: None,
        }
    }

    fn square(half: f32) -> Keep {
        Keep {
            guid: 7,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![[-half, -half], [half, -half], [half, half], [-half, half]],
            },
            centre: [100.0, 200.0],
            yaw: 0.0,
        }
    }

    /// PmcCon032: outside its gallery border (a pentagon about 2.65 m round
    /// its middle) she steps to its middle; inside it, or with nothing
    /// kept, nowhere.
    #[test]
    fn she_steps_into_a_border_she_is_outside() {
        let border = Keep {
            guid: 0x12d359,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![
                    [0.0, 2.65],
                    [2.5, 0.8],
                    [1.6, -2.1],
                    [-1.6, -2.1],
                    [-2.5, 0.8],
                ],
            },
            centre: [2753.4, -753.1],
            yaw: 0.0,
        };
        let out = Vec3::new(2757.2, -14.0, -751.5);
        assert_eq!(
            step_in_point(std::slice::from_ref(&border), out, false),
            Some(Vec3::new(2753.4, -14.0, -753.1))
        );
        let inside = Vec3::new(2753.6, -14.0, -753.0);
        assert!(border.holds(inside));
        assert_eq!(
            step_in_point(std::slice::from_ref(&border), inside, false),
            None
        );
        assert_eq!(step_in_point(&[], out, false), None);
        // The 11-27 log's shape: the contract's wide region holds her too.
        let wide = Keep {
            guid: 0x12d300,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![
                    [-200.0, -200.0],
                    [200.0, -200.0],
                    [200.0, 200.0],
                    [-200.0, 200.0],
                ],
            },
            centre: [2750.0, -750.0],
            yaw: 0.0,
        };
        let both = [wide, border];
        assert!(both[0].holds(out) && !both[1].holds(out));
        // Fire free: held by the wide one, nothing to step into.
        assert_eq!(step_in_point(&both, out, false), None);
        // Standing in both, a goal 44 m off (PmcCon032's third statue) is
        // kept inside the border, not walked to.
        let statue = Vec3::new(2709.4, -11.7, -759.2);
        let kept = keep_goal(&both, inside, statue);
        assert!(both[1].holds(kept), "{kept}");
        // Fire locked: into the border she is outside of.
        assert_eq!(
            step_in_point(&both, out, true),
            Some(Vec3::new(2753.4, -14.0, -753.1))
        );
        // Inside both, locked or not: nowhere.
        assert_eq!(step_in_point(&both, inside, true), None);
    }

    /// A contract just begun may still put her within bounds (PmcCon018's
    /// come under watch 10 s in); with them watched, some time on, or off
    /// a contract, nothing is waited for.
    #[test]
    fn a_new_contracts_bounds_are_waited_for() {
        assert!(bounds_to_come(Some(0.0), &[]) && bounds_to_come(Some(10.0), &[]));
        assert!(!bounds_to_come(Some(10.0), &[square(50.0)]));
        assert!(!bounds_to_come(Some(BOUNDS_COME), &[]));
        assert!(!bounds_to_come(None, &[]));
    }

    /// PmcCon018: kept within its boundary, a goal beyond it is brought
    /// back inside; outside it (its out-of-bounds timer running), back to
    /// its middle; with nothing kept, as asked.
    #[test]
    fn goals_keep_inside_the_scripts_boundary() {
        let k = [square(50.0)];
        let here = Vec3::new(100.0, 3.0, 200.0);
        // Inside to inside: as asked.
        let g = Vec3::new(130.0, 1.0, 220.0);
        assert_eq!(keep_goal(&k, here, g), g);
        // Inside to 106 m out: stopped short of the edge, on the way.
        let far = Vec3::new(206.0, 1.0, 200.0);
        let got = keep_goal(&k, here, far);
        assert!(k[0].holds(got), "{got}");
        assert!(
            got.x > 140.0 && got.x < 150.0 && (got.z - 200.0).abs() < 1e-3,
            "{got}"
        );
        // Outside (she left): back to its middle.
        let out = Vec3::new(170.0, 2.0, 200.0);
        assert_eq!(keep_goal(&k, out, far), Vec3::new(100.0, 2.0, 200.0));
        // Nothing kept: as asked.
        assert_eq!(keep_goal(&[], here, far), far);
        // A vehicle by its edge is within; one past it is not.
        assert!(within(&k, Vec3::new(145.0, 0.0, 200.0)));
        assert!(!within(&k, Vec3::new(160.0, 0.0, 200.0)));
        assert!(within(&[], Vec3::new(160.0, 0.0, 200.0)));
    }

    /// PmcCon018: the strike goes where most of what the scripts score
    /// stands together, inside her bounds.
    #[test]
    fn the_strike_goes_to_the_thickest_knot_inside() {
        let at = |x: f32, z: f32| Vec3::new(x, 0.0, z);
        let watched = [
            (1, at(0.0, 0.0)),
            (2, at(100.0, 0.0)),
            (3, at(105.0, 5.0)),
            (4, at(95.0, -6.0)),
            (5, at(500.0, 0.0)),
            (6, at(505.0, 0.0)),
            (7, at(498.0, 3.0)),
            (8, at(502.0, -4.0)),
        ];
        assert_eq!(
            strike_knot(&watched, &[], Vec3::ZERO, CALL_FROM.1).map(|k| k.2),
            Some(4)
        );
        // Bounds round the first two knots only: the three by 100 m.
        let keep = Keep {
            guid: 9,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![[-20.0, -20.0], [150.0, -20.0], [150.0, 20.0], [-20.0, 20.0]],
            },
            centre: [0.0, 0.0],
            yaw: 0.0,
        };
        let (_, spot, n) = strike_knot(
            &watched,
            std::slice::from_ref(&keep),
            Vec3::ZERO,
            CALL_FROM.1,
        )
        .unwrap();
        assert_eq!(n, 3);
        assert!(spot.x > 90.0 && spot.x < 110.0);
        assert_eq!(strike_knot(&[], &[], Vec3::ZERO, CALL_FROM.1), None);
        // PmcCon018: a small roof she is kept on, every target outside it.
        // Those in calling reach of its edge are struck from there; those
        // farther are not.
        let roof = Keep {
            region: m2_assets::region::Region {
                corners: vec![[-14.0, -9.0], [14.0, -9.0], [14.0, 9.0], [-14.0, 9.0]],
                ..keep.region.clone()
            },
            ..keep
        };
        let out = [(1, at(0.0, 80.0)), (2, at(4.0, 84.0)), (3, at(0.0, 400.0))];
        let (g, _, n) =
            strike_knot(&out, std::slice::from_ref(&roof), Vec3::ZERO, CALL_FROM.1).unwrap();
        assert!(g == 1 || g == 2);
        assert_eq!(n, 2);
        assert_eq!(
            strike_knot(&out[2..], &[roof], Vec3::ZERO, CALL_FROM.1),
            None
        );
        // Of two knots, the one of what the scripts spawned, though
        // smaller.
        let s = m2_game::api::FIRST_SPAWNED;
        let mixed = [
            (1, at(0.0, 0.0)),
            (2, at(1.0, 0.0)),
            (3, at(2.0, 0.0)),
            (s, at(300.0, 0.0)),
            (s + 1, at(301.0, 0.0)),
        ];
        assert_eq!(
            strike_knot(&mixed, &[], Vec3::ZERO, CALL_FROM.1).map(|k| k.2),
            Some(2)
        );
    }

    /// PmcCon018's two strikes: the one that sets off a row of barrels,
    /// not the one with more beside it that go no further; and the laser
    /// reaches past where the satellite's view does.
    #[test]
    fn a_strike_goes_where_it_spreads_furthest() {
        let s = m2_game::api::FIRST_SPAWNED;
        let at = |x: f32, z: f32| Vec3::new(x, 0.0, z);
        let mut things = vec![
            (s, at(0.0, 0.0)),
            (s + 1, at(3.0, 0.0)),
            (s + 2, at(0.0, 3.0)),
            (s + 3, at(3.0, 3.0)),
        ];
        things.extend((0..8).map(|k| (s + 10 + k, at(200.0 + 8.0 * k as f32, 0.0))));
        let (g, _, n) = strike_knot(&things, &[], Vec3::ZERO, CALL_FROM.1).unwrap();
        assert!(g >= s + 10 && n == 8, "{g:#x} takes {n}");
        // A gap wider than it spreads over ends it.
        let spots: Vec<Vec3> = [0.0, 8.0, 16.0, 30.0].map(|x| at(x, 0.0)).to_vec();
        assert_eq!(chain(&spots, at(0.0, 0.0)), 3);
        let roof = Keep {
            guid: 9,
            region: m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![[-14.0, -9.0], [14.0, -9.0], [14.0, 9.0], [-14.0, 9.0]],
            },
            centre: [0.0, 0.0],
            yaw: 0.0,
        };
        let out = [(s, at(0.0, 120.0))];
        let keep = std::slice::from_ref(&roof);
        assert_eq!(strike_knot(&out, keep, Vec3::ZERO, CALL_FROM.1), None);
        assert!(strike_knot(&out, keep, Vec3::ZERO, LASER_FROM).is_some());
    }

    /// PmcCon034's 11-27 check: 3 m from her spot, the statue in her
    /// eye's sight but her sight distrusted, she isn't there yet; within
    /// a metre, or trusted, she is.
    #[test]
    fn a_distrusted_sight_does_not_count_as_at_the_perch() {
        let here = Vec3::new(2616.6, 22.1, -981.4);
        let spot = Vec3::new(2619.2, 21.7, -982.9);
        assert!(!at_perch(true, true, spot, here));
        assert!(at_perch(true, false, spot, here));
        assert!(!at_perch(false, false, spot, here));
        assert!(at_perch(true, true, spot, spot + Vec3::X * 0.5));
    }

    /// From samples: the Anti-Material Rifle's round (90 damage, 5 a clip)
    /// against PmcCon034's bonus statue (health 5, 0.1 of that round's key)
    /// is one round; a gallery target (1.0) is worn by any; a column that
    /// takes a little and stands a clip (0.025 of 90 against 400) isn't.
    #[test]
    fn rounds_wear_what_a_clip_of_hers_breaks() {
        assert!(worn_by_rounds(0.1, 90.0, 5.0, 5));
        assert!(worn_by_rounds(1.0, 90.0, 10.0, 5));
        assert!(!worn_by_rounds(0.025, 90.0, 400.0, 5));
        assert!(!worn_by_rounds(0.0, 90.0, 5.0, 5));
        // A round that takes a little, but a clip of it breaks the target:
        // 0.025 of 25, 30 a clip, 18.75 against 5: worn.
        assert!(worn_by_rounds(0.025, 25.0, 5.0, 30));
    }

    /// PmcCon034: her rounds into the roof by her count as short; one on
    /// the statue, or far from her, doesn't.
    #[test]
    fn rounds_on_her_own_roof_strike_short() {
        let strike = |at: Vec3| crate::combat::Strike {
            at,
            damage: 10.0,
            key: None,
            round: 10.0,
            kind: 0,
            hers: true,
        };
        let eye = Vec3::new(2616.6, 23.8, -981.4);
        let statue = Vec3::new(2687.0, -12.9, -1039.8);
        let roof = Vec3::new(2621.0, 21.5, -985.0);
        let near_it = statue + Vec3::new(1.0, 0.5, 0.0);
        let far_off = Vec3::new(2900.0, 0.0, -700.0);
        let got = short_strikes(
            &[strike(roof), strike(near_it), strike(far_off)],
            eye,
            statue,
            true,
        );
        assert_eq!(got, 1);
        assert_eq!(short_strikes(&[], eye, statue, true), 0);
    }

    /// PmcCon034 on bf71552c: her rounds at a statue met a palm tree a
    /// little past half way, and none counted as short.
    #[test]
    fn rounds_into_a_palm_past_half_way_strike_short() {
        let eye = Vec3::new(2611.5, 23.7, -988.0);
        let statue = Vec3::new(2658.0, -12.9, -1080.8);
        let short_by = |hers, at: Vec3, key, put_up| {
            let strike = crate::combat::Strike {
                at,
                damage: 90.0,
                key: Some(key),
                round: 90.0,
                kind: 0,
                hers,
            };
            short_strikes(&[strike], eye, statue, put_up)
        };
        let short = |at, key, put_up| short_by(true, at, key, put_up);
        let palm = eye.lerp(statue, 0.52);
        let tree = StaticKey::Object(1);
        assert_eq!(short(palm, tree, true), 1);
        // As far off her line as the run's may have been.
        let aside = (statue - eye).cross(Vec3::Y).normalize();
        assert_eq!(short(palm + aside * 1.2, tree, true), 1);
        // A soldier's, there or right by her.
        assert_eq!(short_by(false, palm, tree, true), 0);
        assert_eq!(short_by(false, eye + Vec3::X * 5.0, tree, true), 0);
        assert_eq!(short(eye + Vec3::X * 5.0, tree, true), 1);
        // Off her line, by the statue, on the ground or another target, or
        // of a target that may be the island's object itself.
        assert_eq!(short(palm + aside * 3.0, tree, true), 0);
        assert_eq!(short(eye.lerp(statue, 0.99), tree, true), 0);
        assert_eq!(short(palm, StaticKey::Cell(1), true), 0);
        assert_eq!(short(palm, StaticKey::Entity(1), true), 0);
        assert_eq!(short(palm, tree, false), 0);
    }

    /// PmcCon034 on bf71552c: a palm tree took every round at the nearest
    /// statue, and bonus statues hidden from her roof came due again every
    /// few seconds and drew her off it before [`RIFLE_TRY`] was up: the
    /// statues beyond, in plain sight, were never shot at.
    #[test]
    fn a_target_behind_a_palm_does_not_keep_her_from_those_beyond() {
        use m2_engine::CollisionShape;
        const BEHIND: u32 = 1;
        const BEYOND: u32 = 2;
        const BONUS: [u32; 4] = [3, 4, 5, 6];
        let hash = m2_assets::name_hash;
        let mut index = m2_engine::WorldIndex::default();
        let db = &mut index.template_db;
        db.damage = Some(m2_engine::tuning::DamageTable::from_cells(
            vec![hash("Target")],
            vec![hash("Bullet")],
            vec![1.0],
        ));
        db.modifiers.insert(1, hash("Target"));
        let durability = m2_engine::durability::Durability {
            health: 10.0,
            invincible: false,
            collapse: None,
            burn: None,
        };
        db.durability.insert(1, durability);
        let mut world = m2_engine::World::by_hand(index).unwrap();
        let mut put = |key, half: Vec3, at: Vec3| {
            let shape = CollisionShape::cuboid(half);
            (world.physics).add_static(StaticKey::Cell(key), &shape, at, Quat::IDENTITY);
        };
        // Her roof, 20 m up, and what hides the bonus statues from it.
        put(1, Vec3::new(4.0, 10.0, 4.0), Vec3::Y * 10.0);
        put(2, Vec3::new(1.0, 30.0, 30.0), Vec3::new(-30.0, 0.0, 0.0));
        world.physics.step(1.0 / 60.0);
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let mut game = Game::new(
            scene,
            crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z),
        );
        game.scene.world = Some(world);
        let mut marks = Vec::new();
        let mut stand = |target: u32, at: Vec3| {
            let half = Vec3::new(0.4, 1.0, 0.4);
            (game.scene.props).show_box_for_test(target, at, 1, (-half, half));
            marks.push(Mark {
                target,
                kind: "destroy".into(),
                name: format!("statue {target}"),
                at,
                alive: true,
                mission: None,
                secondary: false,
            });
        };
        stand(BEHIND, Vec3::new(0.0, 1.0, 100.0));
        stand(BEYOND, Vec3::new(40.0, 1.0, 110.0));
        for (i, b) in BONUS.into_iter().enumerate() {
            stand(b, Vec3::new(-60.0, 1.0, i as f32));
        }
        let mut p = Player::new(0.0, 0.0, 0.0, None);
        p.character.position.y = 20.0;
        p.landed = true;
        game.scene.player = Some(p);
        game.on_foot = true;
        // Her rifle alone, as the contract has it.
        game.combat.launcher_rounds = None;
        let objectives = ["Destroy targets (0/6)".to_owned()];
        let mut auto = Autoplay {
            keep: vec![Keep {
                centre: [0.0, 0.0],
                ..square(3.5)
            }],
            ..Autoplay::default()
        };
        let (mut last, mut palm) = (f32::MIN, 0);
        // The bonus statues come one by one, as the scripts' trucks do.
        for i in 0..(200 * 30) {
            let now = i as f32 / 30.0;
            let up = 2 + ((now / 4.0) as usize).min(BONUS.len());
            let intent = auto.step(&mut game, &marks[..up], &objectives, &[], 1.0 / 30.0);
            let p = game.scene.player.as_mut().unwrap();
            p.yaw += intent.look.x;
            p.pitch += intent.look.y;
            let eye = p.eye();
            game.combat.struck.clear();
            // An aimed round about every 1.5 s, as with her rifle there.
            if !intent.trigger.fire || now - last < 1.5 {
                continue;
            }
            last = now;
            match auto.goal {
                Some(Goal::Blast { target: BEYOND, .. }) => {
                    assert!(palm >= SHORT_GIVE_UP, "the nearest first");
                    return;
                }
                Some(Goal::Blast { target: BEHIND, at }) => {
                    palm += 1;
                    game.combat.struck.push(crate::combat::Strike {
                        at: eye.lerp(at, 0.52),
                        damage: 90.0,
                        key: Some(StaticKey::Object(1)),
                        round: 90.0,
                        kind: hash("Bullet"),
                        hers: true,
                    });
                }
                _ => {}
            }
        }
        panic!("never shot at the one beyond; {palm} rounds into the palm");
    }

    /// #814's 11-27 check: the boulder she wedged on (object 42914, its
    /// box about [-817, -2753] to [-812, -2749]) is kept out of, with room
    /// round it, once seen ahead; not one where she is going, nor one a
    /// building's size.
    #[test]
    fn what_stands_ahead_is_kept_out_of() {
        let rock = |half: Vec3| m2_engine::path_search::Obstacle {
            point: Vec3::new(-812.0, -20.4, -2749.0),
            id: 0,
            ground: false,
            ledge: false,
            pose: (Vec3::new(-814.7, -21.4, -2750.9), Quat::IDENTITY),
            min: -half,
            max: half,
        };
        let boulder = rock(Vec3::new(2.5, 1.5, 2.0));
        let goal = Vec2::new(-880.0, -2800.0);
        let (lo, hi) = keep_off_box(&boulder, goal).unwrap();
        assert!((lo - Vec2::new(-819.2, -2754.9)).length() < 0.01, "{lo}");
        assert!((hi - Vec2::new(-810.2, -2746.9)).length() < 0.01, "{hi}");
        assert_eq!(keep_off_box(&boulder, Vec2::new(-814.7, -2750.9)), None);
        assert_eq!(keep_off_box(&rock(Vec3::new(30.0, 5.0, 30.0)), goal), None);
    }

    /// MecCon001: off the throttle over a drop at 25.5 m/s, not at a walk
    /// or on the level.
    #[test]
    fn she_slows_for_a_crest() {
        assert!(crest_ahead(3.0, 25.5));
        assert!(!crest_ahead(3.0, 8.0));
        assert!(!crest_ahead(0.5, 25.5));
        assert!(!crest_ahead(-4.0, 25.5));
    }

    /// The 11-26 nightly's guns: a shot starts at the weapon's hardpoint
    /// node, no offset added (the 360's 0x8227F698); without a hardpoint,
    /// the pivot fallback.
    #[test]
    fn rounds_start_at_the_weapons_hardpoint() {
        use crate::combat::MANNED_MUZZLE;
        let aim = Vec3::new(-0.8, 0.0, -0.6);
        let mut g = gun(100.0, 9.8);
        g.pivot = Vec3::new(0.0, 1.1, 0.0);
        // No hardpoint known: from the pivot, as before.
        assert!(g.muzzle(aim).distance(g.pivot + aim * MANNED_MUZZLE) < 1e-4);
        // PmcCon033's M101A1: its hardpoint is its muzzle node, no weapon
        // model: the round starts there, whatever the aim.
        let mount = Vec3::new(0.0, 1.28, 4.14);
        g.barrel = Some((mount, Vec3::ZERO));
        assert!(g.muzzle(aim).distance(mount) < 1e-4);
        assert!(g.muzzle(Vec3::Z).distance(mount) < 1e-4);
        // A weapon with a muzzle node: the node, turned with the aim.
        let node = Vec3::new(0.0, 0.22, 1.35);
        g.barrel = Some((mount, node));
        assert!(g.muzzle(Vec3::Z).distance(mount + node) < 1e-4);
    }

    #[test]
    fn a_gun_covers_only_what_it_turns_and_tilts_to() {
        let rocket = gun(100.0, 0.0);
        // Ahead and level, and 80 degrees round: covered.
        assert!(covers(&rocket, Vec3::new(0.0, 0.0, 50.0)));
        assert!(covers(&rocket, Vec3::new(49.0, 0.0, 8.6)));
        // Behind it: not.
        assert!(!covers(&rocket, Vec3::new(0.0, 0.0, -50.0)));
        // A column's middle 12 m off and 4.9 m down is past its 20 degrees
        // down; one 2 m down is not (PmcCon031's MG platform).
        assert!(!covers(&rocket, Vec3::new(0.0, -4.9, 12.0)));
        assert!(covers(&rocket, Vec3::new(0.0, -2.0, 12.0)));
    }

    #[test]
    fn a_lobbed_round_leaves_the_muzzle_above_its_target() {
        // A grenade at 40 m/s for a column 60 m off and 4 m down: up, on
        // the lower arc, and covered though the column is below the gun.
        let gl = gun(40.0, 1.0);
        let at = Vec3::new(0.0, -4.0, 60.0);
        let d = launch_dir(&gl, at);
        assert!(d.y > 0.0, "{d}");
        assert!(d.y < 45f32.to_radians().sin(), "{d}");
        assert!(covers(&gl, at));
        // Out of its reach: 45 degrees up.
        let far = launch_dir(&gl, Vec3::new(0.0, 0.0, 1000.0));
        assert!((far.y - 45f32.to_radians().sin()).abs() < 1e-4, "{far}");
        // A rocket goes straight at it.
        let rocket = gun(100.0, 0.0);
        assert!((launch_dir(&rocket, at) - at.normalize()).length() < 1e-5);
    }

    // On foot with a soldier fighting her, a ride the scripts mark close
    // by is got into first; far off, wrecked, or marked to destroy, it is
    // not (and she fights back as before).
    #[test]
    fn stepping_off_a_box_ends_past_its_widest_reach() {
        let (lo, hi) = (Vec3::new(-3.0, 0.0, -4.0), Vec3::new(3.0, 2.0, 4.0));
        let off = off_the_box(
            Vec3::new(10.0, 1.0, 10.0),
            lo,
            hi,
            Vec3::new(12.0, 3.0, 10.0),
        );
        assert_eq!(off, Vec3::new(10.0 + 5.0 + STEP_OFF, 1.0, 10.0));
    }

    #[test]
    fn her_own_strike_is_chosen_over_a_scripts_delivery() {
        use crate::support::{Item, Kind, Stocked};
        let c4 = Stocked {
            key: "c4".to_owned(),
            name: "C4".to_owned(),
            method: "Smoke".to_owned(),
            count: 1,
            free: true,
            ..Stocked::default()
        };
        let bomb = Item {
            kind: Kind::SatelliteBomb,
            count: 1,
            free: false,
        };
        assert_eq!(
            strike_line(&[Entry::Stocked(&c4), Entry::Own(bomb)]),
            Some(1)
        );
        assert_eq!(strike_line(&[Entry::Stocked(&c4)]), None);
        // The scripts' satellite bomb (#637) is a strike too, while she
        // has one.
        let mut theirs = Stocked {
            key: "VzaCon01_SatBomb".to_owned(),
            name: "Satellite Guided Bomb".to_owned(),
            method: "Satellite".to_owned(),
            count: 1,
            free: true,
            ..Stocked::default()
        };
        assert_eq!(
            strike_line(&[Entry::Stocked(&c4), Entry::Stocked(&theirs)]),
            Some(1)
        );
        theirs.count = 0;
        assert_eq!(strike_line(&[Entry::Stocked(&theirs)]), None);
    }

    /// #856's 11-27 check of PmcCon034: its bonus statue (marked in the
    /// secondary colour, 72 m off) waits for the gallery's targets (98 m
    /// off); with only it left, it is taken.
    #[test]
    fn a_contracts_own_targets_come_before_its_optional_ones() {
        let mark = |target: u32, at: Vec3, secondary: bool| Mark {
            target,
            kind: "destroy".to_owned(),
            name: format!("mark {target:#x}"),
            at,
            alive: true,
            mission: Some(crate::mission::MarkFor::Id("PmcCon034".to_owned())),
            secondary,
        };
        let bonus = mark(0x4000_0233, Vec3::new(2663.6, -10.7, -938.5), true);
        let gallery = mark(0xf30ba, Vec3::new(2687.0, -12.9, -1039.8), false);
        let got: Vec<u32> = contract_first(vec![&bonus, &gallery])
            .iter()
            .map(|m| m.target)
            .collect();
        assert_eq!(got, [0xf30ba]);
        let got: Vec<u32> = contract_first(vec![&bonus])
            .iter()
            .map(|m| m.target)
            .collect();
        assert_eq!(got, [0x4000_0233]);
    }

    #[test]
    fn a_way_round_is_kept_to_unless_far_longer_than_the_line() {
        // MecCon001's rock field, 12-15: 298 m round for 109 m straight.
        assert!(worth_going_round(true, 298.0, 109.0));
        // 829 m for 133 m.
        assert!(!worth_going_round(true, 829.0, 133.0));
        // One that ends short of the checkpoint.
        assert!(!worth_going_round(false, 18.0, 67.0));
    }

    #[test]
    fn a_spell_at_the_wheel_starts_afresh_after_a_break() {
        let first = at_the_wheel(None, 3, 14.9);
        assert_eq!(first, (3, 14.9, 14.9));
        let on = at_the_wheel(Some(first), 3, 15.0);
        assert_eq!(on, (3, 14.9, 15.0));
        // Out and in again, or in another vehicle.
        assert_eq!(at_the_wheel(Some(on), 3, 20.0).1, 20.0);
        assert_eq!(at_the_wheel(Some(on), 4, 15.1).1, 15.1);
    }

    #[test]
    fn racing_she_looks_three_seconds_ahead() {
        assert_eq!(race_look(25.0), 75.0);
        assert_eq!(race_look(0.0), RACE_LOOK_LEAST);
        assert_eq!(race_look(-5.0), RACE_LOOK_LEAST);
    }

    /// The same check: 20 s aimed at the bonus statue, rounds 5000 to
    /// 5000. Passed over after 5 s without a round; not while she fires.
    #[test]
    fn a_target_aimed_at_with_no_round_fired_is_given_up() {
        assert!(!gave_up_unfired(12.4, 15.0, 0, 0));
        assert!(gave_up_unfired(12.4, 17.4, 0, 0));
        assert!(!gave_up_unfired(12.4, 32.4, 0, 3));
    }

    #[test]
    fn a_contracts_places_come_before_pickups() {
        let mark = |target: u32, mission: Option<&str>| Mark {
            target,
            kind: "deliverable".to_owned(),
            name: format!("mark {target}"),
            at: Vec3::ZERO,
            alive: true,
            mission: mission.map(|id| crate::mission::MarkFor::Id(id.to_owned())),
            secondary: false,
        };
        let (cash, drop) = (mark(1, None), mark(2, Some("OilCon003")));
        let kept: Vec<u32> = contract_first(vec![&cash, &drop])
            .iter()
            .map(|m| m.target)
            .collect();
        assert_eq!(kept, [2]);
        // With no contract's place, the rest stay.
        assert_eq!(contract_first(vec![&cash]).len(), 1);
    }

    #[test]
    fn a_taken_action_is_kept_only_while_its_marker_is_up() {
        let mark = |target: u32, kind: &str, alive: bool| Mark {
            target,
            kind: kind.to_owned(),
            name: format!("mark {target}"),
            at: Vec3::ZERO,
            alive,
            mission: None,
            secondary: false,
        };
        assert!(marked_again(&[mark(7, "action", true)], 7));
        // Its marker gone: forgotten.
        assert!(!marked_again(&[], 7));
        assert!(!marked_again(&[mark(7, "action", false)], 7));
        assert!(marked_again(&[mark(7, "pickup_fuel_2", true)], 7));
        assert!(!marked_again(&[mark(8, "action", true)], 7));
    }

    #[test]
    fn a_marked_ride_close_by_is_boarded_before_a_fight() {
        let mark = |target: u32, kind: &str| Mark {
            target,
            kind: kind.to_owned(),
            name: format!("ride {target}"),
            at: Vec3::ZERO,
            alive: true,
            mission: None,
            secondary: false,
        };
        let ride = |guid: u32, x: f32, usable: bool| Ride {
            guid: Some(guid),
            at: Some(Vec3::new(x, 0.0, 0.0)),
            usable,
        };
        let here = Vec3::ZERO;
        // Near: boarded (index 1, the marked one, not the unmarked car).
        let marks = [mark(7, "action")];
        let rides = [ride(5, 3.0, true), ride(7, 15.0, true)];
        let (i, m, d) = board_first(&marks, &rides, here).expect("boarded first");
        assert_eq!((i, m.target), (1, 7));
        assert!((d - 15.0).abs() < 1e-4);
        // Far: none, so the fight goes ahead.
        let rides = [ride(7, BOARD_FIRST + 5.0, true)];
        assert!(board_first(&marks, &rides, here).is_none());
        // Wrecked (or otherwise unusable): none.
        let rides = [ride(7, 15.0, false)];
        assert!(board_first(&marks, &rides, here).is_none());
        // Marked to destroy, or its mark gone: none.
        let rides = [ride(7, 15.0, true)];
        assert!(board_first(&[mark(7, "destroy")], &rides, here).is_none());
        let gone = Mark {
            alive: false,
            ..mark(7, "action")
        };
        assert!(board_first(&[gone], &rides, here).is_none());
        // Of two marked, the nearer.
        let marks = [mark(7, "action"), mark(8, "deliverable")];
        let rides = [ride(7, 30.0, true), ride(8, 10.0, true)];
        assert_eq!(board_first(&marks, &rides, here).map(|r| r.0), Some(1));
    }
}
