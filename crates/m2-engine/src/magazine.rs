//! Which guns carry a magazine of their own, and which part of a gun's
//! model falls when it is thrown out.
//!
//! From the 360 code: a gun waking (`WeaponProjectileBase`'s runtime part,
//! 0x823F8D90, into 0x836561E0) looks for a linked
//! object under the key `Magazine` (0xC26AD8AB) and keeps it at +0x4C; the
//! magazine clip events (`Weapon_OnAnimEvent` 0x8227E8E0) do nothing for a
//! gun with neither that nor a magazine hidden as it fires. From samples
//! (the 360's template database): the link is a `PhysicalLink` named
//! `Magazine`. The assault rifles, carbines, light machine guns and one
//! sniper rifle link `Magazine (Assault Rifle)`, the RPGs a
//! rocket; pistols, shotguns, submachine guns, the other sniper
//! rifles and grenade launchers link none.
//!
//! What the events do to the gun is its model's own part machine, on the
//! node `magazineA`: `WeaponEjectMag` enters a state that makes an object
//! of [`DEBRIS`] from that part (`CreateObject`, 0x82230030) in a state
//! that shows another node, the magazine that falls, and leaves the part
//! showing nothing. The 22 gun models with a part to throw out have the
//! same machine; the RPG's shows nothing in that state, and its clips
//! throw nothing out.

use std::collections::HashMap;

use m2_assets::model::PartStates;
use m2_assets::{Layer, name_hash};

use crate::tuning::Table;

/// The template a thrown out magazine is an object of.
pub const DEBRIS: &str = "WeaponMagDebrisTemplate";

/// Each gun template's magazine: its model, by the gun's template id.
pub fn read(db: &Layer<'_>) -> HashMap<u32, u32> {
    let link = Table::new(db, "PhysicalLink");
    let model = Table::new(db, "ModelName");
    let word = |r: &[u8], at: usize| {
        let b = r.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    // The record's words, as [`crate::lights::links`] has them: the
    // child at 0, the link's name at 8.
    let magazine = |gun: u32| {
        let r =
            (link.of_template(gun).iter()).find(|r| word(r, 8) == Some(name_hash("Magazine")))?;
        let m = model.of_template(word(r, 0)?).first()?;
        model.word(m, name_hash("model")).filter(|&h| h != 0)
    };
    link.templates()
        .filter_map(|id| Some((id, magazine(id)?)))
        .collect()
}

/// Per node of a gun's model, whether it is not part of the magazine that
/// falls from it; `None` for a model that throws none out. `states` and
/// `names` are its part machines and its nodes' name hashes.
pub fn all_but_the_thrown(states: &PartStates, names: &[u32]) -> Option<Vec<bool>> {
    let eject = name_hash("WeaponEjectMag");
    let shown: Vec<u16> = (states.machines.iter())
        .flat_map(|m| {
            let enters = |state: u32| m.states.iter().position(|s| s.0 == state);
            let thrown = (m.acts.iter().flat_map(|a| &a.on))
                .filter(|(message, _)| *message == eject)
                .filter_map(|&(_, to)| m.acts.get(enters(to)?))
                .flat_map(|a| &a.creates)
                .filter(|c| c.2 == name_hash(DEBRIS));
            thrown
                .filter_map(|c| m.states.get(enters(c.0)?))
                .flat_map(|s| &s.1)
                .filter(|(_, shown)| *shown)
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
        })
        .collect();
    (!shown.is_empty()).then(|| {
        (0..names.len())
            .map(|i| !shown.contains(&(i as u16)))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::layer::Component;
    use m2_assets::model::{PartMachine, StateActs};

    fn component<'a>(
        name: &'a str,
        fields: &[&str],
        records: &[(u32, Vec<u32>)],
        data: &'a mut Vec<u8>,
    ) -> Component<'a> {
        for (template, words) in records {
            for w in [1, *template].iter().chain(words) {
                data.extend(w.to_le_bytes());
            }
        }
        Component {
            name,
            hash: name_hash(name),
            version: 1,
            count: records.len() as u32,
            flags: 0,
            record_size: records.first().map_or(0, |r| 4 * r.1.len() as u32),
            fields: (fields.iter().enumerate())
                .map(|(i, f)| m2_assets::layer::Field {
                    ty: 5,
                    name_hash: name_hash(f),
                    unk_0x08: 0,
                    offset: 4 * i as u16,
                    bit_shift: 0,
                    bit_width: 0,
                })
                .collect(),
            data,
            grouped: true,
        }
    }

    /// A gun has the magazine its link named `Magazine` gives, whatever
    /// else it links; a gun without one has none.
    #[test]
    fn a_guns_magazine_is_the_link_so_named() {
        let (gun, pistol, magazine, light) = (1, 2, 3, 4);
        let to = |child: u32, name: &str| {
            let mut r = vec![0; 11];
            (r[0], r[2]) = (child, name_hash(name));
            r
        };
        let links = [
            (gun, to(light, "Light")),
            (gun, to(magazine, "Magazine")),
            (pistol, to(light, "Light")),
        ];
        let models = [(magazine, vec![77]), (light, vec![88]), (gun, vec![99])];
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let db = Layer {
            header: [0, 0],
            enums: &[],
            flags: &[],
            flgt: 0,
            uniq: &[],
            components: vec![
                component("PhysicalLink", &[], &links, &mut a),
                component("ModelName", &["model"], &models, &mut b),
            ],
        };
        assert_eq!(read(&db), HashMap::from([(gun, 77)]));
    }

    /// Nodes: the gun, its magazine's part, the loaded magazine, the one
    /// that falls. Only the last is left of a gun drawn as the thrown.
    #[test]
    fn only_the_part_the_thrown_state_shows_falls() {
        let (eject, thrown) = (10, 11);
        let machine = |falls: Vec<(u16, bool)>| PartStates {
            machines: vec![PartMachine {
                node: Some(1),
                states: vec![(1, vec![]), (eject, vec![]), (thrown, falls)],
                acts: vec![
                    StateActs {
                        on: vec![
                            (name_hash("WeaponShowMag"), thrown),
                            (name_hash("WeaponEjectMag"), eject),
                        ],
                        ..StateActs::default()
                    },
                    StateActs {
                        creates: vec![(thrown, 1, name_hash(DEBRIS), None)],
                        ..StateActs::default()
                    },
                    StateActs::default(),
                ],
                ..PartMachine::default()
            }],
            ..PartStates::default()
        };
        let names = [5, 6, 7, 8];
        assert_eq!(
            all_but_the_thrown(&machine(vec![(3, true)]), &names),
            Some(vec![true, true, true, false])
        );
        // The RPG's shows nothing.
        assert_eq!(all_but_the_thrown(&machine(vec![]), &names), None);
        assert_eq!(all_but_the_thrown(&PartStates::default(), &names), None);
    }
}
