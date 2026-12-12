//! HuC-3 (Hudson): ROM and RAM banking, a clock kept by a small 4-bit MCU,
//! a tone generator and an infrared port (Pan Docs, "HuC-3"; mGBA's
//! `huc-3.c` for what the MCU answers).
//!
//! The MCU's memory is 256 nibbles; the clock lives at 0x10-0x12 (minute of
//! the day, 0-1439) and 0x13-0x15 (day counter). It runs on emulated time,
//! like the MBC3 clock, and catches up on real time when a save is loaded.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::CLOCK_HZ;

const MINUTE: u64 = 60 * CLOCK_HZ;
const MINUTES_PER_DAY: u32 = 1440;

#[derive(Debug, Clone)]
pub struct Huc3 {
    pub rom_bank: u8,
    pub ram_bank: u8,
    /// What 0xA000-0xBFFF shows (0x0000 writes): 0x0/0xA RAM, 0xB command,
    /// 0xC response, 0xD semaphore, 0xE infrared.
    mode: u8,
    /// Command (bits 6-4) and argument or result (bits 3-0).
    value: u8,
    /// Access address into `mem`.
    index: u8,
    mem: [u8; 256],
    /// T-cycles towards the next minute.
    sub_minute: u64,
}

impl Default for Huc3 {
    fn default() -> Self {
        Self {
            rom_bank: 1,
            ram_bank: 0,
            mode: 0,
            value: 0,
            index: 0,
            mem: [0; 256],
            sub_minute: 0,
        }
    }
}

impl Huc3 {
    /// Writes to 0x0000-0x7FFF.
    pub fn write_register(&mut self, addr: u16, value: u8) {
        match addr {
            0x0000..=0x1FFF => self.mode = value & 0x0F,
            0x2000..=0x3FFF => self.rom_bank = value & 0x7F,
            0x4000..=0x5FFF => self.ram_bank = value & 0x0F,
            _ => {}
        }
    }

    /// Whether 0xA000-0xBFFF reads cart RAM, and whether it may be written.
    pub fn ram_access(&self) -> Option<bool> {
        match self.mode {
            0x0 => Some(false),
            0xA => Some(true),
            _ => None,
        }
    }

    /// A read of 0xA000-0xBFFF in a register mode. D7 isn't wired to the
    /// chip, so it reads high (open bus).
    pub fn read_io(&self) -> u8 {
        match self.mode {
            0xB | 0xC => 0x80 | self.value,
            // Always ready: commands run at once.
            0xD => 0x81,
            // Infrared: no light seen.
            0xE => 0xC0,
            _ => 0xFF,
        }
    }

    /// A write to 0xA000-0xBFFF in a register mode.
    pub fn write_io(&mut self, value: u8) {
        match self.mode {
            0xB => self.value = value & 0x7F,
            // Clearing bit 0 asks the MCU to run the command.
            0xD if value & 1 == 0 => self.execute(),
            _ => {}
        }
    }

    fn execute(&mut self) {
        let arg = self.value & 0x0F;
        match self.value >> 4 {
            // Read, then step the address.
            1 => {
                self.value = 0x10 | (self.mem[self.index as usize] & 0x0F);
                self.index = self.index.wrapping_add(1);
            }
            // Write, then step the address.
            3 => {
                self.mem[self.index as usize] = arg;
                self.index = self.index.wrapping_add(1);
            }
            4 => self.index = (self.index & 0xF0) | arg,
            5 => self.index = (self.index & 0x0F) | (arg << 4),
            6 => {
                match arg {
                    // Copy the clock out to 0x00-0x05, or set it from there.
                    0x0 => self.mem.copy_within(0x10..0x16, 0x00),
                    0x1 => {
                        self.mem.copy_within(0x00..0x06, 0x10);
                        self.sub_minute = 0;
                    }
                    // 0x2: a status request (the games want 1, below); 0xE:
                    // the tone generator, which isn't played.
                    _ => {}
                }
                self.value = 0x61;
            }
            _ => {}
        }
    }

    fn nibbles(&self, at: usize) -> u32 {
        self.mem[at] as u32 | (self.mem[at + 1] as u32) << 4 | (self.mem[at + 2] as u32) << 8
    }

    fn set_nibbles(&mut self, at: usize, v: u32) {
        for i in 0..3 {
            self.mem[at + i] = (v >> (4 * i)) as u8 & 0x0F;
        }
    }

