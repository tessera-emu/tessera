//! The memory bus abstraction CPU front ends talk to.
//!
//! Addresses are `u64` so the same trait covers 16-bit machines and the
//! 64-bit effective addresses of the PS3/Xbox 360. Wider accesses default to
//! composing byte accesses; systems override them when the hardware has real
//! 16/32/64-bit buses (and for speed). Endianness is the caller's choice:
//! use the `_le` or `_be` variant that matches the guest CPU.

pub trait Bus {
    fn read8(&mut self, addr: u64) -> u8;
    fn write8(&mut self, addr: u64, value: u8);

    /// Run the hardware around the CPU for `cycles` clocks. A CPU that
    /// times its own memory accesses calls this between them, so the rest
    /// of the machine sees each access at the right moment. Defaults to
    /// nothing, for systems that advance time per instruction instead.
    fn tick(&mut self, _cycles: u32) {}

    /// The CPU's 16-bit increment/decrement unit put `addr` on the address
    /// bus without a read or write (the SM83's `INC rr`, `DEC rr`, `(HL+)`,
    /// stack pointer and PC steps), in the current M-cycle. The Game Boy's
    /// OAM corruption bug depends on it. Defaults to nothing.
    fn idu(&mut self, _addr: u16) {}

    /// Side-effect-free read for debuggers. Defaults to `0xFF` (open bus).
    fn peek8(&self, _addr: u64) -> u8 {
        0xFF
    }

    fn read16_le(&mut self, addr: u64) -> u16 {
        u16::from_le_bytes([self.read8(addr), self.read8(addr.wrapping_add(1))])
    }
    fn write16_le(&mut self, addr: u64, value: u16) {
        let [a, b] = value.to_le_bytes();
        self.write8(addr, a);
        self.write8(addr.wrapping_add(1), b);
    }

    fn read16_be(&mut self, addr: u64) -> u16 {
        u16::from_be_bytes([self.read8(addr), self.read8(addr.wrapping_add(1))])
    }
    fn write16_be(&mut self, addr: u64, value: u16) {
        let [a, b] = value.to_be_bytes();
        self.write8(addr, a);
        self.write8(addr.wrapping_add(1), b);
    }

    fn read32_le(&mut self, addr: u64) -> u32 {
        let lo = self.read16_le(addr) as u32;
        let hi = self.read16_le(addr.wrapping_add(2)) as u32;
        lo | (hi << 16)
    }
    fn write32_le(&mut self, addr: u64, value: u32) {
        self.write16_le(addr, value as u16);
        self.write16_le(addr.wrapping_add(2), (value >> 16) as u16);
    }

    fn read32_be(&mut self, addr: u64) -> u32 {
        let hi = self.read16_be(addr) as u32;
        let lo = self.read16_be(addr.wrapping_add(2)) as u32;
        (hi << 16) | lo
    }
    fn write32_be(&mut self, addr: u64, value: u32) {
        self.write16_be(addr, (value >> 16) as u16);
        self.write16_be(addr.wrapping_add(2), value as u16);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Ram([u8; 16]);
    impl Bus for Ram {
        fn read8(&mut self, addr: u64) -> u8 {
            self.0[addr as usize]
        }
        fn write8(&mut self, addr: u64, value: u8) {
            self.0[addr as usize] = value;
        }
    }

    #[test]
    fn endianness_round_trips() {
        let mut ram = Ram([0; 16]);
        ram.write32_be(0, 0x1234_5678);
        assert_eq!(ram.0[..4], [0x12, 0x34, 0x56, 0x78]);
        assert_eq!(ram.read32_le(0), 0x7856_3412);
        ram.write16_le(8, 0xBEEF);
        assert_eq!(ram.read16_be(8), 0xEFBE);
    }
}
