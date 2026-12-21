//! The hardware renderer: what the software GPU drew (`draws.rs`) drawn
//! again on the GPU with wgpu, into a VRAM of its own at N× the PS1's, and
//! the picture taken from there (docs/systems/psx/plan.md, step 7).
//!
//! How it follows the software rasterizer:
//! - VRAM is an RGBA8 texture, 1024×512 times the scale. Colors are kept as
//!   the PS1's 5-bit steps (`c / 31`) and alpha is the mask bit, so a
//!   halfword reads back exactly.
//! - Geometry is moved half a pixel of the picture's: the GPU covers a
//!   pixel when its middle is inside, which is then the PS1's rule of its
//!   corner being inside, right and bottom edges left out on both. At N×
//!   each of the N×N pixels of a native one goes by its own corner, so a
//!   rectangle covers its native pixels' N×N whole.
//! - A triangle's colors and texture coordinates are the planes the
//!   software rasterizer evaluates, sent as its integers; at whole native
//!   pixels the shader gets the same values, and at N× it evaluates between
//!   them.
//! - With PGXP, a triangle the GTE projected is drawn at its finer corners,
//!   its planes fitted to them; with each corner's depth too, its texture
//!   is in perspective: q = 1 / depth, u·q and v·q are planes, and each
//!   sample's u and v are those divided by q. Colors stay planes, as the
//!   console's. A line with an end the GTE projected is a band a pixel
//!   across between its finer ends. Rectangles keep whole pixels.
//! - Each pixel's color is worked out as the software renderer's (texels
//!   through the palette, tint, dithering, 5-bit cut), the semi-transparent
//!   modes are blend modes, and the mask check is blending by the
//!   destination's alpha. B/2 + F/2 with the mask check isn't a blend mode:
//!   it draws without the check (rare).
//! - Textures are read from a copy of VRAM, brought up to date when a
//!   texture's page or palette was drawn over since the last copy.
//! - Fills, uploads and copies are the pixels they left, at 1× (an upload's
//!   pixel is N×N on the GPU).

use std::ops::Range;

use tessera_gpu::wgpu;

use crate::draws::{Colors, DisplayInfo, Draw, DrawState, FineCorners, Frame, Recording, TextureState};

const SHADER: &str = r#"
struct Prim { d: array<i32, 34> };
@group(0) @binding(0) var<uniform> u: vec4<u32>;
@group(0) @binding(1) var<storage, read> prims: array<Prim>;
@group(0) @binding(2) var readv: texture_2d<f32>;
@group(0) @binding(3) var staging: texture_2d<u32>;

struct VOut { @builtin(position) pos: vec4<f32>, @location(0) @interpolate(flat) prim: u32 };

@vertex fn vs(@location(0) p: vec2<f32>, @location(1) prim: u32) -> VOut {
    var o: VOut;
    o.pos = vec4(p.x / 512.0 - 1.0, 1.0 - p.y / 256.0, 0.0, 1.0);
    o.prim = prim;
    return o;
}

// A halfword of VRAM, from the copy textures are read from. A color is
// kept as c / 31; blending B/2 + F/2 leaves halves, which the PS1 cuts off,
// so a quarter step up and down to the whole (the 8 bits it's kept in are
// within a sixteenth of a step).
// In true color (u.y == 2) colors are kept as c / 255 instead, which the
// same 5-bit steps read back from as the top 5 bits.
fn raw_at(x: i32, y: i32) -> u32 {
    let s = i32(u.x);
    let c = textureLoad(readv, vec2<i32>((x & 1023) * s, (y & 511) * s), 0);
    var q = vec4<u32>(floor(c * vec4(31.0, 31.0, 31.0, 1.0) + vec4(0.25, 0.25, 0.25, 0.5)));
    if (u.y == 2u) {
        q = vec4(vec3<u32>(round(c.rgb * 255.0)) >> vec3(3u), q.a);
    }
    return q.r | (q.g << 5u) | (q.b << 10u) | (q.a << 15u);
}

// A 5-bit step as 8 bits, as the PS1's video out shows it.
fn wide(t: u32) -> i32 {
    return i32((t << 3u) | (t >> 2u));
}

fn cut(c: i32, dither: i32) -> u32 {
    return u32(clamp(c + dither, 0, 255) >> 3u);
}

