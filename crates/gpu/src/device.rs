//! The GPU device Tessera owns.
//!
//! Tessera creates the `VkDevice` itself with `ash`, so it can ask for what
//! wgpu doesn't (a second graphics queue for raw Vulkan renderers, and
//! `VK_EXT_fragment_shader_interlock` where the GPU has it). wgpu wraps the
//! device, and the app hands it to Slint, so the UI, the game pass and raw
//! renderers all share one device. Proven in two prototypes
//! first, for desktop and Android; see `docs/research/gui-evaluation.md`.

use std::ffi::CStr;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result};
use ash::vk;
use wgpu::hal;

/// The device, as wgpu sees it and as raw Vulkan.
pub struct GpuDevice {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    /// Queue 0 of [`Self::queue_family`], used by wgpu (and so by Slint).
    pub queue: wgpu::Queue,
    raw: ash::Device,
    queue_family: u32,
    second_queue: bool,
    shader_interlock: bool,
    info: String,
}

/// One device per process, never destroyed (see [`create_device`]). Android
/// can destroy an activity and start a new one in the same process; making
/// a new device each time would leak one per restart.
static DEVICE: Mutex<Option<Arc<GpuDevice>>> = Mutex::new(None);

impl GpuDevice {
    /// This process's device, created on first use.
    pub fn get() -> Result<Arc<Self>> {
        let mut slot = DEVICE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(dev) = slot.as_ref() {
            log::info!("gpu: reusing the device");
            return Ok(dev.clone());
        }
        let dev = Arc::new(Self::create()?);
        *slot = Some(dev.clone());
        Ok(dev)
    }

    fn create() -> Result<Self> {
        let t = Instant::now();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapters = spin_on::spin_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
        let adapter = adapters
            .iter()
            .find(|a| a.get_info().device_type == wgpu::DeviceType::DiscreteGpu)
            .or(adapters.first())
            .context("no Vulkan GPU")?
            .clone();
        // Ask for what this GPU supports, not wgpu's desktop defaults, which
        // mobile GPUs don't all meet.
        let features = wgpu::Features::empty();
        let limits = adapter.limits();
        let desc = wgpu::DeviceDescriptor {
            label: Some("tessera"),
            required_features: features,
            required_limits: limits.clone(),
            ..Default::default()
        };
        // SAFETY: the adapter is a Vulkan one (checked by `as_hal`), and the
        // device is created from it with the extensions and features wgpu
        // asks for.
        let created = unsafe {
            let hal_adapter = adapter
                .as_hal::<hal::api::Vulkan>()
                .context("not a Vulkan adapter")?;
            create_device(&hal_adapter, features, &limits)?
        };
        // SAFETY: `open` was made from this adapter.
        let (device, queue) = unsafe { adapter.create_device_from_hal(created.open, &desc)? };

        let a = adapter.get_info();
        // The driver string can be several lines; its date is the useful part.
        let driver = a
            .driver_info
            .lines()
            .find_map(|l| l.strip_prefix("Date: "))
            .unwrap_or(&a.driver_info);
        let info = format!(
            "{} ({} {}) · {} · fragment shader interlock {}",
            a.name,
            a.driver,
            driver,
            if created.second_queue {
                "2 queues"
            } else {
                "1 queue"
            },
            if created.shader_interlock {
                "on"
            } else {
                "unsupported"
            },
        );
        log::info!(
            "gpu: {info}; created in {:.0} ms",
            t.elapsed().as_secs_f64() * 1000.0
        );
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            raw: created.raw,
            queue_family: created.family,
            second_queue: created.second_queue,
            shader_interlock: created.shader_interlock,
            info,
        })
    }

    /// The raw device, for renderers that use Vulkan directly.
    pub fn raw(&self) -> &ash::Device {
        &self.raw
    }

    /// The graphics queue family wgpu uses (queue 0).
    pub fn queue_family(&self) -> u32 {
        self.queue_family
    }

    /// Whether queue 1 of [`Self::queue_family`] exists, for a raw renderer
    /// that runs beside wgpu.
    pub fn has_second_queue(&self) -> bool {
        self.second_queue
    }

    /// Whether `VK_EXT_fragment_shader_interlock` is enabled.
    pub fn has_shader_interlock(&self) -> bool {
        self.shader_interlock
    }

    /// GPU, driver and device options, for logs and about screens.
    pub fn info(&self) -> &str {
        &self.info
    }
}

