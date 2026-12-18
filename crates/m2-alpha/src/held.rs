//! What a hero plays for the weapon in her hands: the on-foot animation
//! table's clips for each equipment class she can hold, the stow and
//! take-up clips of a weapon switch, and the weapon pickup.
//!
//! The game keys a character's clips by the class of its primary weapon
//! (the on-foot table's `PrimaryEquipmentClass`: `rifle`, `pistol`,
//! `rocket`, ...), so a machine pistol is held, aimed and run with as a
//! pistol, not a rifle. The stance and action table (`6802c321`) names
//! the moves a switch is made of, each an animation handle the on-foot
//! table gives clips for by class:
//!
//! - `StowRightIdle`, `StowRightRun`, `StowLeftIdle`, `StowLeftRun`:
//!   putting away what she holds, standing or on the move;
//! - `EquipRightIdle`, ... `EquipLeftRun`: taking up the next;
//! - `PickupWeapon`: picking a weapon up off the ground (whole body; the
//!   heroes each have their own);
//! - `ReloadIdle`, `ReloadRun`: changing the clip, standing or on the
//!   move (upper body; the rifle, the pistol and the rocket each have
//!   their own; playtest 8).
//!
//! Their rows lay the switch's moves over the upper body (`ActionMask`
//! `UpperBody`) and the pickup over the whole (`FullBody`). Right and
//! left are the sides of her back the weapon goes to or comes from: in
//! the rifle's `StowRightIdle` her left hand rises to her right shoulder,
//! in `StowLeftIdle` her right hand to her left (round 13's traces), as
//! the rifle hangs on her right and what she carries in the launcher's
//! place on her left ([`crate::combat::Combat::slung`]).
//!
//! Provenance: the action names are from samples (round 13: joined from
//! the scripts' words, each matching a table hash); which side is which
//! is inferred from the clips' hands; that a switch is a stow then a
//! take-up, and that the class's clips change between the two, is
//! inferred from the names (the 360 code was not read).

use std::collections::HashMap;

use m2_assets::animation_table::{self as table, AnimationTable};
use m2_engine::Gait;
use m2_engine::hero_action::{self, ThrowWay};

use crate::npc::FightClips;
use crate::scene::Rig;

/// The equipment classes a hero's clips are worked out for: what the
/// heroes' guns' `Equipment` classes hold (the carbine and rifles
/// `Rifle`, the pistols and machine pistols `Pistol`, the RPG and
/// grenade launcher `Rocket`), and nothing, her weapons put away
/// ([`table::UNARMED`]). Each its name and its hash.
pub fn classes() -> [(&'static str, u32); 4] {
    [
        ("rifle", table::RIFLE),
        ("pistol", m2_assets::name_hash("pistol")),
        ("rocket", m2_assets::name_hash("rocket")),
        ("unarmed", table::UNARMED),
    ]
}

/// Which side of her back a weapon hangs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// The rifle's place.
    Right,
    /// The launcher's place.
    Left,
}

impl Side {
    fn word(self) -> &'static str {
        match self {
            Side::Right => "Right",
            Side::Left => "Left",
        }
    }
}

