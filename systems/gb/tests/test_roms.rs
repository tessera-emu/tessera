//! Runs the Game Boy test-ROM suites headlessly (docs/systems/gb/test-roms.md).
//! Results are read from the CPU registers (Mooneye's ROMs leave 3 5 8 13
//! 21 34 in B to L, or six 0x42 on failure), the serial port (Blargg's
//! `cpu_instrs` and `instr_timing` print "Passed"), the signature block in
//! cartridge RAM at 0xA000 (`dmg_sound`, `mem_timing-2`), or the screen
//! (`halt_bug`, `interrupt_time`). Screenshot tests (`dmg-acid2`,
//! `cgb-acid2`, Mealybug Tearoom's) are compared with a reference PNG: the
//! one of the same name beside the ROM, or Mealybug's in `expected/`.
//!
//! Test ROMs are not redistributed with Tessera, and they run locally, not
//! in CI. `tools/fetch-gb-test-roms.sh` puts them under `test-roms/gb/`;
//! `TESSERA_GB_TEST_ROMS` points elsewhere. With no ROMs present the tests
//! print a notice and pass.
//!
//! The ROMs Tessera doesn't pass yet are listed in `known-failures.txt`
//! beside this file: a test fails only when a ROM fails that isn't listed,
//! and says which listed ones pass now. `TESSERA_GB_UPDATE=1` rewrites the
//! list from the run instead.
//!
//!     cargo test --release -p tessera-gb --test test_roms -- --nocapture

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use tessera_core::{InputState, System};
use tessera_gb::{Cartridge, GameBoy};

/// Emulated time limit per ROM. cpu_instrs (all 11) needs ~55 s on hardware.
const MAX_FRAMES: usize = 60 * 120;
/// Mooneye's ROMs finish in a few seconds.
const MOONEYE_FRAMES: usize = 60 * 20;

/// Mooneye's ROMs pass with these in B, C, D, E, H and L (and send them
/// over serial).
const MOONEYE_PASSED: [u8; 6] = [3, 5, 8, 13, 21, 34];
/// And fail with these.
const MOONEYE_FAILED: [u8; 6] = [0x42; 6];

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
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("gb") || x.eq_ignore_ascii_case("gbc")) {
            out.push(p);
        }
    }
}

/// A ROM to run, on which hardware: the `model` setting ("auto", "dmg",
/// "cgb" or "sgb"). A ROM that runs on several is named with " [cgb]" or
/// " [sgb]" after its path for those.
struct Rom {
    name: String,
    path: PathBuf,
    model: &'static str,
}

/// Which hardware a ROM tests, of what Tessera emulates: an original Game
/// Boy (a DMG, revisions A to C), a Color (revision C and later) and a Super
/// Game Boy 2.
///
/// Mooneye's ROMs name the models they're for in a tag after the last
/// hyphen: `-GS` the DMG and the Super Game Boy, `-dmgABC…` the DMG, `-C`,
/// `-cgb` and `-cgbABCDE` the Color, `-S` and `-sgb2` the Super Game Boy,
/// `-dmg0`, `-cgb0`, `-mgb`, `-sgb` and `-A` other models. Untagged ones
/// pass on every model, so they run on all three. Its
/// `acceptance`, `emulator-only` and `misc` ROMs run; `madness`,
/// `manual-only` and `utils` aren't pass/fail tests.
///
/// Blargg's `oam_bug` ROMs are marked as Color games too, but the bug is
/// the DMG's. Mealybug Tearoom's run on both, each against its own
/// screenshots; the rest run as their header says ("auto").
fn models(rel: &str) -> Vec<&'static str> {
    if rel.contains("/oam_bug/") {
        return vec!["dmg"];
    }
    if rel.starts_with("mealybug/") {
        return vec!["dmg", "cgb"];
    }
    // BullyGB, not on a Super Game Boy: the DIV it expects there is marked
    // unconfirmed in its source, and isn't what the real boot ROM leaves.
    if rel.starts_with("bully/") {
        return vec!["dmg", "cgb"];
    }
    let Some(rest) = rel.strip_prefix("mooneye/") else { return vec!["auto"] };
    if !["acceptance/", "emulator-only/", "misc/"].iter().any(|d| rest.starts_with(d)) {
        return vec![];
    }
    let stem = Path::new(rest).file_stem().unwrap_or_default().to_string_lossy();
    let Some((_, tag)) = stem.rsplit_once('-') else { return vec!["dmg", "cgb", "sgb"] };
    let upper = tag.chars().all(|c| c.is_ascii_uppercase());
    let mut models = vec![];
    if tag.contains("dmgABC") || (upper && tag.contains('G')) {
        models.push("dmg");
    }
    if (upper && tag.contains('C')) || tag == "cgb" || tag.starts_with("cgbABC") {
        models.push("cgb");
    }
    if (upper && tag.contains('S')) || tag == "sgb2" {
        models.push("sgb");
    }
    models
}

