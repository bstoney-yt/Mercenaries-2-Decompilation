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
//! SpawnCarpetBombLine(x, y, z, heading, owner[, template, count,
//!               spacing, vx, vy, vz]) -> next x, next z
//! SpawnDirectedObject(effect, x, y, z, dx, dy, dz) -> object
//! EquipDesignator(owner, designation type[, callback, data, flag]) -> weapon
//! ```
//!
//! `SpawnTargettedOrdnance`'s `dx, dy, dz` is its launch: every caller
//! passes the unit way from the aircraft to the target (the cruise
//! missile, the smart bomb), or that times 80 (the laser-guided bomb and
//! the bunker buster), a speed then; it makes for `target`, the
//! designator's mark, where that stands.
//!
//! From the 360 code: a flyby starts at its altitude and its mark is at
//! the same one (`lua_Airstrike_Flyby` 0x823158D0).
//!
//! What is inferred rather than read: the daisy cutter puts a number
//! before its fuse where the others put it after (the first string is
//! taken as the fuse, and a number after it as its value); the carpet
//! line is read from the 360 code ([`carpet_line`]).

use std::collections::HashMap;

use mlua::{Function, Lua, MultiValue, Table, Value};

use crate::api::{Command, Object, ScriptWorld};

/// What carpet bomb lines drop: the template the database has for it.
pub const CARPET_BOMB: &str = "Carpet Bomb Projectile";

/// When ordnance goes off, as the strike scripts say: its kind and its
/// value ([`Fuse::of`] reads them; the game steps them as
/// `Ordnance_FuseStep` 0x82391678 does). Hitting anything sets it off
/// whatever its kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fuse {
    /// On hitting anything (`"impact"`).
    Impact,
    /// On coming this near to what is in its way (`"obstructed"`, 30: the
    /// cluster bomb opens 30 m up).
    Obstructed(f32),
    /// After flying this far (`"distance"`: the fuel air bomb).
    Distance(f32),
    /// After this many seconds (no shipped script asks for it).
    Time(f32),
    /// On coming this near to its target (no shipped script asks for it).
    Proximity(f32),
}

/// The value of a fuse the script gives none (0x82DE896C, read by
/// `lua_Airstrike_SpawnOrdnance` 0x82314B20 and its targeted twin).
const FUSE_VALUE: f32 = -1.0;

impl Fuse {
    /// The fuse a script's `name` and `value` mean; `targeted` for
    /// `SpawnTargettedOrdnance`.
    ///
    /// From the 360 code (0x82314B20, 0x82314D20): only the name's first
    /// letter counts, in either case: `d`, `t`, `o`, and `p` for targeted
    /// ordnance alone. Anything else goes off on impact.
    fn of(name: Option<&str>, value: Option<f32>, targeted: bool) -> Self {
        let value = value.unwrap_or(FUSE_VALUE);
        let first = name.and_then(|n| n.chars().next());
        match first.map(|c| c.to_ascii_lowercase()) {
            Some('d') => Fuse::Distance(value),
            Some('t') => Fuse::Time(value),
            Some('o') => Fuse::Obstructed(value),
            Some('p') if targeted => Fuse::Proximity(value),
            _ => Fuse::Impact,
        }
    }
}

/// How ordnance sets off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Launch {
    /// At this velocity (m/s), as the script gave it.
    Velocity([f32; 3]),
    /// At its template's speed along this unit direction.
    Along([f32; 3]),
    /// A cone's bomblet ([`cone_spawn`]): along this unit way at its
    /// template's projectile speed when it is a projectile, else at this
    /// velocity.
    Cone { way: [f32; 3], velocity: [f32; 3] },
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
    /// The callback each owner's laser designator runs at its lock, and
    /// its data (`EquipDesignator`'s third and fourth arguments: the laser
    /// item's `LaserFinished` and `{ self }`).
    pub(crate) lasers: HashMap<u32, (Function, Option<Table>)>,
    /// Each owner's laser target object, while one is out.
    pub laser_targets: HashMap<u32, u32>,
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

