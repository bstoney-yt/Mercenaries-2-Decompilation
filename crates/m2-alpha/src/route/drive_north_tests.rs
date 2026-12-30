//! Ways past the river on PmcCon004's drive north, on the original's own
//! ground and water there: read from the 360's `vz.wad` when the test is run,
//! nothing of it kept here. The places are the bot's logged ones, nights of
//! 2026-12-28 and 2026-12-29.

use std::io::BufReader;

use m2_assets::terrain::TERRAIN_TYPE;
use m2_assets::water::{WATER_TYPE, WaterHeights};
use m2_assets::x360;
use m2_engine::{CollisionShape, StaticKey};
use m2_math::glam::Quat;

use super::*;

/// The terrain cells round the place: each one's name hash and its middle
/// (x, z), from the layer that places them.
const CELLS: [(u32, f32, f32); 4] = [
    (0x9213_8339, -3000.0, -1800.0),
    (0x6d5f_79ba, -2600.0, -1800.0),
    (0x40bd_01c0, -3000.0, -1400.0),
    (0x4718_6f36, -2600.0, -1400.0),
];
/// The sea's level.
const SEA: f32 = -36.0;
/// The road point past the river, up the valley to its west, and the end of
/// the bridge beyond it.
const PAST: (f32, f32) = (-2995.0, -1616.0);
const BRIDGE_END: (f32, f32) = (-2849.0, -1784.0);

fn word(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
}

fn float(b: &[u8], i: usize) -> f32 {
    f32::from_bits(word(b, i))
}

fn short(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

/// A half float's value.
fn half(h: u16) -> f32 {
    let sign = if h & 0x8000 == 0 { 1.0 } else { -1.0 };
    let (exp, part) = (i32::from(h >> 10 & 31), f32::from(h & 1023) / 1024.0);
    sign * match exp {
        0 => part * 2f32.powi(-14),
        _ => (1.0 + part) * 2f32.powi(exp - 15),
    }
}

/// Adds the finest triangles of the terrain cell `asset`, its middle at
/// `middle`, to `vertices` and `triangles`.
fn add_cell(asset: &[u8], middle: Vec3, vertices: &mut Vec<Vec3>, triangles: &mut Vec<[u32; 3]>) {
    let mut patch = Vec3::ZERO;
    let (mut info, mut ranges, mut stride, mut positions) = (&asset[..0], &asset[..0], 0, None);
    let mut in_indices = false;
    // A group's parts come in this order: its counts, its ranges, its
    // vertices, its indices.
    for s in x360::sections(asset).unwrap() {
        let data = s.data.unwrap_or_default();
        match &s.fourcc {
            b"POFF" => patch = Vec3::new(float(data, 0), float(data, 1), float(data, 2)),
            b"INFO" => info = data,
            b"PRMT" => ranges = data,
            b"STRM" => (in_indices, positions) = (false, None),
            b"IBUF" => in_indices = true,
            b"info" if !in_indices => stride = word(data, 1) as usize,
            b"data" if !in_indices => positions = Some(data),
            b"data" => {
                let first_vertex = vertices.len() as u32;
                vertices.extend(positions.unwrap_or_default().chunks_exact(stride).map(|v| {
                    let p = Vec3::new(half(short(v, 0)), half(short(v, 2)), half(short(v, 4)));
                    p + patch + middle
                }));
                // The finest level's ranges: how many, and the first.
                let (count, first) = (word(info, 2) as usize, (word(info, 3) >> 16) as usize);
                for r in ranges.chunks_exact(20).skip(first).take(count) {
                    let start = word(r, 2) as usize;
                    for k in start..start + usize::from(short(r, 12)) {
                        let t = [0, 1, 2].map(|j| short(data, (k + j) * 2));
                        // A strip's end, or one of its empty triangles.
                        if t.contains(&u16::MAX) || t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                            continue;
                        }
                        triangles.push(t.map(|v| first_vertex + u32::from(v)));
                    }
                }
            }
            _ => {}
        }
    }
}

