//! What some cartridges carry besides the game and its save: a clock, a
//! light sensor, a gyroscope, a rumble motor, a tilt sensor.
//!
//! All but the tilt sensor sit on four pins the cartridge shows at
//! `0x080000C4`: the game sets which it drives (`C6`), drives them (`C4`),
//! and asks for them to be readable (`C8`), and each part watches the pins
//! for its own signals. The tilt sensor answers where a save chip would,
//! at `0x0E008000`.
//!
//! A cartridge doesn't say what it has, so the games that have something
//! are known by their codes ([`detect`]); the clock's library also leaves
//! its name in the game, as the save libraries do.
//!
//! The protocols follow mGBA's `src/gba/cart/gpio.c`, © 2013-2021 Jeffrey
//! Pfau, MPL-2.0: <https://github.com/mgba-emu/mgba>.

use chrono::{Datelike, Timelike};
use tessera_core::{StateError, StateReader, StateWriter};

pub const CLOCK: u8 = 1;
pub const LIGHT: u8 = 2;
pub const RUMBLE: u8 = 4;
pub const GYRO: u8 = 8;
pub const TILT: u8 = 16;

/// The pins: what each part calls them differs.
const P0: u8 = 1;
const P1: u8 = 2;
const P2: u8 = 4;
const P3: u8 = 8;

/// Where the port shows in the cartridge.
pub const PORT: std::ops::Range<usize> = 0xC4..0xCA;

/// A stick held all the way over tilts the sensor this far from level,
/// and turns the gyroscope this fast.
const TILT_RANGE: f32 = 234.0;
const GYRO_RANGE: f32 = 768.0;
const TILT_LEVEL: i32 = 0x3A0;
const GYRO_STILL: i32 = 0x700;

/// How dark the light sensor reads at each step of sunlight above none:
/// Boktai's gauge fills a bar at each.
const SUN: [u8; 10] = [5, 11, 18, 27, 42, 62, 84, 109, 139, 183];
pub const SUN_STEPS: u8 = SUN.len() as u8;

/// What the games known to have something have, by the first three
/// letters of their codes (the fourth is where they were sold).
const GAMES: [(&[u8; 3], u8); 16] = [
    (b"U3I", CLOCK | LIGHT), // Boktai: The Sun Is in Your Hand
    (b"U32", CLOCK | LIGHT), // Boktai 2: Solar Boy Django
    (b"U33", CLOCK | LIGHT), // Shin Bokura no Taiyou: Gyakushuu no Sabata
    (b"V49", RUMBLE),        // Drill Dozer
    (b"2GB", RUMBLE),        // Goodboy Galaxy
    (b"RZW", RUMBLE | GYRO), // WarioWare: Twisted!
    (b"KHP", TILT),          // Koro Koro Puzzle: Happy Panechu!
    (b"KYG", TILT),          // Yoshi Topsy-Turvy
    (b"BLJ", CLOCK),         // Legendz: Yomigaeru Shiren no Shima
    (b"BLV", CLOCK),         // Legendz: Sign of Nekuromu
    (b"BR4", CLOCK),         // Rockman EXE 4.5: Real Operation
    (b"BKA", CLOCK),         // Sennen Kazoku
    (b"AXV", CLOCK),         // Pokémon Ruby
    (b"AXP", CLOCK),         // Pokémon Sapphire
    (b"BPE", CLOCK),         // Pokémon Emerald
    (b"BPR", 0),             // FireRed has the library and no clock
];

/// What a cartridge has, from its code, or from the clock library's name
/// in a game not listed (a translation, or homebrew).
pub fn detect(rom: &[u8]) -> u8 {
    let code = rom.get(0xAC..0xAF).unwrap_or(&[]);
    if let Some((_, has)) = GAMES.iter().find(|(c, _)| c.as_slice() == code) {
        return *has;
    }
    if code == b"BPG" {
        return 0; // LeafGreen, as FireRed
    }
    let named = (0..rom.len()).step_by(4).any(|at| rom[at] == b'S' && rom[at..].starts_with(b"SIIRTC_V"));
    if named { CLOCK } else { 0 }
}

