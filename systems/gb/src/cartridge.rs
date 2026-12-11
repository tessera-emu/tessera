//! Cartridge header parsing and memory bank controllers: ROM-only, MBC1
//! (including multicarts), MBC2, MBC3 with real-time clock, and MBC5 with
//! rumble.

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use tessera_core::{StateError, StateReader, StateWriter};

use crate::CLOCK_HZ;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CartridgeError {
    TooSmall(usize),
}

impl fmt::Display for CartridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooSmall(n) => write!(f, "ROM is only {n} bytes; a header needs at least 0x150"),
        }
    }
}

impl std::error::Error for CartridgeError {}

/// The ROM without the 512-byte header old copier devices put in front of
/// the cartridge's in their dumps (the file is then 512 bytes over a whole
/// number of banks, with the Nintendo logo 512 bytes late).
fn without_copier_header(rom: &[u8]) -> &[u8] {
    if rom.len() % 0x4000 == 0x200 && rom.get(0x304..0x308) == Some(&[0xCE, 0xED, 0x66, 0x66]) {
        &rom[0x200..]
    } else {
        rom
    }
}

#[derive(Debug, Clone)]
pub struct Header {
    pub title: String,
    pub cartridge_type: u8,
    pub rom_banks: u32,
    pub ram_bytes: u32,
    pub cgb_flag: u8,
}

impl Header {
    /// Read the header of `rom`, without checking its checksum: enough to
    /// describe a file in a library. `None` if it's too short to have one.
    pub fn parse(rom: &[u8]) -> Option<Self> {
        let rom = without_copier_header(rom);
        if rom.len() < 0x150 {
            return None;
        }
        // CGB titles are 15 bytes (0x143 is the CGB flag), older ones 16.
        let title_bytes = &rom[0x134..0x144];
        // Printable ASCII only: the title ends at the first other byte (0 pads
        // it; on the Color the CGB flag follows it).
        let end = title_bytes.iter().position(|b| !(0x20..0x7F).contains(b)).unwrap_or(title_bytes.len());
        let title = String::from_utf8_lossy(&title_bytes[..end]).trim().to_string();

        let cartridge_type = rom[0x147];
        let ram_bytes = match (cartridge_type, rom[0x149]) {
            // MBC2 has 512 half-bytes built in; the header says "no RAM".
            (0x05 | 0x06, _) => 512,
            (_, 0x02) => 8 * 1024,
            (_, 0x03) => 32 * 1024,
            (_, 0x04) => 128 * 1024,
            (_, 0x05) => 64 * 1024,
            _ => 0,
        };
        Some(Header { title, cartridge_type, rom_banks: 2u32 << rom[0x148].min(8), ram_bytes, cgb_flag: rom[0x143] })
    }

    /// Made for the Game Boy Color: only for it (`0xC0`), or for both
    /// (`0x80`). No-Intro lists both kinds as Game Boy Color games.
    pub fn is_color(&self) -> bool {
        self.cgb_flag & 0x80 != 0
    }

    pub fn mapper_name(&self) -> &'static str {
        match self.cartridge_type {
            0x00 => "ROM only",
            0x01..=0x03 => "MBC1",
            0x05 | 0x06 => "MBC2",
            0x0F..=0x13 => "MBC3",
            0x19..=0x1E => "MBC5",
            _ => "unsupported",
        }
    }

    /// Whether the cartridge keeps its RAM (and RTC) alive with a battery.
    pub fn has_battery(&self) -> bool {
        matches!(self.cartridge_type, 0x03 | 0x06 | 0x09 | 0x0D | 0x0F | 0x10 | 0x13 | 0x1B | 0x1E | 0x22 | 0xFF)
    }

    pub fn has_rtc(&self) -> bool {
        matches!(self.cartridge_type, 0x0F | 0x10)
    }

    pub fn has_rumble(&self) -> bool {
        matches!(self.cartridge_type, 0x1C..=0x1E)
    }
}

