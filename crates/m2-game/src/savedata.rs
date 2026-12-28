//! The scripts' own save data: what the bootstrap's `GenerateSaveData`
//! gathers from every module's `SaveSingleton` (the factions' relations,
//! the contracts done, her stockpile...), as Lua text the game can keep
//! in its save file and read back with Lua's own `load`.
//!
//! **From the 360 code** (`SaveData_Write` 0x8230BF60,
//! [`docs/fidelity/script-host.md`](../../../docs/fidelity/script-host.md)):
//! the text is written as the 360 writes it.
//! - The outermost table opens with `{` and a newline. Each entry is
//!   `[key] = value,` and a newline. A table value opens the same way and
//!   closes with `},` and a newline; the outermost closes with `}` and a
//!   newline.
//! - Keys may be guids, numbers or strings (`SaveData_CanWrite`
//!   0x8230BD40); values those, booleans or tables. Anything else (a
//!   boolean key, a function) is left out.
//! - Values (`SaveData_WriteValue` 0x8230BDD0): numbers as C's `%f` (six
//!   decimals: 0.1234567 comes back 0.123457), strings in double quotes
//!   **unescaped** (a quote or a newline in one spoils the text, as on the
//!   360), booleans `true`/`false`, guids `Sys.StringToGuid( '0x%p' )`.
//!
//! **Inferred:** `%p` as the 360's C library writes it, eight upper-case
//! hex digits. **Invented:** a table met again on the way down (a cycle)
//! is left out, where the 360's writer is not seen to guard against one;
//! the 96 KiB buffer's limit is not kept.
//!
//! **Invented:** an object template (the weapons she carries, the only
//! templates in the data) is written by its name,
//! `Pg.GetGuidByName( "Carbine" )`, where the 360 writes its guid. There
//! the guid is the template's id in the data. The port's is its own
//! number, which builds up to bf71552c gave out in the order of first use,
//! so it meant nothing in another session. Reading the text runs it, so
//! any build finds the template whatever its own numbers are.
//!
//! The text is packed into the 360's save record as the engine packs its
//! own ([`crate::save_record`]). Loading it hands it back to the bootstrap
//! (`LoadSingleton(data)` instead of a new game's `LoadSingleton(nil)`:
//! [`Mission::load_save`](crate::mission::Mission::load_save)), which
//! gives each module its part as the game does.

use mlua::Lua;

/// Lua that writes a table as the 360's save text (`__m2_save_text(t)`).
const WRITER: &str = r#"
local format, tostring, type, pairs = string.format, tostring, type, pairs
local function key_ok(k)
    local t = type(k)
    return t == "number" or t == "string" or t == "userdata"
end
local function value_ok(v)
    local t = type(v)
    return key_ok(v) or t == "boolean" or t == "table"
end
local templates = {}
local function scalar(v)
    local t = type(v)
    if t == "number" then return format("%f", v)
    elseif t == "string" then return '"' .. v .. '"'
    elseif t == "boolean" then return tostring(v)
    else
        local hex = string.match(tostring(v), "(%x+)$")
        local guid = hex and tonumber(hex, 16) or 0
        if templates[guid] then
            return 'Pg.GetGuidByName( "' .. templates[guid] .. '" )'
        end
        return format("Sys.StringToGuid( '0x%08X' )", guid)
    end
