//! What can be plugged into the controller ports besides two pads: the
//! multitap, the mouse, and the two light guns. Each is read a bit at a
//! time like a pad, and answers with its own bits.
//!
//! After bsnes's controllers (`sfc/controller`, GPL-3.0-or-later, by Near
//! and the bsnes team), which this follows bit for bit.

use tessera_core::{StateError, StateReader, StateWriter};

/// What the two ports hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Plugged {
    /// A pad in each.
    #[default]
    Pads,
    /// A pad in the first, and four more through a multitap in the second.
    Multitap,
    /// The mouse in the first, where *Mario Paint* wants it, and a pad in
    /// the second.
    Mouse,
    /// A pad in the first and the Super Scope in the second: only the
    /// second port's pin reaches the picture's counters.
    SuperScope,
    /// A pad in the first and Konami's Justifier in the second.
    Justifier,
}

impl Plugged {
    /// Whether the player points at the picture.
    pub fn points(self) -> bool {
        matches!(self, Plugged::Mouse | Plugged::SuperScope | Plugged::Justifier)
    }

    pub fn players(self) -> u8 {
        match self {
            Plugged::Pads | Plugged::Mouse => 2,
            Plugged::Multitap => 5,
            Plugged::SuperScope | Plugged::Justifier => 1,
        }
    }

    /// The port something other than a pad is in.
    fn port(self) -> Option<usize> {
        match self {
            Plugged::Pads => None,
            Plugged::Mouse => Some(0),
            Plugged::Multitap | Plugged::SuperScope | Plugged::Justifier => Some(1),
        }
    }
}

/// What the player holds and where they point, set before each frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    /// The multitap's four pads, each as a pad's sixteen bits, the first
    /// button at the top.
    pub taps: [u16; 4],
    /// Where a gun points: the dot and the line of the picture. `None`
    /// away from the screen.
    pub aim: Option<(u16, u16)>,
    /// The gun's trigger, or the mouse's left button.
    pub trigger: bool,
    /// The Super Scope's Cursor button, or the mouse's right button.
    pub cursor: bool,
    /// The Super Scope's Turbo switch, which each push moves across.
    pub turbo: bool,
    /// The Super Scope's Pause, or the Justifier's Start.
    pub pause: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Ports {
    pub plugged: Plugged,
    pub held: Held,
    /// How far the mouse has gone since the game last asked: right and
    /// down are positive.
    pub moved: (i32, i32),

    /// Bits read since the latch fell. The multitap counts its two pairs
    /// of pads apart.
    counter: [u8; 2],
    taps: [u16; 4],
    // The mouse: its speed, one of three, and what it took at the latch.
    speed: u8,
    mouse: (u8, u8),
    backward: (bool, bool),
    buttons: (bool, bool),
    // The Super Scope: its switch, and the buttons that count once a push.
    turbo: bool,
    turbo_held: bool,
    trigger_locked: bool,
    pause_locked: bool,
    scope: [bool; 4],
    offscreen: bool,
    /// The Justifier's turn: a second gun's, every other reading, whether
    /// or not there is one.
    second: bool,
}

impl Ports {
    pub fn new(plugged: Plugged) -> Self {
        Self { plugged, ..Self::default() }
    }

    /// The latch went up or down.
    pub fn latch(&mut self, up: bool) {
        self.counter = [0; 2];
        match self.plugged {
            Plugged::Pads | Plugged::SuperScope => {}
            Plugged::Multitap => {
                if !up {
                    self.taps = self.held.taps;
                }
            }
            Plugged::Mouse => {
                // As the latch falls it says how far it has gone since the
                // last time, at the speed it's set to by then. It counts
                // to 127: what's past that is kept for the next time, so
                // that it ends up where the player points.
                if !up {
                    let (x, y) = self.moved;
                    self.backward = (x < 0, y < 0);
                    let speed = [2, 3, 4][self.speed as usize];
                    let go = |moved: &mut i32| {
                        let far = (moved.unsigned_abs() * speed / 2).min(127);
                        let took = if far < 127 { moved.unsigned_abs() } else { 254u32.div_ceil(speed) };
                        *moved -= moved.signum() * took as i32;
                        far as u8
                    };
                    self.mouse = (go(&mut self.moved.0), go(&mut self.moved.1));
                }
                self.buttons = (self.held.trigger, self.held.cursor);
            }
            Plugged::Justifier => {
                if !up {
                    self.second = !self.second;
                }
            }
        }
    }

