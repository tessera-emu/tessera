//! The Sega CD, in the console's expansion port: a second 68000 at
//! 12.5 MHz with 512 KB of its own, 256 KB the two processors share, and
//! the gate array between them, the drive and the disc controller. The
//! graphics chip and the sound chip aren't here yet: the graphics chip
//! draws nothing, and of the sound chip there is only its memory. The plan
//! is in `docs/systems/segacd/plan.md`.
//!
//! The console leads. This side is run up to the console's clock whenever
//! the console touches something both can see (the gate array, or shared
//! memory that isn't all its own) and once in every line of the picture, so
//! each sees what the other did when it did it. The console's own view of
//! this side's memory needs no catching up: it has it only while this
//! processor is stopped.

mod cdc;
mod drive;
mod pcm;
mod stamps;
mod sub;

use tessera_core::{Disc, StateError, StateReader, StateWriter};
use tessera_cpu::m68k;

use sub::Sub;
pub use sub::BACKUP;
#[cfg(test)]
pub use drive::tests::Made;

/// The second processor's clock.
const CLOCK: u64 = 12_500_000;
/// Master clocks in a line of the picture: the longest this side is left
/// behind.
const LINE: u64 = 3420;
/// The console's memory map has the BIOS in the first 128 KB of every
/// 256 KB below 2 MB, and this side's memory in the second.
const WINDOW: u32 = 0x2_0000;
/// From here to 4 MB is the shared memory.
const SHARED: u32 = 0x20_0000;
/// The memory cartridge Sega sold: 128 KB, which its size code says as
/// 8 KB doubled four times.
pub const MORE: usize = 0x2_0000;
const MORE_CODE: u16 = 4;
/// The disc's samples in a second: 588 for each of the drive's frames,
/// which the gate array counts off this side's clock.
const DISC_RATE: f64 = CLOCK as f64 * 588.0 / (384.0 * 434.0);
/// Master clocks to one of the console's samples of sound.
const SAMPLE: f64 = 1008.0;
/// How loud the disc is beside the console's own sound. Not measured:
/// the mix is step 3's.
const DISC_LEVEL: f32 = 0.5;
/// The sound chip's samples in a second: one to a count of the gate array.
const CHIP_RATE: f64 = CLOCK as f64 / 384.0;
/// How loud the sound chip is, which isn't measured either, and how far
/// its low-pass filter moves toward each of the console's samples: a
/// corner near 8 kHz.
const CHIP_LEVEL: f32 = 0.5;
const CHIP_SMOOTH: f32 = 0.61;

#[derive(Clone)]
pub struct Cd {
    cpu: m68k::Cpu,
    sub: Sub,
    /// Master clocks in a second: the console's crystal.
    rate: u64,
    /// The console's clock now, as it last said.
    now: u64,
    /// The master clock this side has been run to, and when it is run next
    /// whatever happens.
    clock: u64,
    next: u64,
    /// What is left over of a cycle of this side's clock, and the cycle its
    /// processor is to reach.
    part: u64,
    target: u64,
    /// The processor is waiting for shared memory the console has.
    waiting: bool,
    /// The memory cartridge: what it holds, whether it is in the slot,
    /// and whether it takes writes.
    more: Vec<u8>,
    more_in: bool,
    more_open: bool,
}

impl Cd {
    /// Beside a console whose crystal gives `rate` master clocks a second.
    pub fn new(rate: u64) -> Cd {
        Cd { cpu: m68k::Cpu::default(), sub: Sub::new(), rate, now: 0, clock: 0, next: LINE, part: 0, target: 0, waiting: false, more: sub::ready_for_saves(MORE), more_in: true, more_open: false }
    }

    /// The power goes off and on. The memory on the battery stays, and
    /// the disc.
    pub fn power(&mut self) {
        let backup = std::mem::take(&mut self.sub.backup);
        let more = std::mem::take(&mut self.more);
        let more_in = self.more_in;
        let disc = self.sub.drive.take();
        *self = Cd::new(self.rate);
        self.sub.backup = backup;
        (self.more, self.more_in) = (more, more_in);
        self.sub.drive.insert(disc);
    }

    /// The second processor's memory, by the name a memory region has:
    /// its program's, or the memory the two processors share, as it is
    /// kept.
    pub fn memory(&self, region: &str) -> Option<&[u8]> {
        match region {
            "prg" => Some(&self.sub.program),
            "word" => Some(&self.sub.word),
            _ => None,
        }
    }

