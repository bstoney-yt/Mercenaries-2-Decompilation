//! The console version's cheat codes: typed on the PDA with the d-pad,
//! after the bumpers have turned cheats on.
//!
//! # Provenance
//!
//! **Not in the references.** Neither the 360's disc program nor its disc
//! scripts (every block of its `vz.wad` read), nor the PC's scripts, have
//! a code, a sequence or a hook for one: the codes came to the consoles
//! in a later title update, which we don't have. So **invented here**,
//! with Brendan's leave (2026-12-15): the detector, when it starts over,
//! the messages' words, that a toggle's code typed again turns it off,
//! and where the save keeps its mark. The sequences and what each is
//! called are **from a players' guide**, not from the game.
//!
//! **From the scripts and the 360 code**: what each cheat calls.
//!
//! - Invincible: `Object.SetInvincible(object, on, reason)` (0x82330450),
//!   held for a reason of its own, so a scene letting go of its hold
//!   doesn't end it. (The disc's component pools name a
//!   `CheatInvincible` and a `CheatInfiniteAmmo`.)
//! - Support items: stocked as "The Works!" of the developers' menu does
//!   (`MrxCheatBootstrap`): each up to its `nMaxStock`, and the recruits
//!   they need waived (`MrxSupportData.SetIgnoreRequirements`). Which item
//!   is a vehicle, a supply or a strike is its `sType`.
//! - Fuel: `MrxPmc.AddFuelQty` up to `GetFuelCapacity`.
//! - Costumes: `WifPmcInterior.SetAvailableCostumes`, and the second
//!   outfit, which the wardrobe lists only when
//!   `Net.HasPlayerUnlockedCode` (0x8232DE30) says so.
//! - Grappling hook: `MrxPmc.AddEquipment("GrapplingHook")`, which
//!   enables it for every player.

use mlua::Lua;

/// A button the codes are made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Up,
    Down,
    Left,
    Right,
    LeftBumper,
    RightBumper,
}

/// A cheat with a code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cheat {
    Invincible,
    InfiniteAmmo,
    Fuel,
    Vehicles,
    Supplies,
    Costumes,
    Airstrikes,
    Nuke,
    Grapple,
}

use Button::{Down as D, Left as L, LeftBumper as LB, Right as R, RightBumper as RB, Up as U};

/// Turns cheats on, once the PDA is closed (from the guide).
pub const UNLOCK: [Button; 11] = [LB, RB, RB, LB, RB, LB, LB, RB, RB, RB, LB];

/// Each cheat's code (from the guide).
pub const CODES: [(Cheat, &[Button]); 9] = [
    (Cheat::Invincible, &[U, D, L, D, R, R]),
    (Cheat::InfiniteAmmo, &[U, D, L, R, L, L]),
    (Cheat::Fuel, &[U, U, U, D, D, D]),
    (Cheat::Vehicles, &[U, D, L, R, R, L]),
    (Cheat::Supplies, &[L, R, R, L, U, U, L, U]),
    (Cheat::Costumes, &[U, R, D, L, U]),
    (Cheat::Airstrikes, &[R, L, D, U, R, L, D, U]),
    (Cheat::Nuke, &[U, U, D, D, L, R, L, R]),
    (Cheat::Grapple, &[U, L, D, R, U]),
];

/// The message once cheats are on (invented wording).
pub const ENABLED: &str = "Cheats enabled";

impl Cheat {
    /// Whether it stays on until its code is typed again.
    pub fn toggles(self) -> bool {
        matches!(self, Cheat::Invincible | Cheat::InfiniteAmmo)
    }

    /// The message as it is given or turned `on` or off (invented wording).
    pub fn said(self, on: bool) -> &'static str {
        match (self, on) {
            (Cheat::Invincible, true) => "Invincibility on",
            (Cheat::Invincible, false) => "Invincibility off",
            (Cheat::InfiniteAmmo, true) => "Infinite ammo on",
            (Cheat::InfiniteAmmo, false) => "Infinite ammo off",
            (Cheat::Fuel, _) => "Fuel refilled",
            (Cheat::Vehicles, _) => "All vehicles added",
            (Cheat::Supplies, _) => "All supplies added",
            (Cheat::Costumes, _) => "All costumes unlocked",
            (Cheat::Airstrikes, _) => "All airstrikes added",
            (Cheat::Nuke, _) => "Nuclear strike added",
            (Cheat::Grapple, _) => "Grappling hook unlocked",
        }
    }

    /// The Lua that does it (`on`: for those that [`toggle`](Self::toggles)).
    /// Infinite ammo has none: the game keeps her rounds full itself.
    fn code(self, on: bool) -> String {
        match self {
            Cheat::Invincible => format!(
                "Object.SetInvincible(Player.GetLocalCharacter(), {on}, \"M2ConsoleCheat\")"
            ),
            Cheat::InfiniteAmmo => String::new(),
            Cheat::Fuel => "local room = MrxPmc.GetFuelCapacity() - MrxPmc.GetFuelQty() \
                            if room > 0 then MrxPmc.AddFuelQty(room) end"
                .to_owned(),
            Cheat::Vehicles => stock(
                "t == 'Light' or t == 'Heavy' or t == 'Civilian' or t == 'Heli' or t == 'Boat'",
            ),
            Cheat::Supplies => stock("t == 'Supply'"),
            Cheat::Airstrikes => stock("t == 'Airstrike' and key ~= 'nuke'"),
            Cheat::Nuke => stock("key == 'nuke'"),
            Cheat::Costumes => COSTUMES.to_owned(),
            Cheat::Grapple => "MrxPmc.AddEquipment('GrapplingHook')".to_owned(),
        }
    }
}

