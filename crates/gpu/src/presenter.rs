use std::ffi::{CStr, c_char};

use anyhow::{Context, Result, anyhow, bail};
use ash::{khr, vk};
use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use tessera_core::Framebuffer;

/// Swapchain + the minimal resources needed to blit a framebuffer to screen.
///
/// One frame in flight: simple and plenty for a software-rendered stub.
/// Per-frame resources get multiplied when real GPU emulation arrives.
pub struct Presenter {
    _entry: ash::Entry,
    instance: ash::Instance,
    surface_fn: khr::surface::Instance,
    surface: vk::SurfaceKHR,
    physical: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    swapchain_fn: khr::swapchain::Device,
    swapchain: Swapchain,
    cmd_pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    image_available: vk::Semaphore,
    in_flight: vk::Fence,
    source: Option<SourceImage>,
    needs_recreate: bool,
}

struct Swapchain {
    handle: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    extent: vk::Extent2D,
    /// One per swapchain image: a present may still be reading the previous
    /// use of the semaphore when the same image index comes around again.
    render_finished: Vec<vk::Semaphore>,
}

/// Device-local copy of the emulated framebuffer plus its upload buffer.
struct SourceImage {
    width: u32,
    height: u32,
    image: vk::Image,
    image_mem: vk::DeviceMemory,
    staging: vk::Buffer,
    staging_mem: vk::DeviceMemory,
    staging_ptr: *mut u8,
}

impl Presenter {
    pub fn new(display: RawDisplayHandle, window: RawWindowHandle, width: u32, height: u32) -> Result<Self> {
        unsafe {
            let entry = ash::Entry::load().context("Vulkan loader not found; is a Vulkan driver installed?")?;

            let app_name = c"Tessera";
            let app_info = vk::ApplicationInfo::default()
                .application_name(app_name)
                .application_version(vk::make_api_version(0, 0, 1, 0))
                .engine_name(app_name)
                .api_version(vk::API_VERSION_1_1);

            let mut extensions: Vec<*const c_char> =
                ash_window::enumerate_required_extensions(display)?.to_vec();
            let mut flags = vk::InstanceCreateFlags::empty();
            // MoltenVK (macOS) is a "portability" implementation and must be opted into.
            if has_instance_extension(&entry, vk::KHR_PORTABILITY_ENUMERATION_NAME) {
                extensions.push(vk::KHR_PORTABILITY_ENUMERATION_NAME.as_ptr());
                flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
            }

            let instance = entry.create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&app_info)
                    .enabled_extension_names(&extensions)
                    .flags(flags),
                None,
            )?;

            let surface = ash_window::create_surface(&entry, &instance, display, window, None)?;
            let surface_fn = khr::surface::Instance::new(&entry, &instance);

            let (physical, queue_family) = pick_device(&instance, &surface_fn, surface)?;
            let props = instance.get_physical_device_properties(physical);
            log::info!(
                "Vulkan device: {}",
                CStr::from_ptr(props.device_name.as_ptr()).to_string_lossy()
            );

