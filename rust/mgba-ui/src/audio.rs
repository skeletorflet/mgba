//! Live audio output for the GUI.
//!
//! Both cores produce stereo 16-bit PCM at their own native rates (Game Boy 131072 Hz, Game
//! Boy Advance 32768 Hz). [`Output`] resamples that stream linearly to the output rate and feeds
//! a bounded ring buffer of interleaved stereo frames. For [`Mode::Device`] the ring is drained
//! by the default cpal output device's callback; for [`Mode::DryRun`] a simulated consumer
//! drains one frame's worth per presented frame, which exercises the resampler, the ring and the
//! underrun accounting on a machine with no sound card.
//!
//! The ring is capped at [`RING_MS`] of audio and the oldest frames are dropped when the producer
//! outruns the consumer, so latency stays bounded. A short block of silence is primed at start so
//! the device does not underrun on its first callback, and an empty queue is filled with silence
//! (counted) rather than failing playback. Muting stops queuing audio; the device drains what is
//! left and then plays silence. Pausing flushes the queue so resuming never replays stale audio.
//!
//! The same pipeline as `mgba-pure`; here it also carries a volume scale and mute switch, which
//! the Emulation menu drives.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

/// Rate the dry-run consumer runs at (no device is opened).
const DRY_RUN_RATE: u32 = 48_000;
/// Frame rate used to pace the dry-run consumer.
const FRAME_RATE: u32 = 60;

/// One native-rate stereo frame, shared by both cores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sample {
    /// Left channel.
    pub left: i16,
    /// Right channel.
    pub right: i16,
}

impl Sample {
    /// Builds a sample from the channel pair.
    #[must_use]
    pub const fn new(left: i16, right: i16) -> Self {
        Self { left, right }
    }
}

/// How the audio pipeline gets its samples consumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Open the default output device and play through cpal.
    Device,
    /// Consume samples at a fixed rate without touching a device.
    DryRun,
}

/// What the frontend asks audio for.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    /// Device or dry run.
    pub mode: Mode,
    /// Queue length in milliseconds (`8..=500`); the cost of a longer queue is latency.
    pub buffer_ms: u32,
    /// Requested output rate in Hz; `0` keeps the device's default (dry run: 48 kHz).
    pub sample_rate: u32,
}

struct Shared {
    ring: VecDeque<i16>,
    capacity_frames: usize,
    produced: u64,
    consumed: u64,
    dropped: u64,
    underruns: u64,
    silent_samples: u64,
    errors: u64,
    /// Frames in the ring that came from [`Shared::prime`] rather than the core.
    primed: usize,
}

impl Shared {
    fn new(capacity_frames: usize) -> Self {
        Self {
            ring: VecDeque::with_capacity(capacity_frames * 2),
            capacity_frames,
            produced: 0,
            consumed: 0,
            dropped: 0,
            underruns: 0,
            silent_samples: 0,
            errors: 0,
            primed: 0,
        }
    }

    fn queued_frames(&self) -> usize {
        self.ring.len() / 2
    }

    /// Removes the oldest frame, counting it as consumed unless it was primed silence.
    fn pop_frame(&mut self) -> Option<(i16, i16)> {
        let left = self.ring.pop_front()?;
        let right = self.ring.pop_front().unwrap_or(0);
        if self.primed > 0 {
            self.primed -= 1;
        } else {
            self.consumed += 1;
        }
        Some((left, right))
    }

    /// Queues resampled interleaved stereo frames, dropping the oldest frames if the ring is
    /// full. `interleaved.len()` must be even.
    fn push(&mut self, interleaved: &[i16]) {
        let frames = interleaved.len() / 2;
        self.produced += frames as u64;
        while self.queued_frames() + frames > self.capacity_frames {
            self.ring.pop_front();
            self.ring.pop_front();
            if self.primed > 0 {
                self.primed -= 1;
            } else {
                self.dropped += 1;
            }
        }
        self.ring.extend(interleaved.iter().copied());
    }

    /// Queues silence without counting it as produced audio.
    fn prime(&mut self, frames: usize) {
        for _ in 0..frames.min(self.capacity_frames) {
            self.ring.push_back(0);
            self.ring.push_back(0);
            self.primed += 1;
        }
    }

