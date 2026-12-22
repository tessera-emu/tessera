//! Each BIOS found starts and hands over to its shell at 0x80030000: the
//! CPU, the bus and the hardware the BIOS sets up are far enough along.
//!
//! BIOS files are the user's and aren't included: point
//! `TESSERA_PSX_BIOS` at a file or a folder of them, or put them in
//! `test-roms/psx/bios/`. With none, the test says so and passes.
//!
//!   TESSERA_PSX_BIOS=path/to/bios cargo test --release -p tessera-psx --test bios -- --nocapture

use std::path::{Path, PathBuf};
use tessera_psx::machine::{Psx, SHELL_ENTRY};

fn bios_files() -> Vec<PathBuf> {
    let root = std::env::var_os("TESSERA_PSX_BIOS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/psx/bios"));
    if root.is_file() {
        return vec![root];
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bin")))
        .filter(|p| p.metadata().is_ok_and(|m| m.len() == 512 * 1024))
        .collect();
    files.sort();
    files
}

#[test]
fn each_bios_reaches_its_shell() {
    let files = bios_files();
    if files.is_empty() {
        println!("no PlayStation BIOS found; set TESSERA_PSX_BIOS (see this file)");
        return;
    }
    let mut failed = Vec::new();
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy();
        let mut psx = Psx::new(&std::fs::read(path).unwrap()).unwrap();
        match psx.run_to(SHELL_ENTRY, 300_000_000) {
            Some(n) => println!("{name}: shell after {n} instructions"),
            None => {
                println!(
                    "{name}: no shell; PC {:08x}, POST {:02x}, unmapped {:08x?}",
                    psx.cpu.pc, psx.bus.post, psx.bus.unmapped
                );
                failed.push(name.into_owned());
            }
        }
    }
    assert!(failed.is_empty(), "no shell: {failed:?}");
}
