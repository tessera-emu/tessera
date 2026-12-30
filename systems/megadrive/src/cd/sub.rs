//! What the Sega CD's own 68000 is wired to: its 512 KB, the 256 KB it
//! shares with the console, the memory that keeps saves, and the gate
//! array's registers as that processor has them.
//!
//! Time here is that processor's own clock, 12.5 MHz, counted in its
//! cycles. The gate array counts once in every 384 of them, and its timer,
//! its stopwatch and the drive all go by that count.

use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::m68k;

/// The processor's own memory.
pub const PROGRAM: usize = 0x8_0000;
/// The memory both processors reach.
pub const WORD: usize = 0x4_0000;
/// The memory on the battery.
pub const BACKUP: usize = 0x2000;
/// The processor's cycles in one count of the gate array.
const TICK: u64 = 384;
/// Counts between two answers of the drive: 75 a second.
const DRIVE_EVERY: u16 = 434;
/// The processor's cycles the graphics chip is taken to spend on a dot:
/// not measured, and step 3's to get right.
const DOT: u32 = 5;
/// The drive's word for a tray with nothing in it.
const NO_DISC: u8 = 0xB;

/// The interrupts, by level.
const GRAPHICS: u8 = 1;
pub const CONSOLE: u8 = 2;
const TIMER: u8 = 3;
const DRIVE: u8 = 4;

#[derive(Clone)]
pub struct Sub {
    /// The processor's cycles since the power went on.
    pub now: u64,
    /// When the gate array counts next.
    pub next_tick: u64,
    pub program: Vec<u8>,
    /// The shared memory, always as it lies when one processor has all of
    /// it. In halves, the first half is its even words and the second its
    /// odd ones.
    pub word: Vec<u8>,
    pub backup: Vec<u8>,
    /// The console lets the processor run, and hasn't asked for its bus.
    pub running: bool,
    pub held: bool,
    /// It has been let go since it last started, and starts from its
    /// vectors when it next runs.
    pub reset_due: bool,
    /// Below this many times 512, the processor's memory isn't written.
    pub protect: u8,
    /// Which 128 KB of that memory the console sees.
    pub bank: u8,
    /// The shared memory is in halves.
    pub halves: bool,
    /// Whole, it is this side's: the console gave it over, and this side
    /// hasn't given it back. The gate array keeps this while the memory is
    /// in halves too.
    pub own: bool,
    /// The bit this side last wrote to give the memory back: in halves,
    /// that the console has the second.
    pub second: bool,
    /// The console has asked for the halves to be swapped.
    pub swap: bool,
    /// How a dot written through the dots' addresses meets the one there.
    priority: u8,
    /// The low word of the console's horizontal interrupt vector.
    pub hint: u16,
    /// A byte of flags from each side, the console's first.
    pub flags: [u8; 2],
    /// Sixteen bytes from the console, and sixteen to it.
    pub command: [u8; 16],
    pub status: [u8; 16],
    /// The interrupts asked for and those let through, a bit for each level.
    pub pending: u8,
    pub mask: u8,
    /// When the console's interrupt was last acknowledged. The processor
    /// here runs whole instructions, so this can be a little after the
    /// moment the console has reached, and to the console the interrupt
    /// is then still waiting.
    pub answered: u64,
    timer: u8,
    timer_left: u8,
    pub stopwatch: u16,
    font_color: u8,
    font_bits: u16,
    lights: u8,
    /// The drive: counts since it last answered, whether it is being
    /// listened to, and ten digits each way.
    drive_count: u16,
    listening: bool,
    drive_says: [u8; 10],
    drive_told: [u8; 10],
    /// Counts until the graphics chip says it is done with what it was
    /// started on: it draws nothing yet, but takes about as long. The BIOS
    /// looks for the console's word to stop only while it waits for this.
    drawing: u32,
    /// The registers of what isn't here yet, kept as they were written.
    other: [u8; 0x200],
    /// The instruction now running reached for shared memory the console
    /// has. Nothing more it does counts, and it runs again from its start
    /// once the memory comes over.
    pub blocked: bool,
}

/// Where a byte of one half of the shared memory lies in the whole.
#[inline]
fn in_half(at: u32, half: bool) -> usize {
    ((at & 0x1_FFFE) << 1 | u32::from(half) << 1 | at & 1) as usize
}

