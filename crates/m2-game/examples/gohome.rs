//! Runs a support helicopter's send-home (`MrxSupport.GoHome`) as the
//! game's own scripts run it (from your own installation, headless): a
//! crewed transport is made over the island, its passengers put out
//! (`Ai.Deploy`, the soldier delivery's call) and the pilot sent home.
//! Prints the commands the scripts give and whether the pilot was sent
//! anywhere.
//!
//! ```text
//! cargo run -p m2-game --example gohome -- <vz.wad> [vehicle name]
//! ```
//!
//! Prints guids, command kinds and positions only.

use std::fs::File;
use std::io::BufReader;
use std::process::ExitCode;

use m2_assets::WadArchive;
use m2_game::mission::{GameData, Mission};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<bool> {
    let mut args = std::env::args().skip(1);
    let wad = args.next().ok_or("usage: gohome <vz.wad> [vehicle name]")?;
    let name = args
        .next()
        .unwrap_or_else(|| "UH1 Transport (GR) (Full)".to_owned());
    let mut archive = WadArchive::open(BufReader::new(File::open(wad)?))?;
    let data = GameData::read(&mut archive)?;
    let mut m = Mission::new(data, "Mattias", [1570.0, -24.4, 1080.0])?;
    m.start();
    for _ in 0..20 {
        m.tick(0.5);
    }
    m.take_log();
    m.take_commands();
    let script = format!(
        r#"
        heli = Pg.Spawn("{name}", 1580, -24.4, 1119, 0, false, true)
        riders = heli and Vehicle.GetRiders(heli, "p") or {{}}
        driver = heli and Vehicle.GetDriver(heli)
        print("gohome: heli " .. tostring(heli) .. " driver " .. tostring(driver)
            .. " passengers " .. tostring(table.getn(riders)))
        "#
    );
    m.lua().load(script).exec()?;
    m.tick(0.5);
    for line in m.take_log() {
        println!("  log: {line}");
    }
    m.take_commands();
    m.lua()
        .load(
            r#"
            Ai.Deploy({ Vehicle = heli, Role = "Passenger", Force = true,
                MaintainRotorSpeed = true,
                Callback = function(s, r, h, d)
                    print("gohome: deploy callback, driver " .. tostring(Vehicle.GetDriver(h)))
                    MrxSupport.GoHome(s, h, d)
                end,
                CallbackData = { {}, riders, heli, driver } })
            "#,
        )
        .exec()?;
    let mut sent = false;
    for _ in 0..4 {
        m.tick(0.5);
        for line in m.take_log() {
            println!("  log: {line}");
        }
        for c in m.take_commands() {
            let text = format!("{c:?}");
            if text.contains("MoveTo") {
                sent = true;
            }
            println!("  command: {}", &text[..text.len().min(200)]);
        }
    }
    println!(
        "gohome: RESULT {}",
        if sent {
            "PASS (pilot sent)"
        } else {
            "FAIL (no MoveTo)"
        }
    );
    Ok(sent)
}
