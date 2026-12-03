//! Prints each bullet gun's round as the 360 flies it and as the port
//! read it before: its speed from a person's hands (`Velocity` x
//! `HumanBoost`; the old reading capped it at `MaxVelocity`) and its
//! damage at 10, 30, 60 and 100 m (`Projectile_HitTest` 0x82296940's
//! per-metre drop; the old reading took `DamageDropoff` as a share of
//! `Damage` lost over the dropoff range).
//!
//! ```text
//! cargo run --release -p m2-engine --example rounddrop -- "<install dir>"
//! ```
//!
//! Prints numbers and template names only.

use std::collections::BTreeMap;
use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;
use m2_engine::weapons::{Ammo, Flight};

/// The port's reading before round 84's change.
fn old_damage(a: &Ammo, d: f32) -> f32 {
    let (near, far) = a.falloff;
    if far <= near || d <= near {
        return a.damage;
    }
    let t = ((d - near) / (far - near)).clamp(0.0, 1.0);
    (a.damage * (1.0 - a.dropoff.clamp(0.0, 1.0) * t)).max(a.damage_min.min(a.damage))
}

fn old_speed(a: &Ammo) -> f32 {
    let v = a.velocity * a.human_boost.max(1.0);
    if a.max_velocity > 0.0 {
        v.min(a.max_velocity)
    } else {
        v
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::args()
        .nth(1)
        .ok_or("usage: rounddrop <install dir>")?;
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
    let mut rows: BTreeMap<String, String> = BTreeMap::new();
    for w in arms.weapons.values() {
        if w.flight() != Flight::Round {
            continue;
        }
        let a = &w.ammo;
        let at = |f: &dyn Fn(f32) -> f32| {
            [10.0, 30.0, 60.0, 100.0]
                .map(|d| format!("{:.2}", f(d)))
                .join("/")
        };
        rows.insert(
            w.name.clone(),
            format!(
                "{:.0}\t{:.0}\t{:.1}\t{:.1}\t{:.0}\t{:.0}\t{:.2}\t{}\t{}",
                old_speed(a),
                a.human_speed(),
                a.damage,
                a.damage_min,
                a.falloff.0,
                a.falloff.1,
                a.dropoff,
                at(&|d| old_damage(a, d)),
                at(&|d| a.damage_at(d)),
            ),
        );
    }
    println!(
        "gun\tspeed before\tafter\tdamage\tminimum\tstart\tstop\tdropoff\tdamage 10/30/60/100 m before\tafter"
    );
    for (name, row) in rows {
        println!("{name}\t{row}");
    }
    Ok(())
}