    pub fn memory_mut(&mut self, region: &str) -> Option<&mut [u8]> {
        match region {
            "prg" => Some(&mut self.sub.program),
            "word" => Some(&mut self.sub.word),
            _ => None,
        }
    }

    /// The memory on batteries: the console's, then the cartridge's,
    /// which is kept whether or not it is in the slot.
    pub fn saved(&self) -> Vec<u8> {
        [&self.sub.backup[..], &self.more[..]].concat()
    }

    /// Take a file of both, or of the console's alone.
    pub fn load_saved(&mut self, data: &[u8]) -> Result<(), String> {
        if data.len() != BACKUP && data.len() != BACKUP + MORE {
            return Err(format!("a Sega CD's save is {BACKUP} bytes, or {} with its cartridge's; the file is {}", BACKUP + MORE, data.len()));
        }
        let (backup, more) = data.split_at(BACKUP);
        self.sub.backup.copy_from_slice(backup);
        if !more.is_empty() {
            self.more.copy_from_slice(more);
        }
        Ok(())
    }

    pub fn set_rate(&mut self, rate: u64) {
        self.rate = rate;
    }

    /// Put the memory cartridge in the slot, or take it out.
    pub fn set_memory_cart(&mut self, there: bool) {
        self.more_in = there;
        self.more_open &= there;
    }

    /// The slot, read: the cartridge says its size in the first quarter,
    /// has its memory on the odd bytes of the third, and says in the
    /// fourth whether it takes writes.
    pub fn slot(&self, addr: u32) -> u16 {
        if !self.more_in {
            return 0xFFFF;
        }
        0xFF00
            | match addr >> 20 & 3 {
                0 => MORE_CODE,
                2 => u16::from(self.more[(addr >> 1) as usize & (MORE - 1)]),
                3 => u16::from(self.more_open),
                _ => 0xFF,
            }
    }

    /// A write to the slot's odd byte.
    pub fn write_slot(&mut self, addr: u32, value: u8) {
        if !self.more_in {
            return;
        }
        match addr >> 20 & 3 {
            2 if self.more_open => self.more[(addr >> 1) as usize & (MORE - 1)] = value,
            3 => self.more_open = value & 1 != 0,
            _ => {}
        }
    }

    /// A disc goes into the drive, or the one there comes out. The one
    /// that was there is handed back.
    pub fn insert(&mut self, disc: Option<Box<dyn Disc>>) -> Option<Box<dyn Disc>> {
        self.catch_up();
        self.sub.drive.insert(disc)
    }

    /// The drive's lid is opened, and the disc taken out.
    pub fn open_lid(&mut self) -> Option<Box<dyn Disc>> {
        self.catch_up();
        self.sub.drive.open()
    }

    /// Add the disc's sound to the console's samples, pairs of left and
    /// right.
    pub fn mix(&mut self, out: &mut [f32]) {
        self.sub.drive.mix(out, DISC_RATE * SAMPLE / self.rate as f64, DISC_LEVEL);
        self.sub.pcm.mix(out, CHIP_RATE * SAMPLE / self.rate as f64, CHIP_LEVEL, CHIP_SMOOTH);
    }

    /// The console's clock has moved.
    #[inline]
    pub fn run_to(&mut self, clock: u64) {
        self.now = clock;
        if clock >= self.next {
            self.catch_up();
        }
    }

    /// Run this side up to the console.
    fn catch_up(&mut self) {
        let gone = self.now.saturating_sub(self.clock);
        self.clock += gone;
        self.next = self.clock + LINE;
        self.part += gone * CLOCK;
        self.target += self.part / self.rate;
        self.part %= self.rate;
        let sub = &mut self.sub;
        sub.console_at_time(self.target);
        while sub.now < self.target {
            if !sub.running || sub.held || self.waiting {
                // Only the gate array's count goes on.
                sub.now = self.target.min(sub.next_tick);
            } else if std::mem::take(&mut sub.reset_due) {
                self.cpu.reset(sub);
            } else {
                let level = sub.level();
                if level != 0 {
                    self.cpu.interrupt(sub, level);
                }
                if sub.halves || sub.own {
                    self.cpu.step(sub);
                } else {
                    // The console has all the shared memory. An instruction
                    // that reaches for it waits until it comes over, and
                    // then runs from its start.
                    let (before, at) = (self.cpu.clone(), sub.now);
                    self.cpu.step(sub);
                    if std::mem::take(&mut sub.blocked) {
                        self.cpu = before;
                        sub.now = at;
                        self.waiting = true;
                    }
                }
            }
            while sub.now >= sub.next_tick {
                sub.tick();
            }
        }
    }

