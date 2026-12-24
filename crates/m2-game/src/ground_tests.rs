//! Points ahead of the camera take the higher of the terrain and the water
//! there (`Pg.FindPointFromCamera`, 0x823374C0; `Pg.SpawnFromCamera`,
//! 0x82336E58).

use m2_engine::Physics;
use m2_engine::physics::{CollisionShape, StaticKey};
use m2_math::glam::{Quat, Vec3};

use crate::api::{Command, Object, Shared, install};
use crate::script::ScriptHost;

/// Where she stands: 3 m up, looking down +z.
const HER: [f32; 3] = [10.0, 3.0, 5.0];

fn setup() -> (ScriptHost, Shared) {
    let host = ScriptHost::new().unwrap();
    let world: Shared = Shared::default();
    {
        let mut w = world.borrow_mut();
        let mut hero = Object::new("Mattias", HER);
        hero.player_controlled = true;
        w.insert(1, hero);
        w.player = Some(1);
    }
    install(host.lua(), &world).unwrap();
    (host, world)
}

/// Adds to `p` a terrain cell 40 m square about (`x`, `z`), its edges at
/// `edge` and its middle at `middle`: a hill or a valley.
fn cell(p: &mut Physics, key: u32, [x, z]: [f32; 2], edge: f32, middle: f32) {
    let v = [
        Vec3::new(x - 20.0, edge, z - 20.0),
        Vec3::new(x + 20.0, edge, z - 20.0),
        Vec3::new(x + 20.0, edge, z + 20.0),
        Vec3::new(x - 20.0, edge, z + 20.0),
        Vec3::new(x, middle, z),
    ];
    let shape = CollisionShape::mesh(&v, &[[0, 4, 1], [1, 4, 2], [2, 4, 3], [3, 4, 0]]).unwrap();
    p.add_static(StaticKey::Cell(key), &shape, Vec3::ZERO, Quat::IDENTITY);
}

/// `Pg.FindPointFromCamera(100, 20)`: 100 m ahead of her, 20 m up.
fn point(host: &ScriptHost) -> [f32; 3] {
    let (x, y, z): (f32, f32, f32) = host
        .lua()
        .load("return Pg.FindPointFromCamera(100, 20)")
        .eval()
        .unwrap();
    [x, y, z]
}

fn assert_point(host: &ScriptHost, y: f32) {
    let got = point(host);
    for (g, w) in got.into_iter().zip([HER[0], y, HER[2] + 100.0]) {
        assert!((g - w).abs() < 1e-2, "{got:?}, want height {y}");
    }
}

/// The point's x and z.
const AT: [f32; 2] = [HER[0], HER[2] + 100.0];

#[test]
fn over_a_hill_the_height_is_over_the_hill() {
    let (host, world) = setup();
    let mut p = Physics::new();
    cell(&mut p, 1, AT, 30.0, 80.0);
    world.borrow_mut().ground = Some(p.ground_snapshot());
    assert_point(&host, 100.0);
    // A spawn there is put at the same height.
    host.lua()
        .load("Pg.SpawnFromCamera('Alouette3', 100, 20)")
        .exec()
        .unwrap();
    let spawned = world.borrow().commands.iter().find_map(|c| match c {
        Command::Spawn { position, .. } => Some(*position),
        _ => None,
    });
    assert!(
        spawned.is_some_and(|at| (at[1] - 100.0).abs() < 1e-2),
        "{spawned:?}"
    );
}

#[test]
fn in_a_valley_the_height_is_below_her() {
    let (host, world) = setup();
    let mut p = Physics::new();
    cell(&mut p, 1, AT, -10.0, -50.0);
    // The sea lies lower still.
    p.set_water(-60.0);
    world.borrow_mut().ground = Some(p.ground_snapshot());
    assert_point(&host, -30.0);
}

#[test]
fn over_open_sea_the_height_is_over_the_water() {
    let (host, world) = setup();
    let want = m2_engine::sea::surface(-36.0, AT[0], AT[1], 0.0) + 20.0;
    // Over the sea bed, the water is higher.
    let mut p = Physics::new();
    cell(&mut p, 1, AT, -90.0, -90.0);
    p.set_water(-36.0);
    world.borrow_mut().ground = Some(p.ground_snapshot());
    assert_point(&host, want);
    // And where only land elsewhere is loaded.
    let mut p = Physics::new();
    cell(&mut p, 1, [500.0, 500.0], 0.0, 0.0);
    p.set_water(-36.0);
    world.borrow_mut().ground = Some(p.ground_snapshot());
    assert_point(&host, want);
}

#[test]
fn with_no_terrain_loaded_the_height_is_over_her_feet() {
    let (host, world) = setup();
    let fallback = HER[1] + 20.0;
    // Never fed.
    assert_point(&host, fallback);
    // Fed before any terrain is in: the sea alone is not taken.
    let mut p = Physics::new();
    p.set_water(-36.0);
    world.borrow_mut().ground = Some(p.ground_snapshot());
    assert_point(&host, fallback);
    // Terrain elsewhere only, and no water: neither is at the point.
    let mut p = Physics::new();
    cell(&mut p, 1, [500.0, 500.0], 70.0, 70.0);
    world.borrow_mut().ground = Some(p.ground_snapshot());
    assert_point(&host, fallback);
}

/// The island's cells are 400 m square: one about the origin holds [`AT`],
/// and one beside it, at (400, 0), does not.
const KNOWN: [(u32, Vec3); 2] = [(1, Vec3::ZERO), (2, Vec3::new(400.0, 0.0, 0.0))];

#[test]
fn over_land_not_yet_loaded_beside_loaded_cells_the_height_is_over_her_feet() {
    let (host, world) = setup();
    let mut p = Physics::new();
    p.set_terrain_cells(KNOWN);
    cell(&mut p, 2, [400.0, 0.0], 80.0, 80.0);
    p.set_water(-36.0);
    world.borrow_mut().ground = Some(p.ground_snapshot());
    assert_point(&host, HER[1] + 20.0);
    // Once it is in, the hill there is taken.
    cell(&mut p, 1, AT, 30.0, 80.0);
    world.borrow_mut().ground = Some(p.ground_snapshot());
    assert_point(&host, 100.0);
}

#[test]
fn past_the_last_cell_the_height_is_over_the_water() {
    let (host, world) = setup();
    let mut p = Physics::new();
    p.set_terrain_cells([KNOWN[1]]);
    cell(&mut p, 2, [400.0, 0.0], 80.0, 80.0);
    p.set_water(-36.0);
    world.borrow_mut().ground = Some(p.ground_snapshot());
    assert_point(
        &host,
        m2_engine::sea::surface(-36.0, AT[0], AT[1], 0.0) + 20.0,
    );
}
