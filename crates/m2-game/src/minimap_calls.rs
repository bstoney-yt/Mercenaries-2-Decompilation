//! Blips a script puts on the minimap itself, not through the HUD's
//! interface: `Minimap:AddObjectiveWithGuid(...)`.
//!
//! From the scripts (no executable read): the HUD's manager
//! (`MrxGuiManager`, vz_73962eb2 line 108) keeps the player's `Minimap`
//! widget as the global of that name, and `MrxGuiBase`'s `MinimapWidget`
//! hands the widget's calls to the engine's natives. OilCon002
//! (vz_e11703e1) is the one script that adds blips this way, in four places:
//! `NetSafeStartHack` (line 1207) on each listening post, `HackVans` (1303)
//! on the four armoured trucks at once, `HackRand` (1340) on a truck at
//! random, over and over, and `PostAlert` (1931) on a delivered post that
//! has been moved off its spot. It animates them through the HUD's
//! interface (`Hud.Radar:AnimateObjectiveSize`, `...Alpha`; vz_7f4bf50e
//! lines 305 and 346), which fills in what is left out and calls the
//! widget's own.
//!
//! From the 360 code: the native (`_GuiInternal.MinimapAddObjective`,
//! 0x82320DF0) puts the blip straight on the radar (0x82388580). Here the
//! contracts run in a Lua state of their own whose widgets draw nothing:
//! what the HUD's interface adds reaches the radar by the copy it sends for
//! co-op (`Net.SendEvent_AddRadarObjective`), and these calls send none, so
//! they were lost. [`FOLLOW_MINIMAP`] passes them on.
//!
//! The interface's own blips are animated here too: the natives find a blip
//! by its name, whoever put it up (0x82388B58). So a new objective's blip
//! pulses for 5 s once its message shows (`MrxTaskObjective`, vz_517a1910
//! lines 254 and 1153 to 1163). Only the blips put up this way
//! ([`Blip::direct`]) are taken off by it: that `Minimap:DeleteObjective`
//! leaves the interface's up, and that those kept from the network copy
//! (`bDontNetSync`) never reach the radar, are gaps of their own
//! (docs/fidelity/gaps/oilcon002-armoured-trucks.md).

use mlua::{Lua, MultiValue, Table, Value};

use crate::api::Shared;
use crate::events::as_guid;
use crate::hud::{Blip, NO_ICON, blip_name, number};
use crate::radar_anim::{AlphaAnim, SizeAnim};
use crate::script::safe_function;

/// Follows the minimap widget's own calls, each before the widget has
/// it. Run before the scripts make their widgets. As the widget's
/// `AddObjectiveWithGuid` does, one whose object is no guid is dropped.
pub const FOLLOW_MINIMAP: &str = r#"
local gui = rawget(_G, "MrxGuiBase")
local widget = type(gui) == "table" and rawget(gui, "MinimapWidget")
if type(widget) ~= "table" or rawget(widget, "__m2_followed") then return end
rawset(widget, "__m2_followed", true)
local function follow(name, tell)
    local own = widget[name]
    if type(own) ~= "function" then return end
    widget[name] = function(self, ...)
        tell(...)
        return own(self, ...)
    end
end
follow("AddObjectiveWithGuid", function(name, guid, ...)
    if type(guid) == "userdata" then __m2_minimap.Add(name, guid, ...) end
end)
follow("DeleteObjective", __m2_minimap.Remove)
follow("AnimateObjectiveSize", __m2_minimap.AnimateSize)
follow("AnimateObjectiveAlpha", __m2_minimap.AnimateAlpha)
"#;

