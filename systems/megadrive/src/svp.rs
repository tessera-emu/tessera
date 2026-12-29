//! The chip in *Virtua Racing*'s cartridge: a Samsung SSP1601 signal
//! processor with 128 KB of its own, which draws the game's polygons as
//! patterns the video chip can show.
//!
//! Written from Grazvydas Ignotas's (notaz's) description of it, "SVP
//! documentation", and checked in the places that leaves open against
//! ares (ISC). Its interrupts and its other status bits, which the one
//! game never uses, are left out.

use tessera_core::{StateError, StateReader, StateWriter};

/// Master clocks for one of its instructions. How long each takes isn't
/// known; the game wants 10 to 12 million a second and doesn't mind more.
const STEP: u64 = 4;
/// And more for each word of the program that comes from the game's ROM,
/// which answers in about 150 ns; the chip's own memory keeps up with it.
/// The game counts on this: it sends commands as two words, and the chip,
/// waiting in ROM, must not get to the first before the second is there.
const ROM_WAIT: u64 = 4;

// The registers an instruction can name.
const X: usize = 1;
const Y: usize = 2;
const A: usize = 3;
const ST: usize = 4;
const STACK: usize = 5;
const PC: usize = 6;
const P: usize = 7;
const PM0: usize = 8;
const XST: usize = 11;
const PM4: usize = 12;
const PMC: usize = 14;
const AL: usize = 15;

// Bits of the status register.
/// Either one makes the first registers outside the chip reach memory.
const ST_PM: u16 = 0x60;
const ST_Z: u16 = 0x2000;
const ST_N: u16 = 0x8000;

/// Where one of the registers that reach memory is, 21 bits of a word's
/// address, and how it goes on from there.
#[derive(Clone, Copy, Default)]
struct Pointer {
    addr: u16,
    mode: u16,
}

impl Pointer {
    fn at(self) -> u32 {
        u32::from(self.mode & 0x1F) << 16 | u32::from(self.addr)
    }

    fn go_on(&mut self) {
        let at = self.at();
        let step = if self.mode & 0x4000 != 0 {
            // Along a row of a picture made of patterns.
            if at & 1 == 0 { 1 } else { 31 }
        } else {
            [0, 1, 2, 4, 8, 16, 32, 128][self.mode as usize >> 11 & 7]
        };
        let to = if self.mode & 0x8000 != 0 { at.wrapping_sub(step) } else { at + step };
        self.addr = to as u16;
        self.mode = self.mode & !0x1F | (to >> 16) as u16 & 0x1F;
    }
}

#[derive(Clone)]
pub struct Svp {
    /// The master clock it has reached.
    clock: u64,
    /// 128 KB both processors reach.
    dram: Vec<u16>,
    /// Its own 1,024 words for the program.
    iram: Vec<u16>,
    /// The two banks its pointers are into.
    ram: [[u16; 256]; 2],
    pointers: [u8; 8],
    /// The registers above, where they are only a place for a word.
    regs: [u16; 16],
    a: u32,
    pc: u16,
    stack: [u16; 6],
    depth: u8,
    /// Where the five registers that reach memory read, and write.
    reads: [Pointer; 5],
    writes: [Pointer; 5],
    /// The register that sets those: what is in it, whether its first word
    /// has been given, and whether both have, for the next access to take.
    pmc: Pointer,
    half: bool,
    full: bool,
}

impl Svp {
    /// Whether a ROM's header says it has the chip.
    pub fn is_in(rom: &[u8]) -> bool {
        rom.get(0x1C8..0x1CA) == Some(b"SV")
    }

    pub fn new() -> Svp {
        Svp {
            clock: 0,
            dram: vec![0; 0x1_0000],
            iram: vec![0; 0x400],
            ram: [[0; 256]; 2],
            pointers: [0; 8],
            regs: [0; 16],
            a: 0,
            pc: 0x400,
            stack: [0; 6],
            depth: 0,
            reads: [Pointer::default(); 5],
            writes: [Pointer::default(); 5],
            pmc: Pointer::default(),
            half: false,
            full: false,
        }
    }

    // ----- the 68000's side ---------------------------------------------------

    /// A word at `0x300000` and up.
    pub fn read(&self, addr: u32) -> u16 {
        let at = match addr >> 16 {
            0x30..=0x37 => addr,
            // The same memory with its rows set out as patterns, for a
            // picture written straight across.
            0x39 => addr & 0xE002 | (addr & 0x7C) << 6 | (addr & 0x1F80) >> 5,
            0x3A => addr & 0xF002 | (addr & 0x3C) << 6 | (addr & 0xFC0) >> 4,
            _ => return 0xFFFF,
        };
        self.dram[at as usize >> 1 & 0xFFFF]
    }

