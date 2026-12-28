//! The Satellaview itself: the unit under the console, which the BS-X
//! cartridge speaks to through `$2188-$219F`. It received the broadcast;
//! here it is a receiver with two things in the air: the time, and the
//! list of channels that says where the time is.
//!
//! The unit listens to two channels at once, and each has a queue of
//! what has come in: units of 22 bytes of data, each with a byte that
//! says where in a transmission it falls. The BS-X program reads the
//! list of channels on entering its town; a download that wants the
//! time asks the program which channel has it, and tunes the second
//! stream there itself. With no list it tunes to a channel nothing is
//! on, and waits: so the first *BS Zelda*, which does nothing until it
//! has seen the minute change.
//!
//! The registers, the transmissions' headers, the list of channels and
//! the time's packet are as nocash's *fullsnes* gives them; the
//! registers that only keep what is written, after bsnes's
//! (`sfc/expansion/satellaview`, GPL-3.0-or-later).

use tessera_core::{StateError, StateReader, StateWriter};

/// The first of its registers, and how many there are.
const BASE: u16 = 0x2188;
const COUNT: usize = 0x18;

/// The bytes in one unit of data.
const UNIT: u8 = 22;

/// A unit's status byte: the first of its transmission, and the last.
const FIRST: u8 = 0x10;
const LAST: u8 = 0x80;

/// The channel the list of channels is on: the one channel the BS-X
/// program knows without it.
const LIST: u16 = 0x0124;

/// The channel the time is on. The broadcast's own isn't known, and
/// nothing depends on it: the list says where it is.
const TIME: u16 = 0x0122;

/// The list of channels, without its header: the time, under both the
/// names downloads ask for it by (1.1.0.8 and 1.2.0.48).
pub fn channel_list() -> Vec<u8> {
    let mut list = vec![b'S', b'F', 0, 0, 0, 0, 2];
    // The sum of the bytes so far.
    list.push(list.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)));
    for name in [[1, 1, 0, 8], [1, 2, 0, 48]] {
        // One channel under the name's first half, with the second: a
        // transmission a second, to memory, that starts nothing.
        list.extend([name[0], name[1], 1, 0, name[2], name[3], 0, 0, 0, 0, 0, 0, 1, 0]);
        list.extend(TIME.to_le_bytes());
    }
    list
}

/// What a channel transmits at `now`, over and over: nothing, on all
/// but two.
fn transmission(channel: u16, now: u64) -> Vec<u8> {
    match channel {
        LIST => {
            let list = channel_list();
            // A header of five bytes: two that mean nothing here, and
            // the length that follows.
            let mut all = vec![0, 0, 0, (list.len() >> 8) as u8, list.len() as u8];
            all.extend(list);
            all
        }
        TIME => {
            // A header of ten: the length after its first five, a 1,
            // the one part there is, and where in the whole it goes.
            let mut all = vec![0, 0, 0, 0, 13, 1, 1, 0, 0, 0];
            all.extend(packet_time(now));
            all
        }
        _ => Vec::new(),
    }
}

/// When in the day the broadcast's clock starts by itself, in seconds: at six in
/// the evening, the hour the games that follow the clock were on. *BS
/// F-Zero Grand Prix 2* takes entries only in that hour, and the first
/// *BS Zelda* shows its opening before it and lets go of Link at seven
/// minutes past.
const START: u64 = 18 * 3_600;
/// And for *BS Zelda*, whose first seven minutes were a story told by
/// radio: just before Link can move. What the hour has in store for him
/// comes after.
const START_ZELDA: u64 = START + 6 * 60 + 30;

/// The player's choice of when the broadcast's clock starts.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Clock {
    /// By the download.
    #[default]
    Auto,
    /// At a time of day, in seconds.
    At(u64),
    /// At the time it is where the player is.
    Here,
}

/// One of the two channels the unit listens to.
#[derive(Clone, Default, PartialEq, Debug)]
struct Stream {
    /// The channel asked for.
    channel: u16,
    /// Whether the status bytes and the data are being taken in: a write
    /// to either register says, and empties what was waiting.
    status_on: bool,
    data_on: bool,
    /// What waits: status bytes, and bytes of data, of a transmission
    /// of `units` units.
    statuses: u8,
    bytes: u16,
    units: u8,
    /// The status byte and the data byte last read, and every status
    /// byte's bits since the summary was last read.
    status: u8,
    data: u8,
    summary: u8,
    /// When the waiting transmission was sent, in seconds since 1970.
    sent: u64,
}

