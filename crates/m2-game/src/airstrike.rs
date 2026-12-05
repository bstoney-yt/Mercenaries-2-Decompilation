//! The engine's `Airstrike` library: what the support scripts call to
//! bring a strike in. Each strike's script (`MrxClusterBomb`,
//! `MrxCarpetBomb`, `MrxSatelliteGuidedBomb`, ...) flies its aircraft in
//! with `Flyby`, and when it is over the target (the callback) lets its
//! ordnance go with `SpawnOrdnance`, `SpawnTargettedOrdnance`,
//! `ConeSpawn` or `SpawnCarpetBombLine`; the ordnance's callback hears it
//! go off. The designator scripts hand her the designator with
//! `EquipDesignator`, and the support manager (the script of what she
//! throws: `"Smoke Grenade Projectile"`'s `ObjectScript` is
//! `MrxSupportManager`) asks `FindDesignatorOwner` whose call it was.
//!
//! Argument orders, read off the scripts' calls (the engine's own code
//! is not read):
//!
//! ```text
//! Flyby(vehicle, x1, z1, x2, z2, altitude, speed, callback, data) -> jet
//! SpawnOrdnance(template, x, y, z, vx, vy, vz, fuse, fuse value, owner,
//!               callback, data) -> ordnance
//! SpawnTargettedOrdnance(template, x, y, z, dx, dy, dz, target, fuse,
//!               fuse value, owner, callback, data) -> ordnance
//! ConeSpawn(template, x, y, z, dx, dy, dz, cone degrees, speed, count)
//! SpawnCarpetBombLine(x, y, z, heading, owner, template, count, spacing,
//!               vx, vy, vz) -> next x, next z
//! SpawnDirectedObject(effect, x, y, z, dx, dy, dz) -> object
//! EquipDesignator(owner, designation type) -> weapon
//! ```
//!
//! `SpawnTargettedOrdnance`'s `dx, dy, dz` is its launch: every caller
//! passes the unit way from the aircraft to the target (the cruise
//! missile, the smart bomb), or that times 80 (the laser-guided bomb and
//! the bunker buster), a speed then; it makes for `target`, the
//! designator's mark, where that stands.
//!
//! What is inferred rather than read: a flyby starts at its altitude (the
//! scripts give the start only as x and z); the daisy cutter puts a number
//! before its fuse where the others put it after (the first string is
//! taken as the fuse, and a number after it as its value). `ConeSpawn`
//! and `SpawnCarpetBombLine` are from the 360 code (see each).

use std::collections::HashMap;

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::api::{Command, Object, ScriptWorld};

/// What carpet bomb lines drop: the template the database has for it.
pub const CARPET_BOMB: &str = "Carpet Bomb Projectile";

/// When ordnance goes off, as the strike scripts say.
#[derive(Clone, Debug, PartialEq)]
pub enum Fuse {
    /// On hitting anything (`"impact"`, and any name not below).
    Impact,
    /// On coming this near to what is in its way, or (falling) when the
    /// point this far ahead is under the ground (`"obstructed"`, 30: the
    /// cluster bomb opens 30 m up).
    Obstructed(f32),
    /// After flying this far (`"distance"`: the fuel air bomb).
    Distance(f32),
    /// After this many seconds (`"time"`; inferred name: the code takes dt
    /// off the value, and no script passes it).
    Time(f32),
    /// On coming within this far of its target (`"proximity"`, targeted
    /// ordnance only); with its target lost, on impact.
    Proximity(f32),
}

impl Fuse {
    /// The fuse a name gives, by its first letter (from the 360 code,
    /// `Ordnance_Spawn` 0x82391B88 and `Ordnance_SpawnTargeted`
    /// 0x82391DA0): `d` distance, `t` time, `o` obstructed, `p` proximity
    /// (only for targeted ordnance), anything else impact. The value is -1
    /// when left out.
    fn of(name: Option<&str>, value: Option<f32>, targeted: bool) -> Self {
        let v = value.unwrap_or(-1.0);
        match name.and_then(|n| n.chars().next()) {
            Some('d') => Fuse::Distance(v),
            Some('t') => Fuse::Time(v),
            Some('o') => Fuse::Obstructed(v),
            Some('p') if targeted => Fuse::Proximity(v),
            _ => Fuse::Impact,
        }
    }
}

