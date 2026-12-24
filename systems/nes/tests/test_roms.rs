//! Runs NES test ROMs headlessly.
//!
//! - `nestest.nes` runs from 0xC000 (its automated mode) and is compared
//!   line by line with `nestest.log` beside it: registers and cycle counts.
//! - Blargg-style ROMs report through cartridge RAM: 0x6001-0x6003 hold
//!   DE B0 61 once they're reporting, 0x6000 is 0x80 while running, 0x81
//!   when they want the Reset button, and the result (0 = pass) after; the
//!   text starts at 0x6004.
//! - `AccuracyCoin.nes` runs all its tests when Start is pressed, and keeps a
//!   byte for each in RAM.
//! - Older ones only write on the screen, in tiles that are ASCII: "PASSED"
//!   or "FAILED", or a result code, where $01 is a pass.
//!
//! Test ROMs are not redistributed with Tessera. Put them under
//! `test-roms/nes/` at the workspace root (any nesting), or point
//! `TESSERA_NES_TEST_ROMS` at a directory. With none present the tests
//! print a notice and pass.
//!
//!     cargo test -p tessera-nes --test test_roms -- --nocapture

use std::path::{Path, PathBuf};

use tessera_core::{InputState, System};
use tessera_nes::{Cartridge, Nes};

const MAX_FRAMES: usize = 60 * 60;

/// ROMs that fail today, by the end of their path (in
/// christopherpow/nes-test-roms). The test fails if any other does. Why each
/// one fails is in docs/systems/nes/test-roms.md.
const KNOWN_FAILURES: &[&str] = &[
    "blargg_ppu_tests_2005.09.15b/power_up_palette.nes",
    "mmc3_irq_tests/5.MMC3_rev_A.nes",
    "mmc3_test/6-MMC6.nes",
    "mmc3_test_2/rom_singles/6-MMC3_alt.nes",
];

const ACCURACY_COIN: &str = "AccuracyCoin.nes";

/// Its tests that fail today, by name.
const KNOWN_COIN_FAILURES: &[&str] = &[];

fn rom_dir() -> PathBuf {
    std::env::var_os("TESSERA_NES_TEST_ROMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-roms/nes"))
}

fn find(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            find(&p, ext, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
            out.push(p);
        }
    }
}

/// One line of nestest.log: PC, A, X, Y, P, SP, and the CPU cycle count
/// (absent from the old log format, which counted PPU dots instead).
#[derive(Debug, PartialEq)]
struct Trace {
    pc: u16,
    a: u8,
    x: u8,
    y: u8,
    p: u8,
    sp: u8,
    cycles: Option<u64>,
}

fn parse_line(line: &str) -> Option<Trace> {
    let hex = |key: &str| -> Option<u8> {
        let at = line.find(key)? + key.len();
        u8::from_str_radix(line.get(at..at + 2)?, 16).ok()
    };
    let cycles = if line.contains("SL:") {
        None
    } else {
        let at = line.find("CYC:")? + 4;
        line[at..].split_whitespace().next()?.parse().ok()
    };
    Some(Trace {
        pc: u16::from_str_radix(line.get(..4)?, 16).ok()?,
        a: hex("A:")?,
        x: hex("X:")?,
        y: hex("Y:")?,
        p: hex("P:")?,
        sp: hex("SP:")?,
        cycles,
    })
}

#[test]
fn nestest() {
    let mut roms = Vec::new();
    find(&rom_dir(), "nes", &mut roms);
    let Some(rom) = roms.into_iter().find(|p| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("nestest.nes"))
    }) else {
        eprintln!("no nestest.nes in {}; skipping", rom_dir().display());
        return;
    };
    let log =
        std::fs::read_to_string(rom.with_extension("log")).expect("nestest.log beside nestest.nes");
    let mut nes = Nes::new(Cartridge::from_bytes(&std::fs::read(&rom).unwrap()).unwrap());
    // Automated mode: start at 0xC000 with the stack and flags the log has.
    let cpu = nes.cpu_mut();
    cpu.pc = 0xC000;
    cpu.s = 0xFD;
    cpu.p = 0x24;
    let mut lines = 0;
    for (n, line) in log.lines().enumerate() {
        let Some(want) = parse_line(line) else {
            continue;
        };
        let cpu = nes.cpu();
        let got = Trace {
            pc: cpu.pc,
            a: cpu.a,
            x: cpu.x,
            y: cpu.y,
            p: cpu.p,
            sp: cpu.s,
            cycles: want.cycles.map(|_| cpu.cycles),
        };
        assert_eq!(got, want, "nestest.log line {}: {line}", n + 1);
        nes.step()
            .unwrap_or_else(|e| panic!("line {}: {e:?}", n + 1));
        lines += 1;
    }
    // The ROM leaves its error codes in 0x02 (official) and 0x03 (unofficial).
    assert_eq!(
        (nes.peek(0x02), nes.peek(0x03)),
        (0, 0),
        "nestest's own result codes"
    );
    eprintln!("nestest: {lines} instructions match the log");
}

