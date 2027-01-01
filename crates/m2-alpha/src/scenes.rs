//! `--scenes <file>`: several offscreen check scenes in one launch, one
//! after another in one loaded world, for the game-check runner
//! (`m2-nightly`, `docs/game-check.md`).
//!
//! Each line of the file is one scene: its name, then the arguments it
//! would have had on its own (`--spawn 2800,-1100 --prop-bodies-check
//! --screenshot out.ppm`; double quotes group). The arguments given
//! beside `--scenes` (`--install`, `--gpu`) go to every scene.
//!
//! Only free-roam scenes share a world: an offscreen picture of the
//! island, with no mission scripts, save, co-op, front end, bench or
//! model showcase, and the same size, hero and world settings as the
//! first such scene. Every other scene is named in a `scene: skipped`
//! line at the start and left for a launch of its own.
//!
//! Between scenes she is put down at the next one's `--spawn` (or back at
//! the start point), as the cheat menu's teleport puts her down, and the
//! scene waits for the island about her as a launch does. What an earlier
//! scene did to the world stays done, so the runner runs a scene that
//! fails after another again in a launch of its own. A scene that leaves
//! her in a vehicle, down, or without a body ends the launch: the scenes
//! not yet begun are named in `scene: skipped` lines.
//!
//! The lines the runner reads (standard error): `scene: begin <name>`,
//! `scene: end <name>` and `scene: skipped <name>: <why>`.
//!
//! Provenance: tooling for running checks (invented); nothing here is a
//! game rule.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use m2_math::glam::Vec3;

use crate::game::Game;
use crate::{Config, Install, Mode, Options};

/// The file `--scenes` names, if the arguments have it.
pub fn file_arg(args: &[String]) -> Option<PathBuf> {
    let i = args.iter().position(|a| a == "--scenes")?;
    args.get(i + 1).map(PathBuf::from)
}

/// The arguments without `--scenes <file>`: every scene's.
fn common_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--scenes" {
            it.next();
        } else {
            out.push(a.clone());
        }
    }
    out
}

/// Splits on whitespace; double quotes group (and are dropped), as the
/// runner's block does.
pub fn split(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// The scenes of a file: (name, arguments) per line that is not empty or
/// a `#` comment.
pub fn parse_file(text: &str) -> Vec<(String, Vec<String>)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut words = split(l).into_iter();
            let name = words.next()?;
            Some((name, words.collect()))
        })
        .collect()
}

/// Why a scene can't be one of several in a world, if it can't: it is not
/// a plain offscreen picture of the free-roam island.
fn own_launch(o: &Options) -> Option<&'static str> {
    let special = [
        (o.screenshot.is_none(), "no --screenshot"),
        (
            o.mission || o.autoplay || o.alpha,
            "it runs the mission scripts",
        ),
        (o.skip_to.is_some(), "it runs the mission scripts"),
        (o.load.is_some() || o.load_path.is_some(), "it loads a save"),
        (
            o.save_to.is_some() || o.save_check.is_some() || o.load_check,
            "it saves",
        ),
        (o.coop.is_some(), "it is co-op"),
        (o.front_end || o.to_front_end, "it shows the front end"),
        (o.bench.is_some(), "it is a bench"),
        (!o.models.is_empty(), "it shows models"),
        (o.fly, "it flies the camera"),
        (o.old_fx, "it turns the effects off for good"),
        (o.record.is_some(), "it records"),
        (
            o.pipelines_check || o.pipeline_warm_check,
            "it checks the pipelines of a launch",
        ),
        (
            o.log_check
                || o.quit_limit_check.is_some()
                || o.restart_check
                || o.survival_check
                || o.ragdoll_check
                || o.sea_check
                || o.combat_music_check
                || o.knockdown_check
                || o.beam_check
                || o.round_check
                || o.spray_check
                || o.soldier_round_check
                || o.crew_gun_check
                || o.mounted_gun_check
                || o.vehicle_round_check
                || o.gunner_wander_check
                || o.coupled_guns_check
                || o.binocular_check
                || o.gunship_pilot_check
                || o.back_blast_check
                || o.camera_check.is_some()
                || o.write_config,
            "it needs no world",
        ),
    ];
    special.iter().find(|(is, _)| *is).map(|(_, why)| *why)
}