impl Stream {
    /// How many units wait. Asking is what brings the next one in.
    fn waiting(&mut self, now: u64) -> u8 {
        if !self.status_on || !self.data_on {
            return 0;
        }
        if self.statuses == 0 && self.bytes == 0 {
            let units = transmission(self.channel, now).len().div_ceil(usize::from(UNIT));
            self.sent = now;
            self.units = units as u8;
            self.statuses = units as u8;
            self.bytes = units as u16 * u16::from(UNIT);
        }
        self.statuses
    }

    fn read_status(&mut self) -> u8 {
        if !self.status_on {
            return 0;
        }
        if self.statuses > 0 {
            let first = if self.statuses == self.units { FIRST } else { 0 };
            self.statuses -= 1;
            self.status = first | if self.statuses == 0 { LAST } else { 0 };
        }
        self.summary |= self.status;
        self.status
    }

    fn read_data(&mut self) -> u8 {
        if !self.data_on {
            return 0;
        }
        if self.bytes > 0 {
            let at = usize::from(u16::from(self.units) * u16::from(UNIT) - self.bytes);
            // Past its end, the last unit is filled out with nothing.
            self.data = transmission(self.channel, self.sent).get(at).copied().unwrap_or(0);
            self.bytes -= 1;
        }
        self.data
    }

    fn read_summary(&mut self) -> u8 {
        std::mem::take(&mut self.summary)
    }

    fn empty(&mut self) {
        self.statuses = 0;
        self.bytes = 0;
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.u16(self.channel);
        w.bool(self.status_on);
        w.bool(self.data_on);
        w.bytes(&[self.statuses, self.units, self.status, self.data, self.summary]);
        w.u16(self.bytes);
        w.u64(self.sent);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.channel = r.u16()?;
        self.status_on = r.bool()?;
        self.data_on = r.bool()?;
        let mut five = [0; 5];
        r.bytes_into(&mut five)?;
        [self.statuses, self.units, self.status, self.data, self.summary] = five;
        self.statuses = self.statuses.min(self.units);
        self.bytes = r.u16()?.min(u16::from(self.units) * u16::from(UNIT));
        self.sent = r.u64()?;
        Ok(())
    }
}