enum Outcome {
    Passed,
    Failed(String),
    Skipped(String),
}

fn ram_result(nes: &Nes) -> Option<(u8, String)> {
    let mut head = [0u8; 4];
    if !nes.read_memory("cart_ram", 0, &mut head) || head[1..] != [0xDE, 0xB0, 0x61] {
        return None;
    }
    let mut text = vec![0u8; 0x1000];
    nes.read_memory("cart_ram", 4, &mut text);
    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    Some((
        head[0],
        String::from_utf8_lossy(&text[..end]).trim().to_string(),
    ))
}

fn screen_text(nes: &Nes) -> String {
    let mut tiles = [0u8; 0x3C0];
    nes.read_memory("nametables", 0, &mut tiles);
    let text: String = tiles
        .iter()
        .map(|&t| {
            if (0x20..0x7F).contains(&t) {
                t as char
            } else {
                ' '
            }
        })
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What an older ROM has written on the screen, if that says how it went.
fn screen_result(nes: &Nes) -> Option<Outcome> {
    let text = screen_text(nes);
    let upper = text.to_uppercase();
    if upper.contains("FAILED") {
        return Some(Outcome::Failed(text));
    }
    if upper.contains("PASSED") {
        return Some(Outcome::Passed);
    }
    match text.strip_prefix('$') {
        Some("01") => Some(Outcome::Passed),
        Some(code) if code.len() == 2 => Some(Outcome::Failed(text)),
        _ => None,
    }
}

/// ROMs that write a checksum of what they saw, and those a console gives
/// (it depends on how the CPU and PPU line up), from their source.
const CHECKSUMS: &[(&str, &[&str])] = &[
    ("dma_2007_read.nes", &["159A7A8F", "5E3DF9C4"]),
    (
        "double_2007_read.nes",
        &["85CFD627", "F018C287", "440EF923", "E52F41A5"],
    ),
];

fn run(path: &Path) -> Outcome {
    let checksums = CHECKSUMS
        .iter()
        .find(|(name, _)| path.ends_with(name))
        .map(|(_, sums)| sums);
    let cart = match Cartridge::from_bytes(&std::fs::read(path).unwrap()) {
        Ok(c) => c,
        Err(e) => return Outcome::Skipped(e.to_string()),
    };
    let mut nes = Nes::new(cart);
    // Their old headers don't say they're for PAL.
    if path.components().any(|c| c.as_os_str() == "pal_apu_tests") {
        nes.apply_setting("region", "pal").unwrap();
    }
    let input = InputState::default();
    let mut reset_at = None;
    // After a reset 0x6000 still says 0x81 until the ROM's reset code is
    // done; only a fresh 0x81 asks again.
    let mut armed = true;
    for frame in 0..MAX_FRAMES {
        nes.run_frame(&input);
        match ram_result(&nes) {
            Some((0x81, _)) if armed => match reset_at {
                // Hold Reset for a few frames, as a person would.
                None => reset_at = Some(frame + 6),
                Some(at) if frame >= at => {
                    reset_at = None;
                    armed = false;
                    nes.soft_reset();
                }
                Some(_) => {}
            },
            Some((0x81, _)) => {}
            Some((0x80, _)) | None => armed = true,
            Some((0, _)) => return Outcome::Passed,
            Some((code, text)) => return Outcome::Failed(format!("result {code}: {text}")),
        }
        if let Some(e) = nes.cpu_error() {
            return Outcome::Failed(format!("CPU jammed: {e:?}"));
        }
        // Most ROMs that report through RAM start within a second. The rest
        // get half a minute to write on the screen.
        if frame >= 600 && frame % 60 == 0 && ram_result(&nes).is_none() {
            if let Some(sums) = checksums {
                let text = screen_text(&nes);
                return if sums.iter().any(|s| text.contains(s)) {
                    Outcome::Passed
                } else {
                    Outcome::Failed(text)
                };
            }
            if let Some(outcome) = screen_result(&nes) {
                return outcome;
            }
            if frame >= 1800 {
                return Outcome::Skipped("doesn't say how it went".into());
            }
        }
    }
    Outcome::Failed(match ram_result(&nes) {
        Some((_, text)) => format!("timed out: {text}"),
        None => "timed out without reporting".into(),
    })
}

#[test]
fn blargg_test_roms() {
    let dir = rom_dir();
    let mut roms = Vec::new();
    find(&dir, "nes", &mut roms);
    roms.retain(|p| {
        !p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("nestest.nes") || n == ACCURACY_COIN)
    });
    roms.sort();
    if roms.is_empty() {
        eprintln!("no test ROMs in {}; skipping", dir.display());
        return;
    }
    let mut unexpected = Vec::new();
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    // Each runs on its own, so they share the computer's cores.
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism().map_or(2, |n| (n.get() - 1).max(1));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                while let Some(rom) =
                    roms.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let outcome = run(rom);
                    results.lock().unwrap().push((rom, outcome));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(rom, _)| *rom);
    for (rom, outcome) in results {
        let name = rom
            .strip_prefix(&dir)
            .unwrap_or(rom)
            .display()
            .to_string()
            .replace('\\', "/");
        match outcome {
            Outcome::Passed => {
                passed += 1;
                eprintln!("PASS {name}");
            }
            Outcome::Failed(why) => {
                failed += 1;
                eprintln!("FAIL {name}: {}", why.replace('\n', " / "));
                if !KNOWN_FAILURES.iter().any(|m| name.ends_with(m)) {
                    unexpected.push(name);
                }
            }
            Outcome::Skipped(why) => {
                skipped += 1;
                eprintln!("SKIP {name}: {why}");
            }
        }
    }
    eprintln!("{passed} passed, {failed} failed, {skipped} skipped");
    assert!(
        unexpected.is_empty(),
        "not on the list of known failures: {unexpected:?}"
    );
}

