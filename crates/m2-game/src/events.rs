//! The `Event` library the scripts schedule everything with.
//!
//! Scripts register an event with a kind, a parameter table, a callback
//! and the callback's data:
//!
//! ```lua
//! Event.Create(Event.TimerRelative, { 5 }, OnTimer, { self })
//! ```
//!
//! [`Events::update`] checks every pending event against the world each
//! frame and calls the callbacks of those that fire. An event made with
//! `Event.Create` fires once and is gone; one made with
//! `Event.CreatePersistent` stays until `Event.Delete`. `Event.Post(name,
//! data)` fires the `ScriptEvent` events listening for `name`.
//!
//! What each kind's parameters mean is read from how the scripts call it
//! (see `wad -- calls`); the readings are noted per kind below.
//!
//! **From the 360 code** ([`docs/fidelity/script-events.md`](../../../docs/fidelity/script-events.md)):
//! - `Event.<Kind>` is the kind's index in the table at 0x82B76898
//!   ([`KINDS`], 44 kinds, each with its channel). There is no
//!   `TimerAbsolute` or `ObjectDamage`; any other name is nil.
//! - `Create(kind, params, callback, data, keep)`: a kind that isn't a
//!   number is an error; parameters its parse can't use make nothing and
//!   answer nil. The id is channel << 16 | a 16-bit serial that skips 0
//!   and ids in use. `keep` true keeps the event through a level load
//!   ([`Events::drop_unkept`], 0x8230A5A8).
//! - Callbacks run channel by channel in [`CHANNEL_ORDER`], the newest
//!   event first in each, the posts (16) then the polled kinds (7) last
//!   (0x8234A7D0).
//! - `Event.Post` queues at most 60 till the next update (0x823584F8).
//! - `TimerRelative { seconds, realTime }` counts real time with
//!   `realTime` true, else game time (0x82355480).
//!
//! **Invented:** an index past the table answers nil; the game's own posts
//! share the 60 cap. Human states, weapons, clip events and context
//! actions are told message by message, as on the 360 ([`Check::Told`]:
//! two targets downed at once are both heard), and each callback runs as
//! its event is checked, so what it makes or posts for a later channel is
//! heard the same frame ([`Events::dispatch`]). **Not ported:** the other
//! channels' message queues. The port has no level load and no
//! pause, so nothing calls [`Events::drop_unkept`] yet and the mission
//! passes one clock for both.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::script::safe_function;

/// What the events need to know about the world. Objects are named by
/// guid (an entity id).
pub trait World {
    /// Where an object is, if it exists.
    fn position(&self, guid: u32) -> Option<[f32; 3]>;
    /// Whether an object exists and isn't dead or destroyed.
    fn is_alive(&self, guid: u32) -> bool;
    /// Who killed an object, when known. The job scripts' hero-only
    /// bounties (`MrxTaskObjectiveDestroy._TargetDestroyed`) count only
    /// what a player's character killed.
    fn killer(&self, _guid: u32) -> Option<u32> {
        None
    }
    /// Whether the faction manager was told of this civilian as a casualty
    /// already: its own watch on civilians' deaths then hears of no killer,
    /// so one civilian is judged, and costs her, once.
    fn casualty_told(&self, _guid: u32) -> bool {
        false
    }
    /// The vehicle an object rides in, if any.
    fn vehicle_of(&self, guid: u32) -> Option<u32>;
    /// The player's character (scripts write it `"hero"`).
    fn player(&self) -> Option<u32>;
    /// Whether an object is simulated near the player rather than
    /// hibernating far away.
    fn is_awake(&self, guid: u32) -> bool;
    /// Whether an object is on the player's screen: in front of her
    /// camera, inside its field of view and draw range, not hidden, and
    /// (when the game can tell) not behind something solid. `None` when
    /// the world doesn't know where the camera is.
    fn is_visible(&self, _guid: u32) -> Option<bool> {
        None
    }
    /// Seconds left of the raw clip a character was last given
    /// (`Human.PlayRawAnimation`), once the game has said how long it is;
    /// `None` while unknown.
    fn raw_clip_left(&self, _guid: u32) -> Option<f32> {
        None
    }
    /// Whether an object is inside a boundary object's area; `None` when
    /// the boundary's shape isn't known.
    fn inside(&self, guid: u32, boundary: u32) -> Option<bool>;
    /// Objects carrying a label (`"Prisoner"`), for parameters that name
    /// a kind of object rather than one.
    fn labelled(&self, label: &str) -> Vec<u32>;
    /// Gives `visit` every object with its labels as name hashes, which
    /// [`labelled`](Self::labelled) matches, so that many labels can be
    /// looked up from one reading; false if the world doesn't list them.
    fn visit_labels(&self, _visit: &mut dyn FnMut(u32, &mut dyn Iterator<Item = u32>)) -> bool {
        false
    }
    /// A number that moves whenever an object comes, goes or has its
    /// labels changed, so the label index can be kept between updates;
    /// `None` (a world that can't say) reads it afresh each update.
    fn labels_generation(&self) -> Option<u64> {
        None
    }
    /// The object with this name in its layer (`"VzaCon001_StartingBoat"`),
    /// for parameters that name one object by name.
    fn named(&self, _name: &str) -> Option<u32> {
        None
    }
    /// Whether an object stands on the ground (`ObjectIsGrounded`,
    /// 0x82354AE8): true for all but vehicles off it, and for anything the
    /// game doesn't know (the 360 answers 1 without an object).
    fn grounded(&self, _guid: u32) -> bool {
        true
    }
    /// Whether `gate`, a friendly faction gate (`friendlygate`), doesn't
    /// know `a` is there: the player in a vehicle, or that vehicle, when
    /// she hasn't honked lately (the gates' tutorial: "The faction won't
    /// know who you are or open their gate unless you honk your horn").
    ///
    /// The 360's `ObjectProximity` test (0x823538A0) has no horn
    /// condition; this filter is the port's, from that text. Inferred: the
    /// text is about the horn, which only a vehicle has, so on foot she is
    /// seen. Read the other way, the gate would never open to her on foot.
    ///
    /// Nor is it asked while she is disguised as the gate's own faction.
    /// From the 360 code: one
    /// press of the horn drops the disguise at once (0x8242E7A0 ->
    /// 0x824457F8). From the scripts: a gate takes her for the faction she
    /// is disguised as. Inferred: so were a honk needed, no gate could ever
    /// take her for it. Disguised as another faction she must honk as ever,
    /// so that the gate first judges her as the PMC, not as that faction:
    /// whether its script judges her twice is not known.
    ///
    /// Only a `<` test asks this: a `>` test, by which a gate sees her
    /// gone, does not, or one opened would stay open as she drove off
    /// (inferred).
    fn unheard_at_gate(&self, _a: u32, _gate: u32) -> bool {
        false
    }
    /// Whether it died: not alive, and not merely taken out of play
    /// (see `ScriptWorld::removed_alive`).
    fn died(&self, guid: u32) -> bool {
        !self.is_alive(guid)
    }
    /// An object's labels (`"Boat"`, `"Tank"`) as name hashes, for class
    /// expressions.
    fn labels(&self, _guid: u32) -> Vec<u32> {
        Vec::new()
    }
    /// An object's health, if the world tracks it.
    fn health(&self, _guid: u32) -> Option<f32> {
        None
    }
    /// Every pad button the player pressed, in order, for minigames
    /// ([`crate::hijack`]).
    fn hijack_presses(&self) -> &[(f64, u32)] {
        &[]
    }
    /// Since when (game seconds) the player holds a pad button down.
    fn hijack_held_since(&self, _button: u32) -> Option<f64> {
        None
    }
    /// Every pad button the player let go, in order.
    fn hijack_releases(&self) -> &[(f64, u32)] {
        &[]
    }
    /// The player's presses of the GUI's named buttons (`"selection"`,
    /// `"cancel"`), each with its game time, for `Button` events.
    fn button_presses(&self) -> &[(f64, String)] {
        &[]
    }
    /// Takes the oldest messages waiting on `channel`'s queue, `most` at
    /// most ([`Message`]): each is told to the events waiting as it is
    /// taken, and never again. None for a channel without a queue here.
    fn take_messages(&mut self, _channel: u8, _most: usize) -> Vec<Message> {
        Vec::new()
    }
}

/// Something that happened, waiting on its channel's queue to be told to
/// the events.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// The player took the context action offered at this object
    /// (`Pg.AddContextAction`), for `ContextAction`.
    Context(u32),
    /// A clip the scripts played on this character by name met the named
    /// event, for `AnimationEvent`.
    Clip(u32, String),
    /// A character's state changed (`Stance.Action`, as the human state
    /// table names them), for `HumanStateTransition`.
    State(StateChange),
    /// A character did something with a weapon, for `WeaponEvent`.
    Weapon(WeaponChange),
    /// An object was hurt, for `ObjectHealthLessThan`.
    Hurt(u32),
    /// An object was taken out of the world, for `ObjectDelete`.
    Removed(u32),
    /// An object died, for `ObjectDeath`.
    Died(Death),
    /// A character took a seat, left one or moved to another, for
    /// `ObjectInSeat`.
    Seat(SeatMove),
    /// The game entered (true) or left a state, for `GameStateChange`.
    GameState(String, bool),
    /// The player took (true) or gave up the controls of her character on
    /// foot (`"human"`) or of a vehicle (`"vehicle"`), for `Player`.
    Controls(&'static str, bool),
    /// A winch took cargo (true) or let it go, for `ObjectWinched`.
    Winch {
        carrier: u32,
        cargo: u32,
        attached: bool,
    },
    /// A character's action played to its end, for `HumanActionComplete`.
    ActionDone(u32),
    /// A physics event of an object, by its name in lower case, for
    /// `ObjectPhysicsEvent`.
    Physics(u32, &'static str),
}

/// A death. From the 360 code: the death message's three words (posted by
/// 0x82232558 from the kill queue 0x831AD128, which the damage function
/// 0x822889F8 fills).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Death {
    /// Word 0: who or what died.
    pub object: u32,
    /// Word 1: what hurt it, the damage record's word 3 (the object whose
    /// `DamageKey`, store 0x83654BB8, or else `Label`s the damage code
    /// reads). 0 on the 360 when a script or a state killed it.
    pub with: Option<u32>,
    /// Word 2: who is held to have done it (0x822F1FB0). 0 on the 360 when
    /// nobody is.
    pub killer: Option<u32>,
}

impl Death {
    /// `object`'s, by `killer` if that is known.
    pub fn of(object: u32, killer: Option<u32>) -> Self {
        Self {
            object,
            with: None,
            killer,
        }
    }
}

/// A seat as `ObjectInSeat` sees it: which it is, when the vehicle's seats
/// are known, and of what kinds ([`DRIVER`], [`PASSENGER`], [`GUNNER`],
/// [`CARGO`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SeatSpot {
    pub seat: Option<u32>,
    pub kinds: u8,
}

/// A seat's kinds, as `ObjectInSeat`'s letters `d`, `p`, `g` and `c` name
/// them (its parse, 0x82351A80). From the 360 code (0x82351978): a seat
/// may be a driver's and a gunner's at once (a tank's); a passenger's is
/// one that is none of the others.
pub const DRIVER: u8 = 1;
pub const PASSENGER: u8 = 2;
pub const GUNNER: u8 = 4;
pub const CARGO: u8 = 8;

/// What a seat message tells of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeatStep {
    /// Type 3: got in.
    In,
    /// Type 7: got out.
    Out,
    /// Type 0xB: moved from one seat of the vehicle to another.
    Over,
}

/// A seat message. From the 360 code (the bus 0x831C2498, posted through
/// 0x82174E58): its type, its rider (word 4), the seat entered (word 6) and
/// the seat left (word 7). Posted by 0x822A0958 as a rider gets in (word 7
/// is 0), by 0x822A2648 as one gets out (both words the seat left), and by
/// 0x822A7198 as one ends a move to another seat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeatMove {
    pub rider: u32,
    pub vehicle: u32,
    pub step: SeatStep,
    pub to: SeatSpot,
    pub from: SeatSpot,
}

impl SeatMove {
    /// The seat an `ObjectInSeat` with these seat and move letters
    /// ([`seat_letters`], [`move_letters`]) hears this of, if it does.
    /// From the 360 code (test 0x82351C90): the moves must name this type,
    /// in for `e`, out for `x`, over for `i` or `o`. Then `x` and `o` look
    /// at the seat left and `e` and `i` at the seat entered; either may
    /// match, and the last one looked at is passed on.
    fn heard(&self, seats: u8, moves: u8) -> Option<SeatSpot> {
        let told = match self.step {
            SeatStep::In => 1,
            SeatStep::Out => 2,
            SeatStep::Over => 4 | 8,
        };
        if moves & told == 0 {
            return None;
        }
        let mut heard = false;
        let mut spot = SeatSpot::default();
        for (looks, at) in [(2 | 8, self.from), (1 | 4, self.to)] {
            if moves & looks != 0 {
                spot = at;
                heard |= at.kinds & seats != 0;
            }
        }
        heard.then_some(spot)
    }
}

/// `ObjectInSeat`'s seat letters as [`DRIVER`] and the rest. From the 360
/// code (0x82351A80): every letter of the word counts, in either case, so
/// `"pg"` is a passenger's or a gunner's; `a` is any, and letters that name
/// nothing are passed over (`"Driver"` is `d`).
fn seat_letters(word: &str) -> u8 {
    letters(
        word,
        &[('d', DRIVER), ('p', PASSENGER), ('g', GUNNER), ('c', CARGO)],
    )
}

/// Its move letters, read the same way: `e` in 1, `x` out 2, `i` over to
/// the seat 4, `o` over from it 8. So `"enter"` is `e`, and `"exit"` is
/// `e`, `x` and `i`: such an event hears getting in too, as on the 360.
fn move_letters(word: &str) -> u8 {
    letters(word, &[('e', 1), ('x', 2), ('i', 4), ('o', 8)])
}

fn letters(word: &str, bits: &[(char, u8)]) -> u8 {
    word.chars().fold(0, |all, c| {
        let c = c.to_ascii_lowercase();
        let bit = bits.iter().find(|b| b.0 == c).map_or(0, |b| b.1);
        all | if c == 'a' { 0xf } else { bit }
    })
}

impl Message {
    /// The channel this is told on.
    fn channel(&self) -> u8 {
        match self {
            Self::Hurt(_) => 0,
            Self::Removed(_) => 1,
            Self::Died(_) => 2,
            Self::Seat(_) => 4,
            Self::GameState(..) | Self::Controls(..) => 5,
            Self::Context(_) => 6,
            Self::Winch { .. } => 9,
            Self::Clip(..) => 11,
            Self::ActionDone(_) => 13,
            Self::State(_) => 14,
            Self::Physics(..) => 15,
            Self::Weapon(_) => 17,
        }
    }
}

/// The messages posted and not yet told, by channel: one queue each, as
/// the 360's.
#[derive(Debug, Default)]
pub struct Queues(std::collections::BTreeMap<u8, Vec<Message>>);

impl Queues {
    /// Puts `message` at its queue's end; dropped when the queue is full.
    pub fn post(&mut self, message: Message) {
        let channel = message.channel();
        let holds = QUEUED.iter().find(|q| q.0 == channel).map_or(0, |q| q.1);
        let queue = self.0.entry(channel).or_default();
        if queue.len() < holds {
            queue.push(message);
        }
    }

    /// Takes the oldest `most` waiting on `channel`.
    pub fn take(&mut self, channel: u8, most: usize) -> Vec<Message> {
        self.0
            .get_mut(&channel)
            .map_or_else(Vec::new, |q| q.drain(..most.min(q.len())).collect())
    }
}

/// The channels whose messages are queued here, with how many each queue
/// holds and how many the frame's update reads off it at a time.
///
/// From the 360 code. The sizes are each post function's own comparison;
/// what comes while its queue is full is dropped: damage (0x82155680),
/// removals (0x82256200), deaths (0x82232558), seats (0x82174E58), game
/// and player states (0x8221F3E8), context actions (0x82436DD8), winches
/// (0x82198D20), clip events (0x824102A0, called with the queue by
/// 0x8240F0E0 and 0x8280F398), finished actions (0x821752B8), human states
/// (0x824238D0), physics events (0x82161C80), weapons (0x82287110). The
/// batches are 0x8234A7D0's: every event hears one before any hears the
/// next.
const QUEUED: [(u8, usize, usize); 12] = [
    (0, 1024, 32),
    (1, 16384, 256),
    (2, 1024, 170),
    (4, 100, 56),
    (5, 20, 170),
    (6, 10, 256),
    (9, 10, 170),
    (11, 256, 170),
    (13, 1024, 170),
    (14, 1024, 85),
    (15, 32, 170),
    (17, 1024, 128),
];

/// Something a character did with a weapon: the character,
/// what (`"Equip"`, `"Stow"`, `"Drop"`: the three the scripts wait for),
/// the weapon.
pub type WeaponChange = (u32, String, u32);

/// A character's state change: character, from, to.
pub type StateChange = (u32, String, String);

/// Whether a state (`KnockedDown.Idle`) matches a `HumanStateTransition`
/// pattern: `*` any, `KnockedDown.*` any of that stance, else the same
/// (case aside).
pub fn state_matches(pattern: &str, state: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    match pattern.strip_suffix(".*") {
        Some(stance) => state
            .split('.')
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case(stance)),
        None => pattern.eq_ignore_ascii_case(state),
    }
}

/// What a `Button` event passes when `button` is pressed: the pad that
/// pressed it, the button's name, and "press".
///
/// From the 360 code (arguments slot 0x823576f8): the pad number first,
/// then a name for six of the nine buttons parse 0x82357328 knows, then
/// the mode ("press", "held" or "release"). "lsleft" and "lsright" pass no
/// name. "rtrigger" passes "rtrigger" and then "lbutton" as well: its jump
/// table entry runs on into the "lbutton" one. Only presses are seen here,
/// and the one local player's pad is taken as 0 (inferred).
fn button_args(button: &str) -> (Vec<Value>, Vec<&'static str>) {
    let names: &[&'static str] = match button.to_ascii_lowercase().as_str() {
        "action" => &["action"],
        "selection" => &["selection"],
        "cancel" => &["cancel"],
        "lbutton" => &["lbutton"],
        "rtrigger" => &["rtrigger", "lbutton"],
        "start" => &["start"],
        "select" => &["select"],
        _ => &[],
    };
    let mut words = names.to_vec();
    words.push("press");
    (vec![Value::Number(0.0)], words)
}

/// The 360's event kinds, by `Event.<Kind>` index, with each one's
/// channel (from the 360 code: the table at 0x82B76898, 12 bytes an entry:
/// name, factory, channel). There is no `TimerAbsolute` or `ObjectDamage`.
pub const KINDS: [(&str, u8); 44] = [
    ("ObjectHealth", 7),
    ("ObjectHealthLessThan", 0),
    ("ObjectDeath", 2),
    ("ObjectDelete", 1),
    ("ObjectProximity", 7),
    ("Boundary", 7),
    ("ObjectInSeat", 4),
    ("ObjectWinched", 9),
    ("ObjectTowed", 10),
    ("ObjectHibernation", 7),
    ("ObjectIsReady", 7),
    ("ObjectIsGrounded", 7),
    ("ObjectPhysicsEvent", 15),
    ("ObjectIsVisible", 7),
    // Every update, in the mission's scripts too: the support manager's
    // recruit cooldowns count with it (`SupportTimer`, which takes
    // `GuiGameTimer`, there being one), and a soldier delivery's crew is
    // free for the next call 12 s after she calls it.
    ("GuiUpdate", 7),
    ("GuiAmmoUpdate", 7),
    ("GuiMinimapUpdate", 7),
    ("GuiHealthUpdate", 7),
    ("GuiVehicleHealthUpdate", 7),
    ("GuiReticleUpdate", 7),
    ("GuiPauseStateChange", 5),
    ("GuiAnimateUpdate", 7),
    ("GuiWeaponEquippedUpdate", 7),
    ("GuiSupportMenuEnter", 5),
    ("GuiSeatMenuEnter", 5),
    ("GuiGameStateChange", 5),
    ("GuiPlayerReceiveDamage", 0),
    ("GuiVehicleNameUpdate", 4),
    ("GuiVehicleDisguiseUpdate", 7),
    ("GuiGameTimer", 7),
    ("TimerRelative", 7),
    ("GameStateChange", 5),
    ("Player", 5),
    ("ContextAction", 6),
    ("AirstrikeDeliveryReady", 8),
    ("AnimationEvent", 11),
    ("HumanStateTransition", 14),
    ("Minigame", 7),
    ("HumanActionComplete", 13),
    ("Button", 7),
    ("Movie", 7),
    ("HumanAnimationNearlyCompleted", 7),
    ("ScriptEvent", 16),
    ("WeaponEvent", 17),
];

