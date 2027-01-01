//! Where the drive's pickup is over the disc. The disc never stops turning,
//! so a sector is read when it next comes past, and a program a moment late
//! waits a whole turn. Waiting to play, the pickup follows the spiral and
//! jumps back a turn just before its target.
//!
//! After Geargrafx's (GPL-3.0-or-later, Ignacio Sanchez), which goes by its
//! author's measurements of a console and Dave Shadoff's of its seeks
//! ([PCECD_seek](https://github.com/pce-devel/PCECD_seek), MIT). It only
//! divides, multiplies and takes roots, which are the same on every machine.

use std::f64::consts::PI;

use super::SECTOR;
use crate::CLOCK;
use crate::state::{Done, Io};

/// The spiral: meters a second, meters between two turns, and how far from
/// the middle it starts, 150 sectors before the first.
const SPEED: f64 = 1.2115;
const PITCH: f64 = 0.000_001_5;
const FIRST: f64 = 0.025;
const LEAD_IN: f64 = 150.0;

/// From here on, in sectors: where a position is read before a target, and
/// how long after a sector its sound comes.
const FIRST_FRAME: f64 = 15.0;
const LAST_FRAME: f64 = 6.0;
const SOUND: f64 = 0.00235 * 75.0;
/// The last moment to start playing at this pass.
const AUDIO_WINDOW: f64 = 4.92 - SOUND;
const DATA_WINDOW: f64 = 10.0;
const PLAYS: f64 = 5.0;
const JUMP: f64 = 1.2 - SOUND;
/// A sector's data is ready so long after its start.
const DATA: f64 = 2.0;

const STATUS: f64 = 0.0043 * CLOCK;
const DATA_PHASE: f64 = 0.003_75 * CLOCK;
const SUBCODE: f64 = 0.005_95 * CLOCK;

#[derive(Debug, Clone)]
pub struct Pickup {
    /// When it lands, or landed, where, and where and when it left.
    lands: u64,
    at: f64,
    left: u64,
    from: f64,
    /// The sector it's for, and the last place before it jumps back.
    target: f64,
    window: f64,
    /// It jumps back.
    holds: bool,
}

/// The turns of the spiral before a sector.
fn turns(sector: f64) -> f64 {
    let area = (sector + LEAD_IN) * SPEED * PITCH / (75.0 * PI);
    ((FIRST * FIRST + area).max(0.0).sqrt() - FIRST) / PITCH
}

fn sectors_in_turn(sector: f64) -> f64 {
    2.0 * PI * (FIRST + turns(sector) * PITCH) * 75.0 / SPEED
}

impl Pickup {
    pub fn new() -> Pickup {
        let window = -AUDIO_WINDOW;
        let at = window - sectors_in_turn(0.0) / 2.0;
        Pickup {
            lands: 0,
            at,
            left: 0,
            from: at,
            target: 0.0,
            window,
            holds: true,
        }
    }

    pub fn moves(&self, now: u64) -> bool {
        now < self.lands
    }

    fn position(&self, clock: u64) -> f64 {
        if clock < self.lands {
            let done = clock.saturating_sub(self.left) as f64 / (self.lands - self.left) as f64;
            return self.from + (self.at - self.from) * done;
        }
        let at = self.at + (clock - self.lands) as f64 / SECTOR;
        if self.holds && at > self.window {
            let turn = sectors_in_turn(self.window);
            return at - ((at - self.window) / turn).ceil() * turn;
        }
        at
    }

    /// How long it takes to land near a sector.
    fn landing(&self, now: u64, sector: f64) -> f64 {
        let from = if self.holds && !self.moves(now) {
            self.target
        } else {
            self.position(now)
        };
        let tracks = (turns(sector) - turns(from)).abs();
        let frames = match () {
            _ if (sector - from).abs() < 5.0 => 9.5,
            _ if tracks <= 80.0 => 16.0,
            _ if tracks <= 160.0 => 22.0,
            _ if tracks <= 644.0 => 22.0 + (tracks - 161.0) / 80.0,
            _ => 36.0 + (tracks - 644.0) / 214.0,
        };
        frames * CLOCK / 60.0 - DATA_WINDOW * SECTOR
    }

    /// Land where the disc's turning puts it, at `window` or up to a turn
    /// before.
    fn land(&mut self, now: u64, sector: f64, window: f64, time: f64) {
        let turn = sectors_in_turn(sector);
        let angle = if now < self.lands {
            let left = (self.lands - now) as f64;
            turns(self.at) - left / (sectors_in_turn(self.at) * SECTOR)
        } else {
            turns(self.position(now))
        };
        let offset = turns(window) - (angle + time / (turn * SECTOR));
        self.from = self.position(now);
        self.left = now;
        self.at = window - turn * (offset - offset.floor());
        self.lands = now + time.max(0.0) as u64;
    }

    /// Go to read a sector: clocks until the bus shows that data comes, and
    /// until the data.
    pub fn seek_data(&mut self, now: u64, sector: u32) -> (u64, u64) {
        let sector = f64::from(sector);
        let end = sector + DATA;
        self.land(now, end, end - DATA_WINDOW, self.landing(now, sector));
        self.target = sector;
        self.window = self.at;
        self.holds = false;
        let ready = (self.lands - now) as f64 + (end - self.at) * SECTOR;
        let delay = DATA_PHASE / SECTOR;
        let sectors = (end - self.at + delay).floor().min(FIRST_FRAME);
        let shows = ready - (sectors - delay) * SECTOR;
        (shows.max(0.0) as u64, ready.max(0.0) as u64)
    }

