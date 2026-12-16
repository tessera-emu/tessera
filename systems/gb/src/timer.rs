//! DIV/TIMA/TMA/TAC timer.
//!
//! Modeled the way the hardware works: a free-running 16-bit counter whose
//! upper byte is `DIV`, and `TIMA` increments on the *falling edge* of one
//! counter bit selected by `TAC`. Modeling the edge (rather than a simple
//! period) reproduces the well-known glitches where writing `DIV` or `TAC`
//! causes a spurious `TIMA` increment.
//!
//! After `TIMA` overflows it reads 0 for one M-cycle; then `TMA` is loaded
//! and the interrupt requested. Writing `TIMA` in the first cycle cancels
//! both; in the reload cycle a `TIMA` write is ignored and a `TMA` write
//! goes through to `TIMA` (Mooneye's `tima_reload`, `tima_write_reloading`,
//! `tma_write_reloading`).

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
    /// Falling edges of counter bits 8 and 3 (the serial clock, normal and
    /// the Color's fast) not yet taken.
    serial_edges: (u32, u32),
    /// Where `TIMA` is in an overflow.
    reload: Reload,
    /// CGB double speed (the counter runs at CPU speed).
    pub double_speed: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Reload {
    #[default]
    None,
    /// `TIMA` overflowed and reads 0; `TMA` goes in on the next M-cycle.
    Pending,
    /// This M-cycle `TMA` went in and the interrupt was requested.
    Reloading,
}

impl Timer {
    /// Counter value the DMG boot ROM leaves behind (DIV reads 0xAB).
    pub fn post_boot() -> Self {
        Self { counter: 0xABCC, ..Self::default() }
    }

    /// The timer as the CPU runs its first instruction. The counter has been
    /// running for 2 M-cycles by then: with that the real boot ROMs hand off
    /// with the counter Mooneye's `boot_div` expects.
    pub fn power_on() -> Self {
        Self { counter: 8, ..Self::default() }
    }

    /// Set the internal counter (DIV is its high byte), as a boot ROM leaves it.
    pub fn set_counter(&mut self, counter: u16) {
        self.counter = counter;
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

    /// On overflow `TIMA` reads 0, and the reload comes an M-cycle later.
    fn increment_tima(&mut self) {
        let (v, overflow) = self.tima.overflowing_add(1);
        self.tima = v;
        if overflow {
            self.reload = Reload::Pending;
        }
    }

    /// Advance by `cycles` T-cycles. Returns true if an interrupt fired.
    pub fn tick(&mut self, cycles: u64) -> bool {
        let mut irq = false;
        // The counter advances once per M-cycle (4 T-cycles) from the CPU's
        // point of view; stepping per M-cycle keeps edge detection exact.
        for _ in 0..cycles / 4 {
            match self.reload {
                Reload::Reloading => self.reload = Reload::None,
                Reload::Pending => {
                    self.tima = self.tma;
                    self.reload = Reload::Reloading;
                    irq = true;
                }
                Reload::None => {}
            }
            let before = self.signal();
            let mask = if self.double_speed { APU_BIT_DOUBLE } else { APU_BIT };
            let old = self.counter;
            self.counter = self.counter.wrapping_add(4);
            self.count_edges(old, self.counter, mask);
            if before && !self.signal() {
                self.increment_tima();
            }
        }
        irq
    }

    /// Note the falling edges the APU and serial port clock from as the
    /// counter goes from `old` to `new`.
    fn count_edges(&mut self, old: u16, new: u16, apu_bit: u16) {
        let fell = old & !new;
        if fell & apu_bit != 0 {
            self.apu_events += 1;
        }
        if fell & 1 << 8 != 0 {
            self.serial_edges.0 += 1;
        }
        if fell & 1 << 3 != 0 {
            self.serial_edges.1 += 1;
        }
    }

    /// Frame-sequencer clocks for the APU since the last call.
    pub fn take_apu_events(&mut self) -> u32 {
        std::mem::take(&mut self.apu_events)
    }

    /// Serial clock edges since the last call: (8192 Hz, 262144 Hz).
    pub fn take_serial_edges(&mut self) -> (u32, u32) {
        std::mem::take(&mut self.serial_edges)
    }

    pub fn read(&self, addr: u16) -> u8 {
        match addr {
            0xFF04 => (self.counter >> 8) as u8,
            0xFF05 => self.tima,
            0xFF06 => self.tma,
            _ => self.tac | 0xF8,
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        let before = self.signal();
        match addr {
            0xFF04 => {
                let mask = if self.double_speed { APU_BIT_DOUBLE } else { APU_BIT };
                self.count_edges(self.counter, 0, mask);
                self.counter = 0;
            }
            0xFF05 => match self.reload {
                Reload::Reloading => {}
                Reload::Pending => {
                    self.reload = Reload::None;
                    self.tima = value;
                }
                Reload::None => self.tima = value,
            },
            0xFF06 => {
                self.tma = value;
                if self.reload == Reload::Reloading {
                    self.tima = value;
                }
            }
            _ => self.tac = value & 0b111,
        }
        // Resetting DIV or changing TAC can produce a falling edge.
        if before && !self.signal() {
            self.increment_tima();
        }
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u16(self.counter);
        w.u8(self.tima);
        w.u8(self.tma);
        w.u8(self.tac);
        w.u8(self.reload as u8);
    }

    /// `version` 7 added the reload state.
    pub fn load(&mut self, r: &mut StateReader, version: u16) -> Result<(), StateError> {
        self.counter = r.u16()?;
        self.tima = r.u8()?;
        self.tma = r.u8()?;
        self.tac = r.u8()?;
        self.reload = match if version >= 7 { r.u8()? } else { 0 } {
            1 => Reload::Pending,
            2 => Reload::Reloading,
            _ => Reload::None,
        };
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

    /// A timer one M-cycle from overflowing (TIMA = 0xFF, watching bit 3).
    fn about_to_overflow() -> Timer {
        let mut t = Timer::default();
        t.write(0xFF06, 0xF0);
        t.write(0xFF05, 0xFF);
        t.write(0xFF07, 0b101);
        t.tick(12);
        t
    }

    #[test]
    fn overflow_reads_zero_then_reloads_tma_and_requests_irq() {
        let mut t = about_to_overflow();
        assert!(!t.tick(4));
        assert_eq!(t.read(0xFF05), 0x00);
        assert!(t.tick(4));
        assert_eq!(t.read(0xFF05), 0xF0);
    }

    #[test]
    fn tima_write_while_zero_cancels_the_reload() {
        let mut t = about_to_overflow();
        t.tick(4);
        t.write(0xFF05, 0x12);
        assert!(!t.tick(4));
        assert_eq!(t.read(0xFF05), 0x12);
    }

    #[test]
    fn reload_cycle_ignores_tima_writes_and_takes_tma_writes() {
        let mut t = about_to_overflow();
        t.tick(8);
        t.write(0xFF05, 0x12);
        assert_eq!(t.read(0xFF05), 0xF0);
        t.write(0xFF06, 0x34);
        assert_eq!(t.read(0xFF05), 0x34);
        t.tick(4);
        t.write(0xFF05, 0x56);
        assert_eq!(t.read(0xFF05), 0x56);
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
