//! What colour each marker smoke is in the Xbox 360 disc's archive
//! (read-only; the user's own copy): for each effect template named, the
//! effects its `RedEffectComponent`s name and each emitter's mean colour
//! over its life, weighted by alpha. Prints hashes and those means only.
//!
//! ```text
//! cargo run -p m2-engine --example markersmoke -- <360 vz.wad> [template name]...
//! ```
//!
//! Without names, the smoke designator's script's eight and the port's
//! old `FlareSmoke`.

use std::collections::HashMap;
use std::io::BufReader;

use m2_assets::effect::EFFECT_TYPE;
use m2_assets::layer::TEMPLATE_DB_TYPE;
use m2_assets::{name_hash, x360};

const SMOKES: [&str; 9] = [
    "global_particle_flaresmoke",
    "global_particle_flaresmoke_green",
    "global_particle_flaresmoke_lightblue",
    "global_particle_flaresmoke_yellow",
    "global_particle_flaresmoke_fail",
    "global_particle_flaresmoke_green_fail",
    "global_particle_flaresmoke_lightblue_fail",
    "global_particle_flaresmoke_yellow_fail",
    "FlareSmoke",
];

fn word(d: &[u8], at: usize) -> Option<u32> {
    let b = d.get(at..at + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// A table's groups: the template ids sharing each record.
type Groups<'a> = Vec<(Vec<u32>, &'a [u8])>;

/// Component table `name` of the template database `asset`. The 360 keeps
/// no schema with a table (its `info` is the name's hash, a version, the
/// group count and flags), so the record size is the one that walks
/// exactly to the end of the data.
fn table<'a>(asset: &'a [u8], name: &str) -> Option<Groups<'a>> {
    let s = x360::sections(asset).ok()?;
    let part = |i: usize, cc: &[u8; 4]| {
        s[i + 1..=i + s[i].descendants as usize]
            .iter()
            .find(|p| &p.fourcc == cc)
            .and_then(|p| p.data)
    };
    let (count, data) = (0..s.len())
        .filter(|&i| &s[i].fourcc == b"COMP")
        .find_map(|i| {
            let info = part(i, b"info")?;
            (word(info, 0)? == name_hash(name)).then_some((word(info, 8)?, part(i, b"data")?))
        })?;
    (1..=256).find_map(|record| {
        let (mut at, mut out) = (0, Vec::new());
        for _ in 0..count {
            let k = word(data, at)? as usize;
            let ids = (0..k)
                .map(|i| word(data, at + 4 + 4 * i))
                .collect::<Option<Vec<_>>>()?;
            at += 4 + 4 * k;
            out.push((ids, data.get(at..at + record)?));
            at += record;
        }
        (at == data.len()).then_some(out)
    })
}

/// A `COLR`'s mean red, green and blue, weighted by alpha, and mean alpha.
/// The 360 keeps each key's colour as one big-endian word, alpha first.
fn mean(d: &[u8]) -> [f32; 4] {
    let (mut sum, mut n) = ([0.0f32; 4], 0.0f32);
    for k in d.chunks_exact(8) {
        let [a, r, g, b] = [k[0], k[1], k[2], k[3]].map(f32::from);
        for (s, v) in sum.iter_mut().zip([r * a, g * a, b * a, a]) {
            *s += v;
        }
        n += 1.0;
    }
    let a = sum[3].max(1e-6);
    [sum[0] / a, sum[1] / a, sum[2] / a, sum[3] / n.max(1.0)]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let wad = args
        .next()
        .ok_or("usage: markersmoke <360 vz.wad> [template name]...")?;
    let mut wanted: Vec<String> = args.collect();
    if wanted.is_empty() {
        wanted = SMOKES.map(String::from).to_vec();
    }
    let mut ar = x360::Archive::open(BufReader::new(std::fs::File::open(wad)?))?;
    let mut blocks: Vec<usize> = ar
        .assets
        .iter()
        .filter(|a| matches!(ar.type_hash(a), Some(EFFECT_TYPE | TEMPLATE_DB_TYPE)))
        .map(|a| usize::from(a.block))
        .collect();
    blocks.sort_unstable();
    blocks.dedup();
    let mut colours: HashMap<u32, Vec<[f32; 4]>> = HashMap::new();
    let mut db = Vec::new();

    for b in blocks {
        let data = ar.read_block(b)?;
        for e in x360::block_entries(&data)? {
            if e.type_hash == TEMPLATE_DB_TYPE {
                db = e.data.to_vec();
            } else if e.type_hash == EFFECT_TYPE {
                let means = x360::sections(e.data)?
                    .iter()
                    .filter(|s| &s.fourcc == b"COLR")
                    .map(|s| mean(s.data.unwrap_or_default()))
                    .collect();
                colours.insert(e.name_hash, means);
            }
        }
    }
    let names = table(&db, "Name").ok_or("no Name table")?;
    let red = table(&db, "RedEffectComponent").ok_or("no RedEffectComponent table")?;
    // The record's effect: the word that names one most often.
    let len = red.first().map_or(0, |(_, r)| r.len());
    let named = |at: usize| {
        red.iter()
            .filter(|(_, r)| word(r, at).is_some_and(|h| colours.contains_key(&h)))
            .count()
    };
    let field = (0..len)
        .max_by_key(|&at| named(at))
        .ok_or("empty records")?;
    println!(
        "{} effects; {} RedEffectComponent records, {} name one",
        colours.len(),
        red.len(),
        named(field)
    );
    for name in wanted {
        let hash = name_hash(&name);
        println!("{name} ({hash:08x})");
        let ids: Vec<u32> = names
            .iter()
            .filter(|(_, r)| word(r, 0) == Some(hash))
            .flat_map(|(ids, _)| ids.iter().copied())
            .collect();
        if ids.is_empty() {
            println!("  no template");
        }
        for id in ids {
            for (_, r) in red.iter().filter(|(of, _)| of.contains(&id)) {
                let effect = word(r, field).unwrap_or(0);
                println!("  template {id:08x} shows effect {effect:08x}");
                for (k, [r, g, b, a]) in colours.get(&effect).into_iter().flatten().enumerate() {
                    println!("    emitter {k}: red {r:.0} green {g:.0} blue {b:.0} alpha {a:.0}");
                }
            }
        }
    }
    Ok(())
}
