//! Phase 3 spike: can a raw Vulkan renderer (what an Xbox 360 or PS3 core
//! would need) share one GPU device with wgpu and Slint, with no copies?
//!
//! 1. Tessera creates the Vulkan device itself with `ash`, enabling an
//!    extension wgpu knows nothing about (`VK_EXT_fragment_shader_interlock`,
//!    which accurate 360 EDRAM emulation relies on) and a second queue.
//! 2. wgpu wraps that device (`device_from_raw` + `create_device_from_hal`)
//!    and Slint is told to render with it (`WGPUConfiguration::Manual`).
//! 3. A raw Vulkan renderer (own render pass, pipeline, SPIR-V, push
//!    constants) runs on its own thread and its own queue, drawing 1280x720
//!    frames into three `VkImage`s at its own pace (59.94 Hz).
//! 4. Each image is wrapped as a `wgpu::Texture` (`texture_from_raw` +
//!    `create_texture_from_hal`) and shown by Slint as an `Image`, with a
//!    Slint overlay drawn on top. Slint's frame hook picks the newest
//!    finished frame; an image goes back to the renderer only after wgpu
//!    reports the GPU work that used it as done.
//!
//! `SPIKE_SECONDS=n` exits after n seconds (for measurements).

use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use ash::vk;
use slint::ComponentHandle;
use wgpu::hal;

slint::slint! {
    #[edition = "1.19"]
    export component App inherits Window {
        title: "Tessera (raw Vulkan in Slint)";
        preferred-width: 1280px;
        preferred-height: 800px;
        background: black;
        in property <image> frame;
        in property <string> stats;
        in property <string> device-info;

        Image {
            width: parent.width;
            height: parent.height;
            source: frame;
            image-fit: contain;
        }

        // A Slint overlay on top of the raw Vulkan frame.
        Rectangle {
            x: 24px;
            y: 24px;
            width: 520px;
            height: box.preferred-height;
            background: #14161be6;
            border-radius: 14px;
            drop-shadow-blur: 24px;
            drop-shadow-color: #00000080;
            box := VerticalLayout {
                padding: 18px;
                spacing: 6px;
                HorizontalLayout {
                    spacing: 10px;
                    alignment: start;
                    dot := Rectangle {
                        width: 12px;
                        height: 12px;
                        y: 6px;
                        border-radius: 6px;
                        background: #4f9dff;
                        opacity: 0.4 + 0.6 * abs(sin(animation-tick() / 1s * 180deg));
                    }
                    Text { text: "Raw Vulkan → wgpu → Slint"; color: white; font-size: 20px; }
                }
                Text { text: device-info; color: #9aa0ab; font-size: 14px; wrap: word-wrap; }
                Text { text: stats; color: #dcdcdc; font-size: 14px; font-family: "Consolas"; wrap: word-wrap; }
            }
        }
    }
}

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const SLOTS: usize = 3;
const FORMAT: vk::Format = vk::Format::R8G8B8A8_UNORM;

const SHADER: &str = r#"
struct Pc { time: f32, width: f32, height: f32, pad: f32 };
var<immediate> pc: Pc;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4(p[i], 0.0, 1.0);
}

@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pos.xy / vec2(pc.width, pc.height);
    let t = pc.time;
    var v = sin(uv.x * 10.0 + t) + sin(uv.y * 10.0 + t * 1.3) + sin((uv.x + uv.y) * 10.0 + t * 0.7);
    let c = vec2(uv.x - 0.5 + 0.3 * sin(t * 0.5), uv.y - 0.5 + 0.3 * cos(t * 0.3));
    v += sin(sqrt(dot(c, c) * 400.0) - t * 2.0);
    let k = v * 3.14159;
    let col = vec3(0.5 + 0.5 * sin(k), 0.5 + 0.5 * sin(k + 2.094), 0.5 + 0.5 * sin(k + 4.188));
    // A moving bar, so dropped or repeated frames are visible.
    let bar = step(abs(uv.x - fract(t * 0.25)), 0.004);
    return vec4(mix(col * 0.85, vec3(1.0), bar), 1.0);
}
"#;

