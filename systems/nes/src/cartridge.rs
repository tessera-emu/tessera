//! NES cartridges: the iNES and NES 2.0 headers, and the boards (mappers).
//!
//! Boards: NROM (0), MMC1 (1), UxROM (2) and CNROM (3), which between them
//! cover about half the licensed library.

use std::fmt;

use tessera_core::{StateError, StateReader, StateWriter};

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
    /// The offset into nametable RAM (four kilobytes for four-screen) of a
    /// PPU address from 0x2000 to 0x3EFF.
    pub fn map(self, addr: u16) -> usize {
        let addr = addr as usize & 0x0FFF;
        let table = addr / 0x400;
        let offset = addr % 0x400;
        let bank = match self {
            Mirroring::Horizontal => table / 2,
            Mirroring::Vertical => table % 2,
            Mirroring::SingleLower => 0,
            Mirroring::SingleUpper => 1,
            Mirroring::FourScreen => table,
        };
        bank * 0x400 + offset
    }

    fn to_u8(self) -> u8 {
        self as u8
    }

    fn from_u8(v: u8) -> Self {
        match v {
            0 => Mirroring::Horizontal,
            1 => Mirroring::Vertical,
            2 => Mirroring::SingleLower,
            3 => Mirroring::SingleUpper,
            _ => Mirroring::FourScreen,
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
        1 => "MMC1",
        2 => "UxROM",
        3 => "CNROM",
        4 => "MMC3",
        5 => "MMC5",
        7 => "AxROM",
        9 => "MMC2",
        10 => "MMC4",
        11 => "Color Dreams",
        66 => "GxROM",
        69 => "Sunsoft FME-7",
        71 => "Camerica",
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

/// The board's registers.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mapper {
    Nrom,
    Mmc1 {
        shift: u8,
        count: u8,
        control: u8,
        chr0: u8,
        chr1: u8,
        prg: u8,
        last_write: u64,
    },
    Uxrom {
        bank: u8,
    },
    Cnrom {
        bank: u8,
    },
}

pub struct Cartridge {
    pub header: Header,
    prg_rom: Vec<u8>,
    /// CHR ROM, or the board's CHR RAM.
    chr: Vec<u8>,
    chr_is_ram: bool,
    prg_ram: Vec<u8>,
    mapper: Mapper,
    /// Battery RAM was written since the last save.
    dirty: bool,
}

impl Cartridge {
    pub fn from_bytes(data: &[u8]) -> Result<Self, CartridgeError> {
        let header = Header::parse(data)?;
        let mapper = match header.mapper {
            0 => Mapper::Nrom,
            1 => Mapper::Mmc1 {
                shift: 0,
                count: 0,
                control: 0x0C,
                chr0: 0,
                chr1: 0,
                prg: 0,
                last_write: u64::MAX,
            },
            2 => Mapper::Uxrom { bank: 0 },
            3 => Mapper::Cnrom { bank: 0 },
            m => return Err(CartridgeError::UnsupportedMapper(m)),
        };
        let start = header.data_offset();
        let expected = start + header.prg_rom + header.chr_rom;
        if data.len() < expected {
            return Err(CartridgeError::Truncated {
                expected,
                found: data.len(),
            });
        }
        let prg_rom = data[start..start + header.prg_rom].to_vec();
        let (chr, chr_is_ram) = if header.chr_rom > 0 {
            (data[start + header.prg_rom..expected].to_vec(), false)
        } else {
            (vec![0; header.chr_ram.max(0x2000)], true)
        };
        let prg_ram = vec![0; header.prg_ram.max(0x2000)];
        Ok(Self {
            header,
            prg_rom,
            chr,
            chr_is_ram,
            prg_ram,
            mapper,
            dirty: false,
        })
    }

    pub fn mapper_name(&self) -> &'static str {
        mapper_name(self.header.mapper)
    }

    pub fn mirroring(&self) -> Mirroring {
        match &self.mapper {
            Mapper::Mmc1 { control, .. } => match control & 3 {
                0 => Mirroring::SingleLower,
                1 => Mirroring::SingleUpper,
                2 => Mirroring::Vertical,
                _ => Mirroring::Horizontal,
            },
            _ => self.header.mirroring,
        }
    }

    fn prg_bank(&self, bank: usize, size: usize, offset: usize) -> u8 {
        let banks = (self.prg_rom.len() / size).max(1);
        self.prg_rom[(bank % banks) * size + offset]
    }

    /// A CPU read from 0x6000 to 0xFFFF.
    pub fn cpu_read(&self, addr: u16) -> Option<u8> {
        if addr < 0x6000 {
            return None;
        }
        if addr < 0x8000 {
            return Some(self.prg_ram[(addr as usize - 0x6000) % self.prg_ram.len()]);
        }
        let a = addr as usize - 0x8000;
        Some(match &self.mapper {
            Mapper::Nrom | Mapper::Cnrom { .. } => self.prg_rom[a % self.prg_rom.len()],
            Mapper::Uxrom { bank } => {
                let last = self.prg_rom.len() / 0x4000 - 1;
                let bank = if a < 0x4000 { *bank as usize } else { last };
                self.prg_bank(bank, 0x4000, a % 0x4000)
            }
            Mapper::Mmc1 {
                control, prg, chr0, ..
            } => {
                // 512 KiB boards (SUROM) pick the 256 KiB half with CHR bank 0's bit 4.
                let outer = if self.prg_rom.len() > 0x40000 {
                    *chr0 as usize & 0x10
                } else {
                    0
                };
                let banks = (self.prg_rom.len().min(0x40000) / 0x4000).max(1);
                let bank = *prg as usize & 0x0F;
                let bank = match (control >> 2) & 3 {
                    0 | 1 => (bank & !1) + a / 0x4000,
                    2 => {
                        if a < 0x4000 {
                            0
                        } else {
                            bank
                        }
                    }
                    _ => {
                        if a < 0x4000 {
                            bank
                        } else {
                            banks - 1
                        }
                    }
                };
                self.prg_bank(outer + bank % banks, 0x4000, a % 0x4000)
            }
        })
    }

    /// A CPU write from 0x6000 to 0xFFFF. `cycle` is the CPU cycle, which
    /// MMC1 needs to ignore the second of two writes in a row.
    pub fn cpu_write(&mut self, addr: u16, v: u8, cycle: u64) {
        if addr < 0x6000 {
            return;
        }
        if addr < 0x8000 {
            let len = self.prg_ram.len();
            self.prg_ram[(addr as usize - 0x6000) % len] = v;
            self.dirty |= self.header.battery;
            return;
        }
        match &mut self.mapper {
            Mapper::Nrom => {}
            Mapper::Uxrom { bank } => *bank = v,
            Mapper::Cnrom { bank } => *bank = v,
            Mapper::Mmc1 {
                shift,
                count,
                control,
                chr0,
                chr1,
                prg,
                last_write,
            } => {
                let consecutive = *last_write != u64::MAX && cycle == last_write.wrapping_add(1);
                *last_write = cycle;
                if consecutive {
                    return;
                }
                if v & 0x80 != 0 {
                    *shift = 0;
                    *count = 0;
                    *control |= 0x0C;
                    return;
                }
                *shift |= (v & 1) << *count;
                *count += 1;
                if *count == 5 {
                    let value = *shift;
                    match (addr >> 13) & 3 {
                        0 => *control = value,
                        1 => *chr0 = value,
                        2 => *chr1 = value,
                        _ => *prg = value,
                    }
                    *shift = 0;
                    *count = 0;
                }
            }
        }
    }

    fn chr_index(&self, addr: u16) -> usize {
        let a = addr as usize & 0x1FFF;
        let len = self.chr.len();
        match &self.mapper {
            Mapper::Nrom | Mapper::Uxrom { .. } => a % len,
            Mapper::Cnrom { bank } => (*bank as usize * 0x2000 + a) % len,
            Mapper::Mmc1 {
                control,
                chr0,
                chr1,
                ..
            } => {
                if control & 0x10 == 0 {
                    ((*chr0 as usize & 0x1E) * 0x1000 + a) % len
                } else {
                    let bank = if a < 0x1000 { *chr0 } else { *chr1 } as usize;
                    (bank * 0x1000 + (a & 0x0FFF)) % len
                }
            }
        }
    }

    /// A PPU read from pattern memory (0x0000 to 0x1FFF).
    #[inline]
    pub fn chr_read(&self, addr: u16) -> u8 {
        self.chr[self.chr_index(addr)]
    }

    pub fn chr_write(&mut self, addr: u16, v: u8) {
        if self.chr_is_ram {
            let i = self.chr_index(addr);
            self.chr[i] = v;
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
        self.mapper = match self.mapper {
            Mapper::Nrom => Mapper::Nrom,
            Mapper::Mmc1 { .. } => Mapper::Mmc1 {
                shift: 0,
                count: 0,
                control: 0x0C,
                chr0: 0,
                chr1: 0,
                prg: 0,
                last_write: u64::MAX,
            },
            Mapper::Uxrom { .. } => Mapper::Uxrom { bank: 0 },
            Mapper::Cnrom { .. } => Mapper::Cnrom { bank: 0 },
        };
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.blob(&self.prg_ram);
        if self.chr_is_ram {
            w.blob(&self.chr);
        }
        match &self.mapper {
            Mapper::Nrom => w.u8(0),
            Mapper::Mmc1 {
                shift,
                count,
                control,
                chr0,
                chr1,
                prg,
                last_write,
            } => {
                w.u8(1);
                for v in [*shift, *count, *control, *chr0, *chr1, *prg] {
                    w.u8(v);
                }
                w.u64(*last_write);
            }
            Mapper::Uxrom { bank } => {
                w.u8(2);
                w.u8(*bank);
            }
            Mapper::Cnrom { bank } => {
                w.u8(3);
                w.u8(*bank);
            }
        }
        // Spare: the mirroring a future board sets itself.
        w.u8(self.mirroring().to_u8());
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let ram = r.blob()?;
        if ram.len() != self.prg_ram.len() {
            return Err(StateError::UnexpectedEof);
        }
        let chr = if self.chr_is_ram {
            let chr = r.blob()?;
            if chr.len() != self.chr.len() {
                return Err(StateError::UnexpectedEof);
            }
            Some(chr)
        } else {
            None
        };
        let mapper = match r.u8()? {
            0 => Mapper::Nrom,
            1 => {
                let mut v = [0u8; 6];
                for b in &mut v {
                    *b = r.u8()?;
                }
                Mapper::Mmc1 {
                    shift: v[0],
                    count: v[1],
                    control: v[2],
                    chr0: v[3],
                    chr1: v[4],
                    prg: v[5],
                    last_write: r.u64()?,
                }
            }
            2 => Mapper::Uxrom { bank: r.u8()? },
            3 => Mapper::Cnrom { bank: r.u8()? },
            _ => return Err(StateError::UnexpectedEof),
        };
        if std::mem::discriminant(&mapper) != std::mem::discriminant(&self.mapper) {
            // A state from another game.
            return Err(StateError::UnexpectedEof);
        }
        let _ = Mirroring::from_u8(r.u8()?);
        self.prg_ram.copy_from_slice(ram);
        if let Some(chr) = chr {
            self.chr.copy_from_slice(chr);
        }
        self.mapper = mapper;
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
            Cartridge::from_bytes(&rom(4, 2, 1, 0)).err(),
            Some(CartridgeError::UnsupportedMapper(4))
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
        assert_eq!(cart.mirroring(), Mirroring::Horizontal);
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
