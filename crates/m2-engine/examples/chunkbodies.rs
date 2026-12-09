//! Tallies, over every model in the world archive that breaks into
//! pieces as it is destroyed ([`m2_assets::model::PartStates::chunks`]),
//! how many of those pieces carry a `PHY2` body of their own (a part on
//! the piece's node, or under it, with a body), and those bodies'
//! friction. The 360 sends each piece off as an object of the model's
//! `DebrisTemplate`, whose body is built from the model's own `PHY2`
//! by the common body builder (0x8216C570 to 0x8216A290); this checks how
//! many pieces have one to build.
//!
//! ```text
//! cargo run --release -p m2-engine --example chunkbodies -- "<install dir>"
//! ```
//!
//! Prints counts and hashes only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_assets::physics::Physics as Phy2;
use m2_assets::ucfx::Ucfx;
use m2_engine::Install;

use m2_assets::model::MODEL_TYPE;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: chunkbodies <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let hashes: Vec<u32> = {
        let index = source.archive().index();
        let mut h: Vec<u32> = index
            .assets()
            .iter()
            .filter(|a| index.type_hash(a) == MODEL_TYPE)
            .map(|a| a.name_hash)
            .collect();
        h.sort_unstable();
        h.dedup();
        h
    };
    let (mut models, mut pieces, mut with_body, mut models_all) = (0, 0, 0, 0);
    let mut frictions: BTreeMap<String, usize> = BTreeMap::new();
    let mut examples = Vec::new();
    let mut ratios: Vec<f32> = Vec::new();
    for h in hashes {
        let Ok(data) = source.model(h) else { continue };
        let Ok(model) = data.parse() else { continue };
        let Some(st) = &model.states else { continue };
        let chunks = st.chunks(&model.nodes);
        if chunks.is_empty() {
            continue;
        }
        models += 1;
        let phy2 = Ucfx::parse(&data.base)
            .ok()
            .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec))
            .and_then(|d| Phy2::parse(&d).ok());
        let under = |n: u16, c: u16| {
            let mut at = Some(n);
            for _ in 0..=model.nodes.len() {
                let Some(here) = at else { return false };
                if here == c {
                    return true;
                }
                at = model.nodes.get(usize::from(here)).and_then(|x| x.parent);
            }
            false
        };
        let mut all = true;
        for &c in &chunks {
            pieces += 1;
            let body = phy2.as_ref().and_then(|p| {
                p.parts.iter().find_map(|q| {
                    let b = q.body?;
                    let n = u16::try_from(q.node).ok()?;
                    under(n, c).then(|| p.bodies[b].friction())
                })
            });
            match body {
                Some(f) => {
                    with_body += 1;
                    *frictions.entry(format!("{f:.2}")).or_default() += 1;
                }
                None => {
                    all = false;
                    if examples.len() < 8 {
                        examples.push(format!("{h:08x} node {c}"));
                    }
                }
            }
        }
        if all {
            models_all += 1;
        }
        // The pieces as the port builds them, with and without the
        // model's `PHY2`: how their boxes' sizes compare.
        let raw = Ucfx::parse(&data.base)
            .ok()
            .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec));
        if let (Some(with), Some(without)) = (
            m2_engine::Breakup::of(&model, raw.as_deref(), 0),
            m2_engine::Breakup::of(&model, None, 0),
        ) {
            for (a, b) in with.pieces.pieces.iter().zip(&without.pieces.pieces) {
                let (va, vb) = (a.extent().element_product(), b.extent().element_product());
                if va > 0.0 && vb > 0.0 {
                    ratios.push(va / vb);
                }
            }
        }
    }
    println!(
        "models breaking into pieces {models} ({models_all} with a body on every piece); pieces {pieces}, with a PHY2 body {with_body}"
    );
    println!("their bodies' friction: {frictions:?}");
    println!("pieces without one, e.g. {examples:?}");
    ratios.sort_by(f32::total_cmp);
    let at = |q: f32| ratios[((ratios.len() - 1) as f32 * q) as usize];
    if !ratios.is_empty() {
        println!(
            "box volume, PHY2 shapes over geometry, {} pieces: 10% {:.2}, median {:.2}, 90% {:.2}; differing over 10%: {}",
            ratios.len(),
            at(0.1),
            at(0.5),
            at(0.9),
            ratios.iter().filter(|r| (**r - 1.0).abs() > 0.1).count()
        );
    }
    Ok(())
}
