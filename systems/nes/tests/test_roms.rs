//! Runs NES test ROMs headlessly.
//!
//! - `nestest.nes` runs from 0xC000 (its automated mode) and is compared
//!   line by line with `nestest.log` beside it: registers and cycle counts.
//! - Blargg-style ROMs report through cartridge RAM: 0x6001-0x6003 hold
//!   DE B0 61 once they're reporting, 0x6000 is 0x80 while running, 0x81
//!   when they want the Reset button, and the result (0 = pass) after; the
//!   text starts at 0x6004.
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

/// Blargg ROMs that pass today, by the end of their path (in
/// christopherpow/nes-test-roms; many share a file name). The test fails
/// if one of these stops passing; the rest are reported only.
const MUST_PASS: &[&str] = &[
    "apu_mixer/dmc.nes",
    "apu_mixer/noise.nes",
    "apu_mixer/square.nes",
    "apu_mixer/triangle.nes",
    "apu_reset/4015_cleared.nes",
    "apu_reset/4017_timing.nes",
    "apu_reset/4017_written.nes",
    "apu_reset/irq_flag_cleared.nes",
    "apu_reset/len_ctrs_enabled.nes",
    "apu_reset/works_immediately.nes",
    "apu_test/apu_test.nes",
    "apu_test/rom_singles/1-len_ctr.nes",
    "apu_test/rom_singles/2-len_table.nes",
    "apu_test/rom_singles/3-irq_flag.nes",
    "apu_test/rom_singles/4-jitter.nes",
    "apu_test/rom_singles/5-len_timing.nes",
    "apu_test/rom_singles/6-irq_flag_timing.nes",
    "apu_test/rom_singles/7-dmc_basics.nes",
    "apu_test/rom_singles/8-dmc_rates.nes",
    "cpu_dummy_writes/cpu_dummy_writes_oam.nes",
    "cpu_dummy_writes/cpu_dummy_writes_ppumem.nes",
    "cpu_exec_space/test_cpu_exec_space_apu.nes",
    "cpu_exec_space/test_cpu_exec_space_ppuio.nes",
    "cpu_reset/ram_after_reset.nes",
    "cpu_reset/registers.nes",
    "instr_misc/instr_misc.nes",
    "instr_misc/rom_singles/01-abs_x_wrap.nes",
    "instr_misc/rom_singles/02-branch_wrap.nes",
    "instr_misc/rom_singles/03-dummy_reads.nes",
    "instr_misc/rom_singles/04-dummy_reads_apu.nes",
    "instr_test-v3/all_instrs.nes",
    "instr_test-v3/official_only.nes",
    "instr_test-v3/rom_singles/01-implied.nes",
    "instr_test-v3/rom_singles/02-immediate.nes",
    "instr_test-v3/rom_singles/03-zero_page.nes",
    "instr_test-v3/rom_singles/04-zp_xy.nes",
    "instr_test-v3/rom_singles/05-absolute.nes",
    "instr_test-v3/rom_singles/06-abs_xy.nes",
    "instr_test-v3/rom_singles/07-ind_x.nes",
    "instr_test-v3/rom_singles/08-ind_y.nes",
    "instr_test-v3/rom_singles/09-branches.nes",
    "instr_test-v3/rom_singles/10-stack.nes",
    "instr_test-v3/rom_singles/11-jmp_jsr.nes",
    "instr_test-v3/rom_singles/12-rts.nes",
    "instr_test-v3/rom_singles/13-rti.nes",
    "instr_test-v3/rom_singles/14-brk.nes",
    "instr_test-v3/rom_singles/15-special.nes",
    "instr_test-v5/all_instrs.nes",
    "instr_test-v5/official_only.nes",
    "instr_test-v5/rom_singles/01-basics.nes",
    "instr_test-v5/rom_singles/02-implied.nes",
    "instr_test-v5/rom_singles/03-immediate.nes",
    "instr_test-v5/rom_singles/04-zero_page.nes",
    "instr_test-v5/rom_singles/05-zp_xy.nes",
    "instr_test-v5/rom_singles/06-absolute.nes",
    "instr_test-v5/rom_singles/07-abs_xy.nes",
    "instr_test-v5/rom_singles/08-ind_x.nes",
    "instr_test-v5/rom_singles/09-ind_y.nes",
    "instr_test-v5/rom_singles/10-branches.nes",
    "instr_test-v5/rom_singles/11-stack.nes",
    "instr_test-v5/rom_singles/12-jmp_jsr.nes",
    "instr_test-v5/rom_singles/13-rts.nes",
    "instr_test-v5/rom_singles/14-rti.nes",
    "instr_test-v5/rom_singles/15-brk.nes",
    "instr_test-v5/rom_singles/16-special.nes",
    "instr_timing/instr_timing.nes",
    "instr_timing/rom_singles/1-instr_timing.nes",
    "instr_timing/rom_singles/2-branch_timing.nes",
    "nes_instr_test/rom_singles/01-implied.nes",
    "nes_instr_test/rom_singles/02-immediate.nes",
    "nes_instr_test/rom_singles/03-zero_page.nes",
    "nes_instr_test/rom_singles/04-zp_xy.nes",
    "nes_instr_test/rom_singles/05-absolute.nes",
    "nes_instr_test/rom_singles/06-abs_xy.nes",
    "nes_instr_test/rom_singles/07-ind_x.nes",
    "nes_instr_test/rom_singles/08-ind_y.nes",
    "nes_instr_test/rom_singles/09-branches.nes",
    "nes_instr_test/rom_singles/10-stack.nes",
    "nes_instr_test/rom_singles/11-special.nes",
    "oam_read/oam_read.nes",
    "ppu_read_buffer/test_ppu_read_buffer.nes",
    "ppu_vbl_nmi/rom_singles/01-vbl_basics.nes",
    "ppu_vbl_nmi/rom_singles/03-vbl_clear_time.nes",
    "ppu_vbl_nmi/rom_singles/09-even_odd_frames.nes",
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

fn run(path: &Path) -> Outcome {
    let cart = match Cartridge::from_bytes(&std::fs::read(path).unwrap()) {
        Ok(c) => c,
        Err(e) => return Outcome::Skipped(e.to_string()),
    };
    let mut nes = Nes::new(cart);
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
        // Most ROMs that report this way start within a second.
        if frame == 600 && ram_result(&nes).is_none() {
            return Outcome::Skipped("doesn't report through cartridge RAM".into());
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
    let mut regressions = Vec::new();
    let (mut passed, mut failed, mut skipped) = (0, 0, 0);
    for rom in &roms {
        let name = rom
            .strip_prefix(&dir)
            .unwrap_or(rom)
            .display()
            .to_string()
            .replace('\\', "/");
        match run(rom) {
            Outcome::Passed => {
                passed += 1;
                eprintln!("PASS {name}");
            }
            Outcome::Failed(why) => {
                failed += 1;
                eprintln!("FAIL {name}: {}", why.replace('\n', " / "));
                if MUST_PASS.iter().any(|m| name.ends_with(m)) {
                    regressions.push(name);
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
        regressions.is_empty(),
        "these used to pass: {regressions:?}"
    );
}
