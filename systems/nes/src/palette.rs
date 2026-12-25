//! The NES's colors, worked out from the 2C02's NTSC signal.
//!
//! The PPU doesn't output RGB. Each of its 64 colors is a square wave
//! between two voltages, with a phase that sets the hue, and a TV decodes
//! that. This module models that decoding (voltages and method from the
//! NESdev wiki's "NTSC video" page), so the palette isn't copied from
//! anyone's table, and the color emphasis bits come out right too.

/// Signal voltages relative to sync: the low and high levels of the
/// square wave for each of the four luma levels, black and white.
const LOW: [f32; 4] = [0.350, 0.518, 0.962, 1.550];
const HIGH: [f32; 4] = [1.094, 1.506, 1.962, 1.962];
const BLACK: f32 = 0.518;
const WHITE: f32 = 1.962;
/// How much an emphasis bit dims the phases it covers.
const ATTENUATION: f32 = 0.746;

/// The decoder's hue rotation in twelfths of a color cycle, picked so
/// color 6 decodes red, 0xA green and 2 blue, as on a TV with its tint
/// knob centered.
const HUE: f32 = 4.0;
const SATURATION: f32 = 1.0;

fn in_phase(color: usize, phase: usize) -> bool {
    (color + phase) % 12 < 6
}

/// One color, from its 9-bit index: emphasis (3 bits), luma (2), hue (4).
fn decode(index: usize) -> [u8; 4] {
    decode_with(index, HUE)
}

fn decode_with(index: usize, hue_shift: f32) -> [u8; 4] {
    let hue = index & 0x0F;
    let level = if hue > 13 { 1 } else { (index >> 4) & 3 };
    let emphasis = index >> 6;
    let mut low = LOW[level];
    let mut high = HIGH[level];
    if hue == 0 {
        low = high;
    }
    if hue > 12 {
        high = low;
    }
    let (mut y, mut i, mut q) = (0.0f32, 0.0f32, 0.0f32);
    for phase in 0..12 {
        let mut signal = if in_phase(hue, phase) { high } else { low };
        // Red, green and blue emphasis dim the phases of colors C, 4 and 8.
        let dim = (emphasis & 1 != 0 && in_phase(0x0C, phase))
            || (emphasis & 2 != 0 && in_phase(0x04, phase))
            || (emphasis & 4 != 0 && in_phase(0x08, phase));
        if dim && hue < 0x0E {
            signal *= ATTENUATION;
        }
        let level = (signal - BLACK) / (WHITE - BLACK);
        let angle = std::f32::consts::PI * (phase as f32 + hue_shift) / 6.0;
        y += level;
        i += level * angle.cos();
        q += level * angle.sin();
    }
    y /= 12.0;
    i = i / 6.0 * SATURATION;
    q = q / 6.0 * SATURATION;
    let r = y + 0.956 * i + 0.621 * q;
    let g = y - 0.272 * i - 0.647 * q;
    let b = y - 1.106 * i + 1.703 * q;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(r), byte(g), byte(b), 0xFF]
}

/// All 512 colors: 64 for each of the 8 emphasis settings.
pub fn generate() -> Box<[[u8; 4]; 512]> {
    let mut out = Box::new([[0u8; 4]; 512]);
    for (index, color) in out.iter_mut().enumerate() {
        *color = decode(index);
    }
    out
}

/// The same for the arcade's PPUs, which do output RGB: `colors` with three
/// bits of each. Emphasis turns a channel all the way up.
pub fn arcade(colors: &[u16; 64]) -> Box<[[u8; 4]; 512]> {
    let mut out = Box::new([[0xFF; 4]; 512]);
    for (index, color) in out.iter_mut().enumerate() {
        for (channel, v) in color[..3].iter_mut().enumerate() {
            if index >> 6 & 1 << channel == 0 {
                let level = colors[index & 0x3F] >> (6 - 3 * channel) & 7;
                *v = (level * 255 / 7) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grays_black_and_white() {
        let p = generate();
        assert_eq!(p[0x0F], [0, 0, 0, 255]);
        assert_eq!(p[0x30], [255, 255, 255, 255]);
        let [r, g, b, _] = p[0x00];
        assert!(r == g && g == b && (80..120).contains(&r), "{:?}", p[0x00]);
    }

    #[test]
    fn hues_land_where_games_expect() {
        let p = generate();
        let [r, g, b, _] = p[0x16];
        assert!(r > 2 * g && r > 2 * b, "0x16 is red: {:?}", p[0x16]);
        let [r, g, b, _] = p[0x1A];
        assert!(g > r && g > b, "0x1A is green: {:?}", p[0x1A]);
        let [r, g, b, _] = p[0x12];
        assert!(b > r && b > g, "0x12 is blue: {:?}", p[0x12]);
    }

    #[test]
    fn emphasis_dims_the_other_colors() {
        let p = generate();
        // Red emphasis on white: green and blue drop more than red.
        let [r, g, b, _] = p[0x40 | 0x30];
        assert!(r > g && r > b, "{:?}", p[0x70]);
    }
}
