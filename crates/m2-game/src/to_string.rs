//! `Sys.ToStringL`, which is the scripts' `tostring`.
//!
//! **From the 360 code** (0x82344170): the registration of `Sys` keeps
//! Lua's own function as the global `_tostring` and puts this one in place
//! of `tostring`. With one argument:
//! - a value that is not a table is what `_tostring` makes of it;
//! - a table is one line `"<key> - <value>\n"` for each pair, key and value
//!   each through `_tostring` (a table inside it is not opened). Each new
//!   line goes in front of those before, so the last pair comes first;
//! - a table with nothing in it is `"(empty)"`.
//!
//! Without an argument it is `""`, where Lua's own raises an error. With
//! several, the last a table or not, see [`to_string_l`].
//!
//! A number is written with `%.14g` (`luaV_tostring` 0x827EB278), as the
//! port's Lua does, but the 360 holds it as a 32-bit float: 0.1 is written
//! `0.10000000149012`. So the number goes through one here.
//!
//! **Not the 360's:** the order of the pairs is the port's Lua's own
//! (`next`); for keys that aren't 1, 2, 3... the 360's may differ. A
//! number joined on with `..` does not go through this, and is written
//! from the port's 64-bit one. A guid is written as the port's C library
//! writes a pointer.

use mlua::{Function, Lua, MultiValue, Table, Value};

/// The global Lua's own `tostring` is kept as.
const PLAIN: &str = "_tostring";

pub(crate) fn install(lua: &Lua, sys: &Table) -> mlua::Result<()> {
    let globals = lua.globals();
    // Kept once: a second install must not take this one for Lua's own.
    if globals.raw_get::<Value>(PLAIN)?.is_nil() {
        globals.raw_set(PLAIN, globals.raw_get::<Value>("tostring")?)?;
    }
    let f = crate::script::safe_function(lua, to_string_l)?;
    sys.raw_set("ToStringL", &f)?;
    globals.raw_set("tostring", f)
}

/// `Sys.ToStringL(...)`.
///
/// Several arguments ending in one that is not a table: the 360 puts
/// `_tostring` under them all and calls with one argument, so the last but
/// one is called with the last. What answers is then on top of the stack:
/// that call's result, or if it fails (as it does unless the last but one
/// is a function) the value under the two. Ending in a table, the 360 walks
/// the first argument instead, which must be a table or it reads what is
/// not one; that is not followed, and the last is listed.
fn to_string_l(lua: &Lua, args: MultiValue) -> mlua::Result<MultiValue> {
    let mut args = args.into_vec();
    let Some(last) = args.pop() else {
        return one(Value::String(lua.create_string("")?));
    };
    let plain: Function = lua.globals().raw_get(PLAIN)?;
    // The port's stand-in for a native it lacks is a table; the scripts
    // are not to see inside it.
    if let Value::Table(t) = &last
        && crate::script::stub_name(&last).is_none()
    {
        return one(Value::String(lua.create_string(list(lua, &plain, t)?)?));
    }
    let Some(called) = args.pop() else {
        return one(plain.call(held(last))?);
    };
    if let Value::Function(f) = &called
        && let Ok(made) = f.call::<Value>(last)
    {
        return one(made);
    }
    one(args.pop().unwrap_or(Value::Function(plain)))
}

/// A table's pairs, a line each, the last first.
fn list(lua: &Lua, plain: &Function, t: &Table) -> mlua::Result<Vec<u8>> {
    let mut lines: Vec<Vec<u8>> = Vec::new();
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair?;
        let mut line = text(lua, plain, k)?;
        line.extend_from_slice(b" - ");
        line.extend(text(lua, plain, v)?);
        line.push(b'\n');
        lines.push(line);
    }
    if lines.is_empty() {
        return Ok(b"(empty)".to_vec());
    }
    lines.reverse();
    Ok(lines.concat())
}

/// What `_tostring` makes of `v`, for joining on.
fn text(lua: &Lua, plain: &Function, v: Value) -> mlua::Result<Vec<u8>> {
    let made: Value = plain.call(held(v))?;
    let kind = made.type_name();
    match lua.coerce_string(made)? {
        Some(s) => Ok(s.as_bytes().to_vec()),
        None => Err(mlua::Error::runtime(format!(
            "attempt to concatenate a {kind} value"
        ))),
    }
}

