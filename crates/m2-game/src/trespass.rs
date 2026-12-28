//! The faction zones' trespass detector: which factions' zones the player
//! stands in, and the call to the scripts' `TresspasserCallback` (the
//! scripts' spelling) when that changes.
//!
//! From the 360 code. Once a frame `Ai_FrameUpdate` (0x822F7E28) runs
//! `Player_RideSnapshot` (0x822F7B30), which for each local player:
//!
//! 1. works out her zone mask (`FactionZone_MaskAt` 0x822F0778): a bit for
//!    each faction one of whose zones, among those awake, holds her x and
//!    z. All zones of a faction share its bit, given as its first zone
//!    wakes (`FactionZone_OnActivate` 0x82400940);
//! 2. for every bit that is not as it was last frame, calls the callback
//!    `FactionZone.Init` kept (0x83134298), if there is one, with (her,
//!    entered, the faction's guid);
//! 3. keeps the mask, callback or not.
//!
//! The calls are not made there: `ScriptCallback_Invoke` (0x82309000) is
//! told to queue them, and `Script_RunQueuedCalls` (0x8230A4C0) makes them
//! at the start of the frame's `Script_Tick`, before the events, from the
//! top of a stack: the last queued first.
//!
//! None of it runs in a frame that gives the game no time (0x822F8010
//! clears the flag 0x8345CA08 that the snapshot needs).
//!
//! Not ported, see `docs/fidelity/gaps/trespass-detector.md`: the 360 also
//! skips it while no AI mind is awake, and does it for the second player.

use mlua::{Lua, Value};

use crate::api::{ScriptWorld, Shared};
use crate::events::{World, guid_value};

/// What the detector keeps from frame to frame.
#[derive(Debug, Default, Clone)]
pub struct Zones {
    /// The factions whose zones have been awake, in that order: each one's
    /// place is its bit (the table at 0x8364C5A8).
    factions: Vec<&'static str>,
    /// Her mask as of the last frame.
    mask: u32,
}

