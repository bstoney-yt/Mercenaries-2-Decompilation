//! A mission session: the game's scripts, read from the player's install,
//! running over a world built from its entity layers, as the headless
//! `mission` example and m2-alpha both run them.
//!
//! [`GameData::read`] collects the scripts, the layers' named entities,
//! the region shapes and the English strings from `vz.wad`. [`Mission::new`] loads every module
//! and entry script and sets the modules up; [`Mission::start`] then starts
//! play as the engine does (the bootstrap's `Init`, which starts a new game,
//! then its "GUI loaded" step), and [`Mission::tick`] advances it. Layer
//! requests and AI deliveries finish at once; everything the scripts ask
//! the game to do is also kept for the game in [`Mission::take_commands`],
//! and a readable account of the session in [`Mission::take_log`].

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Seek};
use std::rc::Rc;

use m2_assets::layer::{Component, LAYER_TYPE, Placement, TEMPLATE_DB_TYPE};
use m2_assets::lua::{Chunk, SCRIPT_TYPE};
use m2_assets::path::PATH_TYPE;
use m2_assets::region::REGION_TYPE;
use m2_assets::strings::STRINGS_TYPE;
use m2_assets::{BlockContents, Layer, Path, Region, StringTable, WadArchive, WadError, name_hash};
use m2_engine::population::{riders, seat_name};
use m2_math::glam::{Quat, Vec3};
use mlua::{Function, Table, Value};

use crate::api::{self, Command, Object, ScriptWorld, Shared};
use crate::events::{Events, Message};
use crate::hud::render;
use crate::layers::{LayerOp, LayerState, finished, layer_name};
use crate::library::{KNOWN_MODULES, LOADERS, Library};
use crate::object_hooks::{ON_DEATH, ON_STATE_CHANGE, death_args, state_change_args};
use crate::script::{ScriptError, ScriptHost};

mod ammo;
mod boost;
mod homing;
mod mines;
pub use homing::{ANTI_AIR, HOMING_MISSILE, HomingKind, HomingPost};

/// What a spawner's owner's script hears on each spawn
/// ([`Mission::spawner_sent`]).
pub const SPAWN_CALLBACK: &str = "OccupiedBuildingSpawnCallback";

/// The script that starts the game (`Init`, then `LoadGame`).
pub const BOOTSTRAP: u32 = 0xb442_0059;

/// The goal a support helicopter is given to land at her mark
/// (`MrxSupportCopterDelivery._HeliReady`).
pub const LAND: &str = "HeliLand";

/// The name of a laser's target object (the port's: the 360 spawns a
/// homing target, `HomingTarget_Spawn`, whose template is not read).
pub const LASER_TARGET: &str = "laser target";

/// The base block's layer (`vz_base_P000_Q3.block`), always resident.
const BASE_LAYER: &str = "vz_base";
/// Activates the player's character as the engine does its object
/// scripts: the hero module's `OnActivate` (healing, the survival
/// system's one rescue, her inventory), which goes on once she is awake.
const HERO_ACTIVATE: &str = "Hero.OnActivate(Player.GetCharacter(1))";
/// The pending save's script data (`__m2_saved`, Lua text from
/// [`crate::savedata::generate`]) read back into a table, the cheat
/// codes' mark put back ([`crate::console_cheats`]); a game already
/// marked stays so, whatever an earlier save (a retry's) says.
const LOAD_SAVED: &str = "(function() \
    local f, err = loadstring('return ' .. __m2_saved, '=m2-saved') \
    if not f then error(err, 0) end \
    local t = f() \
    if type(t) == 'table' and not rawget(_G, '__m2_cheats') then \
        rawset(_G, '__m2_cheats', t.tM2Cheats) \
    end \
    return t end)()";

/// The scripts' free support items (`MrxSupportData.AddFreebie`, as the
/// first contract gives its Satellite Guided Bomb) reach the game too:
/// each call goes on as it would, and the game hears of it
/// ([`Command::Freebie`], [`Command::RemoveFreebie`]).
const FOLLOW_FREEBIES: &str = r#"
local data, ears = MrxSupportData, __m2_support
if type(data) ~= "table" or type(data.AddFreebie) ~= "function" then
    return false
end
local add, remove = data.AddFreebie, data.RemoveFreebie
data.AddFreebie = function(...)
    ears.AddFreebie(...)
    return add(...)
end
data.RemoveFreebie = function(...)
    ears.RemoveFreebie(...)
    if type(remove) == "function" then return remove(...) end
end
return true
"#;

/// The PDA map's mission tracking: `MrxMissionFlow.Reset` hands the map
/// `_TrackMission` (`Pda.Map:SetMissionTrackCallback{ fCallback = ... }`,
/// which `MrxGuiInterface` passes on to the PDA widget). The widget calls
/// it with the mission the player picks on the map
/// (`MrxGuiPda._HandleTrackEvent`: the callback's data, then the mission
/// id); a job's radar blips stay on the rim while it is tracked
/// (recovered data, docs/fidelity/gaps/bounty-markers.md). The PDA here is
/// a stand-in, so the callback is kept in `__m2_track` for
/// [`Mission::track_mission`] as well.
const FOLLOW_TRACKING: &str = r#"
local pda = rawget(_G, "Pda")
local map = type(pda) == "table" and rawget(pda, "Map")
if type(map) ~= "table" or type(map.SetMissionTrackCallback) ~= "function" then
    return
end
local set = map.SetMissionTrackCallback
map.SetMissionTrackCallback = function(self, config, ...)
    if type(config) == "table" then
        __m2_track = { config.fCallback, config.tCallbackData }
    end
    return set(self, config, ...)
end
"#;

/// The flow's full-screen movies (`_PlayMovie{sMovie = "01_AOA_J",
/// fCallback = ...}`, as `WifMissionFlow` plays the contracts' intro and
/// closing movies) wait for the game instead of ending at once: each
/// request is queued in `__m2_movies` for [`Mission::take_movie`], and
/// [`Mission::movie_done`] then runs its callback as the script's own
/// skip path does (`MrxUtil.CallWithOptionalArgs(fCallback,
/// tCallbackData)`).
const HOLD_MOVIES: &str = r#"
__m2_movies = {}
local held = 0
local function hold(owner)
    local play = rawget(owner, "_PlayMovie")
    if type(play) ~= "function" then
        return
    end
    rawset(owner, "_PlayMovie", function(t)
        if type(t) == "table" and type(t.sMovie) == "string" then
            table.insert(__m2_movies, t)
        else
            return play(t)
        end
    end)
    held = held + 1
end
-- A module's `_PlayMovie` lives in its own table (`WifMissionFlow`),
-- which its functions read it from.
hold(_G)
for _, v in pairs(_G) do
    if type(v) == "table" and v ~= _G then
        hold(v)
    end
end
return held
"#;

/// The screen fade `MrxGui` runs through its own Flash widget
/// (`GlobalFadeToBlack(fCallback, data)`: the `loadingscreen_standalone`
/// movie wipes to black, its `wipeComplete` command runs
/// `_FinishFadeToBlack`, and the next GUI update the callbacks queued, as
/// the teleport after the first contract's closing movie;
/// `GlobalFadeFromBlack` asks the movie to `fadeOut`, whose `close` command
/// runs `_FinishFadeFromBlack`). There is no Flash in the mission's state,
/// so this stands in for the movie: it loads at once and each wipe takes
/// [`FADE_WIPE`] seconds. Returns how black the screen is, 0 to 1.
const FADE: &str = r#"
local dt, wipe = ...
local m = __m2_fade_module
if m == nil then
    for _, t in pairs(_G) do
        if type(t) == "table" and type(rawget(t, "_CompleteFadeFlashLoad")) == "function"
            and type(rawget(t, "_FinishFadeToBlack")) == "function" then
            m = t
            break
        end
    end
    if m == nil then return 0 end
    __m2_fade_module = m
    local from = rawget(m, "GlobalFadeFromBlack")
    if type(from) == "function" then
        rawset(m, "GlobalFadeFromBlack", function(...)
            local was = rawget(m, "_bCurrentlyFadedIn") or rawget(m, "_bCurrentlyFadingIn")
            local r = from(...)
            if was and not rawget(m, "_bCurrentlyFadedIn") then __m2_fade.out = 0 end
            return r
        end)
    end
end
__m2_fade = __m2_fade or {}
local s = __m2_fade
local w = rawget(m, "_oFadeFlash")
if type(w) ~= "table" or type(w.CustomData) ~= "table" then return 0 end
local c = w.CustomData
if c.bLoading and not c.bLoaded then m._CompleteFadeFlashLoad() end
if s.update then
    s.update = nil
    m._FadeUpdate(w)
end
if rawget(m, "_bCurrentlyFadingIn") then
    -- A new fade to black takes over from a fade back that hadn't ended
    -- (the movie restarts its wipe).
    s.out = nil
    s.t = (s.t or 0) + dt
    if s.t >= wipe then
        s.t = nil
        m._FinishFadeToBlack(w)
        s.update = true
        return 1
    end
    return s.t / wipe
end
s.t = nil
if s.out then
    s.out = s.out + dt
    if s.out >= wipe then
        s.out = nil
        if not rawget(m, "_bCurrentlyFadedIn") then m._FinishFadeFromBlack(w) end
        return 0
    end
    return 1 - s.out / wipe
end
if rawget(m, "_bCurrentlyFadedIn") then return 1 end
return 0
"#;

/// Seconds the fade's wipe takes, each way: the movie's 60 frames at
/// 30 fps (`_fadeOn` to `wipeComplete`, `_fadeOff` to `close`; from
/// `Loading.wad`).
const FADE_WIPE: f64 = 2.0;

/// `Pg.SaveGame("retry")` keeps the scripts' save data before it returns:
/// from the 360 code, `lua_Pg_SaveGame` (0x823387C8) hands the slot to
/// 0x8230C200, which for "retry" (0x820D3A34) records the players'
/// places and writes the save there and then (0x8230C4A8), into a buffer
/// of the game's own. Kept at the end of the scripts' tick instead (the
/// port's earlier way), a contract that cancels in the same tick (or
/// moves on) is saved as it stands then: a cancel a moment after
/// `MrxTaskContract`'s `_Checkpoint` saved MecCon001 cancelled, and its
/// Retry brought back only its briefing. The native is wrapped: after it
/// returns, `__m2_keep_retry` writes the save at once.
const RETRY_AT_CALL: &str = r#"
local pg = rawget(_G, "Pg")
if type(pg) ~= "table" or type(pg.SaveGame) ~= "function" then return false end
local native = pg.SaveGame
pg.SaveGame = function(slot, ...)
    local r = native(slot, ...)
    if slot == "retry" then __m2_keep_retry() end
    return r
end
return true
"#;

/// Skip mode (which [`Mission::start`] turns on so the intro movies end
/// at once) also has `MrxUtil.TeleportHeroesToLocations` skip the
/// teleport and only call back: with the movies held for the game, the
/// teleports happen as without it (after the first contract's closing
/// movie, to `PmcCon001_Start1`).
const TELEPORTS: &str = r#"
local util = rawget(_G, "MrxUtil")
local cheat = rawget(_G, "MrxCheatBootstrap")
if type(util) ~= "table" or type(cheat) ~= "table" then return false end
local tele = rawget(util, "TeleportHeroesToLocations")
if type(tele) ~= "function" then return false end
rawset(util, "TeleportHeroesToLocations", function(...)
    local skip = cheat.IsSkipModeEnabled
    cheat.IsSkipModeEnabled = function() return false end
    local ok, err = pcall(tele, ...)
    cheat.IsSkipModeEnabled = skip
    if not ok then error(err, 0) end
end)
return true
"#;

/// For a run without the movies, where skip mode stays on ([`TELEPORTS`]
/// is for one with them): the teleport of a Retry's load
/// (`Pg.LoadIsRetry`) happens all the same, to the contract's retry
/// places, as it does in play. Skipped, she stayed where she failed, and
/// the load's `parkingLotStart` came after the contract's layers were
/// loaded again instead of before: the scripts' parking lot took the
/// contract's fresh truck away (nightly 2026-12-16: PirCon003, no
/// objective after its Retry).
const RETRY_TELEPORTS: &str = r#"
local util = rawget(_G, "MrxUtil")
local cheat = rawget(_G, "MrxCheatBootstrap")
if type(util) ~= "table" or type(cheat) ~= "table" then return false end
local tele = rawget(util, "TeleportHeroesToLocations")
if type(tele) ~= "function" then return false end
rawset(util, "TeleportHeroesToLocations", function(...)
    if not Pg.LoadIsRetry() then return tele(...) end
    local skip = cheat.IsSkipModeEnabled
    cheat.IsSkipModeEnabled = function() return false end
    local ok, err = pcall(tele, ...)
    cheat.IsSkipModeEnabled = skip
    if not ok then error(err, 0) end
end)
return true
"#;

/// Puts `MrxCheatBootstrap.IsSkipModeEnabled` back as the scripts had it
/// before [`Mission::start`] turned skip mode on, if that answers no, or
/// yes while a skip to a mission is under way
/// ([`Mission::set_skip_mission`]: the scripts end it themselves once the
/// contract is reached); else (none, an error, or yes) one that answers
/// no. Returns what the scripts' own answered.
const END_SKIP_MODE: &str = r#"
local cheat = rawget(_G, "MrxCheatBootstrap")
if type(cheat) ~= "table" then return "no MrxCheatBootstrap" end
local own = __m2_own_skip_mode
local said = "none"
if type(own) == "function" then
    local ok, on = pcall(own)
    said = ok and tostring(on) or ("error: " .. tostring(on))
    local skipping = type(cheat.GetMissionSkipData) == "function"
        and cheat.GetMissionSkipData() ~= nil
    if ok and (not on or skipping) then
        cheat.IsSkipModeEnabled = own
        return said
    end
end
cheat.IsSkipModeEnabled = function() return false end
return said
"#;

