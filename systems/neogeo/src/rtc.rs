//! The arcade board's clock, NEC's uPD4990A: it keeps the date for the
//! operator's records, and gives a pulse that the BIOS checks at every
//! start. It's told what to do a bit at a time.
//!
//! How it behaves is from Geolith by Rupert Carmichael (BSD-3-Clause).

use tessera_core::{StateError, StateReader, StateWriter};

use crate::TICKS;

/// Ticks in a 64th of a second, the step of its interval timer.
const STEP: u32 = TICKS / 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rtc {
    /// Ticks since the power came on, and into the second.
    at: u64,
    part: u32,
    /// Second, minute, hour, day, weekday (Sunday is 0), month, year.
    time: [u8; 7],
    /// What's been shifted in: a command, and 48 bits of time.
    command: u8,
    shift: u64,
    /// 0 to hold, 1 to shift, 2 to set the time and 3 to read it.
    mode: u8,
    /// The lines as they were: bit 1 the clock, bit 2 the strobe.
    lines: u8,
    /// The pulse: times a second, or, if 0, the interval in 64ths.
    often: u16,
    interval: u16,
    count: u16,
    runs: bool,
    /// The interval's signal was put back by hand.
    put_back: bool,
}

impl Rtc {
    /// Seconds since 1970.
    pub fn new(now: u64) -> Rtc {
        let days = now / 86_400;
        let (mut day, mut year) = (days, 1970);
        let leap = |year: u64| {
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
        };
        while day >= 365 + u64::from(leap(year)) {
            day -= 365 + u64::from(leap(year));
            year += 1;
        }
        let mut month = 1;
        while day >= u64::from(days_in(month, leap(year))) {
            day -= u64::from(days_in(month, leap(year)));
            month += 1;
        }
        let part = |per: u64, of: u64| (now / per % of) as u8;
        Rtc {
            at: 0,
            part: 0,
            time: [
                part(1, 60),
                part(60, 60),
                part(3600, 24),
                day as u8 + 1,
                ((days + 4) % 7) as u8,
                month,
                (year % 100) as u8,
            ],
            command: 0,
            shift: 0,
            mode: 0,
            lines: 0,
            // What the BIOS's check leaves it at; it keeps on through the
            // night on its battery.
            often: 4096,
            interval: 64,
            count: 0,
            runs: false,
            put_back: false,
        }
    }

    pub fn run_to(&mut self, clock: u64) {
        while self.at < clock {
            let step = (STEP - self.part % STEP).min((clock - self.at).min(u64::from(STEP)) as u32);
            self.at += u64::from(step);
            self.part += step;
            if !self.part.is_multiple_of(STEP) {
                continue;
            }
            if self.mode == 2 {
                // Held, while the time is set.
                self.part = 0;
            } else if self.part == TICKS {
                self.part = 0;
                self.next_second();
            }
            if self.runs && self.often == 0 {
                self.count = (self.count + 1) % self.interval;
                self.put_back &= !self.interval_signal();
            }
        }
    }

    fn next_second(&mut self) {
        let [second, minute, hour, day, weekday, month, year] = &mut self.time;
        for (unit, per) in [(second, 60), (minute, 60), (hour, 24)] {
            *unit += 1;
            if *unit < per {
                return;
            }
            *unit = 0;
        }
        *weekday = (*weekday + 1) % 7;
        *day += 1;
        if *day > days_in(*month, year.is_multiple_of(4)) {
            *day = 1;
            *month += 1;
            if *month > 12 {
                *month = 1;
                *year = (*year + 1) % 100;
            }
        }
    }

    fn interval_signal(&self) -> bool {
        self.count >= self.interval / 2
    }

    /// The two lines out of it: bit 0 the pulse, and bit 1 the data.
    pub fn read(&self) -> u8 {
        let pulse = if self.often != 0 {
            u64::from(self.part) * 2 * u64::from(self.often) / u64::from(TICKS) & 1 != 0
        } else {
            self.interval_signal() || self.put_back
        };
        let data = match self.mode {
            0 | 3 => self.part >= TICKS / 2,
            _ => self.shift & 1 != 0,
        };
        u8::from(pulse) | u8::from(data) << 1
    }

    /// The three lines into it: bit 0 the data, bit 1 its clock, and bit 2
    /// the strobe that has a command done.
    pub fn write(&mut self, value: u8) {
        let risen = value & !self.lines;
        self.lines = value & 6;
        if risen & 4 != 0 {
            self.run_command();
        }
        if value & 4 == 0 && risen & 2 != 0 {
            let out = u64::from(self.command & 1);
            self.command = self.command >> 1 | (value & 1) << 3;
            if self.mode == 1 {
                self.shift = self.shift >> 1 | out << 47;
            }
        }
    }