/// What a hero plays holding one class of weapon.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held {
    /// The class (name hash: `rifle`, `pistol`, ...).
    pub class: u32,
    pub clips: FightClips,
    /// The gaits' clips (indices into her rig's clips).
    pub gaits: Vec<(Gait, usize)>,
    /// Putting it away and taking it up, by side and standing or running.
    pub stow: HashMap<(Side, bool), usize>,
    pub equip: HashMap<(Side, bool), usize>,
    /// Changing its clip: for a gun with a reload of its own
    /// ([`table::held_names`]) or the class's, crouched (true) or upright,
    /// running (true) or standing ([`Held::reload_clip`]).
    pub reload: HashMap<(Option<u32>, bool, bool), usize>,
    /// Throwing a grenade with it held, on the move (true) or standing,
    /// each way from her facing: the clip and when in it the grenade
    /// leaves her hand ([`throw_clip`]).
    pub throws: HashMap<(bool, ThrowWay), (usize, f32)>,
    /// Setting off her placed C4 with it held: the clip of the `Upright`
    /// detonate action ([`table::DETONATE_ACTION`]) with the `C4
    /// Detonator` in use.
    pub detonate: Option<usize>,
    /// Taking a grenade in hand and holding it ready with it held: the
    /// `GrabGrenade` and `HoldGrenade` actions' clips with a grenade in
    /// use, `Upright` (0) and `Crouched` (1).
    pub grab: [Option<usize>; 2],
    pub hold: [Option<usize>; 2],
    /// Crouched and aiming ([`m2_engine::on_foot::CROUCH_HOLD`]): each
    /// gait's clip, walking forwards (false) or backwards (true), from
    /// the on-foot table's `Crouch_Aim_*` handles ([`CROUCH_HANDLES`]).
    pub crouch: Vec<(Gait, bool, usize)>,
    /// Standing with the gun up ([`m2_engine::on_foot::GunUp`]): as
    /// [`crouch`](Self::crouch), from the `Upright_Aim_*` handles
    /// ([`UPRIGHT_HANDLES`]).
    pub upright: Vec<(Gait, bool, usize)>,
    /// Crouched with the gun down, standing still (`Crouch_Idle`).
    pub crouch_idle: Option<usize>,
    /// Crouched and aiming, standing: the shuffles round to the left and
    /// to the right (`Crouch_Aim_Shuffle_Left90`, `..._Right90`).
    pub shuffle: [Option<usize>; 2],
    /// The same standing upright with the gun up
    /// (`Upright_Aim_Shuffle_Left110`, `..._Right90`).
    pub upright_shuffle: [Option<usize>; 2],
    /// Her own aim sweeps for the class, standing and moving, and their
    /// firing sweeps ([`m2_engine::aim_sweep`]): the on-foot table's rows
    /// for her and the class under the rifle sweeps' handles.
    pub sweeps: Option<crate::scene::Sweeps>,
    /// The upright stance's, for the gun up without aiming in.
    pub upright_sweeps: Option<crate::scene::Sweeps>,
    /// Standing still with it: the second idle she settles into and the
    /// fidget ([`m2_engine::stand_idle`]), the upright locomotion node's
    /// entries 12 ([`SETTLED_HANDLE`]) and 13 (`Upright_Fidget`).
    pub settled: Option<usize>,
    pub fidget: Option<usize>,
    /// `RunStop`: the slide to a stop after a run, the whole body
    /// ([`m2_engine::on_foot::RunStop`]). Every hero has one of their own
    /// for each class.
    pub run_stop: Option<usize>,
    /// The jump's take-off, standing and on the move (`Upright`
    /// `JumpTakeoffStationary` and `JumpTakeoffMoving`): the clip and
    /// when in it its `jump` event launches her
    /// ([`m2_engine::human_state`]).
    pub windup: [Option<(usize, f32)>; 2],
    /// The staggers, by [`m2_engine::stagger::Stagger`] and
    /// [`m2_engine::stagger::Direction`]: the `Upright` `StaggerShort`,
    /// `StaggerInPlace` and `StaggerLong` rows of each `DamageDirection`.
    pub staggers: [[Option<usize>; 4]; 3],
    /// Whether each stagger's row is `Driven` (its clip moving her): the
    /// `StaggerLong` rows are, `gravity`
    /// ([`m2_assets::animation_table::action_driven_hurt`]).
    pub staggers_driven: [[table::Driven; 4]; 3],
}

/// The upright locomotion node's second idle: entry 12 of its handle
/// list (0x82B4DA98, from the 360 code). Its name is not known (no name
/// guessed hashes to it); the on-foot table gives it rows by class and
/// character, and to anyone holding anything its stand-in for no clip.
pub const SETTLED_HANDLE: u32 = 0x2403_f715;

/// The upright locomotion node's fidget, entry 13 of the same list, by
/// name (its hash is the entry, 700d4de0).
pub const FIDGET_HANDLE: &str = "Upright_Fidget";

/// The on-foot table's handles for the crouched, aiming gaits, by name
/// (their hashes are in the table; the names are the ones that hash to
/// them, as `Upright_Idle` and `Upright_Jog_Forward` do to the upright
/// gaits'): the 360 aims in by going `Crouched`, and its aim movement
/// (`AimMovementNodes`, 0x82802B10) is these seven and two 90 degree
/// shuffles. The alpha's run and sprint are the 360's jog and run.
pub const CROUCH_HANDLES: [(Gait, bool, &str); 7] = [
    (Gait::Idle, false, "Crouch_Aim_Idle"),
    (Gait::Walk, false, "Crouch_Aim_WalkForward"),
    (Gait::Walk, true, "Crouch_Aim_WalkBackward"),
    (Gait::Run, false, "Crouch_Aim_JogForward"),
    (Gait::Run, true, "Crouch_Aim_JogBackward"),
    (Gait::Sprint, false, "Crouch_Aim_RunForward"),
    (Gait::Sprint, true, "Crouch_Aim_RunBackward"),
];

/// The same for the upright stance's aim movement, which firing without
/// aiming in plays (entries 0 to 6 of the upright node's list, 0x82B4DA98;
/// [`FightClips::AIM_GAITS`] names them).
pub const UPRIGHT_HANDLES: [(Gait, bool, &str); 7] = [
    (Gait::Idle, false, "Upright_Aim_Idle"),
    (Gait::Walk, false, "Upright_Aim_WalkForward"),
    (Gait::Walk, true, "Upright_Aim_WalkBackward"),
    (Gait::Run, false, "Upright_Aim_JogForward"),
    (Gait::Run, true, "Upright_Aim_JogBackward"),
    (Gait::Sprint, false, "Upright_Aim_RunForward"),
    (Gait::Sprint, true, "Upright_Aim_RunBackward"),
];

