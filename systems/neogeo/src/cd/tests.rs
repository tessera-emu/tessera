//! The machine with a disc made here, and a BIOS that is only a loop.

use tessera_core::disc::{
    Disc, DiscError, SECTOR_BYTES, Track, TrackKind, cooked_sector, sector_at,
};
use tessera_core::{InputState, StateReader, StateWriter, System};
use tessera_cpu::m68k::Bus;

use super::bios::{Kind, Shelf};
use super::board::{Board, Region, shrink_table};
use super::drive::Drive;
use super::{FASTER, NeoGeoCd};

/// A track of data, whose sectors are each full of their number, and one of
/// music: a steady level on each side.
struct Made([Track; 2]);

fn disc() -> Box<dyn Disc> {
    let track = |number, kind, start, pregap, length| Track {
        number,
        kind,
        start,
        pregap,
        length,
    };
    Box::new(Made([
        track(1, TrackKind::Mode1, 0, 0, 3000),
        track(2, TrackKind::Audio, 3150, 150, 500),
    ]))
}

const LEVELS: [i16; 2] = [8192, -4096];

impl Disc for Made {
    fn tracks(&self) -> &[Track] {
        &self.0
    }

    fn read_sector(&mut self, sector: u32, out: &mut [u8; SECTOR_BYTES]) -> Result<(), DiscError> {
        if sector < 3000 {
            cooked_sector(TrackKind::Mode1, sector, &[sector as u8; 2048], out);
        } else {
            for (i, sample) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                *sample = LEVELS[i % 2].to_le_bytes();
            }
        }
        Ok(())
    }
}

/// A BIOS that seems to be one of SNK's, and does what `code` says.
fn bios(kind: Kind, code: &[u16]) -> Vec<u8> {
    let mut data = vec![0; 0x8_0000];
    data[..8].copy_from_slice(&[0, 0x10, 0xF3, 0, 0, 0xC0, 4, 2]);
    let family: u32 = match kind {
        Kind::Cdz => 0xC0_A3E8,
        Kind::Top => 0xC0_C222,
        Kind::Front => 0xC0_C85E,
    };
    data[0x6C..0x70].copy_from_slice(&family.to_be_bytes());
    for (i, word) in code.iter().enumerate() {
        data[0x402 + i * 2..][..2].copy_from_slice(&word.to_be_bytes());
    }
    data
}

fn board() -> Board {
    let mut shelf = Shelf::default();
    shelf.add(&bios(Kind::Cdz, &[])).unwrap();
    let bios = shelf.bios(Kind::Cdz, false).unwrap().clone();
    Board::new(disc(), bios, Region::Europe)
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            crc >> 1 ^ (crc & 1) * 0xEDB8_8320
        })
    })
}

/// A command sent a nybble at a time, and what is said to it.
fn say(drive: &mut Drive, command: [u8; 9]) -> [u8; 10] {
    let sum = !(command.iter().sum::<u8>() + 5) & 0xF;
    drive.start_talk();
    for nybble in command.into_iter().chain([sum]) {
        drive.hear(nybble);
        drive.clock(1);
        drive.clock(0);
    }
    drive.start_talk();
    let reply = std::array::from_fn(|_| {
        drive.clock(2);
        let nybble = drive.tell();
        drive.clock(3);
        nybble
    });
    let sum = !(reply[..9].iter().sum::<u8>() + 5) & 0xF;
    assert_eq!(reply[9], sum, "{reply:X?}");
    reply
}

#[test]
fn the_shrink_table_is_the_chips() {
    // What the consoles' own chip has, by its checksum.
    assert_eq!(crc32(&shrink_table()), 0xE09E_253C);
}