/// Stocks every item of the catalogue `which` picks (Lua, of its `key` and
/// its type `t`) up to its `nMaxStock`.
fn stock(which: &str) -> String {
    format!(
        "for key, item in pairs(MrxSupportData.tSupportData) do \
             local t = item.sType \
             if {which} then \
                 local more = item.nMaxStock - (MrxPmc.GetSupportQty(key) or 0) \
                 if more > 0 then MrxPmc.AddSupportQty(key, more) end \
             end \
         end \
         MrxSupportData.SetIgnoreRequirements(true)"
    )
}

/// Opens every outfit of whoever is played: the wardrobe lists those up to
/// the count plus one, and the second by the code flag ([`costume_code`]).
const COSTUMES: &str = "\
    local who = MrxUtil.GetCharacterIdentity(Player.GetLocalCharacter()) \
    local all = #(WifPmcInterior._tOutfits[who] or {}) - 1 \
    if all > WifPmcInterior.GetAvailableCostumes() then \
        WifPmcInterior.SetAvailableCostumes(all) \
    end \
    __m2_cheats.bCostumeCode = true";

/// Lua that does `cheat`, marks the game as cheated and says so on the HUD
/// (`MrxGui.AddMessage`, up for the 4 s the scripts give their own).
pub fn effect(cheat: Cheat, on: bool) -> String {
    format!(
        "__m2_cheats = rawget(_G, '__m2_cheats') or {{}} __m2_cheats.bUsed = true \
         {} {}",
        cheat.code(on),
        message(cheat.said(on))
    )
}

/// Lua that puts `text` up among the HUD's messages.
pub fn message(text: &str) -> String {
    format!("MrxGui.AddMessage({{ sText = {text:?}, nDuration = 4 }})")
}

/// The key the cheats' mark has in the scripts' save data (ours: the
/// scripts pass over keys they don't know).
pub const SAVE_KEY: &str = "tM2Cheats";

fn mark(lua: &Lua, key: &str) -> bool {
    lua.globals()
        .raw_get::<mlua::Table>("__m2_cheats")
        .and_then(|t| t.raw_get::<Option<bool>>(key))
        .ok()
        .flatten()
        == Some(true)
}

/// Whether a cheat was used in this game, ever: its achievements are off
/// (from the guide).
pub fn used(lua: &Lua) -> bool {
    mark(lua, "bUsed")
}

/// Whether the costume cheat stands in for the code
/// `Net.HasPlayerUnlockedCode` asks for.
pub fn costume_code(lua: &Lua) -> bool {
    mark(lua, "bCostumeCode")
}

/// The codes as they are typed on the PDA.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// Cheats are on: the codes work.
    pub enabled: bool,
    /// [`UNLOCK`] was typed: cheats come on as the PDA closes.
    unlocked: bool,
    open: bool,
    /// The last buttons pressed on the PDA, oldest first.
    typed: Vec<Button>,
}

impl Entry {
    /// The PDA is `open` now. True as it closes on a typed [`UNLOCK`]:
    /// cheats have come on. Each opening starts the typing over.
    pub fn pda(&mut self, open: bool) -> bool {
        if open == self.open {
            return false;
        }
        self.open = open;
        self.typed.clear();
        let on = !open && std::mem::take(&mut self.unlocked) && !self.enabled;
        self.enabled |= on;
        on
    }

