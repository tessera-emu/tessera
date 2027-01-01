//! The CD drive, the chip that decodes its sectors (Sanyo's LC8951), and its
//! music.
//!
//! After Geolith by Rupert Carmichael and Romain Tisserand (BSD-3-Clause),
//! NeoCD by Fabrice Martinez (LGPL-3.0-or-later) and MAME's drive by David
//! Haywood (BSD-3-Clause).

use std::collections::VecDeque;

use tessera_core::disc::{Disc, SECTOR_BYTES, TrackKind, msf, sector_at, user_data};
use tessera_core::{StateError, StateReader, StateWriter};

/// A disc's samples go by at 44,100 a second and the sound chip's at 55,556:
/// so many of these to one of those.
const STEP: u32 = 3969;
const STEPS: u32 = 5000;

/// Ticks of the crystal between two sectors. With nothing to read the drive
/// still answers, about 64.6 times a second.
const SECTOR: u64 = 24_000_000 / 75;
const IDLE: u64 = 371_287;

/// What the drive says it's doing.
mod status {
    pub const IDLE: u8 = 0;
    pub const PLAYS: u8 = 1;
    pub const SEEKS: u8 = 2;
    pub const SCANS: u8 = 3;
    pub const PAUSED: u8 = 4;
    pub const STOPPED: u8 = 9;
    pub const ENDED: u8 = 0xC;
}

/// How far a scan goes in a step, in sectors.
const SCAN: u32 = 30;

// The decoder's bits that matter here. Those of `IFSTAT` are 0 for yes.
const DECODES: u8 = 0x80;
const AUTO_FORM: u8 = 0x10;
const HIDES_HEADER: u8 = 1;
const ASKS_WHEN_DECODED: u8 = 0x20;
const SENDS: u8 = 2;
const DECODED: u8 = 0x20;
const SENT: u8 = 0x40;
const SENDING: u8 = 8;
const CHECKS_OUT: u8 = 0x80;

pub struct Drive {
    disc: Box<dyn Disc>,
    at: u32,
    turns: bool,
    status: u8,
    /// A command and a reply are ten nybbles, the last one their sum. They
    /// pass one at a time.
    command: [u8; 10],
    reply: [u8; 10],
    sent: u8,
    told: u8,
    strobe: bool,

    register: u8,
    /// `IFCTRL`, and then the two `CTRL`s.
    control: [u8; 3],
    flags: u8,
    /// What is sent next, and how many bytes of it less one.
    send_from: u16,
    send: u16,
    /// Where the next sector goes, and where the last one is.
    write_at: u16,
    sector_at: u16,
    header: [u8; 4],
    stats: [u8; 4],
    buffer: Box<[u8; 0x1_0000]>,

    music: VecDeque<[i16; 2]>,
    was: [i16; 2],
    now: [i16; 2],
    way: u32,
}

fn bcd(v: u8) -> u8 {
    v / 10 << 4 | v % 10
}

fn sum(packet: &[u8; 10]) -> u8 {
    !(packet[..9].iter().sum::<u8>() + 5) & 0xF
}

impl Drive {
    pub fn new(disc: Box<dyn Disc>) -> Drive {
        let mut drive = Drive {
            disc,
            at: 0,
            turns: false,
            status: status::IDLE,
            command: [0; 10],
            reply: [0; 10],
            sent: 0,
            told: 9,
            strobe: true,
            register: 0,
            control: [0; 3],
            flags: 0xFF,
            send_from: 0,
            send: 0,
            write_at: SECTOR_BYTES as u16,
            sector_at: 0,
            header: [0; 4],
            stats: [0; 4],
            buffer: Box::new([0; 0x1_0000]),
            music: VecDeque::new(),
            was: [0; 2],
            now: [0; 2],
            way: 0,
        };
        drive.reply[9] = sum(&drive.reply);
        drive
    }

    pub fn reset(&mut self) {
        let disc = std::mem::replace(&mut self.disc, Box::new(NoDisc));
        *self = Drive::new(disc);
    }

    pub fn eject(self) -> Box<dyn Disc> {
        self.disc
    }

    fn on_data(&self) -> bool {
        let track = self.disc.track_at(self.at);
        track.is_some_and(|t| t.kind != TrackKind::Audio)
    }

    pub fn reads_data(&self) -> bool {
        self.turns && self.on_data()
    }