/// AccuracyCoin's tests, from its own menu: page, name, and where in RAM the
/// result goes.
fn coin_tests(prg: &[u8]) -> Vec<(usize, String, usize)> {
    let word = |at: usize| u16::from_le_bytes([prg[at], prg[at + 1]]);
    let find = |what: &[u8]| prg.windows(what.len()).position(|w| w == what);
    let first = find(b"CPU Behavior\xFF").expect("the first page");
    let pages = find(&(0x8000 + first as u16).to_le_bytes()).expect("the table of pages");
    let text = |at: &mut usize| {
        let mut s = String::new();
        while prg[*at] != 0xFF {
            // A few long words are one character.
            match prg[*at] {
                0xF0 => s.push_str("(indirect)"),
                0xF1 => s.push_str("zero page"),
                0xF2 => s.push_str("absolute"),
                0xF3 => s.push_str("immediate"),
                0xF4 => s.push_str("unofficial instructions: "),
                c => s.push(c as char),
            }
            *at += 1;
        }
        *at += 1;
        s
    };
    let mut tests = Vec::new();
    // The table ends where the first page starts.
    for (page, entry) in (pages..first).step_by(2).enumerate() {
        let mut at = word(entry) as usize - 0x8000;
        text(&mut at);
        while prg[at] != 0xFF {
            let name = text(&mut at);
            tests.push((page + 1, name, word(at) as usize));
            at += 4;
        }
    }
    tests
}

#[test]
fn accuracy_coin() {
    let mut roms = Vec::new();
    find(&rom_dir(), "nes", &mut roms);
    let Some(rom) = roms
        .iter()
        .find(|p| p.file_name().is_some_and(|n| n == ACCURACY_COIN))
    else {
        eprintln!("no {ACCURACY_COIN} in {}; skipping", rom_dir().display());
        return;
    };
    let data = std::fs::read(rom).unwrap();
    let tests = coin_tests(&data[16..16 + 0x8000]);
    let mut nes = Nes::new(Cartridge::from_bytes(&data).unwrap());
    let running = |nes: &Nes| nes.peek(0x35) != 0;
    let none = InputState::default();
    let mut start = none;
    start.set(tessera_core::Button::Start, true);
    for _ in 0..120 {
        nes.run_frame(&none);
    }
    let mut frames = 0;
    while !running(&nes) && frames < 60 {
        nes.run_frame(&start);
        frames += 1;
    }
    assert!(running(&nes), "it didn't start");
    // One test puts all of RAM away for a while.
    let mut quiet = 0;
    while quiet < 300 && frames < 2 * MAX_FRAMES {
        nes.run_frame(&none);
        frames += 1;
        quiet = if running(&nes) { 0 } else { quiet + 1 };
    }
    let mut unexpected = Vec::new();
    let mut passed = 0;
    let mut count = 0;
    // The power-on pages' tests only draw what they find.
    for (page, name, at) in tests.iter().filter(|t| t.2 >= 0x400) {
        count += 1;
        let result = nes.peek(*at as u16);
        let known = KNOWN_COIN_FAILURES.contains(&name.as_str());
        // The low bits say how it went, the others which way.
        if result & 3 == 1 {
            passed += 1;
            if known {
                unexpected.push(format!("{name} passes now"));
            }
            continue;
        }
        eprintln!("FAIL page {page}, {name}: {:X}", result >> 2);
        if !known {
            unexpected.push(name.clone());
        }
    }
    eprintln!("AccuracyCoin: {passed} of {count} pass, in {frames} frames");
    assert!(!running(&nes), "it stopped at {:#06X}", nes.cpu().pc);
    assert!(unexpected.is_empty(), "not as listed: {unexpected:?}");
}