/// Installs what [`FOLLOW_MINIMAP`] calls, as the global `__m2_minimap`.
pub fn install(lua: &Lua, world: &Shared) -> mlua::Result<()> {
    let table: Table = lua.create_table()?;
    let add = |name: &str, f: fn(&mut crate::hud::Hud, &[Value])| -> mlua::Result<()> {
        let w = std::rc::Rc::clone(world);
        table.set(
            name,
            safe_function(lua, move |_, args| {
                let args: Vec<Value> = args.into_iter().collect();
                f(&mut w.borrow_mut().hud, &args);
                Ok(MultiValue::new())
            })?,
        )
    };
    // (name, guid, x, y, z, r, g, b, width, height, texture, sticky,
    // rotate, oriented, sort order). The place and the colour left out are
    // the widget's (0, 2, 0 and 255, 255, 0), the size the native's
    // (3 each, 0x820C7A20); the sort order's is the port's own (its one
    // caller always gives one).
    add("Add", |hud, a| {
        let Some(name) = name_of(a) else { return };
        let f = |i: usize, default: f32| float(a, i).unwrap_or(default);
        let c = |i: usize, default: f32| f(i, default).clamp(0.0, 255.0) as u8;
        let on = |i: usize| matches!(a.get(i), Some(Value::Boolean(true)));
        // One already there by this name is written over and keeps its
        // animations (0x82388580).
        let anims = match hud.radar.remove(&name) {
            Some(old) if old.direct => old.anims,
            _ => Default::default(),
        };
        hud.radar.insert(
            name,
            Blip {
                target: a.get(1).and_then(as_guid),
                offset: [f(2, 0.0), f(3, 2.0), f(4, 0.0)],
                colour: [c(5, 255.0), c(6, 255.0), c(7, 0.0)],
                icon: NO_ICON,
                sticky: on(11),
                sort: (f(14, 5.0) as i64).clamp(1, 7),
                texture: text(a.get(10)),
                size: [f(8, 3.0), f(9, 3.0)],
                rotate: on(12),
                oriented: on(13),
                alpha: 255,
                anims,
                direct: true,
            },
        );
    })?;
    add("Remove", |hud, a| {
        if let Some(name) = name_of(a)
            && hud.radar.get(&name).is_some_and(|b| b.direct)
        {
            hud.radar.remove(&name);
        }
    })?;
    // (name, duration, least width and height, most width and height, one
    // way, the speeds): nothing without the first five (0x82321168); the
    // speeds are the widget's 10 unless given.
    add("AnimateSize", |hud, a| {
        let f = |i: usize| float(a, i);
        let (Some(left), Some(min_w), Some(min_h), Some(max_w), Some(max_h)) =
            (f(1), f(2), f(3), f(4), f(5))
        else {
            return;
        };
        if let Some(b) = named(hud, a) {
            b.anims.remove("size", &mut b.size, &mut b.alpha);
            b.anims.size = Some(SizeAnim {
                left,
                min: [min_w, min_h],
                max: [max_w, max_h],
                speed: [f(7).unwrap_or(10.0), f(8).unwrap_or(10.0)],
                one_way: matches!(a.get(6), Some(Value::Boolean(true))),
                original: b.size,
            });
        }
    })?;
    // (name, duration, least, most, one way, speed): nothing without the
    // first three (0x823213F0); the speed is the widget's 0.5 unless given.
    add("AnimateAlpha", |hud, a| {
        let f = |i: usize| float(a, i);
        let (Some(left), Some(min), Some(max)) = (f(1), f(2), f(3)) else {
            return;
        };
        if let Some(b) = named(hud, a) {
            b.anims.remove("alpha", &mut b.size, &mut b.alpha);
            b.anims.alpha = Some(AlphaAnim {
                left,
                min,
                max,
                speed: f(5).unwrap_or(0.5),
                one_way: matches!(a.get(4), Some(Value::Boolean(true))),
                value: f32::from(b.alpha) / 255.0,
                original: b.alpha,
            });
        }
    })?;
    lua.globals().raw_set("__m2_minimap", table)
}

/// The blip a call names.
fn named<'a>(hud: &'a mut crate::hud::Hud, a: &[Value]) -> Option<&'a mut Blip> {
    hud.radar.get_mut(&name_of(a)?)
}

fn name_of(a: &[Value]) -> Option<String> {
    blip_name(a.first())
}

fn float(a: &[Value], i: usize) -> Option<f32> {
    number(a.get(i)).map(|n| n as f32)
}