    /// Drops everything queued; used when playback pauses or the pipeline restarts.
    fn clear(&mut self) {
        self.ring.clear();
        self.primed = 0;
    }

    /// Consumes `frames` stereo frames, counting an underrun (and the silence it produces) when
    /// the queue does not hold enough.
    fn consume(&mut self, frames: usize) {
        let take = frames.min(self.queued_frames());
        for _ in 0..take {
            self.pop_frame();
        }
        if take < frames {
            self.underruns += 1;
            self.silent_samples += ((frames - take) * 2) as u64;
        }
    }
}

/// Streaming linear resampler from the core's rate to the output rate.
struct Resampler {
    step: f64,
    cursor: f64,
    previous: (i16, i16),
}

impl Resampler {
    fn new(native_rate: u32, output_rate: u32) -> Self {
        Self {
            step: f64::from(native_rate) / f64::from(output_rate),
            cursor: 0.0,
            previous: (0, 0),
        }
    }

    /// Resamples one block of native frames, appending interleaved stereo samples to `out`.
    fn process(&mut self, samples: &[Sample], out: &mut Vec<i16>) {
        let count = samples.len();
        if count == 0 {
            return;
        }
        let mut cursor = self.cursor;
        while cursor < count as f64 {
            let index = cursor as usize;
            let fraction = (cursor - index as f64) as f32;
            let (left0, right0) = if index == 0 {
                self.previous
            } else {
                (samples[index - 1].left, samples[index - 1].right)
            };
            let (left1, right1) = (samples[index].left, samples[index].right);
            let left = f32::from(left0) + (f32::from(left1) - f32::from(left0)) * fraction;
            let right = f32::from(right0) + (f32::from(right1) - f32::from(right0)) * fraction;
            out.push(left as i16);
            out.push(right as i16);
            cursor += self.step;
        }
        self.previous = (samples[count - 1].left, samples[count - 1].right);
        self.cursor = cursor - count as f64;
    }
}

/// Fills a cpal callback buffer from the ring, up- or down-mixing the stereo queue.
fn fill<T>(data: &mut [T], channels: usize, shared: &Mutex<Shared>)
where
    T: SizedSample + FromSample<f32>,
{
    let frames = data.len() / channels;
    let mut shared = lock(shared);
    let take = frames.min(shared.queued_frames());
    for (index, frame) in data.chunks_exact_mut(channels).enumerate() {
        let (left, right) = if index < take {
            shared.pop_frame().unwrap_or((0, 0))
        } else {
            (0, 0)
        };
        for (channel, sample) in frame.iter_mut().enumerate() {
            let value = match channel {
                0 => f32::from(left) / 32768.0,
                1 => f32::from(right) / 32768.0,
                _ => 0.0,
            };
            *sample = T::from_sample(value);
        }
    }
    if take < frames {
        shared.underruns += 1;
        shared.silent_samples += ((frames - take) * channels) as u64;
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn capacity_frames(rate: u32, buffer_ms: u32) -> usize {
    ((rate as usize) * buffer_ms as usize / 1000).max(16)
}

fn prime_frames(rate: u32, buffer_ms: u32) -> usize {
    (rate as usize) * (buffer_ms / 4) as usize / 1000
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Arc<Mutex<Shared>>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels);
    let errors = Arc::clone(&shared);
    let error_callback = move |error: cpal::Error| {
        let mut shared = lock(&errors);
        shared.errors += 1;
        if shared.errors == 1 {
            eprintln!("mgba-ui: audio output error: {error}");
        }
    };
    device
        .build_output_stream(
            *config,
            move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
                fill(data, channels, &shared);
            },
            error_callback,
            None,
        )
        .map_err(|error| error.to_string())
}

/// The running audio pipeline: a resampler, a bounded ring and (for device playback) the stream
/// draining it.
pub struct Output {
    shared: Arc<Mutex<Shared>>,
    /// Kept alive for the duration of the run; the ring stops being drained when it drops, so it
    /// is never read after construction.
    _stream: Option<cpal::Stream>,
    mode: Mode,
    native_rate: u32,
    output_rate: u32,
    channels: u16,
    sample_format: Option<SampleFormat>,
    device_name: Option<String>,
    resampler: Resampler,
    scratch: Vec<i16>,
    dry_frames_per_tick: usize,
    volume: f32,
    muted: bool,
    buffer_ms: u32,
}

