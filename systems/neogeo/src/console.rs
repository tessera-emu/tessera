//! The arcade board with a cartridge in, as a frontend runs it.

use std::time::{SystemTime, UNIX_EPOCH};

use tessera_core::{
    BiosFile, Button, Framebuffer, InputState, MemoryRegion, StateError, StateReader, StateWriter,
    System, SystemInfo,
};
use tessera_cpu::m68k;

use crate::bios::Bios;
use crate::board::{Board, Pressed};
use crate::cart::{Cart, LoadError};
use crate::video::{HEIGHT, WIDTH};
use crate::{BIOS, INFO};

pub struct NeoGeo {
    cpu: m68k::Cpu,
    /// Nothing until there's a BIOS: the cartridge waits beside it.
    board: Option<Board>,
    cart: Option<Cart>,
    blank: Framebuffer,
    resets: u32,
}

impl NeoGeo {
    /// With a cartridge, a `.neo` file's image.
    pub fn new(image: Vec<u8>) -> Result<NeoGeo, LoadError> {
        Ok(NeoGeo {
            cpu: m68k::Cpu::default(),
            board: None,
            cart: Some(Cart::new(image)?),
            blank: Framebuffer::new(WIDTH, HEIGHT),
            resets: 0,
        })
    }

    /// Put a BIOS in, and switch the power on.
    pub fn set_bios(&mut self, bios: Bios) {
        let cart = match self.board.take() {
            Some(board) => board.wires.cart,
            None => self.cart.take().expect("the cartridge waits for the board"),
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        self.board = Some(Board::new(cart, bios, now.map_or(0, |d| d.as_secs())));
        self.press_reset();
    }

    fn press_reset(&mut self) {
        if let Some(board) = &mut self.board {
            board.reset();
            self.cpu.reset(board);
        }
    }

    /// How often the watchdog has started the board over.
    pub fn resets(&self) -> u32 {
        self.resets
    }
}

fn pressed(inputs: &[Option<InputState>]) -> Pressed {
    let mut all = Pressed::default();
    for (player, input) in inputs.iter().take(2).enumerate() {
        let Some(input) = input else { continue };
        let on = |button: Button, bit: usize| u8::from(input.is_pressed(button)) << bit;
        use Button::{Down, East, Left, North, Right, Select, South, Start, Up, West};
        all.pads[player] = [Up, Down, Left, Right, South, East, West, North]
            .into_iter()
            .enumerate()
            .fold(0, |pad, (bit, button)| pad | on(button, bit));
        all.starts |= on(Start, player * 2);
        all.coins |= on(Select, player);
    }
    all
}

impl System for NeoGeo {
    fn info(&self) -> SystemInfo {
        INFO
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        let Some(board) = &mut self.board else { return };
        board.wires.pressed = pressed(inputs);
        board.wires.video.ended = false;
        while !board.wires.video.ended {
            let level = board.interrupt();
            if level != 0 {
                self.cpu.interrupt(board, level);
            }
            self.cpu.step(board);
            if board.left_alone() {
                self.resets += 1;
                board.reset();
                self.cpu.reset(board);
            }
        }
        board.run_z80();
    }

