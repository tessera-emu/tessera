//! Cartridge header parsing and memory bank controllers: every mapper
//! Nintendo licensed (ROM-only, MBC1 and its multicarts, MBC2, MBC3 with its
//! clock, MBC5 with rumble, MBC6, MBC7, MMM01, M161, HuC1, HuC-3, TAMA5 and
//! the Pocket Camera), plus Wisdom Tree's. Unknown types run as MBC5, as
//! mGBA does.

mod camera;
mod huc3;
mod mbc6;
mod mbc7;
mod mmm01;
mod tama5;

pub(crate) use camera::fit_picture;
#[cfg(test)]
pub(crate) use camera::{SENSOR_H, SENSOR_W};

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use tessera_core::{StateError, StateReader, StateWriter};

use crate::CLOCK_HZ;
use crate::cheats::RomPatch;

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

/// The first bytes of the Nintendo logo every header carries.
const LOGO: [u8; 4] = [0xCE, 0xED, 0x66, 0x66];

/// Where the header that describes the cartridge is: MMM01 compilations
/// keep it with their menu in the last 32 KiB (the first one is the first
/// game's).
fn header_base(rom: &[u8]) -> usize {
    if rom.len() >= 0x8000 {
        let base = rom.len() - 0x8000;
        if rom[base + 0x104..base + 0x108] == LOGO && (0x0B..=0x0D).contains(&rom[base + 0x147]) {
            return base;
        }
    }
    0
}

