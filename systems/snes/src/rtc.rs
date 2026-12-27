//! The two clocks a cartridge can have: Sharp's S-RTC, in Daikaijuu
//! Monogatari II, and Epson's RTC-4513, beside the SPC7110 in Tengai
//! Makyou Zero. Each keeps the time the game set, counts on while the
//! game runs, and is kept with the save along with the moment it was
//! saved, so that it can be put forward by the time spent away.
//!
//! After bsnes's (`sfc/coprocessor/sharprtc` and `sfc/coprocessor/epsonrtc`,
//! GPL-3.0-or-later), whose Epson clock counts a wrong digit on as the
//! chip does.

use tessera_core::{StateError, StateReader, StateWriter};

/// What a clock adds to a save: eight bytes of its registers, and the
/// time of saving in seconds since 1970, low byte first.
pub const SAVED: usize = 16;

const DAYS: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/// How many of each unit a time away is: days, hours, minutes, seconds.
fn apart(seconds: u64) -> [u64; 4] {
    [seconds / 86_400, seconds % 86_400 / 3_600, seconds % 3_600 / 60, seconds % 60]
}

fn stamp(data: &[u8]) -> u64 {
    u64::from_le_bytes(data[8..16].try_into().expect("eight bytes"))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum SharpState {
    Ready,
    Command,
    Read,
    Write,
}

/// The S-RTC, at `$2800` and `$2801`.
#[derive(Clone, PartialEq, Debug)]
pub struct Srtc {
    state: SharpState,
    index: i8,
    second: u32,
    minute: u32,
    hour: u32,
    day: u32,
    month: u32,
    year: u32,
    weekday: u32,
    /// The console's clocks toward the next second, and how many make one.
    clock: u64,
    console_rate: u64,
}

impl Srtc {
    pub fn new(console_rate: u32) -> Self {
        Self { state: SharpState::Read, index: -1, second: 0, minute: 0, hour: 0, day: 0, month: 0, year: 0, weekday: 0, clock: 0, console_rate: console_rate as u64 }
    }

    /// The time is the battery's to keep: only the conversation with the
    /// console starts again.
    pub fn power(&mut self) {
        self.state = SharpState::Read;
        self.index = -1;
        self.clock = 0;
    }

    pub fn set_console_rate(&mut self, rate: u32) {
        self.console_rate = rate as u64;
    }

    pub fn run(&mut self, clocks: u64) {
        self.clock += clocks;
        while self.clock >= self.console_rate {
            self.clock -= self.console_rate;
            self.tick_second();
        }
    }

    pub fn read(&mut self, addr: u16, mdr: u8) -> u8 {
        if addr & 1 != 0 {
            return mdr;
        }
        if self.state != SharpState::Read {
            return 0;
        }
        if self.index < 0 {
            self.index += 1;
            15
        } else if self.index > 12 {
            self.index = -1;
            15
        } else {
            self.index += 1;
            self.digit(self.index as u8 - 1)
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        let value = value & 15;
        if addr & 1 == 0 {
            return;
        }
        match (value, self.state) {
            (0x0D, _) => {
                self.state = SharpState::Read;
                self.index = -1;
            }
            (0x0E, _) => self.state = SharpState::Command,
            (0x0F, _) => {}
            (0, SharpState::Command) => {
                self.state = SharpState::Write;
                self.index = 0;
            }
            (4, SharpState::Command) => {
                self.state = SharpState::Ready;
                self.index = -1;
                (self.second, self.minute, self.hour, self.day, self.month, self.year, self.weekday) = (0, 0, 0, 0, 0, 0, 0);
            }
            (_, SharpState::Command) => self.state = SharpState::Ready,
            (_, SharpState::Write) if (0..12).contains(&self.index) => {
                self.set_digit(self.index as u8, value as u32);
                self.index += 1;
                if self.index == 12 {
                    // The day of the week is the chip's to work out.
                    self.weekday = weekday(1000 + self.year, self.month, self.day);
                }
            }
            _ => {}
        }
    }

    fn digit(&self, at: u8) -> u8 {
        (match at {
            0 => self.second % 10,
            1 => self.second / 10,
            2 => self.minute % 10,
            3 => self.minute / 10,
            4 => self.hour % 10,
            5 => self.hour / 10,
            6 => self.day % 10,
            7 => self.day / 10,
            8 => self.month,
            9 => self.year % 10,
            10 => self.year / 10 % 10,
            11 => self.year / 100,
            12 => self.weekday,
            _ => 0,
        } & 15) as u8
    }

    fn set_digit(&mut self, at: u8, d: u32) {
        match at {
            0 => self.second = self.second / 10 * 10 + d,
            1 => self.second = d * 10 + self.second % 10,
            2 => self.minute = self.minute / 10 * 10 + d,
            3 => self.minute = d * 10 + self.minute % 10,
            4 => self.hour = self.hour / 10 * 10 + d,
            5 => self.hour = d * 10 + self.hour % 10,
            6 => self.day = self.day / 10 * 10 + d,
            7 => self.day = d * 10 + self.day % 10,
            8 => self.month = d,
            9 => self.year = self.year / 10 * 10 + d,
            10 => self.year = self.year / 100 * 100 + d * 10 + self.year % 10,
            11 => self.year = d * 100 + self.year % 100,
            12 => self.weekday = d,
            _ => {}
        }
    }

    fn tick_second(&mut self) {
        self.second += 1;
        if self.second >= 60 {
            self.second = 0;
            self.tick_minute();
        }
    }

    fn tick_minute(&mut self) {
        self.minute += 1;
        if self.minute >= 60 {
            self.minute = 0;
            self.tick_hour();
        }
    }

    fn tick_hour(&mut self) {
        self.hour += 1;
        if self.hour >= 24 {
            self.hour = 0;
            self.tick_day();
        }
    }

    fn tick_day(&mut self) {
        let mut days = DAYS[(self.month.wrapping_sub(1) % 12) as usize];
        if self.month == 2 && leap(self.year) {
            days += 1;
        }
        let was = self.day;
        self.day += 1;
        if was >= days {
            self.day = 1;
            let month = self.month;
            self.month += 1;
            if month >= 12 {
                self.month = 1;
                self.year = (self.year + 1) & 0xFFF;
            }
        }
    }

    /// What the save keeps: the digits, two to a byte, and `now`.
    pub fn saved(&self, now: u64) -> [u8; SAVED] {
        let mut data = [0; SAVED];
        for (byte, slot) in data[..8].iter_mut().enumerate() {
            *slot = self.digit(byte as u8 * 2) | self.digit(byte as u8 * 2 + 1) << 4;
        }
        data[8..].copy_from_slice(&now.to_le_bytes());
        data
    }

    /// Take the time back from a save, put forward by the time since.
    pub fn restore(&mut self, data: &[u8; SAVED], now: u64) {
        for (byte, &both) in data[..8].iter().enumerate() {
            self.set_digit(byte as u8 * 2, both as u32 & 15);
            self.set_digit(byte as u8 * 2 + 1, both as u32 >> 4);
        }
        let [days, hours, minutes, seconds] = apart(now.saturating_sub(stamp(data)));
        (0..days).for_each(|_| self.tick_day());
        (0..hours).for_each(|_| self.tick_hour());
        (0..minutes).for_each(|_| self.tick_minute());
        (0..seconds).for_each(|_| self.tick_second());
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.state as u8);
        w.u8(self.index as u8);
        for v in [self.second, self.minute, self.hour, self.day, self.month, self.year, self.weekday] {
            w.u32(v);
        }
        w.u64(self.clock);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.state = match r.u8()? {
            0 => SharpState::Ready,
            1 => SharpState::Command,
            2 => SharpState::Read,
            3 => SharpState::Write,
            _ => return Err(StateError::UnexpectedEof),
        };
        self.index = r.u8()? as i8;
        for v in [&mut self.second, &mut self.minute, &mut self.hour, &mut self.day, &mut self.month, &mut self.year, &mut self.weekday] {
            *v = r.u32()?;
        }
        self.clock = r.u64()?;
        Ok(())
    }
}

fn leap(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

/// The day of the week, Sunday 0, counted from the chip's first day:
/// Wednesday the first of January, 1000.
fn weekday(year: u32, month: u32, day: u32) -> u32 {
    let (year, month, day) = (year.max(1000), month.clamp(1, 12), day.clamp(1, 31));
    let mut sum: u32 = (1000..year).map(|y| 365 + leap(y) as u32).sum();
    sum += (1..month).map(|m| DAYS[m as usize - 1] + (m == 2 && leap(year)) as u32).sum::<u32>();
    (sum + day - 1 + 3) % 7
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum EpsonState {
    Mode,
    Seek,
    Read,
    Write,
}

/// The chip's clock: 32,768 Hz, of which this counts 64 to a tick.
const EPSON_RATE: u64 = 32_768 * 64;

/// The RTC-4513, at `$4840` to `$4842`. Sixteen registers of four bits,
/// the time in decimal digits: the fields are as wide as the chip's, so
/// a digit that isn't one counts on as it would there.
#[derive(Clone, PartialEq, Debug)]
pub struct EpsonRtc {
    /// Ticks into the second, in 21 bits, and seconds counted.
    clocks: u32,
    seconds: u32,
    chipselect: u8,
    state: EpsonState,
    mdr: u8,
    offset: u8,
    wait: u32,
    ready: bool,
    holdtick: bool,
    secondlo: u8,
    secondhi: u8,
    batteryfailure: bool,
    minutelo: u8,
    minutehi: u8,
    resync: bool,
    hourlo: u8,
    hourhi: u8,
    meridian: bool,
    daylo: u8,
    dayhi: u8,
    dayram: bool,
    monthlo: u8,
    monthhi: u8,
    monthram: u8,
    yearlo: u8,
    yearhi: u8,
    weekday: u8,
    hold: bool,
    calendar: bool,
    irqflag: bool,
    roundseconds: bool,
    irqmask: bool,
    irqduty: bool,
    irqperiod: u8,
    pause: bool,
    stop: bool,
    /// The 24-hour clock.
    atime: bool,
    test: bool,
    /// The console's clocks not yet made into ticks, times the chip's rate.
    behind: u64,
    console_rate: u64,
}

impl EpsonRtc {
    /// The chip as a cartridge with a flat battery has it.
    pub fn new(console_rate: u32) -> Self {
        Self {
            clocks: 0,
            seconds: 0,
            chipselect: 0,
            state: EpsonState::Mode,
            mdr: 0,
            offset: 0,
            wait: 0,
            ready: false,
            holdtick: false,
            secondlo: 0,
            secondhi: 0,
            batteryfailure: true,
            minutelo: 0,
            minutehi: 0,
            resync: false,
            hourlo: 0,
            hourhi: 0,
            meridian: false,
            daylo: 0,
            dayhi: 0,
            dayram: false,
            monthlo: 0,
            monthhi: 0,
            monthram: 0,
            yearlo: 0,
            yearhi: 0,
            weekday: 0,
            hold: false,
            calendar: false,
            irqflag: false,
            roundseconds: false,
            irqmask: false,
            irqduty: false,
            irqperiod: 0,
            pause: false,
            stop: false,
            atime: false,
            test: false,
            behind: 0,
            console_rate: console_rate as u64,
        }
    }

    pub fn power(&mut self) {
        self.clocks = 0;
        self.seconds = 0;
        self.chipselect = 0;
        self.state = EpsonState::Mode;
        self.offset = 0;
        self.wait = 0;
        self.ready = false;
        self.holdtick = false;
        self.behind = 0;
    }

    pub fn set_console_rate(&mut self, rate: u32) {
        self.console_rate = rate as u64;
    }

    pub fn run(&mut self, clocks: u64) {
        self.behind += clocks * EPSON_RATE;
        let mut ticks = self.behind / self.console_rate;
        self.behind %= self.console_rate;
        while ticks > 0 {
            // Nothing happens between the first 64th of a second and
            // the next second, unless the console is waited on.
            if self.wait == 0 && self.clocks >= 0x8000 {
                let skip = ticks.min((0x1F_FFFF - self.clocks) as u64);
                if skip > 0 {
                    self.clocks += skip as u32;
                    ticks -= skip;
                    continue;
                }
            }
            self.tick();
            ticks -= 1;
        }
    }

    fn tick(&mut self) {
        if self.wait > 0 {
            self.wait -= 1;
            if self.wait == 0 {
                self.ready = true;
            }
        }
        self.clocks = (self.clocks + 1) & 0x1F_FFFF;
        if self.clocks & !0x00FF == 0 {
            self.round_seconds();
        }
        if self.clocks & !0x3FFF == 0 && self.irqduty {
            self.irqflag = false;
        }
        if self.clocks & !0x7FFF == 0 {
            self.irq(0);
        }
        if self.clocks == 0 {
            self.seconds += 1;
            self.irq(1);
            if self.seconds.is_multiple_of(60) {
                self.irq(2);
            }
            if self.seconds.is_multiple_of(1440) {
                self.irq(3);
                self.seconds = 0;
            }
            if !self.stop && !self.pause {
                if self.hold {
                    self.holdtick = true;
                } else {
                    self.resync = true;
                    self.tick_second();
                }
            }
        }
    }

    fn irq(&mut self, period: u8) {
        if !self.stop && !self.pause && period == self.irqperiod {
            self.irqflag = true;
        }
    }

    fn round_seconds(&mut self) {
        if !self.roundseconds {
            return;
        }
        self.roundseconds = false;
        if self.secondhi >= 3 {
            self.tick_minute();
        }
        self.secondlo = 0;
        self.secondhi = 0;
    }

    pub fn read(&mut self, addr: u16, mdr: u8) -> u8 {
        match addr & 3 {
            0 => self.chipselect,
            1 => {
                if self.chipselect != 1 || !self.ready {
                    return 0;
                }
                match self.state {
                    EpsonState::Write => self.mdr,
                    EpsonState::Read => {
                        self.ready = false;
                        self.wait = 8;
                        let at = self.offset;
                        self.offset = (self.offset + 1) & 15;
                        self.register(at)
                    }
                    _ => 0,
                }
            }
            2 => (self.ready as u8) << 7,
            _ => mdr,
        }
    }

    pub fn write(&mut self, addr: u16, value: u8) {
        let value = value & 15;
        match addr & 3 {
            0 => {
                self.chipselect = value & 3;
                if self.chipselect != 1 {
                    self.state = EpsonState::Mode;
                    self.offset = 0;
                    self.resync = false;
                    self.pause = false;
                    self.test = false;
                }
                self.ready = true;
            }
            1 if self.chipselect == 1 && self.ready => {
                match self.state {
                    EpsonState::Mode => {
                        if value != 0x03 && value != 0x0C {
                            return;
                        }
                        self.state = EpsonState::Seek;
                    }
                    EpsonState::Seek => {
                        if self.mdr == 0x03 {
                            self.state = EpsonState::Write;
                        }
                        if self.mdr == 0x0C {
                            self.state = EpsonState::Read;
                        }
                        self.offset = value;
                    }
                    EpsonState::Write => {
                        let at = self.offset;
                        self.offset = (self.offset + 1) & 15;
                        self.set_register(at, value);
                    }
                    EpsonState::Read => return,
                }
                self.ready = false;
                self.wait = 8;
                self.mdr = value;
            }
            _ => {}
        }
    }

    fn register(&mut self, at: u8) -> u8 {
        let resync = (self.resync as u8) << 3;
        match at {
            0 => self.secondlo,
            1 => self.secondhi | (self.batteryfailure as u8) << 3,
            2 => self.minutelo,
            3 => self.minutehi | resync,
            4 => self.hourlo,
            5 => self.hourhi | (self.meridian as u8) << 2 | resync,
            6 => self.daylo,
            7 => self.dayhi | (self.dayram as u8) << 2 | resync,
            8 => self.monthlo,
            9 => self.monthhi | self.monthram << 1 | resync,
            10 => self.yearlo,
            11 => self.yearhi,
            12 => self.weekday | resync,
            13 => {
                let flag = self.irqflag && !self.irqmask;
                self.irqflag = false;
                self.hold as u8 | (self.calendar as u8) << 1 | (flag as u8) << 2 | (self.roundseconds as u8) << 3
            }
            14 => self.irqmask as u8 | (self.irqduty as u8) << 1 | self.irqperiod << 2,
            _ => self.pause as u8 | (self.stop as u8) << 1 | (self.atime as u8) << 2 | (self.test as u8) << 3,
        }
    }

    fn set_register(&mut self, at: u8, d: u8) {
        let bit = |n: u8| d >> n & 1 != 0;
        match at {
            0 => self.secondlo = d,
            1 => {
                self.secondhi = d & 7;
                self.batteryfailure = bit(3);
            }
            2 => self.minutelo = d,
            3 => self.minutehi = d & 7,
            4 => self.hourlo = d,
            5 => {
                self.hourhi = d & 3;
                self.meridian = bit(2);
                self.hours_as_set();
            }
            6 => self.daylo = d,
            7 => {
                self.dayhi = d & 3;
                self.dayram = bit(2);
            }
            8 => self.monthlo = d,
            9 => {
                self.monthhi = d & 1;
                self.monthram = d >> 1 & 3;
            }
            10 => self.yearlo = d,
            11 => self.yearhi = d,
            12 => self.weekday = d & 7,
            13 => {
                let held = self.hold;
                self.hold = bit(0);
                self.calendar = bit(1);
                self.roundseconds = bit(3);
                // A second that passed while held is counted on release.
                if held && !self.hold && self.holdtick {
                    self.holdtick = false;
                    self.tick_second();
                }
            }
            14 => {
                self.irqmask = bit(0);
                self.irqduty = bit(1);
                self.irqperiod = d >> 2 & 3;
            }
            _ => {
                self.pause = bit(0);
                self.stop = bit(1);
                self.atime = bit(2);
                self.test = bit(3);
                self.hours_as_set();
                if self.pause {
                    self.secondlo = 0;
                    self.secondhi = 0;
                }
            }
        }
    }

    /// The 24-hour clock has no afternoon bit, and the 12-hour one no
    /// twenties.
    fn hours_as_set(&mut self) {
        if self.atime {
            self.meridian = false;
        } else {
            self.hourhi &= 1;
        }
    }

    /// A digit counted on, as the chip does it: whether it went round.
    fn count(digit: &mut u8) -> bool {
        if *digit <= 8 || *digit == 12 {
            *digit = (*digit + 1) & 15;
            false
        } else {
            true
        }
    }

    fn tick_second(&mut self) {
        if Self::count(&mut self.secondlo) {
            self.secondlo = 0;
            if self.secondhi < 5 {
                self.secondhi += 1;
            } else {
                self.secondhi = 0;
                self.tick_minute();
            }
        }
    }

    fn tick_minute(&mut self) {
        if Self::count(&mut self.minutelo) {
            self.minutelo = 0;
            if self.minutehi < 5 {
                self.minutehi += 1;
            } else {
                self.minutehi = 0;
                self.tick_hour();
            }
        }
    }

    fn tick_hour(&mut self) {
        let odd = |lo: u8| (lo & 1 == 0) as u8;
        if self.atime {
            if self.hourhi < 2 {
                if Self::count(&mut self.hourlo) {
                    self.hourlo = odd(self.hourlo);
                    self.hourhi = (self.hourhi + 1) & 3;
                }
            } else if self.hourlo != 3 && self.hourlo & 4 == 0 {
                if self.hourlo <= 8 || self.hourlo >= 12 {
                    self.hourlo = (self.hourlo + 1) & 15;
                } else {
                    self.hourlo = odd(self.hourlo);
                    self.hourhi = (self.hourhi + 1) & 3;
                }
            } else {
                self.hourlo = odd(self.hourlo);
                self.hourhi = 0;
                self.tick_day();
            }
        } else if self.hourhi == 0 {
            if Self::count(&mut self.hourlo) {
                self.hourlo = odd(self.hourlo);
                self.hourhi ^= 1;
            }
        } else {
            if self.hourlo & 1 != 0 {
                self.meridian = !self.meridian;
            }
            if self.hourlo < 2 || matches!(self.hourlo, 4 | 5 | 8 | 12) {
                self.hourlo = (self.hourlo + 1) & 15;
            } else {
                self.hourlo = odd(self.hourlo);
                self.hourhi ^= 1;
            }
            if !self.meridian && self.hourlo & 1 == 0 {
                self.tick_day();
            }
        }
    }

    fn tick_day(&mut self) {
        if !self.calendar {
            return;
        }
        self.weekday = (self.weekday + 1 + (self.weekday == 6) as u8) & 7;
        // The months are 1 to 9 and $10 to $12; the rest are as the chip
        // has them.
        let month = self.monthhi << 4 | self.monthlo;
        let mut days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            2 => 28,
            m if m >= 13 && m & 1 == 0 => 31,
            _ => 30,
        };
        if days == 28 {
            let leap = if self.yearhi & 1 == 0 { self.yearlo & 3 == 0 } else { self.yearlo.wrapping_sub(2) & 3 == 0 };
            days += leap as u32;
        }
        let (hi, lo) = (self.dayhi, self.daylo);
        let last = match days {
            28 => hi == 3 || hi == 2 && lo >= 8,
            29 => hi == 3 || hi == 2 && lo > 8 && lo != 12,
            30 => hi == 3 || hi == 2 && (lo == 10 || lo == 14),
            _ => hi == 3 && lo & 3 != 0,
        };
        if last {
            self.daylo = 1;
            self.dayhi = 0;
            return self.tick_month();
        }
        if Self::count(&mut self.daylo) {
            self.daylo = (self.daylo & 1 == 0) as u8;
            self.dayhi = (self.dayhi + 1) & 3;
        }
    }

    fn tick_month(&mut self) {
        if self.monthhi == 0 || self.monthlo & 2 == 0 {
            if Self::count(&mut self.monthlo) {
                self.monthlo = (self.monthlo & 1 == 0) as u8;
                self.monthhi ^= 1;
            }
        } else {
            self.monthlo = (self.monthlo & 1 == 0) as u8;
            self.monthhi = 0;
            self.tick_year();
        }
    }

    fn tick_year(&mut self) {
        if Self::count(&mut self.yearlo) {
            self.yearlo = (self.yearlo & 1 == 0) as u8;
            if Self::count(&mut self.yearhi) {
                self.yearhi = (self.yearhi & 1 == 0) as u8;
            }
        }
    }

    /// What the save keeps: the registers, and `now`.
    pub fn saved(&self, now: u64) -> [u8; SAVED] {
        let resync = (self.resync as u8) << 7;
        let mut data = [0; SAVED];
        data[0] = self.secondlo | self.secondhi << 4 | (self.batteryfailure as u8) << 7;
        data[1] = self.minutelo | self.minutehi << 4 | resync;
        data[2] = self.hourlo | self.hourhi << 4 | (self.meridian as u8) << 6 | resync;
        data[3] = self.daylo | self.dayhi << 4 | (self.dayram as u8) << 6 | resync;
        data[4] = self.monthlo | self.monthhi << 4 | self.monthram << 5 | resync;
        data[5] = self.yearlo | self.yearhi << 4;
        data[6] = self.weekday | (self.resync as u8) << 3 | (self.hold as u8) << 4 | (self.calendar as u8) << 5 | (self.irqflag as u8) << 6 | (self.roundseconds as u8) << 7;
        data[7] = self.irqmask as u8 | (self.irqduty as u8) << 1 | self.irqperiod << 2 | (self.pause as u8) << 4 | (self.stop as u8) << 5 | (self.atime as u8) << 6 | (self.test as u8) << 7;
        data[8..].copy_from_slice(&now.to_le_bytes());
        data
    }

    /// Take the registers back from a save, and put the time forward by
    /// the time since.
    pub fn restore(&mut self, data: &[u8; SAVED], now: u64) {
        let bit = |byte: usize, n: u8| data[byte] >> n & 1 != 0;
        self.secondlo = data[0] & 15;
        self.secondhi = data[0] >> 4 & 7;
        self.batteryfailure = bit(0, 7);
        self.minutelo = data[1] & 15;
        self.minutehi = data[1] >> 4 & 7;
        self.resync = bit(1, 7);
        self.hourlo = data[2] & 15;
        self.hourhi = data[2] >> 4 & 3;
        self.meridian = bit(2, 6);
        self.daylo = data[3] & 15;
        self.dayhi = data[3] >> 4 & 3;
        self.dayram = bit(3, 6);
        self.monthlo = data[4] & 15;
        self.monthhi = data[4] >> 4 & 1;
        self.monthram = data[4] >> 5 & 3;
        self.yearlo = data[5] & 15;
        self.yearhi = data[5] >> 4;
        self.weekday = data[6] & 7;
        self.hold = bit(6, 4);
        self.calendar = bit(6, 5);
        self.irqflag = bit(6, 6);
        self.roundseconds = bit(6, 7);
        self.irqmask = bit(7, 0);
        self.irqduty = bit(7, 1);
        self.irqperiod = data[7] >> 2 & 3;
        self.pause = bit(7, 4);
        self.stop = bit(7, 5);
        self.atime = bit(7, 6);
        self.test = bit(7, 7);
        // The time away counts as the chip itself would have counted
        // it: not at all while stopped or paused, and held, it owes the
        // one second it remembers. (bsnes counts it regardless; a game's
        // own check of the battery stops the clock, cuts the power and
        // expects the same time after.)
        let away = now.saturating_sub(stamp(data));
        if self.stop || self.pause {
            return;
        }
        if self.hold {
            self.holdtick |= away > 0;
            return;
        }
        let [days, hours, minutes, seconds] = apart(away);
        (0..days).for_each(|_| self.tick_day());
        (0..hours).for_each(|_| self.tick_hour());
        (0..minutes).for_each(|_| self.tick_minute());
        (0..seconds).for_each(|_| self.tick_second());
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.saved(0)[..8]);
        w.u32(self.clocks);
        w.u32(self.seconds);
        w.u8(self.chipselect);
        w.u8(self.state as u8);
        w.u8(self.mdr);
        w.u8(self.offset);
        w.u32(self.wait);
        w.bool(self.ready);
        w.bool(self.holdtick);
        w.u64(self.behind);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let mut data = [0; SAVED];
        r.bytes_into(&mut data[..8])?;
        self.restore(&data, 0);
        self.clocks = r.u32()?;
        self.seconds = r.u32()?;
        self.chipselect = r.u8()?;
        self.state = match r.u8()? {
            0 => EpsonState::Mode,
            1 => EpsonState::Seek,
            2 => EpsonState::Read,
            3 => EpsonState::Write,
            _ => return Err(StateError::UnexpectedEof),
        };
        self.mdr = r.u8()?;
        self.offset = r.u8()?;
        self.wait = r.u32()?;
        self.ready = r.bool()?;
        self.holdtick = r.bool()?;
        self.behind = r.u64()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 21_477_272;

    /// Set the S-RTC, digit by digit, as a game does.
    fn set(rtc: &mut Srtc, digits: [u8; 12]) {
        rtc.write(1, 0x0E);
        rtc.write(1, 0x04);
        rtc.write(1, 0x0D);
        rtc.write(1, 0x0E);
        rtc.write(1, 0x00);
        for d in digits {
            rtc.write(1, d);
        }
        rtc.write(1, 0x0D);
    }

    fn told(rtc: &mut Srtc) -> Vec<u8> {
        (0..15).map(|_| rtc.read(0, 0)).collect()
    }

    #[test]
    fn the_s_rtc_tells_the_time_it_was_set_and_counts_on() {
        let mut rtc = Srtc::new(RATE);
        // 23:59:58 on the 31st of December, 1999: year 999 after 1000.
        set(&mut rtc, [8, 5, 9, 5, 3, 2, 1, 3, 12, 9, 9, 9]);
        // A mark before and after, and Friday worked out by the chip.
        assert_eq!(told(&mut rtc), [15, 8, 5, 9, 5, 3, 2, 1, 3, 12, 9, 9, 9, 5, 15]);
        assert_eq!(rtc.read(1, 0x42), 0x42, "nothing answers at the other address");
        rtc.run(2 * RATE as u64);
        assert_eq!(told(&mut rtc), [15, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 10, 5, 15], "the year 2000; the weekday is only set");
    }

    #[test]
    fn the_s_rtc_is_put_forward_by_the_time_away() {
        let mut rtc = Srtc::new(RATE);
        // Noon on the 28th of February, 2024.
        set(&mut rtc, [0, 0, 0, 0, 2, 1, 8, 2, 2, 4, 2, 0]);
        rtc.month = 2;
        rtc.year = 1024;
        let kept = rtc.saved(1_000);
        let mut later = Srtc::new(RATE);
        // A day, an hour, a minute and a second on, in a leap year.
        later.restore(&kept, 1_000 + 86_400 + 3_600 + 60 + 1);
        assert_eq!((later.month, later.day, later.hour, later.minute, later.second), (2, 29, 13, 1, 1));
        // A save from the future changes nothing.
        let mut same = Srtc::new(RATE);
        same.restore(&kept, 5);
        assert_eq!(same.saved(1_000), kept);
        // A state brings all of it back.
        let mut w = StateWriter::new();
        later.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut other = Srtc::new(RATE);
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(other, later);
    }

    /// Wait out the chip's answer, and say a nibble to it.
    fn say(rtc: &mut EpsonRtc, value: u8) {
        rtc.run(200);
        assert_eq!(rtc.read(2, 0), 0x80, "ready");
        rtc.write(1, value);
        assert_eq!(rtc.read(2, 0), 0, "busy for eight ticks");
    }

    fn start(rtc: &mut EpsonRtc, command: u8, at: u8) {
        rtc.write(0, 0);
        rtc.write(0, 1);
        say(rtc, command);
        say(rtc, at);
    }

    fn heard(rtc: &mut EpsonRtc, at: u8, count: usize) -> Vec<u8> {
        start(rtc, 0x0C, at);
        (0..count)
            .map(|_| {
                rtc.run(200);
                rtc.read(1, 0)
            })
            .collect()
    }

    #[test]
    fn the_epson_clock_is_set_and_counts_on() {
        let mut rtc = EpsonRtc::new(RATE);
        assert_eq!(heard(&mut rtc, 1, 1), [8], "a flat battery, until the game sets the time");
        // The 24-hour clock with the calendar on, then 23:59:59 on
        // Saturday the 31st of December, 1999.
        start(&mut rtc, 0x03, 13);
        for d in [2, 0, 4] {
            say(&mut rtc, d);
        }
        start(&mut rtc, 0x03, 0);
        for d in [9, 5, 9, 5, 3, 2, 1, 3, 2, 1, 9, 9, 6] {
            say(&mut rtc, d);
        }
        assert_eq!(heard(&mut rtc, 0, 13), [9, 5, 9, 5, 3, 2, 1, 3, 2, 1, 9, 9, 6]);
        rtc.run(RATE as u64);
        // Midnight on Sunday the first of January, 00. Letting go of the
        // chip to ask again clears its mark that the time changed.
        assert!(rtc.resync);
        assert_eq!(heard(&mut rtc, 0, 13), [0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0]);
        assert_eq!(rtc.read(0, 0), 1);
        assert_eq!(rtc.read(3, 0x55), 0x55);
    }

    /// What Tengai Makyou Zero's own check of the battery does: stop
    /// the clock at a known time, cut the power, and read it back.
    #[test]
    fn a_stopped_epson_clock_stays_where_it_was() {
        let mut rtc = EpsonRtc::new(RATE);
        start(&mut rtc, 0x03, 0);
        for d in [0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0] {
            say(&mut rtc, d);
        }
        // Held, and stopped.
        start(&mut rtc, 0x03, 13);
        for d in [1, 15, 6] {
            say(&mut rtc, d);
        }
        let kept = rtc.saved(500);
        let mut later = EpsonRtc::new(RATE);
        later.restore(&kept, 500 + 86_400 + 106);
        assert_eq!(heard(&mut later, 0, 16), [0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1, 15, 6]);

        // Held but running, it owes the one second a hold remembers.
        start(&mut rtc, 0x03, 15);
        say(&mut rtc, 0);
        let mut later = EpsonRtc::new(RATE);
        later.restore(&rtc.saved(500), 500 + 106);
        assert!(later.holdtick);
        assert_eq!(heard(&mut later, 0, 2), [0, 0]);
    }

    #[test]
    fn the_epson_clock_is_kept_and_put_forward() {
        let mut rtc = EpsonRtc::new(RATE);
        start(&mut rtc, 0x03, 13);
        for d in [2, 0, 4] {
            say(&mut rtc, d);
        }
        // 09:58:00 on the 28th of February, 96: a leap year.
        start(&mut rtc, 0x03, 0);
        for d in [0, 0, 8, 5, 9, 0, 8, 2, 2, 0, 6, 9, 3] {
            say(&mut rtc, d);
        }
        let kept = rtc.saved(500);
        let mut later = EpsonRtc::new(RATE);
        later.restore(&kept, 500 + 86_400 + 120 + 7);
        assert_eq!(heard(&mut later, 0, 10), [7, 0, 0, 0, 0, 1, 9, 2, 2, 0]);
        // Held, a second waits for the release.
        start(&mut later, 0x03, 13);
        say(&mut later, 3);
        later.run(RATE as u64);
        assert_eq!(heard(&mut later, 0, 1), [7]);
        start(&mut later, 0x03, 13);
        say(&mut later, 2);
        assert_eq!(heard(&mut later, 0, 1), [8]);
        let mut w = StateWriter::new();
        later.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut other = EpsonRtc::new(RATE);
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(other, later);
    }
}