#[derive(Debug, thiserror::Error)]
pub enum MissionError {
    #[error("archive: {0}")]
    Wad(#[from] WadError),
    #[error("script: {0}")]
    Script(#[from] ScriptError),
    #[error("script: {0}")]
    Lua(#[from] mlua::Error),
}

/// A named entity of a layer.
#[derive(Debug, Clone)]
pub struct Entity {
    /// The layer's entity id, which scripts know it by.
    pub guid: u32,
    pub name: String,
    pub at: [f32; 3],
    pub yaw: f32,
    /// Its whole authored turn (x, y, z, w), its `Transform`'s: a parked
    /// vehicle stands as authored, tilt and all.
    pub rotation: [f32; 4],
    /// The outline of a region entity (`LineRegion`).
    pub region: Option<Region>,
    /// Its labels' name hashes: its template's and its own (`Label`).
    pub labels: Vec<u32>,
    /// The script the engine runs on it (`ObjectScript`), by module hash.
    pub script: Option<u32>,
    /// What the engine hands its script along with it (`OnActivate`'s
    /// third argument): the `ObjectScript` record's second field
    /// (#f85f27c8), its own or its template's. `Munitions` reads it as
    /// the item's place in its table: 3 for `Munitions (Bunker Buster)`,
    /// 21 for `Cash (Large)` (from the data: every munition template's
    /// value is its item's place in that table).
    pub script_data: Option<u32>,
    /// The faction a faction zone belongs to (`FactionZone`'s faction
    /// template), as its guid: the name hash of the template's name.
    pub faction: Option<u32>,
    /// A path entity's points (`Path`, [`m2_assets::path`]) in the world:
    /// the route an `Ai.Goal` `PathMove` sends a driver along (PmcCon001's
    /// `Path_PMC001_GarageSmash`). Empty for other entities.
    pub path: Vec<[f32; 3]>,
    /// Who rides in it as it comes into play: (seat, rider template), as
    /// its own `Rider` records say, else its template's (PmcCon001's
    /// villa tank, `Scorpion90 (Driver) (PMC001)`, has a `VZ Tank
    /// Commander` in `seat_driver`). Empty for most.
    pub crew: Vec<(String, String)>,
    /// The template it was placed as (`Mi35 (Solano)` for PmcCon004's
    /// `Mi35 (Solano Hijack)`), by name, when the database names it.
    pub template: Option<String>,
    /// Whether it has an alarm (the `Alarm` component, its own or its
    /// template's: the alarm towers; [`crate::alarm`]).
    pub alarm: bool,
    /// Whom its template says it belongs to (`Association`: the name of
    /// the faction's template, `Allied`, `China`, `Guerilla`), when it
    /// says.
    pub association: Option<String>,
    /// A skirmish point's formation, by its name hash (its own or its
    /// template's `SkirmishZone` record, the word at +4: from the 360
    /// code, 0x823FFEC0 passes the record to 0x8223C778, which looks the
    /// formation up by it). [`crate::skirmish`].
    pub skirmish: Option<u32>,
    /// The string table key of the name the game shows for it, its own
    /// (`LocalizedName`): the places' (`poi_Caracas`). Its template's is
    /// looked up by template ([`GameData::template_localized`]).
    pub localized: Option<u32>,
}

impl Entity {
    /// Whether it is a marker: a region, or a place marked with no
    /// template or a location's (`location`, `Paradrop Location (CH)`,
    /// `Landing Zone (player 1)`), not an object with a body. A marker of
    /// a layer that isn't in is still found by name (the HQs' landing
    /// zones a delivery helicopter flies home to); an object is not (the
    /// PMC's `HqInterior`, of `vz_state_pmcinterior`, once that layer is
    /// out). From the data: 1280 of the layers' unlabelled entities are
    /// placed as `location` and 1179 with no template.
    pub fn is_marker(&self) -> bool {
        self.region.is_some()
            || self.template.as_deref().is_none_or(|t| {
                let t = t.to_ascii_lowercase();
                t.contains("location") || t.starts_with("landing zone")
            })
    }
}

/// An object of the layers with a crew of its own aboard
/// ([`Mission::crews_aboard`]): its guid, and each rider's seat, guid and
/// template.
pub type CrewAboard = (u32, Vec<(String, u32, String)>);

/// A rider of a layer's crew out of its seat ([`Mission::crews_on_foot`]):
/// the rider's guid, what it came in on, its template, where it is and
/// its yaw.
pub type OnFoot = (u32, u32, String, [f32; 3], f32);

/// What [`Mission::new`] needs from a walk of every script's code, worked
/// out where the data is read, off the game's thread: 150 ms or so.
#[derive(Debug, Default)]
pub struct ScriptNames {
    /// The globals the scripts define ([`script_defined`]).
    defined: BTreeSet<String>,
    /// The globals the contracts' and jobs' scripts assign.
    contract_globals: BTreeSet<String>,
    /// Every module a script loads, by lower-case name, as first spelled.
    spelled: BTreeMap<String, String>,
}

impl ScriptNames {
    /// Also pins the modules known by name to their scripts.
    fn of(library: &mut Library) -> Self {
        for (name, hash) in KNOWN_MODULES.into_iter().chain(OBJECT_SCRIPTS) {
            library.pin(name, hash);
        }
        let defined = script_defined(
            library
                .scripts()
                .iter()
                .flat_map(|s| s.chunk.main.names(s.chunk.version)),
        );
        // The contracts' own globals read nil while unset, as in the game,
        // not stubs: every global a contract's or job's script assigns.
        let contracts: BTreeSet<&str> = library
            .scripts()
            .iter()
            .flat_map(|s| s.chunk.main.strings())
            .filter(|n| crate::script::is_contract_module(n))
            .collect();
        let contract_globals = contracts
            .iter()
            .filter_map(|&n| library.resolve(n).map(|(s, _, _)| s))
            .flat_map(|s| s.chunk.main.names(s.chunk.version))
            .filter(|(u, _)| *u == m2_assets::lua::NameUse::SetGlobal)
            .map(|(_, n)| n)
            .collect();
        // Every module, by the name scripts spell it with, so code run
        // later can use any module as a global.
        let mut spelled: BTreeMap<String, String> = BTreeMap::new();
        for script in library.scripts() {
            for call in script.chunk.main.calls() {
                if let Some(name) = call
                    .first
                    .filter(|_| LOADERS.contains(&call.callee.as_str()))
                {
                    spelled.entry(name.to_ascii_lowercase()).or_insert(name);
                }
            }
        }
        // The object scripts the port runs: no script imports them by name
        // (the engine loads them for their objects).
        for (name, _) in OBJECT_SCRIPTS {
            spelled
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| name.to_owned());
        }
        Self {
            defined,
            contract_globals,
            spelled,
        }
    }
}

/// What a mission session needs from the archives.
#[derive(Debug, Default)]
pub struct GameData {
    pub library: Library,
    /// From a walk of the library's code; `None`: [`Mission::new`] makes it.
    pub names: Option<ScriptNames>,
    /// Named entities by layer (lower case).
    pub layers: BTreeMap<String, Vec<Entity>>,
    /// Region shapes read.
    pub shapes: usize,
    /// The game's English text by id, for the HUD's texts.
    pub strings: StringTable,
    /// Templates' labels (name hashes) by the template's name in lower
    /// case, for objects the scripts spawn.
    pub template_labels: HashMap<String, Vec<u32>>,
    /// Templates' object scripts by the template's name in lower case:
    /// the module's hash and what the engine hands it
    /// ([`Entity::script`], [`Entity::script_data`]), for objects the
    /// scripts spawn.
    pub template_scripts: HashMap<String, (u32, Option<u32>)>,
    /// The layers' `PhysicalLink` records by parent entity: (link name
    /// hash, child entity) ([`crate::links::physical_links`]).
    pub physical_links: HashMap<u32, Vec<(u32, u32)>>,
    /// The layers' `SquadUnitLink` records: each unit's squad
    /// ([`crate::links::squad_unit_links`]).
    pub squad_links: HashMap<u32, u32>,
    /// The child templates spawned with a template, by its name in lower
    /// case: (link name hash, child template)
    /// ([`crate::links::template_children`]).
    pub template_children: HashMap<String, Vec<(u32, String)>>,
    /// Templates' `CashValue` (`Object.GetCashValue`) by the template's
    /// name in lower case.
    pub template_cash: HashMap<String, i32>,
    /// Templates carrying `Crusher` ([`crate::crusher`]), by name in
    /// lower case.
    pub template_crushers: HashMap<String, f32>,
    /// Templates' `HibernationControl` `Distance` by name in lower case
    /// ([`crate::api::template_hibernation`]).
    pub template_hibernation: HashMap<String, u16>,
    /// Templates' `AiBehavior` switches by name in lower case
    /// ([`crate::api::template_ai_flags`]).
    pub template_ai_flags: HashMap<String, m2_engine::ai::AiFlags>,
    /// Placed objects' own `HibernationControl` `Distance` (a layer's
    /// record for the object), by guid: ahead of its template's (the 360
    /// looks the record up per object, `Hib_RadiusFor` 0x8227A4D8).
    pub placed_hibernation: HashMap<u32, u16>,
    /// Templates' `NodeHealth` records by name in lower case
    /// ([`crate::node_damage::template_nodes`]).
    pub template_nodes: HashMap<String, crate::node_damage::TemplateNodes>,
    /// Templates' `LocalizedName` keys (the string table's) by name in
    /// lower case.
    pub template_localized: HashMap<String, u32>,
    /// Every template's name in the template database, in lower case:
    /// the names scripts look templates up by (`Pg.GetGuidByName("OC")`).
    pub template_names: std::collections::HashSet<String>,
    /// Who drives a template's vehicle as its `Rider` in `seat_driver`
    /// names them (`"AH1Z (Ewan)"`: `"Recruit Ewen Garret"`), by the
    /// template's name in lower case, for vehicles the scripts spawn.
    pub template_drivers: HashMap<String, String>,
    /// Who else rides a template's vehicle, as its other `Rider` records
    /// name them (`"Ka29b (Full)"`: the soldiers a soldier delivery
    /// brings), by the template's name in lower case.
    pub template_passengers: HashMap<String, Vec<String>>,
    /// Vehicle templates' seats, by name in lower case
    /// ([`crate::vehicle_seats::template_seats`]).
    pub template_seats: HashMap<String, Vec<crate::vehicle_seats::SeatRow>>,
    /// Weapon templates' `MaxAmmoReserve` and which are thrown, by name in
    /// lower case ([`crate::inventory::read`]).
    pub max_reserve: HashMap<String, u32>,
    pub thrown: std::collections::HashSet<String>,
    /// How one template regards another, from the template database's
    /// `Relationship` records ([`m2_engine::ai::relations`]): what
    /// `Ai.GetRelation` answers where no script has set the pair.
    pub relations: Vec<(String, String, f32)>,
}

/// `Label`'s field: the label's name hash.
const LABEL_FIELD: u32 = 0xfd08_4cce;

/// Every `Label` record's name hash, by entity (or template).
fn labels_of(c: Option<&Component<'_>>) -> HashMap<u32, Vec<u32>> {
    let mut out: HashMap<u32, Vec<u32>> = HashMap::new();
    let Some(c) = c else {
        return out;
    };
    let at = c
        .fields
        .iter()
        .find(|f| f.name_hash == LABEL_FIELD)
        .map_or(0, |f| usize::from(f.offset));
    for (id, r) in c.records().unwrap_or_default() {
        if let Some(b) = r.get(at..at + 4) {
            out.entry(id)
                .or_default()
                .push(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        }
    }
    out
}

/// `Rider` records: (seat name hash, person template id).
type Riders = Vec<(u32, u32)>;

/// The top bit of a template id: the template database's `UNIQ` ids have
/// it, and entities' parents and riders name templates with or without
/// it (as `m2_engine`'s crews read them).
const TEMPLATE_BIT: u32 = 0x8000_0000;

/// The kinds of asset [`GameData::read`] takes.
const READ_TYPES: [u32; 6] = [
    SCRIPT_TYPE,
    PATH_TYPE,
    REGION_TYPE,
    STRINGS_TYPE,
    TEMPLATE_DB_TYPE,
    LAYER_TYPE,
];

/// The string table the HUD's texts come from.
pub const LANGUAGE: &str = "english";

impl GameData {
    /// Reads the scripts, layers, region shapes and the English string
    /// table of an archive (`vz.wad`). Blocks that don't parse are
    /// skipped.
    pub fn read<R: Read + Seek>(wad: &mut WadArchive<R>) -> Result<Self, MissionError> {
        let paths: Vec<String> = wad
            .index()
            .blocks()
            .iter()
            .map(|b| b.path.clone())
            .collect();
        let mut data = Self::default();
        let mut shapes: HashMap<u32, Region> = HashMap::new();
        // Entities with the shape hash their LineRegion names.
        let mut regions: Vec<(String, usize, u32)> = Vec::new();
        // Entities' templates, to give them their templates' labels.
        let mut templated: Vec<(String, usize, u32)> = Vec::new();
        let mut template_labels: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut template_scripts: HashMap<u32, u32> = HashMap::new();
        let mut template_script_data: HashMap<u32, u32> = HashMap::new();
        let mut template_alarms: HashSet<u32> = HashSet::new();
        let mut template_associations: HashMap<u32, u32> = HashMap::new();
        let mut template_skirmish: HashMap<u32, u32> = HashMap::new();
        // Faction zones' faction templates, and every template's name.
        let mut zone_factions: Vec<(String, usize, u32)> = Vec::new();
        let mut template_names: HashMap<u32, String> = HashMap::new();
        // Path assets' points, and the path entities naming them.
        let mut path_points: HashMap<u32, Vec<[f32; 3]>> = HashMap::new();
        let mut routes: Vec<(String, usize, u32, Placement)> = Vec::new();
        // `Rider` records (seat hash, person template id): the template
        // database's by template id, and entities' own.
        let mut template_riders: HashMap<u32, Vec<(u32, u32)>> = HashMap::new();
        let mut own_riders: Vec<(String, usize, Riders)> = Vec::new();
        let language = name_hash(LANGUAGE);
        // Only the blocks the asset table lists one of those kinds in: 861 of
        // vz.wad's 11,370, 53 MB of 3.9 GB decoded. Decoding them all took
        // 14 s of the load.
        let index = wad.index();
        let wanted: HashSet<usize> = index
            .assets()
            .iter()
            .filter(|a| READ_TYPES.contains(&index.type_hash(a)))
            .flat_map(|a| std::iter::once(a.block).chain(a.alt_blocks()))
            .map(usize::from)
            .collect();
        for (block, path) in paths.iter().enumerate() {
            if !wanted.contains(&block) {
                continue;
            }
            let decoded = wad.read_block(block)?;
            let Ok(contents) = BlockContents::parse(&decoded) else {
                continue;
            };
            for (entry, asset) in contents.iter() {
                if entry.type_hash == SCRIPT_TYPE {
                    if let Ok(c) = Chunk::from_asset(asset) {
                        data.library.add(entry.name_hash, c);
                    }
                } else if entry.type_hash == PATH_TYPE {
                    if let Ok(p) = Path::parse(asset) {
                        path_points.insert(entry.name_hash, p.points);
                    }
                } else if entry.type_hash == REGION_TYPE {
                    if let Ok(r) = Region::parse(asset) {
                        shapes.insert(entry.name_hash, r);
                    }
                } else if entry.type_hash == STRINGS_TYPE && entry.name_hash == language {
                    if let Ok(t) = StringTable::parse(asset) {
                        data.strings = t;
                    }
                } else if entry.type_hash == TEMPLATE_DB_TYPE
                    && let Ok(db) = Layer::parse(asset)
                {
                    template_labels = labels_of(db.component("Label"));
                    data.template_cash = crate::cash::template_cash(&db);
                    data.template_crushers = crate::crusher::template_crushers(&db);
                    data.template_hibernation = crate::api::template_hibernation(&db);
                    data.template_ai_flags = crate::api::template_ai_flags(&db);
                    data.template_children = crate::links::template_children(&db);
                    data.template_nodes = crate::node_damage::template_nodes(&db);
                    data.template_seats = crate::vehicle_seats::template_seats(&db);
                    template_scripts = db.hashes("ObjectScript");
                    template_script_data = script_data(&db);
                    template_alarms = carriers(&db, "Alarm");
                    template_associations = db.hashes("Association");
                    template_skirmish = skirmish_points(&db);
                    let names = db.names();
                    data.template_localized = localized_names(&db)
                        .into_iter()
                        .filter_map(|(id, k)| Some((names.get(&id)?.to_ascii_lowercase(), k)))
                        .collect();
                    template_riders = db.component("Rider").map(|c| riders(c)).unwrap_or_default();
                    (data.max_reserve, data.thrown) = crate::inventory::read(&db);
                    data.relations = m2_engine::ai::relations(&db);
                    template_names = db
                        .names()
                        .into_iter()
                        .map(|(id, n)| (id, n.to_owned()))
                        .collect();
                    data.template_names = template_names
                        .values()
                        .map(|n| n.to_ascii_lowercase())
                        .collect();
                    for (id, name) in db.names() {
                        if let Some(l) = template_labels.get(&id) {
                            data.template_labels
                                .insert(name.to_ascii_lowercase(), l.clone());
                        }
                        if let Some(s) = template_scripts.get(&id) {
                            data.template_scripts.insert(
                                name.to_ascii_lowercase(),
                                (*s, template_script_data.get(&id).copied()),
                            );
                        }
                    }
                } else if entry.type_hash == LAYER_TYPE
                    && let Ok(layer) = Layer::parse(asset)
                {
                    let name = layer_name(path);
                    let list = data.layers.entry(name.clone()).or_default();
                    let lines = layer.hashes("LineRegion");
                    let scripts = layer.hashes("ObjectScript");
                    let own_data = script_data(&layer);
                    let alarms = carriers(&layer, "Alarm");
                    let zones = layer.hashes("FactionZone");
                    let skirmish = skirmish_points(&layer);
                    let localized = localized_names(&layer);
                    let path_of = layer.hashes("Path");
                    let mut rides = layer
                        .component("Rider")
                        .map(|c| riders(c))
                        .unwrap_or_default();
                    let placements = layer.placements();
                    if let Some(c) = layer.component("HibernationControl") {
                        data.placed_hibernation.extend(
                            m2_engine::population::hibernation(c)
                                .into_iter()
                                .map(|(g, d)| (g, d as u16)),
                        );
                    }
                    for (parent, link) in crate::links::physical_links(&layer) {
                        data.physical_links.entry(parent).or_default().push(link);
                    }
                    for (unit, squad) in crate::links::squad_unit_links(&layer) {
                        // A unit's first link: the one a mind's start
                        // takes (0x822F9F38).
                        data.squad_links.entry(unit).or_insert(squad);
                    }
                    let mut own = labels_of(layer.component("Label"));
                    for (guid, entity) in layer.names() {
                        let p = placements.get(&guid);
                        if let Some(&h) = lines.get(&guid) {
                            regions.push((name.clone(), list.len(), h));
                        }
                        if let Some(p) = p {
                            templated.push((name.clone(), list.len(), p.parent));
                        }
                        if let Some(&t) = zones.get(&guid) {
                            zone_factions.push((name.clone(), list.len(), t));
                        }
                        list.push(Entity {
                            guid,
                            name: entity.to_owned(),
                            at: p.map_or([0.0; 3], |p| p.position),
                            yaw: p.map_or(0.0, |p| yaw(p.rotation)),
                            rotation: p.map_or([0.0, 0.0, 0.0, 1.0], |p| p.rotation),
                            region: None,
                            labels: own.remove(&guid).unwrap_or_default(),
                            script: scripts.get(&guid).copied(),
                            script_data: own_data.get(&guid).copied(),
                            faction: None,
                            path: Vec::new(),
                            template: None,
                            crew: Vec::new(),
                            alarm: alarms.contains(&guid),
                            association: None,
                            skirmish: skirmish.get(&guid).copied(),
                            localized: localized.get(&guid).copied(),
                        });
                        if let Some(r) = rides.remove(&guid) {
                            own_riders.push((name.clone(), list.len() - 1, r));
                        }
                        if let (Some(&asset), Some(p)) = (path_of.get(&guid), p) {
                            routes.push((name.clone(), list.len() - 1, asset, *p));
                        }
                    }
                }
            }
        }
        for (layer, i, template) in &templated {
            let e = &mut data.layers.get_mut(layer).expect("indexed above")[*i];
            if let Some(l) = template_labels.get(template) {
                e.labels.extend(l.iter().copied());
            }
            // An entity without a script of its own runs its template's:
            // the faction gates' (`_ocoutpost_wallgate`, `friendlygate`).
            if e.script.is_none() {
                e.script = template_scripts.get(template).copied();
            }
            if e.script_data.is_none() {
                e.script_data = template_script_data.get(template).copied();
            }
            e.alarm |= template_alarms.contains(template);
            if e.skirmish.is_none() {
                e.skirmish = template_skirmish
                    .get(template)
                    .or_else(|| template_skirmish.get(&(template & !TEMPLATE_BIT)))
                    .copied();
            }
        }
        for (layer, i, template) in zone_factions {
            if let Some(n) = template_names.get(&template) {
                data.layers.get_mut(&layer).expect("indexed above")[i].faction = Some(name_hash(n));
            }
        }
        for (layer, i, hash) in regions {
            if let Some(r) = shapes.get(&hash) {
                data.layers.get_mut(&layer).expect("indexed above")[i].region = Some(r.clone());
            }
        }
        // Crews: an entity's own riders, else its template's; each rider
        // named by its template. Template ids are looked up with and
        // without their top bit, as the engine's crews are.
        let named = |id: u32| {
            template_names
                .get(&id)
                .or_else(|| template_names.get(&(id | TEMPLATE_BIT)))
                .cloned()
        };
        let crew_of = |records: &[(u32, u32)]| -> Vec<(String, String)> {
            records
                .iter()
                .filter_map(|&(seat, person)| Some((seat_name(seat), named(person)?)))
                .collect()
        };
        for (layer, i, template) in &templated {
            let records = template_riders
                .get(template)
                .or_else(|| template_riders.get(&(template & !TEMPLATE_BIT)));
            let e = &mut data.layers.get_mut(layer).expect("indexed above")[*i];
            if let Some(r) = records {
                e.crew = crew_of(r);
            }
            e.template = named(*template);
            e.association = template_associations
                .get(template)
                .or_else(|| template_associations.get(&(template & !TEMPLATE_BIT)))
                .and_then(|&a| named(a));
        }
        for (&template, records) in &template_riders {
            let driver = crew_of(records)
                .into_iter()
                .find(|(seat, _)| seat == "seat_driver");
            if let (Some(name), Some((_, driver))) = (named(template), driver) {
                data.template_drivers
                    .insert(name.to_ascii_lowercase(), driver);
            }
            let others: Vec<String> = crew_of(records)
                .into_iter()
                .filter(|(seat, _)| seat != "seat_driver")
                .map(|(_, rider)| rider)
                .collect();
            if let (Some(name), false) = (named(template), others.is_empty()) {
                data.template_passengers
                    .insert(name.to_ascii_lowercase(), others);
            }
        }
        for (layer, i, records) in own_riders {
            data.layers.get_mut(&layer).expect("indexed above")[i].crew = crew_of(&records);
        }
        for (layer, i, asset, placed) in routes {
            if let Some(points) = path_points.get(&asset) {
                data.layers.get_mut(&layer).expect("indexed above")[i].path =
                    place_points(points, &placed);
            }
        }
        data.shapes = shapes.len();
        data.names = Some(ScriptNames::of(&mut data.library));
        Ok(data)
    }

    /// The transit landing zones, by player (1, 2) and then zone number.
    pub fn landing_zones(&self) -> [BTreeMap<i64, u32>; 2] {
        let mut out: [BTreeMap<i64, u32>; 2] = Default::default();
        for e in self.layers.values().flatten() {
            if let Some((n, player)) = landing_zone(&e.name) {
                out[player - 1].insert(n, e.guid);
            }
        }
        out
    }
}

/// A transit landing zone's number and player (1 or 2), from its name:
/// `06_gua_upperclass_lz_playerone` is zone 6 for player 1 (one is
/// spelled `_llz_`).
pub fn landing_zone(name: &str) -> Option<(i64, usize)> {
    let lower = name.to_ascii_lowercase();
    let (rest, player) = if let Some(r) = lower.strip_suffix("z_playerone") {
        (r, 1)
    } else {
        (lower.strip_suffix("z_playertwo")?, 2)
    };
    let rest = rest
        .strip_suffix('l')?
        .trim_end_matches('l')
        .strip_suffix('_')?;
    let n = rest.get(..2)?.parse().ok()?;
    rest[2..].starts_with('_').then_some((n, player))
}

/// A path's points, in the space of the entity that names it, placed in
/// the world by that entity's `Transform` (as [`m2_assets::path`] says;
/// a rotation that isn't one counts as none).
fn place_points(points: &[[f32; 3]], placed: &Placement) -> Vec<[f32; 3]> {
    let q = Quat::from_array(placed.rotation);
    let q = if q.is_finite() && q.length() > 0.5 {
        q.normalize()
    } else {
        Quat::IDENTITY
    };
    let at = Vec3::from(placed.position);
    points
        .iter()
        .map(|&p| (at + q * Vec3::from(p)).to_array())
        .collect()
}

/// Whether the `WaitForStreaming` game state is over, `updates` updates
/// and `seconds` after it was entered, with things near the player still
/// loading or not (`busy`) and `waking` objects waiting to wake. From the
/// 360 code: its update (0x8220F0D0) asks for the game back once it has
/// counted more than 10 updates, none of the streamer's reads are waiting
/// or under way and the table of pending wakes (0x836580C4, its count
/// 0x836580DC) is empty, or past 30 s (`*0x82B7CBA4`) whatever.
fn streamed_in(updates: u32, busy: bool, waking: usize, seconds: f64) -> bool {
    (updates > 10 && !busy && waking == 0) || seconds > 30.0
}

/// Whether the `WaitForTether` game state (0x9B7AD367) is over, `seconds`
/// after it was entered. From the 360 code: its update (0x8220FA90) asks
/// for the game back past 30 s (`*0x82B7CBA4`), or at once when a network
/// flag is up, which a game of one's own never has.
fn tethered(seconds: f64) -> bool {
    seconds > 30.0
}

/// The turn about the vertical axis of an (x, y, z, w) rotation.
fn yaw([x, y, z, w]: [f32; 4]) -> f32 {
    (2.0 * (w * y + x * z)).atan2(1.0 - 2.0 * (x * x + y * y))
}

/// The guids of the regions in the static world's layers
/// ([`LayerState::is_static`]).
fn static_regions(layers: &BTreeMap<String, Vec<Entity>>) -> HashSet<u32> {
    layers
        .iter()
        .filter(|(name, _)| crate::layers::LayerState::is_static(name))
        .flat_map(|(_, entities)| entities)
        .filter(|e| e.region.is_some())
        .map(|e| e.guid)
        .collect()
}

/// A running mission session.
#[derive(Debug)]
pub struct Mission {
    host: ScriptHost,
    events: Events,
    world: Shared,
    /// The PDA stops the game's time ([`Self::set_pda_paused`]).
    pda_paused: bool,
    layers: BTreeMap<String, Vec<Entity>>,
    /// The regions of the static world (`layers_static`: the place names
    /// `poi_*`, the atmosphere's `rgn_atmo_*`), as opposed to a state
    /// layer's (`vz_state_pmc`'s `LR_PMCOOB`).
    static_regions: HashSet<u32>,
    strings: StringTable,
    /// Modules loaded before play started.
    started: usize,
    /// Game time, seconds.
    now: f64,
    /// When the current `WaitFor...` game state was asked for, and the
    /// game's streaming updates by then.
    waiting_since: Option<(f64, u32)>,
    /// The friendly faction gates she is by, and how she stood as that was
    /// last logged ([`Self::log_gates`]).
    gates_by: BTreeMap<u32, AtGate>,
    /// The game's streaming updates so far and whether anything near the
    /// player still loads ([`Self::set_streaming`]); `None` without a
    /// world to stream, where each tick is an update with nothing loading.
    streaming: Option<(u32, bool)>,
    log: Vec<String>,
    outbox: Vec<Command>,
    /// The game flies deliveries ([`fly_deliveries`](Self::fly_deliveries)).
    flown: bool,
    /// A held movie was handed to the game and has not ended yet.
    movie_out: bool,
    /// How black `MrxGui`'s fade has the screen ([`FADE`]), 0 to 1.
    black: f32,
    /// [`FADE`], compiled once (on the first tick) rather than every tick.
    fade: Option<mlua::Function>,
    /// The scripts' joined callback is called for her
    /// ([`set_script_join`](Self::set_script_join)).
    script_join: bool,
    /// The joined callback was called.
    joined: bool,
}

impl Mission {
    /// Loads every module and entry script, with the player `hero`
    /// (`"Mattias"`, `"Jennifer"` or `"Chris"`) standing at `at`, and sets
    /// the modules up. Failures to load or set up are logged.
    pub fn new(data: GameData, hero: &str, at: [f32; 3]) -> Result<Self, MissionError> {
        let world: Shared = Rc::new(RefCell::new(ScriptWorld::default()));
        let [one, two] = data.landing_zones();
        let GameData {
            mut library,
            layers,
            shapes,
            strings,
            template_labels,
            template_scripts,
            physical_links,
            squad_links,
            template_children,
            template_cash,
            template_crushers,
            template_hibernation,
            template_ai_flags,
            placed_hibernation,
            template_nodes,
            template_localized,
            template_names,
            template_drivers,
            template_passengers,
            template_seats,
            max_reserve,
            thrown,
            relations,
            names,
        } = data;
        let regions = layers
            .values()
            .flatten()
            .filter(|e| e.region.is_some())
            .count();
        let static_regions = static_regions(&layers);
        let mut log = vec![format!(
            "{} scripts; {} layers; {shapes} region shapes; {regions} regions; {} landing zones; {} strings",
            library.scripts().len(),
            layers.len(),
            one.len(),
            strings.strings.len()
        )];
        {
            let mut w = world.borrow_mut();
            w.layers.known = layers.keys().cloned().collect();
            w.template_labels = template_labels;
            w.template_scripts = template_scripts;
            w.relations = relations
                .into_iter()
                .map(|(a, b, r)| ((a.to_ascii_lowercase(), b.to_ascii_lowercase()), r))
                .collect();
            w.physical_links = physical_links;
            w.squad_links = squad_links;
            w.template_children = template_children;
            w.template_cash = template_cash;
            w.template_crushers = template_crushers;
            w.template_hibernation = template_hibernation;
            w.template_ai_flags = template_ai_flags;
            w.placed_hibernation = placed_hibernation;
            w.template_nodes = template_nodes;
            w.template_localized = template_localized;
            w.template_names = template_names;
            w.template_drivers = template_drivers;
            w.template_passengers = template_passengers;
            w.template_seats = template_seats;
            w.inventory.max_reserve = max_reserve;
            w.inventory.thrown = thrown;
            for e in layers.values().flatten() {
                w.entities.insert(e.guid, e.at);
                if !e.path.is_empty() {
                    w.paths.insert(e.guid, e.path.clone());
                }
                if e.is_marker() {
                    w.entity_names
                        .entry(e.name.to_ascii_lowercase())
                        .or_insert(e.guid);
                }
            }
            w.landing_zones.insert(1, one);
            w.landing_zones.insert(2, two);
            // Scripts tell the heroes apart by these labels.
            let mut player = Object::new(hero, at).with_labels([hero.to_ascii_lowercase()]);
            player.player_controlled = true;
            w.insert(PLAYER, player);
            w.player = Some(PLAYER);
        }
        // The static layers are always in, and so is the base block's
        // (`vz_base`, from samples: never loaded or unloaded by name). Its
        // named locators are objects the scripts act on: PmcCon003's "Get
        // inside the PMC!" prompts at `PlayerLocation_PMC` (round 26: with
        // no object there its target filter came out empty).
        for (name, entities) in &layers {
            if LayerState::is_static(name) || name.eq_ignore_ascii_case(BASE_LAYER) {
                place(&world, entities, true);
                world.borrow_mut().layers.loaded.insert(name.clone());
            }
        }
        let names = names.unwrap_or_else(|| ScriptNames::of(&mut library));
        let library = Rc::new(library);

        let host = ScriptHost::new()?;
        host.stub_missing_globals()?;
        host.script_names(names.defined)?;
        api::install(host.lua(), &world)?;
        host.complete_libraries(&api::LIBRARIES)?;
        let events = Events::default();
        events.install(host.lua())?;
        crate::hijack::install(&host, &world)?;
        crate::vehicle_state::install(&host, &world)?;
        crate::vehicle_seats::install(&host, &world)?;
        host.install_library(Rc::clone(&library), true)?;
        host.nil_globals(names.contract_globals.iter().map(String::as_str))?;

        let globals = host.lua().globals();
        let faction_zone: mlua::Value = globals.raw_get("FactionZone")?;
        let import: Function = globals.get("import")?;
        let mut failures = Vec::new();
        for name in names.spelled.values() {
            match import.call::<mlua::Value>(name.as_str()) {
                Ok(module) => globals.raw_set(name.as_str(), module)?,
                Err(e) => failures.push(format!("module {name}: {e}")),
            }
        }
        crate::trespass::keep_library(host.lua(), faction_zone)?;
        // Entry scripts' environments, as `Scripts.<hash>`.
        let modules: Vec<u32> = host.modules().iter().filter_map(|m| m.1).collect();
        let entries = host.lua().create_table()?;
        for script in library.scripts() {
            if modules.contains(&script.hash) {
                continue;
            }
            match host.run_script(&library, script.hash) {
                Ok(env) => entries.raw_set(format!("{:08x}", script.hash), env)?,
                Err(e) => failures.push(format!("script {:08x}: {e}", script.hash)),
            }
        }
        globals.raw_set("Scripts", entries)?;
        for f in host.init_modules()? {
            failures.push(format!("Init of {f}"));
        }
        let started = host.modules().len();
        log.push(format!(
            "started: {started} modules, {} failures",
            failures.len()
        ));
        log.extend(failures.iter().map(|f| format!("  {}", first_lines(f))));
        let mut mission = Self {
            host,
            events,
            world,
            layers,
            static_regions,
            strings,
            started,
            now: 0.0,
            waiting_since: None,
            gates_by: BTreeMap::new(),
            streaming: None,
            pda_paused: false,
            log,
            outbox: Vec::new(),
            flown: false,
            movie_out: false,
            black: 0.0,
            fade: None,
            script_join: false,
            joined: false,
        };
        mission.keep_retry_at_call();
        mission.settle("set-up");
        Ok(mission)
    }

    /// Has `Pg.SaveGame("retry")` keep the retry save during the call, as
    /// the 360's does ([`RETRY_AT_CALL`]).
    fn keep_retry_at_call(&mut self) {
        let world = self.world.clone();
        let lua = self.host.lua();
        let installed = lua
            .create_function(move |lua, ()| {
                let text = crate::savedata::generate(lua, BOOTSTRAP)?;
                let n = text.len();
                let mut w = world.borrow_mut();
                w.retry_save = Some(text);
                w.retry_kept = true;
                Ok(n)
            })
            .and_then(|keep| lua.globals().set("__m2_keep_retry", keep))
            .and_then(|()| {
                lua.load(RETRY_AT_CALL)
                    .set_name("=retry at call")
                    .eval::<bool>()
            });
        match installed {
            Ok(true) => {}
            Ok(false) => self.log.push("retry at call: no Pg.SaveGame".into()),
            Err(e) => self
                .log
                .push(format!("retry at call: {}", first_lines(&e.to_string()))),
        }
    }

    /// Whether region `guid` belongs to the static world
    /// (`layers_static`), not to a state layer.
    pub fn static_region(&self, guid: u32) -> bool {
        self.static_regions.contains(&guid)
    }

    /// The first entity of any layer (loaded or not) whose object script
    /// is `script`: its layer's name, its guid and where it stands.
    pub fn entity_with_script(&self, script: u32) -> Option<(String, u32, [f32; 3])> {
        self.layers.iter().find_map(|(layer, entities)| {
            entities
                .iter()
                .find(|e| e.script == Some(script))
                .map(|e| (layer.clone(), e.guid, e.at))
        })
    }

    /// Puts the layers whose names contain `part` (any case) in the world
    /// now, as if the scripts had loaded them; returns their names.
    pub fn preload(&mut self, part: &str) -> Vec<String> {
        let part = part.to_ascii_lowercase();
        let names: Vec<String> = self
            .layers
            .keys()
            .filter(|n| n.contains(&part))
            .cloned()
            .collect();
        for name in &names {
            place(&self.world, &self.layers[name], true);
            self.world.borrow_mut().layers.loaded.insert(name.clone());
            let failed = activate(self.host.lua(), &self.layers[name], true);
            self.log
                .extend(failed.into_iter().map(|f| format!("  {f}")));
        }
        names
    }

    /// Puts the entity called `name` (any case) of any layer in the world,
    /// with its region, without running its script: for a second view of
    /// the world (the game HUD's) to find what the mission's scripts put
    /// on the radar. Its guid, if one is called that.
    pub fn adopt(&self, name: &str) -> Option<u32> {
        let e = self
            .layers
            .values()
            .flatten()
            .find(|e| e.name.eq_ignore_ascii_case(name))?;
        if !self.world.borrow().objects.contains_key(&e.guid) {
            place(&self.world, std::slice::from_ref(e), true);
        }
        Some(e.guid)
    }

    /// The layers in the world now, lower case: blocks of their own
    /// (`vz_state_vzacon001`) and the layers inside `layers_static`
    /// (`vz_mar_village`), which the game loads by name.
    pub fn loaded_layers(&self) -> Vec<String> {
        self.world.borrow().layers.loaded.iter().cloned().collect()
    }

    /// The entities of a layer that is a block of its own (lower case).
    pub fn layer(&self, name: &str) -> Option<&[Entity]> {
        self.layers.get(name).map(Vec::as_slice)
    }

    /// The world as the scripts see it.
    pub fn world(&self) -> &Shared {
        &self.world
    }

    pub fn lua(&self) -> &mlua::Lua {
        self.host.lua()
    }

    /// Runs Lua (a test driver, say) with every module as a global, then
    /// carries out what it asked for.
    pub fn run(&mut self, code: &str, name: &str) -> Result<(), MissionError> {
        let result = self
            .host
            .lua()
            .load(code)
            .set_name(format!("={name}"))
            .exec();
        self.settle(name);
        Ok(result?)
    }

    /// Does console cheat `cheat` (turns it `on` or off, if it stays):
    /// [`crate::console_cheats::effect`].
    pub fn console_cheat(
        &mut self,
        cheat: crate::console_cheats::Cheat,
        on: bool,
    ) -> Result<(), MissionError> {
        self.run(&crate::console_cheats::effect(cheat, on), "console cheat")
    }

    /// Keeps the scripts' save data now as the retry save
    /// ([`api::ScriptWorld::retry_save`]), as `Pg.SaveGame("retry")` does
    /// at a contract's start: the fail fanfare's Retry loads it
    /// ([`answer_retry_load`](Self::answer_retry_load)). Its size.
    pub fn keep_retry(&mut self) -> Result<usize, MissionError> {
        let text = self.save_data()?;
        let n = text.len();
        self.world.borrow_mut().retry_save = Some(text);
        Ok(n)
    }

    /// Whether a retry save is kept ([`keep_retry`](Self::keep_retry)).
    pub fn has_retry(&self) -> bool {
        self.world.borrow().retry_save.is_some()
    }

    /// Loads the retry save in place if the scripts asked
    /// (`Pg.LoadGame("retry")`): as the 360's 0x8230C880 does, its data is
    /// compiled as `"return " .. data` and handed to the bootstrap's
    /// `LoadSingleton` in the running scripts, `Pg.LoadIsRetry` answering
    /// true. The engine's own resets (the 360's 0x8230C740, which runs
    /// first) go to the game ahead of it ([`Command::LoadReset`]). Whether
    /// it ran.
    fn answer_retry_load(&mut self) -> bool {
        let text = {
            let mut w = self.world.borrow_mut();
            if !std::mem::take(&mut w.retry_load) {
                return false;
            }
            w.retry_save.clone()
        };
        let Some(text) = text else {
            return false;
        };
        // The world's resets first, then the scripts' load: the game takes
        // the commands in order.
        {
            let mut w = self.world.borrow_mut();
            w.reset_for_load();
            w.commands.push(Command::LoadReset);
        }
        let lua = self.host.lua();
        let loaded = lua
            .globals()
            .set("__m2_saved", text.as_str())
            .and_then(|()| {
                lua.load(format!(
                    "Scripts[\"{BOOTSTRAP:08x}\"].LoadSingleton({LOAD_SAVED})"
                ))
                .set_name("=retry load")
                .exec()
            });
        let _ = lua.globals().set("__m2_saved", Value::Nil);
        match loaded {
            Ok(()) => self.log.push(format!(
                "t={:.1} save: the retry save loaded in place, {} bytes",
                self.now,
                text.len()
            )),
            Err(e) => self.log.push(format!(
                "t={:.1} save: retry load: {}",
                self.now,
                first_lines(&e.to_string())
            )),
        }
        true
    }

    /// Has [`start`](Self::start) load a save: `text` is the scripts' save
    /// data as [`save_data`](Self::save_data) wrote it. The scripts then
    /// carry on from it (the contracts done and on offer, her PMC, the
    /// factions...) instead of starting a new game.
    pub fn load_save(&mut self, text: String) {
        self.world.borrow_mut().saved = Some(text);
    }

    /// Starts play as the engine does: intro movies skipped, the
    /// bootstrap's `Init` (which starts a new game when there is no save,
    /// and is otherwise handed the save's data: [`load_save`](Self::load_save)),
    /// then the step the engine runs once the GUI has loaded. The first
    /// contract's mission, or the save's next, is then waiting.
    pub fn start(&mut self) {
        self.follow_freebies();
        if let Err(e) = self.run(FOLLOW_TRACKING, "follow tracking") {
            self.log.push(format!(
                "  mission tracking: {}",
                first_lines(&e.to_string())
            ));
        }
        if let Err(e) = self.run(crate::minimap_calls::FOLLOW_MINIMAP, "follow minimap") {
            self.log
                .push(format!("  minimap calls: {}", first_lines(&e.to_string())));
        }
        let saved = self.world.borrow().saved.clone();
        if let Some(text) = &saved {
            if let Err(e) = self.host.lua().globals().set("__m2_saved", text.as_str()) {
                self.log.push(format!("  load save: {e}"));
            }
            self.log.push(format!(
                "save: loading the scripts' save data, {} bytes",
                text.len()
            ));
        }
        let steps = [
            (
                "skip mode",
                "__m2_own_skip_mode = MrxCheatBootstrap.IsSkipModeEnabled\n\
                 MrxCheatBootstrap.IsSkipModeEnabled = function() return true end"
                    .to_owned(),
            ),
            ("bootstrap", format!("Scripts[\"{BOOTSTRAP:08x}\"].Init()")),
            // What the engine does when `Pg.LoadGame` said a save loads.
            (
                "load save",
                if saved.is_some() {
                    format!("Scripts[\"{BOOTSTRAP:08x}\"].LoadSingleton({LOAD_SAVED})")
                } else {
                    String::new()
                },
            ),
            // The callback MrxGuiBootstrap.SetOnGuiLoadedFunc registers.
            ("gui loaded", "MrxBootstrap._GuiLoaded()".to_owned()),
            ("hero activated", HERO_ACTIVATE.to_owned()),
        ];
        for (name, code) in steps {
            if code.is_empty() {
                continue;
            }
            if let Err(e) = self.run(&code, name) {
                self.log
                    .push(format!("  {name}: {}", first_lines(&e.to_string())));
            }
        }
        self.join_player();
        if saved.is_some() {
            self.world.borrow_mut().saved = None;
            let _ = self.host.lua().globals().set("__m2_saved", Value::Nil);
            // A save has no intro movies to skip, and in skip mode the
            // scripts don't move her to the save's place
            // (`MrxUtil.TeleportHeroesToLocations` only calls back).
            self.end_skip_mode();
        }
    }

    /// Turns the scripts' developer skip mode, which [`start`](Self::start)
    /// turns on so the intro movies end at once, off again once the movies
    /// wait for the game ([`hold_movies`](Self::hold_movies)): for the
    /// rest of play the scripts that ask (`MrxCheatBootstrap.
    /// IsSkipModeEnabled`) are told no. The scripts' own answer is logged,
    /// and their own function put back when it answers no.
    pub fn end_skip_mode(&mut self) {
        let ended = self
            .host
            .lua()
            .load(END_SKIP_MODE)
            .set_name("=end skip mode")
            .eval::<String>();
        self.log.push(match ended {
            Ok(own) => format!("skip mode: off after the start (the scripts' own: {own})"),
            Err(e) => format!("skip mode: {}", first_lines(&e.to_string())),
        });
    }

    /// Has the scripts' free support items reach the game
    /// ([`FOLLOW_FREEBIES`]); logs whether they can.
    pub fn follow_freebies(&mut self) {
        let followed = self
            .host
            .lua()
            .load(FOLLOW_FREEBIES)
            .set_name("=follow freebies")
            .eval::<bool>();
        self.log.push(match followed {
            Ok(true) => "free support items: followed (MrxSupportData.AddFreebie)".to_owned(),
            Ok(false) => "free support items: no MrxSupportData.AddFreebie to follow".to_owned(),
            Err(e) => format!("free support items: {}", first_lines(&e.to_string())),
        });
    }

    /// Has the game call the scripts' "player joined" callback for her,
    /// as the 360 does, once it is registered (off unless asked for).
    ///
    /// From the 360 code: the game state entered before the wait for
    /// streaming (0x8220EC98) queues a join record for local player 0,
    /// and the game update (0x82466F28, then 0x82467230) calls the
    /// callback `Player.SetPlayerJoinedCallback` kept, once there is one,
    /// with `(0, name, { iIndex, iUpgrade, iCostume }, true, 0)`: the
    /// three numbers are the profile's character, upgrade and costume
    /// (bytes +0x61..+0x63, what `Player.GetProfileCharacter`,
    /// `GetProfileUpgrade` and `GetProfileCostume` answer), and the last
    /// argument is always 0. `MrxPlayer.OnPlayerJoined` (from the script,
    /// 8d35cf13) then spawns her template, attaches and binds it, has her
    /// interface made, makes her an AI subject, watches for her death
    /// (`PlayerDied`), calls the current mission's `OnPlayerJoined` and
    /// posts `mpPlayerJoin`.
    ///
    /// Inferred: `iIndex` counts the heroes from 1 in the order of
    /// `MrxPlayer`'s own table (Mattias, Chris, Jennifer), because the
    /// script indexes that table with it; the profile's own numbering is
    /// not traced.
    ///
    /// Invented: her character stays the one the game made (the script's
    /// `Pg.Spawn` is answered with it, and she is not moved to the
    /// script's start point); `iUpgrade` is 0 (the port keeps no upgrade),
    /// so her base template is asked for; the name is the hero's (on the
    /// 360 a run-time string, untraced; the script only prints it); and
    /// the call is made when play starts, or on the first tick after the
    /// callback is registered, rather than on the 360's game state.
    pub fn set_script_join(&mut self, on: bool) {
        self.script_join = on;
    }

    /// Whether the joined callback has been called for her.
    pub fn player_joined(&self) -> bool {
        self.joined
    }

    /// Calls the joined callback for her, once, when the switch is on and
    /// the scripts have registered one.
    fn join_player(&mut self) {
        if !self.script_join || self.joined {
            return;
        }
        let lua = self.host.lua();
        let Some(callback) = crate::character_binding::joined_callback(lua) else {
            return;
        };
        self.joined = true;
        let (name, costume) = {
            let mut w = self.world.borrow_mut();
            w.joining = true;
            let name = w
                .player
                .and_then(|p| w.objects.get(&p))
                .map(|o| o.name.clone())
                .unwrap_or_default();
            (name, w.profile_costume)
        };
        let index = match name.to_ascii_lowercase().as_str() {
            "mattias" => Some(1),
            "chris" => Some(2),
            "jennifer" => Some(3),
            _ => None,
        };
        let result = lua.create_table().and_then(|profile| {
            if let Some(i) = index {
                profile.raw_set("iIndex", i)?;
            }
            profile.raw_set("iUpgrade", 0)?;
            profile.raw_set("iCostume", costume)?;
            callback.call::<()>((0, name.as_str(), profile, true, 0))
        });
        let asked = {
            let mut w = self.world.borrow_mut();
            w.joining = false;
            w.joined_template.clone()
        };
        let now = self.now;
        self.log.push(match result {
            Ok(()) => format!(
                "t={now:.1} player joined: the scripts' callback ran for {name} (template {})",
                asked.as_deref().unwrap_or("none asked for")
            ),
            Err(e) => format!(
                "t={now:.1} player joined: callback: {}",
                first_lines(&e.to_string())
            ),
        });
        self.settle("player joined");
    }

    /// Whether the game is paused, for the events that pass the game's
    /// time ([`crate::events::Events::set_game_paused`]).
    pub fn set_game_paused(&self, paused: bool) {
        self.events.set_game_paused(paused);
    }

    /// Whether the PDA is open and has stopped the game's time from the
    /// next [`Self::tick`] on. From the 360 code: the `PDA` state's enter
    /// (0x82213070) sets the flag the streaming wait sets (0x83133EEB) and
    /// its exit (0x822130A8) clears it, so the frame clock (0x82217EB0)
    /// gives the game no time: its timers and clocks stand. The real clock
    /// (0x82B7C730) runs on, and with it the interface, the posted events
    /// and the scripts that wait on them.
    pub fn set_pda_paused(&mut self, paused: bool) {
        if std::mem::replace(&mut self.pda_paused, paused) != paused {
            self.set_game_paused(paused);
            self.world.borrow_mut().vo.hold(paused);
        }
    }

    /// Advances game time by `dt` seconds: fires the events that are due
    /// and carries out what their callbacks asked for.
    pub fn tick(&mut self, dt: f64) {
        let mut lap = crate::tick_phases::Lap::start();
        self.now += dt;
        let now = self.now;
        let game_dt = if self.world_stopped() || self.pda_paused {
            0.0
        } else {
            dt
        };
        // What the world does by itself, which the streaming wait leaves
        // running here.
        let world_dt = if self.pda_paused { 0.0 } else { dt };
        self.join_player();
        {
            let mut w = self.world.borrow_mut();
            if self.pda_paused {
                w.vo.wait(dt);
            }
            w.honk_heard = (w.honk_heard - world_dt as f32).max(0.0);
            w.pursuit.clock.step(game_dt as f32);
            // No time scale yet: game and real time run together, but for
            // the streaming wait, when game time stands.
            w.clocks.step(game_dt as f32, dt as f32);
            // The score moves by itself: by its states' lengths, and by
            // the action level from those the game says are hostile and
            // aware of her ([`Self::set_hostile_aware`]).
            let decay = w.sound.hostility_decay_rate;
            let clocks = w.sys.timer_update_music.unwrap_or(true);
            let force = std::mem::take(&mut w.sound.force_action_transition);
            let draw = (now * 7919.0).fract() as f32;
            let aware = w.music.aware;
            if let Some(c) = w
                .music
                .update(world_dt as f32, decay, aware, clocks, force, || draw)
            {
                w.commands.push(c);
            }
        }
        // What the scripts killed since the last tick dies as anything
        // else does: its own script's `OnDeath` hears of it.
        lap.mark("lua: clocks and music");
        let killed = std::mem::take(&mut self.world.borrow_mut().script_killed);
        for guid in killed {
            self.object_hook(guid, ON_DEATH, death_args(guid));
        }
        // The waits the scripts ask for, `WaitForStreaming` and
        // `WaitForTether`, end as the 360's do ([`streamed_in`],
        // [`tethered`]), and the scripts hear that they did. Their
        // `STATE_WAITFORGAME` asks for no game state: `MrxState` completes
        // it itself at once.
        {
            let mut w = self.world.borrow_mut();
            let streaming = w.game_state.eq_ignore_ascii_case("WaitForStreaming");
            if streaming || w.game_state.eq_ignore_ascii_case("WaitForTether") {
                let first = self.streaming.map_or(0, |(u, _)| u);
                let (since, first) = *self.waiting_since.get_or_insert((now, first));
                let (updates, busy) = match self.streaming {
                    Some((u, busy)) => (u.wrapping_sub(first), busy),
                    None => (((now - since) * 60.0).round() as u32, false),
                };
                let done = if streaming {
                    streamed_in(updates, busy, w.wake_queue.len(), now - since)
                } else {
                    tethered(now - since)
                };
                if done {
                    self.log
                        .push(format!("t={now:.1} game state {} done", w.game_state));
                    w.enter_state("Game");
                    self.waiting_since = None;
                }
            }
        }
        lap.mark("lua: deaths and waits");
        self.log_gates();
        let scripted;
        {
            let mut w = self.world.borrow_mut();
            w.update_hibernation();
            lap.mark("lua: hibernation");
            w.tick_raw_clips(world_dt as f32);
            w.tick_fades(world_dt as f32);
            scripted = (
                std::mem::take(&mut w.script_spawns),
                std::mem::take(&mut w.script_removals),
            );
            let mut waves = std::mem::take(&mut w.heli_waves);
            waves.update(world_dt as f32, &mut *w);
            w.heli_waves = waves;
            // The 360 ticks skirmishes from its road population update
            // (0x822639A0); here, with the scripts' world each tick.
            if !self.pda_paused {
                let mut skirmishes = std::mem::take(&mut w.skirmishes);
                skirmishes.tick(&mut *w);
                w.skirmishes = skirmishes;
            }
        }
        // The object scripts of what the scripts spawned and removed
        // since the last tick ([`OBJECT_SCRIPTS`]).
        lap.mark("lua: clips, fades, waves, skirmishes");
        let (spawned, removed) = scripted;
        for (guid, script, data, load) in spawned
            .into_iter()
            .map(|(g, s, d)| (g, s, d, true))
            .chain(removed.into_iter().map(|(g, s)| (g, s, None, false)))
        {
            if let Some(Err(f)) = object_script(self.host.lua(), script, load, guid, data) {
                self.log.push(format!("  {f} (spawned {guid:#x})"));
            }
        }
        lap.mark("lua: object scripts made");
        if game_dt > 0.0 {
            let crossed = crate::trespass::update(&self.world);
            self.log
                .extend(crossed.iter().map(|l| format!("  t={now:.1} {l}")));
        }
        for t in self.events.take_trace() {
            self.log.push(format!("  t={:.1} event {t}", self.now));
        }
        let fired = self.events.update_shared_clocks(game_dt, dt, &self.world);
        lap.mark("lua: events");
        for e in fired {
            self.log.push(format!(
                "  t={now:.1} {} callback: {}",
                e.kind,
                first_lines(&e.error.to_string())
            ));
        }
        let alarms = use_alarms(&self.world, self.host.lua());
        lap.mark("lua: alarms");
        for e in alarms {
            self.log.push(format!("  t={now:.1} alarm: {e}"));
        }
        for kind in self.events.take_unhandled() {
            self.log.push(format!(
                "  t={now:.1} events: unhandled kind {kind} (its events never fire)"
            ));
        }
        self.check_boundary(now);
        lap.mark("lua: boundary");
        for e in crate::api::answer_asset_loads(&self.world) {
            self.log.push(format!(
                "  t={now:.1} asset load callback: {}",
                first_lines(&e.to_string())
            ));
        }
        for e in crate::api::answer_drop_tests(&self.world) {
            self.log.push(format!(
                "  t={now:.1} drop zone callback: {}",
                first_lines(&e.to_string())
            ));
        }
        lap.mark("lua: asset loads and drop tests");
        for (cue, error) in crate::vo::show_subtitles(&self.world, self.host.lua(), now) {
            self.log.push(match error {
                None => format!("  t={now:.1} subtitle {cue}: put up"),
                Some(e) => format!(
                    "  t={now:.1} subtitle {cue}: cannot be shown: {}",
                    first_lines(&e.to_string())
                ),
            });
        }
        let ended = crate::vo::update(&self.world, self.host.lua(), now);
        for (cue, state, error) in ended {
            // What became of the line: it ended, or was refused
            // ("failed") or cut off ("cancel"), as its callback is told.
            let what = match state {
                "complete" => "ended".to_owned(),
                "failed" => "refused (failed)".to_owned(),
                state => format!("cut off ({state})"),
            };
            self.log.push(match error {
                None => format!("  t={now:.1} line {cue} {what}"),
                Some(e) => format!(
                    "  t={now:.1} line {cue} {what}; callback: {}",
                    first_lines(&e.to_string())
                ),
            });
        }
        if self.fade.is_none() {
            match self
                .host
                .lua()
                .load(FADE)
                .set_name("=m2 fade")
                .into_function()
            {
                Ok(f) => self.fade = Some(f),
                Err(e) => self.log.push(format!(
                    "  t={now:.1} fade: {}",
                    first_lines(&e.to_string())
                )),
            }
        }
        let faded = self.fade.as_ref().map(|f| f.call::<f32>((dt, FADE_WIPE)));
        match faded.unwrap_or(Ok(self.black)) {
            Ok(b) => {
                if (b >= 1.0) != (self.black >= 1.0) {
                    self.log.push(format!(
                        "  t={now:.1} screen {}",
                        if b >= 1.0 { "black" } else { "fading in" }
                    ));
                }
                self.black = b;
            }
            Err(e) => self.log.push(format!(
                "  t={now:.1} fade: {}",
                first_lines(&e.to_string())
            )),
        }
        lap.mark("lua: voice and fade");
        self.settle(&format!("t={now:.1}"));
        lap.mark("lua: settle (threads resumed)");
    }

    /// How black the scripts' fade has the screen, 0 to 1.
    pub fn black(&self) -> f32 {
        self.black
    }

    /// Tells the boundary callback when the player leaves the play area
    /// (zone `"out"`, `"enter"`) or comes back (`"exit"`). The player is
    /// out when inside none of the boundaries the game can place.
    fn check_boundary(&mut self, now: f64) {
        let call = {
            let mut w = self.world.borrow_mut();
            let Some(f) = w.boundary_callback.clone() else {
                return;
            };
            // While a state change holds her (the black screen as a
            // contract loads, `MrxState`), she is still at the last spot
            // and about to be placed: not a real exit.
            if w.invincible
                .get(&PLAYER)
                .is_some_and(|r| r.contains("MrxState"))
            {
                return;
            }
            // An exclusion region (`WifVzBoundary.EnableExclusionBoundary`:
            // `Boundary_ALHQ_Exclusion`, the Allied HQ while it is shut to
            // her) is out of bounds inside it, the others outside them.
            let (mut found, mut excluded) = (Vec::new(), false);
            for &b in &w.boundaries {
                let Some(inside) = crate::events::World::inside(&*w, PLAYER, b) else {
                    continue;
                };
                if w.objects.get(&b).is_some_and(|o| is_exclusion(&o.name)) {
                    excluded |= inside;
                } else {
                    found.push(inside);
                }
            }
            let out = excluded || (!found.is_empty() && !found.contains(&true));
            if out == w.outside {
                return;
            }
            w.outside = out;
            (f, if out { "enter" } else { "exit" })
        };
        let (f, event) = call;
        self.log
            .push(format!("  t={now:.1} play area: out {event}"));
        if let Err(e) = f.call::<()>((mlua::Value::Nil, "out", event)) {
            self.log.push(format!(
                "  t={now:.1} boundary callback: {}",
                first_lines(&e.to_string())
            ));
        }
    }

    /// The game is playing scripted line `id` (a [`Command::Say`]), which
    /// lasts `seconds`.
    pub fn line_length(&mut self, id: u32, seconds: f64) {
        self.world.borrow_mut().vo.set_length(id, seconds);
    }

    /// Starts a hijack as the engine does when the player takes a
    /// vehicle at its hijack entrance: script `script` (`hijack_m1a2`'s
    /// name hash; see `m2_engine::hijack`) loads its clips (`Init`) and
    /// plays `StartHijack(hijacker, crewman, "d", vehicle)`. False if the
    /// script refused or failed (the failure is logged).
    pub fn start_hijack(&mut self, hijacker: u32, crewman: u32, vehicle: u32, script: u32) -> bool {
        use crate::events::guid_value;
        // The caller tells what is down from here on.
        self.world.borrow_mut().hijack.forget_held();
        let run = || -> mlua::Result<bool> {
            let scripts: mlua::Table = self.host.lua().globals().get("Scripts")?;
            let Some(s) = scripts.get::<Option<mlua::Table>>(format!("{script:08x}"))? else {
                return Ok(false);
            };
            let Some(start) = s.get::<Option<mlua::Function>>("StartHijack")? else {
                return Ok(false);
            };
            if let Some(init) = s.get::<Option<mlua::Function>>("Init")? {
                init.call::<()>(())?;
            }
            let started: mlua::Value = start.call((
                guid_value(hijacker),
                guid_value(crewman),
                "d",
                guid_value(vehicle),
            ))?;
            Ok(matches!(started, mlua::Value::Boolean(true)))
        };
        let started = run();
        self.settle("hijack");
        match started {
            Ok(b) => b,
            Err(e) => {
                self.log.push(format!(
                    "  hijack {script:08x}: {}",
                    first_lines(&e.to_string())
                ));
                false
            }
        }
    }

    /// `hijacker`'s failed hijack is over though its script never called
    /// `Vehicle.HijackAbortDone`: what it still waits for is dropped, or it
    /// would break into the next one. Invented: in the original those
    /// events run on (`tankhijack` can leave a second failure waiting).
    pub fn forget_hijack(&mut self, hijacker: u32) {
        self.world.borrow_mut().hijack.current = None;
        self.events.drop_hijack(hijacker);
    }

    /// Spawns a template (`"M1A2"`) into the scripts' world as the
    /// scripts' `Pg.Spawn` does, facing north; its guid.
    pub fn spawn(&mut self, template: &str, at: [f32; 3]) -> Option<u32> {
        let v: mlua::Value = self
            .host
            .lua()
            .load(format!(
                "return Pg.Spawn({template:?}, {}, {}, {}, 0)",
                at[0], at[1], at[2]
            ))
            .eval()
            .ok()?;
        crate::events::as_guid(&v)
    }

    /// The minigames waiting on the player's pad (a hijack's prompts).
    pub fn minigames(&self) -> Vec<crate::hijack::Minigame> {
        self.events.minigames()
    }

    /// The player pressed a pad button, or started or stopped holding it
    /// (`crate::hijack::BUTTONS` numbers).
    pub fn press(&mut self, button: u32) {
        let now = self.events.now();
        self.world.borrow_mut().hijack.press(button, now);
    }

    /// Offers witness `reporter` to the faction manager as his faction's
    /// reporter, with his tally against her: true if he reports, false if
    /// it turned him down or no manager listens.
    pub fn begin_report(&mut self, reporter: u32, tally: m2_engine::infractions::Tally) -> bool {
        {
            let mut w = self.world.borrow_mut();
            if w.reports.callback.is_none() {
                return false;
            }
            w.reports.offer(reporter, tally);
        }
        if let Err(e) = crate::report::tell(&self.world, reporter, 0) {
            self.world.borrow_mut().printed.push(format!("report: {e}"));
        }
        self.world
            .borrow()
            .reports
            .reporting
            .contains_key(&reporter)
    }

    /// A reporter's tally as it stands now (`GetInfractions` reads it).
    pub fn update_report_tally(&mut self, reporter: u32, tally: m2_engine::infractions::Tally) {
        self.world.borrow_mut().reports.update(reporter, tally);
    }

    /// Reporter `reporter` got through and is reporting (state 1): the
    /// faction manager starts its reporting display, whose timer ends it
    /// (`FinishedReporting`, then `Report.Completed`).
    pub fn report_through(&mut self, reporter: u32) {
        if let Err(e) = crate::report::tell(&self.world, reporter, 1) {
            self.world.borrow_mut().printed.push(format!("report: {e}"));
        }
    }

    /// Reporter `reporter` was stopped (killed) before the manager was
    /// done with him (state 2): his report is lost.
    pub fn stop_report(&mut self, reporter: u32) {
        if let Err(e) = crate::report::tell(&self.world, reporter, 2) {
            self.world.borrow_mut().printed.push(format!("report: {e}"));
        }
        let mut w = self.world.borrow_mut();
        if w.reports.reporting.remove(&reporter).is_some() {
            w.reports.ended.push((reporter, false));
        }
    }

    /// Reporters the manager finished with since the last call, each with
    /// whether he reported.
    pub fn take_report_ends(&mut self) -> Vec<(u32, bool)> {
        self.world.borrow_mut().reports.take_ended()
    }

    /// Whether the score is in a state a radio may take over from: the
    /// radios' own (`Sound.SetSourceMusic`) or one the scripts named
    /// (`AddSourceMusicEntryState`: `none`, `silence` and `explore`).
    /// 0x82362E30. No state asked for yet counts as `none`.
    pub fn radio_may_play(&self) -> bool {
        let w = self.world.borrow();
        let state = match w.music.state() {
            "" => "none",
            s => s,
        };
        let state = m2_assets::name_hash(state);
        w.misc.source_music == Some(state) || w.init.music_entry_states.contains(&state)
    }

    /// The score's state, for a radio to keep as it begins; none asked
    /// for yet counts as `none`, as in [`Self::radio_may_play`].
    pub fn music_state(&self) -> String {
        match self.world.borrow().music.state() {
            "" => "none".to_owned(),
            s => s.to_owned(),
        }
    }

    /// Puts the score back in `state` as a radio is left
    /// ([`crate::music::Music::restore`]). The cue is returned, and queued
    /// as a command too: it then lands after any queued before it, and
    /// before any the scripts ask for next.
    pub fn restore_music(&self, state: &str) -> Option<String> {
        let mut w = self.world.borrow_mut();
        let cue = w.music.restore(state);
        w.commands.push(Command::Music(cue.clone()));
        cue
    }

    /// How many states the scripts asked the score for
    /// ([`crate::music::Music::asks`]).
    pub fn music_asks(&self) -> u32 {
        self.world.borrow().music.asks()
    }

    /// The cues of the radio playlist with name hash `hash`, as the
    /// scripts filled it ([`crate::music::Music::playlist`]).
    pub fn playlist(&self, hash: u32) -> Vec<String> {
        self.world.borrow().music.playlist(hash).to_vec()
    }

    /// The fight the scripts' pursuit set off ran out (the game's
    /// soldiers stop chasing her); the engine's own pursuit
    /// ([`crate::api::PursuitClock`]) runs out by its clock.
    pub fn pursuit_over(&mut self) {
        let mut w = self.world.borrow_mut();
        w.pursuit.level = 0;
        w.pursuit.faction = None;
    }

    /// Whether character `guid` swims (`Human.IsSwimming`).
    pub fn set_swimming(&mut self, guid: u32, on: bool) {
        let mut w = self.world.borrow_mut();
        if on {
            w.swimming.insert(guid);
        } else {
            w.swimming.remove(&guid);
        }
    }

    /// Whether aircraft `guid` is in the air (`Vehicle.IsFlying`).
    pub fn set_flying(&mut self, guid: u32, flying: bool) {
        self.world.borrow_mut().hijack.set_flying(guid, flying);
    }

    /// Where `guid`'s hardpoint (`hp_seat_lt`, a node of its model, by
    /// name hash) is in the world now; hijacks set off their explosions
    /// there.
    pub fn set_hardpoint(&mut self, guid: u32, name: u32, at: [f32; 3]) {
        self.world.borrow_mut().hijack.set_hardpoint(guid, name, at);
    }

    /// The way that hardpoint faces (radians, as an object's yaw), for
    /// what the scripts put on it (`Object.SetTransformToObject`).
    pub fn set_hardpoint_yaw(&mut self, guid: u32, name: u32, yaw: Option<f32>) {
        let mut w = self.world.borrow_mut();
        w.hijack.set_hardpoint_yaw(guid, name, yaw);
    }

    /// `guid`'s mass as its physics reports it, kg (`Object.GetMass`),
    /// or `None` once it has none.
    pub fn set_mass(&mut self, guid: u32, mass: Option<f32>) {
        let mut w = self.world.borrow_mut();
        match mass {
            Some(m) => w.masses.insert(guid, m),
            None => w.masses.remove(&guid),
        };
    }

    /// What `cargo` hangs on: the carrier whose winch has it
    /// (`Object.IsWinched`), or none.
    pub fn set_winched(&mut self, cargo: u32, carrier: Option<u32>) {
        self.world.borrow_mut().set_winch(cargo, carrier);
    }

    /// `guid` (a helicopter) has a winch in this state (0 retracted, 1
    /// deployed, 2 deploying, 3 retracting: `Object.GetWinchState`), or
    /// none.
    pub fn set_winch(&mut self, guid: u32, state: Option<u8>) {
        let mut w = self.world.borrow_mut();
        match state {
            Some(s) => w.winches.insert(guid, s),
            None => w.winches.remove(&guid),
        };
    }

    pub fn hold(&mut self, button: u32, down: bool) {
        let now = self.events.now();
        self.world.borrow_mut().hijack.hold(button, down, now);
    }

    /// The prompt (`[ContextAction.Subdue]`) of the context action offered
    /// beside `guid`, if one is.
    pub fn context_text(&self, guid: u32) -> Option<String> {
        self.world
            .borrow()
            .context_actions
            .get(&guid)
            .map(|a| a.text.clone())
    }

    /// Character `holder` did `what` (`"Equip"`, `"Stow"`, `"Drop"`) with
    /// `weapon`, for the scripts' `WeaponEvent` events.
    pub fn weapon_event(&mut self, holder: u32, what: &str, weapon: u32) {
        let did = Message::Weapon((holder, what.to_owned(), weapon));
        self.world.borrow_mut().queues.post(did);
    }

    /// Object `guid` now moves at `speed` m/s, for `Object.GetVelocity`.
    pub fn set_speed(&mut self, guid: u32, speed: f32) {
        self.world.borrow_mut().speeds.insert(guid, speed);
    }

    /// Character `guid` is now in human state `state` (`Stance.Action`:
    /// `KnockedDown.Idle`), for the scripts' `HumanStateTransition` events.
    pub fn set_human_state(&mut self, guid: u32, state: &str) {
        let mut w = self.world.borrow_mut();
        let from = w
            .human_states
            .insert(guid, state.to_owned())
            .unwrap_or_else(|| "Upright.Idle".to_owned());
        if from != state {
            let change = Message::State((guid, from, state.to_owned()));
            w.queues.post(change);
        }
    }

    /// Character `carrier` now carries `carried` (or nobody), for
    /// `Human.IsCarrying`.
    pub fn set_carrying(&mut self, carrier: u32, carried: Option<u32>) {
        let mut w = self.world.borrow_mut();
        match carried {
            Some(c) => w.carrying.insert(carrier, c),
            None => w.carrying.remove(&carrier),
        };
    }

    /// A character's action (a [`crate::hijack::HijackCommand::State`]
    /// key) played to its end.
    pub fn action_finished(&mut self, guid: u32) {
        let mut w = self.world.borrow_mut();
        if w.hijack.action_finished(guid) {
            w.queues.post(Message::ActionDone(guid));
        }
    }

    /// Game time so far.
    pub fn now(&self) -> f64 {
        self.now
    }

    /// Moves the player (and anything it rides in).
    pub fn put_player(&mut self, at: [f32; 3]) {
        let mut w = self.world.borrow_mut();
        let vehicle = w.objects.get(&PLAYER).and_then(|o| *o.vehicle);
        for g in [Some(PLAYER), vehicle].into_iter().flatten() {
            if let Some(o) = w.objects.get_mut(&g) {
                *o.position = at;
                o.rotation = None;
            }
        }
    }

    /// Puts the player at the controls of a vehicle (or out of one, with
    /// `None`): seat events fire on the next tick.
    pub fn ride(&mut self, vehicle: Option<u32>) {
        match vehicle {
            Some(v) => self.ride_in(v, None, None),
            None => {
                let mut w = self.world.borrow_mut();
                if let Some(o) = w.objects.get_mut(&PLAYER)
                    && o.vehicle.is_some()
                {
                    o.not_driving = false;
                    w.set_aboard(PLAYER, None);
                }
            }
        }
    }

    /// Puts the player in `vehicle`, in the seat named `seat` (its
    /// `SeatLink` `Name`, hashed; none: the driver's), unless she rides it
    /// already. With `through`, she sat down in that seat first and moved
    /// over to `seat` from it (hero.lua's `EnterPassengerCallback`), and
    /// the events are told both, as the 360 posts them.
    pub fn ride_in(&mut self, vehicle: u32, seat: Option<u32>, through: Option<u32>) {
        let mut w = self.world.borrow_mut();
        if (w.objects.get(&PLAYER)).is_none_or(|o| o.vehicle == Some(vehicle)) {
            return;
        }
        w.give_seats(vehicle);
        let named = |w: &ScriptWorld, name: Option<u32>| {
            name.and_then(|n| w.seats.of(vehicle).find(|(_, s)| s.name == n))
                .map(|(g, s)| (g, s.params.driver))
        };
        let to = named(&w, seat);
        let through = through.filter(|_| to.is_some());
        let first = named(&w, through).or(to);
        let not_driving = first.is_some_and(|(_, driver)| !driver);
        w.seat_named(PLAYER, vehicle, not_driving, through.or(seat));
        if let (Some(_), Some((g, driver))) = (through, to) {
            let _ = w.move_over(PLAYER, g, |seats| {
                seats.sit(PLAYER, vehicle, seat, driver);
                Ok::<(), ()>(())
            });
        }
    }

    /// Puts the player in `vehicle` as a passenger (the scripts'
    /// helicopter its own pilot flies): seat events fire on the next tick,
    /// and `Vehicle.GetDriver` still answers its pilot, not her.
    pub fn ride_as_passenger(&mut self, vehicle: u32) {
        let mut w = self.world.borrow_mut();
        if let Some(o) = w.objects.get_mut(&PLAYER)
            && o.vehicle != Some(vehicle)
        {
            o.not_driving = true;
            w.set_aboard(PLAYER, Some(vehicle));
        }
    }

    /// Character `guid` is put in vehicle `vehicle` (a prisoner loaded
    /// into the extraction helicopter): seat events fire on the next tick.
    pub fn seat_in(&mut self, guid: u32, vehicle: u32) {
        self.world.borrow_mut().put_aboard(guid, vehicle);
    }

    /// Character `guid` gets out of whatever they ride (a follower out of
    /// her vehicle).
    pub fn unseat(&mut self, guid: u32) {
        let mut w = self.world.borrow_mut();
        w.set_aboard(guid, None);
    }

    /// The objects carrying label `label` (`ExtractionHelicopter`), and
    /// where each is.
    pub fn labelled(&self, label: &str) -> Vec<(u32, [f32; 3])> {
        use crate::events::World;
        let w = self.world.borrow();
        w.labelled(label)
            .into_iter()
            .filter_map(|g| Some((g, *w.objects.get(&g)?.position)))
            .collect()
    }

    /// The points of path entity `guid` in the world ([`Entity::path`]),
    /// of whichever layer names it; empty if none does.
    pub fn path(&self, guid: u32) -> &[[f32; 3]] {
        self.layers
            .values()
            .flatten()
            .find(|e| e.guid == guid && !e.path.is_empty())
            .map_or(&[], |e| e.path.as_slice())
    }

    /// Vehicle `guid` sank: its `VehicleSinking` physics event (the
    /// scripts' `ObjectPhysicsEvent`), which the 360 sends once
    /// (0x821A7608, [`m2_engine::durability::Buoyancy`]).
    pub fn vehicle_sinking(&mut self, guid: u32) {
        let mut w = self.world.borrow_mut();
        if w.sunk.insert(guid) {
            w.queues.post(Message::Physics(guid, "vehiclesinking"));
        }
    }

    /// Logs what a friendly faction gate has to go on as she comes within
    /// [`GATE_SEEN`] of it, and again as she gets in or out of a vehicle,
    /// honks or gains or loses her disguise there: for a play test to tell why
    /// one stayed shut. The script decides; `Object.OpenGate` is logged as the
    /// game carries it out.
    fn log_gates(&mut self) {
        let (guids, how) = {
            let w = self.world.borrow();
            let Some(her) = w.objects.get(&PLAYER) else {
                return;
            };
            let at = Vec3::from(*her.position);
            let near: Vec<u32> = (w.gates.iter())
                .copied()
                .filter(|g| {
                    w.objects
                        .get(g)
                        .is_some_and(|o| at.distance(Vec3::from(*o.position)) <= GATE_SEEN)
                })
                .collect();
            let how = AtGate {
                riding: *her.vehicle,
                heard: w.honk_heard > 0.0,
                disguised: w.is_disguised(),
            };
            (near, how)
        };
        self.gates_by.retain(|g, _| guids.contains(g));
        for g in guids {
            if self.gates_by.insert(g, how) == Some(how) {
                continue;
            }
            let line = self.gate_line(g, how);
            self.log.push(line);
        }
    }

    fn gate_line(&self, gate: u32, how: AtGate) -> String {
        let (name, faction, health, most, invincible, ride, places, known) = {
            let w = self.world.borrow();
            let Some(o) = w.objects.get(&gate) else {
                return format!("gate {gate:#x}: gone");
            };
            // What she rides, and how her disguise in it stands.
            let ride = how.riding.map(|v| {
                let (name, faction) = w.objects.get(&v).map_or(("gone", None), |v| {
                    (v.name.as_str(), gate_faction(v).map(|f| f.0))
                });
                let level = w.disguise.map_or(0.0, |d| d.0);
                format!(
                    "; her vehicle {name}, faction {}, disguise {} at {level:.0}",
                    faction.unwrap_or("none"),
                    if how.disguised { "holds" } else { "off" },
                )
            });
            // The named regions it stands in, whose names the game shows.
            let mut places: Vec<String> = (w.localized.iter())
                .filter(|(r, _)| crate::events::World::inside(&*w, gate, **r) == Some(true))
                .map(|(r, k)| {
                    let name = w.objects.get(r).map_or("", |o| o.name.as_str());
                    format!("{name} [{k:#010x}]")
                })
                .collect();
            places.sort_unstable();
            let invincible: Vec<String> = (w.invincible.get(&gate))
                .map(|r| r.iter().cloned().collect())
                .unwrap_or_default();
            (
                o.name.clone(),
                gate_faction(o),
                o.health,
                o.max_health,
                invincible,
                ride.unwrap_or_default(),
                places,
                w.disguised_for_gate(gate),
            )
        };
        let how = match (how.riding.is_some(), how.heard, known) {
            (false, ..) => "on foot",
            (true, true, _) => "in a vehicle, honk heard",
            (true, false, true) => {
                "in a vehicle, disguised as its faction (the gate sees her without a honk)"
            }
            (true, false, false) => "in a vehicle, no honk heard (the gate does not see her)",
        };
        let layer = (self.layers.iter())
            .find(|(_, l)| l.iter().any(|e| e.guid == gate))
            .map_or("none", |(name, _)| name.as_str());
        // Its script's instance, whatever it keeps there (its lock among
        // it): the script's own field names, unread here.
        let script = self
            .lua()
            .load(
                r#"
                local gate, abbrev = ...
                local out = {}
                local m = rawget(_G, "MrxFactionManager")
                if type(m) == "table" and abbrev then
                  local ok, a = pcall(m.GetAttitudeLabel, abbrev, "Pmc")
                  if ok and type(a) == "table" then a = a.sLabel end
                  local ok2, can = pcall(m.IsAttitudeMutable, abbrev)
                  out[#out + 1] = "attitude to the PMC " .. tostring(ok and a)
                    .. ", mutable " .. tostring(ok2 and can)
                end
                local s = rawget(_G, "friendlygate")
                local t = type(s) == "table" and type(s._tGates) == "table" and s._tGates[gate]
                if type(t) == "table" then
                  local fields = {}
                  for k, v in pairs(t) do
                    fields[#fields + 1] = _tostring(k) .. "=" .. _tostring(v)
                  end
                  table.sort(fields)
                  out[#out + 1] = "script's " .. table.concat(fields, " ")
                else
                  out[#out + 1] = "script's entry " .. _tostring(t)
                end
                return table.concat(out, "; ")
                "#,
            )
            .call::<String>((crate::events::guid_value(gate), faction.map(|f| f.1)))
            .unwrap_or_else(|e| format!("script unread: {e}"));
        format!(
            "gate {gate:#x} ({name}): she is by it {how}{ride}; faction {}; health {health:.0} of \
             {most:.0}; invincible {invincible:?}; {script}; layer {layer}; in {places:?}",
            faction.map_or("none", |f| f.0),
        )
    }

    /// She honked: the friendly faction gates hear it for
    /// [`api::HONK_HEARD`] seconds.
    pub fn honk(&mut self) {
        self.world.borrow_mut().honk_heard = api::HONK_HEARD;
    }

    /// Reports where an object is in play (a vehicle that was driven or
    /// pushed about).
    /// Sets the world box round `guid`'s collision (lowest corner, then
    /// highest) the scripts' area searches meet it by
    /// ([`ScriptWorld::bounds`](crate::api::ScriptWorld::bounds)).
    pub fn set_bounds(&mut self, guid: u32, lo: [f32; 3], hi: [f32; 3]) {
        self.world.borrow_mut().bounds.insert(guid, (lo, hi));
    }

    pub fn place(&mut self, guid: u32, at: [f32; 3], yaw: f32) {
        let mut w = self.world.borrow_mut();
        if let Some(o) = w.objects.get_mut(&guid) {
            *o.position = at;
            o.yaw = yaw;
            o.rotation = None;
        } else if let Some(e) = w.entities.get_mut(&guid) {
            // A layer's entity no script has made an object of yet (a
            // truck's rum jugs riding on it): where the scripts' area
            // searches find it.
            *e = at;
        }
    }

    /// Leaves deliveries to the game: an `Ai.Deliver` order, and a
    /// support helicopter's landing (an `Ai.Goal` [`LAND`]), stay a
    /// [`Command::Goal`] for it to fly, and it reports the arrival with
    /// [`arrived`](Self::arrived). Without this they arrive as soon as
    /// they are ordered.
    pub fn fly_deliveries(&mut self) {
        self.flown = true;
    }

    /// Reports that `guid` (a delivery's pilot, a person sent somewhere,
    /// the player) reached `at`, its AI goal's place: any cargo is let go
    /// there and the scripts hear of it ([`api::arrived`]); what they do
    /// about it is carried out at once.
    pub fn arrived(&mut self, guid: u32, at: [f32; 3]) {
        self.log
            .push(format!("t={:.1} {guid:#x} arrived at {at:?}", self.now));
        for e in api::arrived(&self.world, guid, at) {
            self.log
                .push(format!("  goal callback: {}", first_lines(&e.to_string())));
        }
        self.settle(&format!("t={:.1}, delivered", self.now));
    }

    /// Reports that `guid`'s AI goal ended without a place to arrive at
    /// (a `PathMove` driven to its end, or given up on): its callbacks run
    /// with 1 for done or 0 for failed ([`api::goal_ended`]), and what the
    /// scripts do about it is carried out at once.
    pub fn goal_ended(&mut self, guid: u32, done: bool) {
        self.log.push(format!(
            "t={:.1} {guid:#x}'s goal {}",
            self.now,
            if done { "done" } else { "failed" }
        ));
        for e in api::goal_ended(&self.world, guid, done) {
            self.log
                .push(format!("  goal callback: {}", first_lines(&e.to_string())));
        }
        self.settle(&format!("t={:.1}, goal ended", self.now));
    }

    /// Reports that `guid`'s `Follow` role ended for `reason`
    /// ([`crate::follow_role`]): its callback runs ([`api::role_ended`]),
    /// and what the scripts do about it is carried out at once.
    pub fn role_ended(&mut self, guid: u32, reason: &str) {
        self.log.push(format!(
            "t={:.1} {guid:#x}'s follow role ends: {reason}",
            self.now
        ));
        for e in api::role_ended(&self.world, self.host.lua(), guid, reason) {
            self.log
                .push(format!("  role callback: {}", first_lines(&e.to_string())));
        }
        self.settle(&format!("t={:.1}, role ended", self.now));
    }

    /// The support catalogue as the scripts hold it now, with her stock
    /// of each item ([`crate::support`]).
    pub fn support_items(&self) -> Vec<crate::support::SupportItem> {
        crate::support::items(self.host.lua()).unwrap_or_default()
    }

    /// Who has joined her PMC and what that lets her call in
    /// ([`crate::support::recruits`]).
    pub fn recruits(&self) -> mlua::Result<crate::support::Recruits> {
        crate::support::recruits(self.host.lua())
    }

    /// Her cash and fuel as the scripts hold them (`MrxPmc.GetCashQty`,
    /// `GetFuelQty`; the cash is the engine's, `Player.GetCash`).
    pub fn resources(&self) -> (f64, f64) {
        let lua = self.host.lua();
        let get = |f: &str| {
            lua.globals()
                .get::<Table>("MrxPmc")
                .and_then(|m| m.get::<Function>(f))
                .and_then(|f| f.call::<Option<f64>>(()))
                .ok()
                .flatten()
        };
        let cash = get("GetCashQty").unwrap_or(f64::from(self.world.borrow().cash));
        (cash, get("GetFuelQty").unwrap_or(0.0))
    }

    /// Gives her `cash` (taken, if less than 0) and `fuel` as the scripts
    /// do (`MrxPmc.AddCashQty`, which clamps it and tells the HUD and the
    /// stats, with `reason`, a string key such as `"[Generic.Pickups]"`;
    /// `AddFuelQty`, which stops at her tanks' capacity).
    pub fn give_resources(&mut self, cash: f64, fuel: f64, reason: &str) {
        let code = format!(
            "if {cash} ~= 0 then MrxPmc.AddCashQty({cash}, nil, {reason:?}) end \
             if {fuel} ~= 0 then MrxPmc.AddFuelQty({fuel}) end"
        );
        if let Err(e) = self.run(&code, "give resources") {
            self.log
                .push(format!("  give resources: {}", first_lines(&e.to_string())));
        }
    }

    /// The scripts' own save data now, as Lua text
    /// ([`crate::savedata::generate`]).
    /// What the pause screen tells the engine as it opens
    /// (`_GuiInternal.SetFlashPauseMenu`, from the 360 code `0x82322D50`):
    /// the progress the next save is stamped with, kept as
    /// `Sys.RequestAutosave` keeps it ([`crate::save_record::pause_stamp`]).
    /// The port's pause menu runs its movie on the HUD's thread, so the
    /// mission's scripts are asked here for the same values.
    pub fn stamp_pause(&mut self) -> Result<crate::save_record::AutosaveInfo, MissionError> {
        let info = crate::save_record::pause_stamp(self.host.lua())?;
        self.world.borrow_mut().autosave_info = info.clone();
        Ok(info)
    }

    pub fn save_data(&self) -> Result<String, MissionError> {
        Ok(crate::savedata::generate(self.host.lua(), BOOTSTRAP)?)
    }

    /// Where the story stands, as the scripts say
    /// ([`crate::savedata::CONTRACTS`]): the contracts done, the one
    /// active, and those on offer.
    pub fn contracts(&self) -> Result<crate::savedata::Contracts, MissionError> {
        Ok(crate::savedata::contracts(self.host.lua())?)
    }

    /// Opens faction `faction`'s shop (`MrxFactionManager`'s keys: `"All"`,
    /// `"Chi"`, `"Gur"`, `"Pir"`, `"Oil"`, `"Pmc"`) as its
    /// contact's menu does ([`crate::shop::OPEN`]); read it with
    /// [`shop`](Self::shop). Whether it came up.
    pub fn open_shop(&mut self, faction: &str) -> bool {
        let lua = self.host.lua();
        let opened = lua.globals().set("__m2_faction", faction).and_then(|()| {
            lua.load(crate::shop::OPEN)
                .set_name("=open shop")
                .eval::<bool>()
        });
        let opened = match opened {
            Ok(o) => o,
            Err(e) => {
                self.log
                    .push(format!("  open shop: {}", first_lines(&e.to_string())));
                false
            }
        };
        self.settle(&format!("t={:.1}, shop {faction}", self.now));
        opened
    }

    /// The shop the scripts have up, as they filled it.
    pub fn shop(&self) -> crate::shop::Shop {
        crate::shop::Shop::read(self.host.lua()).unwrap_or_default()
    }

    /// Buys `quantity` of shop item `id` as the shop's own selection does
    /// (the scripts' callback, `MrxShop._ShopSelection`): whether they
    /// sold it.
    pub fn buy(&mut self, id: &str, quantity: u32) -> bool {
        let lua = self.host.lua();
        let bought = lua
            .globals()
            .get::<Table>("__m2_shop")
            .and_then(|s| s.get::<Function>("fCallback"))
            .and_then(|f| f.call::<Value>((id, quantity)));
        let bought = match bought {
            Ok(v) => !matches!(v, Value::Nil | Value::Boolean(false)),
            Err(e) => {
                self.log
                    .push(format!("  buy {id}: {}", first_lines(&e.to_string())));
                false
            }
        };
        self.log.push(format!(
            "t={:.1} shop: {quantity} {id} bought: {bought}",
            self.now
        ));
        self.settle(&format!("t={:.1}, bought {id}", self.now));
        bought
    }

    /// Closes the shop as the player leaving it does: the scripts' close
    /// callback, then `MrxShop.Close`.
    pub fn close_shop(&mut self) {
        let code = "local s = __m2_shop \
                    if s and s.open and type(s.fClose) == 'function' then s.fClose() end \
                    if __m2_shop and __m2_shop.open then MrxShop.Close() end";
        if let Err(e) = self.run(code, "close shop") {
            self.log
                .push(format!("  close shop: {}", first_lines(&e.to_string())));
        }
    }

    /// Adds `count` of support item `key` to her stockpile, and cash and
    /// fuel, as a purchase or a find would (`MrxPmc.AddSupportQty`,
    /// `AddCashQty`, `AddFuelQty`).
    pub fn stock_support(&mut self, key: &str, count: i32, cash: f64, fuel: f64) {
        let code = format!(
            "MrxPmc.AddSupportQty({key:?}, {count}) MrxPmc.AddCashQty({cash}) MrxPmc.AddFuelQty({fuel})"
        );
        if let Err(e) = self.run(&code, "stock support") {
            self.log
                .push(format!("  stock support: {}", first_lines(&e.to_string())));
        }
    }

    /// The recruit support item `key` waits for, if they are out
    /// ([`crate::support::busy_recruit`]).
    pub fn busy_recruit(&self, key: &str) -> Option<String> {
        crate::support::busy_recruit(self.host.lua(), key).unwrap_or(None)
    }

    /// Calls support item `key` in for the player, as the PDA and the
    /// support menu do ([`crate::support::CALL_IN`]): her designator for
    /// it comes as [`Command::EquipDesignator`]. Whether the scripts took
    /// the call.
    pub fn use_support(&mut self, key: &str) -> bool {
        let lua = self.host.lua();
        let owner = self.world.borrow().player.map(crate::events::guid_value);
        let set = lua.globals().set("__m2_key", key).and_then(|()| {
            lua.globals()
                .set("__m2_owner", owner.unwrap_or(mlua::Value::Nil))
        });
        let took = set.and_then(|()| {
            lua.load(crate::support::CALL_IN)
                .set_name("=call in support")
                .eval::<bool>()
        });
        let took = match took {
            Ok(t) => t,
            Err(e) => {
                self.log
                    .push(format!("  call in {key}: {}", first_lines(&e.to_string())));
                false
            }
        };
        self.log
            .push(format!("t={:.1} support {key} called in: {took}", self.now));
        self.settle(&format!("t={:.1}, support {key}", self.now));
        took
    }

    /// `owner` threw her designator, now at `at`: it becomes an object of
    /// `what` (`"Smoke Grenade Projectile"`) whose script, the support
    /// manager, takes up the call waiting for her
    /// (`MrxSupportManager.OnActivate`). Its guid; tell
    /// [`Mission::designator_settled`] when its timer runs out where it
    /// lies.
    pub fn designator_thrown(&mut self, owner: u32, what: &str, at: [f32; 3]) -> u32 {
        let guid = {
            let mut w = self.world.borrow_mut();
            let g = w.spawn_guid();
            w.insert(g, api::Object::new(what, at));
            w.strikes.designators.insert(g, owner);
            g
        };
        self.call_manager("OnActivate", guid, owner);
        // What its template spawns with it: the beacon's light.
        self.spawn_children(guid, what, at);
        guid
    }

    /// `owner`'s laser is on, its beam ending at `at`: its target object
    /// goes there, made the first time (`HomingTarget_Spawn` under
    /// `LaserDesignator_Update` 0x823911F0; `Gun_UpdateTargetMarker`
    /// 0x82391090 moves it each frame). Its guid.
    pub fn laser_beam(&mut self, owner: u32, at: [f32; 3]) -> u32 {
        let mut w = self.world.borrow_mut();
        let guid = match w.strikes.laser_targets.get(&owner) {
            Some(&g) => g,
            None => {
                let g = w.spawn_guid();
                w.insert(g, api::Object::new(LASER_TARGET, at));
                w.strikes.laser_targets.insert(owner, g);
                g
            }
        };
        if let Some(o) = w.objects.get_mut(&guid) {
            *o.position = at;
            o.rotation = None;
        }
        guid
    }

    /// `owner`'s laser locked: the callback its designator was handed
    /// with (`LaserFinished`) runs once, with its data and then the
    /// target object. Whether there was one.
    pub fn laser_locked(&mut self, owner: u32) -> bool {
        let (callback, target) = {
            let mut w = self.world.borrow_mut();
            (
                w.strikes.lasers.remove(&owner),
                w.strikes.laser_targets.get(&owner).copied(),
            )
        };
        let (Some((f, data)), Some(target)) = (callback, target) else {
            return false;
        };
        let mut args: Vec<mlua::Value> = match data {
            Some(t) => t.sequence_values().filter_map(Result::ok).collect(),
            None => Vec::new(),
        };
        args.push(crate::events::guid_value(target));
        if let Err(e) = f.call::<()>(mlua::MultiValue::from_vec(args)) {
            self.log
                .push(format!("  laser locked: {}", first_lines(&e.to_string())));
        }
        self.settle(&format!("t={:.1}, laser locked", self.now));
        true
    }

    /// `owner`'s laser was turned off after its lock: the target object
    /// is let go (its guid cleared; the object stays where it was).
    pub fn laser_released(&mut self, owner: u32) {
        self.world.borrow_mut().strikes.laser_targets.remove(&owner);
    }

    /// The designator `guid` has lain at `at` its template's time
    /// (`TriggerOnTimer`: 4 s for the smoke grenade): the support manager
    /// marks the spot there (`OnTimer`), and the support's own script
    /// takes over.
    pub fn designator_settled(&mut self, guid: u32, at: [f32; 3]) {
        let owner = {
            let mut w = self.world.borrow_mut();
            if let Some(o) = w.objects.get_mut(&guid) {
                *o.position = at;
                o.rotation = None;
            }
            w.strikes.designators.get(&guid).copied()
        };
        self.ammo_moved(guid, at);
        if let Some(owner) = owner {
            self.call_manager("OnTimer", guid, owner);
        }
    }

    fn call_manager(&mut self, what: &str, guid: u32, owner: u32) {
        let lua = self.host.lua();
        let call = lua
            .globals()
            .get::<mlua::Table>("MrxSupportManager")
            .and_then(|m| m.get::<Function>(what))
            .and_then(|f| {
                f.call::<()>((
                    crate::events::guid_value(guid),
                    crate::events::guid_value(owner),
                ))
            });
        if let Err(e) = call {
            self.log.push(format!(
                "  support manager {what}: {}",
                first_lines(&e.to_string())
            ));
        }
        self.settle(&format!("t={:.1}, designator {what}", self.now));
    }

    /// Aircraft `guid` (an [`Command::Flyby`]) has reached the end of its
    /// run at `at`: its script lets its ordnance go.
    /// The game says a flyby's plane has flown on out of play: its object
    /// goes, and its object script is told (its radar blip comes off).
    /// That the plane is deleted once it has flown off is inferred, not
    /// read from the 360 code.
    pub fn flyby_gone(&mut self, guid: u32) {
        let mut w = self.world.borrow_mut();
        w.take_object(guid);
        if let Some(script) = w.scripted.remove(&guid) {
            w.script_removals.push((guid, script));
        }
    }

    pub fn flyby_arrived(&mut self, guid: u32, at: [f32; 3]) {
        self.strike_callbacks(guid, at, true, "flyby arrived");
    }

    /// Ordnance `guid` (an [`Command::Ordnance`]) went off at `at`: its
    /// script's callbacks run, then it dies.
    ///
    /// From the scripts: `MrxSupport.BlipAircraft` (the satellite guided
    /// bomb's red square on the radar) takes its blip off only on the
    /// bomb's `ObjectDeath` or `ObjectHibernation` (its
    /// `_RemoveBlipCallback`), so a bomb that went off and lived on kept
    /// its square for good (playtest of e8749a2a). Inferred: that the
    /// engine kills a projectile as it goes off (no other event takes
    /// the blip away, and the 360 game's square goes).
    pub fn ordnance_burst(&mut self, guid: u32, at: [f32; 3]) {
        self.strike_callbacks(guid, at, false, "ordnance burst");
        self.kill(guid);
    }

    fn strike_callbacks(&mut self, guid: u32, at: [f32; 3], arrival: bool, what: &str) {
        let callbacks = {
            let mut w = self.world.borrow_mut();
            if let Some(o) = w.objects.get_mut(&guid) {
                *o.position = at;
                o.rotation = None;
            }
            w.strikes.take(guid, arrival)
        };
        for (f, data) in callbacks {
            let args: Vec<mlua::Value> = match data {
                Some(t) => t.sequence_values().filter_map(Result::ok).collect(),
                None => Vec::new(),
            };
            if let Err(e) = f.call::<()>(mlua::MultiValue::from_vec(args)) {
                self.log
                    .push(format!("  {what}: {}", first_lines(&e.to_string())));
            }
        }
        self.settle(&format!("t={:.1}, {what}", self.now));
    }

    /// Object `guid`'s health when whole (the hero template's `Health`:
    /// Mattias's 120), and its health with it when it was whole.
    pub fn set_max_health(&mut self, guid: u32, max: f32) {
        if let Some(o) = self.world.borrow_mut().objects.get_mut(&guid) {
            if o.health >= o.max_health {
                o.health = max;
            }
            o.max_health = max;
        }
    }

    /// Makes the player `hero` from now on (named as [`Mission::new`]
    /// takes it), whose template is `template` (`mattias`, `Jen`, `Chris`),
    /// whole at `max` health (as the game makes her, hurt or not): the
    /// scripts find her by the new name, tell her apart by the new
    /// hero's label, and see her template's labels as the data gives them
    /// (none if it has none for `template`). What they already chose by
    /// the old hero (lines cued, a contract's movies) stays as it was.
    /// Returns how many template labels she has.
    pub fn set_hero(&mut self, hero: &str, template: &str, max: f32) -> usize {
        let labels = {
            let mut w = self.world.borrow_mut();
            let labels = w
                .template_labels
                .get(&template.to_ascii_lowercase())
                .cloned()
                .unwrap_or_default();
            let n = labels.len();
            if let Some(p) = w.objects.get_mut(&PLAYER) {
                let old = std::mem::replace(&mut p.name, hero.to_owned());
                p.max_health = max;
                p.health = max;
                w.edit_labels(PLAYER, |names, hashes| {
                    names.retain(|l| !l.eq_ignore_ascii_case(&old));
                    names.push(hero.to_ascii_lowercase());
                    *hashes = labels;
                });
            }
            n
        };
        self.log.push(format!(
            "  t={:.1} the player is {hero} (template {template}, {labels} labels), {max} health",
            self.now
        ));
        labels
    }

    /// Reports that an object died in play (a soldier the player shot).
    /// The game's reading of an object's health (the player's, as she is
    /// hurt and healed).
    pub fn set_health(&mut self, guid: u32, health: f32) {
        let was = self
            .world
            .borrow_mut()
            .objects
            .get_mut(&guid)
            .map(|o| std::mem::replace(&mut o.health, health));
        if was.is_some_and(|w| health < w) {
            self.world.borrow_mut().queues.post(Message::Hurt(guid));
        }
        // A drop the game made (not the scripts' own healing): what the
        // scripts are watching for, while the health system is checked.
        if guid == PLAYER && was.is_some_and(|w| health < w - 5.0) && crate::script::stub_args() {
            self.log.push(format!(
                "  t={:.1} her health {:.1} -> {health:.1}; pending: {}",
                self.now,
                was.unwrap_or(0.0),
                self.events.describe().join(" ")
            ));
        }
    }

    /// The player died: the hero module's `OnDeath`, as the engine calls
    /// it of any object's script ([`crate::object_hooks`]). From the 360's
    /// script (51728909): it ends her survival mode's red and heartbeat at
    /// once, and sets its survival system up again as her health is next
    /// over 5.
    fn hero_died(&mut self) {
        self.log.push(format!("  t={:.1} player died", self.now));
        if let Err(e) = self.run("Hero.OnDeath(Player.GetCharacter(1))", "hero died") {
            self.log
                .push(format!("  hero died: {}", first_lines(&e.to_string())));
        }
    }

    /// The object up again with `health`, as `Object.Revive` has it (from
    /// the 360 code: the native, 0x8222C9B8 under it, marks it alive with
    /// its health): until then its next death is no death to the scripts
    /// (`ObjectDeath`).
    pub fn revive(&mut self, guid: u32, health: f32) {
        let mut w = self.world.borrow_mut();
        if let Some(o) = w.objects.get_mut(&guid) {
            o.alive = true;
            o.health = health;
            o.casualty_told = false;
        }
    }

    pub fn kill(&mut self, guid: u32) {
        let died = self.world.borrow_mut().dies(guid, None);
        if died {
            self.object_hook(guid, ON_DEATH, death_args(guid));
            self.riders_go_down(guid);
        }
    }

    /// Vehicle `vehicle` died: those seated in it go down with it. From
    /// the 360 code (the rider system's death handler, 0x822A5D98, on the
    /// death queue 0x831B21C0): each rider of the dead object is pulled
    /// out of their seat (0x822A1280: at the seat's exit, then set down or
    /// falling) and, unless it is the character the player controls, sent
    /// to the kill queue (0x831AD128, the queue `Object.Kill`'s state
    /// machine op takes: 0x82231AD0), with no killer. The player is pulled
    /// out too, but not killed: the handler posts her a damage message of
    /// [`api::WRECK_DAMAGE`] from the vehicle, with no damage key and up
    /// (0x820D9F18 on 0x8318C480), which is not dealt: she is still the
    /// rider when it is read (0x822889F8 passes over riders in seats that
    /// don't take hits), and Xenia's six wrecks lost her no health. It is
    /// kept as [`api::ScriptWorld::wreck_damage`]. A rider in the middle
    /// of a hijack of the vehicle (link state 1) has the hijack aborted
    /// (`Rider_AbortHijack` 0x822A3758, which `Vehicle.HijackAbort` also
    /// calls: the hijacker is unlinked, rider event 1). A dead rider (the
    /// object itself seated) is pulled out too. The game is told of each
    /// death ([`Command::Kill`]).
    fn riders_go_down(&mut self, vehicle: u32) {
        let riders: Vec<u32> = {
            let mut w = self.world.borrow_mut();
            w.set_aboard(vehicle, None);
            if let Some(o) = w.objects.get_mut(&PLAYER)
                && o.vehicle == Some(vehicle)
            {
                o.not_driving = false;
                w.set_aboard(PLAYER, None);
                w.wreck_damage.push((PLAYER, vehicle, api::WRECK_DAMAGE));
            }
            if let Some((hero, _, _)) = w.hijack.current.filter(|&(_, _, v)| v == vehicle) {
                // Inferred: with its vehicle dead nothing finishes the
                // abort's script side, so it is done at once (the game's
                // hijack ends on `AbortDone`).
                w.hijack.current = None;
                for c in [
                    crate::hijack::HijackCommand::Aborted { hero },
                    crate::hijack::HijackCommand::AbortDone { hero },
                ] {
                    w.commands.push(crate::api::Command::Hijack(c));
                }
            }
            let mut riders: Vec<u32> = w
                .objects
                .iter()
                .filter(|&(&g, o)| o.vehicle == Some(vehicle) && g != PLAYER)
                .map(|(&g, _)| g)
                .collect();
            riders.sort_unstable();
            for g in &riders {
                if let Some(o) = w.objects.get_mut(g) {
                    o.not_driving = false;
                }
                w.set_aboard(*g, None);
                w.commands.push(crate::api::Command::Kill(*g));
            }
            riders
        };
        for g in riders {
            self.kill(g);
        }
    }

    /// Calls `hook` of `guid`'s object script, if it has one the port
    /// runs ([`OBJECT_SCRIPTS`]) and the script has that hook
    /// ([`crate::object_hooks`]). A failure is logged.
    fn object_hook(&mut self, guid: u32, hook: &str, args: Vec<mlua::Value>) {
        // Her own script is not in a record here: it is run by name, as
        // her `OnActivate` is ([`HERO_ACTIVATE`]).
        if guid == PLAYER && hook == ON_DEATH {
            self.hero_died();
            return;
        }
        // A layer's entity has its record; one spawned in play has its
        // template's (noted as it was spawned, with the data its
        // template's record gives).
        let record =
            crate::object_hooks::record(self.layers.values().flatten(), guid).or_else(|| {
                let w = self.world.borrow();
                let script = *w.scripted.get(&guid)?;
                let template = w.objects.get(&guid)?.name.to_ascii_lowercase();
                let data = w
                    .template_scripts
                    .get(&template)
                    .filter(|(s, _)| *s == script)
                    .and_then(|(_, d)| *d);
                Some((script, data))
            });
        let lua = self.host.lua();
        if let Err(e) = crate::object_hooks::call(lua, &OBJECT_SCRIPTS, record, hook, args) {
            self.log.push(format!(
                "  {hook} of {guid:#x}: {}",
                first_lines(&e.to_string())
            ));
        }
    }

    /// Makes world object `guid` (an island tree of the tree table,
    /// which no layer places for the scripts) an object of the scripts'
    /// with its template's `ObjectScript`, at `at`, and runs its
    /// `OnActivate`, as a spawned object of template `template` is: false
    /// if the template has no script the port runs. One already there is
    /// left as it is (true).
    pub fn adopt_scripted(&mut self, guid: u32, template: &str, at: [f32; 3]) -> bool {
        let template = template.to_ascii_lowercase();
        let record = {
            let mut w = self.world.borrow_mut();
            if w.objects.contains_key(&guid) {
                return true;
            }
            let Some(&(script, data)) = w.template_scripts.get(&template) else {
                return false;
            };
            if !OBJECT_SCRIPTS.iter().any(|(_, h)| *h == script) {
                return false;
            }
            // In play where she is (it was just destroyed before her), so
            // awake: what `Event.ObjectIsReady` waits for (inferred).
            let mut o = Object::new(&template, at);
            *o.awake = true;
            w.insert(guid, o);
            w.scripted.insert(guid, script);
            (script, data)
        };
        if let Some(Err(e)) = object_script(self.host.lua(), record.0, true, guid, record.1) {
            self.log.push(format!("  {e} {template}"));
        }
        true
    }

    /// A spawner of object `owner`'s sent someone:
    /// `DangerousBuilding.OccupiedBuildingSpawnCallback(owner)` is called,
    /// whatever the owner's own script, as the spawners' updates do after
    /// each spawn (0x82240918, 0x82240FC8, 0x822418A8: the module by its
    /// hash [`DANGEROUS_BUILDING`], the function by name, the owner its
    /// one argument). A script error is logged.
    pub fn spawner_sent(&mut self, owner: u32) {
        let lua = self.host.lua();
        let call = lua
            .globals()
            .get::<Table>("DangerousBuilding")
            .and_then(|m| m.get::<Option<Function>>(SPAWN_CALLBACK))
            .and_then(|f| match f {
                Some(f) => f.call::<()>(crate::events::guid_value(owner)),
                None => Ok(()),
            });
        if let Err(e) = call {
            self.log.push(format!(
                "  DangerousBuilding.{SPAWN_CALLBACK} of {owner:#x}: {}",
                first_lines(&e.to_string())
            ));
        }
    }

    /// One of object `guid`'s state machines (`machine`, its name's hash)
    /// went to another state (`state`, its name's hash): its object
    /// script's `OnStateChange` hears of it. To be called only when the
    /// state really changed, after the states' own actions, as the engine
    /// does (0x82231380).
    pub fn object_state_changed(&mut self, guid: u32, machine: u32, state: u32) {
        let args = state_change_args(guid, machine, state);
        self.object_hook(guid, ON_STATE_CHANGE, args);
    }

    /// As [`kill`](Self::kill), by `killer` (her character, for what her
    /// shots, blasts and rams kill): the death event passes the killer
    /// to the scripts, which pay a hero-only bounty for it.
    pub fn kill_by(&mut self, guid: u32, killer: u32) {
        let died = self.world.borrow_mut().dies(guid, Some(killer));
        if died {
            self.object_hook(guid, ON_DEATH, death_args(guid));
            self.riders_go_down(guid);
        }
    }

    /// The player picks mission `id` (`"AllJob002"`) to track on the PDA's
    /// map: the callback the scripts gave the map
    /// (`MrxMissionFlow._TrackMission`, [`FOLLOW_TRACKING`]) is called
    /// with its data and the id, as the PDA widget calls it. False if the
    /// scripts gave the map no callback.
    pub fn track_mission(&mut self, id: &str) -> bool {
        let code = r#"
local id = ...
local t = rawget(_G, "__m2_track")
if type(t) ~= "table" or type(t[1]) ~= "function" then return false end
local args = {}
if type(t[2]) == "table" then
    for _, v in ipairs(t[2]) do args[#args + 1] = v end
end
args[#args + 1] = id
t[1](unpack(args))
return true
"#;
        let tracked = self
            .host
            .lua()
            .load(code)
            .set_name("=m2 track mission")
            .call::<bool>(id);
        match tracked {
            Ok(t) => t,
            Err(e) => {
                self.log
                    .push(format!("  tracking {id}: {}", first_lines(&e.to_string())));
                false
            }
        }
    }

    /// The player is in the music region naming faction `faction` (name
    /// hash; `None`: in none): the free-play score follows it
    /// ([`crate::music::Music::enter_region`]).
    pub fn music_region(&mut self, faction: Option<u32>) {
        let mut w = self.world.borrow_mut();
        if let Some(c) = w.music.enter_region(faction) {
            w.commands.push(c);
        }
    }

    /// The piece the score plays now ([`crate::music::Music::playing`]).
    pub fn music_playing(&self) -> Option<String> {
        self.world.borrow().music.playing().map(str::to_owned)
    }

    /// The score goes to the radios' own state as one begins
    /// ([`crate::music::Music::enter_source`]); false when there is none.
    pub fn enter_source_music(&self) -> bool {
        let mut w = self.world.borrow_mut();
        let source = w.misc.source_music;
        source.is_some_and(|s| w.music.enter_source(s))
    }

    /// Whether the score is in the radios' own state.
    pub fn in_source_music(&self) -> bool {
        let w = self.world.borrow();
        w.misc.source_music == Some(m2_assets::name_hash(w.music.state()))
    }

    /// Whether the score may move by itself (`Sound.SetDynamicMusic`), and
    /// whether its action level stands as it is
    /// (`Sound.LockActionLevelMusic`).
    pub fn music_moves(&self) -> (bool, bool) {
        let w = self.world.borrow();
        (!w.music.fixed, w.music.action_locked)
    }

    /// The faction the score plays now (`freeplay_city`, `pmc`, ...).
    pub fn music_faction(&self) -> String {
        self.world.borrow().music.faction().to_owned()
    }

    /// What the player carries now, as scripts read it
    /// ([`api::ScriptWorld::carries`]).
    pub fn set_player_weapons(&mut self, held: &[(String, u32)]) {
        let mut w = self.world.borrow_mut();
        if let Some(who) = w.player {
            w.carries(who, held);
        }
    }

    /// Has a Retry take her back to the contract's retry places in a run
    /// without the movies too ([`RETRY_TELEPORTS`]): call before
    /// [`start`](Self::start), in place of
    /// [`hold_movies`](Self::hold_movies).
    pub fn retry_teleports(&mut self) {
        let wrapped = self
            .host
            .lua()
            .load(RETRY_TELEPORTS)
            .set_name("=retry teleports")
            .eval::<bool>();
        match wrapped {
            Ok(true) => {}
            Ok(false) => self
                .log
                .push("retry teleports: no MrxUtil.TeleportHeroesToLocations".into()),
            Err(e) => self
                .log
                .push(format!("retry teleports: {}", first_lines(&e.to_string()))),
        }
    }

    /// Has the flow's movies wait for the game ([`HOLD_MOVIES`]): call
    /// before [`start`](Self::start). Without it they end at once.
    pub fn hold_movies(&mut self) {
        let held = self
            .host
            .lua()
            .load(HOLD_MOVIES)
            .set_name("=hold movies")
            .eval::<u32>();
        match self
            .host
            .lua()
            .load(TELEPORTS)
            .set_name("=teleports")
            .eval::<bool>()
        {
            Ok(true) => {}
            Ok(false) => self
                .log
                .push("teleports: no MrxUtil.TeleportHeroesToLocations".into()),
            Err(e) => self
                .log
                .push(format!("teleports: {}", first_lines(&e.to_string()))),
        }
        self.log.push(match held {
            Ok(0) => "movies: no _PlayMovie to hold".to_owned(),
            Ok(n) => format!("movies: held for the game ({n} _PlayMovie)"),
            Err(e) => format!("movies: {}", first_lines(&e.to_string())),
        });
    }

    /// The next movie the flow asked for (`01_AOA_J`), if any: the game
    /// plays it and then calls [`movie_done`](Self::movie_done).
    pub fn take_movie(&mut self) -> Option<String> {
        if self.movie_out {
            return None;
        }
        let movies = self
            .host
            .lua()
            .globals()
            .raw_get::<mlua::Table>("__m2_movies")
            .ok()?;
        let first = movies.raw_get::<mlua::Table>(1).ok()?;
        let name = first.raw_get::<String>("sMovie").ok()?;
        self.log.push(format!("movie: {name}"));
        self.movie_out = true;
        Some(name)
    }

    /// Whether the player has subtitles on (`Sys.SubtitlesEnabled`; on
    /// unless told).
    pub fn set_subtitles(&mut self, on: bool) {
        self.world.borrow_mut().subtitles_off = !on;
    }

    /// The player's inverted Y, rumble and autosave options, as the
    /// natives read them from the profile (`Sys.YAxisInverted`,
    /// `Sys.RumbleEnabled`, `Sys.IsAutosaveEnabled`).
    pub fn set_profile_options(&mut self, invert_y: bool, rumble: bool, autosave: bool) {
        self.world
            .borrow_mut()
            .sys_flags
            .set_profile(invert_y, rumble, autosave);
    }

    /// Whether the player has the tutorial tips on
    /// (`Sys.TutorialsEnabled`; on unless told).
    pub fn set_tutorials(&mut self, on: bool) {
        self.world.borrow_mut().tutorials_off = !on;
    }

    /// Skips the story to a contract the developer's way (`Sys.
    /// GetSkipMission`): set before [`start`](Self::start), the new game
    /// turns on the scripts' skip mode with it, and the flow completes
    /// each story contract it unlocks until it unlocks this one, which
    /// then starts as in play (at its briefing with `briefing`).
    pub fn set_skip_mission(&mut self, mission: &str, briefing: bool) {
        let mut w = self.world.borrow_mut();
        w.skip_mission = Some(mission.to_owned());
        w.skip_briefing = briefing;
    }

    /// The subtitles of the movie [`take_movie`](Self::take_movie) gave,
    /// if the scripts asked for them (`bSubtitles`) and it has any: its
    /// `Subtitles_<movie>` script's `SubtitleData`, loaded as
    /// `MrxGuiCinematic.ShowMovie` loads it.
    pub fn movie_subtitles(&mut self) -> Option<Vec<crate::subtitles::Line>> {
        let first = self
            .host
            .lua()
            .globals()
            .raw_get::<mlua::Table>("__m2_movies")
            .ok()?
            .raw_get::<mlua::Table>(1)
            .ok()?;
        if !first.raw_get::<bool>("bSubtitles").unwrap_or(false) {
            return None;
        }
        let movie = first.raw_get::<String>("sMovie").ok()?;
        let script = crate::subtitles::script_name(&movie);
        let code = r#"
local name = ...
local m = __m2_module(name)
local data = type(m) == "table" and rawget(m, "SubtitleData")
if type(data) ~= "table" then return nil end
local out = {}
for i, e in ipairs(data) do
    out[i] = { tonumber(e[1]) or 0, tostring(e[2] or ""), tonumber(e[3]), e[4] and true or false }
end
return out
"#;
        let lines = self
            .host
            .lua()
            .load(code)
            .set_name("=m2 subtitles")
            .call::<Option<mlua::Table>>(script.as_str());
        let lines = match lines {
            Ok(Some(t)) => t,
            Ok(None) => {
                self.log.push(format!("subtitles: {script} has none"));
                return None;
            }
            Err(e) => {
                self.log.push(format!(
                    "subtitles: {script}: {}",
                    first_lines(&e.to_string())
                ));
                return None;
            }
        };
        let lines: Vec<_> = lines
            .sequence_values::<mlua::Table>()
            .flatten()
            .map(|e| crate::subtitles::Line {
                time: e.raw_get(1).unwrap_or(0.0),
                text: e.raw_get(2).unwrap_or_default(),
                seconds: e.raw_get(3).ok().flatten(),
                top: e.raw_get(4).unwrap_or(false),
            })
            .collect();
        self.log
            .push(format!("subtitles: {script}, {} lines", lines.len()));
        Some(lines)
    }

    /// The movie [`take_movie`](Self::take_movie) gave has ended (or was
    /// skipped): its callback runs.
    pub fn movie_done(&mut self) {
        self.movie_out = false;
        let code = r#"
local t = table.remove(__m2_movies, 1)
if t and t.fCallback then
    MrxUtil.CallWithOptionalArgs(t.fCallback, t.tCallbackData)
end
"#;
        if let Err(e) = self.run(code, "movie done") {
            self.log
                .push(format!("  movie done: {}", first_lines(&e.to_string())));
        }
    }

    /// The player pressed the GUI's button `name` (`"selection"`), for
    /// the scripts' `Button` events.
    pub fn press_button(&mut self, name: &str) {
        let now = self.events.now();
        let mut w = self.world.borrow_mut();
        w.buttons.push((now, name.to_ascii_lowercase()));
        let extra = w.buttons.len().saturating_sub(16);
        w.buttons.drain(..extra);
    }

    /// Whether the player is inside an HQ, as the scripts have it: from
    /// `MrxHq.GlobalEnter`, which makes each player's character
    /// invincible for the reason "HQ" (both the PMC's `WifPmcInterior` and
    /// the factions' `MrxHq` call it on entering), until `MrxHq.GlobalExit`
    /// takes that away, which `WifPmcInterior._ExitEnd` calls only once the
    /// layers are removed, the heroes teleported out and the assets
    /// unloaded (from the scripts).
    pub fn in_hq(&self) -> bool {
        let w = self.world.borrow();
        w.player
            .and_then(|p| w.invincible.get(&p))
            .is_some_and(|r| r.contains("HQ"))
    }

    /// The starters of the HQ she is in that offer one of `contracts`, as
    /// the scripts have them: she is inside the PMC's
    /// (`WifPmcInterior._bInside`) and the contract's starter
    /// (`WifMissionData.tMissionData[id].sStarter`) is one of its starters
    /// (`WifPmcInterior._tStarters`: Fiona's `PmcBoss`, and the recruits
    /// Ewen, Eva and Misha, each a rider of its own interior prop). Each is
    /// the object its talk is on (`uStarter`, the rider: `None` while the
    /// scripts haven't set it). A faction's starters name their HQ by
    /// `WifStarterData[..].sHqName` instead (the UP entrance's
    /// `OilStarter5`: `OilTalkbox`) and are not among these. From the
    /// scripts; the factions' HQ interiors are not looked at.
    pub fn own_hq_starters(&self, contracts: &[String]) -> Vec<Option<u32>> {
        let Ok(ids) = self
            .lua()
            .create_sequence_from(contracts.iter().map(String::as_str))
        else {
            return Vec::new();
        };
        self.lua()
            .load(
                r#"
                local ids = ...
                local out = {}
                local hq = WifPmcInterior
                if not (hq and hq._bInside and hq._tStarters) then return out end
                local missions = WifMissionData and WifMissionData.tMissionData or {}
                for _, id in ipairs(ids) do
                    local d = missions[id]
                    local s = d and d.sStarter and hq._tStarters[d.sStarter]
                    if s then out[#out + 1] = { s.uStarter or false } end
                end
                return out
                "#,
            )
            .call::<Vec<mlua::Table>>(ids)
            .unwrap_or_default()
            .into_iter()
            .map(|t| {
                t.raw_get::<mlua::Value>(1)
                    .ok()
                    .and_then(|v| crate::events::as_guid(&v))
            })
            .collect()
    }
    /// The context actions on offer (`Pg.AddContextAction`): each one's
    /// object, where it stands (if known), its prompt's text id and reach.
    pub fn context_actions(&self) -> Vec<(u32, Option<[f32; 3]>, String, f32)> {
        let w = self.world.borrow();
        w.context_actions
            .iter()
            .map(|(&g, a)| {
                // A placed object's place, else its entity's, loaded or not
                // (PmcCon003's `PlayerLocation_PMC`, a `vz_base` locator
                // the action objective prompts at).
                let at = w
                    .objects
                    .get(&g)
                    .map(|o| *o.position)
                    .or_else(|| w.entities.get(&g).copied());
                (g, at, a.text.clone(), a.reach)
            })
            .collect()
    }

    /// The template the layers' object `guid` was placed as, by name.
    pub fn template_of(&self, guid: u32) -> Option<String> {
        self.world.borrow().placed_as.get(&guid).cloned()
    }

    /// Who a layer's vehicle `guid` came into play with: (seat, rider
    /// template), as its entity's own `Rider` records say, else its
    /// template's; empty for none.
    pub fn crew_of(&self, guid: u32) -> Vec<(String, String)> {
        self.world
            .borrow()
            .crews
            .get(&guid)
            .cloned()
            .unwrap_or_default()
    }

    /// The layers' objects with a crew of their own still aboard, and who:
    /// `(object, [(seat, rider, rider's template)])`, by object. Each
    /// rider is matched to the first free seat of its `Rider` records
    /// naming its template; those the scripts have taken out
    /// (`Vehicle.Exit`) or killed are left out. The HQ interior is such
    /// an object (`HqInterior`, a building): its starter, Fiona, rides
    /// it, and `WifPmcInterior` finds her as `Vehicle.GetRiders(it)[1]`.
    pub fn crews_aboard(&self) -> Vec<CrewAboard> {
        self.crews_aboard_of(|_| true)
    }

    /// [`Self::crews_aboard`] for the objects `keep` keeps only: the
    /// others' riders aren't matched to seats nor their names copied (the
    /// alpha asks each tick for the props' crews alone, a few among the
    /// hundreds of crewed vehicles a contract's layers hold).
    pub fn crews_aboard_of(&self, keep: impl Fn(u32) -> bool) -> Vec<CrewAboard> {
        let w = self.world.borrow();
        // Who rides what, in one pass over the objects: once the story
        // has moved on (`--skip-to`) the layers hold thousands of crews,
        // and a pass over every object for each crew stalled each tick
        // for minutes. Only those who may ride something are looked at
        // ([`ScriptWorld::riders`]).
        let mut riders = w.riders.clone();
        riders.sort_unstable();
        riders.dedup();
        let mut by_vehicle: HashMap<u32, Vec<(u32, &String)>> = HashMap::new();
        for (r, o) in riders
            .into_iter()
            .filter_map(|r| Some((r, w.objects.get(&r)?)))
        {
            if let Some(v) = *o.vehicle
                && o.alive
                && Some(r) != w.player
                && w.crews.contains_key(&v)
                && keep(v)
            {
                by_vehicle.entry(v).or_default().push((r, &o.name));
            }
        }
        // Only the crews with someone aboard: going over every crew (and
        // copying each one's seats) cost more than the rest of a tick.
        let mut out: Vec<CrewAboard> = by_vehicle
            .into_iter()
            .filter_map(|(g, mut riders)| {
                let crew = w.crews.get(&g)?;
                riders.sort_unstable();
                let mut free: Vec<&(String, String)> = crew.iter().collect();
                let aboard: Vec<(String, u32, String)> = riders
                    .into_iter()
                    .filter_map(|(r, name)| {
                        let i = free
                            .iter()
                            .position(|(_, t)| t.eq_ignore_ascii_case(name))?;
                        let (seat, template) = free.remove(i);
                        Some((seat.clone(), r, template.clone()))
                    })
                    .collect();
                (!aboard.is_empty()).then_some((g, aboard))
            })
            .collect();
        out.sort_unstable_by_key(|(g, _)| *g);
        out
    }

    /// Riders of the layers' crews the scripts have out of their seats and
    /// alive: `(rider, what it came in on, template, place, yaw)`. The HQ's
    /// briefing takes its starter out of her seat (`Vehicle.Exit`) and puts
    /// her at its briefing spot (`Object.SetTransformToObject`).
    pub fn crews_on_foot(&self) -> Vec<OnFoot> {
        let w = self.world.borrow();
        let mut out: Vec<OnFoot> = w
            .crew_riders
            .iter()
            .filter_map(|(&r, &from)| {
                let o = w.objects.get(&r)?;
                (o.alive && o.vehicle.is_none())
                    .then(|| (r, from, o.name.clone(), *o.position, o.yaw))
            })
            .collect();
        out.sort_unstable_by_key(|e| e.0);
        out
    }

    /// The player took the context action offered beside `guid`, for the
    /// scripts' `ContextAction` events.
    pub fn take_context_action(&mut self, guid: u32) {
        self.world.borrow_mut().queues.post(Message::Context(guid));
    }

    /// A clip the scripts played on `guid` by name met `event`, for the
    /// scripts' `AnimationEvent` events.
    pub fn animation_event(&mut self, guid: u32, event: &str) {
        let met = Message::Clip(guid, event.to_owned());
        self.world.borrow_mut().queues.post(met);
    }

    /// Whether the scripts let the player grapple
    /// (`Player.SetGrappleEnabled`).
    pub fn grapple_enabled(&self) -> bool {
        self.world.borrow().grapple_enabled
    }

    /// The player is (no longer) on her grappling hook's line, for the
    /// scripts' `Human.IsGrappling`.
    /// How many hostile characters are aware of the player now, in the
    /// music's four groups ([`crate::music_machine::group`]): what the
    /// score's action level is worked out from.
    pub fn set_hostile_aware(&mut self, counts: [u32; 4]) {
        self.world.borrow_mut().music.aware = counts;
    }

    /// How many times the game has brought its streaming up to date so
    /// far, and whether anything near the player still loads, for the
    /// scripts' `WaitForStreaming` ([`streamed_in`]).
    pub fn set_streaming(&mut self, updates: u32, busy: bool) {
        self.streaming = Some((updates, busy));
    }

    /// Whether the world stands still: in the scripts' `WaitForStreaming`.
    /// From the 360 code: its enter (0x8220EE80) sets the flag the pause
    /// menu and the PDA set (0x83133EEB) and its exit (0x8220EFD8) clears
    /// it; while it is set the frame clock (`Frame_UpdateClock` 0x82217EB0)
    /// gives the game no time and only the real clock runs. `WaitForTether`
    /// (0x8220F948) does not set it.
    pub fn world_stopped(&self) -> bool {
        self.world
            .borrow()
            .game_state
            .eq_ignore_ascii_case("WaitForStreaming")
    }

    pub fn set_grappling(&mut self, on: bool) {
        self.world.borrow_mut().grappling = on;
    }

    /// A clip the scripts played on `speaker` by name met a voice line
    /// (its `vo` events: the faction HQs' briefings are spoken by their
    /// clips, 806 lines over 258 clips, from samples): said as a scripted
    /// line with no callback, its subtitle up if the player has them on.
    ///
    /// From the 360 code: the voice manager hears the clips' voice
    /// events only while it is in cinematic mode (`VO.SetCinematicMode`,
    /// `0x82278118`, which joins and leaves their queue; the update
    /// `0x82277D98` reads it only then), and cues each line at priority
    /// 0, the one priority that mode lets play, with its subtitle. Out
    /// of that mode the event is dropped.
    pub fn clip_line(&mut self, speaker: u32, cue: &str) {
        if !self.world.borrow().vo.cinematic {
            self.log.push(format!(
                "  clip line {cue} not said: the voice is not in cinematic mode"
            ));
            return;
        }
        let mut w = self.world.borrow_mut();
        let subtitled = !w.subtitles_off;
        let sequences = std::mem::take(&mut w.vo_sequences);
        let say = w.vo.cue(
            Some(speaker),
            cue.to_owned(),
            None,
            subtitled,
            0,
            &sequences,
        );
        w.vo_sequences = sequences;
        w.commands.extend(say.into_iter().flatten());
        drop(w);
        crate::vo::tell_owed(&self.world, self.host.lua());
    }

    /// Everything the scripts asked the game to do since the last call.
    pub fn take_commands(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.outbox)
    }

    /// A readable account of the session since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    /// A HUD text with its ids replaced by the game's English strings
    /// (`[VzaCon001.Objectives.001]` as `Secure the beach`).
    pub fn text(&self, text: &str) -> String {
        render(text, &self.strings)
    }

    /// The game's English strings.
    pub fn strings(&self) -> &StringTable {
        &self.strings
    }

    /// Modules loaded since play started: name and script.
    pub fn late_modules(&self) -> Vec<(String, Option<u32>)> {
        self.host.modules().into_iter().skip(self.started).collect()
    }

    /// Pending events by kind.
    pub fn pending_events(&self) -> Vec<String> {
        self.events.kinds()
    }

    /// Pending events with their parameters, for diagnostics.
    pub fn pending_events_described(&self) -> Vec<String> {
        self.events.describe()
    }

    /// The names the scripts' pending `ScriptEvent` events wait for.
    pub fn awaited_posts(&self) -> Vec<String> {
        self.events.awaited()
    }

    /// Where the player's camera looks from and how wide it sees, as the
    /// game draws it this tick: what `Event.ObjectIsVisible` checks
    /// against.
    pub fn set_camera(&mut self, camera: api::Camera) {
        self.world.borrow_mut().camera = Some(camera);
    }

    /// The objects pending `ObjectIsVisible` events wait to see, for the
    /// game to look whether anything solid stands between each and the
    /// camera ([`set_unseen`](Self::set_unseen)).
    pub fn sight_watched(&self) -> Vec<u32> {
        self.events.sight_watched(&*self.world.borrow())
    }

    /// The objects the scripts wait to die
    /// ([`crate::events::Events::deaths_watched`]).
    pub fn deaths_watched(&self) -> Vec<u32> {
        self.events.deaths_watched(&*self.world.borrow())
    }

    /// The regions pending `Boundary` events wait for something to leave
    /// ([`crate::events::Events::exits_watched`]).
    pub fn exits_watched(&self) -> Vec<u32> {
        self.events.exits_watched(&*self.world.borrow())
    }

    /// The regions the scripts wait for her to come into
    /// ([`crate::events::Events::entries_watched`]).
    pub fn entries_watched(&self) -> Vec<u32> {
        self.events.entries_watched(&*self.world.borrow())
    }

    /// The objects the game found behind something solid from the camera
    /// (of those [`sight_watched`](Self::sight_watched) named): not on
    /// screen, though in view.
    pub fn set_unseen(&mut self, unseen: std::collections::HashSet<u32>) {
        self.world.borrow_mut().unseen = unseen;
    }

    /// Posts a script event as the engine does (`Event.Post(name)`): the
    /// scripts waiting for it hear of it at the next tick.
    pub fn post(&mut self, name: &str) {
        self.events.post(name);
    }

    /// Posts a script event as `MrxGuiPda` does when the PDA opens and
    /// shuts: `"PDA Open"` / `"PDA Close"` with `{ uPlayer = owner }`, the
    /// owner her player object, which watches compare with
    /// `Player.GetLocalPlayer()` (OilCon020's PDA tutorial: a number
    /// there never matched). `for_player` false posts an empty table, as
    /// the resident script's network-event callback does for a client's
    /// `"PDA Close"`.
    pub fn post_net_event(&mut self, name: &str, for_player: bool) {
        let data = self.host.lua().create_table().and_then(|t| {
            if for_player {
                t.set("uPlayer", crate::events::guid_value(1))?;
            }
            Ok(t)
        });
        match data {
            Ok(t) => self.events.post_data(name, mlua::Value::Table(t)),
            Err(_) => self.events.post(name),
        }
    }

    /// Posts `name` with a table of the numbers `data`, as
    /// `Event.Post(name, data)` does.
    pub fn post_numbers(&mut self, name: &str, data: &[(&str, f64)]) {
        let table = self.host.lua().create_table().and_then(|t| {
            for (k, v) in data {
                t.set(*k, *v)?;
            }
            Ok(t)
        });
        match table {
            Ok(t) => self.events.post_data(name, mlua::Value::Table(t)),
            Err(_) => self.events.post(name),
        }
    }

    /// See [`crate::events::Events::relay`].
    pub fn relay_posts(&mut self, names: &[&str]) {
        self.events.relay(names);
    }

    /// See [`crate::events::Events::take_relayed`].
    pub fn take_relayed(&mut self) -> Vec<(String, mlua::Value)> {
        self.events.take_relayed()
    }

    /// Logs what happened, then carries out layer requests and deliveries
    /// (at once) and logs what their callbacks did, until nothing is left.
    fn settle(&mut self, when: &str) {
        let mut commands = self.report(when);
        for _ in 0..50 {
            // Modules a script loaded "in the background" are ready.
            let ran = match self.host.run_deferred() {
                Ok((ran, errors)) => {
                    for e in errors {
                        self.log
                            .push(format!("  dynamic_import callback: {}", first_lines(&e)));
                    }
                    ran
                }
                Err(e) => {
                    self.log.push(format!("  dynamic_import callbacks: {e}"));
                    0
                }
            };
            if ran > 0 {
                commands.extend(self.report(&format!("{when}, {ran} modules loaded")));
            }
            let mut delivered = 0;
            // The retry save the scripts take as a contract starts was kept
            // during their call ([`RETRY_AT_CALL`]), as the 360's
            // `Pg.SaveGame("retry")` keeps it before it returns; if not
            // (the wrapper missing), now ([`keep_retry`](Self::keep_retry)).
            let kept_at_call = std::mem::take(&mut self.world.borrow_mut().retry_kept);
            if commands
                .iter()
                .any(|c| matches!(c, Command::Save { slot } if slot == api::RETRY))
            {
                let kept = if kept_at_call {
                    Ok(self
                        .world
                        .borrow()
                        .retry_save
                        .as_ref()
                        .map_or(0, String::len))
                } else {
                    self.keep_retry()
                };
                match kept {
                    Ok(n) => self
                        .log
                        .push(format!("  save: the retry save kept, {n} bytes")),
                    Err(e) => self.log.push(format!("  save: retry: {e}")),
                }
            }
            for c in &commands {
                if let Command::Goal {
                    guid,
                    goal,
                    location: Some(at),
                    ..
                } = c
                    && (goal == "Deliver" || goal == LAND)
                    && !self.flown
                {
                    self.log
                        .push(format!("  delivery by {guid} arrived at {at:?}"));
                    for e in api::arrived(&self.world, *guid, *at) {
                        self.log
                            .push(format!("  goal callback: {}", first_lines(&e.to_string())));
                    }
                    delivered += 1;
                }
            }
            let requests: Vec<(LayerOp, String)> = commands
                .into_iter()
                .filter_map(|c| match c {
                    Command::Layer { op, name } => Some((op, name)),
                    _ => None,
                })
                .collect();
            if requests.is_empty() {
                if self.answer_retry_load() {
                    commands = self.report(&format!("{when}, retry loaded"));
                    continue;
                }
                if delivered > 0 {
                    commands = self.report(&format!("{when}, deliveries done"));
                    continue;
                }
                if ran == 0 {
                    return;
                }
                commands = Vec::new();
                continue;
            }
            for (op, name) in requests {
                let found = self.layers.get(&name);
                if let Some(entities) = found {
                    let lua = self.host.lua();
                    let mut failed = Vec::new();
                    if op != LayerOp::Load {
                        failed.extend(activate(lua, entities, false));
                        place(&self.world, entities, false);
                    }
                    if op != LayerOp::Unload {
                        place(&self.world, entities, true);
                        failed.extend(activate(lua, entities, true));
                    }
                    self.log
                        .extend(failed.into_iter().map(|f| format!("  {f}")));
                }
                let what = found.map_or("part of layers_static".to_owned(), |e| {
                    format!("{} entities", e.len())
                });
                self.log.push(format!("  layer {op:?} {name}: {what}"));
                for e in finished(&self.world, &name, true) {
                    self.log
                        .push(format!("  layer callback: {}", first_lines(&e.to_string())));
                }
            }
            commands = self.report(&format!("{when}, layers done"));
        }
        self.log
            .push("  requests still coming after 50 rounds; carrying on".into());
    }

    /// Logs what happened since the last report, if anything; returns the
    /// commands (also kept for the game).
    fn report(&mut self, when: &str) -> Vec<Command> {
        let calls = self.host.take_calls();
        let (commands, printed) = {
            let mut w = self.world.borrow_mut();
            (w.take_commands(), std::mem::take(&mut w.printed))
        };
        self.outbox.extend(commands.iter().cloned());
        if calls.is_empty() && commands.is_empty() && printed.is_empty() {
            return commands;
        }
        let log = &mut self.log;
        log.push(String::new());
        log.push(format!("{when} ({} events pending):", self.events.len()));
        log.extend(printed.iter().take(60).map(|p| format!("  print {p}")));
        log.extend(commands.iter().take(60).map(|c| format!("  command {c:?}")));
        // Repeated calls in a row collapse to one line with a count.
        let mut runs: Vec<(&str, usize)> = Vec::new();
        for c in &calls {
            match runs.last_mut() {
                Some((l, n)) if *l == c.as_str() => *n += 1,
                _ => runs.push((c.as_str(), 1)),
            }
        }
        // With arguments shown every call differs: keep them all.
        let cap = if crate::script::stub_args() {
            usize::MAX
        } else {
            120
        };
        for (c, n) in runs.iter().take(cap) {
            log.push(match n {
                1 => format!("  stub {c}"),
                _ => format!("  stub {c} x{n}"),
            });
        }
        if runs.len() > cap {
            log.push(format!("  ... {} stub calls in all", calls.len()));
        }
        commands
    }
}

/// The player's guid.
pub const PLAYER: u32 = 1;

/// Puts a layer's entities in the world as objects scripts can find by
/// name, or takes them out.
fn place(world: &Shared, entities: &[Entity], load: bool) {
    let mut w = world.borrow_mut();
    // Who rides each vehicle going, found in one pass: a pass over every
    // object for each entity cost 60 ms for a contract's layer.
    let mut crews: HashMap<u32, Vec<u32>> = HashMap::new();
    if !load {
        let going: HashSet<u32> = entities.iter().map(|e| e.guid).collect();
        for (&g, o) in &w.objects {
            if g >= api::FIRST_SPAWNED
                && let Some(v) = *o.vehicle
                && going.contains(&v)
            {
                crews.entry(v).or_default().push(g);
            }
        }
    }
    for e in entities {
        if load {
            let mut o = Object::new(&e.name, e.at).with_label_hashes(e.labels.iter().copied());
            o.yaw = e.yaw;
            o.rotation = Some(e.rotation);
            o.faction = e.faction;
            w.insert(e.guid, o);
            // Its data-authored links (`PhysicalLink`), made as it is
            // placed, as the 360's instancing (0x82408c30) makes them.
            if let Some(links) = w.physical_links.get(&e.guid).cloned() {
                for (key, child) in links {
                    w.links.insert(crate::links::Link {
                        parent: e.guid,
                        hardpoint: child,
                        key,
                        child,
                    });
                }
            }
            // Its squad (`SquadUnitLink`), entered in the squad link table
            // as it loads (the component's loader 0x823A1918).
            if let Some(&squad) = w.squad_links.get(&e.guid) {
                w.squad_units.insert(e.guid, squad);
            }
            if e.script == Some(FRIENDLY_GATE) {
                w.gates.insert(e.guid);
            }
            if e.alarm {
                w.alarms.add(e.guid, e.script, e.association.clone());
            }
            // A skirmish point (0x823FFEC0 -> 0x8223C778).
            if let Some(f) = e.skirmish {
                let mut s = std::mem::take(&mut w.skirmishes);
                s.register(e.guid, f, e.at, &*w);
                w.skirmishes = s;
            }
            if let Some(r) = &e.region {
                w.regions.insert(e.guid, r.clone());
            }
            if let Some(t) = &e.template {
                w.placed_as.insert(e.guid, t.clone());
            }
            if let Some(k) = e.localized {
                w.localized.insert(e.guid, k);
            }
            for r in seat_crew(&mut w, e.guid, e.at, &e.crew) {
                w.crew_riders.insert(r, e.guid);
            }
            if !e.crew.is_empty() {
                w.crews.insert(e.guid, e.crew.clone());
            }
            if let Some(t) = &e.template {
                // Placed, an object with node health takes its template's
                // `Health` (the 360's Health component, which placing
                // fills: 0x8222D850), so the scripts and the checks read
                // it from the start ([`crate::node_damage`]).
                let most = w
                    .template_nodes
                    .get(&t.to_ascii_lowercase())
                    .and_then(|n| n.health);
                if let (Some(most), Some(o)) = (most, w.objects.get_mut(&e.guid)) {
                    o.max_health = most;
                    o.health = most;
                }
            }
        } else {
            w.crews.remove(&e.guid);
            w.links.remove(e.guid);
            w.placed_as.remove(&e.guid);
            w.localized.remove(&e.guid);
            w.gates.remove(&e.guid);
            w.alarms.remove(e.guid);
            w.crew_riders.retain(|_, v| *v != e.guid);
            w.take_object(e.guid);
            w.regions.remove(&e.guid);
            // Its crew goes with it.
            for g in crews.remove(&e.guid).unwrap_or_default() {
                if w.objects.contains_key(&g) {
                    w.take_object(g);
                }
            }
        }
    }
}

/// Seats a vehicle's crew ([`Entity::crew`]) as it comes into play, as
/// the engine does: an object per rider, named by its template and
/// labelled as it, in `vehicle` from the start, the driver's seat
/// (`seat_driver`) first so `Vehicle.GetDriver` answers it (PmcCon001's
/// `GarageSmash` orders the villa tank's driver along its path the moment
/// the tank's layer is in). Returns the riders' guids.
fn seat_crew(
    w: &mut ScriptWorld,
    vehicle: u32,
    at: [f32; 3],
    crew: &[(String, String)],
) -> Vec<u32> {
    let mut seats: Vec<&(String, String)> = crew.iter().collect();
    seats.sort_by_key(|(seat, _)| !seat.eq_ignore_ascii_case("seat_driver"));
    let mut out = Vec::new();
    for (seat, template) in seats {
        let guid = w.spawn_guid();
        let mut o = Object::new(template, at);
        *o.vehicle = Some(vehicle);
        o.comes_in_seat = Some(name_hash(seat));
        if let Some(l) = w.template_labels.get(&template.to_ascii_lowercase()) {
            o = o.with_label_hashes(l.iter().copied());
        }
        w.insert(guid, o);
        out.push(guid);
    }
    out
}

/// The object scripts the engine runs on layer entities that the port runs
/// too, by module name and hash: as an entity's layer comes in the engine
/// calls the module's `OnActivate(guid, param)`, and as it goes,
/// `OnDeactivate(guid)` (`Inheritable`'s, which deletes the instance).
/// `FactionZone` makes each zone an instance that enables itself: the zone
/// on the radar and PDA map, and a watch on the player crossing it that
/// tells the HUD (`TrespassStateChange`).
/// `friendlygate` makes each faction base gate open and shut by itself:
/// within 20 m of it, the hero (taken for the faction of the vehicle
/// she is disguised in, else the PMC's) or one of its faction's
/// vehicles; open while one is there whom the gate's faction is at
/// least `Friendly` to (the PMC only while the faction's attitude to it
/// can change, at least `Neutral`), unless a script locked it (its
/// `_TestAttitude`, `_EvaluateCandidates`, `LockGate`), and shut as the
/// last goes 40 m off. Opening, a soldier of its faction within 25 m
/// says his `GateYes01` line. In a vehicle the port tells it of her only
/// after she honks ([`crate::api::ScriptWorld::honk_heard`]) or while she
/// is disguised as its faction, which a honk would end; on foot, where she
/// has no horn, always (inferred, [`crate::events::World::unheard_at_gate`]).
///
/// `Munitions` is the script of the munitions, cash and fuel lying about
/// (the `Munitions (...)` templates, 0xf71e9491): near one she is
/// offered its context action (`[ContextAction.TagMunition:...]`), and
/// taking it stocks the item and posts `MunitionsPickup`, which
/// JetCon001 counts its three bunker busters by.
///
/// `DangerousBuilding` is the script of the buildings whose spawners start
/// off (from the 360 code: nothing in the engine turns a spawner on that
/// its data has off; only `Ai.TweakAttachedSpawners` does). As its
/// building wakes: if it is labelled `Occupied`, it waits for the building
/// to be damaged and turns all its spawners on; otherwise, unless 8
/// buildings are dangerous already, it turns them on (the ground group
/// off, the list `Spawnlist (VZ Tower)`) one time in its rarity (16 by
/// default, `WifVzRegionNames`; `"never"` while OilCon001, OilCon020,
/// OilCon021 and PirCon004 run).
///
/// `Tank`, `Helicopter` and `Airplane` are the scripts of the tanks' (38
/// templates), the helicopters' (132) and the F35b's (2) radar blips, by
/// the template database's `ObjectScript` records; their names are the
/// ones whose hashes these are. From the 360 code the minimap gets a blip
/// only when a script asks (its add, 0x82388580, is called by the native
/// `MinimapAddObjective`, 0x82320DF0, alone), so without these scripts no
/// vehicle shows on it. Each waits for its vehicle to be awake
/// (`Event.ObjectHibernation`) and, while it has health, makes a
/// `VehicleBlippable`: `temp_radar_icon_tank`, `..._helicopter` or
/// `..._airplane`, size 5, turning with the vehicle, grey (100, 100, 100)
/// with no driver, else by the driver's relation to the PMC (at most -60
/// red, at least 60 blue (0, 127, 255), between them (230, 230, 255); the
/// PMC's own green), set again as a driver gets in or out or the
/// faction's attitude changes, and taken off while a player drives it
/// ([`crate::hud::Blip`], `Hud.Radar:AddObjective`).
///
/// `Alarm` is the alarm towers' script ([`crate::alarm`]): as a tower
/// wakes it offers the player `[ContextAction.UseAlarm]`, and its `OnUse`
/// raises or lowers the alarm.
///
/// `crate` is the script of the supply drop crates (the `Supply Drop
/// (...)` templates, 0x33ed14de): awake and not hanging on a winch, a
/// crate has a blip (`Marker.AddBlip` of `pickup_crate_2`, size 48,
/// white, half a metre up, fading from 16 m to 20 m); the blip goes
/// while a winch has it and comes back when it is let go, and goes for
/// good when the crate dies (its `OnDeath`) or leaves.
///
/// `collectable` is the script of the treasures and blueprints lying
/// about (`_global_treasures`, `_global_blueprints`, 0xb8c49381): near a
/// live one she is offered its context action
/// (`[ContextAction.Toolbox]`), and taking it kills the object, which is
/// all the script does of the pickup; its death takes the offer away
/// (`Inheritable`'s `OnDeath`). One labelled `CollectableInvalidated` is
/// killed as it comes in instead.
///
/// `pmcgate` is the script of the PMC's own gates and one Venezuelan
/// outpost gate (6 layer entities name it themselves, 0xff562dd6): two
/// seconds after the gate wakes it opens (`Object.OpenGate`), and stays
/// open.
///
/// `repairpad` is the script of the helipads and the PMC's garage
/// (0xcd561a19): awake, its lights are on (`Vehicle.SetParts` of
/// `LightFront`), and they go out when it dies.
///
/// The paradrop chain: `paradroplocation` (the 20 placed `Paradrop
/// Location (AL/CH)`, 0xc1349ba1), awake, flies its faction's paradrop
/// plane 100 m over it from 50 m west and 300 m north at 40 m/s
/// (`Airstrike.Flyby`) and removes itself; the plane's `paradrop`
/// (0x6dea6fe8) shows a blip coloured by its faction's relation to the
/// PMC and drops 16 men, one each 0.75 s from 6 s on, within 10 m of it
/// (`Pg.Spawn` of the faction's `Paratrooper`); the man's `paratrooper`
/// (0xee1b0a30), awake, waits for his health to drop below 100 (his
/// landing's fall damage, or a round) and puts the faction's `Airborne`
/// soldier in his place. The locations name their plane
/// `"Support Vehicle (paradop_al)"` (sic), a template the data lacks, so
/// the flyby is the program's fallback ([`crate::airstrike`]) and no men
/// drop from it.
///
/// `C4` and `beacon` are the scripts of her stuck C4 and of the Beacon
/// Designator's beacon light: they blink and, a second on, beep until
/// they go ([`Mission::ammo_spawned`]).
///
/// `mine` and `proximitymine` are the placed mines' and her planted
/// mine's ([`Mission::placed_mines`]).
///
/// `spyhunter` is the Piranha's jet boost (`boost.rs`).
pub const OBJECT_SCRIPTS: [(&str, u32); 34] = [
    ("FactionZone", 0x6726_7cc1),
    ("friendlygate", FRIENDLY_GATE),
    ("Munitions", MUNITIONS),
    ("DangerousBuilding", DANGEROUS_BUILDING),
    ("Tank", TANK),
    ("Helicopter", HELICOPTER),
    ("Airplane", AIRPLANE),
    ("SupportAirPlane", SUPPORT_AIRPLANE),
    ("Alarm", ALARM),
    ("crate", SUPPLY_CRATE),
    ("collectable", COLLECTABLE),
    ("pmcgate", PMC_GATE),
    ("repairpad", REPAIR_PAD),
    ("pursuitcopter", PURSUIT_COPTER),
    ("paradroplocation", PARADROP_LOCATION),
    ("paradrop", PARADROP),
    ("paratrooper", PARATROOPER),
    ("AntiAir", homing::ANTI_AIR),
    ("HomingMissile", homing::HOMING_MISSILE),
    ("C4", ammo::C4),
    ("beacon", ammo::BEACON),
    ("mine", mines::MINE),
    ("proximitymine", mines::PROXIMITY_MINE),
    ("autogunship", AUTOGUNSHIP),
    ("tree_2dc6b6ed", TREE_SCRIPTS[0]),
    ("tree_e16dfae5", TREE_SCRIPTS[1]),
    ("tree_396840f6", TREE_SCRIPTS[2]),
    ("tree_6d5311e5", TREE_SCRIPTS[3]),
    ("tree_bb6fc961", TREE_SCRIPTS[4]),
    ("Laptop", LAPTOP),
    ("islandfortress", ISLAND_FORTRESS),
    ("dropoff", DROPOFF),
    ("Goal", GOAL),
    ("spyhunter", boost::SPYHUNTER),
];

/// The trees' object scripts, unnamed in the archives (so named here
/// `tree_` and their hash): the palms' (`2dc6b6ed`), the plaza and jungle
/// trees' (`e16dfae5`, 34 placed), the plaza tree's (`6d5311e5`) and the
/// canopies' (`396840f6`, `bb6fc961`). From samples (their Lua): on
/// `OnStateChange` to `FireDebrisState` or `FireDestroyedState` each waits
/// for the object to be ready (`Event.ObjectIsReady`) and plays its burnt
/// material animation once (`Object.PlayMaterialAnimation`), the palms'
/// `global_env_treepalm_anim`, the plaza tree's
/// `global_env_treeplaza03_anim` and so on.
pub const TREE_SCRIPTS: [u32; 5] = [
    0x2dc6_b6ed,
    0xe16d_fae5,
    0x3968_40f6,
    0x6d53_11e5,
    0xbb6f_c961,
];

/// `paradroplocation`'s module hash.
pub const PARADROP_LOCATION: u32 = 0xc134_9ba1;
/// `paradrop`'s module hash (the paradrop plane's script).
pub const PARADROP: u32 = 0x6dea_6fe8;
/// `paratrooper`'s module hash.
pub const PARATROOPER: u32 = 0xee1b_0a30;
/// `autogunship`'s module hash: the script of `Support Vehicle
/// (Autogunship)`, the gunship AllCon003 flies over her
/// (`Airstrike.Flyby`). Its name is from the hash (`autogunship`).
pub const AUTOGUNSHIP: u32 = 0x9ae4_b2ec;
/// `Laptop`'s module hash: the munitions laptops (`Munitions (Laptop)`).
/// From samples (its Lua): awake, a blip on the map and a wait for the
/// hero to pick it up (`Event.WeaponEvent { "hero", "pickup", "Laptop" }`);
/// then a `MunitionsPickup` post, a support item's stock up by one, the
/// PDA's `UpdateSupport` and Fiona's line.
pub const LAPTOP: u32 = 0x4068_2f05;

/// `islandfortress`'s module hash: the script of the island fortress
/// (`_island_bld_fortress01`'s `ObjectScript`). Its `OnStateChange` hears
/// the part of node `cf37044a` go to state `694683eb` and brings the
/// fortress down slice by slice (`KillNode`: `Object.GetNodeHealth`, then
/// `ObjectState.SendDamage` of 1 and a timer for the slices next to it,
/// [`crate::node_damage`]).
pub const ISLAND_FORTRESS: u32 = 0x37b3_668c;

/// `dropoff`'s module hash: the script of the `DropPoint (..)` templates
/// (13 placed). Its name is from the hash. Awake, it waits 30 to 60 s
/// (`math.randf`) and has its faction's helicopter bring one of its
/// faction's cargoes there (`MrxCopterDrop.Create`): containers or a
/// vehicle (`M151 .50Cal (VZ)`, `M151 (MG) (GR)`, `NGLV (MG)`, `EXT`,
/// `HMMWV (Armored) (50Cal)`, `T300 (M60)`), once each time it wakes.
pub const DROPOFF: u32 = 0x8fc9_ade1;
/// `Goal`'s module hash (`name_hash("Goal")`): the soccer ball whose goal
/// pays cash. From samples (its script, block `resident`): once awake it
/// waits for itself to enter the boundary `LR_Goal`; then, with the
/// `_global_soccergoal 0x000b0982` object about, Fiona's `va3fio12`, $100 000
/// (`MrxPmc.AddCashQty`) and the boundary removed. One placed in the
/// layers.
pub const GOAL: u32 = 0xad61_48d4;

/// `pursuitcopter`'s module hash.
pub const PURSUIT_COPTER: u32 = 0x3e29_6216;

/// `pmcgate`'s module hash.
pub const PMC_GATE: u32 = 0xff56_2dd6;
/// `repairpad`'s module hash.
pub const REPAIR_PAD: u32 = 0xcd56_1a19;

/// `collectable`'s module hash.
pub const COLLECTABLE: u32 = 0xb8c4_9381;

/// `crate`'s module hash.
pub const SUPPLY_CRATE: u32 = 0x33ed_14de;

/// `Alarm`'s module hash.
pub const ALARM: u32 = 0xbe65_fdd0;

/// The entities with a component, its own records.
/// `SkirmishZone` records' formation names (the word at +4), by entity or
/// template.
fn skirmish_points(layer: &Layer) -> HashMap<u32, u32> {
    layer
        .component("SkirmishZone")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, r)| r.len() >= 8)
        .map(|(e, r)| (e, u32::from_le_bytes([r[4], r[5], r[6], r[7]])))
        .collect()
}

/// `LocalizedName` records' string table keys, by entity or template.
fn localized_names(layer: &Layer) -> HashMap<u32, u32> {
    let mut keys = layer.hashes("LocalizedName");
    keys.retain(|_, k| *k != 0);
    keys
}

fn carriers(layer: &Layer, component: &str) -> HashSet<u32> {
    layer
        .component(component)
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .map(|(e, _)| e)
        .collect()
}

/// Carries out the alarm messages posted since the last tick
/// ([`crate::alarm`]): each sets its tower's flag and calls the tower's
/// script's `OnUse(tower, on)`. Returns what failed.
fn use_alarms(world: &Shared, lua: &mlua::Lua) -> Vec<String> {
    let messages = world.borrow_mut().alarms.take();
    let mut failed = Vec::new();
    for (tower, mode) in messages {
        let Some(on) = world.borrow_mut().alarms.apply(tower, mode) else {
            continue;
        };
        let script = world.borrow().alarms.scripts.get(&tower).copied();
        let Some((module, _)) = script.and_then(|h| OBJECT_SCRIPTS.iter().find(|(_, s)| *s == h))
        else {
            continue;
        };
        let result = lua
            .globals()
            .get::<mlua::Table>(*module)
            .and_then(|m| m.get::<mlua::Function>("OnUse"))
            .and_then(|f| f.call::<()>((crate::events::guid_value(tower), on)));
        if let Err(err) = result {
            failed.push(format!(
                "{module}.OnUse {tower:#x}: {}",
                first_lines(&err.to_string())
            ));
        }
    }
    failed
}

/// `DangerousBuilding`'s module hash.
pub const DANGEROUS_BUILDING: u32 = 0x5439_77f7;

/// `Tank`'s module hash (the tanks' radar blip; see [`OBJECT_SCRIPTS`]).
pub const TANK: u32 = 0xc686_ae99;

/// `Helicopter`'s module hash (the helicopters' radar blip).
pub const HELICOPTER: u32 = 0x800d_c82e;

/// `Airplane`'s module hash (the F35b's radar blip).
pub const AIRPLANE: u32 = 0xf800_2bbf;

/// `SupportAirPlane`'s module hash: the script of the 29
/// `Support Vehicle (...)` templates (the airstrikes' and deliveries'
/// planes and the cruise missile). As one comes into play it blips at
/// once, `temp_radar_icon_airplane` or its type's by its label (`C130`,
/// `Mig27`, `F35`, `b2`, `f117`, `a10`, `ov10`, `cruisemissile`), size
/// 5, coloured by its faction's relation to the PMC as the vehicles' are
/// but neutral (200, 200, 200); one labelled `PMC` is made unkillable.
pub const SUPPORT_AIRPLANE: u32 = 0x1e47_a21c;

/// `Munitions`' module hash.
pub const MUNITIONS: u32 = 0xf71e_9491;

/// The second field of each `ObjectScript` record (#f85f27c8, after the
/// script's hash), by entity: what the engine hands the script
/// ([`Entity::script_data`]).
fn script_data(layer: &Layer) -> HashMap<u32, u32> {
    layer
        .component("ObjectScript")
        .and_then(|c| c.records())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(e, r)| Some((e, u32::from_le_bytes(r.get(4..8)?.try_into().ok()?))))
        .collect()
}

/// How near a friendly faction gate she is logged at, metres: its script's
/// opening reach.
const GATE_SEEN: f32 = 20.0;

/// How she stands by a gate, as its log line tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AtGate {
    /// The vehicle she rides.
    riding: Option<u32>,
    /// Whether the gates still hear her last honk.
    heard: bool,
    /// Whether her disguise holds.
    disguised: bool,
}

/// The faction labels a gate may carry, and the faction manager's
/// abbreviation for each.
const GATE_FACTIONS: [(&str, Option<&str>); 6] = [
    ("Allied", Some("All")),
    ("China", Some("Chi")),
    ("Guerilla", Some("Gur")),
    ("OC", Some("Oil")),
    ("Pirate", Some("Pir")),
    ("VZ", Some("Vza")),
];

/// The faction of a gate or vehicle by its labels, as [`GATE_FACTIONS`]
/// has it.
pub(crate) fn gate_faction(o: &Object) -> Option<(&'static str, Option<&'static str>)> {
    let labels = o.all_labels();
    (GATE_FACTIONS.iter())
        .find(|(label, _)| labels.contains(&name_hash(label)))
        .copied()
}

/// `friendlygate`'s module hash.
pub const FRIENDLY_GATE: u32 = 0x6d4f_9301;

/// Runs the object scripts of `entities` (see [`OBJECT_SCRIPTS`]) as their
/// layer comes in (`load`) or goes. Returns what failed.
fn activate(lua: &mlua::Lua, entities: &[Entity], load: bool) -> Vec<String> {
    entities
        .iter()
        .filter_map(|e| {
            let run = object_script(lua, e.script?, load, e.guid, e.script_data)?;
            run.err().map(|f| format!("{f} {}", e.name))
        })
        .collect()
}

/// Runs object script `script` on `guid` as it comes into play (`load`:
/// `OnActivate(guid, nil, data)`) or goes (`OnDeactivate`), if it is one
/// of [`OBJECT_SCRIPTS`]; what failed, as `Module.Call: error`.
fn object_script(
    lua: &mlua::Lua,
    script: u32,
    load: bool,
    guid: u32,
    data: Option<u32>,
) -> Option<Result<(), String>> {
    let (module, _) = OBJECT_SCRIPTS.iter().find(|(_, s)| *s == script)?;
    let call = if load { "OnActivate" } else { "OnDeactivate" };
    // A script defining no such hook (the trees' have only
    // `OnStateChange`) has nothing to run.
    let module_table = lua.globals().get::<mlua::Table>(*module).ok();
    if module_table
        .as_ref()
        .is_some_and(|m| matches!(m.get::<mlua::Value>(call), Ok(mlua::Value::Nil)))
    {
        return None;
    }
    Some(
        lua.globals()
            .get::<mlua::Table>(*module)
            .and_then(|m| m.get::<Option<mlua::Function>>(call))
            .and_then(|f| match f {
                Some(f) => f.call::<()>((crate::events::guid_value(guid), mlua::Value::Nil, data)),
                None => Ok(()),
            })
            .map_err(|err| format!("{module}.{call}: {}", first_lines(&err.to_string()))),
    )
}

/// The names the scripts define themselves, which read nil rather than a
/// stub while unset ([`ScriptHost::script_names`]): those they assign as
/// globals, and the keys they assign in tables that no script reads as a
/// global. An object's field the scripts set only on some objects
/// (`HomingMissile`'s `self.TimerEvent`) falls back through its class to
/// the globals when unset; there it must read nil, as on the 360, or the
/// script takes it as set.
fn script_defined(
    names: impl IntoIterator<Item = (m2_assets::lua::NameUse, String)>,
) -> BTreeSet<String> {
    use m2_assets::lua::NameUse;
    let (mut globals, mut fields, mut read) = (BTreeSet::new(), BTreeSet::new(), HashSet::new());
    for (u, n) in names {
        match u {
            NameUse::SetGlobal => {
                globals.insert(n);
            }
            NameUse::SetField => {
                fields.insert(n);
            }
            NameUse::GetGlobal => {
                read.insert(n);
            }
            _ => {}
        }
    }
    globals.extend(fields.into_iter().filter(|n| !read.contains(n)));
    globals
}

/// The first lines of a (Lua) error, on one line.
pub fn first_lines(s: &str) -> String {
    s.lines().take(4).collect::<Vec<_>>().join(" | ")
}

/// Whether a boundary region is one she must keep out of: from samples,
/// the two regions with a `BoundaryData` record are the HQs' exclusions
/// (`Boundary_ALHQ_Exclusion`, `Boundary_CHHQ_Exclusion`), the only ones
/// so named; the record itself isn't decoded.
pub(crate) fn is_exclusion(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with("_exclusion")
}

#[cfg(test)]
mod tests {
    /// From the 360 code: `Pg.SaveGame("retry")` writes the save during
    /// the call. The wrapped native keeps it before it returns, for the
    /// retry slot only, so what the scripts do next in the same tick (a
    /// cancel) is not in it.
    #[test]
    fn the_retry_save_is_kept_during_the_call() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            got = {}
            Pg = { SaveGame = function(slot) got[#got + 1] = "native " .. slot return true end }
            state = "active"
            function __m2_keep_retry() got[#got + 1] = "kept " .. state end
            "#,
        )
        .exec()
        .unwrap();
        assert!(lua.load(RETRY_AT_CALL).eval::<bool>().unwrap());
        lua.load(r#"assert(Pg.SaveGame("retry")) state = "cancelled" Pg.SaveGame("autosave")"#)
            .exec()
            .unwrap();
        let got: Vec<String> = lua.load("return got").eval().unwrap();
        assert_eq!(got, ["native retry", "kept active", "native autosave"]);
        // Without Pg.SaveGame, nothing is wrapped.
        let bare = mlua::Lua::new();
        assert!(!bare.load(RETRY_AT_CALL).eval::<bool>().unwrap());
    }

    // `dropoff` is run under the name its hash is of.
    #[test]
    fn the_drop_points_are_run_by_their_name() {
        assert_eq!(m2_assets::name_hash("dropoff"), super::DROPOFF);
        assert!(
            super::OBJECT_SCRIPTS
                .iter()
                .any(|&(n, h)| n == "dropoff" && h == super::DROPOFF)
        );
    }

    // `autogunship` is run, under the name its hash is of: the scripts'
    // globals are the module's name.
    #[test]
    fn the_autogunship_is_run_by_its_name() {
        assert_eq!(m2_assets::name_hash("autogunship"), super::AUTOGUNSHIP);
        assert!(
            super::OBJECT_SCRIPTS
                .iter()
                .any(|&(n, h)| n == "autogunship" && h == super::AUTOGUNSHIP)
        );
    }

    use super::*;

    // A key set only in tables reads nil as a global unless some script
    // reads it as one (then it may be a library not written yet).
    #[test]
    fn fields_set_in_tables_are_script_names() {
        use m2_assets::lua::NameUse::*;
        let names = script_defined([
            (SetGlobal, "Init".to_owned()),
            (SetField, "TimerEvent".to_owned()),
            (SetField, "Marker".to_owned()),
            (GetGlobal, "Marker".to_owned()),
            (Field, "AddObjective".to_owned()),
        ]);
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            ["Init", "TimerEvent"]
        );
    }

    // The version (0x82344050) has the scripts name the states a radio may
    // take over from (0x82341E88): they do so from version 11 only. Without
    // them no radio starts over the score (0x82362E30). The script is ours,
    // with the steps the game's music script takes.
    #[test]
    fn the_scripts_name_the_states_a_radio_may_take_over_from() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.run(
            r#"
            Sound.AddFactionMusic("field")
            for _, state in ipairs({ "none", "silence", "explore", "action", "source" }) do
                Sound.AddMusicState(state, 0, 0, 0, 0, 0)
                Sound.BindMusicCue("mu_" .. state, state)
            end
            Sound.SetSourceMusic("source")
            local over = { "none", "silence", "explore" }
            if Sound._GetLibVersion() >= 11 then
                Sound.ClearSourceMusicEntryStates()
                for _, state in ipairs(over) do Sound.AddSourceMusicEntryState(state) end
            else
                Sound.ClearSourceMusicTransitions()
                for _, state in ipairs(over) do Sound.SetSourceMusicTransition(state, state) end
            end
            "#,
            "music",
        )
        .unwrap();
        for (state, may) in [
            ("none", true),
            ("silence", true),
            ("explore", true),
            ("action", false),
            ("source", true),
        ] {
            m.run(&format!("Sound.TransitionMusic('{state}')"), "music")
                .unwrap();
            assert_eq!(m.music_state(), state);
            assert_eq!(m.radio_may_play(), may, "{state}");
        }
    }

    // 0x8220F0D0: more than 10 updates and nothing loading, or 30 s.
    #[test]
    fn the_streaming_wait_lasts_until_the_place_is_in() {
        assert!(!streamed_in(10, false, 0, 0.2));
        assert!(streamed_in(11, false, 0, 0.2));
        assert!(!streamed_in(5000, true, 0, 29.0));
        assert!(!streamed_in(5000, false, 1, 29.0));
        assert!(streamed_in(5000, true, 1, 30.1));
        // 0x8220FA90: the tether's wait, 30 s.
        assert!(!tethered(30.0));
        assert!(tethered(30.1));
        // In play: the game's own updates count, not the ticks.
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.set_streaming(7, true);
        m.tick(1.0 / 60.0);
        m.world.borrow_mut().game_state = "WaitForStreaming".into();
        let waits = |m: &Mission| m.world.borrow().game_state == "WaitForStreaming";
        for _ in 0..120 {
            m.tick(1.0 / 60.0);
        }
        assert!(waits(&m), "still loading after 2 s");
        assert!(m.world_stopped());
        m.set_streaming(17, false);
        m.tick(1.0 / 60.0);
        assert!(waits(&m), "10 updates");
        m.set_streaming(18, false);
        m.tick(1.0 / 60.0);
        assert!(!waits(&m));
        assert!(!m.world_stopped());
    }

    // 0x8220F0D0 with 0x836580DC: an object still to wake (its model being
    // read) holds the wait though nothing else loads.
    #[test]
    fn the_streaming_wait_lasts_until_all_near_her_are_awake() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        {
            let mut w = m.world.borrow_mut();
            let mut truck = crate::api::Object::new("A Truck", [20.0, 0.0, 0.0]);
            *truck.awake = false;
            w.insert(77, truck);
            w.unready.insert(77);
        }
        m.set_streaming(0, false);
        m.tick(1.0 / 60.0);
        assert!(m.world.borrow().wake_queue.is_pending(77));
        m.world.borrow_mut().game_state = "WaitForStreaming".into();
        for i in 0..4 {
            m.set_streaming(20 * i, false);
            m.tick(1.0 / 60.0);
        }
        assert!(m.world_stopped());
        m.world.borrow_mut().unready.clear();
        m.tick(1.0 / 60.0);
        m.tick(1.0 / 60.0);
        assert!(*m.world.borrow().objects[&77].awake);
        assert!(!m.world_stopped());
    }

    // 0x83133EEB, set over the wait: game time stands, real time runs.
    #[test]
    fn game_time_stands_while_the_place_streams_in() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.lua()
            .load(
                "game, real = 0, 0 \
                 Event.Create(Event.TimerRelative, { 0.5 }, function() game = game + 1 end) \
                 Event.Create(Event.TimerRelative, { 0.5, true }, function() real = real + 1 end)",
            )
            .exec()
            .unwrap();
        let fired = |m: &Mission| -> (i32, i32) {
            let g = m.lua().globals();
            (g.get("game").unwrap(), g.get("real").unwrap())
        };
        m.set_streaming(0, true);
        m.world.borrow_mut().game_state = "WaitForStreaming".into();
        for _ in 0..60 {
            m.tick(1.0 / 60.0);
        }
        assert_eq!(fired(&m), (0, 1));
        m.set_streaming(50, false);
        for _ in 0..60 {
            m.tick(1.0 / 60.0);
        }
        assert_eq!(fired(&m), (1, 1));
    }

    // 0x83133EEB, set as the PDA opens too (0x82213070).
    #[test]
    fn game_time_stands_while_the_pda_is_open() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.lua()
            .load(
                "game, real = 0, 0 \
                 Event.Create(Event.TimerRelative, { 0.5 }, function() game = game + 1 end) \
                 Event.Create(Event.TimerRelative, { 0.5, true }, function() real = real + 1 end)",
            )
            .exec()
            .unwrap();
        for (open, fired) in [(true, (0, 1)), (false, (1, 1))] {
            m.set_pda_paused(open);
            for _ in 0..60 {
                m.tick(1.0 / 60.0);
            }
            let g = m.lua().globals();
            let now: (i32, i32) = (g.get("game").unwrap(), g.get("real").unwrap());
            assert_eq!(now, fired, "open: {open}");
        }
    }

    /// What the world does by itself stands with the PDA open: her honk
    /// heard, a fade, a clip and a skirmish; and a line being said waits.
    #[test]
    fn the_worlds_own_clocks_stand_while_the_pda_is_open() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.run(
            r#"VO.Cue(0, "A", function(state) said = state end, {}, 1, true)"#,
            "test",
        )
        .unwrap();
        let line = m
            .take_commands()
            .into_iter()
            .find_map(|c| match c {
                Command::Say { id, .. } => Some(id),
                _ => None,
            })
            .unwrap();
        m.line_length(line, 2.0);
        m.tick(0.5);
        {
            let mut w = m.world().borrow_mut();
            w.honk_heard = 1.0;
            w.fades.insert(0xF0, (1.0, false));
            w.raw_clips.insert(0xF1, Some(1.0));
            // Alone and with no object, it ends at its first tick.
            w.skirmishes.points.push(crate::skirmish::Point {
                object: 0xF2,
                at: [0.0; 3],
                formation: 1,
                faction: 0,
                spawned: false,
                squad: Vec::new(),
            });
            w.skirmishes.fighting.push(0);
        }
        let run = |m: &mut Mission| {
            for _ in 0..30 {
                m.tick(0.1);
            }
            let said = m.lua().globals().contains_key("said").unwrap();
            let w = m.world().borrow();
            let clip = w.raw_clips[&0xF1].unwrap();
            let fade = w.fades.contains_key(&0xF0);
            (w.honk_heard, fade, clip == 1.0, w.skirmishes.ended, said)
        };
        m.set_pda_paused(true);
        assert_eq!(run(&mut m), (1.0, true, true, 0, false));
        m.set_pda_paused(false);
        assert_eq!(run(&mut m), (0.0, false, false, 1, true));
    }

    // Solano's hijack (PmcCon004): the button that answered one prompt is
    // not a wrong button for the next, however long the world has waited
    // for streaming before.
    #[test]
    fn a_press_before_a_prompt_is_not_its_after_a_streaming_wait() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.world.borrow_mut().game_state = "WaitForStreaming".into();
        m.set_streaming(0, true);
        for _ in 0..300 {
            m.tick(1.0 / 60.0);
        }
        m.set_streaming(50, false);
        m.tick(1.0 / 60.0);
        assert!(!m.world_stopped());
        let prompt = |m: &Mission, button: u32| {
            m.lua()
                .load(format!(
                    "status = nil \
                     Event.Create(Event.Minigame, {{ Player.GetLocalPlayer(), 2.5, 'press', {button} }}, \
                     function(s) status = s end)"
                ))
                .exec()
                .unwrap();
        };
        let status = |m: &Mission| m.lua().globals().get::<Option<String>>("status").unwrap();
        prompt(&m, 8);
        m.press(8);
        m.tick(1.0 / 60.0);
        assert_eq!(status(&m).as_deref(), Some("success"));
        for _ in 0..120 {
            m.tick(1.0 / 60.0);
        }
        prompt(&m, 9);
        m.tick(1.0 / 60.0);
        assert_eq!(
            status(&m),
            None,
            "the first prompt's button is not read again"
        );
        m.press(9);
        m.tick(1.0 / 60.0);
        assert_eq!(status(&m).as_deref(), Some("success"));
    }

