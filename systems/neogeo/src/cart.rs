//! A cartridge, from a `.neo` file's image: the program, the text tiles, the
//! sound program, the samples and the sprites, one after the other.

use std::fmt;
use std::ops::Range;

use tessera_core::{StateError, StateReader, StateWriter};

use crate::bios::swap;
use crate::guard::{self, Bank, Guard, TextBanks};
use crate::scramble::{Parts, in_parallel, unscramble};
use crate::video::arrange;
use crate::ym2610::Samples;
use crate::{NEO_HEADER, is_neo};

#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    NotNeo,
    /// The header says there's more than the file has.
    CutShort,
    NoProgram,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            LoadError::NotNeo => "this isn't a .neo file",
            LoadError::CutShort => "the file is cut short",
            LoadError::NoProgram => "the cartridge has no program",
        })
    }
}

impl std::error::Error for LoadError {}

/// The program's part that is always there, and how much of the rest shows
/// at once.
const WINDOW: usize = 0x10_0000;

pub struct Cart {
    image: Vec<u8>,
    /// SNK's number for the game.
    pub number: u32,
    program: Range<usize>,
    text: Range<usize>,
    sound: Range<usize>,
    samples: [Range<usize>; 2],
    sprites: Range<usize>,
    /// Where the program's window is.
    pub bank: u32,
    pub guard: Guard,
    pub text_banks: TextBanks,
}

/// Puts right what the board scrambles in `image`, a `.neo` file's but for
/// that. `false` if it can't be.
pub fn put_right(image: &mut [u8], board: &str) -> bool {
    let sizes = [4, 8, 12, 16, 24]
        .map(|field| u32::from_le_bytes(image[field..field + 4].try_into().unwrap()) as usize);
    let mut rest = &mut image[NEO_HEADER..];
    let [program, text, sound, samples, sprites] =
        sizes.map(|size| rest.split_off_mut(..size).unwrap_or_default());
    unscramble(
        board,
        Parts {
            program,
            text,
            sound,
            samples,
            sprites,
        },
    )
}

impl Cart {
    pub fn new(mut image: Vec<u8>) -> Result<Cart, LoadError> {
        if image.len() < NEO_HEADER || !is_neo(&image) {
            return Err(LoadError::NotNeo);
        }
        let mut at = NEO_HEADER;
        let mut area = |field: usize| {
            let size = u32::from_le_bytes(image[field..field + 4].try_into().unwrap());
            let start = at;
            at = at.saturating_add(size as usize);
            start..at
        };
        let (program, text, sound) = (area(4), area(8), area(12));
        let samples = [area(16), area(20)];
        let sprites = area(24);
        if at > image.len() {
            return Err(LoadError::CutShort);
        }
        if program.len() < 2 {
            return Err(LoadError::NoProgram);
        }
        let kind = guard::of(&image);
        // The chips have the program's words low byte first.
        swap(&mut image[program.clone()]);
        let tiles = image[sprites.clone()].as_chunks_mut::<128>().0;
        in_parallel(tiles, &|_, tiles| arrange(tiles.as_flattened_mut()));
        let (guard, text_banks) = kind;
        let mut cart = Cart {
            number: u32::from_le_bytes(image[40..44].try_into().unwrap()),
            image,
            program,
            text,
            sound,
            samples,
            sprites,
            bank: 0,
            guard,
            text_banks,
        };
        cart.select(0);
        Ok(cart)
    }

    fn program_word(&self, at: usize) -> u16 {
        let program = &self.image[self.program.clone()];
        let at = at % program.len() & !1;
        u16::from_be_bytes([program[at], program[at + 1]])
    }

    /// The first megabyte, at $000000.
    pub fn fixed(&self, addr: u32) -> u16 {
        self.program_word(addr as usize & (WINDOW - 1))
    }

    /// The window on the rest, at $200000.
    fn banked(&self, addr: u32) -> u16 {
        self.program_word(self.bank as usize + (addr as usize & (WINDOW - 1)))
    }

