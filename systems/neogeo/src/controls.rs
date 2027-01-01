//! What the players hold: the pads, and the few controllers made for a game
//! or a kind of game.
//!
//! How each is wired is from MAME's `bus/neogeo_ctrl` by Fabio Priuli
//! (BSD-3-Clause, `packaging/licenses/mame.txt`).

use tessera_core::Key;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Held {
    #[default]
    Pads,
    /// A key for each tile in the hand, and one for each call.
    Mahjong,
    /// Two pads on each side, as *Kizuna Encounter* takes.
    Four,
    /// *The Irritating Maze*'s.
    Ball,
    /// *Pop 'n Bounce*'s, one for each of two players.
    Dial,
}

impl Held {
    /// The one a game was made for, by SNK's number for the game.
    pub fn of(game: u32) -> Held {
        match game {
            0x236 => Held::Ball,
            0x237 => Held::Dial,
            _ => Held::Pads,
        }
    }

    /// The operator's switch that tells the game.
    pub fn switch(self) -> u8 {
        match self {
            Held::Mahjong => 1 << 2,
            Held::Four => 1 << 1,
            _ => 0,
        }
    }

    /// Whether whatever points at the picture turns it.
    pub fn turns(self) -> bool {
        matches!(self, Held::Ball | Held::Dial)
    }
}

/// What the players press: 1 for down.
#[derive(Default, Clone, Copy)]
pub struct Pressed {
    /// Up, down, left, right, A, B, C and D, from bit 0.
    pub pads: [u8; 4],
    /// Start and select of each player, from the first.
    pub starts: u8,
    /// Coins of the first two, and the operator's.
    pub coins: u8,
    /// The mahjong panel's keys, in the order of [`PANEL`].
    pub panel: u32,
}

/// What the controllers put on the board's lines, 0 for down: each side's
/// eight, then start and select of the two. `select` is what the game chose
/// to read, and `turned` how far the ball or the dials are.
pub fn lines(held: Held, home: bool, now: &Pressed, select: u8, turned: [u8; 2]) -> ([u8; 2], u8) {
    let Pressed { pads, starts, .. } = now;
    let plain = ([!pads[0], !pads[1]], !starts);
    let first = select & 1 != 0;
    match held {
        Held::Mahjong => {
            let rows = [
                now.panel & 0x7F,
                now.panel >> 7 & 0x7F,
                now.panel >> 14 & 0x1F,
            ];
            let down = (0..3).filter(|row| select >> row & 1 != 0);
            let down = down.fold(0, |down, row| down | rows[row] as u8);
            // At home its Select is how a game tells it from a pad.
            let known = u8::from(home && select & 4 != 0) << 1;
            ([!pads[0] & !down, !pads[1]], !starts & !known)
        }
        // The rest plug in where only the arcade board has a place.
        _ if home => plain,
        Held::Pads => plain,
        Held::Four => {
            let pair = usize::from(first) * 2;
            // And that the splitter is there.
            let known = (select >> 2 & 1) << (4 | select & 1);
            let side = |n: usize| !pads[pair + n] & !known;
            ([side(0), side(1)], !(starts >> (pair * 2)))
        }
        Held::Ball => {
            let buttons = pads[0] & 0x30 | (pads[1] & 0x30) << 2;
            ([turned[usize::from(first)], !buttons], !(starts & 1))
        }
        Held::Dial => {
            // Its first button is on two lines.
            let side = |n: usize| match first {
                true => !(pads[n] | (pads[n] & 0x10) << 3),
                false => turned[n],
            };
            ([side(0), side(1)], !starts)
        }
    }
}

const fn key(label: &'static str, codes: &'static [&'static str]) -> Key {
    Key {
        label,
        codes,
        shifts: false,
    }
}

/// The mahjong panel, in the order its lines have it, and after that a coin
/// and Start.
pub const PANEL: &[&[Key]] = &[
    &[
        key("A", &["A"]),
        key("B", &["B"]),
        key("C", &["C"]),
        key("D", &["D"]),
        key("E", &["E"]),
        key("F", &["F"]),
        key("G", &["G"]),
        key("H", &["H"]),
        key("I", &["I"]),
        key("J", &["J"]),
        key("K", &["K"]),
        key("L", &["L"]),
        key("M", &["M"]),
        key("N", &["N"]),
    ],
    &[
        key("PON", &["P"]),
        key("CHI", &["U"]),
        key("KAN", &["O"]),
        key("RON", &["W"]),
        key("REACH", &["R"]),
        key("COIN", &["5"]),
        key("START", &["1"]),
    ],
];
pub const PANEL_COIN: u32 = 1 << 19;
pub const PANEL_START: u32 = 1 << 20;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_shows_the_rows_chosen() {
        let now = Pressed {
            // A, H and Pon.
            panel: 1 | 1 << 7 | 1 << 14,
            ..Pressed::default()
        };
        let read = |select| lines(Held::Mahjong, false, &now, select, [0; 2]).0[0];
        assert_eq!(
            [read(0), read(1), read(2), read(4)],
            [0xFF, 0xFE, 0xFE, 0xFE]
        );
        let at_home = |select| lines(Held::Mahjong, true, &now, select, [0; 2]).1;
        assert_eq!((at_home(0), at_home(4)), (0xFF, 0xFD));
        let keys: Vec<_> = PANEL.iter().copied().flatten().map(|k| k.label).collect();
        assert_eq!((keys[14], keys[19], keys[20]), ("PON", "COIN", "START"));
    }

    #[test]
    fn four_pads_take_turns() {
        let now = Pressed {
            pads: [1, 2, 4, 8],
            // Start of the first and the third.
            starts: 1 | 1 << 4,
            ..Pressed::default()
        };
        let read = |home, select| lines(Held::Four, home, &now, select, [0; 2]);
        assert_eq!(read(false, 0), ([0xFE, 0xFD], !0x11));
        assert_eq!(read(false, 1), ([0xFB, 0xF7], !1));
        // Asked whether there are four.
        assert_eq!(read(false, 5).0, [0xFB & !0x20, 0xF7 & !0x20]);
        assert_eq!(read(true, 5).0, [0xFE, 0xFD], "two at home");
    }

    #[test]
    fn a_ball_and_dials_turn() {
        let now = Pressed {
            pads: [0x10, 0x20, 0, 0],
            ..Pressed::default()
        };
        let read = |held, select| lines(held, false, &now, select, [3, 200]).0;
        assert_eq!(read(Held::Ball, 0), [3, !0x90]);
        assert_eq!(read(Held::Ball, 1), [200, !0x90]);
        assert_eq!(read(Held::Dial, 0), [3, 200]);
        assert_eq!(read(Held::Dial, 1), [!0x90, !0x20]);
    }
}
