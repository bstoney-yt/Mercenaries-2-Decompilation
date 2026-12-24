mod game_files;

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use m2_hook::{Status, SymbolTable};

fn main() -> anyhow::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("symbols") => symbols(),
        Some("check-files") => check_files(),
        _ => bail!("usage: cargo xtask <symbols|check-files>"),
    }
}

/// Fails when a tracked or staged file looks like original game data or is an
/// oversized binary, naming each file and why.
fn check_files() -> anyhow::Result<()> {
    let problems = game_files::check(&repo_root())?;
    for problem in &problems {
        eprintln!("{problem}");
    }
    if !problems.is_empty() {
        bail!("check-files: {} problem(s); see above", problems.len());
    }
    println!("check-files: no game data or oversized binaries");
    Ok(())
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// Validates `symbols/*.toml` and prints how many functions are at each status.
fn symbols() -> anyhow::Result<()> {
    let table =
        SymbolTable::load_dir(&repo_root().join("symbols")).context("loading symbol tables")?;
    println!("{} functions", table.len());
    for status in [
        Status::Found,
        Status::Named,
        Status::Translated,
        Status::Verified,
    ] {
        let count = table.functions().filter(|f| f.status == status).count();
        println!("  {status:?}: {count}");
    }
    Ok(())
}
