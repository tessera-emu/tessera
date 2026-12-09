//! The game pass: upload the core's frame, render it at the size the scaling
//! setting gives (optionally with a CRT effect) into a texture
//! on Slint's wgpu device, and hand that texture to Slint as an image shown
//! at 1:1 pixels. From the desktop and Android spikes.

use slint::Image;
use slint::wgpu_30::wgpu;
use tessera_core::Framebuffer;
use tessera_session::Scaling;

const SHADER: &str = r#"
struct U { src: vec2<f32>, scale: f32, crt: f32 };
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@group(0) @binding(2) var<uniform> u: U;

struct VOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };

@vertex fn vs(@builtin(vertex_index) i: u32) -> VOut {
    var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    var o: VOut;
    o.pos = vec4(p[i], 0.0, 1.0);
    o.uv = vec2(p[i].x * 0.5 + 0.5, 0.5 - p[i].y * 0.5);
    return o;
}

@fragment fn fs(in: VOut) -> @location(0) vec4<f32> {
    let c = textureSample(t, s, in.uv).rgb;
    if (u.crt < 0.5) {
        return vec4(c, 1.0);
    }
    // Scanlines: darken the edges of each source row.
    let row = fract(in.pos.y / u.scale);
    let scan = mix(0.55, 1.0, smoothstep(0.0, 0.3, row) * (1.0 - smoothstep(0.7, 1.0, row)));
    // Aperture-grille mask across output columns.
    let m = u32(in.pos.x) % 3u;
    var mask = vec3(0.8);
    if (m == 0u) { mask.r = 1.0; } else if (m == 1u) { mask.g = 1.0; } else { mask.b = 1.0; }
    return vec4(min(c * scan * mask * 1.25, vec3(1.0)), 1.0);
}
"#;

/// Where the game image goes, in physical pixels from the window's top-left.
pub struct Placement {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    /// Set when the output texture was (re)created.
    pub new_image: Option<Image>,
}

pub struct GamePass {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    src: Option<(wgpu::Texture, (u32, u32))>,
    out: Option<(wgpu::Texture, (u32, u32))>,
    bind_group: Option<wgpu::BindGroup>,
}

impl GamePass {
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("game"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("game"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("game"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("game"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("game"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("game"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            device,
            queue,
            pipeline,
            layout,
            sampler,
            uniforms,
            src: None,
            out: None,
            bind_group: None,
        }
    }

    fn texture(&self, (w, h): (u32, u32), usage: wgpu::TextureUsages) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("game"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage,
            view_formats: &[],
        })
    }

    /// Make the next picture in a new texture, given to the skin again (a
    /// new skin has never had it).
    pub fn new_picture(&mut self) {
        self.out = None;
    }

    /// Upload `fb`, render it as `scaling` says into `window` (physical
    /// pixels), its pixels `aspect` times as wide as they are tall, and
    /// say where it goes.
    pub fn draw(
        &mut self,
        fb: &Framebuffer,
        window: (u32, u32),
        crt: bool,
        scaling: Scaling,
        aspect: f32,
    ) -> Option<Placement> {
        let src_size = (fb.width, fb.height);
        if src_size.0 == 0 || window.0 == 0 || window.1 == 0 {
            return None;
        }
        let out_size = picture_size(src_size, window, scaling, aspect);
        // Output pixels per source row, for the scanlines.
        let scale = out_size.1 as f32 / src_size.1 as f32;

        if self.src.as_ref().map(|s| s.1) != Some(src_size) {
            let t = self.texture(
                src_size,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            );
            self.src = Some((t, src_size));
            self.bind_group = None;
        }
        let mut new_image = None;
        if self.out.as_ref().map(|o| o.1) != Some(out_size) {
            let t = self.texture(
                out_size,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            new_image = Image::try_from(t.clone())
                .map_err(|e| log::error!("importing texture: {e:?}"))
                .ok();
            self.out = Some((t, out_size));
        }
        let (src, _) = self.src.as_ref().unwrap();
        let (out, _) = self.out.as_ref().unwrap();

        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: src,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &fb.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * src_size.0),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: src_size.0,
                height: src_size.1,
                depth_or_array_layers: 1,
            },
        );
        let u: [f32; 4] = [
            src_size.0 as f32,
            src_size.1 as f32,
            scale,
            if crt { 1.0 } else { 0.0 },
        ];
        let bytes: Vec<u8> = u.iter().flat_map(|f| f.to_ne_bytes()).collect();
        self.queue.write_buffer(&self.uniforms, 0, &bytes);

        if self.bind_group.is_none() {
            let view = src.create_view(&Default::default());
            self.bind_group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("game"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.uniforms.as_entire_binding(),
                    },
                ],
            }));
        }

        let target = out.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("game"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, self.bind_group.as_ref(), &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);

        Some(Placement {
            x: window.0.saturating_sub(out_size.0) / 2,
            y: window.1.saturating_sub(out_size.1) / 2,
            w: out_size.0,
            h: out_size.1,
            new_image,
        })
    }
}

/// The picture's size in `window` for a `src`-sized frame whose pixels are
/// `aspect` times as wide as tall: the largest whole multiple of the height
/// that fits (Integer), as large as fits at its shape (Fit), or the window
/// (Stretch). Never smaller than the frame's height in rows.
pub fn picture_size(
    src: (u32, u32),
    window: (u32, u32),
    scaling: Scaling,
    aspect: f32,
) -> (u32, u32) {
    let width = src.0 as f32 * aspect;
    let height = src.1 as f32;
    let fit = (window.0 as f32 / width).min(window.1 as f32 / height);
    let scale = match scaling {
        Scaling::Stretch => return window,
        Scaling::Integer => fit.floor().max(1.0),
        Scaling::Fit => fit,
    };
    (
        (width * scale).round() as u32,
        (height * scale).round() as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_modes() {
        let gb = (160, 144);
        // 1000 x 700: 4x is 640 x 576; fit is 700 / 144 = 4.86x.
        assert_eq!(
            picture_size(gb, (1000, 700), Scaling::Integer, 1.0),
            (640, 576)
        );
        assert_eq!(picture_size(gb, (1000, 700), Scaling::Fit, 1.0), (778, 700));
        assert_eq!(
            picture_size(gb, (1000, 700), Scaling::Stretch, 1.0),
            (1000, 700)
        );
        // Pixels twice as wide: integer scale from the height still fits.
        assert_eq!(
            picture_size((100, 100), (1000, 500), Scaling::Integer, 2.0),
            (1000, 500)
        );
        // Too small a window still shows 1x.
        assert_eq!(picture_size(gb, (100, 100), Scaling::Integer, 1.0), gb);
    }
}
