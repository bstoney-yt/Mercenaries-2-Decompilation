//! Census of what the game's text asks of the Flash text layout (GAPS
//! U6): HTML tags in the string tables and in the fields' first text,
//! strings that colour runs differently, and the fonts' kerning pairs.
//!
//! ```text
//! cargo run -p m2-assets --example flashtextcensus -- <archive.wad>...
//! ```
//!
//! Prints counts and hashes only, no text.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::BufReader;

use m2_assets::flash::Library;
use m2_assets::gfx::{MOVIE_TYPE, movie_from_asset};
use m2_assets::{BlockContents, StringTable, WadArchive, strings::STRINGS_TYPE};

/// The tags of `text` (lower case, by name) and the distinct
/// `<font color>` values it holds.
fn tags(text: &str) -> (Vec<String>, BTreeSet<String>) {
    let mut names = Vec::new();
    let mut colours = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find('<') {
        let Some(end) = rest[at..].find('>') else {
            break;
        };
        let tag = rest[at + 1..at + end].to_ascii_lowercase();
        rest = &rest[at + end + 1..];
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        if name.is_empty() {
            continue;
        }
        for attr in ["color", "size", "face"] {
            if name == "font" && tag.contains(&format!("{attr}=")) {
                names.push(format!("font {attr}"));
            }
        }
        if name == "font"
            && let Some(c) = tag.split("color=").nth(1)
        {
            let c: String = c
                .trim_start_matches(['"', '\''])
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '#')
                .collect();
            colours.insert(c);
        }
        names.push(if tag.starts_with('/') {
            format!("/{name}")
        } else {
            name
        });
    }
    (names, colours)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut tag_strings: BTreeMap<String, usize> = BTreeMap::new();
    let (mut strings, mut tagged, mut multi_colour, mut coloured) = (0, 0, 0, 0);
    let (mut fields, mut html_fields, mut field_tags) = (0, 0, 0);
    let mut kerned: BTreeMap<String, usize> = BTreeMap::new();
    let mut field_tag_names: BTreeMap<String, usize> = BTreeMap::new();
    let mut field_colours: BTreeMap<usize, usize> = BTreeMap::new();
    let mut font_names: BTreeMap<String, (usize, bool)> = BTreeMap::new();
    let mut fonts = 0;
    for path in std::env::args().skip(1) {
        let mut wad = WadArchive::open(BufReader::new(File::open(&path)?))?;
        for block in 0..wad.index().blocks().len() {
            let Ok(decoded) = wad.read_block(block) else {
                continue;
            };
            let Ok(contents) = BlockContents::parse(&decoded) else {
                continue;
            };
            for (entry, data) in contents.iter() {
                if entry.type_hash == STRINGS_TYPE {
                    let Ok(table) = StringTable::parse(data) else {
                        continue;
                    };
                    for text in table.strings.values() {
                        strings += 1;
                        let (names, colours) = tags(text);
                        if names.is_empty() {
                            continue;
                        }
                        tagged += 1;
                        coloured += usize::from(!colours.is_empty());
                        multi_colour += usize::from(colours.len() > 1);
                        for n in names.into_iter().collect::<BTreeSet<_>>() {
                            *tag_strings.entry(n).or_default() += 1;
                        }
                    }
                } else if entry.type_hash == MOVIE_TYPE {
                    let Ok(movie) = movie_from_asset(data) else {
                        continue;
                    };
                    let lib = Library::new(&movie);
                    for t in lib.texts.values() {
                        fields += 1;
                        html_fields += usize::from(t.html);
                        let (names, colours) = tags(&t.initial);
                        field_tags += usize::from(!names.is_empty());
                        if t.html {
                            *field_colours.entry(colours.len()).or_default() += 1;
                        }
                        for n in names.into_iter().collect::<BTreeSet<_>>() {
                            *field_tag_names.entry(n).or_default() += 1;
                        }
                    }
                    for f in lib.fonts.values() {
                        fonts += 1;
                        let e = font_names.entry(f.name.clone()).or_default();
                        e.0 += 1;
                        e.1 |= f.texture.is_some();
                        if !f.kerning.is_empty() {
                            *kerned.entry(f.name.clone()).or_default() += f.kerning.len();
                        }
                    }
                }
            }
        }
    }
    println!(
        "strings {strings}: {tagged} with tags, {coloured} with <font color>, {multi_colour} with more than one colour"
    );
    for (t, n) in &tag_strings {
        println!("  tag {t:<12} in {n} strings");
    }
    println!("fields {fields}: {html_fields} HTML, {field_tags} with tags in their first text");
    for (t, n) in &field_tag_names {
        println!("  field tag {t:<12} in {n} fields");
    }
    println!("  HTML fields by distinct colours in their first text: {field_colours:?}");
    println!("fonts {fonts}: {} with kerning pairs", kerned.len());
    for (name, (n, textured)) in &font_names {
        println!("  font {name:?}: {n} definitions, texture {textured}");
    }
    for (name, pairs) in &kerned {
        println!("  {name}: {pairs} pairs");
    }
    Ok(())
}