/// The clock: a Seiko S-3511, spoken to a bit at a time. `P0` is its
/// clock line, `P1` its data, `P2` selects it.
#[derive(Default)]
struct Clock {
    /// A command has been sent, and which, and whether it reads.
    active: bool,
    command: u8,
    /// Bytes of the command still to pass, bits of this one passed.
    remaining: u8,
    read: u8,
    bits: u8,
    /// The clock line and the bit sent, as last left.
    high: bool,
    out: bool,
    control: u8,
    /// Year, month, day, weekday, hour, minute, second, as the chip
    /// counts them: two decimal digits to a byte.
    time: [u8; 7],
}

const RESET: u8 = 0;
const DATE_TIME: u8 = 2;
const CONTROL: u8 = 4;
const TIME: u8 = 6;
/// How many bytes follow each command.
const LENGTHS: [u8; 8] = [0, 0, 7, 0, 1, 0, 3, 0];
/// The control register's bit for a 24-hour clock.
const HOURS_24: u8 = 0x40;

pub struct Hardware {
    pub has: u8,
    /// The port: whether it reads, what the game last drove, the pins as
    /// they are, and which of them the game drives.
    readable: bool,
    latch: u8,
    pins: u8,
    direction: u8,
    clock: Clock,
    /// The light sensor counts pulses until it has as many as it is dark.
    light_count: u16,
    light_edge: bool,
    light: u8,
    /// The gyroscope's reading, sent from the top bit down.
    gyro: u16,
    gyro_edge: bool,
    tilt: (u16, u16),
    tilt_armed: bool,

    /// The player's side: sunlight from 0 to [`SUN_STEPS`], how far the
    /// handheld is tilted and turned, each in `[-1.0, 1.0]`, and a time
    /// to tell in place of the real one (seconds, local).
    pub sun: u8,
    pub lean: (f32, f32),
    pub time: Option<i64>,
    /// The motor: on, since when, and for how long this frame.
    motor: bool,
    motor_since: u64,
    motor_time: u64,
}

fn decimal(v: u32) -> u8 {
    (((v / 10 % 10) << 4) | (v % 10)) as u8
}

impl Hardware {
    pub fn new(has: u8) -> Self {
        Self {
            has,
            readable: false,
            latch: 0,
            pins: 0,
            direction: 0,
            clock: Clock { high: true, out: true, control: HOURS_24, ..Clock::default() },
            light_count: 0,
            light_edge: false,
            light: 0xFF,
            gyro: 0,
            gyro_edge: false,
            tilt: (0xFFF, 0xFFF),
            tilt_armed: false,
            sun: 0,
            lean: (0.0, 0.0),
            time: None,
            motor: false,
            motor_since: 0,
            motor_time: 0,
        }
    }

    /// Whether the cartridge has the port at all.
    pub fn port(&self) -> bool {
        self.has & !TILT != 0
    }

    pub fn tilts(&self) -> bool {
        self.has & TILT != 0
    }

    /// Whether the cartridge feels how the handheld is tilted or turned.
    pub fn leans(&self) -> bool {
        self.has & (TILT | GYRO) != 0
    }

    /// A write to one of the port's three registers, `reg` its address in
    /// the cartridge. `now` is the machine's time, for the motor.
    pub fn write(&mut self, reg: usize, value: u16, now: u64) {
        match reg {
            0xC4 | 0xC6 => {
                if reg == 0xC4 {
                    self.latch = value as u8 & 0xF;
                } else {
                    self.direction = value as u8 & 0xF;
                }
                self.pins = self.pins & !self.direction | self.latch & self.direction;
                self.watch(now);
            }
            0xC8 => self.readable = value & 1 != 0,
            _ => {}
        }
    }

