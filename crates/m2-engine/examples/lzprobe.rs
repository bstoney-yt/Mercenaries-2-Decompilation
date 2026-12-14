//! Runs the landing-zone search (`Ai.TestDropZone`, [`m2_engine::heli_land`])
//! at given points of the island, in the island's own terrain and placed
//! objects, with the soldier delivery's sizes, the upper clearance check
//! meeting trees (as the port had it) and passing through them (as the 360
//! code does), and prints how many spots each finds and what stopped the
//! rest.
//!
//! ```text
//! cargo run --release -p m2-engine --example lzprobe -- "<install dir>" points.csv
//! ```
//!
//! `points.csv`: one `name,x,y,z` per line (more columns are ignored; the
//! last three numbers of a line are its point). Prints numbers and
//! template names only.
//!
//! `LZ_STATES=1` puts up the state layers' objects too (an outpost's
//! buildings). `LZ_THROW=x,y,z` (a capture point) takes each line's point
//! as where she stands, and runs the search from where her smoke lands
//! once she has stepped out under open sky to throw it
//! ([`m2_engine::heli_land::throw_spot`]).

use std::collections::HashMap;
use std::path::Path;

use m2_assets::{model::Model, name_hash, ucfx::Ucfx};
use m2_engine::heli_land::{self, DropZone, LandingSearch, Search};
use m2_engine::heli_pilot::PilotWorld;
use m2_engine::world::{TREE_LABEL, WorldIndex, square_distance, terrain_cell};
use m2_engine::{CollisionShape, Install, Physics, StaticKey};
use m2_math::glam::{Quat, Vec3};

/// How far round a point its terrain and objects are put up, metres.
const REACH: f32 = 80.0;

/// `MrxSupportDesignator.ValidateLandingZone`'s test, for a soldier
/// delivery: inner radius 3, its tolerance 2, searched 20 m out; the outer
/// radius, height max and outer tolerance (plus 8) from the script's
/// `_heliTemplateData` by the helicopter's template: `Ka29b (Full)` (the
/// CH delivery's) 11, 16, 2.5; the `default` 13, 16, 2.5; `MH53J (Full)`
/// 19, 20, 2.5.
fn zones() -> [(&'static str, DropZone); 3] {
    let z = |outer, height_max| DropZone {
        search_radius: 20.0,
        inner_radius: 3.0,
        outer_radius: outer,
        inner_height: 2.0,
        outer_height: 2.5 + 8.0,
        height_max,
        water: false,
        no_height_restriction: false,
    };
    [
        ("Ka29b 11/16", z(11.0, 16.0)),
        ("default 13/16", z(13.0, 16.0)),
        ("MH53J 19/20", z(19.0, 20.0)),
    ]
}

struct Probe<'a> {
    physics: &'a Physics,
    index: &'a WorldIndex,
    /// Whether the upper check passes through trees (the 360's rule).
    past_trees: bool,
    /// What stopped each upper check: a tree or not.
    met_tree: u32,
    met_other: HashMap<String, u32>,
    names: &'a HashMap<StaticKey, String>,
}

impl PilotWorld for Probe<'_> {
    fn ground(&mut self, from: Vec3, to: Vec3) -> Option<Vec3> {
        let d = to - from;
        self.physics
            .cast_ray(from, d.normalize_or_zero(), d.length())
            .map(|(t, _)| from + d.normalize_or_zero() * t)
    }

    fn sweep(&mut self, _: Vec3, _: Quat, _: Vec3, _: Vec3, _: f32) -> f32 {
        1.0
    }

    fn column(&mut self, top: Vec3, down: f32, radius: f32) -> bool {
        self.physics.disc_meets_below(top, down, radius, None)
    }

    fn column_past_trees(&mut self, top: Vec3, down: f32, radius: f32) -> bool {
        let index = self.index;
        let past = self.past_trees;
        let met = self
            .physics
            .disc_meets_below_except(top, down, radius, None, &|k| past && index.is_tree(k));
        if let Some(k) = met {
            match k {
                Some(k) if index.is_tree(k) => self.met_tree += 1,
                Some(k) => {
                    *self
                        .met_other
                        .entry(self.names.get(&k).cloned().unwrap_or_default())
                        .or_default() += 1;
                }
                None => *self.met_other.entry("(body)".into()).or_default() += 1,
            }
        }
        met.is_some()
    }
}

