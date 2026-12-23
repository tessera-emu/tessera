//! NES cartridges: the iNES and NES 2.0 headers, and their ROM and RAM.
//!
//! What the boards do is in [`crate::board`].

use std::fmt;

use tessera_core::{StateError, StateReader, StateWriter};

use crate::board::{Board, CHR_RAM};

/// How the console's two kilobytes of nametable RAM fill the four
/// nametables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mirroring {
    /// Nametables side by side horizontally share RAM: games scroll
    /// vertically.
    Horizontal,
    Vertical,
    SingleLower,
    SingleUpper,
    /// The cartridge brings two more kilobytes.
    FourScreen,
}

impl Mirroring {
    /// The kilobyte of nametable RAM each of the four nametables shows.
    pub fn pages(self) -> [u8; 4] {
        match self {
            Mirroring::Horizontal => [0, 0, 1, 1],
            Mirroring::Vertical => [0, 1, 0, 1],
            Mirroring::SingleLower => [0; 4],
            Mirroring::SingleUpper => [1; 4],
            Mirroring::FourScreen => [0, 1, 2, 3],
        }
    }
}

/// The TV system a game was made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Ntsc,
    Pal,
    /// Works on both.
    Multi,
    Dendy,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub mapper: u16,
    pub submapper: u8,
    pub prg_rom: usize,
    pub chr_rom: usize,
    /// CHR RAM, when the board has no CHR ROM.
    pub chr_ram: usize,
    pub prg_ram: usize,
    pub battery: bool,
    pub trainer: bool,
    pub mirroring: Mirroring,
    pub region: Region,
    pub nes2: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CartridgeError {
    NotNes,
    Truncated { expected: usize, found: usize },
    UnsupportedMapper(u16),
}

impl fmt::Display for CartridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotNes => write!(
                f,
                "no iNES header (the file should start with \"NES\" and 0x1A)"
            ),
            Self::Truncated { expected, found } => {
                write!(
                    f,
                    "the header promises {expected} bytes of game, but the file has {found}"
                )
            }
            Self::UnsupportedMapper(m) => {
                write!(f, "mapper {m} ({}) isn't supported yet", mapper_name(*m))
            }
        }
    }
}

impl std::error::Error for CartridgeError {}

/// The board's usual name, for messages.
pub fn mapper_name(mapper: u16) -> &'static str {
    match mapper {
        0 => "NROM",
        1 | 155 => "MMC1",
        2 => "UxROM",
        3 | 185 => "CNROM",
        4 => "MMC3",
        5 => "MMC5",
        7 => "AxROM",
        9 => "MMC2",
        10 => "MMC4",
        11 => "Color Dreams",
        13 => "CPROM",
        16 | 153 | 157 | 159 => "Bandai FCG",
        18 => "Jaleco SS 88006",
        19 | 210 => "Namco 163",
        21 | 22 | 23 | 25 => "VRC2/VRC4",
        24 | 26 => "VRC6",
        33 | 48 => "Taito TC0190",
        34 => "BNROM/NINA-001",
        66 => "GxROM",
        67 => "Sunsoft-3",
        68 => "Sunsoft-4",
        69 => "Sunsoft FME-7",
        71 | 232 => "Camerica",
        75 | 151 => "VRC1",
        76 | 88 | 95 | 154 | 206 => "Namco 108",
        79 => "NINA-003",
        85 => "VRC7",
        94 | 180 => "UxROM",
        118 => "TxSROM",
        119 => "TQROM",
        _ => "an unusual board",
    }
}

impl Header {
    pub const LEN: usize = 16;