/// A number as the 360's scripts hold it, a 32-bit float; anything else as
/// it is.
fn held(v: Value) -> Value {
    match v {
        Value::Integer(i) => Value::Number(f64::from(i as f32)),
        Value::Number(n) => Value::Number(f64::from(n as f32)),
        v => v,
    }
}

fn one(v: Value) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_vec(vec![v]))
}

#[cfg(test)]
mod tests {
    use crate::api::Shared;
    use crate::script::ScriptHost;

    fn setup() -> ScriptHost {
        let host = ScriptHost::new().unwrap();
        crate::api::install(host.lua(), &Shared::default()).unwrap();
        host
    }

    fn eval<T: mlua::FromLuaMulti>(host: &ScriptHost, code: &str) -> T {
        host.lua().load(code).eval().unwrap()
    }

    #[test]
    fn a_plain_value_is_luas_own_text() {
        let host = setup();
        let s = |code: &str| -> String { eval(&host, code) };
        assert_eq!(s("return tostring(12)"), "12");
        assert_eq!(s("return tostring('a')"), "a");
        assert_eq!(s("return tostring(nil) .. tostring(true)"), "niltrue");
        assert_eq!(s("return Sys.ToStringL(-3)"), "-3");
        assert!(eval::<bool>(
            &host,
            "return tostring(print) == _tostring(print)"
        ));
    }

    #[test]
    fn a_number_is_written_from_a_32_bit_float() {
        let host = setup();
        let s = |code: &str| -> String { eval(&host, code) };
        assert_eq!(s("return tostring(0.5)"), "0.5");
        assert_eq!(s("return tostring(0.1)"), "0.10000000149012");
        assert_eq!(s("return tostring(16777217)"), "16777216");
        assert_eq!(s("return tostring({ 0.1 })"), "1 - 0.10000000149012\n");
    }

    #[test]
    fn a_table_is_listed_last_pair_first() {
        let host = setup();
        let s = |code: &str| -> String { eval(&host, code) };
        assert_eq!(s("return tostring({})"), "(empty)");
        assert_eq!(
            s("return tostring({ 7, 'b', false })"),
            "3 - false\n2 - b\n1 - 7\n"
        );
        // A table inside is not opened.
        assert!(eval::<bool>(
            &host,
            "local t = {} return tostring({ t }) == '1 - ' .. _tostring(t) .. '\\n'"
        ));
        // Names come in the order `next` gives, turned round.
        assert!(eval::<bool>(
            &host,
            "local t, want = { a = 1, b = 2, c = 3 }, ''
             for k, v in pairs(t) do want = k .. ' - ' .. v .. '\\n' .. want end
             return tostring(t) == want"
        ));
    }

    /// `tostring(f())` where `f` answers nothing: the scripts write it, and
    /// Lua's own raises an error there.
    #[test]
    fn nothing_is_an_empty_text() {
        let host = setup();
        let s = |code: &str| -> String { eval(&host, code) };
        assert_eq!(s("return tostring()"), "");
        assert_eq!(s("return tostring((function() end)())"), "");
        assert!(eval::<bool>(&host, "return not pcall(_tostring)"));
    }

    #[test]
    fn several_values_call_the_last_but_one() {
        let host = setup();
        assert!(eval::<bool>(&host, "return tostring(1, 2) == _tostring"));
        assert_eq!(eval::<i64>(&host, "return tostring(1, 2, 3)"), 1);
        assert_eq!(eval::<i64>(&host, "return tostring(1, 2, 3, 4)"), 2);
        assert_eq!(
            eval::<String>(
                &host,
                "return tostring(function(a) return a .. '!' end, 'x')"
            ),
            "x!"
        );
        assert_eq!(
            eval::<String>(&host, "return tostring(1, { 5 })"),
            "1 - 5\n"
        );
    }

    #[test]
    fn installing_again_keeps_luas_own() {
        let host = setup();
        crate::api::install(host.lua(), &Shared::default()).unwrap();
        assert_eq!(
            eval::<String>(&host, "return _tostring({}) .. ''").get(..5),
            Some("table")
        );
        assert_eq!(eval::<String>(&host, "return tostring({ 7 })"), "1 - 7\n");
    }
}