@fragment fn fs(in: VOut) -> @location(0) vec4<f32> {
    var d = prims[in.prim].d;
    let flags = u32(d[0]);
    let s = f32(u.x);
    // The PS1's coordinates of this sample (its pixel's corner), and its
    // native pixel.
    let at = floor(in.pos.xy) / s;
    let np = vec2<i32>(floor(in.pos.xy / s));
    let fr = at - vec2<f32>(np);
    if ((flags & 0x800u) != 0u && u32(np.y & 1) == ((flags >> 12u) & 1u)) {
        discard;
    }
    var c: vec3<i32>;
    var uv: vec2<i32>;
    if ((flags & 3u) == 0u) {
        let ox = np.x - d[1];
        let oy = np.y - d[2];
        var vals: array<i32, 5>;
        for (var k = 0; k < 5; k++) {
            let dx = d[8 + k];
            let dy = d[13 + k];
            let native = d[3 + k] + dx * ox + dy * oy;
            var v = (native + i32(round(f32(dx) * fr.x + f32(dy) * fr.y))) >> 12u;
            // Between native pixels a texture coordinate stays within the
            // corners' (or the native pixel's own), so a triangle's edge
            // doesn't reach a texel outside its part of the texture. A
            // triangle at its finer corners (PGXP, 0x8000) stays within its
            // corners', and its colors within a byte.
            let fine = (flags & 0x8000u) != 0u;
            if (k >= 3) {
                // In perspective (0x10000): u·q or v·q over q, from float
                // planes measured from the same pixel (d[25..34]).
                if ((flags & 0x10000u) != 0u) {
                    let rel = at - vec2<f32>(f32(d[1]), f32(d[2]));
                    let q = bitcast<f32>(d[25]) + bitcast<f32>(d[26]) * rel.x + bitcast<f32>(d[27]) * rel.y;
                    let j = 28 + (k - 3) * 3;
                    let t = bitcast<f32>(d[j]) + bitcast<f32>(d[j + 1]) * rel.x + bitcast<f32>(d[j + 2]) * rel.y;
                    v = i32(floor(t / q + 0.5));
                }
                let lim = (d[24] >> (u32(k - 3) * 16u)) & 0xFFFF;
                let n = native >> 12u;
                if (fine) {
                    v = clamp(v, lim & 0xFF, lim >> 8u);
                } else {
                    v = clamp(v, min(n, lim & 0xFF), max(n, lim >> 8u));
                }
            } else if (fine) {
                v = clamp(v, 0, 255);
            }
            vals[k] = v & 0xFF;
        }
        c = vec3(vals[0], vals[1], vals[2]);
        uv = vec2(vals[3], vals[4]);
    } else {
        c = vec3(d[3], d[4], d[5]);
        var du = np.x - d[1];
        var dv = np.y - d[2];

        if ((flags & 0x2000u) != 0u) { du = -du; }
        if ((flags & 0x4000u) != 0u) { dv = -dv; }
        uv = vec2((d[6] + du) & 0xFF, (d[7] + dv) & 0xFF);
    }
    // Dithering: by the PS1's pixel (u.y == 0), by the picture's (1), or
    // none, the colors kept whole (2: true color).
    var dither = 0;
    if ((flags & 0x10u) != 0u && u.y != 2u) {
        var table = array<i32, 16>(-4, 0, -3, 1, 2, -2, 3, -1, -3, 1, -4, 0, 3, -1, 2, -2);
        var dp = np;
        if (u.y == 1u) { dp = vec2<i32>(floor(in.pos.xy)); }
        dither = table[(dp.y & 3) * 4 + (dp.x & 3)];
    }
    // The color in 8 bits, before the 5-bit cut.
    var wide_c: vec3<i32>;
    var out: u32;
    if ((flags & 4u) != 0u) {
        let w = u32(d[23]);
        let mx = w & 0x1Fu;
        let my = (w >> 5u) & 0x1Fu;
        let ofx = (w >> 10u) & 0x1Fu;
        let ofy = (w >> 15u) & 0x1Fu;
        let tu = (u32(uv.x) & ~(mx * 8u)) | ((ofx & mx) * 8u);
        let tv = (u32(uv.y) & ~(my * 8u)) | ((ofy & my) * 8u);
        let depth = u32(d[20]);
        let y = d[19] + i32(tv);
        var texel: u32;
        if (depth == 0u) {
            let word = raw_at(d[18] + i32(tu >> 2u), y);
            texel = raw_at(d[21] + i32((word >> ((tu & 3u) * 4u)) & 0xFu), d[22]);
        } else if (depth == 1u) {
            let word = raw_at(d[18] + i32(tu >> 1u), y);
            texel = raw_at(d[21] + i32((word >> ((tu & 1u) * 8u)) & 0xFFu), d[22]);
        } else {
            texel = raw_at(d[18] + i32(tu), y);
        }
        if (texel == 0u) {
            discard;
        }
        let split = (flags >> 6u) & 3u;
        if (split == 1u && (texel & 0x8000u) != 0u) { discard; }
        if (split == 2u && (texel & 0x8000u) == 0u) { discard; }
        if ((flags & 8u) != 0u) {
            out = texel;
            wide_c = vec3(wide(texel & 31u), wide((texel >> 5u) & 31u), wide((texel >> 10u) & 31u));
        } else {
            let t = vec3<i32>(i32(texel & 31u), i32((texel >> 5u) & 31u), i32((texel >> 10u) & 31u));
            let m = (t * c) >> vec3(4u);
            out = cut(m.r, dither) | (cut(m.g, dither) << 5u) | (cut(m.b, dither) << 10u) | (texel & 0x8000u);
            wide_c = m;
        }
    } else {
        out = cut(c.r, dither) | (cut(c.g, dither) << 5u) | (cut(c.b, dither) << 10u);
        wide_c = c;
    }
    var rgb = vec3<f32>(f32(out & 31u), f32((out >> 5u) & 31u), f32((out >> 10u) & 31u));
    var steps = 31.0;
    if (u.y == 2u) {
        rgb = vec3<f32>(clamp(wide_c, vec3(0), vec3(255)));
        steps = 255.0;
    }
    let mode = (flags >> 8u) & 7u;
    if (mode == 1u) {
        // B/2 + F/2: half of each, the sum's half step cut off where it's
        // read (see raw_at).
        rgb = rgb * 0.5;
    } else if (mode == 2u) {
        rgb = floor(rgb / 4.0);
    }
    let mask = ((out >> 15u) | (flags >> 5u)) & 1u;
    return vec4(rgb / steps, f32(mask));
}

@fragment fn fs_pixels(in: VOut) -> @location(0) vec4<f32> {
    let np = vec2<i32>(floor(in.pos.xy / f32(u.x)));
    let v = textureLoad(staging, np, 0).r;
    return vec4(f32(v & 31u) / 31.0, f32((v >> 5u) & 31u) / 31.0, f32((v >> 10u) & 31u) / 31.0, f32(v >> 15u));
}
"#;

const DISPLAY_SHADER: &str = r#"
struct D { scale: u32, x: u32, y: u32, first: u32, top: u32, bottom: u32, lines: u32, flags: u32 };
@group(0) @binding(0) var<uniform> d: D;
@group(0) @binding(1) var vram: texture_2d<f32>;
// Last frame's picture before the older field was filled in (flags bit 5:
// there is one).
@group(0) @binding(2) var prev: texture_2d<f32>;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4(p[i], 0.0, 1.0);
}

fn raw_at(x: u32, y: u32) -> u32 {
    let c = textureLoad(vram, vec2<u32>((x & 1023u) * d.scale, (y & 511u) * d.scale), 0);
    let q = vec4<u32>(floor(c * vec4(31.0, 31.0, 31.0, 1.0) + vec4(0.25, 0.25, 0.25, 0.5)));
    return q.r | (q.g << 5u) | (q.b << 10u) | (q.a << 15u);
}

fn byte_at(row: u32, i: u32) -> u32 {
    return (raw_at(d.x + i / 2u, row) >> (8u * (i & 1u))) & 0xFFu;
}

struct Out { @location(0) picture: vec4<f32>, @location(1) woven: vec4<f32> };

fn bytes(c: vec4<f32>) -> vec4<u32> {
    return vec4<u32>(round(c * 255.0));
}

// The picture, and both fields as VRAM has them. In 480i while drawing
// leaves out the TV's field (flags bit 3; bit 4 the newer field's row
// parity), the older field's lines are filled from the newer lines above
// and below where those changed since last frame: `Gpu::display`.
@fragment fn fs(@builtin(position) pos: vec4<f32>) -> Out {
    let o = vec2<u32>(pos.xy);
    let w = woven(o);
    var out = Out(w, w);
    let n = o / d.scale;
    if ((d.flags & 8u) != 0u && ((d.y + n.y) & 1u) != ((d.flags >> 4u) & 1u)) {
        let s = d.scale;
        let h = textureDimensions(prev).y;
        let up = select(o.y + s, o.y - s, o.y >= s);
        let down = select(up, o.y + s, o.y + s < h);
        let a = woven(vec2(o.x, up));
        let b = woven(vec2(o.x, down));
        var moved = (d.flags & 32u) == 0u;
        if (!moved) {
            moved = any(bytes(a) != bytes(textureLoad(prev, vec2(o.x, up), 0)))
                || any(bytes(b) != bytes(textureLoad(prev, vec2(o.x, down), 0)));
        }
        if (moved) {
            out.picture = vec4(vec3<f32>((bytes(a).rgb + bytes(b).rgb + 1u) / 2u) / 255.0, 1.0);
        }
    }
    return out;
}

