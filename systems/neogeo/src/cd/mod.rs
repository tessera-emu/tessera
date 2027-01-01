//! The Neo Geo CD with a disc in, as a frontend runs it.

mod bios;
mod board;
mod drive;
#[cfg(test)]
mod tests;

use tessera_core::disc::Disc;
use tessera_core::{
    BiosFile, Framebuffer, InputState, MemoryRegion, SettingDef, StateError, StateReader,
    StateWriter, System, SystemInfo,
};
use tessera_cpu::m68k;

use crate::console::pressed;
use crate::video::{HEIGHT, WIDTH};
use crate::{CD_BIOS, CD_INFO, CD_SETTINGS};
use bios::{Kind, Shelf};
use board::{Board, Region};

/// How many pictures go by in the time of one while it loads, if the player
/// wants that.
const FASTER: u32 = 8;

pub struct NeoGeoCd {
    cpu: m68k::Cpu,
    /// Nothing until there's a BIOS: the disc waits beside it.
    board: Option<Board>,
    disc: Option<Box<dyn Disc>>,
    shelf: Shelf,
    kind: Kind,
    universe: bool,
    region: Region,
    faster: bool,
    hide_edges: bool,
    blank: Framebuffer,
    resets: u32,
}

impl NeoGeoCd {
    pub fn new(disc: Box<dyn Disc>) -> NeoGeoCd {
        NeoGeoCd {
            cpu: m68k::Cpu::default(),
            board: None,
            disc: Some(disc),
            shelf: Shelf::default(),
            kind: Kind::Cdz,
            universe: false,
            region: Region::Europe,
            faster: false,
            hide_edges: false,
            blank: Framebuffer::new(WIDTH, HEIGHT),
            resets: 0,
        }
    }

    /// Switch the power off and on, with the BIOS for the console chosen. The
    /// saves stay.
    fn power(&mut self) {
        let Some(bios) = self.shelf.bios(self.kind, self.universe).cloned() else {
            return;
        };
        let (disc, backup) = match self.board.take() {
            Some(Board { wires, .. }) => (wires.drive.eject(), Some(wires.backup)),
            None => (self.disc.take().expect("it waits for the board"), None),
        };
        let board = self.board.insert(Board::new(disc, bios, self.region));
        if let Some(backup) = backup {
            board.wires.backup = backup;
        }
        board.wires.video.hide_edges(self.hide_edges);
        self.cpu = m68k::Cpu::default();
        self.cpu.reset(board);
    }

    /// To the end of the next picture.
    fn run_picture(&mut self) {
        let Some(board) = &mut self.board else { return };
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

    fn memory(&self, region: &str) -> Option<&[u8]> {
        let wires = &self.board.as_ref()?.wires;
        Some(match region {
            "ram" => &wires.program,
            "backup" => &wires.backup[..],
            "sound" => &wires.sound_ram[..],
            "pcm" => &wires.pcm,
            "text" => &wires.text,
            _ => return None,
        })
    }

    fn memory_mut(&mut self, region: &str) -> Option<&mut [u8]> {
        let wires = &mut self.board.as_mut()?.wires;
        Some(match region {
            "ram" => &mut wires.program,
            "backup" => &mut wires.backup[..],
            "sound" => &mut wires.sound_ram[..],
            "pcm" => &mut wires.pcm,
            "text" => &mut wires.text,
            _ => return None,
        })
    }
}

impl System for NeoGeoCd {
    fn info(&self) -> SystemInfo {
        CD_INFO
    }

    fn run_frame(&mut self, input: &InputState) {
        self.run_frame_with(&[Some(*input)]);
    }

    fn run_frame_with(&mut self, inputs: &[Option<InputState>]) {
        if let Some(board) = &mut self.board {
            board.wires.pressed = pressed(inputs);
        }
        for _ in 0..FASTER {
            if let Some(board) = &mut self.board {
                board.wires.loads = false;
                // Only the last one is heard.
                board.wires.ym.out.clear();
            }
            self.run_picture();
            let loads = self.board.as_ref().is_some_and(|b| b.wires.loads);
            if !self.faster || !loads {
                break;
            }
        }
    }

    fn framebuffer(&self) -> &Framebuffer {
        let board = self.board.as_ref();
        board.map_or(&self.blank, |b| &b.wires.video.picture)
    }

    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        if let Some(board) = &mut self.board {
            out.append(&mut board.wires.ym.out);
        }
    }

