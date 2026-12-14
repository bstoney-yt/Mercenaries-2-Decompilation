//! The mission scripts' `Graphics.Atmosphere` block: `Begin`, the
//! setters and `GetValue`, then `End`. `MrxActionHijack` uses it to
//! raise the bloom's contrast while she hijacks and to put it back after
//! (`ChangeAtmosphere`); see `docs/fidelity/atmosphere.md`.
//!
//! From the 360 code:
//! - `Begin` (0x82319248) copies the light now into a scratch record and
//!   opens the block (flag 0x831342BD);
//! - `SetValue(key, x)` (0x82318E40) and `SetColorValue(key, r, g, b, a)`
//!   (0x82318FA0) write the scratch record's field by the key's hash,
//!   only while a block is open;
//! - `GetValue(key)` (0x82318DA0) reads the scratch record, so the light
//!   as `Begin` found it plus what was set since; nothing outside a block;
//! - `End(t)` (0x82319288) eases the light to the scratch record over `t`
//!   seconds (none when left out), and `fTimeRestore` (if 0 or more)
//!   eases it back to the region's afterwards.
//!
//! `SetTime`, `SetTimeSpeed`, `SetLightIntensity`, the scatter setters,
//! `SetAmbientColor` and `SetAmbientCube` are called only by
//! `MrxBootstrap`'s default light for a level other than `vz`, so never
//! in the shipped game; they keep nothing here.

use mlua::{Lua, MultiValue, Table, Value};

use m2_engine::atmosphere::{Atmosphere, EditValue, ScriptAtmosphere};

use crate::api::{Command, ScriptWorld};

type Handler = fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>;

/// An open `Begin` block: the light it began from (if the game had told
/// one) and the values set since, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub from: Option<Atmosphere>,
    pub edits: Vec<(String, EditValue)>,
}

impl Block {
    /// What `GetValue(key)` reads: the last value set, else the light the
    /// block began from.
    pub fn value(&self, key: &str) -> Option<f32> {
        let set = self.edits.iter().rev().find_map(|(k, v)| match v {
            EditValue::Float(x) if k == key => Some(*x),
            _ => None,
        });
        set.or_else(|| self.from.as_ref()?.value(key))
    }
}

pub(crate) fn install(
    lua: &Lua,
    lib: &dyn Fn(&str) -> mlua::Result<Table>,
    add: &dyn Fn(&Table, &str, Handler) -> mlua::Result<()>,
) -> mlua::Result<()> {
    let graphics = lib("Graphics")?;
    // A plain table (the library's stubs would answer its members with
    // functions), which the region natives in `api.rs` join.
    let atmosphere = match graphics.raw_get::<Value>("Atmosphere")? {
        Value::Table(t) if t.metatable().is_none() => t,
        _ => {
            let t = lua.create_table()?;
            graphics.raw_set("Atmosphere", &t)?;
            t
        }
    };
    add(&atmosphere, "Begin", begin)?;
    add(&atmosphere, "End", end)?;
    add(&atmosphere, "SetValue", set_value)?;
    add(&atmosphere, "SetIntValue", set_value)?;
    add(&atmosphere, "SetColorValue", set_color_value)?;
    add(&atmosphere, "GetValue", get_value)?;
    add(&atmosphere, "IsInterpolating", is_interpolating)?;
    for name in [
        "SetTime",
        "SetTimeSpeed",
        "SetLightIntensity",
        "SetBetaMieMultiplier",
        "SetBetaRayMultiplier",
        "SetExtinctionMultiplier",
        "SetHenyeyGreensteinConst",
        "SetInscatteringMultiplier",
        "SetAmbientColor",
        "SetAmbientCube",
    ] {
        add(&atmosphere, name, nothing)?;
    }
    Ok(())
}

fn nothing(_: &mut ScriptWorld, _: &Lua, _: &[Value]) -> mlua::Result<MultiValue> {
    Ok(MultiValue::new())
}

fn number(v: Option<&Value>) -> Option<f32> {
    match v? {
        Value::Integer(i) => Some(*i as f32),
        Value::Number(n) => Some(*n as f32),
        _ => None,
    }
}

fn key(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.to_string_lossy()),
        _ => None,
    }
}

/// `Begin()`: opens a block from the light now.
fn begin(w: &mut ScriptWorld, _: &Lua, _: &[Value]) -> mlua::Result<MultiValue> {
    w.light_block = Some(Block {
        from: w.light_now.map(|(a, _)| a),
        edits: Vec::new(),
    });
    Ok(MultiValue::new())
}

/// `SetValue(key, x)` (and `SetIntValue`): only inside a block.
fn set_value(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    if let (Some(b), Some(k), Some(x)) = (&mut w.light_block, key(a.first()), number(a.get(1))) {
        b.edits.push((k, EditValue::Float(x)));
    }
    Ok(MultiValue::new())
}

/// `SetColorValue(key, r, g, b, a)`: only inside a block; the four
/// bytes packed red lowest ([`EditValue::colour`]).
fn set_color_value(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let byte = |i: usize| number(a.get(i)).map(|x| x as u32);
    if let (Some(b), Some(k), Some(r), Some(g), Some(bl), Some(al)) = (
        &mut w.light_block,
        key(a.first()),
        byte(1),
        byte(2),
        byte(3),
        byte(4),
    ) {
        b.edits.push((k, EditValue::colour(r, g, bl, al)));
    }
    Ok(MultiValue::new())
}