/// The screenshot a ROM should end on: the PNG of the same name beside it
/// (acid2), or for Mealybug Tearoom's ROMs, the one in `expected/` for the
/// hardware (DMG-CPU B's where it differs from the earlier DMGs, else
/// DMG-blob's; CPU CGB C's on a Color).
fn reference_path(rom: &Path, model: &str) -> Option<PathBuf> {
    let beside = rom.with_extension("png");
    if beside.exists() {
        return Some(beside);
    }
    let name = rom.with_extension("png").file_name()?.to_owned();
    let expected = rom.parent()?.join("expected");
    let folders: &[&str] = if model == "cgb" { &["CPU CGB C"] } else { &["DMG-CPU B", "DMG-blob"] };
    folders.iter().map(|folder| expected.join(folder).join(&name)).find(|p| p.exists())
}

/// The ROMs under the test folder that report through the screen against
/// a reference (`screenshots`) or otherwise, on each model they test, by
/// their path in it (with `/`). Mealybug Tearoom's are all screenshot
/// tests: one with no reference for a model doesn't run on it.
fn roms(screenshots: bool) -> Vec<Rom> {
    let dir = rom_dir();
    let mut found = Vec::new();
    find_roms(&dir, &mut found);
    let mut roms = Vec::new();
    for path in found {
        let rel = path.strip_prefix(&dir).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let all = models(&rel);
        for &model in &all {
            let has_reference = reference_path(&path, model).is_some();
            if has_reference != screenshots || (!has_reference && rel.starts_with("mealybug/")) {
                continue;
            }
            let name = if all.len() > 1 && model != all[0] { format!("{rel} [{model}]") } else { rel.clone() };
            roms.push(Rom { name, path: path.clone(), model });
        }
    }
    roms.sort_by(|a, b| a.name.cmp(&b.name));
    roms
}

/// Run `test` on every ROM, on every core.
fn run_all(roms: &[Rom], test: impl Fn(&Path, &str) -> Result<(), String> + Sync) -> Vec<(String, Result<(), String>)> {
    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(rom) = roms.get(i) else { break };
                    let result = test(&rom.path, rom.model);
                    results.lock().unwrap().push((rom.name.clone(), result));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.0.cmp(&b.0));
    results
}

fn known_failures_file() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/known-failures.txt")
}