    fn save_state(&self, w: &mut StateWriter) {
        let Some(board) = &self.board else { return };
        w.section(*b"NGCD", 1);
        w.u8(board.wires.bios.which());
        w.u8(board.wires.region as u8);
        self.cpu.save_state(w);
        board.z80.save_state(w);
        board.wires.save_state(w);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let Some(board) = &mut self.board else {
            return Err(StateError::NotYet);
        };
        let version = r.section(*b"NGCD")?;
        if version != 1 {
            let section = *b"NGCD";
            return Err(StateError::UnsupportedVersion { section, version });
        }
        // A game calls on the BIOS it started with.
        let (which, region) = (r.u8()?, r.u8()?);
        if which != board.wires.bios.which() {
            let bios = self.shelf.numbered(which).cloned();
            board.wires.bios = bios.ok_or(StateError::OtherBios)?;
        }
        board.wires.region = match region {
            0xF => Region::Japan,
            0xE => Region::America,
            _ => Region::Europe,
        };
        self.cpu = m68k::Cpu::load_state(r)?;
        board.z80 = tessera_cpu::z80::Cpu::load_state(r)?;
        board.wires.load_state(r)
    }

    fn reset(&mut self) {
        self.power();
    }

    fn battery_save(&self) -> Option<Vec<u8>> {
        Some(self.memory("backup")?.to_vec())
    }

    fn load_battery_save(&mut self, data: &[u8]) -> Result<(), String> {
        let backup = self.memory_mut("backup").ok_or("there's no BIOS yet")?;
        let size = backup.len();
        let data = data
            .get(..size)
            .ok_or("it's too short for a Neo Geo CD's memory")?;
        backup.copy_from_slice(data);
        Ok(())
    }

    fn settings(&self) -> &'static [SettingDef] {
        CD_SETTINGS
    }

    fn apply_setting(&mut self, key: &str, value: &str) -> Result<(), String> {
        let setting = CD_SETTINGS.iter().find(|s| s.key == key);
        setting
            .ok_or_else(|| format!("unknown setting {key:?}"))?
            .validate(value)?;
        let before = (self.kind, self.universe, self.region);
        match key {
            "console" => {
                self.universe = value == "universe";
                self.kind = match value {
                    "top" => Kind::Top,
                    "front" => Kind::Front,
                    _ => Kind::Cdz,
                };
            }
            "region" => {
                self.region = match value {
                    "america" => Region::America,
                    "japan" => Region::Japan,
                    _ => Region::Europe,
                }
            }
            "fast-loading" => self.faster = value == "true",
            _ => {
                self.hide_edges = value == "true";
                if let Some(board) = &mut self.board {
                    board.wires.video.hide_edges(self.hide_edges);
                }
            }
        }
        if (self.kind, self.universe, self.region) != before {
            self.power();
        }
        Ok(())
    }

    fn diagnostics(&self) -> Vec<String> {
        let Some(Board { wires, .. }) = &self.board else {
            return Vec::new();
        };
        vec![format!(
            "the 68000 is at {:06X}; the BIOS is {:?}{}; the watchdog started the console over {} times",
            self.cpu.pc,
            wires.bios.kind,
            if wires.bios.universe {
                "'s Universe"
            } else {
                ""
            },
            self.resets
        )]
    }

    fn memory_regions(&self) -> Vec<MemoryRegion> {
        [
            ("ram", "Program RAM", 0),
            ("backup", "Backup RAM", 0x80_0000),
            ("sound", "Sound RAM", 0),
            ("pcm", "Sample RAM", 0),
            ("text", "Text RAM", 0),
        ]
        .into_iter()
        .filter_map(|(id, name, guest_base)| {
            let size = self.memory(id)?.len();
            Some(MemoryRegion {
                id,
                name,
                size,
                guest_base,
                writable: true,
            })
        })
        .collect()
    }

    fn read_memory(&self, region: &str, offset: usize, buf: &mut [u8]) -> bool {
        let end = offset.checked_add(buf.len());
        let from = self
            .memory(region)
            .and_then(|memory| memory.get(offset..end?));
        from.map(|from| buf.copy_from_slice(from)).is_some()
    }

    fn write_memory(&mut self, region: &str, offset: usize, data: &[u8]) -> bool {
        let end = offset.checked_add(data.len());
        let to = self
            .memory_mut(region)
            .and_then(|memory| memory.get_mut(offset..end?));
        to.map(|to| to.copy_from_slice(data)).is_some()
    }

    fn bios_files(&self) -> &'static [BiosFile] {
        CD_BIOS
    }

    fn load_bios(&mut self, file_name: &str, data: &[u8]) -> Result<(), String> {
        if !CD_BIOS.iter().any(|b| b.file_name == file_name) {
            return Err(format!(
                "{file_name} is not a firmware file for this system"
            ));
        }
        self.shelf.add(data)?;
        self.power();
        Ok(())
    }

    fn missing_firmware(&self) -> Option<&'static str> {
        self.board
            .is_none()
            .then_some("the console's BIOS (neocdz.zip or neocd.zip)")
    }
}