/// The time as the broadcast told it, at `now` seconds since 1970:
/// seconds, minutes, hours, the day of the week from Monday as 1, the
/// day, the month, and the year in two bytes.
fn packet_time(now: u64) -> [u8; 8] {
    let days = now / 86_400;
    // The day's date, by Howard Hinnant's `civil_from_days`.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    // The first of 1970 was a Thursday.
    let weekday = (days + 3) % 7 + 1;
    [(now % 60) as u8, (now / 60 % 60) as u8, (now / 3_600 % 24) as u8, weekday as u8, day as u8, month as u8, year as u8, (year >> 8) as u8]
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct BaseUnit {
    /// When the clock starts, the next time it does. It isn't in a save
    /// state, which has the time it started.
    pub choice: Clock,
    /// Whether the pack in the slot is one of *BS Zelda*'s.
    pub zelda: bool,
    regs: [u8; COUNT],
    streams: [Stream; 2],
    /// The broadcast's time when the unit was first asked anything, in
    /// seconds since 1970, and the pictures shown since: its clock goes
    /// at the game's pace, so a game is the same every time it is run.
    started: u64,
    frames: u32,
}

impl BaseUnit {
    pub fn power(&mut self) {
        *self = Self { choice: self.choice, zelda: self.zelda, ..Self::default() };
    }

    /// Whether an address in the lower banks is the unit's.
    pub fn has(a: u16) -> bool {
        (BASE..BASE + COUNT as u16).contains(&a)
    }

    fn reg(&mut self, a: u16) -> &mut u8 {
        &mut self.regs[(a - BASE) as usize]
    }

    /// A picture has gone by.
    pub fn frame(&mut self) {
        self.frames = self.frames.saturating_add(1);
    }

    /// The broadcast's time, where the world's is `now`.
    fn clock(&mut self, now: u64) -> u64 {
        if self.started == 0 {
            let day = now - now % 86_400;
            self.started = match self.choice {
                Clock::Auto if self.zelda => day + START_ZELDA,
                Clock::Auto => day + START,
                Clock::At(time) => day + time,
                Clock::Here => now.saturating_add_signed(chrono::Local::now().offset().local_minus_utc().into()),
            };
        }
        self.started + u64::from(self.frames) / 60
    }

    /// A read, at `now` seconds since 1970: `None` where nothing answers.
    pub fn read(&mut self, a: u16, now: u64) -> Option<u8> {
        let now = self.clock(now);
        if a < 0x2194 {
            let stream = &mut self.streams[usize::from(a >= 0x218E)];
            return Some(match (a - BASE) % 6 {
                0 => stream.channel as u8,
                1 => (stream.channel >> 8) as u8,
                2 => stream.waiting(now),
                3 => stream.read_status(),
                4 => stream.read_data(),
                _ => stream.read_summary(),
            });
        }
        match a {
            0x2194 | 0x2196 | 0x2197 | 0x2199 => Some(*self.reg(a)),
            _ => None,
        }
    }

    pub fn write(&mut self, a: u16, value: u8) {
        if a < 0x2194 {
            let stream = &mut self.streams[usize::from(a >= 0x218E)];
            match (a - BASE) % 6 {
                0 => stream.channel = stream.channel & 0xFF00 | u16::from(value),
                1 => stream.channel = stream.channel & 0x00FF | u16::from(value) << 8,
                3 => {
                    stream.status_on = value != 0;
                    stream.empty();
                }
                4 => {
                    stream.data_on = value != 0;
                    stream.empty();
                }
                _ => {}
            }
            return;
        }
        if let 0x2194 | 0x2197 | 0x2199 = a {
            *self.reg(a) = value;
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        for stream in &self.streams {
            stream.save_state(w);
        }
        w.u64(self.started);
        w.u32(self.frames);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes_into(&mut self.regs)?;
        self.streams.iter_mut().try_for_each(|stream| stream.load_state(r))?;
        self.started = r.u64()?;
        self.frames = r.u32()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Sunday, the 9th of September 2001.
    const NOW: u64 = 1_000_000_000;

    #[test]
    fn the_time_is_a_unit_on_its_channel() {
        let mut unit = BaseUnit::default();
        unit.write(0x218E, TIME as u8);
        unit.write(0x218F, (TIME >> 8) as u8);
        // Nothing comes in until both of a stream's queues are taken.
        assert_eq!(unit.read(0x2190, NOW), Some(0));
        unit.write(0x2191, 1);
        assert_eq!(unit.read(0x2190, NOW), Some(0));
        unit.write(0x2192, 1);
        assert_eq!(unit.read(0x2190, NOW), Some(1));
        assert_eq!(unit.read(0x2191, NOW), Some(0x90));
        let bytes: Vec<u8> = (0..22).map(|_| unit.read(0x2192, NOW).unwrap()).collect();
        assert_eq!(bytes, [0, 0, 0, 0, 13, 1, 1, 0, 0, 0, 0, 0, 18, 7, 9, 9, 0xD1, 0x07, 0, 0, 0, 0]);
        // The summary holds the status bits until it is read.
        assert_eq!((unit.read(0x2193, NOW), unit.read(0x2193, NOW)), (Some(0x90), Some(0)));
        // The queue is empty, and asking brings the time in again.
        (0..300).for_each(|_| unit.frame());
        assert_eq!(unit.read(0x2190, NOW), Some(1));
        assert_eq!((0..11).map(|_| unit.read(0x2192, NOW).unwrap()).last(), Some(5));
    }

    #[test]
    fn the_list_of_channels_comes_in_three_units() {
        let mut unit = BaseUnit::default();
        unit.write(0x2188, 0x24);
        unit.write(0x2189, 0x01);
        unit.write(0x218B, 1);
        unit.write(0x218C, 1);
        assert_eq!((unit.read(0x2188, NOW), unit.read(0x2189, NOW), unit.read(0x218A, NOW)), (Some(0x24), Some(0x01), Some(3)));
        // The first, one between, and the last.
        assert_eq!([(); 3].map(|()| unit.read(0x218B, NOW).unwrap()), [0x10, 0x00, 0x80]);
        let bytes: Vec<u8> = (0..66).map(|_| unit.read(0x218C, NOW).unwrap()).collect();
        let list = channel_list();
        assert_eq!(bytes[..5], [0, 0, 0, 0, 40]);
        assert_eq!(bytes[5..45], list);
        assert!(bytes[45..].iter().all(|b| *b == 0));
        // Its mark, its two channels and its sum; then the time as
        // 1.1.0.8, wherever the time is.
        assert_eq!(list[..8], [b'S', b'F', 0, 0, 0, 0, 2, 0x9B]);
        assert_eq!(list[8..24], [1, 1, 1, 0, 0, 8, 0, 0, 0, 0, 0, 0, 1, 0, TIME as u8, (TIME >> 8) as u8]);
    }

    #[test]
    fn the_clock_starts_at_six_and_goes_with_the_pictures() {
        let mut unit = BaseUnit::default();
        unit.write(0x218E, TIME as u8);
        unit.write(0x218F, (TIME >> 8) as u8);
        // As a game does: empty the queues, and read what comes next.
        let time = |unit: &mut BaseUnit, now| {
            unit.write(0x2191, 1);
            unit.write(0x2192, 1);
            unit.read(0x2190, now);
            let bytes: Vec<u8> = (0..22).map(|_| unit.read(0x2192, now).unwrap()).collect();
            [bytes[12], bytes[11], bytes[10]]
        };
        // Whatever the time of day outside, and however long passes there.
        assert_eq!(time(&mut unit, 1_000_000_000), [18, 0, 0]);
        assert_eq!(time(&mut unit, 1_000_050_000), [18, 0, 0]);
        for _ in 0..7 * 60 * 60 + 90 {
            unit.frame();
        }
        assert_eq!(time(&mut unit, 1_000_050_000), [18, 7, 1]);
        let mut w = StateWriter::new();
        unit.save_state(&mut w);
        let mut other = BaseUnit::default();
        other.load_state(&mut StateReader::new(&w.into_bytes())).unwrap();
        assert_eq!(other, unit);
    }

    #[test]
    fn the_clock_starts_when_the_player_says() {
        let start = |choice, zelda| {
            let mut unit = BaseUnit { choice, zelda, ..BaseUnit::default() };
            // The choice outlives the power button.
            unit.clock(NOW);
            unit.power();
            unit.clock(NOW) % 86_400
        };
        assert_eq!(start(Clock::Auto, false), 18 * 3_600);
        assert_eq!(start(Clock::Auto, true), 18 * 3_600 + 390);
        assert_eq!(start(Clock::At(18 * 3_600), true), 18 * 3_600);
        // Once it goes, another choice waits for the next start.
        let mut unit = BaseUnit::default();
        unit.clock(NOW);
        unit.choice = Clock::At(0);
        assert_eq!(unit.clock(NOW) % 86_400, 18 * 3_600);
    }

    #[test]
    fn another_channel_is_silent() {
        let mut unit = BaseUnit::default();
        unit.write(0x2188, 0x21);
        unit.write(0x2189, 0x01);
        unit.write(0x218B, 1);
        unit.write(0x218C, 1);
        assert_eq!((unit.read(0x218A, NOW), unit.read(0x218B, NOW), unit.read(0x218C, NOW)), (Some(0), Some(0), Some(0)));
    }

    #[test]
    fn the_other_registers_keep_what_is_written() {
        let mut unit = BaseUnit::default();
        unit.write(0x2194, 0x0D);
        unit.write(0x2199, 0x81);
        assert_eq!((unit.read(0x2194, 0), unit.read(0x2199, 0), unit.read(0x2195, 0), unit.read(0x219A, 0)), (Some(0x0D), Some(0x81), None, None));
        assert!(BaseUnit::has(0x2188) && BaseUnit::has(0x219F) && !BaseUnit::has(0x2187) && !BaseUnit::has(0x21A0));
    }

    #[test]
    fn dates_come_out_of_seconds() {
        // The first of March in a leap year, a Wednesday.
        assert_eq!(packet_time(951_868_800)[3..], [3, 1, 3, 0xD0, 0x07]);
        // And the first of 1970, a Thursday.
        assert_eq!(packet_time(0)[3..], [4, 1, 1, 0xB2, 0x07]);
    }
}