/// Memory bank controller registers.
#[derive(Debug, Clone)]
enum Mapper {
    /// ROM-only carts, and mappers not implemented (mapped flat).
    None,
    Mbc1 {
        /// 5-bit ROM bank register (0 is treated as 1 for the switchable window).
        rom_bank: u8,
        /// 2-bit register: upper ROM bank bits, or the RAM bank in mode 1.
        upper: u8,
        ram_enabled: bool,
        /// 0 = simple banking, 1 = advanced (upper bits also affect 0x0000 and RAM).
        mode: u8,
        /// Multi-game carts wire the upper bits one position lower.
        multicart: bool,
    },
    Mbc2 {
        rom_bank: u8,
        ram_enabled: bool,
    },
    Mbc3 {
        rom_bank: u8,
        /// 0-7 select a RAM bank, 0x08-0x0C an RTC register.
        select: u8,
        ram_enabled: bool,
        /// The last latch write was 0; writing 1 next latches the clock.
        latch_armed: bool,
    },
    Mbc5 {
        rom_bank: u16,
        ram_bank: u8,
        ram_enabled: bool,
    },
}

/// MBC3 real-time clock. Registers: seconds, minutes, hours, day low, and
/// day high (bit 0 = day bit 8, bit 6 = halt, bit 7 = day counter carry).
#[derive(Debug, Clone, Default)]
struct Rtc {
    regs: [u8; 5],
    latched: [u8; 5],
    /// T-cycles towards the next second.
    sub_second: u64,
}

const RTC_MASKS: [u8; 5] = [0x3F, 0x3F, 0x1F, 0xFF, 0xC1];

impl Rtc {
    fn halted(&self) -> bool {
        self.regs[4] & 0x40 != 0
    }

    fn days(&self) -> u64 {
        self.regs[3] as u64 | ((self.regs[4] as u64 & 1) << 8)
    }

    fn set_days(&mut self, days: u64) {
        if days > 511 {
            self.regs[4] |= 0x80;
        }
        let d = days % 512;
        self.regs[3] = d as u8;
        self.regs[4] = (self.regs[4] & !1) | (d >> 8) as u8;
    }

    /// One second, the way the counters actually count: out-of-range values
    /// (a game can write 63 seconds) count up to the register's limit and
    /// wrap to 0 without carrying.
    fn tick_second(&mut self) {
        let r = &mut self.regs;
        r[0] = (r[0] + 1) & 0x3F;
        if r[0] != 60 {
            return;
        }
        r[0] = 0;
        r[1] = (r[1] + 1) & 0x3F;
        if r[1] != 60 {
            return;
        }
        r[1] = 0;
        r[2] = (r[2] + 1) & 0x1F;
        if r[2] != 24 {
            return;
        }
        r[2] = 0;
        let days = self.days() + 1;
        self.set_days(days);
    }

    fn advance_seconds(&mut self, mut secs: u64) {
        if self.halted() {
            return;
        }
        // Step through out-of-range values one second at a time; after that
        // plain arithmetic is exact.
        while secs > 0 && (self.regs[0] >= 60 || self.regs[1] >= 60 || self.regs[2] >= 24) {
            self.tick_second();
            secs -= 1;
        }
        if secs == 0 {
            return;
        }
        let r = &self.regs;
        let total = r[0] as u64 + r[1] as u64 * 60 + r[2] as u64 * 3600 + self.days() * 86_400 + secs;
        self.regs[0] = (total % 60) as u8;
        self.regs[1] = (total / 60 % 60) as u8;
        self.regs[2] = (total / 3600 % 24) as u8;
        self.set_days(total / 86_400);
    }

    fn tick(&mut self, cycles: u64) {
        if self.halted() {
            return;
        }
        self.sub_second += cycles;
        while self.sub_second >= CLOCK_HZ {
            self.sub_second -= CLOCK_HZ;
            self.tick_second();
        }
    }

