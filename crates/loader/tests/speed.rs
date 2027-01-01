//! Each system's emulation speed, so a change that makes one much slower
//! fails in CI (docs/development/performance.md).
//!
//! CI's machines differ, and so do builds, so it isn't measured in frames
//! per second: it's how long a fixed run takes next to a fixed piece of work
//! timed on the same machine. That comes out about the same everywhere, but
//! only about: it catches a system getting twice as slow, not a few percent.
//! The benchmark (`tessera bench`) is for those.

use std::hint::black_box;
use std::io::Write;
use std::time::{Duration, Instant};

use tessera_core::disc::{DiscError, SECTOR_BYTES, Track, TrackKind};
use tessera_core::{Disc, InputState, System};
use tessera_loader::{SystemKind, load};

/// A frame may take this much of [`work`]'s time: about twice what it takes
/// when written. Raise one only for accuracy that's worth it, and say so in
/// the performance notes.
/// The PlayStation measured 16 (OpenBIOS's animation, debug build, an
/// M-series Mac, 2026-12-18, once its devices were ticked in batches).
/// The NES measured 1.3 (its background drawn while the CPU spins, debug
/// build, a Windows desktop, 2026-12-22). The Game Boy Advance measured 5.9
/// (every dot drawn while the CPU spins, the same build and desktop,
/// 2026-12-24). The Super Nintendo measured 4.5 (every line drawn and
/// the sound unit run while the processor spins, the same build and
/// desktop, 2026-12-25). The Genesis measured 2.4 (every line drawn and
/// both sound chips run while the processor spins, the same build, an
/// M-series Mac, 2026-12-29). The SG-1000 measured 0.85 (the same, with its
/// one sound chip, 2026-12-29). The Master System measured 2.1 with its FM
/// chip and the Game Gear 1.5 (the same, 2026-12-29). The Sega CD measured
/// 3.1 beside a Genesis at 2.1 (both processors spinning, debug build, a
/// Windows desktop, 2026-12-29). The 32X measured 8.2 (all three processors
/// spinning and both pictures drawn, debug build, an M-series Mac,
/// 2026-12-30). The TurboGrafx measured 1.4 (both layers on while the
/// processor spins, debug build, an M-series Mac, 2026-12-31).
const LIMITS: &[(SystemKind, f64)] = &[(SystemKind::GameBoy, 3.2), (SystemKind::PlayStation, 32.0), (SystemKind::Nes, 2.7), (SystemKind::Gba, 12.0), (SystemKind::Snes, 11.0), (SystemKind::Megadrive, 5.0), (SystemKind::SegaCd, 7.0), (SystemKind::Sega32x, 17.0), (SystemKind::Sg1000, 1.8), (SystemKind::MasterSystem, 4.2), (SystemKind::GameGear, 3.0), (SystemKind::PcEngine, 2.9)];

/// The fixed piece of work: what an interpreter does, reading a table by
/// values that depend on the last one and branching on them.
fn work() -> u32 {
    let mut table = [0u8; 4096];
    for (i, b) in table.iter_mut().enumerate() {
        *b = (i * 167 + 13) as u8;
    }
    let (mut a, mut at) = (1u32, 0usize);
    for _ in 0..100_000 {
        let op = table[at & 4095];
        a = match op & 7 {
            0 => a.wrapping_add(op as u32),
            1 => a.rotate_left(3),
            2 => a ^ 0x9E37,
            3 => a.wrapping_mul(33),
            4 => {
                table[(a & 4095) as usize] = a as u8;
                a
            }
            5 => a.wrapping_sub(at as u32),
            6 => a >> 1,
            _ => !a,
        };
        at = at.wrapping_add(1 + (a & 3) as usize);
    }
    a
}

/// A disc of blank data sectors: no game on it, so OpenBIOS (bundled, used
/// without a BIOS) stays in its boot animation, which keeps the CPU, the
/// GTE, the GPU and the sound chip busy.
struct Blank;