/// Where the console's second view of its half has each four bytes of the
/// first: a picture of lines 512 dots across, read out as tiles going down
/// its columns. The view is in five parts, for pictures 32, 16, 8, 4 and 4
/// tiles high. Not yet tried against the graphics chip's test.
fn tiled(at: u32) -> u32 {
    let four = at >> 2 & 0x7FFF;
    let (base, across, down) = match four {
        0..0x4000 => (0, 8, 0x1F),
        0x4000..0x6000 => (0x1_0000, 7, 0x0F),
        0x6000..0x7000 => (0x1_8000, 6, 0x07),
        0x7000..0x7800 => (0x1_C000, 5, 0x03),
        _ => (0x1_E000, 5, 0x03),
    };
    base + ((four & 7) << 8 | (four >> across & 0x3F) << 2 | (four >> 3 & down) << 11) + (at & 3)
}

impl Sub {
    pub fn new() -> Sub {
        let mut sub = Sub {
            now: 0,
            next_tick: TICK,
            program: vec![0; PROGRAM],
            word: vec![0; WORD],
            backup: vec![0; BACKUP],
            running: false,
            held: false,
            reset_due: true,
            protect: 0,
            bank: 0,
            halves: false,
            own: false,
            second: false,
            swap: false,
            priority: 0,
            hint: 0xFFFF,
            flags: [0; 2],
            command: [0; 16],
            status: [0; 16],
            pending: 0,
            answered: 0,
            mask: 0,
            timer: 0,
            timer_left: 0,
            stopwatch: 0,
            font_color: 0,
            font_bits: 0,
            lights: 0,
            drive_count: 0,
            listening: false,
            drive_says: [0; 10],
            drive_told: [0; 10],
            drawing: 0,
            other: [0; 0x200],
            blocked: false,
        };
        sub.drive_reset();
        sub
    }

    /// The interrupt the processor is being asked for.
    #[inline]
    pub fn level(&self) -> u8 {
        match self.pending & self.mask {
            0 => 0,
            bits => 7 - bits.leading_zeros() as u8,
        }
    }

    /// An interrupt comes, and is lost unless the processor has it on.
    pub fn raise(&mut self, level: u8) {
        self.pending |= self.mask & 1 << level;
    }

    /// The gate array counts once.
    pub fn tick(&mut self) {
        self.next_tick += TICK;
        self.stopwatch = (self.stopwatch + 1) & 0xFFF;
        // From the number written down to nothing and one count more.
        if self.timer != 0 {
            if self.timer_left == 0 {
                self.timer_left = self.timer;
                self.raise(TIMER);
            } else {
                self.timer_left -= 1;
            }
        }
        if self.drawing != 0 {
            self.drawing -= 1;
            if self.drawing == 0 {
                self.raise(GRAPHICS);
            }
        }
        self.drive_count += 1;
        if self.drive_count >= DRIVE_EVERY {
            self.drive_count = 0;
            if self.listening {
                self.raise(DRIVE);
            }
        }
    }

