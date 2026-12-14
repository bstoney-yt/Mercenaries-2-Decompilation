//! Tallies the world's `BoneCtrlWind` records: which templates have them,
//! their fields (name hash, word), and whether each template's model has
//! the two nodes the 360's wind track switches (0x874AEE1B, 0x4A403E02;
//! `WindTrack_BindBones` 0x82414218).
//!
//! ```text
//! cargo run --release -p m2-engine --example windparts -- "<install dir>"
//! ```
//!
//! Prints names and numbers only.

use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;

const STILL: u32 = 0x874a_ee1b;
const SWAYING: u32 = 0x4a40_3e02;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: windparts <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let index = source.archive().index();
    let db_hash = index
        .assets()
        .iter()
        .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
        .map(|a| a.name_hash)
        .ok_or("no template database")?;
    let data = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&data)?;
    let names = db.names();
    let models = db.hashes("ModelName");
    let c = db.component("BoneCtrlWind").ok_or("no BoneCtrlWind")?;
    println!(
        "fields: {:?}",
        c.fields
            .iter()
            .map(|f| (format!("{:08x}", f.name_hash), f.offset))
            .collect::<Vec<_>>()
    );
    let mut records = c.records().unwrap_or_default();
    records.sort_by_key(|(id, _)| *id);
    let (mut both, mut neither, mut one) = (0, 0, 0);
    let (mut drawn_both, mut drawn_any) = (0, 0);
    let (mut bones, mut bones_found, mut most) = (0, 0, 0.0f32);
    let (mut sway_skinned, mut sway_rigid_on, mut sway_rigid_off) = (0, 0, 0);
    for (id, r) in &records {
        let words: Vec<String> = r
            .chunks_exact(4)
            .map(|b| format!("{:08x}", u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
            .collect();
        let data = models.get(id).and_then(|&m| source.model(m).ok());
        let parsed = data.as_ref().and_then(|d| d.parse().ok());
        let nodes = parsed.as_ref().map(|m| {
            let has = |h: u32| m.nodes.iter().any(|n| n.name_hash == h);
            (has(STILL), has(SWAYING), m.nodes.len())
        });
        // Drawn today, intact: the pieces under each of the two nodes not
        // hidden by the model's own intact state.
        if let (Some(m), Some(&hash)) = (parsed.as_ref(), models.get(id)) {
            let cpu = m2_engine::model::CpuModel::build(hash, m, 0);
            let under = |k: usize, top: u32| {
                let mut at = Some(k as u16);
                for _ in 0..=m.nodes.len() {
                    match at {
                        Some(c)
                            if m.nodes.get(usize::from(c)).map(|n| n.name_hash) == Some(top) =>
                        {
                            return true;
                        }
                        Some(c) => at = m.nodes.get(usize::from(c)).and_then(|n| n.parent),
                        None => break,
                    }
                }
                false
            };
            let drawn = |top: u32| {
                cpu.pieces
                    .iter()
                    .filter(|p| under(usize::from(p.at), top))
                    .filter(|p| {
                        !cpu.hidden[0]
                            .get(usize::from(p.at))
                            .copied()
                            .unwrap_or(false)
                    })
                    .count()
            };
            let (s, w) = (drawn(STILL), drawn(SWAYING));
            drawn_both += usize::from(s > 0 && w > 0);
            drawn_any += 1;
            print!("pieces drawn still {s} swaying {w}; ");
            // How the swaying set hangs off the record's bones: skinned
            // to them, or rigid on (or under) them.
            let raw: Vec<u32> = r
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect();
            let named: Vec<usize> = m2_engine::wind_sway::record(&raw)
                .iter()
                .filter_map(|(h, _)| m.nodes.iter().position(|n| n.name_hash == *h))
                .collect();
            let (mut skinned, mut rigid_on, mut rigid_off) = (0, 0, 0);
            for p in cpu
                .pieces
                .iter()
                .filter(|p| under(usize::from(p.at), SWAYING))
            {
                if !p.bones.is_empty() {
                    skinned +=
                        usize::from(p.bones.iter().any(|b| named.contains(&usize::from(*b))));
                } else if p.node.is_some_and(|n| {
                    named.iter().any(|&k| {
                        let top = m.nodes[k].name_hash;
                        under(usize::from(n), top)
                    })
                }) {
                    rigid_on += 1;
                } else {
                    rigid_off += 1;
                }
            }
            sway_skinned += skinned;
            sway_rigid_on += rigid_on;
            sway_rigid_off += rigid_off;
            print!(
                "swaying skinned to its bones {skinned}, rigid under them {rigid_on}, rigid elsewhere {rigid_off}; "
            );
        }
        // The record's bones and angles (wind_sway::record) and whether the
        // model has each named bone.
        let raw: Vec<u32> = r
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        for (hash, angle) in m2_engine::wind_sway::record(&raw) {
            let found = parsed
                .as_ref()
                .is_some_and(|m| m.nodes.iter().any(|n| n.name_hash == hash));
            bones += 1;
            bones_found += usize::from(found);
            most = most.max(angle);
            print!(
                "bone {hash:08x} {:.1} deg found {found}; ",
                angle / m2_engine::wind_sway::DEGREES
            );
        }
        match nodes {
            Some((true, true, _)) => both += 1,
            Some((false, false, _)) | None => neither += 1,
            _ => one += 1,
        }
        println!(
            "{:?}: nodes (still, swaying, count) {nodes:?}; record {}",
            names.get(id).copied().unwrap_or("?"),
            words.join(" ")
        );
    }
    println!(
        "{} records: both nodes {both}, one {one}, neither {neither}; models drawn today with both still and swaying pieces {drawn_both} of {drawn_any}",
        records.len()
    );
    println!(
        "bones named {bones}, found in their models {bones_found}; largest angle {:.1} deg; swaying pieces skinned to the bones {sway_skinned}, rigid under them {sway_rigid_on}, rigid elsewhere {sway_rigid_off}",
        most / m2_engine::wind_sway::DEGREES
    );
    Ok(())
}
