//! The Neo Geo CD's board: the cartridge one's processors and chips, with
//! memory where the cartridge was, which the 68000 fills from the disc.
//!
//! What's where is from Geolith by Rupert Carmichael and Romain Tisserand
//! and MAME's driver (both BSD-3-Clause), and from NeoCD by Fabrice Martinez
//! (LGPL-3.0-or-later), who looked at much of it on a real one.

use tessera_core::disc::Disc;
use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::{m68k, z80};

use super::bios::{Bios, Kind};
use super::drive::Drive;
use crate::board::{CART_VECTORS, FIRST_PALETTE, M68K, SHADOW, WATCHDOG, Z80, put, word};
use crate::controls::{self, Held, Pressed};
use crate::guard::TextBanks;
use crate::video::{self, Tiles, Video, Wiring};
use crate::ym2610::{Samples, Ym2610};

const PROGRAM: usize = 0x20_0000;
const SPRITES: usize = 0x40_0000;
const PCM: usize = 0x10_0000;
const TEXT: usize = 0x2_0000;

// Which memory is reached at $E00000, by its number there.
const TO_SPRITES: u8 = 0;
const TO_PCM: u8 = 1;
const TO_Z80: u8 = 4;
const TO_TEXT: u8 = 5;

// The disc's two interrupts, by the bit that puts each out.
const DECODED: u8 = 0x20;
const TALKS: u8 = 0x10;

// Where a register of the chip that moves memory is in `mover`.
const FROM_OR_TO: usize = 2;
const TO: usize = 4;
const VALUE: usize = 6;
const COUNT: usize = 8;
const MODE: usize = 15;

/// How long a player holds a region's console: `$FF011C`'s bits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Region {
    Japan = 0xF,
    America = 0xE,
    Europe = 0xD,
}

/// Where the Universe BIOS keeps its "System", 2 for a CDZ.
const UNIVERSE_SYSTEM: usize = 0x10_FE32;

pub struct Wires {
    pub clock: u64,
    z80_clock: u64,
    pub bios: Bios,
    pub region: Region,
    shrink: Vec<u8>,
    pub program: Vec<u8>,
    /// The sprites' tiles as [`Tiles`] has them.
    sprites: Vec<u8>,
    pub pcm: Vec<u8>,
    pub text: Vec<u8>,
    pub sound_ram: Box<[u8; 0x1_0000]>,
    /// The 8 KB for saves.
    pub backup: Box<[u8; 0x2000]>,
    pub video: Video,
    pub ym: Ym2610,
    pub drive: Drive,
    latch: u8,
    pub pressed: Pressed,
    select: u8,
    told: u8,
    unread: bool,
    answer: u8,
    nmi_on: bool,
    nmi_due: bool,

    /// When the watchdog was last seen to, if it's on.
    seen_to: Option<u64>,
    /// When the next sector comes past.
    sector_at: u64,
    /// The disc's interrupts asked for, and which of all are let through.
    asking: u8,
    masks: [u16; 2],
    talks: bool,
    /// The memory at $E00000, whose turn it is to have each (1 for the
    /// 68000), and the part of the two large ones.
    window: u8,
    taken: u8,
    banks: [u8; 2],
    mover: [u16; 16],
    /// Sprites off, text off, the picture on.
    sprites_off: bool,
    text_off: bool,
    lit: bool,
    z80_on: bool,
    /// A sector was decoded, since this was cleared.
    pub loads: bool,
}

pub struct Board {
    pub wires: Wires,
    pub z80: z80::Cpu,
}

