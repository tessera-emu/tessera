//! Handing Tessera's GPU device to Slint.

use slint::wgpu_30::WGPUConfiguration;
use tessera_gpu::GpuDevice;

/// The configuration that makes Slint render with Tessera's device. If the
/// device can't be made (no Vulkan, e.g. on macOS), one on the platform's
/// own API (Metal) instead; if neither can, Slint makes its own and the
/// app still runs, without the PlayStation's GPU resolutions: `None`.
pub fn slint_config() -> Option<WGPUConfiguration> {
    match GpuDevice::get() {
        Ok(dev) => Some(WGPUConfiguration::Manual {
            instance: dev.instance.clone(),
            adapter: dev.adapter.clone(),
            device: dev.device.clone(),
            queue: dev.queue.clone(),
        }),
        Err(e) => match tessera_gpu::native_device() {
            Ok((instance, adapter, device, queue)) => {
                log::info!("gpu: {e:#}; using the platform's own GPU API");
                Some(WGPUConfiguration::Manual { instance, adapter, device, queue })
            }
            Err(e2) => {
                log::warn!("gpu: {e:#}, and {e2:#}; letting Slint pick its own device");
                None
            }
        },
    }
}