/// Her zone mask now: `FactionZone_MaskAt`. Zones that wake in the same
/// frame are taken in guid order (inferred: the 360's order is that of its
/// wakes).
///
/// Inferred: a rider is where her vehicle is, as for the port's other
/// boundary tests ([`World::inside`]); the 360 takes her own place, which
/// follows her seat.
fn mask_now(w: &mut ScriptWorld, her: u32) -> u32 {
    let mut zones: Vec<(u32, &'static str)> = w
        .regions
        .keys()
        .filter(|&&g| w.is_awake(g))
        .filter_map(|&g| {
            let zone = w.objects.get(&g)?;
            zone.faction?;
            Some((g, zone.faction_name()?))
        })
        .collect();
    zones.sort_unstable();
    let mut mask = 0;
    for (zone, faction) in zones {
        let known = &mut w.init.zones.factions;
        let bit = known.iter().position(|f| *f == faction).unwrap_or_else(|| {
            known.push(faction);
            known.len() - 1
        });
        if w.inside(her, zone) == Some(true) {
            mask |= 1 << bit;
        }
    }
    mask
}

/// One frame of the detector and the calls it asks for (see the module's
/// page). Not to be called in a frame that gives the game no time. Returns
/// a line for the log on each crossing.
pub fn update(world: &Shared) -> Vec<String> {
    let (callback, her, crossed) = {
        let mut w = world.borrow_mut();
        let Some(her) = w.player.filter(|p| w.objects.contains_key(p)) else {
            return Vec::new();
        };
        let mask = mask_now(&mut w, her);
        let before = std::mem::replace(&mut w.init.zones.mask, mask);
        if mask == before {
            return Vec::new();
        }
        let factions = w.init.zones.factions.clone();
        // The faction's guid as the zones' records have it: its
        // template's, which is what the faction manager looks it up by
        // (`Pg.GetGuidByName("VZ")`).
        let crossed: Vec<(&str, bool, u32)> = factions
            .into_iter()
            .enumerate()
            .filter(|(bit, _)| (mask ^ before) >> bit & 1 != 0)
            .map(|(bit, f)| (f, mask >> bit & 1 != 0, w.template(f)))
            .collect();
        (w.init.trespasser_callback.clone(), her, crossed)
    };
    crossed
        .into_iter()
        .rev()
        .map(|(faction, entered, guid)| {
            let way = if entered { "entered" } else { "left" };
            let told = match &callback {
                None => "no callback set".to_owned(),
                Some(f) => match f.call::<()>((guid_value(her), entered, guid_value(guid))) {
                    Ok(()) => "callback called".to_owned(),
                    Err(e) => format!(
                        "callback failed: {}",
                        crate::mission::first_lines(&e.to_string())
                    ),
                },
            };
            format!("trespass: {way} a zone of {faction}, {told}")
        })
        .collect()
}

/// Gives the faction manager the engine's `FactionZone` library again.
///
/// The zones' own script is a module of the same name, and the port makes
/// every module a global, so the manager's `FactionZone.Init{...}` reached
/// that module's `Init`, which takes no callback. On the 360 a module is
/// bound only in those that import it (docs/fidelity/script-host.md,
/// "Modules"), and the manager does not import this one (from samples).
pub(crate) fn keep_library(lua: &Lua, library: Value) -> mlua::Result<()> {
    if let Some(manager) = lua
        .globals()
        .raw_get::<Value>("MrxFactionManager")?
        .as_table()
    {
        manager.raw_set("FactionZone", library)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Object, install};
    use crate::mission::{GameData, Mission};
    use crate::script::ScriptHost;
    use m2_assets::name_hash;

    const HER: u32 = crate::mission::PLAYER;

    fn square(half: f32) -> m2_assets::Region {
        m2_assets::Region {
            flags: 0x0004_0002,
            unk_0x04: 0,
            corners: vec![[-half, -half], [half, -half], [half, half], [-half, half]],
        }
    }

    /// A 20 m square zone of `faction` round (`x`, 0).
    fn zone(w: &mut ScriptWorld, guid: u32, x: f32, faction: &str) {
        let mut o = Object::new("Zone", [x, 900.0, 0.0]);
        o.faction = Some(name_hash(faction));
        w.insert(guid, o);
        w.regions.insert(guid, square(10.0));
    }

    fn world() -> (ScriptHost, Shared) {
        let host = ScriptHost::new().unwrap();
        let world = Shared::default();
        {
            let mut w = world.borrow_mut();
            w.insert(HER, Object::new("Mattias", [0.0; 3]));
            w.player = Some(HER);
            w.template_names = ["vz", "china"].map(str::to_owned).into();
        }
        install(host.lua(), &world).unwrap();
        (host, world)
    }

    /// Keeps each call as `"who in/out faction"`, the faction by the guid
    /// the faction manager knows it by.
    const LISTEN: &str = r#"
        calls = {}
        FactionZone.Init({ TresspasserCallback = function(...)
            local who, entered, faction = ...
            local name = "?"
            for _, n in ipairs({ "VZ", "China" }) do
                if Pg.GetGuidByName(n) == faction then name = n end
            end
            local her = who == Player.GetLocalCharacter() and "her" or "?"
            calls[#calls + 1] = select('#', ...) .. " " .. her .. " "
                .. (entered == true and "in" or entered == false and "out" or "?")
                .. " " .. name
        end })
    "#;

    fn calls(lua: &Lua) -> Vec<String> {
        lua.load("local c = calls calls = {} return c")
            .eval()
            .unwrap()
    }

    fn goto(world: &Shared, x: f32) -> Vec<String> {
        let mut w = world.borrow_mut();
        w.objects.get_mut(&HER).unwrap().position.set([x, 0.0, 0.0]);
        drop(w);
        update(world)
    }

    #[test]
    fn crossing_a_zone_tells_who_which_way_and_whose_once() {
        let (host, world) = world();
        zone(&mut world.borrow_mut(), 40, 100.0, "VZ");
        host.lua().load(LISTEN).exec().unwrap();
        goto(&world, 0.0);
        assert!(calls(host.lua()).is_empty());
        // The zone stands 900 m up: height plays no part.
        goto(&world, 95.0);
        assert_eq!(calls(host.lua()), ["3 her in VZ"]);
        goto(&world, 105.0);
        assert!(calls(host.lua()).is_empty());
        goto(&world, 120.0);
        assert_eq!(calls(host.lua()), ["3 her out VZ"]);
    }

    #[test]
    fn zones_of_one_faction_count_as_one() {
        let (host, world) = world();
        {
            let mut w = world.borrow_mut();
            zone(&mut w, 40, 100.0, "VZ");
            zone(&mut w, 41, 300.0, "VZ");
            // A region of no faction is no zone.
            w.insert(42, Object::new("VZ boundary", [500.0, 0.0, 0.0]));
            w.regions.insert(42, square(10.0));
        }
        host.lua().load(LISTEN).exec().unwrap();
        goto(&world, 100.0);
        assert_eq!(calls(host.lua()), ["3 her in VZ"]);
        goto(&world, 300.0);
        assert!(calls(host.lua()).is_empty());
        goto(&world, 500.0);
        assert_eq!(calls(host.lua()), ["3 her out VZ"]);
    }

    #[test]
    fn the_last_bit_to_change_is_told_first() {
        let (host, world) = world();
        {
            let mut w = world.borrow_mut();
            zone(&mut w, 40, 100.0, "VZ");
            zone(&mut w, 41, 100.0, "China");
        }
        host.lua().load(LISTEN).exec().unwrap();
        goto(&world, 100.0);
        assert_eq!(calls(host.lua()), ["3 her in China", "3 her in VZ"]);
    }

    #[test]
    fn where_she_is_is_kept_with_no_callback_set() {
        let (host, world) = world();
        zone(&mut world.borrow_mut(), 40, 100.0, "VZ");
        assert_eq!(goto(&world, 100.0).len(), 1);
        host.lua().load(LISTEN).exec().unwrap();
        goto(&world, 100.0);
        assert!(calls(host.lua()).is_empty());
        goto(&world, 0.0);
        assert_eq!(calls(host.lua()), ["3 her out VZ"]);
    }

    #[test]
    fn a_zone_asleep_or_gone_holds_nobody() {
        let (host, world) = world();
        zone(&mut world.borrow_mut(), 40, 100.0, "VZ");
        host.lua().load(LISTEN).exec().unwrap();
        goto(&world, 100.0);
        assert_eq!(calls(host.lua()), ["3 her in VZ"]);
        *world.borrow_mut().objects.get_mut(&40).unwrap().awake = false;
        update(&world);
        assert_eq!(calls(host.lua()), ["3 her out VZ"]);
        *world.borrow_mut().objects.get_mut(&40).unwrap().awake = true;
        update(&world);
        assert_eq!(calls(host.lua()), ["3 her in VZ"]);
        {
            let mut w = world.borrow_mut();
            w.take_object(40);
            w.regions.remove(&40);
        }
        update(&world);
        assert_eq!(calls(host.lua()), ["3 her out VZ"]);
    }

    #[test]
    fn a_rider_is_where_her_vehicle_is() {
        let (host, world) = world();
        {
            let mut w = world.borrow_mut();
            zone(&mut w, 40, 100.0, "VZ");
            w.insert(50, Object::new("Car", [100.0, 0.0, 0.0]));
            *w.objects.get_mut(&HER).unwrap().vehicle = Some(50);
        }
        host.lua().load(LISTEN).exec().unwrap();
        update(&world);
        assert_eq!(calls(host.lua()), ["3 her in VZ"]);
    }

    #[test]
    fn a_callback_that_fails_is_called_again_at_the_next_crossing() {
        let (host, world) = world();
        zone(&mut world.borrow_mut(), 40, 100.0, "VZ");
        host.lua()
            .load("FactionZone.Init({ TresspasserCallback = function() error('no') end })")
            .exec()
            .unwrap();
        for x in [100.0, 0.0] {
            let log = goto(&world, x);
            assert!(log[0].contains("callback failed: "), "{log:?}");
        }
    }

    /// Compiles Lua source as a stand-in for a script of the archive.
    fn compile(src: &str) -> m2_assets::lua::Chunk {
        let lua = Lua::new();
        let f = lua.load(src).into_function().unwrap();
        m2_assets::lua::Chunk::parse(&f.dump(false)).unwrap()
    }

    /// A mission whose faction manager sets the callback by the global
    /// `FactionZone`, beside the zones' own script of that name.
    fn mission() -> Mission {
        let mut data = GameData {
            template_names: ["vz".to_owned()].into(),
            ..GameData::default()
        };
        for (name, src) in [
            ("FactionZone", "function Init() bZoneScriptReady = true end"),
            (
                "MrxFactionManager",
                "function HandleTressPasser(who, entered, faction) \
                   table.insert(_G.calls, (entered and 'in ' or 'out ') \
                     .. (faction == Pg.GetGuidByName('VZ') and 'VZ' or '?')) end \
                 function Setup() \
                   FactionZone.Init({ TresspasserCallback = HandleTressPasser }) end",
            ),
            ("User", "import('MrxFactionManager')"),
        ] {
            data.library.add(name_hash(name), compile(src));
        }
        let mut m = Mission::new(data, "Mattias", [0.0; 3]).unwrap();
        m.run("_G.calls = {} MrxFactionManager.Setup()", "setup")
            .unwrap();
        zone(&mut m.world().borrow_mut(), 40, 100.0, "VZ");
        m
    }

    fn walk(m: &mut Mission, x: f32) -> Vec<String> {
        let world = m.world().clone();
        let mut w = world.borrow_mut();
        w.objects.get_mut(&HER).unwrap().position.set([x, 0.0, 0.0]);
        drop(w);
        m.tick(0.01);
        calls(m.lua())
    }

    #[test]
    fn the_managers_callback_reaches_the_engine_past_the_zones_script() {
        let mut m = mission();
        assert!(m.world().borrow().init.trespasser_callback.is_some());
        // The zones' script is still the global, set up.
        let ready: bool = m
            .lua()
            .load("return FactionZone.bZoneScriptReady")
            .eval()
            .unwrap();
        assert!(ready);
        assert_eq!(walk(&mut m, 100.0), ["in VZ"]);
        assert!(walk(&mut m, 100.0).is_empty());
        assert_eq!(walk(&mut m, 0.0), ["out VZ"]);
    }

    #[test]
    fn a_tick_tells_of_a_crossing_before_its_events() {
        let mut m = mission();
        m.run(
            "Event.Create(Event.TimerRelative, { 0.001 }, \
               function() table.insert(calls, 'event') end)",
            "timer",
        )
        .unwrap();
        assert_eq!(walk(&mut m, 100.0), ["in VZ", "event"]);
    }

    #[test]
    fn no_crossing_is_told_while_the_world_stands_still() {
        let mut m = mission();
        m.world().borrow_mut().enter_state("WaitForStreaming");
        m.set_streaming(1, true);
        assert!(walk(&mut m, 100.0).is_empty());
        assert!(m.world_stopped());
        m.world().borrow_mut().enter_state("Game");
        assert_eq!(walk(&mut m, 100.0), ["in VZ"]);
    }
}
