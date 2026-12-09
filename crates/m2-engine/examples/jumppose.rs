//! Measures a hero's jump clips as the 360 poses them and as the port
//! did: where the pelvis and the lowest node (a foot) are through each
//! clip with its root as authored (the 360: the jump's rows are not
//! `Driven`, so the action driver keeps the clip's root, weight 1), and
//! where the feet end up with the pelvis held at standing height instead
//! (the port's old `play_leveled`). Standing height is the pelvis on the
//! standing landing's last frame.
//!
//! ```text
//! cargo run --release -p m2-engine --example jumppose -- "<install dir>" [model hash] [clip,clip,...]
//! ```
//!
//! Defaults: Jennifer, her rifle's take-off (8bb05117), air (0e18b683,
//! 88baf5d1) and landings (f57a8dea, 3c1766b3). Prints hashes and numbers
//! only.

use std::path::Path;

use m2_assets::Clip;
use m2_assets::animation::ANIMATION_TYPE;
use m2_engine::Install;
use m2_engine::anim::{BoundClip, Skeleton};

const JENNIFER: u32 = 0x15d8_9832;
const CLIPS: [u32; 5] = [
    0x8bb0_5117,
    0x0e18_b683,
    0x88ba_f5d1,
    0xf57a_8dea,
    0x3c17_66b3,
];
/// The standing landing, whose last frame gives the standing height.
const STANDING: u32 = 0x3c17_66b3;

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = args
        .first()
        .ok_or("usage: jumppose <install dir> [model] [clips]")?;
    let model = args.get(1).and_then(|s| hex(s)).unwrap_or(JENNIFER);
    let clips: Vec<u32> = args
        .get(2)
        .map(|s| s.split(',').filter_map(hex).collect())
        .unwrap_or_else(|| CLIPS.to_vec());
    let install = Install::find(Path::new(root))?;
    let mut source = install.open_world()?;
    let skeleton = Skeleton::from_nodes(&source.model(model)?.parse()?.nodes);
    let pelvis = skeleton.pelvis().ok_or("no pelvis")?;
    let mut bind = |h: u32| -> Option<BoundClip> {
        let data = source.asset(h, ANIMATION_TYPE).ok()?;
        BoundClip::bind(h, Clip::parse(&data).ok()?, &skeleton)
    };
    // Pelvis and lowest node heights at `t`, the root's horizontal motion
    // taken out as the port does.
    let measure = |c: &BoundClip, t: f32| {
        let mut pose = c.sample(&skeleton, t);
        pose.strip_root_motion(skeleton.root(), c.info.pin);
        let m = skeleton.model_matrices(&pose);
        let low = m.iter().map(|n| n.w_axis.y).fold(f32::INFINITY, f32::min);
        (m[pelvis].w_axis.y, low)
    };
    let standing = bind(STANDING)
        .map(|c| measure(&c, c.info.duration).0)
        .ok_or("no standing landing")?;
    println!("standing pelvis {standing:.2} m");
    println!("clip\tseconds\tt\tpelvis\tfeet (360)\tfeet (leveled)");
    for h in clips {
        let Some(c) = bind(h) else {
            println!("{h:08x}\tdoes not fit");
            continue;
        };
        let d = c.info.duration;
        let mut most: f32 = 0.0;
        for k in 0..=4 {
            let t = d * k as f32 / 4.0;
            let (p, low) = measure(&c, t);
            let leveled = low - (p - standing);
            most = most.max(leveled - low);
            println!("{h:08x}\t{d:.2}\t{t:.2}\t{p:.2}\t{low:.2}\t{leveled:.2}");
        }
        println!("{h:08x}\tmost lift from leveling {most:.2} m");
    }
    Ok(())
}