    pub fn parse(data: &[u8]) -> Result<Self, CartridgeError> {
        let h = data.get(..Self::LEN).ok_or(CartridgeError::NotNes)?;
        if &h[..4] != b"NES\x1A" {
            return Err(CartridgeError::NotNes);
        }
        let nes2 = h[7] & 0x0C == 0x08;
        let mirroring = if h[6] & 0x08 != 0 {
            Mirroring::FourScreen
        } else if h[6] & 0x01 != 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
        let battery = h[6] & 0x02 != 0;
        let trainer = h[6] & 0x04 != 0;
        if nes2 {
            // Sizes: a 12-bit count of units, or exponent-multiplier form
            // when the high nibble is 0xF.
            let size = |lsb: u8, msb: u8, unit: usize| -> usize {
                if msb == 0x0F {
                    (1usize << (lsb >> 2)) * ((lsb & 3) as usize * 2 + 1)
                } else {
                    (((msb as usize) << 8) | lsb as usize) * unit
                }
            };
            let shift = |n: u8| if n == 0 { 0 } else { 64usize << n };
            let chr_rom = size(h[5], h[9] >> 4, 0x2000);
            let chr_ram = shift(h[11] & 0x0F) + shift(h[11] >> 4);
            Ok(Self {
                mapper: (h[6] >> 4) as u16 | (h[7] & 0xF0) as u16 | ((h[8] & 0x0F) as u16) << 8,
                submapper: h[8] >> 4,
                prg_rom: size(h[4], h[9] & 0x0F, 0x4000),
                chr_rom,
                chr_ram: if chr_rom == 0 && chr_ram == 0 {
                    0x2000
                } else {
                    chr_ram
                },
                prg_ram: shift(h[10] & 0x0F) + shift(h[10] >> 4),
                battery,
                trainer,
                mirroring,
                region: match h[12] & 3 {
                    0 => Region::Ntsc,
                    1 => Region::Pal,
                    2 => Region::Multi,
                    _ => Region::Dendy,
                },
                nes2,
            })
        } else {
            // Old dumping tools wrote their name over bytes 7 to 15
            // ("DiskDude!"); then byte 7 can't be trusted.
            let junk = h[12..16].iter().any(|&b| b != 0);
            let high = if junk { 0 } else { h[7] & 0xF0 };
            let chr_rom = h[5] as usize * 0x2000;
            Ok(Self {
                mapper: ((h[6] >> 4) | high) as u16,
                submapper: 0,
                prg_rom: h[4].max(1) as usize * 0x4000,
                chr_rom,
                chr_ram: if chr_rom == 0 { 0x2000 } else { 0 },
                // iNES 1 doesn't say; 8 KiB is what boards with RAM have.
                prg_ram: 0x2000,
                battery,
                trainer,
                mirroring,
                region: if !junk && h[9] & 1 != 0 {
                    Region::Pal
                } else {
                    Region::Ntsc
                },
                nes2,
            })
        }
    }

    /// Where the game's data starts: after the header and any trainer.
    /// No-Intro and DAT files hash from here.
    pub fn data_offset(&self) -> usize {
        Self::LEN + if self.trainer { 512 } else { 0 }
    }
}

pub struct Cartridge {
    pub header: Header,
    prg_rom: Vec<u8>,
    chr_rom: Vec<u8>,
    chr_ram: Vec<u8>,
    prg_ram: Vec<u8>,
    board: Board,
    /// Where each window of the board's banks starts, in bytes.
    prg_at: [usize; 4],
    chr_at: [usize; 8],
    /// Which kilobytes of the pattern tables are CHR RAM, a bit each.
    chr_in_ram: u8,
    /// Battery RAM was written since the last save.
    dirty: bool,
}

/// `data`, repeated or not until it fills whole banks of `bank` bytes.
fn whole_banks(data: &[u8], bank: usize) -> Vec<u8> {
    let len = data.len().next_multiple_of(bank).max(bank);
    if data.is_empty() {
        return vec![0; len];
    }
    data.iter().copied().cycle().take(len).collect()
}

impl Cartridge {
    pub fn from_bytes(data: &[u8]) -> Result<Self, CartridgeError> {
        let mut header = Header::parse(data)?;
        let board = Board::new(&header).ok_or(CartridgeError::UnsupportedMapper(header.mapper))?;
        let start = header.data_offset();
        let expected = start
            .saturating_add(header.prg_rom)
            .saturating_add(header.chr_rom);
        if data.len() < expected {
            return Err(CartridgeError::Truncated {
                expected,
                found: data.len(),
            });
        }
        let prg_rom = whole_banks(&data[start..start + header.prg_rom], 0x2000);
        let chr_rom = if header.chr_rom > 0 {
            whole_banks(&data[start + header.prg_rom..expected], 0x400)
        } else {
            Vec::new()
        };
        // Old headers don't mention these boards' RAM.
        header.chr_ram = match header.mapper {
            13 => 0x4000,
            119 => 0x2000,
            _ => header.chr_ram,
        };
        if header.battery && header.prg_ram == 0 {
            header.prg_ram = 0x2000;
        }
        let mut cart = Self {
            prg_rom,
            chr_rom,
            chr_ram: vec![0; header.chr_ram],
            prg_ram: vec![0; header.prg_ram],
            header,
            board,
            prg_at: [0; 4],
            chr_at: [0; 8],
            chr_in_ram: 0,
            dirty: false,
        };
        cart.remap();
        Ok(cart)
    }

