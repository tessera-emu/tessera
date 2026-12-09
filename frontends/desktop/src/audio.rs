use anyhow::Result;
use sdl3::AudioSubsystem;
use sdl3::audio::{AudioDevice, AudioFormat, AudioSpec, AudioStreamOwner};
use tessera_platform::AudioOutput;

/// Push-model audio: the emulator queues interleaved stereo f32 and SDL
/// resamples to whatever the device wants.
pub struct SdlAudio {
    audio: AudioSubsystem,
    stream: AudioStreamOwner,
    rate: u32,
    paused: bool,
}

impl SdlAudio {
    pub fn new(audio: &AudioSubsystem, rate: u32) -> Result<Self> {
        let stream = open(audio, audio.default_playback_device(), rate)?;
        stream.resume()?;
        Ok(Self { audio: audio.clone(), stream, rate, paused: false })
    }
}

fn open(audio: &AudioSubsystem, device: AudioDevice, rate: u32) -> Result<AudioStreamOwner> {
    let spec = AudioSpec { freq: Some(rate as i32), channels: Some(2), format: Some(AudioFormat::f32_sys()) };
    let stream = device.open_device_stream(Some(&spec))?;
    log::info!(
        "audio: {} driver, device {:?}, {rate} Hz",
        audio.current_audio_driver(),
        stream.device_name().unwrap_or_default()
    );
    Ok(stream)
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
        self.paused = true;
        if let Err(e) = self.stream.pause() {
            log::warn!("audio pause failed: {e}");
        }
    }

    fn resume(&mut self) {
        self.paused = false;
        if let Err(e) = self.stream.resume() {
            log::warn!("audio resume failed: {e}");
        }
    }
    fn devices(&self) -> Vec<String> {
        let ids = self.audio.audio_playback_device_ids().unwrap_or_default();
        ids.iter().filter_map(|id| id.name().ok()).collect()
    }

    fn use_device(&mut self, name: Option<&str>) {
        let ids = self.audio.audio_playback_device_ids().unwrap_or_default();
        let chosen = name.and_then(|n| ids.into_iter().find(|id| id.name().is_ok_and(|d| d == n)));
        if name.is_some() && chosen.is_none() {
            log::warn!("audio device {name:?} isn't there; using the default");
        }
        let device = match chosen {
            Some(id) => AudioDevice::new(id, self.audio.clone()),
            None => self.audio.default_playback_device(),
        };
        match open(&self.audio, device, self.rate) {
            Ok(stream) => {
                self.stream = stream;
                if !self.paused && let Err(e) = self.stream.resume() {
                    log::warn!("audio resume failed: {e}");
                }
            }
            Err(e) => log::warn!("couldn't open audio device {name:?}: {e}"),
        }
    }
}