/// How ordnance sets off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Launch {
    /// At this velocity (m/s), as the script gave it, its speed replaced
    /// by the template's own when it has one (`Ordnance_Spawn`
    /// 0x82391B88: the template's `ControllerVelocity` speed, when above
    /// 0).
    Velocity([f32; 3]),
    /// At exactly this velocity: a cone's bomblet
    /// (`Ordnance_ConeSpawn` sets each one's speed itself).
    Exact([f32; 3]),
    /// At its template's speed along this unit direction.
    Along([f32; 3]),
}

/// What the game owes the strike scripts, and the designators out.
#[derive(Debug, Default)]
pub struct Strikes {
    /// Callbacks for aircraft reaching the end of their flyby, by the
    /// aircraft's guid.
    arrivals: Vec<(u32, Function, Option<Table>)>,
    /// Callbacks for ordnance going off, by its guid.
    bursts: Vec<(u32, Function, Option<Table>)>,
    /// Designators thrown: who threw each.
    pub designators: HashMap<u32, u32>,
    /// The designator weapon each owner holds.
    pub equipped: HashMap<u32, u32>,
    /// For cones of bomblets.
    seed: u32,
}

impl Strikes {
    /// A number in [0, 1).
    fn random(&mut self) -> f32 {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Takes the callbacks waiting on `guid`: its flyby's end, or its
    /// going off.
    pub(crate) fn take(&mut self, guid: u32, arrival: bool) -> Vec<(Function, Option<Table>)> {
        let list = if arrival {
            &mut self.arrivals
        } else {
            &mut self.bursts
        };
        let (done, keep) = std::mem::take(list)
            .into_iter()
            .partition(|(g, _, _)| *g == guid);
        *list = keep;
        done.into_iter().map(|(_, f, d)| (f, d)).collect()
    }
}

type Handler = fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>;

/// Puts the library's functions in `table` with `add`.
pub(crate) fn install(
    table: &Table,
    add: &dyn Fn(&Table, &str, Handler) -> mlua::Result<()>,
) -> mlua::Result<()> {
    add(table, "Flyby", flyby)?;
    add(table, "SpawnOrdnance", spawn_ordnance)?;
    add(table, "SpawnTargettedOrdnance", spawn_targetted)?;
    add(table, "ConeSpawn", cone_spawn)?;
    add(table, "SpawnCarpetBombLine", carpet_line)?;
    add(table, "SpawnDirectedObject", directed_object)?;
    add(table, "EquipDesignator", equip_designator)?;
    add(table, "FindDesignatorOwner", |w, _, a| {
        let owner = id(a.first()).and_then(|g| w.strikes.designators.get(&g).copied());
        values([guid_value(owner)])
    })?;
    add(table, "RemoveDesignator", |w, _, a| {
        if let Some(who) = id(a.first()) {
            w.strikes.equipped.remove(&who);
            w.commands.push(Command::RemoveDesignator { who });
        }
        values([])
    })?;
    // The designator weapon, given back its round when a strike is
    // refused (anti-air at the target).
    add(table, "RefillDesignator", |w, _, a| {
        if let Some(weapon) = id(a.first())
            && let Some(c) = w.inventory.carried.get_mut(&weapon)
        {
            c.reserve = c.reserve.max(1);
            let who = c.owner;
            if let Some(name) = w.objects.get(&c.template).map(|o| o.name.clone()) {
                w.commands.push(Command::Reserve {
                    who,
                    weapon: name,
                    rounds: 1,
                });
            }
        }
        values([])
    })?;
    Ok(())
}

/// The template a flyby of a name the database lacks flies instead.
///
/// From the 360 code: `Airstrike.Flyby` (0x823158D0) looks its first
/// argument's name hash up among the templates (0x82408B88) and hands the
/// result, none for a name the database lacks, to the flyby's spawn
/// (0x82392AE8), which with none looks up name hash 0x8307FF04 instead:
/// `b52_ghost` (from samples: the one template of that hash).
pub const FLYBY_FALLBACK: &str = "b52_ghost";

fn flyby(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(mut what) = template_name(w, a.first()) else {
        return values([Value::Nil]);
    };
    // A name no template has (the paradrop locations' "paradop"): the
    // program's fallback, where the database is known.
    if !w.template_names.is_empty() && !w.is_template(&what) {
        what = FLYBY_FALLBACK.to_owned();
    }
    let n = |i: usize| num(a.get(i)).unwrap_or(0.0);
    let altitude = n(5);
    let from = [n(1), altitude, n(2)];
    let to = [n(3), altitude, n(4)];
    let guid = w.spawn_guid();
    // The plane is an object of its template: its labels (its script
    // picks its radar icon by them) and its object script.
    let lower = what.to_ascii_lowercase();
    let mut plane = Object::new(&what, from);
    if let Some(l) = w.template_labels.get(&lower) {
        plane.label_hashes.clone_from(l);
    }
    w.insert(guid, plane);
    w.note_script(guid, &lower);
    w.commands.push(Command::Flyby {
        guid,
        what,
        from,
        to,
        // 200 m/s when left out (from the 360 code, 0x823158D0).
        speed: num(a.get(6)).unwrap_or(200.0),
    });
    if let Some(Value::Function(f)) = a.get(7) {
        let data = match a.get(8) {
            Some(Value::Table(t)) => Some(t.clone()),
            _ => None,
        };
        w.strikes.arrivals.push((guid, f.clone(), data));
    }
    values([guid_value(Some(guid))])
}

/// A strike call's callback and the data it is called with.
type Callback = (Function, Option<Table>);

/// Reads the arguments after where and how fast: the fuse (the first
/// string) and its value (a number after it), the owner (the first guid
/// after the fuse), the callback and its data.
fn after_launch(rest: &[Value], targeted: bool) -> (Fuse, Option<u32>, Option<Callback>) {
    let fuse_at = rest.iter().position(|v| matches!(v, Value::String(_)));
    let (name, value) = match fuse_at {
        Some(i) => (
            match &rest[i] {
                Value::String(s) => Some(s.to_string_lossy()),
                _ => None,
            },
            num(rest.get(i + 1)),
        ),
        None => (None, None),
    };
    let tail = &rest[fuse_at.map_or(0, |i| i + 1)..];
    let owner = tail
        .iter()
        .find(|v| matches!(v, Value::LightUserData(_)))
        .and_then(|v| id(Some(v)));
    let callback = tail.iter().position(|v| v.is_function()).map(|i| {
        let Value::Function(f) = &tail[i] else {
            unreachable!()
        };
        let data = match tail.get(i + 1) {
            Some(Value::Table(t)) => Some(t.clone()),
            _ => None,
        };
        (f.clone(), data)
    });
    (Fuse::of(name.as_deref(), value, targeted), owner, callback)
}

/// Makes a piece of ordnance and has the game fly it.
#[allow(clippy::too_many_arguments)]
fn launch(
    w: &mut ScriptWorld,
    what: String,
    at: [f32; 3],
    launch: Launch,
    fuse: Fuse,
    target: Option<(Option<u32>, [f32; 3])>,
    owner: Option<u32>,
    callback: Option<Callback>,
) -> u32 {
    let guid = w.spawn_guid();
    w.insert(guid, Object::new(&what, at));
    w.commands.push(Command::Ordnance {
        guid,
        what,
        at,
        launch,
        fuse,
        target,
        owner,
    });
    if let Some((f, data)) = callback {
        w.strikes.bursts.push((guid, f, data));
    }
    guid
}

fn spawn_ordnance(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(what) = template_name(w, a.first()) else {
        return values([Value::Nil]);
    };
    let (Some(at), Some(v)) = (point(a, 1), point(a, 4)) else {
        return values([Value::Nil]);
    };
    let (fuse, owner, callback) = after_launch(a.get(7..).unwrap_or_default(), false);
    let guid = launch(
        w,
        what,
        at,
        Launch::Velocity(v),
        fuse,
        None,
        owner,
        callback,
    );
    values([guid_value(Some(guid))])
}

fn spawn_targetted(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(what) = template_name(w, a.first()) else {
        return values([Value::Nil]);
    };
    let (Some(at), Some(dir)) = (point(a, 1), point(a, 4)) else {
        return values([Value::Nil]);
    };
    let target = id(a.get(7));
    // Where it makes for: the target object (the laser's mark) where it
    // stands, else straight on 200 m (invented).
    let aim = target
        .and_then(|t| w.objects.get(&t))
        .map(|o| o.position)
        .or_else(|| {
            unit(dir).map(|u| {
                [
                    at[0] + u[0] * 200.0,
                    at[1] + u[1] * 200.0,
                    at[2] + u[2] * 200.0,
                ]
            })
        })
        .unwrap_or(at);
    let (fuse, owner, callback) = after_launch(a.get(8..).unwrap_or_default(), true);
    let guid = launch(
        w,
        what,
        at,
        if dir.iter().map(|c| c * c).sum::<f32>() > 2.0 {
            Launch::Velocity(dir)
        } else {
            Launch::Along(unit(dir).unwrap_or([0.0, -1.0, 0.0]))
        },
        fuse,
        Some((target, aim)),
        owner,
        callback,
    );
    values([guid_value(Some(guid))])
}

/// `Airstrike.ConeSpawn` (from the 360 code, 0x82314FB0 and
/// `Ordnance_ConeSpawn` 0x823923B8): `count` bomblets about the direction,
/// evenly round it with jitter. For each, `r = 0.85 + random x 0.3`: it
/// turns `(i - 1 + r) x 2pi / count` round the direction, tilts `r x cone`
/// from it, starts 2 m out that way and flies it at `speed x r`. The call
/// gives the speed before the count. (The template's size, which the 360
/// starts a big one 1.1 times out at, isn't known here.)
fn cone_spawn(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(what) = template_name(w, a.first()) else {
        return values([]);
    };
    let (Some(at), Some(d)) = (point(a, 1), point(a, 4)) else {
        return values([]);
    };
    let Some(d) = unit(d) else {
        return values([]);
    };
    let cone = num(a.get(7)).unwrap_or(0.0).to_radians();
    let speed = num(a.get(8)).unwrap_or(0.0);
    let count = num(a.get(9)).unwrap_or(1.0).max(0.0) as u32;
    for (at, v) in cone_bomblets(&mut w.strikes, at, d, (cone, speed, count)) {
        launch(
            w,
            what.clone(),
            at,
            Launch::Exact(v),
            Fuse::Impact,
            None,
            None,
            None,
        );
    }
    values([])
}

/// The bomblets of a cone: each one's start and velocity.
fn cone_bomblets(
    strikes: &mut Strikes,
    at: [f32; 3],
    d: [f32; 3],
    (cone, speed, count): (f32, f32, u32),
) -> Vec<([f32; 3], [f32; 3])> {
    // Two directions square to `d` and each other.
    let side = unit(cross(d, [0.0, 1.0, 0.0])).unwrap_or([1.0, 0.0, 0.0]);
    let up = cross(side, d);
    (0..count)
        .map(|i| {
            let r = 0.85 + strikes.random() * 0.3;
            let turn = (i as f32 - 1.0 + r) * std::f32::consts::TAU / count as f32;
            let (sin, cos) = (r * cone).sin_cos();
            let (s, c) = turn.sin_cos();
            let way: [f32; 3] =
                std::array::from_fn(|k| d[k] * cos + (side[k] * c + up[k] * s) * sin);
            (
                std::array::from_fn(|k| at[k] + way[k] * 2.0),
                way.map(|x| x * speed * r),
            )
        })
        .collect()
}

/// `Airstrike.SpawnCarpetBombLine` (from the 360 code, 0x823150D0):
/// `(x, y, z, heading, owner, template, count, spacing, vx, vy, vz)`,
/// by default the carpet bomb, 16 of them, 3 m apart, falling at
/// (0, -70, 0). The line is centred on the point: bomb `i`, from
/// `-count / 2` to `count / 2 - 1`, is `i x spacing` along the heading's
/// side, jittered +-spacing/4 in x, +-spacing in z and up to a tenth of
/// the fall speed up; it falls at `vy x (0.75 + random x 0.5)`, on an
/// impact fuse. It answers x and z of the point `spacing` on along the
/// heading, where the scripts start the next line. Inferred: which way
/// the side points (the line is centred, so it moves it by half a spacing
/// at most).
fn carpet_line(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(at) = point(a, 0) else {
        return values([]);
    };
    // Degrees, as every angle the scripts pass (the 360 multiplies by
    // 0.01745, 0x820f8c74).
    let heading = num(a.get(3)).unwrap_or(0.0).to_radians();
    let owner = id(a.get(4));
    let what = match a.get(5) {
        Some(Value::Nil) | None => CARPET_BOMB.to_owned(),
        v => template_name(w, v).unwrap_or_else(|| CARPET_BOMB.to_owned()),
    };
    let count = num(a.get(6)).unwrap_or(16.0).max(0.0) as i32;
    let spacing = num(a.get(7)).unwrap_or(3.0);
    let v = point(a, 8).unwrap_or([0.0, -70.0, 0.0]);
    let (s, c) = heading.sin_cos();
    for (at, v) in carpet_bombs(&mut w.strikes, at, (s, c), (count, spacing, v)) {
        launch(
            w,
            what.clone(),
            at,
            Launch::Velocity(v),
            Fuse::Impact,
            None,
            owner,
            None,
        );
    }
    values([
        Value::Number(f64::from(at[0] + s * spacing)),
        Value::Number(f64::from(at[2] + c * spacing)),
    ])
}

/// A carpet line's bombs: each one's start and velocity.
fn carpet_bombs(
    strikes: &mut Strikes,
    at: [f32; 3],
    (s, c): (f32, f32),
    (count, spacing, v): (i32, f32, [f32; 3]),
) -> Vec<([f32; 3], [f32; 3])> {
    let mut rand = || strikes.random();
    (-count / 2..count - count / 2)
        .map(|i| {
            let k = i as f32 * spacing;
            let jx = (rand() * 2.0 - 1.0) * spacing * 0.25;
            let jz = (rand() * 2.0 - 1.0) * spacing;
            let jy = rand() * v[1].abs() * 0.1;
            let fall = 0.75 + rand() * 0.5;
            (
                [at[0] + c * k + jx, at[1] + jy, at[2] - s * k + jz],
                [v[0], v[1] * fall, v[2]],
            )
        })
        .collect()
}

fn directed_object(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(what) = template_name(w, a.first()) else {
        return values([Value::Nil]);
    };
    let (Some(at), Some(d)) = (point(a, 1), point(a, 4)) else {
        return values([Value::Nil]);
    };
    let guid = w.spawn_guid();
    w.insert(guid, Object::new(&what, at));
    w.commands.push(Command::DirectedEffect {
        guid,
        what,
        at,
        direction: unit(d).unwrap_or([0.0, 1.0, 0.0]),
    });
    values([guid_value(Some(guid))])
}

fn equip_designator(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let (Some(who), Some(Value::String(kind))) = (id(a.first()), a.get(1)) else {
        return values([Value::Nil]);
    };
    let kind = kind.to_string_lossy();
    let template = w.template(&kind);
    let at = w.objects.get(&who).map_or([0.0; 3], |o| o.position);
    let weapon = w.spawn_guid();
    w.insert(weapon, Object::new(&kind, at));
    w.inventory.carried.insert(
        weapon,
        crate::inventory::Carried {
            owner: who,
            template,
            reserve: 1,
        },
    );
    w.inventory.weapons.entry(who).or_default().push(weapon);
    w.strikes.equipped.insert(who, weapon);
    w.commands
        .push(Command::EquipDesignator { who, weapon, kind });
    values([guid_value(Some(weapon))])
}

/// A template named by name or by its guid (`Pg.GetGuidByName`'s).
fn template_name(w: &ScriptWorld, v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.to_string_lossy()),
        v => w.objects.get(&id(Some(v))?).map(|o| o.name.clone()),
    }
}