    /// A mission whose world has waited five seconds for streaming, so the
    /// events' clock is that far behind the mission's own.
    fn after_a_streaming_wait() -> Mission {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.world.borrow_mut().game_state = "WaitForStreaming".into();
        m.set_streaming(0, true);
        for _ in 0..300 {
            m.tick(1.0 / 60.0);
        }
        m.set_streaming(50, false);
        m.tick(1.0 / 60.0);
        assert!(!m.world_stopped());
        assert!(m.now - m.events.now() > 4.0, "the clocks are apart");
        m
    }

    /// The Lua global `n` after a second more of play.
    fn count_after_a_second(m: &mut Mission) -> u32 {
        for _ in 0..60 {
            m.tick(1.0 / 60.0);
        }
        m.lua().globals().get("n").unwrap()
    }

    // OilCon003's executive: each prompt's callback puts up the next one
    // ("Follow", then "Stay": `MrxFollow._ToggleContextAction`), and the
    // press that took the first is not read again for the next.
    #[test]
    fn one_press_takes_one_prompt_after_a_streaming_wait() {
        let mut m = after_a_streaming_wait();
        m.lua()
            .load(
                "n = 0 \
                 function wait() Event.Create(Event.ContextAction, { 0, 7 }, \
                 function() n = n + 1 wait() end) end wait()",
            )
            .exec()
            .unwrap();
        m.take_context_action(7);
        assert_eq!(count_after_a_second(&mut m), 1);
        m.take_context_action(7);
        assert_eq!(count_after_a_second(&mut m), 2);
    }

