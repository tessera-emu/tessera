//! The cartridge: its ROM, Sega's bank switching for the ones over 4 MB,
//! and the memory it saves to, a RAM on a battery or a serial memory
//! ([`crate::i2c`]).
//!
//! Where a cartridge's memory and its ROM are at the same addresses, the
//! game says which it wants at `0xA130F1`: bit 0 for the memory, bit 1 to
//! keep it from being written. The registers after that one choose which
//! 512 KB of the ROM each of the seven places above the first shows.
//!
//! A few cartridges have more: *Virtua Racing*'s a processor
//! ([`crate::svp`]), Codemasters' two controller ports (the J-Cart), and
//! *Sonic & Knuckles* a place for another cartridge on top.
//!
//! A console with a Sega CD ([`crate::cd`]) and no cartridge is here too:
//! the drive's BIOS and its memory are where a cartridge would be. So is
//! the 32X ([`crate::s32x`]) a game for it plugs into, which moves the
//! cartridge to 0x880000 once the game turns it on.

use tessera_core::{Framebuffer, StateError, StateReader, StateWriter};

use crate::header::{Header, Ram, Width, is_32x};
use crate::cd::Cd;
use crate::boards::{Eeprom, answers_in_quarters, answers_of, eeprom_of, is_j_cart, is_play_tv, ram_of};
use crate::i2c::I2c;
use crate::io::Pad;
use crate::s32x::S32x;
use crate::svp::Svp;

/// The size of a place a bank goes in.
const BANK: usize = 0x8_0000;
/// The cartridge's part of the 68000's bus.
const SPACE: u32 = 0x40_0000;
/// The most memory a header is believed about: the whole of the 64 KB a
/// cartridge has decoded for one.
const MOST_RAM: usize = 0x1_0000;
/// An address no cartridge reaches: nothing but ROM.
const NOWHERE: u32 = u32::MAX;
/// Where a J-Cart's two ports are.
const J_PORTS: std::ops::Range<u32> = 0x38_8000..0x39_0000;
/// *Sonic & Knuckles*' product code, and how long it is.
const KNUCKLES: &str = "MK-1563";
const KNUCKLES_SIZE: usize = 0x20_0000;
/// How long the ROM is that *Sonic & Knuckles* puts over the end of
/// *Sonic the Hedgehog 2*.
pub const PATCH_SIZE: usize = 0x4_0000;

/// A cartridge's own RAM.
#[derive(Clone)]
struct Sram {
    /// The first and last address it answers at, the first an even one
    /// and the last an odd one.
    start: u32,
    end: u32,
    width: Width,
    battery: bool,
    /// A byte for each address, those the chip isn't on left at 0xFF: how
    /// other emulators' files have it.
    data: Vec<u8>,
}

impl Sram {
    fn new(ram: Ram) -> Option<Sram> {
        let (start, end) = (ram.start & !1, ram.end | 1);
        let len = (end.checked_sub(start)? as usize + 1).min(MOST_RAM);
        (0x20_0000..SPACE).contains(&start).then(|| Sram { start, end: start + len as u32 - 1, width: ram.width, battery: ram.battery, data: vec![0xFF; len] })
    }

    fn holds(&self, addr: u32) -> bool {
        (self.start..=self.end).contains(&addr)
    }

    /// Whether the chip is on this address's half of the bus.
    fn wired(&self, addr: u32) -> bool {
        match self.width {
            Width::Words => true,
            Width::Even => addr & 1 == 0,
            Width::Odd => addr & 1 != 0,
        }
    }

    fn write(&mut self, addr: u32, value: u8) {
        if self.wired(addr) {
            self.data[(addr - self.start) as usize] = value;
        }
    }
}

/// *Brian Lara Cricket* (June 1995) leaves its serial memory alone unless
/// this is in it, and never writes it there itself: the factory did. Two
/// words of settings, both nothing, then the mark.
const LARA: (&str, [u8; 8]) = ("T-120106", [0, 0, 0, 0, 0x31, 0x41, 0x59, 0x26]);

/// A serial memory and the lines it is on.
#[derive(Clone)]
struct Serial {
    lines: &'static Eeprom,
    /// Its lines' addresses are ROM but for the one word.
    tight: bool,
    chip: I2c,
}

impl Serial {
    /// A blank memory as the cartridge was sold.
    fn stock(&mut self) {
        let memory = self.chip.memory_mut();
        if self.lines.key == LARA.0 && memory.iter().all(|&b| b == 0xFF) {
            memory[..8].copy_from_slice(&LARA.1);
        }
    }

    /// Whether an address is in the 64 KB one of its lines is in.
    fn holds(&self, addr: u32, write: bool) -> bool {
        let near = |line: u32| if self.tight { addr & !1 == line } else { addr >> 16 == line >> 16 };
        if write { near(self.lines.write_data.0) || near(self.lines.clock.0) } else { near(self.lines.read_data.0) }
    }

    fn read(&self) -> u16 {
        u16::from(self.chip.data()) << self.lines.read_data.1
    }