/// Which lines are left of a strip that's shrunk, by how much: the `000-lo.lo`
/// chip. Each size has the lines of the one before and another, taken in the
/// same order among the 16 tiles and in each.
pub fn shrink_table() -> Vec<u8> {
    const ORDER: [usize; 16] = [8, 0, 12, 4, 10, 2, 14, 6, 9, 1, 13, 5, 11, 3, 15, 7];
    let mut left = [false; 256];
    let mut table = vec![0xFF; 0x1_0000];
    for (size, lines) in table.as_chunks_mut::<256>().0.iter_mut().enumerate() {
        left[ORDER[size % 16] << 4 | ORDER[size / 16]] = true;
        let of_it = (0..=255u8).filter(|line| left[usize::from(*line)]);
        lines
            .iter_mut()
            .zip(of_it)
            .for_each(|(to, line)| *to = line);
    }
    table
}

/// Every fourth bit, side by side: what [`video::spread`] does, undone.
fn gather(dots: u32) -> u8 {
    (0..8).fold(0, |byte, dot| byte | (dots >> (dot * 4) & 1) << dot) as u8
}

/// Where the eight dots a sprite's word belongs to are in [`Tiles`]'s order,
/// and by how much to shift its half of their bits.
fn dots_of(at: usize) -> (usize, u32) {
    let right = at & 0x40 == 0;
    let to = at & !0x7F | (at >> 2 & 0xF) * 8 | usize::from(right) * 4;
    (to, at as u32 & 2)
}

impl Wires {
    fn on(&self, line: u8) -> bool {
        self.latch & line != 0
    }

    fn has(&self, memory: u8) -> bool {
        self.taken >> memory & 1 == 0
    }

    fn run_video(&mut self) {
        let wiring = Wiring {
            tiles: if self.text_off || !self.has(TO_TEXT) {
                &[]
            } else {
                &self.text
            },
            text_banks: TextBanks::None,
            sprites: Tiles(if self.sprites_off || !self.has(TO_SPRITES) {
                &[]
            } else {
                &self.sprites
            }),
            shrink: &self.shrink,
            shadow: self.on(SHADOW),
            second_palette: !self.on(FIRST_PALETTE),
            dark: !self.lit,
        };
        self.video.run_to(self.clock, &wiring);
    }

    fn color(&self, addr: u32) -> usize {
        usize::from(!self.on(FIRST_PALETTE)) * 0x1000 + (addr as usize >> 1 & 0xFFF)
    }

    fn read(&mut self, addr: u32) -> u16 {
        let at = addr as usize & (PROGRAM - 2);
        match addr >> 20 & 0xF {
            0 if addr < 0x80 && !self.on(CART_VECTORS) => word(&self.bios.data, at),
            0 | 1 => word(&self.program, at),
            3 => {
                let both = |high: u8| u16::from_be_bytes([high, 0xFF]);
                let (pads, starts) =
                    controls::lines(Held::Pads, true, &self.pressed, self.select, [0; 2]);
                match addr >> 17 & 7 {
                    0 => both(pads[0]),
                    1 => both(self.answer),
                    2 => both(pads[1]),
                    4 => both(starts & 0xF),
                    6 => self.video.read(addr),
                    _ => 0xFFFF,
                }
            }
            4 => self.video.colors[self.color(addr)],
            8 => 0xFF00 | u16::from(self.backup[addr as usize >> 1 & 0x1FFF]),
            0xC => word(&self.bios.data, addr as usize & 0x7_FFFE),
            0xE => self.read_window(addr),
            0xF if addr & 0xF_FE00 == 0xF_0000 => self.read_register(addr & 0x1FE),
            _ => 0xFFFF,
        }
    }

    /// The memory reached at $E00000 that has a byte to a word.
    fn bytes_of_window(&mut self, addr: u32) -> Option<&mut u8> {
        let at = addr as usize >> 1 & 0x7_FFFF;
        match self.window {
            TO_PCM => Some(&mut self.pcm[at | usize::from(self.banks[1] & 1) << 19]),
            TO_Z80 => Some(&mut self.sound_ram[at & 0xFFFF]),
            TO_TEXT => Some(&mut self.text[at & (TEXT - 1)]),
            _ => None,
        }
    }

    fn in_sprites(&self, addr: u32) -> usize {
        addr as usize & 0xF_FFFE | usize::from(self.banks[0] & 3) << 20
    }

