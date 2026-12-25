//! Test ROMs on the whole machine.
//!
//! The ROMs aren't in the repository: `tools/fetch-gba-test-roms.sh`
//! downloads them into `test-roms/gba`, which is where this looks unless
//! `TESSERA_GBA_TEST_ROMS` points elsewhere. With no ROMs present the test
//! prints a notice and passes.
//!
//! - `TESSERA_GBA_BIOS=file` runs them from the handheld's BIOS. Without
//!   it they start as the BIOS would leave them, and the ROMs that call
//!   the BIOS are skipped.
//! - `TESSERA_GBA_SHOTS=folder` writes each ROM's last picture there as a
//!   PNG, for the ROMs that only a look can judge.
//!
//!     cargo test --release -p tessera-gba --test test_roms -- --nocapture

use std::path::{Path, PathBuf};

use tessera_core::{Button, InputState, System};
use tessera_gba::Gba;

fn roms_dir() -> PathBuf {
    std::env::var_os("TESSERA_GBA_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/gba"))
}

fn bios() -> Option<Vec<u8>> {
    std::fs::read(std::env::var_os("TESSERA_GBA_BIOS")?).ok()
}

fn find_roms(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            find_roms(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gba")) {
            out.push(p);
        }
    }
}

fn save_png(path: &Path, width: u32, height: u32, pixels: &[u8]) {
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().unwrap().write_image_data(pixels).unwrap();
}

/// All the pictures on one sheet, six across, in the order they ran.
fn save_sheet(path: &Path, frames: &[Vec<u8>]) {
    const ACROSS: usize = 6;
    let (w, h) = (240, 160);
    let rows = frames.len().div_ceil(ACROSS);
    let mut sheet = vec![0u8; ACROSS * w * rows * h * 4];
    for (i, frame) in frames.iter().enumerate() {
        let (left, top) = (i % ACROSS * w, i / ACROSS * h);
        for y in 0..h {
            let to = ((top + y) * ACROSS * w + left) * 4;
            sheet[to..to + w * 4].copy_from_slice(&frame[y * w * 4..(y + 1) * w * 4]);
        }
    }
    save_png(path, (ACROSS * w) as u32, (rows * h) as u32, &sheet);
}

