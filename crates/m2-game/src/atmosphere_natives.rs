//! `Graphics.Atmosphere`'s block natives in the mission scripts' state:
//! `Begin`, `SetValue`, `SetColorValue`, `SetIntValue`, `GetValue`,
//! `GetColorValue`, `GetIntValue`, `End` and `IsInterpolating`.
//!
//! The hijack's `ChangeAtmosphere` (`mrxactionhijack`) is their mission
//! user: only while `IsInterpolating()` is false, it reads three tone-map
//! values in a block, sets the contrast limit to 0.125 and its multiplier
//! to 1.5 with `End(0.45)`, and when the hijack ends puts the three back
//! with `End(1.5)`.
//!
//! # Provenance
//!
//! From the 360 code:
//! - `Begin` 0x82319248 copies the light into a scratch record (0x8224CF08):
//!   the target whole when no change runs; else the blend at the running
//!   change's fraction (0x8224EB80) with `fTimeRestore` -1 and `iPriority`
//!   0. It opens the block (flag 0x831342BD).
//! - Setters and getters (0x82318E40, 0x82318FA0, 0x82319150, 0x82318DA0,
//!   0x82318ED0, 0x823190B0) act only inside a block, on the scratch
//!   record's field the key's hash names; a getter outside one returns
//!   nothing. `SetColorValue` packs `a<<24|b<<16|g<<8|r`.
//! - `End(t)` 0x82319288 sets `fInterpolateTime` to `t` (0 when absent)
//!   and closes the block; the light goes over only when no change runs or
//!   the running change's target has no higher `iPriority`
//!   ([`m2_engine::atmosphere::AtmosphereMix::script_end`]).
//! - `IsInterpolating` 0x823191E8: whether a change is running.
//!
//! Inferred:
//! - `End` lays the block's edits over the light at `End`, not at `Begin`.
//!   Every shipped block opens and ends in one call of a script, so they
//!   are the same light.
//! - A getter for a field the port doesn't keep returns nothing.
//! - Begin during a change copies colour words from the light now, which
//!   the port's blend takes from the target already.

use m2_engine::atmosphere::{Atmosphere, EditValue, ScriptAtmosphere};
use mlua::{Lua, MultiValue, Table, Value};

use crate::api::{Command, ScriptWorld};

type Handler = fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>;

/// What the scripts see of the light, as the game tells it each frame,
/// and the block a script has open.
#[derive(Clone, Debug, Default)]
pub struct AtmosphereNatives {
    /// The light now (the region's with a script's over it), and whether
    /// a change is running: set by the game each frame.
    pub now: Option<Atmosphere>,
    pub changing: bool,
    /// The open block, if any.
    block: Option<Block>,
}

/// A `Begin`..`End` block: the scratch record, the edits made to it,
/// `fTimeRestore` and `iPriority`.
#[derive(Clone, Debug)]
struct Block {
    scratch: Atmosphere,
    edits: Vec<(String, EditValue)>,
    restore: f32,
    priority: i32,
}

impl AtmosphereNatives {
    /// `Begin()`: the scratch record from the light now ([`Block`]).
    pub fn begin(&mut self) {
        // No light told yet: a record of zeros.
        let scratch = self.now.unwrap_or_else(Atmosphere::blank);
        let priority = if self.changing { 0 } else { scratch.priority };
        self.block = Some(Block {
            scratch,
            edits: Vec::new(),
            restore: -1.0,
            priority,
        });
    }

    /// Whether a block is open.
    pub fn in_block(&self) -> bool {
        self.block.is_some()
    }

    /// `SetValue`, `SetColorValue`, `SetIntValue`: no-ops outside a block.
    pub fn set(&mut self, name: &str, value: EditValue) {
        let Some(b) = &mut self.block else {
            return;
        };
        match (name, value) {
            ("fTimeRestore", EditValue::Float(v)) => b.restore = v,
            ("iPriority", EditValue::Int(v)) => b.priority = v,
            _ => {}
        }
        let (scratch, _) = b.scratch.edited(&[(name.to_owned(), value)]);
        b.scratch = scratch;
        b.edits.push((name.to_owned(), value));
    }