    /// `button` was pressed: the cheat whose code it ends, if cheats are
    /// on. Whatever came before a code doesn't spoil it; one found starts
    /// the typing over.
    pub fn press(&mut self, button: Button) -> Option<Cheat> {
        if !self.open {
            return None;
        }
        self.typed.push(button);
        if self.typed.len() > UNLOCK.len() {
            self.typed.remove(0);
        }
        if self.typed.ends_with(&UNLOCK) {
            self.typed.clear();
            self.unlocked = true;
            return None;
        }
        if !self.enabled {
            return None;
        }
        let (cheat, _) = CODES.iter().find(|(_, c)| self.typed.ends_with(c))?;
        self.typed.clear();
        Some(*cheat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_in(e: &mut Entry, code: &[Button]) -> Vec<Cheat> {
        code.iter().filter_map(|&b| e.press(b)).collect()
    }

    fn enabled() -> Entry {
        let mut e = Entry::default();
        e.pda(true);
        assert!(type_in(&mut e, &UNLOCK).is_empty());
        assert!(!e.enabled, "not before the PDA closes");
        assert!(e.pda(false));
        assert!(!e.pda(false), "said once");
        e.pda(true);
        e
    }

    #[test]
    fn every_code_works_once_unlocked_and_none_before() {
        let mut locked = Entry::default();
        locked.pda(true);
        for (_, code) in CODES {
            assert!(type_in(&mut locked, code).is_empty());
        }
        assert!(!locked.pda(false));
        // One after another, in any order.
        let mut e = enabled();
        for (a, first) in CODES {
            for (b, second) in CODES {
                assert_eq!(type_in(&mut e, first), [a]);
                assert_eq!(type_in(&mut e, second), [b]);
            }
        }
    }

    #[test]
    fn no_code_lies_within_another() {
        for (a, x) in CODES {
            for (b, y) in CODES {
                assert!(a == b || !y.windows(x.len()).any(|w| w == x), "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn a_wrong_start_is_passed_over_and_closing_starts_over() {
        let mut e = enabled();
        assert_eq!(type_in(&mut e, &[U, U, U, U, D, D, D]), [Cheat::Fuel]);
        assert!(type_in(&mut e, &[U, U, U, D, D]).is_empty());
        e.pda(false);
        assert_eq!(e.press(D), None, "closed");
        e.pda(true);
        assert_eq!(e.press(D), None, "started over");
    }

    #[test]
    fn half_an_unlock_is_none() {
        let mut e = Entry::default();
        e.pda(true);
        type_in(&mut e, &UNLOCK[..10]);
        assert!(!e.pda(false));
        e.pda(true);
        type_in(&mut e, &UNLOCK[10..]);
        assert!(!e.pda(false));
    }

    /// Stand-ins for what the effects call.
    fn scripts() -> Lua {
        let lua = Lua::new();
        lua.load(
            r#"
            said, stock, calls = {}, { humvee = 2 }, {}
            local function item(t, n) return { sType = t, nMaxStock = n } end
            MrxSupportData = {
                tSupportData = { humvee = item("Light", 99), tank = item("Heavy", 99),
                    car = item("Civilian", 99), copter = item("Heli", 99),
                    boat = item("Boat", 5), rpg = item("Supply", 99),
                    moab = item("Airstrike", 99), nuke = item("Airstrike", 3) },
                SetIgnoreRequirements = function(b) calls.ignore = b end,
            }
            fuel = 120
            MrxPmc = {
                GetSupportQty = function(k) return stock[k] end,
                AddSupportQty = function(k, n) stock[k] = (stock[k] or 0) + n end,
                GetFuelQty = function() return fuel end,
                GetFuelCapacity = function() return 300 end,
                AddFuelQty = function(n) fuel = fuel + n end,
                AddEquipment = function(k) calls.equipment = k end,
            }
            MrxGui = { AddMessage = function(t) said[#said + 1] = t.sText end }
            MrxUtil = { GetCharacterIdentity = function() return "jennifer" end }
            Player = { GetLocalCharacter = function() return 7 end }
            Object = { SetInvincible = function(o, on, why)
                calls.invincible = tostring(o) .. tostring(on) .. why end }
            costumes = 1
            WifPmcInterior = { _tOutfits = { jennifer = { 1, 2, 3, 4, 5, 6 } },
                GetAvailableCostumes = function() return costumes end,
                SetAvailableCostumes = function(n) costumes = n end }
            "#,
        )
        .exec()
        .unwrap();
        lua
    }

    #[test]
    fn each_effect_calls_what_the_scripts_have_for_it() {
        let run = |cheat, on, look: &str| -> String {
            let lua = scripts();
            assert!(!used(&lua));
            lua.load(effect(cheat, on)).exec().unwrap();
            assert!(used(&lua), "{cheat:?} marks the game");
            assert_eq!(costume_code(&lua), cheat == Cheat::Costumes);
            let said: String = lua.load("return said[1]").eval().unwrap();
            assert_eq!(said, cheat.said(on));
            lua.load(format!("return tostring({look})")).eval().unwrap()
        };
        let held = "(function() local t = {} for k, n in pairs(stock) do \
                    t[#t + 1] = k .. n end table.sort(t) return table.concat(t, ' ') end)()";
        assert_eq!(
            run(Cheat::Vehicles, true, held),
            "boat5 car99 copter99 humvee99 tank99"
        );
        assert_eq!(run(Cheat::Supplies, true, held), "humvee2 rpg99");
        assert_eq!(run(Cheat::Airstrikes, true, held), "humvee2 moab99");
        assert_eq!(run(Cheat::Nuke, true, held), "humvee2 nuke3");
        assert_eq!(run(Cheat::Nuke, true, "calls.ignore"), "true");
        assert_eq!(run(Cheat::Fuel, true, "fuel"), "300");
        assert_eq!(run(Cheat::Costumes, true, "costumes"), "5");
        assert_eq!(
            run(Cheat::Grapple, true, "calls.equipment"),
            "GrapplingHook"
        );
        let inv = "calls.invincible";
        assert_eq!(run(Cheat::Invincible, true, inv), "7trueM2ConsoleCheat");
        assert_eq!(run(Cheat::Invincible, false, inv), "7falseM2ConsoleCheat");
        run(Cheat::InfiniteAmmo, true, "nil");
    }
}
