//! The SC-3000's keyboard, and the chip it and the controllers are read
//! through (an 8255): a row of the keyboard's wires is chosen, or the
//! controllers' in place of an eighth, and two ports show it.
//!
//! The wires are Charles MacDonald's (*SC-3000H hardware notes*), and MAME's
//! `sk1100.cpp` (BSD-3-Clause) has the same.

use tessera_core::Key;

const fn key(label: &'static str, codes: &'static [&'static str]) -> Key {
    Key {
        label,
        codes,
        shifts: false,
    }
}

const fn shift(label: &'static str, codes: &'static [&'static str]) -> Key {
    Key {
        label,
        codes,
        shifts: true,
    }
}

const RESET: &str = "RESET";

/// Whether the key that restarts a program is down.
pub fn reset(held: u64) -> bool {
    let at = KEYS
        .iter()
        .copied()
        .flatten()
        .position(|k| k.label == RESET);
    at.is_some_and(|i| held >> i & 1 != 0)
}

/// The keys about where they were. The player's own keyboard types them by
/// place where it hasn't the same key.
pub const KEYS: &[&[Key]] = &[
    &[
        key("1", &["1"]),
        key("2", &["2"]),
        key("3", &["3"]),
        key("4", &["4"]),
        key("5", &["5"]),
        key("6", &["6"]),
        key("7", &["7"]),
        key("8", &["8"]),
        key("9", &["9"]),
        key("0", &["0"]),
        key("-", &["-"]),
        key("^", &["="]),
        key("¥", &["`"]),
        key("BREAK", &["F1"]),
    ],
    &[
        shift("FUNC", &["Tab"]),
        key("Q", &["Q"]),
        key("W", &["W"]),
        key("E", &["E"]),
        key("R", &["R"]),
        key("T", &["T"]),
        key("Y", &["Y"]),
        key("U", &["U"]),
        key("I", &["I"]),
        key("O", &["O"]),
        key("P", &["P"]),
        key("@", &["["]),
        key("[", &["]"]),
        key("DEL", &["Backspace"]),
    ],
    &[
        shift("CTRL", &["Left Ctrl", "Right Ctrl"]),
        key("A", &["A"]),
        key("S", &["S"]),
        key("D", &["D"]),
        key("F", &["F"]),
        key("G", &["G"]),
        key("H", &["H"]),
        key("J", &["J"]),
        key("K", &["K"]),
        key("L", &["L"]),
        key(";", &[";"]),
        key(":", &["'"]),
        key("]", &["\\"]),
        key("CR", &["Return", "Keypad Enter"]),
    ],
    &[
        shift("SHIFT", &["Left Shift", "Right Shift"]),
        key("Z", &["Z"]),
        key("X", &["X"]),
        key("C", &["C"]),
        key("V", &["V"]),
        key("B", &["B"]),
        key("N", &["N"]),
        key("M", &["M"]),
        key(",", &[","]),
        key(".", &["."]),
        key("/", &["/"]),
        key("PI", &["F9"]),
        key("↑", &["Up"]),
        key("HOME", &["Home", "F4"]),
    ],
    &[
        shift("GRAPH", &["Left Alt"]),
        key("KANA", &["Right Alt", "F10"]),
        key("SPACE", &["Space"]),
        key("←", &["Left"]),
        key("↓", &["Down"]),
        key("→", &["Right"]),
        // Not on the wires: it's the console's Pause button's.
        key(RESET, &["End"]),
    ],
];

/// The keys on each row of wires, by the bit of the two ports they pull
/// down.
const WIRES: [[&str; 12]; 7] = [
    ["1", "Q", "A", "Z", "KANA", ",", "K", "I", "8", "", "", ""],
    ["2", "W", "S", "X", "SPACE", ".", "L", "O", "9", "", "", ""],
    ["3", "E", "D", "C", "HOME", "/", ";", "P", "0", "", "", ""],
    ["4", "R", "F", "V", "DEL", "PI", ":", "@", "-", "", "", ""],
    ["5", "T", "G", "B", "", "↓", "]", "[", "^", "", "", ""],
    ["6", "Y", "H", "N", "", "←", "CR", "", "¥", "", "", "FUNC"],
    [
        "7", "U", "J", "M", "", "→", "↑", "", "BREAK", "GRAPH", "CTRL", "SHIFT",
    ],
];

/// The rows as the ports have them, 0 for a key that is down.
pub fn rows(held: u64) -> [u16; 7] {
    if held == 0 {
        return [0xFFFF; 7];
    }
    let keys = KEYS.iter().copied().flatten().enumerate();
    let down: Vec<&str> = keys
        .filter(|(i, _)| held >> i & 1 != 0)
        .map(|(_, key)| key.label)
        .collect();
    WIRES.map(|row| {
        let bits = row.iter().enumerate().filter(|(_, k)| down.contains(k));
        !bits.map(|(bit, _)| 1 << bit).sum::<u16>()
    })
}

/// The chip's third port, which chooses the row, and how it's set.
pub struct Chooser {
    row: u8,
}

impl Chooser {
    /// Nothing is driven when the power comes on, which reads as the
    /// controllers' row.
    pub const fn new() -> Chooser {
        Chooser { row: 0xFF }
    }

    pub fn read(&self, pads: [u8; 2], keys: &[u16; 7], port: u16) -> u8 {
        let row = usize::from(self.row & 7);
        let [a, b] = keys.get(row).map_or(pads, |keys| keys.to_le_bytes());
        match port & 3 {
            0 => a,
            // No tape is playing, and no printer is there.
            1 => b & 0xF | 0x70,
            2 => self.row,
            _ => 0xFF,
        }
    }

    pub fn write(&mut self, port: u16, value: u8) {
        match port & 3 {
            2 => self.row = value,
            // A way to be set clears the port; the other changes a bit.
            3 if value & 0x80 != 0 => self.row = 0,
            3 => {
                let bit = 1 << (value >> 1 & 7);
                self.row = self.row & !bit | if value & 1 != 0 { bit } else { 0 };
            }
            _ => {}
        }
    }

    /// For save states.
    pub fn row(&self) -> u8 {
        self.row
    }

    pub fn set_row(&mut self, row: u8) {
        self.row = row;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_has_its_wire_and_a_key_that_types_it() {
        let mut keys: Vec<&str> = KEYS.iter().copied().flatten().map(|k| k.label).collect();
        let mut wires: Vec<&str> = WIRES.concat();
        wires.retain(|k| !k.is_empty());
        wires.push(RESET);
        assert!(keys.len() <= 64);
        keys.sort();
        wires.sort();
        assert_eq!(keys, wires);
        let mut codes: Vec<&str> = KEYS
            .iter()
            .copied()
            .flatten()
            .flat_map(|k| k.codes)
            .copied()
            .collect();
        let all = codes.len();
        codes.sort();
        codes.dedup();
        assert_eq!(codes.len(), all, "a key types one thing");
    }

    #[test]
    fn a_row_is_chosen_whole_or_a_bit_at_a_time() {
        let bit = |label: &str| {
            let at = KEYS
                .iter()
                .copied()
                .flatten()
                .position(|k| k.label == label);
            1u64 << at.unwrap()
        };
        let keys = rows(bit("Q") | bit("SHIFT") | bit("7"));
        let pads = [0xFE, 0xFD];
        let mut chip = Chooser::new();
        assert_eq!([0, 1].map(|p| chip.read(pads, &keys, p)), [0xFE, 0x7D]);
        chip.write(3, 0x92);
        assert_eq!([0, 1].map(|p| chip.read(pads, &keys, p)), [0xFD, 0x7F]);
        chip.write(2, 6);
        assert_eq!([0, 1].map(|p| chip.read(pads, &keys, p)), [0xFE, 0x77]);
        // The first bit on: the controllers.
        chip.write(3, 1);
        assert_eq!(chip.read(pads, &keys, 0), 0xFE);
        assert_eq!(
            (chip.read(pads, &keys, 2), chip.read(pads, &keys, 3)),
            (7, 0xFF)
        );
    }
}
