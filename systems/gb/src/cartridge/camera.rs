//! Game Boy Camera (Pocket Camera): an MBC3-like controller with 128 KiB of
//! RAM and an M64282FP sensor behind registers at bank 0x10 (Pan Docs,
//! "Game Boy Camera", whose sample code the image pipeline follows).
//!
//! What the sensor sees is a picture the player picks (`camera.png` in the
//! firmware folder) or, without one, a built-in test picture.

use std::sync::Arc;

use tessera_core::{StateError, StateReader, StateWriter};

/// The sensor's picture: 128 pixels wide, 112 used rows plus 8 the
/// controller skips.
pub const SENSOR_W: usize = 128;
pub const SENSOR_H: usize = 120;
const EXTRA_LINES: usize = SENSOR_H - 112;

#[derive(Debug, Clone)]
pub struct Camera {
    pub rom_bank: u8,
    /// 0x00-0x0F a RAM bank; bit 4 the camera registers.
    pub ram_bank: u8,
    pub ram_writable: bool,
    regs: [u8; 0x36],
    /// The registers a capture started with.
    capture_regs: [u8; 0x36],
    capturing: bool,
    /// T-cycles left in the current (or paused) capture.
    cycles_left: u64,
    picture: Arc<[u8]>,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            rom_bank: 1,
            ram_bank: 0,
            ram_writable: false,
            regs: [0; 0x36],
            capture_regs: [0; 0x36],
            capturing: false,
            cycles_left: 0,
            picture: test_picture(),
        }
    }
}

/// A built-in picture for when there's no `camera.png`: a sun over hills
/// against a sky that darkens upwards.
fn test_picture() -> Arc<[u8]> {
    let mut p = vec![0u8; SENSOR_W * SENSOR_H];
    for y in 0..SENSOR_H {
        for x in 0..SENSOR_W {
            let (fx, fy) = (x as f32, y as f32);
            let sky = 90.0 + fy * 1.2;
            let hill = 84.0 + 14.0 * (fx / 18.0).sin() + 8.0 * (fx / 7.0).cos();
            let sun = ((fx - 88.0).powi(2) + (fy - 36.0).powi(2)).sqrt();
            let v = if fy > hill {
                60.0 - (fy - hill) * 0.6
            } else if sun < 16.0 {
                250.0
            } else {
                sky + 40.0 / (1.0 + (sun - 16.0) / 6.0)
            };
            p[y * SENSOR_W + x] = v.clamp(0.0, 255.0) as u8;
        }
    }
    p.into()
}

/// Fit any grayscale picture to the sensor: scaled to cover it, centered,
/// averaging the source pixels under each sensor pixel.
pub fn fit_picture(gray: &[u8], width: usize, height: usize) -> Vec<u8> {
    let scale = (width as f32 / SENSOR_W as f32).min(height as f32 / SENSOR_H as f32);
    let (x0, y0) = (
        (width as f32 - SENSOR_W as f32 * scale) / 2.0,
        (height as f32 - SENSOR_H as f32 * scale) / 2.0,
    );
    let mut out = vec![0u8; SENSOR_W * SENSOR_H];
    for y in 0..SENSOR_H {
        for x in 0..SENSOR_W {
            let (sx0, sy0) = (
                (x0 + x as f32 * scale) as usize,
                (y0 + y as f32 * scale) as usize,
            );
            let (sx1, sy1) = (
                ((x0 + (x + 1) as f32 * scale) as usize).clamp(sx0 + 1, width),
                ((y0 + (y + 1) as f32 * scale) as usize).clamp(sy0 + 1, height),
            );
            let (mut sum, mut n) = (0u32, 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    sum += gray[sy * width + sx] as u32;
                    n += 1;
                }
            }
            out[y * SENSOR_W + x] = (sum / n.max(1)) as u8;
        }
    }
    out
}

impl Camera {
    pub fn set_picture(&mut self, picture: Vec<u8>) {
        if picture.len() == SENSOR_W * SENSOR_H {
            self.picture = picture.into();
        }
    }

    pub fn write_register(&mut self, addr: u16, value: u8) {
        match addr {
            0x0000..=0x1FFF => self.ram_writable = value & 0x0F == 0x0A,
            0x2000..=0x3FFF => self.rom_bank = value & 0x3F,
            0x4000..=0x5FFF => self.ram_bank = value & 0x1F,
            _ => {}
        }
    }