fn known_failures() -> BTreeSet<String> {
    std::fs::read_to_string(known_failures_file())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// Both tests update the one list.
static UPDATING: Mutex<()> = Mutex::new(());

/// Print each result and a summary per suite, then fail on any ROM that
/// fails and isn't a known failure (or, with `TESSERA_GB_UPDATE`, rewrite
/// the list from this run).
fn grade(results: Vec<(String, Result<(), String>)>) {
    let known = known_failures();
    let mut per_suite: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut new_failures = Vec::new();
    let mut now_pass = Vec::new();
    for (name, result) in &results {
        // By folder, two deep: blargg/cpu_instrs, mooneye/acceptance, mealybug.
        let folders: Vec<&str> = name.split('/').collect();
        let suite = folders[..(folders.len() - 1).min(2)].join("/");
        let counts = per_suite.entry(suite).or_default();
        counts.1 += 1;
        match result {
            Ok(()) => {
                counts.0 += 1;
                eprintln!("PASS {name}");
                if known.contains(name) {
                    now_pass.push(name.clone());
                }
            }
            Err(why) => {
                let why: Vec<&str> = why.trim().lines().take(4).collect();
                eprintln!("FAIL {name}: {}", why.join(" / "));
                if !known.contains(name) {
                    new_failures.push(name.clone());
                }
            }
        }
    }
    eprintln!("\n| Suite | Passed |\n|---|---|");
    for (suite, (passed, total)) in &per_suite {
        eprintln!("| {suite} | {passed} of {total} |");
    }
    eprintln!();

    if std::env::var_os("TESSERA_GB_UPDATE").is_some() {
        let _lock = UPDATING.lock().unwrap();
        let ran: BTreeSet<&String> = results.iter().map(|(n, _)| n).collect();
        let mut list: BTreeSet<String> = known_failures().into_iter().filter(|n| !ran.contains(n)).collect();
        list.extend(results.iter().filter(|(_, r)| r.is_err()).map(|(n, _)| n.clone()));
        let mut text = String::from(
            "# Game Boy test ROMs Tessera doesn't pass yet, by their path under\n\
             # test-roms/gb. Written by TESSERA_GB_UPDATE=1 (systems/gb/tests/test_roms.rs).\n",
        );
        for name in &list {
            text.push_str(name);
            text.push('\n');
        }
        std::fs::write(known_failures_file(), text).unwrap();
        eprintln!("wrote {} known failures", list.len());
        return;
    }
    if !now_pass.is_empty() {
        eprintln!("now passing, take them off known-failures.txt: {now_pass:?}");
    }
    assert!(new_failures.is_empty(), "{} test ROMs failed that aren't known failures: {new_failures:?}", new_failures.len());
}

/// The 0xA000 protocol: bytes 1-3 are DE B0 61 once the ROM is reporting,
/// byte 0 is 0x80 while running and the result code (0 = pass) after, and
/// the text log starts at byte 4, NUL-terminated.
fn ram_result(gb: &GameBoy) -> Option<(u8, String)> {
    let mut head = [0u8; 4];
    if !gb.read_memory("cart_ram", 0, &mut head) || head[1..] != [0xDE, 0xB0, 0x61] || head[0] == 0x80 {
        return None;
    }
    let mut text = vec![0u8; 0x1000];
    gb.read_memory("cart_ram", 4, &mut text);
    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    Some((head[0], String::from_utf8_lossy(&text[..end]).into_owned()))
}

/// Some of Blargg's ROMs (`halt_bug`, `interrupt_time`) report only on
/// screen. Their text is ASCII tile numbers in the background map at 0x9800.
/// The background's tile numbers as text, for ROMs whose font is ASCII.
fn screen_text(gb: &GameBoy) -> Option<String> {
    let mut map = [0u8; 0x400];
    if !gb.read_memory("vram", 0x1800, &mut map) {
        return None;
    }
    Some(map.chunks(32).map(|row| row.iter().map(|&b| if b.is_ascii_graphic() || b == b' ' { b as char } else { ' ' }).collect::<String>().trim_end().to_string() + "\n").collect())
}

fn screen_result(gb: &GameBoy) -> Option<Result<(), String>> {
    let text = screen_text(gb)?;
    if text.contains("Passed") {
        Some(Ok(()))
    } else if text.contains("Failed") {
        Some(Err(text.trim().to_string()))
    } else {
        None
    }
}

/// Run a ROM that reports through serial, cartridge RAM or the screen.
/// With `TESSERA_SCREENSHOT_OUT` set, the screen of each failing ROM is
/// saved there (Mooneye's show the registers they checked).
fn run(path: &Path, model: &str) -> Result<(), String> {
    let mut rom = std::fs::read(path).unwrap();
    if path.ends_with("oam_bug/rom_singles/7-timing_effect.gb") {
        // It logs about 10 KB of text to its 8 KB of cartridge RAM and runs
        // over its own code at 0xC000, on hardware too. Switch the log off:
        // its `write_text_out` returns at once (RET for PUSH HL).
        const WRITE_TEXT_OUT: usize = 0x43E7;
        assert_eq!(rom[WRITE_TEXT_OUT..][..3], [0xE5, 0xF5, 0xFA], "not the 7-timing_effect this patches");
        rom[WRITE_TEXT_OUT] = 0xC9;
    }
    let cart = Cartridge::from_bytes(rom).map_err(|e| format!("bad cartridge: {e}"))?;
    let mut gb = GameBoy::new(Some(cart));
    gb.apply_setting("model", model).unwrap();
    let result = outcome(&mut gb, path);
    if result.is_err()
        && let Ok(out) = std::env::var("TESSERA_SCREENSHOT_OUT")
    {
        // Let the ROM finish drawing.
        for _ in 0..30 {
            gb.run_frame(&InputState::default());
        }
        write_png(&format!("{out}/{}-{model}.png", path.file_stem().unwrap().to_string_lossy()), &gb.framebuffer().pixels);
    }
    result
}

fn outcome(gb: &mut GameBoy, path: &Path) -> Result<(), String> {
    let input = InputState::default();
    let mooneye = path.to_string_lossy().replace('\\', "/").contains("/mooneye/");
    let frames = if mooneye { MOONEYE_FRAMES } else { MAX_FRAMES };
    let bully = path.to_string_lossy().replace('\\', "/").contains("/bully/");
    for frame in 0..frames {
        gb.run_frame(&input);
        // BullyGB stops at its first failure and says which, or that all passed.
        if bully {
            let text = screen_text(gb).unwrap_or_default();
            if text.contains("All tests OK!") {
                return Ok(());
            }
            if frame == 600 {
                return Err(text.split_whitespace().collect::<Vec<_>>().join(" "));
            }
            continue;
        }
        // Mooneye's result, in B C D E H L once it has finished.
        let r = gb.cpu_registers();
        let regs = [r.b, r.c, r.d, r.e, r.h, r.l];
        if regs == MOONEYE_PASSED {
            return Ok(());
        }
        if regs == MOONEYE_FAILED {
            return Err("failed (Mooneye)".into());
        }
        let serial = gb.serial_output();
        if serial.windows(6).any(|w| w == MOONEYE_PASSED) {
            return Ok(());
        }
        if serial.windows(6).any(|w| w == MOONEYE_FAILED) {
            return Err("failed (Mooneye)".into());
        }
        let out = String::from_utf8_lossy(serial);
        if out.contains("Passed") {
            return Ok(());
        }
        if out.contains("Failed") {
            // Let the ROM finish printing which sub-tests failed.
            for _ in 0..60 {
                gb.run_frame(&input);
            }
            return Err(String::from_utf8_lossy(gb.serial_output()).into_owned());
        }
        if let Some((code, text)) = ram_result(gb) {
            return if code == 0 { Ok(()) } else { Err(format!("result {code}\n{text}")) };
        }
        if let Some(result) = screen_result(gb) {
            return result;
        }
        if let Some(e) = gb.cpu_error() {
            return Err(format!("CPU locked: {e:?}\nserial: {out}"));
        }
    }
    Err(format!("timed out after {frames} frames at PC {:04X}\nserial: {:02X?}", gb.cpu_registers().pc, gb.serial_output()))
}

#[test]
fn serial_test_roms() {
    let roms = roms(false);
    if roms.is_empty() {
        eprintln!("no test ROMs in {}; skipping (tools/fetch-gb-test-roms.sh)", rom_dir().display());
        return;
    }
    grade(run_all(&roms, run));
}

/// The reference PNG as RGB, 160x144 (dmg-acid2's is grayscale).
fn reference(path: &Path) -> Option<Vec<[u8; 3]>> {
    let mut decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).ok()?));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let n = info.color_type.samples();
    Some(buf[..info.buffer_size()].chunks(n).map(|p| if n < 3 { [p[0]; 3] } else { [p[0], p[1], p[2]] }).collect())
}

