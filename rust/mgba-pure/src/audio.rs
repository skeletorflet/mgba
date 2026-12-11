//! Live audio output for the windowed runner.
//!
//! Both cores produce stereo 16-bit PCM at their own rates (Game Boy 131072 Hz, Game Boy
//! Advance 32768 Hz). [`Output`] resamples that stream linearly to the output rate and feeds a
//! bounded ring buffer of interleaved stereo frames. For [`Mode::Device`] the ring is drained by
//! the default cpal output device's callback; for [`Mode::DryRun`] a simulated consumer drains
//! one frame's worth per presented frame, which exercises the production, resampling and
//! underrun accounting on a machine with no sound card.
//!
//! The ring is capped at [`RING_MS`] of audio and the oldest frames are dropped when the producer
//! outruns the consumer, so latency stays bounded. A short block of silence is primed at start so
//! the device does not underrun on its first callback. Resampling is linear interpolation
//! between adjacent native samples: adequate for playback, but it has no anti-aliasing filter,
//! so the Game Boy's 131072 Hz stream is aliased when it is decimated to a 48 kHz device.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

/// Rate the dry-run consumer runs at (no device is opened).
const DRY_RUN_RATE: u32 = 48_000;
/// Maximum queued audio, in milliseconds.
const RING_MS: u32 = 250;
/// Silence queued before playback starts, in milliseconds.
const PRIME_MS: u32 = 50;
/// Frame rate used to pace the dry-run consumer.
const FRAME_RATE: u32 = 60;

/// A native-rate stereo frame from one of the cores.
pub trait Frame {
    /// The left and right channels.
    fn stereo(&self) -> (i16, i16);
}

impl Frame for gb_audio::StereoSample {
    fn stereo(&self) -> (i16, i16) {
        (self.left, self.right)
    }
}

impl Frame for gba_audio::StereoSample {
    fn stereo(&self) -> (i16, i16) {
        (self.left, self.right)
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

/// What the runner asks audio for.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    /// Device or dry run.
    pub mode: Mode,
    /// Whether a failure to open the device is fatal (`--audio`) or a warning (the `--window`
    /// default).
    pub required: bool,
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
    fn process<F: Frame>(&mut self, samples: &[F], out: &mut Vec<i16>) {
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
                samples[index - 1].stereo()
            };
            let (left1, right1) = samples[index].stereo();
            let left = f32::from(left0) + (f32::from(left1) - f32::from(left0)) * fraction;
            let right = f32::from(right0) + (f32::from(right1) - f32::from(right0)) * fraction;
            out.push(left as i16);
            out.push(right as i16);
            cursor += self.step;
        }
        self.previous = samples[count - 1].stereo();
        self.cursor = cursor - count as f64;
    }
}

/// Fills a cpal callback buffer from the ring, down- or up-mixing the stereo queue.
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

fn capacity_frames(rate: u32) -> usize {
    ((rate as usize) * RING_MS as usize / 1000).max(16)
}

fn prime_frames(rate: u32) -> usize {
    (rate as usize) * PRIME_MS as usize / 1000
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
            eprintln!("mgba-pure: audio output error: {error}");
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
        match request.mode {
            Mode::DryRun => {
                let output_rate = DRY_RUN_RATE;
                let shared = Arc::new(Mutex::new(Shared::new(capacity_frames(output_rate))));
                lock(&shared).prime(prime_frames(output_rate));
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
                })
            }
            Mode::Device => Self::start_device(native_rate),
        }
    }

    fn start_device(native_rate: u32) -> Result<Self, String> {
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
        let config: cpal::StreamConfig = supported.into();
        if config.channels == 0 {
            return Err("the default output configuration has no channels".to_owned());
        }
        let output_rate = config.sample_rate;

        let shared = Arc::new(Mutex::new(Shared::new(capacity_frames(output_rate))));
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
        lock(&shared).prime(prime_frames(output_rate));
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
        })
    }

    /// Resamples one block of native frames into the queue.
    pub fn push<F: Frame>(&mut self, samples: &[F]) {
        if samples.is_empty() {
            return;
        }
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        self.resampler.process(samples, &mut scratch);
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
