// Ported in part from mGBA's src/gb/mbc/tama5.c,
// Copyright (c) 2013-2016 Jeffrey Pfau.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at http://mozilla.org/MPL/2.0/.

//! Bandai TAMA5 (Game de Hakken!! Tamagotchi Osucchi to Mesucchi): a 4-bit
//! register interface at 0xA000-0xA001 in front of ROM banking, 32 bytes of
//! RAM and a TAMA6 clock chip. Pan Docs doesn't cover it; this is a
//! port of mGBA's `tama5.c`, including its save layout.
//!
//! The clock runs on emulated time and catches up on real time when a save
//! is loaded, like the MBC3 clock.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::CLOCK_HZ;

// TAMA5 registers (selected by writing 0xA001).
const BANK_LO: u8 = 0x0;
const BANK_HI: u8 = 0x1;
const WRITE_LO: usize = 0x4;
const WRITE_HI: usize = 0x5;
const ADDR_HI: usize = 0x6;
const ADDR_LO: usize = 0x7;
const ACTIVE: u8 = 0xA;
const READ_LO: u8 = 0xC;
const READ_HI: u8 = 0xD;

// TAMA6 clock registers, page 0 (time) and page 1 (alarm, settings).
const SECOND_1: usize = 0x0;
const SECOND_10: usize = 0x1;
const MINUTE_1: usize = 0x2;
const MINUTE_10: usize = 0x3;
const HOUR_1: usize = 0x4;
const HOUR_10: usize = 0x5;
const WEEK: usize = 0x6;
const DAY_1: usize = 0x7;
const DAY_10: usize = 0x8;
const MONTH_1: usize = 0x9;
const MONTH_10: usize = 0xA;
const YEAR_1: usize = 0xB;
const YEAR_10: usize = 0xC;
const PA1_24_HOUR: usize = 0xA;
const PA1_LEAP_YEAR: usize = 0xB;
const PAGE: usize = 0xD;

const RTC_MASK: [u8; 32] = [
    0xF, 0x7, 0xF, 0x7, 0xF, 0x3, 0x7, 0xF, 0x3, 0xF, 0x1, 0xF, 0xF, 0x0, 0x0, 0x0, //
    0x0, 0x0, 0xF, 0x7, 0xF, 0x3, 0x7, 0xF, 0x3, 0x0, 0x1, 0x3, 0x0, 0x0, 0x0, 0x0,
];

const DAYS_TO_MONTH: [i64; 13] = [0, 0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];

fn day_of_year(day: i64, month: i64, year: i64) -> i64 {
    if !(1..=12).contains(&month) {
        return -1;
    }
    let mut d = day + DAYS_TO_MONTH[month as usize];
    if month > 2 && year & 3 == 0 {
        d += 1;
    }
    d
}

fn month_of(mut day: i64, year: i64) -> i64 {
    for month in 1..12 {
        if day <= DAYS_TO_MONTH[month + 1] {
            return month as i64;
        }
        if month == 2 && year & 3 == 0 {
            if day == 60 {
                return 2;
            }
            day -= 1;
        }
    }
    12
}

fn day_of_month(mut day: i64, year: i64) -> i64 {
    for month in 1..12 {
        if day <= DAYS_TO_MONTH[month + 1] {
            return day - DAYS_TO_MONTH[month];
        }
        if month == 2 && year & 3 == 0 {
            if day == 60 {
                return 29;
            }
            day -= 1;
        }
    }
    day - DAYS_TO_MONTH[12]
}

#[derive(Debug, Clone)]
pub struct Tama5 {
    reg: u8,
    registers: [u8; 8],
    timer: [u8; 16],
    alarm: [u8; 16],
    free0: [u8; 16],
    free1: [u8; 16],
    disabled: bool,
    sub_second: u64,
}

impl Default for Tama5 {
    fn default() -> Self {
        let mut t = Self {
            reg: 0,
            registers: [0; 8],
            timer: [0; 16],
            alarm: [0; 16],
            free0: [0; 16],
            free1: [0; 16],
            disabled: false,
            sub_second: 0,
        };
        t.alarm[PAGE] = 1;
        t.free0[PAGE] = 2;
        t.free1[PAGE] = 3;
        t
    }
}