    /// A write of the bits in `mask`.
    fn write(&mut self, addr: u32, value: u16, mask: u16) {
        let line = |(at, bit): (u32, u8), was: bool| if at >> 16 == addr >> 16 && mask >> bit & 1 != 0 { value >> bit & 1 != 0 } else { was };
        let clock = line(self.lines.clock, self.chip.clock());
        let data = line(self.lines.write_data, self.chip.sent());
        self.chip.set(clock, data);
    }
}

#[derive(Clone)]
pub struct Cart {
    /// The ROM, filled out to a power of two with ones.
    rom: Vec<u8>,
    /// How long it was.
    size: usize,
    /// Where in the ROM each 512 KB of the bus is.
    banks: [u32; 8],
    /// Over 4 MB: the registers that choose are there.
    banked: bool,
    sram: Option<Sram>,
    serial: Option<Serial>,
    /// The memory shares its addresses with ROM, so the game chooses.
    shared: bool,
    /// The game has asked for the memory, and for it to be left alone.
    ram_on: bool,
    ram_locked: bool,
    /// From here on an address may be something other than ROM.
    other_from: u32,
    /// The console's boot ROM, and whether it's in the cartridge's place.
    boot: Option<Vec<u8>>,
    booting: bool,
    /// Words of the ROM a cheat has changed: where, and what was there.
    patches: Vec<(usize, u16)>,
    svp: Option<Box<Svp>>,
    /// The Sega CD, with its BIOS as the ROM; or beside a cartridge, which
    /// its BIOS is then kept apart from ("Mode 1").
    cd: Option<Box<Cd>>,
    bios: Option<Vec<u8>>,
    /// The 32X a game for it is in, and from where on, while that is off,
    /// an address may be something other than ROM.
    s32x: Option<Box<S32x>>,
    home_from: u32,
    /// There is a processor here to keep in step: the SVP's, the Sega CD's
    /// or the 32X's.
    runs: bool,
    /// A J-Cart's two pads, and the select line they share.
    pub pads: Option<[Pad; 2]>,
    select: bool,
    /// Words an unlicensed cartridge answers with past the ROM's space:
    /// where, what, and whether it keeps what is written.
    answers: Vec<(u32, u16, bool)>,
    quarters: bool,
    play_tv: bool,
}

impl Cart {
    /// `rom` in the cartridge's own order.
    pub fn new(rom: &[u8]) -> Cart {
        let header = Header::parse(rom);
        let size = rom.len();
        let sha1: String = tessera_core::hash::sha1(rom).iter().map(|b| format!("{b:02x}")).collect();
        let product = header.as_ref().map_or("", Header::product);
        let svp = Svp::is_in(rom).then(|| Box::new(Svp::new()));
        let serial = eeprom_of(product, &sha1).map(|lines| {
            let mut serial = Serial { lines, tight: size > lines.read_data.0 as usize, chip: I2c::new(lines.size) };
            serial.stock();
            serial
        });
        // The header calls most serial memories RAM: the lists know better.
        let listed = ram_of(product, &sha1);
        let ram = match &serial {
            Some(_) => None,
            None => listed.unwrap_or_else(|| header.as_ref().and_then(|h| h.ram).or_else(|| locked_on_ram(rom))),
        };
        let sram = ram.and_then(Sram::new).filter(|_| svp.is_none());
        let pads = is_j_cart(product, &sha1).then(|| [Pad::default(); 2]);
        let lowest = |s: &Serial| [s.lines.read_data.0, s.lines.write_data.0, s.lines.clock.0].into_iter().min().unwrap_or(NOWHERE);
        let from = [sram.as_ref().map(|s| s.start), serial.as_ref().map(lowest), pads.map(|_| J_PORTS.start), svp.as_ref().map(|_| 0x30_0000)];
        let other_from = from.into_iter().flatten().min().unwrap_or(NOWHERE);
        // Where the list says the memory is, it always is.
        let shared = listed.is_none() && sram.as_ref().is_some_and(|s| (s.start as usize) < size);
        let mut filled = rom.to_vec();
        // Half a word at the end: one hack's own checksum wants it whole.
        filled.resize(size.next_multiple_of(2), 0);
        filled.resize(size.next_power_of_two().max(2), 0xFF);
        let mut cart = Cart {
            rom: filled,
            size,
            banks: [0; 8],
            banked: size > SPACE as usize,
            sram,
            serial,
            shared,
            ram_on: false,
            ram_locked: false,
            other_from,
            boot: None,
            booting: false,
            patches: Vec::new(),
            runs: svp.is_some() || is_32x(rom),
            s32x: is_32x(rom).then(|| Box::new(S32x::new(false))),
            home_from: other_from,
            cd: None,
            bios: None,
            svp,
            pads,
            select: true,
            quarters: answers_in_quarters(&sha1),
            play_tv: is_play_tv(&sha1),
            answers: answers_of(&sha1).iter().map(|&(at, word)| (at, word.unwrap_or(0), word.is_none())).collect(),
        };
        cart.power();
        cart
    }

    /// The power goes on: the first 4 MB in order, and the ROM where the
    /// memory shares its place.
    pub fn power(&mut self) {
        for (i, bank) in self.banks.iter_mut().enumerate() {
            *bank = (i * BANK) as u32;
        }
        self.ram_on = !self.shared;
        self.ram_locked = false;
        self.booting = self.boot.is_some();
        if let Some(serial) = &mut self.serial {
            serial.chip.power();
        }
        if let Some(svp) = &mut self.svp {
            **svp = Svp::new();
        }
        if let Some(cd) = &mut self.cd {
            cd.power();
        }
        if let Some(s32x) = &mut self.s32x {
            s32x.power();
        }
        self.place_32x();
        for answer in self.answers.iter_mut().filter(|a| a.2) {
            answer.1 = 0;
        }
    }