    /// The camera registers are selected rather than RAM.
    pub fn registers_selected(&self) -> bool {
        self.ram_bank & 0x10 != 0
    }

    /// RAM reads as 0 while the camera is capturing.
    pub fn ram_blocked(&self) -> bool {
        self.capturing
    }

    pub fn read_io(&self, addr: u16) -> u8 {
        match (addr - 0xA000) & 0x7F {
            0 => self.regs[0] & 0x07 | self.capturing as u8,
            _ => 0x00,
        }
    }

    pub fn write_io(&mut self, addr: u16, value: u8) {
        let reg = ((addr - 0xA000) & 0x7F) as usize;
        if reg != 0 {
            if reg < self.regs.len() {
                self.regs[reg] = value;
            }
            return;
        }
        self.regs[0] = value & 0x06;
        if value & 1 == 0 {
            // Stops a capture; starting again carries on with its settings.
            self.capturing = false;
        } else if !self.capturing {
            if self.cycles_left == 0 {
                self.capture_regs = self.regs;
                self.capture_regs[0] = value & 0x07;
                let n = if self.regs[1] & 0x80 != 0 { 0 } else { 512 };
                let exposure = (self.regs[2] as u64) << 8 | self.regs[3] as u64;
                // Pan Docs gives the time in M-cycles.
                self.cycles_left = 4 * (32446 + n + 16 * exposure);
            }
            self.capturing = true;
        }
    }

    /// Runs the capture; when it ends, the picture lands in RAM bank 0.
    pub fn tick(&mut self, cycles: u64, ram: &mut [u8]) {
        if !self.capturing {
            return;
        }
        if cycles < self.cycles_left {
            self.cycles_left -= cycles;
            return;
        }
        self.cycles_left = 0;
        self.capturing = false;
        let tiles = self.take_picture();
        if ram.len() >= 0x100 + tiles.len() {
            ram[0x100..0x100 + tiles.len()].copy_from_slice(&tiles);
        }
    }

    /// The sensor and controller pipeline: exposure, edge filtering, then the
    /// 4x4 threshold matrix into 2-bit tiles.
    fn take_picture(&self) -> Vec<u8> {
        let regs = &self.capture_regs;
        let (p_bits, m_bits) = match (regs[0] >> 1) & 3 {
            0 => (0, 1),
            1 => (1, 0),
            _ => (1, 2),
        };
        let n_bit = (regs[1] >> 7) as u32;
        let vh = ((regs[1] >> 5) & 3) as u32;
        let exposure = ((regs[2] as i32) << 8) | regs[3] as i32;
        const EDGE_RATIO: [f32; 8] = [0.50, 0.75, 1.00, 1.25, 2.00, 3.00, 4.00, 5.00];
        let alpha = EDGE_RATIO[((regs[4] & 0x70) >> 4) as usize];
        let e3 = (regs[4] >> 7) as u32;
        let invert = regs[4] & 0x08 != 0;

        let at = |x: usize, y: usize| y * SENSOR_W + x;
        let mut buf: Vec<i32> = self
            .picture
            .iter()
            .map(|&v| {
                let v = v as i32 * exposure / 0x0300;
                let v = (128 + (v - 128) / 8).clamp(0, 255);
                let v = if invert { 255 - v } else { v };
                v - 128
            })
            .collect();

        let one_d = |src: &[i32], dst: &mut [i32]| {
            for y in 0..SENSOR_H {
                for x in 0..SENSOR_W {
                    let px = src[at(x, y)];
                    let ms = src[at(x, (y + 1).min(SENSOR_H - 1))];
                    let mut v = 0;
                    if p_bits & 1 != 0 {
                        v += px;
                    }
                    if p_bits & 2 != 0 {
                        v += ms;
                    }
                    if m_bits & 1 != 0 {
                        v -= px;
                    }
                    if m_bits & 2 != 0 {
                        v -= ms;
                    }
                    dst[at(x, y)] = v.clamp(-128, 127);
                }
            }
        };
        let mut temp = buf.clone();
        match (n_bit << 3) | (vh << 1) | e3 {
            0x0 => one_d(&temp, &mut buf),
            0x2 => {
                for y in 0..SENSOR_H {
                    for x in 0..SENSOR_W {
                        let mw = buf[at(x.saturating_sub(1), y)];
                        let me = buf[at((x + 1).min(SENSOR_W - 1), y)];
                        let px = buf[at(x, y)];
                        temp[at(x, y)] =
                            ((px as f32 + (2 * px - mw - me) as f32 * alpha) as i32).clamp(0, 255);
                    }
                }
                one_d(&temp, &mut buf);
            }
            0xE => {
                for y in 0..SENSOR_H {
                    for x in 0..SENSOR_W {
                        let ms = buf[at(x, (y + 1).min(SENSOR_H - 1))];
                        let mn = buf[at(x, y.saturating_sub(1))];
                        let mw = buf[at(x.saturating_sub(1), y)];
                        let me = buf[at((x + 1).min(SENSOR_W - 1), y)];
                        let px = buf[at(x, y)];
                        temp[at(x, y)] = ((px as f32 + (4 * px - mw - me - mn - ms) as f32 * alpha)
                            as i32)
                            .clamp(-128, 127);
                    }
                }
                buf = temp;
            }
            // Always one shade on hardware.
            0x1 => buf.fill(0),
            _ => {}
        }

        let mut tiles = vec![0u8; 14 * 16 * 16];
        for y in 0..112 {
            for x in 0..SENSOR_W {
                let v = (buf[at(x, y + EXTRA_LINES / 2)] + 128) as u32;
                let base = 6 + ((y & 3) * 4 + (x & 3)) * 3;
                let level = if v < regs[base] as u32 {
                    0
                } else if v < regs[base + 1] as u32 {
                    1
                } else if v < regs[base + 2] as u32 {
                    2
                } else {
                    3
                };
                let color = 3 - level;
                let tile = ((y >> 3) * 16 + (x >> 3)) * 16 + (y & 7) * 2;
                let bit = 1 << (7 - (x & 7));
                if color & 1 != 0 {
                    tiles[tile] |= bit;
                }
                if color & 2 != 0 {
                    tiles[tile + 1] |= bit;
                }
            }
        }
        tiles
    }

