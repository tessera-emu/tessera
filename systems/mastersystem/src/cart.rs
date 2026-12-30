//! The cartridges: up to a megabyte or so of ROM, seen 48 KB at a time by
//! one of a few schemes, and in some of them memory a battery keeps.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::games::{self, Trait};

/// How a cartridge's ROM is switched, in 16 KB for each third of the
/// addresses but in one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Board {
    /// Sega's: a bank for each third at $FFFD to $FFFF, and at $FFFC what
    /// memory is in the last. The first kilobyte is never switched.
    Sega,
    /// Codemasters': a bank for each third, written at its own start.
    Codemasters,
    /// Korean: a bank for the last third, at $A000.
    Korean,
    /// The same with banks of 8 KB, written at $0000 to $0003, as on MSX
    /// cartridges.
    KoreanMsx,
    /// Sega's four games in one.
    FourInOne,
}

/// What a cartridge keeps with the power off.
const RAM_SIZE: usize = 0x8000;

pub struct Cart {
    rom: Vec<u8>,
    pub board: Board,
    /// What was last written to each of the board's registers.
    registers: [u8; 4],
    /// Where in the ROM each 8 KB of the first 48 is.
    pages: [usize; 6],
    /// Where in the memory each of the last two of those are, if they're
    /// memory.
    ram_pages: [Option<usize>; 2],
    pub ram: Vec<u8>,
    /// The game has turned its memory on, now or in the past: it has some.
    pub ram_used: bool,
    pub serial: Option<Serial>,
    /// Memory that is always there, on the SG-1000's games: where, and how
    /// much.
    fixed: Option<(u16, usize)>,
    /// Words the cheats change: where, what to, and what must be there.
    pub patches: Vec<(u16, u8, Option<u8>)>,
}

impl Cart {
    pub fn new(rom: &[u8], crc32: u32) -> Cart {
        let mut rom = rom.to_vec();
        // Whole banks, so none reaches past the end.
        rom.resize(rom.len().next_multiple_of(0x2000).max(0x2000), 0xFF);
        let board = board(&rom, crc32);
        let fixed = tessera_sg1000::Board::of(&[], crc32).ram();
        let mut cart = Cart {
            rom,
            board,
            registers: [0; 4],
            pages: [0; 6],
            ram_pages: [None; 2],
            ram: vec![0; RAM_SIZE],
            ram_used: false,
            serial: games::is(crc32, Trait::Serial).then(Serial::new),
            fixed,
            patches: Vec::new(),
        };
        cart.power();
        cart
    }

    /// The board as the power comes on; the battery's memory stays.
    pub fn power(&mut self) {
        self.registers = match self.board {
            Board::Sega => [0, 0, 1, 2],
            Board::Codemasters => [0, 1, 0, 0],
            Board::Korean => [0, 1, 2, 0],
            Board::KoreanMsx | Board::FourInOne => [0; 4],
        };
        if let Some(serial) = &mut self.serial {
            serial.power();
        }
        if self.fixed.is_some() {
            self.ram.fill(0);
        }
        self.map();
    }

    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    fn map(&mut self) {
        let r = self.registers;
        self.ram_pages = [None; 2];
        let mut thirds = [0, 1, 2];
        match self.board {
            Board::Sega => {
                // A shift for the banks, which only a board with more ROM
                // than Sega sold used.
                let shift = [0, 24, 16, 8][usize::from(r[0] & 3)];
                thirds = [r[1], r[2], r[3]].map(|bank| usize::from(bank.wrapping_add(shift)));
                if r[0] & 8 != 0 && self.serial.is_none() {
                    let half = usize::from(r[0] >> 2 & 1) * 0x4000;
                    self.ram_pages = [Some(half), Some(half + 0x2000)];
                    self.ram_used = true;
                }
            }
            Board::Codemasters => {
                thirds = [r[0], r[1] & 0x7F, r[2]].map(usize::from);
                // *Ernie Els Golf* has 8 KB there.
                if r[1] & 0x80 != 0 {
                    self.ram_pages[1] = Some(0);
                    self.ram_used = true;
                }
            }
            Board::Korean => thirds = [r[0], r[1], r[2]].map(usize::from),
            Board::FourInOne => {
                thirds = [r[0], r[1], (r[0] & 0x30).wrapping_add(r[2])].map(usize::from);
            }
            Board::KoreanMsx => {}
        }
        let pages = self.rom.len() / 0x2000;
        self.pages = std::array::from_fn(|i| {
            let page = thirds[i / 2] * 2 + i % 2;
            page % pages * 0x2000
        });
        if self.board == Board::KoreanMsx {
            for (page, register) in [(2, 2), (3, 3), (4, 0), (5, 1)] {
                self.pages[page] = usize::from(r[register]) % pages * 0x2000;
            }
        }
    }