    /// The drive is reset, and says it is stopped until it is told
    /// something: the BIOS starts it over if it says anything else first.
    fn drive_reset(&mut self) {
        self.drive_says = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0xF];
    }

    /// What the drive says, whatever it was told: there is no disc. The
    /// tenth digit makes the ten add up to fifteen.
    fn drive_answers(&mut self) {
        self.drive_says = [NO_DISC, 0, 0, 0, 0, 0, 0, 0, 0, !NO_DISC & 0xF];
    }

    // ----- the shared memory, from each side ---------------------------------

    /// Where the console finds a byte of the shared memory at this
    /// address, unless the other processor has all of it.
    pub fn console_at(&self, addr: u32) -> Option<usize> {
        let at = addr & 0x3_FFFF;
        match (self.halves, at & 0x2_0000 != 0) {
            (false, _) => (!self.own).then_some(at as usize),
            (true, false) => Some(in_half(at, self.second)),
            (true, true) => Some(in_half(tiled(at), self.second)),
        }
    }

    /// The two bits both sides read: that the memory has been given to
    /// this side, and that it has been given back. In halves they are that
    /// a swap is asked for, and which half the console has.
    pub fn given(&self) -> bool {
        if self.halves { self.swap } else { self.own }
    }

    pub fn returned(&self) -> bool {
        if self.halves { self.second } else { !self.own }
    }

    /// The same for the processor here, at the addresses that show bytes.
    fn own_at(&self, addr: u32) -> Option<usize> {
        match (self.halves, addr >> 16) {
            (false, 0x08..=0x0B) => self.own.then_some((addr & 0x3_FFFF) as usize),
            (true, 0x0C..=0x0D) => Some(in_half(addr, !self.second)),
            _ => None,
        }
    }

    /// A dot of its half: every byte's address shows half a byte.
    fn dot(&self, addr: u32) -> (usize, u32) {
        (in_half(addr >> 1 & 0x1_FFFF, !self.second), if addr & 1 == 0 { 4 } else { 0 })
    }

    fn write_dot(&mut self, addr: u32, value: u8) {
        let (at, shift) = self.dot(addr);
        let (new, old) = (value & 0xF, self.word[at] >> shift & 0xF);
        let lands = match self.priority {
            0 => true,
            // Under what is there, or over it: a clear dot never covers.
            1 => old == 0,
            2 => new != 0,
            _ => false,
        };
        if lands {
            self.word[at] = self.word[at] & !(0xF << shift) | new << shift;
        }
    }

    /// The processor here writes how the shared memory is arranged. As
    /// *mcd-verificator* finds a console to do it: giving the memory back
    /// counts in halves as well, and going from halves to whole leaves it
    /// with whoever had it whole last.
    fn arrange(&mut self, value: u8) {
        let (halves, back) = (value & 4 != 0, value & 1 != 0);
        self.priority = value >> 3 & 3;
        if back {
            self.own = false;
        }
        // In halves, a bit that changes is the swap the console asked for.
        if halves && back != self.second {
            self.swap = false;
        }
        self.second = back;
        self.halves = halves;
    }

    // ----- the registers -----------------------------------------------------

    fn register(&self, at: u32) -> u8 {
        let at = at as usize;
        match at {
            0x00 => self.lights,
            // The drive has done with being reset.
            0x01 => 1,
            0x02 => self.protect,
            0x03 => self.priority << 3 | u8::from(self.halves) << 2 | u8::from(self.given()) << 1 | u8::from(self.returned()),
            0x0C => (self.stopwatch >> 8) as u8,
            0x0D => self.stopwatch as u8,
            0x0E | 0x0F => self.flags[at & 1],
            0x10..=0x1F => self.command[at & 0xF],
            0x20..=0x2F => self.status[at & 0xF],
            0x30 => 0,
            0x31 => self.timer,
            0x32 => 0,
            0x33 => self.mask,
            // The disc in the drive is one of data, were there one.
            0x36 => 1,
            0x37 => u8::from(self.listening) << 2,
            0x38..=0x41 => self.drive_says[at - 0x38],
            0x42..=0x4B => self.drive_told[at - 0x42],
            0x4C => 0,
            0x4D => self.font_color,
            0x4E => (self.font_bits >> 8) as u8,
            0x4F => self.font_bits as u8,
            0x50..=0x57 => {
                // Four of the font's dots to a word, each in the color for
                // a dot that is set or one that isn't.
                let four = self.font_bits >> (12 - (at as u16 - 0x50) / 2 * 4) & 0xF;
                let two = if at & 1 == 0 { four >> 2 } else { four & 3 };
                let color = |set: u16| if set != 0 { self.font_color >> 4 } else { self.font_color & 0xF };
                color(two & 2) << 4 | color(two & 1)
            }
            0x58 => self.other[at] & 0x7F | u8::from(self.drawing != 0) << 7,
            _ => self.other[at],
        }
    }

    /// A byte to a register. `alone` when it came by itself and not as
    /// half of a word: a register with one byte to write takes a byte on
    /// either half.
    fn write_register(&mut self, at: u32, value: u8, alone: bool) {
        let at = if alone && matches!(at, 0x02 | 0x0E | 0x30 | 0x4C) { at | 1 } else { at } as usize;
        match at {
            0x00 => self.lights = value & 3,
            0x01 => {
                if value & 1 == 0 {
                    self.drive_reset();
                }
            }
            0x03 => self.arrange(value),
            0x0C | 0x0D => self.stopwatch = 0,
            0x0F => self.flags[1] = value,
            0x20..=0x2F => self.status[at & 0xF] = value,
            0x31 => {
                self.timer = value;
                self.timer_left = value;
            }
            0x33 => self.mask = value & 0x7E,
            0x37 => self.listening = value & 4 != 0,
            0x42..=0x4B => {
                self.drive_told[at - 0x42] = value & 0xF;
                // The tenth digit sends them.
                if at == 0x4B {
                    self.drive_answers();
                }
            }
            0x4D => self.font_color = value,
            0x4E => self.font_bits = self.font_bits & 0xFF | u16::from(value) << 8,
            0x4F => self.font_bits = self.font_bits & 0xFF00 | u16::from(value),
            // The last register of a drawing starts it.
            0x67 => {
                self.other[at] = value;
                let size = |at: usize, bits: u32| u32::from(u16::from_be_bytes([self.other[at], self.other[at + 1]])) & bits;
                self.drawing = size(0x62, 0x1FF) * size(0x64, 0xFF) * DOT / TICK as u32 + 1;
            }
            0x02 | 0x0E | 0x10..=0x1F | 0x30 | 0x32 | 0x36 | 0x38..=0x41 | 0x4C | 0x50..=0x57 => {}
            _ => self.other[at] = value,
        }
    }

    // ----- the processor's bus -----------------------------------------------

    fn byte(&mut self, addr: u32) -> u8 {
        if self.blocked {
            return 0;
        }
        let addr = addr & 0xFF_FFFF;
        match addr >> 16 {
            0x00..=0x07 => self.program[addr as usize],
            0x08..=0x0B if self.halves => {
                let (at, shift) = self.dot(addr);
                self.word[at] >> shift & 0xF
            }
            0x08..=0x0B if !self.own => {
                self.blocked = true;
                0
            }
            0x08..=0x0D => self.own_at(addr).map_or(0, |at| self.word[at]),
            0xFE => self.backup[(addr >> 1) as usize & (BACKUP - 1)],
            0xFF if addr & 0x8000 != 0 => self.register(addr & 0x1FF),
            _ => 0,
        }
    }

    fn write(&mut self, addr: u32, value: u8, alone: bool) {
        if self.blocked {
            return;
        }
        let addr = addr & 0xFF_FFFF;
        match addr >> 16 {
            0x00..=0x07 => {
                if addr >= u32::from(self.protect) << 9 {
                    self.program[addr as usize] = value;
                }
            }
            0x08..=0x0B if self.halves => self.write_dot(addr, value),
            0x08..=0x0B if !self.own => self.blocked = true,
            0x08..=0x0D => {
                if let Some(at) = self.own_at(addr) {
                    self.word[at] = value;
                }
            }
            0xFE if addr & 1 != 0 => self.backup[(addr >> 1) as usize & (BACKUP - 1)] = value,
            0xFF if addr & 0x8000 != 0 => self.write_register(addr & 0x1FF, value, alone),
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u64(self.now);
        w.u64(self.answered);
        w.u64(self.next_tick);
        w.bytes(&self.program);
        w.bytes(&self.word);
        w.bytes(&self.backup);
        w.u32(self.drawing);
        for flag in [self.running, self.held, self.reset_due, self.halves, self.own, self.second, self.swap, self.listening] {
            w.bool(flag);
        }
        for byte in [self.protect, self.bank, self.priority, self.pending, self.mask, self.timer, self.timer_left, self.font_color, self.lights] {
            w.u8(byte);
        }
        for word in [self.hint, self.stopwatch, self.font_bits, self.drive_count] {
            w.u16(word);
        }
        w.bytes(&self.flags);
        w.bytes(&self.command);
        w.bytes(&self.status);
        w.bytes(&self.drive_says);
        w.bytes(&self.drive_told);
        w.bytes(&self.other);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.now = r.u64()?;
        self.answered = r.u64()?.min(self.now);
        // Never so far behind that the counts due would hold the app.
        self.next_tick = r.u64()?.max(self.now.saturating_sub(TICK));
        r.bytes_into(&mut self.program)?;
        r.bytes_into(&mut self.word)?;
        r.bytes_into(&mut self.backup)?;
        self.drawing = r.u32()?.min(0x1FF * 0xFF * DOT);
        for flag in [&mut self.running, &mut self.held, &mut self.reset_due, &mut self.halves, &mut self.own, &mut self.second, &mut self.swap, &mut self.listening] {
            *flag = r.bool()?;
        }
        for byte in [&mut self.protect, &mut self.bank, &mut self.priority, &mut self.pending, &mut self.mask, &mut self.timer, &mut self.timer_left, &mut self.font_color, &mut self.lights] {
            *byte = r.u8()?;
        }
        for word in [&mut self.hint, &mut self.stopwatch, &mut self.font_bits, &mut self.drive_count] {
            *word = r.u16()?;
        }
        self.bank &= 3;
        self.priority &= 3;
        self.pending &= 0x7E;
        self.mask &= 0x7E;
        self.stopwatch &= 0xFFF;
        r.bytes_into(&mut self.flags)?;
        r.bytes_into(&mut self.command)?;
        r.bytes_into(&mut self.status)?;
        r.bytes_into(&mut self.drive_says)?;
        r.bytes_into(&mut self.drive_told)?;
        r.bytes_into(&mut self.other)?;
        self.blocked = false;
        Ok(())
    }
}

