//! Missing natives the scripts call, fifth gap-list batch: initialisers
//! and loaders ported from the 360 code. Each function names its 360
//! address.

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::api::ScriptWorld;

type Handler = fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>;

/// How many source music entry states the music keeps (+0xd3f0 counts to
/// 4).
pub const MUSIC_ENTRY_STATES: usize = 4;

/// What these natives keep for the game to read.
#[derive(Debug, Default, Clone)]
pub struct InitState {
    /// `Sound.AddSourceMusicEntryState`: up to four hashes, cleared by
    /// `Sound.ClearSourceMusicEntryStates`.
    pub music_entry_states: Vec<u32>,
    /// `Sound.OpenStreamFile`: (name, second name) pairs opened, in order.
    pub stream_files: Vec<(String, String)>,
    /// `FactionZone.Init`'s `TresspasserCallback` (0x83134298; the scripts'
    /// spelling).
    pub trespasser_callback: Option<Function>,
    /// `Player.SetSatelliteScanMode`: on, and the point given.
    pub satellite_scan: Option<(bool, [f32; 3])>,
    /// `Graphics.InitTinyGeometry` calls.
    pub tiny_geometry: u32,
    /// `Gui.LoadFont`: fonts asked for, by hash, in order.
    pub fonts: Vec<u32>,
    /// The factions that have faction zones, by guid, in the order their
    /// first zone woke: each one's place is its bit in the zone masks
    /// (the table at 0x8364C5A8, at most [`ZONE_FACTIONS`]).
    pub zone_factions: Vec<u32>,
    /// The player's zone mask as of the last frame ([`update_trespass`]).
    pub zone_mask: u32,
}

/// The most factions the zone table holds (0x8364C5E8's limit).
pub const ZONE_FACTIONS: usize = 32;

/// The factions (as bits of [`InitState::zone_factions`]) whose zones
/// hold the point `(x, z)`: `FactionZone_MaskAt` (0x822F0778). From the
/// 360 code: every zone awake (each `FactionZone` with its volume, here a
/// placed object with a faction and a region) whose outline holds the
/// point sets its faction's bit; height plays no part. A faction seen for
/// the first time takes the next bit, as `FactionZone_OnActivate`
/// (0x82400940) gives one; zones are woken here in guid order (the 360's
/// order is its streaming's; Inferred).
pub fn zone_mask(w: &mut ScriptWorld, x: f32, z: f32) -> u32 {
    let mut zones: Vec<(u32, u32)> = w
        .objects
        .iter()
        .filter(|(g, _)| w.regions.contains_key(g))
        .filter_map(|(&g, o)| Some((g, o.faction?)))
        .collect();
    zones.sort_unstable();
    let mut mask = 0;
    for (g, faction) in zones {
        let bit = match w.init.zone_factions.iter().position(|&f| f == faction) {
            Some(b) => b,
            None if w.init.zone_factions.len() < ZONE_FACTIONS => {
                w.init.zone_factions.push(faction);
                w.init.zone_factions.len() - 1
            }
            None => continue,
        };
        let (Some(region), Some(o)) = (w.regions.get(&g), w.objects.get(&g)) else {
            continue;
        };
        if region.contains([o.position[0], o.position[2]], o.yaw, x, z) {
            mask |= 1 << bit;
        }
    }
    mask
}

/// A zone crossing [`update_trespass`] saw: the faction's guid, entered
/// or left, and the callback's error, if it failed.
#[derive(Debug)]
pub struct Trespass {
    pub faction: u32,
    pub entered: bool,
    /// Whether a callback was set to be told.
    pub told: bool,
    pub error: Option<mlua::Error>,
}

