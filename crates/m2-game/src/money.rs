//! The player's cash, fuel and fuel capacity: `Player.GetCash`,
//! `SetCash`, `AddCash`, `GetFuel`, `SetFuel`, `AddFuel`,
//! `GetFuelCapacity` and `SetFuelCapacity`.
//!
//! **From the 360 code** (`docs/fidelity/economy.md`, "Cash and fuel"):
//! all three are 32-bit whole numbers in the profile record (pointer
//! 0x83134474), cash at +0x2C, fuel at +0x30, the capacity at +0x2CC.
//! - An amount is read as a whole number (`ScriptArg_Int` 0x82308320): a
//!   number, or a string that reads as one, held as a 32-bit float and cut
//!   toward zero (`fctiwz`). Without one nothing changes and the answer is
//!   nil; otherwise the calls that write answer nothing.
//! - `SetCash` (0x8233F5C0) and `SetFuel` (0x8233F760) take a second
//!   argument: the boolean true, and nothing else, keeps the old value
//!   (`ScriptArg_Bool` 0x82308230). No shipped script passes it.
//! - `AddCash` (0x8233F668): taking more than she has leaves none.
//!   `AddFuel` (0x8233F828) adds, with no limit either way: the limits are
//!   the scripts' (`MrxPmc.AddFuelQty`).
//! - The answers of `GetCash` (0x8233F588), `GetFuel` (0x8233F728) and
//!   `GetFuelCapacity` (0x8233F8D0) are the scripts' numbers, 32-bit
//!   floats, so past 16,777,216 the nearest one (`ScriptRet_PushInt`
//!   0x82206E50, `lua_pushnumber` 0x827DF7B8).
//!
//! Not kept: the profile's "changed since the last save" bit (+0x10 bit
//! 0), which `AddCash`, `AddFuel` and `SetFuel` set and `SetCash` does
//! not. The port's saves don't look at one.

use mlua::{Lua, MultiValue, Table, Value};

use crate::api::{Command, ScriptWorld};

type Handler = fn(&mut ScriptWorld, &Lua, &[Value]) -> mlua::Result<MultiValue>;

pub(crate) fn install(
    lib: &dyn Fn(&str) -> mlua::Result<Table>,
    add: &dyn Fn(&Table, &str, Handler) -> mlua::Result<()>,
) -> mlua::Result<()> {
    let player = lib("Player")?;
    add(&player, "GetCash", |w, _, _| Ok(answer(w.cash)))?;
    add(&player, "AddCash", |w, lua, a| {
        let Some(amount) = whole(lua, a.first())? else {
            return Ok(nil());
        };
        w.cash = with_cash(w.cash, amount);
        Ok(MultiValue::new())
    })?;
    add(&player, "SetCash", |w, lua, a| {
        let Some(cash) = whole(lua, a.first())? else {
            return Ok(nil());
        };
        if !keeps(a.get(1)) {
            w.cash = cash;
        }
        Ok(MultiValue::new())
    })?;
    add(&player, "GetFuel", |w, _, _| {
        let fuel = w
            .player
            .and_then(|p| w.objects.get(&p))
            .map_or(0, |o| o.fuel);
        Ok(answer(fuel))
    })?;
    add(&player, "AddFuel", |w, lua, a| {
        let Some(amount) = whole(lua, a.first())? else {
            return Ok(nil());
        };
        if let Some(o) = w.player.and_then(|p| w.objects.get_mut(&p)) {
            o.fuel = o.fuel.wrapping_add(amount);
        }
        w.commands.push(Command::AddFuel(amount));
        Ok(MultiValue::new())
    })?;
    add(&player, "SetFuel", |w, lua, a| {
        let Some(fuel) = whole(lua, a.first())? else {
            return Ok(nil());
        };
        if !keeps(a.get(1))
            && let Some(o) = w.player.and_then(|p| w.objects.get_mut(&p))
        {
            o.fuel = fuel;
        }
        Ok(MultiValue::new())
    })?;
    // Until the scripts set it, the profile's default (from the 360 code:
    // 300, `0x8239B028`; crate::profile).
    add(&player, "GetFuelCapacity", |w, _, _| {
        let default = crate::profile::ProfileOptions::default().fuel_capacity();
        Ok(answer(w.fuel_capacity.unwrap_or(default as i32)))
    })?;
    add(&player, "SetFuelCapacity", |w, lua, a| {
        let Some(capacity) = whole(lua, a.first())? else {
            return Ok(nil());
        };
        w.fuel_capacity = Some(capacity);
        Ok(MultiValue::new())
    })
}

/// `cash` with `amount` added: `Player.AddCash` (0x8233F668). The 360
/// compares the two without their signs, so a cash below nothing (only
/// `SetCash` can leave one) is not stopped at none.
fn with_cash(cash: i32, amount: i32) -> i32 {
    if amount < 0 && (cash as u32) < amount.unsigned_abs() {
        0
    } else {
        cash.wrapping_add(amount)
    }
}

