//! What the two processors are wired to.
//!
//! Time is the board's 24 MHz crystal, counted from power-on. The 68000
//! takes two of its ticks for a cycle and the Z80 six. The 68000 leads: the
//! picture chip is run up to it in every bus cycle, and the Z80 and the
//! sound chip at the end of a line and whenever one processor can see what
//! the other did.

use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::{m68k, z80};

use crate::bios::Bios;
use crate::cart::Cart;
use crate::controls::{self, Held, Pressed};
use crate::guard::TextBanks;
use crate::rtc::Rtc;
use crate::video::{self, Tiles, Video, Wiring};
use crate::ym2610::Ym2610;

pub const M68K: u64 = 2;
pub const Z80: u64 = 6;
/// The board starts over if a game leaves it alone for so long.
pub const WATCHDOG: u64 = 3_244_030;
/// The BIOS's 128 KB, and the sound programs' part that never moves.
const BIOS: usize = 0x2_0000;
const SOUND_FIXED: u16 = 0x8000;

// The system latch's lines: each written by itself, all 0 from a reset.
pub const SHADOW: u8 = 1;
pub const CART_VECTORS: u8 = 1 << 1;
const CARD_LOCK: u8 = 1 << 2;
const CARD_UNLOCK: u8 = 1 << 3;
/// The cartridge's text and sound program rather than the board's.
const CART_CHIPS: u8 = 1 << 5;
const BACKUP_UNLOCK: u8 = 1 << 6;
pub const FIRST_PALETTE: u8 = 1 << 7;

/// What kind of board it is, and how it's set.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    /// The home console, which has no coins, clock or memory of its own.
    pub home: bool,
    /// The operator's eight switches: 1 for on.
    pub switches: u8,
    pub held: Held,
}

// Two of the switches.
pub const OPERATORS_MENU: u8 = 1;
pub const FREE_PLAY: u8 = 1 << 6;

/// Everything but the Z80, which runs against this.
pub struct Wires {
    pub clock: u64,
    z80_clock: u64,
    pub cart: Cart,
    pub bios: Bios,
    /// The 68000's 64 KB, the 64 KB that a battery keeps, the memory card's
    /// 2 KB and the Z80's 2 KB.
    pub ram: Box<[u8; 0x1_0000]>,
    pub backup: Box<[u8; 0x1_0000]>,
    pub card: Box<[u8; 0x800]>,
    pub sound_ram: Box<[u8; 0x800]>,
    pub video: Video,
    pub rtc: Rtc,
    pub ym: Ym2610,
    latch: u8,
    pub pressed: Pressed,
    /// Which of a controller's lines the game chose to read, and how far the
    /// ball or the dials have turned.
    select: u8,
    pub turned: [u8; 2],
    pub setup: Setup,
    /// When the watchdog was last seen to.
    seen_to: u64,
    /// The last word on the 68000's lines, which an address nothing answers
    /// at reads as.
    open: u16,
    /// What the 68000 told the Z80, whether that was read, and the answer.
    told: u8,
    unread: bool,
    answer: u8,
    nmi_on: bool,
    nmi_due: bool,
    /// Where the Z80's four windows are, from $8000.
    windows: [u32; 4],
}

pub struct Board {
    pub wires: Wires,
    pub z80: z80::Cpu,
}

/// The windows as a program that never moves them has them.
const WINDOWS: [u32; 4] = [0x8000, 0xC000, 0xE000, 0xF000];

pub fn word(memory: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([memory[at], memory[at + 1]])
}

/// Writes a word, or the half of it that `half` has.
pub fn put(memory: &mut [u8], at: usize, value: u16, half: u16) {
    if half & 0xFF00 != 0 {
        memory[at] = (value >> 8) as u8;
    }
    if half & 0xFF != 0 {
        memory[at + 1] = value as u8;
    }
}

impl Wires {
    fn on(&self, line: u8) -> bool {
        self.latch & line != 0
    }

    /// Whether the cartridge's text and sound program are used rather than the
    /// board's, which the home console hasn't any of.
    fn cart_chips(&self) -> bool {
        self.setup.home || self.on(CART_CHIPS)
    }