end
local function body(t, seen, out)
    seen[t] = true
    for k, v in pairs(t) do
        if key_ok(k) and value_ok(v) and not (type(v) == "table" and seen[v]) then
            out[#out + 1] = "[" .. scalar(k) .. "] = "
            if type(v) == "table" then
                out[#out + 1] = "{\n"
                body(v, seen, out)
                out[#out + 1] = "},\n"
            else
                out[#out + 1] = scalar(v) .. ",\n"
            end
        end
    end
    seen[t] = nil
end
function __m2_save_text(t)
    local names = rawget(_G, "__m2_saved_templates")
    templates = names and names() or {}
    local out = { "{\n" }
    if type(t) == "table" then body(t, {}, out) end
    out[#out + 1] = "}\n"
    return table.concat(out)
end
"#;

/// The scripts' save data now (`Scripts[bootstrap].GenerateSaveData()`),
/// as Lua text: `return` it to have it back. The cheat codes' mark goes
/// with it, under a key of ours ([`crate::console_cheats::SAVE_KEY`]).
pub fn generate(lua: &Lua, bootstrap: u32) -> mlua::Result<String> {
    lua.load(WRITER).set_name("=m2-save writer").exec()?;
    lua.load(format!(
        "local t = Scripts[\"{bootstrap:08x}\"].GenerateSaveData() \
         if type(t) == 'table' then t.{} = rawget(_G, '__m2_cheats') end \
         return __m2_save_text(t)",
        crate::console_cheats::SAVE_KEY
    ))
    .set_name("=m2-save")
    .eval()
}

/// Lua that says where the story stands: `WifMissionFlow.GetMissionStates`
/// (each contract `"complete"` or `"incomplete"`, by whether the flow
/// holds its key, then the one playing as `"active"`) and the contracts
/// the flow has unlocked (`tActiveMissions` of its `SaveSingleton`, as a
/// save keeps them), each list sorted. From the scripts' bytecode.
///
/// `SaveSingleton` walks the flow's `_tActiveMissions`, which only its
/// `Reset` creates; the game calls it at save time, after the bootstrap
/// has reset the flow, but autoplay asks from the first frame the scripts
/// run. Until then nothing is unlocked, so nothing is on offer.
pub const CONTRACTS: &str = r#"
local done, active, offered = {}, {}, {}
for _, s in ipairs(WifMissionFlow.GetMissionStates() or {}) do
    if s[2] == "complete" then done[#done + 1] = s[1]
    elseif s[2] == "active" then active[#active + 1] = s[1] end
end
local flow = {}
if getfenv(WifMissionFlow.SaveSingleton)._tActiveMissions ~= nil then
    flow = WifMissionFlow.SaveSingleton() or {}
end
for k in pairs(flow.tActiveMissions or {}) do
    offered[#offered + 1] = tostring(k)
end
table.sort(done) table.sort(active) table.sort(offered)
return done, active, offered
"#;

/// Where the story stands ([`CONTRACTS`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contracts {
    pub done: Vec<String>,
    pub active: Vec<String>,
    pub offered: Vec<String>,
}

impl std::fmt::Display for Contracts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} done [{}], active [{}], on offer [{}]",
            self.done.len(),
            self.done.join(" "),
            self.active.join(" "),
            self.offered.join(" ")
        )
    }
}

/// Where the story stands now ([`CONTRACTS`]).
pub fn contracts(lua: &Lua) -> mlua::Result<Contracts> {
    let (done, active, offered) = lua.load(CONTRACTS).set_name("=m2-contracts").eval()?;
    Ok(Contracts {
        done,
        active,
        offered,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contracts_are_read_from_the_flows_states_and_unlocks() {
        let lua = Lua::new();
        lua.load(
            r#"
            _tActiveMissions = {}
            WifMissionFlow = {
                SaveSingleton = function()
                    return { tActiveMissions = { PmcCon001 = {}, AllCon001 = {} } }
                end,
                GetMissionStates = function()
                    return { { "VzaCon001", "complete" }, { "PmcCon001", "incomplete" },
                        { "AllCon001", "incomplete" }, { "PmcCon001", "active" } }
                end,
            }
            "#,
        )
        .exec()
        .unwrap();
        let c = contracts(&lua).unwrap();
        assert_eq!(
            c,
            Contracts {
                done: vec!["VzaCon001".into()],
                active: vec!["PmcCon001".into()],
                offered: vec!["AllCon001".into(), "PmcCon001".into()],
            }
        );
        assert_eq!(
            c.to_string(),
            "1 done [VzaCon001], active [PmcCon001], on offer [AllCon001 PmcCon001]"
        );
    }

    #[test]
    fn contracts_before_the_flow_is_reset_offer_nothing() {
        let lua = Lua::new();
        lua.load(
            r#"
            WifMissionFlow = {
                SaveSingleton = function()
                    local t = {}
                    for k in pairs(_tActiveMissions) do t[k] = true end
                    return { tActiveMissions = t }
                end,
                GetMissionStates = function()
                    return { { "VzaCon001", "complete" }, { "PmcCon001", "active" } }
                end,
            }
            "#,
        )
        .exec()
        .unwrap();
        let c = contracts(&lua).unwrap();
        assert_eq!(
            c,
            Contracts {
                done: vec!["VzaCon001".into()],
                active: vec!["PmcCon001".into()],
                offered: vec![],
            }
        );
        lua.load("_tActiveMissions = { OilCon020 = {} }")
            .exec()
            .unwrap();
        assert_eq!(
            contracts(&lua).unwrap().offered,
            vec!["OilCon020".to_string()]
        );
    }

    /// Writes `body` (Lua building a table `t`) as the save text.
    fn written(lua: &Lua, body: &str) -> String {
        lua.load(format!(
            r#"Scripts = {{ ["00000001"] = {{ GenerateSaveData = function()
                {body}
                return t
            end }} }}"#
        ))
        .exec()
        .unwrap();
        generate(lua, 1).unwrap()
    }

    #[test]
    fn the_cheats_mark_is_saved_once_there_is_one() {
        let lua = Lua::new();
        lua.load(
            "Scripts = { ['00000001'] = { GenerateSaveData = function() return { n = 1 } end } }",
        )
        .exec()
        .unwrap();
        assert_eq!(generate(&lua, 1).unwrap(), "{\n[\"n\"] = 1.000000,\n}\n");
        lua.load("__m2_cheats = { bUsed = true }").exec().unwrap();
        let text = generate(&lua, 1).unwrap();
        assert!(
            text.contains("[\"tM2Cheats\"] = {\n[\"bUsed\"] = true,\n},"),
            "{text}"
        );
    }

    #[test]
    fn save_data_written_reads_back_the_same() {
        let lua = Lua::new();
        lua.load(
            r#"
            Sys = { StringToGuid = function(s) return "guid " .. tonumber(s) end }
            Scripts = { ["00000001"] = { GenerateSaveData = function()
                local t = { nCash = 25000, sName = "Line one",
                    tList = { 1, 2.5, true }, fCallback = print, [7] = -0.125 }
                t.tSelf = t
                return t
            end } }
            "#,
        )
        .exec()
        .unwrap();
        let text = generate(&lua, 1).unwrap();
        lua.globals().set("__text", text).unwrap();
        let (cash, name, second, seven, self_, f): (i64, String, f64, f64, bool, bool) = lua
            .load(
                "local t = loadstring('return ' .. __text)() \
                 return t.nCash, t.sName, t.tList[2], t[7], t.tSelf == nil, t.fCallback == nil",
            )
            .eval()
            .unwrap();
        assert_eq!(
            (cash, name.as_str(), second, seven, self_, f),
            (25000, "Line one", 2.5, -0.125, true, true)
        );
    }

    #[test]
    fn the_save_text_is_laid_out_as_the_360_writes_it() {
        let lua = Lua::new();
        let text = written(
            &lua,
            r#"t = { nCash = 25000 }
               t.tList = { 0.1234567 }"#,
        );
        let mut lines: Vec<&str> = text.lines().collect();
        // pairs' order aside: the outer braces, then the entries.
        assert_eq!(lines.remove(0), "{");
        assert_eq!(lines.pop(), Some("}"));
        assert!(text.ends_with("}\n"));
        let at = lines.iter().position(|l| *l == "[\"tList\"] = {").unwrap();
        assert_eq!(lines[at + 1], "[1.000000] = 0.123457,");
        assert_eq!(lines[at + 2], "},");
        assert!(lines.contains(&"[\"nCash\"] = 25000.000000,"));
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn boolean_keys_functions_and_cycles_are_left_out() {
        let lua = Lua::new();
        let text = written(
            &lua,
            r#"t = { [true] = 1, bOn = false, fCallback = print }
               t.tSelf = t"#,
        );
        assert_eq!(text, "{\n[\"bOn\"] = false,\n}\n");
    }

    #[test]
    fn guids_are_written_as_the_360_writes_them() {
        let lua = Lua::new();
        // Guids are light userdata, as the port's engine calls give them.
        let g = mlua::Value::LightUserData(mlua::LightUserData(0x9f305 as *mut _));
        lua.globals().set("__g", g).unwrap();
        let text = written(&lua, "t = { [__g] = __g }");
        assert_eq!(
            text,
            "{\n[Sys.StringToGuid( '0x0009F305' )] = Sys.StringToGuid( '0x0009F305' ),\n}\n"
        );
        // And read back through the game's own call.
        lua.load(r#"Sys = { StringToGuid = function(s) return tonumber(s) end }"#)
            .exec()
            .unwrap();
        lua.globals().set("__text", text).unwrap();
        let v: f64 = lua
            .load("local t = loadstring('return ' .. __text)() return t[0x9f305]")
            .eval()
            .unwrap();
        assert_eq!(v, f64::from(0x9f305));
    }

    /// A template is written by its name, as a key too; any other guid
    /// stays as the 360 writes it.
    #[test]
    fn a_template_is_written_by_its_name() {
        let lua = Lua::new();
        for (name, guid) in [("__carbine", 0x3123_4567), ("__placed", 0x9f305)] {
            let g = mlua::Value::LightUserData(mlua::LightUserData(guid as usize as *mut _));
            lua.globals().set(name, g).unwrap();
        }
        lua.load("function __m2_saved_templates() return { [0x31234567] = 'Carbine' } end")
            .exec()
            .unwrap();
        assert_eq!(
            written(&lua, "t = { __carbine }"),
            "{\n[1.000000] = Pg.GetGuidByName( \"Carbine\" ),\n}\n"
        );
        assert_eq!(
            written(&lua, "t = { [__carbine] = __placed }"),
            "{\n[Pg.GetGuidByName( \"Carbine\" )] = Sys.StringToGuid( '0x0009F305' ),\n}\n"
        );
    }

    #[test]
    fn save_data_written_reads_back_with_six_decimals() {
        let lua = Lua::new();
        let text = written(
            &lua,
            r#"t = { nCash = 25000, sName = "Mattias", tList = { 1, 2.5, true, 0.1234567 },
                   fCallback = print, [7] = -0.125, [true] = "gone" }"#,
        );
        lua.globals().set("__text", text).unwrap();
        let (cash, name, second, third, fourth, seven, f, b): (
            f64,
            String,
            f64,
            bool,
            f64,
            f64,
            bool,
            bool,
        ) = lua
            .load(
                "local t = loadstring('return ' .. __text)() \
                 return t.nCash, t.sName, t.tList[2], t.tList[3], t.tList[4], t[7], \
                 t.fCallback == nil, t[true] == nil",
            )
            .eval()
            .unwrap();
        assert_eq!(
            (cash, name.as_str(), second, third, fourth, seven, f, b),
            (25000.0, "Mattias", 2.5, true, 0.123457, -0.125, true, true)
        );
    }

    #[test]
    fn a_quote_in_a_string_spoils_the_text_as_on_the_360() {
        let lua = Lua::new();
        let text = written(&lua, r#"t = { s = 'say "hi"' }"#);
        assert_eq!(text, "{\n[\"s\"] = \"say \"hi\"\",\n}\n");
        lua.globals().set("__text", text).unwrap();
        assert!(
            lua.load("return loadstring('return ' .. __text)")
                .eval::<Option<mlua::Function>>()
                .unwrap()
                .is_none()
        );
    }
}