/// One frame of the trespass detector, as `Player_RideSnapshot`
/// (0x822F7B30) runs it for each local player (from the 360 code): the
/// player's zone mask ([`zone_mask`]) at where she is (in a vehicle,
/// where it is), and for each bit that changed since the last frame, low
/// bit first, `FactionZone.Init`'s callback with (her, entered, the
/// faction's guid). The mask is kept whether or not a callback is set.
/// Returns the crossings.
pub fn update_trespass(world: &crate::api::Shared) -> Vec<Trespass> {
    let (callback, crossings): (Option<Function>, Vec<(bool, u32)>) = {
        let mut w = world.borrow_mut();
        let Some(o) = w.objects.get(&crate::mission::PLAYER) else {
            return Vec::new();
        };
        let at = o
            .vehicle
            .and_then(|v| w.objects.get(&v))
            .map_or(o.position, |v| v.position);
        let mask = zone_mask(&mut w, at[0], at[2]);
        let changed = mask ^ w.init.zone_mask;
        w.init.zone_mask = mask;
        let crossings = (0..ZONE_FACTIONS)
            .filter(|b| changed >> b & 1 != 0)
            .filter_map(|b| Some((mask >> b & 1 != 0, *w.init.zone_factions.get(b)?)))
            .collect();
        (w.init.trespasser_callback.clone(), crossings)
    };
    crossings
        .into_iter()
        .map(|(entered, faction)| {
            let error = callback.as_ref().and_then(|f| {
                let her = crate::events::guid_value(crate::mission::PLAYER);
                f.call::<()>((her, entered, crate::events::guid_value(faction)))
                    .err()
            });
            Trespass {
                faction,
                entered,
                told: callback.is_some(),
                error,
            }
        })
        .collect()
}

pub(crate) fn install(
    lib: &dyn Fn(&str) -> mlua::Result<Table>,
    add: &dyn Fn(&Table, &str, Handler) -> mlua::Result<()>,
) -> mlua::Result<()> {
    let sound = lib("Sound")?;
    add(&sound, "ClearSourceMusicEntryStates", |w, _, _| {
        w.init.music_entry_states.clear();
        nothing()
    })?;
    add(&sound, "AddSourceMusicEntryState", add_music_entry_state)?;
    add(&sound, "OpenStreamFile", open_stream_file)?;
    add(&lib("FactionZone")?, "Init", faction_zone_init)?;
    add(
        &lib("Player")?,
        "SetSatelliteScanMode",
        set_satellite_scan_mode,
    )?;
    add(&lib("Graphics")?, "InitTinyGeometry", |w, _, _| {
        w.init.tiny_geometry += 1;
        nothing()
    })?;
    add(&lib("Gui")?, "LoadFont", load_font)?;
    Ok(())
}

fn guid(v: Option<&Value>) -> Option<u32> {
    crate::events::as_guid(v?)
}

fn boolean(v: Option<&Value>) -> Option<bool> {
    match v? {
        Value::Boolean(b) => Some(*b),
        _ => None,
    }
}

fn number(v: Option<&Value>) -> Option<f32> {
    match v? {
        Value::Integer(i) => Some(*i as f32),
        Value::Number(n) => Some(*n as f32),
        _ => None,
    }
}

fn text(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.to_string_lossy()),
        _ => None,
    }
}

/// A hash argument: a name (hashed as the archive's names are) or the
/// number itself.
fn hash(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::String(s) => Some(m2_assets::name_hash(&s.to_string_lossy())),
        Value::Integer(i) => Some(*i as u32),
        Value::Number(n) if n.is_finite() => Some(*n as i64 as u32),
        _ => None,
    }
}

fn nothing() -> mlua::Result<MultiValue> {
    Ok(MultiValue::new())
}

fn one(v: Value) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_vec(vec![v]))
}

fn nil() -> mlua::Result<MultiValue> {
    one(Value::Nil)
}

/// `Sound.AddSourceMusicEntryState(hash)` (0x82341e88): adds it while
/// fewer than four are kept; returns nothing, or nil without a hash.
fn add_music_entry_state(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(h) = hash(a.first()) else {
        return nil();
    };
    if w.init.music_entry_states.len() < MUSIC_ENTRY_STATES {
        w.init.music_entry_states.push(h);
    }
    nothing()
}