fn woven(o: vec2<u32>) -> vec4<f32> {
    let n = o / d.scale;
    let sub = o % d.scale;
    if ((d.flags & 2u) != 0u) {
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    let line = d.first + n.y / d.lines;
    if (line < d.top || line >= d.bottom) {
        return vec4(0.0, 0.0, 0.0, 1.0);
    }
    let row = (d.y + (line - d.top) * d.lines + n.y % d.lines) & 511u;
    if ((d.flags & 1u) != 0u) {
        let b = vec3(byte_at(row, 3u * n.x), byte_at(row, 3u * n.x + 1u), byte_at(row, 3u * n.x + 2u));
        return vec4(vec3<f32>(b) / 255.0, 1.0);
    }
    let c = textureLoad(vram, vec2<u32>(((d.x + n.x) & 1023u) * d.scale + sub.x, row * d.scale + sub.y), 0);
    // True color: the 8 bits as they are.
    if ((d.flags & 4u) != 0u) {
        return vec4(c.rgb, 1.0);
    }
    let q = vec3<u32>(floor(c.rgb * 31.0 + vec3(0.25)));
    return vec4(vec3<f32>((q << vec3(3u)) | (q >> vec3(2u))) / 255.0, 1.0);
}
"#;

/// Words a primitive takes in the storage buffer: flags, where its planes
/// are measured from, five planes' values and steps across and down, the
/// texture, its coordinates' limits, and, for a triangle in perspective,
/// three float planes (q, u·q, v·q: each its value, then its steps).
const PRIM_WORDS: usize = 34;
/// A vertex: x and y, then the primitive's index.
const VERTEX_BYTES: u64 = 12;
/// Pipelines: five blends (opaque, then the four semi-transparent modes),
/// each without and with the mask check; then the one for pixels.
const PIXELS: usize = 10;

/// One draw call.
struct Call {
    pipeline: usize,
    scissor: [u32; 4],
    vertices: Range<u32>,
}

enum Step {
    Draws(Vec<Call>),
    /// Rows from the upload buffer into the staging texture.
    Upload { offset: u64, bytes_per_row: u32, x: u32, y: u32, w: u32, h: u32 },
    /// VRAM copied to the texture textures are read from, this rectangle.
    Sync([u32; 4]),
}

pub struct Renderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    scale: u32,
    vram: wgpu::Texture,
    read: wgpu::Texture,
    staging: wgpu::Texture,
    pipelines: Vec<wgpu::RenderPipeline>,
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    prims: wgpu::Buffer,
    vertices: wgpu::Buffer,
    upload: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    display_pipeline: wgpu::RenderPipeline,
    display_layout: wgpu::BindGroupLayout,
    display_uniforms: wgpu::Buffer,
    out: Option<(wgpu::Texture, (u32, u32))>,
    /// The picture before the older 480i field is filled in, this frame's
    /// and last frame's, taking turns (`woven.2` is this frame's); and
    /// whether last frame's is there.
    woven: Option<([wgpu::Texture; 2], usize, bool)>,
    /// VRAM drawn since the copy textures are read from was made: left,
    /// top, right, bottom (exclusive), at 1×.
    dirty: Option<[i32; 4]>,
    /// Its VRAM must be filled from the software GPU's first.
    fresh: bool,
    /// How it dithers.
    colors: Colors,
}

impl tessera_gpu::HardwareRenderer for Renderer {
    fn render(&mut self, work: &mut dyn std::any::Any) -> Option<(&wgpu::Texture, (u32, u32))> {
        let frame = work.downcast_mut::<Frame>()?;
        if frame.scale != self.scale {
            self.rescale(frame.scale);
        }
        self.set_colors(frame.colors);
        let drawn = Renderer::render(self, &mut frame.recording, &frame.vram, &frame.display);
        frame.wants_vram = !drawn;
        if drawn { self.picture() } else { None }
    }
}

impl Renderer {
    /// The scale to draw at for `scale` (1 to 9): at most what fits the
    /// GPU's largest texture, VRAM being 1024 wide times the scale.
    fn fit(device: &wgpu::Device, scale: u32) -> u32 {
        scale.clamp(1, (device.limits().max_texture_dimension_2d / 1024).clamp(1, 9))
    }

