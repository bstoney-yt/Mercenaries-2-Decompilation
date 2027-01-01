//! The decal tables and refusals as they are read from an archive, here one
//! made up of the four assets that hold them.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use m2_assets::layer::TEMPLATE_DB_TYPE;
use m2_assets::name_hash;
use m2_engine::decals::{DECAL_TABLE_TYPE, texture_for};
use m2_engine::tuning::DAMAGE_TABLE_TYPE;
use m2_engine::{AssetSource, Templates};

fn le(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// One component of a template database: a field a name, each a word.
fn component(name: &str, fields: &[&str], count: u32, data: &[u32]) -> Vec<([u8; 4], Vec<u8>)> {
    let mut info = [name.as_bytes(), &[0]].concat();
    info.extend(le(&[name_hash(name), 1, count, 0]));
    let mut schema = le(&[fields.len() as u32, 4 * fields.len() as u32]);
    for (i, f) in fields.iter().enumerate() {
        schema.extend(le(&[5, name_hash(f), 0, 4 * i as u32]));
    }
    vec![(*b"info", info), (*b"schm", schema), (*b"data", le(data))]
}

/// A template database of `components`.
fn template_db(components: &[Vec<([u8; 4], Vec<u8>)>]) -> Vec<u8> {
    let (mut records, mut data, mut count) = (Vec::new(), Vec::new(), 0);
    let mut leaf = |records: &mut Vec<u8>, tag: &[u8; 4], bytes: &[u8], after: usize| {
        records.extend(tag);
        records.extend(le(&[
            data.len() as u32,
            bytes.len() as u32,
            after as u32,
            0,
        ]));
        data.extend(bytes);
        count += 1;
    };
    let n = components.len();
    leaf(&mut records, b"CHDR", &le(&[0x0038_0000, n as u32]), n + 2);
    leaf(&mut records, b"enum", &le(&[0]), n + 1);
    leaf(&mut records, b"UNIQ", &le(&[0]), n);
    for (i, c) in components.iter().enumerate() {
        records.extend(b"COMP");
        records.extend(le(&[u32::MAX, 0, (n - 1 - i) as u32, c.len() as u32]));
        for (k, (tag, bytes)) in c.iter().enumerate() {
            leaf(&mut records, tag, bytes, c.len() - 1 - k);
        }
    }
    let count = count + n as u32;
    let head = le(&[0x14 + 20 * count, 0, 0, count]);
    [&b"UCFX"[..], &head, &records, &data, b"CSUM\0\0\0\0"].concat()
}

/// A surface-by-damage table of `kind` whose one cell with a decal, for a
/// bullet on concrete, names `decal`.
fn decal_keys(kind: u32, decal: u32) -> Vec<u8> {
    let mut d = vec![0; 0x44];
    let [generic, concrete, any, bullet] = ["GENERIC", "CONCRETE", "Any", "Bullet"].map(name_hash);
    d.extend(le(&[kind, 2, 2, generic, concrete, any, bullet]));
    for cell in [0, 0, 0, decal] {
        d.extend(le(&[cell, 0, 0, 0, 0]));
    }
    d
}

/// An archive of one block holding `assets` (name, type, data).
fn archive(assets: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    const SECTOR: usize = m2_assets::wad::SECTOR_SIZE as usize;
    let mut block = le(&[assets.len() as u32]);
    for (name, ty, data) in assets {
        block.extend(le(&[*name, *ty, 0, data.len() as u32]));
    }
    for (.., data) in assets {
        block.extend(data);
    }
    // One stored segment.
    let len = block.len() as u32;
    let mut stored = [
        &b"sges"[..],
        &le(&[0x1_0004, len, 0x20 + len, len | (len << 16), 0x20]),
    ]
    .concat();
    stored.resize(0x20, 0);
    stored.extend(&block);
    stored.resize(stored.len().next_multiple_of(SECTOR), 0);

    let n = assets.len() as u32;
    let path = b"test.block\0";
    let (index, table) = (0x48 + 4 * n, 0x48 + 4 * n + 12);
    let paths = table + 16 * n;
    let mut f = [&b"FFCS"[..], &le(&[2, 7])].concat();
    for (tag, at, count) in [
        (b"INDX", index, 1),
        (b"DATA", SECTOR as u32, n),
        (b"CSUM", 0, 0),
        (b"ASET", table, n),
        (b"PTHS", paths, 1),
    ] {
        f.extend(tag);
        f.extend(le(&[at, count]));
    }
    f.extend(assets.iter().flat_map(|a| a.1.to_le_bytes()));
    let sectors = (stored.len() / SECTOR) as u32;
    f.extend(le(&[1, sectors, sectors | 0x8000_0000]));
    for (i, (name, ..)) in assets.iter().enumerate() {
        f.extend(le(&[*name, u32::MAX, 0xffff, i as u32]));
    }
    f.extend(path);
    f.resize(SECTOR, 0);
    f.extend(stored);
    f
}

/// A hit that harms is marked from the table of kind 5, one that does not
/// from that of kind 6, whichever stands first in the archive, and the
/// objects that take no marks, or none of a round's, are known.
#[test]
fn the_decal_tables_and_refusals_come_from_the_archive() {
    let [rocket, bullet, concrete] = ["Rocket", "Bullet", "CONCRETE"].map(name_hash);
    let db = template_db(&[
        component("DisableDecals", &["Name"], 1, &[1, 77, 0]),
        component(
            "DisableDamageEffect",
            &["Name", "DisableDecal", "Strict"],
            2,
            &[2, 78, 79, rocket, 1, 0, 1, 80, bullet, 0, 0],
        ),
    ]);
    // Two records, 50 and 60, of textures 500 and 600.
    let mut decals = b"DECL".to_vec();
    decals.extend(le(&[0, 0, 0, 0, 2 << 16]));
    decals.extend(le(&[50, 0, 0, 0, 500, 0, 0, 0, 0]));
    decals.extend(le(&[60, 0, 0, 0, 600, 0, 0, 0, 0]));
    let tables = [(5, 50), (6, 60)].map(|(k, d)| (100 + k, DAMAGE_TABLE_TYPE, decal_keys(k, d)));
    for turned in [false, true] {
        let mut assets = tables.to_vec();
        if turned {
            assets.reverse();
        }
        assets.push((1, TEMPLATE_DB_TYPE, db.clone()));
        assets.push((2, DECAL_TABLE_TYPE, decals.clone()));
        let mut source = AssetSource::new(Cursor::new(archive(&assets))).expect("an archive");
        let (t, _) = Templates::read(&mut source, &HashSet::new());
        let table = t.decal_table.as_ref().expect("the decal table");
        let by_kind = HashMap::from([(5, &t.decal_keys), (6, &t.harmless_decal_keys)]);
        for (kind, texture) in [(5, 500), (6, 600)] {
            let keys = by_kind[&kind].as_ref().expect("its key table");
            assert_eq!(keys.kind, kind);
            assert_eq!(texture_for(keys, table, concrete, bullet), Some(texture));
        }
        assert_eq!(t.no_decals, HashSet::from([77]));
        assert_eq!(t.undecaled, HashSet::from([(78, rocket), (79, rocket)]));
    }
}