    // The HQ's starters wait on their talk with a persistent event that
    // queues the briefing (`WifPmcInterior._EnableStarter`): one press read
    // again each frame started Fiona's some 47 times over (#1555).
    #[test]
    fn one_press_starts_one_talk_after_a_streaming_wait() {
        let mut m = after_a_streaming_wait();
        m.lua()
            .load(
                "n = 0 Event.CreatePersistent(Event.ContextAction, { 0, 7 }, \
                 function() n = n + 1 end)",
            )
            .exec()
            .unwrap();
        m.tick(1.0 / 60.0);
        m.take_context_action(7);
        assert_eq!(count_after_a_second(&mut m), 1);
    }

    // The verify objective waits on its targets' knock-downs with a
    // persistent event: one knock-down counts once.
    #[test]
    fn one_knock_down_is_told_once_after_a_streaming_wait() {
        let mut m = after_a_streaming_wait();
        m.lua()
            .load(
                "n = 0 Event.CreatePersistent(Event.HumanStateTransition, \
                 { 7, '*', 'KnockedDown.Idle' }, function() n = n + 1 end)",
            )
            .exec()
            .unwrap();
        m.tick(1.0 / 60.0);
        m.set_human_state(7, "KnockedDown.Idle");
        assert_eq!(count_after_a_second(&mut m), 1);
        m.set_human_state(7, "Upright.Idle");
        m.set_human_state(7, "KnockedDown.Idle");
        assert_eq!(count_after_a_second(&mut m), 2);
    }