    pub fn mapper_name(&self) -> &'static str {
        mapper_name(self.header.mapper)
    }

    /// Follow the board's banks.
    fn remap(&mut self) {
        let banks = &self.board.banks;
        let count = self.prg_rom.len() / 0x2000;
        self.prg_at = banks.prg.map(|b| b as usize % count * 0x2000);
        self.chr_in_ram = 0;
        for (i, &bank) in banks.chr.iter().enumerate() {
            let ram = self.chr_rom.is_empty() || bank & CHR_RAM != 0 && !self.chr_ram.is_empty();
            let count = if ram {
                self.chr_in_ram |= 1 << i;
                self.chr_ram.len() / 0x400
            } else {
                self.chr_rom.len() / 0x400
            };
            self.chr_at[i] = (bank & !CHR_RAM) as usize % count.max(1) * 0x400;
        }
    }

    fn ram_at(&self, addr: u16) -> usize {
        (self.board.banks.ram as usize * 0x2000 + (addr as usize & 0x1FFF)) % self.prg_ram.len()
    }

    /// A CPU read from 0x4020 to 0xFFFF; `None` where nothing answers.
    pub fn cpu_read(&self, addr: u16) -> Option<u8> {
        if addr >= 0x8000 {
            let at = self.prg_at[(addr >> 13 & 3) as usize];
            return Some(self.prg_rom[at + (addr as usize & 0x1FFF)]);
        }
        if addr < 0x6000 || self.prg_ram.is_empty() {
            return None;
        }
        if let Some((read, _)) = self.board.mmc6_ram(addr) {
            return read.then(|| self.prg_ram[addr as usize & 0x3FF]);
        }
        self.board
            .banks
            .ram_read
            .then(|| self.prg_ram[self.ram_at(addr)])
    }

    /// A CPU write from 0x4020 to 0xFFFF, on CPU cycle `cycle`.
    pub fn cpu_write(&mut self, addr: u16, mut v: u8, cycle: u64) {
        if (0x6000..0x8000).contains(&addr) && !self.prg_ram.is_empty() {
            let at = match self.board.mmc6_ram(addr) {
                Some((_, write)) => write.then_some(addr as usize & 0x3FF),
                None => self.board.banks.ram_write.then(|| self.ram_at(addr)),
            };
            if let Some(at) = at {
                self.prg_ram[at] = v;
                self.dirty |= self.header.battery;
            }
        }
        if self.board.answers(addr) {
            if self.board.bus_conflicts {
                v &= self.cpu_read(addr).unwrap_or(0xFF);
            }
            self.board.write(&self.header, addr, v, cycle);
            self.remap();
        }
    }

    /// The board asks for an interrupt.
    pub fn irq(&self) -> bool {
        self.board.irq()
    }

    /// The kilobyte of nametable RAM behind a PPU address from 0x2000 to
    /// 0x3EFF, and the offset in it, as one index.
    #[inline]
    pub fn nametable_index(&self, addr: u16) -> usize {
        let page = self.board.banks.nametables[(addr >> 10 & 3) as usize];
        page as usize * 0x400 + (addr as usize & 0x3FF)
    }

    /// The PPU put `addr` on its bus, on PPU dot `dot`. Some boards count
    /// lines by watching it.
    #[inline]
    pub fn ppu_address(&mut self, addr: u16, dot: u64) {
        if self.board.watches_ppu {
            self.board.ppu_address(addr, dot);
        }
    }

    /// A PPU read from pattern memory (0x0000 to 0x1FFF).
    #[inline]
    pub fn chr_read(&mut self, addr: u16) -> u8 {
        let v = self.chr_peek(addr);
        if self.board.watches_fetches && self.board.fetched(&self.header, addr) {
            self.remap();
        }
        v
    }

    /// The same, with no effect on the board.
    #[inline]
    pub fn chr_peek(&self, addr: u16) -> u8 {
        let slot = (addr >> 10 & 7) as usize;
        let at = self.chr_at[slot] + (addr as usize & 0x3FF);
        if !self.board.banks.chr_on {
            // Nothing drives the bus: the address's low byte is still on it.
            return addr as u8;
        }
        let memory = if self.chr_in_ram & 1 << slot != 0 {
            &self.chr_ram
        } else {
            &self.chr_rom
        };
        memory.get(at).copied().unwrap_or(0)
    }

    pub fn chr_write(&mut self, addr: u16, v: u8) {
        let slot = (addr >> 10 & 7) as usize;
        if self.chr_in_ram & 1 << slot != 0 && self.board.banks.chr_on {
            let at = self.chr_at[slot] + (addr as usize & 0x3FF);
            if let Some(b) = self.chr_ram.get_mut(at) {
                *b = v;
            }
        }
    }

    pub fn prg_ram(&self) -> &[u8] {
        &self.prg_ram
    }

    pub fn prg_ram_mut(&mut self) -> &mut [u8] {
        &mut self.prg_ram
    }

    pub fn has_battery(&self) -> bool {
        self.header.battery
    }

    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub fn load_battery(&mut self, data: &[u8]) -> Result<(), String> {
        let n = self.prg_ram.len();
        if data.len() < n {
            return Err(format!(
                "the save is {} bytes; this cartridge keeps {n}",
                data.len()
            ));
        }
        // Longer files are fine: other emulators sometimes append data.
        self.prg_ram.copy_from_slice(&data[..n]);
        Ok(())
    }

    /// Power cycling resets the board's registers; RAM stays.
    pub fn reset(&mut self) {
        if let Some(board) = Board::new(&self.header) {
            self.board = board;
        }
        self.remap();
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u16(self.header.mapper);
        w.blob(&self.prg_ram);
        w.blob(&self.chr_ram);
        self.board.save(w);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        // A state from another game doesn't fit.
        if r.u16()? != self.header.mapper {
            return Err(StateError::UnexpectedEof);
        }
        let ram = r.blob()?;
        let chr = r.blob()?;
        if ram.len() != self.prg_ram.len() || chr.len() != self.chr_ram.len() {
            return Err(StateError::UnexpectedEof);
        }
        let mut board = self.board.clone();
        board.load(&self.header, r)?;
        self.prg_ram.copy_from_slice(ram);
        self.chr_ram.copy_from_slice(chr);
        self.board = board;
        self.remap();
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An iNES 1 file: `prg` 16 KiB and `chr` 8 KiB banks, each byte of a
    /// bank holding its bank number.
    pub fn rom(mapper: u8, prg: u8, chr: u8, flags6: u8) -> Vec<u8> {
        let mut data = vec![
            b'N',
            b'E',
            b'S',
            0x1A,
            prg,
            chr,
            (mapper << 4) | flags6,
            mapper & 0xF0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ];
        for b in 0..prg {
            data.extend(std::iter::repeat_n(b, 0x4000));
        }
        for b in 0..chr {
            data.extend(std::iter::repeat_n(0x80 | b, 0x2000));
        }
        data
    }

    #[test]
    fn ines_header_parses() {
        let h = Header::parse(&rom(0, 2, 1, 0x03)).unwrap();
        assert_eq!(
            (h.mapper, h.prg_rom, h.chr_rom, h.chr_ram),
            (0, 0x8000, 0x2000, 0)
        );
        assert!(h.battery && !h.nes2);
        assert_eq!(h.mirroring, Mirroring::Vertical);
        assert_eq!(Header::parse(b"NOPE"), Err(CartridgeError::NotNes));
    }

    #[test]
    fn nes2_header_parses() {
        let mut data = rom(1, 16, 0, 0);
        data[7] |= 0x08; // NES 2.0
        data[8] = 0x10; // submapper 1
        data[10] = 0x70; // 8 KiB battery RAM
        data[11] = 0x07; // 8 KiB CHR RAM
        data[12] = 1; // PAL
        let h = Header::parse(&data).unwrap();
        assert!(h.nes2);
        assert_eq!(
            (h.mapper, h.submapper, h.prg_rom, h.chr_ram, h.prg_ram),
            (1, 1, 0x40000, 0x2000, 0x2000)
        );
        assert_eq!(h.region, Region::Pal);
    }

    #[test]
    fn diskdude_headers_ignore_byte_seven() {
        let mut data = rom(2, 2, 0, 0);
        data[7..16].copy_from_slice(b"DiskDude!");
        assert_eq!(Header::parse(&data).unwrap().mapper, 2);
    }

    #[test]
    fn short_files_and_unknown_boards_are_refused() {
        let data = rom(0, 2, 1, 0);
        assert!(matches!(
            Cartridge::from_bytes(&data[..100]),
            Err(CartridgeError::Truncated { .. })
        ));
        assert_eq!(
            Cartridge::from_bytes(&rom(5, 2, 1, 0)).err(),
            Some(CartridgeError::UnsupportedMapper(5))
        );
    }

    #[test]
    fn nrom_128_mirrors_its_one_bank() {
        let cart = Cartridge::from_bytes(&rom(0, 1, 1, 0)).unwrap();
        assert_eq!(cart.cpu_read(0x8000), Some(0));
        assert_eq!(cart.cpu_read(0xC000), Some(0));
    }

    #[test]
    fn uxrom_switches_the_low_bank_and_fixes_the_last() {
        let mut cart = Cartridge::from_bytes(&rom(2, 8, 0, 0)).unwrap();
        cart.cpu_write(0x8000, 3, 0);
        assert_eq!(cart.cpu_read(0x8000), Some(3));
        assert_eq!(cart.cpu_read(0xFFFF), Some(7));
        cart.chr_write(0x10, 0x55);
        assert_eq!(cart.chr_read(0x10), 0x55, "CHR RAM");
    }

    #[test]
    fn cnrom_switches_chr() {
        let mut cart = Cartridge::from_bytes(&rom(3, 2, 4, 0)).unwrap();
        cart.cpu_write(0x8000, 2, 0);
        assert_eq!(cart.chr_read(0), 0x82);
        cart.chr_write(0, 0);
        assert_eq!(cart.chr_read(0), 0x82, "CHR ROM can't be written");
    }

    fn mmc1_write(cart: &mut Cartridge, addr: u16, value: u8, cycle: &mut u64) {
        for i in 0..5 {
            *cycle += 2;
            cart.cpu_write(addr, (value >> i) & 1, *cycle);
        }
    }

    #[test]
    fn mmc1_banks_and_mirroring() {
        let mut cart = Cartridge::from_bytes(&rom(1, 8, 2, 0)).unwrap();
        let mut cycle = 0;
        // Power on: the last bank fixed at 0xC000.
        assert_eq!(cart.cpu_read(0xC000), Some(7));
        mmc1_write(&mut cart, 0xE000, 5, &mut cycle);
        assert_eq!(cart.cpu_read(0x8000), Some(5));
        mmc1_write(&mut cart, 0x8000, 0x1F, &mut cycle); // 4 KiB CHR, horizontal
        assert_eq!(cart.nametable_index(0x2400), 0, "horizontal");
        mmc1_write(&mut cart, 0xC000, 3, &mut cycle);
        assert_eq!(
            cart.chr_read(0x1000),
            0x81,
            "4 KiB bank 3 is the second half of 8 KiB bank 1"
        );
        // Writes on consecutive cycles (a read-modify-write) count once.
        cart.cpu_write(0x8000, 0x80, 100);
        cart.cpu_write(0x8000, 0x01, 101);
        assert_eq!(cart.cpu_read(0xC000), Some(7));
    }

    #[test]
    fn state_round_trips() {
        let mut cart = Cartridge::from_bytes(&rom(1, 8, 0, 2)).unwrap();
        let mut cycle = 0;
        mmc1_write(&mut cart, 0xE000, 4, &mut cycle);
        cart.cpu_write(0x6000, 0x42, 0);
        let mut w = StateWriter::new();
        cart.save(&mut w);
        let bytes = w.into_bytes();
        let mut other = Cartridge::from_bytes(&rom(1, 8, 0, 2)).unwrap();
        other.load(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(other.cpu_read(0x8000), Some(4));
        assert_eq!(other.cpu_read(0x6000), Some(0x42));
        let mut wrong = Cartridge::from_bytes(&rom(2, 8, 0, 2)).unwrap();
        assert!(wrong.load(&mut StateReader::new(&bytes)).is_err());
    }
}