/// Run a screenshot ROM and compare it with the PNG beside it: CGB ones
/// with color correction off, at the Color's 5 bits per channel; DMG ones
/// in the gray palette the references use.
fn screenshot(rom: &Path, model: &str) -> Result<(), String> {
    let want = reference(&reference_path(rom, model).ok_or("no reference PNG")?).ok_or("unreadable reference PNG")?;
    let cart = Cartridge::from_bytes(std::fs::read(rom).unwrap()).map_err(|e| format!("bad cartridge: {e}"))?;
    let mut gb = GameBoy::new(Some(cart));
    gb.apply_setting("model", model).unwrap();
    gb.apply_setting("color_correction", "false").unwrap();
    gb.apply_setting("palette", "gray").unwrap();
    for _ in 0..120 {
        gb.run_frame(&InputState::default());
    }
    let got = &gb.framebuffer().pixels;
    let differs = |(i, w): &(usize, &[u8; 3])| (0..3).any(|c| got[i * 4 + c] >> 3 != w[c] >> 3);
    let bad = want.iter().enumerate().filter(differs).count();
    if bad == 0 {
        return Ok(());
    }
    let first = want.iter().enumerate().position(|p| differs(&p)).unwrap();
    if let Ok(out) = std::env::var("TESSERA_SCREENSHOT_OUT") {
        write_png(&format!("{out}/{}-{model}.png", rom.file_stem().unwrap().to_string_lossy()), got);
    }
    Err(format!("{bad} pixels differ, first at ({}, {})", first % 160, first / 160))
}