    /// The port as the cartridge shows it: put where the game reads it.
    pub fn show(&self, rom: &mut [u8]) {
        if !self.port() || rom.len() < PORT.end {
            return;
        }
        let shown = if self.readable { [self.pins, 0, self.direction, 0, 1, 0] } else { [0; 6] };
        rom[PORT].copy_from_slice(&shown);
    }

    /// Each part looks at the pins.
    fn watch(&mut self, now: u64) {
        if self.has & CLOCK != 0 {
            self.clock_pins();
        }
        if self.has & GYRO != 0 {
            self.gyro_pins();
        }
        if self.has & RUMBLE != 0 {
            let on = self.pins & P3 != 0;
            if self.motor {
                self.motor_time += now.saturating_sub(self.motor_since);
            }
            self.motor_since = now;
            self.motor = on;
        }
        if self.has & LIGHT != 0 {
            self.light_pins();
        }
    }

    /// A part drives the pins the game doesn't.
    fn drive(&mut self, pins: u8) {
        self.pins = self.pins & self.direction | pins & !self.direction & 0xF;
    }

    /// How much of a frame of `length` the motor ran, up to `now`.
    pub fn rumble(&mut self, now: u64, length: u64) -> f32 {
        if self.motor {
            self.motor_time += now.saturating_sub(self.motor_since);
        }
        self.motor_since = now;
        let time = std::mem::take(&mut self.motor_time);
        (time as f32 / length as f32).min(1.0)
    }

    // ---- The clock ----

    fn clock_pins(&mut self) {
        self.drive(self.pins & P1);
        let (sck, sio) = (self.pins & P0 != 0, self.pins & P1 != 0);
        let c = &mut self.clock;
        if self.pins & P2 == 0 {
            // Not selected: whatever was going on is over.
            *c = Clock { high: true, out: true, control: c.control, time: c.time, ..Clock::default() };
            self.drive(P1);
            return;
        }
        let rising = sck && !c.high;
        let falling = !sck && c.high;
        let mut out = true;
        if !c.active || c.command & 0x80 == 0 {
            // The game sends: the bit is whatever the line holds while
            // the clock is low, if it still holds it as the clock rises.
            if !sck {
                c.bits = c.bits & !(1 << c.read) | (sio as u8) << c.read;
            }
            if rising {
                if !sio {
                    c.bits &= !(1 << c.read);
                }
                c.read += 1;
                if c.read == 8 {
                    let byte = std::mem::take(&mut c.bits);
                    c.read = 0;
                    if c.active {
                        self.clock_byte(byte);
                    } else {
                        self.clock_command(byte);
                    }
                }
            }
        } else {
            // The chip sends, a bit as the clock falls.
            if falling {
                let byte = match c.command >> 4 & 7 {
                    CONTROL => c.control,
                    DATE_TIME | TIME => c.time[7 - c.remaining as usize],
                    _ => 0xFF,
                };
                c.out = byte >> c.read & 1 != 0;
                c.read += 1;
                if c.read == 8 {
                    c.read = 0;
                    c.remaining -= 1;
                    if c.remaining == 0 {
                        c.remaining = LENGTHS[(c.command >> 4 & 7) as usize];
                    }
                }
            }
            out = c.out;
        }
        self.clock.high = sck;
        self.drive((out as u8) << 1);
    }

    /// A command: `0110` in its low bits, then which, then whether it
    /// reads.
    fn clock_command(&mut self, byte: u8) {
        if byte & 0xF != 6 {
            return;
        }
        let which = byte >> 4 & 7;
        self.clock.command = byte;
        self.clock.remaining = LENGTHS[which as usize];
        // A command with nothing to pass is over as it's sent: one that
        // reads has nothing to send.
        self.clock.active = self.clock.remaining != 0 || byte & 0x80 == 0;
        match which {
            RESET => self.clock.control = 0,
            DATE_TIME | TIME => self.tell_time(),
            _ => {}
        }
    }