    fn eight(&mut self, at: usize) -> &mut [u8; 4] {
        self.sprites[at..].first_chunk_mut().expect("within it")
    }

    fn read_window(&mut self, addr: u32) -> u16 {
        if self.window > 7 || self.has(self.window) {
            return 0xFFFF;
        }
        if self.window == TO_SPRITES {
            let (at, shift) = dots_of(self.in_sprites(addr));
            let dots = u32::from_le_bytes(*self.eight(at)) >> shift;
            return u16::from_be_bytes([gather(dots >> 1), gather(dots)]);
        }
        self.bytes_of_window(addr)
            .map_or(0xFFFF, |byte| 0xFF00 | u16::from(*byte))
    }

    fn write_window(&mut self, addr: u32, value: u16, half: u16) {
        if self.window > 7 || self.has(self.window) {
            return;
        }
        if self.window == TO_SPRITES {
            let (at, shift) = dots_of(self.in_sprites(addr));
            let planes = |word: u16| {
                let [high, low] = word.to_be_bytes();
                (video::spread(low) | video::spread(high) << 1) << shift
            };
            let dots = self.eight(at);
            let kept = u32::from_le_bytes(*dots) & !planes(half);
            *dots = (kept | planes(value & half)).to_le_bytes();
        } else if half & 0xFF != 0
            && let Some(byte) = self.bytes_of_window(addr)
        {
            *byte = value as u8;
        }
    }

    fn write(&mut self, addr: u32, value: u16, half: u16) {
        let (high, low) = (half & 0xFF00 != 0, half & 0xFF != 0);
        match addr >> 20 & 0xF {
            // The BIOS's vectors can't be written, nor what they cover.
            0 if addr < 0x80 && !self.on(CART_VECTORS) => {}
            0 | 1 => put(
                &mut self.program,
                addr as usize & (PROGRAM - 2),
                value,
                half,
            ),
            3 => match addr >> 17 & 7 {
                0 if low => self.seen_to = self.seen_to.map(|_| self.clock),
                1 if high => {
                    self.told = (value >> 8) as u8;
                    self.nmi_due |= self.nmi_on && !self.unread;
                    self.unread = true;
                }
                4 if low => self.select = value as u8 & 0x3F,
                5 if low => {
                    let line = 1 << (addr >> 1 & 7);
                    self.latch = if addr & 0x10 != 0 {
                        self.latch | line
                    } else {
                        self.latch & !line
                    };
                }
                6 if high => self.video.write(addr, value, self.clock),
                _ => {}
            },
            4 => {
                let at = self.color(addr);
                self.video.set_color(at, value, half);
            }
            8 if low => self.backup[addr as usize >> 1 & 0x1FFF] = value as u8,
            0xE => self.write_window(addr, value, half),
            0xF if addr & 0xF_FE00 == 0xF_0000 => self.write_register(addr & 0x1FE, value, half),
            _ => {}
        }
    }

    fn read_register(&mut self, at: u32) -> u16 {
        match at {
            4 => self.masks[1],
            0x102 => self.drive.read().into(),
            0x160 => self.drive.tell().into(),
            0x11C => {
                // And that the lid is down, which each says its own way.
                // The Universe BIOS can be for either, and finds no disc if
                // its "System" isn't the console it's in: be the one it has.
                let cdz = match self.bios.universe {
                    true => self.program[UNIVERSE_SYSTEM] == 2,
                    false => self.bios.kind == Kind::Cdz,
                };
                let lid = if cdz { 0 } else { 0x10 };
                (self.region as u16 | lid) << 8
            }
            0x188 | 0x18A => self.drive.level(usize::from(at == 0x18A)),
            _ => 0,
        }
    }