/// Where each of the three images is in its life.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Slot {
    /// The renderer may draw into it.
    Free,
    /// Being drawn.
    Rendering,
    /// Finished frame `n`, not yet shown.
    Ready(u64),
    /// Shown by Slint in the current frame.
    Displayed,
    /// Replaced on screen; waiting for wgpu to finish the frames that used it.
    Releasing,
}

struct Shared {
    slots: Mutex<[Slot; SLOTS]>,
    stop: AtomicBool,
    rendered: AtomicU64,
    gpu_micros: AtomicU64,
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // --- 1. Our own Vulkan device, wrapped for wgpu ------------------------
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapters = spin_on::spin_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    let adapter = adapters
        .iter()
        .find(|a| a.get_info().device_type == wgpu::DeviceType::DiscreteGpu)
        .or(adapters.first())
        .context("no Vulkan adapter")?
        .clone();
    log::info!("adapter: {}", adapter.get_info().name);

    let features = wgpu::Features::empty();
    let limits = wgpu::Limits::default();
    let desc = wgpu::DeviceDescriptor {
        label: Some("tessera"),
        required_features: features,
        required_limits: limits.clone(),
        ..Default::default()
    };
    let (open_device, raw, family, interlock) = unsafe {
        let hal_adapter = adapter
            .as_hal::<hal::api::Vulkan>()
            .context("not a Vulkan adapter")?;
        create_device(&hal_adapter, features, &limits)?
    };
    let (device, queue) = unsafe { adapter.create_device_from_hal(open_device, &desc)? };
    let device_info = format!(
        "{} · our VkDevice with VK_EXT_fragment_shader_interlock {} · renderer on queue 1, wgpu/Slint on queue 0",
        adapter.get_info().name,
        if interlock { "enabled" } else { "unsupported" }
    );
    log::info!("{device_info}");

    // --- 2. Slint renders with that device ----------------------------------
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .require_wgpu_30(slint::wgpu_30::WGPUConfiguration::Manual {
            instance: instance.clone(),
            adapter: adapter.clone(),
            device: device.clone(),
            queue: queue.clone(),
        })
        .select()
        .context("selecting Slint's wgpu renderer")?;
    let ui = App::new()?;
    ui.set_device_info(device_info.into());

    // --- 3. The raw Vulkan renderer -----------------------------------------
    let renderer = Renderer::new(raw.clone(), family, adapter_memory(&adapter)?)?;
    renderer.prime()?; // every image starts in SHADER_READ_ONLY_OPTIMAL

    // --- 4. Wrap each VkImage as a wgpu texture, then a Slint image --------
    let images: Vec<slint::Image> = renderer
        .images
        .iter()
        .zip(&renderer.memory)
        .map(|(&img, &mem)| unsafe { wrap_image(&device, img, mem) })
        .map(|t| slint::Image::try_from(t).map_err(|e| anyhow!("importing texture: {e:?}")))
        .collect::<Result<_>>()?;

    let shared = Arc::new(Shared {
        slots: Mutex::new([Slot::Free; SLOTS]),
        stop: AtomicBool::new(false),
        rendered: AtomicU64::new(0),
        gpu_micros: AtomicU64::new(0),
    });
    let thread = {
        let shared = shared.clone();
        std::thread::spawn(move || renderer.run(&shared).map(|_| renderer))
    };