    /// No cartridge, and a Sega CD in the expansion port: its BIOS, of a
    /// power of two bytes, is what the console starts from. `rate` is the
    /// console's master clocks in a second.
    pub fn sega_cd(bios: &[u8], rate: u64) -> Cart {
        let mut cart = Cart::new(&[]);
        cart.rom = bios.to_vec();
        cart.rom.resize(bios.len().next_power_of_two().max(2), 0xFF);
        cart.size = bios.len();
        cart.other_from = 0;
        cart.cd = Some(Box::new(Cd::new(rate)));
        cart.runs = true;
        cart
    }

    pub fn has_cd(&self) -> bool {
        self.cd.is_some()
    }

    /// Whether the console starts from the Sega CD, with no cartridge in.
    pub fn is_sega_cd(&self) -> bool {
        self.cd.is_some() && self.bios.is_none()
    }

    /// Put a Sega CD in the expansion port beside this cartridge, which the
    /// console still starts from.
    pub fn attach_cd(&mut self, bios: &[u8], rate: u64) {
        self.cd = Some(Box::new(Cd::new(rate)));
        self.bios = Some(bios.to_vec());
        self.runs = true;
    }

    /// Take the Sega CD that is beside another cartridge.
    pub fn take_cd(&mut self, from: &mut Cart) {
        if from.bios.is_some() {
            (self.cd, self.bios, self.runs) = (from.cd.take(), from.bios.take(), true);
        }
    }

    /// The console's master clocks in a second are now these.
    pub fn set_rate(&mut self, rate: u64) {
        if let Some(cd) = &mut self.cd {
            cd.set_rate(rate);
        }
    }

    /// A word of the Sega CD beside a cartridge, which is in the upper half
    /// of the first 8 MB.
    pub fn beside(&mut self, addr: u32) -> Option<u16> {
        let (cd, bios) = (self.cd.as_mut()?, self.bios.as_ref()?);
        Some(cd.word(addr).unwrap_or_else(|| match addr as usize & (bios.len() - 1) & !1 {
            // The BIOS's own vector is the gate array's here too.
            0x70 => 0xFFFF,
            0x72 => cd.hint(),
            at => u16::from_be_bytes([bios[at], bios[at + 1]]),
        }))
    }

    /// The same for a DMA, which gets the shared memory a word late.
    pub fn beside_for_dma(&mut self, addr: u32) -> Option<u16> {
        self.beside(if Cd::hands_late(addr) { addr.wrapping_sub(2) & 0x3F_FFFF | SPACE } else { addr })
    }

    /// Put the Sega CD's memory cartridge in, or take it out. Whether
    /// there's a Sega CD for it.
    pub fn set_memory_cart(&mut self, there: bool) -> bool {
        match &mut self.cd {
            Some(cd) => {
                cd.set_memory_cart(there);
                true
            }
            None => false,
        }
    }

    /// The Sega CD's memory named `region`, or the 32X's.
    pub fn cd_memory(&self, region: &str) -> Option<&[u8]> {
        match &self.s32x {
            Some(s32x) => s32x.memory(region),
            None => self.cd.as_ref()?.memory(region),
        }
    }

    pub fn cd_memory_mut(&mut self, region: &str) -> Option<&mut [u8]> {
        match &mut self.s32x {
            Some(s32x) => s32x.memory_mut(region),
            None => self.cd.as_mut()?.memory_mut(region),
        }
    }

    /// The Sega CD's registers at `0xA12000`, the halves of the word in
    /// `mask`.
    pub fn write_cd(&mut self, addr: u32, value: u16, mask: u16) {
        if let Some(cd) = &mut self.cd {
            cd.write_register(addr, value, mask);
        }
    }

    /// Whether a DMA from this address gets each word one late.
    #[inline]
    pub fn hands_late(&self, addr: u32) -> bool {
        self.runs && (self.svp.is_some() || self.cd.is_some() && self.bios.is_none() && Cd::hands_late(addr))
    }

    /// A disc goes into the Sega CD's drive, or the one there comes out.
    /// The one that was there is handed back.
    pub fn insert_disc(&mut self, disc: Option<Box<dyn tessera_core::Disc>>) -> Option<Box<dyn tessera_core::Disc>> {
        self.cd.as_mut().and_then(|cd| cd.insert(disc))
    }

    /// The Sega CD's lid is opened, and the disc taken out.
    pub fn open_lid(&mut self) -> Option<Box<dyn tessera_core::Disc>> {
        self.cd.as_mut().and_then(|cd| cd.open_lid())
    }

    /// Add the disc's sound to these samples, or the 32X's up to this
    /// clock, which is filtered as the console's is.
    pub fn mix(&mut self, out: &mut [f32], filter: Option<f32>, clock: u64) {
        if let Some(cd) = &mut self.cd {
            cd.mix(out);
        }
        if let Some(s32x) = &mut self.s32x {
            s32x.mix(out, filter, clock, &self.rom);
        }
    }

