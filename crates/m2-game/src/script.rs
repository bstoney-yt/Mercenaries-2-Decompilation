//! Running the game's mission scripts.
//!
//! The scripts are compiled Lua 5.1 (see `m2_assets::lua`). They are read
//! from the player's own install, rewritten for this machine's Lua loader,
//! and run in a stock Lua 5.1 VM (`mlua`, vendored). The engine libraries
//! they call (`Event`, `Object`, `Pg`, ...) are provided from Rust; any
//! the host doesn't provide yet can be stubbed, so a script runs and the
//! calls it makes are recorded instead of failing.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use m2_assets::lua::Chunk;

use crate::library::Library;
use mlua::{ChunkMode, Function, Lua, MultiValue, Table, Value};

/// Errors from loading or running a script.
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    #[error("Lua 5.0 chunks are not run")]
    Version,
    #[error(transparent)]
    Lua(#[from] mlua::Error),
}

/// A Lua VM for the game's scripts.
#[derive(Debug)]
pub struct ScriptHost {
    lua: Lua,
    /// Calls made on stubs, in order: `"Event.Create"`, `"m:SetTimer"`.
    log: Rc<RefCell<Vec<String>>>,
    /// Natives not written yet that the scripts called, each with the line
    /// it was told by ([`tell_unported`]).
    unported: Unported,
    /// The metatable shared by every stub.
    stub_meta: Table,
    /// Modules loaded so far, in order, with the script each resolved to.
    modules: Rc<RefCell<Vec<LoadedModule>>>,
    /// Modules in the order their chunks finished running: a module after
    /// everything it imports, the order `Init` runs in.
    finished: Rc<RefCell<Vec<String>>>,
}

/// A module name as loaded, and the script hash it resolved to.
pub type LoadedModule = (String, Option<u32>);

thread_local! {
    /// Whether stub calls are logged with their arguments.
    static STUB_ARGS: bool = std::env::var_os("M2_STUB_ARGS").is_some();
}

/// Natives not written yet that were called, with the line for each.
type Unported = Rc<RefCell<BTreeMap<String, String>>>;

/// Says on stderr that the scripts called native `name`, which the port
/// doesn't have, and from where: `script: unported native Net.Foo called
/// from MrxUtil:506`. Once for each name.
fn tell_unported(lua: &Lua, told: &Unported, name: &str) {
    if told.borrow().contains_key(name) {
        return;
    }
    // The innermost frame with a line of a script's: not a native's, nor
    // one of the port's own chunks (`=m2-wrap`).
    let mut from = None;
    for level in 0..32 {
        let frame = lua.inspect_stack(level, |d| {
            let source = d.source();
            let src = source.short_src.as_deref().unwrap_or("?").to_owned();
            (src, d.current_line())
        });
        match frame {
            None => break,
            Some((src, Some(line))) if !src.starts_with("m2-") => {
                from = Some(format!("{src}:{line}"));
                break;
            }
            Some(_) => {}
        }
    }
    let from = from.as_deref().unwrap_or("?");
    let line = format!("script: unported native {name} called from {from}");
    eprintln!("{line}");
    told.borrow_mut().insert(name.to_owned(), line);
}

/// Whether stub calls are logged with their arguments (`M2_STUB_ARGS`).
pub fn stub_args() -> bool {
    STUB_ARGS.with(|on| *on)
}

/// A stub call's argument as the log shows it: numbers, short strings,
/// stubs by name, other tables as `{}`.
pub(crate) fn show_arg(v: &Value) -> String {
    match v {
        Value::Nil => "nil".to_owned(),
        Value::Boolean(b) => b.to_string(),
        Value::Integer(i) => i.to_string(),
        Value::Number(n) => format!("{n:.2}"),
        Value::String(s) => {
            let s = s.to_string_lossy();
            let cut: String = s.chars().take(40).collect();
            format!("{cut:?}")
        }
        Value::Table(t) => t
            .raw_get::<Option<String>>(STUB_NAME)
            .ok()
            .flatten()
            .unwrap_or_else(|| "{}".to_owned()),
        other => other.type_name().to_owned(),
    }
}

/// Key in a stub table holding its name.
const STUB_NAME: &str = "__m2_stub";

/// Registry key of the set of names the scripts define
/// ([`ScriptHost::script_names`]).
const SCRIPT_NAMES: &str = "m2_script_names";

/// The game's Lua keeps a table's size apart from its contents, as Lua 5.1
/// built with `LUA_COMPAT_GETN` does (from the 360 code: `table.insert`,
/// 0x827E3880, ends with the auxiliary library's `setn`, 0x827E0A80, which
/// stores the size in the table's own numeric `n` if it has one, else in
/// a weak table of sizes; its `getn`, 0x827E0B88, reads those before the
/// length operator). A stock 5.1 VM finds the size with `#`, which a hole
/// cuts short: `{ true, nil, 1, " ", true }` with two values inserted at
/// its front unpacks as 3 values there, 7 in the game (the GUI's
/// `CallActionScriptCallback` inserts the widget and function name before
/// the arguments, so the contract fanfare's `fanfareInitialize` lost its
/// player count). `table.insert`, `remove`, `getn`, `setn`, `concat`,
/// `foreachi` and `unpack` keep the sizes as the game's do; `#` is the
/// VM's own, as it is in the game.
const COMPAT_GETN: &str = r##"
local rawget, rawset, type, floor = rawget, rawset, type, math.floor
local sizes = setmetatable({}, { __mode = "k" })
local function getn(t)
    local n = rawget(t, "n")
    if type(n) == "number" then return floor(n) end
    n = sizes[t]
    if type(n) == "number" then return n end
    return #t
end
local function setn(t, n)
    if type(rawget(t, "n")) == "number" then rawset(t, "n", n) else sizes[t] = n end
end
local function checktable(t, f)
    if type(t) ~= "table" then
        error("bad argument #1 to '" .. f .. "' (table expected, got " .. type(t) .. ")", 3)
    end
end
local unpack0, concat0 = unpack, table.concat
function table.getn(t) checktable(t, "getn") return getn(t) end
function table.setn(t, n) checktable(t, "setn") setn(t, n) return t end
function table.insert(t, ...)
    checktable(t, "insert")
    local e = getn(t) + 1
    local argc = select("#", ...)
    local pos, v
    if argc == 1 then
        pos, v = e, ...
    elseif argc == 2 then
        pos, v = ...
        pos = floor(pos)
        if pos > e then e = pos end
        for i = e, pos + 1, -1 do rawset(t, i, rawget(t, i - 1)) end
    else
        error("wrong number of arguments to 'insert'", 2)
    end
    setn(t, e)
    rawset(t, pos, v)
end
function table.remove(t, pos)
    checktable(t, "remove")
    local e = getn(t)
    pos = pos and floor(pos) or e
    if not (1 <= pos and pos <= e) then return end
    setn(t, e - 1)
    local v = rawget(t, pos)
    for i = pos, e - 1 do rawset(t, i, rawget(t, i + 1)) end
    rawset(t, e, nil)
    return v
