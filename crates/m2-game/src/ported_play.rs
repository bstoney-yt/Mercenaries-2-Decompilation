//! Natives the scripts call in play that were stubs: `Ai.GetState`,
//! `Ai.DefaultGoal`, `Human.Scrub` and `Pg.ResetSingletonDone`. Each
//! function names its 360 address; what each does in the engine is
//! described in `docs/fidelity/lua-natives.md`.

use mlua::{Lua, MultiValue, Table, Value};

use crate::api::ScriptWorld;

type Handler = fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>;

/// The states an AI's mind holds, by name hash, each a bit of its flag
/// word (+0xC). From the 360 code: the mind's state setter (0x822D7800,
/// slot +0xC of vtable 0x820D31C4) knows these 15 and answers false for
/// any other name. The names of 12 were found by hashing; they are the
/// `AiBehavior` fields' names, with `Vip` and `NoCover`. Three are not
/// known (0xBCBDA7AF, 0xE944802F and 0x41C67E5E).
pub const MIND_STATES: [u32; 15] = [
    0xbcbd_a7af, // bit 0x1, name not known
    0xbf58_84fa, // Pacifist, 0x2
    0x9ec0_6b6e, // Vip, 0x4
    0x66fd_b15e, // NoCrouch, 0x8
    0x236d_1336, // NoProne, 0x10
    0x26eb_8797, // NoAlarm, 0x20
    0xe944_802f, // bit 0x40, name not known
    0x1bd4_fd36, // NoCapture, 0x80
    0x41c6_7e5e, // bit 0x100, name not known
    0x6a96_b9b9, // NoCover, 0x200
    0x742b_02b4, // NoVehicle, 0x400
    0x6b6b_8daa, // NoTurret, 0x800
    0xc51b_fdf9, // NoGrenades, 0x1000
    0x57f9_2df7, // NoFollow, 0x2000
    0x528a_268c, // NoExitVehicle, 0x4000
];

/// Whether `state` is one the mind holds ([`MIND_STATES`]).
pub fn is_mind_state(state: &str) -> bool {
    MIND_STATES.contains(&m2_assets::name_hash(state))
}

/// A goal's `Priority` as the 360 reads it (0x8230CC50): a number, or
/// one of three names (`loPri` 0.25, `medPri` 3, `hiPri` 14); -1 when
/// absent or anything else.
pub fn goal_priority(v: &Value) -> f32 {
    match v {
        Value::Integer(i) => *i as f32,
        Value::Number(n) => *n as f32,
        Value::String(s) => match m2_assets::name_hash(&s.to_string_lossy()) {
            0x0f4e_2651 => 0.25,
            0x6b2b_b854 => 3.0,
            0x719e_3347 => 14.0,
            _ => -1.0,
        },
        _ => -1.0,
    }
}

/// A default goal's priority when the table gives none or a negative
/// one (0x820F9698).
pub const DEFAULT_GOAL_PRIORITY: f32 = 4.5;
/// What a default goal's priority is scaled by (0x820D3254).
pub const DEFAULT_GOAL_SCALE: f32 = 0.9;

/// A person's default goal (`Ai.DefaultGoal`): the idle goal its mind
/// falls back to (mind +0x720), where it rests and at what priority.
#[derive(Clone, Debug, PartialEq)]
pub struct DefaultGoal {
    pub location: Option<[f32; 3]>,
    pub target: Option<u32>,
    pub priority: f32,
}

pub(crate) fn install(
    lua: &Lua,
    lib: &dyn Fn(&str) -> mlua::Result<Table>,
    add: &dyn Fn(&Table, &str, Handler) -> mlua::Result<()>,
) -> mlua::Result<()> {
    let ai = lib("Ai")?;
    add(&ai, "GetState", get_state)?;
    add(&ai, "DefaultGoal", default_goal)?;
    add(&lib("Human")?, "Scrub", scrub)?;
    add(&lib("Pg")?, "ResetSingletonDone", reset_singleton_done)?;
    let graphics = lib("Graphics")?;
    add(&graphics, "GetShadowBaseDistance", get_shadow_base_distance)?;
    // `Graphics.Monochrome`: a plain table (the library's stubs would
    // answer its members with functions).
    if !matches!(graphics.raw_get::<Value>("Monochrome")?, Value::Table(ref t) if t.metatable().is_none())
    {
        graphics.raw_set("Monochrome", lua.create_table()?)?;
    }
    add(
        &graphics.raw_get::<Table>("Monochrome")?,
        "SetGradient",
        set_gradient,
    )?;
    Ok(())
}