    /// The Sega CD's second processor, in a line for a developer.
    pub fn drive(&self) -> Option<String> {
        self.cd.as_ref().map(|cd| cd.describe()).or_else(|| Some(self.s32x.as_ref()?.describe()))
    }

    /// Whether the cartridge has a place for another on top.
    pub fn is_knuckles(rom: &[u8]) -> bool {
        rom.len() == KNUCKLES_SIZE && Header::parse(rom).is_some_and(|h| h.product() == KNUCKLES)
    }

    /// The ROM the console sees with `top` in that place. `patch` is what
    /// it puts over the end of *Sonic the Hedgehog 2*.
    pub fn locked_on(knuckles: &[u8], top: &[u8], patch: Option<&[u8]>) -> Vec<u8> {
        let mut rom = [knuckles, top].concat();
        let second = Header::parse(top).is_some_and(|h| h.product() == "00001051");
        if let Some(patch) = patch.filter(|_| second) {
            rom.resize(0x30_0000, 0xFF);
            rom.extend(patch);
        }
        rom
    }

    /// The console's boot ROM, to be in the cartridge's place from the
    /// next power-on; `None` for a console without one.
    pub fn set_boot(&mut self, rom: Option<Vec<u8>>) {
        self.boot = rom.filter(|r| r.len().is_power_of_two() && r.len() >= 2);
        self.booting &= self.boot.is_some();
    }

    /// The boot ROM hands over to the cartridge, or takes its place back.
    pub fn show_cartridge(&mut self, shown: bool) {
        self.booting = !shown && self.boot.is_some();
    }

    /// Whether the console has a boot ROM.
    pub fn has_boot(&self) -> bool {
        self.boot.is_some()
    }

    #[inline]
    fn at(&self, addr: u32) -> usize {
        (self.banks[(addr >> 19 & 7) as usize] + (addr & (BANK as u32 - 1))) as usize & (self.rom.len() - 1)
    }

    #[inline]
    pub fn word(&mut self, addr: u32) -> u16 {
        if self.booting || addr >= self.other_from {
            return self.other_word(addr);
        }
        self.rom_word(addr)
    }

    #[inline]
    fn rom_word(&self, addr: u32) -> u16 {
        let at = self.at(addr) & !1;
        u16::from_be_bytes([self.rom[at], self.rom[at + 1]])
    }

    #[inline]
    pub fn byte(&mut self, addr: u32) -> u8 {
        let word = self.word(addr);
        (if addr & 1 == 0 { word >> 8 } else { word }) as u8
    }

    #[cold]
    fn other_word(&mut self, addr: u32) -> u16 {
        if let Some(s32x) = self.s32x.as_ref().filter(|s| s.on()) {
            return match addr {
                0..0x100 => s32x.vector(addr),
                _ if s32x.rom_to_vram() => self.slot_word(addr),
                _ => 0xFFFF,
            };
        }
        self.slot_word(addr)
    }

    /// The same of the cartridge itself, wherever the 32X has it.
    fn slot_word(&mut self, addr: u32) -> u16 {
        if let Some(cd) = self.cd.as_mut().filter(|_| self.bios.is_none()) {
            // The horizontal interrupt's vector is the gate array's, not
            // the BIOS's.
            return match (cd.word(addr), addr & 0x3F_FFFE) {
                (Some(word), _) => word,
                (None, 0x70) => 0xFFFF,
                (None, 0x72) => cd.hint(),
                (None, _) => self.rom_word(addr),
            };
        }
        if let Some(boot) = self.boot.as_ref().filter(|_| self.booting) {
            let at = addr as usize & (boot.len() - 1) & !1;
            return u16::from_be_bytes([boot[at], boot[at + 1]]);
        }
        if let Some(svp) = self.svp.as_ref().filter(|_| addr >= 0x30_0000) {
            return svp.read(addr);
        }
        if let Some([one, two]) = self.pads.as_ref().filter(|_| J_PORTS.contains(&addr)) {
            // The second pad's select line isn't there to be read.
            let select = if self.select { 0x40 } else { 0 };
            return u16::from(two.lines(self.select, 0)) << 8 | u16::from(one.lines(self.select, 0) | select);
        }
        if let Some(serial) = self.serial.as_ref().filter(|s| s.holds(addr, false)) {
            return serial.read();
        }
        if let Some(ram) = self.sram.as_ref().filter(|r| self.ram_on && r.holds(addr)) {
            let at = (addr & !1).wrapping_sub(ram.start) as usize;
            return u16::from_be_bytes([ram.data[at], ram.data[at + 1]]);
        }
        self.rom_word(addr)
    }

    pub fn write_byte(&mut self, addr: u32, value: u8) {
        if addr < self.other_from {
            return;
        }
        if let Some(s32x) = self.s32x.as_mut().filter(|s| s.on() && !s.rom_to_vram()) {
            return s32x.write_vector(addr, value);
        }
        self.write_slot(addr, value);
    }