/// The ROM without the 512-byte header old copier devices put in front of
/// the cartridge's in their dumps (the file is then 512 bytes over a whole
/// number of banks, with the Nintendo logo 512 bytes late).
fn without_copier_header(rom: &[u8]) -> &[u8] {
    if rom.len() % 0x4000 == 0x200 && rom.get(0x304..0x308) == Some(&LOGO) {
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
        let rom = &rom[header_base(rom)..];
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
            // MBC7's save is a 256-byte EEPROM; TAMA5 has 32 bytes.
            (0x22, _) => 256,
            (0xFD, _) => 32,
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

    /// Made only for the Game Boy Color (`0xC0`): it won't start on an
    /// original Game Boy.
    pub fn is_color_only(&self) -> bool {
        self.cgb_flag & 0xC0 == 0xC0
    }

    pub fn mapper_name(&self) -> &'static str {
        match self.cartridge_type {
            0x00 | 0x08 | 0x09 => "ROM only",
            0x01..=0x03 => "MBC1",
            0x05 | 0x06 => "MBC2",
            0x0B..=0x0D => "MMM01",
            0x0F..=0x13 => "MBC3",
            0x19..=0x1E => "MBC5",
            0x20 => "MBC6",
            0x22 => "MBC7",
            0xFC => "Pocket Camera",
            0xFD => "TAMA5",
            0xFE => "HuC-3",
            0xFF => "HuC1",
            _ => "unknown (run as MBC5)",
        }
    }

    /// Whether the cartridge keeps its RAM (and RTC) alive with a battery.
    pub fn has_battery(&self) -> bool {
        matches!(
            self.cartridge_type,
            0x03 | 0x06 | 0x09 | 0x0D | 0x0F | 0x10 | 0x13 | 0x1B | 0x1E | 0x20 | 0x22 | 0xFC | 0xFD | 0xFE | 0xFF
        )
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
    /// Hudson's HuC1: RAM is always on; 0x0E at 0x0000 shows the infrared
    /// port in its place.
    Huc1 {
        rom_bank: u8,
        ram_bank: u8,
        ir: bool,
    },
    Huc3(Box<huc3::Huc3>),
    Mmm01(mmm01::Mmm01),
    /// Mani's 4 in 1: one switch of the whole 32 KiB, then locked.
    M161 {
        bank: u8,
        locked: bool,
    },
    /// Wisdom Tree: the low byte of a write's address picks a 32 KiB bank.
    WisdomTree {
        bank: u8,
    },
    Mbc6(Box<mbc6::Mbc6>),
    Mbc7(Box<mbc7::Mbc7>),
    Camera(Box<camera::Camera>),
    Tama5(Box<tama5::Tama5>),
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

/// A cartridge clock's time, the same whichever emulator keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clock {
    /// MBC3: seconds, minutes, hours, day low, and day high (bit 0 = day
    /// bit 8, bit 6 = halt, bit 7 = day counter carry).
    Mbc3([u8; 5]),
    /// HuC-3: minutes into the day, and days (12 bits).
    Huc3 { minutes: u32, days: u32 },
}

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

pub(crate) fn unix_now() -> u64 {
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
    /// Something on the board runs with time: a clock, a camera or a motor.
    timed: bool,
    /// Game Genie codes in effect.
    rom_patches: Vec<RomPatch>,
    /// ROM reads take [`Self::read_rom_slow`]: an MBC6, or Game Genie codes.
    slow_rom: bool,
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
            0x00 if Self::is_wisdom_tree(&rom) => Mapper::WisdomTree { bank: 0 },
            0xC0 if rom[0x14A] == 0xD1 => Mapper::WisdomTree { bank: 0 },
            0x00 if Self::is_m161(&rom) => Mapper::M161 { bank: 0, locked: false },
            0x00 | 0x08 | 0x09 => Mapper::None,
            0x01..=0x03 => {
                Mapper::Mbc1 { rom_bank: 1, upper: 0, ram_enabled: false, mode: 0, multicart: Self::is_multicart(&rom) }
            }
            0x05 | 0x06 => Mapper::Mbc2 { rom_bank: 1, ram_enabled: false },
            0x0B..=0x0D => Mapper::Mmm01(mmm01::Mmm01::default()),
            0x0F..=0x13 => Mapper::Mbc3 { rom_bank: 1, select: 0, ram_enabled: false, latch_armed: false },
            0x20 => Mapper::Mbc6(Box::default()),
            0x22 => Mapper::Mbc7(Box::default()),
            0xFC => Mapper::Camera(Box::default()),
            0xFD => Mapper::Tama5(Box::default()),
            0xFE => Mapper::Huc3(Box::default()),
            0xFF => Mapper::Huc1 { rom_bank: 1, ram_bank: 0, ir: false },
            // MBC5, and unknown types, which mGBA also runs as MBC5.
            _ => Mapper::Mbc5 { rom_bank: 1, ram_bank: 0, ram_enabled: false },
        };
        Ok(Self {
            // Uninitialized SRAM on real carts reads mostly 0xFF.
            ram: vec![0xFF; ram_bytes as usize],
            rtc: header.has_rtc().then(Rtc::default),
            rumble: header.has_rumble().then(Rumble::default),
            timed: header.has_rtc()
                || header.has_rumble()
                || matches!(mapper, Mapper::Huc3(_) | Mapper::Tama5(_) | Mapper::Camera(_)),
            rom_patches: Vec::new(),
            slow_rom: matches!(mapper, Mapper::Mbc6(_)),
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

    /// Wisdom Tree's games: a blank or "WISDOM TREE" title over more than
    /// 32 KiB of ROM-only cartridge (Pan Docs' detection, and mGBA's for the
    /// dumps with a blank header).
    fn is_wisdom_tree(rom: &[u8]) -> bool {
        if rom.len() <= 0x8000 {
            return false;
        }
        let title = &rom[0x134..0x13F];
        if title == b"WISDOM TREE" || title == b"WISDOM\0TREE" {
            return true;
        }
        rom[0x134..0x14C].iter().all(|&b| b == 0)
            && rom[0xF0..0x100].iter().all(|&b| b == 0)
            && rom[0x14D] == 0xE7
            && rom[0x300..].windows(11).any(|w| &w[..6] == b"WISDOM" && &w[7..] == b"TREE")
    }

    /// Mani's M161 4 in 1: a ROM-only header over more than 32 KiB, with
    /// more games' headers at 32 KiB steps.
    fn is_m161(rom: &[u8]) -> bool {
        rom.len() > 0x8000
            && rom.len() <= 0x4_0000
            && (1..rom.len() / 0x8000).any(|i| rom[i * 0x8000 + 0x104..i * 0x8000 + 0x108] == LOGO)
    }

    pub fn mapper_name(&self) -> &'static str {
        match self.mapper {
            Mapper::Mbc1 { multicart: true, .. } => "MBC1 multicart",
            Mapper::WisdomTree { .. } => "Wisdom Tree",
            Mapper::M161 { .. } => "M161",
            _ => self.header.mapper_name(),
        }
    }

    /// The tilt an MBC7 cartridge's accelerometer reads, each axis -1 to 1
    /// (right and down positive).
    pub fn set_tilt(&mut self, x: f32, y: f32) {
        if let Mapper::Mbc7(m) = &mut self.mapper {
            m.set_tilt(x, y);
        }
    }

    /// Whether the cartridge has a tilt sensor.
    pub fn has_tilt(&self) -> bool {
        matches!(self.mapper, Mapper::Mbc7(_))
    }

    /// The picture a Pocket Camera takes: grayscale, `SENSOR_W` x `SENSOR_H`.
    pub fn set_camera_picture(&mut self, picture: Vec<u8>) {
        if let Mapper::Camera(c) = &mut self.mapper {
            c.set_picture(picture);
        }
    }

    /// Game Genie codes: these ROM addresses read as something else.
    pub fn set_rom_patches(&mut self, patches: Vec<RomPatch>) {
        self.slow_rom = !patches.is_empty() || matches!(self.mapper, Mapper::Mbc6(_));
        self.rom_patches = patches;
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
    ///
    /// Both sets of registers hold the clock's time now: VBA-M and BGB
    /// carry on from the current ones, mGBA from the latched ones, so
    /// either way the clock picks up where it was.
    pub fn battery_data(&self) -> Option<Vec<u8>> {
        let more = matches!(self.mapper, Mapper::Huc3(_) | Mapper::Tama5(_) | Mapper::Mbc6(_));
        if !self.header.has_battery() || (self.ram.is_empty() && self.rtc.is_none() && !more) {
            return None;
        }
        let mut out = self.ram.clone();
        if let Some(rtc) = &self.rtc {
            for &v in rtc.regs.iter().chain(&rtc.regs) {
                out.extend_from_slice(&(v as u32).to_le_bytes());
            }
            out.extend_from_slice(&unix_now().to_le_bytes());
        }
        // After the RAM: mGBA's clock blocks for HuC-3 and TAMA5, and
        // MBC6's flash.
        match &self.mapper {
            Mapper::Huc3(h) => out.extend(h.save_suffix(unix_now())),
            Mapper::Tama5(t) => out.extend(t.save_suffix(unix_now())),
            Mapper::Mbc6(m) => out.extend_from_slice(m.flash()),
            _ => {}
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
        match &mut self.mapper {
            Mapper::Huc3(h) => h.load_suffix(rest, unix_now()),
            Mapper::Tama5(t) => t.load_suffix(rest, unix_now()),
            Mapper::Mbc6(m) => m.load_flash(rest),
            _ => {}
        }
        Ok(())
    }

    /// The clock's time, on carts with a clock: MBC3's registers (seconds,
    /// minutes, hours, day low, day high with its halt and carry bits) or
    /// HuC-3's minutes and days.
    pub fn clock(&self) -> Option<Clock> {
        if let Some(rtc) = &self.rtc {
            return Some(Clock::Mbc3(rtc.regs));
        }
        match &self.mapper {
            Mapper::Huc3(h) => {
                let (minutes, days) = h.time();
                Some(Clock::Huc3 { minutes, days })
            }
            _ => None,
        }
    }

    /// Set the clock to `clock` as it was at UNIX time `at`; it catches up
    /// on the time since. Ignored if the cart's clock is of another kind.
    pub fn set_clock(&mut self, clock: Clock, at: u64) {
        let ago = unix_now().saturating_sub(at);
        match (clock, &mut self.rtc, &mut self.mapper) {
            (Clock::Mbc3(regs), Some(rtc), _) => {
                for (i, mask) in RTC_MASKS.iter().enumerate() {
                    rtc.regs[i] = regs[i] & mask;
                }
                rtc.latched = rtc.regs;
                rtc.sub_second = 0;
                rtc.advance_seconds(ago);
            }
            (Clock::Huc3 { minutes, days }, _, Mapper::Huc3(h)) => h.set_time(minutes, days, ago),
            _ => {}
        }
    }

    /// Advance time-based cartridge hardware (clocks, the camera, rumble
    /// duty).
    #[inline]
    pub fn tick(&mut self, cycles: u64) {
        if self.timed {
            self.tick_parts(cycles);
        }
    }

    fn tick_parts(&mut self, cycles: u64) {
        match &mut self.mapper {
            Mapper::Huc3(h) => h.tick(cycles),
            Mapper::Tama5(t) => t.tick(cycles),
            Mapper::Camera(c) => c.tick(cycles, &mut self.ram),
            _ => {}
        }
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
        match self.rom.get(offset) {
            Some(&v) => v,
            None => self.rom[offset % self.rom.len()],
        }
    }

    /// Offset into cart RAM for `addr`, or `None` if RAM is absent, disabled
    /// or not selected.
    fn ram_offset(&self, addr: u16) -> Option<usize> {
        if self.ram.is_empty() {
            return None;
        }
        let local = (addr - 0xA000) as usize;
        let bank = match &self.mapper {
            Mapper::None => 0,
            Mapper::Mbc1 { ram_enabled: false, .. }
            | Mapper::Mbc2 { ram_enabled: false, .. }
            | Mapper::Mbc3 { ram_enabled: false, .. }
            | Mapper::Mbc5 { ram_enabled: false, .. } => return None,
            Mapper::Mbc1 { upper, mode, .. } => {
                if *mode == 1 {
                    *upper as usize
                } else {
                    0
                }
            }
            // 512 half-bytes, mirrored across the whole window.
            Mapper::Mbc2 { .. } => return Some(local & 0x1FF),
            Mapper::Mbc3 { select, .. } if *select <= 7 => *select as usize,
            Mapper::Mbc3 { .. } => return None,
            Mapper::Mbc5 { ram_bank, .. } => *ram_bank as usize,
            Mapper::Huc1 { ram_bank, .. } => *ram_bank as usize,
            Mapper::Huc3(h) if h.ram_access().is_some() => h.ram_bank as usize,
            Mapper::Mmm01(m) if m.ram_enabled() => m.ram_bank(),
            Mapper::Mbc6(m) => return m.ram_offset(addr).map(|o| o % self.ram.len()),
            Mapper::Camera(c) => (c.ram_bank & 0x0F) as usize,
            _ => return None,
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

    /// Where in the ROM `addr` (0x0000-0x7FFF) reads from.
    fn rom_offset(&self, addr: u16) -> usize {
        let a = addr as usize;
        match &self.mapper {
            Mapper::WisdomTree { bank } | Mapper::M161 { bank, .. } => return *bank as usize * 0x8000 + a,
            Mapper::Mmm01(m) => return m.rom_offset(addr, self.rom.len()),
            _ => {}
        }
        if addr < 0x4000 {
            let bank = match self.mapper {
                Mapper::Mbc1 { upper, mode: 1, multicart, .. } => (upper as usize) << if multicart { 4 } else { 5 },
                _ => 0,
            };
            return bank * 0x4000 + a;
        }
        let bank = match &self.mapper {
            Mapper::Mbc1 { rom_bank, upper, multicart: false, .. } => ((*upper as usize) << 5) | (*rom_bank).max(1) as usize,
            Mapper::Mbc1 { rom_bank, upper, multicart: true, .. } => {
                ((*upper as usize) << 4) | ((*rom_bank).max(1) & 0x0F) as usize
            }
            Mapper::Mbc2 { rom_bank, .. } => *rom_bank as usize,
            Mapper::Mbc3 { rom_bank, .. } => (*rom_bank).max(1) as usize,
            Mapper::Mbc5 { rom_bank, .. } => *rom_bank as usize,
            Mapper::Huc1 { rom_bank, .. } => *rom_bank as usize,
            Mapper::Huc3(h) => h.rom_bank as usize,
            Mapper::Mbc7(m) => m.rom_bank as usize,
            Mapper::Camera(c) => c.rom_bank as usize,
            Mapper::Tama5(t) => t.rom_bank(),
            _ => 1,
        };
        bank * 0x4000 + (a - 0x4000)
    }

    /// A ROM read from an MBC6, or with Game Genie codes on. Kept out of
    /// [`Self::read`]: inlined there it slows every other game by 7%.
    #[cold]
    #[inline(never)]
    fn read_rom_slow(&self, addr: u16) -> u8 {
        let value = match &self.mapper {
            Mapper::Mbc6(m) if addr >= 0x4000 => m.read_rom(addr, &self.rom),
            _ => self.rom_at(self.rom_offset(addr)),
        };
        let patch = self.rom_patches.iter().find(|p| p.addr == addr && p.old.is_none_or(|old| old == value));
        patch.map_or(value, |p| p.value)
    }

    pub fn read(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x7FFF if self.slow_rom => self.read_rom_slow(addr),
            0x0000..=0x7FFF => self.rom_at(self.rom_offset(addr)),
            0xA000..=0xBFFF => {
                match &self.mapper {
                    Mapper::Mbc7(m) => return m.read_io(addr),
                    Mapper::Tama5(t) => return t.read(addr, &self.ram),
                    // Infrared: no light seen.
                    Mapper::Huc1 { ir: true, .. } => return 0xC0,
                    Mapper::Huc3(h) if h.ram_access().is_none() => return h.read_io(),
                    Mapper::Camera(c) if c.registers_selected() => return c.read_io(addr),
                    Mapper::Camera(c) if c.ram_blocked() => return 0x00,
                    _ => {}
                }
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
            match &mut self.mapper {
                Mapper::Mbc7(m) => return m.write_io(addr, value, &mut self.ram),
                Mapper::Tama5(t) => return t.write(addr, value, &mut self.ram),
                Mapper::Huc1 { ir: true, .. } => return,
                Mapper::Huc3(h) => match h.ram_access() {
                    None => return h.write_io(value),
                    Some(false) => return,
                    Some(true) => {}
                },
                Mapper::Camera(c) => {
                    if c.registers_selected() {
                        return c.write_io(addr, value);
                    }
                    if c.ram_blocked() || !c.ram_writable {
                        return;
                    }
                }
                _ => {}
            }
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
        match &mut self.mapper {
            Mapper::Huc1 { rom_bank, ram_bank, ir } => {
                match addr {
                    0x0000..=0x1FFF => *ir = value == 0x0E,
                    0x2000..=0x3FFF => *rom_bank = value & 0x3F,
                    0x4000..=0x5FFF => *ram_bank = value & 0x03,
                    _ => {}
                }
                return;
            }
            Mapper::Huc3(h) => return h.write_register(addr, value),
            Mapper::Mmm01(m) => return m.write_register(addr, value),
            Mapper::M161 { bank, locked } => {
                if !*locked {
                    *bank = value & 0x07;
                    *locked = true;
                }
                return;
            }
            Mapper::WisdomTree { bank } => {
                *bank = addr as u8;
                return;
            }
            Mapper::Mbc6(m) => return m.write_register(addr, value),
            Mapper::Mbc7(m) => return m.write_register(addr, value),
            Mapper::Camera(c) => return c.write_register(addr, value),
            Mapper::Tama5(_) => return,
            _ => {}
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
            Mapper::Huc1 { rom_bank, ram_bank, ir } => {
                w.u8(rom_bank);
                w.u8(ram_bank);
                w.bool(ir);
            }
            Mapper::M161 { bank, locked } => {
                w.u8(bank);
                w.bool(locked);
            }
            Mapper::WisdomTree { bank } => w.u8(bank),
            Mapper::Huc3(ref h) => h.save(w),
            Mapper::Mmm01(ref m) => m.save(w),
            Mapper::Mbc6(ref m) => m.save(w),
            Mapper::Mbc7(ref m) => m.save(w),
            Mapper::Camera(ref c) => c.save(w),
            Mapper::Tama5(ref t) => t.save(w),
        }
        if let Some(rtc) = &self.rtc {
            w.bytes(&rtc.regs);
            w.bytes(&rtc.latched);
            w.u64(rtc.sub_second);
        }
        if let Some(r) = &self.rumble {
            w.bool(r.motor);
        }
        if self.has_clock() {
            w.u64(unix_now());
        }
    }

    /// Whether the cartridge keeps real time (MBC3's RTC, HuC-3, TAMA5).
    fn has_clock(&self) -> bool {
        self.rtc.is_some() || matches!(self.mapper, Mapper::Huc3(_) | Mapper::Tama5(_))
    }

    /// Moves a real-time clock on by `secs` seconds that passed outside the
    /// game.
    fn catch_up(&mut self, secs: u64) {
        if let Some(rtc) = &mut self.rtc {
            rtc.advance_seconds(secs);
        }
        match &mut self.mapper {
            Mapper::Huc3(h) => h.tick(secs.saturating_mul(CLOCK_HZ)),
            Mapper::Tama5(t) => t.catch_up(secs),
            _ => {}
        }
    }

    /// A real-time clock follows real time, so a state's clock is moved on by
    /// the time since the state was saved, as a `.sav` file's is. `version`
    /// 4 and 5 states have no save time; their clocks resume where they were.
    /// With `as_saved` no time has passed: a clock goes on from where it was.
    pub fn load(&mut self, r: &mut StateReader, version: u16, as_saved: bool) -> Result<(), StateError> {
        self.load_at(r, version, if as_saved { 0 } else { unix_now() })
    }

    fn load_at(&mut self, r: &mut StateReader, version: u16, now: u64) -> Result<(), StateError> {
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
            Mapper::Huc1 { rom_bank, ram_bank, ir } => {
                *rom_bank = r.u8()?;
                *ram_bank = r.u8()?;
                *ir = r.bool()?;
            }
            Mapper::M161 { bank, locked } => {
                *bank = r.u8()?;
                *locked = r.bool()?;
            }
            Mapper::WisdomTree { bank } => *bank = r.u8()?,
            Mapper::Huc3(h) => h.load(r)?,
            Mapper::Mmm01(m) => m.load(r)?,
            Mapper::Mbc6(m) => m.load(r)?,
            Mapper::Mbc7(m) => m.load(r)?,
            Mapper::Camera(c) => c.load(r)?,
            Mapper::Tama5(t) => t.load(r)?,
        }
        if let Some(rtc) = &mut self.rtc {
            r.bytes_into(&mut rtc.regs)?;
            r.bytes_into(&mut rtc.latched)?;
            rtc.sub_second = r.u64()?;
        }
        if let Some(rumble) = &mut self.rumble {
            rumble.motor = r.bool()?;
        }
        if version >= 6 && self.has_clock() {
            let saved_at = r.u64()?;
            self.catch_up(now.saturating_sub(saved_at));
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
    fn rtc_save_holds_the_time_now_in_both_register_sets() {
        let mut cart = banked(0x10, 4, 0x02);
        cart.write(0x6000, 0);
        cart.write(0x6000, 1); // the game latches at 0:00:00
        cart.tick(CLOCK_HZ * 5);
        let save = cart.battery_data().unwrap();
        let block = &save[0x2000..];
        assert_eq!(block[0], 5, "current seconds");
        assert_eq!(&block[..20], &block[20..40], "latched as current: mGBA carries on from those");
    }

    /// Saves `cart`'s state at a fixed time, then loads it into a copy
    /// `secs` later. Older `version`s have no save time at the end.
    fn reload(cart: &Cartridge, version: u16, secs: u64) -> Cartridge {
        const SAVED_AT: u64 = 1_800_000_000;
        let mut w = StateWriter::new();
        cart.save(&mut w);
        let mut bytes = w.into_bytes();
        let n = bytes.len();
        if version >= 6 {
            bytes[n - 8..].copy_from_slice(&SAVED_AT.to_le_bytes());
        } else {
            bytes.truncate(n - 8);
        }
        let mut other = cart.clone();
        let mut r = StateReader::new(&bytes);
        other.load_at(&mut r, version, SAVED_AT + secs).unwrap();
        assert!(r.u8().is_err(), "the whole state was read");
        other
    }

    #[test]
    fn a_state_catches_the_mbc3_clock_up() {
        let mut cart = banked(0x10, 4, 0x02);
        cart.write(0x0000, 0x0A);
        cart.write(0x4000, 0x0A); // hours
        cart.write(0xA000, 5);
        assert_eq!(reload(&cart, 6, 2 * 3600).rtc.unwrap().regs[2], 7);
        // A state from before save times resumes the clock where it was.
        assert_eq!(reload(&cart, 5, 2 * 3600).rtc.unwrap().regs[2], 5);
    }

    /// For recordings, which start the same way whenever they're played.
    #[test]
    fn a_state_loaded_as_saved_keeps_its_clock() {
        let mut cart = banked(0x10, 4, 0x02);
        let mut w = StateWriter::new();
        cart.save(&mut w);
        let mut state = w.into_bytes();
        // Saved two hours ago: the time is the last thing in it.
        let n = state.len();
        state[n - 8..].copy_from_slice(&(unix_now() - 2 * 3600).to_le_bytes());
        cart.load(&mut StateReader::new(&state), 6, true).unwrap();
        assert_eq!(cart.rtc.as_ref().unwrap().regs[2], 0);
        cart.load(&mut StateReader::new(&state), 6, false).unwrap();
        assert_eq!(cart.rtc.as_ref().unwrap().regs[2], 2);
    }

    #[test]
    fn a_state_catches_the_huc3_and_tama5_clocks_up() {
        for ty in [0xFE, 0xFD] {
            let cart = banked(ty, 4, 0x00);
            let mut expected = cart.clone();
            expected.catch_up(2 * 3600);
            let clock = |c: &Cartridge| {
                let d = c.battery_data().unwrap();
                d[..d.len() - 8].to_vec()
            };
            assert_ne!(clock(&expected), clock(&cart), "{ty:#x}: two hours moved the clock");
            assert_eq!(clock(&reload(&cart, 6, 2 * 3600)), clock(&expected), "{ty:#x}");
            assert_eq!(clock(&reload(&cart, 5, 2 * 3600)), clock(&cart), "{ty:#x}");
        }
    }

    #[test]
    fn finds_every_cartridge_type() {
        for (ty, name) in [
            (0x0B, "MMM01"),
            (0x20, "MBC6"),
            (0x22, "MBC7"),
            (0xFC, "Pocket Camera"),
            (0xFD, "TAMA5"),
            (0xFE, "HuC-3"),
            (0xFF, "HuC1"),
            (0xEA, "unknown (run as MBC5)"),
        ] {
            assert_eq!(banked(ty, 4, 0).mapper_name(), name);
        }
        let unknown = banked(0xEA, 8, 0);
        assert!(matches!(unknown.mapper, Mapper::Mbc5 { .. }));
    }

    #[test]
    fn mmm01_header_is_with_the_menu() {
        let mut rom = vec![0u8; 0x40000];
        rom[0x147] = 0x01; // the first game's header
        let menu = rom.len() - 0x8000;
        rom[menu + 0x104..menu + 0x108].copy_from_slice(&LOGO);
        rom[menu + 0x134..menu + 0x138].copy_from_slice(b"MENU");
        rom[menu + 0x147] = 0x0D;
        rom[menu + 0x149] = 0x02;
        let cart = Cartridge::from_bytes(rom).unwrap();
        assert_eq!((cart.header.title.as_str(), cart.mapper_name()), ("MENU", "MMM01"));
        assert_eq!(cart.read(0x0134), b'M', "boots into the menu");
        assert!(cart.header.has_battery());
    }

    #[test]
    fn wisdom_tree_and_m161_switch_32k() {
        let mut rom = vec![0u8; 0x40000];
        for bank in 0..8 {
            rom[bank * 0x8000 + 0x10] = bank as u8;
        }
        rom[0x134..0x13F].copy_from_slice(b"WISDOM TREE");
        let mut wt = Cartridge::from_bytes(rom.clone()).unwrap();
        assert_eq!(wt.mapper_name(), "Wisdom Tree");
        wt.write(0x0003, 0xFF); // the address picks the bank
        assert_eq!((wt.read(0x0010), wt.read(0x4010 - 0x4000)), (3, 3));

        rom[0x134..0x13F].fill(0);
        rom[2 * 0x8000 + 0x104..2 * 0x8000 + 0x108].copy_from_slice(&LOGO);
        let mut m161 = Cartridge::from_bytes(rom).unwrap();
        assert_eq!(m161.mapper_name(), "M161");
        m161.write(0x4000, 2);
        m161.write(0x4000, 5);
        assert_eq!(m161.read(0x0010), 2, "one switch, then locked");
    }

    #[test]
    fn huc1_ram_and_infrared() {
        let mut cart = banked(0xFF, 64, 0x03);
        cart.write(0x2000, 0x21);
        assert_eq!(bank_at_4000(&cart), 0x21);
        cart.write(0x4000, 1);
        cart.write(0xA000, 0x42); // RAM needs no enable
        cart.write(0x0000, 0x0E);
        assert_eq!(cart.read(0xA000), 0xC0, "IR: no light");
        cart.write(0x0000, 0x0A);
        assert_eq!(cart.read(0xA000), 0x42);
        assert_eq!(cart.battery_data().unwrap().len(), 0x8000);
    }

    #[test]
    fn saves_carry_clocks_eeprom_and_flash() {
        let huc3 = banked(0xFE, 4, 0x02);
        assert_eq!(huc3.battery_data().unwrap().len(), 0x2000 + 0x88, "RAM, then mGBA's clock block");
        let tama5 = banked(0xFD, 4, 0);
        assert_eq!(tama5.battery_data().unwrap().len(), 32 + 40);
        let mbc7 = banked(0x22, 4, 0);
        assert_eq!(mbc7.battery_data().unwrap(), vec![0xFF; 256], "the blank EEPROM");
        let mbc6 = banked(0x20, 4, 0x03);
        let save = mbc6.battery_data().unwrap();
        assert_eq!(save.len(), 0x8000 + mbc6::FLASH_SIZE, "RAM, then the flash");
        let mut other = banked(0x20, 4, 0x03);
        other.load_battery_data(&save).unwrap();
    }

    #[test]
    fn camera_shows_registers_or_ram() {
        let mut cart = banked(0xFC, 64, 0x04);
        cart.write(0x0000, 0x0A);
        cart.write(0xA000, 0x99);
        assert_eq!(cart.read(0xA000), 0x99);
        cart.write(0x4000, 0x10);
        assert_eq!(cart.read(0xA000), 0x00, "the capture register, idle");
        cart.write(0xA000, 0x01);
        cart.write(0x4000, 0x00);
        assert_eq!(cart.read(0xA000), 0x00, "RAM blocked while capturing");
        cart.tick(4 * 40_000);
        assert_eq!(cart.read(0xA000), 0x99, "capture over: RAM reads again");
        cart.write(0x4000, 0x10);
        assert_eq!(cart.read(0xA000) & 1, 0, "not busy");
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