/// The channels in the order the frame's update goes through them (from
/// the 360 code: 0x8234A7D0): the message buses, then the posts (16),
/// then the polled kinds (7). Channel 3 has no kind.
pub const CHANNEL_ORDER: [u8; 17] = [0, 1, 2, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14, 15, 17, 16, 7];

/// The polled channel and the posts' channel.
pub const POLLED: u8 = 7;
pub const POSTS: u8 = 16;

/// How many `Event.Post`s the queue holds till the next update (from the
/// 360 code: 0x823584F8); later ones are dropped.
pub const POST_CAP: usize = 60;

/// The index `Event.<name>` is, if the 360 has such a kind.
pub fn kind_index(name: &str) -> Option<usize> {
    KINDS.iter().position(|(n, _)| *n == name)
}

/// The channel of the kind named `name`.
pub fn channel_of(name: &str) -> Option<u8> {
    KINDS.iter().find(|(n, _)| *n == name).map(|&(_, c)| c)
}

/// The name of kind `index`.
fn kind_name(index: usize) -> Option<&'static str> {
    KINDS.get(index).map(|&(n, _)| n)
}

#[derive(Debug)]
struct Pending {
    /// Channel << 16 | serial, as the 360's ids.
    id: u32,
    /// The order it was made in: the newest goes first in its channel.
    seq: u64,
    kind: String,
    persistent: bool,
    /// Made with `Create`'s last argument true: it survives a level load
    /// ([`Events::drop_unkept`]).
    keep: bool,
    /// For persistent timers: when it last fired, on the game clock and
    /// on the real one.
    last: f64,
    last_real: f64,
    /// For conditions: whether it held at the last check, so persistent
    /// events fire as it starts to hold, not every frame.
    held: bool,
    /// For conditions on each of several objects: those it held for.
    held_by: BTreeSet<u32>,
    /// When it was made.
    made: f64,
    /// For minigames: how many of the player's presses it has read (none
    /// before its first check: it reads those made since it was), and
    /// the button it counted last.
    read: Option<usize>,
    memo: Option<u32>,
    /// When it last sent a tapping update ([`crate::hijack::MinigameCheck`]).
    updated: Option<f64>,
    /// Its parameters name `ANY_CHARACTER` or `ALL_CHARACTERS`, which
    /// stand for her at each check ([`with_wildcards`]). Read once as it
    /// is made: the 360 parses an event's parameters at `Create` (each
    /// kind's parse function, such as 0x82352728), so changes a script
    /// makes to the table afterwards don't reach it.
    wild: bool,
    /// The parameters as read once at `Create`, for the kinds checked
    /// here without the scripts' table ([`Parsed`]).
    parsed: Option<Parsed>,
    /// Used up or deleted during an update, which lets go of it at its end
    /// (the 360's flag 0x20).
    gone: bool,
    /// The scripts' state, to make tables to pass.
    lua: LuaHandle,
}

/// An event's parameters read once as it is made, as the 360's parse
/// functions read them into the event at `Create`: checking it then
/// reads none of the scripts' values. Only `ObjectHibernation`, some
/// 2000 of which wait at once in a contract (object scripts each wait for
/// their object to wake or sleep), all checked every frame.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Parsed {
    /// `{ object, mode }`: holds while the object is awake (`awake`) or
    /// hibernating (see the kind's check in [`check`]).
    Hibernation { object: u32, awake: bool },
}

impl Parsed {
    /// Kind `kind`'s parameters `params`, where checking them needs none
    /// of the scripts' values; none for any other kind, or for a wildcard
    /// subject (it stands for her at each check).
    fn of(kind: &str, params: &Table) -> Option<Self> {
        match kind {
            "ObjectHibernation" => {
                let v: Value = params.raw_get(1).ok()?;
                if is_wildcard(&v) {
                    return None;
                }
                Some(Self::Hibernation {
                    object: as_id(&v)?,
                    awake: text(params, 2).is_some_and(|t| t.starts_with('a')),
                })
            }
            _ => None,
        }
    }

    fn holds(self, world: &dyn World) -> bool {
        match self {
            Self::Hibernation { object, awake } => world.is_awake(object) == awake,
        }
    }
}

/// A pending event's values of the scripts': its parameters, its callback
/// and the callback's data. They are kept in a table of the scripts'
/// ([`Store::kept`]) by the event's id and read out for a check, not held
/// from here: each value held from Rust takes a slot of mlua's reference
/// stack, which is about 8000 deep, and three for each pending event ran
/// it out ("out of auxiliary stack space") with some 80 script-run layers
/// in at once.
#[derive(Debug)]
struct Live {
    params: Table,
    callback: Value,
    data: Option<Table>,
}

impl Live {
    /// Event id's values, kept in kept.
    fn of(kept: &Table, id: u32) -> Option<Self> {
        let entry: Table = kept.raw_get(id).ok()?;
        Some(Self {
            params: entry.raw_get(1).ok()?,
            callback: entry.raw_get(2).ok()?,
            data: entry.raw_get(3).ok()?,
        })
    }
}

/// The scripts' state, weakly (the state holds the events).
struct LuaHandle(mlua::WeakLua);

impl std::fmt::Debug for LuaHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LuaHandle")
    }
}

#[derive(Debug, Default)]
struct Store {
    /// The last serial given (the 360's 16-bit counter at manager+0xD8).
    serial: u16,
    /// Events made so far, for their order.
    made: u64,
    pending: Vec<Pending>,
    /// The pending events' values, by id ([`Live`]): a table of the
    /// scripts' state, made as the library is installed.
    kept: Option<Table>,
    /// `Event.Post` calls not yet delivered: name and data.
    posted: Vec<(String, Value)>,
    /// The names whose `Event.Post`s are copied out too
    /// ([`Events::relay`]), and the copies not yet taken.
    relay: BTreeSet<String>,
    relayed: Vec<(String, Value)>,
    /// Events deleted since the last update began: their ids are not
    /// given again before the next.
    deleted: BTreeSet<u32>,
    /// While the message channels' callbacks run: the frame's game and
    /// real seconds. The polled channel is still to come, so an event a
    /// callback makes there is tested this same frame and counts its time
    /// (0x8234A7D0, 0x82355480).
    before_polled: Option<(f64, f64)>,
    /// With `M2_STUB_ARGS`: events made and deleted, for diagnostics.
    trace: Vec<String>,
    /// Game time, seconds.
    now: f64,
    /// The game is paused: `GuiGameTimer` passes 0 ([`Events::set_game_paused`]).
    paused: bool,
    /// Real time, seconds: the clock `TimerRelative`'s with `realTime`
    /// true count.
    real_now: f64,
    /// The Lua state, for the strings minigames answer with.
    lua: LuaRef,
    /// Kinds pending events were made of that [`check`] doesn't know
    /// (they never fire), each once; and those not yet taken for the log.
    unhandled: BTreeSet<String>,
    fresh_unhandled: Vec<String>,
}

#[derive(Default)]
struct LuaRef(Option<mlua::WeakLua>);

impl std::fmt::Debug for LuaRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LuaRef")
    }
}

impl Store {
    /// A new event's id: its channel << 16 | the next serial, which skips
    /// 0 and any id still in use (from the 360 code: 0x8234A610).
    fn new_id(&mut self, channel: u8) -> u32 {
        loop {
            self.serial = self.serial.wrapping_add(1);
            if self.serial == 0 {
                continue;
            }
            let id = u32::from(channel) << 16 | u32::from(self.serial);
            if !self.pending.iter().any(|p| p.id == id) && !self.deleted.contains(&id) {
                return id;
            }
        }
    }

    /// A pending event's values, read out of the scripts' table.
    fn live(&self, p: &Pending) -> Option<Live> {
        Live::of(self.kept.as_ref()?, p.id)
    }

    /// Lets go of the values of events no longer pending.
    fn forget(&self, ids: &[u32]) {
        if let Some(kept) = &self.kept {
            for &id in ids {
                let _ = kept.raw_set(id, Value::Nil);
            }
        }
    }
}

/// The pending events, shared with the `Event` library.
#[derive(Debug, Clone, Default)]
pub struct Events {
    store: Rc<RefCell<Store>>,
}

/// A callback that fired and failed.
#[derive(Debug)]
pub struct EventError {
    pub kind: String,
    pub error: mlua::Error,
}

impl Events {
    /// Installs the `Event` library: the kind constants and `Create`,
    /// `CreatePersistent`, `Delete` and `Post`.
    pub fn install(&self, lua: &Lua) -> mlua::Result<()> {
        {
            let mut s = self.store.borrow_mut();
            s.lua = LuaRef(Some(lua.weak()));
            s.kept = Some(lua.create_table()?);
        }
        let event = lua.create_table()?;
        // `Event.<Kind>` is the kind's index (from the 360 code: the
        // table at 0x82B76898).
        for (i, (kind, _)) in KINDS.iter().enumerate() {
            event.set(*kind, i)?;
        }
        for (name, persistent) in [("Create", false), ("CreatePersistent", true)] {
            let store = Rc::clone(&self.store);
            event.set(
                name,
                safe_function(lua, move |lua, args| {
                    let nil = || Ok(MultiValue::from_vec(vec![Value::Nil]));
                    let mut args = args.into_iter();
                    // From the 360 code (0x823582A0): the kind must be a
                    // number. Invented: one past the table makes nothing.
                    let kind = match args.next() {
                        Some(Value::Integer(i)) => usize::try_from(i).ok().map(kind_name),
                        Some(Value::Number(n)) if n.fract() == 0.0 && n >= 0.0 => {
                            Some(kind_name(n as usize))
                        }
                        other => {
                            return Err(mlua::Error::runtime(format!(
                                "Event.{name}: kind must be a number, not {other:?}"
                            )));
                        }
                    };
                    let Some(Some(kind)) = kind else {
                        return nil();
                    };
                    let kind = kind.to_owned();
                    // A kind's parse failing makes nothing: Create answers
                    // nil (from the 360 code: 0x8234A610). The port's
                    // parse is only that the parameters are a table.
                    let Some(Value::Table(params)) = args.next() else {
                        return nil();
                    };
                    let callback = args.next().unwrap_or(Value::Nil);
                    let data = match args.next() {
                        Some(Value::Table(t)) => Some(t),
                        _ => None,
                    };
                    // The last argument, as a boolean (flag 0x40): kept
                    // through a level load.
                    let keep =
                        !matches!(args.next(), None | Some(Value::Nil | Value::Boolean(false)));
                    let mut s = store.borrow_mut();
                    let id = s.new_id(channel_of(&kind).unwrap_or(0xFF));
                    s.made += 1;
                    let seq = s.made;
                    let (step, real_step) = s.before_polled.unwrap_or_default();
                    let (now, real_now) = (s.now - step, s.real_now - real_step);
                    if crate::script::stub_args() && !kind.starts_with("Gui") {
                        let shown: Vec<String> = params
                            .clone()
                            .sequence_values::<Value>()
                            .filter_map(Result::ok)
                            .map(|v| crate::script::show_arg(&v))
                            .collect();
                        s.trace
                            .push(format!("{name} {id} {kind}{{{}}}", shown.join(", ")));
                    }
                    let wild = has_wildcard(&params);
                    let parsed = Parsed::of(&kind, &params);
                    if let Some(kept) = &s.kept {
                        let entry = lua.create_table_with_capacity(3, 0)?;
                        entry.raw_set(1, params)?;
                        entry.raw_set(2, callback)?;
                        entry.raw_set(3, data)?;
                        kept.raw_set(id, entry)?;
                    }
                    s.pending.push(Pending {
                        id,
                        seq,
                        kind,
                        persistent,
                        keep,
                        last: now,
                        last_real: real_now,
                        held: false,
                        held_by: BTreeSet::new(),
                        made: now,
                        read: None,
                        memo: None,
                        updated: None,
                        wild,
                        parsed,
                        gone: false,
                        lua: LuaHandle(lua.weak()),
                    });
                    Ok(MultiValue::from_vec(vec![Value::Number(f64::from(id))]))
                })?,
            )?;
        }
        let store = Rc::clone(&self.store);
        event.set(
            "Delete",
            safe_function(lua, move |_, args| {
                if let Some(id) = args.front().and_then(as_id) {
                    let mut s = store.borrow_mut();
                    if crate::script::stub_args() {
                        let gone = s
                            .pending
                            .iter()
                            .find(|p| p.id == id)
                            .map(|p| p.kind.clone());
                        s.trace.push(format!(
                            "Delete {id} ({})",
                            gone.as_deref().unwrap_or("none")
                        ));
                    }
                    // From the 360 code (0x823583d8): it answers whether
                    // there was such an event to delete.
                    let found = s.pending.iter().any(|p| p.id == id && !p.gone);
                    s.deleted.insert(id);
                    s.pending.retain(|p| p.id != id);
                    s.forget(&[id]);
                    return Ok(MultiValue::from_vec(vec![Value::Boolean(found)]));
                }
                Ok(MultiValue::from_vec(vec![Value::Boolean(false)]))
            })?,
        )?;
        let store = Rc::clone(&self.store);
        event.set(
            "Post",
            safe_function(lua, move |_, args| {
                let mut args = args.into_iter();
                if let Some(Value::String(name)) = args.next() {
                    let data = args.next();
                    let has_data = data.is_some();
                    let data = data.unwrap_or(Value::Nil);
                    let name = name.to_string_lossy();
                    let mut s = store.borrow_mut();
                    // The queue holds 60 till the next update; later
                    // posts are dropped (from the 360 code: 0x823584F8).
                    if s.posted.len() < POST_CAP {
                        if s.relay.contains(&name) {
                            s.relayed.push((name.clone(), data.clone()));
                        }
                        s.posted.push((name, data));
                    }
                    // From the 360 code (0x82358470): true once it has a
                    // name and something to send with it, else false.
                    return Ok(MultiValue::from_vec(vec![Value::Boolean(has_data)]));
                }
                Ok(MultiValue::from_vec(vec![Value::Boolean(false)]))
            })?,
        )?;
        // `Event.__m2_fire(kind, ...)`: the engine's own events (the GUI's
        // `GuiHealthUpdate` and the like): calls the callbacks of pending
        // events of that kind with their data then the arguments (one-shot
        // events are used up). Returns how many ran.
        let store = Rc::clone(&self.store);
        event.set(
            "__m2_fire",
            safe_function(lua, move |_, args| {
                let mut args = args.into_iter();
                let Some(Value::String(kind)) = args.next() else {
                    return Ok(MultiValue::from_vec(vec![Value::Integer(0)]));
                };
                let kind = kind.to_string_lossy();
                let extra: Vec<Value> = args.collect();
                let hits: Vec<(Value, Option<Table>)> = {
                    let mut s = store.borrow_mut();
                    // Newest first, as in each channel.
                    let hits = s
                        .pending
                        .iter()
                        .rev()
                        .filter(|p| p.kind == kind && !p.gone)
                        .filter_map(|p| s.live(p))
                        .map(|h| (h.callback, h.data))
                        .collect();
                    let gone: Vec<u32> = s
                        .pending
                        .iter()
                        .filter(|p| !p.persistent && p.kind == kind)
                        .map(|p| p.id)
                        .collect();
                    s.pending.retain(|p| p.persistent || p.kind != kind);
                    s.forget(&gone);
                    hits
                };
                let mut ran = 0;
                for (callback, data) in hits {
                    if let Value::Function(f) = callback {
                        call(&f, data.as_ref(), extra.clone())?;
                        ran += 1;
                    }
                }
                Ok(MultiValue::from_vec(vec![Value::Integer(ran)]))
            })?,
        )?;
        // Any other name is nil, as on the 360: the screen's other events
        // are its own tables ([`crate::gui_runtime::fire`]).
        lua.globals().set("Event", event)?;
        Ok(())
    }

    /// The game time the events keep: it stands while the world waits for
    /// streaming, so it falls behind the mission's own clock. What an event
    /// compares with when it was made or last checked is timed by this.
    pub fn now(&self) -> f64 {
        self.store.borrow().now
    }

    /// The minigames waiting on the player's pad, for the prompt.
    pub fn minigames(&self) -> Vec<crate::hijack::Minigame> {
        let s = self.store.borrow();
        s.pending
            .iter()
            .filter(|p| p.kind == "Minigame")
            .filter_map(|p| crate::hijack::Minigame::of(&s.live(p)?.params, s.now - p.made))
            .collect()
    }

    /// Events made and deleted since the last call (with `M2_STUB_ARGS`).
    pub fn take_trace(&self) -> Vec<String> {
        std::mem::take(&mut self.store.borrow_mut().trace)
    }

    /// Kinds of pending events no check knows, first met since the last
    /// call: each is reported once, so the kinds still missing show in
    /// the log (an `ObjectIsVisible` that never fired was PmcCon001's
    /// soft lock at the villa).
    pub fn take_unhandled(&self) -> Vec<String> {
        std::mem::take(&mut self.store.borrow_mut().fresh_unhandled)
    }