    /// A renderer at `scale` times the PS1's resolution (1 to 9).
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, scale: u32) -> Self {
        let scale = Self::fit(device, scale);
        let texture = |label, format, (w, h): (u32, u32), usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        use wgpu::TextureUsages as T;
        let (vram, read) = Self::vram_textures(device, scale);
        let staging = texture("psx staging", wgpu::TextureFormat::R16Uint, (1024, 512), T::TEXTURE_BINDING | T::COPY_DST);

        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let uniform = wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };
        let tex = |sample_type| wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("psx draw"),
            entries: &[
                entry(0, uniform),
                entry(1, wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None }),
                entry(2, tex(wgpu::TextureSampleType::Float { filterable: false })),
                entry(3, tex(wgpu::TextureSampleType::Uint)),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("psx draw"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("psx draw"), bind_group_layouts: &[Some(&layout)], immediate_size: 0 });
        let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Uint32];
        let pipeline = |entry: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("psx draw"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout { array_stride: VERTEX_BYTES, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attributes })],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend, write_mask: wgpu::ColorWrites::ALL })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        use wgpu::BlendFactor as F;
        use wgpu::BlendOperation as O;
        let comp = |src_factor, dst_factor, operation| wgpu::BlendComponent { src_factor, dst_factor, operation };
        let mut pipelines = Vec::new();
        for mode in 0..5 {
            for check in [false, true] {
                // Checking the mask: where the destination's alpha (its
                // mask bit) is 1, it stays.
                let src = if check { F::OneMinusDstAlpha } else { F::One };
                let color = match mode {
                    0 => comp(src, if check { F::DstAlpha } else { F::Zero }, O::Add),
                    1 => comp(F::One, F::Constant, O::Add),
                    3 => comp(src, F::One, O::ReverseSubtract),
                    _ => comp(src, F::One, O::Add),
                };
                let alpha = comp(src, if check { F::One } else { F::Zero }, O::Add);
                pipelines.push(pipeline("fs", Some(wgpu::BlendState { color, alpha })));
            }
        }
        pipelines.push(pipeline("fs_pixels", None));

        let buffer = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        use wgpu::BufferUsages as B;
        let uniforms = buffer("psx draw", 16, B::UNIFORM | B::COPY_DST);
        let prims = buffer("psx prims", 1 << 16, B::STORAGE | B::COPY_DST);
        let vertices = buffer("psx vertices", 1 << 16, B::VERTEX | B::COPY_DST);
        let upload = buffer("psx upload", 1 << 20, B::COPY_SRC | B::COPY_DST);
        queue.write_buffer(&uniforms, 0, &[scale.to_ne_bytes(), [0; 4], [0; 4], [0; 4]].concat());

        let display_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("psx display"),
            entries: &[
                entry(0, uniform),
                entry(1, tex(wgpu::TextureSampleType::Float { filterable: false })),
                entry(2, tex(wgpu::TextureSampleType::Float { filterable: false })),
            ],
        });
        let display_module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("psx display"), source: wgpu::ShaderSource::Wgsl(DISPLAY_SHADER.into()) });
        let display_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("psx display"), bind_group_layouts: &[Some(&display_layout)], immediate_size: 0 });
        let display_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("psx display"),
            layout: Some(&display_pipeline_layout),
            vertex: wgpu::VertexState { module: &display_module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &display_module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL }), Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let display_uniforms = buffer("psx display", 32, B::UNIFORM | B::COPY_DST);
        let bind_group = Self::bind(device, &layout, &uniforms, &prims, &read, &staging);
        Self {
            device: device.clone(),
            queue: queue.clone(),
            scale,
            vram,
            read,
            staging,
            pipelines,
            layout,
            uniforms,
            prims,
            vertices,
            upload,
            bind_group,
            display_pipeline,
            display_layout,
            display_uniforms,
            woven: None,
            out: None,
            dirty: Some([0, 0, 1024, 512]),
            fresh: true,
            colors: Colors::Console,
        }
    }

    fn bind(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, uniforms: &wgpu::Buffer, prims: &wgpu::Buffer, read: &wgpu::Texture, staging: &wgpu::Texture) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("psx draw"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: prims.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&read.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&staging.create_view(&Default::default())) },
            ],
        })
    }

    pub fn scale(&self) -> u32 {
        self.scale
    }

    /// VRAM and the copy textures are read from, at `scale`.
    fn vram_textures(device: &wgpu::Device, scale: u32) -> (wgpu::Texture, wgpu::Texture) {
        use wgpu::TextureUsages as T;
        let texture = |label, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: 1024 * scale, height: 512 * scale, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage,
                view_formats: &[],
            })
        };
        (texture("psx vram", T::RENDER_ATTACHMENT | T::TEXTURE_BINDING | T::COPY_SRC), texture("psx vram read", T::TEXTURE_BINDING | T::COPY_DST))
    }

    fn bind_display(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, uniforms: &wgpu::Buffer, vram: &wgpu::Texture, prev: &wgpu::Texture) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("psx display"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&vram.create_view(&Default::default())) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&prev.create_view(&Default::default())) },
            ],
        })
    }

    /// Draw at `scale` (1 to 9) from now on: new textures, the same
    /// pipelines (compiling them again took most of a second on the
    /// Retroid, long enough for a held key to repeat), and VRAM filled
    /// again from the software GPU's.
    pub fn rescale(&mut self, scale: u32) {
        let scale = Self::fit(&self.device, scale);
        if scale == self.scale {
            return;
        }
        (self.vram, self.read) = Self::vram_textures(&self.device, scale);
        self.bind_group = Self::bind(&self.device, &self.layout, &self.uniforms, &self.prims, &self.read, &self.staging);
        self.queue.write_buffer(&self.uniforms, 0, &scale.to_ne_bytes());
        self.scale = scale;
        self.out = None;
        self.woven = None;
        self.dirty = Some([0, 0, 1024, 512]);
        self.fresh = true;
    }

    /// Dither as `colors` says from the next draw on.
    pub fn set_colors(&mut self, colors: Colors) {
        if colors != self.colors {
            self.colors = colors;
            let mode: u32 = match colors {
                Colors::Console => 0,
                Colors::Fine => 1,
                Colors::True => 2,
            };
            self.queue.write_buffer(&self.uniforms, 4, &mode.to_ne_bytes());
        }
    }

    /// The picture last drawn, and its size.
    pub fn picture(&self) -> Option<(&wgpu::Texture, (u32, u32))> {
        self.out.as_ref().map(|(t, s)| (t, *s))
    }

    /// Draw what was recorded since the last call, then the picture
    /// `display` describes. `vram` is the software GPU's as it is now, for
    /// a list that starts over from all of it (or a renderer that's new):
    /// what's recorded is in it already. Without it then (empty), nothing's
    /// drawn and it says so.
    pub fn render(&mut self, recording: &mut Recording, vram: &[u16], display: &DisplayInfo) -> bool {
        let mut b = Builder::default();
        // Half a pixel of the picture, in native pixels (see the top).
        let half = 0.5 / self.scale as f32;
        if std::mem::take(&mut recording.full) | self.fresh {
            recording.draws.clear();
            if vram.len() < 1024 * 512 {
                self.fresh = true;
                return false;
            }
            self.fresh = false;
            b.pixels(0, 0, 1024, 512, vram, &mut self.dirty);
        }
        for draw in recording.draws.drain(..) {
            match draw {
                Draw::Pixels { x, y, w, h, data } => b.pixels(x as u32, y as u32, w as u32, h as u32, &data, &mut self.dirty),
                // At its finer corners (PGXP), sampling the texels the PS1
                // would at its whole ones.
                Draw::Triangle { v, core, base, slopes, fine: Some(f), state } if fine_planes(&f).is_some() => {
                    b.fine_triangle(&f, uv_limits(v, core, base, slopes), &state, half, &mut self.dirty);
                }
                // A line at its finer ends (PGXP): a band a pixel across,
                // as two triangles with its ends' colors.
                Draw::Line { v, colors, state } => {
                    for f in line_band(v, colors) {
                        b.fine_triangle(&f, 0, &state, half, &mut self.dirty);
                    }
                }
                Draw::Triangle { v, core, base, slopes, state, .. } => {
                    let mut d = [0i32; PRIM_WORDS];
                    d[1] = core[0];
                    d[2] = core[1];
                    d[3..8].copy_from_slice(&base);
                    for k in 0..5 {
                        d[8 + k] = slopes[k][0];
                        d[13 + k] = slopes[k][1];
                    }
                    d[24] = uv_limits(v, core, base, slopes);
                    let xs = v.map(|p| p[0]);
                    let ys = v.map(|p| p[1]);
                    let corners = v.map(|[x, y]| [x as f32 + half, y as f32 + half]);
                    let bbox = [*xs.iter().min().unwrap(), *ys.iter().min().unwrap(), *xs.iter().max().unwrap() + 1, *ys.iter().max().unwrap() + 1];
                    b.primitive(d, 0, &[corners[0], corners[1], corners[2]], bbox, &state, &mut self.dirty);
                }
                Draw::Rect { x, y, w, h, u, v, flip_x, flip_y, color, state } => {
                    if w <= 0 || h <= 0 {
                        continue;
                    }
                    let mut d = [0i32; PRIM_WORDS];
                    d[1] = x;
                    d[2] = y;
                    d[3..6].copy_from_slice(&color.map(|c| c as i32));
                    d[6] = u as i32;
                    d[7] = v as i32;
                    let flips = (flip_x as i32) << 13 | (flip_y as i32) << 14;
                    let (x0, y0, x1, y1) = (x as f32 + half, y as f32 + half, (x + w) as f32 + half, (y + h) as f32 + half);
                    let quad = [[x0, y0], [x1, y0], [x0, y1], [x1, y0], [x1, y1], [x0, y1]];
                    b.primitive(d, 1 | flips, &quad, [x, y, x + w, y + h], &state, &mut self.dirty);
                }
            }
        }
        b.close();
        self.submit(b, display);
        true
    }

    fn submit(&mut self, b: Builder, display: &DisplayInfo) {
        let grow = |buffer: &mut wgpu::Buffer, need: usize, usage, label| -> bool {
            if need as u64 <= buffer.size() {
                return false;
            }
            let size = (need as u64).next_power_of_two();
            *buffer = self.device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
            true
        };
        use wgpu::BufferUsages as B;
        let prim_bytes: Vec<u8> = b.prims.iter().flatten().flat_map(|w| w.to_ne_bytes()).collect();
        if grow(&mut self.prims, prim_bytes.len(), B::STORAGE | B::COPY_DST, "psx prims") {
            self.bind_group = Self::bind(&self.device, &self.layout, &self.uniforms, &self.prims, &self.read, &self.staging);
        }
        grow(&mut self.vertices, b.vertices.len(), B::VERTEX | B::COPY_DST, "psx vertices");
        grow(&mut self.upload, b.upload.len(), B::COPY_SRC | B::COPY_DST, "psx upload");
        if !prim_bytes.is_empty() {
            self.queue.write_buffer(&self.prims, 0, &prim_bytes);
        }
        if !b.vertices.is_empty() {
            self.queue.write_buffer(&self.vertices, 0, &b.vertices);
        }
        if !b.upload.is_empty() {
            self.queue.write_buffer(&self.upload, 0, &b.upload);
        }

        let mut enc = self.device.create_command_encoder(&Default::default());
        let view = self.vram.create_view(&Default::default());
        let s = self.scale;
        for step in &b.steps {
            match step {
                Step::Upload { offset, bytes_per_row, x, y, w, h } => enc.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: &self.upload,
                        layout: wgpu::TexelCopyBufferLayout { offset: *offset, bytes_per_row: Some(*bytes_per_row), rows_per_image: None },
                    },
                    wgpu::TexelCopyTextureInfo { texture: &self.staging, mip_level: 0, origin: wgpu::Origin3d { x: *x, y: *y, z: 0 }, aspect: wgpu::TextureAspect::All },
                    wgpu::Extent3d { width: *w, height: *h, depth_or_array_layers: 1 },
                ),
                Step::Sync([x0, y0, x1, y1]) => {
                    let origin = wgpu::Origin3d { x: x0 * s, y: y0 * s, z: 0 };
                    enc.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo { texture: &self.vram, mip_level: 0, origin, aspect: wgpu::TextureAspect::All },
                        wgpu::TexelCopyTextureInfo { texture: &self.read, mip_level: 0, origin, aspect: wgpu::TextureAspect::All },
                        wgpu::Extent3d { width: (x1 - x0) * s, height: (y1 - y0) * s, depth_or_array_layers: 1 },
                    );
                }
                Step::Draws(calls) => {
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("psx draw"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                        })],
                        ..Default::default()
                    });
                    pass.set_bind_group(0, &self.bind_group, &[]);
                    pass.set_vertex_buffer(0, self.vertices.slice(..));
                    pass.set_blend_constant(wgpu::Color { r: 0.5, g: 0.5, b: 0.5, a: 0.5 });
                    let mut current = usize::MAX;
                    for call in calls {
                        if call.pipeline != current {
                            pass.set_pipeline(&self.pipelines[call.pipeline]);
                            current = call.pipeline;
                        }
                        let [x, y, w, h] = call.scissor;
                        pass.set_scissor_rect(x * s, y * s, w * s, h * s);
                        pass.draw(call.vertices.clone(), 0..1);
                    }
                }
            }
        }

        let size = (display.width * s, display.height * s);
        if self.out.as_ref().map(|o| o.1) != Some(size) {
            let texture = |label, usage| {
                self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | usage,
                    view_formats: &[],
                })
            };
            let woven = [texture("psx fields", wgpu::TextureUsages::empty()), texture("psx fields", wgpu::TextureUsages::empty())];
            self.out = Some((texture("psx picture", wgpu::TextureUsages::COPY_SRC), size));
            self.woven = Some((woven, 0, false));
        }
        let d = display;
        let (woven, turn, known) = self.woven.as_mut().expect("made with the picture");
        let fresh = d.fresh.map_or(0, |f| 8 | (f & 1) << 4);
        let flags = d.deep as u32 | (d.disabled as u32) << 1 | ((self.colors == Colors::True) as u32) << 2 | fresh | (*known as u32) << 5;
        let words = [s, d.x, d.y, d.first, d.top, d.bottom, d.lines, flags];
        self.queue.write_buffer(&self.display_uniforms, 0, &words.iter().flat_map(|w| w.to_ne_bytes()).collect::<Vec<u8>>());
        let group = Self::bind_display(&self.device, &self.display_layout, &self.display_uniforms, &self.vram, &woven[*turn ^ 1]);
        {
            let target = self.out.as_ref().unwrap().0.create_view(&Default::default());
            let fields = woven[*turn].create_view(&Default::default());
            let attach = |view| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("psx display"),
                color_attachments: &[attach(&target), attach(&fields)],
                ..Default::default()
            });
            pass.set_pipeline(&self.display_pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        (*turn, *known) = (*turn ^ 1, true);
        self.queue.submit([enc.finish()]);
    }

    /// The renderer's VRAM read back as halfwords, at each pixel's top-left
    /// sample. For checks against the software GPU: it waits for the GPU.
    pub fn read_vram(&self) -> Vec<u16> {
        let s = self.scale;
        let bytes_per_row = 1024 * s * 4;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("psx readback"),
            size: (bytes_per_row * 512 * s) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self.vram, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: None } },
            wgpu::Extent3d { width: 1024 * s, height: 512 * s, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        read_back(&self.device, &buffer, |bytes| {
            let mut out = vec![0u16; 1024 * 512];
            for y in 0..512usize {
                for x in 0..1024usize {
                    let i = (y * s as usize) * bytes_per_row as usize + x * s as usize * 4;
                    let q = |c: u8| ((c as f32) * 31.0 / 255.0 + 0.25).floor() as u16;
                    out[y * 1024 + x] = q(bytes[i]) | q(bytes[i + 1]) << 5 | q(bytes[i + 2]) << 10 | ((bytes[i + 3] > 127) as u16) << 15;
                }
            }
            out
        })
    }

    /// The picture read back as RGBA, for checks and tools.
    pub fn read_picture(&self) -> Option<(u32, u32, Vec<u8>)> {
        let (t, (w, h)) = self.picture()?;
        let bytes_per_row = (w * 4).next_multiple_of(256);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("psx readback"),
            size: (bytes_per_row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: t, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: None } },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        Some((w, h, read_back(&self.device, &buffer, |bytes| {
            (0..h as usize).flat_map(|y| bytes[y * bytes_per_row as usize..][..w as usize * 4].to_vec()).collect()
        })))
    }
}