    /// What it answers with below $C000.
    #[inline]
    pub fn read(&mut self, addr: u16) -> u8 {
        let page = usize::from(addr >> 13);
        let within = usize::from(addr & 0x1FFF);
        if page >= 4 {
            if let Some(ram) = self.ram_pages[page - 4] {
                return self.ram[ram + within];
            }
            if addr == 0x8000
                && let Some(value) = self.serial.as_ref().and_then(Serial::read)
            {
                return value;
            }
        }
        if let Some(at) = self.in_fixed(addr) {
            return self.ram[at];
        }
        let at = if addr < 0x400 && self.board == Board::Sega {
            within
        } else {
            self.pages[page] + within
        };
        let value = self.rom[at];
        for &(patched, new, old) in &self.patches {
            if patched == addr && old.is_none_or(|old| old == value) {
                return new;
            }
        }
        value
    }

    fn in_fixed(&self, addr: u16) -> Option<usize> {
        let (start, size) = self.fixed?;
        (start..start + 0x2000)
            .contains(&addr)
            .then(|| usize::from(addr - start) % size)
    }

    /// A write anywhere: the board's registers may be under the console's
    /// own memory, which takes it too.
    #[inline]
    pub fn write(&mut self, addr: u16, value: u8) {
        if (0x8000..0xC000).contains(&addr) {
            if let Some(ram) = self.ram_pages[usize::from(addr >> 13) - 4] {
                self.ram[ram + usize::from(addr & 0x1FFF)] = value;
                return;
            }
            if addr == 0x8000
                && let Some(serial) = &mut self.serial
            {
                serial.write(value);
                return;
            }
        }
        if let Some(at) = self.in_fixed(addr) {
            self.ram[at] = value;
            return;
        }
        let register = match (self.board, addr) {
            (Board::Sega, 0xFFFC..) => usize::from(addr - 0xFFFC),
            (Board::Codemasters, 0x0000 | 0x4000 | 0x8000) => usize::from(addr >> 14),
            (Board::Korean, 0xA000) => 2,
            // Some have Sega's as well.
            (Board::Korean, 0xFFFD..) => usize::from(addr - 0xFFFD),
            (Board::KoreanMsx, 0x0000..=0x0003) => usize::from(addr),
            (Board::FourInOne, 0x3FFE) => 0,
            (Board::FourInOne, 0x7FFF) => 1,
            (Board::FourInOne, 0xBFFF) => 2,
            _ => return,
        };
        self.registers[register] = value;
        if let (Board::Sega, 0, Some(serial)) = (self.board, register, &mut self.serial) {
            serial.control(value);
        }
        self.map();
    }

    // ----- what is kept ----------------------------------------------------

    pub fn battery_save(&self) -> Option<Vec<u8>> {
        if let Some(serial) = &self.serial {
            return Some(serial.words.iter().flat_map(|w| w.to_le_bytes()).collect());
        }
        if !self.ram_used || self.fixed.is_some() {
            return None;
        }
        // Most have 8 KB of it.
        let size = if self.ram[0x2000..].iter().all(|&b| b == 0) {
            0x2000
        } else {
            RAM_SIZE
        };
        Some(self.ram[..size].to_vec())
    }

