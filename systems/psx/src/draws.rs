//! What the software GPU drew, recorded for the hardware renderer to draw
//! again at a higher resolution (docs/systems/psx/plan.md, step 7).
//!
//! The software GPU stays the machine: its VRAM is what everything else
//! reads. Recording keeps what the renderer needs to draw the same pixels,
//! worked out as the software rasterizer works them out, so at 1× the two
//! agree: a triangle's color and texture coordinates as the planes it
//! evaluates (a base at one vertex and steps a pixel right and down, 12
//! bits of fraction), a rectangle's texture origin and direction, a line's
//! pixels, and the pixels fills, uploads and copies left.

/// How a primitive's pixels are colored and where they may go, as the
/// software GPU had it when it drew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawState {
    /// The drawing area: left, top, right and bottom, inclusive.
    pub area: [u16; 4],
    pub texture: Option<TextureState>,
    /// Texels as they are, not tinted by the color.
    pub raw: bool,
    /// Semi-transparency mode (0 to 3).
    pub semi: Option<u8>,
    pub dither: bool,
    /// GP0(E6): set the mask bit on drawn pixels; skip pixels that have it.
    pub force_mask: bool,
    pub check_mask: bool,
    /// In 480i, the parity of the lines drawing leaves alone.
    pub skip: Option<u8>,
}

/// A texture as the GPU reads it, from VRAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureState {
    /// The page's corner, in halfwords.
    pub page_x: u16,
    pub page_y: u16,
    /// 0 for 4-bit, 1 for 8-bit, 2 or 3 for 15-bit.
    pub depth: u8,
    /// The palette's start, in halfwords (4- and 8-bit).
    pub clut_x: u16,
    pub clut_y: u16,
    /// GP0(E2): mask x and y, offset x and y, in 8-texel units.
    pub window: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Draw {
    /// VRAM as a fill, an upload or a copy left it: a rectangle, never
    /// past VRAM's edges, row by row.
    Pixels { x: u16, y: u16, w: u16, h: u16, data: Vec<u16> },
    /// A triangle as the rasterizer draws it: pixel `(x, y)` is in it as
    /// the point `(x, y)` is (the right and bottom edges left out); its
    /// color (red, green, blue) and texture coordinates (u, v) are
    /// `(base + dx * (x - core.x) + dy * (y - core.y)) >> 12`, each cut to
    /// 8 bits.
    ///
    /// With PGXP, `fine` has its corners as the GTE projected them, for
    /// the renderer to draw it there instead.
    Triangle { v: [[i32; 2]; 3], core: [i32; 2], base: [i32; 5], slopes: [[i32; 2]; 5], state: DrawState, fine: Option<Box<FineCorners>> },
    /// A rectangle: texel `u + (x - x0)` across (less, flipped), and the
    /// same down; one color. A line is its pixels as 1×1 rectangles.
    Rect { x: i32, y: i32, w: i32, h: i32, u: u8, v: u8, flip_x: bool, flip_y: bool, color: [u8; 3], state: DrawState },
    /// With PGXP, a line one of whose ends the GTE projected, instead of its
    /// pixels: its ends finer (1/65536 of a pixel, the drawing offset
    /// added), and their colors.
    Line { v: [[i32; 2]; 2], colors: [[u8; 3]; 2], state: DrawState },
}

/// A triangle's corners finer than whole pixels (PGXP), in 1/65536 of a
/// pixel with the drawing offset added; a corner the GTE didn't project
/// (or one changed since) is at its whole pixel. With each corner's color
/// and texture coordinates (red, green, blue, u, v), the renderer fits the
/// triangle's planes to these corners. `z` is each corner's depth as the
/// GTE had it (SZ in 1/4096), 0 for one it didn't project: with all three,
/// the renderer draws the texture in perspective.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FineCorners {
    pub v: [[i32; 2]; 3],
    pub z: [i32; 3],
    pub values: [[i32; 5]; 3],
}

/// The list, kept while a hardware renderer wants it.
#[derive(Debug, Default)]
pub struct Recording {
    pub draws: Vec<Draw>,
    /// The renderer's VRAM must be filled from the software one first
    /// (recording just started, a state was loaded, the machine reset).
    pub full: bool,
}

/// The picture the display shows, as `Gpu::display` makes it: `width` by
/// `height` (twice the lines in 480i), the TV's lines from `first`, and
/// VRAM from `(x, y)` on the lines from `top` to `bottom`, `lines` rows of
/// VRAM a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayInfo {
    pub width: u32,
    pub height: u32,
    pub x: u32,
    pub y: u32,
    pub first: u32,
    pub top: u32,
    pub bottom: u32,
    pub lines: u32,
    /// 24-bit color.
    pub deep: bool,
    pub disabled: bool,
    /// In 480i, while drawing leaves out the field the TV shows: the
    /// parity of the VRAM rows drawn last, the newer field. The other
    /// field's lines are a frame older, so where the newer one moved they're
    /// filled from its lines above and below (see `Gpu::display`).
    pub fresh: Option<u32>,
}

/// What frames left for the hardware renderer (`System::hardware_video`):
/// the list, a copy of VRAM to start over from (empty when it needn't),
/// the display, and the scale the `resolution` setting asks for.
#[derive(Debug)]
pub struct Frame {
    pub recording: Recording,
    pub vram: Vec<u16>,
    pub display: DisplayInfo,
    pub scale: u32,
    /// How it dithers (the `dithering` setting).
    pub colors: Colors,
    /// With PGXP, textures drawn in perspective from the corners' depths
    /// (the `perspective` setting).
    pub perspective: bool,
    /// The renderer couldn't draw without VRAM (it's new): send it next.
    pub wants_vram: bool,
}

/// How the hardware renderer dithers, above all at 2× and up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Colors {
    /// By the PS1's pixel, as the console: at 4×, each dot 4×4.
    #[default]
    Console,
    /// By the picture's pixel: the same pattern, finer.
    Fine,
    /// None, and the colors kept in 8 bits ("true color").
    True,
}