/// `Sound.OpenStreamFile(name, name)` (0x82343da0): opens the stream;
/// returns nothing, or nil without two strings.
fn open_stream_file(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    match (text(a.first()), text(a.get(1))) {
        (Some(x), Some(y)) => {
            w.init.stream_files.push((x, y));
            nothing()
        }
        _ => nil(),
    }
}

/// The function at `key` of a table argument, and whether there was a
/// table: the shape of `FactionZone.Init` (and `Disguise.Init`, kept in
/// `api.rs`).
fn callback_in(a: &[Value], key: &str) -> mlua::Result<(bool, Option<Function>)> {
    match a.first() {
        Some(Value::Table(t)) => Ok((true, t.raw_get::<Option<Function>>(key).ok().flatten())),
        _ => Ok((false, None)),
    }
}

/// `FactionZone.Init({ TresspasserCallback = f })` (0x82340bf8): keeps the
/// callback (none if the table has none) and returns true; false, keeping
/// the old one, without a table.
fn faction_zone_init(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let (table, f) = callback_in(a, "TresspasserCallback")?;
    if table {
        w.init.trespasser_callback = f;
    }
    one(Value::Boolean(table))
}

/// `Player.SetSatelliteScanMode(player, on, x, y, z)` (0x8233c730): hands
/// the player's record the switch and the point (0x8243ab10, not traced
/// further); returns nothing, or nil without them.
fn set_satellite_scan_mode(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let point = (number(a.get(2)), number(a.get(3)), number(a.get(4)));
    match (guid(a.first()), boolean(a.get(1)), point) {
        (Some(_), Some(on), (Some(x), Some(y), Some(z))) => {
            w.init.satellite_scan = Some((on, [x, y, z]));
            nothing()
        }
        _ => nil(),
    }
}

