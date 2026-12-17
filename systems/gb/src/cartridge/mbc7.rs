// The EEPROM is ported from mGBA's src/gb/mbc/mbc.c,
// Copyright (c) 2013-2016 Jeffrey Pfau.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! MBC7 (Kirby Tilt 'n' Tumble, Command Master): a 2-axis accelerometer and
//! a 256-byte 93LC56 EEPROM, both reached through registers at 0xA000-0xAFFF
//! (Pan Docs, "MBC7"; the EEPROM state machine is a port of mGBA's).
//!
//! The EEPROM is the cartridge's save: `Cartridge::ram` holds its 128
//! 16-bit words, high byte first.

use tessera_core::{StateError, StateReader, StateWriter};

/// The accelerometer at rest, and how far one g moves it.
const CENTER: f32 = 0x81D0 as f32;
const ONE_G: f32 = 0x70 as f32;

// EEPROM pins in the 0xAx8x register.
const DO: u8 = 0x01;
const DI: u8 = 0x02;
const CLK: u8 = 0x40;
const CS: u8 = 0x80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Eeprom {
    Idle,
    /// Shifting in the 10 command bits after the start bit.
    Command,
    /// Shifting out a word.
    Out,
    Write,
    WriteAll,
}

#[derive(Debug, Clone)]
pub struct Mbc7 {
    pub rom_bank: u8,
    /// Both enables: 0x0A at 0x0000 and 0x40 at 0x4000.
    enable1: bool,
    enable2: bool,
    /// The tilt the player is giving, each axis -1 to 1 (right and down
    /// positive).
    tilt: (f32, f32),
    /// The last latched sample; 0x8000 before the first.
    x: u16,
    y: u16,
    /// 0x55 was written to Ax0x, so Ax1x can latch.
    armed: bool,
    pins: u8,
    state: Eeprom,
    shift: u32,
    bits: u8,
    address: u8,
    writable: bool,
}

impl Default for Mbc7 {
    fn default() -> Self {
        Self {
            rom_bank: 1,
            enable1: false,
            enable2: false,
            tilt: (0.0, 0.0),
            x: 0x8000,
            y: 0x8000,
            armed: false,
            pins: DO,
            state: Eeprom::Idle,
            shift: 0,
            bits: 0,
            address: 0,
            writable: false,
        }
    }
}

impl Mbc7 {
    pub fn set_tilt(&mut self, x: f32, y: f32) {
        self.tilt = (x.clamp(-1.0, 1.0), y.clamp(-1.0, 1.0));
    }

    pub fn write_register(&mut self, addr: u16, value: u8) {
        match addr {
            0x0000..=0x1FFF => self.enable1 = value == 0x0A,
            0x2000..=0x3FFF => self.rom_bank = value & 0x7F,
            0x4000..=0x5FFF => self.enable2 = value == 0x40,
            _ => {}
        }
    }

    fn enabled(&self) -> bool {
        self.enable1 && self.enable2
    }

    pub fn read_io(&self, addr: u16) -> u8 {
        if !self.enabled() || addr >= 0xB000 {
            return 0xFF;
        }
        match addr & 0xF0 {
            0x20 => self.x as u8,
            0x30 => (self.x >> 8) as u8,
            0x40 => self.y as u8,
            0x50 => (self.y >> 8) as u8,
            0x60 => 0x00,
            0x80 => self.pins,
            _ => 0xFF,
        }
    }

    pub fn write_io(&mut self, addr: u16, value: u8, eeprom: &mut [u8]) {
        if !self.enabled() || addr >= 0xB000 {
            return;
        }
        match addr & 0xF0 {
            0x00 if value == 0x55 => {
                self.x = 0x8000;
                self.y = 0x8000;
                self.armed = true;
            }
            0x10 if value == 0xAA && self.armed => {
                // Lower values are right and down.
                self.x = (CENTER - self.tilt.0 * ONE_G) as u16;
                self.y = (CENTER - self.tilt.1 * ONE_G) as u16;
                self.armed = false;
            }
            0x80 => self.eeprom_pins(value, eeprom),
            _ => {}
        }
    }

