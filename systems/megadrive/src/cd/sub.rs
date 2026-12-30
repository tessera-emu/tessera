//! What the Sega CD's own 68000 is wired to: its 512 KB, the 256 KB it
//! shares with the console, the memory that keeps saves, and the gate
//! array's registers as that processor has them.
//!
//! Time here is that processor's own clock, 12.5 MHz, counted in its
//! cycles. The gate array counts once in every 384 of them, and its timer,
//! its stopwatch and the drive all go by that count.

use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::m68k;

use super::cdc::{self, Cdc};
use super::drive::Drive;
use super::pcm::Pcm;
use super::stamps::Stamps;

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
/// Counts from the drive's answer to the disc controller having the
/// sector: about half a thousandth of a second. BlastEm's authors measured
/// the two interrupts on a Mega-CD 2 and its source gives the answer 125,912
/// of the drive's clocks into a sector and the decoding 134,152. With both
/// at once the BIOS hands a sector over before it has dealt with what the
/// drive said. *Radical Rex* needs the order: its own reader takes one
/// sector of a long load, the game's way of trying again is broken, and it
/// starts only because every one of those tries fails and the whole load
/// is done again.
const DECODED_AFTER: u16 = 16;
/// Bytes the disc controller puts into memory in one count: a word in six
/// of the processor's cycles. Not measured. *mcd-verificator* shows only
/// that it is under 0.6 bytes a cycle, and fast enough for a sector in a
/// frame of the picture.
const MOVED: u32 = 128;

/// The end of the memory on the battery as the BIOS leaves it when it has
/// made it ready for saves: empty, with 125 blocks free, counted four
/// times over. A console comes this way, and games refuse to start on
/// memory that isn't.
/// The most writes that wait for the console at once: an instruction
/// writes four bytes at most.
const MOST_LATE: usize = 8;

const READY_FOR_SAVES: [u8; 64] = *b"___________\0\0\0\0\x40\0\x7D\0\x7D\0\x7D\0\x7D\0\0\0\0\0\0\0\0SEGA_CD_ROM\0\x01\0\0\0RAM_CARTRIDGE___";

/// Memory of `size` bytes as the BIOS leaves it ready for saves: the
/// console's own, or a cartridge's. All but three of its blocks of 64
/// bytes are free.
pub fn ready_for_saves(size: usize) -> Vec<u8> {
    let mut memory = vec![0; size];
    let end = &mut memory[size - 64..];
    end.copy_from_slice(&READY_FOR_SAVES);
    let free = ((size / 64 - 3) as u16).to_be_bytes();
    for count in end[0x10..0x18].as_chunks_mut::<2>().0 {
        *count = free;
    }
    memory
}

