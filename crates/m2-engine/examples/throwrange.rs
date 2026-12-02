//! Each thrown weapon's `GravityScale`, and how far its level throw
//! (from 1.6 m up, at `ThrowAngle`) carries on flat ground under the old
//! 9.81 and under its thrown pull ([`m2_engine::physics::thrown_gravity`]).
//!
//! ```text
//! cargo run --release -p m2-engine --example throwrange -- "<install dir>"
//! ```
use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;
use m2_engine::physics::{GRAVITY, thrown_gravity};

fn range(speed: f32, angle_deg: f32, height: f32, g: f32) -> f32 {
    let a = angle_deg.to_radians();
    let (vx, vy) = (speed * a.cos(), speed * a.sin());
    let t = (vy + (vy * vy + 2.0 * g * height).sqrt()) / g;
    vx * t
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: throwrange <install dir>")?;
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let db_hash = {
        let index = source.archive().index();
        index
            .assets()
            .iter()
            .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
            .map(|a| a.name_hash)
            .ok_or("no template database")?
    };
    let data = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&data)?;
    let arms = m2_engine::weapons::read(&db);
    let mut list: Vec<_> = arms.throwables.values().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    for t in list {
        let speed = t.speed_at(0.0);
        let g = thrown_gravity(t.gravity_scale);
        println!(
            "{:<32} scale {:.2} pull {:.2}  level throw {:.1} m/s at {:.0} deg: {:.1} m before, {:.1} m after",
            t.name,
            t.gravity_scale,
            g,
            speed,
            t.throw_angle,
            range(speed, t.throw_angle, 1.6, GRAVITY),
            range(speed, t.throw_angle, 1.6, g)
        );
    }
    Ok(())
}