            let priorities = [1.0];
            let queue_info = [vk::DeviceQueueCreateInfo::default()
                .queue_family_index(queue_family)
                .queue_priorities(&priorities)];
            let mut device_exts = vec![vk::KHR_SWAPCHAIN_NAME.as_ptr()];
            if has_device_extension(&instance, physical, vk::KHR_PORTABILITY_SUBSET_NAME) {
                device_exts.push(vk::KHR_PORTABILITY_SUBSET_NAME.as_ptr());
            }
            let device = instance.create_device(
                physical,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queue_info)
                    .enabled_extension_names(&device_exts),
                None,
            )?;
            let queue = device.get_device_queue(queue_family, 0);
            let swapchain_fn = khr::swapchain::Device::new(&instance, &device);

            let swapchain = create_swapchain(
                &device,
                &surface_fn,
                &swapchain_fn,
                physical,
                surface,
                vk::Extent2D { width, height },
                vk::SwapchainKHR::null(),
            )?;

            let cmd_pool = device.create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(queue_family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )?;
            let cmd = device.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(cmd_pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0];

            let image_available = device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None)?;
            let in_flight = device.create_fence(
                &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                None,
            )?;

            Ok(Self {
                _entry: entry,
                instance,
                surface_fn,
                surface,
                physical,
                device,
                queue,
                swapchain_fn,
                swapchain,
                cmd_pool,
                cmd,
                image_available,
                in_flight,
                source: None,
                needs_recreate: false,
            })
        }
    }

    /// Tell the presenter the window changed size. Cheap; the swapchain is
    /// rebuilt lazily on the next [`Presenter::present`].
    pub fn resize(&mut self) {
        self.needs_recreate = true;
    }

    /// Upload `frame` and show it. `window_size` is the drawable size in
    /// pixels, used when the surface leaves the extent up to us.
    pub fn present(&mut self, frame: &Framebuffer, window_size: (u32, u32)) -> Result<()> {
        if window_size.0 == 0 || window_size.1 == 0 {
            return Ok(()); // minimized
        }
        unsafe {
            self.device.wait_for_fences(&[self.in_flight], true, u64::MAX)?;

            if self.needs_recreate {
                self.recreate_swapchain(window_size)?;
            }
            self.ensure_source(frame.width, frame.height)?;
            let src = self.source.as_ref().unwrap();
            std::ptr::copy_nonoverlapping(frame.pixels.as_ptr(), src.staging_ptr, frame.pixels.len());

            let index = match self.swapchain_fn.acquire_next_image(
                self.swapchain.handle,
                u64::MAX,
                self.image_available,
                vk::Fence::null(),
            ) {
                Ok((i, suboptimal)) => {
                    self.needs_recreate |= suboptimal;
                    i
                }
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.needs_recreate = true;
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            };

            self.device.reset_fences(&[self.in_flight])?;
            self.record(index as usize)?;

            let wait = [self.image_available];
            let stages = [vk::PipelineStageFlags::TRANSFER];
            let signal = [self.swapchain.render_finished[index as usize]];
            let cmds = [self.cmd];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(&wait)
                .wait_dst_stage_mask(&stages)
                .command_buffers(&cmds)
                .signal_semaphores(&signal);
            self.device.queue_submit(self.queue, &[submit], self.in_flight)?;

            let swapchains = [self.swapchain.handle];
            let indices = [index];
            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(&signal)
                .swapchains(&swapchains)
                .image_indices(&indices);
            match self.swapchain_fn.queue_present(self.queue, &present) {
                Ok(suboptimal) => self.needs_recreate |= suboptimal,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => self.needs_recreate = true,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    unsafe fn record(&self, index: usize) -> Result<()> {
        let d = &self.device;
        let cmd = self.cmd;
        let src = self.source.as_ref().unwrap();
        let dst = self.swapchain.images[index];
        let extent = self.swapchain.extent;

        unsafe {
            d.reset_command_buffer(cmd, vk::CommandBufferResetFlags::empty())?;
            d.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;

            // Staging buffer → source image.
            barrier(d, cmd, src.image, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
            d.cmd_copy_buffer_to_image(
                cmd,
                src.staging,
                src.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[vk::BufferImageCopy::default()
                    .image_subresource(color_layers())
                    .image_extent(vk::Extent3D { width: src.width, height: src.height, depth: 1 })],
            );
            barrier(
                d,
                cmd,
                src.image,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
            );

            // Clear the swapchain image to black, then blit the frame centred.
            barrier(d, cmd, dst, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL);
            d.cmd_clear_color_image(
                cmd,
                dst,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &vk::ClearColorValue { float32: [0.0, 0.0, 0.0, 1.0] },
                &[color_range()],
            );
            let (x0, y0, x1, y1) = fit_rect(src.width, src.height, extent.width, extent.height);
            d.cmd_blit_image(
                cmd,
                src.image,
                vk::ImageLayout::TRANSFER_SRC_OPTIMAL,
                dst,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[vk::ImageBlit::default()
                    .src_subresource(color_layers())
                    .src_offsets([
                        vk::Offset3D::default(),
                        vk::Offset3D { x: src.width as i32, y: src.height as i32, z: 1 },
                    ])
                    .dst_subresource(color_layers())
                    .dst_offsets([vk::Offset3D { x: x0, y: y0, z: 0 }, vk::Offset3D { x: x1, y: y1, z: 1 }])],
                vk::Filter::NEAREST,
            );
            barrier(d, cmd, dst, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::PRESENT_SRC_KHR);

            d.end_command_buffer(cmd)?;
        }
        Ok(())
    }

    unsafe fn recreate_swapchain(&mut self, window_size: (u32, u32)) -> Result<()> {
        unsafe {
            self.device.device_wait_idle()?;
            let new = create_swapchain(
                &self.device,
                &self.surface_fn,
                &self.swapchain_fn,
                self.physical,
                self.surface,
                vk::Extent2D { width: window_size.0, height: window_size.1 },
                self.swapchain.handle,
            )?;
            let old = std::mem::replace(&mut self.swapchain, new);
            destroy_swapchain(&self.device, &self.swapchain_fn, old);
        }
        self.needs_recreate = false;
        Ok(())
    }

    unsafe fn ensure_source(&mut self, width: u32, height: u32) -> Result<()> {
        if self.source.as_ref().is_some_and(|s| s.width == width && s.height == height) {
            return Ok(());
        }
        unsafe {
            self.device.device_wait_idle()?;
            if let Some(old) = self.source.take() {
                destroy_source(&self.device, old);
            }
            let d = &self.device;
            let mem_props = self.instance.get_physical_device_memory_properties(self.physical);

            let image = d.create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(vk::Format::R8G8B8A8_UNORM)
                    .extent(vk::Extent3D { width, height, depth: 1 })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::TRANSFER_SRC)
                    .initial_layout(vk::ImageLayout::UNDEFINED),
                None,
            )?;
            let req = d.get_image_memory_requirements(image);
            let image_mem = d.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(find_memory(&mem_props, req, vk::MemoryPropertyFlags::DEVICE_LOCAL)?),
                None,
            )?;
            d.bind_image_memory(image, image_mem, 0)?;

            let size = (width * height * 4) as u64;
            let staging = d.create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size)
                    .usage(vk::BufferUsageFlags::TRANSFER_SRC)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )?;
            let req = d.get_buffer_memory_requirements(staging);
            let staging_mem = d.allocate_memory(
                &vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(find_memory(
                    &mem_props,
                    req,
                    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
                )?),
                None,
            )?;
            d.bind_buffer_memory(staging, staging_mem, 0)?;
            let staging_ptr = d.map_memory(staging_mem, 0, size, vk::MemoryMapFlags::empty())? as *mut u8;

            self.source = Some(SourceImage { width, height, image, image_mem, staging, staging_mem, staging_ptr });
        }
        Ok(())
    }
}