    fn write_register(&mut self, at: u32, value: u16, half: u16) {
        // The memory that's asked for or given back, as `window` has them.
        let asked = |at: u32| [TO_SPRITES, TO_PCM, 2, TO_Z80, TO_TEXT][(at & 0xF) as usize / 2];
        let set = |to: &mut u16| *to = *to & !half | value & half;
        match at {
            0 => self.drive.stop(),
            2 | 4 => set(&mut self.masks[at as usize / 2 - 1]),
            0x64..=0x7E => set(&mut self.mover[(at as usize - 0x60) / 2]),
            // The rest are a byte, on the lower half.
            _ if half & 0xFF == 0 => {}
            0xE => self.asking &= !(value as u8),
            0x60 if value as u8 == 0 => self.mover = [0; 16],
            0x100 => self.drive.choose(value as u8),
            0x102 => self.drive.write(value as u8),
            0x104 => self.window = value as u8,
            0x110 => self.sprites_off = value as u8 != 0,
            0x114 => self.text_off = value as u8 != 0,
            0x118 => self.lit = value as u8 != 0,
            0x120..=0x128 => self.taken |= 1 << asked(at),
            0x140..=0x148 => self.taken &= !(1 << asked(at)),
            0x162 => self.drive.hear(value as u8),
            0x164 => self.drive.clock(value as u8),
            0x16E => self.seen_to = (value as u8 == 0).then_some(self.clock),
            0x180 => {
                self.talks = value as u8 != 0;
                self.drive.start_talk();
            }
            0x182 => {
                self.z80_on = value as u8 != 0;
                if !self.z80_on {
                    self.ym.reset();
                }
            }
            0x1A0 | 0x1A2 => self.banks[usize::from(at == 0x1A2)] = value as u8,
            _ => {}
        }
    }

    /// The chip that moves memory does what it was set up for: how many bus
    /// cycles that took. It has a program, which isn't understood; the BIOSes
    /// use these few, known by their first word.
    fn move_memory(&mut self) -> u32 {
        let long = |at: usize| u32::from(self.mover[at]) << 16 | u32::from(self.mover[at + 1]);
        let (from, to, count) = (long(FROM_OR_TO), long(TO), long(COUNT));
        // Nothing is larger than the program's memory.
        let count = count.min(PROGRAM as u32);
        // It reaches what the vectors cover.
        let latch = self.latch;
        self.latch |= CART_VECTORS;
        // To copy, the first address is where from.
        let mode = self.mover[MODE];
        let wide = matches!(mode, 0xFE3D | 0xFE6D);
        let copies = wide || matches!(mode, 0xE2DD | 0xF2DD);
        let mut at = if copies { to } else { from };
        let mut done = 0;
        let mut next = |wires: &mut Wires, value: u16| {
            wires.write(at & 0xFF_FFFE, value, 0xFFFF);
            at = at.wrapping_add(2);
            done += 1;
        };
        match mode {
            // Out of the decoder, as it is and a byte to a word.
            0xFFC5 | 0xFF89 | 0xFC2D => {
                if count > 0x400 {
                    // A CDZ's BIOS can ask for much more than the sector, and
                    // means to go on after one (Art of Fighting).
                    self.program[0x10_FEFC..0x10_FF00].copy_from_slice(&[0, 0, 8, 0]);
                }
                for value in self.drive.take(count.min(0x400) as usize) {
                    if mode == 0xFC2D {
                        next(self, value >> 8);
                    }
                    next(self, value);
                }
            }
            // Copies, of which one puts a byte to a word.
            _ if copies => {
                let source = |i: u32| from.wrapping_add(i * 2) & 0xFF_FFFE;
                // Double Dragon empties the vectors while it still needs them.
                let empties = wide
                    && to & 0xFF_FFFF < 0x80
                    && (0..count.min(0x40)).all(|i| self.read(source(i)) == 0);
                for i in 0..if empties { 0 } else { count } {
                    let value = self.read(source(i));
                    if !wide {
                        next(self, value.swap_bytes());
                    }
                    next(self, value);
                }
            }
            // Fills: with a value, or for the memory test, with addresses.
            0xFFCD | 0xFFDD => {
                let value = self.mover[VALUE];
                (0..count).for_each(|_| next(self, value));
            }
            0xFEF5 => {
                for i in 0..count {
                    let value = from.wrapping_add(i * 4);
                    next(self, (value >> 16) as u16);
                    next(self, value as u16);
                }
            }
            0xCFFD => {
                for i in 0..count {
                    let value = from.wrapping_add(i * 8);
                    (0..4).for_each(|byte| next(self, (value >> (24 - byte * 8)) as u16));
                }
            }
            _ => {}
        }
        self.latch = self.latch & !CART_VECTORS | latch & CART_VECTORS;
        done
    }