/// The AI a goal table names (`AIGuid`), if it is a live object.
fn ai_of(w: &ScriptWorld, t: &Table) -> Option<u32> {
    let g = crate::events::as_guid(&t.raw_get::<Value>("AIGuid").ok()?)?;
    w.objects.get(&g).is_some_and(|o| o.alive).then_some(g)
}

/// `Ai.GetState{ AIGuid, State }` (0x82311608): whether the AI's mind
/// holds state `State` (`"NoCapture"`: an outpost's rushers skip those
/// who can't be captured). From the 360 code: false without an AI, a
/// state name, or for a name the mind doesn't hold ([`MIND_STATES`]);
/// else the mind's bit (its getter, slot +0x10 of 0x820D31C4).
///
/// What the scripts set with `Ai.SetState` is answered first; else the
/// person's template's `AiBehavior` switch. Inferred: the mind's bits
/// start as the template's `AiBehavior` (the same names); `Vip`,
/// `NoCover` and the three unnamed states start off.
fn get_state(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let no = || Ok(MultiValue::from_vec(vec![Value::Boolean(false)]));
    let Some(Value::Table(t)) = a.first() else {
        return no();
    };
    let (Some(guid), Some(state)) = (ai_of(w, t), t.raw_get::<Option<String>>("State")?) else {
        return no();
    };
    if !is_mind_state(&state) {
        return no();
    }
    let key = (guid, state.to_ascii_lowercase());
    let on = w.ai_states.get(&key).copied().unwrap_or_else(|| {
        let name = w
            .placed_as
            .get(&guid)
            .cloned()
            .or_else(|| w.objects.get(&guid).map(|o| o.name.clone()))
            .unwrap_or_default();
        w.template_ai_flags
            .get(&name.to_ascii_lowercase())
            .and_then(|f| f.get(&state))
            .unwrap_or(false)
    });
    Ok(MultiValue::from_vec(vec![Value::Boolean(on)]))
}

/// `Ai.DefaultGoal{ AIGuid, Goal = "idle", Location or Target, Priority }`
/// (0x82310190): the goal the AI's mind falls back to (`MrxAi`'s
/// `DefaultGoal`, set when the person wakes from hibernation). From the
/// 360 code: the table is read by the goal builder (0x8230F920), and only
/// an `idle` goal (kind 0x11) is taken; its priority is `Priority`
/// ([`goal_priority`]), [`DEFAULT_GOAL_PRIORITY`] when negative, times
/// [`DEFAULT_GOAL_SCALE`]; it replaces the mind's default goal (+0x720).
/// Returns nothing.
fn default_goal(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    let Some(Value::Table(t)) = a.first() else {
        return Ok(MultiValue::new());
    };
    let Some(guid) = ai_of(w, t) else {
        return Ok(MultiValue::new());
    };
    let goal = t.raw_get::<Option<String>>("Goal")?.unwrap_or_default();
    if !goal.eq_ignore_ascii_case("idle") {
        return Ok(MultiValue::new());
    }
    let location = match t.raw_get::<Value>("Location")? {
        Value::Table(l) => {
            let c = |i| match l.raw_get::<Value>(i) {
                Ok(Value::Integer(n)) => Some(n as f32),
                Ok(Value::Number(n)) => Some(n as f32),
                _ => None,
            };
            match (c(1), c(2), c(3)) {
                (Some(x), Some(y), Some(z)) => Some([x, y, z]),
                _ => None,
            }
        }
        _ => None,
    };
    let target = crate::events::as_guid(&t.raw_get::<Value>("Target")?);
    let mut priority = goal_priority(&t.raw_get::<Value>("Priority")?);
    if priority < 0.0 {
        priority = DEFAULT_GOAL_PRIORITY;
    }
    w.misc.default_goals.insert(
        guid,
        DefaultGoal {
            location,
            target,
            priority: priority * DEFAULT_GOAL_SCALE,
        },
    );
    Ok(MultiValue::new())
}

