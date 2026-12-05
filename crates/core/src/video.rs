/// A finished frame in RGBA8 (bytes ordered R, G, B, A), row-major, no padding.
///
/// Software-rendered systems write here directly. Later GPU-emulated systems
/// (PS2 onward) will render straight into Vulkan images instead and expose
/// them through a separate path in `tessera-gpu`.
#[derive(Debug, Clone)]
pub struct Framebuffer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Framebuffer {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, pixels: vec![0; (width * height * 4) as usize] }
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        let i = ((y * self.width + x) * 4) as usize;
        self.pixels[i..i + 4].copy_from_slice(&rgba);
    }
}