fn read_back<T>(device: &wgpu::Device, buffer: &wgpu::Buffer, f: impl FnOnce(&[u8]) -> T) -> T {
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("mapping the readback"));
    device.poll(wgpu::PollType::wait_indefinitely()).expect("waiting for the GPU");
    let out = f(&slice.get_mapped_range().expect("the mapped readback"));
    buffer.unmap();
    out
}

/// A frame's work, in order.
#[derive(Default)]
struct Builder {
    prims: Vec<[i32; PRIM_WORDS]>,
    vertices: Vec<u8>,
    upload: Vec<u8>,
    steps: Vec<Step>,
    calls: Vec<Call>,
}

impl Builder {
    fn close(&mut self) {
        if !self.calls.is_empty() {
            self.steps.push(Step::Draws(std::mem::take(&mut self.calls)));
        }
    }

    fn call(&mut self, pipeline: usize, scissor: [u32; 4], corners: &[[f32; 2]], prim: u32) {
        let first = (self.vertices.len() as u64 / VERTEX_BYTES) as u32;
        for [x, y] in corners {
            self.vertices.extend_from_slice(&x.to_ne_bytes());
            self.vertices.extend_from_slice(&y.to_ne_bytes());
            self.vertices.extend_from_slice(&prim.to_ne_bytes());
        }
        let end = first + corners.len() as u32;
        if let Some(last) = self.calls.last_mut()
            && last.pipeline == pipeline
            && last.scissor == scissor
            && last.vertices.end == first
        {
            last.vertices.end = end;
            return;
        }
        self.calls.push(Call { pipeline, scissor, vertices: first..end });
    }

