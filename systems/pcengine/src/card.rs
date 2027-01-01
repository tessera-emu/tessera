//! The game's card, as the processor sees it: the bus's first megabyte.

use tessera_core::{StateError, StateReader, StateWriter};

use crate::card;

const BANK: usize = 0x2000;

#[derive(Debug, Clone)]
pub struct Card {
    data: Vec<u8>,
    /// Where each of the 128 banks starts in `data`.
    banks: [usize; 128],
    /// A card larger than the bus can hold, with registers of its own that
    /// choose the second half: Street Fighter II'.
    large: bool,
    /// The half it chose.
    half: u8,
    /// Where memory on the card starts in `data`, after the game: Populous's.
    ram: usize,
}

/// The memory's banks on the bus, and its size.
const RAM_BANKS: std::ops::Range<usize> = 0x40..0x60;
const RAM: usize = 0x8000;

impl Card {
    /// `None` for a file with nothing in it.
    pub fn new(file: &[u8]) -> Option<Card> {
        let mut data = card(file).to_vec();
        if data.is_empty() {
            return None;
        }
        data.resize(data.len().next_multiple_of(BANK), 0xFF);
        if turned_round(&data) {
            data.iter_mut().for_each(|b| *b = b.reverse_bits());
        }
        let count = data.len() / BANK;
        let banks = std::array::from_fn(|i| {
            BANK * match count {
                // 384 KB: a chip of 256 KB, and one of 128 KB after it.
                48 if i < 64 => i % 32,
                48 => 32 + i % 16,
                // 768 KB: 512 KB and 256 KB.
                96 if i >= 64 => 64 + i % 32,
                // Others come round again, by the next power of two, with
                // nothing where they end short of it.
                _ => {
                    let i = i % count.next_power_of_two();
                    if i < count { i } else { i % count }
                }
            }
        });
        let mut card = Card {
            large: data.len() > 128 * BANK,
            half: 0,
            ram: data.len(),
            data,
            banks,
        };
        // Only the Japanese one has memory, and only it has its name there.
        if card.data[0x1F26..].starts_with(b"POPULOUS") {
            card.data.resize(card.ram + RAM, 0);
            for i in RAM_BANKS {
                card.banks[i] = card.ram + (i * BANK) % RAM;
            }
        }
        Some(card)
    }

    /// As it is when the power comes on.
    pub fn reset(&mut self) {
        self.choose(0);
        self.data[self.ram..].fill(0);
    }

    /// Street Fighter II', which came with a pad of six buttons.
    pub fn is_large(&self) -> bool {
        self.data.len() == 320 * BANK
    }

    fn choose(&mut self, half: u8) {
        self.half = half & 3;
        if self.large {
            for i in 0..64 {
                let bank = 64 * (1 + usize::from(self.half)) + i;
                self.banks[64 + i] = BANK * (bank % (self.data.len() / BANK));
            }
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.half);
        w.bytes(&self.data[self.ram..]);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.choose(r.u8()?);
        r.bytes_into(&mut self.data[self.ram..])
    }

    #[inline]
    pub fn read(&self, addr: u32) -> u8 {
        self.data[self.banks[(addr >> 13) as usize & 0x7F] + (addr as usize & 0x1FFF)]
    }

    pub fn write(&mut self, addr: u32, value: u8) {
        if self.large && addr & 0x1F_FFFC == 0x1FF0 {
            self.choose(addr as u8);
        }
        let bank = (addr >> 13) as usize & 0x7F;
        if self.ram < self.data.len() && RAM_BANKS.contains(&bank) {
            self.data[self.banks[bank] + (addr as usize & 0x1FFF)] = value;
        }
    }
}

/// An American console has its data lines the other way round, and some
/// copies of its cards are as the card has them. The processor starts at an
/// address in the last eighth of the 64 KB, where every game first turns
/// interrupts off, chooses the fast speed, clears the decimal flag or does
/// nothing. Some addresses are in there both ways round.
fn turned_round(data: &[u8]) -> bool {
    let start = |turn: fn(u8) -> u8| {
        let at = u16::from_le_bytes([turn(data[0x1FFE]), turn(data[0x1FFF])]);
        let first = turn(data[usize::from(at & 0x1FFF)]);
        (at >= 0xE000, matches!(first, 0x78 | 0xD4 | 0xD8 | 0xEA))
    };
    let (straight, turned) = (start(|b| b), start(u8::reverse_bits));
    turned.0 && (!straight.0 || !straight.1 && turned.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card whose banks say which they are.
    fn numbered(count: usize) -> Card {
        let mut data: Vec<u8> = (0..count).flat_map(|i| [i as u8; BANK]).collect();
        data[0x1FFF] = 0xE0;
        Card::new(&data).unwrap()
    }

    #[test]
    fn banks_come_round_again() {
        let bank = |c: &Card, i: u32| c.read(i << 13);
        let c = numbered(32);
        assert_eq!((bank(&c, 31), bank(&c, 32), bank(&c, 127)), (31, 0, 31));
        let c = numbered(48);
        assert_eq!(
            [31, 32, 63, 64, 80].map(|i| bank(&c, i)),
            [31, 0, 31, 32, 32]
        );
        let c = numbered(96);
        assert_eq!([63, 64, 95, 96].map(|i| bank(&c, i)), [63, 64, 95, 64]);
        let mut c = numbered(320);
        assert_eq!([63, 64].map(|i| bank(&c, i)), [63, 64]);
        c.write(0x1FF2, 0);
        assert_eq!([63, 64, 65].map(|i| bank(&c, i)), [63, 192, 193]);
        assert!(Card::new(&[]).is_none());
    }

    #[test]
    fn populous_has_memory() {
        let mut data = vec![0xFF; 64 * BANK];
        data[0x1F26..0x1F2E].copy_from_slice(b"POPULOUS");
        let mut c = Card::new(&data).unwrap();
        c.write(0x3F << 13, 1);
        c.write(0x41 << 13, 2);
        assert_eq!(
            [0x3F, 0x40, 0x41, 0x45].map(|i| c.read(i << 13)),
            [0xFF, 0, 2, 2]
        );
        c.reset();
        assert_eq!(c.read(0x41 << 13), 0);
    }

    #[test]
    fn an_american_card_is_turned_round() {
        let mut data = vec![0x01; BANK];
        data[0x1FFF] = 0x07;
        assert_eq!(Card::new(&data).unwrap().read(0), 0x80);
        // From 0xE7E7 either way, where only one starts with SEI.
        data[0x1FFE..0x2000].fill(0xE7);
        assert_eq!(Card::new(&data).unwrap().read(0), 0x01);
        data[0x07E7] = 0x78_u8.reverse_bits();
        assert_eq!(Card::new(&data).unwrap().read(0), 0x80);
    }
}