/// `Gui.LoadFont(hash)` (0x8231aa58): asks for the font when the GUI is up
/// and always returns nil.
fn load_font(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    if let Some(h) = hash(a.first()) {
        w.init.fonts.push(h);
    }
    nil()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Object, Shared, install};
    use crate::script::ScriptHost;

    #[test]
    fn initialisers_and_loaders_answer_as_the_360() {
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        {
            let mut w = world.borrow_mut();
            w.insert(1, Object::new("Mattias", [0.0; 3]));
            w.player = Some(1);
        }
        install(host.lua(), &world).unwrap();
        let lua = host.lua();
        let n = |code: &str| -> usize {
            lua.load(format!("return select('#', {code})"))
                .eval()
                .unwrap()
        };
        let got = |code: &str| -> Value { lua.load(format!("return {code}")).eval().unwrap() };
        // Music entry states: four at most, then cleared.
        for s in ["a", "b", "c", "d", "e"] {
            assert_eq!(n(&format!("Sound.AddSourceMusicEntryState('{s}')")), 0);
        }
        assert_eq!(world.borrow().init.music_entry_states.len(), 4);
        assert_eq!(got("Sound.AddSourceMusicEntryState()"), Value::Nil);
        assert_eq!(n("Sound.ClearSourceMusicEntryStates()"), 0);
        assert!(world.borrow().init.music_entry_states.is_empty());
        // Streams.
        assert_eq!(n("Sound.OpenStreamFile('a', 'b')"), 0);
        assert_eq!(got("Sound.OpenStreamFile('a')"), Value::Nil);
        // Callbacks kept from their tables.
        assert_eq!(
            got("FactionZone.Init({ TresspasserCallback = function() end })"),
            Value::Boolean(true)
        );
        assert!(world.borrow().init.trespasser_callback.is_some());
        // Satellite scan.
        assert_eq!(
            n("Player.SetSatelliteScanMode(Player.GetLocalPlayer(), true, 1, 2, 3)"),
            0
        );
        assert_eq!(
            world.borrow().init.satellite_scan,
            Some((true, [1.0, 2.0, 3.0]))
        );
        assert_eq!(
            got("Player.SetSatelliteScanMode(Player.GetLocalPlayer())"),
            Value::Nil
        );
        // Loaders.
        assert_eq!(n("Graphics.InitTinyGeometry()"), 0);
        assert_eq!(world.borrow().init.tiny_geometry, 1);
        assert_eq!(n("Gui.LoadFont('font')"), 1);
        assert_eq!(world.borrow().init.fonts, [m2_assets::name_hash("font")]);
    }

    fn square(half: f32) -> m2_assets::Region {
        m2_assets::Region {
            flags: 0x0004_0002,
            unk_0x04: 0,
            corners: vec![[-half, -half], [half, -half], [half, half], [-half, half]],
        }
    }

    #[test]
    fn crossing_a_faction_zone_calls_the_trespass_callback_once_per_change() {
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        let (vz, cn) = (m2_assets::name_hash("VZ"), m2_assets::name_hash("China"));
        {
            let mut w = world.borrow_mut();
            w.insert(crate::mission::PLAYER, Object::new("Mattias", [0.0; 3]));
            w.player = Some(crate::mission::PLAYER);
            // Two VZ zones sharing a bit, and a Chinese one; heights far
            // off (height plays no part).
            for (g, at, f) in [(40, 100.0, vz), (41, 300.0, vz), (42, 500.0, cn)] {
                let mut o = Object::new("Zone", [at, 900.0, 0.0]);
                o.faction = Some(f);
                w.insert(g, o);
                w.regions.insert(g, square(10.0));
            }
            // A region with no faction is no zone.
            w.insert(43, Object::new("Boundary", [0.0; 3]));
            w.regions.insert(43, square(10.0));
        }
        install(host.lua(), &world).unwrap();
        let lua = host.lua();
        // No callback yet: the mask is still kept.
        let goto = |x: f32| {
            *world
                .borrow_mut()
                .objects
                .get_mut(&crate::mission::PLAYER)
                .unwrap()
                .position = [x, 0.0, 0.0];
            update_trespass(&world).iter().all(|t| t.error.is_none())
        };
        assert!(goto(100.0));
        assert_eq!(world.borrow().init.zone_mask, 1);
        assert_eq!(world.borrow().init.zone_factions, [vz, cn]);
        lua.load(
            "calls = {} FactionZone.Init({ TresspasserCallback = function(who, entered, f) \
               calls[#calls + 1] = { who, entered, f } end })",
        )
        .exec()
        .unwrap();
        let calls = || -> Vec<(u32, bool, u32)> {
            let t: Table = lua.globals().get("calls").unwrap();
            let out = t
                .sequence_values::<Table>()
                .map(|c| {
                    let c = c.unwrap();
                    let g = |i| crate::events::as_guid(&c.get::<Value>(i).unwrap()).unwrap();
                    (g(1), c.get(2).unwrap(), g(3))
                })
                .collect();
            lua.load("calls = {}").exec().unwrap();
            out
        };
        // Staying in: nothing.
        assert!(goto(105.0));
        assert!(calls().is_empty());
        // Out, then into another zone of the same faction, then China's.
        assert!(goto(200.0));
        assert_eq!(calls(), [(1, false, vz)]);
        assert!(goto(300.0));
        assert_eq!(calls(), [(1, true, vz)]);
        assert!(goto(500.0));
        assert_eq!(calls(), [(1, false, vz), (1, true, cn)]);
        // Riding: the vehicle's place counts.
        {
            let mut w = world.borrow_mut();
            w.insert(50, Object::new("Car", [0.0; 3]));
            *w.objects.get_mut(&crate::mission::PLAYER).unwrap().vehicle = Some(50);
        }
        let t = update_trespass(&world);
        assert!(t.len() == 1 && t[0].told && !t[0].entered && t[0].faction == cn);
        assert_eq!(calls(), [(1, false, cn)]);
    }
}