    /// The objects pending `ObjectIsVisible` events wait to see, for the
    /// game to look whether something solid stands between each and the
    /// camera.
    pub fn sight_watched(&self, world: &dyn World) -> Vec<u32> {
        let _memo = LabelMemo::start();
        let s = self.store.borrow();
        let mut out: Vec<u32> = s
            .pending
            .iter()
            .filter(|p| p.kind == "ObjectIsVisible")
            .filter_map(|p| s.live(p))
            .flat_map(|h| objects(&h.params, 1, world))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The objects pending `ObjectDeath` events wait to die (PmcCon018's
    /// spawned vehicles and barrels, each adding to its points when it
    /// does), for the autoplay to know what the scripts score.
    pub fn deaths_watched(&self, world: &dyn World) -> Vec<u32> {
        let _memo = LabelMemo::start();
        let s = self.store.borrow();
        let mut out: Vec<u32> = s
            .pending
            .iter()
            .filter(|p| p.kind == "ObjectDeath")
            .filter_map(|p| s.live(p))
            .flat_map(|h| objects(&h.params, 1, world))
            .filter(|&g| !world.died(g))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The regions pending `Boundary` events wait for something to leave
    /// (mode `"exit"`: PmcCon034's `PMCCon034OutOfBounds`, which cancels
    /// the contract), for the autoplay to keep her within.
    pub fn exits_watched(&self, world: &dyn World) -> Vec<u32> {
        self.boundaries_watched(world, "exit")
    }

    /// The regions pending `Boundary` events wait for something to come
    /// into (mode `"enter"`): once she has left a region watched on
    /// "exit", PmcCon018's scripts wait on "enter" instead while their
    /// out-of-bounds timer runs (10 s, then the contract is cancelled).
    pub fn entries_watched(&self, world: &dyn World) -> Vec<u32> {
        self.boundaries_watched(world, "enter")
    }

    fn boundaries_watched(&self, world: &dyn World, mode: &str) -> Vec<u32> {
        let _memo = LabelMemo::start();
        let s = self.store.borrow();
        let mut out: Vec<u32> = s
            .pending
            .iter()
            .filter(|p| p.kind == "Boundary")
            .filter_map(|p| s.live(p))
            .filter(|h| text(&h.params, 3).as_deref() == Some(mode))
            .filter_map(|h| boundary_of(&h.params, world))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// How many events are pending.
    pub fn len(&self) -> usize {
        self.store.borrow().pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Pending events by kind, for diagnostics.
    pub fn kinds(&self) -> Vec<String> {
        self.store
            .borrow()
            .pending
            .iter()
            .map(|p| p.kind.clone())
            .collect()
    }

    /// Pending events with their parameters, for diagnostics:
    /// `ObjectHealth{1, "<", 100}`.
    pub fn describe(&self) -> Vec<String> {
        let s = self.store.borrow();
        s.pending
            .iter()
            .map(|p| {
                let params: Vec<String> = s
                    .live(p)
                    .into_iter()
                    .flat_map(|h| h.params.sequence_values::<Value>().collect::<Vec<_>>())
                    .filter_map(Result::ok)
                    .map(|v| crate::script::show_arg(&v))
                    .collect();
                format!("{}{{{}}}", p.kind, params.join(", "))
            })
            .collect()
    }

    /// The names pending `ScriptEvent` events wait to be posted.
    pub fn awaited(&self) -> Vec<String> {
        let s = self.store.borrow();
        s.pending
            .iter()
            .filter(|p| p.kind == "ScriptEvent")
            .filter_map(|p| s.live(p)?.params.raw_get::<String>(1).ok())
            .collect()
    }

    /// Posts `name` with no data, as `Event.Post(name)` does: the engine's
    /// own posts (the satellite's view, say). It is delivered at the next
    /// update.
    pub fn post(&self, name: &str) {
        self.post_data(name, Value::Nil);
    }

    /// Posts `name` with `data`, as `Event.Post(name, data)` does.
    /// It shares the scripts' queue and its cap of [`POST_CAP`]
    /// (inferred).
    pub fn post_data(&self, name: &str, data: Value) {
        let mut s = self.store.borrow_mut();
        if s.posted.len() < POST_CAP {
            s.posted.push((name.to_owned(), data));
        }
    }

    /// A level load: deletes every event made without `Create`'s last
    /// argument true (from the 360 code: 0x82212468 calls 0x8230A5A8
    /// before the scripts' `LoadLevel`). Returns how many went.
    pub fn drop_unkept(&self) -> usize {
        let mut s = self.store.borrow_mut();
        let gone: Vec<u32> = s.pending.iter().filter(|p| !p.keep).map(|p| p.id).collect();
        s.pending.retain(|p| p.keep);
        s.deleted.extend(gone.iter().copied());
        s.forget(&gone);
        gone.len()
    }

    /// Deletes the events of a hijack by `hijacker`: those whose callback
    /// is given the script's own table for it, with its `_hijacker`.
    pub(crate) fn drop_hijack(&self, hijacker: u32) {
        let mut s = self.store.borrow_mut();
        let its = |p: &Pending| {
            let of = s.live(p)?.data?.raw_get::<Table>(1).ok()?;
            as_guid(&of.raw_get("_hijacker").ok()?)
        };
        let gone: Vec<u32> = (s.pending.iter())
            .filter(|p| its(p) == Some(hijacker))
            .map(|p| p.id)
            .collect();
        s.pending.retain(|p| !gone.contains(&p.id));
        s.deleted.extend(gone.iter().copied());
        s.forget(&gone);
    }

    /// Copies the scripts' own `Event.Post`s of `names` out as well, for
    /// another script state to hear ([`Events::take_relayed`]): the game
    /// runs its interface's scripts and its contracts in one state, so
    /// what `MrxGuiPda` posts the contracts hear.
    pub fn relay(&self, names: &[&str]) {
        self.store.borrow_mut().relay = names.iter().map(|n| (*n).to_owned()).collect();
    }

    /// The scripts' posts of the [`Events::relay`] names since the last
    /// call, oldest first.
    pub fn take_relayed(&self) -> Vec<(String, Value)> {
        std::mem::take(&mut self.store.borrow_mut().relayed)
    }

    /// Whether the game is paused: from the 360 code, `GuiGameTimer`
    /// passes the game's frame time (0x83133EF0), which is 0 while paused,
    /// where `GuiUpdate` and `GuiAnimateUpdate` pass the real one.
    pub fn set_game_paused(&self, paused: bool) {
        self.store.borrow_mut().paused = paused;
    }

    /// Advances game time by `dt` seconds and runs the callbacks of every
    /// event whose condition holds. Returns the callbacks that failed.
    /// Real time passes as game time does.
    pub fn update(&self, dt: f64, world: &dyn World) -> Vec<EventError> {
        self.dispatch(dt, dt, &Still(world))
    }

    /// [`Events::update`] for a world the scripts also change: it is
    /// borrowed only while a condition is checked, so callbacks can move,
    /// spawn and kill.
    pub fn update_shared<W: World>(&self, dt: f64, world: &RefCell<W>) -> Vec<EventError> {
        self.update_shared_clocks(dt, dt, world)
    }

    /// [`Events::update_shared`] with the game clock (`dt`: scaled, and 0
    /// while paused) and the real one (`real_dt`) apart, as the 360's
    /// frame clock keeps them (+0x1C and +0x20 of `*0x8313418C`).
    pub fn update_shared_clocks<W: World>(
        &self,
        dt: f64,
        real_dt: f64,
        world: &RefCell<W>,
    ) -> Vec<EventError> {
        self.dispatch(dt, real_dt, world)
    }

    /// The frame's update, as the 360's (0x8234A7D0): channel by channel
    /// in [`CHANNEL_ORDER`], the newest event first in each, every event
    /// checked as its turn comes and its callback run at once. So what a
    /// callback makes or posts for a channel still to come is heard this
    /// same frame, and what it deletes is not.
    ///
    /// A new event goes at the head of its channel's list, which the walk
    /// has passed: on the channel being walked it waits for that channel's
    /// next batch of messages, if one is left or posted meanwhile, else
    /// for the next frame. One made on an earlier channel, or on the
    /// polled one by a polled callback, waits for the next frame.
    fn dispatch(&self, dt: f64, real_dt: f64, world: &dyn Source) -> Vec<EventError> {
        let mut errors = Vec::new();
        // Each channel's events, oldest first, by their place in the
        // making; and those made from here on.
        let mut waiting: Vec<Vec<u64>> = vec![Vec::new(); CHANNELS];
        let fresh = {
            let mut s = self.store.borrow_mut();
            s.now += dt;
            s.real_now += real_dt;
            s.before_polled = Some((dt, real_dt));
            s.deleted.clear();
            for p in &s.pending {
                if let Some(list) = waiting.get_mut(p.channel()) {
                    list.push(p.seq);
                }
            }
            s.made
        };
        for channel in CHANNEL_ORDER {
            let list = &waiting[usize::from(channel)];
            let walk = |told: &Told| self.walk(channel, (list, fresh), told, world);
            if channel == POSTS {
                loop {
                    let posts = std::mem::take(&mut self.store.borrow_mut().posted);
                    if posts.is_empty() {
                        break;
                    }
                    errors.extend(walk(&Told::Posts(posts)));
                }
            } else if let Some(&(_, _, most)) = QUEUED.iter().find(|q| q.0 == channel) {
                loop {
                    let messages = world.take(channel, most);
                    if messages.is_empty() {
                        break;
                    }
                    errors.extend(walk(&Told::Messages(messages)));
                }
            } else {
                if channel == POLLED {
                    self.store.borrow_mut().before_polled = None;
                }
                errors.extend(walk(&Told::Messages(Vec::new())));
            }
        }
        let mut s = self.store.borrow_mut();
        let gone: Vec<u32> = s.pending.iter().filter(|p| p.gone).map(|p| p.id).collect();
        if !gone.is_empty() {
            s.pending.retain(|p| !p.gone);
            s.forget(&gone);
        }
        errors
    }

    /// One pass over `channel`'s events, newest first: those `waiting`
    /// (their places in the making, oldest first) and those made since.
    fn walk(
        &self,
        channel: u8,
        (waiting, fresh): (&[u64], u64),
        told: &Told,
        world: &dyn Source,
    ) -> Vec<EventError> {
        let mut errors = Vec::new();
        let made: Vec<u64> = {
            let s = self.store.borrow();
            let first = s.pending.partition_point(|p| p.seq <= fresh);
            s.pending[first..]
                .iter()
                .filter(|p| p.channel() == usize::from(channel))
                .map(|p| p.seq)
                .collect()
        };
        if waiting.is_empty() && made.is_empty() {
            return errors;
        }
        // Kept for the whole pass: an object a callback labels or spawns
        // is found by its label from the next channel on.
        let memo = LabelMemo::start();
        let mut lap = Lap::default();
        let mut at = usize::MAX;
        for &seq in made.iter().rev().chain(waiting.iter().rev()) {
            let mut hit = None;
            match told {
                // A post's filter is a script function and may call the
                // game: nothing is borrowed while it runs.
                Told::Posts(posts) => hit = self.hear_post(seq, posts, &mut errors),
                Told::Messages(messages) => world.look(&mut |w| {
                    let s = &mut *self.store.borrow_mut();
                    if let Some(i) = s.place(seq, at) {
                        at = i;
                        hit = s.test(i, messages, w, &mut lap);
                    }
                }),
            }
            if let Some(hit) = hit {
                lap.stop();
                memo.aside(|| errors.extend(self.run(seq, hit)));
            }
        }
        lap.stop();
        errors
    }

    /// The post a `ScriptEvent` hears, if any: the first of its name its
    /// filter, if it has one, says yes to.
    fn hear_post(
        &self,
        seq: u64,
        posts: &[(String, Value)],
        errors: &mut Vec<EventError>,
    ) -> Option<Hit> {
        let (kind, once, params) = {
            let s = self.store.borrow();
            let p = &s.pending[s.place(seq, usize::MAX)?];
            (p.kind.clone(), !p.persistent, s.live(p)?.params)
        };
        let name = params.raw_get::<String>(1).ok()?;
        let filter = params.raw_get::<Option<Function>>(2).ok().flatten();
        for (_, data) in posts.iter().filter(|(n, _)| *n == name) {
            let wanted = match filter.as_ref().map(|f| f.call::<Value>(data.clone())) {
                None => true,
                Some(Ok(v)) => !matches!(v, Value::Nil | Value::Boolean(false)),
                Some(Err(error)) => {
                    errors.push(EventError {
                        kind: format!("ScriptEvent {name} filter"),
                        error,
                    });
                    false
                }
            };
            if wanted {
                return Some(Hit {
                    kind,
                    fires: vec![vec![data.clone()]],
                    done: once,
                });
            }
        }
        None
    }

    /// Runs an event's callback for each of its fires, while the event is
    /// still there (a callback may delete it: OilCon002's transit, the trip
    /// cancelled at the teleport, whose arrival check then ran on the
    /// cleaned-up objective). One that is done is let go after, as on the
    /// 360 (0x8234B6B0).
    fn run(&self, seq: u64, hit: Hit) -> Vec<EventError> {
        let mut errors = Vec::new();
        for extra in hit.fires {
            let (id, live) = {
                let s = self.store.borrow();
                let Some(i) = s.place(seq, usize::MAX) else {
                    break;
                };
                (s.pending[i].id, s.live(&s.pending[i]))
            };
            let Some(Live {
                callback: Value::Function(f),
                data,
                params,
            }) = live
            else {
                break;
            };
            let kind = &hit.kind;
            let what = format!("Event.{kind} #{id} on {}", params_text(&params));
            let before = FIRING.with(|c| c.replace(Some(what)));
            let result = call(&f, data.as_ref(), extra);
            FIRING.with(|c| c.replace(before));
            if let Err(error) = result {
                errors.push(EventError {
                    kind: kind.clone(),
                    error,
                });
            }
        }
        if hit.done {
            let mut s = self.store.borrow_mut();
            if let Some(i) = s.place(seq, usize::MAX) {
                s.pending[i].gone = true;
            }
        }
        errors
    }
}

/// How many channels there are (0 to 17).
const CHANNELS: usize = 18;

/// Where [`Events::dispatch`] finds the world: lent for the whole update,
/// or shared with the scripts and borrowed for one look at a time.
trait Source {
    fn look(&self, see: &mut dyn FnMut(&dyn World));
    fn take(&self, channel: u8, most: usize) -> Vec<Message>;
}

struct Still<'a>(&'a dyn World);

impl Source for Still<'_> {
    fn look(&self, see: &mut dyn FnMut(&dyn World)) {
        see(self.0);
    }
    fn take(&self, _: u8, _: usize) -> Vec<Message> {
        Vec::new()
    }
}

impl<W: World> Source for RefCell<W> {
    fn look(&self, see: &mut dyn FnMut(&dyn World)) {
        see(&*self.borrow());
    }
    fn take(&self, channel: u8, most: usize) -> Vec<Message> {
        self.borrow_mut().take_messages(channel, most)
    }
}

/// What one pass over a channel tells its events.
enum Told {
    Messages(Vec<Message>),
    /// `Event.Post`s: name and data.
    Posts(Vec<(String, Value)>),
}

/// An event that fires: the values each call of its callback gets after
/// the event's own data, and whether it is then done with.
struct Hit {
    kind: String,
    fires: Vec<Vec<Value>>,
    done: bool,
}

/// Times each kind's checks apart ([`crate::tick_phases`]), without the
/// callbacks.
#[derive(Default)]
struct Lap(Option<(std::time::Instant, &'static str)>);

impl Lap {
    fn kind(&mut self, kind: &str) {
        let now = std::time::Instant::now();
        if let Some((since, k)) = self.0 {
            crate::tick_phases::add(k, now - since);
        }
        self.0 = KINDS.iter().find(|k| k.0 == kind).map(|k| (now, k.0));
    }
    fn stop(&mut self) {
        if let Some((since, k)) = self.0.take() {
            crate::tick_phases::add(k, since.elapsed());
        }
    }
}

impl Pending {
    /// Its channel, the id's upper half.
    fn channel(&self) -> usize {
        (self.id >> 16) as usize
    }
}

impl Store {
    /// Where in `pending` the event made `seq`th is, unless it is gone.
    /// `near`: where the one looked for before was, the next older one
    /// being just before it.
    fn place(&self, seq: u64, near: usize) -> Option<usize> {
        let guess = near.wrapping_sub(1);
        let i = if self.pending.get(guess).is_some_and(|p| p.seq == seq) {
            guess
        } else {
            self.pending.binary_search_by_key(&seq, |p| p.seq).ok()?
        };
        (!self.pending[i].gone).then_some(i)
    }

    /// Checks pending event `i` against `messages` and the world: what it
    /// fires, if it does.
    fn test(
        &mut self,
        i: usize,
        messages: &[Message],
        world: &dyn World,
        lap: &mut Lap,
    ) -> Option<Hit> {
        let (now, real_now, paused) = (self.now, self.real_now, self.paused);
        let script = self.lua.0.as_ref().and_then(mlua::WeakLua::try_upgrade);
        let p = &mut self.pending[i];
        lap.kind(&p.kind);
        // Read at `Create`: checked as the general path below checks a
        // condition (`Check::Holds` with nothing to pass), without reading
        // the scripts' table.
        if let Some(parsed) = p.parsed {
            let holds = parsed.holds(world);
            let rising = holds && !p.held;
            p.held = holds;
            if rising {
                p.last = now;
            }
            return rising.then(|| Hit {
                kind: p.kind.clone(),
                fires: vec![Vec::new()],
                done: !p.persistent,
            });
        }
        // An event whose values are gone can't be checked or run.
        let Some(mut h) = self.kept.as_ref().and_then(|k| Live::of(k, p.id)) else {
            p.gone = true;
            return None;
        };
        // The wildcard characters stand for her ([`with_wildcards`]).
        if p.wild {
            with_wildcards(&mut h, p, world);
        }
        let mut done = !p.persistent;
        let fires = match check(p, &h, (now, real_now, paused), messages, world) {
            Check::Fire(extra) => Some(vec![extra]),
            // From the 360 code (0x8234A7D0): each message of the
            // channel's queue is tested against the event in turn.
            // A match runs the callback (0x8234B6B0); a persistent
            // event goes on to the next message, any other is done.
            Check::Told(mut each) => {
                if !p.persistent {
                    each.truncate(1);
                }
                (!each.is_empty()).then_some(each)
            }
            Check::FireWords(mut extra, words) => {
                let lua = script.as_ref();
                extra.extend(
                    words
                        .iter()
                        .filter_map(|w| lua?.create_string(w).ok().map(Value::String)),
                );
                Some(vec![extra])
            }
            // Fires as the condition starts to hold.
            Check::Holds(holds, extra) => {
                let rising = holds && !p.held;
                p.held = holds;
                rising.then_some(vec![extra])
            }
            Check::Health(holds, health, comparison) => {
                let rising = holds && !p.held;
                p.held = holds;
                let lua = script.as_ref();
                let text = lua.and_then(|l| l.create_string(comparison).ok());
                rising.then(|| {
                    let mut extra = vec![Value::Number(health)];
                    extra.extend(text.map(Value::String));
                    vec![extra]
                })
            }
            // Each with whether it was an attach, which goes after the
            // guids as a word.
            Check::Winches(each) => {
                let lua = script.as_ref();
                let mut each: Vec<Vec<Value>> = each
                    .into_iter()
                    .map(|(mut extra, attached)| {
                        let word = if attached { "attach" } else { "detach" };
                        extra.push(
                            lua.and_then(|l| l.create_string(word).ok())
                                .map_or(Value::Nil, Value::String),
                        );
                        extra
                    })
                    .collect();
                if !p.persistent {
                    each.truncate(1);
                }
                (!each.is_empty()).then_some(each)
            }
            Check::Seats(mut each) => {
                let lua = script.as_ref();
                let word = |w: &str| {
                    lua.and_then(|l| l.create_string(w).ok())
                        .map_or(Value::Nil, Value::String)
                };
                if !p.persistent {
                    each.truncate(1);
                }
                let fires: Vec<Vec<Value>> = (each.iter())
                    .map(|(to, spot)| {
                        let kind = match spot.kinds {
                            k if k & DRIVER != 0 => "driver",
                            k if k & PASSENGER != 0 => "passenger",
                            k if k & GUNNER != 0 => "gunner",
                            _ => "cargo",
                        };
                        let step = match to.step {
                            SeatStep::In => "enter",
                            SeatStep::Out => "exit",
                            SeatStep::Over => "transfer",
                        };
                        vec![
                            guid_value(to.rider),
                            guid_value(to.vehicle),
                            word(kind),
                            spot.seat.map_or(Value::Nil, guid_value),
                            word(step),
                        ]
                    })
                    .collect();
                (!fires.is_empty()).then_some(fires)
            }
            // `held_by` keeps who was inside at the last check
            // (none before the first: one inside then enters).
            Check::Crossings(members) => {
                let lua = script.as_ref();
                let mut crossed = Vec::new();
                let mut inside = BTreeSet::new();
                for (g, holds, mut extra) in members {
                    if holds {
                        inside.insert(g);
                    }
                    if holds != p.held_by.contains(&g)
                        && let Some(word) = lua.and_then(|l| {
                            l.create_string(if holds { "enter" } else { "exit" }).ok()
                        })
                    {
                        extra.push(Value::String(word));
                        crossed.push(extra);
                    }
                }
                p.held_by = inside;
                if !p.persistent {
                    crossed.truncate(1);
                }
                (!crossed.is_empty()).then_some(crossed)
            }
            // Never fires; its kind is reported once.
            Check::Unhandled => {
                if self.unhandled.insert(p.kind.clone()) {
                    self.fresh_unhandled.push(p.kind.clone());
                }
                None
            }
            Check::Minigame(m) => {
                p.read = Some(m.read);
                p.memo = m.last;
                p.updated = m.updated;
                let lua = script.as_ref();
                done = m.done;
                if done && m.fires.is_empty() {
                    p.gone = true;
                }
                let fires: Vec<Vec<Value>> = m
                    .fires
                    .into_iter()
                    .filter_map(|(status, value)| {
                        let text = lua?.create_string(status).ok()?;
                        let mut extra = vec![Value::String(text)];
                        extra.extend(value.map(Value::Number));
                        Some(extra)
                    })
                    .collect();
                (!fires.is_empty()).then_some(fires)
            }
        }?;
        if p.persistent && p.kind != "Minigame" {
            // A repeating timer keeps what it overran by (from the 360
            // code: 0x823554d0 takes the delay off the time counted,
            // 0x82355480 counts on from there), so it keeps its rate
            // whatever the frame length.
            match (p.kind.as_str(), number(&h.params, 1)) {
                ("TimerRelative", Some(delay)) if real_time(&h.params) => p.last_real += delay,
                ("TimerRelative", Some(delay)) => p.last += delay,
                _ => p.last = now,
            }
        }
        Some(Hit {
            kind: p.kind.clone(),
            fires,
            done,
        })
    }
}

thread_local! {
    /// The event whose callback is running, named with its parameters,
    /// for the log (who cancelled a contract from a callback).
    static FIRING: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The event whose callback is running now, as the log names it:
/// `Event.<kind> #<id> on {key=value, ...}`.
pub fn firing() -> Option<String> {
    FIRING.with(|c| c.borrow().clone())
}

/// An event's parameters as the log shows them: its numbers in hex, as
/// guids are written elsewhere, the first eight pairs.
fn params_text(params: &Table) -> String {
    let show = |v: &Value| match v {
        Value::Integer(n) => format!("{n:#x}"),
        Value::Number(n) if n.fract() == 0.0 && n.abs() < 4.3e9 => format!("{:#x}", *n as i64),
        Value::Number(n) => format!("{n}"),
        Value::String(s) => format!("{:?}", s.to_string_lossy()),
        Value::Boolean(b) => b.to_string(),
        Value::Table(_) => "{..}".into(),
        Value::Nil => "nil".into(),
        _ => "?".into(),
    };
    let pairs: Vec<String> = params
        .clone()
        .pairs::<Value, Value>()
        .filter_map(Result::ok)
        .take(8)
        .map(|(k, v)| match k {
            Value::Integer(i) => format!("{i}={}", show(&v)),
            Value::String(k) => format!("{}={}", k.to_string_lossy(), show(&v)),
            k => format!("{}={}", show(&k), show(&v)),
        })
        .collect();
    format!("{{{}}}", pairs.join(", "))
}

/// `Player.GetAnyCharacter()`'s answer: the wildcard for any player's
/// character (0x8233e8c8).
pub const ANY_CHARACTER: u32 = 0xf000_0000;
/// `Player.GetAllCharacters()`'s answer: the wildcard for every player's
/// character (0x8233e928).
pub const ALL_CHARACTERS: u32 = 0xf000_0001;

/// Puts the player's character in the place of the wildcard characters in
/// a pending event's parameters, for one check; returns the scripts' own
/// table to put back. None when there are none.
///
/// From the 360 code: an event subject of `ANY_CHARACTER` holds when the
/// condition holds for any active player's character; `ALL_CHARACTERS`
/// only when it holds for every one (a bit per player, 0x82359f80). With
/// one player both are her. Other natives handed a wildcard find no object
/// in it, as on the 360.
fn with_wildcards(h: &mut Live, p: &Pending, world: &dyn World) {
    let wild = is_wildcard;
    let values: Vec<(Value, Value)> = h
        .params
        .pairs::<Value, Value>()
        .filter_map(Result::ok)
        .collect();
    if !values.iter().any(|(_, v)| wild(v)) {
        return;
    }
    let Some(lua) = p.lua.0.try_upgrade() else {
        return;
    };
    let her = world.player().map_or(Value::Nil, guid_value);
    let Ok(copy) = lua.create_table() else {
        return;
    };
    for (k, v) in values {
        let v = if wild(&v) { her.clone() } else { v };
        if copy.raw_set(k, v).is_err() {
            return;
        }
    }
    h.params = copy;
}
/// `ANY_CHARACTER` or `ALL_CHARACTERS` as the scripts pass them.
fn is_wildcard(v: &Value) -> bool {
    matches!(as_guid(v), Some(ANY_CHARACTER | ALL_CHARACTERS))
        && matches!(v, Value::LightUserData(_))
}

/// Whether any of an event's parameters is a wildcard ([`is_wildcard`]).
fn has_wildcard(params: &Table) -> bool {
    params
        .pairs::<Value, Value>()
        .filter_map(Result::ok)
        .any(|(_, v)| is_wildcard(&v))
}

/// A guid as scripts see it: userdata, as in the game (scripts check
/// `type(target) == "userdata"`). Light userdata compares by value, so the
/// same guid is equal to itself and works as a table key.
pub fn guid_value(guid: u32) -> Value {
    Value::LightUserData(mlua::LightUserData(guid as usize as *mut std::ffi::c_void))
}

/// The guid a script value names: guid userdata, or a number (scripts and
/// tests write some guids as numbers).
pub fn as_guid(v: &Value) -> Option<u32> {
    match v {
        Value::LightUserData(p) => u32::try_from(p.0 as usize).ok(),
        Value::Integer(i) => u32::try_from(*i).ok(),
        Value::Number(n) if *n >= 0.0 => Some(*n as u32),
        _ => None,
    }
}

fn as_id(v: &Value) -> Option<u32> {
    as_guid(v)
}

/// A number parameter, a numeric string too (`paratrooper`'s
/// `ObjectHealth{ self, "<", "100" }`).
///
/// From the 360 code: the natives' number reader (0x823082B8) takes a
/// number as it is and anything else through Lua's conversion
/// (0x827DF1F0 / 0x827DF3C0 calling 0x827EB1F8, `luaV_tonumber`), which
/// reads a string holding a number; `ObjectHealth`'s setup (0x82351050)
/// reads its figure with it.
fn number(t: &Table, i: i64) -> Option<f64> {
    match t.raw_get::<Value>(i).ok()? {
        Value::Integer(n) => Some(n as f64),
        Value::Number(n) => Some(n),
        Value::String(s) => s.to_str().ok()?.trim().parse().ok(),
        _ => None,
    }
}

fn guid(t: &Table, i: i64) -> Option<u32> {
    as_id(&t.raw_get::<Value>(i).ok()?)
}

/// Whether an object with `labels` is of class `expr`: labels joined by
/// `&&`, each maybe negated with `!` (`"Tank && !APC"`), in any case.
pub(crate) fn class_matches(expr: &str, labels: &[u32]) -> bool {
    class_alternatives(expr)
        .iter()
        .any(|terms| terms.iter().all(|&(h, not)| labels.contains(&h) != not))
}

/// A class expression's alternatives, each as [`class_terms`] reads one:
/// `||` between them, at the top or in brackets (the friendly gates'
/// filter, `"Hero||(Allied&&Vehicle)"`: the hero, or an Allied
/// vehicle).
pub(crate) fn class_alternatives(expr: &str) -> Vec<Vec<(u32, bool)>> {
    expr.split("||")
        .map(|alt| class_terms(alt.trim().trim_start_matches('(').trim_end_matches(')')))
        .collect()
}

/// A class expression's labels as name hashes, each with whether it is
/// negated.
pub(crate) fn class_terms(expr: &str) -> Vec<(u32, bool)> {
    expr.split("&&")
        .map(|term| {
            let term = term.trim();
            match term.strip_prefix('!') {
                Some(not) => (m2_assets::name_hash(not.trim()), true),
                None => (m2_assets::name_hash(term), false),
            }
        })
        .collect()
}

/// Whether an `ObjectDeath`'s first parameter asks for civilians: a class
/// expression, or a filter's label, that names `Civ`.
fn watches_civilians(params: &Table) -> bool {
    let expr = match params.raw_get::<Value>(1) {
        Ok(Value::String(s)) => Some(s.to_string_lossy()),
        Ok(Value::Table(t)) => t
            .raw_get::<Option<mlua::String>>("label")
            .ok()
            .flatten()
            .map(|s| s.to_string_lossy()),
        _ => None,
    };
    let civ = (m2_assets::name_hash("Civ"), false);
    expr.is_some_and(|e| class_alternatives(&e).iter().any(|a| a.contains(&civ)))
}

/// Whether `callback` is the faction manager's: a function whose
/// environment holds `ResolveCivCasualty`. The host runs each module, and
/// so every function made in it, in the module's own table
/// (`Script_MakeModuleEnv`, `Script_RunModule`: script-modules.md).
fn is_faction_managers(callback: &Value) -> bool {
    let Value::Function(f) = callback else {
        return false;
    };
    f.environment()
        .and_then(|env| env.raw_get::<Value>("ResolveCivCasualty").ok())
        .is_some_and(|v| v.is_function())
}

enum Check {
    /// Fire now with these values after the callback's data.
    Fire(Vec<Value>),
    /// Fire now with these values and then these words as strings.
    FireWords(Vec<Value>, Vec<&'static str>),
    /// A condition: whether it holds, and the values to pass when it
    /// starts to.
    Holds(bool, Vec<Value>),
    /// ObjectHealth's condition: whether it holds, the health that made
    /// it, and the comparison as text, which it passes (both, no guid).
    Health(bool, f64, &'static str),
    /// The values to pass for each message that matches: fires for every
    /// one, or only for the first unless persistent.
    Told(Vec<Vec<Value>>),
    /// A minigame's answers, each a status and maybe a value; it stays
    /// (made with `Create` or not) until `done`.
    Minigame(crate::hijack::MinigameCheck),
    /// Whether each of several objects is inside a region, with the values
    /// to pass: fired as each goes in or out, the values then followed by
    /// `"enter"` or `"exit"`.
    Crossings(Vec<(u32, bool, Vec<Value>)>),
    /// `ObjectWinched`: for each message that matches, the guids to pass
    /// and whether it was an attach.
    Winches(Vec<(Vec<Value>, bool)>),
    /// `ObjectInSeat`: each message that matches, and the seat it was
    /// heard of.
    Seats(Vec<(SeatMove, SeatSpot)>),
    /// A kind no check knows: it never fires.
    Unhandled,
}

thread_local! {
    /// While the pending events are checked ([`LabelMemo`]): the label
    /// index, once a check has looked a label up.
    static LABELLED: RefCell<Option<Option<LabelIndex>>> = const { RefCell::new(None) };
    /// The last update's label index and the [`World::labels_generation`]
    /// it was read at, kept for the next while that stays.
    static KEPT: RefCell<Option<(u64, LabelIndex)>> = const { RefCell::new(None) };
}

/// Every object's labels, read once, and what each label looked up named:
/// a lookup went over every object and hashed each of its labels again
/// for each label term, and with a contract's layers in (76,000 objects,
/// 30,000 of them labelled, and a few hundred pending events) those
/// lookups took over half of play's time and stalled frames for seconds
/// (perf round 1).
#[derive(Debug, Default)]
struct LabelIndex {
    /// The labelled objects, each with where its labels are in `hashes`.
    objects: Vec<(u32, std::ops::Range<usize>)>,
    /// The labelled objects' labels as name hashes.
    hashes: Vec<u32>,
    /// The objects without labels.
    unlabelled: Vec<u32>,
    /// Where in `objects` the objects with each label are.
    by_label: HashMap<u32, Vec<usize>>,
    /// What each label expression named.
    found: HashMap<String, Vec<u32>>,
    /// The [`World::labels_generation`] it was read at, if known.
    generation: Option<u64>,
}

impl LabelIndex {
    /// The index of what `world` lists ([`World::visit_labels`]).
    fn of(world: &dyn World) -> Option<Self> {
        let mut index = Self::default();
        world
            .visit_labels(&mut |g, labels| index.add(g, labels))
            .then_some(index)
    }

    fn add(&mut self, guid: u32, labels: &mut dyn Iterator<Item = u32>) {
        let start = self.hashes.len();
        self.hashes.extend(labels);
        if self.hashes.len() == start {
            self.unlabelled.push(guid);
            return;
        }
        let i = self.objects.len();
        for &h in &self.hashes[start..] {
            let at = self.by_label.entry(h).or_default();
            if at.last() != Some(&i) {
                at.push(i);
            }
        }
        self.objects.push((guid, start..self.hashes.len()));
    }

    /// The objects `expr` names, as [`World::labelled`]: those matching
    /// any of its alternatives ([`class_alternatives`]), by guid; kept for
    /// the next ask.
    fn found(&mut self, expr: &str) -> &[u32] {
        if self.found.contains_key(expr) {
            return &self.found[expr];
        }
        let mut out = Vec::new();
        for terms in class_alternatives(expr) {
            let matches = |i: &usize| {
                let labels = &self.hashes[self.objects[*i].1.clone()];
                terms.iter().all(|&(h, not)| labels.contains(&h) != not)
            };
            match terms.iter().find(|t| !t.1) {
                // Only those with its first label can match ...
                Some((h, _)) => out.extend(
                    self.by_label
                        .get(h)
                        .into_iter()
                        .flatten()
                        .filter(|i| matches(i))
                        .map(|&i| self.objects[i].0),
                ),
                // ... and with none (all negated), any can, those without
                // labels too.
                None => {
                    out.extend(
                        (0..self.objects.len())
                            .filter(matches)
                            .map(|i| self.objects[i].0),
                    );
                    out.extend_from_slice(&self.unlabelled);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        self.found.entry(expr.to_owned()).or_insert(out)
    }
}

/// Keeps a [`LabelIndex`] while it lives. Only for while the world cannot
/// change but for [`LabelMemo::aside`].
/// One started while another lives leaves that one's index in place.
struct LabelMemo {
    outer: bool,
}

impl LabelMemo {
    fn start() -> Self {
        let inner = LABELLED.with_borrow(Option::is_some);
        if !inner {
            LABELLED.set(Some(None));
        }
        Self { outer: !inner }
    }

    /// Runs `f`, which may change the world, with nothing memoised; who
    /// rides what is then read afresh, the labels as first read.
    fn aside(&self, f: impl FnOnce()) {
        let labels = LABELLED.replace(None);
        f();
        LABELLED.set(labels);
    }
}

impl Drop for LabelMemo {
    fn drop(&mut self) {
        if !self.outer {
            return;
        }
        // An index read at a known generation is kept for the next update.
        if let Some(Some(index)) = LABELLED.take()
            && let Some(g) = index.generation
        {
            KEPT.set(Some((g, index)));
        }
    }
}

/// The objects with `label` ([`World::labelled`]), from the index while
/// a [`LabelMemo`] lives and the world lists its labels.
fn labelled(world: &dyn World, label: &str) -> Vec<u32> {
    with_labelled(world, label, <[u32]>::to_vec)
}

/// Whether any object has `label` ([`labelled`]), without listing them.
fn any_labelled(world: &dyn World, label: &str) -> bool {
    with_labelled(world, label, |found| !found.is_empty())
}

/// `answer` asked of the objects with `label` ([`labelled`]).
fn with_labelled<R>(world: &dyn World, label: &str, answer: impl FnOnce(&[u32]) -> R) -> R {
    LABELLED.with_borrow_mut(|memo| match memo {
        Some(index) => {
            if index.is_none() {
                let generation = world.labels_generation();
                let kept = KEPT.take().filter(|k| Some(k.0) == generation);
                *index = match kept {
                    Some((_, kept)) => Some(kept),
                    None => {
                        let read = std::time::Instant::now();
                        let index = LabelIndex::of(world).map(|mut i| {
                            i.generation = generation;
                            i
                        });
                        crate::tick_phases::add("events: label index read", read.elapsed());
                        index
                    }
                };
            }
            match index {
                Some(index) => answer(index.found(label)),
                None => answer(&world.labelled(label)),
            }
        }
        None => answer(&world.labelled(label)),
    })
}

/// The objects a parameter names: a guid, `"hero"` (the player), or a
/// label. Anything else (an object filter) names none yet.
fn objects(t: &Table, i: i64, world: &dyn World) -> Vec<u32> {
    match t.raw_get::<Value>(i) {
        Ok(Value::String(s)) => {
            let s = s.to_string_lossy();
            if s.eq_ignore_ascii_case("hero") {
                world.player().into_iter().collect()
            } else {
                let labelled = labelled(world, &s);
                if labelled.is_empty() {
                    world.named(&s).into_iter().collect()
                } else {
                    labelled
                }
            }
        }
        // An object filter (see `api`): its objects, the player when it
        // uses players, and objects with its label, less those excluded.
        // A plain list of objects (`Player.GetAllCharacters()`, which
        // `MrxTaskObjectiveEnterVehicle` waits on: PmcCon003's "Board the
        // Lucky Lady") is its objects.
        Ok(Value::Table(f)) => {
            let ids = |t: Table| -> Vec<u32> {
                t.sequence_values::<Value>()
                    .filter_map(|v| as_id(&v.ok()?))
                    .collect()
            };
            let mut out: Vec<u32> = match f.raw_get::<Option<Table>>("objs").ok().flatten() {
                Some(t) => ids(t),
                None => ids(f.clone()),
            };
            if f.raw_get::<bool>("players").unwrap_or(false) {
                out.extend(world.player());
            }
            if let Ok(Some(label)) = f.raw_get::<Option<String>>("label") {
                out.extend(labelled(world, &label));
            }
            if let Ok(Some(ex)) = f.raw_get::<Option<Table>>("ex") {
                let excluded: Vec<u32> = ex
                    .pairs::<Value, Value>()
                    .filter_map(|p| as_id(&p.ok()?.0))
                    .collect();
                out.retain(|g| !excluded.contains(g));
            }
            // A filter's player wildcards (`UsePlayers`, or the answers of
            // `Player.GetAnyCharacter`/`GetAllCharacters` added to it)
            // stand for the players' characters, as the 360's filter test
            // has them (0x82359F80): with one player, her.
            if out
                .iter()
                .any(|&g| matches!(g, ANY_CHARACTER | ALL_CHARACTERS))
            {
                out.retain(|&g| !matches!(g, ANY_CHARACTER | ALL_CHARACTERS));
                out.extend(world.player());
            }
            out.sort_unstable();
            out.dedup();
            out
        }
        Ok(v) => as_id(&v).into_iter().collect(),
        Err(_) => Vec::new(),
    }
}

/// Whether parameter `i` is no filter: not given, or 0, which lets
/// anything by (from the 360 code: a filter left out is 0, and 0 is not
/// tested, 0x82359860).
fn no_filter(t: &Table, i: i64) -> bool {
    match t.raw_get::<Value>(i) {
        Ok(Value::Nil) | Err(_) => true,
        Ok(v) => as_id(&v) == Some(0),
    }
}

/// Whether the filter in parameter `i` lets `guid` by: a guid, a label or
/// name, or an object filter (as [`objects`] reads them); 0 lets anything
/// by, and a filter that isn't there nothing. An object that isn't known
/// passes only 0.
///
/// A label (or class) is asked of `guid` alone, not by listing all it names
/// (ChiCon002's seat events grew from 1 to 5 ms a tick as its vehicles
/// piled up). A name is what the label names when no object has the label.
fn admits(t: &Table, i: i64, guid: Option<u32>, world: &dyn World) -> bool {
    let filter = t.raw_get::<Value>(i);
    if matches!(&filter, Ok(v) if as_id(v) == Some(0)) {
        return true;
    }
    let Some(g) = guid else {
        return false;
    };
    match &filter {
        Ok(Value::String(s)) if !s.to_string_lossy().eq_ignore_ascii_case("hero") => {
            let s = s.to_string_lossy();
            class_matches(&s, &world.labels(g))
                || (!any_labelled(world, &s) && world.named(&s) == Some(g))
        }
        _ => objects(t, i, world).contains(&g),
    }
}

/// A `Boundary` event's region (its second parameter): a guid or the
/// region's name.
fn boundary_of(t: &Table, world: &dyn World) -> Option<u32> {
    guid(t, 2).or_else(|| match t.raw_get::<Value>(2) {
        Ok(Value::String(s)) => world.named(&s.to_string_lossy()),
        _ => None,
    })
}

fn text(t: &Table, i: i64) -> Option<String> {
    match t.raw_get::<Value>(i).ok()? {
        Value::String(s) => Some(s.to_string_lossy().to_ascii_lowercase()),
        _ => None,
    }
}

/// `ObjectHealth`'s comparison text as (equal, less, more), as the 360 reads
/// it (0x8234c970): equal when either of the first two characters is `=`,
/// then less or more by the first. Anything else compares as nothing
/// (none here).
fn health_comparison(s: &str) -> Option<(bool, bool, bool)> {
    let b = s.as_bytes();
    let equal = b.first() == Some(&b'=') || b.get(1) == Some(&b'=');
    let less = b.first() == Some(&b'<');
    let more = b.first() == Some(&b'>');
    (equal || less || more).then_some((equal, less, more))
}

/// Checks `p` against the world and the `messages` its channel brought.
/// Readings of each kind's parameters come from the game's call sites.
fn check(
    p: &Pending,
    h: &Live,
    (now, real_now, paused): (f64, f64, bool),
    messages: &[Message],
    world: &dyn World,
) -> Check {
    let no = Check::Holds(false, Vec::new());
    let id = guid_value;
    match p.kind.as_str() {
        // { seconds, realTime }: that long after it was made (persistent:
        // every that long), on the game clock, or with `realTime` true on
        // the real one (from the 360 code: parse 0x82355408, test
        // 0x82355480).
        "TimerRelative" => {
            let (clock, last) = if real_time(&h.params) {
                (real_now, p.last_real)
            } else {
                (now, p.last)
            };
            match number(&h.params, 1) {
                Some(delay) if clock - last >= delay => Check::Fire(Vec::new()),
                _ => no,
            }
        }
        // { object }: as it dies; passes the object. A filter or label
        // names several, each firing as it dies (a Destroy objective
        // counts its targets this way). From the 360 code: told as a death
        // is posted (test 0x823516B8 matches the message's object), so
        // one dead before the event was made never fires it, and one
        // taken out of play alive is no death.
        // Up to two filters more: what it was hurt with, and who did it.
        // From the 360 code (parse 0x823515B0, test 0x823516B8): each is
        // tested only when given, against the message's words 1 and 2, and
        // the event passes all three words (0x82351758).
        // `MrxTaskObjectiveDestroy._TargetDestroyed(self, target, _,
        // killer)` checks the last against the players' characters for a
        // hero-only bounty. No script in vz.wad gives a second filter.
        //
        // The faction manager watches `"civ && human"` with the same
        // `ResolveCivCasualty` the engine calls for a casualty (0x822D9990),
        // so a labelled civilian she killed would be charged by both.
        // Whether the 360 charges twice is not traced. The port charges
        // once (its own rule): the faction manager's own watch hears of no
        // killer for one it was told of already. Any other does.
        "ObjectDeath" => {
            let manager = watches_civilians(&h.params) && is_faction_managers(&h.callback);
            let hits = messages.iter().filter_map(|m| match m {
                Message::Died(d)
                    if admits(&h.params, 1, Some(d.object), world)
                        && (no_filter(&h.params, 2) || admits(&h.params, 2, d.with, world))
                        && (no_filter(&h.params, 3) || admits(&h.params, 3, d.killer, world)) =>
                {
                    let mut pass = vec![id(d.object)];
                    if d.with.is_some() || d.killer.is_some() {
                        pass.push(d.with.map_or(Value::Nil, id));
                    }
                    let told = manager && world.casualty_told(d.object);
                    pass.extend(d.killer.filter(|_| !told).map(id));
                    Some(pass)
                }
                _ => None,
            });
            Check::Told(hits.collect())
        }
        // { object }: as it is taken out of the world (removed, faded out,
        // or gone with its layer): the support helicopter's pilot is free
        // again once his helicopter is (`MakeRecruitAvailable("Copter")`).
        // Passes nothing (from the 360 code: test 0x82355B70 compares the
        // message's object; its arguments slot is the empty 0x8225e998).
        "ObjectDelete" => {
            let Some(object) = guid(&h.params, 1) else {
                return no;
            };
            let hits = messages.iter().filter(|m| **m == Message::Removed(object));
            Check::Told(hits.map(|_| Vec::new()).collect())
        }
        // { object, health }: as the object is hurt and its health is then
        // below the figure (4 scripts: ChiCon001's VIP and the like wait
        // for half of `Object.GetHealth`). From the 360 code: parse
        // 0x82350e28 takes a guid and a number, test 0x82350ee8 compares
        // the object's health as each damage message comes (a health it
        // can't read counts as below), and nothing is passed (0x8225e998).
        "ObjectHealthLessThan" => {
            let (Some(g), Some(figure)) = (guid(&h.params, 1), number(&h.params, 2)) else {
                return no;
            };
            let below = world.health(g).is_none_or(|h| f64::from(h) < figure);
            let hits = messages.iter().filter(|m| below && **m == Message::Hurt(g));
            Check::Told(hits.map(|_| Vec::new()).collect())
        }
        // { a, b, op, metres, stopped, flat }: when some a is within
        // ("<", "<=") or beyond (">", ">=") the distance of some b,
        // checked whenever it is pending (scripts wanting repeats make a
        // "<" and a ">" in turn); flat measures across the ground only
        // (`stopped` isn't followed yet). a and b are guids, "hero",
        // labels or filters. Passes the a's that hold in one list,
        // whatever a was. From the 360 code: 0x82353ED0 packs all the
        // test pushed into a table (0x82309A70, which makes the answers
        // of `Pg.GetAllGuidsByName` and the like too). OilCon021's man
        // faces `tNear[1]`, from `Player.GetAnyCharacter()`.
        "ObjectProximity" => {
            let r = number(&h.params, 4).unwrap_or(0.0);
            let beyond = text(&h.params, 3).is_some_and(|op| op.starts_with('>'));
            let flat = matches!(h.params.raw_get::<Value>(6), Ok(Value::Boolean(true)));
            let (aa, bb) = (objects(&h.params, 1, world), objects(&h.params, 2, world));
            let holds = |a: u32| {
                let Some(pa) = world.position(a) else {
                    return false;
                };
                bb.iter()
                    // A gate need only hear her come, not go.
                    .filter(|&&b| beyond || !world.unheard_at_gate(a, b))
                    .filter_map(|&b| world.position(b))
                    .any(|pb| {
                        let d2: f32 = [0, 1, 2]
                            .into_iter()
                            .filter(|&i| !(flat && i == 1))
                            .map(|i| (pa[i] - pb[i]).powi(2))
                            .sum();
                        (f64::from(d2) <= r * r) != beyond
                    })
            };
            let near: Vec<u32> = aa.into_iter().filter(|&a| holds(a)).collect();
            if near.is_empty() {
                return no;
            }
            let list = p
                .lua
                .0
                .try_upgrade()
                .and_then(|lua| lua.create_sequence_from(near.iter().map(|&g| id(g))).ok());
            match list {
                Some(t) => Check::Holds(true, vec![Value::Table(t)]),
                None => no,
            }
        }
        // { rider, vehicle, seats, moves }: rider and vehicle are filters
        // (a guid, 0 for any, "hero", a label or a class expression such
        // as "Tank && !APC", a name, an object filter); seats and moves
        // are letters ([`seat_letters`], [`move_letters`]). From the 360
        // code (parse 0x82351A80, test 0x82351C90): [`SeatMove::heard`].
        // Passes the rider, the vehicle, the seat's kind ("driver",
        // "passenger", "gunner" or "cargo", the first that holds), the
        // seat, and "enter", "exit" or "transfer" (0x82351EA0): hero.lua's
        // `EnterPassengerCallback` reads all of them but the last.
        //
        // Not here: the 360 tells one who waits for `e` while the rider is
        // still climbing in only once they have sat down (type 0x11), and
        // an event for any move ("a") also hears climbs begun and refused.
        // Riders here take their seats at once.
        "ObjectInSeat" => {
            let letters = |i, read: fn(&str) -> u8| text(&h.params, i).map_or(0, |w| read(&w));
            let seats = letters(3, seat_letters);
            let moves = letters(4, move_letters);
            let hits = messages.iter().filter_map(|m| match m {
                Message::Seat(to) => to
                    .heard(seats, moves)
                    .filter(|_| {
                        (no_filter(&h.params, 2) || admits(&h.params, 2, Some(to.vehicle), world))
                            && admits(&h.params, 1, Some(to.rider), world)
                    })
                    .map(|spot| (*to, spot)),
                _ => None,
            });
            Check::Seats(hits.collect())
        }
        // { player, "Human" or "Vehicle", "Enter" or "Exit" }: as the
        // player takes control of her character on foot (or of a vehicle),
        // or gives it up. The one call site (`MrxUtil._TeleportHeroes`)
        // takes her out of her vehicle and waits for "Human", "Enter"
        // before it moves her. Passes nothing of its own.
        // From the 360 code (test 0x823557D8): told as the change is
        // posted, so it never fires for what she already controls.
        "Player" => {
            let Some(what) = text(&h.params, 2) else {
                return no;
            };
            let enter = text(&h.params, 3).as_deref() != Some("exit");
            let hits = messages.iter().filter(
                |m| matches!(m, Message::Controls(w, into) if *w == what && *into == enter),
            );
            Check::Told(hits.map(|_| Vec::new()).collect())
        }
        // { object, want = true } (0x82354CB0; test 0x82354AA0): when the
        // object's being on the ground is `want`; passes both.
        "ObjectIsGrounded" => {
            let want = !matches!(h.params.raw_get::<Value>(2), Ok(Value::Boolean(false)));
            for o in objects(&h.params, 1, world) {
                if world.grounded(o) == want {
                    return Check::Holds(true, vec![id(o), Value::Boolean(want)]);
                }
            }
            no
        }
        // { state, "enter" or "exit" }: as the game enters or leaves a
        // state. Passes nothing (from the 360 code: parse 0x823555a8,
        // test 0x82355628, and the empty arguments slot 0x8225e998; the
        // scripts' callbacks take only their data).
        "GameStateChange" => {
            let Some(state) = text(&h.params, 1) else {
                return no;
            };
            let enter = text(&h.params, 2).as_deref() != Some("exit");
            let hits = messages.iter().filter(|m| {
                matches!(m, Message::GameState(s, into)
                    if s.eq_ignore_ascii_case(&state) && *into == enter)
            });
            Check::Told(hits.map(|_| Vec::new()).collect())
        }
        // { object, boundary, "enter" or "exit" }.
        "Boundary" => {
            let boundary = boundary_of(&h.params, world);
            let mode = text(&h.params, 3);
            // `"any"`: both ways, the callback told which (the faction
            // zones' trespass watch).
            if let (Some(b), Some("any")) = (boundary, mode.as_deref()) {
                return Check::Crossings(
                    objects(&h.params, 1, world)
                        .into_iter()
                        .filter_map(|o| Some((o, world.inside(o, b)?, vec![id(o), id(b)])))
                        .collect(),
                );
            }
            let (Some(b), exit) = (boundary, mode.as_deref() == Some("exit")) else {
                return no;
            };
            // The callback is also told the direction it waited on, after
            // the boundary, as the "any" path above does. From samples: the
            // shipped scripts read the direction as the callback's argument
            // after the boundary (`WifVzAtmosphere.CrossedBoundary`
            // concatenates it). The 360's argument order is not yet traced.
            let direction = h.params.raw_get::<Value>(3).unwrap_or(Value::Nil);
            for o in objects(&h.params, 1, world) {
                if let Some(inside) = world.inside(o, b)
                    && inside != exit
                {
                    return Check::Holds(true, vec![id(o), id(b), direction]);
                }
            }
            no
        }
        // { object, name }: as the engine reports that physics event of the
        // object (MecCon001 and the mechanic's garage wait for theirs:
        // `{ garage, "gateFullyClosed" }` after `Object.CloseGate`, and
        // `"gateStuck"`); passes the object and the name (inferred: no
        // callback reads either).
        "ObjectPhysicsEvent" => {
            let (Some(object), Some(name)) = (guid(&h.params, 1), text(&h.params, 2)) else {
                return no;
            };
            let hits = messages.iter().filter(
                |m| matches!(m, Message::Physics(g, what) if *g == object && *what == name),
            );
            let word = h.params.raw_get::<Value>(2).unwrap_or(Value::Nil);
            Check::Told(hits.map(|_| vec![id(object), word.clone()]).collect())
        }
        // { cargo, carrier, mode }: as the cargo is hooked onto a winch or
        // let go from one. From the 360 code (parse 0x823520b8, test
        // 0x82352190, arguments 0x82352218):
        // - The mode is read by its first letters: not "a" is detach (2),
        //   "an..." is any (3), any other "a..." is attach (1).
        // - Each occurrence is { carrier, cargo, 1 attach or 2 detach }; it
        //   holds when the cargo filter takes the cargo, the carrier filter
        //   (0: any) takes the carrier, and the mode has its bit.
        // - It passes the cargo, the carrier, and "attach" or "detach".
        "ObjectWinched" => {
            let Some(cargo) = guid(&h.params, 1) else {
                return no;
            };
            let carrier = guid(&h.params, 2).unwrap_or(0);
            let mode = match text(&h.params, 3) {
                Some(m) => {
                    let mut c = m.chars().map(|c| c.to_ascii_lowercase());
                    match (c.next(), c.next()) {
                        (Some('a'), Some('n')) => 3,
                        (Some('a'), _) => 1,
                        _ => 2,
                    }
                }
                None => return no,
            };
            let hits = messages.iter().filter_map(|m| match *m {
                Message::Winch {
                    carrier: c,
                    cargo: g,
                    attached,
                } => {
                    let bit = if attached { 1 } else { 2 };
                    (g == cargo && (carrier == 0 || carrier == c) && mode & bit != 0)
                        .then(|| (vec![id(g), id(c)], attached))
                }
                _ => None,
            });
            Check::Winches(hits.collect())
        }
        // { object, "<" or ">", health }: while its health is below (or
        // above) the figure; passes the object. The hero's survival
        // script watches for drops below her current health this way.
        // From the 360 code (the kind's parse 0x82351050, test 0x823512a8,
        // arguments 0x82351420): `{ object, comparison, value }`, or with
        // four `{ object, part, comparison, value }` (a part's name hash,
        // `"*"` for any of its parts). The comparison is read as `=`
        // (either character), then `<` or `>` (0x8234c970): `<`, `<=`,
        // `>`, `>=` or `=`. The callback gets the health that made it hold
        // and the comparison as text, after its data; no guid.
        //
        // Here objects have no parts: `"*"` takes the object's health
        // (inferred), a named part never holds (the 360 answers false for
        // a part the object lacks).
        "ObjectHealth" => {
            let four = h.params.raw_len() >= 4;
            let (at, part) = if four {
                (3, text(&h.params, 2))
            } else {
                (2, None)
            };
            let (Some(comparison), Some(figure)) = (text(&h.params, at), number(&h.params, at + 1))
            else {
                return no;
            };
            if part.is_some_and(|s| s != "*") {
                return Check::Health(false, 0.0, "=");
            }
            let Some((equal, less, more)) = health_comparison(&comparison) else {
                return no;
            };
            let shown = match (less, more, equal) {
                (true, _, true) => "<=",
                (true, _, false) => "<",
                (_, true, true) => ">=",
                (_, true, false) => ">",
                _ => "=",
            };
            for o in objects(&h.params, 1, world) {
                if let Some(h) = world.health(o).map(f64::from) {
                    let holds =
                        (equal && h == figure) || (less && h < figure) || (more && h > figure);
                    if holds {
                        return Check::Health(true, h, shown);
                    }
                }
            }
            Check::Health(false, 0.0, shown)
        }
        // { character (or filter), from, to }: as one of them goes from a
        // state matching `from` to one matching `to` ([`state_matches`]:
        // the verify objective's `{ target, "*", "KnockedDown.Idle" }`),
        // after the event was made. Passes the character.
        "HumanStateTransition" => {
            let (Some(from), Some(to)) = (text(&h.params, 2), text(&h.params, 3)) else {
                return no;
            };
            let who = objects(&h.params, 1, world);
            let hits = messages.iter().filter_map(|m| match m {
                Message::State((g, a, b)) => {
                    (who.contains(g) && state_matches(&from, a) && state_matches(&to, b))
                        .then(|| vec![id(*g)])
                }
                _ => None,
            });
            Check::Told(hits.collect())
        }
        // { holder (or filter), what, weapon (or filter) }: as one of the
        // holders does `what` with a weapon, after the event was made
        // (`MrxStatsManager` times her favourite weapon by her `"Equip"`,
        // `"Stow"` and `"Drop"`). From the 360 code (the event's reader
        // 82358000, its test 823580F8 and what it passes 82358190): the
        // holder and what are needed; `"Any"` is anything done; the
        // weapon may be left out, for any weapon; it passes the holder
        // and the weapon.
        "WeaponEvent" => {
            let Some(what) = text(&h.params, 2) else {
                return no;
            };
            let holders = objects(&h.params, 1, world);
            if holders.is_empty() {
                return no;
            }
            let weapons = objects(&h.params, 3, world);
            let hits = messages.iter().filter_map(|m| match m {
                Message::Weapon((who, did, weapon)) => (holders.contains(who)
                    && (what.eq_ignore_ascii_case("Any") || what.eq_ignore_ascii_case(did))
                    && (weapons.is_empty() || weapons.contains(weapon)))
                .then(|| vec![id(*who), id(*weapon)]),
                _ => None,
            });
            Check::Told(hits.collect())
        }
        // { character }: when the action `Human.SetState` gave it has
        // played to its end.
        "HumanActionComplete" => {
            let Some(who) = guid(&h.params, 1) else {
                return no;
            };
            let hits = messages.iter().filter(|m| **m == Message::ActionDone(who));
            Check::Told(hits.map(|_| Vec::new()).collect())
        }
        // { player, seconds, mode, button, ... }: see `crate::hijack`.
        // { player, button, "press", ... }: when the player presses the
        // named button (`"selection"`: the fanfare's skip), after the
        // event was made (persistent: after it last fired).
        // { 0, object }: as the player takes the context action offered
        // beside the object (`Pg.AddContextAction`: the HQ's exits, a
        // starter's talk). Passes who took it and the object: the wardrobe's
        // callback (`WifPmcInterior._SelectOutfit(who)`, made with no data)
        // opens only for the primary character, and the verify objective's
        // `_TargetActioned(self, who, target)` turns her to the target.
        // { _, object or filter }: the player took its context action (an
        // object filter: on any of its objects, as the action objectives'
        // `{ 0, _uTgtObjFilter }`, a prisoner to release).
        "ContextAction" => {
            let targets = objects(&h.params, 2, world);
            let taken = messages.iter().filter_map(|m| match m {
                Message::Context(g) if targets.contains(g) => {
                    Some(world.player().map(id).into_iter().chain([id(*g)]).collect())
                }
                _ => None,
            });
            Check::Told(taken.collect())
        }
        // { who, event }: as a clip the scripts played on `who` by name
        // (`Human.PlayRawAnimation`) meets the named event; who 0 is
        // anyone. The HQ briefings' frames wait on `{ 0, "CinematicStart"
        // }` to fade in and `{ actor, "CinematicEnd" }` to go on, events
        // 252 of their 258 clips carry (from samples).
        "AnimationEvent" => match text(&h.params, 2) {
            Some(event) => {
                let who = guid(&h.params, 1).filter(|&g| g != 0);
                let met = messages.iter().filter_map(|m| match m {
                    Message::Clip(g, e) => (who.is_none_or(|w| w == *g)
                        && e.eq_ignore_ascii_case(&event))
                    .then(Vec::new),
                    _ => None,
                });
                Check::Told(met.collect())
            }
            None => no,
        },
        "Button" => match text(&h.params, 2) {
            Some(button) => {
                let pressed = world
                    .button_presses()
                    .iter()
                    .any(|(t, b)| *b == button && *t >= p.last && (*t > p.last || !p.persistent));
                if pressed {
                    let (pad, words) = button_args(&button);
                    Check::FireWords(pad, words)
                } else {
                    no
                }
            }
            None => no,
        },
        "Minigame" => Check::Minigame(crate::hijack::check_minigame(
            &h.params, p.made, now, p.read, p.memo, p.updated, world,
        )),
        // { object, "awake" or "hibernated" }: while it is simulated near
        // the player (or hibernates away from her); passes the object.
        // The scripts write "hibernated" (25 calls in vz.wad: PmcCon001's
        // gate opener waits for its front door to sleep, then to wake
        // again); "hibernate" reads the same. Anything else is awake.
        // `ObjectIsReady` (10 scripts: the wardrobe's `{ who, "awake", 0 }`
        // after dressing her, the HQ waiting for a player, props'
        // destroyed states) takes the same parameters and is read the
        // same: ready as awake is inferred, the engine's own test is not
        // seen.
        // { character, seconds }: once the raw clip she was last given has
        // that little left (the briefings' named spiel clips: `WifHq`'s
        // cheap cinematic waits on it with 0.1 before the next line; from
        // the scripts). Passes the character.
        "HumanAnimationNearlyCompleted" => match guid(&h.params, 1) {
            Some(g) => {
                let margin = h.params.raw_get::<f64>(2).unwrap_or(0.1) as f32;
                // Passes nothing (from the 360 code: parse 0x82356228, test
                // 0x823562a0, and the empty arguments slot 0x8225e998).
                match world.raw_clip_left(g) {
                    Some(left) if left <= margin => Check::Holds(true, Vec::new()),
                    _ => no,
                }
            }
            None => no,
        },
        // { object, mode, [level] }: while the object is awake (a mode
        // starting with "a") or hibernating (any other mode, or none).
        // From the 360 code: parse 0x82352728 reads only the first letter,
        // so the HQ manager's `{ hq, "s" }` (wait for a destroyed HQ to
        // hibernate before reviving it) waits for hibernation, as do
        // "hibernated" and a missing mode. Its arguments slot (0x8225e998)
        // passes nothing. The optional level (a streaming detail the
        // object must have reached) isn't modelled.
        "ObjectHibernation" => match guid(&h.params, 1) {
            Some(g) => {
                let want_awake = text(&h.params, 2).is_some_and(|t| t.starts_with('a'));
                Check::Holds(world.is_awake(g) == want_awake, Vec::new())
            }
            None => no,
        },
        // { object, [level] }: once the object is in the world. From the
        // 360 code (0x82352c28, 0x82352ab0) it checks the object is loaded
        // rather than awake; here awake stands in for that (inferred).
        // Passes nothing (0x8225e998).
        "ObjectIsReady" => match guid(&h.params, 1) {
            Some(g) => Check::Holds(world.is_awake(g), Vec::new()),
            None => no,
        },
        // { object }: while it is on the player's screen
        // ([`World::is_visible`]): PmcCon001 waits, once she is inside the
        // villa, for the outpost's tank column to come into view to load
        // the tank (`LoadTank`). A label or filter names several: the
        // first seen. Passes nothing (from the 360 code: parse 0x823551e8,
        // test 0x82355230, and the empty arguments slot 0x8225e998).
        "ObjectIsVisible" => {
            let seen = objects(&h.params, 1, world)
                .into_iter()
                .any(|g| world.is_visible(g) == Some(true));
            if seen {
                Check::Holds(true, Vec::new())
            } else {
                no
            }
        }
        // { name, filter }: when something posts that name, and the
        // filter, if any, says yes to the posted data (the faction
        // manager's attitude watches compare it with what they want);
        // passes the posted data.
        // Heard post by post ([`Events::hear_post`]).
        "ScriptEvent" => no,
        // { }: every update, passing the seconds since it last fired
        // (`SupportTimer._EventCallback(self, dt)` adds them up). From the
        // 360 code: `GuiUpdate` (0x8234CCC8) and `GuiAnimateUpdate`
        // (0x8234EE80) pass the real frame time, `GuiGameTimer`
        // (0x8234CE10) the game's, 0 while paused.
        "GuiUpdate" | "GuiAnimateUpdate" | "GuiGameTimer" => {
            let step = if paused && p.kind == "GuiGameTimer" {
                0.0
            } else {
                now - p.last
            };
            crate::gui_runtime::note_fired(p.kind.as_str(), format!("{step:.4}"), 1);
            Check::Fire(vec![Value::Number(step)])
        }
        // The game's own (the GUI's): fired by `Event.__m2_fire`.
        kind if kind.starts_with("Gui") => no,
        // Not simulated yet: never fires, and is reported.
        _ => Check::Unhandled,
    }
}

/// `TimerRelative`'s second parameter: whether it counts real time.
fn real_time(params: &Table) -> bool {
    !matches!(
        params.raw_get::<Value>(2),
        Ok(Value::Nil | Value::Boolean(false)) | Err(_)
    )
}

/// Calls `f` with the event's data unpacked, then `extra`.
fn call(f: &Function, data: Option<&Table>, extra: Vec<Value>) -> mlua::Result<()> {
    let mut args: Vec<Value> = match data {
        Some(t) => t.sequence_values::<Value>().collect::<mlua::Result<_>>()?,
        None => Vec::new(),
    };
    args.extend(extra);
    f.call::<()>(MultiValue::from_vec(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::ScriptHost;
    use std::collections::HashMap;

    #[derive(Default)]
    struct TestWorld {
        positions: HashMap<u32, [f32; 3]>,
        dead: Vec<u32>,
        /// What happened and the events have yet to be told.
        queues: Queues,
        /// Whether the camera is known, and what it sees.
        camera: bool,
        visible: Vec<u32>,
        /// Vehicles off the ground.
        airborne: Vec<u32>,
    }

    impl World for TestWorld {
        fn is_visible(&self, guid: u32) -> Option<bool> {
            self.camera.then(|| self.visible.contains(&guid))
        }
        fn position(&self, guid: u32) -> Option<[f32; 3]> {
            self.positions.get(&guid).copied()
        }
        fn is_alive(&self, guid: u32) -> bool {
            !self.dead.contains(&guid)
        }
        fn grounded(&self, guid: u32) -> bool {
            !self.airborne.contains(&guid)
        }
        fn vehicle_of(&self, _: u32) -> Option<u32> {
            None
        }
        fn player(&self) -> Option<u32> {
            Some(1)
        }
        fn is_awake(&self, guid: u32) -> bool {
            self.positions.contains_key(&guid)
        }
        fn take_messages(&mut self, channel: u8, most: usize) -> Vec<Message> {
            self.queues.take(channel, most)
        }
        fn inside(&self, _: u32, _: u32) -> Option<bool> {
            None
        }
        fn labels(&self, guid: u32) -> Vec<u32> {
            let tank = matches!(guid, 4 | 5);
            tank.then(|| m2_assets::name_hash("tank"))
                .into_iter()
                .collect()
        }
        fn labelled(&self, label: &str) -> Vec<u32> {
            if label == "Prisoner" {
                vec![2]
            } else if label == "tank" {
                vec![4, 5]
            } else {
                Vec::new()
            }
        }
    }

    impl TestWorld {
        fn told(messages: impl IntoIterator<Item = Message>) -> RefCell<Self> {
            let mut world = Self::default();
            messages.into_iter().for_each(|m| world.queues.post(m));
            RefCell::new(world)
        }
    }

    /// `world` is told `message`, then `events` are updated.
    fn tell(events: &Events, world: &RefCell<TestWorld>, message: Message) {
        world.borrow_mut().queues.post(message);
        events.update_shared(0.1, world);
    }

    /// `rider` gets into `vehicle`'s driver's seat, or out of it.
    fn seat(rider: u32, vehicle: u32, into: bool) -> Message {
        let driver = SeatSpot {
            seat: Some(900),
            kinds: DRIVER,
        };
        let (step, from) = match into {
            true => (SeatStep::In, SeatSpot::default()),
            false => (SeatStep::Out, driver),
        };
        Message::Seat(SeatMove {
            rider,
            vehicle,
            step,
            to: driver,
            from,
        })
    }

    fn setup() -> (ScriptHost, Events) {
        let host = ScriptHost::new().unwrap();
        let events = Events::default();
        events.install(host.lua()).unwrap();
        host.lua().load("log = {}").exec().unwrap();
        // Guids reach callbacks as userdata; tests note them as numbers.
        let gid = safe_function(host.lua(), |_, args| {
            let v = args.front().cloned().unwrap_or(Value::Nil);
            Ok(MultiValue::from_vec(vec![match as_guid(&v) {
                Some(g) if matches!(v, Value::LightUserData(_)) => Value::Number(f64::from(g)),
                _ => v,
            }]))
        })
        .unwrap();
        host.lua().globals().set("gid", gid).unwrap();
        (host, events)
    }

    fn log(host: &ScriptHost) -> Vec<String> {
        host.lua()
            .globals()
            .get::<Table>("log")
            .unwrap()
            .sequence_values::<String>()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn grounded_events_fire_as_a_vehicle_lands_or_leaves_the_ground() {
        // A jump's ResetJump waits for its car to land:
        // `Event.Create(Event.ObjectIsGrounded, { car }, ..)`.
        let (host, events) = setup();
        host.lua()
            .load(
                "Event.Create(Event.ObjectIsGrounded, { 7 }, function(o, want)                  table.insert(log, 'landed ' .. gid(o) .. ' ' .. tostring(want)) end)                  Event.Create(Event.ObjectIsGrounded, { 7, false }, function(o, want)                  table.insert(log, 'off ' .. gid(o) .. ' ' .. tostring(want)) end)",
            )
            .exec()
            .unwrap();
        let mut world = TestWorld {
            airborne: vec![7],
            ..TestWorld::default()
        };
        world.positions.insert(7, [0.0; 3]);
        events.update(0.1, &world);
        assert_eq!(log(&host), ["off 7 false"]);
        world.airborne.clear();
        events.update(0.1, &world);
        assert_eq!(log(&host), ["off 7 false", "landed 7 true"]);
    }

    #[test]
    fn timers_fire_once_after_their_delay() {
        let (host, events) = setup();
        host.lua()
            .load(
                "Event.Create(Event.TimerRelative, { 2 }, function(who) \
                 table.insert(log, 'timer ' .. who) end, { 'a' })",
            )
            .exec()
            .unwrap();
        let world = TestWorld::default();
        assert!(events.update(1.0, &world).is_empty());
        assert!(log(&host).is_empty());
        events.update(1.0, &world);
        assert_eq!(log(&host), ["timer a"]);
        events.update(5.0, &world);
        assert_eq!(log(&host), ["timer a"]);
        assert!(events.is_empty());
    }

    // A contract cancelled from a watcher's callback logs the watcher
    // (OilCon020's goods check showed as one bare frame).
    #[test]
    fn a_callback_knows_which_event_it_runs_for() {
        let (host, events) = setup();
        let seen = Rc::new(RefCell::new(None));
        let s = seen.clone();
        host.lua()
            .globals()
            .set(
                "who",
                host.lua()
                    .create_function(move |_, ()| {
                        *s.borrow_mut() = firing();
                        Ok(())
                    })
                    .unwrap(),
            )
            .unwrap();
        host.lua()
            .load("Event.Create(Event.TimerRelative, { 2 }, function() who() end)")
            .exec()
            .unwrap();
        events.update(3.0, &TestWorld::default());
        let seen = seen.borrow().clone().unwrap();
        assert!(seen.starts_with("Event.TimerRelative #"), "{seen}");
        assert!(seen.ends_with("on {1=0x2}"), "{seen}");
        assert_eq!(firing(), None);
    }

    #[test]
    fn gui_updates_pass_the_time_since_the_last() {
        // The support manager's `SupportTimer` adds them up for a
        // recruit's cooldown.
        let (host, events) = setup();
        host.lua()
            .load(
                "total = 0 Event.CreatePersistent(Event.GuiGameTimer, {}, \
                 function(self, dt) total = total + dt end, { 'timer' })",
            )
            .exec()
            .unwrap();
        let world = TestWorld::default();
        for _ in 0..4 {
            events.update(0.5, &world);
        }
        let total: f64 = host.lua().globals().get("total").unwrap();
        assert!((total - 2.0).abs() < 1e-9, "{total}");
    }

    #[test]
    fn the_game_timer_passes_0_while_paused_and_the_gui_ones_real_time() {
        // From the 360 code: `GuiGameTimer` the game's frame time (0
        // paused), `GuiUpdate` and `GuiAnimateUpdate` the real one.
        let (host, events) = setup();
        host.lua()
            .load(
                "game, gui, anim = 0, 0, 0 \
                 Event.CreatePersistent(Event.GuiGameTimer, {}, function(dt) game = game + dt end) \
                 Event.CreatePersistent(Event.GuiUpdate, {}, function(dt) gui = gui + dt end) \
                 Event.CreatePersistent(Event.GuiAnimateUpdate, {}, function(dt) anim = anim + dt end)",
            )
            .exec()
            .unwrap();
        let world = TestWorld::default();
        events.update(0.5, &world);
        events.set_game_paused(true);
        events.update(0.5, &world);
        events.update(0.5, &world);
        events.set_game_paused(false);
        events.update(0.5, &world);
        let g = host.lua().globals();
        let (game, gui, anim): (f64, f64, f64) = (
            g.get("game").unwrap(),
            g.get("gui").unwrap(),
            g.get("anim").unwrap(),
        );
        assert!((game - 1.0).abs() < 1e-9, "{game}");
        assert!((gui - 2.0).abs() < 1e-9, "{gui}");
        assert!((anim - 2.0).abs() < 1e-9, "{anim}");
    }

    #[test]
    fn persistent_events_repeat_until_deleted() {
        let (host, events) = setup();
        host.lua()
            .load(
                "id = Event.CreatePersistent(Event.TimerRelative, { 1 }, \
                 function() table.insert(log, 'tick') end)",
            )
            .exec()
            .unwrap();
        let world = TestWorld::default();
        for _ in 0..3 {
            events.update(1.0, &world);
        }
        assert_eq!(log(&host).len(), 3);
        // Event.Delete answers whether there was one (0x823583d8).
        let (first, again): (bool, bool) = host
            .lua()
            .load("return Event.Delete(id), Event.Delete(id)")
            .eval()
            .unwrap();
        assert!(first && !again);
        events.update(1.0, &world);
        assert_eq!(log(&host).len(), 3);
        // Event.Post answers whether it had a name and data (0x82358470).
        let (posted, bare): (bool, bool) = host
            .lua()
            .load("return Event.Post('Ping', {}), Event.Post('Ping')")
            .eval()
            .unwrap();
        assert!(posted && !bare);
    }

    /// A repeating timer keeps its rate when the frames don't divide its
    /// delay: 0.1 s at 30 frames a second is 30 a second, not one every
    /// fourth frame (22 or so).
    #[test]
    fn a_repeating_timer_carries_what_it_overran() {
        let (host, events) = setup();
        host.lua()
            .load(
                "Event.CreatePersistent(Event.TimerRelative, { 0.1 }, \
                 function() table.insert(log, 'tick') end)",
            )
            .exec()
            .unwrap();
        let world = TestWorld::default();
        for _ in 0..90 {
            events.update(1.0 / 30.0, &world);
        }
        let n = log(&host).len();
        assert!((29..=30).contains(&n), "{n} ticks in 3 s");
    }

    #[test]
    fn a_context_action_fires_when_taken_at_its_object() {
        let (host, events) = setup();
        // As the HQ's portals wait on their exits (`WifPmcInterior`).
        host.lua()
            .load(
                "Event.CreatePersistent(Event.ContextAction, { 0, 7 }, \
                 function(d) table.insert(log, 'exit ' .. d) end, { 'A' })",
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([Message::Context(8)]);
        events.update_shared(0.5, &world);
        assert!(log(&host).is_empty());
        world.borrow_mut().queues.post(Message::Context(7));
        events.update_shared(0.5, &world);
        events.update_shared(0.5, &world);
        assert_eq!(log(&host), ["exit A"]);
        // Persistent: taken again, it fires again.
        world.borrow_mut().queues.post(Message::Context(7));
        events.update_shared(0.5, &world);
        assert_eq!(log(&host), ["exit A", "exit A"]);
        assert!(events.take_unhandled().is_empty());
        // Made with no data (the wardrobe's `_SelectOutfit(who)`): its
        // callback gets who took it.
        host.lua()
            .load(
                "Event.CreatePersistent(Event.ContextAction, { 0, 9 }, \
                 function(who) table.insert(log, 'outfit ' .. tostring(who ~= nil)) end)",
            )
            .exec()
            .unwrap();
        world.borrow_mut().queues.post(Message::Context(9));
        events.update_shared(0.5, &world);
        events.update_shared(0.5, &world);
        assert_eq!(log(&host), ["exit A", "exit A", "outfit true"]);
        // On an object filter's object (a prisoner to release:
        // `MrxTaskObjectiveAction`'s `{ 0, _uTgtObjFilter }`).
        host.lua()
            .load(
                "Event.CreatePersistent(Event.ContextAction, { 0, { objs = { 11, 12 } } }, \
                 function(d) table.insert(log, 'release ' .. d) end, { 'B' })",
            )
            .exec()
            .unwrap();
        world.borrow_mut().queues.post(Message::Context(12));
        events.update_shared(0.5, &world);
        events.update_shared(0.5, &world);
        assert_eq!(log(&host), ["exit A", "exit A", "outfit true", "release B"]);
    }

    // From the 360 code (0x8234A7D0, 0x8234B6B0): a persistent event is
    // told of each message that matches, in the order they came; one made
    // with `Create` of the first, once.
    #[test]
    fn two_downed_in_one_update_are_both_told_to_a_persistent_event() {
        let (host, events) = setup();
        host.lua()
            .load(
                "local who = { objs = { 4, 5 } } \
                 local function tell(d, g) table.insert(log, d .. ' ' .. gid(g)) end \
                 Event.CreatePersistent(Event.HumanStateTransition, \
                 { who, '*', 'KnockedDown.Idle' }, tell, { 'each' }) \
                 Event.Create(Event.HumanStateTransition, \
                 { who, '*', 'KnockedDown.Idle' }, tell, { 'once' })",
            )
            .exec()
            .unwrap();
        let down = |g| Message::State((g, "Upright.KnockDown".into(), "KnockedDown.Idle".into()));
        let world = TestWorld::told([down(5), down(6), down(4)]);
        events.update_shared(0.5, &world);
        assert_eq!(log(&host), ["once 5", "each 5", "each 4"]);
        // None is told again, and one a moment later is, also with no
        // time gone by (the world waiting for streaming).
        events.update_shared(0.0, &world);
        assert_eq!(log(&host).len(), 3);
        world.borrow_mut().queues.post(down(4));
        events.update_shared(0.0, &world);
        assert_eq!(log(&host).len(), 4);
    }

    // From the 360 code (0x8234A7D0): the channels are walked in turn and
    // each callback runs as its event is tested, so an event it makes on a
    // later channel, or a post, is heard the same frame. One it makes at
    // the head of the list being walked waits: with no more messages, for
    // the next frame.
    #[test]
    fn what_a_callback_makes_for_a_later_channel_is_heard_the_same_frame() {
        let (host, events) = setup();
        host.lua()
            .load(
                "local function say(s) return function() table.insert(log, s) end end \
                 Event.Create(Event.ScriptEvent, { 'Go' }, say('posted'), {}) \
                 Event.Create(Event.ContextAction, { 0, 7 }, function() \
                   table.insert(log, 'pressed') \
                   Event.Create(Event.HumanStateTransition, { 4, '*', 'KnockedDown.Idle' }, say('down'), {}) \
                   Event.Create(Event.ContextAction, { 0, 7 }, say('pressed again'), {}) \
                   Event.Create(Event.TimerRelative, { 0.5 }, say('half'), {}) \
                   Event.Create(Event.TimerRelative, { 0.6 }, say('more'), {}) \
                   Event.Post('Go', 1) \
                 end, {})",
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([
            Message::Context(7),
            Message::State((4, "Upright.KnockDown".into(), "KnockedDown.Idle".into())),
        ]);
        events.update_shared(0.5, &world);
        // The new timer counts this frame, the polled channel being last.
        assert_eq!(log(&host), ["pressed", "down", "posted", "half"]);
        events.update_shared(0.05, &world);
        assert_eq!(log(&host).len(), 4);
        events.update_shared(0.05, &world);
        assert_eq!(log(&host)[4..], ["more"]);
        world.borrow_mut().queues.post(Message::Context(7));
        events.update_shared(0.5, &world);
        assert_eq!(log(&host)[5..], ["pressed again"]);
    }

    // As above: a polled callback's new timer, at the head of the list
    // being walked, is tested from the next frame on, and its post is read
    // then; a post made as a post is told is read in the same frame.
    #[test]
    fn what_a_timer_makes_or_posts_waits_for_the_next_frame() {
        let (host, events) = setup();
        host.lua()
            .load(
                "local function say(s) return function() table.insert(log, s) end end \
                 Event.Create(Event.ScriptEvent, { 'A' }, function() \
                   table.insert(log, 'a') Event.Post('B', 1) end, {}) \
                 Event.Create(Event.ScriptEvent, { 'B' }, say('b'), {}) \
                 Event.Create(Event.TimerRelative, { 0.5 }, function() \
                   table.insert(log, 'timer') Event.Post('A', 1) \
                   Event.Create(Event.TimerRelative, { 0 }, say('next'), {}) \
                 end, {})",
            )
            .exec()
            .unwrap();
        let world = RefCell::new(TestWorld::default());
        events.update_shared(0.5, &world);
        assert_eq!(log(&host), ["timer"]);
        events.update_shared(0.5, &world);
        assert_eq!(log(&host), ["timer", "a", "b", "next"]);
    }

    // Flag 0x20 is tested before each event (0x8234A7D0): one deleted by
    // an earlier callback of the frame is not.
    #[test]
    fn an_event_deleted_earlier_in_the_frame_does_not_fire() {
        let (host, events) = setup();
        host.lua()
            .load(
                "local t = Event.Create(Event.TimerRelative, { 0.5 }, function() \
                 table.insert(log, 'late') end, {}) \
                 Event.Create(Event.ContextAction, { 0, 7 }, function() \
                 table.insert(log, tostring(Event.Delete(t))) end, {})",
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([Message::Context(7)]);
        events.update_shared(0.5, &world);
        assert_eq!(log(&host), ["true"]);
    }

    #[test]
    fn a_full_message_queue_drops_what_comes_after() {
        let mut queues = Queues::default();
        (0..12).for_each(|g| queues.post(Message::Context(g)));
        let first: Vec<_> = (0..10).map(Message::Context).collect();
        assert_eq!(queues.take(6, 256), first);
        // Each channel has its own: the clips still have room, and are
        // read off a batch at a time.
        (0..300).for_each(|g| queues.post(Message::Clip(g, "End".into())));
        assert_eq!(queues.take(11, 170).len(), 170);
        assert_eq!(queues.take(11, 170).len(), 86);
    }

    #[test]
    fn object_is_ready_fires_once_it_is_awake() {
        let (host, events) = setup();
        // As the wardrobe waits after dressing her (_CompleteChangeOutfit).
        host.lua()
            .load(
                "Event.Create(Event.ObjectIsReady, { 3, 'awake', 0 }, \
                 function(d) table.insert(log, 'ready ' .. d) end, { 'preen' })",
            )
            .exec()
            .unwrap();
        let mut world = TestWorld::default();
        events.update(0.5, &world);
        assert!(log(&host).is_empty());
        world.positions.insert(3, [0.0; 3]);
        events.update(0.5, &world);
        assert_eq!(log(&host), ["ready preen"]);
        assert!(events.take_unhandled().is_empty());
    }

    #[test]
    fn a_clip_event_fires_for_its_actor_or_anyone() {
        let (host, events) = setup();
        // As WifHq._NextCinematicFrame waits: the first frame's fade on
        // anyone's start, the frame's end on its OnComplete actor's.
        host.lua()
            .load(
                "Event.Create(Event.AnimationEvent, { 0, 'CinematicStart' }, \
                 function(d) table.insert(log, 'start ' .. d) end, { 'fade' }) \
                 Event.Create(Event.AnimationEvent, { 1, 'CinematicEnd' }, \
                 function(d) table.insert(log, 'end ' .. d) end, { 1 })",
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([Message::Clip(5, "CinematicEnd".into())]);
        events.update_shared(0.5, &world);
        assert!(log(&host).is_empty());
        world
            .borrow_mut()
            .queues
            .post(Message::Clip(5, "CinematicStart".into()));
        world
            .borrow_mut()
            .queues
            .post(Message::Clip(1, "CinematicEnd".into()));
        events.update_shared(0.5, &world);
        events.update_shared(0.5, &world);
        // Both in one update, on one channel: the newest first.
        assert_eq!(log(&host), ["end 1", "start fade"]);
        assert!(events.take_unhandled().is_empty());
    }

    #[test]
    fn a_seat_event_on_a_list_of_characters_fires_as_one_gets_in() {
        let (host, events) = setup();
        // As `MrxTaskObjectiveEnterVehicle` waits on
        // `Player.GetAllCharacters()` (PmcCon003's "Board the Lucky Lady").
        host.lua()
            .load(
                "Event.Create(Event.ObjectInSeat, { { 1 }, 99, 'a', 'ei' }, \
                 function(d) table.insert(log, 'in ' .. d) end, { 'lady' })",
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([seat(2, 99, true), seat(1, 98, true), seat(1, 99, false)]);
        events.update_shared(0.1, &world);
        assert!(log(&host).is_empty());
        tell(&events, &world, seat(1, 99, true));
        assert_eq!(log(&host), ["in lady"]);
    }

    #[test]
    fn a_context_action_on_a_filter_passes_the_object_taken_at() {
        let (host, events) = setup();
        // As an action objective waits on its targets
        // (`MrxTaskObjectiveAction`: PmcCon002's "Enter office").
        host.lua()
            .load(
                "Event.CreatePersistent(Event.ContextAction, { 0, { objs = { 11, 12 } } }, \
                 function(d, who, target) table.insert(log, d .. ' ' .. tostring(who ~= nil) \
                 .. ' ' .. type(target) .. ' ' .. tostring(gid(target))) end, { 'office' })",
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([Message::Context(13)]);
        events.update_shared(0.5, &world);
        assert!(log(&host).is_empty());
        world.borrow_mut().queues.post(Message::Context(12));
        events.update_shared(0.5, &world);
        events.update_shared(0.5, &world);
        assert_eq!(log(&host), ["office true userdata 12"]);
    }

    #[test]
    fn the_player_event_fires_once_she_is_on_foot() {
        let (host, events) = setup();
        host.lua()
            .load(
                "Event.Create(Event.Player, { 1, 'Human', 'Enter' }, function(a) \
                 table.insert(log, 'on foot ' .. a) end, { 'teleport' }) \
                 Event.Create(Event.Player, { 1, 'Vehicle', 'Exit' }, function() \
                 table.insert(log, 'out') end)",
            )
            .exec()
            .unwrap();
        // Getting into her boat: neither.
        let controls = Message::Controls;
        let world = TestWorld::told([controls("human", false), controls("vehicle", true)]);
        events.update_shared(0.5, &world);
        assert!(log(&host).is_empty());
        // Out of it: both fire, once.
        world.borrow_mut().queues.post(controls("vehicle", false));
        tell(&events, &world, controls("human", true));
        events.update_shared(0.5, &world);
        // Both on channel 5, in one batch: the newest event first.
        assert_eq!(log(&host), ["out", "on foot teleport"]);
        assert!(events.take_unhandled().is_empty());
    }

    #[test]
    fn deaths_proximity_seats_and_posts() {
        let (host, events) = setup();
        host.lua()
            .load(
                r#"
                local function note(s) return function(...)
                    local t = {}
                    for i, v in ipairs({...}) do
                        if type(v) == "table" then v = v[1] end
                        t[i] = tostring(gid(v))
                    end
                    table.insert(log, s .. table.concat(t, ","))
                end end
                Event.Create(Event.ObjectDeath, { 7 }, note("dead "), { 7 })
                Event.Create(Event.ObjectProximity, { "hero", 2, "<", 10, false, false }, note("near "), {})
                Event.Create(Event.ObjectInSeat, { "hero", nil, "Any", "enter" }, note("seat "), {})
                Event.Create(Event.ObjectHibernation, { 3, "awake" }, note("awake "), { 3 })
                Event.Create(Event.ScriptEvent, { "Go" }, note("posted "), { "x" })
                "#,
            )
            .exec()
            .unwrap();
        let mut world = TestWorld::default();
        world.positions.insert(1, [0.0, 0.0, 0.0]);
        world.positions.insert(2, [20.0, 0.0, 0.0]);
        let world = RefCell::new(world);
        events.update_shared(0.1, &world);
        assert!(log(&host).is_empty());
        let mut w = world.borrow_mut();
        w.queues.post(Message::Died(Death::of(7, None)));
        w.positions.insert(2, [5.0, 0.0, 0.0]);
        w.positions.insert(3, [0.0, 0.0, 0.0]);
        w.queues.post(seat(1, 99, true));
        drop(w);
        host.lua().load("Event.Post('Go', 'y')").exec().unwrap();
        events.update_shared(0.1, &world);
        let mut got = log(&host);
        got.sort();
        assert_eq!(
            got,
            [
                "awake 3",
                "dead 7,7",
                "near 1",
                "posted x,y",
                "seat 1,99,driver,900,enter"
            ]
        );
        assert!(events.is_empty());
    }

    // From the 360 code: each event hears its channel's messages as they
    // were posted, so a change undone before the update is heard, both
    // ways round, and what already holds when an event is made is not.
    #[test]
    fn a_change_undone_before_the_update_is_heard_both_ways() {
        let (host, events) = setup();
        host.lua()
            .load(
                "local function on(kind, say, ...) \
                   Event.CreatePersistent(kind, {...}, function() table.insert(log, say) end, {}) end \
                 on(Event.ObjectInSeat, 'in', 4, 99, 'Any', 'enter') \
                 on(Event.ObjectInSeat, 'out', 4, 99, 'Any', 'exit') \
                 on(Event.GameStateChange, 'pause', 'pause', 'Enter') \
                 on(Event.GameStateChange, 'unpause', 'Pause', 'Exit') \
                 on(Event.ObjectWinched, 'hooked', 8, 3, 'attach') \
                 on(Event.ObjectWinched, 'let go', 8, 3, 'detach')",
            )
            .exec()
            .unwrap();
        let winch = |attached| Message::Winch {
            carrier: 3,
            cargo: 8,
            attached,
        };
        let world = TestWorld::told([
            seat(4, 99, true),
            seat(4, 99, false),
            Message::GameState("Pause".into(), true),
            Message::GameState("Pause".into(), false),
            winch(true),
            winch(false),
        ]);
        events.update_shared(0.1, &world);
        events.update_shared(0.1, &world);
        assert_eq!(
            log(&host),
            // The newest event hears its batch first; "exit" hears getting
            // in too, by its `e` ([`move_letters`]).
            ["out", "out", "in", "unpause", "pause", "let go", "hooked"]
        );
    }

    // From the 360 code (0x82350EE8): the figure is compared as each
    // damage message for the object comes, not as the event is made.
    #[test]
    fn a_health_event_waits_for_the_object_to_be_hurt() {
        let (host, events) = setup();
        host.lua()
            .load(
                "Event.Create(Event.ObjectHealthLessThan, { 6, 50 }, \
                 function() table.insert(log, 'low') end, {})",
            )
            .exec()
            .unwrap();
        // The world can't say how well 6 is: that counts as below.
        let world = TestWorld::told([Message::Hurt(5)]);
        events.update_shared(0.1, &world);
        assert!(log(&host).is_empty());
        tell(&events, &world, Message::Hurt(6));
        assert_eq!(log(&host), ["low"]);
    }

    #[test]
    fn a_removal_a_gate_and_an_action_are_told_to_their_own_object() {
        let (host, events) = setup();
        host.lua()
            .load(
                "local function say(s) return function() table.insert(log, s) end end \
                 Event.Create(Event.ObjectDelete, { 6 }, say('gone'), {}) \
                 Event.Create(Event.HumanActionComplete, { 6 }, say('done'), {}) \
                 Event.Create(Event.ObjectPhysicsEvent, { 6, 'GateFullyClosed' }, say('shut'), {}) \
                 Event.Create(Event.ObjectPhysicsEvent, { 6, 'VehicleSinking' }, say('sunk'), {})",
            )
            .exec()
            .unwrap();
        let of = |g| {
            [
                Message::Removed(g),
                Message::ActionDone(g),
                Message::Physics(g, "gatefullyclosed"),
            ]
        };
        let world = TestWorld::told(of(5));
        events.update_shared(0.1, &world);
        assert!(log(&host).is_empty());
        (of(6).into_iter()).for_each(|m| world.borrow_mut().queues.post(m));
        events.update_shared(0.1, &world);
        assert_eq!(log(&host), ["gone", "done", "shut"]);
    }

    #[test]
    fn a_death_passes_its_killer_when_known() {
        // As `MrxTaskObjectiveDestroy._TargetDestroyed(self, target, _,
        // killer)` reads it for a hero-only bounty.
        let (host, events) = setup();
        host.lua()
            .load(
                r##"
                local function note(s) return function(...)
                    local n = select("#", ...)
                    local a, b, c = ...
                    table.insert(log, s .. n .. " " .. tostring(gid(a)) .. " "
                        .. tostring(b) .. " " .. tostring(c and gid(c)))
                end end
                Event.Create(Event.ObjectDeath, { 7 }, note("dead "), {})
                Event.Create(Event.ObjectDeath, { 8 }, note("dead "), {})
                "##,
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([
            Message::Died(Death::of(7, Some(1))),
            Message::Died(Death::of(8, None)),
        ]);
        events.update_shared(0.1, &world);
        let mut got = log(&host);
        got.sort();
        assert_eq!(got, ["dead 1 8 nil nil", "dead 3 7 nil 1"]);
    }

    #[test]
    fn a_death_seen_before_the_event_was_made_never_fires_it() {
        // ChiCon051: an outpost's rusher dies of a fall and his death
        // event takes him off; sent again, his new event must not fire at
        // once (from the 360 code: tested only on a death message), so the
        // outpost waits out its 20 s and blacklists him.
        let (host, events) = setup();
        host.lua()
            .load(
                r#"Event.Create(Event.ObjectDeath, { 4 },
                    function(g) table.insert(log, "first " .. tostring(gid(g))) end)"#,
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([]);
        world.borrow_mut().dead.push(4);
        tell(&events, &world, Message::Died(Death::of(4, None)));
        assert_eq!(log(&host), ["first 4"]);
        host.lua()
            .load(
                r#"Event.Create(Event.ObjectDeath, { 4 },
                    function(g) table.insert(log, "again " .. tostring(gid(g))) end)"#,
            )
            .exec()
            .unwrap();
        events.update_shared(0.1, &world);
        events.update_shared(0.1, &world);
        assert_eq!(log(&host), ["first 4"]);
    }

    /// The letters of 0x82351A80, over the whole word and in either case.
    #[test]
    fn seat_and_move_letters_read_as_the_360_reads_them() {
        let seats = ["d", "Driver", "pg", "Gunner", "c", "Any", "A", "seat"].map(seat_letters);
        assert_eq!(seats, [1, 1, 6, 4, 8, 15, 15, 15]);
        let moves = ["e", "Enter", "X", "ei", "xo", "exit", "a", ""].map(move_letters);
        assert_eq!(moves, [1, 1, 2, 5, 10, 7, 15, 0]);
    }

    /// 0x82351C90 over the three kinds of message: which seat each letter
    /// looks at.
    #[test]
    fn a_seat_message_is_heard_by_its_moves_and_the_seat_they_look_at() {
        let spot = |seat, kinds| SeatSpot {
            seat: Some(seat),
            kinds,
        };
        let (driver, gunner) = (spot(1, DRIVER), spot(2, GUNNER));
        let told = |step, to, from| SeatMove {
            rider: 4,
            vehicle: 99,
            step,
            to,
            from,
        };
        let into = told(SeatStep::In, driver, SeatSpot::default());
        let out = told(SeatStep::Out, driver, driver);
        let over = told(SeatStep::Over, gunner, driver);
        let heard = |m: SeatMove, seats, moves| {
            m.heard(seat_letters(seats), move_letters(moves))
                .map(|s| s.seat.unwrap())
        };
        assert_eq!(heard(into, "d", "e"), Some(1));
        assert_eq!(heard(into, "g", "e"), None);
        assert_eq!(heard(into, "d", "x"), None);
        assert_eq!(heard(into, "d", "i"), None);
        assert_eq!(heard(out, "d", "x"), Some(1));
        assert_eq!(heard(out, "d", "xo"), Some(1));
        assert_eq!(heard(out, "a", "ei"), None);
        // Over: "i" at the seat entered, "o" at the seat left; not "e"
        // nor "x".
        assert_eq!(heard(over, "g", "i"), Some(2));
        assert_eq!(heard(over, "d", "i"), None);
        assert_eq!(heard(over, "d", "o"), Some(1));
        assert_eq!(heard(over, "g", "o"), None);
        assert_eq!(heard(over, "a", "e"), None);
        assert_eq!(heard(over, "a", "x"), None);
        // Any move looks at both, and passes on the seat entered.
        assert_eq!(heard(over, "d", "a"), Some(2));
        // A tank's driver's seat is a gunner's too.
        let tank = told(SeatStep::In, spot(3, DRIVER | GUNNER), SeatSpot::default());
        assert_eq!(heard(tank, "g", "e"), Some(3));
        assert_eq!(heard(tank, "p", "e"), None);
    }

    /// `ObjectDeath`'s second and third filters (0x823516B8): what it was
    /// hurt with and who did it, each tested only when given.
    #[test]
    fn a_death_passes_its_second_and_third_filters_only_on_a_match() {
        let (host, events) = setup();
        host.lua()
            .load(
                r#"
                local function on(say, ...)
                    Event.CreatePersistent(Event.ObjectDeath, {...}, function(g, with, by)
                        table.insert(log, say .. " " .. tostring(gid(g)) .. "," ..
                            tostring(gid(with)) .. "," .. tostring(gid(by))) end, {})
                end
                on("any", 7)
                on("zeros", 7, 0, 0)
                on("by 1", 7, 0, 1)
                on("by 2", 7, 0, 2)
                on("by hero", 0, 0, "hero")
                on("with 30", 7, 30)
                on("with 31", 7, 31)
                on("with a tank", 7, "tank", 0)
                on("both", 7, 30, 1)
                on("half", 7, 31, 1)
                "#,
            )
            .exec()
            .unwrap();
        let heard = |with, killer| {
            let world = TestWorld::told([Message::Died(Death {
                object: 7,
                with,
                killer,
            })]);
            events.update_shared(0.1, &world);
            let mut said = log(&host);
            host.lua().load("log = {}").exec().unwrap();
            said.sort();
            said
        };
        assert_eq!(
            heard(Some(30), Some(1)),
            [
                "any 7,30,1",
                "both 7,30,1",
                "by 1 7,30,1",
                "by hero 7,30,1",
                "with 30 7,30,1",
                "zeros 7,30,1"
            ]
        );
        assert_eq!(
            heard(Some(4), Some(2)),
            [
                "any 7,4,2",
                "by 2 7,4,2",
                "with a tank 7,4,2",
                "zeros 7,4,2"
            ]
        );
        // Nobody held to have done it: only a filter left out, or 0, lets
        // it by.
        assert_eq!(heard(None, None), ["any 7,nil,nil", "zeros 7,nil,nil"]);
    }

    #[test]
    fn deaths_of_a_label_count_from_when_the_event_was_made() {
        let (host, events) = setup();
        host.lua()
            .load(
                r#"
                Event.CreatePersistent(Event.ObjectDeath, { "tank" },
                    function(g) table.insert(log, "dead " .. tostring(gid(g))) end)
                -- An object filter as `api`'s makes it, with a label.
                local f = { objs = {}, ex = {}, players = false, label = "tank" }
                Event.CreatePersistent(Event.ObjectDeath, { f },
                    function(g) table.insert(log, "filter " .. tostring(gid(g))) end)
                Event.Create(Event.ObjectDeath, { 4 },
                    function(g) table.insert(log, "one " .. tostring(gid(g))) end)
                "#,
            )
            .exec()
            .unwrap();
        // 4 lay dead before: no event fires for it.
        let world = TestWorld::told([]);
        world.borrow_mut().dead.push(4);
        events.update_shared(0.1, &world);
        assert!(log(&host).is_empty());
        tell(&events, &world, Message::Died(Death::of(5, None)));
        let mut got = log(&host);
        got.sort();
        assert_eq!(got, ["dead 5", "filter 5"]);
    }

    // A filter holding a player wildcard (`ObjectFilter.UsePlayers`, or a
    // module's `vTgtInclude = Player.GetAllCharacters()`, VzaCon001) stands
    // for her (0x82359F80): her death fires its event; others' don't.
    #[test]
    fn a_filter_of_the_player_wildcard_is_her() {
        let (host, events) = setup();
        let g = host.lua().globals();
        g.set("all", guid_value(ALL_CHARACTERS)).unwrap();
        g.set("any", guid_value(ANY_CHARACTER)).unwrap();
        host.lua()
            .load(
                r#"
                local f = { objs = { all }, ex = {} }
                Event.CreatePersistent(Event.ObjectDeath, { f },
                    function(g) table.insert(log, "all " .. tostring(gid(g))) end)
                local u = { objs = { any, 7 }, ex = {} }
                Event.CreatePersistent(Event.ObjectDeath, { u },
                    function(g) table.insert(log, "any " .. tostring(gid(g))) end)
                "#,
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([Message::Died(Death::of(5, None))]);
        events.update_shared(0.1, &world);
        assert!(log(&host).is_empty(), "{:?}", log(&host));
        tell(&events, &world, Message::Died(Death::of(1, None)));
        let mut got = log(&host);
        got.sort();
        assert_eq!(got, ["all 1", "any 1"]);
    }

    #[test]
    fn a_filter_picks_which_posts_fire() {
        let (host, events) = setup();
        host.lua()
            .load(
                r#"
                -- Filters may call the game (VzaCon001's print first).
                local function hostile(d)
                    Event.Post("Checked")
                    return d[2] == "Pmc" and d[4] == "Hostile"
                end
                Event.CreatePersistent(Event.ScriptEvent, { "Attitude", hostile },
                    function(d) table.insert(log, "angry " .. d[1]) end)
                Event.Post("Attitude", { "Gur", "Pmc", "Neutral", "Friendly" })
                "#,
            )
            .exec()
            .unwrap();
        let world = TestWorld::default();
        events.update(0.1, &world);
        assert!(log(&host).is_empty());
        host.lua()
            .load(r#"Event.Post("Attitude", { "Gur", "Pmc", "Neutral", "Hostile" })"#)
            .exec()
            .unwrap();
        events.update(0.1, &world);
        assert_eq!(log(&host), ["angry Gur"]);
    }

    #[test]
    fn proximity_to_a_label_passes_the_list_of_those_near() {
        let (host, events) = setup();
        host.lua()
            .load(
                r#"
                Event.Create(Event.ObjectProximity, { "tank", "hero", "<", 12, false, true },
                    function(tanks)
                        for _, t in ipairs(tanks) do table.insert(log, "tank " .. gid(t)) end
                    end)
                "#,
            )
            .exec()
            .unwrap();
        let mut world = TestWorld::default();
        world.positions.insert(1, [0.0, 0.0, 0.0]);
        // Above her: near across the ground, not in a straight line.
        world.positions.insert(4, [10.0, 15.0, 0.0]);
        world.positions.insert(5, [30.0, 0.0, 0.0]);
        events.update(0.1, &world);
        assert_eq!(log(&host), ["tank 4"]);
        assert!(events.is_empty());
    }

    #[test]
    fn the_newer_of_two_proximities_at_once_goes_first_and_can_delete_the_older() {
        let (host, events) = setup();
        host.lua()
            .load(
                r#"
                -- OilCon002's trip: cancelled 20 m from the helicopter (2),
                -- done at the landing zone (3), made after.
                away = Event.Create(Event.ObjectProximity, { "hero", 2, ">", 20, false, true },
                    function() table.insert(log, "cancelled") end)
                Event.Create(Event.ObjectProximity, { "hero", 3, "<", 10, false, true },
                    function() table.insert(log, "arrived"); Event.Delete(away) end)
                "#,
            )
            .exec()
            .unwrap();
        let mut world = TestWorld::default();
        world.positions.insert(1, [0.0, 0.0, 0.0]);
        world.positions.insert(2, [5.0, 0.0, 0.0]);
        world.positions.insert(3, [2000.0, 0.0, 0.0]);
        events.update(0.1, &world);
        assert!(log(&host).is_empty());
        // Teleported to the landing zone: both hold at once.
        world.positions.insert(1, [2000.0, 0.0, 0.0]);
        events.update(0.1, &world);
        assert_eq!(log(&host), ["arrived"]);
        assert!(events.is_empty());
    }

    #[test]
    fn a_hero_proximity_passes_the_heroes_near_as_a_list() {
        // As PmcCon004's `ProximityCallback(self, tGuid)` reads it:
        // `tGuid[1]` is the hero by Solano's helicopter.
        let (host, events) = setup();
        host.lua()
            .load(
                r#"
                Event.Create(Event.ObjectProximity, { "hero", 2, "<", 50 },
                    function(self, near) table.insert(log, type(near) .. " " .. tostring(gid(near[1]))) end, { {} })
                "#,
            )
            .exec()
            .unwrap();
        let mut world = TestWorld::default();
        world.positions.insert(1, [0.0, 0.0, 0.0]);
        world.positions.insert(2, [30.0, 0.0, 0.0]);
        events.update(0.1, &world);
        assert_eq!(log(&host), ["table 1"]);
    }

    /// A guid's too, and the wildcard character's (0x82353ED0): OilCon021
    /// waits so for `Player.GetAnyCharacter()` to come near its man and
    /// its truck, PirCon004 for its chaser's guid, and both read `[1]`.
    #[test]
    fn a_guids_proximity_passes_a_list_too() {
        let (host, events) = setup();
        let lua = host.lua();
        lua.globals().set("any", guid_value(ANY_CHARACTER)).unwrap();
        lua.globals().set("truck", guid_value(3)).unwrap();
        lua.load(
            r#"
            local function note(self, near, more)
                table.insert(log, type(near) .. " " .. #near .. " " .. gid(near[1])
                    .. " " .. type(more))
            end
            Event.Create(Event.ObjectProximity, { any, 2, "<", 4, false, false }, note, { {} })
            Event.Create(Event.ObjectProximity, { truck, 2, ">", 50, false, false }, note, { {} })
            "#,
        )
        .exec()
        .unwrap();
        let mut world = TestWorld::default();
        world.positions.insert(1, [3.0, 0.0, 0.0]);
        world.positions.insert(2, [0.0, 0.0, 0.0]);
        world.positions.insert(3, [60.0, 0.0, 0.0]);
        events.update(0.1, &world);
        let mut log = log(&host);
        log.sort();
        assert_eq!(log, ["table 1 1 nil", "table 1 3 nil"]);
    }

    #[test]
    fn the_engine_posts_what_scripts_wait_for() {
        let (host, events) = setup();
        host.lua()
            .load(
                r#"Event.Create(Event.ScriptEvent, { "Satellite Targetting Start" },
                    function() table.insert(log, "started") end)"#,
            )
            .exec()
            .unwrap();
        assert_eq!(events.awaited(), ["Satellite Targetting Start"]);
        let world = TestWorld::default();
        events.post("Something else");
        events.update(0.1, &world);
        assert!(log(&host).is_empty());
        events.post("Satellite Targetting Start");
        events.update(0.1, &world);
        assert_eq!(log(&host), ["started"]);
        assert!(events.awaited().is_empty());
    }

    #[test]
    fn the_pdas_opening_names_her_as_the_player_object_the_watch_compares() {
        // OilCon020's tutorial: `Player.GetLocalPlayer() == tData.uPlayer`
        // (here `me`, her guid as the game hands it). A number never
        // matched, so the tutorial never went on.
        let (host, events) = setup();
        let lua = host.lua();
        lua.globals().set("me", guid_value(1)).unwrap();
        lua.load(
            r#"Event.Create(Event.ScriptEvent, { "PDA Open", function(t) return me == t.uPlayer end },
                function() table.insert(log, "in the PDA") end)"#,
        )
        .exec()
        .unwrap();
        let world = TestWorld::default();
        let post = |player: Value| {
            let t = lua.create_table().unwrap();
            t.set("uPlayer", player).unwrap();
            events.post_data("PDA Open", Value::Table(t));
        };
        post(Value::Integer(1));
        events.update(0.1, &world);
        assert!(log(&host).is_empty());
        post(guid_value(1));
        events.update(0.1, &world);
        assert_eq!(log(&host), ["in the PDA"]);
    }

    /// Each pending event used to hold three references into the scripts'
    /// state from Rust, and mlua has room for about 8000: some 80
    /// script-run layers in at once ran it out ("out of auxiliary stack
    /// space"). Their values are kept in a table of the scripts' now.
    #[test]
    fn thousands_of_pending_events_wait_fire_and_are_let_go() {
        let (host, events) = setup();
        host.lua()
            .load(
                r#"ids, fired = {}, 0
                for i = 1, 6000 do
                    ids[i] = Event.Create(Event.ScriptEvent, { "Go" },
                        function(self) fired = fired + self.n end, { { n = 1 } })
                end
                never = {}
                for i = 1, 6000 do
                    never[i] = Event.CreatePersistent(Event.ScriptEvent, { "Never" }, function() end, {})
                end"#,
            )
            .exec()
            .unwrap();
        assert_eq!(events.len(), 12000);
        let world = TestWorld::default();
        assert!(events.update(0.1, &world).is_empty());
        assert_eq!(events.len(), 12000);
        events.post("Go");
        let errors = events.update(0.1, &world);
        assert!(errors.is_empty(), "{:?}", errors.first());
        let fired: u32 = host.lua().globals().get("fired").unwrap();
        assert_eq!(fired, 6000);
        // The one-shots are used up, and their values let go with them.
        assert_eq!(events.len(), 6000);
        let kept = events.store.borrow().kept.clone().unwrap();
        assert_eq!(kept.pairs::<Value, Value>().count(), 6000);
        host.lua()
            .load("for _, id in ipairs(never) do assert(Event.Delete(id)) end")
            .exec()
            .unwrap();
        assert!(events.is_empty());
        assert_eq!(kept.pairs::<Value, Value>().count(), 0);
    }

    #[test]
    fn posts_of_relayed_names_are_copied_out_and_still_heard_here() {
        let (host, events) = setup();
        events.relay(&["GPS Beacon Set"]);
        host.lua()
            .load(
                r#"Event.Create(Event.ScriptEvent, { "GPS Beacon Set" },
                    function(self, t) table.insert(log, "here " .. t.nX) end, { {} })
                Event.Post("GPS Beacon Set", { nX = 2791, nY = -383 })
                Event.Post("PDA Open", {})"#,
            )
            .exec()
            .unwrap();
        let relayed = events.take_relayed();
        assert_eq!(relayed.len(), 1);
        assert_eq!(relayed[0].0, "GPS Beacon Set");
        let Value::Table(t) = &relayed[0].1 else {
            panic!("no data");
        };
        assert_eq!(t.get::<f64>("nY").unwrap(), -383.0);
        assert!(events.take_relayed().is_empty());
        events.update(0.1, &TestWorld::default());
        assert_eq!(log(&host), ["here 2791"]);
    }

    #[test]
    fn persistent_conditions_fire_as_they_start_to_hold() {
        let (host, events) = setup();
        host.lua()
            .load(
                "Event.CreatePersistent(Event.ObjectProximity, { 'Prisoner', 'hero', '>', 50 }, \
                 function() table.insert(log, 'far') end)",
            )
            .exec()
            .unwrap();
        let mut world = TestWorld::default();
        world.positions.insert(1, [0.0, 0.0, 0.0]);
        world.positions.insert(2, [100.0, 0.0, 0.0]);
        events.update(0.1, &world);
        events.update(0.1, &world);
        assert_eq!(log(&host), ["far"]);
        world.positions.insert(2, [10.0, 0.0, 0.0]);
        events.update(0.1, &world);
        world.positions.insert(2, [60.0, 0.0, 0.0]);
        events.update(0.1, &world);
        assert_eq!(log(&host), ["far", "far"]);
        // Unknown kinds can be made and never fire.
        host.lua()
            .load("Event.Create(Event.Minigame, {}, function() table.insert(log, 'x') end)")
            .exec()
            .unwrap();
        events.update(0.1, &world);
        assert_eq!(log(&host).len(), 2);
    }

    #[test]
    fn hibernated_waits_for_sleep_and_awake_for_waking() {
        let (host, events) = setup();
        // PmcCon001's gate opener: the door awake opens the gates; the
        // door hibernated waits for her to leave, then for it to wake.
        host.lua()
            .load(
                r##"
                -- The engine passes nothing of its own: only the data.
                local function note(s) return function(...)
                    table.insert(log, s .. select("#", ...))
                end end
                Event.Create(Event.ObjectHibernation, { 3, "awake" }, note("awake "))
                Event.Create(Event.ObjectHibernation, { 3, "hibernated" }, note("hibernated "))
                Event.Create(Event.ObjectHibernation, { 3, "hibernate" }, note("hibernate "))
                -- The HQ manager's wait before reviving a destroyed HQ: any
                -- mode not starting with "a" waits for hibernation.
                Event.Create(Event.ObjectHibernation, { 3, "s" }, note("s "))
                Event.Create(Event.ObjectHibernation, { 3 }, note("none "))
                "##,
            )
            .exec()
            .unwrap();
        let mut world = TestWorld::default();
        world.positions.insert(3, [0.0, 0.0, 0.0]);
        for _ in 0..5 {
            events.update(0.1, &world);
        }
        assert_eq!(log(&host), ["awake 0"]);
        assert_eq!(events.len(), 4);
        world.positions.remove(&3);
        events.update(0.1, &world);
        let mut got = log(&host);
        got.sort();
        assert_eq!(
            got,
            ["awake 0", "hibernate 0", "hibernated 0", "none 0", "s 0"]
        );
        assert!(events.is_empty());
    }

    #[test]
    fn hibernation_reads_its_parameters_once_as_it_is_made() {
        let (host, events) = setup();
        // From the 360 code: the kind's parse (0x82352728) reads the
        // table at `Create`. Changing it afterwards changes nothing; a
        // persistent one fires each time the object wakes again.
        host.lua()
            .load(
                r#"
                local p = { 3, "awake" }
                Event.CreatePersistent(Event.ObjectHibernation, p,
                    function() table.insert(log, "woke") end)
                p[1] = 4
                p[2] = "hibernated"
                "#,
            )
            .exec()
            .unwrap();
        let mut world = TestWorld::default();
        world.positions.insert(4, [0.0, 0.0, 0.0]);
        events.update(0.1, &world);
        assert!(log(&host).is_empty());
        world.positions.insert(3, [0.0, 0.0, 0.0]);
        events.update(0.1, &world);
        events.update(0.1, &world);
        assert_eq!(log(&host), ["woke"]);
        world.positions.remove(&3);
        events.update(0.1, &world);
        world.positions.insert(3, [0.0, 0.0, 0.0]);
        events.update(0.1, &world);
        assert_eq!(log(&host), ["woke", "woke"]);
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn object_is_visible_fires_once_it_is_on_screen() {
        let (host, events) = setup();
        host.lua()
            .load(
                r#"
                Event.Create(Event.ObjectIsVisible, { 9 },
                    function(who, seen) table.insert(log, who .. " saw " .. tostring(seen)) end,
                    { "LoadTank" })
                "#,
            )
            .exec()
            .unwrap();
        let mut world = TestWorld::default();
        // Nowhere to see from yet, then not in view: it waits.
        events.update(0.1, &world);
        world.camera = true;
        events.update(0.1, &world);
        assert!(log(&host).is_empty());
        assert_eq!(events.sight_watched(&world), [9]);
        world.visible.push(9);
        events.update(0.1, &world);
        // Only the data: the engine passes nothing of its own.
        assert_eq!(log(&host), ["LoadTank saw nil"]);
        assert!(events.is_empty());
        assert!(events.take_unhandled().is_empty());
    }

    #[test]
    fn a_kind_is_its_index_in_the_360s_table() {
        let (host, _events) = setup();
        let get =
            |k: &str| -> Value { host.lua().load(format!("return Event.{k}")).eval().unwrap() };
        assert_eq!(get("ObjectHealth"), Value::Integer(0));
        assert_eq!(get("TimerRelative"), Value::Integer(30));
        assert_eq!(get("ScriptEvent"), Value::Integer(42));
        assert_eq!(get("WeaponEvent"), Value::Integer(43));
        assert_eq!(KINDS.len(), 44);
        // The 360 has neither.
        assert_eq!(get("TimerAbsolute"), Value::Nil);
        assert_eq!(get("ObjectDamage"), Value::Nil);
        // Nor the screen's own events, which are sent as tables.
        assert_eq!(get("TogglePDA"), Value::Nil);
        assert_eq!(get("GuiReticlePositionChange"), Value::Nil);
    }

    #[test]
    fn a_failed_create_answers_nil_and_ids_name_their_channel() {
        let (host, events) = setup();
        let ids: Vec<Value> = host
            .lua()
            .load(
                "return Event.Create(Event.TimerRelative, 5, print), \
                 Event.Create(44, {}, print), \
                 Event.Create(Event.TimerRelative, { 5 }, print), \
                 Event.CreatePersistent(Event.ScriptEvent, { 'Go' }, print)",
            )
            .eval::<MultiValue>()
            .unwrap()
            .into_vec();
        assert_eq!(ids[0], Value::Nil, "parameters not a table");
        assert_eq!(ids[1], Value::Nil, "no kind 44");
        assert_eq!(as_id(&ids[2]), Some(7 << 16 | 1));
        assert_eq!(as_id(&ids[3]), Some(16 << 16 | 2));
        assert_eq!(events.len(), 2);
        // No kind at all is an error, as the 360's check for a number.
        assert!(
            host.lua()
                .load("Event.Create(Event.TimerAbsolute, { 5 }, print)")
                .exec()
                .is_err()
        );
    }

    #[test]
    fn callbacks_run_by_channel_newest_first_and_polled_kinds_last() {
        let (host, events) = setup();
        host.lua()
            .load(
                "local function note(s) return function() table.insert(log, s) end end \
                 Event.Create(Event.TimerRelative, { 0 }, note('timer a')) \
                 Event.Create(Event.ScriptEvent, { 'Go' }, note('post a')) \
                 Event.Create(Event.ObjectDeath, { 9 }, note('death')) \
                 Event.Create(Event.TimerRelative, { 0 }, note('timer b')) \
                 Event.Create(Event.ScriptEvent, { 'Go' }, note('post b'))",
            )
            .exec()
            .unwrap();
        let world = TestWorld::told([Message::Died(Death::of(9, None))]);
        events.post("Go");
        events.update_shared(0.1, &world);
        // Channel 2, then the posts (16), then the polled (7).
        assert_eq!(
            log(&host),
            ["death", "post b", "post a", "timer b", "timer a"]
        );
    }

    #[test]
    fn the_post_queue_holds_60_till_the_next_update() {
        let (host, events) = setup();
        host.lua()
            .load("for i = 1, 70 do Event.Post('Go', { i }) end")
            .exec()
            .unwrap();
        assert_eq!(events.store.borrow().posted.len(), POST_CAP);
        events.post("Late");
        assert_eq!(events.store.borrow().posted.len(), POST_CAP);
        events.update(0.1, &TestWorld::default());
        events.post("Next");
        assert_eq!(events.store.borrow().posted.len(), 1);
    }

    #[test]
    fn a_real_time_timer_counts_while_game_time_stands() {
        let (host, events) = setup();
        host.lua()
            .load(
                "Event.Create(Event.TimerRelative, { 2, true }, function() table.insert(log, 'real') end) \
                 Event.Create(Event.TimerRelative, { 2 }, function() table.insert(log, 'game') end) \
                 Event.CreatePersistent(Event.TimerRelative, { 1, true }, function() table.insert(log, 'tick') end)",
            )
            .exec()
            .unwrap();
        let world = RefCell::new(TestWorld::default());
        // Paused: game time stands, real time goes on.
        for _ in 0..4 {
            events.update_shared_clocks(0.0, 0.5, &world);
        }
        // At 2 s the newer (the repeating one) goes first.
        assert_eq!(log(&host), ["tick", "tick", "real"]);
        events.update_shared_clocks(2.0, 0.5, &world);
        assert_eq!(log(&host), ["tick", "tick", "real", "game"]);
    }

    #[test]
    fn a_level_load_drops_events_not_made_to_be_kept() {
        let (host, events) = setup();
        host.lua()
            .load(
                "Event.Create(Event.TimerRelative, { 1 }, print, {}) \
                 Event.CreatePersistent(Event.GuiUpdate, {}, print, {}, true) \
                 Event.CreatePersistent(Event.GuiUpdate, {}, print, {}, false)",
            )
            .exec()
            .unwrap();
        assert_eq!(events.drop_unkept(), 2);
        assert_eq!(events.kinds(), ["GuiUpdate"]);
    }

    #[test]
    fn unknown_kinds_are_reported_once() {
        let (host, events) = setup();
        host.lua()
            .load(
                "Event.Create(Event.ObjectTowed, {}, function() end)\n\
                 Event.Create(Event.ObjectTowed, {}, function() end)\n\
                 Event.Create(Event.GuiHealthUpdate, {}, function() end)",
            )
            .exec()
            .unwrap();
        let world = TestWorld::default();
        events.update(0.1, &world);
        assert_eq!(events.take_unhandled(), ["ObjectTowed"]);
        events.update(0.1, &world);
        assert!(events.take_unhandled().is_empty());
        assert_eq!(events.len(), 3);
    }

    #[test]
    fn failing_callbacks_are_reported_not_fatal() {
        let (host, events) = setup();
        host.lua()
            .load("Event.Create(Event.TimerRelative, { 0 }, function() error('boom') end)")
            .exec()
            .unwrap();
        let errors = events.update(0.1, &TestWorld::default());
        assert_eq!(errors.len(), 1);
        assert!(errors[0].error.to_string().contains("boom"));
    }

    #[test]
    fn label_index_names_what_a_scan_names() {
        let h = m2_assets::name_hash;
        let objects = vec![
            (5, vec![h("Prisoner"), h("VZ")]),
            (2, vec![h("Prisoner")]),
            (9, vec![h("VZ"), h("Tank")]),
            (7, vec![]),
        ];
        // What `World::labelled` would name: every object matching an
        // alternative, by guid.
        let scan = |expr: &str| -> Vec<u32> {
            let alts = class_alternatives(expr);
            let mut out: Vec<u32> = objects
                .iter()
                .filter(|(_, l)| {
                    alts.iter()
                        .any(|t| t.iter().all(|&(x, not)| l.contains(&x) != not))
                })
                .map(|o| o.0)
                .collect();
            out.sort_unstable();
            out
        };
        let mut index = LabelIndex::default();
        for (g, labels) in &objects {
            index.add(*g, &mut labels.iter().copied());
        }
        for expr in [
            "Prisoner",
            "prisoner",
            "Prisoner && VZ",
            "Prisoner && !VZ",
            "!VZ",
            "Tank || Prisoner",
            "(VZ && Tank) || (!Prisoner)",
            "Nothing",
        ] {
            assert_eq!(index.found(expr), scan(expr), "{expr}");
            // And again, from what it found.
            assert_eq!(index.found(expr), scan(expr), "{expr}");
        }
        assert_eq!(index.found("Prisoner"), [2, 5]);
        assert_eq!(index.found("!VZ"), [2, 7]);
    }

    #[test]
    fn script_world_labels_index_as_it_looks_them_up() {
        use crate::api::{Object, ScriptWorld};
        let mut w = ScriptWorld::default();
        let mut add = |g: u32, labels: &[&str], hashed: &[&str]| {
            let o = Object::new("x", [0.0; 3])
                .with_labels(labels.iter().copied())
                .with_label_hashes(hashed.iter().map(|l| m2_assets::name_hash(l)));
            w.objects.insert(g, o);
        };
        add(1, &["Prisoner"], &[]);
        add(2, &[], &["prisoner", "VZ"]);
        add(3, &["Tank"], &["VZ"]);
        add(4, &[], &[]);
        let mut index = LabelIndex::of(&w).unwrap();
        for expr in [
            "Prisoner",
            "Prisoner && !VZ",
            "!Tank",
            "VZ || Prisoner",
            "Gone",
        ] {
            assert_eq!(index.found(expr), w.labelled(expr), "{expr}");
        }
    }

    #[test]
    fn a_memo_started_inside_another_leaves_its_index() {
        use crate::api::{Object, ScriptWorld};
        let mut w = ScriptWorld::default();
        w.objects
            .insert(3, Object::new("x", [0.0; 3]).with_labels(["Tank"]));
        let outer = LabelMemo::start();
        assert_eq!(labelled(&w, "Tank"), [3]);
        drop(LabelMemo::start());
        assert!(LABELLED.with_borrow(|m| matches!(m, Some(Some(_)))));
        drop(outer);
        assert!(LABELLED.with_borrow(Option::is_none));
    }

    #[test]
    fn deaths_watched_names_what_each_label_names() {
        use crate::api::{Object, ScriptWorld};
        let (host, events) = setup();
        let mut w = ScriptWorld::default();
        for (g, label) in [(3, "Tank"), (4, "Tank"), (5, "Barrel"), (6, "Crate")] {
            w.objects
                .insert(g, Object::new("x", [0.0; 3]).with_labels([label]));
        }
        host.lua()
            .load(
                "Event.Create(Event.ObjectDeath, { 'Tank' }, function() end)\n\
                 Event.Create(Event.ObjectDeath, { 'Barrel' }, function() end)\n\
                 Event.Create(Event.ObjectDeath, { 'Tank' }, function() end)",
            )
            .exec()
            .unwrap();
        // Read twice: the second from the index the first kept.
        assert_eq!(events.deaths_watched(&w), [3, 4, 5]);
        assert_eq!(events.deaths_watched(&w), [3, 4, 5]);
        assert!(LABELLED.with_borrow(Option::is_none));
    }
}