    /// The sound up to here, with the disc's music in it.
    fn run_sound(&mut self, clock: u64) {
        let from = self.ym.out.len();
        self.ym.run_to(clock, Samples(&self.pcm, &self.pcm));
        for out in self.ym.out[from..].as_chunks_mut::<2>().0 {
            let music = self.drive.sound();
            out.iter_mut().zip(music).for_each(|(o, m)| *o += m);
        }
    }

    /// A sector goes by.
    fn sector(&mut self) {
        // Most consoles read twice as fast as they play: the first two don't.
        let speed = if self.bios.kind == Kind::Cdz { 2 } else { 1 };
        self.sector_at += self.drive.period(speed);
        self.loads |= self.drive.reads_data();
        if self.drive.sector() && self.masks[0] & 0x500 == 0x500 {
            self.asking |= DECODED;
        }
        if self.talks && self.masks[0] & 0x50 == 0x50 {
            self.asking |= TALKS;
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u64(self.clock);
        w.u64(self.z80_clock);
        for memory in [
            &self.program[..],
            &self.sprites,
            &self.pcm,
            &self.text,
            &self.sound_ram[..],
            &self.backup[..],
        ] {
            w.bytes(memory);
        }
        self.video.save_state(w);
        self.ym.save_state(w);
        self.drive.save_state(w);
        w.bytes(&[self.latch, self.select, self.told, self.answer, self.asking]);
        w.bytes(&[self.window, self.taken, self.banks[0], self.banks[1]]);
        for on in [
            self.unread,
            self.nmi_on,
            self.nmi_due,
            self.talks,
            self.sprites_off,
            self.text_off,
            self.lit,
            self.z80_on,
            self.seen_to.is_some(),
        ] {
            w.bool(on);
        }
        w.u64(self.seen_to.unwrap_or(0));
        w.u64(self.sector_at);
        self.masks.iter().chain(&self.mover).for_each(|v| w.u16(*v));
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.clock = r.u64()?;
        self.z80_clock = r.u64()?;
        for memory in [
            &mut self.program[..],
            &mut self.sprites,
            &mut self.pcm,
            &mut self.text,
            &mut self.sound_ram[..],
            &mut self.backup[..],
        ] {
            r.bytes_into(memory)?;
        }
        self.video.load_state(r)?;
        self.ym.load_state(r)?;
        self.drive.load_state(r)?;
        let [sprites, pcm] = &mut self.banks;
        for to in [
            &mut self.latch,
            &mut self.select,
            &mut self.told,
            &mut self.answer,
            &mut self.asking,
            &mut self.window,
            &mut self.taken,
            sprites,
            pcm,
        ] {
            *to = r.u8()?;
        }
        for to in [
            &mut self.unread,
            &mut self.nmi_on,
            &mut self.nmi_due,
            &mut self.talks,
            &mut self.sprites_off,
            &mut self.text_off,
            &mut self.lit,
            &mut self.z80_on,
        ] {
            *to = r.bool()?;
        }
        let watched = r.bool()?;
        self.seen_to = watched.then_some(r.u64()?);
        self.sector_at = r.u64()?;
        for to in self.masks.iter_mut().chain(&mut self.mover) {
            *to = r.u16()?;
        }
        Ok(())
    }
}

impl z80::Bus for Wires {
    fn fetch(&mut self, addr: u16, _refresh: u16) -> u8 {
        self.z80_clock += 4 * Z80;
        self.sound_ram[usize::from(addr)]
    }