    /// A byte the game sent after a command. The time can't be set: it's
    /// this computer's.
    fn clock_byte(&mut self, byte: u8) {
        let c = &mut self.clock;
        if c.command >> 4 & 7 == CONTROL {
            c.control = byte;
        }
        c.remaining = c.remaining.saturating_sub(1);
        if c.remaining == 0 {
            c.remaining = LENGTHS[(c.command >> 4 & 7) as usize];
        }
    }

    fn tell_time(&mut self) {
        let now = match self.time {
            Some(seconds) => chrono::DateTime::from_timestamp(seconds, 0).unwrap_or_default().naive_utc(),
            None => chrono::Local::now().naive_local(),
        };
        let hour = if self.clock.control & HOURS_24 != 0 { now.hour() } else { now.hour() % 12 };
        self.clock.time = [
            decimal(now.year().rem_euclid(100) as u32),
            decimal(now.month()),
            decimal(now.day()),
            decimal(now.weekday().num_days_from_sunday()),
            decimal(hour),
            decimal(now.minute()),
            decimal(now.second()),
        ];
    }

    // ---- The gyroscope ----

    /// `P0` takes a reading, `P1` clocks it out on `P2`, top bit first.
    fn gyro_pins(&mut self) {
        let mut send = self.gyro_edge && self.pins & P1 == 0;
        if self.pins & P0 != 0 {
            // Turning right reads lower.
            let turn = (self.lean.0.clamp(-1.0, 1.0) * GYRO_RANGE) as i32;
            self.gyro = (GYRO_STILL - turn) as u16;
            send = true;
        }
        if send {
            let bit = (self.gyro >> 15) as u8;
            self.gyro <<= 1;
            self.drive(bit << 2);
        }
        self.gyro_edge = self.pins & P1 != 0;
    }

    // ---- The light sensor ----

    /// `P1` starts a reading over, `P0` is pulsed, and `P3` goes high
    /// once it has been pulsed as many times as it is dark. `P2` selects
    /// the clock instead.
    fn light_pins(&mut self) {
        if self.pins & P2 != 0 {
            return;
        }
        if self.pins & P1 != 0 {
            self.light_count = 0;
            self.light_edge = true;
            let lit = match self.sun.min(SUN_STEPS) {
                0 => 0,
                step => 0x16 + SUN[step as usize - 1],
            };
            self.light = 0xFF - lit;
        }
        if self.pins & P0 != 0 && self.light_edge {
            self.light_count += 1;
        }
        self.light_edge = self.pins & P0 == 0;
        let done = self.light_count >= self.light as u16;
        self.drive((done as u8) << 3 | self.pins & 7);
    }

    // ---- The tilt sensor ----

    /// A read where the save chip would be: the reading, twelve bits a
    /// way, with a bit to say it's ready.
    pub fn tilt_read(&self, addr: u32) -> u8 {
        let (x, y) = self.tilt;
        match addr & 0xFF00 {
            0x8200 => x as u8,
            0x8300 => (x >> 8) as u8 & 0xF | 0x80,
            0x8400 => y as u8,
            0x8500 => (y >> 8) as u8 & 0xF,
            _ => 0xFF,
        }
    }

    /// Two writes, one after the other, take a reading.
    pub fn tilt_write(&mut self, addr: u32, value: u8) {
        match (addr & 0xFF00, value) {
            (0x8000, 0x55) => self.tilt_armed = true,
            (0x8100, 0xAA) if self.tilt_armed => {
                self.tilt_armed = false;
                let reading = |lean: f32| (TILT_LEVEL - (lean.clamp(-1.0, 1.0) * TILT_RANGE) as i32) as u16;
                // The sensor counts up as the top of the handheld comes
                // toward the player; a stick counts down as it's pushed up.
                self.tilt = (reading(self.lean.0), reading(-self.lean.1));
            }
            _ => {}
        }
    }

    // ---- Save states ----