    // Slint's frame hook: show the newest finished frame.
    {
        let weak = ui.as_weak();
        let shared = shared.clone();
        let queue = queue.clone();
        let started = Instant::now();
        let limit = std::env::var("SPIKE_SECONDS")
            .ok()
            .and_then(|s| s.parse::<f64>().ok());
        let mut stats = DisplayStats::new();
        ui.window()
            .set_rendering_notifier(move |state, _| {
                let Some(ui) = weak.upgrade() else { return };
                match state {
                    slint::RenderingState::BeforeRendering => {
                        let mut slots = shared.slots.lock().unwrap();
                        let newest = (0..SLOTS)
                            .filter_map(|i| {
                                if let Slot::Ready(n) = slots[i] {
                                    Some((n, i))
                                } else {
                                    None
                                }
                            })
                            .max();
                        let mut shown_new = false;
                        if let Some((n, i)) = newest {
                            for s in slots.iter_mut() {
                                match *s {
                                    Slot::Displayed => *s = Slot::Releasing,
                                    // Older finished frames are skipped.
                                    Slot::Ready(m) if m < n => *s = Slot::Releasing,
                                    _ => {}
                                }
                            }
                            slots[i] = Slot::Displayed;
                            if let Some(img) = images.get(i) {
                                ui.set_frame(img.clone());
                            }
                            shown_new = true;
                        }
                        drop(slots);
                        if let Some(line) = stats.record(shown_new, &shared) {
                            log::info!("{line}");
                            ui.set_stats(line.into());
                        }
                    }
                    slint::RenderingState::AfterRendering => {
                        // Images taken off screen go back to the renderer once
                        // the GPU work submitted so far (which used them) is done.
                        let releasing: Vec<usize> = {
                            let slots = shared.slots.lock().unwrap();
                            (0..SLOTS)
                                .filter(|&i| slots[i] == Slot::Releasing)
                                .collect()
                        };
                        if !releasing.is_empty() {
                            let shared = shared.clone();
                            queue.on_submitted_work_done(move || {
                                let mut slots = shared.slots.lock().unwrap();
                                for i in releasing {
                                    if slots[i] == Slot::Releasing {
                                        slots[i] = Slot::Free;
                                    }
                                }
                            });
                        }
                        if limit.is_some_and(|l| started.elapsed().as_secs_f64() > l) {
                            let _ = slint::quit_event_loop();
                        }
                        ui.window().request_redraw();
                    }
                    _ => {}
                }
            })
            .map_err(|e| anyhow!("rendering notifier: {e:?}"))?;
    }

    // Tear down in order even if the event loop failed.
    let run_result = ui.run();

    // Stop the renderer and let the GPU finish before its objects go. The
    // images belong to wgpu (see `wrap_image`) and the VkDevice is never
    // destroyed (see `create_device`), so nothing else needs ordering.
    shared.stop.store(true, Ordering::Relaxed);
    let renderer = thread
        .join()
        .map_err(|_| anyhow!("renderer thread panicked"))??;
    unsafe { raw.device_wait_idle()? };
    drop(renderer);
    log::info!("exited cleanly");
    run_result.map_err(Into::into)
}

