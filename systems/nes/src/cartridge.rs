//! NES cartridges: the iNES and NES 2.0 headers, and their ROM and RAM.
//!
//! What the boards do is in [`crate::board`].

use std::fmt;

use tessera_core::{StateError, StateReader, StateWriter};

use crate::board::{Board, fds, CHR_RAM, Fetch, PRG_OFF, PRG_RAM, PRG_ROM, VRAM, Window};
use crate::vs::Vs;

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
    /// The kilobyte of nametable RAM each of the four nametables shows, as
    /// banks.
    pub fn pages(self) -> [u32; 4] {
        let pages = match self {
            Mirroring::Horizontal => [0, 0, 1, 1],
            Mirroring::Vertical => [0, 1, 0, 1],
            Mirroring::SingleLower => [0; 4],
            Mirroring::SingleUpper => [1; 4],
            Mirroring::FourScreen => [0, 1, 2, 3],
        };
        pages.map(|p| VRAM | p)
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

/// What's plugged into the console's ports, besides the first controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Controllers {
    Pads,
    /// Nintendo's Four Score, or the wireless Satellite: four, in turn
    /// through the two ports.
    FourScore,
    /// A Famicom's adapter: the third and fourth on lines of their own.
    FourFamicom,
    /// A light gun in the second port.
    Zapper,
    /// Arkanoid's, in the second port.
    Paddle,
    /// The same for a Famicom's expansion port.
    PaddleFamicom,
    /// The Oeka Kids tablet: a pen.
    Tablet,
    /// The VS. System's two, on some games' cabinets the other way around.
    VsSwapped,
    /// Its light gun, which answers like a controller.
    VsGun,
    /// A mat with twelve spots to step on: the Power Pad, in the second
    /// port, or a Famicom's Family Trainer. Side B has numbers on it, and
    /// side A is its back, so the other way around.
    Mat {
        famicom: bool,
        side_a: bool,
    },
}

impl Controllers {
    pub fn four(self) -> bool {
        matches!(self, Self::FourScore | Self::FourFamicom)
    }

    pub fn paddle(self) -> bool {
        matches!(self, Self::Paddle | Self::PaddleFamicom)
    }

    pub fn mat(self) -> bool {
        matches!(self, Self::Mat { .. })
    }