    fn pixels(&mut self, x: u32, y: u32, w: u32, h: u32, data: &[u16], dirty: &mut Option<[i32; 4]>) {
        self.close();
        let bytes_per_row = (w * 2).next_multiple_of(256);
        let offset = self.upload.len().next_multiple_of(256);
        self.upload.resize(offset, 0);
        for row in data.chunks_exact(w as usize) {
            let start = self.upload.len();
            self.upload.extend(row.iter().flat_map(|p| p.to_ne_bytes()));
            self.upload.resize(start + bytes_per_row as usize, 0);
        }
        self.steps.push(Step::Upload { offset: offset as u64, bytes_per_row, x, y, w, h });
        let (x0, y0, x1, y1) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
        self.call(PIXELS, [0, 0, 1024, 512], &[[x0, y0], [x1, y0], [x0, y1], [x1, y0], [x1, y1], [x0, y1]], 0);
        grow(dirty, [x as i32, y as i32, (x + w) as i32, (y + h) as i32]);
    }

    /// A triangle at its finer corners (PGXP): its planes fitted to them,
    /// its texture coordinates within `limits` (`uv_limits`), and its
    /// texture in perspective with every corner's depth. Nothing for
    /// corners nearly in a line.
    fn fine_triangle(&mut self, f: &FineCorners, limits: i32, state: &DrawState, half: f32, dirty: &mut Option<[i32; 4]>) {
        let Some((core, base, slopes)) = fine_planes(f) else { return };
        let mut d = [0i32; PRIM_WORDS];
        d[1] = core[0];
        d[2] = core[1];
        d[3..8].copy_from_slice(&base);
        for k in 0..5 {
            d[8 + k] = slopes[k][0];
            d[13 + k] = slopes[k][1];
        }
        d[24] = limits;
        let mut kind = 0x8000;
        if state.texture.is_some()
            && let Some(planes) = perspective(f, core)
        {
            kind |= 0x10000;
            for (w, p) in d[25..].iter_mut().zip(planes) {
                *w = p.to_bits() as i32;
            }
        }
        let p = f.v.map(|[x, y]| [x as f32 / 65536.0, y as f32 / 65536.0]);
        let corners = p.map(|[x, y]| [x + half, y + half]);
        let (xs, ys) = (p.map(|c| c[0]), p.map(|c| c[1]));
        let lo = |s: [f32; 3]| s.iter().fold(f32::MAX, |a, &b| a.min(b)).floor() as i32;
        let hi = |s: [f32; 3]| s.iter().fold(f32::MIN, |a, &b| a.max(b)).ceil() as i32 + 1;
        let bbox = [lo(xs), lo(ys), hi(xs), hi(ys)];
        self.primitive(d, kind, &corners, bbox, state, dirty);
    }

    /// A triangle (`kind` 0) or rectangle (1): its pipelines, and the copy
    /// of VRAM brought up to date first if it reads what's been drawn.
    fn primitive(&mut self, mut d: [i32; PRIM_WORDS], kind: i32, corners: &[[f32; 2]], bbox: [i32; 4], s: &DrawState, dirty: &mut Option<[i32; 4]>) {
        let [l, t, r, b] = s.area.map(|v| v as i32);
        let drawn = [bbox[0].max(l), bbox[1].max(t), bbox[2].min(r + 1), bbox[3].min(b + 1)];
        if drawn[0] >= drawn[2] || drawn[1] >= drawn[3] {
            return;
        }
        let mut flags = kind;
        if let Some(t) = s.texture {
            flags |= 4;
            d[18] = t.page_x as i32;
            d[19] = t.page_y as i32;
            d[20] = t.depth as i32;
            d[21] = t.clut_x as i32;
            d[22] = t.clut_y as i32;
            d[23] = t.window as i32;
            if let Some(region) = *dirty
                && reads(&t).iter().any(|r| overlaps(region, *r))
            {
                self.close();
                let [x0, y0, x1, y1] = region.map(|v| v as u32);
                self.steps.push(Step::Sync([x0, y0, x1, y1]));
                *dirty = None;
            }
        }
        flags |= (s.raw as i32) << 3 | (s.dither as i32) << 4 | (s.force_mask as i32) << 5;
        if let Some(p) = s.skip {
            flags |= 1 << 11 | (p as i32) << 12;
        }
        let scissor = [l as u32, t as u32, (r - l + 1).max(0) as u32, (b - t + 1).max(0) as u32];
        let check = s.check_mask as usize;
        // The pipeline for a blend (0 opaque, 1 to 4 a mode), and the shader's
        // output for it (1 halves, 2 quarters).
        let emit = |b: &mut Self, blend: usize, split: i32| {
            let out = match blend {
                1 => 1,
                4 => 2,
                _ => 0,
            };
            let check = if blend == 1 { 0 } else { check };
            let mut p = d;
            p[0] = flags | split << 6 | out << 8;
            let index = b.prims.len() as u32;
            b.prims.push(p);
            b.call(blend * 2 + check, scissor, corners, index);
        };
        match (s.semi, s.texture.is_some()) {
            (Some(m), true) => {
                emit(self, 0, 1);
                emit(self, 1 + m as usize, 2);
            }
            (Some(m), false) => emit(self, 1 + m as usize, 0),
            (None, _) => emit(self, 0, 0),
        }
        grow(dirty, drawn);
    }
}