    /// The bits in `mask` of a word.
    pub fn write(&mut self, addr: u32, value: u16, mask: u16) {
        if (0x30..=0x37).contains(&(addr >> 16)) {
            let word = &mut self.dram[addr as usize >> 1 & 0xFFFF];
            *word = *word & !mask | value & mask;
        }
    }

    /// The registers at `0xA15000`.
    pub fn read_register(&mut self, addr: u32) -> u16 {
        match addr & 0xE {
            0 | 2 => self.regs[XST],
            4 => {
                let status = self.regs[PM0];
                self.regs[PM0] &= !1;
                status
            }
            _ => 0xFFFF,
        }
    }

    pub fn write_register(&mut self, addr: u32, value: u16) {
        if addr & 0xE < 4 {
            self.regs[XST] = value;
            self.regs[PM0] |= 2;
        }
    }

    // ----- its own ------------------------------------------------------------

    /// The game's ROM and its own memory, a word at a time.
    fn program(&self, rom: &[u8], at: u16) -> u16 {
        match self.iram.get(at as usize) {
            Some(&word) => word,
            None => rom_word(rom, u32::from(at)),
        }
    }

    fn fetch(&mut self, rom: &[u8]) -> u16 {
        let word = self.program(rom, self.pc);
        if self.pc as usize >= self.iram.len() {
            self.clock += ROM_WAIT;
        }
        self.pc = self.pc.wrapping_add(1);
        word
    }

    /// An access to one of the registers outside the chip. `None` when it
    /// is only a place for a word just now.
    fn reach(&mut self, rom: &[u8], reg: usize, write: Option<u16>) -> Option<u16> {
        // PM0, PM1, PM2, XST and PM4, in that order.
        let n = reg - PM0;
        self.half = false;
        if std::mem::take(&mut self.full) {
            let pointers = if write.is_some() { &mut self.writes } else { &mut self.reads };
            pointers[n] = self.pmc;
            return Some(0);
        }
        if reg != PM4 && self.regs[ST] & ST_PM == 0 {
            return None;
        }
        let pointer = if write.is_some() { &mut self.writes[n] } else { &mut self.reads[n] };
        let (at, over) = (pointer.at(), pointer.mode & 0x400 != 0);
        pointer.go_on();
        self.pmc = *pointer;
        let place = match at >> 16 {
            0x18..=0x1B => &mut self.dram[at as usize & 0xFFFF],
            0x1C if at & 0xFC00 == 0x8000 => &mut self.iram[at as usize & 0x3FF],
            0x00..=0x0F => return Some(rom_word(rom, at)),
            _ => return Some(0xFFFF),
        };
        match write {
            None => Some(*place),
            Some(value) => {
                // Drawing over what is there, a dot of nothing changes
                // nothing.
                let mask = if over { [0xF, 0xF0, 0xF00, 0xF000].into_iter().filter(|dot| value & dot != 0).sum() } else { 0xFFFF };
                *place = *place & !mask | value & mask;
                Some(value)
            }
        }
    }

    fn get(&mut self, rom: &[u8], reg: usize) -> u16 {
        match reg {
            0 => 0xFFFF,
            A => (self.a >> 16) as u16,
            STACK => {
                self.depth = self.depth.saturating_sub(1);
                self.stack[self.depth as usize]
            }
            PC => self.pc,
            P => (self.product() >> 16) as u16,
            PM0..=PM4 => match self.reach(rom, reg, None) {
                Some(value) => value,
                None => {
                    let value = self.regs[reg];
                    if reg == PM0 {
                        self.regs[PM0] &= !2;
                    }
                    value
                }
            },
            PMC => {
                // Its address first, then the same with its dots moved
                // along one, for a pattern of alternate ones.
                self.full = self.half;
                self.half = !self.half;
                let addr = self.pmc.addr;
                if self.full { addr << 4 | addr >> 4 & 0xF } else { addr }
            }
            AL => self.a as u16,
            _ => self.regs[reg],
        }
    }