    pub fn save(&self, w: &mut StateWriter) {
        w.u8(self.rom_bank);
        w.u8(self.ram_bank);
        w.bool(self.ram_writable);
        w.bytes(&self.regs);
        w.bytes(&self.capture_regs);
        w.bool(self.capturing);
        w.u64(self.cycles_left);
    }

    pub fn load(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.rom_bank = r.u8()?;
        self.ram_bank = r.u8()?;
        self.ram_writable = r.bool()?;
        r.bytes_into(&mut self.regs)?;
        r.bytes_into(&mut self.capture_regs)?;
        self.capturing = r.bool()?;
        self.cycles_left = r.u64()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_takes_time_then_fills_ram() {
        let mut c = Camera::default();
        let mut ram = vec![0u8; 0x20000];
        c.write_register(0x4000, 0x10);
        assert!(c.registers_selected());
        // Exposure 0x0300; a matrix splitting the range into four levels.
        c.write_io(0xA002, 0x03);
        for i in 0..16 {
            c.write_io(0xA006 + i * 3, 0x70);
            c.write_io(0xA007 + i * 3, 0x80);
            c.write_io(0xA008 + i * 3, 0x90);
        }
        c.write_io(0xA000, 0x03);
        assert_eq!(c.read_io(0xA000) & 1, 1, "busy");
        assert!(c.ram_blocked());
        c.tick(1000, &mut ram);
        assert_eq!(c.read_io(0xA080) & 1, 1, "registers mirror every 0x80");
        c.tick(10_000_000, &mut ram);
        assert_eq!(c.read_io(0xA000) & 1, 0, "done");
        let picture = &ram[0x100..0x100 + 14 * 16 * 16];
        assert!(
            picture.iter().any(|&b| b != 0) && picture.iter().any(|&b| b != 0xFF),
            "a picture with detail"
        );
    }

    #[test]
    fn fits_any_picture() {
        let gray: Vec<u8> = (0..640 * 480).map(|i| (i % 640 / 3) as u8).collect();
        let fitted = fit_picture(&gray, 640, 480);
        assert_eq!(fitted.len(), SENSOR_W * SENSOR_H);
        assert!(
            fitted[0] < fitted[SENSOR_W - 1],
            "left to right gradient kept"
        );
    }
}