    /// The next two bits of a port, if something other than a pad is in
    /// it. `io` is the port's pin of `$4201`, and `lines` how many the
    /// picture has.
    pub fn data(&mut self, port: usize, latched: bool, io: bool, lines: u16) -> Option<u8> {
        if self.plugged.port() != Some(port) {
            return None;
        }
        Some(match self.plugged {
            Plugged::Pads => unreachable!("a pad is the bus's"),
            Plugged::Multitap => self.multitap(latched, io),
            Plugged::Mouse => self.mouse(latched),
            Plugged::SuperScope => self.super_scope(lines),
            Plugged::Justifier => self.justifier(),
        })
    }

    fn multitap(&mut self, latched: bool, io: bool) -> u8 {
        // How a game finds it: the second line is up while the latch is.
        if latched {
            return 2;
        }
        // The pin chooses the pair of pads: the second and third players'
        // while it's up, the fourth and fifth's while it's down.
        let pair = !io as usize;
        let counter = self.counter[pair];
        if counter >= 16 {
            return 3;
        }
        self.counter[pair] += 1;
        if counter >= 12 {
            return 0;
        }
        let bit = |pad: u16| (pad >> (15 - counter) & 1) as u8;
        bit(self.taps[pair * 2]) | bit(self.taps[pair * 2 + 1]) << 1
    }

    fn mouse(&mut self, latched: bool) -> u8 {
        // Read with the latch up, it changes speed.
        if latched {
            self.speed = (self.speed + 1) % 3;
            return 0;
        }
        let counter = self.counter[0];
        if counter >= 32 {
            return 1;
        }
        self.counter[0] += 1;
        let (x, y) = self.mouse;
        let bit = match counter {
            8 => self.buttons.1,
            9 => self.buttons.0,
            10 => self.speed & 2 != 0,
            11 => self.speed & 1 != 0,
            // What says it's a mouse.
            15 => true,
            16 => self.backward.1,
            17..=23 => y >> (23 - counter) & 1 != 0,
            24 => self.backward.0,
            25..=31 => x >> (31 - counter) & 1 != 0,
            _ => false,
        };
        bit as u8
    }

    fn super_scope(&mut self, lines: u16) -> u8 {
        let counter = self.counter[0];
        if counter >= 8 {
            return 1;
        }
        if counter == 0 {
            let held = self.held;
            // Turbo is a switch: a push moves it.
            if held.turbo && !self.turbo_held {
                self.turbo = !self.turbo;
            }
            self.turbo_held = held.turbo;
            // The trigger counts once a pull, or all the while with Turbo.
            let fired = held.trigger && (self.turbo || !self.trigger_locked);
            self.trigger_locked = held.trigger && (fired || self.trigger_locked);
            let paused = held.pause && !self.pause_locked;
            self.pause_locked = held.pause;
            self.offscreen = !held.aim.is_some_and(|(x, y)| x < 256 && y < lines);
            self.scope = [fired && !self.offscreen, held.cursor, self.turbo, paused];
        }
        self.counter[0] += 1;
        let bit = match counter {
            0..=3 => self.scope[counter as usize],
            6 => self.offscreen,
            _ => false,
        };
        bit as u8
    }

    fn justifier(&mut self) -> u8 {
        let counter = self.counter[0];
        if counter >= 32 {
            return 1;
        }
        self.counter[0] += 1;
        let bit = match counter {
            // What says it's a Justifier.
            12..=14 => true,
            17 | 19 | 21 | 23 => true,
            24 => self.held.trigger,
            26 => self.held.pause,
            28 => self.second,
            _ => false,
        };
        bit as u8
    }

