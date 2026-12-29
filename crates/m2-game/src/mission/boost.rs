//! The Piranha's jet boost: the object script `spyhunter` (0xf40f3ed3; the
//! name is the one it sends its own net events under, and hashes to it).
//!
//! From the original's data: the templates `Piranha`, `Piranha (Driver)`,
//! `Piranha (Full)` and two more unnamed ones have it as their
//! `ObjectScript`, no others. From its listing:
//! - `OnActivate(boat)` waits for a player to take the wheel
//!   (`Event.ObjectInSeat`, seat `d`, moves `ei`), then for that player's
//!   press of `lbutton`, the pad's left bumper.
//! - The press pushes the boat six times, 0.8 s apart
//!   (`Object.ApplyPointImpulse`, then `Object.ApplyImpulse` by
//!   `Object.GetMass`), all in the boat's own space.
//! - 0.8 s after the last push the boost stops, and 8 s after that it is
//!   ready again: 12.8 s after the press.
//!
//! GurCon003, the boat race, tells the player to use it on its first run
//! (`[sfire] Jet Boost`, once she has the wheel) and takes that hint down
//! on the same press.

/// `spyhunter`'s module hash.
pub const SPYHUNTER: u32 = 0xf40f_3ed3;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Command;
    use crate::mission::{GameData, Mission};

    /// A boat of the Piranha's template, spawned as GurCon003 does, runs
    /// its script: with her at the wheel, `lbutton` pushes it. (The script
    /// here is a stand-in that waits as the game's does.)
    #[test]
    fn a_piranha_is_pushed_on_the_left_bumper_with_her_at_the_wheel() {
        assert_eq!(m2_assets::name_hash("spyhunter"), SPYHUNTER);
        let mut m = Mission::new(GameData::default(), "Mattias", [0.0; 3]).unwrap();
        m.world
            .borrow_mut()
            .template_scripts
            .insert("piranha".into(), (SPYHUNTER, None));
        m.run(
            r#"
            spyhunter = {}
            function spyhunter.OnActivate(boat)
                Event.Create(Event.ObjectInSeat,
                    { Player.GetAnyCharacter(), boat, "d", "ei" }, spyhunter.Wheel)
            end
            function spyhunter.Wheel(who, boat)
                if Vehicle.GetDriver(boat) ~= Player.GetLocalCharacter() then return end
                Event.Create(Event.Button,
                    { Object.IsPlayerControlled(who), "lbutton", "press", true },
                    function(b) Object.ApplyImpulse(b, 0, 0, 6 * Object.GetMass(b), true) end,
                    { boat })
            end
            "#,
            "test",
        )
        .unwrap();
        let boat = m.spawn("Piranha", [0.0; 3]).unwrap();
        m.set_mass(boat, Some(1000.0));
        let pushes = |m: &mut Mission| -> Vec<[f32; 3]> {
            m.tick(0.1);
            m.tick(0.1);
            (m.take_commands().into_iter())
                .filter_map(|c| match c {
                    Command::Impulse {
                        guid,
                        impulse,
                        local: true,
                    } if guid == boat => Some(impulse),
                    _ => None,
                })
                .collect()
        };
        // Pressed on foot, nothing.
        assert!(pushes(&mut m).is_empty());
        m.press_button("lbutton");
        assert!(pushes(&mut m).is_empty());
        // At the wheel, not until she presses it.
        m.ride(Some(boat));
        assert!(pushes(&mut m).is_empty());
        m.press_button("lbutton");
        assert_eq!(pushes(&mut m), [[0.0, 0.0, 6000.0]]);
    }
}