    fn run_video(&mut self) {
        let wiring = Wiring {
            tiles: if self.cart_chips() {
                self.cart.text()
            } else {
                &self.bios.text
            },
            text_banks: if self.cart_chips() {
                self.cart.text_banks
            } else {
                TextBanks::None
            },
            sprites: Tiles(self.cart.sprites()),
            shrink: &self.bios.shrink,
            shadow: self.latch & SHADOW != 0,
            second_palette: self.latch & FIRST_PALETTE == 0,
            dark: false,
        };
        self.video.run_to(self.clock, &wiring);
    }

    fn color(&self, addr: u32) -> usize {
        usize::from(!self.on(FIRST_PALETTE)) * 0x1000 + (addr as usize >> 1 & 0xFFF)
    }

    /// The 68000 reads a word.
    fn read(&mut self, addr: u32) -> u16 {
        let at = addr as usize & 0xFFFE;
        match addr >> 20 & 0xF {
            0 if addr < 0x80 && !self.on(CART_VECTORS) => word(&self.bios.main, at),
            0 => self.cart.fixed(addr),
            1 => word(&self.ram[..], at),
            2 => self.cart.read(addr, &self.ram[..]),
            3 => self.read_port(addr),
            4..=7 => self.video.colors[self.color(addr)],
            8..=0xB => 0xFF00 | u16::from(self.card[addr as usize >> 1 & 0x7FF]),
            0xC => word(&self.bios.main, addr as usize & (BIOS - 2)),
            0xD if !self.setup.home => word(&self.backup[..], at),
            _ => self.open,
        }
    }

    fn read_port(&mut self, addr: u32) -> u16 {
        let both = |high: u8, low: u8| u16::from_be_bytes([high, low]);
        let Setup {
            home,
            switches,
            held,
        } = self.setup;
        let (pads, starts) = controls::lines(held, home, &self.pressed, self.select, self.turned);
        match addr >> 17 & 7 {
            // The operator's switches, their button, and that the board has
            // one slot or two.
            0 if home => both(pads[0], 0xFF),
            0 if addr & 0x80 == 0 => both(pads[0], !(switches | held.switch())),
            0 => both(pads[0], 0xBF),
            1 if home => both(self.answer, 0),
            1 => {
                self.rtc.run_to(self.clock);
                both(
                    self.answer,
                    !self.pressed.coins & 0x1F | self.rtc.read() << 6,
                )
            }
            2 => both(pads[1], 0xFF),
            // With a memory card in that can be written. The arcade has no
            // Select.
            4 if home => both(starts & 0xF, 0xFF),
            4 => both(0x80 | starts & 5 | 0xA, 0xFF),
            6 => self.video.read(addr),
            _ => self.open,
        }
    }

    /// The 68000 writes a word, or the half of it that `half` has.
    fn write(&mut self, addr: u32, value: u16, half: u16) {
        let at = addr as usize & 0xFFFE;
        match addr >> 20 & 0xF {
            1 => put(&mut self.ram[..], at, value, half),
            2 => self.cart.write(addr, value, half),
            3 => self.write_port(addr, value, half),
            4..=7 => {
                let at = self.color(addr);
                self.video.set_color(at, value, half);
            }
            8..=0xB
                if half & 0xFF != 0 && self.latch & (CARD_LOCK | CARD_UNLOCK) == CARD_UNLOCK =>
            {
                self.card[addr as usize >> 1 & 0x7FF] = value as u8;
            }
            0xD if self.on(BACKUP_UNLOCK) && !self.setup.home => {
                put(&mut self.backup[..], at, value, half)
            }
            _ => {}
        }
    }

    fn write_port(&mut self, addr: u32, value: u16, half: u16) {
        let (high, low) = (half & 0xFF00 != 0, half & 0xFF != 0);
        match addr >> 17 & 7 {
            0 if low => self.seen_to = self.clock,
            1 if high => {
                self.told = (value >> 8) as u8;
                self.nmi_due |= self.nmi_on && !self.unread;
                self.unread = true;
            }
            4 if low && addr & 0x70 == 0 => self.select = value as u8 & 0x3F,
            4 if low && addr & 0x78 == 0x50 => {
                self.rtc.run_to(self.clock);
                self.rtc.write(value as u8 & 7);
            }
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
        }
    }

