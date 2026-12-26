//! Prints the seats and entrances of every vehicle template whose name
//! contains the second argument (case-insensitive), as
//! [`m2_engine::seats::read_vehicles`] reads them: for checking why an
//! entrance leads to no seat. Each entrance is shown with the seat it gives
//! her with nobody aboard (`NO SEAT` for one offered to her that gives none).
//! Records a vehicle or its seats have more than once are listed too: there
//! the reading rule matters (docs/fidelity/gaps/entrance-to-seat-records.md).
//! `""` for the name lists every vehicle.
//!
//! ```text
//! cargo run --release -p m2-engine --example seatdump -- "<install dir>" scooter
//! ```
//!
//! Prints template names and hashes only.

use std::collections::HashMap;
use std::path::Path;

use m2_assets::layer::{Layer, TEMPLATE_DB_TYPE};
use m2_engine::Install;
use m2_engine::seats::{offered, seat_for_entrance};

/// How many records of `component` each template has: by the value of its
/// field `key` too, when one is given (0 otherwise).
fn counts(db: &Layer<'_>, component: &str, key: Option<&str>) -> HashMap<(u32, u32), Vec<u32>> {
    let mut out: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
    let Some(c) = db.component(component) else {
        return out;
    };
    let word = |r: &[u8], name: u32| {
        let at = usize::from(c.fields.iter().find(|f| f.name_hash == name)?.offset);
        let b = r.get(at..at + 4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    for (id, r) in c.records().unwrap_or_default() {
        let k = key.and_then(|k| word(r, m2_assets::name_hash(k)));
        // The linked template, of a link (`PhysicalLink`'s field too).
        let to = word(r, 0x5470_4554).unwrap_or(0);
        out.entry((id, k.unwrap_or(0))).or_default().push(to);
    }
    out
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(root), Some(want)) = (args.first(), args.get(1)) else {
        eprintln!("usage: seatdump <install dir> <name part>");
        std::process::exit(2);
    };
    let want = want.to_ascii_lowercase();
    let install = Install::find(Path::new(root))?;
    let mut source = install.open_world()?;
    let index = source.archive().index();
    let db_hash = index
        .assets()
        .iter()
        .find(|a| index.type_hash(a) == TEMPLATE_DB_TYPE)
        .map(|a| a.name_hash)
        .ok_or("no template database")?;
    let data = source.asset(db_hash, TEMPLATE_DB_TYPE)?;
    let db = Layer::parse(&data)?;
    let names = db.names();
    let vehicles = m2_engine::seats::read_vehicles(&db);
    let seat_links = counts(&db, "SeatLink", Some("Name"));
    let entrance_links = counts(&db, "EntranceLink", Some("Name"));
    let rows = counts(&db, "EntranceToSeat", Some("EntranceLinkName"));
    let seat_params = counts(&db, "SeatParameters", None);
    let entrance_params = counts(&db, "EntranceParameters", None);
    let mut ids: Vec<_> = vehicles
        .keys()
        .filter(|id| {
            names
                .get(id)
                .is_some_and(|n| n.to_ascii_lowercase().contains(&want))
        })
        .copied()
        .collect();
    ids.sort();
    for id in ids {
        let v = &vehicles[&id];
        println!("{} ({id:08x})", names[&id]);
        for s in &v.seats {
            println!(
                "  seat {:08x} driver {} use {} hijackable {} rows {:x?}",
                s.name,
                s.driver,
                s.player_use,
                s.hijackable,
                s.rows
                    .iter()
                    .map(|r| (r.link_name, r.can_enter, r.can_exit))
                    .collect::<Vec<_>>()
            );
        }
        for e in &v.entrances {
            let to = match seat_for_entrance(&v.seats, e.name, |_| false) {
                Some(i) => format!("seat {:08x}", v.seats[i].name),
                None if e.params.use_distance > 0.0 && offered(&e.params, true) => {
                    "NO SEAT".to_owned()
                }
                None => "none (not offered)".to_owned(),
            };
            println!(
                "  entrance {:08x} hijack-only {} use distance {} gives {to}",
                e.name, e.params.hijack_only, e.params.use_distance
            );
        }
        for (what, links, params) in [
            ("SeatLink", &seat_links, &seat_params),
            ("EntranceLink", &entrance_links, &entrance_params),
        ] {
            let mut of: Vec<_> = links.iter().filter(|((t, _), _)| *t == id).collect();
            of.sort();
            for (&(_, name), to) in of {
                if to.len() > 1 {
                    println!("  repeated: {what} {name:08x} links {to:08x?}");
                }
                for &t in to {
                    let n = params.get(&(t, 0)).map_or(0, Vec::len);
                    if n > 1 {
                        println!(
                            "  repeated: {what} {name:08x}: {t:08x} has {n} parameter records"
                        );
                    }
                    for (&(_, e), r) in rows.iter().filter(|((s, _), r)| *s == t && r.len() > 1) {
                        println!(
                            "  repeated: seat {name:08x} has {} rows for {e:08x}",
                            r.len()
                        );
                    }
                }
            }
        }
    }
    Ok(())
}
