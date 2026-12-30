//! The Sega CD's disc controller, an LC8951: it takes each sector of data
//! as the drive reads it, keeps the last few in 16 KB of its own, and
//! hands a stretch of that on, to either processor a word at a time or
//! straight into memory.
//!
//! The gate array's part in the handing on is here too. What is known of
//! both is from *mcd-verificator*'s tests, which say what a console does
//! where the chip's own papers don't.

use tessera_core::disc::SECTOR_BYTES;
use tessera_core::{StateError, StateReader, StateWriter};

const RAM: usize = 0x4000;

/// Where the data goes: the console reads it, the second processor reads
/// it, or it is written into the sound chip's memory, the second
/// processor's, or the shared memory.
pub const TO_CONSOLE: u8 = 2;
pub const TO_SUB: u8 = 3;
pub const TO_SOUND: u8 = 4;
pub const TO_PROGRAM: u8 = 5;
pub const TO_WORD: u8 = 7;

/// The interface's control: which of its two interrupts are let out, and
/// whether data may go out at all.
const DONE_OUT: u8 = 0x40;
const DECODED_OUT: u8 = 0x20;
const DATA_OUT: u8 = 0x02;
/// The decoder's two controls: it is on, it writes what it decodes into
/// the memory; and it makes up a sector's start where the disc gives none,
/// and reports the second header of a sector for the first.
const DECODE: u8 = 0x80;
const WRITE: u8 = 0x04;
const MAKE_SYNC: u8 = 0x80;
const SECOND_HEADER: u8 = 0x01;
/// A sector's data checked out; and, in the last of the decoder's state,
/// that there is nothing new there to read.
const CHECKED: u8 = 0x80;
const STALE: u8 = 0x80;

/// The gate array's counts for which "a sector is decoded" stays up: two
/// fifths of the time between two sectors, as the tests find it.
const DECODED_FOR: u16 = 176;

#[derive(Clone)]
pub struct Cdc {
    ram: Box<[u8; RAM]>,
    /// Which of its registers is read or written next.
    pub select: u8,
    control: u8,
    decoder: [u8; 2],
    /// Bytes still to hand on less one, and where the next is.
    count: u16,
    from: u16,
    /// Where the next sector is written, and where the last one is.
    write_at: u16,
    sector_at: u16,
    head: [u8; 4],
    state: [u8; 4],
    /// Where the data goes, and for a processor: a word is waiting, and
    /// the last has been taken from the chip.
    pub to: u8,
    ready: bool,
    ended: bool,
    waiting: u16,
    /// A stretch is being handed on, with this many bytes of it left.
    moving: bool,
    left: u32,
    /// Where in memory the next byte lands, as the gate array counts it.
    pub counter: u32,
    /// The chip's two reasons to interrupt, the second for a while after
    /// each sector, and whether its one line was up when last looked at.
    done: bool,
    decoded: bool,
    decoded_for: u16,
    line: bool,
}

impl Cdc {
    pub fn new() -> Cdc {
        Cdc {
            ram: Box::new([0; RAM]),
            select: 0,
            control: 0,
            decoder: [0; 2],
            count: 0,
            from: 0,
            write_at: 0,
            sector_at: 0,
            head: [0; 4],
            state: [0, 0, 0, STALE],
            to: 0,
            ready: false,
            ended: false,
            waiting: 0,
            moving: false,
            left: 0,
            counter: 0,
            done: false,
            decoded: false,
            decoded_for: 0,
            line: false,
        }
    }

    /// The chip is reset. The gate array's own flags stay.
    fn reset(&mut self) {
        self.control = 0;
        self.decoder = [0; 2];
        self.state = [0, 0, 0, STALE];
        self.head = [0; 4];
        self.moving = false;
        self.done = false;
        self.decoded = false;
    }

    /// Whether the chip's interrupt line has just gone up. The gate array
    /// passes on the rise and nothing more, so a reason that is never
    /// cleared keeps the other from being seen.
    pub fn edge(&mut self) -> bool {
        let line = self.done && self.control & DONE_OUT != 0 || self.decoded && self.control & DECODED_OUT != 0;
        let rose = line && !self.line;
        self.line = line;
        rose
    }

    /// The gate array counts once.
    pub fn tick(&mut self) {
        if self.decoded_for != 0 {
            self.decoded_for -= 1;
            if self.decoded_for == 0 {
                self.decoded = false;
            }
        }
    }