impl Held {
    /// What her legs play with the gun up (`up`), aimed in (`aimed`) or
    /// not, at `gait`, walking `back`wards or not; crouched and still with
    /// it down, the crouch's idle. `None`: as she goes without it.
    pub fn aim_movement(&self, aimed: bool, up: bool, gait: Gait, back: bool) -> Option<usize> {
        let of = |set: &[(Gait, bool, usize)]| {
            set.iter()
                .find(|&&(g, b, _)| g == gait && b == back)
                .map(|&(.., c)| c)
        };
        match (aimed, up) {
            (true, false) if gait == Gait::Idle => self.crouch_idle.or_else(|| of(&self.crouch)),
            (true, _) => of(&self.crouch),
            (false, true) => of(&self.upright),
            (false, false) => None,
        }
    }

    /// Her aim sweeps, aimed in or standing.
    pub fn aim_sweeps(&self, aimed: bool) -> Option<crate::scene::Sweeps> {
        if aimed {
            self.sweeps
        } else {
            self.upright_sweeps.or(self.sweeps)
        }
    }

    /// The reload to play for the gun `name`d in the clip tables, crouched
    /// or upright, running or standing: its own rows, else its class's
    /// (the other pace's, then the upright ones, where the table gives
    /// only those).
    pub fn reload_clip(&self, name: Option<u32>, crouched: bool, running: bool) -> Option<usize> {
        [
            (name, crouched),
            (None, crouched),
            (name, false),
            (None, false),
        ]
        .into_iter()
        .flat_map(|(n, c)| [(n, c, running), (n, c, !running)])
        .find_map(|key| self.reload.get(&key))
        .copied()
    }
}

/// Every class's [`Held`], and her pickup.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moves {
    pub held: Vec<Held>,
    /// Coming down from a fall that hurt, light and heavy (`Upright`
    /// `FallImpactLight` and `FallImpactHeavy`): the whole body, once
    /// ([`m2_engine::on_foot::fall_impact`]).
    pub fall_impacts: [Option<usize>; 2],
    /// `PickupWeapon`: the whole body, once.
    pub pickup: Option<usize>,
    /// `KnockDown`: the fall into a knockdown, whose end leads to
    /// `KnockedDown` `Idle` ([`crate::combat::KnockedHer::entering`]).
    pub knockdown: Option<usize>,
    /// Out of an overturned vehicle: `Prone` `CrawlExitVehicle`, looped
    /// as she slides, and `CrawlExitVehicleGetup`, once, where she ends.
    pub crawl_out: [Option<usize>; 2],
    /// Carrying someone: standing, walking and running, the `Carrying`
    /// locomotion node's gaits ([`hero_action::CARRY_GAITS`]).
    pub carrying: [Option<usize>; 3],
    /// The grapple's aim clips ([`m2_engine::grapple_aim`]), sets A and
    /// B: the three held clips and the difference clip, as the table
    /// gives them for the sets' handles.
    pub grapple: [Option<[usize; 4]>; 2],
    /// How her `Upright` `MeleeBash` lies over her legs: the row's
    /// `ActionMask` over its `LocomotionMask` ([`table::action_masks`]);
    /// `None` for a whole-body row or a rig without the partitions.
    pub bash_layers: Option<std::sync::Arc<m2_engine::partition::Layering>>,
    /// How the detonate action lies over her legs (its `Upright` row:
    /// `UpperBody` over 0x7467CD6E, [`table::action_masks_of`]).
    pub detonate_layers: Option<std::sync::Arc<m2_engine::partition::Layering>>,
    /// How the grab and the hold lie over her legs (their `Upright` rows:
    /// `UpperBody` over 0x7467CD6E).
    pub grab_layers: Option<std::sync::Arc<m2_engine::partition::Layering>>,
    /// `Carrying` `Pickup` and `Drop`: lifting someone onto her shoulder
    /// and putting them down. Both rows are `Driven` `true`
    /// ([`m2_assets::animation_table::action_driven`]): the clip's root
    /// moves her ([`crate::player::Player::start_driven`]).
    pub carry_pickup: Option<usize>,
    pub carry_drop: Option<usize>,
    /// The human state table, if the archive has it: which stance and
    /// action each message leads to ([`m2_engine::human_state`]).
    pub states: Option<std::sync::Arc<m2_assets::human_states::HumanStates>>,
}

impl Moves {
    /// The clip she carries someone with at `gait`: the 360's `Carrying`
    /// node has one clip for the jog, the run and the sprint.
    pub fn carry_clip(&self, gait: Gait) -> Option<usize> {
        self.carrying[match gait {
            Gait::Idle => 0,
            Gait::Walk => 1,
            _ => 2,
        }]
    }

    /// The clips for class `class`; the rifle's for a class not worked
    /// out (inferred: the rifle is what every hero starts with).
    pub fn of(&self, class: u32) -> Option<&Held> {
        self.held
            .iter()
            .find(|h| h.class == class)
            .or_else(|| self.held.iter().find(|h| h.class == table::RIFLE))
    }
}

/// A weapon in her hands: its class and the side of her back it hangs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InHand {
    pub class: u32,
    pub side: Side,
}