    // ----- the console's side of the memory ----------------------------------

    /// Whether the console sees the second processor's memory: only while
    /// that processor isn't running.
    fn open(&self) -> bool {
        !self.sub.running || self.sub.held
    }

    /// Whether the two sides can both be at this part of the shared memory.
    fn both_at(&self) -> bool {
        self.sub.halves || self.sub.own
    }

    /// The low word of the console's horizontal interrupt vector, which
    /// reads from here and not from the BIOS.
    pub fn hint(&self) -> u16 {
        self.sub.hint
    }

    /// A word for the console, or `None` where the BIOS is.
    pub fn word(&mut self, addr: u32) -> Option<u16> {
        if addr & SHARED != 0 {
            if self.both_at() {
                self.catch_up();
            }
            // Memory the other side has reads as nothing.
            let word = &self.sub.word;
            return Some(self.sub.console_at(addr & !1).map_or(0xFFFF, |at| u16::from_be_bytes([word[at], word[at + 1]])));
        }
        if addr & WINDOW == 0 || !self.open() {
            return None;
        }
        let at = (u32::from(self.sub.bank) << 17 | addr & 0x1_FFFE) as usize;
        Some(u16::from_be_bytes([self.sub.program[at], self.sub.program[at + 1]]))
    }

    pub fn write_byte(&mut self, addr: u32, value: u8) {
        if addr & SHARED != 0 {
            if self.both_at() {
                self.catch_up();
            }
            if let Some(at) = self.sub.console_at(addr) {
                self.sub.word[at] = value;
            }
        } else if addr & WINDOW != 0 && self.open() {
            self.sub.program[(u32::from(self.sub.bank) << 17 | addr & 0x1_FFFF) as usize] = value;
        }
    }

    /// Whether a DMA from here gets each word one late: from the shared
    /// memory, it does.
    pub fn hands_late(addr: u32) -> bool {
        addr & SHARED != 0
    }

    // ----- the gate array, as the console has it -----------------------------

    /// The registers at `0xA12000`.
    pub fn register(&mut self, addr: u32) -> u16 {
        self.catch_up();
        let at = addr as usize & 0xFE;
        if at == 0x08 {
            // The disc controller's word, which reading takes.
            let word = self.sub.cdc.waiting();
            self.sub.cdc.taken(cdc::TO_CONSOLE);
            self.sub.disc_interrupt();
            return word;
        }
        let sub = &self.sub;
        let pair = |bytes: &[u8]| u16::from_be_bytes([bytes[at & 0xE], bytes[at & 0xE | 1]]);
        match at {
            0x00 => u16::from(sub.mask >> sub::CONSOLE & 1) << 15 | u16::from(sub.pending >> sub::CONSOLE & 1 != 0 || sub.answered > self.target) << 8 | u16::from(sub.held) << 1 | u16::from(sub.running),
            0x02 => u16::from(sub.protect) << 8 | u16::from(sub.bank) << 6 | u16::from(sub.halves) << 2 | u16::from(sub.given()) << 1 | u16::from(sub.returned()),
            0x04 => u16::from(sub.cdc.flags()) << 8,
            0x06 => sub.hint,
            0x0C => sub.stopwatch,
            0x0E => u16::from_be_bytes(sub.flags),
            0x10..=0x1E => pair(&sub.command),
            0x20..=0x2E => pair(&sub.status),
            _ => 0,
        }
    }

    /// A write to them, of the halves of the word in `mask`.
    pub fn write_register(&mut self, addr: u32, value: u16, mask: u16) {
        self.catch_up();
        let [high, low] = value.to_be_bytes();
        let (upper, lower) = (mask & 0xFF00 != 0, mask & 0xFF != 0);
        let at = addr as usize & 0xFE;
        match at {
            0x00 => {
                // One still waiting, as the console has it, takes this in.
                if upper && high & 1 != 0 && self.sub.answered <= self.target {
                    self.sub.raise(sub::CONSOLE);
                }
                if lower {
                    let run = low & 1 != 0;
                    if run && !self.sub.running {
                        self.sub.reset_due = true;
                        self.waiting = false;
                    }
                    self.sub.running = run;
                    self.sub.held = low & 2 != 0;
                }
            }
            0x02 => {
                if upper {
                    self.sub.protect = high;
                }
                if lower {
                    self.sub.bank = low >> 6;
                    if low & 2 != 0 {
                        // A 1 gives it all to the other side, which the
                        // gate array keeps in mind in halves too.
                        self.sub.own = true;
                        self.waiting = false;
                    } else if self.sub.halves {
                        // In halves, a 0 asks for them to be swapped.
                        self.sub.swap = true;
                    }
                }
            }
            0x06 => self.sub.hint = self.sub.hint & !mask | value & mask,
            // Writing over the disc controller's word takes it, as
            // reading does.
            0x08 => {
                self.sub.cdc.taken(cdc::TO_CONSOLE);
                self.sub.disc_interrupt();
            }
            // One byte to write: it takes a byte on either half.
            0x0E => self.sub.flags[0] = if upper { high } else { low },
            0x10..=0x1E => {
                if upper {
                    self.sub.command[at & 0xE] = high;
                }
                if lower {
                    self.sub.command[at & 0xE | 1] = low;
                }
            }
            _ => {}
        }
    }