impl m68k::Bus for Sub {
    fn read_word(&mut self, addr: u32, _fc: u8) -> u16 {
        self.now += 4;
        u16::from_be_bytes([self.byte(addr), self.byte(addr | 1)])
    }

    fn read_byte(&mut self, addr: u32, _fc: u8) -> u8 {
        self.now += 4;
        self.byte(addr)
    }

    fn write_word(&mut self, addr: u32, _fc: u8, value: u16) {
        self.now += 4;
        let [high, low] = value.to_be_bytes();
        self.write(addr, high, false);
        self.write(addr | 1, low, false);
    }

    fn write_byte(&mut self, addr: u32, _fc: u8, value: u8) {
        self.now += 4;
        self.write(addr, value, true);
    }

    fn test_and_set(&mut self, addr: u32, _fc: u8) -> u8 {
        self.now += 10;
        let value = self.byte(addr);
        self.write(addr, value | 0x80, true);
        value
    }

    fn idle(&mut self, cycles: u32) {
        self.now += u64::from(cycles);
    }

    fn acknowledge(&mut self, level: u8) -> Option<u8> {
        self.now += 4;
        self.pending &= !(1 << level);
        if level == CONSOLE {
            self.answered = self.now;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_halves_are_the_even_and_the_odd_words_of_the_whole() {
        let mut sub = Sub::new();
        for (i, pair) in sub.word.chunks_mut(2).enumerate() {
            pair.copy_from_slice(&(i as u16).to_be_bytes());
        }
        // Whole, and the console's.
        assert_eq!(sub.console_at(0x20_0006), Some(6));
        assert_eq!(sub.console_at(0x23_FFFF), Some(0x3_FFFF));
        // In halves, the console has the first and this side the second.
        sub.arrange(4);
        let word = |sub: &Sub, at: usize| u16::from_be_bytes([sub.word[at], sub.word[at + 1]]);
        assert_eq!(word(&sub, sub.console_at(0x20_0006).unwrap()), 6);
        let own = |sub: &Sub| sub.own_at(0x0C_0006).map(|at| word(sub, at));
        assert_eq!(own(&sub), Some(7));
        // Swapped.
        sub.arrange(5);
        assert_eq!(word(&sub, sub.console_at(0x20_0006).unwrap()), 7);
        assert_eq!(own(&sub), Some(6));
        assert_eq!(sub.own_at(0x08_0000), None);
    }

    #[test]
    fn a_dot_is_half_a_byte_and_meets_what_is_there_as_it_is_told() {
        let mut sub = Sub::new();
        sub.arrange(4);
        sub.write(0x08_0000, 0xA, true);
        sub.write(0x08_0001, 0x5, true);
        assert_eq!((sub.byte(0x0C_0000), sub.byte(0x08_0000), sub.byte(0x08_0001)), (0xA5, 0xA, 0x5));
        // Under: only where nothing is.
        sub.arrange(4 | 1 << 3);
        sub.write(0x08_0001, 0x7, true);
        sub.write(0x08_0002, 0x7, true);
        assert_eq!((sub.byte(0x0C_0000), sub.byte(0x0C_0001)), (0xA5, 0x70));
        // Over: only what is something.
        sub.arrange(4 | 2 << 3);
        sub.write(0x08_0000, 0, true);
        sub.write(0x08_0001, 0x3, true);
        assert_eq!(sub.byte(0x0C_0000), 0xA3);
    }

    #[test]
    fn the_tiled_view_goes_down_the_columns_of_a_picture() {
        // The second tile of the view is the one under the first: eight
        // lines down, each line 256 bytes on.
        assert_eq!(tiled(0), 0);
        assert_eq!(tiled(4), 0x100);
        assert_eq!(tiled(0x20), 0x800);
        // 32 tiles down, the next column begins: four bytes across.
        assert_eq!(tiled(0x400), 4);
        // Every part stays inside its own share of the half.
        for (from, to) in [(0, 0x1_0000), (0x1_0000, 0x1_8000), (0x1_8000, 0x1_C000), (0x1_C000, 0x1_E000), (0x1_E000, 0x2_0000)] {
            let mut seen = vec![false; (to - from) as usize];
            for at in from..to {
                let lies = tiled(at);
                assert!((from..to).contains(&lies), "{at:X} at {lies:X}");
                assert!(!std::mem::replace(&mut seen[(lies - from) as usize], true), "{at:X}");
            }
        }
    }

    #[test]
    fn the_fonts_dots_come_back_in_two_colors() {
        let mut sub = Sub::new();
        sub.write(0xFF_804C, 0xE1, true);
        sub.write(0xFF_804E, 0xA0, false);
        sub.write(0xFF_804F, 0x03, false);
        let word = |sub: &mut Sub, at: u32| u16::from_be_bytes([sub.byte(at), sub.byte(at + 1)]);
        assert_eq!([0x50, 0x52, 0x54, 0x56].map(|at| word(&mut sub, 0xFF_8000 + at)), [0xE1E1, 0x1111, 0x1111, 0x11EE]);
    }

    #[test]
    fn the_timer_asks_every_one_count_more_than_it_is_set_to_while_it_is_let() {
        let mut sub = Sub::new();
        // A byte on the other half is still the timer's.
        sub.write(0xFF_8030, 3, true);
        for _ in 0..4 {
            sub.tick();
        }
        assert_eq!(sub.level(), 0, "not while the processor has it off");
        sub.write(0xFF_8033, 1 << TIMER, true);
        for _ in 0..3 {
            sub.tick();
        }
        assert_eq!(sub.level(), 0);
        sub.tick();
        assert_eq!(sub.level(), TIMER);
        m68k::Bus::acknowledge(&mut sub, TIMER);
        assert_eq!((sub.level(), sub.stopwatch), (0, 8));
    }

    #[test]
    fn the_memorys_two_bits_are_as_a_console_has_them() {
        let mut sub = Sub::new();
        let bits = |sub: &Sub| (sub.given(), sub.returned());
        // Whole: given over by the console, and given back.
        assert_eq!(bits(&sub), (false, true));
        sub.own = true;
        assert_eq!(bits(&sub), (true, false));
        sub.arrange(0);
        assert_eq!(bits(&sub), (true, false), "a 0 doesn't give it back");
        sub.arrange(1);
        assert_eq!(bits(&sub), (false, true));
        // In halves: a swap asked for stays asked for until the bit changes.
        sub.arrange(4);
        sub.swap = true;
        sub.arrange(4);
        assert_eq!(bits(&sub), (true, false));
        sub.arrange(5);
        assert_eq!(bits(&sub), (false, true));
        // Whole again, it is with whoever had it whole last, whichever
        // half was whose.
        sub.arrange(4);
        sub.arrange(0);
        assert_eq!(bits(&sub), (false, true));
        // Given over while in halves, it is this side's once whole.
        sub.arrange(4);
        sub.own = true;
        sub.arrange(0);
        assert_eq!(bits(&sub), (true, false));
    }
}