#[test]
fn screenshot_test_roms() {
    let roms = roms(true);
    if roms.is_empty() {
        eprintln!("no screenshot test ROMs in {}; skipping (tools/fetch-gb-test-roms.sh)", rom_dir().display());
        return;
    }
    grade(run_all(&roms, screenshot));
}

fn write_png(path: &str, rgba: &[u8]) {
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut enc = png::Encoder::new(file, 160, 144);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgba).unwrap();
}

/// A boot ROM from `TESSERA_GB_BOOT_ROMS`, or `boot/` in the test folder.
fn boot_rom(name: &str) -> Option<Vec<u8>> {
    let dir = std::env::var_os("TESSERA_GB_BOOT_ROMS").map_or_else(|| rom_dir().join("boot"), PathBuf::from);
    std::fs::read(dir.join(name)).ok()
}

/// Mooneye's tests of the state a boot ROM leaves (`boot_div`, `boot_regs`,
/// `boot_hwio`, `boot_sclk_align`), through the real boot ROMs.
#[test]
fn boot_state_through_the_real_boot_roms() {
    let mut roms = roms(false);
    roms.retain(|r| r.path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("boot_")));
    let boots = BTreeMap::from([("dmg", "dmg_boot.bin"), ("cgb", "cgb_boot.bin"), ("sgb", "sgb2_boot.bin")].map(|(model, file)| (model, (file, boot_rom(file)))));
    roms.retain(|r| boots[r.model].1.is_some());
    if roms.is_empty() {
        eprintln!("no boot ROMs or no Mooneye tests; skipping (docs/systems/gb/test-roms.md)");
        return;
    }
    grade(run_all(&roms, |path, model| {
        let cart = Cartridge::from_bytes(std::fs::read(path).unwrap()).map_err(|e| format!("bad cartridge: {e}"))?;
        let mut gb = GameBoy::new(Some(cart));
        gb.apply_setting("model", model).unwrap();
        let (file, boot) = &boots[model];
        gb.load_bios(file, boot.as_ref().unwrap())?;
        outcome(&mut gb, path)
    }));
}
