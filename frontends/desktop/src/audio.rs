use anyhow::Result;
use sdl3::AudioSubsystem;
use sdl3::audio::{AudioFormat, AudioSpec, AudioStreamOwner};
use tessera_platform::AudioOutput;

/// Push-model audio: the emulator queues interleaved stereo f32 and SDL
/// resamples to whatever the device wants.
pub struct SdlAudio {
    stream: AudioStreamOwner,
    rate: u32,
}

impl SdlAudio {
    pub fn new(audio: &AudioSubsystem, rate: u32) -> Result<Self> {
        let spec = AudioSpec { freq: Some(rate as i32), channels: Some(2), format: Some(AudioFormat::f32_sys()) };
        let stream = audio.default_playback_device().open_device_stream(Some(&spec))?;
        stream.resume()?;
        log::info!(
            "audio: {} driver, device {:?}, {rate} Hz",
            audio.current_audio_driver(),
            stream.device_name().unwrap_or_default()
        );
        Ok(Self { stream, rate })
    }
}

impl AudioOutput for SdlAudio {
    fn queue(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        if let Err(e) = self.stream.put_data_f32(samples) {
            log::warn!("audio queue failed: {e}");
        }
    }

    fn buffered_frames(&self) -> usize {
        // 2 channels × 4 bytes per f32 sample.
        self.stream.queued_bytes().map_or(0, |b| b.max(0) as usize / 8)
    }

    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn pause(&mut self) {
        if let Err(e) = self.stream.pause() {
            log::warn!("audio pause failed: {e}");
        }
    }

    fn resume(&mut self) {
        if let Err(e) = self.stream.resume() {
            log::warn!("audio resume failed: {e}");
        }
    }
}
