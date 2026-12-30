//! The adapter between the console and the two SH-2s: the registers both
//! sides see, the messages, the interrupts, and the queue by which the
//! console hands words to an SH-2's DMA.
//!
//! What each bit does, and the parts of it checked on a console, are from
//! jgenesis, by jsgroth.

use tessera_core::{StateError, StateReader, StateWriter};

/// The lines to one SH-2: what has been asked, by [`Line`], and what it
/// lets in.
#[derive(Clone, Default)]
struct Lines {
    asked: u8,
    mask: u8,
    level: u8,
}

/// What asks an SH-2 for its attention, as the bits of its mask, the
/// console's reset button apart.
pub const PWM: u8 = 1;
const COMMAND: u8 = 2;
const H: u8 = 4;
const V: u8 = 8;
const RESET: u8 = 16;

impl Lines {
    fn set(&mut self, asked: u8) {
        self.asked = asked;
        let on = asked & (self.mask | RESET | H | PWM);
        self.level = [(RESET, 14), (V, 12), (H, 10), (COMMAND, 8), (PWM, 6)].into_iter().find(|l| on & l.0 != 0).map_or(0, |l| l.1);
    }
}

/// The queue: two blocks of four words, one filled while the other empties.
#[derive(Clone, Default)]
struct Queue {
    words: [u16; 8],
    ready: [bool; 2],
    /// The word each side is at.
    put: u8,
    taken: u8,
}

impl Queue {
    fn push(&mut self, word: u16) {
        self.words[self.put as usize] = word;
        if self.put & 3 == 3 {
            self.ready[self.put as usize >> 2] = true;
        }
        self.put = (self.put + 1) & 7;
    }

    fn pop(&mut self) -> u16 {
        let word = self.words[self.taken as usize];
        if self.taken & 3 == 3 {
            self.ready[self.taken as usize >> 2] = false;
        }
        self.taken = (self.taken + 1) & 7;
        word
    }

    fn full(&self) -> bool {
        self.ready[self.put as usize >> 2]
    }

    fn empty(&self) -> bool {
        !self.ready[self.taken as usize >> 2]
    }
}

#[derive(Clone)]
pub struct Adapter {
    /// The 32X is on: the cartridge is where its games expect it.
    pub on: bool,
    /// The SH-2s are let go of their reset.
    pub running: bool,
    /// The SH-2s have the picture's registers and memory, not the 68000.
    pub sh2_draws: bool,
    /// The cartridge is where a Genesis has it, for a DMA, and the SH-2s
    /// can't reach it.
    pub rom_to_vram: bool,
    /// Which of the cartridge's four megabytes the 68000 sees at 0x900000.
    pub bank: u8,
    pub messages: [u16; 8],
    lines: [Lines; 2],
    /// The queue's own registers: from, to, how many, and the control's
    /// bits 1 and 2, the second for a transfer that is on.
    from: u32,
    to: u32,
    length: u16,
    control: u16,
    queue: Queue,
    tv: u16,
}

const MOVING: u16 = 4;

impl Adapter {
    pub fn new() -> Adapter {
        Adapter {
            on: false,
            running: false,
            sh2_draws: false,
            rom_to_vram: false,
            bank: 0,
            messages: [0; 8],
            lines: Default::default(),
            from: 0,
            to: 0,
            length: 0xFFFF,
            control: 0,
            queue: Queue::default(),
            tv: 0,
        }
    }

    /// The level on an SH-2's pins.
    #[inline]
    pub fn level(&self, which: usize) -> u8 {
        self.lines[which].level
    }

    /// The console's reset button: the SH-2s are told, and the 32X is off
    /// until the game turns it on again.
    pub fn reset(&mut self) {
        for line in &mut self.lines {
            line.set(line.asked | RESET);
        }
        self.on = false;
    }

    /// The picture's blank begins or ends.
    pub fn blank(&mut self, on: bool) {
        for line in &mut self.lines {
            line.set(if on { line.asked | V } else { line.asked & !V });
        }
    }

