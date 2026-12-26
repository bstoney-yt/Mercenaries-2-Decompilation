//! One log line for each alarm raised (#1756): the tower, how far off it is,
//! the siren cue its script asked for and how it is heard where she is, and
//! what drives its lights. It only reports.
//!
//! From samples (`m2_game::alarm`): the tower's `Alarm` script sounds the
//! siren (`Sound.CueSound`) and lights the lamp (`Vehicle.SetParts`) as its
//! `OnUse` hears `true`, so what it asked is among the commands of the step
//! the alarm was raised in.

use m2_engine::vehicle_parts::Part;
use m2_game::api::Command;
use m2_game::vehicle_state::{PARTS, VehicleCommand};
use m2_math::glam::Vec3;

/// An alarm raised.
#[derive(Clone, Debug, PartialEq)]
pub struct AlarmRaised {
    pub tower: u32,
    pub name: String,
    pub at: Vec3,
    /// The cues asked for on objects in the same step (object, cue), the
    /// tower's own first.
    pub cues: Vec<(u32, String)>,
    /// What drives its lights ([`lights`]).
    pub lights: String,
}

impl AlarmRaised {
    /// The cue the line tells how is heard, and the object it sounds on: the
    /// tower's own, its siren, else the first asked for with it, which may
    /// have nothing to do with the alarm.
    pub fn cue(&self) -> Option<(u32, &str)> {
        self.cues.first().map(|(g, c)| (*g, c.as_str()))
    }

    /// The line, for her ears at `ear` and the cue `heard` so.
    pub fn line(&self, ear: Vec3, heard: Option<&str>) -> String {
        let siren = match self.cue() {
            Some((g, cue)) => {
                let heard = heard.unwrap_or("not started");
                if g == self.tower {
                    format!("{cue}: {heard}")
                } else {
                    format!(
                        "none asked for on it as it was raised (another cue in that step, \
                         maybe not the alarm's: {cue} on object {g:#x}: {heard})"
                    )
                }
            }
            None => "none asked for on it as it was raised".to_owned(),
        };
        format!(
            "alarm tower: {} {:#x} at {:.1} raised, {:.1} m from her; siren {siren}; lights: {}",
            self.name,
            self.tower,
            self.at,
            self.at.distance(ear),
            self.lights
        )
    }
}

/// The cues `commands` start on objects, those on `tower` first.
pub fn cues(tower: u32, commands: &[Command]) -> Vec<(u32, String)> {
    let mut cues: Vec<(u32, String)> = commands
        .iter()
        .filter_map(|c| match c {
            Command::CueSound { at: Some(g), cue } => Some((*g, cue.clone())),
            _ => None,
        })
        .collect();
    cues.sort_by_key(|c| c.0 != tower);
    cues
}

/// What drives `tower`'s lights: the parts `commands` turn on or off, which
/// nothing here applies to a tower, with the template's `parts` of that type
/// (`None`: not known) and whether the model has and shows the node each
/// names (`node`: `None` when it has none so named, else whether it is
/// hidden); and the `lamps` placed by it.
pub fn lights(
    tower: u32,
    commands: &[Command],
    parts: Option<&[Part]>,
    node: impl Fn(u32) -> Option<bool>,
    lamps: usize,
) -> String {
    let asked: Vec<String> = commands
        .iter()
        .filter_map(|c| match c {
            Command::Vehicle(VehicleCommand::Part { vehicle, part, on }) if *vehicle == tower => {
                let name = PARTS
                    .get(usize::from(*part).wrapping_sub(1))
                    .unwrap_or(&"?");
                let records: Vec<String> = parts
                    .unwrap_or_default()
                    .iter()
                    .filter(|p| p.kind == u32::from(*part))
                    .map(|p| {
                        let shown = match node(p.node) {
                            None => "not in the model",
                            Some(true) => "hidden",
                            Some(false) => "shown",
                        };
                        format!("node {:08x} {shown}, effect {:08x}", p.node, p.effect)
                    })
                    .collect();
                let records = match (parts, records.is_empty()) {
                    (None, _) => "its template's parts not known".to_owned(),
                    (_, true) => "no such part in its template".to_owned(),
                    _ => records.join("; "),
                };
                Some(format!(
                    "{name} {} ({records})",
                    if *on { "on" } else { "off" }
                ))
            }
            _ => None,
        })
        .collect();
    let script = if asked.is_empty() {
        "the script asked for none of its parts".to_owned()
    } else {
        format!("the script asked for {}, not applied", asked.join(", "))
    };
    format!(
        "{script}; the model is drawn as it stands and {lamps} placed lamps by it burn steadily"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(at: u32, cue: &str) -> Command {
        Command::CueSound {
            at: Some(at),
            cue: cue.into(),
        }
    }

    #[test]
    fn the_line_names_the_tower_its_siren_and_what_drives_its_lights() {
        let commands = [
            cue(9, "made_up_door"),
            cue(7, "made_up_siren"),
            Command::Vehicle(VehicleCommand::Part {
                vehicle: 7,
                part: 4,
                on: true,
            }),
            // Another tower's is not its own.
            Command::Vehicle(VehicleCommand::Part {
                vehicle: 8,
                part: 3,
                on: true,
            }),
        ];
        let parts = [Part {
            kind: 4,
            node: 0xabc,
            effect: 0,
        }];
        let mut raised = AlarmRaised {
            tower: 7,
            name: "tower".into(),
            at: Vec3::new(0.0, 0.0, 30.0),
            cues: cues(7, &commands),
            lights: lights(7, &commands, Some(&parts), |_| Some(false), 2),
        };
        assert_eq!(raised.cue(), Some((7, "made_up_siren")));
        assert_eq!(
            raised.line(Vec3::ZERO, Some("loops")),
            "alarm tower: tower 0x7 at [0.0, 0.0, 30.0] raised, 30.0 m from her; siren \
             made_up_siren: loops; lights: the script asked for CtrlRotation on (node 00000abc \
             shown, effect 00000000), not applied; the model is drawn as it stands and 2 placed \
             lamps by it burn steadily"
        );
        raised.cues = cues(7, &commands[..1]);
        assert!(raised.line(Vec3::ZERO, None).contains(
            "siren none asked for on it as it was raised (another cue in that step, \
                     maybe not the alarm's: made_up_door on object 0x9: not started); lights"
        ));
        raised.cues.clear();
        assert!(
            raised
                .line(Vec3::ZERO, None)
                .contains("siren none asked for on it as it was raised; lights")
        );
    }

    #[test]
    fn parts_not_known_and_not_there_are_told_apart() {
        let on = [Command::Vehicle(VehicleCommand::Part {
            vehicle: 7,
            part: 3,
            on: true,
        })];
        let of = |parts| lights(7, &on, parts, |_| None, 0);
        assert!(of(None).contains("LightFront on (its template's parts not known)"));
        assert!(of(Some(&[])).contains("LightFront on (no such part in its template)"));
        assert!(lights(7, &[], None, |_| None, 0).contains("asked for none of its parts"));
    }
}
