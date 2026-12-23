//! Runs NES test ROMs headlessly.
//!
//! - `nestest.nes` runs from 0xC000 (its automated mode) and is compared
//!   line by line with `nestest.log` beside it: registers and cycle counts.
//! - Blargg-style ROMs report through cartridge RAM: 0x6001-0x6003 hold
//!   DE B0 61 once they're reporting, 0x6000 is 0x80 while running, 0x81
//!   when they want the Reset button, and the result (0 = pass) after; the
//!   text starts at 0x6004.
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
    "blargg_apu_2005.07.30/09.reset_timing.nes",
    "blargg_apu_2005.07.30/10.len_halt_timing.nes",
    "blargg_apu_2005.07.30/11.len_reload_timing.nes",
    "blargg_ppu_tests_2005.09.15b/power_up_palette.nes",
    "dmc_dma_during_read4/dma_4016_read.nes",
    "mmc3_irq_tests/5.MMC3_rev_A.nes",
    "mmc3_test/6-MMC6.nes",
    "mmc3_test_2/rom_singles/6-MMC3_alt.nes",
    "pal_apu_tests/10.len_halt_timing.nes",
    "pal_apu_tests/11.len_reload_timing.nes",
    "sprdma_and_dmc_dma/sprdma_and_dmc_dma.nes",
    "sprdma_and_dmc_dma/sprdma_and_dmc_dma_512.nes",
    "sprite_overflow_tests/3.Timing.nes",
    "sprite_overflow_tests/4.Obscure.nes",
];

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

/// What an older ROM has written on the screen, if that says how it went.
fn screen_result(nes: &Nes) -> Option<Outcome> {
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
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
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

fn run(path: &Path) -> Outcome {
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
            .is_some_and(|n| n.eq_ignore_ascii_case("nestest.nes"))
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