#[test]
fn each_memory_is_reached_when_its_handed_over() {
    let mut board = board();
    // Its number at $FF0105, and the registers that take it and give it back.
    for (number, take) in [
        (0, 0xFF_0121),
        (1, 0xFF_0123),
        (4, 0xFF_0127),
        (5, 0xFF_0129),
    ] {
        let byte = |word: u16| if number == 0 { word } else { word | 0xFF00 };
        board.write_byte(0xFF_0105, 5, number);
        board.write_word(0xE0_1234, 5, 0xA55A);
        assert_eq!(board.read_word(0xE0_1234, 5), 0xFFFF, "{number} isn't ours");
        board.write_byte(take, 5, 1);
        for (at, word) in [(0, 0xA53C), (2, 0x0FF1), (0x40, 0x8001), (0x42, 0x1234)] {
            board.write_word(0xE0_1200 + at, 5, word);
            assert_eq!(board.read_word(0xE0_1200 + at, 5), byte(word), "{number}");
        }
        assert_eq!(board.read_word(0xE0_1200, 5), byte(0xA53C), "{number}");
        board.write_byte(take + 0x20, 5, 0);
        assert_eq!(board.read_word(0xE0_1200, 5), 0xFFFF, "{number} went back");
    }
}

#[test]
fn the_mover_fills_and_copies() {
    let mut board = board();
    let mut go = |mode: u16, from: u32, to: u32, value: u16, count: u32| {
        board.write_byte(0xFF_0061, 5, 0);
        for (at, long) in [(0xFF_0064, from), (0xFF_0068, to), (0xFF_0070, count)] {
            board.write_word(at, 5, (long >> 16) as u16);
            board.write_word(at + 2, 5, long as u16);
        }
        board.write_word(0xFF_006C, 5, value);
        board.write_word(0xFF_007E, 5, mode);
        board.write_byte(0xFF_0061, 5, 0x40);
        [0u32, 2, 4, 6].map(|at| board.read_word(0x1_0000 + at, 5))
    };
    assert_eq!(
        go(0xFFCD, 0x1_0000, 0, 0xBEEF, 3),
        [0xBEEF, 0xBEEF, 0xBEEF, 0]
    );
    assert_eq!(go(0xFEF5, 0x1_0000, 0, 0, 2), [1, 0, 1, 4]);
    go(0xFFCD, 0x2_0000, 0, 0x1234, 4);
    assert_eq!(go(0xFE3D, 0x2_0000, 0x1_0000, 0, 2), [0x1234, 0x1234, 1, 4]);
    // A byte to a word.
    assert_eq!(go(0xF2DD, 0x2_0000, 0x1_0000, 0, 1), [0x3412, 0x1234, 1, 4]);
}

#[test]
fn the_drive_says_what_is_on_the_disc() {
    let mut drive = Drive::new(disc());
    // The first and the last track, where the second starts and where it ends.
    assert_eq!(
        say(&mut drive, [2, 0, 0, 4, 0, 0, 0, 0, 0])[..6],
        [9, 4, 0, 1, 0, 2]
    );
    assert_eq!(
        say(&mut drive, [2, 0, 0, 5, 0, 2, 0, 0, 0])[..9],
        [9, 5, 0, 0, 4, 4, 0, 0, 2]
    );
    assert_eq!(
        say(&mut drive, [2, 0, 0, 5, 0, 1, 0, 0, 0])[..9],
        [9, 5, 0, 0, 0, 2, 8, 0, 1]
    );
    assert_eq!(
        say(&mut drive, [2, 0, 0, 3, 0, 0, 0, 0, 0])[..8],
        [9, 3, 0, 0, 5, 0, 5, 0]
    );
    // What a BIOS's check of the disc wants to find at 21 seconds.
    say(&mut drive, [3, 0, 0, 0, 2, 1, 3, 0, 0]);
    assert!(drive.reads_data());
    assert_eq!(
        say(&mut drive, [2, 0, 0, 2, 0, 0, 0, 0, 0])[..6],
        [1, 2, 0, 1, 0, 5]
    );
    assert_eq!(say(&mut drive, [1, 0, 0, 0, 0, 0, 0, 0, 0])[0], 0);
    assert!(!drive.reads_data());
}