    // ----- the chip's registers ----------------------------------------------

    /// After one is read or written the next is selected, but not from
    /// the first, and after the 32nd comes the first.
    fn next(&mut self) {
        if self.select != 0 {
            self.select = (self.select + 1) & 0x1F;
        }
    }

    pub fn read(&mut self) -> u8 {
        let value = match self.select {
            // The interface's state: a bit is clear for what is so.
            1 => !(u8::from(self.done) << 6 | u8::from(self.decoded) << 5 | u8::from(self.moving) << 3 | u8::from(self.moving) << 1),
            2 => self.count as u8,
            3 => (self.count >> 8) as u8 | if self.done { 0xF0 } else { 0 },
            4..=7 => self.head[usize::from(self.select) - 4],
            8 => self.sector_at as u8,
            9 => (self.sector_at >> 8) as u8,
            10 => self.write_at as u8,
            11 => (self.write_at >> 8) as u8,
            12..=14 => self.state[usize::from(self.select) - 12],
            // Reading the last of the state says it has been seen.
            15 => {
                self.decoded = false;
                std::mem::replace(&mut self.state[3], STALE)
            }
            // The upper sixteen are no registers at all.
            _ => 0xFF,
        };
        self.next();
        value
    }

    pub fn write(&mut self, value: u8) {
        let low = |word: u16| word & 0xFF00 | u16::from(value);
        let high = |word: u16| word & 0xFF | u16::from(value) << 8;
        match self.select {
            1 => {
                self.control = value;
                if value & DATA_OUT == 0 {
                    self.moving = false;
                }
            }
            2 => self.count = low(self.count),
            3 => self.count = high(self.count) & 0xFFF,
            4 => self.from = low(self.from),
            5 => self.from = high(self.from),
            6 => self.start(),
            7 => self.done = false,
            8 => self.write_at = low(self.write_at),
            9 => self.write_at = high(self.write_at),
            10 => {
                self.decoder[0] = value;
                if value & DECODE == 0 {
                    self.decoded = false;
                }
            }
            11 => {
                self.decoder[1] = value;
                self.state[2] = value & 0x0E;
            }
            12 => self.sector_at = low(self.sector_at),
            13 => self.sector_at = high(self.sector_at),
            15 => self.reset(),
            _ => {}
        }
        self.next();
    }

    // ----- sectors in --------------------------------------------------------

    /// A seventy-fifth of a second: the sector of data that went under the
    /// drive's head, if one did.
    pub fn decode(&mut self, sector: Option<&[u8; SECTOR_BYTES]>) {
        if self.decoder[0] & DECODE == 0 {
            return;
        }
        match sector {
            Some(sector) => {
                let head = if self.decoder[1] & SECOND_HEADER != 0 { 16 } else { 12 };
                self.head.copy_from_slice(&sector[head..head + 4]);
                self.state[0] = CHECKED;
                if self.decoder[0] & WRITE != 0 {
                    // All of it but the twelve bytes that mark its start.
                    self.sector_at = self.sector_at.wrapping_add(SECTOR_BYTES as u16);
                    self.write_at = self.write_at.wrapping_add(SECTOR_BYTES as u16);
                    for (i, byte) in sector[12..].iter().enumerate() {
                        self.ram[(usize::from(self.sector_at) + i) & (RAM - 1)] = *byte;
                    }
                }
            }
            // With no sector, the chip keeps time by itself if it is let.
            None if self.decoder[1] & MAKE_SYNC != 0 => self.state[0] = 0,
            None => return,
        }
        self.state[3] = 0;
        self.decoded = true;
        self.decoded_for = DECODED_FOR;
    }

    // ----- data out ----------------------------------------------------------

    /// The gate array's byte beside the chip: where the data goes, and for
    /// a processor whether there is a word to read and whether it is the
    /// last.
    pub fn flags(&self) -> u8 {
        u8::from(self.ended) << 7 | u8::from(self.ready) << 6 | self.to
    }

    /// Where the data goes is written. Nothing that is moving stops, but
    /// it lands from the start of wherever it now goes.
    pub fn send_to(&mut self, value: u8) {
        self.to = value & 7;
        self.ended = false;
        self.ready = false;
        self.counter = 0;
    }

