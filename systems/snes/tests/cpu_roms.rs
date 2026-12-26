//! Runs gilyon's processor test ROMs (snes-tests, MIT) on the whole
//! machine: every instruction of the 65C816 and of the SPC700, the second
//! through the sound unit's boot ROM and ports. Each ends with "Success"
//! on the screen, or "Failed" and a test's number.
//!
//! Test ROMs are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-snes-test-roms.sh` puts them under
//! `test-roms/snes/`; `TESSERA_SNES_TEST_ROMS` points elsewhere. With none
//! present each test prints a notice and passes.
//!
//!     cargo test --release -p tessera-snes --test cpu_roms -- --nocapture

use std::path::{Path, PathBuf};

use tessera_core::{InputState, StateReader, StateWriter, System};
use tessera_snes::{Cart, Snes};

fn rom(name: &str) -> Option<Snes> {
    let dir = std::env::var_os("TESSERA_SNES_TEST_ROMS").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/snes"));
    let path = dir.join("snes-tests").join(name);
    let Ok(file) = std::fs::read(&path) else {
        eprintln!("no {}: nothing run", path.display());
        return None;
    };
    Some(Snes::new(Cart::from_bytes(&file).unwrap()))
}

/// The words on the screen: the ROMs' font has each letter at its ASCII
/// number, so the tilemap is the text.
fn text(snes: &Snes) -> String {
    snes.bus.ppu.vram.iter().map(|&word| word as u8).filter(|c| c.is_ascii_graphic() || *c == b' ').map(char::from).collect()
}

fn passes(name: &str, frames: u32) {
    let Some(mut snes) = rom(name) else { return };
    for _ in 0..frames {
        snes.run_frame(&InputState::default());
    }
    let text = text(&snes);
    assert!(!text.contains("Failed"), "{name}: {}", text.split_whitespace().collect::<Vec<_>>().join(" "));
    assert!(text.contains("Success"), "{name} hasn't finished: {}", text.split_whitespace().collect::<Vec<_>>().join(" "));
}

#[test]
fn the_65c816_basic() {
    passes("cputest/cputest-basic.sfc", 600);
}

#[test]
fn the_65c816_full() {
    passes("cputest/cputest-full.sfc", 900);
}

#[test]
fn the_spc700() {
    passes("spctest/spctest.sfc", 3000);
}

/// A state taken in the middle of the tests goes on to the same picture.
#[test]
fn a_state_goes_on_as_the_machine_did() {
    let Some(mut snes) = rom("spctest/spctest.sfc") else { return };
    let input = InputState::default();
    for _ in 0..200 {
        snes.run_frame(&input);
    }
    let mut w = StateWriter::new();
    snes.save_state(&mut w);
    let state = w.into_bytes();
    for _ in 0..300 {
        snes.run_frame(&input);
    }
    let (picture, words) = (snes.framebuffer().pixels.clone(), text(&snes));
    snes.load_state(&mut StateReader::new(&state)).unwrap();
    for _ in 0..300 {
        snes.run_frame(&input);
    }
    assert_eq!(text(&snes), words);
    assert!(snes.framebuffer().pixels == picture, "the picture differs");
}
