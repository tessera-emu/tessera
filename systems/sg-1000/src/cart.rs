//! The cartridges: ROM in the first 48 KB, and in a few of them memory,
//! or the socket a drawing tablet plugs into.
//!
//! Nothing in the ROM says which board it's on, so the ones with more
//! than ROM are known by their CRC-32, from MAME's list of the console's
//! games (`hash/sg1000.xml`, public domain).

use tessera_core::{StateError, StateReader, StateWriter};

/// What a cartridge has besides its ROM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Board {
    Plain,
    /// More ROM than the processor sees at once, in banks of 16 KB chosen
    /// by writes to the last three addresses, as Sega's later cartridges
    /// have it. Only homebrew does this here.
    Banked,
    /// *Othello*'s 2 KB at $8000.
    Othello,
    /// *The Castle*'s 8 KB at $8000.
    Castle,
    /// The Taiwanese adapter known as type A: 8 KB at $2000, over the ROM.
    TypeA,
    /// The one known as type B: 8 KB at $C000, in place of the console's.
    TypeB,
    /// Sega's BASIC cartridges: 32 KB from $8000 up.
    Basic,
    /// The SC-3000's *Music Editor*: 16 KB at $8000.
    Music,
    /// *Terebi Oekaki*'s drawing tablet.
    Tablet,
}

const BOARDS: &[(u32, Board)] = &[
    (0xAF4F_14BC, Board::Othello), // Othello
    (0x1D1A_0CA3, Board::Othello), // Othello, Taiwan
    (0x092F_29D6, Board::Castle),  // The Castle
    (0xCE56_48C3, Board::TypeA),   // Bomberman Special (Dahjee)
    (0xFC87_463C, Board::TypeA),   // Yie Ar Kung-Fu II
    (0x2233_97A1, Board::TypeA),   // King's Valley
    (0x281D_2888, Board::TypeA),   // Knightmare
    (0xDF7C_BFA5, Board::TypeA),   // Pippols
    (0x306D_5F78, Board::TypeA),   // Rally-X (Dahjee)
    (0x29E0_47CC, Board::TypeA),   // Road Fighter (Jumbo)
    (0xC550_B4F0, Board::TypeA),   // TwinBee
    (0x5CBD_1163, Board::TypeA),   // Tank Battalion
    (0x2E71_66D5, Board::TypeA),   // The Legend of Kage
    (0xE081_6BB7, Board::TypeA),   // Star Soldier
    (0x69FC_1494, Board::TypeB),   // Bomberman Special
    (0x2E36_6CCF, Board::TypeB),   // The Castle, from the MSX
    (0xFFC4_EE3F, Board::TypeB),   // Magical Kid Wiz
    (0xAAAC_12CF, Board::TypeB),   // Rally-X
    (0xD2ED_D329, Board::TypeB),   // Road Fighter
    (0xD5E9_19C1, Board::Basic),   // Link World
    (0x78A3_7CBC, Board::Basic),   // Home BASIC
    (0x5D9F_11CA, Board::Basic),   // BASIC Level 3
    (0xF691_F9C7, Board::Othello), // BASIC Level 2
    (0xCDF7_BDF3, Board::Othello), // BASIC Level 2 1.0b
    (0xB7EC_1307, Board::Othello), // BASIC Level 2 (Export)
    (0x2EC2_8526, Board::Music),   // Music
    (0x6220_10E1, Board::Music),   // Music Editor
    (0xDD4A_661B, Board::Tablet),  // Terebi Oekaki
];

impl Board {
    /// The board a game is on, by its CRC-32.
    pub fn of(rom: &[u8], crc32: u32) -> Board {
        match BOARDS.iter().find(|b| b.0 == crc32) {
            Some(&(_, board)) => board,
            None if rom.len() > 0xC000 => Board::Banked,
            None => Board::Plain,
        }
    }

