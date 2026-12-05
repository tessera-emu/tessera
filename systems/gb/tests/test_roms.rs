//! Runs serial-reporting test ROMs (Blargg's `cpu_instrs`, `instr_timing`,
//! etc.) headlessly and checks for "Passed".
//!
//! Test ROMs are not redistributed with Tessera. Put them under
//! `test-roms/gb/` at the workspace root (any nesting), or point
//! `TESSERA_GB_TEST_ROMS` at a directory. With no ROMs present the test
//! prints a notice and passes.
//!
//!     cargo test -p tessera-gb --test test_roms -- --nocapture

use std::path::{Path, PathBuf};

use tessera_core::{InputState, System};
use tessera_gb::{Cartridge, GameBoy};

/// Emulated time limit per ROM. cpu_instrs (all 11) needs ~55 s on hardware.
const MAX_FRAMES: usize = 60 * 120;

fn rom_dir() -> PathBuf {
    std::env::var_os("TESSERA_GB_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/gb"))
}

fn find_roms(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            find_roms(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gb")) {
            out.push(p);
        }
    }
}

enum Outcome {
    Passed,
    Failed(String),
}

fn run(path: &Path) -> Outcome {
    let cart = match Cartridge::from_bytes(std::fs::read(path).unwrap()) {
        Ok(c) => c,
        Err(e) => return Outcome::Failed(format!("bad cartridge: {e}")),
    };
    let mut gb = GameBoy::new(Some(cart));
    let input = InputState::default();
    for _ in 0..MAX_FRAMES {
        gb.run_frame(&input);
        let out = String::from_utf8_lossy(gb.serial_output());
        if out.contains("Passed") {
            return Outcome::Passed;
        }
        if out.contains("Failed") {
            // Let the ROM finish printing which sub-tests failed.
            for _ in 0..60 {
                gb.run_frame(&input);
            }
            return Outcome::Failed(String::from_utf8_lossy(gb.serial_output()).into_owned());
        }
        if let Some(e) = gb.cpu_error() {
            return Outcome::Failed(format!("CPU locked: {e:?}\nserial: {out}"));
        }
    }
    Outcome::Failed(format!(
        "timed out after {MAX_FRAMES} frames\nserial: {}",
        String::from_utf8_lossy(gb.serial_output())
    ))
}

#[test]
fn serial_test_roms() {
    let dir = rom_dir();
    let mut roms = Vec::new();
    find_roms(&dir, &mut roms);
    roms.sort();
    if roms.is_empty() {
        eprintln!("no test ROMs in {}; skipping", dir.display());
        return;
    }

    let mut failures = Vec::new();
    for rom in &roms {
        let name = rom.strip_prefix(&dir).unwrap_or(rom).display().to_string();
        match run(rom) {
            Outcome::Passed => eprintln!("PASS {name}"),
            Outcome::Failed(why) => {
                eprintln!("FAIL {name}\n{}\n", why.trim());
                failures.push(name);
            }
        }
    }
    assert!(failures.is_empty(), "{} of {} test ROMs failed: {failures:?}", failures.len(), roms.len());
}
