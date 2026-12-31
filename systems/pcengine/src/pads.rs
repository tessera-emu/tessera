//! What's plugged into the console's one port: a pad of two, three or six
//! buttons, a mouse, or a tap with five pads.
//!
//! After Geargrafx's (GPL-3.0-or-later, Ignacio Sanchez), whose list of
//! games for the three-button pad is here too.

use tessera_core::{Button, InputState};

use crate::state::{Done, Io};

/// The buttons, from the lowest bit: what a read gives four at a time.
const PAD: [Button; 12] = [
    Button::Up,
    Button::Right,
    Button::Down,
    Button::Left,
    Button::East,
    Button::South,
    Button::Select,
    Button::Start,
    Button::West,
    Button::L1,
    Button::North,
    Button::R1,
];
const SELECT: u16 = 0x40;
const RUN: u16 = 0x80;
const III: u16 = 0x100;

/// How long after the mouse was last asked a new answer starts.
const MOUSE_WAITS: u32 = 30_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Two,
    /// The third button is another Select or Run.
    ThreeSelect,
    ThreeRun,
    Six,
    Mouse,
}

/// The pads a game wants, by its card's CRC-32: most, two buttons.
pub fn wanted(crc32: u32) -> Kind {
    /// The third button as Select.
    const SELECTS: &[u32] = &[
        0x933D_5BCC, // Air Zonk (USA)
        0x4A3D_F3CA, // Barunba
        0xE70B_01AF, // Battle Royale (USA)
        0xB4A1_B0F6, // Blazing Lazers (USA)
        0xA98D_276A, // Cyber Core
        0x4CFB_6E3E, // Cyber Core (USA)
        0x8510_1C20, // Download
        0x4E0D_E488,
        0xAF2D_D2AF, // Final Soldier
        0x02A5_78C5,
        0xA17D_4D7E, // Gunhed
        0x57F1_83AE,
        0xF228_5C6D, // Nekketsu Koukou Dodgeball Bu: PC Soccer Hen
        0xDE8A_F1C1, // Ninja Spirit (USA)
        0x0590_A156, // Saigo no Nindou
        0x7404_91C2, // PC Denjin
        0xBC65_5CF3, // Shinobi
        0x8420_B12B, // Soldier Blade
        0x4BB6_8B13, // Soldier Blade (USA)
        0xF39F_38ED,
        0x9DB3_C8C7, // Special Criminal Investigation
        0x5D0E_3105, // Super Star Soldier
        0xDB29_486F, // Super Star Soldier (USA)
        0xEB04_5EDF, // Turrican (USA)
    ];
    /// The third button as Run.
    const RUNS: &[u32] = &[
        0xCA72_A828, // After Burner II
        0xCACC_06FB, // Ankoku Densetsu
        0x37BA_F6BC, // Bloody Wolf (USA)
        0xB01F_70C2, // Narazumono Sentou Butai
        0x560D_2305, // Final Match Tennis
        0x220E_BF91, // Legendary Axe II (USA)
        0x616E_A179, // Silent Debuggers
        0xFA7E_5D66, // Silent Debuggers (USA)
    ];
    match crc32 {
        c if SELECTS.contains(&c) => Kind::ThreeSelect,
        c if RUNS.contains(&c) => Kind::ThreeRun,
        _ => Kind::Two,
    }
}

#[derive(Debug, Clone)]
pub struct Pads {
    pub kind: Kind,
    /// A tap is plugged in: someone but the first player plays.
    tap: bool,
    /// What each pad has down, a bit each.
    down: [u16; 5],
    /// The two lines the program sets.
    lines: u8,
    /// Which of the tap's pads answers. After the last, none does.
    turn: u8,
    /// A six-button pad gives the four later buttons this time.
    later: bool,

    /// How far the mouse went since it was last asked, right and down.
    gone: (i32, i32),
    /// Its answer, the next four bits lowest.
    answer: u16,
    asked: Option<u32>,
    /// Where its player last pointed.
    pointed: Option<(f32, f32)>,
}