    /// The EEPROM sees new CS, CLK and DI levels; it acts on CLK's rising
    /// edge.
    fn eeprom_pins(&mut self, value: u8, eeprom: &mut [u8]) {
        let old = self.pins;
        // DO floats high unless the chip drives it.
        let mut new = (value & (CS | CLK | DI)) | DO;
        if old & CS == 0 && new & CS != 0 {
            self.state = Eeprom::Idle;
        }
        let rising = old & CLK == 0 && new & CLK != 0;
        if !rising {
            // Between rising edges DO holds what the chip last drove.
            if new & CS != 0 {
                new = (new & !DO) | (old & DO);
            }
            self.pins = new;
            return;
        }
        let di = (new & DI != 0) as u32;
        if matches!(
            self.state,
            Eeprom::Command | Eeprom::Write | Eeprom::WriteAll
        ) {
            self.shift = self.shift << 1 | di;
            self.bits += 1;
        }
        match self.state {
            Eeprom::Idle if di == 1 => {
                self.state = Eeprom::Command;
                self.shift = 0;
                self.bits = 0;
            }
            Eeprom::Command if self.bits == 10 => {
                self.bits = 0;
                self.address = (self.shift & 0x7F) as u8;
                let word = self.address as usize * 2;
                self.state = Eeprom::Idle;
                match self.shift >> 8 {
                    // READ: a dummy 0, then the word.
                    0b10 => {
                        self.shift = (eeprom[word] as u32) << 8 | eeprom[word + 1] as u32;
                        self.bits = 16;
                        self.state = Eeprom::Out;
                        new &= !DO;
                    }
                    0b01 => self.state = Eeprom::Write,
                    0b11 => {
                        if self.writable {
                            eeprom[word..word + 2].fill(0xFF);
                        }
                    }
                    _ => match (self.shift >> 6) & 3 {
                        0b00 => self.writable = false,
                        0b01 => self.state = Eeprom::WriteAll,
                        0b10 => {
                            if self.writable {
                                eeprom.fill(0xFF);
                            }
                        }
                        _ => self.writable = true,
                    },
                }
            }
            Eeprom::Out => {
                new = (new & !DO) | ((self.shift >> 15) as u8 & 1);
                self.shift <<= 1;
                self.bits -= 1;
                if self.bits == 0 {
                    self.state = Eeprom::Idle;
                }
            }
            Eeprom::Write if self.bits == 16 => {
                if self.writable {
                    let word = self.address as usize * 2;
                    eeprom[word] = (self.shift >> 8) as u8;
                    eeprom[word + 1] = self.shift as u8;
                }
                self.state = Eeprom::Idle;
            }
            Eeprom::WriteAll if self.bits == 16 => {
                if self.writable {
                    for pair in eeprom.chunks_mut(2) {
                        pair[0] = (self.shift >> 8) as u8;
                        pair[1] = self.shift as u8;
                    }
                }
                self.state = Eeprom::Idle;
            }
            _ => {}
        }
        self.pins = new;
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u8(self.rom_bank);
        w.bool(self.enable1);
        w.bool(self.enable2);
        w.u16(self.x);
        w.u16(self.y);
        w.bool(self.armed);
        w.u8(self.pins);
        w.u8(self.state as u8);
        w.u32(self.shift);
        w.u8(self.bits);
        w.u8(self.address);
        w.bool(self.writable);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.rom_bank = r.u8()?;
        self.enable1 = r.bool()?;
        self.enable2 = r.bool()?;
        self.x = r.u16()?;
        self.y = r.u16()?;
        self.armed = r.bool()?;
        self.pins = r.u8()?;
        self.state = match r.u8()? {
            1 => Eeprom::Command,
            2 => Eeprom::Out,
            3 => Eeprom::Write,
            4 => Eeprom::WriteAll,
            _ => Eeprom::Idle,
        };
        self.shift = r.u32()?;
        self.bits = r.u8()?;
        self.address = r.u8()?;
        self.writable = r.bool()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled() -> Mbc7 {
        let mut m = Mbc7::default();
        m.write_register(0x0000, 0x0A);
        m.write_register(0x4000, 0x40);
        m
    }

    /// Clock `bits` (MSB first, `n` of them) into the EEPROM; returns what
    /// DO read after each rising edge.
    fn clock(m: &mut Mbc7, e: &mut [u8], bits: u32, n: u32) -> u32 {
        let mut out = 0;
        for i in (0..n).rev() {
            let di = if bits >> i & 1 == 1 { DI } else { 0 };
            m.write_io(0xA080, CS | di, e);
            m.write_io(0xA080, CS | CLK | di, e);
            out = out << 1 | (m.read_io(0xA080) & DO) as u32;
        }
        out
    }

    fn command(m: &mut Mbc7, e: &mut [u8], cmd: u32) {
        m.write_io(0xA080, 0, e);
        m.write_io(0xA080, CS, e);
        clock(m, e, 1 << 10 | cmd, 11);
    }

    #[test]
    fn eeprom_writes_and_reads_words() {
        let mut m = enabled();
        let mut e = vec![0xFF; 256];
        command(&mut m, &mut e, 0b01_0000_0101); // WRITE word 5, not enabled
        clock(&mut m, &mut e, 0x1234, 16);
        assert_eq!(&e[10..12], [0xFF, 0xFF], "writes need EWEN first");
        command(&mut m, &mut e, 0b00_1100_0000); // EWEN
        command(&mut m, &mut e, 0b01_0000_0101);
        clock(&mut m, &mut e, 0x1234, 16);
        assert_eq!(&e[10..12], [0x12, 0x34]);
        command(&mut m, &mut e, 0b10_0000_0101); // READ word 5
        assert_eq!(clock(&mut m, &mut e, 0, 16), 0x1234);
        command(&mut m, &mut e, 0b11_0000_0101); // ERASE word 5
        assert_eq!(&e[10..12], [0xFF, 0xFF]);
    }

    #[test]
    fn tilt_latches_after_erase() {
        let mut m = enabled();
        let mut e = vec![0; 256];
        assert_eq!(m.read_io(0xA030), 0x80, "0x8000 before the first latch");
        m.set_tilt(1.0, 0.0);
        m.write_io(0xA010, 0xAA, &mut e);
        assert_eq!(m.read_io(0xA020), 0x00, "no latch without the 0x55 erase");
        m.write_io(0xA000, 0x55, &mut e);
        m.write_io(0xA010, 0xAA, &mut e);
        let x = m.read_io(0xA020) as u16 | (m.read_io(0xA030) as u16) << 8;
        assert_eq!(x, 0x81D0 - 0x70, "tilted right reads lower");
        assert_eq!(m.read_io(0xB020), 0xFF);
    }
}