/// Create the VkDevice ourselves: everything wgpu needs, plus a second queue
/// for our renderer and an extension wgpu doesn't use.
unsafe fn create_device(
    hal_adapter: &hal::vulkan::Adapter,
    features: wgpu::Features,
    limits: &wgpu::Limits,
) -> Result<(hal::OpenDevice<hal::api::Vulkan>, ash::Device, u32, bool)> {
    let instance = hal_adapter.shared_instance().raw_instance();
    let phys = hal_adapter.raw_physical_device();

    let families = unsafe { instance.get_physical_device_queue_family_properties(phys) };
    let family = families
        .iter()
        .position(|f| f.queue_flags.contains(vk::QueueFlags::GRAPHICS) && f.queue_count >= 2)
        .context("no graphics queue family with two queues")? as u32;

    let mut extensions = hal_adapter.required_device_extensions(features);
    let ext_props = unsafe { instance.enumerate_device_extension_properties(phys)? };
    let has_ext = |name: &CStr| {
        ext_props
            .iter()
            .any(|e| e.extension_name_as_c_str() == Ok(name))
    };
    let interlock_name = ash::ext::fragment_shader_interlock::NAME;
    let mut supported = vk::PhysicalDeviceFragmentShaderInterlockFeaturesEXT::default();
    if has_ext(interlock_name) {
        let mut f2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut supported);
        unsafe { instance.get_physical_device_features2(phys, &mut f2) };
    }
    let interlock = supported.fragment_shader_pixel_interlock == vk::TRUE;
    if interlock {
        extensions.push(interlock_name);
    }

    let mut pdf = hal_adapter.physical_device_features(&extensions, features);
    let priorities = [1.0f32, 1.0];
    let queue_info = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(family)
        .queue_priorities(&priorities)];
    let ext_ptrs: Vec<*const i8> = extensions.iter().map(|e| e.as_ptr()).collect();
    let mut interlock_features = vk::PhysicalDeviceFragmentShaderInterlockFeaturesEXT::default()
        .fragment_shader_pixel_interlock(true);
    let mut info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_info)
        .enabled_extension_names(&ext_ptrs);
    info = pdf.add_to_device_create(info);
    if interlock {
        info = info.push_next(&mut interlock_features);
    }
    let raw = unsafe { instance.create_device(phys, &info, None)? };

    let open = unsafe {
        hal_adapter.device_from_raw(
            raw.clone(),
            // Never destroy the VkDevice; the OS reclaims it at exit. With
            // `WGPUConfiguration::Manual`, Slint's backend keeps its clones of
            // the wgpu device in global state until the process exits, and
            // destroying the device that late (after the NVIDIA driver has
            // begun unloading) crashes in nvoglv64.dll. This happens with a
            // device wgpu created too; leaking it, or skipping exit cleanup,
            // avoids it.
            Some(Box::new(|| {})),
            &extensions,
            features,
            limits,
            &wgpu::MemoryHints::default(),
            family,
            0,
        )?
    };
    Ok((open, raw, family, interlock))
}

fn adapter_memory(adapter: &wgpu::Adapter) -> Result<vk::PhysicalDeviceMemoryProperties> {
    unsafe {
        let hal_adapter = adapter
            .as_hal::<hal::api::Vulkan>()
            .context("not a Vulkan adapter")?;
        let instance = hal_adapter.shared_instance().raw_instance();
        Ok(instance.get_physical_device_memory_properties(hal_adapter.raw_physical_device()))
    }
}

/// Wrap one of our images as a wgpu texture. wgpu takes ownership of the
/// image and its memory and destroys them when its last reference goes:
/// Slint can keep textures alive until the process exits, so we must not
/// destroy them ourselves.
unsafe fn wrap_image(
    device: &wgpu::Device,
    image: vk::Image,
    memory: vk::DeviceMemory,
) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: WIDTH,
        height: HEIGHT,
        depth_or_array_layers: 1,
    };
    let hal_desc = hal::TextureDescriptor {
        label: Some("raw vulkan frame"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUses::RESOURCE | wgpu::TextureUses::COLOR_TARGET,
        memory_flags: hal::MemoryFlags::empty(),
        view_formats: vec![],
    };
    let hal_texture = unsafe {
        let hal_device = device.as_hal::<hal::api::Vulkan>().expect("Vulkan device");
        hal_device.texture_from_raw(
            image,
            &hal_desc,
            None,
            hal::vulkan::TextureMemory::Dedicated(memory),
        )
    };
    unsafe {
        device.create_texture_from_hal::<hal::api::Vulkan>(
            hal_texture,
            &wgpu::TextureDescriptor {
                label: Some("raw vulkan frame"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            },
            // Our render pass leaves every image in SHADER_READ_ONLY_OPTIMAL.
            wgpu::TextureUses::RESOURCE,
        )
    }
}

/// Display-side numbers, logged every few seconds.
struct DisplayStats {
    since: Instant,
    last: Option<Instant>,
    frames: u32,
    new: u32,
    worst: Duration,
    rendered_at_start: u64,
}

impl DisplayStats {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            last: None,
            frames: 0,
            new: 0,
            worst: Duration::ZERO,
            rendered_at_start: 0,
        }
    }

    fn record(&mut self, shown_new: bool, shared: &Shared) -> Option<String> {
        let now = Instant::now();
        if let Some(prev) = self.last {
            self.worst = self.worst.max(now - prev);
        }
        self.last = Some(now);
        self.frames += 1;
        self.new += shown_new as u32;
        let elapsed = (now - self.since).as_secs_f64();
        if elapsed < 3.0 {
            return None;
        }
        let rendered = shared.rendered.load(Ordering::Relaxed);
        let made = rendered - self.rendered_at_start;
        let gpu = shared.gpu_micros.swap(0, Ordering::Relaxed) as f64 / made.max(1) as f64 / 1000.0;
        let line = format!(
            "renderer: {:.2} frames/s, {gpu:.2} ms per frame (submit to fence)\nSlint: {:.1} fps, {:.1} new frames/s, worst gap {:.1} ms",
            made as f64 / elapsed,
            self.frames as f64 / elapsed,
            self.new as f64 / elapsed,
            self.worst.as_secs_f64() * 1000.0
        );
        *self = Self::new();
        self.last = Some(now);
        self.rendered_at_start = rendered;
        Some(line)
    }
}