    fn put(&mut self, rom: &[u8], reg: usize, value: u16) {
        match reg {
            0 | P => {}
            A => self.a = u32::from(value) << 16 | self.a & 0xFFFF,
            STACK => self.push(value),
            PC => self.pc = value,
            PM0..=PM4 => {
                if self.reach(rom, reg, Some(value)).is_none() {
                    self.regs[reg] = value;
                    if reg == XST {
                        self.regs[PM0] |= 1;
                    }
                }
            }
            PMC => {
                if self.half {
                    self.pmc.mode = value;
                } else {
                    self.pmc.addr = value;
                }
                self.full = self.half;
                self.half = !self.half;
            }
            AL => self.a = self.a & 0xFFFF_0000 | u32::from(value),
            _ => self.regs[reg] = value,
        }
    }

    fn push(&mut self, value: u16) {
        self.stack[self.depth as usize] = value;
        self.depth = (self.depth + 1).min(5);
    }

    fn product(&self) -> u32 {
        (i32::from(self.regs[X] as i16).wrapping_mul(i32::from(self.regs[Y] as i16)) as u32) << 1
    }

    /// Where a pointer points in its bank, as the four bits that name it
    /// and what becomes of it say.
    fn place(&mut self, bank: usize, bits: u16) -> usize {
        let (which, change) = (bits as usize & 3, bits >> 2 & 3);
        if which == 3 {
            // The fourth has no register: it is one of the first words.
            return change as usize;
        }
        let r = &mut self.pointers[bank * 4 + which];
        let at = *r;
        let rpl = self.regs[ST] & 7;
        let mask = if rpl == 0 || change == 1 { 0xFF } else { (1u16 << rpl) as u8 - 1 };
        let to = match change {
            0 => at,
            2 => at.wrapping_sub(1),
            _ => at.wrapping_add(1),
        };
        *r = at & !mask | to & mask;
        at as usize
    }

    /// A word of the program's memory by way of a word of its own, which
    /// goes on to the next.
    fn through(&mut self, rom: &[u8], bank: usize, bits: u16) -> u16 {
        let at = self.place(bank, bits);
        let to = self.ram[bank][at];
        self.ram[bank][at] = to.wrapping_add(1);
        self.program(rom, to)
    }

    fn flags(&mut self, result: u32) {
        let st = &mut self.regs[ST];
        *st = *st & !(ST_Z | ST_N) | if result == 0 { ST_Z } else { 0 } | (result >> 16) as u16 & ST_N;
    }

    fn holds(&self, op: u16) -> bool {
        let sense = op & 0x100 != 0;
        match op >> 4 & 0xF {
            0 => true,
            5 => (self.regs[ST] & ST_Z != 0) == sense,
            7 => (self.regs[ST] & ST_N != 0) == sense,
            _ => false,
        }
    }

    fn arithmetic(&mut self, what: u16, value: u32) {
        let result = match what {
            1 | 3 => self.a.wrapping_sub(value),
            4 => self.a.wrapping_add(value),
            5 => self.a & value,
            6 => self.a | value,
            7 => self.a ^ value,
            _ => return,
        };
        if what != 3 {
            self.a = result;
        }
        self.flags(result);
    }

    /// Run to a master clock.
    pub fn run_to(&mut self, clock: u64, rom: &[u8]) {
        while self.clock + STEP <= clock {
            self.clock += STEP;
            self.step(rom);
        }
    }

