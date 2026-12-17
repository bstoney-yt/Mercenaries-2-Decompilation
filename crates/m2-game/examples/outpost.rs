//! Plays an outpost capture headless from your own installation, as the
//! game's scripts run it once friendly soldiers stand by the outpost's
//! capture point, and reports whether the outpost is taken.
//!
//! ```text
//! cargo run -p m2-game --example outpost -- <vz.wad> <contract> <capture point>
//!     [--soldier <template>] [--count n] [--seconds n] [--walk s] [--off m]
//! ```
//!
//! The story is skipped to `<contract>` (`OilCon050`) as `m2-alpha
//! --skip-to` does. Once its capture point (`OilJob001_CapturePt1`) is in
//! the world she is put on it, and `--count` soldiers of `--soldier`
//! (default `OC Soldier`, 4) are made `--off` m (default 20) from it, as a landed delivery's
//! riders stand once out. The game's side of the scripts' orders is played
//! as the alpha plays it: a soldier the outpost sends to its point
//! (`Ai.Goal MoveTo`, `Outpost.IssueCommand`) is there `--walk` seconds
//! later (default 4) and its goal is done (`Mission::arrived`, the alpha's
//! route end). An outpost's health is how many rushers it takes
//! (`HealthChange` -1 each): AllCon052's takes 6, so `--count 8` there.
//! With `--falls n` the first `n` soldiers sent die on the way (as one of
//! ChiCon051's second delivery fell from the roof it landed on): the
//! outpost must then send the others. With `--dead n` the first `n` made
//! are killed where they stand before any is sent (AllCon053's earlier
//! deliveries): the outpost must not wait for them.
//!
//! One line per order and goal done, then `RESULT PASS` once the outpost
//! is captured (`Outpost.Captured` deletes it, and the objective's
//! `CompletePart` takes its display down), else `RESULT FAIL` with the
//! outposts' health and attackers.

use std::fs::File;
use std::io::BufReader;
use std::process::ExitCode;

use m2_assets::WadArchive;
use m2_game::api::Command;
use m2_game::mission::{GameData, Mission};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<bool> {
    let [wad, contract, point, rest @ ..] = args else {
        return Err("usage: outpost <vz.wad> <contract> <capture point> [options]".into());
    };
    let (mut soldier, mut count, mut seconds, mut walk, mut off) =
        ("OC Soldier".to_owned(), 4usize, 300.0f64, 4.0f64, 20.0f64);
    let mut falls = 0usize;
    let mut dead = 0usize;
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--soldier" => soldier = value()?.clone(),
            "--count" => count = value()?.parse()?,
            "--seconds" => seconds = value()?.parse()?,
            "--walk" => walk = value()?.parse()?,
            "--off" => off = value()?.parse()?,
            "--falls" => falls = value()?.parse()?,
            "--dead" => dead = value()?.parse()?,
            _ => return Err(format!("unknown option {a}").into()),
        }
    }
    let mut archive = WadArchive::open(BufReader::new(File::open(wad)?))?;
    let data = GameData::read(&mut archive)?;
    let mut mission = Mission::new(data, "Mattias", [0.0, 0.0, 0.0])?;
    mission.set_skip_mission(contract, false);
    mission.start();
    let step = 0.25;
    let mut soldiers: Vec<u32> = Vec::new();
    // Soldiers on their way, and when they are there.
    let mut walking: Vec<(u32, f64, [f32; 3])> = Vec::new();
    let mut captured = false;
    while mission.now() < seconds && !captured {
        mission.tick(step);
        let now = mission.now();
        for line in mission.take_log() {
            if line.contains("@@@@") || line.contains("error") {
                println!("t={now:.1} {}", line.trim());
            }
            // The outpost deletes itself once captured; its objective's
            // display goes as `CompletePart` removes the target.
            if line.contains("REMOVING DISPLAY FOR OBJECTIVE \"Outpost\"") {
                captured = true;
            }
        }
        let at = {
            let w = mission.world().borrow();
            w.by_name(point)
                .and_then(|g| w.objects.get(&g).map(|o| *o.position))
        };
        if soldiers.is_empty()
            && let Some(at) = at
        {
            mission.put_player(at);
            let made: Vec<u32> = mission
                .lua()
                .load(format!(
                    "local out = {{}}
                    for k = 1, {count} do
                        local a = 6.2832 * k / {count}
                        out[k] = Pg.Spawn({soldier:?}, {x} + {off} * math.cos(a), {y},
                            {z} + {off} * math.sin(a), 0)
                    end
                    return out",
                    x = at[0],
                    y = at[1],
                    z = at[2]
                ))
                .eval::<Vec<mlua::Value>>()?
                .iter()
                .filter_map(m2_game::events::as_guid)
                .collect();
            println!(
                "t={now:.1} {point} at {at:.1?}: she stands on it; {} {soldier} made {off} m off",
                made.len()
            );
            if made.is_empty() {
                return Err(format!("no template {soldier}").into());
            }
            for &g in made.iter().take(dead) {
                mission.kill(g);
                println!("t={now:.1} {g:#x} lies dead by the outpost");
            }
            soldiers = made;
        }
        for c in mission.take_commands() {
            match c {
                Command::Goal {
                    guid,
                    goal,
                    target: Some(to),
                    ..
                } if goal == "MoveTo" && soldiers.contains(&guid) => {
                    let to_at = mission
                        .world()
                        .borrow()
                        .objects
                        .get(&to)
                        .map(|o| *o.position);
                    println!("t={now:.1} {guid:#x} sent to {to:#x} ({goal})");
                    if mission
                        .world()
                        .borrow()
                        .objects
                        .get(&guid)
                        .is_some_and(|o| !o.alive)
                    {
                        continue;
                    }
                    if falls > 0 {
                        falls -= 1;
                        mission.kill(guid);
                        println!("t={now:.1} {guid:#x} dies of a fall on the way");
                        continue;
                    }
                    if let Some(to_at) = to_at {
                        walking.retain(|w| w.0 != guid);
                        walking.push((guid, now + walk, to_at));
                    }
                }
                Command::Remove(g) | Command::Kill(g) if soldiers.contains(&g) => {
                    println!("t={now:.1} {c:?}");
                }
                _ => {}
            }
        }
        let (due, left): (Vec<_>, Vec<_>) = walking.iter().partition(|w| w.1 <= now);
        walking = left;
        for (g, _, to) in due {
            if let Some(o) = mission.world().borrow_mut().objects.get_mut(&g) {
                *o.position = to;
            }
            println!("t={now:.1} {g:#x} got there: its goal is done");
            mission.arrived(g, to);
        }
    }
    let state: String = mission
        .lua()
        .load(
            "local s = ''
            for _, o in pairs(Outpost._tOutposts or {}) do
                s = s .. string.format('%s health %s/%s attackers %s quota %s; ',
                    tostring(o.uGuid), tostring(o.nCurrentHealth),
                    tostring(o.nStartingHealth), tostring(o.nAttackers),
                    tostring(o.nRusherQuota))
            end
            return s",
        )
        .eval()
        .unwrap_or_default();
    println!("outposts: {state}");
    println!(
        "RESULT {} at {:.1} s",
        if captured { "PASS" } else { "FAIL" },
        mission.now()
    );
    Ok(captured)
}