    /// The dot and line a gun sees the picture's beam at, this frame: it
    /// pulls its port's pin down there, which latches the counters.
    pub fn sees(&self, lines: u16) -> Option<(u16, u16)> {
        let gun = match self.plugged {
            Plugged::SuperScope => true,
            // There is one Justifier: the other's turn sees nothing.
            Plugged::Justifier => !self.second,
            _ => false,
        };
        self.held.aim.filter(|&(x, y)| gun && x < 256 && y < lines)
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.counter[0]);
        w.u8(self.counter[1]);
        self.taps.iter().for_each(|&pad| w.u16(pad));
        w.u8(self.speed);
        w.u8(self.mouse.0);
        w.u8(self.mouse.1);
        let bits = [
            self.backward.0,
            self.backward.1,
            self.buttons.0,
            self.buttons.1,
            self.turbo,
            self.turbo_held,
            self.trigger_locked,
            self.pause_locked,
            self.scope[0],
            self.scope[1],
            self.scope[2],
            self.scope[3],
            self.offscreen,
            self.second,
        ];
        w.u16(bits.iter().enumerate().fold(0, |all, (n, &bit)| all | (bit as u16) << n));
        w.u32(self.moved.0 as u32);
        w.u32(self.moved.1 as u32);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.counter = [r.u8()?, r.u8()?];
        for pad in &mut self.taps {
            *pad = r.u16()?;
        }
        self.speed = r.u8()? % 3;
        self.mouse = (r.u8()? & 127, r.u8()? & 127);
        let bits = r.u16()?;
        let bit = |n: u8| bits >> n & 1 != 0;
        self.backward = (bit(0), bit(1));
        self.buttons = (bit(2), bit(3));
        (self.turbo, self.turbo_held, self.trigger_locked, self.pause_locked) = (bit(4), bit(5), bit(6), bit(7));
        self.scope = [bit(8), bit(9), bit(10), bit(11)];
        (self.offscreen, self.second) = (bit(12), bit(13));
        self.moved = (r.u32()? as i32, r.u32()? as i32);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ports(plugged: Plugged) -> Ports {
        Ports::new(plugged)
    }

    /// Latch, and read `n` bits of a port's first line.
    fn read(p: &mut Ports, port: usize, n: usize) -> Vec<u8> {
        p.latch(true);
        p.latch(false);
        (0..n).map(|_| p.data(port, false, true, 224).unwrap() & 1).collect()
    }

    fn number(bits: &[u8]) -> u32 {
        bits.iter().fold(0, |n, &bit| n << 1 | bit as u32)
    }

    #[test]
    fn two_pads_are_the_buss() {
        let mut p = ports(Plugged::Pads);
        assert_eq!((p.data(0, false, true, 224), p.data(1, false, true, 224)), (None, None));
        assert_eq!((Plugged::Pads.players(), Plugged::Pads.points()), (2, false));
    }