    fn write_slot(&mut self, addr: u32, value: u8) {
        let half = if addr & 1 == 0 { 0xFF00 } else { 0xFF };
        if let Some(cd) = self.cd.as_mut().filter(|_| self.bios.is_none()) {
            cd.write_byte(addr, value);
        } else if let Some(svp) = &mut self.svp {
            svp.write(addr, u16::from_be_bytes([value; 2]), half);
        } else if self.pads.is_some() && J_PORTS.contains(&addr) {
            self.select = value & 1 != 0;
        } else if let Some(ram) = self.sram.as_mut().filter(|r| self.ram_on && !self.ram_locked && r.holds(addr)) {
            ram.write(addr, value);
        } else if let Some(serial) = self.serial.as_mut().filter(|s| s.holds(addr, true)) {
            serial.write(addr, u16::from_be_bytes([value; 2]), half);
        }
    }

    pub fn write_word(&mut self, addr: u32, value: u16) {
        if addr < self.other_from {
            return;
        }
        let away = self.s32x.as_ref().is_some_and(|s| s.on() && !s.rom_to_vram());
        if let Some(serial) = self.serial.as_mut().filter(|s| !away && s.holds(addr, true)) {
            // Both lines at once, not one and then the other.
            serial.write(addr, value, 0xFFFF);
        } else {
            self.write_byte(addr & !1, (value >> 8) as u8);
            self.write_byte(addr | 1, value as u8);
        }
    }

    /// The registers at `0xA130F1` to `0xA130FF`, on the odd bytes.
    pub fn write_register(&mut self, addr: u32, value: u8) {
        match addr & 0xFF {
            0xF1 if self.shared => {
                self.ram_on = value & 1 != 0;
                self.ram_locked = value & 2 != 0;
            }
            n @ 0xF3..=0xFF if self.banked && n & 1 != 0 => self.banks[(n as usize - 0xF1) / 2] = u32::from(value) * BANK as u32,
            _ => {}
        }
    }

    /// A read of the same registers, which is what moves the ROM of the
    /// Play TV consoles.
    pub fn read_register(&mut self, addr: u32) -> Option<u16> {
        if let Some(cd) = self.cd.as_mut().filter(|_| addr & 0xFF00 == 0x2000) {
            return Some(cd.register(addr));
        }
        if self.play_tv && addr & 0xFF80 == 0x3000 {
            for (i, bank) in self.banks.iter_mut().enumerate() {
                *bank = (i * BANK) as u32 + ((addr & 0x7E) << 15);
            }
            return Some(0);
        }
        self.answer(addr)
    }

    /// What the cartridge says past the ROM's space, if anything.
    pub fn answer(&mut self, addr: u32) -> Option<u16> {
        if self.s32x.is_some() && addr & 0xE0_0000 == 0x80_0000 {
            return self.read_moved(addr);
        }
        if addr & 0xC0_0000 == 0x40_0000 {
            if self.bios.is_some() {
                return self.beside(addr);
            }
            // With the Sega CD on, the slot is here, and a memory cartridge
            // may be in it.
            if let Some(cd) = &self.cd {
                return Some(cd.slot(addr));
            }
        }
        if self.quarters && addr >> 20 == 4 {
            return Some([0x5500, 0x0F00, 0xAA00, 0xF000][addr as usize >> 18 & 3]);
        }
        self.answers.iter().find(|a| a.0 == addr & !1).map(|a| a.1)
    }

    /// `low`: the write had the lower half of the bus, the odd byte.
    pub fn write_answer(&mut self, addr: u32, value: u16, low: bool) {
        if self.s32x.is_some() && addr & 0xE0_0000 == 0x80_0000 {
            return self.write_moved(addr, value, match (low, addr & 1) {
                (true, 0) => 0xFFFF,
                (true, _) => 0xFF,
                _ => 0xFF00,
            });
        }
        if let Some(cd) = self.cd.as_mut().filter(|_| addr & 0xC0_0000 == 0x40_0000) {
            if self.bios.is_some() {
                // The odd byte at an even address: a whole word.
                if low && addr & 1 == 0 {
                    cd.write_byte(addr, (value >> 8) as u8);
                    cd.write_byte(addr | 1, value as u8);
                } else {
                    cd.write_byte(addr, value as u8);
                }
            } else if low {
                cd.write_slot(addr, value as u8);
            }
            return;
        }
        if let Some(answer) = self.answers.iter_mut().find(|a| a.2 && a.0 == addr & !1) {
            answer.1 = value;
        }
    }

    // ----- the 32X ------------------------------------------------------------

    pub fn has_32x(&self) -> bool {
        self.s32x.is_some()
    }

    pub fn s32x_mut(&mut self) -> Option<&mut S32x> {
        self.s32x.as_deref_mut()
    }

    /// The 32X puts its picture together with the console's.
    pub fn show_32x(&mut self, console: &Framebuffer, clock: u64, next: u64) {
        if let Some(s32x) = &mut self.s32x {
            s32x.frame(console, clock, next, &self.rom);
        }
    }

    /// What the 32X shows.
    pub fn picture(&self) -> Option<&Framebuffer> {
        self.s32x.as_ref().map(|s| s.picture())
    }

    /// Whether the 32X is on says where the cartridge is.
    fn place_32x(&mut self) {
        self.other_from = if self.s32x.as_ref().is_some_and(|s| s.on()) { 0 } else { self.home_from };
    }

    /// The reset button.
    pub fn press_reset(&mut self) {
        if let Some(s32x) = &mut self.s32x {
            s32x.reset();
        }
        self.place_32x();
    }