    pub fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        if let Some(serial) = &mut self.serial {
            if data.len() < 128 {
                return Err(format!("{} bytes, not this game's 128", data.len()));
            }
            for (word, bytes) in serial.words.iter_mut().zip(data.as_chunks::<2>().0) {
                *word = u16::from_le_bytes(*bytes);
            }
            return Ok(());
        }
        if data.len() > RAM_SIZE {
            return Err(format!("{} bytes, more than a cartridge has", data.len()));
        }
        self.ram.fill(0);
        self.ram[..data.len()].copy_from_slice(data);
        self.ram_used = true;
        Ok(())
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.registers);
        w.bool(self.ram_used);
        if self.ram_used || self.fixed.is_some() {
            w.bytes(&self.ram);
        }
        if let Some(serial) = &self.serial {
            serial.save_state(w);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.registers)?;
        self.ram_used = r.bool()?;
        if self.ram_used || self.fixed.is_some() {
            r.bytes_into(&mut self.ram)?;
        } else {
            self.ram.fill(0);
        }
        if let Some(serial) = &mut self.serial {
            serial.load_state(r)?;
        }
        self.map();
        Ok(())
    }
}

/// Which board a ROM was on. Codemasters' games have a sum of their own in
/// their header, and its negative after it.
fn board(rom: &[u8], crc32: u32) -> Board {
    let word = |at: usize| u16::from_le_bytes([rom[at], rom[at + 1]]);
    if games::is(crc32, Trait::Korean) {
        Board::Korean
    } else if games::is(crc32, Trait::FourInOne) {
        Board::FourInOne
    } else if rom.len() >= 0x8000
        && word(0x7FE6) != 0
        && word(0x7FE6).wrapping_add(word(0x7FE8)) == 0
    {
        Board::Codemasters
    } else if rom.len() > 0xC000 && crate::Header::parse(rom).is_none() {
        korean(rom)
    } else {
        Board::Sega
    }
}

/// A large game with no header may be on a Korean board: by which of the
/// boards' registers its program writes to most, with LD (nnnn),A.
fn korean(rom: &[u8]) -> Board {
    let mut counts = [0; 3];
    for code in rom.windows(3).filter(|code| code[0] == 0x32) {
        match u16::from_le_bytes([code[1], code[2]]) {
            0xFFFE | 0xFFFF => counts[0] += 1,
            0xA000 => counts[1] += 1,
            0x0000..=0x0003 => counts[2] += 1,
            _ => {}
        }
    }
    match counts {
        [sega, one, msx] if one > sega && one > msx => Board::Korean,
        // By chance there are a few.
        [sega, _, msx] if msx > sega + 8 => Board::KoreanMsx,
        _ => Board::Sega,
    }
}

/// A 93C46: 64 words, written and read a bit at a time by three wires on
/// $8000. Only Game Gear baseball games have it.
#[derive(Debug, Clone)]
pub struct Serial {
    pub words: [u16; 64],
    /// The board has it at $8000 in place of the ROM.
    on: bool,
    /// Writes to it are allowed.
    unlocked: bool,
    lines: u8,
    /// The bits come in so far, from a start bit, and how many.
    bits: u32,
    count: u8,
    /// Bits left of the word going out, that word, and the wire.
    left: u8,
    out: u16,
    data: bool,
}

const DATA_IN: u8 = 1;
const CLOCK: u8 = 2;
const SELECT: u8 = 4;

impl Serial {
    fn new() -> Serial {
        Serial {
            words: [0xFFFF; 64],
            on: false,
            unlocked: false,
            lines: 0,
            bits: 0,
            count: 0,
            left: 0,
            out: 0,
            data: true,
        }
    }

    fn power(&mut self) {
        *self = Serial {
            words: self.words,
            ..Serial::new()
        };
    }

    /// The board's register at $FFFC.
    fn control(&mut self, value: u8) {
        self.on = value & 8 != 0;
        if value & 0x80 != 0 {
            let on = self.on;
            self.power();
            self.on = on;
        }
    }

