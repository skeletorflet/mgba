//! SDL2 audio queue fed with the core's stereo samples.
//!
//! The C frontend opens the device at 44100 Hz and resamples the core output with
//! `mAudioResampler`. This port queues at the core's sample rate directly (`SDL_QueueAudio`),
//! which needs no resampler for the GBA's 32768 Hz and keeps the requested rate when the device
//! accepts it. If the device rejects the core rate (some drivers only accept 44100/48000), the
//! device is reopened at 48000 Hz and the samples are linearly resampled; this fallback is the
//! only place the frontend changes the rate.
//!
//! Muting zeroes the queued block, matching the C frontend's immediate silence without waiting
//! for the core's `mute` option to drain the queue. Tab (`AudioHold`) behaves the same way,
//! standing in for the C `sync.audioWait` hold key.

use sdl2::AudioSubsystem;
use sdl2::audio::{AudioQueue, AudioSpecDesired};

/// Fallback device rate when the core rate is rejected.
pub const FALLBACK_RATE: u32 = 48_000;

/// Linear resampler used only in the fallback path.
#[derive(Debug, Default)]
pub struct LinearResampler {
    step: f64,
    position: f64,
    carry: [i16; 2],
}

impl LinearResampler {
    #[must_use]
    pub fn new(source_rate: u32, destination_rate: u32) -> Self {
        Self {
            step: if source_rate == 0 {
                1.0
            } else {
                // Input frames consumed per output frame.
                f64::from(source_rate) / f64::from(destination_rate.max(1))
            },
            position: 0.0,
            carry: [0; 2],
        }
    }

    /// Appends the resampled interleaved stereo frames.
    pub fn process(&mut self, input: &[i16], output: &mut Vec<i16>) {
        if input.len() < 2 {
            return;
        }
        let frames = input.len() / 2;
        let sample = |index: isize, channel: usize| -> f64 {
            if index < 0 {
                f64::from(self.carry[channel])
            } else {
                f64::from(input[index as usize * 2 + channel])
            }
        };
        while self.position < frames as f64 {
            let index = self.position.floor() as isize;
            let fraction = self.position - index as f64;
            for channel in 0..2 {
                let a = sample(index, channel);
                let b = sample((index + 1).min(frames as isize - 1), channel);
                output.push((a + (b - a) * fraction) as i16);
            }
            self.position += self.step;
        }
        self.position -= frames as f64;
        self.carry = [input[input.len() - 2], input[input.len() - 1]];
    }
}

/// The frontend's audio output.
pub struct Audio {
    device: AudioQueue<i16>,
    device_rate: u32,
    source_rate: u32,
    resampler: Option<LinearResampler>,
    scratch: Vec<i16>,
    muted: bool,
    hold: bool,
}

impl Audio {
    /// Opens a stereo S16 device at `core_rate`, falling back to [`FALLBACK_RATE`].
    pub fn open(subsystem: &AudioSubsystem, core_rate: u32) -> Result<Self, String> {
        let desired = |rate: u32| AudioSpecDesired {
            freq: Some(i32::try_from(rate).unwrap_or(48_000)),
            channels: Some(2),
            samples: Some(1024),
        };
        let core_rate = core_rate.max(1);
        let (device, device_rate, resampler) =
            match subsystem.open_queue::<i16, _>(None, &desired(core_rate)) {
                Ok(device) => {
                    let rate = device.spec().freq.max(1) as u32;
                    (device, rate, None)
                }
                Err(_) => {
                    let device = subsystem
                        .open_queue::<i16, _>(None, &desired(FALLBACK_RATE))
                        .map_err(|error| format!("could not open SDL audio: {error}"))?;
                    let rate = device.spec().freq.max(1) as u32;
                    let resampler = LinearResampler::new(core_rate, rate);
                    (device, rate, Some(resampler))
                }
            };
        device.resume();
        Ok(Self {
            device,
            device_rate,
            source_rate: core_rate,
            resampler,
            scratch: Vec::new(),
            muted: false,
            hold: false,
        })
    }

    /// The rate the device actually opened at.
    #[must_use]
    pub const fn device_rate(&self) -> u32 {
        self.device_rate
    }

    /// Queues one frame of interleaved stereo samples (`core_rate` is the core's current rate).
    pub fn push(&mut self, samples: &[i16], core_rate: u32) {
        // Drop audio instead of letting the queue grow without bound when the core runs faster
        // than the device (speed-up) or the loop is paused mid-frame.
        if self.device.size() > self.device_rate * 4 {
            return;
        }
        self.scratch.clear();
        if core_rate != 0 && core_rate != self.source_rate {
            self.source_rate = core_rate;
            self.resampler = (core_rate != self.device_rate)
                .then(|| LinearResampler::new(core_rate, self.device_rate));
        }
        if let Some(resampler) = &mut self.resampler {
            resampler.process(samples, &mut self.scratch);
        } else if core_rate == 0 {
            return;
        } else {
            self.scratch.extend_from_slice(samples);
        }
        if self.muted || self.hold {
            self.scratch.fill(0);
        }
        if !self.scratch.is_empty() {
            let _ = self.device.queue_audio(&self.scratch);
        }
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Tab held: silence without changing the user's mute setting.
    pub fn set_hold(&mut self, hold: bool) {
        self.hold = hold;
    }

    /// Discards whatever the device has not played yet (used on reset/savestate load).
    pub fn clear(&self) {
        self.device.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_halves_the_frame_count() {
        let input: Vec<i16> = (0..1000).map(|value| value as i16).collect();
        let mut resampler = LinearResampler::new(96_000, 48_000);
        let mut output = Vec::new();
        resampler.process(&input, &mut output);
        assert_eq!(output.len() / 2, 250);
        assert_eq!(output[0], 0);
        assert_eq!(output[2], 4);
    }

    #[test]
    fn resampler_keeps_phase_across_blocks() {
        let mut resampler = LinearResampler::new(3, 2);
        let mut first = Vec::new();
        resampler.process(&[0, 0, 2, 2], &mut first);
        let mut second = Vec::new();
        resampler.process(&[4, 4, 6, 6], &mut second);
        assert_eq!(first, vec![0, 0, 2, 2]);
        // The fractional input position (1.0) is carried into the next block, so it starts at the
        // second frame of the new block rather than replaying frame 0.
        assert_eq!(second[0], 6);
        assert_eq!(second[1], 6);
    }
}