    /// A line's end, or the sound's timer: only for an SH-2 that lets it
    /// in as it comes.
    fn ask(&mut self, what: u8) {
        for line in &mut self.lines {
            line.set(line.asked | what & line.mask);
        }
    }

    pub fn line_end(&mut self) {
        self.ask(H);
    }

    pub fn sound_timer(&mut self) {
        self.ask(PWM);
    }

    /// The queue has a block for the SH-2s' DMA.
    #[inline]
    pub fn dma_request(&self) -> bool {
        !self.queue.empty()
    }

    /// The registers with the same place on both sides.
    fn read_shared(&self, reg: u32) -> u16 {
        match reg {
            0x08 => (self.from >> 16) as u16,
            0x0A => self.from as u16,
            0x0C => (self.to >> 16) as u16,
            0x0E => self.to as u16,
            0x10 => self.length,
            0x20..=0x2E => self.messages[reg as usize >> 1 & 7],
            _ => 0,
        }
    }

    fn transfer_bits(&self) -> u16 {
        self.control | u16::from(self.rom_to_vram)
    }

    /// The 68000's, from 0xA15100.
    pub fn read_68k(&self, reg: u32) -> u16 {
        match reg {
            0x00 => u16::from(self.sh2_draws) << 15 | 0x80 | u16::from(self.running) << 1 | u16::from(self.on),
            0x02 => self.lines.iter().rev().fold(0, |bits, line| bits << 1 | u16::from(line.asked & COMMAND != 0)),
            0x04 => u16::from(self.bank),
            0x06 => u16::from(self.queue.full()) << 7 | self.transfer_bits(),
            0x1A => self.tv,
            _ => self.read_shared(reg),
        }
    }

    pub fn write_68k(&mut self, reg: u32, value: u16) {
        match reg {
            0x00 => {
                self.on = value & 1 != 0;
                self.running = value & 2 != 0;
                self.sh2_draws = value >> 15 != 0;
            }
            0x02 => {
                for (i, line) in self.lines.iter_mut().enumerate() {
                    line.set(if value >> i & 1 != 0 { line.asked | COMMAND } else { line.asked & !COMMAND });
                }
            }
            0x04 => self.bank = (value & 3) as u8,
            0x06 => {
                self.rom_to_vram = value & 1 != 0;
                self.control = value & 6;
                if self.control & MOVING == 0 {
                    self.queue.ready = [false; 2];
                }
            }
            0x08 => self.from = self.from & 0xFFFF | u32::from(value & 0xFF) << 16,
            0x0A => self.from = self.from & 0xFFFF_0000 | u32::from(value & !1),
            0x0C => self.to = self.to & 0xFFFF | u32::from(value & 0xFF) << 16,
            0x0E => self.to = self.to & 0xFFFF_0000 | u32::from(value),
            0x10 => self.length = value & !3,
            // Virtua Racing Deluxe sends 65 words each time it wants 64
            // there, and counts on the last going nowhere.
            0x12 if self.control & MOVING != 0 => self.queue.push(value),
            0x1A => self.tv = value & 0x0101,
            0x20..=0x2E => self.messages[reg as usize >> 1 & 7] = value,
            _ => {}
        }
    }

    /// An SH-2's, from 0x4000; the parts of the first that are the
    /// picture's are the caller's.
    pub fn read_sh2(&mut self, reg: u32, which: usize) -> u16 {
        match reg {
            0x00 => u16::from(self.sh2_draws) << 15 | u16::from(self.on) << 9 | u16::from(self.lines[which].mask),
            0x06 => u16::from(self.queue.full()) << 15 | u16::from(self.queue.empty()) << 14 | self.transfer_bits(),
            0x12 => {
                self.length = self.length.wrapping_sub(1);
                if self.length == 0 {
                    self.control &= !MOVING;
                }
                self.queue.pop()
            }
            _ => self.read_shared(reg),
        }
    }

