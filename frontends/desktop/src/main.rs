//! Tessera desktop frontend: SDL3 for windowing/input/audio, Vulkan (via
//! `tessera-gpu`) for presentation.
//!
//! Usage: `tessera [path/to/rom.gb]`. With no ROM, the Game Boy stub runs
//! anyway so the full video/audio/input path can be exercised.
//!
//! Keys: arrows = D-pad, Z/X/A/S = face buttons (South/East/West/North),
//! Enter = Start, Right Shift = Select, F5 = save state, F7 = load state,
//! F2 = reset, Esc = quit.

mod audio;
mod input;

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use sdl3::event::{Event, WindowEvent};
use sdl3::keyboard::Scancode;
use tessera_core::{StateReader, StateWriter, System};
use tessera_platform::{AudioOutput, InputSource};

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let rom_path = std::env::args().nth(1);
    let (mut system, title) = load_system(rom_path.as_deref())?;
    let info = system.info();
    log::info!("{} @ {:.4} fps", info.name, info.frame_rate);

    let sdl = sdl3::init()?;
    let video = sdl.video()?;
    let (fw, fh) = (system.framebuffer().width, system.framebuffer().height);
    let window_title = match &title {
        Some(t) => format!("{t} - Tessera"),
        None => "Tessera".to_string(),
    };
    let window = video
        .window(&window_title, fw * 4, fh * 4)
        .vulkan()
        .resizable()
        .high_pixel_density()
        .build()
        .context("creating window")?;

    let (pw, ph) = window.size_in_pixels();
    let mut presenter = tessera_gpu::Presenter::new(
        window.display_handle()?.as_raw(),
        window.window_handle()?.as_raw(),
        pw,
        ph,
    )?;

    let mut audio = audio::SdlAudio::new(&sdl.audio()?, info.audio_sample_rate)?;
    let mut input = input::SdlInput::new(sdl.gamepad()?);
    let mut event_pump = sdl.event_pump()?;

    // Keep ~3 emulated frames of audio queued. Below half that we run an
    // extra frame to catch up; above double we skip emulation for one vsync.
    // A dynamic-rate-control resampler replaces this later.
    let target_audio = (info.audio_sample_rate as f64 / info.frame_rate * 3.0) as usize;
    let mut samples = Vec::with_capacity(4096);
    let mut quick_save: Option<Vec<u8>> = None;

    'main: loop {
        for event in event_pump.poll_iter() {
            match event {
                Event::Quit { .. } => break 'main,
                Event::KeyDown { scancode: Some(sc), repeat: false, .. } => match sc {
                    Scancode::Escape => break 'main,
                    Scancode::F2 => {
                        system.reset();
                        log::info!("reset");
                    }
                    Scancode::F5 => {
                        let mut w = StateWriter::new();
                        system.save_state(&mut w);
                        let bytes = w.into_bytes();
                        log::info!("saved state ({} bytes)", bytes.len());
                        quick_save = Some(bytes);
                    }
                    Scancode::F7 => match &quick_save {
                        Some(bytes) => match system.load_state(&mut StateReader::new(bytes)) {
                            Ok(()) => log::info!("loaded state"),
                            Err(e) => log::error!("load state failed: {e}"),
                        },
                        None => log::warn!("no saved state yet (press F5)"),
                    },
                    _ => {}
                },
                Event::Window { win_event: WindowEvent::PixelSizeChanged(..), .. } => presenter.resize(),
                Event::GamepadAdded { which, .. } => input.gamepad_added(which),
                Event::GamepadRemoved { which, .. } => input.gamepad_removed(which),
                _ => {}
            }
        }

        input.update(&event_pump.keyboard_state());
        let pad = input.poll(0);

        let buffered = audio.buffered_frames();
        let frames = if buffered < target_audio / 2 {
            2
        } else if buffered > target_audio * 2 {
            0
        } else {
            1
        };
        for _ in 0..frames {
            system.run_frame(&pad);
            system.drain_audio(&mut samples);
            audio.queue(&samples);
            samples.clear();
        }

        presenter.present(system.framebuffer(), window.size_in_pixels())?;
        if frames == 0 {
            // Presentation is vsynced, but don't spin if the compositor isn't.
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    Ok(())
}

/// Load a game file (plain or zipped) via `tessera-loader`. Returns the
/// system and the game's title, if known.
fn load_system(path: Option<&str>) -> Result<(Box<dyn System>, Option<String>)> {
    let Some(path) = path else {
        log::info!("no ROM given; running the Game Boy stub with no cartridge");
        return Ok((Box::new(tessera_gb::GameBoy::new(None)), None));
    };
    let bytes = std::fs::read(path).with_context(|| format!("reading {path}"))?;
    let name = Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path);
    let loaded = tessera_loader::load(name, bytes).with_context(|| format!("loading {name}"))?;

    match &loaded.file.archive {
        Some(archive) => log::info!("{archive}: using {:?} ({} bytes)", loaded.file.name, loaded.file.data.len()),
        None => log::info!("{}: {} bytes", loaded.file.name, loaded.file.data.len()),
    }
    log::info!("{:?} → {:?}", loaded.title, loaded.kind);
    let title = (!loaded.title.is_empty()).then(|| loaded.title.clone());
    Ok((loaded.system, title))
}