/// Where a texture reads VRAM: its page and its palette's row.
/// The range of texture coordinates the PS1 can sample in a triangle, u's
/// least and most, then v's, a byte each: within the corners' and within
/// the values at the corners of its box less the right and bottom edges,
/// which it never draws (a flipped sprite's last pixel samples u0 + 1,
/// never u0, the texel beside it in the page).
fn uv_limits(v: [[i32; 2]; 3], core: [i32; 2], base: [i32; 5], slopes: [[i32; 2]; 5]) -> i32 {
    let xs = v.map(|p| p[0]);
    let ys = v.map(|p| p[1]);
    let (x0, y0) = (*xs.iter().min().unwrap(), *ys.iter().min().unwrap());
    let (x1, y1) = ((*xs.iter().max().unwrap() - 1).max(x0), (*ys.iter().max().unwrap() - 1).max(y0));
    let mut limits = 0;
    for k in 3..5 {
        let at = |x: i32, y: i32| ((base[k] as i64 + slopes[k][0] as i64 * (x - core[0]) as i64 + slopes[k][1] as i64 * (y - core[1]) as i64) >> 12) as i32;
        let corners = v.map(|[x, y]| at(x, y));
        let edges = [at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1)];
        let (cl, ch) = (*corners.iter().min().unwrap(), *corners.iter().max().unwrap());
        let (bl, bh) = (*edges.iter().min().unwrap(), *edges.iter().max().unwrap());
        let (mut lo, mut hi) = (cl.max(bl), ch.min(bh));
        if lo > hi {
            (lo, hi) = (bl, bh);
        }
        limits |= (lo.clamp(0, 255) | hi.clamp(0, 255) << 8) << ((k - 3) * 16);
    }
    limits
}

/// A triangle's planes as the software GPU records them: where they're
/// measured from, the values there and their steps.
type Planes = ([i32; 2], [i32; 5], [[i32; 2]; 5]);

/// A triangle's planes fitted to its finer corners (PGXP), as the software
/// GPU's are to its whole ones: where they're measured from (a whole
/// pixel), the values there in 1/4096 with a half added for rounding, and
/// their steps a pixel right and down. `None` for corners nearly in a
/// line, which keep the whole ones.
fn fine_planes(f: &FineCorners) -> Option<Planes> {
    let p = f.v.map(|[x, y]| [x as f64 / 65536.0, y as f64 / 65536.0]);
    let (e1, e2) = ([p[1][0] - p[0][0], p[1][1] - p[0][1]], [p[2][0] - p[0][0], p[2][1] - p[0][1]]);
    let det = e1[0] * e2[1] - e2[0] * e1[1];
    if det.abs() < 1.0 / 16.0 {
        return None;
    }
    let core = [p[0][0].floor() as i32, p[0][1].floor() as i32];
    let mut base = [0; 5];
    let mut slopes = [[0; 2]; 5];
    for k in 0..5 {
        let a = f.values.map(|v| v[k] as f64);
        let (a1, a2) = (a[1] - a[0], a[2] - a[0]);
        let dx = (a1 * e2[1] - a2 * e1[1]) / det;
        let dy = (e1[0] * a2 - e2[0] * a1) / det;
        let at = a[0] + dx * (core[0] as f64 - p[0][0]) + dy * (core[1] as f64 - p[0][1]);
        base[k] = (at * 4096.0).round() as i32 + 2048;
        slopes[k] = [(dx * 4096.0).round() as i32, (dy * 4096.0).round() as i32];
    }
    Some((core, base, slopes))
}

/// A line from `v[0]` to `v[1]` (1/65536 of a pixel) as the band the
/// console's pixels fill, as two triangles: a pixel tall along an x-major
/// line (one pixel each column from the first end's to the last's), a pixel
/// wide along a y-major one, each end's color at its end.
fn line_band(v: [[i32; 2]; 2], colors: [[u8; 3]; 2]) -> [FineCorners; 2] {
    let p = v.map(|[x, y]| [x as f64 / 65536.0, y as f64 / 65536.0]);
    let (dx, dy) = (p[1][0] - p[0][0], p[1][1] - p[0][1]);
    // Along the major axis a (0 x, 1 y), across it b.
    let (a, b) = if dx.abs() >= dy.abs() { (0, 1) } else { (1, 0) };
    let (first, last) = if p[0][a] <= p[1][a] { (0, 1) } else { (1, 0) };
    let (p0, p1) = (p[first], p[last]);
    let run = p1[a] - p0[a];
    let slope = if run > 0.0 { (p1[b] - p0[b]) / run } else { 0.0 };
    // The band's corners: the first end's column from half a pixel before
    // it across to half after, and the same a pixel past the last end.
    let at = |along: f64, across: f64| {
        let mut q = [0.0; 2];
        q[a] = along;
        q[b] = across;
        [(q[0] * 65536.0).round() as i32, (q[1] * 65536.0).round() as i32]
    };
    let end = p1[a] + 1.0;
    let end_b = p0[b] + slope * (end - p0[a]);
    let corners = [at(p0[a], p0[b] - 0.5), at(end, end_b - 0.5), at(end, end_b + 0.5), at(p0[a], p0[b] + 0.5)];
    let value = |c: [u8; 3]| [c[0] as i32, c[1] as i32, c[2] as i32, 0, 0];
    let (c0, c1) = (value(colors[first]), value(colors[last]));
    [
        FineCorners { v: [corners[0], corners[1], corners[2]], z: [0; 3], values: [c0, c1, c1] },
        FineCorners { v: [corners[0], corners[2], corners[3]], z: [0; 3], values: [c0, c1, c0] },
    ]
}

