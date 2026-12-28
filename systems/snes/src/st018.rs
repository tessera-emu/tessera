//! Seta's ST018, in Hayazashi Nidan Morita Shougi 2: an ARM processor
//! with its own program, data and memory, which plays the game's shogi.
//! The console and the chip pass bytes through a mailbox each way, at
//! `$3800` to `$3804`.
//!
//! The processor is [the Game Boy Advance's](tessera_cpu::arm7tdmi), kept
//! out of Thumb state, which this older ARM doesn't have. After bsnes's
//! (`sfc/coprocessor/armdsp`, GPL-3.0-or-later), which says of its
//! timing that none of it could be measured: the chip's program can't be
//! changed to test with.

use tessera_core::{StateError, StateReader, StateWriter};
use tessera_cpu::arm7tdmi::{Access, ArmBus, Cpu, FLAG_T};

pub const PROGRAM_BYTES: usize = 0x2_0000;
pub const DATA_BYTES: usize = 0x8000;
const RAM_BYTES: usize = 0x4000;

/// The chip's crystal: a bus cycle of the processor is one of its ticks.
const RATE: i64 = 21_440_000;
/// How long the chip takes to come out of reset.
const BOOT: u32 = 65_536;

/// What the processor reaches: its memories and its side of the mailbox.
#[derive(Clone, PartialEq, Debug)]
struct Inside {
    program: Vec<u8>,
    data: Vec<u8>,
    ram: Vec<u8>,
    to_arm: Option<u8>,
    to_console: Option<u8>,
    timer: u32,
    timer_latch: u32,
    /// The console holding the chip in reset.
    reset: bool,
    ready: bool,
    signal: bool,
    /// The last instruction fetched, which is what nothing reads as.
    fetched: u32,
    /// Cycles since they were last counted.
    ticks: i64,
}

impl Inside {
    fn status(&self) -> u8 {
        self.to_console.is_some() as u8 | (self.signal as u8) << 2 | (self.to_arm.is_some() as u8) << 3 | (self.ready as u8) << 7
    }

    fn tick(&mut self) {
        self.ticks += 1;
        self.timer = self.timer.saturating_sub(1);
    }

    fn word(memory: &[u8], addr: u32) -> u32 {
        let at = addr as usize & (memory.len() - 1) & !3;
        u32::from_le_bytes(memory[at..at + 4].try_into().expect("four bytes"))
    }

    /// A read of `size` bytes: 4, 1, or 2, which this processor has no
    /// instruction for.
    fn get(&mut self, addr: u32, size: u8) -> u32 {
        self.tick();
        let memory = match addr >> 29 {
            0 => &self.program,
            5 => &self.data,
            7 => &self.ram,
            2 => return self.mailbox(addr),
            3 => return 0x4040_4001,
            _ => return self.fetched,
        };
        match size {
            4 => Self::word(memory, addr),
            1 => memory[addr as usize & (memory.len() - 1)] as u32,
            _ => 0,
        }
    }

    fn mailbox(&mut self, addr: u32) -> u32 {
        match addr & 0xE000_003F {
            0x4000_0010 => self.to_arm.take().unwrap_or(0) as u32,
            0x4000_0020 => self.status() as u32,
            _ => 0,
        }
    }

