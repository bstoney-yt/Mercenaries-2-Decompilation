//! Times the physics step as placed objects keep coming loose (knocked
//! over by traffic, flattened trees), with every one kept (the port
//! before the disposer's five pools took placed objects) against the
//! 360's pools ([`m2_engine::disposer`]: each comes in by
//! [`pool_for`], the lightest taken away past a pool's cap), headless,
//! on a flat ground. Needs no game data:
//!
//! ```text
//! cargo run --release -p m2-engine --example loosebench -- [seconds] [per second]
//! ```
//!
//! 300 s by default, 6 coming loose a second within 150 m of the eye at
//! the middle, every other one a tree (a 3 m pole, 200 kg) and the rest
//! crates (1 m, 50 kg), each thrown off at a few metres a second. Prints,
//! per mode, the loose bodies kept and awake at the end, and the step's
//! mean and worst milliseconds over the last 30 s. Prints numbers only.

use std::time::Instant;

use m2_engine::disposer::{Admit, Pools, pool_for, seen_size};
use m2_engine::physics::{DebrisId, LoosePiece};
use m2_engine::{CollisionShape, Physics, StaticKey};
use m2_math::glam::{Mat4, Quat, Vec3};

const DT: f32 = 1.0 / 60.0;

/// A small fixed random sequence (the same each run).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 40) as f32) / ((1u64 << 24) as f32)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seconds: f32 = args.first().and_then(|a| a.parse().ok()).unwrap_or(300.0);
    let rate: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(6);
    for pooled in [false, true] {
        run(pooled, seconds, rate);
    }
}

fn run(pooled: bool, seconds: f32, rate: usize) {
    let mut p = Physics::new();
    let half = 1000.0;
    let v = [
        Vec3::new(-half, 0.0, -half),
        Vec3::new(half, 0.0, -half),
        Vec3::new(half, 0.0, half),
        Vec3::new(-half, 0.0, half),
    ];
    let ground = CollisionShape::mesh(&v, &[[0, 1, 2], [0, 2, 3]]).expect("plane");
    p.add_static(StaticKey::Cell(1), &ground, Vec3::ZERO, Quat::IDENTITY);
    let tree = LoosePiece::block(
        None,
        Vec3::new(0.0, 1.5, 0.0),
        Vec3::new(0.15, 1.5, 0.15),
        200.0,
    );
    let crate_ = LoosePiece::block(None, Vec3::ZERO, Vec3::splat(0.5), 50.0);
    let mut rng = Lcg(7);
    let mut pools = Pools::default();
    // Each loose object: its body, and half its size.
    let mut loose: std::collections::HashMap<u32, (DebrisId, f32)> = Default::default();
    let mut next = 0u32;
    let steps = (seconds / DT) as usize;
    let per_second = (1.0 / DT) as usize;
    let tail = steps.saturating_sub(30 * per_second);
    let (mut sum, mut worst, mut n) = (0.0f64, 0.0f64, 0usize);
    let mut refused = 0usize;
    for step in 0..steps {
        let now = step as f32 * DT;
        if step % per_second == 0 {
            if pooled {
                let seen = |k: u32| {
                    let (d, r) = *loose.get(&k)?;
                    let at = p.debris_place(d)?.w_axis.truncate();
                    Some(seen_size(r, at.length()))
                };
                let seen: std::collections::HashMap<u32, f32> =
                    pools.keys().filter_map(|k| Some((k, seen(k)?))).collect();
                pools.update(now, |k| seen.get(&k).copied());
            }
            for _ in 0..rate {
                let is_tree = next.is_multiple_of(2);
                let (piece, r, tonnes) = match is_tree {
                    true => (&tree, 1.5, 0.2),
                    false => (&crate_, 0.87, 0.05),
                };
                let a = rng.next() * std::f32::consts::TAU;
                let d = 10.0 + rng.next() * 140.0;
                let at = Vec3::new(a.cos() * d, 0.6, a.sin() * d);
                if pooled {
                    let seen = seen_size(r, at.length());
                    match pools.admit(pool_for(false, is_tree, tonnes), next, now, seen) {
                        Admit::Refused => {
                            refused += 1;
                            next += 1;
                            continue;
                        }
                        Admit::Disposing(old) => {
                            if let Some((d, _)) = loose.remove(&old) {
                                p.remove_debris(d);
                            }
                        }
                        Admit::Taken => {}
                    }
                }
                let push = Vec3::new(rng.next() - 0.5, 0.0, rng.next() - 0.5) * 8.0
                    + Vec3::Y * (2.0 + rng.next() * 2.0);
                let spin = Vec3::new(rng.next(), rng.next(), rng.next()) * 2.0;
                let d = p.add_debris(piece, Mat4::from_translation(at), push, spin);
                loose.insert(next, (d, r));
                next += 1;
            }
        }
        let t = Instant::now();
        p.step(DT);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        if step >= tail {
            sum += ms;
            worst = worst.max(ms);
            n += 1;
        }
    }
    println!(
        "{}: {} came loose over {seconds:.0} s, {} kept ({} awake), {refused} refused; \
         step over the last 30 s: mean {:.3} ms, worst {:.3} ms",
        if pooled { "360 pools" } else { "all kept" },
        next,
        loose.len(),
        p.debris_awake(),
        sum / n.max(1) as f64,
        worst,
    );
}
