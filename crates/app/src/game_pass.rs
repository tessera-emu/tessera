//! The game pass: upload the core's frame, render it at the size the scaling
//! setting gives (optionally with a CRT effect) into a texture
//! on Slint's wgpu device, and hand that texture to Slint as an image shown
//! at 1:1 pixels. From the desktop and Android spikes.

use ash::vk;
use librashader::presets::ShaderPreset;
use librashader::runtime::vk::{
    FilterChain as VkChain, FilterChainOptions as VkOptions, FrameOptions as VkFrameOptions,
    VulkanImage,
};
use librashader::runtime::wgpu::{FilterChain as WgpuChain, FrameOptions, WgpuOutputView};
use librashader::runtime::{FilterChainParameters, Size, Viewport};
use slint::Image;
use slint::wgpu_30::wgpu;
use slint::wgpu_30::wgpu::hal;
use tessera_core::Framebuffer;
use tessera_session::Scaling;

const SHADER: &str = r#"
// zoom: output pixels per source pixel. sharp: t is the core's own picture.
struct U { zoom: vec2<f32>, sharp: f32, crt: f32 };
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
    var uv = in.uv;
    if (u.sharp > 0.5) {
        // Pixels as sharp as nearest, but an output pixel across the seam
        // of two gets some of each, so all come out the same width at a
        // scale that isn't whole. At a whole one no output pixel is.
        let size = vec2<f32>(textureDimensions(t));
        let p = uv * size;
        let seam = floor(p + 0.5);
        uv = (seam + clamp((p - seam) * u.zoom, vec2(-0.5), vec2(0.5))) / size;
    }
    let c = textureSample(t, s, uv).rgb;
    if (u.crt < 0.5) {
        return vec4(c, 1.0);
    }
    // Scanlines: darken the edges of each source row.
    let row = fract(in.pos.y / u.zoom.y);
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

/// A loaded preset. Vulkan runs RetroArch's shaders as RetroArch does
/// (SPIR-V straight to the driver, and nearly every preset works); wgpu
/// translates them to WGSL first, which rejects about half, so it's only
/// for a device that isn't Vulkan.
enum Chain {
    Vulkan(VkChain),
    Wgpu(WgpuChain),
}