end
function table.concat(t, sep, i, j)
    checktable(t, "concat")
    return concat0(t, sep or "", i or 1, j or getn(t))
end
function table.foreachi(t, f)
    checktable(t, "foreachi")
    for i = 1, getn(t) do
        local r = f(i, t[i])
        if r ~= nil then return r end
    end
end
function unpack(t, i, j)
    if type(t) ~= "table" then return unpack0(t, i, j) end
    return unpack0(t, i or 1, j or getn(t))
end
"##;

/// Makes a script thread that dies with an error say so in the log.
///
/// The game's scripts run their own threads (`coroutine.resume`,
/// `coroutine.wrap`) and drop the `false, err` a failed resume returns,
/// so a thread that dies on an error the host can't answer (a missing
/// engine call, say) used to vanish without a word: one waiting on a
/// load that never finished left an endless loading screen and nothing
/// in the log. This wraps both: a resume that fails writes
/// `script thread died: <err>` and the thread's traceback through `log`,
/// once per thread (resuming a dead thread again fails again), and gives
/// back what the stock function gave. `coroutine.wrap`'s error still goes
/// on to its caller, as the stock one's does.
///
/// Invented: the game's own Lua does not log this (a host-side
/// diagnostic, it changes nothing the scripts see).
const THREAD_ERRORS: &str = r##"
local log = ...
local resume0, create, status = coroutine.resume, coroutine.create, coroutine.status
local traceback = debug and debug.traceback or function() return "(no traceback)" end
local tostring, error = tostring, error
local told = setmetatable({}, { __mode = "k" })
local function report(co, ok, ...)
    if not ok and not told[co] then
        told[co] = true
        log("script thread died: " .. tostring((...)) .. "\n" .. traceback(co))
    end
    return ok, ...
end
function coroutine.resume(co, ...)
    return report(co, resume0(co, ...))
end
local function pass(ok, ...)
    if ok then return ... end
    error((...), 0)
end
function coroutine.wrap(f)
    local co = create(f)
    return function(...)
        return pass(report(co, resume0(co, ...)))
    end
end
"##;

/// Installs [`THREAD_ERRORS`] in `lua`, writing through `log`.
pub(crate) fn report_dead_threads(lua: &Lua, log: Function) -> mlua::Result<()> {
    lua.load(THREAD_ERRORS)
        .set_name("=m2-thread-errors")
        .set_mode(ChunkMode::Text)
        .call(log)
}

impl ScriptHost {
    pub fn new() -> Result<Self, ScriptError> {
        // SAFETY: loading precompiled chunks needs the unsafe constructor.
        // Only chunks from the game's own archives, rewritten by
        // `Chunk::to_host_lua51` and checked by Lua 5.1's bytecode
        // verifier on load, are loaded as binary.
        let lua = unsafe { Lua::unsafe_new() };
        let log: Rc<RefCell<Vec<String>>> = Rc::default();
        let wrap: Function = lua
            .load(
                r#"
                local function check(ok, ...)
                    if ok then return ... end
                    error((...), 2)
                end
                return function(raw)
                    return function(...) return check(raw(...)) end
                end
                "#,
            )
            .set_name("=m2-wrap")
            .set_mode(ChunkMode::Text)
            .eval()?;
        lua.set_named_registry_value("m2_wrap", wrap)?;
        lua.load(COMPAT_GETN)
            .set_name("=m2-compat-getn")
            .set_mode(ChunkMode::Text)
            .exec()?;
        let log_to_stderr = lua.create_function(|_, line: mlua::String| {
            eprintln!("{}", line.to_string_lossy());
            Ok(())
        })?;
        report_dead_threads(&lua, log_to_stderr)?;
        let stub_meta = lua.create_table()?;
        stub_meta.set(
            "__index",
            safe_function(&lua, |lua, args| {
                let (Some(Value::Table(t)), key) = (args.front().cloned(), args.get(1)) else {
                    return Ok(MultiValue::new());
                };
                let parent: String = t.raw_get(STUB_NAME)?;
                let key = match key {
                    Some(Value::String(s)) => s.to_string_lossy(),
                    other => format!("[{}]", other.map_or("nil", Value::type_name)),
                };
                let child = stub(lua, &format!("{parent}.{key}"))?;
                // Remember it, so repeated lookups see the same table.
                t.raw_set(key, &child)?;
                Ok(MultiValue::from_vec(vec![Value::Table(child)]))
            })?,
        )?;
        let call_log = Rc::clone(&log);
        let unported = Unported::default();
        let told = Rc::clone(&unported);
        stub_meta.set(
            "__call",
            safe_function(&lua, move |lua, args| {
                let mut args = args.into_iter();
                let Some(Value::Table(callee)) = args.next() else {
                    return Ok(MultiValue::new());
                };
                let name: String = callee.raw_get(STUB_NAME)?;
                // A method call passes a stub as self: `m:SetTimer` rather
                // than `m.SetTimer`.
                let first = args.next();
                let receiver = first.as_ref().and_then(|a| match a {
                    Value::Table(t) => t.raw_get::<Option<String>>(STUB_NAME).ok().flatten(),
                    _ => None,
                });
                let method = receiver.as_ref().is_some_and(|r| {
                    name.strip_prefix(r.as_str())
                        .is_some_and(|k| k.starts_with('.'))
                });
                let mut shown = match &receiver {
                    Some(r) if method => format!("{r}:{}", &name[r.len() + 1..]),
                    _ => name.clone(),
                };
                tell_unported(lua, &told, &shown);
                // With `M2_STUB_ARGS` set, the arguments too (to learn what
                // the scripts ask of a call before it is written).
                if STUB_ARGS.with(|on| *on) {
                    let rest = (!method).then_some(first).flatten().into_iter().chain(args);
                    let shown_args: Vec<String> = rest.map(|v| show_arg(&v)).collect();
                    shown = format!("{shown}({})", shown_args.join(", "));
                }
                call_log.borrow_mut().push(shown);
                Ok(MultiValue::from_vec(vec![Value::Table(stub(
                    lua,
                    &format!("{name}()"),
                )?)]))
            })?,
        )?;
        // Stubs stand in for numbers too (`nHeight = Graphics.GetHeight()`):
        // in arithmetic a stub is 0, and joined to a string it is its name.
        let arithmetic: Table = lua
            .load(
                r#"
                local function n(v) return type(v) == "number" and v or 0 end
                local function s(v)
                    if type(v) == "table" then return rawget(v, "__m2_stub") or "" end
                    return v
                end
                return {
                    __add = function(a, b) return n(a) + n(b) end,
                    __sub = function(a, b) return n(a) - n(b) end,
                    __mul = function(a, b) return n(a) * n(b) end,
                    __div = function(a, b) return n(a) / n(b) end,
                    __mod = function(a, b) return n(a) % n(b) end,
                    __pow = function(a, b) return n(a) ^ n(b) end,
                    __unm = function() return 0 end,
                    __concat = function(a, b) return s(a) .. s(b) end,
                    __lt = function() return false end,
                    __le = function() return true end,
                }
                "#,
            )
            .set_name("=m2-stub-arithmetic")
            .set_mode(ChunkMode::Text)
            .eval()?;
        for pair in arithmetic.pairs::<String, Function>() {
            let (k, v) = pair?;
            stub_meta.set(k, v)?;
        }
        lua.set_named_registry_value("m2_stub_meta", &stub_meta)?;
        Ok(Self {
            lua,
            log,
            unported,
            stub_meta,
            modules: Rc::default(),
            finished: Rc::default(),
        })
    }