    fn run_command(&mut self) {
        match self.command {
            0 | 1 => self.mode = self.command,
            2 => {
                self.mode = 2;
                self.part %= STEP;
                let digits = |at: u32| {
                    let two = (self.shift >> at) as u8;
                    (two >> 4) * 10 + (two & 0xF)
                };
                self.time = [
                    digits(0),
                    digits(8),
                    digits(16),
                    digits(24),
                    (self.shift >> 32 & 0xF) as u8,
                    (self.shift >> 36 & 0xF) as u8,
                    digits(40),
                ];
            }
            3 => {
                self.mode = 3;
                let [second, minute, hour, day, weekday, month, year] = self.time;
                let digits = |n: u8, at: u32| u64::from(n / 10 << 4 | n % 10) << at;
                self.shift = digits(second, 0)
                    | digits(minute, 8)
                    | digits(hour, 16)
                    | digits(day, 24)
                    | u64::from(weekday) << 32
                    | u64::from(month) << 36
                    | digits(year, 40);
            }
            4..=7 => {
                self.often = [64, 256, 2048, 4096][usize::from(self.command - 4)];
                self.runs = false;
                self.put_back = false;
            }
            8..=11 => {
                self.often = 0;
                self.interval = 64 * [1, 10, 30, 60][usize::from(self.command - 8)];
                self.count = self.interval / 2;
                self.runs = true;
                self.put_back = false;
            }
            12 => {
                self.put_back = self.often == 0;
                self.runs = true;
            }
            13 => {
                self.count = self.interval / 2;
                self.runs = true;
            }
            14 => self.runs = false,
            _ => {}
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u64(self.at);
        w.u32(self.part);
        w.bytes(&self.time);
        w.u8(self.command);
        w.u64(self.shift);
        w.u8(self.mode);
        w.u8(self.lines);
        w.u16(self.often);
        w.u16(self.interval);
        w.u16(self.count);
        w.bool(self.runs);
        w.bool(self.put_back);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.at = r.u64()?;
        self.part = r.u32()? % TICKS;
        r.bytes_into(&mut self.time)?;
        self.command = r.u8()? & 0xF;
        self.shift = r.u64()?;
        self.mode = r.u8()?;
        self.lines = r.u8()?;
        self.often = r.u16()?;
        self.interval = r.u16()?.max(1);
        self.count = r.u16()?;
        self.runs = r.bool()?;
        self.put_back = r.bool()?;
        Ok(())
    }
}

fn days_in(month: u8, leap: bool) -> u8 {
    match month {
        2 => 28 + u8::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bit(rtc: &mut Rtc, bit: u8) {
        rtc.write(bit);
        rtc.write(bit | 2);
    }

    fn command(rtc: &mut Rtc, command: u8) {
        (0..4).for_each(|i| bit(rtc, command >> i & 1));
        rtc.write(0);
        rtc.write(4);
        rtc.write(0);
    }

    #[test]
    fn the_time_is_read_a_bit_at_a_time_and_goes_on() {
        // 2024-02-28, a Wednesday, 23:59:58.
        let mut rtc = Rtc::new(1_709_164_798);
        assert_eq!(rtc.time, [58, 59, 23, 28, 3, 2, 24]);
        rtc.run_to(2 * u64::from(TICKS));
        assert_eq!(rtc.time, [0, 0, 0, 29, 4, 2, 24]);
        command(&mut rtc, 3);
        command(&mut rtc, 1);
        let mut got = 0;
        for i in 0..48 {
            got |= u64::from(rtc.read() >> 1) << i;
            bit(&mut rtc, 0);
        }
        assert_eq!(got, 0x2424_2900_0000);
        // And set: what goes in comes out of the command's four bits.
        for i in 0..48 {
            bit(&mut rtc, (0x99C2_3123_5959u64 >> i & 1) as u8);
        }
        command(&mut rtc, 2);
        command(&mut rtc, 0);
        rtc.run_to(4 * u64::from(TICKS));
        assert_eq!(rtc.time[6], 0);
    }

    #[test]
    fn the_pulse_is_as_often_as_asked() {
        for (asked, often) in [(4, 64), (5, 256), (6, 2048), (7, 4096)] {
            let mut rtc = Rtc::new(0);
            command(&mut rtc, asked);
            let (mut rises, mut was) = (0, 0);
            for i in 0..100_000 {
                rtc.run_to(i * u64::from(TICKS) / 100_000);
                let pulse = rtc.read() & 1;
                rises += u32::from(pulse > was);
                was = pulse;
            }
            assert_eq!(rises, often);
        }
        // Once a second, high first.
        let mut rtc = Rtc::new(0);
        command(&mut rtc, 8);
        let at = |rtc: &mut Rtc, tenths: u64| {
            rtc.run_to(tenths * u64::from(TICKS) / 10);
            rtc.read() & 1
        };
        assert_eq!([1, 4, 6, 9, 11].map(|t| at(&mut rtc, t)), [1, 1, 0, 0, 1]);
    }
}
