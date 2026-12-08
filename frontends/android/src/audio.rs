//! Sound through AAudio. The app queues samples on the UI thread into a
//! lock-free ring; AAudio's real-time callback drains it, playing silence
//! when it runs dry. If the stream is disconnected (headphones plugged in or
//! out, a Bluetooth device switching), it is reopened on the next queue.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use anyhow::{Context, Result};
use ndk::audio::{
    AudioCallbackResult, AudioContentType, AudioDirection, AudioFormat, AudioPerformanceMode,
    AudioSharingMode, AudioStream, AudioStreamBuilder, AudioUsage,
};
use tessera_app::AudioOutput;

/// Requested from AAudio, which converts if the device runs at another rate.
const RATE: u32 = 48_000;
/// Ring size in stereo frames: well over the latency target, so a stall on
/// the UI thread drops nothing.
const RING_FRAMES: usize = 8192;

/// Single-producer, single-consumer ring of interleaved samples (`f32` bits).
struct Ring {
    buf: Box<[AtomicU32]>,
    /// Samples written and read since the start; their difference is the
    /// fill. Only the producer stores `write`, only the consumer `read`.
    write: AtomicUsize,
    read: AtomicUsize,
}

impl Ring {
    fn new(samples: usize) -> Self {
        Self {
            buf: (0..samples).map(|_| AtomicU32::new(0)).collect(),
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
        }
    }

    fn len(&self) -> usize {
        self.write
            .load(Ordering::Acquire)
            .wrapping_sub(self.read.load(Ordering::Acquire))
    }

    /// Producer: append what fits; the rest is dropped.
    fn push(&self, samples: &[f32]) {
        let w = self.write.load(Ordering::Relaxed);
        let free = self.buf.len() - w.wrapping_sub(self.read.load(Ordering::Acquire));
        let n = samples.len().min(free) & !1; // whole frames
        for (i, s) in samples[..n].iter().enumerate() {
            self.buf[(w + i) % self.buf.len()].store(s.to_bits(), Ordering::Relaxed);
        }
        self.write.store(w.wrapping_add(n), Ordering::Release);
    }

    /// Consumer: fill `out`, padding with silence when dry.
    fn pop(&self, out: &mut [f32]) {
        let r = self.read.load(Ordering::Relaxed);
        let n = out
            .len()
            .min(self.write.load(Ordering::Acquire).wrapping_sub(r));
        for (i, o) in out[..n].iter_mut().enumerate() {
            *o = f32::from_bits(self.buf[(r + i) % self.buf.len()].load(Ordering::Relaxed));
        }
        out[n..].fill(0.0);
        self.read.store(r.wrapping_add(n), Ordering::Release);
    }
}

pub struct AAudioOutput {
    ring: Arc<Ring>,
    disconnected: Arc<AtomicBool>,
    stream: Option<AudioStream>,
}

impl AAudioOutput {
    pub fn new() -> Result<Self> {
        let ring = Arc::new(Ring::new(RING_FRAMES * 2));
        let disconnected = Arc::new(AtomicBool::new(false));
        let stream = open(&ring, &disconnected)?;
        Ok(Self {
            ring,
            disconnected,
            stream: Some(stream),
        })
    }

    fn reopen(&mut self) {
        // Close the old stream before opening its replacement.
        self.stream = None;
        self.disconnected.store(false, Ordering::Release);
        match open(&self.ring, &self.disconnected) {
            Ok(s) => self.stream = Some(s),
            Err(e) => log::warn!("audio: reopening failed: {e:#}"),
        }
    }
}

fn open(ring: &Arc<Ring>, disconnected: &Arc<AtomicBool>) -> Result<AudioStream> {
    let ring = ring.clone();
    let flag = disconnected.clone();
    let stream = AudioStreamBuilder::new()
        .context("AAudio builder")?
        .direction(AudioDirection::Output)
        .format(AudioFormat::PCM_Float)
        .channel_count(2)
        .sample_rate(RATE as i32)
        .performance_mode(AudioPerformanceMode::LowLatency)
        .sharing_mode(AudioSharingMode::Shared)
        .usage(AudioUsage::Game)
        .content_type(AudioContentType::Music)
        .data_callback(Box::new(move |_, data, frames| {
            // SAFETY: AAudio hands over a buffer of `frames` frames in the
            // format asked for: stereo f32.
            let out =
                unsafe { std::slice::from_raw_parts_mut(data.cast::<f32>(), frames as usize * 2) };
            ring.pop(out);
            AudioCallbackResult::Continue
        }))
        .error_callback(Box::new(move |_, e| {
            log::warn!("audio: stream error {e:?}");
            flag.store(true, Ordering::Release);
        }))
        .open_stream()
        .context("opening an AAudio stream")?;
    stream
        .request_start()
        .context("starting the AAudio stream")?;
    log::info!(
        "audio: AAudio at {} Hz, {:?} mode, buffer {} frames, burst {}",
        stream.sample_rate(),
        stream.performance_mode(),
        stream.buffer_size_in_frames(),
        stream.frames_per_burst()
    );
    Ok(stream)
}

impl AudioOutput for AAudioOutput {
    fn queue(&mut self, samples: &[f32]) {
        if self.disconnected.load(Ordering::Acquire) {
            self.reopen();
        }
        self.ring.push(samples);
    }

    fn buffered_frames(&self) -> usize {
        self.ring.len() / 2
    }

    fn sample_rate(&self) -> u32 {
        RATE
    }

    fn pause(&mut self) {
        if let Some(s) = &self.stream
            && let Err(e) = s.request_pause()
        {
            log::warn!("audio: pausing failed: {e}");
        }
    }

    fn resume(&mut self) {
        if self.stream.is_none() || self.disconnected.load(Ordering::Acquire) {
            // Opened streams start playing.
            self.reopen();
        } else if let Some(s) = &self.stream
            && let Err(e) = s.request_start()
        {
            log::warn!("audio: resuming failed: {e}");
        }
    }
}

impl Drop for AAudioOutput {
    fn drop(&mut self) {
        log::info!("audio: closing the AAudio stream");
    }
}