    fn start(&mut self) {
        if self.control & DATA_OUT == 0 {
            return;
        }
        // Into the sound chip's memory a byte at a time; elsewhere in
        // words, and into memory an odd byte at the end is left.
        // What the last stretch left set is cleared: a game that starts
        // two in a row waits for this one's end, not the last one's
        // (*Wild Woody*, which takes two sectors in one frame).
        self.ended = false;
        self.ready = false;
        self.left = match self.to {
            TO_SOUND => u32::from(self.count) + 1,
            TO_CONSOLE | TO_SUB => (u32::from(self.count) + 2) & !1,
            _ => (u32::from(self.count) + 1) & !1,
        };
        self.moving = true;
        if self.left == 0 {
            self.finish();
        } else if matches!(self.to, TO_CONSOLE | TO_SUB) {
            self.fetch();
            self.ready = true;
        }
    }

    fn finish(&mut self) {
        self.moving = false;
        self.ended = true;
        self.done = true;
    }

    /// Whether there is data on its way into memory.
    pub fn moving(&self) -> bool {
        self.moving
    }

    /// The next byte of the stretch.
    pub fn take(&mut self) -> u8 {
        let byte = self.ram[usize::from(self.from) & (RAM - 1)];
        self.from = self.from.wrapping_add(1);
        self.count = self.count.wrapping_sub(1) & 0xFFF;
        self.left = self.left.saturating_sub(1);
        if self.left == 0 {
            self.finish();
        }
        byte
    }

    /// The gate array takes the next word from the chip, to have it
    /// waiting for the processor.
    fn fetch(&mut self) {
        self.waiting = u16::from_be_bytes([self.take(), self.take()]);
    }

    /// The word that is waiting, as either processor reads it.
    pub fn waiting(&self) -> u16 {
        self.waiting
    }

    /// The processor the data is going to has read the word, or written
    /// over it, which does as much: the next comes up. The gate array is
    /// always a word ahead, so the chip has ended while one is still
    /// waiting.
    pub fn taken(&mut self, by: u8) {
        if self.to != by || !self.ready {
            return;
        }
        if self.moving {
            self.fetch();
        } else {
            self.ready = false;
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.ram[..]);
        for byte in [self.select, self.control, self.decoder[0], self.decoder[1], self.to] {
            w.u8(byte);
        }
        for word in [self.count, self.from, self.write_at, self.sector_at, self.waiting, self.decoded_for] {
            w.u16(word);
        }
        w.bytes(&self.head);
        w.bytes(&self.state);
        for flag in [self.ready, self.ended, self.moving, self.done, self.decoded, self.line] {
            w.bool(flag);
        }
        w.u32(self.left);
        w.u32(self.counter);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.ram[..])?;
        self.select = r.u8()? & 0x1F;
        self.control = r.u8()?;
        self.decoder = [r.u8()?, r.u8()?];
        self.to = r.u8()? & 7;
        for word in [&mut self.count, &mut self.from, &mut self.write_at, &mut self.sector_at, &mut self.waiting, &mut self.decoded_for] {
            *word = r.u16()?;
        }
        self.count &= 0xFFF;
        self.decoded_for = self.decoded_for.min(DECODED_FOR);
        r.bytes_into(&mut self.head)?;
        r.bytes_into(&mut self.state)?;
        for flag in [&mut self.ready, &mut self.ended, &mut self.moving, &mut self.done, &mut self.decoded, &mut self.line] {
            *flag = r.bool()?;
        }
        self.left = r.u32()?.min(0x1000);
        self.counter = r.u32()? & 0x7_FFFF;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(cdc: &mut Cdc, register: u8, values: &[u8]) {
        cdc.select = register;
        for value in values {
            cdc.write(*value);
        }
    }

    /// A chip that has decoded one sector whose bytes count up from its
    /// header, and where that sector is.
    fn loaded() -> (Cdc, u16) {
        let mut cdc = Cdc::new();
        set(&mut cdc, 10, &[DECODE | WRITE, 0]);
        let mut sector = [0; SECTOR_BYTES];
        for (i, byte) in sector.iter_mut().enumerate().skip(12) {
            *byte = (i - 12) as u8;
        }
        cdc.decode(Some(&sector));
        cdc.select = 8;
        let at = u16::from_le_bytes([cdc.read(), cdc.read()]);
        (cdc, at)
    }