impl Output {
    /// Starts audio output at the core's `native_rate`.
    ///
    /// `Mode::Device` fails when there is no default output device or it exposes no usable
    /// configuration; `Mode::DryRun` never fails.
    pub fn start(native_rate: u32, request: Request) -> Result<Self, String> {
        if native_rate == 0 {
            return Err("the core reported a zero audio sample rate".to_owned());
        }
        let buffer_ms = request.buffer_ms.clamp(8, 500);
        match request.mode {
            Mode::DryRun => {
                let output_rate = if request.sample_rate == 0 {
                    DRY_RUN_RATE
                } else {
                    request.sample_rate.clamp(8_000, 192_000)
                };
                let shared = Arc::new(Mutex::new(Shared::new(capacity_frames(
                    output_rate,
                    buffer_ms,
                ))));
                lock(&shared).prime(prime_frames(output_rate, buffer_ms));
                Ok(Self {
                    shared,
                    _stream: None,
                    mode: Mode::DryRun,
                    native_rate,
                    output_rate,
                    channels: 2,
                    sample_format: None,
                    device_name: None,
                    resampler: Resampler::new(native_rate, output_rate),
                    scratch: Vec::new(),
                    dry_frames_per_tick: (output_rate / FRAME_RATE) as usize,
                    volume: 1.0,
                    muted: false,
                    buffer_ms,
                })
            }
            Mode::Device => Self::start_device(native_rate, buffer_ms, request.sample_rate),
        }
    }

    fn start_device(native_rate: u32, buffer_ms: u32, requested_rate: u32) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no default audio output device".to_owned())?;
        let device_name = device
            .description()
            .map_or_else(|_| "default output".to_owned(), |d| d.name().to_owned());
        let supported = device
            .default_output_config()
            .map_err(|error| format!("no default output configuration: {error}"))?;
        let sample_format = supported.sample_format();
        let mut config: cpal::StreamConfig = supported.into();
        if requested_rate != 0 && requested_rate != config.sample_rate {
            let ranges = device
                .supported_output_configs()
                .map_err(|error| format!("cannot enumerate output configurations: {error}"))?;
            if let Some(range) = ranges
                .filter(|range| range.contains_rate(requested_rate))
                .max_by_key(|range| range.sample_format() == sample_format)
            {
                config = range.with_sample_rate(requested_rate).into();
            }
        }
        if config.channels == 0 {
            return Err("the default output configuration has no channels".to_owned());
        }
        let output_rate = config.sample_rate;

        let shared = Arc::new(Mutex::new(Shared::new(capacity_frames(
            output_rate,
            buffer_ms,
        ))));
        let stream = match sample_format {
            SampleFormat::F32 => build_stream::<f32>(&device, &config, Arc::clone(&shared))?,
            SampleFormat::I16 => build_stream::<i16>(&device, &config, Arc::clone(&shared))?,
            SampleFormat::U16 => build_stream::<u16>(&device, &config, Arc::clone(&shared))?,
            SampleFormat::I32 => build_stream::<i32>(&device, &config, Arc::clone(&shared))?,
            SampleFormat::I8 => build_stream::<i8>(&device, &config, Arc::clone(&shared))?,
            SampleFormat::U8 => build_stream::<u8>(&device, &config, Arc::clone(&shared))?,
            SampleFormat::F64 => build_stream::<f64>(&device, &config, Arc::clone(&shared))?,
            other => return Err(format!("unsupported audio sample format: {other}")),
        };
        lock(&shared).prime(prime_frames(output_rate, buffer_ms));
        stream
            .play()
            .map_err(|error| format!("cannot start audio playback: {error}"))?;

