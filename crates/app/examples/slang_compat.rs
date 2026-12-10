//! Which RetroArch slang presets Tessera can run: load every `.slangp`
//! under a folder (a checkout of libretro/slang-shaders) on a headless wgpu
//! device, as the game pass does, draw one Game Boy-sized frame through it,
//! and write one line per preset (`ok`, or the failure) to a TSV.
//!
//! cargo run --release -p tessera-app --example slang_compat -- <dir> <out.tsv> [filter]

use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::Instant;

use librashader::presets::ShaderFeatures;
use librashader::runtime::wgpu::{FilterChain, FrameOptions, WgpuOutputView};
use librashader::runtime::{Size, Viewport};
use slint::wgpu_30::wgpu;

fn presets(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n != ".git") {
                presets(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "slangp") {
            out.push(p);
        }
    }
}

fn texture(device: &wgpu::Device, (w, h): (u32, u32), usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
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

/// Load `path` and draw a frame; Err says why it can't run.
fn try_preset(device: &wgpu::Device, queue: &wgpu::Queue, path: &Path) -> Result<usize, String> {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut chain = FilterChain::load_from_path(
        path,
        ShaderFeatures::ORIGINAL_ASPECT_UNIFORMS | ShaderFeatures::FRAMETIME_UNIFORMS,
        device,
        queue,
        None,
    )
    .map_err(|e| format!("load: {}", causes(&e)))?;
    let src = texture(
        device,
        (160, 144),
        wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
    );
    let out = texture(
        device,
        (800, 720),
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    );
    let view = out.create_view(&Default::default());
    let viewport = Viewport::new_render_target_sized_origin(
        WgpuOutputView::new_from_raw(&view, Size::new(800, 720), wgpu::TextureFormat::Rgba8Unorm),
        None,
    )
    .expect("a sized view");
    let options = FrameOptions {
        frames_per_second: 60.0,
        ..Default::default()
    };
    for frame in 0..2 {
        let mut enc = device.create_command_encoder(&Default::default());
        chain
            .frame(&src, &viewport, &mut enc, frame, Some(&options))
            .map_err(|e| format!("frame: {}", causes(&e)))?;
        queue.submit([enc.finish()]);
    }
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    if let Some(e) = spin_on::spin_on(scope.pop()) {
        return Err(format!(
            "wgpu: {}",
            e.to_string()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    Ok(chain_passes(path))
}

/// An error and its causes, innermost last.
fn causes(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut cause = e.source();
    while let Some(c) = cause {
        s += &format!(" / {c}");
        cause = c.source();
    }
    s
}

/// Load `path` with the Vulkan runtime (compiles every pass and makes its
/// pipeline); Err says why it can't.
fn try_preset_vk(
    objects: (
        ash::vk::PhysicalDevice,
        ash::Instance,
        ash::Device,
        ash::vk::Queue,
    ),
    path: &Path,
) -> Result<usize, String> {
    // SAFETY: the handles are live, from Tessera's device.
    let chain = unsafe {
        librashader::runtime::vk::FilterChain::load_from_path(
            path,
            ShaderFeatures::ORIGINAL_ASPECT_UNIFORMS | ShaderFeatures::FRAMETIME_UNIFORMS,
            objects,
            None,
        )
    }
    .map_err(|e| format!("load: {}", causes(&e)))?;
    drop(chain);
    Ok(chain_passes(path))
}

/// The preset's pass count, from its `shaders = N` line.
fn chain_passes(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                let (k, v) = l.split_once('=')?;
                (k.trim() == "shaders").then(|| v.trim().trim_matches('"').parse().ok())?
            })
        })
        .unwrap_or(0)
}