    #[test]
    fn registers_follow_one_another_but_not_from_the_first() {
        let mut cdc = Cdc::new();
        set(&mut cdc, 2, &[0x95, 0xFA]);
        assert_eq!(cdc.select, 4);
        cdc.select = 2;
        assert_eq!((cdc.read(), cdc.read()), (0x95, 0x0A));
        cdc.select = 30;
        assert_eq!((cdc.read(), cdc.select, cdc.read(), cdc.select), (0xFF, 31, 0xFF, 0));
        cdc.read();
        assert_eq!(cdc.select, 0);
    }

    #[test]
    fn a_sector_is_kept_and_interrupts_for_a_while() {
        let (mut cdc, at) = loaded();
        assert_eq!(at, SECTOR_BYTES as u16);
        cdc.select = 4;
        assert_eq!([cdc.read(), cdc.read(), cdc.read(), cdc.read()], [0, 1, 2, 3]);
        // Not let out, it interrupts nobody; let out, once.
        assert!(!cdc.edge());
        set(&mut cdc, 1, &[DECODED_OUT]);
        assert!(cdc.edge() && !cdc.edge());
        // Checked, and new until it has been read once.
        cdc.select = 12;
        assert_eq!([cdc.read(), cdc.read(), cdc.read(), cdc.read()], [CHECKED, 0, 0, 0]);
        cdc.select = 15;
        assert_eq!(cdc.read(), STALE);
        cdc.decode(None);
        for _ in 0..DECODED_FOR {
            cdc.tick();
        }
        cdc.select = 1;
        assert_eq!(cdc.read(), 0xFF);
        // With nothing from the drive it keeps time only if told to.
        cdc.decode(None);
        assert!(!cdc.edge());
        set(&mut cdc, 11, &[MAKE_SYNC]);
        cdc.decode(None);
        assert!(cdc.edge());
        // Reading the last of the decoder's state takes the reason away.
        cdc.select = 15;
        cdc.read();
        cdc.select = 1;
        assert_eq!(cdc.read(), 0xFF);
    }

    #[test]
    fn a_processor_reads_a_word_behind_the_chip() {
        let (mut cdc, at) = loaded();
        set(&mut cdc, 1, &[DATA_OUT | DONE_OUT]);
        cdc.send_to(TO_CONSOLE);
        // Six bytes: three words.
        set(&mut cdc, 2, &[5, 0, at as u8, (at >> 8) as u8]);
        assert_eq!(cdc.flags(), 0x02);
        cdc.write(0);
        assert_eq!((cdc.flags(), cdc.waiting()), (0x42, 0x0001));
        // The other processor sees the word and takes nothing.
        cdc.taken(TO_SUB);
        assert_eq!(cdc.waiting(), 0x0001);
        cdc.taken(TO_CONSOLE);
        assert_eq!((cdc.flags(), cdc.waiting(), cdc.edge()), (0x42, 0x0203, false));
        // The chip is done when the gate array has the last word.
        cdc.taken(TO_CONSOLE);
        assert_eq!((cdc.flags(), cdc.waiting(), cdc.edge()), (0xC2, 0x0405, true));
        cdc.taken(TO_CONSOLE);
        assert_eq!(cdc.flags(), 0x82);
        cdc.taken(TO_CONSOLE);
        assert_eq!((cdc.flags(), cdc.waiting()), (0x82, 0x0405));
        // Only writing where the data goes clears the end.
        set(&mut cdc, 7, &[0]);
        assert_eq!(cdc.flags(), 0x82);
        cdc.send_to(TO_CONSOLE);
        assert_eq!(cdc.flags(), 0x02);
    }

    #[test]
    fn into_memory_goes_a_whole_number_of_words() {
        let (mut cdc, at) = loaded();
        set(&mut cdc, 1, &[DATA_OUT]);
        for (to, count, bytes) in [(TO_WORD, 8, 8), (TO_WORD, 9, 10), (TO_PROGRAM, 10, 10), (TO_SOUND, 8, 9)] {
            cdc.send_to(to);
            set(&mut cdc, 2, &[count, 0, at as u8, (at >> 8) as u8, 0]);
            let mut taken = 0;
            while cdc.moving() {
                assert_eq!(cdc.take(), taken);
                taken += 1;
            }
            assert_eq!((taken, cdc.flags()), (bytes, 0x80 | to));
        }
    }
}