    /// The player points at the picture.
    pub fn points(self) -> bool {
        self.paddle() || matches!(self, Self::Zapper | Self::Tablet | Self::VsGun)
    }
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
    /// The serial memory the header counts as RAM, on Bandai's boards.
    pub eeprom: usize,
    pub battery: bool,
    pub trainer: bool,
    pub mirroring: Mirroring,
    pub region: Region,
    /// What the game is played with. Only NES 2.0 headers say.
    pub controllers: Controllers,
    /// The game is for the arcade's VS. System.
    pub vs: Option<Vs>,
    pub nes2: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CartridgeError {
    /// A Disk System disk whose sides can't be told apart.
    BadDisk,
    NotNes,
    Truncated {
        expected: usize,
        found: usize,
    },
    UnsupportedMapper(u16),
    /// A VS. DualSystem game.
    TwoConsoles,
}

impl fmt::Display for CartridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadDisk => write!(f, "not a Famicom Disk System disk"),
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
            Self::TwoConsoles => write!(
                f,
                "this arcade game runs on two consoles at once (a VS. DualSystem), which isn't supported"
            ),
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
        0 | 474 => "NROM",
        1 | 105 | 155 => "MMC1",
        2 => "UxROM",
        3 | 185 => "CNROM",
        4 => "MMC3",
        5 => "MMC5",
        6 | 17 => "Front Fareast",
        7 => "AxROM",
        9 => "MMC2",
        10 => "MMC4",
        11 => "Color Dreams",
        13 => "CPROM",
        16 | 153 | 157 | 159 => "Bandai FCG",
        18 => "Jaleco SS 88006",
        20 => "Famicom Disk System",
        19 | 210 => "Namco 163",
        21 | 22 | 23 | 25 | 27 => "VRC2/VRC4",
        24 | 26 => "VRC6",
        28 => "Action 53",
        30 => "UNROM 512",
        32 => "Irem G-101",
        33 => "Taito TC0190",
        34 => "BNROM/NINA-001",
        48 => "Taito TC0690",
        64 | 158 => "Tengen RAMBO-1",
        65 => "Irem H3001",
        66 => "GxROM",
        67 => "Sunsoft-3",
        68 => "Sunsoft-4",
        69 => "Sunsoft FME-7",
        71 | 232 => "Camerica",
        73 => "VRC3",
        75 | 151 => "VRC1",
        76 | 88 | 95 | 154 | 206 => "Namco 108",
        79 => "NINA-003",
        80 | 207 => "Taito X1-005",
        82 | 552 => "Taito X1-017",
        85 => "VRC7",
        90 | 209 | 211 => "J.Y. Company",
        94 | 180 => "UxROM",
        96 => "Oeka Kids",
        99 => "VS. System",
        111 => "GTROM",
        118 => "TxSROM",
        119 => "TQROM",
        268 => "COOLBOY",
        446 => "SMD172B",
        547 => "VRC5",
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
                eeprom: 0,
                battery,
                trainer,
                mirroring,
                region: match h[12] & 3 {
                    0 => Region::Ntsc,
                    1 => Region::Pal,
                    2 => Region::Multi,
                    _ => Region::Dendy,
                },
                controllers: match h[15] & 0x3F {
                    0x02 => Controllers::FourScore,
                    0x05 => Controllers::VsSwapped,
                    0x07 => Controllers::VsGun,
                    0x03 => Controllers::FourFamicom,
                    0x08 => Controllers::Zapper,
                    side @ 0x0B..=0x0E => Controllers::Mat {
                        famicom: side >= 0x0D,
                        side_a: side & 1 == 1,
                    },
                    0x0F => Controllers::Paddle,
                    0x10 | 0x11 => Controllers::PaddleFamicom,
                    0x17 => Controllers::Tablet,
                    _ => Controllers::Pads,
                },
                vs: (h[7] & 3 == 1).then_some(Vs {
                    ppu: h[13] & 0x0F,
                    kind: h[13] >> 4,
                }),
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
                eeprom: 0,
                battery,
                trainer,
                mirroring,
                region: if !junk && h[9] & 1 != 0 {
                    Region::Pal
                } else {
                    Region::Ntsc
                },
                controllers: Controllers::Pads,
                vs: None,
                nes2,
            })
        }
    }

    /// Fill in what headers leave out, or can't say, about a board's
    /// memory.
    fn settle(&mut self) {
        self.chr_ram = match self.mapper {
            6 | 8 | 17 if self.chr_rom == 0 => 0x8000,
            29 if self.chr_rom == 0 => 0x8000,
            30 if !self.nes2 => 0x8000,
            111 => 0x8000,
            // The RAM some of these add to their ROM.
            74 | 191 | 194 => 0x800,
            192 | 195 | 165 => 0x1000,
            199 => 0x2000,
            // How much, old headers can't say.
            176 if !self.nes2 => 0x4_0000,
            // The board writes to what the file has as ROM.
            218 => 0,
            13 => 0x4000,
            77 => 0x1800,
            119 => 0x2000,
            _ => self.chr_ram,
        };
        if self.mapper == 96 {
            self.controllers = Controllers::Tablet;
        }
        if self.mapper == 99 && self.vs.is_none() {
            // Two consoles' worth of ROM, or one's.
            let kind = if self.prg_rom >= 0x1_0000 { 5 } else { 0 };
            // ponytail: old headers can't say which colors either. These are
            // Super Mario Bros.'s, the most common; the rest need NES 2.0's.
            self.vs = Some(Vs { ppu: 5, kind });
        }
        match self.mapper {
            // These save in their ROM, and 111 needs no battery to.
            30 | 111 => {
                self.prg_ram = 0;
                self.battery |= self.mapper == 111;
            }
            99 => self.prg_ram = 0x800,
            103 => self.prg_ram = 0x4000,
            176 if !self.nes2 => self.prg_ram = 0x8000,
            178 => self.prg_ram = 0x8000,
            198 if !self.battery => self.prg_ram = 0x1000,
            // The chip's own RAM.
            80 | 207 => self.prg_ram = 0x80,
            82 | 552 => self.prg_ram = 0x1400,
            // These save in a serial memory.
            16 | 157 | 159 => self.eeprom = std::mem::take(&mut self.prg_ram),
            // Old headers can't say how much; this fits every board.
            5 if !self.nes2 => self.prg_ram = 0x1_0000,
            // Some games save in the sound chip, with no RAM besides.
            19 if self.nes2 => {}
            _ if (self.battery || self.trainer) && self.prg_ram == 0 => self.prg_ram = 0x2000,
            _ => {}
        }
    }

    /// The Disk System's RAM adapter: 8 KiB of BIOS, 32 of RAM for the
    /// game and 8 for its patterns. NES 2.0 has it as mapper 20.
    pub fn disk() -> Self {
        Self {
            mapper: 20,
            submapper: 0,
            prg_rom: 0x2000,
            chr_rom: 0,
            chr_ram: 0x2000,
            prg_ram: 0x8000,
            eeprom: 0,
            battery: false,
            trainer: false,
            mirroring: Mirroring::Vertical,
            region: Region::Ntsc,
            controllers: Controllers::Pads,
            vs: None,
            nes2: true,
        }
    }

    /// NROM with 48 KiB of ROM from 0x4000 on, and the first address it
    /// answers at: homebrew's NROM-368, or 383 by its own number.
    pub fn low_rom(&self) -> Option<u16> {
        match (self.mapper, self.submapper) {
            _ if self.prg_rom != 0xC000 => None,
            (474, 0) => Some(0x4020),
            (0 | 474, _) => Some(0x4800),
            _ => None,
        }
    }

    /// Where the game's data starts: after the header and any trainer.
    /// No-Intro and DAT files hash from here.
    pub fn data_offset(&self) -> usize {
        Self::LEN + if self.trainer { 512 } else { 0 }
    }

    /// Where it ends, if the header's sizes are right.
    fn end(&self) -> usize {
        self.data_offset()
            .saturating_add(self.prg_rom)
            .saturating_add(self.chr_rom)
    }
}