    fn set(&mut self, addr: u32, size: u8, value: u32) {
        self.tick();
        match addr >> 29 {
            7 => {
                let at = addr as usize & (RAM_BYTES - 1);
                match size {
                    4 => self.ram[at & !3..(at & !3) + 4].copy_from_slice(&value.to_le_bytes()),
                    1 => self.ram[at] = value as u8,
                    _ => {}
                }
            }
            2 => {
                let byte = value & 0xFF;
                match addr & 0xE000_003F {
                    0x4000_0000 => self.to_console = Some(byte as u8),
                    0x4000_0010 => self.signal = true,
                    0x4000_0020 => self.timer_latch = self.timer_latch & 0xFF_FF00 | byte,
                    0x4000_0024 => self.timer_latch = self.timer_latch & 0xFF_00FF | byte << 8,
                    0x4000_0028 => self.timer_latch = self.timer_latch & 0x00_FFFF | byte << 16,
                    0x4000_002C => self.timer = self.timer_latch,
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl ArmBus for Inside {
    fn read8(&mut self, addr: u32, _: Access) -> u8 {
        self.get(addr, 1) as u8
    }

    fn read16(&mut self, addr: u32, _: Access) -> u16 {
        self.get(addr, 2) as u16
    }

    fn read32(&mut self, addr: u32, access: Access) -> u32 {
        let value = self.get(addr, 4);
        if access.code {
            self.fetched = value;
        }
        value
    }

    fn write8(&mut self, addr: u32, value: u8, _: Access) {
        self.set(addr, 1, value as u32);
    }

    fn write16(&mut self, addr: u32, value: u16, _: Access) {
        self.set(addr, 2, value as u32);
    }

    fn write32(&mut self, addr: u32, value: u32, _: Access) {
        self.set(addr, 4, value);
    }

    fn idle(&mut self) {
        self.tick();
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct St018 {
    cpu: Cpu,
    inside: Inside,
    loaded: bool,
    /// Ticks left of coming out of reset.
    boot: u32,
    /// The console's time not yet spent, in ticks times its rate.
    clock: i64,
    console_rate: i64,
}

impl St018 {
    pub fn new(console_rate: u32) -> Self {
        let inside = Inside {
            program: vec![0; PROGRAM_BYTES],
            data: vec![0; DATA_BYTES],
            ram: vec![0; RAM_BYTES],
            to_arm: None,
            to_console: None,
            timer: 0,
            timer_latch: 0,
            reset: false,
            ready: false,
            signal: false,
            fetched: 0,
            ticks: 0,
        };
        Self { cpu: Cpu::new(), inside, loaded: false, boot: BOOT, clock: 0, console_rate: console_rate as i64 }
    }

    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// The chip's file: its program, then its data.
    pub fn set_program(&mut self, file: &[u8]) -> Result<(), String> {
        if file.len() != PROGRAM_BYTES + DATA_BYTES {
            return Err(format!("the ST018's file is {} bytes, not {}", PROGRAM_BYTES + DATA_BYTES, file.len()));
        }
        self.inside.program.copy_from_slice(&file[..PROGRAM_BYTES]);
        self.inside.data.copy_from_slice(&file[PROGRAM_BYTES..]);
        self.loaded = true;
        Ok(())
    }

    pub fn power(&mut self) {
        self.inside.ram.fill(0);
        self.inside.reset = false;
        self.clock = 0;
        self.restart();
    }

    /// The chip's own reset, which the console can ask for.
    fn restart(&mut self) {
        self.cpu = Cpu::new();
        self.boot = BOOT;
        let inside = &mut self.inside;
        (inside.ready, inside.signal, inside.timer, inside.timer_latch, inside.to_arm, inside.to_console, inside.fetched) = (false, false, 0, 0, None, None, 0);
    }

    pub fn set_console_rate(&mut self, rate: u32) {
        self.console_rate = rate as i64;
    }

    pub fn run(&mut self, clocks: u64) {
        if !self.loaded {
            return;
        }
        self.clock += clocks as i64 * RATE;
        while self.clock >= self.console_rate {
            let ticks = self.clock / self.console_rate;
            let spent = if self.inside.reset {
                ticks
            } else if !self.inside.ready {
                let spent = ticks.min(self.boot as i64);
                self.boot -= spent as u32;
                if self.boot == 0 {
                    self.inside.ready = true;
                    self.inside.ticks = 0;
                    self.cpu.reset(&mut self.inside);
                    spent + self.inside.ticks
                } else {
                    spent
                }
            } else {
                self.inside.ticks = 0;
                if self.cpu.cpsr & FLAG_T != 0 {
                    // This ARM has no Thumb state to go into.
                    self.cpu.cpsr &= !FLAG_T;
                    let pc = self.cpu.r[15];
                    self.cpu.jump(&mut self.inside, pc);
                }
                self.cpu.step(&mut self.inside);
                self.inside.ticks
            };
            self.inside.ticks = 0;
            self.clock -= spent * self.console_rate;
        }
    }

    /// The console's read, anywhere in `$3800` to `$38FF`.
    pub fn read(&mut self, addr: u16) -> u8 {
        match addr & 0xFF06 {
            0x3800 => self.inside.to_console.take().unwrap_or(0),
            0x3802 => {
                self.inside.signal = false;
                0
            }
            0x3804 => self.inside.status(),
            _ => 0,
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        match addr & 0xFF06 {
            0x3802 => self.inside.to_arm = Some(value),
            0x3804 => {
                let hold = value & 1 != 0;
                if !self.inside.reset && hold {
                    self.restart();
                }
                self.inside.reset = hold;
            }
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        self.cpu.save(w);
        let i = &self.inside;
        w.bytes(&i.ram);
        for mail in [i.to_arm, i.to_console] {
            w.bool(mail.is_some());
            w.u8(mail.unwrap_or(0));
        }
        w.u32(i.timer);
        w.u32(i.timer_latch);
        w.bool(i.reset);
        w.bool(i.ready);
        w.bool(i.signal);
        w.u32(i.fetched);
        w.u32(self.boot);
        w.u64(self.clock as u64);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.cpu.load(r)?;
        let i = &mut self.inside;
        r.bytes_into(&mut i.ram)?;
        for mail in [&mut i.to_arm, &mut i.to_console] {
            let (there, byte) = (r.bool()?, r.u8()?);
            *mail = there.then_some(byte);
        }
        i.timer = r.u32()?;
        i.timer_latch = r.u32()?;
        i.reset = r.bool()?;
        i.ready = r.bool()?;
        i.signal = r.bool()?;
        i.fetched = r.u32()?;
        self.boot = r.u32()?;
        self.clock = r.u64()? as i64;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONSOLE: u32 = 21_477_272;

    /// A chip with a program of these instructions.
    fn made(program: &[u32]) -> St018 {
        let mut file = vec![0u8; PROGRAM_BYTES + DATA_BYTES];
        for (n, word) in program.iter().enumerate() {
            file[n * 4..n * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        file[PROGRAM_BYTES..PROGRAM_BYTES + 4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
        let mut chip = St018::new(CONSOLE);
        assert!(chip.set_program(&file[1..]).is_err());
        chip.set_program(&file).unwrap();
        chip.power();
        chip
    }

    #[test]
    fn the_chip_answers_the_console_through_the_mailbox() {
        // Wait for a byte from the console, add one, send it back, and
        // say so; then the same again.
        let mut chip = made(&[
            0xE3A0_1101, // mov r1, #$40000000
            0xE591_0020, // ldr r0, [r1, #$20]
            0xE310_0008, // tst r0, #8
            0x0AFF_FFFC, // beq the ldr
            0xE5D1_0010, // ldrb r0, [r1, #$10]
            0xE280_0001, // add r0, r0, #1
            0xE5C1_0000, // strb r0, [r1]
            0xE5C1_0010, // strb r0, [r1, #$10]
            0xEAFF_FFF7, // b the ldr
        ]);
        assert_eq!(chip.read(0x3804), 0, "not ready until it has come out of reset");
        chip.run(BOOT as u64 / 2);
        assert_eq!(chip.read(0x3804), 0);
        chip.run(BOOT as u64);
        assert_eq!(chip.read(0x3804), 0x80);
        chip.write(0x3802, 0x41);
        assert_eq!(chip.read(0x38F4), 0x88, "the registers are everywhere in the page");
        chip.run(200);
        assert_eq!(chip.read(0x3804), 0x85, "taken, answered, and the signal raised");
        assert_eq!((chip.read(0x3800), chip.read(0x3800)), (0x42, 0), "a byte is read once");
        chip.read(0x3802);
        assert_eq!(chip.read(0x3804), 0x80);
        // A state taken now goes on the same.
        let mut w = StateWriter::new();
        chip.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut other = made(&[]);
        other.inside.program = chip.inside.program.clone();
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(other, chip);
        // The console's reset holds the chip, and it starts over after.
        chip.write(0x3804, 1);
        chip.write(0x3802, 0x10);
        chip.run(4 * BOOT as u64);
        assert_eq!(chip.read(0x3804), 0x08, "held");
        chip.write(0x3804, 0);
        chip.run(2 * BOOT as u64);
        assert_eq!((chip.read(0x3804), chip.read(0x3800)), (0x85, 0x11));
    }

    #[test]
    fn the_chips_memories_are_where_the_program_expects() {
        // Copy a word of the data ROM into the memory, and read back a
        // byte of it; read the fixed word, and where nothing is.
        let mut chip = made(&[
            0xE3A0_120A, // mov r1, #$A0000000
            0xE591_0000, // ldr r0, [r1]
            0xE3A0_220E, // mov r2, #$E0000000
            0xE582_0004, // str r0, [r2, #4]
            0xE5D2_3005, // ldrb r3, [r2, #5]
            0xE3A0_4206, // mov r4, #$60000000
            0xE594_4000, // ldr r4, [r4]
            0xE3A0_5202, // mov r5, #$20000000
            0xE595_5000, // ldr r5, [r5]
            0xEAFF_FFFE, // b here
            0xE1A0_0000, // nop
        ]);
        chip.run(BOOT as u64 + 500);
        assert_eq!(chip.inside.ram[4..8], [0x78, 0x56, 0x34, 0x12]);
        assert_eq!((chip.cpu.r[3], chip.cpu.r[4]), (0x56, 0x4040_4001));
        assert_eq!(chip.cpu.r[5], 0xE1A0_0000, "nothing there: the instruction last fetched");
    }
}