impl InHand {
    /// Nothing, her weapons put away (`Human.DisableWeapons`): the class
    /// the 360's query gives a person holding nothing (0x828011C0).
    pub const NOTHING: Self = Self {
        class: table::UNARMED,
        side: Side::Right,
    };
}

impl Default for InHand {
    fn default() -> Self {
        Self {
            class: table::RIFLE,
            side: Side::Right,
        }
    }
}

/// A weapon switch under way: `from` is being put away, then `to` taken
/// up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Switch {
    pub from: InHand,
    pub to: InHand,
    /// Seconds in.
    pub time: f32,
    /// The stow's clip and length (none: nothing to play, the take-up at
    /// once), and the take-up's.
    pub stow: Option<(usize, f32)>,
    pub equip: Option<(usize, f32)>,
}

/// Where in a switch she is ([`Switch::at`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Putting away: clip and seconds in.
    Stow(usize, f32),
    /// Taking up: clip and seconds in.
    Equip(usize, f32),
    Done,
}

impl Switch {
    /// A switch from `from` to `to` with the clips `moves` gives, running
    /// or standing as `running` says.
    pub fn new(moves: &Moves, from: InHand, to: InHand, running: bool) -> Self {
        let clip = |held: Option<&Held>, stow: bool, side: Side| {
            let held = held?;
            let map = if stow { &held.stow } else { &held.equip };
            map.get(&(side, running))
                .or_else(|| map.get(&(side, !running)))
                .copied()
        };
        Self {
            from,
            to,
            time: 0.0,
            stow: clip(moves.of(from.class), true, from.side).map(|c| (c, 0.0)),
            equip: clip(moves.of(to.class), false, to.side).map(|c| (c, 0.0)),
        }
    }

    /// With each clip's length from `length`.
    pub fn timed(mut self, length: impl Fn(usize) -> f32) -> Self {
        self.stow = self.stow.map(|(c, _)| (c, length(c)));
        self.equip = self.equip.map(|(c, _)| (c, length(c)));
        self
    }

    /// Where `time` seconds in falls.
    pub fn at(&self, time: f32) -> Phase {
        let stow = self.stow.map_or(0.0, |s| s.1);
        match (self.stow, self.equip) {
            (Some((c, _)), _) if time < stow => Phase::Stow(c, time),
            (_, Some((c, len))) if time - stow < len => Phase::Equip(c, time - stow),
            _ => Phase::Done,
        }
    }

    /// The stow clip's event put the weapon away (0x8228E250): her hands
    /// are empty, and the take-up starts at once, the rest of the stow's
    /// clip unplayed (measured in Xenia: a 0.50 s stow with its event at
    /// 0.33 s lasts 0.33 s).
    pub fn put_away(&mut self) {
        self.time = self.time.max(self.stow.map_or(0.0, |s| s.1));
    }

    /// Whether the class taken up holds by now (the stow is over).
    pub fn swapped(&self) -> bool {
        !matches!(self.at(self.time), Phase::Stow(..))
    }
}

/// The animation handle of each fight clip slot whose action the 360
/// code names ([`hero_action::SLOT_ACTIONS`]), by the slot's key clip
/// ([`FightClips::TABLE_KEYS`]): the stance and action table's, looked up
/// forward. A slot the table has no row for is left out (it stays keyed
/// by its clip).
pub fn slot_handles(actions: &AnimationTable) -> HashMap<u32, u32> {
    FightClips::TABLE_KEYS
        .iter()
        .filter_map(|&(slot, key)| {
            let a = hero_action::slot_action(slot)?;
            Some((key, table::action_handle(actions, a.stance, a.action)?))
        })
        .collect()
}

/// The clip the on-foot table `t` gives `who` holding `class` for the
/// slot keyed by `key`: by the slot's action's handle where `forward`
/// ([`slot_handles`]) has one, else by the first row listing the key
/// clip ([`table::character_clip`]).
pub fn slot_clip(
    t: &AnimationTable,
    forward: &HashMap<u32, u32>,
    key: u32,
    who: (u32, u32),
    class: u32,
    fits: impl Fn(u32) -> bool,
) -> Option<table::CharacterClip> {
    match forward.get(&key) {
        Some(&handle) => table::handle_clip(t, handle, who, class, fits),
        None => table::character_clip(t, key, who, class, fits),
    }
}

/// `C4 Detonator`: the item in use in the detonate action's clip rows.
const C4_DETONATOR: u32 = 0xa5f4_bc6c;

/// The clip `who` throws a grenade with, holding `class`: the throw's
/// action and way ([`hero_action`]) through both tables, with a grenade
/// in use.
pub fn throw_clip(
    t: &AnimationTable,
    actions: &AnimationTable,
    who: (u32, u32),
    class: u32,
    (moving, way): (bool, ThrowWay),
    fits: impl Fn(u32) -> bool,
) -> Option<table::CharacterClip> {
    let action = hero_action::throw_action(moving);
    let handle = table::action_handle_toward(actions, "Upright", action, way.hash())?;
    table::handle_clip_using(t, handle, who, class, table::GRENADE, fits)
}