    fn sound_program(&self, at: u32) -> u8 {
        let program = if self.cart_chips() {
            self.cart.sound()
        } else {
            &self.bios.sound
        };
        program.get(at as usize).copied().unwrap_or(0xFF)
    }

    fn z80_read(&self, addr: u16) -> u8 {
        let window = |n: usize, size: u16| {
            // The windows are the cartridge's own, whichever program runs.
            let sound = self.cart.sound();
            let at = (self.windows[n] + u32::from(addr & (size - 1))) as usize;
            sound.get(at % sound.len().max(1)).copied().unwrap_or(0xFF)
        };
        match addr {
            ..SOUND_FIXED => self.sound_program(u32::from(addr)),
            SOUND_FIXED..0xC000 => window(0, 0x4000),
            0xC000..0xE000 => window(1, 0x2000),
            0xE000..0xF000 => window(2, 0x1000),
            0xF000..0xF800 => window(3, 0x800),
            _ => self.sound_ram[usize::from(addr & 0x7FF)],
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u64(self.clock);
        w.u64(self.z80_clock);
        self.cart.save_state(w);
        for memory in [
            &self.ram[..],
            &self.backup[..],
            &self.card[..],
            &self.sound_ram[..],
        ] {
            w.bytes(memory);
        }
        self.video.save_state(w);
        self.rtc.save_state(w);
        self.ym.save_state(w);
        w.u8(self.latch);
        w.u64(self.seen_to);
        w.u16(self.open);
        w.u8(self.told);
        w.bool(self.unread);
        w.u8(self.answer);
        w.bool(self.nmi_on);
        w.bool(self.nmi_due);
        self.windows.iter().for_each(|v| w.u32(*v));
        w.u8(self.select);
        w.bytes(&self.turned);
    }

    /// Of a state of this version: 2 added the controllers.
    pub fn load_state(&mut self, r: &mut StateReader, version: u16) -> Result<(), StateError> {
        self.clock = r.u64()?;
        self.z80_clock = r.u64()?;
        self.cart.load_state(r)?;
        r.bytes_into(&mut self.ram[..])?;
        r.bytes_into(&mut self.backup[..])?;
        r.bytes_into(&mut self.card[..])?;
        r.bytes_into(&mut self.sound_ram[..])?;
        self.video.load_state(r)?;
        self.rtc.load_state(r)?;
        self.ym.load_state(r)?;
        self.latch = r.u8()?;
        self.seen_to = r.u64()?;
        self.open = r.u16()?;
        self.told = r.u8()?;
        self.unread = r.bool()?;
        self.answer = r.u8()?;
        self.nmi_on = r.bool()?;
        self.nmi_due = r.bool()?;
        for window in &mut self.windows {
            *window = r.u32()? & 0x3F_FFFF;
        }
        if version >= 2 {
            self.select = r.u8()?;
            r.bytes_into(&mut self.turned)?;
        }
        Ok(())
    }
}

impl z80::Bus for Wires {
    fn fetch(&mut self, addr: u16, _refresh: u16) -> u8 {
        let value = self.z80_read(addr);
        self.z80_clock += 4 * Z80;
        value
    }

    fn read(&mut self, addr: u16) -> u8 {
        let value = self.z80_read(addr);
        self.z80_clock += 3 * Z80;
        value
    }

    fn write(&mut self, addr: u16, value: u8) {
        if addr >= 0xF800 {
            self.sound_ram[usize::from(addr & 0x7FF)] = value;
        }
        self.z80_clock += 3 * Z80;
    }