    /// How long until the next sector, of a drive that reads data so many
    /// times as fast as it plays music.
    pub fn period(&self, speed: u64) -> u64 {
        match (self.turns, self.on_data()) {
            (false, _) => IDLE,
            (true, true) => SECTOR / speed,
            (true, false) => SECTOR,
        }
    }

    /// A sector goes by: whether the decoder has an interrupt for it.
    pub fn sector(&mut self) -> bool {
        if !self.turns {
            return false;
        }
        let mut sector = [0; SECTOR_BYTES];
        // What can't be read is zeros.
        let read = self.disc.read_sector(self.at, &mut sector).is_ok();
        let data = self.on_data();
        if self.control[1] & DECODES != 0 {
            let (m, s, f) = msf(self.at);
            self.header = [bcd(m), bcd(s), bcd(f), 1];
            if data {
                self.decode(user_data(&sector).filter(|_| read));
            }
        }
        if !data && self.at < self.disc.lead_out() {
            let samples = sector.as_chunks::<4>().0.iter();
            self.music.extend(samples.map(|b| {
                [
                    i16::from_le_bytes([b[0], b[1]]),
                    i16::from_le_bytes([b[2], b[3]]),
                ]
            }));
        }
        self.at += 1;
        data && self.control[1] & DECODES != 0
            && self.control[0] & ASKS_WHEN_DECODED != 0
            && self.flags & DECODED == 0
    }

    fn decode(&mut self, data: Option<&[u8]>) {
        self.sector_at = self.write_at;
        self.write_at = self.write_at.wrapping_add(SECTOR_BYTES as u16);
        for i in 0..2048 {
            let byte = data.map_or(0, |d| d[i]);
            self.buffer[usize::from(self.sector_at.wrapping_add(4 + i as u16))] = byte;
        }
        for (i, byte) in self.header.into_iter().enumerate() {
            self.buffer[usize::from(self.sector_at.wrapping_add(i as u16))] = byte;
        }
        let form = if self.control[1] & AUTO_FORM != 0 {
            8
        } else {
            0xC
        };
        self.stats = [CHECKS_OUT, 0, self.control[2] & form, 0];
        self.flags &= !DECODED;
    }

    // ----- the decoder's registers ------------------------------------------

    pub fn choose(&mut self, register: u8) {
        self.register = register & 0xF;
    }

    /// The next one's turn: but for the first, which stays.
    fn next_register(&mut self) -> u8 {
        let register = self.register;
        if register != 0 {
            self.register = (register + 1) & 0xF;
        }
        register
    }

    pub fn read(&mut self) -> u8 {
        let register = self.next_register();
        let i = usize::from(register & 3);
        match register {
            0 => 0,
            1 => self.flags,
            2 | 3 => self.send.to_le_bytes()[i - 2],
            4..=7 if self.control[2] & HIDES_HEADER != 0 => 0,
            4..=7 => self.header[i],
            8 | 9 => self.sector_at.to_le_bytes()[i],
            0xA | 0xB => self.write_at.to_le_bytes()[i - 2],
            _ => {
                if register == 0xF {
                    self.flags |= DECODED;
                }
                self.stats[i]
            }
        }
    }

    pub fn write(&mut self, value: u8) {
        let register = self.next_register();
        let half = |word: &mut u16, high: u8| {
            let mut bytes = word.to_le_bytes();
            bytes[usize::from(high & 1)] = value;
            *word = u16::from_le_bytes(bytes);
        };
        match register {
            1 => self.control[0] = value,
            2 | 3 => half(&mut self.send, register),
            4 | 5 => half(&mut self.send_from, register),
            6 if self.control[0] & SENDS != 0 => self.flags &= !SENDING,
            7 => self.flags |= SENT,
            8 | 9 => half(&mut self.write_at, register),
            0xA | 0xB => self.control[usize::from(register - 9)] = value,
            0xC | 0xD => half(&mut self.sector_at, register),
            _ => {}
        }
    }

    /// The words of what it was told to send, at most `most` of them.
    pub fn take(&mut self, most: usize) -> Vec<u16> {
        let bytes = self.send.wrapping_add(1);
        let words = most.min(usize::from(bytes) / 2);
        let byte = |at: u16| self.buffer[usize::from(self.send_from.wrapping_add(at))];
        let words = (0..words as u16).map(|i| u16::from_be_bytes([byte(i * 2), byte(i * 2 + 1)]));
        let words = words.collect();
        self.send_from = self.send_from.wrapping_add(bytes);
        self.send = 0;
        self.flags = self.flags & !SENT | SENDING;
        words
    }

