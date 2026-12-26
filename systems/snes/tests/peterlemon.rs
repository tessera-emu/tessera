//! Runs Peter Lemon's processor test ROMs (PeterLemon/SNES): one ROM for
//! each kind of instruction of the 65C816 and of the SPC700. Each prints
//! its cases down the screen with PASS after each, and stops at the first
//! that fails.
//!
//! Test ROMs are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-snes-test-roms.sh --more` puts them under
//! `test-roms/snes/`; `TESSERA_SNES_TEST_ROMS` points elsewhere. With none
//! present the test prints a notice and passes.
//!
//!     cargo test --release -p tessera-snes --test peterlemon -- --nocapture

use std::path::{Path, PathBuf};

use tessera_core::{InputState, System};
use tessera_snes::{Cart, Snes};

/// The words on the screen: the ROMs' font has each letter at its ASCII
/// number, so the tilemap is the text.
fn text(snes: &Snes) -> String {
    let all: String = snes.bus.ppu.vram.iter().map(|&word| word as u8).filter(|c| c.is_ascii_graphic() || *c == b' ').map(char::from).collect();
    all.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn every_processor_test_passes() {
    let dir = std::env::var_os("TESSERA_SNES_TEST_ROMS").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/snes")).join("peterlemon/CPUTest");
    let mut roms = Vec::new();
    for chip in ["CPU", "SPC700"] {
        let Ok(kinds) = std::fs::read_dir(dir.join(chip)) else {
            eprintln!("no test ROMs in {}: nothing run", dir.display());
            return;
        };
        for kind in kinds.flatten() {
            roms.extend(std::fs::read_dir(kind.path()).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "sfc")));
        }
    }
    roms.sort();
    let mut failed = Vec::new();
    for path in &roms {
        let mut snes = Snes::new(Cart::from_bytes(&std::fs::read(path).unwrap()).unwrap());
        for _ in 0..1500 {
            snes.run_frame(&InputState::default());
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        // The last of the miscellaneous tests is STP, which only the reset
        // button gets past: the ROM asks for it.
        if name == "CPUMSC.sfc" {
            assert!(snes.cpu().stopped, "STP didn't stop the processor");
            snes.soft_reset();
            for _ in 0..300 {
                snes.run_frame(&InputState::default());
            }
        }
        let text = text(&snes);
        let (passes, fails) = (text.matches("PASS").count(), text.matches("FAIL").count());
        println!("{name}: {passes} PASS, {fails} FAIL");
        if fails > 0 || passes == 0 {
            println!("  {text}");
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "failed: {failed:?}");
}