/// Whether two scenes ask for the same world and picture.
fn same_world(a: &Options, b: &Options) -> bool {
    a.config_path == b.config_path
        && a.install == b.install
        && a.hero == b.hero
        && a.size == b.size
        && a.sea == b.sea
        && a.gpu == b.gpu
        && a.double_sided == b.double_sided
        && a.parked_settle_check == b.parked_settle_check
        && a.smarter_ai == b.smarter_ai
        && a.photo_mode == b.photo_mode
        && a.hands_grip == b.hands_grip
        && a.pad == b.pad
        && a.pipeline_cache_dir == b.pipeline_cache_dir
}

/// Which scenes share the launch's world, and why each other one does
/// not: the first that can share sets the world, and the rest must ask
/// for the same one.
fn plan(scenes: &[Options]) -> Vec<Result<(), &'static str>> {
    let base = scenes.iter().position(|o| own_launch(o).is_none());
    scenes
        .iter()
        .map(|o| match (own_launch(o), base) {
            (Some(why), _) => Err(why),
            (None, Some(b)) if same_world(&scenes[b], o) => Ok(()),
            _ => Err("it asks for another world than the first scene's"),
        })
        .collect()
}

/// Whether the world can take another scene: she is on foot and up.
fn reusable(game: &Game) -> Result<(), &'static str> {
    let Some(p) = game.scene.player.as_ref() else {
        return Err("she has no body");
    };
    if !game.on_foot || p.driving.is_some() {
        return Err("the scene before left her in a vehicle");
    }
    if p.down {
        return Err("the scene before left her down");
    }
    Ok(())
}

/// Puts her down above (x, z), as a launch with `--spawn` starts her.
fn put_down(game: &mut Game, (x, z): (f32, f32)) {
    let Some(y) = game
        .scene
        .world
        .as_ref()
        .map(|w| w.index.rough_height(x, z) + 40.0)
    else {
        return;
    };
    game.teleported();
    if let Some(p) = game.scene.player.as_mut() {
        p.drop_at(Vec3::new(x, y, z));
        p.yaw = 0.0;
    }
}

/// The config a scene's own launch would use (the part of it a free-roam
/// offscreen scene reads).
fn config_for(o: &Options) -> anyhow::Result<Config> {
    let config_path = o.config_path.clone().unwrap_or_else(Config::default_path);
    let mut config = Config::load(&config_path)?;
    crate::warmup::set_dir(o.pipeline_cache_dir.clone().unwrap_or_else(|| {
        config_path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    }));
    if let Some(hero) = o.hero {
        config.hero = hero;
    }
    if let Some(install) = &o.install {
        config.install = Some(install.clone());
    }
    if let Some((w, h)) = o.size {
        config.window.width = w;
        config.window.height = h;
    }
    if let Some(sea) = o.sea {
        config.world.sea_level = sea;
    }
    config.enhanced.smarter_ai.enabled |= o.smarter_ai;
    config.enhanced.photo_mode |= o.photo_mode;
    Ok(config)
}