/// The original's ground and water round the river. The bridge is a stand-in:
/// a flat deck between its ends, at the road's height there.
fn place() -> Physics {
    let path = std::env::var("M2_X360_VZ").expect("M2_X360_VZ names the 360's vz.wad");
    let file = BufReader::new(std::fs::File::open(path).unwrap());
    let mut wad = x360::Archive::open(file).unwrap();
    let mut asset = |name: Option<u32>, kind: u32| {
        let block = wad
            .assets
            .iter()
            .find(|a| wad.type_hash(a) == Some(kind) && name.is_none_or(|n| n == a.name_hash))
            .map(|a| usize::from(a.block))
            .expect("the asset is in the archive");
        let block = wad.read_block(block).unwrap();
        x360::block_entries(&block)
            .unwrap()
            .iter()
            .find(|e| e.type_hash == kind && name.is_none_or(|n| n == e.name_hash))
            .map(|e| e.data.to_vec())
            .expect("the asset is in its block")
    };
    let (mut vertices, mut triangles) = (Vec::new(), Vec::new());
    for (name, x, z) in CELLS {
        let cell = asset(Some(name), TERRAIN_TYPE);
        let middle = Vec3::new(x, 0.0, z);
        add_cell(&cell, middle, &mut vertices, &mut triangles);
    }
    let water = asset(None, WATER_TYPE);
    let water = x360::sections(&water)
        .unwrap()
        .iter()
        .find(|s| &s.fourcc == b"watr")
        .and_then(|s| s.data)
        .expect("the water heights");
    let (columns, rows, cell) = (
        word(water, 1) as usize,
        word(water, 2) as usize,
        float(water, 3),
    );
    let half = |n: usize| -(n as f32 - 1.0) * cell / 2.0;
    let first = WaterHeights::HEIGHTS / 4;
    let heights = WaterHeights {
        columns,
        rows,
        cell,
        origin: [half(columns), half(rows)],
        heights: (first..first + columns * rows)
            .map(|i| float(water, i))
            .collect(),
        wet: Vec::new(),
    };

    let mut p = Physics::new();
    let ground = CollisionShape::mesh(&vertices, &triangles).unwrap();
    p.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
    let deck = [
        Vec3::new(-2944.0, 35.0, -1704.0),
        Vec3::new(-2933.0, 35.0, -1693.0),
        Vec3::new(-2842.0, 35.4, -1780.0),
        Vec3::new(-2853.0, 35.4, -1791.0),
    ];
    let deck = CollisionShape::mesh(&deck, &[[0, 1, 2], [0, 2, 3]]).unwrap();
    p.add_static(StaticKey::Cell(2), &deck, Vec3::ZERO, Quat::IDENTITY);
    p.set_water(SEA);
    p.set_inland(std::sync::Arc::new(heights));
    p.step(1.0 / 60.0);
    p
}

fn ground(p: &Physics, x: f32, z: f32) -> f32 {
    let (d, _) = p
        .cast_ray(Vec3::new(x, TOP, z), Vec3::NEG_Y, DEPTH)
        .expect("ground");
    TOP - d
}

/// The way from one place to another, and the deepest water on it, metres.
fn way(p: &Physics, mover: Mover, from: (f32, f32), to: (f32, f32)) -> (Route, f32) {
    let at = |(x, z): (f32, f32)| Vec3::new(x, ground(p, x, z), z);
    let route = Route::plan(p, mover, at(from), at(to), SEA);
    let mut deepest: f32 = 0.0;
    for w in route.points.windows(2) {
        let n = (w[0].distance(w[1]) / 0.5).ceil() as usize;
        for k in 0..=n {
            let q = w[0].lerp(w[1], k as f32 / n.max(1) as f32);
            if let Some(level) = p.water_at(q.x, q.z) {
                deepest = deepest.max(level - ground(p, q.x, q.z));
            }
        }
    }
    (route, deepest)
}

/// Needs the 360's archive: `M2_X360_VZ`, its `vz.wad`.
/// `cargo test -p m2-alpha -- --ignored drive_north`.
#[test]
#[ignore = "needs the 360's vz.wad (M2_X360_VZ)"]
fn the_drive_north_gets_past_the_river() {
    let p = place();
    let car = Mover {
        cell: 4.0,
        steepest: 22f32.to_radians(),
        wades: false,
        skip: None,
        afloat: None,
    };
    let walker = Mover {
        cell: 2.0,
        steepest: 40f32.to_radians(),
        wades: true,
        ..car
    };
    // Where her truck set off from on 2026-12-29, twice: it sank on the way.
    for from in [(-2837.0, -1360.0), (-2825.0, -1333.0)] {
        let (route, deepest) = way(&p, car, from, PAST);
        assert!(
            route.reaches && deepest < FORD,
            "{deepest} m deep: {route:?}"
        );
    }
    let (route, deepest) = way(&p, car, PAST, BRIDGE_END);
    assert!(
        route.reaches && deepest < FORD,
        "{deepest} m deep: {route:?}"
    );
    // Where it was in the water: out of it, and on.
    let (route, _) = way(&p, car, (-2852.0, -1498.0), PAST);
    assert!(route.reaches, "{route:?}");
    // On foot, from where she stood on 2026-12-28 and from the bank she came
    // out at on 2026-12-29: never as deep as she swims.
    for from in [(-2878.0, -1527.0), (-2880.1, -1521.4), (-2807.0, -1486.0)] {
        let (route, deepest) = way(&p, walker, from, BRIDGE_END);
        assert!(
            route.reaches && deepest < crate::player::SWIM_START,
            "{deepest} m deep: {route:?}"
        );
    }
}