    /// What's at $200000: the window, or a chip's answer. `ram` is the
    /// 68000's.
    pub fn read(&mut self, addr: u32, ram: &[u8]) -> u16 {
        if let Guard::None = self.guard {
            return self.banked(addr);
        }
        let program = &self.image[self.program.clone()];
        let word = |at: u32| {
            let at = at as usize;
            u16::from_be_bytes([program[at], program[at + 1]])
        };
        let answer = self.guard.read(addr & !1, word, ram);
        answer.unwrap_or_else(|| self.banked(addr))
    }

    /// A word written there, or the half of it that `half` has.
    pub fn write(&mut self, addr: u32, value: u16, half: u16) {
        match self.guard.write(addr & !1, value, half) {
            Some(Bank::Number(bank)) => self.select(bank),
            Some(Bank::At(at)) => self.bank = at,
            None => {}
        }
        self.show_header();
    }

    fn show_header(&mut self) {
        if let Some(header) = self.guard.header() {
            self.image[self.program.clone()][0x100..0x104].copy_from_slice(&header);
        }
    }

    pub fn reset(&mut self) {
        self.select(0);
        self.guard.reset();
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u32(self.bank);
        self.guard.save_state(w);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.bank = r.u32()? & 0xFF_FFFE;
        self.guard.load_state(r)?;
        self.show_header();
        Ok(())
    }

    /// Move the window; a bank that isn't there is the first one.
    fn select(&mut self, bank: u8) {
        let at = WINDOW * (1 + usize::from(bank & 7));
        self.bank = match self.program.len() {
            ..=WINDOW => 0,
            len if at < len => at as u32,
            _ => WINDOW as u32,
        };
    }

    pub fn text(&self) -> &[u8] {
        &self.image[self.text.clone()]
    }

    /// The two sets, which are one in some.
    pub fn samples(&self) -> Samples<'_> {
        let [first, second] = self.samples.clone().map(|s| &self.image[s]);
        Samples(first, if second.is_empty() { first } else { second })
    }

    pub fn sprites(&self) -> &[u8] {
        &self.image[self.sprites.clone()]
    }

    pub fn sound(&self) -> &[u8] {
        &self.image[self.sound.clone()]
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A `.neo` file of a program and a sound program.
    pub fn neo(program: &[u8], sound: &[u8]) -> Vec<u8> {
        let mut image = vec![0; NEO_HEADER];
        image[..4].copy_from_slice(b"NEO\x01");
        image[4..8].copy_from_slice(&(program.len() as u32).to_le_bytes());
        image[12..16].copy_from_slice(&(sound.len() as u32).to_le_bytes());
        image.extend(program.as_chunks::<2>().0.iter().flat_map(|w| [w[1], w[0]]));
        image.extend(sound);
        image
    }

    #[test]
    fn the_window_moves_over_what_is_past_the_first_megabyte() {
        let mut program = vec![0; 3 << 20];
        for (i, mb) in program.chunks_mut(1 << 20).enumerate() {
            mb[1] = i as u8;
        }
        let mut cart = Cart::new(neo(&program, &[])).unwrap();
        assert_eq!((cart.fixed(0), cart.banked(0x20_0000)), (0, 1));
        cart.select(1);
        assert_eq!(cart.banked(0x20_0000), 2);
        cart.select(5);
        assert_eq!(cart.banked(0x20_0000), 1);
        // One of a megabyte or less shows it again.
        assert_eq!(
            Cart::new(neo(&program[1 << 20..2 << 20], &[]))
                .unwrap()
                .banked(0),
            1
        );
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let whole = neo(&[1, 2, 3, 4], &[5; 16]);
        let of = |image: &[u8]| Cart::new(image.to_vec()).err();
        assert_eq!(of(&whole), None);
        assert_eq!(of(&whole[..whole.len() - 1]), Some(LoadError::CutShort));
        assert_eq!(of(&whole[..100]), Some(LoadError::NotNeo));
        assert_eq!(of(&neo(&[], &[])), Some(LoadError::NoProgram));
    }
}