impl Disc for Blank {
    fn tracks(&self) -> &[Track] {
        const T: &[Track] = &[Track { number: 1, kind: TrackKind::Mode2, start: 0, pregap: 0, length: 1000 }];
        T
    }
    fn read_sector(&mut self, _: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
        out.fill(0);
        Ok(())
    }
}

/// A system that keeps busy, made here.
fn game(kind: SystemKind) -> Box<dyn System> {
    match kind {
        SystemKind::Sega32x => {
            // Both pictures on, and three loops: the 68000's in its
            // memory, since the 32X moves the cartridge, and the SH-2s' in
            // theirs.
            let mut rom = vec![0u8; 0x1_0000];
            rom[..8].copy_from_slice(&[0, 0xFF, 0, 0, 0, 0, 2, 0]);
            rom[0x100..0x110].copy_from_slice(b"SEGA 32X        ");
            rom[0x3C0..0x3D0].copy_from_slice(b"MARS CHECK MODE ");
            // From 0x1000, 16 bytes to the memory's start, where both begin.
            for (i, value) in [0x1000u32, 0, 0x10, 0x0600_0000, 0x0600_0000].into_iter().enumerate() {
                rom[0x3D4 + i * 4..0x3D8 + i * 4].copy_from_slice(&value.to_be_bytes());
            }
            // ADD #1,R0; BRA to that; NOP
            rom[0x1000..0x1006].copy_from_slice(&[0x70, 0x01, 0xAF, 0xFD, 0x00, 0x09]);
            let code: &[u16] = &[
                0x41F9, 0x0000, 0x021C, // LEA $21C,A0
                0x43F9, 0x00FF, 0x0000, // LEA $FF0000,A1
                0x303C, 0x003F, // MOVE.W #63,D0
                0x32D8, // MOVE.W (A0)+,(A1)+
                0x51C8, 0xFFFC, // DBRA D0 to that
                0x4EF9, 0x00FF, 0x0000, // JMP $FF0000
                0x33FC, 0x8144, 0x00C0, 0x0004, // MOVE.W #$8144,$C00004
                0x33FC, 0x8C81, 0x00C0, 0x0004, // MOVE.W #$8C81,$C00004
                0x33FC, 0x0003, 0x00A1, 0x5100, // MOVE.W #3,$A15100
                0x33FC, 0x0001, 0x00A1, 0x5180, // MOVE.W #1,$A15180
                0x60FE, // BRA to itself
            ];
            for (i, word) in code.iter().enumerate() {
                rom[0x200 + i * 2..0x202 + i * 2].copy_from_slice(&word.to_be_bytes());
            }
            load("speed.32x", rom).unwrap().system
        }
        SystemKind::SegaCd => {
            // A BIOS made here: the picture on, the second processor
            // given a loop of its own and let go, and a loop. Both
            // processors spin, the gate array counts and the drive turns.
            let mut bios = vec![0u8; 0x2_0000];
            bios[..8].copy_from_slice(&[0, 0xFF, 0, 0, 0, 0, 2, 0]);
            let code: &[u16] = &[
                0x33FC, 0x8144, 0x00C0, 0x0004, // MOVE.W #$8144,$C00004
                0x33FC, 0x8C81, 0x00C0, 0x0004, // MOVE.W #$8C81,$C00004
                0x13FC, 0x0002, 0x00A1, 0x2001, // MOVE.B #2,$A12001
                0x23FC, 0x0000, 0x1000, 0x0002, 0x0000, // MOVE.L #$1000,$020000
                0x23FC, 0x0000, 0x0400, 0x0002, 0x0004, // MOVE.L #$400,$020004
                0x33FC, 0x60FE, 0x0002, 0x0400, // MOVE.W #$60FE,$020400
                0x13FC, 0x0001, 0x00A1, 0x2001, // MOVE.B #1,$A12001
                0x60FE, // BRA to itself
            ];
            for (i, word) in code.iter().enumerate() {
                bios[0x200 + i * 2..0x202 + i * 2].copy_from_slice(&word.to_be_bytes());
            }
            let mut system = Box::new(tessera_megadrive::SegaCd::new(vec![Box::new(Blank)], vec!["Disc 1".into()], 0, tessera_megadrive::Region::Americas));
            system.load_bios("bios_CD_U.bin", &bios).unwrap();
            assert_eq!(system.missing_firmware(), None);
            system
        }
        SystemKind::Megadrive => {
            // The picture on, and a loop: every line is drawn and both
            // sound chips run while the processor spins.
            let mut rom = vec![0u8; 0x1_0000];
            rom[..8].copy_from_slice(&[0, 0xFF, 0, 0, 0, 0, 2, 0]);
            rom[0x100..0x110].copy_from_slice(b"SEGA GENESIS    ");
            // MOVE.W #$8144,$C00004; MOVE.W #$8C81,$C00004; BRA to itself
            let code: [u16; 9] = [0x33FC, 0x8144, 0x00C0, 0x0004, 0x33FC, 0x8C81, 0x00C0, 0x0004, 0x60FE];
            for (i, word) in code.into_iter().enumerate() {
                rom[0x200 + i * 2..0x202 + i * 2].copy_from_slice(&word.to_be_bytes());
            }
            load("speed.md", rom).unwrap().system
        }
        SystemKind::Sg1000 => {
            // The picture on, and a loop: every line is drawn and the
            // sound chip runs while the processor spins.
            let mut rom = vec![0u8; 0x8000];
            // LD A,$C0; OUT ($BF),A; LD A,$81; OUT ($BF),A; JR to itself
            rom[..10].copy_from_slice(&[0x3E, 0xC0, 0xD3, 0xBF, 0x3E, 0x81, 0xD3, 0xBF, 0x18, 0xFE]);
            load("speed.sg", rom).unwrap().system
        }
        SystemKind::MasterSystem | SystemKind::GameGear => {
            // The same in its own mode, with sprites. No header, so the
            // Master System is Japan's, with the FM chip.
            let mut rom = vec![0u8; 0x8000];
            // LD HL,$0020; LD BC,$04BF; OTIR; JR to itself
            rom[..10].copy_from_slice(&[0x21, 0x20, 0x00, 0x01, 0xBF, 0x04, 0xED, 0xB3, 0x18, 0xFE]);
            rom[0x20..0x24].copy_from_slice(&[0x04, 0x80, 0xC0, 0x81]);
            load(if kind == SystemKind::GameGear { "speed.gg" } else { "speed.sms" }, rom).unwrap().system
        }
        SystemKind::GameBoy => {
            // The benchmark's: a loop that moves the background all through
            // every line.
            let mut rom = vec![0u8; 0x8000];
            rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
            rom[0x104..0x108].copy_from_slice(&[0xCE, 0xED, 0x66, 0x66]);
            // loop: LDH A,(LY); LDH (SCX),A; JR loop
            rom[0x150..0x156].copy_from_slice(&[0xF0, 0x44, 0xE0, 0x43, 0x18, 0xFA]);
            load("speed.gb", rom).unwrap().system
        }
        SystemKind::PlayStation => Box::new(tessera_psx::PlayStation::new(Box::new(Blank))),
        SystemKind::Nes => {
            // The background and sprites on, and a loop: the PPU draws every
            // line while the CPU spins.
            let mut rom = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            rom.resize(16 + 0x4000 + 0x2000, 0);
            // LDA #$1E; STA $2001; loop: JMP loop
            rom[16..24].copy_from_slice(&[0xA9, 0x1E, 0x8D, 0x01, 0x20, 0x4C, 0x05, 0x80]);
            // Reset at 0x8000.
            rom[16 + 0x3FFC..16 + 0x3FFE].copy_from_slice(&[0x00, 0x80]);
            load("speed.nes", rom).unwrap().system
        }
        SystemKind::Gba => {
            // Four backgrounds and the sprites on, and a loop: every dot
            // is drawn while the CPU spins.
            let mut rom = vec![0; 0x200];
            let code: [u32; 4] = [
                0xE3A0_0301, // MOV R0, #0x04000000
                0xE3A0_1C1F, // MOV R1, #0x1F00
                0xE1C0_10B0, // STRH R1, [R0]
                0xEAFF_FFFE, // B .
            ];
            for (i, word) in code.into_iter().enumerate() {
                rom[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
            }
            load("speed.gba", rom).unwrap().system
        }
        SystemKind::Snes => {
            // Mode 1 with its three backgrounds and the sprites on, and a
            // loop: every line is drawn while the processor spins and the
            // sound unit waits in its boot ROM.
            let mut rom = vec![0u8; 0x8_0000];
            rom[0x7FC0..0x7FC0 + 21].copy_from_slice(b"SPEED                ");
            rom[0x7FD5..0x7FDA].copy_from_slice(&[0x20, 0x00, 0x09, 0x00, 0x01]);
            rom[0x7FDC..0x7FE0].copy_from_slice(&[0xFF, 0xFF, 0, 0]);
            rom[0x7FFC..0x7FFE].copy_from_slice(&0x8000u16.to_le_bytes());
            // SEI; LDA #$0F; STA $2100; LDA #$01; STA $2105; LDA #$1F;
            // STA $212C; loop: BRA loop
            rom[..18].copy_from_slice(&[0x78, 0xA9, 0x0F, 0x8D, 0x00, 0x21, 0xA9, 0x01, 0x8D, 0x05, 0x21, 0xA9, 0x1F, 0x8D, 0x2C, 0x21, 0x80, 0xFE]);
            load("speed.sfc", rom).unwrap().system
        }
        SystemKind::PcEngine => {
            // The background and the sprites on, and a loop.
            let mut rom = vec![0u8; 0x2000];
            #[rustfmt::skip]
            let code = [
                0x78, 0xD4,             // SEI, CSH
                0xA9, 0xFF, 0x53, 0x01, // the registers at 0
                0x03, 0x05, 0x13, 0xC0, // ST0 #5, ST1 #C0
                0x80, 0xFE,             // BRA to itself
            ];
            rom[..code.len()].copy_from_slice(&code);
            rom[0x1FFF] = 0xE0;
            load("speed.pce", rom).unwrap().system
        }
        SystemKind::PcEngineCd => unreachable!("it needs a System Card"),
        SystemKind::NeoGeo | SystemKind::NeoGeoCd => unreachable!("nothing runs yet"),
    }
}

/// The shortest of a few tries: other programs only ever make it longer.
fn shortest(tries: u32, mut run: impl FnMut()) -> Duration {
    (0..tries)
        .map(|_| {
            let from = Instant::now();
            run();
            from.elapsed()
        })
        .min()
        .unwrap()
}

#[test]
fn no_system_got_much_slower() {
    // A TurboGrafx-CD doesn't start without a System Card, and the Neo Geo
    // doesn't run yet.
    for kind in SystemKind::ALL.into_iter().filter(|k| !matches!(k, SystemKind::PcEngineCd | SystemKind::NeoGeo | SystemKind::NeoGeoCd)) {
        let (_, limit) = LIMITS.iter().find(|(k, _)| *k == kind).expect("every system has a limit here");
        let mut system = game(kind);
        let input = InputState::default();
        // Past the start, where the screen may be off.
        for _ in 0..60 {
            system.run_frame(&input);
        }
        // In turn, so a machine that slows down slows both.
        let (mut frame, mut unit) = (Duration::MAX, Duration::MAX);
        for _ in 0..10 {
            unit = unit.min(shortest(5, || {
                black_box(work());
            }));
            frame = frame.min(shortest(20, || {
                system.run_frame(&input);
            }));
        }
        let ratio = frame.as_secs_f64() / unit.as_secs_f64();
        // Straight to stderr, so the log has it when the test passes too.
        let _ = writeln!(std::io::stderr(), "{}: a frame {frame:?}, the work {unit:?}: {ratio:.2} (limit {limit})", kind.label());
        assert!(ratio <= *limit, "{}: {ratio:.2} times the fixed work a frame, over {limit}", kind.label());
    }
}