    /// The other lines read as 1, by which the games know this chip from
    /// another they can use.
    fn read(&self) -> Option<u8> {
        self.on.then(|| 0xFE | u8::from(self.data))
    }

    fn write(&mut self, value: u8) {
        if !self.on {
            return;
        }
        let was = std::mem::replace(&mut self.lines, value);
        if value & SELECT == 0 {
            (self.bits, self.count, self.left, self.data) = (0, 0, 0, true);
            return;
        }
        if value & CLOCK == 0 || was & CLOCK != 0 {
            return;
        }
        if self.left > 0 {
            self.left -= 1;
            self.data = self.out >> self.left & 1 != 0;
            return;
        }
        let bit = value & DATA_IN;
        if self.count == 0 && bit == 0 {
            return;
        }
        self.bits = self.bits << 1 | u32::from(bit);
        self.count += 1;
        // The start bit, two of what to do, six of where, and then the
        // word to write if there is one.
        let (what, at) = match self.count {
            9 => (self.bits >> 6 & 3, self.bits & 0x3F),
            25 => (self.bits >> 22 & 3, self.bits >> 16 & 0x3F),
            _ => return,
        };
        let (done, word) = (self.count == 25, self.bits as u16);
        match (what, at >> 4) {
            (2, _) if !done => {
                // A 0 goes before it.
                (self.out, self.left, self.data) = (self.words[at as usize], 16, false);
            }
            (3, _) if !done => {
                if self.unlocked {
                    self.words[at as usize] = 0xFFFF;
                }
            }
            (0, 3) if !done => self.unlocked = true,
            (0, 0) if !done => self.unlocked = false,
            (0, 2) if !done => {
                if self.unlocked {
                    self.words = [0xFFFF; 64];
                }
            }
            (1, _) if done => {
                if self.unlocked {
                    self.words[at as usize] = word;
                }
            }
            (0, 1) if done => {
                if self.unlocked {
                    self.words = [word; 64];
                }
            }
            // The word is still to come.
            _ => return,
        }
        (self.bits, self.count) = (0, 0);
    }

