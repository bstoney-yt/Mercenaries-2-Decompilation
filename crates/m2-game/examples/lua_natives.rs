//! Audits the port's Lua natives against the list the 360 registers, and
//! counts how often the shipped scripts call each one.
//!
//! ```text
//! cargo run -p m2-game --example lua_natives -- <vz.wad> <natives.tsv>
//! ```
//!
//! `natives.tsv` holds one native a line: its dotted path (`Object.Revive`,
//! `Graphics.Atmosphere.SetTime`), a tab and its 360 address in hex. The
//! list is made from the registration table at 0x82DE8680 (see
//! `docs/fidelity/lua-natives.md`); it is symbol metadata, kept beside the
//! research notes, not game data.
//!
//! Each native gets one status, asked of the scripts' state the headless
//! mission builds:
//!
//! - `implemented`: the port writes a function for it;
//! - `noop`: the 360 points it at the shared empty native (0x828280B0) and
//!   the port answers nothing too;
//! - `alias`: the port writes only the global alias the 360's Lua line
//!   makes for it (`tostring`, `import`, `Marker.Add`, ...);
//! - `stubbed`: its library is in the port, but this member is not
//!   written, so the stub metatable answers nil;
//! - `missing`: the library (or sub-table) itself is not in the port.
//!
//! Calls are read from every compiled script in the archive
//! ([`Function::calls`](m2_assets::lua::Function::calls)), nested functions
//! included: call sites, run or not. The aliases the 360's registration
//! table sets up in Lua (`print`, `GetGuidByName`, `Math`, `Marker.*`, ...)
//! count for the native they name. A native the port serves only through
//! such an alias (its own `tostring`, `import` or `Marker` table) gets the
//! status `alias`. Calls through a local copy of a library, or through an
//! object filter's methods, are not seen.
//!
//! Prints a TSV: path, address, status, call sites, scripts.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::BufReader;
use std::process::ExitCode;

use m2_assets::BlockContents;
use m2_assets::WadArchive;
use m2_assets::lua::{Chunk, SCRIPT_TYPE};
use m2_game::mission::{GameData, Mission};

/// The shared empty native the retail build points 59 natives at.
const EMPTY_NATIVE: &str = "828280b0";

/// Global aliases the registration table's Lua lines make (0x82DE8680).
const ALIASES: &[(&str, &str)] = &[
    ("tostring", "Sys.ToStringL"),
    ("help", "Sys.Help"),
    ("StringToGuid", "Sys.StringToGuid"),
    ("GetGuidByName", "Pg.GetGuidByName"),
    ("GetAllGuidsByName", "Pg.GetAllGuidsByName"),
    ("ASSERT", "Debug.Assert"),
    ("import", "_SYS._IMPORT"),
    ("inherit", "_SYS._INHERIT"),
    ("dynamic_import", "_SYS._DYNAMIC_IMPORT"),
    ("dynamic_remove", "_SYS._DYNAMIC_REMOVE"),
    ("print", "Debug.Printf"),
    ("Marker.Add", "Gui._MarkerAddOld"),
    ("Marker.AddBlip", "Gui._MarkerAdd"),
    ("Marker.AddTripwire", "Gui._MarkerAddTripwire"),
    ("Marker.AddDisc", "Gui._MarkerAddDisc"),
    ("Marker.Add3D", "Gui._MarkerAdd3D"),
    ("Marker.Remove", "Gui._MarkerRemove"),
    ("Marker.SetGroupedBlipLimit", "Gui._MarkerSetBlipLimit"),
    ("Marker.SetLocation", "Gui._MarkerSetLocation"),
    ("Marker.SetColor", "Gui._MarkerSetColor"),
    ("Marker.SetFollowGuid", "Gui._MarkerSetFollowGuid"),
    ("Marker.SetScale", "Gui._MarkerSetScale"),
    ("Marker.Pulse", "Gui._MarkerPulse"),
    ("Marker.HaltPulse", "Gui._MarkerHaltPulse"),
];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The native a script's callee names, when it names one on the list.
fn native_for(callee: &str, known: &BTreeMap<String, String>) -> Option<String> {
    if known.contains_key(callee) {
        return Some(callee.to_owned());
    }
    if let Some((_, to)) = ALIASES.iter().find(|(from, _)| *from == callee) {
        return Some((*to).to_owned());
    }
    // `Math = math`.
    if let Some(rest) = callee.strip_prefix("Math.") {
        let path = format!("math.{rest}");
        if known.contains_key(&path) {
            return Some(path);
        }
    }
    None
}

fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let [wad_path, list_path] = args else {
        return Err("usage: lua_natives <vz.wad> <natives.tsv>".into());
    };
    // Path -> address.
    let mut known = BTreeMap::new();
    for line in std::fs::read_to_string(list_path)?.lines() {
        let mut cols = line.split('\t');
        if let (Some(path), Some(addr)) = (cols.next(), cols.next()) {
            known.insert(path.trim().to_owned(), addr.trim().to_ascii_lowercase());
        }
    }

    let mut wad = WadArchive::open(BufReader::new(File::open(wad_path)?))?;
    // Path -> (call sites, scripts).
    let mut calls: BTreeMap<String, (usize, BTreeSet<u32>)> = BTreeMap::new();
    let mut scripts = BTreeSet::new();
    for block in 0..wad.index().blocks().len() {
        let decoded = wad.read_block(block)?;
        let Ok(contents) = BlockContents::parse(&decoded) else {
            continue;
        };
        for (entry, data) in contents.iter() {
            if entry.type_hash != SCRIPT_TYPE || !scripts.insert(entry.name_hash) {
                continue;
            }
            let Ok(chunk) = Chunk::from_asset(data) else {
                continue;
            };
            for call in chunk.main.calls() {
                if let Some(path) = native_for(&call.callee, &known) {
                    let e = calls.entry(path).or_default();
                    e.0 += 1;
                    e.1.insert(entry.name_hash);
                }
            }
        }
    }

    let data = GameData::read(&mut wad)?;
    let mission = Mission::new(data, "Mattias", [0.0; 3])?;
    let lua = mission.lua();
    // "function", "stub" (a raw stub table), "table", or "nil" for each
    // step of the path, read without metatables.
    let probe: mlua::Function = lua
        .load(
            "return function(path)
               local t = _G
               local out = {}
               for part in string.gmatch(path, '[^.]+') do
                 if type(t) ~= 'table' or rawget(t, '__m2_stub') then
                   out[#out + 1] = 'nil'
                   t = nil
                 else
                   t = rawget(t, part)
                   if t == nil then out[#out + 1] = 'nil'
                   elseif type(t) == 'table' and rawget(t, '__m2_stub') then
                     out[#out + 1] = 'stub'
                   else out[#out + 1] = type(t) end
                 end
               end
               return table.concat(out, ' ')
             end",
        )
        .eval()?;

    eprintln!("{} scripts read", scripts.len());
    println!("path\taddress\tstatus\tsites\tscripts");
    for (path, addr) in &known {
        let steps: String = probe.call(path.as_str())?;
        let steps: Vec<&str> = steps.split(' ').collect();
        let last = steps.last().copied().unwrap_or("nil");
        let parents_ok = steps[..steps.len() - 1].iter().all(|s| *s == "table");
        // Served through an alias the port writes itself.
        let mut via_alias = false;
        for (from, _) in ALIASES.iter().filter(|(_, to)| to == path) {
            let s: String = probe.call(*from)?;
            via_alias |=
                s.split(' ').all(|x| x == "table" || x == "function") && s.ends_with("function");
        }
        let status = if last == "function" || (last == "table" && parents_ok) {
            if addr == EMPTY_NATIVE {
                "noop"
            } else {
                "implemented"
            }
        } else if via_alias {
            "alias"
        } else if parents_ok {
            "stubbed"
        } else {
            "missing"
        };
        let (sites, users) = calls.get(path).map_or((0, 0), |(s, u)| (*s, u.len()));
        println!("{path}\t{addr}\t{status}\t{sites}\t{users}");
    }
    Ok(())
}