// ----- The raw Vulkan renderer -----------------------------------------------

struct Renderer {
    device: ash::Device,
    queue: vk::Queue,
    pool: vk::CommandPool,
    cmds: Vec<vk::CommandBuffer>,
    fence: vk::Fence,
    images: Vec<vk::Image>,
    memory: Vec<vk::DeviceMemory>,
    views: Vec<vk::ImageView>,
    framebuffers: Vec<vk::Framebuffer>,
    render_pass: vk::RenderPass,
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    module: vk::ShaderModule,
}

// Vulkan handles are plain values; the device is used from one thread at a
// time per object, and our queue (index 1) is ours alone.
unsafe impl Send for Renderer {}

impl Renderer {
    fn new(
        device: ash::Device,
        family: u32,
        mem: vk::PhysicalDeviceMemoryProperties,
    ) -> Result<Self> {
        unsafe {
            let queue = device.get_device_queue(family, 1);
            let pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            let cmds = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(pool)
                    .command_buffer_count(SLOTS as u32),
            )?;
            let fence = device.create_fence(&vk::FenceCreateInfo::default(), None)?;

            let attachment = [vk::AttachmentDescription::default()
                .format(FORMAT)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::CLEAR)
                .store_op(vk::AttachmentStoreOp::STORE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .final_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let color_ref = [vk::AttachmentReference::default()
                .attachment(0)
                .layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)];
            let subpass = [vk::SubpassDescription::default()
                .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
                .color_attachments(&color_ref)];
            let deps = [
                vk::SubpassDependency::default()
                    .src_subpass(vk::SUBPASS_EXTERNAL)
                    .dst_subpass(0)
                    .src_stage_mask(
                        vk::PipelineStageFlags::FRAGMENT_SHADER
                            | vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT,
                    )
                    .dst_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                    .dst_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE),
                vk::SubpassDependency::default()
                    .src_subpass(0)
                    .dst_subpass(vk::SUBPASS_EXTERNAL)
                    .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT)
                    .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE)
                    .dst_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER)
                    .dst_access_mask(vk::AccessFlags::SHADER_READ),
            ];
            let render_pass = device.create_render_pass(
                &vk::RenderPassCreateInfo::default()
                    .attachments(&attachment)
                    .subpasses(&subpass)
                    .dependencies(&deps),
                None,
            )?;

            let (mut images, mut memory, mut views, mut framebuffers) =
                (vec![], vec![], vec![], vec![]);
            for _ in 0..SLOTS {
                let image = device.create_image(
                    &vk::ImageCreateInfo::default()
                        .image_type(vk::ImageType::TYPE_2D)
                        .format(FORMAT)
                        .extent(vk::Extent3D {
                            width: WIDTH,
                            height: HEIGHT,
                            depth: 1,
                        })
                        .mip_levels(1)
                        .array_layers(1)
                        .samples(vk::SampleCountFlags::TYPE_1)
                        .tiling(vk::ImageTiling::OPTIMAL)
                        .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED)
                        .initial_layout(vk::ImageLayout::UNDEFINED),
                    None,
                )?;
                let req = device.get_image_memory_requirements(image);
                let type_index = (0..mem.memory_type_count)
                    .find(|&i| {
                        req.memory_type_bits & (1 << i) != 0
                            && mem.memory_types[i as usize]
                                .property_flags
                                .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
                    })
                    .context("no device-local memory")?;
                let m = device.allocate_memory(
                    &vk::MemoryAllocateInfo::default()
                        .allocation_size(req.size)
                        .memory_type_index(type_index),
                    None,
                )?;
                device.bind_image_memory(image, m, 0)?;
                let view = device.create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(FORMAT)
                        .subresource_range(vk::ImageSubresourceRange {
                            aspect_mask: vk::ImageAspectFlags::COLOR,
                            base_mip_level: 0,
                            level_count: 1,
                            base_array_layer: 0,
                            layer_count: 1,
                        }),
                    None,
                )?;
                let fb = device.create_framebuffer(
                    &vk::FramebufferCreateInfo::default()
                        .render_pass(render_pass)
                        .attachments(std::slice::from_ref(&view))
                        .width(WIDTH)
                        .height(HEIGHT)
                        .layers(1),
                    None,
                )?;
                images.push(image);
                memory.push(m);
                views.push(view);
                framebuffers.push(fb);
            }

            // Shader: WGSL -> SPIR-V with naga, then a plain VkShaderModule.
            let spirv = compile_spirv(SHADER)?;
            let module = device
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&spirv), None)?;
            let push = [vk::PushConstantRange::default()
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
                .size(16)];
            let layout = device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&push),
                None,
            )?;
            let stages = [
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::VERTEX)
                    .module(module)
                    .name(c"vs"),
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::FRAGMENT)
                    .module(module)
                    .name(c"fs"),
            ];
            let viewport = [vk::Viewport {
                x: 0.0,
                y: 0.0,
                width: WIDTH as f32,
                height: HEIGHT as f32,
                min_depth: 0.0,
                max_depth: 1.0,
            }];
            let scissor = [vk::Rect2D {
                offset: vk::Offset2D::default(),
                extent: vk::Extent2D {
                    width: WIDTH,
                    height: HEIGHT,
                },
            }];
            let blend = [vk::PipelineColorBlendAttachmentState::default()
                .color_write_mask(vk::ColorComponentFlags::RGBA)];
            let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
            let input_assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
                .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let viewport_state = vk::PipelineViewportStateCreateInfo::default()
                .viewports(&viewport)
                .scissors(&scissor);
            let raster = vk::PipelineRasterizationStateCreateInfo::default()
                .polygon_mode(vk::PolygonMode::FILL)
                .cull_mode(vk::CullModeFlags::NONE)
                .line_width(1.0);
            let multisample = vk::PipelineMultisampleStateCreateInfo::default()
                .rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let color_blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend);
            let pipeline_info = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vertex_input)
                .input_assembly_state(&input_assembly)
                .viewport_state(&viewport_state)
                .rasterization_state(&raster)
                .multisample_state(&multisample)
                .color_blend_state(&color_blend)
                .layout(layout)
                .render_pass(render_pass)
                .subpass(0);
            let pipeline = device
                .create_graphics_pipelines(vk::PipelineCache::null(), &[pipeline_info], None)
                .map_err(|(_, e)| e)?[0];

            Ok(Self {
                device,
                queue,
                pool,
                cmds,
                fence,
                images,
                memory,
                views,
                framebuffers,
                render_pass,
                layout,
                pipeline,
                module,
            })
        }
    }

    /// Draw one frame into image `i` and wait for it.
    fn draw(&self, i: usize, time: f32) -> Result<()> {
        unsafe {
            let cmd = self.cmds[i];
            self.device
                .reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())?;
            self.device.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
            let clear = [vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0.0, 0.0, 0.0, 1.0],
                },
            }];
            self.device.cmd_begin_render_pass(
                cmd,
                &vk::RenderPassBeginInfo::default()
                    .render_pass(self.render_pass)
                    .framebuffer(self.framebuffers[i])
                    .render_area(vk::Rect2D {
                        offset: vk::Offset2D::default(),
                        extent: vk::Extent2D {
                            width: WIDTH,
                            height: HEIGHT,
                        },
                    })
                    .clear_values(&clear),
                vk::SubpassContents::INLINE,
            );
            self.device
                .cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
            let pc: [f32; 4] = [time, WIDTH as f32, HEIGHT as f32, 0.0];
            let bytes: Vec<u8> = pc.iter().flat_map(|f| f.to_ne_bytes()).collect();
            self.device.cmd_push_constants(
                cmd,
                self.layout,
                vk::ShaderStageFlags::FRAGMENT,
                0,
                &bytes,
            );
            self.device.cmd_draw(cmd, 3, 1, 0, 0);
            self.device.cmd_end_render_pass(cmd);
            self.device.end_command_buffer(cmd)?;
            self.device.queue_submit(
                self.queue,
                &[vk::SubmitInfo::default().command_buffers(&[cmd])],
                self.fence,
            )?;
            self.device.wait_for_fences(&[self.fence], true, u64::MAX)?;
            self.device.reset_fences(&[self.fence])?;
        }
        Ok(())
    }

    /// Render every image once so all start in the layout wgpu is told about.
    fn prime(&self) -> Result<()> {
        for i in 0..SLOTS {
            self.draw(i, 0.0)?;
        }
        Ok(())
    }

    /// The render thread: draw frames at 59.94 Hz (or `SPIKE_HZ`) into free images.
    fn run(&self, shared: &Shared) -> Result<()> {
        // SPIKE_HZ overrides the rate (e.g. 30 for a 30 fps game, 50 for PAL).
        let hz = std::env::var("SPIKE_HZ")
            .ok()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(60000.0 / 1001.0);
        let period = Duration::from_secs_f64(1.0 / hz);
        let start = Instant::now();
        let mut next = start;
        let mut frame = 0u64;
        while !shared.stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            if now < next {
                std::thread::sleep((next - now).min(Duration::from_millis(1)));
                continue;
            }
            let slot = {
                let mut slots = shared.slots.lock().unwrap();
                let free = (0..SLOTS).find(|&i| slots[i] == Slot::Free);
                if let Some(i) = free {
                    slots[i] = Slot::Rendering;
                }
                free
            };
            let Some(i) = slot else {
                // Display hasn't released an image yet: a real core would
                // stall or drop here. Try again shortly.
                std::thread::sleep(Duration::from_micros(500));
                continue;
            };
            let t = Instant::now();
            self.draw(i, (frame as f64 * period.as_secs_f64()) as f32)?;
            shared
                .gpu_micros
                .fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
            frame += 1;
            shared.rendered.store(frame, Ordering::Relaxed);
            shared.slots.lock().unwrap()[i] = Slot::Ready(frame);
            next += period;
            if Instant::now() > next + period * 4 {
                next = Instant::now(); // fell far behind; don't try to catch up
            }
        }
        Ok(())
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe {
            let d = &self.device;
            d.destroy_pipeline(self.pipeline, None);
            d.destroy_pipeline_layout(self.layout, None);
            d.destroy_shader_module(self.module, None);
            for &fb in &self.framebuffers {
                d.destroy_framebuffer(fb, None);
            }
            for &v in &self.views {
                d.destroy_image_view(v, None);
            }
            // The images and their memory belong to wgpu (see `wrap_image`).
            d.destroy_render_pass(self.render_pass, None);
            d.destroy_fence(self.fence, None);
            d.destroy_command_pool(self.pool, None);
        }
    }
}

fn compile_spirv(src: &str) -> Result<Vec<u32>> {
    use wgpu::naga;
    let module =
        naga::front::wgsl::parse_str(src).map_err(|e| anyhow!("{}", e.emit_to_string(src)))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| anyhow!("{e:?}"))?;
    let spirv =
        naga::back::spv::write_vec(&module, &info, &naga::back::spv::Options::default(), None)?;
    if spirv.is_empty() {
        bail!("empty SPIR-V");
    }
    Ok(spirv)
}