impl Drop for Presenter {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            if let Some(src) = self.source.take() {
                destroy_source(&self.device, src);
            }
            self.device.destroy_fence(self.in_flight, None);
            self.device.destroy_semaphore(self.image_available, None);
            self.device.destroy_command_pool(self.cmd_pool, None);
            let sc = std::mem::replace(
                &mut self.swapchain,
                Swapchain {
                    handle: vk::SwapchainKHR::null(),
                    images: vec![],
                    extent: vk::Extent2D::default(),
                    render_finished: vec![],
                },
            );
            destroy_swapchain(&self.device, &self.swapchain_fn, sc);
            self.device.destroy_device(None);
            self.surface_fn.destroy_surface(self.surface, None);
            self.instance.destroy_instance(None);
        }
    }
}

// ---------------------------------------------------------------------------
// helpers

unsafe fn has_instance_extension(entry: &ash::Entry, name: &CStr) -> bool {
    unsafe {
        entry
            .enumerate_instance_extension_properties(None)
            .map(|exts| exts.iter().any(|e| e.extension_name_as_c_str() == Ok(name)))
            .unwrap_or(false)
    }
}

unsafe fn has_device_extension(instance: &ash::Instance, pd: vk::PhysicalDevice, name: &CStr) -> bool {
    unsafe {
        instance
            .enumerate_device_extension_properties(pd)
            .map(|exts| exts.iter().any(|e| e.extension_name_as_c_str() == Ok(name)))
            .unwrap_or(false)
    }
}