fn point(a: &[Value], from: usize) -> Option<[f32; 3]> {
    Some([
        num(a.get(from))?,
        num(a.get(from + 1))?,
        num(a.get(from + 2))?,
    ])
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: [f32; 3]) -> Option<[f32; 3]> {
    let l = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    (l > 1e-6).then(|| v.map(|x| x / l))
}

fn id(v: Option<&Value>) -> Option<u32> {
    crate::events::as_guid(v?)
}

fn num(v: Option<&Value>) -> Option<f32> {
    match v? {
        Value::Integer(i) => Some(*i as f32),
        Value::Number(n) => Some(*n as f32),
        _ => None,
    }
}

fn guid_value(g: Option<u32>) -> Value {
    g.map_or(Value::Nil, crate::events::guid_value)
}

fn values<I: IntoIterator<Item = Value>>(v: I) -> mlua::Result<MultiValue> {
    Ok(MultiValue::from_iter(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the scripts spawn or fly over is an object of its template:
    /// its object script is noted for the mission to run on it (and
    /// again as it is removed), and a flyby's plane has its template's
    /// labels, which its script picks its radar icon by.
    #[test]
    fn spawned_objects_get_their_templates_script() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let host = crate::script::ScriptHost::new().unwrap();
        let world: crate::api::Shared = Rc::new(RefCell::new(ScriptWorld::default()));
        crate::api::install(host.lua(), &world).unwrap();
        {
            let mut w = world.borrow_mut();
            w.template_scripts
                .insert("support vehicle (mig27)".into(), (0x1e47_a21c, None));
            w.template_scripts
                .insert("m1a2".into(), (0xc686_ae99, Some(7)));
            w.template_labels
                .insert("support vehicle (mig27)".into(), vec![0xabcd]);
        }
        host.lua()
            .load(
                r#"
                tank = Pg.Spawn("M1A2", 1, 2, 3, 0)
                crate_ = Pg.Spawn("Crate", 1, 2, 3, 0)
                jet = Airstrike.Flyby("Support Vehicle (Mig27)", 0, 0, 100, 100, 150, 80)
                "#,
            )
            .exec()
            .unwrap();
        let ids = |name: &str| {
            crate::events::as_guid(&host.lua().globals().get::<Value>(name).unwrap()).unwrap()
        };
        let (tank, jet) = (ids("tank"), ids("jet"));
        {
            let mut w = world.borrow_mut();
            assert_eq!(
                std::mem::take(&mut w.script_spawns),
                [(tank, 0xc686_ae99, Some(7)), (jet, 0x1e47_a21c, None)]
            );
            assert_eq!(w.objects[&jet].label_hashes, [0xabcd]);
            assert!(w.script_removals.is_empty());
        }
        host.lua()
            .load("Object.Remove(jet) Object.Remove(crate_)")
            .exec()
            .unwrap();
        let w = world.borrow();
        assert_eq!(w.script_removals, [(jet, 0x1e47_a21c)]);
        assert!(w.scripted.contains_key(&tank) && !w.scripted.contains_key(&jet));
    }

    /// A cone of 10 at 40 m/s, 30 degrees: each bomblet at 34..46 m/s,
    /// tilted 25.5..34.5 degrees, one per 36 degrees round, give or take a
    /// third (0x823923B8).
    #[test]
    fn a_cone_spreads_its_bomblets_evenly_round() {
        let mut strikes = Strikes::default();
        let d = [0.0, -1.0, 0.0];
        let b = cone_bomblets(&mut strikes, [0.0; 3], d, (30f32.to_radians(), 40.0, 10));
        assert_eq!(b.len(), 10);
        let mut turns = Vec::new();
        for (at, v) in &b {
            let speed = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((34.0..=46.0).contains(&speed), "{speed}");
            let tilt = (-v[1] / speed).acos().to_degrees();
            assert!((25.4..=34.6).contains(&tilt), "{tilt}");
            let out = at.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((out - 2.0).abs() < 1e-4);
            turns.push(v[2].atan2(v[0]).to_degrees().rem_euclid(360.0));
        }
        turns.sort_by(f32::total_cmp);
        for w in turns.windows(2) {
            assert!((w[1] - w[0] - 36.0).abs() <= 12.0 + 1e-3, "{turns:?}");
        }
    }

    /// The speed comes before the count.
    #[test]
    fn cone_spawn_reads_the_speed_then_the_count() {
        let lua = Lua::new();
        let mut w = ScriptWorld::default();
        let n = Value::Number;
        let a = [
            Value::String(lua.create_string("Cluster Bomblet").unwrap()),
            n(0.0),
            n(50.0),
            n(0.0),
            n(0.0),
            n(-1.0),
            n(0.0),
            n(15.0),
            n(20.0),
            n(6.0),
        ];
        cone_spawn(&mut w, &lua, &a).unwrap();
        assert_eq!(w.commands.len(), 6);
    }

    /// A line of 16 bombs 3 m apart is centred on its point, across the
    /// heading, each falling at 52.5..87.5 m/s (0x823150D0).
    #[test]
    fn a_carpet_line_is_centred_across_its_heading() {
        let mut strikes = Strikes::default();
        let b = carpet_bombs(
            &mut strikes,
            [0.0, 100.0, 0.0],
            (0.0, 1.0),
            (16, 3.0, [0.0, -70.0, 0.0]),
        );
        assert_eq!(b.len(), 16);
        let xs: Vec<f32> = b.iter().map(|(at, _)| at[0]).collect();
        assert!(xs[0] < -23.0 && xs[0] > -25.0, "{xs:?}");
        assert!(xs[15] > 20.0 && xs[15] < 22.0, "{xs:?}");
        for (at, v) in &b {
            assert!(at[2].abs() <= 3.0 && (100.0..=107.0).contains(&at[1]));
            assert!((52.5..=87.5).contains(&-v[1]));
        }
    }

    #[test]
    fn fuses_read_by_their_first_letter() {
        assert_eq!(Fuse::of(Some("impact"), Some(2.0), false), Fuse::Impact);
        assert_eq!(
            Fuse::of(Some("obstructed"), Some(30.0), false),
            Fuse::Obstructed(30.0)
        );
        assert_eq!(
            Fuse::of(Some("distance"), Some(12.0), false),
            Fuse::Distance(12.0)
        );
        assert_eq!(Fuse::of(Some("time"), None, false), Fuse::Time(-1.0));
        assert_eq!(Fuse::of(Some("proximity"), Some(5.0), false), Fuse::Impact);
        assert_eq!(
            Fuse::of(Some("proximity"), Some(5.0), true),
            Fuse::Proximity(5.0)
        );
        assert_eq!(Fuse::of(None, None, false), Fuse::Impact);
    }

    #[test]
    fn targetted_ordnance_launches_along_its_way_at_its_mark() {
        let lua = Lua::new();
        let mut w = ScriptWorld::default();
        w.insert(7, Object::new("laser mark", [10.0, 0.0, 300.0]));
        let a = [
            Value::String(lua.create_string("Bunker Buster Projectile").unwrap()),
            Value::Number(0.0),
            Value::Number(100.0),
            Value::Number(0.0),
            Value::Number(0.0),
            Value::Number(-24.0),
            Value::Number(76.3),
            crate::events::guid_value(7),
            Value::String(lua.create_string("impact").unwrap()),
        ];
        spawn_targetted(&mut w, &lua, &a).unwrap();
        let Some(Command::Ordnance { launch, target, .. }) = w.commands.last() else {
            panic!("no ordnance");
        };
        assert_eq!(*launch, Launch::Velocity([0.0, -24.0, 76.3]));
        assert_eq!(*target, Some((Some(7), [10.0, 0.0, 300.0])));
    }
}