/// Works out [`Moves`] for a hero (`who`: the template's gender and
/// character name) on `rig`: for each of [`classes`], the fight clips and
/// gaits the on-foot table `t` gives the class by `keys` (each slot's or
/// gait's key clip, [`FightClips::TABLE_KEYS`] and the gait keys), over
/// `base` (the rifle's as already picked: kept for a slot the table
/// gives the class nothing) and `base_gaits`; the switch's stow and
/// take-up for each class and side; and the pickup. The rifle's are
/// `base` and `base_gaits` themselves (picked against the footage).
/// `actions` is the stance and action table.
pub fn resolve(
    t: &AnimationTable,
    actions: &AnimationTable,
    who: (u32, u32),
    rig: &Rig,
    base: FightClips,
    base_gaits: &[(Gait, usize)],
    gait_keys: &[(Gait, u32)],
) -> Moves {
    let index = |hash: u32| {
        rig.clips
            .iter()
            .position(|c| c.hash == hash && !rig.foreign.contains(&hash))
    };
    let fits = |c: u32| index(c).is_some();
    let stance_handle = |stance: &str, action: u32| {
        actions.lookup(
            &[
                ("Stance", Some(m2_assets::name_hash(stance))),
                ("Action", Some(action)),
                ("AimState", None),
                ("Tandem", None),
                ("Seat", None),
                ("Target", None),
                ("ActionDirection", None),
                ("DamageDirection", None),
            ],
            "AnimationHandles",
        )
    };
    let detonate_handle = stance_handle("Upright", table::DETONATE_ACTION);
    let by_action = |action: &str, class: u32| {
        let h = table::action_handle(actions, "Upright", action)?;
        let p = table::handle_clip(t, h, who, class, fits)?;
        index(p.clip)
    };
    let forward = slot_handles(actions);
    let mut held = Vec::new();
    for (_, class) in classes() {
        let (clips, gaits) = if class == table::RIFLE {
            (base, base_gaits.to_vec())
        } else {
            let theirs = |key: u32| Some(slot_clip(t, &forward, key, who, class, fits)?.clip);
            let mut clips = base;
            clips.by_table(rig, &theirs);
            let gaits = gait_keys
                .iter()
                .filter_map(|&(g, key)| Some((g, index(theirs(key)?)?)))
                .collect();
            (clips, gaits)
        };
        let mut stow = HashMap::new();
        let mut equip = HashMap::new();
        let mut reload = HashMap::new();
        for (running, action) in [(false, "ReloadIdle"), (true, "ReloadRun")] {
            for (stance, crouched) in [("Upright", false), ("Crouched", true)] {
                let Some(h) = table::action_handle(actions, stance, action) else {
                    continue;
                };
                let names = table::held_names(t, class).into_iter().map(Some);
                for name in names.chain([None]) {
                    let held = (class, name.unwrap_or(table::ANY));
                    let p = table::handle_clip_held(t, h, who, held, fits);
                    if let Some(c) = p.and_then(|p| index(p.clip)) {
                        reload.insert((name, crouched, running), c);
                    }
                }
            }
        }
        for side in [Side::Right, Side::Left] {
            // Nothing in her hands: nothing to put away or take up.
            if class == table::UNARMED {
                break;
            }
            for running in [false, true] {
                let gait = if running { "Run" } else { "Idle" };
                let w = side.word();
                if let Some(c) = by_action(&format!("Stow{w}{gait}"), class) {
                    stow.insert((side, running), c);
                }
                if let Some(c) = by_action(&format!("Equip{w}{gait}"), class) {
                    equip.insert((side, running), c);
                }
            }
        }
        let mut throws = HashMap::new();
        for moving in [false, true] {
            for way in ThrowWay::ALL {
                let found = throw_clip(t, actions, who, class, (moving, way), fits)
                    .and_then(|p| index(p.clip))
                    .and_then(|i| Some((i, FightClips::release(&rig.clips[i])?)));
                if let Some(found) = found {
                    throws.insert((moving, way), found);
                }
            }
        }
        let named = |name: &str| {
            let p = table::handle_clip(t, m2_assets::name_hash(name), who, class, fits)?;
            index(p.clip)
        };
        let movement = |handles: [(Gait, bool, &str); 7]| {
            handles
                .iter()
                .filter_map(|&(g, back, name)| Some((g, back, named(name)?)))
                .collect()
        };
        let crouch = movement(CROUCH_HANDLES);
        let upright = movement(UPRIGHT_HANDLES);
        let shuffle = ["Crouch_Aim_Shuffle_Left90", "Crouch_Aim_Shuffle_Right90"].map(named);
        let upright_shuffle =
            ["Upright_Aim_Shuffle_Left110", "Upright_Aim_Shuffle_Right90"].map(named);
        let sweep_of = |keys: [u32; 3]| -> Option<[usize; 3]> {
            let mut out = [0; 3];
            for (o, key) in out.iter_mut().zip(keys) {
                *o = index(table::character_clip(t, key, who, class, fits)?.clip)?;
            }
            Some(out)
        };
        use m2_engine::aim_sweep::{
            CROUCHED_MOVING, CROUCHED_MOVING_FIRE, CROUCHED_STANDING, CROUCHED_STANDING_FIRE,
            RIFLE_MOVING, RIFLE_MOVING_FIRE, RIFLE_STANDING, RIFLE_STANDING_FIRE,
        };
        // She aims in crouched, so the crouched node's sweeps (by handle);
        // the upright ones where the table gives her none.
        let crouched_of = |handles: [u32; 3]| -> Option<[usize; 3]> {
            let mut out = [0; 3];
            for (o, h) in out.iter_mut().zip(handles) {
                *o = index(table::handle_clip(t, h, who, class, fits)?.clip)?;
            }
            Some(out)
        };
        let crouched = crouched_of(CROUCHED_STANDING)
            .zip(crouched_of(CROUCHED_MOVING))
            .map(|(s, m)| {
                let fire = crouched_of(CROUCHED_STANDING_FIRE)
                    .zip(crouched_of(CROUCHED_MOVING_FIRE))
                    .map(|(s, m)| [s, m]);
                crate::scene::Sweeps { aim: [s, m], fire }
            });
        let fire = sweep_of(RIFLE_STANDING_FIRE)
            .zip(sweep_of(RIFLE_MOVING_FIRE))
            .map(|(s, m)| [s, m]);
        let upright_sweeps = sweep_of(RIFLE_STANDING)
            .zip(sweep_of(RIFLE_MOVING))
            .map(|(s, m)| crate::scene::Sweeps { aim: [s, m], fire });
        let sweeps = crouched.or(upright_sweeps);
        let by_handle = |handle: u32| {
            let p = table::handle_clip(t, handle, who, class, fits)?;
            (p.clip != table::NO_ANIMATION)
                .then(|| index(p.clip))
                .flatten()
        };
        let windup = ["JumpTakeoffStationary", "JumpTakeoffMoving"].map(|action| {
            let i = by_action(action, class)?;
            let at = rig.clips[i]
                .clip
                .events
                .iter()
                .find(|e| {
                    e.name
                        .eq_ignore_ascii_case(m2_engine::human_state::JUMP_EVENT)
                })?
                .time;
            Some((i, at))
        });
        let staggers = m2_engine::stagger::Stagger::ALL.map(|s| {
            m2_engine::stagger::Direction::ALL.map(|d| {
                let h = table::action_handle_hurt(actions, "Upright", s.name(), d.hash())?;
                let p = table::handle_clip(t, h, who, class, fits)?;
                index(p.clip)
            })
        });
        let grenade_clip = |stance: &str, action: u32| {
            let h = stance_handle(stance, action)?;
            let p = table::handle_clip_using(t, h, who, class, table::GRENADE, fits)?;
            index(p.clip)
        };
        let (grab, hold) = (
            ["Upright", "Crouched"].map(|st| grenade_clip(st, table::GRAB_GRENADE)),
            ["Upright", "Crouched"].map(|st| grenade_clip(st, table::HOLD_GRENADE)),
        );
        let detonate = detonate_handle.and_then(|h| {
            let p =
                table::handle_clip_in_use(t, h, who, class, (table::GRENADE, C4_DETONATOR), fits)?;
            index(p.clip)
        });
        let staggers_driven = m2_engine::stagger::Stagger::ALL.map(|s| {
            m2_engine::stagger::Direction::ALL
                .map(|d| table::action_driven_hurt(actions, "Upright", s.name(), Some(d.hash())))
        });
        held.push(Held {
            grab,
            hold,
            detonate,
            windup,
            staggers,
            staggers_driven,
            settled: by_handle(SETTLED_HANDLE),
            fidget: by_handle(m2_assets::name_hash(FIDGET_HANDLE)),
            run_stop: by_action(m2_engine::on_foot::RUN_STOP_ACTION, class),
            sweeps,
            upright_sweeps,
            crouch,
            upright,
            crouch_idle: named(hero_action::CROUCH_GAITS[0]),
            shuffle,
            upright_shuffle,
            class,
            clips,
            gaits,
            stow,
            equip,
            reload,
            throws,
        });
    }
    use m2_engine::on_foot;
    Moves {
        held,
        fall_impacts: [on_foot::FallImpact::Light, on_foot::FallImpact::Heavy]
            .map(|i| by_action(i.name(), table::RIFLE)),
        pickup: by_action("PickupWeapon", table::RIFLE),
        // `KnockDown` has no row of its own: it plays the stand-in
        // (0.3 s), whose end completes it (82801650, 82420A00).
        knockdown: table::action_handle(actions, "Upright", "KnockDown")
            .and_then(|h| table::handle_clip_or_stand_in(t, h, who, table::RIFLE, fits))
            .and_then(|p| index(p.clip)),
        crawl_out: ["CrawlExitVehicle", "CrawlExitVehicleGetup"].map(|a| {
            let h = table::action_handle(actions, "Prone", a)?;
            let p = table::handle_clip(t, h, who, table::RIFLE, fits)?;
            index(p.clip)
        }),
        // The carry's rows name no class and no one.
        carrying: hero_action::CARRY_GAITS.map(|h| {
            let p = table::handle_clip(t, h, who, table::RIFLE, fits)?;
            index(p.clip)
        }),
        grapple: [0, 2].map(|state| {
            let set = m2_engine::grapple_aim::clip_set(state);
            let clip = |h: u32| {
                let p = table::handle_clip(t, h, who, table::RIFLE, fits)?;
                index(p.clip)
            };
            let [a, b, c] = set.blended.map(clip);
            Some([a?, b?, c?, clip(set.difference)?])
        }),
        grab_layers: table::action_masks_of(
            actions,
            m2_assets::name_hash("Upright"),
            table::GRAB_GRENADE,
        )
        .filter(|&(a, _)| a != m2_engine::partition::FULL_BODY)
        .and_then(|(a, l)| m2_engine::partition::Layering::new(&rig.skeleton, a, l, false))
        .map(std::sync::Arc::new),
        detonate_layers: table::action_masks_of(
            actions,
            m2_assets::name_hash("Upright"),
            table::DETONATE_ACTION,
        )
        .filter(|&(a, _)| a != m2_engine::partition::FULL_BODY)
        .and_then(|(a, l)| m2_engine::partition::Layering::new(&rig.skeleton, a, l, false))
        .map(std::sync::Arc::new),
        bash_layers: table::action_masks(actions, "Upright", "MeleeBash")
            .filter(|&(a, _)| a != m2_engine::partition::FULL_BODY)
            .and_then(|(a, l)| {
                let driven =
                    table::action_driven(actions, "Upright", "MeleeBash") != table::Driven::No;
                m2_engine::partition::Layering::new(&rig.skeleton, a, l, driven)
            })
            .map(std::sync::Arc::new),
        carry_pickup: table::action_handle(actions, "Carrying", "Pickup")
            .and_then(|h| table::handle_clip(t, h, who, table::RIFLE, fits))
            .and_then(|p| index(p.clip)),
        carry_drop: table::action_handle(actions, "Carrying", "Drop")
            .and_then(|h| table::handle_clip(t, h, who, table::RIFLE, fits))
            .and_then(|p| index(p.clip)),
        states: None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Every slot the 360 code names an action for is one of the fight
    /// clips' slots, so [`slot_handles`] leaves none of them out by a
    /// misspelt name.
    #[test]
    fn every_named_action_is_a_fight_clip_slot() {
        for a in hero_action::SLOT_ACTIONS {
            assert!(
                FightClips::TABLE_KEYS.iter().any(|k| k.0 == a.slot),
                "{}",
                a.slot
            );
        }
    }

    pub(crate) fn moves() -> Moves {
        let pistol = m2_assets::name_hash("pistol");
        let rifle = Held {
            class: table::RIFLE,
            stow: [((Side::Right, false), 1), ((Side::Right, true), 2)].into(),
            equip: [((Side::Right, false), 3)].into(),
            ..Held::default()
        };
        let pistol = Held {
            class: pistol,
            stow: [((Side::Right, false), 4)].into(),
            equip: [((Side::Right, false), 5), ((Side::Right, true), 6)].into(),
            ..Held::default()
        };
        let rocket = Held {
            class: m2_assets::name_hash("rocket"),
            equip: [((Side::Left, false), 7)].into(),
            ..Held::default()
        };
        Moves {
            held: vec![rifle, pistol, rocket],
            fall_impacts: [None, None],
            pickup: Some(9),
            knockdown: None,
            crawl_out: [None, None],
            carrying: [Some(20), Some(21), Some(22)],
            grapple: [None, None],
            bash_layers: None,
            detonate_layers: None,
            grab_layers: None,
            carry_pickup: None,
            carry_drop: None,
            states: None,
        }
    }

    #[test]
    fn a_raised_gun_moves_by_the_stance_she_is_in() {
        let h = Held {
            crouch: vec![(Gait::Idle, false, 1), (Gait::Walk, true, 2)],
            upright: vec![(Gait::Idle, false, 3), (Gait::Walk, true, 4)],
            crouch_idle: Some(5),
            ..Held::default()
        };
        let of = |aimed, up, gait, back| h.aim_movement(aimed, up, gait, back);
        assert_eq!(of(true, true, Gait::Idle, false), Some(1));
        assert_eq!(of(true, true, Gait::Walk, true), Some(2));
        assert_eq!(of(false, true, Gait::Idle, false), Some(3));
        assert_eq!(of(false, true, Gait::Walk, true), Some(4));
        // Lowered: the crouch's own idle, or whatever she does upright.
        assert_eq!(of(true, false, Gait::Idle, false), Some(5));
        assert_eq!(of(false, false, Gait::Idle, false), None);
    }

    /// The `Carrying` node has one clip for the jog, run and sprint.
    #[test]
    fn carrying_runs_on_one_clip_above_a_walk() {
        let m = moves();
        assert_eq!(m.carry_clip(Gait::Idle), Some(20));
        assert_eq!(m.carry_clip(Gait::Walk), Some(21));
        for g in [Gait::Run, Gait::Sprint, Gait::FullSprint] {
            assert_eq!(m.carry_clip(g), Some(22));
        }
        assert_eq!(Moves::default().carry_clip(Gait::Run), None);
    }

    #[test]
    fn the_classes_are_the_tables_words() {
        assert_eq!(m2_assets::name_hash(classes()[0].0), table::RIFLE);
        assert_eq!(m2_assets::name_hash("Rifle"), table::RIFLE);
    }

    #[test]
    fn a_switch_stows_the_old_then_takes_up_the_new() {
        let m = moves();
        let pistol = m2_assets::name_hash("pistol");
        let from = InHand::default();
        let to = InHand {
            class: pistol,
            side: Side::Right,
        };
        let s = Switch::new(&m, from, to, true).timed(|_| 0.5);
        // Running: the rifle's running stow, the pistol's running take-up.
        assert_eq!((s.stow, s.equip), (Some((2, 0.5)), Some((6, 0.5))));
        assert_eq!(s.at(0.25), Phase::Stow(2, 0.25));
        assert_eq!(s.at(0.75), Phase::Equip(6, 0.25));
        assert_eq!(s.at(1.25), Phase::Done);
        assert!(!s.swapped());
        // Put away at the stow's event: the take-up starts there.
        let mut early = s;
        early.time = 0.3;
        early.put_away();
        assert_eq!(early.at(early.time), Phase::Equip(6, 0.0));
        assert!(early.swapped());
        // Once taking up, nothing changes.
        early.time = 0.7;
        early.put_away();
        assert_eq!(early.time, 0.7);
        // Standing back to the rifle: the pistol's standing stow, and the
        // rifle's standing take-up.
        let back = Switch::new(&m, to, from, false).timed(|_| 0.5);
        assert_eq!((back.stow, back.equip), (Some((4, 0.5)), Some((3, 0.5))));
        // Running back: the rifle has no running take-up, so its standing
        // one.
        let back = Switch::new(&m, to, from, true);
        assert_eq!(back.equip.map(|e| e.0), Some(3));
        let to_rocket = InHand {
            class: m2_assets::name_hash("rocket"),
            side: Side::Left,
        };
        let s = Switch::new(&m, from, to_rocket, false).timed(|_| 0.5);
        assert_eq!((s.stow, s.equip), (Some((1, 0.5)), Some((7, 0.5))));
        assert!(matches!(s.at(0.0), Phase::Stow(1, _)));
        // Nothing for the side: no clip, it is done at once.
        let none = Switch::new(&m, to_rocket, to_rocket, false);
        assert_eq!(none.at(0.0), Phase::Done);
        assert!(none.swapped());
    }

    #[test]
    fn holding_nothing_is_the_unarmed_class_and_its_own_moves() {
        assert_eq!(InHand::NOTHING.class, table::UNARMED);
        assert!(classes().iter().any(|c| c.1 == table::UNARMED));
        let mut m = moves();
        m.held.push(Held {
            class: table::UNARMED,
            ..Held::default()
        });
        assert_eq!(
            m.of(InHand::NOTHING.class).map(|h| h.class),
            Some(table::UNARMED)
        );
    }

    #[test]
    fn a_reload_plays_running_or_standing_as_the_table_has_it() {
        let both = Held {
            reload: [
                ((None, false, false), 11),
                ((None, false, true), 12),
                ((None, true, false), 13),
                ((Some(7), false, false), 14),
            ]
            .into(),
            ..Held::default()
        };
        assert_eq!(both.reload_clip(None, false, false), Some(11));
        assert_eq!(both.reload_clip(None, false, true), Some(12));
        // Crouched, its own; and a gun with rows of its own plays them.
        assert_eq!(both.reload_clip(None, true, false), Some(13));
        assert_eq!(both.reload_clip(Some(7), false, false), Some(14));
        // Another gun of the class plays the class's.
        assert_eq!(both.reload_clip(Some(8), false, true), Some(12));
        // Only standing: running plays that too.
        let standing = Held {
            reload: [((None, false, false), 11)].into(),
            ..Held::default()
        };
        assert_eq!(standing.reload_clip(None, false, true), Some(11));
        assert_eq!(standing.reload_clip(Some(7), true, true), Some(11));
        assert_eq!(Held::default().reload_clip(None, false, false), None);
    }

    #[test]
    fn a_class_not_worked_out_holds_as_the_rifle() {
        let m = moves();
        assert_eq!(m.of(0x1234).map(|h| h.class), Some(table::RIFLE));
        assert_eq!(
            m.of(m2_assets::name_hash("pistol")).map(|h| h.class),
            Some(m2_assets::name_hash("pistol"))
        );
    }

    /// The fidget's name hashes to entry 13 of the upright node's list.
    #[test]
    fn the_fidgets_name_is_the_lists_entry() {
        assert_eq!(m2_assets::name_hash(FIDGET_HANDLE), 0x700d_4de0);
    }
}