    fn step(&mut self, rom: &[u8]) {
        let op = self.fetch(rom);
        let bank = usize::from(op >> 8 & 1);
        let to = usize::from(op >> 4 & 0xF);
        let low = usize::from(op & 0xF);
        match op >> 9 {
            0x00 => match (to, low) {
                (0, 0) => {}
                // A read of this to nowhere is how the game drops an address
                // half given.
                (0, AL) => (self.half, self.full) = (false, false),
                (A, P) => self.a = self.product(),
                _ => {
                    let value = self.get(rom, low);
                    self.put(rom, to, value);
                }
            },
            0x01 => {
                let at = self.place(bank, op);
                self.put(rom, to, self.ram[bank][at]);
            }
            0x02 => {
                let value = self.get(rom, to);
                let at = self.place(bank, op);
                self.ram[bank][at] = value;
            }
            0x03 => self.put(rom, A, self.ram[bank][op as usize & 0xFF]),
            0x04 => {
                let value = self.fetch(rom);
                self.put(rom, to, value);
            }
            0x05 => {
                let value = self.through(rom, bank, op);
                self.put(rom, to, value);
            }
            0x06 => {
                let value = self.fetch(rom);
                let at = self.place(bank, op);
                self.ram[bank][at] = value;
            }
            0x07 => self.ram[bank][op as usize & 0xFF] = (self.a >> 16) as u16,
            0x09 => {
                let value = u16::from(self.pointers[bank * 4 + (low & 3)]);
                self.put(rom, to, value);
            }
            0x0A => {
                let value = self.get(rom, to);
                self.pointers[bank * 4 + (low & 3)] = value as u8;
            }
            0x0C..=0x0F => self.pointers[op as usize >> 8 & 7] = op as u8,
            0x24 | 0x26 => {
                let target = self.fetch(rom);
                if self.holds(op) {
                    if op >> 9 == 0x24 {
                        self.push(self.pc);
                    }
                    self.pc = target;
                }
            }
            0x25 => {
                let value = self.program(rom, (self.a >> 16) as u16);
                self.put(rom, to, value);
            }
            0x48 => {
                if self.holds(op) {
                    self.a = match op & 7 {
                        2 => (self.a as i32 >> 1) as u32,
                        3 => self.a << 1,
                        6 => self.a.wrapping_neg(),
                        7 => (self.a as i32).unsigned_abs(),
                        _ => self.a,
                    };
                    self.flags(self.a);
                }
            }
            n @ (0x1B | 0x4B | 0x5B) => {
                self.a = match n {
                    0x1B => self.a.wrapping_sub(self.product()),
                    0x4B => self.a.wrapping_add(self.product()),
                    _ => 0,
                };
                self.flags(self.a);
                let (x, y) = (self.place(0, op), self.place(1, op >> 4));
                (self.regs[X], self.regs[Y]) = (self.ram[0][x], self.ram[1][y]);
            }
            n => {
                let value = match n & 0xF {
                    0x0 => match low {
                        A => self.a,
                        P => self.product(),
                        _ => u32::from(self.get(rom, low)) << 16,
                    },
                    0x1 => {
                        let at = self.place(bank, op);
                        u32::from(self.ram[bank][at]) << 16
                    }
                    0x3 => u32::from(self.ram[bank][op as usize & 0xFF]) << 16,
                    0x4 => u32::from(self.fetch(rom)) << 16,
                    0x5 => u32::from(self.through(rom, bank, op)) << 16,
                    0x9 => u32::from(self.pointers[bank * 4 + (low & 3)]) << 16,
                    0xC => u32::from(op & 0xFF) << 16,
                    _ => return,
                };
                self.arithmetic(op >> 13, value);
            }
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u64(self.clock);
        for &word in self.dram.iter().chain(&self.iram).chain(self.ram.as_flattened()).chain(&self.regs).chain(&self.stack) {
            w.u16(word);
        }
        w.bytes(&self.pointers);
        w.u32(self.a);
        w.u16(self.pc);
        w.u8(self.depth);
        for p in self.reads.iter().chain(&self.writes).chain([&self.pmc]) {
            w.u16(p.addr);
            w.u16(p.mode);
        }
        w.bool(self.half);
        w.bool(self.full);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.clock = r.u64()?;
        for word in self.dram.iter_mut().chain(&mut self.iram).chain(self.ram.as_flattened_mut()).chain(&mut self.regs).chain(&mut self.stack) {
            *word = r.u16()?;
        }
        r.bytes_into(&mut self.pointers)?;
        self.a = r.u32()?;
        self.pc = r.u16()?;
        self.depth = r.u8()?.min(5);
        for p in self.reads.iter_mut().chain(&mut self.writes).chain([&mut self.pmc]) {
            *p = Pointer { addr: r.u16()?, mode: r.u16()? };
        }
        self.half = r.bool()?;
        self.full = r.bool()?;
        Ok(())
    }
}

fn rom_word(rom: &[u8], at: u32) -> u16 {
    let at = (at as usize * 2) & (rom.len() - 1);
    u16::from_be_bytes([rom[at], rom[at + 1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run these words from the start, a step for each.
    fn run(words: &[u16], steps: usize) -> Svp {
        let mut rom = vec![0; 0x2000];
        for (i, w) in words.iter().enumerate() {
            rom[0x800 + i * 2..0x802 + i * 2].copy_from_slice(&w.to_be_bytes());
        }
        let mut svp = Svp::new();
        for _ in 0..steps {
            svp.step(&rom);
        }
        svp
    }

    #[test]
    fn it_multiplies_and_adds_up() {
        // X = 3, Y = -2; A = P; A += P; A's sign says so; branch if minus
        // past a load of A.
        let svp = run(&[0x0810, 3, 0x0820, 0xFFFE, 0x0037, 0x8007, 0x4D70, 0x040A, 0x0830, 0x1234, 0x0000], 5);
        assert_eq!(svp.a as i32, -24);
        assert_eq!(svp.regs[ST] & (ST_N | ST_Z), ST_N);
        assert_eq!(svp.pc, 0x40A);
    }

    #[test]
    fn it_keeps_a_in_its_memory() {
        // A = 0x1234; (0x1C1) = A; A = 0; A = (0x1C1).
        let svp = run(&[0x0830, 0x1234, 0x0FC1, 0x0830, 0, 0x07C1], 4);
        assert_eq!((svp.ram[1][0xC1], svp.a), (0x1234, 0x1234_0000));
    }

    #[test]
    fn a_pointer_goes_round_in_its_loop() {
        // RPL = 2: a loop of four. r0 = 6; three stores of A by (r0+).
        let svp = run(&[0x0840, 2, 0x1806, 0x0830, 0x55AA, 0x043C, 0x043C, 0x043C], 6);
        assert_eq!((svp.ram[0][6], svp.ram[0][7], svp.ram[0][4]), (0x55AA, 0x55AA, 0x55AA));
        assert_eq!(svp.pointers[0], 5);
    }

    #[test]
    fn a_call_comes_back() {
        // call 0x404; (back) A = 1 ... at 0x404: ret.
        let svp = run(&[0x4800, 0x0404, 0x0830, 0x0001, 0x0065], 3);
        assert_eq!((svp.a >> 16, svp.pc, svp.depth), (1, 0x404, 0));
    }

    #[test]
    fn it_draws_over_in_memory_both_can_reach() {
        // PMC = 0x180010, one on each time, drawing over; PM4 set to write
        // there; two words.
        let svp = run(&[0x08E0, 0x0010, 0x08E0, 0x0C18, 0x00C0, 0x08C0, 0x1204, 0x08C0, 0x0050], 5);
        assert_eq!((svp.read(0x30_0020), svp.read(0x30_0022)), (0x1204, 0x0050));
        let mut svp = svp;
        svp.dram[0x10] = 0xAAAA;
        svp.writes[4] = Pointer { addr: 0x10, mode: 0x0C18 };
        svp.put(&[0; 2], PM4, 0x1204);
        assert_eq!(svp.read(0x30_0020), 0x12A4);
        // The next pattern across is 32 words on.
        svp.writes[4] = Pointer { addr: 0x11, mode: 0x4018 };
        svp.put(&[0; 2], PM4, 1);
        assert_eq!(svp.writes[4].addr, 0x30);
    }

    #[test]
    fn a_command_of_two_words_arrives_whole() {
        // The game's wait: A = PM0; A &= 2; back if none; A &= 0; X = XST;
        // then round for ever.
        let words = [0x0038, 0xB802, 0x4D50, 0x0400, 0xB800, 0x001B, 0x4C00, 0x0406];
        let mut rom = vec![0; 0x2000];
        for (i, w) in words.iter().enumerate() {
            rom[0x800 + i * 2..0x802 + i * 2].copy_from_slice(&u16::to_be_bytes(*w));
        }
        for start in 1000..1100 {
            let mut svp = Svp::new();
            svp.run_to(start, &rom);
            svp.write_register(0xA1_5000, 0);
            // The 68000's next word is four of its clocks later.
            svp.run_to(start + 28, &rom);
            svp.write_register(0xA1_5002, 0x4F48);
            svp.run_to(start + 1000, &rom);
            assert_eq!(svp.regs[X], 0x4F48, "sent at {start}");
        }
    }

    #[test]
    fn a_half_given_address_can_be_dropped() {
        // PMC's address; a read of AL to nowhere; then PMC's address again
        // and its mode. A read of AL into X in between drops nothing.
        for (word, addr, mode) in [(0x000F, 0x22, 0x33), (0x001F, 0x33, 0x22)] {
            let svp = run(&[0x08E0, 0x11, word, 0x08E0, 0x22, 0x08E0, 0x33], 4);
            assert_eq!((svp.pmc.addr, svp.pmc.mode), (addr, mode));
        }
    }

    #[test]
    fn the_two_processors_leave_each_other_word() {
        let mut svp = Svp::new();
        svp.write_register(0xA1_5000, 0xCAFE);
        assert_eq!(svp.get(&[0; 2], PM0), 2);
        assert_eq!((svp.get(&[0; 2], PM0), svp.get(&[0; 2], XST)), (0, 0xCAFE));
        svp.put(&[0; 2], XST, 0xBEEF);
        assert_eq!((svp.read_register(0xA1_5004), svp.read_register(0xA1_5004), svp.read_register(0xA1_5002)), (1, 0, 0xBEEF));
    }
}