/// `Human.Scrub(character)` (0x823258F8): before a cinematic,
/// `MrxBriefing` scrubs each player's character. From the 360 code: every
/// object linked to the character (link table 0x83656008) that is
/// `Sticky` (store 0x83655460: stuck C4 and designators), other than
/// what it holds, goes on the removal queue (0x8357F9B8). The person is
/// kept here for the game to clear what is stuck to them. Returns
/// nothing.
fn scrub(w: &mut ScriptWorld, _: &Lua, a: &[Value]) -> mlua::Result<MultiValue> {
    if let Some(g) = a.first().and_then(crate::events::as_guid)
        && w.objects.contains_key(&g)
    {
        w.misc.scrubbed.push(g);
    }
    Ok(MultiValue::new())
}

/// `Pg.ResetSingletonDone()` (0x82335B80): sets two flags of the game's
/// flow (0x83133EE8, 0x83133EE9). From the 360 code: the flow's update
/// (0x82210480), in its playing state (4), leaves play when the first is
/// set (to state 5), and clears it again on the way out. `vz`'s quit to
/// the front end calls it after resetting the player. Returns nothing.
fn reset_singleton_done(w: &mut ScriptWorld, _: &Lua, _: &[Value]) -> mlua::Result<MultiValue> {
    w.misc.singleton_done = true;
    Ok(MultiValue::new())
}

/// The renderer's shadow base distance before any script sets one,
/// metres. From the 360 code: set to 10 when the renderer starts
/// (0x8256D1B0, constant 0x820BAEEC).
pub const SHADOW_BASE_DISTANCE: f32 = 10.0;

/// `Graphics.GetShadowBaseDistance()` (0x823180A0): the renderer's shadow
/// base distance (settings +0x2BC0), which `SetShadowBaseDistance`
/// writes. `MrxBriefing` keeps it, sets 2 for a cinematic, and puts it
/// back after.
fn get_shadow_base_distance(w: &mut ScriptWorld, _: &Lua, _: &[Value]) -> mlua::Result<MultiValue> {
    let d = w.misc.shadow_base_distance.unwrap_or(SHADOW_BASE_DISTANCE);
    Ok(MultiValue::from_vec(vec![Value::Number(f64::from(d))]))
}

