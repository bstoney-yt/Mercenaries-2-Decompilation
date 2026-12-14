//! Foot slide of moving clips (GAPS A2 item 7): how fast the planted foot
//! moves over the ground, as a share of the clip's own travel.
//!
//! ```text
//! cargo run --release -p m2-engine --example footslide -- "<install dir>" <model>:<clip>,<clip>... [...]
//! ```
//!
//! The alpha moves a walking character at its speed and plays the gait
//! clip at `speed / clip speed` (from the 360 code, `scene::gait_rate`),
//! so a foot's ground speed is the clip's own foot speed (the sampled
//! pose carries the root's travel) times that rate. The share printed, contact foot speed over
//! clip speed, is therefore the slide at any speed: 0 is a foot that
//! stays put, 1 a foot that moves as fast as the body.
//!
//! The planted foot on each sample is the lowest node; it counts as in
//! contact within [`CONTACT`] of the lowest it gets over the clip
//! (invented thresholds). Prints hashes and numbers only.

use std::path::Path;

use m2_assets::animation::{ANIMATION_TYPE, Clip};
use m2_engine::Install;
use m2_engine::anim::{BoundClip, Skeleton};
use m2_math::glam::Vec3;

/// Samples per second.
const RATE: f32 = 240.0;
/// How far above its lowest a foot still counts as planted, metres.
const CONTACT: f32 = 0.02;

fn hex(s: &str) -> Result<u32, std::num::ParseIntError> {
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16)
}

/// Mean horizontal speed of the planted foot, m/s, and the share of the
/// samples planted.
fn slide(skeleton: &Skeleton, clip: &BoundClip) -> (f32, f32, f32) {
    let d = clip.info.duration;
    let steps = ((d * RATE) as usize).max(2);
    let dt = d / steps as f32;
    // The pose carries the root's travel (measured: adding it again
    // doubles a planted foot's speed).
    let at = |t: f32| -> Vec<Vec3> {
        skeleton
            .model_matrices(&clip.sample(skeleton, t))
            .iter()
            .map(|m| m.transform_point3(Vec3::ZERO))
            .collect()
    };
    let frames: Vec<Vec<Vec3>> = (0..=steps).map(|i| at(i as f32 * dt)).collect();
    // Feet only: not the root, nor a node hung straight off it (the
    // ground helpers that travel with the body).
    let foot = |i: usize| match skeleton.parents[i] {
        None => false,
        Some(p) => skeleton.parents[p].is_some(),
    };
    let lowest = |f: &[Vec3]| {
        f.iter()
            .enumerate()
            .filter(|(i, _)| foot(*i))
            .min_by(|a, b| a.1.y.total_cmp(&b.1.y))
            .map(|(i, p)| (i, *p))
            .expect("nodes")
    };
    let floor = frames
        .iter()
        .map(|f| lowest(f).1.y)
        .fold(f32::INFINITY, f32::min);
    let (mut sum, mut n) = (0.0, 0);
    for w in frames.windows(2) {
        let (i, p) = lowest(&w[0]);
        if p.y > floor + CONTACT {
            continue;
        }
        let q = w[1][i];
        sum += Vec3::new(q.x - p.x, 0.0, q.z - p.z).length() / dt;
        n += 1;
    }
    let planted = n as f32 / steps as f32;
    (if n > 0 { sum / n as f32 } else { 0.0 }, planted, floor)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = args
        .first()
        .ok_or("usage: footslide <install dir> <model>:<clip>,<clip>...")?;
    let install = Install::find(Path::new(root))?;
    let mut source = install.open_world()?;
    println!("model\tclip\tspeed m/s\tplanted\tfoot m/s\tslide share\tlowest node m");
    for group in &args[1..] {
        let (model, clips) = group.split_once(':').ok_or("want <model>:<clips>")?;
        let model = hex(model)?;
        let skeleton = Skeleton::from_nodes(&source.model(model)?.parse()?.nodes);
        for c in clips.split(',') {
            let hash = hex(c)?;
            let data = source.asset(hash, ANIMATION_TYPE)?;
            let Some(bound) = BoundClip::bind(hash, Clip::parse(&data)?, &skeleton) else {
                println!("{model:08x}\t{hash:08x}\tdoes not fit");
                continue;
            };
            let (foot, planted, floor) = slide(&skeleton, &bound);
            let speed = bound.info.speed;
            println!(
                "{model:08x}\t{hash:08x}\t{speed:.2}\t{planted:.2}\t{foot:.3}\t{:.3}\t{floor:.3}",
                if speed > 0.1 { foot / speed } else { 0.0 }
            );
        }
    }
    Ok(())
}