/// One line, no tabs: the error's first line, cut short.
fn one_line(s: &str) -> String {
    let s = s.replace(['\t', '\r'], " ");
    let first = s.lines().next().unwrap_or("").trim();
    first.chars().take(600).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(
        args.get(1)
            .expect("usage: slang_compat <dir> <out.tsv> [filter]"),
    );
    let out_path = PathBuf::from(
        args.get(2)
            .expect("usage: slang_compat <dir> <out.tsv> [filter]"),
    );
    let filter = args.get(3).cloned().unwrap_or_default();

    // The device the app renders with: Tessera's own, with the GPU's limits.
    // TESSERA_COMPAT_FEATURES=1: a plain device with the optional features
    // some presets need, where the GPU has them; otherwise the app's device.
    let (device, queue) = if std::env::var_os("TESSERA_COMPAT_FEATURES").is_some() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter =
            spin_on::spin_on(instance.request_adapter(&Default::default())).expect("an adapter");
        let want = wgpu::Features::FLOAT32_FILTERABLE | wgpu::Features::SHADER_F16;
        let features = adapter.features() & want;
        eprintln!("features: {features:?}");
        spin_on::spin_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .expect("a device")
    } else {
        let gpu = tessera_gpu::GpuDevice::get().expect("a GPU device");
        (gpu.device.clone(), gpu.queue.clone())
    };
    // librashader compiles passes on several threads, and error scopes only
    // see their own thread's errors: the rest arrive here, and count
    // against the preset being tried.
    let stray = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = stray.clone();
    device.on_uncaptured_error(std::sync::Arc::new(move |e| {
        sink.lock().unwrap().push(
            e.to_string()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        )
    }));

    // TESSERA_COMPAT_VK=1: load through librashader's Vulkan runtime (SPIR-V
    // straight to the driver, as RetroArch does) instead of the wgpu one.
    let vk = std::env::var_os("TESSERA_COMPAT_VK").is_some().then(|| {
        // SAFETY: the device is Tessera's Vulkan one and outlives the test.
        let hal = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }.expect("a Vulkan device");
        (
            hal.raw_physical_device(),
            hal.shared_instance().raw_instance().clone(),
            hal.raw_device().clone(),
            hal.raw_queue(),
        )
    });

    let mut list = Vec::new();
    presets(&dir, &mut list);
    list.sort();
    // A filter of @file: the presets listed in it (relative paths, one a line).
    if let Some(file) = filter.strip_prefix('@') {
        let want: std::collections::HashSet<String> = std::fs::read_to_string(file)
            .expect("the list")
            .lines()
            .map(|l| l.trim().to_string())
            .collect();
        list.retain(|p| {
            let rel = p
                .strip_prefix(&dir)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/");
            want.contains(&rel)
        });
    } else {
        list.retain(|p| p.to_string_lossy().replace('\\', "/").contains(&filter));
    }
    eprintln!("{} presets", list.len());

    let mut out = std::fs::File::create(&out_path).expect("the output file");
    writeln!(out, "preset\tresult\tpasses\tms\terror").unwrap();
    let (mut ok, start) = (0, Instant::now());
    for (i, path) in list.iter().enumerate() {
        let rel = path
            .strip_prefix(&dir)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let t = Instant::now();
        let result = catch_unwind(AssertUnwindSafe(|| match &vk {
            Some(objects) => try_preset_vk(objects.clone(), path),
            None => try_preset(&device, &queue, path),
        }))
        .unwrap_or_else(|p| {
            let msg = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            Err(format!("panic: {msg}"))
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let strays: Vec<String> = std::mem::take(&mut *stray.lock().unwrap());
        let result = match (result, strays.first()) {
            (Err(e), Some(_)) if e.starts_with("wgpu:") => Err(format!(
                "wgpu: {}",
                strays
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" | ")
            )),
            (Ok(_), Some(_)) => Err(format!(
                "wgpu: {}",
                strays
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" | ")
            )),
            (r, _) => r,
        };
        let ms = t.elapsed().as_millis();
        let line = match &result {
            Ok(passes) => {
                ok += 1;
                format!("{rel}\tok\t{passes}\t{ms}\t")
            }
            Err(e) => format!("{rel}\tfail\t{}\t{ms}\t{}", chain_passes(path), one_line(e)),
        };
        writeln!(out, "{line}").unwrap();
        if i % 50 == 0 {
            eprintln!(
                "{i}/{} ({ok} ok) {:.0}s",
                list.len(),
                start.elapsed().as_secs_f64()
            );
        }
    }
    eprintln!(
        "done: {ok} of {} run, {:.0}s",
        list.len(),
        start.elapsed().as_secs_f64()
    );
}