pub struct Cartridge {
    pub header: Header,
    prg_rom: Vec<u8>,
    chr_rom: Vec<u8>,
    chr_ram: Vec<u8>,
    prg_ram: Vec<u8>,
    /// The console's two kilobytes of nametable RAM, and the two more some
    /// cartridges add. They're here because the board routes them.
    pub vram: [u8; 0x1000],
    board: Board,
    /// Where each window of the board's banks starts, in bytes.
    prg_at: [usize; 4],
    /// The windows that aren't ROM: a bit each for RAM, and for nothing.
    prg_in_ram: u8,
    prg_off: u8,
    /// They're all ROM, and the board only switches it.
    plain_rom: bool,
    /// The PPU's reads go by the banks alone, and the board doesn't mind them.
    plain_chr: bool,
    /// The pattern tables' eight kilobytes, then the four nametables.
    chr_at: [(Memory, usize); 12],
    /// Battery RAM was written since the last save.
    dirty: bool,
    /// The Disk System's BIOS is in.
    bios: bool,
}

/// What the PPU sees through a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Memory {
    Rom,
    Ram,
    Vram,
}

/// `data`, repeated or not until it fills whole banks of `bank` bytes.
fn whole_banks(data: &[u8], bank: usize) -> Vec<u8> {
    let len = data.len().next_multiple_of(bank).max(bank);
    if data.is_empty() {
        return vec![0; len];
    }
    data.iter().copied().cycle().take(len).collect()
}

/// Whether `data` is a Disk System disk's file and not a cartridge's.
pub fn is_disk(data: &[u8]) -> bool {
    data.starts_with(b"FDS\x1A") || fds::sides(data).is_some()
}