    pub fn write_sh2(&mut self, reg: u32, value: u16, which: usize) {
        let line = &mut self.lines[which];
        match reg {
            0x00 => {
                self.sh2_draws = value >> 15 != 0;
                line.mask = (value & 15) as u8;
                line.set(line.asked);
            }
            0x14 => line.set(line.asked & !RESET),
            // Only for an SH-2 that lets it in, as a console has it.
            0x16 => line.set(line.asked & !(V & line.mask)),
            0x18 => line.set(line.asked & !H),
            0x1A => line.set(line.asked & !COMMAND),
            0x1C => line.set(line.asked & !PWM),
            0x20..=0x2E => self.messages[reg as usize >> 1 & 7] = value,
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for v in [self.on, self.running, self.sh2_draws, self.rom_to_vram] {
            w.bool(v);
        }
        w.u8(self.bank);
        for &v in self.messages.iter().chain(&self.queue.words).chain(&[self.length, self.control, self.tv]) {
            w.u16(v);
        }
        for line in &self.lines {
            w.u8(line.asked);
            w.u8(line.mask);
        }
        w.u32(self.from);
        w.u32(self.to);
        w.bool(self.queue.ready[0]);
        w.bool(self.queue.ready[1]);
        w.u8(self.queue.put);
        w.u8(self.queue.taken);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for v in [&mut self.on, &mut self.running, &mut self.sh2_draws, &mut self.rom_to_vram] {
            *v = r.bool()?;
        }
        self.bank = r.u8()? & 3;
        for v in self.messages.iter_mut().chain(&mut self.queue.words).chain([&mut self.length, &mut self.control, &mut self.tv]) {
            *v = r.u16()?;
        }
        for line in &mut self.lines {
            let asked = r.u8()?;
            line.mask = r.u8()? & 15;
            line.set(asked);
        }
        self.from = r.u32()?;
        self.to = r.u32()?;
        self.queue.ready = [r.bool()?, r.bool()?];
        self.queue.put = r.u8()? & 7;
        self.queue.taken = r.u8()? & 7;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transfer_goes_by_fours_and_stops_at_its_length() {
        let mut a = Adapter::new();
        a.write_68k(0x12, 9);
        a.write_68k(0x10, 7);
        assert_eq!((a.dma_request(), a.read_68k(0x10)), (false, 4), "a length is in fours, and nothing goes in before it's on");
        a.write_68k(0x06, 4);
        for word in 1..=3 {
            a.write_68k(0x12, word);
        }
        assert!(!a.dma_request());
        for word in 4..=8 {
            a.write_68k(0x12, word);
        }
        assert_eq!((a.dma_request(), a.read_68k(6), a.read_sh2(6, 0)), (true, 0x84, 0x8004));
        assert_eq!([0; 4].map(|_| a.read_sh2(0x12, 0)), [1, 2, 3, 4]);
        assert_eq!((a.read_68k(6), a.read_68k(0x10)), (0, 0));
        a.write_68k(0x12, 9);
        a.write_68k(0x06, 0);
        assert!(!a.dma_request(), "stopping it empties the queue");
    }

    #[test]
    fn interrupts_go_by_level_and_by_who_lets_them_in() {
        let mut a = Adapter::new();
        a.write_68k(2, 3);
        a.write_sh2(0, 2, 1);
        assert_eq!((a.level(0), a.level(1), a.read_68k(2)), (0, 8, 3));
        a.line_end();
        a.blank(true);
        assert_eq!((a.level(0), a.level(1)), (0, 8), "a line's end is only for one that waits for it");
        a.write_sh2(0, 0xF, 1);
        a.line_end();
        assert_eq!(a.level(1), 12);
        a.write_sh2(0x16, 0, 1);
        assert_eq!(a.level(1), 10);
        a.write_sh2(0x18, 0, 1);
        a.write_sh2(0x1A, 0, 1);
        assert_eq!((a.level(1), a.read_68k(2)), (0, 1));
        // One that doesn't let the blank in can't clear it.
        a.write_sh2(0x16, 0, 0);
        a.write_sh2(0, 8, 0);
        assert_eq!(a.level(0), 12);
        a.blank(false);
        assert_eq!(a.level(0), 0);
    }
}