    /// Where its memory is, and how much there is.
    pub fn ram(self) -> Option<(u16, usize)> {
        match self {
            Board::Othello => Some((0x8000, 0x800)),
            Board::Castle => Some((0x8000, 0x2000)),
            Board::TypeA => Some((0x2000, 0x2000)),
            Board::TypeB => Some((0xC000, 0x2000)),
            Board::Basic => Some((0x8000, 0x8000)),
            Board::Music => Some((0x8000, 0x4000)),
            Board::Plain | Board::Banked | Board::Tablet => None,
        }
    }

    /// The place in its memory an address is, if it's there: the smaller
    /// memories come round again until the end of their 8 KB, or of the
    /// 16 KB the console's own would have.
    fn place(self, addr: u16) -> Option<usize> {
        let (start, size) = self.ram()?;
        let last = match self {
            Board::TypeB | Board::Basic => 0xFFFF,
            Board::Music => 0xBFFF,
            _ => start + 0x1FFF,
        };
        (start..=last)
            .contains(&addr)
            .then(|| usize::from(addr - start) % size)
    }
}

/// The tablet: a plate the pen is pressed on, read one axis at a time.
#[derive(Default)]
pub struct Tablet {
    /// Where the pen touches, in dots of the picture.
    pub pen: Option<(u8, u8)>,
    across: bool,
    busy: bool,
}

pub struct Cart {
    rom: Vec<u8>,
    pub board: Board,
    pub ram: Vec<u8>,
    /// Which 16 KB are in each third of the ROM's addresses.
    banks: [u8; 3],
    pub tablet: Tablet,
}

impl Cart {
    pub fn new(rom: &[u8], board: Board) -> Cart {
        Cart {
            rom: rom.to_vec(),
            board,
            ram: vec![0; board.ram().map_or(0, |r| r.1)],
            banks: [0, 1, 2],
            tablet: Tablet::default(),
        }
    }

    /// The same cartridge with the power just come on.
    pub fn fresh(&self, board: Board) -> Cart {
        Cart::new(&self.rom, board)
    }

    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    /// What it answers with, if anything on it does: the console's memory
    /// is behind it.
    #[inline]
    pub fn read(&mut self, addr: u16) -> Option<u8> {
        if let Some(value) = self.board.place(addr).map(|at| self.ram[at]) {
            return Some(value);
        }
        if self.board == Board::Tablet && addr >= 0x6000 {
            return self.read_tablet(addr);
        }
        if addr >= 0xC000 {
            return None;
        }
        // The first kilobyte is never switched, for the vectors.
        let at = if self.board == Board::Banked && addr >= 0x400 {
            (usize::from(self.banks[usize::from(addr >> 14)]) << 14 | usize::from(addr & 0x3FFF))
                % self.rom.len()
        } else {
            usize::from(addr)
        };
        Some(self.rom.get(at).copied().unwrap_or(0xFF))
    }

    /// Whether the cartridge took it, so that the console's memory doesn't.
    pub fn write(&mut self, addr: u16, value: u8) -> bool {
        if let Some(at) = self.board.place(addr) {
            self.ram[at] = value;
            return true;
        }
        match (self.board, addr) {
            // The console's memory has these too.
            (Board::Banked, 0xFFFD..) => self.banks[usize::from(addr - 0xFFFD)] = value,
            (Board::Tablet, 0x6000..=0x7FFF) => {
                self.tablet.across = value & 1 != 0;
                self.tablet.busy = true;
            }
            _ => {}
        }
        false
    }