    /// `GetValue(name)`: the scratch record's float, only inside a block.
    pub fn get(&self, name: &str) -> Option<f32> {
        let b = self.block.as_ref()?;
        match name {
            "fTimeRestore" => Some(b.restore),
            _ => b.scratch.value(name),
        }
    }

    /// `GetColorValue(name)`: the packed word, only inside a block.
    pub fn get_colour(&self, name: &str) -> Option<u32> {
        self.block.as_ref()?.scratch.colour_value(name)
    }

    /// `GetIntValue(name)`: `iPriority`, only inside a block.
    pub fn get_int(&self, name: &str) -> Option<i32> {
        let b = self.block.as_ref()?;
        (name == "iPriority").then_some(b.priority)
    }

    /// `End(t)`: closes the block; the light and its priority for the game
    /// to lay over its own ([`Command::AtmosphereEnd`]). `None` outside a
    /// block.
    pub fn end(&mut self, t: f32) -> Option<(ScriptAtmosphere, i32)> {
        let b = self.block.take()?;
        let edits = b
            .edits
            .into_iter()
            .filter(|(n, _)| n != "fTimeRestore" && n != "iPriority")
            .collect();
        Some((
            ScriptAtmosphere {
                edits,
                interpolate: t.max(0.0),
                restore: (b.restore >= 0.0).then_some(b.restore),
            },
            b.priority,
        ))
    }
}

fn number(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        _ => None,
    }
}

fn key(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.to_string_lossy()),
        _ => None,
    }
}

fn values<I: IntoIterator<Item = Value>>(v: I) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_iter(v))
}

