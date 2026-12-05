//! Pins what a contract reward pays as the game's own scripts pay it
//! (`MrxRewardData`, from your own installation, run headless): a reward
//! of 10,000 paid as a capture pays 10,000, as a kill (cash halving on, as
//! `MrxTaskJobVerifySet` turns it on for a kill) 5,000, and one with an
//! `nCashOverride` of 7,000 pays 7,000 whatever halving says.
//!
//! ```text
//! cargo run -p m2-game --example rewards -- <vz.wad> [--keys]
//! ```
//!
//! `--keys` lists the functions `MrxRewardData` and `MrxPmc` hold (to find
//! the calls). Prints `rewards: PASS ...` / `FAIL ...` lines and
//! `rewards: RESULT PASS` (or `FAIL`); exits 1 on a failure. Numbers only.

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
    let wad = args.next().ok_or("usage: rewards <vz.wad> [--keys]")?;
    let keys = args.next().as_deref() == Some("--keys");
    let mut archive = WadArchive::open(BufReader::new(File::open(wad)?))?;
    let data = GameData::read(&mut archive)?;
    let mut m = Mission::new(data, "Mattias", [0.0; 3])?;
    m.start();
    for _ in 0..20 {
        m.tick(0.5);
    }
    m.take_log();
    m.take_commands();
    let lua = m.lua();
    if keys {
        for table in ["MrxRewardData", "MrxPmc"] {
            let names: Vec<String> = lua
                .load(format!(
                    "local t = {{}} for k, v in pairs({table} or {{}}) do \
                     t[#t + 1] = tostring(k) .. ':' .. type(v) end \
                     table.sort(t) return table.concat(t, ' ')"
                ))
                .eval::<String>()?
                .split(' ')
                .map(str::to_owned)
                .collect();
            println!("{table}: {}", names.join(" "));
        }
        return Ok(true);
    }
    // Pays `reward` (a Lua table literal) with halving `halve`; the cash
    // it adds.
    let mut pay = |reward: &str, halve: bool| -> Result<i64> {
        let (before, _) = m.resources();
        m.lua()
            .load(format!(
                "MrxRewardData.EnableCashRewardHalving({halve}) \
                 MrxRewardData.DispenseRewards({reward}) \
                 MrxRewardData.EnableCashRewardHalving(false)"
            ))
            .exec()?;
        m.tick(0.5);
        for line in m.take_log() {
            if line.contains("error") {
                println!("  log: {line}");
            }
        }
        m.take_commands();
        let (after, _) = m.resources();
        Ok((after - before).round() as i64)
    };
    let mut failed = 0;
    let mut line = |pass: bool, what: String| {
        failed += usize::from(!pass);
        println!("rewards: {} {what}", if pass { "PASS" } else { "FAIL" });
    };
    let captured = pay("{ nCash = 10000 }", false)?;
    line(
        captured == 10_000,
        format!("capture pays {captured} of 10000"),
    );
    let killed = pay("{ nCash = 10000 }", true)?;
    line(
        killed == 5_000,
        format!("kill pays {killed} (half of 10000)"),
    );
    let over = pay("{ nCash = 10000, nCashOverride = 7000 }", true)?;
    line(
        over == 7_000,
        format!("nCashOverride pays {over} of 7000, halving on"),
    );
    println!(
        "rewards: RESULT {}",
        if failed == 0 { "PASS" } else { "FAIL" }
    );
    Ok(failed == 0)
}
