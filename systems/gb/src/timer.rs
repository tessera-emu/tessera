//! DIV/TIMA/TMA/TAC timer.
//!
//! Modeled the way the hardware works: a free-running 16-bit counter whose
//! upper byte is `DIV`, and `TIMA` increments on the *falling edge* of one
//! counter bit selected by `TAC`. Modeling the edge (rather than a simple
//! period) reproduces the well-known glitches where writing `DIV` or `TAC`
//! causes a spurious `TIMA` increment.
//!
//! Not yet modeled: the 4-cycle delay between `TIMA` overflow and the
//! `TMA` reload / interrupt request.

use tessera_core::{StateError, StateReader, StateWriter};

/// The counter bit whose falling edge clocks the APU frame sequencer (512 Hz);
/// in CGB double speed the next one up, so it stays 512 Hz.
const APU_BIT: u16 = 1 << 12;
const APU_BIT_DOUBLE: u16 = 1 << 13;

#[derive(Debug, Clone, Default)]
pub struct Timer {
    counter: u16,
    tima: u8,
    tma: u8,
    tac: u8,
    /// Falling edges of counter bit 12 (DIV bit 4) not yet passed on to the
    /// APU, which clocks its frame sequencer from them.
    apu_events: u32,
    /// CGB double speed (the counter runs at CPU speed).
    pub double_speed: bool,
}

impl Timer {
    /// Counter value the DMG boot ROM leaves behind (DIV reads 0xAB).
    pub fn post_boot() -> Self {
        Self { counter: 0xABCC, ..Self::default() }
    }

    /// The counter bit TAC currently watches, if the timer is enabled.
    fn signal(&self) -> bool {
        if self.tac & 0b100 == 0 {
            return false;
        }
        let bit = match self.tac & 0b11 {
            0 => 9, // 4096 Hz
            1 => 3, // 262144 Hz
            2 => 5, // 65536 Hz
            _ => 7, // 16384 Hz
        };
        self.counter & (1 << bit) != 0
    }

    /// Returns true on overflow (timer interrupt requested).
    fn increment_tima(&mut self) -> bool {
        let (v, overflow) = self.tima.overflowing_add(1);
        self.tima = if overflow { self.tma } else { v };
        overflow
    }

    /// Advance by `cycles` T-cycles. Returns true if an interrupt fired.
    pub fn tick(&mut self, cycles: u64) -> bool {
        let mut irq = false;
        // The counter advances once per M-cycle (4 T-cycles) from the CPU's
        // point of view; stepping per M-cycle keeps edge detection exact.
        for _ in 0..cycles / 4 {
            let before = self.signal();
            let mask = if self.double_speed { APU_BIT_DOUBLE } else { APU_BIT };
            let apu_bit = self.counter & mask != 0;
            self.counter = self.counter.wrapping_add(4);
            if apu_bit && self.counter & mask == 0 {
                self.apu_events += 1;
            }
            if before && !self.signal() {
                irq |= self.increment_tima();
            }
        }
        irq
    }

    /// Frame-sequencer clocks for the APU since the last call.
    pub fn take_apu_events(&mut self) -> u32 {
        std::mem::take(&mut self.apu_events)
    }

    pub fn read(&self, addr: u16) -> u8 {
        match addr {
            0xFF04 => (self.counter >> 8) as u8,
            0xFF05 => self.tima,
            0xFF06 => self.tma,
            _ => self.tac | 0xF8,
        }
    }

    /// Returns true if the write caused an overflow interrupt.
    pub fn write(&mut self, addr: u16, value: u8) -> bool {
        let before = self.signal();
        match addr {
            0xFF04 => {
                if self.counter & APU_BIT != 0 {
                    self.apu_events += 1;
                }
                self.counter = 0;
            }
            0xFF05 => self.tima = value,
            0xFF06 => self.tma = value,
            _ => self.tac = value & 0b111,
        }
        // Resetting DIV or changing TAC can produce a falling edge.
        if before && !self.signal() { self.increment_tima() } else { false }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u16(self.counter);
        w.u8(self.tima);
        w.u8(self.tma);
        w.u8(self.tac);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.counter = r.u16()?;
        self.tima = r.u8()?;
        self.tma = r.u8()?;
        self.tac = r.u8()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tima_rate_matches_tac() {
        let mut t = Timer::default();
        t.write(0xFF07, 0b101); // enabled, 262144 Hz = every 16 T-cycles
        t.tick(16 * 10);
        assert_eq!(t.read(0xFF05), 10);
    }

    #[test]
    fn overflow_reloads_tma_and_requests_irq() {
        let mut t = Timer::default();
        t.write(0xFF06, 0xF0);
        t.write(0xFF05, 0xFF);
        t.write(0xFF07, 0b101);
        assert!(t.tick(16));
        assert_eq!(t.read(0xFF05), 0xF0);
    }

    #[test]
    fn div_write_falling_edge_increments_tima() {
        let mut t = Timer::default();
        t.write(0xFF07, 0b101); // watches bit 3
        t.tick(8); // counter = 8, bit 3 set
        assert_eq!(t.read(0xFF05), 0);
        t.write(0xFF04, 0); // reset: bit 3 falls
        assert_eq!(t.read(0xFF05), 1);
    }

    #[test]
    fn div_is_upper_byte() {
        let mut t = Timer::default();
        t.tick(256 * 3);
        assert_eq!(t.read(0xFF04), 3);
    }
}