    #[test]
    fn a_multitap_gives_four_pads_two_at_a_time() {
        let mut p = ports(Plugged::Multitap);
        assert_eq!(Plugged::Multitap.players(), 5);
        assert_eq!(p.data(0, false, true, 224), None, "the first port has its pad");
        p.held.taps = [0x8000, 0x4000, 0x0010, 0x0030];
        p.latch(true);
        assert_eq!(p.data(1, true, true, 224), Some(2), "how a game finds it");
        p.latch(false);
        // The pin up: the second player's B on one line, the third's Y on
        // the other.
        let pair: Vec<u8> = (0..17).map(|_| p.data(1, false, true, 224).unwrap()).collect();
        assert_eq!(pair, [1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3]);
        // The pin down: the fourth and fifth, counted on their own.
        let pair: Vec<u8> = (0..17).map(|_| p.data(1, false, false, 224).unwrap()).collect();
        assert_eq!(pair, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 3, 0, 0, 0, 0, 3]);
        // What's held is taken as the latch falls.
        p.held.taps = [0; 4];
        assert_eq!(p.data(1, false, true, 224), Some(3));
    }

    #[test]
    fn a_mouse_says_how_far_it_went() {
        let mut p = ports(Plugged::Mouse);
        assert!(Plugged::Mouse.points());
        assert_eq!(p.data(1, false, true, 224), None, "the second port has a pad");
        p.moved = (-5, 300);
        p.held = Held { trigger: true, ..Held::default() };
        let bits = read(&mut p, 0, 33);
        // Eight nothings, right and left buttons, speed, 0001.
        assert_eq!(number(&bits[..16]), 0b0000_0000_0100_0001);
        // Down, as far as it counts; left, five.
        assert_eq!((number(&bits[16..24]), number(&bits[24..32])), (127, 0x80 | 5));
        assert_eq!(bits[32], 1);
        // Asked again, it gives the rest of the way down, then nothing.
        for rest in [127, 46, 0] {
            let bits = read(&mut p, 0, 32);
            assert_eq!((number(&bits[16..24]), number(&bits[24..32])), (rest, 0));
        }

        // Read with the latch up, it changes speed: the second is half as
        // far again.
        p.latch(true);
        assert_eq!(p.data(0, true, true, 224), Some(0));
        p.moved = (10, -10);
        p.latch(false);
        let bits: Vec<u8> = (0..32).map(|_| p.data(0, false, true, 224).unwrap()).collect();
        assert_eq!(number(&bits[10..12]), 1);
        assert_eq!((number(&bits[16..24]), number(&bits[24..32])), (0x80 | 15, 15));
    }

    #[test]
    fn a_super_scope_fires_once_a_pull() {
        let mut p = ports(Plugged::SuperScope);
        assert_eq!((Plugged::SuperScope.players(), Plugged::SuperScope.points()), (1, true));
        p.held = Held { aim: Some((100, 50)), trigger: true, ..Held::default() };
        assert_eq!(p.sees(224), Some((100, 50)));
        assert_eq!(read(&mut p, 1, 9), [1, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(read(&mut p, 1, 8), [0; 8], "still held: nothing more");
        // With Turbo switched on, all the while.
        p.held.turbo = true;
        assert_eq!(read(&mut p, 1, 8), [1, 0, 1, 0, 0, 0, 0, 0]);
        p.held.turbo = false;
        assert_eq!(read(&mut p, 1, 8), [1, 0, 1, 0, 0, 0, 0, 0], "the switch stays");
        // Away from the screen it can't fire, and says so.
        p.held = Held { aim: None, trigger: true, cursor: true, pause: true, ..Held::default() };
        assert_eq!(p.sees(224), None);
        assert_eq!(read(&mut p, 1, 8), [0, 1, 1, 1, 0, 0, 1, 0]);
        assert_eq!(read(&mut p, 1, 8), [0, 1, 1, 0, 0, 0, 1, 0], "Pause counts once");
        // Below the picture's last line is away too.
        p.held.aim = Some((10, 230));
        assert_eq!(p.sees(224), None);
        assert_eq!(p.sees(239), Some((10, 230)));
    }

    #[test]
    fn a_justifier_takes_turns_with_one_that_isnt_there() {
        let mut p = ports(Plugged::Justifier);
        p.held = Held { aim: Some((20, 30)), trigger: true, pause: true, ..Held::default() };
        let bits = read(&mut p, 1, 33);
        assert_eq!(number(&bits[..24]), 0x00_0E_55);
        // Trigger, the other's, Start, the other's, whose turn.
        assert_eq!(bits[24..], [1, 0, 1, 0, 1, 0, 0, 0, 1]);
        assert_eq!(p.sees(224), None, "the other gun's turn");
        let bits = read(&mut p, 1, 32);
        assert_eq!(bits[28], 0);
        assert_eq!(p.sees(224), Some((20, 30)));
    }

    #[test]
    fn a_state_keeps_what_was_being_read() {
        let mut p = ports(Plugged::Mouse);
        p.moved = (7, -3);
        p.held.cursor = true;
        let first = read(&mut p, 0, 20);
        let mut w = StateWriter::new();
        p.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut other = ports(Plugged::Mouse);
        other.load_state(&mut StateReader::new(&bytes)).unwrap();
        let rest: Vec<u8> = (0..12).map(|_| other.data(0, false, true, 224).unwrap()).collect();
        assert_eq!((first[8], number(&rest[4..12])), (1, 7));
    }
}
