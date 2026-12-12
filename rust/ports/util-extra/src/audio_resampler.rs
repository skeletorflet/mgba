//! `mAudioResampler`, ported from `src/util/audio-resampler.c`.
//!
//! The resampler owns its source and destination [`AudioBuffer`]s. The C struct keeps
//! borrowed pointers so callers can swap buffers; here [`Resampler::set_source`] and
//! [`Resampler::set_destination`] install owned buffers, and the accessors expose them
//! after processing.

use crate::audio_buffer::AudioBuffer;
use crate::interpolator::{Interpolator, SampleSource, SincInterpolator};

/// `mInterpolatorType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterpolatorType {
    Sinc,
    Cosine,
}

/// `MAX_CHANNELS`.
const MAX_CHANNELS: usize = 2;

/// A rate converter (`struct mAudioResampler`).
pub struct Resampler {
    source: Option<AudioBuffer>,
    destination: Option<AudioBuffer>,
    source_rate: f64,
    dest_rate: f64,
    timestamp: f64,
    low_water_mark: f64,
    high_water_mark: f64,
    interp_type: InterpolatorType,
    interp: Interpolator,
    consume: bool,
}

impl Resampler {
    /// Initializes the resampler and its interpolation LUT (`mAudioResamplerInit`).
    pub fn new(interp_type: InterpolatorType) -> Self {
        let (interp, low_water_mark, high_water_mark) = match interp_type {
            InterpolatorType::Sinc => {
                let sinc = SincInterpolator::new(0, 0);
                let width = sinc.width() as f64;
                (Interpolator::Sinc(sinc), width, width)
            }
            InterpolatorType::Cosine => (
                Interpolator::Cosine(crate::interpolator::CosineInterpolator::new(0)),
                0.0,
                1.0,
            ),
        };
        Self {
            source: None,
            destination: None,
            source_rate: 0.0,
            dest_rate: 0.0,
            timestamp: 0.0,
            low_water_mark,
            high_water_mark,
            interp_type,
            interp,
            consume: false,
        }
    }

    pub fn interp_type(&self) -> InterpolatorType {
        self.interp_type
    }

    /// Installs the source buffer, its rate and whether consumed samples are dropped
    /// (`mAudioResamplerSetSource`).
    pub fn set_source(&mut self, source: AudioBuffer, rate: f64, consume: bool) {
        self.source = Some(source);
        self.source_rate = rate;
        self.consume = consume;
    }

    /// Updates the source rate/consume flag without replacing the buffer.
    pub fn set_source_rate(&mut self, rate: f64, consume: bool) {
        self.source_rate = rate;
        self.consume = consume;
    }

    /// Installs the destination buffer and its rate (`mAudioResamplerSetDestination`).
    pub fn set_destination(&mut self, destination: AudioBuffer, rate: f64) {
        self.destination = Some(destination);
        self.dest_rate = rate;
    }

    /// Updates the destination rate without replacing the buffer.
    pub fn set_destination_rate(&mut self, rate: f64) {
        self.dest_rate = rate;
    }

    pub fn source(&self) -> Option<&AudioBuffer> {
        self.source.as_ref()
    }

    pub fn source_mut(&mut self) -> Option<&mut AudioBuffer> {
        self.source.as_mut()
    }

    pub fn destination(&self) -> Option<&AudioBuffer> {
        self.destination.as_ref()
    }

    pub fn destination_mut(&mut self) -> Option<&mut AudioBuffer> {
        self.destination.as_mut()
    }

    pub fn timestamp(&self) -> f64 {
        self.timestamp
    }

    pub fn consume(&self) -> bool {
        self.consume
    }

    /// Converts as many frames as fit (`mAudioResamplerProcess`), returning the number of
    /// frames produced.
    ///
    /// With no source or destination installed this returns 0.
    pub fn process(&mut self) -> usize {
        if self.source.is_none() || self.destination.is_none() {
            return 0;
        }
        let channels = self.source.as_ref().expect("source checked").channels();
        assert!(
            channels <= MAX_CHANNELS,
            "mAudioResampler supports at most {MAX_CHANNELS} channels"
        );

        let timestep = self.source_rate / self.dest_rate;
        let mut timestamp = self.timestamp;
        let high_water_mark = self.high_water_mark;
        let interp = &self.interp;
        let mut sample_buffer = [0i16; MAX_CHANNELS];

        let mut read = 0;
        {
            let source = self.source.as_ref().expect("source checked");
            let destination = self.destination.as_mut().expect("destination checked");
            loop {
                if timestamp + high_water_mark >= source.available() as f64 {
                    break;
                }
                if destination.full() {
                    break;
                }

                for (channel, sample) in sample_buffer[..channels].iter_mut().enumerate() {
                    let context = ResamplerContext { source, channel };
                    *sample = interp.interpolate(&context, timestamp, timestep);
                }
                if destination.write(&sample_buffer[..channels]) == 0 {
                    break;
                }
                timestamp += timestep;
                read += 1;
            }
        }

        if self.consume && timestamp > self.low_water_mark {
            let drop = (timestamp - self.low_water_mark) as usize;
            let dropped = discard_frames(self.source.as_mut().expect("source checked"), drop);
            timestamp -= dropped as f64;
        }
        self.timestamp = timestamp;
        read
    }
}

struct ResamplerContext<'a> {
    source: &'a AudioBuffer,
    channel: usize,
}

impl SampleSource for ResamplerContext<'_> {
    fn sample(&self, index: i32) -> i16 {
        if index < 0 {
            0
        } else {
            self.source.peek(self.channel, index as usize)
        }
    }
}

/// `mAudioBufferRead(source, NULL, drop)`: drops up to `drop` frames without allocating.
fn discard_frames(source: &mut AudioBuffer, drop: usize) -> usize {
    let channels = source.channels();
    let mut scratch = [0i16; 32 * MAX_CHANNELS];
    let mut remaining = drop;
    let mut dropped = 0;
    while remaining > 0 && source.available() > 0 {
        let frames = remaining.min(scratch.len() / channels);
        let read = source.read(&mut scratch[..frames * channels]);
        if read == 0 {
            break;
        }
        dropped += read;
        remaining -= read;
    }
    dropped
}