/// Prefer a discrete GPU; require a queue that does graphics + present.
unsafe fn pick_device(
    instance: &ash::Instance,
    surface_fn: &khr::surface::Instance,
    surface: vk::SurfaceKHR,
) -> Result<(vk::PhysicalDevice, u32)> {
    unsafe {
        let mut best: Option<(vk::PhysicalDevice, u32, bool)> = None;
        for pd in instance.enumerate_physical_devices()? {
            if !has_device_extension(instance, pd, vk::KHR_SWAPCHAIN_NAME) {
                continue;
            }
            let families = instance.get_physical_device_queue_family_properties(pd);
            let Some(qf) = families.iter().enumerate().find_map(|(i, f)| {
                let i = i as u32;
                let graphics = f.queue_flags.contains(vk::QueueFlags::GRAPHICS);
                let present = surface_fn.get_physical_device_surface_support(pd, i, surface).unwrap_or(false);
                (graphics && present).then_some(i)
            }) else {
                continue;
            };
            let discrete =
                instance.get_physical_device_properties(pd).device_type == vk::PhysicalDeviceType::DISCRETE_GPU;
            if best.is_none() || (discrete && !best.unwrap().2) {
                best = Some((pd, qf, discrete));
            }
        }
        best.map(|(pd, qf, _)| (pd, qf)).ok_or_else(|| anyhow!("no Vulkan device can present to this window"))
    }
}

unsafe fn create_swapchain(
    device: &ash::Device,
    surface_fn: &khr::surface::Instance,
    swapchain_fn: &khr::swapchain::Device,
    pd: vk::PhysicalDevice,
    surface: vk::SurfaceKHR,
    requested: vk::Extent2D,
    old: vk::SwapchainKHR,
) -> Result<Swapchain> {
    unsafe {
        let caps = surface_fn.get_physical_device_surface_capabilities(pd, surface)?;
        if !caps.supported_usage_flags.contains(vk::ImageUsageFlags::TRANSFER_DST) {
            bail!("surface does not support TRANSFER_DST swapchain images");
        }
        let formats = surface_fn.get_physical_device_surface_formats(pd, surface)?;
        // UNORM, not SRGB: the emulated framebuffer is already display-encoded.
        let format = formats
            .iter()
            .copied()
            .find(|f| matches!(f.format, vk::Format::B8G8R8A8_UNORM | vk::Format::R8G8B8A8_UNORM))
            .unwrap_or(formats[0]);

        let extent = if caps.current_extent.width != u32::MAX {
            caps.current_extent
        } else {
            vk::Extent2D {
                width: requested.width.clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                height: requested.height.clamp(caps.min_image_extent.height, caps.max_image_extent.height),
            }
        };

        let mut image_count = caps.min_image_count + 1;
        if caps.max_image_count > 0 {
            image_count = image_count.min(caps.max_image_count);
        }

        let handle = swapchain_fn.create_swapchain(
            &vk::SwapchainCreateInfoKHR::default()
                .surface(surface)
                .min_image_count(image_count)
                .image_format(format.format)
                .image_color_space(format.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::TRANSFER_DST)
                .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                .pre_transform(caps.current_transform)
                .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
                // FIFO = vsync, the only mode Vulkan guarantees. Frame pacing
                // against the emulated refresh rate is the frontend's job.
                .present_mode(vk::PresentModeKHR::FIFO)
                .clipped(true)
                .old_swapchain(old),
            None,
        )?;
        let images = swapchain_fn.get_swapchain_images(handle)?;
        let render_finished = images
            .iter()
            .map(|_| device.create_semaphore(&vk::SemaphoreCreateInfo::default(), None))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Swapchain { handle, images, extent, render_finished })
    }
}