    /// The second processor, in a line for a developer.
    pub fn describe(&self) -> String {
        let state = match () {
            _ if !self.sub.running => " (held in reset)",
            _ if self.sub.held => " (stopped by the console)",
            _ if self.waiting => " (waiting for the shared memory)",
            _ if self.cpu.halted => " (halted)",
            _ if self.cpu.stopped => " (stopped until an interrupt)",
            _ => "",
        };
        let memory = match (self.sub.halves, self.sub.own) {
            (true, _) => "in halves",
            (false, false) => "the console's",
            (false, true) => "its own",
        };
        format!("second 68000: {:06X}{state}, shared memory {memory}, interrupts on {:02X}, {}", self.cpu.pc, self.sub.mask, self.sub.drive.describe())
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.section(*b"MDCD", 5);
        self.cpu.save_state(w);
        self.sub.save_state(w);
        for word in [self.now, self.clock, self.next, self.part, self.target] {
            w.u64(word);
        }
        w.bool(self.waiting);
        w.bool(self.more_open);
        w.bytes(&self.more);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let version = r.section(*b"MDCD")?;
        if version != 5 {
            return Err(StateError::UnsupportedVersion { section: *b"MDCD", version });
        }
        self.cpu = m68k::Cpu::load_state(r)?;
        self.sub.load_state(r)?;
        for word in [&mut self.now, &mut self.clock, &mut self.next, &mut self.part, &mut self.target] {
            *word = r.u64()?;
        }
        self.waiting = r.bool()?;
        self.more_open = r.bool()? && self.more_in;
        r.bytes_into(&mut self.more)?;
        // A state that isn't ours mustn't have this side run for hours to
        // catch up.
        self.clock = self.clock.max(self.now.saturating_sub(LINE));
        self.part %= self.rate;
        self.target = self.target.clamp(self.sub.now.saturating_sub(1000), self.sub.now + CLOCK / 50);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u64 = 53_693_175;
    /// A branch to itself.
    const STAY: u16 = 0x60FE;

    /// A Sega CD whose processor is let go into `program`, which the
    /// console put at `0x400` of its memory.
    fn started(program: &[u16]) -> Cd {
        let mut cd = Cd::new(RATE);
        cd.write_register(0xA1_2000, 2, 0xFF);
        let vectors = [0x0000, 0x1000, 0x0000, 0x0400];
        for (at, word) in vectors.iter().enumerate().map(|(i, w)| (i * 2, w)).chain(program.iter().enumerate().map(|(i, w)| (0x400 + i * 2, w))) {
            let [high, low] = word.to_be_bytes();
            cd.write_byte(WINDOW + at as u32, high);
            cd.write_byte(WINDOW + at as u32 + 1, low);
        }
        cd.write_register(0xA1_2000, 1, 0xFF);
        cd
    }

    #[test]
    fn the_memory_cartridge_says_its_size_and_takes_writes_once_opened() {
        let mut cd = Cd::new(RATE);
        // 128 KB, ready for saves with 2,045 blocks free; nothing of the
        // shared memory or the BIOS shows in the slot.
        assert_eq!((cd.slot(0x40_0000), cd.slot(0x7F_FFFE), cd.slot(0x50_0000)), (0xFF04, 0xFF00, 0xFFFF));
        assert_eq!((cd.slot(0x60_0000 + (MORE as u32 - 0x30) * 2), cd.slot(0x60_0000 + (MORE as u32 - 0x2F) * 2)), (0xFF07, 0xFFFD));
        cd.write_slot(0x60_0021, 0x12);
        assert_eq!(cd.slot(0x60_0020), 0xFF00);
        cd.write_slot(0x7F_FFFF, 1);
        cd.write_slot(0x60_0021, 0x12);
        assert_eq!((cd.slot(0x60_0020), cd.slot(0x7F_FFFE), cd.sub.word[0x20]), (0xFF12, 0xFF01, 0));
        // A state keeps it, and so does the save, after the console's own.
        let mut w = StateWriter::new();
        cd.save_state(&mut w);
        let mut other = Cd::new(RATE);
        other.load_state(&mut StateReader::new(&w.into_bytes())).unwrap();
        assert_eq!((other.slot(0x60_0020), other.more_open), (0xFF12, true));
        let saved = cd.saved();
        assert_eq!((saved.len(), saved[BACKUP + 0x10]), (BACKUP + MORE, 0x12));
        // The power off and on closes it and keeps what it holds. Out
        // of the slot, nothing answers, and it is still saved.
        cd.power();
        assert_eq!((cd.slot(0x60_0020), cd.more_open), (0xFF12, false));
        cd.set_memory_cart(false);
        assert_eq!((cd.slot(0x40_0000), cd.slot(0x60_0020), cd.saved()[BACKUP + 0x10]), (0xFFFF, 0xFFFF, 0x12));
        // A save of the console's memory alone leaves the cartridge's.
        cd.load_saved(&[7; BACKUP]).unwrap();
        assert_eq!((cd.saved()[0], cd.saved()[BACKUP + 0x10]), (7, 0x12));
        assert!(cd.load_saved(&[7; 100]).is_err());
    }

    /// The console's clock goes on, without it looking here.
    fn pass(cd: &mut Cd, clocks: u64) {
        let now = cd.now + clocks;
        cd.run_to(now);
    }

    #[test]
    fn the_console_sees_the_other_memory_only_while_its_processor_is_stopped() {
        let mut cd = started(&[STAY]);
        assert_eq!(cd.word(WINDOW + 0x400), None, "running: the BIOS is there");
        cd.write_byte(WINDOW + 0x400, 0);
        cd.write_register(0xA1_2000, 3, 0xFF);
        assert_eq!((cd.register(0xA1_2000) & 3, cd.word(WINDOW + 0x400)), (3, Some(STAY)));
        // The second 128 KB, by the bank.
        cd.write_register(0xA1_2002, 0x40, 0xFF);
        assert_eq!(cd.word(WINDOW + 0x400), Some(0));
        assert_eq!(cd.word(0x400), None);
    }

    #[test]
    fn a_message_is_there_when_it_was_sent_and_not_before() {
        // MOVE.B $FF800E,D0 / BEQ back / MOVE.B D0,$FF800F / stay
        let mut cd = started(&[0x1039, 0x00FF, 0x800E, 0x67F8, 0x13C0, 0x00FF, 0x800F, STAY]);
        pass(&mut cd, 100_000);
        assert_eq!(cd.register(0xA1_200E), 0);
        // A byte on the wrong half is still the console's flags.
        cd.write_register(0xA1_200F, 0x5A5A, 0xFF);
        assert_eq!(cd.register(0xA1_200E), 0x5A00, "the other side has had no time yet");
        // Once round the loop at the most, then the test, the branch not
        // taken and the write: 26, 16, 8 and 20 of its cycles, each 4.3
        // master clocks.
        pass(&mut cd, 400);
        assert_eq!(cd.register(0xA1_200E), 0x5A5A);
    }

    #[test]
    fn the_second_processor_runs_at_its_own_speed_whoever_looks() {
        let run = |looks: u64| {
            let mut cd = started(&[STAY]);
            for _ in 0..looks {
                pass(&mut cd, RATE / looks);
                cd.register(0xA1_2000);
            }
            (cd.sub.now, cd.now * CLOCK / RATE)
        };
        // About a second, all at once, a line at a time and more often: 12.5
        // million cycles, give or take an instruction.
        for looks in [1, 15_700, 1_000_000] {
            let (cycles, due) = run(looks);
            assert!(due > CLOCK * 9 / 10 && cycles.abs_diff(due) < 64, "{looks}: {cycles} of {due}");
        }
    }

    #[test]
    fn it_waits_for_shared_memory_the_console_has_through_an_interrupt_too() {
        // MOVE.B #4,$FF8033 / MOVE #$2000,SR / MOVE.W #$1234,$080000 /
        // MOVE.W $080002,D0 / MOVE.B #1,$FF800F / stay; the interrupt's
        // routine at 0x500 writes 2 there and returns.
        let mut program = vec![0x13FC, 0x0004, 0x00FF, 0x8033, 0x46FC, 0x2000, 0x33FC, 0x1234, 0x0008, 0x0000, 0x3039, 0x0008, 0x0002, 0x13FC, 0x0001, 0x00FF, 0x800F, STAY];
        program.resize(0x80, STAY);
        program.extend([0x13FC, 0x0002, 0x00FF, 0x800F, 0x4E73]);
        let mut cd = started(&program);
        cd.write_register(0xA1_2000, 3, 0xFF);
        for (at, byte) in [0, 0, 5, 0].into_iter().enumerate() {
            cd.write_byte(WINDOW + 0x68 + at as u32, byte);
        }
        cd.write_register(0xA1_2000, 1, 0xFF);
        pass(&mut cd, 100_000);
        assert_eq!((cd.register(0xA1_200E), cd.waiting), (0, true));
        assert_eq!(cd.word(SHARED), Some(0), "the write hasn't landed");
        cd.write_byte(SHARED + 2, 0xAB);
        cd.write_byte(SHARED + 3, 0xCD);
        // The console's interrupt doesn't get it out: it is stopped in the
        // middle of the write, as *mcd-verificator* finds a console's to be.
        cd.write_register(0xA1_2000, 0x0100, 0xFF00);
        pass(&mut cd, 10_000);
        assert_eq!((cd.register(0xA1_200E), cd.waiting, cd.word(SHARED)), (0, true, Some(0)));
        assert_eq!(cd.register(0xA1_2000) & 0x100, 0x100, "and the interrupt is still waiting");
        // Given over, the write lands, the read goes through, and the
        // console no longer sees any of it.
        cd.write_register(0xA1_2002, 2, 0xFF);
        assert_eq!(cd.register(0xA1_2002) & 7, 2);
        pass(&mut cd, 1000);
        assert_eq!((cd.register(0xA1_200E), cd.word(SHARED), cd.waiting), (1, Some(0xFFFF), false));
        assert_eq!((&cd.sub.word[..4], cd.cpu.d[0]), (&[0x12, 0x34, 0xAB, 0xCD][..], 0xABCD));
    }

    #[test]
    fn the_consoles_interrupt_is_kept_only_if_it_is_on() {
        // MOVE.B #4,$FF8033 / MOVE.B #1,$FF800F / stay; the interrupt's
        // routine at 0x500 writes 2 there and stays.
        let mut program = vec![0x13FC, 0x0004, 0x00FF, 0x8033, 0x46FC, 0x2000, 0x13FC, 0x0001, 0x00FF, 0x800F, STAY];
        program.resize(0x80, STAY);
        program.extend([0x13FC, 0x0002, 0x00FF, 0x800F, STAY]);
        let mut cd = Cd::new(RATE);
        cd.write_register(0xA1_2000, 0x0100, 0xFF00);
        assert_eq!(cd.register(0xA1_2000) & 0x8100, 0, "off: lost");
        let mut cd = started(&program);
        // Level 2's vector, to the routine.
        cd.write_register(0xA1_2000, 3, 0xFF);
        for (at, byte) in [0, 0, 5, 0].into_iter().enumerate() {
            cd.write_byte(WINDOW + 0x68 + at as u32, byte);
        }
        cd.write_register(0xA1_2000, 1, 0xFF);
        pass(&mut cd, 10_000);
        assert_eq!((cd.register(0xA1_2000) & 0x8100, cd.register(0xA1_200E)), (0x8000, 1));
        cd.write_register(0xA1_2000, 0x0100, 0xFF00);
        assert_eq!(cd.register(0xA1_2000) & 0x0100, 0x0100, "asked for, not yet taken");
        pass(&mut cd, 1000);
        assert_eq!((cd.register(0xA1_2000) & 0x0100, cd.register(0xA1_200E)), (0, 2));
    }

    #[test]
    fn a_state_puts_both_sides_back() {
        let mut cd = started(&[0x5239, 0x00FF, 0x800F, 0x60F8]);
        pass(&mut cd, 50_000);
        let mut w = StateWriter::new();
        cd.save_state(&mut w);
        let state = w.into_bytes();
        pass(&mut cd, 50_000);
        let later = cd.register(0xA1_200E);
        let mut again = Cd::new(RATE);
        again.load_state(&mut StateReader::new(&state)).unwrap();
        pass(&mut again, 50_000);
        assert_eq!(again.register(0xA1_200E), later);
        assert_ne!(later, 0);
    }
}