impl Pads {
    pub fn new(kind: Kind) -> Pads {
        Pads {
            kind,
            tap: false,
            down: [0; 5],
            lines: 0,
            turn: 0,
            later: false,
            gone: (0, 0),
            answer: 0,
            asked: None,
            pointed: None,
        }
    }

    /// What the players hold, before a frame of so many pixels.
    pub fn press(&mut self, inputs: &[Option<InputState>], size: (f32, f32)) {
        self.tap = inputs.iter().skip(1).any(Option::is_some);
        for (down, input) in self
            .down
            .iter_mut()
            .zip(inputs.iter().chain(std::iter::repeat(&None)))
        {
            let input = input.unwrap_or_default();
            *down = PAD
                .iter()
                .enumerate()
                .fold(0, |v, (i, b)| v | u16::from(input.is_pressed(*b)) << i);
            match self.kind {
                Kind::ThreeSelect if *down & III != 0 => *down |= SELECT,
                Kind::ThreeRun if *down & III != 0 => *down |= RUN,
                _ => {}
            }
        }
        if self.kind == Kind::Mouse {
            let first = inputs.first().copied().flatten().unwrap_or_default();
            self.point(&first, size);
        }
    }

    fn point(&mut self, first: &InputState, size: (f32, f32)) {
        self.down[0] |= u16::from(first.gun.trigger) << 4;
        let at = first.gun.at;
        if let (Some(before), Some(now)) = (self.pointed, at.or(self.pointed)) {
            // Dots gone since, counted from the picture's edge so that none
            // are lost.
            let dots = |share: f32, size: f32| (share * size) as i32;
            // The game's pointer may have further to go: a stick held at
            // the picture's edge goes on, about as fast as it crosses it,
            // and so does a mouse that left the picture there.
            let on = |now: f32, stick: f32| match () {
                _ if now <= 0.0 && stick < 0.0 || now >= 0.999 && stick > 0.0 => {
                    (stick * 4.4) as i32
                }
                _ if at.is_none() && now < 0.05 => -4,
                _ if at.is_none() && now > 0.95 => 4,
                _ => 0,
            };
            let (x, y) = first.right_stick;
            self.gone.0 += dots(now.0, size.0) - dots(before.0, size.0) + on(now.0, x);
            self.gone.1 += dots(now.1, size.1) - dots(before.1, size.1) + on(now.1, y);
            // What no game was there to ask for is lost.
            self.gone.0 = self.gone.0.clamp(-255, 255);
            self.gone.1 = self.gone.1.clamp(-255, 255);
        }
        self.pointed = at.or(self.pointed);
    }

    /// The program sets the lines: which four of a pad's buttons it reads,
    /// and one that starts the pads over.
    pub fn write(&mut self, v: u8, clock: u32) {
        let rises = v & !self.lines;
        let falls = self.lines & !v;
        self.lines = v & 3;
        if rises & 2 != 0 && v & 1 != 0 {
            self.turn = 0;
        } else if rises & 1 != 0 && v & 2 == 0 {
            self.turn = (self.turn + 1).min(5);
        }
        if falls & 2 != 0 {
            self.later = !self.later;
        }
        if rises & 2 != 0 && self.kind == Kind::Mouse {
            let again = self
                .asked
                .is_some_and(|at| clock.wrapping_sub(at) <= MOUSE_WAITS);
            if again {
                self.answer >>= 4;
            } else {
                self.asked = Some(clock);
                // Eight bits each, the high four first, and left and up count
                // up.
                let byte = |gone: &mut i32| {
                    let back = (-*gone).clamp(-127, 127);
                    *gone += back;
                    u16::from((back as u8).rotate_left(4))
                };
                self.answer = byte(&mut self.gone.0) | byte(&mut self.gone.1) << 8;
            }
        }
    }