    /// Go to play from a sector, or wait before it: clocks until it says
    /// it's there.
    pub fn seek_audio(&mut self, now: u64, sector: u32, play: bool) -> u64 {
        let sector = f64::from(sector);
        let mut target = sector;
        let mut at = self.position(now);
        let mut status = STATUS;
        let near = sector - FIRST_FRAME..=sector - LAST_FRAME;
        if self.moves(now) || !near.contains(&at) {
            if play {
                target -= PLAYS;
            }
            self.land(
                now,
                sector,
                target - AUDIO_WINDOW,
                self.landing(now, sector),
            );
            status += SECTOR;
            at = self.at;
        } else {
            self.lands = now;
            self.at = at;
        }
        self.target = sector;
        self.window = target - AUDIO_WINDOW;
        self.holds = true;
        let turn = sectors_in_turn(sector);
        let first = (self.window - turn + JUMP).max(target - FIRST_FRAME).ceil();
        let frame = at.ceil().max(first);
        let wait = if frame > target - LAST_FRAME {
            turn - (at - first)
        } else {
            frame - at
        };
        ((self.lands - now) as f64 + wait * SECTOR + status).max(0.0) as u64
    }

    /// Let it run on into its target: clocks until the sound.
    pub fn play(&mut self, now: u64) -> u64 {
        let clock = now.max(self.lands);
        let at = self.position(clock);
        self.lands = self.lands.max(now.saturating_sub(SUBCODE as u64));
        self.at = at - (clock - self.lands) as f64 / SECTOR;
        self.holds = false;
        let sectors = (self.target + SOUND - at).max(0.0);
        ((clock - now) as f64 + sectors * SECTOR) as u64
    }

    /// Stay around a sector.
    pub fn hold(&mut self, now: u64, sector: u32) {
        if !self.moves(now) {
            self.at = self.position(now);
            self.lands = now;
            self.left = now;
            self.from = self.at;
        }
        self.target = f64::from(sector);
        self.window = self.target - AUDIO_WINDOW;
        self.holds = true;
    }

    /// The first sector it passes after a jump back.
    fn first_frame(&self) -> f64 {
        (self.window - sectors_in_turn(self.window) + JUMP).ceil()
    }

    /// The sector it reads its place from, and the clocks until it says so.
    pub fn place(&self, now: u64) -> (u32, u64) {
        let delay = SUBCODE as u64;
        let clock = if now >= self.lands {
            now.saturating_sub(delay).max(self.lands)
        } else {
            now
        };
        let mut at = self.position(clock);
        let mut frame = at.ceil();
        if at < self.target && clock >= self.lands {
            let first = self.first_frame();
            if frame < first {
                frame = first;
            } else if self.holds && frame > self.window {
                frame = first;
                at -= sectors_in_turn(self.window);
            }
        }
        let clocks = (clock + delay - now) as f64 + (frame - at) * SECTOR;
        (frame.max(0.0) as u32, clocks.max(0.0) as u64)
    }

    /// The byte of the subcode under it: the sector if it can be read, which
    /// of its 98, and the clocks until the next.
    pub fn subcode(&self, now: u64) -> (Option<u32>, usize, u64) {
        let at = if self.moves(now) {
            now as f64 / SECTOR
        } else {
            self.position(now)
        };
        let whole = at.floor();
        let byte = (at - whole) * 98.0;
        let index = (byte as usize).min(97);
        let clocks = ((index + 1) as f64 - byte) * SECTOR / 98.0;
        let sector = whole + 1.0;
        let reads = !self.moves(now) && (at >= self.target || sector >= self.first_frame());
        (
            reads.then_some(sector.max(0.0) as u32),
            index,
            clocks as u64 + 1,
        )
    }

    pub fn fields(&mut self, io: &mut Io, now: u64) -> Done {
        io.u64(&mut self.lands)?;
        io.u64(&mut self.left)?;
        for v in [
            &mut self.at,
            &mut self.from,
            &mut self.target,
            &mut self.window,
        ] {
            io.f64(v)?;
            // No disc is longer.
            *v = if v.is_finite() {
                v.clamp(-1500.0, 500_000.0)
            } else {
                0.0
            };
        }
        io.bool(&mut self.holds)?;
        self.lands = self.lands.min(now + 10 * CLOCK as u64);
        self.left = self.left.min(self.lands).min(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: f64 = CLOCK / 1000.0;

    /// The guide's table of a turn across the disc.
    #[test]
    fn a_turn_takes_longer_farther_out() {
        for (sector, ms) in [
            (0.0, 129.8),
            (4102.0, 133.0),
            (100_000.0, 193.9),
            (323_850.0, 289.9),
        ] {
            let turn = sectors_in_turn(sector) * 1000.0 / 75.0;
            assert!((turn - ms).abs() < 0.1, "{sector}: {turn}");
        }
    }

    #[test]
    fn it_waits_before_its_target_and_a_late_start_costs_a_turn() {
        let mut p = Pickup::new();
        let there = p.seek_audio(1000, 19797, false) + 1000;
        assert!(!p.moves(there));
        // Between 14 and 5 sectors before, turn after turn.
        for i in 0..200 {
            let (sector, _) = p.place(there + (i as f64 * 7.3 * MS) as u64);
            assert!((19783..=19792).contains(&sector), "{sector}");
        }
        // The sound comes within a turn and the last moment to start.
        let sounds: Vec<f64> = (0..50)
            .map(|i| p.clone().play(there + (i as f64 * 5.0 * MS) as u64) as f64 / MS)
            .collect();
        let least = sounds.iter().copied().fold(f64::MAX, f64::min);
        let most = sounds.iter().copied().fold(0.0, f64::max);
        assert!(
            (60.0..75.0).contains(&least) && (200.0..215.0).contains(&most),
            "{least} {most}"
        );
    }
}