    // ----- commands ---------------------------------------------------------

    /// A command begins anew, and a reply.
    pub fn start_talk(&mut self) {
        (self.sent, self.told, self.strobe) = (0, 9, true);
    }

    pub fn hear(&mut self, nybble: u8) {
        self.command[usize::from(self.sent)] = nybble & 0xF;
    }

    pub fn tell(&self) -> u8 {
        self.reply[usize::from(self.told)] | u8::from(self.strobe) << 4
    }

    pub fn clock(&mut self, lines: u8) {
        match lines {
            1 => {
                self.sent = (self.sent + 1) % 10;
                if self.sent == 0 {
                    self.obey();
                }
            }
            2 => {
                self.strobe = false;
                self.told = (self.told + 1) % 10;
            }
            3 => self.strobe = true,
            _ => {}
        }
    }

    pub fn stop(&mut self) {
        self.turns = false;
        self.music.clear();
        self.status = status::IDLE;
    }

    fn play_from(&mut self, sector: u32) {
        self.at = sector;
        self.turns = true;
        self.music.clear();
        self.status = status::PLAYS;
    }

    fn track_start(&self, number: u8) -> Option<(u32, bool)> {
        let track = self.disc.tracks().iter().find(|t| t.number == number)?;
        Some((track.start, track.kind != TrackKind::Audio))
    }

    /// The index on the disc here. SNK's have many on the first track, which
    /// images don't keep and the BIOSes look for: one each four seconds, if a
    /// minute is taken to have a hundred.
    fn index(&self, number: u8, start: u32) -> u8 {
        if number != 1 {
            return u8::from(self.at >= start);
        }
        let (m, s, _) = msf(self.at);
        let marks = (u32::from(m) * 100 + u32::from(s)).saturating_sub(2) / 4 + 1;
        marks.min(99) as u8
    }

    fn obey(&mut self) {
        let command = self.command;
        let pair = |at: usize| command[at] * 10 + command[at + 1];
        let track = self.disc.track_at(self.at);
        let (number, start) = track.map_or((0, 0), |t| (t.number, t.start));
        let data = if self.on_data() { 4 } else { 0 };
        // Three pairs of digits, as most replies have.
        let digits = |reply: &mut [u8; 10], pairs: [u8; 3]| {
            for (i, pair) in pairs.into_iter().enumerate() {
                reply[2 + i * 2] = pair / 10;
                reply[3 + i * 2] = pair % 10;
            }
        };
        let time = |sector: u32| {
            let (m, s, f) = msf(sector);
            [m, s, f]
        };
        let mut reply = [0; 10];
        if command[9] == sum(&command) {
            match (command[0], command[1]) {
                // These leave the last reply but for what it's doing.
                (0 | 5 | 6 | 7, 0) => {
                    reply = self.reply;
                    match command[0] {
                        6 => {
                            self.turns = false;
                            self.status = status::PAUSED;
                        }
                        7 => {
                            self.turns = true;
                            self.status = status::PLAYS;
                        }
                        _ => {}
                    }
                }
                (1, 0) => self.stop(),
                (2, 0) => {
                    if self.status == status::IDLE {
                        self.status = status::STOPPED;
                    }
                    let about = command[3];
                    let tracks = self.disc.tracks();
                    reply[1] = about;
                    match about {
                        0 => digits(&mut reply, time(self.at)),
                        1 => {
                            // From the track's start, and to it in the gap
                            // before.
                            let (m, s, f) = msf(self.at.abs_diff(start));
                            // That adds the disc's first two seconds.
                            let s = u32::from(m) * 60 + u32::from(s) - 2;
                            digits(&mut reply, [(s / 60) as u8, (s % 60) as u8, f]);
                        }
                        2 => digits(&mut reply, [number, self.index(number, start), 0]),
                        3 => digits(&mut reply, time(self.disc.lead_out())),
                        4 => {
                            let ends = [tracks.first(), tracks.last()];
                            let ends = ends.map(|t| t.map_or(0, |t| t.number));
                            digits(&mut reply, [ends[0], ends[1], 0]);
                        }
                        5 => {
                            let (start, data) = self.track_start(pair(4)).unwrap_or((0, false));
                            digits(&mut reply, time(start));
                            reply[6] |= u8::from(data) << 3;
                            reply[8] = command[5];
                        }
                        6 if self.at >= self.disc.lead_out() => self.status = status::ENDED,
                        // What kind of disc it is: one that the CDZ takes.
                        7 => reply[3] = 2,
                        _ => {}
                    }
                    if matches!(about, 0..=2 | 6) {
                        reply[8] = data;
                    }
                }
                (3 | 0xB, 0) => {
                    let to = match command[0] {
                        3 => sector_at(pair(2).into(), pair(4).into(), pair(6).into()),
                        _ => self.track_start(pair(2)).map(|t| t.0),
                    };
                    self.play_from(to.unwrap_or(0));
                    let number = self.disc.track_at(self.at).map_or(0, |t| t.number);
                    digits(&mut reply, [number, 0, 0]);
                    reply[1] = 2;
                }
                (4, 0) => {
                    self.turns = false;
                    self.status = status::PAUSED;
                }
                (8, 0) => {
                    let last = self.disc.lead_out().saturating_sub(1);
                    self.play_from((self.at + SCAN).min(last));
                }
                (9, 0) => self.play_from(self.at.saturating_sub(SCAN)),
                _ => {}
            }
        }
        reply[0] = match command[0] {
            4 => status::SEEKS,
            8 | 9 => status::SCANS,
            _ => self.status,
        };
        reply[9] = sum(&reply);
        self.reply = reply;
    }