/// A model's collision shape, read once.
fn shape_of<R: std::io::Read + std::io::Seek>(
    shapes: &mut HashMap<u32, Option<CollisionShape>>,
    source: &mut m2_engine::assets::AssetSource<R>,
    model: u32,
) -> Option<CollisionShape> {
    shapes
        .entry(model)
        .or_insert_with(|| {
            let d = source.model(model).ok()?;
            let m = Model::parse(&d.base).ok()?;
            let phy2 = Ucfx::parse(&d.base)
                .ok()
                .and_then(|u| u.top_level(*b"PHY2").map(<[u8]>::to_vec));
            CollisionShape::for_model(&m, phy2.as_deref(), 0)
        })
        .clone()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(root), Some(points)) = (args.next(), args.next()) else {
        eprintln!("usage: lzprobe <install dir> <points.csv>");
        std::process::exit(2);
    };
    assert_eq!(name_hash("tree"), TREE_LABEL, "the label tree's hash");
    let install = Install::find(Path::new(&root))?;
    let mut source = install.open_world()?;
    let index = WorldIndex::build(&mut source)?;
    let trees = (0..index.objects.len())
        .filter(|&i| index.is_tree(StaticKey::Object(i)))
        .count();
    println!(
        "{} templates labelled tree; {trees} of {} placed objects are trees",
        index.template_db.trees.len(),
        index.objects.len()
    );

    let mut shapes: HashMap<u32, Option<CollisionShape>> = HashMap::new();

    let text = std::fs::read_to_string(points)?;
    // (found by rule: meeting trees, past trees), per zone size.
    let mut totals = [[0u32; 2]; 3];
    let mut count = 0;
    let mut ground_far = 0;
    for line in text.lines() {
        let cols: Vec<&str> = line.split(',').collect();
        let nums: Vec<f32> = cols.iter().filter_map(|c| c.trim().parse().ok()).collect();
        let [.., x, y, z] = nums[..] else {
            continue;
        };
        let name = cols.first().copied().unwrap_or("");
        // The search's window starts 3 cells to +z of its target and a
        // test that fails at once is answered there: the target is taken
        // as that much to -z of the point logged.
        // `LZ_THROW=x,y,z` (a capture point): each line's point is where
        // she stands instead, and the search is run from where her smoke
        // would land once she has stepped out under open sky to throw it
        // ([`heli_land::throw_spot`]).
        let throw_by: Option<Vec3> = std::env::var("LZ_THROW").ok().and_then(|v| {
            let n: Vec<f32> = v.split(',').filter_map(|c| c.trim().parse().ok()).collect();
            (n.len() == 3).then(|| Vec3::new(n[0], n[1], n[2]))
        });
        let target = if throw_by.is_some() {
            Vec3::new(x, y, z)
        } else {
            Vec3::new(x, y, z - 9.0)
        };
        let mut physics = Physics::new();
        let mut names: HashMap<StaticKey, String> = HashMap::new();
        for (&h, &c) in &index.cells {
            if square_distance(c, target.x, target.z) > REACH {
                continue;
            }
            if let Ok(mesh) = terrain_cell(&mut source, h, c)
                && let Some(col) = &mesh.collision
            {
                physics.add_static(StaticKey::Cell(h), col, mesh.origin, Quat::IDENTITY);
            }
        }
        for (i, o) in index.objects.iter().enumerate() {
            if (o.position - target).with_y(0.0).length() > REACH {
                continue;
            }
            if let Some(s) = shape_of(&mut shapes, &mut source, o.model) {
                let k = StaticKey::Object(i);
                physics.add_static(k, &s, o.position, o.rotation);
                let t = index.object_template(i);
                names.insert(
                    k,
                    index.template_db.names.get(&t).cloned().unwrap_or_default(),
                );
            }
        }
        if std::env::var_os("LZ_STATES").is_some() {
            for (&e, o) in &index.state_objects {
                if (o.position - target).with_y(0.0).length() > REACH {
                    continue;
                }
                if let Some(s) = shape_of(&mut shapes, &mut source, o.model) {
                    let k = StaticKey::Entity(e);
                    physics.add_static(k, &s, o.position, o.rotation);
                    names.insert(
                        k,
                        format!(
                            "state {}",
                            index
                                .template_db
                                .names
                                .get(&o.template)
                                .cloned()
                                .unwrap_or_default()
                        ),
                    );
                }
            }
        }
        for (j, t) in index.templates.iter().enumerate() {
            let Some(model) = t.model else { continue };
            if (t.position - target).with_y(0.0).length() > REACH {
                continue;
            }
            if let Some(s) = shape_of(&mut shapes, &mut source, model) {
                let k = StaticKey::Member(usize::MAX, j);
                physics.add_static(k, &s, t.position, t.rotation);
                names.insert(k, format!("template {}", t.name));
            }
        }
        physics.step(1.0 / 60.0);
        if let Some(point) = throw_by {
            let mut probe = Probe {
                physics: &physics,
                index: &index,
                past_trees: true,
                met_tree: 0,
                met_other: HashMap::new(),
                names: &names,
            };
            let her = target;
            let mut row = format!(
                "{name}: from {her:.1?} (open sky {}):",
                heli_land::sky_open(&mut probe, her)
            );
            for (zname, zone) in zones() {
                // As she threw it: her smoke 8 m on towards the point.
                let ahead =
                    her + (point - her).with_y(0.0).normalize_or_zero() * heli_land::SMOKE_LANDS;
                // Lying on the floor she stands on (under a roof there,
                // the test's first ray meets the roof).
                let ahead = ahead.with_y(her.y);
                let before = heli_land::test_finds(&mut probe, ahead, &zone).is_some();
                let spot = heli_land::throw_spot(&mut probe, &zone, point.with_y(her.y), her);
                row += &match spot {
                    Some((stand, lands)) => format!(
                        " [{zname}: thrown towards the point {}; stands {:.1} m from her, {:.1} m from the point, lands at {lands:.1?}, test {}]",
                        if before { "found" } else { "failed" },
                        stand.with_y(0.0).distance(her.with_y(0.0)),
                        stand.with_y(0.0).distance(point.with_y(0.0)),
                        if heli_land::test_finds(&mut probe, lands, &zone).is_some() {
                            "found"
                        } else {
                            "failed"
                        }
                    ),
                    None => format!(
                        " [{zname}: thrown towards the point {}; no stand]",
                        if before { "found" } else { "failed" }
                    ),
                };
            }
            println!("{row}");
            continue;
        }
        // The ground there as the test reads it: the first thing down from
        // 1000 m.
        let ground = physics
            .cast_ray(Vec3::new(target.x, 1000.0, target.z), Vec3::NEG_Y, 2000.0)
            .map(|(t, _)| 1000.0 - t);
        let Some(ground) = ground else {
            println!("{name} ({x:.0}, {z:.0}): no ground");
            continue;
        };
        count += 1;
        if (y - ground).abs() > 2.0 {
            ground_far += 1;
        }
        let mut row = format!(
            "{name} ({x:.0}, {y:.1}, {z:.0}) ground {ground:.1}{}:",
            if (y - ground).abs() > 2.0 { " FAR" } else { "" }
        );
        // `LZ_HELI=lox,loy,loz,hix,hiy,hiz,min_altitude,slope,outer` (from
        // `helipilot` with `HP_LAND=1`): the helicopter's own search as
        // `HeliLand` makes it ([`LandingSearch::new`]), from the point.
        if let Some(h) = std::env::var("LZ_HELI").ok().map(|v| {
            v.split(',')
                .filter_map(|c| c.trim().parse::<f32>().ok())
                .collect::<Vec<_>>()
        }) && h.len() == 9
        {
            for past_trees in [false, true] {
                let mut probe = Probe {
                    physics: &physics,
                    index: &index,
                    past_trees,
                    met_tree: 0,
                    met_other: HashMap::new(),
                    names: &names,
                };
                let mut s = LandingSearch::new(
                    target,
                    (Vec3::new(h[0], h[1], h[2]), Vec3::new(h[3], h[4], h[5])),
                    h[6],
                    h[7],
                    h[8],
                );
                let mut out = Search::Looking;
                let mut steps = 0;
                for _ in 0..2000 {
                    steps += 1;
                    out = s.step(&mut probe);
                    if out != Search::Looking {
                        break;
                    }
                }
                let mut other: Vec<_> = probe.met_other.into_iter().collect();
                other.sort_by_key(|o| std::cmp::Reverse(o.1));
                other.truncate(3);
                row += &format!(
                    " [heli {}: {} after {steps} steps, upper met trees {} other {:?}]",
                    if past_trees {
                        "past trees"
                    } else {
                        "meets trees"
                    },
                    match out {
                        Search::Found(p) => format!(
                            "found {:.1} m off at {p:.1}",
                            (p - target).with_y(0.0).length()
                        ),
                        _ => "failed".into(),
                    },
                    probe.met_tree,
                    other
                );
            }
        }
        for (zi, (zname, zone)) in zones().iter().enumerate() {
            for (ri, past_trees) in [false, true].into_iter().enumerate() {
                let mut probe = Probe {
                    physics: &physics,
                    index: &index,
                    past_trees,
                    met_tree: 0,
                    met_other: HashMap::new(),
                    names: &names,
                };
                let mut s = LandingSearch::drop_zone(target.with_y(ground), zone);
                let mut out = Search::Looking;
                for _ in 0..2000 {
                    out = s.step(&mut probe);
                    if out != Search::Looking {
                        break;
                    }
                }
                let found = matches!(out, Search::Found(_));
                totals[zi][ri] += u32::from(found);
                let mut other: Vec<_> = probe.met_other.into_iter().collect();
                other.sort_by_key(|o| std::cmp::Reverse(o.1));
                other.truncate(2);
                row += &format!(
                    " [{zname} {}: {}, upper met trees {} other {:?}]",
                    if past_trees {
                        "past trees"
                    } else {
                        "meets trees"
                    },
                    match out {
                        Search::Found(p) =>
                            format!("found {:.1} m off", (p - target).with_y(0.0).length()),
                        _ => "failed".into(),
                    },
                    probe.met_tree,
                    other
                );
            }
        }
        println!("{row}");
    }
    println!(
        "{count} points ({ground_far} logged more than 2 m off the ground there): \
         found (meeting trees, past trees) with Ka29b sizes {:?}, default {:?}, MH53J {:?}",
        totals[0], totals[1], totals[2]
    );
    Ok(())
}
