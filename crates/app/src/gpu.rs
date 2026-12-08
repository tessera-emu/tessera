//! Handing Tessera's GPU device to Slint.

use slint::wgpu_30::WGPUConfiguration;
use tessera_gpu::GpuDevice;

/// The configuration that makes Slint render with Tessera's device. If the
/// device can't be made (no Vulkan, e.g. on macOS for now), Slint makes its
/// own and the app still runs; `None` is returned then.
pub fn slint_config() -> Option<WGPUConfiguration> {
    match GpuDevice::get() {
        Ok(dev) => Some(WGPUConfiguration::Manual {
            instance: dev.instance.clone(),
            adapter: dev.adapter.clone(),
            device: dev.device.clone(),
            queue: dev.queue.clone(),
        }),
        Err(e) => {
            log::warn!("gpu: {e:#}; letting Slint pick its own device");
            None
        }
    }
}