    fn save_state(&self, w: &mut StateWriter) {
        for word in self.words {
            w.u16(word);
        }
        w.bool(self.on);
        w.bool(self.unlocked);
        w.u8(self.lines);
        w.u32(self.bits);
        w.u8(self.count);
        w.u8(self.left);
        w.u16(self.out);
        w.bool(self.data);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for word in &mut self.words {
            *word = r.u16()?;
        }
        self.on = r.bool()?;
        self.unlocked = r.bool()?;
        self.lines = r.u8()?;
        self.bits = r.u32()?;
        self.count = r.u8()? % 25;
        self.left = r.u8()?.min(16);
        self.out = r.u16()?;
        self.data = r.bool()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 256 KB whose bytes say which 16 KB they're in.
    fn rom() -> Vec<u8> {
        (0..0x4_0000).map(|i| (i >> 14) as u8).collect()
    }

    fn thirds(cart: &mut Cart) -> [u8; 4] {
        [0, 0x400, 0x4000, 0x8000].map(|a| cart.read(a))
    }

    #[test]
    fn segas_banks_and_memory() {
        let mut data = rom();
        data[0x7FF0..0x7FF8].copy_from_slice(b"TMR SEGA");
        let mut cart = Cart::new(&data, 0);
        assert_eq!((cart.board, thirds(&mut cart)), (Board::Sega, [0, 0, 1, 2]));
        for (addr, bank) in [(0xFFFD, 3), (0xFFFE, 6), (0xFFFF, 17)] {
            cart.write(addr, bank);
        }
        assert_eq!(thirds(&mut cart), [0, 3, 6, 1]);
        assert_eq!(cart.battery_save(), None);
        cart.write(0xFFFC, 8);
        cart.write(0xBFFF, 0x5A);
        assert_eq!((cart.read(0xBFFF), cart.read(0x8000)), (0x5A, 0));
        cart.write(0xFFFC, 0xC);
        assert_eq!(cart.read(0xBFFF), 0);
        cart.write(0xFFFC, 0);
        assert_eq!(cart.read(0x8000), 1);
        let save = cart.battery_save().unwrap();
        assert_eq!((save.len(), save[0x3FFF]), (RAM_SIZE, 0x5A));
        let mut other = Cart::new(&data, 0);
        other.load_battery_save(&save).unwrap();
        other.write(0xFFFC, 8);
        assert_eq!(other.read(0xBFFF), 0x5A);
        other.power();
        assert_eq!(other.battery_save(), Some(save));
        // The first 8 KB alone, when that is all it used.
        cart.ram[0x2000..].fill(0);
        assert_eq!(cart.battery_save().unwrap().len(), 0x2000);
    }

    #[test]
    fn codemasters_banks_by_the_sum_in_its_header() {
        let mut data = rom();
        data[0x7FE6..0x7FEA].copy_from_slice(&[0x34, 0x12, 0xCC, 0xED]);
        let mut cart = Cart::new(&data, 0);
        assert_eq!(
            (cart.board, thirds(&mut cart)),
            (Board::Codemasters, [0, 0, 1, 0])
        );
        for (addr, bank) in [(0, 5), (0x4000, 6), (0x8000, 7)] {
            cart.write(addr, bank);
        }
        assert_eq!(thirds(&mut cart), [5, 5, 6, 7]);
        cart.write(0x4000, 0x86);
        cart.write(0xA123, 9);
        assert_eq!((cart.read(0xA123), cart.read(0x4000)), (9, 6));
    }

    #[test]
    fn korean_boards_by_what_the_program_writes_to() {
        let mut data = rom();
        data[0x100..0x103].copy_from_slice(&[0x32, 0x00, 0xA0]);
        let mut cart = Cart::new(&data, 0);
        cart.write(0xA000, 9);
        assert_eq!(
            (cart.board, thirds(&mut cart)),
            (Board::Korean, [0, 0, 1, 9])
        );
        for i in 0..10 {
            data[0x200 + i * 3..0x203 + i * 3].copy_from_slice(&[0x32, 0x00, 0x00]);
        }
        let mut cart = Cart::new(&data, 0);
        assert_eq!(cart.board, Board::KoreanMsx);
        for (addr, page) in [(0, 8), (1, 10), (2, 12), (3, 14)] {
            cart.write(addr, page);
        }
        assert_eq!(
            [0x0400, 0x4000, 0x6000, 0x8000, 0xA000].map(|a| cart.read(a)),
            [0, 6, 7, 4, 5]
        );
    }

    #[test]
    fn a_serial_memory_keeps_words() {
        let mut serial = Serial::new();
        serial.control(8);
        let send = |serial: &mut Serial, bits: u32, count: u32| {
            for i in (0..count).rev() {
                let bit = (bits >> i & 1) as u8;
                serial.write(SELECT | bit);
                serial.write(SELECT | CLOCK | bit);
            }
        };
        // Locked, it takes nothing.
        send(&mut serial, 0b1_0100_0101 << 16 | 0xBEEF, 25);
        serial.write(0);
        assert_eq!(serial.words[5], 0xFFFF);
        send(&mut serial, 0b1_0011_0000, 9);
        serial.write(0);
        send(&mut serial, 0b1_0100_0101 << 16 | 0xBEEF, 25);
        serial.write(0);
        assert_eq!(serial.words[5], 0xBEEF);
        send(&mut serial, 0b1_1000_0101, 9);
        assert_eq!(serial.read(), Some(0xFE));
        let mut word = 0u16;
        for _ in 0..16 {
            serial.write(SELECT);
            serial.write(SELECT | CLOCK);
            word = word << 1 | u16::from(serial.read().unwrap() & 1);
        }
        assert_eq!(word, 0xBEEF);
    }
}