/// Adds the block natives to `Graphics.Atmosphere`.
pub(crate) fn install(
    table: &Table,
    add: &dyn Fn(&Table, &str, Handler) -> mlua::Result<()>,
) -> mlua::Result<()> {
    add(table, "Begin", |w, _, _| {
        w.atmosphere.begin();
        values([])
    })?;
    add(table, "SetValue", |w, _, a| {
        if let (Some(k), Some(v)) = (key(a.first()), number(a.get(1))) {
            w.atmosphere.set(&k, EditValue::Float(v as f32));
        }
        values([])
    })?;
    add(table, "SetColorValue", |w, _, a| {
        if let Some(k) = key(a.first()) {
            let n = |i: usize| number(a.get(i)).unwrap_or(0.0) as u32;
            w.atmosphere
                .set(&k, EditValue::colour(n(1), n(2), n(3), n(4)));
        }
        values([])
    })?;
    add(table, "SetIntValue", |w, _, a| {
        if let (Some(k), Some(v)) = (key(a.first()), number(a.get(1))) {
            w.atmosphere.set(&k, EditValue::Int(v as i32));
        }
        values([])
    })?;
    add(table, "GetValue", |w, _, a| {
        let v = key(a.first()).and_then(|k| w.atmosphere.get(&k));
        values(v.map(|v| Value::Number(f64::from(v))))
    })?;
    add(table, "GetColorValue", |w, _, a| {
        // Unpacked as `SetColorValue` takes it: r, g, b, a.
        let v = key(a.first()).and_then(|k| w.atmosphere.get_colour(&k));
        values(v.into_iter().flat_map(|word| {
            [0, 8, 16, 24].map(|s| Value::Integer(mlua::Integer::from(((word >> s) & 0xff) as u8)))
        }))
    })?;
    add(table, "GetIntValue", |w, _, a| {
        let v = key(a.first()).and_then(|k| w.atmosphere.get_int(&k));
        values(v.map(|v| Value::Integer(mlua::Integer::from(v))))
    })?;
    add(table, "End", |w, _, a| {
        let t = number(a.first()).unwrap_or(0.0) as f32;
        if let Some((light, priority)) = w.atmosphere.end(t) {
            w.commands.push(Command::AtmosphereEnd { light, priority });
        }
        values([])
    })?;
    add(table, "IsInterpolating", |w, _, _| {
        values([Value::Boolean(w.atmosphere.changing)])
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> Atmosphere {
        let edits = [
            ("fLightIntensity", 1.0),
            ("fBloomTargetLuminance", 0.18),
            ("fBloomContastLimit", 0.25),
            ("fBloomContastMultiplier", 1.0),
        ]
        .map(|(n, v)| (n.to_owned(), EditValue::Float(v)));
        Atmosphere::blank().edited(&edits).0
    }

    /// The hijack's round trip: three values read, changed, put back: the
    /// tone map comes back to exactly what it was.
    #[test]
    fn the_hijacks_round_trip_reads_and_puts_back_the_exact_values() {
        let mut n = AtmosphereNatives {
            now: Some(light()),
            ..Default::default()
        };
        assert_eq!(n.get("fBloomContastLimit"), None, "outside a block");
        n.begin();
        let saved = [
            n.get("fBloomTargetLuminance").unwrap(),
            n.get("fBloomContastLimit").unwrap(),
            n.get("fBloomContastMultiplier").unwrap(),
        ];
        assert_eq!(saved, [0.18, 0.25, 1.0]);
        n.set("fBloomContastLimit", EditValue::Float(0.125));
        n.set("fBloomContastMultiplier", EditValue::Float(1.5));
        let (on, priority) = n.end(0.45).unwrap();
        assert_eq!(on.interpolate, 0.45);
        assert_eq!(on.restore, None);
        assert_eq!(priority, 0);
        let changed = light().edited(&on.edits).0;
        assert_eq!(changed.tone_map.unwrap().contrast_limit, 0.125);
        // The hijack over: back from the changed light.
        n.now = Some(changed);
        n.begin();
        n.set("fBloomTargetLuminance", EditValue::Float(saved[0]));
        n.set("fBloomContastLimit", EditValue::Float(saved[1]));
        n.set("fBloomContastMultiplier", EditValue::Float(saved[2]));
        let (off, _) = n.end(1.5).unwrap();
        assert_eq!(off.interpolate, 1.5);
        assert_eq!(changed.edited(&off.edits).0, light());
        assert!(n.end(1.0).is_none(), "the block is closed");
    }

    /// Setters outside a block do nothing; `fTimeRestore` and `iPriority`
    /// go to the light's times and gate, not to its fields.
    #[test]
    fn setters_need_a_block_and_restore_and_priority_are_kept_apart() {
        let mut n = AtmosphereNatives {
            now: Some(light()),
            ..Default::default()
        };
        n.set("fLightIntensity", EditValue::Float(3.0));
        n.begin();
        assert_eq!(n.get("fLightIntensity"), Some(1.0));
        assert_eq!(n.get("fTimeRestore"), Some(-1.0));
        n.set("fTimeRestore", EditValue::Float(1.7));
        n.set("iPriority", EditValue::Int(2));
        n.set("uiAmbientColor", EditValue::colour(10, 20, 30, 255));
        assert_eq!(n.get_int("iPriority"), Some(2));
        assert_eq!(n.get_colour("uiAmbientColor"), Some(0xff1e_140a));
        let (s, priority) = n.end(0.0).unwrap();
        assert_eq!(s.restore, Some(1.7));
        assert_eq!(priority, 2);
        assert_eq!(s.edits.len(), 1);
    }

    /// From the 360 code: `Begin` during a change takes `iPriority` 0.
    #[test]
    fn a_block_opened_during_a_change_has_priority_0() {
        let mut lit = light();
        lit.priority = 3;
        let mut n = AtmosphereNatives {
            now: Some(lit),
            changing: false,
            ..Default::default()
        };
        n.begin();
        assert_eq!(n.get_int("iPriority"), Some(3));
        n.end(0.0);
        n.changing = true;
        n.begin();
        assert_eq!(n.get_int("iPriority"), Some(0));
    }
}
