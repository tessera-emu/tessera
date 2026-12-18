//! What Tessera finds on disc images, as the library sees them.
//!
//!     cargo run --release -p tessera-loader --example discs -- <file or folder>... [--tracks] [--check]
//!
//! Prints each disc's serial and region, and how long telling took. With
//! `--tracks`, its tracks too. With `--check`, also reads every sector,
//! checking that each data sector's header has the time it's at.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Instant;

use tessera_core::disc::{self, Disc, SECTOR_BYTES, TrackKind};
use tessera_loader::{ReadSeek, disc as discs, identify_file};

fn open(path: &Path) -> std::io::Result<Box<dyn ReadSeek>> {
    Ok(Box::new(BufReader::new(File::open(path)?)))
}

/// Every sector of `d`: how many data sectors had another time in their
/// header than where they are.
fn check(d: &mut dyn Disc) -> Result<u32, String> {
    let bcd = |n: u8| (n / 10) << 4 | (n % 10);
    let mut wrong = 0;
    let mut s = [0u8; SECTOR_BYTES];
    for t in d.tracks().to_vec() {
        for n in t.start..t.end() {
            d.read_sector(n, &mut s).map_err(|e| e.0)?;
            if t.kind != TrackKind::Audio {
                let (m, sec, f) = disc::msf(n);
                if s[12..15] != [bcd(m), bcd(sec), bcd(f)] {
                    wrong += 1;
                }
            }
        }
    }
    Ok(wrong)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let tracks = args.iter().any(|a| a == "--tracks");
    let full = args.iter().any(|a| a == "--check");
    let mut paths: Vec<PathBuf> = Vec::new();
    for a in args.iter().filter(|a| !a.starts_with("--")) {
        let p = PathBuf::from(a);
        if p.is_dir() {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(&p).unwrap().flatten().map(|e| e.path()).collect();
            inside.sort();
            paths.extend(inside.into_iter().filter(|p| discs::is_disc(&p.to_string_lossy())));
        } else {
            paths.push(p);
        }
    }
    let (mut found, mut failed, mut slowest) = (0, 0, (0.0f64, String::new()));
    let start = Instant::now();
    for path in &paths {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let dir = path.parent().unwrap().to_path_buf();
        let mut beside = |n: &str| open(&dir.join(n));
        let from = Instant::now();
        let id = open(path).map_err(|e| e.to_string()).and_then(|f| identify_file(&name, f, &mut beside).map_err(|e| e.to_string()));
        let took = from.elapsed().as_secs_f64() * 1000.0;
        if took > slowest.0 {
            slowest = (took, name.clone());
        }
        match id {
            Ok(id) => {
                found += 1;
                println!("{:<11} {:<6} {took:6.1} ms  {name}", if id.serial.is_empty() { "-" } else { &id.serial }, id.region);
            }
            Err(e) => {
                failed += 1;
                println!("FAILED              {took:6.1} ms  {name}: {e}");
            }
        }
        if tracks || full {
            let mut d = match open(path).map_err(|e| e.to_string()).and_then(|f| discs::open(&name, f, &mut beside).map_err(|e| e.0)) {
                Ok(d) => d,
                Err(e) => {
                    println!("    can't open: {e}");
                    continue;
                }
            };
            if tracks {
                let mut s = [0u8; SECTOR_BYTES];
                for t in d.tracks().to_vec() {
                    // How much of the pregap is silent, and where the sound
                    // starts after it: a track placed wrong shows.
                    let silent = (t.start - t.pregap..t.start).filter(|&n| d.read_sector(n, &mut s).is_ok() && s.iter().all(|&b| b == 0)).count();
                    let quiet = (t.start..t.end().min(t.start + 600)).take_while(|&n| d.read_sector(n, &mut s).is_ok() && s.iter().all(|&b| b == 0)).count();
                    println!(
                        "    track {:2} {:?}: start {} pregap {} ({silent} silent) length {}, {quiet} silent at the start",
                        t.number, t.kind, t.start, t.pregap, t.length
                    );
                }
            }
            if full {
                match check(d.as_mut()) {
                    Ok(0) => println!("    every sector read; headers right"),
                    Ok(n) => println!("    every sector read; {n} data sectors with another time in their header"),
                    Err(e) => println!("    reading failed: {e}"),
                }
            }
        }
    }
    println!(
        "{found} PlayStation discs, {failed} failed, of {} files in {:.1} s; slowest {:.0} ms ({})",
        paths.len(),
        start.elapsed().as_secs_f64(),
        slowest.0,
        slowest.1
    );
}