fn text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) => Some(s.to_string_lossy()).filter(|s| !s.is_empty()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::events::guid_value;
    use crate::mission::{GameData, Mission};

    /// A made-up widget class, which only notes its calls, and a made-up
    /// HUD interface whose animations take a table, fill in the least size
    /// and call the widget, as the scripts' interface does.
    const GUI: &str = r#"
        MrxGuiBase = { MinimapWidget = {} }
        local W = MrxGuiBase.MinimapWidget
        W.__index = W
        seen = {}
        for _, name in ipairs({ "AddObjective", "AddObjectiveWithGuid", "DeleteObjective",
            "AnimateObjectiveSize", "AnimateObjectiveAlpha" }) do
            W[name] = function(self, blip) table.insert(seen, name .. " " .. tostring(blip)) end
        end
        Hud = { Radar = {} }
        function Hud.Radar:AnimateObjectiveSize(t)
            Minimap:AnimateObjectiveSize(t.sName, t.nDuration, t.nMinWidth or 2,
                t.nMinHeight or 2, t.nMaxWidth, t.nMaxHeight, t.bOneWay,
                t.nSpeedWidth, t.nSpeedHeight)
        end
        function Hud.Radar:AnimateObjectiveAlpha(t)
            Minimap:AnimateObjectiveAlpha(t.sName, t.nDuration, t.nMinAlpha, t.nMaxAlpha,
                t.bOneWay, t.nSpeed)
        end
    "#;

    /// A contract state with the widget made after the calls are followed.
    fn contract() -> Mission {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.run(GUI, "gui").unwrap();
        m.run(super::FOLLOW_MINIMAP, "follow").unwrap();
        // Twice is as once.
        m.run(super::FOLLOW_MINIMAP, "follow").unwrap();
        m.run(
            "Minimap = setmetatable({}, MrxGuiBase.MinimapWidget)",
            "hud",
        )
        .unwrap();
        for i in 1..=3 {
            let g = guid_value(0x70 + i);
            m.lua().globals().set(format!("truck{i}"), g).unwrap();
        }
        m
    }

    fn step(m: &Mission, dt: f32) {
        m.world().borrow_mut().hud.step_radar(dt);
    }

    fn names(m: &Mission) -> Vec<String> {
        m.world().borrow().hud.radar.keys().cloned().collect()
    }

    #[test]
    fn a_script_blips_several_trucks_at_once_and_takes_them_off() {
        let mut m = contract();
        m.run(
            r#"for i, g in ipairs({ truck1, truck2, truck3 }) do
                Minimap:AddObjectiveWithGuid("van" .. i, g, 0, 0, 0, 255, 200, 0,
                    7, 6, "made_up_icon", true, nil, nil, 6)
                Minimap:AnimateObjectiveAlpha("van" .. i, 30, 0.1, 0.5, false, 4)
            end"#,
            "blips",
        )
        .unwrap();
        assert_eq!(names(&m), ["van1", "van2", "van3"]);
        {
            let w = m.world().borrow();
            let b = &w.hud.radar["van2"];
            assert_eq!(b.target, Some(0x72));
            assert_eq!((b.offset, b.colour), ([0.0; 3], [255, 200, 0]));
            assert_eq!((b.size, b.sort), ([7.0, 6.0], 6));
            assert_eq!(b.texture.as_deref(), Some("made_up_icon"));
            assert!(b.sticky && !b.rotate && !b.oriented);
        }
        // Each fades between its limits.
        step(&m, 0.25);
        let alpha = m.world().borrow().hud.radar["van3"].alpha;
        assert_eq!(alpha, 127);
        m.run(r#"Minimap:DeleteObjective("van1")"#, "off").unwrap();
        assert_eq!(names(&m), ["van2", "van3"]);
        // The widget still had every call, once.
        let seen: usize = m.lua().load("return #seen").eval().unwrap();
        assert_eq!(seen, 7);
    }

    // The way OilCon002 animates its blips: added to the widget, animated
    // through the interface. A truck's fades; a post's and an alert's pulse
    // from the native's size, and the alert's is taken off.
    #[test]
    fn a_scripts_blips_are_animated_through_the_interface() {
        let mut m = contract();
        m.run(
            r#"Minimap:AddObjectiveWithGuid("van", truck1, 0, 0, 0, 255, 200, 0, 8, 8,
                   "made_up_icon", true, nil, nil, 6)
               Hud.Radar:AnimateObjectiveAlpha({ sName = "van", nDuration = 30,
                   nMinAlpha = 0.1, nMaxAlpha = 0.5, nSpeed = 4 })
               Minimap:AddObjectiveWithGuid("post", truck2, 0, 0, 0, 0, 255, 255, nil, nil,
                   "made_up_icon", true, nil, nil, 6)
               Hud.Radar:AnimateObjectiveSize({ sName = "post", nDuration = 60,
                   nMaxWidth = 10, nMaxHeight = 10, nSpeedWidth = 25, nSpeedHeight = 25 })
               Minimap:AddObjectiveWithGuid("alert", truck3, 0, 0, 0, 255, 0, 0, nil, nil,
                   "made_up_icon", true, nil, nil, 5)
               Hud.Radar:AnimateObjectiveSize({ sName = "alert", nDuration = 60,
                   nMaxWidth = 15, nMaxHeight = 15, nSpeedWidth = 45, nSpeedHeight = 45 })"#,
            "blips",
        )
        .unwrap();
        let size = |m: &Mission, name: &str| m.world().borrow().hud.radar[name].size[0];
        assert_eq!((size(&m, "post"), size(&m, "alert")), (3.0, 3.0));
        step(&m, 0.2);
        assert!((size(&m, "post") - 8.0).abs() < 0.01);
        assert!((size(&m, "alert") - 12.0).abs() < 0.01);
        assert_eq!(m.world().borrow().hud.radar["van"].alpha, 127);
        assert_eq!(size(&m, "van"), 8.0);
        // Up to the most, then down again, and never far outside.
        let mut sizes = Vec::new();
        for _ in 0..40 {
            step(&m, 0.05);
            sizes.push(size(&m, "post"));
        }
        assert!(sizes.iter().all(|s| (0.7..=11.3).contains(s)), "{sizes:?}");
        assert!(sizes.iter().any(|&s| s < 3.0) && sizes.iter().any(|&s| s > 9.0));
        m.run(r#"Minimap:DeleteObjective("alert")"#, "off").unwrap();
        assert_eq!(names(&m), ["post", "van"]);
    }

    #[test]
    fn what_a_call_leaves_out_takes_the_widgets_defaults() {
        let mut m = contract();
        m.run(
            r#"Minimap:AddObjectiveWithGuid("post", truck1)
               Minimap:AddObjectiveWithGuid("no object", nil)
               Minimap:AddObjectiveWithGuid("no guid", 0x71)
               Minimap:AnimateObjectiveSize("post", 60, 2, 2, 10, 10)
               -- Without its limits: nothing.
               Minimap:AnimateObjectiveAlpha("post", 60)"#,
            "blips",
        )
        .unwrap();
        assert_eq!(names(&m), ["post"]);
        let w = m.world().borrow();
        let b = &w.hud.radar["post"];
        assert_eq!((b.offset, b.size), ([0.0, 2.0, 0.0], [3.0, 3.0]));
        assert_eq!((b.colour, b.texture.clone()), ([255, 255, 0], None));
        assert_eq!(b.anims.size.unwrap().speed, [10.0, 10.0]);
        assert!(b.anims.alpha.is_none() && !b.sticky);
    }

    #[test]
    fn a_blip_added_again_keeps_its_animation() {
        let mut m = contract();
        m.run(
            r#"Minimap:AddObjectiveWithGuid("van", truck1)
               Minimap:AnimateObjectiveAlpha("van", 30, 0, 1)
               Minimap:AddObjectiveWithGuid("van", truck2)"#,
            "blips",
        )
        .unwrap();
        let w = m.world().borrow();
        let b = &w.hud.radar["van"];
        assert_eq!(b.target, Some(0x72));
        assert_eq!(b.anims.alpha.unwrap().speed, 0.5);
    }

    // As a new objective's blip: put up by the interface's network copy,
    // pulsed for 5 s, then its own size again. Put up anew in between (its
    // display refreshed) it goes on pulsing.
    #[test]
    fn an_objectives_blip_pulses_for_its_time() {
        let mut m = contract();
        let add = r#"Net.SendEvent_AddRadarObjective("objective", 0, 2, 0, 255, 200, 0,
            10.5, 10.5, 2, truck1, true, false, false, 5)"#;
        m.run(add, "add").unwrap();
        m.run(
            r#"Hud.Radar:AnimateObjectiveSize({ sName = "objective", nDuration = 5,
                nMaxWidth = 12, nMaxHeight = 12, nSpeedWidth = 20, nSpeedHeight = 20 })"#,
            "pulse",
        )
        .unwrap();
        let size = |m: &Mission| m.world().borrow().hud.radar["objective"].size[0];
        let mut sizes = Vec::new();
        for i in 0..145 {
            if i == 60 {
                m.run(add, "refresh").unwrap();
            }
            step(&m, 1.0 / 30.0);
            sizes.push(size(&m));
        }
        for part in [&sizes[..60], &sizes[60..]] {
            assert!(part.iter().any(|&s| s < 3.0) && part.iter().any(|&s| s > 11.0));
        }
        assert!(sizes.iter().all(|s| (1.3..=12.7).contains(s)), "{sizes:?}");
        for _ in 0..10 {
            step(&m, 1.0 / 30.0);
        }
        assert_eq!(size(&m), 10.5);
    }

    // What the interface puts up is not doubled, nor taken off by the
    // widget's call.
    #[test]
    fn the_widget_takes_off_no_blip_of_the_interface() {
        let mut m = contract();
        m.run(
            r#"Minimap:AddObjective("quiet", 0, 0, 0)
               Net.SendEvent_AddRadarObjective("objective", 0, 2, 0, 255, 200, 0, 8, 8, 2,
                   truck1, true, false, false, 5)
               Minimap:DeleteObjective("objective")"#,
            "blips",
        )
        .unwrap();
        assert_eq!(names(&m), ["objective"]);
    }

    // The scripts' HUD is not always there (no such class): nothing breaks.
    #[test]
    fn with_no_minimap_class_nothing_is_followed() {
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.run(super::FOLLOW_MINIMAP, "follow").unwrap();
    }
}