/// Runs the file's scenes that can share a world, in its order.
pub fn run(args: &[String], file: &Path) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(file).with_context(|| file.display().to_string())?;
    let common = common_args(args);
    let mut names = Vec::new();
    let mut all = Vec::new();
    for (name, own) in parse_file(&text) {
        let mut a = common.clone();
        a.extend(own);
        all.push(crate::parse_args(&a).with_context(|| format!("scene {name}"))?);
        names.push(name);
    }
    let plan = plan(&all);
    for (name, p) in names.iter().zip(&plan) {
        if let Err(why) = p {
            eprintln!("scene: skipped {name}: {why}");
        }
    }
    let shared: Vec<usize> = (0..all.len()).filter(|&i| plan[i].is_ok()).collect();
    let Some(&first) = shared.first() else {
        return Ok(());
    };
    let base = &all[first];
    if let Some(g) = &base.gpu {
        m2_render::gpu::pick::set_choice(g);
    }
    crate::combat::use_attach_frame(!base.hands_grip);
    crate::gamehud::force_pad(base.pad);
    let config = config_for(base)?;
    let dir = config
        .install
        .as_ref()
        .context("--scenes needs the game (--install)")?;
    let install = Install::find(dir)?;
    let mode = Mode::Island(base.spawn);
    let (mut backend, mut game) = crate::screenshot_open(&config, Some(&install), &mode, base)?;
    // Where a scene with no --spawn starts her: where this launch did.
    let home = (game.scene.focus.0.x, game.scene.focus.0.z);
    for (n, &i) in shared.iter().enumerate() {
        let (name, o) = (&names[i], &all[i]);
        if n > 0 {
            if let Err(why) = reusable(&game) {
                for &j in &shared[n..] {
                    eprintln!("scene: skipped {}: {why}", names[j]);
                }
                break;
            }
            put_down(&mut game, o.spawn.unwrap_or(home));
        }
        eprintln!("scene: begin {name}");
        let Some(out) = &o.screenshot else { continue };
        let mode = Mode::Island(o.spawn);
        let ran = crate::screenshot_scene(
            &mut backend,
            &mut game,
            &config,
            Some(&install),
            &mode,
            o,
            out,
        );
        if let Err(e) = ran {
            // The world may be half way through anything: the rest need
            // their own launch.
            eprintln!("scene: failed {name}: {e:#}");
            for &j in &shared[n + 1..] {
                eprintln!(
                    "scene: skipped {}: the scene before ended in an error",
                    names[j]
                );
            }
            return Err(e);
        }
        eprintln!("scene: end {name}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(args: &str) -> Options {
        crate::parse_args(&split(args)).unwrap()
    }

    #[test]
    fn a_scene_file_gives_names_and_arguments() {
        let s = parse_file(
            "# two scenes\n\nlow-box --spawn 2800,-1100 --screenshot \"C:\\out dir\\a.ppm\"\nroof --roof-check\n",
        );
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].0, "low-box");
        assert_eq!(
            s[0].1,
            [
                "--spawn",
                "2800,-1100",
                "--screenshot",
                "C:\\out dir\\a.ppm"
            ]
        );
        assert_eq!(s[1], ("roof".to_string(), vec!["--roof-check".to_string()]));
    }

    #[test]
    fn the_scenes_argument_is_taken_out_of_every_scenes_own() {
        let args: Vec<String> = split("--install C:\\g --scenes s.txt --gpu 0");
        assert_eq!(file_arg(&args), Some(PathBuf::from("s.txt")));
        assert_eq!(common_args(&args), ["--install", "C:\\g", "--gpu", "0"]);
        assert_eq!(file_arg(&split("--install x")), None);
    }

    #[test]
    fn only_free_roam_pictures_of_one_world_share_a_launch() {
        let scenes = [
            options("--mission --screenshot a.ppm --size 640x360"),
            options("--spawn 1,2 --prop-bodies-check --screenshot b.ppm --size 640x360"),
            options("--drive --screenshot c.ppm --size 640x360"),
            options("--drive --screenshot d.ppm --size 1280x720"),
            options("--drive"),
            options("--bench 10 --screenshot e.ppm --size 640x360"),
        ];
        let p = plan(&scenes);
        assert_eq!(p[0], Err("it runs the mission scripts"));
        assert_eq!(p[1], Ok(()));
        assert_eq!(p[2], Ok(()));
        assert_eq!(
            p[3],
            Err("it asks for another world than the first scene's")
        );
        assert_eq!(p[4], Err("no --screenshot"));
        assert_eq!(p[5], Err("it is a bench"));
    }
}
