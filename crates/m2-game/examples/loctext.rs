//! Renders text ids as the HUD shows them, with the English strings of
//! your own installation, and counts the lines that still show markup.
//!
//! ```text
//! cargo run -p m2-game --example loctext -- <vz.wad> <lines.txt>
//! ```
//!
//! Each line of `lines.txt` is a text as the scripts pass it (a tutorial
//! line, an objective): `[Tutorial.OutpostCapture.Key1:[Generic.Factions.Oil.Short]]`.
//! A rendered line still holding `[`, `]` or a `%` format is counted as
//! unfilled; the last line is the count:
//!
//! ```text
//! unfilled 0 of 40
//! ```

use std::fs::File;
use std::io::BufReader;
use std::process::ExitCode;

use m2_assets::strings::{STRINGS_TYPE, StringTable};
use m2_assets::{BlockContents, WadArchive, name_hash};
use m2_game::hud::render;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The English string table of the archive at `path`.
fn english(path: &str) -> Result<StringTable> {
    let mut wad = WadArchive::open(BufReader::new(File::open(path)?))?;
    let english = name_hash("english");
    for block in 0..wad.index().blocks().len() {
        let Ok(decoded) = wad.read_block(block) else {
            continue;
        };
        let Ok(contents) = BlockContents::parse(&decoded) else {
            continue;
        };
        for (entry, data) in contents.iter() {
            if entry.type_hash == STRINGS_TYPE && entry.name_hash == english {
                return Ok(StringTable::parse(data)?);
            }
        }
    }
    Err("no English strings in the archive".into())
}

/// Markup the HUD would show as it is: a bracket, or a format not filled.
fn unfilled(text: &str) -> bool {
    text.contains(['[', ']'])
        || ["%d", "%s", "%S", "%i", "%f"]
            .iter()
            .any(|f| text.contains(f))
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [wad, lines] = args.as_slice() else {
        return Err("usage: loctext <vz.wad> <lines.txt>".into());
    };
    let table = english(wad)?;
    let text = std::fs::read_to_string(lines)?;
    let (mut total, mut bad) = (0, 0);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let shown = render(line, &table);
        total += 1;
        // Key tokens (`[pda]`) stay for the tutorial box to draw as keys:
        // only what is left of an id counts.
        let left = shown.split('[').skip(1).any(|t| {
            t.split(']')
                .next()
                .is_some_and(|id| id.contains(['.', ':']))
        });
        // An id left with its arguments (`short:5`) is not filled either.
        let raw_args = shown.split_whitespace().any(|w| {
            w.split_once(':').is_some_and(|(a, b)| {
                !a.is_empty() && !b.is_empty() && a.chars().all(char::is_alphabetic)
            })
        });
        let bad_here = left || raw_args || (unfilled(&shown) && !shown.contains('['));
        if bad_here {
            bad += 1;
        }
        println!(
            "{} {line} -> {shown:?}",
            if bad_here { "BAD" } else { "ok " }
        );
    }
    println!("unfilled {bad} of {total}");
    Ok(())
}