    /// Its registers from 0xA15100 to 0xA153FF, and the four bytes that say
    /// there is one.
    pub fn read_32x(&mut self, addr: u32) -> Option<u16> {
        let s32x = self.s32x.as_mut()?;
        match addr & 0xFFFE {
            0x30EC => Some(u16::from_be_bytes(*b"MA")),
            0x30EE => Some(u16::from_be_bytes(*b"RS")),
            0x5100..=0x53FE => s32x.read(addr, &self.rom),
            _ => None,
        }
    }

    pub fn write_32x(&mut self, addr: u32, value: u16, mask: u16) {
        if let Some(s32x) = &mut self.s32x {
            s32x.write(addr, value, mask, &self.rom);
        }
        self.place_32x();
    }

    /// What is from 0x800000 to 0x9FFFFF while the 32X is on: its frame
    /// memory, and the cartridge.
    fn read_moved(&mut self, addr: u32) -> Option<u16> {
        let s32x = self.s32x.as_mut().filter(|s| s.on())?;
        if let Some(at) = s32x.in_cartridge(addr) {
            return Some(self.slot_word(at));
        }
        (0x84_0000..0x88_0000).contains(&addr).then(|| s32x.read_frame(addr, &self.rom))
    }

    fn write_moved(&mut self, addr: u32, value: u16, mask: u16) {
        let Some(s32x) = self.s32x.as_mut().filter(|s| s.on()) else { return };
        if (0x84_0000..0x88_0000).contains(&addr) {
            return s32x.write_frame(addr, value, mask, &self.rom);
        }
        let Some(at) = s32x.in_cartridge(addr) else { return };
        if at < self.home_from {
            return;
        }
        if let Some(serial) = self.serial.as_mut().filter(|s| s.holds(at, true)) {
            return serial.write(at, value, mask);
        }
        if mask & 0xFF00 != 0 {
            self.write_slot(at & !1, (value >> 8) as u8);
        }
        if mask & 0xFF != 0 {
            self.write_slot(at | 1, value as u8);
        }
    }

    // ----- the processor some have ---------------------------------------------

    /// Run it up to the master clock.
    #[inline]
    pub fn run_to(&mut self, clock: u64) {
        if self.runs {
            self.run_chip(clock);
        }
    }

    /// Kept out of the way of every bus cycle of a game that has neither.
    #[inline(never)]
    fn run_chip(&mut self, clock: u64) {
        if let Some(svp) = &mut self.svp {
            svp.run_to(clock, &self.rom);
        } else if let Some(cd) = &mut self.cd {
            cd.run_to(clock);
        } else if let Some(s32x) = &mut self.s32x {
            s32x.run_to(clock, &self.rom);
        }
    }

    pub fn read_svp(&mut self, addr: u32) -> Option<u16> {
        self.svp.as_mut().map(|s| s.read_register(addr))
    }

    pub fn write_svp(&mut self, addr: u32, value: u16) {
        if let Some(svp) = &mut self.svp {
            svp.write_register(addr, value);
        }
    }

    // ----- cheats -------------------------------------------------------------

    /// Put these words in the ROM in place of the ones before.
    pub fn set_patches(&mut self, words: &[(u32, u16)]) {
        for (at, was) in std::mem::take(&mut self.patches).into_iter().rev() {
            self.rom[at..at + 2].copy_from_slice(&was.to_be_bytes());
        }
        for &(addr, value) in words {
            let at = addr as usize & (self.rom.len() - 1) & !1;
            self.patches.push((at, u16::from_be_bytes([self.rom[at], self.rom[at + 1]])));
            self.rom[at..at + 2].copy_from_slice(&value.to_be_bytes());
        }
    }

    // ----- saves --------------------------------------------------------------

    pub fn battery_save(&self) -> Option<Vec<u8>> {
        if let Some(cd) = self.cd.as_ref().filter(|_| self.bios.is_none()) {
            return Some(cd.saved());
        }
        match (&self.serial, &self.sram) {
            (Some(serial), _) => Some(serial.chip.memory().to_vec()),
            (_, Some(ram)) => ram.battery.then(|| ram.data.clone()),
            _ => None,
        }
    }