/// The text on background 0, where NanoBoyAdvance's tests print: tiles are
/// numbered as their characters.
fn screen_text(gba: &Gba) -> String {
    let ppu = &gba.bus.ppu;
    let base = (ppu.bgcnt[0] as usize >> 8 & 31) * 0x800;
    let mut text = String::new();
    for row in 0..20 {
        let line: String = (0..30)
            .map(|col| match ppu.vram[base + (row * 32 + col) * 2] {
                tile @ 32..127 => tile as char,
                _ => '?',
            })
            .collect();
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text
}

/// What such a test says of itself: how many of its checks passed.
fn verdict(text: &str) -> Option<Result<(), String>> {
    if text.contains("congratulations!") {
        return Some(Ok(()));
    }
    let number = |label: &str| text.lines().find_map(|l| l.strip_prefix(label)?.trim().parse::<u32>().ok());
    let failed: Vec<&str> = text.lines().filter(|l| l.contains("FAIL")).map(str::trim).collect();
    // Some fill the screen and never get to their totals.
    let passed = text.lines().filter(|l| l.contains("PASS")).count() as u32;
    let (pass, total) = match (number("pass:"), number("total:")) {
        (Some(pass), Some(total)) => (pass, total),
        _ if failed.is_empty() && passed == 0 => return None,
        _ if failed.is_empty() => return Some(Ok(())),
        _ => (passed, passed + failed.len() as u32),
    };
    Some(Err(format!("{pass} of {total}: {}", failed.join("; "))))
}

/// Start a ROM and run it for `frames` after the BIOS, if there is one,
/// has handed over.
fn run(path: &Path, frames: usize) -> Gba {
    let mut gba = Gba::new(std::fs::read(path).unwrap());
    let mut boot = 0;
    if let Some(bios) = bios() {
        gba.set_bios(&bios).unwrap();
        // The logo takes a few seconds.
        boot = 300;
    }
    for _ in 0..boot + frames {
        gba.run_frame(&InputState::default());
    }
    gba
}

#[test]
fn test_roms() {
    let dir = roms_dir();
    let mut roms = Vec::new();
    find_roms(&dir, &mut roms);
    roms.sort();
    if roms.is_empty() {
        println!("no GBA test ROMs in {}: run tools/fetch-gba-test-roms.sh", dir.display());
        return;
    }
    let shots = std::env::var_os("TESSERA_GBA_SHOTS").map(PathBuf::from);
    if let Some(dir) = &shots {
        std::fs::create_dir_all(dir).unwrap();
    }
    // jsmolka's tests that leave the first failed test's number in R12.
    let numbered = [
        "arm/arm.gba",
        "thumb/thumb.gba",
        "memory/memory.gba",
        "nes/nes.gba",
        "bios/bios.gba",
        "save/none.gba",
        "save/sram.gba",
        "save/flash64.gba",
        "save/flash128.gba",
        "unsafe/unsafe.gba",
    ];
    // What's known to fail, and of how many checks it passes.
    let known = [
        // Both are in the collection's archive: "replaced or deemed unfit
        // for purpose".
        //
        // `IE` cleared three cycles after a timer is started: the
        // handheld's handler runs, at four it doesn't, from five it
        // does. Here it's from five, when the interrupt is taken before
        // the write. Nothing that goes by time alone gives the
        // handheld's three (NanoBoyAdvance's own source asks the same).
        ("hw-test/archive/irq/cancel-irq-ie/cancel-irq-ie.gba", "7 of 8"),
        // Its first check times a transfer from a loop of seven cycles
        // that has kept its place since the BIOS last waited, 2.6 million
        // cycles back: two out there, in sevens, the same from either
        // BIOS. The checks that measure the transfer against the line
        // all pass.
        ("hw-test/archive/ppu/exact-timing/exact-timing.gba", "6 of 7"),
    ];
    let mut failures = Vec::new();
    let mut frames = Vec::new();
    for path in &roms {
        let name = path.strip_prefix(&dir).unwrap().to_string_lossy().replace('\\', "/");
        let gba = run(path, 120);
        if let Some(dir) = &shots {
            let frame = gba.framebuffer();
            save_png(&dir.join(name.replace('/', "_").replace(".gba", ".png")), frame.width, frame.height, &frame.pixels);
            frames.push(frame.pixels.clone());
        }
        let Some(_) = numbered.iter().find(|n| name == format!("gba-tests/{n}")) else {
            // These time themselves from how the BIOS leaves the machine.
            let judged = name.starts_with("hw-test/") && bios().is_some();
            match verdict(&screen_text(&gba)).filter(|_| judged) {
                Some(Ok(())) => println!("PASS {name}"),
                Some(Err(why)) if known.iter().any(|(n, score)| *n == name && why.starts_with(score)) => {
                    println!("KNOWN {name}: {why}");
                }
                Some(Err(why)) => {
                    println!("FAIL {name}: {why}");
                    failures.push(name);
                }
                None => println!("RAN  {name}"),
            }
            continue;
        };
        match gba.cpu.r[12] {
            0 => println!("PASS {name}"),
            n => {
                println!("FAIL {name}: test {n}");
                failures.push(name);
            }
        }
    }
    if let Some(dir) = &shots {
        save_sheet(&dir.join("sheet.png"), &frames);
    }
    assert!(failures.is_empty(), "{} failed: {failures:?}", failures.len());
}

/// ARMWrestler shows its results a screen at a time and only a look can
/// judge them: with `TESSERA_GBA_SHOTS` set, this picks each of its tests
/// from the menu and writes the pictures on one sheet.
#[test]
fn armwrestler() {
    let path = roms_dir().join("armwrestler/armwrestler-gba-fixed.gba");
    let Some(shots) = std::env::var_os("TESSERA_GBA_SHOTS").map(PathBuf::from) else { return };
    if !path.exists() {
        return;
    }
    std::fs::create_dir_all(&shots).unwrap();
    let mut frames = Vec::new();
    for entry in 0..7 {
        let mut gba = run(&path, 60);
        let press = |gba: &mut Gba, button| {
            let mut input = InputState::default();
            input.set(button, true);
            for _ in 0..4 {
                gba.run_frame(&input);
            }
            for _ in 0..20 {
                gba.run_frame(&InputState::default());
            }
        };
        for _ in 0..entry {
            press(&mut gba, Button::Down);
        }
        // Each test has up to three screens, a Start apart.
        for _ in 0..3 {
            press(&mut gba, Button::Start);
            frames.push(gba.framebuffer().pixels.clone());
        }
    }
    save_sheet(&shots.join("armwrestler.png"), &frames);
}

/// The mGBA suite, a group at a time. It has no ROM to download: it's
/// built from its source (github.com/mgba-emu/suite) with devkitARM, and
/// looked for at `mgba-suite/suite.gba`. Each group writes what failed to
/// the cartridge's save memory, which is what's read here.
///
/// `TESSERA_GBA_SUITE=folder` writes each group's whole log there.
#[test]
fn mgba_suite() {
    const GROUPS: [&str; 14] = [
        "memory",
        "io-read",
        "timing",
        "timer-count-up",
        "timer-irq",
        "shifter",
        "carry",
        "multiply-long",
        "bios-math",
        "dma",
        "sio-read",
        "sio-timing",
        "misc-edge",
        "video",
    ];
    let path = roms_dir().join("mgba-suite/suite.gba");
    if !path.exists() {
        return;
    }
    let logs = std::env::var_os("TESSERA_GBA_SUITE").map(PathBuf::from);
    if let Some(dir) = &logs {
        std::fs::create_dir_all(dir).unwrap();
    }
    let only = std::env::var("TESSERA_GBA_SUITE_ONLY").ok();
    for (entry, group) in GROUPS.iter().enumerate() {
        if only.as_deref().is_some_and(|o| o != *group) {
            continue;
        }
        let mut gba = run(&path, 60);
        let press = |gba: &mut Gba, button| {
            let mut input = InputState::default();
            input.set(button, true);
            for _ in 0..4 {
                gba.run_frame(&input);
            }
            for _ in 0..8 {
                gba.run_frame(&InputState::default());
            }
        };
        for _ in 0..entry {
            press(&mut gba, Button::Down);
        }
        press(&mut gba, Button::East);
        // Until the log has been still for two seconds.
        let text = |gba: &Gba| {
            let save = gba.battery_save().unwrap_or_default();
            let end = save.iter().position(|&b| b == 0 || b == 0xFF).unwrap_or(save.len());
            String::from_utf8_lossy(&save[..end]).into_owned()
        };
        let (mut log, mut still) = (String::new(), 0);
        for _ in 0..6000 {
            gba.run_frame(&InputState::default());
            let now = text(&gba);
            still = if now == log { still + 1 } else { 0 };
            log = now;
            if still == 120 {
                break;
            }
        }
        let failed = log.lines().filter(|l| l.contains("FAIL")).count();
        println!("{group}: {failed} failed");
        if let Some(dir) = &logs {
            std::fs::write(dir.join(format!("{group}.txt")), &log).unwrap();
        }
    }
}