    pub fn save(&self, w: &mut StateWriter) {
        w.u8(self.has);
        w.bool(self.readable);
        for v in [self.latch, self.pins, self.direction] {
            w.u8(v);
        }
        let c = &self.clock;
        for v in [c.active, c.high, c.out] {
            w.bool(v);
        }
        for v in [c.command, c.remaining, c.read, c.bits, c.control] {
            w.u8(v);
        }
        w.bytes(&c.time);
        w.u16(self.light_count);
        w.bool(self.light_edge);
        w.u8(self.light);
        w.u16(self.gyro);
        w.bool(self.gyro_edge);
        w.u16(self.tilt.0);
        w.u16(self.tilt.1);
        w.bool(self.tilt_armed);
    }

    /// `now` is the machine's time in the state.
    pub fn load(&mut self, r: &mut StateReader, now: u64) -> Result<(), StateError> {
        // What the cartridge has is the cartridge's to say, not the state's.
        r.u8()?;
        self.readable = r.bool()?;
        self.latch = r.u8()? & 0xF;
        self.pins = r.u8()? & 0xF;
        self.direction = r.u8()? & 0xF;
        let c = &mut self.clock;
        c.active = r.bool()?;
        c.high = r.bool()?;
        c.out = r.bool()?;
        c.command = r.u8()?;
        c.remaining = r.u8()?.min(7);
        c.read = r.u8()? & 7;
        c.bits = r.u8()?;
        c.control = r.u8()?;
        r.bytes_into(&mut c.time)?;
        if c.active && c.command & 0x80 != 0 && c.remaining == 0 {
            c.active = false;
        }
        self.light_count = r.u16()?;
        self.light_edge = r.bool()?;
        self.light = r.u8()?;
        self.gyro = r.u16()?;
        self.gyro_edge = r.bool()?;
        self.tilt = (r.u16()?, r.u16()?);
        self.tilt_armed = r.bool()?;
        // The motor is as the pins say, from here on.
        self.motor = self.has & RUMBLE != 0 && self.pins & P3 != 0;
        self.motor_time = 0;
        self.motor_since = now;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The port, driven as a game's library drives it.
    struct Pins(Hardware);

    impl Pins {
        fn set(&mut self, pins: u8) {
            self.0.write(0xC4, pins as u16, 0);
        }

        fn drives(&mut self, pins: u8) {
            self.0.write(0xC6, pins as u16, 0);
        }

        fn get(&self) -> u8 {
            let mut rom = [0xEE; 0x100];
            self.0.show(&mut rom);
            rom[0xC4]
        }

        // The clock, as Nintendo's library speaks to it.
        fn clock_start(&mut self) {
            self.0.write(0xC8, 1, 0);
            self.drives(P0 | P1 | P2);
            self.set(P0);
            self.set(P0 | P2);
        }

        fn clock_send(&mut self, byte: u8) {
            for bit in 0..8 {
                let data = (byte >> bit & 1) << 1;
                self.set(P2 | data);
                self.set(P2 | data);
                self.set(P2 | data | P0);
            }
        }

        fn clock_receive(&mut self) -> u8 {
            self.drives(P0 | P2);
            (0..8).fold(0, |byte, bit| {
                self.set(P2);
                self.set(P2 | P0);
                byte | (self.get() >> 1 & 1) << bit
            })
        }

        fn clock_end(&mut self) {
            self.set(P0);
            self.drives(P0 | P1 | P2);
        }
    }

    #[test]
    fn the_port_reads_only_when_asked_and_only_what_is_there() {
        let mut p = Pins(Hardware::new(RUMBLE));
        p.drives(0xF);
        p.set(0b1010);
        assert_eq!(p.get(), 0, "not readable yet");
        p.0.write(0xC8, 1, 0);
        let mut rom = [0xEE; 0x100];
        p.0.show(&mut rom);
        assert_eq!(rom[0xC4..0xCA], [0b1010, 0, 0xF, 0, 1, 0]);
        assert_eq!(rom[0xC3], 0xEE);
        // A cartridge with nothing leaves the game alone.
        let mut plain = [0xEE; 0x100];
        Hardware::new(0).show(&mut plain);
        Hardware::new(TILT).show(&mut plain);
        assert_eq!(plain, [0xEE; 0x100]);
    }

    #[test]
    fn the_clock_tells_the_time_in_decimal() {
        let mut p = Pins(Hardware::new(CLOCK));
        // Saturday the 26th of December 2026, 21:07:45.
        p.0.time = Some(1_798_319_265);
        p.clock_start();
        p.clock_send(0x06 | (DATE_TIME << 4) | 0x80);
        let all: Vec<u8> = (0..7).map(|_| p.clock_receive()).collect();
        p.clock_end();
        assert_eq!(all, [0x26, 0x12, 0x26, 0x06, 0x21, 0x07, 0x45]);

        p.clock_start();
        p.clock_send(0x06 | (TIME << 4) | 0x80);
        let time: Vec<u8> = (0..3).map(|_| p.clock_receive()).collect();
        p.clock_end();
        assert_eq!(time, [0x21, 0x07, 0x45]);
    }

    #[test]
    fn the_clock_keeps_its_control_register_and_counts_twelve_hours_without_the_bit() {
        let mut p = Pins(Hardware::new(CLOCK));
        p.0.time = Some(1_798_319_265);
        let control = |p: &mut Pins| {
            p.clock_start();
            p.clock_send(0x06 | (CONTROL << 4) | 0x80);
            let v = p.clock_receive();
            p.clock_end();
            v
        };
        assert_eq!(control(&mut p), HOURS_24, "a new chip counts 24 hours");
        p.clock_start();
        p.clock_send(0x06 | (CONTROL << 4));
        p.clock_send(0x08);
        p.clock_end();
        assert_eq!(control(&mut p), 0x08);
        p.clock_start();
        p.clock_send(0x06 | (TIME << 4) | 0x80);
        assert_eq!(p.clock_receive(), 0x09, "21 hours is 9 in the afternoon");
        p.clock_end();
        // A reset clears it, and something that isn't a command is ignored.
        p.clock_start();
        p.clock_send(0x06 | (CONTROL << 4));
        p.clock_send(HOURS_24);
        p.clock_end();
        p.clock_start();
        p.clock_send(0x05 | (RESET << 4));
        p.clock_end();
        assert_eq!(control(&mut p), HOURS_24);
        p.clock_start();
        p.clock_send(0x06 | (RESET << 4));
        p.clock_end();
        assert_eq!(control(&mut p), 0);
    }

    #[test]
    fn the_clock_outlasts_a_save_state_mid_transfer() {
        let mut p = Pins(Hardware::new(CLOCK));
        p.0.time = Some(1_798_319_265);
        p.clock_start();
        p.clock_send(0x06 | (DATE_TIME << 4) | 0x80);
        let first = [p.clock_receive(), p.clock_receive()];
        let mut w = StateWriter::new();
        p.0.save(&mut w);
        let state = w.into_bytes();
        let mut q = Pins(Hardware::new(CLOCK));
        q.0.load(&mut StateReader::new(&state), 0).unwrap();
        assert_eq!(first, [0x26, 0x12]);
        assert_eq!([q.clock_receive(), q.clock_receive()], [0x26, 0x06]);
    }

    #[test]
    fn the_light_sensor_takes_fewer_pulses_the_brighter_it_is() {
        let pulses = |sun: u8| {
            let mut p = Pins(Hardware::new(CLOCK | LIGHT));
            p.0.sun = sun;
            p.0.write(0xC8, 1, 0);
            p.drives(P0 | P1 | P2);
            p.set(P1);
            p.set(0);
            (0..300)
                .find(|_| {
                    p.set(P0);
                    p.set(0);
                    p.get() & P3 != 0
                })
                .map(|n| n + 1)
        };
        assert_eq!(pulses(0), Some(0xFF));
        assert_eq!(pulses(1), Some(0xFF - 0x16 - 5));
        assert_eq!(pulses(SUN_STEPS), Some(0xFF - 0x16 - 183));
        assert_eq!(pulses(200), pulses(SUN_STEPS));
    }

    #[test]
    fn the_gyroscope_sends_its_reading_top_bit_first() {
        let reading = |turn: f32| {
            let mut p = Pins(Hardware::new(RUMBLE | GYRO));
            p.0.lean = (turn, 0.0);
            p.0.write(0xC8, 1, 0);
            p.drives(P0 | P1 | P3);
            p.set(P0 | P1);
            p.set(P1);
            // The reading is sixteen bits, the top four nothing.
            (0..16).fold(0u16, |v, _| {
                let bit = (p.get() >> 2 & 1) as u16;
                p.set(0);
                p.set(P1);
                v << 1 | bit
            })
        };
        assert_eq!(reading(0.0), 0x700);
        assert_eq!(reading(1.0), 0x700 - 768);
        assert_eq!(reading(-5.0), 0x700 + 768);
    }

    #[test]
    fn the_motor_runs_for_as_long_as_its_pin_is_high() {
        let mut h = Hardware::new(RUMBLE);
        h.write(0xC6, 0xF, 0);
        h.write(0xC4, 8, 1_000);
        h.write(0xC4, 0, 3_000);
        assert_eq!(h.rumble(10_000, 10_000), 0.2);
        assert_eq!(h.rumble(20_000, 10_000), 0.0);
        // Left on, it runs the whole frame, and the next.
        h.write(0xC4, 8, 25_000);
        assert_eq!(h.rumble(30_000, 10_000), 0.5);
        assert_eq!(h.rumble(40_000, 10_000), 1.0);
    }

    #[test]
    fn the_tilt_sensor_reads_once_asked_twice() {
        let mut h = Hardware::new(TILT);
        let read = |h: &Hardware| {
            let x = h.tilt_read(0x0E00_8200) as u16 | (h.tilt_read(0x0E00_8300) as u16 & 0xF) << 8;
            let y = h.tilt_read(0x0E00_8400) as u16 | (h.tilt_read(0x0E00_8500) as u16) << 8;
            (x, y)
        };
        assert_eq!(read(&h), (0xFFF, 0xFFF));
        assert_eq!(h.tilt_read(0x0E00_8300) & 0x80, 0x80, "always ready");
        h.lean = (1.0, 0.0);
        h.tilt_write(0x0E00_8100, 0xAA);
        assert_eq!(read(&h), (0xFFF, 0xFFF), "not asked for");
        h.tilt_write(0x0E00_8000, 0x55);
        h.tilt_write(0x0E00_8100, 0xAA);
        assert_eq!(read(&h), (0x3A0 - 234, 0x3A0));
        h.lean = (-1.0, 1.0);
        h.tilt_write(0x0E00_8000, 0x55);
        h.tilt_write(0x0E00_8100, 0xAA);
        assert_eq!(read(&h), (0x3A0 + 234, 0x3A0 + 234));
    }

    #[test]
    fn games_are_known_by_code_or_by_the_clock_library() {
        let rom = |code: &[u8], text: &[u8]| {
            let mut rom = vec![0; 0x400];
            rom[0xAC..0xAC + code.len()].copy_from_slice(code);
            rom[0x200..0x200 + text.len()].copy_from_slice(text);
            rom
        };
        assert_eq!(detect(&rom(b"BPEE", b"SIIRTC_V001")), CLOCK);
        assert_eq!(detect(&rom(b"U3IE", b"")), CLOCK | LIGHT);
        assert_eq!(detect(&rom(b"RZWE", b"")), RUMBLE | GYRO);
        assert_eq!(detect(&rom(b"KYGE", b"")), TILT);
        assert_eq!(detect(&rom(b"BPRE", b"SIIRTC_V001")), 0, "FireRed has the library and no chip");
        assert_eq!(detect(&rom(b"ZZZE", b"SIIRTC_V001")), CLOCK);
        assert_eq!(detect(&rom(b"ZZZE", b"")), 0);
        assert_eq!(detect(&[0; 16]), 0);
    }
}