    fn input(&mut self, port: u16) -> u8 {
        let value = match port >> 2 & 3 {
            0 => {
                self.unread = false;
                self.told
            }
            1 => {
                self.ym.run_to(self.z80_clock, self.cart.samples());
                self.ym.read(port, self.z80_clock)
            }
            // Reading moves a window to where the upper half of the port
            // says: port 8 the smallest, of 2 KB, and port 11 the largest.
            2 => {
                let small = usize::from(port & 3);
                let size = 0x800u32 << small;
                self.windows[3 - small] = u32::from(port >> 8) * size & 0x3F_FFFF;
                0
            }
            _ => 0,
        };
        self.z80_clock += 4 * Z80;
        value
    }

    fn output(&mut self, port: u16, value: u8) {
        match port >> 2 & 3 {
            0 => self.told = 0,
            1 => {
                self.ym.run_to(self.z80_clock, self.cart.samples());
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
    pub fn new(cart: Cart, bios: Bios, setup: Setup, now: u64) -> Board {
        Board {
            wires: Wires {
                clock: 0,
                z80_clock: 0,
                cart,
                bios,
                ram: Box::new([0; 0x1_0000]),
                backup: Box::new([0; 0x1_0000]),
                card: Box::new([0; 0x800]),
                sound_ram: Box::new([0; 0x800]),
                video: Video::new(),
                rtc: Rtc::new(now),
                ym: Ym2610::new(),
                latch: 0,
                pressed: Pressed::default(),
                select: 0,
                turned: [0; 2],
                setup,
                seen_to: 0,
                open: 0,
                told: 0,
                unread: false,
                answer: 0,
                nmi_on: false,
                nmi_due: false,
                windows: WINDOWS,
            },
            z80: z80::Cpu::new(),
        }
    }

    /// The reset line: memory stays.
    pub fn reset(&mut self) {
        let w = &mut self.wires;
        w.latch = 0;
        w.select = 0;
        w.seen_to = w.clock;
        (w.told, w.answer) = (0, 0);
        (w.unread, w.nmi_on, w.nmi_due) = (false, false, false);
        w.windows = WINDOWS;
        w.cart.reset();
        w.ym.reset();
        self.z80.reset();
    }

    /// Whether the watchdog has had enough.
    pub fn left_alone(&self) -> bool {
        self.wires.clock - self.wires.seen_to > WATCHDOG
    }

    /// The level of the interrupt asked for, 0 for none.
    #[inline]
    pub fn interrupt(&self) -> u8 {
        match self.wires.video.asking {
            0 => 0,
            asking if asking & video::POWERED != 0 => 3,
            // The counter's is 2, and the picture's end 1.
            asking => 2 - (asking >> 1 & 1 ^ 1),
        }
    }

    pub fn run_z80(&mut self) {
        let w = &mut self.wires;
        while w.z80_clock < w.clock {
            w.ym.run_to(w.z80_clock, w.cart.samples());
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
    }

    /// A bus cycle: the Z80 first, if one of the two could tell. The memory
    /// card is slower than the rest.
    #[inline]
    fn access(&mut self, addr: u32, write: bool) {
        self.pass(if addr >> 22 == 2 { 6 } else { 4 });
        let port = addr >> 17;
        if port == 0x32_0000 >> 17 || write && port == 0x3A_0000 >> 17 {
            self.run_z80();
        }
    }
}

impl m68k::Bus for Board {
    fn read_word(&mut self, addr: u32, _fc: u8) -> u16 {
        self.access(addr, false);
        let value = self.wires.read(addr);
        self.wires.open = value;
        value
    }

    fn read_byte(&mut self, addr: u32, fc: u8) -> u8 {
        self.read_word(addr & !1, fc).to_be_bytes()[addr as usize & 1]
    }

    fn write_word(&mut self, addr: u32, _fc: u8, value: u16) {
        self.access(addr, true);
        self.wires.write(addr, value, 0xFFFF);
    }

    // The byte is on both halves of the data lines.
    fn write_byte(&mut self, addr: u32, _fc: u8, value: u8) {
        self.access(addr, true);
        let half = if addr & 1 == 0 { 0xFF00 } else { 0xFF };
        self.wires.write(addr & !1, u16::from(value) * 0x101, half);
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

    fn acknowledge(&mut self, _level: u8) -> Option<u8> {
        self.pass(4);
        None
    }
}