/// A textured triangle's planes for drawing its texture in perspective
/// (PGXP), measured from `core`: q, u·q and v·q, each its value there and
/// its steps a pixel right and down, where q is the nearest corner's depth
/// over each corner's (1 at the nearest, less further away). `None` without
/// all three depths, or for corners nearly in a line.
fn perspective(f: &FineCorners, core: [i32; 2]) -> Option<[f32; 9]> {
    if f.z.iter().any(|&z| z <= 0) {
        return None;
    }
    let p = f.v.map(|[x, y]| [x as f64 / 65536.0, y as f64 / 65536.0]);
    let (e1, e2) = ([p[1][0] - p[0][0], p[1][1] - p[0][1]], [p[2][0] - p[0][0], p[2][1] - p[0][1]]);
    let det = e1[0] * e2[1] - e2[0] * e1[1];
    if det.abs() < 1.0 / 16.0 {
        return None;
    }
    let near = *f.z.iter().min().unwrap() as f64;
    let q = f.z.map(|z| near / z as f64);
    let mut planes = [0.0; 9];
    for (k, out) in planes.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let a: [f64; 3] = std::array::from_fn(|i| if k == 0 { q[i] } else { f.values[i][2 + k] as f64 * q[i] });
        let (a1, a2) = (a[1] - a[0], a[2] - a[0]);
        let dx = (a1 * e2[1] - a2 * e1[1]) / det;
        let dy = (e1[0] * a2 - e2[0] * a1) / det;
        let at = a[0] + dx * (core[0] as f64 - p[0][0]) + dy * (core[1] as f64 - p[0][1]);
        *out = [at as f32, dx as f32, dy as f32];
    }
    Some(planes)
}

fn reads(t: &TextureState) -> [[i32; 4]; 2] {
    let width = [64, 128, 256, 256][t.depth as usize & 3];
    let (x, y) = (t.page_x as i32, t.page_y as i32);
    // A page that runs past the right edge wraps: all of those rows.
    let page = if x + width > 1024 { [0, y, 1024, y + 256] } else { [x, y, x + width, y + 256] };
    let colors = if t.depth == 0 { 16 } else { 256 };
    let (cx, cy) = (t.clut_x as i32, t.clut_y as i32);
    let clut = if t.depth >= 2 { [0, 0, 0, 0] } else if cx + colors > 1024 { [0, cy, 1024, cy + 1] } else { [cx, cy, cx + colors, cy + 1] };
    [page, clut]
}

fn overlaps(a: [i32; 4], b: [i32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn grow(dirty: &mut Option<[i32; 4]>, r: [i32; 4]) {
    let r = [r[0].max(0), r[1].max(0), r[2].min(1024), r[3].min(512)];
    if r[0] >= r[2] || r[1] >= r[3] {
        return;
    }
    *dirty = Some(match *dirty {
        None => r,
        Some(d) => [d[0].min(r[0]), d[1].min(r[1]), d[2].max(r[2]), d[3].max(r[3])],
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finer_planes_meet_the_values_at_the_corners() {
        let at = |x: f64, y: f64| [(x * 65536.0) as i32, (y * 65536.0) as i32];
        let f = FineCorners { v: [at(10.25, 5.5), at(60.75, 8.0), at(20.5, 40.25)], z: [0; 3], values: [[0, 128, 255, 0, 64], [255, 0, 0, 63, 64], [0, 255, 0, 0, 127]] };
        let (core, base, slopes) = fine_planes(&f).expect("planes");
        assert_eq!(core, [10, 5]);
        for (p, values) in f.v.iter().zip(f.values) {
            let (x, y) = (p[0] as f64 / 65536.0 - core[0] as f64, p[1] as f64 / 65536.0 - core[1] as f64);
            for k in 0..5 {
                let got = base[k] as f64 + slopes[k][0] as f64 * x + slopes[k][1] as f64 * y - 2048.0;
                assert!((got / 4096.0 - values[k] as f64).abs() < 0.05, "value {k} at {p:?}: {}", got / 4096.0);
            }
        }
        // Corners in a line have no planes.
        let line = FineCorners { v: [at(0.0, 0.0), at(10.0, 10.0), at(20.0, 20.0)], ..f };
        assert_eq!(fine_planes(&line), None);
    }

    #[test]
    fn a_line_is_the_band_its_pixels_fill() {
        let px = |x: f64, y: f64| [(x * 65536.0) as i32, (y * 65536.0) as i32];
        // Across, ends either way round: columns 10 to 20 of row 20.
        for v in [[px(10.0, 20.0), px(20.0, 20.0)], [px(20.0, 20.0), px(10.0, 20.0)]] {
            let [t0, t1] = line_band(v, [[255, 0, 0], [0, 0, 255]]);
            assert_eq!(t0.v, [px(10.0, 19.5), px(21.0, 19.5), px(21.0, 20.5)]);
            assert_eq!(t1.v, [px(10.0, 19.5), px(21.0, 20.5), px(10.0, 20.5)]);
            let first = if v[0][0] < v[1][0] { [255, 0, 0, 0, 0] } else { [0, 0, 255, 0, 0] };
            assert_eq!(t0.values[0], first);
        }
        // Down, finer: a pixel wide about x = 5.25, from y = 3.5 to 9.5 + 1.
        let [t0, _] = line_band([px(5.25, 3.5), px(5.25, 9.5)], [[0; 3]; 2]);
        assert_eq!(t0.v, [px(4.75, 3.5), px(4.75, 10.5), px(5.75, 10.5)]);
    }

    #[test]
    fn a_texture_in_perspective_meets_the_corners_and_bends_between() {
        let at = |x: f64, y: f64| [(x * 65536.0) as i32, (y * 65536.0) as i32];
        // A floor going away: the far corner four times as deep.
        let f = FineCorners {
            v: [at(0.0, 100.0), at(100.0, 100.0), at(50.0, 0.0)],
            z: [4096, 4096, 4 * 4096],
            values: [[0; 5], [0, 0, 0, 200, 0], [0, 0, 0, 100, 200]],
        };
        let core = [0, 100];
        let p = perspective(&f, core).expect("planes");
        let uv = |x: f64, y: f64| {
            let (rx, ry) = (x - core[0] as f64, y - core[1] as f64);
            let plane = |k: usize| p[k * 3] as f64 + p[k * 3 + 1] as f64 * rx + p[k * 3 + 2] as f64 * ry;
            (plane(1) / plane(0), plane(2) / plane(0))
        };
        for (corner, values) in [(0.0, 100.0), (100.0, 100.0), (50.0, 0.0)].iter().zip(f.values) {
            let (u, v) = uv(corner.0, corner.1);
            assert!((u - values[3] as f64).abs() < 0.01 && (v - values[4] as f64).abs() < 0.01, "{corner:?}: {u}, {v}");
        }
        // Halfway up the screen is well past halfway into the texture's
        // near part: v is 40 there (q from 1 to 1/4), not the flat 100.
        let (_, v) = uv(50.0, 50.0);
        assert!((v - 40.0).abs() < 0.01, "v halfway up: {v}");
        // Without every corner's depth, no perspective.
        assert_eq!(perspective(&FineCorners { z: [4096, 0, 4096], ..f }, core), None);
    }
}
