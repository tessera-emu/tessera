//! Reads the header of every Satellaview download in a folder, and counts
//! what the library holds: how they are wired, which run from the pack and
//! which from the BS-X cartridge's memory, the SoundLink games, and the
//! files with no header that can be found.
//!
//!     cargo run --release -p tessera-loader --example bs_library -- <folder> [--list]
//!
//! `--list` prints a line a file: its name, title, size, wiring, where it
//! runs, its blocks, starts left, date and whether the checksum is right.

use std::collections::BTreeMap;

use tessera_snes::PackHeader;

fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().expect("a folder of downloads");
    let list = args.next().as_deref() == Some("--list");
    let mut files: Vec<_> = std::fs::read_dir(&folder).expect("the folder").filter_map(|e| Some(e.ok()?.path())).filter(|p| p.is_file()).collect();
    files.sort();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut count = |what: String| *counts.entry(what).or_default() += 1;
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let Ok(data) = std::fs::read(&path) else { continue };
        // Through the loader, so archives are opened as the app opens them.
        let Ok(file) = tessera_loader::unpack(&name, data) else {
            count("not a file the loader knows".to_string());
            println!("NOT KNOWN\t{name}");
            continue;
        };
        count("files".to_string());
        count(format!("named .{}", file.name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase()));
        count(format!("{} KiB", file.data.len() / 1024));
        let all = PackHeader::all(&file.data);
        count(format!("{} in the pack", all.len()));
        for (i, h) in all.iter().enumerate().skip(1) {
            if list {
                println!("  +{i}\t{}\t{:?}\t{}\t{:08X}\t{}", h.title, h.map, if h.to_psram { "psram" } else { "pack" }, h.blocks, if h.valid { "ok" } else { "CHECKSUM" });
            }
        }
        let Some(h) = all.into_iter().next() else {
            count("no header found".to_string());
            println!("NO HEADER\t{name}");
            continue;
        };
        count(format!("wired {:?}", h.map));
        count(format!("runs from {}", if h.to_psram { "the cartridge's memory" } else { "the pack" }));
        count(format!("checksum {}", if h.valid { "right" } else { "wrong" }));
        count(format!("starts {}", h.starts.map_or("unlimited".to_string(), |n| if n == 0 { "used up".to_string() } else { "limited".to_string() })));
        if h.sound_link {
            count("SoundLink".to_string());
        }
        if h.script {
            count("a script, not a program".to_string());
        }
        if h.skip_intro {
            count("skips the opening".to_string());
        }
        if h.title.is_empty() {
            count("title in Shift-JIS".to_string());
        }
        if list {
            let starts = h.starts.map_or("-".to_string(), |n| n.to_string());
            println!(
                "{name}\t{}\t{}K\t{:?}\t{}\t{:08X}\t{starts}\t{}/{}\t{}{}",
                h.title,
                file.data.len() / 1024,
                h.map,
                if h.to_psram { "psram" } else { "pack" },
                h.blocks,
                h.month,
                h.day,
                if h.valid { "ok" } else { "CHECKSUM" },
                if h.sound_link { "\tSoundLink" } else { "" },
            );
        }
    }
    for (what, n) in counts {
        eprintln!("{n:>6}  {what}");
    }
}
