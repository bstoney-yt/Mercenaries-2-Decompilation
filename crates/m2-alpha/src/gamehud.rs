//! The game's own HUD: its layout and handler scripts (health, ammo and
//! weapon, reticle, hit arcs, cash and fuel, messages) run in a Lua state
//! of their own on a thread, as [`m2_game::gui_runtime`] runs them, and
//! what they build is drawn with the game's textures and bitmap fonts.
//!
//! Each frame the play's state goes to the thread ([`HudState`]); the
//! thread fires the game's GUI events for what changed, steps the scripts
//! and sends back the screen as textured quads, with any texture they
//! need for the first time decoded. Drawing lags play by a frame.
//!
//! The minimap is drawn here, as the engine draws its own: the island's
//! sea round her (see [`MAP_TEXTURE`]), turned with the camera that draws
//! the frame ([`HudState::heading`]), on the radar's backdrop, with the
//! zones its Flash movie would outline over it (see [`Zone`]), then the
//! island's roads ([`road_strokes`]), the mission's
//! markers and her white square. Not drawn yet: the other Flash
//! pieces (pop-ups, the PDA) and clock wipes. With no aim point
//! the reticle's widgets are left out ([`reticle_widgets`], by the names
//! the layout gives them). The rifle's and the launcher's ammo is the
//! play's; the rockets' and grenades' our own count (see [`RPG_STORED`]).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Write as _};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use egui::{Color32, Mesh, TextureHandle, TextureOptions, pos2};
use m2_assets::flash::{self, avm1};
use m2_assets::font::FONT_TYPE;
use m2_assets::gfx::{MOVIE_TYPE, movie_from_asset};
use m2_assets::layer::LAYER_TYPE;
use m2_assets::minimap::{self, Heights, Road, RoadRecord};
use m2_assets::path::PATH_TYPE;
use m2_assets::terrain::LOW_RES_TYPE;
use m2_assets::{BlockContents, Font, Layer, LowResTile, Path, Placement, WadArchive, name_hash};
use m2_engine::memory::{self, Held};
use m2_engine::world::{ISLAND, WorldIndex};
use m2_engine::{AssetSource, Install, WorldSettings};
use m2_game::api::Object;
use m2_game::events::{as_guid, guid_value};
use m2_game::gui::Anchor;
use m2_game::gui_runtime::{self, DrawItem, FlashArg, TextSpan};
use m2_game::hud::ObjectiveMessage;
use m2_game::mission::{GameData, Mission};
use m2_math::glam::Vec3;
use mlua::{IntoLuaMulti, Lua, Table, Value};

/// An Xbox pad is taken to be playing whatever the input says (`--pad`):
/// texts show its pictures and `Gui.ControllerInUse` answers true, for
/// checking the pad's prompts on a machine with no pad.
static FORCE_PAD: AtomicBool = AtomicBool::new(false);

/// Takes an Xbox pad to be playing from now on, or not (`--pad`).
pub fn force_pad(on: bool) {
    FORCE_PAD.store(on, Ordering::Relaxed);
}

use crate::binoculars;
use crate::combat::{Combat, Fired, Picked, Rounds, Weapon};
use crate::config::Config;
use crate::game::Game;
use crate::gps::{Call, Gps};
use crate::hero::Hero;
use crate::hijack::GuiCall;
use crate::mem_log::{Every, SAY_EVERY};
use crate::support::{self, SupportHud};

/// The pause menu's movie (`MrxGuiPauseScreen._Initialize`'s `sFile`).
const PAUSE_MOVIE: &str = crate::pause::MOVIE;
/// The shop's movie (`MrxGuiSupportShop`'s `sFlashFile`).
const STORE_MOVIE: &str = "store";
/// The pause layout's widget (`Pause_Layout`).
const PAUSE_LAYOUT: &str = "Pause Layout";
/// The PC's library behind the pause menu's options (`LTILibName`): its
/// calls are queued for the engine ([`crate::pause::Native::library`]).
const LTI_LIBRARY: &str = r#"
__m2_lti = {}
LTILibName = setmetatable({}, {
    __index = function(_, k)
        return function(a)
            local q = __m2_lti
            q[#q + 1] = { tostring(k), a == nil and "" or tostring(a) }
        end
    end,
})
"#;
/// The calls to the PC's library the scripts queued (`__m2_lti`, as
/// [`LTI_LIBRARY`] and the shell's queue them), each its name and
/// argument, taken.
fn take_library_calls(lua: &mlua::Lua) -> Vec<(String, String)> {
    let globals = lua.globals();
    let calls: Vec<(String, String)> = globals
        .raw_get::<Option<mlua::Table>>("__m2_lti")
        .ok()
        .flatten()
        .map(|t| {
            t.sequence_values::<mlua::Table>()
                .flatten()
                .filter_map(|c| Some((c.get(1).ok()?, c.get(2).ok()?)))
                .collect()
        })
        .unwrap_or_default();
    if !calls.is_empty() {
        let _ = globals.raw_set("__m2_lti", lua.create_table().ok());
    }
    calls
}

/// The fonts the HUD's text widgets use.
const FONTS: [&str; 2] = ["english_18", "english_20"];
/// The player's guid as the scripts know her (`Sys.StringToGuid("0x1")`).
const PLAYER: u32 = 1;
/// Guids standing for her guns (`uNewCurrentGunGuid`): objects of the
/// scripts' world, for the gun box shows `Object.GetLocalizedName` of it.
/// Past the guids the scripts' world gives out (layer entities, templates,
/// spawns, markers), so they name no other object.
const RIFLE_GUID: u32 = 0x6000_0000;
const RPG_GUID: u32 = 0x6000_0001;
const LAUNCHER_GUID: u32 = 0x6000_0002;
/// The guns' names, as the game's English strings write them. Her rifle
/// is the first contract's carbine (template 80007212), as the footage's
/// gun box reads.
const RIFLE_NAME: &str = "Carbine";
const RPG_NAME: &str = "RPG";
const LAUNCHER_NAME: &str = "Grenade Launcher";
/// The ammo the counters show of what the play doesn't count yet: the
/// rockets stored count down and start again full.
const RPG_STORED: u32 = 4;
/// The weapons' icons (`uNewCurrentGun`): textures of their own, as the
/// game names them (`weapons_*`).
const RIFLE_ICON: &str = "weapons_m4";
const RPG_ICON: &str = "weapons_rpg";
const LAUNCHER_ICON: &str = "weapons_grenade_launcher_2";
/// Her hand grenades' icon (`uNewCurrentExplosive`): the texture the HUD
/// layout gives the explosive box (`Current Explosive`), from samples.
const GRENADE_ICON: &str = "explosives_grenade_1";
/// Their reticles (`uReticleTexture`), `reticle_*` by the kind of round
/// (inferred from the textures' names: the guns' `WeaponUI` records, which
/// name them, aren't read yet).
const RIFLE_RETICLE: &str = "reticle_bullets";
const RPG_RETICLE: &str = "reticle_rockets";
const LAUNCHER_RETICLE: &str = "reticle_grenade";
/// Seconds an objective message stays in the message buffer, as
/// `DisplayObjectiveMessage` asks.
const MESSAGE_SECONDS: f64 = 5.0;
/// An objective message's words and priority from its kind, icon index and
/// text id, as `MrxGuiInterface.DisplayObjectiveMessage` builds them: the
/// kind's colour, the icon's tag, `[objective.<prefix><status>]`, the text.
/// Nothing for a kind the scripts don't know.
const WORD_MESSAGE: &str = r#"
local kind, icon, text = ...
local c = MrxGuiInterface.tObjectiveMessageConfigs[kind]
if not c then return nil end
local tag = MrxUtil.GetInlineIconNameByIndex(icon) or ""
return c.sColor .. tag .. " [objective." .. c.sPrefix .. c.sStatus .. "]" .. " " .. text,
    c.nPriority or 1
"#;
/// A mission's call to the HUD's interface, as the engine hands it on:
/// `HudInterface.<group>.<method>(HudInterface.<group>, data)`, or for a
/// `Pda.` group (`Pda.Database`), `PdaInterface`'s. Answers whether the
/// HUD has that method.
///
/// `HudInterface` is a global of `MrxGuiInterface`'s script, which runs in
/// its own environment like every module: its globals are the module's
/// members.
const HUD_CALL: &str = r#"
local group, method, data, seq, call = ...
-- The mission's callback (`fCallback`, kept in the mission's own Lua
-- state) stands here as a note of the call's number, for the game to
-- hand back ([`HudCall::callback`]).
if seq then
    data.fCallback = function(...)
        -- What the HUD passes after the call's own data (the shop's
        -- purchase: the item's id and how many) goes back with it, plain
        -- values only.
        local arg = { ... }
        local given = select('#', ...)
        local own = type(data.tCallbackData) == "table" and table.getn(data.tCallbackData) or 0
        if given > own then
            local extra = { seq }
            for i = own + 1, given do
                local v = arg[i]
                local t = type(v)
                if t == "string" or t == "number" or t == "boolean" then
                    table.insert(extra, v)
                else
                    table.insert(extra, false)
                end
            end
            __m2_hud_args = __m2_hud_args or {}
            table.insert(__m2_hud_args, extra)
            return
        end
        __m2_hud_done = __m2_hud_done or {}
        table.insert(__m2_hud_done, seq)
    end
end
-- The mission's `ToggleHud` (the HQ hides the HUD inside it): the HUD's
-- own manager hides or shows its widgets (`SetAllWidgetsSleep`), keeping
-- the message box and subtitles for a "briefing".
if group == "GuiManager" and method == "ToggleHud" then
    local m = rawget(_G, "MrxGuiManager")
    if type(m) ~= "table" or type(m.ToggleHud) ~= "function" then return false end
    m.ToggleHud(Player.GetLocalPlayer(), data.bOn, data.sReason)
    return true
end
local module = rawget(_G, "MrxGuiInterface")
local pda = group:sub(1, 4) == "Pda."
local hud = type(module) == "table" and (pda and module.PdaInterface or module.HudInterface)
local g = type(hud) == "table" and hud[pda and group:sub(5) or group]
local f = type(g) == "table" and g[method]
if type(f) ~= "function" then return false end
-- Message ids: the mission knows a message by its call's number
-- (`{ __m2_seq = n }`), the buffers by their own ids, kept here.
__m2_message_ids = __m2_message_ids or {}
local ids = type(data) == "table" and data.tMessageIds
if type(ids) == "table" and ids.__m2_seq then
    data.tMessageIds = __m2_message_ids[ids.__m2_seq] or {}
    __m2_message_ids[ids.__m2_seq] = nil
end
local r = f(g, data)
if method == "AddMessage" and call then
    __m2_message_ids[call] = r
end
return true
"#;
/// A mission's dialog box ([`HudCall`] group `DialogBox`, as the
/// mission's `DIALOG_BOXES` records it) put up with the HUD's own
/// `MrxGuiDialogBox` (its widgets, fonts and pad handling), or taken down.
/// The option picked goes into `__m2_hud_choices` with the call's number,
/// for the mission's callback ([`GameHud::take_choices`]).
/// A call the mission's scripts made on the PDA widget (their stand-in
/// for it, group `PdaWidget`), made on the HUD's own: the munitions
/// laptop's `UpdateSupport`. False when the HUD has no PDA or no such
/// method.
const PDA_CALL: &str = r##"
local method, args = ...
local g = rawget(_G, "MrxGui")
if type(g) ~= "table" or type(g.GetWidgetByNameAndOwner) ~= "function" then return false end
local w = g.GetWidgetByNameAndOwner("PDA", Sys.StringToGuid("0x1"))
if w == nil or type(w[method]) ~= "function" then return false end
w[method](w, unpack(args, 1, args.n or #args))
return true
"##;

pub(crate) const DIALOG_CALL: &str = r##"
local method, data, seq = ...
__m2_dialog_boxes = __m2_dialog_boxes or {}
local m = rawget(_G, "MrxGuiDialogBox")
if type(m) ~= "table" or type(m.DisplayDialogBox) ~= "function" then return false end
if method == "Display" then
    local rest = data.tRest or {}
    local box = m.DisplayDialogBox(Player.GetLocalPlayer(), data.sTitle, data.tOptions or {},
        data.nDefault or 1,
        function(picked)
            __m2_hud_choices = __m2_hud_choices or {}
            table.insert(__m2_hud_choices, { seq, tonumber(picked) or 0 })
            __m2_dialog_boxes[seq] = nil
        end,
        {}, rest[1], rest[2], rest[3], rest[4], rest[5], rest[6])
    __m2_dialog_boxes[seq] = box
    return box ~= nil
elseif method == "Scroll" and type(m.DisplayScrollingDialogBox) == "function" then
    local rest = data.tRest or {}
    local box = m.DisplayScrollingDialogBox(Player.GetLocalPlayer(), data.sText,
        function(picked)
            __m2_hud_choices = __m2_hud_choices or {}
            table.insert(__m2_hud_choices, { seq, tonumber(picked) or 0 })
            __m2_dialog_boxes[seq] = nil
        end,
        {}, data.bWager == true, rest[1], rest[2], rest[3])
    __m2_dialog_boxes[seq] = box
    return box ~= nil
elseif method == "Numeric" then
    -- The wager's digit box: the value accepted, or -1 - the value for a
    -- cancel (each callback's last argument is the value).
    local nb = rawget(_G, "MrxGuiNumericBox")
    if type(nb) ~= "table" or type(nb.DisplayNumericBox) ~= "function" then return false end
    local p, r = data.tArgs or {}, data.tRest or {}
    local function answer(v)
        __m2_hud_choices = __m2_hud_choices or {}
        table.insert(__m2_hud_choices, { seq, v })
        __m2_dialog_boxes[seq] = nil
    end
    local function last(...)
        local n = select("#", ...)
        if n == 0 then return 0 end
        return tonumber((select(n, ...))) or 0
    end
    local box = nb.DisplayNumericBox(Player.GetLocalPlayer(), p[1], p[2], p[3], p[4], p[5],
        p[6], p[7], p[8], p[9], p[10],
        function(...) answer(last(...)) end, {},
        function(...) answer(-1 - last(...)) end, {},
        r[1], r[2], r[3], r[4], r[5])
    __m2_dialog_boxes[seq] = box
    return box ~= nil
elseif method == "Close" then
    local box = __m2_dialog_boxes[data.nBox]
    __m2_dialog_boxes[data.nBox] = nil
    if type(box) == "table" and type(box.Close) == "function" then box.Close(box) end
    return true
end
return false
"##;

/// Answers a mission's dialog box that is not up as left (option 0).
const LEAVE_BOX: &str = r#"
__m2_hud_choices = __m2_hud_choices or {}
table.insert(__m2_hud_choices, { (...), 0 })
"#;

/// Puts the mission's dialog box call `c` to the HUD ([`DIALOG_CALL`]).
pub(crate) fn put_up_box(lua: &Lua, c: &HudCall, log: &mut Vec<String>) {
    let done = c.data.to_lua(lua).and_then(|data| {
        lua.load(DIALOG_CALL)
            .set_name("=m2-dialog call")
            .call::<bool>((c.method.as_str(), data, c.seq))
    });
    // A transit map that could not be put up is left: unseen, it
    // would hold her input for good.
    if !matches!(done, Ok(true))
        && let Plain::Table(data) = &c.data
        && data.contains(&(Plain::Text("bTransit".into()), Plain::Bool(true)))
    {
        let left = lua
            .load(LEAVE_BOX)
            .set_name("=m2-dialog leave")
            .call::<()>(c.seq);
        if let Err(e) = left {
            log.push(format!("dialog box {}: not left: {e}", c.seq));
        }
    }
    if matches!(done, Ok(false)) && c.method != "Close" {
        // On stderr too: the nightly reads it (`undrawn-box`). A `Close`
        // leaves nothing undrawn.
        eprintln!(
            "hud: dialog box {} {}: the HUD has no dialog box",
            c.seq, c.method
        );
    }
    log.push(match done {
        Ok(true) => format!("dialog box {} {}: {:?}", c.seq, c.method, c.data),
        Ok(false) => format!(
            "dialog box {} {}: the HUD has no dialog box",
            c.seq, c.method
        ),
        Err(e) => format!("dialog box {} {}: {e}", c.seq, c.method),
    });
}

/// Whether [`DIALOG_CALL`] can put up a box of `method`, a kind as
/// [`crate::mission::OpenDialog::method`] names it: for the log only.
/// A box drawn some other way has to be named here too, or the nightly's
/// `undrawn-box` alarm goes on.
pub fn draws_box(method: &str) -> bool {
    // The transit map comes to the HUD as a `Display` box
    // (`mission::DIALOG_BOXES`, its `transit`).
    let method = if method == "Transit" {
        "Display"
    } else {
        method
    };
    DIALOG_CALL.contains(&format!("method == \"{method}\""))
}

/// The pause menu's Medevac (`MrxGuiPauseScreen` asks
/// `MrxPlayer.CanMedEvac` to enable it, `GetMedEvacCost` for its message,
/// and calls `MrxPlayer.MedEvac` once confirmed): here the player module
/// is the mission's, in its own Lua state, so these answer as it last did
/// (`can`, `cost`) and the Medevac goes to the engine's library
/// (`M2MedEvac`, [`crate::pause::News::medevac`]) for the mission to run.
/// Set again each frame, over the module should it be loaded afresh.
const MEDEVAC: &str = r#"
local can, cost = ...
local p = rawget(_G, "MrxPlayer")
if type(p) ~= "table" then
    p = {}
    rawset(_G, "MrxPlayer", p)
end
rawset(p, "CanMedEvac", function() return can end)
rawset(p, "GetMedEvacCost", function() return cost end)
rawset(p, "MedEvac", function() LTILibName.M2MedEvac() end)
"#;

/// A pad button by the HUD's name for it (`BUTTON_PAD1_D`) as a
/// `ControllerInput` event's table, for a dialog box's `_HandleInputEvent`:
/// `ButtonPress` is `MrxGuiBase.Joystick`'s number for it. Nil when the
/// HUD's scripts don't name it.
const CONTROLLER_PRESS: &str = r#"
local name = ...
local base = rawget(_G, "MrxGuiBase")
local j = type(base) == "table" and base.Joystick
local b = type(j) == "table" and j[name]
if b == nil then return nil end
return { ButtonPress = b }
"#;

/// A call of the hijack scripts to one of the HUD's modules
/// (`MrxGuiHudActionHijack.ShowButton(player, button, ...)`), made here
/// as they made it.
const GUI_CALL: &str = r#"
local module, method, n = ...
local m = rawget(_G, module)
local f = type(m) == "table" and m[method]
if type(f) ~= "function" then return false end
f(select(4, ...))
return true
"#;

/// Makes hijack call `c` in the HUD's state: false if the HUD has no such
/// function.
pub(crate) fn gui_call(lua: &Lua, c: &GuiCall) -> mlua::Result<bool> {
    let mut args = vec![
        Value::String(lua.create_string(&c.module)?),
        Value::String(lua.create_string(&c.method)?),
        Value::Integer(c.args.len().max(1) as mlua::Integer),
    ];
    // Each takes the player first: she is the HUD's only one, whatever the
    // hijack's state called her.
    args.push(guid_value(PLAYER));
    for a in c.args.iter().skip(1) {
        args.push(a.to_lua(lua)?);
    }
    lua.load(GUI_CALL)
        .set_name("=m2-gui call")
        .call::<bool>(mlua::MultiValue::from_vec(args))
}

/// A region onto the radar by its name, as `WifVzBoundary` puts its
/// boundary there: the scripts' own `Hud.Radar:AddLineRegion` (colour and
/// alpha 0..=255, nil for the radar's defaults).
const ADD_REGION: &str = r#"
local name, r, g, b, a, invert = ...
local guid = Pg.GetGuidByName(name)
if guid then
    Hud.Radar:AddLineRegion({ vPlayer = Sys.StringToGuid("0x1"), uGuid = guid,
        nRed = r, nGreen = g, nBlue = b, nAlpha = a, bInvert = invert })
end
"#;
/// `FactionZone`'s `TrespassStateChange`, sent to the HUD's handlers.
const TRESPASS_EVENT: &str = r#"
local inside, faction = ...
MrxGui.SendEvent({ EventType = "TrespassStateChange", bTrespassing = inside,
    sFaction = faction })
"#;
/// The script posts the game's HUD makes for the contracts to hear, as
/// the game's one script state hears them: `MrxGuiPda` posts a beacon set
/// on its map and cleared (`HandleMarkerUpdate`, `HandleMarkerClear`).
pub const HUD_POSTS: &[&str] = &["GPS Beacon Set", "GPS Beacon Cleared"];
/// The engine's GPS destination events to the GUI, as the map movie's
/// `fscommand("destinationMarker", "x,z")` makes them (from the 360 code:
/// the command handler `0x82384348` hands the text to `0x82438FD8`, which
/// reads it with `"%d,%d"`, keeps it as the player's destination and sends
/// `{ EventType = "SetGPSDest", uPlayerGuid, PosX, PosZ }`;
/// `removeDestinationMarker` goes to `0x82439190`, which forgets it and
/// sends `{ EventType = "ClearGPSDest", uPlayerGuid }`). The PDA widget
/// maps them to `HandleMarkerUpdate` and `HandleMarkerClear`.
const GPS_DEST: &str = r#"
local x, z = ...
local player = Player.GetLocalPlayer()
if x then
    MrxGui.SendEvent({ EventType = "SetGPSDest", uPlayerGuid = player, PosX = x, PosZ = z })
else
    MrxGui.SendEvent({ EventType = "ClearGPSDest", uPlayerGuid = player })
end
"#;

/// The engine's word to the HUD on the context action in reach.
///
/// From the 360 code: the context action update (`0x82207538`) looks up
/// the function `SetContextActionMessage` of the script module
/// `0xb8984dbc` (`MrxGuiHudMelee`) once, and for each local player whose
/// nearest action in reach changed calls it with two arguments: the
/// action's text (the one `Pg.AddContextAction` gave), or nil when none
/// is in reach, and the player's guid. It passes no priority, so the
/// script files the text under its default, 1. The script shows it in
/// the layout's `Context Action Text` after the `[action]` button, with
/// its own alert sound, and fades it out when told nil.
///
/// Not done here: with no action in reach the 360 code can pass
/// `[ContextAction.Grapple]` (or `[neut][ContextAction.Grapple]`) in
/// place of nil, by two fields of the player (`+0x14c`, `+0x148`) the
/// port does not keep.
///
/// The HUD's widgets belong to player `0x1` here, as its other calls
/// name her.
const CONTEXT_ACTION: &str = r#"
local text = ...
local ok, m = pcall(import, "MrxGuiHudMelee")
if ok and type(m) == "table" and m.SetContextActionMessage then
    m.SetContextActionMessage(text, Sys.StringToGuid("0x1"))
end
"#;

/// Tells the HUD's script the context action in reach ([`CONTEXT_ACTION`]).
fn context_action(lua: &Lua, text: Option<&str>) -> mlua::Result<()> {
    lua.load(CONTEXT_ACTION)
        .set_name("=m2-hud context action")
        .call::<()>(text)
}

/// The engine's own prompts to the HUD (`crate::action_prompt`).
///
/// From the 360 code: when the player's action kind or its object changes,
/// `0x82438D10` takes the old prompt back (`0x822070E0`, by its kind) and
/// sends the new one (`0x82207018`) with its kind as the priority; the
/// HUD's `SetContextActionMessage(text, player, priority)` (nil to take
/// one back) files each text under its priority, shows the newest and,
/// when the one shown is taken back, the one left.
const ACTION_MESSAGE: &str = r#"
local old, kind, text = ...
local ok, m = pcall(import, "MrxGuiHudMelee")
if ok and type(m) == "table" and m.SetContextActionMessage then
    local me = Sys.StringToGuid("0x1")
    if old then m.SetContextActionMessage(nil, me, old) end
    if kind then m.SetContextActionMessage(text, me, kind) end
end
"#;

/// Tells the HUD's script that the engine's own prompt went from `old` to
/// `new` ([`ACTION_MESSAGE`]).
fn action_message(
    lua: &Lua,
    old: Option<&(u32, String)>,
    new: Option<&(u32, String)>,
) -> mlua::Result<()> {
    lua.load(ACTION_MESSAGE)
        .set_name("=m2-hud action prompt")
        .call::<()>((old.map(|o| o.0), new.map(|n| n.0), new.map(|n| n.1.clone())))
}

/// What the map movie's command `command(arg)` makes her GPS destination
/// ([`GPS_DEST`]): `Some(None)` clears it, `None` is no such command.
fn gps_command(command: &str, arg: &str) -> Option<Option<[i32; 2]>> {
    match command {
        "destinationMarker" => parse_pair(arg).map(Some),
        "removeDestinationMarker" => Some(None),
        _ => None,
    }
}

/// Keeps `dest` as her GPS destination (`None`: forgets it) and tells the
/// GUI ([`GPS_DEST`]). As on the 360, it is kept first, whatever the
/// scripts make of the event.
fn set_gps_dest(lua: &Lua, gps: &mut Gps, dest: Option<[i32; 2]>, log: &mut Vec<String>) {
    gps.set(dest.map(|d| d.map(|v| v as f32)));
    let args = dest.map_or((None, None), |[x, z]| (Some(x), Some(z)));
    let told = lua
        .load(GPS_DEST)
        .set_name("=m2-hud gps destination")
        .call::<()>(args);
    log.push(match dest {
        Some([x, z]) => format!("gps: the beacon set at [{x}, {z}]"),
        None => "gps: the beacon cleared".to_owned(),
    });
    if let Err(e) = told {
        log.push(format!("gps: the scripts told of the beacon: {e}"));
    }
}

/// A script post the HUD hands back: its name and its data's numbers.
pub type Post = (String, Vec<(String, f64)>);

/// The numbers in a post's data table, by name, sorted.
fn post_numbers(data: &mlua::Value) -> Vec<(String, f64)> {
    let mlua::Value::Table(t) = data else {
        return Vec::new();
    };
    let mut out: Vec<(String, f64)> = t.pairs::<String, f64>().flatten().collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Two whole numbers as `sscanf("%d,%d")` reads them: each its leading
/// sign and digits.
fn parse_pair(text: &str) -> Option<[i32; 2]> {
    fn int(s: &str) -> Option<i32> {
        let s = s.trim_start();
        let digits = s
            .char_indices()
            .take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+')))
            .last()?
            .0;
        s[..=digits].parse().ok()
    }
    let (a, b) = text.split_once(',')?;
    Some([int(a)?, int(b)?])
}

const REMOVE_REGION: &str = r#"
local guid = Pg.GetGuidByName(...)
if guid then
    Hud.Radar:RemoveLineRegion({ vPlayer = Sys.StringToGuid("0x1"), uGuid = guid })
end
"#;
/// The regions the radar's script holds for the movie: the
/// `MinimapFlash` widget object's `CustomData.tRegions` (each `uGuid`,
/// `sColor` `"0xRRGGBB"`, `nAlpha` 0..=100, `bInvert`).
const RADAR_ZONES: &str = r#"
local w = MrxGuiBase.WidgetIdIndex[...]
local held = w and w.CustomData and w.CustomData.tRegions
local out = {}
for _, r in pairs(held or {}) do out[#out + 1] = r end
return out
"#;
/// The satellite designator in her hands, for the gun box: a guid of the
/// scripts' world named as the template is (800052f3 "Satellite
/// Designator"). That template has no `WeaponUI` (the guns' icon and
/// reticle); its model is `global_weapon_detonator` and its equipment the
/// "C4 Detonator", so the gun box shows the detonator's HUD icon. Guessed:
/// no footage shows the gun box while she holds it.
const DESIGNATOR_GUID: u32 = 0x6000_0003;
const DESIGNATOR_ICON: &str = "explosives_c4_detonator";
/// A tank's cannon, while she drives one whose shells run out: the gun
/// template's own `WeaponUI` (80005fb5 "Mounted Tank Gun (Default)", the
/// AMX-30's): its icon `support_artillery` (the footage's gun box shows a
/// cannon there) and reticle `reticle_tank`, without the crosshair. The
/// template has no localized name, so the gun box names none.
const CANNON_GUID: u32 = 0x6000_0004;
/// The vehicle she drives, as the health box looks it up
/// (`Vehicle.GetFromRider` of her): it carries its template's labels, of
/// which `ArmorVehicle`, `ArmorLight`, `ArmorMedium` and `ArmorTank` pick
/// the badge `HUD_vehicle_armor_1` to `_4` (the AMX-30's "3").
const VEHICLE_GUID: u32 = 0x6000_0005;
const CANNON_ICON: &str = "support_artillery";
const CANNON_RETICLE: &str = "reticle_tank";
/// The first contract's free Satellite Guided Bomb, as the scripts know it
/// (`MrxSupportData`'s freebie the contract adds).
const SATELLITE_FREEBIE: &str = "VzaCon01_SatBomb";
/// Before the scripts run: `Pg.FindPointFromCamera` answers the satellite
/// view's middle while it is open (`__m2_hud_view`), for the view's rulers
/// (`MrxGuiSatellite.HandleXUpdate` reads the point under the screen's
/// middle); otherwise as before.
const VIEW_POINT: &str = r#"
local find = Pg.FindPointFromCamera
Pg.FindPointFromCamera = function(...)
    local v = __m2_hud_view
    if v then return v[1], v[2], v[3] end
    return find(...)
end
"#;
/// A free support item onto the support menu, as the contract gives it
/// (`MrxSupportData.AddFreebie(key, n, nil, nil, 1)`): the menu's own
/// `AddItem`, with its icon, name, count and "FREE". First two values the
/// scripts' world gets wrong: the satellite designator's AA level comes
/// from the global `bil` (a slip for nil in its script: nil in the game,
/// a stub here), and the item's faction from a field never set (nil in
/// the game, "" here); either would deny the item.
const ADD_FREEBIE: &str = r#"
local key, n = ...
local d = MrxSupportData.tFreebieData[key]
if not d then return end
if d.oSupport.oDesignator then d.oSupport.oDesignator.sAATestLevel = nil end
d.oSupport.sFactionId = false
if d.bActive then
    MrxPmc.SetFreebieQty(d.sName, n)
else
    MrxSupportData.AddFreebie(key, n, nil, nil, 1)
end
"#;
const REMOVE_FREEBIE: &str = r#"
local d = MrxSupportData.tFreebieData[...]
if d and d.bActive then MrxSupportData.RemoveFreebie(...) end
"#;
/// Her fuel, as the engine tells the HUD: how much, and of how much (her
/// capacity, `MrxPmc.GetFuelCapacity`, 300 at the start), which the fuel
/// box shows after it ("0/300"). What `MrxGuiInterface.SetFuel` does (its
/// module is not one the HUD's scripts load): each fuel box's value, then
/// "/" and the most as its appended text; not shown (the box opens with
/// the support menu, as in the footage).
const FUEL: &str = r#"
local fuel = ...
local cap = MrxPmc and MrxPmc.GetFuelCapacity and MrxPmc.GetFuelCapacity() or 300
for _, w in pairs(MrxGuiInterface._GetWidgetsForPlayers(nil, "fuel") or {}) do
    w:SetValue(fuel)
    w:SetAppendedString("/" .. cap)
end
"#;
/// Her cash, fuel and support stock (by item key) as mirrored into the
/// HUD's `MrxPmc` ([`PMC_MIRROR`]).
type Pmc = (Option<f64>, Option<f64>, Vec<(String, u32)>);
/// Her cash, fuel and support stock as the mission's scripts hold them
/// (`MrxPmc` there), for this state's `MrxPmc` to answer: its getters are
/// set to answer these (the module's own copy here never changes).
const PMC_MIRROR: &str = r#"
local cash, fuel, stock = ...
__m2_cash, __m2_fuel, __m2_stock = cash, fuel, stock
local m = rawget(_G, "MrxPmc")
if type(m) == "table" then
    rawset(m, "GetCashQty", function() return __m2_cash or 0 end)
    rawset(m, "GetFuelQty", function() return __m2_fuel or 0 end)
    rawset(m, "GetSupportQty", function(key) return (__m2_stock or {})[key] or 0 end)
end
"#;
/// The support menu opened (true) or closed: its own `Open` and `Close`.
const SUPPORT_MENU: &str = r#"
local open = ...
local menus = MrxGuiInterface._GetWidgetsForPlayers(Sys.StringToGuid("0x1"), "Support Menu")
for _, w in pairs(menus or {}) do
    if open then w:Open() else w:Close() end
end
"#;
/// Before the satellite view opens: the timing wheel's wedges (degrees
/// clockwise from the top) and the cost, as the satellite designator
/// gives them (`MrxGuiManager.SetSatelliteMinigameData`, `SetSatelliteCost`).
const SATELLITE_SETUP: &str = r#"
local sectors, cost = ...
local p = Sys.StringToGuid("0x1")
MrxGuiManager.SetSatelliteMinigameData(p, sectors)
MrxGuiManager.SetSatelliteCost(p, cost)
"#;
/// Each frame the view is open, before the scripts step: the time and
/// cost the view's boxes count up (its `_TimeUpdate` adds the step to
/// `nTime`; the cost is in dollars).
const SATELLITE_FEED: &str = r#"
local time, cost = ...
local w = MrxGui.GetWidgetByNameAndOwner("Satellite overlay", Sys.StringToGuid("0x1"))
local m = w and w.CustomData.oMinigame
if not m then return end
m.CustomData.nTime = time
m.CustomData.nCost = cost
m.CustomData.nCashPerSecond = 0
"#;
/// As the satellite's view closes: its overlay takes no more presses
/// (`CustomData.bExiting`), as the timing wheel's own end leaves it
/// (`MrxGuiSatellite._CompleteMinigame` sets it; `_OpenMinigame` clears
/// it as the view next opens). The overlay's `_HandleInput` starts the
/// wheel (`BeginMinigame`: its pop-up sound, then a beep each time the
/// marker enters a wedge) on any confirm press it gets while the flag is
/// clear. The play runs the wheel itself and never ended the overlay's,
/// so a later confirm (the HQ's Accept box) started it again and it
/// beeped on through Fiona's briefing (playtest of e8749a2a).
const SATELLITE_DONE: &str = r#"
local w = MrxGui.GetWidgetByNameAndOwner("Satellite overlay", Sys.StringToGuid("0x1"))
if w and type(w.CustomData) == "table" then w.CustomData.bExiting = true end
"#;
/// The HUD's tutorial box (`MrxGuiTutorial`: the line typed out under its
/// header, right of the middle) says this, or is put away (nil).
const TUTORIAL: &str = r#"
local text = ...
local w = MrxGui.GetWidgetByNameAndOwner("tutorial", Sys.StringToGuid("0x1"))
if w and w.SetText then w:SetText(text) end
"#;
/// After the scripts step, while the timing wheel shows: the wheel's own
/// widgets posed as the play has it (the minigame's own clock and hit
/// test are the play's): its size (0..=1 of the layout's), the marker's
/// angle (degrees clockwise from the top), which wedges the marker is in,
/// and the last press's mark (true a check, false a cross). As the
/// minigame draws them: a wedge lights while the marker passes through it,
/// the disc flashes green on a hit and red on a miss, under the check or
/// cross. With no size the wheel is put away. Answers what it found
/// ("no overlay", "no minigame", "put away" or "posed") and the overlay's
/// and the minigame's widget ids, for the log.
const SATELLITE_WHEEL: &str = r#"
local size, angle, inside, mark = ...
local base = rawget(_G, "MrxGuiBase")
local function id_of(x)
    for id, o in pairs(base and base.WidgetIdIndex or {}) do
        if o == x then return id end
    end
end
local w = MrxGui.GetWidgetByNameAndOwner("Satellite overlay", Sys.StringToGuid("0x1"))
if not w then return "no overlay" end
local m = w.CustomData.oMinigame
if not m then return "no minigame", id_of(w) end
local c = m.CustomData
if not size or size <= 0 then
    m:SetVisible(false)
    return "put away", id_of(w), id_of(m)
end
m:SetVisible(true)
w.CustomData.oReticle:SetVisible(false)
local r = 128 * size
local function place(x)
    x:SetLocation(c.nCenterX - r, c.nCenterY - r, c.nCenterX + r, c.nCenterY + r)
    x:SetVisible(true)
end
place(c.oBg)
if mark == true then
    c.oBg:SetColor(0, 255, 0, 255)
elseif mark == false then
    c.oBg:SetColor(200, 0, 0, 255)
else
    c.oBg:SetColor(MrxGuiSatellite.nBaseBgR, MrxGuiSatellite.nBaseBgG, MrxGuiSatellite.nBaseBgB, 255)
end
for i, s in ipairs(c.tSectorWidgets) do
    if s.CustomData.bInUse then
        place(s)
        if inside == i then
            s:SetColor(255, 255, 255, 255)
        else
            s:SetColor(MrxGuiSatellite.nSliceR, MrxGuiSatellite.nSliceG, MrxGuiSatellite.nSliceB, 255)
        end
    end
end
place(c.oCursor)
c.oCursor:SetRotation(angle)
-- The fire button's picture in the middle of the wedge the marker is in,
-- 80 of the wheel's 128 out, as the minigame's own update puts it; gone
-- after a press.
local d = inside and c.tSectorData and c.tSectorData[inside]
if d and mark == nil then
    local a = math.rad((d[1] + d[2]) / 2)
    local bx, by = c.nCenterX + math.sin(a) * 80 * size, c.nCenterY - math.cos(a) * 80 * size
    c.oButton:SetLocation(bx - 16 * size, by - 16 * size, bx + 16 * size, by + 16 * size)
    c.oButton:SetVisible(true)
    c.oButton:SetTranslucency(255)
else
    c.oButton:SetVisible(false)
end
if mark == nil then
    c.oFeedback:SetVisible(false)
else
    place(c.oFeedback)
    c.oFeedback:SetTexture(mark and "icon_success" or "icon_fail")
    c.oFeedback:SetTranslucency(255)
end
return "posed", id_of(w), id_of(m)
"#;
/// The satellite view's help, in the tutorial box as the PC footage has
/// it (its own `Satellite Help` text stays blank): what the first
/// contract's own tutorial lines say there (`Net.SetTutorialMessage`):
/// steering the view and confirming the target (`[move] Move view`,
/// `[pfire] Confirm target`), then the PC's prompt for the timing wheel
/// (`Press [pfire] at the right time.`). For a view opened without the
/// mission's scripts; with them, their line.
const VIEW_HELP: &str = "[Tutorial.MoveCamera][n][SHELL.PCShell.Tutorial_ConfirmTarget_PC]";
const WHEEL_HELP: &str = "[SHELL.PCShell.Tutorial_SatMinigame_PC]";
/// Seconds of play the scripts are given at most per frame.
const MAX_STEP: f64 = 0.25;
/// Largest texture size decoded, pixels.
const MAX_TEXTURE: u32 = 2048;

/// The minimap's art: the engine draws the HUD's "VZ" map itself; it is
/// made the size of the island-wide map the distant terrain wears, the
/// island (`ISLAND` metres square, centred on the origin) seen from above,
/// `+x` and `+z` towards its left and top edges: its sea (see
/// [`radar_map`]), and the grey of its paved roads tells them from tracks.
const MAP_TEXTURE: &str = "vz_lrterrain";
/// The radar's movie, whose `roads_mc` holds the island's map of sea and
/// roads ([`minimap::MovieMap`]): the radar's map is drawn from it, and
/// from the terrain and the road network only without it.
const RADAR_MOVIE: &str = "minimap";
/// The radar's backdrop (its `sBorderTexture`), with the north pointer on
/// its rim, `BORDER` virtual units across round a minimap 100 across.
const BORDER_TEXTURE: &str = "global_gui_hud_radar";
const BORDER: f32 = 154.0 / 100.0;
/// What the radar strokes its dashed roads with: two dashes, white in a
/// black rim, along 32 Ã— 8 pixels.
const PATH_TEXTURE: &str = "global_radar_path";
/// The texture's across (u) through the middle of a dash: a paved road is
/// stroked with that column alone, solid with the dashes' rim.
const PATH_SOLID_U: f32 = 3.5 / 32.0;
/// The texture's across (u) of its first dash, rim to rim.
const PATH_DASH_U: f32 = 8.0 / 32.0;
/// Metres from the minimap's centre to its rim when the scripts set none
/// (`MinimapDataUpdateHandler` sets 150 at a walk, up to 400 at speed).
const DEFAULT_RANGE: f32 = 150.0;

/// What the HUD is told each frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HudState {
    /// Screen size in points.
    pub size: [f32; 2],
    /// The road graph her GPS route is searched on (none before the
    /// world is there).
    pub road_graph: Option<std::sync::Arc<m2_engine::gps_route::RoadGraph>>,
    /// The pad's (or the touch controls') left stick, x right and y up,
    /// for the PDA's map.
    pub stick: [f32; 2],
    /// The pad's right stick, x right and y up: the PDA map's zoom.
    pub right_stick: [f32; 2],
    /// Seconds since the last state.
    pub dt: f64,
    /// The open PDA has the world stand ([`Game::pda_pauses`]).
    pub world_waits: bool,
    /// Health, 0..=100: hers, or the vehicle's she is in.
    pub hp: f32,
    pub in_vehicle: bool,
    /// She mans an emplaced gun: its weapon is the drawn one
    /// ([`seat_gun`](Self::seat_gun)), her health stays her own.
    pub at_gun: bool,
    /// Health as the health record holds it, (current, most): hers, or
    /// the vehicle's she rides, in its own units (`GuiHealthUpdate`).
    pub health: [f32; 2],
    /// The vehicle she rides: its health, (current, most)
    /// (`GuiVehicleHealthUpdate`).
    pub vehicle_health: Option<[f32; 2]>,
    /// Her drawn weapon's spread as the reticle takes it: the larger of
    /// its cone and its spread now, radians, times 1.8. `None`: no weapon
    /// the port knows the spread of.
    pub spread: Option<f32>,
    /// The hero she is and her health when whole: the HUD's scripts know
    /// her player by them ([`crate::mission::set_hero`]). `None` leaves
    /// them be (the HUD starts as [`GameHud::start`]'s hero).
    pub hero: Option<(Hero, f32)>,
    pub weapon: Weapon,
    /// The gun in her rifle's place, as its template names and shows it
    /// (`WeaponUI`): the pistol, the shotgun. `None`: the carbine she
    /// starts with, as the constants have it.
    pub gun: Option<(u32, String, m2_engine::weapons::GunUi)>,
    pub fired: Fired,
    /// The times she asked to see her ammo (reload, a weapon switch;
    /// `Combat::ammo_shown`): each puts both ammo boxes up.
    pub ammo_shown: u32,
    /// The requests to show every counter so far
    /// ([`SHOW_ALL_COUNTERS`]).
    pub counters_shown: u32,
    /// The rifle's rounds: in the clip, stored.
    pub rifle: Rounds,
    /// Rounds the gun in her hands holds a clip (the carbine's 30, the
    /// shotgun's own).
    pub rifle_clip: u32,
    /// Rounds picked up (a supply crate's rockets).
    pub picked: Picked,
    /// The grenade launcher's rounds, while she carries one.
    pub launcher: Option<Rounds>,
    /// What she has left of the explosive she has chosen to throw
    /// (grenades, C4 or mines), or the smoke a support call handed her: the
    /// explosives box's count.
    pub grenades: u32,
    /// That explosive's icon, where not the grenade's ([`crate::combat::Combat::explosive_shown`]).
    pub explosive_icon: Option<u32>,
    /// The label of the vehicle she is in.
    pub vehicle: Option<String>,
    /// The templates that vehicle may be, its own first: their labels
    /// pick the health box's armour badge.
    pub vehicle_templates: Vec<String>,
    /// The string table keys of the names the game shows for those
    /// templates (their `LocalizedName`s), in the same order: the vehicle
    /// box names it by the first the strings hold.
    pub vehicle_names: Vec<u32>,
    /// Its cannon's shells, when they run out: left, and how many it
    /// carries (the AMX-30's 40, counted down in the gun box).
    pub cannon: Option<(u32, u32)>,
    /// The weapon her seat fires, other than a tank's cannon: a tank's
    /// machine gun while she has it chosen, a helicopter's guns or rocket
    /// pods, a gunner's gun ([`seat_gun`]); the emplaced gun's she mans.
    pub seat_gun: Option<SeatGun>,
    /// Her seat in the vehicle she rides fires no weapon
    /// ([`crate::scene::ParkedVehicle::seat_fires`]).
    pub seat_unarmed: bool,
    /// Which way the camera that draws the frame looks, degrees, growing
    /// as it turns left (`Player.GetCameraXZHeading`): hers in play, on
    /// foot or driving ([`crate::game::Game::view_heading`]). The radar's
    /// north pointer sits this far clockwise round its rim, as the PC
    /// footage's does (from the footage: north found in every eighth of
    /// the rim over the first contracts). That it is the camera's heading
    /// and not her facing is from the scripts: `MinimapDataUpdateHandler`
    /// passes the heading it is given on as the rotation; which heading
    /// the engine gives it was not read from the 360 code.
    pub heading: f32,
    /// Hurts since the last state: damage and the bearing it came from
    /// (see [`direction`]).
    pub hurts: Vec<(f32, f32)>,
    /// Messages for the message buffer since the last state.
    pub messages: Vec<ObjectiveMessage>,
    /// Who is under the reticle, as `GuiReticleUpdate` takes it: -1 an
    /// enemy, 0 anyone else; their health, and its most (their template's
    /// `Health`: a VZ soldier's 75).
    pub target: Option<(i32, i32, i32)>,
    /// Where she is (world), and which way she faces: degrees, growing
    /// turning left, as the heading.
    pub position: Option<[f32; 3]>,
    /// For `--gps-check` only: a GPS destination (x, z), taken as the map's
    /// beacon sets one.
    pub gps_dest: Option<[f32; 2]>,
    /// For `--gps-check` only: commands taken as the PDA's movie's own
    /// (`destinationMarker` and its text).
    pub map_commands: Vec<(String, String)>,
    /// The scripts' clearings of her GPS so far ([`Game::gps_clears`]).
    pub gps_clears: u32,
    pub facing: f32,
    /// The radar's objective blips, for the minimap.
    pub blips: Vec<crate::mission::RadarView>,
    /// Textures the world's icons draw, by name hash: the objective
    /// markers' and the pickups' markers' ([`crate::pickup_marker`]).
    pub textures: Vec<u32>,
    /// Where the reticle goes: the screen point her weapon (or her
    /// vehicle's gun) aims at, -1..=1 across and up the screen as
    /// `Gui.GetReticlePosition` answers. None hides it (down, or in a
    /// vehicle without a gun).
    pub reticle: Option<[f32; 2]>,
    /// The sea's height, metres: the radar's map is water below it.
    pub sea_level: Option<f32>,
    /// The regions the mission has on the radar.
    pub radar_regions: Vec<RadarRegion>,
    /// Her support: the item ready, the menu, the designator, the
    /// satellite's view and its wheel.
    pub support: SupportHud,
    /// The tutorial line the mission has up (`Net.SetTutorialMessage`), for
    /// the HUD's own tutorial box.
    pub tutorial: Option<String>,
    /// The last support call turned down, numbered
    /// ([`crate::mission::MissionView::support_notice`]).
    pub support_notice: Option<(u32, String)>,
    /// The mission's calls to the HUD's interface (`Hud.Fanfare:Create`...)
    /// not yet passed on.
    pub hud_calls: Vec<HudCall>,
    /// The hijack scripts' calls to the HUD's modules (the buttons to
    /// press), not yet passed on.
    pub gui_calls: Vec<GuiCall>,
    /// Keys going down (true) or up while the PDA is open, as Flash's key
    /// codes ([`flash_key`]): the PDA's movies' own `Key` listeners take
    /// them (the map's Home shows the current contract).
    pub keys: Vec<(i32, bool)>,
    /// The pad's buttons and stick pushes as the PDA's keys
    /// ([`crate::pad::Pad::pda_keys`]): for its movies only, not its
    /// map's movement keys (the stick moves the map itself).
    pub pad_keys: Vec<(i32, bool)>,
    /// The GUI's named buttons pressed (`"selection"`: Enter), for the
    /// scripts' `Button` events (the contract fanfare's skip).
    pub buttons: Vec<String>,
    /// The pad's buttons pressed for a dialog box the mission put up
    /// ([`crate::mission`]'s `DIALOG_BOXES`), by the HUD's names for them
    /// (`MrxGuiBase.Joystick`'s `BUTTON_PAD1_U`...): each goes to the box
    /// as a `ControllerInput` event.
    pub dialog_keys: Vec<&'static str>,
    /// What the mission's scripts answer for the pause menu's Medevac:
    /// whether she can be flown out, and its cost
    /// ([`crate::mission::MissionLink::medevac_state`]).
    pub medevac: Option<(bool, f64)>,
    /// The game was just saved: the HUD's save icon is up
    /// ([`crate::game::SAVE_ICON_SECONDS`]).
    pub saving: bool,
    /// The contract's objectives for the PDA: text id and icon tag each
    /// (`MissionView::pda_objectives`).
    pub pda_objectives: Vec<(String, String)>,
    /// Her cash, as the scripts hold it (`PlayerCashChanged` tells the HUD;
    /// the PDA's stats page reads `Player.GetCash`).
    pub cash: Option<f64>,
    /// Her fuel and her support stock by item key, as the scripts hold
    /// them: the HUD's own `MrxPmc` answers them (the shop's `store`, the
    /// PDA's stockpile).
    pub fuel: Option<f64>,
    pub stock: Vec<(String, u32)>,
    /// What the faction zones last told the HUD (`MissionView::trespass`).
    pub trespass: crate::mission::Trespass,
    /// A homing launcher is up: how far its lock has come (0 to 1) and
    /// where its target is on the screen (x right, y up, -1 to 1), while
    /// it is locking on one in view ([`STINGER_UPDATE`]).
    pub homing: Option<Option<(f32, [f32; 2])>>,
    /// The homing launcher's lock cone, degrees, if its template says
    /// ([`stinger_frame`]).
    pub homing_cone: Option<f32>,
    /// The text of the scripts' context action in her reach
    /// (`Pg.AddContextAction`), for the game's own prompt
    /// ([`CONTEXT_ACTION`]).
    pub context_action: Option<String>,
    /// The engine's own prompt in reach: its kind and text
    /// ([`ACTION_MESSAGE`]).
    pub action: Option<(u32, String)>,
    /// Whether vehicle disguises work, and her disguise while one holds:
    /// how much is left (0..=100) and whether it holds.
    pub vehicle_disguise: bool,
    pub disguise: Option<(f32, bool)>,
    /// The faction of the vehicle she rides, as the scripts have it
    /// ([`crate::mission::MissionView::vehicle_faction`]).
    pub vehicle_faction: Option<u32>,
    /// The keys bound to the texts' control words (`("support", "T")`,
    /// [`crate::input::token_keys`]), for those the fonts have no picture
    /// for ([`gui_runtime::Screen::set_key_names`]).
    pub key_names: Vec<(String, String)>,
    /// An Xbox pad plays ([`crate::pad`]): the texts' control words show
    /// its pictures and the hijack's buttons its Xbox ones
    /// ([`gui_runtime::Screen::set_pad`]).
    pub pad: bool,
    /// The pause menu is wanted open (Escape, the pad's Start): the
    /// engine's `Pause` game state, which the pause layout's
    /// `MrxGuiPauseScreen` opens its movie for.
    pub pause: bool,
    /// The player's settings and saves, for the pause menu's movie
    /// ([`crate::pause`]).
    pub pause_settings: crate::pause::Settings,
    /// Keys and mouse buttons pressed while the pause menu's keyboard
    /// table waited for one ([`crate::pause::News::capture`]).
    pub pause_captured: Vec<crate::input::Control>,
    /// The pad, for the menus' joystick screen.
    pub pause_pad: crate::pause::PadReport,
    /// The mouse pointer (screen points), while the menus show it, and the
    /// left button going down (true) and up since the last frame: for the
    /// menu movies' buttons (the front end's, the pause menu's).
    pub pointer: Option<[f32; 2]>,
    pub clicks: Vec<bool>,
    /// The front end's attract video is over (it ended, or a key or tap
    /// cut it short): its scripts go back to the `Shell` game state
    /// ([`ShellNews::attract`]).
    pub shell_wake: bool,
    /// Her binoculars are up: what their screen shows
    /// ([`crate::binoculars`]).
    pub binoculars: Option<binoculars::View>,
}

/// The pointer (`at`, screen points) and the left button's presses (true)
/// and releases among `events`, for the menu movies
/// ([`HudState::pointer`]).
///
/// The window losing the focus lets the button go: the system sends no
/// release then (invented: what the PC game does was not read).
pub fn pointer_input(
    events: &[egui::Event],
    at: Option<egui::Pos2>,
) -> (Option<[f32; 2]>, Vec<bool>) {
    let clicks = events
        .iter()
        .filter_map(|e| match e {
            egui::Event::PointerButton {
                button: egui::PointerButton::Primary,
                pressed,
                ..
            } => Some(*pressed),
            egui::Event::WindowFocused(false) => Some(false),
            _ => None,
        })
        .collect();
    (at.map(|p| [p.x, p.y]), clicks)
}

/// Flash's key code (the PC's virtual-key code) of `key`, for the keys
/// the PDA's movies listen for and their neighbours.
pub fn flash_key(key: egui::Key) -> Option<i32> {
    use egui::Key::*;
    let name = key.name();
    if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(i32::from(name.as_bytes()[0].to_ascii_uppercase()));
    }
    Some(match key {
        Backspace => 8,
        Tab => 9,
        Enter => 13,
        Escape => 27,
        Space => 32,
        PageUp => 33,
        PageDown => 34,
        End => 35,
        Home => 36,
        ArrowLeft => 37,
        ArrowUp => 38,
        ArrowRight => 39,
        ArrowDown => 40,
        Insert => 45,
        Delete => 46,
        // The right stick's down and right in the PDA (`pad::PDA_STICK_KEYS`).
        Semicolon => 186,
        Quote => 222,
        OpenBracket => 219,
        CloseBracket => 221,
        _ => return None,
    })
}

/// Flash's Shift (key code 16) going down or up, from whether Shift is
/// held now (`now`) against last frame (`was`, updated). egui reports
/// Shift only as a modifier, with no key event of its own, so without
/// this the movies never saw it (the PDA's B, cancel, is Shift: U5 play
/// check).
pub fn shift_edge(was: &mut bool, now: bool) -> Option<(i32, bool)> {
    const SHIFT: i32 = 16;
    (std::mem::replace(was, now) != now).then_some((SHIFT, now))
}

/// A value passed between the mission's scripts and the HUD's, which run
/// in Lua states of their own: what a table of plain values holds, and
/// guids (functions and other userdata are left out). The states agree
/// on guids: the player is 1 in both.
#[derive(Clone, Debug, PartialEq)]
pub enum Plain {
    Nil,
    Bool(bool),
    Number(f64),
    Text(String),
    Guid(u32),
    Table(Vec<(Plain, Plain)>),
}

impl Plain {
    /// Tables this deep are copied; deeper ones are left out.
    const DEPTH: usize = 4;

    pub fn of(v: &Value) -> Self {
        Self::at(v, 0)
    }

    fn at(v: &Value, depth: usize) -> Self {
        match v {
            Value::Boolean(b) => Plain::Bool(*b),
            Value::Integer(n) => Plain::Number(*n as f64),
            Value::Number(n) => Plain::Number(*n),
            Value::String(s) => Plain::Text(s.to_string_lossy()),
            Value::LightUserData(_) => as_guid(v).map_or(Plain::Nil, Plain::Guid),
            Value::Table(t) if depth < Self::DEPTH => Plain::Table(
                t.pairs::<Value, Value>()
                    .flatten()
                    .map(|(k, v)| (Self::at(&k, depth + 1), Self::at(&v, depth + 1)))
                    .filter(|(k, v)| *k != Plain::Nil && *v != Plain::Nil)
                    .collect(),
            ),
            _ => Plain::Nil,
        }
    }

    pub fn to_lua(&self, lua: &Lua) -> mlua::Result<Value> {
        Ok(match self {
            Plain::Nil => Value::Nil,
            Plain::Bool(b) => Value::Boolean(*b),
            // Whole numbers as integers, as the scripts wrote them.
            Plain::Number(n) if n.fract() == 0.0 && n.abs() < f64::from(i32::MAX) => {
                Value::Integer(*n as mlua::Integer)
            }
            Plain::Number(n) => Value::Number(*n),
            Plain::Text(t) => Value::String(lua.create_string(t)?),
            Plain::Guid(g) => guid_value(*g),
            Plain::Table(pairs) => {
                let t = lua.create_table()?;
                for (k, v) in pairs {
                    t.raw_set(k.to_lua(lua)?, v.to_lua(lua)?)?;
                }
                Value::Table(t)
            }
        })
    }
}

/// A call the mission's scripts made to the HUD through the engine's `Hud`
/// library (`Hud.Fanfare:Create({ sType = "contract", ... })`), which the
/// engine hands to the HUD's `HudInterface.<group>.<method>`.
#[derive(Clone, Debug, PartialEq)]
pub struct HudCall {
    /// Counts the calls from the mission's start, to pass each on once.
    pub seq: u64,
    pub group: String,
    pub method: String,
    pub data: Plain,
    /// The call carried a callback (`fCallback`, as the contract's
    /// fanfare does, which the flow waits on); the HUD hands its number
    /// back when it calls it ([`GameHud::take_callbacks`]).
    pub callback: bool,
}

/// The reticle's kind and health for a person under it: soldiers who have
/// turned on her, or whose army is `hostile` to her, are enemies (-1),
/// anyone else 0 (the 360 goes by the relation alone, below -33:
/// 0x822F0A70); their health of the most
/// they started with (a soldier's template's, a civilian's 100), which the
/// arc shows a share of.
fn target_health(n: &crate::npc::Npc, hostile: bool) -> (i32, i32, i32) {
    let enemy = n.soldier && (n.alert || hostile);
    let most = n.most_hp.round().max(1.0);
    (
        -i32::from(enemy),
        n.hp.round().clamp(0.0, most) as i32,
        most as i32,
    )
}

impl HudState {
    /// Whether she uses a seat's weapon, a vehicle's or an emplaced gun's.
    fn seated(&self) -> bool {
        self.in_vehicle || self.at_gun
    }

    /// What the play shows now (the screen size and time step are the
    /// HUD's to fill in). Takes her hurts from `game`.
    pub fn of(game: &mut Game) -> Self {
        let player = game.scene.player.as_ref();
        let vehicle = player
            .and_then(|p| p.driving)
            .and_then(|i| game.scene.vehicles.get(i));
        let at = player.map(|p| p.character.position);
        // The person under the crosshair, on foot and from a seat, past
        // the vehicle she rides (from the 360 code: one pick for both,
        // which leaves out her own ride, 0x8243B890).
        let people = &game.scene.people;
        let own = vehicle.and_then(|v| v.id);
        let target = player
            .zip(game.scene.world.as_ref())
            .and_then(|(p, w)| Combat::aim_probe_past(&w.physics, people, p, own))
            .and_then(|(_, person)| people.npcs.get(person?))
            .filter(|n| n.alive)
            .map(|n| target_health(n, n.faction.is_some_and(|f| people.fights_for(f))));
        let hurts = game
            .combat
            .take_hurts()
            .into_iter()
            .map(|(damage, from)| (damage, direction(at, from)))
            .collect();
        let vehicle_health = vehicle.map(|v| v.health_record());
        Self {
            world_waits: game.pda_paused,
            hp: vehicle.map_or(game.combat.hp_percent(), |v| v.health()),
            in_vehicle: vehicle.is_some(),
            seat_unarmed: vehicle.is_some_and(|v| !v.seat_fires(game.combat.seat)),
            at_gun: vehicle.is_none() && game.combat.manned.is_some(),
            health: vehicle_health.unwrap_or([game.combat.hp, game.combat.max_hp]),
            vehicle_health,
            spread: vehicle
                .is_none()
                .then(|| game.combat.reticle_spread())
                .flatten(),
            weapon: game.combat.weapon,
            gun: {
                let r = &game.combat.rifle;
                r.template.zip(r.ui).map(|(t, ui)| (t, r.name.clone(), ui))
            },
            fired: game.combat.fired,
            ammo_shown: game.combat.ammo_shown,
            homing_cone: game
                .scene
                .arms()
                .and_then(|a| a.lock_cones.get(&game.combat.launcher.template?).copied()),
            counters_shown: game.combat.counters_shown,
            picked: game.combat.picked,
            launcher: game.combat.launcher_rounds,
            rifle: game.combat.rifle_rounds,
            rifle_clip: game.combat.rifle.clip,
            grenades: game.combat.explosive_shown().1,
            explosive_icon: game.combat.explosive_shown().2,
            vehicle: vehicle.map(|v| v.spec.label.clone()),
            vehicle_templates: vehicle
                .zip(game.scene.world.as_ref())
                .map(|(v, w)| w.index.template_db.names_for(&v.spec.label, v.spec.model))
                .unwrap_or_default(),
            vehicle_names: vehicle
                .zip(game.scene.world.as_ref())
                .map(|(v, w)| {
                    w.index
                        .template_db
                        .localized_keys(&v.spec.label, v.spec.model)
                })
                .unwrap_or_default(),
            // The driver's guns' counts, only in the driver's seat (a
            // gunner fires her seat's own).
            cannon: vehicle
                .filter(|_| game.combat.seat == 0)
                .and_then(|v| Some((v.rounds()?, v.spec.tuning.gun?.rounds))),
            // Elsewhere, her seat's own weapon's (the 360's HUD counts the
            // weapon her seat fires, in any seat: `EvGuiAmmo_Test`
            // 0x8234D030). An emplaced gun is such a seat: taking it puts
            // its weapon where the drawn one is looked up (0x8242E380,
            // 0x8228EAE8), letting go takes it out (0x8242E268).
            seat_gun: match vehicle {
                Some(v) => seat_gun(v, game.combat.seat, game.combat.vehicle_gun),
                None => game.combat.manned.as_ref().map(manned_gun),
            }
            .map(|gun| {
                let cones = game.scene.arms().map(|a| &a.lock_cones);
                let cone = cones.and_then(|c| c.get(&gun.template).copied());
                SeatGun { cone, ..gun }
            }),
            heading: game.view_heading().to_degrees(),
            target,
            position: at.map(|p| p.to_array()),
            facing: player.map_or(0.0, |p| p.facing.to_degrees()),
            hurts,
            sea_level: game.scene.world.as_ref().map(|w| w.settings.sea_level),
            saving: game.save_icon > 0.0,
            hero: Some((game.scene.hero, game.combat.max_hp)),
            road_graph: game.road_graph(),
            gps_clears: game.gps_clears,
            binoculars: game.walking().and_then(|p| {
                let scope = p.scope.map(|b| (b.zoom(), true));
                p.binoculars
                    .map(|b| (b.zoom(), false))
                    .or(scope)
                    .map(|(zoom, sniper)| binoculars::View {
                        focus: game.binocular_focus(),
                        zoom,
                        sniper,
                        heading: binoculars::wrap_degrees(game.view_heading().to_degrees()),
                        pitch: p.pitch.to_degrees(),
                    })
            }),
            ..Self::default()
        }
    }

    /// Folds a later state into this one: events add up, the rest is the
    /// later's.
    fn merge(&mut self, later: Self) {
        let dt = self.dt + later.dt;
        let mut hurts = std::mem::take(&mut self.hurts);
        let mut messages = std::mem::take(&mut self.messages);
        let mut hud_calls = std::mem::take(&mut self.hud_calls);
        let mut gui_calls = std::mem::take(&mut self.gui_calls);
        gui_calls.extend(later.gui_calls.iter().cloned());
        let mut keys = std::mem::take(&mut self.keys);
        keys.extend(later.keys.iter().copied());
        let mut pad_keys = std::mem::take(&mut self.pad_keys);
        pad_keys.extend(later.pad_keys.iter().copied());
        let mut buttons = std::mem::take(&mut self.buttons);
        buttons.extend(later.buttons.iter().cloned());
        let mut dialog_keys = std::mem::take(&mut self.dialog_keys);
        dialog_keys.extend(later.dialog_keys.iter().copied());
        let mut pause_captured = std::mem::take(&mut self.pause_captured);
        pause_captured.extend(later.pause_captured.iter().copied());
        let mut pause_pad = later.pause_pad.clone();
        pause_pad.captured = std::mem::take(&mut self.pause_pad.captured);
        pause_pad
            .captured
            .extend(later.pause_pad.captured.iter().copied());
        let mut clicks = std::mem::take(&mut self.clicks);
        clicks.extend(later.clicks.iter().copied());
        hurts.extend(later.hurts.iter().copied());
        messages.extend(later.messages.iter().cloned());
        hud_calls.extend(later.hud_calls.iter().cloned());
        let mut map_commands = std::mem::take(&mut self.map_commands);
        map_commands.extend(later.map_commands.iter().cloned());
        *self = Self {
            map_commands,
            dt,
            hurts,
            messages,
            hud_calls,
            gui_calls,
            keys,
            pad_keys,
            buttons,
            dialog_keys,
            pause_captured,
            pause_pad,
            clicks,
            ..later
        };
    }
}

/// The weapon her seat in a vehicle fires, as the gun box shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct SeatGun {
    pub template: u32,
    /// Its template's name, whose `LocalizedName` the box shows.
    pub name: String,
    /// Its `WeaponUI`: `None` where its template has none.
    pub ui: Option<m2_engine::weapons::GunUi>,
    /// The rounds the box counts.
    pub left: u32,
    /// Its lock cone, degrees, if it homes.
    pub cone: Option<f32>,
}

/// The weapon vehicle `v`'s armed seat `seat` fires with the switch at
/// `switch`. `None`: a tank's cannon (which the HUD shows from
/// [`HudState::cannon`]), or a seat that fires nothing.
///
/// From the 360 code: in a seat the HUD takes the seat's weapon for the
/// drawn one, whatever it fires (`EvGuiWeaponEquipped_Test` 0x8234F338,
/// `Inventory_GetVehicleWeapon` 0x8228EAE8), and counts its clip and those
/// of the weapons linked to it (0x8234D030): every pod's clip, counted
/// down as she fires.
fn seat_gun(v: &crate::scene::ParkedVehicle, seat: usize, switch: usize) -> Option<SeatGun> {
    let (w, left) = if seat == 0 && switch == 1 && v.spec.cannon() {
        v.machine_gun()?
    } else {
        let m = v.seat_mount(seat, switch)?;
        let full = || m2_engine::weapons::AiClip::size(m);
        (&m.weapon, v.coupled_rounds(m).unwrap_or_else(full))
    };
    Some(SeatGun {
        template: w.template,
        name: w.name.clone(),
        ui: w.ui,
        left,
        cone: None,
    })
}

/// The weapon of the emplaced gun she mans, with every round it has left
/// (the port keeps its clips together).
fn manned_gun(m: &crate::combat::Manned) -> SeatGun {
    SeatGun {
        template: m.weapon.template,
        name: m.weapon.name.clone(),
        ui: m.weapon.ui,
        left: m.rounds,
        cone: None,
    }
}

/// The bearing of `from` seen from `at`, as `GuiPlayerReceiveDamage`
/// takes it: degrees that, added to the camera's heading
/// ([`HudState::heading`]), give how far clockwise on screen from straight
/// ahead the hit arc points (`MrxGuiHudDamageIndicator` turns the arc to
/// direction + heading each frame; its art points up unturned). With
/// headings growing as the camera turns left, the bearing grows the other
/// way: 0 towards +z, 90 towards -x. 0 when either is unknown.
fn direction(at: Option<Vec3>, from: Option<Vec3>) -> f32 {
    let (Some(at), Some(from)) = (at, from) else {
        return 0.0;
    };
    let d = from - at;
    if d.x.abs() + d.z.abs() < 1e-3 {
        return 0.0;
    }
    // Heading grows turning left: forward is (sin h, 0, cos h).
    (-d.x.atan2(d.z)).to_degrees().rem_euclid(360.0)
}

/// What the vehicle box shows for a vehicle label: its name (where none
/// of its templates' shown names is found, [`HudState::vehicle_names`]),
/// and its faction as the game's guid for it (`SetVehicleName(name,
/// faction)` picks the faction's icon; none shows the PMC's). Labels
/// start with the faction (`"vz_veh_truck_m151"` is the VZ's `"truck
/// m151"`).
fn vehicle_name(label: &str) -> (String, Option<u32>) {
    let (faction, name) = label.split_once("_veh_").unwrap_or(("", label));
    // `MrxGuiHudVehicleDisguise.Init`'s faction guids.
    let guid = match faction {
        "al" => Some(0xbbc3_4ef4),
        "ch" => Some(0x4135_9cce),
        "oc" => Some(0xe947_b797),
        "gr" => Some(0xb10d_73ce),
        "pr" => Some(0xc182_15fe),
        "pmc" => Some(0x30e4_a26f),
        "civ" => Some(0xdcc8_b14d),
        "vz" => Some(0xb442_0059),
        _ => None,
    };
    (name.replace('_', " "), guid)
}

/// The faction the vehicle box is told: the one the scripts give the vehicle
/// she rides, as the 360 passes the vehicle's own (0x82350678). A label need
/// not name one (the Puma's was told as none, playtest 2026-12-24), so the
/// label's is only for where the scripts give none.
fn vehicle_flag(s: &HudState) -> Option<u32> {
    let label = s.vehicle.as_deref()?;
    s.vehicle_faction.or_else(|| vehicle_name(label).1)
}

/// A faction's guid as its template's name, for the log.
fn flag_name(guid: Option<u32>) -> String {
    guid.map_or("none".to_owned(), |g| {
        m2_game::api::FACTIONS
            .into_iter()
            .find(|n| name_hash(n) == g)
            .map_or_else(|| format!("{g:#x}"), str::to_owned)
    })
}

/// The factions' flag pictures in `items`, for the log: each with the
/// widget it is in, by id and name, and whether it is that widget's own
/// picture or stands in its text. One seen through (alpha 0) says so.
fn flags_drawn(items: &[&DrawItem], names: &BTreeMap<u32, String>) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for item in items {
        let (widget, pictures, how, alpha) = match item {
            DrawItem::Quad {
                widget,
                texture,
                colour,
                ..
            } => (*widget, vec![texture_hash(texture)], "picture", colour[3]),
            DrawItem::Text {
                widget,
                spans,
                colour,
                ..
            } => {
                let icons = spans.iter().filter_map(|s| s.icon.as_deref());
                (
                    *widget,
                    icons.map(texture_hash).collect(),
                    "text",
                    colour[3],
                )
            }
            _ => continue,
        };
        let name = names.get(&widget).map_or("", String::as_str);
        let seen = if alpha > 0.0 { "" } else { ", alpha 0" };
        for hash in pictures {
            if let Some(flag) = crate::binoculars::marker_texture(hash) {
                out.push((hash, format!("{flag} ({how} of {widget} {name:?}{seen})")));
            }
        }
    }
    out
}

/// A textured (or, without texture, plain) quad in points: corners
/// clockwise from the top left, their UVs, and a colour (RGBA 0..=1) that
/// multiplies the texture.
#[derive(Clone, Debug, PartialEq)]
pub struct Prim {
    pub texture: Option<u32>,
    pub corners: [[f32; 2]; 4],
    pub uv: [[f32; 2]; 4],
    pub colour: [f32; 4],
    /// Multiplies what is under it (Flash's multiply blend mode).
    pub multiply: bool,
    /// Its texture is clamped at the edges (Flash gradients), not tiled.
    pub clamp: bool,
}

/// RGBA8 pixels.
struct Image {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Whether a HUD log line tells of a mission fanfare call that failed
/// (`hud call Fanfare.Create: ...`, as the HUD thread logs its calls).
fn fanfare_failed(line: &str) -> bool {
    line.strip_prefix("hud call Fanfare.")
        .is_some_and(|rest| rest.contains(": "))
}

/// Whether a HUD log line tells of its Lua state out of stack (mlua's
/// "out of Lua stack"), after which every call into its scripts fails. A
/// script's own error, even a runaway one ("stack overflow"), unwinds and
/// leaves the state as it was.
fn broken_lua(line: &str) -> bool {
    line.contains("out of Lua stack")
}

/// A widget texture's name hash: `#` and eight hex digits name a texture
/// by its hash itself, as the gun box's and the reticle's are (the guns'
/// `WeaponUI` records name them by hash only); any other, its name's.
fn texture_hash(name: &str) -> u32 {
    name.strip_prefix('#')
        .filter(|h| h.len() == 8)
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .unwrap_or_else(|| name_hash(name))
}

/// A texture named by its hash, for [`texture_hash`].
fn by_hash(hash: u32) -> String {
    format!("#{hash:08x}")
}

/// Whether a movie's `fscommand` plays or stops an interface sound.
fn is_sound_command(command: &str) -> bool {
    matches!(command, "Sound.Play" | "Sound.Loop" | "Sound.Stop")
}

/// What the thread sends back.
enum Output {
    Frame {
        prims: Vec<Prim>,
        /// How many of them come before the Flash movies' first
        /// ([`GameHud::paint`]).
        under_flash: usize,
        images: Vec<(u32, Option<Image>)>,
        log: Vec<String>,
        /// The mission calls whose callbacks the HUD called.
        callbacks: Vec<u64>,
        /// Callbacks the HUD called with what it passed (the shop's
        /// purchases: item and count).
        callback_args: Vec<(u64, Vec<CallArg>)>,
        /// The scripts' posts for the contracts ([`HUD_POSTS`]).
        posts: Vec<Post>,
        /// The mission's dialog boxes closed, each with the option picked.
        choices: Vec<(u64, i64)>,
        /// The front end's news (nothing for the HUD).
        shell: Box<ShellNews>,
        /// The pause menu's (nothing for the front end).
        pause: Box<PauseOut>,
    },
    Failed(String),
}

/// A plain value a HUD callback passed back to the mission.
#[derive(Clone, Debug, PartialEq)]
pub enum CallArg {
    Num(f64),
    Str(String),
    Bool(bool),
}

impl CallArg {
    /// As a Lua literal, for the mission's script.
    pub fn lua(&self) -> String {
        match self {
            CallArg::Num(n) => format!("{n}"),
            CallArg::Str(s) => format!("{s:?}"),
            CallArg::Bool(b) => format!("{b}"),
        }
    }
}

/// What the pause menu ([`crate::pause`]) asks of play, and whether the
/// game's own is there to open; and whether the shop's store screen is up
/// (it has the controls).
#[derive(Clone, Debug, Default, PartialEq)]
struct PauseOut {
    /// The PDA map's blips as the engine's step has them
    /// ([`crate::pda_map`]), for `--pda-check`.
    pda: crate::pda_map::Marks,
    news: crate::pause::News,
    available: bool,
    store: bool,
    fanfare: bool,
    /// The PDA's script has it open and asked for the state `PDA`
    /// ([`gui_runtime::Screen::pda_state`]).
    pda_open: bool,
}

/// What the front end ([`GameHud::start_shell`]) asks of the game.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShellNews {
    /// The backdrop movie its movie widget plays (`shell_mainmenu_jennifer`)
    /// and the widget's box, screen points.
    pub movie: Option<(String, [f32; 4])>,
    /// How many of the prims come before the movie widget in the draw
    /// order, and so go under its picture ([`GameHud::paint_under`]).
    pub under: usize,
    /// A new game was started, as this character (`MrxGuiShellBootstrap.
    /// GetSelectedCharacter`: `Chris`, `Jen` or `mattias`).
    pub new_game: Option<String>,
    /// What its menus asked of the game: settings kept, a save to load
    /// or delete, leaving ([`crate::shell::Native::take_news`]).
    pub news: crate::pause::News,
    /// The press-start screen is behind ([`crate::shell::Native::started`]).
    pub started: bool,
    /// Its scripts are in the `attract` game state (asked for after a
    /// minute at the main menu with nothing pressed): their menus are
    /// hidden while the game plays the attract video
    /// ([`crate::shell::ATTRACT_MOVIE`]) over everything, then
    /// [`HudState::shell_wake`] takes them back.
    pub attract: bool,
}

/// What a [`GameHud`] thread runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// The HUD, from `vz.wad`.
    Hud,
    /// The front end's menus, from `shell.wad`.
    Shell,
}

enum Status {
    Loading,
    Ready,
    Failed,
}

/// The game's HUD, on the main thread: sends the play's state and paints
/// what comes back.
pub struct GameHud {
    tx: Sender<HudState>,
    rx: Receiver<Output>,
    status: Status,
    prims: Vec<Prim>,
    under_flash: usize,
    /// Decoded and waiting for an egui context to upload them.
    pending: Vec<(u32, Option<Image>)>,
    /// Textures by asset hash (`None`: missing in the archive).
    textures: HashMap<u32, Option<TextureHandle>>,
    /// Their pixels, for the triangles drawn multiplying
    /// ([`crate::multiply`]).
    pixels: HashMap<u32, Arc<crate::multiply::Pixels>>,
    /// Leave out solid prims over most of the screen (fades): for
    /// pictures with and without them (`M2_PAINT_AB`).
    pub skip_covers: bool,
    /// The last objective message seen, to tell new ones.
    last_message: Option<ObjectiveMessage>,
    /// The last of the mission's HUD calls passed on.
    last_call: u64,
    /// The time of the last frame (egui's input time).
    last_time: Option<f64>,
    /// Mission calls whose callbacks the HUD has called, to hand back.
    callbacks: Vec<u64>,
    /// Callbacks called with what the HUD passed, to hand back.
    callback_args: Vec<(u64, Vec<CallArg>)>,
    /// The Flash movies its widgets started, by widget, as the thread
    /// logged them ([`GameHud::flash_movies`]).
    movies: Vec<(u32, String)>,
    /// The scripts' posts for the contracts ([`HUD_POSTS`]), to hand back.
    posts: Vec<Post>,
    /// The mission's dialog boxes closed and the options picked, to hand
    /// back.
    choices: Vec<(u64, i64)>,
    /// A mission fanfare call (`Hud.Fanfare`) failed in the HUD's scripts:
    /// it can't show, nor its Enter close it.
    dropped_fanfare: bool,
    /// The front end's latest news (see [`GameHud::start_shell`]).
    shell: ShellNews,
    /// What the game's pause menu asked of play, not yet taken, and
    /// whether the HUD's scripts have it ([`crate::pause`]).
    pause_news: crate::pause::News,
    pda: crate::pda_map::Marks,
    pause_available: bool,
    /// The shop's store screen is up, as last drawn.
    store_up: bool,
    fanfare_up: bool,
    /// As the last frame had it ([`Self::pda_open`]).
    pda_open: bool,
    log: Option<BufWriter<File>>,
}

impl std::fmt::Debug for GameHud {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GameHud")
            .field("prims", &self.prims.len())
            .field("textures", &self.textures.len())
            .finish_non_exhaustive()
    }
}

/// Covers the whole screen with `colour` (RGBA, 0 to 1).
pub fn paint_cover(painter: &egui::Painter, colour: [f32; 4]) {
    let [r, g, b, a] = colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
    let colour = Color32::from_rgba_unmultiplied(r, g, b, a);
    painter.rect_filled(painter.clip_rect(), 0.0, colour);
}

impl GameHud {
    /// Starts the HUD's scripts reading `install` in the background, their
    /// player `hero` whole at `max` health (play's, as the game starts;
    /// a later pick comes with [`HudState::hero`]).
    pub fn start(install: &Install, hero: Hero, max: f32) -> Self {
        Self::start_mode(install, Mode::Hud, Some((hero, max)), "m2-alpha-hud.log")
    }

    /// Starts the front end instead: the shell's own scripts and Flash
    /// menus (`MrxGuiShell` and `shell.gfx`), as the game opens them after
    /// its boot movies, drawn like the HUD. What they ask of the game
    /// comes back as [`ShellNews`].
    pub fn start_shell(install: &Install) -> Self {
        Self::start_mode(install, Mode::Shell, None, "m2-alpha-shell.log")
    }

    fn start_mode(install: &Install, mode: Mode, hero: Option<(Hero, f32)>, log: &str) -> Self {
        let (tx, thread_rx) = channel();
        let (thread_tx, rx) = channel();
        let data = install.data.clone();
        std::thread::Builder::new()
            .name(
                if mode == Mode::Shell {
                    "front end"
                } else {
                    "game hud"
                }
                .into(),
            )
            .spawn(move || run(&data, mode, hero, thread_rx, thread_tx))
            .expect("could not start the HUD thread");
        let path = Config::file_beside(log);
        let log = File::create(&path).ok().map(BufWriter::new);
        Self::with(tx, rx, log)
    }

    /// The HUD of the thread that hears `tx` and is heard by `rx`.
    fn with(tx: Sender<HudState>, rx: Receiver<Output>, log: Option<BufWriter<File>>) -> Self {
        Self {
            tx,
            rx,
            status: Status::Loading,
            callbacks: Vec::new(),
            callback_args: Vec::new(),
            movies: Vec::new(),
            posts: Vec::new(),
            choices: Vec::new(),
            dropped_fanfare: false,
            prims: Vec::new(),
            under_flash: 0,
            pending: Vec::new(),
            textures: HashMap::new(),
            pixels: HashMap::new(),
            skip_covers: false,
            last_message: None,
            last_call: 0,
            last_time: None,
            shell: ShellNews::default(),
            pause_news: crate::pause::News::default(),
            pda: crate::pda_map::Marks::default(),
            pause_available: false,
            store_up: false,
            fanfare_up: false,
            pda_open: false,
            log,
        }
    }

    /// The game's own pause menu can open: its scripts run and have its
    /// layout ([`HudState::pause`]).
    pub fn pause_available(&self) -> bool {
        self.ready() && self.pause_available
    }

    /// The shop's store screen is up: it has the controls (the pad's keys
    /// go to it, [`HudState::pad_keys`]).
    pub fn store_up(&self) -> bool {
        self.ready() && self.store_up
    }

    /// The PDA map's blips, as last drawn (for `--pda-check`).
    pub fn pda_marks(&self) -> &crate::pda_map::Marks {
        &self.pda
    }

    /// How many pieces the HUD last drew with texture `name` (for
    /// `--pda-check`).
    pub fn drawn_with(&self, name: &str) -> usize {
        let hash = texture_hash(name);
        self.prims
            .iter()
            .filter(|p| p.texture == Some(hash))
            .count()
    }

    /// Every picture the HUD last drew, by hash (for
    /// `--mounted-gun-check`, which looks for the guns' reticles).
    pub fn pictures_drawn(&self) -> HashSet<u32> {
        self.prims.iter().filter_map(|p| p.texture).collect()
    }

    /// How many pieces of her GPS route the minimap last drew (for
    /// `--gps-check`).
    pub fn route_drawn(&self) -> usize {
        self.route_pieces().len()
    }

    /// The pieces of her GPS route the minimap last drew, from her end:
    /// all drawn with the path texture but the roads (for
    /// `--gps-route-check`).
    pub fn route_pieces(&self) -> Vec<Prim> {
        let road = minimap::ROAD.map(|v| f32::from(v) / 255.0);
        let path = Some(name_hash(PATH_TEXTURE));
        self.prims
            .iter()
            .filter(|p| p.texture == path && p.colour != road)
            .cloned()
            .collect()
    }

    /// Whether the PDA's script has it open, which stops play
    /// ([`Game::pda_pauses`]); none while the HUD's scripts don't run.
    pub fn pda_open(&self) -> Option<bool> {
        self.ready().then_some(self.pda_open)
    }

    /// A fanfare's panel is up (for `--fanfare-check`).
    pub fn fanfare_up(&self) -> bool {
        self.ready() && self.fanfare_up
    }

    /// How many pieces the HUD last drew (for `--fanfare-check`).
    pub fn drawn(&self) -> usize {
        self.prims.len()
    }

    /// What the game's pause menu asked of play since the last time.
    pub fn take_pause_news(&mut self) -> crate::pause::News {
        std::mem::take(&mut self.pause_news)
    }

    /// The front end's latest news.
    pub fn shell(&self) -> &ShellNews {
        &self.shell
    }

    /// The character a new game was started as in the front end, once.
    pub fn take_new_game(&mut self) -> Option<String> {
        self.shell.new_game.take()
    }

    /// What the front end's menus asked of the game since last taken.
    pub fn take_shell_news(&mut self) -> crate::pause::News {
        std::mem::take(&mut self.shell.news)
    }

    /// Logs to `path` instead of `m2-alpha-hud.log` (a second HUD in one
    /// run, kept apart from the first's).
    pub fn log_to(&mut self, path: &std::path::Path) {
        self.log = File::create(path).ok().map(BufWriter::new);
    }

    /// The scripts are running and have drawn.
    pub fn ready(&self) -> bool {
        matches!(self.status, Status::Ready)
    }

    /// The scripts could not start, or broke: the old HUD stands in.
    pub fn failed(&self) -> bool {
        matches!(self.status, Status::Failed)
    }

    /// A mission fanfare call failed in the HUD's scripts (the log says
    /// which): the contract's fanfare isn't up for Enter to close.
    pub fn dropped_fanfare(&self) -> bool {
        self.dropped_fanfare
    }

    /// Seconds since the last frame, from egui's input `time`.
    pub fn frame_time(&mut self, time: Option<f64>) -> f64 {
        let dt = match (time, self.last_time) {
            (Some(now), Some(then)) => (now - then).clamp(0.0, MAX_STEP),
            _ => 0.0,
        };
        self.last_time = time.or(self.last_time);
        dt
    }

    /// An objective message for the message buffer, if new.
    pub fn message(&mut self, message: Option<&ObjectiveMessage>) -> Option<ObjectiveMessage> {
        if message == self.last_message.as_ref() {
            return None;
        }
        self.last_message = message.cloned();
        message.cloned()
    }

    /// The Flash movies the scripts' widgets play now: widget and movie
    /// (`store`, `topbar`), for the test runs' pictures.
    pub fn flash_movies(&self) -> Vec<(u32, String)> {
        self.movies.clone()
    }

    /// The mission calls whose callbacks the HUD called with arguments of
    /// its own (the shop's purchases: the item and how many) since the
    /// last time, with them: the mission runs its own with them.
    pub fn take_callback_args(&mut self) -> Vec<(u64, Vec<CallArg>)> {
        std::mem::take(&mut self.callback_args)
    }

    /// The mission calls ([`HudCall::seq`]) whose callbacks the HUD has
    /// called (without arguments of its own) since the last time.
    pub fn take_callbacks(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.callbacks)
    }

    /// The posts the HUD's scripts made for the contracts ([`HUD_POSTS`])
    /// since the last call, oldest first.
    pub fn take_posts(&mut self) -> Vec<Post> {
        std::mem::take(&mut self.posts)
    }

    /// The mission's dialog boxes ([`HudCall::seq`]) the player closed on
    /// an option, each with the option, since the last call.
    pub fn take_choices(&mut self) -> Vec<(u64, i64)> {
        std::mem::take(&mut self.choices)
    }

    /// The number of the last mission HUD call passed on.
    pub fn last_call(&self) -> u64 {
        self.last_call
    }

    /// The mission's HUD calls in `calls` not passed on yet.
    pub fn hud_calls(&mut self, calls: &[HudCall]) -> Vec<HudCall> {
        let new: Vec<HudCall> = calls
            .iter()
            .filter(|c| c.seq > self.last_call)
            .cloned()
            .collect();
        if let Some(last) = new.iter().map(|c| c.seq).max() {
            self.last_call = last;
        }
        new
    }

    /// Sends this frame's state and takes in what the thread has drawn.
    pub fn update(&mut self, ctx: &egui::Context, state: HudState) {
        if self.failed() {
            return;
        }
        let _ = self.tx.send(state);
        loop {
            match self.rx.try_recv() {
                Ok(out) => self.take(out),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !self.failed() {
                        self.fail("the HUD thread stopped".into());
                    }
                    break;
                }
            }
        }
        self.upload(ctx);
    }

    /// Like [`update`](Self::update), but waits (up to `timeout`) for the
    /// thread to draw this state: for screenshots.
    pub fn update_and_wait(&mut self, ctx: &egui::Context, state: HudState, timeout: Duration) {
        if self.failed() {
            return;
        }
        let _ = self.tx.send(state);
        let until = Instant::now() + timeout;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(out) => {
                    let frame = matches!(out, Output::Frame { .. });
                    self.take(out);
                    if frame || self.failed() {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    self.fail("the HUD thread stopped".into());
                    break;
                }
            }
        }
        self.upload(ctx);
    }

    fn take(&mut self, out: Output) {
        match out {
            Output::Frame {
                prims,
                under_flash,
                images,
                log,
                callbacks,
                callback_args,
                posts,
                choices,
                shell,
                pause,
            } => {
                self.callbacks.extend(callbacks);
                self.callback_args.extend(callback_args);
                self.posts.extend(posts);
                self.choices.extend(choices);
                // The Flash movies started, from the thread's log
                // ("flash: widget 372 () plays store, ...").
                for line in &log {
                    if let Some(rest) = line.strip_prefix("flash: widget ")
                        && let Some((id, more)) = rest.split_once(' ')
                        && let Ok(id) = id.parse::<u32>()
                        && let Some((_, movie)) = more.split_once(") plays ")
                        && let Some(movie) = movie.split(',').next()
                    {
                        self.movies.retain(|(w, _)| *w != id);
                        self.movies.push((id, movie.to_owned()));
                    }
                }
                let (pause, shell) = (*pause, *shell);
                self.pda = pause.pda;
                self.pause_news.merge(pause.news);
                self.pause_available = pause.available;
                self.store_up = pause.store;
                self.fanfare_up = pause.fanfare;
                self.pda_open = pause.pda_open;
                // Handed over already (a frame queued before it in this
                // drain broke): a later frame does not take it back.
                if self.failed() {
                    self.write(log);
                    return;
                }
                let new_game = self.shell.new_game.take().or(shell.new_game);
                let mut news = std::mem::take(&mut self.shell.news);
                news.merge(shell.news);
                self.shell = ShellNews {
                    new_game,
                    news,
                    ..shell
                };
                self.dropped_fanfare |= log.iter().any(|l| fanfare_failed(l));
                let broken = log.iter().find(|l| broken_lua(l)).cloned();
                self.write(log);
                if let Some(line) = broken {
                    // Every call into its scripts fails from here on: the
                    // stand-in HUD shows the objectives, the support menu,
                    // the PDA and the satellite's view instead.
                    self.fail(format!(
                        "the HUD's scripts broke ({line}); the stand-in HUD takes over"
                    ));
                    return;
                }
                self.status = Status::Ready;
                self.prims = prims;
                self.under_flash = under_flash;
                self.pending.extend(images);
            }
            Output::Failed(why) => self.fail(why),
        }
    }

    fn fail(&mut self, why: String) {
        eprintln!("game HUD: {why}");
        self.write([why]);
        self.status = Status::Failed;
    }

    fn write(&mut self, lines: impl IntoIterator<Item = String>) {
        if let Some(log) = &mut self.log {
            for line in lines {
                let _ = writeln!(log, "{line}");
            }
            let _ = log.flush();
        }
    }

    fn upload(&mut self, ctx: &egui::Context) {
        static SAID: Every = Every::new(SAY_EVERY);
        if SAID.due() {
            let kept = self.pixels.values().map(|p| p.rgba.capacity() as u64);
            let waiting = self.pending.iter().filter_map(|(_, i)| i.as_ref());
            let waiting = waiting.map(|i| i.rgba.capacity() as u64);
            let held = vec![
                Held::new("pictures' pixels", self.pixels.len(), kept.sum()),
                Held::new("pictures to upload", self.pending.len(), waiting.sum()),
                Held::new("shapes drawn", self.prims.len(), memory::vec(&self.prims)),
            ];
            memory::publish("the HUD's pictures", held);
        }
        // Gradients' textures are clamped at their edges (the game's
        // Scaleform pads them), the rest tile.
        let clamped: HashSet<u32> = self
            .prims
            .iter()
            .filter(|p| p.clamp)
            .filter_map(|p| p.texture)
            .collect();
        for (hash, image) in self.pending.drain(..) {
            if let Some(i) = &image {
                self.pixels.insert(
                    hash,
                    Arc::new(crate::multiply::Pixels {
                        width: i.width,
                        height: i.height,
                        rgba: i.rgba.clone(),
                    }),
                );
            }
            let handle = image.map(|i| {
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [i.width as usize, i.height as usize],
                    &i.rgba,
                );
                // Tiled widgets repeat their texture.
                let options = if clamped.contains(&hash) {
                    TextureOptions::LINEAR
                } else {
                    TextureOptions::LINEAR_REPEAT
                };
                ctx.load_texture(format!("hud {hash:08x}"), image, options)
            });
            self.textures.insert(hash, handle);
        }
    }

    /// Paints the HUD as last drawn; solid prims (fills, fades) from
    /// egui's white texel. (As egui shapes, the PDA's thousands of small
    /// triangles smeared: their feathering assumes one winding.)
    pub fn paint(&self, painter: &egui::Painter) {
        self.paint_covered(painter, None);
    }

    /// [`Self::paint`] with `cover`, the scripts' colour over the whole
    /// screen, if any (the red at low health). From the 360 code: the
    /// widgets that are not Flash movies are drawn in the order they were
    /// put up, and the Flash ones after them all (0x82380E50, 0x82380868),
    /// so the cover, an image widget put up in play, goes over the HUD and
    /// under the movies (the pause menu, the PDA).
    pub fn paint_covered(&self, painter: &egui::Painter, cover: Option<[f32; 4]>) {
        let at = self.under_flash.min(self.prims.len());
        self.paint_prims(painter, &self.prims[..at]);
        if let Some(colour) = cover {
            paint_cover(painter, colour);
        }
        self.paint_prims(painter, &self.prims[at..]);
    }

    /// Paints the HUD's texture `name` over `rect` (screen points), tinted
    /// by `colour`, once the HUD has read it (the world's markers' icons:
    /// [`HudState::textures`]). False
    /// until then, or if the archive has no such texture.
    pub fn paint_texture(
        &self,
        painter: &egui::Painter,
        name: &str,
        rect: egui::Rect,
        colour: Color32,
    ) -> bool {
        self.paint_texture_hash(painter, texture_hash(name), rect, colour)
    }

    /// [`paint_texture`](Self::paint_texture) by the texture's name hash
    /// (one of [`HudState::textures`]).
    pub fn paint_texture_hash(
        &self,
        painter: &egui::Painter,
        hash: u32,
        rect: egui::Rect,
        colour: Color32,
    ) -> bool {
        let Some(Some(texture)) = self.textures.get(&hash) else {
            return false;
        };
        let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), rect, uv, colour);
        true
    }

    /// Paints what the shell draws under its movie widget (the widgets
    /// before it, such as the screen's black), for the movie's picture to
    /// go over; [`paint_over`](Self::paint_over) paints the rest.
    pub fn paint_under(&self, painter: &egui::Painter) {
        let at = self.shell.under.min(self.prims.len());
        self.paint_prims(painter, &self.prims[..at]);
    }

    /// Paints what the shell draws over its movie widget (its menus).
    pub fn paint_over(&self, painter: &egui::Painter) {
        let at = self.shell.under.min(self.prims.len());
        self.paint_prims(painter, &self.prims[at..]);
    }

    fn paint_prims(&self, painter: &egui::Painter, prims: &[Prim]) {
        let mut mesh = Mesh::default();
        // Multiplying triangles in a row with one texture, drawn together.
        let mut multiply: Option<(u64, Vec<crate::multiply::Vertex>)> = None;
        let clip = painter.clip_rect();
        let flush_multiply = |m: &mut Option<(u64, Vec<crate::multiply::Vertex>)>| {
            if let Some((key, vertices)) = m.take() {
                let pixels = match self.pixels.get(&(key as u32)) {
                    Some(p) if key <= u64::from(u32::MAX) => Arc::clone(p),
                    _ => Arc::new(crate::multiply::Pixels {
                        width: 1,
                        height: 1,
                        rgba: vec![255; 4],
                    }),
                };
                painter.add(egui_wgpu::Callback::new_paint_callback(
                    clip,
                    crate::multiply::Multiply::new((key, pixels), vertices),
                ));
            }
        };
        // `M2_NO_MULTIPLY`: leave the multiplying triangles out, to see
        // what they do.
        let no_multiply = std::env::var_os("M2_NO_MULTIPLY").is_some();
        for p in prims {
            if p.multiply {
                if no_multiply {
                    continue;
                }
                if p.texture.is_some_and(|h| !self.pixels.contains_key(&h)) {
                    continue;
                }
                // Solid fills multiply by a white texel.
                let key = p.texture.map_or(u64::MAX, u64::from);
                if multiply.as_ref().is_some_and(|(k, _)| *k != key) {
                    flush_multiply(&mut multiply);
                }
                if !mesh.is_empty() {
                    painter.add(std::mem::take(&mut mesh));
                }
                let (_, vertices) = multiply.get_or_insert_with(|| (key, Vec::new()));
                let ndc = |c: [f32; 2]| {
                    [
                        (c[0] - clip.min.x) / clip.width().max(1.0) * 2.0 - 1.0,
                        1.0 - (c[1] - clip.min.y) / clip.height().max(1.0) * 2.0,
                    ]
                };
                for i in [0, 1, 2, 0, 2, 3] {
                    vertices.push(crate::multiply::Vertex {
                        pos: ndc(p.corners[i]),
                        uv: if p.texture.is_some() {
                            p.uv[i]
                        } else {
                            [0.5; 2]
                        },
                        colour: p.colour.map(|c| c.clamp(0.0, 1.0)),
                    });
                }
                continue;
            }
            flush_multiply(&mut multiply);
            let texture = match p.texture {
                Some(hash) => match self.textures.get(&hash) {
                    Some(Some(t)) => t.id(),
                    // Missing, or not uploaded yet.
                    _ => continue,
                },
                None if self.skip_covers && covers(p, painter.clip_rect()) => continue,
                None => egui::TextureId::default(),
            };
            if mesh.texture_id != texture && !mesh.is_empty() {
                painter.add(std::mem::take(&mut mesh));
            }
            mesh.texture_id = texture;
            let [r, g, b, a] = p.colour.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
            let colour = Color32::from_rgba_unmultiplied(r, g, b, a);
            let base = mesh.vertices.len() as u32;
            for (c, uv) in p.corners.iter().zip(&p.uv) {
                let uv = match p.texture {
                    Some(_) => pos2(uv[0], uv[1]),
                    None => egui::epaint::WHITE_UV,
                };
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: pos2(c[0], c[1]),
                    uv,
                    color: colour,
                });
            }
            mesh.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
        }
        flush_multiply(&mut multiply);
        if !mesh.is_empty() {
            painter.add(mesh);
        }
    }
}

/// The contract under way in the PDA, once its widget is up: its details
/// as `MrxMissionFlow.AddPdaMissionDetails` gives them (what the
/// contract's `RefreshPdaDisplay` calls), then selected as the contract's
/// task does when it starts (script 2f0b1589, `Activated`).
const CONTRACT_IN_PDA: &str = r#"
-- The objectives as `Net.SendEvent_AddPDAMission` has them: { text id,
-- icon tag } each, which `BuildMissionDescription` lists under the
-- objectives header.
local objectives = ...
local flow = rawget(_G, "MrxMissionFlow")
if type(flow) == "table" and type(flow.AddPdaMissionDetails) == "function" then
    flow.AddPdaMissionDetails("VzaCon001", objectives)
end
local pda = rawget(_G, "Pda")
if type(pda) == "table" and type(pda.Map) == "table" then
    pda.Map:SetSelectedMission({ sName = "VzaCon001" })
    -- On a contract the PDA's tracking is fixed: `MrxPlayState.Set`
    -- (script bef35c31) tells it so for any state but free play.
    pda.Map:SetMissionChangeAllowed({ bAllow = false })
end
"#;

/// The PDA map's left stick (x right, y up, -1..=1), as the game hands
/// the map widget its `ControllerInput` event (`MrxGuiPda._HandleInput`,
/// script 97f9c4ee: in map mode it passes `LeftAnalogX`/`Y` to the map
/// movie's `leftAnalog`, which moves the map under its cursor). Inferred
/// from the alpha's renders: the movie moves the map's picture by the pair
/// as given, so the view's way across is the stick's reversed. Answers
/// whether the PDA's map took it. The right stick comes in the same
/// event (`RightAnalogX`/`Y`, which `_HandleInput` passes to the movie's
/// `rightAnalog`: the map's zoom), as given.
const PDA_STICK: &str = r#"
local x, y, rx, ry = ...
local module = rawget(_G, "MrxGuiPda")
if type(module) ~= "table" or type(module._HandleInput) ~= "function" then
    return false
end
-- The PDA's widget: the one whose CustomData holds the map's movie
-- (`oMapFlash`), found from the globals once.
local widget = rawget(_G, "__m2_pda_widget")
if widget == nil then
    local seen = {}
    local function find(t, depth)
        if depth > 6 or seen[t] then return nil end
        seen[t] = true
        local cd = rawget(t, "CustomData")
        if type(cd) == "table" and rawget(cd, "oMapFlash") ~= nil then
            return t
        end
        for _, v in pairs(t) do
            if type(v) == "table" then
                local w = find(v, depth + 1)
                if w then return w end
            end
        end
        return nil
    end
    widget = find(_G, 0)
    if widget == nil then return false end
    rawset(_G, "__m2_pda_widget", widget)
end
-- It opens on its map page; the page change that says so
-- (`_HandlePageChangeEvent`) comes only when the page is changed.
if widget.CustomData.bMapMode == nil then
    widget.CustomData.bMapMode = true
end
-- The movie moves the map's picture by the pair (right, down): up the
-- screen is north, and the view goes against x, so x is reversed.
module._HandleInput(widget, {
    LeftAnalogX = -x, LeftAnalogY = y, RightAnalogX = rx, RightAnalogY = ry,
})
return true
"#;

/// The keys that move the PDA's map, as Flash key codes, and the way
/// each pushes the stick (x right, y up): W A S D and the arrows.
/// Invented: the PC game's PDA moves its cursor with these (the owner's
/// play; the PC footage shows the cursor moving, not the keys).
const PDA_STICK_KEYS: [(i32, [f32; 2]); 8] = [
    (87, [0.0, 1.0]),
    (65, [-1.0, 0.0]),
    (83, [0.0, -1.0]),
    (68, [1.0, 0.0]),
    (38, [0.0, 1.0]),
    (37, [-1.0, 0.0]),
    (40, [0.0, -1.0]),
    (39, [1.0, 0.0]),
];

/// How much faster than the stick's own push the PDA's map moves under it.
/// Invented: the map crawled at the push as given (playtest on the phone).
const PDA_PAN: f32 = 2.5;

/// The stick the PDA's movement keys `held` (Flash key codes) push.
fn pda_stick(held: &HashSet<i32>) -> [f32; 2] {
    let mut stick = [0.0f32; 2];
    for (code, [x, y]) in PDA_STICK_KEYS {
        if held.contains(&code) {
            stick[0] += x;
            stick[1] += y;
        }
    }
    stick.map(|v| v.clamp(-1.0, 1.0))
}

/// Puts the contract in the PDA ([`CONTRACT_IN_PDA`]) with `objectives`.
fn contract_in_pda(lua: &Lua, objectives: &[(String, String)]) -> mlua::Result<()> {
    let list = lua.create_table()?;
    for (text, icon) in objectives {
        list.raw_push(lua.create_sequence_from([text.as_str(), icon.as_str()])?)?;
    }
    lua.load(CONTRACT_IN_PDA)
        .set_name("=m2-hud contract")
        .call(list)
}

/// What `MrxGuiPda.Open` checks, for the log: the PDA module's plain
/// values (and those of its tables one level down), MrxState's lock and
/// the control holder.
fn pda_probe(lua: &Lua) -> String {
    const PROBE: &str = r#"
        -- Lua's own: the scripts' `tostring` lists a table.
        local tostring = _tostring or tostring
        local out = {}
        local function scalars(prefix, t)
            for k, v in pairs(t) do
                local ty = type(v)
                if ty == "boolean" or ty == "number" or ty == "string" then
                    out[#out + 1] = prefix .. tostring(k) .. "=" .. tostring(v)
                end
            end
        end
        -- The PDA widget objects: those whose CustomData has bHaveFlash
        -- (Open's checks live there), found from the globals; each one's
        -- values, and its Open/Close print when called.
        local seen, found = {}, {}
        local function find(t, depth)
            if depth > 6 or seen[t] then return end
            seen[t] = true
            local cd = rawget(t, "CustomData")
            if type(cd) == "table" and rawget(cd, "bHaveFlash") ~= nil then
                found[#found + 1] = t
            end
            for _, v in pairs(t) do
                if type(v) == "table" then find(v, depth + 1) end
            end
        end
        find(_G, 0)
        out[#out + 1] = #found .. " PDA widgets"
        for i, w in ipairs(found) do
            local d = {}
            for k, v in pairs(w.CustomData) do
                local ty = type(v)
                if ty == "boolean" or ty == "number" then
                    d[#d + 1] = tostring(k) .. "=" .. tostring(v)
                end
            end
            table.sort(d)
            local n = 0
            if type(w.CustomData.tMissions) == "table" then
                for _ in pairs(w.CustomData.tMissions) do n = n + 1 end
            end
            d[#d + 1] = "tMissions=" .. n .. " sSelectedMission=" .. tostring(w.CustomData.sSelectedMission)
            local bd = rawget(w, "BasicData")
            if type(bd) == "table" then
                d[#d + 1] = "enabled=" .. tostring(bd.bEnabled) .. " owner=" .. tostring(bd.uOwnerGuid)
            end
            out[#out + 1] = "[" .. i .. " " .. tostring(w) .. ": " .. table.concat(d, " ") .. "]"
            if not rawget(w, "__m2_wrapped") then
                rawset(w, "__m2_wrapped", true)
                local tag = tostring(w)
                for _, name in ipairs({"Open", "Close"}) do
                    local f = w[name]
                    if type(f) == "function" then
                        w[name] = function(self, ...)
                            print("PDA " .. name .. " called on " .. tag)
                            return f(self, ...)
                        end
                    end
                end
            end
        end
        local st = rawget(_G, "MrxState")
        if type(st) == "table" and type(st.IsLocked) == "function" then
            local ok, v = pcall(st.IsLocked)
            out[#out + 1] = "MrxState.IsLocked=" .. tostring(ok and v)
        end
        local dlg = rawget(_G, "MrxGuiDialogBox")
        out[#out + 1] = "system dialog=" .. tostring(type(dlg) == "table" and rawget(dlg, "oSystemDialogBoxFlash"))
        local base = rawget(_G, "MrxGuiBase")
        if type(base) == "table" then
            for _, f in ipairs({"GetCurrentControlHolder", "GetControlHolder"}) do
                if type(base[f]) == "function" then
                    local ok, v = pcall(base[f])
                    out[#out + 1] = f .. "=" .. tostring(ok and v)
                end
            end
        end
        return table.concat(out, " ")
    "#;
    lua.load(PROBE)
        .eval::<String>()
        .unwrap_or_else(|e| format!("probe failed: {e}"))
}

/// HUD updates the PDA's script needs between its movie's load (and
/// each toggle) and the next toggle: its close's cooldown is 20.
const PDA_SETTLE: u32 = 30;

/// Whether a prim covers over half of `screen`.
fn covers(p: &Prim, screen: egui::Rect) -> bool {
    let xs = p.corners.map(|c| c[0]);
    let ys = p.corners.map(|c| c[1]);
    let w =
        xs.iter().cloned().fold(f32::MIN, f32::max) - xs.iter().cloned().fold(f32::MAX, f32::min);
    let h =
        ys.iter().cloned().fold(f32::MIN, f32::max) - ys.iter().cloned().fold(f32::MAX, f32::min);
    w * h > screen.area() / 2.0
}

/// The thread: reads the scripts, fonts and strings, starts the HUD (its
/// player `hero`), then draws each state sent until the sender goes.
fn run(
    data: &std::path::Path,
    mode: Mode,
    hero: Option<(Hero, f32)>,
    rx: Receiver<HudState>,
    tx: Sender<Output>,
) {
    let building = memory::Building::start();
    let mut hud = match Thread::start(data, mode, hero) {
        Ok(h) => h,
        Err(e) => {
            let _ = tx.send(Output::Failed(e));
            return;
        }
    };
    // Its movies, fonts and game data: less its archive readers and its
    // Lua, which the memory log has by themselves.
    let lua = |hud: &Thread| hud.mission.lua().used_memory() as u64;
    let thread = std::thread::current();
    let readers = memory::reader_bytes(thread.name().unwrap_or_default());
    let started = building.kept().saturating_sub(readers + lua(&hud));
    while let Ok(mut state) = rx.recv() {
        // Behind: fold everything waiting into one step.
        while let Ok(later) = rx.try_recv() {
            state.merge(later);
        }
        static SAID: Every = Every::new(SAY_EVERY);
        if SAID.due() {
            let mut held = hud.mission.world().borrow().memory();
            held.push(Held::new("Lua", 1, lua(&hud)));
            held.push(Held::new("movies, fonts and data as read", 1, started));
            memory::publish("the HUD's thread", held);
        }
        let out = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hud.frame(&state)))
        {
            Ok(out) => out,
            Err(e) => {
                let why = e
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                    .unwrap_or_default();
                let _ = tx.send(Output::Failed(format!("the HUD's frame panicked: {why}")));
                return;
            }
        };
        if tx.send(out).is_err() {
            break;
        }
    }
    // The events log's last word as the HUD stops.
    for line in gui_runtime::fired_summary() {
        eprintln!("hud events at end: {line}");
    }
}

/// What the HUD has been told, to fire only what changed.
#[derive(Default)]
struct Told {
    /// The context action's text last given to the script.
    context_action: Option<String>,
    /// The engine's own prompt last given to it.
    action: Option<(u32, String)>,
    /// The save icon was asked up ([`HudState::saving`]).
    saving: bool,
    /// `GuiHealthUpdate`'s values as last told.
    hp: Option<([f32; 2], bool)>,
    /// `GuiVehicleHealthUpdate`'s: the vehicle's health, and whether she
    /// rode it.
    vehicle_health: Option<([f32; 2], bool)>,
    /// `GuiReticleUpdate`'s seven values as last told (None for nil).
    reticle_values: Option<[Option<f32>; 7]>,
    /// Where the reticle stood as last logged ([`RETICLE_LOG_STEP`]).
    reticle_logged: Option<[f32; 2]>,
    /// The standing last told from a seat, for the log.
    seat_standing: Option<f32>,
    /// The gun in her hands, whether she holds the designator, and whether
    /// she drives a vehicle with a cannon.
    weapon: Option<(Weapon, bool, bool, bool)>,
    /// The weapon told of was a homing launcher ([`HudState::homing`]).
    homing_up: bool,
    /// The weapon told of was the laser designator, and the laser was
    /// told to be on ([`LASER_STATE`]).
    laser_up: bool,
    lasing: bool,
    /// The template of the gun in her rifle's place ([`HudState::gun`]).
    gun: Option<u32>,
    /// The template of the weapon her seat fires ([`HudState::seat_gun`]).
    seat_gun: Option<u32>,
    /// Her seat was told to have no weapon ([`HudState::seat_unarmed`]).
    seat_unarmed: bool,
    ammo: Option<[i64; 5]>,
    /// The icon the explosive box was told (`Some(None)`: the grenade's).
    explosive: Option<Option<u32>>,
    /// The support notice last shown ([`HudState::support_notice`]).
    support_notice: u32,
    /// The ammo-box requests passed on ([`HudState::ammo_shown`]).
    ammo_shown: u32,
    /// The all-counters requests passed on.
    counters_shown: u32,
    /// She used a seat's weapon ([`HudState::seated`]).
    seated: Option<bool>,
    /// The clearings of her GPS passed on ([`HudState::gps_clears`]).
    gps_clears: u32,
    /// The gun box's icon widgets as last logged ([`Thread::gun_box`]).
    gun_box: String,
    /// Her cash as last told, in whole dollars.
    cash: Option<i64>,
    /// Her cash, fuel and stock as last mirrored into `MrxPmc` ([`PMC_MIRROR`]).
    pmc: Option<Pmc>,
    /// The vehicle and its faction ([`vehicle_flag`]) as last told.
    vehicle: Option<(Option<String>, Option<u32>)>,
    vehicle_templates: Option<Vec<String>>,
    reticle: Option<Option<[f32; 2]>>,
    regions: Option<Vec<RadarRegion>>,
    /// The support item ready (how many, whether free), and the menu.
    support_item: Option<Option<(u32, bool)>>,
    menu: Option<bool>,
    /// The game's own support box is open.
    menu_box: bool,
    /// The satellite's view is open.
    satellite: bool,
    /// What the binocular screen was last told (None: down).
    binoculars: Option<binoculars::View>,
    /// The zoom and the handlers that answered when the meters were last
    /// logged.
    binoculars_logged: Option<(u8, usize)>,
    binocular_focus: Option<Option<binoculars::Focus>>,
    /// What the tutorial box says (None: never anything).
    tutorial: Option<Option<String>>,
    trespass: crate::mission::Trespass,
    disguise: Option<Option<(f32, bool)>>,
    /// The keys the texts' control words name ([`HudState::key_names`]).
    key_names: Option<Vec<(String, String)>>,
}

impl Told {
    /// She is `seated` in a vehicle or at an emplaced gun now: out of it,
    /// her gun and its rounds are to be told again (as for a change of gun).
    fn seat(&mut self, seated: bool) {
        if self.seated == Some(true) && !seated {
            self.weapon = None;
            self.ammo = None;
        }
        self.seated = Some(seated);
    }
}

/// How far (in -1..=1 screen units, across plus up) the aim point moves
/// before the reticle is moved.
const RETICLE_STEP: f32 = 0.002;

/// How far it moves (the same units) before the log says where it is.
const RETICLE_LOG_STEP: f32 = 0.5;

struct Thread {
    mission: Mission,
    /// The GPS destination the map's beacon set, and her route there.
    gps: Gps,
    /// The pieces of the route the minimap last drew, for the log.
    gps_drawn: std::cell::Cell<usize>,
    /// [`HudState::map_commands`], not yet taken.
    map_commands: Vec<(String, String)>,
    /// The hero its player was last made ([`HudState::hero`]).
    hero: Option<Hero>,
    assets: AssetSource<BufReader<File>>,
    /// The language archive: the HUD's localised textures (the fanfares'
    /// titles and borders are only there, as `<name>_english`).
    language: Option<AssetSource<BufReader<File>>>,
    /// The loading screens' archive ([`crate::loading::WAD`]): the save
    /// icon's skull is only there.
    loading: Option<AssetSource<BufReader<File>>>,
    fonts: BTreeMap<String, Font>,
    /// Fonts the text widgets name, looked for (read, or found missing).
    fonts_tried: HashSet<String>,
    /// Textures tried (sent, or found missing).
    tried: HashSet<u32>,
    told: Told,
    /// The fullscreen widgets last logged.
    fullscreen_seen: String,
    /// The solid quads over the screen last logged.
    covers_seen: String,
    /// The minimap disc's layers as last logged ([`minimap_stack`]).
    stack_seen: String,
    /// The faction flags drawn, as last logged ([`flags_drawn`]), and those
    /// whose texture could not be read.
    flags_seen: String,
    flags_unread: HashSet<u32>,
    /// The reticle's widgets were listed in the log.
    reticle_logged: bool,
    /// Whether its script showed the PDA last frame (its movie drawn).
    pda_shown: bool,
    /// Keys for the movies' `Key` listeners ([`HudState::keys`]).
    keys: Vec<(i32, bool)>,
    /// Whether the scripts were told the `Pause` game state was entered.
    pause: bool,
    /// The engine's side of the pause menu's movie, and the movie it
    /// set up (widget, restarts).
    pause_native: crate::pause::Native,
    pause_movie: Option<(u32, u32)>,
    /// Our Key Names row on the pause menu's Game options page.
    prompt_row: crate::prompt_row::PromptRow,
    /// The player's options as last told the HUD's scripts.
    options_told: Option<(bool, bool, bool, bool)>,
    /// The PDA's movement keys held ([`PDA_STICK_KEYS`]), and the stick
    /// they last pushed its map with.
    pda_held: HashSet<i32>,
    pda_stick: [f32; 4],
    /// The menu movie the left button was pressed on, until it hears the
    /// release.
    mouse_held: Option<&'static str>,
    /// HUD updates since the PDA's movie loaded (`None`: not yet), and
    /// since `TogglePDA` was last sent.
    pda_ready: Option<u32>,
    since_toggle: u32,
    /// Whether its script showed it, as last logged.
    pda_scripted: Option<bool>,
    pda_hid_logged: bool,
    /// Seconds of play the HUD has stepped, and when the events it fired
    /// are next written out ([`EVENTS_LOG_EVERY`]).
    hud_time: f64,
    events_due: f64,
    contract_in_pda: Option<Vec<(String, String)>>,
    /// The zones the radar's script holds, as last read.
    zones: Vec<Zone>,
    /// The island's roads, read with the radar's map.
    roads: Vec<Road>,
    /// The PDA's screens as triangles (see [`pda_triangles`]): not read yet,
    /// or read (None if they could not be).
    pda: Option<Option<PdaScreens>>,
    /// The archive's Flash movies and their fonts.
    movies: Rc<RefCell<Movies>>,
    /// The movies playing in the Flash widgets, by widget.
    flash: BTreeMap<u32, FlashMovie>,
    mode: Mode,
    /// The game state the front end is in (`Shell`), once entered.
    game_state: Option<String>,
    /// The front end's Flash widgets' state, as last logged.
    shell_seen: String,
    /// The engine's side of the front end's menu movie.
    native: crate::shell::Native,
    /// `fscommand`s no script heard, for the engine (the front end's).
    unheard: Vec<(String, String)>,
    /// The HUD's, with the widget whose movie said them.
    unheard_by: Vec<(u32, String, String)>,
    /// Seconds since `M2_SHELL_PROBE` (or `M2_HUD_PROBE`) last logged.
    probe_time: f64,
    /// How many natives the scripts called that aren't made, as last
    /// logged.
    unknown_seen: usize,
    /// What posing the timing wheel found, as last logged.
    wheel_seen: String,
}

/// The language archive beside `vz.wad` (English only for now).
const LANGUAGE_WAD: &str = "English.wad";

impl Thread {
    fn start(
        data: &std::path::Path,
        mode: Mode,
        hero: Option<(Hero, f32)>,
    ) -> Result<Self, String> {
        let wad = data.join(match mode {
            Mode::Hud => "vz.wad",
            Mode::Shell => "shell.wad",
        });
        let open = || {
            File::open(&wad)
                .map(BufReader::new)
                .map_err(|e| format!("{}: {e}", wad.display()))
        };
        let game_data = WadArchive::open(open()?)
            .map_err(|e| e.to_string())
            .and_then(|mut w| GameData::read(&mut w).map_err(|e| e.to_string()))?;
        let mut assets = AssetSource::new(open()?).map_err(|e| e.to_string())?;
        let beside = |wad: &str| {
            File::open(data.join(wad))
                .ok()
                .and_then(|f| AssetSource::new(BufReader::new(f)).ok())
        };
        let language = beside(LANGUAGE_WAD);
        let loading = beside(crate::loading::WAD);
        let movies = Movies {
            assets: AssetSource::new(open()?).map_err(|e| e.to_string())?,
            libraries: HashMap::new(),
            fonts: None,
        };
        let mut fonts = BTreeMap::new();
        for name in FONTS {
            match assets
                .asset(name_hash(name), FONT_TYPE)
                .map_err(|e| e.to_string())
                .and_then(|a| Font::parse(&a).map_err(|e| e.to_string()))
            {
                Ok(f) => {
                    fonts.insert(name.to_owned(), f);
                }
                Err(e) => eprintln!("game HUD: font {name}: {e}"),
            }
        }
        let strings = game_data.strings.clone();
        // Its player is play's hero from the start, for the modules' `Init`
        // and `CreateGui` to see; a later pick renames her
        // ([`HudState::hero`]). The front end's world keeps "Mattias".
        let name = hero.map_or("Mattias", |(h, _)| h.name());
        let mut mission = Mission::new(game_data, name, [0.0; 3]).map_err(|e| e.to_string())?;
        if let Some((h, max)) = hero {
            crate::mission::set_hero(&mut mission, h, max, "game HUD");
        }
        let screen = gui_runtime::screen(mission.lua()).ok_or("no GUI runtime")?;
        {
            let mut s = screen.borrow_mut();
            s.set_strings(strings);
            for (name, f) in &fonts {
                s.set_font(name, f.clone());
            }
        }
        if mode == Mode::Shell {
            crate::shell::open(&mut mission)?;
            return Ok(Self::new(
                mission,
                assets,
                [language, loading],
                fonts,
                movies,
                mode,
            ));
        }
        // What `MrxGuiPda` posts for the contracts to hear ([`HUD_POSTS`]).
        mission.relay_posts(HUD_POSTS);
        // Her guns, for the gun box to name.
        {
            let mut world = mission.world().borrow_mut();
            for (guid, name) in [
                (RIFLE_GUID, RIFLE_NAME),
                (RPG_GUID, RPG_NAME),
                (LAUNCHER_GUID, LAUNCHER_NAME),
                (DESIGNATOR_GUID, support::Kind::SatelliteBomb.designator()),
                (CANNON_GUID, ""),
                (VEHICLE_GUID, ""),
            ] {
                world.insert(guid, Object::new(name, [0.0; 3]));
            }
        }
        // As the player-character module does; her guid is userdata, or
        // the scripts never own the widgets and no event reaches them.
        // The HUD's own scripts look her up as the local player too
        // (`CommenceFanfare` hides the HUD through `GetHudState` and
        // `ToggleHud` of `Player.GetLocalPlayer()`), so here that answers
        // the same userdata, not m2's number. The game has the dialog box
        // module loaded at boot; unloaded, its `oSystemDialogBoxFlash` is a
        // stub, and `MrxGuiPda.Open` takes that for a system dialog up.
        // Her cash is the scripts', as `PlayerCashChanged` tells the HUD (the PDA's
        // stats page formats `Player.GetCash()`). She is the only player
        // (`UpdateAllPlayerMarkers` puts each on the PDA's map).
        mission
            .run(
                "local me = Sys.StringToGuid(\"0x1\")
                 for _, f in ipairs({\"GetLocalPlayer\", \"GetPrimaryPlayer\"}) do
                     rawset(Player, f, function() return me end)
                 end
                 rawset(Player, \"GetCash\", function() return __m2_cash or 0 end)
                 rawset(Player, \"GetAllPlayers\", function() return { me } end)
                 import(\"MrxGuiDialogBox\")
                 MrxGuiManager.CreateGui(me)",
                "create gui",
            )
            .map_err(|e| e.to_string())?;
        mission
            .run(VIEW_POINT, "m2-hud view point")
            .map_err(|e| e.to_string())?;
        mission
            .run(LTI_LIBRARY, "m2-hud pc library")
            .map_err(|e| e.to_string())?;
        // What the game finishes while it loads, before play: the
        // movies' load callbacks (the PDA's closes it, `_FinishLoadAndClose`;
        // left open, the support menu won't open over it).
        gui_runtime::tick(mission.lua(), 0.0);
        let mut thread = Self::new(mission, assets, [language, loading], fonts, movies, mode);
        thread.hero = hero.map(|(h, _)| h);
        Ok(thread)
    }

    fn new(
        mission: Mission,
        assets: AssetSource<BufReader<File>>,
        [language, loading]: [Option<AssetSource<BufReader<File>>>; 2],
        fonts: BTreeMap<String, Font>,
        movies: Movies,
        mode: Mode,
    ) -> Self {
        Self {
            mission,
            gps: Gps::default(),
            gps_drawn: std::cell::Cell::new(0),
            map_commands: Vec::new(),
            hero: None,
            assets,
            language,
            loading,
            fonts,
            fonts_tried: HashSet::new(),
            tried: HashSet::new(),
            told: Told::default(),
            fullscreen_seen: String::new(),
            covers_seen: String::new(),
            stack_seen: String::new(),
            flags_seen: String::new(),
            flags_unread: HashSet::new(),
            reticle_logged: false,
            pda_shown: false,
            keys: Vec::new(),
            pause: false,
            pause_native: crate::pause::Native::default(),
            prompt_row: crate::prompt_row::PromptRow::default(),
            pause_movie: None,
            options_told: None,
            pda_held: HashSet::new(),
            pda_stick: [0.0; 4],
            mouse_held: None,
            pda_ready: None,
            since_toggle: u32::MAX,
            pda_scripted: None,
            pda_hid_logged: false,
            hud_time: 0.0,
            events_due: EVENTS_LOG_EVERY,
            contract_in_pda: None,
            zones: Vec::new(),
            roads: Vec::new(),
            pda: None,
            movies: Rc::new(RefCell::new(movies)),
            flash: BTreeMap::new(),
            mode,
            game_state: None,
            shell_seen: String::new(),
            native: crate::shell::Native::default(),
            unheard: Vec::new(),
            unheard_by: Vec::new(),
            probe_time: 0.0,
            unknown_seen: 0,
            wheel_seen: String::new(),
        }
    }

    fn frame(&mut self, state: &HudState) -> Output {
        if self.mode == Mode::Shell {
            return self.shell_frame(state);
        }
        // Who she is, as play says: picked in the front end after this
        // thread started, or changed from the pause menu.
        if let Some((hero, max)) = state.hero
            && self.hero != Some(hero)
        {
            self.hero = Some(hero);
            crate::mission::set_hero(&mut self.mission, hero, max, "game HUD");
        }
        let mut log = Vec::new();
        if let Err(e) = self.feed(state) {
            log.push(format!("event: {e}"));
        }
        self.pass_calls(state, &mut log);
        for b in &state.buttons {
            self.mission.press_button(b);
        }
        // The PDA button: the engine's `TogglePDA` GUI event, which the PDA
        // layout's widget hands to `MrxGuiPda` (it opens the "topbar"
        // movie over a black backdrop and puts the HUD to sleep). Only
        // once its movie has loaded and the cooldown of the close that
        // follows (20 updates) has passed: before, a toggle closes it.
        if self.pda_ready.is_none() && self.flash.values().any(|m| m.swf.contains("topbar")) {
            self.pda_ready = Some(0);
        }
        if state.dt > 0.0 {
            if let Some(n) = &mut self.pda_ready {
                *n = n.saturating_add(1);
            }
            self.since_toggle = self.since_toggle.saturating_add(1);
        }
        if state.support.pda != self.pda_shown
            && self.pda_ready.is_some_and(|n| n >= PDA_SETTLE)
            && self.since_toggle >= PDA_SETTLE
        {
            self.since_toggle = 0;
            // The contract goes in (again when its objectives changed) as
            // the PDA opens.
            if state.support.pda && self.contract_in_pda.as_ref() != Some(&state.pda_objectives) {
                self.contract_in_pda = Some(state.pda_objectives.clone());
                if let Err(e) = contract_in_pda(self.mission.lua(), &state.pda_objectives) {
                    log.push(format!("contract in the PDA: {e}"));
                }
            }
            log.push(format!("PDA state: {}", pda_probe(self.mission.lua())));
            // Which Lua functions the event runs, for the log.
            let lua = self.mission.lua();
            let _ = lua
                .load(
                    r#"__m2_calls = {}
                    if debug and debug.sethook then
                        debug.sethook(function(kind, line)
                            local n = #__m2_calls
                            if n >= 80 then return end
                            local i = debug.getinfo(2, "nS")
                            if kind == "line" then
                                if i and i.short_src == "MrxGuiPda" then
                                    __m2_calls[n + 1] = "L" .. tostring(line)
                                end
                            elseif i and i.what ~= "C" then
                                __m2_calls[n + 1] = tostring(i.name) .. "@" .. tostring(i.short_src)
                                    .. ":" .. tostring(i.linedefined)
                            end
                        end, "cl")
                    else
                        __m2_calls[1] = "no debug.sethook"
                    end"#,
                )
                .exec();
            let fired = gui_runtime::fire(lua, "TogglePDA", ());
            let calls: String = lua
                .load(
                    r#"if debug and debug.sethook then debug.sethook() end
                    local tostring = _tostring or tostring
                    local pda = rawget(_G, "MrxGuiPda")
                    local env = type(pda) == "table" and type(pda.Open) == "function"
                        and getfenv(pda.Open)
                    if type(env) == "table" then
                        local d = rawget(env, "MrxGuiDialogBox")
                        __m2_calls[#__m2_calls + 1] = "| env dialog raw=" .. tostring(d)
                            .. " read=" .. tostring(env.MrxGuiDialogBox)
                            .. " global=" .. tostring(rawget(_G, "MrxGuiDialogBox"))
                            .. " flash=" .. tostring(env.MrxGuiDialogBox
                                and env.MrxGuiDialogBox.oSystemDialogBoxFlash)
                    end
                    return table.concat(__m2_calls or {}, " ")"#,
                )
                .eval()
                .unwrap_or_default();
            log.push(format!("TogglePDA ran: {calls}"));
            match fired {
                Ok(n) => log.push(format!(
                    "TogglePDA (want {}): {n} handlers",
                    state.support.pda
                )),
                Err(e) => log.push(format!("TogglePDA: {e}")),
            }
        }
        if state.pause != self.pause {
            self.pause = state.pause;
            let phase = if state.pause { "Enter" } else { "Exit" };
            // From the 360 code: the states bus's `pause` with `enter` or
            // `exit` fires `GuiPauseStateChange` (0x8234ECD0: true on
            // enter), and the `Pause` state's change `GuiGameStateChange`.
            match gui_runtime::fire(self.mission.lua(), "GuiPauseStateChange", state.pause) {
                Ok(n) => log.push(format!(
                    "pause: GuiPauseStateChange {} ({n} handlers)",
                    state.pause
                )),
                Err(e) => log.push(format!("pause: GuiPauseStateChange: {e}")),
            }
            match gui_runtime::fire(self.mission.lua(), "GuiGameStateChange", ("Pause", phase)) {
                Ok(n) => log.push(format!("pause: game state Pause {phase} ({n} handlers)")),
                Err(e) => log.push(format!("pause: game state Pause {phase}: {e}")),
            }
        }
        // The PDA stops the game's time too, but not its own screen's
        // ([`Game::pda_pauses`]).
        self.mission
            .set_game_paused(state.pause || state.world_waits);
        let dt = state.dt.min(MAX_STEP);
        // The measurement log: each kind the HUD's scripts were told, how
        // often, and what it passed first and last.
        self.hud_time += dt;
        if self.hud_time >= self.events_due {
            self.events_due += EVENTS_LOG_EVERY;
            for line in gui_runtime::fired_summary() {
                eprintln!("hud events at {:.0}s: {line}", self.hud_time);
            }
        }
        if let Err(e) = self.feed_support(state, dt) {
            log.push(format!("support: {e}"));
        }
        if let Err(e) = self.feed_binoculars(state, &mut log) {
            log.push(format!("binoculars: {e}"));
        }
        if dt > 0.0 {
            self.mission.tick(dt);
            gui_runtime::tick(self.mission.lua(), dt);
        }
        if let Err(e) = self.pose_wheel(state, &mut log) {
            log.push(format!("wheel: {e}"));
        }
        self.gun_box(state, &mut log);
        // Keys go to the movie that has the controls: the mission's
        // fanfare while it is up (its Key listener's Enter continues, as
        // `_HandleFanfareInput` passes the select button on), else the PDA.
        self.tell_options(&state.pause_settings, &mut log);
        if self.pda_shown || self.fanfare_up() || self.pause_up() || self.store_up() {
            self.keys.extend(state.keys.iter().copied());
        }
        // The pad's keys too, for the PDA or the shop's store (its cancel
        // is the pad's B, key 16: the movie's `keyCode == 16` calls
        // `closeStore`).
        if (self.pda_shown || self.store_up()) && !state.pad_keys.is_empty() {
            log.push(format!("pda: pad keys {:?}", state.pad_keys));
            self.keys.extend(state.pad_keys.iter().copied());
        }
        // The PDA's map moves while its movement keys are held, as the
        // pad's left stick moves it.
        for &(code, down) in &state.keys {
            if down && self.pda_shown {
                self.pda_held.insert(code);
            } else {
                self.pda_held.remove(&code);
            }
        }
        if !self.pda_shown {
            self.pda_held.clear();
        }
        // The movement keys and the pad's stick together, sped up.
        let keys = pda_stick(&self.pda_held);
        // The right stick zooms, as pushed.
        let stick = if self.pda_shown {
            let [x, y] = [0, 1].map(|i| (keys[i] + state.stick[i]).clamp(-1.0, 1.0) * PDA_PAN);
            [x, y, state.right_stick[0], state.right_stick[1]]
        } else {
            [0.0; 4]
        };
        if stick != [0.0; 4] || self.pda_stick != [0.0; 4] {
            let took = self
                .mission
                .lua()
                .load(PDA_STICK)
                .set_name("=m2-hud pda stick")
                .call::<bool>((stick[0], stick[1], stick[2], stick[3]));
            if stick != self.pda_stick {
                log.push(format!("pda: stick {stick:?} ({took:?})"));
            }
            self.pda_stick = stick;
        }
        for &c in &state.pause_captured {
            log.push(format!("pause: the keyboard table takes {c:?}"));
            self.pause_native.captured(c);
        }
        self.pause_calls(state, &mut log);
        // The PC's PDA is a mouse screen too: its tabs and its buttons
        // (Detail, Browser, Beacon) are the movies' own (`topbar`'s
        // `onMove`/`onDown`, the map's on `_level1`).
        let over = if self.pause_up() {
            Some(PAUSE_MOVIE)
        } else {
            self.pda_shown.then_some(PDA_MOVIES[0])
        };
        // A movie the mouse has left with the button down hears it let go:
        // the release goes to another, or to none.
        if let Some(held) = self.mouse_held.filter(|&h| over != Some(h)) {
            self.mouse_held = None;
            if let Some(m) = self.flash.values_mut().find(|m| m.swf == held) {
                m.rt.mouse_up();
            }
        }
        if let Some(swf) = over {
            self.mouse(swf, state, &mut log);
        }
        if let Some(d) = state.gps_dest.filter(|d| self.gps.dest() != Some(*d)) {
            self.gps.set(Some(d));
        }
        if state.gps_clears != self.told.gps_clears {
            self.told.gps_clears = state.gps_clears;
            set_gps_dest(self.mission.lua(), &mut self.gps, None, &mut log);
        }
        self.gps_line(state, &mut log);
        self.map_commands.clone_from(&state.map_commands);
        self.play_flash(dt, &mut log);
        self.pause_answers(&mut log);
        let Some(screen) = gui_runtime::screen(self.mission.lua()) else {
            return Output::Failed("no GUI runtime".into());
        };
        let [w, h] = state.size;
        let items = screen.borrow().draw_list(w, h);
        self.load_fonts(&items, &mut log);
        // Natives the scripts call that aren't made (they answer nothing,
        // or zeros), as more are called.
        {
            let s = screen.borrow();
            if s.unknown().len() != self.unknown_seen {
                self.unknown_seen = s.unknown().len();
                let unknown: Vec<&str> = s.unknown().iter().map(String::as_str).collect();
                log.push(format!("natives not made: {}", unknown.join(", ")));
            }
        }
        // The fullscreen widgets drawn (a fanfare and its fade), where in
        // the order and how opaque, when that changes.
        let fullscreen: Vec<String> = {
            let s = screen.borrow();
            items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    let id = widget_of(item);
                    let w = s.widgets().find(|(wid, _)| *wid == id)?.1;
                    w.fullscreen.then(|| {
                        format!(
                            "{id} {:?} at {i}/{} alpha {:.0}",
                            w.kind,
                            items.len(),
                            w.colour[3]
                        )
                    })
                })
                .collect()
        };
        let fullscreen = fullscreen.join(", ");
        if fullscreen != self.fullscreen_seen {
            log.push(format!("fullscreen widgets: [{fullscreen}]"));
            self.fullscreen_seen = fullscreen;
        }
        log.extend(screen.borrow_mut().take_log());
        log.extend(self.mission.take_log());
        // Of the HUD scripts' own commands, the game states the pause
        // menu's ask for (leaving it), and their interface sounds (the
        // cash counter's `UI_hud_cashUp_*` as it counts up: playtest 4).
        for c in self.mission.take_commands() {
            use m2_game::api::Command;
            match c {
                Command::GameState(s) => {
                    log.push(format!("pause: the scripts ask for game state {s}"));
                    self.pause_native.game_state(&s);
                }
                Command::CueSound { at: None, cue } => {
                    self.pause_native.command("Sound.Play", &cue);
                }
                Command::StopSound { at: None, cue } => {
                    self.pause_native.command("Sound.Stop", &cue);
                }
                // The pause menu's music (`MrxSound.EnterPauseState`) and
                // the silence after it (`ExitPauseState`).
                Command::Music(cue) => {
                    log.push(format!("pause: the scripts' score {cue:?}"));
                    self.pause_native.music(cue);
                }
                // `Player.ClearGPS` from the HUD's own scripts.
                Command::Ported(m2_game::ported_player::PortedCommand::ClearGps)
                    if self.gps.dest().is_some() =>
                {
                    set_gps_dest(self.mission.lua(), &mut self.gps, None, &mut log);
                }
                _ => {}
            }
        }
        let names = gui_runtime::script_names(self.mission.lua());
        let zones = self.zones(&names);
        if zones.len() != self.zones.len() {
            // For a report of a dark minimap: each fill, and which side.
            let fills: Vec<String> = zones
                .iter()
                .map(|z| {
                    let side = if z.invert { "outside" } else { "inside" };
                    format!("{:.2?} {side}", z.fill)
                })
                .collect();
            log.push(format!("radar zones: {} {fills:?}", zones.len()));
        }
        self.zones = zones;
        // Looking through the satellite, only its view shows: the
        // scripts put the HUD to sleep (`MrxGuiManager.ToggleHud`), which
        // leaves some of it awake here.
        // Its help is in the tutorial box (as the PC footage has it), which
        // stays awake.
        // Shown by its script: its movie is up.
        let scripted = state.support.pda
            && items
                .iter()
                .any(|i| matches!(i, DrawItem::Flash { swf: Some(f), .. } if f.contains("topbar")));
        self.pda_shown = items
            .iter()
            .any(|i| matches!(i, DrawItem::Flash { swf: Some(f), .. } if f.contains("topbar")));
        if state.support.pda && self.pda_scripted != Some(scripted) {
            self.pda_scripted = Some(scripted);
            log.push(if scripted {
                "PDA: opened by its script".into()
            } else {
                "PDA: its script did not open it; drawn directly".into()
            });
        }
        // Not opened by its script: only the PDA drawn here and the
        // tutorial box.
        // Opened by its script: its movie and what hangs under it. The
        // scripts put the HUD to sleep (`ToggleHud`) as for the satellite,
        // which leaves some of it awake here.
        // By id: the natives are made nameless, and the movie's widget
        // has no layout name either. With the fade, which dims the world.
        let pda_movies: HashSet<u32> = items
            .iter()
            .filter_map(|i| match i {
                DrawItem::Flash {
                    widget,
                    swf: Some(f),
                    ..
                } if f.contains("topbar") => Some(*widget),
                _ => None,
            })
            .collect();
        let only = if state.support.pda && !scripted {
            Some(widgets_under(&screen.borrow(), &names, |n| n == "tutorial"))
        } else if scripted {
            let screen = screen.borrow();
            // The PDA widget holds the movie and, first, its backdrop
            // (`_Initialize`: a fullscreen image coloured 0,0,0,192).
            let roots: HashSet<u32> = pda_movies
                .iter()
                .map(|&id| screen.widget(id).and_then(|w| w.parent).unwrap_or(id))
                .collect();
            let mut keep = widgets_below(&screen, |id| roots.contains(&id));
            keep.extend(widgets_under(&screen, &names, |n| n == "FlashFade"));
            if !self.pda_hid_logged {
                self.pda_hid_logged = true;
                let mut hid: Vec<&str> = items
                    .iter()
                    .map(widget_of)
                    .filter(|w| !keep.contains(w))
                    .filter_map(|w| names.get(&w).map(String::as_str))
                    .collect();
                hid.sort_unstable();
                hid.dedup();
                log.push(format!(
                    "PDA keeps {} widgets; hides awake {}",
                    keep.len(),
                    hid.join(", ")
                ));
            }
            Some(keep)
        } else if state.binoculars.is_some() {
            // Through the binoculars (or her gun's scope) only their screen
            // shows: the scripts put the HUD to sleep (`ToggleHud(owner,
            // false, "scope")`), which leaves some of it awake here. The
            // layout's two trees answer the same events, "Binoculars" and,
            // with `bSniper`, "Sniper Scope" (`MrxGuiSniperScope`).
            Some(widgets_under(&screen.borrow(), &names, |n| {
                n == "Binoculars" || n == "Sniper Scope"
            }))
        } else {
            state.support.satellite.map(|_| {
                widgets_under(&screen.borrow(), &names, |n| {
                    n == "Satellite overlay" || n == "tutorial"
                })
            })
        };
        // No aim point: the reticle's widgets are left out (not the
        // satellite's own, its crosshair, nor the binoculars').
        let hidden = match state
            .reticle
            .or(state.support.satellite.map(|_| [0.0; 2]))
            .or(state.binoculars.map(|_| [0.0; 2]))
        {
            Some(_) => HashSet::new(),
            None => {
                let hidden = reticle_widgets(&screen.borrow(), &names);
                if !self.reticle_logged {
                    self.reticle_logged = true;
                    let mut named: Vec<&str> = hidden
                        .iter()
                        .filter_map(|id| names.get(id).map(String::as_str))
                        .collect();
                    named.sort_unstable();
                    log.push(format!(
                        "reticle hidden: {} widgets, named {}",
                        hidden.len(),
                        named.join(", ")
                    ));
                }
                hidden
            }
        };
        // The tutorial box with nothing to say is left out, frame and all
        // (inferred: its line emptied, by either of the paths that write
        // it, would leave the frame drawn as a bare bar).
        let mut hidden = hidden;
        let tutorial = widgets_under(&screen.borrow(), &names, |n| n == "tutorial");
        if !says_something(&items, &tutorial) {
            hidden.extend(tutorial);
        }
        let mut prims = Vec::new();
        let mut want = Vec::new();
        let shown = |i: &&DrawItem| {
            let w = widget_of(i);
            !hidden.contains(&w) && only.as_ref().is_none_or(|o| o.contains(&w))
        };
        // `M2_HUD_PROBE=x,y` (screen points, as the HUD is drawn): once a
        // second, what is drawn over that point, and what of it is left
        // out here.
        if let Some(at) = probe_point("M2_HUD_PROBE") {
            self.probe_time += dt;
            if self.probe_time >= 1.0 {
                self.probe_time = 0.0;
                log.push(format!("probe {},{}:", at[0], at[1]));
                let s = screen.borrow();
                for item in items.iter().filter(|i| holds(i, at)) {
                    let left_out = if shown(&item) { "" } else { " (left out)" };
                    log.push(format!("  {}{left_out}", probe_line(&s, &names, item)));
                }
            }
        }
        if state.support.pda && !scripted {
            if self.pda.is_none() {
                let started = Instant::now();
                let screens = pda_triangles(&mut self.assets);
                log.push(match &screens {
                    Ok(s) => format!(
                        "PDA screens: {} triangles, {:?} px, in {:.0?}",
                        s.triangles.len(),
                        s.size,
                        started.elapsed()
                    ),
                    Err(e) => format!("PDA screens: {e}"),
                });
                self.pda = Some(screens.ok());
            }
            if let Some(Some(screens)) = &self.pda {
                pda_prims(screens, state.size, &mut prims, &mut want);
            }
        }
        let mut drew = Vec::new();
        // The PDA's stand-in is its Flash movie's shapes.
        let mut under_flash = (!prims.is_empty()).then_some(0);
        for item in items.iter().filter(shown) {
            let before = prims.len();
            self.prims(item, state, &mut prims, &mut want);
            if prims.len() > before {
                if matches!(item, DrawItem::Flash { .. }) {
                    under_flash.get_or_insert(before);
                }
                drew.push(item);
            }
        }
        // For the report of a shadow over the minimap: what is drawn over
        // or under its disc, in the order drawn, when that changes. A
        // second minimap, or another backdrop, darkens it again.
        let stack = minimap_stack(&drew);
        if !stack.is_empty() {
            let s = screen.borrow();
            let stack: Vec<String> = stack.iter().map(|i| probe_line(&s, &names, i)).collect();
            let stack = stack.join("; ");
            if stack != self.stack_seen {
                log.push(format!("minimap: the disc's layers: {stack}"));
                self.stack_seen = stack;
            }
        }
        let flags = flags_drawn(&drew, &names);
        self.log_flash_shown(&items, &shown, &mut log);
        // Solid quads over most of the screen (a fade), when they change.
        let [sw, sh] = state.size;
        let covers: Vec<String> = prims
            .iter()
            .filter(|p| p.texture.is_none())
            .filter(|p| {
                let xs = p.corners.map(|c| c[0]);
                let ys = p.corners.map(|c| c[1]);
                let w = xs.iter().cloned().fold(f32::MIN, f32::max)
                    - xs.iter().cloned().fold(f32::MAX, f32::min);
                let h = ys.iter().cloned().fold(f32::MIN, f32::max)
                    - ys.iter().cloned().fold(f32::MAX, f32::min);
                w * h > sw * sh / 2.0
            })
            .map(|p| format!("{:.2?}", p.colour))
            .collect();
        let covers = format!("{covers:?}");
        if covers != self.covers_seen {
            log.push(format!("screen covers: {covers} of {} prims", prims.len()));
            self.covers_seen = covers;
        }
        // The world's markers' icons ([`GameHud::paint_texture`]), whether
        // or not the minimap is up.
        want.extend(state.textures.iter().copied());
        // The pad's Y, for the use prompts with a pad (`crate::ui`).
        if state.pad {
            want.push(name_hash(crate::pad::Button::Y.texture()));
        }
        let mut images = Vec::new();
        for hash in want {
            if self.tried.insert(hash) {
                if hash == name_hash(MAP_TEXTURE) {
                    let started = Instant::now();
                    let sea = state
                        .sea_level
                        .unwrap_or(WorldSettings::default().sea_level);
                    let image = match radar_map(&mut self.assets, sea) {
                        Ok((i, roads)) => {
                            let paved = roads.iter().filter(|r| r.paved).count();
                            let from = if roads.iter().any(|r| r.width.is_some()) {
                                format!("the radar movie's map, {} road strokes", roads.len())
                            } else {
                                format!("sea at {sea} m, {} roads ({paved} paved)", roads.len())
                            };
                            log.push(format!(
                                "radar map: {}x{}, {from}, in {:.0?}",
                                i.width,
                                i.height,
                                started.elapsed()
                            ));
                            self.roads = roads;
                            Some(i)
                        }
                        Err(e) => {
                            log.push(format!("radar map: {e}"));
                            None
                        }
                    };
                    images.push((hash, image));
                    continue;
                }
                let image = self.decode(hash, &mut log);
                if let Some(i) = image.as_ref().filter(|_| hash == name_hash(BORDER_TEXTURE)) {
                    // Over the disc, halfway out from her marker.
                    let [x, y] = [i.width / 2, i.height * 3 / 8];
                    let at = (y * i.width + x) as usize * 4;
                    log.push(format!(
                        "minimap: the backdrop {}x{}, its disc {:?} (RGBA)",
                        i.width,
                        i.height,
                        i.rgba.get(at..at + 4)
                    ));
                }
                if image.is_none() {
                    self.flags_unread.insert(hash);
                }
                images.push((hash, image));
            }
        }
        // The faction flags on the screen, when they change (#1748).
        let flags: Vec<String> = flags
            .into_iter()
            .map(|(hash, line)| match self.flags_unread.contains(&hash) {
                true => format!("{line}, its texture not read"),
                false => line,
            })
            .collect();
        let flags = flags.join("; ");
        if flags != self.flags_seen {
            eprintln!(
                "hud flags: drawn: {}",
                if flags.is_empty() { "none" } else { &flags }
            );
            self.flags_seen = flags;
        }
        // Taken out, not emptied: mlua's `Table::clear` (Lua 5.1) leaves the
        // table on the Lua stack, one slot a frame, until every call into
        // the HUD's scripts fails ("out of Lua stack") after ~8000 frames.
        let globals = self.mission.lua().globals();
        let callbacks = globals
            .raw_get::<Option<mlua::Table>>("__m2_hud_done")
            .ok()
            .flatten()
            .map(|t| {
                let _ = globals.raw_set("__m2_hud_done", mlua::Value::Nil);
                t.sequence_values::<u64>().flatten().collect()
            })
            .unwrap_or_default();
        // Callbacks with what the HUD passed (the shop's purchases), taken
        // out the same way.
        let callback_args = globals
            .raw_get::<Option<mlua::Table>>("__m2_hud_args")
            .ok()
            .flatten()
            .map(|t| {
                let _ = globals.raw_set("__m2_hud_args", mlua::Value::Nil);
                t.sequence_values::<mlua::Table>()
                    .flatten()
                    .filter_map(|c| {
                        let seq = c.get::<u64>(1).ok()?;
                        let args = c
                            .sequence_values::<mlua::Value>()
                            .skip(1)
                            .flatten()
                            .map(|v| match v {
                                mlua::Value::String(s) => CallArg::Str(s.to_string_lossy()),
                                mlua::Value::Integer(n) => CallArg::Num(n as f64),
                                mlua::Value::Number(n) => CallArg::Num(n),
                                mlua::Value::Boolean(b) => CallArg::Bool(b),
                                _ => CallArg::Bool(false),
                            })
                            .collect();
                        Some((seq, args))
                    })
                    .collect()
            })
            .unwrap_or_default();
        // Taken out the same way.
        let choices = globals
            .raw_get::<Option<mlua::Table>>("__m2_hud_choices")
            .ok()
            .flatten()
            .map(|t| {
                let _ = globals.raw_set("__m2_hud_choices", mlua::Value::Nil);
                t.sequence_values::<mlua::Table>()
                    .flatten()
                    .filter_map(|c| Some((c.get::<u64>(1).ok()?, c.get::<i64>(2).ok()?)))
                    .collect()
            })
            .unwrap_or_default();
        let posts: Vec<Post> = self
            .mission
            .take_relayed()
            .into_iter()
            .map(|(name, data)| (name, post_numbers(&data)))
            .collect();
        Output::Frame {
            under_flash: under_flash.unwrap_or(prims.len()),
            prims,
            images,
            log,
            callbacks,
            callback_args,
            posts,
            choices,
            shell: Box::default(),
            pause: Box::new(PauseOut {
                pda: self
                    .flash
                    .values_mut()
                    .find(|m| m.swf == PDA_MOVIES[0])
                    .map(|m| m.pda.marks(&mut m.rt))
                    .unwrap_or_default(),
                news: self.pause_native.take_news(),
                available: names.values().any(|n| n == PAUSE_LAYOUT),
                store: self.store_up(),
                fanfare: self.fanfare_up(),
                pda_open: gui_runtime::screen(self.mission.lua())
                    .is_some_and(|s| s.borrow().pda_state),
            }),
        }
    }

    /// Reads the fonts the text widgets drawn name and the HUD hasn't
    /// read yet (from the archive, else the language archive), once each:
    /// text in a font not read isn't drawn. A font read is given to the
    /// widgets' store too, for their measures. Those missing are logged.
    fn load_fonts(&mut self, items: &[DrawItem], log: &mut Vec<String>) {
        for item in items {
            let DrawItem::Text { font, .. } = item else {
                continue;
            };
            let name = font.to_ascii_lowercase();
            if name.is_empty()
                || self.fonts.contains_key(&name)
                || !self.fonts_tried.insert(name.clone())
            {
                continue;
            }
            let hash = name_hash(&name);
            let read = |a: &mut AssetSource<BufReader<File>>| {
                a.asset(hash, FONT_TYPE)
                    .map_err(|e| e.to_string())
                    .and_then(|a| Font::parse(&a).map_err(|e| e.to_string()))
            };
            let found = read(&mut self.assets)
                .or_else(|e| self.language.as_mut().and_then(|l| read(l).ok()).ok_or(e));
            match found {
                Ok(f) => {
                    log.push(format!("font {name}: read for a text widget"));
                    if let Some(screen) = gui_runtime::screen(self.mission.lua()) {
                        screen.borrow_mut().set_font(&name, f.clone());
                    }
                    self.fonts.insert(name, f);
                }
                Err(e) => {
                    eprintln!("game HUD: font {name}: {e}");
                    log.push(format!("font {name}: {e}"));
                }
            }
        }
    }

    /// Texture `hash` from the archive (or the language archive, or the
    /// loading screens').
    fn decode(&mut self, hash: u32, log: &mut Vec<String>) -> Option<Image> {
        // A gradient's texture is made, not read.
        let made = MADE_GRADIENTS.with_borrow(|m| m.get(&hash).cloned());
        if let Some((width, height, rgba)) = made.and_then(|n| flash::gradient::made_pixels(&n)) {
            return Some(Image {
                width,
                height,
                rgba,
            });
        }
        let found = self.assets.texture(hash, MAX_TEXTURE).or_else(|e| {
            [&mut self.language, &mut self.loading]
                .into_iter()
                .flatten()
                .find_map(|l| l.texture(hash, MAX_TEXTURE).ok())
                .ok_or(e)
        });
        match found {
            Ok(t) => t.mips.into_iter().next().map(|rgba| Image {
                width: t.width,
                height: t.height,
                rgba,
            }),
            Err(e) => {
                log.push(format!("texture {hash:08x}: {e}"));
                None
            }
        }
    }

    /// One frame of the front end ([`Mode::Shell`]): every key goes to its
    /// movies, the scripts and movies run, and everything on screen is
    /// drawn but the movie widget's video, which the game plays under it
    /// ([`ShellNews::movie`]).
    fn shell_frame(&mut self, state: &HudState) -> Output {
        let mut log = Vec::new();
        let dt = state.dt.min(MAX_STEP);
        self.keys.extend(state.keys.iter().copied());
        if dt > 0.0 {
            self.mission.tick(dt);
            gui_runtime::tick(self.mission.lua(), dt);
        }
        // The engine's calls into the menu movie: set up as it starts, and
        // the keys it waits for itself.
        let mut calls = Vec::new();
        if self.flash.values().any(|m| m.swf == crate::shell::MOVIE) {
            for &c in &state.pause_captured {
                log.push(format!("shell: the keyboard table takes {c:?}"));
                self.native.captured(c);
            }
            calls.extend(self.native.calls(&state.pause_settings));
            calls.extend(self.native.pad(&state.pause_pad));
            for &(code, down) in &state.keys {
                if down {
                    calls.extend(self.native.key(code));
                }
            }
        }
        if let Some(m) = self
            .flash
            .values_mut()
            .find(|m| m.swf == crate::shell::MOVIE)
        {
            for (name, args) in calls {
                log.push(format!("shell: the engine calls {name}"));
                m.rt.call(name, &args);
            }
        }
        self.mouse(crate::shell::MOVIE, state, &mut log);
        self.play_flash(dt, &mut log);
        // `M2_SHELL_PROBE=x,y`: once a second, what covers that stage
        // point in the menu movie.
        if let Some((x, y)) = std::env::var("M2_SHELL_PROBE")
            .ok()
            .and_then(|v| {
                v.split_once(',')
                    .map(|(a, b)| (a.parse().ok(), b.parse().ok()))
            })
            .and_then(|(a, b)| a.zip(b))
        {
            self.probe_time += dt;
            if self.probe_time >= 1.0 {
                self.probe_time = 0.0;
                let movies = self.movies.borrow();
                if let (Some(m), Some(fonts)) = (
                    self.flash.values().find(|m| m.swf == crate::shell::MOVIE),
                    movies.fonts.as_ref(),
                ) {
                    log.push(format!("probe {x},{y}:"));
                    log.extend(
                        m.rt.player
                            .covering([x, y], 4, fonts)
                            .into_iter()
                            .map(|l| format!("  {l}")),
                    );
                }
            }
        }
        for (command, arg) in std::mem::take(&mut self.unheard) {
            if self.native.command(&command, &arg) {
                log.push(format!("shell: the engine hears {command}({arg})"));
            }
        }
        let video = state.pause_settings.video;
        for (name, arg) in take_library_calls(self.mission.lua()) {
            // As the pause menu's: which Aspect Ratio is the movie's own
            // `videoWidescreen`.
            if name == "LTIVideoSwitchMode"
                && let Some(wide) = self.movie_bool(crate::shell::MOVIE, "videoWidescreen")
            {
                self.native.set_wide(wide);
            }
            let answered = self
                .native
                .library(&name, &arg, video, &state.pause_settings.modes);
            log.push(format!(
                "shell: LTILibName.{name}({arg}){}",
                if answered { "" } else { " not answered" }
            ));
        }
        let Some(screen) = gui_runtime::screen(self.mission.lua()) else {
            return Output::Failed("no GUI runtime".into());
        };
        let seen: String = screen
            .borrow()
            .widgets()
            .filter(|(_, w)| matches!(w.kind, gui_runtime::Kind::Flash | gui_runtime::Kind::Movie))
            .map(|(id, w)| {
                format!(
                    "{id} {:?} {:?}{}{}; ",
                    w.swf,
                    w.movie,
                    if w.flash_paused { " paused" } else { "" },
                    if w.movie_playing { " playing" } else { "" }
                )
            })
            .collect();
        if seen != self.shell_seen {
            log.push(format!("shell widgets: {seen}"));
            self.shell_seen = seen;
        }
        let [w, h] = state.size;
        let items = screen.borrow().draw_list(w, h);
        let mut prims = Vec::new();
        let mut want = Vec::new();
        let mut movie = None;
        let mut under = 0;
        for item in &items {
            match item {
                DrawItem::Movie {
                    file: Some(file),
                    rect,
                    playing: true,
                    ..
                } => {
                    movie = Some((file.clone(), *rect));
                    under = prims.len();
                }
                _ => self.prims(item, state, &mut prims, &mut want),
            }
        }
        self.log_flash_shown(&items, &|_| true, &mut log);
        log.extend(screen.borrow_mut().take_log());
        log.extend(self.mission.take_log());
        let mut commands = self.mission.take_commands();
        if state.shell_wake && crate::shell::in_attract(self.game_state.as_deref()) {
            commands.push(m2_game::api::Command::GameState(
                crate::shell::SHELL_STATE.into(),
            ));
        }
        log.extend(crate::shell::game_states(
            self.mission.lua(),
            &commands,
            &mut self.game_state,
        ));
        let new_game = crate::shell::take_new_game(self.mission.lua());
        let mut images = Vec::new();
        for hash in want {
            if self.tried.insert(hash) {
                let image = self.decode(hash, &mut log);
                images.push((hash, image));
            }
        }
        Output::Frame {
            prims,
            under_flash: 0,
            images,
            log,
            callbacks: Vec::new(),
            callback_args: Vec::new(),
            posts: Vec::new(),
            choices: Vec::new(),
            shell: Box::new(ShellNews {
                movie,
                under,
                new_game,
                news: self.native.take_news(),
                started: self.native.started(),
                attract: crate::shell::in_attract(self.game_state.as_deref()),
            }),
            pause: Box::default(),
        }
    }

    /// Plays the Flash widgets' movies `dt` seconds: starts the movies the
    /// scripts set (`SetFlashSwfFile`, again on `RestartFlash`), hands
    /// them the scripts' calls (`CallActionScriptCallback`), steps those
    /// not paused, and hands their `fscommand`s back to the scripts.
    /// The mouse, to the menu movie `swf` (as Scaleform passes it on):
    /// the pointer from the screen to its stage, through the box it was
    /// last drawn in, then the left button's presses and releases.
    fn mouse(&mut self, swf: &'static str, state: &HudState, log: &mut Vec<String>) {
        let Some(m) = self.flash.values_mut().find(|m| m.swf == swf) else {
            return;
        };
        let [w, h] = m.rt.player.lib.size;
        let drawn = m.drawn.get().filter(|r| r[2] > r[0] && r[3] > r[1]);
        let Some(r) = drawn else {
            // Not on the screen, it takes no press, but still a release.
            if state.clicks.contains(&false) && self.mouse_held.take() == Some(swf) {
                m.rt.mouse_up();
            }
            return;
        };
        let (bw, bh) = (r[2] - r[0], r[3] - r[1]);
        if let Some(p) = state.pointer {
            let at = [(p[0] - r[0]) * w / bw, (p[1] - r[1]) * h / bh];
            m.rt.mouse_move(at);
        }
        // Our Key Names row: the pointer over it lights it, a press on a
        // box picks it, and the movie hears neither.
        let mut row_press = false;
        if swf == PAUSE_MOVIE {
            let on = self.pause_native.key_prompts();
            let at = m.rt.avm.mouse;
            use crate::prompt_row::Key;
            if state.pointer.is_some() {
                self.prompt_row.pointer(&mut m.rt, at, false, on);
            }
            if state.clicks.contains(&true) {
                match self.prompt_row.pointer(&mut m.rt, at, true, on) {
                    Key::Pass => {}
                    Key::Taken => row_press = true,
                    Key::Set(on) => {
                        row_press = true;
                        log.push(format!("pause: Key Names {on}"));
                        self.pause_native.set_key_prompts(on);
                    }
                }
            }
        }
        for &down in &state.clicks {
            if row_press {
                break;
            }
            // A release whose press it never had is not its own, in the
            // pause menu too (invented): the window tells of one each time
            // it loses the focus ([`pointer_input`]), and a movie let go
            // as another came over it has heard its own.
            if down {
                self.mouse_held = Some(swf);
            } else if self.mouse_held.take() != Some(swf) {
                continue;
            }
            let at = m.rt.avm.mouse;
            log.push(format!(
                "{swf}: mouse {} at [{:.0}, {:.0}], over {:?}",
                if down { "down" } else { "up" },
                at[0],
                at[1],
                m.rt.button_at(at)
                    .map(|b| flash::avm1::target_path(&m.rt.player, b))
            ));
            // `M2_MOUSE_TRACE`: the buttons there are, when a press finds
            // none under the pointer.
            if down && m.rt.button_at(at).is_none() && std::env::var_os("M2_MOUSE_TRACE").is_some()
            {
                for (path, shown, b) in m.rt.buttons() {
                    log.push(format!("  button {path} shown {shown} box {b:?}"));
                }
            }
            if down {
                m.rt.mouse_down();
            } else {
                m.rt.mouse_up();
            }
        }
    }

    /// The variable `name` on movie `swf`'s root, if it is a boolean.
    fn movie_bool(&mut self, swf: &str, name: &str) -> Option<bool> {
        let m = self.flash.values_mut().find(|m| m.swf == swf)?;
        let root = flash::avm1::Value::Object(m.rt.avm.clip_object(m.rt.player.root));
        match m.rt.avm.get(&mut m.rt.player, &root, name) {
            flash::avm1::Value::Bool(b) => Some(b),
            _ => None,
        }
    }

    /// A fanfare movie is playing (`fanfare_mission`...).
    fn fanfare_up(&self) -> bool {
        self.flash.values().any(|m| m.swf.contains("fanfare"))
    }

    /// The shop's movie is playing (`MrxGuiSupportShop`'s `store`).
    fn store_up(&self) -> bool {
        self.flash.values().any(|m| m.swf == STORE_MOVIE)
    }

    /// The pause menu's movie is playing.
    fn pause_up(&self) -> bool {
        self.flash.values().any(|m| m.swf == PAUSE_MOVIE)
    }

    /// The engine's calls into the pause menu's movie: set up as it
    /// starts (again when the scripts load it again), then its answers.
    fn pause_calls(&mut self, state: &HudState, log: &mut Vec<String>) {
        let movie = self
            .flash
            .iter()
            .find(|(_, m)| m.swf == PAUSE_MOVIE)
            .map(|(&id, m)| (id, m.restarts));
        if movie != self.pause_movie {
            self.pause_movie = movie;
            self.pause_native.reset();
        }
        let Some((id, _)) = movie else {
            return;
        };
        let mut calls = self.pause_native.calls(&state.pause_settings);
        calls.extend(self.pause_native.pad(&state.pause_pad));
        if let Some(m) = self.flash.get_mut(&id) {
            for (name, args) in calls {
                log.push(format!(
                    "pause: the engine calls {name}({} args)",
                    args.len()
                ));
                m.rt.call(name, &args);
            }
        }
    }

    /// The scripts' calls to the PC's library ([`LTI_LIBRARY`]) and the
    /// pause movie's commands no script heard, for the engine.
    fn pause_answers(&mut self, log: &mut Vec<String>) {
        for (name, arg) in take_library_calls(self.mission.lua()) {
            // Its Aspect Ratio says only that it switched (as the item is
            // clicked, and again as the changes are kept): which it is
            // now is the movie's own `videoModeVar`.
            if name == "LTIVideoSwitchMode"
                && let Some(wide) = self.movie_bool(PAUSE_MOVIE, "videoModeVar")
            {
                self.pause_native.set_wide(wide);
            }
            let answered = self.pause_native.library(&name, &arg);
            log.push(format!(
                "pause: LTILibName.{name}({arg}){}",
                if answered { "" } else { " not answered" }
            ));
        }
        let pause = self.pause_movie.map(|(id, _)| id);
        for (id, command, arg) in std::mem::take(&mut self.unheard_by) {
            // Any movie's sounds are the engine's (the PDA map's pan and
            // zoom loops: playtest 4); the rest only the pause movie's.
            let heard = (Some(id) == pause || is_sound_command(&command))
                && self.pause_native.command(&command, &arg);
            if heard {
                log.push(format!("pause: the engine hears {command}({arg})"));
            }
        }
    }

    /// The player's options the HUD's own scripts read (`Sys.*`), as they
    /// change.
    fn tell_options(&mut self, s: &crate::pause::Settings, log: &mut Vec<String>) {
        let told = (s.subtitles, s.tutorials, s.rumble, s.invert_pad);
        if self.options_told == Some(told) {
            return;
        }
        self.options_told = Some(told);
        self.mission.set_subtitles(s.subtitles);
        self.mission.set_tutorials(s.tutorials);
        let set = format!(
            "rawset(Sys, \"RumbleEnabled\", function() return {} end)
             rawset(Sys, \"YAxisInverted\", function() return {} end)",
            s.rumble, s.invert_pad
        );
        if let Err(e) = self.mission.run(&set, "m2-hud options") {
            log.push(format!("options: {e}"));
        }
    }

    fn play_flash(&mut self, dt: f64, log: &mut Vec<String>) {
        let lua = self.mission.lua();
        let Some(screen) = gui_runtime::screen(lua) else {
            return;
        };
        let names = gui_runtime::script_names(lua);
        let wanted: BTreeMap<u32, (String, u32, bool)> = screen
            .borrow()
            .widgets()
            .filter(|(_, w)| w.kind == gui_runtime::Kind::Flash)
            .filter_map(|(id, w)| {
                let swf = movie_name(w.swf.as_deref()?);
                // The radar's zones are drawn natively (see `Zone`).
                (!NATIVE_MOVIES.contains(&swf.as_str()))
                    .then_some((id, (swf, w.flash_restarts, w.flash_paused)))
            })
            .collect();
        // The engine hands the movies their text looked up
        // (`"[VzaCon001.Title]"` as its words), as it does for text
        // widgets.
        let given = |args: Vec<FlashArg>| -> Vec<avm1::Value> {
            args.into_iter()
                .map(|a| match a {
                    FlashArg::Nil => avm1::Value::Undefined,
                    FlashArg::Bool(b) => avm1::Value::Bool(b),
                    FlashArg::Number(n) => avm1::Value::Number(n),
                    FlashArg::Text(t) if t.contains('[') => {
                        avm1::Value::Str(screen.borrow().display_text(&t).into())
                    }
                    FlashArg::Text(t) => avm1::Value::Str(t.into()),
                })
                .collect()
        };
        let mut calls = screen.borrow_mut().take_flash_calls();
        let mut commands = Vec::new();
        // The movies whose widget is gone hear what was called of them
        // before it went, as the 360 calls them at once: closing the PDA
        // calls `requestClose`, on which its map stops its sounds
        // (#1640), and deletes the widget in one go. Of what they say
        // then only the sounds are heard, their scripts being gone.
        for (&id, m) in &mut self.flash {
            let kept = wanted
                .get(&id)
                .is_some_and(|(swf, restarts, _)| *swf == m.swf && *restarts == m.restarts);
            if kept {
                continue;
            }
            if !wanted.contains_key(&id) {
                for (_, name, args) in calls.extract_if(.., |c| c.0 == id) {
                    log.push(format!("flash {}: {name} as it goes", m.swf));
                    m.rt.call(&name, &given(args));
                }
            }
            let mut said = m.rt.take_commands();
            said.retain(|(command, _)| is_sound_command(command));
            // A loop it leaves on stops with it, one started again too
            // (invented: the 360 has no such step that was read).
            loops_left(&mut m.loops, &said);
            said.extend(
                std::mem::take(&mut m.loops)
                    .into_iter()
                    .map(|cue| ("Sound.Stop".to_owned(), cue)),
            );
            commands.extend(said.into_iter().map(|c| (id, c)));
        }
        self.flash.retain(|id, m| {
            wanted
                .get(id)
                .is_some_and(|(swf, restarts, _)| *swf == m.swf && *restarts == m.restarts)
        });
        for (&id, (swf, restarts, _)) in &wanted {
            if self.flash.contains_key(&id) {
                continue;
            }
            let lib = self.movies.borrow_mut().library(swf);
            let Some(lib) = lib else {
                log.push(format!("flash: widget {id}: no movie {swf}"));
                // Not asked again until the scripts set it again.
                continue;
            };
            let mut rt = avm1::Runtime::new(flash::Player::new(Rc::clone(&lib)));
            // `M2_AVM1_TRACE=topbar` logs what the movies named so run.
            rt.avm.trace = std::env::var("M2_AVM1_TRACE")
                .is_ok_and(|t| !t.is_empty() && swf.contains(t.as_str()));
            // Text ids the movies set themselves (`[0x129ee2f1]`) show
            // their text, as the engine's translator has them.
            let strings = Rc::clone(&screen);
            rt.player.translate = Some(flash::Translator(Rc::new(move |t: &str| {
                strings
                    .try_borrow()
                    .map_or_else(|_| t.to_owned(), |s| s.display_text(t))
            })));
            let movies = Rc::clone(&self.movies);
            rt.set_loader(Box::new(move |name: &str| {
                movies.borrow_mut().library(&movie_name(name))
            }));
            log.push(format!(
                "flash: widget {id} ({}) plays {swf}, {} images, {} not drawn {:?}",
                names.get(&id).map_or("", String::as_str),
                lib.images.len(),
                lib.missing_images.len(),
                lib.missing_images,
            ));
            self.flash.insert(
                id,
                FlashMovie {
                    swf: swf.clone(),
                    restarts: *restarts,
                    rt,
                    seen: None,
                    since_status: f64::INFINITY,
                    pda: crate::pda_map::PdaMap::default(),
                    loops: std::collections::BTreeSet::new(),
                    rest: ([0.0; 2], 0.0),
                    drawn: std::cell::Cell::new(None),
                },
            );
        }
        if !self.flash.is_empty() && self.movies.borrow().fonts.is_none() {
            let summary = self.movies.borrow_mut().fonts().summary();
            log.push(format!("fonts: {summary}"));
        }
        for (id, name, args) in calls {
            let Some(m) = self.flash.get_mut(&id) else {
                continue;
            };
            let args = given(args);
            // The engine keeps the PDA map's blips itself, and the movie
            // hears only some of their moves.
            if m.swf == PDA_MOVIES[0] && !m.pda.hears(&name, &args) {
                continue;
            }
            log.push(format!("flash {}: {name}({} args)", m.swf, args.len()));
            // Her beacon's icon is the scripts' to put back on a map
            // opened again: what they say of it.
            if crate::pda_map::is_beacon(&args) {
                log.push(format!("gps: the beacon's icon: {name} {args:?}"));
            }
            m.rt.call(&name, &args);
        }
        // The keys the scripts send a movie themselves (`SendFlashInput`:
        // the store's stick pushes): a press goes down and comes up, a
        // hold stays down until its release. That a press is both is
        // inferred from its name; the 360's own handling of the queue was
        // not read.
        let inputs = screen.borrow_mut().take_flash_inputs();
        for (id, code, what) in inputs {
            let Some(m) = self.flash.get_mut(&id) else {
                continue;
            };
            log.push(format!("flash {}: input {code} {what:?}", m.swf));
            if what != gui_runtime::FlashInput::Release {
                m.rt.key_down(code);
            }
            if what != gui_runtime::FlashInput::Hold {
                m.rt.key_up(code);
            }
        }
        for (code, down) in std::mem::take(&mut self.keys) {
            log.push(format!(
                "flash: key {code} {}",
                if down { "down" } else { "up" }
            ));
            // The pause menu over all holds them; else a fanfare; else the
            // shop's store, which takes the controls while it is up
            // (`MrxGuiSupportShop._RunShop`'s `GetControlFocus`).
            let pause = self.pause_up();
            let fanfare = self.fanfare_up();
            let store = self.store_up();
            for m in self.flash.values_mut().filter(|m| {
                if pause {
                    m.swf == PAUSE_MOVIE
                } else if fanfare {
                    m.swf.contains("fanfare")
                } else {
                    !store || m.swf == STORE_MOVIE
                }
            }) {
                if down && m.swf == PAUSE_MOVIE {
                    // Our Key Names row takes its own keys.
                    let on = self.pause_native.key_prompts();
                    match self.prompt_row.key(&mut m.rt, code, on) {
                        crate::prompt_row::Key::Pass => m.rt.key_down(code),
                        crate::prompt_row::Key::Taken => {}
                        crate::prompt_row::Key::Set(on) => {
                            log.push(format!("pause: Key Names {on}"));
                            self.pause_native.set_key_prompts(on);
                        }
                    }
                } else if down {
                    m.rt.key_down(code);
                } else {
                    m.rt.key_up(code);
                }
            }
        }
        // Nothing pushes the PDA's map: no stick, no key, no button.
        let let_go = self.pda_stick == [0.0; 4] && self.mouse_held.is_none();
        let mut status = Vec::new();
        for (&id, m) in &mut self.flash {
            let paused = wanted.get(&id).is_some_and(|w| w.2);
            if !paused {
                m.rt.step(dt as f32);
            }
            if m.swf == PDA_MOVIES[0] {
                m.pda.frame(&mut m.rt);
                // Its pan sound runs while the map moves: the movie starts
                // it with a pan and stops it at the pan's end. Left on with
                // the map at rest, the map is told as when the stick lets
                // go. This watch is ours (invented): the PC movie's own
                // mouse code could not be read (#1640).
                let place = m.pda.place(&mut m.rt).unwrap_or_default();
                if place != m.rest.0 || !let_go || !m.loops.contains(PAN_LOOP) {
                    m.rest = (place, 0.0);
                } else {
                    m.rest.1 += dt;
                    if m.rest.1 >= PAN_REST {
                        m.rest.1 = 0.0;
                        log.push("pda: the map is at rest, its pan sound stops".into());
                        if let Some(map) = m.rt.level(1) {
                            m.rt.call_on(&map, "soundPanStop", &[]);
                        }
                    }
                }
            }
            m.since_status += dt;
            if m.since_status >= 1.0 {
                m.since_status = 0.0;
                status.push((id, paused));
            }
            if m.swf == PAUSE_MOVIE {
                let on = self.pause_native.key_prompts();
                self.prompt_row.sync(&mut m.rt, on);
                // The movie never reports its Subtitles row: read it.
                if let Some(shown) = crate::prompt_row::subtitles_shown(&m.rt)
                    && self.pause_native.subtitles_row(shown)
                {
                    log.push(format!("pause: Subtitles {shown}"));
                }
            }
            m.rt.sync_text();
            for line in m.rt.avm.log.drain(..) {
                log.push(format!("flash {}: {line}", m.swf));
            }
            let said = m.rt.take_commands();
            loops_left(&mut m.loops, &said);
            commands.extend(said.into_iter().map(|c| (id, c)));
            if m.swf == PDA_MOVIES[0] {
                commands.extend(self.map_commands.drain(..).map(|c| (id, c)));
            }
        }
        {
            let movies = self.movies.borrow();
            for (id, paused) in status {
                if let Some(m) = self.flash.get(&id) {
                    log.push(flash_status(m, paused, movies.fonts.as_ref()));
                }
            }
        }
        self.hear_commands(commands, log);
    }

    /// Hands the movies' `fscommand`s (each with its widget) to who hears
    /// them: the engine's side of the pause menu for a button of its own
    /// box, then the scripts, then the engine for what they don't hear.
    fn hear_commands(&mut self, commands: Vec<(u32, (String, String))>, log: &mut Vec<String>) {
        let lua = self.mission.lua();
        let Some(screen) = gui_runtime::screen(lua) else {
            return;
        };
        for (id, (command, arg)) in commands {
            if self.pause_movie.is_some_and(|(pause, _)| pause == id)
                && self.pause_native.own_button(&command)
            {
                log.push(format!(
                    "pause: the engine's own box takes {command}({arg})"
                ));
                continue;
            }
            let gps = gps_command(&command, &arg).filter(|_| self.mode != Mode::Shell);
            let character = self.native.character();
            let heard = match character {
                Some(who) if self.mode == Mode::Shell && command == "newGame" => {
                    log.push(format!(
                        "shell: newGame({arg}) as the profile's character, {who}"
                    ));
                    crate::shell::start_new_game(lua, id, who)
                }
                _ => gui_runtime::flash_command(lua, id, &command, &arg),
            };
            match heard {
                Ok(true) => {}
                Ok(false) if gps.is_some() => {
                    log.push(format!(
                        "flash: widget {id}: {command}({arg}): the GPS beacon"
                    ));
                    set_gps_dest(lua, &mut self.gps, gps.flatten(), log);
                    // What the HUD's own scripts last put on the minimap:
                    // its blips are drawn from the contracts' (not these).
                    for (_, w) in screen.borrow().widgets() {
                        if let Some(a) = w.minimap_calls.get("MinimapAddObjective") {
                            log.push(format!("gps: the HUD's scripts' last minimap blip: {a:?}"));
                        }
                    }
                }
                Ok(false) => {
                    log.push(format!(
                        "flash: widget {id}: fscommand {command}({arg}) unheard"
                    ));
                    if self.mode == Mode::Shell {
                        self.unheard.push((command, arg));
                    } else {
                        self.unheard_by.push((id, command, arg));
                    }
                }
                Err(e) => log.push(format!("flash: widget {id}: {command}: {e}")),
            }
        }
    }

    /// Her GPS step ([`crate::gps`]): the route to the beacon worked out,
    /// and sent to the PDA's movie, `topbar`, when it is to be.
    fn gps_line(&mut self, state: &HudState, log: &mut Vec<String>) {
        let pda = gui_runtime::screen(self.mission.lua()).and_then(|s| s.borrow().pda_widget);
        let mut movie = self
            .flash
            .iter_mut()
            .find(|(_, m)| m.swf == PDA_MOVIES[0])
            .map(|(&id, m)| (id, m));
        let frame = crate::gps::Frame {
            dt: state.dt as f32,
            graph: state.road_graph.as_deref(),
            her: state.position,
            pda: pda.and(movie.as_ref()).map(|(id, m)| (*id, m.restarts)),
            // The map is `topbar`'s `_level1`.
            map: movie.as_mut().is_some_and(|(_, m)| m.rt.level(1).is_some()),
        };
        let calls = self.gps.step(&frame, log);
        if self.gps.take_arrived() {
            // 0x82387F30: as the scripts' `Player.ClearGPS`.
            set_gps_dest(self.mission.lua(), &mut self.gps, None, log);
        }
        let Some((_, m)) = movie else {
            return;
        };
        for call in calls {
            match call {
                Call::Clear => m.rt.call("ClearGPS", &[]),
                Call::Line(first, ends) => {
                    let mut args = vec![avm1::Value::Bool(first)];
                    args.extend(ends.map(|v| avm1::Value::Number(v.into())));
                    m.rt.call("AddGPSLine", &args)
                }
            };
        }
    }

    /// Logs when a movie comes on screen, leaves it, moves, or starts or
    /// stops drawing anything.
    fn log_flash_shown(
        &mut self,
        items: &[DrawItem],
        shown: &impl Fn(&&DrawItem) -> bool,
        log: &mut Vec<String>,
    ) {
        let mut rects: HashMap<u32, [f32; 4]> = HashMap::new();
        for item in items.iter().filter(shown) {
            if let DrawItem::Flash { widget, rect, .. } = item {
                rects.insert(*widget, *rect);
            }
        }
        let movies = self.movies.borrow();
        for (id, m) in &mut self.flash {
            let rect = rects.get(id).copied();
            let triangles = match rect {
                Some(r) => {
                    let mut out = Vec::new();
                    let mut want = Vec::new();
                    flash_prims(m, &movies, r, &mut out, &mut want);
                    out.len()
                }
                None => 0,
            };
            let seen = (rect.map(|r| r.map(|v| v.round() as i32)), triangles > 0);
            if m.seen.as_ref() != Some(&seen) {
                log.push(format!(
                    "flash {} (widget {id}): {}, {triangles} triangles",
                    m.swf,
                    rect.map_or("not drawn".to_owned(), |r| format!("at {r:.0?}"))
                ));
                m.seen = Some(seen);
            }
        }
    }

    /// Hands the mission's HUD calls to the HUD's interface ([`HUD_CALL`]),
    /// and the hijack scripts' to the HUD's modules ([`GUI_CALL`]).
    fn pass_calls(&mut self, s: &HudState, log: &mut Vec<String>) {
        let lua = self.mission.lua();
        for c in &s.gui_calls {
            let name = format!("{}.{}", c.module, c.method);
            log.push(match gui_call(lua, c) {
                Ok(true) => format!("gui call {name}"),
                Ok(false) => format!("gui call {name}: the HUD has no such function"),
                Err(e) => format!("gui call {name}: {e}"),
            });
        }
        for c in s.hud_calls.iter().filter(|c| c.group == "PdaWidget") {
            let done = c.data.to_lua(lua).and_then(|args| {
                lua.load(PDA_CALL)
                    .set_name("=m2-pda call")
                    .call::<bool>((c.method.as_str(), args))
            });
            log.push(match done {
                Ok(true) => format!("pda call {}: {:?}", c.method, c.data),
                Ok(false) => format!("pda call {}: the HUD's PDA has no such method", c.method),
                Err(e) => format!("pda call {}: {e}", c.method),
            });
        }
        for c in s.hud_calls.iter().filter(|c| c.group == "DialogBox") {
            put_up_box(lua, c, log);
        }
        for &key in &s.dialog_keys {
            let fired = lua
                .load(CONTROLLER_PRESS)
                .set_name("=m2-controller press")
                .call::<Value>(key)
                .and_then(|event| match event {
                    Value::Table(t) => gui_runtime::fire(lua, "ControllerInput", t),
                    _ => Ok(0),
                });
            // Where the box's selection is now (the wager's digit box moves
            // it with left and right): index and of how many.
            let at: (Option<i64>, Option<i64>) = lua
                .load(
                    "for _, b in pairs(__m2_dialog_boxes or {}) do \
                       local c = type(b) == 'table' and b.CustomData \
                       if type(c) == 'table' and c.nSelectedIndex then \
                         return c.nSelectedIndex, type(c.oSelectableList) == 'table' \
                           and #c.oSelectableList or nil \
                       end \
                     end",
                )
                .eval()
                .unwrap_or((None, None));
            log.push(match fired {
                Ok(n) if at.0.is_some() => {
                    format!(
                        "dialog key {key}: {n} handlers, selection {:?} of {:?}",
                        at.0, at.1
                    )
                }
                Ok(n) => format!("dialog key {key}: {n} handlers"),
                Err(e) => format!("dialog key {key}: {e}"),
            });
        }
        for c in s.hud_calls.iter().filter(|c| c.group != "DialogBox") {
            let name = format!("{}.{}", c.group, c.method);
            let done = c.data.to_lua(lua).and_then(|data| {
                lua.load(HUD_CALL).set_name("=m2-hud call").call::<bool>((
                    c.group.as_str(),
                    c.method.as_str(),
                    data,
                    c.callback.then_some(c.seq),
                    c.seq,
                ))
            });
            log.push(match &done {
                // The tutorial box's: with what it says, as the box has
                // another writer too (`Net.SetTutorialMessage`, [`TUTORIAL`]).
                Ok(true) if c.group == "Tutorial" => format!("hud call {name} {:?}", c.data),
                Ok(true) => format!("hud call {name}"),
                Ok(false) => format!("hud call {name}: the HUD has no such method"),
                Err(e) => format!("hud call {name}: {e}"),
            });
            // In the console's log too, for a play test.
            if c.group == "SubtitleBuffer"
                && !matches!(done, Ok(true))
                && let Some(line) = log.last()
            {
                eprintln!("subtitles: cannot be shown: {line}");
            }
        }
    }

    /// Fires the GUI events for what changed since the last state.
    fn feed(&mut self, s: &HudState) -> mlua::Result<()> {
        let lua = self.mission.lua();
        if let Some((can, cost)) = s.medevac {
            lua.load(MEDEVAC)
                .set_name("=m2-hud medevac")
                .call::<()>((can, cost))?;
        }
        // The save icon (the HUD's own skull and "Saving", which its
        // loading-screen module shows on `ShowSaveIcon` and takes down on
        // `HideSaveIcon`), as the game saves.
        if s.saving != self.told.saving {
            self.told.saving = s.saving;
            let event = if s.saving {
                "ShowSaveIcon"
            } else {
                "HideSaveIcon"
            };
            gui_runtime::fire(lua, event, ())?;
        }
        let first = self.told.hp.is_none();
        if first {
            let t = table(
                lua,
                [("uGuid", guid_value(PLAYER)), ("nValue", Value::Integer(0))],
            )?;
            fire(lua, "PlayerCashChanged", t)?;
            lua.load(FUEL).set_name("=m2-hud fuel").call::<()>(0)?;
        }
        // Her cash, whenever the scripts' changes.
        let cash = s.cash.map(|c| c.round() as i64);
        if cash.is_some() && cash != self.told.cash {
            self.told.cash = cash;
            let n = cash.unwrap_or(0) as f64;
            lua.globals().set("__m2_cash", n)?;
            let t = table(
                lua,
                [("uGuid", guid_value(PLAYER)), ("nValue", Value::Number(n))],
            )?;
            fire(lua, "PlayerCashChanged", t)?;
        }
        // Her cash, fuel and stock as the scripts hold them, for the HUD's
        // own `MrxPmc` to answer (the shop's `store` and the PDA's
        // stockpile read them there): its getters answer these.
        let pmc = (s.cash, s.fuel, s.stock.clone());
        if self.told.pmc.as_ref() != Some(&pmc) {
            let stock = lua.create_table()?;
            for (key, count) in &pmc.2 {
                stock.raw_set(key.as_str(), *count)?;
            }
            lua.load(PMC_MIRROR).set_name("=m2-hud pmc").call::<()>((
                pmc.0.unwrap_or(0.0),
                pmc.1.unwrap_or(0.0),
                stock,
            ))?;
            self.told.pmc = Some(pmc);
        }
        // The satellite looks down with north up: its compass reads the
        // camera's heading as the view opens.
        let heading = if s.support.satellite.is_some() {
            0.0
        } else {
            s.heading
        };
        if let Some(screen) = gui_runtime::screen(lua) {
            let mut screen = screen.borrow_mut();
            screen.set_camera_heading(heading);
            screen.set_pad(s.pad || FORCE_PAD.load(Ordering::Relaxed));
            screen.set_key_prompts(s.pause_settings.key_prompts);
        }
        // The keys the texts' control words name, as the bindings are (and
        // again should they change): before any text this frame is set.
        if self.told.key_names.as_ref() != Some(&s.key_names) {
            self.told.key_names = Some(s.key_names.clone());
            // The words the fonts have no picture matched for, as their
            // keys, and what the PC must look at to match them.
            let keyed: Vec<String> = s
                .key_names
                .iter()
                .filter(|(w, _)| gui_runtime::button_glyph(w).is_none())
                .map(|(w, k)| format!("[{w}] as [{k}]"))
                .collect();
            if !keyed.is_empty() {
                eprintln!(
                    "hud text: no button picture matched for {}: on the PC, which of \
                     english_18's button page (pc\\common_18_buttons) glyphs {} (or past \
                     U+E01B) is each",
                    keyed.join(", "),
                    gui_runtime::UNMATCHED_GLYPHS
                        .iter()
                        .map(|c| format!("U+{:04X}", u32::from(*c)))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            if let Some(screen) = gui_runtime::screen(lua) {
                screen
                    .borrow_mut()
                    .set_key_names(s.key_names.iter().cloned());
            }
        }
        // Where she is for the minimap, each frame as the engine does: its
        // handler hands it on to `MinimapUpdate`, with the heading as the
        // rotation (the map turns with the camera).
        if let Some([x, y, z]) = s.position {
            fire(lua, "GuiMinimapUpdate", (x, y, z, s.heading))?;
            // And for the PDA map's own blip of her, which it places by
            // `Object.GetPosition` of her character (`MrxGuiPda`).
            if let Some(me) = self
                .mission
                .world()
                .borrow_mut()
                .objects
                .get_mut(&m2_game::mission::PLAYER)
            {
                *me.position = [x, y, z];
            }
        }
        // Into the vehicle before her health is told, as the health box
        // picks its badge then.
        if self.told.vehicle_templates.as_ref() != Some(&s.vehicle_templates) {
            self.told.vehicle_templates = Some(s.vehicle_templates.clone());
            let mut world = self.mission.world().borrow_mut();
            let labels = s
                .vehicle_templates
                .iter()
                .find_map(|t| world.template_labels.get(&t.to_ascii_lowercase()))
                .cloned()
                .unwrap_or_default();
            if world
                .objects
                .get(&VEHICLE_GUID)
                .is_some_and(|v| v.label_hashes() != labels)
            {
                world.edit_labels(VEHICLE_GUID, |_, hashes| *hashes = labels);
            }
            if let Some(me) = world.objects.get_mut(&m2_game::mission::PLAYER) {
                *me.vehicle = s.in_vehicle.then_some(VEHICLE_GUID);
            }
            self.told.hp = None;
        }
        // From the 360 code (0x8234D888): the health record's own
        // (current, most), the vehicle's in a seat, and whether in one;
        // told as any of them changes.
        let hp = (s.health, s.in_vehicle);
        if self.told.hp != Some(hp) {
            self.told.hp = Some(hp);
            fire(lua, "GuiHealthUpdate", (hp.0[0], hp.0[1], hp.1))?;
        }
        // From the 360 code (0x8234DC78): the ridden vehicle's (current,
        // most) and true, as they change; once more with false as she
        // gets out, the last values kept.
        let vehicle_health = match (s.vehicle_health, self.told.vehicle_health) {
            (Some(h), told) if told != Some((h, true)) => Some((h, true)),
            (None, Some((h, true))) => Some((h, false)),
            _ => None,
        };
        if let Some((h, riding)) = vehicle_health {
            self.told.vehicle_health = Some((h, riding));
            fire(lua, "GuiVehicleHealthUpdate", (h[0], h[1], riding))?;
        }
        // Before the vehicle box hears of the vehicle: it shows the gauge
        // then if disguises work.
        self.mission.world().borrow_mut().vehicle_disguise = s.vehicle_disguise;
        // Told again should its faction change: the scripts may have it
        // only after she is in (ours; the 360 tells it once, as she sits
        // down).
        let vehicle = (s.vehicle.clone(), vehicle_flag(s));
        if self.told.vehicle.as_ref() != Some(&vehicle) {
            let flag = vehicle.1;
            self.told.vehicle = Some(vehicle);
            let mut shown = String::new();
            let (name, faction) = match &s.vehicle {
                Some(label) => {
                    let (name, _) = vehicle_name(label);
                    // The name the game shows, its template's
                    // `LocalizedName` string ("Chopper"), where the
                    // strings hold one; else the label's.
                    let strings = &self.mission.strings().strings;
                    let name = s
                        .vehicle_names
                        .iter()
                        .find_map(|k| strings.get(k).cloned())
                        .unwrap_or(name);
                    shown = format!("{name:?} (label {label:?})");
                    (
                        Value::String(lua.create_string(name)?),
                        flag.map_or(Value::Nil, guid_value),
                    )
                }
                None => (Value::Boolean(false), Value::Nil),
            };
            // From the 360 code (0x82350678): third, whether disguises
            // work for her (disguises on, and her disguise flag 0x40).
            let disguises = s.vehicle_disguise && s.disguise.is_some_and(|d| d.1);
            let heard = gui_runtime::fire(lua, "GuiVehicleNameUpdate", (name, faction, disguises))?;
            if s.vehicle.is_some() {
                let from = match (s.vehicle_faction, flag) {
                    (Some(_), _) => "the scripts",
                    (None, Some(_)) => "its label",
                    (None, None) => "nowhere",
                };
                eprintln!(
                    "hud flags: the vehicle box is told {shown}, faction {} (from {from}), \
                     {heard} handlers",
                    flag_name(flag)
                );
            }
        }
        // The disguise gauge in the vehicle box shows only while disguises
        // work (`Player.GetVehicleDisguise`); the engine tells it how much
        // of her disguise is left and whether it holds.
        if self.told.disguise != Some(s.disguise) {
            self.told.disguise = Some(s.disguise);
            self.mission.world().borrow_mut().disguise = s.disguise;
            if let Some((level, held)) = s.disguise {
                fire(lua, "GuiVehicleDisguiseUpdate", (f64::from(level), held))?;
            }
        }
        // A faction zone's word to the HUD, sent on as the zone's script
        // sent it: the trespass icon by the radar and its map label.
        if self.told.trespass != s.trespass {
            self.told.trespass = s.trespass.clone();
            lua.load(TRESPASS_EVENT)
                .set_name("=m2-hud trespass")
                .call::<()>((s.trespass.inside, s.trespass.faction.clone()))?;
        }
        // The context action in reach, told when it changes, as the engine
        // tells the script.
        if self.told.context_action != s.context_action {
            self.told.context_action = s.context_action.clone();
            context_action(lua, s.context_action.as_deref())?;
        }
        if self.told.action != s.action {
            let old = std::mem::replace(&mut self.told.action, s.action.clone());
            action_message(lua, old.as_ref(), s.action.as_ref())?;
        }
        self.feed_guns(s)?;
        let lua = self.mission.lua();
        // The reticle sits where she aims, as the game's camera tells it.
        let moved = match (self.told.reticle, s.reticle) {
            (Some(Some(a)), Some(b)) => (a[0] - b[0]).abs() + (a[1] - b[1]).abs() > RETICLE_STEP,
            (Some(a), b) => a.is_some() != b.is_some(),
            (None, _) => true,
        };
        if moved {
            self.told.reticle = Some(s.reticle);
            if let Some([x, y]) = s.reticle {
                if let Some(screen) = gui_runtime::screen(lua) {
                    screen.borrow_mut().set_reticle(x, y);
                }
                let t = table(
                    lua,
                    [
                        ("nX", Value::Number(x.into())),
                        ("nY", Value::Number(y.into())),
                    ],
                )?;
                fire(lua, "GuiReticlePositionChange", t)?;
                // The crosshair's short lines take their middle from
                // `Gui.GetReticlePosition` only as `GuiReticleUpdate` is
                // heard, so it is told again with every move. On the 360
                // the reticle stands still at (0, 0.25) (0x8231AAB8) and
                // dot and lines can't part; here it follows her aim, and
                // with an empty gun, whose spread doesn't change, the
                // lines stayed where they were last told (playtest item 50).
                self.told.reticle_values = None;
                let far = (self.told.reticle_logged)
                    .is_none_or(|[a, b]| (a - x).abs() + (b - y).abs() > RETICLE_LOG_STEP);
                if far {
                    self.told.reticle_logged = Some([x, y]);
                    eprintln!("hud: the reticle's dot and lines at ({x:.2}, {y:.2})");
                }
            }
        }
        // From the 360 code (0x8234E060, on fire 0x8234E7D8): seven
        // values, told as any changes:
        // - the standing of who is under the aim: -90 below a relation of
        //   -33 (red), 90 above 33 (blue), else 0 (white), and 0 with no
        //   one (0x82457AE8, 0x822F0A70). The port knows enemies only:
        //   -90 for them, 0 for the rest;
        // - x, y: only while she uses a seat's weapon, where it aims on
        //   the screen; nil on foot (the on-foot crosshair moves by
        //   `GuiReticlePositionChange`);
        // - the spread, width and height alike: max(cone, spread now) x
        //   1.8 radians; nil without a weapon;
        // - the target's health and most, or -1 and -1.
        let values = reticle_values(s);
        // (Only where there is a reticle to colour.)
        let reticle_up = s.seated() && !s.seat_unarmed && s.reticle.is_some();
        let standing = values[0].filter(|_| reticle_up);
        if standing != self.told.seat_standing {
            self.told.seat_standing = standing;
            if let (Some(-90.0), Some((_, hp, most))) = (standing, s.target) {
                eprintln!("hud: from her seat, an enemy under the aim ({hp}/{most}): reticle red");
            }
        }
        if self.told.reticle_values != Some(values) {
            self.told.reticle_values = Some(values);
            let v = |x: Option<f32>| x.map_or(Value::Nil, |x| Value::Number(x.into()));
            fire(
                lua,
                "GuiReticleUpdate",
                (
                    v(values[0]),
                    v(values[1]),
                    v(values[2]),
                    v(values[3]),
                    v(values[4]),
                    v(values[5]),
                    v(values[6]),
                ),
            )?;
        }
        for &(damage, direction) in &s.hurts {
            fire(lua, "GuiPlayerReceiveDamage", (direction, damage))?;
        }
        for m in &s.messages {
            // Worded as `MrxGuiInterface.DisplayObjectiveMessage` words it,
            // from the scripts' own tables: colour, icon, "[objective.
            // Objectiveadded]" and the objective's text id.
            let (text, priority): (Option<String>, Option<mlua::Integer>) = lua
                .load(WORD_MESSAGE)
                .set_name("=m2-hud message")
                .call((m.kind.as_str(), m.icon, m.text.as_str()))?;
            let Some(text) = text else {
                continue;
            };
            let priority = priority.unwrap_or(1);
            let t = table(
                lua,
                [
                    ("sMessage", Value::String(lua.create_string(text)?)),
                    ("nPriority", Value::Integer(priority)),
                    ("nDuration", Value::Number(MESSAGE_SECONDS)),
                    ("bClearBuffer", Value::Boolean(true)),
                    ("bAllowsAppends", Value::Boolean(false)),
                ],
            )?;
            fire(lua, "TextBufferAddMessage", t)?;
        }
        show_notice(
            lua,
            &mut self.told.support_notice,
            s.support_notice.as_ref(),
        )?;
        // The mission's radar regions, put on this radar as the mission
        // put them on its own (`Hud.Radar:AddLineRegion`): the radar's
        // script keeps them (`tRegions`), and they are drawn from there.
        let told = self.told.regions.take().unwrap_or_default();
        for r in told.iter().filter(|r| !s.radar_regions.contains(r)) {
            lua.load(REMOVE_REGION)
                .set_name("=m2-hud region")
                .call::<()>(r.name.as_str())?;
        }
        for r in s.radar_regions.iter().filter(|r| !told.contains(r)) {
            // A region of a layer this view hasn't loaded (a contract's
            // faction zone): taken in, outline and all.
            self.mission.adopt(&r.name);
            let [red, green, blue, alpha] = r.colour;
            lua.load(ADD_REGION)
                .set_name("=m2-hud region")
                .call::<()>((r.name.as_str(), red, green, blue, alpha, r.invert))?;
        }
        self.told.regions = Some(s.radar_regions.clone());
        Ok(())
    }

    /// Tells the gun and explosives boxes and the reticle what she holds,
    /// or in a vehicle what her seat fires, and the rounds of it.
    fn feed_guns(&mut self, s: &HudState) -> mlua::Result<()> {
        let lua = self.mission.lua();
        let holding = s.support.designator.is_some();
        // In a vehicle or at an emplaced gun, the weapon her seat fires,
        // else the vehicle's cannon. One with no `WeaponUI` has no picture to show: her own stays.
        let aboard = s.seat_gun.as_ref().filter(|_| s.seated());
        let seat_gun = aboard.and_then(|g| Some((g, g.ui?)));
        let mg = seat_gun.is_some();
        let cannon = s.in_vehicle && s.cannon.is_some() && !mg;
        // Out of a vehicle, she has her gun in hand again, and the HUD is
        // told so as for a change of gun, and her rounds after it: the
        // gun box (shown by `GuiWeaponEquippedUpdate`) had been shown only
        // once, on the boat at the start, and never again on foot, as no
        // gun was changed after (PC playtest, 2026-10-08).
        self.told.seat(s.seated());
        let gun = s.gun.as_ref().map(|g| g.0);
        // A homing launcher in her hands (not the designator, nor a
        // vehicle's gun): its reticle is the lock-on one.
        let homing_up = s.homing.is_some() && !holding && !cannon && !mg;
        // The laser designator in her hands: its reticle is the laser's.
        let laser_up = s
            .support
            .designator
            .as_deref()
            .is_some_and(|d| d.contains("Laser"));
        if self.told.weapon != Some((s.weapon, holding, cannon, mg))
            || self.told.gun != gun
            || self.told.seat_gun != aboard.map(|g| g.template)
            || self.told.seat_unarmed != s.seat_unarmed
            || self.told.homing_up != homing_up
            || self.told.laser_up != laser_up
        {
            self.told.weapon = Some((s.weapon, holding, cannon, mg));
            self.told.homing_up = homing_up;
            self.told.laser_up = laser_up;
            // The switch itself puts the laser's reticle back to rest.
            self.told.lasing = false;
            self.told.gun = gun;
            self.told.seat_gun = aboard.map(|g| g.template);
            self.told.seat_unarmed = s.seat_unarmed;
            // The vehicle's gun by its own template's name; a tank's cannon
            // has none.
            if let Some(o) = self
                .mission
                .world()
                .borrow_mut()
                .objects
                .get_mut(&CANNON_GUID)
            {
                o.name = seat_gun.map_or_else(String::new, |(g, _)| g.name.clone());
            }
            match aboard {
                Some(g) if g.ui.is_some() => eprintln!(
                    "hud: aboard, the gun box shows {} ({:08x}), {} rounds",
                    g.name, g.template, g.left
                ),
                Some(g) => eprintln!(
                    "hud: aboard, {} ({:08x}) names no WeaponUI: the gun box keeps her own gun",
                    g.name, g.template
                ),
                None if cannon => eprintln!("hud: aboard, the gun box shows the cannon"),
                None if s.seat_unarmed => {
                    eprintln!("hud: aboard, her seat has no weapon: no reticle, no gun in the box");
                }
                None => {}
            }
            // The gun in her rifle's place shows as its `WeaponUI` says,
            // and the gun box names it (playtest 4: her pistol showed the
            // carbine's picture and name, her shotgun the bullets'
            // reticle).
            let (rifle_icon, rifle_reticle, rifle_cross) = match &s.gun {
                Some((_, name, ui)) => {
                    if let Some(o) = self
                        .mission
                        .world()
                        .borrow_mut()
                        .objects
                        .get_mut(&RIFLE_GUID)
                    {
                        o.name.clone_from(name);
                    }
                    // Not aboard with the vehicle's gun up (play of
                    // 2026-12-24: the log named her rifle there).
                    if !mg && !cannon && !s.seat_unarmed {
                        eprintln!(
                            "hud: the gun box shows {name} (icon {:08x}, reticle {:08x}, crosshair {})",
                            ui.icon, ui.reticle, ui.crosshair
                        );
                    }
                    (by_hash(ui.icon), by_hash(ui.reticle), ui.crosshair)
                }
                None => {
                    if let Some(o) = self
                        .mission
                        .world()
                        .borrow_mut()
                        .objects
                        .get_mut(&RIFLE_GUID)
                    {
                        RIFLE_NAME.clone_into(&mut o.name);
                    }
                    (RIFLE_ICON.to_owned(), RIFLE_RETICLE.to_owned(), true)
                }
            };
            let (icon, guid, reticle, crosshair) = match s.weapon {
                Weapon::Rifle => (rifle_icon, RIFLE_GUID, rifle_reticle, rifle_cross),
                Weapon::Rpg => (RPG_ICON.to_owned(), RPG_GUID, RPG_RETICLE.to_owned(), true),
                Weapon::GrenadeLauncher => (
                    LAUNCHER_ICON.to_owned(),
                    LAUNCHER_GUID,
                    LAUNCHER_RETICLE.to_owned(),
                    true,
                ),
            };
            // The designator up in her hands: the gun box names it; the
            // reticle stays the gun's. In a tank, its cannon.
            let (icon, guid, reticle, crosshair) = if let Some((_, ui)) = seat_gun {
                // The seat's weapon as its own `WeaponUI` shows it
                // (playtest 5: a tank's machine gun chosen, the gun box
                // still showed the cannon).
                (
                    by_hash(ui.icon),
                    CANNON_GUID,
                    by_hash(ui.reticle),
                    ui.crosshair,
                )
            } else if cannon {
                (
                    CANNON_ICON.to_owned(),
                    CANNON_GUID,
                    CANNON_RETICLE.to_owned(),
                    false,
                )
            } else if holding {
                (
                    DESIGNATOR_ICON.to_owned(),
                    DESIGNATOR_GUID,
                    reticle,
                    crosshair,
                )
            } else {
                (icon, guid, reticle, crosshair)
            };
            // The weapon's own reticle kinds, where it has a `WeaponUI`
            // record here: the gun in her rifle's place, her seat's weapon.
            let ui_kind = if let Some((_, ui)) = seat_gun {
                Some((ui.reticle_type, ui.health_type))
            } else if cannon || holding || s.weapon != Weapon::Rifle {
                None
            } else {
                s.gun
                    .as_ref()
                    .map(|(_, _, ui)| (ui.reticle_type, ui.health_type))
            };
            // What `MrxGuiHudReticle.HandleReticleGunSwitchEvent` reads:
            // without a type it leaves the reticle as it was. No target
            // health type: that bar shows only on a target. The crosshair
            // for every gun but the cannon (inferred, as the textures are:
            // the tank's none is its own template's).
            // In a seat with no weapon the 360 tells of none: the icon 0,
            // a number, which the gun box takes for no weapon, and the type
            // `None`, which hides the reticle (0x8234F458).
            let t = if s.seat_unarmed {
                let none = Value::String(lua.create_string("None")?);
                table(
                    lua,
                    [
                        ("uNewCurrentGun", Value::Integer(0)),
                        ("sReticleType", none),
                    ],
                )?
            } else {
                table(
                    lua,
                    [
                        ("uNewCurrentGun", Value::String(lua.create_string(&icon)?)),
                        ("uNewCurrentGunGuid", guid_value(guid)),
                        (
                            "sReticleType",
                            Value::String(lua.create_string(reticle_type(
                                homing_up,
                                laser_up,
                                ui_kind.map(|k| k.0),
                            ))?),
                        ),
                        (
                            "uReticleTexture",
                            Value::String(lua.create_string(&reticle)?),
                        ),
                        ("bReticleCrosshair", Value::Boolean(crosshair)),
                    ],
                )?
            };
            // The lock-on frame's size, as wide as the launcher's cone.
            let cone = match seat_gun {
                Some((g, _)) => g.cone,
                None => s.homing_cone.filter(|_| homing_up),
            };
            if let (Value::Table(t), Some(cone)) = (&t, cone) {
                let [w, h] = stinger_frame(cone, s.size[0] / s.size[1].max(1.0));
                t.raw_set("nStingerReticleWidth", w)?;
                t.raw_set("nStingerReticleHeight", h)?;
            }
            // The target-health bar's shape, sent with the record's other
            // fields (360 0x8234F458).
            if let (Value::Table(t), Some((_, health))) = (&t, ui_kind.filter(|_| !s.seat_unarmed))
            {
                t.raw_set("sReticleHealthType", health_type(health))?;
            }
            fire(lua, "GuiWeaponEquippedUpdate", t)?;
        }
        // The lock-on reticle's word, every tick while a lock is coming
        // on a target in view (the script hides it after a tick without).
        if let Some(Some((share, at))) = s.homing.filter(|_| homing_up) {
            let [x, y] = stinger_place(at, s.size[0] / s.size[1].max(1.0));
            let t = table(
                lua,
                [
                    ("nPercent", Value::Number(share.into())),
                    ("nX", Value::Number(x.into())),
                    ("nY", Value::Number(y.into())),
                ],
            )?;
            fire(lua, STINGER_UPDATE, t)?;
        }
        // The laser coming on and going off before its mark is made.
        let lasing = laser_up && s.support.lasing;
        if lasing != self.told.lasing {
            self.told.lasing = lasing;
            fire(lua, LASER_STATE, laser_state(lua, lasing)?)?;
        }
        // Her explosive, as the engine's `GuiWeaponEquippedUpdate` carries it
        // when the equipped explosive changes (360 0x8234F458: its
        // `WeaponUI` icon as `uNewCurrentExplosive`). Until told, the
        // explosive box has no weapon: it never times out and stays up for
        // good, where the footage's sits hidden till the grenades change.
        if self.told.explosive != Some(s.explosive_icon) {
            self.told.explosive = Some(s.explosive_icon);
            let t = explosive_equipped(lua, s.explosive_icon)?;
            fire(lua, "GuiWeaponEquippedUpdate", t)?;
        }
        // Reload or a weapon switch pressed: both ammo boxes up, as the
        // 360's on-foot input sends it (0x824333E0: `GuiShowAmmoCounter`
        // with `bShowGun` and `bShowExplosive` true).
        show_counters(lua, &mut self.told.counters_shown, s.counters_shown)?;
        if s.ammo_shown != self.told.ammo_shown {
            self.told.ammo_shown = s.ammo_shown;
            let t = table(
                lua,
                [
                    ("bShowGun", Value::Boolean(true)),
                    ("bShowExplosive", Value::Boolean(true)),
                ],
            )?;
            fire(lua, "GuiShowAmmoCounter", t)?;
        }
        let mut ammo = ammo(
            s.weapon,
            s.fired,
            s.picked,
            (s.rifle, s.rifle_clip),
            s.launcher,
            seat_gun.map(|(g, _)| g.left).or(s.cannon.map(|c| c.0)),
            s.grenades,
        );
        // No weapon in her seat: no numbers (-1 each, 0x8234D030).
        if s.seat_unarmed {
            ammo[..3].fill(-1);
        }
        if self.told.ammo != Some(ammo) {
            self.told.ammo = Some(ammo);
            let names = [
                "PrimaryClipSize",
                "PrimaryCurrentAmmo",
                "PrimaryStoredAmmo",
                "ExplosivesCurrentAmmo",
                "ExplosivesStoredAmmo",
            ];
            let t = lua.create_table()?;
            for (k, v) in names.iter().zip(ammo) {
                t.raw_set(*k, v)?;
            }
            fire(lua, "GuiAmmoUpdate", t)?;
        }
        Ok(())
    }

    /// Feeds the binocular screen the engine's events, as
    /// `MrxGuiBinoculars` takes them ([`crate::binoculars`]):
    /// `BinocularsEnter` as they come up, `BinocularsUpdate` with the
    /// heading, pitch and zoom while they are up, `BinocularsExit` as they
    /// go down. The faction badge is told a number (none: put away) and the
    /// name under the reticle is not told.
    fn feed_binoculars(&mut self, s: &HudState, log: &mut Vec<String>) -> mlua::Result<()> {
        let lua = self.mission.lua();
        let was = self.told.binoculars;
        if was.is_none() && s.binoculars.is_none() {
            return Ok(());
        }
        let event = |kind: &str| -> mlua::Result<Table> {
            let t = lua.create_table()?;
            t.raw_set("EventType", kind)?;
            t.raw_set("uPlayerGuid", guid_value(PLAYER))?;
            Ok(t)
        };
        match (was, s.binoculars) {
            (None, Some(v)) => {
                let t = event("BinocularsEnter")?;
                t.set("bSniper", v.sniper)?;
                let n = gui_runtime::fire(lua, "BinocularsEnter", t)?;
                log.push(format!("binoculars: up ({n} handlers)"));
            }
            (Some(_), None) => {
                let n = gui_runtime::fire(lua, "BinocularsExit", event("BinocularsExit")?)?;
                log.push(format!("binoculars: down ({n} handlers)"));
            }
            _ => {}
        }
        // Each frame while they are up, as the engine does: the meters'
        // handlers answer only once the frame has closed in
        // (`_FinishEnter` enables them).
        if let Some(v) = s.binoculars {
            let t = event("BinocularsUpdate")?;
            t.set("nCameraHeading", f64::from(v.heading))?;
            t.set("nPitch", f64::from(v.pitch))?;
            t.set("nZoomLevel", f64::from(v.zoom))?;
            // A number puts the badge away, as the 360 sends for none.
            match v.focus.and_then(|f| f.texture) {
                Some(texture) => t.set("FactionTexture", texture)?,
                None => t.set("FactionTexture", 0)?,
            }
            if self.told.binocular_focus != Some(v.focus) {
                self.told.binocular_focus = Some(v.focus);
                log.push(format!("binoculars: on {:?}", v.focus));
            }
            let name = v.focus.and_then(|f| f.name);
            t.set(
                "sFocusName",
                name.map_or_else(String::new, |k| format!("[{k:#010x}]")),
            )?;
            let n = gui_runtime::fire(lua, "BinocularsUpdate", t)?;
            if self.told.binoculars_logged != Some((v.zoom.round() as u8, n)) {
                self.told.binoculars_logged = Some((v.zoom.round() as u8, n));
                // Where the handlers put the meters' pointers: the
                // pointer's middle from its meter's, a share of the
                // meter's length, against the share their sums give.
                let names = gui_runtime::script_names(lua);
                let mut at = Vec::new();
                if let Some(screen) = gui_runtime::screen(lua) {
                    let screen = screen.borrow();
                    for (id, name) in &names {
                        let (across, want) = match name.as_str() {
                            "top pointer" => (true, binoculars::heading_meter(v.heading)),
                            "left pointer" => (false, binoculars::pitch_meter(v.pitch)),
                            "right pointer" => (false, binoculars::zoom_meter(v.zoom)),
                            _ => continue,
                        };
                        let Some(bar) = screen.widget(*id).and_then(|w| w.parent) else {
                            continue;
                        };
                        let (p, b) = (screen.rect(*id), screen.rect(bar));
                        let i = if across { 0 } else { 1 };
                        let mid = |r: [f32; 4]| (r[i] + r[i + 2]) * 0.5;
                        let share = (mid(p) - mid(b)) / (b[i + 2] - b[i]).max(1e-3);
                        at.push(format!("{name} {share:.3} (sums {want:.3})"));
                    }
                }
                log.push(format!(
                    "binoculars: zoom {}x heading {:.1} pitch {:.1} ({n} handlers): {}",
                    v.zoom,
                    v.heading,
                    v.pitch,
                    at.join(", ")
                ));
            }
        }
        self.told.binoculars = s.binoculars;
        Ok(())
    }

    /// Feeds the support: the item onto the support menu (as the contract
    /// gives its free bomb), the menu opened and closed, and the
    /// satellite's view opened, kept in step (time, cost, help, where it
    /// looks) and closed, as the satellite designator drives it. `step` is
    /// the time the scripts are about to be given.
    fn feed_support(&mut self, s: &HudState, step: f64) -> mlua::Result<()> {
        let lua = self.mission.lua();
        let sup = &s.support;
        // Its own box shows the Satellite Guided Bomb when that is all she
        // holds. Anything else she holds is listed by `crate::ui`
        // ([`SupportHud::list`], invented): the box's order and chosen line
        // with several items are its script's, not read yet, and it could
        // point at another item than the one a press calls in.
        let item = sup.satellite_only;
        if self.told.support_item != Some(item) {
            self.told.support_item = Some(item);
            match item {
                Some((n, _)) => lua
                    .load(ADD_FREEBIE)
                    .set_name("=m2-hud support")
                    .call::<()>((SATELLITE_FREEBIE, n))?,
                None => lua
                    .load(REMOVE_FREEBIE)
                    .set_name("=m2-hud support")
                    .call::<()>(SATELLITE_FREEBIE)?,
            }
        }
        if self.told.menu != Some(sup.menu) {
            // Closed as it starts: no need to close it.
            if self.told.menu.is_some() || sup.menu {
                // From the 360 code: the states bus's `SupportMenu` state
                // for her fires `GuiSupportMenuEnter` on `Enter`
                // (0x8234F998) and `GuiGameStateChange` with the state
                // and the transition (0x8234FD98).
                if sup.menu {
                    fire(lua, "GuiSupportMenuEnter", ())?;
                }
                let phase = if sup.menu { "Enter" } else { "Exit" };
                fire(lua, "GuiGameStateChange", ("SupportMenu", phase))?;
            }
            self.told.menu = Some(sup.menu);
        }
        let boxed = sup.menu && item.is_some();
        if self.told.menu_box != boxed {
            self.told.menu_box = boxed;
            lua.load(SUPPORT_MENU)
                .set_name("=m2-hud support menu")
                .call::<()>(boxed)?;
        }
        let open = sup.satellite.is_some();
        if open && !self.told.satellite {
            // The wedges as the play has them, degrees clockwise from
            // the top; free: no cost.
            let sectors = lua.create_table()?;
            for mid in support::SECTORS {
                let (mid, half) = (mid.to_degrees(), support::WEDGE.to_degrees());
                sectors.push(lua.create_sequence_from([mid - half, mid + half])?)?;
            }
            lua.load(SATELLITE_SETUP)
                .set_name("=m2-hud satellite")
                .call::<()>((sectors, 0))?;
        }
        if open != self.told.satellite {
            self.told.satellite = open;
            if !open {
                lua.load(SATELLITE_DONE)
                    .set_name("=m2-hud satellite done")
                    .exec()?;
            }
            // As `MrxGuiManager.ToggleSatellite(player, open, "pmc")`
            // sends it: the minigame on, not the advanced view.
            let t = table(
                lua,
                [
                    (
                        "EventType",
                        Value::String(lua.create_string("SatelliteStateChange")?),
                    ),
                    ("uPlayerGuid", guid_value(PLAYER)),
                    ("bActivate", Value::Boolean(open)),
                    ("bAdvanced", Value::Boolean(false)),
                    ("bMinigame", Value::Boolean(true)),
                ],
            )?;
            fire(lua, "SatelliteStateChange", t)?;
            if !open {
                lua.globals().raw_set("__m2_hud_view", Value::Nil)?;
                lua.load(SATELLITE_WHEEL)
                    .set_name("=m2-hud wheel")
                    .call::<()>(())?;
            }
        }
        if let Some((middle, seconds, cost)) = sup.satellite {
            lua.globals().raw_set(
                "__m2_hud_view",
                lua.create_sequence_from(middle.to_array())?,
            )?;
            // The view's clock adds the step as the scripts run.
            lua.load(SATELLITE_FEED)
                .set_name("=m2-hud satellite")
                .call::<()>((f64::from(seconds) - step, f64::from(cost) * 1000.0))?;
            // What is under the crosshair, as the engine tells the view
            // each frame: nothing yet (no name, no faction), which blanks
            // the readout and puts the faction's badge away.
            fire(lua, "SatelliteTargetUpdate", lua.create_table()?)?;
        }
        // The tutorial box: the mission's line; with none, the satellite's
        // help while its view is open.
        let tutorial = match (&s.tutorial, sup.satellite, &sup.wheel) {
            (Some(line), _, _) => Some(line.clone()),
            (None, Some(_), Some(_)) => Some(WHEEL_HELP.to_owned()),
            (None, Some(_), None) => Some(VIEW_HELP.to_owned()),
            (None, None, _) => None,
        };
        // Never up yet: nothing to put away (putting it away starts its
        // closing, whose end would fold up the next line's header).
        if self.told.tutorial.clone().flatten() != tutorial {
            lua.load(TUTORIAL)
                .set_name("=m2-hud tutorial")
                .call::<()>(tutorial.as_deref())?;
            self.told.tutorial = Some(tutorial);
        }
        Ok(())
    }

    /// The gun box as the scripts left it, logged as it changes: each
    /// widget showing one of the guns' icons (the box's picture of the
    /// gun in hand), with whatever of it and its parents keeps it from
    /// drawing (hidden, asleep, inactive, see-through), on foot or in a
    /// vehicle. Tells a PC run what keeps the box away on foot, should it
    /// still be.
    fn gun_box(&mut self, s: &HudState, log: &mut Vec<String>) {
        let Some(screen) = gui_runtime::screen(self.mission.lua()) else {
            return;
        };
        let screen = screen.borrow();
        let icons = [
            RIFLE_ICON,
            RPG_ICON,
            LAUNCHER_ICON,
            DESIGNATOR_ICON,
            CANNON_ICON,
        ];
        let mut seen: Vec<String> = screen
            .widgets()
            .filter_map(|(id, w)| {
                let icon = w.texture.as_deref()?;
                icons.iter().any(|i| icon.eq_ignore_ascii_case(i)).then(|| {
                    let mut kept = Vec::new();
                    let mut at = Some(id);
                    // Up the parents (bounded, should one point back down).
                    for _ in 0..64 {
                        let Some(i) = at else { break };
                        let Some(x) = screen.widget(i) else {
                            kept.push(format!("{i} gone"));
                            break;
                        };
                        let flags: String = [
                            (!x.visible, " hidden"),
                            (x.sleeping, " asleep"),
                            (x.inactive, " inactive"),
                            (x.colour[3] <= 0.0, " clear"),
                        ]
                        .iter()
                        .filter(|(on, _)| *on)
                        .map(|(_, f)| *f)
                        .collect();
                        if !flags.is_empty() {
                            kept.push(format!("{i} {:?}{flags}", x.name));
                        }
                        at = x.parent;
                    }
                    format!(
                        "{id} {icon} {}",
                        if kept.is_empty() {
                            "shown".to_owned()
                        } else {
                            format!("kept by {}", kept.join(", "))
                        }
                    )
                })
            })
            .collect();
        seen.sort();
        let line = format!(
            "{}: {}",
            if s.in_vehicle {
                "in a vehicle"
            } else {
                "on foot"
            },
            if seen.is_empty() {
                "no gun icon widget".to_owned()
            } else {
                seen.join("; ")
            }
        );
        if line != self.told.gun_box {
            log.push(format!("gun box: {line}"));
            self.told.gun_box = line;
        }
    }

    /// Poses the timing wheel's widgets as the play has the wheel, after
    /// the scripts have stepped (see [`SATELLITE_WHEEL`]). What it found,
    /// with the overlay's and the minigame's flags, goes in the log as
    /// that changes: the wheel can be posed and still not drawn.
    fn pose_wheel(&mut self, s: &HudState, log: &mut Vec<String>) -> mlua::Result<()> {
        if s.support.satellite.is_none() {
            return Ok(());
        }
        let lua = self.mission.lua();
        let call = lua.load(SATELLITE_WHEEL).set_name("=m2-hud wheel");
        let (found, overlay, minigame): (Option<String>, Option<u32>, Option<u32>) =
            match &s.support.wheel {
                Some(w) => {
                    let inside = support::sector(w.angle).map(|i| i + 1);
                    call.call((w.size, w.angle.to_degrees(), inside, w.mark))?
                }
                None => call.call(())?,
            };
        let flags = |id: Option<u32>| {
            let screen = gui_runtime::screen(lua)?;
            let screen = screen.borrow();
            let w = screen.widget(id?)?;
            Some(format!(
                "{} visible {} asleep {} inactive {}",
                id?, w.visible, w.sleeping, w.inactive
            ))
        };
        let seen = format!(
            "{}; overlay {}; minigame {}",
            found.as_deref().unwrap_or("nothing"),
            flags(overlay).unwrap_or_else(|| "-".to_owned()),
            flags(minigame).unwrap_or_else(|| "-".to_owned()),
        );
        if seen != self.wheel_seen {
            log.push(format!("wheel: {seen}"));
            self.wheel_seen = seen;
        }
        Ok(())
    }

    /// The zones the radar's script holds (`tRegions` of the
    /// `MinimapFlash` widget's object), with their outlines from the
    /// world's regions.
    fn zones(&self, names: &BTreeMap<u32, String>) -> Vec<Zone> {
        let Some((&flash, _)) = names.iter().find(|(_, n)| *n == "MinimapFlash") else {
            return Vec::new();
        };
        let held: Vec<(Value, String, f64, bool)> = self
            .mission
            .lua()
            .load(RADAR_ZONES)
            .set_name("=m2-hud zones")
            .call::<Vec<Table>>(flash)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|t| {
                Some((
                    t.get("uGuid").ok()?,
                    t.get("sColor").ok()?,
                    t.get("nAlpha").ok()?,
                    t.get("bInvert").unwrap_or(false),
                ))
            })
            .collect();
        let world = self.mission.world().borrow();
        held.into_iter()
            .filter_map(|(guid, colour, alpha, invert)| {
                let guid = as_guid(&guid)?;
                let region = world.regions.get(&guid)?;
                let at = world.objects.get(&guid)?;
                let rgb = u32::from_str_radix(colour.trim_start_matches("0x"), 16).ok()?;
                Some(Zone::new(
                    region,
                    *at.position,
                    at.yaw,
                    rgb,
                    alpha as f32,
                    invert,
                ))
            })
            .collect()
    }

    /// The quads of one draw item; textures they use go in `want`.
    fn prims(&self, item: &DrawItem, state: &HudState, out: &mut Vec<Prim>, want: &mut Vec<u32>) {
        match item {
            DrawItem::Quad {
                texture,
                uv,
                colour,
                rect,
                rotation,
                pie,
                ..
            } => {
                let hash = texture_hash(texture);
                want.push(hash);
                match pie {
                    Some(pie) => out.extend(wedge(hash, *rect, *uv, *colour, *rotation, *pie)),
                    None => out.push(quad(Some(hash), *rect, *uv, *colour, *rotation)),
                }
            }
            DrawItem::Fill { colour, rect, .. } => {
                out.push(quad(None, *rect, [0.0, 0.0, 1.0, 1.0], *colour, 0.0));
            }
            DrawItem::Text {
                font,
                spans,
                rect,
                size,
                colour,
                justification,
                reveal,
                ..
            } => {
                if let Some(f) = self.fonts.get(&font.to_ascii_lowercase()) {
                    let look = Look {
                        colour: *colour,
                        justify: *justification,
                        reveal: *reveal,
                    };
                    text(f, spans, *rect, *size, look, out, want);
                }
            }
            DrawItem::Minimap {
                rect,
                player,
                rotation,
                range,
                ..
            } => {
                if let Some(player) = player {
                    let view = MapView {
                        rect: *rect,
                        player: *player,
                        heading: *rotation,
                        range: range.unwrap_or(DEFAULT_RANGE),
                    };
                    let route = Route {
                        ahead: self.gps.ahead(),
                        flow: self.gps.flow(),
                    };
                    let drawn = minimap(&view, state, &self.zones, &self.roads, &route, out, want);
                    if (drawn > 0) != (self.gps_drawn.replace(drawn) > 0) {
                        eprintln!(
                            "gps: the minimap draws {drawn} pieces of the route's {} points, \
                             {:.0} m to the rim, her at [{:.0}, {:.0}], heading {:.0}",
                            route.ahead.len(),
                            view.range,
                            player[0],
                            player[2],
                            view.heading
                        );
                    }
                }
            }
            DrawItem::Flash { widget, rect, .. } => {
                if let Some(m) = self.flash.get(widget) {
                    // Every movie's stage is stretched over its widget's
                    // box ([`flash_prims`]), the pause menu's 850 x 720
                    // across the whole 1280 x 720 picture as the PC
                    // footage shows.
                    m.drawn.set(Some(*rect));
                    flash_prims(m, &self.movies.borrow(), *rect, out, want);
                }
            }
            // Not drawn yet (see the module docs).
            DrawItem::Movie { .. } => {}
        }
    }
}

/// The widget a draw item belongs to.
fn widget_of(item: &DrawItem) -> u32 {
    match item {
        DrawItem::Quad { widget, .. }
        | DrawItem::Fill { widget, .. }
        | DrawItem::Text { widget, .. }
        | DrawItem::Flash { widget, .. }
        | DrawItem::Minimap { widget, .. }
        | DrawItem::Movie { widget, .. } => *widget,
    }
}

/// The reticle's widgets: those named for it, and everything under them.
/// `names` are the scripts' names ([`gui_runtime::script_names`]): the
/// reticle module's layout names its root "reticle", and the stinger's and
/// laser's "Stinger Reticle" and "Laser Reticle".
fn reticle_widgets(screen: &gui_runtime::Screen, names: &BTreeMap<u32, String>) -> HashSet<u32> {
    widgets_under(screen, names, |n| {
        n.to_ascii_lowercase().contains("reticle")
    })
}

/// The widgets with a name `pick` picks, and everything under them.
/// `names` are the scripts' names ([`gui_runtime::script_names`]),
/// before the natives' own.
fn widgets_under(
    screen: &gui_runtime::Screen,
    names: &BTreeMap<u32, String>,
    pick: impl Fn(&str) -> bool,
) -> HashSet<u32> {
    let named = |id: u32| {
        let name = names
            .get(&id)
            .map(String::as_str)
            .or_else(|| screen.widget(id).map(|w| w.name.as_str()))
            .unwrap_or_default();
        pick(name)
    };
    widgets_below(screen, named)
}

/// The widgets `pick` picks by id, and everything under them.
fn widgets_below(screen: &gui_runtime::Screen, named: impl Fn(u32) -> bool) -> HashSet<u32> {
    screen
        .widgets()
        .map(|(id, _)| id)
        .filter(|&id| {
            let mut at = Some(id);
            // Up the parents (bounded, should a parent point back down).
            for _ in 0..64 {
                match at {
                    Some(a) if named(a) => return true,
                    Some(a) => at = screen.widget(a).and_then(|w| w.parent),
                    None => return false,
                }
            }
            false
        })
        .collect()
}

/// Whether any of the text `items` of the widgets `held` says something
/// (not only spaces).
fn says_something(items: &[DrawItem], held: &HashSet<u32>) -> bool {
    items.iter().any(|i| {
        matches!(i, DrawItem::Text { widget, text, .. }
            if held.contains(widget) && !text.trim().is_empty())
    })
}

/// The point a probe's variable (`M2_HUD_PROBE=x,y`) names, if set.
fn probe_point(var: &str) -> Option<[f32; 2]> {
    let v = std::env::var(var).ok()?;
    let (x, y) = v.split_once(',')?;
    Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
}

/// A draw item's box (screen points).
fn rect_of(item: &DrawItem) -> [f32; 4] {
    match item {
        DrawItem::Quad { rect, .. }
        | DrawItem::Fill { rect, .. }
        | DrawItem::Text { rect, .. }
        | DrawItem::Flash { rect, .. }
        | DrawItem::Minimap { rect, .. }
        | DrawItem::Movie { rect, .. } => *rect,
    }
}

/// Whether `item`'s box (unturned) holds the point `at`.
fn holds(item: &DrawItem, [x, y]: [f32; 2]) -> bool {
    let r = rect_of(item);
    (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y)
}

/// Of the items `drew`, the minimaps and whatever else lies over the whole
/// middle of one (the middle half of its box each way); empty with no
/// minimap drawn.
fn minimap_stack<'a>(drew: &[&'a DrawItem]) -> Vec<&'a DrawItem> {
    let middles: Vec<[[f32; 2]; 2]> = drew
        .iter()
        .filter(|i| matches!(i, DrawItem::Minimap { .. }))
        .map(|i| {
            let [x0, y0, x1, y1] = rect_of(i);
            let (w, h) = ((x1 - x0) / 4.0, (y1 - y0) / 4.0);
            [[x0 + w, y0 + h], [x1 - w, y1 - h]]
        })
        .collect();
    drew.iter()
        .filter(|i| middles.iter().any(|m| holds(i, m[0]) && holds(i, m[1])))
        .copied()
        .collect()
}

/// The HUD probe's line for `item`: what it draws (the texture, or the
/// font and text), its box, and its widget up through the parents, each
/// by id and name, with the flags that keep it from drawing.
fn probe_line(
    screen: &gui_runtime::Screen,
    names: &BTreeMap<u32, String>,
    item: &DrawItem,
) -> String {
    let what = match item {
        DrawItem::Quad { texture, .. } => format!("quad {texture}"),
        DrawItem::Fill { colour, .. } => format!("fill {colour:.2?}"),
        DrawItem::Text { font, text, .. } => format!("text {font} {text:?}"),
        DrawItem::Flash { swf, .. } => format!("flash {swf:?}"),
        DrawItem::Minimap { .. } => "minimap".to_owned(),
        DrawItem::Movie { file, .. } => format!("movie {file:?}"),
    };
    let mut chain = Vec::new();
    let mut at = Some(widget_of(item));
    // Up the parents (bounded, should a parent point back down).
    for _ in 0..64 {
        let Some(id) = at else { break };
        let w = screen.widget(id);
        let name = names
            .get(&id)
            .map(String::as_str)
            .or_else(|| w.map(|w| w.name.as_str()))
            .unwrap_or_default();
        let flags = w.map_or_else(
            || " gone".to_owned(),
            |w| {
                [
                    (!w.visible, " hidden"),
                    (w.sleeping, " asleep"),
                    (w.inactive, " inactive"),
                ]
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, f)| *f)
                .collect()
            },
        );
        chain.push(format!("{id} {name:?}{flags}"));
        at = w.and_then(|w| w.parent);
    }
    format!("{what} at {:.0?}: {}", rect_of(item), chain.join(" < "))
}

/// Clip, in the clip, stored, grenades, grenades stored: as
/// `GuiAmmoUpdate` takes them. The rifle's are the play's (`rifle`: in
/// the clip, stored, and the clip of the gun in her hands: the shotgun's
/// own, not the carbine's 30, or its full clip reads as low and its count
/// flashes red, playtest 5). Rockets picked up add to their store; they count
/// down from that and, run out, start again full. The grenade launcher's
/// are its own (`launcher`: in the clip, stored). In
/// a vehicle, the rounds of its cannon or of her seat's weapon (`aboard`)
/// count down alone: no clip (0) and no store (-1), as the engine sends a
/// gun without either, for which the gun box shows the one number (its
/// `Unreloadable Ammo`, as the footage's "40").
fn ammo(
    weapon: Weapon,
    fired: Fired,
    picked: Picked,
    (rifle, rifle_clip): (Rounds, u32),
    launcher: Option<Rounds>,
    aboard: Option<u32>,
    grenades: u32,
) -> [i64; 5] {
    if let Some(left) = aboard {
        return [0, i64::from(left), -1, i64::from(grenades), 0];
    }
    let ammo = match weapon {
        Weapon::Rifle => [rifle_clip, rifle.clip, rifle.stored, grenades, 0],
        Weapon::Rpg => {
            let stock = RPG_STORED + picked.rockets;
            [1, 1, stock - fired.rockets % stock, grenades, 0]
        }
        Weapon::GrenadeLauncher => {
            let r = launcher.unwrap_or_default();
            [
                Weapon::GrenadeLauncher.clip(),
                r.clip,
                r.stored,
                grenades,
                0,
            ]
        }
    };
    ammo.map(i64::from)
}

/// `GuiReticleUpdate`'s seven values for `s` (see [`Thread::feed`]): the
/// standing, x, y, the spread twice, the target's health and most.
pub(crate) fn reticle_values(s: &HudState) -> [Option<f32>; 7] {
    let (standing, hp, most) = match s.target {
        Some((kind, hp, most)) => (if kind < 0 { -90.0 } else { 0.0 }, hp as f32, most as f32),
        None => (0.0, -1.0, -1.0),
    };
    let at = s.reticle.filter(|_| s.seated());
    [
        Some(standing),
        at.map(|a| a[0]),
        at.map(|a| a[1]),
        s.spread,
        s.spread,
        Some(hp),
        Some(most),
    ]
}

/// How often, in seconds of play, the events the HUD was told are written
/// to the log (`hud events at ..`), for comparing runs.
const EVENTS_LOG_EVERY: f64 = 30.0;

fn fire(lua: &Lua, event: &str, args: impl IntoLuaMulti) -> mlua::Result<()> {
    gui_runtime::fire(lua, event, args).map(|_| ())
}

/// The engine's word to the lock-on reticle (the layout's `Stinger
/// Reticle`, `MrxGuiHudReticle.HandleStingerReticleDataUpdate`).
///
/// From the 360 code: the homing lock update (`0x82294318`) sends it for
/// a local player's weapon through `0x822956C0`, with `nPercent` (how far
/// the lock has come: 1 less the time left over the weapon's
/// `LockOnTime`) and, when the target's place projects onto the screen
/// (`0x821B9DE0`), `nX` and `nY`; also the player's guid, left out here
/// (the handler does not read it).
///
/// From the script (data): above 0 the target box shows at (`nX`, `nY`),
/// flashing every 0.15 s, every 0.01 s from 0.75, and steady in the
/// lock colour with the targeting sound stopped at 1; a tick without the
/// event hides it.
const STINGER_UPDATE: &str = "StingerReticleUpdate";

/// `GuiWeaponEquippedUpdate`'s `sReticleType`. From the 360 code
/// (`0x8234F458`): by the weapon's `WeaponUI` `ReticleType`, 1 `Homing`,
/// 3 `Laser`, 4 `None`, anything else `Normal`. `data` is that field
/// where the weapon up has its record here; the laser designator and the
/// launcher, which the HUD shows from constants, are told by `laser` and
/// `homing` (from the data their types are 3 and, for the Stinger, 1).
fn reticle_type(homing: bool, laser: bool, data: Option<u32>) -> &'static str {
    match data {
        _ if laser => "Laser",
        _ if homing => "Homing",
        Some(1) => "Homing",
        Some(3) => "Laser",
        Some(4) => "None",
        _ => "Normal",
    }
}

/// The engine's default camera field of view, radians (360 `0x821B6148`).
const DEFAULT_CAMERA_FOV: f32 = 0.959_749_94;

/// `GuiWeaponEquippedUpdate`'s `nStingerReticleWidth` and `...Height` for
/// a homing weapon whose lock cone is `cone` degrees, on a screen `aspect`
/// wide for its height.
///
/// From the 360 code (`0x8234F458`): the points tan(cone) x 10 to the
/// side and above, 10 ahead, go through the default camera's projection
/// (`0x8234EF98`: half width at distance 1 = tan(fov x 0.75 x aspect / 2)
/// with fov 0.95975 rad, half height that over the aspect); each one's
/// place on the screen (-1 to 1) times the screen's width or height is
/// the size. So the frame is as wide as the cone. The script hands them
/// to `SetStingerReticleDimensions`.
///
/// The 360's sizes are screen pixels: the screen's width and height in
/// that sum are a viewport's, in pixels, and the script sets the frame
/// with `SetCorrectedLocation` (corrected boxes are screen pixels; the
/// widget correction `0x82390550` scales a box's size by the screen's
/// height over 480). The port's widgets keep virtual units and scale them
/// by that same height factor when drawing, so the sizes are given here
/// as pixels over it: a share of the width times 480 x aspect, a share of
/// the height times 480. The frame comes out as wide as it is high.
fn stinger_frame(cone: f32, aspect: f32) -> [f32; 2] {
    let half_width = (DEFAULT_CAMERA_FOV * 0.75 * aspect / 2.0).tan();
    let half_height = half_width / aspect;
    let reach = cone.to_radians().tan();
    [
        reach / half_width * 480.0 * aspect,
        reach / half_height * 480.0,
    ]
}

/// `GuiWeaponEquippedUpdate`'s `sReticleHealthType`, by the record's
/// `ReticleHealthType` (the same builder): 1 the straight bar, anything
/// else the curved one.
fn health_type(data: u32) -> &'static str {
    if data == 1 {
        "straight (bottom)"
    } else {
        "curved"
    }
}

/// The engine's word to the laser designator's reticle (the layout's
/// `Laser Reticle`, `MrxGuiHudReticle.HandleLaserReticleStateChangeEvent`).
///
/// From the 360 code (the designator's update, `0x823911F0`): as the
/// laser comes on it sends `bActive` true with `nTime` 1.0; as it goes
/// off with its mark not made yet, `bActive` false; when the mark is
/// made it sends nothing (the weapon switch that follows resets the
/// reticle). Both carry the player's guid, left out here.
///
/// From the script (data): active, the reticle's four arcs play and its
/// arrow turns once every `nTime` seconds; otherwise it snaps to rest.
const LASER_STATE: &str = "LaserState";

/// [`LASER_STATE`]'s table.
fn laser_state(lua: &Lua, active: bool) -> mlua::Result<Value> {
    let t = lua.create_table()?;
    t.raw_set("bActive", active)?;
    if active {
        t.raw_set("nTime", 1.0)?;
    }
    Ok(Value::Table(t))
}

/// A screen point (x right, y up, -1 to 1) as the lock-on reticle's `nX`
/// and `nY` on a screen `aspect` wide for its height: the script puts
/// the target box's middle there (`SetLocation`).
///
/// From the 360 code: the script turns the box's resolution correction
/// off (`SetWidgetUseResolutionCorrection`), and the widget correction
/// (`0x82390550`) then leaves such a widget's place as it is given, in
/// screen pixels, scaling only its size. So the engine's `nX` and `nY`
/// are pixels. The port draws the box through its parent's centred
/// correction (virtual units times the screen's height over 480, centred
/// on the screen), so the same pixel is given here in those units: 320
/// plus x times 240 times the aspect, and 240 less y times 240.
fn stinger_place([x, y]: [f32; 2], aspect: f32) -> [f32; 2] {
    [320.0 + x * 240.0 * aspect, (1.0 - y) * 240.0]
}

/// The engine's word to put every counter of the HUD up for a while.
///
/// From the 360 code: the player's input update shared by the on-foot and
/// the vehicle controls (`0x8242E7A0`) sends an event of this type alone
/// (no fields but the player) when either of two of its input bits (2 and
/// 4) is newly pressed; the bit beside them (8) sends `TogglePDA`. From
/// the data, the game's control layout gives the d-pad's up and down as
/// "cash & fuel" in a vehicle and as the support's on foot; that these are
/// the two bits is inferred from that, not read from the pad's table.
///
/// From the scripts: the health counter (`HandleShowHealthEvent`) and the
/// others bound to it show themselves and fade as after a change.
pub const SHOW_ALL_COUNTERS: &str = "ShowAllCounters";

/// Fires [`SHOW_ALL_COUNTERS`] once if requests came since `told`
/// (however many: one press, one event), and notes them told.
fn show_counters(lua: &Lua, told: &mut u32, asked: u32) -> mlua::Result<()> {
    if *told != asked {
        *told = asked;
        eprintln!("hud: all counters asked up ({asked})");
        fire(lua, SHOW_ALL_COUNTERS, ())?;
    }
    Ok(())
}

/// Puts a support call's refusal in the message box once (`told`: the last
/// shown). Unlike an objective's message it clears nothing out of the box:
/// a contract may be waiting for the message there to end.
fn show_notice(lua: &Lua, told: &mut u32, notice: Option<&(u32, String)>) -> mlua::Result<()> {
    let Some((n, line)) = notice.filter(|(n, _)| *n != *told) else {
        // A new game counts its refusals from the start again.
        if notice.is_none() {
            *told = 0;
        }
        return Ok(());
    };
    *told = *n;
    let t = table(
        lua,
        [
            ("sMessage", Value::String(lua.create_string(line)?)),
            ("nPriority", Value::Integer(1)),
            ("nDuration", Value::Number(MESSAGE_SECONDS)),
            ("bClearBuffer", Value::Boolean(false)),
            ("bAllowsAppends", Value::Boolean(false)),
        ],
    )?;
    fire(lua, "TextBufferAddMessage", t)
}

/// The explosive half of `GuiWeaponEquippedUpdate` (360 0x8234F458, its
/// flag 0x20): the explosive's icon alone, so the gun box and the reticle,
/// which find no `uNewCurrentGun`, are left as they were.
/// `MrxGuiHudAmmoCountersNew.HandleExplosiveSwitchEvent` gives the box a
/// weapon for a string here; from then its counter shows 3 s after each
/// change and fades over 1 s (`_SetUpFadeBehavior`, `_ShowForDuration`).
/// `icon`: the C4's, the mine's or the smoke's own; `None`, the grenade's.
fn explosive_equipped(lua: &Lua, icon: Option<u32>) -> mlua::Result<Value> {
    let icon = icon.map_or_else(|| GRENADE_ICON.to_owned(), by_hash);
    table(
        lua,
        [(
            "uNewCurrentExplosive",
            Value::String(lua.create_string(icon)?),
        )],
    )
}

fn table<const N: usize>(lua: &Lua, fields: [(&str, Value); N]) -> mlua::Result<Value> {
    let t = lua.create_table()?;
    for (k, v) in fields {
        t.raw_set(k, v)?;
    }
    Ok(Value::Table(t))
}

/// A rectangle's quad, turned `degrees` clockwise about its centre.
fn quad(texture: Option<u32>, r: [f32; 4], uv: [f32; 4], colour: [f32; 4], degrees: f32) -> Prim {
    let corners = [[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]];
    let corners = if degrees == 0.0 {
        corners
    } else {
        let (s, c) = degrees.to_radians().sin_cos();
        let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
        corners.map(|[x, y]| {
            let (dx, dy) = (x - cx, y - cy);
            // y grows down the screen: this turns clockwise.
            [cx + dx * c - dy * s, cy + dx * s + dy * c]
        })
    };
    Prim {
        texture,
        corners,
        uv: [
            [uv[0], uv[1]],
            [uv[2], uv[1]],
            [uv[2], uv[3]],
            [uv[0], uv[3]],
        ],
        colour,
        multiply: false,
        clamp: false,
    }
}

/// The minimap as the scripts set it up: its circle on screen, where she
/// is, the camera's heading (the map turns with it: ahead is up) and the
/// metres to the rim.
struct MapView {
    rect: [f32; 4],
    player: [f32; 3],
    heading: f32,
    range: f32,
}

impl MapView {
    fn centre(&self) -> [f32; 2] {
        [
            (self.rect[0] + self.rect[2]) / 2.0,
            (self.rect[1] + self.rect[3]) / 2.0,
        ]
    }

    fn radius(&self) -> f32 {
        (self.rect[2] - self.rect[0]) / 2.0
    }

    /// Where world `(x, z)` shows: on screen, and whether inside the rim.
    fn screen(&self, x: f32, z: f32) -> ([f32; 2], bool) {
        let (s, c) = self.heading.to_radians().sin_cos();
        // Heading grows turning left: ahead is (sin h, cos h), right is
        // (-cos h, sin h).
        let (dx, dz) = (x - self.player[0], z - self.player[2]);
        let ahead = dx * s + dz * c;
        let right = -dx * c + dz * s;
        let k = self.radius() / self.range;
        let [cx, cy] = self.centre();
        (
            [cx + right * k, cy - ahead * k],
            ahead.hypot(right) <= self.range,
        )
    }

    /// Which way the world direction (`dx`, `dz`) points on the map,
    /// degrees clockwise from straight up (as [`Self::screen`] lays it).
    fn bearing(&self, dx: f32, dz: f32) -> f32 {
        let (s, c) = self.heading.to_radians().sin_cos();
        let ahead = dx * s + dz * c;
        let right = -dx * c + dz * s;
        right.atan2(ahead).to_degrees()
    }

    /// The world `(x, z)` that shows at `angle` degrees clockwise from
    /// straight up, `along` (0..=1) of the way to the rim.
    fn world(&self, angle: f32, along: f32) -> [f32; 2] {
        let (hs, hc) = self.heading.to_radians().sin_cos();
        let (s, c) = angle.to_radians().sin_cos();
        let (ahead, right) = (c * along * self.range, s * along * self.range);
        [
            self.player[0] + ahead * hs - right * hc,
            self.player[2] + ahead * hc + right * hs,
        ]
    }
}

/// The radar's map, island-wide as [`MAP_TEXTURE`] is laid (and as many
/// pixels across): the sea where the low-resolution terrain lies under
/// `sea_level`, the land clear (see [`m2_assets::minimap`]). With it the
/// island's roads, those [`MAP_TEXTURE`] shows grey paved.
fn radar_map(
    assets: &mut AssetSource<BufReader<File>>,
    sea_level: f32,
) -> Result<(Image, Vec<Road>), String> {
    let texture = assets
        .texture(name_hash(MAP_TEXTURE), MAX_TEXTURE)
        .map_err(|e| e.to_string())?;
    let rgba = texture.mips.first().ok_or("no mips")?;
    let (width, height) = (texture.width as usize, texture.height as usize);
    if let Some(map) = movie_map(assets) {
        return Ok((
            Image {
                width: texture.width,
                height: width as u32,
                rgba: map.image(width, ISLAND),
            },
            map.roads,
        ));
    }
    let index = WorldIndex::build(assets).map_err(|e| e.to_string())?;
    let mut heights = Heights::new(width, ISLAND);
    for (&hash, centre) in &index.tiles {
        let data = assets
            .asset(hash, LOW_RES_TYPE)
            .map_err(|e| e.to_string())?;
        let tile = LowResTile::parse(&data).map_err(|e| format!("tile {hash:08x}: {e}"))?;
        heights.add_tile(&tile, centre.to_array());
    }
    let pixel = |p: [f32; 2]| {
        let [u, v] = map_uv(p);
        let (x, y) = ((u * width as f32).floor(), (v * height as f32).floor());
        (x >= 0.0 && y >= 0.0 && (x as usize) < width && (y as usize) < height).then(|| {
            let i = (y as usize * width + x as usize) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        })
    };
    let roads = road_network(assets)?
        .into_iter()
        .map(|points| {
            let paved = minimap::paved_share(&points, pixel) >= minimap::PAVED_SHARE;
            Road::new(points, paved)
        })
        .collect();
    Ok((
        Image {
            width: texture.width,
            height: width as u32,
            rgba: minimap::radar_map(&heights, sea_level),
        },
        roads,
    ))
}

/// The pause menu's movie, read from the install (for tests driving it).
#[cfg(test)]
pub fn pause_library(install: &Install) -> Option<Rc<flash::Library>> {
    let f = File::open(install.data.join("vz.wad")).ok()?;
    let mut assets = AssetSource::new(BufReader::new(f)).ok()?;
    let data = assets.asset(name_hash(PAUSE_MOVIE), MOVIE_TYPE).ok()?;
    Some(Rc::new(flash::Library::new(&movie_from_asset(&data).ok()?)))
}

/// The radar movie's own map (see [`minimap::MovieMap`]), if it reads.
fn movie_map(assets: &mut AssetSource<BufReader<File>>) -> Option<minimap::MovieMap> {
    let data = assets.asset(name_hash(RADAR_MOVIE), MOVIE_TYPE).ok()?;
    let lib = flash::Library::new(&movie_from_asset(&data).ok()?);
    let (shape, mesh) = minimap::roads_shape(&lib)?;
    Some(minimap::MovieMap::new(shape, mesh))
}

/// How dark the scene goes behind the PDA (the black's alpha): the
/// footage's scene shows at about a quarter of its brightness round it.
const PDA_DIM: f32 = 0.85;
/// The PDA's Flash movies, in the order drawn: its frame and tabs
/// (`topbar.gfx`), then its map screen (`map.gfx`), the first screen it
/// opens on.
const PDA_MOVIES: [&str; 2] = ["topbar", "map"];

/// Flash movies the HUD draws natively instead.
const NATIVE_MOVIES: [&str; 1] = ["minimap"];

/// The movie of Scaleform's font library, which the movies' text fields
/// take their fonts from.
const FONT_LIBRARY: &str = "gfxfontlib";

/// The game's font movies (see `m2_assets::flash::text`).
const FONT_MOVIES: [&str; 4] = [
    "_normal_font",
    "_bold_font",
    "_italic_font",
    "_bold_italic_font",
];

/// The archive's Flash movies, read once each.
struct Movies {
    assets: AssetSource<BufReader<File>>,
    /// By name (see [`movie_name`]); None if missing or unreadable.
    libraries: HashMap<String, Option<Rc<flash::Library>>>,
    /// The font library's fonts, once read.
    fonts: Option<flash::FontBook>,
}

impl Movies {
    /// The movie called `name` (as [`movie_name`] gives it).
    fn library(&mut self, name: &str) -> Option<Rc<flash::Library>> {
        if let Some(l) = self.libraries.get(name) {
            return l.clone();
        }
        let lib = self
            .movie(name)
            .map(|movie| Rc::new(flash::Library::new(&movie)));
        self.libraries.insert(name.to_owned(), lib.clone());
        lib
    }

    fn movie(&mut self, name: &str) -> Option<m2_assets::gfx::Movie> {
        let data = self.assets.asset(name_hash(name), MOVIE_TYPE).ok()?;
        movie_from_asset(&data).ok()
    }

    /// The font library's fonts, read the first time.
    fn fonts(&mut self) -> &flash::FontBook {
        if self.fonts.is_none() {
            let mut book = flash::FontBook::default();
            if let Some(movie) = self.movie(FONT_LIBRARY) {
                book.add_movie(&movie);
            }
            // The font movies themselves, over the library's stand-ins
            // (its `_normal_Font` lacks most glyphs).
            for name in FONT_MOVIES {
                if let Some(movie) = self.movie(name) {
                    book.add_movie(&movie);
                }
            }
            self.fonts = Some(book);
        }
        self.fonts.get_or_insert_with(flash::FontBook::default)
    }
}

/// The PDA map's sound while it pans, looped (the map movie's
/// `soundPanLoop`).
const PAN_LOOP: &str = "ui_pda_map_pan_lp";
/// How long the PDA's map lies still with nothing pushing it before a pan
/// sound still on is stopped, in seconds. Invented: longer than the
/// movie's frames, too short to be noticed.
const PAN_REST: f64 = 0.25;

/// Keeps `loops`, the looped sounds a movie has on (in lower case), by the
/// commands it `said`.
fn loops_left(loops: &mut std::collections::BTreeSet<String>, said: &[(String, String)]) {
    for (command, cue) in said {
        let cue = cue.to_ascii_lowercase();
        match command.as_str() {
            "Sound.Loop" => {
                loops.insert(cue);
            }
            "Sound.Stop" => {
                loops.remove(&cue);
            }
            _ => {}
        }
    }
}

/// A movie a Flash widget plays.
struct FlashMovie {
    swf: String,
    /// The widget's restart count when started.
    restarts: u32,
    rt: avm1::Runtime,
    /// What was last logged of it on screen: its box (None: not drawn)
    /// and whether it drew anything.
    seen: Option<(Option<[i32; 4]>, bool)>,
    /// Seconds since its state was last logged ([`flash_status`]).
    since_status: f64,
    /// For the PDA's movie, its map's icons, which the engine places.
    pda: crate::pda_map::PdaMap,
    /// The looped sounds it started and has not stopped
    /// ([`loops_left`]).
    loops: std::collections::BTreeSet<String>,
    /// The PDA map's place, and for how many seconds it has been there.
    rest: ([f64; 2], f64),
    /// The box its stage was last drawn in (screen points): where the
    /// mouse is on it ([`GameHud::mouse`]).
    drawn: std::cell::Cell<Option<[f32; 4]>>,
}

/// A movie's state, once a second while it plays: its root's frame,
/// whether the scripts paused it, and what it draws on its stage (bounds
/// and the most opaque alpha).
fn flash_status(m: &FlashMovie, paused: bool, fonts: Option<&flash::FontBook>) -> String {
    let player = &m.rt.player;
    let (frame, frames) = player
        .clip(player.root)
        .map_or((0, 0), |c| (c.frame + 1, c.frame_count()));
    let empty = flash::FontBook::default();
    let mut triangles = Vec::new();
    player.draw(
        &flash::Matrix::IDENTITY,
        fonts.unwrap_or(&empty),
        &mut triangles,
    );
    let mut bounds = [
        f32::INFINITY,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NEG_INFINITY,
    ];
    let mut alpha = 0.0f32;
    for t in &triangles {
        alpha = alpha.max(t.colour[3]);
        for [x, y] in t.corners {
            bounds = [
                bounds[0].min(x),
                bounds[1].min(y),
                bounds[2].max(x),
                bounds[3].max(y),
            ];
        }
    }
    // By texture (none: solid): triangles, their uv box and colours.
    type Fill = (usize, [f32; 4], [f32; 4], [f32; 4]);
    let mut fills: BTreeMap<&str, Fill> = BTreeMap::new();
    for t in &triangles {
        let e = fills
            .entry(t.texture.as_deref().unwrap_or("solid"))
            .or_insert((
                0,
                [
                    f32::INFINITY,
                    f32::INFINITY,
                    f32::NEG_INFINITY,
                    f32::NEG_INFINITY,
                ],
                [f32::INFINITY; 4],
                [f32::NEG_INFINITY; 4],
            ));
        e.0 += 1;
        for [u, v] in t.uv {
            e.1 = [e.1[0].min(u), e.1[1].min(v), e.1[2].max(u), e.1[3].max(v)];
        }
        for i in 0..4 {
            e.2[i] = e.2[i].min(t.colour[i]);
            e.3[i] = e.3[i].max(t.colour[i]);
        }
    }
    let fills: Vec<String> = fills
        .iter()
        .map(|(name, (n, uv, lo, hi))| format!("{name} x{n} uv {uv:.2?} colour {lo:.2?}..{hi:.2?}"))
        .collect();
    // Movies loaded on other levels (the PDA's map on `_level1`).
    let mut levels = String::new();
    for (&level, &root) in player.levels.iter().filter(|(l, _)| **l != 0) {
        let mut own = Vec::new();
        player.draw_from(
            root,
            &flash::Matrix::IDENTITY,
            fonts.unwrap_or(&empty),
            &mut own,
        );
        let c = player.clip(root);
        levels.push_str(&format!(
            "; _level{level}: {} children, visible {}, colour {:?}, {} triangles",
            c.map_or(0, |c| c.children.len()),
            c.is_some_and(|c| c.visible),
            c.map(|c| c.colour),
            own.len(),
        ));
    }
    let [w, h] = player.lib.size;
    format!(
        "flash {}: frame {frame}/{frames}{}, stage {w:.0}x{h:.0}, {} triangles in {}, alpha up to {alpha:.2}; {}{levels}",
        m.swf,
        if paused { " paused" } else { "" },
        triangles.len(),
        if triangles.is_empty() {
            "nothing".to_owned()
        } else {
            format!("{bounds:.0?}")
        },
        fills.join("; "),
    )
}

/// A movie's name as the archive knows it: a file name or path
/// (`ui/fanfare_contract.swf`) without folders and extension, lower case.
fn movie_name(file: &str) -> String {
    let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
    base.split('.').next().unwrap_or(base).to_ascii_lowercase()
}

/// A movie's triangles stretched over the widget's box `rect` (screen
/// points), each a quad with its last corner doubled ([`exact_fit`]).
fn flash_prims(
    m: &FlashMovie,
    movies: &Movies,
    rect: [f32; 4],
    out: &mut Vec<Prim>,
    want: &mut Vec<u32>,
) {
    let [mw, mh] = m.rt.player.lib.size;
    if mw <= 0.0 || mh <= 0.0 {
        return;
    }
    let matrix = exact_fit(rect, [mw, mh]);
    let empty = flash::FontBook::default();
    let fonts = movies.fonts.as_ref().unwrap_or(&empty);
    let mut triangles = Vec::new();
    m.rt.player.draw(&matrix, fonts, &mut triangles);
    triangle_prims(&triangles, out, want);
}

/// The stage `size` stretched over `rect`, whatever its shape: Flash's
/// "exact fit" scale mode, which the 360 sets on every movie the game
/// loads (from the 360 code: `GuiMovie_Update` 0x823831F0 calls the new
/// movie view's +0x58 with 2, the slot Scaleform's `Stage.scaleMode`
/// setter calls, 0x827654B8, whose getter, 0x827651B8, names 2
/// "exactFit"; no movie of the game sets `Stage.scaleMode`). Before,
/// fullscreen movies kept their stage's shape ("show all", inferred),
/// which left the 850 x 720 menus pillarboxed at 16:9.
fn exact_fit(rect: [f32; 4], size: [f32; 2]) -> flash::Matrix {
    flash::Matrix {
        a: (rect[2] - rect[0]) / size[0],
        b: 0.0,
        c: 0.0,
        d: (rect[3] - rect[1]) / size[1],
        tx: rect[0],
        ty: rect[1],
    }
}

thread_local! {
    /// Textures the HUD thread makes for Flash gradients, by name hash:
    /// their names, which say how to make them
    /// ([`flash::gradient::made_pixels`]).
    static MADE_GRADIENTS: RefCell<HashMap<u32, String>> = RefCell::new(HashMap::new());
}

/// Triangles as prims (quads with the last corner doubled), asking for
/// their textures.
fn triangle_prims(triangles: &[flash::Triangle], out: &mut Vec<Prim>, want: &mut Vec<u32>) {
    let mut textures: HashMap<&str, u32> = HashMap::new();
    for t in triangles {
        let texture = t.texture.as_deref().map(|name| {
            *textures.entry(name).or_insert_with(|| {
                let hash = name_hash(name);
                if name.starts_with(flash::gradient::MADE_PREFIX) {
                    MADE_GRADIENTS.with_borrow_mut(|m| m.insert(hash, name.to_owned()));
                }
                want.push(hash);
                hash
            })
        });
        let [a, b, c] = t.corners;
        let [ua, ub, uc] = t.uv;
        out.push(Prim {
            texture,
            corners: [a, b, c, c],
            uv: [ua, ub, uc, uc],
            colour: t.colour,
            multiply: t.multiply,
            clamp: t.clamp,
        });
    }
}

/// The PDA's screens as triangles in the movies' pixels (all of them
/// `size`), first frames only: nothing runs their ActionScript yet, so the
/// map shows as laid out (unzoomed, no blips) and the tabs unlit.
struct PdaScreens {
    size: [f32; 2],
    triangles: Vec<flash::Triangle>,
}

/// Reads [`PDA_MOVIES`] and lays out their first frames ([`flash`]).
fn pda_triangles(assets: &mut AssetSource<BufReader<File>>) -> Result<PdaScreens, String> {
    let mut size = [0.0; 2];
    let mut triangles = Vec::new();
    for name in PDA_MOVIES {
        let data = assets
            .asset(name_hash(name), MOVIE_TYPE)
            .map_err(|e| format!("{name}: {e}"))?;
        let movie = movie_from_asset(&data).map_err(|e| format!("{name}: {e}"))?;
        let lib = std::rc::Rc::new(flash::Library::new(&movie));
        size = lib.size;
        flash::Player::new(lib).draw(
            &flash::Matrix::IDENTITY,
            &flash::FontBook::default(),
            &mut triangles,
        );
    }
    Ok(PdaScreens { size, triangles })
}

/// The PDA on a `screen` (points): its movies stretched over the 4:3
/// virtual screen at the screen's height, centred, as Scaleform fits a
/// movie to its widget (the PDA's covers the virtual screen, 640 x 480);
/// each triangle a quad with its last corner doubled.
fn pda_prims(screens: &PdaScreens, screen: [f32; 2], out: &mut Vec<Prim>, want: &mut Vec<u32>) {
    let [mw, mh] = screens.size;
    if mw <= 0.0 || mh <= 0.0 {
        return;
    }
    let h = screen[1];
    let w = h * 4.0 / 3.0;
    let left = (screen[0] - w) / 2.0;
    // The scene behind darkened, as the footage has it with the PDA up.
    out.push(quad(
        None,
        [0.0, 0.0, screen[0], screen[1]],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, PDA_DIM],
        0.0,
    ));
    let at = |[x, y]: [f32; 2]| [left + x * w / mw, y * h / mh];
    let placed: Vec<flash::Triangle> = screens
        .triangles
        .iter()
        .map(|t| flash::Triangle {
            corners: t.corners.map(at),
            ..t.clone()
        })
        .collect();
    triangle_prims(&placed, out, want);
}

/// The island's roads: each `Road` entity's centreline (see
/// [`minimap::centreline`]), from every layer but the hidden ones and the
/// missions' (`vz_hidden`, `vz_state_...`).
fn road_network(assets: &mut AssetSource<BufReader<File>>) -> Result<Vec<Vec<[f32; 2]>>, String> {
    let index = assets.archive().index();
    let mut blocks: Vec<usize> = index
        .assets()
        .iter()
        .filter(|a| index.type_hash(a) == LAYER_TYPE)
        .map(|a| usize::from(a.block))
        .filter(|&b| {
            let path = &index.blocks()[b].path;
            !path.contains("vz_hidden") && !path.contains("vz_state_")
        })
        .collect();
    blocks.sort_unstable();
    blocks.dedup();
    // Roads name the intersections at their ends, which may be placed in
    // another layer: gather every layer's first.
    let mut placed: HashMap<u32, Placement> = HashMap::new();
    let mut records: Vec<(RoadRecord, Placement)> = Vec::new();
    for b in blocks {
        let decoded = assets.block(b).map_err(|e| e.to_string())?;
        let contents = BlockContents::parse(&decoded).map_err(|e| e.to_string())?;
        for (e, data) in contents.iter() {
            if e.type_hash != LAYER_TYPE {
                continue;
            }
            let Ok(layer) = Layer::parse(data) else {
                continue;
            };
            let places = layer.placements();
            if let Some(c) = layer.component("Road") {
                for (id, rec) in c.records().unwrap_or_default() {
                    if let (Some(r), Some(p)) = (RoadRecord::parse(rec), places.get(&id)) {
                        records.push((r, *p));
                    }
                }
            }
            placed.extend(places);
        }
    }
    let mut paths: HashMap<u32, Option<Path>> = HashMap::new();
    let mut roads = Vec::with_capacity(records.len());
    for (r, p) in records {
        let path = paths
            .entry(r.path)
            .or_insert_with(|| {
                assets
                    .asset(r.path, PATH_TYPE)
                    .ok()
                    .and_then(|d| Path::parse(&d).ok())
            })
            .as_ref();
        let Some(path) = path.filter(|p| !p.points.is_empty()) else {
            continue;
        };
        let ends = r.ends.map(|id| {
            (id != 0)
                .then(|| placed.get(&id))
                .flatten()
                .map(|q| [q.position[0], q.position[2]])
        });
        let line = minimap::centreline(&path.points, p.position, p.rotation, ends);
        roads.push(line);
    }
    Ok(roads)
}

/// The map texture's coordinates of world `(x, z)`.
fn map_uv([x, z]: [f32; 2]) -> [f32; 2] {
    [(ISLAND / 2.0 - x) / ISLAND, (ISLAND / 2.0 - z) / ISLAND]
}

/// The GPS route's tint on the minimap: none, so it is [`PATH_TEXTURE`]'s
/// own white dashes in their black rim (from the 360 code, 0x82388DC0).
const ROUTE_TINT: [f32; 4] = [1.0; 4];
/// The route's width in the 360's pixels (from the 360 code, 0x820CA19C).
const ROUTE_WIDTH: f32 = 8.0;
/// How much of the texture's length a pixel of route takes: 1/32, so the
/// texture's 32 pixels, two dashes, lie on 32 of the screen's (from the 360
/// code, 0x820F9398).
const ROUTE_U: f32 = 1.0 / 32.0;
/// A piece of the route this many pixels long or less is not drawn, and
/// the next one starts where it would have (from the 360 code, 0x820C7A20).
const ROUTE_SHORTEST: f32 = 3.0;
/// The 360's pixels to one of the radar's units: its views are scaled by
/// their height / 480 (0x8256D480, 0x820F8BA8), and are 720 lines high in
/// HD (**inferred**, the display mode's height). The route's width and
/// dashes are the only pixels here: the minimap's places and its icons are
/// in units (0x82389090, 0x823879D0). **Inferred:** on a screen of another
/// height the port scales the route with the radar.
const ROUTE_PIXELS: f32 = 720.0 / 480.0;

/// The minimap's quads: the radar's backdrop with north on its rim, the
/// island's sea round her in the circle, the zones of the radar's movie,
/// the roads over them, her GPS `route`, the objective markers (at the rim
/// when farther) and her marker. How many of them are the route's.
///
/// From the 360 code: the widgets' draw (0x82380E50) calls for the
/// minimap's backdrop (0x82387E78: one quad, white, so the texture as it
/// is), then the Flash movies, then the minimap's trail, icons and players
/// (0x823879D0). Inferred: they show in the order of those calls.
fn minimap(
    view: &MapView,
    state: &HudState,
    zones: &[Zone],
    roads: &[Road],
    route: &Route,
    out: &mut Vec<Prim>,
    want: &mut Vec<u32>,
) -> usize {
    let [cx, cy] = view.centre();
    let r = view.radius();
    let white = [1.0; 4];
    let full = [0.0, 0.0, 1.0, 1.0];
    let border = name_hash(BORDER_TEXTURE);
    want.push(border);
    let b = r * BORDER;
    // North (+z) is `heading` degrees clockwise from ahead.
    out.push(quad(
        Some(border),
        [cx - b, cy - b, cx + b, cy + b],
        full,
        white,
        view.heading,
    ));
    const SIDES: usize = 48;
    let rim = |i: usize| i as f32 * 360.0 / SIDES as f32;
    let map = name_hash(MAP_TEXTURE);
    want.push(map);
    let centre_uv = map_uv([view.player[0], view.player[2]]);
    for i in 0..SIDES {
        let point = |a: f32| {
            let (s, c) = a.to_radians().sin_cos();
            [cx + s * r, cy - c * r]
        };
        let (a, b) = (rim(i), rim(i + 1));
        let (ua, ub) = (map_uv(view.world(a, 1.0)), map_uv(view.world(b, 1.0)));
        out.push(Prim {
            texture: Some(map),
            corners: [[cx, cy], point(a), point(b), point(b)],
            uv: [centre_uv, ua, ub, ub],
            colour: white,
            multiply: false,
            clamp: false,
        });
    }
    // The movie's zones, under its roads: `minimap.gfx` places
    // `zoneHolder_mc` at depth 1 of its map and `roads_mc`, one shape of
    // the sea and the roads, at depth 3 (from samples, the 360's copy).
    // Over the roads, a faction's zone (63% opaque) darkened them too. The
    // movie has them under its sea as well, but that is see-through and
    // ours, fitted to footage, is opaque and would hide them. Their lines
    // are one of the movie's 256 pixels across.
    let disc: Vec<[f32; 2]> = (0..SIDES)
        .map(|i| {
            let (s, c) = rim(i).to_radians().sin_cos();
            [cx + s * r, cy - c * r]
        })
        .collect();
    let line = (2.0 * r / MOVIE_SIZE).max(1.0);
    for zone in zones {
        zone.draw(view, &disc, line, out);
    }
    road_strokes(view, roads, minimap::ROAD, out, want);
    let before = out.len();
    route_strokes(view, route, out, want);
    let trail = out.len() - before;
    // Sort 7 drawn first, 1 last (on top), as the game's renderer does.
    let mut blips: Vec<_> = state.blips.iter().collect();
    blips.sort_by_key(|b| std::cmp::Reverse(b.sort));
    for b in blips {
        let Some([x, y]) = blip_place(view, b.at, b.sticky) else {
            continue;
        };
        // Its sonar rings first, under the icon (from the 360 code, the
        // icon's draw 0x823871F8 runs the animators' own draws before the
        // icon's quad): each a square half its width each way, the
        // radar's radius being 50 of those units.
        if let Some((texture, colour, rings)) = &b.rings {
            let ring = name_hash(texture);
            want.push(ring);
            for &(width, alpha) in rings {
                let half = width * 0.5 * r / 50.0;
                let [cr, cg, cb] = colour.map(|v| f32::from(v) / 255.0);
                out.push(quad(
                    Some(ring),
                    [x - half, y - half, x + half, y + half],
                    full,
                    [cr, cg, cb, alpha],
                    0.0,
                ));
            }
        }
        let c = b.colour.map(|v| f32::from(v) / 255.0);
        let scale = r / RADAR_RADIUS;
        let turn = blip_turn(view, b);
        let Some(icon) = &b.icon else {
            out.extend(plain_blip([x, y], b.size, scale, c, turn));
            continue;
        };
        let hash = name_hash(icon);
        want.push(hash);
        let [w, h] = blip_half_size(b.size).map(|v| v * scale);
        out.push(quad(
            Some(hash),
            [x - w, y - h, x + w, y + h],
            full,
            c,
            turn,
        ));
    }
    // Her: a white square, upright whichever way she faces (the map turns
    // with the camera, not with her).
    let s = r * minimap::PLAYER_SIZE / 2.0;
    out.push(quad(
        None,
        [cx - s, cy - s, cx + s, cy + s],
        full,
        white,
        0.0,
    ));
    trail
}

/// A blip with no texture, at `at` (screen), `scale` screen units to the
/// radar's: from the 360 code (the icon's draw `0x823871F8`; the flag it
/// tests is set by `0x82388580` when the blip has a texture), first an
/// untextured opaque black quad 1 unit wider each way (its colour a
/// static (0, 0, 0, 1)), then the blip's own quad untextured in its
/// colour, both turned as the blip is.
fn plain_blip(at: [f32; 2], size: [f32; 2], scale: f32, colour: [f32; 4], turn: f32) -> [Prim; 2] {
    let [x, y] = at;
    let [w, h] = blip_half_size(size);
    let full = [0.0, 0.0, 1.0, 1.0];
    let rect = |pad: f32| {
        [
            x - (w + pad) * scale,
            y - (h + pad) * scale,
            x + (w + pad) * scale,
            y + (h + pad) * scale,
        ]
    };
    [
        quad(None, rect(1.0), full, [0.0, 0.0, 0.0, 1.0], turn),
        quad(None, rect(0.0), full, colour, turn),
    ]
}

/// The radar's radius in its own units (the [`BORDER`]'s minimap is 100
/// across).
const RADAR_RADIUS: f32 = 50.0;

/// A blip's half width and height in the radar's units. From the 360
/// code: the minimap's icon draw (`0x823871F8`) makes the quad from
/// (x - width, y - height) to (x + width, y + height), each times the
/// screen's scale, so the scripts' `nWidth` and `nHeight` are half sizes
/// (10.667 for an objective's, 5 for a vehicle's). A blip with no size
/// (0) keeps the size the port drew every blip at before, 8.
fn blip_half_size(size: [f32; 2]) -> [f32; 2] {
    size.map(|v| if v > 0.0 { v } else { 8.0 })
}

/// How far a blip's icon is turned, degrees clockwise. From the 360 code:
/// the minimap's objective update (`0x82388320`) keeps an angle per blip,
/// 0 unless it is `bOriented` and has a target, when it is minus the
/// target's heading; the renderer (`0x823879D0`) adds the map's own
/// rotation to it when the blip is `bRotate` and hands the sum to the
/// icon's draw. So an oriented, rotating blip (a vehicle's, a plane's)
/// points the way its target goes on the turning map; a rotating one
/// alone turns with the map; an oriented one alone turns as on a
/// north-up map. Here the same angles are taken from the view's own
/// projection, whatever way it counts headings.
fn blip_turn(view: &MapView, b: &crate::mission::RadarView) -> f32 {
    let north = view.bearing(0.0, 1.0);
    let heading = b
        .yaw
        .filter(|_| b.oriented)
        .map(|yaw| view.bearing(yaw.sin(), yaw.cos()) - north);
    match (heading, b.rotate) {
        (Some(h), true) => h + north,
        (Some(h), false) => h,
        (None, true) => north,
        (None, false) => 0.0,
    }
}

/// How far past the rim a sticky blip out of range sits: 2 of the
/// radar's own units (from the 360 code, the minimap's projection
/// 82389090: its radius + 2.0), out of the [`BORDER`]'s minimap 100
/// across.
const RIM_OUT: f32 = 2.0 / 50.0;

/// Where a radar blip at `at` (world) shows on the minimap, if it does
/// (from the 360 code, the minimap's renderer 823879D0 and projection
/// 82389090): inside the range where it is; beyond it, a sticky blip (its
/// mission tracked) sits just past the rim towards it, and any other is
/// not drawn.
fn blip_place(view: &MapView, at: Vec3, sticky: bool) -> Option<[f32; 2]> {
    let ([x, y], inside) = view.screen(at.x, at.z);
    if inside {
        return Some([x, y]);
    }
    if !sticky {
        return None;
    }
    let [cx, cy] = view.centre();
    let (dx, dy) = (x - cx, y - cy);
    let k = view.radius() * (1.0 + RIM_OUT) / dx.hypot(dy).max(1e-3);
    Some([cx + dx * k, cy + dy * k])
}

/// The roads on the minimap in `colour`, inside its rim: the paved solid strokes
/// [`PAVED_WIDTH`] of its radius across, the tracks [`ROAD_WIDTH`] and dashed, a [`DASH`] of
/// road and a [`DASH_GAP`] by turns, counted along each road from its
/// start.
///
/// [`PAVED_WIDTH`]: minimap::PAVED_WIDTH
/// [`ROAD_WIDTH`]: minimap::ROAD_WIDTH
/// [`DASH`]: minimap::DASH
/// [`DASH_GAP`]: minimap::DASH_GAP
fn road_strokes(
    view: &MapView,
    roads: &[Road],
    colour: [u8; 4],
    out: &mut Vec<Prim>,
    want: &mut Vec<u32>,
) {
    let centre = view.centre();
    let r = view.radius();
    let colour = colour.map(|v| f32::from(v) / 255.0);
    let texture = name_hash(PATH_TEXTURE);
    want.push(texture);
    let period = minimap::DASH + minimap::DASH_GAP;
    let at = [view.player[0], view.player[2]];
    for road in roads.iter().filter(|road| road.near(at, view.range)) {
        // A stroke of the movie's map is so many metres across, as the
        // movie's strokes widen with its map.
        let width = match road.width {
            Some(metres) => metres / view.range.max(1.0),
            None if road.paved => minimap::PAVED_WIDTH,
            None => minimap::ROAD_WIDTH,
        };
        let half = r * width / 2.0;
        // Metres along the road, for its dashes to run on unbroken.
        let mut along = 0.0;
        for pair in road.points.windows(2) {
            let ([ax, az], [bx, bz]) = (pair[0], pair[1]);
            let metres = (bx - ax).hypot(bz - az);
            let start = along;
            along += metres;
            let (a, _) = view.screen(ax, az);
            let (b, _) = view.screen(bx, bz);
            let Some((t0, t1)) = clip_to_disc(a, b, centre, r) else {
                continue;
            };
            let length = (b[0] - a[0]).hypot(b[1] - a[1]);
            if length < 1e-3 || metres < 1e-3 {
                continue;
            }
            let (nx, ny) = (
                -(b[1] - a[1]) / length * half,
                (b[0] - a[0]) / length * half,
            );
            // A stroke from `t` to `t'` of the way along, the texture
            // across from `u` to `u'`.
            let mut stroke = |(t, u): (f32, f32), (t2, u2): (f32, f32)| {
                let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                let q = [a[0] + (b[0] - a[0]) * t2, a[1] + (b[1] - a[1]) * t2];
                out.push(Prim {
                    texture: Some(texture),
                    corners: [
                        [p[0] + nx, p[1] + ny],
                        [q[0] + nx, q[1] + ny],
                        [q[0] - nx, q[1] - ny],
                        [p[0] - nx, p[1] - ny],
                    ],
                    uv: [[u, 0.0], [u2, 0.0], [u2, 1.0], [u, 1.0]],
                    colour,
                    multiply: false,
                    clamp: false,
                });
            };
            if road.paved {
                stroke((t0, PATH_SOLID_U), (t1, PATH_SOLID_U));
                continue;
            }
            // Each dash takes the texture's first, rounded end to end.
            let (s0, s1) = (start + metres * t0, start + metres * t1);
            let mut k = (s0 / period).floor();
            while k * period < s1 {
                let (d0, d1) = (k * period, k * period + minimap::DASH);
                let (from, to) = (d0.max(s0), d1.min(s1));
                if from < to {
                    let t = |s: f32| (s - start) / metres;
                    let u = |s: f32| (s - d0) / minimap::DASH * PATH_DASH_U;
                    stroke((t(from), u(from)), (t(to), u(to)));
                }
                k += 1.0;
            }
        }
    }
}

/// Her GPS route as the minimap draws it.
struct Route<'a> {
    /// The points still ahead of her ([`Gps::ahead`]).
    ahead: &'a [[f32; 2]],
    /// How far its dashes have run ([`Gps::flow`]).
    flow: f32,
}

/// Her GPS route, from the 360 code (`MinimapWidget_DrawTrail`
/// 0x82388DC0): [`PATH_TEXTURE`] laid end to end from her place to the next
/// point and on along the route, the last piece towards the first point
/// outside the radar's circle and ending [`RIM_OUT`] past the rim in that
/// point's direction from her; what comes after it is not drawn, also where
/// it comes back in. The texture runs on from piece to piece and starts at
/// 1 - `flow`, so the dashes move away from her.
///
/// The original divides the width by the screen's shape factor
/// (+0x2BD0), 1 when the picture's shape is the screen's (0x8231A950). The
/// port takes 1.
fn route_strokes(view: &MapView, route: &Route, out: &mut Vec<Prim>, want: &mut Vec<u32>) {
    let texture = name_hash(PATH_TEXTURE);
    want.push(texture);
    let pixel = view.radius() / RADAR_RADIUS / ROUTE_PIXELS;
    let half = ROUTE_WIDTH * pixel / 2.0;
    let mut from = view.centre();
    let mut u = 1.0 - route.flow;
    for &[x, z] in route.ahead {
        let (_, inside) = view.screen(x, z);
        let Some(to) = blip_place(view, Vec3::new(x, 0.0, z), true) else {
            break;
        };
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let length = dx.hypot(dy);
        if length > ROUTE_SHORTEST * pixel {
            let (nx, ny) = (-dy / length * half, dx / length * half);
            let u2 = u + length / pixel * ROUTE_U;
            out.push(Prim {
                texture: Some(texture),
                corners: [
                    [from[0] + nx, from[1] + ny],
                    [to[0] + nx, to[1] + ny],
                    [to[0] - nx, to[1] - ny],
                    [from[0] - nx, from[1] - ny],
                ],
                uv: [[u, 0.0], [u2, 0.0], [u2, 1.0], [u, 1.0]],
                colour: ROUTE_TINT,
                multiply: false,
                clamp: false,
            });
            (from, u) = (to, u2);
        }
        if !inside {
            break;
        }
    }
}

/// The part of segment `a b` inside the disc round `centre` of radius
/// `r`: from and to (0..=1 along it), or None if it misses.
fn clip_to_disc(a: [f32; 2], b: [f32; 2], centre: [f32; 2], r: f32) -> Option<(f32, f32)> {
    // |a + t (b - a) - centre|Â² = rÂ², solved for t.
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (fx, fy) = (a[0] - centre[0], a[1] - centre[1]);
    let qa = dx * dx + dy * dy;
    let qb = 2.0 * (fx * dx + fy * dy);
    let qc = fx * fx + fy * fy - r * r;
    if qa < 1e-12 {
        return (qc <= 0.0).then_some((0.0, 1.0));
    }
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 {
        return None;
    }
    let root = disc.sqrt();
    let t0 = ((-qb - root) / (2.0 * qa)).max(0.0);
    let t1 = ((-qb + root) / (2.0 * qa)).min(1.0);
    (t0 < t1).then_some((t0, t1))
}

/// A region on the radar, as the mission's scripts put it there
/// (`Hud.Radar:AddLineRegion`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RadarRegion {
    /// The region object's name (`BoundaryIntro`).
    pub name: String,
    /// `nRed`, `nGreen`, `nBlue` and `nAlpha` as the scripts gave them
    /// (0..=255; None takes the radar's default).
    pub colour: [Option<f64>; 4],
    /// Shaded outside the outline rather than inside.
    pub invert: bool,
}

/// The radar's movie (`minimap.gfx`) is this many pixels square.
const MOVIE_SIZE: f32 = 256.0;

/// A zone as the radar's movie draws it (`DrawZone`): the outline filled
/// with `beginFill(sColor, nAlpha)` and stroked with `lineStyle(1, sColor,
/// nAlpha * 2)` (alphas in percent; the stroke's is opaque past 100). An
/// inverted zone (`bInvert`, the world's boundary) shades what lies
/// outside the outline instead.
#[derive(Clone, Debug, PartialEq)]
struct Zone {
    /// Corners, world (x, z).
    outline: Vec<[f32; 2]>,
    fill: [f32; 4],
    line: [f32; 4],
    invert: bool,
}

impl Zone {
    /// Region `region` placed at `position` turned `yaw` radians (as
    /// [`m2_assets::Region::contains`] places it), in colour `0xRRGGBB`
    /// at `alpha` percent.
    fn new(
        region: &m2_assets::Region,
        position: [f32; 3],
        yaw: f32,
        rgb: u32,
        alpha: f32,
        invert: bool,
    ) -> Self {
        let (s, c) = yaw.sin_cos();
        let outline = region
            .corners
            .iter()
            .map(|&[x, z]| [position[0] + x * c + z * s, position[2] - x * s + z * c])
            .collect();
        let [_, red, green, blue] = rgb.to_be_bytes().map(|v| f32::from(v) / 255.0);
        Self {
            outline,
            fill: [red, green, blue, (alpha / 100.0).clamp(0.0, 1.0)],
            line: [red, green, blue, (alpha * 2.0 / 100.0).clamp(0.0, 1.0)],
            invert,
        }
    }

    /// The zone's quads on the minimap `view`, inside `disc` (its rim, a
    /// convex polygon round the centre), its stroke `line` pixels wide.
    fn draw(&self, view: &MapView, disc: &[[f32; 2]], line: f32, out: &mut Vec<Prim>) {
        let outline: Vec<[f32; 2]> = self
            .outline
            .iter()
            .map(|&[x, z]| view.screen(x, z).0)
            .collect();
        if outline.len() < 3 {
            return;
        }
        // Even-odd: an inverted zone is the disc (a little larger, so its
        // own edge is never drawn) less the outline.
        let [cx, cy] = view.centre();
        let mut contours = vec![outline.clone()];
        if self.invert {
            contours.push(
                disc.iter()
                    .map(|&[x, y]| [cx + (x - cx) * 1.01, cy + (y - cy) * 1.01])
                    .collect(),
            );
        }
        let r = view.radius();
        for trapezoid in even_odd(&contours, cy - r, cy + r) {
            fan(&clip_convex(&trapezoid, disc), self.fill, out);
        }
        let n = outline.len();
        for i in 0..n {
            if let Some((a, b)) = segment_in_circle(outline[i], outline[(i + 1) % n], [cx, cy], r) {
                out.push(stroke(a, b, line, self.line));
            }
        }
    }
}

/// The region inside `contours` (by the even-odd rule) between heights
/// `top` and `bottom`, as trapezoids (corners clockwise on the screen):
/// slabs between every corner's height (and every crossing of two edges),
/// each cut where edges cross its middle and filled between every other
/// pair.
fn even_odd(contours: &[Vec<[f32; 2]>], top: f32, bottom: f32) -> Vec<[[f32; 2]; 4]> {
    let edges: Vec<([f32; 2], [f32; 2])> = contours
        .iter()
        .flat_map(|c| (0..c.len()).map(move |i| (c[i], c[(i + 1) % c.len()])))
        .filter(|(a, b)| a[1] != b[1])
        .collect();
    let mut ys: Vec<f32> = vec![top, bottom];
    ys.extend(edges.iter().map(|(a, _)| a[1]));
    for (i, &(a, b)) in edges.iter().enumerate() {
        for &(c, d) in &edges[i + 1..] {
            if let Some(y) = crossing_height(a, b, c, d) {
                ys.push(y);
            }
        }
    }
    ys.retain(|y| (top..=bottom).contains(y));
    ys.sort_by(f32::total_cmp);
    ys.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
    let x_at =
        |(a, b): ([f32; 2], [f32; 2]), y: f32| a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]);
    let mut out = Vec::new();
    for slab in ys.windows(2) {
        let (y0, y1) = (slab[0], slab[1]);
        let mid = (y0 + y1) / 2.0;
        let mut across: Vec<(f32, f32, f32)> = edges
            .iter()
            .filter(|(a, b)| (a[1].min(b[1])..b[1].max(a[1])).contains(&mid))
            .map(|&e| (x_at(e, mid), x_at(e, y0), x_at(e, y1)))
            .collect();
        across.sort_by(|p, q| p.0.total_cmp(&q.0));
        for pair in across.chunks_exact(2) {
            let ((_, l0, l1), (_, r0, r1)) = (pair[0], pair[1]);
            out.push([[l0, y0], [r0, y0], [r1, y1], [l1, y1]]);
        }
    }
    out
}

/// The height where segments `a b` and `c d` cross, if they do.
fn crossing_height(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> Option<f32> {
    let (r, s) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
    let denom = r[0] * s[1] - r[1] * s[0];
    if denom.abs() < 1e-9 {
        return None;
    }
    let (qx, qy) = (c[0] - a[0], c[1] - a[1]);
    let t = (qx * s[1] - qy * s[0]) / denom;
    let u = (qx * r[1] - qy * r[0]) / denom;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then(|| a[1] + t * r[1])
}

/// Convex polygon `poly` cut to convex polygon `clip` (both wound the
/// same way round; Sutherland-Hodgman).
fn clip_convex(poly: &[[f32; 2]], clip: &[[f32; 2]]) -> Vec<[f32; 2]> {
    // The clip's winding: inside is on this side of each edge.
    let n = clip.len();
    let area: f32 = (0..n)
        .map(|i| {
            let (p, q) = (clip[i], clip[(i + 1) % n]);
            p[0] * q[1] - q[0] * p[1]
        })
        .sum();
    let side = area.signum();
    let mut out = poly.to_vec();
    for i in 0..n {
        if out.is_empty() {
            break;
        }
        let (p, q) = (clip[i], clip[(i + 1) % n]);
        let inside = |v: [f32; 2]| {
            ((q[0] - p[0]) * (v[1] - p[1]) - (q[1] - p[1]) * (v[0] - p[0])) * side >= 0.0
        };
        let cut = |a: [f32; 2], b: [f32; 2]| {
            let (da, db) = (
                (q[0] - p[0]) * (a[1] - p[1]) - (q[1] - p[1]) * (a[0] - p[0]),
                (q[0] - p[0]) * (b[1] - p[1]) - (q[1] - p[1]) * (b[0] - p[0]),
            );
            let t = da / (da - db);
            [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
        };
        let input = std::mem::take(&mut out);
        for j in 0..input.len() {
            let (a, b) = (input[j], input[(j + 1) % input.len()]);
            match (inside(a), inside(b)) {
                (true, true) => out.push(b),
                (true, false) => out.push(cut(a, b)),
                (false, true) => {
                    out.push(cut(a, b));
                    out.push(b);
                }
                (false, false) => {}
            }
        }
    }
    out
}

/// A convex polygon as triangles from its first corner, untextured.
fn fan(poly: &[[f32; 2]], colour: [f32; 4], out: &mut Vec<Prim>) {
    for i in 1..poly.len().saturating_sub(1) {
        let (a, b, c) = (poly[0], poly[i], poly[i + 1]);
        out.push(Prim {
            texture: None,
            corners: [a, b, c, c],
            uv: [[0.0; 2]; 4],
            colour,
            multiply: false,
            clamp: false,
        });
    }
}

/// The part of segment `a b` inside the circle round `centre`.
fn segment_in_circle(
    a: [f32; 2],
    b: [f32; 2],
    centre: [f32; 2],
    r: f32,
) -> Option<([f32; 2], [f32; 2])> {
    let (d, f) = (
        [b[0] - a[0], b[1] - a[1]],
        [a[0] - centre[0], a[1] - centre[1]],
    );
    let qa = d[0] * d[0] + d[1] * d[1];
    if qa < 1e-9 {
        return None;
    }
    let qb = 2.0 * (f[0] * d[0] + f[1] * d[1]);
    let qc = f[0] * f[0] + f[1] * f[1] - r * r;
    let disc = qb * qb - 4.0 * qa * qc;
    if disc <= 0.0 {
        return None;
    }
    let root = disc.sqrt();
    let t0 = ((-qb - root) / (2.0 * qa)).max(0.0);
    let t1 = ((-qb + root) / (2.0 * qa)).min(1.0);
    (t0 < t1).then(|| {
        let at = |t: f32| [a[0] + d[0] * t, a[1] + d[1] * t];
        (at(t0), at(t1))
    })
}

/// A line from `a` to `b`, `width` across, untextured.
fn stroke(a: [f32; 2], b: [f32; 2], width: f32, colour: [f32; 4]) -> Prim {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let k = width / 2.0 / dx.hypot(dy).max(1e-6);
    let (nx, ny) = (-dy * k, dx * k);
    Prim {
        texture: None,
        corners: [
            [a[0] + nx, a[1] + ny],
            [b[0] + nx, b[1] + ny],
            [b[0] - nx, b[1] - ny],
            [a[0] - nx, a[1] - ny],
        ],
        uv: [[0.0; 2]; 4],
        colour,
        multiply: false,
        clamp: false,
    }
}

/// The part of a rectangle's quad in the wedge from its centre between
/// angles `pie` (degrees clockwise from straight up), turned `degrees`
/// clockwise: triangles, each a prim with its last corner doubled.
fn wedge(
    texture: u32,
    r: [f32; 4],
    uv: [f32; 4],
    colour: [f32; 4],
    degrees: f32,
    pie: [f32; 2],
) -> Vec<Prim> {
    let [from, to] = pie;
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    if to <= from || w <= 0.0 || h <= 0.0 {
        return Vec::new();
    }
    let centre = [(r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0];
    // Where a ray from the centre at angle `a` leaves the rectangle.
    let edge = |a: f32| {
        let (dx, dy) = {
            let (s, c) = a.to_radians().sin_cos();
            (s, -c)
        };
        let t = (w / 2.0 / dx.abs().max(1e-6)).min(h / 2.0 / dy.abs().max(1e-6));
        [centre[0] + dx * t, centre[1] + dy * t]
    };
    // The ends, the corners between them (where the edge bends) and every
    // 15 degrees between.
    let corner = w.atan2(h).to_degrees();
    let mut angles = vec![from, to];
    for turn in [-360.0, 0.0, 360.0] {
        for c in [corner, 180.0 - corner, 180.0 + corner, 360.0 - corner] {
            if turn + c > from && turn + c < to {
                angles.push(turn + c);
            }
        }
    }
    let mut a = from + 15.0;
    while a < to {
        angles.push(a);
        a += 15.0;
    }
    angles.sort_by(f32::total_cmp);
    let uv_at = |p: [f32; 2]| {
        [
            uv[0] + (p[0] - r[0]) / w * (uv[2] - uv[0]),
            uv[1] + (p[1] - r[1]) / h * (uv[3] - uv[1]),
        ]
    };
    let (s, c) = degrees.to_radians().sin_cos();
    // y grows down the screen: this turns clockwise.
    let turned = |[x, y]: [f32; 2]| {
        let (dx, dy) = (x - centre[0], y - centre[1]);
        [centre[0] + dx * c - dy * s, centre[1] + dx * s + dy * c]
    };
    angles
        .windows(2)
        .map(|pair| {
            let (p, q) = (edge(pair[0]), edge(pair[1]));
            let points = [centre, p, q, q];
            Prim {
                texture: Some(texture),
                corners: points.map(turned),
                uv: points.map(uv_at),
                colour,
                multiply: false,
                clamp: false,
            }
        })
        .collect()
}

/// How a text is drawn: its colour, justification and animation.
#[derive(Clone, Copy, Debug)]
struct Look {
    colour: [f32; 4],
    justify: Anchor,
    reveal: Option<m2_game::gui_anim::TextReveal>,
}

/// Glyph quads for coloured `spans` in box `rect`: lines from its top,
/// each justified, `size` points per font pixel. Under a text animation
/// each character is drawn at its share of its width about its middle,
/// none where that is nothing (from the 360 code, 0x8238DE68).
fn text(
    font: &Font,
    spans: &[TextSpan],
    rect: [f32; 4],
    size: f32,
    look: Look,
    out: &mut Vec<Prim>,
    want: &mut Vec<u32>,
) {
    let Look {
        colour,
        justify,
        reveal,
    } = look;
    // The characters drawn so far, in order across the spans.
    let mut index = 0usize;
    // Each line's parts: text, or an inline icon a line high and square;
    // and the colour.
    type Part<'a> = (&'a str, Option<&'a str>, [f32; 4]);
    let mut lines: Vec<Vec<Part>> = vec![Vec::new()];
    for s in spans {
        let c = s.colour.map_or(colour, |c| [c[0], c[1], c[2], colour[3]]);
        if let Some(icon) = &s.icon {
            if let Some(line) = lines.last_mut() {
                line.push(("", Some(icon), c));
            }
            continue;
        }
        for (i, part) in s.text.split('\n').enumerate() {
            if i > 0 {
                lines.push(Vec::new());
            }
            if let Some(line) = lines.last_mut() {
                line.push((part, None, c));
            }
        }
    }
    let line_height = f32::from(font.line_height) * size;
    for (n, line) in lines.iter().enumerate() {
        let width: f32 = line
            .iter()
            .map(|p| match p.1 {
                Some(_) => line_height,
                None => font.text_width(p.0) * size,
            })
            .sum();
        let mut x = match justify {
            Anchor::Start => rect[0],
            Anchor::Centre => (rect[0] + rect[2] - width) / 2.0,
            Anchor::End => rect[2] - width,
        };
        let top = rect[1] + n as f32 * line_height;
        for (part, icon, c) in line {
            if let Some(icon) = icon {
                let hash = name_hash(icon);
                want.push(hash);
                let r = [x, top, x + line_height, top + line_height];
                out.push(quad(Some(hash), r, [0.0, 0.0, 1.0, 1.0], *c, 0.0));
                x += line_height;
                continue;
            }
            for code in part.encode_utf16() {
                let share = reveal.map_or(1.0, |r| r.scale(index));
                index += 1;
                if share > 0.0
                    && let Some(g) = font.glyph(code)
                    && let Some(m) = font.materials.get(usize::from(g.material))
                {
                    let y = top + f32::from(g.y_offset) * size;
                    let width = f32::from(g.width) * size;
                    let left = x + width * (1.0 - share) / 2.0;
                    let r = [
                        left,
                        y,
                        left + width * share,
                        y + f32::from(g.height) * size,
                    ];
                    want.push(m.texture);
                    out.push(quad(Some(m.texture), r, g.uv, *c, 0.0));
                }
                x += font.advance(code) * size;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boxes_the_hud_can_draw_are_known() {
        assert!(draws_box("Display") && draws_box("Scroll") && draws_box("Numeric"));
        assert!(draws_box("Transit"), "PR 1716's list of landing zones");
        assert!(!draws_box("NoSuchBox"));
    }

    #[test]
    fn shift_held_reaches_the_movies_as_key_16_down_then_up() {
        let mut was = false;
        assert_eq!(shift_edge(&mut was, false), None);
        assert_eq!(shift_edge(&mut was, true), Some((16, true)));
        assert_eq!(shift_edge(&mut was, true), None);
        assert_eq!(shift_edge(&mut was, false), Some((16, false)));
    }

    /// The mission's call on the PDA is made on the HUD's own PDA, as the
    /// scripts made it.
    #[test]
    fn a_pda_call_is_made_on_the_huds_pda() {
        let lua = Lua::new();
        lua.load(
            r#"
            Sys = { StringToGuid = function() return 1 end }
            local pda = { UpdateSupport = function(self, item, x, n) got = { item, x, n } end }
            MrxGui = { GetWidgetByNameAndOwner = function(name) if name == "PDA" then return pda end end }
            "#,
        )
        .exec()
        .unwrap();
        let args = Plain::Table(vec![
            (Plain::Number(1.0), Plain::Text("artillery".into())),
            (Plain::Number(3.0), Plain::Number(3.0)),
            (Plain::Text("n".into()), Plain::Number(3.0)),
        ]);
        let call = |method: &str| {
            lua.load(PDA_CALL)
                .call::<bool>((method, args.to_lua(&lua).unwrap()))
                .unwrap()
        };
        assert!(call("UpdateSupport"));
        let (item, n): (String, f64) = lua.load("return got[1], got[3]").eval().unwrap();
        assert_eq!((item.as_str(), n), ("artillery", 3.0));
        assert!(!call("NoSuchMethod"));
    }
    use crate::combat::RIFLE_CLIP;

    #[test]
    fn a_callback_with_its_own_arguments_hands_them_back() {
        // The shop's purchase: `MrxGuiSupportShop` calls the mission's
        // callback with its data, then the item and how many.
        let lua = mlua::Lua::new();
        let data = lua.create_table().unwrap();
        data.set("tCallbackData", lua.create_table().unwrap())
            .unwrap();
        let found: bool = lua
            .load(HUD_CALL)
            .call(("Shop", "SetCallback", data.clone(), 69, 69))
            .unwrap();
        // No HUD interface in this state: the call isn't taken, but the
        // stand-in callback is there for the HUD's module.
        assert!(!found);
        let f: mlua::Function = data.get("fCallback").unwrap();
        f.call::<()>(("riotgun", 1)).unwrap();
        f.call::<()>(()).unwrap();
        let args: mlua::Table = lua.globals().get("__m2_hud_args").unwrap();
        let first: mlua::Table = args.get(1).unwrap();
        assert_eq!(first.get::<u64>(1).unwrap(), 69);
        assert_eq!(first.get::<String>(2).unwrap(), "riotgun");
        assert_eq!(first.get::<f64>(3).unwrap(), 1.0);
        // Without arguments of its own, the plain way.
        let done: mlua::Table = lua.globals().get("__m2_hud_done").unwrap();
        assert_eq!(done.get::<u64>(1).unwrap(), 69);
        // And as the mission's script writes them.
        assert_eq!(CallArg::Str("riotgun".into()).lua(), "\"riotgun\"");
        assert_eq!(CallArg::Num(1.0).lua(), "1");
        assert_eq!(CallArg::Bool(true).lua(), "true");
    }

    #[test]
    fn a_texture_named_by_hash_is_that_hash() {
        // The shotgun's reticle, by its `WeaponUI` hash.
        assert_eq!(texture_hash(&by_hash(0xe350_5568)), 0xe350_5568);
        assert_eq!(
            texture_hash("reticle_shotgun"),
            name_hash("reticle_shotgun")
        );
        // Not eight hex digits: a name like any other.
        assert_eq!(texture_hash("#beef"), name_hash("#beef"));
    }

    #[test]
    fn hud_sounds_are_the_movies_sound_commands() {
        assert!(is_sound_command("Sound.Loop"));
        assert!(is_sound_command("Sound.Stop"));
        assert!(!is_sound_command("audioSetSFXVolume"));
    }

    /// Where on screen the hit arc shows, clockwise from straight ahead:
    /// `HandleUpdateEvent` turns it by direction + heading, from the top
    /// where its art points.
    fn arc(heading: f32, from: Vec3) -> f32 {
        (direction(Some(Vec3::ZERO), Some(from)) + heading).rem_euclid(360.0)
    }

    #[test]
    fn the_explosive_box_is_given_her_grenades_alone() {
        let lua = Lua::new();
        let t = explosive_equipped(&lua, None).unwrap();
        lua.globals().set("e", t).unwrap();
        // What the box's switch handler takes for a weapon (a string or
        // userdata), and nothing the gun box or reticle would act on.
        let (explosive, gun): (bool, bool) = lua
            .load(
                "return type(e.uNewCurrentExplosive) == 'string', \
                 e.uNewCurrentGun ~= nil or e.sReticleType ~= nil",
            )
            .eval()
            .unwrap();
        assert!(explosive);
        assert!(!gun);
        let icon: String = lua.load("return e.uNewCurrentExplosive").eval().unwrap();
        assert_eq!(icon, "explosives_grenade_1");
    }

    #[test]
    fn getting_out_of_a_vehicle_tells_her_gun_again() {
        let mut told = Told::default();
        let gun = Some((Weapon::Rifle, false, false, false));
        // On the boat at the start: the gun told once.
        told.seat(true);
        told.weapon = gun;
        told.ammo = Some([30, 30, 270, 0, 0]);
        told.seat(true);
        assert_eq!(told.weapon, gun);
        // Ashore: told again, rounds and all; and not again on foot.
        told.seat(false);
        assert_eq!((told.weapon, told.ammo), (None, None));
        told.weapon = gun;
        told.seat(false);
        assert_eq!(told.weapon, gun);
    }

    #[test]
    fn plain_values_cross_between_lua_states() {
        let lua = Lua::new();
        let v: Value = lua
            .load(r#"return { sType = "contract", nPlayer = 1, nValue = 2.5, t = { true } }"#)
            .eval()
            .unwrap();
        let Value::Table(table) = &v else { panic!() };
        table.set("vPlayer", guid_value(1)).unwrap();
        let plain = Plain::of(&v);
        let other = Lua::new();
        other
            .globals()
            .set("t", plain.to_lua(&other).unwrap())
            .unwrap();
        let t: Table = other.globals().get("t").unwrap();
        assert_eq!(t.get::<String>("sType").unwrap(), "contract");
        assert!(matches!(
            t.get::<Value>("nPlayer").unwrap(),
            Value::Integer(1)
        ));
        assert_eq!(t.get::<f64>("nValue").unwrap(), 2.5);
        let inner: Table = t.get("t").unwrap();
        assert!(inner.get::<bool>(1).unwrap());
        assert_eq!(as_guid(&t.get::<Value>("vPlayer").unwrap()), Some(1));
    }

    /// Every movie's stage meets its box's corners at every screen
    /// shape (U3's five resolutions): the 850 x 720 menus and the
    /// 1280 x 720 HUD alike.
    #[test]
    fn a_movie_is_stretched_over_its_box_at_every_screen_shape() {
        for (w, h) in [
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
            (1920.0, 1200.0),
            (1024.0, 768.0),
        ] {
            for stage in [[850.0, 720.0], [1280.0, 720.0], [640.0, 480.0]] {
                let m = exact_fit([0.0, 0.0, w, h], stage);
                let near = |a: [f32; 2], b: [f32; 2]| {
                    assert!(
                        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3,
                        "{a:?} against {b:?}: {stage:?} at {w}x{h}"
                    );
                };
                near(m.apply([0.0, 0.0]), [0.0, 0.0]);
                near(m.apply(stage), [w, h]);
                // The stage's middle at the screen's middle.
                near(
                    m.apply([stage[0] / 2.0, stage[1] / 2.0]),
                    [w / 2.0, h / 2.0],
                );
            }
        }
        // A widget's own box: its corners, not the screen's.
        let m = exact_fit([100.0, 50.0, 300.0, 150.0], [400.0, 100.0]);
        assert_eq!(m.apply([400.0, 100.0]), [300.0, 150.0]);
    }

    #[test]
    fn movies_are_named_without_folders_or_extensions() {
        assert_eq!(movie_name("fanfare_contract"), "fanfare_contract");
        assert_eq!(movie_name("UI/Fanfare_Mission.swf"), "fanfare_mission");
        assert_eq!(movie_name("ui\\map.gfx"), "map");
    }

    #[test]
    fn hurts_come_from_the_side_they_came_from() {
        let near = |a: f32, b: f32| {
            let d = (a - b).rem_euclid(360.0);
            !(0.01..=359.99).contains(&d)
        };
        // Looking down +z (heading 0): +x is to the left (heading grows
        // turning left, forward is (sin h, 0, cos h), right is -x).
        assert!(near(arc(0.0, Vec3::Z), 0.0));
        assert!(near(arc(0.0, -Vec3::X), 90.0), "{}", arc(0.0, -Vec3::X));
        assert!(near(arc(0.0, -Vec3::Z), 180.0));
        assert!(near(arc(0.0, Vec3::X), 270.0));
        // Turned left to look down +x, what was on the left is ahead and
        // what was ahead is on the right.
        assert!(near(arc(90.0, Vec3::X), 0.0), "{}", arc(90.0, Vec3::X));
        assert!(near(arc(90.0, Vec3::Z), 90.0), "{}", arc(90.0, Vec3::Z));
        assert_eq!(direction(None, Some(Vec3::X)), 0.0);
    }

    #[test]
    fn counters_count_down_and_refill() {
        let fired = |rifle, rockets, grenades| Fired {
            rifle,
            rockets,
            grenades,
            ..Fired::default()
        };
        let none = Picked::default();
        // The rifle's rounds are the play's: a full clip and nine spare.
        let full = Rounds::of(RIFLE_CLIP + crate::combat::RIFLE_SPARE, RIFLE_CLIP);
        assert_eq!(
            ammo(
                Weapon::Rifle,
                fired(0, 0, 0),
                none,
                (full, RIFLE_CLIP),
                None,
                None,
                0
            )[..3],
            [30, 30, 270]
        );
        let used = Rounds {
            clip: 1,
            stored: 120,
        };
        assert_eq!(
            ammo(
                Weapon::Rifle,
                fired(29, 0, 0),
                none,
                (used, RIFLE_CLIP),
                None,
                None,
                0
            )[..3],
            [30, 1, 120]
        );
        // A shotgun reloaded: its own clip size, so its count is full,
        // not 8 of the carbine's 30.
        let shells = Rounds::of(8 + 32, 8);
        assert_eq!(
            ammo(
                Weapon::Rifle,
                fired(0, 0, 0),
                none,
                (shells, 8),
                None,
                None,
                0
            )[..3],
            [8, 8, 32]
        );
        assert_eq!(
            ammo(
                Weapon::Rpg,
                fired(0, 0, 0),
                none,
                (full, RIFLE_CLIP),
                None,
                None,
                0
            )[..3],
            [1, 1, i64::from(RPG_STORED)]
        );
        assert_eq!(
            ammo(
                Weapon::Rpg,
                fired(0, 1, 0),
                none,
                (full, RIFLE_CLIP),
                None,
                None,
                0
            )[2],
            i64::from(RPG_STORED) - 1
        );
        assert_eq!(
            ammo(
                Weapon::Rpg,
                fired(0, 4, 0),
                none,
                (full, RIFLE_CLIP),
                None,
                None,
                0
            )[2],
            i64::from(RPG_STORED)
        );
        // Her own grenades, whatever she has thrown.
        assert_eq!(
            ammo(
                Weapon::Rifle,
                fired(0, 0, 1),
                none,
                (full, RIFLE_CLIP),
                None,
                None,
                3
            )[3],
            3
        );
        // A crate's 20 rockets after three fired: 21 left.
        let crate_ = Picked {
            rockets: 20,
            ..Picked::default()
        };
        assert_eq!(
            ammo(
                Weapon::Rpg,
                fired(0, 3, 0),
                crate_,
                (full, RIFLE_CLIP),
                None,
                None,
                0
            )[2],
            i64::from(RPG_STORED) + 17
        );
        // The launcher's own rounds: "6 / 12" as the crate gives it.
        let launcher = Some(Rounds {
            clip: 6,
            stored: 12,
        });
        assert_eq!(
            ammo(
                Weapon::GrenadeLauncher,
                fired(0, 0, 0),
                none,
                (full, RIFLE_CLIP),
                launcher,
                None,
                0
            )[..3],
            [6, 6, 12]
        );
        // The AMX-30's 40 shells, three fired: alone in the gun box.
        assert_eq!(
            ammo(
                Weapon::Rifle,
                fired(0, 0, 0),
                none,
                (full, RIFLE_CLIP),
                None,
                Some(37),
                0
            )[..3],
            [0, 37, -1]
        );
    }

    #[test]
    fn vehicles_are_named_with_their_faction() {
        assert_eq!(
            vehicle_name("vz_veh_truck_m151"),
            ("truck m151".to_owned(), Some(0xb442_0059))
        );
        assert_eq!(
            vehicle_name("global_veh_68valiant"),
            ("68valiant".to_owned(), None)
        );
    }

    /// The factions' guids the port hands on are the ones the HUD's own
    /// scripts key their flag pictures by.
    #[test]
    fn a_factions_guid_is_the_one_the_hud_keys_its_flag_by() {
        for (f, label) in [
            ("All", "al_veh_x"),
            ("Chi", "ch_veh_x"),
            ("Gur", "gr_veh_x"),
            ("Oil", "oc_veh_x"),
            ("Pir", "pr_veh_x"),
            ("Vza", "vz_veh_x"),
        ] {
            let guid = crate::npc::faction_guid(f);
            assert_eq!(Some(guid), vehicle_name(label).1, "{f}");
            assert_eq!(flag_name(Some(guid)), crate::npc::faction_label(f));
        }
    }

    /// Issue 1748: in a Puma, whose label names no faction, the vehicle box
    /// was told none. It is told the one the scripts give the vehicle, also
    /// when that comes a frame late, and once: the disguise filling up is
    /// the gauge's own event.
    #[test]
    fn the_vehicle_box_is_told_the_faction_the_scripts_give() {
        let mut hud = bare_hud();
        hud.mission
            .run(
                "names = {} levels = {} \
                 MrxGuiInterface = {_GetWidgetsForPlayers = function() return {} end} \
                 MrxGuiBase = {ProcessEventImmediate = function() end} \
                 Event.CreatePersistent(Event.GuiVehicleNameUpdate, {Player.GetLocalPlayer()}, \
                   function(name, faction, works) \
                     table.insert(names, tostring(name) .. ' ' .. \
                       (faction and Sys.GuidToString(faction) or 'none')) end) \
                 Event.CreatePersistent(Event.GuiVehicleDisguiseUpdate, {Player.GetLocalPlayer()}, \
                   function(level, held) \
                     table.insert(levels, level .. ' ' .. tostring(held)) end)",
                "listen",
            )
            .unwrap();
        let read =
            |hud: &Thread, t: &str| -> Vec<String> { hud.mission.lua().globals().get(t).unwrap() };
        let vz = crate::npc::faction_guid("Vza");
        let boarded = HudState {
            dt: 0.1,
            in_vehicle: true,
            vehicle: Some("global_veh_puma".into()),
            vehicle_disguise: true,
            disguise: Some((0.0, false)),
            ..HudState::default()
        };
        hud.feed(&boarded).unwrap();
        assert_eq!(read(&hud, "names").last().unwrap(), "puma none");
        let known = HudState {
            vehicle_faction: Some(vz),
            ..boarded
        };
        hud.feed(&known).unwrap();
        let disguised = HudState {
            disguise: Some((100.0, true)),
            ..known
        };
        hud.feed(&disguised).unwrap();
        hud.feed(&disguised).unwrap();
        let names = read(&hud, "names");
        let last = names.last().unwrap().to_ascii_lowercase();
        assert!(last.contains(&format!("{vz:08x}")), "{names:?}");
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(read(&hud, "levels").last().unwrap().ends_with("true"));
        // A label's own faction only where the scripts give none.
        let truck = HudState {
            vehicle: Some("ch_veh_truck".into()),
            ..HudState::default()
        };
        assert_eq!(vehicle_flag(&truck), Some(crate::npc::faction_guid("Chi")));
        let taken = HudState {
            vehicle_faction: Some(vz),
            ..truck
        };
        assert_eq!(vehicle_flag(&taken), Some(vz));
        // On foot, none, whatever is left over.
        assert_eq!(
            vehicle_flag(&HudState {
                vehicle: None,
                ..taken
            }),
            None
        );
    }

    /// Issue 1748: the disguise tip's flag, its text's argument, is drawn
    /// as a picture and its texture asked for.
    #[test]
    fn the_disguise_tips_flag_is_drawn() {
        let mut strings = m2_assets::StringTable::default();
        strings.strings.insert(
            name_hash("Tutorial.VehicleDisguise.Key1"),
            "Disguised as %s.".to_owned(),
        );
        let mut screen = gui_runtime::Screen::default();
        screen.set_strings(strings);
        let spans = screen.spans("[Tutorial.VehicleDisguise.Key1:[flagvz]]");
        let flag = name_hash("HUD_faction_VZ");
        let look = Look {
            colour: [1.0; 4],
            justify: Anchor::Start,
            reveal: None,
        };
        let (mut out, mut want) = (Vec::new(), Vec::new());
        // A font of no glyphs, its lines 16 high.
        let info = [&[0u8; 8][..], &[16, 0, 16, 0], &[0; 4]].concat();
        let font = Font::parse_sections(&info, &[], &[]).unwrap();
        let rect = [10.0, 20.0, 300.0, 60.0];
        text(&font, &spans, rect, 1.0, look, &mut out, &mut want);
        assert!(want.contains(&flag), "its texture is asked for");
        let drawn: Vec<_> = out.iter().filter(|p| p.texture == Some(flag)).collect();
        assert_eq!(drawn.len(), 1, "{out:?}");
        let [a, _, c, _] = drawn[0].corners;
        assert_eq!([c[0] - a[0], c[1] - a[1]], [16.0, 16.0], "a line high");
        assert_eq!(drawn[0].colour, [1.0; 4]);
        // And the log says so.
        let item = DrawItem::Text {
            widget: 7,
            font: "f".into(),
            text: String::new(),
            spans,
            rect,
            size: 1.0,
            colour: [1.0; 4],
            justification: Anchor::Start,
            reveal: None,
        };
        let names = BTreeMap::from([(7, "tutorial".to_owned())]);
        assert_eq!(
            flags_drawn(&[&item], &names),
            [(flag, "HUD_faction_VZ (text of 7 \"tutorial\")".to_owned())]
        );
    }

    /// Issue 1748, the whole way: from the play's scripts asking for the
    /// disguise tip (`Net.SetTutorialMessage`), through the line the play
    /// hands the HUD and the HUD's tutorial box, to the flag drawn.
    #[test]
    fn the_disguise_tip_the_scripts_ask_for_draws_its_flag() {
        let mut data = m2_game::mission::GameData::default();
        data.strings.strings.insert(
            name_hash("Tutorial.VehicleDisguise.Key1"),
            "Disguised as %s.".to_owned(),
        );
        let mut play = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        play.run(
            "Net.SetTutorialMessage(nil, '[Tutorial.VehicleDisguise.Key1:[flagvz]]', 8, true)",
            "tip",
        )
        .unwrap();
        let line = crate::mission::tutorial(&play).expect("a line was asked for");
        assert_eq!(line.as_deref(), Some("Disguised as [flagvz]."));

        let mut hud = bare_hud();
        hud.mission
            .run(
                "local G = _GuiInternal \
                 local t = G.CreateTextWidget() \
                 G.SetWidgetLocation(t, 0, 0, 600, 20) \
                 G.ActivateWidget(t, true) \
                 local box = {SetText = function(_, s) G.SetTextText(t, s or '') end} \
                 MrxGui = {GetWidgetByNameAndOwner = function(name) \
                   return name == 'tutorial' and box or nil end}",
                "box",
            )
            .unwrap();
        let told = HudState {
            tutorial: line,
            ..HudState::default()
        };
        hud.feed_support(&told, 0.1).unwrap();
        let screen = gui_runtime::screen(hud.mission.lua()).unwrap();
        let items = screen.borrow().draw_list(1280.0, 720.0);
        let item = items
            .iter()
            .find(|i| matches!(i, DrawItem::Text { .. }))
            .expect("the box's text");
        let DrawItem::Text { font, .. } = item else {
            unreachable!()
        };
        // A font of no glyphs, its lines 16 high.
        let info = [&[0u8; 8][..], &[16, 0, 16, 0], &[0; 4]].concat();
        hud.fonts.insert(
            font.to_ascii_lowercase(),
            Font::parse_sections(&info, &[], &[]).unwrap(),
        );
        let (mut out, mut want) = (Vec::new(), Vec::new());
        hud.prims(item, &HudState::default(), &mut out, &mut want);
        let flag = name_hash("HUD_faction_VZ");
        assert!(want.contains(&flag), "its texture is asked for");
        assert!(out.iter().any(|p| p.texture == Some(flag)), "{out:?}");
    }

    #[test]
    fn the_minimap_turns_with_the_camera() {
        // Looking down +x (heading 90): +x is up the map and +z, which
        // was ahead, is to the right.
        let view = MapView {
            rect: [0.0, 0.0, 100.0, 100.0],
            player: [10.0, 0.0, 20.0],
            heading: 90.0,
            range: 100.0,
        };
        let ([x, y], inside) = view.screen(60.0, 20.0);
        assert!(
            inside && (x - 50.0).abs() < 1e-3 && (y - 25.0).abs() < 1e-3,
            "{x} {y}"
        );
        let ([x, y], _) = view.screen(10.0, 70.0);
        assert!(
            (x - 75.0).abs() < 1e-3 && (y - 50.0).abs() < 1e-3,
            "{x} {y}"
        );
        assert!(!view.screen(500.0, 20.0).1);
        // And back: what shows a quarter turn round, halfway out.
        let [wx, wz] = view.world(90.0, 0.5);
        let ([x, y], _) = view.screen(wx, wz);
        assert!(
            (x - 75.0).abs() < 1e-3 && (y - 50.0).abs() < 1e-3,
            "{x} {y}"
        );
        // The map's corners: +x and +z at its left and top.
        assert_eq!(map_uv([ISLAND / 2.0, ISLAND / 2.0]), [0.0, 0.0]);
    }

    #[test]
    fn a_stroke_of_the_movie_map_widens_with_the_map() {
        // A 12 m stroke across the middle of a minimap 200 across.
        let road = Road::stroke(vec![[-50.0, 0.0], [50.0, 0.0]], 12.0);
        let across = |range: f32| {
            let view = MapView {
                rect: [0.0, 0.0, 200.0, 200.0],
                player: [0.0; 3],
                heading: 0.0,
                range,
            };
            let (mut out, mut want) = (Vec::new(), Vec::new());
            road_strokes(
                &view,
                std::slice::from_ref(&road),
                minimap::ROAD,
                &mut out,
                &mut want,
            );
            assert_eq!(out.len(), 1, "solid: one quad");
            let [a, _, _, d] = out[0].corners;
            (a[0] - d[0]).hypot(a[1] - d[1])
        };
        // 12 m of 150 m to the rim, of a radius of 100: 8 across; twice
        // as far out, half as wide.
        assert!((across(150.0) - 8.0).abs() < 1e-3, "{}", across(150.0));
        assert!((across(300.0) - 4.0).abs() < 1e-3);
    }

    #[test]
    fn roads_are_cut_at_the_minimap_rim() {
        // Across the middle of a disc of radius 10 from well outside it.
        let (t0, t1) = clip_to_disc([-20.0, 0.0], [20.0, 0.0], [0.0, 0.0], 10.0).unwrap();
        assert!((t0 - 0.25).abs() < 1e-5 && (t1 - 0.75).abs() < 1e-5);
        // Wholly inside, and wholly outside.
        assert_eq!(
            clip_to_disc([-1.0, 0.0], [1.0, 0.0], [0.0, 0.0], 10.0),
            Some((0.0, 1.0))
        );
        assert_eq!(
            clip_to_disc([-20.0, 15.0], [20.0, 15.0], [0.0, 0.0], 10.0),
            None
        );
    }

    /// A blip with no texture: a black square a unit wider each way under
    /// a plain square in its colour.
    #[test]
    fn a_blip_without_a_texture_is_a_square_outlined_in_black() {
        let green = [0.0, 1.0, 0.0, 1.0];
        let [outline, own] = plain_blip([50.0, 40.0], [3.0, 3.0], 2.0, green, 0.0);
        assert_eq!((outline.texture, own.texture), (None, None));
        assert_eq!(outline.colour, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(own.colour, green);
        let span = |p: &Prim| {
            let xs = p.corners.map(|c| c[0]);
            let ys = p.corners.map(|c| c[1]);
            let lo = |v: [f32; 4]| v.into_iter().fold(f32::MAX, f32::min);
            let hi = |v: [f32; 4]| v.into_iter().fold(f32::MIN, f32::max);
            [lo(xs), lo(ys), hi(xs), hi(ys)]
        };
        // Half size 3 radar units, 2 screen units each: 6 each way; the
        // outline 8.
        assert_eq!(span(&own), [44.0, 34.0, 56.0, 46.0]);
        assert_eq!(span(&outline), [42.0, 32.0, 58.0, 48.0]);
    }

    #[test]
    fn pie_slices_keep_their_wedge() {
        // A quarter from straight up to the right: the top right quarter,
        // bent at the corner.
        let tris = wedge(
            1,
            [0.0, 0.0, 2.0, 2.0],
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
            0.0,
            [0.0, 90.0],
        );
        assert!(!tris.is_empty());
        for t in &tris {
            for [x, y] in t.corners {
                assert!(x > 1.0 - 1e-4 && y < 1.0 + 1e-4, "{x} {y}");
            }
        }
        let near = |c: [f32; 2]| (c[0] - 2.0).abs() + c[1].abs() < 1e-4;
        assert!(tris.iter().any(|t| t.corners.iter().any(|&c| near(c))));
        // The target-health arc's 130..230 lies under the centre.
        let arc = wedge(
            1,
            [0.0, 0.0, 2.0, 2.0],
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
            0.0,
            [130.0, 230.0],
        );
        assert!(
            arc.iter()
                .all(|t| t.corners.iter().all(|c| c[1] > 1.0 - 1e-4))
        );
        assert!(
            wedge(
                1,
                [0.0, 0.0, 2.0, 2.0],
                [0.0; 4],
                [1.0; 4],
                0.0,
                [90.0, 90.0]
            )
            .is_empty()
        );
    }

    #[test]
    fn quads_turn_clockwise() {
        let p = quad(
            None,
            [0.0, 0.0, 2.0, 2.0],
            [0.0, 0.0, 1.0, 1.0],
            [1.0; 4],
            90.0,
        );
        // The top left corner goes to the top right.
        let [x, y] = p.corners[0];
        assert!((x - 2.0).abs() < 1e-5 && y.abs() < 1e-5, "{x} {y}");
    }

    /// #1639: the engine keeps the destination itself; scripts that break
    /// on its event do not lose it.
    #[test]
    fn a_waypoint_is_kept_though_the_scripts_break_on_its_event() {
        let lua = Lua::new();
        lua.load(
            "Player = { GetLocalPlayer = function() return 1 end }
             MrxGui = { SendEvent = function() error('no widget') end }",
        )
        .exec()
        .unwrap();
        let (mut gps, mut log) = (Gps::default(), Vec::new());
        let dest = gps_command("destinationMarker", "2788,-384").unwrap();
        set_gps_dest(&lua, &mut gps, dest, &mut log);
        assert_eq!(gps.dest(), Some([2788.0, -384.0]));
        assert!(log.iter().any(|l| l.contains("no widget")), "{log:?}");
    }

    /// #1639: the minimap draws the route along its roads: turned with
    /// the camera, cut at the rim, in the world's own coordinates (not the
    /// PDA map's, moved by 35 and 40), whether her destination shows or
    /// not. All with the PDA shut.
    #[test]
    fn the_minimap_draws_the_route_to_a_waypoint() {
        use m2_engine::gps_route::{JunctionIn, RoadGraph, RoadIn};
        // East 100 m, then north 400 m.
        let road = |entity, ends, points: &[[f32; 2]]| RoadIn {
            entity,
            ends,
            points: points.iter().map(|p| Vec3::new(p[0], 0.0, p[1])).collect(),
            open: true,
        };
        let junction = |entity, [x, z]: [f32; 2], roads: &[u32]| JunctionIn {
            entity,
            at: Vec3::new(x, 0.0, z),
            roads: roads.to_vec(),
        };
        let graph = RoadGraph::build(
            &[
                road(1, [10, 11], &[[0.0, 0.0], [100.0, 0.0]]),
                road(2, [11, 12], &[[100.0, 0.0], [100.0, 200.0], [100.0, 400.0]]),
            ],
            &[
                junction(10, [0.0, 0.0], &[1]),
                junction(11, [100.0, 0.0], &[1, 2]),
                junction(12, [100.0, 400.0], &[2]),
            ],
            &[],
        );
        let mut gps = Gps::default();
        gps.set(Some([120.0, 410.0]));
        let shut = crate::gps::Frame {
            dt: 0.1,
            graph: Some(&graph),
            her: Some([0.0; 3]),
            pda: None,
            map: false,
        };
        let mut log = Vec::new();
        assert!(gps.step(&shut, &mut log).is_empty());
        let draw = |gps: &Gps, heading: f32| {
            let view = MapView {
                rect: [0.0, 0.0, 300.0, 300.0],
                player: [0.0; 3],
                heading,
                range: 150.0,
            };
            let route = Route {
                ahead: gps.ahead(),
                flow: 0.0,
            };
            let (mut out, mut want) = (Vec::new(), Vec::new());
            let drawn = minimap(
                &view,
                &HudState::default(),
                &[],
                &[],
                &route,
                &mut out,
                &mut want,
            );
            let path = Some(name_hash(PATH_TEXTURE));
            // Each piece's middle line, whole pixels.
            let strokes: Vec<[i32; 4]> = out
                .iter()
                .filter(|p| p.texture == path)
                .map(|p| {
                    let mid = |a: usize, b: usize, i: usize| {
                        ((p.corners[a][i] + p.corners[b][i]) / 2.0).round() as i32
                    };
                    [mid(0, 3, 0), mid(0, 3, 1), mid(1, 2, 0), mid(1, 2, 1)]
                })
                .collect();
            assert_eq!(drawn, strokes.len());
            strokes
        };
        // A pixel a metre, she at 150, 150. North up, east (+x) is to the
        // left; the road north goes for its next point, (100, 200), and ends
        // past the rim, 156 from her in that point's direction.
        assert_eq!(draw(&gps, 0.0), [[150, 150, 50, 150], [50, 150, 80, 10]]);
        // Looking down +x, the first road runs straight up the map.
        assert_eq!(draw(&gps, 90.0), [[150, 150, 150, 50], [150, 50, 290, 80]]);
        gps.set(None);
        assert!(draw(&gps, 0.0).is_empty());
    }

    /// The route's look (0x82388DC0): white, 8 of the 360's pixels wide, the
    /// texture once every 32 of them and on from piece to piece, and moving
    /// away from her.
    #[test]
    fn the_minimaps_route_is_white_dashes_moving_away_from_her() {
        // As at 720 lines: 75 pixels to the rim, and 75 m, a pixel a metre.
        let view = MapView {
            rect: [0.0, 0.0, 150.0, 150.0],
            player: [0.0; 3],
            heading: 0.0,
            range: 75.0,
        };
        let draw = |ahead: &[[f32; 2]], flow: f32| {
            let (mut out, mut want) = (Vec::new(), Vec::new());
            route_strokes(&view, &Route { ahead, flow }, &mut out, &mut want);
            assert_eq!(want, [name_hash(PATH_TEXTURE)]);
            out
        };
        // The second point is 2 m on: too short a piece, so the third's
        // starts at the first.
        let way = [[0.0, 32.0], [0.0, 34.0], [0.0, 48.0]];
        let still = draw(&way, 0.0);
        assert_eq!(still.len(), 2);
        for p in &still {
            assert_eq!((p.colour, p.clamp), ([1.0; 4], false));
            let [a, _, _, d] = p.corners;
            assert!(((a[0] - d[0]).hypot(a[1] - d[1]) - 8.0).abs() < 1e-3);
            assert_eq!([p.uv[0][1], p.uv[3][1]], [0.0, 1.0], "rim to rim");
        }
        let along = |p: &Prim| [p.uv[0][0], p.uv[1][0]];
        assert_eq!(along(&still[0]), [1.0, 2.0], "32 pixels, two dashes");
        assert_eq!(along(&still[1]), [2.0, 2.5]);
        // A quarter second on, what was at her feet is 8 pixels ahead.
        assert_eq!(along(&draw(&way, 0.25)[0]), [0.75, 1.75]);
        // Twice the radar, twice the route.
        let big = MapView {
            rect: [0.0, 0.0, 300.0, 300.0],
            ..view
        };
        let mut out = Vec::new();
        let route = Route {
            ahead: &way,
            flow: 0.0,
        };
        route_strokes(&big, &route, &mut out, &mut Vec::new());
        assert_eq!(along(&out[0]), [1.0, 2.0]);
    }

    /// A HUD with no game data: an empty archive, and no scripts.
    pub(super) fn bare_hud() -> Thread {
        // A header alone: no types, blocks, assets or paths.
        let end = 0x48u32.to_le_bytes();
        let zero = 0u32.to_le_bytes();
        let mut wad = [*b"FFCS", 2u32.to_le_bytes(), zero].concat();
        for chunk in [b"INDX", b"DATA", b"CSUM", b"ASET", b"PTHS"] {
            wad.extend([*chunk, end, zero].concat());
        }
        // A file of its own: these tests run at once, and one read the file
        // another had just emptied to write it again.
        static MADE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let nth = MADE.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("m2-empty-{}-{nth}.wad", std::process::id()));
        std::fs::write(&path, wad).unwrap();
        let open = || AssetSource::new(BufReader::new(File::open(&path).unwrap())).unwrap();
        let data = m2_game::mission::GameData::default();
        let mission = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        let movies = Movies {
            assets: open(),
            libraries: HashMap::new(),
            fonts: None,
        };
        Thread::new(
            mission,
            open(),
            [None, None],
            BTreeMap::new(),
            movies,
            Mode::Hud,
        )
    }

    /// The pause menu's scripts hear `messageButton` themselves, for their
    /// Medevac box: the autosave's notice is closed on its button all the
    /// same, and any other box's button is still the scripts'.
    #[test]
    fn the_autosaves_notice_closes_though_the_scripts_hear_its_button() {
        let mut hud = bare_hud();
        let lua = hud.mission.lua().clone();
        // Their handler does nothing with no Medevac asked about; here it
        // counts what it hears.
        let menu: u32 = lua
            .load(
                r#"
                local G = _GuiInternal
                local menu = G.CreateFlashWidget()
                heard = 0
                G.SetFlashCallback(menu, "messageButton", function()
                    heard = heard + 1
                end, {})
                return menu
                "#,
            )
            .eval()
            .unwrap();
        let heard = || lua.globals().get::<u32>("heard").unwrap();
        hud.pause_movie = Some((menu, 0));
        let settings = crate::pause::Settings::default();
        hud.pause_native.calls(&settings);
        let mut log = Vec::new();
        let mut say = |hud: &mut Thread, command: &str| -> Vec<&'static str> {
            hud.hear_commands(vec![(menu, (command.into(), "1".into()))], &mut log);
            hud.pause_answers(&mut log);
            let calls = hud.pause_native.calls(&settings);
            calls.into_iter().map(|c| c.0).collect()
        };
        assert!(say(&mut hud, "messageButton").is_empty());
        assert_eq!(heard(), 1);
        assert_eq!(
            say(&mut hud, "messageCantOverwriteAutosave"),
            ["onlineMessage"]
        );
        assert_eq!(say(&mut hud, "messageButton"), ["onlineMessageClose"]);
        assert_eq!(heard(), 1);
        // Closed: the next box's button is the scripts' again.
        assert!(say(&mut hud, "messageButton").is_empty());
        assert_eq!(heard(), 2);
    }

    /// The PDA's cues its map loops, as the made-up movie below says them.
    const PAN: &str = "ui_PDA_Map_Pan_lp";

    /// A HUD whose PDA is open: a made-up movie that pans while the left
    /// button is down, starts and stops its sound with it, and stops it as
    /// it is told to close. `lets_go`: it hears the release.
    fn hud_with_a_pda(lets_go: bool) -> Thread {
        use flash::avm1::{Avm, Native, ObjKind, Object, Value};
        use flash::player::Player;
        let loops: Native = |a: &mut Avm, _: &mut Player, _: &Value, _: &[Value]| {
            a.commands.push(("Sound.Loop".into(), PAN.into()));
            Value::Undefined
        };
        let stops: Native = |a: &mut Avm, _: &mut Player, _: &Value, _: &[Value]| {
            a.commands.push(("Sound.Stop".into(), PAN.into()));
            Value::Undefined
        };
        let mut hud = bare_hud();
        let mut lib = flash::Library::default();
        (lib.size, lib.frame_rate) = ([1280.0, 720.0], 30.0);
        lib.root = Rc::new(flash::player::Timeline {
            frames: vec![Vec::new()],
            ..flash::player::Timeline::default()
        });
        let lib = Rc::new(lib);
        let mut movies = hud.movies.borrow_mut();
        movies.libraries.insert("topbar".into(), Some(lib.clone()));
        drop(movies);
        let lua = hud.mission.lua();
        lua.load(
            r#"
            local G = _GuiInternal
            pda = G.CreateFlashWidget()
            G.SetFlashSwfFile(pda, "topbar")
            G.SetWidgetLocation(pda, 0, 0, 640, 480)
            G.ActivateWidget(pda, true)
            "#,
        )
        .exec()
        .unwrap();
        for _ in 0..3 {
            hud.frame(&open_pda(&[]));
        }
        assert!(hud.pda_shown, "its movie is drawn");
        let m = hud.flash.values_mut().next().unwrap();
        // Where the app draws it: over the whole screen.
        m.drawn.set(Some([0.0, 0.0, 1280.0, 720.0]));
        let native = |f| Value::Object(Object::new(ObjKind::Native(f), None));
        let mouse = m.rt.avm.object();
        let press = native(loops);
        let stop = native(stops);
        mouse.borrow_mut().set("onMouseDown", press);
        if lets_go {
            mouse.borrow_mut().set("onMouseUp", stop.clone());
        }
        m.rt.avm.mouse_listeners.push(Value::Object(mouse));
        m.rt.set_variable("requestClose", stop.clone());
        let map = m.rt.player.load_level(1, lib);
        let map = m.rt.avm.clip_object(map);
        map.borrow_mut().set("soundPanStop", stop);
        hud
    }

    /// The HUD's state with the PDA open, from the window's `events` as the
    /// app hands them on.
    fn open_pda(events: &[egui::Event]) -> HudState {
        let at = events.iter().rev().find_map(|e| match e {
            egui::Event::PointerMoved(p) => Some(*p),
            _ => None,
        });
        let (pointer, clicks) = pointer_input(events, at);
        let mut state = HudState {
            size: [1280.0, 720.0],
            dt: 1.0 / 60.0,
            pointer,
            clicks,
            ..HudState::default()
        };
        state.support.pda = true;
        state
    }

    /// One frame of `hud` on `state`; `on` is the interface's loops playing,
    /// kept as the app keeps them: the stops first, then the starts.
    fn hear(hud: &mut Thread, on: &mut Vec<String>, state: &HudState) {
        let Output::Frame { pause, .. } = hud.frame(state) else {
            panic!("the HUD failed");
        };
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        on.retain(|c| !pause.news.stops.iter().any(|s| same(s, c)));
        on.extend(pause.news.sounds);
    }

    fn button(at: [f32; 2], pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at.into(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        }
    }

    /// The PDA with the button pressed on its map: it pans, and is heard.
    fn panning(lets_go: bool) -> (Thread, Vec<String>) {
        let (mut hud, mut on) = (hud_with_a_pda(lets_go), Vec::new());
        let at = [600.0, 300.0];
        let press = [egui::Event::PointerMoved(at.into()), button(at, true)];
        hear(&mut hud, &mut on, &open_pda(&press));
        assert_eq!(on, [PAN], "the pan is heard");
        for _ in 0..60 {
            hear(&mut hud, &mut on, &open_pda(&[]));
        }
        assert_eq!(on, [PAN], "while the button is down");
        (hud, on)
    }

    /// #1640: the pan sound ends with the button, let go on the map, off
    /// the window, or by the window losing the focus, which sends none.
    #[test]
    fn the_pan_sound_stops_as_the_button_is_let_go() {
        let outside = [-300.0, 900.0];
        for events in [
            vec![button([600.0, 300.0], false)],
            vec![
                egui::Event::PointerGone,
                egui::Event::PointerMoved(outside.into()),
                button(outside, false),
            ],
            vec![egui::Event::WindowFocused(false)],
        ] {
            let (mut hud, mut on) = panning(true);
            hear(&mut hud, &mut on, &open_pda(&events));
            assert!(on.is_empty(), "{events:?}: {on:?}");
        }
    }

    /// The pause menu opened over the PDA has the mouse: the map hears its
    /// button let go, though it is still down.
    #[test]
    fn the_pause_menu_over_the_pda_lets_the_button_go() {
        let (mut hud, mut on) = panning(true);
        let lib = hud.movies.borrow().libraries["topbar"].clone();
        let mut movies = hud.movies.borrow_mut();
        movies.libraries.insert(PAUSE_MOVIE.into(), lib);
        drop(movies);
        let lua = hud.mission.lua();
        lua.load(format!(
            "local G = _GuiInternal
             local menu = G.CreateFlashWidget()
             G.SetFlashSwfFile(menu, '{PAUSE_MOVIE}')
             G.ActivateWidget(menu, true)"
        ))
        .exec()
        .unwrap();
        for _ in 0..3 {
            hear(&mut hud, &mut on, &open_pda(&[]));
        }
        assert!(hud.pause_up() && hud.pda_shown);
        assert!(on.is_empty(), "{on:?}");
    }

    /// The map hears a release while it is not drawn, and none whose press
    /// it never had: the window tells of one each time it loses the focus.
    #[test]
    fn the_map_hears_the_release_of_its_own_press_alone() {
        let (mut hud, mut on) = panning(true);
        hud.flash.values().next().unwrap().drawn.set(None);
        let release = open_pda(&[button([600.0, 300.0], false)]);
        hear(&mut hud, &mut on, &release);
        assert!(on.is_empty(), "{on:?}");

        let mut hud = hud_with_a_pda(true);
        let lost = open_pda(&[egui::Event::WindowFocused(false)]);
        let Output::Frame { pause, .. } = hud.frame(&lost) else {
            panic!("the HUD failed");
        };
        assert!(pause.news.stops.is_empty(), "{:?}", pause.news.stops);
    }

    /// The game hears from the HUD's thread that its script has the PDA
    /// open, once it runs; with no HUD it is told nothing.
    #[test]
    fn the_game_hears_the_huds_pda() {
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        let (tx, rx) = (channel().0, channel().1);
        let mut hud = GameHud::with(tx, rx, None);
        crate::hear_pda(&mut game, Some(&hud));
        assert_eq!(game.pda_open, None, "still loading");
        let mut thread = hud_with_a_pda(true);
        for (says, open) in [("pda", true), ("0", false)] {
            let lua = thread.mission.lua();
            lua.load(format!("_GuiInternal.SetPlayerPDAWidget(1, {says})"))
                .exec()
                .unwrap();
            hud.take(thread.frame(&open_pda(&[])));
            crate::hear_pda(&mut game, Some(&hud));
            assert_eq!(game.pda_open, Some(open));
        }
        crate::hear_pda(&mut game, None);
        assert_eq!(game.pda_open, None);
    }

    /// #1640: `MrxGuiPda` tells the map's movie to close and deletes its
    /// widget in one go. The movie hears it all the same, and no loop of
    /// its is left on, also when it was told nothing.
    #[test]
    fn closing_the_pda_with_the_button_down_stops_the_pan_sound() {
        for close in [
            "_GuiInternal.CallFlashScriptFunction(pda, 'requestClose', true)
             _GuiInternal.DeleteWidget(pda)",
            "_GuiInternal.DeleteWidget(pda)",
            "_GuiInternal.RestartFlash(pda)",
        ] {
            let (mut hud, mut on) = panning(true);
            hud.mission.lua().load(close).exec().unwrap();
            let mut shut = open_pda(&[]);
            shut.support.pda = false;
            hear(&mut hud, &mut on, &shut);
            assert!(on.is_empty(), "{close}: {on:?}");
            // Its button is let go after: nothing starts again.
            for _ in 0..30 {
                hear(&mut hud, &mut on, &shut);
            }
            assert!(on.is_empty(), "{close}: {on:?}");
        }
    }

    /// A movie that leaves its pan sound on after the button is let go is
    /// told to stop it once the map has lain still.
    #[test]
    fn a_pan_sound_left_on_stops_once_the_map_is_at_rest() {
        let (mut hud, mut on) = panning(false);
        hear(
            &mut hud,
            &mut on,
            &open_pda(&[button([600.0, 300.0], false)]),
        );
        assert_eq!(on, [PAN]);
        for _ in 0..20 {
            hear(&mut hud, &mut on, &open_pda(&[]));
        }
        assert!(on.is_empty(), "{on:?}");
    }

    /// 0x82321D40: the PDA's script says it is open by giving its movie,
    /// and closed by giving none; its key alone says neither. With her
    /// place scripted, as in an HQ, it gives none and asks for the state
    /// itself.
    #[test]
    fn the_pda_is_open_when_its_script_says_so() {
        let mut hud = hud_with_a_pda(true);
        let mut open = |lua: &str| {
            hud.mission.lua().load(lua).exec().unwrap();
            let Output::Frame { pause, .. } = hud.frame(&open_pda(&[])) else {
                panic!("the HUD failed");
            };
            pause.pda_open
        };
        assert!(!open(""));
        assert!(open("_GuiInternal.SetPlayerPDAWidget(1, pda)"));
        assert!(!open("_GuiInternal.SetPlayerPDAWidget(1, 0)"));
        assert!(open(
            "_GuiInternal.SetPlayerPDAWidget(1, 0) Sys.RequestGameState('PDA')"
        ));
        assert!(open(""), "it stays so");
        assert!(!open("_GuiInternal.SetPlayerPDAWidget(1, 0)"));
    }

    /// The contract's time shown stands with the PDA open (`GuiGameTimer`
    /// is given none), while its own screen's time (`GuiUpdate`) runs.
    #[test]
    fn the_shown_game_time_stands_while_the_pda_pauses() {
        let mut hud = bare_hud();
        let lua = hud.mission.lua();
        lua.load(
            "game, screen = 0, 0
             Event.CreatePersistent(Event.GuiGameTimer, {}, function(t) game = game + t end)
             Event.CreatePersistent(Event.GuiUpdate, {}, function(t) screen = screen + t end)",
        )
        .exec()
        .unwrap();
        let mut state = open_pda(&[]);
        let mut second = |waits: bool| -> [f64; 2] {
            state.world_waits = waits;
            let read = |h: &Thread| {
                ["game", "screen"].map(|n| h.mission.lua().globals().get::<f64>(n).unwrap())
            };
            let before = read(&hud);
            for _ in 0..60 {
                hud.frame(&state);
            }
            let after = read(&hud);
            [0, 1].map(|i| ((after[i] - before[i]) * 10.0).round() / 10.0)
        };
        assert_eq!(second(false), [1.0, 1.0]);
        assert_eq!(second(true), [0.0, 1.0]);
        assert_eq!(second(false), [1.0, 1.0]);
    }

    /// The log's account of the minimap's disc names a second minimap and a
    /// backdrop over it, and nothing beside it.
    #[test]
    fn the_minimaps_layers_are_what_covers_its_middle() {
        let map = |widget, rect| DrawItem::Minimap {
            widget,
            rect,
            player: None,
            rotation: 0.0,
            range: None,
        };
        let fill = |widget, rect| DrawItem::Fill {
            widget,
            colour: [0.0, 0.0, 0.0, 0.5],
            rect,
        };
        let disc = [100.0, 100.0, 300.0, 300.0];
        let drew = [
            fill(1, [0.0, 0.0, 1280.0, 720.0]),
            map(2, disc),
            map(3, disc),
            // Beside the disc, and across only a part of it.
            fill(4, [400.0, 100.0, 500.0, 300.0]),
            fill(5, [100.0, 100.0, 300.0, 180.0]),
        ];
        let drew: Vec<&DrawItem> = drew.iter().collect();
        let stack: Vec<u32> = minimap_stack(&drew).iter().map(|i| widget_of(i)).collect();
        assert_eq!(stack, [1, 2, 3]);
        assert!(minimap_stack(&drew[..1]).is_empty());
    }

    /// #1639: play's waypoint as the HUD runs it: on the minimap, and gone
    /// once the scripts clear the GPS, play's or the HUD's own.
    #[test]
    fn the_hud_draws_the_waypoint_and_forgets_it_when_the_scripts_clear_it() {
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        game.gps_clears = 1;
        assert_eq!(HudState::of(&mut game).gps_clears, 1);

        let mut hud = bare_hud();
        let graph = std::sync::Arc::new(crate::gps::tests::corner());
        let set = HudState {
            dt: 0.1,
            road_graph: Some(graph),
            position: Some([5.0, 0.0, 3.0]),
            gps_dest: Some([310.0, 290.0]),
            ..HudState::default()
        };
        let draw = |hud: &Thread| {
            let item = DrawItem::Minimap {
                widget: 1,
                rect: [0.0, 0.0, 300.0, 300.0],
                player: Some([5.0, 0.0, 3.0]),
                rotation: 0.0,
                range: Some(150.0),
            };
            let (mut out, mut want) = (Vec::new(), Vec::new());
            hud.prims(&item, &HudState::default(), &mut out, &mut want);
            let path = Some(name_hash(PATH_TEXTURE));
            out.iter().filter(|p| p.texture == path).count()
        };
        hud.frame(&set);
        assert!(draw(&hud) > 0, "no route on the minimap");

        // Play's scripts, through the game's count.
        let cleared = HudState {
            gps_dest: None,
            gps_clears: 1,
            ..set.clone()
        };
        hud.frame(&cleared);
        assert_eq!(hud.gps.dest(), None);
        assert_eq!(draw(&hud), 0);

        // The HUD's own scripts.
        hud.frame(&HudState {
            gps_clears: 1,
            ..set.clone()
        });
        assert!(hud.gps.dest().is_some());
        hud.mission
            .run("Player.ClearGPS(Player.GetLocalPlayer())", "clear")
            .unwrap();
        hud.frame(&cleared);
        assert_eq!(hud.gps.dest(), None);

        // And at the route's end (0x82387F30).
        let near = HudState {
            position: Some([300.0, 0.0, 275.0]),
            gps_clears: 1,
            ..set.clone()
        };
        hud.frame(&near);
        assert_eq!(hud.gps.dest(), None, "arrived");
        assert_eq!(draw(&hud), 0);
    }

    /// #1747: aboard a helicopter the gun box shows the weapon the switch
    /// has chosen, her pods too though their rounds aren't counted down,
    /// and out of it her own again.
    #[test]
    fn the_gun_box_shows_the_vehicles_weapon_aboard_and_hers_after() {
        let heli = crate::combat::tests::gunship(0.0);
        // Two guns coupled to fire together: their clips added up
        // (0x8234D030).
        let mut pair = crate::combat::tests::gunship(0.0);
        pair.spec.armed[0].nodes = vec![Some(0)];
        let mut other = pair.spec.armed[0].clone();
        other.nodes = vec![Some(1)];
        pair.spec.armed.push(other);
        assert_eq!(seat_gun(&pair, 0, 0).map(|g| g.left), Some(600));
        let own = m2_engine::weapons::GunUi {
            icon: 0x30,
            reticle: 0x31,
            crosshair: true,
            reticle_type: 0,
            health_type: 0,
        };
        let state = |seat_gun: Option<SeatGun>, in_vehicle| HudState {
            dt: 0.1,
            in_vehicle,
            seat_gun,
            gun: Some((9, "Assault Rifle".into(), own)),
            rifle: Rounds::of(120, 30),
            rifle_clip: 30,
            ..HudState::default()
        };
        let mut hud = bare_hud();
        hud.mission
            .run(
                "Event.__m2_fire = function(kind, t) \
                 if kind == 'GuiWeaponEquippedUpdate' and t.uNewCurrentGun then \
                 gunIcon = t.uNewCurrentGun; gunTold = (gunTold or 0) + 1 end \
                 if kind == 'GuiAmmoUpdate' then \
                 gunRounds = t.PrimaryCurrentAmmo; gunStored = t.PrimaryStoredAmmo end \
                 return 1 end",
                "listen",
            )
            .unwrap();
        for guid in [RIFLE_GUID, CANNON_GUID] {
            let mut world = hud.mission.world().borrow_mut();
            world.insert(guid, Object::new("", [0.0; 3]));
        }
        let mut shown = |s: HudState, guid: u32| {
            hud.feed_guns(&s).unwrap();
            let globals = hud.mission.lua().globals();
            let name = hud.mission.world().borrow().objects[&guid].name.clone();
            (
                globals.get::<String>("gunIcon").unwrap(),
                name,
                globals.get::<i64>("gunRounds").unwrap(),
                globals.get::<i64>("gunStored").unwrap(),
                globals.get::<u32>("gunTold").unwrap(),
            )
        };
        let hers = |told| (by_hash(0x30), "Assault Rifle".to_owned(), 30, 90, told);
        assert_eq!(shown(state(None, false), RIFLE_GUID), hers(1));
        // The machine gun, its 300 rounds; then both pods' 8 rockets each.
        let mg = seat_gun(&heli, 0, 0);
        let pods = seat_gun(&heli, 0, 1);
        // Three rockets fired leave 13 of the 16 (0x8234D030).
        let mut used = crate::combat::tests::gunship(0.0);
        let launcher = used.spec.armed[1].clone();
        assert!((0..3).all(|_| used.take_round(&launcher, 0)));
        assert_eq!(seat_gun(&used, 0, 1).map(|g| g.left), Some(13));
        assert_eq!(
            shown(state(mg.clone(), true), CANNON_GUID),
            (by_hash(0x10), "gun 1".to_owned(), 300, -1, 2)
        );
        assert_eq!(
            shown(state(pods.clone(), true), CANNON_GUID),
            (by_hash(0x20), "gun 2".to_owned(), 16, -1, 3)
        );
        // Told once a change, not every frame.
        assert_eq!(shown(state(pods, true), CANNON_GUID).4, 3);
        // Out: her own gun and rounds.
        assert_eq!(shown(state(None, false), RIFLE_GUID), hers(4));
        // A passenger fires nothing: hers aboard too.
        assert_eq!(seat_gun(&heli, crate::combat::NO_GUN, 0), None);
        // A weapon with no `WeaponUI` has no picture: hers stays.
        let bare = mg.map(|g| SeatGun { ui: None, ..g });
        assert_eq!(shown(state(bare, true), RIFLE_GUID), hers(5));
    }

    /// `--mounted-gun-check`'s verdict on three made-up guns: good, each
    /// drawn on its mount and shown by the HUD's own feeding.
    #[test]
    fn the_mounted_gun_check_is_met() {
        use crate::mounted_gun_check::{Mounted, game, judge};
        use m2_engine::weapons::{Armament, GunUi, Mount};
        use m2_math::glam::Mat4;
        let armed = |k: u32| {
            let mut w = crate::combat::tests::gun(k, 50, false);
            w.model = Some(0xbb00 + k);
            w.ui = Some(GunUi {
                icon: 0x50 + k,
                reticle: 0x40 + k,
                crosshair: false,
                reticle_type: 0,
                health_type: 1,
            });
            w
        };
        let mut index = m2_engine::world::WorldIndex::default();
        let mut guns = Vec::new();
        for k in 1..=3 {
            let (template, weapon) = (0x8000_0010 + k, armed(k));
            let mount = Mount {
                link: 1,
                weapon: k,
                hardpoint: 3,
            };
            let arms = &mut index.template_db.arms;
            arms.weapons.insert(k, weapon.clone());
            arms.armaments.insert(
                template,
                Armament {
                    mounts: vec![mount],
                    ..Armament::default()
                },
            );
            guns.push(Mounted {
                entity: k,
                template,
                at: Vec3::new(100.0 * k as f32, 50.0, 0.0),
                weapon,
                hardpoint: 3,
            });
        }
        let mut world = m2_engine::World::by_hand(index).unwrap();
        let mut backend = m2_render::RecordingBackend::new();
        let mut scene = crate::scene::Scene::new(&mut backend).unwrap();
        let mut cpu = m2_engine::osprey::model();
        cpu.pieces.truncate(1);
        cpu.pieces[0].node = None;
        for g in &guns {
            let up = Mat4::from_translation(Vec3::Y);
            let physics = &mut world.physics;
            (scene.props).show_mount_for_test(physics, g.entity, g.at, g.template, (3, up));
            let gpu =
                m2_engine::GpuModel::upload(&mut backend, &mut scene.materials, &cpu).unwrap();
            let hash = g.weapon.model.unwrap();
            (scene.arsenal).add_model(hash, gpu, (Vec3::ZERO, None), None);
        }
        scene.world = Some(world);
        let mut game = game(scene, &armed(9));
        let mut hud = bare_hud();
        hud.mission
            .run(
                "Event.__m2_fire = function(kind, t) \
                 if kind == 'GuiWeaponEquippedUpdate' and t.uNewCurrentGun then \
                 seen = t.uReticleTexture end return 1 end",
                "listen",
            )
            .unwrap();
        let mut asked = Vec::new();
        let ok = judge(&mut game, &mut backend, &guns, &mut |s, want| {
            asked.push(want);
            hud.feed_guns(s).unwrap();
            let seen: String = hud.mission.lua().globals().get("seen").unwrap();
            s.reticle.is_some() && seen == by_hash(want)
        });
        assert!(ok.unwrap());
        assert_eq!(asked, [0x41, 0x49, 0x42, 0x49, 0x43, 0x49]);
    }

    /// An emplaced gun she mans shows its own reticle, picture, rounds and
    /// spread, each its own, and off it her carried gun's are told again
    /// (PmcCon031, playtest of 2026-12-24: the reticle was missing at the
    /// guns and after).
    #[test]
    fn a_mounted_gun_shows_its_own_reticle_and_hers_returns() {
        let ui = |icon, reticle, crosshair| m2_engine::weapons::GunUi {
            icon,
            reticle,
            crosshair,
            reticle_type: 0,
            health_type: 1,
        };
        let mut backend = m2_render::NullBackend::new();
        let scene = crate::scene::Scene::new(&mut backend).unwrap();
        let camera = crate::camera::FlyCamera::looking_at(Vec3::ZERO, Vec3::Z);
        let mut game = Game::new(scene, camera);
        game.combat.rifle.template = Some(9);
        game.combat.rifle.ui = Some(ui(0x30, 0x31, true));
        let mut hud = bare_hud();
        hud.mission
            .run(
                "Event.__m2_fire = function(kind, t) \
                 if kind == 'GuiWeaponEquippedUpdate' and t.uNewCurrentGun then \
                 seen = t.uNewCurrentGun .. ' ' .. t.uReticleTexture .. ' ' .. \
                 tostring(t.bReticleCrosshair) .. ' ' .. t.sReticleType end \
                 if kind == 'GuiAmmoUpdate' then rounds = t.PrimaryCurrentAmmo end \
                 return 1 end",
                "listen",
            )
            .unwrap();
        let mut shown = |game: &mut Game| {
            let s = HudState::of(game);
            assert!(!s.in_vehicle, "her health box stays hers");
            hud.feed_guns(&s).unwrap();
            let globals = hud.mission.lua().globals();
            let seen: String = globals.get("seen").unwrap();
            (seen, globals.get::<i64>("rounds").unwrap(), s.spread)
        };
        let told = |icon, reticle, cross| {
            let (icon, reticle) = (by_hash(icon), by_hash(reticle));
            format!("{icon} {reticle} {cross} Normal")
        };
        let hers = shown(&mut game);
        assert_eq!(hers.0, told(0x30, 0x31, true));
        for (k, reticle, cross) in [(1, 0x41, false), (2, 0x42, false), (3, 0x43, true)] {
            let mut gun = crate::combat::tests::gun(k, 50 + k, false);
            gun.ui = Some(ui(0x50 + k, reticle, cross));
            gun.feel.scatter = [0.0, 0.0, 0.0, 0.0, k as f32, k as f32, 0.0];
            game.combat.manned = Some(crate::mounted_gun_check::manned(k, gun, 3));
            let at = shown(&mut game);
            assert_eq!(at.0, told(0x50 + k, reticle, cross));
            assert_eq!(at.1, i64::from(50 + k));
            assert_ne!(at.2, hers.2, "gun {k}'s own spread");
            game.combat.manned = None;
            assert_eq!(shown(&mut game), hers, "off gun {k}");
        }
    }

    /// The map movie's beacon commands reach the GUI as the engine's GPS
    /// destination events, read as `"%d,%d"`.
    #[test]
    fn the_maps_beacon_becomes_the_gps_destination_event() {
        let lua = Lua::new();
        lua.load(
            r#"
            sent = {}
            Player = { GetLocalPlayer = function() return "her" end }
            MrxGui = { SendEvent = function(e)
                table.insert(sent, e.EventType .. " " .. tostring(e.uPlayerGuid) .. " "
                    .. tostring(e.PosX) .. " " .. tostring(e.PosZ))
            end }
            "#,
        )
        .exec()
        .unwrap();
        let (mut gps, mut log) = (Gps::default(), Vec::new());
        let mut hear = |command, arg| {
            let dest = gps_command(command, arg)?;
            set_gps_dest(&lua, &mut gps, dest, &mut log);
            Some(gps.dest())
        };
        assert_eq!(
            hear("destinationMarker", "2788,-384"),
            Some(Some([2788.0, -384.0]))
        );
        assert_eq!(hear("removeDestinationMarker", "2788,-384"), Some(None));
        assert_eq!(hear("destinationMarker", "nowhere"), None);
        assert_eq!(hear("TrackBlip", "1"), None);
        let sent: Vec<String> = lua.globals().get("sent").unwrap();
        assert_eq!(
            sent,
            ["SetGPSDest her 2788 -384", "ClearGPSDest her nil nil"]
        );
        assert_eq!(parse_pair(" 12.7,-3x"), Some([12, -3]));
        assert_eq!(parse_pair("12"), None);
    }

    /// The lock-on reticle's type and the place its target box is told.
    #[test]
    fn the_lock_on_reticle_is_told_as_the_script_reads_it() {
        assert_eq!(reticle_type(true, false, None), "Homing");
        assert_eq!(reticle_type(false, false, None), "Normal");
        // The designator in her hands comes before the weapon behind it.
        assert_eq!(reticle_type(true, true, Some(0)), "Laser");
        // By the weapon's own record: 1, 3 and 4; the guns' 0 and the TOW
        // launchers' 2 are the normal one.
        let by_data = |n| reticle_type(false, false, Some(n));
        assert_eq!(
            [0, 1, 2, 3, 4].map(by_data),
            ["Normal", "Homing", "Normal", "Laser", "None"]
        );
        // The Stinger's 10 degree cone at 16:9: as far across the screen
        // as up it (the same share of 640 x 16 as of 480 x 9).
        let [w, h] = stinger_frame(10.0, 16.0 / 9.0);
        assert!(
            (w - 202.1).abs() < 0.2 && (h - 202.1).abs() < 0.2,
            "{w} {h}"
        );
        // Whatever the screen's shape: the cone is round.
        let [w, h] = stinger_frame(10.0, 4.0 / 3.0);
        assert!((w - h).abs() < 1e-3, "{w} {h}");
        assert_eq!(health_type(1), "straight (bottom)");
        assert_eq!([0, 2].map(health_type), ["curved", "curved"]);
        let lua = Lua::new();
        let Value::Table(on) = laser_state(&lua, true).unwrap() else {
            panic!()
        };
        assert!(on.get::<bool>("bActive").unwrap());
        assert_eq!(on.get::<f64>("nTime").unwrap(), 1.0);
        let Value::Table(off) = laser_state(&lua, false).unwrap() else {
            panic!()
        };
        assert!(!off.get::<bool>("bActive").unwrap());
        assert!(off.get::<Value>("nTime").unwrap().is_nil());
        // At 4:3 the virtual screen is the screen; at 16:9 its edges are
        // 106.7 units past the virtual screen's on each side.
        assert_eq!(stinger_place([0.0, 0.0], 16.0 / 9.0), [320.0, 240.0]);
        assert_eq!(stinger_place([-1.0, 1.0], 4.0 / 3.0), [0.0, 0.0]);
        assert_eq!(stinger_place([1.0, -1.0], 4.0 / 3.0), [640.0, 480.0]);
        let [x, y] = stinger_place([1.0, -1.0], 16.0 / 9.0);
        assert!((x - 746.67).abs() < 0.01 && y == 480.0, "{x} {y}");
    }

    /// With `M2_INSTALL` set: the save icon's skull and "Saving" come up
    /// left of the objective box and clear of it, and go again (#1548).
    /// CPU only (`cargo test -p m2-alpha the_save_icon -- --ignored`).
    #[test]
    #[ignore = "needs the player's install"]
    fn the_save_icon_shows_with_its_skull_clear_of_the_objective_box() {
        use std::time::Duration;
        let root = std::env::var_os("M2_INSTALL").expect("M2_INSTALL");
        let install = Install::find(std::path::Path::new(&root)).unwrap();
        let mut hud = GameHud::start(&install, crate::hero::Hero::Chris, 100.0);
        let ctx = egui::Context::default();
        let mut state = HudState {
            size: [1280.0, 720.0],
            dt: 1.0 / 30.0,
            hp: 100.0,
            ..HudState::default()
        };
        let mut run = |state: &HudState, n: u32| {
            for _ in 0..n {
                hud.update_and_wait(&ctx, state.clone(), Duration::from_secs(5));
            }
            let skull = name_hash("global_loading_skull");
            let right = hud
                .prims
                .iter()
                .filter(|p| p.texture == Some(skull))
                .flat_map(|p| p.corners)
                .map(|c| c[0])
                .fold(None, |m: Option<f32>, x| Some(m.map_or(x, |m| m.max(x))));
            let read = hud.textures.get(&skull).is_some_and(Option::is_some);
            (right, read)
        };
        assert_eq!(run(&state, 60).0, None);
        state.saving = true;
        let (right, read) = run(&state, 2);
        // The objective box starts at 396 of 1280.
        assert!(right.is_some_and(|x| x < 230.0), "{right:?}");
        assert!(read, "the skull's texture");
        state.saving = false;
        assert_eq!(run(&state, 2).0, None);
    }

    /// With `M2_INSTALL` set: the game's own HUD scripts, the satellite's
    /// view opened and closed as the play drives it, then a dialog box's
    /// accept press (`BUTTON_PAD2_D`, as the HQ's Accept box gets it):
    /// the overlay's timing wheel must not pop up or beep after the view
    /// closed (playtest of e8749a2a: it beeped through Fiona's briefing).
    /// CPU only (`cargo test -p m2-alpha satellite_overlay -- --ignored
    /// --nocapture`).
    #[test]
    #[ignore = "needs the player's install"]
    fn the_satellite_overlay_stays_quiet_once_closed() {
        use std::time::Duration;
        let root = std::env::var_os("M2_INSTALL").expect("M2_INSTALL");
        let install = Install::find(std::path::Path::new(&root)).unwrap();
        let mut hud = GameHud::start(&install, crate::hero::Hero::Chris, 100.0);
        let ctx = egui::Context::default();
        let base = HudState {
            size: [1280.0, 720.0],
            dt: 1.0 / 30.0,
            hp: 100.0,
            ..HudState::default()
        };
        let mut heard: Vec<(u32, String)> = Vec::new();
        let frame =
            |hud: &mut GameHud, heard: &mut Vec<(u32, String)>, n: u32, state: &HudState| {
                hud.update_and_wait(&ctx, state.clone(), Duration::from_secs(5));
                let news = hud.take_pause_news();
                heard.extend(news.sounds.into_iter().map(|s| (n, s)));
            };
        for n in 0..300 {
            if hud.ready() || hud.failed() {
                break;
            }
            frame(&mut hud, &mut heard, n, &base);
        }
        assert!(hud.ready() && !hud.failed(), "the HUD's scripts ran");
        let mut open = base.clone();
        open.support.satellite = Some((Vec3::new(0.0, 0.0, 0.0), 1.0, 0.0));
        for n in 0..60 {
            frame(&mut hud, &mut heard, 1000 + n, &open);
        }
        for n in 0..30 {
            frame(&mut hud, &mut heard, 2000 + n, &base);
        }
        let closed = heard.len();
        let mut press = base.clone();
        press.dialog_keys.push("BUTTON_PAD2_D");
        frame(&mut hud, &mut heard, 3000, &press);
        for n in 1..120 {
            frame(&mut hud, &mut heard, 3000 + n, &base);
        }
        for (n, s) in &heard {
            eprintln!("frame {n}: {s}");
        }
        let wheel: Vec<_> = heard[closed..]
            .iter()
            .filter(|(_, s)| s.starts_with("ui_SatDes_Circular"))
            .collect();
        assert!(wheel.is_empty(), "the closed overlay's wheel: {wheel:?}");
    }

    /// The satellite's view closed: its overlay is left exiting, so the
    /// guard of its own `_HandleInput` (`bMinigameOn and not bExiting`)
    /// turns a later confirm press away and the wheel doesn't start again.
    #[test]
    fn a_closed_satellite_view_takes_no_more_presses() {
        let lua = Lua::new();
        lua.load(
            r#"
            overlay = { CustomData = { bMinigameOn = true, bExiting = false } }
            Sys = { StringToGuid = function(s) return s end }
            MrxGui = { GetWidgetByNameAndOwner = function(name, owner)
                if name == "Satellite overlay" and owner == "0x1" then return overlay end
            end }
            function begins(w) return w.CustomData.bMinigameOn and not w.CustomData.bExiting end
            "#,
        )
        .exec()
        .unwrap();
        let begins = |lua: &Lua| lua.load("return begins(overlay)").eval::<bool>().unwrap();
        assert!(begins(&lua), "open, a press starts the wheel");
        lua.load(SATELLITE_DONE).exec().unwrap();
        assert!(!begins(&lua), "closed, a press is turned away");
        // No overlay (the HUD's layout not up): nothing to do, no error.
        lua.load("MrxGui.GetWidgetByNameAndOwner = function() end")
            .exec()
            .unwrap();
        lua.load(SATELLITE_DONE).exec().unwrap();
    }

    /// A refused call goes to the message box once, and the next, worded
    /// alike, again; it clears no other message.
    #[test]
    fn a_refused_call_is_told_once_each() {
        let lua = Lua::new();
        lua.load(
            r#"
            fired = {}
            MrxGuiBase = { ProcessEventImmediate = function(t)
                table.insert(fired, t)
            end }
            "#,
        )
        .exec()
        .unwrap();
        let mut told = 0;
        let line = support::refusal("Listening Post", Some("Copter"));
        show_notice(&lua, &mut told, None).unwrap();
        for n in [1, 1, 2] {
            show_notice(&lua, &mut told, Some(&(n, line.clone()))).unwrap();
        }
        let fired: Vec<Table> = lua.globals().get("fired").unwrap();
        assert_eq!(fired.len(), 2);
        assert_eq!(told, 2);
        // None yet in a new game: its first is told too.
        show_notice(&lua, &mut told, None).unwrap();
        assert_eq!(told, 0);
        for t in fired {
            assert_eq!(
                t.get::<String>("EventType").unwrap(),
                "TextBufferAddMessage"
            );
        }
    }

    /// A request to show every counter fires the event once, and not again until the next request.
    #[test]
    fn all_counters_are_asked_up_once_a_request() {
        let lua = Lua::new();
        lua.load(
            r#"
            fired = {}
            MrxGuiBase = { ProcessEventImmediate = function(t)
                table.insert(fired, t.EventType)
            end }
            "#,
        )
        .exec()
        .unwrap();
        let mut told = 0;
        show_counters(&lua, &mut told, 0).unwrap();
        show_counters(&lua, &mut told, 1).unwrap();
        show_counters(&lua, &mut told, 1).unwrap();
        show_counters(&lua, &mut told, 3).unwrap();
        let fired: Vec<String> = lua.globals().get("fired").unwrap();
        assert_eq!(fired, ["ShowAllCounters", "ShowAllCounters"]);
        assert_eq!(told, 3);
    }

    /// A blip's icon is as big as the scripts say (half sizes, in the
    /// radar's units) and turned as the 360's minimap turns it: by its
    /// target's heading when oriented, with the map when rotating.
    #[test]
    fn blips_are_sized_and_turned_as_the_minimap_does() {
        use crate::mission::RadarView;
        assert_eq!(blip_half_size([5.0, 5.0]), [5.0, 5.0]);
        assert_eq!(blip_half_size([10.667, 0.0]), [10.667, 8.0]);
        let view = |heading: f32| MapView {
            rect: [0.0, 0.0, 100.0, 100.0],
            player: [0.0; 3],
            heading,
            range: 100.0,
        };
        let blip = |yaw: Option<f32>, rotate: bool, oriented: bool| RadarView {
            at: Vec3::ZERO,
            icon: None,
            colour: [255; 4],
            sticky: false,
            sort: 5,
            size: [5.0, 5.0],
            yaw,
            rotate,
            oriented,
            rings: None,
        };
        let near = |a: f32, b: f32| ((a - b + 540.0).rem_euclid(360.0) - 180.0).abs() < 1e-3;
        let east = std::f32::consts::FRAC_PI_2;
        for heading in [0.0_f32, 90.0, 215.0] {
            let v = view(heading);
            let north = v.bearing(0.0, 1.0);
            // Neither: upright. Rotating alone: with the map.
            assert_eq!(blip_turn(&v, &blip(Some(east), false, false)), 0.0);
            assert!(near(blip_turn(&v, &blip(None, true, false)), north));
            // A vehicle's (both): the way it goes, as the map shows it:
            // where the map puts a point ahead of it.
            let both = blip_turn(&v, &blip(Some(east), true, true));
            let ([x, y], _) = v.screen(1.0, 0.0);
            let [cx, cy] = v.centre();
            assert!(near(both, (x - cx).atan2(cy - y).to_degrees()), "{heading}");
            // Oriented alone: its heading on a map that does not turn.
            let alone = blip_turn(&v, &blip(Some(east), false, true));
            assert!(near(alone, both - north), "{heading}");
            // Oriented with no target: nothing to take a heading from.
            assert!(near(blip_turn(&v, &blip(None, true, true)), north));
        }
        // Facing north on a north-up map it is upright.
        assert!(near(
            blip_turn(&view(0.0), &blip(Some(0.0), true, true)),
            0.0
        ));
    }

    /// The context action in reach goes to the script's
    /// `SetContextActionMessage` as the engine calls it: the text, or nil
    /// once out of reach, and the player; nothing when the module is
    /// missing.
    #[test]
    fn the_context_action_reaches_the_scripts_prompt() {
        let lua = Lua::new();
        lua.load(
            r##"
            calls = {}
            Sys = { StringToGuid = function(s) return "guid " .. s end }
            local melee = { SetContextActionMessage = function(...)
                local text, player = ...
                table.insert(calls, select("#", ...) .. " " .. tostring(text) .. " "
                    .. tostring(player))
            end }
            function import(name)
                if name ~= "MrxGuiHudMelee" then error("no module " .. name) end
                return melee
            end
            "##,
        )
        .exec()
        .unwrap();
        context_action(&lua, Some("[ContextAction.UseAlarm]")).unwrap();
        context_action(&lua, None).unwrap();
        let calls: Vec<String> = lua.globals().get("calls").unwrap();
        assert_eq!(
            calls,
            ["2 [ContextAction.UseAlarm] guid 0x1", "2 nil guid 0x1"]
        );
        // Without the module (the shell's scripts) it is left alone.
        lua.load("function import(name) error('no module ' .. name) end")
            .exec()
            .unwrap();
        context_action(&lua, Some("[ContextAction.Talk]")).unwrap();
        let calls: Vec<String> = lua.globals().get("calls").unwrap();
        assert_eq!(calls.len(), 2);
    }

    /// The engine's own prompt goes to the same script with its kind as
    /// the priority; a change takes the old one back by its kind first.
    #[test]
    fn the_engines_prompt_is_sent_with_its_kind() {
        let lua = Lua::new();
        lua.load(
            r##"
            calls = {}
            Sys = { StringToGuid = function(s) return "guid " .. s end }
            local melee = { SetContextActionMessage = function(...)
                local text, player, priority = ...
                table.insert(calls, select("#", ...) .. " " .. tostring(text) .. " "
                    .. tostring(player) .. " " .. tostring(priority))
            end }
            function import(name) return melee end
            "##,
        )
        .exec()
        .unwrap();
        let drive = (6, "[ContextAction.DriveVehicle]".to_owned());
        let equip = (2, "[ContextAction.PickupWeapon]".to_owned());
        action_message(&lua, None, Some(&drive)).unwrap();
        action_message(&lua, Some(&drive), Some(&equip)).unwrap();
        action_message(&lua, Some(&equip), None).unwrap();
        let calls: Vec<String> = lua.globals().get("calls").unwrap();
        assert_eq!(
            calls,
            [
                "3 [ContextAction.DriveVehicle] guid 0x1 6",
                "3 nil guid 0x1 6",
                "3 [ContextAction.PickupWeapon] guid 0x1 2",
                "3 nil guid 0x1 2",
            ]
        );
    }

    /// The PDA's `ControllerInput` event carries both sticks: the left
    /// (x reversed) moves the map, the right zooms it, as pushed.
    #[test]
    fn the_pdas_controller_event_carries_both_sticks() {
        let lua = Lua::new();
        lua.load(
            r#"
            got = nil
            MrxGuiPda = { _HandleInput = function(w, e) got = e end }
            PdaWidget = { CustomData = { oMapFlash = true } }
            "#,
        )
        .exec()
        .unwrap();
        let took: bool = lua.load(PDA_STICK).call((0.5, 0.25, 0.0, -1.0)).unwrap();
        assert!(took);
        let got: mlua::Table = lua.globals().get("got").unwrap();
        let read = |k: &str| got.get::<f32>(k).unwrap();
        assert_eq!(read("LeftAnalogX"), -0.5);
        assert_eq!(read("LeftAnalogY"), 0.25);
        assert_eq!(read("RightAnalogX"), 0.0);
        assert_eq!(read("RightAnalogY"), -1.0);
    }

    /// From the 360 code (0x8234E060): standing, x, y, spread twice,
    /// health and most; -1 and -1 with no one under the aim, and x, y only
    /// for a seat's weapon.
    #[test]
    fn the_reticle_gets_the_360s_seven_values() {
        let on_foot = HudState {
            reticle: Some([0.1, -0.2]),
            spread: Some(0.05),
            ..HudState::default()
        };
        assert_eq!(
            super::reticle_values(&on_foot),
            [
                Some(0.0),
                None,
                None,
                Some(0.05),
                Some(0.05),
                Some(-1.0),
                Some(-1.0)
            ]
        );
        let enemy = HudState {
            target: Some((-1, 40, 75)),
            ..on_foot.clone()
        };
        assert_eq!(super::reticle_values(&enemy)[0], Some(-90.0));
        assert_eq!(super::reticle_values(&enemy)[5..], [Some(40.0), Some(75.0)]);
        let seat = HudState {
            in_vehicle: true,
            spread: None,
            ..on_foot
        };
        assert_eq!(
            super::reticle_values(&seat)[..5],
            [Some(0.0), Some(0.1), Some(-0.2), None, None]
        );
        // An emplaced gun is a seat too.
        let gun = HudState {
            in_vehicle: false,
            at_gun: true,
            ..seat
        };
        assert_eq!(super::reticle_values(&gun)[1..3], [Some(0.1), Some(-0.2)]);
    }

    #[test]
    fn later_states_add_their_events() {
        let mut a = HudState {
            dt: 0.1,
            hurts: vec![(10.0, 0.0)],
            hp: 90.0,
            pad_keys: vec![(219, true)],
            ..HudState::default()
        };
        a.merge(HudState {
            dt: 0.2,
            hurts: vec![(5.0, 90.0)],
            pad_keys: vec![(219, false)],
            messages: vec![ObjectiveMessage {
                kind: "add".into(),
                icon: 5,
                text: "hi".into(),
            }],
            hp: 85.0,
            ..HudState::default()
        });
        assert!((a.dt - 0.3).abs() < 1e-9);
        assert_eq!(a.hurts.len(), 2);
        assert_eq!(a.messages.len(), 1);
        assert_eq!(
            a.pad_keys,
            [(219, true), (219, false)],
            "a press and its let go"
        );
        assert_eq!(a.hp, 85.0);
    }

    /// The area of the prims drawn in `alpha` (quads; a triangle's last
    /// corner doubled).
    fn area(prims: &[Prim], alpha: f32) -> f32 {
        prims
            .iter()
            .filter(|p| p.colour[3] == alpha)
            .map(|p| {
                let c = p.corners;
                (0..4)
                    .map(|i| c[i][0] * c[(i + 1) % 4][1] - c[(i + 1) % 4][0] * c[i][1])
                    .sum::<f32>()
                    .abs()
                    / 2.0
            })
            .sum()
    }

    #[test]
    fn only_tracked_blips_out_of_range_sit_on_the_rim() {
        // 100 pixels across, 50 m to the rim, north up.
        let view = MapView {
            rect: [0.0, 0.0, 100.0, 100.0],
            player: [0.0; 3],
            heading: 0.0,
            range: 50.0,
        };
        // In range: where it is, tracked or not.
        let near = Vec3::new(0.0, 0.0, 20.0);
        assert_eq!(blip_place(&view, near, false), Some([50.0, 30.0]));
        assert_eq!(blip_place(&view, near, true), Some([50.0, 30.0]));
        // 500 m ahead: a job not tracked is not drawn; a tracked one sits
        // 2 of the radar's units (of 100 across) past the rim.
        let far = Vec3::new(0.0, 0.0, 500.0);
        assert_eq!(blip_place(&view, far, false), None);
        let [x, y] = blip_place(&view, far, true).unwrap();
        assert!(
            (x - 50.0).abs() < 1e-3 && (y - -2.0).abs() < 1e-3,
            "{x}, {y}"
        );
    }

    #[test]
    fn a_zone_shades_its_inside_or_inverted_the_rest_of_the_disc() {
        // A minimap 100 pixels across showing 50 m round her: a pixel a
        // metre. The region is 20 m square round her.
        let view = MapView {
            rect: [0.0, 0.0, 100.0, 100.0],
            player: [0.0; 3],
            heading: 0.0,
            range: 50.0,
        };
        let disc: Vec<[f32; 2]> = (0..48)
            .map(|i| {
                let (s, c) = (i as f32 * 7.5).to_radians().sin_cos();
                [50.0 + s * 50.0, 50.0 - c * 50.0]
            })
            .collect();
        let disc_area = 24.0 * 2500.0 * 7.5f32.to_radians().sin();
        let region = m2_assets::Region {
            flags: 0,
            unk_0x04: 0,
            corners: vec![[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]],
        };
        // Black at 40%: filled at 0.4, stroked at 0.8.
        for (invert, want) in [(false, 400.0), (true, disc_area - 400.0)] {
            let zone = Zone::new(&region, [0.0; 3], 0.3, 0x000000, 40.0, invert);
            let mut out = Vec::new();
            zone.draw(&view, &disc, 1.0, &mut out);
            let filled = area(&out, 0.4);
            assert!(
                (filled - want).abs() < 2.0,
                "invert {invert}: {filled} not {want}"
            );
            // The stroke: four sides of 20, a pixel wide.
            assert!((area(&out, 0.8) - 80.0).abs() < 1.0);
        }
    }

    /// The 360's `minimap.gfx` places its zones under its roads, and the
    /// backdrop is drawn before the movie: a zone darkens the land, not the
    /// roads. Our opaque sea must not hide it.
    #[test]
    fn a_zone_lies_over_the_backdrop_and_the_sea_and_under_the_roads() {
        let view = MapView {
            rect: [0.0, 0.0, 100.0, 100.0],
            player: [0.0; 3],
            heading: 0.0,
            range: 50.0,
        };
        let region = m2_assets::Region {
            flags: 0,
            unk_0x04: 0,
            corners: vec![[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]],
        };
        // A colour nothing else here has.
        let zone = Zone::new(&region, [0.0; 3], 0.0, 0x40_00_00, 60.0, false);
        let road = Road::new(vec![[-40.0, 0.0], [40.0, 0.0]], true);
        let route = Route {
            ahead: &[],
            flow: 0.0,
        };
        let (mut out, mut want) = (Vec::new(), Vec::new());
        minimap(
            &view,
            &HudState::default(),
            std::slice::from_ref(&zone),
            &[road],
            &route,
            &mut out,
            &mut want,
        );
        let places = |hit: &dyn Fn(&Prim) -> bool| {
            let at: Vec<usize> = (0..out.len()).filter(|&i| hit(&out[i])).collect();
            (at[0], at[at.len() - 1])
        };
        let named = |name: &str| {
            let hash = name_hash(name);
            places(&move |p: &Prim| p.texture == Some(hash))
        };
        let zones = places(&|p| p.colour == zone.fill || p.colour == zone.line);
        assert!(named(BORDER_TEXTURE).1 < zones.0, "under the backdrop");
        assert!(named(MAP_TEXTURE).1 < zones.0, "hidden by the sea");
        assert!(zones.1 < named(PATH_TEXTURE).0, "over the roads");
    }

    #[test]
    fn a_zone_reaching_past_the_rim_is_cut_to_it() {
        let view = MapView {
            rect: [0.0, 0.0, 100.0, 100.0],
            player: [0.0; 3],
            heading: 0.0,
            range: 50.0,
        };
        let disc: Vec<[f32; 2]> = (0..48)
            .map(|i| {
                let (s, c) = (i as f32 * 7.5).to_radians().sin_cos();
                [50.0 + s * 50.0, 50.0 - c * 50.0]
            })
            .collect();
        let disc_area = 24.0 * 2500.0 * 7.5f32.to_radians().sin();
        // Half the island, past her on one side: half the disc.
        let region = m2_assets::Region {
            flags: 0,
            unk_0x04: 0,
            corners: vec![[0.0, -500.0], [500.0, -500.0], [500.0, 500.0], [0.0, 500.0]],
        };
        let zone = Zone::new(&region, [0.0; 3], 0.0, 0x400000, 60.0, false);
        let mut out = Vec::new();
        zone.draw(&view, &disc, 1.0, &mut out);
        let filled = area(&out, 0.6);
        assert!((filled - disc_area / 2.0).abs() < 2.0, "{filled}");
        // Only the edge through her is stroked: a diameter.
        assert!((area(&out, 1.0) - 100.0).abs() < 1.0);
    }

    #[test]
    fn the_tutorial_box_says_something_only_with_words() {
        let text = |widget, text: &str| DrawItem::Text {
            widget,
            font: "english_18".into(),
            text: text.into(),
            spans: Vec::new(),
            rect: [0.0; 4],
            size: 1.0,
            colour: [1.0; 4],
            justification: Anchor::Start,
            reveal: None,
        };
        let held = HashSet::from([1, 2]);
        let frame = DrawItem::Quad {
            widget: 1,
            texture: "frame".into(),
            uv: [0.0, 0.0, 1.0, 1.0],
            colour: [1.0; 4],
            rect: [0.0, 0.0, 10.0, 10.0],
            rotation: 0.0,
            pie: None,
        };
        // Its frame and an emptied line: nothing.
        assert!(!says_something(&[frame.clone(), text(2, " ")], &held));
        // Words elsewhere aren't its.
        assert!(!says_something(
            &[frame.clone(), text(3, "Open PDA")],
            &held
        ));
        assert!(says_something(&[frame, text(2, "Open PDA")], &held));
    }

    #[test]
    fn the_probe_finds_what_is_over_its_point() {
        let fill = DrawItem::Fill {
            widget: 4,
            colour: [1.0; 4],
            rect: [10.0, 20.0, 30.0, 40.0],
        };
        assert!(holds(&fill, [10.0, 40.0]));
        assert!(holds(&fill, [20.0, 30.0]));
        assert!(!holds(&fill, [9.0, 30.0]));
        assert!(!holds(&fill, [20.0, 41.0]));
    }

    /// What posing the timing wheel answers, with the HUD's scripts
    /// standing in: no overlay, then one without its minigame.
    #[test]
    fn the_wheel_says_what_it_found() {
        let lua = Lua::new();
        lua.load(
            r#"Sys = { StringToGuid = function() return 1 end }
            overlay = { CustomData = {} }
            MrxGuiBase = { WidgetIdIndex = { [7] = overlay } }
            MrxGui = { GetWidgetByNameAndOwner = function() return found end }"#,
        )
        .exec()
        .unwrap();
        let pose = || -> (Option<String>, Option<u32>) {
            lua.load(SATELLITE_WHEEL).call((0.5, 10.0)).unwrap()
        };
        assert_eq!(pose(), (Some("no overlay".into()), None));
        lua.load("found = overlay").exec().unwrap();
        assert_eq!(pose(), (Some("no minigame".into()), Some(7)));
    }
}

/// The thread's end of a [`GameHud::test_shell`].
#[cfg(test)]
pub struct TestShell {
    tx: Sender<Output>,
    /// Kept, so the HUD's own end stays open.
    _rx: Receiver<HudState>,
}

#[cfg(test)]
impl TestShell {
    /// A frame with nothing drawn and `shell`'s news.
    pub fn frame(&self, shell: ShellNews) {
        let out = Output::Frame {
            prims: Vec::new(),
            under_flash: 0,
            images: Vec::new(),
            log: Vec::new(),
            callbacks: Vec::new(),
            callback_args: Vec::new(),
            posts: Vec::new(),
            choices: Vec::new(),
            shell: Box::new(shell),
            pause: Box::default(),
        };
        self.tx.send(out).unwrap();
    }

    /// The scripts could not start, or broke.
    pub fn fail(&self) {
        self.tx.send(Output::Failed("made up".into())).unwrap();
    }
}

#[cfg(test)]
impl GameHud {
    /// The game's HUD running, with nothing drawn.
    pub fn test_ready() -> Self {
        paint_tests::test_hud(Status::Ready, Vec::new())
    }

    /// A front end still loading, whose thread is the test: what it says
    /// is heard at the next update.
    pub fn test_shell() -> (Self, TestShell) {
        let mut hud = paint_tests::test_hud(Status::Loading, Vec::new());
        let (tx, state) = channel();
        let (out, rx) = channel();
        (hud.tx, hud.rx) = (tx, rx);
        let end = TestShell {
            tx: out,
            _rx: state,
        };
        (hud, end)
    }
}

#[cfg(test)]
mod paint_tests {
    use super::*;

    /// A HUD with no thread behind it, at `status`, holding `prims`.
    pub(super) fn test_hud(status: Status, prims: Vec<Prim>) -> GameHud {
        let (tx, _rx) = channel();
        let (_tx, rx) = channel();
        GameHud {
            tx,
            rx,
            status,
            callbacks: Vec::new(),
            callback_args: Vec::new(),
            movies: Vec::new(),
            posts: Vec::new(),
            choices: Vec::new(),
            dropped_fanfare: false,
            shell: ShellNews::default(),
            under_flash: prims.len(),
            prims,
            pending: Vec::new(),
            textures: HashMap::new(),
            pixels: HashMap::new(),
            skip_covers: false,
            last_message: None,
            last_call: 0,
            last_time: None,
            pause_news: crate::pause::News::default(),
            pda: crate::pda_map::Marks::default(),
            pause_available: false,
            store_up: false,
            fanfare_up: false,
            pda_open: false,
            log: None,
        }
    }

    /// A fade (a black, three-quarters solid quad over the screen) leaves
    /// egui as a mesh over the screen.
    #[test]
    fn solid_quads_reach_the_tessellated_output() {
        let mut hud = test_hud(
            Status::Ready,
            vec![quad(
                None,
                [0.0, 0.0, 800.0, 600.0],
                [0.0; 4],
                [0.0, 0.0, 0.0, 0.75],
                0.0,
            )],
        );
        let ctx = egui::Context::default();
        hud.upload(&ctx);
        let out = ctx.run_ui(crate::ui::headless_input(800, 600, 0.0), |ui| {
            let ctx = ui.ctx();
            hud.paint(&ctx.layer_painter(egui::LayerId::background()));
        });
        let mut delta = out.textures_delta;
        delta.clear();
        let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
        let verts: Vec<_> = meshes
            .iter()
            .filter_map(|m| match &m.primitive {
                egui::epaint::Primitive::Mesh(m) => Some(m.vertices.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(verts.iter().any(|v| v.color.a() > 150 && v.pos.x > 700.0));
    }

    /// The scripts' red goes over the HUD's own pieces and under a Flash
    /// movie's, over the whole screen at its own level.
    #[test]
    fn a_cover_goes_over_the_hud_and_under_the_flash_movies() {
        let piece = |colour| quad(None, [10.0, 10.0, 90.0, 90.0], [0.0; 4], colour, 0.0);
        let mut hud = test_hud(
            Status::Ready,
            vec![piece([0.0, 1.0, 0.0, 1.0]), piece([0.0, 0.0, 1.0, 1.0])],
        );
        hud.under_flash = 1;
        let order = |cover| {
            let ctx = egui::Context::default();
            let mut out = ctx.run_ui(crate::ui::headless_input(800, 600, 0.0), |ui| {
                hud.paint_covered(&ui.ctx().layer_painter(egui::LayerId::background()), cover);
            });
            out.textures_delta.clear();
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Mesh(m) => Some((m.vertices[0].color, 0.0)),
                    egui::Shape::Rect(r) => Some((r.fill, r.rect.width())),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let (green, blue) = (Color32::GREEN, Color32::BLUE);
        assert_eq!(order(None), [(green, 0.0), (blue, 0.0)]);
        let red = Color32::from_rgba_unmultiplied(255, 0, 0, 100);
        assert_eq!(
            order(Some([1.0, 0.0, 0.0, 100.0 / 255.0])),
            [(green, 0.0), (red, 800.0), (blue, 0.0)]
        );
    }

    #[test]
    fn the_target_arc_reads_each_person_of_their_own_most() {
        use crate::npc::{Brain, Npc, tests::rig};
        let person = |spawn: Option<u32>| {
            Npc::new(
                0,
                &rig(),
                Vec3::ZERO,
                0.0,
                Brain::Post { facing: 0.0 },
                spawn,
            )
        };
        // A civilian keeps the default profile (75) but starts at 100:
        // full reads full, half reads half.
        let mut civilian = person(None);
        assert_eq!(target_health(&civilian, false), (0, 100, 100));
        civilian.hp = 50.0;
        assert_eq!(target_health(&civilian, false), (0, 50, 100));
        // A soldier placed with their template's health, turned on her.
        let mut soldier = person(Some(1));
        soldier.hp = soldier.ai.health;
        soldier.most_hp = soldier.ai.health;
        soldier.alert = true;
        let most = soldier.ai.health.round() as i32;
        assert_eq!(target_health(&soldier, false), (-1, most, most));
        // One of a hostile army who has not seen her yet; not a civilian.
        soldier.alert = false;
        assert_eq!(target_health(&soldier, false).0, 0);
        assert_eq!(target_health(&soldier, true).0, -1);
        assert_eq!(target_health(&civilian, true).0, 0);
    }

    /// Playtest item 32: from a vehicle's seat too, a soldier under the
    /// crosshair is told, seen past her own vehicle, and turns the reticle
    /// red.
    #[test]
    fn a_soldier_under_the_crosshair_is_told_from_a_vehicles_seat() {
        use crate::npc::{Brain, Npc};
        let index = m2_engine::world::WorldIndex::default();
        let mut world = m2_engine::World::by_hand(index).unwrap();
        let mut backend = m2_render::NullBackend::new();
        let mut scene = crate::scene::Scene::new(&mut backend).unwrap();
        let mut soldier = Npc::new(
            0,
            &crate::npc::tests::rig(),
            Vec3::new(0.0, 1.0, 30.0),
            0.0,
            Brain::Post { facing: 0.0 },
            Some(1),
        );
        soldier.landed = true;
        soldier.alert = true;
        let chest = soldier.chest();
        scene.people.npcs.push(soldier);
        // Her vehicle stands in the crosshair's line, as it does from a
        // gunner's seat.
        let mut heli = crate::combat::tests::gunship(0.0);
        let ahead = Vec3::new(0.0, 0.0, 4.0);
        heli.id = Some(world.physics.add_vehicle(&heli.spec, ahead, 0.0));
        world.physics.step(1.0 / 60.0);
        scene.vehicles.push(heli);
        scene.world = Some(world);
        let carried = crate::combat::tests::gun(9, 30, false);
        let mut game = crate::mounted_gun_check::game(scene, &carried);
        let p = game.scene.player.as_mut().unwrap();
        p.aim_crosshair_at(chest);
        let on_foot = HudState::of(&mut game);
        assert_eq!(on_foot.target, None, "the vehicle hides him on foot");
        let p = game.scene.player.as_mut().unwrap();
        p.driving = Some(0);
        p.seated = true;
        p.aim_crosshair_at(chest);
        let seat = HudState::of(&mut game);
        assert!(seat.in_vehicle && !seat.seat_unarmed);
        assert_eq!(seat.target.map(|t| t.0), Some(-1));
        assert_eq!(super::reticle_values(&seat)[0], Some(-90.0));
        // Of a hostile army he is one before he has noticed her; of
        // another he is not.
        game.scene.people.npcs[0].alert = false;
        for (faction, kind) in [("Vza", -1), ("Oil", 0)] {
            game.scene.people.npcs[0].faction = Some(faction);
            let seen = HudState::of(&mut game).target.map(|t| t.0);
            assert_eq!(seen, Some(kind), "{faction}");
        }
    }

    /// Playtest item 50: the reticle's lines take their middle from
    /// `Gui.GetReticlePosition` as `GuiReticleUpdate` is heard, its dot
    /// from `GuiReticlePositionChange`: both are told of every move, also
    /// when nothing else changes (an empty gun's spread stands still).
    #[test]
    fn the_reticles_lines_move_with_its_dot_when_the_gun_is_empty() {
        let mut hud = super::tests::bare_hud();
        hud.mission
            .run(
                "MrxGuiInterface = {_GetWidgetsForPlayers = function() return {} end} \
                 MrxGuiBase = {ProcessEventImmediate = function(e) \
                 if e.EventType == 'GuiReticlePositionChange' then dot = {e.nX, e.nY} end end} \
                 Event.__m2_fire = function(kind) \
                 if kind == 'GuiReticleUpdate' then lines = {Gui.GetReticlePosition()}; \
                 told = (told or 0) + 1 end \
                 return 1 end",
                "listen",
            )
            .unwrap();
        let empty = |at| HudState {
            dt: 0.1,
            reticle: Some(at),
            spread: Some(0.05),
            rifle: Rounds { clip: 0, stored: 0 },
            rifle_clip: 30,
            ..HudState::default()
        };
        let read = |hud: &Thread| {
            let g = hud.mission.lua().globals();
            let at = |k: &str| g.get::<Vec<f32>>(k).unwrap();
            (at("dot"), at("lines"), g.get::<u32>("told").unwrap())
        };
        for (k, at) in (1..).zip([[0.0, 1.0], [0.0, 0.25], [0.1, 0.2]]) {
            hud.feed(&empty(at)).unwrap();
            let (dot, lines, told) = read(&hud);
            assert_eq!((dot, told), (at.to_vec(), k));
            assert_eq!(lines, at.to_vec(), "the lines stay with the dot");
        }
        // Standing still, nothing is told again.
        hud.feed(&empty([0.1, 0.2])).unwrap();
        assert_eq!(read(&hud).2, 3);
    }

    /// The log says the reticle turned red from a seat only where there is
    /// one: not in a seat with no weapon.
    #[test]
    fn no_red_reticle_is_logged_for_a_seat_without_a_weapon() {
        let mut hud = super::tests::bare_hud();
        hud.mission
            .run(
                "MrxGuiInterface = {_GetWidgetsForPlayers = function() return {} end} \
                 MrxGuiBase = {ProcessEventImmediate = function() end}",
                "listen",
            )
            .unwrap();
        let mut standing = |seat_unarmed, reticle| {
            let s = HudState {
                dt: 0.1,
                in_vehicle: true,
                seat_unarmed,
                reticle,
                target: Some((-1, 75, 75)),
                ..HudState::default()
            };
            hud.feed(&s).unwrap();
            hud.told.seat_standing
        };
        assert_eq!(standing(true, Some([0.0; 2])), None, "no weapon");
        assert_eq!(standing(false, Some([0.0; 2])), Some(-90.0));
        assert_eq!(standing(false, None), None, "no reticle");
    }

    /// Playtest item 31: a seat with no weapon (a gun jeep's driver's) is
    /// told of as the 360 does: no gun, no reticle, no rounds
    /// (0x8234F458, 0x8234D030). The gunner's seat and getting out bring
    /// them back.
    #[test]
    fn a_seat_without_a_weapon_shows_no_reticle_and_no_rounds() {
        let mut hud = super::tests::bare_hud();
        hud.mission
            .run(
                "Event.__m2_fire = function(kind, t) \
                 if kind == 'GuiWeaponEquippedUpdate' and t.uNewCurrentGun then \
                 seen = type(t.uNewCurrentGun) .. ' ' .. t.sReticleType end \
                 if kind == 'GuiAmmoUpdate' then rounds = {t.PrimaryClipSize, \
                 t.PrimaryCurrentAmmo, t.PrimaryStoredAmmo} end \
                 return 1 end",
                "listen",
            )
            .unwrap();
        let mut shown = |s: &HudState| {
            hud.feed_guns(s).unwrap();
            let g = hud.mission.lua().globals();
            let seen: String = g.get("seen").unwrap();
            (seen, g.get::<Vec<i64>>("rounds").unwrap())
        };
        let on_foot = HudState {
            rifle: Rounds::of(120, 30),
            rifle_clip: 30,
            ..HudState::default()
        };
        let driver = HudState {
            in_vehicle: true,
            seat_unarmed: true,
            ..on_foot.clone()
        };
        let heli = crate::combat::tests::gunship(0.0);
        let gunner = HudState {
            seat_unarmed: false,
            seat_gun: seat_gun(&heli, 0, 0),
            ..driver.clone()
        };
        let normal = "string Normal".to_owned();
        let none = ("number None".to_owned(), vec![-1, -1, -1]);
        assert_eq!(shown(&on_foot), (normal.clone(), vec![30, 30, 90]));
        assert_eq!(shown(&driver), none);
        assert_eq!(shown(&gunner), (normal.clone(), vec![0, 300, -1]));
        assert_eq!(shown(&driver), none);
        assert_eq!(shown(&on_foot), (normal, vec![30, 30, 90]));
    }

    fn frame(log: &[&str]) -> Output {
        Output::Frame {
            under_flash: 0,
            prims: Vec::new(),
            images: Vec::new(),
            log: log.iter().map(|l| (*l).to_owned()).collect(),
            callbacks: Vec::new(),
            callback_args: Vec::new(),
            posts: Vec::new(),
            choices: Vec::new(),
            shell: Box::default(),
            pause: Box::default(),
        }
    }

    /// A failed fanfare call is noted; a Lua state out of stack hands over
    /// to the stand-in HUD, while a script's own error does not.
    #[test]
    fn a_broken_hud_hands_over_to_the_stand_in() {
        let mut hud = test_hud(Status::Loading, Vec::new());
        hud.take(frame(&[
            "hud call Fanfare.Create",
            "hud call SubtitleBuffer.AddMessage: [string \"x\"]:1: stack overflow",
        ]));
        assert!(hud.ready() && !hud.dropped_fanfare());
        hud.take(frame(&[
            "hud call Fanfare.Commence: the HUD has no such method",
        ]));
        assert!(hud.ready() && hud.dropped_fanfare());
        hud.take(frame(&[
            "gui call MrxGui.Show: out of Lua stack, too many arguments",
        ]));
        assert!(hud.failed() && !hud.ready());
        // A clean frame queued behind it does not take it back.
        hud.take(frame(&[]));
        assert!(hud.failed() && !hud.ready());
    }
}