/// How fast a flyby goes when its script gives no speed, m/s.
///
/// From the 360 code: `lua_Airstrike_Flyby` 0x823158D0 (0x820B7FB4). Every
/// shipped script gives one.
const FLYBY_SPEED: f32 = 200.0;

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
        plane = plane.with_label_hashes(l.iter().copied());
    }
    w.insert(guid, plane);
    w.note_script(guid, &lower);
    w.commands.push(Command::Flyby {
        guid,
        what,
        from,
        to,
        speed: num(a.get(6)).unwrap_or(FLYBY_SPEED),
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
/// after the fuse), the callback and its data. `targeted` as
/// [`Fuse::of`] takes it.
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
        .map(|o| *o.position)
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

/// How far out along its way a bomblet starts, metres (0x820C77A4; the
/// 360 takes 1.1 x its template's size instead when it has one, which the
/// port does not read).
const CONE_OUT: f32 = 2.0;

/// `Airstrike.ConeSpawn` (0x82314FB0 into `Ordnance_ConeSpawn`
/// 0x823923B8). From the 360 code: it reads the template, the place, the
/// way, the cone in degrees, the speed (a number) and then the count (a
/// whole number). Each bomblet `i` of `count` draws r = 0.85 + random x
/// 0.3; its way is tilted r x cone off the given way and turned about it
/// by (i - 1 + r) x 2 pi / count (so they go round evenly, each jittered
/// within its share), about a frame built with up along +y; it starts
/// [`CONE_OUT`] out along that way. A template that is no projectile is
/// spawned as an object flagged 0x40 and set going at its way x
/// [`CONE_OUT`] x speed x r; a projectile is launched by the projectile
/// code ([`Launch::Cone`]). Inferred: that the projectile code sends it
/// at its template's own speed (the cone's speed goes into a field of
/// the spawn's launch record whose use is not traced).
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
    for (r, way) in cone_ways(d, cone, count, || w.strikes.random()) {
        let from: [f32; 3] = std::array::from_fn(|i| at[i] + way[i] * CONE_OUT);
        launch(
            w,
            what.clone(),
            from,
            Launch::Cone {
                way,
                velocity: way.map(|x| x * CONE_OUT * speed * r),
            },
            Fuse::Impact,
            None,
            None,
            None,
        );
    }
    values([])
}

/// A carpet line's defaults (0x823150D0): 16 bombs (0x10), 3 m apart
/// (0x820C7A20), falling at (0, -70, 0) (0x820F9930).
const CARPET_COUNT: u32 = 16;
const CARPET_SPACING: f32 = 3.0;
const CARPET_VELOCITY: [f32; 3] = [0.0, -70.0, 0.0];

/// `Airstrike.SpawnCarpetBombLine` (0x823150D0). From the 360 code: it
/// reads the place, the heading (degrees), the owner, the template (the
/// carpet bomb by default), the count, the spacing and the velocity, the
/// last three defaulting to [`CARPET_COUNT`], [`CARPET_SPACING`] and
/// [`CARPET_VELOCITY`]. For i from -count/2, count times
/// ([`carpet_bombs`]):
///
/// - the bomb's place is (i x spacing, 0, 0) turned by the heading about
///   +y (so across the heading), then moved by (r1 - 0.5) x spacing x 0.5
///   in x, r2 x the last fall speed x 0.1 in height (the velocity's y for
///   the first bomb, each bomb's own after), and (r3 - 0.5) x spacing x 2
///   in z, in world axes;
/// - its velocity is the velocity with its y x (0.75 + r4 x 0.5);
/// - it goes as ordnance (`Ordnance_Spawn` 0x82391B88, fuse value -1).
///
/// It answers x and z of the place moved `spacing` along the heading,
/// where the scripts start their next line.
/// Each bomblet's r and unit way for a cone of half angle `cone` about
/// unit `d` ([`cone_spawn`]).
fn cone_ways(
    d: [f32; 3],
    cone: f32,
    count: u32,
    mut random: impl FnMut() -> f32,
) -> Vec<(f32, [f32; 3])> {
    // Two directions square to `d` and each other, up along +y.
    let side = unit(cross(d, [0.0, 1.0, 0.0])).unwrap_or([1.0, 0.0, 0.0]);
    let up = cross(side, d);
    let share = std::f32::consts::TAU / count.max(1) as f32;
    (0..count)
        .map(|i| {
            let r = 0.85 + random() * 0.3;
            let turn = (i as f32 - 1.0) * share + r * share;
            let (sin, cos) = (r * cone).sin_cos();
            let (s, c) = turn.sin_cos();
            let way = std::array::from_fn(|k| d[k] * cos + (side[k] * c + up[k] * s) * sin);
            (r, way)
        })
        .collect()
}

fn carpet_line(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(at) = point(a, 0) else {
        return values([]);
    };
    // Degrees, as every angle the scripts pass (the 360 multiplies by
    // 0.01745, 0x820f8c74).
    let heading = num(a.get(3)).unwrap_or(0.0).to_radians();
    let owner = id(a.get(4));
    let what = template_name(w, a.get(5)).unwrap_or_else(|| CARPET_BOMB.to_owned());
    let count = num(a.get(6)).map_or(CARPET_COUNT, |n| n.max(0.0) as u32);
    let spacing = num(a.get(7)).unwrap_or(CARPET_SPACING);
    let velocity = point(a, 8).unwrap_or(CARPET_VELOCITY);
    for (place, v) in carpet_bombs(at, heading, count, spacing, velocity, || w.strikes.random()) {
        launch(
            w,
            what.clone(),
            place,
            Launch::Velocity(v),
            Fuse::Impact,
            None,
            owner,
            None,
        );
    }
    let (s, c) = heading.sin_cos();
    values([
        Value::Number(f64::from(at[0] + s * spacing)),
        Value::Number(f64::from(at[2] + c * spacing)),
    ])
}

/// A carpet line's bombs: each one's place and velocity
/// ([`carpet_line`]).
fn carpet_bombs(
    at: [f32; 3],
    heading: f32,
    count: u32,
    spacing: f32,
    velocity: [f32; 3],
    mut random: impl FnMut() -> f32,
) -> Vec<([f32; 3], [f32; 3])> {
    let (s, c) = heading.sin_cos();
    let mut fall = velocity[1];
    let first = -((count / 2) as i32);
    (0..count as i32)
        .map(|k| {
            let i = (first + k) as f32 * spacing;
            // Turned about +y: (x, 0, 0) goes to (x cos, 0, -x sin).
            let (x, z) = (i * c, -i * s);
            let dz = (random() - 0.5) * spacing * 2.0;
            let dy = random() * fall * 0.1;
            let dx = (random() - 0.5) * spacing * 0.5;
            fall = (random() * 0.5 + 0.75) * velocity[1];
            (
                [at[0] + x + dx, at[1] + dy, at[2] + z + dz],
                [velocity[0], fall, velocity[2]],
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
    let at = w.objects.get(&who).map_or([0.0; 3], |o| *o.position);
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
    // The laser's callback for its lock (stored by the 360 at 0x83656850).
    if let Some(Value::Function(f)) = a.get(2) {
        let data = match a.get(3) {
            Some(Value::Table(t)) => Some(t.clone()),
            _ => None,
        };
        w.strikes.lasers.insert(who, (f.clone(), data));
    }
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

    /// 0x823150D0: the default line is 16 bombs across the heading,
    /// centred on the place: the first 24 m to one side, the last 21 m
    /// to the other, each within its jitter, falling at 52.5..87.5 m/s.
    #[test]
    fn a_carpet_line_is_centred_across_its_heading() {
        let mut seed = 0u32;
        let random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        // Heading 0 (along +z): the line runs along x.
        let bombs = carpet_bombs(
            [100.0, 50.0, 200.0],
            0.0,
            CARPET_COUNT,
            CARPET_SPACING,
            CARPET_VELOCITY,
            random,
        );
        assert_eq!(bombs.len(), 16);
        for (k, (at, v)) in bombs.iter().enumerate() {
            let along = (k as f32 - 8.0) * 3.0;
            assert!((at[0] - 100.0 - along).abs() <= 0.75, "{k}: {at:?}");
            assert!((at[2] - 200.0).abs() <= 3.0, "{k}: {at:?}");
            assert!(at[1] <= 50.0 && at[1] >= 50.0 - 8.75, "{k}: {at:?}");
            assert!((-87.5..=-52.5).contains(&v[1]) && v[0] == 0.0 && v[2] == 0.0);
        }
        assert!((bombs[0].0[0] - 76.0).abs() <= 0.75);
        assert!((bombs[15].0[0] - 121.0).abs() <= 0.75);
        // Heading 90 (along +x): the line runs along -z..+z.
        let turned = carpet_bombs(
            [0.0; 3],
            90f32.to_radians(),
            2,
            10.0,
            CARPET_VELOCITY,
            || 0.5,
        );
        assert!((turned[0].0[2] - 10.0).abs() < 1e-4 && turned[0].0[0].abs() < 1e-4);
        assert!(turned[1].0[2].abs() < 1e-4);
    }

    /// 0x823923B8: a cone of 10 at speed 40 and 30 degrees is 10
    /// bomblets (speed then count, not count then speed), each tilted
    /// 25.5 to 34.5 degrees and going round evenly, one to each 36
    /// degrees within its share; set going at 2 x 40 x r.
    #[test]
    fn a_cone_spawns_its_count_evenly_round() {
        use std::cell::RefCell;
        use std::rc::Rc;
        let host = crate::script::ScriptHost::new().unwrap();
        let world: crate::api::Shared = Rc::new(RefCell::new(ScriptWorld::default()));
        crate::api::install(host.lua(), &world).unwrap();
        host.lua()
            .load(r#"Airstrike.ConeSpawn("Cluster Bomblet", 0, 100, 0, 0, -1, 0, 30, 40, 10)"#)
            .exec()
            .unwrap();
        let w = world.borrow();
        let shells: Vec<_> = w
            .commands
            .iter()
            .filter_map(|c| match c {
                Command::Ordnance { at, launch, .. } => Some((*at, *launch)),
                _ => None,
            })
            .collect();
        assert_eq!(shells.len(), 10);
        let mut turns = Vec::new();
        for (at, launch) in shells {
            let Launch::Cone { way, velocity } = launch else {
                panic!("{launch:?}");
            };
            let tilt = (-way[1]).acos().to_degrees();
            assert!((25.5..=34.5).contains(&tilt), "{tilt}");
            let v = velocity.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!(
                (2.0 * 40.0 * 0.85 - 1e-3..=2.0 * 40.0 * 1.15 + 1e-3).contains(&v),
                "{v}"
            );
            // 2 m out along its way.
            assert!((at[1] - (100.0 + 2.0 * way[1])).abs() < 1e-4);
            turns.push(way[2].atan2(way[0]).to_degrees().rem_euclid(360.0));
        }
        // One in each 36 degrees of the turn (the shares start at -36 +
        // 0.85 x 36 off the side axis).
        let mut shares: Vec<i32> = turns
            .iter()
            .map(|t| ((t - (-36.0 + 0.85 * 36.0)).rem_euclid(360.0) / 36.0).floor() as i32)
            .collect();
        shares.sort_unstable();
        shares.dedup();
        assert_eq!(shares.len(), 10, "{turns:?}");
    }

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
            assert_eq!(w.objects[&jet].label_hashes(), [0xabcd]);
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

    #[test]
    fn fuses_read_as_the_scripts_write_them() {
        let of = |name, value| Fuse::of(Some(name), value, false);
        assert_eq!(of("impact", Some(2.0)), Fuse::Impact);
        assert_eq!(of("obstructed", Some(30.0)), Fuse::Obstructed(30.0));
        assert_eq!(of("distance", Some(12.0)), Fuse::Distance(12.0));
        assert_eq!(Fuse::of(None, None, false), Fuse::Impact);
    }

    /// 0x82314B20 and 0x82314D20: the first letter alone, -1 for no value,
    /// and proximity only with a target.
    #[test]
    fn a_fuse_is_its_names_first_letter() {
        let of = |name, targeted| Fuse::of(Some(name), Some(8.0), targeted);
        assert_eq!(of("time", false), Fuse::Time(8.0));
        assert_eq!(of("Timer", true), Fuse::Time(8.0));
        assert_eq!(of("proximity", true), Fuse::Proximity(8.0));
        assert_eq!(of("proximity", false), Fuse::Impact);
        assert_eq!(of("whatever", true), Fuse::Impact);
        assert_eq!(Fuse::of(Some("time"), None, false), Fuse::Time(-1.0));
    }

    /// The two spawners hand their fuse on: `proximity` counts only on the
    /// one that takes a target.
    #[test]
    fn only_targetted_ordnance_takes_a_proximity_fuse() {
        let lua = Lua::new();
        let mut w = ScriptWorld::default();
        w.insert(7, Object::new("truck", [0.0; 3]));
        let s = |t: &str| Value::String(lua.create_string(t).unwrap());
        let n = Value::Number;
        let bomb = [s("Bomb"), n(0.0), n(90.0), n(0.0), n(0.0), n(-1.0), n(0.0)];
        let fuse = [s("proximity"), n(8.0)];
        let mut a = bomb.to_vec();
        a.extend(fuse.clone());
        spawn_ordnance(&mut w, &lua, &a).unwrap();
        let mut a = bomb.to_vec();
        a.push(guid_value(Some(7)));
        a.extend(fuse);
        spawn_targetted(&mut w, &lua, &a).unwrap();
        let fuses: Vec<Fuse> = w
            .commands
            .iter()
            .filter_map(|c| match c {
                Command::Ordnance { fuse, .. } => Some(*fuse),
                _ => None,
            })
            .collect();
        assert_eq!(fuses, [Fuse::Impact, Fuse::Proximity(8.0)]);
    }

    /// 0x823158D0: 200 m/s unless the script says.
    #[test]
    fn a_flyby_given_no_speed_flies_at_200() {
        let lua = Lua::new();
        let mut w = ScriptWorld::default();
        let mut a = vec![Value::String(lua.create_string("Jet").unwrap())];
        a.extend([0.0, 0.0, 100.0, 100.0, 150.0].map(Value::Number));
        flyby(&mut w, &lua, &a).unwrap();
        a.push(Value::Number(45.0));
        flyby(&mut w, &lua, &a).unwrap();
        let speeds: Vec<f32> = w
            .commands
            .iter()
            .filter_map(|c| match c {
                Command::Flyby { speed, .. } => Some(*speed),
                _ => None,
            })
            .collect();
        assert_eq!(speeds, [200.0, 45.0]);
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