    fn read(&mut self, addr: u16) -> u8 {
        self.z80_clock += 3 * Z80;
        self.sound_ram[usize::from(addr)]
    }

    fn write(&mut self, addr: u16, value: u8) {
        self.sound_ram[usize::from(addr)] = value;
        self.z80_clock += 3 * Z80;
    }

    fn input(&mut self, port: u16) -> u8 {
        let value = match port >> 2 & 3 {
            0 => {
                self.unread = false;
                self.told
            }
            1 => {
                self.run_sound(self.z80_clock);
                self.ym.read(port, self.z80_clock)
            }
            // A cartridge's windows, where there's nothing to move here.
            _ => 0,
        };
        self.z80_clock += 4 * Z80;
        value
    }

    fn output(&mut self, port: u16, value: u8) {
        match port >> 2 & 3 {
            0 => self.told = 0,
            1 => {
                self.run_sound(self.z80_clock);
                self.ym.write(port, value, self.z80_clock);
            }
            2 => {
                let on = port & 0x10 == 0;
                self.nmi_due |= on && !self.nmi_on && self.unread;
                self.nmi_on = on;
            }
            _ => self.answer = value,
        }
        self.z80_clock += 4 * Z80;
    }

    fn idle(&mut self, t: u32) {
        self.z80_clock += u64::from(t) * Z80;
    }

    fn acknowledge(&mut self, _refresh: u16) -> u8 {
        self.z80_clock += 6 * Z80;
        0xFF
    }
}

impl Board {
    pub fn new(disc: Box<dyn Disc>, bios: Bios, region: Region) -> Board {
        let mut board = Board {
            wires: Wires {
                clock: 0,
                z80_clock: 0,
                bios,
                region,
                shrink: shrink_table(),
                program: vec![0; PROGRAM],
                sprites: vec![0; SPRITES],
                pcm: vec![0; PCM],
                text: vec![0; TEXT],
                sound_ram: Box::new([0; 0x1_0000]),
                backup: Box::new([0; 0x2000]),
                video: Video::new(),
                ym: Ym2610::new(),
                drive: Drive::new(disc),
                latch: 0,
                pressed: Pressed::default(),
                select: 0,
                told: 0,
                unread: false,
                answer: 0,
                nmi_on: false,
                nmi_due: false,
                seen_to: None,
                sector_at: 0,
                asking: 0,
                masks: [0; 2],
                talks: false,
                window: 0,
                taken: 0,
                banks: [0; 2],
                mover: [0; 16],
                sprites_off: false,
                text_off: false,
                lit: false,
                z80_on: false,
                loads: false,
            },
            z80: z80::Cpu::new(),
        };
        board.reset();
        board
    }

    /// The reset line: memory stays.
    pub fn reset(&mut self) {
        let w = &mut self.wires;
        (w.latch, w.select, w.told, w.answer, w.asking) = (0, 0, 0, 0, 0);
        (w.unread, w.nmi_on, w.nmi_due) = (false, false, false);
        (w.talks, w.z80_on, w.lit) = (false, false, false);
        (w.sprites_off, w.text_off) = (false, false);
        (w.window, w.taken, w.banks) = (0, 0, [0; 2]);
        (w.masks, w.mover) = ([0; 2], [0; 16]);
        w.seen_to = None;
        w.ym.reset();
        w.drive.reset();
        w.sector_at = w.clock + w.drive.period(1);
        self.z80.reset();
    }

    pub fn left_alone(&self) -> bool {
        let w = &self.wires;
        w.seen_to.is_some_and(|seen| w.clock - seen > WATCHDOG)
    }

