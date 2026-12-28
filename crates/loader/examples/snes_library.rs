//! Reads the header of every Super Nintendo game in a folder, and counts
//! what the library needs: how the ROMs are wired, which chips, which
//! regions, and which files have no header that can be found.
//!
//!     cargo run --release -p tessera-loader --example snes_library -- <folder> [--list]
//!
//! `--list` prints a line a game: file, title, wiring, chip, save memory,
//! region, whether the checksum is right.

use std::collections::BTreeMap;

use tessera_loader::{SystemKind, identify};
use tessera_snes::Header;

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().expect("a folder of games");
    let list = args.next().as_deref() == Some("--list");
    let mut files: Vec<_> = std::fs::read_dir(&folder).expect("the folder").filter_map(|e| Some(e.ok()?.path())).filter(|p| p.is_file()).collect();
    files.sort();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut count = |what: String| *counts.entry(what).or_default() += 1;
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let Ok(data) = std::fs::read(&path) else { continue };
        // Through the loader, so archives are opened as the app opens them.
        let Ok(id) = identify(&name, data.clone()) else {
            count("not a game the loader knows".to_string());
            continue;
        };
        if id.kind != SystemKind::Snes {
            continue;
        }
        let rom = tessera_loader::unpack(&name, data).map(|f| f.data).unwrap_or_default();
        count("games".to_string());
        let Some(h) = Header::parse(&rom) else {
            count("no header found".to_string());
            println!("NO HEADER\t{name}");
            continue;
        };
        count(format!("wired {:?}", h.map));
        count(format!("chip {}", h.chip.map_or("none", |c| c.name())));
        count(format!("{} Hz", if h.is_pal() { 50 } else { 60 }));
        count(format!("checksum {}", if h.valid { "right" } else { "wrong" }));
        if h.copier != 0 {
            count("copier header".to_string());
        }
        if h.battery {
            count("battery".to_string());
        }
        if list || !h.valid {
            let chip = h.chip.map_or("-", |c| c.name());
            println!("{name}\t{}\t{:?}\t{chip}\t{}\t{}\t{}", h.title, h.map, h.ram, h.region(), if h.valid { "ok" } else { "CHECKSUM" });
        }
    }
    for (what, n) in counts {
        eprintln!("{n:>6}  {what}");
    }
}