        Ok(Self {
            shared,
            _stream: Some(stream),
            mode: Mode::Device,
            native_rate,
            output_rate,
            channels: config.channels,
            sample_format: Some(sample_format),
            device_name: Some(device_name),
            resampler: Resampler::new(native_rate, output_rate),
            scratch: Vec::new(),
            dry_frames_per_tick: (output_rate / FRAME_RATE) as usize,
            volume: 1.0,
            muted: false,
            buffer_ms,
        })
    }

    /// The rate the pipeline outputs.
    #[must_use]
    pub const fn output_rate(&self) -> u32 {
        self.output_rate
    }

    /// The configured queue length, in milliseconds.
    #[must_use]
    pub const fn buffer_ms(&self) -> u32 {
        self.buffer_ms
    }

    /// How much audio is queued, in milliseconds.
    #[must_use]
    pub fn queued_ms(&self) -> f32 {
        let shared = lock(&self.shared);
        shared.queued_frames() as f32 * 1000.0 / self.output_rate as f32
    }

    /// Whether output is muted.
    #[must_use]
    pub const fn is_muted(&self) -> bool {
        self.muted
    }

    /// Sets the linear volume scale; values outside `0.0..=2.0` are clamped.
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 2.0);
    }

    /// Mutes or unmutes queued playback. Unmuting drops the resampler's history and re-primes
    /// the ring, so the first frame after the switch has a cushion instead of underrunning.
    pub fn set_muted(&mut self, muted: bool) {
        if muted {
            lock(&self.shared).clear();
        } else if self.muted {
            self.resampler = Resampler::new(self.native_rate, self.output_rate);
            lock(&self.shared).prime(prime_frames(self.output_rate, self.buffer_ms));
        }
        self.muted = muted;
    }

    /// Drops queued audio (pause) so resuming starts clean.
    pub fn pause(&mut self) {
        lock(&self.shared).clear();
    }

    /// Re-primes the ring after a pause so the device has a cushion again.
    pub fn resume(&mut self) {
        lock(&self.shared).prime(prime_frames(self.output_rate, self.buffer_ms));
    }

    /// Drops everything queued after a rewind and restarts the resampler from the restored
    /// frame, so audio from the abandoned future is never played.
    ///
    /// mGBA's runner truncates its sample buffer to the rewound position; a live device has
    /// already consumed everything before the queue, so the queue is discarded instead.
    pub fn rewind(&mut self) {
        self.resampler = Resampler::new(self.native_rate, self.output_rate);
        let mut shared = lock(&self.shared);
        shared.clear();
        if !self.muted {
            shared.prime(prime_frames(self.output_rate, self.buffer_ms));
        }
    }

    /// Resamples one block of native frames into the queue.
    pub fn push(&mut self, samples: &[Sample]) {
        if samples.is_empty() || self.muted {
            return;
        }
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        self.resampler.process(samples, &mut scratch);
        if self.volume != 1.0 {
            for sample in &mut scratch {
                *sample = (f32::from(*sample) * self.volume) as i16;
            }
        }
        if !scratch.is_empty() {
            lock(&self.shared).push(&scratch);
        }
        self.scratch = scratch;
    }

    /// Advances the dry-run consumer by one presented frame. Does nothing for device playback,
    /// where the callback consumes samples.
    pub fn tick(&mut self) {
        if self.mode == Mode::DryRun {
            lock(&self.shared).consume(self.dry_frames_per_tick);
        }
    }

    /// Prints where the audio went and the pipeline's counters.
    pub fn report(&self) {
        let shared = lock(&self.shared);
        match (&self.mode, &self.device_name) {
            (Mode::Device, Some(name)) => {
                println!(
                    "audio: device \"{name}\", {} Hz, {} channel{}, {} (native {} Hz)",
                    self.output_rate,
                    self.channels,
                    if self.channels == 1 { "" } else { "s" },
                    self.sample_format
                        .map_or_else(|| "unknown".to_owned(), |format| format.to_string()),
                    self.native_rate
                );
            }
            (Mode::Device, None) => {
                println!(
                    "audio: device, {} Hz, {} channels (native {} Hz)",
                    self.output_rate, self.channels, self.native_rate
                );
            }
            (Mode::DryRun, _) => println!(
                "audio: dry run, {} Hz stereo (native {} Hz)",
                self.output_rate, self.native_rate
            ),
        }
        println!(
            "audio: produced {} samples, consumed {} samples, underruns {}, \
             silent {} samples, dropped {} samples, queued {} samples",
            shared.produced,
            shared.consumed,
            shared.underruns,
            shared.silent_samples,
            shared.dropped,
            shared.queued_frames()
        );
    }
}