/// A whole-number argument, as the 360's `ScriptArg_Int` (0x82308320)
/// reads one.
fn whole(lua: &Lua, v: Option<&Value>) -> mlua::Result<Option<i32>> {
    let Some(v @ (Value::Integer(_) | Value::Number(_) | Value::String(_))) = v else {
        return Ok(None);
    };
    // Through a 32-bit float, as the 360's scripts hold numbers. Rust's
    // `as` cuts toward zero and stops at the ends, as `fctiwz` does.
    Ok(lua.coerce_number(v.clone())?.map(|n| n as f32 as i32))
}

/// The second argument of `SetCash` and `SetFuel`, as `ScriptArg_Bool`
/// (0x82308230) reads one: anything but a boolean or nil is not read, and
/// counts as false.
fn keeps(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::Boolean(true)))
}

/// A whole number, as the scripts get one (`ScriptRet_PushInt`).
fn answer(n: i32) -> MultiValue {
    MultiValue::from_vec(vec![Value::Number(f64::from(n as f32))])
}

fn nil() -> MultiValue {
    MultiValue::from_vec(vec![Value::Nil])
}

#[cfg(test)]
mod tests {
    use crate::api::{Object, Shared};
    use crate::script::ScriptHost;

    fn setup() -> (ScriptHost, Shared) {
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        {
            let mut w = world.borrow_mut();
            w.insert(1, Object::new("Mattias", [0.0; 3]));
            w.player = Some(1);
        }
        crate::api::install(host.lua(), &world).unwrap();
        (host, world)
    }

    fn eval<T: mlua::FromLuaMulti>(host: &ScriptHost, code: &str) -> T {
        host.lua().load(code).eval().unwrap()
    }

    #[test]
    fn cash_is_a_whole_number_cut_toward_nothing() {
        let (host, world) = setup();
        let cash = |code: &str| -> f64 { eval(&host, &format!("{code} return Player.GetCash()")) };
        assert_eq!(cash("Player.SetCash(1500.9)"), 1500.0);
        assert_eq!(cash("Player.AddCash(0.9)"), 1500.0);
        assert_eq!(cash("Player.AddCash(-0.9)"), 1500.0);
        assert_eq!(cash("Player.AddCash('10.5')"), 1510.0);
        // More than she has: none left. All she has: none left either.
        assert_eq!(cash("Player.AddCash(-1511)"), 0.0);
        assert_eq!(cash("Player.SetCash(20) Player.AddCash(-20)"), 0.0);
        // Only `AddCash` stops at none, and not from below it.
        assert_eq!(cash("Player.SetCash(-3.7)"), -3.0);
        assert_eq!(cash("Player.AddCash(-2)"), -5.0);
        // As far as a 32-bit whole number goes.
        assert_eq!(cash("Player.SetCash(1e12)"), 2_147_483_648.0);
        assert_eq!(world.borrow().cash, i32::MAX);
    }

    /// The engine keeps every unit; what a script reads is a 32-bit float.
    #[test]
    fn large_cash_reads_as_the_nearest_float() {
        let (host, world) = setup();
        let read: f64 = eval(
            &host,
            "Player.SetCash(16777216) Player.AddCash(1) return Player.GetCash()",
        );
        assert_eq!(read, 16_777_216.0);
        assert_eq!(world.borrow().cash, 16_777_217);
    }

    #[test]
    fn fuel_and_its_capacity_are_whole_numbers() {
        let (host, _) = setup();
        let got: (f64, f64, f64, f64) = eval(
            &host,
            "Player.SetFuel(120.7)
             local a = Player.GetFuel()
             Player.AddFuel(2.9)
             local b = Player.GetFuel()
             Player.AddFuel(-200)
             local c = Player.GetFuel()
             Player.SetFuelCapacity(450.8)
             return a, b, c, Player.GetFuelCapacity()",
        );
        // `AddFuel` has no lower limit of its own.
        assert_eq!(got, (120.0, 122.0, -78.0, 450.0));
    }

    #[test]
    fn only_true_as_the_second_argument_keeps_the_old_value() {
        let (host, _) = setup();
        for of in ["Cash", "Fuel"] {
            for (second, want) in [
                ("true", 5.0),
                ("false", 9.0),
                ("nil", 9.0),
                ("1", 9.0),
                ("'x'", 9.0),
            ] {
                let got: f64 = eval(
                    &host,
                    &format!(
                        "Player.Set{of}(5) Player.Set{of}(9, {second}) return Player.Get{of}()"
                    ),
                );
                assert_eq!(got, want, "Set{of}(9, {second})");
            }
        }
    }

    #[test]
    fn without_an_amount_nothing_changes_and_the_answer_is_nil() {
        let (host, _) = setup();
        for name in [
            "SetCash",
            "AddCash",
            "SetFuel",
            "AddFuel",
            "SetFuelCapacity",
        ] {
            let (none, wrong, given): (i64, i64, i64) = eval(
                &host,
                &format!(
                    "return select('#', Player.{name}()), select('#', Player.{name}('much')), \
                     select('#', Player.{name}(7))"
                ),
            );
            assert_eq!((none, wrong, given), (1, 1, 0), "{name}");
        }
        let got: (f64, f64, f64) = eval(
            &host,
            "return Player.GetCash(), Player.GetFuel(), Player.GetFuelCapacity()",
        );
        // Each was given 7 twice over at most: set, then added.
        assert_eq!(got, (14.0, 14.0, 7.0));
    }
}