    pub fn lua(&self) -> &Lua {
        &self.lua
    }

    /// Makes global `name` a stub: any member is another stub, and
    /// calling one records the call and returns a stub.
    pub fn stub_global(&self, name: &str) -> Result<(), ScriptError> {
        let s = stub(&self.lua, name)?;
        self.lua.globals().set(name, s)?;
        Ok(())
    }

    /// A stub named `name`, to pass to scripts (as `self`, an object, an
    /// event).
    pub fn stub(&self, name: &str) -> Result<Table, ScriptError> {
        Ok(stub(&self.lua, name)?)
    }

    /// Names the scripts define themselves (their modules' functions and
    /// state, `SETGLOBAL` in their chunks): globals missing under these
    /// read nil rather than a stub ([`stub_missing_globals`](Self::stub_missing_globals)).
    pub fn script_names<I: IntoIterator<Item = String>>(
        &self,
        names: I,
    ) -> Result<(), ScriptError> {
        let t = match self
            .lua
            .named_registry_value::<Option<Table>>(SCRIPT_NAMES)?
        {
            Some(t) => t,
            None => {
                let t = self.lua.create_table()?;
                self.lua.set_named_registry_value(SCRIPT_NAMES, &t)?;
                t
            }
        };
        for n in names {
            t.raw_set(n, true)?;
        }
        Ok(())
    }

    /// Makes every global the host doesn't define a stub, so a script runs
    /// past libraries not written yet; see `default_for` for the globals
    /// that get plain values instead.
    pub fn stub_missing_globals(&self) -> Result<(), ScriptError> {
        let meta = self.lua.create_table()?;
        meta.set(
            "__index",
            safe_function(&self.lua, |lua, args| match (args.front(), args.get(1)) {
                (Some(Value::Table(g)), Some(Value::String(s))) => {
                    let name = s.to_string_lossy();
                    // `_bBootstrapComplete` and the like: a script's own
                    // state, nil until it sets it (and again after it sets
                    // it to nil).
                    if name.starts_with('_') {
                        return Ok(MultiValue::from_vec(vec![Value::Nil]));
                    }
                    // A name in lower case alone (`bil`, a slip for `nil`
                    // in the satellite designator) is no engine library:
                    // nil, as in plain Lua.
                    if name.bytes().all(|b| b.is_ascii_lowercase()) {
                        return Ok(MultiValue::from_vec(vec![Value::Nil]));
                    }
                    // A name the scripts define in their own modules
                    // ([`ScriptHost::script_names`]) is no engine library:
                    // nil, as in the game. Classes fall back to the
                    // globals, so a stub here would answer a method the
                    // object lacks (`MecRace.GetMissionId`, which
                    // `MrxTaskObjective.GetMissionAncestor` tests for).
                    if let Ok(Some(defined)) =
                        lua.named_registry_value::<Option<Table>>(SCRIPT_NAMES)
                        && defined.raw_get::<bool>(name.as_str()).unwrap_or(false)
                    {
                        return Ok(MultiValue::from_vec(vec![Value::Nil]));
                    }
                    // A contract's own global it reads before (or without)
                    // setting it ([`ScriptHost::nil_globals`]).
                    if let Ok(Value::Table(own)) = lua.named_registry_value::<Value>(NIL_GLOBALS)
                        && own.contains_key(name.as_str()).unwrap_or(false)
                    {
                        return Ok(MultiValue::from_vec(vec![Value::Nil]));
                    }
                    let value = match default_for(&name) {
                        Some(v) => v,
                        None => Value::Table(stub(lua, &name)?),
                    };
                    g.raw_set(name, &value)?;
                    Ok(MultiValue::from_vec(vec![value]))
                }
                _ => Ok(MultiValue::new()),
            })?,
        )?;
        self.lua.globals().set_metatable(Some(meta))?;
        Ok(())
    }