/// `GetValue(key)`: the block's value ([`Block::value`]); nothing
/// outside a block or for a key the light doesn't hold here.
fn get_value(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let v = w
        .light_block
        .as_ref()
        .zip(key(a.first()))
        .and_then(|(b, k)| b.value(&k));
    Ok(match v {
        Some(x) => MultiValue::from_vec(vec![Value::Number(f64::from(x))]),
        None => MultiValue::new(),
    })
}

/// `End(t)`: the block's light goes to the game, eased in over `t`
/// seconds (0 when left out); `fTimeRestore` among the values says how
/// long it eases back after (none when below 0).
fn end(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(block) = w.light_block.take() else {
        return Ok(MultiValue::new());
    };
    let mut restore = None;
    let mut edits = Vec::new();
    for (k, v) in block.edits {
        match (k.as_str(), v) {
            ("fTimeRestore", EditValue::Float(r)) => restore = Some(r).filter(|r| *r >= 0.0),
            _ => edits.push((k, v)),
        }
    }
    w.commands.push(Command::ScriptLight(ScriptAtmosphere {
        edits,
        interpolate: number(a.first()).unwrap_or(0.0).max(0.0),
        restore,
    }));
    Ok(MultiValue::new())
}

/// `IsInterpolating()`: whether the light is easing, as the game last
/// told (false before it has).
fn is_interpolating(w: &mut ScriptWorld, _: &Lua, _: &[Value]) -> mlua::Result<MultiValue> {
    let on = w.light_now.is_some_and(|(_, easing)| easing);
    Ok(MultiValue::from_vec(vec![Value::Boolean(on)]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Shared, install};
    use crate::script::ScriptHost;

    // `MrxActionHijack`'s `ChangeAtmosphere`, as the scripts run it: it
    // keeps three values, raises the contrast, and later puts them back.
    #[test]
    fn the_hijack_raises_the_contrast_and_puts_it_back() {
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        let mut light = Atmosphere::neutral();
        light.tone_map = Some(m2_render::ToneMap {
            target: 0.3,
            min: 0.0,
            max: 1.0,
            min_key: 0.0,
            max_key: 1.0,
            retention: 0.9,
            speed: 1.0,
            contrast_limit: 0.5,
            contrast: 1.0,
            log_average: false,
            average_power: -1.0,
        });
        world.borrow_mut().light_now = Some((light, false));
        install(host.lua(), &world).unwrap();
        let lua = host.lua();
        let run = |code: &str| lua.load(code).exec().unwrap();
        // Outside a block: setters keep nothing, getters answer nothing.
        run("Graphics.Atmosphere.SetValue('fBloomContastLimit', 9)");
        let n: usize = lua
            .load("return select('#', Graphics.Atmosphere.GetValue('fBloomContastLimit'))")
            .eval()
            .unwrap();
        assert_eq!(n, 0);
        let easing: bool = lua
            .load("return Graphics.Atmosphere.IsInterpolating()")
            .eval()
            .unwrap();
        assert!(!easing);
        run("
            local A = Graphics.Atmosphere
            A.Begin()
            kept = { A.GetValue('fBloomTargetLuminance'), A.GetValue('fBloomContastLimit'),
                     A.GetValue('fBloomContastMultiplier') }
            A.SetValue('fBloomContastLimit', 0.125)
            A.SetValue('fBloomContastMultiplier', 1.5)
            A.End(0.45)
        ");
        let kept: Vec<f32> = lua.load("return kept").eval().unwrap();
        assert_eq!(kept, vec![0.3, 0.5, 1.0]);
        let commands = std::mem::take(&mut world.borrow_mut().commands);
        let lights: Vec<_> = commands
            .iter()
            .filter_map(|c| match c {
                Command::ScriptLight(l) => Some(l.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            lights,
            vec![ScriptAtmosphere {
                edits: vec![
                    ("fBloomContastLimit".into(), EditValue::Float(0.125)),
                    ("fBloomContastMultiplier".into(), EditValue::Float(1.5)),
                ],
                interpolate: 0.45,
                restore: None,
            }]
        );
        // The game's light, contrast raised, then put back over 1.5 s.
        world.borrow_mut().light_now = Some((light.edited(&lights[0].edits).0, true));
        let easing: bool = lua
            .load("return Graphics.Atmosphere.IsInterpolating()")
            .eval()
            .unwrap();
        assert!(easing);
        run("
            local A = Graphics.Atmosphere
            A.Begin()
            A.SetValue('fBloomTargetLuminance', kept[1])
            A.SetValue('fBloomContastLimit', kept[2])
            A.SetValue('fBloomContastMultiplier', kept[3])
            A.SetValue('fTimeRestore', 2)
            A.End(1.5)
        ");
        let commands = std::mem::take(&mut world.borrow_mut().commands);
        let Some(Command::ScriptLight(back)) = commands
            .iter()
            .find(|c| matches!(c, Command::ScriptLight(_)))
        else {
            panic!("no light: {commands:?}");
        };
        assert_eq!(back.interpolate, 1.5);
        assert_eq!(back.restore, Some(2.0));
        let (put, _) = light.edited(&lights[0].edits).0.edited(&back.edits);
        assert_eq!(put.tone_map, light.tone_map);
    }
}