impl Tama5 {
    pub fn rom_bank(&self) -> usize {
        (self.registers[BANK_LO as usize] | self.registers[BANK_HI as usize] << 4) as usize
    }

    fn address(&self) -> usize {
        (((self.registers[ADDR_HI] << 4) & 0x10) | self.registers[ADDR_LO]) as usize
    }

    pub fn write(&mut self, addr: u16, value: u8, ram: &mut [u8]) {
        if addr & 1 != 0 {
            self.reg = value;
            return;
        }
        let value = value & 0x0F;
        if self.reg as usize >= self.registers.len() {
            return;
        }
        self.registers[self.reg as usize] = value;
        if self.reg as usize != ADDR_LO {
            return;
        }
        let address = self.address();
        let out = self.registers[WRITE_HI] << 4 | self.registers[WRITE_LO];
        match self.registers[ADDR_HI] >> 1 {
            0x0 => {
                if let Some(b) = ram.get_mut(address) {
                    *b = out;
                }
            }
            0x2 => match address {
                0x00 => {
                    self.disabled = true;
                    self.for_pages(|p| p[PAGE] &= 0x7);
                }
                0x01 => {
                    self.disabled = false;
                    self.timer[SECOND_1] = 0;
                    self.timer[SECOND_10] = 0;
                    self.for_pages(|p| p[PAGE] |= 0x8);
                }
                0x04 => {
                    self.timer[MINUTE_1] = out & 0xF;
                    self.timer[MINUTE_10] = out >> 4;
                }
                0x05 => {
                    self.timer[HOUR_1] = out & 0xF;
                    self.timer[HOUR_10] = out >> 4;
                }
                0x10 => self.for_pages(|p| p[PAGE] &= 0xB),
                0x11 => self.for_pages(|p| p[PAGE] |= 0x4),
                _ => {}
            },
            0x4 => {
                let at = self.registers[WRITE_LO] as usize;
                if at >= PAGE {
                    return;
                }
                let v = self.registers[WRITE_HI];
                match self.registers[ADDR_LO] {
                    0 => self.timer[at] = v & RTC_MASK[at],
                    2 => self.alarm[at] = v & RTC_MASK[at | 0x10],
                    4 => self.free0[at] = v,
                    6 => self.free1[at] = v,
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn for_pages(&mut self, f: impl Fn(&mut [u8; 16])) {
        f(&mut self.timer);
        f(&mut self.alarm);
        f(&mut self.free0);
        f(&mut self.free1);
    }

    pub fn read(&self, addr: u16, ram: &[u8]) -> u8 {
        if addr & 1 != 0 {
            return 0xFF;
        }
        match self.reg {
            ACTIVE => 0xF1,
            READ_LO | READ_HI => {
                let address = self.address();
                let mut value = 0xF0;
                match self.registers[ADDR_HI] >> 1 {
                    0x1 => value = ram.get(address).copied().unwrap_or(0xFF),
                    0x2 => {
                        value = match address {
                            0x06 => self.timer[MINUTE_10] << 4 | self.timer[MINUTE_1],
                            0x07 => self.timer[HOUR_10] << 4 | self.timer[HOUR_1],
                            _ => address as u8,
                        }
                    }
                    0x4 if self.reg == READ_LO => {
                        let at = self.registers[WRITE_LO] as usize;
                        value = if at > PAGE { 0 } else { self.timer[at] };
                    }
                    _ => {}
                }
                if self.reg == READ_HI {
                    value >>= 4;
                }
                value | 0xF0
            }
            _ => 0xF1,
        }
    }

    pub fn tick(&mut self, cycles: u64) {
        self.sub_second += cycles;
        if self.sub_second >= CLOCK_HZ {
            let secs = self.sub_second / CLOCK_HZ;
            self.sub_second %= CLOCK_HZ;
            self.advance(secs as i64);
        }
    }

    /// Moves the clock on by `secs` seconds that passed outside the game.
    pub fn catch_up(&mut self, secs: u64) {
        self.advance(secs.min(i64::MAX as u64) as i64);
    }

    /// Move the clock on `t` seconds, carrying through the date (after
    /// mGBA's `_latchTAMA6Rtc`, with the weekday stepped by the days that
    /// passed and one leap-year counter throughout: 0 is a leap year).
    fn advance(&mut self, mut t: i64) {
        if t == 0 || self.disabled {
            return;
        }
        let r = &mut self.timer;
        let is_24 = self.alarm[PA1_24_HOUR] != 0;
        let mut diff = r[SECOND_1] as i64 + r[SECOND_10] as i64 * 10 + t % 60;
        r[SECOND_1] = (diff % 10) as u8;
        r[SECOND_10] = (diff % 60 / 10) as u8;
        t = t / 60 + diff / 60;

        diff = r[MINUTE_1] as i64 + r[MINUTE_10] as i64 * 10 + t % 60;
        r[MINUTE_1] = (diff % 10) as u8;
        r[MINUTE_10] = (diff % 60 / 10) as u8;
        t = t / 60 + diff / 60;

        diff = r[HOUR_1] as i64;
        if is_24 {
            diff += r[HOUR_10] as i64 * 10;
        } else {
            let h10 = r[HOUR_10] as i64;
            // Bit 1 is PM: twelve hours.
            diff += (h10 & 1) * 10 + (h10 & 2) * 6;
        }
        diff += t % 24;
        if is_24 {
            r[HOUR_1] = (diff % 24 % 10) as u8;
            r[HOUR_10] = (diff % 24 / 10) as u8;
        } else {
            r[HOUR_1] = (diff % 12 % 10) as u8;
            r[HOUR_10] = (diff % 12 / 10 + (diff % 24 / 12) * 2) as u8;
        }
        t = t / 24 + diff / 24;

        let day = r[DAY_1] as i64 + r[DAY_10] as i64 * 10;
        let month = r[MONTH_1] as i64 + r[MONTH_10] as i64 * 10;
        let mut year = r[YEAR_1] as i64 + r[YEAR_10] as i64 * 10;
        let mut leap = self.alarm[PA1_LEAP_YEAR] as i64;
        let days = t;
        let mut diff = day_of_year(day, month, leap) + days;
        while diff <= 0 {
            diff += if leap & 3 != 0 { 365 } else { 366 };
            year -= 1;
            leap -= 1;
        }
        while diff > if leap & 3 != 0 { 365 } else { 366 } {
            diff -= if leap & 3 != 0 { 365 } else { 366 };
            year += 1;
            leap += 1;
        }
        let week = (r[WEEK] as i64 + days) % 7;
        year %= 100;
        leap &= 3;
        let (day, month) = (day_of_month(diff, leap), month_of(diff, leap));
        r[WEEK] = week as u8;
        r[DAY_1] = (day % 10) as u8;
        r[DAY_10] = (day / 10) as u8;
        r[MONTH_1] = (month % 10) as u8;
        r[MONTH_10] = (month / 10) as u8;
        r[YEAR_1] = (year % 10) as u8;
        r[YEAR_10] = (year / 10) as u8;
        self.alarm[PA1_LEAP_YEAR] = leap as u8;
    }

    /// mGBA's save suffix: each clock page two nibbles a byte, then the UNIX
    /// time it was saved at.
    pub fn save_suffix(&self, now: u64) -> Vec<u8> {
        let pack =
            |p: &[u8; 16]| -> Vec<u8> { p.chunks(2).map(|c| c[0] & 0xF | c[1] << 4).collect() };
        let mut out = Vec::with_capacity(40);
        for page in [&self.timer, &self.alarm, &self.free0, &self.free1] {
            out.extend(pack(page));
        }
        out.extend_from_slice(&now.to_le_bytes());
        out
    }

    pub fn load_suffix(&mut self, data: &[u8], now: u64) {
        if data.len() < 40 {
            return;
        }
        for (i, page) in [
            &mut self.timer,
            &mut self.alarm,
            &mut self.free0,
            &mut self.free1,
        ]
        .into_iter()
        .enumerate()
        {
            for (j, b) in data[i * 8..i * 8 + 8].iter().enumerate() {
                page[j * 2] = b & 0xF;
                page[j * 2 + 1] = b >> 4;
            }
        }
        self.disabled = self.timer[PAGE] & 0x8 == 0;
        self.timer[PAGE] &= 0xC;
        self.alarm[PAGE] = self.alarm[PAGE] & 0xC | 1;
        self.free0[PAGE] = self.free0[PAGE] & 0xC | 2;
        self.free1[PAGE] = self.free1[PAGE] & 0xC | 3;
        let saved_at = u64::from_le_bytes(data[32..40].try_into().unwrap());
        self.advance(now.saturating_sub(saved_at) as i64);
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u8(self.reg);
        w.bytes(&self.registers);
        for page in [&self.timer, &self.alarm, &self.free0, &self.free1] {
            w.bytes(page);
        }
        w.bool(self.disabled);
        w.u64(self.sub_second);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.reg = r.u8()?;
        r.bytes_into(&mut self.registers)?;
        for page in [
            &mut self.timer,
            &mut self.alarm,
            &mut self.free0,
            &mut self.free1,
        ] {
            r.bytes_into(page)?;
        }
        self.disabled = r.bool()?;
        self.sub_second = r.u64()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(t: &mut Tama5, ram: &mut [u8], reg: u8, v: u8) {
        t.write(0xA001, reg, ram);
        t.write(0xA000, v, ram);
    }

    #[test]
    fn banks_and_ram_through_registers() {
        let (mut t, mut ram) = (Tama5::default(), vec![0u8; 32]);
        set(&mut t, &mut ram, BANK_LO, 0x3);
        set(&mut t, &mut ram, BANK_HI, 0x1);
        assert_eq!(t.rom_bank(), 0x13);
        // Write 0xA7 to RAM byte 0x05, then read it back.
        set(&mut t, &mut ram, WRITE_LO as u8, 0x7);
        set(&mut t, &mut ram, WRITE_HI as u8, 0xA);
        set(&mut t, &mut ram, ADDR_HI as u8, 0x0);
        set(&mut t, &mut ram, ADDR_LO as u8, 0x5);
        assert_eq!(ram[5], 0xA7);
        set(&mut t, &mut ram, ADDR_HI as u8, 0x2);
        set(&mut t, &mut ram, ADDR_LO as u8, 0x5);
        t.write(0xA001, READ_LO, &mut ram);
        assert_eq!(t.read(0xA000, &ram), 0xF7);
        t.write(0xA001, READ_HI, &mut ram);
        assert_eq!(t.read(0xA000, &ram), 0xFA);
        t.write(0xA001, ACTIVE, &mut ram);
        assert_eq!(t.read(0xA000, &ram), 0xF1);
    }

    #[test]
    fn clock_carries_into_the_date() {
        let mut t = Tama5::default();
        t.alarm[PA1_24_HOUR] = 1;
        t.alarm[PA1_LEAP_YEAR] = 3;
        // 23:59:59, 31 December '99, a Sunday (0).
        t.timer = [9, 5, 9, 5, 3, 2, 0, 1, 3, 2, 1, 9, 9, 0, 0, 0];
        t.tick(CLOCK_HZ);
        assert_eq!(
            &t.timer[..13],
            [0, 0, 0, 0, 0, 0, 1, 1, 0, 1, 0, 0, 0],
            "00:00:00, 1 January '00"
        );
    }

    #[test]
    fn the_12_hour_clock_keeps_pm_through_the_afternoon() {
        let mut t = Tama5::default();
        t.alarm[PA1_LEAP_YEAR] = 3;
        // 11:59:59 AM (12-hour mode, the default), 15 June '99, a Wednesday.
        t.timer = [9, 5, 9, 5, 1, 1, 3, 5, 1, 6, 0, 9, 9, 0, 0, 0];
        // A second at a time, as the game sees it.
        let seconds = |t: &mut Tama5, n: u32| {
            for _ in 0..n {
                t.tick(CLOCK_HZ);
            }
        };
        seconds(&mut t, 1);
        assert_eq!(
            &t.timer[2..8],
            [0, 0, 0, 2, 3, 5],
            "noon: hour 0 and PM, same day"
        );
        seconds(&mut t, 3600);
        assert_eq!(&t.timer[2..8], [0, 0, 1, 2, 3, 5], "1 PM, same day");
        seconds(&mut t, 11 * 3600 - 1);
        assert_eq!(&t.timer[..8], [9, 5, 9, 5, 1, 3, 3, 5], "11:59:59 PM");
        seconds(&mut t, 1);
        assert_eq!(
            &t.timer[..9],
            [0, 0, 0, 0, 0, 0, 4, 6, 1],
            "midnight, 16 June, a Thursday"
        );
    }
}