impl Cartridge {
    /// A game's file: a cartridge's, or a Disk System disk's.
    pub fn from_bytes(data: &[u8]) -> Result<Self, CartridgeError> {
        if is_disk(data) {
            return Self::from_disk(data);
        }
        let mut header = Header::parse(data)?;
        // Disks come as their own kind of file.
        if header.mapper == 20 {
            return Err(CartridgeError::UnsupportedMapper(20));
        }
        // Junk in an old header can pass for NES 2.0, but not with the
        // sizes it then gives.
        if header.nes2 && data.len() < header.end() {
            let mut old = [0; Header::LEN];
            old[..7].copy_from_slice(&data[..7]);
            let old = Header::parse(&old)?;
            if data.len() >= old.end() {
                header = old;
            }
        }
        if header.mapper == 30 && data[6] & 9 == 8 {
            // Not four screens here, but one the board switches.
            header.mirroring = Mirroring::SingleLower;
        }
        header.settle();
        if header.vs.is_some_and(Vs::dual) {
            return Err(CartridgeError::TwoConsoles);
        }
        let board = Board::new(&header).ok_or(CartridgeError::UnsupportedMapper(header.mapper))?;
        let start = header.data_offset();
        let expected = header.end();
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
        // The one board known with tiles from its ROM that games write over.
        let (chr_rom, chr_ram) = if header.mapper == 252 && !chr_rom.is_empty() {
            (Vec::new(), chr_rom)
        } else {
            (chr_rom, vec![0; header.chr_ram])
        };
        let mut cart = Self {
            prg_rom,
            chr_rom,
            chr_ram,
            // RAM powers up holding anything. Famicom Jump II (153) runs its
            // sound driver before setting it up, which only returns if this
            // isn't zero.
            prg_ram: vec![if header.mapper == 153 { 0xFF } else { 0 }; header.prg_ram],
            header,
            board,
            vram: [0; 0x1000],
            prg_at: [0; 4],
            prg_in_ram: 0,
            prg_off: 0,
            plain_rom: false,
            plain_chr: false,
            chr_at: [(Memory::Rom, 0); 12],
            dirty: false,
            bios: false,
        };
        // Where a copier put code that games changed for it call.
        if cart.header.trainer
            && let Some(to) = cart.prg_ram.get_mut(0x1000..0x1200)
        {
            to.copy_from_slice(&data[Header::LEN..Header::LEN + 512]);
        }
        cart.board.insert(&cart.prg_rom);
        cart.remap();
        Ok(cart)
    }

    /// The Disk System with a disk in its drive, from a `.fds` file. Its
    /// BIOS comes after, with [`Self::set_bios`].
    fn from_disk(data: &[u8]) -> Result<Self, CartridgeError> {
        let sides = fds::sides(data).ok_or(CartridgeError::BadDisk)?;
        let header = Header::disk();
        let mut board = Board::new(&header).expect("the Disk System is a board");
        board.fds_mut().expect("the Disk System").insert(&sides);
        let mut cart = Self {
            prg_rom: vec![0; header.prg_rom],
            chr_rom: Vec::new(),
            chr_ram: vec![0; header.chr_ram],
            prg_ram: vec![0; header.prg_ram],
            header,
            board,
            vram: [0; 0x1000],
            prg_at: [0; 4],
            prg_in_ram: 0,
            prg_off: 0,
            plain_rom: false,
            plain_chr: false,
            chr_at: [(Memory::Rom, 0); 12],
            dirty: false,
            bios: false,
        };
        cart.remap();
        Ok(cart)
    }

    /// The Disk System's adapter and drive, if that's what this is.
    pub fn fds(&self) -> Option<&fds::Fds> {
        self.board.fds()
    }

    pub fn fds_mut(&mut self) -> Option<&mut fds::Fds> {
        self.board.fds_mut()
    }

    /// The Disk System's BIOS, which a disk's games can't start without.
    pub fn set_bios(&mut self, bios: &[u8]) -> Result<(), String> {
        if self.fds().is_none() {
            return Err("only the Disk System has a BIOS".into());
        }
        if bios.len() != self.prg_rom.len() {
            return Err(format!("the Disk System's BIOS is 8 KB; this is {} bytes", bios.len()));
        }
        self.prg_rom.copy_from_slice(bios);
        self.bios = true;
        Ok(())
    }

    /// A disk is in with no BIOS to start it.
    pub fn needs_bios(&self) -> bool {
        self.fds().is_some() && !self.bios
    }