    fn write(&mut self, reg: usize, v: u8) {
        if reg == 0 {
            self.sub_second = 0;
        }
        self.regs[reg] = v & RTC_MASKS[reg];
        self.latched[reg] = self.regs[reg];
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Tracks how much of each frame the rumble motor was on.
#[derive(Debug, Clone, Default)]
struct Rumble {
    motor: bool,
    on_cycles: u64,
    total_cycles: u64,
}

#[derive(Debug, Clone)]
pub struct Cartridge {
    pub header: Header,
    rom: Vec<u8>,
    ram: Vec<u8>,
    mapper: Mapper,
    rtc: Option<Rtc>,
    rumble: Option<Rumble>,
}

impl Cartridge {
    pub fn from_bytes(mut rom: Vec<u8>) -> Result<Self, CartridgeError> {
        if without_copier_header(&rom).len() != rom.len() {
            rom.drain(..0x200);
        }
        if rom.len() < 0x150 {
            return Err(CartridgeError::TooSmall(rom.len()));
        }

        // The header checksum isn't checked: only the boot ROM does, and it
        // locks up on a bad one, as it does when it runs here. Without it,
        // games with a wrong checksum (verified dumps among them) play, as
        // they do in other emulators.

        let header = Header::parse(&rom).ok_or(CartridgeError::TooSmall(rom.len()))?;
        let cartridge_type = header.cartridge_type;
        let ram_bytes = header.ram_bytes;
        let mapper = match cartridge_type {
            0x01..=0x03 => {
                Mapper::Mbc1 { rom_bank: 1, upper: 0, ram_enabled: false, mode: 0, multicart: Self::is_multicart(&rom) }
            }
            0x05 | 0x06 => Mapper::Mbc2 { rom_bank: 1, ram_enabled: false },
            0x0F..=0x13 => Mapper::Mbc3 { rom_bank: 1, select: 0, ram_enabled: false, latch_armed: false },
            0x19..=0x1E => Mapper::Mbc5 { rom_bank: 1, ram_bank: 0, ram_enabled: false },
            _ => Mapper::None,
        };
        Ok(Self {
            // Uninitialized SRAM on real carts reads mostly 0xFF.
            ram: vec![0xFF; ram_bytes as usize],
            rtc: header.has_rtc().then(Rtc::default),
            rumble: header.has_rumble().then(Rumble::default),
            header,
            rom,
            mapper,
        })
    }

    /// 1 MiB MBC1 carts with a second Nintendo logo at bank 0x10 are
    /// multi-game compilations (e.g. Mortal Kombat I & II, Bomberman
    /// Collection).
    fn is_multicart(rom: &[u8]) -> bool {
        rom.len() == 0x10_0000 && rom[0x40104..0x40134] == rom[0x104..0x134]
    }

    pub fn mapper_name(&self) -> &'static str {
        match self.mapper {
            Mapper::Mbc1 { multicart: true, .. } => "MBC1 multicart",
            _ => self.header.mapper_name(),
        }
    }

    /// Cartridge RAM (battery-backed on some carts).
    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    pub fn ram_mut(&mut self) -> &mut [u8] {
        &mut self.ram
    }

    /// What a battery keeps alive, in the de-facto standard `.sav` layout:
    /// the RAM, then for clock carts 48 bytes of RTC data (current and
    /// latched registers as 32-bit values, then a 64-bit UNIX timestamp),
    /// as written by VBA-M, BGB and mGBA. `None` if there is nothing to keep.
    pub fn battery_data(&self) -> Option<Vec<u8>> {
        if !self.header.has_battery() || (self.ram.is_empty() && self.rtc.is_none()) {
            return None;
        }
        let mut out = self.ram.clone();
        if let Some(rtc) = &self.rtc {
            for &v in rtc.regs.iter().chain(&rtc.latched) {
                out.extend_from_slice(&(v as u32).to_le_bytes());
            }
            out.extend_from_slice(&unix_now().to_le_bytes());
        }
        Some(out)
    }

    /// Restore from a `.sav` file. Extra bytes after the RAM are accepted
    /// (other emulators append data); a clock block, if present, restores
    /// the RTC and advances it by the real time since the save was written.
    pub fn load_battery_data(&mut self, data: &[u8]) -> Result<(), String> {
        if data.len() < self.ram.len() {
            return Err(format!("save file is {} bytes; this cartridge has {} bytes of RAM", data.len(), self.ram.len()));
        }
        let n = self.ram.len();
        self.ram.copy_from_slice(&data[..n]);
        let rest = &data[n..];
        if let Some(rtc) = &mut self.rtc
            && rest.len() >= 44
        {
            let word = |i: usize| u32::from_le_bytes(rest[i * 4..i * 4 + 4].try_into().unwrap());
            for (i, mask) in RTC_MASKS.iter().enumerate() {
                rtc.regs[i] = word(i) as u8 & mask;
                rtc.latched[i] = word(i + 5) as u8 & mask;
            }
            // Some emulators write a 32-bit timestamp (44-byte block).
            let saved_at = if rest.len() >= 48 {
                u64::from_le_bytes(rest[40..48].try_into().unwrap())
            } else {
                word(10) as u64
            };
            rtc.advance_seconds(unix_now().saturating_sub(saved_at));
        }
        Ok(())
    }

    /// Advance time-based cartridge hardware (RTC, rumble duty).
    pub fn tick(&mut self, cycles: u64) {
        if let Some(rtc) = &mut self.rtc {
            rtc.tick(cycles);
        }
        if let Some(r) = &mut self.rumble {
            r.total_cycles += cycles;
            if r.motor {
                r.on_cycles += cycles;
            }
        }
    }

    /// Fraction of time (0..=1) the rumble motor was on since the last
    /// call. Games pulse the motor to vary its strength.
    pub fn take_rumble(&mut self) -> f32 {
        let Some(r) = &mut self.rumble else { return 0.0 };
        let level = if r.total_cycles == 0 { 0.0 } else { r.on_cycles as f32 / r.total_cycles as f32 };
        r.on_cycles = 0;
        r.total_cycles = 0;
        level
    }

    fn rom_at(&self, offset: usize) -> u8 {
        // ROM sizes are powers of two, so bank numbers wrap like address lines.
        self.rom[offset % self.rom.len()]
    }

    /// Offset into cart RAM for `addr`, or `None` if RAM is absent, disabled
    /// or not selected.
    fn ram_offset(&self, addr: u16) -> Option<usize> {
        if self.ram.is_empty() {
            return None;
        }
        let local = (addr - 0xA000) as usize;
        let bank = match self.mapper {
            Mapper::None => 0,
            Mapper::Mbc1 { ram_enabled: false, .. }
            | Mapper::Mbc2 { ram_enabled: false, .. }
            | Mapper::Mbc3 { ram_enabled: false, .. }
            | Mapper::Mbc5 { ram_enabled: false, .. } => return None,
            Mapper::Mbc1 { upper, mode, .. } => {
                if mode == 1 {
                    upper as usize
                } else {
                    0
                }
            }
            // 512 half-bytes, mirrored across the whole window.
            Mapper::Mbc2 { .. } => return Some(local & 0x1FF),
            Mapper::Mbc3 { select, .. } if select <= 7 => select as usize,
            Mapper::Mbc3 { .. } => return None,
            Mapper::Mbc5 { ram_bank, .. } => ram_bank as usize,
        };
        Some((bank * 0x2000 + local) % self.ram.len())
    }

    /// The RTC register selected for 0xA000-0xBFFF, if any.
    fn rtc_register(&self) -> Option<usize> {
        match self.mapper {
            Mapper::Mbc3 { select: s @ 0x08..=0x0C, ram_enabled: true, .. } if self.rtc.is_some() => {
                Some((s - 0x08) as usize)
            }
            _ => None,
        }
    }

    pub fn read(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x3FFF => {
                let bank = match self.mapper {
                    Mapper::Mbc1 { upper, mode: 1, multicart, .. } => (upper as usize) << if multicart { 4 } else { 5 },
                    _ => 0,
                };
                self.rom_at(bank * 0x4000 + addr as usize)
            }
            0x4000..=0x7FFF => {
                let bank = match self.mapper {
                    Mapper::None => 1,
                    Mapper::Mbc1 { rom_bank, upper, multicart: false, .. } => {
                        ((upper as usize) << 5) | rom_bank.max(1) as usize
                    }
                    Mapper::Mbc1 { rom_bank, upper, multicart: true, .. } => {
                        ((upper as usize) << 4) | (rom_bank.max(1) & 0x0F) as usize
                    }
                    Mapper::Mbc2 { rom_bank, .. } => rom_bank as usize,
                    Mapper::Mbc3 { rom_bank, .. } => rom_bank.max(1) as usize,
                    Mapper::Mbc5 { rom_bank, .. } => rom_bank as usize,
                };
                self.rom_at(bank * 0x4000 + (addr - 0x4000) as usize)
            }
            0xA000..=0xBFFF => {
                if let (Some(reg), Some(rtc)) = (self.rtc_register(), &self.rtc) {
                    return rtc.latched[reg];
                }
                match self.ram_offset(addr) {
                    Some(o) if matches!(self.mapper, Mapper::Mbc2 { .. }) => self.ram[o] | 0xF0,
                    Some(o) => self.ram[o],
                    None => 0xFF,
                }
            }
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        if let 0xA000..=0xBFFF = addr {
            if let Some(reg) = self.rtc_register() {
                if let Some(rtc) = &mut self.rtc {
                    rtc.write(reg, value);
                }
            } else if let Some(o) = self.ram_offset(addr) {
                let is_mbc2 = matches!(self.mapper, Mapper::Mbc2 { .. });
                self.ram[o] = if is_mbc2 { value & 0x0F } else { value };
            }
            return;
        }
        let big_rom = self.rom.len() > 0x20_0000;
        let big_ram = self.ram.len() > 0x8000;
        match (&mut self.mapper, addr) {
            (Mapper::None, _) => {}

            (Mapper::Mbc1 { ram_enabled, .. }, 0x0000..=0x1FFF) => *ram_enabled = value & 0x0F == 0x0A,
            (Mapper::Mbc1 { rom_bank, .. }, 0x2000..=0x3FFF) => *rom_bank = value & 0x1F,
            (Mapper::Mbc1 { upper, .. }, 0x4000..=0x5FFF) => *upper = value & 0x03,
            (Mapper::Mbc1 { mode, .. }, 0x6000..=0x7FFF) => *mode = value & 0x01,

            // Address bit 8 chooses between RAM enable and ROM bank.
            (Mapper::Mbc2 { ram_enabled, rom_bank }, 0x0000..=0x3FFF) => {
                if addr & 0x0100 == 0 {
                    *ram_enabled = value & 0x0F == 0x0A;
                } else {
                    *rom_bank = (value & 0x0F).max(1);
                }
            }

            (Mapper::Mbc3 { ram_enabled, .. }, 0x0000..=0x1FFF) => *ram_enabled = value & 0x0F == 0x0A,
            // MBC30 (Pokémon Crystal, Japan) has an 8-bit bank register.
            (Mapper::Mbc3 { rom_bank, .. }, 0x2000..=0x3FFF) => *rom_bank = value & if big_rom { 0xFF } else { 0x7F },
            (Mapper::Mbc3 { select, .. }, 0x4000..=0x5FFF) => *select = value & 0x0F,
            (Mapper::Mbc3 { latch_armed, .. }, 0x6000..=0x7FFF) => {
                if *latch_armed
                    && value == 1
                    && let Some(rtc) = &mut self.rtc
                {
                    rtc.latched = rtc.regs;
                }
                *latch_armed = value == 0;
            }

            (Mapper::Mbc5 { ram_enabled, .. }, 0x0000..=0x1FFF) => *ram_enabled = value & 0x0F == 0x0A,
            (Mapper::Mbc5 { rom_bank, .. }, 0x2000..=0x2FFF) => *rom_bank = (*rom_bank & 0x100) | value as u16,
            (Mapper::Mbc5 { rom_bank, .. }, 0x3000..=0x3FFF) => {
                *rom_bank = (*rom_bank & 0xFF) | ((value as u16 & 1) << 8)
            }
            (Mapper::Mbc5 { ram_bank, .. }, 0x4000..=0x5FFF) => {
                if let Some(r) = &mut self.rumble {
                    // Rumble carts use bit 3 for the motor.
                    r.motor = value & 0x08 != 0;
                    *ram_bank = value & 0x07;
                } else {
                    *ram_bank = value & if big_ram { 0x0F } else { 0x03 };
                }
            }
            _ => {}
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.blob(&self.ram);
        match self.mapper {
            Mapper::None => {}
            Mapper::Mbc1 { rom_bank, upper, ram_enabled, mode, .. } => {
                w.u8(rom_bank);
                w.u8(upper);
                w.bool(ram_enabled);
                w.u8(mode);
            }
            Mapper::Mbc2 { rom_bank, ram_enabled } => {
                w.u8(rom_bank);
                w.bool(ram_enabled);
            }
            Mapper::Mbc3 { rom_bank, select, ram_enabled, latch_armed } => {
                w.u8(rom_bank);
                w.u8(select);
                w.bool(ram_enabled);
                w.bool(latch_armed);
            }
            Mapper::Mbc5 { rom_bank, ram_bank, ram_enabled } => {
                w.u16(rom_bank);
                w.u8(ram_bank);
                w.bool(ram_enabled);
            }
        }
        if let Some(rtc) = &self.rtc {
            w.bytes(&rtc.regs);
            w.bytes(&rtc.latched);
            w.u64(rtc.sub_second);
        }
        if let Some(r) = &self.rumble {
            w.bool(r.motor);
        }
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let ram = r.blob()?;
        if ram.len() == self.ram.len() {
            self.ram.copy_from_slice(ram);
        }
        match &mut self.mapper {
            Mapper::None => {}
            Mapper::Mbc1 { rom_bank, upper, ram_enabled, mode, .. } => {
                *rom_bank = r.u8()?;
                *upper = r.u8()?;
                *ram_enabled = r.bool()?;
                *mode = r.u8()?;
            }
            Mapper::Mbc2 { rom_bank, ram_enabled } => {
                *rom_bank = r.u8()?;
                *ram_enabled = r.bool()?;
            }
            Mapper::Mbc3 { rom_bank, select, ram_enabled, latch_armed } => {
                *rom_bank = r.u8()?;
                *select = r.u8()?;
                *ram_enabled = r.bool()?;
                *latch_armed = r.bool()?;
            }
            Mapper::Mbc5 { rom_bank, ram_bank, ram_enabled } => {
                *rom_bank = r.u16()?;
                *ram_bank = r.u8()?;
                *ram_enabled = r.bool()?;
            }
        }
        if let Some(rtc) = &mut self.rtc {
            r.bytes_into(&mut rtc.regs)?;
            r.bytes_into(&mut rtc.latched)?;
            rtc.sub_second = r.u64()?;
        }
        if let Some(rumble) = &mut self.rumble {
            rumble.motor = r.bool()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix_checksum(rom: &mut [u8]) {
        rom[0x14D] = rom[0x134..=0x14C].iter().fold(0u8, |a, &b| a.wrapping_sub(b).wrapping_sub(1));
    }

    fn rom_with_title(title: &[u8]) -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        rom[0x134..0x134 + title.len()].copy_from_slice(title);
        fix_checksum(&mut rom);
        rom
    }

    /// A ROM of `banks` 16 KiB banks where byte 0x10 of each bank holds its
    /// bank number (low byte) and byte 0x11 the high byte.
    fn banked(cart_type: u8, banks: usize, ram_code: u8) -> Cartridge {
        let mut rom = vec![0u8; 0x4000 * banks];
        for bank in 0..banks {
            rom[bank * 0x4000 + 0x10] = bank as u8;
            rom[bank * 0x4000 + 0x11] = (bank >> 8) as u8;
        }
        rom[0x147] = cart_type;
        rom[0x149] = ram_code;
        fix_checksum(&mut rom);
        Cartridge::from_bytes(rom).unwrap()
    }

    fn bank_at_4000(c: &Cartridge) -> usize {
        c.read(0x4010) as usize | (c.read(0x4011) as usize) << 8
    }

    #[test]
    fn parses_header() {
        let cart = Cartridge::from_bytes(rom_with_title(b"TESSERA")).unwrap();
        assert_eq!(cart.header.title, "TESSERA");
        assert_eq!(cart.header.mapper_name(), "ROM only");
        assert_eq!(cart.header.rom_banks, 2);
    }

    #[test]
    fn drops_a_copier_header() {
        let mut rom = vec![0u8; 0x200];
        let mut game = rom_with_title(b"COPIED");
        game[0x104..0x108].copy_from_slice(&[0xCE, 0xED, 0x66, 0x66]);
        rom.extend(game);
        let cart = Cartridge::from_bytes(rom).unwrap();
        assert_eq!(cart.header.title, "COPIED");
        assert_eq!(cart.rom.len(), 0x8000);
    }

    #[test]
    fn loads_a_bad_header_checksum() {
        let mut rom = rom_with_title(b"X");
        rom[0x14D] ^= 0xFF;
        assert_eq!(Cartridge::from_bytes(rom).unwrap().header.title, "X");
    }

    #[test]
    fn mbc1_switches_rom_banks() {
        let mut cart = banked(0x01, 8, 0);
        assert_eq!(bank_at_4000(&cart), 1, "bank 0 in the switchable window reads as bank 1");
        cart.write(0x2000, 5);
        assert_eq!(bank_at_4000(&cart), 5);
        cart.write(0x2000, 0);
        assert_eq!(bank_at_4000(&cart), 1);
        assert_eq!(cart.read(0x0010), 0);
    }

    #[test]
    fn mbc1_multicart_uses_four_bit_banks() {
        let mut rom = vec![0u8; 0x10_0000];
        for bank in 0..64 {
            rom[bank * 0x4000 + 0x10] = bank as u8;
        }
        rom[0x104..0x134].fill(0xCE);
        rom[0x40104..0x40134].fill(0xCE);
        rom[0x147] = 0x01;
        fix_checksum(&mut rom);
        let mut cart = Cartridge::from_bytes(rom).unwrap();
        assert_eq!(cart.mapper_name(), "MBC1 multicart");
        cart.write(0x4000, 1); // second game
        cart.write(0x2000, 2);
        assert_eq!(cart.read(0x4010), 0x12);
        cart.write(0x6000, 1);
        assert_eq!(cart.read(0x0010), 0x10, "mode 1 maps the game's first bank at 0x0000");
    }

    #[test]
    fn mbc2_banks_and_half_byte_ram() {
        let mut cart = banked(0x06, 16, 0);
        cart.write(0x2100, 7); // address bit 8 set: ROM bank
        assert_eq!(bank_at_4000(&cart), 7);
        cart.write(0x2100, 0);
        assert_eq!(bank_at_4000(&cart), 1);

        assert_eq!(cart.read(0xA000), 0xFF, "RAM disabled");
        cart.write(0x0000, 0x0A); // bit 8 clear: RAM enable
        cart.write(0xA000, 0x5C);
        assert_eq!(cart.read(0xA000), 0xFC, "only the low nibble exists");
        assert_eq!(cart.read(0xA200), 0xFC, "mirrored every 512 bytes");
        assert_eq!(cart.battery_data().unwrap().len(), 512);
    }

    #[test]
    fn mbc3_banks_ram_and_rtc() {
        let mut cart = banked(0x10, 128, 0x03);
        cart.write(0x2000, 0x45);
        assert_eq!(bank_at_4000(&cart), 0x45);
        cart.write(0x0000, 0x0A);
        cart.write(0x4000, 2);
        cart.write(0xA000, 0x22);
        cart.write(0x4000, 0);
        assert_eq!(cart.read(0xA000), 0xFF);
        cart.write(0x4000, 2);
        assert_eq!(cart.read(0xA000), 0x22);

        // Set the clock to 23:59:58, day 511, then run 3 seconds.
        for (reg, v) in [(0x08, 58), (0x09, 59), (0x0A, 23), (0x0B, 0xFF), (0x0C, 0x01)] {
            cart.write(0x4000, reg);
            cart.write(0xA000, v);
        }
        cart.tick(CLOCK_HZ * 3);
        // Reads show the latched copy until the game latches again.
        cart.write(0x4000, 0x08);
        assert_eq!(cart.read(0xA000), 58);
        cart.write(0x6000, 0);
        cart.write(0x6000, 1);
        assert_eq!(cart.read(0xA000), 1);
        cart.write(0x4000, 0x0C);
        assert_eq!(cart.read(0xA000) & 0x81, 0x80, "day counter wrapped and set carry");
    }

    #[test]
    fn rtc_counts_out_of_range_values_without_carry() {
        let mut rtc = Rtc::default();
        rtc.write(0, 62);
        rtc.tick_second();
        rtc.tick_second();
        assert_eq!(rtc.regs[0], 0);
        assert_eq!(rtc.regs[1], 0, "no carry from an invalid wrap");
        rtc.write(4, 0x40); // halt
        rtc.advance_seconds(100);
        assert_eq!(rtc.regs[0], 0);
    }

    #[test]
    fn rtc_save_round_trips_and_catches_up() {
        let mut cart = banked(0x10, 4, 0x02);
        cart.write(0x0000, 0x0A);
        cart.write(0x4000, 0x0A); // hours
        cart.write(0xA000, 5);
        let mut save = cart.battery_data().unwrap();
        assert_eq!(save.len(), 0x2000 + 48);
        // Pretend the save was written two hours ago.
        let n = save.len();
        let then = unix_now() - 2 * 3600;
        save[n - 8..].copy_from_slice(&then.to_le_bytes());

        let mut other = banked(0x10, 4, 0x02);
        other.load_battery_data(&save).unwrap();
        assert_eq!(other.rtc.as_ref().unwrap().regs[2], 7);
        // A plain RAM-only save (from another emulator) still loads.
        other.load_battery_data(&save[..0x2000]).unwrap();
    }

    #[test]
    fn mbc5_nine_bit_banks_and_rumble() {
        let mut cart = banked(0x19, 512, 0);
        cart.write(0x2000, 0x00);
        assert_eq!(bank_at_4000(&cart), 0, "MBC5 can map bank 0 high");
        cart.write(0x2000, 0x34);
        cart.write(0x3000, 0x01);
        assert_eq!(bank_at_4000(&cart), 0x134);

        let mut rumble = banked(0x1C, 4, 0);
        rumble.write(0x4000, 0x08);
        rumble.tick(300);
        rumble.write(0x4000, 0x00);
        rumble.tick(100);
        assert!((rumble.take_rumble() - 0.75).abs() < 1e-6);
        assert_eq!(rumble.take_rumble(), 0.0);
    }
}
