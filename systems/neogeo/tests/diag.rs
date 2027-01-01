//! The diagnostics BIOS by jwestfall, which looks for a board's faults. It
//! needs the files `tools/fetch-neogeo-test-roms.sh` gets and the player's
//! own `neogeo.zip`, and passes without them.

use std::path::PathBuf;

use tessera_core::{Button, InputState, System};
use tessera_neogeo::{Bios, NeoGeo};

/// The text on the screen, a line for each row with any.
fn text(console: &NeoGeo) -> String {
    let mut map = vec![0; 0x500 * 2];
    assert!(console.read_memory("vram", 0x7000 * 2, &mut map));
    let letter = |row: usize, column: usize| match map[(column * 32 + row) * 2 + 1] {
        c @ 0x21..=0x7E => char::from(c),
        _ => ' ',
    };
    let rows = (0..32).map(|row| {
        (0..40)
            .map(|column| letter(row, column))
            .collect::<String>()
    });
    rows.filter(|r| !r.trim().is_empty())
        .map(|r| r.trim_end().to_string() + "\n")
        .collect()
}

#[test]
fn the_diagnostics_bios_finds_no_fault() {
    let here = concat!(env!("CARGO_MANIFEST_DIR"), "/../../test-roms/neogeo");
    let folder = std::env::var_os("TESSERA_NEOGEO_TEST_ROMS").map_or(here.into(), PathBuf::from);
    let bios =
        std::env::var_os("TESSERA_NEOGEO_BIOS").map_or(folder.join("neogeo.zip"), PathBuf::from);
    let program = |name: &str| std::fs::read(folder.join("diag").join(name));
    let (Ok(main), Ok(sound), Ok(bios)) = (
        program("sp1-263a689.bin"),
        program("m1-263a689.bin"),
        std::fs::read(bios),
    ) else {
        println!("not here: tools/fetch-neogeo-test-roms.sh, and a neogeo.zip");
        return;
    };
    let bios = Bios::from_zip(&bios).unwrap().with_main(main);
    // Its sound program is in a cartridge with nothing else.
    let mut cart = vec![0; 0x1000];
    cart[..4].copy_from_slice(b"NEO\x01");
    cart[4..8].copy_from_slice(&0x10_0000u32.to_le_bytes());
    cart[12..16].copy_from_slice(&(sound.len() as u32).to_le_bytes());
    cart.resize(0x1000 + 0x10_0000, 0);
    cart.extend(sound);
    let mut console = NeoGeo::new(cart).unwrap();
    console.set_bios(bios);
    // D held at the start has it test the sound side too.
    let mut held = InputState::default();
    held.set(Button::North, true);
    let mut seen = String::new();
    for frame in 0..3600 {
        let input = if frame < 600 {
            held
        } else {
            InputState::default()
        };
        console.run_frame(&input);
        seen = text(&console);
        if seen.contains("ALL TESTS PASSED") {
            break;
        }
    }
    println!("{seen}");
    assert!(
        seen.contains("ALL TESTS PASSED") && !seen.contains("SKIPPED"),
        "{seen}{:?}",
        console.diagnostics()
    );
}