    // ----- the music --------------------------------------------------------

    /// The next sample, at the sound chip's pace.
    pub fn sound(&mut self) -> [f32; 2] {
        if !self.turns {
            (self.was, self.now) = ([0; 2], [0; 2]);
            return [0.0; 2];
        }
        // With none left it waits a moment for the next sector's.
        if self.way + STEP < STEPS {
            self.way += STEP;
        } else if let Some(next) = self.music.pop_front() {
            self.way = self.way + STEP - STEPS;
            self.was = std::mem::replace(&mut self.now, next);
        }
        let way = self.way as f32 / STEPS as f32;
        std::array::from_fn(|i| {
            let (a, b) = (f32::from(self.was[i]), f32::from(self.now[i]));
            (a + (b - a) * way) / 32768.0
        })
    }

    /// The sample of a side that plays now, as the console's menu reads it.
    pub fn level(&self, side: usize) -> u16 {
        (self.now[side] as u16).reverse_bits()
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u32(self.at);
        w.bool(self.turns);
        w.u8(self.status);
        w.bytes(&self.command);
        w.bytes(&self.reply);
        w.bytes(&[self.sent, self.told, u8::from(self.strobe), self.register]);
        w.bytes(&self.control);
        w.u8(self.flags);
        for word in [self.send_from, self.send, self.write_at, self.sector_at] {
            w.u16(word);
        }
        w.bytes(&self.header);
        w.bytes(&self.stats);
        w.bytes(&self.buffer[..]);
        w.u32(self.way);
        let samples = [&self.was, &self.now].into_iter().chain(&self.music);
        w.u32(self.music.len() as u32);
        samples.flatten().for_each(|v| w.u16(*v as u16));
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.at = r.u32()?;
        self.turns = r.bool()?;
        self.status = r.u8()? & 0xF;
        r.bytes_into(&mut self.command)?;
        r.bytes_into(&mut self.reply)?;
        self.sent = r.u8()? % 10;
        self.told = r.u8()? % 10;
        self.strobe = r.bool()?;
        self.register = r.u8()? & 0xF;
        r.bytes_into(&mut self.control)?;
        self.flags = r.u8()?;
        self.send_from = r.u16()?;
        self.send = r.u16()?;
        self.write_at = r.u16()?;
        self.sector_at = r.u16()?;
        r.bytes_into(&mut self.header)?;
        r.bytes_into(&mut self.stats)?;
        r.bytes_into(&mut self.buffer[..])?;
        self.way = r.u32()? % STEPS;
        let samples = r.u32()?;
        let mut sample = || Ok::<_, StateError>([r.u16()? as i16, r.u16()? as i16]);
        self.was = sample()?;
        self.now = sample()?;
        self.music.clear();
        for _ in 0..samples {
            self.music.push_back(sample()?);
        }
        Ok(())
    }
}

/// What's in the drive for the moment its disc is moved.
struct NoDisc;

impl Disc for NoDisc {
    fn tracks(&self) -> &[tessera_core::disc::Track] {
        &[]
    }

    fn read_sector(
        &mut self,
        _sector: u32,
        _out: &mut [u8; SECTOR_BYTES],
    ) -> Result<(), tessera_core::disc::DiscError> {
        Ok(())
    }
}