    fn framebuffer(&self) -> &Framebuffer {
        self.board
            .as_ref()
            .map_or(&self.blank, |b| &b.wires.video.picture)
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        if let Some(board) = &mut self.board {
            out.append(&mut board.wires.ym.out);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        let Some(board) = &self.board else { return };
        w.section(*b"NGEO", 1);
        self.cpu.save_state(w);
        board.z80.save_state(w);
        board.wires.save_state(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let Some(board) = &mut self.board else {
            return Err(StateError::NotYet);
        };
        r.section(*b"NGEO")?;
        self.cpu = m68k::Cpu::load_state(r)?;
        board.z80 = tessera_cpu::z80::Cpu::load_state(r)?;
        board.wires.load_state(r)
    }

    fn reset(&mut self) {
        if let Some(board) = &self.board {
            let kept = (board.wires.backup.clone(), board.wires.card.clone());
            let bios = board.wires.bios.clone();
            self.cpu = m68k::Cpu::default();
            self.set_bios(bios);
            if let Some(board) = &mut self.board {
                (board.wires.backup, board.wires.card) = kept;
            }
        }
    }

    fn diagnostics(&self) -> Vec<String> {
        vec![format!(
            "the 68000 is at {:06X}; the watchdog started the board over {} times",
            self.cpu.pc, self.resets
        )]
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        let region = |id, name, size, guest_base| MemoryRegion {
            id,
            name,
            size,
            guest_base,
            writable: true,
        };
        vec![
            region("ram", "Work RAM", 0x1_0000, 0x10_0000),
            region("backup", "Backup RAM", 0x1_0000, 0xD0_0000),
            region("sound", "Sound RAM", 0x800, 0xF800),
            // Words, high byte first.
            MemoryRegion {
                writable: false,
                ..region("vram", "Video memory", 0x8800 * 2, 0)
            },
        ]
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let Some(Board { wires, .. }) = &self.board else {
            return false;
        };
        let memory = match region {
            "ram" => &wires.ram[..],
            "backup" => &wires.backup[..],
            "sound" => &wires.sound_ram[..],
            "vram" => {
                let words = &wires.video.memory;
                let Some(end) = offset
                    .checked_add(buf.len())
                    .filter(|e| *e <= words.len() * 2)
                else {
                    return false;
                };
                for (at, byte) in (offset..end).zip(buf) {
                    *byte = words[at / 2].to_be_bytes()[at % 2];
                }
                return true;
            }
            _ => return false,
        };
        let from = offset
            .checked_add(buf.len())
            .and_then(|end| memory.get(offset..end));
        from.map(|from| buf.copy_from_slice(from)).is_some()
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        let Some(Board { wires, .. }) = &mut self.board else {
            return false;
        };
        let memory = match region {
            "ram" => &mut wires.ram[..],
            "backup" => &mut wires.backup[..],
            "sound" => &mut wires.sound_ram[..],
            _ => return false,
        };
        let to = offset
            .checked_add(data.len())
            .and_then(|end| memory.get_mut(offset..end));
        to.map(|to| to.copy_from_slice(data)).is_some()
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        BIOS
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        if file_name != BIOS[0].file_name {
            return Err(format!(
                "{file_name} is not a firmware file for this system"
            ));
        }
        self.set_bios(Bios::from_zip(data)?);
        Ok(())
    }

    fn missing_firmware(&self) -> Option<&'static str> {
        self.board
            .is_none()
            .then_some("the arcade BIOS (neogeo.zip)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cart::tests::neo;

    /// A BIOS of a program from $C00100, and a sound program.
    fn bios(program: &[u16], sound: &[u8]) -> Bios {
        let mut main = vec![0; 0x2_0000];
        let mut at = |addr: usize, words: &[u16]| {
            for (i, w) in words.iter().enumerate() {
                main[addr + i * 2..addr + i * 2 + 2].copy_from_slice(&w.to_be_bytes());
            }
        };
        at(0, &[0x0010, 0xF300, 0x00C0, 0x0100]);
        at(0x100, program);
        let mut sound = sound.to_vec();
        sound.resize(0x2_0000, 0);
        Bios {
            main,
            text: vec![0; 0x2_0000],
            shrink: Vec::new(),
            sound,
        }
    }

    fn console(program: &[u16], sound: &[u8]) -> NeoGeo {
        let mut console = NeoGeo::new(neo(&[0; 0x200], &[0; 0x100])).unwrap();
        assert!(console.missing_firmware().is_some());
        console.set_bios(bios(program, sound));
        console
    }

    #[test]
    fn the_processors_talk() {
        // move.b #$42,$320000, then move.b $320000,$100000 for
        // ever, seeing to the watchdog.
        let program = [
            0x13FC, 0x0042, 0x0032, 0x0000, 0x13F9, 0x0032, 0x0000, 0x0010, 0x0000, 0x13C0, 0x0030,
            0x0001, 0x60EE,
        ];
        // out (8),a; jr $; and at $66: in a,(0); inc a; out (12),a; retn.
        let mut sound = vec![0xD3, 8, 0x18, 0xFE];
        sound.resize(0x66, 0);
        sound.extend([0xDB, 0, 0x3C, 0xD3, 12, 0xED, 0x45]);
        let mut console = console(&program, &sound);
        console.run_frame(&InputState::default());
        let mut got = [0];
        assert!(console.read_memory("ram", 0, &mut got));
        assert_eq!((got[0], console.resets()), (0x43, 0));
        // And the same again from a state.
        let mut w = StateWriter::new();
        console.save_state(&mut w);
        let state = w.into_bytes();
        console.run_frame(&InputState::default());
        let mut later = StateWriter::new();
        console.save_state(&mut later);
        console.load_state(&mut StateReader::new(&state)).unwrap();
        console.run_frame(&InputState::default());
        let mut again = StateWriter::new();
        console.save_state(&mut again);
        assert!(later.into_bytes() == again.into_bytes());
    }

    #[test]
    fn a_program_that_hangs_starts_over() {
        // addq.b #1,$100000, then bra to itself.
        let mut console = console(&[0x5239, 0x0010, 0x0000, 0x60FE], &[0x18, 0xFE]);
        (0..20).for_each(|_| console.run_frame(&InputState::default()));
        let mut got = [0];
        console.read_memory("ram", 0, &mut got);
        assert_eq!((got[0], console.resets()), (3, 2));
    }
}
