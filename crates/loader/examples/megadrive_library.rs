//! Reads the header of every Genesis and Mega Drive game in a folder, and
//! counts what the library needs: the regions, which have memory beside
//! the ROM, how long they are, and which headers are wrong.
//!
//!     cargo run --release -p tessera-loader --example megadrive_library -- <folder> [--list]
//!
//! `--list` prints a line a game: file, title, serial, system, region,
//! length, memory, devices, whether the checksum is right.

use std::collections::BTreeMap;

use tessera_loader::{SystemKind, identify};
use tessera_megadrive::Header;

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
        let id = match identify(&name, data.clone()) {
            Ok(id) => id,
            Err(e) => {
                count("not a game the loader knows".to_string());
                println!("UNKNOWN\t{name}\t{e}");
                continue;
            }
        };
        if id.kind != SystemKind::Megadrive {
            continue;
        }
        let file = tessera_loader::unpack(&name, data).expect("it was identified");
        count("games".to_string());
        count(format!("named .{}", file.name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase()));
        let Some(h) = Header::parse(&file.data) else {
            count("too short for a header".to_string());
            println!("NO HEADER\t{name}");
            continue;
        };
        count(format!("region {}", h.regions.letters()));
        count(format!("checksum {}", if h.valid() { "right" } else { "wrong" }));
        count(format!("length {}", match h.size {
            0..=0x8_0000 => "to 512 KB",
            0x8_0001..=0x10_0000 => "to 1 MB",
            0x10_0001..=0x20_0000 => "to 2 MB",
            0x20_0001..=0x40_0000 => "to 4 MB",
            _ => "over 4 MB",
        }));
        let sha1: String = id.sha1.iter().flatten().map(|b| format!("{b:02x}")).collect();
        let eeprom = tessera_megadrive::eeprom_of(h.product(), &sha1);
        if let Some(e) = eeprom {
            count("serial memory (EEPROM), by the list".to_string());
            if h.ram.is_some_and(|r| r.battery) {
                count("serial memory the header calls battery memory".to_string());
            }
            println!("EEPROM\t{name}\t{}\t{} bytes", e.name, e.size);
        }
        if !h.licensed() {
            count("without Sega's name".to_string());
        }
        if h.smd {
            count("a copier's file".to_string());
        }
        if h.title.is_empty() {
            count("no title in plain letters".to_string());
        }
        let ram = match h.ram {
            Some(r) if r.battery => format!("battery {} KB {:?} at {:06X}", r.len().div_ceil(1024), r.width, r.start),
            Some(r) => format!("memory {} KB {:?} at {:06X}", r.len().div_ceil(1024), r.width, r.start),
            None => "-".to_string(),
        };
        match h.ram {
            Some(r) if r.battery => count("battery memory".to_string()),
            Some(_) => count("memory, no battery".to_string()),
            None => {}
        }
        for (letter, what) in [('6', "six buttons"), ('4', "a tap"), ('M', "a mouse"), ('G', "a light gun"), ('C', "a CD drive")] {
            if h.devices.contains(letter) {
                count(format!("names {what}"));
            }
        }
        if list || !h.licensed() || h.regions.none() {
            let sum = if h.valid() { "ok" } else { "CHECKSUM" };
            println!("{name}\t{}\t{}\t{}\t{}\t{}\t{ram}\t{}\t{sum}", h.title, h.serial, h.system, h.regions.letters(), h.size, h.devices);
        }
    }
    for (what, n) in counts {
        eprintln!("{n:>6}  {what}");
    }
}