#[test]
fn the_music_plays() {
    let mut drive = Drive::new(disc());
    assert_eq!(sector_at(0, 44, 0), Some(3150));
    say(&mut drive, [3, 0, 0, 0, 4, 4, 0, 0, 0]);
    // Sectors at the disc's pace and samples at the sound chip's.
    let (sectors, heard) = (30, 30 * 55_556 / 75);
    let mut played = Vec::new();
    for _ in 0..sectors {
        drive.sector();
        played.extend((0..heard / sectors).map(|_| drive.sound()));
    }
    let levels = LEVELS.map(|l| f32::from(l) / 32768.0);
    assert!(played[10..].iter().all(|s| *s == levels));
    // And paused, silence.
    say(&mut drive, [6, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(drive.sound(), [0.0; 2]);
}

#[test]
fn a_bios_is_known_in_either_byte_order() {
    let mut shelf = Shelf::default();
    assert!(shelf.add(&[0; 0x8_0000]).is_err());
    let mut swapped = bios(Kind::Front, &[]);
    swapped
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .for_each(|w| w.swap(0, 1));
    shelf.add(&swapped).unwrap();
    // The only one there is, until there's the one asked for.
    assert_eq!(shelf.bios(Kind::Top, false).unwrap().kind, Kind::Front);
    shelf.add(&bios(Kind::Top, &[])).unwrap();
    assert_eq!(shelf.bios(Kind::Top, false).unwrap().kind, Kind::Top);
    let mut universe = bios(Kind::Cdz, &[]);
    universe[0x1000..0x1008].copy_from_slice(b"UNIVERSE");
    shelf.add(&universe).unwrap();
    assert!(shelf.bios(Kind::Cdz, true).unwrap().universe);
    assert!(!shelf.bios(Kind::Cdz, false).unwrap().universe);
}

/// It counts in the program's memory and the saves'.
const COUNTS: &[u16] = &[
    0x5279, 0x0010, 0x0000, // ADDQ.W #1, $100000
    0x33F9, 0x0010, 0x0000, 0x0080, 0x0000, // MOVE.W $100000, $800000
    0x60EE, // BRA to the start
];

fn console(code: &[u16]) -> NeoGeoCd {
    let mut console = NeoGeoCd::new(disc());
    assert!(console.missing_firmware().is_some());
    console.run_frame(&InputState::default());
    console
        .load_bios("neocdz.zip", &bios(Kind::Cdz, code))
        .unwrap();
    assert!(console.missing_firmware().is_none());
    console
}

fn state(console: &NeoGeoCd) -> Vec<u8> {
    let mut w = StateWriter::new();
    console.save_state(&mut w);
    w.into_bytes()
}

#[test]
fn a_state_goes_on_the_same() {
    let mut console = console(COUNTS);
    let run = |console: &mut NeoGeoCd| {
        (0..3).for_each(|_| console.run_frame(&InputState::default()));
        state(console)
    };
    let before = run(&mut console);
    let after = run(&mut console);
    assert!(before != after);
    console.load_state(&mut StateReader::new(&before)).unwrap();
    assert!(state(&console) == before);
    assert!(run(&mut console) == after);
    // The saves are there after the power goes off, and only they.
    let saves = console.battery_save().unwrap();
    assert!(saves[0] != 0);
    console.reset();
    assert!(console.battery_save().unwrap() == saves);
}

#[test]
fn loading_can_be_faster() {
    // What is counted in a picture while the disc turns.
    let count = |faster: &str| {
        let mut console = console(COUNTS);
        console.apply_setting("fast-loading", faster).unwrap();
        let counted = |console: &NeoGeoCd| {
            let mut word = [0; 2];
            assert!(console.read_memory("ram", 0x10_0000, &mut word));
            u32::from(u16::from_be_bytes(word))
        };
        let picture = |console: &mut NeoGeoCd| {
            let before = counted(console);
            console.run_frame(&InputState::default());
            counted(console).wrapping_sub(before) & 0xFFFF
        };
        picture(&mut console);
        let idle = picture(&mut console);
        let drive = &mut console.board.as_mut().unwrap().wires.drive;
        say(drive, [3, 0, 0, 0, 0, 2, 0, 0, 0]);
        picture(&mut console);
        (picture(&mut console) as f32 / idle as f32).round() as u32
    };
    assert_eq!((count("false"), count("true")), (1, FASTER));
}