    fn read_tablet(&mut self, addr: u16) -> Option<u8> {
        match addr {
            // Whether it's still measuring, which it is the first time it's
            // asked, and whether the pen is off it.
            0x8000..=0x9FFF => Some(
                u8::from(std::mem::take(&mut self.tablet.busy)) << 7
                    | u8::from(self.tablet.pen.is_none()),
            ),
            0xA000..=0xBFFF => Some(match self.tablet.pen {
                Some((x, _)) if self.tablet.across => x,
                Some((_, y)) => y + 0x20,
                None => 0,
            }),
            0xC000.. => None,
            _ => Some(0xFF),
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.blob(&self.ram);
        w.bytes(&self.banks);
        w.bool(self.tablet.across);
        w.bool(self.tablet.busy);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        // The memory is as big as the board's was: another was chosen.
        let ram = r.blob()?;
        if ram.len() != self.ram.len() {
            return Err(StateError::UnexpectedEof);
        }
        self.ram.copy_from_slice(ram);
        r.bytes_into(&mut self.banks)?;
        self.tablet.across = r.bool()?;
        self.tablet.busy = r.bool()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ROM whose bytes say which 256 of it they're in.
    fn rom(size: usize) -> Vec<u8> {
        (0..size).map(|i| (i >> 8) as u8).collect()
    }

    #[test]
    fn each_boards_memory_is_where_it_should_be() {
        for (board, inside, outside) in [
            (
                Board::Othello,
                &[0x8000, 0x8800, 0x9FFF][..],
                &[0x7FFF, 0xA000, 0xC000][..],
            ),
            (Board::Castle, &[0x8000, 0x9FFF], &[0x7FFF, 0xA000]),
            (Board::TypeA, &[0x2000, 0x3FFF], &[0x1FFF, 0x4000, 0xC000]),
            (Board::TypeB, &[0xC000, 0xDFFF, 0xE000], &[0xBFFF]),
            (Board::Basic, &[0x8000, 0xC000, 0xFFFF], &[0x7FFF]),
            (Board::Music, &[0x8000, 0xBFFF], &[0x7FFF, 0xC000]),
        ] {
            let mut cart = Cart::new(&rom(0xC000), board);
            for &addr in inside {
                assert!(cart.write(addr, 0x5A), "{board:?} {addr:04X}");
                assert_eq!(cart.read(addr), Some(0x5A));
                cart.write(addr, 0);
            }
            for &addr in outside {
                assert!(!cart.write(addr, 0x5A), "{board:?} {addr:04X}");
                assert_eq!(
                    cart.read(addr),
                    (addr < 0xC000).then_some((addr >> 8) as u8)
                );
            }
        }
        // 2 KB comes round four times in Othello's 8.
        let mut cart = Cart::new(&rom(0x8000), Board::Othello);
        cart.write(0x8001, 7);
        assert_eq!(cart.read(0x9801), Some(7));
    }

    #[test]
    fn past_the_end_of_the_rom_nothing_answers() {
        let mut cart = Cart::new(&rom(0x2000), Board::Plain);
        assert_eq!(
            (cart.read(0x1FFF), cart.read(0x2000), cart.read(0xC000)),
            (Some(0x1F), Some(0xFF), None)
        );
    }

    #[test]
    fn a_long_rom_is_seen_in_banks() {
        let rom: Vec<u8> = (0..0x2_0000).map(|i| (i >> 14) as u8).collect();
        assert_eq!(Board::of(&rom, 0), Board::Banked);
        let mut cart = Cart::new(&rom, Board::Banked);
        assert_eq!(
            [0, 0x4000, 0x8000].map(|a| cart.read(a)),
            [Some(0), Some(1), Some(2)]
        );
        // The console's memory is written too.
        for (addr, bank) in [(0xFFFD, 3), (0xFFFE, 6), (0xFFFF, 9)] {
            assert!(!cart.write(addr, bank));
        }
        assert_eq!(
            [0, 0x400, 0x4000, 0x8000].map(|a| cart.read(a)),
            [Some(0), Some(3), Some(6), Some(1)]
        );
    }

    #[test]
    fn the_tablet_gives_one_axis_at_a_time() {
        let mut cart = Cart::new(&rom(0x2000), Board::Tablet);
        assert_eq!((cart.read(0x8000), cart.read(0xA000)), (Some(1), Some(0)));
        cart.tablet.pen = Some((200, 100));
        cart.write(0x6000, 1);
        assert_eq!(
            (cart.read(0x8000), cart.read(0x8000), cart.read(0xA000)),
            (Some(0x80), Some(0), Some(200))
        );
        cart.write(0x6000, 0);
        assert_eq!(cart.read(0xA000), Some(132));
    }

    #[test]
    fn a_board_is_listed_once() {
        for (i, (crc, _)) in BOARDS.iter().enumerate() {
            assert!(BOARDS[..i].iter().all(|b| b.0 != *crc), "{crc:08X}");
        }
    }
}