    /// A save from here or from another emulator, some of which leave off
    /// the end of a file when nothing was written there.
    pub fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        // The drive's memory, as it is: a file of another length isn't one.
        if let Some(cd) = self.cd.as_mut().filter(|_| self.bios.is_none()) {
            return cd.load_saved(data);
        }
        let to = match (&mut self.serial, &mut self.sram) {
            (Some(serial), _) => serial.chip.memory_mut(),
            (_, Some(ram)) if ram.battery => &mut ram.data,
            _ => return Err("this game has no battery-backed save".into()),
        };
        if data.is_empty() {
            return Err("the save file is empty".into());
        }
        let len = data.len().min(to.len());
        to.fill(0xFF);
        to[..len].copy_from_slice(&data[..len]);
        if let Some(serial) = &mut self.serial {
            serial.stock();
        }
        // A file with only the wired bytes (BlastEm's): the other half
        // of one with all of them is the same byte throughout.
        if let Some(ram) = self.sram.as_mut().filter(|r| self.serial.is_none() && r.width != Width::Words && data.len() * 2 == r.data.len()) {
            let idle = usize::from(ram.width == Width::Even);
            if data[idle..].iter().step_by(2).any(|&b| b != data[idle]) {
                ram.data.fill(0xFF);
                for (pair, &byte) in ram.data.as_chunks_mut::<2>().0.iter_mut().zip(data) {
                    pair[1 - idle] = byte;
                }
            }
        }
        // What isn't wired stays at 0xFF, whatever another emulator put
        // there, so a save doesn't look changed.
        if let Some(ram) = self.sram.as_mut().filter(|_| self.serial.is_none()) {
            for at in 0..ram.data.len() {
                if !ram.wired(at as u32) {
                    ram.data[at] = 0xFF;
                }
            }
        }
        Ok(())
    }

    /// What the cartridge is, in a line for a developer.
    pub fn describe(&self) -> String {
        let more = [(self.svp.is_some(), ", an SVP"), (self.pads.is_some(), ", two controller ports"), (self.bios.is_some(), ", a Sega CD beside it")].into_iter().filter(|m| m.0).map(|m| m.1).collect::<String>();
        let memory = match (&self.serial, &self.sram) {
            (Some(s), _) => format!(", serial memory of {} bytes ({})", s.lines.size, s.lines.name),
            (_, Some(r)) => format!(", RAM at {:06X} to {:06X}{}", r.start, r.end, if r.battery { " on a battery" } else { "" }),
            _ => String::new(),
        };
        format!("{} KB{}{more}{memory}{}", self.size / 1024, if self.banked { ", in banks" } else { "" }, if self.shared { ", in the ROM's place when asked for" } else { "" })
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for bank in self.banks {
            w.u32(bank);
        }
        w.bool(self.ram_on);
        w.bool(self.ram_locked);
        w.bool(self.booting);
        if let Some(ram) = &self.sram {
            w.bytes(&ram.data);
        }
        if let Some(serial) = &self.serial {
            serial.chip.save_state(w);
        }
        w.bool(self.select);
        for answer in &self.answers {
            w.u16(answer.1);
        }
        if let Some(svp) = &self.svp {
            svp.save_state(w);
        }
        if let Some(cd) = &self.cd {
            cd.save_state(w);
        }
        if let Some(s32x) = &self.s32x {
            s32x.save_state(w);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for bank in &mut self.banks {
            *bank = r.u32()? & 0x0FFF_0000;
        }
        self.ram_on = r.bool()?;
        self.ram_locked = r.bool()?;
        self.booting = r.bool()? && self.boot.is_some();
        if let Some(ram) = &mut self.sram {
            r.bytes_into(&mut ram.data)?;
        }
        if let Some(serial) = &mut self.serial {
            serial.chip.load_state(r)?;
        }
        self.select = r.bool()?;
        for answer in &mut self.answers {
            answer.1 = r.u16()?;
        }
        if let Some(svp) = &mut self.svp {
            svp.load_state(r)?;
        }
        if let Some(cd) = &mut self.cd {
            cd.load_state(r)?;
        }
        if let Some(s32x) = &mut self.s32x {
            s32x.load_state(r)?;
        }
        self.place_32x();
        Ok(())
    }
}