    // `MrxStatsManager` times her weapons by persistent weapon events: one
    // drawn is told once, and not to an event made after it.
    #[test]
    fn one_weapon_drawn_is_told_once_after_a_streaming_wait() {
        let mut m = after_a_streaming_wait();
        m.weapon_event(7, "Equip", 8);
        m.tick(1.0 / 60.0);
        m.lua()
            .load(
                "n = 0 Event.CreatePersistent(Event.WeaponEvent, \
                 { 7, 'Equip' }, function() n = n + 1 end)",
            )
            .exec()
            .unwrap();
        assert_eq!(count_after_a_second(&mut m), 0);
        m.weapon_event(7, "Equip", 8);
        assert_eq!(count_after_a_second(&mut m), 1);
    }

    // The retry load hands the game its resets (0x8230C740) before the
    // scripts' load, so they come first among the commands.
    #[test]
    fn a_retry_load_sends_the_world_reset_first() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        assert!(!m.answer_retry_load(), "nothing asked");
        {
            let mut w = m.world.borrow_mut();
            w.retry_save = Some("{}".into());
            w.retry_load = true;
            w.heli_waves.start(vec![crate::heliwaves::Wave {
                count: 1,
                delay: 5.0,
                distance: 200.0,
                units: vec![(1, 1)],
            }]);
            assert!(w.heli_waves.running());
        }
        let before = m.world.borrow().commands.len();
        assert!(m.answer_retry_load());
        let w = m.world.borrow();
        assert_eq!(w.commands.get(before), Some(&Command::LoadReset));
        assert!(!w.heli_waves.running(), "the waves stop (0x8223B390)");
        drop(w);
        assert!(!m.answer_retry_load(), "once");
    }

    /// 0x823911F0: a laser designator's callback (`LaserFinished`,
    /// handed to `Airstrike.EquipDesignator`) runs once at the lock, with
    /// its data and then the target object, which follows the beam.
    #[test]
    fn a_laser_lock_hands_its_callback_the_target_on_the_beam() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.lua()
            .load(
                r#"
                calls = 0
                local item = { name = "laser item" }
                local function finished(self, target)
                    calls = calls + 1
                    who = self.name
                    seen = target
                    x, y, z = Object.GetPosition(target)
                end
                Airstrike.EquipDesignator(Player.GetCharacter(1), "Laser Designator", finished, { item }, false)
                "#,
            )
            .exec()
            .unwrap();
        let g = m.laser_beam(PLAYER, [10.0, 1.0, 20.0]);
        assert_eq!(m.laser_beam(PLAYER, [12.0, 1.0, 21.0]), g, "one target");
        assert!(m.laser_locked(PLAYER));
        let lua = m.lua();
        let get = |n: &str| lua.globals().get::<mlua::Value>(n).unwrap();
        assert_eq!(lua.globals().get::<u32>("calls").unwrap(), 1);
        assert_eq!(lua.globals().get::<String>("who").unwrap(), "laser item");
        assert_eq!(crate::events::as_guid(&get("seen")), Some(g));
        assert_eq!(lua.globals().get::<f32>("x").unwrap(), 12.0);
        // Once only; the target keeps following the beam until let go.
        assert!(!m.laser_locked(PLAYER));
        m.laser_beam(PLAYER, [30.0, 1.0, 5.0]);
        assert_eq!(m.world.borrow().objects[&g].position, [30.0, 1.0, 5.0]);
        m.laser_released(PLAYER);
        assert_ne!(m.laser_beam(PLAYER, [0.0; 3]), g);
    }

    /// An island tree no layer places becomes an object of its template's
    /// script as it burns, which then hears its states: the palms' script
    /// plays its burnt material animation on `FireDebrisState`.
    #[test]
    fn a_burning_tree_runs_its_templates_script() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.world
            .borrow_mut()
            .template_scripts
            .insert("_global_env_palmtree01".into(), (TREE_SCRIPTS[0], None));
        m.lua()
            .load(
                r#"
                tree_2dc6b6ed = {
                    OnActivate = function(g) activated = g end,
                    OnStateChange = function(g, machine, state)
                        if state == String.GetHash("FireDebrisState") then
                            Event.Create(Event.ObjectIsReady, { g }, function()
                                Object.PlayMaterialAnimation(g, "global_env_treepalm_anim", false)
                            end, {})
                        end
                    end,
                }
                "#,
            )
            .exec()
            .unwrap();
        let tree = 0xf001_0002;
        assert!(!m.adopt_scripted(tree, "_global_env_nothing", [0.0; 3]));
        assert!(m.adopt_scripted(tree, "_GLOBAL_ENV_PALMTREE01", [1.0, 2.0, 3.0]));
        assert_eq!(
            m.lua().globals().get::<Value>("activated").unwrap(),
            crate::events::guid_value(tree)
        );
        m.take_commands();
        m.object_state_changed(tree, 0, 0x4c88_281b);
        m.tick(0.25);
        m.tick(0.25);
        let played = m.take_commands().into_iter().any(|c| {
            matches!(c, Command::MaterialAnimation { guid, ref name, looped: false }
                if guid == tree && name == "global_env_treepalm_anim")
        });
        assert!(played);
    }

    // Placed, an object with node health has its template's Health before
    // anything asks for its table.
    #[test]
    fn a_placed_object_with_node_health_takes_its_templates_health() {
        let mut data = GameData::default();
        let mut e = villa_tank();
        e.template = Some("_island_bld_fortress01".into());
        let guid = e.guid;
        data.layers.insert("test_layer".into(), vec![e]);
        data.template_nodes.insert(
            "_island_bld_fortress01".into(),
            crate::node_damage::TemplateNodes {
                records: Vec::new(),
                health: Some(4000.0),
            },
        );
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        m.preload("test_layer");
        let w = m.world().borrow();
        assert_eq!(
            (w.objects[&guid].health, w.objects[&guid].max_health),
            (4000.0, 4000.0)
        );
        assert!(w.node_tables.is_empty());
    }

    #[test]
    fn an_entity_is_found_by_its_script_in_any_layer() {
        let mut data = GameData::default();
        let mut e = villa_tank();
        e.script = Some(ISLAND_FORTRESS);
        let (guid, at) = (e.guid, e.at);
        data.layers.insert("vz_q3".into(), vec![e]);
        let m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        assert_eq!(
            m.entity_with_script(ISLAND_FORTRESS),
            Some(("vz_q3".into(), guid, at))
        );
        assert_eq!(m.entity_with_script(0x1234), None);
    }

    #[test]
    fn the_object_scripts_are_named_by_their_hash() {
        // Unnamed in the archives: named by their hash.
        for (name, hash) in OBJECT_SCRIPTS {
            if name.starts_with("tree_") {
                assert_eq!(name, format!("tree_{hash:08x}"));
            } else {
                assert_eq!(name_hash(name), hash, "{name}");
            }
        }
    }

    #[test]
    fn landing_zones_come_from_names() {
        assert_eq!(landing_zone("01_pmc_hq_lz_playerone"), Some((1, 1)));
        assert_eq!(landing_zone("30_chi_hqb_lz_PlayerTwo"), Some((30, 2)));
        assert_eq!(landing_zone("03_mar_airport_llz_playerone"), Some((3, 1)));
        assert_eq!(landing_zone("lz_helipad_playerone"), None);
        assert_eq!(landing_zone("06_gua_upperclass_playerone"), None);
    }

    #[test]
    fn the_players_subtitles_and_tutorials_reach_the_scripts() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let ask = |m: &Mission| {
            m.lua()
                .load("return { Sys.SubtitlesEnabled(), Sys.TutorialsEnabled() }")
                .eval::<Vec<bool>>()
                .unwrap()
        };
        assert_eq!(ask(&m), [true, true]);
        m.set_tutorials(false);
        assert_eq!(ask(&m), [true, false]);
        m.set_subtitles(false);
        m.set_tutorials(true);
        assert_eq!(ask(&m), [false, true]);
    }

    // From the 360 code (0x8233BF58): `Player.GetCamera(player)` answers
    // that player's camera; here the one camera, named by the player, as
    // the camera calls take it (`crate::script_camera`). Registered once:
    // a second registration installed later wins silently.
    #[test]
    fn the_players_camera_is_named_by_the_player_and_registered_once() {
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let same: bool = m
            .lua()
            .load("local p = Player.GetLocalPlayer() return Player.GetCamera(p) == p")
            .eval()
            .unwrap();
        assert!(same);
        let sources = [include_str!("api.rs"), include_str!("hijack.rs")];
        let count: usize = sources
            .iter()
            .map(|s| s.matches(r#"add(&player, "GetCamera""#).count())
            .sum();
        assert_eq!(count, 1, "Player.GetCamera registered {count} times");
    }

    /// A stand-in for `MrxPlayer.OnPlayerJoined`: keeps what it was
    /// called with and spawns her template, as the script does.
    const JOINED: &str = r#"
        calls = 0
        Player.SetPlayerJoinedCallback(function(n, name, profile, isLocal, controller)
            calls = calls + 1
            got = { n, name, profile.iIndex, profile.iUpgrade, profile.iCostume,
                    isLocal, controller }
            her = Pg.Spawn("jen", 10, 20, 30, 90, false, false, false)
            other = Pg.Spawn("jen", 10, 20, 30, 90, false, false, false)
        end)
    "#;

    // Off unless asked for: the joined callback is kept and never called.
    #[test]
    fn the_joined_callback_is_not_called_by_default() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.run(JOINED, "joined").unwrap();
        m.tick(0.5);
        assert!(!m.player_joined());
        assert_eq!(m.lua().load("return calls").eval::<i64>().unwrap(), 0);
    }

    // From the 360 code (0x82467230): the callback is called once for
    // local player 0 with (0, name, { iIndex, iUpgrade, iCostume }, true,
    // 0), the costume being the profile's. Her character stays the game's
    // (invented): the callback's first spawn answers it and makes nothing,
    // and a later spawn is an ordinary one.
    #[test]
    fn the_joined_callback_is_called_once_for_her_with_the_switch_on() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [1.0, 2.0, 3.0]).unwrap();
        m.set_script_join(true);
        // No callback yet: nothing to call, and it is tried again later.
        m.tick(0.5);
        assert!(!m.player_joined());
        m.run(&format!("Player.SetProfileCostume(4) {JOINED}"), "joined")
            .unwrap();
        m.take_commands();
        m.tick(0.5);
        m.tick(0.5);
        assert!(m.player_joined());
        let got: (i64, String, i64, i64, f64, bool, i64) = m
            .lua()
            .load("return got[1], got[2], got[3], got[4], got[5], got[6], got[7]")
            .eval()
            .unwrap();
        assert_eq!(got, (0, "Jennifer".to_owned(), 3, 0, 4.0, true, 0));
        assert_eq!(m.lua().load("return calls").eval::<i64>().unwrap(), 1);
        let (her, other): (bool, bool) = m
            .lua()
            .load("return her == Player.GetLocalCharacter(), other == her")
            .eval()
            .unwrap();
        assert!(her && !other);
        let w = m.world.borrow();
        assert_eq!(w.joined_template.as_deref(), Some("jen"));
        assert_eq!(w.objects[&PLAYER].position, [1.0, 2.0, 3.0]);
        assert!(!w.joining);
    }

    #[test]
    fn a_layer_entity_is_placed_where_the_game_says() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.world.borrow_mut().entities.insert(5, [0.0; 3]);
        m.place(5, [1.0, 2.0, 3.0], 0.0);
        assert_eq!(m.world.borrow().entities[&5], [1.0, 2.0, 3.0]);
    }

    // A starter's talk set up before its object is in play (the HQ
    // entrance's `Starter_Oil5_Entrance`, a transform-only locator of
    // `layers_static`) is on offer with no place, so nothing can be
    // offered to her; once its layer's entity is in, the talk stands
    // there with the scripts' reach, until the scripts take it away.
    #[test]
    fn a_talk_has_a_place_only_once_its_object_is_in_play() {
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.lua()
            .load(
                r#"Pg.AddContextAction(0x142aed, "[ContextAction.Talk]", 2, 0, 0, 255, 2, false)"#,
            )
            .exec()
            .unwrap();
        let talk = |m: &Mission| {
            m.context_actions()
                .into_iter()
                .find(|(g, ..)| *g == 0x142aed)
                .map(|(_, at, text, reach)| (at, text, reach))
        };
        assert_eq!(
            talk(&m),
            Some((None, "[ContextAction.Talk]".to_owned(), 2.0))
        );
        let entrance = [2542.9, -33.8, 1498.8];
        m.world.borrow_mut().entities.insert(0x142aed, entrance);
        assert_eq!(
            talk(&m),
            Some((Some(entrance), "[ContextAction.Talk]".to_owned(), 2.0))
        );
        m.lua()
            .load("Pg.RemoveContextAction(0x142aed)")
            .exec()
            .unwrap();
        assert_eq!(talk(&m), None);
    }

    // In an HQ as the scripts have it: from `MrxHq.GlobalEnter`'s
    // invincibility for "HQ" on her character to `GlobalExit` taking it
    // away; other reasons don't count.
    #[test]
    fn in_an_hq_from_global_enter_to_global_exit() {
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let run = |code: &str| m.lua().load(code).exec().unwrap();
        assert!(!m.in_hq());
        run(r#"Object.SetInvincible(Player.GetCharacter(1), true, "Cinematic")"#);
        assert!(!m.in_hq());
        run(r#"Object.SetInvincible(Player.GetCharacter(1), true, "HQ")"#);
        assert!(m.in_hq());
        run(r#"Object.SetInvincible(Player.GetCharacter(1), false, "HQ")"#);
        assert!(!m.in_hq());
    }
    // A contract on offer is the HQ's own when she is inside the PMC's and
    // its starter is one of the HQ's (PmcCon031's PmcBoss, Fiona): each
    // gives the object its talk is on, once the scripts have set it. The
    // UP entrance's OilStarter5 (OilCon021) is a faction HQ's, outside;
    // another of the HQ's starters (a recruit) offers neither.
    #[test]
    fn a_contracts_starter_is_the_hqs_own_by_its_starters() {
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.lua()
            .load(
                r#"
                WifPmcInterior = { _bInside = true, _tStarters = {
                    PmcBoss = {},
                    Recruit = { uStarter = 0xc73ec },
                } }
                WifMissionData = { tMissionData = {
                    PmcCon031 = { sStarter = "PmcBoss" },
                    OilCon021 = { sStarter = "OilStarter5" },
                } }
                "#,
            )
            .exec()
            .unwrap();
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let both = ids(&["OilCon021", "PmcCon031"]);
        // Fiona not set yet: her contract's starter is pending.
        assert_eq!(m.own_hq_starters(&both), [None]);
        m.lua()
            .load("WifPmcInterior._tStarters.PmcBoss.uStarter = 0x400001f7")
            .exec()
            .unwrap();
        assert_eq!(m.own_hq_starters(&both), [Some(0x400001f7)]);
        assert!(m.own_hq_starters(&ids(&["OilCon021"])).is_empty());
        assert!(m.own_hq_starters(&[]).is_empty());
        m.lua()
            .load("WifPmcInterior._bInside = false")
            .exec()
            .unwrap();
        assert!(m.own_hq_starters(&ids(&["PmcCon031"])).is_empty());
    }
    #[test]
    fn the_skip_to_mission_switch_reaches_the_bootstrap_once() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let ask = |m: &Mission| {
            m.lua()
                .load("return Sys.GetSkipMission(), Sys.GetINIBriefing()")
                .eval::<(Option<String>, bool)>()
                .unwrap()
        };
        assert_eq!(ask(&m), (None, false));
        m.set_skip_mission("GurCon053", true);
        assert_eq!(ask(&m), (Some("GurCon053".into()), true));
        // The bootstrap clears it once taken, as the engine's INI switch.
        m.lua().load("Sys.SetSkipMission('')").exec().unwrap();
        assert_eq!(ask(&m).0, None);
    }

    #[test]
    fn skip_mode_ends_after_the_start() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.run(
            "MrxCheatBootstrap = { IsSkipModeEnabled = function() return false end }",
            "cheats",
        )
        .unwrap();
        m.start();
        let on = |m: &Mission| {
            m.lua()
                .load("return MrxCheatBootstrap.IsSkipModeEnabled()")
                .eval::<bool>()
                .unwrap()
        };
        assert!(on(&m), "the start turns it on");
        m.end_skip_mode();
        assert!(!on(&m));
        assert!(
            m.take_log()
                .iter()
                .any(|l| l == "skip mode: off after the start (the scripts' own: false)")
        );
        // Scripts whose own says yes are told no all the same.
        m.run(
            "__m2_own_skip_mode = function() return true end",
            "own says yes",
        )
        .unwrap();
        m.end_skip_mode();
        assert!(!on(&m));
    }

    /// With skip mode on, only a Retry's load teleports her; skip mode
    /// answers yes again afterwards.
    #[test]
    fn a_retry_teleports_her_in_skip_mode_too() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.run(
            r#"
            MrxCheatBootstrap = { IsSkipModeEnabled = function() return true end }
            moved = 0
            MrxUtil = { TeleportHeroesToLocations = function(_, done)
                if not MrxCheatBootstrap.IsSkipModeEnabled() then moved = moved + 1 end
                done()
            end }
            called = 0
            function go()
                MrxUtil.TeleportHeroesToLocations({}, function() called = called + 1 end)
            end
            "#,
            "util",
        )
        .unwrap();
        m.retry_teleports();
        let count = |m: &Mission, what: &str| {
            m.lua()
                .load(format!("return {what}"))
                .eval::<u32>()
                .unwrap()
        };
        m.run("go()", "first start").unwrap();
        assert_eq!((count(&m, "moved"), count(&m, "called")), (0, 1));
        m.world().borrow_mut().load_is_retry = true;
        m.run("go()", "retry").unwrap();
        assert_eq!((count(&m, "moved"), count(&m, "called")), (1, 2));
        assert!(
            m.lua()
                .load("return MrxCheatBootstrap.IsSkipModeEnabled()")
                .eval::<bool>()
                .unwrap()
        );
    }

    #[test]
    fn the_scripts_free_support_items_reach_the_game() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.follow_freebies();
        assert!(m.take_log().iter().any(|l| l.contains("no MrxSupportData")));
        m.run(
            r#"
            MrxSupportData = { tGiven = {} }
            function MrxSupportData.AddFreebie(sKey, nQty, uPlayer, bFlag, nLimit)
                local t = MrxSupportData.tGiven
                t[sKey] = math.min((t[sKey] or 0) + nQty, nLimit or 99)
            end
            function MrxSupportData.RemoveFreebie(sKey)
                MrxSupportData.tGiven[sKey] = nil
            end
            "#,
            "support data",
        )
        .unwrap();
        m.follow_freebies();
        m.run(
            r#"
            MrxSupportData.AddFreebie("VzaCon01_SatBomb", 1, nil, nil, 1)
            MrxSupportData.AddFreebie("VzaCon01_SatBomb", 1, nil, nil, 1)
            assert(MrxSupportData.tGiven.VzaCon01_SatBomb == 1)
            MrxSupportData.RemoveFreebie("VzaCon01_SatBomb")
            assert(MrxSupportData.tGiven.VzaCon01_SatBomb == nil)
            MrxSupportData.AddFreebie("Flare", 2)
            "#,
            "give",
        )
        .unwrap();
        let bomb = || Command::Freebie {
            key: "VzaCon01_SatBomb".into(),
            quantity: 1,
            limit: Some(1),
        };
        assert_eq!(
            m.take_commands(),
            [
                bomb(),
                bomb(),
                Command::RemoveFreebie("VzaCon01_SatBomb".into()),
                Command::Freebie {
                    key: "Flare".into(),
                    quantity: 2,
                    limit: None
                }
            ]
        );
    }

    #[test]
    fn a_conversation_moves_on_as_each_line_ends() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.run(
            r#"
            local function second(state) VO.Cue(0, "B", function() heard = state end) end
            VO.Cue(0, "A", second, {}, 1, true)
            -- Less important than A, the radio's line: it may not play.
            refused = VO.Cue(0, "D", function(state) d = state end)
            VO.Cue(1, "C", function(state) c = state end)
            VO.Cancel(1, "C", true)
            ordered = VO.PRIORITY_CINEMATIC < VO.PRIORITY_SCRIPTED_CONTRACT
            "#,
            "test",
        )
        .unwrap();
        let say = |id, cue: &str| Command::Say {
            id,
            speaker: None,
            cue: cue.into(),
        };
        assert_eq!(
            m.take_commands(),
            [
                say(1, "A"),
                Command::Say {
                    id: 2,
                    speaker: Some(1),
                    cue: "C".into()
                },
                Command::Hush(2)
            ]
        );
        // The call as the scripts made it, for the log.
        assert!(
            m.take_log()
                .iter()
                .any(|l| l == r#"  print VO.Cancel(1, "C"): speaker Some(1), stops lines [2]"#)
        );
        m.tick(0.1);
        m.line_length(1, 1.0);
        m.tick(0.5);
        assert!(m.take_commands().is_empty());
        m.tick(0.6);
        assert_eq!(m.take_commands(), [say(3, "B")]);
        for _ in 0..60 {
            m.tick(0.1);
        }
        let g = m.host.lua().globals();
        assert_eq!(g.raw_get::<String>("heard").unwrap(), "complete");
        // The refused line and the cancelled one are told so.
        assert!(!g.raw_get::<bool>("refused").unwrap());
        assert_eq!(g.raw_get::<String>("d").unwrap(), "failed");
        assert_eq!(g.raw_get::<String>("c").unwrap(), "cancel");
        let log = m.take_log();
        for line in [
            "line D refused (failed)",
            "line C cut off (cancel)",
            "line A ended",
        ] {
            assert!(log.iter().any(|l| l.ends_with(line)), "{line}: {log:?}");
        }
        assert!(g.raw_get::<bool>("ordered").unwrap());
    }

    /// A conversation stopped for another (as `MrxVoSequence.Stop` does)
    /// ignores its lines' ends only while it stops them: told a tick
    /// later, the old line's callback would move the new one on.
    #[test]
    fn a_cut_off_line_is_told_inside_the_call_that_cuts_it_off() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.run(
            r#"
            told = {}
            local function note(name)
                return function(state) table.insert(told, name .. " " .. state) end
            end
            VO.Cue(0, "A", note("A"), {}, 2)
            VO.Cancel(0, "A")
            table.insert(told, "cancelled")
            VO.Cue(0, "B", note("B"), {}, 2)
            VO.Cue(0, "C", function(state)
                note("C")(state)
                -- The line that cuts this one off is not playing yet.
                VO.Cue(0, "E", note("E"), {}, 3)
            end, {}, 2)
            table.insert(told, "cued")
            VO.Cue(0, "D", note("D"), {}, 4)
            table.insert(told, "refused")
            VO.Cue(0, "F", note("F"), {}, 1)
            VO.CancelAll()
            table.insert(told, "all")
            told = table.concat(told, ", ")
            "#,
            "test",
        )
        .unwrap();
        let g = m.host.lua().globals();
        assert_eq!(
            g.raw_get::<String>("told").unwrap(),
            "A cancel, cancelled, B cancel, cued, D failed, refused, C cancel, F cancel, \
             E cancel, all"
        );
    }

    #[test]
    fn invincible_while_any_reason_holds() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.run(
            r#"
            local hero = Player.GetCharacter(1)
            Object.SetInvincible(hero, true, "MrxState")
            Object.SetInvincible(hero, true, "Fanfare")
            Object.SetInvincible(hero, false, "MrxState")
            Object.SetInvincible(hero, false, "Fanfare")
            "#,
            "test",
        )
        .unwrap();
        let on = |on| Command::Invincible { guid: PLAYER, on };
        assert_eq!(m.take_commands(), [on(true), on(false)]);
    }

    /// `Event.ObjectHealthLessThan` as ChiCon001 waits for its VIP at half
    /// health: `{ target, Object.GetHealth(target) / 2 }`.
    #[test]
    fn a_health_less_than_watch_fires_below_its_figure() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.run(
            r#"
            halved, args = 0, -1
            local hero = Player.GetCharacter(1)
            Event.Create(Event.ObjectHealthLessThan, { hero, Object.GetHealth(hero) / 2 },
                function(...) halved = halved + 1; args = select('#', ...) end)
            "#,
            "test",
        )
        .unwrap();
        let full: f64 = m
            .lua()
            .load("return Object.GetHealth(Player.GetCharacter(1))")
            .eval()
            .unwrap();
        m.tick(0.1);
        m.set_health(PLAYER, (full * 0.6) as f32);
        m.tick(0.1);
        let g = m.lua().globals();
        assert_eq!(g.raw_get::<i64>("halved").unwrap(), 0);
        m.set_health(PLAYER, (full * 0.4) as f32);
        m.tick(0.1);
        m.tick(0.1);
        assert_eq!(g.raw_get::<i64>("halved").unwrap(), 1);
        // The engine passes nothing of its own.
        assert_eq!(g.raw_get::<i64>("args").unwrap(), 0);
    }

    #[test]
    fn health_watches_pass_the_health_and_the_comparison() {
        // MrxHq: `{ hq, "*", "<=", 1 }`; a contract: `{ her, "<", 40 }`.
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.run(
            r#"
            got, low, part = {}, nil, 0
            local hero = Player.GetCharacter(1)
            Event.Create(Event.ObjectHealth, { hero, "<", 40 },
                function(tag, h, how) got = { tag, h, how } end, { "low" })
            Event.Create(Event.ObjectHealth, { hero, "*", "<=", 25 },
                function(h, how) low = how end)
            Event.Create(Event.ObjectHealth, { hero, "wing_l", "<", 99 },
                function() part = part + 1 end)
            "#,
            "test",
        )
        .unwrap();
        m.tick(0.1);
        m.set_health(PLAYER, 25.0);
        m.tick(0.1);
        m.tick(0.1);
        let (tag, h, how, low, part): (String, f64, String, String, i64) = m
            .lua()
            .load("return got[1], got[2], got[3], low, part")
            .eval()
            .unwrap();
        assert_eq!((tag.as_str(), h, how.as_str()), ("low", 25.0, "<"));
        assert_eq!(low, "<=");
        // A part she doesn't have never holds.
        assert_eq!(part, 0);
    }

    // The paratrooper's own watch, its figure a string: the 360 reads it
    // through Lua's conversion, so it holds below 100.
    #[test]
    fn a_health_watch_reads_a_figure_given_as_text() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        let man = m.spawn("Allied Paratrooper", [0.0, 100.0, 0.0]).unwrap();
        m.run(
            &format!(
                r#"
                shed = 0
                Event.Create(Event.ObjectHealth, {{ Sys.StringToGuid('{man:#x}'), "<", "100" }},
                    function() shed = shed + 1 end)
                "#
            ),
            "test",
        )
        .unwrap();
        m.tick(0.1);
        m.set_health(man, 120.0);
        m.tick(0.1);
        assert_eq!(m.lua().globals().raw_get::<i64>("shed").unwrap(), 0);
        m.set_health(man, 90.0);
        m.tick(0.1);
        m.tick(0.1);
        assert_eq!(m.lua().globals().raw_get::<i64>("shed").unwrap(), 1);
    }

    // The paradrop locations name a plane the data lacks ("paradop"): the
    // flyby is of the program's fallback, `b52_ghost`; a plane it has
    // flies as named.
    #[test]
    fn a_flyby_of_a_template_the_data_lacks_is_of_the_fallback() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.world.borrow_mut().template_names.extend([
            "b52_ghost".to_owned(),
            "support vehicle (paradrop_al)".to_owned(),
        ]);
        m.take_commands();
        m.run(
            r#"
            Airstrike.Flyby("Support Vehicle (paradop_al)", -50, 300, 0, 0, 100, 40)
            Airstrike.Flyby("Support Vehicle (Paradrop_AL)", -50, 300, 0, 0, 100, 40)
            "#,
            "test",
        )
        .unwrap();
        let flown: Vec<String> = m
            .take_commands()
            .into_iter()
            .filter_map(|c| match c {
                Command::Flyby { what, .. } => Some(what),
                _ => None,
            })
            .collect();
        assert_eq!(flown, ["b52_ghost", "Support Vehicle (Paradrop_AL)"]);
        assert!(OBJECT_SCRIPTS.contains(&("paradroplocation", PARADROP_LOCATION)));
        assert!(OBJECT_SCRIPTS.contains(&("paradrop", PARADROP)));
        assert!(OBJECT_SCRIPTS.contains(&("paratrooper", PARATROOPER)));
    }

    #[test]
    fn health_watches_fire_as_she_is_hurt() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.run(
            r#"
            dropped = 0
            local hero = Player.GetCharacter(1)
            Player.SetHealthClamp(1, true)
            Event.Create(Event.ObjectHealth, { hero, "<", Object.GetHealth(hero) },
                function() dropped = dropped + 1 end)
            Sound.StopSound(0, "sfx_survival_lp")
            "#,
            "test",
        )
        .unwrap();
        assert_eq!(
            m.take_commands(),
            [
                Command::HealthClamp(true),
                Command::StopSound {
                    at: None,
                    cue: "sfx_survival_lp".into()
                }
            ]
        );
        m.tick(0.1);
        m.set_health(PLAYER, 60.0);
        m.tick(0.1);
        m.tick(0.1);
        let dropped: i64 = m.lua().globals().raw_get("dropped").unwrap();
        assert_eq!(dropped, 1);
    }

    /// A save's data is read back in the game's own state, which has no
    /// `assert` (the tests' state has one): with the call in it, no save's
    /// data ever reached the scripts.
    #[test]
    fn a_saves_data_is_read_back_without_assert() {
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let lua = m.lua();
        lua.globals().raw_set("assert", mlua::Value::Nil).unwrap();
        lua.globals()
            .set("__m2_saved", "{ tM2Cheats = 7 }")
            .unwrap();
        let cheats: i64 = lua
            .load(format!("return ({LOAD_SAVED}).tM2Cheats"))
            .eval()
            .unwrap();
        assert_eq!(cheats, 7);
    }

    #[test]
    fn the_player_becomes_another_hero() {
        let data = GameData {
            template_labels: HashMap::from([("jen".to_owned(), vec![name_hash("HeroLabel")])]),
            ..GameData::default()
        };
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        m.set_max_health(PLAYER, 120.0);
        // Hurt: the new hero is whole all the same.
        m.set_health(PLAYER, 60.0);
        m.run(
            r#"
            local me = Player.GetCharacter(1)
            assert(__m2_object_name(me) == "Mattias")
            assert(Object.HasLabel(me, "mattias"))
            Object.AddLabel(me, "Scripted")
            "#,
            "before",
        )
        .unwrap();
        assert_eq!(m.set_hero("Jennifer", "Jen", 100.0), 1);
        m.run(
            r#"
            local me = Player.GetCharacter(1)
            assert(__m2_object_name(me) == "Jennifer")
            assert(Pg.GetGuidByName("Jennifer") == me)
            assert(Object.HasLabel(me, "jennifer"))
            assert(not Object.HasLabel(me, "mattias"))
            assert(Object.HasLabel(me, "HeroLabel"))
            assert(Object.HasLabel(me, "Scripted"))
            assert(Object.GetMaxHealth(me) == 100)
            assert(Object.GetHealth(me) == 100)
            "#,
            "after",
        )
        .unwrap();
        // A template the data has no labels for leaves her none of it.
        assert_eq!(m.set_hero("Chris", "Chris", 100.0), 0);
        let w = m.world().borrow();
        let p = &w.objects[&PLAYER];
        assert_eq!(p.name, "Chris");
        assert!(p.label_hashes().is_empty());
        assert_eq!(p.labels(), ["Scripted", "chris"]);
    }

    #[test]
    fn play_reports_rides_and_places() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.ride(Some(77));
        m.place(PLAYER, [1.0, 2.0, 3.0], 0.5);
        let w = m.world().borrow();
        let p = &w.objects[&PLAYER];
        assert_eq!(
            (*p.vehicle, *p.position, p.yaw),
            (Some(77), [1.0, 2.0, 3.0], 0.5)
        );
    }

    /// She sits down in the passenger's seat and slides over to drive: the
    /// scripts hear the getting in of the first and the move to the second,
    /// and hero.lua's `EnterPassengerCallback` gets all it reads.
    #[test]
    fn sliding_over_to_drive_is_told_as_a_move_between_seats() {
        use crate::vehicle_seats::SeatParams;
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let driver = SeatParams {
            driver: true,
            ..SeatParams::default()
        };
        {
            let mut w = m.world().borrow_mut();
            w.insert(77, Object::new("Jeep", [0.0; 3]));
            let seats = [
                (1, driver, true, vec![2]),
                (2, SeatParams::default(), true, vec![1]),
            ];
            w.seats.add(77, seats);
        }
        m.run(
            r#"
            heard = ""
            local function on(seats, moves)
                Event.CreatePersistent(Event.ObjectInSeat,
                    { Player.GetLocalCharacter(), 0, seats, moves },
                    function(_, _, kind, seat, step)
                        assert(Vehicle.GetSeatParams(seat))
                        heard = heard .. seats .. moves .. " " .. kind .. " " .. step .. ";"
                    end, {})
            end
            on("d", "ei")
            on("d", "e")
            on("pg", "e")
            "#,
            "watch",
        )
        .unwrap();
        m.ride_in(77, Some(1), Some(2));
        assert_eq!(m.world().borrow().driver_of(77), Some(PLAYER));
        m.tick(0.1);
        m.run(
            r#"assert(heard == "pge passenger enter;dei driver transfer;", heard)"#,
            "slid over",
        )
        .unwrap();
        // Told once: she rides it already.
        m.ride_in(77, Some(1), None);
        m.tick(0.1);
        // In by the driver's own door, only that.
        m.ride(None);
        m.run("heard = ''", "again").unwrap();
        m.ride_in(77, Some(1), None);
        m.tick(0.1);
        m.run(
            r#"assert(heard == "de driver enter;dei driver enter;", heard)"#,
            "by the driver's door",
        )
        .unwrap();
    }

    #[test]
    fn the_scripts_fade_calls_back_once_black_and_clears_after_a_fade_back() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        // MrxGui's fade as its script runs it, cut down: a queued callback
        // runs on the GUI update after the wipe; a fade back asks the
        // movie to fade out.
        m.run(
            r#"
            Fade = { _nCount = 0, _tCallbacks = {} }
            local F = Fade
            F._oFadeFlash = { CustomData = { bLoaded = false } }
            function F.GlobalFadeToBlack(f)
                table.insert(F._tCallbacks, f)
                F._nCount = F._nCount + 1
                if not F._oFadeFlash.CustomData.bLoaded then
                    F._oFadeFlash.CustomData.bLoading = true
                else
                    F._bCurrentlyFadingIn = true
                end
            end
            function F._CompleteFadeFlashLoad()
                F._oFadeFlash.CustomData.bLoaded = true
                F._oFadeFlash.CustomData.bLoading = false
                F._bCurrentlyFadingIn = true
            end
            function F._FinishFadeToBlack(w)
                F._bCurrentlyFadingIn = false
                F._bCurrentlyFadedIn = true
            end
            function F._FadeUpdate(w)
                for _, f in ipairs(F._tCallbacks) do f() end
                F._tCallbacks = {}
            end
            function F.GlobalFadeFromBlack()
                F._nCount = F._nCount - 1
                F._bCurrentlyFadedIn = false
                F._bCurrentlyFadingIn = false
            end
            function F._FinishFadeFromBlack(w) F.closed = (F.closed or 0) + 1 end
            "#,
            "fade",
        )
        .unwrap();
        let lua = m.host.lua();
        lua.load("Fade.GlobalFadeToBlack(function() called = true end)")
            .exec()
            .unwrap();
        let mut blacks = Vec::new();
        for _ in 0..30 {
            m.tick(0.1);
            blacks.push(m.black());
        }
        let lua = m.host.lua();
        assert!(lua.globals().get::<bool>("called").unwrap());
        assert_eq!(m.black(), 1.0);
        // The wipe takes the movie's two seconds.
        assert!(blacks[17] < 1.0 && blacks[21] >= 1.0, "{blacks:?}");
        // Back, and at once to black again: the fade back gives way.
        lua.load("Fade.GlobalFadeFromBlack() Fade.GlobalFadeToBlack(function() end)")
            .exec()
            .unwrap();
        for _ in 0..30 {
            m.tick(0.1);
        }
        assert_eq!(m.black(), 1.0);
        let lua = m.host.lua();
        assert_eq!(
            lua.load("return Fade.closed")
                .eval::<Option<u32>>()
                .unwrap(),
            None
        );
        lua.load("Fade.GlobalFadeFromBlack()").exec().unwrap();
        for _ in 0..30 {
            m.tick(0.1);
        }
        assert_eq!(m.black(), 0.0);
        let lua = m.host.lua();
        assert_eq!(lua.load("return Fade.closed").eval::<u32>().unwrap(), 1);
        assert!(blacks.iter().any(|&b| b > 0.0 && b < 1.0));
    }

    #[test]
    fn flown_deliveries_wait_for_the_game_to_say_they_arrived() {
        for flown in [false, true] {
            let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
            if flown {
                m.fly_deliveries();
            }
            {
                let mut w = m.world().borrow_mut();
                w.insert(80, Object::new("copter", [0.0, 100.0, 0.0]));
                let mut pilot = Object::new("pilot", [0.0, 100.0, 0.0]);
                *pilot.vehicle = Some(80);
                w.insert(81, pilot);
                w.insert(82, Object::new("crate", [0.0, 95.0, 0.0]));
            }
            m.run(
                r#"
                local copter, crate = Sys.StringToGuid("80"), Sys.StringToGuid("82")
                Object.AttachCargoToWinch(crate, copter)
                Ai.Deliver(Sys.StringToGuid("81"), 50, 0, 60, 0.5)
                "#,
                "deliver",
            )
            .unwrap();
            let at = [50.0, 0.0, 60.0];
            let moved = |m: &mut Mission| {
                m.take_commands()
                    .iter()
                    .any(|c| matches!(c, Command::Move { guid: 82, position } if *position == at))
            };
            let there = |m: &Mission| m.world().borrow().objects[&82].position == at;
            // At once, unless the game flies it.
            assert_eq!(moved(&mut m), !flown);
            assert_eq!(there(&m), !flown);
            if flown {
                m.arrived(81, at);
                assert!(moved(&mut m));
                assert!(there(&m));
            }
        }
    }

    #[test]
    fn path_points_are_placed_by_their_entity() {
        // A quarter turn about up (x goes to -z) and a move.
        let half = std::f32::consts::FRAC_PI_4;
        let placed = Placement {
            position: [10.0, 1.0, 20.0],
            rotation: [0.0, half.sin(), 0.0, half.cos()],
            ..placement()
        };
        let out = place_points(&[[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]], &placed);
        assert_eq!(out[0], [10.0, 1.0, 20.0]);
        let [x, y, z] = out[1];
        assert!((x - 10.0).abs() < 1e-5 && (y - 1.0).abs() < 1e-5 && (z - 18.0).abs() < 1e-5);
        // A rotation that isn't one counts as none.
        let bad = Placement {
            rotation: [0.0; 4],
            ..placed
        };
        assert_eq!(place_points(&[[2.0, 0.0, 0.0]], &bad), [[12.0, 1.0, 20.0]]);
    }

    fn placement() -> Placement {
        Placement {
            position: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            parent: 0,
            flags: 0,
        }
    }

    #[test]
    fn riders_go_down_with_the_vehicle_they_sit_in() {
        // From the 360 code (0x822A5D98): a vehicle's death pulls its
        // riders out and kills them, all but the player.
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let (heli, pilot, soldier, walker) = {
            let mut w = m.world.borrow_mut();
            let heli = w.spawn("UH1 Transport".into(), [0.0; 3], 0.0);
            let pilot = w.spawn("Pilot".into(), [0.0; 3], 0.0);
            let soldier = w.spawn("Soldier".into(), [0.0; 3], 0.0);
            let walker = w.spawn("Soldier".into(), [0.0; 3], 0.0);
            for g in [pilot, soldier, PLAYER] {
                if let Some(o) = w.objects.get_mut(&g) {
                    *o.vehicle = Some(heli);
                }
            }
            w.objects.get_mut(&soldier).unwrap().not_driving = true;
            w.take_commands();
            (heli, pilot, soldier, walker)
        };
        m.kill(heli);
        let w = m.world.borrow();
        for g in [pilot, soldier] {
            assert!(!w.objects[&g].alive, "{g:#x} dies with it");
            assert_eq!(w.objects[&g].vehicle, None);
        }
        assert!(w.objects[&walker].alive, "one not aboard lives");
        if let Some(her) = w.objects.get(&PLAYER) {
            assert!(her.alive, "the player is not killed by it");
        }
        let kills: Vec<_> = w
            .commands
            .iter()
            .filter_map(|c| match c {
                crate::api::Command::Kill(g) => Some(*g),
                _ => None,
            })
            .collect();
        assert_eq!(kills, [pilot, soldier]);
        // She is pulled out, alive, and the 100 posted to her is kept,
        // not dealt.
        if let Some(her) = w.objects.get(&PLAYER) {
            assert_eq!(her.vehicle, None, "she is pulled out of it");
            assert_eq!(w.wreck_damage, [(PLAYER, heli, crate::api::WRECK_DAMAGE)]);
        }
    }

    // Ended with the button still down, the last hijack never tells of its
    // release: the next one's hold waits for the button all the same.
    #[test]
    fn a_button_the_last_hijack_left_down_is_not_down_for_the_next() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.lua()
            .load(
                r#"
                heard = ""
                Scripts = { ["000000aa"] = { StartHijack = function(her)
                    Event.Create(Event.Minigame, { her, 5, "hold", 6, 1 },
                        function(status) heard = heard .. status .. " " end, {})
                    return true
                end } }
                "#,
            )
            .exec()
            .unwrap();
        let heard = |m: &Mission| m.lua().load("return heard").eval::<String>().unwrap();
        m.tick(0.1);
        m.hold(6, true);
        assert!(m.start_hijack(PLAYER, 2, 3, 0xaa));
        for _ in 0..12 {
            m.tick(0.1);
        }
        assert_eq!(heard(&m), "", "neither held nor let go");
        // Told again, as it is still down.
        m.hold(6, true);
        m.tick(0.1);
        assert_eq!(heard(&m), "success ");
    }

    // `Rider_AbortHijack` (0x822A3758) from the rider death handler: a
    // hijack of the vehicle that died is given up.
    #[test]
    fn a_hijack_of_a_vehicle_that_dies_is_aborted() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let (tank, other) = {
            let mut w = m.world.borrow_mut();
            let tank = w.spawn("M1A2".into(), [0.0; 3], 0.0);
            let other = w.spawn("M1A2".into(), [0.0; 3], 0.0);
            let crew = w.spawn("Soldier".into(), [0.0; 3], 0.0);
            w.hijack.current = Some((PLAYER, crew, tank));
            w.take_commands();
            (tank, other)
        };
        // Another vehicle's death leaves it be.
        m.kill(other);
        assert!(m.world.borrow().hijack.current.is_some());
        m.kill(tank);
        let w = m.world.borrow();
        assert_eq!(w.hijack.current, None);
        assert!(w.commands.contains(&crate::api::Command::Hijack(
            crate::hijack::HijackCommand::Aborted { hero: PLAYER }
        )));
        assert!(w.commands.contains(&crate::api::Command::Hijack(
            crate::hijack::HijackCommand::AbortDone { hero: PLAYER }
        )));
    }
    #[test]
    fn a_death_and_a_state_change_reach_the_objects_script_once() {
        let mut crate_ = villa_tank();
        crate_.script = Some(MUNITIONS);
        crate_.script_data = Some(3);
        let guid = crate_.guid;
        let mut data = GameData::default();
        data.layers.insert("test_layer".into(), vec![crate_]);
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        m.lua()
            .load(
                r#"
                deaths, states = 0, 0
                Munitions = {
                    OnDeath = function(g, n) deaths = deaths + 1; dead, dead_data = g, n end,
                    OnStateChange = function(g, machine, state, n)
                        states = states + 1; to, state_data = state, n
                    end,
                }
                "#,
            )
            .exec()
            .unwrap();
        m.world
            .borrow_mut()
            .insert(guid, Object::new("Munitions (Bunker Buster)", [0.0; 3]));
        m.kill(guid);
        // Already dead: the engine's death handler runs once.
        m.kill(guid);
        m.kill_by(guid, PLAYER);
        let g = m.lua().globals();
        assert_eq!(g.get::<u32>("deaths").unwrap(), 1);
        assert_eq!(
            g.get::<Value>("dead").unwrap(),
            crate::events::guid_value(guid)
        );
        assert_eq!(g.get::<u32>("dead_data").unwrap(), 3);
        // One a script kills dies the same way, at the next tick.
        m.world
            .borrow_mut()
            .insert(guid, Object::new("Munitions (Bunker Buster)", [0.0; 3]));
        m.lua()
            .load("Object.Kill(...)")
            .call::<()>(crate::events::guid_value(guid))
            .unwrap();
        m.tick(0.25);
        m.tick(0.25);
        assert_eq!(g.get::<u32>("deaths").unwrap(), 2);
        m.object_state_changed(guid, 0x1111_2222, 0x7687_df41);
        assert_eq!(g.get::<u32>("states").unwrap(), 1);
        assert_eq!(
            g.get::<Value>("to").unwrap(),
            crate::events::guid_value(0x7687_df41)
        );
        assert_eq!(g.get::<u32>("state_data").unwrap(), 3);
        // One spawned in play runs its template's script, and hears of
        // its death with its template's data.
        let spawned = {
            let mut w = m.world.borrow_mut();
            w.template_scripts
                .insert("munitions (cash)".into(), (MUNITIONS, Some(21)));
            w.spawn("Munitions (Cash)".into(), [0.0; 3], 0.0)
        };
        m.kill(spawned);
        assert_eq!(g.get::<u32>("deaths").unwrap(), 3);
        assert_eq!(
            g.get::<Value>("dead").unwrap(),
            crate::events::guid_value(spawned)
        );
        assert_eq!(g.get::<u32>("dead_data").unwrap(), 21);
        // An object with no script of its own: nothing is called.
        m.object_state_changed(0x999, 1, 2);
        assert_eq!(g.get::<u32>("states").unwrap(), 1);
    }

    // Revived (the alpha standing her up when no `Object.Revive` came),
    // her death watches wait for her next death, and that death counts
    // (GurCon002, nightly 2026-12-10: left dead, the delivery objective's
    // watch on her cancelled the contract at once).
    #[test]
    fn a_revived_player_is_no_death_until_she_dies_again() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let g = m.lua().globals();
        m.lua()
            .load(
                r#"
                deaths, later = 0, 0
                Event.CreatePersistent(Event.ObjectDeath, { Player.GetCharacter(1) },
                    function() deaths = deaths + 1 end, {})
                "#,
            )
            .exec()
            .unwrap();
        m.tick(0.25);
        m.kill(PLAYER);
        m.tick(0.25);
        m.tick(0.25);
        assert_eq!(g.get::<u32>("deaths").unwrap(), 1);
        m.revive(PLAYER, 100.0);
        assert!(crate::events::World::is_alive(&*m.world.borrow(), PLAYER));
        m.lua()
            .load(
                r#"
                Event.Create(Event.ObjectDeath, { Player.GetAnyCharacter() },
                    function() later = later + 1 end, {})
                "#,
            )
            .exec()
            .unwrap();
        m.tick(0.25);
        m.tick(0.25);
        assert_eq!(g.get::<u32>("later").unwrap(), 0);
        assert_eq!(g.get::<u32>("deaths").unwrap(), 1);
        m.kill(PLAYER);
        m.tick(0.25);
        m.tick(0.25);
        assert_eq!(g.get::<u32>("later").unwrap(), 1);
        assert_eq!(g.get::<u32>("deaths").unwrap(), 2);
    }

    // The satellite bomb's square (`MrxSupport.BlipAircraft`): put on the
    // bomb with a death event to take it off. The bomb going off kills
    // it, and the square goes (playtest of e8749a2a: it stayed for good).
    #[test]
    fn a_bomb_that_goes_off_dies_and_its_radar_square_goes() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let bomb =
            m.world
                .borrow_mut()
                .spawn("Smart Bomb Projectile".into(), [0.0, 80.0, 0.0], 0.0);
        m.lua()
            .load(
                r#"
                local bomb = ...
                Hud.Radar:AddObjective({ sName = "1", nR = 255, nG = 0, nB = 0,
                    nWidth = 3, nHeight = 3, uGuid = bomb, nSortOrder = 4 })
                Event.Create(Event.ObjectDeath, { bomb }, function()
                    Hud.Radar:RemoveObjective({ sName = "1" })
                end, {})
                "#,
            )
            .call::<()>(crate::events::guid_value(bomb))
            .unwrap();
        m.tick(0.1);
        assert!(m.world.borrow().hud.radar.contains_key("1"), "blipped");
        m.ordnance_burst(bomb, [0.0; 3]);
        assert!(
            !crate::events::World::is_alive(&*m.world.borrow(), bomb),
            "it dies as it goes off"
        );
        m.tick(0.1);
        assert!(
            !m.world.borrow().hud.radar.contains_key("1"),
            "its square comes off"
        );
    }

    #[test]
    fn a_supply_crates_blip_is_read_as_the_script_gives_it() {
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        // The call `crate` makes for a crate that is awake and not winched.
        m.lua()
            .load(
                r#"
                local c = Pg.Spawn("Supply Drop (Sniper)", 1, 0, 1, 0)
                h = Marker.AddBlip(c, "pickup_crate_2", 48, 255, 255, 255, 255, 0.5, 16, 20)
                "#,
            )
            .exec()
            .unwrap();
        let w = m.world.borrow();
        assert_eq!(w.hud.markers.len(), 1);
        let blip = w.hud.markers.values().next().unwrap();
        assert_eq!(blip.icon, "pickup_crate_2");
        assert_eq!(blip.colour, [255; 4]);
        assert_eq!((blip.height, blip.near, blip.far), (0.5, 16.0, 20.0));
        assert_eq!(blip.size, 48.0);
        drop(w);
        m.lua().load("Marker.Remove(h)").exec().unwrap();
        assert!(m.world.borrow().hud.markers.is_empty());
        assert!(OBJECT_SCRIPTS.contains(&("crate", SUPPLY_CRATE)));
    }

    #[test]
    fn a_taken_collectables_offer_goes_with_its_death() {
        let mut treasure = villa_tank();
        treasure.script = Some(COLLECTABLE);
        let guid = treasure.guid;
        let mut data = GameData::default();
        data.layers.insert("test_layer".into(), vec![treasure]);
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        // The shape of `collectable`: the offer as it comes in, the kill
        // as it is taken, the offer's end as it dies.
        m.lua()
            .load(
                r#"
                collectable = {
                    OnDeath = function(g) Pg.RemoveContextAction(g) end,
                }
                local g = ...
                Pg.AddContextAction(g, "[ContextAction.Toolbox]", 2, 0, 0, 0, 0)
                "#,
            )
            .call::<()>(crate::events::guid_value(guid))
            .unwrap();
        m.world
            .borrow_mut()
            .insert(guid, Object::new("_global_treasures", [0.0; 3]));
        assert_eq!(
            m.context_text(guid).as_deref(),
            Some("[ContextAction.Toolbox]")
        );
        m.lua()
            .load("Object.Kill(...)")
            .call::<()>(crate::events::guid_value(guid))
            .unwrap();
        m.tick(0.25);
        assert_eq!(m.context_text(guid), None);
        assert!(OBJECT_SCRIPTS.contains(&("collectable", COLLECTABLE)));
    }

    #[test]
    fn a_gate_and_a_pad_ask_what_their_scripts_ask() {
        let m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        // What `pmcgate` asks of its gate and `repairpad` of its pad.
        m.lua()
            .load(
                r#"
                local gate = Pg.Spawn("pmc_front_gate", 1, 0, 1, 0)
                local pad = Pg.Spawn("_pmcoutpost_bld_hqgarage", 9, 0, 9, 0)
                Object.OpenGate(gate)
                Vehicle.SetParts(pad, "LightFront", true)
                "#,
            )
            .exec()
            .unwrap();
        let commands = m.world.borrow_mut().take_commands();
        assert!(commands.iter().any(|c| matches!(c, Command::OpenGate(_))));
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::Vehicle(crate::vehicle_state::VehicleCommand::Part { on: true, .. })
        )));
        assert!(OBJECT_SCRIPTS.contains(&("pmcgate", PMC_GATE)));
        assert!(OBJECT_SCRIPTS.contains(&("repairpad", REPAIR_PAD)));
    }

    #[test]
    fn a_gate_she_is_by_is_logged_once_and_again_as_she_changes() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.lua()
            .load(
                "friendlygate = { _tGates = { [...] = { bLocked = true } } } \
                 MrxFactionManager = { \
                   GetAttitudeLabel = function() return 'Friendly' end, \
                   IsAttitudeMutable = function() return true end }",
            )
            .call::<()>(crate::events::guid_value(70))
            .unwrap();
        {
            let mut w = m.world.borrow_mut();
            let gate = Object::new("_ocoutpost_wallgate", [8.0, 0.0, 0.0]).with_labels(["OC"]);
            w.insert(70, gate);
            w.gates.insert(70);
        }
        m.take_log();
        let gate_lines = |m: &mut Mission| -> Vec<String> {
            m.tick(0.25);
            (m.take_log().into_iter())
                .filter(|l| l.starts_with("gate "))
                .collect()
        };
        let first = gate_lines(&mut m);
        assert_eq!(first.len(), 1, "{first:?}");
        for part in [
            "on foot",
            "faction OC",
            "attitude to the PMC Friendly, mutable true",
            "bLocked=true",
        ] {
            assert!(first[0].contains(part), "{part}: {}", first[0]);
        }
        assert!(gate_lines(&mut m).is_empty());
        m.put_player([100.0, 0.0, 0.0]);
        assert!(gate_lines(&mut m).is_empty());
        m.put_player([0.0; 3]);
        assert_eq!(gate_lines(&mut m).len(), 1);
        // Driving, the line says what she rides and how her disguise in it
        // stands, and comes again as that changes.
        {
            let mut w = m.world.borrow_mut();
            w.insert(50, Object::new("oc_jeep", [0.0; 3]).with_labels(["OC"]));
            w.insert(51, Object::new("vz_jeep", [0.0; 3]).with_labels(["VZ"]));
            *w.objects.get_mut(&PLAYER).unwrap().vehicle = Some(50);
            w.disguise = Some((60.0, false));
        }
        let off = gate_lines(&mut m);
        assert_eq!(off.len(), 1, "{off:?}");
        assert!(off[0].contains("the gate does not see her"), "{}", off[0]);
        assert!(
            off[0].contains("her vehicle oc_jeep, faction OC, disguise off at 60"),
            "{}",
            off[0]
        );
        m.world.borrow_mut().disguise = Some((100.0, true));
        let on = gate_lines(&mut m);
        assert_eq!(on.len(), 1, "{on:?}");
        assert!(on[0].contains("sees her without a honk"), "{}", on[0]);
        assert!(gate_lines(&mut m).is_empty());
        // In another faction's, the disguise is nothing to this gate.
        *(m.world.borrow_mut().objects.get_mut(&PLAYER).unwrap()).vehicle = Some(51);
        let other = gate_lines(&mut m);
        assert_eq!(other.len(), 1, "{other:?}");
        assert!(other[0].contains("does not see her"), "{}", other[0]);
        assert!(
            other[0].contains("faction VZ, disguise holds"),
            "{}",
            other[0]
        );
    }

    #[test]
    fn a_pursuit_helicopter_comes_with_its_passengers_and_its_script() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        {
            let mut w = m.world.borrow_mut();
            w.template_drivers.insert(
                "alouette3 transport (vz) (pursuit)".into(),
                "VZ Soldier".into(),
            );
            w.template_passengers.insert(
                "alouette3 transport (vz) (pursuit)".into(),
                vec!["VZ Soldier".into(), "VZ Soldier".into()],
            );
            w.template_scripts.insert(
                "alouette3 transport (vz) (pursuit)".into(),
                (PURSUIT_COPTER, None),
            );
        }
        let copter = m
            .spawn("Alouette3 Transport (VZ) (Pursuit)", [0.0, 70.0, 350.0])
            .unwrap();
        let w = m.world.borrow();
        let riders = w
            .objects
            .values()
            .filter(|o| o.vehicle == Some(copter))
            .count();
        // Its pilot and its two soldiers.
        assert_eq!(riders, 3);
        assert_eq!(w.scripted.get(&copter), Some(&PURSUIT_COPTER));
        assert!(OBJECT_SCRIPTS.contains(&("pursuitcopter", PURSUIT_COPTER)));
    }

    #[test]
    fn an_object_script_is_handed_its_records_data() {
        let lua = mlua::Lua::new();
        lua.load("Munitions = { OnActivate = function(g, _, n) got = n end }")
            .exec()
            .unwrap();
        let mut bb = villa_tank();
        bb.script = Some(MUNITIONS);
        bb.script_data = Some(3);
        assert!(activate(&lua, &[bb], true).is_empty());
        assert_eq!(lua.globals().get::<u32>("got").unwrap(), 3);
    }

    // The 360's spawners call the module by its hash, the function by
    // name (0x820D23F4), with the owner.
    #[test]
    fn a_spawn_calls_the_dangerous_building_s_callback() {
        assert_eq!(
            m2_assets::name_hash("DangerousBuilding"),
            DANGEROUS_BUILDING
        );
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.host
            .lua()
            .load("DangerousBuilding = { OccupiedBuildingSpawnCallback = function(g) spawned = g end }")
            .exec()
            .unwrap();
        m.spawner_sent(0x1234);
        assert!(
            m.host
                .lua()
                .globals()
                .get::<mlua::Value>("spawned")
                .unwrap()
                != mlua::Value::Nil
        );
    }

    #[test]
    fn a_dangerous_building_is_activated_as_its_layer_comes_in() {
        let lua = mlua::Lua::new();
        lua.load("DangerousBuilding = { OnActivate = function(g) woke = g end }")
            .exec()
            .unwrap();
        let mut house = villa_tank();
        house.script = Some(DANGEROUS_BUILDING);
        assert!(activate(&lua, &[house], true).is_empty());
        assert!(lua.globals().get::<mlua::Value>("woke").unwrap() != mlua::Value::Nil);
    }

    /// A tank's, a helicopter's and a plane's script is run on it as its
    /// layer comes in and goes (their radar blips), each by its own
    /// module.
    #[test]
    fn the_vehicles_blip_scripts_are_run() {
        let lua = mlua::Lua::new();
        lua.load(
            r#"
            ran = {}
            for _, name in ipairs({ "Tank", "Helicopter", "Airplane" }) do
                _G[name] = {
                    OnActivate = function() table.insert(ran, name .. " on") end,
                    OnDeactivate = function() table.insert(ran, name .. " off") end,
                }
            end
            "#,
        )
        .exec()
        .unwrap();
        let entities: Vec<Entity> = [TANK, HELICOPTER, AIRPLANE]
            .into_iter()
            .map(|script| {
                let mut e = villa_tank();
                e.script = Some(script);
                e
            })
            .collect();
        assert!(activate(&lua, &entities, true).is_empty());
        assert!(activate(&lua, &entities[..1], false).is_empty());
        assert_eq!(
            lua.globals().get::<Vec<String>>("ran").unwrap(),
            ["Tank on", "Helicopter on", "Airplane on", "Tank off"]
        );
    }

    fn villa_tank() -> Entity {
        Entity {
            guid: 0xfaa53,
            name: "PMC001_EntourageScorpion".into(),
            at: [5.0, 0.0, 5.0],
            yaw: 0.0,
            rotation: [0.0, 0.0, 0.0, 1.0],
            region: None,
            labels: Vec::new(),
            script: None,
            script_data: None,
            faction: None,
            path: Vec::new(),
            template: None,
            crew: vec![
                ("seat_gunner".into(), "VZ Soldier".into()),
                ("seat_driver".into(), "VZ Tank Commander".into()),
            ],
            alarm: false,
            association: None,
            skirmish: None,
            localized: None,
        }
    }

    #[test]
    fn only_the_static_worlds_regions_count_as_static() {
        let region = |guid: u32, name: &str| Entity {
            guid,
            name: name.into(),
            region: Some(m2_assets::region::Region {
                flags: 0,
                unk_0x04: 0,
                corners: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            }),
            ..villa_tank()
        };
        // From the nightlies' layers: a place name and an atmosphere
        // region in the static world, a contract's bounds in its state
        // layer.
        let layers = BTreeMap::from([
            (
                "layers_static".to_owned(),
                vec![
                    region(0xf9a21, "poi_cumanafortress"),
                    region(0xa3bb6, "rgn_atmo_Caracas"),
                    villa_tank(),
                ],
            ),
            (
                "vz_state_pmc".to_owned(),
                vec![region(0x140139, "LR_PMCOOB")],
            ),
        ]);
        let found = static_regions(&layers);
        assert_eq!(found, HashSet::from([0xf9a21, 0xa3bb6]));
    }

    #[test]
    fn an_alarm_message_calls_its_towers_script_with_the_flag() {
        let world: Shared = Rc::new(RefCell::new(ScriptWorld::default()));
        let lua = mlua::Lua::new();
        lua.load("heard = {} Alarm = { OnUse = function(g, on) heard[#heard + 1] = on end }")
            .exec()
            .unwrap();
        let tower = Entity {
            guid: 0x5150,
            name: "vzoutpost_bld_alarmtower".into(),
            script: Some(ALARM),
            alarm: true,
            crew: Vec::new(),
            ..villa_tank()
        };
        place(&world, std::slice::from_ref(&tower), true);
        {
            let mut w = world.borrow_mut();
            // The player's prompt, then on again, then another object.
            w.alarms.post(0x5150, crate::alarm::TOGGLE);
            w.alarms.post(0x5150, crate::alarm::ON);
            w.alarms.post(0xfaa53, crate::alarm::ON);
        }
        assert!(use_alarms(&world, &lua).is_empty());
        let heard: Vec<bool> = lua.globals().get("heard").unwrap();
        assert_eq!(heard, [true, true]);
        assert!(world.borrow().alarms.queue.is_empty());
        // Gone with its layer: its messages do nothing.
        place(&world, std::slice::from_ref(&tower), false);
        world.borrow_mut().alarms.post(0x5150, crate::alarm::TOGGLE);
        assert!(use_alarms(&world, &lua).is_empty());
        let heard: Vec<bool> = lua.globals().get("heard").unwrap();
        assert_eq!(heard.len(), 2);
    }

    #[test]
    fn a_crewed_vehicle_comes_in_with_its_driver_and_goes_with_it() {
        let world: Shared = Rc::new(RefCell::new(ScriptWorld::default()));
        let tank = villa_tank();
        place(&world, std::slice::from_ref(&tank), true);
        {
            let w = world.borrow();
            let mut riders: Vec<(u32, &str)> = w
                .objects
                .iter()
                .filter(|(_, o)| o.vehicle == Some(tank.guid))
                .map(|(&g, o)| (g, o.name.as_str()))
                .collect();
            riders.sort_unstable();
            // The driver first, as `Vehicle.GetDriver` takes the first.
            assert_eq!(riders.len(), 2);
            assert_eq!(riders[0].1, "VZ Tank Commander");
            assert_eq!(riders[1].1, "VZ Soldier");
            assert_eq!(w.objects[&riders[0].0].position, [5.0, 0.0, 5.0]);
        }
        place(&world, std::slice::from_ref(&tank), false);
        assert!(world.borrow().objects.values().all(|o| o.vehicle.is_none()));
    }

    #[test]
    fn the_hq_interiors_starter_is_aboard_until_the_scripts_take_her_out() {
        // `HqInterior` (vz_state_pmcinterior 0xc73ad) is a building with
        // one `Rider` record of its own: Fiona, in seat a651ff78.
        let hq = Entity {
            guid: 0xc73ad,
            name: "HqInterior".into(),
            at: [3750.0, 450.0, -3840.0],
            template: None,
            crew: vec![("a651ff78".into(), "Fiona Taylor".into())],
            ..villa_tank()
        };
        let mut data = GameData::default();
        data.layers
            .insert("vz_state_pmcinterior".into(), vec![hq.clone()]);
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        place(m.world(), std::slice::from_ref(&hq), true);
        let aboard = m.crews_aboard();
        assert_eq!(aboard.len(), 1);
        let (g, crew) = &aboard[0];
        assert_eq!(*g, 0xc73ad);
        assert_eq!(crew.len(), 1);
        assert_eq!(crew[0].0, "a651ff78");
        assert_eq!(crew[0].2, "Fiona Taylor");
        let fiona = crew[0].1;
        // The scripts find her as the building's first rider.
        m.run(
            r#"__fiona = Vehicle.GetRiders(Pg.GetGuidByName("HqInterior"))[1]"#,
            "riders",
        )
        .unwrap();
        let found: Value = m.lua().globals().get("__fiona").unwrap();
        assert_eq!(found, crate::events::guid_value(fiona));
        m.run(
            r#"Vehicle.Exit(Pg.GetGuidByName("HqInterior"), __fiona, true)"#,
            "exit",
        )
        .unwrap();
        assert!(m.crews_aboard().is_empty());
    }

    /// The PMC's `HqInterior` as its layer places it (vz_state_pmcinterior
    /// 0xc73ad, template `PmcHq_Interior`) and a landing zone marker of a
    /// layer that isn't in either.
    fn pmc_interior_and_a_marker() -> GameData {
        let hq = Entity {
            guid: 0xc73ad,
            name: "HqInterior".into(),
            at: [3750.0, 450.0, -3840.0],
            template: Some("PmcHq_Interior".into()),
            crew: vec![("a651ff78".into(), "Fiona Taylor".into())],
            ..villa_tank()
        };
        let lz = Entity {
            guid: 0xd78ea,
            name: "01_pmc_hq_lz_playerone".into(),
            at: [3700.0, 450.0, -3800.0],
            template: Some("Landing Zone (player 1)".into()),
            crew: Vec::new(),
            ..villa_tank()
        };
        let mut data = GameData::default();
        data.layers.insert("vz_state_pmcinterior".into(), vec![hq]);
        data.layers.insert("vz_pmc_markers".into(), vec![lz]);
        data
    }

    #[test]
    fn an_object_of_a_layer_not_in_has_no_guid_by_name_but_a_marker_has() {
        let mut m = Mission::new(pmc_interior_and_a_marker(), "Mattias", [0.0; 3]).unwrap();
        m.run(
            r#"__hq = Pg.GetGuidByName("HqInterior")
            __lz = Pg.GetGuidByName("01_pmc_hq_lz_playerone")"#,
            "names",
        )
        .unwrap();
        let g = m.lua().globals();
        assert_eq!(g.get::<Value>("__hq").unwrap(), Value::Nil);
        assert_eq!(
            g.get::<Value>("__lz").unwrap(),
            crate::events::guid_value(0xd78ea)
        );
    }

    // A faction HQ's interior as `MrxUtil.SpawnActor` makes it: none found
    // by name (the PMC's layer is out), so the HQ's template is spawned,
    // named `HqInterior`, placed, and its awake callback (what loads the
    // starter and teleports her in) runs. `MrxHq.Unload` removes it; the
    // PMC's own stays its layer's, found again once that layer is in.
    #[test]
    fn a_spawned_interior_is_named_found_woken_and_removed_alone() {
        let mut m = Mission::new(
            pmc_interior_and_a_marker(),
            "Mattias",
            [3740.0, 450.0, -3830.0],
        )
        .unwrap();
        m.run(
            r#"local g = Pg.GetGuidByName("HqInterior")
            if not g then
                g = Pg.Spawn("_ocoutpost_exterior_job", 0, 0, 0, 0, false, true)
                __spawned = g
            end
            Object.SetName(g, "HqInterior")
            Object.SetPosition(g, 3750, 450, -3840)
            Event.Create(Event.ObjectHibernation, { g, "awake" },
                function(o) __awake = o end, { g })"#,
            "spawn actor",
        )
        .unwrap();
        m.tick(0.1);
        m.run(r#"__found = Pg.GetGuidByName("HqInterior")"#, "find")
            .unwrap();
        let g = m.lua().globals();
        let spawned: Value = g.get("__spawned").unwrap();
        assert_ne!(spawned, Value::Nil, "the PMC's interior stood in");
        assert_ne!(spawned, crate::events::guid_value(0xc73ad));
        assert_eq!(g.get::<Value>("__found").unwrap(), spawned);
        assert_eq!(g.get::<Value>("__awake").unwrap(), spawned);
        m.run(
            r#"Object.Remove(Pg.GetGuidByName("HqInterior"))
            __gone = Pg.GetGuidByName("HqInterior") == nil"#,
            "unload",
        )
        .unwrap();
        assert!(g.get::<bool>("__gone").unwrap());
        assert!(m.world().borrow().entities.contains_key(&0xc73ad));
        assert_eq!(m.preload("pmcinterior"), ["vz_state_pmcinterior"]);
        m.run(r#"__pmc = Pg.GetGuidByName("HqInterior")"#, "pmc")
            .unwrap();
        assert_eq!(
            g.get::<Value>("__pmc").unwrap(),
            crate::events::guid_value(0xc73ad)
        );
    }

    #[test]
    fn each_crew_aboard_is_its_own_objects_riders_by_object() {
        // Two crewed objects at once (the HQ's starter and the villa's
        // tank): each lists only its own riders, the objects in guid
        // order, with others (the island's) about that ride nothing.
        let hq = Entity {
            guid: 0xc73ad,
            name: "HqInterior".into(),
            template: None,
            crew: vec![("a651ff78".into(), "Fiona Taylor".into())],
            ..villa_tank()
        };
        let tank = villa_tank();
        let mut data = GameData::default();
        data.layers
            .insert("layers".into(), vec![tank.clone(), hq.clone()]);
        let m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        for g in 0x1000..0x1400 {
            m.world()
                .borrow_mut()
                .insert(g, crate::api::Object::new("VZ Soldier", [0.0; 3]));
        }
        place(m.world(), &[tank, hq], true);
        let aboard = m.crews_aboard();
        let objects: Vec<u32> = aboard.iter().map(|a| a.0).collect();
        assert_eq!(objects, [0xc73ad, 0xfaa53]);
        let seats = |i: usize| -> Vec<(String, String)> {
            let mut s: Vec<_> = aboard[i]
                .1
                .iter()
                .map(|(seat, _, t)| (seat.clone(), t.clone()))
                .collect();
            s.sort();
            s
        };
        assert_eq!(seats(0), [("a651ff78".into(), "Fiona Taylor".into())]);
        assert_eq!(
            seats(1),
            [
                ("seat_driver".into(), "VZ Tank Commander".into()),
                ("seat_gunner".into(), "VZ Soldier".into()),
            ]
        );
    }

    #[test]
    fn a_targets_state_changes_and_actions_reach_the_verify_objectives_events() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.world
            .borrow_mut()
            .insert(9, crate::api::Object::new("Blanco", [5.0, 0.0, 0.0]));
        // As `MrxTaskObjectiveVerify` waits: knocked down, then subdued,
        // and up again; and the player's photo action ending.
        m.run(
            r#"__heard = {}
            local function note(s) return function(g) __heard[#__heard + 1] = s end end
            local t = Sys.StringToGuid('0x9')
            Event.CreatePersistent(Event.HumanStateTransition, { t, "*", "KnockedDown.Idle" }, note("down"), {})
            Event.CreatePersistent(Event.HumanStateTransition, { t, "*", "Subdued.Idle" }, note("subdued"), {})
            Event.CreatePersistent(Event.HumanStateTransition, { t, "KnockedDown.*", "Upright.*" }, note("up"), {})
            Human.DoAction(Player.GetLocalCharacter(), "VerifyCamera")
            Event.Create(Event.HumanActionComplete, { Player.GetLocalCharacter() }, note("photo"), {})"#,
            "events",
        )
        .unwrap();
        let heard = |m: &Mission| -> Vec<String> {
            m.lua()
                .globals()
                .get::<Table>("__heard")
                .unwrap()
                .sequence_values()
                .map(|v| v.unwrap())
                .collect()
        };
        m.tick(0.1);
        assert!(heard(&m).is_empty());
        m.set_human_state(9, "KnockedDown.Idle");
        m.tick(0.1);
        m.set_human_state(9, "KnockedDown.Getup");
        m.tick(0.1);
        m.set_human_state(9, "Upright.Idle");
        m.tick(0.1);
        m.set_human_state(9, "Subdued.Idle");
        m.action_finished(PLAYER);
        m.tick(0.1);
        // The action's channel (13) goes before the states' (14).
        assert_eq!(heard(&m), ["down", "up", "photo", "subdued"]);
        // And carrying, as `Human.IsCarrying` reads it.
        m.set_carrying(PLAYER, Some(9));
        m.run(
            "__c = Human.IsCarrying(Player.GetLocalCharacter())",
            "carry",
        )
        .unwrap();
        assert!(m.lua().globals().get::<bool>("__c").unwrap());
    }
    // A vehicle that sank and went with its layer comes back afloat
    // (OilCon021's mail truck after a Retry), and can sink again.
    #[test]
    fn a_vehicle_sinking_is_told_once_a_life() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let truck = || crate::api::Object::new("MailTruck", [0.0; 3]);
        let told = |m: &Mission| m.world.borrow_mut().queues.take(15, 9).len();
        m.world.borrow_mut().insert(77, truck());
        m.vehicle_sinking(77);
        m.vehicle_sinking(77);
        assert_eq!(told(&m), 1);
        m.world.borrow_mut().take_object(77);
        m.world.borrow_mut().insert(77, truck());
        assert_eq!(told(&m), 0);
        m.vehicle_sinking(77);
        assert_eq!(told(&m), 1);
    }

    #[test]
    fn a_health_below_its_figure_fires_the_less_than_event() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let mut tank = crate::api::Object::new("OilCon002_Tank", [5.0, 0.0, 0.0]);
        tank.health = 100.0;
        m.world.borrow_mut().insert(9, tank);
        m.run(
            r#"__n = 0
            Event.Create(Event.ObjectHealthLessThan, { Sys.StringToGuid('0x9'), 40 },
                function(...) __n = __n + 1 + select('#', ...) end, {})"#,
            "events",
        )
        .unwrap();
        let fired = |m: &Mission| m.lua().globals().get::<i64>("__n").unwrap();
        m.tick(0.1);
        assert_eq!(fired(&m), 0);
        m.set_health(9, 40.0);
        m.tick(0.1);
        // At the figure is not below it.
        assert_eq!(fired(&m), 0);
        m.set_health(9, 39.0);
        m.tick(0.1);
        // Once, and with nothing passed.
        assert_eq!(fired(&m), 1);
        m.tick(0.1);
        assert_eq!(fired(&m), 1);
    }

    #[test]
    fn what_she_does_with_a_weapon_reaches_the_weapon_events() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        // As `MrxStatsManager` waits for her favourite weapon's time, and
        // one for a single weapon, one for anything done.
        m.run(
            r#"__heard = {}
            local function note(s)
                return function(who, weapon)
                    __heard[#__heard + 1] = s .. " " .. tostring(who == Player.GetLocalCharacter())
                        .. " " .. tostring(weapon == Sys.StringToGuid('0x77'))
                end
            end
            local her = Player.GetLocalCharacter()
            Event.CreatePersistent(Event.WeaponEvent, { her, "Equip" }, note("equip"), {})
            Event.CreatePersistent(Event.WeaponEvent, { her, "Stow" }, note("stow"), {})
            Event.CreatePersistent(Event.WeaponEvent, { her, "Any", Sys.StringToGuid('0x78') }, note("other"), {})
            Event.CreatePersistent(Event.WeaponEvent, { Sys.StringToGuid('0x9'), "Any" }, note("him"), {})"#,
            "events",
        )
        .unwrap();
        let heard = |m: &Mission| -> Vec<String> {
            m.lua()
                .globals()
                .get::<Table>("__heard")
                .unwrap()
                .sequence_values()
                .map(|v| v.unwrap())
                .collect()
        };
        m.tick(0.1);
        assert!(heard(&m).is_empty());
        m.weapon_event(PLAYER, "Equip", 0x77);
        m.tick(0.1);
        m.weapon_event(PLAYER, "Stow", 0x77);
        m.tick(0.1);
        // Dropped: nobody waits for that one, nor for another's weapon.
        m.weapon_event(PLAYER, "Drop", 0x77);
        m.tick(0.1);
        assert_eq!(heard(&m), ["equip true true", "stow true true"]);
        m.weapon_event(PLAYER, "Drop", 0x78);
        m.tick(0.1);
        assert_eq!(heard(&m).last().unwrap(), "other true false");
        assert_eq!(heard(&m).len(), 3);
    }

    #[test]
    fn leaving_the_play_area_or_entering_an_exclusion_tells_the_boundary_callback() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        let square = |half: f32| m2_assets::Region {
            flags: 0,
            unk_0x04: 0,
            corners: vec![[-half, -half], [half, -half], [half, half], [-half, half]],
        };
        {
            let mut w = m.world.borrow_mut();
            w.insert(100, crate::api::Object::new("Boundary00", [0.0; 3]));
            w.regions.insert(100, square(100.0));
            w.insert(
                101,
                crate::api::Object::new("Boundary_ALHQ_Exclusion", [50.0, 0.0, 50.0]),
            );
            w.regions.insert(101, square(10.0));
        }
        m.run(
            r#"__heard = {}
            Player.SetBoundaryCallback(nil, function(_, zone, event)
              __heard[#__heard + 1] = zone .. ' ' .. event
            end)
            Player.AddBoundary(nil, Sys.StringToGuid('0x64'))
            Player.AddBoundary(nil, Sys.StringToGuid('0x65'))"#,
            "boundaries",
        )
        .unwrap();
        let at = |m: &mut Mission, p: [f32; 3]| {
            m.world
                .borrow_mut()
                .objects
                .get_mut(&PLAYER)
                .unwrap()
                .position
                .set(p);
            m.tick(0.1);
        };
        at(&mut m, [10.0, 0.0, 10.0]);
        // Out past the play area's edge, and back.
        at(&mut m, [150.0, 0.0, 0.0]);
        at(&mut m, [10.0, 0.0, 10.0]);
        // Into the exclusion, inside the play area, and out of it again.
        at(&mut m, [52.0, 0.0, 48.0]);
        at(&mut m, [10.0, 0.0, 10.0]);
        // The HQ's interior mode takes the boundaries away and clears her
        // being out: no "exit" when she comes back.
        at(&mut m, [150.0, 0.0, 0.0]);
        m.run(
            "Player.RemoveAllBoundary(nil)\nPlayer.SetOutBoundary(nil, false)",
            "interior",
        )
        .unwrap();
        at(&mut m, [10.0, 0.0, 10.0]);
        let heard: Vec<String> = m
            .lua()
            .globals()
            .get::<Table>("__heard")
            .unwrap()
            .sequence_values()
            .map(|v| v.unwrap())
            .collect();
        assert_eq!(
            heard,
            [
                "out enter",
                "out exit",
                "out enter",
                "out exit",
                "out enter"
            ]
        );
    }
    #[test]
    fn a_witness_reports_what_his_faction_saw_and_the_manager_settles_it() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        // No manager yet: nobody reports.
        assert!(!m.begin_report(7, m2_engine::infractions::Tally::default()));
        // As `MrxFactionManager` does: turn down reporter 8; for one that
        // gets through (state 1) start a timer whose end (`__finish` here,
        // the HUD's `FactionDisplay` timer there) settles his report.
        m.run(
            r#"__heard = {}
            Report.Init({ Callback = function(g, state)
              __heard[#__heard + 1] = state
              if state == 0 and g == Sys.StringToGuid('0x8') then Report.Failed(g) end
              if state == 1 then
                __finish = function()
                  local t = Report.GetInfractions(g)
                  __hurt, __killed = t.DamagePerson[2], t.DestroyPerson[2]
                  __hurt_count = t.DamagePerson[1]
                  Report.Completed(g)
                end
              end
            end })"#,
            "init",
        )
        .unwrap();
        use m2_engine::infractions::{Kind, Tally};
        let mut seen = Tally::default();
        seen.add(Kind::DamagePerson, 1.0);
        seen.add(Kind::DamagePerson, 0.5);
        seen.add(Kind::DestroyPerson, 1.0);
        assert!(!m.begin_report(8, seen));
        assert_eq!(m.take_report_ends(), vec![(8, false)]);
        let mut seen7 = Tally::default();
        seen7.add(Kind::DamagePerson, 1.0);
        assert!(m.begin_report(7, seen7));
        m.report_through(7);
        // He goes on perceiving while he reports: what he is asked is his
        // tally as it stands.
        seen7.add(Kind::DestroyPerson, 1.0);
        m.update_report_tally(7, seen7);
        assert!(m.take_report_ends().is_empty());
        m.run("__finish()", "finish").unwrap();
        assert_eq!(m.take_report_ends(), vec![(7, true)]);
        // One stopped before he is done loses his report.
        let mut hijack = Tally::default();
        hijack.add(Kind::Hijack, 1.0);
        assert!(m.begin_report(9, hijack));
        m.stop_report(9);
        assert_eq!(m.take_report_ends(), vec![(9, false)]);
        let g = m.lua().globals();
        assert_eq!(g.get::<f64>("__hurt").unwrap(), 1.0);
        assert_eq!(g.get::<f64>("__killed").unwrap(), 1.0);
        assert_eq!(g.get::<i64>("__hurt_count").unwrap(), 1);
        let heard: Vec<i64> = g
            .get::<Table>("__heard")
            .unwrap()
            .sequence_values()
            .map(|v| v.unwrap())
            .collect();
        assert_eq!(heard, vec![0, 0, 1, 0, 2]);
    }

    #[test]
    fn a_factions_infraction_multiplier_does_not_scale_what_its_witnesses_report() {
        let data = GameData {
            template_names: ["oc"].map(String::from).into(),
            ..GameData::default()
        };
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        // As a faction contract's start does (2f0b1589): the 360 keeps it
        // for the feeling penalty (0x8363A2D8), GetInfractions reads the
        // tally as it is (0x823406B8).
        m.run(
            r#"Report.Init({ Callback = function() end })
            Ai.SetInfractionMultiplier(Pg.GetGuidByName("OC"), 0.2)"#,
            "init",
        )
        .unwrap();
        use m2_engine::infractions::{Kind, Tally};
        let mut seen = Tally::default();
        for _ in 0..5 {
            seen.add(Kind::DamagePerson, 1.0);
        }
        assert!(m.begin_report(7, seen));
        m.run(
            r#"local t = Report.GetInfractions(Sys.StringToGuid('0x7')).DamagePerson
            __count, __amount = t[1], t[2]"#,
            "ask",
        )
        .unwrap();
        let g = m.lua().globals();
        assert_eq!(g.get::<i64>("__count").unwrap(), 5);
        assert_eq!(g.get::<f64>("__amount").unwrap(), 5.0);
        assert_eq!(m.world.borrow().reports.multipliers["oc"], 0.2);
    }

    #[test]
    fn the_base_blocks_locators_are_objects_from_the_start() {
        // PmcCon003's "Get inside the PMC!" acts on `PlayerLocation_PMC`,
        // a locator of the base block's layer; a state layer's stays out.
        let at = |guid: u32, name: &str| Entity {
            guid,
            name: name.into(),
            at: [7.0, 1.0, 9.0],
            template: None,
            crew: Vec::new(),
            ..villa_tank()
        };
        let mut data = GameData::default();
        data.layers
            .insert("vz_base".into(), vec![at(0x9f305, "PlayerLocation_PMC")]);
        data.layers.insert(
            "vz_state_pmccon002".into(),
            vec![at(0xb639b, "PMC002_Office")],
        );
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        m.run(
            r#"local x, y, z = Object.GetPosition(Pg.GetGuidByName('PlayerLocation_PMC'))
            __base = x
            __state = Object.GetPosition(Pg.GetGuidByName('PMC002_Office'))"#,
            "ask",
        )
        .unwrap();
        let g = m.lua().globals();
        assert_eq!(g.get::<f64>("__base").unwrap(), 7.0);
        assert!(g.get::<Option<f64>>("__state").unwrap().is_none());
    }

    #[test]
    fn the_villa_tanks_driver_is_sent_along_its_path() {
        let path = Entity {
            guid: 0x11a600,
            name: "Path_PMC001_GarageSmash".into(),
            template: None,
            crew: Vec::new(),
            path: vec![[0.0, 0.0, 0.0], [0.0, 0.0, 30.0]],
            ..villa_tank()
        };
        let mut data = GameData::default();
        data.layers.insert(
            "vz_state_pmccon001_actionhijacktutorial".into(),
            vec![villa_tank(), path],
        );
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        assert_eq!(m.path(0x11a600), [[0.0, 0.0, 0.0], [0.0, 0.0, 30.0]]);
        assert!(m.path(0xfaa53).is_empty());
        let layer = m
            .layer("vz_state_pmccon001_actionhijacktutorial")
            .unwrap()
            .to_vec();
        place(m.world(), &layer, true);
        m.run(
            r#"Ai.Goal({ AIGuid = Vehicle.GetDriver(Pg.GetGuidByName("PMC001_EntourageScorpion")),
                Goal = "PathMove", Target = Pg.GetGuidByName("Path_PMC001_GarageSmash"),
                Priority = "HiPri", Haste = 1 })"#,
            "garage smash",
        )
        .unwrap();
        let goal = m.take_commands().into_iter().find_map(|c| match c {
            Command::Goal {
                guid,
                goal,
                target,
                haste,
                ..
            } => Some((guid, goal, target, haste)),
            _ => None,
        });
        let (driver, goal, target, haste) = goal.expect("a goal for the tank's driver");
        assert_eq!(goal, "PathMove");
        assert_eq!(target, Some(0x11a600));
        assert_eq!(haste, Some(1.0));
        assert_eq!(m.world().borrow().objects[&driver].vehicle, Some(0xfaa53));
    }

    #[test]
    fn yaw_reads_turns_about_up() {
        let half = std::f32::consts::FRAC_PI_4;
        let q = [0.0, half.sin(), 0.0, half.cos()];
        assert!((yaw(q) - std::f32::consts::FRAC_PI_2).abs() < 1e-5);
    }

    #[test]
    fn a_button_event_fires_on_its_press_after_it_was_made() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.press_button("selection");
        m.tick(0.1);
        m.run(
            r#"
            skipped = 0
            Event.Create(Event.Button, { Player.GetLocalPlayer(), "selection", "press", true },
                function() skipped = skipped + 1 end)
            "#,
            "test",
        )
        .unwrap();
        m.tick(0.1);
        m.press_button("cancel");
        m.tick(0.1);
        let skipped = |m: &Mission| m.host.lua().globals().get::<i64>("skipped").unwrap();
        assert_eq!(skipped(&m), 0);
        m.press_button("Selection");
        m.tick(0.1);
        m.tick(0.1);
        assert_eq!(skipped(&m), 1);
    }

    /// What a button event passes after its data, as the 360's arguments
    /// slot (0x823576f8) does: the pad, the button's name, "press";
    /// "rtrigger" adds "lbutton" (its case runs on), "lsleft" has no name.
    #[test]
    fn a_button_event_passes_pad_name_and_mode() {
        let mut m = Mission::new(GameData::default(), "Jennifer", [0.0; 3]).unwrap();
        m.run(
            r#"
            got = {}
            local function note(...) got[#got + 1] = table.concat({ ... }, " ") end
            local p = Player.GetLocalPlayer()
            Event.Create(Event.Button, { p, "cancel", "press", true }, note, { "fanfare" })
            Event.Create(Event.Button, { p, "rtrigger", "press", true }, note)
            Event.Create(Event.Button, { p, "lsleft", "press", true }, note)
            "#,
            "test",
        )
        .unwrap();
        m.tick(0.1);
        for b in ["cancel", "rtrigger", "lsleft"] {
            m.press_button(b);
            m.tick(0.1);
        }
        let got: Vec<String> = m.host.lua().globals().get("got").unwrap();
        assert_eq!(
            got,
            [
                "fanfare 0 cancel press",
                "0 rtrigger lbutton press",
                "0 press"
            ]
        );
    }
}