/// The interrupts, by level.
const GRAPHICS: u8 = 1;
pub const CONSOLE: u8 = 2;
const TIMER: u8 = 3;
const DRIVE: u8 = 4;
const DISC: u8 = 5;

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
    /// The drive, and counts since it last answered.
    pub drive: Drive,
    drive_count: u16,
    /// Whether the drive read a sector with its last answer.
    read: bool,
    pub cdc: Cdc,
    /// The sound chip, which makes a sample at every count, and the
    /// graphics chip.
    pub pcm: Pcm,
    stamps: Stamps,
    /// The registers of what isn't here yet, kept as they were written.
    other: [u8; 0x200],
    /// The instruction now running reached for shared memory the console
    /// has. Nothing more it does counts, and it runs again from its start
    /// once the memory comes over.
    pub blocked: bool,
    /// How far the console has got, on this side's clock. An instruction
    /// is run whole, so its last write can come after that.
    pub until: u64,
    /// Writes to what the console reads that came after its time: when,
    /// where and what. They land once the console gets there, so it
    /// never sees one early. *MegaRace* asks for the halves to be swapped
    /// in a loop that goes round once more if the answer is early by a
    /// few cycles, and then waits for a second answer that never comes.
    late: Vec<(u64, u8, u8)>,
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
            drive: Drive::new(),
            drive_count: 0,
            read: false,
            cdc: Cdc::new(),
            pcm: Pcm::new(),
            stamps: Stamps::default(),
            other: [0; 0x200],
            blocked: false,
            until: u64::MAX,
            late: Vec::new(),
        };
        sub.other[0x34] = 0x40;
        sub.backup[BACKUP - 64..].copy_from_slice(&READY_FOR_SAVES);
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
        // The graphics chip has the shared memory only when it is whole
        // and this side's.
        if self.stamps.drawing {
            let word = (!self.halves && self.own).then_some(&mut self.word[..]);
            if self.stamps.run(TICK as u32, word, self.priority) {
                self.raise(GRAPHICS);
            }
        }
        self.pcm.tick();
        self.cdc.tick();
        if self.cdc.moving() {
            self.move_data();
        }
        self.drive_count += 1;
        if self.drive_count >= DRIVE_EVERY {
            self.drive_count = 0;
            self.read = self.drive.frame().is_some();
            if self.drive.listening {
                self.raise(DRIVE);
            }
        } else if self.drive_count == DECODED_AFTER {
            self.cdc.decode(self.read.then(|| self.drive.sector()));
        }
        self.disc_interrupt();
    }

    /// The disc controller's interrupt, if its line has just gone up.
    pub fn disc_interrupt(&mut self) {
        if self.cdc.edge() {
            self.raise(DISC);
        }
    }

    /// The disc controller puts a count's worth of data into memory. It
    /// waits while the memory it is filling is the console's to use.
    fn move_data(&mut self) {
        let mut moved = 0;
        while moved < MOVED && self.cdc.moving() {
            let at = self.cdc.counter;
            moved += match self.cdc.to {
                cdc::TO_WORD if self.halves || self.own => {
                    for i in 0..2 {
                        let place = if self.halves { in_half(at & 0x1_FFFE | i, !self.second) } else { (at & 0x3_FFFE | i) as usize };
                        self.word[place] = self.cdc.take();
                    }
                    2
                }
                // Even where the processor itself may not write.
                cdc::TO_PROGRAM if !self.held => {
                    for i in 0..2 {
                        self.program[(at & 0x7_FFFE | i) as usize] = self.cdc.take();
                    }
                    2
                }
                // Here the count goes up by two for each byte.
                cdc::TO_SOUND => {
                    let byte = self.cdc.take();
                    self.pcm.put((at >> 1) as u16, byte);
                    1
                }
                _ => break,
            };
            self.cdc.counter = (at + 2) & 0x7_FFFF;
        }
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

    fn register(&mut self, at: u32) -> u8 {
        let at = at as usize;
        match at {
            0x04 => self.cdc.flags(),
            0x05 => self.cdc.select,
            0x07 => {
                let value = self.cdc.read();
                self.disc_interrupt();
                value
            }
            // The low half of the word is read last, and takes it.
            0x08 => (self.cdc.waiting() >> 8) as u8,
            0x09 => {
                let value = self.cdc.waiting() as u8;
                self.cdc.taken(cdc::TO_SUB);
                self.disc_interrupt();
                value
            }
            0x0A => (self.cdc.counter >> 11) as u8,
            0x0B => (self.cdc.counter >> 3) as u8,
            0x34 => u8::from(self.drive.fading()) << 7,
            0x35 => 0,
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
            0x36 => u8::from(self.drive.data()),
            0x37 => u8::from(self.drive.listening) << 2,
            0x38..=0x41 => self.drive.says[at - 0x38],
            0x42..=0x4B => self.drive.told[at - 0x42],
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
            0x58..=0x67 => self.stamps.read(at),
            _ => self.other[at],
        }
    }

    /// A byte to a register. `alone` when it came by itself and not as
    /// half of a word: a register with one byte to write takes a byte on
    /// either half.
    fn write_register(&mut self, at: u32, value: u8, alone: bool) {
        let at = if alone && matches!(at, 0x02 | 0x0E | 0x30 | 0x4C) { at | 1 } else { at } as usize;
        // What the console reads, written after its time, waits for it.
        // A write lands in the middle of its four cycles, as the console's
        // do: with the end, *mcd-verificator* counts 70 turns of a loop
        // where a console gives 71 to 73.
        let when = self.now.saturating_sub(2);
        if when > self.until && matches!(at, 0x03 | 0x0F | 0x20..=0x2F) && self.late.len() < MOST_LATE {
            self.late.push((when, at as u8, value));
            return;
        }
        self.set_register(at, value, alone);
    }

    /// The console has got to `until`: the writes it was behind for land.
    pub fn console_at_time(&mut self, until: u64) {
        self.until = until;
        if self.late.is_empty() {
            return;
        }
        let late = std::mem::take(&mut self.late);
        for (when, at, value) in late {
            if when <= until {
                self.set_register(at as usize, value, false);
            } else {
                self.late.push((when, at, value));
            }
        }
    }

    fn set_register(&mut self, at: usize, value: u8, alone: bool) {
        match at {
            0x00 => self.lights = value & 3,
            0x01 => {
                if value & 1 == 0 {
                    self.drive.reset();
                }
            }
            0x04 => self.cdc.send_to(value),
            0x05 => self.cdc.select = value & 0x1F,
            0x07 => {
                self.cdc.write(value);
                self.disc_interrupt();
            }
            // A write there takes the waiting word as a read does.
            0x09 => {
                self.cdc.taken(cdc::TO_SUB);
                self.disc_interrupt();
            }
            // Where the data lands, in eights. A byte by itself is put in
            // both halves.
            0x0A | 0x0B => {
                let was = (self.cdc.counter >> 3) as u16;
                let now = match (alone, at) {
                    (true, _) => u16::from(value) * 0x101,
                    (false, 0x0A) => was & 0xFF | u16::from(value) << 8,
                    _ => was & 0xFF00 | u16::from(value),
                };
                self.cdc.counter = u32::from(now) << 3;
            }
            0x34 | 0x35 => {
                self.other[at] = value;
                self.drive.fade_to(u16::from_be_bytes([self.other[0x34], self.other[0x35]]));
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
            0x37 => self.drive.listening = value & 4 != 0,
            0x42..=0x4B => {
                self.drive.told[at - 0x42] = value & 0xF;
                // The tenth digit sends them.
                if at == 0x4B {
                    self.drive.tell();
                }
            }
            0x4D => self.font_color = value,
            0x4E => self.font_bits = self.font_bits & 0xFF | u16::from(value) << 8,
            0x4F => self.font_bits = self.font_bits & 0xFF00 | u16::from(value),
            0x58..=0x67 => self.stamps.write(at, value),
            0x02 | 0x06 | 0x08 | 0x0E | 0x10..=0x1F | 0x30 | 0x32 | 0x36 | 0x38..=0x41 | 0x4C | 0x50..=0x57 => {}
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
            0xFF => self.pcm.read((addr >> 1) as u16 & 0x1FFF),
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
            // The sound chip is on the low half of the bus.
            0xFF if addr & 1 != 0 => self.pcm.write((addr >> 1) as u16 & 0x1FFF, value),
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
        for flag in [self.running, self.held, self.reset_due, self.halves, self.own, self.second, self.swap] {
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
        w.bytes(&self.other);
        self.pcm.save_state(w);
        self.stamps.save_state(w);
        self.drive.save_state(w);
        self.cdc.save_state(w);
        w.bool(self.read);
        w.u8(self.late.len() as u8);
        for (when, at, value) in &self.late {
            w.u64(*when);
            w.u8(*at);
            w.u8(*value);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.now = r.u64()?;
        self.answered = r.u64()?.min(self.now);
        // Never so far behind that the counts due would hold the app.
        self.next_tick = r.u64()?.max(self.now.saturating_sub(TICK));
        r.bytes_into(&mut self.program)?;
        r.bytes_into(&mut self.word)?;
        r.bytes_into(&mut self.backup)?;
        for flag in [&mut self.running, &mut self.held, &mut self.reset_due, &mut self.halves, &mut self.own, &mut self.second, &mut self.swap] {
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
        r.bytes_into(&mut self.other)?;
        self.pcm.load_state(r)?;
        self.stamps.load_state(r)?;
        self.drive.load_state(r)?;
        self.cdc.load_state(r)?;
        self.read = r.bool()?;
        self.late.clear();
        for _ in 0..r.u8()? {
            let late = (r.u64()?, r.u8()?, r.u8()?);
            if self.late.len() < MOST_LATE && matches!(late.1, 0x03 | 0x0F | 0x20..=0x2F) {
                self.late.push(late);
            }
        }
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
    use super::super::drive::tests::Made;
    use super::*;

    /// A drive's frames worth of the gate array's counts.
    fn frames(sub: &mut Sub, n: u32) {
        for _ in 0..n * u32::from(DRIVE_EVERY) {
            sub.tick();
        }
    }

    /// Ten digits to the drive, the last of which sends them.
    fn tell(sub: &mut Sub, digits: [u8; 8]) {
        for (i, digit) in digits.into_iter().chain([0, 0]).enumerate() {
            sub.write(0xFF_8042 + i as u32, digit, true);
        }
    }

    /// With the disc of the drive's tests in, and the second sector of it
    /// asked for with the disc controller writing what it decodes.
    fn reading() -> Sub {
        let mut sub = Sub::new();
        sub.drive.insert(Some(Box::new(Made::new())));
        sub.write(0xFF_8033, 1 << DISC, true);
        for (register, value) in [(1, 0x62), (10, 0x84), (11, 0x40)] {
            sub.write(0xFF_8005, register, true);
            sub.write(0xFF_8007, value, true);
        }
        frames(&mut sub, 110);
        tell(&mut sub, [3, 0, 0, 0, 0, 2, 0, 1]);
        sub
    }

    #[test]
    fn a_sector_goes_from_the_disc_into_the_shared_memory() {
        let mut sub = reading();
        sub.own = true;
        // Each sector interrupts as it comes. The fourth is the one asked
        // for: the drive starts three short of it.
        let mut sectors = 0;
        let mut head = [0; 4];
        for _ in 0..200 {
            frames(&mut sub, 1);
            if sub.level() != DISC {
                continue;
            }
            m68k::Bus::acknowledge(&mut sub, DISC);
            sectors += 1;
            sub.write(0xFF_8005, 4, true);
            head = [(); 4].map(|_| sub.byte(0xFF_8007));
            if head == [0x00, 0x02, 0x01, 0x01] {
                break;
            }
        }
        assert_eq!((sectors, head), (4, [0x00, 0x02, 0x01, 0x01]));
        let at = [sub.byte(0xFF_8007), sub.byte(0xFF_8007)];
        // The sector has been seen: until that is said, the end of the
        // transfer couldn't interrupt.
        sub.write(0xFF_8005, 15, true);
        sub.byte(0xFF_8007);
        // The header and twelve bytes of data, to 0x100 of the memory.
        sub.write(0xFF_8004, cdc::TO_WORD, true);
        sub.write(0xFF_800A, 0x00, false);
        sub.write(0xFF_800B, 0x20, false);
        sub.write(0xFF_8005, 2, true);
        for value in [15, 0, at[0], at[1], 0, 0] {
            sub.write(0xFF_8007, value, true);
        }
        assert_eq!(sub.byte(0xFF_8004), cdc::TO_WORD);
        sub.tick();
        assert_eq!(&sub.word[0x100..0x110], &[0x00, 0x02, 0x01, 0x01, 0, 0, 0, 1, b'S', b'E', b'G', b'A', 0, 0, 0, 0]);
        assert_eq!((sub.byte(0xFF_8004), sub.level()), (0x80 | cdc::TO_WORD, DISC), "ended, with an interrupt");
        assert_eq!([sub.byte(0xFF_800A), sub.byte(0xFF_800B)], [0x00, 0x22], "and the place has moved on");
    }

    #[test]
    fn the_graphics_chip_takes_its_time_and_interrupts() {
        let mut sub = Sub::new();
        sub.write(0xFF_8033, 1 << GRAPHICS, true);
        // Sixteen dots across and three lines: 148 cycles a line, and so
        // done in the second count.
        for (at, value) in [(0x63, 16), (0x65, 3), (0x66, 0x40), (0x67, 0x00)] {
            sub.write(0xFF_8000 + at, value, false);
        }
        assert_eq!(sub.byte(0xFF_8058), 0x80, "drawing");
        sub.tick();
        assert_eq!((sub.byte(0xFF_8058), sub.byte(0xFF_8065), sub.level()), (0x80, 1, 0), "two lines in a count");
        sub.tick();
        assert_eq!((sub.byte(0xFF_8058), sub.byte(0xFF_8065), sub.level()), (0x00, 0, GRAPHICS));
        // The place of the lines' starts has moved on with them.
        assert_eq!([sub.byte(0xFF_8066), sub.byte(0xFF_8067)], [0x40, 0x06]);
    }

    #[test]
    fn the_sound_chip_is_on_the_odd_bytes() {
        let mut sub = Sub::new();
        // The third bank, and a byte into it; the even byte beside it is
        // nothing of the chip's.
        sub.write(0xFF_000F, 0x03, true);
        sub.write(0xFF_2000, 0x11, true);
        sub.write(0xFF_2001, 0x55, true);
        assert_eq!(sub.byte(0xFF_2001), 0x55);
        sub.write(0xFF_000F, 0x02, true);
        assert_eq!(sub.byte(0xFF_2001), 0x00);
        // The disc controller's data lands in the bank that shows.
        sub.pcm.put(1, 0x66);
        assert_eq!(sub.byte(0xFF_2003), 0x66);
    }

    #[test]
    fn the_disc_controller_waits_for_memory_the_console_has() {
        let mut sub = reading();
        frames(&mut sub, 60);
        sub.write(0xFF_8004, cdc::TO_WORD, true);
        sub.write(0xFF_8005, 2, true);
        for value in [15, 0, 0, 0, 0] {
            sub.write(0xFF_8007, value, true);
        }
        sub.word[..16].fill(0xAA);
        sub.tick();
        assert_eq!((sub.word[0], sub.cdc.moving()), (0xAA, true));
        sub.own = true;
        sub.tick();
        assert!(sub.word[..16] != [0xAA; 16] && !sub.cdc.moving());
    }

    #[test]
    fn a_state_keeps_the_drive_and_what_it_was_playing() {
        let mut sub = reading();
        // 00:17:28, in the second track, which is sound.
        tell(&mut sub, [3, 0, 0, 0, 1, 7, 2, 8]);
        frames(&mut sub, 60);
        assert!(!sub.drive.data());
        let state = |sub: &Sub| {
            let mut w = StateWriter::new();
            sub.save_state(&mut w);
            w.into_bytes()
        };
        let kept = state(&sub);
        let mut other = Sub::new();
        other.drive.insert(Some(Box::new(Made::new())));
        other.load_state(&mut StateReader::new(&kept)).unwrap();
        for sub in [&mut sub, &mut other] {
            frames(sub, 20);
        }
        let (a, b) = (state(&sub), state(&other));
        assert_eq!(a.iter().zip(&b).position(|(a, b)| a != b), None, "of {} and {}", a.len(), b.len());
        let mut heard = [[0.0; 512]; 2];
        sub.drive.mix(&mut heard[0], 1.0, 1.0);
        other.drive.mix(&mut heard[1], 1.0, 1.0);
        assert!(heard[0] == heard[1] && heard[0][0] != 0.0);
    }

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