/// `Graphics.Monochrome.SetGradient(a, b, colour, colour)` (0x8231A1E0):
/// sets the monochrome post pass's gradient (0x821F6D60). Its only
/// caller is `MrxBootstrap`'s default light for a level other than `vz`,
/// never run in the shipped game; it keeps nothing here.
fn set_gradient(_: &mut ScriptWorld, _: &Lua, _: &[Value]) -> mlua::Result<MultiValue> {
    Ok(MultiValue::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Object, Shared, install};
    use crate::script::ScriptHost;

    #[test]
    fn mind_state_names_hash_to_the_360s() {
        for name in [
            "Pacifist",
            "Vip",
            "NoCrouch",
            "NoProne",
            "NoAlarm",
            "NoCapture",
            "NoCover",
            "NoVehicle",
            "NoTurret",
            "NoGrenades",
            "NoFollow",
            "NoExitVehicle",
        ] {
            assert!(is_mind_state(name), "{name}");
        }
        assert!(!is_mind_state("Bogus"));
        assert_eq!(goal_priority(&Value::Number(2.0)), 2.0);
        let lua = Lua::new();
        let s = |t: &str| Value::String(lua.create_string(t).unwrap());
        assert_eq!(goal_priority(&s("loPri")), 0.25);
        assert_eq!(goal_priority(&s("medPri")), 3.0);
        assert_eq!(goal_priority(&s("hiPri")), 14.0);
        assert_eq!(goal_priority(&s("high")), -1.0);
        assert_eq!(goal_priority(&Value::Nil), -1.0);
    }

    #[test]
    fn play_natives_answer_as_the_360() {
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        {
            let mut w = world.borrow_mut();
            w.insert(1, Object::new("Mattias", [0.0; 3]));
            w.player = Some(1);
            w.insert(50, Object::new("VZ Soldier", [1.0, 0.0, 0.0]));
            w.insert(51, Object::new("Chinese Soldier", [2.0, 0.0, 0.0]));
            let flags = m2_engine::ai::AiFlags {
                no_capture: true,
                ..Default::default()
            };
            w.template_ai_flags.insert("chinese soldier".into(), flags);
        }
        install(host.lua(), &world).unwrap();
        let lua = host.lua();
        let got = |code: &str| -> Value { lua.load(format!("return {code}")).eval().unwrap() };
        let n = |code: &str| -> usize {
            lua.load(format!("return select('#', {code})"))
                .eval()
                .unwrap()
        };
        let state = |g: u32, s: &str| got(&format!("Ai.GetState{{ AIGuid = {g}, State = '{s}' }}"));
        // The template's switch, then what the scripts set.
        assert_eq!(state(51, "NoCapture"), Value::Boolean(true));
        assert_eq!(state(50, "NoCapture"), Value::Boolean(false));
        got("Ai.SetState{ AIGuid = 50, State = 'NoCapture' }");
        assert_eq!(state(50, "NoCapture"), Value::Boolean(true));
        got("Ai.SetState{ AIGuid = 51, State = 'NoCapture', Value = false }");
        assert_eq!(state(51, "NoCapture"), Value::Boolean(false));
        // No AI, no state, or a state the mind doesn't hold: false.
        assert_eq!(state(99, "NoCapture"), Value::Boolean(false));
        assert_eq!(state(50, "Bogus"), Value::Boolean(false));
        assert_eq!(got("Ai.GetState{ AIGuid = 50 }"), Value::Boolean(false));
        assert_eq!(got("Ai.GetState()"), Value::Boolean(false));

        // Default goal: idle only; priority defaulted, then x 0.9.
        assert_eq!(
            n("Ai.DefaultGoal{ AIGuid = 50, Goal = 'idle', Location = { 1, 2, 3 } }"),
            0
        );
        let goal = world.borrow().misc.default_goals.get(&50).cloned().unwrap();
        assert_eq!(goal.location, Some([1.0, 2.0, 3.0]));
        assert!((goal.priority - 4.05).abs() < 1e-5);
        got("Ai.DefaultGoal{ AIGuid = 50, Goal = 'Idle', Target = 51, Priority = 'hiPri' }");
        let goal = world.borrow().misc.default_goals.get(&50).cloned().unwrap();
        assert_eq!(goal.target, Some(51));
        assert!((goal.priority - 12.6).abs() < 1e-5);
        got("Ai.DefaultGoal{ AIGuid = 51, Goal = 'moveto', Location = { 1, 2, 3 } }");
        got("Ai.DefaultGoal{ AIGuid = 99, Goal = 'idle' }");
        assert_eq!(world.borrow().misc.default_goals.len(), 1);

        // Scrub and the flow's flag.
        assert_eq!(n("Human.Scrub(1)"), 0);
        got("Human.Scrub(98)");
        assert_eq!(world.borrow().misc.scrubbed, vec![1]);
        assert!(!world.borrow().misc.singleton_done);
        assert_eq!(n("Pg.ResetSingletonDone()"), 0);
        assert!(world.borrow().misc.singleton_done);

        // The shadow base distance: 10 until set, then what was set.
        assert_eq!(got("Graphics.GetShadowBaseDistance()"), Value::Number(10.0));
        got("Graphics.SetShadowBaseDistance(2)");
        assert_eq!(got("Graphics.GetShadowBaseDistance()"), Value::Number(2.0));
        assert_eq!(n("Graphics.Monochrome.SetGradient(0, 1, {}, {})"), 0);
    }
}