/// *Sonic & Knuckles* with *Sonic the Hedgehog 3* on top, in one file: the
/// header is the first game's, which has no memory, and the memory is the
/// other's, whose own header is 2 MB on.
fn locked_on_ram(rom: &[u8]) -> Option<Ram> {
    let below = rom.get(KNUCKLES_SIZE..).filter(|r| r.len() > 0x200)?;
    let first = Header::parse(rom)?;
    if first.product() != KNUCKLES {
        return None;
    }
    Header::parse(below)?.ram
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ROM of `size` whose every 512 KB starts with its number, and a
    /// header with these bytes for its memory.
    fn rom(size: usize, ram: &[u8]) -> Vec<u8> {
        let mut rom = vec![0; size];
        for (i, bank) in rom.chunks_mut(BANK).enumerate() {
            bank[1] = i as u8;
        }
        rom[0x100..0x110].copy_from_slice(b"SEGA GENESIS    ");
        rom[0x180..0x18E].copy_from_slice(b"GM 00000000-00");
        rom[0x1B0..0x1B0 + ram.len()].copy_from_slice(ram);
        rom
    }

    const ODD: &[u8] = b"RA\xF8\x20\x00\x20\x00\x01\x00\x20\x3F\xFF";

    #[test]
    fn a_large_cartridge_shows_the_banks_it_is_told_to() {
        let mut cart = Cart::new(&rom(5 << 20, b""));
        assert_eq!(cart.word(0x38_0000), 7);
        cart.write_register(0xA1_30FF, 9);
        cart.write_register(0xA1_30F3, 8);
        assert_eq!((cart.word(0x38_0000), cart.word(0x08_0000), cart.word(0)), (9, 8, 0));
        // A smaller one has nothing there to tell.
        let mut small = Cart::new(&rom(1 << 20, b""));
        small.write_register(0xA1_30F3, 0);
        assert_eq!(small.word(0x08_0000), 1);
    }

    #[test]
    fn a_play_tv_moves_its_rom_by_a_read() {
        let mut cart = Cart::new(&rom(4 << 20, b""));
        assert_eq!(cart.read_register(0xA1_3010), None);
        cart.play_tv = true;
        assert_eq!(cart.read_register(0xA1_3010), Some(0));
        assert_eq!((cart.word(0), cart.word(0x38_0000)), (1, 0));
        // And a state keeps where, though not on 512 KB.
        cart.read_register(0xA1_3002);
        let mut w = StateWriter::new();
        cart.save_state(&mut w);
        let kept = cart.banks;
        cart.power();
        cart.load_state(&mut StateReader::new(&w.into_bytes())).unwrap();
        assert_eq!((cart.banks, cart.banks[1]), (kept, 0x9_0000));
    }

    #[test]
    fn memory_on_half_the_bus_is_kept_as_other_emulators_do() {
        let mut cart = Cart::new(&rom(1 << 20, ODD));
        cart.write_word(0x20_0000, 0x1234);
        cart.write_byte(0x20_0002, 0x56);
        cart.write_byte(0x20_0003, 0x78);
        assert_eq!((cart.word(0x20_0000), cart.byte(0x20_0003)), (0xFF34, 0x78));
        let save = cart.battery_save().unwrap();
        assert_eq!((save.len(), &save[..4]), (0x4000, &[0xFF, 0x34, 0xFF, 0x78][..]));
        // Zeros in the unused half, and a file cut short, come in the same.
        let mut again = Cart::new(&rom(1 << 20, ODD));
        again.load_battery_save(&[0, 0x34, 0, 0x78]).unwrap();
        assert_eq!(again.battery_save().unwrap(), save);
        // As does one with the wired bytes alone.
        let mut packed = vec![0xFF; 0x2000];
        packed[..3].copy_from_slice(&[0x34, 0x78, 0x9A]);
        again.load_battery_save(&packed).unwrap();
        assert_eq!(again.battery_save().unwrap()[..6], [0xFF, 0x34, 0xFF, 0x78, 0xFF, 0x9A]);
        // But not one that is only cut short to that length.
        again.load_battery_save(&save[..0x2000]).unwrap();
        assert_eq!(again.battery_save().unwrap(), save);
        assert!(Cart::new(&rom(1 << 20, b"")).load_battery_save(&[1]).is_err());
    }

    #[test]
    fn memory_in_the_roms_place_shows_when_asked_for() {
        let mut cart = Cart::new(&rom(4 << 20, ODD));
        assert_eq!(cart.word(0x20_0000), 4);
        cart.write_byte(0x20_0001, 0x99);
        cart.write_register(0xA1_30F1, 1);
        assert_eq!(cart.word(0x20_0000), 0xFFFF, "a write while it wasn't there did nothing");
        cart.write_byte(0x20_0001, 0x99);
        cart.write_register(0xA1_30F1, 3);
        cart.write_byte(0x20_0001, 0x11);
        assert_eq!(cart.byte(0x20_0001), 0x99);
        // Past the memory it is still ROM.
        assert_eq!(cart.word(0x28_0000), 5);
        cart.write_register(0xA1_30F1, 0);
        assert_eq!(cart.word(0x20_0000), 4);
    }

    #[test]
    fn brian_lara_comes_with_the_factorys_mark() {
        let mut data = rom(0x10_0000, b"");
        data[0x180..0x18E].copy_from_slice(b"GM T-120106-50");
        let mut cart = Cart::new(&data);
        assert_eq!(cart.battery_save().unwrap()[..9], [0, 0, 0, 0, 0x31, 0x41, 0x59, 0x26, 0xFF]);
        // A blank save from before this gets it, and any other is left alone.
        cart.load_battery_save(&[0xFF; 1024]).unwrap();
        assert_eq!(cart.battery_save().unwrap()[4], 0x31);
        cart.load_battery_save(&[7; 1024]).unwrap();
        assert_eq!(cart.battery_save().unwrap(), vec![7; 1024]);
    }

    #[test]
    fn a_header_that_makes_no_sense_gives_no_memory() {
        for ram in [&b"RA\xF8\x20\x00\x00\x00\x00\x00\x00\xFF\xFF"[..], b"RA\xF8\x20\x00\xFF\x00\x00\x00\xFF\xFF\xFF"] {
            assert!(Cart::new(&rom(1 << 20, ram)).battery_save().is_none());
        }
    }

    #[test]
    fn a_cheat_changes_the_rom_until_it_is_taken_out() {
        let mut cart = Cart::new(&rom(1 << 20, b""));
        cart.set_patches(&[(0x08_0000, 0xABCD), (0x08_0000, 0x1111)]);
        assert_eq!(cart.word(0x08_0000), 0x1111);
        cart.set_patches(&[]);
        assert_eq!(cart.word(0x08_0000), 1);
    }

    #[test]
    fn the_boot_rom_stands_in_until_it_hands_over() {
        let mut cart = Cart::new(&rom(1 << 20, b""));
        cart.set_boot(Some(vec![0x77; 0x800]));
        assert_eq!(cart.word(0x08_0000), 1, "not before the power goes on again");
        cart.power();
        assert_eq!(cart.word(0x08_0000), 0x7777);
        cart.show_cartridge(true);
        assert_eq!(cart.word(0x08_0000), 1);
    }
}