unsafe fn destroy_swapchain(device: &ash::Device, swapchain_fn: &khr::swapchain::Device, sc: Swapchain) {
    unsafe {
        for s in sc.render_finished {
            device.destroy_semaphore(s, None);
        }
        if sc.handle != vk::SwapchainKHR::null() {
            swapchain_fn.destroy_swapchain(sc.handle, None);
        }
    }
}

unsafe fn destroy_source(device: &ash::Device, src: SourceImage) {
    unsafe {
        device.unmap_memory(src.staging_mem);
        device.destroy_buffer(src.staging, None);
        device.free_memory(src.staging_mem, None);
        device.destroy_image(src.image, None);
        device.free_memory(src.image_mem, None);
    }
}

fn find_memory(
    props: &vk::PhysicalDeviceMemoryProperties,
    req: vk::MemoryRequirements,
    flags: vk::MemoryPropertyFlags,
) -> Result<u32> {
    (0..props.memory_type_count)
        .find(|&i| {
            req.memory_type_bits & (1 << i) != 0 && props.memory_types[i as usize].property_flags.contains(flags)
        })
        .ok_or_else(|| anyhow!("no memory type with {flags:?}"))
}

fn color_range() -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    }
}

fn color_layers() -> vk::ImageSubresourceLayers {
    vk::ImageSubresourceLayers {
        aspect_mask: vk::ImageAspectFlags::COLOR,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    }
}

/// A full pipeline barrier between transfer operations. Coarse, but this
/// path runs once per frame on tiny images.
unsafe fn barrier(
    d: &ash::Device,
    cmd: vk::CommandBuffer,
    image: vk::Image,
    old: vk::ImageLayout,
    new: vk::ImageLayout,
) {
    let b = vk::ImageMemoryBarrier::default()
        .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
        .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)
        .old_layout(old)
        .new_layout(new)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(color_range());
    unsafe {
        d.cmd_pipeline_barrier(
            cmd,
            vk::PipelineStageFlags::TRANSFER,
            vk::PipelineStageFlags::TRANSFER | vk::PipelineStageFlags::BOTTOM_OF_PIPE,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[b],
        );
    }
}

/// Largest integer scale of `src` that fits in `dst`, centred. Falls back to
/// aspect-correct fractional scaling when the window is smaller than 1×.
fn fit_rect(sw: u32, sh: u32, dw: u32, dh: u32) -> (i32, i32, i32, i32) {
    let int_scale = (dw / sw).min(dh / sh);
    let (w, h) = if int_scale >= 1 {
        (sw * int_scale, sh * int_scale)
    } else {
        let s = (dw as f32 / sw as f32).min(dh as f32 / sh as f32);
        (((sw as f32 * s) as u32).max(1), ((sh as f32 * s) as u32).max(1))
    };
    let x = ((dw - w) / 2) as i32;
    let y = ((dh - h) / 2) as i32;
    (x, y, x + w as i32, y + h as i32)
}

#[cfg(test)]
mod tests {
    use super::fit_rect;

    #[test]
    fn integer_scaling_is_centred() {
        // 160×144 into 800×600: 4× = 640×576, offset (80, 12).
        assert_eq!(fit_rect(160, 144, 800, 600), (80, 12, 720, 588));
    }

    #[test]
    fn shrinks_when_window_is_tiny() {
        let (x0, y0, x1, y1) = fit_rect(160, 144, 80, 80);
        assert!(x1 - x0 <= 80 && y1 - y0 <= 80);
    }
}