    fn add_minutes(&mut self, minutes: u64) {
        let total = self.nibbles(0x10) as u64 + minutes;
        let days = self.nibbles(0x13) as u64 + total / MINUTES_PER_DAY as u64;
        self.set_nibbles(0x10, (total % MINUTES_PER_DAY as u64) as u32);
        self.set_nibbles(0x13, (days & 0xFFF) as u32);
    }

    /// The clock: minutes into the day, and days.
    pub fn time(&self) -> (u32, u32) {
        (self.nibbles(0x10), self.nibbles(0x13))
    }

    /// Set the clock to `minutes` and `days` as they were `ago` seconds
    /// ago, so it carries on from there.
    pub fn set_time(&mut self, minutes: u32, days: u32, ago: u64) {
        self.set_nibbles(0x10, minutes % MINUTES_PER_DAY);
        self.set_nibbles(0x13, days & 0xFFF);
        self.sub_minute = 0;
        self.add_minutes(ago / 60);
    }

    pub fn tick(&mut self, cycles: u64) {
        self.sub_minute += cycles;
        if self.sub_minute >= MINUTE {
            let minutes = self.sub_minute / MINUTE;
            self.sub_minute %= MINUTE;
            self.add_minutes(minutes);
        }
    }

    /// mGBA's save suffix: the MCU's memory two nibbles a byte, then the
    /// UNIX time it was saved at.
    pub fn save_suffix(&self, now: u64) -> Vec<u8> {
        let mut out: Vec<u8> = self
            .mem
            .chunks(2)
            .map(|p| p[0] & 0x0F | p[1] << 4)
            .collect();
        out.extend_from_slice(&now.to_le_bytes());
        out
    }

    pub fn load_suffix(&mut self, data: &[u8], now: u64) {
        if data.len() < 0x88 {
            return;
        }
        for (i, b) in data[..0x80].iter().enumerate() {
            self.mem[i * 2] = b & 0x0F;
            self.mem[i * 2 + 1] = b >> 4;
        }
        let saved_at = u64::from_le_bytes(data[0x80..0x88].try_into().unwrap());
        self.add_minutes(now.saturating_sub(saved_at) / 60);
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u8(self.rom_bank);
        w.u8(self.ram_bank);
        w.u8(self.mode);
        w.u8(self.value);
        w.u8(self.index);
        w.bytes(&self.mem);
        w.u64(self.sub_minute);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.rom_bank = r.u8()?;
        self.ram_bank = r.u8()?;
        self.mode = r.u8()?;
        self.value = r.u8()?;
        self.index = r.u8()?;
        r.bytes_into(&mut self.mem)?;
        self.sub_minute = r.u64()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(h: &mut Huc3, cmd: u8) -> u8 {
        h.write_register(0, 0x0B);
        h.write_io(cmd);
        h.write_register(0, 0x0D);
        h.write_io(0xFE);
        h.write_register(0, 0x0C);
        h.read_io() & 0x0F
    }

    #[test]
    fn clock_reads_and_sets_through_the_mcu() {
        let mut h = Huc3::default();
        assert_eq!(command(&mut h, 0x62), 1, "status request answers 1");
        // Set 23:59 on day 2: write 0x00-0x05 then copy them to the clock.
        command(&mut h, 0x40);
        command(&mut h, 0x50);
        for n in [0xF, 0x9, 0x5, 0x2, 0x0, 0x0] {
            command(&mut h, 0x30 | n); // 1439 = 0x59F, day 2
        }
        command(&mut h, 0x61);
        h.tick(MINUTE);
        // Copy the clock out and read it back.
        command(&mut h, 0x60);
        command(&mut h, 0x40);
        command(&mut h, 0x50);
        let got: Vec<u8> = (0..6).map(|_| command(&mut h, 0x10)).collect();
        assert_eq!(got, [0, 0, 0, 3, 0, 0], "midnight of day 3");
    }

    #[test]
    fn save_suffix_round_trips_and_catches_up() {
        let mut h = Huc3::default();
        h.add_minutes(10);
        let mut suffix = h.save_suffix(1000);
        let mut other = Huc3::default();
        other.load_suffix(&suffix, 1000 + 120);
        assert_eq!(other.nibbles(0x10), 12);
        suffix.truncate(10);
        other.load_suffix(&suffix, 0); // too short: ignored
        assert_eq!(other.nibbles(0x10), 12);
    }
}
