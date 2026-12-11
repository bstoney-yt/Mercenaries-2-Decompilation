use m2_assets::BlockContents;
use m2_assets::WadArchive;
use m2_assets::lua::{Chunk, SCRIPT_TYPE};
use std::fs::File;
use std::io::BufReader;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut wad = WadArchive::open(BufReader::new(File::open(&a[0]).unwrap())).unwrap();
    for block in 0..wad.index().blocks().len() {
        let decoded = wad.read_block(block).unwrap();
        let Ok(contents) = BlockContents::parse(&decoded) else {
            continue;
        };
        for (entry, data) in contents.iter() {
            if entry.type_hash != SCRIPT_TYPE {
                continue;
            }
            let Ok(chunk) = Chunk::from_asset(data) else {
                continue;
            };
            let l = chunk.main.listing();
            if a.len() > 1 && format!("{:08x}", entry.name_hash) == a[1] {
                std::fs::write(&a[2], &l).unwrap();
            }
            if l.contains("\"SetState\"") {
                for line in l.lines().filter(|x| x.contains("\"State\" \"")) {
                    println!(
                        "{:08x} {:?} {}",
                        entry.name_hash,
                        chunk.main.source,
                        line.trim()
                    );
                }
            }
        }
    }
}