struct Created {
    open: hal::OpenDevice<hal::api::Vulkan>,
    raw: ash::Device,
    family: u32,
    second_queue: bool,
    shader_interlock: bool,
}

/// Create the VkDevice: everything wgpu needs, plus a second queue and an
/// extension wgpu doesn't use.
///
/// # Safety
/// `hal_adapter` must be valid; `features` and `limits` must be supported
/// by it.
unsafe fn create_device(
    hal_adapter: &hal::vulkan::Adapter,
    features: wgpu::Features,
    limits: &wgpu::Limits,
) -> Result<Created> {
    let instance = hal_adapter.shared_instance().raw_instance();
    let phys = hal_adapter.raw_physical_device();

    let families = unsafe { instance.get_physical_device_queue_family_properties(phys) };
    let family = families
        .iter()
        .position(|f| f.queue_flags.contains(vk::QueueFlags::GRAPHICS))
        .context("no graphics queue family")?;
    let second_queue = families[family].queue_count >= 2;
    let family = family as u32;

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
    let shader_interlock = supported.fragment_shader_pixel_interlock == vk::TRUE;
    if shader_interlock {
        extensions.push(interlock_name);
    }

    let mut pdf = hal_adapter.physical_device_features(&extensions, features);
    let priorities = [1.0f32, 1.0];
    let queue_count = if second_queue { 2 } else { 1 };
    let queue_info = [vk::DeviceQueueCreateInfo::default()
        .queue_family_index(family)
        .queue_priorities(&priorities[..queue_count])];
    let ext_ptrs: Vec<*const std::ffi::c_char> = extensions.iter().map(|e| e.as_ptr()).collect();
    let mut interlock_features = vk::PhysicalDeviceFragmentShaderInterlockFeaturesEXT::default()
        .fragment_shader_pixel_interlock(true);
    let mut info = vk::DeviceCreateInfo::default()
        .queue_create_infos(&queue_info)
        .enabled_extension_names(&ext_ptrs);
    info = pdf.add_to_device_create(info);
    if shader_interlock {
        info = info.push_next(&mut interlock_features);
    }
    let raw = unsafe { instance.create_device(phys, &info, None)? };

    let open = unsafe {
        hal_adapter.device_from_raw(
            raw.clone(),
            // Never destroy the VkDevice; the OS reclaims it at exit. Slint
            // keeps its clones of the wgpu device in global state until the
            // process ends, and destroying the device that late (after the
            // NVIDIA driver has begun unloading) crashed in nvoglv64.dll.
            Some(Box::new(|| {})),
            &extensions,
            features,
            limits,
            &wgpu::MemoryHints::default(),
            family,
            0,
        )?
    };
    Ok(Created {
        open,
        raw,
        family,
        second_queue,
        shader_interlock,
    })
}

/// Where there's no Vulkan (macOS without MoltenVK), a device on the
/// platform's own API (Metal) for Slint and the app's renderers, asking
/// for what the GPU supports as the Vulkan one does. Left to itself Slint
/// asks for wgpu's defaults, which allow no storage buffers in fragment
/// shaders, and the PlayStation's renderer needs one.
pub fn native_device() -> Result<(wgpu::Instance, wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY - wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = spin_on::spin_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .context("no GPU")?;
    let (device, queue) = spin_on::spin_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("tessera"),
        required_limits: adapter.limits(),
        ..Default::default()
    }))
    .context("making the GPU device")?;
    log::info!("gpu: {:?} on {:?}", adapter.get_info().name, adapter.get_info().backend);
    Ok((instance, adapter, device, queue))
}