    /// Makes globals `names` read nil while unset, under
    /// [`stub_missing_globals`](Self::stub_missing_globals), not stubs:
    /// the contracts' own globals, which one contract sets and another
    /// reads without setting (PmcCon032 reads `PointDist`, which PmcCon031
    /// and PmcCon033 set; a stub there made its "Move to sandbags"
    /// delivery distance a table, and the delivery never came).
    pub fn nil_globals<'a>(
        &self,
        names: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), ScriptError> {
        let own = match self.lua.named_registry_value::<Value>(NIL_GLOBALS)? {
            Value::Table(t) => t,
            _ => self.lua.create_table()?,
        };
        for n in names {
            own.raw_set(n, true)?;
        }
        self.lua.set_named_registry_value(NIL_GLOBALS, own)?;
        Ok(())
    }

    /// Makes the members `libraries` (host tables such as `Pg`) don't
    /// define functions that record the call, as stubs do, and return
    /// nothing: an engine call not written yet answers nil rather than
    /// failing the script.
    pub fn complete_libraries(&self, libraries: &[&str]) -> Result<(), ScriptError> {
        for &library in libraries {
            let Value::Table(t) = self.lua.globals().raw_get::<Value>(library)? else {
                continue;
            };
            // Tables of their own inside a library (`Graphics.Atmosphere`)
            // stub what they lack too.
            for pair in t.pairs::<Value, Value>() {
                if let (Value::String(k), Value::Table(inner)) = pair? {
                    self.stub_members(&inner, &format!("{library}.{}", k.to_string_lossy()))?;
                }
            }
            self.stub_members(&t, library)?;
        }
        Ok(())
    }

    /// Gives table `t` (library `library`) a logged no-op for every member
    /// it lacks, unless it has a metatable already.
    fn stub_members(&self, t: &Table, library: &str) -> Result<(), ScriptError> {
        if t.metatable().is_some() {
            return Ok(());
        }
        let meta = self.lua.create_table()?;
        let log = Rc::clone(&self.log);
        let told = Rc::clone(&self.unported);
        let library = library.to_owned();
        meta.set(
            "__index",
            safe_function(&self.lua, move |lua, args| {
                let (Some(Value::Table(t)), Some(Value::String(k))) = (args.front(), args.get(1))
                else {
                    return Ok(MultiValue::new());
                };
                let name = format!("{library}.{}", k.to_string_lossy());
                // `Player.GetAllTargetMarkerPos()`: a list, which
                // scripts walk with `ipairs` straight away; empty.
                let list = k.to_string_lossy().starts_with("GetAll");
                let log = Rc::clone(&log);
                let told = Rc::clone(&told);
                let f = safe_function(lua, move |lua, args| {
                    tell_unported(lua, &told, &name);
                    let mut shown = name.clone();
                    if STUB_ARGS.with(|on| *on) {
                        let args: Vec<String> = args.iter().map(show_arg).collect();
                        shown = format!("{shown}({})", args.join(", "));
                    }
                    log.borrow_mut().push(shown);
                    Ok(if list {
                        MultiValue::from_vec(vec![Value::Table(lua.create_table()?)])
                    } else {
                        MultiValue::new()
                    })
                })?;
                t.raw_set(k.clone(), &f)?;
                Ok(MultiValue::from_vec(vec![Value::Function(f)]))
            })?,
        )?;
        t.set_metatable(Some(meta))?;
        Ok(())
    }

    /// Loads `chunk` as a function, named `name` in error messages.
    pub fn load(&self, chunk: &Chunk, name: &str) -> Result<Function, ScriptError> {
        let bytes = chunk
            .to_host_lua51(&format!("={name}"))
            .ok_or(ScriptError::Version)?;
        Ok(self
            .lua
            .load(&bytes[..])
            .set_name(format!("={name}"))
            .set_mode(ChunkMode::Binary)
            .into_function()?)
    }

    /// Takes the calls recorded on stubs so far.
    pub fn take_calls(&self) -> Vec<String> {
        std::mem::take(&mut self.log.borrow_mut())
    }

    /// The natives not written yet that were called so far, each by the
    /// line that told of it.
    pub fn unported(&self) -> Vec<String> {
        self.unported.borrow().values().cloned().collect()
    }

    pub fn is_stub(&self, value: &Value) -> bool {
        match value {
            Value::Table(t) => t
                .metatable()
                .is_some_and(|m| m.equals(&self.stub_meta).unwrap_or(false)),
            _ => false,
        }
    }
    /// Provides `import`, `inherit`, `dynamic_import` and `dynamic_remove`
    /// over `library`. A module runs once, in its own environment (which
    /// falls back to the globals), and that environment is the module (and
    /// a global of that name, unless one is already defined):
    /// `import("MrxUtil")` binds it as `MrxUtil` in the caller's
    /// environment, and `inherit("MrxTask")` also makes the caller's
    /// environment fall back to it, so the script extends that class. A
    /// module no script resolves to is empty, or with `stub_unresolved`
    /// answers every missing member with a stub.
    pub fn install_library(
        &self,
        library: Rc<Library>,
        stub_unresolved: bool,
    ) -> Result<(), ScriptError> {
        let cache = self.lua.create_table()?;
        let modules = Rc::clone(&self.modules);
        let finished = Rc::clone(&self.finished);
        let module = safe_function(&self.lua, move |lua, args| {
            let Some(Value::String(name)) = args.front() else {
                return Err(mlua::Error::runtime("module name must be a string"));
            };
            let name = name.to_string_lossy();
            let key = name.to_ascii_lowercase();
            if let Some(env) = cache.raw_get::<Option<Table>>(key.as_str())? {
                return Ok(MultiValue::from_vec(vec![Value::Table(env)]));
            }
            // A script is one module: one already loaded under another
            // name is a wrong match for this one.
            let resolved = library.resolve(&name).map(|(s, _, _)| s).filter(|s| {
                !modules.borrow().iter().any(|(other, hash)| {
                    *hash == Some(s.hash) && !other.eq_ignore_ascii_case(&name)
                })
            });
            modules
                .borrow_mut()
                .push((name.clone(), resolved.map(|s| s.hash)));
            let env = lua.create_table()?;
            let meta = lua.create_table()?;
            if resolved.is_none() && stub_unresolved {
                let prefix = name.clone();
                meta.set(
                    "__index",
                    safe_function(lua, move |lua, args| {
                        let Some(Value::String(k)) = args.get(1) else {
                            return Ok(MultiValue::new());
                        };
                        let k = k.to_string_lossy();
                        let v = match lua.globals().get::<Value>(k.as_str())? {
                            Value::Nil => Value::Table(stub(lua, &format!("{prefix}.{k}"))?),
                            v => v,
                        };
                        Ok(MultiValue::from_vec(vec![v]))
                    })?,
                )?;
            } else {
                meta.set("__index", lua.globals())?;
            }
            env.set_metatable(Some(meta))?;
            // Each module sees itself as `_THIS` (MrxTask.CreateChild
            // makes children with `_THIS:Create()`).
            env.raw_set("_THIS", &env)?;
            // Cached before it runs, so modules loading each other finish.
            cache.raw_set(key.as_str(), &env)?;
            // Loaded modules are globals too: scripts use some they never
            // import themselves (MrxMissionFlow reads WifMissionData).
            let globals = lua.globals();
            let free = match globals.raw_get::<Value>(name.as_str())? {
                Value::Nil => true,
                Value::Table(t) => t.raw_get::<Value>(STUB_NAME)? != Value::Nil,
                _ => false,
            };
            if free {
                globals.raw_set(name.as_str(), &env)?;
            }
            if let Some(script) = resolved {
                let source = format!("={name}");
                let bytes = script
                    .chunk
                    .to_host_lua51(&source)
                    .ok_or_else(|| mlua::Error::runtime(format!("{name}: Lua 5.0 chunk")))?;
                lua.load(&bytes[..])
                    .set_name(source)
                    .set_mode(ChunkMode::Binary)
                    .set_environment(env.clone())
                    .exec()?;
                finished.borrow_mut().push(name.clone());
            }
            Ok(MultiValue::from_vec(vec![Value::Table(env)]))
        })?;
        self.lua.globals().set("__m2_module", module)?;
        let notes = Rc::clone(&self.log);
        self.lua.globals().set(
            "__m2_note",
            safe_function(&self.lua, move |_, args| {
                if let Some(Value::String(s)) = args.front() {
                    notes
                        .borrow_mut()
                        .push(format!("note: {}", s.to_string_lossy()));
                }
                Ok(MultiValue::new())
            })?,
        )?;
        self.lua
            .load(
                r#"
                local module = __m2_module
                -- The environment of import's caller; the globals when the
                -- host calls import itself. (Under pcall, level 1 is pcall,
                -- 2 this function, 3 import and 4 its caller.)
                local function caller()
                    local ok, env = pcall(getfenv, 4)
                    if ok and type(env) == "table" then return env end
                    return _G
                end
                local function bind(env, name)
                    local m = module(name)
                    rawset(env, name, m)
                    return m
                end
                -- Whether t's fallback chain reaches target.
                local function reaches(t, target)
                    for _ = 1, 64 do
                        if t == target then return true end
                        local meta = getmetatable(t)
                        if type(meta) ~= "table" or type(meta.__index) ~= "table" then
                            return false
                        end
                        t = meta.__index
                    end
                    return true
                end
                function import(name) return bind(caller(), name) end
                -- dynamic_import(name, callback, args) loads in the
                -- background in the game: the callback runs later, with
                -- the args unpacked and then the module, when the host
                -- runs the deferred calls.
                __m2_deferred = {}
                function dynamic_import(name, callback, args)
                    local m = bind(caller(), name)
                    if type(callback) == "function" then
                        local a = {}
                        for i, v in ipairs(args or {}) do a[i] = v end
                        a[#a + 1] = m
                        local q = __m2_deferred
                        q[#q + 1] = { callback, a }
                    end
                    return m
                end
                function __m2_run_deferred()
                    local q = __m2_deferred
                    __m2_deferred = {}
                    local errors = {}
                    for _, d in ipairs(q) do
                        local ok, e = pcall(d[1], unpack(d[2]))
                        if not ok then errors[#errors + 1] = tostring(e) end
                    end
                    return #q, errors
                end
                function dynamic_remove(name) end
                -- The modules that have inherited a base.
                local inherits = setmetatable({}, { __mode = "k" })
                function inherit(name)
                    local env = caller()
                    local base = bind(env, name)
                    -- A wrongly resolved module could make a class its own
                    -- ancestor; keep the globals as the fallback then.
                    if env ~= _G and not reaches(base, env) then
                        -- A second base (`SupportAirPlane` inherits
                        -- `OrientedBlippable`, then `MrxFactionManager`):
                        -- the 360's `_INHERIT` (0x82316528) appends each
                        -- base to a list the module keeps, so the earlier
                        -- ones stay bases. Which the lookup tries first
                        -- was not found in the code: the latest here, as
                        -- before, then the earlier ones.
                        local meta = getmetatable(env)
                        local old = type(meta) == "table" and meta.__index
                        if (type(old) == "table" or type(old) == "function")
                            and old ~= _G and old ~= base and inherits[env] then
                            setmetatable(env, { __index = function(_, k)
                                local v = base[k]
                                if v ~= nil then return v end
                                if type(old) == "function" then return old(env, k) end
                                return old[k]
                            end })
                        else
                            setmetatable(env, { __index = base })
                        end
                        inherits[env] = true
                    else
                        __m2_note("inherit " .. tostring(name) .. " would loop")
                    end
                    return base
                end
                "#,
            )
            .set_name("=m2-modules")
            .set_mode(ChunkMode::Text)
            .exec()?;
        Ok(())
    }

    /// Runs the callbacks of `dynamic_import`s made since the last call
    /// (the modules are loaded; the game would have streamed them).
    /// Returns how many ran and the errors of those that failed. Call
    /// once a tick.
    pub fn run_deferred(&self) -> Result<(usize, Vec<String>), ScriptError> {
        let Ok(run) = self.lua.globals().raw_get::<Function>("__m2_run_deferred") else {
            return Ok((0, Vec::new()));
        };
        Ok(run.call::<(usize, Vec<String>)>(())?)
    }

    /// Calls `Init` on every module loaded so far that defines one, as the
    /// game's bootstraps do before play: many modules set up their tables
    /// there. A module's `Init` runs after those of the modules it
    /// imports (`MrxPmc.Init` builds widgets with what `MrxGui.Init` set
    /// up). Returns those that failed.
    pub fn init_modules(&self) -> Result<Vec<String>, ScriptError> {
        let mut failed = Vec::new();
        let globals = self.lua.globals();
        // An Init may import more modules, which append to the list (and
        // must not find it borrowed): snapshot it, and go round again for
        // the ones that joined.
        let mut done = 0;
        loop {
            let order = self.finished.borrow().clone();
            if done >= order.len() {
                break;
            }
            for name in &order[done..] {
                let Ok(Value::Table(m)) = globals.raw_get::<Value>(name.as_str()) else {
                    continue;
                };
                if let Ok(Value::Function(init)) = m.raw_get::<Value>("Init")
                    && let Err(e) = init.call::<()>(())
                {
                    failed.push(format!("{name}: {}", tidy(&e.to_string())));
                }
            }
            done = order.len();
        }
        Ok(failed)
    }

    /// Runs script `hash` from `library` as an entry point: in its own
    /// environment, like a module, returning that environment.
    pub fn run_script(&self, library: &Library, hash: u32) -> Result<Table, ScriptError> {
        let script = library
            .by_hash(hash)
            .ok_or_else(|| mlua::Error::runtime(format!("no script {hash:08x}")))?;
        let env = self.lua.create_table()?;
        let meta = self.lua.create_table()?;
        meta.set("__index", self.lua.globals())?;
        env.set_metatable(Some(meta))?;
        env.raw_set("_THIS", &env)?;
        let f = self.load(&script.chunk, &format!("{hash:08x}"))?;
        f.set_environment(env.clone())?;
        f.call::<()>(())?;
        Ok(env)
    }

    /// Modules loaded so far, in order, with the script each resolved to.
    pub fn modules(&self) -> Vec<LoadedModule> {
        self.modules.borrow().clone()
    }
}

/// A value for a global the scripts read but nothing defines, from the
/// type prefix of their naming convention: the screen size (the alpha's
/// default window), and nil for the other typed names (`nCount`, `sName`,
/// `bActive`, `tList`, `uPlayer`, `oFlash`, `gtAllSupport`), as in plain
/// Lua. A field an object's data leaves out falls through its class to the
/// globals (`self.sHqName` on the `PmcBoss` starter, whose
/// `WifStarterData` row has no HQ): it must read nil there, or the
/// starter looks like it belongs to an HQ named "" and `MrxHqManager`
/// fails before `WifPmcInterior.Enter`. `None` for other names, which
/// become stubs.
fn default_for(name: &str) -> Option<Value> {
    let mut chars = name.chars();
    let (Some(prefix), Some(next)) = (chars.next(), chars.next()) else {
        return None;
    };
    // A script's own global, `g` before the type's prefix (`gtAllSupport`:
    // the reward data's shop lists, built the first time they are asked
    // for while nil), is nil until the script sets it.
    if prefix == 'g'
        && next.is_ascii_lowercase()
        && chars.next().is_some_and(|c| c.is_ascii_uppercase())
    {
        return Some(Value::Nil);
    }
    // A contract's or job's own module (`OilCon020`, `PmcJob001`) not
    // loaded is nil, as in the game: the scripts' data modules see the
    // globals through `package.seeall`, so the HQ's briefing reading
    // `WifBriefingData[ "OilCon020" ]` (no entry of its own) finds the
    // global, and takes nil for "no briefing data". A stub there handed
    // its `tActors` loop a stub's name and stopped the briefing.
    if is_contract_module(name) {
        return Some(Value::Nil);
    }
    if !next.is_ascii_uppercase() {
        return None;
    }
    match (prefix, name) {
        (_, "nScreenWidth") => Some(Value::Number(1600.0)),
        (_, "nScreenHeight") => Some(Value::Number(900.0)),
        // A handle (`uPlayer`) no script has set is nil: VzaCon001's PDA
        // Close watch fires only while the global `uPlayer` is unset. An
        // object a script keeps (`oSystemDialogBoxFlash`) is nil until
        // made, as scripts test it (`if MrxGuiDialogBox.oSystemDialogBoxFlash
        // then`, read through the module to here).
        ('n' | 's' | 'b' | 't' | 'u' | 'o', _) => Some(Value::Nil),
        _ => None,
    }
}

/// Whether `name` is a contract's or job's module name, as the mission
/// flow names them: a faction's three letters, `Con` or `Job`, three
/// digits (`OilCon020`, `VzaCon001`, `PmcJob001`).
pub fn is_contract_module(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 9
        && b[0].is_ascii_uppercase()
        && b[1..3].iter().all(u8::is_ascii_lowercase)
        && matches!(&b[3..6], b"Con" | b"Job")
        && b[6..].iter().all(u8::is_ascii_digit)
}

/// The registry key of the globals that read nil while unset
/// ([`ScriptHost::nil_globals`]).
const NIL_GLOBALS: &str = "m2_nil_globals";

/// Drops the "runtime error: " each nested call adds to a message.
fn tidy(message: &str) -> &str {
    let mut m = message;
    while let Some(rest) = m.strip_prefix("runtime error: ") {
        m = rest;
    }
    m
}

/// A function scripts can call that runs `f`.
///
/// A Rust callback must never raise a Lua error itself: Lua 5.1 built as C
/// raises errors with `longjmp`, which on Windows unwinds through the Rust
/// frames between and aborts the process. So the Rust side returns
/// `true, results...` or `false, message`, and a small Lua wrapper raises
/// the error from Lua.
pub fn safe_function<F>(lua: &Lua, f: F) -> mlua::Result<Function>
where
    F: Fn(&Lua, MultiValue) -> mlua::Result<MultiValue> + 'static,
{
    let raw = lua.create_function(move |lua, args: MultiValue| {
        Ok(match f(lua, args) {
            Ok(mut results) => {
                results.push_front(Value::Boolean(true));
                results
            }
            Err(e) => MultiValue::from_vec(vec![
                Value::Boolean(false),
                Value::String(lua.create_string(tidy(&e.to_string()))?),
            ]),
        })
    })?;
    let wrap: Function = lua.named_registry_value("m2_wrap")?;
    wrap.call(raw)
}

/// The name of a stub (`"HealthCounter.Update"`), `None` for any other
/// value.
pub fn stub_name(value: &Value) -> Option<String> {
    match value {
        Value::Table(t) => t.raw_get::<Option<String>>(STUB_NAME).ok().flatten(),
        _ => None,
    }
}

fn stub(lua: &Lua, name: &str) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.raw_set(STUB_NAME, name)?;
    let meta: Table = lua.named_registry_value("m2_stub_meta")?;
    t.set_metatable(Some(meta))?;
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// See `m2-assets`' Lua tests for the source.
    const LUA51: &[u8] = include_bytes!("../../m2-assets/tests/data/mission51.luac");

    /// A VM with the debug library, as the host's has.
    fn with_debug() -> Lua {
        // SAFETY: only the tests' own source text is loaded.
        unsafe { Lua::unsafe_new() }
    }

    /// A thread's error, as [`report_dead_threads`] logs it, into `lines`.
    fn logged(lua: &Lua) -> Rc<RefCell<Vec<String>>> {
        let lines: Rc<RefCell<Vec<String>>> = Rc::default();
        let into = Rc::clone(&lines);
        let log = lua
            .create_function(move |_, l: String| {
                into.borrow_mut().push(l);
                Ok(())
            })
            .unwrap();
        report_dead_threads(lua, log).unwrap();
        lines
    }

    #[test]
    fn a_failed_resume_is_logged_once_and_returned_unchanged() {
        let lua = with_debug();
        let lines = logged(&lua);
        let (ok, err, again_ok, again_err): (bool, String, bool, String) = lua
            .load(
                "local co = coroutine.create(function() local x = nil; x.y = 1 end) \
                 local ok, err = coroutine.resume(co) \
                 local again_ok, again_err = coroutine.resume(co) \
                 return ok, err, again_ok, again_err",
            )
            .set_name("=t")
            .eval()
            .unwrap();
        assert!(!ok);
        assert!(err.contains("attempt to index"), "{err}");
        assert_eq!(
            (again_ok, again_err.as_str()),
            (false, "cannot resume dead coroutine")
        );
        let lines = lines.borrow();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].starts_with("script thread died: t:1: attempt to index"));
        assert!(lines[0].contains("stack traceback:"), "{}", lines[0]);
    }

    #[test]
    fn a_resume_that_works_is_not_logged_and_passes_values() {
        let lua = with_debug();
        let lines = logged(&lua);
        let got: (bool, i64, bool, i64) = lua
            .load(
                "local co = coroutine.create(function(a) local b = coroutine.yield(a + 1) return b * 2 end) \
                 local ok1, v1 = coroutine.resume(co, 1) \
                 local ok2, v2 = coroutine.resume(co, 5) \
                 return ok1, v1, ok2, v2",
            )
            .eval()
            .unwrap();
        assert_eq!(got, (true, 2, true, 10));
        assert!(lines.borrow().is_empty());
    }

    #[test]
    fn a_wrapped_thread_logs_and_still_raises() {
        let lua = with_debug();
        let lines = logged(&lua);
        let (ok, err, yielded): (bool, String, i64) = lua
            .load(
                "local y = coroutine.wrap(function() coroutine.yield(7) end)() \
                 local f = coroutine.wrap(function() error('boom') end) \
                 local ok, err = pcall(f) \
                 return ok, err, y",
            )
            .set_name("=w")
            .eval()
            .unwrap();
        assert_eq!(yielded, 7);
        assert!(!ok);
        assert!(err.ends_with("boom"), "{err}");
        assert_eq!(lines.borrow().len(), 1);
        assert!(lines.borrow()[0].starts_with("script thread died: w:1: boom"));
    }

    #[test]
    fn the_host_installs_the_thread_report() {
        let host = ScriptHost::new().unwrap();
        let wrapped: bool = host
            .lua()
            .load("return debug.getinfo(coroutine.resume, 'S').what == 'Lua'")
            .eval()
            .unwrap();
        assert!(wrapped);
    }

    #[test]
    fn a_contracts_own_global_reads_nil_until_set() {
        let host = ScriptHost::new().unwrap();
        host.stub_missing_globals().unwrap();
        host.nil_globals(["PointDist"]).unwrap();
        let lua = host.lua();
        // PmcCon032 reads PointDist, which only PmcCon031 and 033 set.
        assert!(lua.load("return PointDist == nil").eval::<bool>().unwrap());
        // Other unknown names are still stubs, and a set one reads back.
        assert!(
            lua.load("return type(SomeLibrary) == 'table'")
                .eval::<bool>()
                .unwrap()
        );
        lua.load("PointDist = 2.5").exec().unwrap();
        assert_eq!(lua.load("return PointDist").eval::<f64>().unwrap(), 2.5);
    }

    #[test]
    fn names_the_scripts_define_are_nil_not_stubs() {
        let host = ScriptHost::new().unwrap();
        host.stub_missing_globals().unwrap();
        host.script_names(["GetMissionId".to_owned()]).unwrap();
        let (method, library): (bool, bool) = host
            .lua()
            .load(
                "local race = setmetatable({}, { __index = _G }) \
                 return race.GetMissionId == nil, type(Pg) == 'table'",
            )
            .eval()
            .unwrap();
        assert_eq!((method, library), (true, true));
    }

    #[test]
    fn runs_a_compiled_script_against_stubs() {
        let host = ScriptHost::new().unwrap();
        host.stub_missing_globals().unwrap();
        let chunk = Chunk::parse(LUA51).unwrap();
        host.load(&chunk, "mission")
            .unwrap()
            .call::<()>(())
            .unwrap();
        let mission: Table = host.lua().globals().get("Mission").unwrap();
        assert!(!host.is_stub(&Value::Table(mission.clone())));
        let start: Function = mission.get("Start").unwrap();
        start.call::<()>(host.stub("m").unwrap()).unwrap();
        assert_eq!(
            host.take_calls(),
            ["Objective_Add", "Hud.Show", "m:SetTimer"]
        );
    }

    #[test]
    fn unset_globals_are_stubs_unless_read_raw() {
        let host = ScriptHost::new().unwrap();
        host.stub_missing_globals().unwrap();
        // Test drivers read their settings raw (`DRIVE_UNTIL`).
        let (plain, raw): (String, String) = host
            .lua()
            .load("return type(DRIVE_SOMEWHERE), type(rawget(_G, 'DRIVE_UNTIL'))")
            .eval()
            .unwrap();
        assert_eq!((plain.as_str(), raw.as_str()), ("table", "nil"));
    }

    #[test]
    fn modules_import_and_inherit_each_other() {
        let host = ScriptHost::new().unwrap();
        let library = Rc::new(crate::library::tests::library());
        host.install_library(Rc::clone(&library), false).unwrap();
        let user = host.run_script(&library, 4).unwrap();
        assert_eq!(user.get::<String>("Result").unwrap(), "hi there");
        let contract = host.run_script(&library, 3).unwrap();
        let task = host.lua().create_table().unwrap();
        task.set("n", 5).unwrap();
        // Its own Activated calls the base's: 5 * 2 + 1.
        let activated: Function = contract.get("Activated").unwrap();
        assert_eq!(activated.call::<i64>(&task).unwrap(), 11);
        // Inherited, not defined by the contract.
        let describe: Function = contract.get("Describe").unwrap();
        assert_eq!(describe.call::<String>(&task).unwrap(), "task");
        assert_eq!(
            host.modules(),
            [("Util".to_owned(), Some(1)), ("Task".to_owned(), Some(2))]
        );
        // Loaded modules are globals too, for scripts that never import
        // them.
        let greet: String = host.lua().load("return Util.Greet('you')").eval().unwrap();
        assert_eq!(greet, "hi you");
    }

    /// A module with two bases keeps both (the 360's `_INHERIT` lists
    /// them): what the later one lacks comes from the earlier one, and
    /// each is bound by its name as an import is.
    #[test]
    fn a_second_base_keeps_the_first() {
        let host = ScriptHost::new().unwrap();
        let library = Rc::new(crate::library::tests::library());
        host.install_library(Rc::clone(&library), false).unwrap();
        let (describe, greet, bound, missing, once): (bool, bool, bool, bool, bool) = host
            .lua()
            .load(
                r#"
                local env = setmetatable({}, { __index = _G })
                local two = setfenv(function()
                    inherit("Task")
                    inherit("Util")
                    return Describe == Task.Describe, Greet == Util.Greet,
                        rawget(getfenv(1), "Task") == Task, NoSuchName == nil
                end, env)
                local a, b, c, d = two()
                -- One base: as before, the base itself is the fallback.
                local single = setmetatable({}, { __index = _G })
                setfenv(function() inherit("Task") end, single)()
                return a, b, c, d, getmetatable(single).__index == Task
                "#,
            )
            .eval()
            .unwrap();
        assert!(describe, "the first base's");
        assert!(greet, "the second base's");
        assert!(bound && missing && once);
    }

    #[test]
    fn dynamic_imports_call_back_later_and_modules_init() {
        let host = ScriptHost::new().unwrap();
        let library = Rc::new(crate::library::tests::library());
        host.install_library(Rc::clone(&library), false).unwrap();
        host.lua()
            .load(
                r#"
                got = nil
                local m = dynamic_import("Util", function(a, b, mod)
                    got = a .. b
                    last_module = mod
                end, {"x", "y"})
                assert(m.Greet ~= nil and got == nil)
                Util.Init = function() Util.ready = true end
                "#,
            )
            .exec()
            .unwrap();
        assert_eq!(host.run_deferred().unwrap(), (1, Vec::new()));
        let got: String = host.lua().globals().get("got").unwrap();
        assert_eq!(got, "xy");
        let (this, module): (bool, bool) = host
            .lua()
            .load("return Util._THIS == Util, last_module == Util")
            .eval()
            .unwrap();
        assert_eq!((this, module), (true, true));
        assert!(host.init_modules().unwrap().is_empty());
        let ready: bool = host.lua().load("return Util.ready").eval().unwrap();
        assert!(ready);
    }

    #[test]
    fn modules_init_after_the_modules_they_import() {
        let host = ScriptHost::new().unwrap();
        let library = Rc::new(crate::library::tests::library());
        host.install_library(library, false).unwrap();
        // Task imports Util: Task starts loading first, Util finishes
        // first, and Init follows the finishing order.
        host.lua()
            .load(
                r#"
                import("Task")
                order = {}
                Util.Init = function() order[#order + 1] = "Util" end
                -- An Init may import more: those run their Init too.
                Task.Init = function()
                    order[#order + 1] = "Task"
                    import("There").Init = function() order[#order + 1] = "There" end
                end
                "#,
            )
            .exec()
            .unwrap();
        assert_eq!(
            host.modules(),
            [("Task".to_owned(), Some(2)), ("Util".to_owned(), Some(1))]
        );
        assert!(host.init_modules().unwrap().is_empty());
        let order: Vec<String> = host
            .lua()
            .load("return order")
            .eval::<Table>()
            .unwrap()
            .sequence_values()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(order, ["Util", "Task", "There"]);
    }

    #[test]
    fn a_script_is_only_one_module() {
        let host = ScriptHost::new().unwrap();
        let library = Rc::new(crate::library::tests::library());
        host.install_library(library, false).unwrap();
        // Neither name is a module; both fall back to the script naming
        // them (user.lua), which can only be the first.
        host.lua()
            .load("import('There'); import('Greet')")
            .exec()
            .unwrap();
        assert_eq!(
            host.modules(),
            [
                ("There".to_owned(), Some(4)),
                ("Util".to_owned(), Some(1)),
                ("Greet".to_owned(), None)
            ]
        );
    }

    #[test]
    fn unresolved_modules_can_be_stubs() {
        let host = ScriptHost::new().unwrap();
        host.install_library(Rc::new(Library::default()), true)
            .unwrap();
        host.lua()
            .load("import('Hud'); Hud.Show('x'); assert(tostring(1) == '1')")
            .exec()
            .unwrap();
        assert_eq!(host.take_calls(), ["Hud.Show"]);
        assert_eq!(host.modules(), [("Hud".to_owned(), None)]);
    }

    #[test]
    fn host_function_errors_are_raised_from_lua() {
        let host = ScriptHost::new().unwrap();
        let f = safe_function(host.lua(), |_, args| {
            if args.is_empty() {
                Err(mlua::Error::runtime("no arguments"))
            } else {
                Ok(args)
            }
        })
        .unwrap();
        host.lua().globals().set("echo", f).unwrap();
        let ok: (i64, String) = host
            .lua()
            .load("local ok, e = pcall(echo); assert(not ok); return echo(7, e)")
            .eval()
            .unwrap();
        assert_eq!(ok.0, 7);
        assert!(ok.1.contains("no arguments"), "{}", ok.1);
    }

    #[test]
    fn missing_globals_default_by_their_prefix() {
        let host = ScriptHost::new().unwrap();
        host.stub_missing_globals().unwrap();
        let h: f64 = host.lua().load("return nScreenHeight / 2").eval().unwrap();
        assert_eq!(h, 450.0);
        // Typed names nothing sets read nil, as in plain Lua: an object's
        // field missing from its data (`sHqName`) falls through its class
        // to the globals and must stay nil there.
        let plain: bool = host
            .lua()
            .load("return nCount == nil and sName == nil and bActive == nil and tList == nil")
            .eval()
            .unwrap();
        assert!(plain);
        let no_object: bool = host.lua().load("return oFlash == nil").eval().unwrap();
        assert!(no_object);
        // A script's own global (`gtAllSupport`) is nil until it builds it.
        let built: i64 = host
            .lua()
            .load("if not gtAllSupport then gtAllSupport = { 7 } end return gtAllSupport[1]")
            .eval()
            .unwrap();
        assert_eq!(built, 7);
        // A contract's module not loaded is nil, not a stub: the HQ's
        // briefing reads `WifBriefingData[ "OilCon020" ]` through to here.
        let contracts: bool = host
            .lua()
            .load("return OilCon020 == nil and PmcJob001 == nil and VzaCon001 == nil")
            .eval()
            .unwrap();
        assert!(contracts);
        assert!(!is_contract_module("OilCon20"));
        assert!(!is_contract_module("OILCon020"));
        assert!(!is_contract_module("MrxBriefing"));
        let is_stub: bool = host
            .lua()
            .load("return getmetatable(Event) ~= nil")
            .eval()
            .unwrap();
        assert!(is_stub);
        let (sum, text): (f64, String) = host
            .lua()
            .load("local h = Graphics.GetHeight(); return h / 2 + 3, 'w=' .. h")
            .eval()
            .unwrap();
        assert_eq!((sum, text.as_str()), (3.0, "w=Graphics.GetHeight()"));
        // A script's own state reads nil until set, and after it is unset.
        let unset: bool = host
            .lua()
            .load(
                "_bDone = true; _bDone = nil; \
                 return _bDone == nil and _tList == nil and uPlayer == nil",
            )
            .eval()
            .unwrap();
        assert!(unset);
    }

    #[test]
    fn a_field_missing_from_an_objects_data_reads_nil_through_its_class() {
        let host = ScriptHost::new().unwrap();
        host.stub_missing_globals().unwrap();
        // MrxStarter's pattern: the data row is the object, its class the
        // fallback, and the class's environment falls back to the globals.
        let hq: Value = host
            .lua()
            .load(
                "local Class = setmetatable({}, { __index = _G }) \
                 function Class.GetHq(self) return self.sHqName end \
                 local PmcBoss = setmetatable({ bPmcStarter = true }, { __index = Class }) \
                 return PmcBoss:GetHq()",
            )
            .eval()
            .unwrap();
        assert_eq!(hq, Value::Nil);
    }

    #[test]
    fn library_members_not_written_answer_nil() {
        let host = ScriptHost::new().unwrap();
        host.lua()
            .load("Pg = { Known = function() return 1 end }")
            .exec()
            .unwrap();
        host.complete_libraries(&["Pg", "Nothing"]).unwrap();
        let (known, missing): (i64, Option<i64>) = host
            .lua()
            .load("return Pg.Known(), Pg.LoadSomething('x')")
            .eval()
            .unwrap();
        assert_eq!((known, missing), (1, None));
        assert_eq!(host.take_calls(), ["Pg.LoadSomething"]);
        // Told of once, by where it was first called from.
        host.lua()
            .load("local a = 1\nPg.LoadSomething()\nNet.Foo.Bar()")
            .set_name("=MrxTest")
            .exec()
            .unwrap_err();
        host.stub_missing_globals().unwrap();
        host.lua()
            .load("local a = 1\nPg.LoadSomething()\nNet.Foo.Bar()")
            .set_name("=MrxTest")
            .exec()
            .unwrap();
        let told = host.unported();
        assert_eq!(told.len(), 2, "{told:?}");
        assert_eq!(
            told[0],
            "script: unported native Net.Foo.Bar called from MrxTest:3"
        );
        assert!(told[1].starts_with("script: unported native Pg.LoadSomething called from "));
        host.take_calls();
        let empty: bool = host
            .lua()
            .load("return #Pg.GetAllMarkers() == 0")
            .eval()
            .unwrap();
        assert!(empty);
    }

    #[test]
    fn script_errors_name_the_script() {
        let host = ScriptHost::new().unwrap();
        let chunk = Chunk::parse(LUA51).unwrap();
        host.load(&chunk, "mission")
            .unwrap()
            .call::<()>(())
            .unwrap();
        let start: Function = host
            .lua()
            .globals()
            .get::<Table>("Mission")
            .unwrap()
            .get("Start")
            .unwrap();
        // No stubs: Objective_Add is nil.
        let e = start.call::<()>(()).unwrap_err().to_string();
        assert!(e.contains("mission"), "{e}");
    }

    #[test]
    fn tables_keep_their_size_past_a_hole_as_the_games_lua_does() {
        let host = ScriptHost::new().unwrap();
        // The GUI's `CallActionScriptCallback`: the widget and the name
        // go in front of `{ bComplete, bAllowRetry (nil), nPlayers, ...}`,
        // then all of it is unpacked.
        let (n, players): (i64, i64) = host
            .lua()
            .load(
                r#"local t = { true, nil, 1, " ", true }
                table.insert(t, 1, "fanfareInitialize")
                table.insert(t, 1, 7)
                local a = { unpack(t) }
                return select('#', unpack(t)), a[5]"#,
            )
            .eval()
            .unwrap();
        assert_eq!((n, players), (7, 1));
        let (getn, after, removed, concat): (i64, i64, String, String) = host
            .lua()
            .load(
                r#"local t = { "a", "b", "c" }
                local g = table.getn(t)
                local r = table.remove(t, 1)
                local u = { n = 5 }
                table.insert(u, "x")
                return g, table.getn(t), r .. u.n .. tostring(u[6]), table.concat(t, ",")"#,
            )
            .eval()
            .unwrap();
        assert_eq!(
            (getn, after, removed.as_str(), concat.as_str()),
            (3, 2, "a6x", "b,c")
        );
    }
}