    pub fn mapper_name(&self) -> &'static str {
        mapper_name(self.header.mapper)
    }

    /// Follow the board's banks.
    fn remap(&mut self) {
        let banks = &self.board.banks;
        let count = self.prg_rom.len() / 0x2000;
        (self.prg_in_ram, self.prg_off) = (0, 0);
        for (i, &bank) in banks.prg.iter().enumerate() {
            let ram = bank & PRG_RAM != 0;
            if bank & PRG_OFF != 0 || ram && self.prg_ram.is_empty() {
                self.prg_off |= 1 << i;
            } else if ram {
                self.prg_in_ram |= 1 << i;
            }
            self.prg_at[i] = if ram {
                (bank & !PRG_RAM) as usize * 0x2000
            } else {
                bank as usize % count * 0x2000
            };
        }
        self.plain_rom = self.prg_in_ram | self.prg_off == 0 && !self.board.reads;
        self.plain_chr = !self.board.fetches && !self.board.watches_fetches && banks.chr_on;
        let ram_banks = self.chr_ram.len() / 0x400;
        let rom_banks = self.chr_rom.len() / 0x400;
        for (at, &bank) in self
            .chr_at
            .iter_mut()
            .zip(banks.chr.iter().chain(&banks.nametables))
        {
            let number = (bank & !(CHR_RAM | VRAM)) as usize;
            *at = if bank & VRAM != 0 {
                (Memory::Vram, number % 4 * 0x400)
            } else if ram_banks > 0 && (rom_banks == 0 || bank & CHR_RAM != 0) {
                (Memory::Ram, number % ram_banks * 0x400)
            } else {
                (Memory::Rom, number % rom_banks.max(1) * 0x400)
            };
        }
    }

    /// Where a CPU address in cartridge RAM's window lands, and whether it
    /// can be read and written.
    fn ram_at(&self, addr: u16) -> (usize, bool, bool) {
        let len = self.prg_ram.len();
        match self.board.ram(addr) {
            Some(r) => (r.at % len, r.read, r.write),
            None => {
                let b = &self.board.banks;
                let at = b.ram as usize * 0x2000 + (addr as usize & 0x1FFF);
                (at % len, b.ram_read, b.ram_write)
            }
        }
    }

    /// A CPU read from ROM, on the boards where that's all it is.
    #[inline]
    pub fn rom(&self, addr: u16) -> Option<u8> {
        if addr < 0x8000 || !self.plain_rom {
            return None;
        }
        let at = self.prg_at[(addr >> 13 & 3) as usize] + (addr as usize & 0x1FFF);
        self.prg_rom.get(at).copied()
    }

    /// A CPU read, which some boards answer themselves and act on.
    pub fn cpu_access(&mut self, addr: u16, open_bus: u8) -> Option<u8> {
        if !self.board.reads {
            return self.cpu_read(addr);
        }
        let mut v = self
            .board
            .read(addr, open_bus)
            .or_else(|| self.cpu_read(addr))
            .unwrap_or(open_bus);
        if self.board.after_read(&self.header, addr, &mut v) {
            self.remap();
        }
        Some(v)
    }

    /// One CPU cycle, for boards that count them. `owed`: the PPU hasn't
    /// been run up to it yet.
    #[inline]
    pub fn clock(&mut self, owed: bool) {
        if self.board.clocked && self.board.clock(&self.header, owed) {
            self.remap();
        }
    }

    /// PPU dots that can go by before the board could do something the CPU
    /// notices because of them.
    pub fn quiet_dots(&self, drawing: bool) -> u32 {
        self.board.quiet_dots(drawing)
    }

    /// The board answers the PPU's reads itself.
    #[inline]
    pub fn fetches(&self) -> bool {
        self.board.fetches
    }

    /// A CPU read of `addr` depends on what the PPU has done.
    #[inline]
    pub fn shows_ppu(&self, addr: u16) -> bool {
        self.board.fetches && self.board.shows_ppu(addr)
    }

    /// The PPU is up to date again, after `held` clocks when it wasn't:
    /// `clocks` of them since its last read, if it made any.
    pub fn settle(&mut self, clocks: Option<u32>, held: u32) {
        if self.board.fetches {
            self.board.settle(clocks, held);
        }
    }

    /// The board makes sound of its own.
    pub fn sounds(&self) -> bool {
        self.board.sounds
    }

    /// The level of the board's own sound.
    #[inline]
    pub fn sound(&self) -> f32 {
        if self.board.sounds {
            self.board.sound()
        } else {
            0.0
        }
    }

    /// Clocks from now that leave the board's sound as loud as it is, at
    /// least, with nothing written to it.
    #[inline]
    pub fn sound_steady(&self) -> u32 {
        self.board.sound_steady()
    }

    /// A CPU read from 0x4020 to 0xFFFF with no effect on the board; `None`
    /// where nothing answers.
    pub fn cpu_read(&self, addr: u16) -> Option<u8> {
        if self.board.reads {
            match self.board.window(addr) {
                Some(Window::Rom(at)) => return Some(self.prg_rom[at % self.prg_rom.len()]),
                Some(Window::Ram(r)) if r.read && !self.prg_ram.is_empty() => {
                    return Some(self.prg_ram[r.at % self.prg_ram.len()]);
                }
                _ => {}
            }
        }
        if addr >= 0x8000 {
            let slot = (addr >> 13 & 3) as usize;
            let at = self.prg_at[slot] + (addr as usize & 0x1FFF);
            if (self.prg_in_ram | self.prg_off) & 1 << slot == 0 {
                return Some(self.prg_rom[at]);
            }
            let ram = self.prg_in_ram & 1 << slot != 0;
            return ram.then(|| self.prg_ram[at % self.prg_ram.len()]);
        }
        if addr < 0x6000 {
            return self
                .header
                .low_rom()
                .filter(|&from| addr >= from)
                .map(|_| self.prg_rom[addr as usize - 0x4000]);
        }
        let bank = self.board.banks.ram;
        if bank & PRG_ROM != 0 {
            let at = (bank & !PRG_ROM) as usize * 0x2000 + (addr as usize & 0x1FFF);
            return Some(self.prg_rom[at % self.prg_rom.len()]);
        }
        if self.prg_ram.is_empty() {
            return None;
        }
        let (at, read, _) = self.ram_at(addr);
        read.then(|| self.prg_ram[at])
    }

    /// A CPU write from 0x4020 to 0xFFFF, on CPU cycle `cycle`.
    pub fn cpu_write(&mut self, addr: u16, mut v: u8, cycle: u64) {
        let window = match self.board.reads.then(|| self.board.window(addr)) {
            Some(Some(Window::Ram(r))) if r.write => Some(r.at),
            _ => None,
        };
        let at = match addr {
            _ if self.prg_ram.is_empty() => None,
            _ if window.is_some() => window.map(|at| at % self.prg_ram.len()),
            0x6000..0x8000 => {
                let (at, _, write) = self.ram_at(addr);
                (write && self.board.banks.ram & PRG_ROM == 0).then_some(at)
            }
            0x8000.. => {
                let slot = (addr >> 13 & 3) as usize;
                let ram = self.prg_in_ram & 1 << slot != 0 && self.board.banks.ram_write;
                ram.then(|| (self.prg_at[slot] + (addr as usize & 0x1FFF)) % self.prg_ram.len())
            }
            _ => None,
        };
        if let Some(at) = at {
            self.prg_ram[at] = v;
            self.dirty |= self.header.battery;
        }
        if self.board.answers(addr) {
            if self.board.bus_conflicts {
                let rom = self.cpu_read(addr).unwrap_or(0xFF);
                v &= rom;
                // The ROM always wins the lowest bit here.
                if self.header.mapper == 144 {
                    v |= rom & 1;
                }
            }
            if self.board.write(&self.header, addr, v, cycle) {
                self.remap();
            }
            self.dirty |= self.header.battery && self.board.saves(addr);
        }
    }

    /// The board asks for an interrupt.
    pub fn irq(&self) -> bool {
        self.board.irq()
    }

    /// Where a nametable's address is in nametable RAM.
    #[cfg(test)]
    pub fn nametable_index(&self, addr: u16) -> usize {
        let (memory, at) = self.chr_at[8 + (addr >> 10 & 3) as usize];
        assert_eq!(memory, Memory::Vram);
        at + (addr as usize & 0x3FF)
    }

    #[cfg(test)]
    pub fn nametable_banks(&self) -> [u32; 4] {
        self.board.banks.nametables
    }

    #[inline]
    pub fn window(&self, slot: usize, addr: u16) -> u8 {
        let (memory, at) = self.chr_at[slot];
        let at = at + (addr as usize & 0x3FF);
        match memory {
            Memory::Rom => self.chr_rom.get(at),
            Memory::Ram => self.chr_ram.get(at),
            Memory::Vram => self.vram.get(at),
        }
        .copied()
        .unwrap_or(0)
    }

    fn write_window(&mut self, slot: usize, addr: u16, v: u8) {
        let (memory, at) = self.chr_at[slot];
        let at = at + (addr as usize & 0x3FF);
        let byte = match memory {
            Memory::Rom => None,
            Memory::Ram => self.chr_ram.get_mut(at),
            Memory::Vram => self.vram.get_mut(at),
        };
        if let Some(b) = byte {
            *b = v;
        }
    }

    /// The board's own answer to a PPU read.
    fn fetch(&mut self, addr: u16) -> Option<u8> {
        let (found, changed) = self.board.fetch(&self.header, addr);
        if changed {
            self.remap();
        }
        match found {
            Fetch::Banks => None,
            Fetch::Byte(v) => Some(v),
            Fetch::Ram(at) => self.chr_ram.get(at % self.chr_ram.len().max(1)).copied(),
            Fetch::Pattern(at) => {
                let memory = if self.chr_rom.is_empty() {
                    &self.chr_ram
                } else {
                    &self.chr_rom
                };
                memory.get(at % memory.len().max(1)).copied()
            }
        }
    }

    /// A PPU read from the nametables (0x2000 to 0x3EFF).
    #[inline]
    pub fn nametable_read(&mut self, addr: u16) -> u8 {
        if self.board.fetches
            && let Some(v) = self.fetch(addr)
        {
            return v;
        }
        self.window(8 + (addr >> 10 & 3) as usize, addr)
    }

    pub fn nametable_write(&mut self, addr: u16, v: u8) {
        if !(self.board.fetches && self.board.nametable_write(addr, v)) {
            self.write_window(8 + (addr >> 10 & 3) as usize, addr, v);
        }
    }

    /// The game wrote `v` to the PPU's 0x2000, which MMC5 listens to.
    pub fn ppu_control(&mut self, v: u8) {
        self.board.ppu_control(v);
    }

    /// The PPU put `addr` on its bus, on PPU dot `dot`. Some boards count
    /// lines by watching it.
    #[inline]
    pub fn ppu_address(&mut self, addr: u16, dot: u64) {
        if self.board.watches_ppu && self.board.ppu_address(&self.header, addr, dot) {
            self.remap();
        }
    }

    /// A PPU read below 0x3000 has no effect but what `ppu_address` has.
    #[inline]
    pub fn plain_chr(&self) -> bool {
        self.plain_chr
    }

    /// The two planes of a tile's row, from the address of the first.
    #[inline]
    pub fn tile_row(&self, addr: u16) -> [u8; 2] {
        let (memory, at) = self.chr_at[(addr >> 10 & 7) as usize];
        let at = at + (addr as usize & 0x3F7);
        let memory = match memory {
            Memory::Rom => &self.chr_rom[..],
            Memory::Ram => &self.chr_ram,
            Memory::Vram => &self.vram,
        };
        match memory.get(at..at + 9) {
            Some(row) => [row[0], row[8]],
            None => [0; 2],
        }
    }

    /// A PPU read from pattern memory (0x0000 to 0x1FFF).
    #[inline]
    pub fn chr_read(&mut self, addr: u16) -> u8 {
        if self.board.fetches
            && let Some(v) = self.fetch(addr)
        {
            return v;
        }
        let v = self.chr_peek(addr);
        if self.board.watches_fetches && self.board.fetched(&self.header, addr) {
            self.remap();
        }
        v
    }

    /// The same, with no effect on the board.
    #[inline]
    pub fn chr_peek(&self, addr: u16) -> u8 {
        if !self.board.banks.chr_on {
            // Nothing drives the bus: the address's low byte is still on it.
            return addr as u8;
        }
        self.window((addr >> 10 & 7) as usize, addr)
    }

    pub fn chr_write(&mut self, addr: u16, v: u8) {
        if self.board.banks.chr_on && self.board.banks.chr_write {
            self.write_window((addr >> 10 & 7) as usize, addr, v);
        }
    }

    pub fn prg_ram(&self) -> &[u8] {
        &self.prg_ram
    }

    pub fn prg_ram_mut(&mut self) -> &mut [u8] {
        &mut self.prg_ram
    }

    /// There's something to keep between plays: battery RAM, or a disk,
    /// which games write to.
    pub fn has_battery(&self) -> bool {
        self.header.battery || self.fds().is_some()
    }

    pub fn take_dirty(&mut self) -> bool {
        let disk = self.fds_mut().is_some_and(|f| f.take_changed());
        std::mem::take(&mut self.dirty) | disk
    }

    /// Everything the battery keeps: the RAM, then the board's own memory.
    /// For a disk, the disk as it is now.
    pub fn battery(&self) -> Vec<u8> {
        if let Some(fds) = self.fds() {
            return fds.disk().to_vec();
        }
        [&self.prg_ram[..], self.board.kept()].concat()
    }

    pub fn load_battery(&mut self, data: &[u8]) -> Result<(), String> {
        if let Some(fds) = self.fds_mut() {
            return match fds.load_disk(data) {
                true => Ok(()),
                false => Err("the save isn't of this disk".into()),
            };
        }
        let n = self.prg_ram.len();
        // With no RAM at all, the board's memory is all there is.
        let least = if n == 0 { self.board.kept().len() } else { n };
        if data.len() < least {
            return Err(format!(
                "the save is {} bytes; this cartridge keeps {least}",
                data.len()
            ));
        }
        // Longer files are fine: other emulators sometimes append data.
        self.prg_ram.copy_from_slice(&data[..n]);
        self.board.load_kept(&data[n..]);
        Ok(())
    }

    /// Power cycling resets the board's registers; RAM stays.
    pub fn reset(&mut self) {
        if self.board.power_fds(&self.header) {
            self.vram = [0; 0x1000];
            self.remap();
            return;
        }
        if let Some(mut board) = Board::new(&self.header) {
            board.insert(&self.prg_rom);
            if self.header.battery {
                board.load_kept(self.board.kept());
            }
            self.board = board;
        }
        self.vram = [0; 0x1000];
        self.remap();
    }

    /// The Reset button, which only some boards notice.
    pub fn press_reset(&mut self) {
        if let Some(n) = self.board.resets() {
            let vram = self.vram;
            self.reset();
            self.vram = vram;
            self.board.set_resets(&self.header, n.wrapping_add(1));
            self.remap();
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u16(self.header.mapper);
        w.blob(&self.prg_ram);
        w.blob(&self.chr_ram);
        w.bytes(&self.vram);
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
        let mut vram = [0; 0x1000];
        r.bytes_into(&mut vram)?;
        let mut board = self.board.clone();
        board.load(&self.header, r)?;
        self.prg_ram.copy_from_slice(ram);
        self.chr_ram.copy_from_slice(chr);
        self.vram = vram;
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

    /// What the APU leans on to mix a cartridge's sound many cycles at once.
    #[test]
    fn a_board_keeps_its_sound_as_long_as_it_says() {
        let mut seed = 7u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        for mapper in [5, 19, 24, 26, 69, 85] {
            let mut c = Cartridge::from_bytes(&rom(mapper, 2, 1, 0)).unwrap();
            assert!(c.sounds(), "mapper {mapper}");
            let (mut changes, mut held) = (0, 0u32);
            for cycle in 0..400_000u64 {
                if random() % 500 == 0 {
                    let addr = match mapper {
                        5 => 0x5000 + random() % 0x16,
                        19 => [0x4800, 0xE000, 0xF800][random() as usize % 3],
                        69 => [0x8000, 0xA000, 0xC000, 0xE000][random() as usize % 4],
                        85 => 0x8000,
                        _ => 0x9000 + ((random() % 3) << 12) + random() % 4,
                    };
                    let v = match (mapper, addr) {
                        // The registers that make sound, more often than not.
                        (69, 0xC000) => random() as u8 % 14,
                        (19, 0xF800) => 0x40 | (random() as u8 % 0x40),
                        _ => random() as u8,
                    };
                    c.cpu_write(addr as u16, v, cycle);
                    if mapper == 85 {
                        // A voice's register, with its key down more often than not.
                        let reg = [0x10, 0x20, 0x30][random() as usize % 3] | (random() as u8 % 6);
                        let v = random() as u8 | if random() % 4 > 0 { 0x10 } else { 0 };
                        c.cpu_write(0x9010, reg, cycle);
                        c.cpu_write(0x9030, v, cycle);
                    }
                    if mapper == 69 {
                        // A sound register, with tones short enough to turn over.
                        let reg = random() as u8 % 11;
                        let v = match reg {
                            1 | 3 | 5 => 0,
                            7 => random() as u8 & 0x38,
                            _ => random() as u8,
                        };
                        c.cpu_write(0xC000, reg, cycle);
                        c.cpu_write(0xE000, v, cycle);
                    }
                    held = 0;
                }
                let before = c.sound();
                if held == 0 {
                    c.clock(false);
                    held = c.sound_steady();
                } else {
                    if held != u32::MAX {
                        held -= 1;
                    }
                    c.clock(false);
                    assert!(c.sound() == before, "mapper {mapper}, cycle {cycle}");
                }
                changes += (c.sound() != before) as u32;
            }
            assert!(changes > 100, "mapper {mapper}: {changes} changes");
        }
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
            Cartridge::from_bytes(&rom(100, 2, 1, 0)).err(),
            Some(CartridgeError::UnsupportedMapper(100))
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