/// A system's hardware renderer, built or being built.
struct Hw {
    system: &'static str,
    renderer: Option<Box<dyn tessera_gpu::HardwareRenderer + Send>>,
    building: Option<std::thread::JoinHandle<Option<Box<dyn tessera_gpu::HardwareRenderer + Send>>>>,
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
    /// A RetroArch slang preset drawing the picture instead of the
    /// built-in shader, and the frames it has drawn (shaders animate by it).
    chain: Option<Chain>,
    frames: usize,
    /// What the preset draws, and the bind group that reads it.
    mid: Option<(wgpu::Texture, (u32, u32))>,
    mid_bind_group: Option<wgpu::BindGroup>,
    /// The playing system's hardware renderer, if it has one.
    hw: Option<Hw>,
    /// The bind group reading the hardware renderer's picture.
    hw_bind_group: Option<(wgpu::Texture, wgpu::BindGroup)>,
    /// Smooth sampling, for a picture drawn above the system's resolution
    /// and for the seams between pixels.
    linear: wgpu::Sampler,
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
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("game"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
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
            chain: None,
            frames: 0,
            mid: None,
            mid_bind_group: None,
            hw: None,
            hw_bind_group: None,
            linear,
        }
    }

    /// When `system`'s settings have it draw on the GPU, its hardware
    /// renderer draws what its frames left: the picture, to [`Self::draw`]
    /// in place of the framebuffer.
    pub fn hardware(&mut self, id: &'static str, work: Option<&mut dyn std::any::Any>) -> Option<(wgpu::Texture, (u32, u32))> {
        // Built in the background as soon as the system's game is playing,
        // whatever its settings: compiling its shaders takes most of a
        // second on a phone, which turning the setting on would stall for
        // (long enough for a held d-pad to repeat and step past a choice).
        if self.hw.as_ref().is_none_or(|h| h.system != id) {
            let (device, queue) = (self.device.clone(), self.queue.clone());
            let building = std::thread::spawn(move || tessera_loader::hardware_renderer(id, &device, &queue));
            self.hw = Some(Hw { system: id, renderer: None, building: Some(building) });
            self.hw_bind_group = None;
        }
        let Some(work) = work else {
            self.hw_bind_group = None;
            return None;
        };
        let hw = self.hw.as_mut()?;
        if let Some(building) = hw.building.take() {
            hw.renderer = building.join().ok().flatten();
        }
        hw.renderer.as_mut()?.render(work).map(|(t, size)| (t.clone(), size))
    }

    /// A bind group reading `texture` with the built-in shader.
    fn bind(&self, texture: &wgpu::Texture) -> wgpu::BindGroup {
        self.bind_with(texture, &self.sampler)
    }

    fn bind_with(&self, texture: &wgpu::Texture, sampler: &wgpu::Sampler) -> wgpu::BindGroup {
        let view = texture.create_view(&Default::default());
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("game"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.uniforms.as_entire_binding(),
                },
            ],
        })
    }

    /// Whether a preset draws the picture.
    pub fn has_preset(&self) -> bool {
        self.chain.is_some()
    }

    /// Set the preset's parameters (names it doesn't have are ignored).
    pub fn set_parameters(&self, values: &[(String, f32)]) {
        let params = match &self.chain {
            Some(Chain::Vulkan(c)) => c.parameters(),
            Some(Chain::Wgpu(c)) => c.parameters(),
            None => return,
        };
        for (id, v) in values {
            params.set_parameter_value(id, *v);
        }
    }

    /// Drop the preset once the GPU is done with it (the Vulkan one frees
    /// its passes at once).
    fn drop_chain(&mut self) {
        if self.chain.take().is_some() {
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        }
    }

    /// Draw with a RetroArch slang preset, `name` in the log (None: the
    /// built-in shader). On failure the built-in shader stays.
    pub fn load_preset(&mut self, preset: Option<ShaderPreset>, name: &str) -> Result<(), String> {
        let Some(preset) = preset else {
            self.drop_chain();
            return Ok(());
        };
        let start = std::time::Instant::now();
        // SAFETY: only the handles are read, and the device outlives the chain.
        let vulkan = unsafe { self.device.as_hal::<hal::api::Vulkan>() }.map(|d| {
            (
                d.raw_physical_device(),
                d.shared_instance().raw_instance().clone(),
                d.raw_device().clone(),
                d.raw_queue(),
            )
        });
        let chain = match vulkan {
            // SAFETY: the handles are this device's, which outlives the chain;
            // loading submits to the queue, and nothing else does meanwhile
            // (the game pass runs on the render thread).
            Some(objects) => unsafe {
                VkChain::load_from_preset(
                    preset,
                    objects,
                    Some(&VkOptions {
                        frames_in_flight: 3,
                        ..Default::default()
                    }),
                )
            }
            .map(Chain::Vulkan)
            .map_err(|e| e.to_string()),
            None => WgpuChain::load_from_preset(preset, &self.device, &self.queue, None)
                .map(Chain::Wgpu)
                .map_err(|e| e.to_string()),
        }
        .map_err(|e| format!("{name}: {e}"))?;
        log::info!(
            "shader {name} loaded in {:.0} ms ({})",
            start.elapsed().as_secs_f64() * 1000.0,
            if matches!(chain, Chain::Vulkan(_)) {
                "Vulkan"
            } else {
                "wgpu"
            }
        );
        self.drop_chain();
        self.chain = Some(chain);
        self.frames = 0;
        Ok(())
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

    /// Upload `fb` (or show `hw`, the hardware renderer's picture of it),
    /// render it as `scaling` says into `window` (physical pixels), its
    /// pixels `aspect` times as wide as they are tall, and say where it
    /// goes.
    pub fn draw(
        &mut self,
        fb: &Framebuffer,
        hw: Option<&(wgpu::Texture, (u32, u32))>,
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

        if hw.is_none() && self.src.as_ref().map(|s| s.1) != Some(src_size) {
            let t = self.texture(
                src_size,
                wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::COPY_SRC,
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
        if let Some((t, _)) = hw
            && self.hw_bind_group.as_ref().is_none_or(|(had, _)| had != t)
        {
            self.hw_bind_group = Some((t.clone(), self.bind_with(t, &self.linear)));
        }
        if let Some((src, _)) = self.src.as_ref().filter(|_| hw.is_none()) {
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
        }
        // What the picture is drawn from.
        let source = match hw {
            Some((t, _)) => t,
            None => &self.src.as_ref().unwrap().0,
        };
        // A preset draws into `mid`, at the picture's size; our pass then
        // copies that across with alpha 1 (RetroArch ignores the alpha a
        // shader writes, and some write 0, which Slint would show as
        // see-through).
        let mut cmds = Vec::new();
        let mut enc = self.device.create_command_encoder(&Default::default());
        let mut from_mid = false;
        if self.chain.is_some() {
            if self.mid.as_ref().map(|m| m.1) != Some(out_size) {
                let t = self.texture(
                    out_size,
                    wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                );
                // wgpu clears a texture before its first use, and doesn't see
                // the Vulkan chain's drawing as one: without this, it would
                // clear the first frame, and a still picture has no other.
                let mut clear = self.device.create_command_encoder(&Default::default());
                clear.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear mid"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &t.create_view(&Default::default()),
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                cmds.push(clear.finish());
                self.mid_bind_group = Some(self.bind(&t));
                self.mid = Some((t, out_size));
            }
            let result = match self.chain.as_mut().unwrap() {
                Chain::Vulkan(chain) => {
                    let (mid, _) = self.mid.as_ref().unwrap();
                    vulkan_frame(&self.device, chain, source, mid, self.frames, &mut cmds)
                }
                Chain::Wgpu(chain) => {
                    let mid_view = self
                        .mid
                        .as_ref()
                        .unwrap()
                        .0
                        .create_view(&Default::default());
                    let viewport = Viewport::new_render_target_sized_origin(
                        WgpuOutputView::new_from_raw(
                            &mid_view,
                            Size::new(out_size.0, out_size.1),
                            wgpu::TextureFormat::Rgba8Unorm,
                        ),
                        None,
                    )
                    .expect("a sized view");
                    let options = FrameOptions {
                        frames_per_second: 60.0,
                        ..Default::default()
                    };
                    chain
                        .frame(source, &viewport, &mut enc, self.frames, Some(&options))
                        .map_err(|e| e.to_string())
                }
            };
            match result {
                Ok(()) => {
                    self.frames += 1;
                    from_mid = true;
                }
                Err(e) => {
                    log::error!("shader: {e}; back to the built-in one");
                    self.drop_chain();
                }
            }
        }

        let u: [f32; 4] = [
            // A window too small for the picture shrinks it: plain linear.
            (out_size.0 as f32 / src_size.0 as f32).max(1.0),
            (out_size.1 as f32 / src_size.1 as f32).max(1.0),
            if hw.is_none() && !from_mid { 1.0 } else { 0.0 },
            if crt && !from_mid { 1.0 } else { 0.0 },
        ];
        let bytes: Vec<u8> = u.iter().flat_map(|f| f.to_ne_bytes()).collect();
        self.queue.write_buffer(&self.uniforms, 0, &bytes);
        if hw.is_none() && self.bind_group.is_none() {
            self.bind_group = Some(self.bind_with(&self.src.as_ref().unwrap().0, &self.linear));
        }
        let bind_group = if from_mid {
            self.mid_bind_group.as_ref()
        } else if hw.is_some() {
            self.hw_bind_group.as_ref().map(|(_, b)| b)
        } else {
            self.bind_group.as_ref()
        };

        let target = self
            .out
            .as_ref()
            .unwrap()
            .0
            .create_view(&Default::default());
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
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        cmds.push(enc.finish());
        self.queue.submit(cmds);

        Some(Placement {
            x: window.0.saturating_sub(out_size.0) / 2,
            y: window.1.saturating_sub(out_size.1) / 2,
            w: out_size.0,
            h: out_size.1,
            new_image,
        })
    }
}

/// Record `chain` drawing `src` into `mid` with the Vulkan runtime, as
/// command buffers for `cmds`, which go to the queue before the pass that
/// reads `mid`. wgpu can't mix its own commands with raw ones in a buffer:
/// one wgpu buffer puts the images in the layouts librashader wants (`src`
/// readable by shaders, `mid` a color target, where it leaves it), then a
/// raw one has the passes.
fn vulkan_frame(
    device: &wgpu::Device,
    chain: &mut VkChain,
    src: &wgpu::Texture,
    mid: &wgpu::Texture,
    frames: usize,
    cmds: &mut Vec<wgpu::CommandBuffer>,
) -> Result<(), String> {
    let mut pre = device.create_command_encoder(&Default::default());
    pre.transition_resources(
        std::iter::empty(),
        [
            wgpu::TextureTransition {
                texture: src,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            },
            wgpu::TextureTransition {
                texture: mid,
                selector: None,
                state: wgpu::TextureUses::COLOR_TARGET,
            },
        ]
        .into_iter(),
    );
    cmds.push(pre.finish());

    let image = |t: &wgpu::Texture| {
        // SAFETY: only the handle is read; the texture outlives the frame.
        unsafe { t.as_hal::<hal::api::Vulkan>() }.map(|h| VulkanImage {
            // SAFETY: the image isn't destroyed here.
            image: unsafe { h.raw_handle() },
            size: Size::new(t.width(), t.height()),
            format: vk::Format::R8G8B8A8_UNORM,
        })
    };
    let (Some(input), Some(output)) = (image(src), image(mid)) else {
        return Err("the game textures aren't Vulkan ones".into());
    };
    // A Vulkan image's size can't fail to be read (the error is Infallible).
    let viewport = match Viewport::new_render_target_sized_origin(output, None) {
        Ok(v) => v,
        Err(never) => match never {},
    };
    let options = VkFrameOptions {
        frames_per_second: 60.0,
        ..Default::default()
    };
    let mut raw = device.create_command_encoder(&Default::default());
    // SAFETY: the buffer is only recorded into (wgpu begins and ends it), and
    // the images are in the layouts librashader needs (above); it leaves
    // `mid` a color target, as wgpu believes.
    let result = unsafe {
        raw.as_hal_mut::<hal::api::Vulkan, _, _>(|e| match e {
            Some(e) => chain
                .frame(&input, &viewport, e.raw_handle(), frames, Some(&options))
                .map_err(|e| e.to_string()),
            None => Err("no Vulkan command buffer".into()),
        })
    };
    cmds.push(raw.finish());
    result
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