    /// The four bits it answers with, 0 for a button that's down.
    pub fn read(&self) -> u8 {
        let turn = if self.tap { usize::from(self.turn) } else { 0 };
        let Some(down) = self.down.get(turn) else {
            return 0x0F;
        };
        let (directions, clear) = (self.lines & 1 != 0, self.lines & 2 != 0);
        let up = match (self.kind, directions) {
            (Kind::Mouse, true) if turn == 0 => return self.answer as u8 & 0x0F,
            // The mouse has the pad's buttons.
            (Kind::Mouse, false) if turn == 0 => !(down >> 4),
            _ if clear => 0,
            // No pad has all four directions down, and so it's known.
            (Kind::Six, true) if self.later => 0,
            (Kind::Six, false) if self.later => !(down >> 8),
            (_, true) => !down,
            (_, false) => !(down >> 4),
        };
        up as u8 & 0x0F
    }

    pub fn fields(&mut self, io: &mut Io) -> Done {
        io.bool(&mut self.tap)?;
        io.words(&mut self.down)?;
        io.u8(&mut self.lines)?;
        io.u8(&mut self.turn)?;
        io.bool(&mut self.later)?;
        io.i32(&mut self.gone.0)?;
        io.i32(&mut self.gone.1)?;
        io.u16(&mut self.answer)?;
        let (mut asked, mut at) = (self.asked.is_some(), self.asked.unwrap_or(0));
        io.bool(&mut asked)?;
        io.u32(&mut at)?;
        self.asked = asked.then_some(at);
        self.lines &= 3;
        self.turn = self.turn.min(5);
        self.gone.0 = self.gone.0.clamp(-255, 255);
        self.gone.1 = self.gone.1.clamp(-255, 255);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(buttons: &[Button]) -> Option<InputState> {
        let mut input = InputState::default();
        buttons.iter().for_each(|b| input.set(*b, true));
        Some(input)
    }

    /// Directions in the low four bits, then the buttons, as most games read
    /// a pad.
    fn ask(pads: &mut Pads) -> u8 {
        pads.write(1, 0);
        let directions = !pads.read() & 0x0F;
        pads.write(0, 0);
        directions | (!pads.read() & 0x0F) << 4
    }

    fn start(pads: &mut Pads) {
        pads.write(1, 0);
        pads.write(3, 0);
    }

    #[test]
    fn a_tap_gives_five_pads_in_turn() {
        let mut pads = Pads::new(Kind::Two);
        let up = held(&[Button::Up]);
        pads.press(&[up], (256.0, 240.0));
        start(&mut pads);
        assert_eq!([ask(&mut pads), ask(&mut pads)], [1, 1], "one pad alone");
        let run = held(&[Button::Start, Button::Left]);
        pads.press(
            &[up, None, held(&[Button::East]), None, run],
            (256.0, 240.0),
        );
        start(&mut pads);
        assert_eq!([0; 6].map(|_| ask(&mut pads)), [1, 0, 0x10, 0, 0x88, 0]);
    }

    #[test]
    fn six_buttons_come_in_two_halves_and_a_third_is_another() {
        let mut pads = Pads::new(Kind::Six);
        pads.press(
            &[held(&[Button::Up, Button::South, Button::R1])],
            (256.0, 240.0),
        );
        let mut answers = [0; 2].map(|_| {
            start(&mut pads);
            ask(&mut pads)
        });
        answers.sort_unstable();
        assert_eq!(answers, [0x21, 0x8F]);
        let mut pads = Pads::new(Kind::ThreeRun);
        pads.press(&[held(&[Button::West])], (256.0, 240.0));
        start(&mut pads);
        assert_eq!(ask(&mut pads), 0x80);
    }

    #[test]
    fn a_mouse_says_how_far_it_went_in_four_parts() {
        let mut pads = Pads::new(Kind::Mouse);
        let mut at = |x, y| {
            let mut input = InputState::default();
            input.gun.at = Some((x, y));
            pads.press(&[Some(input)], (100.0, 100.0));
        };
        at(0.5, 0.5);
        // Three right, and 18 up.
        at(0.531, 0.321);
        let mut ask = |clock| {
            [0; 4].map(|_| {
                pads.write(1, clock);
                pads.write(3, clock);
                pads.read()
            })
        };
        assert_eq!(ask(0), [0xF, 0xD, 0x1, 0x2]);
        assert_eq!(ask(400_000), [0; 4]);
    }
}