    /// The level of the interrupt asked for, 0 for none: the counter's, the
    /// disc's, and then the picture's end.
    #[inline]
    pub fn interrupt(&self) -> u8 {
        let w = &self.wires;
        if w.video.asking & !video::POWERED == 0 && w.asking == 0 {
            return 0;
        }
        let let_by = |bits: u16| w.masks[1] & bits == bits;
        match () {
            _ if w.video.asking & video::COUNTED != 0 && let_by(0x300) => 3,
            _ if w.asking & (DECODED | TALKS) != 0 => 2,
            _ if w.video.asking & video::ENDED != 0 && let_by(0x30) => 1,
            _ => 0,
        }
    }

    pub fn run_z80(&mut self) {
        let w = &mut self.wires;
        // Off, or with its memory in use, it waits.
        if !w.z80_on || !w.has(TO_Z80) {
            w.z80_clock = w.z80_clock.max(w.clock);
            w.run_sound(w.z80_clock);
            return;
        }
        while w.z80_clock < w.clock {
            w.run_sound(w.z80_clock);
            if std::mem::take(&mut w.nmi_due) {
                self.z80.nmi(w);
            } else if w.ym.interrupt() {
                self.z80.interrupt(w);
            }
            self.z80.step(w);
        }
    }

    #[inline]
    fn pass(&mut self, cycles: u32) {
        let w = &mut self.wires;
        w.clock += u64::from(cycles) * M68K;
        if w.video.next <= w.clock {
            let line = w.video.line;
            w.run_video();
            if w.video.line != line {
                self.run_z80();
            }
        }
        while self.wires.sector_at <= self.wires.clock {
            self.run_z80();
            self.wires.sector();
        }
    }

    /// A bus cycle: the Z80 first, if one of the two could tell.
    #[inline]
    fn access(&mut self, addr: u32, write: bool) {
        self.pass(4);
        if addr >> 17 == 0x32_0000 >> 17 || write && addr >> 21 == 0xE0_0000 >> 21 {
            self.run_z80();
        }
    }

    fn write(&mut self, addr: u32, value: u16, half: u16) {
        self.access(addr, true);
        self.wires.write(addr, value, half);
        match addr & 0xFF_FFFE {
            0xFF_0060 if half & 0xFF != 0 && value as u8 == 0x40 => {
                let cycles = self.wires.move_memory();
                self.pass(cycles);
            }
            0xFF_0182 if !self.wires.z80_on => self.z80.reset(),
            _ => {}
        }
    }
}

impl m68k::Bus for Board {
    fn read_word(&mut self, addr: u32, _fc: u8) -> u16 {
        self.access(addr, false);
        self.wires.read(addr)
    }

    fn read_byte(&mut self, addr: u32, fc: u8) -> u8 {
        self.read_word(addr & !1, fc).to_be_bytes()[addr as usize & 1]
    }

    fn write_word(&mut self, addr: u32, _fc: u8, value: u16) {
        self.write(addr, value, 0xFFFF);
    }

    // The byte is on both halves of the data lines.
    fn write_byte(&mut self, addr: u32, _fc: u8, value: u8) {
        let half = if addr & 1 == 0 { 0xFF00 } else { 0xFF };
        self.write(addr & !1, u16::from(value) * 0x101, half);
    }

    fn test_and_set(&mut self, addr: u32, fc: u8) -> u8 {
        let value = self.read_byte(addr, fc);
        self.pass(2);
        self.write_byte(addr, fc, value | 0x80);
        value
    }

    fn idle(&mut self, cycles: u32) {
        self.pass(cycles);
    }

    /// Every interrupt has its own vector here. Those of the picture are the
    /// cartridge board's, which has them at other levels.
    fn acknowledge(&mut self, level: u8) -> Option<u8> {
        self.pass(4);
        Some(match level {
            1 => 0x1A,
            2 if self.wires.asking & TALKS != 0 => 0x16,
            2 => 0x15,
            _ => 0x19,
        })
    }
}
